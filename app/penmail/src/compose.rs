//! The compose window's state: building a new message, a reply, a reply-all or a forward,
//! picking the From identity (the address a thread landed on), saving the draft locally and
//! the undo-send window.

use pm_core::compose::{
    format_addresses, forward_block, forward_subject, quote, reply_all_recipients, reply_recipients, reply_references, reply_subject,
};
use pm_core::{Account, AccountId, Address, Draft, DraftKind, DraftState, Identity, MessageMeta};
use rune::TextEdit;

/// How long a sent message waits before it really goes out (undo send).
pub const UNDO_SECS: i64 = 10;

/// One address the From picker offers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FromChoice {
    pub account: AccountId,
    pub address: Address,
    pub color: u8,
    /// Where it lives ("IMAP · imap.fernhill.example"), for the picker.
    pub detail: String,
}

/// The compose window.
#[derive(Clone, Debug)]
pub struct Compose {
    pub id: String,
    pub kind: DraftKind,
    pub choices: Vec<FromChoice>,
    /// Index into `choices`.
    pub from: usize,
    /// The address the thread was received on, when this answers one ("Received here").
    pub received_on: Option<String>,
    pub from_open: bool,
    pub to: TextEdit,
    pub cc: TextEdit,
    pub bcc: TextEdit,
    pub show_cc: bool,
    pub subject: TextEdit,
    pub body: TextEdit,
    pub in_reply_to: Option<String>,
    pub references: Vec<String>,
    pub source: Option<pm_core::MessageId>,
    pub error: Option<String>,
    /// What was last written to the store, to skip saves with nothing new.
    pub saved: Option<String>,
    pub saved_at: Option<i64>,
    /// The send-later picker is open (Plus).
    pub later_open: bool,
    /// Which way the From address last rolled: 1 to a later identity, −1 to an earlier one.
    pub from_dir: i8,
    /// Reopened by undo send: the window rewinds into place with a "draft restored" chip,
    /// shown until the draft is edited (this is its fingerprint then).
    pub restored: Option<String>,
    /// Follow-up reminder if no reply in N days (Plus, lead decision 6).
    pub follow_up_days: Option<u32>,
    /// The follow-up reminder picker is open.
    pub follow_up_open: bool,
}

/// A sent message inside its undo window.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pending {
    pub draft: String,
    pub from: String,
    /// Unix seconds when it goes out.
    pub send_at: i64,
}

/// What the status toast shows after a send.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    Sent { from: String },
    Failed { from: String, error: String },
}

impl Compose {
    fn blank(choices: Vec<FromChoice>, from: usize, kind: DraftKind) -> Self {
        Self {
            id: new_id(),
            kind,
            choices,
            from,
            received_on: None,
            from_open: false,
            later_open: false,
            from_dir: 0,
            restored: None,
            follow_up_days: None,
            follow_up_open: false,
            to: TextEdit::new(""),
            cc: TextEdit::new(""),
            bcc: TextEdit::new(""),
            show_cc: false,
            subject: TextEdit::new(""),
            body: TextEdit::new("").with_return_inserts_newline(true),
            in_reply_to: None,
            references: Vec::new(),
            source: None,
            error: None,
            saved: None,
            saved_at: None,
        }
    }

    /// A new message from the account the person is looking at (or the first one).
    pub fn new_message(choices: Vec<FromChoice>, account: Option<&AccountId>) -> Self {
        let from = account.and_then(|a| choices.iter().position(|c| &c.account == a)).unwrap_or(0);
        let mut c = Self::blank(choices, from, DraftKind::New);
        c.append_signature(None);
        c
    }

    /// A reply, reply-all or forward to `m`. `body` is the original's plain text, `identity` the
    /// store's pick for the address it was received on ([`pm_store::Store::reply_identity`]).
    pub fn answer(kind: DraftKind, choices: Vec<FromChoice>, m: &MessageMeta, body: &str, identity: Option<&Identity>, when: &str) -> Self {
        let from = identity
            .and_then(|i| choices.iter().position(|c| c.account == i.account && c.address.email.eq_ignore_ascii_case(&i.email)))
            .or_else(|| choices.iter().position(|c| c.account == m.account))
            .unwrap_or(0);
        let mut c = Self::blank(choices, from, kind);
        c.received_on = c.choices.get(from).filter(|ch| ch.account == m.account).map(|ch| ch.address.email.clone());
        c.source = Some(m.id.clone());
        let own: Vec<String> = c.choices.iter().filter(|ch| ch.account == m.account).map(|ch| ch.address.email.clone()).collect();
        let own: Vec<&str> = own.iter().map(String::as_str).collect();
        let sender = m.from.as_ref().map(|f| f.display().to_owned()).unwrap_or_else(|| "someone".into());
        match kind {
            DraftKind::Reply | DraftKind::ReplyAll => {
                let (to, cc) =
                    if kind == DraftKind::ReplyAll { reply_all_recipients(m, &own) } else { (reply_recipients(m, &own), Vec::new()) };
                c.to = TextEdit::new(format_addresses(&to));
                c.show_cc = !cc.is_empty();
                c.cc = TextEdit::new(format_addresses(&cc));
                c.subject = TextEdit::new(reply_subject(&m.subject));
                c.in_reply_to = m.message_id.clone();
                c.references = reply_references(m);
                let quoted = quote(&format!("On {when}, {sender} wrote:"), body);
                c.body = TextEdit::new(format!("\n\n{quoted}")).with_return_inserts_newline(true);
            }
            DraftKind::Forward => {
                c.subject = TextEdit::new(forward_subject(&m.subject));
                c.body = TextEdit::new(format!("\n\n{}", forward_block(m, when, body))).with_return_inserts_newline(true);
            }
            DraftKind::New => {}
        }
        c.append_signature(Some(2));
        c.body.set_caret(0);
        c
    }

