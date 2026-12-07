//! Sync activity model, cadence table, and macOS power/battery probes.
//!
//! The UI pushes window focus and `PowerEvent` transitions into the worker, which computes a
//! single [`Activity`] state and broadcasts it over a `tokio::sync::watch` channel. All
//! providers share [`interval`] for their tiered polling cadences.

use std::collections::hash_map::RandomState;
use std::hash::BuildHasher;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use pm_core::ProviderKind;
use rune::PowerEvent;

/// Current user/power activity state driving sync cadences across every account.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Activity {
    /// Main window is key and the user session is active.
    Key,
    /// App is inactive or main window is not key while the display is awake.
    Background { battery: bool },
    /// macOS Low Power Mode is enabled or thermal state is serious/critical.
    LowPower,
    /// System is asleep (`WillSleep` until a user-initiated wake).
    Asleep,
    /// Screen is locked (display asleep).
    Locked,
}

/// Scope of a sync pass or periodic cadence tier.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SyncScope {
    /// Inbox delta only (fast tier, focus kick, push/doorbell ring).
    InboxOnly,
    /// All synced folders (or non-inbox folders on the slow polling tier).
    AllSynced,
    /// Folder discovery (`list_mailboxes`) plus all synced folders (hourly, ⌘R, unknown folder).
    WithFolderList,
}

/// Snapshot of system power source, Low Power Mode, and thermal state.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PowerSnapshot {
    pub on_battery: bool,
    pub low_power: bool,
    pub thermal_serious: bool,
}

/// Abstracts OS battery and Low Power Mode queries so tests can inject deterministic values.
pub trait PowerProbe: Send + Sync + std::fmt::Debug {
    fn snapshot(&self) -> PowerSnapshot;
}

/// Production power probe reading IOKit power source and `NSProcessInfo` on macOS.
#[derive(Debug, Default)]
pub struct SystemPowerProbe;

impl PowerProbe for SystemPowerProbe {
    fn snapshot(&self) -> PowerSnapshot {
        let mut snap = {
            #[cfg(target_os = "macos")]
            {
                mac::read_power_snapshot()
            }
            #[cfg(not(target_os = "macos"))]
            {
                PowerSnapshot::default()
            }
        };
        if let Ok(v) = std::env::var("PENMAIL_LOW_POWER_MODE") {
            snap.low_power = v == "1" || v.eq_ignore_ascii_case("true");
        }
        snap
    }
}

/// Pure policy helper: background body prefetch runs on any active network except while asleep or
/// in Low Power Mode (which also covers serious/critical thermal state).
pub const fn prefetch_allowed(online: bool, activity: Activity) -> bool {
    online && !matches!(activity, Activity::Asleep | Activity::LowPower)
}

/// Pure cadence table (§6.1 of `instant/DESIGN.md`).
///
/// - `Asleep`: `None` across every provider and scope (no timers while asleep).
/// - `WithFolderList`: hourly (3600 s) whenever awake.
/// - `AllSynced` (slow tier / non-inbox folders): 5 min key, 15 min background AC,
///   30 min battery or locked, 60 min Low Power Mode.
/// - `InboxOnly`:
///   - IMAP with active push (IDLE): `None` (IDLE pushes inbox; slow tier acts as safety poll).
///   - Graph with active push (doorbell): 120 s key, 15 min background AC/battery/locked,
///     30 min Low Power Mode.
///   - Providers without push (Graph without doorbell, Resend, Gmail, IMAP fallback):
///     10 s key, 60 s background AC, 120 s battery or locked, 300 s Low Power Mode.
pub const fn interval(provider: ProviderKind, has_push: bool, activity: Activity, scope: SyncScope) -> Option<Duration> {
    if matches!(activity, Activity::Asleep) {
        return None;
    }
    match scope {
        SyncScope::WithFolderList => Some(Duration::from_secs(3600)),
        SyncScope::AllSynced => Some(match activity {
            Activity::Key => Duration::from_secs(300),
            Activity::Background { battery: false } => Duration::from_secs(900),
            Activity::Background { battery: true } | Activity::Locked => Duration::from_secs(1800),
            Activity::LowPower => Duration::from_secs(3600),
            Activity::Asleep => unreachable!(),
        }),
        SyncScope::InboxOnly => match (provider, has_push) {
            (ProviderKind::Imap, true) => None,
            (ProviderKind::Graph, true) => Some(match activity {
                Activity::Key => Duration::from_secs(120),
                Activity::Background { .. } | Activity::Locked => Duration::from_secs(900),
                Activity::LowPower => Duration::from_secs(1800),
                Activity::Asleep => unreachable!(),
            }),
            _ => Some(match activity {
                Activity::Key => Duration::from_secs(10),
                Activity::Background { battery: false } => Duration::from_secs(60),
                Activity::Background { battery: true } | Activity::Locked => Duration::from_secs(120),
                Activity::LowPower => Duration::from_secs(300),
                Activity::Asleep => unreachable!(),
            }),
        },
    }
}

