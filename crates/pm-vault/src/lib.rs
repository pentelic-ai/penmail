//! Penmail's synced setup: identities, signatures, rules, snoozes, settings and the mailbox list
//! (never credentials), end-to-end encrypted.
//!
//! - **The document** ([`Doc`]): collections of records, each record a set of fields, and every
//!   field carries the [`Hlc`] of its last write. Deletes are a `_deleted` field, so they merge
//!   like any other write.
//! - **Merge** ([`Doc::merge`]): field-level last-writer-wins. For each field the later HLC wins;
//!   equal HLCs fall back to comparing the values, so the result never depends on which device
//!   merges or in what order (the merge is commutative, associative and idempotent).
//! - **Local changes** ([`Doc::apply_snapshot`]): the app hands over what its store holds now;
//!   fields that differ from the document get a fresh tick, and records that vanished get a
//!   tombstone.
//! - **Encryption** ([`seal_doc`], [`open_doc`]): XChaCha20-Poly1305 under the vault key, with
//!   the Pentelic user id as associated data so a blob can't be moved between accounts.
//! - **Sync** ([`sync`]): PUT with `If-Match`; on 409, GET, merge and try again.

mod hlc;

use std::collections::BTreeMap;

use pm_crypto::VaultKey;
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub use hlc::{Clock, Hlc};

/// The field that marks a deleted record.
pub const DELETED: &str = "_deleted";
/// The document's format.
pub const FORMAT: u32 = 1;

/// The collections Penmail syncs.
pub mod collections {
    /// Connected mailboxes: provider, address, name, colour, server settings. Never credentials.
    pub const MAILBOXES: &str = "mailboxes";
    /// Sending identities and their signatures.
    pub const IDENTITIES: &str = "identities";
    pub const RULES: &str = "rules";
    pub const SNOOZES: &str = "snoozes";
    pub const SETTINGS: &str = "settings";
    /// Reusable compose templates and snippets (Plus).
    pub const TEMPLATES: &str = "templates";
    pub const ALL: [&str; 6] = [MAILBOXES, IDENTITIES, RULES, SNOOZES, SETTINGS, TEMPLATES];
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Crypto(#[from] pm_crypto::Error),
    #[error("vault data: {0}")]
    Json(#[from] serde_json::Error),
    #[error("vault data: {0}")]
    Base64(String),
    #[error("this vault was written by a newer Penmail (format {0})")]
    TooNew(u32),
    #[error("the vault kept changing on another device; try again")]
    Busy,
    #[error("{0}")]
    Remote(String),
}

pub type Result<T, E = Error> = std::result::Result<T, E>;

/// One field's value and when it was written.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Field {
    pub v: Value,
    pub at: Hlc,
}

impl Field {
    /// Whether `self` beats `other`: the later write, or on a tie the larger value (serialized),
    /// so two devices merging the same pair always keep the same one.
    fn beats(&self, other: &Field) -> bool {
        match self.at.cmp(&other.at) {
            std::cmp::Ordering::Greater => true,
            std::cmp::Ordering::Less => false,
            std::cmp::Ordering::Equal => canonical(&self.v) > canonical(&other.v),
        }
    }
}

/// A value's JSON text (object keys are sorted: serde_json keeps them in a BTreeMap), the
/// tie-breaker when two writes carry the same timestamp.
fn canonical(v: &Value) -> String {
    serde_json::to_string(v).unwrap_or_default()
}

/// A record: field name → field.
pub type Record = BTreeMap<String, Field>;

/// The live records of one collection, as the app sees them: id → JSON object.
pub type Snapshot = BTreeMap<String, serde_json::Map<String, Value>>;

/// The whole synced setup.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Doc {
    pub format: u32,
    pub collections: BTreeMap<String, BTreeMap<String, Record>>,
}

impl Doc {
    pub fn new() -> Self {
        Self { format: FORMAT, collections: BTreeMap::new() }
    }

    /// Writes one field if `at` beats what's there. Returns whether it changed.
    pub fn set(&mut self, collection: &str, id: &str, field: &str, v: Value, at: Hlc) -> bool {
        let rec = self.collections.entry(collection.to_owned()).or_default().entry(id.to_owned()).or_default();
        let new = Field { v, at };
        match rec.get(field) {
            Some(old) if !new.beats(old) => false,
            _ => {
                rec.insert(field.to_owned(), new);
                true
            }
        }
    }

