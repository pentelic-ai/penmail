//! Penmail: every inbox, one window.
//!
//! The Rune UI shell. Mail sync, storage, crypto and the cloud client live in the `pm-*`
//! crates; this binary draws the screens and runs a background worker for the network.
//!
//! Headless (agents, CI, screenshots):
//! `penmail --scene welcome|waiting|inbox|add|add-imap --snap shot.png --size 1440x900 --settle`.
//! Headless runs use sample data and never touch the network or the Keychain.

mod account;
mod activity;
mod ai;
mod cmd_scenes;
mod compose;
mod crash;
mod encryption;
mod icons;
mod inbox_view;
mod keys;
mod latency;
mod macos;
mod motion;
mod onboarding;
mod palette;
mod provider;
mod reader_state;
mod rules;
mod sample;
mod sample_inbox;
mod search;
mod settings;
mod shared;
mod snooze;
mod state;
mod store_service;
mod sync;
mod system;
mod theme;
mod triage;
mod ui;
mod unsubscribe;
#[cfg(target_os = "macos")]
mod updater;
mod vault;
mod worker;

use rune::{App, AppSpec, Tx};

use state::{AppState, Phase};

type Scene = (&'static str, fn(&mut AppState));

fn scenes() -> &'static [Scene] {
    &[
        ("loading", |s| s.phase = Phase::Loading),
        ("welcome", |s| s.phase = Phase::Welcome),
        ("waiting", |s| {
            s.phase = Phase::Waiting;
            s.sign_in_url = "https://pentelic.ai/sign-in?client=penmail&state=Zq3…&code_challenge=E9Mel…".into();
        }),
        ("inbox", sample::inbox),
        ("inbox-unified", sample_inbox::inbox_unified),
        ("inbox-needs-reply", sample_inbox::inbox_needs_reply),
        ("inbox-account-filter", sample_inbox::inbox_account_filter),
        ("inbox-bulk-select", sample_inbox::inbox_bulk_select),
        ("inbox-select-all", sample_inbox::inbox_select_all),
        ("inbox-snoozed", sample_inbox::inbox_snoozed),
        ("inbox-merged", sample_inbox::inbox_merged),
        ("inbox-sidebar-tree", sample_inbox::inbox_sidebar_tree),
        ("inbox-collapsed-rail", sample_inbox::inbox_collapsed_rail),
        ("inbox-morning-briefing", sample_inbox::inbox_morning_briefing),
        ("inbox-starred", sample_inbox::inbox_starred),
        ("inbox-follow-ups", sample_inbox::inbox_follow_ups),
        ("compose-follow-up", sample_inbox::compose_follow_up),
        ("add", |s| {
            sample::inbox(s);
            s.sample_me();
            s.accounts.truncate(1);
            s.open_add_account();
            s.add.choice = state::ProviderChoice::Microsoft;
        }),
        ("add-imap", |s| {
            use pm_sync::discover::{Step as DiscStep, StepStatus};
            sample::inbox(s);
            s.open_add_account();
            s.add.choice = state::ProviderChoice::OtherImap;
            s.add.form = true;
            s.add.advanced = true;
            s.add.email = rune::TextEdit::new("support@fernhill.example");
            s.add.password = rune::TextEdit::new("abcd-efgh-ijkl-mnop").secure();
            s.add.imap_host = rune::TextEdit::new("imap.fernhill.example");
            s.add.smtp_host = rune::TextEdit::new("smtp.fernhill.example");
            s.add.discover.tls_verified = true;
            s.add.discover.elapsed_ms = Some(24);
            s.add.discover.steps = vec![
                DiscStep::new("AUTOCONFIG IMAP", "imap.fernhill.example:993", StepStatus::Ok, "TLS 1.3", 9),
                DiscStep::new("AUTOCONFIG SMTP", "smtp.fernhill.example:465", StepStatus::Ok, "TLS", 7),
                DiscStep::new("IMAP CAPABILITY", "IDLE supported", StepStatus::Ok, "push ready", 8),
            ];
        }),
        ("add-microsoft", |s| {
            sample::inbox(s);
            s.open_add_account();
            s.add.choice = state::ProviderChoice::Microsoft;
            s.add.form = true;
            s.add.email = rune::TextEdit::new("alex@contoso.example");
        }),
        ("add-microsoft-waiting", |s| {
            sample::inbox(s);
            s.open_add_account();
            s.add.choice = state::ProviderChoice::Microsoft;
            s.add.form = true;
            s.add.email = rune::TextEdit::new("alex@contoso.example");
            let seq = s.add.begin_oauth(None);
            s.add.apply_oauth_url(
                seq,
                "https://login.microsoftonline.com/common/oauth2/v2.0/authorize?client_id=9e2676ab-23b1-4a89-a324-cacd2295ec93&response_type=code&redirect_uri=http%3A%2F%2Flocalhost%3A53682&login_hint=alex%40contoso.example".into(),
            );
        }),
        ("add-microsoft-abandoned", |s| {
            sample::inbox(s);
            s.open_add_account();
            s.add.choice = state::ProviderChoice::Microsoft;
            s.add.form = true;
            s.add.email = rune::TextEdit::new("alex@contoso.example");
            let seq = s.add.begin_oauth(None);
            s.add.apply_oauth_url(
                seq,
                "https://login.microsoftonline.com/common/oauth2/v2.0/authorize?client_id=9e2676ab-23b1-4a89-a324-cacd2295ec93&response_type=code&redirect_uri=http%3A%2F%2Flocalhost%3A53682&login_hint=alex%40contoso.example".into(),
            );
            s.add.oauth_abandoned = true;
        }),
        ("add-resend", |s| {
            sample::inbox(s);
            s.open_add_account();
            s.add.choice = state::ProviderChoice::Resend;
            s.add.form = true;
            onboarding::samples::seed_resend_domains(s);
        }),
        ("compose", |s| {
            sample::inbox(s);
            s.clock_now = Some(sample::now());
            s.open_new_message();
            if let Some(c) = s.compose.as_mut() {
                c.from_hint = Some("Last used with brightwater.example".into());
                c.add_chip(compose::RecipientField::To, pm_core::Address::new(Some("Jordan Lee"), "jordan@brightwater.example"));
                c.add_chip(compose::RecipientField::To, pm_core::Address::new(Some("Casey Reyes"), "casey@brightwater.example"));
                c.highlighted_chip = Some((compose::RecipientField::To, 0));
                c.show_cc = true;
                c.add_chip(compose::RecipientField::Cc, pm_core::Address::new(Some("Northwind Ops"), "ops@northwind.example"));
                c.subject = rune::TextEdit::new("Portal access ready for Monday's new hires");
                c.body = rune::TextEdit::new(format!(
                    "Hi Jordan,\n\nBoth new hire accounts are provisioned and mirrored to Casey's permission group in the Brightwater client portal. Their onboarding links are active now and will prompt for hardware or authenticator MFA on first sign-in Monday morning.\n\nI attached the quick-start guide and MFA checklist so you can hand both over at orientation. Let me know if either of them also needs billing-view access before the board review wraps up.{}",
                    c.body.text
                ))
                .with_return_inserts_newline(true);
                c.attachments = vec![
                    pm_core::DraftAttachment {
                        path: String::new(),
                        filename: "brightwater-quickstart.pdf".into(),
                        content_type: "application/pdf".into(),
                        size: 421_888,
                    },
                    pm_core::DraftAttachment {
                        path: String::new(),
                        filename: "mfa-setup-checklist.pdf".into(),
                        content_type: "application/pdf".into(),
                        size: 131_072,
                    },
                ];
                c.saved = Some(c.fingerprint());
                c.saved_at = Some(sample::now() - 2);
            }
        }),
        ("compose-autocomplete", |s| {
            sample::inbox(s);
            s.clock_now = Some(sample::now());
            s.open_new_message();
            if let Some(c) = s.compose.as_mut() {
                c.set_from(1.min(c.choices.len().saturating_sub(1)), false);
                c.to = rune::TextEdit::new("j");
                c.update_autocomplete(compose::RecipientField::To, &s.contacts, &s.accounts);
            }
        }),
        ("compose-markdown", |s| {
            sample::inbox(s);
            s.clock_now = Some(sample::now());
            if let Some(a) = s.accounts.get_mut(2) {
                a.provider = pm_core::ProviderKind::Resend;
                a.email = "hello@harbor.example".into();
                a.display_name = Some("Harbor OSS".into());
            }
            s.open_new_message();
            if let Some(c) = s.compose.as_mut() {
                c.set_from(2.min(c.choices.len().saturating_sub(1)), true);
                c.markdown = true;
                c.live_preview = true;
                c.add_chip(compose::RecipientField::To, pm_core::Address::new(Some("Mira Santos"), "mira@lakeside.example"));
                c.add_chip(compose::RecipientField::To, pm_core::Address::new(Some("Theo Marsh"), "theo@oakline.example"));
                c.subject = rune::TextEdit::new("Penmail v0.4 inbound webhook schema & reply routing");
                c.body = rune::TextEdit::new(
                    "## Webhook payload update\n\nWe shipped the Resend inbound handler in `v0.4.2`. Reply routing now inspects `Delivered-To` before falling back to contact history.\n\n```json\n{\n  \"event\": \"email.received\",\n  \"route\": \"hello@harbor.example\",\n  \"reply_as\": \"hello@harbor.example\",\n  \"dkim\": \"pass\"\n}\n```\n\n- Tested across IMAP, M365, and Resend\n- Verifies `SPF/DKIM` headers in route bar\n\n> Staging webhook is live at [hooks.harbor.example/v1](https://hooks.harbor.example/v1)",
                )
                .with_return_inserts_newline(true);
                c.saved = Some(c.fingerprint());
                c.saved_at = Some(sample::now() - 4);
            }
        }),
        ("compose-schedule", |s| {
            sample::inbox(s);
            s.sample_me();
            if let Some(me) = &mut s.me {
                me.plan = "plus".into();
            }
            s.clock_now = Some(sample::now());
            s.open_new_message();
            if let Some(c) = s.compose.as_mut() {
                c.from_hint = Some("Last used with brightwater.example".into());
                c.add_chip(compose::RecipientField::To, pm_core::Address::new(Some("Jordan Lee"), "jordan@brightwater.example"));
                c.subject = rune::TextEdit::new("Portal access ready for Monday's new hires");
                c.body = rune::TextEdit::new(
                    "Hi Jordan,\n\nBoth new hire accounts are provisioned and mirrored to Casey's permission group in the Brightwater client portal. Their onboarding links are active now and will prompt for MFA on first sign-in Monday morning.\n\nLet me know if either of them also needs billing-view access before the board review wraps up.",
                )
                .with_return_inserts_newline(true);
                c.attachments = vec![pm_core::DraftAttachment {
                    path: String::new(),
                    filename: "brightwater-quickstart.pdf".into(),
                    content_type: "application/pdf".into(),
                    size: 421_888,
                }];
                let est = time::UtcOffset::from_hms(-5, 0, 0).unwrap_or(time::UtcOffset::UTC);
                c.refresh_schedule(sample::now(), est, &s.contacts);
                c.later_open = true;
                c.saved = Some(c.fingerprint());
                c.saved_at = Some(sample::now() - 2);
            }
        }),
        ("compose-templates", |s| {
            sample::inbox(s);
            s.sample_me();
            if let Some(me) = &mut s.me {
                me.plan = "plus".into();
            }
            s.clock_now = Some(sample::now());
            s.open_new_message();
            if let Some(c) = s.compose.as_mut() {
                c.from_hint = Some("Last used with lakeside.example".into());
                c.add_chip(compose::RecipientField::To, pm_core::Address::new(Some("Mira Santos"), "mira@lakeside.example"));
                c.subject = rune::TextEdit::new("Re: Can't export report to PDF");
                c.body = rune::TextEdit::new("Hi Mira,\n;").with_return_inserts_newline(true);
                c.saved = Some(c.fingerprint());
                c.saved_at = Some(sample::now() - 1);
            }
            s.open_templates(Some(9));
        }),
        ("compose-send-states", |s| {
            sample::inbox(s);
            s.clock_now = Some(sample::now());
            s.compose_spec_board = true;
        }),
        ("compose-focus", |s| {
            sample::inbox(s);
            s.clock_now = Some(sample::now());
            s.open_new_message();
            if let Some(c) = s.compose.as_mut() {
                c.set_from(1.min(c.choices.len().saturating_sub(1)), true);
                c.surface = compose::ComposeSurface::Focus;
                c.from_hint = Some("Matched to thread · INV-2291".into());
                c.add_chip(compose::RecipientField::To, pm_core::Address::new(Some("Sam Okafor"), "sam@oakline.example"));
                c.subject = rune::TextEdit::new("Invoice INV-2291 and October retainer credit");
                c.body = rune::TextEdit::new(
                    "Hi Sam,\n\nGood catch on INV-2291. When we moved your Q4 retainer from annual auto-renew to monthly invoicing, the October line item billed once under the legacy subscription and a second time on the new schedule.\n\nI voided the duplicate charge and issued a credit memo for $1,850.00 against the open balance. The revised statement is attached below, and Stripe will apply the adjustment automatically before Monday's settlement window.\n\nNothing needed on your end unless your accounting team wants a separate PO reference on the November cycle. Happy to jump on a quick call Thursday if anything still looks off.",
                )
                .with_return_inserts_newline(true);
                c.attachments = vec![
                    pm_core::DraftAttachment {
                        path: String::new(),
                        filename: "INV-2291-corrected.pdf".into(),
                        content_type: "application/pdf".into(),
                        size: 188_416,
                    },
                    pm_core::DraftAttachment {
                        path: String::new(),
                        filename: "credit-memo-1850.pdf".into(),
                        content_type: "application/pdf".into(),
                        size: 98_304,
                    },
                ];
                c.saved = Some(c.fingerprint());
                c.saved_at = Some(sample::now() - 3);
            }
        }),
        ("compose-drafts", |s| {
            sample::inbox(s);
            s.clock_now = Some(sample::now());
            s.open_new_message();
            if let Some(c) = s.compose.as_mut() {
                c.subject = rune::TextEdit::new("Portal access ready for Monday's new hires");
                c.body = rune::TextEdit::new("Hi Jordan, setting up access now...").with_return_inserts_newline(true);
                // Keep unsaved (dirty = true) so first pill shows amber top border & unsaved indicator.
            }
            if let Some(first) = s.compose.take() {
                s.docked_drafts.push(first);
            }
            s.open_new_message();
            if let Some(c) = s.compose.as_mut() {
                c.set_from(2.min(c.choices.len().saturating_sub(1)), true);
                c.subject = rune::TextEdit::new("Penmail v0.4 webhook schema");
                c.saved = Some(c.fingerprint());
                c.saved_at = Some(sample::now() - 5);
            }
            s.minimize_compose();
        }),
        ("reply", |s| {
            sample::inbox(s);
            s.clock_now = Some(sample::now());
            s.open_answer(pm_core::DraftKind::Reply);
            if let Some(c) = s.compose.as_mut() {
                c.body = rune::TextEdit::new(format!(
                    "Hi Mira,\n\nI can see the export job stalled on page 311. I've restarted it and bumped it to the front of the queue; the PDF should land in your inbox within ten minutes.{}",
                    c.body.text
                ))
                .with_return_inserts_newline(true);
            }
        }),
        ("reply-from", |s| {
            sample::inbox(s);
            s.clock_now = Some(sample::now());
            s.select(6);
            s.open_answer(pm_core::DraftKind::Reply);
            if let Some(c) = s.compose.as_mut() {
                c.body = rune::TextEdit::new(
                    "Hi Theo,\n\nGood catch, the hosting line is monthly rather than annual. I attached the revised invoice PDF for October.",
                )
                .with_return_inserts_newline(true);
                c.attachments = vec![pm_core::DraftAttachment {
                    path: String::new(),
                    filename: "INV-1042-R.pdf".into(),
                    content_type: "application/pdf".into(),
                    size: 155_648,
                }];
                c.saved = Some(c.fingerprint());
                c.saved_at = Some(sample::now() - 1);
                c.from_open = true;
            }
        }),
        ("reply-sending", |s| {
            sample::inbox(s);
            s.clock_now = Some(sample::now());
            s.select(6);
            s.open_answer(pm_core::DraftKind::Reply);
            if let Some(c) = s.compose.as_mut() {
                c.body = rune::TextEdit::new(
                    "Hi Theo,\n\nGood catch, the hosting line is monthly rather than annual. I attached the revised invoice PDF for October.",
                )
                .with_return_inserts_newline(true);
                c.attachments = vec![pm_core::DraftAttachment {
                    path: String::new(),
                    filename: "INV-1042-R.pdf".into(),
                    content_type: "application/pdf".into(),
                    size: 155_648,
                }];
            }
            s.send_compose();
        }),
        ("forward", |s| {
            sample::inbox(s);
            s.clock_now = Some(sample::now());
            s.select(3);
            s.open_answer(pm_core::DraftKind::Forward);
            if let Some(c) = s.compose.as_mut() {
                // Switch to a different mailbox than alerts@harbor.example to demonstrate the cross-account amber warning.
                c.set_from(1.min(c.choices.len().saturating_sub(1)), true);
                c.add_chip(compose::RecipientField::To, pm_core::Address::new(Some("Alex Rivera"), "alex@northwind.example"));
                c.body = rune::TextEdit::new(
                    "Alex, looks like the MailboxId type guard missed the undefined case on line 42 after last night's merge. Mind patching and re-running main?",
                )
                .with_return_inserts_newline(true);
                c.saved = Some(c.fingerprint());
                c.saved_at = Some(sample::now() - 1);
            }
        }),
        ("undo", |s| {
            sample::inbox(s);
            s.clock_now = Some(sample::now());
            s.pending = Some(compose::Pending {
                draft: "sample".into(),
                from: "support@fernhill.example".into(),
                send_at: sample::now() + 7,
                duration: compose::UNDO_SECS,
                source: None,
            });
        }),
        ("send-failed", |s| {
            sample::inbox(s);
            s.outcome = Some(compose::Outcome::Failed {
                from: "billing@northwind.example".into(),
                error: "SMTP: 535 authentication failed".into(),
            });
        }),
        ("move", |s| {
            sample::inbox(s);
            s.open_move();
        }),
        ("archived", |s| {
            sample::inbox(s);
            s.act(pm_core::MailAction::Flagged { on: true });
            s.select(1);
            s.archive();
        }),
        ("backfill", |s| {
            sample::inbox(s);
            s.coverage = pm_store::Coverage { stored: 1240, server: Some(3812), complete: false };
            s.onboarding.eta_minutes = Some(2);
            if let Some(a) = s.accounts.first().cloned() {
                s.start_sync(&a.id, state::SyncReason::Backfill);
            }
        }),
        ("search", cmd_scenes::search),
        ("search-suggest", cmd_scenes::search_suggest),
        ("search-no-results", cmd_scenes::search_no_results),
        ("palette", cmd_scenes::palette),
        ("palette-filtered", cmd_scenes::palette_filtered),
        ("go-to-account", cmd_scenes::go_to_account),
        ("triage", cmd_scenes::triage),
        ("snooze", |s| {
            sample::inbox(s);
            s.clock_now = Some(sample::now());
            s.open_snooze();
        }),
        ("shortcuts", cmd_scenes::shortcuts),
        ("limit-mailboxes", |s| {
            sample::inbox(s);
            s.limit = Some(account::Limit::Mailboxes { used: 3, limit: 3, adding: Some("support@fernhill.example".into()) });
        }),
        ("limit-devices", |s| {
            s.phase = Phase::Welcome;
            s.limit = Some(account::Limit::Devices { limit: 2 });
        }),
        ("offline", |s| {
            sample::inbox(s);
            s.offline = Some((9, 21));
        }),
        ("sign-out", |s| {
            sample::inbox(s);
            s.confirm_sign_out = true;
        }),
        ("encryption-setup", |s| {
            sample::inbox(s);
            s.sample_me();
            let k = pm_crypto::RecoveryKey::parse("K7QFM-2X9PM-4D8RT-VW3HN-6CJBE-YA5GS").unwrap_or_else(|_| unreachable!());
            s.vault = encryption::Vault::Setup(encryption::Setup::new(k, false));
        }),
        ("encryption-unlock", |s| {
            sample::inbox(s);
            s.sample_me();
            let mut u = encryption::Unlock::new(false);
            u.key = rune::TextEdit::new("K7QFM-2X9PM-4D8RT-");
            u.pairing = encryption::Pairing::Code { code: "482917".into(), from: "Alex's MacBook Pro".into() };
            s.vault = encryption::Vault::Unlock(Box::new(u));
        }),
        ("approve-device", |s| {
            sample::inbox(s);
            s.approval =
                Some(encryption::Approval { id: "p1".into(), device: "Studio Mac mini".into(), code: Some("482917".into()), busy: false });
        }),
        ("settings-accounts", |s| sample::settings(s, settings::Section::Accounts)),
        ("settings-account-detail", |s| sample::settings(s, settings::Section::AccountDetail)),
        ("account-detail-instant", |s| {
            sample::settings(s, settings::Section::AccountDetail);
            if let Some(acct) = s.accounts.iter().find(|a| a.id.as_str() == "set-3").cloned() {
                s.sync_errors.retain(|(e, _)| e != &acct.id);
                s.set_push_state(&acct.id, Some(pm_core::PushState::On));
                if let Some(st) = &mut s.settings {
                    st.open_detail(&acct);
                }
            }
        }),
        ("account-detail-noimap", |s| {
            sample::settings(s, settings::Section::AccountDetail);
            if let Some(acct) = s.accounts.iter().find(|a| a.id.as_str() == "set-4").cloned() {
                s.set_push_state(&acct.id, Some(pm_core::PushState::ImapDisabled));
                if let Some(st) = &mut s.settings {
                    st.open_detail(&acct);
                }
            }
        }),
        ("account-detail-needs-consent", |s| {
            sample::settings(s, settings::Section::AccountDetail);
            if let Some(acct) = s.accounts.iter().find(|a| a.id.as_str() == "set-4").cloned() {
                s.set_push_state(&acct.id, Some(pm_core::PushState::NeedsConsent));
                if let Some(st) = &mut s.settings {
                    st.open_detail(&acct);
                }
            }
        }),
        ("account-detail-admin-approval", |s| {
            sample::settings(s, settings::Section::AccountDetail);
            if let Some(acct) = s.accounts.iter().find(|a| a.id.as_str() == "set-4").cloned() {
                s.set_push_state(&acct.id, Some(pm_core::PushState::AdminApproval));
                if let Some(st) = &mut s.settings {
                    st.open_detail(&acct);
                }
            }
        }),
        ("settings-identities", |s| sample::settings(s, settings::Section::Identities)),
        ("settings-signatures", |s| sample::settings(s, settings::Section::Signatures)),
        ("settings-appearance", |s| sample::settings(s, settings::Section::Appearance)),
        ("settings-keyboard", |s| {
            sample::settings(s, settings::Section::Keyboard);
            // Showcase recording + conflict + custom rebind states matching settings-07.
            s.keymap.rebind(keys::Command::Snooze, keys::Binding::plain('e'));
            s.keymap.rebind(keys::Command::Forward, keys::Binding::plain('w'));
            if let Some(st) = &mut s.settings {
                st.kb_recording = Some(keys::Command::Reply);
            }
        }),
        ("settings-account", |s| sample::settings(s, settings::Section::Account)),
        ("settings-account-refreshing", |s| {
            sample::settings(s, settings::Section::Account);
            s.plan_refresh.set_refreshing_for_scene();
        }),
        ("settings-devices", |s| sample::settings(s, settings::Section::Devices)),
        ("settings-plan", |s| sample::settings(s, settings::Section::Plan)),
        ("settings-rules", |s| sample::settings(s, settings::Section::Rules)),
        ("settings-privacy", |s| sample::settings(s, settings::Section::Privacy)),
        ("settings-notifications", |s| {
            sample::settings(s, settings::Section::Notifications);
            s.accounts = sample_eight_accounts();
            s.macos.notify = macos::notify::NotifyPrefs::sample();
        }),
        ("menubar", |s| {
            sample_inbox::states_08_needs_reply(s);
            s.macos.menubar.preview = true;
            s.macos.menubar.hovered_row = s.items.first().map(|it| it.meta.id.clone());
        }),
        ("context-menu", |s| {
            sample::inbox(s);
            scrub_sample_brands(s);
            let mut extra = sample_eight_accounts();
            // Keep sample-0..2 accounts consistent with item account_ids so matched highlight hits support@fernhill.example.
            for (idx, existing) in s.accounts.iter().enumerate() {
                if let Some(slot) = extra.iter_mut().find(|a| a.email == existing.email) {
                    slot.id = existing.id.clone();
                    slot.color = existing.color;
                } else if let Some(slot) = extra.get_mut(idx) {
                    slot.id = existing.id.clone();
                }
            }
            s.accounts = extra;
            if let Some(id) = s.items.first().map(|it| it.meta.id.clone()) {
                let mut menu = macos::menus::ContextMenu::open_row([332.0, 210.0], id);
                menu.submenu = Some(macos::menus::RowSubmenu::ReplyAs);
                s.macos.context_menu = Some(menu);
            }
        }),
        ("drag-copying", |s| {
            sample::inbox(s);
            scrub_sample_brands(s);
            let (src, dst) = (s.items[2].clone(), s.accounts[1].clone());
            s.macos.copy_progress = Some(macos::drag::CopyProgress {
                op_id: None,
                source_email: src.account_email.clone(),
                source_color: src.account_color,
                dest_label: format!("{} / Invoices", dst.label()),
                dest_color: Some(dst.color),
                stage: macos::drag::CopyStage::Queued,
                done_text: format!("Copied to {} / Invoices & archived", dst.label()),
            });
        }),
        ("drag-folder", |s| {
            sample::inbox(s);
            scrub_sample_brands(s);
            let target_acct = s.accounts.get(1).cloned().or_else(|| s.accounts.first().cloned());
            if let Some(acct) = target_acct {
                s.expand_account(&acct.id);
                let invoices = s.account_folders(&acct.id).into_iter().find(|m| m.name == "Invoices");
                // Pick Jordan Lee (sample-0, support@fernhill.example, mid-list row) for true cross-account drag onto sample-1/Invoices.
                let dragged = s.items.get(2).or_else(|| s.items.first()).cloned();
                if let (Some(mb), Some(it)) = (invoices, dragged) {
                    let sender = it.meta.from.as_ref().map(|f| f.display().to_owned()).unwrap_or_else(|| "Jordan Lee".into());
                    let subject = it.meta.subject.clone();
                    s.macos.drag.row = Some(macos::drag::RowDrag {
                        message_id: it.meta.id.clone(),
                        source_email: it.account_email.clone(),
                        source_color: it.account_color,
                        sender,
                        subject,
                        thread_count: 1,
                        pointer: [262.0, 386.0],
                        target: Some(macos::drag::DropTarget::Mailbox {
                            account_id: acct.id.clone(),
                            account_label: acct.email.clone(),
                            account_color: acct.color,
                            mailbox_id: mb.id,
                            mailbox_name: mb.name,
                            remote_name: mb.remote_name,
                            role: mb.role,
                        }),
                        hover_collapsed: None,
                    });
                }
            }
        }),
        ("rules-new", |s| {
            sample::settings(s, settings::Section::Rules);
            if let Some(st) = &mut s.settings {
                st.form = Some(settings::RuleForm {
                    value: rune::TextEdit::new("@harbor.example"),
                    target: rune::TextEdit::new("Billing"),
                    ..Default::default()
                });
            }
        }),
        ("send-later", |s| {
            sample::inbox(s);
            s.sample_me();
            if let Some(me) = &mut s.me {
                me.plan = "plus".into();
            }
            s.clock_now = Some(sample::now());
            s.open_answer(pm_core::DraftKind::Reply);
            if let Some(c) = s.compose.as_mut() {
                c.later_open = true;
            }
        }),
        ("send-later-free", |s| {
            sample::inbox(s);
            s.sample_me();
            s.limit = Some(account::Limit::Feature { name: account::features::SEND_LATER.0, blurb: account::features::SEND_LATER.1 });
        }),
        ("limit-rules", |s| {
            sample::settings(s, settings::Section::Rules);
            s.limit = Some(account::Limit::Rules { used: 10, limit: 10 });
        }),
        ("inbox-10k", |s| sample::big_inbox(s, 10_000)),
        ("first-sync", |s| {
            sample::inbox(s);
            s.items.clear();
            s.sample_items.clear();
            s.selected = None;
            s.body = state::Body::default();
            s.unread = 0;
            s.inbox.needs_reply_count = 0;
            s.inbox.snoozed_count = 0;
            s.inbox.drafts_count = 0;
            s.inbox.account_unreads.clear();
            s.inbox.smart_counts.clear();
            let servers = [18_410u32, 9_840, 4_120];
            for (idx, a) in s.accounts.clone().into_iter().enumerate() {
                s.start_sync(&a.id, state::SyncReason::Initial);
                let srv = servers.get(idx).copied().unwrap_or(2_400);
                s.onboarding.progress.push(onboarding::Progress { account: a.id, stored: 0, server: Some(srv), complete: false });
            }
            s.onboarding.indexed = 0;
            s.onboarding.eta_minutes = Some(3);
            s.onboarding.sync_panel = true;
        }),
        ("syncing", |s| {
            sample::inbox(s);
            if let Some(a) = s.accounts.first().cloned() {
                s.start_sync(&a.id, state::SyncReason::User);
                s.sys.sync_user_visible = true;
            }
        }),
        ("background-sync", |s| {
            sample::inbox(s);
            s.sys.last_sync_ago_secs = Some(120);
            for a in s.accounts.clone() {
                s.start_sync(&a.id, state::SyncReason::Background);
            }
        }),
        ("empty", |s| {
            s.sample = true;
            s.phase = Phase::Inbox;
        }),
        ("reading-01", sample::reading_01),
        ("reading-02", sample_inbox::reading_02),
        ("reading-04", sample::reading_04),
        ("reading-05", sample::reading_05),
        ("reading-06", sample::reading_06),
        ("reading-09", sample::reading_09),
        ("reading-long-thread-html", sample::reading_long_thread_html),
        ("reading-long-thread-real", sample::reading_long_thread_real),
        ("onboarding-welcome", onboarding::samples::welcome),
        ("onboarding-providers", onboarding::samples::providers),
        ("onboarding-reconnect", onboarding::samples::reconnect),
        ("onboarding-microsoft", onboarding::samples::microsoft),
        ("onboarding-imap", onboarding::samples::imap),
        ("onboarding-imap-test", onboarding::samples::imap_test),
        ("onboarding-resend", onboarding::samples::resend),
        ("onboarding-resend-dns", onboarding::samples::resend_dns),
        ("onboarding-accounts", onboarding::samples::accounts),
        ("onboarding-personalize", onboarding::samples::personalize),
        ("onboarding-shortcuts", onboarding::samples::shortcuts),
        ("onboarding-first-sync", onboarding::samples::first_sync),
        ("onboarding-first-inbox", onboarding::samples::first_inbox),
        ("inbox-zero", onboarding::samples::inbox_zero),
        ("reading-summary", ai::sample_reading_summary),
        ("morning-briefing", ai::sample_morning_briefing),
        ("settings-privacy-ai", ai::sample_settings_privacy_ai),
        ("states-03", system::scene_states_03),
        ("states-04", system::scene_states_04),
        ("states-05", system::scene_states_05),
        ("states-06", system::scene_states_06),
        ("compose-06", system::scene_compose_06),
        ("outbox", system::scene_outbox),
        ("reauth-microsoft", system::scene_reauth_microsoft),
        ("reauth-gmail", system::scene_reauth_gmail),
        ("reauth-imap", system::scene_reauth_imap),
        ("reauth-resend", system::scene_reauth_resend),
        ("check-all", system::scene_check_all),
        ("reader-skeleton", system::scene_reader_skeleton),
        ("bounce", system::scene_bounce),
        ("rate-limited", system::scene_rate_limited),
        ("tls-warning", system::scene_tls_warning),
        ("disk-full", system::scene_disk_full),
        ("compose-failed", system::scene_compose_failed),
        ("compose-offline", system::scene_compose_offline),
        ("account-unreachable", system::scene_account_unreachable),
        ("tooltip-toolbar", |s| {
            sample_inbox::inbox_unified(s);
            s.inbox.forced_tooltip = Some("archive");
        }),
        ("shared-settings-detail", sample::shared_settings_detail),
        ("shared-settings-consent", sample::shared_settings_consent),
        ("shared-settings-needs-admin", sample::shared_settings_needs_admin),
        ("shared-settings-child", sample::shared_settings_child),
        ("shared-add-sheet", sample::shared_add_sheet),
        ("shared-sidebar", sample::shared_sidebar),
        ("shared-onboarding", sample::shared_onboarding),
        ("shared-compose", sample::shared_compose),
        ("shared-compose-from", sample::shared_compose_from),
        ("shared-compose-behalf", sample::shared_compose_behalf),
    ]
}

