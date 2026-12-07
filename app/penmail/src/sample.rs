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
            parent: None,
            send_mode: pm_core::SendMode::Unknown,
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
            flags: Flags { seen: true, ..Flags::default() },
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

/// Sample local contacts index derived from fictional `.example` mail headers.
pub fn contacts(accounts: &[Account]) -> Vec<pm_core::Contact> {
    let a0 = accounts.first().map(|a| a.id.clone()).unwrap_or_else(|| AccountId::new("sample-0"));
    let a1 = accounts.get(1).map(|a| a.id.clone()).unwrap_or_else(|| a0.clone());
    let a2 = accounts.get(2).map(|a| a.id.clone()).unwrap_or_else(|| a0.clone());
    vec![
        pm_core::Contact {
            account: a0.clone(),
            email: "mira@lakeside.example".into(),
            name: Some("Mira Santos".into()),
            msg_count: 24,
            last_seen: NOW,
            typical_hour: Some(15),
        },
        pm_core::Contact {
            account: a0.clone(),
            email: "jordan@brightwater.example".into(),
            name: Some("Jordan Lee".into()),
            msg_count: 19,
            last_seen: NOW - 54 * 60,
            typical_hour: Some(16),
        },
        pm_core::Contact {
            account: a0.clone(),
            email: "casey@brightwater.example".into(),
            name: Some("Casey Reyes".into()),
            msg_count: 11,
            last_seen: NOW - 4 * 86_400,
            typical_hour: Some(15),
        },
        pm_core::Contact {
            account: a1.clone(),
            email: "sam@northwind.example".into(),
            name: Some("Sam Okafor".into()),
            msg_count: 14,
            last_seen: NOW - 2 * 86_400,
            typical_hour: Some(14),
        },
        pm_core::Contact {
            account: a1.clone(),
            email: "theo@oakline.example".into(),
            name: Some("Theo Marsh".into()),
            msg_count: 8,
            last_seen: NOW - 26 * 3600,
            typical_hour: Some(15),
        },
        pm_core::Contact {
            account: a0,
            email: "nina@lakeside.example".into(),
            name: Some("Nina Okoro".into()),
            msg_count: 7,
            last_seen: NOW - 75 * 3600,
            typical_hour: Some(16),
        },
        pm_core::Contact {
            account: a1,
            email: "jordan@fernhill.example".into(),
            name: Some("Jordan Chen".into()),
            msg_count: 5,
            last_seen: NOW - 6 * 86_400,
            typical_hour: Some(14),
        },
        pm_core::Contact {
            account: a2,
            email: "jules@harbor.example".into(),
            name: Some("Jules Romero".into()),
            msg_count: 4,
            last_seen: NOW - 9 * 86_400,
            typical_hour: Some(16),
        },
    ]
}

/// Fills the state with the sample inbox.
pub fn inbox(s: &mut AppState) {
    s.sample = true;
    s.phase = Phase::Inbox;
    s.accounts = accounts();
    s.items = items(&s.accounts);
    s.sample_items = s.items.clone();
    s.contacts = contacts(&s.accounts);
    s.templates = pm_core::compose::default_templates();
    s.unread = s.items.iter().filter(|i| i.meta.unread()).count() as u32;
    s.selected = Some(0);
    s.body = body(&s.items[0]);
    apply_reader(s, 0);
    s.last_sync = Some(std::time::SystemTime::now());
    let own: Vec<String> = s.accounts.iter().map(|a| a.email.clone()).collect();
    s.inbox.account_unreads.clear();
    for it in &s.items {
        if it.meta.unread() {
            *s.inbox.account_unreads.entry(it.meta.account.clone()).or_default() += 1;
        }
    }
    s.inbox.needs_reply_count = s.items.iter().filter(|it| pm_store::is_needs_reply(&it.meta, &own, false)).count() as u32;
    s.inbox.starred_count = s.items.iter().filter(|it| it.meta.flags.flagged).count() as u32;
    for sv in [pm_store::SmartView::Customers, pm_store::SmartView::Receipts, pm_store::SmartView::DeploysAlerts] {
        let n = s.items.iter().filter(|it| pm_store::matches_smart_view(sv, it, &own)).count() as u32;
        s.inbox.smart_counts.insert(sv, n);
    }
    s.inbox.mailboxes = s
        .accounts
        .iter()
        .map(|a| pm_core::Mailbox {
            id: MailboxId::for_remote(&a.id, "INBOX"),
            account: a.id.clone(),
            remote_name: "INBOX".into(),
            name: "Inbox".into(),
            role: pm_core::MailboxRole::Inbox,
            uid_validity: Some(1),
            unread: s.inbox.account_unreads.get(&a.id).copied().unwrap_or(0),
            total: s.items.iter().filter(|it| it.meta.account == a.id).count() as u32,
        })
        .collect();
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
    apply_reader(s, 0);
}

/// Applies per-message reader metadata (tags, auth badge, attachments) for the sample inbox.
pub fn apply_reader(s: &mut AppState, idx: usize) {
    s.reader.reset_for_message();
    let Some(it) = s.items.get(idx) else { return };
    s.reader.auth = Some(pm_core::AuthResults::from_verdicts(Some("pass"), Some("pass"), Some("pass")));
    if it.meta.subject == "Can't export report to PDF" {
        s.reader.tags = vec![
            crate::reader_state::ReaderTag { label: "Customer".into(), dot: true },
            crate::reader_state::ReaderTag { label: "Urgent".into(), dot: false },
        ];
        s.reader.attachments = vec![pm_core::Attachment {
            id: "att-export-error".into(),
            message: it.meta.id.clone(),
            filename: "export-error.png".into(),
            content_type: "image/png".into(),
            size: 218 * 1024,
            content_id: None,
            inline: false,
            part_id: Some("2".into()),
        }];
    }
}

/// Rich 8-account sample set for Settings screens (`settings-01..09`), `.example` only, no Gmail.
fn rich_settings_accounts() -> Vec<Account> {
    let imap = |host: &str, email: &str| {
        Some(ImapSettings {
            imap: Endpoint::new(host, 993, Security::Tls),
            smtp: Endpoint::new(host.replace("imap", "smtp"), 465, Security::Tls),
            username: email.into(),
        })
    };
    vec![
        Account {
            id: AccountId::new("set-1"),
            provider: ProviderKind::Imap,
            email: "alex@northwind.example".into(),
            display_name: Some("Northwind · Work".into()),
            color: 0,
            imap: imap("imap.gmail.com", "alex@northwind.example"),
            aliases: vec![],
            parent: None,
            send_mode: pm_core::SendMode::Unknown,
        },
        Account {
            id: AccountId::new("set-2"),
            provider: ProviderKind::Imap,
            email: "billing@northwind.example".into(),
            display_name: Some("Billing".into()),
            color: 1,
            imap: imap("imap.gmail.com", "billing@northwind.example"),
            aliases: vec!["invoices@northwind.example".into(), "receipts@northwind.example".into()],
            parent: None,
            send_mode: pm_core::SendMode::Unknown,
        },
        Account {
            id: AccountId::new("set-3"),
            provider: ProviderKind::Graph,
            email: "alex.rivera@outlook.example".into(),
            display_name: Some("Outlook · personal".into()),
            color: 2,
            imap: None,
            aliases: vec![],
            parent: None,
            send_mode: pm_core::SendMode::Unknown,
        },
        Account {
            id: AccountId::new("set-4"),
            provider: ProviderKind::Graph,
            email: "support@fernhill.example".into(),
            display_name: Some("Fernhill support".into()),
            color: 3,
            imap: None,
            aliases: vec![],
            parent: None,
            send_mode: pm_core::SendMode::Unknown,
        },
        Account {
            id: AccountId::new("set-5"),
            provider: ProviderKind::Resend,
            email: "hello@harbor.example".into(),
            display_name: Some("Harbor · hello".into()),
            color: 4,
            imap: None,
            aliases: vec![],
            parent: None,
            send_mode: pm_core::SendMode::Unknown,
        },
        Account {
            id: AccountId::new("set-6"),
            provider: ProviderKind::Resend,
            email: "alerts@harbor.example".into(),
            display_name: Some("Harbor · alerts".into()),
            color: 5,
            imap: None,
            aliases: vec![],
            parent: None,
            send_mode: pm_core::SendMode::Unknown,
        },
        Account {
            id: AccountId::new("set-7"),
            provider: ProviderKind::Imap,
            email: "me@alexrivera.example".into(),
            display_name: Some("Fastmail · personal".into()),
            color: 6,
            imap: imap("imap.fastmail.com", "me@alexrivera.example"),
            aliases: vec![],
            parent: None,
            send_mode: pm_core::SendMode::Unknown,
        },
        Account {
            id: AccountId::new("set-8"),
            provider: ProviderKind::Imap,
            email: "alex@icloud.example".into(),
            display_name: Some("iCloud".into()),
            color: 7,
            imap: imap("imap.mail.me.com", "alex@icloud.example"),
            aliases: vec![],
            parent: None,
            send_mode: pm_core::SendMode::Unknown,
        },
    ]
}

