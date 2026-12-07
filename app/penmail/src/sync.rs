//! Encrypted setup sync, the worker side: the vault key in the Keychain, first-device setup,
//! unlocking a new Mac (recovery key or approval from another Mac), "Start fresh", and the sync
//! loop (on launch, a couple of seconds after each change, and every few minutes).

use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use pm_cloud::{Flavor, PairingState};
use pm_crypto::keychain::{Scope, items};
use pm_crypto::pairing::{Ephemeral, code, matches_commitment};
use pm_crypto::{KdfParams, KeyWrap, RecoveryKey, VaultKey};
use pm_vault::{Clock, PutError, Remote};

use crate::encryption::{Approval, Pairing, Setup, Unlock, Vault};
use crate::state::AppState;
use crate::worker::{Ctx, ctx, open_store};

/// After a change, wait this long for more before syncing.
const DEBOUNCE: Duration = Duration::from_secs(2);
/// Pull other Macs' changes at least this often while open.
const PERIODIC: Duration = Duration::from_secs(120);
/// How often an unlocked Mac checks for pairing requests while Settings -> Devices is open or a
/// pairing is in progress (otherwise pairing checks piggyback on the 120 s vault loop).
const PAIRING_POLL: Duration = Duration::from_secs(10);
/// Tombstones older than this are dropped from the vault.
const TOMBSTONE_MS: u64 = 90 * 86_400 * 1000;

/// The live vault key and who it belongs to, once unlocked.
#[derive(Default)]
pub struct Live {
    pub key: Option<VaultKey>,
    pub user: Option<String>,
    /// A setup's key and wrap, until the person continues.
    pub pending: Option<(VaultKey, KeyWrap, bool)>,
    /// The new device's ephemeral key while it waits for approval.
    pub ephemeral: Option<(String, Ephemeral)>,
    /// The approver's ephemeral key for the slot it answered.
    pub approving: Option<(String, Ephemeral, String)>,
}

impl std::fmt::Debug for Live {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Live").field("unlocked", &self.key.is_some()).finish_non_exhaustive()
    }
}

pub type Shared = Arc<Mutex<Live>>;

/// The production build keeps the vault key in iCloud Keychain (synchronizable, team access
/// group); the dev build keeps it in the login keychain (its bundle has no access group).
fn scope() -> Scope {
    if Flavor::current() == Flavor::Staging { Scope::Device } else { Scope::Synced }
}

fn load_key(c: &Ctx, user: &str) -> Option<VaultKey> {
    let raw = c.secrets.get(items::VAULT_KEY, user, scope()).ok()??;
    VaultKey::from_slice(&raw).ok()
}

fn store_key(c: &Ctx, user: &str, key: &VaultKey) -> Result<(), String> {
    c.secrets.set(items::VAULT_KEY, user, key.as_bytes(), scope()).map_err(|e| e.to_string())
}

fn b64(b: &[u8]) -> String {
    pm_vault::b64(b)
}

fn key32(s: Option<&str>) -> Option<[u8; 32]> {
    pm_vault::unb64(s?).ok()?.try_into().ok()
}

/// `pm_vault::Server` over the cloud client.
struct Cloud<'a>(&'a pm_cloud::Client);

impl pm_vault::Server for Cloud<'_> {
    async fn get(&self) -> Result<Option<Remote>, String> {
        self.0
            .vault()
            .await
            .map(|v| v.map(|v| Remote { version: v.version, blob_b64: v.blob_b64, key_wrap_b64: v.key_wrap_b64 }))
            .map_err(|e| e.to_string())
    }

    async fn put(&self, expected: i64, blob_b64: &str, key_wrap_b64: Option<&str>) -> Result<i64, PutError> {
        match self.0.put_vault(expected, blob_b64, key_wrap_b64).await {
            Ok(v) => Ok(v),
            Err(pm_cloud::Error::VaultConflict) => Err(PutError::Conflict),
            Err(e) => Err(PutError::Other(e.to_string())),
        }
    }
}

fn set_vault(c: &Ctx, v: Vault) {
    c.handle.update(move |s: &mut AppState, _| s.vault = v);
}

