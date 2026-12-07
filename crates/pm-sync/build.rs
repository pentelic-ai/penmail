// Rebuild when the build-time Google OAuth client changes, so `gmail::oauth::built_in()` follows it.
fn main() {
    println!("cargo:rerun-if-env-changed=PENMAIL_GOOGLE_CLIENT_ID");
    println!("cargo:rerun-if-env-changed=PENMAIL_GOOGLE_CLIENT_SECRET");
}
