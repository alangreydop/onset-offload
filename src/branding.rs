//! Single source of truth for product branding, so the shipped app carries **no**
//! hardcoded customer/production brand. Every value is
//! overridable at runtime via env, so one build can be white-labelled: a team
//! sets `ONSET_APP_NAME` (and friends) and ships their own brand with no code
//! change. Defaults are neutral and descriptive — brand-agnostic means *no* brand,
//! just a configurable placeholder.

use std::path::{Path, PathBuf};

/// Neutral default product display name. Overridable at **build** time via the
/// `ONSET_APP_NAME` env (the same var the packaging scripts use, so one knob brands
/// both the binary and the bundle) and at **runtime** via `ONSET_APP_NAME`. Change
/// this literal for a different neutral working title. (`build.rs` re-runs the
/// build when `ONSET_APP_NAME` changes.)
pub const DEFAULT_APP_NAME: &str = match option_env!("ONSET_APP_NAME") {
    Some(name) => name,
    None => "Onset-Offload",
};

/// Neutral default reverse-DNS bundle identifier; build-time overridable via
/// `ONSET_BUNDLE_ID`, runtime via `ONSET_BUNDLE_ID`.
pub const DEFAULT_BUNDLE_ID: &str = match option_env!("ONSET_BUNDLE_ID") {
    Some(id) => id,
    None => "app.onsetoffload.desktop",
};

/// Data dirs written under a previous brand, read as a fallback so a rename never
/// orphans an existing install (newest first).
const LEGACY_DATA_DIR_NAMES: &[&str] = &[];

fn env_nonempty(key: &str) -> Option<String> {
    std::env::var(key)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

/// Product display name (window title, UI, CLI, PDF watermark). Override:
/// `ONSET_APP_NAME`.
pub fn app_name() -> String {
    env_nonempty("ONSET_APP_NAME").unwrap_or_else(|| DEFAULT_APP_NAME.to_string())
}

/// Reverse-DNS bundle identifier. Override: `ONSET_BUNDLE_ID`.
pub fn bundle_id() -> String {
    env_nonempty("ONSET_BUNDLE_ID").unwrap_or_else(|| DEFAULT_BUNDLE_ID.to_string())
}

/// Product version from `Cargo.toml`, exposed for generated artifacts (ASC MHL,
/// reports, PDF watermarks). Single source of truth so a release never ships an
/// artifact with a stale hardcoded version.
pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");

/// `{app_name} {APP_VERSION}` for watermarks / creatorinfo tool strings.
pub fn app_name_version() -> String {
    format!("{} {}", app_name(), app_version())
}

/// Product version accessor (runtime mirror of the const, for tests and consumers
/// that need a `String`).
pub fn app_version() -> String {
    APP_VERSION.to_string()
}

/// Per-user app data dir (config, bookmarks, whisper models).
/// macOS: `~/Library/Application Support/<app name>`. Override the whole path with
/// `ONSET_DATA_DIR`. When the neutral dir does not exist yet but a legacy-brand dir
/// does, the legacy dir is used so existing data is never orphaned.
pub fn data_dir() -> PathBuf {
    resolve_data_dir(env_nonempty("ONSET_DATA_DIR"))
}

/// Takes the override as an argument so tests never change the environment:
/// clearing it mid-run would send the other tests to the user's real data.
fn resolve_data_dir(override_dir: Option<String>) -> PathBuf {
    match override_dir {
        Some(dir) => PathBuf::from(dir),
        None => pick_data_dir(&app_support_base(), &app_name(), LEGACY_DATA_DIR_NAMES),
    }
}

fn app_support_base() -> PathBuf {
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/tmp"));
    home.join("Library").join("Application Support")
}

/// Choose `base/<name>`, falling back to the first existing `base/<legacy>` when
/// the primary dir does not exist yet. Pure (dir-injected) → unit-testable.
fn pick_data_dir(base: &Path, name: &str, legacy: &[&str]) -> PathBuf {
    let current = base.join(name);
    if current.is_dir() {
        return current;
    }
    for l in legacy {
        let p = base.join(l);
        if p.is_dir() {
            return p;
        }
    }
    current
}

#[cfg(test)]
mod tests {
    use super::*;

    // No other test asserts app_name(), so toggling the env here is race-free
    // (mirrors the ONSET_HELPERS_DIR pattern in probe.rs).
    #[test]
    fn app_name_defaults_neutral_and_honors_override() {
        std::env::remove_var("ONSET_APP_NAME");
        assert_eq!(app_name(), DEFAULT_APP_NAME);
        std::env::set_var("ONSET_APP_NAME", "Acme QC");
        assert_eq!(app_name(), "Acme QC");
        std::env::set_var("ONSET_APP_NAME", "   "); // blank → default
        assert_eq!(app_name(), DEFAULT_APP_NAME);
        std::env::remove_var("ONSET_APP_NAME");
    }

    #[test]
    fn data_dir_honors_explicit_override() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().to_string_lossy().into_owned();
        assert_eq!(resolve_data_dir(Some(dir)), tmp.path());
    }

    #[test]
    fn pick_data_dir_prefers_current_then_legacy() {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path();
        // Neither exists yet → the neutral (current) path, even if absent.
        assert_eq!(
            pick_data_dir(base, "Neutral", &["Legacy"]),
            base.join("Neutral")
        );
        // Legacy exists, neutral does not → keep using legacy (don't orphan data).
        std::fs::create_dir_all(base.join("Legacy")).unwrap();
        assert_eq!(
            pick_data_dir(base, "Neutral", &["Legacy"]),
            base.join("Legacy")
        );
        // Once the neutral dir exists, it wins.
        std::fs::create_dir_all(base.join("Neutral")).unwrap();
        assert_eq!(
            pick_data_dir(base, "Neutral", &["Legacy"]),
            base.join("Neutral")
        );
    }
}
