//! The HTML mail reader: a sandboxed `WKWebView` hosted inside a clipped container `NSView`
//! attached to the app window's content view, its frame following a UI-drawn slot rect and
//! clipped to the reading pane's visible scroll viewport. Proven in the Rune spike
//! (`spike/rune/REPORT.md`, branch `spike/rune`).
//!
//! Attaching (Rune):
//! - `App::on_window` -> `WindowHandle::with_raw_handle` gives the AppKit `ns_view` (winit's
//!   `WinitView`, flipped, so window points are the subview frame directly). Call [`attach`].
//! - Each drawn frame, `App::on_frame_drawn` reads the slot's drawn rect (`rt.presented(key)`)
//!   and the reader's visible scroll viewport clip rect and calls [`set_frame`]. Use *drawn*
//!   rects, not layout targets, or the view jumps to the end of a spring for a frame.
//! - Nothing drawn by the UI can sit over the webview (it's an AppKit view above the Metal
//!   layer): clip it to the visible reader viewport and hide it with [`set_visible`] while a
//!   sheet or popover covers the reader.
//!
//! Security, each checked by the spike's beacon test (0 requests protected vs 5 unprotected):
//! - JavaScript off (`WKWebpagePreferences.allowsContentJavaScript = NO`), no window opening.
//! - A compiled `WKContentRuleList` blocks every URL except `data:`/`about:`/`cid:`. Mail never
//!   loads before it is installed, so a failed compile fails closed.
//! - A navigation delegate cancels everything except our own `loadHTMLString`; user link clicks
//!   go to the default browser (http, https, mailto only). `target=_blank` is handled by the UI
//!   delegate, which never creates a webview.
//! - A non-persistent `WKWebsiteDataStore`: no cookies, cache or storage on disk.
//! - Content is loaded with `baseURL: nil`, an opaque origin.
//!
//! Everything here must run on the main thread; the state lives in a thread-local.
#![allow(unsafe_code)]

use std::cell::{Cell, RefCell};
use std::sync::atomic::{AtomicBool, Ordering};

use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject, NSObject, NSObjectProtocol, ProtocolObject, Sel};
use objc2::{ClassType, DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{NSColor, NSEvent, NSMenu, NSMenuItem, NSView, NSWorkspace};
use objc2_core_foundation::{CGPoint, CGRect, CGSize};
use objc2_foundation::{NSError, NSString, NSURL, ns_string};
use objc2_web_kit::{
    WKContentRuleList, WKContentRuleListStore, WKNavigation, WKNavigationAction, WKNavigationActionPolicy, WKNavigationDelegate,
    WKNavigationType, WKUIDelegate, WKWebView, WKWebViewConfiguration, WKWebpagePreferences, WKWebsiteDataStore, WKWindowFeatures,
};

/// Blocks every load except inline `data:`/`about:`/`cid:` URLs. WebKit's rule regexes don't
/// support `|`, so one exception rule per scheme.
pub const RULES: &str = r#"[
  {"trigger": {"url-filter": ".*"}, "action": {"type": "block"}},
  {"trigger": {"url-filter": "^data:"}, "action": {"type": "ignore-previous-rules"}},
  {"trigger": {"url-filter": "^about:"}, "action": {"type": "ignore-previous-rules"}},
  {"trigger": {"url-filter": "^cid:"}, "action": {"type": "ignore-previous-rules"}}
]"#;
/// Used only when the person explicitly chose "Load images" or allowlisted the sender: allows
/// remote image fetches while still blocking scripts, stylesheets, fonts, frames and XHR.
pub const RULES_ALLOW_IMAGES: &str = r#"[
  {"trigger": {"url-filter": ".*"}, "action": {"type": "block"}},
  {"trigger": {"url-filter": "^data:"}, "action": {"type": "ignore-previous-rules"}},
  {"trigger": {"url-filter": "^about:"}, "action": {"type": "ignore-previous-rules"}},
  {"trigger": {"url-filter": "^cid:"}, "action": {"type": "ignore-previous-rules"}},
  {"trigger": {"url-filter": "^https://", "resource-type": ["image"]}, "action": {"type": "ignore-previous-rules"}},
  {"trigger": {"url-filter": "^http://", "resource-type": ["image"]}, "action": {"type": "ignore-previous-rules"}}
]"#;
const RULES_ID: &str = "penmail-block-remote";
const RULES_ALLOW_IMAGES_ID: &str = "penmail-allow-remote-images";

/// Actions triggered from the HTML reader's native macOS context menu (`NSMenu`) or `mailto:` links.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ContextAction {
    OpenLink(String),
    CopyLink(String),
    ComposeMailto(String),
    Reply,
    ReplyAll,
    Forward,
    Archive,
    Snooze,
    ToggleRead,
    CopyMessageLink,
}

/// Computed container and webview frames for [`set_frame`].
///
/// The container sits at the exact visible intersection of `slot` and `clip` in window points
/// (top-left origin), so clipped-away areas never intercept clicks or scroll events. The webview
/// sits inside the flipped container offset by `slot.origin - container.origin` at `slot`'s full
/// size, so scrolling keeps the document aligned pixel-for-pixel while clipping at every edge.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ViewFrames {
    /// Clipped container (`PenmailClipView`) frame in `WinitView` coordinates `[x, y, w, h]`.
    pub container: [f32; 4],
    /// WebView frame inside `PenmailClipView` (flipped top-left origin) `[x, y, w, h]`.
    pub web: [f32; 4],
}

/// Computes the clipped container frame and offset webview frame from `slot` and `clip` (both
/// `[x, y, w, h]` in window points, top-left origin). Returns `None` when either rect is empty,
/// non-finite, or they do not intersect by at least 1 pt on each axis.
pub fn compute_view_frames(slot: [f32; 4], clip: [f32; 4]) -> Option<ViewFrames> {
    if !slot.iter().all(|v| v.is_finite()) || !clip.iter().all(|v| v.is_finite()) {
        return None;
    }
    let [sx, sy, sw, sh] = slot;
    let [cx, cy, cw, ch] = clip;
    if sw < 1.0 || sh < 1.0 || cw < 1.0 || ch < 1.0 {
        return None;
    }
    let vx0 = sx.max(cx);
    let vy0 = sy.max(cy);
    let vx1 = (sx + sw).min(cx + cw);
    let vy1 = (sy + sh).min(cy + ch);
    let vw = vx1 - vx0;
    let vh = vy1 - vy0;
    if vw < 1.0 || vh < 1.0 {
        return None;
    }
    Some(ViewFrames { container: [vx0, vy0, vw, vh], web: [sx - vx0, sy - vy0, sw, sh] })
}

