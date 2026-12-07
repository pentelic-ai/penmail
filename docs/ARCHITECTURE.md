# Penmail architecture

Penmail is a Rust workspace: a Rune UI binary on top of small crates that know nothing about the UI. Mail goes straight from this Mac to each provider. The Pentelic cloud only sees the account, its devices and an encrypted vault blob.

```
app/penmail     Rune UI shell: screens, sheets, the background worker
  │
  ├── pm-cloud    Pentelic cloud API: PKCE sign-in, token refresh, /me, vault, limits
  ├── pm-sync     providers behind one trait: IMAP/SMTP now; Microsoft Graph, Resend next
  ├── pm-store    SQLite (SQLCipher) + FTS5, encrypted body cache on disk
  ├── pm-render   HTML sanitizer + the sandboxed WKWebView reader
  ├── pm-vault    the synced setup: document, hybrid logical clocks, merge, sync loop
  ├── pm-crypto   vault encryption, recovery keys, pairing, Keychain
  ├── pm-rules    rules: model, Graph + Sieve compilers, ManageSieve, drift, local runner
  └── pm-core     domain types shared by all of the above
```

## The crates

- **pm-core:** `Account`, `Mailbox`, `MessageMeta`, `Identity`, flags, ids and the shared error type. No I/O.
- **pm-store:** one SQLite database per install, encrypted at rest with SQLCipher (CommonCrypto on macOS) under a 256-bit key kept in the Keychain on this device only.
  - Tables: `accounts` (server settings, never credentials), `mailboxes` (with UIDVALIDITY/UIDNEXT), `messages` (headers, flags, thread id, snippet) and `identities`.
  - FTS5 indexes subject, sender, To/Cc and snippet (`messages_fts`, contentless, migration 5) and body text (`bodies_fts`, contentless). Neither keeps a plaintext copy outside the encrypted database.
  - **Search** (`query::parse` + `Store::search_query`): free words match subject, people, snippet or body as prefixes. Operators: `from:` `to:` (also Cc) `subject:` `has:attachment` `is:unread` / `is:read` / `is:starred` `in:<role or folder>`. Values can be quoted, and a leading `-` negates. Input is always turned into quoted FTS5 phrases, so FTS syntax typed by the person is plain text.
  - Raw messages are files under `bodies/`, each sealed with XChaCha20-Poly1305.
  - Migrations are append-only, tracked by `PRAGMA user_version`.
  - Threads join by `References`/`In-Reply-To`, in either arrival order.
