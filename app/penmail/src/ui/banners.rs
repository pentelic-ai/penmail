//! Inline system banners, error & recovery cards (`states-03`, `states-04`, `states-05`,
//! `compose-06`), reconnect flows (Graph PKCE, IMAP password, Resend API key), and certificate
//! inspector sheet.

use pm_core::{Account, AccountId, Draft, ProviderKind};
use pm_sync::disk::{DiskStatus, format_bytes};
use rune::{El, Key, KeyEvent, ScrollSpec, Tx, col, el, icon, row, text};

use crate::icons;
use crate::motion::{self, Enter};
use crate::state::{AppState, Folder, ProviderChoice};
use crate::system::{
    AuthIssue, BounceCard, OversizeWarning, RateLimitIssue, SendFailureCard, SystemState, TRANSIENT_SEND_RETRY_MSG, TlsIssue,
    UnreachableInfo, ago_short, provider_short_name,
};
use crate::theme::{Ink, LABEL, mono, sans, size, srgb_mix};
use crate::ui::parts::{
    self, Banner, BannerLayout, BannerTone, ProgressSize, ProviderBadgeSize, Size, Spin, Tone, account_dot, avatar, banner, button,
    button_loading, field, icon_button, label, progress, provider_badge, provider_kind_badge, spinner,
};

// ───────────────────────────── shared atoms ─────────────────────────────

/// Inline amber pulsing badge (`.q-badge` in `states-03`): `• queued` or `• queued · sends when online`.
pub fn queued_badge(i: &Ink, key: &str, label_text: &str) -> El {
    row()
        .key(key)
        .h(17.0)
        .px(6.0)
        .gap(5.0)
        .center_y()
        .fill(srgb_mix(i.bg, i.warning, 0.12))
        .border(1.0, srgb_mix(i.border, i.warning, 0.42))
        .child(motion::looped(el().size(5.0, 5.0).radius(2.5).fill(i.warning), motion::PULSE_QUEUE))
        .child(text(label_text).font(mono(size::XS)).color(i.warning))
}

/// Recessed dark monospace diagnostic/meter well inside error cards (`.meta-box` in `states-05`).
pub fn meta_box(i: &Ink, lines: Vec<El>) -> El {
    let mut c = col().w_full().py(8.0).px(10.0).gap(6.0).fill(i.bg).border(1.0, i.border);
    for line in lines {
        c = c.child(line);
    }
    c
}

/// Key-value row inside [`meta_box`] (`.meta-line`).
fn meta_kv(i: &Ink, k: &str, v: El) -> El {
    row().w_full().gap(8.0).items_start().child(label(k, i.muted).w(76.0)).child(v)
}

/// Compact key-value row for narrow list-pane error cards (`compact == true`).
fn meta_kv_compact(i: &Ink, k: &str, v: El) -> El {
    row().w_full().gap(6.0).items_start().child(label(k, i.muted).w(56.0)).child(v)
}

/// Small 24x24 dismiss `×` button for dismissible `StBanner` variants.
fn close_btn(i: &Ink, key: &str) -> El {
    row()
        .key(key)
        .role("button")
        .label("Dismiss")
        .help("Dismiss")
        .focusable(true)
        .size(24.0, 24.0)
        .center()
        .hover_fill(i.hover)
        .child(icon(&icons::CLOSE, 14.0).color(i.muted))
}

/// Provider badge that also supports Fastmail distinctly when the host/email says Fastmail.
fn account_provider_badge(i: &Ink, kind: ProviderKind, hint: &str) -> El {
    if kind == ProviderKind::Imap && hint.to_ascii_lowercase().contains("fastmail") {
        provider_badge(i, ProviderChoice::Fastmail, ProviderBadgeSize::Sm)
    } else if kind == ProviderKind::Imap && (hint.contains("me.com") || hint.contains("icloud")) {
        provider_badge(i, ProviderChoice::ICloud, ProviderBadgeSize::Sm)
    } else {
        provider_kind_badge(i, kind, ProviderBadgeSize::Sm)
    }
}

// ───────────────────────────── states-03 offline UI ─────────────────────────────

/// Queued or failed outgoing reply card (`states-03` `.queued-card` / `Folder::Outbox`, `qin`).
pub fn queued_reply_card(s: &AppState, i: &Ink, draft: &Draft, initials: &str, queued_time: &str) -> El {
    let id_edit = draft.id.clone();
    let id_cancel = draft.id.clone();
    let body_text = draft.body.trim();
    let body_preview = if body_text.is_empty() { "(empty reply)".to_owned() } else { body_text.to_owned() };
    let failed = draft.state == pm_core::DraftState::Failed;
    let retrying = SystemState::is_draft_retrying(draft);
    let status_badge = if failed {
        row()
            .key("failed-card-badge")
            .h(17.0)
            .px(6.0)
            .gap(5.0)
            .center_y()
            .fill(srgb_mix(i.bg, i.danger, 0.12))
            .border(1.0, srgb_mix(i.border, i.danger, 0.45))
            .child(el().size(5.0, 5.0).radius(2.5).fill(i.danger))
            .child(text("failed · retry paused").font(mono(size::XS)).color(i.danger))
    } else if retrying {
        queued_badge(i, "queued-card-badge", "retrying")
    } else {
        queued_badge(i, "queued-card-badge", "queued · sends when online")
    };
    let foot_note = if failed {
        format!("failed {queued_time} · update credentials to retry")
    } else if retrying {
        draft.error.clone().unwrap_or_else(|| TRANSIENT_SEND_RETRY_MSG.to_owned())
    } else {
        format!("queued {queued_time} · retry automatic")
    };
    let rule_color = if failed { i.danger } else { i.warning };
    let header = row()
        .w_full()
        .gap(10.0)
        .center_y()
        .child(avatar(i, initials, 24.0))
        .child(text("You").font(sans(size::SM, 500.0)).color(i.ink))
        .child(text(format!("as {}", draft.from.email)).font(mono(size::XS)).color(i.muted).truncate())
        .child(el().grow(1.0))
        .child(status_badge);
    let footer = row()
        .w_full()
        .mt(14.0)
        .gap(8.0)
        .center_y()
        .child(
            button(i, "queued-edit-reply", "Edit reply", None, Tone::Ghost, Size::Sm)
                .on_press(move |s: &mut AppState| s.edit_outbox_draft(&id_edit)),
        )
        .child(
            button(i, "queued-cancel-send", "Cancel send", None, Tone::Quiet, Size::Sm)
                .on_press(move |s: &mut AppState| s.cancel_outbox_draft(&id_cancel)),
        )
        .child(el().grow(1.0).min_w(0.0))
        .child(text(foot_note).font(mono(size::XS)).color(if retrying { i.warning } else { i.muted }).truncate());
    let _ = s;
    col()
        .key(format!("queued-card-{}", draft.id))
        .role("status")
        .label(if failed {
            "Failed reply saved in Outbox"
        } else if retrying {
            "Reply retrying after server connection issue"
        } else {
            "Queued reply waiting to send when online"
        })
        .w_full()
        .mt(16.0)
        .py(16.0)
        .px(18.0)
        .fill(srgb_mix(i.bg, rule_color, 0.05))
        .border(1.0, i.border)
        .child(el().pin(Some(0.0), Some(0.0), None, Some(0.0)).w(2.0).fill(rule_color))
        .child(header)
        .child(text(body_preview).font(sans(size::MD, 400.0).lh(21.0)).color(i.emphasis).wrap().mt(12.0))
        .child(footer)
        .enter(motion::rise(6.0), motion::BANNER_IN)
}

