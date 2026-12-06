//! Apple FoundationModels provider over the local Swift static library C ABI.
#![allow(unsafe_code)]

use crate::prompt::{format_briefing_prompt, format_thread_prompt, normalize_briefing_summary, normalize_thread_summary};
use crate::{AiProvider, Availability, BriefingInput, BriefingSummary, Error, Result, ThreadInput, ThreadSummary};

/// On-device AI provider backed by Apple's `FoundationModels` framework.
#[derive(Clone, Copy, Debug, Default)]
pub struct AppleProvider;

impl AppleProvider {
    pub const fn new() -> Self {
        Self
    }
}

#[cfg(pm_ai_foundation_models)]
mod ffi {
    use std::ffi::{CStr, CString, c_char};
    use std::ptr;

    use crate::{Availability, Error, Result};

    unsafe extern "C" {
        fn pm_ai_fm_availability() -> i32;
        fn pm_ai_fm_summarize_thread(prompt: *const c_char, out_json: *mut *mut c_char, out_err: *mut *mut c_char) -> i32;
        fn pm_ai_fm_morning_briefing(prompt: *const c_char, out_json: *mut *mut c_char, out_err: *mut *mut c_char) -> i32;
        fn pm_ai_fm_free_string(ptr: *mut c_char);
    }

    struct OwnedCString(*mut c_char);

    impl OwnedCString {
        fn to_string_lossy(&self) -> Option<String> {
            if self.0.is_null() {
                return None;
            }
            // SAFETY: Swift allocated `self.0` with `strdup`, so it is a valid NUL-terminated C string.
            Some(unsafe { CStr::from_ptr(self.0) }.to_string_lossy().into_owned())
        }
    }

    impl Drop for OwnedCString {
        fn drop(&mut self) {
            if !self.0.is_null() {
                // SAFETY: `self.0` was returned by `pm_ai_fm_*` and allocated with `strdup`.
                unsafe { pm_ai_fm_free_string(self.0) };
            }
        }
    }

    pub(super) fn availability() -> Availability {
        // SAFETY: `pm_ai_fm_availability` takes no pointers and returns a status integer.
        match unsafe { pm_ai_fm_availability() } {
            0 => Availability::Available,
            1 => Availability::UnsupportedDevice,
            2 => Availability::AppleIntelligenceDisabled,
            3 => Availability::ModelNotReady,
            _ => Availability::Unavailable,
        }
    }

    fn call_json(prompt: &str, func: unsafe extern "C" fn(*const c_char, *mut *mut c_char, *mut *mut c_char) -> i32) -> Result<String> {
        let sanitized = prompt.replace('\0', " ");
        let c_prompt = CString::new(sanitized).map_err(|e| Error::InvalidOutput(e.to_string()))?;
        let mut raw_json: *mut c_char = ptr::null_mut();
        let mut raw_err: *mut c_char = ptr::null_mut();

        // SAFETY: `c_prompt` is valid for the duration of the call; `raw_json` and `raw_err` are
        // stack out-pointers freed immediately via `OwnedCString`.
        let status = unsafe { func(c_prompt.as_ptr(), &mut raw_json, &mut raw_err) };
        let json = OwnedCString(raw_json);
        let err = OwnedCString(raw_err);

        match status {
            0 => json.to_string_lossy().ok_or_else(|| Error::InvalidOutput("empty json from FoundationModels".into())),
            1 => Err(Error::Unavailable(availability())),
            3 => Err(Error::Timeout),
            _ => Err(Error::Generation(err.to_string_lossy().unwrap_or_else(|| format!("status {status}")))),
        }
    }

    pub(super) fn summarize_thread_json(prompt: &str) -> Result<String> {
        call_json(prompt, pm_ai_fm_summarize_thread)
    }

    pub(super) fn morning_briefing_json(prompt: &str) -> Result<String> {
        call_json(prompt, pm_ai_fm_morning_briefing)
    }
}

impl AiProvider for AppleProvider {
    fn availability(&self) -> Availability {
        #[cfg(pm_ai_foundation_models)]
        {
            ffi::availability()
        }
        #[cfg(not(pm_ai_foundation_models))]
        {
            if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
                Availability::Unavailable
            } else {
                Availability::UnsupportedDevice
            }
        }
    }

    fn summarize_thread(&self, input: &ThreadInput) -> Result<ThreadSummary> {
        let avail = self.availability();
        if !avail.is_available() {
            return Err(Error::Unavailable(avail));
        }
        #[cfg(pm_ai_foundation_models)]
        {
            let prompt = format_thread_prompt(input);
            let json = ffi::summarize_thread_json(&prompt)?;
            let parsed: ThreadSummary = serde_json::from_str(&json).map_err(|e| Error::InvalidOutput(e.to_string()))?;
            normalize_thread_summary(parsed)
        }
        #[cfg(not(pm_ai_foundation_models))]
        {
            let _ = (input, format_thread_prompt, normalize_thread_summary);
            Err(Error::Unavailable(avail))
        }
    }

    fn morning_briefing(&self, input: &BriefingInput) -> Result<BriefingSummary> {
        let avail = self.availability();
        if !avail.is_available() {
            return Err(Error::Unavailable(avail));
        }
        #[cfg(pm_ai_foundation_models)]
        {
            let prompt = format_briefing_prompt(input);
            let json = ffi::morning_briefing_json(&prompt)?;
            let parsed: BriefingSummary = serde_json::from_str(&json).map_err(|e| Error::InvalidOutput(e.to_string()))?;
            normalize_briefing_summary(parsed)
        }
        #[cfg(not(pm_ai_foundation_models))]
        {
            let _ = (input, format_briefing_prompt, normalize_briefing_summary);
            Err(Error::Unavailable(avail))
        }
    }
}
