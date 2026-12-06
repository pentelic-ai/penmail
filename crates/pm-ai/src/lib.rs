//! Strictly on-device AI for Penmail, powered by Apple's FoundationModels framework.
//!
//! Design rules (ACCOUNTS.md section 5 and Lead Decision 1):
//! - Strictly on-device: zero networking dependencies, zero outbound calls, never trains on mail.
//! - Apple FoundationModels only: runs on macOS 26+ Apple silicon with Apple Intelligence enabled.
//! - Everywhere else the feature is hidden (no nag, no error).

mod apple;
pub mod mock;
pub mod prompt;

#[cfg(test)]
mod tests;

use std::fmt::Debug;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use thiserror::Error;

pub use apple::AppleProvider;
pub use mock::MockProvider;

/// Whether on-device Apple FoundationModels is ready on this Mac.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Availability {
    /// macOS 26+ on Apple silicon with Apple Intelligence enabled and model assets ready.
    Available,
    /// Platform, OS version, architecture, or hardware cannot run FoundationModels.
    #[default]
    UnsupportedDevice,
    /// Hardware and OS are eligible, but Apple Intelligence is turned off.
    AppleIntelligenceDisabled,
    /// Model assets are not downloaded or ready yet.
    ModelNotReady,
    /// Binary was built without the FoundationModels SDK or status could not be determined.
    Unavailable,
}

impl Availability {
    /// True only when on-device inference can run right now without nagging the user.
    pub const fn is_available(self) -> bool {
        matches!(self, Self::Available)
    }
}

/// One message in an email thread passed to the on-device summarizer.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThreadMessage {
    pub from: String,
    pub to: Vec<String>,
    pub date: String,
    pub body: String,
}

/// Input to thread summarization and quick-reply generation.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThreadInput {
    pub subject: String,
    pub messages: Vec<ThreadMessage>,
    /// The user's own address that received the thread, so quick replies match voice/context.
    pub recipient_address: Option<String>,
}

/// Structured on-device summary of an email thread plus 3 quick-reply suggestions.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThreadSummary {
    /// Up to 3 concise, factual bullets.
    pub bullets: Vec<String>,
    /// Up to 3 short, natural quick-reply options.
    pub quick_replies: Vec<String>,
}

/// One thread entry passed to the on-device morning briefing generator.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BriefingThread {
    pub id: String,
    pub account_label: String,
    pub account_email: String,
    pub from: String,
    pub subject: String,
    pub snippet: String,
    pub unread: bool,
    pub needs_reply: bool,
    pub is_alert: bool,
}

/// Input to the morning briefing AI paragraph generator.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BriefingInput {
    pub user_name: Option<String>,
    pub date_label: String,
    pub threads: Vec<BriefingThread>,
}

/// On-device one-paragraph morning briefing summarizing today's important threads.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BriefingSummary {
    pub summary: String,
}

/// Errors returned by an [`AiProvider`].
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum Error {
    #[error("on-device AI is not available ({0:?})")]
    Unavailable(Availability),
    #[error("on-device generation failed: {0}")]
    Generation(String),
    #[error("on-device model returned unusable output: {0}")]
    InvalidOutput(String),
    #[error("on-device generation timed out")]
    Timeout,
}

/// Result alias for `pm-ai`.
pub type Result<T> = std::result::Result<T, Error>;

/// On-device AI provider abstraction.
///
/// Production code uses [`AppleProvider`] (Apple FoundationModels over a local Swift static lib);
/// unit tests and headless scenes use [`MockProvider`].
pub trait AiProvider: Send + Sync + Debug {
    /// Runtime availability check for this provider.
    fn availability(&self) -> Availability;

    /// Summarizes a thread into concise bullets and up to 3 quick-reply suggestions.
    fn summarize_thread(&self, input: &ThreadInput) -> Result<ThreadSummary>;

    /// Produces a single-paragraph morning briefing of today's important threads.
    fn morning_briefing(&self, input: &BriefingInput) -> Result<BriefingSummary>;
}

/// Checks live on-device FoundationModels availability on this machine.
pub fn availability() -> Availability {
    AppleProvider::new().availability()
}

/// Returns the default on-device AI provider (Apple FoundationModels on macOS 26+ Apple silicon).
pub fn default_provider() -> Arc<dyn AiProvider> {
    Arc::new(AppleProvider::new())
}
