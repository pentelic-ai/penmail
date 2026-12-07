//! "Account · 03 Set up encryption" (`MEjKUyafHu`), "Account · 04 New device · Unlock sync"
//! (`G8ZmrMzV87`), and the sheet an unlocked Mac shows when a new one asks to be approved.

use rune::{El, FileDialogOptions, Key, KeyEvent, Tx, col, el, icon, row, text, text_input};

use crate::encryption::{Pairing, Vault};
use crate::icons;
use crate::state::AppState;
use crate::theme::{Ink, mono, sans, size};
use crate::ui::parts::{Size, Tone, button, label, status_plain, window};

fn signed_in_as(s: &AppState) -> String {
    let email = s.me.as_ref().map(|m| m.user.email.clone()).unwrap_or_else(|| "me@alexrivera.example".into());
    format!("Signed in as {email}")
}

fn bullet(i: &Ink, t: &str) -> El {
    row()
        .gap(10.0)
        .items_start()
        .child(el().size(4.0, 4.0).mt(9.0).fill(i.icon))
        .child(text(t).font(sans(size::SM, 400.0).lh(21.0)).color(i.text).wrap().grow(1.0).min_w(0.0))
}

// ───────────────────────────── 03 Set up encryption ─────────────────────────────

fn copy_key(s: &mut AppState, tx: &mut Tx) {
    if let Vault::Setup(st) = &mut s.vault
        && let Some(k) = &st.recovery
    {
        tx.copy(k.display());
        st.copied = true;
        s.fx.copied_at = Some(tx.clock());
    }
}

fn save_key(s: &mut AppState, tx: &mut Tx) {
    let email = s.me.as_ref().map(|m| m.user.email.clone()).unwrap_or_default();
    let Vault::Setup(st) = &s.vault else { return };
    let Some(k) = st.recovery.clone() else { return };
    let opts = FileDialogOptions {
        title: "Save your recovery key".into(),
        file_name: Some("Penmail Recovery Key.txt".into()),
        ..FileDialogOptions::default()
    };
    tx.save_file(opts, move |s: &mut AppState, res, _tx| {
        let path = match res {
            Ok(Some(path)) => path,
            // Cancelled: nothing to do.
            Ok(None) => return,
            Err(e) => {
                if let Vault::Setup(st) = &mut s.vault {
                    st.error =
                        Some(format!("Couldn't open the Save panel ({e}). Use Copy instead and paste it into your password manager."));
                }
                return;
            }
        };
        let body = crate::encryption::recovery_file(&k, &email);
        let ok = std::fs::write(&path, body).is_ok();
        if let Vault::Setup(st) = &mut s.vault {
            if ok {
                st.saved_to = Some(path.display().to_string());
                // Saving it is exactly what the checkbox asks; tick it for them.
                st.saved = true;
                st.error = None;
            } else {
                st.error = Some(format!("Couldn't write {}", path.display()));
            }
        }
    });
}

fn toggle_saved(s: &mut AppState) {
    if let Vault::Setup(st) = &mut s.vault {
        st.saved = !st.saved;
    }
}

fn continue_setup(s: &mut AppState) {
    let Vault::Setup(st) = &mut s.vault else { return };
    if !st.saved || st.busy {
        return;
    }
    st.busy = true;
    st.error = None;
    // The recovery key leaves memory now; the vault key is in the Keychain.
    st.recovery = None;
    if s.sample {
        s.vault = Vault::Ready;
        return;
    }
    crate::sync::finish_setup();
}

fn setup_keys(s: &mut AppState, ev: &KeyEvent, tx: &mut Tx) -> bool {
    if ev.is_command('c') {
        copy_key(s, tx);
        return true;
    }
    if ev.is_command('s') {
        save_key(s, tx);
        return true;
    }
    if ev.key == Key::Enter && !ev.mods.cmd {
        continue_setup(s);
        return true;
    }
    false
}