/// Floating bottom toast over the reading pane when a reply is queued offline (`states-03`).
pub fn offline_toast(s: &AppState, i: &Ink) -> Option<El> {
    let msg = s.sys.offline_toast.as_ref()?;
    let body = row()
        .key("offline-toast")
        .role("status")
        .label(msg.clone())
        .h(40.0)
        .max_w(680.0)
        .shrink()
        .min_w(0.0)
        .pl(16.0)
        .pr(12.0)
        .gap(16.0)
        .center_y()
        .fill(i.subtle)
        .border(1.0, i.border_strong)
        .shadow(12.0, 32.0, i.shadow)
        .child(text(msg.clone()).font(sans(size::SM, 400.0)).color(i.emphasis).truncate())
        .child(
            row()
                .key("offline-toast-outbox")
                .role("button")
                .label("View outbox")
                .focusable(true)
                .h(24.0)
                .px(6.0)
                .shrink_by(0.0)
                .center_y()
                .hover_fill(i.hover)
                .on_press(|s: &mut AppState| {
                    s.sys.offline_toast = None;
                    s.set_folder(Folder::Outbox);
                })
                .child(text("View outbox").font(sans(size::SM, 500.0)).color(i.accent)),
        )
        .enter(motion::rise(8.0), motion::PANE);
    Some(el().key("offline-toast-wrap").pin(Some(24.0), None, Some(24.0), Some(18.0)).child(row().w_full().justify_center().child(body)))
}

// ───────────────────────────── states-04 auth-expired banner ─────────────────────────────

/// Dismissible inline re-auth banner placed across the top of the message list (`states-04`, `bnrin`).
pub fn auth_expired_banner(s: &AppState, i: &Ink, issue: &AuthIssue) -> El {
    let ago = ago_short(s.now_secs() - issue.since);
    let title = format!("{} stopped syncing {ago}", issue.provider_name);
    let aid_reauth = issue.account.clone();
    let aid_pause = issue.account.clone();
    let aid_dismiss = issue.account.clone();
    let well = row()
        .gap(8.0)
        .py(3.0)
        .px(8.0)
        .center_y()
        .fill(i.bg)
        .border(1.0, i.border)
        .child(account_provider_badge(i, issue.provider, &issue.email))
        .child(account_dot(issue.color, 6.0))
        .child(text(issue.email.clone()).font(mono(size::XS)).color(i.emphasis).truncate());
    banner(
        i,
        Banner {
            key: "auth-expired-banner",
            tone: BannerTone::Warning,
            layout: BannerLayout::Banner,
            icon: &icons::ALERT_TRIANGLE,
            title: &title,
            code: None,
            detail: Some(&issue.detail),
            extra: Some(row().w_full().child(well)),
            actions: vec![
                button(i, "auth-reconnect", "Reconnect", None, Tone::Ink, Size::Sm)
                    .on_press(move |s: &mut AppState| s.open_reauth(&aid_reauth)),
                button(i, "auth-pause", "Pause account", None, Tone::Quiet, Size::Sm)
                    .on_press(move |s: &mut AppState| s.pause_account(&aid_pause)),
            ],
            dismiss: Some(close_btn(i, "auth-dismiss").on_press(move |s: &mut AppState| s.dismiss_auth_banner(&aid_dismiss))),
        },
    )
    .enter(motion::rise(-6.0), motion::BANNER_IN)
}

/// Dismissible per-account unreachable banner (`Package X`), shown only after 3 consecutive
/// failures over 2+ minutes while the Mac itself remains online.
pub fn account_unreachable_banner(s: &AppState, i: &Ink, account: &Account, info: &UnreachableInfo) -> El {
    let now = s.now_secs();
    let ago = ago_short(now - info.since);
    let title = format!("{} can't connect", account.email);
    let detail = format!("Can't reach {} · {}. Other mailboxes keep syncing.", info.host, info.retry_phrase(now));
    let aid_retry = account.id.clone();
    let aid_dismiss = account.id.clone();
    let well = row()
        .gap(8.0)
        .py(3.0)
        .px(8.0)
        .center_y()
        .fill(i.bg)
        .border(1.0, i.border)
        .child(account_provider_badge(i, account.provider, &account.email))
        .child(account_dot(account.color, 6.0))
        .child(text(format!("{} · {ago}", info.host)).font(mono(size::XS)).color(i.emphasis).truncate());
    banner(
        i,
        Banner {
            key: "account-unreachable-banner",
            tone: BannerTone::Warning,
            layout: BannerLayout::Banner,
            icon: &icons::ALERT_TRIANGLE,
            title: &title,
            code: None,
            detail: Some(&detail),
            extra: Some(row().w_full().child(well)),
            actions: vec![
                button(i, "unreachable-retry", "Retry", None, Tone::Ink, Size::Sm)
                    .help(format!("Retry connecting to {}", info.host))
                    .on_press(move |s: &mut AppState| s.retry_unreachable_account(&aid_retry)),
            ],
            dismiss: Some(close_btn(i, "unreachable-dismiss").on_press(move |s: &mut AppState| s.dismiss_unreachable_banner(&aid_dismiss))),
        },
    )
    .enter(motion::rise(-6.0), motion::BANNER_IN)
}