/// Measured layout and scroll dimensions of the loaded HTML document.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ScrollMetrics {
    pub content_height: f32,
    pub slot_height: f32,
    pub content_width: f32,
    pub client_width: f32,
    pub scroll_y: f32,
}

/// Decides whether a macOS `scrollWheel:` event (`scrollingDeltaX`, `scrollingDeltaY`) over the
/// webview should be forwarded directly to the host Rune view (`reader-scroll`) instead of being
/// consumed by `WKWebView`.
///
/// - When the HTML body fits vertically in its slot (the normal full-content-height mode) or
///   metrics have not arrived yet, vertical scrolling always goes straight to `reader-scroll`.
/// - Horizontal scrolls stay with `WKWebView` only when the HTML actually overflows horizontally.
/// - For capped ultra-tall HTML bodies (`content_height > slot_height`), scrolls past the top or
///   bottom boundary hand off cleanly to `reader-scroll` so there is never a double-scroll trap.
pub fn should_forward_wheel(dx: f64, dy: f64, m: ScrollMetrics) -> bool {
    const EPS: f32 = 2.0;
    let horiz_overflow = m.content_width > m.client_width + EPS;
    if horiz_overflow && dx.abs() > dy.abs() {
        return false;
    }
    if m.content_height <= 0.0 || m.slot_height <= 0.0 || m.content_height <= m.slot_height + EPS {
        return true;
    }
    // Tall capped document: macOS `scrollingDeltaY > 0` moves content down (scrolls up toward 0);
    // `scrollingDeltaY < 0` moves content up (scrolls down toward `max_y`).
    let max_y = (m.content_height - m.slot_height).max(0.0);
    if dy > 0.0 && m.scroll_y <= 1.0 {
        return true;
    }
    if dy < 0.0 && m.scroll_y >= max_y - 1.0 {
        return true;
    }
    false
}

/// Parses `"height,scrollWidth,clientWidth,scrollY"` returned by the host-side layout probe.
fn parse_content_metrics(raw: &str) -> Option<(f32, f32, f32, f32)> {
    let mut parts = raw.trim().split(',');
    let h: f32 = parts.next()?.trim().parse().ok()?;
    let sw: f32 = parts.next()?.trim().parse().ok()?;
    let cw: f32 = parts.next()?.trim().parse().ok()?;
    let sy: f32 = parts.next()?.trim().parse().ok()?;
    if ![h, sw, cw, sy].iter().all(|v| v.is_finite() && *v >= 0.0) {
        return None;
    }
    Some((h, sw, cw, sy))
}

type ExitHook = Option<Box<dyn Fn(bool)>>;
type ContextMenuHook = Option<Box<dyn Fn(ContextAction)>>;
type ContentHeightHook = Option<Box<dyn Fn(f32)>>;

thread_local! {
    static READER: RefCell<Option<Reader>> = const { RefCell::new(None) };
    static LAST: Cell<([f32; 4], [f32; 4])> = const { Cell::new(([0.0; 4], [0.0; 4])) };
    static LAST_FRAMES: Cell<Option<ViewFrames>> = const { Cell::new(None) };
    static HIDDEN: Cell<bool> = const { Cell::new(false) };
    static THEME: Cell<crate::Theme> = const { Cell::new(crate::Theme::Dark) };
    static ZOOM: Cell<f32> = const { Cell::new(1.0) };
    static ON_EXIT: RefCell<ExitHook> = const { RefCell::new(None) };
    static ON_CONTEXT: RefCell<ContextMenuHook> = const { RefCell::new(None) };
    static ON_HEIGHT: RefCell<ContentHeightHook> = const { RefCell::new(None) };
    static MENU_TARGET: RefCell<Option<Retained<MenuTarget>>> = const { RefCell::new(None) };
}

struct Reader {
    clip: Retained<PenmailClipView>,
    web: Retained<PenmailWebView>,
    delegate: Retained<Delegate>,
    block_rules: Option<Retained<WKContentRuleList>>,
    allow_image_rules: Option<Retained<WKContentRuleList>>,
    active_allow_images: bool,
    pending_load: Option<(String, bool)>,
    /// The last sanitized body fragment loaded through [`load_body`], kept so [`set_theme`] can
    /// re-wrap and reload it live without a restart.
    loaded_body: Option<String>,
    loaded_theme: Option<crate::Theme>,
    loaded_allow_images: bool,
    did_finish_load: bool,
    metrics: ScrollMetrics,
    last_measured_width: f32,
    last_reported_height: Option<f32>,
}

/// Registers a callback invoked on the main thread when the HTML reader finishes laying out a
/// loaded message and reports its natural content height in points.
pub fn install_content_height_handler(on_height: impl Fn(f32) + 'static) {
    ON_HEIGHT.with(|hook| *hook.borrow_mut() = Some(Box::new(on_height)));
}

fn emit_context(action: ContextAction) {
    ON_CONTEXT.with(|hook| {
        if let Some(f) = hook.borrow().as_ref() {
            f(action);
        }
    });
}

/// Registers a callback invoked on the main thread when the user picks a Penmail item from the
/// HTML reader's native `NSMenu` or clicks a `mailto:` link inside an HTML message.
pub fn install_context_menu_handler(on_action: impl Fn(ContextAction) + 'static) {
    ON_CONTEXT.with(|hook| *hook.borrow_mut() = Some(Box::new(on_action)));
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements; MenuTarget has no ivars and no Drop.
    #[unsafe(super = NSObject)]
    #[thread_kind = MainThreadOnly]
    #[name = "PenmailReaderMenuTarget"]
    struct MenuTarget;

    impl MenuTarget {
        #[unsafe(method(penmailReaderAction:))]
        fn handle_action(&self, sender: &NSMenuItem) {
            let action = match sender.tag() {
                1 => ContextAction::Reply,
                2 => ContextAction::ReplyAll,
                3 => ContextAction::Forward,
                4 => ContextAction::Archive,
                5 => ContextAction::Snooze,
                6 => ContextAction::ToggleRead,
                7 => ContextAction::CopyMessageLink,
                _ => return,
            };
            emit_context(action);
        }
    }
);