/// After sign-in or at launch: decides between setup, unlock and ready, then starts syncing.
pub async fn start(c: Arc<Ctx>, user: String) {
    {
        let mut live = c.live.lock().unwrap_or_else(|e| e.into_inner());
        live.user = Some(user.clone());
    }
    let c2 = c.clone();
    let u2 = user.clone();
    let key = tokio::task::spawn_blocking(move || load_key(&c2, &u2)).await.ok().flatten();
    let remote = match c.cloud.vault().await {
        Ok(r) => r,
        // Offline: with a key, carry on and sync later; without one, ask when back online.
        Err(_) => {
            if let Some(k) = key {
                unlocked(&c, k);
            }
            return;
        }
    };
    match (remote, key) {
        (None, Some(k)) => unlocked(&c, k),
        (None, None) => begin_setup(&c, false).await,
        (Some(r), Some(k)) => {
            if pm_vault::open_doc(&k, &user, &r.blob_b64).is_ok() {
                unlocked(&c, k);
            } else {
                // Another Mac started fresh: this key no longer opens the vault.
                begin_unlock(&c, true);
            }
        }
        (Some(_), None) => begin_unlock(&c, false),
    }
}

/// First device (or "Start fresh"): a new vault key and recovery key. The recovery key wraps the
/// vault key (argon2id), and the wrap goes to the cloud with the first write.
async fn begin_setup(c: &Arc<Ctx>, fresh: bool) {
    let made = tokio::task::spawn_blocking(|| -> Result<(VaultKey, RecoveryKey, KeyWrap), String> {
        let key = VaultKey::generate().map_err(|e| e.to_string())?;
        let rk = RecoveryKey::generate().map_err(|e| e.to_string())?;
        let wrap = KeyWrap::wrap(&key, &rk, kdf()).map_err(|e| e.to_string())?;
        Ok((key, rk, wrap))
    })
    .await
    .map_err(|e| e.to_string())
    .and_then(|r| r);
    match made {
        Ok((key, rk, wrap)) => {
            c.live.lock().unwrap_or_else(|e| e.into_inner()).pending = Some((key, wrap, fresh));
            set_vault(c, Vault::Setup(Setup::new(rk, fresh)));
        }
        Err(e) => c.handle.update(move |s: &mut AppState, _| s.notice = Some((format!("Couldn't set up encryption: {e}"), true))),
    }
}

/// argon2id cost: the real one, or a cheap one when tests ask for it.
fn kdf() -> KdfParams {
    if std::env::var("PENMAIL_TEST_KDF").is_ok_and(|v| v == "1") { KdfParams::TEST } else { KdfParams::DEFAULT }
}

/// "Continue" on the recovery key screen: keeps the key, writes the first vault.
pub fn finish_setup() {
    let Some(c) = ctx() else { return };
    let c2 = c.clone();
    c.rt.spawn(async move {
        let (pending, user) = {
            let mut live = c2.live.lock().unwrap_or_else(|e| e.into_inner());
            (live.pending.take(), live.user.clone())
        };
        let (Some((key, wrap, fresh)), Some(user)) = (pending, user) else { return };
        let res: Result<(), String> = async {
            let (c3, u3, k3) = (c2.clone(), user.clone(), key.clone());
            tokio::task::spawn_blocking(move || store_key(&c3, &u3, &k3)).await.map_err(|e| e.to_string())??;
            let wrap_b64 = b64(&wrap.to_bytes());
            // A fresh vault replaces whatever is there; otherwise the first write creates it.
            let c3 = c2.clone();
            let mut local = tokio::task::spawn_blocking(move || {
                let s = open_store(&c3)?;
                let mut l = if fresh { pm_vault::Local::default() } else { crate::vault::load_local(&s) };
                if fresh {
                    l.version = 0;
                }
                Some(l)
            })
            .await
            .ok()
            .flatten()
            .unwrap_or_default();
            if fresh {
                let current = c2.cloud.vault().await.map_err(|e| e.to_string())?.map(|v| v.version).unwrap_or(0);
                local.version = current;
                local.dirty = true;
            }
            round(&c2, &key, &user, &mut local, Some(&wrap_b64), fresh).await
        }
        .await;
        match res {
            Ok(()) => unlocked(&c2, key),
            Err(e) => {
                c2.live.lock().unwrap_or_else(|p| p.into_inner()).pending = Some((key, wrap, fresh));
                c2.handle.update(move |s: &mut AppState, _| {
                    if let Vault::Setup(st) = &mut s.vault {
                        st.busy = false;
                        st.error = Some(format!("Couldn't save your encrypted setup: {e}"));
                    }
                });
            }
        }
    });
}

