//! Neutral sample mail for headless snapshots (`--scene inbox`): fictional people on
//! `.example` domains, matching the canvas's sample data. Never real accounts.

use pm_core::{
    Account, AccountId, Address, Endpoint, Flags, ImapSettings, MailboxId, MessageId, MessageMeta, ProviderKind, Security, ThreadId,
};
use pm_store::ListItem;

use crate::state::{AppState, Body, Phase};

const NOW: i64 = 1_796_395_260; // Fri 4 Dec 2026, 09:41 local in the samples.

struct Sample {
    account: usize,
    from: (&'static str, &'static str),
    subject: &'static str,
    snippet: &'static str,
    mins_ago: i64,
    unread: bool,
    thread: u32,
}

const ACCOUNTS: [(&str, &str, &str); 3] = [
    ("Fernhill support", "support@fernhill.example", "imap.fernhill.example"),
    ("Northwind billing", "billing@northwind.example", "imap.northwind.example"),
    ("Harbor alerts", "alerts@harbor.example", "imap.harbor.example"),
];

const SAMPLES: [Sample; 9] = [
    Sample {
        account: 0,
        from: ("Mira Santos", "mira@lakeside.example"),
        subject: "Can't export report to PDF",
        snippet: "Every time I click Export on the Q3 report it spins for about a minute and then nothing downloads.",
        mins_ago: 0,
        unread: true,
        thread: 3,
    },
    Sample {
        account: 1,
        from: ("Stripe", "payouts@stripe.example"),
        subject: "Your payout of $4,218.40 is on the way",
        snippet: "Expected to arrive Monday, Dec 7 in your account ending 4412.",
        mins_ago: 29,
        unread: true,
        thread: 1,
    },
    Sample {
        account: 0,
        from: ("Jordan Lee", "jordan@brightwater.example"),
        subject: "Re: Portal access for new team members",
        snippet: "Thanks Alex, the two new hires start Monday. Could you set them up before then?",
        mins_ago: 54,
        unread: true,
        thread: 5,
    },
    Sample {
        account: 2,
        from: ("Deploy bot", "alerts@harbor.example"),
        subject: "Deployment failed on harbor-web (main)",
        snippet: "Build step exited with code 1 · next build · Type error in app/page.tsx.",
        mins_ago: 99,
        unread: true,
        thread: 1,
    },
    Sample {
        account: 2,
        from: ("Resend", "hello@resend.example"),
        subject: "Domain lakeside.example verified",
        snippet: "SPF, DKIM and the return-path are all passing. You can start sending.",
        mins_ago: 131,
        unread: false,
        thread: 1,
    },
    Sample {
        account: 0,
        from: ("GitHub", "notifications@github.example"),
        subject: "[example/app] PR #8812 review requested",
        snippet: "@arivera requested your review on feat(mail): unified inbox list.",
        mins_ago: 60 * 24,
        unread: false,
        thread: 1,
    },
    Sample {
        account: 1,
        from: ("Theo Marsh", "theo@oakline.example"),
        subject: "Invoice #1042 question",
        snippet: "Quick one on the October invoice: is the hosting line monthly or annual?",
        mins_ago: 60 * 26,
        unread: false,
        thread: 2,
    },
    Sample {
        account: 2,
        from: ("Cloudflare", "noreply@cloudflare.example"),
        subject: "Your SSL certificate renews in 7 days",
        snippet: "No action needed. The edge certificate for lakeside.example renews automatically.",
        mins_ago: 60 * 50,
        unread: false,
        thread: 1,
    },
    Sample {
        account: 0,
        from: ("Nina Okoro", "nina@lakeside.example"),
        subject: "Thanks for the quick fix",
        snippet: "The upload works again on our side. Appreciate you jumping on it so fast.",
        mins_ago: 60 * 75,
        unread: false,
        thread: 1,
    },
];

fn accounts() -> Vec<Account> {
    ACCOUNTS
        .iter()
        .enumerate()
        .map(|(i, (name, email, host))| Account {
            id: AccountId::new(format!("sample-{i}")),
            provider: ProviderKind::Imap,
            email: (*email).into(),
            display_name: Some((*name).into()),
            color: [3u8, 1, 5][i],
            imap: Some(ImapSettings {
                imap: Endpoint::new(*host, 993, Security::Tls),
                smtp: Endpoint::new(host.replace("imap", "smtp"), 465, Security::Tls),
                username: (*email).into(),
            }),
            aliases: vec![],
        })
        .collect()
}