/// Non-auth warning banner for a shared mailbox (`NoAccess`, `NotFound`, `Consent`).
/// Never opens the parent's reconnect sheet.
pub fn shared_warning_banner(s: &AppState, i: &Ink, w: &crate::shared::SharedWarning) -> El {
    let aid_dismiss = w.account.clone();
    let aid_detail = w.account.clone();
    let pid = w.parent.clone();
    let tenant = s.shared.parents.get(&w.parent).and_then(|m| m.tenant.clone());
    let well = row()
        .gap(8.0)
        .py(3.0)
        .px(8.0)
        .center_y()
        .fill(i.bg)
        .border(1.0, i.border)
        .child(account_dot(w.color, 6.0))
        .child(text(w.email.clone()).font(mono(size::XS)).color(i.emphasis).truncate());

    let (tone, ic, title, detail, actions): (BannerTone, &'static rune::Icon, String, String, Vec<El>) = match w.kind {
        crate::shared::SharedWarningKind::NoAccess => (
            BannerTone::Warning,
            &icons::ALERT_TRIANGLE,
            format!("No access to {}", w.email),
            format!("Ask your admin for Full Access. {} keeps syncing.", w.parent_email),
            vec![button(i, "shared-warn-details", "Account details", None, Tone::Ghost, Size::Sm).on_press(move |s: &mut AppState| {
                s.open_settings(crate::settings::Section::AccountDetail);
                if let Some(st) = &mut s.settings {
                    st.detail_account = Some(aid_detail.clone());
                }
            })],
        ),
        crate::shared::SharedWarningKind::NotFound => (
            BannerTone::Danger,
            &icons::ALERT,
            format!("Mailbox not found: {}", w.email),
            format!("No Exchange Online mailbox with that address. {} keeps syncing.", w.parent_email),
            vec![button(i, "shared-warn-remove", "Remove", None, Tone::Danger, Size::Sm).on_press(move |s: &mut AppState| {
                s.open_settings(crate::settings::Section::AccountDetail);
                if let Some(st) = &mut s.settings {
                    st.detail_account = Some(aid_detail.clone());
                    st.confirm_remove_account = Some(aid_detail.clone());
                }
            })],
        ),
        crate::shared::SharedWarningKind::Consent { admin: true } => {
            let admin_url = pm_sync::graph::oauth::admin_consent_url(tenant.as_deref());
            (
                BannerTone::Warning,
                &icons::ALERT_TRIANGLE,
                "Shared mailboxes need admin approval".to_owned(),
                format!("Your organisation needs an admin to approve Penmail for shared mailboxes. {} keeps syncing.", w.parent_email),
                vec![
                    button(i, "shared-warn-copy-admin", "Copy admin link", None, Tone::Ink, Size::Sm).on_press_tx(
                        move |s: &mut AppState, tx: &mut rune::Tx| {
                            tx.copy(admin_url.clone());
                            s.notice = Some(("Copied admin approval link".into(), false));
                        },
                    ),
                    button(i, "shared-warn-open-parent", "Settings", None, Tone::Ghost, Size::Sm).on_press(move |s: &mut AppState| {
                        s.open_settings(crate::settings::Section::AccountDetail);
                        if let Some(st) = &mut s.settings {
                            st.detail_account = Some(pid.clone());
                        }
                    }),
                ],
            )
        }
        crate::shared::SharedWarningKind::Consent { admin: false } => {
            let consent = s.shared.parent_meta(&w.parent).consent;
            match consent {
                crate::shared::SharedConsentState::Waiting { received, abandoned, .. } => {
                    let cancel_pid = pid.clone();
                    let restart_pid = pid.clone();
                    let detail_msg = if received {
                        format!("Finishing sign-in with Microsoft... {} keeps syncing.", w.parent_email)
                    } else if abandoned {
                        "Still signing in? If you closed the browser, cancel or open Microsoft again.".to_owned()
                    } else {
                        format!("Waiting for Microsoft sign-in in your browser... {} keeps syncing.", w.parent_email)
                    };
                    let mut btns = Vec::new();
                    if !received {
                        btns.push(
                            button(i, "shared-warn-open-again", "Open again", None, Tone::Ink, Size::Sm)
                                .on_press_tx(move |s: &mut AppState, tx: &mut rune::Tx| s.restart_allow_shared(&restart_pid, tx)),
                        );
                    }
                    btns.push(button(i, "shared-warn-cancel", "Cancel", None, Tone::Ghost, Size::Sm).on_press(move |s: &mut AppState| {
                        s.cancel_allow_shared(&cancel_pid);
                    }));
                    (BannerTone::Warning, &icons::ALERT_TRIANGLE, "Allow access to shared mailboxes".to_owned(), detail_msg, btns)
                }
                _ => (
                    BannerTone::Warning,
                    &icons::ALERT_TRIANGLE,
                    "Allow access to shared mailboxes".to_owned(),
                    format!("Microsoft needs permission again to read shared mailboxes. {} keeps syncing.", w.parent_email),
                    vec![
                        button(i, "shared-warn-allow", "Allow in browser", None, Tone::Ink, Size::Sm)
                            .on_press_tx(move |s: &mut AppState, tx: &mut rune::Tx| s.start_allow_shared(&pid, false, tx)),
                    ],
                ),
            }
        }
    };

    banner(
        i,
        Banner {
            key: "shared-warning-banner",
            tone,
            layout: BannerLayout::Banner,
            icon: ic,
            title: &title,
            code: None,
            detail: Some(&detail),
            extra: Some(row().w_full().child(well)),
            actions,
            dismiss: Some(close_btn(i, "shared-warn-dismiss").on_press(move |s: &mut AppState| {
                if let Some(entry) = s.sys.shared_warnings.iter_mut().find(|x| x.account == aid_dismiss) {
                    entry.dismissed = true;
                }
            })),
        },
    )
    .enter(motion::rise(-6.0), motion::BANNER_IN)
}

/// Banner shown when sending from a shared mailbox returned `ErrorSendAsDenied`.
/// Never falls back silently; the user must explicitly confirm sending from the parent address.
pub fn send_denied_banner(i: &Ink, prompt: &crate::shared::SendDeniedPrompt) -> El {
    let title = format!("You can't send as {}", prompt.shared_email);
    let detail = "Recipients would see your own address, and the copy goes to your Sent Items.";
    let parent_btn = format!("Send from {}", prompt.parent_email);
    banner(
        i,
        Banner {
            key: "send-denied-banner",
            tone: BannerTone::Warning,
            layout: BannerLayout::Banner,
            icon: &icons::ALERT_TRIANGLE,
            title: &title,
            code: Some("SEND DENIED"),
            detail: Some(detail),
            extra: None,
            actions: vec![
                button(i, "send-denied-parent", &parent_btn, None, Tone::Ink, Size::Sm).on_press(AppState::send_denied_use_parent),
                button(i, "send-denied-outbox", "Open in Outbox", None, Tone::Ghost, Size::Sm)
                    .on_press(|s: &mut AppState| s.set_folder(Folder::Outbox)),
            ],
            dismiss: Some(close_btn(i, "send-denied-dismiss").on_press(|s: &mut AppState| s.sys.send_denied = None)),
        },
    )
    .enter(motion::rise(-6.0), motion::BANNER_IN)
}

// ───────────────────────────── states-05 all 6 error cards ─────────────────────────────

/// 01 · Send failed (`SMTP 535`) card: composer footer / Outbox row (`states-05`).
pub fn send_failed_card(i: &Ink, card: &SendFailureCard, board: bool, in_outbox: bool) -> El {
    let aid_reauth = card.account.clone();
    let mut lines = vec![
        meta_kv(
            i,
            "Account",
            row()
                .grow(1.0)
                .min_w(0.0)
                .gap(8.0)
                .center_y()
                .child(account_provider_badge(i, card.provider, &card.server))
                .child(account_dot(card.color, 6.0))
                .child(text(format!("{} · {}", card.email, card.server)).font(mono(size::XS)).color(i.emphasis).truncate()),
        ),
        meta_kv(i, "Response", text(card.response.clone()).font(mono(size::XS)).color(i.muted).grow(1.0).truncate()),
    ];
    if card.show_log && !card.log_lines.is_empty() {
        let mut log_col = col().w_full().mt(4.0).pt(6.0).gap(2.0).border_sides([1.0, 0.0, 0.0, 0.0], i.border);
        for line in &card.log_lines {
            log_col = log_col.child(text(line.clone()).font(mono(size::XS)).color(i.muted).truncate());
        }
        lines.push(log_col);
    }
    let primary_label = if card.auth_error { "Reconnect" } else { "Retry send" };
    let mut btn_primary = button(i, "err-send-primary", primary_label, None, Tone::Ink, Size::Sm);
    let mut btn_outbox = button(i, "err-send-outbox", "Open in Outbox", None, Tone::Ghost, Size::Sm);
    let mut btn_log = button(i, "err-send-log", "SMTP log", None, Tone::Quiet, Size::Sm);
    if !board {
        let auth_error = card.auth_error;
        btn_primary = btn_primary.on_press(move |s: &mut AppState| {
            if auth_error {
                s.open_reauth(&aid_reauth);
            } else {
                s.retry_rate_limited(&aid_reauth);
            }
        });
        btn_outbox = btn_outbox.on_press(|s: &mut AppState| s.set_folder(Folder::Outbox));
        btn_log = btn_log.on_press(|s: &mut AppState| {
            if let Some(f) = s.sys.send_failure.as_mut() {
                f.show_log = !f.show_log;
            }
        });
    }
    let actions = if in_outbox { vec![btn_primary, btn_log] } else { vec![btn_primary, btn_outbox, btn_log] };
    banner(
        i,
        Banner {
            key: "card-send-failed",
            tone: BannerTone::Danger,
            layout: BannerLayout::Card,
            icon: &icons::ALERT,
            title: "Message couldn't be sent",
            code: Some(&card.code),
            detail: Some(&card.detail),
            extra: Some(meta_box(i, lines)),
            actions,
            dismiss: None,
        },
    )
    .enter(motion::rise(6.0), motion::PANE)
}

