//! Rebuild the compile-time branding defaults (`src/branding.rs` `option_env!`)
//! when the white-label packaging vars change, so setting `ONSET_APP_NAME` /
//! `ONSET_BUNDLE_ID` bakes the new brand into the binary without a manual `clean`.
//! Cargo otherwise does not re-run a build on env-var changes alone.
fn main() {
    println!("cargo:rerun-if-env-changed=ONSET_APP_NAME");
    println!("cargo:rerun-if-env-changed=ONSET_BUNDLE_ID");
}