fn menu_target(mtm: MainThreadMarker) -> Retained<MenuTarget> {
    MENU_TARGET.with(|slot| {
        if let Some(t) = slot.borrow().as_ref() {
            return t.clone();
        }
        let target: Retained<MenuTarget> = {
            let this = MenuTarget::alloc(mtm).set_ivars(());
            // SAFETY: standard `-[NSObject init]` on a freshly allocated NSObject subclass.
            unsafe { msg_send![super(this), init] }
        };
        *slot.borrow_mut() = Some(target.clone());
        target
    })
}

/// Filters noisy browser-only items from WebKit's context menu and appends Penmail message actions.
fn customize_reader_menu(menu: &NSMenu, mtm: MainThreadMarker) {
    const BLOCKED_IDS: &[&str] = &[
        "WKMenuItemIdentifierReload",
        "WKMenuItemIdentifierGoBack",
        "WKMenuItemIdentifierGoForward",
        "WKMenuItemIdentifierOpenLinkInNewWindow",
        "WKMenuItemIdentifierDownloadLinkedFile",
        "WKMenuItemIdentifierOpenImageInNewWindow",
        "WKMenuItemIdentifierDownloadImage",
        "WKMenuItemIdentifierOpenFrameInNewWindow",
    ];
    let items = menu.itemArray();
    for item in items.iter() {
        // SAFETY: `NSMenuItem.identifier` is a standard AppKit property returning `Option<NSString>`.
        let ident: Option<Retained<NSString>> = unsafe { msg_send![&*item, identifier] };
        if let Some(id) = ident {
            let id_str = id.to_string();
            if BLOCKED_IDS.iter().any(|b| *b == id_str) || (!cfg!(debug_assertions) && id_str == "WKMenuItemIdentifierInspectElement") {
                menu.removeItem(&item);
            }
        }
    }
    if menu.numberOfItems() > 0 {
        menu.addItem(&NSMenuItem::separatorItem(mtm));
    }
    let target = menu_target(mtm);
    let action_sel: Sel = sel!(penmailReaderAction:);
    let entries: &[Option<(&str, isize)>] = &[
        Some(("Reply", 1)),
        Some(("Reply All", 2)),
        Some(("Forward", 3)),
        None,
        Some(("Archive", 4)),
        Some(("Snooze…", 5)),
        Some(("Mark Read / Unread", 6)),
        Some(("Copy Message Link", 7)),
    ];
    for entry in entries {
        match entry {
            Some((title, tag)) => {
                // SAFETY: `initWithTitle:action:keyEquivalent:` on a freshly allocated `NSMenuItem`.
                let item = unsafe {
                    NSMenuItem::initWithTitle_action_keyEquivalent(
                        NSMenuItem::alloc(mtm),
                        &NSString::from_str(title),
                        Some(action_sel),
                        &NSString::from_str(""),
                    )
                };
                item.setTag(*tag);
                // SAFETY: `target` is retained in thread-local `MENU_TARGET` for process lifetime.
                unsafe { item.setTarget(Some(&target)) };
                menu.addItem(&item);
            }
            None => menu.addItem(&NSMenuItem::separatorItem(mtm)),
        }
    }
}

define_class!(
    // SAFETY: NSView supports standard AppKit subclassing for `isFlipped`;
    // PenmailClipView adds no ivars and no Drop.
    #[unsafe(super = NSView)]
    #[thread_kind = MainThreadOnly]
    #[name = "PenmailReaderClipView"]
    struct PenmailClipView;

    impl PenmailClipView {
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            true
        }
    }
);

fn host_content_view() -> Option<Retained<NSView>> {
    READER.with(|r| {
        let r = r.borrow();
        let r = r.as_ref()?;
        // SAFETY: `clip`'s superview is the window's content view (`WinitView`), read on main thread.
        unsafe { r.clip.superview() }
    })
}

fn current_scroll_metrics() -> ScrollMetrics {
    READER.with(|r| r.borrow().as_ref().map_or_else(ScrollMetrics::default, |r| r.metrics))
}

/// Host-side DOM layout probe. `WKWebpagePreferences.allowsContentJavaScript = false` only blocks
/// page-authored scripts; host `evaluateJavaScript` still reads layout geometry cleanly.
const MEASURE_JS: &str = r#"(() => {
  const b = document.body;
  const d = document.documentElement;
  if (!b || !d) return "0,0,0,0";
  const padB = parseFloat(getComputedStyle(b).paddingBottom) || 0;
  let h = 0;
  try {
    const range = document.createRange();
    range.selectNodeContents(b);
    const rr = range.getBoundingClientRect();
    if (rr.height > 0) h = Math.max(h, rr.bottom + window.scrollY + padB);
  } catch (_) {}
  for (const el of b.children) {
    const r = el.getBoundingClientRect();
    if (r.height > 0) h = Math.max(h, r.bottom + window.scrollY + padB);
  }
  if (h <= 0) h = b.offsetHeight || 0;
  const sw = Math.max(b.scrollWidth || 0, d.scrollWidth || 0);
  const cw = d.clientWidth || b.clientWidth || 0;
  const sy = window.scrollY || d.scrollTop || b.scrollTop || 0;
  return Math.ceil(h) + "," + Math.ceil(sw) + "," + Math.ceil(cw) + "," + Math.max(0, Math.round(sy));
})()"#;

