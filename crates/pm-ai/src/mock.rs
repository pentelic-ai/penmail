//! Deterministic mock AI provider for unit tests and headless verification.

use std::sync::Mutex;

use crate::prompt::{normalize_briefing_summary, normalize_thread_summary};
use crate::{AiProvider, Availability, BriefingInput, BriefingSummary, Error, Result, ThreadInput, ThreadSummary};

/// In-memory mock implementation of [`AiProvider`] that records every call.
#[derive(Debug)]
pub struct MockProvider {
    availability: Availability,
    thread_response: Mutex<Result<ThreadSummary>>,
    briefing_response: Mutex<Result<BriefingSummary>>,
    thread_calls: Mutex<Vec<ThreadInput>>,
    briefing_calls: Mutex<Vec<BriefingInput>>,
}

impl MockProvider {
    /// Creates an available mock provider with deterministic default responses.
    pub fn available() -> Self {
        Self {
            availability: Availability::Available,
            thread_response: Mutex::new(Ok(ThreadSummary {
                bullets: vec![
                    "Q3 report export (412 exhibits) stalls after 60s in Chrome and Safari.".into(),
                    "You confirmed no hard size cap; large exports bundle asynchronously in background.".into(),
                    "Court filing is 2:00 PM today; Mira attached a screenshot of the stalled modal.".into(),
                ],
                quick_replies: vec![
                    "Restarted job, link in 5m".into(),
                    "Sending bundle manually now".into(),
                    "Checking worker logs now".into(),
                ],
            })),
            briefing_response: Mutex::new(Ok(BriefingSummary {
                summary: "Mira Santos needs an urgent PDF export fix before her 2:00 PM filing, harbor-web failed its latest main deployment on a TypeScript error, and Jordan Lee is waiting on portal access for two hires starting Monday.".into(),
            })),
            thread_calls: Mutex::new(Vec::new()),
            briefing_calls: Mutex::new(Vec::new()),
        }
    }

    /// Creates a mock provider that reports `availability` (useful for testing unsupported Macs).
    pub fn with_availability(availability: Availability) -> Self {
        Self { availability, ..Self::available() }
    }

    /// Overrides the thread summary returned by [`AiProvider::summarize_thread`].
    pub fn with_thread_result(self, result: Result<ThreadSummary>) -> Self {
        if let Ok(mut guard) = self.thread_response.lock() {
            *guard = result;
        }
        self
    }

    /// Overrides the briefing returned by [`AiProvider::morning_briefing`].
    pub fn with_briefing_result(self, result: Result<BriefingSummary>) -> Self {
        if let Ok(mut guard) = self.briefing_response.lock() {
            *guard = result;
        }
        self
    }

    /// All [`ThreadInput`]s passed to `summarize_thread`.
    pub fn recorded_thread_calls(&self) -> Vec<ThreadInput> {
        self.thread_calls.lock().map(|g| g.clone()).unwrap_or_default()
    }

    /// All [`BriefingInput`]s passed to `morning_briefing`.
    pub fn recorded_briefing_calls(&self) -> Vec<BriefingInput> {
        self.briefing_calls.lock().map(|g| g.clone()).unwrap_or_default()
    }
}

impl AiProvider for MockProvider {
    fn availability(&self) -> Availability {
        self.availability
    }

    fn summarize_thread(&self, input: &ThreadInput) -> Result<ThreadSummary> {
        if !self.availability.is_available() {
            return Err(Error::Unavailable(self.availability));
        }
        if let Ok(mut guard) = self.thread_calls.lock() {
            guard.push(input.clone());
        }
        let resp =
            self.thread_response.lock().map(|g| g.clone()).unwrap_or_else(|_| Err(Error::Generation("mock lock poisoned".into())))?;
        normalize_thread_summary(resp)
    }

    fn morning_briefing(&self, input: &BriefingInput) -> Result<BriefingSummary> {
        if !self.availability.is_available() {
            return Err(Error::Unavailable(self.availability));
        }
        if let Ok(mut guard) = self.briefing_calls.lock() {
            guard.push(input.clone());
        }
        let resp =
            self.briefing_response.lock().map(|g| g.clone()).unwrap_or_else(|_| Err(Error::Generation("mock lock poisoned".into())))?;
        normalize_briefing_summary(resp)
    }
}
