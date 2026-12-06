//! Seeds many small fictional messages into a local test server (for backfill runs):
//! `cargo run -p pm-sync --example seed_bulk -- <user> <password> <port> <count>`.
#![allow(clippy::unwrap_used)]

use pm_core::{AccountId, Endpoint, ImapSettings, Security};
use pm_sync::imap::ImapProvider;

const PEOPLE: [(&str, &str); 5] = [
    ("Mira Santos", "mira@lakeside.example"),
    ("Jordan Lee", "jordan@brightwater.example"),
    ("Nina Okoro", "nina@lakeside.example"),
    ("Theo Marsh", "theo@oakline.example"),
    ("Casey Reyes", "casey@brightwater.example"),
];

#[tokio::main(flavor = "current_thread")]
async fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let (user, pass) = (a[0].clone(), a[1].clone());
    let port: u16 = a[2].parse().unwrap();
    let n: u32 = a[3].parse().unwrap();
    let s = ImapSettings {
        imap: Endpoint::new("127.0.0.1", port, Security::Plain),
        smtp: Endpoint::new("127.0.0.1", 3025, Security::Plain),
        username: user.clone(),
    };
    let p = ImapProvider::new(AccountId::new("seed"), s, pass);
    for i in 0..n {
        let (name, addr) = PEOPLE[i as usize % PEOPLE.len()];
        let day = 1 + (i * 28 / n.max(1));
        let raw = format!(
            "From: {name} <{addr}>\r\nTo: {user}\r\nSubject: Weekly update #{i}\r\nDate: {day:02} Nov 2026 09:{:02}:00 -0500\r\n\
             Message-ID: <bulk-{i}@lakeside.example>\r\nContent-Type: text/plain; charset=utf-8\r\n\r\nUpdate {i} on the Fernhill rollout.\r\n",
            i % 60
        );
        p.append("INBOX", raw.as_bytes(), i % 4 != 0).await.unwrap();
    }
    println!("seeded {n} messages for {user}");
}
