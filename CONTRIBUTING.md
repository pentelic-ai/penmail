# Contributing to Penmail

Penmail is early. The most useful thing right now is an issue describing the mail setup you'd want Penmail to handle: providers, shared mailboxes, aliases and the workflows you use today.

To build and run it, see "Build and run" in the [README](README.md). [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) explains the crates.

## Checks run locally

Penmail uses no hosted CI and no GitHub Actions. Every check, build and release runs on a Mac.

- **The gate:** `scripts/check.sh` checks the Rune pins, then runs `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings` and `cargo test --workspace`.
  - It writes `.local-ci/<timestamp>-<sha>/summary.json` with the commit, each command, pass/fail and timings.
  - Paste that summary into your pull request as evidence.
- **Releases:** `scripts/check.sh --release [--dev] [--notarize]` also builds the signed `.app` with `scripts/bundle.sh`. Releases are uploaded with `gh release create`.
- **Pre-push hook:** `scripts/install-hooks.sh` installs a hook that runs `scripts/check.sh` before every push.
- **Dependency updates:** run `cargo update` (or `cargo update -p <crate>`), then `scripts/check.sh`, and commit `Cargo.lock` with the summary in the PR. There is no Dependabot.
- **Bumping Rune:** Rune is pinned to one `dev` revision. Update every Rune line and the `[patch.crates-io]` block together; `scripts/check.sh` verifies them with `scripts/check_rune_pins.py`.
- **Network tests:** tests that need the network or the real Keychain are `#[ignore]`d. Run the IMAP ones against a local GreenMail (see the README).

Security reports go to security@pentelic.ai, not to public issues.