/// 02 · Bounce received (parsed DSN) card: replaces raw Mailer-Daemon body in reader (`states-05`).
pub fn bounce_card(i: &Ink, card: &BounceCard, board: bool) -> El {
    let mut bounced_val = row()
        .grow(1.0)
        .min_w(0.0)
        .gap(8.0)
        .center_y()
        .child(text(card.report.recipient.clone()).font(mono(size::XS)).color(i.emphasis).grow(1.0).truncate());
    if let Some(sug) = &card.suggested {
        bounced_val = bounced_val.child(text(format!("→ {sug}")).font(mono(size::XS)).color(i.accent));
    }
    let lines = vec![
        meta_kv(i, "Bounced", bounced_val),
        meta_kv(i, "Thread", text(card.thread_meta.clone()).font(mono(size::XS)).color(i.muted).grow(1.0).truncate()),
    ];
    let resend_label = match &card.suggested {
        Some(sug) => format!("Resend to {sug}"),
        None => "Edit & resend".into(),
    };
    let mut btn_resend = button(i, "err-bounce-resend", &resend_label, None, Tone::Ink, Size::Sm);
    let mut btn_raw =
        button(i, "err-bounce-raw", if card.show_raw { "Hide raw notice" } else { "Raw notice" }, None, Tone::Quiet, Size::Sm);
    if !board {
        btn_resend = btn_resend.on_press(AppState::resend_bounce_to_suggested);
        btn_raw = btn_raw.on_press(|s: &mut AppState| {
            if let Some(b) = s.sys.bounce.as_mut() {
                b.show_raw = !b.show_raw;
            }
        });
    }
    banner(
        i,
        Banner {
            key: "card-bounce",
            tone: BannerTone::Danger,
            layout: BannerLayout::Card,
            icon: &icons::CORNER_UP_LEFT,
            title: &card.report.title,
            code: Some(&card.report.status_code),
            detail: Some(&card.report.detail),
            extra: Some(meta_box(i, lines)),
            actions: vec![btn_resend, btn_raw],
            dismiss: None,
        },
    )
    .enter(motion::rise(6.0), motion::PANE)
}

/// 03 · Attachment too large card: composer attachment tray pre-send warning (`states-05`).
pub fn attachment_too_large_card(i: &Ink, w: &OversizeWarning, board: bool) -> El {
    let code = format!("{} MB LIMIT", w.limit_mb);
    let title = format!("File exceeds {}'s attachment limit", w.provider_name);
    let detail =
        format!("{} is {:.1} MB. {} caps attachments sent from {} at {} MB.", w.filename, w.size_mb, w.provider_name, w.email, w.limit_mb);
    let bar = progress(i, "attach-limit-prog", "Attachment size", 1.0, i.warning, ProgressSize::Sm);
    let top = row()
        .w_full()
        .justify_between()
        .gap(8.0)
        .center_y()
        .child(
            row()
                .grow(1.0)
                .min_w(0.0)
                .gap(8.0)
                .center_y()
                .child(account_provider_badge(i, w.provider, &w.email))
                .child(text(w.filename.clone()).font(mono(size::XS)).color(i.emphasis).truncate()),
        )
        .child(text(format!("{:.1} MB / {} MB", w.size_mb, w.limit_mb)).font(mono(size::XS)).color(i.warning));
    let mut btn_upload = button(i, "err-attach-upload", "Upload & insert link", None, Tone::Ink, Size::Sm);
    let mut btn_compress = button(i, "err-attach-compress", "Compress PDF", None, Tone::Ghost, Size::Sm);
    let mut btn_remove = button(i, "err-attach-remove", "Remove", None, Tone::Quiet, Size::Sm);
    let mut dismiss = close_btn(i, "err-attach-dismiss");
    if !board {
        btn_upload = btn_upload.on_press(|s: &mut AppState| {
            s.notice = Some(("Link upload requires a cloud file host (configure in Settings)".into(), false));
        });
        btn_compress = btn_compress.on_press(|s: &mut AppState| {
            s.notice = Some(("PDF compression queued".into(), false));
        });
        btn_remove = btn_remove.on_press(|s: &mut AppState| {
            s.sys.attachment_oversize = None;
        });
        dismiss = dismiss.on_press(|s: &mut AppState| {
            if let Some(a) = s.sys.attachment_oversize.as_mut() {
                a.dismissed = true;
            }
        });
    }
    banner(
        i,
        Banner {
            key: "card-attachment-limit",
            tone: BannerTone::Warning,
            layout: BannerLayout::Card,
            icon: &icons::PAPERCLIP,
            title: &title,
            code: Some(&code),
            detail: Some(&detail),
            extra: Some(meta_box(i, vec![top, bar])),
            actions: vec![btn_upload, btn_compress, btn_remove],
            dismiss: Some(dismiss),
        },
    )
    .enter(motion::rise(6.0), motion::PANE)
}

/// 04 · Rate-limited (HTTP 429) card with live Retry-After countdown (`states-05`).
pub fn rate_limited_card(i: &Ink, r: &RateLimitIssue, now: i64, board: bool, compact: bool) -> El {
    let left = (r.retry_until - now).max(0) as u64;
    let elapsed_frac =
        if r.total_secs > 0 { ((r.total_secs.saturating_sub(left)) as f32 / r.total_secs as f32).clamp(0.12, 1.0) } else { 0.35 };
    let title = if compact {
        format!("{} paused for {left}s", r.provider)
    } else {
        format!("{} paused sending for {} second{}", r.provider, left, if left == 1 { "" } else { "s" })
    };
    let detail = format!(
        "{} reached the {} API burst limit ({}). {} queued message{} will send automatically.",
        r.email,
        r.provider,
        r.detail,
        r.queued_count,
        if r.queued_count == 1 { "" } else { "s" }
    );
    let well_line = if compact {
        format!("{} · retry {left}s", r.host)
    } else {
        format!("{} · Retry-After {left}s · {} messages queued", r.host, r.queued_count)
    };
    let top = row()
        .w_full()
        .gap(8.0)
        .center_y()
        .child(account_provider_badge(i, r.provider_kind, &r.host))
        .child(account_dot(r.color, 6.0))
        .child(text(well_line).font(mono(size::XS)).color(i.emphasis).grow(1.0).truncate())
        .child(spinner("rate-limit-spin", Spin::Sm, i.muted));
    let bar = progress(i, "rate-limit-prog", "Retry countdown", elapsed_frac, i.warning, ProgressSize::Sm);
    let aid = r.account.clone();
    let mut btn_queue = button(i, "err-429-queue", "Inspect queue", None, Tone::Ink, Size::Sm);
    let mut btn_retry = button(i, "err-429-retry", "Retry now", None, Tone::Ghost, Size::Sm);
    if !board {
        btn_queue = btn_queue.on_press(|s: &mut AppState| s.set_folder(Folder::Outbox));
        btn_retry = btn_retry.on_press(move |s: &mut AppState| s.retry_rate_limited(&aid));
    }
    banner(
        i,
        Banner {
            key: "card-rate-limited",
            tone: BannerTone::Warning,
            layout: if compact { BannerLayout::Banner } else { BannerLayout::Card },
            icon: &icons::CLOCK,
            title: &title,
            code: Some("HTTP 429"),
            detail: Some(&detail),
            extra: Some(meta_box(i, vec![top, bar])),
            actions: vec![btn_queue, btn_retry],
            dismiss: None,
        },
    )
    .enter(motion::rise(6.0), motion::PANE)
}