/// Settings sample data: accounts, identities, signatures, devices, rules, and storage after the
/// Doop canvas frames.
pub fn settings(s: &mut AppState, section: crate::settings::Section) {
    use crate::settings::{
        AccountPrefs, ReplyRule, RoutingConditionKind, RoutingRule, Section, SignatureDoc, SignatureScope, SignedOutDevice, SyncWindow,
    };
    use pm_core::Identity;
    use pm_rules::{Action as A, Condition as C, Drift, Placement, Rule};
    inbox(s);
    s.sample_me();
    s.vault = crate::encryption::Vault::Ready;
    s.vault_synced_at = Some(std::time::SystemTime::now());
    let rich_accounts = !matches!(section, Section::Account | Section::Devices | Section::Plan | Section::Rules);
    if rich_accounts {
        s.accounts = rich_settings_accounts();
        s.sync_errors = vec![(AccountId::new("set-3"), "Re-authentication required".into())];
    }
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
        revoked_at: None,
    };
    st.loaded.devices = Some(vec![
        dev("d1", "Alex's MacBook Pro", "MacBook Pro 14\"", "macOS 15.2", "1.0.0", "2026-12-04T14:40:00Z", true),
        dev("d2", "Studio Mac mini", "Mac mini", "macOS 15.1", "1.0.0", "2026-12-01T10:00:00Z", false),
    ]);
    st.loaded.signed_out_devices = vec![SignedOutDevice {
        id: "d0".into(),
        name: "Old iMac".into(),
        model: Some("iMac 24\"".into()),
        os: Some("macOS 15.0".into()),
        app_version: Some("0.9.4".into()),
        signed_out_at: "Signed out Nov 21".into(),
        revoked_unix: now() - 13 * 86_400,
    }];
    st.loaded.storage = pm_store::StorageStats { index_bytes: 1_610_612_736, files_bytes: 1_503_238_554, meta_bytes: 322_122_547 };
    let stats_table: [(&str, u64, u64); 8] = [
        ("set-1", 14_218, 780 * 1_048_576),
        ("set-2", 1_842, 120 * 1_048_576),
        ("set-3", 6_410, 310 * 1_048_576),
        ("set-4", 3_104, 240 * 1_048_576),
        ("set-5", 912, 85 * 1_048_576),
        ("set-6", 2_340, 140 * 1_048_576),
        ("set-7", 8_920, 640 * 1_048_576),
        ("set-8", 4_180, 290 * 1_048_576),
    ];
    for (id, messages, local_bytes) in stats_table {
        st.loaded
            .account_stats
            .insert(AccountId::new(id), crate::settings::AccountStats { messages, local_bytes, synced_at: Some(now() - 14) });
    }
    st.loaded.identities.insert(
        AccountId::new("set-2"),
        vec![
            Identity {
                id: 1,
                account: AccountId::new("set-2"),
                email: "billing@northwind.example".into(),
                name: Some("Northwind Billing".into()),
                signature: Some("Northwind billing".into()),
                is_default: true,
            },
            Identity {
                id: 2,
                account: AccountId::new("set-2"),
                email: "invoices@northwind.example".into(),
                name: Some("Northwind Invoices".into()),
                signature: Some("Northwind billing".into()),
                is_default: false,
            },
            Identity {
                id: 3,
                account: AccountId::new("set-2"),
                email: "receipts@northwind.example".into(),
                name: Some("Northwind Receipts".into()),
                signature: Some("Northwind billing".into()),
                is_default: false,
            },
        ],
    );
    s.prefs.account_prefs.insert(
        "imap:billing@northwind.example".into(),
        AccountPrefs {
            sync_window: SyncWindow::Days30,
            notifications: true,
            default_signature: Some("Northwind billing".into()),
            reply_rule: ReplyRule::MatchReceiving,
            shared_mailbox: true,
            in_all_inboxes: true,
            provider_choice: None,
        },
    );
    s.prefs.routing_rules = vec![
        RoutingRule {
            id: "rr1".into(),
            kind: RoutingConditionKind::SentTo,
            tokens: vec!["billing@northwind.example".into(), "invoices@northwind.example".into()],
            identity_email: "billing@northwind.example".into(),
            signature_name: "Northwind billing".into(),
            hits_30d: 48,
            enabled: true,
        },
        RoutingRule {
            id: "rr2".into(),
            kind: RoutingConditionKind::SentTo,
            tokens: vec!["support@fernhill.example".into()],
            identity_email: "support@fernhill.example".into(),
            signature_name: "Fernhill support".into(),
            hits_30d: 112,
            enabled: true,
        },
        RoutingRule {
            id: "rr3".into(),
            kind: RoutingConditionKind::ReplyingTo,
            tokens: vec!["@harbor.example".into()],
            identity_email: "hello@harbor.example".into(),
            signature_name: "Minimal".into(),
            hits_30d: 29,
            enabled: true,
        },
        RoutingRule {
            id: "rr4".into(),
            kind: RoutingConditionKind::ReplyingTo,
            tokens: vec!["*@lakeside.example".into()],
            identity_email: "alex@northwind.example".into(),
            signature_name: "Work · Northwind".into(),
            hits_30d: 7,
            enabled: false,
        },
    ];
    s.prefs.default_identity = Some("alex@northwind.example".into());
    s.prefs.signatures = vec![
        SignatureDoc {
            id: "sig-work".into(),
            name: "Work · Northwind".into(),
            account_email: "alex@northwind.example".into(),
            body: "**Alex Rivera**\nDesign Lead · [Northwind](https://northwind.example)\n`+1 (555) 014-2890`".into(),
            scope: SignatureScope::NewAndReplies,
            note: String::new(),
            updated_at: Some(now() - 3600),
        },
        SignatureDoc {
            id: "sig-billing".into(),
            name: "Northwind billing".into(),
            account_email: "billing@northwind.example".into(),
            body: "**Northwind Billing**\nbilling@northwind.example · [northwind.example](https://northwind.example)".into(),
            scope: SignatureScope::NewAndReplies,
            note: "2 aliases".into(),
            updated_at: Some(now() - 86_400),
        },
        SignatureDoc {
            id: "sig-support".into(),
            name: "Fernhill support".into(),
            account_email: "support@fernhill.example".into(),
            body: "Alex Rivera\nSupport · Fernhill".into(),
            scope: SignatureScope::NewAndReplies,
            note: "Rule 01".into(),
            updated_at: Some(now() - 2 * 86_400),
        },
        SignatureDoc {
            id: "sig-minimal".into(),
            name: "Minimal".into(),
            account_email: "me@alexrivera.example".into(),
            body: "Alex".into(),
            scope: SignatureScope::RepliesOnly,
            note: "Plain text".into(),
            updated_at: Some(now() - 5 * 86_400),
        },
    ];
    if section == Section::Signatures
        && let Some(first) = s.prefs.signatures.first()
    {
        st.select_signature(first);
    }
    if section == Section::AccountDetail
        && let Some(acct) = s.accounts.get(1).or_else(|| s.accounts.first())
    {
        st.open_detail(acct);
    }
    s.set_push_state(&AccountId::new("set-3"), Some(pm_core::PushState::On));
    s.set_push_state(&AccountId::new("set-4"), Some(pm_core::PushState::ImapDisabled));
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

