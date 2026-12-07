//! Gmail and Google Workspace provider through the Gmail REST API (`/gmail/v1/users/me`),
//! signed in on the device with a Desktop PKCE flow ([`oauth`]).
//!
//! No `users.watch`, no Pub/Sub, no server: Penmail polls `history.list` while open.
//! Read sync, actions/send, and Gmail filters land in packages G2, G3, and G4.

pub mod oauth;

/// Gmail REST API base URL for the authenticated user.
pub const GMAIL_API: &str = "https://gmail.googleapis.com/gmail/v1/users/me";
/// How often a Gmail account is polled via `history.list` while Penmail is open.
pub const POLL_SECS: u64 = 60;