fn begin_unlock(c: &Arc<Ctx>, reset_elsewhere: bool) {
    set_vault(c, Vault::Unlock(Box::new(Unlock::new(reset_elsewhere))));
    start_pairing(c.clone());
}

fn unlocked(c: &Arc<Ctx>, key: VaultKey) {
    c.live.lock().unwrap_or_else(|e| e.into_inner()).key = Some(key);
    set_vault(c, Vault::Ready);
    kick();
}

/// Unlock with the recovery key the person typed.
pub fn unlock_with_recovery(typed: String) {
    let Some(c) = ctx() else { return };
    let c2 = c.clone();
    c.rt.spawn(async move {
        let res: Result<VaultKey, String> = async {
            let rk = RecoveryKey::parse(&typed).map_err(|e| e.to_string())?;
            let v = c2.cloud.vault().await.map_err(|e| e.to_string())?.ok_or("There's no synced setup to unlock.")?;
            let wrap_b = pm_vault::unb64(
                v.key_wrap_b64.as_deref().ok_or("This setup has no recovery key. Approve this Mac from another device, or start fresh.")?,
            )
            .map_err(|e| e.to_string())?;
            let user = c2.live.lock().unwrap_or_else(|e| e.into_inner()).user.clone().unwrap_or_default();
            let blob = v.blob_b64.clone();
            tokio::task::spawn_blocking(move || -> Result<VaultKey, String> {
                let key = KeyWrap::from_bytes(&wrap_b).and_then(|w| w.unwrap_key(&rk)).map_err(|_| {
                    "That recovery key doesn't unlock this setup. Check each group, or approve from another device.".to_owned()
                })?;
                pm_vault::open_doc(&key, &user, &blob).map_err(|e| e.to_string())?;
                Ok(key)
            })
            .await
            .map_err(|e| e.to_string())?
        }
        .await;
        match res {
            Ok(key) => adopt(&c2, key).await,
            Err(e) => c2.handle.update(move |s: &mut AppState, _| {
                if let Vault::Unlock(u) = &mut s.vault {
                    u.busy = false;
                    u.error = Some(e);
                }
            }),
        }
    });
}

/// Keeps a key that unlocked the vault, clears any pairing slot, and syncs.
async fn adopt(c: &Arc<Ctx>, key: VaultKey) {
    let user = c.live.lock().unwrap_or_else(|e| e.into_inner()).user.clone().unwrap_or_default();
    let (c2, k2) = (c.clone(), key.clone());
    if let Err(e) = tokio::task::spawn_blocking(move || store_key(&c2, &user, &k2)).await.unwrap_or_else(|e| Err(e.to_string())) {
        c.handle.update(move |s: &mut AppState, _| {
            s.notice = Some((format!("Unlocked, but couldn't save the key in your Keychain: {e}"), true))
        });
    }
    let slot = c.live.lock().unwrap_or_else(|e| e.into_inner()).ephemeral.take();
    if let Some((id, _)) = slot {
        let _ = c.cloud.pairing_cancel(&id).await;
    }
    unlocked(c, key);
    c.handle
        .update(|s: &mut AppState, _| s.notice = Some(("Sync unlocked · your setup is arriving from your other devices".into(), false)));
}