/// Replaces real brand display names in Package G scenes with fictional `.example` entities.
fn scrub_sample_brands(s: &mut AppState) {
    for it in s.items.iter_mut().chain(s.sample_items.iter_mut()) {
        if let Some(from) = it.meta.from.as_mut() {
            match from.name.as_deref() {
                Some("Stripe") => {
                    from.name = Some("Oakline Payouts".into());
                    from.email = "payouts@oakline.example".into();
                }
                Some("Resend") => {
                    from.name = Some("Harbor Mail".into());
                    from.email = "hello@harbor.example".into();
                }
                Some("GitHub") => {
                    from.name = Some("Codehost".into());
                    from.email = "notifications@codehost.example".into();
                }
                Some("Cloudflare") => {
                    from.name = Some("EdgeDNS".into());
                    from.email = "noreply@edgedns.example".into();
                }
                _ => {}
            }
        }
    }
}

/// Eight fictional `.example` accounts matching `settings-04` and `states-09` sample scenes.
fn sample_eight_accounts() -> Vec<pm_core::Account> {
    use pm_core::{Account, AccountId, Endpoint, ImapSettings, ProviderKind, Security};
    let specs: &[(&str, &str, ProviderKind, Option<&str>, u8)] = &[
        ("northwind.example", "alex@northwind.example", ProviderKind::Imap, Some("imap.gmail.com"), 0),
        ("billing@northwind", "billing@northwind.example", ProviderKind::Imap, Some("imap.gmail.com"), 1),
        ("Outlook · personal", "alex.rivera@outlook.example", ProviderKind::Graph, None, 2),
        ("Fernhill support", "support@fernhill.example", ProviderKind::Graph, None, 3),
        ("hello@harbor.example", "hello@harbor.example", ProviderKind::Resend, None, 4),
        ("alerts@harbor.example", "alerts@harbor.example", ProviderKind::Resend, None, 5),
        ("me@alexrivera.example", "me@alexrivera.example", ProviderKind::Imap, Some("imap.fastmail.com"), 6),
        ("iCloud", "alex@icloud.example", ProviderKind::Imap, Some("imap.mail.me.com"), 7),
    ];
    specs
        .iter()
        .enumerate()
        .map(|(idx, (name, email, provider, host, color))| Account {
            id: AccountId::new(format!("sample-notif-{idx}")),
            provider: *provider,
            email: (*email).into(),
            display_name: Some((*name).into()),
            color: *color,
            imap: host.map(|h| ImapSettings {
                imap: Endpoint::new(h, 993, Security::Tls),
                smtp: Endpoint::new(h.replace("imap.", "smtp."), 465, Security::Tls),
                username: (*email).into(),
            }),
            aliases: vec![],
            parent: None,
            send_mode: pm_core::SendMode::Unknown,
        })
        .collect()
}

