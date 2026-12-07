//! Package A sample scenes covering all Doop inbox parity frames (`inbox-unified` through
//! `inbox-09`, plus Starred, Follow-ups, and Compose follow-up).
//!
//! Fictional people and `.example` domains only. Never active Gmail (Gmail is coming soon).

use std::collections::{HashMap, HashSet};

use pm_core::{
    Account, AccountId, Address, Draft, DraftKind, DraftState, Endpoint, Flags, ImapSettings, Mailbox, MailboxId, MailboxRole, MessageId,
    MessageMeta, ProviderKind, Security, ThreadId,
};
use pm_store::{FollowUp, ListItem, MergedAccount, MergedConversation, SmartView, ThreadMessage};
use time::{Date, Month, Time, UtcOffset};

use crate::inbox_view::{Density, GroupBy, RailHover, RowTag, RowTagTone};
use crate::sample;
use crate::state::{AppState, Body, Folder, Phase, Sheet};

const NOW: i64 = 1_796_395_260; // Fri 4 Dec 2026, 09:41 EST.

fn local_ts(day: u8, hour: u8, min: u8, offset: UtcOffset) -> i64 {
    let date = Date::from_calendar_date(2026, Month::December, day).unwrap_or(Date::MIN);
    let tm = Time::from_hms(hour, min, 0).unwrap_or(Time::MIDNIGHT);
    date.with_time(tm).assume_offset(offset).unix_timestamp()
}

fn accounts_8() -> Vec<Account> {
    type AccountSpec<'a> = (&'a str, &'a str, &'a str, ProviderKind, Option<&'a str>, u8);
    let specs: [AccountSpec<'_>; 8] = [
        ("acct-1", "northwind.example", "alex@northwind.example", ProviderKind::Imap, Some("imap.gmail.com"), 0),
        ("acct-2", "billing@northwind", "billing@northwind.example", ProviderKind::Imap, Some("imap.gmail.com"), 1),
        ("acct-3", "Outlook · personal", "alex.rivera@outlook.example", ProviderKind::Graph, None, 2),
        ("acct-4", "Fernhill support", "support@fernhill.example", ProviderKind::Graph, None, 3),
        ("acct-5", "hello@harbor.example", "hello@harbor.example", ProviderKind::Resend, None, 4),
        ("acct-6", "alerts@harbor.example", "alerts@harbor.example", ProviderKind::Resend, None, 5),
        ("acct-7", "me@alexrivera.example", "me@alexrivera.example", ProviderKind::Imap, Some("imap.fastmail.com"), 6),
        ("acct-8", "iCloud", "alex@icloud.example", ProviderKind::Imap, Some("imap.mail.me.com"), 7),
    ];
    specs
        .into_iter()
        .map(|(id, name, email, provider, host, color)| {
            let imap = host.map(|h| ImapSettings {
                imap: Endpoint::new(h, 993, Security::Tls),
                smtp: Endpoint::new(h.replace("imap.", "smtp."), 465, Security::Tls),
                username: email.into(),
            });
            Account {
                id: AccountId::new(id),
                provider,
                email: email.into(),
                display_name: Some(name.into()),
                color,
                imap,
                aliases: vec![],
                parent: None,
                send_mode: pm_core::SendMode::Unknown,
            }
        })
        .collect()
}