/// 05 · TLS certificate changed warning card for self-hosted IMAP (`states-05`).
pub fn tls_mismatch_card(i: &Ink, t: &TlsIssue, board: bool, compact: bool) -> El {
    let title = format!("Certificate changed on {}", t.host);
    let detail = "Sync is paused to protect your credentials. The server presented a self-signed certificate that does not match the pinned fingerprint.";
    let server_val = if compact { format!("{}:{}", t.host, t.port) } else { format!("{}:{} · {}", t.host, t.port, t.cert_summary) };
    let lines = if compact {
        vec![
            meta_kv_compact(i, "Server", text(server_val).font(mono(size::XS)).color(i.emphasis).grow(1.0).wrap()),
            meta_kv_compact(i, "SHA-256", text(t.presented_sha256.clone()).font(mono(size::XS)).color(i.muted).grow(1.0).truncate()),
        ]
    } else {
        vec![
            meta_kv(i, "Server", text(server_val).font(mono(size::XS)).color(i.emphasis).grow(1.0).truncate()),
            meta_kv(i, "SHA-256", text(t.presented_sha256.clone()).font(mono(size::XS)).color(i.muted).grow(1.0).truncate()),
        ]
    };
    let inspect_issue = t.clone();
    let aid_trust = t.account.clone();
    let aid_pause = t.account.clone();
    let (inspect_lbl, trust_lbl) = if compact { ("Inspect cert", "Trust") } else { ("Inspect certificate", "Trust fingerprint") };
    let mut btn_inspect = button(i, "err-tls-inspect", inspect_lbl, None, Tone::Ink, Size::Sm);
    let mut btn_trust = button(i, "err-tls-trust", trust_lbl, None, Tone::Danger, Size::Sm);
    let mut btn_pause = button(i, "err-tls-pause", "Keep paused", None, Tone::Quiet, Size::Sm);
    if !board {
        btn_inspect = btn_inspect.on_press(move |s: &mut AppState| s.sys.cert_inspect = Some(inspect_issue.clone()));
        btn_trust = btn_trust.on_press(move |s: &mut AppState| s.trust_tls_cert(&aid_trust));
        btn_pause = btn_pause.on_press(move |s: &mut AppState| s.pause_account(&aid_pause));
    }
    banner(
        i,
        Banner {
            key: "card-tls-mismatch",
            tone: BannerTone::Danger,
            layout: if compact { BannerLayout::Banner } else { BannerLayout::Card },
            icon: &icons::SHIELD_ALERT,
            title: &title,
            code: Some("TLS MISMATCH"),
            detail: Some(detail),
            extra: Some(meta_box(i, lines)),
            actions: vec![btn_inspect, btn_trust, btn_pause],
            dismiss: None,
        },
    )
    .enter(motion::rise(6.0), motion::PANE)
}

/// 06 · Disk almost full card: list top banner / storage settings (`states-05`).
pub fn disk_full_card(i: &Ink, d: &DiskStatus, board: bool, compact: bool) -> El {
    let code = format!("{}% FULL", d.percent_used);
    let free = format_bytes(d.available_bytes);
    let cache = format_bytes(d.cache_bytes);
    let detail = format!("Only {free} remains on {}. Penmail paused attachment pre-fetching so your Mac stays responsive.", d.volume_name);
    let top = if compact {
        col()
            .w_full()
            .gap(2.0)
            .child(
                row()
                    .w_full()
                    .justify_between()
                    .gap(6.0)
                    .child(text("Penmail local cache").font(mono(size::XS)).color(i.emphasis).truncate())
                    .child(text(format!("{free} free")).font(mono(size::XS)).color(i.warning)),
            )
            .child(text(format!("{cache} cached attachments")).font(mono(size::XS)).color(i.muted).truncate())
    } else {
        row()
            .w_full()
            .justify_between()
            .gap(8.0)
            .center_y()
            .child(text("Penmail local cache").font(mono(size::XS)).color(i.emphasis))
            .child(
                row()
                    .gap(4.0)
                    .child(text(format!("{cache} attachments ·")).font(mono(size::XS)).color(i.muted))
                    .child(text(format!("{free} free")).font(mono(size::XS)).color(i.warning)),
            )
    };
    let bar = progress(i, "disk-full-prog", "Disk usage", f32::from(d.percent_used) / 100.0, i.warning, ProgressSize::Sm);
    let mut btn_trim = button(i, "err-disk-trim", "Trim attachments (> 90d)", None, Tone::Ink, Size::Sm);
    let mut btn_settings = button(i, "err-disk-settings", "Storage settings", None, Tone::Ghost, Size::Sm);
    let mut dismiss = close_btn(i, "err-disk-dismiss");
    if !board {
        btn_trim = btn_trim.on_press(AppState::trim_local_cache);
        btn_settings = btn_settings.on_press(|s: &mut AppState| s.open_settings(crate::settings::Section::Privacy));
        dismiss = dismiss.on_press(|s: &mut AppState| s.sys.disk_dismissed = true);
    }
    banner(
        i,
        Banner {
            key: "card-disk-full",
            tone: BannerTone::Warning,
            layout: if compact { BannerLayout::Banner } else { BannerLayout::Card },
            icon: &icons::HARD_DRIVE,
            title: "Local mail cache is nearly full",
            code: Some(&code),
            detail: Some(&detail),
            extra: Some(meta_box(i, vec![top, bar])),
            actions: vec![btn_trim, btn_settings],
            dismiss: Some(dismiss),
        },
    )
    .enter(motion::rise(6.0), motion::PANE)
}

// ───────────────────────────── Reconnect sheet (Graph PKCE / IMAP / Resend) ─────────────────────────────

fn reauth_key(s: &mut AppState, ev: &KeyEvent, _: &mut Tx) -> bool {
    if ev.key == Key::Escape {
        s.reauth_escape();
        return true;
    }
    if ev.key == Key::Enter {
        if !s.sys.reauth.as_ref().is_some_and(|r| r.busy) {
            s.submit_reauth();
        }
        return true;
    }
    false
}

