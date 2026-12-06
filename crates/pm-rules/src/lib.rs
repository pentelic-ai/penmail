//! Penmail rules. Empty until milestone M3.
//!
//! The plan (see `docs/ARCHITECTURE.md`):
//!
//! - **Model:** a rule is written once in Penmail and stored in the encrypted vault.
//! - **Compilers:** each rule is installed as the provider's own rule, tagged as Penmail's:
//!   Microsoft Graph `messageRules`, Sieve through ManageSieve where the host supports it, and
//!   Gmail filters once Gmail is available.
//! - **Drift repair:** any online device compares the provider's rules with the vault and puts
//!   them back when they differ.
//! - **Local runner:** rules no provider can run (cross-account moves, iCloud, retroactive runs)
//!   run on the person's devices and are labelled "Runs when Penmail is open".
//!
//! Plan limits on provider rules are enforced by the cloud (`POST /v1/limits/rules`).
