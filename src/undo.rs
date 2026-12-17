//! Detener y deshacer un volcado.
//!
//! Before a card-intake writes anything, the job runner takes a SNAPSHOT of the
//! jornada's write scopes on every destination root — `01_PRODUCTION/<jornada>`,
//! `02_DAILIES/<jornada>` and `09_REPORTS/<jornada>` (the layout's names) —
//! recording which dirs existed and, inside them, every path with size and
//! mtime. It lives outside the destinations, under
//! `<app support>/jobs/<job_id>/snapshot.json`: if the destination was the wrong
//! disk it gets no junk, and an undo never deletes its own evidence.
//!
//! The snapshot covers the whole jornada, where other cards also land, so it
//! cannot say whose a new file is. The engine does: once it has settled the
//! roll, and before its first write, it leaves a CLAIM next to the snapshot
//! with the exact folders and files of that roll (`--job-claim`).
//!
//! Undo deletes the files that were NOT in the snapshot and ARE in the claim,
//! then the dirs that did not exist, deepest first and only when empty. Guards:
//! (a) nothing in the snapshot is ever deleted; (b) a file modified after the
//! job ended (+60 s) is kept; (c) a live `.oo-ingest.lock` refuses the whole
//! undo; (d) symlinks are never followed and nothing outside the registered
//! scopes is touched; (e) a file outside the claim is kept; (f) with no claim,
//! or when another copy left its manifest for the same roll, nothing is
//! deleted: a retry skips the files already there, so they may be its only copy.
//! A finished intake is never undone.
//!
//! Chosen over journaling every write because the intake has 100+ write sites
//! across the crate; the snapshot is taken once
//! and the completeness test (whole-root diff) proves no scope is missing.

use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};