/// Handles `mailto:` URLs (RFC 6068), `penmail://message/<id>` deep links,
/// `penmail://billing/refresh`, and the sign-in callback (`penmail://auth/callback?…`, staging
/// `penmail-dev://`), delivered by Rune's `kAEGetURL` Apple Event handler.
fn on_open_url(s: &mut AppState, url: &str, tx: &mut Tx) {
    if let Some(draft) = macos::services::parse_mailto(url) {
        s.open_mailto(&draft);
        return;
    }
    let scheme = pm_cloud::Flavor::current().url_scheme();
    if let Some(msg_id) = macos::services::parse_message_link(url, scheme) {
        s.settings = None;
        s.phase = Phase::Inbox;
        s.select_message_id(&msg_id);
        return;
    }
    if macos::services::is_billing_refresh_link(url, scheme) {
        s.on_billing_refresh_link(tx);
        return;
    }
    let Some(attempt) = s.sign_in.clone() else { return };
    if !url.starts_with(&format!("{scheme}://auth/callback")) {
        return;
    }
    let seq = s.sign_in_seq;
    if seq == 0 {
        return;
    }
    s.sign_in_received = true;
    s.sign_in_abandoned = false;
    s.sign_in_focus_returned_at = None;
    worker::finish_sign_in(seq, attempt, url.to_owned());
}

