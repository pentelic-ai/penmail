//! The HTML mail reader: a real, sandboxed `WKWebView` placed as a child `NSView` of the Rune
//! window's content view, its frame following a Rune layout rect.
//!
//! How it attaches:
//! - `App::on_window` hands us the `WindowHandle`. `with_raw_handle` gives the AppKit `ns_view`
//!   (winit's `WinitView`, the window's content view). We add the webview as its subview.
//! - The Rune pane keyed `reader-slot` reports its rect via `El::on_layout_tx` (window points,
//!   top-left origin). `WinitView` is flipped (`isFlipped == YES`), so those points are exactly
//!   the subview frame: no y-flip needed.
//! - The Metal layer is a *sublayer* of that view's layer; an AppKit subview's layer is added
//!   after it, so the webview composites above Rune's drawing. Rune draws nothing that must
//!   sit over the reader (a native sheet or popover would need its own window).
//!
//! Security (each one checked by `samples/03-hostile.html` + `scripts/beacon-server.py`):
//! - JavaScript off: `WKWebpagePreferences.allowsContentJavaScript = NO`.
//! - No network: a `WKContentRuleList` blocks every URL that isn't `data:`/`about:`/`cid:`
//!   (`url-filter` `.*` block + `ignore-previous-rules` for those schemes), and the navigation
//!   delegate cancels every navigation except our own `loadHTMLString`.
//! - Non-persistent `WKWebsiteDataStore`: no cookies, cache or local storage on disk.
//! - Links: a user click on a link is cancelled in the webview and opened with `NSWorkspace`
//!   (http, https, mailto only). `target=_blank` goes through the UI delegate's
//!   `createWebView…`, which returns nil after doing the same.
//!
//! Content is loaded with `loadHTMLString:baseURL:nil`, so the page's origin is opaque.

#![allow(unsafe_code)]

use std::cell::{Cell, RefCell};