/// `reading-01-long-thread`: 6-message customer thread with participants stack, collapsed gap,
/// quote folding (`14 lines hidden`), 3 inline image preview cards, ICS invite card, and link card.
pub fn reading_01(s: &mut AppState) {
    use crate::reader_state::{CollapseGap, InlineImagePreview, InlineSchematic, LinkCard, Participant, ReaderTag};
    inbox(s);
    s.select(2);
    if let Some(it) = s.items.get_mut(2) {
        it.thread_count = 6;
        it.meta.from = Some(Address::new(Some("Jordan Lee"), "jordan@brightwater.example"));
        it.meta.to = vec![Address::new(None, "support@fernhill.example")];
        it.meta.cc = vec![Address::new(None, "cmorales@brightwater.example"), Address::new(None, "kliu@brightwater.example")];
        it.meta.subject = "Re: Portal access for new team members".into();
        it.meta.flags.seen = true;
    }
    let msg_id = s.items[2].meta.id.clone();
    let base_meta = s.items[2].meta.clone();
    let mk_earlier = |n: u32, name: &str, email: &str, snippet: &str, days_ago: i64| MessageMeta {
        id: MessageId::new(format!("{msg_id}-e-{n}")),
        from: Some(Address::new(Some(name), email)),
        to: vec![Address::new(None, "support@fernhill.example")],
        snippet: snippet.into(),
        date: NOW - days_ago * 86_400,
        ..base_meta.clone()
    };

    let quoted = "\
On Thu, Dec 3, 2026 at 4:18 PM, Alex Rivera <support@fernhill.example> wrote:\n\
> Hi Jordan and Kevin,\n\
>\n\
> Both seats are staged in Fernhill under Brightwater Partners.\n\
> Waiting on role template sign-off before I send the invite emails.\n\
>\n\
> Role template options:\n\
> - Standard intake (read/write queue, read-only matters)\n\
> - Litigation associate (full queue + matter uploads)\n\
> - Partner admin (billing + seat management)\n\
>\n\
> Let me know which template to mirror and I will activate Monday morning.\n\
>\n\
> Best, Alex";

    s.body = Body {
        id: Some(msg_id.clone()),
        html: None,
        text: Some(format!(
            "Thanks Alex, mirror Casey's permissions for both hires and we're set. I grabbed screenshots of the intake workspace layout they'll use on day one below.\n\n\
Dropped a quick 30-minute kickoff for Monday morning so we can test document upload before the Lakeside intake opens.\n\n\
{quoted}"
        )),
        blocked_images: 0,
        earlier: vec![
            mk_earlier(
                0,
                "Jordan Lee",
                "jordan@brightwater.example",
                "We have two new team members joining our litigation group Monday. Can we provision portal seats?",
                4,
            ),
            mk_earlier(
                3,
                "Kevin Liu",
                "kliu@brightwater.example",
                "Confirmed bar numbers and office emails: m.brooks@ and t.osei@brightwater.example.",
                1,
            ),
            mk_earlier(
                4,
                "You",
                "support@fernhill.example",
                "Both seats are staged in Fernhill under Brightwater Partners. Waiting on role template sign-off.",
                1,
            ),
        ],
    };

    s.reader.reset_for_message();
    s.reader.auth = Some(pm_core::AuthResults::from_verdicts(Some("pass"), Some("pass"), Some("pass")));
    s.reader.tags = vec![ReaderTag { label: "Customer".into(), dot: true }, ReaderTag { label: "Brightwater Partners".into(), dot: false }];
    s.reader.participants = vec![
        Participant { initials: "JL".into(), name: "Jordan Lee".into() },
        Participant { initials: "CM".into(), name: "Casey Morales".into() },
        Participant { initials: "KL".into(), name: "Kevin Liu".into() },
        Participant { initials: "AR".into(), name: "Alex Rivera".into() },
    ];
    s.reader.collapse_gap = Some(CollapseGap {
        count: 2,
        unread_count: 0,
        names: "You, Casey Morales".into(),
        dates: "Tue - Wed".into(),
        insert_at: 1,
        messages: vec![
            mk_earlier(
                1,
                "You",
                "support@fernhill.example",
                "Happy to get both seats staged today. Send over their emails and role template preference.",
                3,
            ),
            mk_earlier(
                2,
                "Casey Morales",
                "cmorales@brightwater.example",
                "Looping in Kevin for bar numbers. Mirror my intake + document queue permissions.",
                2,
            ),
        ],
    });
    s.reader.inline_previews = vec![
        InlineImagePreview {
            att_id: "att-role-matrix".into(),
            filename: "role-matrix.png".into(),
            size_label: "184 KB".into(),
            schematic: InlineSchematic::RoleMatrix,
        },
        InlineImagePreview {
            att_id: "att-intake-ws".into(),
            filename: "intake-workspace.png".into(),
            size_label: "312 KB".into(),
            schematic: InlineSchematic::IntakeWorkspace,
        },
        InlineImagePreview {
            att_id: "att-seat-usage".into(),
            filename: "seat-usage.png".into(),
            size_label: "142 KB".into(),
            schematic: InlineSchematic::SeatUsage,
        },
    ];
    s.reader.attachments = vec![
        pm_core::Attachment {
            id: "att-role-matrix".into(),
            message: msg_id.clone(),
            filename: "role-matrix.png".into(),
            content_type: "image/png".into(),
            size: 184 * 1024,
            content_id: Some("role-matrix".into()),
            inline: true,
            part_id: Some("2".into()),
        },
        pm_core::Attachment {
            id: "att-intake-ws".into(),
            message: msg_id.clone(),
            filename: "intake-workspace.png".into(),
            content_type: "image/png".into(),
            size: 312 * 1024,
            content_id: Some("intake-workspace".into()),
            inline: true,
            part_id: Some("3".into()),
        },
        pm_core::Attachment {
            id: "att-seat-usage".into(),
            message: msg_id.clone(),
            filename: "seat-usage.png".into(),
            content_type: "image/png".into(),
            size: 142 * 1024,
            content_id: Some("seat-usage".into()),
            inline: true,
            part_id: Some("4".into()),
        },
    ];
    let ics = "\
BEGIN:VCALENDAR\r\n\
VERSION:2.0\r\n\
METHOD:REQUEST\r\n\
BEGIN:VEVENT\r\n\
UID:bw-kickoff-20261207@brightwater.example\r\n\
SUMMARY:Brightwater New hire Access Kickoff\r\n\
DTSTART;TZID=America/New_York:20261207T100000\r\n\
DTEND;TZID=America/New_York:20261207T103000\r\n\
LOCATION:Video Call\r\n\
ORGANIZER;CN=Jordan Lee:mailto:jordan@brightwater.example\r\n\
ATTENDEE;CN=Alex Rivera;PARTSTAT=NEEDS-ACTION:mailto:support@fernhill.example\r\n\
ATTENDEE;CN=Casey Morales;PARTSTAT=ACCEPTED:mailto:cmorales@brightwater.example\r\n\
ATTENDEE;CN=Kevin Liu;PARTSTAT=ACCEPTED:mailto:kliu@brightwater.example\r\n\
ATTENDEE;CN=Jordan Lee;PARTSTAT=ACCEPTED:mailto:jordan@brightwater.example\r\n\
END:VEVENT\r\n\
END:VCALENDAR\r\n";
    s.reader.invite = pm_core::CalendarInvite::parse_ics(ics);
    s.reader.link_card = Some(LinkCard {
        title: "New hire Role Templates and Matter Permissions".into(),
        url_display: "docs.fernhill.example/admin/roles-permissions · Updated 2d ago".into(),
        url: "https://docs.fernhill.example/admin/roles-permissions".into(),
    });
}

/// `reading-04-forward-split` (Package B reader parts): deploy alert with inline code spans,
/// structured terminal build log code block, deployment meta footer, and collapsible forwarded card.
pub fn reading_04(s: &mut AppState) {
    use crate::reader_state::{ForwardedExcerpt, ReaderTag};
    inbox(s);
    if let Some(a) = s.accounts.get_mut(2) {
        a.provider = ProviderKind::Resend;
    }
    s.select(3);
    if let Some(it) = s.items.get_mut(3) {
        it.meta.from = Some(Address::new(Some("Deploy bot"), "alerts@deploy.harbor.example"));
        it.meta.subject = "Deployment failed on harbor-web (main)".into();
        it.meta.flags.seen = true;
    }
    let msg_id = s.items[3].meta.id.clone();
    s.body = Body {
        id: Some(msg_id),
        html: None,
        text: Some(
            "Production deployment `#418` for `harbor-web` on branch `main` failed during `next build`. The previous healthy container remains live.\n\n\
```build.log · commit 8f3a1c2 · hel1 | exit code 1 · 18.4s\n\
08:02:11 Creating an optimized production build...\n\
08:02:19 Linting and checking validity of types...\n\
08:02:27 Failed to compile.\n\
08:02:27 ./src/app/page.tsx:42:19 Type error: Type 'string | undefined' is not assignable to type 'MailboxId'.\n\
08:02:27 Next.js build worker exited with code 1\n\
```"
                .into(),
        ),
        blocked_images: 0,
        earlier: Vec::new(),
    };
    s.reader.reset_for_message();
    s.reader.auth = Some(pm_core::AuthResults::from_verdicts(Some("pass"), Some("pass"), Some("pass")));
    s.reader.tags = vec![ReaderTag { label: "Deploys".into(), dot: false }, ReaderTag { label: "Production".into(), dot: false }];
    s.reader.route_accent_hue = Some(5);
    s.reader.route_provider_override = Some("Resend Inboxes".into());
    s.reader.toolbar_label_override = Some("Alert · Forwarding".into());
    s.reader.deploy_meta = Some((
        "Container harbor-web-prod · previous #417 live".into(),
        "Open deployment #418".into(),
        "https://deploy.harbor.example/deployments/418".into(),
    ));
    s.reader.forwarded_excerpt = Some(ForwardedExcerpt {
        sender: "Deploy bot".into(),
        when: "Today 8:02".into(),
        arrived_at: "alerts@harbor.example".into(),
        preview: "Deployment failed on harbor-web (main) · ./src/app/page.tsx:42:19 Type error".into(),
        full_body: "Build #418 failed on commit 8f3a1c2 during `next build`.\nType error in ./src/app/page.tsx:42:19: Type 'string | undefined' is not assignable to type 'MailboxId'.".into(),
    });
}

/// `reading-05-reading-mode`: distraction-free full-window Newsreader editorial Reading Mode.
pub fn reading_05(s: &mut AppState) {
    use crate::reader_state::{ReadingMode, ReadingSection};
    inbox(s);
    if let Some(a) = s.accounts.get_mut(2) {
        a.provider = ProviderKind::Resend;
    }
    s.select(4);
    if let Some(it) = s.items.get_mut(4) {
        it.meta.from = Some(Address::new(Some("Sam Okafor"), "changelog@harbor.example"));
        it.meta.subject = "Inbound webhooks, live DNS checks, and batch templates".into();
        it.meta.date = NOW - 86_400;
        it.account_email = "hello@harbor.example".into();
        it.account_color = 4;
    }
    s.reader.reset_for_message();
    s.reader.reading_mode = Some(ReadingMode {
        font_size: 19.0,
        scroll_pct: 0.44,
        section_index: 2,
        eyebrow: "Harbor Changelog · December 2026".into(),
        short_title: "Harbor Changelog December".into(),
        read_minutes: 6,
        sections: vec![
            ReadingSection::Paragraph(
                "December ships three upgrades requested most by teams routing high-volume transactional and inbound mail through Harbor Inboxes. Every change is live across US-East, EU-West, and Tokyo with zero config migrations required.".into(),
            ),
            ReadingSection::Heading { number: Some("01".into()), title: "Real-time inbound webhooks".into() },
            ReadingSection::Paragraph(
                "Receiving mail used to mean polling an IMAP folder every thirty seconds and hoping attachments stayed intact. Starting today, Harbor dispatches signed webhook payloads within 180 milliseconds of SMTP acceptance, complete with parsed headers, thread references, and verified SPF and DKIM results.".into(),
            ),
            ReadingSection::Blockquote {
                quote: "\u{201c}We moved four thousand daily support threads onto inbound webhooks and cut median reply latency in half during the first week.\u{201d}".into(),
                attribution: Some("Nina Okoro · Principal Infrastructure Engineer".into()),
            },
            ReadingSection::Heading { number: Some("02".into()), title: "Instant DNS propagation checks".into() },
            ReadingSection::Paragraph(
                "Domain verification now queries authoritative nameservers directly instead of waiting on cached recursive resolvers. Newly added MX and DKIM records settle in under ninety seconds across your primary DNS zones.".into(),
            ),
            ReadingSection::Heading { number: Some("03".into()), title: "Batch template previews".into() },
            ReadingSection::Paragraph(
                "Send up to five hundred localized messages in a single request with deterministic dry-run rendering and automatic bounce suppression.".into(),
            ),
            ReadingSection::Heading { number: Some("04".into()), title: "Audit logs and key rotation".into() },
            ReadingSection::Paragraph(
                "Scoped API keys now support zero-downtime dual rotation windows with per-domain delivery telemetry.".into(),
            ),
        ],
    });
}

