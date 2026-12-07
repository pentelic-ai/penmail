//! The views, one module per screen, built from the small parts in [`parts`]. Every screen is
//! drawn after a frame on the Doop canvas `AuTr-Z_6FV`.

pub mod account_hud;
pub mod add_account;
pub mod ai;
pub mod banners;
pub mod cmd_parts;
pub mod compose;
pub mod context_menu;
pub mod drag;
pub mod encryption;
pub mod inbox;
pub mod limit_sheet;
pub mod markdown_raw;
pub mod menubar;
pub mod move_sheet;
pub mod onboarding;
pub mod palette;
pub mod parts;
pub mod quick_look;
pub mod reading_mode;
pub mod search;
pub mod settings;
pub mod shared_sheet;
pub mod shortcuts;
pub mod skeleton;
pub mod snooze_sheet;
pub mod toast;
pub mod tooltip;
pub mod triage;
pub mod welcome;

use rune::{Cx, El, Tx, col};

use crate::state::{AppState, Phase, ProviderChoice, Sheet};
use crate::theme::Ink;

/// Tracks native window focus changes to notice when the user returns from the browser without
/// completing sign-in.
fn on_window_focus(s: &mut AppState, focused: bool, tx: &mut Tx) {
    s.window_active = focused;
    if !focused {
        s.add.oauth_focus_returned_at = None;
        if let Some(r) = s.sys.reauth.as_mut() {
            r.oauth_focus_returned_at = None;
        }
        s.sign_in_focus_returned_at = None;
        for meta in s.shared.parents.values_mut() {
            if let crate::shared::SharedConsentState::Waiting { focus_returned_at, .. } = &mut meta.consent {
                *focus_returned_at = None;
            }
        }
        return;
    }
    let now = tx.clock();
    let grace = std::time::Duration::from_secs_f64(crate::state::OAUTH_FOCUS_GRACE_SECS);
    if s.add.form
        && matches!(s.add.choice, ProviderChoice::Microsoft | ProviderChoice::Gmail)
        && s.add.busy
        && !s.add.oauth_received
        && !s.add.oauth_abandoned
        && s.add.oauth_focus_returned_at.is_none()
    {
        s.add.oauth_focus_returned_at = Some(now);
        tx.wake_after_key(rune::WakeKey::new(44), grace);
    }
    if let Some(r) = s.sys.reauth.as_mut()
        && r.is_oauth_provider()
        && r.busy
        && !r.oauth_received
        && !r.oauth_abandoned
        && r.oauth_focus_returned_at.is_none()
    {
        r.oauth_focus_returned_at = Some(now);
        tx.wake_after_key(rune::WakeKey::new(45), grace);
    }
    if s.phase == Phase::Waiting
        && s.sign_in.is_some()
        && !s.sign_in_received
        && s.sign_in_error.is_none()
        && !s.sign_in_abandoned
        && s.sign_in_focus_returned_at.is_none()
    {
        s.sign_in_focus_returned_at = Some(now);
        tx.wake_after_key(rune::WakeKey::new(46), grace);
    }
    for meta in s.shared.parents.values_mut() {
        if let crate::shared::SharedConsentState::Waiting { received: false, abandoned: false, focus_returned_at, .. } = &mut meta.consent
            && focus_returned_at.is_none()
        {
            *focus_returned_at = Some(now);
            tx.wake_after_key(rune::WakeKey::new(50), grace);
        }
    }
    s.on_window_focus_plan_refresh(tx);
}

pub fn view(s: &AppState, cx: &mut Cx<AppState>) -> El {
    // Rune follows System Settings › Accessibility › Reduce motion on its own; this forces it on
    // for headless recordings of the reduced variant.
    if std::env::var_os("PENMAIL_REDUCE_MOTION").is_some() {
        cx.reduced_motion(true);
    }
    let system_dark = cx.system_dark();
    s.record_system_dark(system_dark);
    let zoom = s.effective_zoom(cx.system_text_scale());
    cx.zoom(zoom);
    let increased_contrast = crate::theme::effective_increased_contrast(cx.system_increased_contrast());
    let i = Ink::resolve(s.effective_dark(system_dark), increased_contrast);
    cx.help_look(tooltip::look(&i, s.inbox.forced_tooltip.is_some()));
    let idle_active = s.window_active && !cx.is_reduced_motion();
    crate::motion::with_idle_loops(idle_active, || view_body(s, cx, &i))
}