/// Modal reconnect sheet supporting Microsoft PKCE, IMAP app password, and Resend API key re-entry.
pub fn reauth_sheet(s: &AppState, i: &Ink) -> [El; 2] {
    let Some(flow) = &s.sys.reauth else { return [el(), el()] };
    let acct = &flow.account;
    let prov_name = provider_short_name(acct);
    let (eyebrow, heading, subtitle, cta_idle, cta_busy) = match acct.provider {
        ProviderKind::Graph => {
            if flow.oauth_consent {
                (
                    "Outlook / Microsoft 365 · Instant Delivery",
                    format!("Turn on instant delivery for {}", acct.label()),
                    "Sign in with Microsoft to grant read-only IMAP access (used only as a new-mail signal). Your mail and local cache stay untouched.",
                    "Sign in with Microsoft",
                    "Waiting for Microsoft…",
                )
            } else {
                (
                    "Outlook / Microsoft 365 · PKCE OAuth",
                    format!("Reconnect {}", acct.label()),
                    "Sign in with Microsoft in your browser to refresh your token. Your mail and local cache stay untouched.",
                    "Sign in with Microsoft",
                    "Waiting for Microsoft…",
                )
            }
        }
        ProviderKind::Resend => (
            "Resend Inboxes · API Key",
            format!("Update Resend key for {}", acct.label()),
            "Enter a valid Resend API key with Sending and Receiving access. Penmail checks it before saving to Keychain.",
            "Update API key",
            "Verifying key…",
        ),
        ProviderKind::Imap => (
            "IMAP / SMTP · App Password",
            format!("Update password for {}", acct.label()),
            "Enter a new app password for this mailbox. Penmail verifies IMAP login before saving to Keychain and retries Outbox.",
            "Update password",
            "Verifying IMAP…",
        ),
        ProviderKind::Gmail => (
            "Gmail / Google Workspace · PKCE OAuth",
            format!("Reconnect {}", acct.label()),
            "Sign in with Google in your browser to refresh your token. Your mail and local cache stay untouched.",
            flow.oauth_consent_needed.as_ref().map(|c| c.action_label).unwrap_or("Sign in with Google"),
            "Waiting for Google…",
        ),
    };

    let identity_well = row()
        .w_full()
        .py(10.0)
        .px(12.0)
        .gap(10.0)
        .center_y()
        .fill(i.bg)
        .border(1.0, i.border)
        .child(account_provider_badge(i, acct.provider, &acct.email))
        .child(account_dot(acct.color, 8.0))
        .child(text(acct.email.clone()).font(mono(size::SM)).color(i.ink).grow(1.0).truncate())
        .child(text(prov_name).font(mono(size::XS)).color(i.muted));

    let mut body = col().w_full().gap(16.0).child(identity_well);
    let is_oauth = flow.is_oauth_provider();
    match acct.provider {
        ProviderKind::Graph | ProviderKind::Gmail => {
            let prov_label = if acct.provider == ProviderKind::Gmail { "Google" } else { "Microsoft" };
            let mut info = col()
                .w_full()
                .py(12.0)
                .px(14.0)
                .gap(6.0)
                .fill(i.bg)
                .border(1.0, i.border)
                .child(label("Direct PKCE flow", i.muted))
                .child(text(format!("Account hint: {}", acct.email)).font(mono(size::XS)).color(i.emphasis))
                .child(text("Token storage: macOS Keychain · this Mac only").font(mono(size::XS)).color(i.muted));
            if flow.busy {
                let mut status_box = col().w_full().mt(4.0).pt(8.0).border_sides([1.0, 0.0, 0.0, 0.0], i.border).child(
                    row().gap(8.0).center_y().child(crate::ui::parts::spinner("reauth-busy", crate::ui::parts::Spin::Sm, i.accent)).child(
                        text(if flow.oauth_received {
                            format!("finishing sign-in with {prov_label}")
                        } else {
                            format!("waiting for {prov_label} in your browser")
                        })
                        .font(mono(size::XS))
                        .color(i.accent),
                    ),
                );
                if !flow.oauth_received && flow.oauth_abandoned {
                    status_box = status_box.child(
                        row()
                            .key("reauth-abandoned")
                            .mt(10.0)
                            .w_full()
                            .py(10.0)
                            .px(12.0)
                            .gap(10.0)
                            .fill(i.subtle)
                            .border(1.0, i.border)
                            .enter(motion::rise(4.0), motion::PANE)
                            .child(el().pin(Some(0.0), Some(0.0), None, Some(0.0)).w(2.0).fill(i.accent))
                            .child(
                                col()
                                    .grow(1.0)
                                    .gap(8.0)
                                    .child(
                                        text(format!("Still signing in? If you closed the browser, cancel or open {prov_label} again."))
                                            .font(sans(size::SM, 400.0).lh(18.0))
                                            .color(i.text)
                                            .wrap(),
                                    )
                                    .child(
                                        row()
                                            .gap(8.0)
                                            .center_y()
                                            .child(
                                                button(i, "reauth-abandoned-cancel", "Cancel", None, Tone::Quiet, Size::Sm)
                                                    .ml(-12.0)
                                                    .on_press(AppState::cancel_reauth_oauth),
                                            )
                                            .child(
                                                button(i, "reauth-abandoned-open-again", "Open again", None, Tone::Ghost, Size::Sm)
                                                    .on_press_tx(AppState::restart_reauth_oauth),
                                            ),
                                    ),
                            ),
                    );
                }
                info = info.child(status_box);
                let open_label = format!("Open {prov_label} again");
                let open_again = row()
                    .key("reauth-open-again")
                    .role("button")
                    .label(open_label.clone())
                    .focusable(true)
                    .gap(5.0)
                    .center_y()
                    .px(4.0)
                    .py(2.0)
                    .hover_fill(i.subtle)
                    .focus_ring(2.0, 2.0, i.accent)
                    .on_press_tx(AppState::restart_reauth_oauth)
                    .child(text(open_label).font(sans(size::SM, 500.0)).color(i.accent))
                    .child(icon(&icons::EXTERNAL, 13.0).color(i.accent));
                let mut action_bar = row()
                    .w_full()
                    .mt(6.0)
                    .pt(10.0)
                    .gap(8.0)
                    .center_y()
                    .justify_between()
                    .border_sides([1.0, 0.0, 0.0, 0.0], i.border)
                    .child(
                        row()
                            .gap(4.0)
                            .center_y()
                            .child(text("Didn't finish?").font(sans(size::SM, 400.0)).color(i.muted))
                            .child(open_again),
                    );
                if flow.oauth_url.is_some() {
                    action_bar = action_bar.child(
                        crate::ui::parts::copy_button(i, "reauth-copy-url", "Copy the sign-in link", s.copied, None, Size::Sm).on_press_tx(
                            |s: &mut AppState, tx: &mut Tx| {
                                if let Some(url) = s.sys.reauth.as_ref().and_then(|r| r.oauth_url.clone()) {
                                    tx.copy(url);
                                    s.copied = true;
                                    s.fx.copied_at = Some(tx.clock());
                                }
                            },
                        ),
                    );
                }
                info = info.child(action_bar);
            } else if let Some(consent_prompt) = &flow.oauth_consent_needed {
                let bar_color = if consent_prompt.is_error { i.danger } else { i.accent };
                let bg_color = if consent_prompt.is_error { srgb_mix(i.surface, i.danger, 0.08) } else { i.subtle };
                info = info.child(
                    row()
                        .key("reauth-consent-needed")
                        .w_full()
                        .mt(6.0)
                        .py(10.0)
                        .px(12.0)
                        .gap(10.0)
                        .fill(bg_color)
                        .border(1.0, if consent_prompt.is_error { i.danger } else { i.border })
                        .child(el().pin(Some(0.0), Some(0.0), None, Some(0.0)).w(2.0).fill(bar_color))
                        .child(
                            text(consent_prompt.message.clone())
                                .font(sans(size::SM, 400.0).lh(18.0))
                                .color(if consent_prompt.is_error { i.danger } else { i.text })
                                .wrap()
                                .grow(1.0),
                        ),
                );
            } else if let Some(note) = &flow.note {
                info = info.child(
                    row()
                        .key("reauth-note")
                        .w_full()
                        .mt(4.0)
                        .pt(8.0)
                        .gap(8.0)
                        .center_y()
                        .border_sides([1.0, 0.0, 0.0, 0.0], i.border)
                        .child(el().size(6.0, 6.0).radius(3.0).fill(i.muted))
                        .child(text(note.clone()).font(mono(size::XS)).color(i.muted).wrap().grow(1.0)),
                );
                if let Some(admin_url) = &flow.admin_consent_url {
                    let copy_url = admin_url.clone();
                    info = info.child(
                        row()
                            .key("reauth-admin-consent")
                            .w_full()
                            .mt(6.0)
                            .px(10.0)
                            .py(8.0)
                            .gap(10.0)
                            .center_y()
                            .fill(i.subtle)
                            .border(1.0, i.border)
                            .child(
                                col()
                                    .grow(1.0)
                                    .min_w(0.0)
                                    .gap(2.0)
                                    .child(label("Admin consent URL", i.muted))
                                    .child(text(admin_url.clone()).font(mono(size::XS)).color(i.emphasis).truncate()),
                            )
                            .child(
                                crate::ui::parts::copy_button(i, "reauth-copy-admin-consent", "Copy admin link", s.copied, None, Size::Sm)
                                    .on_press_tx(move |s: &mut AppState, tx: &mut Tx| {
                                        tx.copy(copy_url.clone());
                                        s.copied = true;
                                        s.fx.copied_at = Some(tx.clock());
                                        s.toast("Copied Microsoft admin-consent URL");
                                    }),
                            ),
                    );
                }
            }
            body = body.child(info);
        }
        ProviderKind::Imap => {
            if let Some(im) = &acct.imap {
                body = body.child(meta_box(
                    i,
                    vec![
                        meta_kv(i, "IMAP", text(format!("{}:{}", im.imap.host, im.imap.port)).font(mono(size::XS)).color(i.emphasis)),
                        meta_kv(i, "SMTP", text(format!("{}:{}", im.smtp.host, im.smtp.port)).font(mono(size::XS)).color(i.emphasis)),
                    ],
                ));
            }
            body = body.child(field(
                i,
                "reauth-secret",
                "App password",
                &flow.secret,
                "••••••••••••••••",
                Some("Stored in your macOS Keychain. Never sent to Pentelic."),
                true,
                |s| &mut s.sys.reauth.as_mut().expect("reauth").secret,
            ));
        }
        ProviderKind::Resend => {
            body = body.child(field(
                i,
                "reauth-secret",
                "Resend API key",
                &flow.secret,
                "re_••••••••••••••••",
                Some("Create one in Resend › API Keys with Sending and Receiving access."),
                true,
                |s| &mut s.sys.reauth.as_mut().expect("reauth").secret,
            ));
        }
    }

    if let Some(err) = &flow.error {
        body = body.child(
            row()
                .w_full()
                .py(8.0)
                .px(10.0)
                .gap(8.0)
                .center_y()
                .fill(srgb_mix(i.surface, i.danger, 0.08))
                .border(1.0, i.danger)
                .child(icon(&icons::ALERT, 14.0).color(i.danger))
                .child(text(err.clone()).font(mono(size::XS)).color(i.danger).wrap().grow(1.0)),
        );
    }

    let submit_btn = if flow.busy && is_oauth {
        button(i, "reauth-cancel-oauth", "Cancel", Some("esc"), Tone::Ghost, Size::Md).on_press(AppState::cancel_reauth_oauth)
    } else if flow.busy {
        button_loading(i, "reauth-submit", cta_busy, Tone::Ink, Size::Md)
    } else if is_oauth && flow.oauth_consent_needed.is_some() {
        button(i, "reauth-submit", cta_idle, Some("↵"), Tone::Ink, Size::Md).on_press_tx(AppState::continue_reauth_consent).default_button()
    } else if is_oauth {
        button(i, "reauth-submit", cta_idle, Some("↵"), Tone::Ink, Size::Md).on_press_tx(AppState::submit_reauth_tx).default_button()
    } else {
        button(i, "reauth-submit", cta_idle, Some("↵"), Tone::Ink, Size::Md).on_press(AppState::submit_reauth).default_button()
    };
    let cancel_label = if flow.busy && is_oauth { "Close" } else { "Cancel" };
    let cancel_btn = row()
        .key("reauth-cancel")
        .role("button")
        .label(cancel_label)
        .focusable(true)
        .h(32.0)
        .pr(12.0)
        .center_y()
        .hover_fill(i.hover)
        .on_press(AppState::close_reauth)
        .child(text(cancel_label).font(sans(size::SM, 500.0)).color(i.text));
    let footer = row().w_full().mt(6.0).justify_between().center_y().child(cancel_btn).child(submit_btn);

    let panel = col()
        .key("reauth-sheet")
        .role("dialog")
        .label(heading.clone())
        .modal(false, AppState::reauth_escape)
        .on_key_preview(reauth_key)
        .w(540.0)
        .padding(24.0)
        .gap(16.0)
        .fill(i.surface)
        .border(1.0, i.border_strong)
        .shadow(24.0, 64.0, i.shadow)
        .child(row().w_full().justify_between().center_y().child(label(eyebrow, i.muted)).child(crate::ui::tooltip::keys(
            icon_button(i, "reauth-x", "Close", &icons::CLOSE).on_press(AppState::close_reauth),
            "Close",
            ["Esc"],
        )))
        .child(text(heading).font(mono(size::XL).tracking(-0.4)).color(i.ink).wrap())
        .child(text(subtitle).font(sans(size::SM, 400.0)).color(i.muted).wrap())
        .child(body)
        .child(footer);

    motion::overlay("reauth-layer", i, 0.56, |p| col().center().child(p), panel, motion::sheet_in, (0.5, 0.5))
}