/// `reading-06-html-email`: dark-framed white-paper HTML receipt with tracker count and
/// remote-image privacy controls (`Load images` + `Always for stripe.example`).
pub fn reading_06(s: &mut AppState) {
    use crate::reader_state::{HtmlCanvasPreview, ReaderTag};
    inbox(s);
    s.select(1);
    if let Some(it) = s.items.get_mut(1) {
        it.meta.from = Some(Address::new(Some("Stripe"), "notifications@stripe.example"));
        it.meta.subject = "Your payout of $4,218.40 is on the way".into();
        it.meta.flags.seen = true;
    }
    let msg_id = s.items[1].meta.id.clone();
    s.body = Body {
        id: Some(msg_id),
        html: Some("<html><body><p>Payout of $4,218.40</p></body></html>".into()),
        text: Some("Your payout of $4,218.40 is on the way. Expected to arrive Monday, Dec 7.".into()),
        blocked_images: 1,
        earlier: Vec::new(),
    };
    s.reader.reset_for_message();
    s.reader.auth = Some(pm_core::AuthResults::from_verdicts(Some("pass"), Some("pass"), Some("pass")));
    s.reader.blocked_trackers = 2;
    s.reader.tags = vec![ReaderTag { label: "Receipts".into(), dot: false }, ReaderTag { label: "Stripe".into(), dot: false }];
    s.reader.route_provider_override = Some("Northwind IMAP".into());
    s.reader.toolbar_label_override = Some("Receipt · HTML canvas".into());
    s.reader.reply_bar_prompt = Some("Forward receipt from".into());
    s.reader.html_preview = Some(HtmlCanvasPreview {
        brand: "stripe".into(),
        ref_id: "Payout #po_1Q9xK2".into(),
        blocked_banner_name: Some("stripe-payout-header.png".into()),
        blocked_banner_dims: Some("600 x 120 · external".into()),
        eyebrow: "Payout to Harbor Checking ···· 4412".into(),
        amount: "$4,218.40".into(),
        status_pill: "Arrives Mon, Dec 7".into(),
        intro: "Your automatic payout for Northwind LLC is on the way to your bank account ending in 4412.".into(),
        ledger: vec![
            ("Gross volume (14 charges · Nov 28 - Dec 4)".into(), "$4,348.00".into(), false),
            ("Processing fees".into(), "-$129.60".into(), false),
            ("Refunds and adjustments".into(), "$0.00".into(), false),
            ("Net payout to Harbor ···· 4412".into(), "$4,218.40".into(), true),
        ],
        cta_label: "View payout in Dashboard".into(),
        cta_url: "https://dashboard.stripe.example/payouts/po_1Q9xK2".into(),
        trace_id: "Trace ID 021000021984312".into(),
        footer_left: "Automatic daily payout for Northwind LLC · Billing".into(),
        footer_right: "Payout schedule · Support".into(),
    });
}

/// `reading-09-attachments-quick-look`: 5 attachments grid (`20.5 MB`) behind scrim with the
/// 900x640 Quick Look overlay open on `Brightwater-MSA-2027-v3.pdf` (page 1 of 4).
pub fn reading_09(s: &mut AppState) {
    use crate::reader_state::{QuickLook, QuickLookClause, QuickLookPage, ReaderTag};
    inbox(s);
    s.attachments_only = true;
    if let Some(it) = s.items.get_mut(0) {
        it.meta.from = Some(Address::new(Some("Jordan Lee"), "jordan@brightwater.example"));
        it.meta.subject = "Q1 Retainer and Fernhill MSA (signed redlines)".into();
        it.meta.snippet = "Attached the signed Q1 MSA redlines, screenshots, and full exhibits archive.".into();
        it.meta.flags.seen = true;
        it.meta.has_attachments = true;
        it.thread_count = 2;
    }
    let msg_id = s.items[0].meta.id.clone();
    s.body = Body {
        id: Some(msg_id.clone()),
        html: None,
        text: Some(
            "Hi Alex, attached are the final signed Q1 MSA redlines, our annotated screenshots, and the full exhibits bundle for Monday's migration.".into(),
        ),
        blocked_images: 0,
        earlier: Vec::new(),
    };
    s.reader.reset_for_message();
    s.reader.auth = Some(pm_core::AuthResults::from_verdicts(Some("pass"), Some("pass"), Some("pass")));
    s.reader.tags = vec![ReaderTag { label: "Customer".into(), dot: true }, ReaderTag { label: "Contracts".into(), dot: false }];
    s.reader.toolbar_label_override = Some("Thread · 5 attachments".into());

    let mk_att = |id: &str, name: &str, ct: &str, size: u64| pm_core::Attachment {
        id: id.into(),
        message: msg_id.clone(),
        filename: name.into(),
        content_type: ct.into(),
        size,
        content_id: None,
        inline: false,
        part_id: Some(id.into()),
    };
    s.reader.attachments = vec![
        mk_att("a1", "Brightwater-MSA-2027-v3.pdf", "application/pdf", 1_468_006),
        mk_att("a2", "redlines-p4.png", "image/png", 412 * 1024),
        mk_att("a3", "seat-schedule.png", "image/png", 286 * 1024),
        mk_att("a4", "audit-trail.png", "image/png", 194 * 1024),
        mk_att("a5", "exhibits-q1.zip", "application/zip", 19_084_083),
    ];
    s.reader.attachment_meta_overrides.insert("a1".into(), "PDF · 1.4 MB · 4 pages".into());
    s.reader.attachment_meta_overrides.insert("a5".into(), "ZIP · 18.2 MB · 27 files".into());

    let page1 = QuickLookPage {
        doc_eyebrow: "Master Services Agreement".into(),
        doc_code: "MSA-2027-BWP · Rev 3".into(),
        title: "Fernhill Legal Portal and Managed Support Addendum".into(),
        subtitle: "Between Northwind LLC (\"Provider\") and Brightwater Partners Group PLLC (\"Client\")".into(),
        terms: vec![
            ("Effective".into(), "Jan 1, 2027".into()),
            ("Retainer".into(), "$6,400/mo".into()),
            ("Seats".into(), "16 named".into()),
            ("Billing".into(), "Net 15 ACH".into()),
        ],
        clauses: vec![
            QuickLookClause {
                heading: "1. Scope of Managed Portal Services".into(),
                body: "Provider will maintain Client's dedicated Fernhill production workspace, including role-based new hire seat provisioning, encrypted document export queues, and daily automated PostgreSQL backups with 30-day point-in-time recovery.".into(),
                redline_label: None,
                redline_initials: None,
            },
            QuickLookClause {
                heading: "2. Filing-Day Escalation and Response SLA".into(),
                body: "For court-filing day export blockers reported to support@fernhill.example before 1:00 PM EST, Provider guarantees triage within 30 minutes and direct bundle delivery within 2 business hours.".into(),
                redline_label: Some("Redline accepted · Sec 2.2".into()),
                redline_initials: Some("Initialed JL / AR".into()),
            },
            QuickLookClause {
                heading: "3. Invoicing and Renewal Terms".into(),
                body: "Invoices issue on the first business day of each month from billing@northwind.example and are payable via ACH within fifteen (15) calendar days. Additional new hire seats prorate at $140 per month.".into(),
                redline_label: None,
                redline_initials: None,
            },
        ],
        footer_left: "Confidential · Northwind LLC / Brightwater Partners".into(),
    };
    let page2 = QuickLookPage {
        doc_eyebrow: "Master Services Agreement".into(),
        doc_code: "MSA-2027-BWP · Rev 3".into(),
        title: "Exhibit A: Named Seat Allocation & Role Templates".into(),
        subtitle: "Brightwater Partners Group PLLC · 16 Named Portal Seats".into(),
        terms: vec![
            ("Admins".into(), "2 seats".into()),
            ("Associates".into(), "10 seats".into()),
            ("Paralegals".into(), "4 seats".into()),
            ("Storage".into(), "2 TB vault".into()),
        ],
        clauses: vec![QuickLookClause {
            heading: "4. Security & Zero-Knowledge Backups".into(),
            body: "All exported case bundles and local caches are encrypted at rest with per-workspace keys held exclusively on Client devices.".into(),
            redline_label: None,
            redline_initials: None,
        }],
        footer_left: "Confidential · Northwind LLC / Brightwater Partners".into(),
    };
    s.reader.quick_look = Some(QuickLook::open(0, 4, vec![page1, page2]));
}

