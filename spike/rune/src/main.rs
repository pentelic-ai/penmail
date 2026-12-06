//! Penmail feasibility spike on Rune.
//!
//! One app, two windows sharing one state:
//! - **Mail** (primary): sidebar | 10,000-row virtual message list | reader. The reader pane is
//!   an empty Rune slot that a native, sandboxed `WKWebView` is laid over (see
//!   `reader_webview.rs`). Drag either splitter; ⌘\ collapses the sidebar.
//! - **Compose** (shared secondary window, ⌘N): To / Subject fields and a multi-line rich body on
//!   rune-kit `TextInput` / `TextArea` with IME and spellcheck.
//!
//! Keys in the list: ↑/↓ or j/k move the selection, Tab moves focus list → reader webview →
//! back. `F` (or `--fling`) runs a timed fling benchmark through the list and prints p50/p95.
//!
//! Headless: `penmail-spike --snap shots/mail.png --size 1280x800 --settle`,
//! `--window compose --snap shots/compose.png`, `--tree`, `--script`. The webview is native, so
//! headless snaps show only the dark slot where it goes.

mod data;
#[cfg(target_os = "macos")]
mod perf;
#[cfg(target_os = "macos")]
mod reader_webview;
mod theme;

use std::borrow::Cow;

use rune::{
    AppSpec, Cursor, Cx, El, GrowthSpec, Key, KeyEvent, ScrollSpec, SharedWindowSpec, TextEdit, Tx, WakeKey, col, el,
    memo, row, text,
};
use rune_kit::{TextArea, TextInput};

use data::Msg;
use theme::{BODY, BODY_MED, HEAD, HEAD_LG, Ink, MONO_SM, SMALL, ink};

const ROW_H: f32 = 72.0;
const SIDEBAR_MIN: f32 = 160.0;
const LIST_MIN: f32 = 280.0;
const FLING_KEY: WakeKey = WakeKey::new(1);

pub struct State {
    msgs: Vec<Msg>,
    selected: usize,
    /// Which message the webview shows; `poll` loads when `selected` moves past it.
    shown: Option<usize>,
    sidebar_w: f32,
    sidebar_open: bool,
    list_w: f32,
    folder: usize,
    /// Mirrors whether the native webview is AppKit's first responder (for the focus ring).
    reader_focused: bool,
    // Compose
    to: TextEdit,
    subject: TextEdit,
    body: TextEdit,
    compose_open: bool,
    // Fling benchmark
    fling: Option<Fling>,
    perf_line: Option<String>,
}

struct Fling {
    started: f64,
    remaining: u32,
}

fn init() -> State {
    let mut body = TextEdit::from_html(
        "<p>Hi Priya,</p><p>Thursday works. I'll bring the draft numbers; the totals on page three \
         still need a second look. Teh hiring plan is attached as discused.</p><p>Thanks,<br>Sam</p>",
    );
    body.set_caret(0);
    State {
        msgs: data::mailbox(10_000),
        selected: 0,
        shown: None,
        sidebar_w: 200.0,
        sidebar_open: true,
        list_w: 380.0,
        folder: 0,
        reader_focused: false,
        to: TextEdit::new("priya@northwind.example"),
        subject: TextEdit::new("Re: Quarterly review"),
        body,
        compose_open: true,
        fling: None,
        perf_line: None,
    }
}

// ───────────────────────────── sidebar ─────────────────────────────

const FOLDERS: [(&str, &str); 6] =
    [("Inbox", "10,000"), ("Needs reply", "12"), ("Snoozed", "3"), ("Sent", ""), ("Drafts", "1"), ("Archive", "")];

