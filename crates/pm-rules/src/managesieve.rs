//! A small ManageSieve client (RFC 5804): just enough to install and read Penmail's script.
//!
//! STARTTLS when the server offers it (or implicit TLS), then `AUTHENTICATE "PLAIN"` with the
//! mailbox's app password, then `LISTSCRIPTS`, `GETSCRIPT`, `PUTSCRIPT`, `SETACTIVE`.

use std::time::Duration;

use base64::Engine;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;

use crate::{Error, Result};

const TIMEOUT: Duration = Duration::from_secs(20);

/// How to reach the server.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Server {
    pub host: String,
    /// 4190 by default.
    pub port: u16,
    pub tls: Tls,
    pub username: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tls {
    /// STARTTLS (the RFC 5804 default); refuses to log in without it.
    StartTls,
    /// TLS from the first byte.
    Implicit,
    /// Plaintext: only for loopback test servers.
    Plain,
}

trait Io: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> Io for T {}

/// An authenticated session.
pub struct Session {
    io: BufReader<Box<dyn Io>>,
    pub capabilities: Vec<String>,
}

impl std::fmt::Debug for Session {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Session").field("capabilities", &self.capabilities).finish_non_exhaustive()
    }
}

/// One server reply: the lines before it and the final OK/NO/BYE line.
#[derive(Debug)]
struct Reply {
    lines: Vec<String>,
    /// Literal payloads (`{n}` strings) in the order they came.
    literals: Vec<String>,
    status: String,
}

impl Reply {
    fn ok(&self) -> bool {
        self.status.starts_with("OK")
    }
}

fn io_err(e: std::io::Error) -> Error {
    Error::Provider(format!("ManageSieve: {e}"))
}

async fn tls_wrap(host: &str, s: TcpStream) -> Result<Box<dyn Io>> {
    let cx = native_tls::TlsConnector::new().map_err(|e| Error::Provider(e.to_string()))?;
    let cx = tokio_native_tls::TlsConnector::from(cx);
    let t = cx.connect(host, s).await.map_err(|e| Error::Provider(format!("TLS with {host}: {e}")))?;
    Ok(Box::new(t))
}

async fn read_reply(io: &mut BufReader<Box<dyn Io>>) -> Result<Reply> {
    let mut lines = Vec::new();
    let mut literals = Vec::new();
    loop {
        let mut line = String::new();
        let n = tokio::time::timeout(TIMEOUT, io.read_line(&mut line))
            .await
            .map_err(|_| Error::Provider("ManageSieve timed out".into()))?
            .map_err(io_err)?;
        if n == 0 {
            return Err(Error::Provider("ManageSieve closed the connection".into()));
        }
        let t = line.trim_end_matches(['\r', '\n']).to_owned();
        let upper = t.to_ascii_uppercase();
        let status = upper.starts_with("OK") || upper.starts_with("NO") || upper.starts_with("BYE");
        // A literal: `{123}` (or `{123+}`) at the end of a line, then that many bytes. On a status
        // line (`NO {130}`) the literal is the human-readable reason.
        if let Some(open) = t.rfind('{')
            && t.ends_with('}')
            && let Ok(len) = t[open + 1..t.len() - 1].trim_end_matches('+').parse::<usize>()
        {
            let mut buf = vec![0u8; len];
            io.read_exact(&mut buf).await.map_err(io_err)?;
            let text = String::from_utf8_lossy(&buf).into_owned();
            if status {
                // The status line's CRLF follows the literal.
                let mut rest = String::new();
                let _ = io.read_line(&mut rest).await;
                let reason = text.lines().map(str::trim).filter(|l| !l.is_empty()).collect::<Vec<_>>().join(" ");
                return Ok(Reply { lines, literals, status: format!("{} {reason}", &t[..open].trim_end()) });
            }
            literals.push(text);
            lines.push(t);
            continue;
        }
        if status {
            return Ok(Reply { lines, literals, status: t });
        }
        lines.push(t);
    }
}

fn caps(r: &Reply) -> Vec<String> {
    r.lines.iter().map(|l| l.trim().to_owned()).collect()
}

fn has_cap(caps: &[String], name: &str) -> bool {
    caps.iter().any(|c| c.to_ascii_uppercase().starts_with(&format!("\"{name}\"")))
}

/// A quoted string, or a literal when it needs one.
fn arg(s: &str) -> String {
    if s.contains(['"', '\\', '\r', '\n']) || s.len() > 1000 { format!("{{{}+}}\r\n{s}", s.len()) } else { format!("\"{s}\"") }
}

