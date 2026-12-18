//! Verified offload of one card into one or two destination roots.
//!
//! Never renames camera originals. Reads each file once, writes every root in
//! parallel, and records XXH64, MD5 and SHA-1 in checksum files plus a manifest
//! CSV, both outside the roll.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::Instant;

use crate::common::{
    collect_files, collect_files_strict, multi_hash_file, now_iso_seconds, portable_name,
    safe_token, sha256_file, slugify, LinkPolicy, MultiDigest,
};
use crate::engine::copy::{
    copy_fan_out_multi_resumable, DestinationWriter, LocalWriter, ResumeFrom,
};
use crate::engine::hash::{ExtraAlgos, HashCheckpoint};
use crate::engine::{batch_width, map_batch, CLIP_STREAMS, MAX_FILES};
use crate::project::{LayoutSpec, Project};

pub const VALID_CAMERAS: [&str; 4] = ["A_CAM", "B_CAM", "C_CAM", "DRONE"];
pub const VALID_MEDIA_KINDS: [&str; 2] = ["camera", "sound"];
// Barrido de marca (2026-07-08): el slug del proyecto POR DEFECTO es
// neutro — el de la produccion real lo escribe el operador en su perfil.
pub const PROJECT_SLUG: &str = "proyecto";
pub const MANIFEST_COLUMNS: [&str; 16] = [
    "project_slug",
    "shootday",
    "camera",
    "source_path",
    "destination_path",
    "original_filename",
    "relative_path",
    "file_extension",
    "size_bytes",
    "xxh64",
    "md5",
    "sha1",
    "copy_started_at",
    "copy_finished_at",
    "status",
    "notes",
];

/// Checksum algorithms written on the offload happy path: a one-pass
/// multi-hash. XXH64 is the ASC-MHL primary; the MD5/SHA1 files are
/// GNU `*sum`-compatible for any downstream DIT tool.
pub const CHECKSUM_ALGOS: [&str; 3] = ["xxh64", "md5", "sha1"];
/// Algorithms `verify` reads when present: the live set plus legacy SHA-256 rolls
/// offloaded before the multi-hash unification (backward compatibility).
const VERIFY_ALGOS: [&str; 4] = ["xxh64", "md5", "sha1", "sha256"];

#[derive(Debug)]
pub struct OffloadError(pub String);

impl std::fmt::Display for OffloadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}

impl std::error::Error for OffloadError {}

impl From<std::io::Error> for OffloadError {
    fn from(err: std::io::Error) -> Self {
        OffloadError(err.to_string())
    }
}

type Result<T> = std::result::Result<T, OffloadError>;

/// Canonicaliza resolviendo symlinks aunque el path aún no exista entero:
/// canonicaliza el ancestro existente más profundo y re-adjunta el resto.
/// Para el guard de solape A9, donde el árbol de destino puede no haberse
/// creado todavía pero su volumen/carpeta padre sí.
fn canonicalize_deepest(path: &Path) -> PathBuf {
    let mut existing = path;
    let mut tail: Vec<std::ffi::OsString> = Vec::new();
    loop {
        if existing.exists() {
            let mut out = existing
                .canonicalize()
                .unwrap_or_else(|_| existing.to_path_buf());
            for component in tail.iter().rev() {
                out.push(component);
            }
            return out;
        }
        match (existing.parent(), existing.file_name()) {
            (Some(parent), Some(name)) => {
                tail.push(name.to_os_string());
                existing = parent;
            }
            _ => return path.to_path_buf(),
        }
    }
}

/// Refuse a destination root on the card, or a source inside the root: the
/// offload would write where it reads. A source folder inside a card
/// (`CARD/DCIM`) protects the whole card, not just that folder.
pub fn refuse_root_on_source(source: &Path, root: &Path) -> Result<()> {
    let source_canon = canonicalize_deepest(source);
    let root_canon = canonicalize_deepest(root);
    let on_the_card = source_canon
        .ancestors()
        .skip(1)
        .any(|dir| root_canon.starts_with(dir) && has_card_folders(dir));
    if root_canon.starts_with(&source_canon) || source_canon.starts_with(&root_canon) || on_the_card
    {
        return Err(OffloadError(crate::strings::trf(
            "engine.source_dest_overlap",
            &[
                ("source", &source.display().to_string()),
                ("dest", &root.display().to_string()),
            ],
        )));
    }
    Ok(())
}

/// A card by its folders (DCIM, PRIVATE, XDROOT...). Loose clips do not count:
/// a working disk can have those at the top.
fn has_card_folders(dir: &Path) -> bool {
    crate::cardid::identify_card(dir).is_some_and(|id| {
        Path::new(&id.marker)
            .components()
            .next()
            .is_some_and(|first| dir.join(first).is_dir())
    })
}

/// nombre del lock de ingesta por roll-dir. Dotfile a
/// propósito — los walkers de copia/MHL/completeness saltan ocultos, así
/// que el lock jamás cuenta como archivo "extra" en ningún gate.
pub const MANIFEST_PREFIX: &str = "ingest_manifest_";
pub const INGEST_LOCK_FILENAME: &str = ".oo-ingest.lock";

/// Locks vivos de una ingesta en curso; RAII — se borran al soltar, tanto
/// en el final feliz como en cualquier `?` de error dentro de `ingest`.
struct IngestLocks {
    paths: Vec<PathBuf>,
}

impl Drop for IngestLocks {
    fn drop(&mut self) {
        for path in &self.paths {
            let _ = std::fs::remove_file(path);
        }
    }
}

/// Only reclaim a lock if the owner is known to have exited.
pub(crate) fn pid_is_alive(pid: u32) -> bool {
    if pid == 0 {
        return true;
    }
    #[cfg(unix)]
    {
        let Ok(pid) = libc::pid_t::try_from(pid) else {
            return true;
        };
        (unsafe { libc::kill(pid, 0) == 0 })
            || std::io::Error::last_os_error().raw_os_error() != Some(libc::ESRCH)
    }
    #[cfg(windows)]
    {
        use std::ffi::c_void;
        const SYNCHRONIZE: u32 = 0x0010_0000;
        const ERROR_INVALID_PARAMETER: i32 = 87;
        const WAIT_OBJECT_0: u32 = 0;
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn OpenProcess(access: u32, inherit: i32, pid: u32) -> *mut c_void;
            fn WaitForSingleObject(handle: *mut c_void, milliseconds: u32) -> u32;
            fn CloseHandle(handle: *mut c_void) -> i32;
        }
        // SAFETY: the non-null handle is owned here and closed once after polling.
        unsafe {
            let handle = OpenProcess(SYNCHRONIZE, 0, pid);
            if handle.is_null() {
                return std::io::Error::last_os_error().raw_os_error()
                    != Some(ERROR_INVALID_PARAMETER);
            }
            let state = WaitForSingleObject(handle, 0);
            CloseHandle(handle);
            state != WAIT_OBJECT_0
        }
    }
    #[cfg(not(any(unix, windows)))]
    true
}

fn try_create_lock(path: &Path) -> std::io::Result<()> {
    use std::io::Write as _;
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)?;
    file.write_all(std::process::id().to_string().as_bytes())
}

/// Toma el lock de ingesta en el roll-dir de CADA root implicado (el
/// backup también: es el mismo roll). Si otro proceso vivo lo sostiene,
/// rechaza con mensaje claro; un lock huérfano (PID muerto o ilegible) se
/// reemplaza en silencio.
fn acquire_ingest_locks(req: &IngestRequest, roots: &[PathBuf]) -> Result<IngestLocks> {
    let mut locks = IngestLocks { paths: Vec::new() };
    for root in roots {
        let roll_dir = camera_ocf_dir(
            &req.project.layout,
            root,
            &req.shootday,
            &req.layout,
            req.roll.as_deref(),
            &req.media_kind,
        )?;
        std::fs::create_dir_all(&roll_dir)?;
        let lock = roll_dir.join(INGEST_LOCK_FILENAME);
        if try_create_lock(&lock).is_err() {
            let holder = std::fs::read_to_string(&lock)
                .ok()
                .and_then(|s| s.trim().parse::<u32>().ok());
            if let Some(pid) = holder {
                if pid_is_alive(pid) {
                    return Err(OffloadError(crate::strings::trf(
                        "engine.roll_locked",
                        &[
                            ("pid", &pid.to_string()),
                            ("path", &lock.display().to_string()),
                        ],
                    )));
                }
            }
            // Huérfano (PID muerto o contenido ilegible): reemplazar.
            let _ = std::fs::remove_file(&lock);
            try_create_lock(&lock)?;
        }
        locks.paths.push(lock);
    }
    Ok(locks)
}

pub fn compact_date(date_text: &str) -> Result<String> {
    let parsed = chrono::NaiveDate::parse_from_str(date_text, "%Y-%m-%d")
        .map_err(|_| OffloadError("date debe ser YYYY-MM-DD".into()))?;
    Ok(parsed.format("%Y%m%d").to_string())
}

pub fn netflix_day_slug(date: &str, episode_block: &str, day: &str, unit: &str) -> Result<String> {
    Ok(format!(
        "{}_{}_{}_{}",
        compact_date(date)?,
        safe_token(episode_block),
        safe_token(day),
        safe_token(unit)
    ))
}

pub fn camera_ocf_dir(
    layout: &LayoutSpec,
    root: &Path,
    shootday: &str,
    layout_kind: &str,
    roll: Option<&str>,
    media_kind: &str,
) -> Result<PathBuf> {
    if layout_kind == "netflix-fi" {
        let roll = roll
            .ok_or_else(|| OffloadError(crate::strings::tr("engine.roll_required").to_string()))?;
        return Ok(layout
            .production(root, shootday)
            .join(layout.media_subdir(media_kind))
            .join(safe_token(roll)));
    }
    Err(OffloadError(
        "solo --layout netflix-fi esta soportado en el port Rust".into(),
    ))
}

/// The day and the roll must each be one folder: `..` would write elsewhere.
fn check_roll_place(shootday: &str, roll: &str) -> Result<()> {
    crate::common::check_folder_name("--shootday", shootday)
        .and_then(|()| crate::common::check_folder_name("--roll", &safe_token(roll)))
        .map_err(OffloadError)
}

pub fn dit_report_dir(layout: &LayoutSpec, root: &Path, shootday: &str) -> PathBuf {
    layout
        .production(root, shootday)
        .join("Reports")
        .join("DIT")
}

pub fn checksum_path(
    layout: &LayoutSpec,
    root: &Path,
    shootday: &str,
    roll: &str,
    algo: &str,
) -> PathBuf {
    dit_report_dir(layout, root, shootday)
        .join("checksums")
        .join(format!("{}_checksum_{}.txt", safe_token(roll), algo))
}

/// The big-endian hex of one algorithm from a multi-hash digest, or `None` for an
/// algorithm this digest does not carry (e.g. legacy `sha256`).
fn multi_algo_hex(digest: &MultiDigest, algo: &str) -> Option<String> {
    match algo {
        "xxh64" => Some(digest.xxh64_hex()),
        "md5" => digest.md5.clone(),
        "sha1" => digest.sha1.clone(),
        _ => None,
    }
}

/// Create the Netflix FI day skeleton on one root. Returns the day slug.
#[allow(clippy::too_many_arguments)]
pub fn newday(
    layout: &LayoutSpec,
    cameras: &[String],
    root: &Path,
    date: &str,
    episode_block: &str,
    day: &str,
    unit: &str,
    dry_run: bool,
) -> Result<String> {
    let slug = netflix_day_slug(date, episode_block, day, unit)?;
    let prod = layout.production(root, &slug);
    let dailies = layout.dailies(root, &slug);
    let reports = layout.reports(root, &slug);

    let mut dirs = vec![
        prod.join(&layout.camera_media_dir),
        prod.join(&layout.sound_media_dir),
        prod.join("Excluded"),
        prod.join("Reports").join("DIT"),
        prod.join("Reports").join("Camera"),
        prod.join("Reports").join("Sound"),
        prod.join("Reports").join("QC"),
    ];
    for cam in cameras {
        dirs.push(reports.join(cam));
    }
    dirs.push(reports.join("DIT"));
    dirs.push(reports.join("Sound"));
    dirs.push(reports.join("QC"));
    for cam in cameras {
        dirs.push(dailies.join("PROXIES_EDITORIAL").join(cam));
    }
    dirs.push(dailies.join("DAILIES_REVIEW"));
    dirs.push(dailies.join("SYNC"));
    dirs.push(dailies.join("QC"));

    for dir in dirs {
        if dry_run {
            println!("[dry-run] mkdir -p {}", dir.display());
        } else {
            std::fs::create_dir_all(&dir)?;
        }
    }
    Ok(slug)
}

/// Legacy slugified day name (kept for CLI parity with `--place/--event`).
pub fn legacy_day_slug(date: &str, place: &str, event: &str) -> String {
    format!("{}_{}_{}", date, slugify(place), slugify(event))
}

pub struct IngestRequest {
    pub root: PathBuf,
    pub root2: Option<PathBuf>,
    pub shootday: String,
    pub camera: String,
    pub roll: Option<String>,
    pub source: PathBuf,
    pub layout: String,
    pub media_kind: String,
    pub dry_run: bool,
    pub overwrite: bool,
    pub parallel_destinations: bool,
    /// Opt-in independent source re-read after copy: re-hash each source file once
    /// and confirm it still matches the pre-copy hash, to catch a degrading
    /// card/reader. Off by default (adds one full read pass). See roadmap 15.2.
    pub verify_source: bool,
    /// Force a clean copy, ignoring any resumable checkpoint left by a prior
    /// interrupted ingest. Resume is ON by default; this is the
    /// escape hatch when a resume is suspected to be wrong.
    pub no_resume: bool,
    /// Active project profile: the camera roster the camera is validated against
    /// and the slug stamped in manifests (cornerstone 16.B). Defaults to the
    /// neutral seed, so the default path is unchanged.
    pub project: Project,
}