pub const SNAPSHOT_FILENAME: &str = "snapshot.json";
/// Sits next to the snapshot; written by the engine, see [`Claim`].
pub const CLAIM_FILENAME: &str = "claim.json";
/// A file whose mtime is later than the job's end by more than this is kept.
pub const LATE_WRITE_TOLERANCE_SECS: i64 = 60;
const LOCK_FILENAME: &str = crate::offload::INGEST_LOCK_FILENAME;

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub size: u64,
    pub mtime: i64,
    pub dir: bool,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct Scope {
    /// Destination root this scope belongs to (e.g. `/Volumes/DRIVE 1`).
    pub root: PathBuf,
    /// Absolute scope dir (e.g. `<root>/01_PRODUCTION/<jornada>`).
    pub dir: PathBuf,
    /// Did `dir` exist when the snapshot was taken?
    pub existed: bool,
    /// Dirs between `root` and `dir` that did NOT exist yet, deepest first.
    pub missing_ancestors: Vec<PathBuf>,
    /// Paths under `dir` (relative) that existed, with size/mtime/kind.
    pub entries: BTreeMap<PathBuf, Entry>,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct Snapshot {
    pub job_id: String,
    pub started_unix: i64,
    /// Set when the job settles; `None` means the app died before it could.
    pub ended_unix: Option<i64>,
    /// `finished` / `failed` / `cancelled` once settled.
    pub status: Option<String>,
    pub scopes: Vec<Scope>,
}

/// What one intake declares as its own before it writes anything.
#[derive(Serialize, Deserialize, Debug, Clone, Default, PartialEq, Eq)]
pub struct Claim {
    pub roll: String,
    /// Folders that hold only this roll, on every destination.
    pub dirs: Vec<PathBuf>,
    /// Files of this roll in folders shared with other rolls.
    pub files: Vec<PathBuf>,
    /// Ingest manifests this job wrote.
    pub manifests: Vec<PathBuf>,
    /// The intake reached its end.
    pub completed: bool,
}

impl Claim {
    fn owns(&self, path: &Path) -> bool {
        self.files.iter().any(|file| file == path)
            || self.manifests.iter().any(|file| file == path)
            || self.dirs.iter().any(|dir| path.starts_with(dir))
    }
}

/// Where the claim of the job photographed at `snapshot` lives.
pub fn claim_path(snapshot: &Path) -> PathBuf {
    snapshot.with_file_name(CLAIM_FILENAME)
}

pub fn save_claim(claim: &Claim, path: &Path) -> Result<(), String> {
    save_json(claim, path)
}

/// `Ok(None)` when the engine never wrote one.
pub fn load_claim(path: &Path) -> Result<Option<Claim>, String> {
    match std::fs::read_to_string(path) {
        Ok(text) => serde_json::from_str(&text)
            .map(Some)
            .map_err(|e| format!("registro ilegible {}: {e}", path.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("no se pudo leer {}: {e}", path.display())),
    }
}

/// Change the claim at `path`, if there is one.
pub fn update_claim(path: &Path, change: impl FnOnce(&mut Claim)) -> Result<(), String> {
    let Some(mut claim) = load_claim(path)? else {
        return Ok(());
    };
    change(&mut claim);
    save_claim(&claim, path)
}

#[derive(Debug, Default, Clone)]
pub struct UndoPlan {
    /// Files (and symlinks) to delete, with their size.
    pub delete_files: Vec<(PathBuf, u64)>,
    /// Dirs to remove if empty, deepest first.
    pub delete_dirs: Vec<PathBuf>,
    /// Paths deliberately kept, with the reason (guard b).
    pub kept: Vec<(PathBuf, String)>,
    /// Scopes not processed (not mounted, outside their root…), with the reason.
    pub skipped_scopes: Vec<(PathBuf, String)>,
    /// When set, nothing may be deleted.
    pub refusal: Option<String>,
}

impl UndoPlan {
    pub fn bytes(&self) -> u64 {
        self.delete_files.iter().map(|(_, size)| size).sum()
    }
}

#[derive(Debug, Default, Clone)]
pub struct UndoReport {
    pub deleted_files: usize,
    pub deleted_bytes: u64,
    pub deleted_dirs: usize,
    pub errors: Vec<String>,
}

/// The jornada's write scopes on each root: production, dailies and reports.
pub fn intake_scopes(
    roots: &[PathBuf],
    shootday: &str,
    layout: &crate::project::LayoutSpec,
) -> Vec<(PathBuf, PathBuf)> {
    let mut scopes = Vec::new();
    for root in roots {
        for top in [
            &layout.production_dir,
            &layout.dailies_dir,
            &layout.reports_dir,
        ] {
            scopes.push((root.clone(), root.join(top).join(shootday)));
        }
    }
    scopes
}

fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn mtime_of(meta: &std::fs::Metadata) -> i64 {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// Every path under `dir` (relative), never following symlinks. A symlink is
/// recorded as a leaf (`dir: false`), whatever it points to.
fn walk(dir: &Path) -> BTreeMap<PathBuf, Entry> {
    let mut out = BTreeMap::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(current) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&current) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(meta) = std::fs::symlink_metadata(&path) else {
                continue;
            };
            let Ok(rel) = path.strip_prefix(dir) else {
                continue;
            };
            let is_dir = meta.is_dir();
            out.insert(
                rel.to_path_buf(),
                Entry {
                    size: if is_dir { 0 } else { meta.len() },
                    mtime: mtime_of(&meta),
                    dir: is_dir,
                },
            );
            if is_dir {
                stack.push(path);
            }
        }
    }
    out
}

/// Photograph `scopes` (root, dir) before the job writes anything.
pub fn take_snapshot(job_id: &str, scopes: &[(PathBuf, PathBuf)]) -> Snapshot {
    let scopes = scopes
        .iter()
        .map(|(root, dir)| {
            let existed = dir.is_dir();
            let mut missing_ancestors = Vec::new();
            let mut ancestor = dir.parent();
            while let Some(a) = ancestor {
                if a == root.as_path() || !a.starts_with(root) {
                    break;
                }
                if !a.exists() {
                    missing_ancestors.push(a.to_path_buf());
                }
                ancestor = a.parent();
            }
            Scope {
                root: root.clone(),
                dir: dir.clone(),
                existed,
                missing_ancestors,
                entries: if existed { walk(dir) } else { BTreeMap::new() },
            }
        })
        .collect();
    Snapshot {
        job_id: job_id.to_string(),
        started_unix: unix_now(),
        ended_unix: None,
        status: None,
        scopes,
    }
}

