//! Read-only check of the Resend provider against a real account: lists the newest received and
//! sent mail and prints counts only (no addresses or subjects).
//! `RESEND_API_KEY=… cargo run -p pm-sync --example resend_probe -- <address>[,<address>…]`
#![allow(clippy::unwrap_used)]

use pm_core::AccountId;
use pm_sync::Provider;
use pm_sync::resend::ResendProvider;

#[tokio::main(flavor = "current_thread")]
async fn main() {
    let key = std::env::var("RESEND_API_KEY").expect("RESEND_API_KEY");
    let addrs: Vec<String> = std::env::args().nth(1).unwrap_or_default().split(',').filter(|s| !s.is_empty()).map(str::to_owned).collect();
    let p = ResendProvider::new(AccountId::new("probe"), key, addrs, reqwest::Client::new());
    p.verify().await.unwrap();
    for m in p.list_mailboxes().await.unwrap() {
        let b = p.fetch_recent(&m, 20).await.unwrap();
        let dated = b.messages.iter().filter(|x| x.date > 0).count();
        let from = b.messages.iter().filter(|x| x.from.is_some()).count();
        println!("{}: {} messages, {} with a date, {} with a sender", m.name, b.messages.len(), dated, from);
        if let Some(first) = b.messages.first() {
            let raw = p.fetch_raw(first).await.unwrap();
            println!(
                "  newest body: {} bytes, parses: {}",
                raw.len(),
                !pm_sync::parse::body(&raw).text.is_empty() || pm_sync::parse::body(&raw).html.is_some()
            );
        }
    }
}