fn items(accounts: &[Account]) -> Vec<ListItem> {
    SAMPLES
        .iter()
        .enumerate()
        .map(|(n, s)| {
            let a = &accounts[s.account];
            let mb = MailboxId::for_remote(&a.id, "INBOX");
            let id = MessageId::imap(&mb, 1, 100 - n as u32);
            ListItem {
                meta: MessageMeta {
                    thread: ThreadId::new(id.as_str()),
                    id,
                    account: a.id.clone(),
                    mailbox: mb,
                    uid: 100 - n as u32,
                    remote_id: None,
                    message_id: None,
                    in_reply_to: None,
                    references: vec![],
                    from: Some(Address::new(Some(s.from.0), s.from.1)),
                    to: vec![Address::new(None, a.email.clone())],
                    cc: vec![],
                    subject: s.subject.into(),
                    snippet: s.snippet.into(),
                    date: NOW - s.mins_ago * 60,
                    flags: Flags { seen: !s.unread, ..Flags::default() },
                    size: 2048,
                    has_attachments: n == 0,
                },
                account_color: a.color,
                account_email: a.email.clone(),
                thread_count: s.thread,
            }
        })
        .collect()
}

/// The reader body for a sample message: its snippet as a short plain note.
pub fn body(item: &ListItem) -> Body {
    let first = item.meta.from.as_ref().map(|f| f.display().split(' ').next().unwrap_or("").to_owned()).unwrap_or_default();
    let text = if item.meta.subject == "Can't export report to PDF" {
        "Hi Alex,\n\nEvery time I click Export on the Q3 report it spins for about a minute and then nothing downloads. No email arrives either. I tried Chrome and Safari.\n\nWe have a filing at 2pm today, so anything you can do quickly would be a lifesaver.\n\nMira".to_owned()
    } else {
        format!("{}\n\n{first}", item.meta.snippet)
    };
    let earlier = if item.meta.subject == "Can't export report to PDF" {
        let mk = |n: u32, from: Address, snippet: &str| MessageMeta {
            id: MessageId::new(format!("{}-earlier-{n}", item.meta.id)),
            from: Some(from),
            snippet: snippet.into(),
            date: NOW - 3 * 86_400 - (2 - n as i64) * 3600,
            ..item.meta.clone()
        };
        vec![
            mk(
                0,
                Address::new(Some("Mira Santos"), "mira@lakeside.example"),
                "Hi, is there a size limit on exports? The Q3 report has 412 documents.",
            ),
            mk(
                1,
                Address::new(Some("You"), "support@fernhill.example"),
                "No hard limit. Large matters are bundled in the background and emailed when ready.",
            ),
        ]
    } else {
        Vec::new()
    };
    Body { id: Some(item.meta.id.clone()), html: None, text: Some(text), blocked_images: 0, earlier }
}

/// The fixed "now" the samples are relative to, so snapshots don't change by the hour.
pub fn now() -> i64 {
    NOW
}

/// Fills the state with the sample inbox.
pub fn inbox(s: &mut AppState) {
    s.sample = true;
    s.phase = Phase::Inbox;
    s.accounts = accounts();
    s.items = items(&s.accounts);
    s.sample_items = s.items.clone();
    s.unread = s.items.iter().filter(|i| i.meta.unread()).count() as u32;
    s.selected = Some(0);
    s.body = body(&s.items[0]);
    s.last_sync = Some(std::time::SystemTime::now());
}

/// The sample inbox repeated to `n` messages (perf checks on a long list).
pub fn big_inbox(s: &mut AppState, n: usize) {
    inbox(s);
    let base = s.items.clone();
    s.items = (0..n)
        .map(|k| {
            let mut it = base[k % base.len()].clone();
            let mb = it.meta.mailbox.clone();
            it.meta.id = MessageId::imap(&mb, 2, (n - k) as u32);
            it.meta.thread = ThreadId::new(it.meta.id.as_str());
            it.meta.uid = (n - k) as u32;
            it.meta.date -= (k / base.len()) as i64 * 3600;
            it
        })
        .collect();
    s.sample_items = s.items.clone();
    s.unread = s.items.iter().filter(|i| i.meta.unread()).count() as u32;
    s.selected = Some(0);
    s.body = body(&s.items[0]);
}