/// Modal certificate details inspector opened from card 05 (`Inspect certificate`).
pub fn cert_inspect_sheet(s: &AppState, i: &Ink) -> [El; 2] {
    let Some(t) = &s.sys.cert_inspect else { return [el(), el()] };
    let fp = t.presented_sha256.clone();
    let aid = t.account.clone();
    let mut rows = vec![
        meta_kv(i, "Server", text(format!("{}:{}", t.host, t.port)).font(mono(size::XS)).color(i.ink)),
        meta_kv(i, "Status", text(t.cert_summary.clone()).font(mono(size::XS)).color(i.danger)),
        meta_kv(i, "SHA-256", text(t.presented_sha256.clone()).font(mono(size::XS)).color(i.emphasis).wrap().grow(1.0)),
    ];
    if let Some(prev) = &t.pinned_sha256 {
        rows.push(meta_kv(i, "Pinned", text(prev.clone()).font(mono(size::XS)).color(i.muted).wrap().grow(1.0)));
    }
    let panel = col()
        .key("cert-inspect-sheet")
        .role("dialog")
        .label("Inspect TLS certificate")
        .modal(false, |s: &mut AppState| s.sys.cert_inspect = None)
        .w(560.0)
        .padding(24.0)
        .gap(16.0)
        .fill(i.surface)
        .border(1.0, i.border_strong)
        .shadow(24.0, 64.0, i.shadow)
        .child(
            row()
                .w_full()
                .justify_between()
                .center_y()
                .child(label("TLS Certificate · SHA-256 Pin", i.danger))
                .child(crate::ui::tooltip::keys(
                    icon_button(i, "cert-close", "Close", &icons::CLOSE).on_press(|s: &mut AppState| s.sys.cert_inspect = None),
                    "Close",
                    ["Esc"],
                )),
        )
        .child(text(format!("Certificate for {}", t.host)).font(mono(size::XL).tracking(-0.4)).color(i.ink))
        .child(
            text("Penmail halted IMAP login before sending your password. Only trust this fingerprint if you control this server or rotated its certificate.")
                .font(sans(size::SM, 400.0))
                .color(i.muted)
                .wrap(),
        )
        .child(meta_box(i, rows))
        .child(
            row()
                .w_full()
                .justify_between()
                .center_y()
                .child(
                    button(i, "cert-copy-fp", "Copy SHA-256", None, Tone::Ghost, Size::Sm).on_press_tx(move |_: &mut AppState, tx: &mut Tx| {
                        tx.copy(fp.clone());
                    }),
                )
                .child(
                    row()
                        .gap(8.0)
                        .child(button(i, "cert-keep-paused", "Close", None, Tone::Quiet, Size::Sm).on_press(|s: &mut AppState| {
                            s.sys.cert_inspect = None;
                        }))
                        .child(button(i, "cert-trust", "Trust fingerprint", None, Tone::Danger, Size::Sm).on_press(move |s: &mut AppState| {
                            s.trust_tls_cert(&aid);
                        })),
                ),
        );
    motion::overlay("cert-layer", i, 0.56, |p| col().center().child(p), panel, motion::sheet_in, (0.5, 0.5))
}

// ───────────────────────────── states-05 Errors & Feedback Board ─────────────────────────────

fn spec_annot(i: &Ink, text_str: &str) -> El {
    row().w_full().min_h(46.0).pl(14.0).child(
        row()
            .w_full()
            .pl(18.0)
            .pt(10.0)
            .child(el().pin(Some(0.0), Some(0.0), None, None).size(12.0, 18.0).border_sides([0.0, 0.0, 1.0, 1.0], i.border_strong))
            .child(text(text_str).font(LABEL).text_case(rune::TextCase::Uppercase).color(i.muted).wrap().grow(1.0)),
    )
}

