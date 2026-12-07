//! Store micro-benchmark for an encrypted SQLCipher store.
//!
//! Run in release mode:
//! `cargo bench -p pm-store --bench reload`
//! Optional env var `PM_BENCH_N` overrides the message count (default 20000).

use std::time::Instant;

use pm_core::{Account, AccountId, Address, Flags, Mailbox, MailboxId, MailboxRole, MessageId, MessageMeta, ProviderKind, ThreadId};
use pm_store::{ListFilter, ListSubfilter, Store, StoreKey, query};

fn make_batch(acct: &AccountId, mb: &MailboxId, start: u32, count: u32) -> Vec<MessageMeta> {
    let senders = [
        ("Mira Santos", "mira@lakeside.example"),
        ("Harbor Notify", "noreply@harbor.example"),
        ("Sam Okafor", "sam@okafor.example"),
        ("Theo Marsh", "theo@marsh.example"),
        ("Nina Okoro", "nina@okoro.example"),
        ("GitHub", "notifications@github.example"),
    ];
    (start..start + count)
        .map(|i| {
            let (sname, semail) = senders[(i as usize) % senders.len()];
            let in_reply_to = if i % 3 == 0 && i > 0 { Some(format!("m{}@x.example", i - 1)) } else { None };
            let references = if i % 5 == 0 && i > 1 { vec![format!("m{}@x.example", i - 2)] } else { Vec::new() };
            MessageMeta {
                id: MessageId::imap(mb, 1, i + 1),
                account: acct.clone(),
                mailbox: mb.clone(),
                uid: i + 1,
                remote_id: None,
                message_id: Some(format!("m{i}@x.example")),
                in_reply_to,
                references,
                thread: ThreadId::new(""),
                from: Some(Address::new(Some(sname), semail)),
                to: vec![Address::new(None, "me@fernhill.example")],
                cc: Vec::new(),
                subject: format!("Subject number {i} about the quarterly invoice and receipts"),
                snippet: "Lorem ipsum dolor sit amet, consectetur adipiscing elit, sed do eiusmod tempor incididunt ut labore et dolore magna aliqua."
                    .into(),
                date: 1_700_000_000 + i64::from(i) * 60,
                flags: Flags { seen: i % 4 != 0, flagged: i % 50 == 0, ..Flags::default() },
                size: 4000,
                has_attachments: i % 10 == 0,
            }
        })
        .collect()
}

