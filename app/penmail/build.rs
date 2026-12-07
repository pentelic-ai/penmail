//! - `PENMAIL_VERSION` (set by `scripts/release.sh`) overrides the version the app reports, so a
//!   release can be `0.1.0-beta.1` without a commit; otherwise it is the crate version.
//! - `PENMAIL_SPARKLE_FRAMEWORKS` (set by `scripts/bundle.sh` only) links Sparkle.framework from
//!   that directory, with an rpath to the bundle's `Contents/Frameworks`. `cargo run` and the
//!   tests never link it and run without updates.

fn main() {
    println!("cargo:rerun-if-env-changed=PENMAIL_VERSION");
    println!("cargo:rerun-if-env-changed=PENMAIL_SPARKLE_FRAMEWORKS");
    let version = std::env::var("PENMAIL_VERSION")
        .ok()
        .filter(|v| !v.is_empty())
        .or_else(|| std::env::var("CARGO_PKG_VERSION").ok())
        .unwrap_or_default();
    println!("cargo:rustc-env=PENMAIL_VERSION={version}");

    let macos = std::env::var("CARGO_CFG_TARGET_OS").is_ok_and(|os| os == "macos");
    let aarch64 = std::env::var("CARGO_CFG_TARGET_ARCH").is_ok_and(|arch| arch == "aarch64");
    if macos {
        // Drop system frameworks linked transitively by dependencies that no code path calls
        // (AudioToolbox, CoreAudio, ServiceManagement, ApplicationServices, etc.). Frameworks
        // whose Objective-C classes are resolved dynamically via `objc_getClass` (`class!`) must
        // be marked needed explicitly so dyld still loads them.
        println!("cargo:rustc-link-arg-bins=-Wl,-dead_strip_dylibs");
        // An app executable exports no dynamic symbols; under thin LTO ld64 otherwise writes ~30k
        // internal Rust symbols into LC_DYLD_EXPORTS_TRIE (~1-3 MB in __LINKEDIT).
        println!("cargo:rustc-link-arg-bins=-Wl,-no_exported_symbols");
        println!("cargo:rustc-link-arg-bins=-Wl,-needed_framework,WebKit");
        println!("cargo:rustc-link-arg-bins=-Wl,-needed_framework,UserNotifications");
    }
    if macos && aarch64 {
        // Allows dev/test binaries built without MACOSX_DEPLOYMENT_TARGET=15.0 to resolve
        // `@rpath/libswift_Concurrency.dylib` from macOS's system Swift runtime cache.
        println!("cargo:rustc-link-arg=-Wl,-rpath,/usr/lib/swift");
    }
    if let Ok(dir) = std::env::var("PENMAIL_SPARKLE_FRAMEWORKS")
        && macos
        && !dir.is_empty()
    {
        println!("cargo:rustc-link-arg-bins=-F{dir}");
        // Needed, not just linked: nothing references a Sparkle symbol directly (the updater
        // looks its class up by name), and the linker would otherwise drop the framework.
        println!("cargo:rustc-link-arg-bins=-Wl,-needed_framework,Sparkle");
        println!("cargo:rustc-link-arg-bins=-Wl,-rpath,@executable_path/../Frameworks");
    }
}