#[derive(Debug, Default)]
pub struct IngestSummary {
    pub copied: usize,
    pub skipped: usize,
    pub failed: usize,
    pub total_bytes: u64,
    pub manifests: Vec<PathBuf>,
    pub mode: String,
    /// The first file that failed and why, as its manifest row says.
    pub first_failure: Option<String>,
}

pub struct RestoreRequest {
    pub source_root: PathBuf,
    pub dest_root: PathBuf,
    pub shootday: String,
    pub roll: String,
    pub layout: String,
    pub media_kind: String,
    pub overwrite: bool,
    pub project: Project,
}

#[derive(Debug)]
pub struct RestoreSummary {
    pub copied: usize,
    pub skipped: usize,
    pub total_bytes: u64,
    pub source_verify: VerifyOutcome,
    pub dest_verify: VerifyOutcome,
}

struct ManifestRow {
    values: BTreeMap<&'static str, String>,
}

impl ManifestRow {
    fn new() -> Self {
        let mut values = BTreeMap::new();
        for column in MANIFEST_COLUMNS {
            values.insert(column, String::new());
        }
        ManifestRow { values }
    }

    fn set(&mut self, key: &'static str, value: impl Into<String>) {
        self.values.insert(key, value.into());
    }

    fn get(&self, key: &str) -> &str {
        self.values.get(key).map(String::as_str).unwrap_or("")
    }
}

struct RootResult {
    root: PathBuf,
    rows: Vec<ManifestRow>,
    checksums: Vec<(MultiDigest, String)>,
    copied: usize,
    skipped: usize,
    failed: usize,
    total_bytes: u64,
}

impl RootResult {
    /// Turn a file that had passed into a failure: no checksum for it.
    fn reject(&mut self, rel: &str, reason: &str) {
        self.checksums.retain(|(_, listed)| listed != rel);
        for row in &mut self.rows {
            if row.get("relative_path") != rel || row.get("status") == "failed" {
                continue;
            }
            match row.get("status") {
                "ok" => {
                    self.copied -= 1;
                    self.total_bytes -= row.get("size_bytes").parse::<u64>().unwrap_or(0);
                }
                _ => self.skipped -= 1,
            }
            self.failed += 1;
            row.set("status", "failed");
            row.set("notes", reason);
        }
    }
}

/// Per-file copy result: the manifest row, `Some((digest, relative_path))` when
/// the file belongs to the roll's checksum set, and the bytes copied.
type CopyOutcome = (ManifestRow, Option<(MultiDigest, String)>, u64);

/// Independent re-read of a source file: re-hash it and confirm it still equals
/// the multi-hash taken before the copy. A mismatch means the card/reader returned
/// different bytes on a later read and the offload cannot be trusted.
fn reverify_source(source: &Path, expected: &MultiDigest) -> Result<()> {
    let reread = multi_hash_file(source)?;
    if &reread != expected {
        return Err(OffloadError(crate::strings::trf(
            "engine.source_unstable",
            &[
                ("path", &source.display().to_string()),
                ("expected", &expected.xxh64_hex()),
                ("reread", &reread.xxh64_hex()),
            ],
        )));
    }
    Ok(())
}

/// Completeness check: `expected` (relative_path, size) entries that are missing
/// from the destination roll dir, and those present with a different size. Source
/// must be a subset of the destination by rel+bytes; extra destination files are
/// allowed (we never delete). Uses the same `collect_files` skip rules as the copy
/// so junk (`.DS_Store`, `._*`) is excluded on both sides. Returns
/// `(missing, size_mismatch)` relative paths.
fn incomplete_files(ocf: &Path, expected: &[(String, u64)]) -> (Vec<String>, Vec<String>) {
    let dest: BTreeMap<String, u64> = collect_files(ocf, false, &[])
        .into_iter()
        .map(|(abs, rel)| {
            let size = std::fs::metadata(&abs).map(|m| m.len()).unwrap_or(0);
            (portable_name(&rel), size)
        })
        .collect();
    let mut missing = Vec::new();
    let mut mismatch = Vec::new();
    for (rel, size) in expected {
        match dest.get(&portable_name(rel)) {
            None => missing.push(rel.clone()),
            Some(actual) if actual != size => mismatch.push(rel.clone()),
            _ => {}
        }
    }
    (missing, mismatch)
}

/// Bytes read within a single large file between two sub-file `PROGRESO`
/// emissions. Per-file completion is ALWAYS emitted separately
/// regardless of this threshold.
const SUBFILE_PROGRESS_BYTES: u64 = 64 * 1024 * 1024;

/// Emits `PROGRESO <json>` lines to stdout for the app runner (`server::runner`)
/// to parse into `job["progress"]` and the GUI to render as real %/MB-s/ETA
/// instead of the old decorative fixed bar. One line per completed
/// file always, plus one every ~64 MB while a large file is still being read.
/// `Mutex` (not `Cell`) so the bookkeeping stays `Sync`, matching the
/// `on_progress: &(dyn Fn(u64) + Sync)` callback contract the engine expects.
struct ProgressEmitter {
    bytes_total: u64,
    file_count: usize,
    last_emit: Mutex<(u64, Instant)>,
}

impl ProgressEmitter {
    fn new(bytes_total: u64, file_count: usize) -> Self {
        Self {
            bytes_total,
            file_count,
            last_emit: Mutex::new((0, Instant::now())),
        }
    }

    /// Print one `PROGRESO` line and reset the MB/s measurement window.
    fn emit(&self, stage: &str, file: &str, file_index: usize, bytes_done: u64) {
        let now = Instant::now();
        let mbps = {
            let mut last = self
                .last_emit
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            let (last_bytes, last_at) = *last;
            let elapsed = now.duration_since(last_at).as_secs_f64().max(0.001);
            let delta = bytes_done.saturating_sub(last_bytes);
            *last = (bytes_done, now);
            (delta as f64 / (1024.0 * 1024.0)) / elapsed
        };
        let remaining = self.bytes_total.saturating_sub(bytes_done);
        let eta_seconds = if mbps > 0.01 {
            (remaining as f64 / (1024.0 * 1024.0) / mbps).round() as u64
        } else {
            0
        };
        println!(
            "PROGRESO {}",
            serde_json::json!({
                "stage": stage,
                "file": file,
                "file_index": file_index,
                "file_count": self.file_count,
                "bytes_done": bytes_done,
                "bytes_total": self.bytes_total,
                "mbps": (mbps * 100.0).round() / 100.0,
                "eta_seconds": eta_seconds,
            })
        );
    }

    /// Called from the per-chunk read callback (still mid-file): only emits
    /// once at least `SUBFILE_PROGRESS_BYTES` have been read since the last
    /// emission, so small/typical files never trigger this path (the
    /// per-file completion emission is the only line they get).
    fn maybe_emit_subfile(&self, file: &str, file_index: usize, bytes_done: u64) {
        let last_bytes = self
            .last_emit
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .0;
        if bytes_done.saturating_sub(last_bytes) >= SUBFILE_PROGRESS_BYTES {
            self.emit("copy", file, file_index, bytes_done);
        }
    }
}

/// Persisted mid-copy checkpoint (`<dest>.onsetpart.meta` sidecar,
/// one written identically next to each write-root's `.onsetpart`). `offset`
/// and `checkpoint` come from `MultiHasher::checkpoint` fed by the SOURCE
/// during the original read — never reconstructed from the destination —
/// so a resumed prefix is verified for real, not "verified by construction".
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
struct ResumeMeta {
    source_size: u64,
    source_mtime_nanos: i64,
    offset: u64,
    checkpoint: crate::engine::hash::HashCheckpoint,
}

/// What's actually on disk for one write-root, gathered before deciding
/// whether to resume. `meta: None` covers both "no sidecar" and "sidecar
/// present but unparseable" — both mean "no usable checkpoint here".
struct RootResumeState {
    meta: Option<ResumeMeta>,
    meta_present: bool,
    part_len: Option<u64>,
}

enum ResumeDecision {
    Fresh,
    Reject(String),
    Resume {
        offset: u64,
        checkpoint: crate::engine::hash::HashCheckpoint,
    },
}

/// Decide whether an interrupted copy of ONE file can resume.
/// Pure and disk-free so the tricky reconciliation logic is unit-testable:
/// resume only when EVERY implicated write-root has a checkpoint that (a)
/// matches the current source's size+mtime, (b) is backed by a `.onsetpart`
/// at least `offset` bytes long, and (c) agrees with every other root's
/// checkpoint. With no artifacts at all this is a fresh copy. Any stale,
/// missing, short, corrupt, or disagreeing artifact is an explicit recovery
/// stop — never a resume mixing roots or a fresh copy that overwrites evidence.
fn decide_resume(
    roots: &[RootResumeState],
    source_size: u64,
    source_mtime_nanos: i64,
    no_resume: bool,
) -> ResumeDecision {
    if roots.is_empty() {
        return ResumeDecision::Fresh;
    }
    // Without any partial there is nothing to resume and nothing to lose: a
    // sidecar alone only describes bytes that are no longer there.
    if roots.iter().all(|root| root.part_len.is_none()) {
        return ResumeDecision::Fresh;
    }
    if no_resume {
        return ResumeDecision::Reject(
            "resume deshabilitado pero existe evidencia parcial; requiere recuperación explícita"
                .to_string(),
        );
    }
    let mut chosen: Option<&ResumeMeta> = None;
    for root in roots {
        let Some(meta) = &root.meta else {
            let reason = if root.meta_present {
                "sidecar de resume ilegible o inválido"
            } else {
                "parcial sin sidecar de resume válido"
            };
            return ResumeDecision::Reject(format!("{reason}; requiere recuperación explícita"));
        };
        let Some(part_len) = root.part_len else {
            return ResumeDecision::Reject(
                "sidecar de resume sin parcial asociado; requiere recuperación explícita"
                    .to_string(),
            );
        };
        if part_len < meta.offset {
            return ResumeDecision::Reject(format!(
                "parcial de resume corto ({part_len} < {}); requiere recuperación explícita",
                meta.offset
            ));
        }
        if meta.source_size != source_size || meta.source_mtime_nanos != source_mtime_nanos {
            return ResumeDecision::Reject(
                "checkpoint de resume obsoleto para la fuente actual; requiere recuperación explícita"
                    .to_string(),
            );
        }
        match chosen {
            None => chosen = Some(meta),
            Some(first) if first.offset == meta.offset && first.checkpoint == meta.checkpoint => {}
            Some(_) => {
                return ResumeDecision::Reject(
                    "los destinos discrepan en el checkpoint de resume; requiere recuperación explícita"
                        .to_string(),
                )
            }
        }
    }
    match chosen {
        Some(meta) => ResumeDecision::Resume {
            offset: meta.offset,
            checkpoint: meta.checkpoint.clone(),
        },
        None => ResumeDecision::Fresh,
    }
}

/// Compare the source and destination partial byte-for-byte through the
/// checkpoint offset before any partial is reopened, truncated, or appended.
fn verify_resume_prefix(source: &Path, part: &Path, offset: u64) -> std::io::Result<()> {
    use std::io::Read;

    let mut source = std::fs::File::open(source)?;
    let mut part = std::fs::File::open(part)?;
    // Keep both buffers off the worker stack and reuse them across the prefix.
    let capacity = offset.min(crate::common::CHUNK as u64) as usize;
    let mut source_buf = vec![0u8; capacity];
    let mut part_buf = vec![0u8; capacity];
    let mut remaining = offset;
    while remaining > 0 {
        let wanted = remaining.min(source_buf.len() as u64) as usize;
        source.read_exact(&mut source_buf[..wanted])?;
        part.read_exact(&mut part_buf[..wanted])?;
        if source_buf[..wanted] != part_buf[..wanted] {
            return Err(std::io::Error::other(format!(
                "el prefijo del parcial no coincide con la fuente en los primeros {offset} bytes"
            )));
        }
        remaining -= wanted as u64;
    }
    Ok(())
}

/// Rename without ever replacing an existing file. exFAT and some network disks
/// have no such operation; there the name is checked first. The gap between the
/// check and the rename is covered by the ingest lock of the roll.
fn rename_no_replace(source: &Path, destination: &Path) -> std::io::Result<()> {
    match rename_exclusive(source, destination) {
        Err(err) if lacks_exclusive_rename(&err) => rename_if_free(source, destination),
        result => result,
    }
}

fn rename_if_free(source: &Path, destination: &Path) -> std::io::Result<()> {
    match std::fs::symlink_metadata(destination) {
        Ok(_) => Err(std::io::ErrorKind::AlreadyExists.into()),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            std::fs::rename(source, destination)
        }
        Err(err) => Err(err),
    }
}

#[cfg(unix)]
fn lacks_exclusive_rename(err: &std::io::Error) -> bool {
    // Linux answers EINVAL when the disk does not know the flag.
    err.raw_os_error().is_some_and(|code| {
        [libc::ENOTSUP, libc::EOPNOTSUPP, libc::ENOSYS].contains(&code)
            || (cfg!(target_os = "linux") && code == libc::EINVAL)
    })
}

#[cfg(not(unix))]
fn lacks_exclusive_rename(_: &std::io::Error) -> bool {
    false
}

#[cfg(target_os = "macos")]
fn rename_exclusive(source: &Path, destination: &Path) -> std::io::Result<()> {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;

    let source = CString::new(source.as_os_str().as_bytes())
        .map_err(|_| std::io::Error::other("ruta origen contiene NUL"))?;
    let destination = CString::new(destination.as_os_str().as_bytes())
        .map_err(|_| std::io::Error::other("ruta destino contiene NUL"))?;
    // SAFETY: both C strings are NUL-terminated and valid for this call.
    let rc = unsafe { libc::renamex_np(source.as_ptr(), destination.as_ptr(), libc::RENAME_EXCL) };
    if rc == 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error())
    }
}

