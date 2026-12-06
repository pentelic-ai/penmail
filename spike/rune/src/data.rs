//! Fake mailbox: the three HTML samples, then 9,997 generated messages. Fictional senders on
//! `.example` domains only.

pub struct Msg {
    pub id: String,
    pub sender: String,
    pub address: String,
    pub subject: String,
    pub snippet: String,
    pub time: String,
    pub unread: bool,
    /// One of the `samples/*.html` files, or None for a generated plain-text body.
    pub html: Option<&'static str>,
}

pub const NEWSLETTER: &str = include_str!("../samples/01-newsletter.html");
pub const REPLY_CHAIN: &str = include_str!("../samples/02-reply-chain.html");
pub const HOSTILE: &str = include_str!("../samples/03-hostile.html");

const FIRST: [&str; 16] = [
    "Ada", "Ben", "Chloe", "Dev", "Elena", "Femi", "Grace", "Hiro", "Iris", "Jonas", "Kofi", "Lena", "Mateo", "Nadia",
    "Omar", "Priya",
];
const LAST: [&str; 12] =
    ["Park", "Ellis", "Shah", "Moreno", "Okafor", "Lund", "Tanaka", "Weiss", "Novak", "Reyes", "Hale", "Quinn"];
const DOMAINS: [&str; 6] =
    ["northwind.example", "acme.example", "fieldnotes.example", "lumen.example", "harbor.example", "mail.example"];
const SUBJECTS: [&str; 14] = [
    "Quarterly numbers, second pass",
    "Re: Thursday review",
    "Invoice 2026-118 is ready",
    "Your order has shipped",
    "Lunch next week?",
    "Draft: hiring plan",
    "Re: Re: venue options",
    "Weekly digest",
    "Contract redlines attached",
    "Fwd: travel itinerary",
    "Build failed on main",
    "Notes from today's call",
    "Can you review this by Friday?",
    "Welcome to the beta",
];
const SNIPPETS: [&str; 8] = [
    "Thanks for the quick turnaround. I've left two comments on the second section and one question about timing.",
    "Attached is the latest version. Nothing major changed since Tuesday apart from the totals on page three.",
    "Quick reminder that the office is closed on Monday. Deliveries will be held until Tuesday morning.",
    "I think we can make this work if we move the launch by a week. Let me know what you think.",
    "Here's the summary you asked for. The short version is that we're on track, with one open risk.",
    "Following up on my last note. Happy to jump on a call if that's easier than going back and forth.",
    "Your package left the warehouse this morning and should arrive within three business days.",
    "Great meeting you yesterday. As promised, here are the links to the documents we discussed.",
];

/// Deterministic hash so every run gets the same mailbox.
fn h(i: usize, salt: usize) -> usize {
    let mut x = (i as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ (salt as u64).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x ^= x >> 31;
    x = x.wrapping_mul(0x94D0_49BB_1331_11EB);
    (x ^ (x >> 29)) as usize
}

pub fn mailbox(n: usize) -> Vec<Msg> {
    let mut out = vec![
        Msg {
            id: "m0".into(),
            sender: "Field Notes".into(),
            address: "hello@fieldnotes.example".into(),
            subject: "Winter walks worth the cold".into(),
            snippet: "Hi Sam, short days are no excuse. Here are three routes our readers sent in this month…".into(),
            time: "09:41".into(),
            unread: true,
            html: Some(NEWSLETTER),
        },
        Msg {
            id: "m1".into(),
            sender: "Priya Shah".into(),
            address: "priya@northwind.example".into(),
            subject: "Re: Quarterly review".into(),
            snippet: "Sounds good. Thursday at 10 works for me, I'll book the small room.".into(),
            time: "09:12".into(),
            unread: true,
            html: Some(REPLY_CHAIN),
        },
        Msg {
            id: "m2".into(),
            sender: "Bank of Example Security".into(),
            address: "security@bank-of-example.example".into(),
            subject: "Action required: verify your account".into(),
            snippet: "We noticed unusual activity on your account. Please verify your details within 24 hours.".into(),
            time: "08:57".into(),
            unread: false,
            html: Some(HOSTILE),
        },
    ];
    for i in 3..n {
        let (f, l, d) = (FIRST[h(i, 1) % 16], LAST[h(i, 2) % 12], DOMAINS[h(i, 3) % 6]);
        let minutes = 8 * 60 + 50 - (i as i64 * 7) % (24 * 60);
        let time = if i < 60 {
            format!("{:02}:{:02}", minutes.rem_euclid(24 * 60) / 60, minutes.rem_euclid(60))
        } else {
            // Walk back from 4 Dec 2026, about 60 messages a day.
            const DAYS: [i64; 12] = [31, 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
            let (mut d, mut m, mut y) = (4i64, 12usize, 2026);
            for _ in 0..(i / 60) {
                d -= 1;
                if d == 0 {
                    m = if m == 1 { y -= 1; 12 } else { m - 1 };
                    d = DAYS[m - 1];
                }
            }
            if y == 2026 { format!("{d:02}/{m:02}") } else { format!("{d:02}/{m:02}/{}", y % 100) }
        };
        out.push(Msg {
            id: format!("m{i}"),
            sender: format!("{f} {l}"),
            address: format!("{}.{}@{d}", f.to_lowercase(), l.to_lowercase()),
            subject: SUBJECTS[h(i, 4) % 14].into(),
            snippet: SNIPPETS[h(i, 5) % 8].into(),
            time,
            unread: h(i, 6) % 5 == 0,
            html: None,
        });
    }
    out
}

/// A plain body for generated messages, wrapped like a typical text/plain → HTML conversion.
pub fn plain_html(m: &Msg) -> String {
    let esc = |s: &str| s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
    format!(
        "<!doctype html><meta charset=utf-8><body style=\"font:14px/1.55 -apple-system,Helvetica,sans-serif;color:#222;margin:20px\">\
         <p>Hi Sam,</p><p>{}</p><p>{}</p><p>Best,<br>{}</p></body>",
        esc(&m.snippet),
        esc(SNIPPETS[(m.snippet.len() * 7) % 8]),
        esc(&m.sender)
    )
}