/// The 6-group grid (canvas `AccRecoveryKeyGrid`): 3 × 2 cells, a small index and the group.
fn grid(i: &Ink, groups: &[String]) -> El {
    let cell = |n: usize, g: &str| {
        row()
            .grow(1.0)
            .w(1.0)
            .h(64.0)
            .px(20.0)
            .gap(16.0)
            .center_y()
            .border_sides([0.0, 0.0, 0.0, if n.is_multiple_of(3) { 0.0 } else { 1.0 }], i.border)
            .child(text(format!("{:02}", n + 1)).font(mono(size::XS)).color(i.muted))
            .child(text(g).font(mono(size::XXL).tracking(4.8)).color(i.ink).selectable(true))
    };
    let mut c = col().key("recovery-grid").role("group").label("Recovery key").w_full().fill(i.bg).border(1.0, i.border_strong);
    for r in 0..2 {
        let mut line = row().w_full().border_sides([if r == 0 { 0.0 } else { 1.0 }, 0.0, 0.0, 0.0], i.border);
        for k in 0..3 {
            let n = r * 3 + k;
            line = line.child(cell(n, groups.get(n).map(String::as_str).unwrap_or("·····")));
        }
        c = c.child(line);
    }
    c
}

/// The square checkbox (canvas `AccCheck`): the box fills over `--dur-row` (`chk-box`) and the
/// tick draws on (`chk-draw`).
fn check(i: &Ink, on: bool) -> El {
    let b = row()
        .key("check-box")
        .size(16.0, 16.0)
        .center()
        .border(1.0, if on { i.accent } else { i.border_strong })
        .fill(if on { i.accent } else { i.subtle })
        .motion(crate::motion::spring(crate::motion::ROW));
    if on { b.child(crate::motion::draw_on(icon(&icons::CHECK, 12.0).color(i.on_accent).key("check-tick"))) } else { b }
}

pub fn setup(s: &AppState, i: &Ink) -> El {
    let Vault::Setup(st) = &s.vault else { return el() };
    let groups = st.recovery.as_ref().map(crate::encryption::groups).unwrap_or_default();
    let tools = row()
        .mt(12.0)
        .w_full()
        .gap(8.0)
        .center_y()
        .child(crate::ui::parts::copy_button(i, "copy-key", "Copy", st.copied, Some("⌘C"), Size::Sm).on_press_tx(copy_key))
        .child(button(i, "save-key", "Save as file", Some("⌘S"), Tone::Ghost, Size::Sm).on_press_tx(save_key))
        .child(el().grow(1.0))
        .child(
            text(match &st.saved_to {
                Some(p) => format!("Saved to {}", p.rsplit('/').next().unwrap_or(p)),
                None if cfg!(feature = "dev") => "The dev build keeps the key in this Mac's login keychain".into(),
                None => "Also kept in your iCloud Keychain".into(),
            })
            .font(mono(size::XS))
            .color(i.muted),
        );
    let warn = col()
        .grow(1.0)
        .w(1.0)
        .pl(24.0)
        .pt(20.0)
        .gap(12.0)
        .border_sides([0.0, 0.0, 0.0, 1.0], i.border)
        .child(label("We can't recover it for you", i.warning))
        .child(bullet(i, "We never see this key and hold no copy of it."))
        .child(bullet(i, "If you lose every device and this key, your synced setup is gone. Your mailboxes are not affected."));
    let protects = col()
        .grow(1.0)
        .w(1.0)
        .pr(24.0)
        .pt(20.0)
        .gap(12.0)
        .child(label("What it protects", i.muted))
        .child(bullet(i, "Identities, signatures, rules, snoozes and settings."))
        .child(bullet(i, "Not your mail. Mail stays with your providers and never touches our servers."));
    let ack = row()
        .key("saved-check")
        .role("checkbox")
        .checked(st.saved)
        .label("I've saved my recovery key")
        .focusable(true)
        .gap(10.0)
        .center_y()
        .on_press(toggle_saved)
        .child(check(i, st.saved))
        .child(text("I've saved my recovery key").font(sans(size::BASE, 400.0)).color(i.emphasis));
    let cont =
        button(i, "setup-continue", if st.busy { "Saving…" } else { "Continue" }, Some("↵"), Tone::Ink, Size::Md).on_press(continue_setup);
    let footer =
        row().mt(40.0).pt(20.0).w_full().justify_between().center_y().border_sides([1.0, 0.0, 0.0, 0.0], i.border).child(ack).child(
            row()
                .gap(16.0)
                .center_y()
                .child(text(if st.saved { "" } else { "Tick the box to continue" }).font(mono(size::XS)).color(i.muted))
                .child(if st.saved && !st.busy {
                    cont
                } else {
                    crate::ui::tooltip::disabled(
                        cont,
                        if st.busy { "Setting up vault…" } else { "Confirm you saved your recovery key first" },
                    )
                }),
        );
    let mut content = col()
        .w_full()
        .max_w(864.0)
        .on_key(setup_keys)
        .child(label(signed_in_as(s), i.muted))
        .child(
            text(if st.fresh { "Start fresh: save your new recovery key" } else { "Save your recovery key" })
                .font(mono(size::XXXL).tracking(-0.64).lh(36.0))
                .color(i.ink)
                .mt(12.0),
        )
        .child(
            text(if st.fresh {
                "This replaces your synced setup with what's on this Mac. Your other Macs will ask for this new key."
            } else {
                "Your setup syncs end-to-end encrypted. This key unlocks it on a new device when no other device is with you."
            })
            .font(sans(size::BASE, 400.0).lh(23.0))
            .color(i.muted)
            .max_w(680.0)
            .wrap()
            .mt(10.0),
        )
        .child(grid(i, &groups).mt(32.0))
        .child(tools)
        .child(row().mt(32.0).w_full().border_sides([1.0, 0.0, 0.0, 0.0], i.border).child(protects).child(warn))
        .child(footer);
    if let Some(e) = &st.error {
        content = content.child(text(e.clone()).font(sans(size::SM, 400.0)).color(i.danger).mt(12.0).wrap());
    }
    let main = col().w_full().items_center().justify_center().px(48.0).pb(24.0).child(content);
    window(
        i,
        "Encrypted sync",
        Some("Step 2 of 3"),
        main,
        status_plain(i, "Key generated on this Mac · We hold no keys", "⌘C copy · ⌘S save"),
    )
}