use objc2::rc::Retained;
use objc2::runtime::{NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{ClassType, DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::{NSView, NSWorkspace};
use objc2_core_foundation::{CGPoint, CGRect, CGSize};
use objc2_foundation::{NSError, NSString, NSURL};
use objc2_web_kit::{
    WKContentRuleList, WKContentRuleListStore, WKNavigationAction, WKNavigationActionPolicy, WKNavigationDelegate,
    WKNavigationType, WKUIDelegate, WKWebView, WKWebViewConfiguration, WKWebpagePreferences, WKWebsiteDataStore,
    WKWindowFeatures,
};

/// Blocks every load except inline `data:`/`about:`/`cid:` URLs. WebKit applies the rule list
/// to subresources (img, css, iframe, script, font, media, fetch) before any network request.
/// (WebKit's rule regexes don't support `|`, so one exception rule per scheme.)
const RULES: &str = r#"[
  {"trigger": {"url-filter": ".*"}, "action": {"type": "block"}},
  {"trigger": {"url-filter": "^data:"}, "action": {"type": "ignore-previous-rules"}},
  {"trigger": {"url-filter": "^about:"}, "action": {"type": "ignore-previous-rules"}},
  {"trigger": {"url-filter": "^cid:"}, "action": {"type": "ignore-previous-rules"}}
]"#;

thread_local! {
    static READER: RefCell<Option<Reader>> = const { RefCell::new(None) };
    /// Last rect asked for, so a resize that doesn't move the reader costs nothing.
    static LAST: Cell<[f32; 4]> = const { Cell::new([0.0; 4]) };
}

struct Reader {
    web: Retained<WKWebView>,
    _delegate: Retained<Delegate>,
    rules_ready: bool,
    pending_html: Option<String>,
}

/// True when `PENMAIL_READER_UNSAFE=1`: a control run with JS on and no blocking, to prove the
/// beacon server would see the hostile mail's requests if the protections were missing.
fn unsafe_control() -> bool {
    std::env::var("PENMAIL_READER_UNSAFE").is_ok_and(|v| v == "1")
}

#[derive(Default)]
struct DelegateIvars {
    /// Our own `loadHTMLString` navigation is the only one allowed through.
    allow_next: Cell<bool>,
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements; Delegate does not implement Drop.
    #[unsafe(super = NSObject)]
    #[thread_kind = MainThreadOnly]
    #[ivars = DelegateIvars]
    struct Delegate;

    unsafe impl NSObjectProtocol for Delegate {}

    unsafe impl WKNavigationDelegate for Delegate {
        #[unsafe(method(webView:decidePolicyForNavigationAction:decisionHandler:))]
        fn decide(
            &self,
            _web: &WKWebView,
            action: &WKNavigationAction,
            handler: &block2::DynBlock<dyn Fn(WKNavigationActionPolicy)>,
        ) {
            // SAFETY: plain property reads on a live WKNavigationAction, main thread.
            let (kind, url) = unsafe { (action.navigationType(), action.request().URL()) };
            let url_str = url.as_ref().and_then(|u| u.absoluteString()).map(|s| s.to_string()).unwrap_or_default();
            if self.ivars().allow_next.replace(false) && kind == WKNavigationType::Other {
                handler.call((WKNavigationActionPolicy::Allow,));
                return;
            }
            if kind == WKNavigationType::LinkActivated {
                open_external(&url_str);
            } else {
                eprintln!("reader: blocked navigation {kind:?} to {url_str}");
            }
            handler.call((WKNavigationActionPolicy::Cancel,));
        }
    }

    unsafe impl WKUIDelegate for Delegate {
        /// `target=_blank` / `window.open`: never make a new webview; open the link outside.
        #[unsafe(method_id(webView:createWebViewWithConfiguration:forNavigationAction:windowFeatures:))]
        fn create(
            &self,
            _web: &WKWebView,
            _config: &WKWebViewConfiguration,
            action: &WKNavigationAction,
            _features: &WKWindowFeatures,
        ) -> Option<Retained<WKWebView>> {
            // SAFETY: property reads on a live WKNavigationAction, main thread.
            let url = unsafe { action.request().URL() }.and_then(|u| u.absoluteString()).map(|s| s.to_string());
            if let Some(url) = url { open_external(&url); }
            None
        }
    }
);

/// Opens http(s)/mailto links in the default browser or mail handler; drops everything else
/// (`javascript:`, `file:`, `data:` …).
fn open_external(url: &str) {
    let lower = url.to_ascii_lowercase();
    if !(lower.starts_with("https://") || lower.starts_with("http://") || lower.starts_with("mailto:")) {
        eprintln!("reader: dropped link {url}");
        return;
    }
    eprintln!("reader: opening {url} in the default browser");
    if std::env::var("PENMAIL_NO_OPEN").is_ok() { return; }
    if let Some(u) = NSURL::URLWithString(&NSString::from_str(url)) {
        NSWorkspace::sharedWorkspace().openURL(&u);
    }
}

/// Creates the webview inside `ns_view` (the Rune window's content view). Call on the UI thread
/// from `App::on_window`.
pub fn attach(ns_view: *mut std::ffi::c_void) {
    let Some(mtm) = MainThreadMarker::new() else { return };
    // SAFETY: `ns_view` is winit's live NSView for this window, borrowed on the main thread.
    let parent: &NSView = unsafe { &*(ns_view as *const NSView) };
    let unsafe_mode = unsafe_control();
    // SAFETY: WebKit configuration setters on fresh objects, main thread.
    let (web, delegate) = unsafe {
        let config = WKWebViewConfiguration::new(mtm);
        config.setWebsiteDataStore(&WKWebsiteDataStore::nonPersistentDataStore(mtm));
        let page = WKWebpagePreferences::new(mtm);
        page.setAllowsContentJavaScript(unsafe_mode);
        config.setDefaultWebpagePreferences(Some(&page));
        let prefs = config.preferences();
        prefs.setJavaScriptCanOpenWindowsAutomatically(false);
        // Tab moves through links too, like Safari with "Press Tab to highlight each item".
        prefs.setTabFocusesLinks(true);
        let frame = CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(10.0, 10.0));
        let web = WKWebView::initWithFrame_configuration(WKWebView::alloc(mtm), frame, &config);
        let delegate: Retained<Delegate> = {
            let this = Delegate::alloc(mtm).set_ivars(DelegateIvars::default());
            msg_send![super(this), init]
        };
        web.setNavigationDelegate(Some(ProtocolObject::from_ref(&*delegate)));
        web.setUIDelegate(Some(ProtocolObject::from_ref(&*delegate)));
        web.setInspectable(cfg!(debug_assertions));
        // Mail is authored for white paper; the pane around it stays Penmail dark.
        web.setHidden(true);
        parent.addSubview(&web);
        (web, delegate)
    };
    READER.with(|r| *r.borrow_mut() = Some(Reader { web, _delegate: delegate, rules_ready: unsafe_mode, pending_html: None }));
    if unsafe_mode {
        eprintln!("reader: PENMAIL_READER_UNSAFE=1 — control run, JavaScript ON and network OPEN");
        return;
    }
    compile_rules(mtm);
}

