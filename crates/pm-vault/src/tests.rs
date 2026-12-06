#![allow(clippy::unwrap_used)]

use std::sync::Mutex;

use serde_json::json;

use super::*;

fn obj(v: Value) -> serde_json::Map<String, Value> {
    v.as_object().cloned().unwrap()
}

fn snap(items: &[(&str, Value)]) -> Snapshot {
    items.iter().map(|(id, v)| ((*id).to_owned(), obj(v.clone()))).collect()
}

#[test]
fn later_write_wins_per_field_not_per_record() {
    let mut a = Doc::new();
    let mut b = Doc::new();
    a.set("identities", "i1", "name", json!("Alex"), Hlc::new(10, 0, "a"));
    a.set("identities", "i1", "signature", json!("— A"), Hlc::new(10, 0, "a"));
    b.merge(&a);
    // Mac A changes the name; Mac B changes the signature, later. Both edits survive.
    a.set("identities", "i1", "name", json!("Alex Rivera"), Hlc::new(20, 0, "a"));
    b.set("identities", "i1", "signature", json!("— Alex, Fernhill"), Hlc::new(30, 0, "b"));
    let mut ab = a.clone();
    ab.merge(&b);
    let mut ba = b.clone();
    ba.merge(&a);
    assert_eq!(ab, ba);
    let rec = &ab.live("identities")["i1"];
    assert_eq!(rec["name"], "Alex Rivera");
    assert_eq!(rec["signature"], "— Alex, Fernhill");
}

#[test]
fn equal_timestamps_pick_the_same_value_everywhere() {
    let at = Hlc::new(5, 0, "same");
    let mut a = Doc::new();
    a.set("settings", "app", "theme", json!("dark"), at.clone());
    let mut b = Doc::new();
    b.set("settings", "app", "theme", json!("light"), at);
    let (mut ab, mut ba) = (a.clone(), b.clone());
    ab.merge(&b);
    ba.merge(&a);
    assert_eq!(ab, ba);
    assert_eq!(ab.live("settings")["app"]["theme"], "light", "the larger serialized value");
}

#[test]
fn deletes_merge_like_writes_and_an_edit_after_a_delete_revives() {
    let mut a = Doc::new();
    a.set("rules", "r1", "name", json!("Receipts"), Hlc::new(1, 0, "a"));
    let mut b = a.clone();
    a.delete("rules", "r1", Hlc::new(5, 0, "a"));
    let mut merged = b.clone();
    merged.merge(&a);
    assert!(merged.live("rules").is_empty());
    // An undelete written later (B re-enables it) wins over the older delete.
    b.set("rules", "r1", DELETED, json!(false), Hlc::new(9, 0, "b"));
    merged.merge(&b);
    assert_eq!(merged.live("rules")["r1"]["name"], "Receipts");
}

#[test]
fn snapshots_tick_only_what_changed() {
    let mut clock = Clock::new("a");
    let mut d = Doc::new();
    let s1 =
        snap(&[("m1", json!({"email": "support@fernhill.example", "color": 3})), ("m2", json!({"email": "billing@northwind.example"}))]);
    assert!(d.apply_snapshot("mailboxes", &s1, &mut clock, 100));
    assert_eq!(d.live("mailboxes"), s1);
    assert!(!d.apply_snapshot("mailboxes", &s1, &mut clock, 200), "no change, no write");
    let email_at = d.collections["mailboxes"]["m1"]["email"].at.clone();
    // Colour changes, m2 goes, m3 arrives.
    let s2 = snap(&[("m1", json!({"email": "support@fernhill.example", "color": 5})), ("m3", json!({"email": "hello@harbor.example"}))]);
    assert!(d.apply_snapshot("mailboxes", &s2, &mut clock, 300));
    assert_eq!(d.live("mailboxes"), s2);
    assert_eq!(d.collections["mailboxes"]["m1"]["email"].at, email_at, "unchanged fields keep their time");
    assert!(Doc::is_deleted(&d.collections["mailboxes"]["m2"]));
    // m2 comes back (re-added on this Mac).
    let s3 = snap(&[("m2", json!({"email": "billing@northwind.example"}))]);
    d.apply_snapshot("mailboxes", &s3, &mut clock, 400);
    assert_eq!(d.live("mailboxes"), s3);
    // A field that disappears becomes null rather than lingering.
    d.apply_snapshot("mailboxes", &snap(&[("m2", json!({}))]), &mut clock, 500);
    assert_eq!(d.live("mailboxes")["m2"]["email"], Value::Null);
}

