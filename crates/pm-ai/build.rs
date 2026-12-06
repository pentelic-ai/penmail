//! Compiles the small Swift static library that bridges Apple's FoundationModels framework
//! through a C ABI.
//!
//! Only compiles and links on macOS Apple silicon (`aarch64-apple-darwin`) when the active macOS
//! SDK actually ships `FoundationModels.framework` (macOS 26 SDK or newer). On Intel macOS,
//! older SDKs, and non-macOS targets, the build succeeds cleanly without linking FoundationModels
//! and `pm-ai` reports the feature as unavailable at runtime.

use std::env;
use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    println!("cargo:rustc-check-cfg=cfg(pm_ai_foundation_models)");
    println!("cargo:rerun-if-changed=swift/FoundationModelsBridge.swift");
    println!("cargo:rerun-if-env-changed=MACOSX_DEPLOYMENT_TARGET");
    println!("cargo:rerun-if-env-changed=DEVELOPER_DIR");
    println!("cargo:rerun-if-env-changed=SDKROOT");

    let target_os = env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let target_arch = env::var("CARGO_CFG_TARGET_ARCH").unwrap_or_default();
    if target_os != "macos" || target_arch != "aarch64" {
        return;
    }

    let Some(sdk) = find_macos_sdk() else {
        return;
    };
    let framework = sdk.join("System/Library/Frameworks/FoundationModels.framework");
    if !framework.exists() {
        return;
    }

    let swiftc = find_swiftc();
    let deploy = env::var("MACOSX_DEPLOYMENT_TARGET").ok().filter(|v| !v.is_empty()).unwrap_or_else(|| "15.0".to_owned());
    let swift_target = format!("arm64-apple-macos{deploy}");

    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR is set by Cargo"));
    let lib_path = out_dir.join("libpm_ai_fm.a");
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR is set"));
    let swift_src = manifest_dir.join("swift/FoundationModelsBridge.swift");

    let status = Command::new(&swiftc)
        .args(["-parse-as-library", "-emit-library", "-static", "-O", "-target", &swift_target, "-sdk"])
        .arg(&sdk)
        .args(["-module-name", "PmAiFoundationModels"])
        .arg(&swift_src)
        .arg("-o")
        .arg(&lib_path)
        .status()
        .expect("failed to invoke swiftc for pm-ai FoundationModels bridge");

    assert!(status.success(), "swiftc failed compiling FoundationModelsBridge.swift");

    println!("cargo:rustc-link-search=native={}", out_dir.display());
    println!("cargo:rustc-link-lib=static=pm_ai_fm");

    for dir in swift_runtime_paths(&swiftc, &sdk) {
        println!("cargo:rustc-link-search=native={}", dir.display());
    }
    // Rust defaults macOS deployment target to 11.0 when MACOSX_DEPLOYMENT_TARGET is unset,
    // which causes ld to emit `@rpath/libswift_Concurrency.dylib`. Adding `/usr/lib/swift` lets
    // dev/test binaries resolve it directly from macOS's dyld shared cache.
    println!("cargo:rustc-link-arg=-Wl,-rpath,/usr/lib/swift");

    println!("cargo:rustc-cfg=pm_ai_foundation_models");
}

fn find_macos_sdk() -> Option<PathBuf> {
    if let Ok(root) = env::var("SDKROOT")
        && !root.is_empty()
    {
        let p = PathBuf::from(root);
        if p.exists() {
            return Some(p);
        }
    }
    let out = Command::new("xcrun").args(["--sdk", "macosx", "--show-sdk-path"]).output().ok()?;
    if !out.status.success() {
        return None;
    }
    let s = String::from_utf8(out.stdout).ok()?.trim().to_owned();
    if s.is_empty() { None } else { Some(PathBuf::from(s)) }
}

fn find_swiftc() -> PathBuf {
    if let Ok(out) = Command::new("xcrun").args(["--find", "swiftc"]).output()
        && out.status.success()
        && let Ok(s) = String::from_utf8(out.stdout)
    {
        let trimmed = s.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed);
        }
    }
    PathBuf::from("swiftc")
}

fn swift_runtime_paths(swiftc: &Path, sdk: &Path) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    let sdk_swift = sdk.join("usr/lib/swift");
    if sdk_swift.exists() {
        dirs.push(sdk_swift);
    }
    if let Ok(out) = Command::new(swiftc).arg("-print-target-info").output()
        && out.status.success()
        && let Ok(text) = String::from_utf8(out.stdout)
    {
        // Minimal extraction of the quoted strings inside `"runtimeLibraryPaths": [ ... ]`
        // so build.rs needs no build-dependencies.
        if let Some(idx) = text.find("\"runtimeLibraryPaths\"")
            && let Some(start) = text[idx..].find('[')
            && let Some(end) = text[idx + start..].find(']')
        {
            let slice = &text[idx + start + 1..idx + start + end];
            for part in slice.split(',') {
                let path = part.trim().trim_matches('"');
                if !path.is_empty() {
                    let p = PathBuf::from(path);
                    if p.exists() && !dirs.contains(&p) {
                        dirs.push(p);
                    }
                }
            }
        }
    }
    let sys_swift = PathBuf::from("/usr/lib/swift");
    if sys_swift.exists() && !dirs.contains(&sys_swift) {
        dirs.push(sys_swift);
    }
    dirs
}
