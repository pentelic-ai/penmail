//! The HTML mail reader: a sandboxed `WKWebView` placed as a child `NSView` of the app window's
//! content view, its frame following a UI-drawn rect. Proven in the Rune spike
//! (`spike/rune/REPORT.md`, branch `spike/rune`).
//!
//! Attaching (Rune):
//! - `App::on_window` → `WindowHandle::with_raw_handle` gives the AppKit `ns_view` (winit's
//!   `WinitView`, flipped, so window points are the subview frame directly). Call [`attach`].
//! - Each drawn frame, `App::on_frame_drawn` reads the slot's drawn rect (`rt.presented(key)`)
//!   and calls [`set_frame`]. Use the *drawn* rect, not the layout target, or the view jumps to
//!   the end of a spring for a frame.
//! - Nothing drawn by the UI can sit over the webview (it's an AppKit view above the Metal
//!   layer): hide it with [`set_visible`] while a sheet or popover covers the reader.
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

use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject, NSObject, NSObjectProtocol, ProtocolObject, Sel};
use objc2::{ClassType, DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{NSColor, NSEvent, NSMenu, NSMenuItem, NSView, NSWorkspace};
use objc2_core_foundation::{CGPoint, CGRect, CGSize};
use objc2_foundation::{NSError, NSString, NSURL, ns_string};
use objc2_web_kit::{
    WKContentRuleList, WKContentRuleListStore, WKNavigationAction, WKNavigationActionPolicy, WKNavigationDelegate, WKNavigationType,
    WKUIDelegate, WKWebView, WKWebViewConfiguration, WKWebpagePreferences, WKWebsiteDataStore, WKWindowFeatures,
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

type ExitHook = Option<Box<dyn Fn(bool)>>;
type ContextMenuHook = Option<Box<dyn Fn(ContextAction)>>;

thread_local! {
    static READER: RefCell<Option<Reader>> = const { RefCell::new(None) };
    static LAST: Cell<[f32; 4]> = const { Cell::new([0.0; 4]) };
    static HIDDEN: Cell<bool> = const { Cell::new(false) };
    static THEME: Cell<crate::Theme> = const { Cell::new(crate::Theme::Dark) };
    static ON_EXIT: RefCell<ExitHook> = const { RefCell::new(None) };
    static ON_CONTEXT: RefCell<ContextMenuHook> = const { RefCell::new(None) };
    static MENU_TARGET: RefCell<Option<Retained<MenuTarget>>> = const { RefCell::new(None) };
}

struct Reader {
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
    // SAFETY: WKWebView supports standard AppKit subclassing for `willOpenMenu:withEvent:`;
    // PenmailWebView adds no ivars and no Drop.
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

/// Creates the reader inside `ns_view` (the window's content view). Main thread only; a second
/// call replaces the first reader.
pub fn attach(ns_view: *mut std::ffi::c_void) {
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    if ns_view.is_null() {
        return;
    }
    detach();
    // SAFETY: `ns_view` is the window's live NSView, borrowed on the main thread.
    let parent: &NSView = unsafe { &*(ns_view as *const NSView) };
    // SAFETY: WebKit configuration setters on fresh objects, main thread.
    let (web, delegate) = unsafe {
        let config = WKWebViewConfiguration::new(mtm);
        config.setWebsiteDataStore(&WKWebsiteDataStore::nonPersistentDataStore(mtm));
        let page = WKWebpagePreferences::new(mtm);
        page.setAllowsContentJavaScript(false);
        config.setDefaultWebpagePreferences(Some(&page));
        let prefs = config.preferences();
        prefs.setJavaScriptCanOpenWindowsAutomatically(false);
        prefs.setTabFocusesLinks(true);
        let frame = CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(10.0, 10.0));
        let web: Retained<PenmailWebView> = {
            let this = PenmailWebView::alloc(mtm).set_ivars(());
            msg_send![super(this), initWithFrame: frame, configuration: &*config]
        };
        let delegate: Retained<Delegate> = {
            let this = Delegate::alloc(mtm).set_ivars(DelegateIvars::default());
            msg_send![super(this), init]
        };
        web.setNavigationDelegate(Some(ProtocolObject::from_ref(&*delegate)));
        web.setUIDelegate(Some(ProtocolObject::from_ref(&*delegate)));
        web.setInspectable(cfg!(debug_assertions));
        web.setHidden(true);
        apply_theme(&web, THEME.with(Cell::get));
        parent.addSubview(&web);
        (web, delegate)
    };
    READER.with(|r| {
        *r.borrow_mut() = Some(Reader {
            web,
            delegate,
            block_rules: None,
            allow_image_rules: None,
            active_allow_images: false,
            pending_load: None,
            loaded_body: None,
            loaded_theme: None,
            loaded_allow_images: false,
        })
    });
    LAST.with(|l| l.set([0.0; 4]));
    compile_rules(mtm);
}

/// Removes the reader from its window (call from `on_window_released`).
pub fn detach() {
    READER.with(|r| {
        if let Some(r) = r.borrow_mut().take() {
            r.web.removeFromSuperview();
        }
    });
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
    let [_, _, w, h] = LAST.with(|l| l.get());
    r.web.setHidden(HIDDEN.with(|h| h.get()) || w < 1.0 || h < 1.0);
}

/// Moves the reader to `[x, y, w, h]` in window points (top-left origin).
pub fn set_frame(rect: [f32; 4]) {
    if LAST.with(|l| l.get()) == rect {
        return;
    }
    LAST.with(|l| l.set(rect));
    READER.with(|r| {
        let r = r.borrow();
        let Some(r) = r.as_ref() else { return };
        let [x, y, w, h] = rect.map(f64::from);
        r.web.setFrame(CGRect::new(CGPoint::new(x, y), CGSize::new(w.max(0.0), h.max(0.0))));
        apply_visibility(r);
    });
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

/// Gives the webview keyboard focus.
pub fn focus() -> bool {
    READER.with(|r| {
        let r = r.borrow();
        let Some(r) = r.as_ref() else { return false };
        r.web.window().is_some_and(|w| w.makeFirstResponder(Some(&r.web)))
    })
}

/// Hands keyboard focus back to the window's content view.
pub fn unfocus() -> bool {
    READER.with(|r| {
        let r = r.borrow();
        let Some(r) = r.as_ref() else { return false };
        // SAFETY: superview read on the main thread.
        let (Some(win), Some(parent)) = (r.web.window(), unsafe { r.web.superview() }) else {
            return false;
        };
        win.makeFirstResponder(Some(&parent))
    })
}

/// Whether the webview (or something inside it) is first responder.
pub fn has_focus() -> bool {
    READER.with(|r| {
        let r = r.borrow();
        let Some(r) = r.as_ref() else { return false };
        let Some(win) = r.web.window() else {
            return false;
        };
        let Some(first) = win.firstResponder() else {
            return false;
        };
        let first: &NSObject = &first;
        // SAFETY: an NSResponder → NSView class check on the main thread.
        let is_view: bool = unsafe { msg_send![first, isKindOfClass: NSView::class()] };
        if !is_view {
            return false;
        }
        // SAFETY: just checked it is an NSView.
        let view: &NSView = unsafe { &*(first as *const NSObject as *const NSView) };
        view.isDescendantOf(&r.web)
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
}