/// `reading-long-thread-html`: long 12-message thread with an on-device AI summary card,
/// 11 collapsed earlier messages, quick-reply chips, and an expanded HTML last message.
/// Exercises native WKWebView clipping against the scroll viewport, quick-reply bar, docked
/// reply bar, and bottom status bar.
pub fn reading_long_thread_html(s: &mut AppState) {
    use crate::ai::ThreadSummaryState;
    use crate::reader_state::HtmlCanvasPreview;
    use pm_ai::{Availability, ThreadSummary};
    inbox(s);
    s.select(0);
    if let Some(it) = s.items.get_mut(0) {
        it.thread_count = 12;
        it.meta.from = Some(Address::new(Some("Mira Santos"), "mira@lakeside.example"));
        it.meta.to = vec![Address::new(None, "alex@northwind.example")];
        it.meta.cc = vec![Address::new(None, "jordan@brightwater.example"), Address::new(None, "sam@harbor.example")];
        it.meta.subject = "Re: Q4 portal cutover schedule and settlement summary".into();
        it.meta.snippet = "Final HTML settlement sheet and cutover checklist attached inline below.".into();
        it.meta.flags.seen = true;
    }
    let msg_id = s.items[0].meta.id.clone();
    let base_meta = s.items[0].meta.clone();
    let mk_earlier = |n: u32, name: &str, email: &str, snippet: &str, hours_ago: i64| MessageMeta {
        id: MessageId::new(format!("{msg_id}-long-{n}")),
        from: Some(Address::new(Some(name), email)),
        to: vec![Address::new(None, "alex@northwind.example")],
        snippet: snippet.into(),
        date: NOW - hours_ago * 3_600,
        ..base_meta.clone()
    };

    let earlier = vec![
        mk_earlier(
            1,
            "Jordan Lee",
            "jordan@brightwater.example",
            "Opening the Q4 cutover thread so legal, billing, and ops stay synced.",
            96,
        ),
        mk_earlier(2, "You", "alex@northwind.example", "Confirmed Monday 07:00 EST maintenance window with zero-downtime failover.", 88),
        mk_earlier(
            3,
            "Mira Santos",
            "mira@lakeside.example",
            "Lakeside exhibits queue is cleared; only the Q3 archive export remains.",
            79,
        ),
        mk_earlier(
            4,
            "Sam Okafor",
            "sam@harbor.example",
            "Harbor webhook signing keys rotated in staging and verified against replay.",
            71,
        ),
        mk_earlier(
            5,
            "Theo Marsh",
            "theo@cedar.example",
            "DNS TTL lowered to 60s across northwind.example and fernhill.example zones.",
            62,
        ),
        mk_earlier(
            6,
            "Nina Okoro",
            "nina@harbor.example",
            "Load test passed at 4,200 concurrent IMAP sessions with p99 latency at 48ms.",
            54,
        ),
        mk_earlier(
            7,
            "Jordan Lee",
            "jordan@brightwater.example",
            "Brightwater partners signed off on the 16 named seats and audit export.",
            45,
        ),
        mk_earlier(8, "You", "alex@northwind.example", "Shared the dry-run checklist and rollback script in the release channel.", 36),
        mk_earlier(9, "Sam Okafor", "sam@harbor.example", "Invoice #NW-4092 reconciled; awaiting final net settlement breakdown.", 22),
        mk_earlier(
            10,
            "Theo Marsh",
            "theo@cedar.example",
            "TLS certificates renewed and OCSP stapling verified on eu-west and us-east.",
            12,
        ),
        mk_earlier(
            11,
            "Nina Okoro",
            "nina@harbor.example",
            "Green light from infrastructure; Mira is posting the final HTML summary next.",
            4,
        ),
    ];

    let html_body = "\
<div style=\"background:#ffffff;color:#111111;padding:24px 28px;font-family:-apple-system,BlinkMacSystemFont,'Inter',sans-serif;line-height:1.55\">\
  <div style=\"display:flex;justify-content:space-between;align-items:center;padding-bottom:14px;border-bottom:1px solid #e4e4e4\">\
    <strong style=\"font-size:17px;color:#3b5cf6;letter-spacing:-0.02em\">Lakeside Ops</strong>\
    <span style=\"font-family:monospace;font-size:12px;color:#6b6b6b\">Cutover #Q4-2026-12</span>\
  </div>\
  <h2 style=\"margin:18px 0 8px;font-size:22px;font-weight:600;color:#111111\">Final Q4 Cutover &amp; Settlement Sheet</h2>\
  <p style=\"margin:0 0 16px;font-size:14px;color:#3a3a3a\">All eleven pre-flight items are complete across Northwind, Lakeside, Brightwater, and Harbor. Please confirm the settlement breakdown below before 17:00 EST so billing can release the batch.</p>\
  <table style=\"width:100%;border-collapse:collapse;font-size:14px;margin:16px 0\">\
    <thead>\
      <tr style=\"border-bottom:2px solid #d2d2d2;text-align:left;color:#6b6b6b;font-family:monospace;font-size:12px\">\
        <th style=\"padding:8px 0\">WORKSTREAM</th><th style=\"padding:8px 0\">OWNER</th><th style=\"padding:8px 0;text-align:right\">AMOUNT</th>\
      </tr>\
    </thead>\
    <tbody>\
      <tr style=\"border-bottom:1px solid #e4e4e4\"><td style=\"padding:10px 0\">Managed Portal Seats (16 named)</td><td style=\"padding:10px 0;color:#6b6b6b\">Jordan Lee</td><td style=\"padding:10px 0;text-align:right;font-family:monospace\">$6,400.00</td></tr>\
      <tr style=\"border-bottom:1px solid #e4e4e4\"><td style=\"padding:10px 0\">Archive Export &amp; Verification</td><td style=\"padding:10px 0;color:#6b6b6b\">Mira Santos</td><td style=\"padding:10px 0;text-align:right;font-family:monospace\">$1,850.00</td></tr>\
      <tr style=\"border-bottom:1px solid #e4e4e4\"><td style=\"padding:10px 0\">Harbor Inbound Webhook Cluster</td><td style=\"padding:10px 0;color:#6b6b6b\">Sam Okafor</td><td style=\"padding:10px 0;text-align:right;font-family:monospace\">$940.00</td></tr>\
      <tr style=\"border-bottom:1px solid #e4e4e4\"><td style=\"padding:10px 0\">DNS Cutover &amp; TLS Verification</td><td style=\"padding:10px 0;color:#6b6b6b\">Theo Marsh</td><td style=\"padding:10px 0;text-align:right;font-family:monospace\">$420.00</td></tr>\
      <tr style=\"border-bottom:1px solid #d2d2d2\"><td style=\"padding:10px 0\">Staging Load-Test Credit</td><td style=\"padding:10px 0;color:#6b6b6b\">Nina Okoro</td><td style=\"padding:10px 0;text-align:right;font-family:monospace;color:#6b6b6b\">-$310.00</td></tr>\
      <tr><td style=\"padding:12px 0;font-weight:600\">Net Q4 Settlement</td><td style=\"padding:12px 0;color:#6b6b6b\">billing@northwind.example</td><td style=\"padding:12px 0;text-align:right;font-family:monospace;font-weight:600\">$9,300.00</td></tr>\
    </tbody>\
  </table>\
  <div style=\"margin:18px 0;padding:14px 16px;background:#f5f5f5;border:1px solid #e4e4e4\">\
    <div style=\"font-family:monospace;font-size:11px;text-transform:uppercase;color:#6b6b6b;margin-bottom:6px\">Rollback &amp; Verification Notes</div>\
    <p style=\"margin:0 0 8px;font-size:13px;color:#3a3a3a\">1. Primary IMAP and Graph sync remain live throughout DNS propagation; dual-write stays enabled for 24 hours after cutover.</p>\
    <p style=\"margin:0 0 8px;font-size:13px;color:#3a3a3a\">2. Automated smoke checks run every 60 seconds against us-east and eu-west gateways with instant fallback to standby pods.</p>\
    <p style=\"margin:0;font-size:13px;color:#3a3a3a\">3. Post-cutover audit logs archive automatically to the client-owned encrypted vault with zero remote telemetry.</p>\
  </div>\
  <p style=\"margin:16px 0;font-size:14px;color:#3a3a3a\">Reply with confirmation or open the live cutover dashboard at <a href=\"https://status.lakeside.example/cutover/q4-2026\">status.lakeside.example/cutover/q4-2026</a>.</p>\
  <div style=\"margin-top:20px;padding-top:12px;border-top:1px solid #e4e4e4;display:flex;justify-content:space-between;font-size:12px;color:#6b6b6b\">\
    <span>Lakeside Operations · Automated Settlement Dispatch</span>\
    <span style=\"font-family:monospace\">Ref NW-4092 · Verified</span>\
  </div>\
</div>";

    s.body = Body {
        id: Some(msg_id.clone()),
        html: Some(html_body.into()),
        text: Some(
            "Final Q4 Cutover & Settlement Sheet ($9,300.00 net). All 11 pre-flight items are complete across Northwind, Lakeside, Brightwater, and Harbor.".into(),
        ),
        blocked_images: 0,
        earlier,
    };

    s.reader.reset_for_message();
    s.reader.auth = Some(pm_core::AuthResults::from_verdicts(Some("pass"), Some("pass"), Some("pass")));
    s.reader.route_provider_override = Some("Microsoft 365".into());
    s.reader.toolbar_label_override = Some("Thread · 12 messages · HTML".into());

    s.ai.availability = Availability::Available;
    s.ai.enabled = true;
    s.ai.summary_open = true;
    s.ai.summary_collapsed = false;
    s.ai.summaries.insert(
        msg_id,
        ThreadSummaryState::Ready(ThreadSummary {
            bullets: vec![
                "11 earlier updates confirm DNS TTL (60s), TLS renewals, and load tests passed.".into(),
                "Mira posted the final HTML Q4 settlement sheet totaling $9,300.00 net.".into(),
                "Sign-off needed before 17:00 EST ahead of Monday's 07:00 EST cutover.".into(),
            ],
            quick_replies: vec![
                "Approved, release settlement".into(),
                "Hold pending audit log check".into(),
                "Confirmed for 07:00 cutover".into(),
            ],
        }),
    );

    // In `--snap` headless screenshots there is no live WKWebView; draw the canvas preview so the
    // shot shows the HTML card clipped inside the long thread. In `cargo test` and live windows
    // (`!rune::is_headless()`), keep `html_preview = None` so `reader-slot` and WKWebView mount.
    if rune::is_headless() {
        s.reader.html_preview = Some(HtmlCanvasPreview {
            brand: "lake".into(),
            ref_id: "Cutover #Q4-2026-12".into(),
            blocked_banner_name: None,
            blocked_banner_dims: None,
            eyebrow: "Net Q4 Settlement · billing@northwind.example".into(),
            amount: "$9,300.00".into(),
            status_pill: "Ready for sign-off".into(),
            intro: "All eleven pre-flight items are complete across Northwind, Lakeside, Brightwater, and Harbor.".into(),
            ledger: vec![
                ("Managed Portal Seats (16 named)".into(), "$6,400.00".into(), false),
                ("Archive Export & Verification".into(), "$1,850.00".into(), false),
                ("Harbor Webhook Cluster & DNS Cutover".into(), "$1,360.00".into(), false),
                ("Staging Load-Test Credit".into(), "-$310.00".into(), false),
                ("Net Q4 Settlement".into(), "$9,300.00".into(), true),
            ],
            cta_label: "Open cutover dashboard".into(),
            cta_url: "https://status.lakeside.example/cutover/q4-2026".into(),
            trace_id: "Ref NW-4092 · Verified".into(),
            footer_left: "Lakeside Operations · Automated Settlement Dispatch".into(),
            footer_right: "Cutover checklist · Support".into(),
        });
    }
}