fn sidebar(s: &State, i: &Ink) -> El {
    let mut list = col().key("folders").role("list").label("Mailboxes").focus_group().gap(1.0).px(8.0);
    for (n, (name, count)) in FOLDERS.iter().enumerate() {
        let on = s.folder == n;
        list = list.child(
            row()
                .key(format!("folder-{n}"))
                .role("listitem")
                .label(*name)
                .focusable(true)
                .focus_selected(on)
                .h(28.0)
                .px(10.0)
                .center_y()
                .justify_between()
                .fill(if on { i.selected } else { rune::Color::TRANSPARENT })
                .hover_fill(i.raised)
                .on_press(move |s: &mut State| s.folder = n)
                .child(text(*name).font(BODY).color(if on { i.text } else { i.muted }))
                .child(text(*count).font(MONO_SM).color(i.faint)),
        );
    }
    col()
        .key("sidebar")
        .role("navigation")
        .label("Sidebar")
        .w(s.sidebar_w)
        .h_full()
        .min_h(0.0)
        .clip_soft(0.0)
        .fill(i.window)
        .child(row().h(38.0).w_full().window_drag())
        .child(text("PENMAIL").font(HEAD).color(i.faint).px(18.0).pb(10.0))
        .child(list)
}

// ───────────────────────────── list ─────────────────────────────

fn msg_row(s: &State, idx: usize) -> El {
    let i = ink();
    let m = &s.msgs[idx];
    let on = idx == s.selected;
    let id = m.id.clone();
    memo(&m.id, (on, m.unread, s.reader_focused && on), || {
        let dot = el().size(6.0, 6.0).fill(if m.unread { i.accent } else { rune::Color::TRANSPARENT });
        col()
            .role("listitem")
            .label(format!("{}, {}, {}", m.sender, m.subject, m.time))
            .focusable(true)
            .focus_selected(on)
            .w_full()
            .h(ROW_H)
            .px(14.0)
            .py(10.0)
            .gap(3.0)
            .fill(if on { i.selected } else { i.pane })
            .hover_fill(if on { i.selected } else { i.raised })
            .border_sides([0.0, 0.0, 1.0, if on { 2.0 } else { 0.0 }], if on { i.accent } else { i.hairline })
            .on_press_tx(move |s: &mut State, tx: &mut Tx| {
                if let Some(n) = s.msgs.iter().position(|m| m.id == id) { select(s, n, tx) }
            })
            .child(
                row()
                    .w_full()
                    .center_y()
                    .gap(8.0)
                    .child(dot)
                    .child(text(m.sender.clone()).font(if m.unread { BODY_MED } else { BODY }).color(i.text).truncate().grow(1.0))
                    .child(text(m.time.clone()).font(MONO_SM).color(i.faint)),
            )
            .child(text(m.subject.clone()).font(BODY).color(if m.unread { i.text } else { i.muted }).truncate().pl(14.0))
            .child(text(m.snippet.clone()).font(SMALL).color(i.faint).truncate().pl(14.0))
    })
}

fn message_list(s: &State, i: &Ink) -> El {
    let header = row()
        .h(38.0)
        .w_full()
        .px(14.0)
        .center_y()
        .justify_between()
        .window_drag()
        .border_sides([0.0, 0.0, 1.0, 0.0], i.hairline)
        .child(text(FOLDERS[s.folder].0.to_uppercase()).font(HEAD).color(i.muted))
        .child(text(format!("{} / {}", s.selected + 1, s.msgs.len())).key("position").font(MONO_SM).color(i.faint));
    let rows = col()
        .key("rows")
        .role("list")
        .label("Messages")
        .w_full()
        .growth(GrowthSpec::default())
        .virtual_rows(s.msgs.len(), ROW_H, |s: &State, i| Cow::Borrowed(s.msgs[i].id.as_str()), msg_row)
        .reveal_selected(true)
        .virtual_selected_row(Some(s.msgs[s.selected].id.as_str()))
        .on_key(list_key);
    col()
        .key("list-pane")
        .w(s.list_w)
        .h_full()
        .min_h(0.0)
        .fill(i.pane)
        .child(header)
        .child(col().key("list-scroll").w_full().grow(1.0).min_h(0.0).scroll(ScrollSpec { stick_bottom: false }).child(rows))
        .child(
            row()
                .h(24.0)
                .w_full()
                .px(14.0)
                .center_y()
                .border_sides([1.0, 0.0, 0.0, 0.0], i.hairline)
                .child(text(s.perf_line.clone().unwrap_or_else(|| "F: fling benchmark".into())).key("perf").font(MONO_SM).color(i.faint).truncate()),
        )
}

