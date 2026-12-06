//! Seeds a local GreenMail (scripts/test-mail-server.sh) with neutral sample mail: fictional
//! people on `.example` domains, a reply thread, and an HTML newsletter for the reader.
//!
//! ```sh
//! scripts/test-mail-server.sh start
//! cargo run -p pm-sync --example seed_test_mail -- support@fernhill.example app-password-1
//! ```
//!
//! `PENMAIL_TEST_IMAP_PORT=3144` seeds the local Dovecot instead (any user, password
//! `app-password-1`). On GreenMail the user must exist; GreenMail's REST API creates it:
//! `curl -X POST localhost:8080/api/user -H 'content-type: application/json' -d '{"email":"…","login":"…","password":"…"}'`.
#![allow(clippy::unwrap_used)]

use pm_core::{AccountId, Endpoint, ImapSettings, Security};
use pm_sync::imap::ImapProvider;

const NEWSLETTER: &str = include_str!("../../pm-render/samples/newsletter.html");

fn msg(from: &str, to: &str, subject: &str, date: &str, id: &str, refs: Option<&str>, body: &str) -> Vec<u8> {
    let refs = refs.map(|r| format!("In-Reply-To: <{r}>\r\nReferences: <{r}>\r\n")).unwrap_or_default();
    format!(
        "From: {from}\r\nTo: {to}\r\nSubject: {subject}\r\nDate: {date}\r\nMessage-ID: <{id}>\r\n{refs}\
         MIME-Version: 1.0\r\nContent-Type: text/plain; charset=utf-8\r\n\r\n{body}\r\n"
    )
    .into_bytes()
}

#[tokio::main(flavor = "current_thread")]
async fn main() {
    let mut args = std::env::args().skip(1);
    let user = args.next().unwrap_or_else(|| "support@fernhill.example".into());
    let pass = args.next().unwrap_or_else(|| "app-password-1".into());
    let host = std::env::var("PENMAIL_TEST_IMAP_HOST").unwrap_or_else(|_| "127.0.0.1".into());
    let settings = ImapSettings {
        imap: Endpoint::new(
            host.clone(),
            std::env::var("PENMAIL_TEST_IMAP_PORT").ok().and_then(|p| p.parse().ok()).unwrap_or(3143),
            Security::Plain,
        ),
        smtp: Endpoint::new(host, 3025, Security::Plain),
        username: user.clone(),
    };
    let p = ImapProvider::new(AccountId::new("seed"), settings, pass);
    let to = format!("Fernhill Support <{user}>");
    let today = |h: u32, m: u32| format!("Fri, 04 Dec 2026 {h:02}:{m:02}:00 -0500");
    let mails: Vec<(Vec<u8>, bool)> = vec![
        (
            msg(
                "Mira Santos <mira@lakeside.example>",
                &to,
                "Is there a size limit on exports?",
                "Tue, 01 Dec 2026 10:12:00 -0500",
                "q3-1@lakeside.example",
                None,
                "Hi, is there a size limit on exports? The Q3 report has 412 documents.\r\n\r\nMira",
            ),
            true,
        ),
        (
            msg(
                &to,
                "Mira Santos <mira@lakeside.example>",
                "Re: Is there a size limit on exports?",
                "Tue, 01 Dec 2026 11:02:00 -0500",
                "q3-2@fernhill.example",
                Some("q3-1@lakeside.example"),
                "No hard limit. Large matters are bundled in the background and emailed when ready.\r\n\r\nAlex",
            ),
            true,
        ),
        (
            msg(
                "Mira Santos <mira@lakeside.example>",
                &to,
                "Can't export report to PDF",
                &today(9, 41),
                "q3-3@lakeside.example",
                Some("q3-2@fernhill.example"),
                "Hi Alex,\r\n\r\nEvery time I click Export on the Q3 report it spins for about a minute and then nothing downloads. No email arrives either. I tried Chrome and Safari.\r\n\r\nWe have a filing at 2pm today, so anything you can do quickly would be a lifesaver.\r\n\r\nMira",
            ),
            false,
        ),
        (
            msg(
                "Jordan Lee <jordan@brightwater.example>",
                &to,
                "Portal access for new team members",
                &today(8, 47),
                "portal-1@brightwater.example",
                None,
                "Thanks Alex, the two new hires start Monday. Could you set them up with the same permissions as Casey?\r\n\r\nJordan",
            ),
            false,
        ),
        (
            msg(
                "Billing <billing@harbor.example>",
                &to,
                "Invoice #1042 is ready",
                &today(8, 2),
                "inv-1042@harbor.example",
                None,
                "Your invoice for November is ready: $1,240.00, due Dec 18.\r\n\r\nhttps://billing.harbor.example/inv/2291",
            ),
            false,
        ),
        (
            msg(
                "Nina Okoro <nina@lakeside.example>",
                &to,
                "Thanks for the quick fix",
                "Wed, 02 Dec 2026 16:20:00 -0500",
                "fix-1@lakeside.example",
                None,
                "The upload works again on our side. Appreciate you jumping on it so fast.\r\n\r\nNina",
            ),
            true,
        ),
    ];
    for (raw, seen) in &mails {
        p.append("INBOX", raw, *seen).await.unwrap();
    }
    let html = format!(
        "From: Field Notes <hello@fieldnotes.example>\r\nTo: {to}\r\nSubject: Winter walks worth the cold\r\nDate: {}\r\n\
         Message-ID: <issue-48@fieldnotes.example>\r\nMIME-Version: 1.0\r\nContent-Type: text/html; charset=utf-8\r\n\r\n{NEWSLETTER}\r\n",
        today(7, 30)
    );
    p.append("INBOX", html.as_bytes(), false).await.unwrap();
    println!("seeded {} messages for {user}", mails.len() + 1);
}