/// Applies symmetric ±10 % jitter to `base`, mapping `unit_random` in `[0.0, 1.0]` to `[0.9, 1.1]`.
pub fn apply_jitter(base: Duration, unit_random: f64) -> Duration {
    let u = unit_random.clamp(0.0, 1.0);
    let factor = 0.9 + 0.2 * u;
    Duration::from_secs_f64((base.as_secs_f64() * factor).max(0.001))
}

/// Returns `base` with ±10 % random jitter to keep clients from synchronising.
pub fn jittered(base: Duration) -> Duration {
    static COUNTER: AtomicU64 = AtomicU64::new(1);
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    let h = RandomState::new().hash_one(n);
    let unit = (h as f64) / (u64::MAX as f64);
    apply_jitter(base, unit)
}

/// Stateful reducer combining window focus, power/session events, and system power snapshots
/// into the active [`Activity`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ActivityTracker {
    focused: bool,
    asleep: bool,
    locked: bool,
    session_inactive: bool,
    power: PowerSnapshot,
}

impl Default for ActivityTracker {
    fn default() -> Self {
        Self::new(true, PowerSnapshot::default())
    }
}

impl ActivityTracker {
    pub const fn new(focused: bool, power: PowerSnapshot) -> Self {
        Self { focused, asleep: false, locked: false, session_inactive: false, power }
    }

    pub fn set_focus(&mut self, focused: bool, power: PowerSnapshot) -> Activity {
        self.focused = focused;
        self.power = power;
        self.current()
    }

    pub fn set_power_snapshot(&mut self, power: PowerSnapshot) -> Activity {
        self.power = power;
        self.current()
    }

    /// Applies a `PowerEvent` and returns `(new_activity, should_wake_kick)`.
    ///
    /// Dark wakes (`DidWake { user: false }`) keep the tracker in `Asleep` and do not kick push
    /// channels so Power Nap does not churn timers or sockets while the display stays off.
    pub fn apply_power_event(&mut self, event: PowerEvent, power: PowerSnapshot) -> (Activity, bool) {
        self.power = power;
        let wake_kick = match event {
            PowerEvent::WillSleep => {
                self.asleep = true;
                false
            }
            PowerEvent::DidWake { user: true } => {
                self.asleep = false;
                true
            }
            PowerEvent::DidWake { user: false } => false,
            PowerEvent::ScreenLocked => {
                self.locked = true;
                false
            }
            PowerEvent::ScreenUnlocked => {
                self.locked = false;
                self.asleep = false;
                true
            }
            PowerEvent::SessionInactive => {
                self.session_inactive = true;
                false
            }
            PowerEvent::SessionActive => {
                self.session_inactive = false;
                self.asleep = false;
                true
            }
            _ => false,
        };
        (self.current(), wake_kick)
    }