fn select(s: &mut State, n: usize, tx: &mut Tx) {
    s.selected = n.min(s.msgs.len() - 1);
    s.msgs[s.selected].unread = false;
    tx.focus(s.msgs[s.selected].id.clone(), true);
}

/// ↑/↓/j/k move the selection; Tab hands focus to the reader webview.
fn list_key(s: &mut State, ev: &KeyEvent, tx: &mut Tx) -> bool {
    let plain = !ev.mods.cmd && !ev.mods.ctrl && !ev.mods.alt;
    match &ev.key {
        Key::Down => select(s, s.selected + 1, tx),
        Key::Up => select(s, s.selected.saturating_sub(1), tx),
        Key::Text(t) if plain && t == "j" => select(s, s.selected + 1, tx),
        Key::Text(t) if plain && t == "k" => select(s, s.selected.saturating_sub(1), tx),
        Key::Home => select(s, 0, tx),
        Key::End => select(s, s.msgs.len() - 1, tx),
        Key::Tab if !ev.mods.shift => return focus_reader(s, tx),
        _ => return false,
    }
    true
}

fn focus_reader(s: &mut State, tx: &mut Tx) -> bool {
    #[cfg(target_os = "macos")]
    if reader_webview::focus() {
        s.reader_focused = true;
        tx.blur();
        return true;
    }
    let _ = (s, tx);
    false
}

// ───────────────────────────── reader ─────────────────────────────

fn reader(s: &State, i: &Ink) -> El {
    let m = &s.msgs[s.selected];
    let head = col()
        .key("reader-head")
        .w_full()
        .px(24.0)
        .pt(14.0)
        .pb(12.0)
        .gap(6.0)
        .window_drag()
        .border_sides([0.0, 0.0, 1.0, 0.0], i.hairline)
        .child(text(m.subject.clone()).font(HEAD_LG).color(i.text).truncate())
        .child(
            row()
                .gap(8.0)
                .child(text(m.sender.clone()).font(BODY_MED).color(i.text))
                .child(text(format!("<{}>", m.address)).font(SMALL).color(i.muted))
                .child(el().grow(1.0))
                .child(text(m.time.clone()).font(MONO_SM).color(i.faint)),
        );
    // The native webview is laid over this slot. `App::on_frame_drawn` (see `main`) copies the
    // slot's *drawn* rect to the webview after every drawn frame, so it follows window resize,
    // splitter drags and springs mid-flight (sidebar collapse). An earlier version also used
    // `on_layout_tx`, which reports the layout *target*: mixing the two made the webview jump to
    // the end of a spring for one frame and then back.
    let slot = el()
        .key("reader-slot")
        .role("document")
        .label("Message body")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .fill(theme::c("#ffffff"))
        .border(if s.reader_focused { 1.0 } else { 0.0 }, i.accent);
    col().key("reader").grow(1.0).h_full().min_w(0.0).min_h(0.0).fill(i.pane).child(head).child(
        // 1pt inset so the hairline focus border around the slot stays visible over the webview.
        col().w_full().grow(1.0).min_h(0.0).padding(if s.reader_focused { 1.0 } else { 0.0 }).child(slot),
    )
}

// ───────────────────────────── splitters ─────────────────────────────

