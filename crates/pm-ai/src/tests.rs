#![allow(clippy::unwrap_used)]

use std::path::Path;

use crate::prompt::{
    MAX_BRIEFING_PROMPT_CHARS, MAX_THREAD_PROMPT_CHARS, format_briefing_prompt, format_thread_prompt, normalize_briefing_summary,
    normalize_thread_summary,
};
use crate::{
    AiProvider, AppleProvider, Availability, BriefingInput, BriefingSummary, BriefingThread, Error, MockProvider, ThreadInput,
    ThreadMessage, ThreadSummary,
};

fn sample_thread() -> ThreadInput {
    ThreadInput {
        subject: "Can't export report to PDF".into(),
        recipient_address: Some("support@fernhill.example".into()),
        messages: vec![
            ThreadMessage {
                from: "Mira Santos <mira@lakeside.example>".into(),
                to: vec!["support@fernhill.example".into()],
                date: "2026-12-01 09:00".into(),
                body: "Hi, is there a size limit on exports? The Q3 report has 412 documents.".into(),
            },
            ThreadMessage {
                from: "Alex Rivera <support@fernhill.example>".into(),
                to: vec!["mira@lakeside.example".into()],
                date: "2026-12-01 10:15".into(),
                body: "No hard limit. Large matters bundle in the background and email when ready.".into(),
            },
            ThreadMessage {
                from: "Mira Santos <mira@lakeside.example>".into(),
                to: vec!["support@fernhill.example".into()],
                date: "2026-12-04 09:41".into(),
                body: "Every time I click Export on the Q3 report it spins for about a minute and then nothing downloads. No email arrives either. I tried Chrome and Safari. We have a filing at 2pm today, so anything you can do quickly would be a lifesaver.".into(),
            },
        ],
    }
}

fn sample_briefing() -> BriefingInput {
    BriefingInput {
        user_name: Some("Alex".into()),
        date_label: "Fri Dec 4".into(),
        threads: vec![
            BriefingThread {
                id: "m-1".into(),
                account_label: "Harbor alerts".into(),
                account_email: "alerts@harbor.example".into(),
                from: "Deploy bot".into(),
                subject: "Deployment failed on harbor-web (main)".into(),
                snippet: "Build step exited with code 1 in app/page.tsx.".into(),
                unread: true,
                needs_reply: false,
                is_alert: true,
            },
            BriefingThread {
                id: "m-2".into(),
                account_label: "Fernhill support".into(),
                account_email: "support@fernhill.example".into(),
                from: "Mira Santos".into(),
                subject: "Can't export report to PDF".into(),
                snippet: "Export spins on Q3 report, filing at 2pm today.".into(),
                unread: true,
                needs_reply: true,
                is_alert: false,
            },
            BriefingThread {
                id: "m-3".into(),
                account_label: "Fernhill support".into(),
                account_email: "support@fernhill.example".into(),
                from: "Jordan Lee".into(),
                subject: "Re: Portal access for new team members".into(),
                snippet: "Two new hires start Monday. Could you set them up before then?".into(),
                unread: true,
                needs_reply: true,
                is_alert: false,
            },
        ],
    }
}

#[test]
fn no_networking_dependencies() {
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let cargo_toml = std::fs::read_to_string(manifest_dir.join("Cargo.toml")).unwrap();

    // Strictly on-device: pm-ai must never depend on any HTTP, TLS, socket, or async-network crate.
    let forbidden_crates = [
        "reqwest",
        "hyper",
        "ureq",
        "curl",
        "surf",
        "isahc",
        "http",
        "h2",
        "tokio",
        "mio",
        "socket2",
        "native-tls",
        "rustls",
        "async-imap",
        "lettre",
        "pm-cloud",
        "pm-sync",
        "wiremock",
    ];
    for crate_name in forbidden_crates {
        let has_dep = cargo_toml.lines().any(|line| {
            let trimmed = line.trim();
            !trimmed.starts_with('#')
                && (trimmed.starts_with(&format!("{crate_name} "))
                    || trimmed.starts_with(&format!("{crate_name}="))
                    || trimmed.starts_with(&format!("{crate_name}.")))
        });
        assert!(!has_dep, "pm-ai must remain strictly on-device and never depend on `{crate_name}`");
    }

    // Swift bridge must never import networking or Apple's cloud compute model.
    let swift_bridge = std::fs::read_to_string(manifest_dir.join("swift/FoundationModelsBridge.swift")).unwrap();
    for forbidden_api in ["URLSession", "PrivateCloudComputeLanguageModel", "Network", "CFNetwork", "NSURLConnection"] {
        assert!(
            !swift_bridge.contains(forbidden_api),
            "FoundationModelsBridge.swift must stay strictly on-device and never reference `{forbidden_api}`"
        );
    }
}

#[test]
fn mock_provider_summarizes_thread_and_records_input() {
    let provider = MockProvider::available();
    assert!(provider.availability().is_available());
    let summary = provider.summarize_thread(&sample_thread()).unwrap();
    assert_eq!(summary.bullets.len(), 3);
    assert_eq!(summary.quick_replies.len(), 3);
    assert_eq!(provider.recorded_thread_calls().len(), 1);
    assert_eq!(provider.recorded_thread_calls()[0].subject, "Can't export report to PDF");
}

