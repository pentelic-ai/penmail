//! Native macOS Quick Look (`QLPreviewPanel`), Preview hand-off, Calendar `.ics` hand-off,
//! and restrictive temporary file materialization for drag-out / Share / Quick Look.
//!
//! All AppKit/QuickLookUI calls run on the main thread; the data source lives in a thread-local.
#![allow(unsafe_code, dead_code)]

use std::cell::RefCell;
use std::path::{Path, PathBuf};

use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject, NSObject, NSObjectProtocol};
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::NSWorkspace;
use objc2_foundation::{NSString, NSURL};

thread_local! {
    static DATA_SOURCE: RefCell<Option<Retained<PreviewDataSource>>> = const { RefCell::new(None) };
}

#[derive(Default)]
struct DataSourceIvars {
    urls: RefCell<Vec<Retained<NSURL>>>,
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements; PreviewDataSource does not implement Drop.
    #[unsafe(super = NSObject)]
    #[thread_kind = MainThreadOnly]
    #[ivars = DataSourceIvars]
    struct PreviewDataSource;

    unsafe impl NSObjectProtocol for PreviewDataSource {}

    impl PreviewDataSource {
        #[unsafe(method(numberOfPreviewItemsInPreviewPanel:))]
        fn number_of_items(&self, _panel: *mut AnyObject) -> isize {
            self.ivars().urls.borrow().len() as isize
        }

        #[unsafe(method(previewPanel:previewItemAtIndex:))]
        fn item_at_index(&self, _panel: *mut AnyObject, index: isize) -> *const AnyObject {
            if index < 0 {
                return std::ptr::null();
            }
            let urls = self.ivars().urls.borrow();
            urls.get(index as usize)
                .map(|u| Retained::as_ptr(u).cast::<AnyObject>())
                .unwrap_or(std::ptr::null())
        }
    }
);

/// Dynamically loads `QuickLookUI.framework` if not already loaded, returning the `QLPreviewPanel` class.
fn panel_class() -> Option<&'static AnyClass> {
    if let Some(cls) = AnyClass::get(c"QLPreviewPanel") {
        return Some(cls);
    }
    let bundle_cls = AnyClass::get(c"NSBundle")?;
    let path = NSString::from_str("/System/Library/Frameworks/QuickLookUI.framework");
    // SAFETY: NSBundle +bundleWithPath: and -load on a standard system framework path.
    unsafe {
        let bundle: *mut AnyObject = msg_send![bundle_cls, bundleWithPath: &*path];
        if !bundle.is_null() {
            let _: bool = msg_send![bundle, load];
        }
    }
    AnyClass::get(c"QLPreviewPanel")
}

/// Whether `QLPreviewPanel` is available on this Mac.
pub fn available() -> bool {
    panel_class().is_some()
}

/// Opens the native macOS `QLPreviewPanel` displaying `paths`, focused on `index`.
/// Returns `false` in headless runs, when `paths` is empty, or if Quick Look is unavailable.
pub fn show(paths: &[PathBuf], index: usize) -> bool {
    if rune::is_headless() || paths.is_empty() || std::env::var_os("PENMAIL_NO_OPEN").is_some() {
        return false;
    }
    let Some(mtm) = MainThreadMarker::new() else {
        return false;
    };
    let Some(cls) = panel_class() else {
        return false;
    };
    let urls: Vec<Retained<NSURL>> =
        paths.iter().filter(|p| p.exists()).map(|p| NSURL::fileURLWithPath(&NSString::from_str(&p.to_string_lossy()))).collect();
    if urls.is_empty() {
        return false;
    }
    let idx = index.min(urls.len() - 1) as isize;
    // SAFETY: main-thread QuickLookUI calls on live QLPreviewPanel and PreviewDataSource.
    unsafe {
        let panel: *mut AnyObject = msg_send![cls, sharedPreviewPanel];
        if panel.is_null() {
            return false;
        }
        let ds: Retained<PreviewDataSource> = DATA_SOURCE.with(|cell| {
            let mut slot = cell.borrow_mut();
            let ds = slot.get_or_insert_with(|| {
                let this = PreviewDataSource::alloc(mtm).set_ivars(DataSourceIvars::default());
                msg_send![super(this), init]
            });
            *ds.ivars().urls.borrow_mut() = urls;
            ds.clone()
        });
        let ds_ptr: *const AnyObject = Retained::as_ptr(&ds).cast();
        let _: () = msg_send![panel, setDataSource: ds_ptr];
        let _: () = msg_send![panel, reloadData];
        let _: () = msg_send![panel, setCurrentPreviewItemIndex: idx];
        let _: () = msg_send![panel, makeKeyAndOrderFront: std::ptr::null::<AnyObject>()];
    }
    true
}

