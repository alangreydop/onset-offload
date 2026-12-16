//! Rebuild the compile-time branding defaults (`src/branding.rs` `option_env!`)
//! when the white-label packaging vars change, so setting `VRQC_APP_NAME` /
//! `VRQC_BUNDLE_ID` bakes the new brand into the binary without a manual `clean`.
//! Cargo otherwise does not re-run a build on env-var changes alone.
fn main() {
    println!("cargo:rerun-if-env-changed=VRQC_APP_NAME");
    println!("cargo:rerun-if-env-changed=VRQC_BUNDLE_ID");
    // Bake the vendor license public key (license.rs EMBEDDED_PUBKEY_B64).
    println!("cargo:rerun-if-env-changed=ONSET_LICENSE_PUBKEY");
}