fn view_body(s: &AppState, cx: &mut Cx<AppState>, i: &Ink) -> El {
    let i = *i;
    if s.compose_spec_board {
        return col().key("root").w_full().h_full().fill(i.bg).child(compose::send_states_board(s, &i));
    }
    if s.macos.menubar.preview {
        let (hover_in, hover_out) = (crate::motion::out(crate::motion::FAST), crate::motion::out(crate::motion::ROW));
        return col()
            .key("root")
            .w_full()
            .h_full()
            .fill(i.bg)
            .hover_motion_within(hover_in, hover_out)
            .child(menubar::preview_screen(s, &i));
    }
    let screen = if let Some(board) = s.sys.board {
        // F's spec boards (`states-05`, `states-06`).
        match board {
            crate::system::BoardView::Errors => banners::errors_board(s, &i),
            crate::system::BoardView::Loading => skeleton::loading_board(s, &i),
        }
    } else {
        match s.phase {
            Phase::Loading => skeleton::loading_shell(cx, &i),
            Phase::Welcome => welcome::welcome(s, &i),
            Phase::Waiting => welcome::waiting(s, &i),
            Phase::Inbox if matches!(s.vault, crate::encryption::Vault::Setup(_)) => encryption::setup(s, &i),
            Phase::Inbox if matches!(s.vault, crate::encryption::Vault::Unlock(_)) => encryption::unlock(s, &i),
            Phase::Inbox if s.onboarding.screen() => onboarding::view(s, &i),
            Phase::Inbox if s.settings.is_some() => settings::view(s, cx, &i),
            Phase::Inbox if s.reader.reading_mode.is_some() => inbox::inbox(s, cx, &i),
            Phase::Inbox if s.triage.is_some() => triage::view(s, &i),
            Phase::Inbox if s.search_ui.open && (!s.searching() || !s.items.is_empty()) => search::workspace(s, &i),
            Phase::Inbox => inbox::inbox(s, cx, &i),
        }
    };
    // Hover fills and colours ease in over `--dur-fast` and out a little slower (motion-05).
    let (hover_in, hover_out) = (crate::motion::out(crate::motion::FAST), crate::motion::out(crate::motion::ROW));
    let mut root = col()
        .key("root")
        .w_full()
        .h_full()
        .fill(i.bg)
        .hover_motion_within(hover_in, hover_out)
        .on_window_focus(on_window_focus)
        .child(screen);
    // The recovery key and unlock screens come first; sheets wait behind them.
    let inbox =
        s.phase == Phase::Inbox && s.sys.board.is_none() && !s.vault.needs_screen() && s.settings.is_none() && !s.onboarding.screen();
    // Add mailbox also opens over Settings → Accounts (E).
    if s.phase == Phase::Inbox && !s.vault.needs_screen() && !s.onboarding.screen() && s.sheet == Some(Sheet::AddAccount) {
        root = root.child(add_account::sheet(s, &i));
    }
    if inbox && s.sheet == Some(Sheet::Move) {
        root = root.child(move_sheet::sheet(s, &i));
    }
    if inbox && s.sheet == Some(Sheet::Snooze) {
        root = root.child(snooze_sheet::sheet(s, &i));
    }
    if inbox {
        if !s.docked_drafts.is_empty() && s.compose.as_ref().is_none_or(|c| c.surface != crate::compose::ComposeSurface::Focus) {
            root = root.child(compose::docked_pills(s, &i));
        }
        let focus_inline =
            s.reader.reading_mode.is_none() && s.triage.is_none() && !(s.search_ui.open && (!s.searching() || !s.items.is_empty()));
        root = root.children(compose::window(s, &i, focus_inline));
        if let Some(menu) = compose::inline_from_menu(s, &i) {
            root = root.child(menu);
        }
        if let Some(t) = compose::toast(s, &i) {
            root = root.child(t);
        }
        if let Some(t) = toast::toast(s, &i) {
            root = root.child(t);
        } else if let Some(p) = inbox::bulk_progress_pill(s, &i) {
            root = root.child(p);
        } else if let Some(p) = drag::copy_progress(s, &i) {
            root = root.child(p);
        }
        if s.palette.is_some() {
            root = root.children(palette::palette(s, &i));
        }
        if s.account_hud.is_some() {
            root = root.child(account_hud::hud(s, &i));
        }
        if s.shortcuts {
            root = root.children(shortcuts::sheet(s, &i));
        }
        if s.reader.quick_look.is_some() {
            root = root.child(quick_look::overlay(s, &i));
        }
        if s.reader.overflow_open {
            root = root.child(reader_overflow_menu(s, cx, &i));
        }
        root = root.children(onboarding::first_inbox::coach(s, cx, &i));
        if s.sys.cert_inspect.is_some() {
            root = root.children(banners::cert_inspect_sheet(s, &i));
        }
    }
    if s.phase == Phase::Inbox && s.sys.board.is_none() && !s.vault.needs_screen() && !s.onboarding.screen() && s.sys.reauth.is_some() {
        root = root.children(banners::reauth_sheet(s, &i));
    }
    if s.phase == Phase::Inbox
        && s.sys.board.is_none()
        && !s.vault.needs_screen()
        && !s.onboarding.screen()
        && s.settings.is_some()
        && let Some(t) = toast::toast(s, &i)
    {
        root = root.child(t);
    }
    if s.phase == Phase::Inbox && !s.vault.needs_screen() && s.approval.is_some() {
        root = root.children(encryption::approval_sheet(s, &i));
    }
    if s.phase == Phase::Inbox && !s.vault.needs_screen() && s.shared.sheet.is_some() {
        root = root.children(shared_sheet::sheet(s, &i));
    }
    if s.limit.is_some() {
        root = root.children(limit_sheet::sheet(s, &i));
    }
    if s.confirm_sign_out {
        root = root.children(limit_sheet::sign_out_sheet(s, &i));
    }
    if let Some(menu) = context_menu::view(s, &i) {
        root = root.child(menu);
    }
    if let Some(drag_el) = drag::overlay(s, &i) {
        root = root.child(drag_el);
    }
    root
}

