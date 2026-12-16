//! Security-scoped bookmarks (1.5) — the technical layer a sandboxed (App Store)
//! build needs to keep reaching the volumes the operator picked (DRIVE / SSD /
//! cards). Under App Sandbox the app may only touch user-selected paths, and a
//! plain path forgets the grant on relaunch; a security-scoped bookmark persists
//! it.
//!
//! Two parts:
//!   - a pure-Rust **store** (path -> base64 bookmark blob, JSON in app support),
//!     fully unit-tested and cross-platform;
//!   - the macOS **native bridge** (objc2-foundation NSURL) to create / resolve /
//!     start-accessing a security-scoped bookmark. The bridge only *functions*
//!     inside a signed, sandboxed build; here it is compiled and API-correct but
//!     its grant behaviour is validated later (when the distribution certs exist).
//!
//! Caveat to validate in a real sandbox build: a security-scoped bookmark should
//! be created from the URL the open-panel granted; we re-derive it from the path,
//! which is the common pattern but must be confirmed under sandbox.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use base64::{engine::general_purpose::STANDARD as B64, Engine};
use serde::{Deserialize, Serialize};

/// Persistent map of `path -> base64(security-scoped bookmark blob)`.
#[derive(Debug, Default, Serialize, Deserialize)]
pub struct BookmarkStore {
    entries: BTreeMap<String, String>,
}

impl BookmarkStore {
    pub fn load(path: &Path) -> Self {
        std::fs::read_to_string(path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::write(path, serde_json::to_vec_pretty(self).unwrap_or_default())
    }

    pub fn insert(&mut self, path: &str, blob: &[u8]) {
        self.entries.insert(path.to_string(), B64.encode(blob));
    }

    /// Decoded `(path, blob)` pairs.
    pub fn blobs(&self) -> Vec<(String, Vec<u8>)> {
        self.entries
            .iter()
            .filter_map(|(p, b)| B64.decode(b).ok().map(|blob| (p.clone(), blob)))
            .collect()
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

/// Default store location (per-user app data dir).
pub fn store_path() -> PathBuf {
    crate::branding::data_dir().join("bookmarks.json")
}

/// Outcome of `remember()` (Apple production-readiness audit, 2026-07-06,
/// P1.6). Distinguishes an EXPECTED no-op (not macOS, or a Developer-ID
/// direct build where the sandbox APIs are simply irrelevant — the app has
/// full filesystem access already, so there is nothing to warn about) from a
/// genuine failure on macOS the operator should know about: without a
/// working bookmark, this folder selection may not survive a relaunch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RememberOutcome {
    NotApplicable,
    Stored,
    Failed,
}

/// Persist a security-scoped bookmark for `path`. Called when the operator
/// picks a folder. See `RememberOutcome` for how callers should react.
pub fn remember(path: &str) -> RememberOutcome {
    remember_with(path, create_bookmark, &store_path())
}

/// Injectable core of `remember()` — the native macOS bridge (`create_bookmark`)
/// only functions inside a signed, sandboxed build, so the outcome LOGIC
/// (store/error paths P1.6 asks to unit-test) is exercised here against a
/// fake bridge closure instead.
fn remember_with(
    path: &str,
    create: impl FnOnce(&str) -> Option<Vec<u8>>,
    store_path: &Path,
) -> RememberOutcome {
    let Some(blob) = create(path) else {
        // On non-macOS `create_bookmark` unconditionally returns `None` —
        // expected, not a failure. On macOS it means the OS call itself
        // errored (a REAL failure worth surfacing).
        return if cfg!(target_os = "macos") {
            RememberOutcome::Failed
        } else {
            RememberOutcome::NotApplicable
        };
    };
    let mut store = BookmarkStore::load(store_path);
    store.insert(path, &blob);
    match store.save(store_path) {
        Ok(()) => RememberOutcome::Stored,
        Err(_) => RememberOutcome::Failed,
    }
}

/// Resolve every stored bookmark and start accessing it, so a sandboxed app
/// can read those volumes this session. Called once at app launch. Returns
/// `(restored, failed)` — P1.6: the old bare count silently swallowed WHICH
/// grants failed to re-establish (e.g. a volume renamed/reformatted since
/// the bookmark was made), leaving the operator no diagnostic at all.
pub fn restore_access() -> (usize, usize) {
    restore_access_with(resolve_and_start_access, &store_path())
}

/// Injectable core of `restore_access()` — same reasoning as `remember_with`.
fn restore_access_with(
    resolve: impl Fn(&[u8]) -> Option<PathBuf>,
    store_path: &Path,
) -> (usize, usize) {
    let mut restored = 0;
    let mut failed = 0;
    for (_, blob) in BookmarkStore::load(store_path).blobs() {
        if resolve(&blob).is_some() {
            restored += 1;
        } else {
            failed += 1;
        }
    }
    (restored, failed)
}

// --- macOS native bridge -----------------------------------------------------

#[cfg(target_os = "macos")]
fn create_bookmark(path: &str) -> Option<Vec<u8>> {
    use objc2_foundation::{NSString, NSURLBookmarkCreationOptions, NSURL};
    let ns_path = NSString::from_str(path);
    let url = NSURL::fileURLWithPath(&ns_path);
    let data = url
        .bookmarkDataWithOptions_includingResourceValuesForKeys_relativeToURL_error(
            NSURLBookmarkCreationOptions::WithSecurityScope,
            None,
            None,
        )
        .ok()?;
    Some(data.to_vec())
}

#[cfg(target_os = "macos")]
fn resolve_and_start_access(blob: &[u8]) -> Option<PathBuf> {
    use objc2::runtime::Bool;
    use objc2_foundation::{NSData, NSURLBookmarkResolutionOptions, NSURL};
    let data = NSData::with_bytes(blob);
    let mut stale = Bool::NO;
    let url = unsafe {
        NSURL::URLByResolvingBookmarkData_options_relativeToURL_bookmarkDataIsStale_error(
            &data,
            NSURLBookmarkResolutionOptions::WithSecurityScope,
            None,
            &mut stale,
        )
    }
    .ok()?;
    // Keep the grant for the whole session (no stopAccessing) so copies/scans can
    // read the volume; macOS releases it when the app quits.
    if !unsafe { url.startAccessingSecurityScopedResource() } {
        return None;
    }
    url.path().map(|p| PathBuf::from(p.to_string()))
}

#[cfg(not(target_os = "macos"))]
fn create_bookmark(_path: &str) -> Option<Vec<u8>> {
    None // security-scoped bookmarks are a macOS sandbox concept
}

#[cfg(not(target_os = "macos"))]
fn resolve_and_start_access(_blob: &[u8]) -> Option<PathBuf> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn store_roundtrips_and_decodes() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("sub/bookmarks.json");
        let mut store = BookmarkStore::default();
        store.insert("/Volumes/DRIVE 1", &[1, 2, 3, 4]);
        store.insert("/Volumes/EXT SSD1", &[9, 8, 7]);
        store.save(&path).unwrap();

        let loaded = BookmarkStore::load(&path);
        assert_eq!(loaded.len(), 2);
        let blobs: std::collections::BTreeMap<_, _> = loaded.blobs().into_iter().collect();
        assert_eq!(blobs.get("/Volumes/DRIVE 1").unwrap(), &vec![1, 2, 3, 4]);
        assert_eq!(blobs.get("/Volumes/EXT SSD1").unwrap(), &vec![9, 8, 7]);
    }