/// Closes the native `QLPreviewPanel` if it exists and is visible.
pub fn close() {
    if rune::is_headless() || MainThreadMarker::new().is_none() {
        return;
    }
    let Some(cls) = AnyClass::get(c"QLPreviewPanel") else {
        return;
    };
    // SAFETY: main-thread QLPreviewPanel visibility check and orderOut.
    unsafe {
        let exists: bool = msg_send![cls, sharedPreviewPanelExists];
        if !exists {
            return;
        }
        let panel: *mut AnyObject = msg_send![cls, sharedPreviewPanel];
        if !panel.is_null() {
            let _: () = msg_send![panel, orderOut: std::ptr::null::<AnyObject>()];
        }
    }
}

/// Whether the native `QLPreviewPanel` is currently visible.
pub fn is_visible() -> bool {
    if rune::is_headless() || MainThreadMarker::new().is_none() {
        return false;
    }
    let Some(cls) = AnyClass::get(c"QLPreviewPanel") else {
        return false;
    };
    // SAFETY: main-thread QLPreviewPanel class and visibility checks.
    unsafe {
        let exists: bool = msg_send![cls, sharedPreviewPanelExists];
        if !exists {
            return false;
        }
        let panel: *mut AnyObject = msg_send![cls, sharedPreviewPanel];
        if panel.is_null() {
            return false;
        }
        msg_send![panel, isVisible]
    }
}

/// Opens a file with its default macOS handler (Preview for PDFs/images, Calendar for `.ics`).
pub fn open_file(path: &Path) -> bool {
    if rune::is_headless() || std::env::var_os("PENMAIL_NO_OPEN").is_some() || !path.exists() {
        return false;
    }
    let url = NSURL::fileURLWithPath(&NSString::from_str(&path.to_string_lossy()));
    NSWorkspace::sharedWorkspace().openURL(&url)
}

/// Restrictive temp directory holding decrypted attachment previews for Quick Look, Preview,
/// Share, and Finder drag-out. Cleaned up on close or switch.
pub fn temp_root() -> PathBuf {
    std::env::temp_dir().join("penmail-ql")
}

/// Deterministic restrictive temp file path for `(message_id, att_id, safe_filename)` without
/// touching the filesystem.
pub fn temp_path(message_id: &str, att_id: &str, safe_filename: &str) -> PathBuf {
    let key = format!("{message_id}:{att_id}");
    let hash: String = pm_crypto::sha256(key.as_bytes()).iter().take(8).map(|b| format!("{b:02x}")).collect();
    temp_root().join(hash).join(safe_filename)
}

/// Writes decrypted attachment bytes to a restrictive (`0700`) temporary file with `safe_filename`
/// so macOS Quick Look, Preview, Calendar, Share, and drag-out see the real extension and UTI.
pub fn materialize_temp(message_id: &str, att_id: &str, safe_filename: &str, bytes: &[u8]) -> std::io::Result<PathBuf> {
    let path = temp_path(message_id, att_id, safe_filename);
    let dir = path.parent().unwrap_or_else(|| Path::new("."));
    std::fs::create_dir_all(dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(temp_root(), std::fs::Permissions::from_mode(0o700));
        let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700));
    }
    std::fs::write(&path, bytes)?;
    Ok(path)
}

/// Removes all temporary decrypted attachment files created for Quick Look / drag-out.
pub fn cleanup_temp() {
    let root = temp_root();
    if root.exists() {
        let _ = std::fs::remove_dir_all(root);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quicklook_framework_loads_and_temp_materializes_cleanly() {
        assert!(available(), "QuickLookUI.framework should be available on macOS");
        let p = materialize_temp("msg-test-ql", "att-1", "contract.pdf", b"%PDF-1.7 test").expect("write temp");
        assert!(p.exists());
        assert_eq!(std::fs::read(&p).expect("read"), b"%PDF-1.7 test");
        let _ = std::fs::remove_file(&p);
    }
}
