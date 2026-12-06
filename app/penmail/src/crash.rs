//! Opt-in crash reports (Settings → Privacy, off by default).
//!
//! A panic hook writes the report to `crash-report.json` in the data folder; the next launch sends
//! it to `POST /v1/crash` if the person opted in, and deletes it either way. A report is the stack
//! trace, app version, macOS version and Mac model. Nothing personal: anything that looks like an
//! address is removed, home folder paths are shortened to `~`, and no account or device id is sent.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

const FILE: &str = "crash-report.json";
/// The cloud's cap is 64 KB; stay well under it.
const MAX_STACK: usize = 32 * 1024;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Report {
    pub app_version: String,
    pub os: String,
    pub model: String,
    pub stack: String,
}

/// Removes anything personal from text: words with an `@` (addresses), and the home folder.
pub fn scrub(text: &str, home: Option<&str>) -> String {
    let mut t = text.to_owned();
    if let Some(h) = home.filter(|h| h.len() > 1) {
        t = t.replace(h, "~");
    }
    t.split_inclusive(char::is_whitespace)
        .map(|w| if w.contains('@') { if w.ends_with(char::is_whitespace) { "<redacted> " } else { "<redacted>" } } else { w })
        .collect::<String>()
        .replace('@', "")
}

fn path(dir: &Path) -> PathBuf {
    dir.join(FILE)
}

/// Installs the panic hook. It only writes a file; nothing is sent from inside a crash.
pub fn install(dir: PathBuf, os: String, model: String) {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let home = std::env::var("HOME").ok();
        let bt = std::backtrace::Backtrace::force_capture();
        let mut stack = scrub(&format!("{info}\n\n{bt}"), home.as_deref());
        stack.truncate(MAX_STACK);
        let r = Report { app_version: pm_cloud::APP_VERSION.into(), os: os.clone(), model: model.clone(), stack };
        if let Ok(json) = serde_json::to_vec(&r) {
            let _ = std::fs::create_dir_all(&dir);
            let _ = std::fs::write(path(&dir), json);
        }
        previous(info);
    }));
}

/// A report left by the last run, removed from disk.
pub fn take(dir: &Path) -> Option<Report> {
    let p = path(dir);
    let raw = std::fs::read(&p).ok();
    let _ = std::fs::remove_file(&p);
    serde_json::from_slice(&raw?).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scrubs_addresses_and_home() {
        let s = scrub(
            "panicked at /Users/alex/src/x.rs:3: sending as support@fernhill.example failed\n  at /Users/alex/.cargo/y.rs",
            Some("/Users/alex"),
        );
        assert!(!s.contains('@'));
        assert!(!s.contains("alex"));
        assert!(s.contains("~/src/x.rs:3"));
        assert!(s.contains("sending as <redacted> failed"));
    }

    #[test]
    fn a_report_is_taken_once() {
        let dir = std::env::temp_dir().join(format!("penmail-crash-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap_or_default();
        let r = Report { app_version: "1.0.0".into(), os: "macOS 15.2".into(), model: "Mac16,1".into(), stack: "boom".into() };
        std::fs::write(path(&dir), serde_json::to_vec(&r).unwrap_or_default()).unwrap_or_default();
        assert_eq!(take(&dir), Some(r));
        assert_eq!(take(&dir), None);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