    #[test]
    fn load_missing_is_empty() {
        let s = BookmarkStore::load(Path::new("/no/such/bookmarks.json"));
        assert!(s.is_empty());
    }

    #[test]
    fn insert_overwrites_same_path() {
        let mut store = BookmarkStore::default();
        store.insert("/Volumes/X", &[1]);
        store.insert("/Volumes/X", &[2, 2]);
        assert_eq!(store.len(), 1);
        assert_eq!(store.blobs()[0].1, vec![2, 2]);
    }

    // --- P1.6: remember_with / restore_access_with store/error paths -------
    // The native macOS bridge (create_bookmark/resolve_and_start_access) only
    // functions inside a signed, sandboxed build (module doc comment) — these
    // exercise the LOGIC (outcome classification, restored/failed counting)
    // against a fake bridge closure instead.

    #[test]
    fn remember_with_stores_on_bridge_success() {
        let tmp = tempfile::tempdir().unwrap();
        let store_path = tmp.path().join("bookmarks.json");
        let outcome = remember_with("/Volumes/DRIVE 1", |_| Some(vec![1, 2, 3]), &store_path);
        assert_eq!(outcome, RememberOutcome::Stored);
        let store = BookmarkStore::load(&store_path);
        assert_eq!(store.len(), 1);
        assert_eq!(store.blobs()[0].1, vec![1, 2, 3]);
    }

    #[test]
    fn remember_with_reports_failed_on_this_platform_when_bridge_errors() {
        // On macOS a bridge `None` means the OS call itself errored — a real
        // failure. On any other platform the bridge is UNCONDITIONALLY
        // `None` (bookmarks aren't a thing there), so the same closure
        // returning `None` must classify as the expected no-op instead.
        let tmp = tempfile::tempdir().unwrap();
        let store_path = tmp.path().join("bookmarks.json");
        let outcome = remember_with("/Volumes/DRIVE 1", |_| None, &store_path);
        let expected = if cfg!(target_os = "macos") {
            RememberOutcome::Failed
        } else {
            RememberOutcome::NotApplicable
        };
        assert_eq!(outcome, expected);
        assert!(
            BookmarkStore::load(&store_path).is_empty(),
            "a failed/not-applicable remember must not write a bookmark entry"
        );
    }

    #[test]
    fn restore_access_with_counts_restored_and_failed_separately() {
        let tmp = tempfile::tempdir().unwrap();
        let store_path = tmp.path().join("bookmarks.json");
        let mut store = BookmarkStore::default();
        store.insert("/Volumes/DRIVE 1", &[1]);
        store.insert("/Volumes/EXT SSD1", &[2]);
        store.insert("/Volumes/RENAMED", &[3]);
        store.save(&store_path).unwrap();

        // Simulate: the first two volumes still resolve, the third (renamed/
        // reformatted since the bookmark was made) does not.
        let (restored, failed) = restore_access_with(
            |blob| (blob != [3]).then(|| PathBuf::from("/resolved")),
            &store_path,
        );
        assert_eq!(restored, 2, "two grants should have resolved");
        assert_eq!(
            failed, 1,
            "one grant should be reported as failed, not silently dropped"
        );
    }

    #[test]
    fn restore_access_with_empty_store_is_zero_and_zero() {
        let tmp = tempfile::tempdir().unwrap();
        let store_path = tmp.path().join("bookmarks.json");
        let (restored, failed) = restore_access_with(|_| Some(PathBuf::from("/x")), &store_path);
        assert_eq!((restored, failed), (0, 0));
    }
}