    pub const fn current(&self) -> Activity {
        if self.asleep {
            Activity::Asleep
        } else if self.power.low_power || self.power.thermal_serious {
            Activity::LowPower
        } else if self.locked {
            Activity::Locked
        } else if self.focused && !self.session_inactive {
            Activity::Key
        } else {
            Activity::Background { battery: self.power.on_battery }
        }
    }
}

/// macOS notification observer for `NSProcessInfoPowerStateDidChangeNotification` and
/// `NSProcessInfoThermalStateDidChangeNotification`. Drops cleanly when cancelled.
pub struct PowerStateObserver {
    #[cfg(target_os = "macos")]
    _inner: Option<mac::NotificationGuard>,
}

impl std::fmt::Debug for PowerStateObserver {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PowerStateObserver").finish_non_exhaustive()
    }
}

impl PowerStateObserver {
    /// Registers OS power/thermal change callbacks that invoke `on_change`.
    pub fn start(on_change: impl Fn() + Send + Sync + 'static) -> Self {
        #[cfg(target_os = "macos")]
        {
            Self { _inner: mac::NotificationGuard::start(on_change) }
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = on_change;
            Self {}
        }
    }
}

#[cfg(target_os = "macos")]
#[allow(unsafe_code)]
mod mac {
    use std::ffi::{CStr, c_char, c_void};
    use std::sync::Arc;

    use objc2::msg_send;
    use objc2::rc::Retained;
    use objc2::runtime::{AnyClass, AnyObject};
    use objc2_foundation::{NSObjectProtocol, NSProcessInfo, NSProcessInfoThermalState, NSString};

    use super::PowerSnapshot;

    const CF_STRING_ENCODING_UTF8: u32 = 0x0800_0100;

