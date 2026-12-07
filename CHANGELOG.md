# Changelog

Penmail's releases, newest first. `scripts/release.sh <version>` takes the release notes from the
section headed with that version (`## 0.1.0-beta.1`), so rename "Unreleased" to the version in a
PR before releasing. The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/).

## Unreleased

The first public beta: a keyboard-first Mac mail client for people with too many inboxes.

### Added

- **Accounts and sign-in** (#2): sign in with a Pentelic account in the browser (PKCE, back to
  Penmail via `penmail://`). Add an IMAP/SMTP mailbox (iCloud, Fastmail and any server). Passwords
  stay in the Keychain, and mail goes straight from this Mac to your provider.
- **Unified inbox and reader** (#2): every mailbox in one list. HTML mail is shown in a sandboxed
  reader with JavaScript off and every remote load blocked.
- **Encrypted local store** (#2): messages, search index and bodies are encrypted at rest with a
  key kept in this Mac's Keychain.
- **Developer ID signing with iCloud Keychain** (#4): the app ships with its provisioning profile,
  so the encrypted vault key can follow you between your Macs.
- **Compose and send** (#5): replies go out from the address the mail was sent to, with a From
  picker. Drafts save themselves, you get 10 seconds to undo a send, and a copy is filed in Sent.
- **Mail actions** (#6): archive, delete, star, read/unread and move. They happen at once and
  sync to the server in the background. Undo with `z`, and pending changes survive a restart.
- **Fast incremental sync** (#7): QRESYNC, CONDSTORE or plain UID sync, whichever your server
  offers. Older mail backfills in the background, with a coverage bar.
- **Search and the command palette** (#8): full-text search over subject, people and body. It
  takes operators: `from:`, `to:`, `subject:`, `has:attachment`, `is:unread`, `in:`. Press `/` to
  search, and ⌘K for every command, folder and account.
- **Microsoft 365 and Outlook.com** (#9): sign in with Microsoft. Mail syncs with delta queries,
  and you can send and use every action. No client secret is involved.
- **Resend Inboxes** (#10): read and send with your own Resend API key.
- **Snooze and the keyboard** (#11):
  - Snooze with `h` to later today, this evening, tomorrow, the weekend or next week; snoozed mail
    lives in a Snoozed folder until it wakes.
  - `?` shows every shortcut, and `g` chords jump between folders.

- **Plan limits and devices** (#13, #16): when the plan's device or mailbox limit is reached, a
  clear sheet shows what Plus adds and how to free a slot. Adds sign out, and a grace period for
  plan checks while offline.
- **Instant delivery for Microsoft 365 and Outlook.com**: optional read-only Exchange Online IMAP IDLE doorbell (`EXAMINE INBOX` + `IDLE`, requested incrementally) triggers an immediate Microsoft Graph inbox delta while keeping all mail strictly between your Mac and Microsoft, with Delivery status, admin-consent link support, and Privacy diagnostics in Settings -> Account detail.
- **Encrypted synced setup, groundwork** (#13, #14): pairing crypto for approving a new Mac from
  another device, and the end-to-end encrypted vault engine. Screens come later.

### Changed

- Microsoft 365 and Resend mailboxes now post new-mail notifications and run on-device rules.
- Sync cadence respects window focus, battery, Low Power Mode, and sleep (10 s while key, 60 s background AC, 120 s battery/locked, 300 s Low Power Mode, paused while asleep), folds Microsoft Graph non-inbox deltas into JSON `$batch` requests, reuses long-lived HTTP/2 providers and tokens, skips UI reloads on empty deltas, hardens IMAP IDLE (10 min keepalive, TCP keepalive, `UIDNEXT` race check, immediate wake/network-change reconnect), and limits fast pairing polling to when Settings -> Devices is open.
- Sample data uses neutral, made-up names and addresses (#3, #12).
- The welcome screen no longer mentions passkeys (#15).
