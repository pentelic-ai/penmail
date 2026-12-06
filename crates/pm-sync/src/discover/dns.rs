//! A small DNS client for SRV and MX lookups (RFC 1035 wire format, RFC 2782 SRV), over UDP
//! with a TCP retry when the answer is truncated, against the nameservers in `/etc/resolv.conf`.
//! The packet code is pure so it's tested against captured responses
//! (`tests/fixtures/dns`); only [`System`] touches the network.

use std::net::SocketAddr;
use std::time::Duration;

use crate::{Error, Result};

pub const TYPE_MX: u16 = 15;
pub const TYPE_SRV: u16 = 33;
const TIMEOUT: Duration = Duration::from_secs(3);

/// An SRV record (RFC 2782). A target of "." means the service isn't offered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Srv {
    pub priority: u16,
    pub weight: u16,
    pub port: u16,
    pub target: String,
}

/// An MX record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mx {
    pub preference: u16,
    pub host: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Answer {
    Srv(Srv),
    Mx(Mx),
}

/// Builds a recursive query for `name` of type `qtype`.
pub fn query(id: u16, name: &str, qtype: u16) -> Vec<u8> {
    let mut p = Vec::with_capacity(name.len() + 18);
    p.extend_from_slice(&id.to_be_bytes());
    p.extend_from_slice(&[0x01, 0x00, 0, 1, 0, 0, 0, 0, 0, 0]);
    for label in name.trim_end_matches('.').split('.').filter(|l| !l.is_empty()) {
        let l = &label.as_bytes()[..label.len().min(63)];
        p.push(l.len() as u8);
        p.extend_from_slice(l);
    }
    p.push(0);
    p.extend_from_slice(&qtype.to_be_bytes());
    p.extend_from_slice(&[0, 1]);
    p
}

/// What a response said.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Response {
    pub id: u16,
    pub truncated: bool,
    /// The name doesn't exist (NXDOMAIN).
    pub nx: bool,
    pub answers: Vec<Answer>,
}

fn u16_at(p: &[u8], at: usize) -> Result<u16> {
    p.get(at..at + 2).map(|b| u16::from_be_bytes([b[0], b[1]])).ok_or_else(|| Error::Invalid("short DNS packet".into()))
}

/// Reads a (possibly compressed) name at `at`; returns it and the offset after it.
fn name_at(p: &[u8], mut at: usize) -> Result<(String, usize)> {
    let mut out = String::new();
    let mut end = None;
    for _ in 0..128 {
        let len = *p.get(at).ok_or_else(|| Error::Invalid("short DNS name".into()))? as usize;
        if len == 0 {
            return Ok((if out.is_empty() { ".".into() } else { out }, end.unwrap_or(at + 1)));
        }
        if len & 0xC0 == 0xC0 {
            let ptr = (u16_at(p, at)? & 0x3FFF) as usize;
            end.get_or_insert(at + 2);
            at = ptr;
            continue;
        }
        let label = p.get(at + 1..at + 1 + len).ok_or_else(|| Error::Invalid("short DNS label".into()))?;
        if !out.is_empty() {
            out.push('.');
        }
        out.push_str(&String::from_utf8_lossy(label).to_ascii_lowercase());
        at += 1 + len;
    }
    Err(Error::Invalid("DNS name loops".into()))
}

/// Parses a response, keeping SRV and MX answers.
pub fn parse(p: &[u8]) -> Result<Response> {
    let id = u16_at(p, 0)?;
    let flags = u16_at(p, 2)?;
    let (qd, an) = (u16_at(p, 4)?, u16_at(p, 6)?);
    let rcode = flags & 0x000F;
    if rcode != 0 && rcode != 3 {
        return Err(Error::Other(format!("DNS error (rcode {rcode})")));
    }
    let mut at = 12;
    for _ in 0..qd {
        at = name_at(p, at)?.1 + 4;
    }
    let mut answers = Vec::new();
    for _ in 0..an {
        let (_, next) = name_at(p, at)?;
        let kind = u16_at(p, next)?;
        let len = u16_at(p, next + 8)? as usize;
        let data = next + 10;
        if p.len() < data + len {
            return Err(Error::Invalid("short DNS record".into()));
        }
        match kind {
            TYPE_SRV => answers.push(Answer::Srv(Srv {
                priority: u16_at(p, data)?,
                weight: u16_at(p, data + 2)?,
                port: u16_at(p, data + 4)?,
                target: name_at(p, data + 6)?.0,
            })),
            TYPE_MX => answers.push(Answer::Mx(Mx { preference: u16_at(p, data)?, host: name_at(p, data + 2)?.0 })),
            _ => {}
        }
        at = data + len;
    }
    Ok(Response { id, truncated: flags & 0x0200 != 0, nx: rcode == 3, answers })
}