/// Where a job's snapshot lives: `<app support>/jobs/<job_id>/snapshot.json`.
pub fn snapshot_path(job_id: &str) -> PathBuf {
    crate::server::config::app_support_dir()
        .join("jobs")
        .join(crate::common::safe_token_or_untitled(job_id))
        .join(SNAPSHOT_FILENAME)
}

pub fn save_snapshot(snapshot: &Snapshot, path: &Path) -> Result<(), String> {
    save_json(snapshot, path)
}

fn save_json<T: Serialize>(value: &T, path: &Path) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let body = serde_json::to_string_pretty(value).map_err(|e| e.to_string())?;
    // Atomic: a crash mid-write must not leave a truncated file.
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, body).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, path).map_err(|e| e.to_string())
}

pub fn load_snapshot(path: &Path) -> Result<Snapshot, String> {
    let text = std::fs::read_to_string(path)
        .map_err(|e| format!("no se pudo leer la foto {}: {e}", path.display()))?;
    serde_json::from_str(&text).map_err(|e| format!("foto ilegible {}: {e}", path.display()))
}

/// Record how the job settled (`finished` / `failed` / `cancelled`).
pub fn mark_settled(path: &Path, status: &str) -> Result<(), String> {
    let mut snapshot = load_snapshot(path)?;
    snapshot.ended_unix = Some(unix_now());
    snapshot.status = Some(status.to_string());
    save_snapshot(&snapshot, path)
}

/// Guard (d): the scope dir must sit under its root with no `..` in it.
fn scope_is_sane(scope: &Scope) -> bool {
    let no_parent = |p: &Path| !p.components().any(|c| matches!(c, Component::ParentDir));
    no_parent(&scope.root)
        && no_parent(&scope.dir)
        && scope.dir.starts_with(&scope.root)
        && scope.dir != scope.root
        && scope
            .missing_ancestors
            .iter()
            .all(|a| no_parent(a) && a.starts_with(&scope.root) && a != &scope.root)
}

fn pid_alive(pid: u32) -> bool {
    #[cfg(unix)]
    {
        unsafe { libc::kill(pid as libc::pid_t, 0) == 0 }
    }
    #[cfg(not(unix))]
    {
        let _ = pid;
        true
    }
}

/// Guard (f): does this manifest list files copied into one of the claimed
/// folders? Compared without the mount point, which changes when a disk is
/// mounted again. Unreadable counts as yes: it cannot be ruled out.
fn manifest_mentions(path: &Path, claim: &Claim, root: &Path) -> bool {
    let folders: Vec<Vec<Component>> = claim
        .dirs
        .iter()
        .filter_map(|dir| dir.strip_prefix(root).ok())
        .map(|rel| rel.components().collect())
        .collect();
    let Ok(mut reader) = csv::Reader::from_path(path) else {
        return true;
    };
    let Ok(headers) = reader.headers().cloned() else {
        return true;
    };
    let Some(column) = headers.iter().position(|name| name == "destination_path") else {
        return true;
    };
    reader.records().any(|record| match record {
        Ok(record) => record.get(column).is_some_and(|dest| {
            let dest: Vec<Component> = Path::new(dest).components().collect();
            folders.iter().any(|folder| {
                dest.windows(folder.len())
                    .any(|part| part == folder.as_slice())
            })
        }),
        Err(_) => true,
    })
}