// ───────────────────────────── 04 New device · Unlock sync ─────────────────────────────

fn unlock_now(s: &mut AppState) {
    let Vault::Unlock(u) = &mut s.vault else { return };
    if u.busy || u.groups_typed() < 6 {
        return;
    }
    u.busy = true;
    u.error = None;
    if !s.sample {
        crate::sync::unlock_with_recovery(u.key.text.clone());
    }
}

fn digit_boxes(i: &Ink, code: &str) -> El {
    let mut r = row().key("pair-code").role("group").label(format!("Code {code}")).gap(8.0).center_y();
    for (n, ch) in code.chars().enumerate() {
        if n == 3 {
            r = r.child(el().w(12.0));
        }
        r = r.child(
            row()
                .size(52.0, 64.0)
                .center()
                .fill(i.bg)
                .border(1.0, i.border_strong)
                .child(text(ch.to_string()).font(mono(size::XXXL)).color(i.ink)),
        );
    }
    r
}

fn small_spinner(i: &Ink) -> El {
    crate::ui::parts::spinner("pair-spinner", crate::ui::parts::Spin::Sm, i.accent)
}

fn card(i: &Ink, ic: &'static rune::Icon, title: &str, tag: Option<&str>, body: El) -> El {
    let mut head = row()
        .h(44.0)
        .px(20.0)
        .gap(10.0)
        .center_y()
        .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
        .child(icon(ic, 16.0).color(i.muted))
        .child(text(title).font(mono(size::SM)).color(i.ink))
        .child(el().grow(1.0));
    if let Some(t) = tag {
        head = head.child(
            row().h(20.0).px(6.0).center().fill(i.accent_soft).border(1.0, i.accent).child(text(t).font(mono(size::XS)).color(i.ink)),
        );
    }
    col().grow(1.0).w(1.0).fill(i.surface).border(1.0, i.border).child(head).child(body.padding(20.0).py(24.0).grow(1.0))
}