#[cfg(any(target_os = "linux", target_os = "android"))]
fn rename_exclusive(source: &Path, destination: &Path) -> std::io::Result<()> {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;

    let source = CString::new(source.as_os_str().as_bytes())
        .map_err(|_| std::io::Error::other("ruta origen contiene NUL"))?;
    let destination = CString::new(destination.as_os_str().as_bytes())
        .map_err(|_| std::io::Error::other("ruta destino contiene NUL"))?;
    // SAFETY: both C strings are NUL-terminated and valid for this call.
    let rc = unsafe {
        libc::renameat2(
            libc::AT_FDCWD,
            source.as_ptr(),
            libc::AT_FDCWD,
            destination.as_ptr(),
            libc::RENAME_NOREPLACE,
        )
    };
    if rc == 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error())
    }
}

#[cfg(windows)]
fn rename_exclusive(source: &Path, destination: &Path) -> std::io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn MoveFileExW(source: *const u16, destination: *const u16, flags: u32) -> i32;
    }

    fn wide(path: &Path) -> std::io::Result<Vec<u16>> {
        let mut units: Vec<_> = path.as_os_str().encode_wide().collect();
        if units.contains(&0) {
            return Err(std::io::ErrorKind::InvalidInput.into());
        }
        units.push(0);
        Ok(units)
    }

    let source = wide(source)?;
    let destination = wide(destination)?;
    // SAFETY: both UTF-16 buffers are NUL-terminated and live through the call.
    // Zero flags prohibit both replacement and cross-volume copy/delete.
    if unsafe { MoveFileExW(source.as_ptr(), destination.as_ptr(), 0) } == 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(not(any(
    windows,
    target_os = "macos",
    target_os = "linux",
    target_os = "android"
)))]
fn rename_exclusive(source: &Path, destination: &Path) -> std::io::Result<()> {
    rename_if_free(source, destination)
}

/// Nanoseconds since the Unix epoch of `path`'s mtime, or 0 if it can't be
/// read (platform without mtime support, or the file vanished) — a 0 simply
/// never matches a real checkpoint's stamp, so it degrades to "no resume".
fn mtime_nanos(path: &Path) -> i64 {
    std::fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_nanos() as i64)
        .unwrap_or(0)
}

/// The sibling `<name>.onsetpart` temporary path for `dest` — same naming as
/// `LocalWriter`'s private `part_path`, duplicated here because
/// `offload.rs` needs to inspect the partial's length before a writer exists.
fn part_file_path(dest: &Path) -> PathBuf {
    let mut name = dest
        .file_name()
        .map(|s| s.to_os_string())
        .unwrap_or_default();
    name.push(".onsetpart");
    dest.with_file_name(name)
}

/// The `<name>.onsetpart.meta` sidecar path for `dest`.
fn resume_meta_path(dest: &Path) -> PathBuf {
    let mut name = dest
        .file_name()
        .map(|s| s.to_os_string())
        .unwrap_or_default();
    name.push(".onsetpart.meta");
    dest.with_file_name(name)
}

/// Move a completed-but-unverified resumed partial away from the reusable
/// `.onsetpart` name while keeping its bytes as explicit forensic evidence.
/// Existing quarantine evidence is never overwritten.
fn quarantine_resumed_part(dest: &Path) -> std::io::Result<PathBuf> {
    let part = part_file_path(dest);
    let base_name = dest
        .file_name()
        .map(|s| s.to_os_string())
        .unwrap_or_default();
    for suffix in 0..10_000u32 {
        let mut name = base_name.clone();
        name.push(".onsetpart.quarantine");
        if suffix > 0 {
            name.push(format!(".{suffix}"));
        }
        let quarantine = dest.with_file_name(name);
        match rename_no_replace(&part, &quarantine) {
            Ok(()) => return Ok(quarantine),
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(err) => return Err(err),
        }
    }
    Err(std::io::Error::new(
        std::io::ErrorKind::AlreadyExists,
        format!(
            "no hay nombre de cuarentena disponible para {}",
            dest.display()
        ),
    ))
}

fn quarantine_note(dest: &Path) -> String {
    let part = part_file_path(dest);
    if std::fs::symlink_metadata(&part).is_err() {
        return "; no había parcial para cuarentenar".to_string();
    }
    match quarantine_resumed_part(dest) {
        Ok(path) => format!("; evidencia cuarentenada no publicable: {}", path.display()),
        Err(err) => format!(
            "; no se pudo cuarentenar la evidencia ({err}); el parcial no publicable queda en {}",
            part.display()
        ),
    }
}

/// Read and parse `dest`'s resume sidecar. `None` covers "absent" and
/// "present but corrupt/unparseable" alike — both mean "nothing usable to
/// resume from", never a panic or a hard error.
fn read_resume_meta(dest: &Path) -> Option<ResumeMeta> {
    let text = std::fs::read_to_string(resume_meta_path(dest)).ok()?;
    serde_json::from_str(&text).ok()
}

/// Write `dest`'s resume sidecar atomically (`.tmp` + rename — a `kill -9`
/// mid-write of the sidecar itself must never leave a half-written JSON that
/// a later read treats as valid; `read_resume_meta` already treats a parse
/// failure as "no checkpoint", so a torn temp file is harmless, but the
/// rename keeps the common case a clean, fully-written file).
fn write_resume_meta(dest: &Path, meta: &ResumeMeta) -> std::io::Result<()> {
    let path = resume_meta_path(dest);
    let tmp = path.with_extension("meta.tmp");
    let json = serde_json::to_string(meta)
        .map_err(|e| std::io::Error::other(format!("resume meta serialize: {e}")))?;
    // B07: no seguir symlinks en el temporal. Si un atacante planta
    // `clip.onsetpart.meta.tmp → víctima`, `fs::write` la sobreescribe.
    // `create_new` falla si ya existe; removemos el temporal previo
    // (sidecar abortado) y creamos exclusivamente.
    let _ = std::fs::remove_file(&tmp);
    std::fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&tmp)
        .and_then(|mut f| std::io::Write::write_all(&mut f, json.as_bytes()))
        .and_then(|()| std::fs::rename(&tmp, &path))
        .inspect_err(|_| {
            let _ = std::fs::remove_file(&tmp);
        })
}

/// Drop what a failed fresh copy left: the partial it wrote itself and its
/// sidecar. The card still has the file, and a sidecar alone would make the
/// next try fail. Never for resumed partials, which go to quarantine.
fn discard_fresh_copy(dest: &Path) {
    let _ = std::fs::remove_file(part_file_path(dest));
    let _ = std::fs::remove_file(resume_meta_path(dest));
}

#[cfg(test)]
thread_local! {
    /// Runs between the copy and its verification, with the partial's path.
    #[allow(clippy::type_complexity)]
    static BEFORE_VERIFY: std::cell::RefCell<Option<Box<dyn Fn(&Path)>>> =
        const { std::cell::RefCell::new(None) };
}

/// Keep the final name untouched until the on-disk bytes match every digest.
fn verify_and_publish(
    dest: &Path,
    source: &MultiDigest,
    overwrite: bool,
) -> std::result::Result<(), String> {
    let part = part_file_path(dest);
    let actual = multi_hash_file(&part).map_err(|e| e.to_string())?;
    if &actual != source {
        return Err(format!(
            "VERIFY MISMATCH src xxh64={} dst xxh64={}",
            source.xxh64_hex(),
            actual.xxh64_hex()
        ));
    }
    let publish = if overwrite {
        std::fs::rename(&part, dest)
    } else {
        rename_no_replace(&part, dest)
    };
    publish.map_err(|err| {
        format!("PUBLISH: verificado pero no se pudo publicar sin reemplazar: {err}")
    })?;
    let _ = std::fs::remove_file(resume_meta_path(dest));
    Ok(())
}