fn on_key(s: &mut AppState, ev: &rune::KeyEvent, tx: &mut Tx) -> bool {
    if ui::context_menu::handle_key(s, ev, tx) {
        return true;
    }
    keys::handle(s, ev, tx)
}

static MAIN_HANDLE: std::sync::OnceLock<rune::AppHandle<AppState>> = std::sync::OnceLock::new();

/// Autosave: a changed draft is written at most every two seconds.
const AUTOSAVE: std::time::Duration = std::time::Duration::from_secs(2);

fn poll(s: &mut AppState, now: f64, tx: &mut Tx) -> bool {
    let mut changed = false;
    // Live search: run the field's query when it changes.
    let typed = s.search.text.trim();
    let current = match &s.folder {
        state::Folder::Search(q) => q.as_str(),
        _ => "",
    };
    if typed != current {
        s.run_search();
        changed = true;
    }
    if s.poll_search_results() {
        changed = true;
    }
    // The undo countdown ticks once a second while a send is pending.
    if let Some(p) = &s.pending {
        let left = p.send_at - s.now_secs();
        if left < -30 {
            // The outbox never reported back (it's offline, say): stop counting.
            s.pending = None;
        } else {
            tx.wake_after_key(rune::WakeKey::new(1), std::time::Duration::from_millis(250));
        }
        changed = true;
    }
    if ui::compose::sync_autocomplete(s) {
        changed = true;
    }
    if s.compose.as_ref().is_some_and(compose::Compose::dirty) {
        let last = s.compose.as_ref().and_then(|c| c.saved_at).unwrap_or(0);
        if s.now_secs() - last >= AUTOSAVE.as_secs() as i64 {
            s.save_draft();
            changed = true;
        } else {
            tx.wake_after_key(rune::WakeKey::new(2), AUTOSAVE);
        }
    }
    changed |= ui::toast::expire(s, tx);
    changed |= s.tick_bulk_job(tx);
    changed |= motion::play_haptics(&mut s.fx, tx);
    changed |= motion::expire_copied(s, tx);
    changed |= onboarding::poll(s, now, tx);
    changed |= macos::drag::poll_auto_expand(s, tx);
    sync_macos_chrome(s);
    changed |= s.tick_system(now, tx);
    changed |= s.tick_plan_refresh(now, tx);
    changed |= ui::add_account::poll(s, now, tx);
    changed |= reader_state::poll_reader_scroll(s, tx);
    changed | poll_reader(s, tx)
}