/// New device: opens a pairing slot and waits for an unlocked Mac to answer, then shows the
/// code and waits for the approval.
fn start_pairing(c: Arc<Ctx>) {
    let c2 = c.clone();
    c.rt.spawn(async move {
        let set = |p: Pairing| {
            c2.handle.update(move |s: &mut AppState, _| {
                if let Vault::Unlock(u) = &mut s.vault {
                    u.pairing = p;
                }
            })
        };
        set(Pairing::Opening);
        let Ok(eph) = Ephemeral::generate() else { return };
        let name = crate::state::device_name();
        let id = match c2.cloud.pairing_open(&eph.commitment(), &name).await {
            Ok(id) => id,
            Err(e) => return set(Pairing::Failed(format!("Couldn't reach Pentelic: {e}"))),
        };
        let mine = eph.public();
        c2.live.lock().unwrap_or_else(|e| e.into_inner()).ephemeral = Some((id.clone(), eph));
        set(Pairing::Waiting);
        let mut shown = false;
        loop {
            tokio::time::sleep(Duration::from_secs(2)).await;
            // Unlocked another way (recovery key), or the screen went away.
            let still = c2.live.lock().unwrap_or_else(|e| e.into_inner()).ephemeral.as_ref().is_some_and(|(i, _)| i == &id);
            if !still {
                return;
            }
            let slot = match c2.cloud.pairing(&id).await {
                Ok(Some(p)) => p,
                Ok(None) => {
                    c2.live.lock().unwrap_or_else(|e| e.into_inner()).ephemeral = None;
                    return set(Pairing::Failed("The request expired. Try again to get a new code.".into()));
                }
                Err(_) => continue,
            };
            let Some(theirs) = key32(slot.responder_key.as_deref()) else { continue };
            if slot.state == PairingState::Responded && c2.cloud.pairing_reveal(&id, &mine).await.is_err() {
                continue;
            }
            if !shown {
                shown = true;
                set(Pairing::Code { code: code(&mine, &theirs), from: "your other Mac".into() });
            }
            if slot.state == PairingState::Approved {
                let sealed = slot.sealed.as_deref().and_then(|s| pm_vault::unb64(s).ok());
                let key = {
                    let live = c2.live.lock().unwrap_or_else(|e| e.into_inner());
                    match (&live.ephemeral, sealed) {
                        (Some((_, eph)), Some(sealed)) => eph.open_vault_key(&sealed, &theirs).ok(),
                        _ => None,
                    }
                };
                match key {
                    Some(k) => return adopt(&c2, k).await,
                    None => return set(Pairing::Failed("The approval didn't match this request. Try again.".into())),
                }
            }
        }
    });
}

/// "Try again" on the new device after a pairing failed or expired.
pub fn retry_pairing() {
    if let Some(c) = ctx() {
        start_pairing(c);
    }
}

/// "Start fresh": a new vault key and recovery key replace the old vault. Other Macs will ask to
/// unlock again with the new key.
pub fn start_fresh() {
    let Some(c) = ctx() else { return };
    let c2 = c.clone();
    c.rt.spawn(async move {
        let slot = c2.live.lock().unwrap_or_else(|e| e.into_inner()).ephemeral.take();
        if let Some((id, _)) = slot {
            let _ = c2.cloud.pairing_cancel(&id).await;
        }
        begin_setup(&c2, true).await;
    });
}

// ───────────────────────────── approving a new Mac ─────────────────────────────

/// Runs one pairing check against the cloud (approves waiting Macs if enabled).
pub(crate) async fn check_pairings_once(c: &Arc<Ctx>) {
    if !c.is_os_online() || c.activity.current() == crate::activity::Activity::Asleep {
        return;
    }
    let unlocked = c.live.lock().unwrap_or_else(|e| e.into_inner()).key.is_some();
    let busy = c.live.lock().unwrap_or_else(|e| e.into_inner()).approving.is_some();
    if !unlocked || busy || !approvals_on(c).await {
        return;
    }
    let Ok(slots) = c.cloud.pairings().await else { return };
    let Some(slot) = slots.into_iter().find(|p| p.state == PairingState::Waiting) else { return };
    let Ok(eph) = Ephemeral::generate() else { return };
    if c.cloud.pairing_respond(&slot.id, &eph.public()).await.is_err() {
        return;
    }
    let commitment = slot.commitment.clone().unwrap_or_default();
    c.live.lock().unwrap_or_else(|e| e.into_inner()).approving = Some((slot.id.clone(), eph, commitment));
    let (id, device) = (slot.id.clone(), slot.device_name.clone());
    c.handle.update(move |s: &mut AppState, _| s.approval = Some(Approval { id, device, code: None, busy: false }));
    follow_approval(c, &slot.id).await;
}

/// Fast 10 s pairing watcher: active ONLY while Settings -> Devices is open or a pairing/approval
/// is in progress (WP-2.4). Outside that window, pairing checks piggyback on the 120 s vault loop.
pub async fn watch_pairings(c: Arc<Ctx>) {
    loop {
        if !c.pairing_watch_active.load(Ordering::Acquire) {
            c.pairing_watch_notify.notified().await;
            continue;
        }
        check_pairings_once(&c).await;
        if !c.pairing_watch_active.load(Ordering::Acquire) {
            continue;
        }
        let _ = tokio::time::timeout(PAIRING_POLL, c.pairing_watch_notify.notified()).await;
    }
}

