# Penmail on Rune: feasibility spike report

**Date:** 5–6 Dec 2026 · **Rune:** `dev` @ `a4221e7` (pinned, full `[patch.crates-io]` block) · **Toolchain:** Rust 1.99.1 (Rune's `rust-toolchain.toml`) · **Machine:** Apple M5 Pro, macOS 27.2.1, Xcode 27, 5120×1440 @ 240 Hz external display

**Code:** about 1,200 lines in `src/`, in one app with two windows sharing one state:

- **Mail:** sidebar, a 10k-row virtual list and a WKWebView reader.
- **Compose:** To, Subject and a rich body.

Everything is reproducible from `scripts/` (see "How to reproduce" at the end).

## Verdicts

| # | Item | Verdict |
|---|---|---|
| 1 | HTML mail reader (native WKWebView in a Rune window, sandboxed, focus, a11y) | **PASS** (with known, contained limits) |
| 2 | Compose (rune-kit TextInput/TextArea, IME, spellcheck) | **PARTIAL**: core works; one behaviour needs a workaround and several NSTextView features are missing |
| 3 | 10,000-row list, smooth scroll, j/k selection, frame times | **PASS** |
| 4 | Shippable `.app` (icon, hardened runtime, Developer ID, notarized, stapled) | **PASS**; updater researched, not built |

**Recommendation: go with Rune for the whole UI, with conditions** (see the last section). No item failed. The two risks the plan named are retired:

- HTML bodies in WebKit inside a Rune window.
- A signed, notarized `.app`.

What's left is a list of known gaps. Each has a bounded workaround or an upstream ask. None needs a SwiftUI shell.

---

## 1. HTML mail reader: PASS

**What was built** (`src/reader_webview.rs`, `src/main.rs`):

- **Embedding.** `App::on_window` → `WindowHandle::with_raw_handle` gives the AppKit `ns_view`, which is winit's `WinitView`, the content view. A `WKWebView` is added as its subview. The view is flipped (`isFlipped == YES`), so Rune's window points are the subview frame directly, with no y-flip. The Metal layer is a sublayer of that view's layer, so the webview composites above Rune's drawing.
- **Frame sync.** `App::on_frame_drawn` reads `rt.presented("reader-slot")`, the rect *this frame drew* the keyed reader slot at, and sets the webview frame after every drawn frame.
  - My first version used `El::on_layout_tx`. It reports the layout *target*, not the drawn rect, and mixing the two made the webview jump to the end of the sidebar spring for one frame. Using only the drawn rect fixed it.
- **Security:**
  - `WKWebpagePreferences.allowsContentJavaScript = NO`.
  - Non-persistent `WKWebsiteDataStore`.
  - `javaScriptCanOpenWindowsAutomatically = NO`.
  - A compiled `WKContentRuleList` blocks every URL, with `ignore-previous-rules` exceptions for `data:`, `about:` and `cid:`.
  - A `WKNavigationDelegate` cancels every navigation except our own `loadHTMLString`.
  - User link clicks open in the default browser through `NSWorkspace` (http, https and mailto only). `target=_blank` goes through `WKUIDelegate createWebView…` → returns nil, then opens externally.
  - Mail never loads until the rule list has compiled, so the reader fails closed.
- **Focus:**
  - Tab in the list calls `makeFirstResponder(webview)`.
  - Rune never sees keys while the webview is first responder, so an `NSEvent` local key monitor catches Escape and Shift+Tab, hands the first responder back to `WinitView`, and refocuses the selected row through `AppHandle::update`.
  - Plain Tab stays inside the page and walks its links (`tabFocusesLinks = YES`).

**Evidence:**

- **Rendering** (`shots/02-mail-native-newsletter.png`, a real window captured through Cua Driver's window capture):
  - The table-based newsletter renders correctly in WebKit: header, inline `data:` SVG images and the route table.
  - The one remote `<img>` shows only its alt box: blocked.
  - The reply chain (`shots/05-splitter-dragged.png`, right pane) renders correctly.
- **Hostile mail** (`shots/03-mail-native-hostile.png`): no red "JAVASCRIPT RAN" banner, white background, empty iframe, inert form.
- **Network blocking, measured** (`scripts/security-check.sh`):
  - A local beacon server is the target of an `<img>`, `<iframe>`, CSS `background-image`, `<link rel=stylesheet>`, `<script src>`, inline `fetch()` and a `<form>`.
  - **Protected run: 0 requests** (`shots/beacon-protected.log`).
  - **Control run** (`PENMAIL_READER_UNSAFE=1`, JS on, no rule list): **5 requests**, namely img, css, script, css-bg and fetch (`shots/beacon-control.log`). The same view shows the red banner and the `document.write` output (`shots/03b-hostile-CONTROL-unprotected.png`).
  - So the protection is real, not an artefact of the test.
- **Navigation and links** (scripted clicks, from the app log):
  - The `<meta refresh>`, iframe and form navigations are cancelled.
  - The https link and the `target=_blank` link go to the default browser.
  - The `javascript:` link does nothing.
- **Frame sync** (with `PENMAIL_LOG_FRAMES=1`):
  - **Window resize** to 1000×640 (`shots/04-resize-1000x640.png`): the frame goes from `[582,66,698,734]` to `[582,66,418,574]`.
  - **Splitter drag**, 220 pt (`shots/05-splitter-dragged.png`): 13 intermediate frames are logged, following the pointer.
  - **Sidebar collapse** (⌘B / ⌘\, `shots/06-sidebar-collapsed.png`): about 70 frames are logged, following Rune's layout spring from x=582 to x=381 one frame at a time.
- **Keyboard focus** (accessibility focus read through Cua Driver after each key; there is no physical keyboard in the loop):

  | Step | Focused element |
  |---|---|
  | click row 1 | list row "Field Notes…" |
  | ↓, j | row "Bank of Example…" |
  | k | row "Priya Shah…" |
  | Tab | **AXWebArea** |
  | Tab | **AXLink "outline-v3"**, a link inside the email |
  | Esc | row "Priya Shah…" |
  | ↓ | row "Bank of Example…" |

- **VoiceOver / accessibility:**
  - The window's AX tree, read through the same NSAccessibility API VoiceOver uses, contains Rune's nodes: the "Mailboxes" list, the "Messages" list with labelled rows, and the splitters.
  - The **webview's AXWebArea** contains the email's heading ("Winter walks worth the cold"), table cells, images with alt text, and links ("See all routes", "Unsubscribe").
  - Rune's patched `accesskit_macos` merges native subviews as promised.
  - *Not done:* a live listen with VoiceOver speaking. The tree it reads is verified; the speech isn't.

**Limits (all contained):**

- Nothing Rune draws can sit *over* the webview. Menus, popovers and toasts over the reader pane would be hidden behind it.
  - Workarounds: open those as native/overlay windows (Rune has `App::overlay` and native popup menus), or hide the webview / swap in a snapshot while one is open (`reader_webview::set_visible` is there for this).
  - Rune's research notes describe a declarative `NativeOverlay` slot synced inside the same `CATransaction` as the Metal present. Until that lands, the webview frame update runs one CA commit after the Metal frame. During fast spring motion that could show a one-frame offset; I didn't see one in captures, but I didn't measure it with a high-speed camera.
- Headless snaps (`--snap`) show only the white slot where the webview goes (`shots/01-mail-headless.png`). Visual tests of mail bodies need a real window plus capture, which is what I did.
- **Headless runs can't see the reader's content.** `--tree` in CI won't assert on mail bodies, and agent-driven UI testing of the reader needs a native window plus accessibility.
- Rune doesn't own the webview's lifetime. I keep it in a thread-local; a real app needs teardown in `on_window_released` (Rune provides the hook).
- Plain-text mail renders as styled HTML; a dark-mode treatment for mail bodies is still to design. Today it's white paper in a dark pane, which is what Mail.app does by default too.

**Second approach, not needed:** I planned an `NSPanel` overlay window as a fallback in case child-view embedding misbehaved: hit-testing, focus or layer ordering. Child-view embedding worked first time, so the fallback wasn't built.

## 2. Compose: PARTIAL

**What was built:**

- A shared second window, "New Message" (`compose_view`): a To field (`TextInput`) and a Subject field (`TextInput`, spellcheck).
- The body is a rune-kit `TextArea` on a `TextEdit::from_html(…)`, with spellcheck. That's the rich model: marks and blocks are available, as in `crates/rune-kit/examples/rich_editor.rs`.

**Works:**

- **IME, scripted** (`shots/11-compose-ime-preedit.png`): Japanese composition にほんご → 日本語 is drawn inline with the composition underline. The status bar reads `IME composing: "日本語"`.
- **IME commit** (`shots/12-compose-ime-committed-spell.png`): after commit and further typing the text is `PS: 日本語のメールです。` The a11y value carries the same text.
- **IME, real window** (`shots/14-compose-native-live.png`): Option+E, E produced **"é"** through AppKit's real `NSTextInputClient` path (winit's view, Rune's IME bridge) in the live compose window.
  - *Not done:* a live Kotoeri session. The Japanese input source isn't installed on this Mac and I didn't change system input settings. The scripted test drives the same `Ime::Preedit`/`Commit` events the bridge produces.
- **Spellcheck** (`shots/13-compose-spellcheck.png`, `shots/14-…`): red dotted underlines under "recieve", "atached" and "tomorow".
  - These are **exactly** the words AppKit's `NSSpellChecker` returns for the same strings. I checked with a small Swift script.
  - Rune uses `NSSpellChecker` itself, with Chromium-style timing: the word you're typing isn't marked until you leave it or pause.
- Undo, word and line navigation, selection and clipboard: all in `TextEdit`. Not separately tested here.

**Problem found: Return doesn't break lines in a rune-kit `TextArea`.**

- rune-edit treats plain Return in a paragraph as *submit*. It's a chat composer: Shift or Option+Return breaks the line. That's the opposite of a mail body.
- Pinned by `tests/compose_keys.rs`: the stock `TextArea` gives `"Helloab"`.
- Worked around with `on_key_preview`, which turns plain Return into Option+Return. The test proves this gives `"Helloa\nb"`, and the live window shows it.
- This should be an upstream option, e.g. `TextArea::return_inserts_newline(true)`.

**Missing compared with NSTextView** (from grepping rune-edit, rune-kit's text_input and Rune's macOS IME bridge; not exhaustive):

- Autocorrect / text replacement, smart quotes and dashes, grammar check: none.
- Writing Tools (Apple Intelligence), the Services menu, Look Up / ⌘⌃D definitions, and data detectors (dates, addresses): none.
- Inline images and attachments in the editor model: no image block or mark in `TextEdit`. Mail compose needs inline images, so that's real work.
- Find and replace inside the editor: rune-kit has a `FindBar` component, but not wired to `TextArea`.
- The context menu is Rune's own (suggestions, Learn Spelling, copy and paste), not AppKit's full menu.
- `TextArea::plain()` shows paragraphs without spacing (`shots/10-compose-headless.png`). That's styling, not a blocker.
- Long-document behaviour (a 1 MB quoted thread) wasn't tested.

**Why PARTIAL, not FAIL:** the hard parts are there and work: IME composition, platform spellcheck and rich text. The gaps are the long tail of Cocoa text services Mac users notice: autocorrect, Writing Tools, inline images.

**Escape hatch for later:** the same child-view technique as the reader also works for compose. Penmail could host an `NSTextView`, or a `contenteditable` WKWebView, for the body only, keeping Rune for everything else. I didn't build it; it's the obvious plan B if the long tail matters more than the house style in compose.

## 3. Big list: PASS

**What was built:** `El::virtual_rows` over 10,000 messages with:

- 72 pt rows: sender, time, subject and snippet, plus an unread dot.
- `memo` per row.
- `reveal_selected` + `virtual_selected_row` for keyboard selection: ↑, ↓, j, k, Home and End, each moving Rune's focus to the row.
- Rows carry `role=listitem`, so VoiceOver reads "Sender, Subject, Time".

Only the mounted window is built: the a11y tree shows about 30 rows, not 10,000.

**Evidence:**

- `shots/09c-list-row-5000-headless.png`: the `deep` scene selects row 5,000 and the list scrolls to it by key, without building the rows before it.
- **Headless** (Rune's own `--script` + `--trace`, release build, 120 Hz virtual clock, 1280×800 @2×):
  - Four trackpad-style swipes with fling momentum (the deepest scroll offset reached is 36,387 pt, about row 505), then j/j/k. 900 frames, 603 of them scrolling.
  - **Frame CPU p50 0.13–0.20 ms, p95 0.55–0.84 ms, p99 0.8–1.3 ms, max 1.6 ms while scrolling; 0 of 899 frames over the 8.33 ms budget** (two runs; `shots/fling-headless-summary.txt`, trace in `shots/fling-trace.jsonl.gz`).
- **Real window** (release build, 240 Hz display, `src/perf.rs`). Rune's `on_frame_encoded` gives update and encode ms; `on_frame_presented` gives Metal present timestamps. The same samples also go to a `rune-perf` `Recorder` (`target/perf`):

  | Scenario | Frame CPU p50 / p95 / max | Present interval p50 / p95 / max |
  |---|---|---|
  | Programmatic fling top↔bottom of 10k rows, 3 runs | 0.59–0.75 / 2.24–2.40 / 3.3 ms | 8.33 / 8.33 / 12.5 ms |
  | 60 real wheel events × 25 notches | 0.21 / 0.28 / 1.06 ms | 8.33 / 12.5 / 12.5 ms |
  | 40 × `j` (selection moves, list follows) | 0.35 / 0.46 / 1.49 ms | 8.33 / 12.5 / 12.5 ms |

**Reading the numbers honestly:**

- CPU per frame is tiny: p95 ≤ 2.4 ms on the heaviest case, so there's plenty of headroom on a 4.17 ms (240 Hz) budget.
- Presents ran at a steady **120 Hz** (8.33 ms), not 240 Hz, with occasional 12.5 ms (3 vsyncs).
  - The window was **not frontmost**: I drove it in the background through Cua Driver so I wouldn't take over the Mac.
  - Most likely cause: macOS and Rune pace non-key windows below full rate, plus Rune's "steered vs unsteered" pacing, where programmatic scroll counts as unsteered.
  - p95 never exceeded 3 vsyncs and there were no long hitches.
- *To redo with a person at the keyboard:* fling on a frontmost window with a trackpad and check it holds 240 Hz. I couldn't do this unattended.
- The fling benchmark uses programmatic `scroll_to_with` glides, the closest thing to a fling that can be automated in a real window. Rune's own `fling` events only exist headless.

## 4. Shippable .app: PASS (notarized and stapled)

**What was built** (`scripts/bundle.sh`):

- Universal (arm64 + x86_64) release build, `MACOSX_DEPLOYMENT_TARGET=15.0`.
- `Penmail Spike.app`, bundle id `ai.pentelic.penmail.spike`.
- `AppIcon.icns` built with `iconutil` from `work/logos/r4-penmail/final/AppIcon.appiconset` (the dark set).
- The font licences (OFL for OpenMono, Inter's) are copied into Resources.
- Hardened runtime, **no entitlements at all**: WebKit runs JavaScriptCore in its own XPC processes, so no JIT exception is needed.
- Signed with "Developer ID Application: Dylan Johnston (P3299KUW6U)", then notarized with `notarytool --keychain-profile pentelic-notary` and stapled.

**Evidence** (`shots/signing.txt`, `shots/notary-log.json`):

```
codesign --verify --deep --strict → valid on disk; satisfies its Designated Requirement
codesign -dvv → flags=0x10000(runtime), Authority=Developer ID Application: Dylan Johnston (P3299KUW6U),
                TeamIdentifier=P3299KUW6U, Notarization Ticket=stapled, Format=Mach-O universal (x86_64 arm64)
spctl -a -vv -t exec (before) → rejected, source=Unnotarized Developer ID
notarytool submit … --wait → id d9d0c91b-2d25-46a8-9d53-bc74955b2145, status: Accepted (log: no issues)
xcrun stapler staple / validate → worked
spctl -a -vv -t exec (after) → accepted, source=Notarized Developer ID
```

The signed app was launched with `open` and runs normally; the WKWebView works under the hardened runtime (`shots/15-signed-app-running.png`).

**Size:** 87 MB `.app`, 37 MB zip.

- The binary is 44 MB per architecture. That's a debug-friendly release: `codegen-units=16`, Rune's agent `tooling` feature compiled in, plus about 4 MB of embedded fonts. `strip -x` alone saves about 6 MB.
- A production profile (LTO, `panic=abort`, no `tooling`, strip) should come down a lot; not measured.

**Auto-updater** (researched, not built):

| Option | Fit | Notes |
|---|---|---|
| **Sparkle 2** (2.10.1, Oct 2026; needs macOS 12+, fine for us) | **Recommended** | The de-facto standard for direct-download Mac apps. EdDSA-signed appcasts, delta updates, `Autoupdate`/`Updater.app` helpers that are already notarization-safe, and the UI users expect. From Rust: embed `Sparkle.framework` in `Contents/Frameworks`, link it (`-F … -framework Sparkle`, rpath `@executable_path/../Frameworks`), and call `SPUStandardUpdaterController` through objc2 (`msg_send!`, about 50 lines). The menu item "Check for Updates…" is a Rune native-menu item calling `checkForUpdates:`. Sign inside-out: XPC services, then the framework, then the app (or `codesign --deep` with care). Host `appcast.xml` on pentelic.ai; `generate_appcast` signs the entries. |
| `cargo-packager-updater` 0.2.3 (CrabNebula / Tauri lineage) | OK fallback | Pure Rust, Minisign-signed manifest, replaces the bundle and relaunches. No UI, no deltas. Last release Jul 2025. Fine if Sparkle's ObjC dependency is unwanted. |
| Velopack 1.2.x | Not recommended for Mac-only | Strong on Windows. On macOS it packages its own way and adds a `vpk` toolchain (.NET); more machinery than we need. |
| Rune itself | — | No updater. `scripts/mac-app` is a local in-place bundle swap for development, not a network updater. |

Recommendation: **Sparkle 2**. It's what users and Gatekeeper expect, and the Rust side is a thin FFI. Keep `cargo-packager-updater` as the plan B.

---

## What was hard

1. **WKContentRuleList regex dialect.** WebKit rejects `^(data|about|cid):` ("Disjunctions are not supported yet", WKErrorDomain 6). It needs one rule per scheme.
   - Because the reader waits for the rules, the failure was *safe*: no mail rendered at all.
2. **Layout rect vs drawn rect.** `on_layout` gives where layout puts the slot; `presented()` / `on_frame_drawn` give where this frame drew it. You need the second for a native view to follow springs.
3. **Keys inside the webview.** Once WebKit is first responder Rune hears nothing, so leaving the webview needs an AppKit `NSEvent` monitor.
   - This is the kind of glue every native embed will need. It's small, but it's ObjC-level code living beside the Rune UI.
4. **Return in TextArea.** Chat-composer semantics by default (see item 2).
5. **Headless shared windows.** `--window compose --script …` resolves element keys in the *primary* window, so scripts couldn't target compose fields. Worked around with `PENMAIL_COMPOSE_ONLY=1`, which runs compose as the primary window. A small Rune bug to report.
6. **Test harness, not Rune:**
   - This shell has no Screen Recording or Accessibility grant, so `screencapture -l` failed. All native captures and AX reads went through Cua Driver, which has both grants.
   - `scripts/winid.swift` (CGWindowList) does find the window id; `scripts/drive.sh` wraps the rest.

## Rune gaps and workarounds

| Gap | Impact for Penmail | Workaround used / proposed |
|---|---|---|
| No declarative native-view slot (`NativeOverlay` is research-only) | Medium: every native view (reader, maybe compose body, maps/QuickLook later) needs hand-wired objc2 code | `on_window` + `with_raw_handle` + `on_frame_drawn` → `setFrame` (about 300 lines incl. security). Ask upstream for the `NativeOverlay` slot synced in the present `CATransaction`. |
| Rune content can't draw over native views | Medium: popovers and menus over the reader | Native or overlay windows for popovers; hide or snapshot the webview while a sheet is open |
| Keys don't reach Rune while a native view is first responder | Low | `NSEvent` local monitor (Esc / Shift+Tab → back to Rune) |
| `TextArea` Return submits | Low (fixed) | `on_key_preview` remap; ask upstream for an option |
| No autocorrect, smart quotes, Writing Tools, Services or inline images in `TextEdit` | **Medium–High for compose** | Live without at beta, or host an `NSTextView` / contenteditable for the compose body only |
| Headless can't render native views | Low | Native capture via accessibility in CI-like runs on a Mac |
| `--script` with `--window` on shared windows targets the primary window | Low | Env var to run compose as primary |
| Pre-release API churn (`dev` only, no semver) | Medium | Pin a rev; bump deliberately with `scripts/check_rune_pins.py` |
| Binary size | Low | Production profile without `tooling`, with LTO and strip |

## Go / no-go

**Recommendation: GO with "Rune for the whole UI", under three conditions.** Do *not* fall back to "Rust core + SwiftUI shell via UniFFI" now.

Why go:

- **The one named risk, HTML mail in WebKit, is retired.** A real sandboxed WKWebView lives inside the Rune window:
  - it follows resize, splitter and spring motion frame by frame;
  - it blocks every remote load (measured: 0 vs 5 requests);
  - it takes and returns keyboard focus;
  - VoiceOver can reach its content.
- **The list is fast with lots of headroom:** p95 CPU 0.5–2.4 ms per frame, 0 frames over budget headless. The style is drawn exactly as designed: square corners, hairlines, OpenMono headings.
- **Shipping works today:** notarized, stapled, Gatekeeper-accepted, universal, with hardened runtime and no entitlements.
- **The headless tooling earned its keep in this spike.** It caught the IME, Return and layout-rect issues in seconds, without a window. That's the build-and-test loop the stack decision was made for.

Conditions:

1. **Compose body is the open question.** Before beta, decide whether the long tail of Cocoa text services matters for Penmail's users:
   - autocorrect, smart quotes, Writing Tools, inline images.
   - If it does, embed a native `NSTextView` (or a contenteditable WKWebView) for the body, using the same pattern as the reader. Budget 1–2 weeks. That's still "Rune for the whole UI" with one native island, not a SwiftUI shell.
2. **Upstream asks to Anomaly** (issues, since they don't take PRs):
   - a `NativeOverlay`/`NativeView` slot synced in the present transaction;
   - Return-inserts-newline on `TextArea`;
   - the shared-window `--script` key resolution.
   - If the slot doesn't land, keep our hand-wired version. It works.
3. **One manual check this spike couldn't automate:**
   - a frontmost-window trackpad fling at 240 Hz;
   - a live VoiceOver pass over list → reader → link;
   - a live Kotoeri (Japanese) session in compose.
   - Half an hour with a person at the keyboard. If any fails badly, revisit.

When the SwiftUI fallback would be right: if condition 1 comes back as "we need full NSTextView behaviour *and* native sheets and popovers over the reader everywhere". At that point Rune would host more native islands than Rune UI. Nothing in this spike points that way.

---

## How to reproduce

```sh
cd spike/rune
cargo build && cargo test                       # tests/compose_keys.rs: Return behaviour + workaround
B=./target/debug/penmail-spike
$B                                              # real app: Mail + New Message windows
$B --snap shots/01-mail-headless.png --size 1280x800 --settle
$B --scene deep --snap shots/09c-list-row-5000-headless.png --size 1280x800 --settle
PENMAIL_COMPOSE_ONLY=1 $B --script scripts/headless/ime-mid.json --snap shots/11-compose-ime-preedit.png --at 1.2
PENMAIL_COMPOSE_ONLY=1 $B --script scripts/headless/spell-only.json --snap shots/13-compose-spellcheck.png --at 4
cargo build --release && ./target/release/penmail-spike --script scripts/headless/fling.json --fps 120 --frames 900 --trace /tmp/t.jsonl
scripts/security-check.sh                       # beacon server: protected (0 hits) vs control
scripts/bundle.sh --notarize                    # universal, signed, notarized, stapled .app in build/
```

In the real app: `F` runs the fling benchmark and `M` toggles a frame meter for hand scrolling (results go to the list footer and stderr). Tab, Esc and Shift+Tab move focus between the list and the reader. ⌘B or ⌘\ toggles the sidebar; ⌘N opens Compose.

Environment switches:

- `PENMAIL_READER_UNSAFE=1`: control run with JavaScript on and network open. Never ship this.
- `PENMAIL_LOG_FRAMES=1`: logs every webview frame change.
- `PENMAIL_NO_OPEN=1`: don't actually open links.
- `PENMAIL_PERF_DIR`: where `rune-perf` writes.

`scripts/drive.sh` and `scripts/winid.swift` drive and capture the live app through Cua Driver and CGWindowList.