fn measure_content(web: &WKWebView) {
    let slot_w = web.frame().size.width as f32;
    let slot_h = web.frame().size.height as f32;
    if slot_w < 40.0 {
        return;
    }
    READER.with(|r| {
        if let Some(r) = r.borrow_mut().as_mut() {
            r.last_measured_width = slot_w;
        }
    });
    let cb = block2::RcBlock::new(move |val: *mut AnyObject, _err: *mut NSError| {
        if val.is_null() {
            return;
        }
        // SAFETY: checking ObjC class on main-thread WebKit completion value.
        let is_str: bool = unsafe { msg_send![val, isKindOfClass: NSString::class()] };
        if !is_str {
            return;
        }
        // SAFETY: verified `val` is an `NSString`.
        let s: &NSString = unsafe { &*(val as *const NSString) };
        let Some((h, sw, cw, sy)) = parse_content_metrics(&s.to_string()) else {
            return;
        };
        let emit_h = READER.with(|r| {
            let mut r = r.borrow_mut();
            let r = r.as_mut()?;
            r.metrics.content_height = h;
            r.metrics.slot_height = r.web.frame().size.height as f32;
            if r.metrics.slot_height <= 0.0 {
                r.metrics.slot_height = slot_h;
            }
            r.metrics.content_width = sw;
            r.metrics.client_width = cw;
            r.metrics.scroll_y = sy;
            if h >= 1.0 && r.last_reported_height.is_none_or(|prev| (prev - h).abs() >= 1.0) {
                r.last_reported_height = Some(h);
                Some(h)
            } else {
                None
            }
        });
        if let Some(height) = emit_h {
            ON_HEIGHT.with(|hook| {
                if let Some(f) = hook.borrow().as_ref() {
                    f(height);
                }
            });
        }
    });
    // SAFETY: main-thread WebKit `evaluateJavaScript:completionHandler:` call on a live WKWebView.
    unsafe {
        let _: () = msg_send![web, evaluateJavaScript: &*NSString::from_str(MEASURE_JS), completionHandler: &*cb];
    }
}

fn refresh_scroll_y(web: &WKWebView) {
    let cb = block2::RcBlock::new(move |val: *mut AnyObject, _err: *mut NSError| {
        if val.is_null() {
            return;
        }
        // SAFETY: checking ObjC class on main-thread WebKit completion value.
        let is_str: bool = unsafe { msg_send![val, isKindOfClass: NSString::class()] };
        if !is_str {
            return;
        }
        // SAFETY: verified `val` is an `NSString`.
        let s: &NSString = unsafe { &*(val as *const NSString) };
        if let Ok(sy) = s.to_string().trim().parse::<f32>()
            && sy.is_finite()
        {
            READER.with(|r| {
                if let Some(r) = r.borrow_mut().as_mut() {
                    r.metrics.scroll_y = sy.max(0.0);
                }
            });
        }
    });
    // SAFETY: main-thread WebKit `evaluateJavaScript:completionHandler:` call on a live WKWebView.
    unsafe {
        let _: () = msg_send![
            web,
            evaluateJavaScript: ns_string!("String(Math.max(0, Math.round(window.scrollY || document.documentElement.scrollTop || 0)))"),
            completionHandler: &*cb
        ];
    }
}

define_class!(
    // SAFETY: WKWebView supports standard AppKit subclassing for `willOpenMenu:withEvent:` and
    // `scrollWheel:`; PenmailWebView adds no ivars and no Drop.
    #[unsafe(super = WKWebView)]
    #[thread_kind = MainThreadOnly]
    #[name = "PenmailWKWebView"]
    struct PenmailWebView;

    impl PenmailWebView {
        #[unsafe(method(willOpenMenu:withEvent:))]
        fn will_open_menu(&self, menu: &NSMenu, event: &NSEvent) {
            // SAFETY: forwarding to `-[WKWebView willOpenMenu:withEvent:]` on the main thread.
            unsafe {
                let _: () = msg_send![super(self), willOpenMenu: menu, withEvent: event];
            }
            if let Some(mtm) = MainThreadMarker::new() {
                customize_reader_menu(menu, mtm);
            }
        }

        #[unsafe(method(scrollWheel:))]
        fn scroll_wheel(&self, event: &NSEvent) {
            let dx = event.scrollingDeltaX();
            let dy = event.scrollingDeltaY();
            let metrics = current_scroll_metrics();
            if should_forward_wheel(dx, dy, metrics)
                && let Some(host) = host_content_view()
            {
                // SAFETY: forwarding live AppKit scroll event to `WinitView` on the main thread.
                unsafe {
                    let _: () = msg_send![&*host, scrollWheel: event];
                }
                return;
            }
            // SAFETY: forwarding to `-[WKWebView scrollWheel:]` on the main thread.
            unsafe {
                let _: () = msg_send![super(self), scrollWheel: event];
            }
            if metrics.content_height > metrics.slot_height + 2.0 {
                READER.with(|r| {
                    if let Some(r) = r.borrow_mut().as_mut() {
                        let max_y = (r.metrics.content_height - r.metrics.slot_height).max(0.0);
                        r.metrics.scroll_y = (r.metrics.scroll_y - dy as f32).clamp(0.0, max_y);
                    }
                });
                refresh_scroll_y(self);
            }
        }
    }
);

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
        fn decide(&self, _web: &WKWebView, action: &WKNavigationAction, handler: &block2::DynBlock<dyn Fn(WKNavigationActionPolicy)>) {
            // SAFETY: plain property reads on a live WKNavigationAction, main thread.
            let (kind, url) = unsafe { (action.navigationType(), action.request().URL()) };
            let url_str = url.as_ref().and_then(|u| u.absoluteString()).map(|s| s.to_string()).unwrap_or_default();
            if self.ivars().allow_next.replace(false) && kind == WKNavigationType::Other {
                handler.call((WKNavigationActionPolicy::Allow,));
                return;
            }
            if kind == WKNavigationType::LinkActivated {
                open_external_or_mailto(&url_str);
            }
            handler.call((WKNavigationActionPolicy::Cancel,));
        }

        #[unsafe(method(webView:didFinishNavigation:))]
        fn did_finish(&self, web: &WKWebView, _nav: Option<&WKNavigation>) {
            READER.with(|r| {
                if let Some(r) = r.borrow_mut().as_mut() {
                    r.did_finish_load = true;
                }
            });
            measure_content(web);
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
            if let Some(url) = url {
                open_external_or_mailto(&url);
            }
            None
        }
    }
);

/// Whether a link may leave the reader: http, https and mailto only.
pub fn is_openable(url: &str) -> bool {
    let lower = url.trim().to_ascii_lowercase();
    lower.starts_with("https://") || lower.starts_with("http://") || lower.starts_with("mailto:")
}