fn splitter(key: &'static str, label: &'static str, i: &Ink, on_drag: fn(&mut State, f32)) -> El {
    el().key(key)
        .role("separator")
        .label(label)
        .w(5.0)
        .h_full()
        .ml(-2.0)
        .mr(-2.0)
        .cursor(Cursor::ResizeEw)
        .child(el().w(1.0).h_full().ml(2.0).fill(i.hairline))
        .on_drag(move |s: &mut State, d: &mut rune::Drag, tx: &mut Tx| {
            if d.phase == rune::Phase::Down { d.data = 0.0; }
            let step = d.dx - d.data;
            d.data = d.dx;
            on_drag(s, step);
            tx.instant();
        })
}

fn view(s: &State, cx: &mut Cx<State>) -> El {
    let i = ink();
    let (w, _) = cx.window_size();
    let mut body = row().key("panes").w_full().grow(1.0).min_h(0.0);
    if s.sidebar_open {
        body = body
            .child(sidebar(s, &i))
            .child(splitter("split-sidebar", "Resize sidebar", &i, |s, dx| s.sidebar_w = (s.sidebar_w + dx).clamp(SIDEBAR_MIN, 360.0)));
    }
    let max_list = (w - if s.sidebar_open { s.sidebar_w } else { 0.0 } - 320.0).max(LIST_MIN);
    let mut s_list = message_list(s, &i);
    if s.list_w > max_list { s_list = s_list.w(max_list); }
    body = body
        .child(s_list)
        .child(splitter("split-list", "Resize message list", &i, |s, dx| s.list_w = (s.list_w + dx).clamp(LIST_MIN, 900.0)))
        .child(reader(s, &i));
    col().w_full().h_full().fill(i.window).child(body)
}

// ───────────────────────────── compose ─────────────────────────────

fn compose_view(s: &State, _: &mut Cx<State>) -> El {
    let i = ink();
    let k = theme::kit();
    let field = |label: &'static str, input: El| {
        row()
            .w_full()
            .h(40.0)
            .px(16.0)
            .gap(12.0)
            .center_y()
            .border_sides([0.0, 0.0, 1.0, 0.0], i.hairline)
            .child(text(label).font(HEAD).color(i.faint).w(64.0))
            .child(input.grow(1.0))
    };
    let to = TextInput::new(&s.to).plain().label("To").placeholder("Recipients").on_edit(|s: &mut State| &mut s.to).build(&k).key("to");
    let subject =
        TextInput::new(&s.subject).plain().spellcheck(true).label("Subject").on_edit(|s: &mut State| &mut s.subject).build(&k).key("subject");
    let body = TextArea::new(&s.body)
        .plain()
        .spellcheck(true)
        .label("Message body")
        .width(None)
        .rows(14)
        .on_edit(|s: &mut State| &mut s.body)
        // Workaround: rune-edit's multi-line editor is a chat composer: plain Return in a
        // paragraph *submits* and only Shift/Option+Return breaks the line. A mail body needs
        // the opposite. Intercept plain Return and hand the editor Shift+Return instead (⌘Return
        // passes through, for "send").
        .on_key_preview(|s: &mut State, ev: &KeyEvent, _: &mut Tx| {
            if ev.key == Key::Enter && !ev.mods.cmd && !ev.mods.shift && !ev.mods.alt && s.body.preedit().is_none() {
                let soft = KeyEvent { key: Key::Enter, mods: rune::Mods { alt: true, ..rune::Mods::default() } };
                s.body.key(&soft, None);
                return true;
            }
            false
        })
        .build(&k)
        .key("body");
    let ime = match s.body.preedit().or_else(|| s.subject.preedit()) {
        Some((p, _)) => format!("IME composing: “{p}”"),
        None => "IME idle".into(),
    };
    col()
        .w_full()
        .h_full()
        .fill(i.pane)
        .child(
            row()
                .h(38.0)
                .w_full()
                .px(16.0)
                .center_y()
                .justify_end()
                .window_drag()
                .border_sides([0.0, 0.0, 1.0, 0.0], i.hairline)
                .child(text("NEW MESSAGE").font(HEAD).color(i.muted)),
        )
        .child(field("TO", to))
        .child(field("SUBJECT", subject))
        .child(col().key("body-wrap").w_full().grow(1.0).min_h(0.0).px(16.0).py(12.0).child(body))
        .child(
            row()
                .h(24.0)
                .w_full()
                .px(16.0)
                .center_y()
                .justify_between()
                .border_sides([1.0, 0.0, 0.0, 0.0], i.hairline)
                .child(text(ime).key("ime-status").font(MONO_SM).color(i.faint))
                .child(text(format!("{} words", s.body.text.split_whitespace().count())).font(MONO_SM).color(i.faint)),
        )
}