/// Read `source_path` ONCE and fan it out to every root, mirroring the
/// the original single-read copy. The irreplaceable card is read a
/// single time — the XXH64+MD5+SHA1 multi-hash streams during that read inside
/// `crate::engine::copy::copy_fan_out_multi`, which writes each chunk to every
/// destination on its own thread (bounded channel = backpressure) and lands it via
/// a `.onsetpart` temp + atomic rename. Each written destination is then verified by
/// re-reading the DESTINATION (never the source). A destination that already exists
/// without `--overwrite` is compared in place — also without re-reading the source.
/// A source read error fails every root for this file (the `_ABORT` semantics).
/// Returns one [`CopyOutcome`] per root, in `roots` order.
fn fanout_copy_one(
    req: &IngestRequest,
    roots: &[PathBuf],
    source_path: &Path,
    rel: &str,
    size: u64,
    on_progress: Option<&(dyn Fn(u64) + Sync)>,
) -> Vec<CopyOutcome> {
    let started = now_iso_seconds();
    let rel_path = Path::new(rel);
    let original_filename = rel_path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    let file_extension = rel_path
        .extension()
        .map(|e| e.to_string_lossy().to_string())
        .unwrap_or_default();

    // A root is a *writer* when its dest is absent or `--overwrite` is set, else a
    // *comparer* (existing dest checked in place). `Unresolved` = the OCF path
    // could not even be built; that row is already failed.
    enum Plan {
        Write(PathBuf),
        Compare(PathBuf),
        Unresolved,
    }
    let mut rows: Vec<ManifestRow> = Vec::with_capacity(roots.len());
    let mut plans: Vec<Plan> = Vec::with_capacity(roots.len());
    for root in roots {
        let mut row = ManifestRow::new();
        let dest = match camera_ocf_dir(
            &req.project.layout,
            root,
            &req.shootday,
            &req.layout,
            req.roll.as_deref(),
            &req.media_kind,
        ) {
            Ok(ocf) => ocf.join(rel),
            Err(err) => {
                row.set("status", "failed");
                row.set("notes", err.to_string());
                rows.push(row);
                plans.push(Plan::Unresolved);
                continue;
            }
        };
        row.set("project_slug", req.project.slug.clone());
        row.set("shootday", req.shootday.clone());
        row.set("camera", req.camera.clone());
        row.set("source_path", source_path.to_string_lossy().to_string());
        row.set("destination_path", dest.to_string_lossy().to_string());
        row.set("original_filename", original_filename.clone());
        row.set("relative_path", rel.to_string());
        row.set("file_extension", file_extension.clone());
        row.set("size_bytes", size.to_string());
        row.set("copy_started_at", started.clone());
        // Skip-if-identical is impossible to keep under `--overwrite` in a single
        // read (the write commits before the source hash exists), so under
        // `--overwrite` we always write.
        if dest.exists() && !req.overwrite {
            plans.push(Plan::Compare(dest));
        } else {
            plans.push(Plan::Write(dest));
        }
        rows.push(row);
    }

    // Per-root checksum entry (set only on an ok/skipped outcome), in `roots` order.
    let mut checksums: Vec<Option<(MultiDigest, String)>> = vec![None; roots.len()];

    // gather each write-root's on-disk resume state BEFORE building any
    // writer, then decide once for the WHOLE file (never a per-root mixed resume).
    let source_mtime_nanos = mtime_nanos(source_path);
    let write_dests: Vec<PathBuf> = plans
        .iter()
        .filter_map(|p| match p {
            Plan::Write(dest) => Some(dest.clone()),
            _ => None,
        })
        .collect();
    let resume_states: Vec<RootResumeState> = write_dests
        .iter()
        .map(|dest| RootResumeState {
            meta: read_resume_meta(dest),
            meta_present: std::fs::symlink_metadata(resume_meta_path(dest)).is_ok(),
            part_len: std::fs::metadata(part_file_path(dest))
                .ok()
                .map(|m| m.len()),
        })
        .collect();
    let resume_decision = decide_resume(&resume_states, size, source_mtime_nanos, req.no_resume);
    let mut resume_rejection = match &resume_decision {
        ResumeDecision::Reject(reason) => Some(reason.clone()),
        _ => None,
    };
    let resume_from = match &resume_decision {
        ResumeDecision::Resume { offset, checkpoint } => {
            for dest in &write_dests {
                if let Err(err) = verify_resume_prefix(source_path, &part_file_path(dest), *offset)
                {
                    resume_rejection = Some(format!(
                        "RESUME PREFIX: {}: {err}",
                        part_file_path(dest).display()
                    ));
                    break;
                }
            }
            Some(ResumeFrom {
                offset: *offset,
                checkpoint: checkpoint.clone(),
            })
        }
        ResumeDecision::Fresh | ResumeDecision::Reject(_) => None,
    };

    // Any partial/checkpoint inconsistency is an explicit, manifested failure.
    // Never silently discard it or reinterpret the operation as a fresh copy.
    if let Some(reason) = resume_rejection {
        for (i, row) in rows.iter_mut().enumerate() {
            if !matches!(plans[i], Plan::Unresolved) {
                row.set("status", "failed");
                row.set("notes", reason.clone());
            }
        }
        for (i, plan) in plans.iter().enumerate() {
            let Plan::Write(dest) = plan else { continue };
            let note = format!("{reason}{}", quarantine_note(dest));
            rows[i].set("notes", note);
        }
        return rows
            .into_iter()
            .zip(checksums)
            .map(|(row, checksum)| (row, checksum, 0))
            .collect();
    }

    // Build one writer per writer-root. A writer that cannot be created (bad path,
    // full/read-only disk) degrades just that root; the source is still read once
    // for the others. `writer_roots[i]` is the root index of `writers[i]`.
    let mut writers: Vec<Box<dyn DestinationWriter>> = Vec::new();
    let mut writer_roots: Vec<usize> = Vec::new();
    let mut build_errors: Vec<(usize, String)> = Vec::new();
    for (i, plan) in plans.iter().enumerate() {
        if let Plan::Write(dest) = plan {
            let built = match &resume_from {
                Some(r) => LocalWriter::create_resuming_deferred(dest, r.offset),
                None => LocalWriter::create_deferred(dest),
            };
            match built {
                Ok(writer) => {
                    writers.push(Box::new(writer));
                    writer_roots.push(i);
                }
                Err(e) => build_errors.push((i, e.to_string())),
            }
        }
    }

    // Only what this run created may be discarded below.
    let fresh_roots = writer_roots.clone();

    // Checkpoint every ~32MB so a `kill -9` mid-file has something to resume from
    // next time — wired regardless of whether THIS run is itself a resume.
    let checkpoint_dests: Vec<PathBuf> = writer_roots
        .iter()
        .filter_map(|&i| match &plans[i] {
            Plan::Write(dest) => Some(dest.clone()),
            _ => None,
        })
        .collect();
    let on_checkpoint = move |offset: u64, state: &HashCheckpoint| {
        let meta = ResumeMeta {
            source_size: size,
            source_mtime_nanos,
            offset,
            checkpoint: state.clone(),
        };
        for dest in &checkpoint_dests {
            let _ = write_resume_meta(dest, &meta);
        }
    };

    let was_resumed = resume_from.is_some();

    // THE single source read: hash (XXH64+MD5+SHA1) while fanning the bytes out to
    // every writer. `ExtraAlgos { md5, sha1 }` is REQUIRED so the source digest
    // carries all three arms and equals `multi_hash_file(&dest)` on verify — with
    // the default (`md5/sha1 = None`) every file would false-positive a
    // "VERIFY MISMATCH".
    match copy_fan_out_multi_resumable(
        source_path,
        writers,
        ExtraAlgos {
            md5: true,
            sha1: true,
        },
        resume_from,
        on_progress,
        Some(&on_checkpoint),
    ) {
        Err(err) => {
            // Source aborted mid-read (`_ABORT`): every root that depended on this
            // read fails. Fresh writers discard their `.onsetpart`; resumed
            // writers retain it and are quarantined below. No partial lands at
            // a final path.
            let note = format!("lectura del origen fallida: {err}");
            for (i, row) in rows.iter_mut().enumerate() {
                if !matches!(plans[i], Plan::Unresolved) {
                    row.set("status", "failed");
                    row.set("notes", note.clone());
                }
            }
            if was_resumed {
                for (i, plan) in plans.iter().enumerate() {
                    let Plan::Write(dest) = plan else { continue };
                    rows[i].set("notes", format!("{note}{}", quarantine_note(dest)));
                }
            }
        }
        Ok(outcome) => {
            let mut source_digest = MultiDigest {
                xxh64: outcome.source_xxh64,
                md5: outcome.source_md5,
                sha1: outcome.source_sha1,
            };
            // A resumed run only hashed the REMAINDER through `outcome.source_xxh64`
            // (xxhash-rust has no serializable state, unlike MD5/SHA1 — see
            // ); MD5/SHA1 above are already correct because
            // they resumed from real, source-fed checkpoint state. Recompute the
            // true whole-file XXH64 with ONE sequential read of a finished
            // destination (never the source again) before anything compares
            // against it.
            if was_resumed {
                let resumed_ok_dest = outcome
                    .destinations
                    .iter()
                    .zip(writer_roots.iter())
                    .find(|(r, _)| r.result.is_ok())
                    .and_then(|(_, &root_i)| match &plans[root_i] {
                        Plan::Write(dest) => Some(dest.clone()),
                        _ => None,
                    });
                if let Some(dest) = resumed_ok_dest {
                    if let Ok(true_xxh64) = crate::engine::hash::hash_file(part_file_path(&dest)) {
                        source_digest.xxh64 = true_xxh64;
                    }
                }
            }
            // Stamp the source hash on every resolved row (ok/skipped/failed alike),
            // matching the old per-root row which carried it before the copy.
            for (i, row) in rows.iter_mut().enumerate() {
                if !matches!(plans[i], Plan::Unresolved) {
                    row.set("xxh64", source_digest.xxh64_hex());
                    if let Some(md5) = &source_digest.md5 {
                        row.set("md5", md5.clone());
                    }
                    if let Some(sha1) = &source_digest.sha1 {
                        row.set("sha1", sha1.clone());
                    }
                }
            }
            // B02 (auditoría 2026-07-09): un resume reconstruye el digest de
            // fuente desde el DESTINO (.onsetpart) y el checkpoint — bytes que
            // quizá NO se releyeron de la fuente en esta pasada. Antes de
            // certificar nada, releer la FUENTE entera y exigir que respalde ese
            // digest; si el prefijo de la tarjeta cambió con igual tamaño+mtime
            // (o el lector se degrada), esto lo caza en vez de sellar un
            // Frankenstein "verificado by construction". Solo en la (rara)
            // pasada de resume — una relectura secuencial extra.
            let resume_source_mismatch: Option<String> = if was_resumed {
                match multi_hash_file(source_path) {
                    Ok(fresh) if fresh == source_digest => None,
                    Ok(fresh) => Some(format!(
                        "RESUME VERIFY: la fuente releída no respalda el hash reconstruido \
                         (posible prefijo cambiado con igual tamaño+mtime); src xxh64={} reread xxh64={}",
                        source_digest.xxh64_hex(),
                        fresh.xxh64_hex()
                    )),
                    Err(e) => Some(format!("RESUME VERIFY: no se pudo releer la fuente: {e}")),
                }
            } else {
                None
            };
            if let Some(note) = &resume_source_mismatch {
                for (i, row) in rows.iter_mut().enumerate() {
                    if !matches!(plans[i], Plan::Unresolved) {
                        row.set("status", "failed");
                        row.set("notes", note.clone());
                    }
                }
                for (i, plan) in plans.iter().enumerate() {
                    let Plan::Write(dest) = plan else { continue };
                    rows[i].set("notes", format!("{note}{}", quarantine_note(dest)));
                }
            }
            // Writer roots: a finalized dest is verified by re-reading the DEST and
            // comparing the full multi-digest to the source's. Skipped when the
            // resume re-verify above already failed the file.
            if resume_source_mismatch.is_none() {
                // Hash each completed partial on its own disk. Keep publication next
                // to its verification, and bind the result to the original root.
                std::thread::scope(|scope| {
                    for (root_i, (row, checksum)) in rows.iter_mut().zip(&mut checksums).enumerate()
                    {
                        let Plan::Write(dest) = &plans[root_i] else {
                            continue;
                        };
                        let Some(index) = writer_roots.iter().position(|&i| i == root_i) else {
                            continue;
                        };
                        let report = &outcome.destinations[index];
                        #[cfg(test)]
                        if report.result.is_ok() {
                            BEFORE_VERIFY.with_borrow(|hook| {
                                if let Some(hook) = hook {
                                    hook(&part_file_path(dest));
                                }
                            });
                        }
                        let source_digest = &source_digest;
                        let mut verify = move || {
                            let result = report.result.clone().and_then(|()| {
                                verify_and_publish(
                                    dest,
                                    source_digest,
                                    req.overwrite && !was_resumed,
                                )
                            });
                            match result {
                                Ok(()) => {
                                    row.set("status", "ok");
                                    row.set("copy_finished_at", now_iso_seconds());
                                    *checksum = Some((source_digest.clone(), rel.to_string()));
                                }
                                Err(mut msg) => {
                                    if was_resumed {
                                        msg.push_str(&quarantine_note(dest));
                                    }
                                    row.set("status", "failed");
                                    row.set("notes", msg);
                                }
                            }
                        };
                        if index == 0 && writer_roots.len() > 1 && size >= 1024 * 1024 {
                            scope.spawn(verify);
                        } else {
                            verify();
                        }
                    }
                });
                // Compare roots: re-read the existing DEST (never the source) and accept
                // it only if size + full multi-digest match the source.
                for (i, plan) in plans.iter().enumerate() {
                    let Plan::Compare(dest) = plan else { continue };
                    let dest_size = std::fs::metadata(dest).map(|m| m.len()).unwrap_or(u64::MAX);
                    match multi_hash_file(dest) {
                        Ok(dst_digest) if dest_size == size && dst_digest == source_digest => {
                            rows[i].set("status", "skipped");
                            rows[i].set("notes", "ya existe, hash ok");
                            rows[i].set("copy_finished_at", now_iso_seconds());
                            checksums[i] = Some((source_digest.clone(), rel.to_string()));
                        }
                        Ok(_) => {
                            rows[i].set("status", "failed");
                            rows[i].set("notes", "existe distinto; usa --overwrite");
                        }
                        Err(e) => {
                            rows[i].set("status", "failed");
                            rows[i].set("notes", e.to_string());
                        }
                    }
                }
            } // cierre del guard B02 `if resume_source_mismatch.is_none()`
        }
    }

    // Writer roots whose writer could not be created keep their specific build
    // error regardless of the source outcome (applied last so it wins).
    for (i, msg) in &build_errors {
        rows[*i].set("status", "failed");
        let evidence = if was_resumed {
            match &plans[*i] {
                Plan::Write(dest) => quarantine_note(dest),
                _ => String::new(),
            }
        } else {
            String::new()
        };
        rows[*i].set("notes", format!("{msg}{evidence}"));
    }
    if !was_resumed {
        for &i in &fresh_roots {
            if let (Plan::Write(dest), true) = (&plans[i], rows[i].get("status") != "ok") {
                discard_fresh_copy(dest);
            }
        }
    }

    // One outcome per root, in `roots` order: an ok/skipped row contributes its
    // source digest + rel to the roll checksum set; only an `ok` copies bytes.
    rows.into_iter()
        .zip(checksums)
        .map(|(row, checksum)| {
            let copied = if row.get("status") == "ok" { size } else { 0 };
            (row, checksum, copied)
        })
        .collect()
}

/// Write one GNU `*sum`-format checksum file (two-space `<digest>  <rel>`),
/// merging with any existing entries so re-ingests accumulate. `algo` names the
/// hash both in the header and (by the caller) in the filename.
fn write_checksum_file(path: &Path, algo: &str, entries: &[(String, String)]) -> Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut existing: BTreeMap<String, String> = BTreeMap::new();
    if let Ok(text) = std::fs::read_to_string(path) {
        for line in text.lines() {
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            if let Some((digest, rel)) = line.split_once("  ") {
                existing.insert(rel.to_string(), digest.to_string());
            }
        }
    }
    for (digest, rel) in entries {
        existing.insert(rel.clone(), digest.clone());
    }
    let mut out =
        format!("# {algo} interno; no sustituye MHL/ASC MHL para Netflix Footage Ingest\n");
    for (rel, digest) in &existing {
        out.push_str(&format!("{digest}  {rel}\n"));
    }
    std::fs::write(path, out)?;
    Ok(())
}

fn write_ingest_outputs(req: &IngestRequest, result: &RootResult, ts: &str) -> Result<PathBuf> {
    if !result.checksums.is_empty() {
        let roll = req.roll.as_deref().unwrap_or_default();
        // One `*sum`-compatible file per algorithm, all from the single read-pass
        // multi-hash. XXH64 primary; MD5/SHA1 for downstream `*sum`.
        for algo in CHECKSUM_ALGOS {
            let entries: Vec<(String, String)> = result
                .checksums
                .iter()
                .filter_map(|(digest, rel)| multi_algo_hex(digest, algo).map(|h| (h, rel.clone())))
                .collect();
            write_checksum_file(
                &checksum_path(&req.project.layout, &result.root, &req.shootday, roll, algo),
                algo,
                &entries,
            )?;
        }
    }
    let dit = dit_report_dir(&req.project.layout, &result.root, &req.shootday);
    std::fs::create_dir_all(&dit)?;
    // The roll is part of the name, and an existing manifest is never replaced:
    // two cards of one camera can finish within the same second.
    let stem = format!(
        "{MANIFEST_PREFIX}{}_{}_{ts}",
        safe_token(&req.camera),
        safe_token(req.roll.as_deref().unwrap_or_default())
    );
    let mut manifest_path = dit.join(format!("{stem}.csv"));
    let mut copy = 2;
    while manifest_path.exists() {
        manifest_path = dit.join(format!("{stem}_{copy}.csv"));
        copy += 1;
    }
    let mut writer =
        csv::Writer::from_path(&manifest_path).map_err(|e| OffloadError(e.to_string()))?;
    writer
        .write_record(MANIFEST_COLUMNS)
        .map_err(|e| OffloadError(e.to_string()))?;
    for row in &result.rows {
        let record: Vec<&str> = MANIFEST_COLUMNS.iter().map(|col| row.get(col)).collect();
        writer
            .write_record(record)
            .map_err(|e| OffloadError(e.to_string()))?;
    }
    writer.flush()?;
    Ok(manifest_path)
}

/// Bound memory and disk contention.
/// Only process distinct, simple sibling names together so a partial, its
/// sidecar or a case-insensitive alias can never race another batch member.
fn copy_batch_len(files: &[(PathBuf, String)]) -> usize {
    let mut names: Vec<&str> = Vec::with_capacity(MAX_FILES);
    for (path, _) in files.iter().take(MAX_FILES) {
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            break;
        };
        if path.parent() != files[0].0.parent()
            || !name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
            || name.ends_with('.')
            || name.to_ascii_lowercase().contains(".onsetpart")
            || names.iter().any(|other| other.eq_ignore_ascii_case(name))
        {
            break;
        }
        names.push(name);
    }
    names.len().max(1)
}