#[test]
fn compaction_drops_old_tombstones_only() {
    let mut d = Doc::new();
    d.set("snoozes", "old", "until", json!(1), Hlc::new(1, 0, "a"));
    d.delete("snoozes", "old", Hlc::new(10, 0, "a"));
    d.set("snoozes", "recent", "until", json!(1), Hlc::new(1, 0, "a"));
    d.delete("snoozes", "recent", Hlc::new(1000, 0, "a"));
    d.set("snoozes", "live", "until", json!(1), Hlc::new(1, 0, "a"));
    d.compact(500);
    let ids: Vec<_> = d.collections["snoozes"].keys().cloned().collect();
    assert_eq!(ids, ["live", "recent"]);
}

#[test]
fn encryption_binds_the_account() {
    let key = VaultKey::generate().unwrap();
    let mut d = Doc::new();
    d.set("settings", "app", "theme", json!("dark"), Hlc::new(1, 0, "a"));
    let blob = seal_doc(&key, "user-1", &d).unwrap();
    assert!(!blob.contains("dark"));
    assert_eq!(open_doc(&key, "user-1", &blob).unwrap(), d);
    assert!(matches!(open_doc(&key, "user-2", &blob), Err(Error::Crypto(pm_crypto::Error::Decrypt))));
    assert!(matches!(open_doc(&VaultKey::generate().unwrap(), "user-1", &blob), Err(Error::Crypto(_))));
    let mut future = d.clone();
    future.format = FORMAT + 1;
    let blob = seal_doc(&key, "user-1", &future).unwrap();
    assert!(matches!(open_doc(&key, "user-1", &blob), Err(Error::TooNew(_))));
}

// ── property-style checks: random histories on three devices converge ──

/// A small deterministic PRNG (xorshift64*), so the randomized tests are reproducible.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
}

fn random_edit(rng: &mut Rng, d: &mut Doc, clock: &mut Clock, wall: u64) {
    let coll = ["rules", "identities"][rng.below(2) as usize];
    let id = format!("r{}", rng.below(4));
    let at = clock.tick(wall);
    if rng.below(6) == 0 {
        d.delete(coll, &id, at);
    } else {
        let field = ["name", "action", "enabled"][rng.below(3) as usize];
        d.set(coll, &id, field, json!(rng.below(5)), at);
    }
}

#[test]
fn merge_is_commutative_associative_and_idempotent() {
    for seed in 1..200u64 {
        let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
        let mut docs: Vec<Doc> = (0..3).map(|_| Doc::new()).collect();
        let mut clocks: Vec<Clock> = ["a", "b", "c"].iter().map(|n| Clock::new(*n)).collect();
        for step in 0..30 {
            let i = rng.below(3) as usize;
            // Wall clocks disagree and sometimes collide.
            let wall = 1000 + step * 3 + rng.below(4);
            random_edit(&mut rng, &mut docs[i], &mut clocks[i], wall);
            if rng.below(4) == 0 {
                // Occasional partial syncs between two devices.
                let j = rng.below(3) as usize;
                let other = docs[j].clone();
                docs[i].merge(&other);
                if let Some(t) = other.max_hlc() {
                    clocks[i].observe(t);
                }
            }
        }
        let (a, b, c) = (&docs[0], &docs[1], &docs[2]);
        let m = |x: &Doc, y: &Doc| {
            let mut r = x.clone();
            r.merge(y);
            r
        };
        assert_eq!(m(a, b), m(b, a), "commutative (seed {seed})");
        assert_eq!(m(&m(a, b), c), m(a, &m(b, c)), "associative (seed {seed})");
        assert_eq!(m(&m(a, b), b), m(a, b), "idempotent (seed {seed})");
        // Every merge order ends in the same state on every device.
        let orders = [[0, 1, 2], [2, 1, 0], [1, 2, 0], [0, 2, 1]];
        let results: Vec<Doc> = orders
            .iter()
            .map(|o| {
                let mut r = Doc::new();
                for &k in o {
                    r.merge(&docs[k]);
                }
                r
            })
            .collect();
        assert!(results.windows(2).all(|w| w[0] == w[1]), "order-independent (seed {seed})");
    }
}

