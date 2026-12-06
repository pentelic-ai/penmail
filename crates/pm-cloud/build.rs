// Rebuild when the release version changes, so `APP_VERSION` follows it.
fn main() {
    println!("cargo:rerun-if-env-changed=PENMAIL_VERSION");
}
