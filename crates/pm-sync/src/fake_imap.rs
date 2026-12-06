//! In-memory fake IMAP4rev1 server over [`tokio::io::DuplexStream`] for offline integration
//! tests (zero TCP sockets, zero network).

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use pm_core::{AccountId, Endpoint, ImapSettings, Security};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};

use crate::imap::{ImapProvider, Stream};

/// One message recorded by an `APPEND` command on [`FakeImap`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppendedMessage {
    pub mailbox: String,
    pub flags: String,
    pub raw: Vec<u8>,
}

/// Optional fault injection for `APPEND` commands on [`FakeImap`].
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum AppendFault {
    /// Succeed normally.
    #[default]
    None,
    /// Drop the connection on the next `APPEND` (triggers transient retry), then recover.
    DropOnce,
    /// Reply `NO <reason>` to every `APPEND` (triggers permanent refusal).
    Reject(String),
}

#[derive(Debug)]
struct Inner {
    mailboxes: BTreeMap<String, BTreeMap<u32, Vec<u8>>>,
    next_uid: u32,
    appended: Vec<AppendedMessage>,
    moved: Vec<(String, u32, String)>,
    append_fault: AppendFault,
}

/// An in-memory IMAP4rev1 server that speaks real wire protocol over `tokio::io::duplex`.
#[derive(Debug, Clone)]
pub struct FakeImap {
    inner: Arc<Mutex<Inner>>,
}

impl Default for FakeImap {
    fn default() -> Self {
        Self::new()
    }
}

impl FakeImap {
    /// Creates a fake server pre-populated with `INBOX` and `Archive`.
    pub fn new() -> Self {
        let mut mailboxes = BTreeMap::new();
        mailboxes.insert("INBOX".into(), BTreeMap::new());
        mailboxes.insert("Archive".into(), BTreeMap::new());
        Self {
            inner: Arc::new(Mutex::new(Inner {
                mailboxes,
                next_uid: 100,
                appended: Vec::new(),
                moved: Vec::new(),
                append_fault: AppendFault::None,
            })),
        }
    }

    /// Ensures `name` exists as a selectable mailbox.
    pub fn ensure_mailbox(&self, name: &str) {
        if let Ok(mut g) = self.inner.lock() {
            g.mailboxes.entry(name.to_owned()).or_default();
        }
    }

    /// Inserts a raw RFC 5322 message with `uid` into `mailbox`.
    pub fn insert_message(&self, mailbox: &str, uid: u32, raw: Vec<u8>) {
        if let Ok(mut g) = self.inner.lock() {
            g.mailboxes.entry(mailbox.to_owned()).or_default().insert(uid, raw);
            if uid >= g.next_uid {
                g.next_uid = uid + 1;
            }
        }
    }

    /// Configures fault injection for `APPEND`.
    pub fn set_append_fault(&self, fault: AppendFault) {
        if let Ok(mut g) = self.inner.lock() {
            g.append_fault = fault;
        }
    }

    /// All messages appended to this server via IMAP `APPEND`.
    pub fn appended(&self) -> Vec<AppendedMessage> {
        self.inner.lock().map(|g| g.appended.clone()).unwrap_or_default()
    }

    /// All `(source_mailbox, uid, dest_mailbox)` moves executed via IMAP `UID MOVE` / `UID COPY`.
    pub fn moved(&self) -> Vec<(String, u32, String)> {
        self.inner.lock().map(|g| g.moved.clone()).unwrap_or_default()
    }

    /// Whether `mailbox` currently holds `uid`.
    pub fn has_uid(&self, mailbox: &str, uid: u32) -> bool {
        self.inner.lock().ok().and_then(|g| g.mailboxes.get(mailbox).map(|m| m.contains_key(&uid))).unwrap_or(false)
    }

