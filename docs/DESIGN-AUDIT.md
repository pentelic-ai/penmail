# Design audit: every Doop frame vs the app

## Final audit 2026-12-06

Audited against `origin/main` at `be04802` (#46). Canvas `AuTr-Z_6FV`, 100 frames, mirrored in `../designs`.

| | Frames |
|---|---|
| ✅ matches | **40** |
| ⚠️ justified difference | **24** |
| ❌ gap | **13** |
| N/A (brand, brief, marketing, motion spec boards) | **23** |
| **Total** | **100** |

**Method**

- Every app frame was re-rendered with `doop screenshot` (stale PNGs were re-rendered first).
- Every scene was rendered dark and light with `scripts/shots.sh`, into `docs/shots/` and `docs/shots/light/` (1440×900 @2x).
- Each frame got a side-by-side, app on the left and Doop on the right, both at 1440×900. Every one was viewed. The side-by-sides are outside the repo, in the session temp dir (`…/opencode/audit/<frame>.png`).
- A contact sheet of all 114 light scenes was checked. Every scene renders in the light palette, with no dark panels left over.
- **⚠️ only for allowed reasons:**
  - lead decisions (`work/parity-decisions.md`): Gmail coming soon, no passkeys, Developer page deferred, undo send 10 s;
  - sample-data counts and names, including which scene state is shown (for example, the docked reply resting instead of open);
  - a Doop frame taller than 900 pt;
  - motion listed as `later` in `docs/MOTION.md`.
- **Banned sample names:** none appear exactly (XOGENT, CaseWizard, Barganier, Coolify, Priya Patel, Marcus Webb). Two leftovers are close:
  - `priya.p@lakeside.example` in the bounce sample (states-05), which Doop renamed to `m.santos@`;
  - `Jules Patel` in the autocomplete sample.

  Both are in the gap list.

**Gaps (❌), briefed for the coder in `work/packages/M.md`**

1. account-11: the add-mailbox order no longer matches the updated canvas.
2. onboarding-02: no Proton (Bridge), Yahoo or Zoho tiles.
3. onboarding-06: an empty "y = 0" rail sits above the list.
4. onboarding-07: the System theme preview overflows its card, and the keymap and density previews differ.
5. onboarding-09: the coach mark has no dim scrim or spotlight on the route badge.
6. compose-03: the raw Markdown pane has no syntax styling.
7. settings-06: the signature editor has no syntax styling (same fix as 6).
8. settings-08: the "Never collected" row and "Off by default" are missing.
9. states-02: the first-sync inbox lacks per-account progress, arriving and skeleton rows, the time remaining and Pause backfill.
10. states-03: list rows have no "queued" tags.
11. states-05: the footer caption overlaps cards 05 and 06, and `priya.p@` is still in the sample.
12. states-06: the footer caption overlaps the bottom cards.
13. states-09: the drag card counts messages as "5 threads".

Cross-cutting: provider product names still differ from the canvas ("Resend" vs "Resend Inboxes", "Microsoft 365" vs "Microsoft Outlook" for outlook.com, "iCloud" vs "iCloud Mail").

**Motion** (`python3 scripts/motion-inventory.py`): 167 keyframes. 136 done, 6 later, 20 n/a, 5 todo.
- The 5 todo: `subin`, `cmp-grow`, `cmp-extra`, `sendpulse`, `progin`.
- Wired but still marked todo: `subin` (`ui/palette.rs:339`), and `cmp-extra` in the compose window only.
- Details are in `work/packages/M.md`.

**Note for the lead:** the canvas is inconsistent about the app mark.
- brand-02 is the die-cut envelope, which the app uses for the Dock and banners.
- states-08 (edited 2026-12-06) and settings-05 show a nib / "P" glyph.

Confirm which mark is current.

## Frame-by-frame

Columns: Frame · Status · Scene(s) · Notes.

### Account (14): ✅ 10 · ⚠️ 3 · ❌ 1

| Frame | Status | Scene | Notes |
|---|---|---|---|
| account-01 Welcome / Sign in | ✅ | `welcome` | Matches. The footer copy omits passkeys (decision). |
| account-01 Welcome · Light | ✅ | `welcome` (light) | Matches in light. |
| account-02 Waiting for browser | ✅ | `waiting` | Matches. |
| account-03 Set up encryption | ✅ | `encryption-setup` | Matches. |
| account-04 New device · unlock | ✅ | `encryption-unlock` | Matches. The approver line reads "Code shown on your other Mac", where Doop names the device ("Alex's MacBook Pro · active 2 min ago"). |
| account-05 Settings · Account | ✅ | `settings-account` | Matches: sign-in methods, Delete account, member since, filter. |
| account-05 Settings · Account · Light | ✅ | `settings-account` (light) | Matches in light. |
| account-06 Settings · Devices | ✅ | `settings-devices` | Matches, including Signed out · last 30 days. |
| account-07 Plan limit sheet | ✅ | `limit-mailboxes` | The sheet matches. The scene shows it over the inbox; Doop shows it over Settings → Accounts. |
| account-07 Plan limit sheet · Light | ✅ | `limit-mailboxes` (light) | As above, in light. |
| account-08 Settings · Plan | ⚠️ | `settings-plan` | Gmail is left out of the provider-rules row (Gmail coming soon). |
| account-09 Settings · Rules | ⚠️ | `settings-rules`, `rules-new`, `limit-rules` | Sample rule count (7 vs 9). The extra "Apply to existing mail" button is lead decision 6. |
| account-10 Offline grace notice | ⚠️ | `offline` | The banner, days left and status bar match. Sample: 3 accounts vs 8, and the docked reply is resting rather than open. |
| account-11 Add account picker | ❌ | `add` | The updated canvas order is iCloud 1, Fastmail 2, Other IMAP 3 (preselected), Outlook 4, Resend 5, Gmail. The app has Outlook 1 (preselected), iCloud, Fastmail, Other IMAP, Resend. Subtitles differ too: "Sign in · Microsoft Graph", "API key · Resend Receiving", "App password · IMAP". See M.md. |

### Onboarding (10): ✅ 3 · ⚠️ 3 · ❌ 4

| Frame | Status | Scene | Notes |
|---|---|---|---|
| onboarding-01 Welcome | ⚠️ | `onboarding-welcome` | Matches, including the hero wires and "I have a config file". The Gmail / Google Workspace rows are left out (Gmail coming soon); 6 mailboxes vs 8 (sample). |
| onboarding-02 Providers | ❌ | `onboarding-providers` | Doop has 9 tiles: Google, Microsoft 365, Resend, iCloud, Fastmail, **Proton (Bridge)**, **Yahoo**, **Zoho**, Other IMAP, with 1–9 quick pick. The app has 6, with Gmail disabled. The Gmail part is justified; the three missing presets are not. |
| onboarding-03 Google OAuth | ⚠️ | `onboarding-providers` | Gmail is coming soon, so there is no OAuth screen, and the providers step shows Gmail as coming soon. |
| onboarding-04 Manual IMAP | ✅ | `onboarding-imap`, `onboarding-imap-test` | Matches: autodiscovery log, Test connection, advanced settings. |
| onboarding-05 Resend Inboxes | ✅ | `onboarding-resend`, `onboarding-resend-dns` | Matches. Sample domain is harbor.example vs pentelic.ai. |
| onboarding-06 Accounts added | ❌ | `onboarding-accounts` | An empty hairline labelled "y = 0" sits above the list, with no dots visible. It isn't in this frame, and "y = 0" is a motion-06 spec annotation. The 3 mailboxes vs 8 is sample data. |
| onboarding-07 Personalize | ❌ | `onboarding-personalize` | The System card's preview overflows the card's right edge. The keymap cards and density previews differ from Doop (see M.md). |
| onboarding-08 Shortcuts tour | ✅ | `onboarding-shortcuts` | Matches. |
| onboarding-09 First inbox | ❌ | `onboarding-first-inbox` | Doop dims the whole window and spotlights the route badge with an accent outline, with the card anchored under it. The app has no scrim and no spotlight; the card floats over the thread. |
| onboarding-10 Welcome · Light | ⚠️ | `onboarding-welcome` (light) | As onboarding-01, in light. |

### Inbox (10): ✅ 3 · ⚠️ 7 · ❌ 0

| Frame | Status | Scene | Notes |
|---|---|---|---|
| inbox-unified (anchor) | ⚠️ | `inbox-unified`, `inbox` | The chrome, sidebar, list, chips and status bar match. Sample state: the docked reply is resting, not open. The sample thread has no attachment and no Authentication-Results, so the route bar reads "replies as" instead of "SPF · DKIM pass". The `inbox` scene shows both. |
| inbox-01 Unified · Light | ⚠️ | `inbox-unified` (light) | As the anchor. The light palette is correct. |
| inbox-02 Compact & Needs reply | ⚠️ | `inbox-needs-reply` | Matches. The docked reply is resting (sample state). |
| inbox-03 Account filter | ⚠️ | `inbox-account-filter` | Matches. The docked reply is resting (sample state). |
| inbox-04 Bulk select | ✅ | `inbox-bulk-select` | Matches. |
| inbox-05 Snoozed & Scheduled | ✅ | `inbox-snoozed` | Matches. Minor: Doop's quick-reply hint adds "(unsnoozes thread)". |
| inbox-06 Merged conversations | ⚠️ | `inbox-merged` | Matches. The compact merged-reply card stands in for the open composer (sample state). |
| inbox-07 Sidebar tree | ⚠️ | `inbox-sidebar-tree`, `drag-folder` | Matches. "Google Workspace folder" replaces "Gmail label" (Gmail labels are for later). |
| inbox-08 Collapsed rail | ⚠️ | `inbox-collapsed-rail` | Matches. The docked reply is resting (sample state). |
| inbox-09 Morning briefing | ✅ | `inbox-morning-briefing`, `morning-briefing` (AI) | Matches. |

### Reading (9): ✅ 5 · ⚠️ 4

| Frame | Status | Scene | Notes |
|---|---|---|---|
| reading-01 Long thread | ⚠️ | `reading-01` | Matches: participants, collapsed group, quote fold, images, invite, link card. Sample: 3 accounts, IMAP route. |
| reading-02 Reply identity | ✅ | `reading-02`, `reply-from` | Matches: the anchored 8-identity menu, Received here, keys 1–8, signature chip. Provider labels: see the cross-cutting note. |
| reading-03 Reply sending | ⚠️ | `reply-sending`, `undo` | Matches: sending hairline, Queued footer, Replied tag, undo toast. The 10 s window instead of 5 s is decision 2; the sample thread differs. |
| reading-04 Forward split | ⚠️ | `forward`, `reading-04` | `forward` matches the docked forward (segmented control, chip, mismatch warning, forwarded card). `reading-04` has the monospaced log. The sample message is shorter. |
| reading-05 Reading mode | ✅ | `reading-05` | Matches. |
| reading-06 HTML email | ✅ | `reading-06` | Matches. |
| reading-07 On-device summary | ⚠️ | `reading-summary` | The summary card and quick-reply chips match. The docked composer under the chips is resting (sample state). |
| reading-08 Reply identity · Light | ✅ | `reading-02` (light) | Matches in light. |
| reading-09 Attachments & Quick Look | ✅ | `reading-09` | Matches. |

### Compose (8): ✅ 6 · ⚠️ 1 · ❌ 1

| Frame | Status | Scene | Notes |
|---|---|---|---|
| compose-01 New window | ✅ | `compose` | Matches: window chrome, chips, Cc, format bar, attachments, signature chip, split Send. |
| compose-02 Recipient autocomplete | ⚠️ | `compose-autocomplete` | Matches. The sample query and contacts differ ("j" and 3 contacts vs "mir" and 5). |
| compose-03 Markdown | ❌ | `compose-markdown` | The raw pane is plain monochrome text. Doop styles the syntax: `##` and `>` in accent, the fenced block in a bordered box, inline code tinted. The preview pane matches. |
| compose-04 Schedule send | ✅ | `compose-schedule` | Matches. The quick-option copy and the IMAP caveat line differ slightly. |
| compose-05 Templates | ✅ | `compose-templates` | Matches. |
| compose-06 Send states | ✅ | `compose-send-states` | Matches. |
| compose-07 Fullscreen · Light | ✅ | `compose-focus` (light) | Matches in light. |
| compose-08 Drafts minimized | ✅ | `compose-drafts` | Matches. |

### Command & search (8): ✅ 8

| Frame | Status | Scene | Notes |
|---|---|---|---|
| command-01 Palette | ✅ | `palette` | Matches. 54 commands vs 34 (more commands exist now). |
| command-02 Palette filtered | ✅ | `palette-filtered` | Matches, including the Snooze until submenu. |
| command-03 Search | ✅ | `search` | Matches: facets, grouped results, preview. |
| command-04 Search suggest | ✅ | `search-suggest` | Matches. |
| command-05 Shortcuts | ✅ | `shortcuts` | Matches. 40 shortcuts vs 37, adding Follow-ups and merge. |
| command-06 Go to account | ✅ | `go-to-account` | Matches. Provider labels: see the cross-cutting note. |
| command-07 Light palette | ✅ | `palette` (light) | Matches in light. |
| command-08 Triage mode | ✅ | `triage` | Matches. |

### Settings (9): ✅ 3 · ⚠️ 4 · ❌ 2

| Frame | Status | Scene | Notes |
|---|---|---|---|
| settings-01 Accounts | ⚠️ | `settings-accounts` | Matches. Google Workspace mailboxes connect over IMAP with an app password (Gmail OAuth is coming soon), so they show the Gmail logo and "IMAP / SMTP", and Add account lists "Gmail (coming soon)". |
| settings-02 Account detail | ⚠️ | `settings-account-detail` | Matches. The IMAP app password replaces OAuth (Gmail coming soon); sample aliases and sync window. |
| settings-03 Identities & routing | ⚠️ | `settings-identities` | Matches. Doop shows the inline New rule form open; the scene shows it closed (the form exists, "Add routing rule"). Sample rules. |
| settings-04 Notifications | ✅ | `settings-notifications` | Matches. |
| settings-05 Appearance | ✅ | `settings-appearance` | Matches. The scene selects System; Doop selects Dark. |
| settings-06 Signatures | ❌ | `settings-signatures` | The Markdown editor is plain text. Doop dims `**` and URLs and colours link text, as in compose-03. Otherwise it matches. |
| settings-07 Keyboard | ✅ | `settings-keyboard` | Matches: conflicts, recorder, presets. |
| settings-08 Privacy & advanced | ❌ | `settings-privacy`, `settings-privacy-ai` | Missing the **Never collected** row ("Mail, subjects, addresses, contacts, connected mailboxes, provider tokens, rules or folder names", "Never"), and "Off by default" by crash reports. The undo-send row is decision 2. |
| settings-09 Accounts · Light | ⚠️ | `settings-accounts` (light) | As settings-01, in light. |

### States (9): ✅ 2 · ⚠️ 2 · ❌ 5

| Frame | Status | Scene | Notes |
|---|---|---|---|
| states-01 Inbox zero | ⚠️ | `inbox-zero` | Matches. Sample: 3 IMAP mailboxes vs 8 providers. |
| states-02 First sync | ❌ | `onboarding-first-sync`, `first-sync`, `backfill` | Has the sync panel and queue. Missing items are listed in M.md. |
| states-03 Offline mode | ❌ | `states-03`, `outbox` | Matches except the list: rows with a queued reply lack the amber **queued** tag after the route (Mira Santos, Jordan Lee). |
| states-04 Auth expired | ⚠️ | `states-04`, `reauth-*` | Matches. The composer variant differs (sample state). |
| states-05 Errors & feedback board | ❌ | `states-05`, `bounce`, `rate-limited`, `tls-warning`, `disk-full`, `compose-failed` | The Doop board is 1100 pt tall (justified), but in the app the footer caption draws over the buttons of cards 05 and 06. The bounce sample still uses `priya.p@lakeside.example`; Doop now uses `m.santos@`. |
| states-06 Loading & skeleton board | ❌ | `states-06`, `reader-skeleton`, `check-all` | The Doop board is 1100 pt (justified), but the footer caption overlaps the Stripe row and the bottom of the button-loading card. |
| states-07 Search no results | ✅ | `search-no-results` | Matches. |
| states-08 Notifications, menu bar & Dock | ✅ | `menubar` | Matches. See the app-mark note above. |
| states-09 Context menus & drag-and-drop | ❌ | `context-menu`, `drag-folder`, `drag-copying` | The context menu and Reply as submenu match. In the drag, the card says "5 threads" and the header "moving 5 threads" for one conversation of 5 messages; Doop says "1 thread". |

### Not app screens (23): N/A

| Frames | Reason |
|---|---|
| brand-01 … brand-07 (7) | Brand spec boards: logo, icon, colour, type, components, iconography. |
| brief-00 cover (1) | The project brief. |
| marketing-01 … marketing-08 (8) | pentelic.ai website, not the app. |
| motion-01 … motion-07 (7) | Motion spec boards. `docs/MOTION.md` covers every keyframe. |

---

## History

The work-package plan and the lead questions below are from the first audit (`e427816`, PR #24). The lead's answers are in `work/parity-decisions.md`. Everything above supersedes the earlier statuses.
### Work packages

Packages are built to run in parallel. Each one owns its files, and where two packages need the same file, the plan says who adds the hook.

#### P0 · Foundations (land first, 1 agent, S–M)

- Split `ui/inbox.rs` (979 lines) into `ui/inbox/{mod,toolbar,sidebar,list,row,reader,status}.rs`.
- Split `ui/settings.rs` into `ui/settings/{mod,account,devices,plan,rules,privacy}.rs`.
- Move the key table out of `main.rs::on_key` into `keys.rs` (commands plus default bindings).
- Promote the shared parts to `ui/parts.rs`: toggle, spinner, progress, banner, menu item, tag, provider badge.
- Button gets accent, danger and loading; IconButton gets `active`.
- Add the missing tokens (text sizes, leading, scrim / shadow / on-accent) and the 13 Lucide glyphs plus the 5 swaps.
- **No behaviour change.** `scripts/shots.sh` output must be pixel-identical.
- Doesn't touch motion (motion agent) or onboarding files.
- After P0, every package below owns distinct files.

#### A · Inbox views and list features (L; can split A1 list / A2 sidebar)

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

#### B · Reading view, attachments and Quick Look (L)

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

#### C · Compose extras (L)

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

#### D · Command palette, search, go-to-account, triage (M–L)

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

#### E · Settings screens (L; can split E1 mailboxes / E2 preferences)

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

#### F · System states (M)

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

#### G · macOS integration (L)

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

#### H · Light mode and theme (M)

- **Frames:** all 10 light frames, brand-03 / -04 / -06.
- **Owns:** `theme.rs` (`Ink::light`, Newsreader font), `ui/mod.rs` palette selection, the appearance pref, the `pm-render` reader background, the headless `--appearance`, and `scripts/shots.sh` light pass.
- **Depends on:** P0. Small enough to land second, so later packages build against both palettes.

#### I · On-device AI (pending a lead decision)

- **Frames:** reading-07 (summary plus quick-reply chips), inbox-09 (AI parts only).
- **Would own:** a new `crates/pm-ai` (a provider trait; the macOS implementation over a small Swift static library for Apple's FoundationModels, called through a C ABI), `ui/inbox/reader.rs` summary card (hook agreed with B), and a setting to turn it off.
- **Size:** L.
- **Blocked on the decision below.**

#### Dependency order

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

### Decisions for the lead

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