/// SRV answers in the order to try them (lowest priority, then highest weight); "." dropped.
pub fn srv_records(r: &Response) -> Vec<Srv> {
    let mut v: Vec<Srv> = r
        .answers
        .iter()
        .filter_map(|a| match a {
            Answer::Srv(s) if s.target != "." && s.port != 0 => Some(s.clone()),
            _ => None,
        })
        .collect();
    v.sort_by(|a, b| a.priority.cmp(&b.priority).then(b.weight.cmp(&a.weight)));
    v
}

/// MX answers, most preferred first.
pub fn mx_records(r: &Response) -> Vec<Mx> {
    let mut v: Vec<Mx> = r
        .answers
        .iter()
        .filter_map(|a| match a {
            Answer::Mx(m) if m.host != "." => Some(m.clone()),
            _ => None,
        })
        .collect();
    v.sort_by_key(|m| m.preference);
    v
}

/// The `nameserver` lines of a resolv.conf.
pub fn nameservers(conf: &str) -> Vec<SocketAddr> {
    conf.lines()
        .filter_map(|l| {
            let mut it = l.split_whitespace();
            (it.next() == Some("nameserver")).then(|| it.next()).flatten()
        })
        .filter_map(|ip| ip.split('%').next()?.parse::<std::net::IpAddr>().ok())
        .map(|ip| SocketAddr::new(ip, 53))
        .collect()
}

/// Lookups against the system's nameservers.
#[derive(Debug, Default, Clone, Copy)]
pub struct System;

impl System {
    pub async fn lookup(&self, name: &str, qtype: u16) -> Result<Response> {
        let conf =
            tokio::task::spawn_blocking(|| std::fs::read_to_string("/etc/resolv.conf").unwrap_or_default()).await.unwrap_or_default();
        let servers = nameservers(&conf);
        if servers.is_empty() {
            return Err(Error::Other("no DNS servers configured".into()));
        }
        let mut last = Error::Timeout(format!("DNS {name}"));
        for server in servers {
            match ask(server, name, qtype).await {
                Ok(r) => return Ok(r),
                Err(e) => last = e,
            }
        }
        Err(last)
    }
}