    /// Marks a record deleted at `at`.
    pub fn delete(&mut self, collection: &str, id: &str, at: Hlc) -> bool {
        self.set(collection, id, DELETED, Value::Bool(true), at)
    }

    fn is_deleted(rec: &Record) -> bool {
        rec.get(DELETED).is_some_and(|f| f.v == Value::Bool(true))
    }

    /// Merges `other` in. Field-level last-writer-wins; see [`Field::beats`].
    pub fn merge(&mut self, other: &Doc) {
        self.format = self.format.max(other.format);
        for (cname, recs) in &other.collections {
            let mine = self.collections.entry(cname.clone()).or_default();
            for (id, rec) in recs {
                let target = mine.entry(id.clone()).or_default();
                for (fname, f) in rec {
                    match target.get(fname) {
                        Some(old) if !f.beats(old) => {}
                        _ => {
                            target.insert(fname.clone(), f.clone());
                        }
                    }
                }
            }
        }
    }

    /// The live records of a collection (deleted ones left out, `_deleted` stripped).
    pub fn live(&self, collection: &str) -> Snapshot {
        let mut out = Snapshot::new();
        if let Some(recs) = self.collections.get(collection) {
            for (id, rec) in recs {
                if Self::is_deleted(rec) {
                    continue;
                }
                let obj = rec.iter().filter(|(k, _)| k.as_str() != DELETED).map(|(k, f)| (k.clone(), f.v.clone())).collect();
                out.insert(id.clone(), obj);
            }
        }
        out
    }

    /// Records what the app holds now for `collection`: changed fields get a new tick, records
    /// missing from `now` are deleted, and a record that comes back is undeleted. Returns
    /// whether anything changed.
    pub fn apply_snapshot(&mut self, collection: &str, now: &Snapshot, clock: &mut Clock, wall_ms: u64) -> bool {
        let before = self.live(collection);
        let mut changed = false;
        for (id, obj) in now {
            let old = before.get(id);
            if old.is_none() && self.collections.get(collection).and_then(|c| c.get(id)).is_some_and(Self::is_deleted) {
                changed |= self.set(collection, id, DELETED, Value::Bool(false), clock.tick(wall_ms));
            }
            for (k, v) in obj {
                if k == DELETED || old.and_then(|o| o.get(k)) == Some(v) {
                    continue;
                }
                changed |= self.set(collection, id, k, v.clone(), clock.tick(wall_ms));
            }
            // A field the app no longer has becomes null.
            if let Some(o) = old {
                for k in o.keys().filter(|k| !obj.contains_key(*k)) {
                    if o.get(k) != Some(&Value::Null) {
                        changed |= self.set(collection, id, k, Value::Null, clock.tick(wall_ms));
                    }
                }
            }
        }
        for id in before.keys().filter(|id| !now.contains_key(*id)) {
            changed |= self.delete(collection, id, clock.tick(wall_ms));
        }
        changed
    }

    /// The latest timestamp in the document, for [`Clock::observe`].
    /// What changed between two states of a collection: records added or changed (with their
    /// fields now) and ids removed. The app applies exactly this after a merge, so edits made on
    /// this Mac while a sync was in flight are never overwritten.
    pub fn diff(before: &Snapshot, after: &Snapshot) -> (Snapshot, Vec<String>) {
        let changed = after.iter().filter(|(id, rec)| before.get(*id) != Some(*rec)).map(|(k, v)| (k.clone(), v.clone())).collect();
        let removed = before.keys().filter(|id| !after.contains_key(*id)).cloned().collect();
        (changed, removed)
    }

    pub fn max_hlc(&self) -> Option<&Hlc> {
        self.collections.values().flat_map(|c| c.values()).flat_map(|r| r.values()).map(|f| &f.at).max()
    }

    /// Drops tombstones older than `before_ms`: a device offline longer than that may bring a
    /// deleted record back, which is the accepted trade for a vault that doesn't grow forever.
    pub fn compact(&mut self, before_ms: u64) {
        for recs in self.collections.values_mut() {
            recs.retain(|_, r| !(Self::is_deleted(r) && r.get(DELETED).is_some_and(|f| f.at.ms < before_ms)));
        }
    }
}

/// Encrypts a document for `PUT /v1/vault`: base64 of the sealed JSON, bound to `user_id`.
pub fn seal_doc(key: &VaultKey, user_id: &str, doc: &Doc) -> Result<String> {
    let json = serde_json::to_vec(doc)?;
    Ok(b64(&pm_crypto::seal(key, &json, aad(user_id).as_bytes())?))
}