// ── the sync loop against a fake server with 409s ──

#[derive(Default)]
struct Fake {
    state: Mutex<Option<Remote>>,
    puts: Mutex<u32>,
    /// Before answering the next PUT, another device writes this.
    interloper: Mutex<Option<String>>,
}

impl Server for Fake {
    async fn get(&self) -> Result<Option<Remote>, String> {
        Ok(self.state.lock().unwrap().clone())
    }

    async fn put(&self, expected: i64, blob_b64: &str, key_wrap_b64: Option<&str>) -> Result<i64, PutError> {
        *self.puts.lock().unwrap() += 1;
        let mut st = self.state.lock().unwrap();
        if let Some(blob) = self.interloper.lock().unwrap().take() {
            let v = st.as_ref().map(|r| r.version).unwrap_or(0) + 1;
            *st = Some(Remote { version: v, blob_b64: blob, key_wrap_b64: st.as_ref().and_then(|r| r.key_wrap_b64.clone()) });
        }
        let current = st.as_ref().map(|r| r.version).unwrap_or(0);
        if current != expected {
            return Err(PutError::Conflict);
        }
        let wrap = key_wrap_b64.map(str::to_owned).or_else(|| st.as_ref().and_then(|r| r.key_wrap_b64.clone()));
        *st = Some(Remote { version: current + 1, blob_b64: blob_b64.to_owned(), key_wrap_b64: wrap });
        Ok(current + 1)
    }
}

fn block_on<F: Future>(f: F) -> F::Output {
    // The fake never awaits anything real, so polling once to completion is enough.
    let waker = std::task::Waker::noop();
    let mut cx = std::task::Context::from_waker(waker);
    let mut f = std::pin::pin!(f);
    loop {
        if let std::task::Poll::Ready(v) = f.as_mut().poll(&mut cx) {
            return v;
        }
    }
}

#[test]
fn two_devices_editing_at_once_both_keep_their_changes() {
    let key = VaultKey::generate().unwrap();
    let server = Fake::default();
    let (mut ca, mut cb) = (Clock::new("a"), Clock::new("b"));

    // Device A creates the vault with the recovery wrap.
    let mut a = Local::default();
    a.dirty = a.doc.apply_snapshot("rules", &snap(&[("r1", json!({"name": "Receipts", "enabled": true}))]), &mut ca, 1000);
    let out = block_on(sync(&server, &mut a, &mut ca, &key, "u1", Some("WRAP"))).unwrap();
    assert!(out.pushed && !out.pulled);
    assert_eq!(server.state.lock().unwrap().as_ref().unwrap().key_wrap_b64.as_deref(), Some("WRAP"));

    // Device B pulls on launch.
    let mut b = Local::default();
    let out = block_on(sync(&server, &mut b, &mut cb, &key, "u1", None)).unwrap();
    assert!(out.pulled && !out.pushed);
    assert_eq!(b.doc.live("rules")["r1"]["name"], "Receipts");

    // Both edit offline: A renames r1, B disables it and adds r2.
    a.dirty |= a.doc.apply_snapshot("rules", &snap(&[("r1", json!({"name": "Receipts → Archive", "enabled": true}))]), &mut ca, 2000);
    b.dirty |= b.doc.apply_snapshot(
        "rules",
        &snap(&[("r1", json!({"name": "Receipts", "enabled": false})), ("r2", json!({"name": "Newsletters", "enabled": true}))]),
        &mut cb,
        2100,
    );
    block_on(sync(&server, &mut a, &mut ca, &key, "u1", None)).unwrap();
    // B's PUT gets a 409, so it pulls, merges and retries.
    let out = block_on(sync(&server, &mut b, &mut cb, &key, "u1", None)).unwrap();
    assert_eq!((out.conflicts, out.pulled, out.pushed), (1, true, true));
    // A picks up the merge.
    block_on(sync(&server, &mut a, &mut ca, &key, "u1", None)).unwrap();
    assert_eq!(a.doc, b.doc);
    let rules = a.doc.live("rules");
    assert_eq!(rules["r1"]["name"], "Receipts → Archive");
    assert_eq!(rules["r1"]["enabled"], false);
    assert_eq!(rules["r2"]["name"], "Newsletters");
    // The recovery wrap survived every write that didn't send one.
    assert_eq!(server.state.lock().unwrap().as_ref().unwrap().key_wrap_b64.as_deref(), Some("WRAP"));
}