fn open_external_or_mailto(url: &str) {
    if url.trim().to_ascii_lowercase().starts_with("mailto:") {
        let handled = ON_CONTEXT.with(|hook| {
            if let Some(f) = hook.borrow().as_ref() {
                f(ContextAction::ComposeMailto(url.to_owned()));
                true
            } else {
                false
            }
        });
        if handled {
            return;
        }
    }
    open_external(url);
}

fn open_external(url: &str) {
    if !is_openable(url) || std::env::var_os("PENMAIL_NO_OPEN").is_some() {
        return;
    }
    if let Some(u) = NSURL::URLWithString(&NSString::from_str(url)) {
        NSWorkspace::sharedWorkspace().openURL(&u);
    }
}

static ATTACHED: AtomicBool = AtomicBool::new(false);

/// Whether the reader `WKWebView` has been created and attached to the host window.
/// Safe to query from any thread.
pub fn is_attached() -> bool {
    ATTACHED.load(Ordering::Acquire)
}

fn apply_cached_frame(r: &mut Reader) {
    let (slot, _) = LAST.with(Cell::get);
    let frames = LAST_FRAMES.with(Cell::get);
    if let Some(f) = frames {
        let [x, y, w, h] = f.container.map(f64::from);
        r.clip.setFrame(CGRect::new(CGPoint::new(x, y), CGSize::new(w.max(0.0), h.max(0.0))));
        let [wx, wy, ww, wh] = f.web.map(f64::from);
        r.web.setFrame(CGRect::new(CGPoint::new(wx, wy), CGSize::new(ww.max(0.0), wh.max(0.0))));
        r.metrics.slot_height = f.web[3];
    } else if slot[2].is_finite() && slot[3].is_finite() && slot[2] >= 40.0 && slot[3] >= 1.0 {
        r.web.setFrame(CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(f64::from(slot[2]), f64::from(slot[3]))));
        r.metrics.slot_height = slot[3];
    }
    apply_visibility(r);
}

/// Creates the reader inside `ns_view` (the window's content view). Main thread only; a second
/// call replaces the first reader. Safe to call lazily on the first HTML message: any slot frame
/// already recorded by [`set_frame`] is applied immediately.
pub fn attach(ns_view: *mut std::ffi::c_void) {
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    if ns_view.is_null() {
        return;
    }
    // Keep any slot/clip rects recorded by `set_frame` before lazy attachment so the newly
    // attached webview lands at the exact slot without waiting for another layout change.
    let prev_last = LAST.with(Cell::get);
    let prev_frames = LAST_FRAMES.with(Cell::get);
    detach();
    LAST.with(|l| l.set(prev_last));
    LAST_FRAMES.with(|l| l.set(prev_frames));
    // SAFETY: `ns_view` is the window's live NSView, borrowed on the main thread.
    let parent: &NSView = unsafe { &*(ns_view as *const NSView) };
    // SAFETY: WebKit and AppKit configuration setters on fresh objects, main thread.
    let (clip, web, delegate) = unsafe {
        let config = WKWebViewConfiguration::new(mtm);
        config.setWebsiteDataStore(&WKWebsiteDataStore::nonPersistentDataStore(mtm));
        let page = WKWebpagePreferences::new(mtm);
        page.setAllowsContentJavaScript(false);
        config.setDefaultWebpagePreferences(Some(&page));
        let prefs = config.preferences();
        prefs.setJavaScriptCanOpenWindowsAutomatically(false);
        prefs.setTabFocusesLinks(true);
        let zero = CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(0.0, 0.0));
        let clip: Retained<PenmailClipView> = {
            let this = PenmailClipView::alloc(mtm).set_ivars(());
            msg_send![super(this), initWithFrame: zero]
        };
        clip.setWantsLayer(true);
        let responds_clip: bool = msg_send![&*clip, respondsToSelector: sel!(setClipsToBounds:)];
        if responds_clip {
            let _: () = msg_send![&*clip, setClipsToBounds: true];
        }
        let layer: *mut AnyObject = msg_send![&*clip, layer];
        if !layer.is_null() {
            let _: () = msg_send![layer, setMasksToBounds: true];
        }
        clip.setHidden(true);

        let web_frame = CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(10.0, 10.0));
        let web: Retained<PenmailWebView> = {
            let this = PenmailWebView::alloc(mtm).set_ivars(());
            msg_send![super(this), initWithFrame: web_frame, configuration: &*config]
        };
        let delegate: Retained<Delegate> = {
            let this = Delegate::alloc(mtm).set_ivars(DelegateIvars::default());
            msg_send![super(this), init]
        };
        let a11y_label = NSString::from_str("Message body");
        let _: () = msg_send![&*clip, setAccessibilityLabel: &*a11y_label];
        let _: () = msg_send![&*web, setAccessibilityLabel: &*a11y_label];
        web.setNavigationDelegate(Some(ProtocolObject::from_ref(&*delegate)));
        web.setUIDelegate(Some(ProtocolObject::from_ref(&*delegate)));
        web.setInspectable(cfg!(debug_assertions));
        web.setHidden(true);
        apply_theme(&web, THEME.with(Cell::get));
        apply_zoom(&web, ZOOM.with(Cell::get));
        clip.addSubview(&web);
        parent.addSubview(&clip);
        (clip, web, delegate)
    };
    let mut reader = Reader {
        clip,
        web,
        delegate,
        block_rules: None,
        allow_image_rules: None,
        active_allow_images: false,
        pending_load: None,
        loaded_body: None,
        loaded_theme: None,
        loaded_allow_images: false,
        did_finish_load: false,
        metrics: ScrollMetrics::default(),
        last_measured_width: 0.0,
        last_reported_height: None,
    };
    apply_cached_frame(&mut reader);
    READER.with(|r| {
        *r.borrow_mut() = Some(reader);
    });
    ATTACHED.store(true, Ordering::Release);
    compile_rules(mtm);
}

/// Removes the reader from its window (call from `on_window_released`).
pub fn detach() {
    ATTACHED.store(false, Ordering::Release);
    READER.with(|r| {
        if let Some(r) = r.borrow_mut().take() {
            r.web.removeFromSuperview();
            r.clip.removeFromSuperview();
        }
    });
    LAST.with(|l| l.set(([0.0; 4], [0.0; 4])));
    LAST_FRAMES.with(|l| l.set(None));
}