/// Work out what an undo would delete. Reads the current destination trees;
/// never deletes anything (this IS the `--dry-run`).
pub fn plan_undo(snapshot: &Snapshot, claim: Option<&Claim>, assume_ended_now: bool) -> UndoPlan {
    let mut plan = UndoPlan::default();
    if snapshot.status.as_deref() == Some("finished") || claim.is_some_and(|c| c.completed) {
        plan.refusal = Some(
            "el volcado terminó bien: no se deshace (la tarjeta puede estar ya formateada)"
                .to_string(),
        );
        return plan;
    }
    let ended = match (snapshot.ended_unix, assume_ended_now) {
        (Some(ended), _) => ended,
        (None, true) => unix_now(),
        (None, false) => {
            plan.refusal = Some(
                "la foto no tiene hora de fin: el volcado puede seguir en marcha. Si la app \
                 se cerró a mitad, repite con --assume-ended"
                    .to_string(),
            );
            return plan;
        }
    };
    let cutoff = ended + LATE_WRITE_TOLERANCE_SECS;
    // A claimed folder sits at least two levels below its scope
    // (`Camera_Media/<roll>`): anything wider would cover other rolls.
    let mut claim = claim.cloned();
    if let Some(claim) = &mut claim {
        claim.dirs.retain(|dir| {
            snapshot.scopes.iter().any(|scope| {
                dir.strip_prefix(&scope.dir)
                    .is_ok_and(|rel| rel.components().count() >= 2)
            })
        });
    }
    for scope in &snapshot.scopes {
        if !scope_is_sane(scope) {
            plan.skipped_scopes.push((
                scope.dir.clone(),
                "fuera de su disco de destino: ignorado".to_string(),
            ));
            continue;
        }
        if !scope.root.is_dir() {
            plan.skipped_scopes.push((
                scope.dir.clone(),
                "disco no montado: queda pendiente".to_string(),
            ));
            continue;
        }
        let current = if scope.dir.is_dir() {
            walk(&scope.dir)
        } else {
            BTreeMap::new()
        };
        for (rel, entry) in &current {
            if scope.entries.contains_key(rel) {
                continue; // guard (a)
            }
            let path = scope.dir.join(rel);
            let Some(claim) = &claim else {
                plan.refusal = Some(
                    "no consta qué roll copió este volcado (se paró antes de empezar o es de \
                     una versión anterior): lo que hay en la jornada puede ser de otra tarjeta"
                        .to_string(),
                );
                break;
            };
            if entry.dir {
                plan.delete_dirs.push(path);
                continue;
            }
            if path.file_name().and_then(|n| n.to_str()) == Some(LOCK_FILENAME) {
                let holder = std::fs::read_to_string(&path)
                    .ok()
                    .and_then(|t| t.trim().parse::<u32>().ok());
                if let Some(pid) = holder.filter(|&pid| pid_alive(pid)) {
                    plan.refusal = Some(format!(
                        "el roll sigue bloqueado por un proceso vivo (PID {pid}): {}",
                        path.display()
                    ));
                }
            }
            if !claim.owns(&path) {
                let is_manifest = path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.starts_with(crate::offload::MANIFEST_PREFIX));
                if is_manifest && manifest_mentions(&path, claim, &scope.root) {
                    plan.refusal = Some(format!(
                        "otro volcado usó después el roll {}: sus ficheros pueden ser la única \
                         copia ({})",
                        claim.roll,
                        path.display()
                    ));
                }
                plan.kept
                    .push((path, "no es del roll de este volcado".to_string()));
                continue; // guard (e)
            }
            if entry.mtime > cutoff {
                plan.kept.push((
                    path,
                    "modificado después de parar el volcado: puede ser de otro volcado".to_string(),
                ));
                continue; // guard (b)
            }
            plan.delete_files.push((path, entry.size));
        }
        if claim.is_none() {
            continue;
        }
        if !scope.existed {
            plan.delete_dirs.push(scope.dir.clone());
        }
        plan.delete_dirs
            .extend(scope.missing_ancestors.iter().cloned());
    }
    // Deepest first, so children go before their parents.
    plan.delete_dirs
        .sort_by_key(|d| std::cmp::Reverse(d.components().count()));
    plan.delete_dirs.dedup();
    if plan.refusal.is_some() {
        plan.delete_files.clear();
        plan.delete_dirs.clear();
    }
    plan
}

