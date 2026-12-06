//! Sparkle 2 updates. `scripts/bundle.sh` embeds the official Sparkle.framework in
//! `Contents/Frameworks` and links it (`build.rs`); the feed, public EdDSA key and daily
//! automatic checks are Info.plist keys (`SUFeedURL`, `SUPublicEDKey`, `SUEnableAutomaticChecks`,
//! `SUScheduledCheckInterval`). docs/RELEASING.md has the release side.
//!
//! Channels: one appcast, beta items tagged `<sparkle:channel>beta</sparkle:channel>`. A build
//! released on the beta channel (Info.plist `PenmailUpdateChannel = beta`), or any build with
//! `defaults write ai.pentelic.penmail PenmailBetaUpdates -bool YES`, also takes beta items;
//! everyone takes the default (stable) channel.
//!
//! The controller is found by class name, so a `cargo run` build (no framework linked) simply
//! has no updater and its "Check for Updates…" item is disabled.
#![allow(unsafe_code)]

use std::sync::OnceLock;

use objc2::rc::{Allocated, Retained};
use objc2::runtime::{AnyClass, AnyObject, Bool, NSObject};
use objc2::{AnyThread, define_class, msg_send, sel};
use objc2_foundation::{NSBundle, NSString, NSUserDefaults};

const CLASS: &std::ffi::CStr = c"SPUStandardUpdaterController";

struct Updater {
    controller: Retained<AnyObject>,
    /// Sparkle holds its delegate weakly.
    _delegate: Retained<Delegate>,
}

// SAFETY: created once on the main thread and never dropped (a static). The controller is only
// messaged through `performSelectorOnMainThread:`, which is thread-safe; the delegate has no state.
unsafe impl Send for Updater {}
// SAFETY: as above.
unsafe impl Sync for Updater {}

static UPDATER: OnceLock<Updater> = OnceLock::new();

define_class!(
    // SAFETY: NSObject has no subclassing requirements; Delegate has no ivars and no Drop.
    #[unsafe(super = NSObject)]
    #[name = "PenmailUpdaterDelegate"]
    struct Delegate;

    /// `SPUUpdaterDelegate` (Sparkle checks `respondsToSelector:`, so no protocol declaration).
    impl Delegate {
        #[unsafe(method_id(allowedChannelsForUpdater:))]
        fn allowed_channels(&self, _updater: &AnyObject) -> Retained<AnyObject> {
            let channels: &[&str] = if beta() { &["beta"] } else { &[] };
            let set = AnyClass::get(c"NSMutableSet").expect("NSMutableSet");
            // SAFETY: `+[NSMutableSet set]` and `-addObject:` with NSString objects.
            unsafe {
                let set: Retained<AnyObject> = msg_send![set, set];
                for c in channels {
                    let _: () = msg_send![&*set, addObject: &*NSString::from_str(c)];
                }
                set
            }
        }
    }
);

/// The release channel this build follows: beta builds, or the `PenmailBetaUpdates` default.
fn beta() -> bool {
    let key = NSString::from_str("PenmailUpdateChannel");
    let built = NSBundle::mainBundle()
        .objectForInfoDictionaryKey(&key)
        .and_then(|v| v.downcast::<NSString>().ok())
        .is_some_and(|v| v.to_string() == "beta");
    built || NSUserDefaults::standardUserDefaults().boolForKey(&NSString::from_str("PenmailBetaUpdates"))
}

/// Whether Sparkle is linked into this build (a bundled app, not `cargo run`).
pub fn linked() -> bool {
    AnyClass::get(CLASS).is_some()
}

/// Creates `SPUStandardUpdaterController` and starts the updater: scheduled checks follow the
/// Info.plist. Main thread, once; does nothing without Sparkle.
pub fn start() {
    if objc2::MainThreadMarker::new().is_none() || UPDATER.get().is_some() {
        return;
    }
    let Some(class) = AnyClass::get(CLASS) else { return };
    let delegate: Retained<Delegate> = {
        let this = Delegate::alloc().set_ivars(());
        // SAFETY: plain `-[NSObject init]` on a fresh allocation.
        unsafe { msg_send![super(this), init] }
    };
    let none: *mut AnyObject = std::ptr::null_mut();
    // SAFETY: main thread; `-initWithStartingUpdater:updaterDelegate:userDriverDelegate:` takes
    // a BOOL and two nullable delegates, and returns the initialised controller.
    let controller: Option<Retained<AnyObject>> = unsafe {
        let alloc: Allocated<AnyObject> = msg_send![class, alloc];
        msg_send![alloc, initWithStartingUpdater: Bool::YES, updaterDelegate: &*delegate, userDriverDelegate: none]
    };
    if let Some(controller) = controller {
        let _ = UPDATER.set(Updater { controller, _delegate: delegate });
    }
}

/// "Check for Updates…": Sparkle's own window shows the result. Safe from any thread.
pub fn check() {
    let Some(u) = UPDATER.get() else { return };
    let none: *mut AnyObject = std::ptr::null_mut();
    // SAFETY: `checkForUpdates:` is the controller's IBAction (`-(void)checkForUpdates:(id)`),
    // run on the main thread by `performSelectorOnMainThread:withObject:waitUntilDone:`.
    unsafe {
        let _: () =
            msg_send![&*u.controller, performSelectorOnMainThread: sel!(checkForUpdates:), withObject: none, waitUntilDone: Bool::NO];
    }
}
