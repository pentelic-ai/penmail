//! Settings > Signatures (`settings-06-signatures`):
//! master-detail signature workspace by identity, "No signature" unassigned list,
//! Markdown / Split / Preview editor with formatting bar and live WYSIWYG preview
//! over a quoted reply, "Use on" scope selector, and RFC 3676 insertion rules.

use rune::{Color, El, TextEdit, col, el, icon, row, text, text_input};

use crate::icons;
use crate::settings::{SignatureDoc, SignatureMode, SignatureScope, setting_keys};
use crate::state::AppState;
use crate::theme::{Ink, mono, sans, size};
use crate::ui::parts::{Size, Tone, account_dot, button, icon_button, label, toggle};

use super::{page_header, sec_head, segmented, select_btn, set_row_dense};

fn hue_for_email(s: &AppState, email: &str) -> u8 {
    s.accounts
        .iter()
        .find(|a| a.email.eq_ignore_ascii_case(email) || a.aliases.iter().any(|al| al.eq_ignore_ascii_case(email)))
        .map(|a| a.color)
        .unwrap_or(0)
}

pub(super) fn start_new_signature(s: &mut AppState) {
    let default_email = s
        .accounts
        .iter()
        .find(|a| !s.prefs.signatures.iter().any(|sg| sg.account_email.eq_ignore_ascii_case(&a.email)))
        .or_else(|| s.accounts.first())
        .map(|a| (a.label().to_owned(), a.email.clone()))
        .unwrap_or_else(|| ("New signature".into(), "alex@northwind.example".into()));
    let id = pm_crypto::random_token(6).unwrap_or_else(|_| format!("sig-{}", s.prefs.signatures.len() + 1));
    let doc = SignatureDoc {
        id: id.clone(),
        name: default_email.0.clone(),
        account_email: default_email.1.clone(),
        body: format!("**{}**\n{}", default_email.0, default_email.1),
        scope: SignatureScope::NewAndReplies,
        note: String::new(),
        updated_at: Some(s.now_secs()),
    };
    s.prefs.signatures.push(doc.clone());
    if let Some(st) = &mut s.settings {
        st.select_signature(&doc);
    }
    persist_signatures(s, Some(&doc));
}

fn create_signature_for(s: &mut AppState, name: String, email: String) {
    let id = pm_crypto::random_token(6).unwrap_or_else(|_| format!("sig-{}", s.prefs.signatures.len() + 1));
    let doc = SignatureDoc {
        id,
        name: name.clone(),
        account_email: email.clone(),
        body: format!("**{name}**\n{email}"),
        scope: SignatureScope::NewAndReplies,
        note: String::new(),
        updated_at: Some(s.now_secs()),
    };
    s.prefs.signatures.push(doc.clone());
    if let Some(st) = &mut s.settings {
        st.select_signature(&doc);
    }
    persist_signatures(s, Some(&doc));
}

fn persist_signatures(s: &AppState, changed: Option<&SignatureDoc>) {
    if s.sample {
        return;
    }
    crate::worker::save_setting(setting_keys::SIGNATURES, s.prefs.signatures.clone());
    if let Some(sig) = changed
        && let Some(acct) = s.accounts.iter().find(|a| {
            a.email.eq_ignore_ascii_case(&sig.account_email) || a.aliases.iter().any(|al| al.eq_ignore_ascii_case(&sig.account_email))
        })
    {
        crate::worker::upsert_identity(pm_core::Identity {
            id: 0,
            account: acct.id.clone(),
            email: sig.account_email.clone(),
            name: acct.display_name.clone(),
            signature: Some(sig.body.clone()),
            is_default: acct.email.eq_ignore_ascii_case(&sig.account_email),
        });
    }
}

fn sync_editor_to_active(s: &mut AppState) {
    let Some(active_id) = s.settings.as_ref().and_then(|st| st.sig_selected.clone()) else { return };
    let body = s.settings.as_ref().map(|st| st.sig_body.text.clone()).unwrap_or_default();
    let now = s.now_secs();
    let mut changed = None;
    if let Some(sig) = s.prefs.signatures.iter_mut().find(|sg| sg.id == active_id)
        && sig.body != body
    {
        sig.body = body;
        sig.updated_at = Some(now);
        changed = Some(sig.clone());
    }
    if let Some(doc) = changed {
        persist_signatures(s, Some(&doc));
    }
}