    /// Reopens a saved draft (after an undo, or from Drafts).
    pub fn from_draft(choices: Vec<FromChoice>, d: &Draft) -> Self {
        let from = choices
            .iter()
            .position(|c| c.account == d.account && c.address.email.eq_ignore_ascii_case(&d.from.email))
            .or_else(|| choices.iter().position(|c| c.account == d.account))
            .unwrap_or(0);
        let mut c = Self::blank(choices, from, d.kind);
        c.id = d.id.clone();
        c.to = TextEdit::new(d.to.clone());
        c.cc = TextEdit::new(d.cc.clone());
        c.bcc = TextEdit::new(d.bcc.clone());
        c.show_cc = !d.cc.is_empty() || !d.bcc.is_empty();
        c.subject = TextEdit::new(d.subject.clone());
        c.body = TextEdit::new(d.body.clone()).with_return_inserts_newline(true);
        c.in_reply_to = d.in_reply_to.clone();
        c.references = d.references.clone();
        c.source = d.source.clone();
        c.error = d.error.clone();
        c.saved = Some(c.fingerprint());
        c.saved_at = Some(d.updated_at);
        c
    }

    /// Adds `-- \nName` under the body (at the end for new mail, above the quote for replies).
    fn append_signature(&mut self, at_line: Option<usize>) {
        let Some(sig) = self.choice().and_then(|c| c.address.name.clone()) else { return };
        let block = format!("\n\n-- \n{sig}");
        let text = &self.body.text;
        let new = match at_line {
            // Replies start with two empty lines; the signature sits between them and the quote.
            Some(_) => format!("{block}{text}"),
            None => format!("{text}{block}"),
        };
        self.body = TextEdit::new(new).with_return_inserts_newline(true);
        self.body.set_caret(0);
    }

    pub fn choice(&self) -> Option<&FromChoice> {
        self.choices.get(self.from)
    }

    pub fn title(&self) -> &'static str {
        match self.kind {
            DraftKind::New => "New message",
            DraftKind::Reply => "Reply",
            DraftKind::ReplyAll => "Reply all",
            DraftKind::Forward => "Forward",
        }
    }

    /// The draft as stored.
    pub fn draft(&self, now: i64) -> Option<Draft> {
        let ch = self.choice()?;
        Some(Draft {
            id: self.id.clone(),
            account: ch.account.clone(),
            kind: self.kind,
            from: ch.address.clone(),
            to: self.to.text.trim().to_owned(),
            cc: self.cc.text.trim().to_owned(),
            bcc: self.bcc.text.trim().to_owned(),
            subject: self.subject.text.clone(),
            body: self.body.text.clone(),
            in_reply_to: self.in_reply_to.clone(),
            references: self.references.clone(),
            source: self.source.clone(),
            state: DraftState::Draft,
            send_at: None,
            error: None,
            updated_at: now,
        })
    }

    /// Everything a save would write, to tell whether anything changed.
    pub fn fingerprint(&self) -> String {
        let from = self.choice().map(|c| format!("{}|{}", c.account, c.address.email)).unwrap_or_default();
        [from.as_str(), &self.to.text, &self.cc.text, &self.bcc.text, &self.subject.text, &self.body.text].join("\u{1f}")
    }

    pub fn dirty(&self) -> bool {
        self.saved.as_deref() != Some(self.fingerprint().as_str())
    }

    /// Checks recipients before queueing; the message says what's wrong.
    pub fn validate(&self) -> Result<(), String> {
        let d = self.draft(0).ok_or("add a mailbox to send from")?;
        pm_sync::Outgoing::from_draft(&d).map(|_| ()).map_err(|e| e.to_string())
    }
}

/// Every address the person can send as: each account's identities, else its own address.
pub fn from_choices(accounts: &[Account], identities: impl Fn(&AccountId) -> Vec<Identity>) -> Vec<FromChoice> {
    let mut out = Vec::new();
    for a in accounts {
        let detail = match (a.provider, &a.imap) {
            (pm_core::ProviderKind::Imap, Some(s)) => format!("IMAP · {}", s.smtp.host),
            (pm_core::ProviderKind::Graph, _) => "Microsoft 365".into(),
            (pm_core::ProviderKind::Resend, _) => "Resend Inboxes".into(),
            (p, _) => p.as_str().to_owned(),
        };
        let ids = identities(&a.id);
        if ids.is_empty() {
            out.push(FromChoice {
                account: a.id.clone(),
                address: Address::new(a.display_name.as_deref(), a.email.clone()),
                color: a.color,
                detail: detail.clone(),
            });
        }
        for i in ids {
            out.push(FromChoice {
                account: a.id.clone(),
                address: Address::new(i.name.as_deref().or(a.display_name.as_deref()), i.email.clone()),
                color: a.color,
                detail: detail.clone(),
            });
        }
    }
    out
}