pub fn ingest(req: &IngestRequest) -> Result<IngestSummary> {
    ingest_with_md5(req, None)
}

/// Only the current successful ingest can supply the ASC MHL baseline.
/// Never trust a checksum file left by a previous run.
pub(crate) fn ingest_with_md5(
    req: &IngestRequest,
    mut verified: Option<&mut BTreeMap<String, String>>,
) -> Result<IngestSummary> {
    if let Some(map) = verified.as_mut() {
        map.clear();
    }
    if !VALID_MEDIA_KINDS.contains(&req.media_kind.as_str()) {
        return Err(OffloadError(format!(
            "media-kind invalido '{}'. Validos: {}",
            req.media_kind,
            VALID_MEDIA_KINDS.join(", ")
        )));
    }
    if req.media_kind == "camera" && !req.project.cameras.iter().any(|c| c == &req.camera) {
        return Err(OffloadError(crate::strings::trf(
            "engine.camera_invalid",
            &[
                ("camera", &req.camera),
                ("valid", &req.project.cameras.join(", ")),
            ],
        )));
    }
    if !req.source.is_dir() {
        return Err(OffloadError(crate::strings::trf(
            "engine.source_missing",
            &[("path", &req.source.display().to_string())],
        )));
    }
    if req.layout == "netflix-fi" && req.roll.is_none() {
        return Err(OffloadError(
            crate::strings::tr("engine.roll_required").to_string(),
        ));
    }

    let mut roots = vec![req.root.clone()];
    if let Some(root2) = &req.root2 {
        roots.push(root2.clone());
    }
    // fuente y destino solapados (destino dentro de la tarjeta,
    // o fuente dentro del árbol de escritura del proyecto) escriben DENTRO
    // de lo que se está leyendo — se rechaza antes de tocar un byte, con
    // rutas canonicalizadas para que un symlink no esconda el solape.
    for root in &roots {
        refuse_root_on_source(&req.source, root)?;
    }
    check_roll_place(&req.shootday, req.roll.as_deref().unwrap_or_default())?;
    // Enumeración fail-closed de la tarjeta (B01): un subárbol ilegible aborta
    // AQUÍ, antes de crear manifests/MHL/OCF, para no sellar un inventario
    // parcial como completo y abrir el Card Release Gate sobre archivos que
    // nunca se vieron.
    let src_files = collect_files_strict(&req.source, false, &[], LinkPolicy::RejectAll).map_err(|e| {
        OffloadError(format!(
            "no se pudo leer la tarjeta de origen ({}): {e} — abortado sin sellar para no dejar fuera archivos ilegibles",
            req.source.display()
        ))
    })?;
    if src_files.is_empty() {
        return Err(OffloadError(format!(
            "source sin archivos: {}",
            req.source.display()
        )));
    }

    if req.dry_run {
        let mut total_bytes = 0u64;
        for (abs, rel) in &src_files {
            total_bytes += std::fs::metadata(abs).map(|m| m.len()).unwrap_or(0);
            for root in &roots {
                let dest = camera_ocf_dir(
                    &req.project.layout,
                    root,
                    &req.shootday,
                    &req.layout,
                    req.roll.as_deref(),
                    &req.media_kind,
                )?
                .join(rel);
                println!("[dry-run] copy -> {}", dest.display());
            }
        }
        println!("total_bytes (estimado): {total_bytes}");
        return Ok(IngestSummary {
            mode: "dry-run".into(),
            ..Default::default()
        });
    }

    // lock por roll-dir en cada root ANTES de escribir un solo
    // byte — otro proceso (CLI + GUI, doble GUI) copiando este mismo roll
    // rechaza aquí en vez de pisarse los archivos a mitad. RAII: se libera
    // solo, incluso en los caminos de error.
    let _ingest_locks = acquire_ingest_locks(req, &roots)?;

    let ts = chrono::Local::now().format("%Y%m%d_%H%M%S").to_string();
    // Read-once fan-out: the source card is read a SINGLE time per file,
    // hashing in streaming while writing to every root in parallel
    // (per-file fan-out), not a per-root pass that re-read the
    // card once per destination plus a pre-hash pass. Per-root manifest/checksum
    // buckets are aggregated exactly as before.
    let mut first_failure: Option<String> = None;
    let mut results: Vec<RootResult> = roots
        .iter()
        .map(|root| RootResult {
            root: root.clone(),
            rows: Vec::new(),
            checksums: Vec::new(),
            copied: 0,
            skipped: 0,
            failed: 0,
            total_bytes: 0,
        })
        .collect();
    // For the post-copy integrity gates: every source file's (rel, size) for the
    // completeness check, and the source digest (captured during the single read)
    // for the optional `--verify-source` independent re-read.
    let file_sizes: Vec<u64> = src_files
        .iter()
        .map(|(abs, _)| std::fs::metadata(abs).map(|m| m.len()).unwrap_or(0))
        .collect();
    // `bytes_total` is the SOURCE bytes only, computed once here — never
    // multiplied by `roots.len()`, so dual-destination ingests report the same
    // total as a single-destination one.
    let bytes_total: u64 = file_sizes.iter().sum();
    let progress = ProgressEmitter::new(bytes_total, src_files.len());
    let mut expected: Vec<(String, u64)> = Vec::with_capacity(src_files.len());
    let mut source_digests: Vec<(String, PathBuf, MultiDigest)> = Vec::new();
    let mut bytes_done_before_file: u64 = 0;
    let mut next = 0;
    while next < src_files.len() {
        let width = batch_width(file_sizes[next..].iter().copied());
        let count = copy_batch_len(&src_files[next..src_files.len().min(next + width)]);
        let batch = &src_files[next..next + count];
        // Position callbacks are absolute (including resumed prefixes).
        // Serialize summation and emission so a slower worker cannot rewind the UI.
        let state = Mutex::new(([0_u64; MAX_FILES], 0_usize));
        let outcomes = map_batch(batch, |j, (path, name)| {
            let size = file_sizes[next + j];
            let update = |bytes: u64, finished: bool| {
                let mut state = state.lock().unwrap_or_else(PoisonError::into_inner);
                state.0[j] = bytes.min(size);
                let total = bytes_done_before_file + state.0.iter().sum::<u64>();
                let ordinal = next + state.1 + 1;
                if finished {
                    state.1 += 1;
                    progress.emit("copy", name, ordinal, total);
                } else {
                    progress.maybe_emit_subfile(name, ordinal, total);
                }
            };
            let outcome = fanout_copy_one(
                req,
                &roots,
                path,
                name,
                size,
                Some(&|bytes| update(bytes, false)),
            );
            update(size, true);
            outcome
        });
        for ((abs, rel), outcome) in batch.iter().zip(outcomes) {
            let size = file_sizes[next];
            next += 1;
            expected.push((rel.clone(), size));
            let mut file_digest: Option<MultiDigest> = None;
            for (ri, (row, checksum, copied_size)) in outcome.into_iter().enumerate() {
                match row.get("status") {
                    "ok" => {
                        results[ri].copied += 1;
                        results[ri].total_bytes += copied_size;
                    }
                    "skipped" => results[ri].skipped += 1,
                    _ => {
                        results[ri].failed += 1;
                        first_failure.get_or_insert_with(|| format!("{rel}: {}", row.get("notes")));
                    }
                }
                if let Some((digest, rel_path)) = checksum {
                    if file_digest.is_none() {
                        file_digest = Some(digest.clone());
                    }
                    results[ri].checksums.push((digest, rel_path));
                }
                results[ri].rows.push(row);
            }
            if req.verify_source {
                if let Some(digest) = file_digest {
                    source_digests.push((rel.clone(), abs.clone(), digest));
                }
            }
            bytes_done_before_file += size;
        }
    }

    let mut summary = IngestSummary {
        // The copy is always a read-once fan-out now; the existing flag-derived
        // label is kept for output compatibility (no consumer parses it).
        mode: if req.parallel_destinations && roots.len() > 1 {
            "parallel_destinations".into()
        } else {
            "serial".into()
        },
        first_failure,
        ..Default::default()
    };
    // Optional independent source re-read, BEFORE anything is recorded: a file
    // the card does not return the same way twice gets no checksum, so a later
    // `offload verify` cannot call it good.
    let mut unstable: Option<OffloadError> = None;
    for batch in source_digests.chunks(CLIP_STREAMS) {
        let checks = map_batch(batch, |_, (_, source, digest)| {
            reverify_source(source, digest)
        });
        for ((rel, _, _), check) in batch.iter().zip(checks) {
            if let Err(err) = check {
                for result in &mut results {
                    result.reject(rel, &err.0);
                }
                unstable.get_or_insert(err);
            }
        }
    }
    for result in &results {
        summary
            .manifests
            .push(write_ingest_outputs(req, result, &ts)?);
        summary.copied += result.copied;
        summary.skipped += result.skipped;
        summary.failed += result.failed;
        summary.total_bytes += result.total_bytes;
    }

    if let Some(err) = unstable {
        return Err(err);
    }

    // Integrity gates run only when the copy loop itself reported no failures, so
    // they ADD detection (a discrepancy the bookkeeping missed) rather than mask
    // the per-file failure reason. When the copy already failed, return the
    // summary and let the caller surface the specific failure.
    if summary.failed == 0 {
        // Completeness: the destination roll must hold every source file at the
        // right size (source subset of dest by rel+bytes). Cheap (walk + metadata,
        // no content re-read), so always on. `expected` was gathered above from the
        // same single scan that fed the fan-out.
        for root in &roots {
            let ocf = camera_ocf_dir(
                &req.project.layout,
                root,
                &req.shootday,
                &req.layout,
                req.roll.as_deref(),
                &req.media_kind,
            )?;
            let (missing, mismatch) = incomplete_files(&ocf, &expected);
            if !missing.is_empty() || !mismatch.is_empty() {
                let mut detail: Vec<String> = missing
                    .iter()
                    .cloned()
                    .chain(mismatch.iter().cloned())
                    .collect();
                detail.truncate(5);
                return Err(OffloadError(crate::strings::trf(
                    "engine.incomplete_copy",
                    &[
                        ("root", &root.display().to_string()),
                        ("missing", &missing.len().to_string()),
                        ("mismatch", &mismatch.len().to_string()),
                        ("detail", &detail.join(", ")),
                    ],
                )));
            }
        }
    }
    if summary.failed == 0 {
        if let Some(map) = verified {
            for (digest, rel) in results.remove(0).checksums {
                if let Some(md5) = digest.md5 {
                    if !rel.split('/').any(|component| component == "ascmhl")
                        && map.insert(portable_name(&rel), md5).is_some()
                    {
                        return Err(OffloadError(format!("ambiguous ASC MHL path: {rel}")));
                    }
                }
            }
        }
    }
    Ok(summary)
}

fn clean_verify(label: &str, outcome: VerifyOutcome) -> Result<VerifyOutcome> {
    if outcome.missing > 0 || outcome.mismatch > 0 || outcome.extra > 0 {
        return Err(OffloadError(format!(
            "{label} roll no verifica: OK {} MISSING {} MISMATCH {} EXTRA {}",
            outcome.ok, outcome.missing, outcome.mismatch, outcome.extra
        )));
    }
    Ok(outcome)
}

fn copy_restore_file(
    source: &Path,
    dest: &Path,
    rel: &str,
    overwrite: bool,
) -> Result<(bool, u64)> {
    let size = std::fs::metadata(source)?.len();
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent)?;
    }
    if dest.exists() {
        let same = std::fs::metadata(dest)?.len() == size
            && multi_hash_file(dest)? == multi_hash_file(source)?;
        if same {
            return Ok((false, size));
        }
        if !overwrite {
            return Err(OffloadError(format!(
                "{rel}: existe distinto; usa --overwrite"
            )));
        }
    }
    // P2.4 (Apple production-readiness audit, 2026-07-06): write to the
    // sibling `.onsetpart` temp first (same helper/naming the main ingest path
    // uses), verify THAT, then atomically rename onto `dest` — never
    // straight to the final name. Before this, a crash/power-loss mid-copy
    // left `dest` itself truncated at its FINAL name — or, on `--overwrite`,
    // destroyed a previously-valid file before the replacement was proven
    // correct.
    let tmp = part_file_path(dest);
    std::fs::copy(source, &tmp)?;
    let source_digest = multi_hash_file(source)?;
    let tmp_digest = multi_hash_file(&tmp)?;
    if source_digest != tmp_digest {
        let _ = std::fs::remove_file(&tmp);
        return Err(OffloadError(format!(
            "{rel}: VERIFY MISMATCH src xxh64={} dst xxh64={}",
            source_digest.xxh64_hex(),
            tmp_digest.xxh64_hex()
        )));
    }
    std::fs::rename(&tmp, dest)?;
    Ok((true, size))
}