/// Anchored `...` overflow menu from the reading-pane toolbar: Quick Look, Reading mode,
/// Expand/collapse thread, Load remote images, and (when narrow) collapsed message actions.
fn reader_overflow_menu(s: &AppState, cx: &mut Cx<AppState>, i: &crate::theme::Ink) -> El {
    use rune::{Align, Side, el, icon, row, text};
    let (_, _, reader_w) = inbox::pane_widths(cx.window_size().0, s.inbox.sidebar_collapsed);
    let compact_tb = reader_w < 430.0;
    let mut menu = col()
        .key("reader-overflow-menu")
        .role("menu")
        .label("More message actions")
        .modal(true, |s: &mut AppState| s.reader.overflow_open = false)
        .w(248.0)
        .py(4.0)
        .fill(i.surface)
        .border(1.0, i.border_strong)
        .shadow(12.0, 32.0, i.shadow)
        .anchored("reader-overflow", Side::Bottom, Align::End, 4.0);

    let item = |key: &str, lbl: &str, ic: &'static rune::Icon, hint: &str| {
        row()
            .key(key)
            .role("menuitem")
            .label(lbl)
            .focusable(true)
            .w_full()
            .h(30.0)
            .px(12.0)
            .gap(10.0)
            .center_y()
            .hover_fill(i.hover)
            .child(icon(ic, 14.0).color(i.muted))
            .child(text(lbl).font(crate::theme::sans(crate::theme::size::SM, 400.0)).color(i.emphasis).grow(1.0))
            .child(text(hint).font(crate::theme::mono(crate::theme::size::XS)).color(i.muted))
    };

    if compact_tb && s.selected_item().is_some() {
        let ra_k = s.keymap.shortcut_string(crate::keys::Command::ReplyAll);
        let fwd_k = s.keymap.shortcut_string(crate::keys::Command::Forward);
        let unread_k = s.keymap.shortcut_string(crate::keys::Command::ToggleRead);
        let move_k = s.keymap.shortcut_string(crate::keys::Command::Move);
        menu = menu
            .child(tooltip::cmd(
                item("ov-reply-all", "Reply all", &crate::icons::REPLY_ALL, &ra_k).on_press(|s: &mut AppState| {
                    s.reader.overflow_open = false;
                    s.open_answer(pm_core::DraftKind::ReplyAll);
                }),
                &s.keymap,
                crate::keys::Command::ReplyAll,
            ))
            .child(tooltip::cmd(
                item("ov-forward", "Forward", &crate::icons::FORWARD, &fwd_k).on_press(|s: &mut AppState| {
                    s.reader.overflow_open = false;
                    s.open_answer(pm_core::DraftKind::Forward);
                }),
                &s.keymap,
                crate::keys::Command::Forward,
            ))
            .child(tooltip::cmd(
                item("ov-unread", "Mark unread", &crate::icons::MAIL, &unread_k).on_press(|s: &mut AppState| {
                    s.reader.overflow_open = false;
                    s.toggle_read();
                }),
                &s.keymap,
                crate::keys::Command::ToggleRead,
            ))
            .child(tooltip::cmd(
                item("ov-move", "Move to", &crate::icons::FOLDER, &move_k).on_press(|s: &mut AppState| {
                    s.reader.overflow_open = false;
                    s.open_move();
                }),
                &s.keymap,
                crate::keys::Command::Move,
            ));
    }

    let reading_k = s.keymap.shortcut_string(crate::keys::Command::ToggleReadingMode);
    menu = menu.child(tooltip::cmd(
        item("ov-reading-mode", crate::keys::Command::ToggleReadingMode.label(), &crate::icons::BOOK_OPEN, &reading_k).on_press(
            |s: &mut AppState| {
                s.reader.overflow_open = false;
                s.toggle_reading_mode();
            },
        ),
        &s.keymap,
        crate::keys::Command::ToggleReadingMode,
    ));
    if !s.body.earlier.is_empty() || s.reader.collapse_gap.is_some() {
        let expand_k = s.keymap.shortcut_string(crate::keys::Command::ToggleExpandThread);
        menu = menu.child(tooltip::cmd(
            item("ov-expand-thread", crate::keys::Command::ToggleExpandThread.label(), &crate::icons::CHEVRON_DOWN, &expand_k).on_press(
                |s: &mut AppState| {
                    s.reader.overflow_open = false;
                    s.toggle_expand_thread();
                },
            ),
            &s.keymap,
            crate::keys::Command::ToggleExpandThread,
        ));
    }
    if !s.reader.file_attachments().is_empty() {
        let ql_k = s.keymap.shortcut_string(crate::keys::Command::QuickLook);
        menu = menu.child(tooltip::cmd(
            item("ov-quick-look", "Quick Look attachments", &crate::icons::PAPERCLIP, &ql_k).on_press(|s: &mut AppState| {
                s.reader.overflow_open = false;
                s.open_quick_look(0);
            }),
            &s.keymap,
            crate::keys::Command::QuickLook,
        ));
    }
    if s.body.blocked_images > 0 && !s.remote_images_allowed() {
        let img_k = s.keymap.shortcut_string(crate::keys::Command::LoadRemoteImages);
        menu = menu.child(tooltip::cmd(
            item("ov-load-images", crate::keys::Command::LoadRemoteImages.label(), &crate::icons::IMAGE, &img_k).on_press(
                |s: &mut AppState| {
                    s.reader.overflow_open = false;
                    s.load_remote_images_once();
                },
            ),
            &s.keymap,
            crate::keys::Command::LoadRemoteImages,
        ));
    }
    el().key("reader-overflow-layer").pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)).child(menu)
}
