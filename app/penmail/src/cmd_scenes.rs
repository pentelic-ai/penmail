//! Sample scenes for Package D (`command-01`..`command-08` and `states-07-search-no-results`).
//! Uses strictly `.example` domains and invented people from the `sample.rs` cast.

use pm_core::{
    Account, AccountId, Address, Endpoint, Flags, ImapSettings, MailboxId, MessageId, MessageMeta, ProviderKind, Security, ThreadId,
};
use pm_store::ListItem;
use rune::TextEdit;

use crate::keys::Preset;
use crate::palette::{Palette, Submenu, SubmenuKind};
use crate::search::{RecentSearch, SavedSearch};
use crate::state::{AppState, Folder, Phase};
use crate::triage::{TriageState, TriageToast};

fn imap_settings(host: &str, email: &str) -> ImapSettings {
    ImapSettings {
        imap: Endpoint::new(host, 993, Security::Tls),
        smtp: Endpoint::new(host.replace("imap", "smtp"), 465, Security::Tls),
        username: email.into(),
    }
}

/// 8 canonical `.example` accounts across IMAP/Fastmail, Outlook/Microsoft 365, Resend, and iCloud
/// (Gmail remains "coming soon" per product rules). Total unread = 24.
fn eight_accounts() -> (Vec<Account>, Vec<(AccountId, u32)>) {
    type AccountSpec<'a> = (&'a str, &'a str, &'a str, ProviderKind, Option<&'a str>, u8, u32);
    let specs: [AccountSpec<'_>; 8] = [
        ("d-northwind", "northwind.example", "alex@northwind.example", ProviderKind::Imap, Some("imap.gmail.com"), 0, 9),
        ("d-billing", "billing@northwind", "billing@northwind.example", ProviderKind::Imap, Some("imap.gmail.com"), 1, 4),
        ("d-outlook", "Outlook · personal", "alex.rivera@outlook.example", ProviderKind::Graph, None, 2, 0),
        ("d-fernhill", "Fernhill support", "support@fernhill.example", ProviderKind::Graph, None, 3, 6),
        ("d-harbor", "hello@harbor.example", "hello@harbor.example", ProviderKind::Resend, None, 4, 3),
        ("d-alerts", "alerts@harbor.example", "alerts@harbor.example", ProviderKind::Resend, None, 5, 2),
        ("d-personal", "me@alexrivera.example", "me@alexrivera.example", ProviderKind::Imap, Some("imap.fastmail.com"), 6, 0),
        ("d-icloud", "iCloud", "alex@icloud.example", ProviderKind::Imap, Some("imap.mail.me.com"), 7, 0),
    ];
    let mut accounts = Vec::with_capacity(8);
    let mut unread = Vec::with_capacity(8);
    for (id, name, email, provider, host, color, n_unread) in specs {
        let aid = AccountId::new(id);
        accounts.push(Account {
            id: aid.clone(),
            provider,
            email: email.into(),
            display_name: Some(name.into()),
            color,
            imap: host.map(|h| imap_settings(h, email)),
            aliases: vec![],
            parent: None,
            send_mode: pm_core::SendMode::Unknown,
        });
        unread.push((aid, n_unread));
    }
    (accounts, unread)
}

#[allow(clippy::too_many_arguments)]
fn make_item(
    acct: &Account,
    uid: u32,
    from_name: &str,
    from_email: &str,
    subject: &str,
    snippet: &str,
    date: i64,
    unread: bool,
    flagged: bool,
    has_attachments: bool,
    thread_count: u32,
) -> ListItem {
    let mb = MailboxId::for_remote(&acct.id, "INBOX");
    let id = MessageId::imap(&mb, 1, uid);
    ListItem {
        meta: MessageMeta {
            thread: ThreadId::new(id.as_str()),
            id,
            account: acct.id.clone(),
            mailbox: mb,
            uid,
            remote_id: None,
            message_id: None,
            in_reply_to: None,
            references: vec![],
            from: Some(Address::new(Some(from_name), from_email)),
            to: vec![Address::new(acct.display_name.as_deref(), acct.email.clone())],
            cc: vec![],
            subject: subject.into(),
            snippet: snippet.into(),
            date,
            flags: Flags { seen: !unread, flagged, ..Flags::default() },
            size: 4096,
            has_attachments,
        },
        account_color: acct.color,
        account_email: acct.email.clone(),
        thread_count,
    }
}