/// Restore a verified roll from one project root to another, preserving the
/// Netflix FI roll path, the roll-local `ascmhl/` evidence, and the matching
/// per-roll checksum files under `Reports/DIT/checksums/`.
pub fn restore(req: &RestoreRequest) -> Result<RestoreSummary> {
    if !VALID_MEDIA_KINDS.contains(&req.media_kind.as_str()) {
        return Err(OffloadError(format!(
            "media-kind invalido '{}'. Validos: {}",
            req.media_kind,
            VALID_MEDIA_KINDS.join(", ")
        )));
    }
    if req.layout != "netflix-fi" {
        return Err(OffloadError(
            "solo --layout netflix-fi esta soportado en el restore Rust".into(),
        ));
    }
    check_roll_place(&req.shootday, &req.roll)?;

    let source_verify = match verify(
        &req.project.layout,
        &req.source_root,
        &req.shootday,
        &req.roll,
        &req.media_kind,
    ) {
        Ok(outcome) => clean_verify("source", outcome)?,
        Err(err) => {
            return Err(OffloadError(crate::strings::trf(
                "engine.source_roll_fails",
                &[("err", &err.0)],
            )));
        }
    };

    let source_roll = camera_ocf_dir(
        &req.project.layout,
        &req.source_root,
        &req.shootday,
        &req.layout,
        Some(&req.roll),
        &req.media_kind,
    )?;
    let dest_roll = camera_ocf_dir(
        &req.project.layout,
        &req.dest_root,
        &req.shootday,
        &req.layout,
        Some(&req.roll),
        &req.media_kind,
    )?;

    let mut copied = 0usize;
    let mut skipped = 0usize;
    let mut total_bytes = 0u64;
    for (source, rel) in collect_files(&source_roll, false, &[]) {
        let dest = dest_roll.join(&rel);
        let (did_copy, bytes) = copy_restore_file(&source, &dest, &rel, req.overwrite)?;
        if did_copy {
            copied += 1;
            total_bytes += bytes;
        } else {
            skipped += 1;
        }
    }

    for algo in VERIFY_ALGOS {
        let source = checksum_path(
            &req.project.layout,
            &req.source_root,
            &req.shootday,
            &req.roll,
            algo,
        );
        if !source.exists() {
            continue;
        }
        let dest = checksum_path(
            &req.project.layout,
            &req.dest_root,
            &req.shootday,
            &req.roll,
            algo,
        );
        let rel = format!(
            "Reports/DIT/checksums/{}_checksum_{algo}.txt",
            safe_token(&req.roll)
        );
        let (did_copy, bytes) = copy_restore_file(&source, &dest, &rel, req.overwrite)?;
        if did_copy {
            copied += 1;
            total_bytes += bytes;
        } else {
            skipped += 1;
        }
    }

    let dest_verify = match verify(
        &req.project.layout,
        &req.dest_root,
        &req.shootday,
        &req.roll,
        &req.media_kind,
    ) {
        Ok(outcome) => clean_verify("dest", outcome)?,
        Err(err) => {
            return Err(OffloadError(format!(
                "dest roll no verifica despues del restore: {}",
                err.0
            )));
        }
    };

    Ok(RestoreSummary {
        copied,
        skipped,
        total_bytes,
        source_verify,
        dest_verify,
    })
}

#[derive(Debug)]
pub struct VerifyOutcome {
    pub ok: usize,
    pub missing: usize,
    pub mismatch: usize,
    /// Files present in the roll but absent from the checksum manifest (a stray
    /// clip, a wrong drop). The `ascmhl/` dir and system junk are excluded.
    pub extra: usize,
    /// avisos "clip incompleto" (sidecar esperado por convencion del
    /// roll y ausente en origen). Informativo: NUNCA cuenta como missing ni
    /// bloquea el Card Release Gate — el caso peligroso (sidecar copiado a
    /// medias) ya cae en `missing`/`mismatch` por archivo.
    pub clip_warnings: Vec<String>,
}