pub fn unlock(s: &AppState, i: &Ink) -> El {
    let Vault::Unlock(u) = &s.vault else { return el() };
    let (code_el, foot): (El, El) = match &u.pairing {
        Pairing::Code { code, .. } => (
            digit_boxes(i, code),
            row()
                .gap(10.0)
                .center_y()
                .child(small_spinner(i))
                .child(text("Code shown on your other Mac · choose Approve there").font(mono(size::XS)).color(i.muted)),
        ),
        Pairing::Failed(e) => (
            text(e.clone()).font(sans(size::SM, 400.0)).color(i.warning).wrap(),
            button(i, "pair-retry", "Try again", None, Tone::Ghost, Size::Sm).on_press(|_: &mut AppState| crate::sync::retry_pairing()),
        ),
        Pairing::Opening | Pairing::Waiting => (
            digit_boxes(i, "······"),
            row()
                .gap(10.0)
                .center_y()
                .child(small_spinner(i))
                .child(text("Waiting for one of your Macs with Penmail open").font(mono(size::XS)).color(i.muted)),
        ),
    };
    let approve_body = col()
        .gap(20.0)
        .child(
            text("Open Penmail on a Mac you already use. It shows a request; check the code matches, then choose Approve there.")
                .font(sans(size::SM, 400.0).lh(20.0))
                .color(i.text)
                .wrap(),
        )
        .child(code_el)
        .child(el().grow(1.0))
        .child(row().w_full().pt(16.0).border_sides([1.0, 0.0, 0.0, 0.0], i.border).child(foot));
    let field = text_input(&u.key, mono(size::MD))
        .single_line()
        .key("recovery-input")
        .label("Recovery key")
        .placeholder("K7QFM-2X9PL-4D8RT-…", i.muted)
        .caret_color(i.accent)
        .color(i.ink)
        .w_full()
        .px(12.0)
        .py(9.0)
        .fill(i.subtle)
        .border(1.0, i.border)
        .focus_border(i.accent)
        .focus_ring(3.0, 0.0, i.accent_soft)
        .on_edit(|s: &mut AppState| match &mut s.vault {
            Vault::Unlock(u) => &mut u.key,
            _ => &mut s.search,
        })
        .on_input_key(|s: &mut AppState, ev: &KeyEvent, _: &mut Tx| {
            if ev.key == Key::Enter {
                unlock_now(s);
                return true;
            }
            false
        });
    let typed = u.groups_typed();
    let hint = match &u.error {
        Some(e) => text(e.clone()).font(sans(size::XS, 400.0)).color(i.danger).wrap(),
        None => text(format!("{typed} of 6 groups · not case sensitive")).font(sans(size::XS, 400.0)).color(i.muted),
    };
    let unlock_btn = button(i, "unlock", if u.busy { "Unlocking…" } else { "Unlock" }, None, Tone::Ghost, Size::Md).on_press(unlock_now);
    let key_body = col()
        .gap(20.0)
        .child(
            text("The 6 groups you saved when you set up sync. Dashes and spaces are fine.")
                .font(sans(size::SM, 400.0).lh(20.0))
                .color(i.text)
                .wrap(),
        )
        .child(col().w_full().gap(6.0).child(label("Recovery key", i.muted)).child(field).child(hint))
        .child(el().grow(1.0))
        .child(
            row()
                .w_full()
                .pt(16.0)
                .justify_between()
                .center_y()
                .border_sides([1.0, 0.0, 0.0, 0.0], i.border)
                .child(text("Checked on this Mac only").font(mono(size::XS)).color(i.muted))
                .child(if typed == 6 && !u.busy {
                    unlock_btn
                } else {
                    crate::ui::tooltip::disabled(
                        unlock_btn,
                        if u.busy { "Unlocking vault…" } else { "Enter all 6 groups of your recovery key first" },
                    )
                }),
        );
    let or = col()
        .w(56.0)
        .items_center()
        .gap(10.0)
        .child(el().w(1.0).grow(1.0).fill(i.border))
        .child(label("or", i.muted))
        .child(el().w(1.0).grow(1.0).fill(i.border));
    let cards = row()
        .mt(36.0)
        .w_full()
        .min_h(300.0)
        .child(card(i, &icons::LAPTOP, "Approve from another device", Some("Recommended"), approve_body))
        .child(or)
        .child(card(i, &icons::KEY, "Use your recovery key", None, key_body));
    let note = row()
        .mt(24.0)
        .w_full()
        .py(14.0)
        .px(16.0)
        .gap(12.0)
        .fill(i.subtle)
        .border_sides([1.0, 1.0, 1.0, 2.0], i.border)
        .child(icon(&icons::LOCK, 16.0).color(i.icon))
        .child(
            text("Mailbox passwords and tokens never sync. After unlocking, each mailbox asks you to approve it once on this Mac.")
                .font(sans(size::SM, 400.0))
                .color(i.text)
                .wrap()
                .grow(1.0),
        );
    let fresh = if u.confirm_fresh {
        row()
            .key("fresh-confirm")
            .mt(16.0)
            .w_full()
            .gap(12.0)
            .center_y()
            .py(12.0)
            .px(16.0)
            .border(1.0, i.warning)
            .child(
                text("Start fresh replaces your synced setup with this Mac's. Other Macs will need the new recovery key. Mail isn't touched.")
                    .font(sans(size::SM, 400.0))
                    .color(i.text)
                    .wrap()
                    .grow(1.0),
            )
            .child(button(i, "fresh-cancel", "Cancel", None, Tone::Quiet, Size::Sm).on_press(|s: &mut AppState| {
                if let Vault::Unlock(u) = &mut s.vault {
                    u.confirm_fresh = false;
                }
            }))
            .child(button(i, "fresh-go", "Start fresh", None, Tone::Ink, Size::Sm).on_press(|s: &mut AppState| {
                if s.sample {
                    return;
                }
                crate::sync::start_fresh();
            }))
    } else {
        row().pt(16.0).ml(-12.0).child(
            button(i, "start-fresh", "Lost every device and the key? Start fresh", None, Tone::Quiet, Size::Sm).on_press(
                |s: &mut AppState| {
                    if let Vault::Unlock(u) = &mut s.vault {
                        u.confirm_fresh = true;
                    }
                },
            ),
        )
    };
    let lead = if u.reset_elsewhere {
        "Your setup was reset on another Mac, so this Mac needs the new key. Approve it from that Mac, or enter the new recovery key."
    } else {
        "Your identities, signatures and rules are encrypted. Approve this Mac from a device you already use, or enter your recovery key."
    };
    let content = col()
        .w_full()
        .max_w(1040.0)
        .child(label(format!("{} · {}", signed_in_as(s), crate::state::device_name()), i.muted))
        .child(text("Unlock your synced setup").font(mono(size::XXXL).tracking(-0.64).lh(36.0)).color(i.ink).mt(12.0))
        .child(text(lead).font(sans(size::BASE, 400.0).lh(23.0)).color(i.muted).max_w(720.0).wrap().mt(10.0))
        .child(cards)
        .child(note)
        .child(fresh);
    let main = col().w_full().items_center().justify_center().px(48.0).pb(24.0).child(content).on_escape(|s: &mut AppState, _: &mut Tx| {
        s.confirm_sign_out = true;
    });
    window(i, "Encrypted sync", Some("New device"), main, status_plain(i, "End-to-end encrypted · We hold no keys", "esc sign out"))
}