async fn approvals_on(c: &Arc<Ctx>) -> bool {
    let c2 = c.clone();
    tokio::task::spawn_blocking(move || open_store(&c2).and_then(|s| s.kv(crate::account::keys::APPROVE_DEVICES).ok().flatten()))
        .await
        .ok()
        .flatten()
        .is_none_or(|v| v != "false")
}

/// Waits for the new Mac to reveal its key, checks it against its commitment, and shows the code.
async fn follow_approval(c: &Arc<Ctx>, id: &str) {
    for _ in 0..150 {
        tokio::time::sleep(Duration::from_secs(2)).await;
        let still = c.live.lock().unwrap_or_else(|e| e.into_inner()).approving.as_ref().is_some_and(|(i, ..)| i == id);
        if !still {
            return;
        }
        let slot = match c.cloud.pairing(id).await {
            Ok(Some(p)) => p,
            Ok(None) => break,
            Err(_) => continue,
        };
        if slot.state != PairingState::Revealed {
            continue;
        }
        let Some(theirs) = key32(slot.initiator_key.as_deref()) else { continue };
        let shown = {
            let live = c.live.lock().unwrap_or_else(|e| e.into_inner());
            let Some((_, eph, commitment)) = &live.approving else { return };
            let committed = pm_vault::unb64(commitment).ok();
            if !committed.is_some_and(|cm| matches_commitment(&theirs, &cm)) { None } else { Some(code(&theirs, &eph.public())) }
        };
        match shown {
            Some(cd) => {
                c.handle.update(move |s: &mut AppState, _| {
                    if let Some(a) = &mut s.approval {
                        a.code = Some(cd);
                    }
                });
                return;
            }
            None => break,
        }
    }
    // Expired, cancelled or tampered with.
    c.live.lock().unwrap_or_else(|e| e.into_inner()).approving = None;
    c.handle.update(|s: &mut AppState, _| s.approval = None);
}

/// The person compared the codes and chose Approve (`true`) or Deny.
pub fn answer_approval(approve: bool) {
    let Some(c) = ctx() else { return };
    let c2 = c.clone();
    c.rt.spawn(async move {
        let taken = c2.live.lock().unwrap_or_else(|e| e.into_inner()).approving.take();
        let Some((id, eph, _)) = taken else { return };
        let mut note = None;
        if approve {
            let slot = c2.cloud.pairing(&id).await.ok().flatten();
            let sealed = {
                let live = c2.live.lock().unwrap_or_else(|e| e.into_inner());
                match (&live.key, slot.as_ref().and_then(|p| key32(p.initiator_key.as_deref()))) {
                    (Some(k), Some(theirs)) => eph.seal_vault_key(k, &theirs).ok(),
                    _ => None,
                }
            };
            note = Some(match sealed {
                Some(s) if c2.cloud.pairing_approve(&id, &s).await.is_ok() => ("Approved · the new Mac is unlocking".to_owned(), false),
                _ => ("Couldn't approve that Mac. Ask it to try again.".to_owned(), true),
            });
        } else {
            let _ = c2.cloud.pairing_cancel(&id).await;
        }
        c2.handle.update(move |s: &mut AppState, _| {
            s.approval = None;
            if note.is_some() {
                s.notice = note;
            }
        });
    });
}

// ───────────────────────────── the sync loop ─────────────────────────────

/// Asks for a sync soon (debounced). Call after any change the vault carries.
pub fn kick() {
    if let Some(c) = ctx() {
        c.vault_kick.notify_one();
    }
}

/// Syncs on launch, `DEBOUNCE` after each change, and every `PERIODIC` (also piggybacking the
/// background pairing check when Settings -> Devices is closed).
pub async fn sync_loop(c: Arc<Ctx>) {
    loop {
        let periodic = tokio::time::timeout(PERIODIC, c.vault_kick.notified()).await.is_err();
        if !periodic {
            // Let a burst of changes settle.
            loop {
                if tokio::time::timeout(DEBOUNCE, c.vault_kick.notified()).await.is_err() {
                    break;
                }
            }
        }
        if c.activity.current() == crate::activity::Activity::Asleep {
            continue;
        }
        let (key, user) = {
            let live = c.live.lock().unwrap_or_else(|e| e.into_inner());
            (live.key.clone(), live.user.clone())
        };
        let (Some(key), Some(user)) = (key, user) else { continue };
        let c2 = c.clone();
        let mut local = match tokio::task::spawn_blocking(move || open_store(&c2).map(|s| crate::vault::load_local(&s))).await {
            Ok(Some(l)) => l,
            _ => continue,
        };
        match round(&c, &key, &user, &mut local, None, false).await {
            Ok(()) => {}
            Err(e) if e.contains("decrypt") || e.contains("wrong key") => {
                // Another Mac started fresh.
                c.live.lock().unwrap_or_else(|p| p.into_inner()).key = None;
                begin_unlock(&c, true);
            }
            Err(_) => {}
        }
        if periodic && !c.pairing_watch_active.load(Ordering::Acquire) {
            check_pairings_once(&c).await;
        }
    }
}

