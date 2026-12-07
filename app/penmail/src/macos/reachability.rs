//! Native macOS network reachability via `Network.framework` (`NWPathMonitor`).
//!
//! Replaces `scutil -r` polling with event-driven OS path monitoring. Only `nw_path_status_satisfied`
//! counts as online; per-account provider errors never flip the global online flag.

use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use tokio::sync::mpsc;

/// Raw `nw_path_status_t` constants from Apple's `<Network/path.h>`.
pub const NW_PATH_STATUS_INVALID: i32 = 0;
pub const NW_PATH_STATUS_SATISFIED: i32 = 1;
pub const NW_PATH_STATUS_UNSATISFIED: i32 = 2;
pub const NW_PATH_STATUS_SATISFIABLE: i32 = 3;

/// High-level OS network path state reported by `NWPathMonitor`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PathStatus {
    Invalid,
    Satisfied,
    Unsatisfied,
    Satisfiable,
}

impl PathStatus {
    /// True only when the OS reports a currently usable route (`nw_path_status_satisfied`).
    pub const fn is_online(self) -> bool {
        matches!(self, Self::Satisfied)
    }
}

/// Converts a raw `nw_path_status_t` integer into [`PathStatus`].
pub const fn parse_path_status(raw: i32) -> PathStatus {
    match raw {
        NW_PATH_STATUS_INVALID => PathStatus::Invalid,
        NW_PATH_STATUS_SATISFIED => PathStatus::Satisfied,
        NW_PATH_STATUS_UNSATISFIED => PathStatus::Unsatisfied,
        NW_PATH_STATUS_SATISFIABLE => PathStatus::Satisfiable,
        _ => PathStatus::Invalid,
    }
}

/// Snapshot of OS network path status plus an interface-set fingerprint.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PathSnapshot {
    pub status: PathStatus,
    pub interface_fingerprint: u64,
}

/// Reachability events delivered by [`PathMonitor`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PathEvent {
    /// Path status update (`Satisfied` means online).
    Status(PathStatus),
    /// Path stayed `Satisfied`, but its active interface set changed (e.g. Wi-Fi to Ethernet or VPN).
    PathChanged,
}

impl PathEvent {
    /// True when the event represents a currently satisfied route.
    pub const fn is_online(self) -> bool {
        matches!(self, Self::Status(PathStatus::Satisfied) | Self::PathChanged)
    }
}

/// Classifies a transition from `prev` to `next` into a [`PathEvent`].
///
/// Emits [`PathEvent::PathChanged`] when the path remains `Satisfied` across a change in its
/// interface set (so long-lived push sockets bound to the old interface reconnect at once).
pub const fn classify_path_transition(prev: Option<PathSnapshot>, next: PathSnapshot) -> PathEvent {
    match prev {
        Some(p) if p.status.is_online() && next.status.is_online() && p.interface_fingerprint != next.interface_fingerprint => {
            PathEvent::PathChanged
        }
        _ => PathEvent::Status(next.status),
    }
}

/// Live OS reachability monitor. Dropping cancels and releases the underlying `NWPathMonitor`.
pub struct PathMonitor {
    online: Arc<AtomicBool>,
    #[cfg(target_os = "macos")]
    _inner: Option<mac::NativeMonitor>,
}

impl fmt::Debug for PathMonitor {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PathMonitor").field("online", &self.online.load(Ordering::Acquire)).finish_non_exhaustive()
    }
}

impl PathMonitor {
    /// Starts observing OS network path changes, updating `shared_online` on every callback and
    /// emitting each [`PathEvent`] on the returned channel.
    pub fn start(shared_online: Arc<AtomicBool>) -> (Self, mpsc::UnboundedReceiver<PathEvent>) {
        let (tx, rx) = mpsc::unbounded_channel();
        #[cfg(target_os = "macos")]
        {
            let _inner = mac::NativeMonitor::start(shared_online.clone(), tx);
            (Self { online: shared_online, _inner }, rx)
        }
        #[cfg(not(target_os = "macos"))]
        {
            shared_online.store(true, Ordering::Release);
            let _ = tx.send(PathEvent::Status(PathStatus::Satisfied));
            (Self { online: shared_online }, rx)
        }
    }

    /// Most recent reachability value reported by the OS.
    pub fn is_online(&self) -> bool {
        self.online.load(Ordering::Acquire)
    }
}