fn edit_sig_body(s: &mut AppState) -> &mut TextEdit {
    let AppState { settings, search, .. } = s;
    match settings.as_mut() {
        Some(st) => &mut st.sig_body,
        None => search,
    }
}

fn insert_snippet(s: &mut AppState, snippet: &str) {
    if let Some(st) = &mut s.settings {
        let mut next = st.sig_body.text.clone();
        if !next.is_empty() && !next.ends_with('\n') && !snippet.starts_with('\n') {
            next.push(' ');
        }
        next.push_str(snippet);
        st.sig_body = TextEdit::new(next).with_return_inserts_newline(true);
    }
    sync_editor_to_active(s);
}

fn delete_active_signature(s: &mut AppState) {
    let Some(active_id) = s.settings.as_ref().and_then(|st| st.sig_selected.clone()) else { return };
    s.prefs.signatures.retain(|sg| sg.id != active_id);
    if let Some(st) = &mut s.settings {
        if let Some(first) = s.prefs.signatures.first() {
            st.select_signature(first);
        } else {
            st.sig_selected = None;
            st.sig_body = TextEdit::new("").with_return_inserts_newline(true);
        }
    }
    persist_signatures(s, None);
    s.notice = Some(("Deleted signature".into(), false));
}

/// Renders one line of Markdown (`**bold**`, `*italic*`, `` `code` ``, `[label](url)`, `---`)
/// into native Rune elements for the live WYSIWYG preview.
fn render_markdown_line(i: &Ink, line: &str) -> El {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return el().h(6.0);
    }
    if trimmed == "---" || trimmed == "***" {
        return el().w_full().h(1.0).my(4.0).fill(i.border);
    }
    let mut r = row().w_full().min_w(0.0).gap(0.0).flex_wrap().center_y();
    let bytes = line.as_bytes();
    let mut pos = 0usize;
    let mut plain = String::new();

    let flush = |r: El, buf: &mut String| -> El {
        if buf.is_empty() {
            return r;
        }
        let chunk = std::mem::take(buf);
        r.child(text(chunk).font(sans(size::SM, 400.0).lh(20.0)).color(i.muted))
    };

    while pos < bytes.len() {
        let rest = &line[pos..];
        if let Some(after) = rest.strip_prefix("**")
            && let Some(end) = after.find("**")
        {
            r = flush(r, &mut plain);
            r = r.child(text(&after[..end]).font(sans(size::MD, 600.0).lh(20.0)).color(i.ink));
            pos += 2 + end + 2;
            continue;
        }
        if let Some(after) = rest.strip_prefix('[')
            && let Some(close_br) = after.find("](")
            && let Some(close_p) = after[close_br + 2..].find(')')
        {
            r = flush(r, &mut plain);
            let label_txt = &after[..close_br];
            r = r.child(text(label_txt).font(sans(size::SM, 400.0).lh(20.0)).color(i.accent));
            pos += 1 + close_br + 2 + close_p + 1;
            continue;
        }
        if let Some(after) = rest.strip_prefix('`')
            && let Some(end) = after.find('`')
        {
            r = flush(r, &mut plain);
            r = r.child(row().px(4.0).fill(i.bg).border(1.0, i.border).child(text(&after[..end]).font(mono(size::XS)).color(i.emphasis)));
            pos += 1 + end + 1;
            continue;
        }
        if let Some(after) = rest.strip_prefix('*')
            && let Some(end) = after.find('*')
            && end > 0
        {
            r = flush(r, &mut plain);
            r = r.child(text(&after[..end]).font(sans(size::SM, 400.0).lh(20.0)).color(i.emphasis));
            pos += 1 + end + 1;
            continue;
        }
        let ch = rest.chars().next().unwrap_or(' ');
        plain.push(ch);
        pos += ch.len_utf8();
    }
    flush(r, &mut plain)
}