fn compose_spec() -> SharedWindowSpec<State> {
    SharedWindowSpec::new("compose", "New Message", (640.0, 520.0), compose_view)
        .min_size((420.0, 320.0))
        .on_close(|s: &mut State, _| s.compose_open = false)
}

// ───────────────────────────── app keys, poll ─────────────────────────────

fn on_key(s: &mut State, ev: &KeyEvent, tx: &mut Tx) -> bool {
    if ev.is_command('n') {
        if !s.compose_open {
            s.compose_open = true;
            tx.open_shared_window(compose_spec());
        }
        return true;
    }
    if ev.is_command('\\') || ev.is_command('b') {
        s.sidebar_open = !s.sidebar_open;
        return true;
    }
    if tx.focused().is_none() && !ev.mods.cmd {
        if let Key::Text(t) = &ev.key
            && (t == "f" || t == "F")
        {
            start_fling(s, tx);
            return true;
        }
        // `M` toggles a plain meter (no programmatic scroll): start it, scroll by hand / wheel,
        // press `M` again for p50/p95 of what was drawn meanwhile.
        #[cfg(target_os = "macos")]
        if let Key::Text(t) = &ev.key
            && (t == "m" || t == "M")
        {
            if s.perf_line.as_deref() == Some("metering…") {
                s.perf_line = Some(perf::stop().replacen("fling:", "hand scroll:", 1));
            } else {
                perf::start();
                s.perf_line = Some("metering…".into());
            }
            return true;
        }
        // Nothing focused (e.g. after the webview handed focus back): arrows re-enter the list.
        if matches!(ev.key, Key::Down | Key::Up) || matches!(&ev.key, Key::Text(t) if t == "j" || t == "k") {
            return list_key(s, ev, tx);
        }
    }
    false
}

/// Fling benchmark: 12 programmatic glides alternating to the bottom and top of the 10,000
/// rows (each a spring toward a 720,000-pt-away target, retargeted every 0.6 s while still
/// moving, so rows stream through the window at thousands of points per frame), timing every
/// presented frame.
fn start_fling(s: &mut State, tx: &mut Tx) {
    #[cfg(target_os = "macos")]
    perf::start();
    s.fling = Some(Fling { started: tx.clock(), remaining: 12 });
    s.perf_line = Some("flinging…".into());
    tx.wake_after_key(FLING_KEY, std::time::Duration::from_millis(1));
}

fn poll(s: &mut State, now: f64, tx: &mut Tx) -> bool {
    let mut changed = false;
    #[cfg(target_os = "macos")]
    if s.shown != Some(s.selected) {
        let m = &s.msgs[s.selected];
        match m.html {
            Some(html) => reader_webview::load(html),
            None => reader_webview::load(&data::plain_html(m)),
        }
        s.shown = Some(s.selected);
    }
    #[cfg(target_os = "macos")]
    {
        let f = reader_webview::has_focus();
        if f != s.reader_focused {
            s.reader_focused = f;
            changed = true;
        }
    }
    if let Some(f) = &mut s.fling {
        let total = s.msgs.len() as f32 * ROW_H;
        // Legs overlap the spring (0.85 s) so the list never rests mid-benchmark.
        let leg_secs = 0.6;
        let leg = ((now - f.started) / leg_secs) as u32;
        let target = 12u32.saturating_sub(f.remaining);
        if leg >= target {
            if f.remaining == 0 {
                s.fling = None;
                #[cfg(target_os = "macos")]
                { s.perf_line = Some(perf::stop()); }
                return true;
            }
            let y = if f.remaining % 2 == 0 { total } else { 0.0 };
            tx.scroll_to_with("list-scroll", 0.0, y, rune::Spring::new(0.85, 0.0));
            f.remaining -= 1;
            changed = true;
        }
        tx.wake_after_key(FLING_KEY, std::time::Duration::from_millis(50));
    }
    changed
}