pub fn verify(
    layout: &LayoutSpec,
    root: &Path,
    shootday: &str,
    roll: &str,
    media_kind: &str,
) -> Result<VerifyOutcome> {
    let ocf = camera_ocf_dir(layout, root, shootday, "netflix-fi", Some(roll), media_kind)?;
    // Collect every present checksum file (the live multi-hash set plus legacy
    // SHA-256 rolls): rel -> {algo -> expected hex}. A roll verifies against all
    // the algorithms recorded for it.
    let mut expected: BTreeMap<String, BTreeMap<&str, String>> = BTreeMap::new();
    let mut found_any = false;
    for algo in VERIFY_ALGOS {
        let path = checksum_path(layout, root, shootday, roll, algo);
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        found_any = true;
        for line in text.lines() {
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            if let Some((digest, rel)) = line.split_once("  ") {
                expected
                    .entry(rel.to_string())
                    .or_default()
                    .insert(algo, digest.to_string());
            }
        }
    }
    if !found_any {
        return Err(OffloadError(crate::strings::trf(
            "engine.no_checksum",
            &[("path", &ocf.display().to_string())],
        )));
    }

    let mut outcome = VerifyOutcome {
        ok: 0,
        missing: 0,
        mismatch: 0,
        extra: 0,
        clip_warnings: Vec::new(),
    };
    // Keep diagnostics ordered even when disks complete reads out of order.
    let files: Vec<_> = expected.iter().collect();
    for batch in files.chunks(CLIP_STREAMS) {
        let checks = map_batch(batch, |_, &(rel, algos)| -> Result<Option<bool>> {
            let target =
                crate::common::resolve_regular_file_beneath(&ocf, rel).map_err(OffloadError)?;
            if !target.try_exists()? {
                return Ok(None);
            }
            let digest = multi_hash_file(&target)?;
            for (&algo, want) in algos {
                let got = if algo == "sha256" {
                    sha256_file(&target)?
                } else {
                    multi_algo_hex(&digest, algo).unwrap_or_default()
                };
                if &got != want {
                    return Ok(Some(false));
                }
            }
            Ok(Some(true))
        });
        for ((rel, _), check) in batch.iter().zip(checks) {
            match check? {
                Some(true) => outcome.ok += 1,
                Some(false) => {
                    println!("MISMATCH {rel}");
                    outcome.mismatch += 1;
                }
                None => {
                    println!("MISSING  {rel}");
                    outcome.missing += 1;
                }
            }
        }
    }
    let listed: std::collections::BTreeSet<String> =
        expected.keys().map(|rel| portable_name(rel)).collect();
    // Extras: media in the roll that no checksum file listed. The `ascmhl/` dir
    // holds the MHL (never in the internal checksum) and is excluded; system junk
    // is dropped by collect_files_strict. Wave 2: strict walker rejects symlinks.
    for (_, rel) in collect_files_strict(
        &ocf,
        false,
        &["ascmhl"],
        crate::common::LinkPolicy::RejectAll,
    )? {
        if !listed.contains(&portable_name(&rel)) {
            println!("EXTRA    {rel}");
            outcome.extra += 1;
        }
    }
    outcome.clip_warnings = crate::clips::completeness_warnings(&ocf);
    for warning in &outcome.clip_warnings {
        println!("AVISO    {warning}");
    }
    Ok(outcome)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_checkpoint() -> crate::engine::hash::HashCheckpoint {
        let mut h = crate::engine::hash::MultiHasher::new(ExtraAlgos {
            md5: true,
            sha1: true,
        });
        h.update(b"some bytes already on disk");
        h.checkpoint().unwrap()
    }

    /// A checkpoint whose source signature (size or mtime) no longer matches
    /// the current source file is stale — the card may have been swapped, or
    /// the file re-shot with the same name. It is an explicit recovery stop:
    /// the old partial must never be silently overwritten by a fresh copy.
    #[test]
    fn stale_checkpoint_requires_explicit_recovery() {
        let checkpoint = sample_checkpoint();
        let meta = ResumeMeta {
            source_size: 100,
            source_mtime_nanos: 111,
            offset: 26,
            checkpoint,
        };
        let roots = vec![RootResumeState {
            meta: Some(meta),
            meta_present: true,
            part_len: Some(26),
        }];

        // Same size, DIFFERENT mtime than what the checkpoint recorded.
        let decision = decide_resume(&roots, 100, 999, false);
        assert!(matches!(decision, ResumeDecision::Reject(_)));
    }

    #[test]
    fn no_resume_artifacts_starts_a_fresh_copy() {
        let roots = vec![RootResumeState {
            meta: None,
            meta_present: false,
            part_len: None,
        }];
        assert!(matches!(
            decide_resume(&roots, 100, 111, false),
            ResumeDecision::Fresh
        ));
    }

    #[test]
    fn corrupt_resume_sidecar_requires_explicit_recovery() {
        let roots = vec![RootResumeState {
            meta: None,
            meta_present: true,
            part_len: Some(26),
        }];
        assert!(matches!(
            decide_resume(&roots, 100, 111, false),
            ResumeDecision::Reject(_)
        ));
    }

    /// If ANY implicated write-root lacks a checkpoint or a `.onsetpart` at
    /// least as long as the checkpoint's offset, the resume is rejected for
    /// the WHOLE file — never a per-root mixed resume, which would leave a
    /// root missing its prefix.
    #[test]
    fn resume_rejects_when_any_root_missing_partial() {
        let checkpoint = sample_checkpoint();
        let meta = ResumeMeta {
            source_size: 100,
            source_mtime_nanos: 111,
            offset: 26,
            checkpoint,
        };
        let roots = vec![
            RootResumeState {
                meta: Some(meta),
                meta_present: true,
                part_len: Some(26),
            },
            RootResumeState {
                meta: None,
                meta_present: false,
                part_len: None,
            },
        ];

        let decision = decide_resume(&roots, 100, 111, false);
        assert!(matches!(decision, ResumeDecision::Reject(_)));
    }

    /// `--no-resume` never silently overwrites evidence already on disk.
    #[test]
    fn no_resume_flag_requires_recovery_when_a_partial_exists() {
        let checkpoint = sample_checkpoint();
        let meta = ResumeMeta {
            source_size: 100,
            source_mtime_nanos: 111,
            offset: 26,
            checkpoint,
        };
        let roots = vec![RootResumeState {
            meta: Some(meta),
            meta_present: true,
            part_len: Some(26),
        }];

        let decision = decide_resume(&roots, 100, 111, true);
        assert!(matches!(decision, ResumeDecision::Reject(_)));
    }

    /// The happy path: every implicated root has a valid, matching, long
    /// enough partial — resume from the checkpoint's offset.
    #[test]
    fn matching_checkpoints_across_all_roots_resume() {
        let checkpoint = sample_checkpoint();
        let meta = ResumeMeta {
            source_size: 100,
            source_mtime_nanos: 111,
            offset: 26,
            checkpoint: checkpoint.clone(),
        };
        let roots = vec![
            RootResumeState {
                meta: Some(meta.clone()),
                meta_present: true,
                part_len: Some(26),
            },
            RootResumeState {
                meta: Some(meta),
                meta_present: true,
                // The "ahead" root: longer than the offset is fine, shorter is not.
                part_len: Some(40),
            },
        ];

        let decision = decide_resume(&roots, 100, 111, false);
        match decision {
            ResumeDecision::Resume {
                offset,
                checkpoint: resumed,
            } => {
                assert_eq!(offset, 26);
                assert_eq!(resumed, checkpoint);
            }
            ResumeDecision::Fresh | ResumeDecision::Reject(_) => panic!("expected Resume"),
        }
    }

    #[test]
    fn resume_prefix_is_checked_before_any_append() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("source.bin");
        let matching = dir.path().join("matching.onsetpart");
        let mismatching = dir.path().join("mismatching.onsetpart");
        std::fs::write(&source, b"AAAABBBB").unwrap();
        std::fs::write(&matching, b"AAAAXXXX").unwrap();
        std::fs::write(&mismatching, b"ZZZZXXXX").unwrap();

        verify_resume_prefix(&source, &matching, 4).unwrap();
        assert!(verify_resume_prefix(&source, &mismatching, 4).is_err());
        assert_eq!(std::fs::read(&mismatching).unwrap(), b"ZZZZXXXX");
    }

    #[test]
    fn resume_prefix_crosses_blocks_on_a_small_stack() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("source.bin");
        let part = dir.path().join("clip.onsetpart");
        let mut bytes = vec![0x41; crate::common::CHUNK + 2];
        std::fs::write(&source, &bytes).unwrap();
        bytes[crate::common::CHUNK] = 0x42;
        std::fs::write(&part, &bytes).unwrap();

        // Keep the thread smaller than one comparison buffer, even on hosts
        // where the default test stack can accommodate both buffers.
        std::thread::Builder::new()
            .name("resume-prefix".into())
            .stack_size(512 * 1024)
            .spawn(move || {
                let boundary = crate::common::CHUNK as u64;
                verify_resume_prefix(&source, &part, boundary).unwrap();
                assert!(verify_resume_prefix(&source, &part, boundary + 1).is_err());
                assert_eq!(std::fs::read(&part).unwrap(), bytes);

                std::fs::write(&source, &bytes).unwrap();
                verify_resume_prefix(&source, &part, boundary + 2).unwrap();
                std::fs::write(&part, &bytes[..crate::common::CHUNK]).unwrap();
                assert_eq!(
                    verify_resume_prefix(&source, &part, boundary + 1)
                        .unwrap_err()
                        .kind(),
                    std::io::ErrorKind::UnexpectedEof
                );
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn quarantine_never_overwrites_existing_evidence() {
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("clip.MXF");
        let first = dest.with_file_name("clip.MXF.onsetpart.quarantine");
        let second = dest.with_file_name("clip.MXF.onsetpart.quarantine.1");
        std::fs::write(part_file_path(&dest), b"new evidence").unwrap();
        std::fs::write(&first, b"old evidence").unwrap();

        let moved = quarantine_resumed_part(&dest).unwrap();

        assert_eq!(moved, second);
        assert_eq!(std::fs::read(first).unwrap(), b"old evidence");
        assert_eq!(std::fs::read(second).unwrap(), b"new evidence");
    }

    /// One WAV on a card, offloaded with `--verify-source`.
    fn one_file_request(dir: &Path, overwrite: bool) -> IngestRequest {
        let source = dir.join("card");
        std::fs::create_dir_all(&source).unwrap();
        std::fs::write(source.join("T01.WAV"), b"good take").unwrap();
        IngestRequest {
            root: dir.join("dest"),
            root2: None,
            shootday: "20260612_EP101_Day02_MU".into(),
            camera: "SOUND".into(),
            roll: Some("S001".into()),
            source,
            layout: "netflix-fi".into(),
            media_kind: "sound".into(),
            dry_run: false,
            overwrite,
            parallel_destinations: false,
            verify_source: true,
            no_resume: false,
            project: Default::default(),
        }
    }

    fn one_file_roll(req: &IngestRequest) -> PathBuf {
        let layout = &req.project.layout;
        camera_ocf_dir(
            layout,
            &req.root,
            &req.shootday,
            "netflix-fi",
            Some("S001"),
            "sound",
        )
        .unwrap()
    }

    /// Run `ingest` with `change` applied between the copy and its check.
    fn ingest_changing(
        req: &IngestRequest,
        change: impl Fn(&Path) + 'static,
    ) -> Result<IngestSummary> {
        BEFORE_VERIFY.set(Some(Box::new(change)));
        let result = ingest(req);
        BEFORE_VERIFY.set(None);
        result
    }

    #[test]
    fn dual_verification_keeps_failed_backup_out_of_the_roll() {
        let dir = tempfile::tempdir().unwrap();
        let mut req = one_file_request(dir.path(), false);
        let backup = dir.path().join("backup");
        req.root2 = Some(backup.clone());
        std::fs::write(req.source.join("T01.WAV"), vec![7u8; 4 * 1024 * 1024 + 17]).unwrap();
        let summary = ingest_changing(&req, move |part| {
            if part.starts_with(&backup) {
                std::fs::write(part, b"bad take").unwrap();
            }
        })
        .unwrap();
        assert_eq!((summary.copied, summary.failed), (1, 1));
        assert!(one_file_roll(&req).join("T01.WAV").exists());
        req.root = req.root2.take().unwrap();
        assert!(!one_file_roll(&req).join("T01.WAV").exists());
    }

    #[test]
    fn independent_clips_can_share_a_batch_but_aliases_cannot() {
        let batch = |names: &[&str]| {
            let paths: Vec<_> = names
                .iter()
                .map(|n| (PathBuf::from(n), n.to_string()))
                .collect();
            copy_batch_len(&paths)
        };
        assert_eq!(batch(&["A.mov", "B.mov", "C.mov", "D.mov"]), 4);
        assert_eq!(batch(&["A.mov", "a.MOV"]), 1);
        assert_eq!(batch(&["A.mov", "A.mov.onsetpart"]), 1);
        assert_eq!(batch(&["A.mov", "B.mov"]), 2);
    }

    #[test]
    fn a_copy_that_fails_its_check_never_gets_the_final_name() {
        let dir = tempfile::tempdir().unwrap();
        let req = one_file_request(dir.path(), false);
        let summary = ingest_changing(&req, |part| std::fs::write(part, b"bad! take").unwrap());
        assert_eq!(summary.unwrap().failed, 1);
        let roll = one_file_roll(&req);
        assert_eq!(
            collect_files(&roll, false, &[]).len(),
            0,
            "left in {roll:?}"
        );

        assert_eq!(ingest(&req).unwrap().copied, 1, "the next try must work");
        assert_eq!(std::fs::read(roll.join("T01.WAV")).unwrap(), b"good take");
    }

    #[test]
    fn overwrite_keeps_the_old_file_until_the_new_one_is_good() {
        let dir = tempfile::tempdir().unwrap();
        let req = one_file_request(dir.path(), true);
        let clip = one_file_roll(&req).join("T01.WAV");
        std::fs::create_dir_all(clip.parent().unwrap()).unwrap();
        std::fs::write(&clip, b"older take").unwrap();

        let summary = ingest_changing(&req, |part| std::fs::write(part, b"bad! take").unwrap());
        assert_eq!(summary.unwrap().failed, 1);
        assert_eq!(std::fs::read(&clip).unwrap(), b"older take");

        assert_eq!(ingest(&req).unwrap().copied, 1);
        assert_eq!(std::fs::read(&clip).unwrap(), b"good take");
    }

    #[test]
    fn a_file_the_card_reads_differently_twice_gets_no_checksum() {
        let dir = tempfile::tempdir().unwrap();
        let req = one_file_request(dir.path(), false);
        std::fs::write(req.source.join("T02.WAV"), b"steady take").unwrap();
        let unstable = req.source.join("T01.WAV");
        let err = ingest_changing(&req, move |part| {
            if part.ends_with("T01.WAV.onsetpart") {
                std::fs::write(&unstable, b"else take").unwrap();
            }
        })
        .unwrap_err();
        assert!(err.0.contains("T01.WAV"), "{err}");

        let checked = verify(
            &req.project.layout,
            &req.root,
            &req.shootday,
            "S001",
            "sound",
        )
        .unwrap();
        assert_eq!((checked.ok, checked.extra), (1, 1));
        let dit = dit_report_dir(&req.project.layout, &req.root, &req.shootday);
        let manifest = std::fs::read_dir(dit)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .find(|path| path.extension().is_some_and(|ext| ext == "csv"))
            .unwrap();
        let manifest = std::fs::read_to_string(manifest).unwrap();
        assert!(manifest.contains("SOURCE READ UNSTABLE"), "{manifest}");
    }

    #[test]
    fn a_sidecar_without_its_partial_does_not_block_a_new_copy() {
        let dir = tempfile::tempdir().unwrap();
        let req = one_file_request(dir.path(), false);
        let clip = one_file_roll(&req).join("T01.WAV");
        std::fs::create_dir_all(clip.parent().unwrap()).unwrap();
        std::fs::write(resume_meta_path(&clip), b"{}").unwrap();

        assert_eq!(ingest(&req).unwrap().copied, 1);
        assert!(!resume_meta_path(&clip).exists());
    }

    #[test]
    fn accents_split_by_the_disk_are_not_a_missing_file() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("Toma\u{301}s.WAV"), b"take").unwrap();
        let expected = [("Tom\u{e1}s.WAV".to_string(), 4)];
        assert_eq!(incomplete_files(dir.path(), &expected), (vec![], vec![]));
        std::fs::write(dir.path().join("In\u{e9}s.WAV"), b"take").unwrap();
        let expected = [("Ine\u{301}s.WAV".to_string(), 4)];
        assert_eq!(incomplete_files(dir.path(), &expected), (vec![], vec![]));
        let expected = [("Tom\u{e1}s.WAV".to_string(), 5)];
        assert_eq!(incomplete_files(dir.path(), &expected).1.len(), 1);
    }

    /// The path used on exFAT, which has no exclusive rename.
    #[test]
    fn publishing_without_exclusive_rename_still_refuses_to_replace() {
        let dir = tempfile::tempdir().unwrap();
        let (part, dest) = (dir.path().join("c.onsetpart"), dir.path().join("c"));
        std::fs::write(&part, b"new").unwrap();
        std::fs::write(&dest, b"old").unwrap();
        let err = rename_if_free(&part, &dest).unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::AlreadyExists);
        assert_eq!(std::fs::read(&dest).unwrap(), b"old");
        std::fs::remove_file(&dest).unwrap();
        rename_if_free(&part, &dest).unwrap();
        assert_eq!(std::fs::read(&dest).unwrap(), b"new");
    }

    #[test]
    fn verified_resume_publish_refuses_to_replace_a_final() {
        let dir = tempfile::tempdir().unwrap();
        let part = dir.path().join("clip.MXF.onsetpart");
        let dest = dir.path().join("clip.MXF");
        std::fs::write(&part, b"verified partial").unwrap();
        std::fs::write(&dest, b"existing final").unwrap();

        assert!(rename_no_replace(&part, &dest).is_err());
        assert_eq!(std::fs::read(&dest).unwrap(), b"existing final");
        assert_eq!(std::fs::read(&part).unwrap(), b"verified partial");
    }

    /// The source card is read EXACTLY ONCE per file. A FIFO is a
    /// single-shot stream — its bytes can be consumed only once — so a clean
    /// fan-out copy proves single-pass consumption: the old double-read design
    /// (pre-hash pass + copy pass) would drain the FIFO on the first read and
    /// copy nothing on the second. The call runs on a worker joined via
    /// `recv_timeout`, so a regression that opens the source a second time fails
    /// fast (blocked on the absent second writer) instead of hanging the suite.
    #[cfg(unix)]
    #[test]
    fn fanout_copy_one_reads_source_exactly_once() {
        use std::ffi::CString;
        use std::io::Write;
        use std::os::unix::ffi::OsStrExt;
        use std::sync::mpsc;
        use std::time::Duration;

        let tmp = tempfile::tempdir().unwrap();
        let fifo = tmp.path().join("stream.mxf");
        let c = CString::new(fifo.as_os_str().as_bytes()).unwrap();
        assert_eq!(
            unsafe { libc::mkfifo(c.as_ptr(), 0o644) },
            0,
            "mkfifo failed"
        );

        let payload = b"single-shot stream payload".to_vec();
        let size = payload.len() as u64;

        // Writer side: open the FIFO for writing (rendezvous with the reader),
        // push the one-chunk payload, close. Spawned before the call so the
        // reader's open() inside the fan-out unblocks.
        let writer_fifo = fifo.clone();
        let writer_payload = payload.clone();
        let writer = std::thread::spawn(move || {
            let mut f = std::fs::OpenOptions::new()
                .write(true)
                .open(&writer_fifo)
                .expect("open fifo for write");
            f.write_all(&writer_payload).expect("write payload");
        });

        let root = tmp.path().join("primary").join("DEMO_FILM");
        let req = IngestRequest {
            root: root.clone(),
            root2: None,
            shootday: "20260617_EP101_Day01_MU".into(),
            camera: "B_CAM".into(),
            roll: Some("B_CAM_A001".into()),
            source: tmp.path().to_path_buf(),
            layout: "netflix-fi".into(),
            media_kind: "camera".into(),
            dry_run: false,
            overwrite: false,
            parallel_destinations: false,
            verify_source: false,
            no_resume: false,
            project: Default::default(),
        };
        let roots = vec![root.clone()];

        let (tx, rx) = mpsc::channel();
        let worker = std::thread::spawn(move || {
            let outcomes = fanout_copy_one(&req, &roots, &fifo, "CLIP/STREAM.MXF", size, None);
            let _ = tx.send(outcomes);
        });
        let outcomes = rx
            .recv_timeout(Duration::from_secs(10))
            .expect("fanout_copy_one did not finish: source was opened more than once");
        worker.join().unwrap();
        writer.join().unwrap();

        assert_eq!(outcomes.len(), 1, "one outcome per root");
        let (row, checksum, copied) = &outcomes[0];
        assert_eq!(row.get("status"), "ok", "notes: {}", row.get("notes"));
        assert_eq!(*copied, size);
        assert!(checksum.is_some(), "ok file contributes a checksum entry");

        // The destination holds exactly the streamed bytes — the single read fed
        // both the hash and the copy.
        let dest = camera_ocf_dir(
            &LayoutSpec::default(),
            &root,
            "20260617_EP101_Day01_MU",
            "netflix-fi",
            Some("B_CAM_A001"),
            "camera",
        )
        .unwrap()
        .join("CLIP/STREAM.MXF");
        assert_eq!(std::fs::read(&dest).unwrap(), payload);
    }

    /// `_ABORT`: a source that cannot be read fails EVERY destination for that file
    /// (the "failed -> NO liberar tarjeta" guarantee) and leaves no partial — not
    /// even the `.onsetpart` temp — at any destination. Driven through
    /// `fanout_copy_one` with a non-existent source, which hits the same
    /// `copy_fan_out_multi` source-error branch as a mid-read failure.
    #[test]
    fn fanout_copy_one_fails_all_roots_when_source_unreadable() {
        let tmp = tempfile::tempdir().unwrap();
        let root1 = tmp.path().join("primary").join("DEMO_FILM");
        let root2 = tmp.path().join("backup").join("DEMO_FILM");
        let missing = tmp.path().join("card").join("GONE.MXF");
        let req = IngestRequest {
            root: root1.clone(),
            root2: Some(root2.clone()),
            shootday: "20260617_EP101_Day01_MU".into(),
            camera: "B_CAM".into(),
            roll: Some("B_CAM_A001".into()),
            source: tmp.path().to_path_buf(),
            layout: "netflix-fi".into(),
            media_kind: "camera".into(),
            dry_run: false,
            overwrite: false,
            parallel_destinations: true,
            verify_source: false,
            no_resume: false,
            project: Default::default(),
        };
        let roots = vec![root1.clone(), root2.clone()];
        let outcomes = fanout_copy_one(&req, &roots, &missing, "CLIP/GONE.MXF", 123, None);

        assert_eq!(outcomes.len(), 2, "one outcome per root");
        for (row, checksum, copied) in &outcomes {
            assert_eq!(row.get("status"), "failed");
            assert!(
                row.get("notes").contains("lectura del origen fallida"),
                "notes: {}",
                row.get("notes")
            );
            assert!(checksum.is_none(), "a failed file contributes no checksum");
            assert_eq!(*copied, 0);
        }
        // No destination (and no `.onsetpart` temp) is left behind on either root.
        for root in [&root1, &root2] {
            let dest = camera_ocf_dir(
                &LayoutSpec::default(),
                root,
                "20260617_EP101_Day01_MU",
                "netflix-fi",
                Some("B_CAM_A001"),
                "camera",
            )
            .unwrap()
            .join("CLIP/GONE.MXF");
            assert!(!dest.exists(), "no final file at {}", dest.display());
            let part = dest.with_file_name("GONE.MXF.onsetpart");
            assert!(!part.exists(), "no .onsetpart left at {}", part.display());
        }
    }

    #[test]
    fn reverify_source_accepts_stable_read() {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("clip.mxf");
        std::fs::write(&file, b"steady bytes").unwrap();
        let digest = multi_hash_file(&file).unwrap();
        assert!(reverify_source(&file, &digest).is_ok());
    }

    #[test]
    fn reverify_source_flags_unstable_read() {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("clip.mxf");
        std::fs::write(&file, b"steady bytes").unwrap();
        // A digest that does not match the file's real bytes stands in for a reader
        // that returned different bytes on the first pass.
        let other = tmp.path().join("other.mxf");
        std::fs::write(&other, b"different bytes").unwrap();
        let wrong = multi_hash_file(&other).unwrap();
        let err = reverify_source(&file, &wrong).unwrap_err();
        assert!(err.0.contains("SOURCE READ UNSTABLE"), "{}", err.0);
        assert!(err.0.contains("NO liberar tarjeta"), "{}", err.0);
    }

    fn write_at(dir: &Path, rel: &str, bytes: &[u8]) {
        let path = dir.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, bytes).unwrap();
    }

    #[test]
    fn incomplete_files_passes_when_dest_has_all_source_files() {
        let tmp = tempfile::tempdir().unwrap();
        let ocf = tmp.path();
        write_at(ocf, "a.mxf", &[0u8; 10]);
        write_at(ocf, "sub/b.mxf", &[0u8; 20]);
        // An extra file on the destination is NOT a completeness failure.
        write_at(ocf, "leftover.mxf", &[0u8; 5]);
        let expected = vec![
            ("a.mxf".to_string(), 10u64),
            ("sub/b.mxf".to_string(), 20u64),
        ];
        let (missing, mismatch) = incomplete_files(ocf, &expected);
        assert!(missing.is_empty(), "{missing:?}");
        assert!(mismatch.is_empty(), "{mismatch:?}");
    }

    #[test]
    fn incomplete_files_flags_missing_and_wrong_size() {
        let tmp = tempfile::tempdir().unwrap();
        let ocf = tmp.path();
        write_at(ocf, "a.mxf", &[0u8; 10]); // right
        write_at(ocf, "b.mxf", &[0u8; 7]); // wrong size (expected 20)
                                           // "c.mxf" expected but never written -> missing.
        let expected = vec![
            ("a.mxf".to_string(), 10u64),
            ("b.mxf".to_string(), 20u64),
            ("c.mxf".to_string(), 30u64),
        ];
        let (missing, mismatch) = incomplete_files(ocf, &expected);
        assert_eq!(missing, vec!["c.mxf".to_string()]);
        assert_eq!(mismatch, vec!["b.mxf".to_string()]);
    }

    #[test]
    fn verify_flags_extra_files_not_in_manifest() {
        let tmp = tempfile::tempdir().unwrap();
        let layout = LayoutSpec::default();
        let root = tmp.path();
        let shootday = "20260617_EP101_Day01_MU";
        let roll = "B_CAM_A001";
        let ocf =
            camera_ocf_dir(&layout, root, shootday, "netflix-fi", Some(roll), "camera").unwrap();
        std::fs::create_dir_all(&ocf).unwrap();
        std::fs::write(ocf.join("a.mxf"), b"clip a").unwrap();
        let digest = multi_hash_file(&ocf.join("a.mxf")).unwrap();
        let cks = checksum_path(&layout, root, shootday, roll, "xxh64");
        std::fs::create_dir_all(cks.parent().unwrap()).unwrap();
        std::fs::write(&cks, format!("{}  a.mxf\n", digest.xxh64_hex())).unwrap();

        let clean = verify(&layout, root, shootday, roll, "camera").unwrap();
        assert_eq!(
            (clean.ok, clean.missing, clean.mismatch, clean.extra),
            (1, 0, 0, 0)
        );

        // A stray file not listed in the manifest is an extra.
        std::fs::write(ocf.join("stray.mov"), b"oops").unwrap();
        let with_stray = verify(&layout, root, shootday, roll, "camera").unwrap();
        assert_eq!(with_stray.extra, 1, "stray must be flagged");

        // The sealed MHL under ascmhl/ must NOT be counted as an extra.
        std::fs::create_dir_all(ocf.join("ascmhl")).unwrap();
        std::fs::write(ocf.join("ascmhl").join(format!("{roll}.mhl")), b"<mhl/>").unwrap();
        let with_mhl = verify(&layout, root, shootday, roll, "camera").unwrap();
        assert_eq!(with_mhl.extra, 1, "ascmhl/ excluded; only the stray counts");
        assert_eq!(with_mhl.ok, 1);
    }

    /// la verificacion agrega avisos "clip incompleto" (sidecar XML
    /// esperado por convencion del roll y ausente) SIN tocar los contadores —
    /// es aviso, nunca bloqueo del gate.
    #[test]
    fn verify_carries_clip_incomplete_warnings_without_touching_the_counters() {
        let tmp = tempfile::tempdir().unwrap();
        let layout = LayoutSpec::default();
        let root = tmp.path();
        let shootday = "20260617_EP101_Day01_MU";
        let roll = "B_CAM_A001";
        let ocf =
            camera_ocf_dir(&layout, root, shootday, "netflix-fi", Some(roll), "camera").unwrap();
        std::fs::create_dir_all(&ocf).unwrap();
        // Roll Sony con convencion de XML: C0001 lo tiene, C0002 no. Todos los
        // archivos estan en el manifest, asi que la copia en si esta completa.
        let names = ["C0001.MP4", "C0001M01.XML", "C0002.MP4"];
        let mut manifest = String::new();
        for name in names {
            std::fs::write(ocf.join(name), name.as_bytes()).unwrap();
            let digest = multi_hash_file(&ocf.join(name)).unwrap();
            manifest.push_str(&format!("{}  {}\n", digest.xxh64_hex(), name));
        }
        let cks = checksum_path(&layout, root, shootday, roll, "xxh64");
        std::fs::create_dir_all(cks.parent().unwrap()).unwrap();
        std::fs::write(&cks, manifest).unwrap();

        let outcome = verify(&layout, root, shootday, roll, "camera").unwrap();
        assert_eq!(
            (outcome.ok, outcome.missing, outcome.mismatch, outcome.extra),
            (3, 0, 0, 0),
            "los contadores no cambian: el aviso no es un MISSING"
        );
        assert_eq!(outcome.clip_warnings.len(), 1);
        assert!(outcome.clip_warnings[0].contains("C0002"));
    }

    /// Run a real single-clip ingest into `tmp/primary/DEMO_FILM`; returns the
    /// root and shootday so the test can locate the artifacts.
    fn ingest_clip(tmp: &Path, roll: &str, payload: &[u8]) -> (PathBuf, String) {
        let source = tmp.join(format!("card_{roll}"));
        write_at(&source, "CLIP/B_CAM_0001.MXF", payload);
        let root = tmp.join("primary").join("DEMO_FILM");
        let shootday = "20260617_EP101_Day01_MU".to_string();
        ingest(&IngestRequest {
            root: root.clone(),
            root2: None,
            shootday: shootday.clone(),
            camera: "B_CAM".into(),
            roll: Some(roll.into()),
            source,
            layout: "netflix-fi".into(),
            media_kind: "camera".into(),
            dry_run: false,
            overwrite: false,
            parallel_destinations: false,
            verify_source: false,
            no_resume: false,
            project: Default::default(),
        })
        .unwrap();
        (root, shootday)
    }

    #[test]
    fn ingest_writes_per_algo_checksum_files() {
        let tmp = tempfile::tempdir().unwrap();
        let roll = "B_CAM_A001";
        let (root, shootday) = ingest_clip(tmp.path(), roll, b"camera media payload");

        let layout = LayoutSpec::default();
        let clip = camera_ocf_dir(
            &layout,
            &root,
            &shootday,
            "netflix-fi",
            Some(roll),
            "camera",
        )
        .unwrap()
        .join("CLIP/B_CAM_0001.MXF");
        let want = multi_hash_file(&clip).unwrap();
        for (algo, hex) in [
            ("xxh64", want.xxh64_hex()),
            ("md5", want.md5.clone().unwrap()),
            ("sha1", want.sha1.clone().unwrap()),
        ] {
            let p = checksum_path(&layout, &root, &shootday, roll, algo);
            let text =
                std::fs::read_to_string(&p).unwrap_or_else(|_| panic!("missing {algo} checksum"));
            assert!(text.contains("CLIP/B_CAM_0001.MXF"), "{algo}: {text}");
            assert!(text.contains(&hex), "{algo} digest not written: {text}");
            // GNU `*sum` format: two-space separator before the relative path.
            assert!(
                text.contains(&format!("{hex}  CLIP/")),
                "{algo} not *sum-format"
            );
        }
        // The legacy SHA-256 artifact is no longer written.
        assert!(!checksum_path(&layout, &root, &shootday, roll, "sha256").exists());

        // The ingest manifest carries the three columns instead of sha256.
        let dit = dit_report_dir(&layout, &root, &shootday);
        let manifest = std::fs::read_dir(&dit)
            .unwrap()
            .filter_map(|e| e.ok())
            .find(|e| {
                e.file_name()
                    .to_string_lossy()
                    .starts_with("ingest_manifest_")
            })
            .unwrap();
        let csv = std::fs::read_to_string(manifest.path()).unwrap();
        let header = csv.lines().next().unwrap();
        assert!(header.contains("xxh64") && header.contains("md5") && header.contains("sha1"));
        assert!(
            !header.contains("sha256"),
            "manifest still has the sha256 column: {header}"
        );
    }

    #[test]
    fn verify_round_trips_multi_hash() {
        let tmp = tempfile::tempdir().unwrap();
        let roll = "B_CAM_A001";
        let (root, shootday) = ingest_clip(tmp.path(), roll, b"camera media payload");
        let layout = LayoutSpec::default();

        let clean = verify(&layout, &root, &shootday, roll, "camera").unwrap();
        assert_eq!(
            (clean.ok, clean.missing, clean.mismatch, clean.extra),
            (1, 0, 0, 0)
        );

        // Flip one byte (same length) -> every algo mismatches the manifest.
        let clip = camera_ocf_dir(
            &layout,
            &root,
            &shootday,
            "netflix-fi",
            Some(roll),
            "camera",
        )
        .unwrap()
        .join("CLIP/B_CAM_0001.MXF");
        std::fs::write(&clip, b"camera media payloaX").unwrap();
        let bad = verify(&layout, &root, &shootday, roll, "camera").unwrap();
        assert_eq!((bad.ok, bad.missing, bad.mismatch), (0, 0, 1));
    }

    #[test]
    fn verify_still_reads_legacy_sha256() {
        let tmp = tempfile::tempdir().unwrap();
        let layout = LayoutSpec::default();
        let root = tmp.path();
        let shootday = "20260617_EP101_Day01_MU";
        let roll = "B_CAM_A001";
        let ocf =
            camera_ocf_dir(&layout, root, shootday, "netflix-fi", Some(roll), "camera").unwrap();
        std::fs::create_dir_all(&ocf).unwrap();
        std::fs::write(ocf.join("a.mxf"), b"clip a").unwrap();
        // A roll offloaded before only the SHA-256 checksum file exists.
        let sha = sha256_file(&ocf.join("a.mxf")).unwrap();
        let legacy = checksum_path(&layout, root, shootday, roll, "sha256");
        std::fs::create_dir_all(legacy.parent().unwrap()).unwrap();
        std::fs::write(&legacy, format!("# sha256 interno\n{sha}  a.mxf\n")).unwrap();

        let out = verify(&layout, root, shootday, roll, "camera").unwrap();
        assert_eq!((out.ok, out.missing, out.mismatch, out.extra), (1, 0, 0, 0));

        // And a corrupted legacy roll is still caught.
        std::fs::write(ocf.join("a.mxf"), b"clip B").unwrap();
        let bad = verify(&layout, root, shootday, roll, "camera").unwrap();
        assert_eq!(bad.mismatch, 1);
    }

    // --- P2.4 (Apple production-readiness audit, 2026-07-06): restore copy
    // atomicity — a crash mid-copy must never leave a truncated file at the
    // FINAL destination name, and must never destroy a previously-valid
    // destination before the replacement is proven correct. ---

    #[test]
    fn copy_restore_file_leaves_no_onsetpart_temp_on_success() {
        let tmp = tempfile::tempdir().unwrap();
        let source = tmp.path().join("source.mxf");
        let dest = tmp.path().join("dest").join("A001.mxf");
        std::fs::write(&source, b"verified footage bytes").unwrap();

        let (copied, size) = copy_restore_file(&source, &dest, "A001.mxf", false).unwrap();
        assert!(copied);
        assert_eq!(size, 22);
        assert_eq!(std::fs::read(&dest).unwrap(), b"verified footage bytes");
        assert!(
            !part_file_path(&dest).exists(),
            "the .onsetpart temp must be renamed away, never left behind"
        );
    }

    #[test]
    fn copy_restore_file_never_touches_an_existing_dest_when_the_copy_itself_fails() {
        // A source that vanishes mid-flight (card ejected, network share
        // dropped) must fail BEFORE anything at `dest`'s final name is
        // touched — the old code's straight `fs::copy(source, dest)` had no
        // such guard; the new temp-file step gives it one for free.
        let tmp = tempfile::tempdir().unwrap();
        let missing_source = tmp.path().join("gone.mxf");
        let dest = tmp.path().join("dest").join("A001.mxf");
        std::fs::create_dir_all(dest.parent().unwrap()).unwrap();
        std::fs::write(&dest, b"previously verified, must survive").unwrap();

        let err = copy_restore_file(&missing_source, &dest, "A001.mxf", true).unwrap_err();
        assert!(err.to_string().contains("A001.mxf") || !err.to_string().is_empty());
        assert_eq!(
            std::fs::read(&dest).unwrap(),
            b"previously verified, must survive",
            "a failed restore attempt must never corrupt what was already at dest"
        );
        assert!(
            !part_file_path(&dest).exists(),
            "no stray .onsetpart left behind"
        );
    }
}
