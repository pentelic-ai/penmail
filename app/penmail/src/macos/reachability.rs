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
    /// emitting each [`PathStatus`] on the returned channel.
    pub fn start(shared_online: Arc<AtomicBool>) -> (Self, mpsc::UnboundedReceiver<PathStatus>) {
        let (tx, rx) = mpsc::unbounded_channel();
        #[cfg(target_os = "macos")]
        {
            let _inner = mac::NativeMonitor::start(shared_online.clone(), tx);
            (Self { online: shared_online, _inner }, rx)
        }
        #[cfg(not(target_os = "macos"))]
        {
            shared_online.store(true, Ordering::Release);
            let _ = tx.send(PathStatus::Satisfied);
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
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    use block2::{Block, RcBlock};
    use tokio::sync::mpsc;

    use super::{PathStatus, parse_path_status};

    #[link(name = "Network", kind = "framework")]
    unsafe extern "C" {
        fn nw_path_monitor_create() -> *mut c_void;
        fn nw_path_monitor_set_update_handler(monitor: *mut c_void, handler: *const Block<dyn Fn(*mut c_void)>);
        fn nw_path_monitor_set_queue(monitor: *mut c_void, queue: *mut c_void);
        fn nw_path_monitor_start(monitor: *mut c_void);
        fn nw_path_monitor_cancel(monitor: *mut c_void);
        fn nw_path_get_status(path: *mut c_void) -> i32;
        fn nw_release(obj: *mut c_void);
    }

    unsafe extern "C" {
        fn dispatch_queue_create(label: *const c_char, attr: *const c_void) -> *mut c_void;
        fn dispatch_release(obj: *mut c_void);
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
        pub(super) fn start(online: Arc<AtomicBool>, tx: mpsc::UnboundedSender<PathStatus>) -> Option<Self> {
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
            let handler = RcBlock::new(move |path: *mut c_void| {
                let status = if path.is_null() {
                    PathStatus::Invalid
                } else {
                    // SAFETY: `path` is a valid non-null `nw_path_t` passed by Network.framework.
                    parse_path_status(unsafe { nw_path_get_status(path) })
                };
                online.store(status.is_online(), Ordering::Release);
                let _ = tx.send(status);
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

    #[cfg(target_os = "macos")]
    #[tokio::test]
    async fn nw_path_monitor_delivers_initial_status_and_drops_cleanly() {
        let shared = Arc::new(AtomicBool::new(true));
        let (monitor, mut rx) = PathMonitor::start(shared.clone());
        let status = tokio::time::timeout(std::time::Duration::from_secs(2), rx.recv())
            .await
            .expect("NWPathMonitor should deliver initial path snapshot")
            .expect("channel should stay open while monitor is alive");
        assert_eq!(monitor.is_online(), status.is_online());
        assert_eq!(shared.load(Ordering::Acquire), status.is_online());
        drop(monitor);
    }
}
