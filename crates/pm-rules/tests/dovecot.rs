//! Live: Penmail's rules through ManageSieve on the local Dovecot test server
//! (`scripts/test-mail-server.sh start`; ManageSieve on 127.0.0.1:4190, any user, password
//! "app-password-1"). Ignored by default:
//!
//!     cargo test -p pm-rules --test dovecot -- --ignored --test-threads 1

#![allow(clippy::unwrap_used)]

use pm_rules::managesieve::{Server, Session, Tls};
use pm_rules::{Action, Condition, Drift, Found, Rule, reconcile, sieve};

fn server(user: &str) -> Server {
    Server { host: "127.0.0.1".into(), port: 4190, tls: Tls::Plain, username: user.into() }
}

fn rules() -> Vec<Rule> {
    let base = |id: &str, name: &str, c: Condition, a: Vec<Action>| Rule {
        id: id.into(),
        name: name.into(),
        enabled: true,
        mailbox: "imap:me@alexrivera.example".into(),
        conditions: vec![c],
        actions: a,
    };
    vec![
        base("gh", "GitHub notifications", Condition::From("@github.example".into()), vec![Action::Move("Dev".into())]),
        base(
            "inv",
            "Invoices to Finance",
            Condition::SubjectContains("invoice".into()),
            vec![Action::Label("Finance".into()), Action::Move("Finance".into())],
        ),
        base("cal", "Mute calendar replies", Condition::SubjectContains("Accepted".into()), vec![Action::MarkRead, Action::Archive]),
    ]
}

async fn found(s: &mut Session) -> Vec<Found> {
    let text = s.get(sieve::SCRIPT_NAME).await.unwrap().unwrap_or_default();
    sieve::parse(&text).iter().map(Found::from).collect()
}

#[tokio::test]
#[ignore = "needs scripts/test-mail-server.sh"]
async fn install_detect_drift_and_repair() {
    let user = format!("sieve-{}@lakeside.example", std::process::id());
    let mut s = Session::connect(&server(&user), "app-password-1").await.unwrap();
    assert!(s.capabilities.iter().any(|c| c.contains("SIEVE")), "{:?}", s.capabilities);
    assert!(Session::connect(&server(&user), "wrong").await.is_err(), "a bad password is refused");

    // Install and activate.
    let script = sieve::compile(&rules(), "Archive");
    s.put(sieve::SCRIPT_NAME, &script).await.unwrap();
    s.activate(sieve::SCRIPT_NAME).await.unwrap();
    let list = s.list().await.unwrap();
    assert!(list.contains(&(sieve::SCRIPT_NAME.to_owned(), true)), "{list:?}");
    assert_eq!(s.get(sieve::SCRIPT_NAME).await.unwrap().as_deref(), Some(script.as_str()));
    let rc = reconcile(&rules(), &found(&mut s).await);
    assert!(!rc.needs_repair(), "{rc:?}");

    // Someone edits a rule in their host's Sieve editor: drift.
    let edited = script.replace("fileinto :create \"Dev\"", "fileinto :create \"Dev/GitHub\"");
    s.put(sieve::SCRIPT_NAME, &edited).await.unwrap();
    let rc = reconcile(&rules(), &found(&mut s).await);
    assert_eq!(rc.state("gh"), Some(&Drift::Edited));
    assert_eq!(rc.attention(), 1);

    // Repair: Penmail writes its version back.
    s.put(sieve::SCRIPT_NAME, &script).await.unwrap();
    assert!(!reconcile(&rules(), &found(&mut s).await).needs_repair());

    // A rule deleted on another Mac is an orphan until the next install.
    let fewer = &rules()[..2];
    let rc = reconcile(fewer, &found(&mut s).await);
    assert_eq!(rc.orphans, ["cal"]);
    s.put(sieve::SCRIPT_NAME, &sieve::compile(fewer, "Archive")).await.unwrap();
    assert!(!reconcile(fewer, &found(&mut s).await).needs_repair());

    // The server checks the script compiles: a broken one is refused with its reason.
    let err = s.put(sieve::SCRIPT_NAME, "if true { fileinto \"x\"; }").await.unwrap_err();
    assert!(err.to_string().contains("unknown command 'fileinto'"), "the server's reason comes through: {err}");
    // The session is still usable after a refusal.
    assert!(!reconcile(fewer, &found(&mut s).await).needs_repair());

    // Turning everything off: deactivate isn't needed, an empty script is fine.
    s.put(sieve::SCRIPT_NAME, &sieve::compile(&[], "Archive")).await.unwrap();
    assert!(found(&mut s).await.is_empty());
    s.logout().await;
}

/// Delivers a message through Dovecot's LDA (as a mail server would), so the active Sieve script
/// runs, and returns the folder it landed in.
fn deliver(user: &str, raw: &str) -> String {
    use std::io::Write;
    let mut child = std::process::Command::new("docker")
        .args(["exec", "-i", "penmail-dovecot", "/dovecot/libexec/dovecot/dovecot-lda", "-d", user])
        .stdin(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(raw.as_bytes()).unwrap();
    assert!(child.wait().unwrap().success(), "dovecot-lda failed");
    let out = std::process::Command::new("docker")
        .args(["exec", "penmail-dovecot", "/dovecot/bin/doveadm", "-f", "flow", "fetch", "-u", user, "mailbox flags", "ALL"])
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

#[tokio::test]
#[ignore = "needs scripts/test-mail-server.sh"]
async fn installed_rules_run_at_the_server() {
    let user = format!("deliver-{}@lakeside.example", std::process::id());
    let mut s = Session::connect(&server(&user), "app-password-1").await.unwrap();
    s.put(sieve::SCRIPT_NAME, &sieve::compile(&rules(), "Archive")).await.unwrap();
    s.activate(sieve::SCRIPT_NAME).await.unwrap();
    s.logout().await;
    let got = deliver(
        &user,
        "From: Billing <billing@harbor.example>\r\nTo: me@alexrivera.example\r\nSubject: Invoice #1042 is ready\r\nMessage-ID: <inv-1042@harbor.example>\r\n\r\nYour invoice for November is ready.\r\n",
    );
    assert!(got.contains("mailbox=Finance"), "filed by the rule: {got}");
    let flags = got.split("flags=").nth(1).unwrap_or_default();
    assert!(flags.split_whitespace().any(|f| f == "Finance"), "labelled with the keyword: {got}");
    // A message no rule matches stays in the inbox.
    let got =
        deliver(&user, "From: Mira Santos <mira@lakeside.example>\r\nTo: me@alexrivera.example\r\nSubject: Lunch?\r\n\r\nThursday?\r\n");
    assert!(got.lines().any(|l| l.starts_with("mailbox=INBOX")), "{got}");
}