#[cfg(target_os = "macos")]
#[allow(unsafe_code)]
mod mac {
    use std::ffi::{c_char, c_void};
    use std::ptr;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};

    use block2::{Block, RcBlock};
    use tokio::sync::mpsc;

    use super::{PathEvent, PathSnapshot, PathStatus, classify_path_transition, parse_path_status};

    #[link(name = "Network", kind = "framework")]
    unsafe extern "C" {
        fn nw_path_monitor_create() -> *mut c_void;
        fn nw_path_monitor_set_update_handler(monitor: *mut c_void, handler: *const Block<dyn Fn(*mut c_void)>);
        fn nw_path_monitor_set_queue(monitor: *mut c_void, queue: *mut c_void);
        fn nw_path_monitor_start(monitor: *mut c_void);
        fn nw_path_monitor_cancel(monitor: *mut c_void);
        fn nw_path_get_status(path: *mut c_void) -> i32;
        fn nw_path_uses_interface_type(path: *mut c_void, interface_type: i32) -> bool;
        fn nw_path_enumerate_interfaces(path: *mut c_void, enumerate_block: *const Block<dyn Fn(*mut c_void) -> u8>);
        fn nw_interface_get_index(interface: *mut c_void) -> u32;
        fn nw_interface_get_type(interface: *mut c_void) -> i32;
        fn nw_release(obj: *mut c_void);
    }

    unsafe extern "C" {
        fn dispatch_queue_create(label: *const c_char, attr: *const c_void) -> *mut c_void;
        fn dispatch_release(obj: *mut c_void);
    }

    fn interface_fingerprint(path: *mut c_void) -> u64 {
        let mut mask: u64 = 0;
        for t in 0..=4 {
            // SAFETY: `path` is a valid non-null `nw_path_t` passed by Network.framework.
            if unsafe { nw_path_uses_interface_type(path, t) } {
                mask |= 1u64 << (t as u32);
            }
        }
        let entries: Arc<Mutex<Vec<(u32, i32)>>> = Arc::new(Mutex::new(Vec::new()));
        let entries_cb = entries.clone();
        let block = RcBlock::new(move |iface: *mut c_void| -> u8 {
            if !iface.is_null() {
                // SAFETY: `iface` is a valid `nw_interface_t` provided during enumeration.
                let idx = unsafe { nw_interface_get_index(iface) };
                let kind = unsafe { nw_interface_get_type(iface) };
                if let Ok(mut list) = entries_cb.lock() {
                    list.push((idx, kind));
                }
            }
            1
        });
        // SAFETY: `nw_path_enumerate_interfaces` takes a `NW_NOESCAPE` block and invokes it synchronously.
        unsafe { nw_path_enumerate_interfaces(path, &*block) };
        let mut list = entries.lock().map(|g| g.clone()).unwrap_or_default();
        list.sort_unstable();
        let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
        let mix = |h: &mut u64, v: u64| {
            *h ^= v;
            *h = h.wrapping_mul(0x0000_0100_0000_01b3);
        };
        mix(&mut hash, mask);
        for (idx, kind) in list {
            mix(&mut hash, (u64::from(idx) << 32) | (kind as u32 as u64));
        }
        hash
    }

    pub(super) struct NativeMonitor {
        monitor: *mut c_void,
        queue: *mut c_void,
        _handler: RcBlock<dyn Fn(*mut c_void)>,
    }

    // SAFETY: `nw_path_monitor_t` and serial `dispatch_queue_t` are thread-safe Apple OS objects.
    // The raw pointers are owned exclusively by `NativeMonitor` and cancelled/released once on Drop.
    unsafe impl Send for NativeMonitor {}
    unsafe impl Sync for NativeMonitor {}

    impl NativeMonitor {
        pub(super) fn start(online: Arc<AtomicBool>, tx: mpsc::UnboundedSender<PathEvent>) -> Option<Self> {
            // SAFETY: `nw_path_monitor_create` takes no arguments and returns a retained monitor or NULL.
            let monitor = unsafe { nw_path_monitor_create() };
            if monitor.is_null() {
                return None;
            }
            // SAFETY: static NUL-terminated label with NULL attr creates a retained serial queue.
            let queue = unsafe { dispatch_queue_create(c"ai.pentelic.penmail.reachability".as_ptr(), ptr::null()) };
            if queue.is_null() {
                // SAFETY: `monitor` is non-null and retained by us.
                unsafe { nw_release(monitor) };
                return None;
            }
            let prev: Mutex<Option<PathSnapshot>> = Mutex::new(None);
            let handler = RcBlock::new(move |path: *mut c_void| {
                let snapshot = if path.is_null() {
                    PathSnapshot { status: PathStatus::Invalid, interface_fingerprint: 0 }
                } else {
                    // SAFETY: `path` is a valid non-null `nw_path_t` passed by Network.framework.
                    let status = parse_path_status(unsafe { nw_path_get_status(path) });
                    let fp = if status.is_online() { interface_fingerprint(path) } else { 0 };
                    PathSnapshot { status, interface_fingerprint: fp }
                };
                online.store(snapshot.status.is_online(), Ordering::Release);
                let event = {
                    let mut guard = prev.lock().unwrap_or_else(|e| e.into_inner());
                    let ev = classify_path_transition(*guard, snapshot);
                    *guard = Some(snapshot);
                    ev
                };
                let _ = tx.send(event);
            });
            // SAFETY: `monitor` and `queue` are valid; `nw_path_monitor_set_update_handler` copies
            // the block before returning; `set_queue` is called before `start`.
            unsafe {
                nw_path_monitor_set_update_handler(monitor, &*handler);
                nw_path_monitor_set_queue(monitor, queue);
                nw_path_monitor_start(monitor);
            }
            Some(Self { monitor, queue, _handler: handler })
        }
    }

    impl Drop for NativeMonitor {
        fn drop(&mut self) {
            // SAFETY: `monitor` and `queue` are valid retained handles owned exclusively by `self`.
            unsafe {
                nw_path_monitor_cancel(self.monitor);
                nw_release(self.monitor);
                dispatch_release(self.queue);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn path_status_only_treats_satisfied_as_online() {
        assert_eq!(parse_path_status(NW_PATH_STATUS_SATISFIED), PathStatus::Satisfied);
        assert!(PathStatus::Satisfied.is_online());

        assert_eq!(parse_path_status(NW_PATH_STATUS_UNSATISFIED), PathStatus::Unsatisfied);
        assert!(!PathStatus::Unsatisfied.is_online());

        assert_eq!(parse_path_status(NW_PATH_STATUS_SATISFIABLE), PathStatus::Satisfiable);
        assert!(!PathStatus::Satisfiable.is_online());

        assert_eq!(parse_path_status(NW_PATH_STATUS_INVALID), PathStatus::Invalid);
        assert!(!PathStatus::Invalid.is_online());
        assert_eq!(parse_path_status(99), PathStatus::Invalid);
    }

    #[test]
    fn path_changed_emitted_only_when_interface_set_changes_while_online() {
        let wifi = PathSnapshot { status: PathStatus::Satisfied, interface_fingerprint: 11 };
        let ethernet = PathSnapshot { status: PathStatus::Satisfied, interface_fingerprint: 22 };
        let offline = PathSnapshot { status: PathStatus::Unsatisfied, interface_fingerprint: 0 };

        assert_eq!(classify_path_transition(None, wifi), PathEvent::Status(PathStatus::Satisfied));
        assert_eq!(classify_path_transition(Some(wifi), wifi), PathEvent::Status(PathStatus::Satisfied));
        assert_eq!(classify_path_transition(Some(wifi), ethernet), PathEvent::PathChanged);
        assert_eq!(classify_path_transition(Some(ethernet), offline), PathEvent::Status(PathStatus::Unsatisfied));
        assert_eq!(classify_path_transition(Some(offline), ethernet), PathEvent::Status(PathStatus::Satisfied));
    }

    #[cfg(target_os = "macos")]
    #[tokio::test]
    async fn nw_path_monitor_delivers_initial_status_and_drops_cleanly() {
        let shared = Arc::new(AtomicBool::new(true));
        let (monitor, mut rx) = PathMonitor::start(shared.clone());
        let ev = tokio::time::timeout(std::time::Duration::from_secs(2), rx.recv())
            .await
            .expect("NWPathMonitor should deliver initial path snapshot")
            .expect("channel should stay open while monitor is alive");
        assert_eq!(monitor.is_online(), ev.is_online());
        assert_eq!(shared.load(Ordering::Acquire), ev.is_online());
        drop(monitor);
    }
}
