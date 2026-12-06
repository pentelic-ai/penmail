# Contributing to Penmail

Penmail is early. The most useful thing right now is an issue describing the mail setup you'd want Penmail to handle: providers, shared mailboxes, aliases and the workflows you use today.

To build and run it, see "Build and run" in the [README](README.md). [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) explains the crates.

Before you open a pull request:

```sh
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

CI runs the same three on macOS. Rune is pinned to one `dev` revision. To bump it, update every Rune line and the `[patch.crates-io]` block together, then run `scripts/check_rune_pins.py`.

Security reports go to security@pentelic.ai, not to public issues.
