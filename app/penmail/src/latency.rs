//! Debug-only delivery latency logging (`PENMAIL_LATENCY_LOG`, DESIGN.md §7.2).
//!
//! Strictly compiled out in release builds (`#[cfg(debug_assertions)]`) and strictly filtered to
//! probe messages whose subject starts with `[pm-latency ` (tag matching only). Never logs mail
//! content, addresses, or non-probe subjects.

use pm_core::{AccountId, MessageMeta};

/// Parsed tag from a latency probe subject `[pm-latency <uuid> <t_send_unix_ms>]`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProbeTag {
    pub tag: String,
    pub t_send_ms: Option<i64>,
}

/// Extracts `(tag, t_send_ms)` only when `subject` starts with `[pm-latency ` and has a closing `]`.
pub fn parse_probe_tag(subject: &str) -> Option<ProbeTag> {
    let rest = subject.strip_prefix("[pm-latency ")?;
    let end = rest.find(']')?;
    let inside = rest[..end].trim();
    let mut parts = inside.split_whitespace();
    let tag = parts.next()?.to_owned();
    if tag.is_empty() {
        return None;
    }
    let t_send_ms = parts.next().and_then(|s| s.parse::<i64>().ok());
    Some(ProbeTag { tag, t_send_ms })
}

#[cfg(debug_assertions)]
mod inner {
    use std::collections::HashMap;
    use std::fs::OpenOptions;
    use std::io::Write;
    use std::path::{Path, PathBuf};
    use std::sync::{Mutex, OnceLock};
    use std::time::{SystemTime, UNIX_EPOCH};

    use pm_core::{AccountId, MessageId, MessageMeta};

    use super::parse_probe_tag;

    #[derive(Default)]
    struct Tracker {
        last_ring_ms: HashMap<AccountId, i64>,
        delta_by_msg: HashMap<MessageId, (i64, Option<i64>)>,
    }

    static TRACKER: OnceLock<Mutex<Tracker>> = OnceLock::new();
    static FILE_LOCK: OnceLock<Mutex<()>> = OnceLock::new();

    fn tracker() -> &'static Mutex<Tracker> {
        TRACKER.get_or_init(|| Mutex::new(Tracker::default()))
    }

    fn log_path() -> Option<PathBuf> {
        let val = std::env::var_os("PENMAIL_LATENCY_LOG")?;
        if val.is_empty() { None } else { Some(PathBuf::from(val)) }
    }

    fn now_ms() -> i64 {
        SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
    }

    fn append_line(path: &Path, line: &str) {
        let _guard = FILE_LOCK.get_or_init(|| Mutex::new(())).lock();
        if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(path) {
            let _ = writeln!(f, "{line}");
        }
    }

    pub fn record_ring(account: &AccountId) {
        if log_path().is_none() {
            return;
        }
        let t = now_ms();
        if let Ok(mut g) = tracker().lock() {
            g.last_ring_ms.insert(account.clone(), t);
        }
    }

    pub fn record_delta_returned(account: &AccountId, fresh: &[MessageMeta], from_ring: bool) {
        let Some(path) = log_path() else { return };
        record_delta_to_path(&path, account, fresh, from_ring);
    }

    pub(super) fn record_delta_to_path(path: &Path, account: &AccountId, fresh: &[MessageMeta], from_ring: bool) {
        let t_delta = now_ms();
        let t_ring = if from_ring { tracker().lock().ok().and_then(|g| g.last_ring_ms.get(account).copied()) } else { None };
        for msg in fresh {
            let Some(probe) = parse_probe_tag(&msg.subject) else { continue };
            if let Ok(mut g) = tracker().lock() {
                if g.delta_by_msg.len() > 1024 {
                    g.delta_by_msg.clear();
                }
                g.delta_by_msg.insert(msg.id.clone(), (t_delta, t_ring));
            }
            let provider_id = msg.remote_id.as_deref().unwrap_or(msg.id.as_str());
            let line = serde_json::json!({
                "event": "delta",
                "tag": probe.tag,
                "t_send_ms": probe.t_send_ms,
                "t_accepted_ms": msg.date * 1000,
                "t_ring_ms": t_ring,
                "t_delta_returned_ms": t_delta,
                "provider_id": provider_id,
            });
            append_line(path, &line.to_string());
        }
    }

    pub fn record_banner_posted(msg: &MessageMeta) {
        let Some(path) = log_path() else { return };
        record_banner_to_path(&path, msg);
    }

    pub(super) fn record_banner_to_path(path: &Path, msg: &MessageMeta) {
        let Some(probe) = parse_probe_tag(&msg.subject) else { return };
        let t_banner = now_ms();
        let (t_delta, t_ring) = tracker().lock().ok().and_then(|mut g| g.delta_by_msg.remove(&msg.id)).unzip();
        let t_ring = t_ring.flatten();
        let provider_id = msg.remote_id.as_deref().unwrap_or(msg.id.as_str());
        let line = serde_json::json!({
            "event": "banner",
            "tag": probe.tag,
            "t_send_ms": probe.t_send_ms,
            "t_accepted_ms": msg.date * 1000,
            "t_ring_ms": t_ring,
            "t_delta_returned_ms": t_delta,
            "t_banner_posted_ms": t_banner,
            "provider_id": provider_id,
        });
        append_line(path, &line.to_string());
    }
}