    /// Builds a real [`ImapProvider`] connected to this in-memory server (must be called inside
    /// a tokio runtime so each session spawns its server half).
    pub fn provider(&self, account: AccountId, email: &str) -> ImapProvider {
        let settings = ImapSettings {
            imap: Endpoint::new("fake.imap.example", 993, Security::Plain),
            smtp: Endpoint::new("fake.smtp.example", 465, Security::Plain),
            username: email.to_owned(),
        };
        let state = self.inner.clone();
        ImapProvider::new(account, settings, "test-secret".into()).with_stream_factory(move || {
            let (client, server) = tokio::io::duplex(65_536);
            let st = state.clone();
            tokio::spawn(async move {
                let _ = serve_session(server, st).await;
            });
            Ok(Stream::Duplex(client))
        })
    }
}

fn unquote(s: &str) -> String {
    let t = s.trim();
    if t.len() >= 2 && t.starts_with('"') && t.ends_with('"') {
        t[1..t.len() - 1].replace("\\\"", "\"").replace("\\\\", "\\")
    } else {
        t.to_owned()
    }
}

fn parse_first_arg(rest: &str) -> (String, &str) {
    let s = rest.trim_start();
    if let Some(after_open) = s.strip_prefix('"') {
        let mut out = String::new();
        let mut chars = after_open.char_indices();
        while let Some((idx, ch)) = chars.next() {
            if ch == '\\' {
                if let Some((_, esc)) = chars.next() {
                    out.push(esc);
                }
            } else if ch == '"' {
                return (out, after_open[idx + 1..].trim_start());
            } else {
                out.push(ch);
            }
        }
        (out, "")
    } else if let Some((tok, tail)) = s.split_once(' ') {
        (tok.to_owned(), tail.trim_start())
    } else {
        (s.to_owned(), "")
    }
}