fn compile_rules(mtm: MainThreadMarker) {
    // SAFETY: WebKit store call on the main thread; the block is called back on the main thread.
    unsafe {
        let Some(store) = WKContentRuleListStore::defaultStore(mtm) else {
            return;
        };
        let block_cb = block2::RcBlock::new(move |list: *mut WKContentRuleList, err: *mut NSError| {
            if let Some(list) = list.as_ref() {
                let retained = Retained::retain(list as *const WKContentRuleList as *mut WKContentRuleList);
                READER.with(|r| {
                    let mut r = r.borrow_mut();
                    let Some(r) = r.as_mut() else { return };
                    r.block_rules = retained;
                    apply_rules(r, r.active_allow_images);
                    if let Some((html, allow)) = r.pending_load.take() {
                        load_now(r, &html, allow);
                    }
                });
            } else if let Some(err) = err.as_ref() {
                // Fail closed: mail never loads without the block list.
                eprintln!("reader: rule list failed to compile: {}", err.localizedDescription());
            }
        });
        store.compileContentRuleListForIdentifier_encodedContentRuleList_completionHandler(
            Some(&NSString::from_str(RULES_ID)),
            Some(&NSString::from_str(RULES)),
            Some(&block_cb),
        );
        let allow_cb = block2::RcBlock::new(move |list: *mut WKContentRuleList, err: *mut NSError| {
            if let Some(list) = list.as_ref() {
                let retained = Retained::retain(list as *const WKContentRuleList as *mut WKContentRuleList);
                READER.with(|r| {
                    let mut r = r.borrow_mut();
                    let Some(r) = r.as_mut() else { return };
                    r.allow_image_rules = retained;
                    if r.active_allow_images {
                        apply_rules(r, true);
                    }
                });
            } else if let Some(err) = err.as_ref() {
                eprintln!("reader: image allow rule list failed to compile: {}", err.localizedDescription());
            }
        });
        store.compileContentRuleListForIdentifier_encodedContentRuleList_completionHandler(
            Some(&NSString::from_str(RULES_ALLOW_IMAGES_ID)),
            Some(&NSString::from_str(RULES_ALLOW_IMAGES)),
            Some(&allow_cb),
        );
    }
}

fn apply_rules(r: &mut Reader, allow_remote_images: bool) {
    // SAFETY: main-thread WebKit call on a live WKUserContentController.
    unsafe {
        let ucc = r.web.configuration().userContentController();
        ucc.removeAllContentRuleLists();
        let chosen = if allow_remote_images { r.allow_image_rules.as_ref().or(r.block_rules.as_ref()) } else { r.block_rules.as_ref() };
        if let Some(list) = chosen {
            ucc.addContentRuleList(list);
        }
        r.active_allow_images = allow_remote_images;
    }
}

fn load_now(r: &mut Reader, html: &str, allow_remote_images: bool) {
    apply_rules(r, allow_remote_images);
    r.did_finish_load = false;
    r.metrics.content_height = 0.0;
    r.metrics.scroll_y = 0.0;
    r.last_reported_height = None;
    r.delegate.ivars().allow_next.set(true);
    // SAFETY: main-thread WebKit call on a live webview.
    unsafe { r.web.loadHTMLString_baseURL(&NSString::from_str(html), None) };
}

fn apply_theme(web: &WKWebView, theme: crate::Theme) {
    let (r, g, b) = theme.surface_rgb();
    objc2::rc::autoreleasepool(|_| {
        // SAFETY: main-thread AppKit/WebKit calls on a live WKWebView.
        unsafe {
            let bg = NSColor::colorWithSRGBRed_green_blue_alpha(r, g, b, 1.0);
            web.setUnderPageBackgroundColor(Some(&bg));
            if let Some(class) = AnyClass::get(c"NSAppearance") {
                let name = match theme {
                    crate::Theme::Dark => ns_string!("NSAppearanceNameDarkAqua"),
                    crate::Theme::Light => ns_string!("NSAppearanceNameAqua"),
                };
                let appearance: *mut AnyObject = msg_send![class, appearanceNamed: name];
                let _: () = msg_send![web, setAppearance: appearance];
            }
        }
    });
}

fn load_or_queue(r: &mut Reader, html: String, allow_remote_images: bool) {
    if r.block_rules.is_some() {
        load_now(r, &html, allow_remote_images);
    } else {
        r.pending_load = Some((html, allow_remote_images));
    }
}

/// Updates the reader webview's background colour and native appearance to match `theme`.
/// If a sanitized body was loaded via [`load_body`], re-wraps and reloads it live.
pub fn set_theme(theme: crate::Theme) {
    if THEME.with(|t| t.replace(theme)) == theme {
        return;
    }
    READER.with(|r| {
        let mut r = r.borrow_mut();
        let Some(r) = r.as_mut() else { return };
        apply_theme(&r.web, theme);
        if let Some(body) = r.loaded_body.clone()
            && r.loaded_theme != Some(theme)
        {
            let allow = r.loaded_allow_images;
            let doc = crate::document_with_options(&body, crate::DocumentOptions { remote_images: allow, theme });
            r.loaded_theme = Some(theme);
            load_or_queue(r, doc, allow);
        }
    });
}

/// Shows a full HTML document (from [`crate::document`]) with all remote loads blocked.
pub fn load(html: &str) {
    load_with_remote_images(html, false);
}

/// Shows a full HTML document, optionally allowing remote image fetches (while still blocking
/// scripts, stylesheets, fonts and frames).
pub fn load_with_remote_images(html: &str, allow_remote_images: bool) {
    READER.with(|r| {
        let mut r = r.borrow_mut();
        let Some(r) = r.as_mut() else { return };
        r.loaded_body = None;
        r.loaded_theme = None;
        load_or_queue(r, html.to_owned(), allow_remote_images);
    });
}

/// Wraps a sanitized HTML body fragment with `theme` and loads it into the reader with remote
/// loads blocked, retaining the fragment so live theme switches reload automatically.
pub fn load_body(body_html: &str, theme: crate::Theme) {
    load_body_with_remote_images(body_html, theme, false);
}