/// Records the timestamp of a doorbell or IDLE ring for `account` (debug + `PENMAIL_LATENCY_LOG` only).
pub fn record_ring(account: &AccountId) {
    #[cfg(debug_assertions)]
    inner::record_ring(account);
    #[cfg(not(debug_assertions))]
    let _ = account;
}

/// Logs `t_delta_returned` for any fresh probe message matching `[pm-latency …]` (debug only).
pub fn record_delta_returned(account: &AccountId, fresh: &[MessageMeta], from_ring: bool) {
    #[cfg(debug_assertions)]
    inner::record_delta_returned(account, fresh, from_ring);
    #[cfg(not(debug_assertions))]
    let _ = (account, fresh, from_ring);
}

/// Logs `t_banner_posted` for any notification banner matching `[pm-latency …]` (debug only).
pub fn record_banner_posted(msg: &MessageMeta) {
    #[cfg(debug_assertions)]
    inner::record_banner_posted(msg);
    #[cfg(not(debug_assertions))]
    let _ = msg;
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use pm_core::{AccountId, Address, Flags, MailboxId, MessageId, MessageMeta, ThreadId};

    use super::*;

    fn sample_msg(subject: &str) -> MessageMeta {
        MessageMeta {
            id: MessageId::new("g1/graph/msg-1"),
            account: AccountId::new("g1"),
            mailbox: MailboxId::for_remote(&AccountId::new("g1"), "INBOX"),
            uid: 0,
            remote_id: Some("AQMk-remote-1".into()),
            message_id: Some("m1@probe.example".into()),
            in_reply_to: None,
            references: vec![],
            thread: ThreadId::new("conv:1"),
            from: Some(Address::new(Some("Alex Rivera"), "alex@northwind.example")),
            to: vec![Address::new(None, "support@fernhill.example")],
            cc: vec![],
            subject: subject.into(),
            snippet: "Sensitive body snippet that must never be logged".into(),
            date: 1_733_590_000,
            flags: Flags::default(),
            size: 128,
            has_attachments: false,
        }
    }

    #[test]
    fn parse_probe_tag_matches_only_pm_latency_prefix() {
        assert_eq!(
            parse_probe_tag("[pm-latency 550e8400-e29b 1733590000123]"),
            Some(ProbeTag { tag: "550e8400-e29b".into(), t_send_ms: Some(1_733_590_000_123) })
        );
        assert_eq!(parse_probe_tag("[pm-latency probe-only]"), Some(ProbeTag { tag: "probe-only".into(), t_send_ms: None }));
        assert_eq!(parse_probe_tag("Quarterly invoice"), None);
        assert_eq!(parse_probe_tag("Re: [pm-latency abc 123]"), None);
        assert_eq!(parse_probe_tag("[pm-latency ]"), None);
    }

    #[cfg(debug_assertions)]
    #[test]
    fn latency_log_records_only_probe_tags_and_never_mail_content() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("latency.jsonl");
        let acct = AccountId::new("g1");
        let normal = sample_msg("Confidential contract review");
        let probe = sample_msg("[pm-latency uuid-42 1733590000100] extra ignored text");

        inner::record_delta_to_path(&path, &acct, &[normal.clone(), probe.clone()], false);
        inner::record_banner_to_path(&path, &normal);
        inner::record_banner_to_path(&path, &probe);

        let raw = std::fs::read_to_string(&path).unwrap();
        let lines: Vec<&str> = raw.lines().collect();
        assert_eq!(lines.len(), 2, "only the probe delta and probe banner should be logged");
        assert!(!raw.contains("Confidential"));
        assert!(!raw.contains("Sensitive body snippet"));
        assert!(!raw.contains("alex@northwind.example"));
        assert!(!raw.contains("extra ignored text"));

        let delta: serde_json::Value = serde_json::from_str(lines[0]).unwrap();
        assert_eq!(delta["event"], "delta");
        assert_eq!(delta["tag"], "uuid-42");
        assert_eq!(delta["t_send_ms"], 1_733_590_000_100i64);
        assert_eq!(delta["t_accepted_ms"], 1_733_590_000_000i64);
        assert_eq!(delta["provider_id"], "AQMk-remote-1");

        let banner: serde_json::Value = serde_json::from_str(lines[1]).unwrap();
        assert_eq!(banner["event"], "banner");
        assert_eq!(banner["tag"], "uuid-42");
        assert!(banner["t_delta_returned_ms"].as_i64().is_some());
        assert!(banner["t_banner_posted_ms"].as_i64().is_some());
    }
}