fn default_mailboxes(accounts: &[Account]) -> Vec<Mailbox> {
    let mut out = Vec::new();
    for (idx, a) in accounts.iter().enumerate() {
        let unread = match idx {
            0 => 9,
            1 => 4,
            3 => 6,
            4 => 3,
            5 => 2,
            _ => 0,
        };
        out.push(Mailbox {
            id: MailboxId::for_remote(&a.id, "INBOX"),
            account: a.id.clone(),
            remote_name: "INBOX".into(),
            name: "Inbox".into(),
            role: MailboxRole::Inbox,
            uid_validity: Some(1),
            unread,
            total: unread + 12,
        });
        if idx == 0 {
            for (remote, display, u) in [
                ("Clients", "Clients", 5),
                ("Clients/Brightwater Partners", "Brightwater Partners", 3),
                ("Billing", "Billing", 2),
                ("Deploys", "Deploys", 2),
            ] {
                out.push(Mailbox {
                    id: MailboxId::for_remote(&a.id, remote),
                    account: a.id.clone(),
                    remote_name: remote.into(),
                    name: display.into(),
                    role: MailboxRole::Other,
                    uid_validity: Some(1),
                    unread: u,
                    total: u + 4,
                });
            }
        } else if idx == 3 {
            for (remote, display, u) in [("Escalations", "Escalations", 2), ("Archive · FY25", "Archive · FY25", 0)] {
                out.push(Mailbox {
                    id: MailboxId::for_remote(&a.id, remote),
                    account: a.id.clone(),
                    remote_name: remote.into(),
                    name: display.into(),
                    role: MailboxRole::Other,
                    uid_validity: Some(1),
                    unread: u,
                    total: u + 6,
                });
            }
        }
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn mk_item(
    accounts: &[Account],
    acct_idx: usize,
    uid: u32,
    from_name: &str,
    from_email: &str,
    subject: &str,
    snippet: &str,
    date: i64,
    unread: bool,
    flagged: bool,
    thread_count: u32,
    has_attachments: bool,
) -> ListItem {
    let a = &accounts[acct_idx];
    let mb = MailboxId::for_remote(&a.id, "INBOX");
    let id = MessageId::imap(&mb, 1, uid);
    ListItem {
        meta: MessageMeta {
            thread: ThreadId::new(id.as_str()),
            id,
            account: a.id.clone(),
            mailbox: mb,
            uid,
            remote_id: None,
            message_id: None,
            in_reply_to: None,
            references: vec![],
            from: Some(Address::new(Some(from_name), from_email)),
            to: vec![Address::new(None, a.email.clone())],
            cc: vec![],
            subject: subject.into(),
            snippet: snippet.into(),
            date,
            flags: Flags { seen: !unread, flagged, ..Flags::default() },
            size: 2400,
            has_attachments,
        },
        account_color: a.color,
        account_email: a.email.clone(),
        thread_count,
    }
}

fn init_base(s: &mut AppState, unreads: [u32; 8]) {
    s.sample = true;
    s.phase = Phase::Inbox;
    s.sample_me();
    s.clock_now = Some(NOW);
    s.accounts = accounts_8();
    s.inbox.mailboxes = default_mailboxes(&s.accounts);
    s.inbox.account_unreads = s.accounts.iter().enumerate().map(|(i, a)| (a.id.clone(), unreads[i])).collect();
    s.unread = unreads.iter().sum();
    s.inbox.needs_reply_count = 7;
    s.inbox.snoozed_count = 3;
    s.inbox.drafts_count = 2;
    s.inbox.starred_count = 3;
    s.inbox.smart_counts = HashMap::from([(SmartView::Customers, 5), (SmartView::Receipts, 0), (SmartView::DeploysAlerts, 2)]);
    s.last_sync = Some(std::time::SystemTime::now());
}

fn mira_body(item: &ListItem, off: UtcOffset) -> Body {
    let mk = |n: u32, from: Address, snippet: &str, day: u8, h: u8| MessageMeta {
        id: MessageId::new(format!("{}-earlier-{n}", item.meta.id)),
        from: Some(from),
        snippet: snippet.into(),
        date: local_ts(day, h, 15, off),
        flags: Flags { seen: true, ..Flags::default() },
        ..item.meta.clone()
    };
    Body {
        id: Some(item.meta.id.clone()),
        html: None,
        text: Some(
            "Hi Alex,\n\nEvery time I click Export on the Q3 report it spins for about a minute and then nothing downloads. No email arrives either. I tried Chrome and Safari.\n\nWe have a filing at 2pm today, so anything you can do quickly would be a lifesaver.\n\nMira"
                .into(),
        ),
        blocked_images: 0,
        earlier: vec![
            mk(
                0,
                Address::new(Some("Mira Santos"), "mira@lakeside.example"),
                "Hi, is there a size limit on exports? The Q3 report has 412 documents.",
                1,
                14,
            ),
            mk(
                1,
                Address::new(Some("You"), "support@fernhill.example"),
                "No hard limit. Large matters are bundled in the background and emailed when ready.",
                1,
                15,
            ),
        ],
    }
}

fn jordan_body(item: &ListItem, off: UtcOffset) -> Body {
    let mk = |n: u32, from: Address, snippet: &str, day: u8| MessageMeta {
        id: MessageId::new(format!("{}-earlier-{n}", item.meta.id)),
        from: Some(from),
        snippet: snippet.into(),
        date: local_ts(day, 11, 20, off),
        flags: Flags { seen: true, ..Flags::default() },
        ..item.meta.clone()
    };
    Body {
        id: Some(item.meta.id.clone()),
        html: None,
        text: Some(
            "Thanks Alex, the two new hires start Monday morning at 8:30. Could you set them up with the same matter permissions as Casey?\n\nm.santos@brightwater.example · New hire (Litigation)\nk.nguyen@brightwater.example · New hire (Litigation)\n\nThey will also need MFA enrolled on their firm iPhones before orientation.\n\nBest, Jordan"
                .into(),
        ),
        blocked_images: 0,
        earlier: vec![
            mk(
                0,
                Address::new(Some("Jordan Lee"), "jordan@brightwater.example"),
                "We are onboarding two new litigation hires next week and need logins.",
                2,
            ),
            mk(
                1,
                Address::new(Some("You"), "alex@northwind.example"),
                "Happy to set them up. Send over their emails and role template when ready.",
                3,
            ),
        ],
    }
}

fn sam_invoice_body(item: &ListItem, off: UtcOffset, snoozed_version: bool) -> Body {
    let earlier_snippet = if snoozed_version {
        "Attached is the revised INV-2291-R1 for $4,200 without the duplicate line."
    } else {
        "Attached is Invoice INV-2291 for October infrastructure support and retainer."
    };
    let text = if snoozed_version {
        "Hi Alex,\n\nGot the revised INV-2291-R1 for $4,200, thank you for turning that around so quickly. I queued it for Monday morning's ACH batch with our controller.\n\nLet's check back Monday morning once the transfer reference posts.\n\nSam"
    } else {
        "Hi Alex,\n\nQuick one before I approve this for Friday's ACH run. The October managed infrastructure retainer shows twice on INV-2291 (lines 1 and 3), bringing the total to $6,400 instead of $4,200.\n\nCould you issue a revised PDF without the duplicate line? Happy to clear payment today once it's updated.\n\nThanks, Sam"
    };
    let earlier = vec![MessageMeta {
        id: MessageId::new(format!("{}-earlier-0", item.meta.id)),
        from: Some(Address::new(Some("You"), "billing@northwind.example")),
        snippet: earlier_snippet.into(),
        date: local_ts(3, 15, 40, off),
        flags: Flags { seen: true, ..Flags::default() },
        ..item.meta.clone()
    }];
    Body { id: Some(item.meta.id.clone()), html: None, text: Some(text.into()), blocked_images: 0, earlier }
}

fn standard_items(accounts: &[Account], off: UtcOffset) -> Vec<ListItem> {
    vec![
        mk_item(
            accounts,
            3,
            200,
            "Mira Santos",
            "mira@lakeside.example",
            "Can't export case to PDF",
            "Every time I click Export on the Q3 report it spins and then nothing downloads. We have a filing at 2pm.",
            local_ts(4, 9, 41, off),
            true,
            true,
            3,
            true,
        ),
        mk_item(
            accounts,
            1,
            199,
            "Stripe",
            "payouts@stripe.example",
            "Your payout of $4,218.40 is on the way",
            "Expected to arrive Monday, Dec 7 in your account ending 4421.",
            local_ts(4, 9, 12, off),
            true,
            false,
            1,
            false,
        ),
        mk_item(
            accounts,
            0,
            198,
            "Jordan Lee · Brightwater Partners",
            "jordan@brightwater.example",
            "Re: Portal access for new team members",
            "Thanks Alex, the two new hires start Monday. Could you set them up with the same permissions as Casey?",
            local_ts(4, 8, 47, off),
            true,
            true,
            5,
            false,
        ),
        mk_item(
            accounts,
            5,
            197,
            "Deploy bot",
            "alerts@harbor.example",
            "Deployment failed on harbor-web (main)",
            "Build step exited with code 1 · next build · Type error in app/page.tsx:42",
            local_ts(4, 8, 2, off),
            true,
            false,
            1,
            false,
        ),
        mk_item(
            accounts,
            4,
            196,
            "Resend",
            "hello@resend.example",
            "Domain lakeside.example verified",
            "SPF, DKIM and the return-path are all passing. You can start sending from hello@harbor.example.",
            local_ts(4, 7, 30, off),
            false,
            false,
            1,
            false,
        ),
        mk_item(
            accounts,
            0,
            195,
            "GitHub",
            "notifications@github.example",
            "[example/app] PR #8812 review requested",
            "@arivera requested your review on 'feat(mail): unified sender identities'",
            local_ts(3, 17, 10, off),
            false,
            false,
            1,
            false,
        ),
    ]
}

/// Frame `inbox-unified`: 8 mailboxes, 24 unread, sidebar counts, account dots.
pub fn inbox_unified(s: &mut AppState) {
    init_base(s, [9, 4, 0, 6, 3, 2, 0, 0]);
    let off = s.snooze_offset();
    s.items = standard_items(&s.accounts, off);
    s.sample_items = s.items.clone();
    s.inbox.row_tags.insert(
        s.items[0].meta.id.clone(),
        vec![
            RowTag { label: "Customer".into(), tone: RowTagTone::Account(3), dot: true },
            RowTag { label: "Urgent".into(), tone: RowTagTone::Default, dot: false },
        ],
    );
    s.selected = Some(0);
    s.body = mira_body(&s.items[0], off);
}

/// Frame `inbox-02-compact-needs-reply`: 18 compact single-line rows grouped by account, preview off.
pub fn inbox_needs_reply(s: &mut AppState) {
    init_base(s, [9, 4, 0, 6, 3, 2, 0, 0]);
    let off = s.snooze_offset();
    s.folder = Folder::NeedsReply;
    s.inbox.density = Density::Compact;
    s.inbox.show_preview = false;
    s.inbox.group_by = GroupBy::Account;
    s.inbox.needs_reply_count = 18;

    type CompactSpec = (usize, &'static str, &'static str, &'static str, u8, u8, u8, bool, u32);
    let specs: [CompactSpec; 18] = [
        // support@fernhill.example (5)
        (3, "Mira Santos", "mira@lakeside.example", "Can't export case to PDF", 4, 9, 41, true, 3),
        (3, "David Kowalski", "david@meadowbrook.example", "SSO SAML certificate rotation notice", 4, 9, 18, true, 1),
        (3, "Elena Rostova", "elena@cedar.example", "Bulk Bates numbering skips Exhibit C", 4, 8, 52, true, 2),
        (3, "Liam O'Connor", "liam@birch.example", "Need read-only seats for co-counsel", 4, 8, 14, false, 1),
        (3, "Hannah Cho", "hannah@willow.example", "Re: Word add-in macOS Sonoma sign-in", 3, 16, 40, false, 4),
        // alex@northwind.example (5)
        (0, "Jordan Lee · Brightwater Partners", "jordan@brightwater.example", "Re: Portal access for new team members", 4, 8, 47, true, 5),
        (0, "TaskBot", "issues@northwind.example", "XO-412 assigned to you · OAuth refresh", 4, 8, 25, true, 1),
        (0, "GitHub", "notifications@github.example", "[example/app] PR #8812 review", 3, 17, 15, false, 1),
        (0, "Rachel Diaz · Pinecrest", "rachel@pinecrest.example", "Re: Sunday livestream encoder upgrade", 3, 15, 20, true, 1),
        (0, "Tomas Herrera", "tomas@sequoia.example", "Q4 security review sign-off by Friday", 2, 14, 10, false, 1),
        // billing@northwind.example (4)
        (1, "Sam Okafor", "sam@oakline.example", "Invoice INV-2291 question", 3, 16, 22, true, 2),
        (1, "Brightwater Partners AP", "ap@brightwater.example", "Updated W-9 and ACH routing form", 2, 13, 30, true, 1),
        (1, "ServerHost Billing", "billing@serverhost.example", "Server cx32 invoice · mandate check", 2, 11, 5, false, 1),
        (1, "Clara Lindqvist", "clara@alder.example", "Split December retainer across two POs", 1, 16, 0, false, 1),
        // hello@harbor.example (4)
        (4, "Benji Park", "benji@spruce.example", "Fastmail JMAP beta testing feedback", 4, 8, 11, true, 2),
        (4, "Nadia Okafor", "nadia@elm.example", "Self-hosted SMTP relay docs question", 3, 14, 45, true, 1),
        (4, "Owen Grant", "owen@ash.example", "Contributing Vim keymap presets PR", 2, 12, 0, false, 1),
        (4, "Mina Takahashi", "mina@maple.example", "Homebrew cask formula review", 1, 15, 10, false, 1),
    ];

    s.items = specs
        .into_iter()
        .enumerate()
        .map(|(n, (acct, name, email, subj, day, h, m, unread, thread))| {
            mk_item(&s.accounts, acct, 300 - n as u32, name, email, subj, subj, local_ts(day, h, m, off), unread, false, thread, false)
        })
        .collect();
    s.sample_items = s.items.clone();
    s.inbox.row_tags.insert(
        s.items[5].meta.id.clone(),
        vec![
            RowTag { label: "Clients".into(), tone: RowTagTone::Account(0), dot: true },
            RowTag { label: "Awaiting 42m".into(), tone: RowTagTone::Warning, dot: false },
        ],
    );
    s.selected = Some(5);
    s.body = jordan_body(&s.items[5], off);
}

/// Frame `inbox-03-account-filter`: multi-select 2 of 8 mailboxes (`billing@` + `support@`).
pub fn inbox_account_filter(s: &mut AppState) {
    init_base(s, [9, 4, 0, 6, 3, 2, 0, 0]);
    let off = s.snooze_offset();
    let mut items = vec![
        mk_item(
            &s.accounts,
            3,
            400,
            "Mira Santos",
            "mira@lakeside.example",
            "Can't export case to PDF",
            "Export spins on Q3 report, filing at 2pm.",
            local_ts(4, 9, 41, off),
            true,
            false,
            3,
            true,
        ),
        mk_item(
            &s.accounts,
            1,
            399,
            "Stripe",
            "payouts@stripe.example",
            "Your payout of $4,218.40 is on the way",
            "Expected Monday Dec 7 in account ending 4421.",
            local_ts(4, 9, 12, off),
            true,
            false,
            1,
            false,
        ),
        mk_item(
            &s.accounts,
            3,
            398,
            "David Kowalski",
            "david@meadowbrook.example",
            "SSO SAML certificate rotation notice",
            "Rotating IdP signing cert on Dec 12 at 02:00 UTC.",
            local_ts(4, 8, 18, off),
            true,
            false,
            1,
            false,
        ),
        mk_item(
            &s.accounts,
            1,
            397,
            "Sam Okafor",
            "sam@oakline.example",
            "Invoice INV-2291 question",
            "The October retainer shows twice on this invoice.",
            local_ts(3, 16, 22, off),
            false,
            false,
            2,
            true,
        ),
        mk_item(
            &s.accounts,
            3,
            396,
            "Elena Rostova",
            "elena@cedar.example",
            "Bulk Bates numbering skips Exhibit C",
            "Happens when Exhibit C starts with a scanned page.",
            local_ts(3, 14, 5, off),
            false,
            false,
            1,
            false,
        ),
    ];
    // Include extra messages from other accounts so Reset / Esc restores the full stream.
    let mut all = items.clone();
    all.push(mk_item(
        &s.accounts,
        0,
        395,
        "Jordan Lee · Brightwater Partners",
        "jordan@brightwater.example",
        "Re: Portal access for new team members",
        "Two new team members start Monday, same role.",
        local_ts(4, 8, 47, off),
        true,
        false,
        5,
        false,
    ));
    all.push(mk_item(
        &s.accounts,
        5,
        394,
        "Deploy bot",
        "alerts@harbor.example",
        "Deployment failed on harbor-web (main)",
        "Build exited with code 1 in app/page.tsx:42.",
        local_ts(4, 8, 2, off),
        true,
        false,
        1,
        false,
    ));
    s.sample_items = all.clone();
    s.items = all;
    s.inbox.account_filter = vec![s.accounts[1].id.clone(), s.accounts[3].id.clone()];
    s.inbox.row_tags.insert(
        items[3].meta.id.clone(),
        vec![
            RowTag { label: "Billing".into(), tone: RowTagTone::Account(1), dot: true },
            RowTag { label: "Invoices".into(), tone: RowTagTone::Default, dot: false },
        ],
    );
    s.selected = Some(3);
    s.body = sam_invoice_body(&items[3], off, false);
    let _ = items.pop();
}

/// Frame `inbox-04-bulk-select`: 4 checked rows (Shift-click range 1-4) + floating dock + summary pane.
pub fn inbox_bulk_select(s: &mut AppState) {
    init_base(s, [9, 4, 0, 6, 3, 2, 0, 0]);
    let off = s.snooze_offset();
    s.items = vec![
        mk_item(
            &s.accounts,
            3,
            500,
            "Mira Santos",
            "mira@lakeside.example",
            "Can't export case to PDF",
            "Export spins on Q3 report, filing at 2pm.",
            local_ts(4, 9, 41, off),
            true,
            false,
            3,
            true,
        ),
        mk_item(
            &s.accounts,
            1,
            499,
            "Stripe",
            "payouts@stripe.example",
            "Your payout of $4,218.40 is on the way",
            "Expected Monday Dec 7 in account ending 4421.",
            local_ts(4, 9, 12, off),
            true,
            false,
            1,
            false,
        ),
        mk_item(
            &s.accounts,
            0,
            498,
            "Jordan Lee · Brightwater Partners",
            "jordan@brightwater.example",
            "Re: Portal access for new team members",
            "Two new team members start Monday, same role.",
            local_ts(4, 8, 47, off),
            true,
            false,
            5,
            false,
        ),
        mk_item(
            &s.accounts,
            1,
            497,
            "Sam Okafor",
            "sam@oakline.example",
            "Invoice INV-2291 question",
            "The October retainer shows twice on this invoice.",
            local_ts(4, 8, 29, off),
            true,
            false,
            2,
            false,
        ),
        mk_item(
            &s.accounts,
            5,
            496,
            "Deploy bot",
            "alerts@harbor.example",
            "Deployment failed on harbor-web (main)",
            "Build exited with code 1 in app/page.tsx:42.",
            local_ts(3, 17, 12, off),
            false,
            false,
            1,
            false,
        ),
    ];
    s.sample_items = s.items.clone();
    s.inbox.bulk_mode = true;
    s.inbox.bulk_selected = s.items[..4].iter().map(|it| it.meta.id.clone()).collect();
    s.inbox.bulk_anchor = Some(0);
    s.inbox.bulk_range = Some((0, 3));
    s.inbox.bulk_range_note = Some("Shift-click extended the range from Mira Santos to Sam Okafor.".into());
    s.selected = Some(3);
    s.body = sample::body(&s.items[3]);
}

/// Scene `inbox-select-all` (Package T): ⌘A select-all over 37 visible threads across 8 accounts
/// with "Select all 142 in this folder" prompt, row checkboxes, floating bulk bar, and summary pane.
pub fn inbox_select_all(s: &mut AppState) {
    init_base(s, [9, 4, 0, 6, 3, 2, 0, 0]);
    let off = s.snooze_offset();
    let mut items = vec![
        mk_item(
            &s.accounts,
            3,
            700,
            "Mira Santos",
            "mira@lakeside.example",
            "Can't export case to PDF",
            "Export spins on Q3 report, filing at 2pm.",
            local_ts(4, 9, 41, off),
            true,
            false,
            3,
            true,
        ),
        mk_item(
            &s.accounts,
            1,
            699,
            "Stripe",
            "payouts@stripe.example",
            "Your payout of $4,218.40 is on the way",
            "Expected Monday Dec 7 in account ending 4421.",
            local_ts(4, 9, 12, off),
            true,
            false,
            1,
            false,
        ),
        mk_item(
            &s.accounts,
            0,
            698,
            "Jordan Lee · Brightwater Partners",
            "jordan@brightwater.example",
            "Re: Portal access for new team members",
            "Two new team members start Monday, same role.",
            local_ts(4, 8, 47, off),
            true,
            false,
            5,
            false,
        ),
        mk_item(
            &s.accounts,
            1,
            697,
            "Sam Okafor",
            "sam@oakline.example",
            "Invoice INV-2291 question",
            "The October retainer shows twice on this invoice.",
            local_ts(4, 8, 29, off),
            true,
            false,
            2,
            false,
        ),
        mk_item(
            &s.accounts,
            5,
            696,
            "Deploy bot",
            "alerts@harbor.example",
            "Deployment failed on harbor-web (main)",
            "Build exited with code 1 in app/page.tsx:42.",
            local_ts(3, 17, 12, off),
            false,
            false,
            1,
            false,
        ),
    ];
    let extra_cast: [(usize, &str, &str, &str, &str); 8] = [
        (0, "Theo Marsh", "theo@oakline.example", "Q4 roadmap sign-off", "Ready to lock milestones once billing review closes."),
        (1, "Nina Okoro", "nina@lakeside.example", "Updated W-9 for Northwind", "Attached the revised tax form for next quarter."),
        (
            2,
            "Alex Rivera",
            "alex@northwind.example",
            "Travel itinerary for Boston",
            "Flight confirmation and hotel check-in details inside.",
        ),
        (
            3,
            "Mira Santos",
            "mira@lakeside.example",
            "Re: Filing export workaround",
            "Splitting the exhibit bundle worked for the afternoon deadline.",
        ),
        (
            4,
            "Jordan Lee",
            "jordan@brightwater.example",
            "Customer onboarding checklist",
            "Shared access links for the three pilot workspaces.",
        ),
        (5, "Resend", "hello@resend.example", "Domain harbor.example verified", "SPF, DKIM and return-path checks all passed."),
        (6, "Sam Okafor", "sam@oakline.example", "Notes from Thursday sync", "Captured the follow-ups and owner assignments."),
        (
            7,
            "Cloudflare",
            "noreply@cloudflare.example",
            "TLS certificate renewed",
            "Edge certificate for lakeside.example renewed cleanly.",
        ),
    ];
    for k in 0..32_usize {
        let (acct, from, email, subj, snip) = extra_cast[k % extra_cast.len()];
        let uid = 695 - k as u32;
        let ts = local_ts(3, 16, 40, off) - (k as i64) * 3600;
        items.push(mk_item(
            &s.accounts,
            acct,
            uid,
            from,
            email,
            &format!("{subj} #{}", k + 1),
            snip,
            ts,
            k < 12,
            k % 7 == 0,
            if k % 4 == 0 { 2 } else { 1 },
            k % 5 == 0,
        ));
    }
    s.items = items;
    s.sample_items = s.items.clone();
    s.inbox.folder_total = Some(142);
    s.selected = Some(0);
    s.body = sample::body(&s.items[0]);
    s.select_all_visible();
}

/// Frame `inbox-05-snoozed-scheduled`: 6 snoozed threads across 3 return groups + row-anchored snooze popover.
pub fn inbox_snoozed(s: &mut AppState) {
    init_base(s, [9, 4, 0, 6, 3, 2, 0, 0]);
    let off = s.snooze_offset();
    s.folder = Folder::Snoozed;
    s.inbox.snoozed_count = 6;

    let sat_9 = local_ts(5, 9, 0, off);
    let mon_9 = local_ts(7, 9, 0, off);
    let thu_14 = local_ts(10, 14, 0, off);

    s.items = vec![
        mk_item(
            &s.accounts,
            5,
            600,
            "Cloudflare",
            "noreply@cloudflare.example",
            "Your SSL certificate renews in 7 days",
            "Edge certificate for lakeside.example renews automatically.",
            local_ts(3, 18, 0, off),
            false,
            false,
            1,
            false,
        ),
        mk_item(
            &s.accounts,
            1,
            599,
            "Sam Okafor",
            "sam@oakline.example",
            "Invoice INV-2291 question",
            "Queued INV-2291-R1 for Monday morning's ACH batch.",
            local_ts(3, 16, 22, off),
            false,
            false,
            2,
            true,
        ),
        mk_item(
            &s.accounts,
            0,
            598,
            "Jordan Lee · Brightwater Partners",
            "jordan@brightwater.example",
            "Re: Portal access for new team members",
            "Check both new hires completed iPhone MFA setup.",
            local_ts(4, 8, 47, off),
            false,
            false,
            5,
            false,
        ),
        mk_item(
            &s.accounts,
            0,
            597,
            "TaskBot",
            "issues@northwind.example",
            "XO-412 assigned to you",
            "Follow up on XO-412 OAuth token refresh specs.",
            local_ts(2, 14, 0, off),
            false,
            false,
            1,
            false,
        ),
        mk_item(
            &s.accounts,
            1,
            596,
            "ServerHost",
            "billing@serverhost.example",
            "Server cx32 invoice",
            "Monthly invoice ready for cx32 Frankfurt node.",
            local_ts(1, 11, 30, off),
            false,
            false,
            1,
            false,
        ),
        mk_item(
            &s.accounts,
            7,
            595,
            "CloudStore",
            "receipts@cloudstore.example",
            "Your receipt from CloudStore",
            "Developer Program annual renewal receipt attached.",
            local_ts(1, 9, 0, off),
            false,
            false,
            1,
            false,
        ),
    ];
    s.sample_items = s.items.clone();
    for (idx, until) in [(0, sat_9), (1, mon_9), (2, mon_9), (3, mon_9), (4, thu_14), (5, thu_14)] {
        s.inbox.snoozed_until.insert(s.items[idx].meta.id.clone(), until);
    }
    s.inbox.scheduled_drafts = vec![
        Draft {
            markdown: false,
            attachments: Vec::new(),
            id: "sched-1".into(),
            account: s.accounts[0].id.clone(),
            kind: DraftKind::New,
            from: Address::new(Some("Alex Rivera"), "alex@northwind.example"),
            to: "jordan@brightwater.example".into(),
            cc: String::new(),
            bcc: String::new(),
            subject: "Monday orientation credentials".into(),
            body: "Hi Jordan, credentials and MFA invite links are live for 8:30 AM orientation.".into(),
            in_reply_to: None,
            references: vec![],
            source: None,
            state: DraftState::Scheduled,
            send_at: Some(mon_9),
            error: None,
            updated_at: NOW - 600,
        },
        Draft {
            markdown: false,
            attachments: Vec::new(),
            id: "sched-2".into(),
            account: s.accounts[1].id.clone(),
            kind: DraftKind::New,
            from: Address::new(Some("Northwind Billing"), "billing@northwind.example"),
            to: "sam@oakline.example".into(),
            cc: String::new(),
            bcc: String::new(),
            subject: "ACH transfer confirmation check".into(),
            body: "Hi Sam, checking that INV-2291-R1 cleared cleanly in Monday's batch.".into(),
            in_reply_to: None,
            references: vec![],
            source: None,
            state: DraftState::Scheduled,
            send_at: Some(thu_14),
            error: None,
            updated_at: NOW - 300,
        },
    ];
    let sam_id = s.items[1].meta.id.clone();
    s.inbox.row_tags.insert(sam_id.clone(), vec![RowTag { label: "Billing".into(), tone: RowTagTone::Account(1), dot: true }]);
    s.selected = Some(1);
    s.body = sam_invoice_body(&s.items[1], off, true);
    s.sheet = Some(Sheet::Snooze);
    s.inbox.snooze_anchor = Some(sam_id.to_string());
}

/// Frame `inbox-06-merged-conversations`: Conversations mode with cross-mailbox merged timelines.
pub fn inbox_merged(s: &mut AppState) {
    init_base(s, [9, 4, 0, 6, 3, 2, 0, 0]);
    let off = s.snooze_offset();
    s.inbox.merged_mode = true;
    s.items = vec![
        mk_item(
            &s.accounts,
            3,
            700,
            "Mira Santos",
            "mira@lakeside.example",
            "Can't export case to PDF",
            "Looping your direct Northwind address too, filing at 2pm.",
            local_ts(4, 9, 44, off),
            true,
            false,
            4,
            true,
        ),
        mk_item(
            &s.accounts,
            1,
            699,
            "Stripe",
            "payouts@stripe.example",
            "Your payout of $4,218.40 is on the way",
            "Expected Monday Dec 7 in account ending 4421.",
            local_ts(4, 9, 12, off),
            true,
            false,
            1,
            false,
        ),
        mk_item(
            &s.accounts,
            0,
            698,
            "Jordan Lee · Brightwater Partners",
            "jordan@brightwater.example",
            "Re: Portal access + December retainer",
            "CC'd billing@northwind.example on the updated PO split.",
            local_ts(4, 8, 47, off),
            true,
            false,
            5,
            false,
        ),
        mk_item(
            &s.accounts,
            5,
            697,
            "Deploy bot",
            "alerts@harbor.example",
            "Deployment failed on harbor-web (main)",
            "Build exited with code 1 in app/page.tsx:42.",
            local_ts(4, 8, 2, off),
            true,
            false,
            1,
            false,
        ),
        mk_item(
            &s.accounts,
            4,
            696,
            "Resend",
            "hello@resend.example",
            "Domain lakeside.example verified",
            "SPF, DKIM and return-path are all passing.",
            local_ts(4, 7, 30, off),
            false,
            false,
            1,
            false,
        ),
        mk_item(
            &s.accounts,
            0,
            695,
            "GitHub",
            "notifications@github.example",
            "[example/app] PR #8812 review requested",
            "Review requested on unified sender identities.",
            local_ts(3, 17, 10, off),
            false,
            false,
            1,
            false,
        ),
    ];
    s.sample_items = s.items.clone();

    let mira_id = s.items[0].meta.id.clone();
    let jordan_id = s.items[2].meta.id.clone();

    s.inbox.merged_info.insert(
        mira_id.clone(),
        MergedConversation {
            item: s.items[0].clone(),
            accounts: vec![
                MergedAccount { account: s.accounts[3].id.clone(), email: s.accounts[3].email.clone(), color: 3, count: 3 },
                MergedAccount { account: s.accounts[0].id.clone(), email: s.accounts[0].email.clone(), color: 0, count: 1 },
            ],
            message_ids: vec![mira_id.clone()],
            thread_ids: vec![s.items[0].meta.thread.clone()],
        },
    );
    s.inbox.merged_info.insert(
        jordan_id.clone(),
        MergedConversation {
            item: s.items[2].clone(),
            accounts: vec![
                MergedAccount { account: s.accounts[0].id.clone(), email: s.accounts[0].email.clone(), color: 0, count: 3 },
                MergedAccount { account: s.accounts[1].id.clone(), email: s.accounts[1].email.clone(), color: 1, count: 2 },
            ],
            message_ids: vec![jordan_id],
            thread_ids: vec![s.items[2].meta.thread.clone()],
        },
    );

    let base_meta = s.items[0].meta.clone();
    s.inbox.merged_timeline = vec![
        ThreadMessage {
            meta: MessageMeta {
                id: MessageId::new("merged-1"),
                from: Some(Address::new(Some("Mira Santos"), "mira@lakeside.example")),
                snippet: "Is there a size limit on exports? Lakeside has 412 files.".into(),
                date: local_ts(1, 14, 10, off),
                ..base_meta.clone()
            },
            account_email: s.accounts[3].email.clone(),
            account_color: 3,
            merged_by_ref: false,
        },
        ThreadMessage {
            meta: MessageMeta {
                id: MessageId::new("merged-2"),
                from: Some(Address::new(Some("You"), "support@fernhill.example")),
                snippet: "No hard limit. Large matters bundle in background and email link.".into(),
                date: local_ts(1, 15, 25, off),
                ..base_meta.clone()
            },
            account_email: s.accounts[3].email.clone(),
            account_color: 3,
            merged_by_ref: false,
        },
        ThreadMessage {
            meta: MessageMeta {
                id: MessageId::new("merged-3"),
                from: Some(Address::new(Some("Mira Santos"), "mira@lakeside.example")),
                snippet: "Every time I click Export on the Q3 report it spins for about a minute and then nothing downloads. We have a filing at 2pm today, so anything quick would be a lifesaver.".into(),
                date: local_ts(4, 9, 41, off),
                ..base_meta.clone()
            },
            account_email: s.accounts[3].email.clone(),
            account_color: 3,
            merged_by_ref: false,
        },
        ThreadMessage {
            meta: MessageMeta {
                id: MessageId::new("merged-4"),
                account: s.accounts[0].id.clone(),
                from: Some(Address::new(Some("Mira Santos"), "mira@lakeside.example")),
                snippet: "Looping your direct Northwind address too in case support is backed up. Attached the Safari error screenshot from our last attempt.".into(),
                date: local_ts(4, 9, 44, off),
                has_attachments: true,
                ..base_meta
            },
            account_email: s.accounts[0].email.clone(),
            account_color: 0,
            merged_by_ref: true,
        },
    ];
    s.inbox.merged_reply_account = Some(s.accounts[3].id.clone());
    s.inbox.row_tags.insert(
        mira_id,
        vec![
            RowTag { label: "Customer".into(), tone: RowTagTone::Account(3), dot: true },
            RowTag { label: "Urgent".into(), tone: RowTagTone::Warning, dot: false },
        ],
    );
    s.selected = Some(0);
    s.body = mira_body(&s.items[0], off);
}

/// Frame `inbox-07-sidebar-tree`: expandable per-account folder trees, drag reorder indicator, folder breadcrumb.
pub fn inbox_sidebar_tree(s: &mut AppState) {
    init_base(s, [9, 4, 0, 6, 3, 2, 0, 0]);
    let off = s.snooze_offset();
    let acct0 = s.accounts[0].id.clone();
    let acct3 = s.accounts[3].id.clone();
    let inbox0_mb = MailboxId::for_remote(&acct0, "INBOX");
    let clients_mb = MailboxId::for_remote(&acct0, "Clients");
    let bw_mb = MailboxId::for_remote(&acct0, "Clients/Brightwater Partners");
    let billing_mb = MailboxId::for_remote(&acct0, "Billing");
    let deploys_mb = MailboxId::for_remote(&acct0, "Deploys");
    let inbox3_mb = MailboxId::for_remote(&acct3, "INBOX");
    let escalations_mb = MailboxId::for_remote(&acct3, "Escalations");
    let archive3_mb = MailboxId::for_remote(&acct3, "Archive · FY25");

    s.inbox.folder_orders.insert(acct0.clone(), vec![inbox0_mb, clients_mb.clone(), bw_mb, billing_mb, deploys_mb]);
    s.inbox.folder_orders.insert(acct3.clone(), vec![inbox3_mb, escalations_mb.clone(), archive3_mb]);
    s.inbox.expanded_accounts = HashSet::from([acct0.clone(), acct3.clone()]);
    s.inbox.hover_tree_folder = None;
    s.inbox.dragging_folder = Some((acct3.clone(), escalations_mb));
    s.inbox.drop_before_folder = Some((acct3, 0));
    s.inbox.smart_views_collapsed = true;
    s.folder = Folder::Mailbox {
        account: acct0.clone(),
        mailbox: clients_mb.clone(),
        name: "Clients".into(),
        breadcrumb: "alex@northwind.example / Google Workspace folder".into(),
    };

    let mut items = vec![
        mk_item(
            &s.accounts,
            0,
            800,
            "Jordan Lee · Brightwater Partners",
            "jordan@brightwater.example",
            "Re: Portal access for new team members",
            "Two new team members start Monday, same role.",
            local_ts(4, 8, 47, off),
            true,
            false,
            3,
            false,
        ),
        mk_item(
            &s.accounts,
            0,
            799,
            "Rachel Diaz · Pinecrest",
            "rachel@pinecrest.example",
            "Re: Sunday livestream encoder upgrade",
            "Can we test the NDI backup encoder Thursday?",
            local_ts(4, 7, 54, off),
            true,
            false,
            1,
            false,
        ),
        mk_item(
            &s.accounts,
            0,
            798,
            "David Kowalski · Meadowbrook",
            "david@meadowbrook.example",
            "SSO certificate rotation window",
            "SAML renewal scheduled for Saturday 02:00.",
            local_ts(3, 16, 15, off),
            true,
            false,
            1,
            false,
        ),
        mk_item(
            &s.accounts,
            0,
            797,
            "Tomas Herrera",
            "tomas@sequoia.example",
            "Q4 security review sign-off",
            "Signed off on the Q4 cloud hardening checklist.",
            local_ts(2, 13, 40, off),
            false,
            false,
            2,
            false,
        ),
        mk_item(
            &s.accounts,
            0,
            796,
            "Clara Lindqvist",
            "clara@alder.example",
            "December retainer billing split",
            "Please split December retainer across two POs.",
            local_ts(1, 11, 20, off),
            false,
            false,
            1,
            false,
        ),
    ];
    for it in &mut items {
        it.meta.mailbox = clients_mb.clone();
    }
    s.inbox.row_tags.insert(
        items[0].meta.id.clone(),
        vec![
            RowTag { label: "Clients".into(), tone: RowTagTone::Account(0), dot: true },
            RowTag { label: "Brightwater Partners".into(), tone: RowTagTone::Default, dot: false },
        ],
    );
    for it in &items[1..4] {
        s.inbox.row_tags.insert(it.meta.id.clone(), vec![RowTag { label: "Clients".into(), tone: RowTagTone::Account(0), dot: true }]);
    }
    s.inbox.row_tags.insert(
        items[4].meta.id.clone(),
        vec![
            RowTag { label: "Clients".into(), tone: RowTagTone::Account(0), dot: true },
            RowTag { label: "Billing".into(), tone: RowTagTone::Account(1), dot: true },
        ],
    );

    s.items = items;
    s.sample_items = s.items.clone();
    s.selected = Some(0);
    s.body = jordan_body(&s.items[0], off);
}

/// Frame `inbox-08-collapsed-rail`: 56 pt collapsed icon rail + Account 4 hover tooltip + centered reader.
pub fn inbox_collapsed_rail(s: &mut AppState) {
    inbox_unified(s);
    s.inbox.sidebar_collapsed = true;
    s.inbox.rail_hover = Some(RailHover {
        key: format!("f-acct-{}", s.accounts[3].id),
        label: "Fernhill support".into(),
        provider: Some(s.provider_name(&s.accounts[3]).to_owned()),
        unread: Some(6),
        dot_hue: Some(3),
        shortcut: Some("⌘4".into()),
        y_hint: 383,
    });
}

/// Frame `inbox-09-morning-briefing`: Morning briefing card (NON-AI counts & bars; AI slot reserved for Package I).
pub fn inbox_morning_briefing(s: &mut AppState) {
    init_base(s, [8, 4, 1, 6, 3, 2, 0, 0]);
    let off = s.snooze_offset();
    s.inbox.show_briefing = true;
    s.inbox.briefing_dismissed = false;
    s.inbox.briefing_ai_slot = None;

    s.items = vec![
        mk_item(
            &s.accounts,
            5,
            900,
            "Deploy bot",
            "noreply@deploys.northwind.example",
            "Deployment failed on harbor-web (main)",
            "Build exited with code 1 in app/page.tsx:42.",
            local_ts(4, 9, 48, off),
            true,
            false,
            1,
            false,
        ),
        mk_item(
            &s.accounts,
            3,
            899,
            "Mira Santos",
            "mira@lakeside.example",
            "Can't export case to PDF",
            "Export spins on Q3 report, filing at 2pm.",
            local_ts(4, 9, 41, off),
            true,
            false,
            3,
            true,
        ),
        mk_item(
            &s.accounts,
            1,
            898,
            "Stripe",
            "payouts@stripe.example",
            "Your payout of $4,218.40 is on the way",
            "Expected Monday Dec 7 in account ending 4421.",
            local_ts(4, 9, 12, off),
            true,
            false,
            1,
            false,
        ),
        mk_item(
            &s.accounts,
            0,
            897,
            "Jordan Lee · Brightwater Partners",
            "jordan@brightwater.example",
            "Re: Portal access for new team members",
            "Two new team members start Monday, same role.",
            local_ts(4, 8, 47, off),
            true,
            false,
            5,
            false,
        ),
    ];
    s.sample_items = s.items.clone();
    s.inbox.row_tags.insert(s.items[0].meta.id.clone(), vec![RowTag { label: "Alert".into(), tone: RowTagTone::Warning, dot: false }]);
    s.selected = Some(0);
    s.body = Body {
        id: Some(s.items[0].meta.id.clone()),
        html: None,
        text: Some(
            "Branch: main · a94f1c2\nStage: next build (exit 1)\nDuration: 41.8s · harbor-node-1\n\n$ pnpm build\nFailed to compile.\n./app/page.tsx:42:10\nType error: Property 'providerId' is missing in type 'AccountPillProps'\nELIFECYCLE Command failed with exit code 1."
                .into(),
        ),
        blocked_images: 0,
        earlier: vec![],
    };
    // The reader shows it the way Doop's inbox-09 frame does: tags, Resend route, the structured alert.
    s.reader.reset_for_message();
    s.reader.auth = Some(pm_core::AuthResults::from_verdicts(Some("pass"), Some("pass"), Some("pass")));
    s.reader.tags = vec![
        crate::reader_state::ReaderTag { label: "Deploys & alerts".into(), dot: true },
        crate::reader_state::ReaderTag { label: "Build failed".into(), dot: true },
    ];
    s.reader.route_provider_override = Some("Resend Inboxes".into());
    s.reader.deploy_alert = Some(crate::reader_state::DeployAlert {
        meta: vec![
            ("Branch".into(), "main · a94f1c2".into(), false),
            ("Stage".into(), "next build (exit 1)".into(), true),
            ("Duration".into(), "41.8s · harbor-node-1".into(), false),
        ],
        log: deploy_log(),
        logs_url: "https://deploys.northwind.example/harbor-web/builds/a94f1c2".into(),
        count_note: "2 of 2 deploy alerts today".into(),
    });
}

/// The `inbox-09` build-log excerpt: compile error with a line/column pointer.
fn deploy_log() -> Vec<(crate::reader_state::LogTone, String)> {
    use crate::reader_state::LogTone::*;
    vec![
        (Muted, "$ pnpm build".into()),
        (Muted, "  ▲ Next.js 16.1.0 · Compiling app routes".into()),
        (Danger, "Failed to compile.".into()),
        (Ink, "./app/page.tsx:42:10".into()),
        (Emphasis, "Type error: Property 'providerId' is missing in type 'AccountPillProps'".into()),
        (Muted, "  41 | function AccountRow({ acct }: { acct: Account }) {".into()),
        (Pointer, "> 42 |   return <AccountPill hue={acct.hue} address={acct.email} />".into()),
        (Danger, "     |          ^".into()),
        (Muted, "  43 | }".into()),
        (Icon, "ELIFECYCLE  Command failed with exit code 1.".into()),
    ]
}

/// Starred smart view scene.
pub fn inbox_starred(s: &mut AppState) {
    init_base(s, [9, 4, 0, 6, 3, 2, 0, 0]);
    let off = s.snooze_offset();
    s.folder = Folder::Starred;
    s.items = vec![
        mk_item(
            &s.accounts,
            3,
            910,
            "Mira Santos",
            "mira@lakeside.example",
            "Can't export case to PDF",
            "Every time I click Export on the Q3 report it spins and then nothing downloads.",
            local_ts(4, 9, 41, off),
            true,
            true,
            3,
            true,
        ),
        mk_item(
            &s.accounts,
            0,
            909,
            "Jordan Lee · Brightwater Partners",
            "jordan@brightwater.example",
            "Re: Portal access for new team members",
            "Thanks Alex, the two new hires start Monday morning at 8:30.",
            local_ts(4, 8, 47, off),
            true,
            true,
            5,
            false,
        ),
        mk_item(
            &s.accounts,
            1,
            908,
            "Sam Okafor",
            "sam@oakline.example",
            "Invoice INV-2291 question",
            "The October retainer shows twice on this invoice.",
            local_ts(3, 16, 22, off),
            false,
            true,
            2,
            true,
        ),
    ];
    s.sample_items = s.items.clone();
    s.inbox.starred_count = 3;
    s.selected = Some(0);
    s.body = mira_body(&s.items[0], off);
}

/// Follow-ups smart view scene (Plus, lead decision 6).
pub fn inbox_follow_ups(s: &mut AppState) {
    init_base(s, [9, 4, 0, 6, 3, 2, 0, 0]);
    if let Some(me) = s.me.as_mut() {
        me.plan = "plus".into();
    }
    let off = s.snooze_offset();
    s.folder = Folder::SmartView(SmartView::FollowUps);
    s.inbox.follow_ups = vec![
        FollowUp {
            id: "fu-1".into(),
            account: s.accounts[0].id.clone(),
            thread: ThreadId::new("th-jordan"),
            message_id: None,
            header_id: Some("msg-jordan@northwind.example".into()),
            subject: "Portal access for new team members".into(),
            snippet: "Sent login credentials and MFA links for both Monday litigation hires.".into(),
            recipient: "Jordan Lee".into(),
            sent_at: local_ts(1, 9, 30, off),
            remind_at: local_ts(4, 9, 0, off),
            triggered: true,
        },
        FollowUp {
            id: "fu-2".into(),
            account: s.accounts[1].id.clone(),
            thread: ThreadId::new("th-sam"),
            message_id: None,
            header_id: Some("msg-sam@northwind.example".into()),
            subject: "Revised Invoice INV-2291-R1".into(),
            snippet: "Attached revised INV-2291-R1 for $4,200 without the duplicate retainer line.".into(),
            recipient: "Sam Okafor".into(),
            sent_at: local_ts(3, 15, 40, off),
            remind_at: local_ts(7, 9, 0, off),
            triggered: false,
        },
        FollowUp {
            id: "fu-3".into(),
            account: s.accounts[3].id.clone(),
            thread: ThreadId::new("th-theo"),
            message_id: None,
            header_id: Some("msg-theo@fernhill.example".into()),
            subject: "Q4 hosting renewal quote".into(),
            snippet: "Confirmed annual billing rate and sent the updated renewal schedule.".into(),
            recipient: "Theo Marsh".into(),
            sent_at: local_ts(3, 11, 0, off),
            remind_at: local_ts(10, 9, 0, off),
            triggered: false,
        },
    ];
    s.inbox.selected_follow_up = Some("fu-1".into());
}

/// Compose window with the Plus "Remind if no reply in N days" picker open (lead decision 6).
pub fn compose_follow_up(s: &mut AppState) {
    inbox_unified(s);
    if let Some(me) = s.me.as_mut() {
        me.plan = "plus".into();
    }
    s.open_answer(DraftKind::Reply);
    if let Some(c) = s.compose.as_mut() {
        c.follow_up_days = Some(3);
        c.follow_up_open = true;
        c.body = rune::TextEdit::new(format!(
            "Hi Mira,\n\nI restarted the Q3 export worker and bumped your bundle to the front of the queue. Let me know if it doesn't land in the next ten minutes.{}",
            c.body.text
        ))
        .with_return_inserts_newline(true);
    }
}

/// Frame `reading-02-reply-identity`: Sam's invoice landed in billing@, the reply is open with the
/// From picker showing all 8 sending identities (one per mailbox) and "Received here" on billing@.
pub fn reading_02(s: &mut AppState) {
    inbox_unified(s);
    let off = s.snooze_offset();
    let sam = mk_item(
        &s.accounts,
        1,
        500,
        "Sam Okafor",
        "sam@oakline.example",
        "Invoice INV-2291 question",
        "Quick one before AP cuts the check this afternoon.",
        local_ts(4, 9, 28, off),
        true,
        false,
        2,
        false,
    );
    s.items.insert(1, sam);
    s.sample_items = s.items.clone();
    s.inbox.row_tags.insert(
        s.items[1].meta.id.clone(),
        vec![
            RowTag { label: "Needs reply".into(), tone: RowTagTone::Accent, dot: true },
            RowTag { label: "Billing".into(), tone: RowTagTone::Default, dot: false },
        ],
    );
    s.selected = Some(1);
    let mut body = sam_invoice_body(&s.items[1], off, false);
    body.text = Some(
        "Hi team,\n\nQuick one before AP cuts the check this afternoon. The October retainer ($3,200) shows twice on INV-2291, bringing the total to $9,600 instead of $6,400.\n\nCan you send an updated PDF when you have a minute?\n\nSam"
            .into(),
    );
    s.body = body;
    s.reader.reset_for_message();
    s.reader.auth = Some(pm_core::AuthResults::from_verdicts(Some("pass"), Some("pass"), Some("pass")));
    s.reader.tags = vec![
        crate::reader_state::ReaderTag { label: "Needs reply".into(), dot: true },
        crate::reader_state::ReaderTag { label: "Billing".into(), dot: false },
    ];
    s.reader.attachments = vec![pm_core::Attachment {
        id: "att-inv-2291".into(),
        message: s.items[1].meta.id.clone(),
        filename: "INV-2291-northstar.pdf".into(),
        content_type: "application/pdf".into(),
        size: 151_552,
        content_id: None,
        inline: false,
        part_id: Some("2".into()),
    }];
    s.open_answer(pm_core::DraftKind::Reply);
    if let Some(c) = s.compose.as_mut() {
        c.body = rune::TextEdit::new(
            "Hi Sam,\n\nGood catch, that duplicate October line came from a retry on our invoice sync. I voided INV-2291 and attached the revised PDF for $6,400.00.",
        )
        .with_return_inserts_newline(true);
        c.attachments = vec![pm_core::DraftAttachment {
            path: String::new(),
            filename: "INV-2291-R.pdf".into(),
            content_type: "application/pdf".into(),
            size: 155_648,
        }];
        c.saved = Some(c.fingerprint());
        c.saved_at = Some(NOW - 1);
        c.from_open = true;
    }
}

/// Frame `states-08`: seven threads waiting on a reply across four mailboxes, for the menu bar
/// extra (four shown, "3 more") and the Dock badge. Senders are fictional, on `.example` domains.
pub fn states_08_needs_reply(s: &mut AppState) {
    init_base(s, [9, 4, 0, 6, 3, 2, 0, 0]);
    let off = s.snooze_offset();
    type Spec = (usize, &'static str, &'static str, &'static str, &'static str, u8, u8, u8);
    let specs: [Spec; 9] = [
        (
            3,
            "Mira Santos",
            "mira@lakeside.example",
            "Can't export case to PDF",
            "Every time I click Export on the Q3 report it spins.",
            4,
            9,
            41,
        ),
        (
            0,
            "Jordan Lee · Brightwater Partners",
            "jordan@brightwater.example",
            "Re: Portal access for new team members",
            "Two new team members start Monday, same role.",
            4,
            8,
            47,
        ),
        (
            5,
            "Deploy bot",
            "ops@harbor.example",
            "Deployment failed on harbor-web (main)",
            "Build exited with code 1 · can someone take a look?",
            4,
            8,
            2,
        ),
        (
            1,
            "Sam Okafor",
            "sam@oakline.example",
            "Invoice INV-2291 question",
            "Quick one before AP cuts the check this afternoon.",
            3,
            16,
            22,
        ),
        (
            3,
            "Elena Rostova",
            "elena@cedar.example",
            "Bulk Bates numbering skips Exhibit C",
            "Exhibit C restarts at 0001 after the merge.",
            3,
            14,
            5,
        ),
        (
            0,
            "Tomas Herrera",
            "tomas@sequoia.example",
            "Q4 security review sign-off by Friday",
            "Need your initials on the access review.",
            3,
            11,
            30,
        ),
        (
            1,
            "Clara Lindqvist",
            "clara@alder.example",
            "Split December retainer across two POs",
            "Finance wants PO-118 and PO-121 on separate lines.",
            2,
            16,
            0,
        ),
        // Not waiting on you: a receipt and an automated notice.
        (
            1,
            "Oakline Payouts",
            "payouts@oakline.example",
            "Your payout of $4,218.40 is on the way",
            "Expected to arrive Monday, Dec 7.",
            4,
            9,
            12,
        ),
        (0, "Codehost", "notifications@codehost.example", "[example/app] PR #8812 merged", "Merged into main by arivera.", 3, 17, 10),
    ];
    s.items = specs
        .into_iter()
        .enumerate()
        .map(|(n, (acct, name, email, subj, snip, day, h, m))| {
            mk_item(&s.accounts, acct, 600 - n as u32, name, email, subj, snip, local_ts(day, h, m, off), true, false, 1, false)
        })
        .collect();
    s.items.sort_by_key(|it| std::cmp::Reverse(it.meta.date));
    s.sample_items = s.items.clone();
    s.inbox.needs_reply_count = 7;
    s.selected = Some(0);
    s.body = mira_body(&s.items[0], off);
}