/// [`load_body`], optionally allowing remote image fetches (the person chose "Load images" or
/// allowlisted the sender); scripts, stylesheets, fonts and frames stay blocked.
pub fn load_body_with_remote_images(body_html: &str, theme: crate::Theme, allow_remote_images: bool) {
    let prev = THEME.with(|t| t.replace(theme));
    let doc = crate::document_with_options(body_html, crate::DocumentOptions { remote_images: allow_remote_images, theme });
    READER.with(|r| {
        let mut r = r.borrow_mut();
        let Some(r) = r.as_mut() else { return };
        if prev != theme {
            apply_theme(&r.web, theme);
        }
        r.loaded_body = Some(body_html.to_owned());
        r.loaded_theme = Some(theme);
        r.loaded_allow_images = allow_remote_images;
        load_or_queue(r, doc, allow_remote_images);
    });
}

fn apply_visibility(r: &Reader) {
    let has_area = LAST_FRAMES.with(Cell::get).is_some();
    let hidden = HIDDEN.with(Cell::get) || !has_area;
    if hidden && reader_has_focus(r) {
        let _ = unfocus_reader(r);
    }
    r.clip.setHidden(hidden);
    r.web.setHidden(hidden);
}

/// Sets the WKWebView page zoom (`0.9..=1.5`) so HTML mail scales in lockstep with Penmail's UI
/// text size setting (`⌘+` / `⌘−` / `⌘0`).
pub fn set_zoom(zoom: f32) {
    let clamped = if zoom.is_finite() { zoom.clamp(0.5, 3.0) } else { 1.0 };
    let prev = ZOOM.with(Cell::get);
    if (prev - clamped).abs() < 1e-4 {
        return;
    }
    ZOOM.with(|z| z.set(clamped));
    READER.with(|r| {
        if let Some(r) = r.borrow().as_ref() {
            apply_zoom(&r.web, clamped);
        }
    });
}

fn apply_zoom(web: &WKWebView, zoom: f32) {
    // SAFETY: `WKWebView.pageZoom` (macOS 11+) setter called on the main thread.
    unsafe {
        let responds: bool = msg_send![web, respondsToSelector: sel!(setPageZoom:)];
        if responds {
            let _: () = msg_send![web, setPageZoom: f64::from(zoom)];
        }
    }
}

/// Moves the reader to `slot` (`[x, y, w, h]` in window points, top-left origin) clipped to
/// `clip` (the reading pane's visible scroll viewport, `[x, y, w, h]`).
///
/// The container `PenmailClipView` takes the visible intersection of `slot` and `clip`; the
/// webview sits inside it offset so its origin lines up with `slot`. When `slot` lies completely
/// outside `clip`, both views are hidden so they cannot draw or take clicks/focus.
pub fn set_frame(slot: [f32; 4], clip: [f32; 4]) {
    if LAST.with(Cell::get) == (slot, clip) {
        return;
    }
    LAST.with(|l| l.set((slot, clip)));
    let prev_frames = LAST_FRAMES.with(Cell::get);
    let frames = compute_view_frames(slot, clip);
    LAST_FRAMES.with(|l| l.set(frames));
    let web_to_measure = READER.with(|r| {
        let mut r = r.borrow_mut();
        let r = r.as_mut()?;
        let mut measure = None;
        if let Some(f) = frames {
            if prev_frames.is_none_or(|p| p.container != f.container) {
                let [x, y, w, h] = f.container.map(f64::from);
                r.clip.setFrame(CGRect::new(CGPoint::new(x, y), CGSize::new(w.max(0.0), h.max(0.0))));
            }
            if prev_frames.is_none_or(|p| p.web != f.web) {
                let [x, y, w, h] = f.web.map(f64::from);
                r.web.setFrame(CGRect::new(CGPoint::new(x, y), CGSize::new(w.max(0.0), h.max(0.0))));
            }
            r.metrics.slot_height = f.web[3];
            if r.did_finish_load && f.web[2] >= 40.0 && (f.web[2] - r.last_measured_width).abs() > 2.0 {
                measure = Some(r.web.clone());
            }
        } else if slot[2].is_finite() && slot[3].is_finite() && slot[2] >= 40.0 && slot[3] >= 1.0 {
            // Slot is currently scrolled offscreen: keep views hidden, but size `web` to the
            // real column width so WebKit measures natural content height before scrolling in.
            let cur = r.web.frame();
            if (cur.size.width as f32 - slot[2]).abs() > 0.5 || (cur.size.height as f32 - slot[3]).abs() > 0.5 {
                r.web.setFrame(CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(f64::from(slot[2]), f64::from(slot[3]))));
            }
            r.metrics.slot_height = slot[3];
            if r.did_finish_load && (slot[2] - r.last_measured_width).abs() > 2.0 {
                measure = Some(r.web.clone());
            }
        }
        apply_visibility(r);
        measure
    });
    if let Some(web) = web_to_measure {
        measure_content(&web);
    }
}

/// Hides or shows the reader without moving it (sheets and popovers over the reader pane).
pub fn set_visible(on: bool) {
    HIDDEN.with(|h| h.set(!on));
    READER.with(|r| {
        if let Some(r) = r.borrow().as_ref() {
            apply_visibility(r);
        }
    });
}

/// The UI never sees keys while the webview is first responder. This AppKit monitor returns
/// focus on Escape or Shift+Tab and calls `on_exit(shift_tab)`.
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
            ON_EXIT.with(|o| {
                if let Some(f) = o.borrow().as_ref() {
                    f(shift_tab)
                }
            });
            return std::ptr::null_mut();
        }
        event.as_ptr()
    });
    // SAFETY: registers a main-thread monitor; the token lives for the process.
    let token = unsafe { NSEvent::addLocalMonitorForEventsMatchingMask_handler(NSEventMask::KeyDown, &block) };
    std::mem::forget(token);
}

/// Gives the webview keyboard focus when visible and intersecting the viewport.
pub fn focus() -> bool {
    READER.with(|r| {
        let r = r.borrow();
        let Some(r) = r.as_ref() else { return false };
        if r.clip.isHidden() || r.web.isHidden() {
            return false;
        }
        r.web.window().is_some_and(|w| w.makeFirstResponder(Some(&r.web)))
    })
}