/// Builds a real in-memory [`pm_store::Store`] populated with neutral `.example` accounts, a
/// 10-message thread (9 earlier + 1 open latest message), and a short 2-message thread, along
/// with the raw RFC 5322 message bodies (since `Store::open_in_memory()` has no on-disk `bodies/`
/// directory). Used by both the `reading-long-thread-real` scene and headless tests to exercise
/// the exact non-sample `sync_reader_for_store` code path.
pub fn build_real_thread_store(unread_earlier: &[usize], html: bool) -> (pm_store::Store, std::collections::HashMap<MessageId, Vec<u8>>) {
    let mut store = pm_store::Store::open_in_memory().expect("in-memory store");
    let mut raw_bodies = std::collections::HashMap::new();
    let accts = accounts();
    for a in &accts {
        store.upsert_account(a).expect("upsert account");
        let mb = pm_core::Mailbox {
            id: MailboxId::for_remote(&a.id, "INBOX"),
            account: a.id.clone(),
            remote_name: "INBOX".into(),
            name: "Inbox".into(),
            role: pm_core::MailboxRole::Inbox,
            uid_validity: Some(1),
            unread: 1,
            total: 10,
        };
        store.upsert_mailbox(&mb).expect("upsert mailbox");
    }

    let acct0 = &accts[0];
    let mb0 = MailboxId::for_remote(&acct0.id, "INBOX");
    let thread_id = ThreadId::new("real-thread-q4-cutover");
    let subject = "Re: Q4 portal cutover schedule and audit checklist";

    let earlier_specs: [(&str, &str, &str, i64); 9] = [
        (
            "Jordan Lee",
            "jordan@brightwater.example",
            "Opening the Q4 cutover thread so legal, billing, and ops stay synced before Monday.",
            21 * 86_400,
        ),
        (
            "Alex Rivera",
            "support@fernhill.example",
            "Confirmed Monday 07:00 EST maintenance window with zero-downtime failover.",
            18 * 86_400,
        ),
        ("Mira Santos", "mira@lakeside.example", "Lakeside exhibits queue is cleared; only the Q3 archive export remains.", 14 * 86_400),
        ("Sam Okafor", "sam@harbor.example", "Harbor webhook signing keys rotated in staging and verified against replay.", 10 * 86_400),
        ("Theo Marsh", "theo@cedar.example", "DNS TTL lowered to 60s across northwind.example and fernhill.example zones.", 7 * 86_400),
        ("Nina Okoro", "nina@harbor.example", "Load test passed at 4,200 concurrent IMAP sessions with p99 latency at 48ms.", 5 * 86_400),
        ("Jordan Lee", "jordan@brightwater.example", "Brightwater partners signed off on the 16 named seats and audit export.", 4 * 86_400),
        ("Sam Okafor", "sam@harbor.example", "Invoice #NW-4092 reconciled; awaiting final net settlement breakdown.", 2 * 86_400),
        ("Nina Okoro", "nina@harbor.example", "Green light from infrastructure; Mira is posting the final checklist next.", 4 * 3_600),
    ];

    let mut msgs = Vec::with_capacity(12);
    for (idx, (name, email, snippet, age_secs)) in earlier_specs.iter().enumerate() {
        let seen = !unread_earlier.contains(&idx);
        let id = MessageId::imap(&mb0, 1, 500 + idx as u32);
        let msg_id_hdr = format!("<q4-cutover-{idx}@northwind.example>");
        msgs.push(MessageMeta {
            id: id.clone(),
            account: acct0.id.clone(),
            mailbox: mb0.clone(),
            uid: 500 + idx as u32,
            remote_id: None,
            thread: thread_id.clone(),
            message_id: Some(msg_id_hdr),
            in_reply_to: if idx == 0 { None } else { Some(format!("<q4-cutover-{}@northwind.example>", idx - 1)) },
            references: Vec::new(),
            from: Some(Address::new(Some(*name), *email)),
            to: vec![Address::new(None, acct0.email.clone())],
            cc: Vec::new(),
            subject: subject.into(),
            snippet: (*snippet).into(),
            date: NOW - age_secs,
            flags: Flags { seen, ..Flags::default() },
            size: 1800,
            has_attachments: false,
        });
    }

    let open_id = MessageId::imap(&mb0, 1, 509);
    msgs.push(MessageMeta {
        id: open_id.clone(),
        account: acct0.id.clone(),
        mailbox: mb0.clone(),
        uid: 509,
        remote_id: None,
        thread: thread_id,
        message_id: Some("<q4-cutover-9@northwind.example>".into()),
        in_reply_to: Some("<q4-cutover-8@northwind.example>".into()),
        references: Vec::new(),
        from: Some(Address::new(Some("Mira Santos"), "mira@lakeside.example")),
        to: vec![Address::new(None, acct0.email.clone())],
        cc: vec![Address::new(None, "jordan@brightwater.example"), Address::new(None, "sam@harbor.example")],
        subject: subject.into(),
        snippet: "All nine pre-flight checks passed. Posting the final Q4 cutover runbook and sign-off items below.".into(),
        date: NOW - 19 * 60,
        flags: Flags { seen: true, ..Flags::default() },
        size: 6400,
        has_attachments: false,
    });

    // Short 2-message thread on billing@northwind.example so tests can verify short threads don't scroll.
    let acct1 = &accts[1];
    let mb1 = MailboxId::for_remote(&acct1.id, "INBOX");
    let short_thread = ThreadId::new("real-thread-short-invoice");
    let short_earlier_id = MessageId::imap(&mb1, 1, 600);
    let short_open_id = MessageId::imap(&mb1, 1, 601);
    msgs.push(MessageMeta {
        id: short_earlier_id.clone(),
        account: acct1.id.clone(),
        mailbox: mb1.clone(),
        uid: 600,
        remote_id: None,
        thread: short_thread.clone(),
        message_id: Some("<inv-2291-0@oakline.example>".into()),
        in_reply_to: None,
        references: Vec::new(),
        from: Some(Address::new(Some("Sam Okafor"), "sam@oakline.example")),
        to: vec![Address::new(None, acct1.email.clone())],
        cc: Vec::new(),
        subject: "Invoice INV-2291 credit memo".into(),
        snippet: "Could you confirm the duplicate October retainer line was credited?".into(),
        date: NOW - 86_400,
        flags: Flags { seen: true, ..Flags::default() },
        size: 1024,
        has_attachments: false,
    });
    msgs.push(MessageMeta {
        id: short_open_id.clone(),
        account: acct1.id.clone(),
        mailbox: mb1,
        uid: 601,
        remote_id: None,
        thread: short_thread,
        message_id: Some("<inv-2291-1@oakline.example>".into()),
        in_reply_to: Some("<inv-2291-0@oakline.example>".into()),
        references: Vec::new(),
        from: Some(Address::new(Some("Sam Okafor"), "sam@oakline.example")),
        to: vec![Address::new(None, acct1.email.clone())],
        cc: Vec::new(),
        subject: "Invoice INV-2291 credit memo".into(),
        snippet: "Confirmed, the $1,850.00 credit memo landed cleanly. Thanks Alex!".into(),
        date: NOW - 48 * 60,
        flags: Flags { seen: true, ..Flags::default() },
        size: 920,
        has_attachments: false,
    });

    store.upsert_messages(&mut msgs).expect("upsert messages");

    // Store raw RFC 5322 bodies for earlier messages so keyboard/click expansion loads real bodies.
    for (idx, (name, email, snippet, _)) in earlier_specs.iter().enumerate() {
        let id = MessageId::imap(&mb0, 1, 500 + idx as u32);
        let raw = format!(
            "From: {name} <{email}>\r\nTo: support@fernhill.example\r\nSubject: {subject}\r\nContent-Type: text/plain; charset=utf-8\r\n\r\n{snippet}\r\n\r\nAll verification artifacts are archived in the local audit log."
        );
        store.put_body(&id, raw.as_bytes(), snippet).expect("put earlier body");
        raw_bodies.insert(id, raw.into_bytes());
    }

    let plain_open_text = "\
Hi Alex,

All nine pre-flight workstreams are green across Northwind, Lakeside, Brightwater, and Harbor. Here is the final cutover runbook for Monday's 07:00 EST window so everyone has the exact sequence in one place.

1. DNS and TLS handoff: Theo lowered TTLs to 60 seconds across `northwind.example` and `fernhill.example`, and OCSP stapling is verified on both `us-east` and `eu-west` gateways.

2. IMAP and Graph dual-write: Nina's load test held 4,200 concurrent IMAP sessions at 48ms p99 latency. Dual-write stays active for 24 hours after cutover so rollback remains a single flag flip if any downstream webhook stalls.

3. Webhook signing and replay checks: Sam rotated the Harbor inbound signing keys in staging and validated strict timestamp windows against replay. No dropped events across the 12-hour soak run.

4. Named seats and archive export: Jordan signed off on all 16 Brightwater seats, and the Q3 Lakeside archive bundle finished verifying SHA-256 checksums across all 412 exhibits.

5. Settlement reconciliation: Invoice #NW-4092 is reconciled at $9,300.00 net after the staging load-test credit. Billing is ready to release the batch as soon as you reply with final sign-off before 17:00 EST.

6. Post-cutover monitoring: Automated smoke probes run every 60 seconds for 48 hours and write results strictly to the local encrypted audit vault with zero external telemetry.

7. Rollback trigger and escalation path: If IMAP IDLE reconnect error rates cross 0.5% or Graph delta sync lags more than 90 seconds over two consecutive probe windows, Theo flips the traffic weight back to the primary pool and alerts the on-call rotation immediately.

8. Customer communication window: Jordan will post the completion note to Brightwater Partners at 07:30 EST once Nina signs off on the post-cutover verification log below.

```cutover-smoke.log · staging dry-run | 0 failures · 14.2s
06:58:10 [dns]   northwind.example TTL=60s verified on us-east, eu-west
06:58:14 [tls]   OCSP stapling active (expires 2027-03-04)
06:58:19 [imap]  4,200 concurrent IDLE sessions · p99=48ms
06:58:24 [hook]  Harbor replay check passed · 0 dropped events
```

Please reply here once you've reviewed the checklist and we will lock the Monday cutover window.

Best,
Mira

On Thu, Dec 4, 2026 at 5:30 PM, Nina Okoro <nina@harbor.example> wrote:
> Green light from infrastructure; Mira is posting the final checklist next.
> All staging nodes are warm and standby failover tested under load.
> Let us know if Brightwater needs an earlier dry-run slot on Sunday evening.";

    let raw_open = if html {
        format!(
            "From: Mira Santos <mira@lakeside.example>\r\n\
To: alex@northwind.example\r\n\
Cc: jordan@brightwater.example, sam@harbor.example\r\n\
Subject: {subject}\r\n\
Authentication-Results: mx.northwind.example; spf=pass; dkim=pass; dmarc=pass\r\n\
MIME-Version: 1.0\r\n\
Content-Type: multipart/alternative; boundary=\"pm-cutover-bound\"\r\n\r\n\
--pm-cutover-bound\r\n\
Content-Type: text/plain; charset=utf-8\r\n\r\n\
{plain_open_text}\r\n\
--pm-cutover-bound\r\n\
Content-Type: text/html; charset=utf-8\r\n\r\n\
<html><body>\
<img src=\"https://cdn.lakeside.example/q4-cutover-header.png\" alt=\"Q4 Cutover\" width=\"600\" height=\"120\" />\
<h2>Final Q4 Cutover Runbook &amp; Settlement Sheet</h2>\
<p>All nine pre-flight workstreams are green across Northwind, Lakeside, Brightwater, and Harbor.</p>\
<p>Dual-write stays active for 24 hours after Monday's 07:00 EST window, and automated smoke probes verify IMAP, Graph, and Resend delivery every 60 seconds.</p>\
<p>Net Q4 settlement totals $9,300.00 after the staging load-test credit. Reply with final sign-off before 17:00 EST.</p>\
</body></html>\r\n\
--pm-cutover-bound--\r\n"
        )
    } else {
        format!(
            "From: Mira Santos <mira@lakeside.example>\r\n\
To: alex@northwind.example\r\n\
Cc: jordan@brightwater.example, sam@harbor.example\r\n\
Subject: {subject}\r\n\
Authentication-Results: mx.northwind.example; spf=pass; dkim=pass; dmarc=pass\r\n\
Content-Type: text/plain; charset=utf-8\r\n\r\n\
{plain_open_text}\r\n"
        )
    };
    store.put_body(&open_id, raw_open.as_bytes(), plain_open_text).expect("put open body");
    raw_bodies.insert(open_id, raw_open.into_bytes());

    let short_raw = "From: Sam Okafor <sam@oakline.example>\r\n\
To: billing@northwind.example\r\n\
Subject: Invoice INV-2291 credit memo\r\n\
Authentication-Results: mx.northwind.example; spf=pass; dkim=pass\r\n\
Content-Type: text/plain; charset=utf-8\r\n\r\n\
Confirmed, the $1,850.00 credit memo landed cleanly. Thanks Alex!\r\n";
    store
        .put_body(&short_open_id, short_raw.as_bytes(), "Confirmed, the $1,850.00 credit memo landed cleanly. Thanks Alex!")
        .expect("put short body");
    raw_bodies.insert(short_open_id, short_raw.as_bytes().to_vec());
    let short_earlier_raw = b"From: Sam Okafor <sam@oakline.example>\r\nSubject: Invoice INV-2291 credit memo\r\n\r\nCould you confirm the duplicate October retainer line was credited?\r\n";
    store
        .put_body(&short_earlier_id, short_earlier_raw, "Could you confirm the duplicate October retainer line was credited?")
        .expect("put short earlier");
    raw_bodies.insert(short_earlier_id, short_earlier_raw.to_vec());

    (store, raw_bodies)
}