/// Decrypts what [`seal_doc`] made. A wrong key (another device started fresh) is
/// [`pm_crypto::Error::Decrypt`].
pub fn open_doc(key: &VaultKey, user_id: &str, blob_b64: &str) -> Result<Doc> {
    let blob = unb64(blob_b64)?;
    let json = pm_crypto::open(key, &blob, aad(user_id).as_bytes())?;
    let doc: Doc = serde_json::from_slice(&json)?;
    if doc.format > FORMAT {
        return Err(Error::TooNew(doc.format));
    }
    Ok(doc)
}

fn aad(user_id: &str) -> String {
    format!("penmail vault v1 {user_id}")
}

pub fn b64(bytes: &[u8]) -> String {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

pub fn unb64(s: &str) -> Result<Vec<u8>> {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD.decode(s.trim()).map_err(|e| Error::Base64(e.to_string()))
}

// ───────────────────────────── sync ─────────────────────────────

/// What `GET /v1/vault` returned.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Remote {
    pub version: i64,
    pub blob_b64: String,
    pub key_wrap_b64: Option<String>,
}

/// A PUT that lost the race.
#[derive(Debug)]
pub enum PutError {
    Conflict,
    Other(String),
}

/// The cloud's vault endpoints (implemented over `pm_cloud::Client` by the app; faked in tests).
pub trait Server {
    fn get(&self) -> impl Future<Output = Result<Option<Remote>, String>> + Send;
    fn put(&self, expected: i64, blob_b64: &str, key_wrap_b64: Option<&str>) -> impl Future<Output = Result<i64, PutError>> + Send;
}

/// This device's side of the vault, kept in the local store between launches.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Local {
    pub doc: Doc,
    /// The server version `doc` was last in step with (0: never synced).
    pub version: i64,
    /// Local changes not yet on the server.
    pub dirty: bool,
}

impl Default for Local {
    fn default() -> Self {
        Self { doc: Doc::new(), version: 0, dirty: false }
    }
}

/// What a sync did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Outcome {
    /// Changes from other devices were merged in (the app should apply the document).
    pub pulled: bool,
    /// This device's changes reached the server.
    pub pushed: bool,
    /// 409s along the way.
    pub conflicts: u32,
}

/// How many times a sync retries after a 409 before giving up for now.
const MAX_ROUNDS: u32 = 6;

/// One sync: pushes local changes with `If-Match`, and on a conflict pulls, merges and retries.
/// With nothing to push it pulls when the server is ahead. `key_wrap` goes up with the first
/// write and with a "start fresh"; `None` keeps the server's (it only replaces a wrap it's given).
pub async fn sync<S: Server>(
    server: &S,
    local: &mut Local,
    clock: &mut Clock,
    key: &VaultKey,
    user_id: &str,
    key_wrap: Option<&str>,
) -> Result<Outcome> {
    let mut out = Outcome::default();
    let mut must_pull = !local.dirty;
    for _ in 0..MAX_ROUNDS {
        if must_pull {
            match server.get().await.map_err(Error::Remote)? {
                Some(r) => {
                    if r.version != local.version {
                        let theirs = open_doc(key, user_id, &r.blob_b64)?;
                        if let Some(t) = theirs.max_hlc() {
                            clock.observe(t);
                        }
                        let before = local.doc.clone();
                        local.doc.merge(&theirs);
                        out.pulled |= local.doc != before;
                        // Anything we had that they didn't still needs to go up.
                        if local.doc != theirs {
                            local.dirty = true;
                        }
                        local.version = r.version;
                    }
                }
                None => {
                    // No vault on the server (first device, or it was wiped): ours becomes it.
                    local.version = 0;
                    local.dirty = true;
                }
            }
        }
        if !local.dirty {
            return Ok(out);
        }
        let blob = seal_doc(key, user_id, &local.doc)?;
        match server.put(local.version, &blob, key_wrap).await {
            Ok(v) => {
                local.version = v;
                local.dirty = false;
                out.pushed = true;
                return Ok(out);
            }
            Err(PutError::Conflict) => {
                out.conflicts += 1;
                must_pull = true;
            }
            Err(PutError::Other(e)) => return Err(Error::Remote(e)),
        }
    }
    Err(Error::Busy)
}

#[cfg(test)]
mod tests;