    #[link(name = "IOKit", kind = "framework")]
    unsafe extern "C" {
        fn IOPSCopyPowerSourcesInfo() -> *const c_void;
        fn IOPSGetProvidingPowerSourceType(snapshot: *const c_void) -> *const c_void;
    }

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        fn CFStringGetCString(the_string: *const c_void, buffer: *mut c_char, buffer_size: isize, encoding: u32) -> u8;
        fn CFRelease(cf: *const c_void);
    }

    fn is_on_battery() -> bool {
        // SAFETY: `IOPSCopyPowerSourcesInfo` returns a retained CFTypeRef or NULL.
        let snapshot = unsafe { IOPSCopyPowerSourcesInfo() };
        if snapshot.is_null() {
            return false;
        }
        // SAFETY: `snapshot` is non-null; `IOPSGetProvidingPowerSourceType` follows the Get Rule
        // (borrows a CFStringRef valid while `snapshot` is alive; must NOT be released).
        let source = unsafe { IOPSGetProvidingPowerSourceType(snapshot) };
        let on_battery = if !source.is_null() {
            let mut buf = [0 as c_char; 64];
            // SAFETY: `source` is a valid CFStringRef and `buf` has length 64.
            let ok = unsafe { CFStringGetCString(source, buf.as_mut_ptr(), buf.len() as isize, CF_STRING_ENCODING_UTF8) };
            if ok != 0 {
                // SAFETY: `CFStringGetCString` guarantees a NUL-terminated UTF-8 C string on success.
                unsafe { CStr::from_ptr(buf.as_ptr()) }.to_str().is_ok_and(|s| s == "Battery Power")
            } else {
                false
            }
        } else {
            false
        };
        // SAFETY: `snapshot` is retained by us and released once here.
        unsafe { CFRelease(snapshot) };
        on_battery
    }

    pub(super) fn read_power_snapshot() -> PowerSnapshot {
        let info = NSProcessInfo::processInfo();
        let low_power = info.respondsToSelector(objc2::sel!(isLowPowerModeEnabled)) && info.isLowPowerModeEnabled();
        let thermal_serious = info.respondsToSelector(objc2::sel!(thermalState))
            && matches!(info.thermalState(), NSProcessInfoThermalState::Serious | NSProcessInfoThermalState::Critical);
        PowerSnapshot { on_battery: is_on_battery(), low_power, thermal_serious }
    }

    pub(super) struct NotificationGuard {
        center: Retained<AnyObject>,
        tokens: Vec<Retained<AnyObject>>,
    }

    // SAFETY: `NSNotificationCenter` and opaque observer tokens are thread-safe Foundation objects.
    unsafe impl Send for NotificationGuard {}
    unsafe impl Sync for NotificationGuard {}

    impl NotificationGuard {
        pub(super) fn start(on_change: impl Fn() + Send + Sync + 'static) -> Option<Self> {
            let cls = AnyClass::get(c"NSNotificationCenter")?;
            // SAFETY: `NSNotificationCenter.defaultCenter` is a thread-safe Foundation singleton.
            let center: Option<Retained<AnyObject>> = unsafe { msg_send![cls, defaultCenter] };
            let center = center?;
            let cb = Arc::new(on_change);
            let mut tokens = Vec::new();
            for name in ["NSProcessInfoPowerStateDidChangeNotification", "NSProcessInfoThermalStateDidChangeNotification"] {
                let cb = cb.clone();
                let block = block2::RcBlock::new(move |_: *mut AnyObject| {
                    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| cb()));
                });
                let ns_name = NSString::from_str(name);
                // SAFETY: `center` is a live `NSNotificationCenter`; `addObserverForName:object:queue:usingBlock:`
                // copies `block` and returns a retained observer token removed in `Drop`.
                let token: Option<Retained<AnyObject>> = unsafe {
                    msg_send![
                        &*center,
                        addObserverForName: &*ns_name,
                        object: std::ptr::null::<AnyObject>(),
                        queue: std::ptr::null::<AnyObject>(),
                        usingBlock: &*block
                    ]
                };
                if let Some(t) = token {
                    tokens.push(t);
                }
            }
            if tokens.is_empty() { None } else { Some(Self { center, tokens }) }
        }
    }

    impl Drop for NotificationGuard {
        fn drop(&mut self) {
            for token in self.tokens.drain(..) {
                // SAFETY: each `token` was returned by `self.center`'s `addObserverForName:...`.
                unsafe {
                    let _: () = msg_send![&*self.center, removeObserver: &*token];
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interval_matches_section_6_1_table_for_every_cell() {
        use Activity as A;
        use ProviderKind as P;
        use SyncScope as S;

        let sec = |s: u64| Some(Duration::from_secs(s));
        let min = |m: u64| Some(Duration::from_secs(m * 60));

        let all_providers = [P::Graph, P::Imap, P::Resend, P::Gmail];
        let all_states = [A::Key, A::Background { battery: false }, A::Background { battery: true }, A::LowPower, A::Asleep, A::Locked];
        let all_scopes = [S::InboxOnly, S::AllSynced, S::WithFolderList];

        for provider in all_providers {
            for has_push in [false, true] {
                for state in all_states {
                    for scope in all_scopes {
                        let got = interval(provider, has_push, state, scope);
                        let expected = match (state, scope) {
                            (A::Asleep, _) => None,
                            (_, S::WithFolderList) => min(60),
                            (A::Key, S::AllSynced) => min(5),
                            (A::Background { battery: false }, S::AllSynced) => min(15),
                            (A::Background { battery: true } | A::Locked, S::AllSynced) => min(30),
                            (A::LowPower, S::AllSynced) => min(60),
                            (_, S::InboxOnly) => match (provider, has_push, state) {
                                (P::Imap, true, _) => None,
                                (P::Graph, true, A::Key) => sec(120),
                                (P::Graph, true, A::Background { .. } | A::Locked) => min(15),
                                (P::Graph, true, A::LowPower) => min(30),
                                (_, _, A::Key) => sec(10),
                                (_, _, A::Background { battery: false }) => sec(60),
                                (_, _, A::Background { battery: true } | A::Locked) => sec(120),
                                (_, _, A::LowPower) => sec(300),
                                (_, _, A::Asleep) => None,
                            },
                        };
                        assert_eq!(got, expected, "mismatch for provider={provider:?} has_push={has_push} state={state:?} scope={scope:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn jitter_stays_within_plus_minus_ten_percent() {
        let base = Duration::from_secs(10);
        assert_eq!(apply_jitter(base, 0.0), Duration::from_secs(9));
        assert_eq!(apply_jitter(base, 0.5), Duration::from_secs(10));
        assert_eq!(apply_jitter(base, 1.0), Duration::from_secs(11));
        for _ in 0..100 {
            let j = jittered(base);
            assert!(j >= Duration::from_secs(9) && j <= Duration::from_secs(11), "out of bounds: {j:?}");
        }
    }

    #[test]
    fn tracker_handles_focus_battery_lpm_sleep_wake_and_lock() {
        let ac = PowerSnapshot { on_battery: false, low_power: false, thermal_serious: false };
        let bat = PowerSnapshot { on_battery: true, low_power: false, thermal_serious: false };
        let lpm = PowerSnapshot { on_battery: true, low_power: true, thermal_serious: false };
        let hot = PowerSnapshot { on_battery: false, low_power: false, thermal_serious: true };

        let mut t = ActivityTracker::new(true, ac);
        assert_eq!(t.current(), Activity::Key);
        assert_eq!(t.set_focus(false, ac), Activity::Background { battery: false });
        assert_eq!(t.set_power_snapshot(bat), Activity::Background { battery: true });
        assert_eq!(t.set_power_snapshot(lpm), Activity::LowPower);
        assert_eq!(t.set_focus(true, hot), Activity::LowPower);
        assert_eq!(t.set_power_snapshot(ac), Activity::Key);

        assert_eq!(t.apply_power_event(PowerEvent::ScreenLocked, ac), (Activity::Locked, false));
        assert_eq!(t.apply_power_event(PowerEvent::ScreenUnlocked, ac), (Activity::Key, true));

        assert_eq!(t.apply_power_event(PowerEvent::WillSleep, ac), (Activity::Asleep, false));
        // Dark wake stays asleep and does not kick push channels.
        assert_eq!(t.apply_power_event(PowerEvent::DidWake { user: false }, ac), (Activity::Asleep, false));
        // User wake resumes and kicks.
        assert_eq!(t.apply_power_event(PowerEvent::DidWake { user: true }, ac), (Activity::Key, true));

        assert_eq!(t.apply_power_event(PowerEvent::SessionInactive, ac), (Activity::Background { battery: false }, false));
        assert_eq!(t.apply_power_event(PowerEvent::SessionActive, ac), (Activity::Key, true));
    }

    #[test]
    fn prefetch_policy_blocks_offline_asleep_and_low_power() {
        assert!(prefetch_allowed(true, Activity::Key));
        assert!(prefetch_allowed(true, Activity::Background { battery: false }));
        assert!(prefetch_allowed(true, Activity::Background { battery: true }));
        assert!(prefetch_allowed(true, Activity::Locked));
        assert!(!prefetch_allowed(true, Activity::LowPower));
        assert!(!prefetch_allowed(true, Activity::Asleep));
        assert!(!prefetch_allowed(false, Activity::Key));
        assert!(!prefetch_allowed(false, Activity::Background { battery: false }));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn system_power_probe_reads_without_panicking() {
        let snap = SystemPowerProbe.snapshot();
        // Smoke-check IOKit + NSProcessInfo FFI and observer registration/drop.
        let _ = snap.on_battery || snap.low_power || snap.thermal_serious;
        let obs = PowerStateObserver::start(|| {});
        drop(obs);
    }
}