fn main() {
    #[cfg(target_os = "macos")]
    rune::prewarm_gpu();
    let fling_on_launch = std::env::args().any(|a| a == "--fling");
    // Workaround: with `--window compose`, Rune's headless `--script` resolves element keys in
    // the *primary* window, not the selected shared window. `PENMAIL_COMPOSE_ONLY=1` runs the
    // compose view as the primary window so IME/spellcheck scripts can target its fields.
    if std::env::var("PENMAIL_COMPOSE_ONLY").is_ok_and(|v| v == "1") {
        rune::App::new(AppSpec {
            fonts: theme::FONTS,
            families: theme::FAMILIES,
            ..AppSpec::new("New Message", (640.0, 520.0), init, compose_view)
        })
        .run();
        return;
    }
    let spec = AppSpec {
        fonts: theme::FONTS,
        families: theme::FAMILIES,
        min_size: Some((820.0, 480.0)),
        poll: Some(poll),
        on_key: Some(on_key),
        scenes: &[
            ("newsletter", |s| s.selected = 0),
            ("reply", |s| s.selected = 1),
            ("hostile", |s| s.selected = 2),
            ("deep", |s| s.selected = 5_000),
            ("collapsed", |s| s.sidebar_open = false),
            ("wide-list", |s| s.list_w = 560.0),
            ("reader-focused", |s| s.reader_focused = true),
            ("compose-ime", |s| {
                s.body.focused = true;
                s.body.set_caret(s.body.text.len());
            }),
        ],
        ..AppSpec::new("Penmail Spike", (1280.0, 800.0), init, view)
    };
    let mut app = rune::App::new(spec)
        .chrome(rune::Chrome { full_size_content: true, traffic_lights: Some((14.0, 12.0)), drag_regions: true });
    // Registered for headless (`--window compose`); on a real run it opens with the app, and
    // ⌘N re-opens it after it's closed.
    app.shared_window(compose_spec());
    #[cfg(target_os = "macos")]
    {
        perf::install();
        // Escape / Shift+Tab inside the webview: AppKit gives focus back to Rune's view, then
        // this moves Rune's own focus to the selected row (through the app handle, since the
        // key never reached Rune).
        let handle = app.handle();
        reader_webview::install_key_monitor(move |_| {
            handle.update(|s: &mut State, tx: &mut Tx| {
                s.reader_focused = false;
                tx.focus(s.msgs[s.selected].id.clone(), true);
            });
        });
        app = app
            .on_window(|w| {
                let _ = w.with_raw_handle(|h| {
                    if let rune::raw_window_handle::RawWindowHandle::AppKit(a) = h.as_raw() {
                        reader_webview::attach(a.ns_view.as_ptr());
                    }
                });
            })
            // Every drawn frame: move the webview to where this frame drew the reader slot.
            .on_frame_drawn(|rt| {
                if let Some((r, _)) = rt.presented("reader-slot") {
                    reader_webview::set_frame(r);
                }
            })
            .on_frame_encoded(perf::on_encoded)
            .on_frame_presented(perf::on_presented);
        if fling_on_launch {
            app = app.on_ready(|_| {});
        }
    }
    app.run();
}