async fn serve_session(stream: tokio::io::DuplexStream, state: Arc<Mutex<Inner>>) -> std::io::Result<()> {
    let (rd, mut wr) = tokio::io::split(stream);
    let mut reader = BufReader::new(rd);
    wr.write_all(b"* OK Fake IMAP4rev1 ready\r\n").await?;
    wr.flush().await?;

    let mut selected = String::from("INBOX");
    let mut line = String::new();

    loop {
        line.clear();
        let n = reader.read_line(&mut line).await?;
        if n == 0 {
            break;
        }
        let trimmed = line.trim_end_matches(['\r', '\n']);
        let Some((tag, rest)) = trimmed.split_once(' ') else {
            continue;
        };
        let (cmd, args) = rest.split_once(' ').unwrap_or((rest, ""));
        match cmd.to_ascii_uppercase().as_str() {
            "LOGIN" => {
                wr.write_all(format!("{tag} OK LOGIN completed\r\n").as_bytes()).await?;
            }
            "CAPABILITY" => {
                wr.write_all(b"* CAPABILITY IMAP4rev1 MOVE UIDPLUS\r\n").await?;
                wr.write_all(format!("{tag} OK CAPABILITY completed\r\n").as_bytes()).await?;
            }
            "LIST" => {
                let names: Vec<String> = state.lock().map(|g| g.mailboxes.keys().cloned().collect()).unwrap_or_default();
                for name in names {
                    let attrs = if name.eq_ignore_ascii_case("Archive") { "\\HasNoChildren \\Archive" } else { "\\HasNoChildren" };
                    wr.write_all(format!("* LIST ({attrs}) \"/\" \"{name}\"\r\n").as_bytes()).await?;
                }
                wr.write_all(format!("{tag} OK LIST completed\r\n").as_bytes()).await?;
            }
            "CREATE" => {
                let mb = unquote(args);
                if let Ok(mut g) = state.lock() {
                    g.mailboxes.entry(mb).or_default();
                }
                wr.write_all(format!("{tag} OK CREATE completed\r\n").as_bytes()).await?;
            }
            "EXAMINE" | "SELECT" => {
                selected = unquote(args);
                let exists = state.lock().ok().and_then(|g| g.mailboxes.get(&selected).map(BTreeMap::len)).unwrap_or(0);
                wr.write_all(format!("* {exists} EXISTS\r\n").as_bytes()).await?;
                wr.write_all(b"* OK [UIDVALIDITY 1] UIDs valid\r\n").await?;
                wr.write_all(b"* FLAGS (\\Seen \\Flagged \\Deleted \\Draft \\Answered)\r\n").await?;
                wr.write_all(format!("{tag} OK [READ-WRITE] {cmd} completed\r\n").as_bytes()).await?;
            }
            "UID" => {
                let (sub, sub_args) = args.split_once(' ').unwrap_or((args, ""));
                match sub.to_ascii_uppercase().as_str() {
                    "SEARCH" => {
                        let hits: Vec<u32> = if let Some(u_str) = sub_args.strip_prefix("UID ") {
                            let target: u32 = u_str.trim().parse().unwrap_or(0);
                            state
                                .lock()
                                .ok()
                                .and_then(|g| g.mailboxes.get(&selected).filter(|m| m.contains_key(&target)).map(|_| vec![target]))
                                .unwrap_or_default()
                        } else {
                            state
                                .lock()
                                .ok()
                                .and_then(|g| g.mailboxes.get(&selected).map(|m| m.keys().copied().collect()))
                                .unwrap_or_default()
                        };
                        if hits.is_empty() {
                            wr.write_all(b"* SEARCH\r\n").await?;
                        } else {
                            let list = hits.iter().map(u32::to_string).collect::<Vec<_>>().join(" ");
                            wr.write_all(format!("* SEARCH {list}\r\n").as_bytes()).await?;
                        }
                        wr.write_all(format!("{tag} OK SEARCH completed\r\n").as_bytes()).await?;
                    }
                    "FETCH" => {
                        let (uid_tok, _) = sub_args.split_once(' ').unwrap_or((sub_args, ""));
                        let uid: u32 = uid_tok.trim().parse().unwrap_or(0);
                        let raw = state.lock().ok().and_then(|g| g.mailboxes.get(&selected).and_then(|m| m.get(&uid).cloned()));
                        if let Some(bytes) = raw {
                            wr.write_all(format!("* 1 FETCH (UID {uid} BODY[] {{{}}}\r\n", bytes.len()).as_bytes()).await?;
                            wr.write_all(&bytes).await?;
                            wr.write_all(b")\r\n").await?;
                        }
                        wr.write_all(format!("{tag} OK FETCH completed\r\n").as_bytes()).await?;
                    }
                    "MOVE" => {
                        let (uid_tok, dest_raw) = sub_args.split_once(' ').unwrap_or((sub_args, ""));
                        let uid: u32 = uid_tok.trim().parse().unwrap_or(0);
                        let dest = unquote(dest_raw);
                        if let Ok(mut g) = state.lock()
                            && let Some(bytes) = g.mailboxes.get_mut(&selected).and_then(|m| m.remove(&uid))
                        {
                            let new_uid = g.next_uid;
                            g.next_uid += 1;
                            g.mailboxes.entry(dest.clone()).or_default().insert(new_uid, bytes);
                            g.moved.push((selected.clone(), uid, dest));
                        }
                        wr.write_all(b"* 1 EXPUNGE\r\n").await?;
                        wr.write_all(format!("{tag} OK MOVE completed\r\n").as_bytes()).await?;
                    }
                    "COPY" => {
                        let (uid_tok, dest_raw) = sub_args.split_once(' ').unwrap_or((sub_args, ""));
                        let uid: u32 = uid_tok.trim().parse().unwrap_or(0);
                        let dest = unquote(dest_raw);
                        if let Ok(mut g) = state.lock()
                            && let Some(bytes) = g.mailboxes.get(&selected).and_then(|m| m.get(&uid).cloned())
                        {
                            let new_uid = g.next_uid;
                            g.next_uid += 1;
                            g.mailboxes.entry(dest.clone()).or_default().insert(new_uid, bytes);
                            g.moved.push((selected.clone(), uid, dest));
                        }
                        wr.write_all(format!("{tag} OK COPY completed\r\n").as_bytes()).await?;
                    }
                    "STORE" => {
                        wr.write_all(format!("{tag} OK STORE completed\r\n").as_bytes()).await?;
                    }
                    "EXPUNGE" => {
                        let uid: u32 = sub_args.trim().parse().unwrap_or(0);
                        if let Ok(mut g) = state.lock()
                            && let Some(m) = g.mailboxes.get_mut(&selected)
                        {
                            m.remove(&uid);
                        }
                        wr.write_all(b"* 1 EXPUNGE\r\n").await?;
                        wr.write_all(format!("{tag} OK EXPUNGE completed\r\n").as_bytes()).await?;
                    }
                    _ => {
                        wr.write_all(format!("{tag} BAD unsupported UID command\r\n").as_bytes()).await?;
                    }
                }
            }
            "APPEND" => {
                let (mailbox, after_mb) = parse_first_arg(args);
                let (flags, after_flags) = if let Some(s) = after_mb.strip_prefix('(') {
                    if let Some((fl, tail)) = s.split_once(')') {
                        (format!("({fl})"), tail.trim_start())
                    } else {
                        (String::new(), after_mb)
                    }
                } else {
                    (String::new(), after_mb)
                };
                let lit_token = after_flags.rsplit(' ').next().unwrap_or("");
                let lit_inner = lit_token.trim_start_matches('{').trim_end_matches('}');
                let literal_plus = lit_inner.ends_with('+');
                let len: usize = lit_inner.trim_end_matches('+').parse().unwrap_or(0);

                let fault = state
                    .lock()
                    .map(|mut g| match &g.append_fault {
                        AppendFault::DropOnce => {
                            g.append_fault = AppendFault::None;
                            AppendFault::DropOnce
                        }
                        other => other.clone(),
                    })
                    .unwrap_or(AppendFault::None);

                match fault {
                    AppendFault::DropOnce => {
                        if !literal_plus {
                            wr.write_all(b"+ Ready for literal data\r\n").await?;
                            wr.flush().await?;
                        }
                        let mut discard = vec![0u8; len];
                        let _ = reader.read_exact(&mut discard).await;
                        let mut crlf = String::new();
                        let _ = reader.read_line(&mut crlf).await;
                        // Drop socket before OK so async-imap reports ConnectionLost (transient).
                        break;
                    }
                    AppendFault::Reject(msg) => {
                        wr.write_all(format!("{tag} NO {msg}\r\n").as_bytes()).await?;
                    }
                    AppendFault::None => {
                        if !literal_plus {
                            wr.write_all(b"+ Ready for literal data\r\n").await?;
                            wr.flush().await?;
                        }
                        let mut raw = vec![0u8; len];
                        reader.read_exact(&mut raw).await?;
                        let mut crlf = String::new();
                        let _ = reader.read_line(&mut crlf).await?;
                        if let Ok(mut g) = state.lock() {
                            let new_uid = g.next_uid;
                            g.next_uid += 1;
                            g.mailboxes.entry(mailbox.clone()).or_default().insert(new_uid, raw.clone());
                            g.appended.push(AppendedMessage { mailbox, flags, raw });
                        }
                        wr.write_all(format!("{tag} OK APPEND completed\r\n").as_bytes()).await?;
                    }
                }
            }
            "LOGOUT" => {
                wr.write_all(b"* BYE Fake IMAP logging out\r\n").await?;
                wr.write_all(format!("{tag} OK LOGOUT completed\r\n").as_bytes()).await?;
                wr.flush().await?;
                break;
            }
            _ => {
                wr.write_all(format!("{tag} OK\r\n").as_bytes()).await?;
            }
        }
        wr.flush().await?;
    }
    Ok(())
}
