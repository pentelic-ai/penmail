//! Default mail app (`mailto:` RFC 6068 handler + `NSWorkspace` registration),
//! deep links (`penmail://message/<id>`), and macOS Services ("Send with Penmail").

use pm_core::MessageId;

/// Parsed fields from an RFC 6068 `mailto:` URL.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MailtoDraft {
    pub to: Vec<String>,
    pub cc: Vec<String>,
    pub bcc: Vec<String>,
    pub subject: Option<String>,
    pub body: Option<String>,
    pub in_reply_to: Option<String>,
}

/// Parses an RFC 6068 `mailto:` URL into compose fields.
/// Returns `None` if `raw` does not start with `mailto:` (case-insensitive).
pub fn parse_mailto(raw: &str) -> Option<MailtoDraft> {
    let trimmed = raw.trim();
    let prefix = trimmed.get(..7)?;
    if !prefix.eq_ignore_ascii_case("mailto:") {
        return None;
    }
    let rest = &trimmed[7..];
    let (addr_part, query_part) = match rest.split_once('?') {
        Some((a, q)) => (a, Some(q)),
        None => (rest, None),
    };
    let mut draft = MailtoDraft::default();
    let push_addrs = |target: &mut Vec<String>, s: &str| {
        for part in s.split(',') {
            let decoded = percent_decode(part).trim().to_owned();
            if !decoded.is_empty() {
                target.push(decoded);
            }
        }
    };
    push_addrs(&mut draft.to, addr_part);
    if let Some(query) = query_part {
        for pair in query.split('&') {
            if pair.is_empty() {
                continue;
            }
            let (k, v) = match pair.split_once('=') {
                Some((k, v)) => (percent_decode(k).trim().to_ascii_lowercase(), percent_decode(v)),
                None => continue,
            };
            match k.as_str() {
                "to" => push_addrs(&mut draft.to, &v),
                "cc" => push_addrs(&mut draft.cc, &v),
                "bcc" => push_addrs(&mut draft.bcc, &v),
                "subject" => draft.subject = Some(v),
                "body" => draft.body = Some(v),
                "in-reply-to" => {
                    let clean = v.trim().trim_start_matches('<').trim_end_matches('>').to_owned();
                    if !clean.is_empty() {
                        draft.in_reply_to = Some(clean);
                    }
                }
                _ => {}
            }
        }
    }
    Some(draft)
}