fn sync_macos_chrome(s: &mut AppState) {
    let has_err = !s.sync_errors.is_empty();
    let needs_reply = s.needs_reply_count();
    let badge = macos::dock::compute(s.macos.notify.dock_badge_mode, Some(needs_reply), s.unread, has_err);
    let badge_label = badge.label();
    if s.macos.last_dock_badge.as_ref() != Some(&badge_label) {
        s.macos.last_dock_badge = Some(badge_label);
        macos::dock::apply(badge);
    }
    macos::tray::update_title(s, needs_reply, has_err);
    let pairing_watch = !s.sample
        && (s.settings.as_ref().is_some_and(|st| st.section == settings::Section::Devices)
            || s.approval.is_some()
            || matches!(s.vault, encryption::Vault::Unlock(_)));
    worker::set_pairing_watch_active(pairing_watch);
    if let Some(handle) = MAIN_HANDLE.get() {
        macos::menus::sync_menus(handle, s);
    }
}

#[cfg(target_os = "macos")]
static MAIN_WINDOW: std::sync::OnceLock<std::sync::Mutex<Option<rune::WindowHandle>>> = std::sync::OnceLock::new();

static LAUNCH_BOOT: std::sync::OnceLock<(rune::time::Instant, std::time::Duration)> = std::sync::OnceLock::new();
static MARKS_PRINTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static INBOX_FRAME_DRAWN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static INBOX_ROWS_DRAWN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static FIRST_SNAPSHOT_APPLIED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static WELCOME_FRAME_DRAWN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub(crate) fn note_first_snapshot_applied() {
    FIRST_SNAPSHOT_APPLIED.store(true, std::sync::atomic::Ordering::Release);
}