fn new_id() -> String {
    format!("draft-{}", pm_crypto::random_token(9).unwrap_or_else(|_| now().to_string()))
}

pub fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use pm_core::{Flags, MailboxId, MessageId, ThreadId};

    fn choices() -> Vec<FromChoice> {
        let mk = |acct: &str, name: &str, email: &str| FromChoice {
            account: AccountId::new(acct),
            address: Address::new(Some(name), email),
            color: 0,
            detail: "IMAP".into(),
        };
        vec![
            mk("north", "Alex Rivera", "alex@northwind.example"),
            mk("fern", "Fernhill Support", "support@fernhill.example"),
            mk("fern", "Alex at Fernhill", "alex@fernhill.example"),
        ]
    }

    fn incoming() -> MessageMeta {
        MessageMeta {
            id: MessageId::new("fern/INBOX/1/9"),
            account: AccountId::new("fern"),
            mailbox: MailboxId::new("fern/INBOX"),
            uid: 9,
            remote_id: None,
            message_id: Some("q3-3@lakeside.example".into()),
            in_reply_to: None,
            references: vec!["q3-1@lakeside.example".into()],
            thread: ThreadId::new("t"),
            from: Some(Address::new(Some("Mira Santos"), "mira@lakeside.example")),
            to: vec![Address::new(None, "support@fernhill.example")],
            cc: vec![Address::new(None, "alex@fernhill.example"), Address::new(None, "nina@lakeside.example")],
            subject: "Can't export report to PDF".into(),
            snippet: String::new(),
            date: 0,
            flags: Flags::default(),
            size: 0,
            has_attachments: false,
        }
    }

    #[test]
    fn reply_defaults_from_to_the_receiving_address() {
        let ident = Identity {
            id: 1,
            account: AccountId::new("fern"),
            email: "support@fernhill.example".into(),
            name: None,
            signature: None,
            is_default: false,
        };
        let c = Compose::answer(DraftKind::Reply, choices(), &incoming(), "Hi Alex,\nIt spins.", Some(&ident), "Fri 4 Dec");
        assert_eq!(c.choice().unwrap().address.email, "support@fernhill.example");
        assert_eq!(c.received_on.as_deref(), Some("support@fernhill.example"));
        assert_eq!(c.to.text, "Mira Santos <mira@lakeside.example>");
        assert_eq!(c.subject.text, "Re: Can't export report to PDF");
        assert_eq!(c.in_reply_to.as_deref(), Some("q3-3@lakeside.example"));
        assert_eq!(c.references, ["q3-1@lakeside.example", "q3-3@lakeside.example"]);
        assert!(c.body.text.contains("On Fri 4 Dec, Mira Santos wrote:\n> Hi Alex,\n> It spins."));
        assert!(c.body.text.starts_with("\n\n-- \nFernhill Support"), "{:?}", c.body.text);
        assert_eq!((c.body.anchor, c.body.focus), (0, 0));
    }

    #[test]
    fn reply_all_drops_every_own_address() {
        let c = Compose::answer(DraftKind::ReplyAll, choices(), &incoming(), "x", None, "Fri");
        // No identity from the store: falls back to the receiving account's first address.
        assert_eq!(c.choice().unwrap().account.as_str(), "fern");
        assert_eq!(c.to.text, "Mira Santos <mira@lakeside.example>");
        assert_eq!(c.cc.text, "nina@lakeside.example");
        assert!(c.show_cc);
    }

    #[test]
    fn forward_and_new() {
        let f = Compose::answer(DraftKind::Forward, choices(), &incoming(), "Body", None, "Fri");
        assert_eq!(f.subject.text, "Fwd: Can't export report to PDF");
        assert!(f.to.text.is_empty());
        assert!(f.in_reply_to.is_none());
        assert!(f.body.text.contains("---------- Forwarded message"));
        let n = Compose::new_message(choices(), Some(&AccountId::new("fern")));
        assert_eq!(n.choice().unwrap().address.email, "support@fernhill.example");
        assert_eq!(n.validate().unwrap_err(), "add at least one recipient");
    }

    #[test]
    fn drafts_round_trip_and_dirty_tracking() {
        let mut c = Compose::new_message(choices(), None);
        c.to = TextEdit::new("jordan@brightwater.example");
        c.subject = TextEdit::new("Portal access");
        assert!(c.dirty());
        let d = c.draft(42).unwrap();
        let back = Compose::from_draft(choices(), &d);
        assert!(!back.dirty());
        assert_eq!(back.id, c.id);
        assert_eq!(back.to.text, "jordan@brightwater.example");
        assert!(back.validate().is_ok());
    }
}