fn median(vals: &mut [f64]) -> f64 {
    vals.sort_by(|a, b| a.total_cmp(b));
    vals[vals.len() / 2]
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let n: u32 = std::env::var("PM_BENCH_N").ok().and_then(|s| s.parse().ok()).unwrap_or(20_000);
    let dir = tempfile::tempdir()?;
    let key = [7u8; 32];
    let mut store = Store::open(dir.path(), StoreKey::from_bytes(key))?;
    let acct = AccountId::new("a1");
    store.upsert_account(&Account {
        id: acct.clone(),
        provider: ProviderKind::Graph,
        email: "me@fernhill.example".into(),
        display_name: None,
        color: 0,
        imap: None,
        aliases: Vec::new(),
        parent: None,
        send_mode: Default::default(),
    })?;
    let mb = Mailbox {
        id: MailboxId::for_remote(&acct, "INBOX"),
        account: acct.clone(),
        remote_name: "INBOX".into(),
        name: "Inbox".into(),
        role: MailboxRole::Inbox,
        uid_validity: Some(1),
        unread: 0,
        total: 0,
    };
    store.upsert_mailbox(&mb)?;

    let seed_start = Instant::now();
    let mut batch_idx = 0usize;
    let mut start = 0u32;
    while start < n {
        let count = 500.min(n - start);
        let mut batch = make_batch(&acct, &mb.id, start, count);
        let tb = Instant::now();
        store.upsert_messages(&mut batch)?;
        let elapsed_ms = tb.elapsed().as_secs_f64() * 1e3;
        batch_idx += 1;
        if batch_idx % 8 == 1 || start + count >= n {
            eprintln!("  batch {batch_idx:2} ({count} msgs, {start:5} stored before) took {elapsed_ms:7.2} ms");
        }
        start += count;
    }
    eprintln!("seeded {n} msgs in {:.2} s", seed_start.elapsed().as_secs_f64());

    // Extra 500-message batch at N stored.
    let mut extra = make_batch(&acct, &mb.id, n, 500);
    let tb = Instant::now();
    store.upsert_messages(&mut extra)?;
    let insert_at_n_ms = tb.elapsed().as_secs_f64() * 1e3;
    eprintln!("insert 500 msgs at {n} stored: {insert_at_n_ms:.2} ms");
    drop(store);

    let db_bytes = std::fs::metadata(dir.path().join("penmail.db")).map(|m| m.len()).unwrap_or(0);
    eprintln!("db size {:.1} MB", db_bytes as f64 / 1e6);

    let mut opens = Vec::new();
    let mut count_sets = Vec::new();
    let mut list_times = Vec::new();
    let mut parts: Vec<(&'static str, f64)> = Vec::new();

    for round in 0..7 {
        let t0 = Instant::now();
        let s = Store::open(dir.path(), StoreKey::from_bytes(key))?;
        let open_ms = t0.elapsed().as_secs_f64() * 1e3;

        let t_counts = Instant::now();
        let mut lap = Instant::now();
        let mut mark = |name: &'static str, parts: &mut Vec<(&'static str, f64)>| {
            let e = lap.elapsed().as_secs_f64() * 1e3;
            if round == 6 {
                parts.push((name, e));
            }
            lap = Instant::now();
        };

        let accts = s.accounts()?;
        mark("accounts", &mut parts);
        let _ = s.all_mailboxes()?;
        mark("all_mailboxes", &mut parts);
        for a in &accts {
            let _ = s.folder_order(&a.id)?;
        }
        mark("folder_order", &mut parts);
        let _ = s.follow_ups()?;
        mark("follow_ups", &mut parts);
        let _ = s.scheduled_drafts()?;
        mark("scheduled_drafts", &mut parts);
        let _ = s.needs_reply_count()?;
        mark("needs_reply_count", &mut parts);
        let _ = s.snoozed_count()?;
        let _ = s.starred_count()?;
        let _ = s.drafts_count()?;
        mark("snoozed/starred/drafts counts", &mut parts);
        let _ = s.unread_by_account()?;
        mark("unread_by_account", &mut parts);
        let _ = s.smart_view_counts()?;
        mark("smart_view_counts", &mut parts);
        let _ = s.count_list(&ListFilter::AllInboxes, &ListSubfilter::default())?;
        mark("count_list(AllInboxes)", &mut parts);
        let _ = s.unread_inbox_count()?;
        mark("unread_inbox_count", &mut parts);
        let _ = s.outbox_drafts()?;
        let _ = s.snoozed_with_until(10)?;
        mark("outbox+snoozed_with_until", &mut parts);
        let _ = s.indexed_message_count()?;
        mark("indexed_message_count", &mut parts);
        let _ = s.kv_prefix("search.")?;
        let _ = s.coverage_by_role(MailboxRole::Inbox)?;
        mark("kv/coverage", &mut parts);
        let _ = s.contacts(200)?;
        let _ = s.templates()?;
        mark("contacts+templates", &mut parts);

        let counts_ms = t_counts.elapsed().as_secs_f64() * 1e3;

        let t_list = Instant::now();
        let items = s.list(&ListFilter::AllInboxes, 500)?;
        let list_ms = t_list.elapsed().as_secs_f64() * 1e3;
        if let Some(it) = items.first() {
            let _ = s.body(&it.meta.id)?;
        }
        if round == 6 {
            parts.push(("list(AllInboxes, 500)", list_ms));
        }
        if round > 0 {
            opens.push(open_ms);
            count_sets.push(counts_ms);
            list_times.push(list_ms);
        }
    }

    eprintln!("Store::open  median {:.2} ms", median(&mut opens));
    eprintln!("count set    median {:.2} ms", median(&mut count_sets));
    eprintln!("cold list    median {:.2} ms", median(&mut list_times));
    for (k, v) in parts {
        eprintln!("  {v:8.2} ms  {k}");
    }

    let s = Store::open(dir.path(), StoreKey::from_bytes(key))?;
    let _ = s.list(&ListFilter::AllInboxes, 500)?;
    let t = Instant::now();
    for _ in 0..10 {
        let _ = s.list(&ListFilter::AllInboxes, 500)?;
    }
    eprintln!("warm list(AllInboxes, 500): {:.2} ms", t.elapsed().as_secs_f64() * 100.0);

    let t = Instant::now();
    for _ in 0..10 {
        let _ = s.unread_inbox_count()?;
    }
    eprintln!("warm unread_inbox_count:    {:.3} ms", t.elapsed().as_secs_f64() * 100.0);

    let q_common = query::parse("invoice");
    let t = Instant::now();
    for _ in 0..10 {
        let _ = s.search_query(&q_common, 500)?;
    }
    eprintln!("warm search 'invoice' (500):          {:.2} ms", t.elapsed().as_secs_f64() * 100.0);

    let q_multi = query::parse("from:mira quarterly");
    let t = Instant::now();
    for _ in 0..10 {
        let _ = s.search_query(&q_multi, 500)?;
    }
    eprintln!("warm search 'from:mira quarterly':    {:.2} ms", t.elapsed().as_secs_f64() * 100.0);

    let q_rare = query::parse("19999");
    let t = Instant::now();
    for _ in 0..10 {
        let _ = s.search_query(&q_rare, 500)?;
    }
    eprintln!("warm search '19999' (rare):           {:.2} ms", t.elapsed().as_secs_f64() * 100.0);

    // Cold FTS search on a fresh connection (tests real first-query latency without warm cache).
    drop(s);
    {
        let sc = Store::open(dir.path(), StoreKey::from_bytes(key))?;
        let t = Instant::now();
        let hits = sc.search_query(&q_common, 500)?;
        eprintln!("cold search 'invoice' ({} hits):     {:.2} ms", hits.len(), t.elapsed().as_secs_f64() * 1e3);
    }
    {
        let sc = Store::open(dir.path(), StoreKey::from_bytes(key))?;
        let t = Instant::now();
        let hits = sc.search_query(&q_multi, 500)?;
        eprintln!("cold search 'from:mira quarterly' ({} hits): {:.2} ms", hits.len(), t.elapsed().as_secs_f64() * 1e3);
    }

    // Count set with 25 active snoozes.
    {
        let s = Store::open(dir.path(), StoreKey::from_bytes(key))?;
        let items = s.list(&ListFilter::AllInboxes, 25)?;
        for it in &items {
            s.snooze(&it.meta.id, 2_000_000_000, 1_750_000_000)?;
        }
        drop(s);
        let s = Store::open(dir.path(), StoreKey::from_bytes(key))?;
        let t = Instant::now();
        let _ = s.needs_reply_count()?;
        let _ = s.snoozed_count()?;
        let _ = s.starred_count()?;
        let _ = s.drafts_count()?;
        let _ = s.unread_by_account()?;
        let _ = s.smart_view_counts()?;
        let _ = s.count_list(&ListFilter::AllInboxes, &ListSubfilter::default())?;
        let _ = s.unread_inbox_count()?;
        let _ = s.indexed_message_count()?;
        let _ = s.coverage_by_role(MailboxRole::Inbox)?;
        eprintln!("cold counts with 25 snoozes:          {:.2} ms", t.elapsed().as_secs_f64() * 1e3);
    }

    // Migration v9 -> v10 benchmark on a ~40 MB encrypted store (~52,000 messages).
    if std::env::var("PM_BENCH_SKIP_MIGRATION").is_err() {
        let mig_dir = tempfile::tempdir()?;
        let db_path = mig_dir.path().join("penmail.db");
        std::fs::create_dir_all(mig_dir.path().join("bodies"))?;
        let hex: String = key.iter().map(|b| format!("{b:02x}")).collect();
        let mig_n: u32 = std::env::var("PM_BENCH_MIG_N").ok().and_then(|s| s.parse().ok()).unwrap_or(56_000);
        {
            let mut conn = rusqlite::Connection::open(&db_path)?;
            conn.execute_batch(&format!(
                "PRAGMA key = \"x'{hex}'\";
                 PRAGMA journal_mode = WAL;
                 PRAGMA foreign_keys = ON;
                 PRAGMA synchronous = NORMAL;
                 PRAGMA temp_store = MEMORY;
                 PRAGMA cache_size = -64000;"
            ))?;
            for (i, sql) in pm_store::MIGRATIONS.iter().enumerate().take(9) {
                let tx = conn.transaction()?;
                tx.execute_batch(sql)?;
                tx.execute_batch(&format!("PRAGMA user_version = {}", i + 1))?;
                tx.commit()?;
            }
            let tx = conn.transaction()?;
            tx.execute(
                "INSERT INTO accounts (id, provider, email, color, position, created_at) VALUES ('a1', 'graph', 'me@fernhill.example', 0, 0, 1700000000)",
                [],
            )?;
            tx.execute(
                "INSERT INTO mailboxes (id, account_id, remote_name, name, role, uid_validity, unread, total)
                 VALUES ('a1:INBOX', 'a1', 'INBOX', 'Inbox', 'inbox', 1, 0, 0)",
                [],
            )?;
            {
                let senders = [
                    ("Mira Santos", "mira@lakeside.example"),
                    ("Harbor Notify", "noreply@harbor.example"),
                    ("Sam Okafor", "sam@okafor.example"),
                    ("Theo Marsh", "theo@marsh.example"),
                    ("Nina Okoro", "nina@okoro.example"),
                    ("GitHub", "notifications@github.example"),
                ];
                let mut st = tx.prepare(
                    "INSERT INTO messages (id, account_id, mailbox_id, uid, message_id, in_reply_to, refs, thread_id,
                        from_name, from_email, to_json, cc_json, subject, snippet, date, flags, size, has_attachments)
                     VALUES (?1, 'a1', 'a1:INBOX', ?2, ?3, ?4, ?5, ?6, ?7, ?8,
                        '[{\"name\":null,\"email\":\"me@fernhill.example\"}]', '[]', ?9, ?10, ?11, ?12, 4000, ?13)",
                )?;
                let snippet = "Lorem ipsum dolor sit amet, consectetur adipiscing elit, sed do eiusmod tempor incididunt ut labore et dolore magna aliqua.";
                for i in 0..mig_n {
                    let (sname, semail) = senders[(i as usize) % senders.len()];
                    let mid = format!("m{i}@x.example");
                    let irt = if i % 3 == 0 && i > 0 { Some(format!("m{}@x.example", i - 1)) } else { None };
                    let refs = if i % 5 == 0 && i > 1 { format!("[\"m{}@x.example\"]", i - 2) } else { "[]".into() };
                    let tid = format!("t{}", i / 3);
                    let subj = format!("Subject number {i} about the quarterly invoice and receipts");
                    let flags: i64 = i64::from(i % 4 != 0) | (i64::from(i % 50 == 0) << 1);
                    st.execute(rusqlite::params![
                        format!("a1:INBOX:1:{}", i + 1),
                        i + 1,
                        mid,
                        irt,
                        refs,
                        tid,
                        sname,
                        semail,
                        subj,
                        snippet,
                        1_700_000_000_i64 + i64::from(i) * 60,
                        flags,
                        i64::from(i % 10 == 0),
                    ])?;
                }
            }
            tx.commit()?;
            conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")?;
        }
        let pre_bytes = std::fs::metadata(&db_path).map(|m| m.len()).unwrap_or(0);
        let t_mig = Instant::now();
        let migrated = Store::open(mig_dir.path(), StoreKey::from_bytes(key))?;
        let mig_ms = t_mig.elapsed().as_secs_f64() * 1e3;
        let post_bytes = std::fs::metadata(&db_path).map(|m| m.len()).unwrap_or(0);
        eprintln!(
            "migrate v9->v10 ({mig_n} msgs, {:.1} MB -> {:.1} MB): {:.2} ms (schema v{}, indexed={}, needs_reply={})",
            pre_bytes as f64 / 1e6,
            post_bytes as f64 / 1e6,
            mig_ms,
            migrated.schema_version()?,
            migrated.indexed_message_count()?,
            migrated.needs_reply_count()?,
        );
    }

    Ok(())
}