/// Populates the 8-account inbox used as underlay and data source for Package D scenes.
pub fn eight_account_inbox(s: &mut AppState) {
    let now = crate::sample::now();
    let (accounts, unread_map) = eight_accounts();
    s.sample = true;
    s.phase = Phase::Inbox;
    s.clock_now = Some(now);
    s.sample_me();
    if let Some(me) = &mut s.me {
        me.plan = "plus".into();
    }
    s.accounts = accounts;
    s.inbox.account_unreads = unread_map.into_iter().collect();
    s.unread = 24;
    s.inbox.needs_reply_count = 7;
    s.last_sync = Some(std::time::SystemTime::now());
    s.search_ui.indexed_total = 48_210;

    let a_nw = &s.accounts[0];
    let a_bill = &s.accounts[1];
    let a_fh = &s.accounts[3];
    let a_hb = &s.accounts[4];
    let a_al = &s.accounts[5];

    let day = 86_400;
    let items = vec![
        make_item(
            a_fh,
            201,
            "Mira Santos",
            "mira@lakeside.example",
            "Can't export report to PDF",
            "Every time I click Export on the Q3 report it spins and stops.",
            now,
            true,
            true,
            true,
            3,
        ),
        make_item(
            a_bill,
            202,
            "Stripe",
            "payouts@stripe.example",
            "Your payout of $4,218.40 is on the way",
            "Stripe billing payout arriving Monday, Dec 7 in account ending 4421. Statement attached.",
            now - 29 * 60,
            true,
            false,
            true,
            1,
        ),
        make_item(
            a_nw,
            203,
            "Jordan Lee · Brightwater Partners",
            "jordan@brightwater.example",
            "New hires starting Monday",
            "Thanks Alex, the two new hires start Monday. Could you add them?",
            now - 54 * 60,
            true,
            false,
            false,
            5,
        ),
        make_item(
            a_al,
            204,
            "Deploybot",
            "noreply@deploybot.example",
            "Deployment failed on harbor-site (main)",
            "Build step exited with code 1 · Type error in app/page.tsx:42",
            now - 99 * 60,
            true,
            false,
            false,
            1,
        ),
        make_item(
            a_hb,
            205,
            "Resend",
            "noreply@resend.example",
            "Domain harbor.example verified",
            "SPF, DKIM and return-path are passing for hello@harbor.example.",
            now - 131 * 60,
            false,
            false,
            false,
            1,
        ),
        make_item(
            a_nw,
            206,
            "GitHub",
            "notifications@github.example",
            "[example/app] PR #8812 review requested",
            "@arivera requested your review on unified sender identities.",
            now - day,
            false,
            false,
            false,
            1,
        ),
        // Fernhill support messages for command-06 account view:
        make_item(
            a_fh,
            207,
            "Sam Okafor · Oakridge Law",
            "sam@oakridge.example",
            "Microsoft Entra SSO setup",
            "Can we add SSO via Entra ID for our 14 attorneys before Monday?",
            now - 46 * 60,
            true,
            false,
            false,
            1,
        ),
        make_item(
            a_fh,
            208,
            "Nina Okoro",
            "nina@lakeside.example",
            "Re: Word add-in template sync",
            "Uploaded the updated discovery template, looks great on Word desktop.",
            now - 113 * 60,
            true,
            false,
            false,
            2,
        ),
        make_item(
            a_fh,
            209,
            "Theo Marsh",
            "theo@oakline.example",
            "Permissions on archived matters",
            "Our new hire sees a 403 when opening archived client folders.",
            now - day - 3600,
            true,
            false,
            false,
            1,
        ),
        // Stripe billing matches across accounts for command-03 & states-07:
        make_item(
            a_bill,
            210,
            "Stripe",
            "receipts@stripe.example",
            "Monthly Stripe fee statement · November 2026",
            "Total Stripe billing fees for November: $148.92 across 142 charges. PDF invoice attached.",
            now - 3 * day,
            false,
            false,
            true,
            1,
        ),
        make_item(
            a_bill,
            211,
            "Stripe",
            "billing@stripe.example",
            "Stripe receipt for Tax & Radar add-on · $60.00",
            "Your billing card ending 4421 was charged $60.00 for November Stripe usage.",
            now - 6 * day,
            false,
            false,
            true,
            1,
        ),
        make_item(
            a_bill,
            212,
            "Stripe",
            "disputes@stripe.example",
            "Dispute evidence submitted · ch_3Qx91a",
            "Stripe billing evidence PDF received for charge ch_3Qx91a ($190.00). Decision Dec 18.",
            now - 11 * day,
            false,
            false,
            true,
            1,
        ),
        make_item(
            a_bill,
            213,
            "Stripe",
            "payouts@stripe.example",
            "Your Stripe payout of $3,890.00 has arrived",
            "Stripe billing transfer arrived Nov 16 in checking ending 4421. Statement PDF attached.",
            now - 18 * day,
            false,
            false,
            true,
            1,
        ),
        make_item(
            a_nw,
            214,
            "Stripe",
            "billing@stripe.example",
            "Annual Stripe billing summary for northwind.example",
            "Account owner copy · Q4 Stripe billing statement and W-9 documentation attached.",
            now - 24 * day,
            false,
            false,
            true,
            1,
        ),
        make_item(
            a_nw,
            215,
            "Stripe",
            "payouts@stripe.example",
            "New bank account verified for Stripe payouts",
            "Ending 4421 verified on Oct 14 for billing payouts. Verification letter PDF attached.",
            now - 42 * day,
            false,
            false,
            true,
            1,
        ),
        make_item(
            a_fh,
            216,
            "Stripe",
            "receipts@stripe.example",
            "Stripe Connect billing receipt · Fernhill",
            "Connected account Stripe payout statement attached for October 2026 billing.",
            now - 35 * day,
            false,
            false,
            true,
            1,
        ),
    ];

    // Metadata for sample search facets (`in:billing`, attachment filenames, labels).
    let stripe_attach: [(u32, &str, &str); 8] = [
        (202, "payout-2026-12-04.pdf", "48 KB · PDF"),
        (210, "stripe-fees-2026-11.pdf", "62 KB · PDF"),
        (211, "stripe-tax-radar-2026-11.pdf", "34 KB · PDF"),
        (212, "dispute-ch_3Qx91a-bundle.pdf", "312 KB · PDF"),
        (213, "payout-2026-11-16.pdf", "46 KB · PDF"),
        (214, "northwind-q4-summary.pdf", "124 KB · PDF"),
        (215, "bank-verification-4421.pdf", "29 KB · PDF"),
        (216, "fernhill-connect-oct.pdf", "52 KB · PDF"),
    ];
    for it in &items {
        if let Some((_, name, meta)) = stripe_attach.iter().find(|(u, _, _)| *u == it.meta.uid) {
            s.search_ui.sample_attachments.insert(it.meta.id.clone(), ((*name).into(), (*meta).into()));
            s.search_ui.sample_folders.insert(it.meta.id.clone(), "billing".into());
            s.search_ui.sample_labels.insert(it.meta.id.clone(), vec!["Billing".into(), "Receipts".into()]);
        } else if it.meta.uid == 201 {
            s.search_ui.sample_attachments.insert(it.meta.id.clone(), ("export-error.png".into(), "218 KB · PNG".into()));
            s.search_ui.sample_labels.insert(it.meta.id.clone(), vec!["Customer".into(), "Urgent".into()]);
        }
    }

    // Snoozed items for command-02 "Currently snoozed" group.
    let snoozed_jordan = items[2].clone();
    let snoozed_stripe = items[1].clone();
    s.snoozed_items = vec![(snoozed_jordan, now + 3 * day), (snoozed_stripe, now + day)];

    // Default recent & saved searches for Suggest / No-Results.
    s.search_ui.recent = vec![
        RecentSearch { query: "from:stripe in:billing has:attachment after:2026-10".into(), hits: 14 },
        RecentSearch { query: "from:mira@lakeside.example pdf export".into(), hits: 3 },
        RecentSearch { query: "account:alerts@harbor.example \"deployment failed\"".into(), hits: 6 },
        RecentSearch { query: "is:needs-reply after:7d".into(), hits: 7 },
        RecentSearch { query: "filename:pdf \"Q4 invoice\" -in:trash".into(), hits: 9 },
    ];
    s.search_ui.saved = vec![
        SavedSearch {
            id: "ss-1".into(),
            name: "Unanswered customer mail".into(),
            query: "account:support@fernhill.example is:needs-reply".into(),
            position: 0,
            hits: Some(7),
        },
        SavedSearch {
            id: "ss-2".into(),
            name: "Payouts & receipts (Q4)".into(),
            query: "in:billing has:attachment after:2026-10".into(),
            position: 1,
            hits: Some(14),
        },
        SavedSearch {
            id: "ss-3".into(),
            name: "Failed builds & alerts".into(),
            query: "account:alerts@harbor.example is:unread".into(),
            position: 2,
            hits: Some(2),
        },
        SavedSearch {
            id: "ss-4".into(),
            name: "Large attachments (> 5 MB)".into(),
            query: "has:attachment larger:5m -in:trash".into(),
            position: 3,
            hits: Some(11),
        },
    ];

    s.items = items.clone();
    s.sample_items = items;
    s.select(0);
}