impl Session {
    /// Connects, secures the connection and logs in.
    pub async fn connect(server: &Server, password: &str) -> Result<Self> {
        let addr = format!("{}:{}", server.host, server.port);
        let tcp = tokio::time::timeout(TIMEOUT, TcpStream::connect(&addr))
            .await
            .map_err(|_| Error::Provider(format!("couldn't reach {addr}")))?
            .map_err(|e| Error::Provider(format!("couldn't reach {addr}: {e}")))?;
        let io: Box<dyn Io> = if server.tls == Tls::Implicit { tls_wrap(&server.host, tcp).await? } else { Box::new(tcp) };
        let mut io = BufReader::new(io);
        let mut greeting = read_reply(&mut io).await?;
        if server.tls == Tls::StartTls {
            if !has_cap(&caps(&greeting), "STARTTLS") {
                return Err(Error::Provider("the server doesn't offer STARTTLS for ManageSieve".into()));
            }
            io.get_mut().write_all(b"STARTTLS\r\n").await.map_err(io_err)?;
            let r = read_reply(&mut io).await?;
            if !r.ok() {
                return Err(Error::Provider(format!("STARTTLS refused: {}", r.status)));
            }
            let tls = start_tls(&server.host, io.into_inner()).await?;
            io = BufReader::new(tls);
            // Capabilities are sent again after STARTTLS.
            greeting = read_reply(&mut io).await?;
        }
        let mut s = Self { io, capabilities: caps(&greeting) };
        let token = base64::engine::general_purpose::STANDARD.encode(format!("\0{}\0{password}", server.username));
        let r = s.cmd(&format!("AUTHENTICATE \"PLAIN\" \"{token}\"")).await?;
        if !r.ok() {
            return Err(Error::Auth(format!("ManageSieve refused the login: {}", r.status)));
        }
        Ok(s)
    }

    async fn cmd(&mut self, line: &str) -> Result<Reply> {
        let w = self.io.get_mut();
        w.write_all(line.as_bytes()).await.map_err(io_err)?;
        w.write_all(b"\r\n").await.map_err(io_err)?;
        w.flush().await.map_err(io_err)?;
        read_reply(&mut self.io).await
    }

    /// `(name, active)` for every script.
    pub async fn list(&mut self) -> Result<Vec<(String, bool)>> {
        let r = self.cmd("LISTSCRIPTS").await?;
        if !r.ok() {
            return Err(Error::Provider(r.status));
        }
        let mut out = Vec::new();
        for l in &r.lines {
            let Some(rest) = l.strip_prefix('"') else { continue };
            let Some((name, tail)) = rest.split_once('"') else { continue };
            out.push((name.to_owned(), tail.to_ascii_uppercase().contains("ACTIVE")));
        }
        Ok(out)
    }

    /// The script's text, or `None` when there's no such script.
    pub async fn get(&mut self, name: &str) -> Result<Option<String>> {
        let r = self.cmd(&format!("GETSCRIPT {}", arg(name))).await?;
        if !r.ok() {
            return Ok(None);
        }
        Ok(r.literals.into_iter().next())
    }

    /// Uploads (replaces) a script. The server checks it compiles.
    pub async fn put(&mut self, name: &str, script: &str) -> Result<()> {
        let line = format!("PUTSCRIPT {} {{{}+}}\r\n{script}", arg(name), script.len());
        let r = self.cmd(&line).await?;
        if !r.ok() {
            return Err(Error::Provider(format!("the server refused the rules: {}", r.status)));
        }
        Ok(())
    }

    pub async fn activate(&mut self, name: &str) -> Result<()> {
        let r = self.cmd(&format!("SETACTIVE {}", arg(name))).await?;
        if !r.ok() {
            return Err(Error::Provider(r.status));
        }
        Ok(())
    }

    pub async fn delete(&mut self, name: &str) -> Result<()> {
        let r = self.cmd(&format!("DELETESCRIPT {}", arg(name))).await?;
        if !r.ok() && !r.status.to_ascii_uppercase().contains("NONEXISTENT") {
            return Err(Error::Provider(r.status));
        }
        Ok(())
    }

    pub async fn logout(mut self) {
        let _ = self.cmd("LOGOUT").await;
    }
}

/// Upgrades the plain connection after `STARTTLS`.
async fn start_tls(host: &str, raw: Box<dyn Io>) -> Result<Box<dyn Io>> {
    let cx = native_tls::TlsConnector::new().map_err(|e| Error::Provider(e.to_string()))?;
    let cx = tokio_native_tls::TlsConnector::from(cx);
    let t = cx.connect(host, raw).await.map_err(|e| Error::Provider(format!("TLS with {host}: {e}")))?;
    Ok(Box::new(t))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arguments_switch_to_literals_when_needed() {
        assert_eq!(arg("penmail"), "\"penmail\"");
        assert_eq!(arg("a\"b"), "{3+}\r\na\"b");
    }
}