fn unfocus_reader(r: &Reader) -> bool {
    // SAFETY: superview read on the main thread; `clip`'s superview is `WinitView`.
    let (Some(win), Some(parent)) = (r.clip.window(), unsafe { r.clip.superview() }) else {
        return false;
    };
    win.makeFirstResponder(Some(&parent))
}

/// Hands keyboard focus back to the window's content view.
pub fn unfocus() -> bool {
    READER.with(|r| {
        let r = r.borrow();
        let Some(r) = r.as_ref() else { return false };
        unfocus_reader(r)
    })
}

fn reader_has_focus(r: &Reader) -> bool {
    let Some(win) = r.web.window() else {
        return false;
    };
    let Some(first) = win.firstResponder() else {
        return false;
    };
    let first: &NSObject = &first;
    // SAFETY: an NSResponder -> NSView class check on the main thread.
    let is_view: bool = unsafe { msg_send![first, isKindOfClass: NSView::class()] };
    if !is_view {
        return false;
    }
    // SAFETY: just checked it is an NSView.
    let view: &NSView = unsafe { &*(first as *const NSObject as *const NSView) };
    view.isDescendantOf(&r.web)
}

/// Whether the webview (or something inside it) is first responder.
pub fn has_focus() -> bool {
    READER.with(|r| {
        let r = r.borrow();
        let Some(r) = r.as_ref() else { return false };
        reader_has_focus(r)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rules_are_valid_json_and_block_first() {
        assert!(RULES.trim_start().starts_with('['));
        assert!(RULES.contains(r#""url-filter": ".*"}, "action": {"type": "block"}"#));
        // WebKit rejects disjunctions: one exception per scheme.
        assert!(!RULES.contains('|'));
        assert!(!RULES_ALLOW_IMAGES.contains('|'));
        assert!(RULES_ALLOW_IMAGES.contains(r#""resource-type": ["image"]"#));
    }

    #[test]
    fn only_web_and_mail_links_leave() {
        assert!(is_openable("https://lakeside.example"));
        assert!(is_openable("mailto:mira@lakeside.example"));
        assert!(!is_openable("javascript:alert(1)"));
        assert!(!is_openable("file:///etc/passwd"));
        assert!(!is_openable("data:text/html,hi"));
    }

    #[test]
    fn view_frames_clip_bottom_and_top_edges_and_hide_when_offscreen() {
        let clip = [640.0, 38.0, 800.0, 718.0]; // y: 38..756

        // Fully inside viewport: container matches slot, web at (0, 0).
        let inside = compute_view_frames([672.0, 220.0, 736.0, 400.0], clip).expect("inside");
        assert_eq!(inside.container, [672.0, 220.0, 736.0, 400.0]);
        assert_eq!(inside.web, [0.0, 0.0, 736.0, 400.0]);

        // Extending below viewport (long thread): clipped at y = 756.
        let low = compute_view_frames([672.0, 680.0, 736.0, 500.0], clip).expect("low");
        assert_eq!(low.container, [672.0, 680.0, 736.0, 76.0]);
        assert_eq!(low.web, [0.0, 0.0, 736.0, 500.0]);

        // Scrolled past both top and bottom edges: container fills viewport height, web offset negative.
        let tall = compute_view_frames([672.0, -120.0, 736.0, 1200.0], clip).expect("tall");
        assert_eq!(tall.container, [672.0, 38.0, 736.0, 718.0]);
        assert_eq!(tall.web, [0.0, -158.0, 736.0, 1200.0]);

        // Completely below or above viewport: hidden (`None`).
        assert!(compute_view_frames([672.0, 760.0, 736.0, 500.0], clip).is_none());
        assert!(compute_view_frames([672.0, -520.0, 736.0, 500.0], clip).is_none());
        assert!(compute_view_frames([672.0, 220.0, 736.0, 400.0], [0.0; 4]).is_none());
        assert!(compute_view_frames([f32::NAN, 0.0, 100.0, 100.0], clip).is_none());
    }

    #[test]
    fn wheel_forwarding_avoids_double_scroll_trap() {
        // Normal full-height email fits inside slot: vertical scroll goes to outer scroll view.
        let fit = ScrollMetrics { content_height: 820.0, slot_height: 820.0, content_width: 736.0, client_width: 736.0, scroll_y: 0.0 };
        assert!(should_forward_wheel(0.0, -12.0, fit));
        assert!(should_forward_wheel(0.0, 12.0, fit));
        assert!(should_forward_wheel(10.0, 0.0, fit));

        // Wide HTML table keeps horizontal wheel, forwards vertical wheel.
        let wide = ScrollMetrics { content_width: 1100.0, ..fit };
        assert!(!should_forward_wheel(-14.0, 0.0, wide));
        assert!(should_forward_wheel(0.0, -14.0, wide));

        // Capped ultra-tall email hands off to outer scroll at top and bottom boundaries.
        let capped_top =
            ScrollMetrics { content_height: 9000.0, slot_height: 6000.0, content_width: 736.0, client_width: 736.0, scroll_y: 0.0 };
        assert!(should_forward_wheel(0.0, 10.0, capped_top)); // up at top -> outer scroll
        assert!(!should_forward_wheel(0.0, -10.0, capped_top)); // down at top -> inner scroll

        let capped_mid = ScrollMetrics { scroll_y: 1200.0, ..capped_top };
        assert!(!should_forward_wheel(0.0, 10.0, capped_mid));
        assert!(!should_forward_wheel(0.0, -10.0, capped_mid));

        let capped_bottom = ScrollMetrics { scroll_y: 3000.0, ..capped_top };
        assert!(!should_forward_wheel(0.0, 10.0, capped_bottom)); // up at bottom -> inner scroll
        assert!(should_forward_wheel(0.0, -10.0, capped_bottom)); // down at bottom -> outer scroll
    }

    #[test]
    fn parses_layout_metrics_probe() {
        assert_eq!(parse_content_metrics("842,736,736,0"), Some((842.0, 736.0, 736.0, 0.0)));
        assert_eq!(parse_content_metrics(" 1420, 900, 734, 120 \n"), Some((1420.0, 900.0, 734.0, 120.0)));
        assert_eq!(parse_content_metrics("bad"), None);
        assert_eq!(parse_content_metrics("-1,736,736,0"), None);
    }
}