/// One sync: records this Mac's changes, syncs with the cloud (merging on 409), applies what
/// came from other Macs, and saves this Mac's side.
async fn round(
    c: &Arc<Ctx>,
    key: &VaultKey,
    user: &str,
    local: &mut pm_vault::Local,
    wrap: Option<&str>,
    fresh: bool,
) -> Result<(), String> {
    let now_ms = (crate::compose::now().max(0) as u64) * 1000;
    let c2 = c.clone();
    let mut l2 = local.clone();
    let (recorded, node) = tokio::task::spawn_blocking(move || -> Option<(pm_vault::Local, String)> {
        let s = open_store(&c2)?;
        let node = crate::vault::node(&s);
        let mut clock = Clock::new(node.clone());
        if let Some(t) = l2.doc.max_hlc() {
            clock.observe(t);
        }
        if crate::vault::record_local(&s, &mut l2.doc, &mut clock, now_ms).ok()? {
            l2.dirty = true;
        }
        l2.doc.compact(now_ms.saturating_sub(TOMBSTONE_MS));
        let _ = crate::vault::save_local(&s, &l2);
        Some((l2, node))
    })
    .await
    .map_err(|e| e.to_string())?
    .ok_or("couldn't open the local store")?;
    *local = recorded;
    let before = local.doc.clone();
    let mut clock = Clock::new(node);
    if let Some(t) = local.doc.max_hlc() {
        clock.observe(t);
    }
    if fresh {
        // The old vault was under another key: ours replaces it, merging nothing.
        let blob = pm_vault::seal_doc(key, user, &local.doc).map_err(|e| e.to_string())?;
        let v = c.cloud.put_vault(local.version, &blob, wrap).await.map_err(|e| e.to_string())?;
        local.version = v;
        local.dirty = false;
    } else {
        pm_vault::sync(&Cloud(&c.cloud), local, &mut clock, key, user, wrap).await.map_err(|e| e.to_string())?;
    }
    let (c2, after, l3) = (c.clone(), local.doc.clone(), local.clone());
    #[derive(Default)]
    struct RemoteApply {
        applied: crate::vault::Applied,
        loaded_prefs: Option<(crate::settings::Prefs, crate::keys::Keymap)>,
        spawn_shared: Vec<pm_core::Account>,
    }
    let RemoteApply { applied, loaded_prefs, spawn_shared } = tokio::task::spawn_blocking(move || -> Option<RemoteApply> {
        let s = open_store(&c2)?;
        let applied = crate::vault::apply_remote(&s, &before, &after, crate::compose::now()).ok()?;
        let _ = crate::vault::save_local(&s, &l3);
        let loaded_prefs = (applied.changes > 0).then(|| crate::worker::load_prefs(&s));
        let mut spawn_shared = Vec::new();
        if !applied.shared_added.is_empty() {
            let all = s.accounts().unwrap_or_default();
            for sid in &applied.shared_added {
                if let Some(child) = all.iter().find(|x| &x.id == sid)
                    && crate::worker::has_credentials(&c2, child, &all)
                {
                    spawn_shared.push(child.clone());
                }
            }
        }
        Some(RemoteApply { applied, loaded_prefs, spawn_shared })
    })
    .await
    .ok()
    .flatten()
    .unwrap_or_default();
    if applied.changes > 0 {
        c.notify_write();
    }
    for child in spawn_shared {
        crate::worker::spawn_account(c, child, crate::state::SyncReason::Initial);
    }
    c.handle.update(move |s: &mut AppState, _| s.vault_synced(applied, loaded_prefs));
    Ok(())
}

/// Sign-out: forgets the live key and this account's sync state on this Mac.
pub fn forget(c: &Ctx) {
    let mut live = c.live.lock().unwrap_or_else(|e| e.into_inner());
    *live = Live::default();
}