- **pm-sync:** the `Provider` trait (`verify`, `list_mailboxes`, `fetch_recent`, `sync_deltas`, `backfill`, `fetch_raw`, `send`, `apply`).
  - `ImapProvider` uses `async-imap` over tokio with the system TLS stack, and `lettre` for SMTP. It maps SPECIAL-USE folders to roles and IDLEs on INBOX.
  - **Incremental sync** (`sync_deltas`, one connection for every synced folder: Inbox, Sent, Drafts, Archive, Trash):
    - First sync, or a new UIDVALIDITY: the newest 200 headers (plus bodies up to 64 KB).
    - New mail: always the UIDs at or above the stored UIDNEXT.
    - **QRESYNC:** `ENABLE QRESYNC`, then `UID FETCH … (CHANGEDSINCE m VANISHED)` gives changed flags and expunged UIDs. Nothing is fetched when HIGHESTMODSEQ hasn't moved.
    - **CONDSTORE:** `CHANGEDSINCE` for flags, plus a UID SEARCH of the stored range for expunges.
    - **Neither:** a `UID FETCH (FLAGS)` and the UID list of the stored range.
    - `Delta` is written by `store_delta`. Server flags never overwrite a flag with a pending op.
  - **Backfill:** after the first pass, older mail is fetched 100 at a time below the lowest stored UID, until the oldest is reached (`backfill_done`). Coverage (`stored` of the server's EXISTS) shows as a 2 pt bar under the list header and in the status bar.
  - Passwords are read from the Keychain by `Account::credential_service`.
  - **`GraphProvider`** (Microsoft 365 and Outlook.com):
    - **Sign-in** (`graph::oauth`): a public client with PKCE on the "Pentelic" app registration (`9e2676ab-23b1-4a89-a324-cacd2295ec93`, `/common`).
      - The browser opens the authorize URL, and a one-shot loopback listener on `http://localhost:<port>` takes the redirect (RFC 8252). `msauth.ai.pentelic.penmail://auth` is also registered.
      - Scopes: `offline_access User.Read Mail.ReadWrite Mail.Send MailboxSettings.ReadWrite`.
      - No client secret is involved. The refresh token lives in the Keychain (device scope) and is rotated on every refresh; access tokens stay in memory.
    - **Folders:** `/me/mailFolders` plus one level of children. Roles come from the well-known names.
    - **Sync:** `messages/delta` per folder. The first pass covers the last 30 days; the `deltaLink` is kept in `mailboxes.sync_token`, `@removed` entries delete, and a `410` starts over. Backfill pages by `receivedDateTime lt <oldest>`. Threads use Graph's `conversationId`.
    - **Send:** `POST /me/sendMail` (Graph files the Sent Items copy itself).
    - **Actions:** `PATCH isRead`/`flag`, `POST /move`, `DELETE`. A 404 means `Gone`.
    - **Requests:** a 401 refreshes once; 429 and 503 honour `Retry-After`.
    - **Instant delivery (doorbell):** `graph::doorbell::Doorbell` opens one read-only TLS connection per parent Microsoft mailbox to `outlook.office365.com:993` (`AUTHENTICATE XOAUTH2` using `https://outlook.office.com/IMAP.AccessAsUser.All` via the parent's shared single-flight `TokenSource`, `EXAMINE INBOX`, `IDLE` with 10 min re-IDLE and 5 min pre-expiry reconnect; shared mailbox children never open a doorbell and keep the activity-tiered cadence). Untagged `EXISTS`, `EXPUNGE`, or `FETCH` rings the account loop to run an immediate Graph inbox delta (retrying once after 2 s if empty); Graph stays the only sync, send, and action API. While healthy, Graph uses the safety-delta tier (120 s key, 15 min background, 30 min Low Power Mode). If IMAP is disabled or not yet consented, Penmail records the device-local `accounts.push_state` and falls back to the activity-tiered cadence below (with incremental consent and copyable admin-consent URL in Settings -> Account detail).
    - **Cadence and batching:** Graph change notifications need a public HTTPS webhook (a server relay), so without the doorbell Penmail syncs directly from the Mac on the shared activity-tiered cadence (10 s while key, 60 s background on AC, 120 s on battery/locked, 300 s in Low Power Mode, paused while asleep). Inbox deltas run on the fast tier, non-inbox folders fold into one `POST /$batch` on the slow tier (5 / 15 / 30 / 60 min), folder discovery runs hourly or on unknown folders, and empty deltas skip UI reloads with lazy deltaLink persistence.
  - **`ResendProvider`** (Resend Inboxes, with the person's own API key in the Keychain):
    - **Mailboxes:** Inbox (`GET /emails/receiving?to=<the account's addresses>`) and Sent (`GET /emails`, filtered to the account's addresses).
    - **Sync:** lists are newest first with `after` cursors. The first pass takes the newest 200; later Inbox passes peek with `limit=1` and short-circuit when the newest id matches the token, only paging when new mail arrives. Sent syncs on the slow tier and 3 s after sending. Rate-limit headers double the interval (up to 5 min) if remaining drops below 20 %. Backfill continues `after` the oldest stored id.
    - **Bodies:** fetched on open from the signed `raw.download_url` (the original source), else rebuilt from text/HTML.
    - **Send:** `POST /emails` with an `Idempotency-Key` and In-Reply-To/References headers.
    - **No server-side state:** Resend keeps no read, star or folder state, so those actions stay local. Polled on the shared activity-tiered cadence.
  - Gmail is "coming soon".
- **pm-cloud:** the client for `api.pentelic.ai/v1`.
  - `SignIn` makes the PKCE verifier/challenge and `state`, builds the `pentelic.ai/sign-in` URL and checks the `penmail://auth/callback` URL.
  - `Client` exchanges the code, keeps the rotating refresh token in the Keychain, refreshes before expiry and once on a 401, and signs out when a refresh is refused.
  - Also covers `/me`, devices, vault (with `If-Match`), limits, ping and logout.
  - The flavour fixes the API, the URL scheme and the client id; `CLOUD_URL` overrides the API origin.
- **pm-vault:** the synced setup (identities, signatures, rules, snoozes, settings and the mailbox list; never credentials).
  - **Document:** collections → records → fields; every field carries the hybrid logical clock (`Hlc`: wall ms, counter, device) of its last write. A delete is a `_deleted` field, so it merges like a write.
  - **Merge:** field-level last-writer-wins. Equal timestamps compare the values, so the result is the same whichever device merges and in whatever order (tested: commutative, associative, idempotent over random three-device histories).
  - **Local changes:** `apply_snapshot` compares what the store holds now with the document and ticks only changed fields; missing records get a tombstone. `compact` drops tombstones older than a cut-off.
  - **Encryption:** the JSON is sealed with the vault key, with `penmail vault v1 <user id>` as associated data.
  - **Sync:** `PUT /v1/vault` with `If-Match`; on 409 it GETs, merges, and tries again (up to 6 rounds). The recovery key wrap goes up with the first write and is kept by the server otherwise.
- **pm-rules:** rules written once and installed as each provider's own.
  - **Model:** conditions from / to / subject / has attachment / list-id (AND); actions move, label, archive, mark read, star, forward, delete, and a cross-account move.
  - **Placement:** Graph mailboxes → a Graph inbox rule ("Runs 24/7 at Outlook"); IMAP hosts with ManageSieve → Sieve ("Runs 24/7 on Fastmail (Sieve)"); iCloud, Resend, IMAP without Sieve, and cross-account rules → the local runner ("Runs when Penmail is open").
  - **Sieve:** one script, `penmail`, with each rule a block between `# penmail:rule <id> <fingerprint>` / `# penmail:end <id>`. `fileinto :create`, `addflag` for labels and flags, `redirect :copy` to forward, `discard` to delete. A script the person already had is `include`d. The ManageSieve client (RFC 5804) does STARTTLS (or implicit TLS), `AUTHENTICATE PLAIN` with the app password, LIST/GET/PUT/SETACTIVE, and passes the server's compile errors through.
  - **Graph:** one `messageRule` per rule, tagged in its display name (`<name> · penmail:<id>:<fingerprint>`). The fingerprint covers conditions, actions and enabled state, normalised for Graph's extra nulls.
  - **Drift:** `reconcile` compares the vault's rules with the tagged rules found at the provider: missing, edited at the provider, still on although disabled in Penmail, or orphans (deleted on another Mac).
  - **Limit:** enabled provider-run rules count against the plan (`/v1/limits/rules`); device-run rules don't.
- **pm-crypto:**
  - `VaultKey` (random 256-bit), `seal`/`open` (XChaCha20-Poly1305 with a versioned header and AAD).
  - `RecoveryKey`: 30 Crockford base32 characters in six groups. An argon2id key-wrapping key wraps the vault key (`KeyWrap`, uploaded as `key_wrap_b64`).
  - `keychain`: device-scope items for passwords and tokens, and a synchronizable (iCloud Keychain) item in `P3299KUW6U.ai.pentelic.penmail` for the vault key.
- **pm-render:**
  - `sanitize` (ammonia, an inline-style allowlist, `<style>` scrubbing, remote images blocked and counted) and `document` (adds a CSP that allows nothing remote).
  - `reader`: the spike's WKWebView. JavaScript is off, a non-persistent store is used, a compiled content rule list blocks every URL, and a navigation delegate sends links to the browser. The webview follows a Rune slot's drawn rect every frame.

## The app

- **Threads:** the UI runs on the main thread. A `worker` owns a tokio runtime for the network, the Keychain and store writes, and posts results back with `AppHandle::update`. Each thread opens its own store connection.
- **Sign-in:**
  1. "Continue with Pentelic account" makes a `SignIn` and opens the URL.
  2. Rune's `App::on_open_url` (its `kAEGetURL` Apple Event handler) delivers `penmail://auth/callback?code&state`.
  3. The worker exchanges the code, stores the refresh token and loads `/me`.
- **Account state:** `/me` is cached in the store with its time (`account.me`), so plan limits keep working offline for up to 30 days. Offline, an "Can't reach Pentelic, working offline" banner shows under the toolbar with the days left (canvas "Account · 10"), and the status bar says setup sync is paused.
  - **Limits:** the server decides (`/v1/limits/*`). Over a limit the plan-limit sheet opens (canvas "Account · 07"): what the limit is, a meter, what Plus adds, and "Upgrade in browser" (`/v1/billing/checkout`). Offline, the cached limit decides.
  - **Device limit:** a `403 device_limit` at sign-in returns to the welcome screen with the devices version of that sheet ("Sign out a device" opens pentelic.ai/account).
  - **Sign out** asks first, then revokes this device (`/v1/auth/logout`), forgets the refresh token and the cached plan. A refresh the cloud refuses (signed out elsewhere) returns to the welcome screen with a note.
  - **Activity ping:** once per UTC day while open (`POST /v1/activity/ping`, `app_version` only); `/me` refreshes hourly.
- **Encrypted setup sync** (`sync.rs`, `vault.rs`, `encryption.rs`, `ui/encryption.rs`):
  - After sign-in or at launch: no vault on the server → **first device**. A new vault key and recovery key are made; the recovery key wraps the vault key (argon2id `KeyWrap`, sent as `key_wrap_b64` with the first write). "Account · 03" shows the 6 groups with Copy (⌘C), Save as file (⌘S) and the confirm checkbox; the recovery key leaves memory on Continue.
  - A vault exists and this Mac has the key (iCloud Keychain on production builds, synchronizable item in the team group; the login keychain on the dev build) → unlocked silently. No key → **"Account · 04 New device"**: approve from another Mac, or type the recovery key (any case, dashes or spaces, O/I/L read as digits).
  - **Approve from another device:** the new Mac opens a cloud pairing slot with a commitment to an ephemeral X25519 key. Any unlocked Mac of the account (toggle `pref.approve_devices`; fast 10 s polling only while Settings -> Devices is open or an approval is active, otherwise piggybacking on the 120 s vault loop) answers with its own key, the new Mac reveals, and both show the same 6-digit code. Approve seals the vault key to the new Mac. The server relays only public keys and ciphertext, and the commit/reveal order stops it steering the code.
  - **Start fresh** (after a confirm): a new key and recovery key replace the vault; other Macs see their key no longer opens it and return to the unlock screen ("reset on another Mac").
  - **What syncs:** the mailbox list (provider, address, name, colour, server settings; record id `provider:address`, so the same mailbox added on two Macs is one record), identities and signatures, snoozes (by Message-ID), rules and `setting.*` values. Never credentials, device preferences (`pref.*`), mail or the local store key. A mailbox that arrives from another Mac asks for its password once.
  - **When:** on launch, 2 s after the last change (account added, snooze set or woken, rules), and every 2 minutes. Each round records local changes into the document, runs `pm_vault::sync` (If-Match, merge on 409), then applies only what other Macs changed (`Doc::diff`), so local edits in flight are never overwritten.
- **First-run onboarding** (`onboarding.rs`, `ui/onboarding/*`; canvas "Onboarding · 01–10", "States · 01/02"):
  - **When:** after sign-in and the recovery key (or the new-device unlock), on a Mac with no mailboxes. The step is saved as the device pref `pref.onboarding` on every move, so a quit resumes there (back at the providers step if the mailboxes went away). "Skip for now" and finishing write `done`; it never shows again on that Mac.
  - **Steps:** welcome (the provider → unified inbox hero) → providers (the add-mailbox tiles and forms from `ui/add_account.rs`, with "Mailbox 1 of 3 on Free"; Gmail is coming soon) → accounts added (each mailbox's first sync, "Add another" with the plan count, the plan sheet when full) → personalize → shortcuts primer (six keys with live demos, following the chosen preset) → the first inbox.
  - **New Mac with a synced setup:** mailboxes that arrived through the vault have no password or token here (`worker::has_credentials`), so the providers step is "Reconnect your mailboxes": one row each, opening that provider's form prefilled from the synced server settings (Microsoft goes straight to the browser). Saving reuses the synced account (same local id, colour and vault record) and skips the plan check, since it already counts.
  - **Personalize** saves `setting.appearance` (dark / light / system) and `setting.density` (comfortable / compact), which sync, and the keymap preset `pref.keymap` (`keys.rs` `Preset`), which stays on the Mac and drives `keys::handle`.
  - **First inbox:** while mail is still arriving, the reader's place is the account sync queue (states-02: overall progress, per-mailbox bars, "Go to inbox"); then a three-card tour anchored to the route bar, the list and the search field. All Inboxes with nothing in it is inbox zero (states-01: illustration, counts, the next snoozed threads, key hints), or "No mailboxes yet" with Add a mailbox.
  - Headless scenes: `onboarding-welcome`, `-providers`, `-reconnect`, `-microsoft`, `-imap`, `-resend`, `-accounts`, `-personalize`, `-shortcuts`, `-first-sync`, `-first-inbox`, `inbox-zero`, `empty`.
- **Settings** (⌘, or the gear by the account; canvas "Account · 05/06/08/09"): Account (profile, sign-in methods at pentelic.ai, recovery key, sync state, plan meters, Upgrade / Manage subscription through `/v1/billing/checkout` and `/portal`, sign out), Devices (the list from `/v1/devices`, "This Mac", sign another device out with a confirm, the approve-new-devices toggle), Plan (the Free / Plus comparison, the founder offer), Rules and Privacy.
- **Rules in the app** (`rules.rs`): rules live in the store's `rules` table and the vault. Each IMAP account is probed once for ManageSieve on port 4190 (STARTTLS) and remembered. Opening Settings → Rules reads the providers and shows each rule's badge and drift. Adding, enabling or disabling a rule asks the cloud first when the provider-rule count would grow (`/v1/limits/rules`; the limit sheet over the limit), then saves, syncs the vault and installs (Sieve script, Graph inbox rules). "Repair" reinstalls Penmail's version.
  - **Local runner:** new inbox mail (never the first sync) goes through device-run rules after each sync pass, as ordinary mail actions in the op log (mark read, star, archive, delete, move to a folder of the same mailbox).
- **Send later** (Plus; the clock beside Send): the snooze presets as send times. Free accounts get the plan sheet's calm "Send later is part of Plus" instead.
  - The draft is stored `scheduled` with its time (`Store::schedule_draft`); cancelling takes it back like undo send.
  - **Microsoft 365 / Outlook.com:** after a 10 s undo window it goes to Graph with `PidTagDeferredSendTime` (`SystemTime 0x3FEF`), and Exchange holds it in the Outbox and sends it on time, Mac on or off.
  - **Resend:** the same hand-off with `scheduled_at`.
  - **IMAP/SMTP** can't hold mail for later, so Penmail's outbox sends it when the time comes. Penmail must be running then, and it catches up on the next launch. The picker says so.
- **Crash reports** (`crash.rs`, Settings → Privacy, off by default): a panic hook writes the stack (home folder shortened to `~`, anything with an `@` removed), app version, macOS version and model to `crash-report.json`. The next launch sends it to `POST /v1/crash` only if opted in, and deletes it either way.
- **Live sign-in test:** `scripts/live-sign-in.py "<sign-in URL>" [--password]` plays the website's server half of the hand-off against staging WorkOS and api-staging (email code read from the Resend receiving API, or the test password), then opens `penmail-dev://auth/callback`. The app does its half for real.
- **Accounts:** the add-mailbox sheet verifies the server and password first, asks the cloud whether the plan allows another mailbox, then saves the account and its password (to the Keychain) and starts a sync loop: sync, IDLE, sync on change.
- **Compose:** `compose.rs` holds the window's state; `ui/compose.rs` draws it over the inbox (canvas `compose-01`).
  - `C` / ⌘N new message, `r` reply, `a` reply all, `f` forward. The From picker defaults to the identity the thread was received on (`Store::reply_identity`) and marks it "Received here"; 1–9 switch while it's open.
  - The body is a Rune TextArea with `return_inserts_newline(true)`: Return breaks lines, ⌘Return sends. [docs/compose-body.md](compose-body.md) has the NSTextView follow-up.
  - Drafts autosave to the store every 2 s and on close (`drafts` table, migration 2). They never leave the Mac until sent.
  - **Undo send:** sending queues the draft with `send_at = now + 10 s`. The worker's outbox claims due drafts atomically (`Store::claim_due`), so `z`/⌘Z either takes the draft back (`unqueue_draft`) and reopens it, or finds it already on its way.
  - IMAP sends over SMTP, then APPENDs a `\Seen` copy to the Sent folder (creating `Sent` if the server has none). A failed send becomes a failed draft with the reason; a send cut short by quitting is never retried by itself.
- **Mail actions:** `e` archive, `#` delete, `s` star, `u` read/unread and `v` move, with buttons in the reader toolbar.
  - **Optimistic:** `Store::apply_action` changes the row at once (moves and deletes hide it via `hidden_by`) and appends to the durable op log (`ops`, migration 3). An unsent flag change of the same kind is coalesced.
  - **Replay:** the worker's op runner claims due ops and hands them to `Provider::apply` per account. IMAP uses one session: `UID STORE ±FLAGS`; `UID MOVE`, or `UID COPY` + `\Deleted` + `UID EXPUNGE` without MOVE. Without UIDPLUS a plain EXPUNGE only runs when no other message is marked `\Deleted`. A missing Archive or Trash is created.
  - **Conflicts:** the server wins.
    - A message that is no longer where the op expected it (found by UID, then by Message-ID) reports `Gone`, and the next sync shows where it went.
    - A refusal fails the op and rolls back its local effect.
    - Network trouble retries with backoff (5 s doubling to 5 min, 8 attempts).
    - While an op is pending, sync doesn't overwrite that flag; after it lands, the server's flags rule again.
  - **Undo (`z`, ⌘Z):** an op not yet sent is cancelled and rolled back. A flag change already sent gets its inverse. A move already sent gets a `Restore`, which finds the message by Message-ID in the folder it landed in and moves it back.
  - Ops left running at a crash are requeued (every op is safe to repeat). Finished ops are pruned after 7 days.
- **Search and the palette:** `/` or ⌘F focuses the toolbar search, which searches live as you type; Escape returns to where you were. Results replace the list, with the operators as chips (canvas `command-03`). ⌘K opens the command palette (canvas `command-01`): every action, folder and account by fuzzy name, plus "Search mail for …".
- **Snooze (`h`):** presets in local time (later today, this evening, tomorrow morning, this weekend, next week), keys 1–5.
  - Stored locally in `snoozes` (migration 6), keyed by RFC 5322 Message-ID so the encrypted vault can carry them between Macs in M3 (`Store::snoozes`).
  - Snoozed mail leaves the inbox and unread counts and is listed under Snoozed (`g s`).
  - The worker's snooze clock wakes due ones, including any that came due while Penmail was closed, back into the inbox as unread. `z` undoes.
- **Keyboard:** `j/k` move, `e` archive, `#` delete, `s` star, `u` read/unread, `h` snooze, `v` move, `z` undo, `r`/`a`/`f`/`c` compose, `/` search, ⌘K palette, `g` + `i/s/t/d/a` to jump, `?` for the shortcuts sheet (canvas `command-05`). Single keys work when no text field has focus.
- **Reader:** HTML mail renders in the native WKWebView laid over the `reader-slot` element. Plain-text mail is drawn by Rune, so it shows up in headless snapshots too. Nothing Rune draws can sit over the webview, so it is hidden while a sheet is open.
- **Headless:** `penmail --scene <name> --snap out.png` renders a screen with sample data. Headless runs never start the worker, so they don't touch the network or the Keychain. `scripts/shots.sh` renders every scene into `docs/shots/`.

## Checks and releases

No hosted CI. `scripts/check.sh` is the gate on this Mac (Rune pins, fmt, clippy `-D warnings`, tests), with a JSON summary in `.local-ci/`; `scripts/install-hooks.sh` runs it before every push. `scripts/check.sh --release` adds `scripts/bundle.sh`: universal build, Developer ID signature, hardened runtime, notarization and stapling.

`scripts/release.sh <version> [--channel beta|stable]` ships a release from this Mac: the gate, a notarized app and DMG, an EdDSA-signed Sparkle appcast for the site repo, and the GitHub release. [RELEASING.md](RELEASING.md) has the procedure, the keys and rollback.

**Updates:** Sparkle 2 (`app/penmail/src/updater.rs`). `scripts/bundle.sh` embeds the official framework (pinned by `scripts/fetch-sparkle.sh`) and `build.rs` links it only then, so `cargo run` has no updater. "Check for Updates…" sits in the app menu; checks run daily against `pentelic.ai/penmail/appcast.xml`.

### Signing and the Keychain access group

The vault key is a synchronizable (iCloud Keychain) item in the access group `P3299KUW6U.ai.pentelic.penmail`. macOS only honours `keychain-access-groups` when a matching provisioning profile is embedded.

- **Production** (`ai.pentelic.penmail`): `scripts/bundle.sh` embeds the "Penmail Developer ID" profile (`~/.config/pentelic/keys/Penmail_Developer_ID.provisionprofile`, expires 2044; override with `PROVISIONING_PROFILE`) as `Contents/embedded.provisionprofile` and signs with `keychain-access-groups = [P3299KUW6U.ai.pentelic.penmail]`. The script refuses a missing, expired or mismatched profile.
- **Dev** (`ai.pentelic.penmail.dev`): the profile doesn't cover this app id, so the dev bundle is signed without the access group. It keeps device secrets in the login keychain and can't use the synced vault key. Registering `ai.pentelic.penmail.dev` with its own Developer ID profile would lift that; until then, test vault-key sync with a production bundle.
- `penmail --keychain-selftest` writes, reads back and deletes one synced and one device item, and exits non-zero on failure. On a notarized production bundle both pass; an unsigned `cargo run` build reports that the synced item needs a signed build.

## Flavours

| | Production | Dev (staging) |
|---|---|---|
| Build | `cargo build -p penmail` | `cargo build -p penmail --features dev` |
| Bundle id | `ai.pentelic.penmail` | `ai.pentelic.penmail.dev` |
| URL scheme | `penmail://` | `penmail-dev://` |
| Cloud | `https://api.pentelic.ai` | `https://api-staging.pentelic.ai` |
| Sign-in `client` | `penmail` | `penmail-dev` |

## What's next

- **M2 follow-ups:** the NSTextView compose body (docs/compose-body.md), live Graph and Resend round trips once test accounts exist, Graph `createReply` for server-side threading.
- **M3:** vault sync and recovery-key flow, devices, plan-limit UI, rules.
- **M4:** the public beta (the release pipeline is in place: docs/RELEASING.md).
