# Decision: the compose body editor

Status: decided for v1 (2026-12-06). Revisit before the public beta.

## v1: Rune TextArea

The compose body is a Rune `text_input` with `return_inserts_newline(true)` (anomalyco/rune#3974, fixed in `f0f2d6881`): Return breaks lines, ⌘Return sends. It is plain text, which is also what Penmail sends (`text/plain; charset=utf-8`).

What it gives us today, per the spike (`spike/rune/REPORT.md`):

- IME (Japanese, Chinese, Korean) through Rune's `NSTextInputClient` bridge.
- System spellcheck underlines.
- Undo/redo, selection, clipboard, VoiceOver value and caret.
- It draws in headless snapshots and scripted tests, so compose is covered by `cargo test` and `docs/shots/`.

What it lacks:

- Autocorrect and text replacements.
- Smart quotes and dashes.
- Writing Tools (Apple Intelligence rewrite, proofread, summarise).
- The services menu, dictation commands and the font panel.

## Follow-up: a native NSTextView island

The fix is to host an `NSTextView` over the body slot, the same way the reader hosts its `WKWebView` (`pm-render::reader`):

1. A child `NSScrollView` + `NSTextView` follows a keyed Rune slot's drawn rect every frame (`on_frame_drawn` + `rt.presented("compose-body-slot")`).
2. Text flows to the app state through an `NSTextViewDelegate` (`textDidChange:`), and back on reopen or undo-send.
3. ⌘Return and Escape are intercepted in `doCommandBySelector:` and sent to the app as `send_compose` / `close_compose`.
4. Focus moves between Rune fields and the island with Tab and Shift-Tab, as the reader does today.
5. Autocorrect, smart quotes and Writing Tools come from AppKit once `isAutomaticTextReplacementEnabled` and friends are on, and `writingToolsBehavior = .complete` is set.

Costs and risks:

- Nothing Rune draws can sit over a native view (Rune #1369), so the From menu and any popovers must avoid the body area or the island is hidden while they are open.
- Headless snapshots and `cargo test` can't see the native text. The `TextEdit` stays the source of truth and the island is a view of it, so tests keep working on the model.
- About 1–2 weeks, per the spike.

Decision: ship M2 on the Rune TextArea. Build the island as its own milestone task before the beta, gated on Dylan's 30-minute manual check (Japanese input, VoiceOver) from the spike report. If Rune's `NativeOverlay` slot (#412) lands first, use it instead of the hand-wired child view.