#[test]
fn mock_provider_generates_morning_briefing() {
    let provider = MockProvider::available();
    let briefing = provider.morning_briefing(&sample_briefing()).unwrap();
    assert!(briefing.summary.contains("Mira Santos"));
    assert_eq!(provider.recorded_briefing_calls().len(), 1);
}

#[test]
fn unavailable_provider_refuses_generation_without_calling_model() {
    for avail in
        [Availability::UnsupportedDevice, Availability::AppleIntelligenceDisabled, Availability::ModelNotReady, Availability::Unavailable]
    {
        assert!(!avail.is_available());
        let provider = MockProvider::with_availability(avail);
        assert_eq!(provider.summarize_thread(&sample_thread()), Err(Error::Unavailable(avail)));
        assert_eq!(provider.morning_briefing(&sample_briefing()), Err(Error::Unavailable(avail)));
        assert!(provider.recorded_thread_calls().is_empty());
        assert!(provider.recorded_briefing_calls().is_empty());
    }
}

#[test]
fn normalization_strips_prefixes_deduplicates_and_caps_counts() {
    let normalized = normalize_thread_summary(ThreadSummary {
        bullets: vec!["- First point".into(), "* Second point".into(), "3. Third point".into(), "- Fourth point should be dropped".into()],
        quick_replies: vec![
            "\"On it now\"".into(),
            "- On it now".into(),
            "2) Sending link shortly".into(),
            "Will check logs".into(),
            "Extra fourth reply".into(),
        ],
    })
    .unwrap();
    assert_eq!(normalized.bullets, vec!["First point", "Second point", "Third point"]);
    assert_eq!(normalized.quick_replies, vec!["On it now", "Sending link shortly", "Will check logs"]);

    let empty = normalize_thread_summary(ThreadSummary { bullets: vec!["   ".into()], quick_replies: vec![] });
    assert!(matches!(empty, Err(Error::InvalidOutput(_))));

    let briefing = normalize_briefing_summary(BriefingSummary {
        summary: "  \"Two urgent items today.\n\nMira needs her export before 2pm.\" ".into(),
    })
    .unwrap();
    assert_eq!(briefing.summary, "Two urgent items today. Mira needs her export before 2pm.");
}

#[test]
fn prompts_stay_within_on_device_context_budgets() {
    let mut big_thread = sample_thread();
    for n in 0..20 {
        big_thread.messages.push(ThreadMessage {
            from: format!("Person {n} <p{n}@lakeside.example>"),
            to: vec!["support@fernhill.example".into()],
            date: format!("2026-12-04 09:{n:02}"),
            body: "Long report detail. ".repeat(150),
        });
    }
    let prompt = format_thread_prompt(&big_thread);
    assert!(prompt.len() <= MAX_THREAD_PROMPT_CHARS + 512, "prompt too large: {}", prompt.len());
    // Most recent message should be preserved even when older ones are trimmed.
    assert!(prompt.contains("Person 19"));

    let mut big_briefing = sample_briefing();
    for n in 0..40 {
        big_briefing.threads.push(BriefingThread {
            id: format!("t-{n}"),
            account_label: "Fernhill support".into(),
            account_email: "support@fernhill.example".into(),
            from: format!("Sender {n}"),
            subject: format!("Thread subject number {n}"),
            snippet: "Detailed status update about project timelines and blockers. ".repeat(5),
            unread: true,
            needs_reply: n % 2 == 0,
            is_alert: false,
        });
    }
    let b_prompt = format_briefing_prompt(&big_briefing);
    assert!(b_prompt.len() <= MAX_BRIEFING_PROMPT_CHARS + 256, "briefing prompt too large: {}", b_prompt.len());
}

#[test]
fn apple_provider_availability_check_runs_cleanly() {
    let provider = AppleProvider::new();
    let avail = provider.availability();
    // Must never panic regardless of macOS version, architecture, or Apple Intelligence state.
    let _ = avail.is_available();
}

/// Live end-to-end verification against Apple's on-device FoundationModels on supported Macs.
/// Run with: `cargo test -p pm-ai live_foundation_models -- --ignored --nocapture`
#[test]
#[ignore = "invokes live on-device Apple FoundationModels when supported on this Mac"]
fn live_foundation_models_summarize_and_briefing() {
    let provider = AppleProvider::new();
    let avail = provider.availability();
    eprintln!("live FoundationModels availability: {avail:?}");
    if !avail.is_available() {
        eprintln!("skipping live inference because availability is {avail:?}");
        return;
    }

    let summary = provider.summarize_thread(&sample_thread()).expect("live thread summary");
    eprintln!("live summary bullets: {:#?}", summary.bullets);
    eprintln!("live quick replies: {:#?}", summary.quick_replies);
    assert!(!summary.bullets.is_empty());
    assert!(summary.bullets.len() <= 3);
    assert!(!summary.quick_replies.is_empty());
    assert!(summary.quick_replies.len() <= 3);

    let briefing = provider.morning_briefing(&sample_briefing()).expect("live morning briefing");
    eprintln!("live morning briefing: {}", briefing.summary);
    assert!(!briefing.summary.is_empty());
}