/// Loads `item_idx` from a real [`pm_store::Store`] into `AppState` via the exact non-sample
/// `sync_reader_for_store` code path (never setting `s.sample = true`).
pub fn open_real_thread_from_store(
    s: &mut AppState,
    store: &pm_store::Store,
    raw_bodies: &std::collections::HashMap<MessageId, Vec<u8>>,
    item_idx: usize,
) {
    s.phase = Phase::Inbox;
    s.sample = false;
    s.clock_now = Some(NOW);
    s.accounts = store.accounts().unwrap_or_default();
    s.items = store.list(&crate::state::Folder::AllInboxes.filter(), 50).unwrap_or_default();
    s.unread = store.unread_inbox_count().unwrap_or(0);
    s.inbox.needs_reply_count = store.needs_reply_count().unwrap_or(0);
    s.selected = (!s.items.is_empty()).then_some(item_idx.min(s.items.len().saturating_sub(1)));
    if let Some(item) = s.selected_item().cloned() {
        let store_raw = store.body(&item.meta.id).ok().flatten();
        let raw = store_raw.as_deref().or_else(|| raw_bodies.get(&item.meta.id).map(Vec::as_slice));
        s.sync_reader_for_store(store, &item, raw);
    }
}

/// `reading-long-thread-real`: 10-message thread built via the real non-sample `pm_store::Store`
/// and `sync_reader_for_store` code path with neutral `.example` data. Verifies real collapse gap
/// computation and instant landing on the open message's header.
pub fn reading_long_thread_real(s: &mut AppState) {
    let (store, raw_bodies) = build_real_thread_store(&[], false);
    open_real_thread_from_store(s, &store, &raw_bodies, 0);
    s.sample_items = s.items.clone();
    s.sample = true;
}

/// Shared base fixture for Package SM scenes: a Microsoft 365 work parent (`alex@fernhill.example`)
/// with three real `parent: Some(...)` shared children (`support@`, `billing@`, `legal@`) covering
/// `SendAs`, `OnBehalf`, and `None` (read-only), all `.example` domains only.
fn seed_shared_work_accounts(s: &mut AppState, has_shared_scopes: bool) -> AccountId {
    use crate::settings::{AccountPrefs, AccountStats, SyncWindow};
    use crate::shared::{SharedConsentState, SharedParentMeta, SharedSuggestion};

    let parent_id = AccountId::new("m365-parent");
    let support_id = AccountId::new("m365-support");
    let billing_id = AccountId::new("m365-billing");
    let legal_id = AccountId::new("m365-legal");

    if let Some(me) = s.me.as_mut() {
        me.plan = "plus".into();
        me.plan_limits.mailboxes = None;
    }

    s.accounts = vec![
        Account {
            id: parent_id.clone(),
            provider: ProviderKind::Graph,
            email: "alex@fernhill.example".into(),
            display_name: Some("Alex Rivera".into()),
            color: 0,
            imap: None,
            aliases: vec![],
            parent: None,
            send_mode: pm_core::SendMode::Unknown,
        },
        Account {
            id: support_id.clone(),
            provider: ProviderKind::Graph,
            email: "support@fernhill.example".into(),
            display_name: Some("Support".into()),
            color: 3,
            imap: None,
            aliases: vec![],
            parent: Some(parent_id.clone()),
            send_mode: pm_core::SendMode::SendAs,
        },
        Account {
            id: billing_id.clone(),
            provider: ProviderKind::Graph,
            email: "billing@fernhill.example".into(),
            display_name: Some("Billing".into()),
            color: 1,
            imap: None,
            aliases: vec![],
            parent: Some(parent_id.clone()),
            send_mode: pm_core::SendMode::OnBehalf,
        },
        Account {
            id: legal_id.clone(),
            provider: ProviderKind::Graph,
            email: "legal@fernhill.example".into(),
            display_name: Some("Legal".into()),
            color: 5,
            imap: None,
            aliases: vec![],
            parent: Some(parent_id.clone()),
            send_mode: pm_core::SendMode::None,
        },
    ];
    for a in &s.accounts {
        let key = crate::rules::mailbox_key(a);
        let mut prefs = AccountPrefs::for_account(a.is_shared());
        prefs.provider_choice = Some(crate::state::ProviderChoice::Microsoft);
        if !a.is_shared() {
            prefs.sync_window = SyncWindow::Year1;
        }
        s.prefs.account_prefs.insert(key, prefs);
    }
    s.shared.parents.insert(
        parent_id.clone(),
        SharedParentMeta {
            is_work_or_school: true,
            tenant: Some("11111111-2222-3333-4444-555555555555".into()),
            has_shared_scopes,
            consent: if has_shared_scopes { SharedConsentState::Granted } else { SharedConsentState::NotConsented },
            banner_dismissed: false,
        },
    );
    s.shared.suggestions.insert(
        parent_id.clone(),
        vec![
            SharedSuggestion {
                email: "intake@fernhill.example".into(),
                name: Some("Client Intake".into()),
                reason: "you replied as this mailbox 3 times".into(),
                total: 842,
                unread: 4,
                selected: true,
            },
            SharedSuggestion {
                email: "accounts@fernhill.example".into(),
                name: Some("Accounts".into()),
                reason: "opens with your sign-in".into(),
                total: 1_205,
                unread: 1,
                selected: true,
            },
        ],
    );
    if let Some(st) = s.settings.as_mut() {
        for (id, msgs, bytes) in [
            (&parent_id, 12_480u64, 620 * 1_048_576u64),
            (&support_id, 4_210, 210 * 1_048_576),
            (&billing_id, 1_842, 115 * 1_048_576),
            (&legal_id, 610, 48 * 1_048_576),
        ] {
            st.loaded.account_stats.insert(id.clone(), AccountStats { messages: msgs, local_bytes: bytes, synced_at: Some(now() - 14) });
        }
    }
    parent_id
}

/// `shared-settings-detail`: work Microsoft 365 parent Account Detail with consented shared
/// mailboxes list (`Send As`, `On behalf of you`, `Read only`) and local-header suggestions.
pub fn shared_settings_detail(s: &mut AppState) {
    settings(s, crate::settings::Section::AccountDetail);
    let pid = seed_shared_work_accounts(s, true);
    s.sync_errors.clear();
    if let Some(st) = s.settings.as_mut() {
        st.detail_account = Some(pid);
        st.detail_name = rune::TextEdit::new("Alex Rivera");
    }
}