fn launch_marks_enabled() -> bool {
    std::env::var("PENMAIL_LAUNCH_MARKS").is_ok_and(|v| v == "1" || v.eq_ignore_ascii_case("true"))
}

/// Formats `rune::marks::marks()` anchored to `process_age` captured at `boot_at` (start of `main`).
pub(crate) fn format_launch_marks(
    boot_at: rune::time::Instant,
    process_age: std::time::Duration,
    marks: &[(&str, rune::time::Instant)],
    metrics: &[(&str, u64)],
    notes: &[(&str, &str)],
    reader_attached: bool,
) -> String {
    use std::fmt::Write;
    let since_start_ms = |at: rune::time::Instant| -> f64 {
        let d = if at >= boot_at {
            process_age + at.saturating_duration_since(boot_at)
        } else {
            process_age.saturating_sub(boot_at.saturating_duration_since(at))
        };
        d.as_secs_f64() * 1000.0
    };
    let mut out = String::new();
    let _ = writeln!(out, "[launch-marks] process_age={:.1}ms reader_attached={reader_attached}", process_age.as_secs_f64() * 1000.0);
    let mut prev_ms = 0.0_f64;
    for &(name, at) in marks {
        let ms = since_start_ms(at);
        let delta = if prev_ms == 0.0 { 0.0 } else { (ms - prev_ms).max(0.0) };
        prev_ms = ms;
        let _ = writeln!(out, "launch-mark {name:<26} {ms:>7.1}ms (+{delta:.1}ms)");
    }
    if !metrics.is_empty() {
        let joined: Vec<String> = metrics.iter().map(|(k, v)| format!("{k}={v}")).collect();
        let _ = writeln!(out, "[launch-metrics] {}", joined.join(" "));
    }
    if !notes.is_empty() {
        let joined: Vec<String> = notes.iter().map(|(k, v)| format!("{k}={v}")).collect();
        let _ = writeln!(out, "[launch-notes] {}", joined.join(" "));
    }
    out
}