/// `command-01-palette`: Command palette default view over the 8-account unified inbox.
pub fn palette(s: &mut AppState) {
    eight_account_inbox(s);
    s.palette = Some(Palette::new());
}

/// `command-02-palette-filtered`: Query `"snooze"` with `Currently snoozed` items + cascading
/// `Snooze until…` submenu open.
pub fn palette_filtered(s: &mut AppState) {
    eight_account_inbox(s);
    s.palette = Some(Palette { input: TextEdit::new("snooze"), selected: 0, submenu: Some(Submenu::new(SubmenuKind::Snooze)) });
}

/// `command-03-search`: Dedicated Search workspace with facets, account-grouped hits, and preview.
pub fn search(s: &mut AppState) {
    eight_account_inbox(s);
    s.search_ui.elapsed_ms = 6;
    s.search_for("from:stripe in:billing has:attachment after:2026-10");
    s.body.text = Some(
        "Your Stripe payout of $4,218.40 from Northwind Billing has been initiated and is expected to arrive in checking account ending 4421 by Monday, December 7.\n\n\
         Gross volume (38 charges) | $4,367.32\n\
         Stripe processing fees | -$148.92\n\
         Net payout | $4,218.40\n\n\
         The itemized billing statement PDF is attached for your records."
            .into(),
    );
}

