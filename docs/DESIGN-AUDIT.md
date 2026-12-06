# Design audit: every Doop frame vs the app

Audited 2026-12-06 against `main` at `e427816` (PR #24). Canvas `AuTr-Z_6FV`: 100 frames and 82 components, mirrored in `../designs`.

**Method**

- Every frame was rendered with `doop screenshot`.
- Every app scene was rendered with `penmail --scene <name> --snap … --size 1440x900 --settle` (38 scenes).
- Where a scene exists, I compared the two side by side. Side-by-sides for the gaps are in [`docs/audit/`](audit/): app on the left, design on the right, 1800 px wide.
- Frames without a scene were checked against the code (`app/penmail/src`, `crates/*`) and against the frame's exported text.
- Product rules come from `pentelic.ai/docs/ACCOUNTS.md` and `BUILD.md`.

**Status key:** ✅ built and matches · 🟡 built but differs · ❌ not built · ⏳ in progress elsewhere · N/A not the app.

**Size key** (agent-days): **S** ≤ 2 · **M** 3–5 · **L** 1–2 weeks.

## Summary

| Group | Frames | ✅ | 🟡 | ❌ | ⏳ | N/A |
|---|---|---|---|---|---|---|
| account | 14 | 8 | 6 | | | |
| onboarding | 10 | | | | 10 | |
| inbox | 10 | | 3 | 7 | | |
| states | 9 | | 5 | 2 | 2 | |
| settings | 9 | | 1 | 8 | | |
| reading | 9 | | 6 | 3 | | |
| compose | 8 | | 3 | 5 | | |
| command | 8 | | 5 | 3 | | |
| brand | 7 | 2 | 5 | | | |
| motion | 7 | | | | 7 | |
| marketing | 8 | | | | | 8 |
| brief | 1 | | | | | 1 |
| **Total** | **100** | **10** | **34** | **28** | **19** | **9** |

**Headlines**

1. **No Light appearance.**
   - `theme::ink()` is the dark palette only, and `ui::view` calls it unconditionally.
   - Ten frames are light variants, and brand-03 defines the full light scale.
   - Rune already reports `Env::system_dark`, so this is mostly theme plumbing (package H).
2. **The M3 account work matches the canvas closely.** That covers welcome, sign-in, encryption, devices, plan, rules, limit sheets and offline grace.
3. **The mail client around it is the M2 core only.**
   - Missing: Needs reply, Starred, smart views, density, bulk select, account filters, the folder tree, the collapsed rail and merged conversations.
   - Missing: attachments of any kind. The store keeps only `has_attachments: bool`.
   - Missing: contacts and autocomplete, recipient chips, markdown, templates, focus mode and multiple drafts.
   - Missing: 7 of the 9 settings pages.
4. **No macOS integration beyond the URL scheme and Sparkle.**
   - Missing: notifications, Dock badge, menu bar extra, context menus, drag-and-drop, Quick Look, Services and full app menus.
   - Rune at the pinned rev already ships most of the building blocks (see G).
5. **Small bugs found while auditing:**
   - The sidebar-toggle icon button in the toolbar (`toggle-sidebar`, `ui/inbox.rs`) has no `on_press`, so it does nothing.
   - Settings → **Accounts** is a greyed, non-clickable nav item.
   - **A mailbox can't be removed from the UI.** `Store::delete_account` exists, but only vault sync calls it.
6. **Two AI frames need a lead decision** (package I): reading-07 "on-device summary" and inbox-09 "morning briefing". The question is at the end of this document.

---

## Frame-by-frame

Columns: Frame · Status · Evidence (scene, or where the code was searched) · Differences or what's missing · Package · Size.

### Account (14)

| Frame | Status | Evidence | Differences / missing | Pkg | Size |
|---|---|---|---|---|---|
| account-01 Welcome / Sign in | ✅ | `--scene welcome` | Matches. The footer drops "a passkey" because passkeys are disabled (#15), so the design copy is stale. Version string comes from the build. | — | — |
| account-01 Welcome · Light | 🟡 | `--scene welcome` | Same screen; the app has no Light appearance. [shot](audit/account-01-welcome-sign-in-light.jpg) | H | — |
| account-02 Waiting for browser | ✅ | `--scene waiting` | Matches. | — | — |
| account-03 Set up encryption | ✅ | `--scene encryption-setup` | Matches, including Copy ⌘C, Save as file ⌘S and the checkbox gate. | — | — |
| account-04 New device · unlock | ✅ | `--scene encryption-unlock` | Matches. Minor: the design says "Waiting for Alex's MacBook Pro · active 2 min ago" where the app says "Code shown on your other Mac". | — | — |
| account-05 Settings · Account | 🟡 | `--scene settings-account` | [shot](audit/account-05-settings-account.jpg) Differences listed below the table. | E | S |
| account-05 Settings · Account · Light | 🟡 | as above | Plus Light. [shot](audit/account-05-settings-account-light.jpg) | E, H | — |
| account-06 Settings · Devices | 🟡 | `--scene settings-devices` | Missing the **Signed out · last 30 days** section (needs `/v1/devices` to return revoked devices, or a local record). Missing the settings filter. [shot](audit/account-06-settings-devices.jpg) | E | S |
| account-07 Plan limit sheet | ✅ | `--scene limit-mailboxes` | Matches. The design shows it over Settings → Accounts; the app opens it over the inbox. That is the same sheet. | — | — |
| account-07 Plan limit sheet · Light | 🟡 | as above | Light. [shot](audit/account-07-plan-limit-sheet-light.jpg) | H | — |
| account-08 Settings · Plan | ✅ | `--scene settings-plan` | Matches. The app omits "Gmail" from the provider-rules row on purpose (Gmail is coming soon). | — | — |
| account-09 Settings · Rules | ✅ | `--scene settings-rules`, `rules-new`, `limit-rules` | Matches: filters, provider meter, run badges, drift "Repair". | — | — |
| account-10 Offline grace notice | ✅ | `--scene offline` | Matches: banner, days left, status bar. | — | — |
| account-11 Add account picker | 🟡 | `--scene add` | [shot](audit/account-11-add-account-picker.jpg) Differences listed below the table. | E | S |

**account-05 Settings · Account, differences**

- The design lists each sign-in method on its own row: Sign in with Apple "Connected", Email code "On", Two-step "Turn on". The app has a single "Sign-in · Manage" row.
- The design's **Passkey** row is stale, because passkeys are disabled.
- Recovery key: the design's button is "Make a new key"; the app's is "Start fresh…".
- Missing: **Delete account** (danger row, `DELETE /me`), "member since", and the settings **Filter ⌘F** field.
- The settings sidebar lacks Identities & routing, Signatures, Appearance, Notifications and Keyboard.

**account-11 Add account picker, differences**

- Order and default differ. Design: Outlook 1, iCloud 2, Fastmail 3, Other IMAP 4, Resend 5, Gmail (disabled), with Microsoft preselected. App: iCloud first and preselected.
- The eyebrow should read "Mailbox 2 of 3 on Free" (plan usage). The app shows "Mailbox 4".
- Fastmail should use its logo; the app shows a generic glyph.
- The Gmail note copy differs.

### Onboarding (10): ⏳ in progress, onboarding agent (worktree `../app-onboarding`, branch `feat/onboarding`, no commits yet at audit time)

Today the app goes welcome → browser sign-in → encryption → inbox, and mailboxes are added from the add-mailbox sheet. There is no step wizard.

| Frame | Status | Today in the app | Notes for the onboarding agent |
|---|---|---|---|
| onboarding-01 Welcome | ⏳ | `welcome`: Pentelic sign-in welcome | The design's hero has a converging provider→inbox animation, and "I have a config file" (⌘I) depends on the penmail.json decision in E. |
| onboarding-02 Providers | ⏳ | `add` sheet | Provider order and Gmail placement as in account-11. |
| onboarding-03 Google OAuth | ⏳ | none | **Gmail is coming soon.** Build as the disabled "coming soon" path, or keep it for later. Don't wire the Gmail scopes. |
| onboarding-04 Manual IMAP | ⏳ | `add-imap` | The design adds an autodiscovery log (SRV/MX lookups, CAPABILITY IDLE, TLS), "Test connection" and collapsible advanced settings. |
| onboarding-05 Resend Inboxes | ⏳ | `add-resend` | The design lists the account's domains and addresses from the API, with per-address toggles and a "Check DNS" action. The app asks for aliases by hand. |
| onboarding-06 Accounts added | ⏳ | none | Per-mailbox sync progress rows (shares states-02). |
| onboarding-07 Personalize | ⏳ | none | Theme, density and keymap choice. Depends on H (theme), A (density) and D/E (keymap presets). |
| onboarding-08 Shortcuts tour | ⏳ | `shortcuts` sheet only | Interactive 6-key primer. |
| onboarding-09 First inbox | ⏳ | `inbox` | A first-run coach mark over the anchor inbox. |
| onboarding-10 Welcome · Light | ⏳ | none | Needs H. |

### Inbox (10)

| Frame | Status | Evidence | Differences / missing | Pkg | Size |
|---|---|---|---|---|---|
| inbox-unified (anchor) | 🟡 | `--scene inbox` | Chrome, pane widths, row anatomy, route bar, status bar and "replying as" match. Missing items listed below the table. [shot](audit/inbox-unified.jpg) | A, B, C | M |
| inbox-01 Unified · Light | 🟡 | `--scene inbox` | The anchor's differences, plus the app has no Light appearance. [shot](audit/inbox-01-unified-light.jpg) | H | — |
| inbox-02 Compact & Needs reply | ❌ | none | Listed below the table. [shot](audit/inbox-02-compact-needs-reply.jpg) | A | M |
| inbox-03 Account filter | ❌ | `inbox` From dots are static | Clickable From dots (multi-select, dimmed / selected), a "Showing 2 of 8 mailboxes" dismissible tag and Reset, a "2 / 8" count on the Accounts header, a "14 unread in 6 other mailboxes · Show all Esc" footer, and search scoped to the filter. [shot](audit/inbox-03-account-filter.jpg) | A | S |
| inbox-04 Bulk select | ❌ | none | Listed below the table. [shot](audit/inbox-04-bulk-select.jpg) | A | M |
| inbox-05 Snoozed & Scheduled | 🟡 | `--scene snooze`, `g s` Snoozed folder | Snooze presets, the Snoozed folder and the wake clock exist. Missing items listed below the table. [shot](audit/inbox-05-snoozed-scheduled.jpg) | A, D | M |
| inbox-06 Merged conversations | ❌ | threads join per account only | Listed below the table. [shot](audit/inbox-06-merged-conversations.jpg) | A | M |
| inbox-07 Sidebar tree | ❌ | `--scene move` (Move sheet only) | Listed below the table. [shot](audit/inbox-07-sidebar-tree.jpg) | A, G | M |
| inbox-08 Collapsed rail | ❌ | toolbar `toggle-sidebar` has no handler | A 56 px icon rail with unread dots, account dots and tooltips, toggled with ⌘\ (and its button). The design also shows a ⌘1–8 account HUD (see command-06). **Fix the dead toggle button.** [shot](audit/inbox-08-collapsed-rail.jpg) | A | S |
| inbox-09 Morning briefing | ❌ | none | **Pending the AI decision (I).** Listed below the table. [shot](audit/inbox-09-morning-briefing.jpg) | A, I | S + I |

**inbox-unified (anchor), missing**

- Sidebar: **Needs reply**, **Starred** and the **Smart views** section (Customers, Receipts, Deploys & alerts), plus Drafts and Snoozed counts.
- List: the **Needs reply** chip.
- Reader:
  - Thread **tags** (Customer, Urgent).
  - A **provider badge** and **SPF · DKIM pass** in the route bar (the app prints "IMAP · host").
  - The **attachment tile** under the body.
  - The **docked inline reply composer** at the bottom of the reader. The app opens a modal sheet instead.
  - The `…` overflow button.
- Me row: the design has the gear only; the app adds a sign-out icon.
- Status bar right side: the design shows "⌘K commands · ? shortcuts".

**inbox-02 Compact & Needs reply, missing**

- A **Needs reply** view with a heuristic. The heuristic is not AI: the last message is not from me, it was sent to one of my identities, there is no reply yet, and it is not a list or automated sender.
- Group **By account** or **By date**, with account group headers.
- **Standard / Compact** density with 22 px single-line rows, and preview off.
- "auto-marks replied" in the docked reply.
- The V density key.

**inbox-04 Bulk select, missing**

- Checkbox rows, shift-click ranges, ⌘-click, x to toggle and Select all.
- A floating batch bar: Archive E, Snooze H, Move, Label, Mark read, Clear Esc.
- A reader pane that summarises the selection: mailboxes affected and batch actions.
- Batch ops through the op log, per provider.

**inbox-05 Snoozed & Scheduled, missing**

- Date group headers (Tomorrow · Sat, Monday · Dec 7, Next week).
- "Returns Mon 9:00" pills on rows.
- Chips: All, Next 72h, **Scheduled send**. Scheduled drafts aren't listed anywhere today.
- In the reader, a "Returns … · Reschedule H · Unsnooze U" banner.
- A row-anchored snooze menu with **Pick date & time** and **Unsnooze**.
- A sidebar count.

**inbox-06 Merged conversations, missing**

- A Messages / Conversations toggle.
- Threads merged across mailboxes by Message-ID / References, with a "Merged across 2 mailboxes" tag and two account dots.
- Per-message account tags in the thread.
- "switch to alex@…" in the docked reply, "closes both threads", and G M to toggle the merge.
- Merging needs a cross-account thread query in pm-store.

**inbox-07 Sidebar tree, missing**

- Collapsible per-account folder and label trees from the stored mailboxes, with unread counts, nesting and indentation.
- Drag a folder to reorder it, and drag rows onto a folder to move them.
- Folder breadcrumb in the list header, a `label:` search and coloured label tags on rows.
- Gmail labels are "for later"; the tree works for IMAP, Graph and Resend folders now.

**inbox-09 Morning briefing, missing**

- The card itself: "Good morning, Alex", new mail per mailbox, "7 need a reply", "2 deploy alerts", quiet mailboxes, Dismiss D and Triage J.
- The counts are deterministic and can ship without AI (S, package A).
- Anything generated, such as per-thread one-liners or AI "needs reply" judgements, is package I.

### Reading (9)

| Frame | Status | Evidence | Differences / missing | Pkg | Size |
|---|---|---|---|---|---|
| reading-01 Long thread | 🟡 | `--scene inbox` (earlier messages as one-line rows) | Listed below the table. [shot](audit/reading-01-long-thread.jpg) | B | L |
| reading-02 Reply identity | 🟡 | `--scene reply-from` | The From picker, "Received here", keys 1–9 and the reason line all work. Differences listed below the table. [shot](audit/reading-02-reply-identity.jpg) | C, E | M |
| reading-03 Reply sending | 🟡 | `--scene undo` | Undo send works (`z` / ⌘Z, 10 s). Differences listed below the table. [shot](audit/reading-03-reply-sending.jpg) | C | S |
| reading-04 Forward split | 🟡 | `--scene forward` | Forward works (modal, plain-text quote). Differences listed below the table. [shot](audit/reading-04-forward-split.jpg) | B, C | M |
| reading-05 Reading mode | ❌ | none | Full-window reading mode: ⌘⇧R, Esc, A− / A+ size, **Newsreader** (`--font-read`, not bundled), "6 min read", section progress, and J/K/E/R footer keys. [shot](audit/reading-05-reading-mode.jpg) | B | M |
| reading-06 HTML email | 🟡 | WKWebView reader plus "Blocked N remote images" line (HTML can't be snapped headless) | Sanitizing, CSP and remote blocking exist. Missing: a **Load images** button, **Always for stripe.com** (per-sender allowlist, synced as a setting), a "2 trackers blocked" chip (tracking pixels counted separately), the route bar badge, and a bottom action bar ("Forward receipt from billing@…", F, E). [shot](audit/reading-06-html-email.jpg) | B | M |
| reading-07 On-device summary | ❌ | none | **Pending the AI decision (I).** A Summary card ("Generated on-device", 3 bullets), plus quick-reply chips 1–3. [shot](audit/reading-07-on-device-summary.jpg) | I | L |
| reading-08 Reply identity · Light | 🟡 | `--scene reply-from` | As reading-02, plus Light. [shot](audit/reading-08-reply-identity-light.jpg) | C, H | — |
| reading-09 Attachments & Quick Look | ❌ | no attachment model (`MessageMeta::has_attachments` only) | Listed below the table. [shot](audit/reading-09-attachments-quick-look.jpg) | B | L |

**reading-01 Long thread, missing**

- A participants avatar stack ("4 participants").
- "2 earlier messages collapsed" grouping, and click or O to expand any message.
- Quote folding ("14 lines hidden").
- Inline image attachments with captions.
- A **calendar invite card** (ICS: Accept / Tentative / Decline, "Add to iCloud calendar", "Needs RSVP").
- Link cards.
- A docked "Reply as alex@… R / Reply all / F forward" bar, and thread tags.

**reading-02 Reply identity, differences**

- The design docks the reply inline in the reader; the app uses a modal sheet.
- The design's picker lists **every** identity across all mailboxes (8), with provider names. The app lists the identities it knows; aliases come from E.
- Missing: a Reply / Reply all toggle inside the composer, a signature chip ("Billing signature · auto"), and an attachment chip.

**reading-03 Reply sending, differences**

- In the design, the docked composer shows "Sending…" with a progress hairline and a "Queued · 5s undo window" footer.
- The list row gets a **Replied** tag.
- The toast sits at the bottom with a countdown.
- Product question: the design says a **5 s** undo window everywhere (also settings-07 and compose-06); the app uses 10 s.

**reading-04 Forward split, differences**

- The design puts Reply / Reply all / Forward on a segmented control in a docked composer.
- To is a **recipient chip**.
- A warning "Sending from a different mailbox than it arrived" offers a one-click "Use alerts@harbor.example".
- The forwarded message is a collapsed card ("arrived at …").
- Code and log blocks in plain-text mail render as monospaced blocks; the app renders them as paragraphs.

**reading-09 Attachments & Quick Look, missing**

- MIME part metadata: name, type, size and content-id, from IMAP BODYSTRUCTURE, Graph `/attachments` and the Resend payload.
- An encrypted attachment cache.
- An attachment strip ("5 attachments · 20.5 MB", Download all).
- Card tiles with thumbnails.
- **Quick Look** (Space, ← →, page thumbnails) through `QLPreviewPanel`.
- Download, **Share** (`rune::share`) and Open in Preview.
- Drag-out (`El::drag_out`).
- The Attachments chip already exists, but nothing shows the attachments themselves.

### Compose (8)

| Frame | Status | Evidence | Differences / missing | Pkg | Size |
|---|---|---|---|---|---|
| compose-01 New window | 🟡 | `--scene compose` | From pill, To, Subject, body, autosave, send later and undo exist. Missing items listed below the table. [shot](audit/compose-01-new-window.jpg) | C | L |
| compose-02 Recipient autocomplete | ❌ | none | A local contacts index built from stored headers, ranked by recency **per identity**. Suggestions grouped "Last talked via support@fernhill.example", and the From pill auto-switches to that identity. Arrow keys, Return and Esc. [shot](audit/compose-02-recipient-autocomplete.jpg) | C | M |
| compose-03 Markdown | ❌ | none | A Markdown toggle (⌘⇧M), raw / live-preview split, fenced code, sending HTML + plaintext multipart, and a "Sending via Resend · SPF · DKIM pass" From line. [shot](audit/compose-03-markdown.jpg) | C | M |
| compose-04 Schedule send | 🟡 | `--scene send-later`, `send-later-free` | Presets, Plus gating, the IMAP caveat and Graph / Resend hand-off work. Missing items listed below the table. [shot](audit/compose-04-schedule-send.jpg) | C | M |
| compose-05 Templates | ❌ | none | **Plus.** Listed below the table. [shot](audit/compose-05-templates.jpg) | C | M |
| compose-06 Send states | 🟡 | `--scene undo`, `send-failed` | Undo toast and a failed-send toast with "Open draft" exist. Missing items listed below the table. Motion timing belongs to the motion agent. [shot](audit/compose-06-send-states.jpg) | C, F | M |
| compose-07 Fullscreen · Light | ❌ | none | Focus mode (full window, Esc to minimise, 680 px column, word count and read time in the status bar), plus Light. [shot](audit/compose-07-fullscreen-light.jpg) | C, H | S |
| compose-08 Drafts minimized | ❌ | one compose at a time | Several open drafts, minimised as **draft pills** docked bottom-right (unsaved dot, expand, close). Status bar "2 drafts docked (1 unsaved)". [shot](audit/compose-08-drafts-minimized.jpg) | C | M |

**compose-01 New window, missing**

- Window chrome: traffic lights, expand ⤢, minimise and discard. In the design, compose is a floating window.
- **Recipient chips** with initials, an EXT tag, remove ×, and hover.
- A real Cc row.
- **Format bar**: B, I, link, list, code, quote.
- Markdown ⌘⇧M and the "; templates" hint.
- **Attachments**: picker, file drop, chips, total size.
- A **signature chip** ("Sig · Northwind"); the app inserts `-- \nDisplay name` only.
- A **split Send button** with a ⌄ chevron for later; the app has a separate clock button.
- The hint "Last used with brightwater.example".
- The body is still a Rune TextArea; docs/compose-body.md has the NSTextView follow-up.

**compose-04 Schedule send, missing**

- A **calendar** month grid and a time field (AM/PM).
- A time zone line.
- A "When Jordan is usually online · 10:30 AM her time" suggestion, derived from local history.
- ⌘⇧L, and a "Schedule send ⌘↵" button.

**compose-05 Templates, missing**

- `;` opens a snippet picker (filter, shortcut such as `;export`).
- `{{variables}}` auto-filled from the recipient, with ⇥ to jump to the next variable.
- Preview, and ⌘⇧T to manage.
- Templates stored in the vault, Plus only.

**compose-06 Send states, missing**

- In-button **Sending** spinner, then a **Sent** check morph.
- An **Offline queued** state ("Will send when online · Outbox", Queue button).
- A **Scheduled** chip state, editable until T−60 s.
- Inline **SMTP auth failed** with Re-auth and Retry inside the composer.
- A split chevron.

### Command & search (8)

| Frame | Status | Evidence | Differences / missing | Pkg | Size |
|---|---|---|---|---|---|
| command-01 Palette | 🟡 | `--scene palette` | Close. Listed below the table. [shot](audit/command-01-palette.jpg) | D | S |
| command-02 Palette filtered | 🟡 | `--scene palette-filtered` | Fuzzy filter works. Listed below the table. [shot](audit/command-02-palette-filtered.jpg) | D | M |
| command-03 Search | 🟡 | `--scene search` | Live FTS5 search with operator chips works. Listed below the table. [shot](audit/command-03-search.jpg) | D | L |
| command-04 Search suggest | ❌ | none | Listed below the table. [shot](audit/command-04-search-suggest.jpg) | D | M |
| command-05 Shortcuts | 🟡 | `--scene shortcuts` | The sheet exists: 27 shortcuts in 4 columns. The design has 37 in 5 groups. Listed below the table. [shot](audit/command-05-shortcuts.jpg) | D | S |
| command-06 Go to account | ❌ | sidebar and palette only | A "Switch account" HUD on ⌘0–⌘8 (All Inboxes = ⌘0), with per-account unread, provider, an ACTIVE tag and arrow navigation. The list header becomes the account name and provider. [shot](audit/command-06-go-to-account.jpg) | D | S |
| command-07 Light palette | 🟡 | `--scene palette` | As command-01, plus Light. [shot](audit/command-07-light-palette.jpg) | D, H | — |
| command-08 Triage mode | ❌ | none | Listed below the table. [shot](audit/command-08-triage-mode.jpg) | D | M |

**command-01 Palette, missing**

- The current reply identity as a chip in the input.
- A **Go to** group with Needs reply.
- An **Accounts** group with ⌘1–⌘8 and unread counts.
- "Start keyboard triage ⇧T".
- Footer "⇥ actions" (submenus), and "34 commands".

**command-02 Palette filtered, missing**

- Highlighted matched substrings and an "N matches" count.
- A **submenu**: "Snooze until…" opens a nested snooze picker with a natural-language time field.
- "Unsnooze conversation ⇧H", "Set default snooze presets ⌘,".
- A **Currently snoozed** results group.

**command-03 Search, missing**

- A dedicated search layout:
  - a **facets** column (Accounts, Date, Has, Folder) with counts and checkboxes;
  - results **grouped by account** with highlighted terms and attachment names;
  - a **preview pane** with "Open thread ↵ / Reply as … R / Archive E" and Quick Look.
- Operators: `after:` `before:` `account:` `filename:` `label:` `is:needs-reply` `has:pdf` / `has:calendar`.
- Removable chips (×), and timing ("84 results · 41ms").
- **Save search ⌘S** (Plus smart folders).

**command-04 Search suggest, missing**

- **Recent searches**, local and device-only, with ⌘⌫ to remove.
- **Saved searches** (Plus, in the vault) with ⌥1–4.
- **Scope to mailbox** (inserts `account:`, ⌘1–8).
- An **operator reference**: Tab to complete, click to insert.

**command-05 Shortcuts, missing**

- A filter field (/).
- A **Gmail-style keys** toggle.
- An **Accounts** group: ⌘1–8, ⌘0, account HUD, cycle From ⌘⇧F, sync all ⌘R.
- A **View** group: ⌘\ sidebar, ⌘⇧R reading mode, density, ⌘⇧L light / dark, expand all.
- Triage: Unsubscribe, Select conversation X, Start triage.
- Compose: Schedule send, Attach file, Insert snippet, Discard draft.

**command-08 Triage mode, missing**

- A full-window inbox-zero sprint with progress (11 / 28, 39 %), cleared count and timer.
- Up next.
- Big key buttons: Archive E, Reply R, Snooze S, Unsubscribe U, Next J.
- Keep unread ⇧U and an undo toast.
- **Unsubscribe** uses List-Unsubscribe (RFC 8058 one-click POST, or mailto).

### States (9)

| Frame | Status | Evidence | Differences / missing | Pkg | Size |
|---|---|---|---|---|---|
| states-01 Inbox zero | ⏳ | `--scene empty` ("No mailboxes yet" / "Nothing here") | **In progress: onboarding agent.** The design has an illustration, "Inbox zero across 8 mailboxes", stats (archived today, snoozed, average reply), Next up · snoozed list and key hints. | — | — |
| states-02 First sync | ⏳ | `--scene backfill` (2 pt coverage bar and status text) | **In progress: onboarding agent.** The design has per-account progress in the sidebar, skeleton rows, an account sync queue panel with counts, ~time remaining and Pause backfill. | — | — |
| states-03 Offline mode | 🟡 | `--scene offline` (Pentelic-offline banner) | Covers only the cloud being unreachable. Listed below the table. [shot](audit/states-03-offline-mode.jpg) | F | M |
| states-04 Auth expired | 🟡 | `sync_errors`: alert icon on the account plus status bar text | Missing a dismissible banner ("Outlook stopped syncing 2h ago · Microsoft needs you to sign in again", **Reconnect**, **Pause account**), "sign in required" under the account in the sidebar, "7 of 8 active" in the header, and a re-auth flow that reopens Graph PKCE or the IMAP password field for that account. [shot](audit/states-04-auth-expired.jpg) | F | M |
| states-05 Errors & feedback board | 🟡 | `--scene send-failed` (toast "SMTP: 535 …") | Six inline variants. Listed below the table. [shot](audit/states-05-errors-feedback-board.jpg) | F | L |
| states-06 Loading & skeleton board | 🟡 | "Loading message…" text, spinners on the waiting and unlock screens, coverage bar | Listed below the table. [shot](audit/states-06-loading-skeleton-board.jpg) | F | M |
| states-07 Search no results | 🟡 | `search` scene's "No matches" text | Has "No matches" and the operator hint. Missing "Did you mean **stripe**? · 14 hits" (spelling correction from the local term index), "Search in all accounts including Archive", Reset filters Esc, recent searches, and a clickable operator grid. [shot](audit/states-07-search-no-results.jpg) | D | S |
| states-08 Notifications, menu bar & Dock | ❌ | nothing in code | See package G. [shot](audit/states-08-macos-notifications-menu-bar.jpg) | G | L |
| states-09 Context menus & drag-and-drop | ❌ | nothing in code | See package G. [shot](audit/states-09-context-menus-drag-and-drop.jpg) | G | M |

**states-03 Offline mode, missing (mail offline)**

- Network reachability.
- An **Outbox** folder in the sidebar with a count. The outbox exists in the worker; it isn't shown.
- "queued" tags on rows.
- "cached · last sync 14m ago" in the route bar.
- A queued-reply card (Edit reply, Cancel send).
- Search placeholder "Search local cache".
- Status bar "offline · 2 messages queued · changes will sync".
- A "Reply queued · View outbox" toast.

**states-05 Errors & feedback board, missing**

- **Send failed** as a card: account, server, raw response, Update password, Open in Outbox, SMTP log.
- **Bounce**: parse the DSN or mailer-daemon message into a card with "Resend to closest contact".
- **Attachment too large**, using per-identity caps (needs attachments, C).
- **Rate-limited (429)**: banner with a Retry-After countdown and queue (Graph and Resend already honour it silently).
- **Certificate changed**: TLS fingerprint pinning per IMAP host, with Trust fingerprint.
- **Disk almost full**: store size, Trim attachments.

**states-06 Loading & skeleton board, missing**

- **Skeleton list rows** in both densities.
- A **reading-pane skeleton**, shown only after a 180 ms threshold.
- A **⌘R "Checking 8 accounts…"** drawer.
- Hairline indeterminate progress, and per-account hue progress tracks.
- **Loading buttons** (ink, ghost, accent and danger with a spinner).
- The square 2×2 spinner as a shared part.

### Settings (9)

Every option, and whether it exists:

| Frame | Status | Options in the design → in the app? | Pkg | Size |
|---|---|---|---|---|
| settings-01 Accounts | ❌ | Listed below the table. [shot](audit/settings-01-accounts.jpg) | E | M |
| settings-02 Account detail | ❌ | Listed below the table. [shot](audit/settings-02-account-detail.jpg) | E | M |
| settings-03 Identities & routing | ❌ | Listed below the table. [shot](audit/settings-03-identities-routing.jpg) | E | M |
| settings-04 Notifications | ❌ | Listed below the table. [shot](audit/settings-04-notifications.jpg) | G | M |
| settings-05 Appearance | ❌ | Listed below the table. [shot](audit/settings-05-appearance.jpg) | E, H | M |
| settings-06 Signatures | ❌ | Listed below the table. [shot](audit/settings-06-signatures.jpg) | E | M |
| settings-07 Keyboard | ❌ | Listed below the table. [shot](audit/settings-07-keyboard.jpg) | E, D | M |
| settings-08 Privacy & advanced | 🟡 | Listed below the table. [shot](audit/settings-08-privacy-advanced.jpg) | E | M |
| settings-09 Accounts · Light | ❌ | As settings-01, plus Light. [shot](audit/settings-09-accounts-light.jpg) | E, H | — |

**settings-01 Accounts**

- Not in the app: the mailbox list (provider logo, account dot, name, protocol, status "Synced · 12,408 messages", **Re-authentication required → Reconnect**, Details ›), **drag to reorder**, colour swatch to change the hue, **Sync all**, Add account ⌘N with a provider list, a **Background sync** toggle ("Keep local index synced in background", menu bar helper) and Quick jump.
- The nav item is greyed today.

**settings-02 Account detail**

- Not in the app:
  - Header: provider, address, Shared mailbox chip, synced time, message count and local size, **Re-authorise**, **Sync now**.
  - Display name.
  - Identity colour (8 hues).
  - Send-as addresses / aliases, with Add alias and Primary / Alias / Verified.
  - Default signature.
  - Reply-from rule ("Match receiving address").
  - Connection info (auth, IMAP, SMTP, token scope).
  - **Sync window** ("Last 2 years").
  - Per-account notifications.
  - **Remove account** (danger zone).

**settings-03 Identities & routing**

- Not in the app:
  - "Automatic reply matching is always on". This exists as behaviour (`Store::reply_identity`).
  - **Routing rules**: when sent to, when replying to, when subject has → reply as an identity plus signature, evaluated top to bottom, with 30-day hit counts and on / off toggles.
  - An inline new-rule form.
  - Test against address.
  - Fallback: default identity for new threads.
  - **Warn on manual identity mismatch**. The reading-04 warning depends on this.

**settings-04 Notifications**

- Not in the app:
  - A live banner preview and Send test banner.
  - Only notify for Needs reply.
  - Notification sound (picker).
  - **Quiet hours** (from / to, timeline).
  - **Per-account** level: Needs reply / All mail / Failures / Muted.
  - **VIP senders** (Always / Daytime), and Allow VIPs during quiet hours.

**settings-05 Appearance**

- Not in the app:
  - **Theme: Dark / Light / System**.
  - Accent (fixed Link Blue).
  - **Density** Comfortable / Compact.
  - **Preview lines** 1 / 2 / 3.
  - **Font size** 12–16.
  - **Reading pane font** Inter / Newsreader.
  - **App icon**: Dark nib / Light paper / Pixel. Alternate icons are listed under Plus in ACCOUNTS.md ("extra themes and app icons").

**settings-06 Signatures**

- Not in the app:
  - Signatures by identity, plus a "No signature" list.
  - A **Markdown** editor with Split / Preview and a WYSIWYG preview of a reply.
  - "Use on: New & replies / Replies only".
  - **Insertion behaviour**: RFC 3676 `-- ` delimiter, and insert above the quoted text.
- Today the "signature" is the display name, and the vault has a signatures collection with nothing editing it.

**settings-07 Keyboard**

- Not in the app:
  - A list of every command with filters (All / Triage / Navigation / Compose / Conflicts).
  - **Click to record** a new binding.
  - **Conflict detection** with Reset.
  - **Presets: Penmail / Superhuman / Gmail**.
  - Reset all.
- Bindings are hard-coded in `main.rs::on_key`.

**settings-08 Privacy & advanced**

- In the app: crash reports (opt-in), the activity flag, and "Never collected".
- Not in the app:
  - "Your mail never touches our servers" hero.
  - **Block remote images** toggle. Today images are always blocked; that's fine, but there's no toggle.
  - **Tracker & UTM stripping**.
  - **Read receipts: Never** (ignore MDN).
  - **Local storage** usage (index, files, meta) with **Compact**.
  - **Config penmail.json** Import / Export.
  - **Open data folder**.
  - **Developer: local REST API (127.0.0.1:7777), CLI, webhooks.** Product decision; see the end of this document.

---

### Brand (7)

| Frame | Status | Evidence | Differences / missing | Pkg | Size |
|---|---|---|---|---|---|
| brand-01 Die cut (production) | ✅ | `icons::MARK`, `assets/app-icon.png` | The mark's pocket, flap (70 %) and lip (20 %) match. The app icon is the dark die cut. | — | — |
| brand-02 Identity family | ✅ | bundle icon, DMG (#23) | Matches. The alternate icons in settings-05 are separate work (E, Plus). | — | — |
| brand-03 Color system | 🟡 | `theme.rs` | All 17 dark colour tokens match exactly, as do all 8 account hues. Missing: the **light scale** (11 steps plus accent `#3B5CF6`, success `#1F8A4C`, warning `#A86B00`, danger `#D0372A`), and the `--color-on-accent`, `--color-scrim` (rgba 0,0,0,.56) and `--color-shadow` tokens. `ui/compose.rs` hard-codes `Color::BLACK.alpha(0.45 / 0.5)`. | H | S |
| brand-04 Type system | 🟡 | `theme::size`, `FONTS` | OpenMono (calt 0), Inter 400 / 500 / 600 and Geist Pixel are bundled and sizes 12–64 match. Missing: **Newsreader 16pt** (`--font-read`, reading mode and reading-pane font), `--text-lg` 17, `--text-4xl` 44, `--text-6xl` 88, and the leading tokens (1.12 / 1.3 / 1.5 / 1.65) as named constants. | H | S |
| brand-05 Components · Dark | 🟡 | `ui/parts.rs` | Button has 3 of 5 tones: no **accent**, no **danger** (danger buttons are hand-rolled), and no loading state. IconButton has no `active` state. Toggle lives privately in `ui/settings.rs`. Details are in the component table below. | P0 | S |
| brand-06 Components · Light | 🟡 | as above | Light. | H | — |
| brand-07 Iconography & voice | 🟡 | `icons.rs` | 25 of the 40 Lucide glyphs are present. Missing and substituted glyphs are listed below. Voice and casing rules are followed in app copy (sentence case, no colons in headings and buttons, exact server errors). | P0 | S |

**brand-07 Iconography, glyph gaps**

- Missing: image, link-2, bold, italic, code, quote, sparkles, command, tag, users, bell, globe, ellipsis.
- Substituted:
  - `shield` → should be **shield-check**
  - `file` → **file-text**
  - `pen` → **square-pen**
  - `alert` (circle) → **alert-triangle**
  - `trash` → **trash-2**
- Extras outside the set are fine as long as they're Lucide at 1.5 px: log-out, wifi-off, laptop, key, user, card, arrow-left, external, lock, enter.

### Motion (7): ⏳ in progress, motion agent (branch `feat/motion-tokens`, owns `docs/MOTION.md`)

| Frame | Status | Notes from the audit |
|---|---|---|
| motion-01 Principles & tokens | ⏳ | No motion tokens in `theme.rs` yet. Easing curves: ease-out (0.32, 0.72, 0, 1), ease-in-out, ease-pop (micro only); durations 120–600 ms; reduced-motion crossfade. |
| motion-02 Inbox triage | ⏳ | Archive slides and collapses, snooze folds into the clock, the read dot shrinks, star pops, undo toast. Rows are virtualised (`virtual_rows`), so the motion needs exit-animation support. |
| motion-03 Reply & send | ⏳ | Quick reply grows ⇧⌘E, the From identity rolls ⇧⌘F, the send button morphs. Depends on the docked composer (C). |
| motion-04 Pane & navigation | ⏳ | 6 px rise and crossfade on thread open, a gliding J/K highlight, sidebar collapse ⌘\ (needs A's rail), palette open. |
| motion-05 Micro-interactions | ⏳ | Press scale 0.98, hover fills, Kbd press, toggle knob, sync dot. |
| motion-06 Onboarding moments | ⏳ | Shared with the onboarding agent. |
| motion-07 Haptics & sound | ⏳ | `rune::haptics` exists at the pinned rev. Sounds are opt-in. Prefs live in Settings → General, which the canvas doesn't otherwise define; coordinate with E. |

### Marketing (8): N/A

marketing-01…08 are for pentelic.ai, not the app.

### Brief (1): N/A

`00 · Penmail brief`. Read for scope:

- One unified inbox, every provider, reply as the right you.
- Keyboard first.
- Local, private, open.
- The canvas map points to the groups above.

---

## Components (82 on the canvas vs `ui/*`)

| Group | Component | In the app | Status |
|---|---|---|---|
| Shared (14) | Kbd | `parts::kbd` | ✅ |
| | Button | `parts::button`: ink / ghost / quiet, sm / md / lg | 🟡 no accent, danger or loading |
| | IconButton | `parts::icon_button` | 🟡 no active state |
| | AccountDot | `parts::account_dot` | ✅ |
| | ProviderBadge | `add_account::badge` (private) | 🟡 not in the reader route bar or settings |
| | Chip | `parts::chip` | ✅ |
| | Input | `parts::field` | ✅ |
| | Toggle | `settings::toggle` (private) | 🟡 move to parts |
| | Avatar | `parts::avatar` | ✅ |
| | TrafficLights | native (Rune chrome) | ✅ |
| | SidebarItem | `inbox::side_item`, `settings::nav_item` | ✅ |
| | MessageRow | `inbox::msg_row` | 🟡 no compact density, tags, checkbox or Replied / queued tags |
| | StatusBar | `inbox::status`, `parts::status_plain` | ✅ |
| | Toast | `compose::toast` | 🟡 no countdown hairline |
| Account (9) | AccTitlebar, AccPlanBadge, AccCheck, AccRecoveryKeyGrid, AccRuleRunBadge, AccLimitMeter, AccDeviceRow, AccRuleRow, AccPlanRow | `parts::titlebar`, `limit_sheet::{plan_badge,meter}`, `encryption::{check,grid}`, rows in `ui/settings.rs` | ✅ all 9 |
| Settings (5) | SetSection, SetRow, SetPageHeader | `settings::{sec_head,set_row,page_header}` | ✅ |
| | SetSelect | `settings::pick` is a segmented control; no dropdown | ❌ |
| | SetAccountRow | none | ❌ (E) |
| States (6) | StSpinner | `welcome::spinner`, `encryption::small_spinner` (private, duplicated) | 🟡 |
| | StProgress | `inbox::coverage_bar`, `limit_sheet::meter` | 🟡 no indeterminate sweep or hue tracks |
| | StBanner | `inbox::offline_banner` only | 🟡 make generic (F) |
| | StSkeletonRow | none | ❌ (F) |
| | StMenuItem | none (no context menus) | ❌ (G) |
| | StNotification | none | ❌ (G) |
| Inbox (8) | InbGroupHeader | day-bucket header in the list | 🟡 no account groups |
| | InbMenuItem | rows in the snooze and move sheets | 🟡 |
| | InbAccountFilterDot, InbTag, InbBulkRow, InbMergedRow, InbTreeItem, InbRailItem | none | ❌ (A) |
| Reading (6) | ReadMsgHeader | reader head | ✅ |
| | ReadIdentityOption | `compose::from_menu` rows | ✅ |
| | ReadRouteBar | reader route row | 🟡 no provider badge, SPF/DKIM or cached state |
| | ReadCollapsedMsg | `inbox::earlier_row` | 🟡 can't expand |
| | ReadAttachmentTile | none | ❌ (B) |
| | ReadQuickReply | none | ❌ (I) |
| Command (6) | CmdRow | `palette::item_row` | ✅ |
| | CmdShortcutRow | `shortcuts::column` rows | ✅ |
| | CmdQueryChip | search chips | 🟡 no remove × |
| | CmdAccountRow, CmdFacetRow, CmdTriageKey | none | ❌ (D) |
| Compose (8) | CmpFromPill | `compose::from_pill` | ✅ |
| | CmpRecipient, CmpFormatBar, CmpAttachment, CmpContactRow, CmpTemplateRow, CmpDraftPill, CmpGroupHeader | none | ❌ (C) |
| Onboarding (6) | OnbProviderCard | `add_account::tile` | ✅ |
| | OnbTitlebar | `parts::titlebar` (no step progress) | ⏳ |
| | OnbAccountRow, OnbShortcutCard, OnbHeroSourceRow, OnbHeroMailRow | none | ⏳ onboarding agent |
| Brand (4) | BrdLogoMark | `icons::MARK` | ✅ |
| | BrdBoardHeader, BrdSectionHead, BrdRuleTile | spec boards only | N/A |
| Motion (4) | MoSpecHeader, MoSpecCard, MoBoardFooter, MoSectionBar | spec boards only | N/A |
| Marketing (6) | MktNav, MktFooter, MktFeature, MktProviderTile, MktFAQItem, MktCodeBlock | site only | N/A |

Totals: ✅ 27 · 🟡 14 · ❌ 23 · ⏳ 5 · N/A 13. Total 82.

## Cross-cutting findings

### Light mode (does the app support Light? No)

- `theme::ink()` returns the dark palette and `ui::view` uses it for every screen. There is no `Appearance` setting.
- Rune passes `Env::system_dark` and `cx.system_dark()`. The UI test harness already sets `system_dark: true`.
- Needed:
  - an `Ink::light()` from brand-03;
  - an `appearance` device pref (Dark / Light / System, from settings-05 and onboarding-07);
  - `ui::view` picking the palette;
  - the hard-coded `Color::BLACK` shadows and scrims replaced with tokens;
  - the WKWebView reader's background matched (HTML paper stays white);
  - `--appearance light` for headless scenes, so `scripts/shots.sh` can render both.
- Light frames affected: inbox-01, account-01L, account-05L, account-07L, reading-08, compose-07, command-07, settings-09, onboarding-10 (⏳) and brand-06.

### Typography and colour tokens (brand-03/04)

- Dark colours, account hues and the 12–64 px scale match token for token.
- Gaps: the light scale, scrim / shadow / on-accent, Newsreader, text-lg / 4xl / 6xl, and named leading constants. All small; P0 and H.

### Iconography

- 25 of 40 canvas glyphs; 13 missing and 5 substituted (brand-07 above).
- The 13 missing are needed by compose (bold, italic, code, quote, link-2, image), command (command, users), labels (tag), notifications (bell), the overflow menu (ellipsis), privacy (globe, shield-check) and AI (sparkles).

### macOS integration

| Surface | In the app? | What Rune at `05dcf2b` already offers | Pkg |
|---|---|---|---|
| Notifications (banners, Reply / Archive / Snooze actions, inline reply) | ❌ | `rune-notify` (UNUserNotification: actions, reply field, permission, post / remove). Not yet a dependency. | G |
| Dock badge (Needs reply by default, unread optional, "!" when auth is paused) | ❌ | `WindowHandle::set_taskbar(Taskbar::badge(n, …))` → `NSDockTile.badgeLabel` | G |
| Menu bar extra (320 px list, hover actions, ⌘⇧M, keeps running when closed) | ❌ | `rune::tray` (`TraySpec`, menu, popover-window pattern), `AppHandle::set_dock_icon` | G |
| Context menus (row: Reply, Reply as…, Forward, Archive, Snooze, Move, Label, Mark unread, Mute, Copy link, Block) | ❌ | `El::on_secondary_press`, `rune_kit::context_menu`. Over the WKWebView, Rune can't draw on top (#1369), so the reader needs a native `NSMenu`. | G |
| Drag-and-drop: rows onto folders, including cross-account (copy, then archive) | ❌ | `rune_kit::sortable` `on_drop_onto`, element drag | G, A |
| Drag files into compose | ❌ | `El::on_drop_files`, `App::on_file_drag` | C |
| Drag attachments out | ❌ | `El::drag_out(DragItem)` | B |
| Quick Look | ❌ | not in Rune; `QLPreviewPanel` through objc2 (the app already uses objc2 / AppKit) | B |
| Share | ❌ | `rune::share` | B |
| Services (for example "New Penmail message with selection") | ❌ | `NSServices` in `bundle/Info.plist.in` plus a provider object | G |
| App menus (File, Edit, Mailbox, Message, View, Window, with shortcuts; states-08 menu bar) | 🟡 only "Check for Updates…" | `App::menu_item`, `native_menu` | G |
| `mailto:` default mail app (not on the canvas, expected of a mail client) | ❌ | `CFBundleURLSchemes` lists only `penmail` / `penmail-dev` | G |
| Haptics (motion-07) | ❌ | `rune::haptics` | ⏳ motion |
| Full screen | ✅ native | `rune_mac::toggle_full_screen` | — |

### Product rules

- **Gmail** stays "coming soon": account-11 / onboarding-02 show it disabled, which is correct today. onboarding-03 and the Gmail-label parts of inbox-07 wait.
- **Plus gating**, from ACCOUNTS.md §2:
  - templates (compose-05);
  - smart views and saved searches (inbox sidebar, command-04);
  - extra themes and app icons (settings-05);
  - send later (done);
  - cross-account rules (done).
- **Follow-up reminders** (Plus) and **apply rules to existing mail** (Plus) are in ACCOUNTS.md but **have no frame**. Design them or drop them from the plan table.
- **Passkeys** appear in account-01 and account-05 but are disabled. Update the design.

---

## Work packages

Packages are built to run in parallel. Each one owns its files, and where two packages need the same file, the plan says who adds the hook.

### P0 · Foundations (land first, 1 agent, S–M)

- Split `ui/inbox.rs` (979 lines) into `ui/inbox/{mod,toolbar,sidebar,list,row,reader,status}.rs`.
- Split `ui/settings.rs` into `ui/settings/{mod,account,devices,plan,rules,privacy}.rs`.
- Move the key table out of `main.rs::on_key` into `keys.rs` (commands plus default bindings).
- Promote the shared parts to `ui/parts.rs`: toggle, spinner, progress, banner, menu item, tag, provider badge.
- Button gets accent, danger and loading; IconButton gets `active`.
- Add the missing tokens (text sizes, leading, scrim / shadow / on-accent) and the 13 Lucide glyphs plus the 5 swaps.
- **No behaviour change.** `scripts/shots.sh` output must be pixel-identical.
- Doesn't touch motion (motion agent) or onboarding files.
- After P0, every package below owns distinct files.

### A · Inbox views and list features (L; can split A1 list / A2 sidebar)

- **Frames:** inbox-unified (sidebar and list parts), inbox-02, -03, -04, -05, -06, -07, -08, inbox-09 (non-AI counts), states-01 follow-up after onboarding.
- **Owns:** `ui/inbox/{sidebar,list,row}.rs`, `state.rs` folder / filter / selection logic.
- **pm-store queries:**
  - Needs reply: heuristic, not AI.
  - Starred view.
  - Cross-account merged threads by Message-ID.
  - Mailbox tree.
  - Snoozed and scheduled grouping.
- **Also:** bulk ops through the op log; the density and preview prefs; fix the dead sidebar toggle.
- **Depends on:** P0. Gives G the Needs-reply count for the Dock badge.

### B · Reading view, attachments and Quick Look (L)

- **Frames:** reading-01, -05, -06, -09, the reader parts of inbox-unified, reading-04 (code blocks, forwarded card).
- **Owns:**
  - `ui/inbox/reader.rs`;
  - a new `ui/reading_mode.rs`;
  - `pm-render` (image allowlist, tracker count, appearance);
  - `pm-core` `Attachment` (incoming);
  - attachment parsing in `pm-sync` (IMAP BODYSTRUCTURE, Graph `/attachments`, Resend);
  - an attachment cache in `pm-store` (encrypted files under `bodies/`);
  - a new `macos/quicklook.rs`.
- **Builds:** thread expand / collapse and quote folding; ICS invite card (RSVP replies go through C's send); SPF / DKIM from `Authentication-Results`; Newsreader; Share; drag-out.
- **Depends on:** P0. Leaves the docked-reply slot in the reader for C.

### C · Compose extras (L)

- **Frames:** compose-01…08, reading-02 / -03 / -04 (docked reply, identity UI), compose-06 send states.
- **Owns:** `compose.rs`, `ui/compose.rs`, `pm-core/compose.rs` (outgoing attachments), multipart send in `pm-sync` (SMTP via lettre multipart, Graph `attachments`, Resend `attachments`), and a contacts index in `pm-store` (new migration).
- **Builds:**
  - recipient chips and autocomplete;
  - attachments and file drop;
  - markdown (pulldown-cmark → HTML + text) and the format bar;
  - templates (Plus, vault collection);
  - schedule-send calendar;
  - send-state machine (sending, sent, queued offline, scheduled, auth-failed retry);
  - focus mode and word count;
  - multiple drafts with docked pills;
  - the docked inline reply rendered into B's slot;
  - signature insertion from E's data;
  - the NSTextView body island (docs/compose-body.md) if formatting needs it.
- **Depends on:** P0. Uses E's signatures and identities model; until E lands, the current display-name signature stays.

### D · Command palette, search, go-to-account, triage (M–L)

- **Frames:** command-01…08, states-07, the palette parts of inbox-05.
- **Owns:** `palette.rs`, `ui/palette.rs`, `ui/shortcuts.rs`, a new `ui/search.rs` (facets, groups, preview), a new `ui/triage.rs`, `pm-store/query.rs` and search, and `keys.rs` entries.
- **Builds:**
  - operators `after:` / `before:` / `account:` / `filename:` / `label:` / `is:needs-reply`;
  - did-you-mean from an FTS vocabulary table;
  - recent searches (device pref);
  - saved searches (Plus, vault);
  - palette submenus, highlights and the account group;
  - the ⌘0–8 account HUD;
  - triage mode with List-Unsubscribe.
- **Depends on:** P0. Uses A's Needs-reply query when present.

### E · Settings screens (L; can split E1 mailboxes / E2 preferences)

- **Frames:** settings-01, -02, -03, -05, -06, -07, -08, -09, plus the account-05 / -06 / -11 deltas and the settings filter (⌘F).
- **Owns:**
  - `ui/settings/{accounts,account_detail,identities,signatures,appearance,keyboard,privacy}.rs` and `settings.rs`;
  - vault records for identities, aliases, routing rules and signatures (`pm-vault` collections already list identities and signatures);
  - per-account settings (colour, display name, sync window);
  - **remove mailbox**;
  - storage usage and compact;
  - the keyboard remapper (on P0's `keys.rs`) with presets;
  - account-05: per-method sign-in rows and Delete account;
  - account-06: signed-out devices;
  - account-11: picker order and plan eyebrow.
- **Depends on:** P0. H for the Appearance page's live theme (it can land the page and wire it when H merges). The Notifications page belongs to G.

### F · System states (M)

- **Frames:** states-03, -04, -05, -06, compose-06 (failed and offline variants with C).
- **Owns:**
  - new `ui/banners.rs` and `ui/skeleton.rs`;
  - error classification in `worker.rs` / `sync.rs`;
  - `pm-sync` error kinds (auth expired, rate-limited with Retry-After, TLS fingerprint change, DSN parse);
  - network reachability and the Outbox folder view;
  - the ⌘R "check all accounts" drawer;
  - disk-space check;
  - the re-auth flows (Graph PKCE for the account, IMAP password).
- **Depends on:** P0. "Attachment too large" needs C's attachments.

### G · macOS integration (L)

- **Frames:** states-08, states-09, settings-04 (Notifications page and model), the inbox-07 drag parts.
- **Owns:**
  - new `app/penmail/src/macos/{notify,dock,tray,menus,services}.rs`;
  - `bundle/Info.plist.in` (Services, `mailto:`);
  - the app setup in `main.rs`;
  - `ui/settings/notifications.rs`;
  - notification prefs (per account, quiet hours, VIPs; device prefs `pref.notify.*`);
  - context menus (adds `.on_secondary_press` to A's row and the sidebar items: one hook line each, agreed with A);
  - native `NSMenu` over the reader;
  - drag rows onto folders (cross-account = copy, then archive, through the op log).
- **Depends on:** P0, and A for Needs reply (the badge falls back to unread).

### H · Light mode and theme (M)

- **Frames:** all 10 light frames, brand-03 / -04 / -06.
- **Owns:** `theme.rs` (`Ink::light`, Newsreader font), `ui/mod.rs` palette selection, the appearance pref, the `pm-render` reader background, the headless `--appearance`, and `scripts/shots.sh` light pass.
- **Depends on:** P0. Small enough to land second, so later packages build against both palettes.

### I · On-device AI (pending a lead decision)

- **Frames:** reading-07 (summary plus quick-reply chips), inbox-09 (AI parts only).
- **Would own:** a new `crates/pm-ai` (a provider trait; the macOS implementation over a small Swift static library for Apple's FoundationModels, called through a C ABI), `ui/inbox/reader.rs` summary card (hook agreed with B), and a setting to turn it off.
- **Size:** L.
- **Blocked on the decision below.**

### Dependency order

```
P0 ──┬─ H ──────────────┐
     ├─ A ──(needs-reply)─ G
     ├─ B ──(reply slot)── C ──(attachments)── F
     ├─ D
     ├─ E (Appearance page waits on H; signatures feed C)
     └─ I (after the decision; card slot from B)
```

**Shared-file etiquette after P0:**

- `main.rs`: only G touches app setup. Packages register keys in `keys.rs` and append, not reorder.
- `state.rs`: A owns the list and folder sections. Others add fields in their own sub-structs (`state.compose`, `state.search`, `state.triage`, …).
- Migrations are append-only: take the next number when merging, not when starting.

---

## Decisions for the lead

1. **On-device AI (reading-07 summary, inbox-09 morning briefing).**
   - ACCOUNTS.md §5 allows on-device only: nothing sent to our servers or a third party, and nothing used for training.
   - The obvious engine is **Apple's FoundationModels**.
   - That framework needs **macOS 26 Tahoe on Apple silicon with Apple Intelligence turned on**. Penmail supports **macOS 15 Sequoia and Intel**, so the feature would be missing for part of the user base.
   - It is also a Swift-only API, so it needs a small Swift bridge in the Rust build.
   - The alternative is a bundled local model, such as a llama.cpp-class runtime. That means a large download and more RAM, but it works on 15 and Intel.
   - **Question:**
     - Do we ship summaries and quick replies at all?
     - If so, on FoundationModels only (Tahoe and Apple silicon, hidden elsewhere) or with a bundled local model?
     - Should it be on by default?
     - Is it Plus?
   - Meanwhile the briefing's **counts** and the **Needs reply** heuristic are not AI and can ship in A.
2. **Undo send window:** 5 s (the canvas, everywhere) or 10 s (the app today)? Or a setting?
3. **Settings → Developer:** local REST API on 127.0.0.1, a CLI, webhooks, and `penmail.json` import / export. These are new attack surface and support scope. Build, defer, or drop?
4. **Keymap presets** (Superhuman / Gmail) in settings-07 and onboarding-07: yes or no?
5. **Compose as a separate window** (compose-01 shows its own traffic lights) or keep the in-window sheet plus focus mode?
6. **Plus items with no frame:** follow-up reminders, apply rules to existing mail. Design them, or take them off the plan table?
7. **Design copy to refresh on the canvas:** passkey mentions (account-01, account-05) and the add-mailbox order (account-11).