async fn ask(server: SocketAddr, name: &str, qtype: u16) -> Result<Response> {
    let mut id_bytes = [0u8; 2];
    let id = if pm_crypto::random_bytes(&mut id_bytes).is_ok() { u16::from_be_bytes(id_bytes) } else { 0x504d };
    let q = query(id, name, qtype);
    let io = |e: std::io::Error| Error::Connect { host: server.to_string(), source: e };
    let bind: SocketAddr = if server.is_ipv4() { ([0, 0, 0, 0], 0).into() } else { (std::net::Ipv6Addr::UNSPECIFIED, 0).into() };
    let sock = tokio::net::UdpSocket::bind(bind).await.map_err(io)?;
    sock.connect(server).await.map_err(io)?;
    sock.send(&q).await.map_err(io)?;
    let mut buf = vec![0u8; 4096];
    let n = tokio::time::timeout(TIMEOUT, sock.recv(&mut buf)).await.map_err(|_| Error::Timeout(format!("DNS {name}")))?.map_err(io)?;
    let r = parse(&buf[..n])?;
    if r.id != id {
        return Err(Error::Invalid("DNS answer for another query".into()));
    }
    if !r.truncated {
        return Ok(r);
    }
    // Too big for UDP: ask again over TCP (two-byte length prefix).
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let mut tcp = tokio::time::timeout(TIMEOUT, tokio::net::TcpStream::connect(server))
        .await
        .map_err(|_| Error::Timeout(format!("DNS {name}")))?
        .map_err(io)?;
    let mut framed = (q.len() as u16).to_be_bytes().to_vec();
    framed.extend_from_slice(&q);
    tcp.write_all(&framed).await.map_err(io)?;
    let len = tokio::time::timeout(TIMEOUT, tcp.read_u16()).await.map_err(|_| Error::Timeout(format!("DNS {name}")))?.map_err(io)?;
    let mut body = vec![0u8; len as usize];
    tokio::time::timeout(TIMEOUT, tcp.read_exact(&mut body)).await.map_err(|_| Error::Timeout(format!("DNS {name}")))?.map_err(io)?;
    parse(&body)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    fn fixture(name: &str) -> Vec<u8> {
        std::fs::read(format!("{}/tests/fixtures/dns/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap()
    }

    #[test]
    fn parses_captured_srv_imaps_fastmail() {
        let r = parse(&fixture("srv-imaps-fastmail.bin")).unwrap();
        assert!(!r.nx);
        assert!(!r.truncated);
        let srvs = srv_records(&r);
        assert_eq!(srvs, vec![Srv { priority: 0, weight: 1, port: 993, target: "imap.fastmail.com".into() }]);
    }

    #[test]
    fn parses_captured_srv_submissions_fastmail() {
        let r = parse(&fixture("srv-submissions-fastmail.bin")).unwrap();
        assert!(!r.nx);
        let srvs = srv_records(&r);
        assert_eq!(srvs, vec![Srv { priority: 0, weight: 1, port: 465, target: "smtp.fastmail.com".into() }]);
    }

    #[test]
    fn parses_captured_mx_fastmail_sorted_by_preference() {
        let r = parse(&fixture("mx-fastmail.bin")).unwrap();
        assert!(!r.nx);
        let mxs = mx_records(&r);
        assert_eq!(
            mxs,
            vec![
                Mx { preference: 10, host: "in1-smtp.messagingengine.com".into() },
                Mx { preference: 20, host: "in2-smtp.messagingengine.com".into() },
            ]
        );
    }

    #[test]
    fn parses_captured_nodata_and_nxdomain() {
        let r = parse(&fixture("srv-none.bin")).unwrap();
        assert!(!r.nx);
        assert!(r.answers.is_empty());
        assert!(srv_records(&r).is_empty());
        assert!(mx_records(&r).is_empty());

        // Flip rcode to 3 (NXDOMAIN) on the captured header.
        let mut nx_pkt = fixture("srv-none.bin");
        nx_pkt[3] = (nx_pkt[3] & 0xF0) | 0x03;
        let nx = parse(&nx_pkt).unwrap();
        assert!(nx.nx);
        assert!(nx.answers.is_empty());
    }

    #[test]
    fn builds_valid_dns_query_packet() {
        let q = query(0x1234, "_imaps._tcp.fastmail.com", TYPE_SRV);
        assert_eq!(&q[0..2], &[0x12, 0x34]);
        // QDCOUNT = 1
        assert_eq!(&q[4..6], &[0x00, 0x01]);
        // QTYPE = SRV (33), QCLASS = IN (1) at the end
        assert_eq!(&q[q.len() - 4..], &[0x00, 33, 0x00, 0x01]);
    }

    #[test]
    fn parses_resolv_conf_nameservers() {
        let conf = "# comment\nsearch example.com\nnameserver 1.1.1.1\nnameserver 2606:4700:4700::1111%en0\nnameserver bad\n";
        let ns = nameservers(conf);
        assert_eq!(ns.len(), 2);
        assert_eq!(ns[0], "1.1.1.1:53".parse().unwrap());
        assert_eq!(ns[1], "[2606:4700:4700::1111]:53".parse().unwrap());
    }

    #[test]
    fn srv_sorting_drops_dot_and_orders_priority_then_weight() {
        let r = Response {
            id: 1,
            truncated: false,
            nx: false,
            answers: vec![
                Answer::Srv(Srv { priority: 0, weight: 0, port: 0, target: ".".into() }),
                Answer::Srv(Srv { priority: 20, weight: 5, port: 993, target: "b.example".into() }),
                Answer::Srv(Srv { priority: 10, weight: 1, port: 993, target: "a1.example".into() }),
                Answer::Srv(Srv { priority: 10, weight: 10, port: 993, target: "a2.example".into() }),
            ],
        };
        let s = srv_records(&r);
        let hosts: Vec<&str> = s.iter().map(|x| x.target.as_str()).collect();
        assert_eq!(hosts, vec!["a2.example", "a1.example", "b.example"]);
    }

    #[test]
    fn rejects_short_packet() {
        assert!(parse(&[0, 1, 2]).is_err());
    }
}