// ───────────────────────────── approving another Mac ─────────────────────────────

pub fn approval_sheet(s: &AppState, i: &Ink) -> [El; 2] {
    let Some(a) = &s.approval else { return [el(), el()] };
    let answer = |approve: bool| {
        move |s: &mut AppState| {
            if let Some(a) = &mut s.approval {
                a.busy = true;
            }
            if s.sample {
                s.approval = None;
                return;
            }
            crate::sync::answer_approval(approve);
        }
    };
    let body: El = match &a.code {
        Some(code) => col()
            .gap(16.0)
            .child(
                text(format!("Check that {} shows this code. Approve only if they match.", a.device))
                    .font(sans(size::SM, 400.0).lh(20.0))
                    .color(i.text)
                    .wrap(),
            )
            .child(digit_boxes(i, code)),
        None => row()
            .gap(10.0)
            .center_y()
            .child(small_spinner(i))
            .child(text(format!("Getting the code from {}…", a.device)).font(sans(size::SM, 400.0)).color(i.muted)),
    };
    let approve = button(i, "approve-device", "Approve", None, Tone::Ink, Size::Md).on_press(answer(true));
    let panel = col()
        .key("approve-sheet")
        .role("alertdialog")
        .label(format!("Approve {}?", a.device))
        .modal(false, answer(false))
        .w(520.0)
        .fill(i.surface)
        .border(1.0, i.border)
        .shadow(12.0, 32.0, i.shadow)
        .child(
            col()
                .padding(28.0)
                .gap(12.0)
                .child(label("New device", i.muted))
                .child(text(format!("Approve {}?", a.device)).font(mono(size::XXL).tracking(-0.48)).color(i.ink))
                .child(
                    text("It's asking to unlock your synced setup. This Mac sends it the key, end-to-end encrypted.")
                        .font(sans(size::SM, 400.0).lh(20.0))
                        .color(i.muted)
                        .wrap(),
                )
                .child(body.mt(8.0)),
        )
        .child(
            row()
                .w_full()
                .px(28.0)
                .py(14.0)
                .gap(8.0)
                .justify_end()
                .fill(i.bg)
                .border_sides([1.0, 0.0, 0.0, 0.0], i.border)
                .child(button(i, "deny-device", "Deny", None, Tone::Ghost, Size::Md).on_press(answer(false)))
                .child(if a.code.is_some() && !a.busy {
                    approve
                } else {
                    crate::ui::tooltip::disabled(approve, if a.busy { "Approving device…" } else { "Waiting for a device approval code" })
                }),
        );
    crate::motion::overlay(
        "approve-layer",
        i,
        0.55,
        |p| col().items_center().justify_center().child(p),
        panel,
        crate::motion::sheet_in,
        (0.5, 0.5),
    )
}