/// `command-04-search-suggest`: Empty Search workspace showing Recent, Saved (Plus), Scope and
/// clickable operator reference.
pub fn search_suggest(s: &mut AppState) {
    eight_account_inbox(s);
    s.search_ui.sample_disk_note = Some("142 MB on disk".into());
    s.open_search_suggest();
}

/// `command-05-shortcuts`: Keyboard Shortcuts overlay sheet with Gmail-style keys toggle active.
pub fn shortcuts(s: &mut AppState) {
    eight_account_inbox(s);
    s.onboarding.preset = Preset::Gmail;
    s.shortcuts = true;
}

/// `command-06-go-to-account`: Fernhill support single-account inbox with ⌘4 Account Switcher HUD.
pub fn go_to_account(s: &mut AppState) {
    eight_account_inbox(s);
    s.set_folder(Folder::Account(AccountId::new("d-fernhill")));
    s.account_hud = Some(4);
}

/// `command-08-triage-mode`: Full-window Keyboard Triage sprint mid-session with 11/28 progress,
/// Mira Santos card, and Jordan Lee undo toast.
pub fn triage(s: &mut AppState) {
    eight_account_inbox(s);
    let now = crate::sample::now();
    // 17 remaining items across 4 accounts (starting with Mira Santos, up next Stripe payout).
    let mut queue = s.sample_items.clone();
    while queue.len() < 17 {
        queue.push(s.sample_items[queue.len() % s.sample_items.len()].clone());
    }
    queue.truncate(17);
    let mut tr = TriageState::start(queue, now - 102);
    tr.total = 28;
    tr.processed = 11;
    tr.cleared = 11;
    tr.active_key = 0;
    tr.toast = Some(TriageToast {
        message: "Archived Jordan Lee · Brightwater Partners".into(),
        action: Some("Undo · Z".into()),
        count: Some(4),
        is_error: false,
    });
    s.body = crate::sample::body(&tr.queue[0]);
    s.triage = Some(tr);
}

/// `states-07-search-no-results`: Typo query `"stirpe payout"` with Did-You-Mean strip and recovery
/// actions over the 3-pane inbox shell.
pub fn search_no_results(s: &mut AppState) {
    eight_account_inbox(s);
    s.search_ui.scope_account = Some(AccountId::new("d-northwind"));
    s.search_ui.inbox_only = true;
    s.search_ui.elapsed_ms = 4;
    s.search_for("stirpe payout");
}