/// Compiles the block-everything rule list. Content loads wait for it, so nothing renders
/// before the network is shut.
fn compile_rules(mtm: MainThreadMarker) {
    // SAFETY: WebKit store call on the main thread; the block is called back on the main thread.
    unsafe {
        let Some(store) = WKContentRuleListStore::defaultStore(mtm) else {
            eprintln!("reader: no WKContentRuleListStore: refusing to load mail");
            return;
        };
        let block = block2::RcBlock::new(move |list: *mut WKContentRuleList, err: *mut NSError| {
            if let Some(list) = list.as_ref() {
                READER.with(|r| {
                    let mut r = r.borrow_mut();
                    let Some(r) = r.as_mut() else { return };
                    r.web.configuration().userContentController().addContentRuleList(list);
                    r.rules_ready = true;
                    eprintln!("reader: content rule list installed (all remote loads blocked)");
                    if let Some(html) = r.pending_html.take() { load_now(r, &html); }
                });
            } else if let Some(err) = err.as_ref() {
                eprintln!("reader: rule list failed to compile: {}", err.localizedDescription());
            }
        });
        store.compileContentRuleListForIdentifier_encodedContentRuleList_completionHandler(
            Some(&NSString::from_str("penmail-block-remote")),
            Some(&NSString::from_str(RULES)),
            Some(&block),
        );
    }
}

fn load_now(r: &mut Reader, html: &str) {
    r._delegate.ivars().allow_next.set(true);
    // SAFETY: main-thread WebKit call on a live webview.
    unsafe { r.web.loadHTMLString_baseURL(&NSString::from_str(html), None) };
}

/// Shows `html` in the reader (once the block list is in place).
pub fn load(html: &str) {
    READER.with(|r| {
        let mut r = r.borrow_mut();
        let Some(r) = r.as_mut() else { return };
        if r.rules_ready { load_now(r, html) } else { r.pending_html = Some(html.to_owned()) }
    });
}

/// Moves the webview to `rect` (`[x, y, w, h]` in window points, top-left origin). Hidden when
/// the slot collapses to nothing.
pub fn set_frame(rect: [f32; 4]) {
    if LAST.with(|l| l.get()) == rect { return; }
    LAST.with(|l| l.set(rect));
    if std::env::var_os("PENMAIL_LOG_FRAMES").is_some() {
        eprintln!("reader: webview frame {rect:?}");
    }
    READER.with(|r| {
        let r = r.borrow();
        let Some(r) = r.as_ref() else { return };
        let [x, y, w, h] = rect.map(f64::from);
        let frame = CGRect::new(CGPoint::new(x, y), CGSize::new(w.max(0.0), h.max(0.0)));
        // SAFETY: NSView setters on the main thread (layout handlers run on the UI thread).
        r.web.setFrame(frame);
        r.web.setHidden(w < 1.0 || h < 1.0);
    });
}

