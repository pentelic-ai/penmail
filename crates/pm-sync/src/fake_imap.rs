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

#[derive(Debug, Clone)]
enum IdleEvent {
    Line(String),
    Bye(String),
}

#[derive(Debug)]
struct Inner {
    mailboxes: BTreeMap<String, BTreeMap<u32, Vec<u8>>>,
    next_uid: u32,
    appended: Vec<AppendedMessage>,
    moved: Vec<(String, u32, String)>,
    append_fault: AppendFault,
    logins: usize,
    connections: usize,
    idle_count: usize,
    done_count: usize,
    commands: Vec<String>,
    xoauth2_payloads: Vec<String>,
    auth_reject: Option<String>,
    idle_entered: Arc<tokio::sync::Notify>,
    done_seen: Arc<tokio::sync::Notify>,
    inbox_changed: Arc<tokio::sync::Notify>,
    idle_events: tokio::sync::broadcast::Sender<IdleEvent>,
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
        let (idle_events, _) = tokio::sync::broadcast::channel(32);
        Self {
            inner: Arc::new(Mutex::new(Inner {
                mailboxes,
                next_uid: 100,
                appended: Vec::new(),
                moved: Vec::new(),
                append_fault: AppendFault::None,
                logins: 0,
                connections: 0,
                idle_count: 0,
                done_count: 0,
                commands: Vec::new(),
                xoauth2_payloads: Vec::new(),
                auth_reject: None,
                idle_entered: Arc::new(tokio::sync::Notify::new()),
                done_seen: Arc::new(tokio::sync::Notify::new()),
                inbox_changed: Arc::new(tokio::sync::Notify::new()),
                idle_events,
            })),
        }
    }

    /// Ensures `name` exists as a selectable mailbox.
    pub fn ensure_mailbox(&self, name: &str) {
        if let Ok(mut g) = self.inner.lock() {
            g.mailboxes.entry(name.to_owned()).or_default();
        }
    }

    /// Inserts a raw RFC 5322 message with `uid` into `mailbox` (and wakes any IDLE session on INBOX).
    pub fn insert_message(&self, mailbox: &str, uid: u32, raw: Vec<u8>) {
        let notify = if let Ok(mut g) = self.inner.lock() {
            g.mailboxes.entry(mailbox.to_owned()).or_default().insert(uid, raw);
            if uid >= g.next_uid {
                g.next_uid = uid + 1;
            }
            mailbox.eq_ignore_ascii_case("INBOX").then(|| g.inbox_changed.clone())
        } else {
            None
        };
        if let Some(n) = notify {
            n.notify_waiters();
        }
    }

    /// Number of IMAP `LOGIN` commands handled so far.
    pub fn login_count(&self) -> usize {
        self.inner.lock().map(|g| g.logins).unwrap_or(0)
    }

    /// Number of IMAP `IDLE` commands entered so far.
    pub fn idle_count(&self) -> usize {
        self.inner.lock().map(|g| g.idle_count).unwrap_or(0)
    }

    /// Number of `DONE` commands received so far.
    pub fn done_count(&self) -> usize {
        self.inner.lock().map(|g| g.done_count).unwrap_or(0)
    }

    /// Total IMAP connections opened to this fake server.
    pub fn connection_count(&self) -> usize {
        self.inner.lock().map(|g| g.connections).unwrap_or(0)
    }

    /// Every IMAP command verb received across all sessions (uppercase, including `DONE`).
    pub fn commands(&self) -> Vec<String> {
        self.inner.lock().map(|g| g.commands.clone()).unwrap_or_default()
    }

    /// Decoded SASL XOAUTH2 payloads sent to `AUTHENTICATE XOAUTH2`.
    pub fn xoauth2_payloads(&self) -> Vec<String> {
        self.inner.lock().map(|g| g.xoauth2_payloads.clone()).unwrap_or_default()
    }

    /// Makes `AUTHENTICATE` reply `NO <reason>` when `Some`.
    pub fn set_auth_reject(&self, reason: Option<String>) {
        if let Ok(mut g) = self.inner.lock() {
            g.auth_reject = reason;
        }
    }

    /// Injects `* <count> EXISTS` into every currently idling session.
    pub fn inject_exists(&self, count: u32) {
        if let Ok(g) = self.inner.lock() {
            let _ = g.idle_events.send(IdleEvent::Line(format!("* {count} EXISTS")));
        }
    }

    /// Injects `* <seq> EXPUNGE` into every currently idling session.
    pub fn inject_expunge(&self, seq: u32) {
        if let Ok(g) = self.inner.lock() {
            let _ = g.idle_events.send(IdleEvent::Line(format!("* {seq} EXPUNGE")));
        }
    }

    /// Injects `* BYE` and drops every currently idling session.
    pub fn inject_bye(&self) {
        if let Ok(g) = self.inner.lock() {
            let _ = g.idle_events.send(IdleEvent::Bye("* BYE Server closing connection".into()));
        }
    }

    /// Waits until at least `target` `DONE` commands have been received.
    pub async fn wait_for_done(&self, target: usize) {
        loop {
            let notify = {
                let Ok(g) = self.inner.lock() else { return };
                if g.done_count >= target {
                    return;
                }
                g.done_seen.clone()
            };
            notify.notified().await;
        }
    }

    /// Returns a stream factory wired to this fake IMAP server (for [`crate::graph::doorbell::Doorbell`]).
    pub fn stream_factory(&self) -> impl Fn() -> crate::Result<Stream> + Send + Sync + 'static {
        let state = self.inner.clone();
        move || {
            let (client, server) = tokio::io::duplex(65_536);
            let st = state.clone();
            tokio::spawn(async move {
                let _ = serve_session(server, st).await;
            });
            Ok(Stream::Duplex(client))
        }
    }

    /// Waits until at least `target` IDLE sessions have entered the idling state.
    pub async fn wait_for_idle(&self, target: usize) {
        loop {
            let notify = {
                let Ok(g) = self.inner.lock() else { return };
                if g.idle_count >= target {
                    return;
                }
                g.idle_entered.clone()
            };
            notify.notified().await;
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

fn parse_uid_set(spec: &str, all: &[u32]) -> Vec<u32> {
    let mut out = Vec::new();
    for part in spec.split(',') {
        let p = part.trim();
        if let Some((a, b)) = p.split_once(':') {
            let start: u32 = a.trim().parse().unwrap_or(1);
            let end: u32 = if b.trim() == "*" { u32::MAX } else { b.trim().parse().unwrap_or(start) };
            let (lo, hi) = if start <= end { (start, end) } else { (end, start) };
            for &u in all {
                if u >= lo && u <= hi && !out.contains(&u) {
                    out.push(u);
                }
            }
        } else if let Ok(u) = p.parse::<u32>()
            && all.contains(&u)
            && !out.contains(&u)
        {
            out.push(u);
        }
    }
    out
}

fn header_slice(raw: &[u8]) -> &[u8] {
    if let Some(pos) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
        &raw[..pos + 4]
    } else if let Some(pos) = raw.windows(2).position(|w| w == b"\n\n") {
        &raw[..pos + 2]
    } else {
        raw
    }
}

async fn write_fetch_entries<W: AsyncWriteExt + Unpin>(wr: &mut W, entries: &[(usize, u32, Vec<u8>)], query: &str) -> std::io::Result<()> {
    let upper = query.to_ascii_uppercase();
    for (seq, uid, raw) in entries {
        if upper.contains("HEADER") {
            let hdr = header_slice(raw);
            wr.write_all(
                format!("* {seq} FETCH (UID {uid} FLAGS () RFC822.SIZE {} BODY[HEADER] {{{}}}\r\n", raw.len(), hdr.len()).as_bytes(),
            )
            .await?;
            wr.write_all(hdr).await?;
            wr.write_all(b")\r\n").await?;
        } else if upper.contains("BODY.PEEK[]") || upper.contains("BODY[]") {
            wr.write_all(format!("* {seq} FETCH (UID {uid} BODY[] {{{}}}\r\n", raw.len()).as_bytes()).await?;
            wr.write_all(raw).await?;
            wr.write_all(b")\r\n").await?;
        } else {
            wr.write_all(format!("* {seq} FETCH (UID {uid} FLAGS ())\r\n").as_bytes()).await?;
        }
    }
    Ok(())
}

async fn serve_session(stream: tokio::io::DuplexStream, state: Arc<Mutex<Inner>>) -> std::io::Result<()> {
    if let Ok(mut g) = state.lock() {
        g.connections += 1;
    }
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
        let cmd_upper = cmd.to_ascii_uppercase();
        if let Ok(mut g) = state.lock() {
            g.commands.push(cmd_upper.clone());
        }
        match cmd_upper.as_str() {
            "AUTHENTICATE" => {
                use base64::Engine as _;
                let (_mech, ir) = args.split_once(' ').unwrap_or((args, ""));
                let b64 = if !ir.trim().is_empty() {
                    ir.trim().to_owned()
                } else {
                    wr.write_all(b"+ \r\n").await?;
                    wr.flush().await?;
                    let mut resp_line = String::new();
                    let rn = reader.read_line(&mut resp_line).await?;
                    if rn == 0 {
                        break;
                    }
                    resp_line.trim().to_owned()
                };
                let decoded = base64::engine::general_purpose::STANDARD
                    .decode(b64.as_bytes())
                    .ok()
                    .and_then(|bytes| String::from_utf8(bytes).ok())
                    .unwrap_or_default();
                let reject = if let Ok(mut g) = state.lock() {
                    g.logins += 1;
                    g.xoauth2_payloads.push(decoded);
                    g.auth_reject.clone()
                } else {
                    None
                };
                if let Some(reason) = reject {
                    wr.write_all(format!("{tag} NO {reason}\r\n").as_bytes()).await?;
                } else {
                    wr.write_all(format!("{tag} OK AUTHENTICATE completed\r\n").as_bytes()).await?;
                }
            }
            "LOGIN" => {
                if let Ok(mut g) = state.lock() {
                    g.logins += 1;
                }
                wr.write_all(format!("{tag} OK LOGIN completed\r\n").as_bytes()).await?;
            }
            "CAPABILITY" => {
                wr.write_all(b"* CAPABILITY IMAP4rev1 AUTH=XOAUTH2 SASL-IR MOVE UIDPLUS IDLE\r\n").await?;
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
                let (exists, uid_next) = state
                    .lock()
                    .ok()
                    .and_then(|g| g.mailboxes.get(&selected).map(|m| (m.len(), m.keys().next_back().map(|u| u + 1).unwrap_or(1))))
                    .unwrap_or((0, 1));
                wr.write_all(format!("* {exists} EXISTS\r\n").as_bytes()).await?;
                wr.write_all(b"* OK [UIDVALIDITY 1] UIDs valid\r\n").await?;
                wr.write_all(format!("* OK [UIDNEXT {uid_next}] Predicted next UID\r\n").as_bytes()).await?;
                wr.write_all(b"* FLAGS (\\Seen \\Flagged \\Deleted \\Draft \\Answered)\r\n").await?;
                let access = if cmd_upper == "EXAMINE" { "READ-ONLY" } else { "READ-WRITE" };
                wr.write_all(format!("{tag} OK [{access}] {cmd} completed\r\n").as_bytes()).await?;
            }
            "IDLE" => {
                let (idle_entered, inbox_changed, mut idle_rx) = {
                    let Ok(mut g) = state.lock() else { break };
                    let rx = g.idle_events.subscribe();
                    g.idle_count += 1;
                    (g.idle_entered.clone(), g.inbox_changed.clone(), rx)
                };
                wr.write_all(b"+ idling\r\n").await?;
                wr.flush().await?;
                idle_entered.notify_waiters();
                let mut done_line = String::new();
                loop {
                    done_line.clear();
                    tokio::select! {
                        res = reader.read_line(&mut done_line) => {
                            let n = res?;
                            if n == 0 {
                                return Ok(());
                            }
                            if done_line.trim().eq_ignore_ascii_case("DONE") {
                                let done_notify = if let Ok(mut g) = state.lock() {
                                    g.commands.push("DONE".into());
                                    g.done_count += 1;
                                    Some(g.done_seen.clone())
                                } else {
                                    None
                                };
                                wr.write_all(format!("{tag} OK IDLE terminated\r\n").as_bytes()).await?;
                                wr.flush().await?;
                                if let Some(n) = done_notify {
                                    n.notify_waiters();
                                }
                                break;
                            }
                        }
                        () = inbox_changed.notified() => {
                            let exists = state.lock().ok().and_then(|g| g.mailboxes.get(&selected).map(BTreeMap::len)).unwrap_or(0);
                            wr.write_all(format!("* {exists} EXISTS\r\n").as_bytes()).await?;
                            wr.flush().await?;
                        }
                        ev = idle_rx.recv() => {
                            match ev {
                                Ok(IdleEvent::Line(l)) => {
                                    wr.write_all(format!("{l}\r\n").as_bytes()).await?;
                                    wr.flush().await?;
                                }
                                Ok(IdleEvent::Bye(l)) => {
                                    wr.write_all(format!("{l}\r\n").as_bytes()).await?;
                                    wr.flush().await?;
                                    return Ok(());
                                }
                                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                                Err(tokio::sync::broadcast::error::RecvError::Closed) => return Ok(()),
                            }
                        }
                    }
                }
            }
            "FETCH" => {
                let (seq_tok, query) = args.split_once(' ').unwrap_or((args, ""));
                let entries: Vec<(usize, u32, Vec<u8>)> = state
                    .lock()
                    .ok()
                    .and_then(|g| {
                        let m = g.mailboxes.get(&selected)?;
                        let all: Vec<(usize, u32, Vec<u8>)> = m.iter().enumerate().map(|(i, (&u, raw))| (i + 1, u, raw.clone())).collect();
                        let seqs: Vec<u32> = (1..=all.len() as u32).collect();
                        let wanted = parse_uid_set(seq_tok, &seqs);
                        Some(all.into_iter().filter(|(seq, _, _)| wanted.contains(&(*seq as u32))).collect())
                    })
                    .unwrap_or_default();
                write_fetch_entries(&mut wr, &entries, query).await?;
                wr.write_all(format!("{tag} OK FETCH completed\r\n").as_bytes()).await?;
            }
            "UID" => {
                let (sub, sub_args) = args.split_once(' ').unwrap_or((args, ""));
                match sub.to_ascii_uppercase().as_str() {
                    "SEARCH" => {
                        let hits: Vec<u32> = if let Some(spec) = sub_args.strip_prefix("UID ") {
                            state
                                .lock()
                                .ok()
                                .and_then(|g| {
                                    let keys: Vec<u32> = g.mailboxes.get(&selected)?.keys().copied().collect();
                                    Some(parse_uid_set(spec.trim(), &keys))
                                })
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
                        let (uid_tok, query) = sub_args.split_once(' ').unwrap_or((sub_args, ""));
                        let entries: Vec<(usize, u32, Vec<u8>)> = state
                            .lock()
                            .ok()
                            .and_then(|g| {
                                let m = g.mailboxes.get(&selected)?;
                                let keys: Vec<u32> = m.keys().copied().collect();
                                let wanted = parse_uid_set(uid_tok.trim(), &keys);
                                Some(
                                    m.iter()
                                        .enumerate()
                                        .filter(|(_, (u, _))| wanted.contains(u))
                                        .map(|(i, (&u, raw))| (i + 1, u, raw.clone()))
                                        .collect(),
                                )
                            })
                            .unwrap_or_default();
                        write_fetch_entries(&mut wr, &entries, query).await?;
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