/// Carry out a plan: files first, then dirs only if empty. Refuses a plan
/// that carries a refusal.
pub fn execute_undo(plan: &UndoPlan) -> Result<UndoReport, String> {
    if let Some(reason) = &plan.refusal {
        return Err(reason.clone());
    }
    let mut report = UndoReport::default();
    for (path, size) in &plan.delete_files {
        // remove_file on a symlink removes the link, never its target.
        match std::fs::remove_file(path) {
            Ok(()) => {
                report.deleted_files += 1;
                report.deleted_bytes += size;
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => report.errors.push(format!("{}: {e}", path.display())),
        }
    }
    for dir in &plan.delete_dirs {
        // remove_dir only removes an EMPTY dir: anything that is not ours
        // (a kept file, another intake) keeps its folder.
        if std::fs::remove_dir(dir).is_ok() {
            report.deleted_dirs += 1;
        }
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn write(path: &Path, body: &[u8]) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, body).unwrap();
    }

    fn set_mtime(path: &Path, unix: i64) {
        let time = std::time::UNIX_EPOCH + std::time::Duration::from_secs(unix as u64);
        fs::File::options()
            .write(true)
            .open(path)
            .unwrap()
            .set_modified(time)
            .unwrap();
    }

    fn now() -> i64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs() as i64
    }

    /// Every path under `root` with its content (files) — to compare trees.
    fn tree(root: &Path) -> BTreeMap<PathBuf, Option<Vec<u8>>> {
        let mut out = BTreeMap::new();
        let mut stack = vec![root.to_path_buf()];
        while let Some(dir) = stack.pop() {
            for entry in fs::read_dir(&dir).unwrap().flatten() {
                let path = entry.path();
                let rel = path.strip_prefix(root).unwrap().to_path_buf();
                let meta = fs::symlink_metadata(&path).unwrap();
                if meta.is_dir() {
                    out.insert(rel, None);
                    stack.push(path);
                } else {
                    out.insert(rel, Some(fs::read(&path).unwrap_or_default()));
                }
            }
        }
        out
    }

    const DAY: &str = "20260917_EP101_Day01_MU";

    fn scopes(root: &Path) -> Vec<(PathBuf, PathBuf)> {
        intake_scopes(
            &[root.to_path_buf()],
            DAY,
            &crate::project::LayoutSpec::default(),
        )
    }

    /// The claim of a job that copied `B_CAM_A001`.
    fn claim(root: &Path) -> Claim {
        let day = |top: &str| root.join(top).join(DAY);
        Claim {
            roll: "B_CAM_A001".into(),
            dirs: vec![
                day("01_PRODUCTION").join("Camera_Media").join("B_CAM_A001"),
                day("09_REPORTS").join("B_CAM").join("B_CAM_A001"),
                day("02_DAILIES")
                    .join("DAILIES_REVIEW")
                    .join("B_CAM")
                    .join("B_CAM_A001"),
            ],
            ..Claim::default()
        }
    }

    fn settle(snapshot: &mut Snapshot, status: &str) {
        snapshot.ended_unix = Some(now());
        snapshot.status = Some(status.to_string());
    }

    #[test]
    fn undo_scopes_cover_production_dailies_and_reports_of_the_jornada() {
        let root = PathBuf::from("/Volumes/X");
        let dirs: Vec<PathBuf> = scopes(&root).into_iter().map(|(_, d)| d).collect();
        assert_eq!(
            dirs,
            vec![
                root.join("01_PRODUCTION").join(DAY),
                root.join("02_DAILIES").join(DAY),
                root.join("09_REPORTS").join(DAY),
            ]
        );
    }

    #[test]
    fn undo_deletes_what_the_job_created_and_keeps_what_was_there() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        // Wrong disk that already had material, even a roll of the same name.
        let roll = root
            .join("01_PRODUCTION")
            .join(DAY)
            .join("Camera_Media")
            .join("B_CAM_A001");
        write(&roll.join("OLD_0001.MP4"), b"preexisting");
        write(
            &root.join("09_REPORTS").join(DAY).join("old_report.md"),
            b"old",
        );
        let before = tree(root);

        let mut snap = take_snapshot("job-1", &scopes(root));
        // The intake writes: new clips, a partial, a lock, reports, proxies.
        write(&roll.join("B_CAM_0001.MP4"), b"new clip");
        write(&roll.join("B_CAM_0002.MP4.onsetpart"), b"partial");
        write(&roll.join(".oo-ingest.lock"), b"999999");
        write(
            &root
                .join("09_REPORTS")
                .join(DAY)
                .join("B_CAM")
                .join("B_CAM_A001")
                .join("r.json"),
            b"{}",
        );
        write(
            &root
                .join("02_DAILIES")
                .join(DAY)
                .join("DAILIES_REVIEW")
                .join("B_CAM")
                .join("B_CAM_A001")
                .join("x_review.mp4"),
            b"proxy",
        );
        settle(&mut snap, "cancelled");

        let plan = plan_undo(&snap, Some(&claim(root)), false);
        assert!(plan.refusal.is_none(), "{:?}", plan.refusal);
        let report = execute_undo(&plan).unwrap();
        assert!(report.errors.is_empty(), "{:?}", report.errors);
        assert_eq!(
            tree(root),
            before,
            "destination back to its pre-intake state"
        );
        assert_eq!(fs::read(roll.join("OLD_0001.MP4")).unwrap(), b"preexisting");
    }

    #[test]
    fn undo_removes_a_jornada_folder_the_job_created_but_not_the_top_dirs_that_existed() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        fs::create_dir_all(root.join("01_PRODUCTION").join("20260611_EP101_Day01_MU")).unwrap();
        let before = tree(root);
        let mut snap = take_snapshot("job-2", &scopes(root));
        // Wrong date: a whole new jornada folder plus a brand-new 02_DAILIES top.
        write(
            &root
                .join("01_PRODUCTION")
                .join(DAY)
                .join("Camera_Media")
                .join("B_CAM_A001")
                .join("c.mp4"),
            b"x",
        );
        write(
            &root
                .join("02_DAILIES")
                .join(DAY)
                .join("DAILIES_REVIEW")
                .join("B_CAM")
                .join("B_CAM_A001")
                .join("p.mp4"),
            b"x",
        );
        settle(&mut snap, "cancelled");
        let report = execute_undo(&plan_undo(&snap, Some(&claim(root)), false)).unwrap();
        assert!(report.errors.is_empty(), "{:?}", report.errors);
        assert_eq!(tree(root), before);
        assert!(
            root.join("01_PRODUCTION").is_dir(),
            "a top dir that existed stays"
        );
    }

    #[test]
    fn undo_keeps_files_written_after_the_job_ended() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let roll = root
            .join("01_PRODUCTION")
            .join(DAY)
            .join("Camera_Media")
            .join("B_CAM_A001");
        let mut snap = take_snapshot("job-3", &scopes(root));
        write(&roll.join("mine.MP4"), b"from the stopped job");
        settle(&mut snap, "cancelled");
        // A later intake into the same roll, after the stop.
        write(&roll.join("later.MP4"), b"from a later intake");
        set_mtime(&roll.join("later.MP4"), snap.ended_unix.unwrap() + 3600);

        let plan = plan_undo(&snap, Some(&claim(root)), false);
        assert!(
            plan.kept.iter().any(|(p, _)| p.ends_with("later.MP4")),
            "{:?}",
            plan.kept
        );
        execute_undo(&plan).unwrap();
        assert!(!roll.join("mine.MP4").exists());
        assert!(
            roll.join("later.MP4").exists(),
            "a later intake's file survives"
        );
    }

    #[test]
    fn undo_refuses_while_a_live_process_holds_the_roll_lock() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let roll = root
            .join("01_PRODUCTION")
            .join(DAY)
            .join("Camera_Media")
            .join("B_CAM_A001");
        let mut snap = take_snapshot("job-4", &scopes(root));
        write(&roll.join("clip.MP4"), b"x");
        write(
            &roll.join(".oo-ingest.lock"),
            std::process::id().to_string().as_bytes(),
        );
        settle(&mut snap, "cancelled");
        let plan = plan_undo(&snap, Some(&claim(root)), false);
        assert!(plan.refusal.is_some());
        assert!(execute_undo(&plan).is_err());
        assert!(roll.join("clip.MP4").exists());
    }

    #[test]
    fn undo_refuses_a_finished_intake_and_an_unsettled_one_unless_assumed_ended() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let mut snap = take_snapshot("job-5", &scopes(root));
        write(&root.join("01_PRODUCTION").join(DAY).join("c.mp4"), b"x");
        assert!(
            plan_undo(&snap, Some(&claim(root)), false)
                .refusal
                .is_some(),
            "no end time: refuse by default"
        );
        assert!(
            plan_undo(&snap, Some(&claim(root)), true).refusal.is_none(),
            "--assume-ended lets it through"
        );
        settle(&mut snap, "finished");
        assert!(
            plan_undo(&snap, Some(&claim(root)), true).refusal.is_some(),
            "a finished intake is never undone"
        );
    }

    #[test]
    fn undo_ignores_a_tampered_scope_outside_its_root() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("dest");
        let outside = tmp.path().join("precious");
        write(&outside.join("keep.txt"), b"never touch");
        let mut snap = take_snapshot("job-6", &scopes(&root));
        snap.scopes.push(Scope {
            root: root.clone(),
            dir: root.join("..").join("precious"),
            existed: false,
            missing_ancestors: Vec::new(),
            entries: BTreeMap::new(),
        });
        settle(&mut snap, "cancelled");
        let plan = plan_undo(&snap, Some(&claim(&root)), false);
        assert!(!plan.skipped_scopes.is_empty());
        execute_undo(&plan).unwrap();
        assert!(outside.join("keep.txt").exists());
    }

    #[cfg(unix)]
    #[test]
    fn undo_removes_a_created_symlink_without_following_it() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("dest");
        let target = tmp.path().join("elsewhere");
        write(&target.join("data.bin"), b"target data");
        let mut snap = take_snapshot("job-7", &scopes(&root));
        let link_dir = claim(&root).dirs[0].clone();
        fs::create_dir_all(&link_dir).unwrap();
        std::os::unix::fs::symlink(&target, link_dir.join("link")).unwrap();
        settle(&mut snap, "cancelled");
        execute_undo(&plan_undo(&snap, Some(&claim(&root)), false)).unwrap();
        assert!(
            fs::symlink_metadata(link_dir.join("link")).is_err(),
            "link removed"
        );
        assert!(target.join("data.bin").exists(), "its target untouched");
    }

    #[test]
    fn a_claim_wider_than_one_roll_owns_nothing() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let media = root.join("01_PRODUCTION").join(DAY).join("Camera_Media");
        let mut snap = take_snapshot("job-9", &scopes(root));
        write(&media.join("A_CAM_A001").join("c.mp4"), b"another card");
        settle(&mut snap, "cancelled");
        // An empty roll name would turn the roll folder into its parent.
        let wide = Claim {
            dirs: vec![media.join("")],
            ..Claim::default()
        };
        execute_undo(&plan_undo(&snap, Some(&wide), false)).unwrap();
        assert!(media.join("A_CAM_A001").join("c.mp4").exists());
    }

    #[test]
    fn undo_snapshot_round_trips_through_json() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        write(&root.join("01_PRODUCTION").join(DAY).join("a.mp4"), b"x");
        let snap = take_snapshot("job-8", &scopes(root));
        let path = tmp
            .path()
            .join("jobs")
            .join("job-8")
            .join(SNAPSHOT_FILENAME);
        save_snapshot(&snap, &path).unwrap();
        let back = load_snapshot(&path).unwrap();
        assert_eq!(back.job_id, "job-8");
        assert_eq!(back.scopes.len(), snap.scopes.len());
        assert_eq!(back.scopes[0].entries, snap.scopes[0].entries);
    }
}