fn dump_launch_marks_once() {
    if !launch_marks_enabled() || MARKS_PRINTED.swap(true, std::sync::atomic::Ordering::AcqRel) {
        return;
    }
    let Some(&(boot_at, age)) = LAUNCH_BOOT.get() else { return };
    let marks = rune::marks::marks();
    let metrics = rune::marks::metrics();
    let notes = rune::marks::notes();
    #[cfg(target_os = "macos")]
    let reader_attached = pm_render::reader::is_attached();
    #[cfg(not(target_os = "macos"))]
    let reader_attached = false;
    let text = format_launch_marks(boot_at, age, &marks, &metrics, &notes, reader_attached);
    eprint!("{text}");
}

fn spawn_launch_marks_reporter() {
    if !launch_marks_enabled() {
        return;
    }
    std::thread::spawn(|| {
        let start = std::time::Instant::now();
        let mut target_seen_at: Option<std::time::Instant> = None;
        while start.elapsed() < std::time::Duration::from_millis(1200) {
            if MARKS_PRINTED.load(std::sync::atomic::Ordering::Acquire) {
                return;
            }
            let have_target = INBOX_ROWS_DRAWN.load(std::sync::atomic::Ordering::Acquire)
                || (INBOX_FRAME_DRAWN.load(std::sync::atomic::Ordering::Acquire)
                    && FIRST_SNAPSHOT_APPLIED.load(std::sync::atomic::Ordering::Acquire))
                || WELCOME_FRAME_DRAWN.load(std::sync::atomic::Ordering::Acquire);
            if have_target {
                let seen = *target_seen_at.get_or_insert_with(std::time::Instant::now);
                let has_display = rune::marks::marks().iter().any(|(n, _)| *n == "frame.first.on_display");
                if (has_display && seen.elapsed() >= std::time::Duration::from_millis(120))
                    || seen.elapsed() >= std::time::Duration::from_millis(250)
                {
                    break;
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        dump_launch_marks_once();
    });
}

#[cfg(target_os = "macos")]
fn reader_theme(dark: bool) -> pm_render::Theme {
    if dark { pm_render::Theme::Dark } else { pm_render::Theme::Light }
}

#[cfg(target_os = "macos")]
fn ensure_reader_attached() -> bool {
    if pm_render::reader::is_attached() {
        return true;
    }
    let win = MAIN_WINDOW.get().and_then(|m| m.lock().ok()).and_then(|g| g.clone());
    let Some(w) = win else { return false };
    let _ = w.with_raw_handle(|h| {
        if let rune::raw_window_handle::RawWindowHandle::AppKit(a) = h.as_raw() {
            rune::marks::mark("penmail.reader.attach");
            pm_render::reader::attach(a.ns_view.as_ptr());
        }
    });
    pm_render::reader::is_attached()
}

fn poll_reader(s: &mut AppState, tx: &mut Tx) -> bool {
    #[cfg(target_os = "macos")]
    {
        // Lazily create and attach WKWebView on the first HTML message actually shown so launch
        // and plain-text reading spawn zero WebKit WebContent helper processes.
        let want = if reader_state::reader_webview_should_show(s) { s.body.id.clone() } else { None };
        let theme = reader_theme(s.is_dark());
        pm_render::reader::set_theme(theme);
        if want.is_none() {
            if pm_render::reader::is_attached() {
                pm_render::reader::set_visible(false);
                let f = pm_render::reader::has_focus();
                if f != s.reader_focused {
                    s.reader_focused = f;
                    return true;
                }
            } else if s.reader_focused {
                s.reader_focused = false;
                return true;
            }
            return false;
        }
        let freshly_attached = !pm_render::reader::is_attached();
        if freshly_attached {
            // Let the first inbox frame with rows paint before paying for WKWebView creation, so
            // inbox rows appear immediately and `reader-slot` coordinates are already known on attach.
            let rows_ready = INBOX_ROWS_DRAWN.load(std::sync::atomic::Ordering::Acquire)
                || (s.items.is_empty() && INBOX_FRAME_DRAWN.load(std::sync::atomic::Ordering::Acquire));
            if !rows_ready {
                tx.wake_after_key(rune::WakeKey::new(50), std::time::Duration::from_millis(1));
                return false;
            }
            if !ensure_reader_attached() {
                return false;
            }
        }
        let allow_remote = s.remote_images_allowed();
        pm_render::reader::set_visible(true);
        if freshly_attached || s.shown != want || s.shown_theme != Some(theme) || s.reader.shown_allow_remote != allow_remote {
            if s.shown != want {
                s.reader.html_content_height = None;
            }
            if let Some(html) = &s.body.html {
                pm_render::reader::load_body_with_remote_images(html, theme, allow_remote);
            }
            s.shown = want;
            s.shown_theme = Some(theme);
            s.reader.shown_allow_remote = allow_remote;
        }
        let f = pm_render::reader::has_focus();
        if f != s.reader_focused {
            s.reader_focused = f;
            return true;
        }
    }
    let _ = (s, tx);
    false
}

/// `penmail --keychain-selftest`: writes, reads back and deletes one synchronizable (iCloud
/// Keychain) item in the team access group, then one device item, and exits. Proves a signed
/// bundle carries a working `keychain-access-groups` entitlement (see `scripts/bundle.sh`).
fn keychain_selftest() -> std::process::ExitCode {
    use pm_crypto::keychain::{self, Scope};
    let secrets = keychain::system();
    let service = "ai.pentelic.penmail.selftest";
    let mut ok = true;
    for scope in [Scope::Synced, Scope::Device] {
        let value = pm_crypto::random_token(16).unwrap_or_default();
        let res = secrets
            .set(service, "selftest", value.as_bytes(), scope)
            .and_then(|()| secrets.get(service, "selftest", scope))
            .and_then(|got| {
                secrets.delete(service, "selftest", scope)?;
                Ok(got.as_deref().map(Vec::as_slice) == Some(value.as_bytes()))
            });
        match res {
            Ok(true) => println!("{scope:?}: write, read back and delete ok"),
            Ok(false) => {
                ok = false;
                println!("{scope:?}: read back a different value");
            }
            Err(e) => {
                ok = false;
                println!("{scope:?}: {e}");
            }
        }
    }
    if ok { std::process::ExitCode::SUCCESS } else { std::process::ExitCode::FAILURE }
}

/// Debug builds: `penmail --dump-store KEYFILE` prints each mailbox's sync state and coverage
/// from `PENMAIL_DATA_DIR`, opened with the 32-byte store key in KEYFILE (live test runs write it
/// with `PENMAIL_STORE_KEY_OUT`). For checking live runs against the local test servers.
fn dump_store(keyfile: &str) -> std::process::ExitCode {
    let Ok(bytes) = std::fs::read(keyfile) else { return std::process::ExitCode::FAILURE };
    let Ok(key) = <[u8; 32]>::try_from(bytes.as_slice()) else { return std::process::ExitCode::FAILURE };
    let dir = worker::data_dir(pm_cloud::Flavor::current());
    let Ok(store) = pm_store::Store::open(&dir, pm_store::StoreKey::from_bytes(key)) else { return std::process::ExitCode::FAILURE };
    for a in store.accounts().unwrap_or_default() {
        for m in store.mailboxes(&a.id).unwrap_or_default() {
            let st = store.sync_state(&m.id).unwrap_or_default();
            let c = store.coverage(&m.id).unwrap_or_default();
            println!(
                "{} {:<8} stored={} server={:?} complete={} unread={} uidnext={:?} modseq={:?}",
                a.email, m.remote_name, c.stored, c.server, c.complete, m.unread, st.uid_next, st.highest_modseq
            );
        }
    }
    for (key, _, until) in store.snoozes().unwrap_or_default() {
        println!("snoozed {key} until {until}");
    }
    if let Ok(q) = std::env::var("PENMAIL_DUMP_QUERY") {
        let hits = store.search_query(&pm_store::query::parse(&q), 50).unwrap_or_default();
        println!("search {q:?}: {} hit(s)", hits.len());
        for h in hits {
            println!("  {} | {}", h.meta.from.map(|f| f.email).unwrap_or_default(), h.meta.subject);
        }
    }
    std::process::ExitCode::SUCCESS
}

fn main() -> std::process::ExitCode {
    let boot_at = rune::time::now();
    let boot_age = rune::process_age().unwrap_or_default();
    let _ = LAUNCH_BOOT.set((boot_at, boot_age));
    rune::marks::mark("penmail.main");
    if std::env::args().any(|a| a == "--keychain-selftest") {
        return keychain_selftest();
    }
    if cfg!(debug_assertions)
        && let Some(k) = std::env::args().skip_while(|a| a != "--dump-store").nth(1)
    {
        return dump_store(&k);
    }
    #[cfg(target_os = "macos")]
    rune::prewarm_gpu();
    let spec = AppSpec {
        fonts: theme::FONTS,
        families: theme::FAMILIES,
        min_size: Some((1080.0, 640.0)),
        setup: Some(|s: &mut AppState, waker| {
            s.search_latest.set_waker(waker);
        }),
        poll: Some(poll),
        on_key: Some(on_key),
        scenes: scenes(),
        ..AppSpec::new("Penmail", (1440.0, 900.0), AppState::new, ui::view)
    };
    let mut app = App::new(spec)
        .chrome(rune::Chrome { full_size_content: true, traffic_lights: Some((16.0, 13.0)), drag_regions: true })
        .unfocused_fps(4.0)
        .on_focus(|s, focused, _| {
            s.window_active = focused;
        })
        .standard_menus()
        .keep_running()
        .on_focus(|_, focused, _| worker::set_focus(focused))
        .on_power(|_, ev, _| worker::power(ev))
        .on_close(|s, tx| {
            if !s.macos.notify.keep_menu_bar_running {
                s.search_latest.cancel();
                tx.quit();
            }
        })
        .global_shortcut("cmd+shift+m", |s, _| macos::tray::toggle_popover_from_state(s))
        .on_open_url(on_open_url);
    if let Some(appearance) = theme::cli_appearance() {
        app = app.color_scheme(appearance.color_scheme());
    }
    for item in macos::menus::build_app_menus(&keys::Keymap::default(), &macos::menus::MenuSignature::default()) {
        app = app.menu_item(item);
    }
    // `--scene NAME` in a debug build opens a live window on sample data (e.g. to check a native
    // dialog): no sync worker, no Keychain, no network.
    let sample_scene = cfg!(debug_assertions) && std::env::args().any(|a| a == "--scene");
    let handle_ready = app.handle();
    let _ = MAIN_HANDLE.set(handle_ready.clone());
    if !rune::is_headless() {
        app = app.on_ready(move |_| {
            rune::marks::mark("penmail.ready");
            // Kick off the worker first so local store reads run off-thread in parallel with
            // AppKit tray, notifications, and updater installation on the main thread.
            if !sample_scene {
                worker::start(handle_ready.clone());
            }
            macos::notify::install(handle_ready.clone());
            macos::services::install_services_provider(handle_ready.clone());
            macos::tray::start(handle_ready.clone());
            #[cfg(target_os = "macos")]
            {
                let h_ctx = handle_ready.clone();
                pm_render::reader::install_context_menu_handler(move |action| {
                    h_ctx.update(move |s, tx| macos::menus::handle_reader_menu_action(s, action, tx));
                });
                let height_handle = handle_ready.clone();
                pm_render::reader::install_content_height_handler(move |h| {
                    height_handle.update(move |s: &mut AppState, _| {
                        if s.body.html.is_some() {
                            let clamped = h.clamp(reader_state::HTML_SLOT_MIN_H, reader_state::HTML_SLOT_MAX_H);
                            if s.reader.html_content_height.is_none_or(|prev| (prev - clamped).abs() >= 1.0) {
                                s.reader.html_content_height = Some(clamped);
                                if s.reader.reanchor_on_html_height && !s.reader.user_scrolled.load(std::sync::atomic::Ordering::Relaxed) {
                                    s.reader.reanchor_on_html_height = false;
                                    if let Some(id) = s.body.id.clone() {
                                        s.reader.pending_scroll = Some(reader_state::ReaderScrollTarget::LandOnOpen { msg_id: id });
                                    }
                                }
                            }
                        }
                    });
                });
                let key_handle = handle_ready.clone();
                pm_render::reader::install_key_monitor(move |_| {
                    key_handle.update(|s: &mut AppState, tx: &mut Tx| {
                        s.reader_focused = false;
                        if let Some(it) = s.selected_item() {
                            tx.focus(it.meta.id.to_string(), true);
                        }
                    });
                });
                if !sample_scene {
                    updater::start();
                }
            }
            spawn_launch_marks_reporter();
        });
    }
    #[cfg(target_os = "macos")]
    {
        app = app
            .on_window(|w| {
                macos::dock::set_window(Some(w.clone()));
                if let Ok(mut slot) = MAIN_WINDOW.get_or_init(|| std::sync::Mutex::new(None)).lock() {
                    *slot = Some(w.clone());
                }
            })
            .on_window_released(|_| {
                macos::dock::set_window(None);
                if let Some(slot) = MAIN_WINDOW.get()
                    && let Ok(mut guard) = slot.lock()
                {
                    *guard = None;
                }
                pm_render::reader::detach();
                macos::quicklook::cleanup_temp();
            })
            .on_frame_drawn(|rt| {
                match rt.state.phase {
                    Phase::Inbox => {
                        if !INBOX_FRAME_DRAWN.swap(true, std::sync::atomic::Ordering::AcqRel) {
                            rune::marks::mark("penmail.inbox.frame");
                        }
                        if !rt.state.items.is_empty() && !INBOX_ROWS_DRAWN.swap(true, std::sync::atomic::Ordering::AcqRel) {
                            rune::marks::mark("penmail.inbox.rows");
                        }
                    }
                    Phase::Welcome => {
                        if !WELCOME_FRAME_DRAWN.swap(true, std::sync::atomic::Ordering::AcqRel) {
                            rune::marks::mark("penmail.welcome.frame");
                        }
                    }
                    Phase::Loading | Phase::Waiting => {}
                }
                pm_render::reader::set_theme(reader_theme(rt.state.effective_dark(rt.env.system_dark)));
                let z = rt.zoom();
                pm_render::reader::set_zoom(z);
                let clip = reader_state::compute_reader_clip(|k| rt.presented(k)).map(|v| v * z);
                match rt.presented("reader-slot") {
                    Some((r, _)) => pm_render::reader::set_frame(r.map(|v| v * z), clip),
                    None => pm_render::reader::set_frame([0.0; 4], [0.0; 4]),
                }
            });
    }
    app.run();
    dump_launch_marks_once();
    std::process::ExitCode::SUCCESS
}

#[cfg(test)]
mod sync_tests;
#[cfg(test)]
mod tests;