fn spec_cell(i: &Ink, idx: &str, place: &str, card: El, annot: &str) -> El {
    col()
        .grow(1.0)
        .min_w(0.0)
        .child(row().w_full().justify_between().gap(12.0).mb(8.0).child(label(idx, i.emphasis)).child(label(place, i.muted)))
        .child(card.grow(1.0))
        .child(spec_annot(i, annot))
}

/// Full 2x3 `states-05-errors-feedback-board` rendered from our live Rune error cards.
pub fn errors_board(s: &AppState, i: &Ink) -> El {
    let now = s.now_secs();
    let c1 = SendFailureCard {
        draft_id: None,
        account: AccountId::new("sample-fm"),
        provider: ProviderKind::Imap,
        color: 6,
        email: "me@alexrivera.example".into(),
        server: "smtp.fastmail.com:465".into(),
        recipient: "Sam Okafor".into(),
        code: "SMTP 535".into(),
        detail: "Fastmail rejected your app password for me@alexrivera.example. Your reply to Sam Okafor is safely saved in Outbox.".into(),
        response: "535 5.7.8 Auth credentials invalid".into(),
        log_lines: vec![],
        show_log: false,
        auth_error: true,
    };
    let c2 = BounceCard {
        message_id: pm_core::MessageId::new("bounce-sample"),
        report: pm_sync::dsn::BounceReport {
            recipient: "m.santos@lakeside.example".into(),
            domain: "lakeside.example".into(),
            status_code: "550 5.1.1".into(),
            title: "Address not found at lakeside.example".into(),
            detail: "Mailer-Daemon returned your message because no mailbox exists at this address. Nothing was delivered.".into(),
            diagnostic: None,
            original_subject: Some("Can't export report to PDF".into()),
            original_from: Some("support@fernhill.example".into()),
            action: "failed".into(),
        },
        suggested: Some("mira@lakeside.example".into()),
        thread_meta: "Can't export report to PDF · sent 9:41 via support@fernhill.example".into(),
        show_raw: false,
    };
    let c3 = OversizeWarning {
        filename: "lakeside-bundle-final.pdf".into(),
        size_mb: 38.4,
        limit_mb: 25,
        provider_name: "Google Workspace".into(),
        provider: ProviderKind::Gmail,
        email: "alex@northwind.example".into(),
        dismissed: false,
    };
    let c4 = RateLimitIssue {
        account: AccountId::new("sample-rs"),
        provider: "Resend".into(),
        provider_kind: ProviderKind::Resend,
        email: "hello@harbor.example".into(),
        color: 4,
        host: "api.resend.com".into(),
        retry_until: now + 42,
        total_secs: 64,
        queued_count: 4,
        detail: "2 requests per second".into(),
    };
    let c5 = TlsIssue {
        account: AccountId::new("sample-tls"),
        host: "mail.northwind.internal".into(),
        port: 993,
        presented_sha256: "4F:9A:21:E8:0C:77:B2:19:D3:54:8A:11:6E:02:F0:4C".into(),
        pinned_sha256: Some("11:22:33:44".into()),
        self_signed: true,
        cert_summary: "self-signed (exp Dec 2027)".into(),
        detail: "The server presented a self-signed certificate that does not match the pinned fingerprint.".into(),
    };
    let c6 = DiskStatus::from_usage("Macintosh HD".into(), 256 * 1024 * 1024 * 1024, 1_503_238_553, 94, 15_891_378_995);

    let header = row()
        .w_full()
        .pb(16.0)
        .justify_between()
        .items_end()
        .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
        .child(
            col()
                .gap(4.0)
                .child(label("Penmail · 07 States & Edge Cases · Spec Board", i.muted))
                .child(text("Error & recovery components").font(mono(size::XXL).tracking(-0.48)).color(i.ink)),
        )
        .child(
            row()
                .gap(20.0)
                .center_y()
                .child(
                    row()
                        .py(6.0)
                        .px(12.0)
                        .gap(14.0)
                        .center_y()
                        .fill(i.surface)
                        .border(1.0, i.border)
                        .child(
                            row()
                                .gap(6.0)
                                .center_y()
                                .child(el().size(7.0, 7.0).radius(3.5).fill(i.danger))
                                .child(label("Blocking / failure", i.muted)),
                        )
                        .child(el().w(1.0).h(12.0).fill(i.border))
                        .child(
                            row()
                                .gap(6.0)
                                .center_y()
                                .child(el().size(7.0, 7.0).radius(3.5).fill(i.warning))
                                .child(label("Limit / paused", i.muted)),
                        ),
                )
                .child(label("6 inline variants · never modal", i.emphasis)),
        );

    let grid = col()
        .key("errors-board-grid")
        .w_full()
        .pt(24.0)
        .gap(22.0)
        .child(
            row()
                .w_full()
                .items_stretch()
                .gap(40.0)
                .child(spec_cell(
                    i,
                    "01 · Send failed",
                    "Composer footer · Outbox row",
                    send_failed_card(i, &c1, true, false),
                    "Slides in 240ms ease-out · Draft never lost · Auto-retries Outbox once credentials update",
                ))
                .child(spec_cell(
                    i,
                    "02 · Bounce received",
                    "Thread reading pane · Parsed DSN",
                    bounce_card(i, &c2, true),
                    "Replaces raw mailer-daemon body with parsed card · Suggests closest known contact from local index",
                )),
        )
        .child(
            row()
                .w_full()
                .items_stretch()
                .gap(40.0)
                .child(spec_cell(
                    i,
                    "03 · Attachment too large",
                    "Composer attachment tray · Pre-send",
                    attachment_too_large_card(i, &c3, true),
                    "Catches oversized files before send · Caps adapt per From identity (Gmail 25 MB · Resend 40 MB · Fastmail 50 MB)",
                ))
                .child(spec_cell(
                    i,
                    "04 · Rate-limited by Resend",
                    "Outbox header · Account banner",
                    rate_limited_card(i, &c4, now, true, false),
                    "Honors Retry-After header · Live mono countdown · Auto-dismisses once Outbox clears",
                )),
        )
        .child(
            row()
                .w_full()
                .items_stretch()
                .gap(40.0)
                .child(spec_cell(
                    i,
                    "05 · Certificate warning",
                    "Self-hosted IMAP · Account sync",
                    tls_mismatch_card(i, &c5, true, false),
                    "Halts IMAP login before sending password · Primary action opens cert chain · Trust pins SHA-256 to Keychain",
                ))
                .child(spec_cell(
                    i,
                    "06 · Disk almost full",
                    "List top banner · Storage settings",
                    disk_full_card(i, &c6, true, false),
                    "Evicts re-downloadable attachments first · Keeps headers, text and search index intact · Server copy untouched",
                )),
        );

    let footer = row()
        .key("errors-board-footer")
        .w_full()
        .pt(14.0)
        .mt(12.0)
        .justify_between()
        .border_sides([1.0, 0.0, 0.0, 0.0], i.border)
        .child(label("Anatomy · 2px semantic rule · 6% wash · mono code · single primary CTA", i.muted))
        .child(label("Motion · 240ms ease-out enter · reduced-motion crossfade", i.muted));

    let board = col().w_full().pt(32.0).px(44.0).pb(28.0).child(header).child(grid).child(footer);
    col().key("errors-board").w_full().h_full().fill(i.bg).scroll(ScrollSpec { stick_bottom: false }).child(board)
}

// ───────────────────────────── compose-06 Send States Board ─────────────────────────────

/// Keeps `parts` import used even when only subsets of helpers are needed.
#[allow(dead_code)]
fn _parts_ref() -> Option<parts::Tone> {
    None
}