#[test]
fn a_race_during_the_retry_is_merged_too() {
    let key = VaultKey::generate().unwrap();
    let server = Fake::default();
    let mut ca = Clock::new("a");
    let mut a = Local::default();
    a.dirty = a.doc.apply_snapshot("settings", &snap(&[("app", json!({"theme": "dark"}))]), &mut ca, 1000);
    block_on(sync(&server, &mut a, &mut ca, &key, "u1", Some("W"))).unwrap();

    // Another device writes between A's GET and PUT, twice.
    let mut other = a.doc.clone();
    other.set("settings", "app", "density", json!("compact"), Hlc::new(5000, 0, "c"));
    *server.interloper.lock().unwrap() = Some(seal_doc(&key, "u1", &other).unwrap());
    a.dirty |= a.doc.apply_snapshot("settings", &snap(&[("app", json!({"theme": "light"}))]), &mut ca, 6000);
    let out = block_on(sync(&server, &mut a, &mut ca, &key, "u1", None)).unwrap();
    assert!(out.conflicts >= 1 && out.pushed);
    let app = &a.doc.live("settings")["app"];
    assert_eq!((app["theme"].as_str(), app["density"].as_str()), (Some("light"), Some("compact")));
}

#[test]
fn a_wiped_server_gets_our_copy_back_and_nothing_to_do_is_quiet() {
    let key = VaultKey::generate().unwrap();
    let server = Fake::default();
    let mut c = Clock::new("a");
    let mut a = Local::default();
    a.dirty = a.doc.apply_snapshot("settings", &snap(&[("app", json!({"theme": "dark"}))]), &mut c, 1);
    block_on(sync(&server, &mut a, &mut c, &key, "u1", None)).unwrap();
    let puts = *server.puts.lock().unwrap();
    let out = block_on(sync(&server, &mut a, &mut c, &key, "u1", None)).unwrap();
    assert_eq!(out, Outcome::default());
    assert_eq!(*server.puts.lock().unwrap(), puts, "no PUT when nothing changed");

    *server.state.lock().unwrap() = None;
    let out = block_on(sync(&server, &mut a, &mut c, &key, "u1", None)).unwrap();
    assert!(out.pushed);
    assert_eq!(server.state.lock().unwrap().as_ref().unwrap().version, 1);
}

#[test]
fn a_vault_under_another_key_is_an_error_not_a_merge() {
    let server = Fake::default();
    let mut c = Clock::new("a");
    let mut a = Local::default();
    a.dirty = a.doc.apply_snapshot("settings", &snap(&[("app", json!({"theme": "dark"}))]), &mut c, 1);
    block_on(sync(&server, &mut a, &mut c, &VaultKey::generate().unwrap(), "u1", None)).unwrap();
    let mut b = Local::default();
    let err = block_on(sync(&server, &mut b, &mut Clock::new("b"), &VaultKey::generate().unwrap(), "u1", None)).unwrap_err();
    assert!(matches!(err, Error::Crypto(pm_crypto::Error::Decrypt)));
}