/// Decodes `%XX` sequences in RFC 6068 `mailto:` components (preserves `+` literally per RFC 6068).
fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2]))
        {
            out.push((hi << 4) | lo);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn percent_encode(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for b in input.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(char::from(b));
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// Builds a copyable deep link to a message (`penmail://message/<encoded-id>`).
pub fn format_message_link(id: &MessageId) -> String {
    let scheme = pm_cloud::Flavor::current().url_scheme();
    format!("{scheme}://message/{}", percent_encode(id.as_str()))
}

/// Parses a `penmail://message/<encoded-id>` deep link back into a [`MessageId`].
pub fn parse_message_link(raw: &str, scheme: &str) -> Option<MessageId> {
    let prefix = format!("{scheme}://message/");
    let encoded = raw.trim().strip_prefix(&prefix)?;
    let decoded = percent_decode(encoded);
    (!decoded.is_empty()).then(|| MessageId::new(decoded))
}

/// Returns true for `{scheme}://billing/refresh` (with optional trailing `/`, `?query`, or `#fragment`).
pub fn is_billing_refresh_link(raw: &str, scheme: &str) -> bool {
    let trimmed = raw.trim();
    let prefix = format!("{scheme}://billing/refresh");
    let Some(rest) = trimmed.strip_prefix(&prefix) else {
        return false;
    };
    rest.is_empty() || rest.starts_with('/') || rest.starts_with('?') || rest.starts_with('#')
}

/// Classifies text received from macOS Services ("Send with Penmail"): if it is a single email
/// address, treat it as `To:`; otherwise place it in the draft body.
pub fn draft_from_service_text(text: &str) -> MailtoDraft {
    let trimmed = text.trim();
    if let Some(mailto) = parse_mailto(trimmed) {
        return mailto;
    }
    if !trimmed.contains(char::is_whitespace)
        && let Some((local, domain)) = trimmed.split_once('@')
        && !local.is_empty()
        && domain.contains('.')
    {
        return MailtoDraft { to: vec![trimmed.to_owned()], ..MailtoDraft::default() };
    }
    MailtoDraft { body: Some(text.to_owned()), ..MailtoDraft::default() }
}

/// Registers Penmail as the macOS default handler for `mailto:` URLs (requires a `.app` bundle).
pub fn set_as_default_mail_app(done: impl FnOnce(Result<(), String>) + Send + 'static) {
    #[cfg(target_os = "macos")]
    {
        if rune::is_headless() || cfg!(test) {
            done(Err("Only available in the desktop app.".into()));
            return;
        }
        mac::set_default_mailto(done);
    }
    #[cfg(not(target_os = "macos"))]
    done(Err("Default mail app registration is macOS-only.".into()));
}

/// Whether Penmail is currently the system default `mailto:` handler.
pub fn is_default_mail_app() -> bool {
    #[cfg(target_os = "macos")]
    {
        if rune::is_headless() || cfg!(test) {
            return false;
        }
        mac::is_default_mailto()
    }
    #[cfg(not(target_os = "macos"))]
    false
}

/// Installs the macOS `NSServices` provider (`sendWithPenmail:userData:error:`) on `NSApplication`.
pub fn install_services_provider(handle: rune::AppHandle<crate::state::AppState>) {
    #[cfg(target_os = "macos")]
    {
        if rune::is_headless() || cfg!(test) {
            return;
        }
        mac::install_provider(handle);
    }
    #[cfg(not(target_os = "macos"))]
    let _ = handle;
}

#[cfg(target_os = "macos")]
#[allow(unsafe_code)]
mod mac {
    use std::sync::{Mutex, OnceLock};

    use block2::RcBlock;
    use objc2::rc::Retained;
    use objc2::runtime::{AnyObject, NSObject};
    use objc2::{AnyThread, MainThreadMarker, define_class, msg_send};
    use objc2_app_kit::{NSApplication, NSPasteboard, NSPasteboardTypeString, NSWorkspace};
    use objc2_foundation::{NSBundle, NSError, NSString, NSURL};

    use super::draft_from_service_text;

    static PROVIDER_APP: OnceLock<Mutex<Option<rune::AppHandle<crate::state::AppState>>>> = OnceLock::new();
    static PROVIDER_OBJ: OnceLock<Retained<ServicesProvider>> = OnceLock::new();

    // SAFETY: created once on the main thread and retained for process lifetime; AppKit only
    // invokes `sendWithPenmail:userData:error:` on the main thread.
    unsafe impl Send for ServicesProvider {}
    unsafe impl Sync for ServicesProvider {}

    define_class!(
        // SAFETY: NSObject has no subclassing requirements; ServicesProvider has no ivars and no Drop.
        #[unsafe(super = NSObject)]
        #[name = "PenmailServicesProvider"]
        struct ServicesProvider;

        impl ServicesProvider {
            #[unsafe(method(sendWithPenmail:userData:error:))]
            fn send_with_penmail(&self, pboard: &NSPasteboard, _user_data: Option<&NSString>, _error: *mut *mut NSString) {
                // SAFETY: `NSPasteboardTypeString` is a static AppKit pasteboard type constant.
                let text = pboard
                    .stringForType(unsafe { NSPasteboardTypeString })
                    .or_else(|| pboard.stringForType(&NSString::from_str("public.utf8-plain-text")))
                    .or_else(|| pboard.stringForType(&NSString::from_str("public.url")))
                    .map(|s| s.to_string());
                let Some(text) = text.filter(|t| !t.trim().is_empty()) else { return };
                let draft = draft_from_service_text(&text);
                if let Some(lock) = PROVIDER_APP.get()
                    && let Ok(guard) = lock.lock()
                    && let Some(handle) = guard.as_ref()
                {
                    let open_handle = handle.clone();
                    handle.update(move |s, _| {
                        s.open_mailto(&draft);
                    });
                    open_handle.open();
                    rune_notify::bring_to_front();
                }
            }
        }
    );

    pub(super) fn install_provider(handle: rune::AppHandle<crate::state::AppState>) {
        let Some(mtm) = MainThreadMarker::new() else { return };
        let lock = PROVIDER_APP.get_or_init(|| Mutex::new(None));
        if let Ok(mut guard) = lock.lock() {
            *guard = Some(handle);
        }
        let provider = PROVIDER_OBJ.get_or_init(|| {
            let this = ServicesProvider::alloc().set_ivars(());
            // SAFETY: standard `-[NSObject init]` on a freshly allocated NSObject subclass.
            unsafe { msg_send![super(this), init] }
        });
        let app = NSApplication::sharedApplication(mtm);
        // SAFETY: `setServicesProvider:` accepts any Objective-C object responding to NSServices selectors.
        unsafe {
            let _: () = msg_send![&app, setServicesProvider: &**provider];
        }
    }

    pub(super) fn is_default_mailto() -> bool {
        let bundle_url = NSBundle::mainBundle().bundleURL();
        let Some(mailto_url) = NSURL::URLWithString(&NSString::from_str("mailto:test@example.com")) else {
            return false;
        };
        let ws = NSWorkspace::sharedWorkspace();
        let Some(handler) = ws.URLForApplicationToOpenURL(&mailto_url) else {
            return false;
        };
        handler.absoluteString() == bundle_url.absoluteString()
    }

    pub(super) fn set_default_mailto(done: impl FnOnce(Result<(), String>) + Send + 'static) {
        let bundle = NSBundle::mainBundle();
        let path = bundle.bundlePath().to_string();
        if !path.ends_with(".app") {
            done(Err("Run Penmail.app to register as the default mail app.".into()));
            return;
        }
        let bundle_url = bundle.bundleURL();
        let ws = NSWorkspace::sharedWorkspace();
        let cb = Mutex::new(Some(done));
        let block = RcBlock::new(move |err: *mut NSError| {
            let res = if err.is_null() {
                Ok(())
            } else {
                // SAFETY: non-null NSError passed by NSWorkspace completion handler.
                let desc = unsafe { (&*err).localizedDescription().to_string() };
                Err(desc)
            };
            if let Ok(mut guard) = cb.lock()
                && let Some(f) = guard.take()
            {
                f(res);
            }
        });
        let scheme = NSString::from_str("mailto");
        // SAFETY: macOS 12+ `NSWorkspace` API (`setDefaultApplicationAtURL:toOpenURLsWithScheme:completionHandler:`).
        unsafe {
            let _: () = msg_send![
                &ws,
                setDefaultApplicationAtURL: &*bundle_url,
                toOpenURLsWithScheme: &*scheme,
                completionHandler: &*block as *const _ as *const AnyObject
            ];
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_rfc_6068_mailto_urls() {
        let d = parse_mailto(
            "mailto:jordan@brightwater.example,mira@lakeside.example?subject=Q3%20Export%20%2B%20Notes&cc=sam@oakline.example&bcc=audit@northwind.example&body=Line%201%0ALine%202&in-reply-to=%3Cmsg1@lakeside.example%3E",
        )
        .expect("mailto");
        assert_eq!(d.to, vec!["jordan@brightwater.example", "mira@lakeside.example"]);
        assert_eq!(d.cc, vec!["sam@oakline.example"]);
        assert_eq!(d.bcc, vec!["audit@northwind.example"]);
        assert_eq!(d.subject.as_deref(), Some("Q3 Export + Notes"));
        assert_eq!(d.body.as_deref(), Some("Line 1\nLine 2"));
        assert_eq!(d.in_reply_to.as_deref(), Some("msg1@lakeside.example"));

        // Case-insensitive scheme and query keys, plus query-only `to=`
        let d2 = parse_mailto("MAILTO:?TO=alex@northwind.example&SUBJECT=Hi").expect("mailto2");
        assert_eq!(d2.to, vec!["alex@northwind.example"]);
        assert_eq!(d2.subject.as_deref(), Some("Hi"));

        assert!(parse_mailto("https://pentelic.ai").is_none());
    }

    #[test]
    fn message_links_round_trip() {
        let id = MessageId::new("sample-0/INBOX:1:100");
        let url = format_message_link(&id);
        let scheme = pm_cloud::Flavor::current().url_scheme();
        assert!(url.starts_with(&format!("{scheme}://message/")));
        assert_eq!(parse_message_link(&url, scheme), Some(id));
    }

    #[test]
    fn billing_refresh_links_match_exact_path() {
        assert!(is_billing_refresh_link("penmail://billing/refresh", "penmail"));
        assert!(is_billing_refresh_link("penmail://billing/refresh/", "penmail"));
        assert!(is_billing_refresh_link("penmail://billing/refresh?checkout=success", "penmail"));
        assert!(is_billing_refresh_link("  penmail-dev://billing/refresh  ", "penmail-dev"));
        assert!(!is_billing_refresh_link("penmail://billing/refresh-other", "penmail"));
        assert!(!is_billing_refresh_link("penmail-dev://billing/refresh", "penmail"));
        assert!(!is_billing_refresh_link("https://pentelic.ai/pricing", "penmail"));
    }

    #[test]
    fn services_text_distinguishes_email_from_body() {
        let a = draft_from_service_text("  jordan@brightwater.example  ");
        assert_eq!(a.to, vec!["jordan@brightwater.example"]);
        assert_eq!(a.body, None);

        let b = draft_from_service_text("Can you check the Q3 PDF export?");
        assert!(b.to.is_empty());
        assert_eq!(b.body.as_deref(), Some("Can you check the Q3 PDF export?"));
    }
}