fn fmt_btn(i: &Ink, key: &str, title: &str, ic: &'static rune::Icon, snippet: &'static str) -> El {
    row()
        .key(key)
        .role("button")
        .label(title)
        .help(title)
        .focusable(true)
        .size(24.0, 24.0)
        .center()
        .hover_fill(i.hover)
        .on_press(move |s: &mut AppState| insert_snippet(s, snippet))
        .child(icon(ic, 14.0).color(i.muted))
}

pub(super) fn signatures(s: &AppState, i: &Ink, narrow: bool) -> El {
    let Some(st) = &s.settings else { return el() };
    let active_sig =
        st.sig_selected.as_ref().and_then(|id| s.prefs.signatures.iter().find(|sg| &sg.id == id)).or_else(|| s.prefs.signatures.first());

    // Left column: By identity + No signature
    let mut left_list = col().w_full().child(
        row()
            .w_full()
            .pb(8.0)
            .justify_between()
            .items_end()
            .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
            .child(label("By identity", i.muted))
            .child(text(format!("{} active", s.prefs.signatures.len())).font(mono(size::XS)).color(i.muted)),
    );

    for sg in &s.prefs.signatures {
        let on = active_sig.is_some_and(|a| a.id == sg.id);
        let hue = hue_for_email(s, &sg.account_email);
        let sub = if sg.note.is_empty() { sg.scope.label().to_owned() } else { format!("{} · {}", sg.note, sg.scope.label()) };
        let doc = sg.clone();
        left_list =
            left_list.child(
                col()
                    .key(format!("sig-item-{}", sg.id))
                    .role("button")
                    .label(sg.name.clone())
                    .focusable(true)
                    .w_full()
                    .px(8.0)
                    .py(10.0)
                    .gap(4.0)
                    .fill(if on { i.accent_soft } else { Color::TRANSPARENT })
                    .hover_fill(if on { i.accent_soft } else { i.hover })
                    .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
                    .child(el().pin(Some(0.0), Some(0.0), None, Some(0.0)).w(2.0).fill(if on { i.accent } else { Color::TRANSPARENT }))
                    .on_press(move |s: &mut AppState| {
                        sync_editor_to_active(s);
                        if let Some(st) = &mut s.settings {
                            st.select_signature(&doc);
                        }
                    })
                    .child(text(sg.name.clone()).font(sans(size::MD, 500.0)).color(if on { i.ink } else { i.emphasis }).truncate())
                    .child(
                        row().gap(7.0).center_y().child(account_dot(hue, 6.0)).child(
                            text(sg.account_email.clone()).font(mono(size::XS)).color(if on { i.emphasis } else { i.text }).truncate(),
                        ),
                    )
                    .child(text(sub).font(mono(size::XS)).color(if on { i.text } else { i.muted }).truncate()),
            );
    }

    let unassigned: Vec<&pm_core::Account> =
        s.accounts.iter().filter(|a| !s.prefs.signatures.iter().any(|sg| sg.account_email.eq_ignore_ascii_case(&a.email))).collect();
    let mut no_sig = col().w_full().pt(14.0).gap(8.0).border_sides([1.0, 0.0, 0.0, 0.0], i.border).child(
        row()
            .w_full()
            .justify_between()
            .child(label("No signature", i.muted))
            .child(text(unassigned.len().to_string()).font(mono(size::XS)).color(i.muted)),
    );
    let mut un_rows = col().w_full().gap(5.0);
    for a in unassigned {
        let nm = a.label().to_owned();
        let em = a.email.clone();
        un_rows = un_rows.child(
            row()
                .key(format!("sig-unassigned-{}", a.id))
                .role("button")
                .label(format!("Add signature for {}", a.email))
                .focusable(true)
                .gap(7.0)
                .py(2.0)
                .center_y()
                .hover_fill(i.hover)
                .on_press(move |s: &mut AppState| create_signature_for(s, nm.clone(), em.clone()))
                .child(account_dot(a.color, 6.0))
                .child(text(a.email.clone()).font(mono(size::XS)).color(i.muted).truncate()),
        );
    }
    no_sig = no_sig.child(un_rows);

    let left_col = col()
        .w(if narrow { 164.0 } else { 244.0 })
        .pr(10.0)
        .pb(14.0)
        .gap(16.0)
        .border_sides([0.0, 1.0, 0.0, 0.0], i.border)
        .child(left_list)
        .child(el().grow(1.0))
        .child(no_sig);

    // Right column: Editor + Live WYSIWYG Preview
    let right_col = if let Some(sig) = active_sig {
        let hue = hue_for_email(s, &sig.account_email);
        let body_text = if st.sig_selected.as_deref() == Some(sig.id.as_str()) { st.sig_body.text.as_str() } else { sig.body.as_str() };
        let line_count = body_text.lines().count().max(1);
        let char_count = body_text.chars().count();

        let mode_seg = segmented(
            i,
            "sig-mode",
            vec![
                (
                    "sig-mode-md",
                    "Markdown",
                    st.sig_mode == SignatureMode::Markdown,
                    Box::new(|s: &mut AppState| {
                        if let Some(st) = &mut s.settings {
                            st.sig_mode = SignatureMode::Markdown;
                        }
                    }),
                ),
                (
                    "sig-mode-split",
                    "Split",
                    st.sig_mode == SignatureMode::Split,
                    Box::new(|s: &mut AppState| {
                        if let Some(st) = &mut s.settings {
                            st.sig_mode = SignatureMode::Split;
                        }
                    }),
                ),
                (
                    "sig-mode-prev",
                    "Preview",
                    st.sig_mode == SignatureMode::Preview,
                    Box::new(|s: &mut AppState| {
                        if let Some(st) = &mut s.settings {
                            st.sig_mode = SignatureMode::Preview;
                        }
                    }),
                ),
            ],
            true,
        );

        let top_bar = row()
            .w_full()
            .justify_between()
            .center_y()
            .gaps(8.0, 12.0)
            .flex_wrap()
            .child(
                row()
                    .grow(1.0)
                    .gap(10.0)
                    .center_y()
                    .min_w(0.0)
                    .child(text(sig.name.clone()).font(mono(size::LG)).color(i.ink).truncate())
                    .child(
                        row()
                            .h(22.0)
                            .px(8.0)
                            .gap(6.0)
                            .shrink()
                            .min_w(0.0)
                            .center_y()
                            .fill(i.subtle)
                            .border(1.0, i.border)
                            .child(account_dot(hue, 6.0))
                            .child(text(sig.account_email.clone()).font(mono(size::XS)).color(i.emphasis).truncate()),
                    ),
            )
            .child(
                row()
                    .gap(8.0)
                    .shrink_by(0.0)
                    .center_y()
                    .child(mode_seg)
                    .child(icon_button(i, "sig-delete", "Delete signature", &icons::TRASH_2).on_press(delete_active_signature)),
            );

        let mut ln_col = col().w(20.0).gap(0.0).pt(12.0).pl(10.0);
        for n in 1..=line_count.max(3) {
            ln_col = ln_col.child(text(n.to_string()).font(mono(size::XS).lh(20.0)).color(i.muted));
        }

        let editor = col()
            .key("sig-editor-box")
            .w_full()
            .fill(i.bg)
            .border(1.0, i.accent)
            .border_layout()
            .child(
                row()
                    .w_full()
                    .h(32.0)
                    .px(10.0)
                    .gap(2.0)
                    .center_y()
                    .fill(i.subtle)
                    .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
                    .child(fmt_btn(i, "sig-fmt-bold", "Bold", &icons::BOLD, "**bold**"))
                    .child(fmt_btn(i, "sig-fmt-italic", "Italic", &icons::ITALIC, "*italic*"))
                    .child(fmt_btn(i, "sig-fmt-link", "Link", &icons::LINK_2, "[example.com](https://example.com)"))
                    .child(fmt_btn(i, "sig-fmt-code", "Inline code", &icons::CODE, "`code`"))
                    .child(fmt_btn(i, "sig-fmt-hr", "Horizontal rule", &icons::MINUS, "\n---\n"))
                    .child(el().grow(1.0))
                    .child(
                        text(format!("MARKDOWN · {line_count} LINES · {char_count} CHARS")).font(mono(size::XS)).color(i.muted).truncate(),
                    ),
            )
            .child(
                row().w_full().items_start().child(ln_col).child(crate::ui::markdown_raw::apply_to_input(
                    text_input(&st.sig_body, mono(size::XS).lh(20.0))
                        .key("sig-markdown-input")
                        .label("Signature markdown")
                        .placeholder("**Your Name** · Role", i.muted)
                        .caret_color(i.accent)
                        .color(i.emphasis)
                        .grow(1.0)
                        .min_w(0.0)
                        .min_h(if st.sig_mode == SignatureMode::Markdown { 220.0 } else { 88.0 })
                        .px(10.0)
                        .py(12.0)
                        .on_edit(|s: &mut AppState| {
                            // Keep signature body synced on every keystroke.
                            let active_id = s.settings.as_ref().and_then(|st| st.sig_selected.clone());
                            let txt = s.settings.as_ref().map(|st| st.sig_body.text.clone()).unwrap_or_default();
                            if let Some(id) = active_id
                                && let Some(sg) = s.prefs.signatures.iter_mut().find(|x| x.id == id)
                            {
                                sg.body = txt;
                            }
                            edit_sig_body(s)
                        }),
                    &st.sig_body.text,
                    i,
                    20.0,
                    "sig-md",
                )),
            );

        // Build live rendered signature lines
        let mut rendered_sig = col().w_full().gap(4.0);
        if s.prefs.sig_delimiter {
            rendered_sig = rendered_sig.child(text("--").font(mono(size::XS)).color(i.muted));
        }
        for line in body_text.lines() {
            rendered_sig = rendered_sig.child(render_markdown_line(i, line));
        }

        let quoted_reply = col()
            .w_full()
            .pl(10.0)
            .gap(2.0)
            .border_sides([0.0, 0.0, 0.0, 2.0], i.border_strong)
            .child(text("On Mon, Dec 5 at 8:47 AM, Jordan Lee wrote:").font(mono(size::XS)).color(i.muted))
            .child(
                text("Thanks Alex, the two new hires start Monday. Could you set them up with the same permissions as Casey?")
                    .font(sans(size::XS, 400.0).lh(17.0))
                    .color(i.muted)
                    .wrap(),
            );

        let mut preview_body = col().w_full().grow(1.0).px(18.0).py(16.0).gap(14.0).child(
            text(
                "Thanks Jordan, both new hire accounts are provisioned with Casey's exact portal permissions and ready for Monday morning.",
            )
            .font(sans(size::MD, 400.0).lh(21.0))
            .color(i.emphasis)
            .wrap(),
        );
        if s.prefs.sig_above_quote {
            preview_body = preview_body.child(rendered_sig).child(el().grow(1.0)).child(quoted_reply);
        } else {
            preview_body = preview_body.child(quoted_reply).child(rendered_sig);
        }

        let preview = col()
            .key("sig-preview-box")
            .w_full()
            .grow(1.0)
            .min_h(210.0)
            .fill(i.subtle)
            .border(1.0, i.border)
            .child(
                row()
                    .w_full()
                    .h(32.0)
                    .px(12.0)
                    .gap(8.0)
                    .justify_between()
                    .center_y()
                    .fill(i.bg)
                    .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
                    .child(label("WYSIWYG preview", i.emphasis).shrink_by(0.0))
                    .child(text("Inter 14px · Dark & light safe").font(mono(size::XS)).color(i.muted).min_w(0.0).truncate()),
            )
            .child(preview_body);

        let scope_id = sig.id.clone();
        let scope_menu = if st.sig_scope_menu {
            let mut m = row().gap(6.0).ml(8.0);
            for (n, sc) in SignatureScope::ALL.into_iter().enumerate() {
                let sid = scope_id.clone();
                m = m.child(
                    button(i, &format!("sig-sc-{n}"), sc.label(), None, if sig.scope == sc { Tone::Accent } else { Tone::Ghost }, Size::Sm)
                        .on_press(move |s: &mut AppState| {
                            if let Some(doc) = s.prefs.signatures.iter_mut().find(|x| x.id == sid) {
                                doc.scope = sc;
                            }
                            if let Some(st) = &mut s.settings {
                                st.sig_scope_menu = false;
                            }
                            persist_signatures(s, None);
                        }),
                );
            }
            m
        } else {
            el()
        };

        let scope_bar = row()
            .w_full()
            .pt(2.0)
            .gap(12.0)
            .justify_between()
            .center_y()
            .child(
                row()
                    .gap(8.0)
                    .center_y()
                    .child(label("Use on", i.muted))
                    .child(select_btn(i, "sig-scope-sel", sig.scope.label(), None, true).on_press(|s: &mut AppState| {
                        if let Some(st) = &mut s.settings {
                            st.sig_scope_menu = !st.sig_scope_menu;
                        }
                    }))
                    .child(scope_menu),
            )
            .child(text("Saved automatically · 4s ago").font(mono(size::XS)).color(i.muted).truncate());

        let mut rc = col().grow(1.0).min_w(0.0).pl(24.0).pb(14.0).gap(14.0).child(top_bar);
        if st.sig_mode != SignatureMode::Preview {
            rc = rc.child(editor);
        }
        if st.sig_mode != SignatureMode::Markdown {
            rc = rc.child(preview);
        }
        rc.child(scope_bar)
    } else {
        col()
            .grow(1.0)
            .min_w(0.0)
            .pl(24.0)
            .py(40.0)
            .items_center()
            .gap(10.0)
            .child(text("No signature selected").font(mono(size::MD)).color(i.ink))
            .child(button(i, "sig-create-empty", "Create first signature", None, Tone::Ink, Size::Sm).on_press(start_new_signature))
    };

    let workspace = row().w_full().items_stretch().border_sides([0.0, 0.0, 1.0, 0.0], i.border).child(left_col).child(right_col);

    let insertion_sec = col()
        .w_full()
        .child(sec_head(i, "Insertion behavior", "Global composer defaults"))
        .child(set_row_dense(
            i,
            "Include RFC 3676 signature delimiter (--)",
            "Auto-prepends standard -- so mail clients collapse signatures when quoting.",
            toggle(i, "sig-delim-toggle", "Include RFC 3676 signature delimiter", s.prefs.sig_delimiter).on_press(|s: &mut AppState| {
                s.prefs.sig_delimiter = !s.prefs.sig_delimiter;
                if !s.sample {
                    crate::worker::save_setting(
                        setting_keys::SIG_OPTIONS,
                        serde_json::json!({ "delimiter": s.prefs.sig_delimiter, "above_quote": s.prefs.sig_above_quote }),
                    );
                }
            }),
        ))
        .child(set_row_dense(
            i,
            "Insert above quoted text on replies",
            "Keep your signature immediately below your new response instead of the bottom of the thread.",
            toggle(i, "sig-above-toggle", "Insert above quoted text on replies", s.prefs.sig_above_quote).on_press(|s: &mut AppState| {
                s.prefs.sig_above_quote = !s.prefs.sig_above_quote;
                if !s.sample {
                    crate::worker::save_setting(
                        setting_keys::SIG_OPTIONS,
                        serde_json::json!({ "delimiter": s.prefs.sig_delimiter, "above_quote": s.prefs.sig_above_quote }),
                    );
                }
            }),
        ));

    col()
        .w_full()
        .gap(16.0)
        .child(page_header(
            i,
            "",
            "Signatures",
            "Write clean Markdown signatures per identity. Penmail emits minimal HTML with automatic plain-text fallback.",
            button(i, "sig-new-btn", "New signature", Some("⌘N"), Tone::Ink, Size::Sm).on_press(start_new_signature),
        ))
        .child(workspace)
        .child(insertion_sec)
}