/// Hides or shows the reader without moving it. A Rune popover or menu can't draw *over* the
/// webview (it's an AppKit view above the Metal layer), so a real app hides it, or swaps in a
/// snapshot, while one is open over the reader.
#[allow(dead_code)]
pub fn set_visible(on: bool) {
    READER.with(|r| {
        if let Some(r) = r.borrow().as_ref() {
            let [_, _, w, h] = LAST.with(|l| l.get());
            r.web.setHidden(!on || w < 1.0 || h < 1.0);
        }
    });
}

thread_local! {
    static ON_EXIT: RefCell<Option<Box<dyn Fn(bool)>>> = const { RefCell::new(None) };
}

/// Rune never sees keys while the webview is first responder, so it can't route Tab/Escape out
/// of it. An AppKit local event monitor watches key-downs: when the webview has focus, Escape or
/// Shift+Tab hands focus back to Rune's view and calls `on_exit(shift_tab)`, which the app
/// uses to focus the selected list row. (Plain Tab stays in the page, moving through links.)
pub fn install_key_monitor(on_exit: impl Fn(bool) + 'static) {
    use objc2_app_kit::{NSEvent, NSEventMask, NSEventModifierFlags};
    ON_EXIT.with(|o| *o.borrow_mut() = Some(Box::new(on_exit)));
    let block = block2::RcBlock::new(|event: std::ptr::NonNull<NSEvent>| -> *mut NSEvent {
        // SAFETY: AppKit passes a live NSEvent on the main thread.
        let ev = unsafe { event.as_ref() };
        let code = ev.keyCode();
        let shift = ev.modifierFlags().contains(NSEventModifierFlags::Shift);
        let (esc, shift_tab) = (code == 53, code == 48 && shift);
        if (esc || shift_tab) && has_focus() && unfocus() {
            ON_EXIT.with(|o| if let Some(f) = o.borrow().as_ref() { f(shift_tab) });
            return std::ptr::null_mut();
        }
        event.as_ptr()
    });
    // SAFETY: registers a main-thread monitor; the returned token lives for the process.
    let token = unsafe { NSEvent::addLocalMonitorForEventsMatchingMask_handler(NSEventMask::KeyDown, &block) };
    std::mem::forget(token);
}

/// Gives the webview keyboard focus (AppKit first responder).
pub fn focus() -> bool {
    READER.with(|r| {
        let r = r.borrow();
        let Some(r) = r.as_ref() else { return false };
        r.web.window().is_some_and(|w| w.makeFirstResponder(Some(&r.web)))
    })
}

/// Hands keyboard focus back to Rune's view (winit's `WinitView`).
pub fn unfocus() -> bool {
    READER.with(|r| {
        let r = r.borrow();
        let Some(r) = r.as_ref() else { return false };
        let (Some(win), Some(parent)) = (r.web.window(), unsafe { r.web.superview() }) else { return false };
        win.makeFirstResponder(Some(&parent))
    })
}

/// Whether the webview (or something inside it) is AppKit's first responder.
pub fn has_focus() -> bool {
    READER.with(|r| {
        let r = r.borrow();
        let Some(r) = r.as_ref() else { return false };
        let Some(win) = r.web.window() else { return false };
        let Some(first) = win.firstResponder() else { return false };
        // SAFETY: an NSResponder → NSView check on the main thread.
        let first: &NSObject = &first;
        let is_view: bool = unsafe { msg_send![first, isKindOfClass: NSView::class()] };
        if !is_view { return false; }
        let view: &NSView = unsafe { &*(first as *const NSObject as *const NSView) };
        view.isDescendantOf(&r.web)
    })
}
