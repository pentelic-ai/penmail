<p align="center">
  <img src="assets/app-icon.png" width="128" height="128" alt="Penmail app icon">
</p>

<h1 align="center">Penmail</h1>

<p align="center"><strong>Every inbox. One window.</strong><br>
The open source macOS mail client for people with too many inboxes.</p>

<p align="center"><a href="https://pentelic.ai">pentelic.ai</a> · <a href="https://pentelic.ai/docs">Docs</a> · <a href="https://pentelic.ai/changelog">Changelog</a></p>

---

> **Status: in development.** There is no release yet. Watch this repository, or join the waitlist at [pentelic.ai](https://pentelic.ai), to hear when the first build ships.

## What it is

Penmail brings Gmail, Google Workspace, Microsoft 365, Outlook, Resend Inboxes, iCloud, Fastmail and any IMAP/SMTP account into one window, and replies from the address each message was sent to.

- **One stream for every account.** A quiet colour rule tells you where each message landed.
- **Reply as the right you.** The From address locks to the account that received the thread.
- **Keyboard first.** Every action is one key or ⌘K away.
- **Your mail stays between you and your provider.** Mail, the search index and mailbox sign-ins stay on your Mac, with credentials in the macOS Keychain. Mail never passes through Pentelic servers.
- **Instant where it's free, cheap where it isn't.** IMAP stays connected with IDLE (10 min keepalive, TCP keepalive, immediate reconnect on wake and network changes). Microsoft 365 and Outlook.com use a read-only Exchange Online IMAP IDLE doorbell to trigger immediate Graph inbox deltas when IMAP is available, and otherwise check on an activity-tiered cadence alongside Resend (10 s while key, 60 s in the background on AC, 120 s on battery, 300 s in Low Power Mode, paused while asleep), with immediate focus and wake kicks and zero UI reloads on empty deltas.

## Accounts and pricing

Penmail is free. You sign in with a free Pentelic account, which syncs your setup (identities, signatures, rules, settings) across your devices with end-to-end encryption; Pentelic holds no keys. **Penmail Plus** ($4.99/month) adds unlimited devices, mailboxes and rules, plus send later, follow-up reminders and templates. See [pricing](https://pentelic.ai/pricing) and the [privacy policy](https://pentelic.ai/privacy).

## Build and run

Penmail is a Rust workspace with a [Rune](https://github.com/anomalyco/rune) UI. You need macOS 15 or later, Xcode's command line tools and [rustup](https://rustup.rs); the pinned toolchain in `rust-toolchain.toml` installs itself on the first build.

```sh
cargo run -p penmail                      # production flavour (api.pentelic.ai, penmail://)
cargo run -p penmail --features dev       # staging flavour (api-staging.pentelic.ai, penmail-dev://)
scripts/check.sh                          # the CI gate: Rune pins, fmt, clippy -D warnings, tests
scripts/install-hooks.sh                  # run that gate before every git push
scripts/shots.sh                          # render every screen headless into docs/shots/
```

There is no hosted CI: checks, builds, signing and releases all run locally. `scripts/check.sh` writes a JSON summary to `.local-ci/`; `scripts/check.sh --release` also builds the signed app. Dependency updates are `cargo update` followed by `scripts/check.sh`. Details are in [CONTRIBUTING.md](CONTRIBUTING.md).

`CLOUD_URL` points the app at another cloud API (a local server, say). The browser sign-in only returns to the app when the app is a bundle with its URL scheme registered, so for the full sign-in round trip build one:

```sh
scripts/bundle.sh --dev                   # build/Penmail Dev.app, signed; add --notarize to notarize
scripts/bundle.sh --notarize              # build/Penmail.app with the Developer ID provisioning profile
build/Penmail.app/Contents/MacOS/penmail --keychain-selftest   # checks the iCloud Keychain item
```

Production bundles embed the Developer ID provisioning profile so the vault key can live in iCloud Keychain; the dev flavour stays on the login keychain (see [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md#signing-and-the-keychain-access-group)).

To try mail without a real account, run the local test servers (GreenMail, and Dovecot for CONDSTORE/QRESYNC) and seed them with sample mail:

```sh
scripts/test-mail-server.sh start
curl -X POST localhost:8080/api/user -H 'content-type: application/json' \
  -d '{"email":"support@fernhill.example","login":"support@fernhill.example","password":"app-password-1"}'
cargo run -p pm-sync --example seed_test_mail
cargo test -p pm-sync --test greenmail -- --ignored --test-threads 1
```

How the pieces fit is in [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md).

## Licence

[MIT](LICENSE). The source code is public so anyone can read and audit it; Penmail runs with a free Pentelic account. Penmail is made by [Pentelic](https://pentelic.ai), and Penmail Plus subscriptions fund its development.