/// `shared-settings-consent`: work Microsoft 365 parent before step-up consent, showing the
/// one-time banner and "Allow access to shared mailboxes" card.
pub fn shared_settings_consent(s: &mut AppState) {
    settings(s, crate::settings::Section::AccountDetail);
    let pid = seed_shared_work_accounts(s, false);
    s.accounts.retain(|a| !a.is_shared());
    s.sync_errors.clear();
    if let Some(st) = s.settings.as_mut() {
        st.detail_account = Some(pid);
        st.detail_name = rune::TextEdit::new("Alex Rivera");
    }
}

/// `shared-settings-needs-admin`: tenant requires admin approval (`AADSTS90094`).
pub fn shared_settings_needs_admin(s: &mut AppState) {
    shared_settings_consent(s);
    if let Some(meta) = s.shared.parents.get_mut(&AccountId::new("m365-parent")) {
        meta.consent = crate::shared::SharedConsentState::NeedsAdmin { tenant: Some("11111111-2222-3333-4444-555555555555".into()) };
    }
}

/// `shared-settings-child`: shared mailbox child detail page (`billing@fernhill.example`).
pub fn shared_settings_child(s: &mut AppState) {
    settings(s, crate::settings::Section::AccountDetail);
    let _ = seed_shared_work_accounts(s, true);
    s.sync_errors.clear();
    if let Some(st) = s.settings.as_mut() {
        st.detail_account = Some(AccountId::new("m365-billing"));
        st.detail_name = rune::TextEdit::new("Billing");
    }
}

/// `shared-add-sheet`: Add shared mailboxes modal with 3 probed addresses (200 Opens, 403 No access,
/// 404 No mailbox) and Free-tier mailbox count.
pub fn shared_add_sheet(s: &mut AppState) {
    use crate::shared::{ProbeRow, ProbeStatus};
    shared_settings_detail(s);
    // Keep 2 mailboxes connected on Free (limit 3) to illustrate the Free-tier count line.
    s.accounts.truncate(2);
    if let Some(me) = s.me.as_mut() {
        me.plan = "free".into();
        me.plan_limits.mailboxes = Some(3);
    }
    let pid = AccountId::new("m365-parent");
    s.open_shared_sheet(&pid);
    if let Some(sh) = s.shared.sheet.as_mut() {
        sh.input = rune::TextEdit::new("intake@fernhill.example\nexecutive@fernhill.example\nmissing@fernhill.example");
        sh.rows = vec![
            ProbeRow { email: "intake@fernhill.example".into(), status: ProbeStatus::Opens { total: 4_210, unread: 12 } },
            ProbeRow { email: "executive@fernhill.example".into(), status: ProbeStatus::NoAccess },
            ProbeRow { email: "missing@fernhill.example".into(), status: ProbeStatus::NotFound { domain: "fernhill.example".into() } },
        ];
    }
}

/// `shared-sidebar`: Inbox showing grouped indented shared children under a work parent,
/// a second parent with > 3 children collapsed by default, and a non-auth NoAccess warning banner
/// on one shared child while the parent stays healthy.
pub fn shared_sidebar(s: &mut AppState) {
    inbox(s);
    let pid = seed_shared_work_accounts(s, true);
    // Remap sample items across the work parent and its first two shared children so unread counts show.
    let support_id = AccountId::new("m365-support");
    let billing_id = AccountId::new("m365-billing");
    let legal_id = AccountId::new("m365-legal");
    for (idx, it) in s.sample_items.iter_mut().enumerate() {
        let (acct, email, hue) = match idx % 4 {
            0 => (&support_id, "support@fernhill.example", 3u8),
            1 => (&pid, "alex@fernhill.example", 0u8),
            2 => (&support_id, "support@fernhill.example", 3u8),
            _ => (&billing_id, "billing@fernhill.example", 1u8),
        };
        it.meta.account = acct.clone();
        it.account_email = email.into();
        it.account_color = hue;
        if let Some(to0) = it.meta.to.first_mut() {
            to0.email = email.into();
        }
        if let Some(from) = it.meta.from.as_mut()
            && from.name.as_deref() == Some("Stripe")
        {
            from.name = Some("Northstar Pay".into());
            from.email = "receipts@northstar.example".into();
        }
    }
    // Second work parent with 5 shared mailboxes (defaults collapsed because > 3).
    let ops_parent = AccountId::new("m365-harbor");
    s.accounts.push(Account {
        id: ops_parent.clone(),
        provider: ProviderKind::Graph,
        email: "alex@harbor.example".into(),
        display_name: Some("Harbor".into()),
        color: 4,
        imap: None,
        aliases: vec![],
        parent: None,
        send_mode: pm_core::SendMode::Unknown,
    });
    for (k, local) in ["desk", "ops", "finance", "hr", "security"].into_iter().enumerate() {
        s.accounts.push(Account {
            id: AccountId::new(format!("harbor-shared-{k}")),
            provider: ProviderKind::Graph,
            email: format!("{local}@harbor.example"),
            display_name: Some(crate::shared::default_display_name(local)),
            color: ((k + 2) % 8) as u8,
            imap: None,
            aliases: vec![],
            parent: Some(ops_parent.clone()),
            send_mode: pm_core::SendMode::SendAs,
        });
    }
    s.sys.shared_warnings.push(crate::shared::SharedWarning {
        account: legal_id,
        parent: pid,
        email: "legal@fernhill.example".into(),
        parent_email: "alex@fernhill.example".into(),
        color: 5,
        kind: crate::shared::SharedWarningKind::NoAccess,
        dismissed: false,
    });
    s.set_folder(crate::state::Folder::AllInboxes);
    s.inbox.account_unreads.clear();
    for it in &s.items {
        if it.meta.unread() {
            *s.inbox.account_unreads.entry(it.meta.account.clone()).or_default() += 1;
        }
    }
    if !s.items.is_empty() {
        s.selected = Some(0);
        s.body = body(&s.items[0]);
        apply_reader(s, 0);
    }
}

/// `shared-onboarding`: Onboarding Step 04 card ("We found 4 shared mailboxes you can open")
/// showing Free-tier batch math (`Adds 4 · You have 1 of 3 on Free`).
pub fn shared_onboarding(s: &mut AppState) {
    crate::onboarding::samples::accounts(s);
    let pid = seed_shared_work_accounts(s, true);
    s.accounts.truncate(1);
    if let Some(me) = s.me.as_mut() {
        me.plan = "free".into();
        me.plan_limits.mailboxes = Some(3);
    }
    s.shared.suggestions.insert(
        pid,
        vec![
            crate::shared::SharedSuggestion {
                email: "support@fernhill.example".into(),
                name: Some("Support".into()),
                reason: "you replied as this mailbox 6 times".into(),
                total: 4_210,
                unread: 14,
                selected: true,
            },
            crate::shared::SharedSuggestion {
                email: "billing@fernhill.example".into(),
                name: Some("Billing".into()),
                reason: "you replied as this mailbox 2 times".into(),
                total: 1_842,
                unread: 3,
                selected: true,
            },
            crate::shared::SharedSuggestion {
                email: "legal@fernhill.example".into(),
                name: Some("Legal".into()),
                reason: "opens with your sign-in".into(),
                total: 610,
                unread: 0,
                selected: true,
            },
            crate::shared::SharedSuggestion {
                email: "intake@fernhill.example".into(),
                name: Some("Client Intake".into()),
                reason: "opens with your sign-in".into(),
                total: 320,
                unread: 1,
                selected: true,
            },
        ],
    );
}

/// `shared-compose`: Compose window with a read-only shared mailbox selected (`legal@fernhill.example`)
/// displaying the unobstructed pre-send warning banner and dimmed Send button.
pub fn shared_compose(s: &mut AppState) {
    shared_sidebar(s);
    s.sys.shared_warnings.clear();
    let choices = crate::compose::from_choices_with(&s.accounts[..4], |_| vec![], |a| s.account_provider_choice(a));
    let mut c = crate::compose::Compose::new_message(choices, Some(&AccountId::new("m365-legal")));
    c.to_chips.push(crate::compose::RecipientChip::new(
        pm_core::Address::new(Some("Jordan Lee"), "jordan@lakeside.example"),
        "legal@fernhill.example",
    ));
    c.subject = rune::TextEdit::new("Contract redline review");
    c.body = rune::TextEdit::new("Hi Jordan,\n\nAttached are our notes on Section 4.\n");
    c.from_open = false;
    s.compose = Some(c);
}

/// `shared-compose-from`: Compose window with the From menu open showing shared-mailbox suffixes
/// (`Send As`, `· on behalf of you`, `(read only)`).
pub fn shared_compose_from(s: &mut AppState) {
    shared_compose(s);
    if let Some(c) = s.compose.as_mut() {
        c.from_open = true;
    }
}

/// `shared-compose-behalf`: Compose window with an `OnBehalf` shared mailbox selected
/// (`billing@fernhill.example`), showing the slim "Alex Rivera on behalf of Billing" line.
pub fn shared_compose_behalf(s: &mut AppState) {
    shared_sidebar(s);
    s.sys.shared_warnings.clear();
    let choices = crate::compose::from_choices_with(&s.accounts[..4], |_| vec![], |a| s.account_provider_choice(a));
    let mut c = crate::compose::Compose::new_message(choices, Some(&AccountId::new("m365-billing")));
    c.to_chips.push(crate::compose::RecipientChip::new(
        pm_core::Address::new(Some("Mira Santos"), "mira@lakeside.example"),
        "billing@fernhill.example",
    ));
    c.subject = rune::TextEdit::new("March invoice #1042");
    c.body = rune::TextEdit::new("Hi Mira,\n\nPlease find the updated invoice attached.\n");
    s.compose = Some(c);
}