/// Settings sample data: devices and rules after the canvas frames.
pub fn settings(s: &mut AppState, section: crate::settings::Section) {
    use pm_rules::{Action as A, Condition as C, Drift, Placement, Rule};
    inbox(s);
    s.sample_me();
    s.vault = crate::encryption::Vault::Ready;
    s.vault_synced_at = Some(std::time::SystemTime::now());
    let mut st = crate::settings::Settings::new(section);
    let dev = |id: &str, name: &str, model: &str, os: &str, v: &str, seen: &str, current: bool| pm_cloud::Device {
        id: id.into(),
        name: name.into(),
        created_at: None,
        model: Some(model.into()),
        os: Some(os.into()),
        app_version: Some(v.into()),
        last_seen_at: Some(seen.into()),
        current,
    };
    st.loaded.devices = Some(vec![
        dev("d1", "Alex's MacBook Pro", "MacBook Pro 14\"", "macOS 15.2", "1.0.0", "2026-12-04T14:40:00Z", true),
        dev("d2", "Studio Mac mini", "Mac mini", "macOS 15.1", "1.0.0", "2026-12-01T10:00:00Z", false),
    ]);
    let rule = |id: &str, name: &str, mb: &str, c: C, a: A| Rule {
        id: id.into(),
        name: name.into(),
        enabled: true,
        mailbox: mb.into(),
        conditions: vec![c],
        actions: vec![a],
    };
    let row = |r: Rule, addr: &str, hue: u8, p: Placement, host: &str, d: Option<Drift>| crate::settings::RuleRow {
        rule: r,
        address: addr.into(),
        hue,
        placement: p,
        host: host.into(),
        drift: d,
    };
    let ol = "graph:alex.rivera@outlook.example";
    let fm = "imap:me@alexrivera.example";
    st.loaded.rules = vec![
        row(
            rule("r1", "Receipts to Receipts", ol, C::From("*@receipts.example".into()), A::Move("Receipts".into())),
            "alex.rivera@outlook.example",
            2,
            Placement::Graph,
            "Outlook",
            Some(Drift::InSync),
        ),
        row(
            rule("r2", "Newsletters skip the inbox", ol, C::ListId(String::new()), A::Move("Reading".into())),
            "alex.rivera@outlook.example",
            2,
            Placement::Graph,
            "Outlook",
            Some(Drift::InSync),
        ),
        row(
            rule("r3", "Flag Jordan Lee", ol, C::From("jordan@brightwater.example".into()), A::Star),
            "alex.rivera@outlook.example",
            2,
            Placement::Graph,
            "Outlook",
            Some(Drift::InSync),
        ),
        row(
            rule("r4", "GitHub notifications", fm, C::From("*@github.example".into()), A::Move("Dev".into())),
            "me@alexrivera.example",
            6,
            Placement::Sieve,
            "Fastmail",
            Some(Drift::InSync),
        ),
        row(
            rule("r5", "Invoices to Finance", fm, C::SubjectContains("invoice".into()), A::Move("Finance".into())),
            "me@alexrivera.example",
            6,
            Placement::Sieve,
            "Fastmail",
            Some(Drift::Edited),
        ),
        row(
            rule("r6", "Mute calendar replies", fm, C::SubjectContains("Accepted".into()), A::Archive),
            "me@alexrivera.example",
            6,
            Placement::Sieve,
            "Fastmail",
            Some(Drift::InSync),
        ),
        row(
            rule("r7", "Apple receipts", "imap:alex@icloud.example", C::From("*@apple.example".into()), A::Move("Receipts".into())),
            "alex@icloud.example",
            7,
            Placement::Device,
            "iCloud",
            None,
        ),
    ];
    st.loaded.rules_checked = Some(now() - 120);
    s.clock_now = Some(now());
    s.settings = Some(st);
}
