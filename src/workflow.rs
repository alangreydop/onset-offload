//! Repeatable DIT workflow runner. Orchestrates
//! newday, verified copy, ASC MHL, camera report, proxies, and per-card
//! workflow logs with the Card Release Gate.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path, PathBuf};

use serde_json::{json, Value};

use crate::common::{collect_files_strict, now_iso_seconds_tz, portable_name, LinkPolicy};
use crate::project::{LayoutSpec, Project, RollGrammar};
use crate::{ascmhl, offload, proxy, report, sync};

pub const MEDIA_KINDS: [&str; 2] = ["camera", "sound"];

const CARD_RELEASE_GATE_ITEMS: [(&str, &str, &str); 19] = [
    (
        "Shootday name confirmed",
        "Shootday matches approved project naming",
        "DIT / Post",
    ),
    ("Camera ID confirmed", "Camera report / call sheet", "DIT"),
    (
        "Roll name unique",
        "Next-roll allocation or approved manual roll",
        "DIT",
    ),
    (
        "Media copied to primary",
        "Copy log / command output",
        "DIT",
    ),
    ("Media copied to backup", "Copy log / command output", "DIT"),
    (
        "Primary checksum verify OK",
        "MHL/ASC MHL/manifest verify output",
        "DIT",
    ),
    (
        "Backup checksum verify OK",
        "MHL/ASC MHL/manifest verify output",
        "DIT",
    ),
    (
        "MHL/ASC MHL present where required",
        "<roll>.mhl or ascmhl/<roll>.mhl",
        "DIT",
    ),
    (
        "Manifest has no trial/placeholder hashes",
        "MHL inspection",
        "DIT",
    ),
    (
        "Source filenames unchanged",
        "Manifest + folder inspection",
        "DIT",
    ),
    (
        "Native source structure preserved",
        "Folder inspection",
        "DIT",
    ),
    (
        "Sound copied and logged",
        "Sound roll log / manifest",
        "Sound / DIT",
    ),
    ("Camera report generated", "Camera report (HTML/PDF)", "DIT"),
    (
        "Resolve metadata generated",
        "CSV/ALE/alias map",
        "DIT / Editorial",
    ),
    (
        "Proxies generated outside OCF if required",
        "Proxy manifest",
        "DIT",
    ),
    (
        "Sensitive material reviewed",
        "Sensitive log or explicit none",
        "Producer / DIT",
    ),
    (
        "Access/security exception reviewed",
        "Notes / approval",
        "Post",
    ),
    ("Workflow log written", "workflow_log.md", "DIT"),
    (
        "Card release authorized",
        "Name, time, signature/approval",
        "DIT + Post",
    ),
];

const CARD_RELEASE_HARD_FAILS: [&str; 6] = [
    "Any copy mismatch, missing file, or failed MHL/manifest verification.",
    "MHL contains trial/placeholder hashes in a production package.",
    "Original media was renamed, moved, transcoded, or modified after manifest creation.",
    "Roll name is reused for a different offload event.",
    "Sensitive material was found but not isolated or approved.",
    "Only one verified destination exists and production policy requires two.",
];

#[derive(Debug)]
pub struct WorkflowError(pub String);

impl std::fmt::Display for WorkflowError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}

impl std::error::Error for WorkflowError {}

impl From<std::io::Error> for WorkflowError {
    fn from(err: std::io::Error) -> Self {
        WorkflowError(err.to_string())
    }
}

impl From<String> for WorkflowError {
    fn from(err: String) -> Self {
        WorkflowError(err)
    }
}

type Result<T> = std::result::Result<T, WorkflowError>;

pub fn shootday_slug(date: &str, episode_block: &str, day: &str, unit: &str) -> Result<String> {
    let parsed = chrono::NaiveDate::parse_from_str(date, "%Y-%m-%d")
        .map_err(|_| WorkflowError("--date debe ser YYYY-MM-DD".into()))?;
    for (field, value) in [
        ("--episode-block", episode_block),
        ("--day", day),
        ("--unit", unit),
    ] {
        if !crate::common::stays_in_folder(value) {
            return Err(crate::common::bad_folder_name(field, value).into());
        }
    }
    Ok(format!(
        "{}_{}_{}_{}",
        parsed.format("%Y%m%d"),
        episode_block,
        day,
        unit
    ))
}

pub fn report_dir(
    layout: &LayoutSpec,
    root: &Path,
    shootday: &str,
    camera: &str,
    roll: &str,
    media_kind: &str,
) -> PathBuf {
    let owner = if media_kind == "sound" {
        "Sound"
    } else {
        camera
    };
    layout.reports(root, shootday).join(owner).join(roll)
}

pub fn production_roll_dir(
    layout: &LayoutSpec,
    root: &Path,
    shootday: &str,
    roll: &str,
    media_kind: &str,
) -> PathBuf {
    layout
        .production(root, shootday)
        .join(layout.media_subdir(media_kind))
        .join(roll)
}

/// Derive the camera from a standard camera-roll directory name, e.g.
/// `B_CAM_A001` -> `B_CAM`. Returns `None` for any name that is not
/// `<camera>_A<NNN>` so non-roll folders (hand-copied iPhone takes, notes) are
/// skipped instead of being guessed into a camera/roll.
pub fn camera_from_roll(grammar: &RollGrammar, roll: &str) -> Option<String> {
    let (camera, number) = roll.rsplit_once(grammar.camera_infix.as_str())?;
    if !camera.is_empty()
        && number.len() == grammar.digits
        && number.chars().all(|c| c.is_ascii_digit())
    {
        Some(camera.to_string())
    } else {
        None
    }
}

/// List the standard camera rolls already copied to a root for a shootday as
/// `(camera, roll)` pairs, sorted by roll. Used by the day-level proxy action so
/// it never depends on a resolved `roll` in the app config.
pub fn day_camera_rolls(
    layout: &LayoutSpec,
    grammar: &RollGrammar,
    root: &Path,
    shootday: &str,
) -> Vec<(String, String)> {
    let camera_media = layout
        .production(root, shootday)
        .join(&layout.camera_media_dir);
    let Ok(children) = std::fs::read_dir(&camera_media) else {
        return Vec::new();
    };
    let mut rolls: Vec<(String, String)> = children
        .flatten()
        .filter(|entry| entry.path().is_dir())
        .filter_map(|entry| {
            let roll = entry.file_name().to_string_lossy().to_string();
            camera_from_roll(grammar, &roll).map(|camera| (camera, roll))
        })
        .collect();
    rolls.sort();
    rolls
}

pub fn roll_prefix(grammar: &RollGrammar, camera: &str, media_kind: &str) -> String {
    if media_kind == "sound" {
        grammar.sound_prefix.clone()
    } else {
        format!("{camera}{}", grammar.camera_infix)
    }
}

pub fn roll_number(
    grammar: &RollGrammar,
    camera: &str,
    name: &str,
    media_kind: &str,
) -> Option<u32> {
    let prefix = roll_prefix(grammar, camera, media_kind);
    let rest = name.strip_prefix(&prefix)?;
    if rest.len() == grammar.digits && rest.chars().all(|c| c.is_ascii_digit()) {
        rest.parse().ok()
    } else {
        None
    }
}

fn used_roll_numbers(
    layout: &LayoutSpec,
    grammar: &RollGrammar,
    root: &Path,
    shootday: &str,
    camera: &str,
    media_kind: &str,
) -> BTreeSet<u32> {
    let owner = if media_kind == "sound" {
        "Sound"
    } else {
        camera
    };
    let candidates = [
        layout.reports(root, shootday).join(owner),
        layout
            .production(root, shootday)
            .join(layout.media_subdir(media_kind)),
    ];
    let mut numbers = BTreeSet::new();
    for directory in candidates {
        let Ok(children) = std::fs::read_dir(&directory) else {
            continue;
        };
        for child in children.flatten() {
            let name = child.file_name().to_string_lossy().to_string();
            if let Some(number) = roll_number(grammar, camera, &name, media_kind) {
                numbers.insert(number);
            }
        }
    }
    numbers
}

pub fn next_roll(
    layout: &LayoutSpec,
    grammar: &RollGrammar,
    root: &Path,
    shootday: &str,
    camera: &str,
    extra_roots: &[PathBuf],
    media_kind: &str,
) -> String {
    let mut used = used_roll_numbers(layout, grammar, root, shootday, camera, media_kind);
    for extra in extra_roots {
        used.extend(used_roll_numbers(
            layout, grammar, extra, shootday, camera, media_kind,
        ));
    }
    let number = used.iter().max().copied().unwrap_or(0) + 1;
    format!(
        "{}{:0width$}",
        roll_prefix(grammar, camera, media_kind),
        number,
        width = grammar.digits
    )
}

#[allow(clippy::too_many_arguments)]
pub fn resolve_roll(
    layout: &LayoutSpec,
    grammar: &RollGrammar,
    roll: &str,
    root: &Path,
    root2: Option<&Path>,
    shootday: &str,
    camera: &str,
    media_kind: &str,
) -> String {
    if roll.eq_ignore_ascii_case("auto") {
        let extra: Vec<PathBuf> = root2.map(|r| vec![r.to_path_buf()]).unwrap_or_default();
        next_roll(layout, grammar, root, shootday, camera, &extra, media_kind)
    } else {
        roll.to_string()
    }
}

// ---------- doctor ----------

pub fn doctor(
    root: Option<&str>,
    root2: Option<&str>,
    source: Option<&str>,
) -> Vec<(String, String)> {
    // B17 (auditoría 2026-07-09): resolver como resuelve el MOTOR —
    // ONSET_HELPERS_DIR / Helpers junto al exe / PATH — no solo PATH. Con
    // `which` a secas, un paquete self-contained con ffmpeg EMBEBIDO seguía
    // diciendo "missing" en una máquina limpia y ensure_doctor_ok abortaba
    // el card-intake entero.
    let tool = |name: &str| {
        crate::probe::resolve_tool(name)
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_else(|| "missing".to_string())
    };
    let mut checks = vec![
        ("ffprobe".to_string(), tool("ffprobe")),
        ("ffmpeg".to_string(), tool("ffmpeg")),
        // No Chrome check: PDF reports are now rendered natively (no browser),
        //
    ];
    let check_root = |path: &str| {
        let candidate = Path::new(path);
        if candidate.exists() {
            return format!("ok: {path}");
        }
        let parent = candidate
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("/"));
        if parent.is_dir() {
            format!("creatable: {path}")
        } else {
            format!("missing: {path}")
        }
    };
    if let Some(root) = root {
        checks.push(("root".to_string(), check_root(root)));
    }
    if let Some(root2) = root2 {
        checks.push(("root2".to_string(), check_root(root2)));
    }
    if let Some(source) = source {
        let state = if Path::new(source).exists() {
            format!("ok: {source}")
        } else {
            format!("missing: {source}")
        };
        checks.push(("source".to_string(), state));
    }
    checks
}

fn ensure_doctor_ok(root: Option<&str>, root2: Option<&str>, source: Option<&str>) -> Result<()> {
    let failed: Vec<String> = doctor(root, root2, source)
        .into_iter()
        .filter(|(_, state)| state == "missing" || state.starts_with("missing:"))
        .map(|(label, state)| format!("{label}: {state}"))
        .collect();
    if failed.is_empty() {
        Ok(())
    } else {
        Err(WorkflowError(format!(
            "doctor failed:\n{}",
            failed.join("\n")
        )))
    }
}

// ---------- plan ----------

/// Writability via access(2) W_OK. Permission bits
/// alone miss mount-level read-only (e.g. a dirty exFAT disk that macOS
/// mounted read-only), which is exactly the field case the plan must flag.
#[cfg(unix)]
pub fn dir_writable(path: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt;
    let Ok(cstr) = std::ffi::CString::new(path.as_os_str().as_bytes()) else {
        return false;
    };
    unsafe { libc::access(cstr.as_ptr(), libc::W_OK) == 0 }
}

#[cfg(not(unix))]
pub fn dir_writable(path: &Path) -> bool {
    std::fs::metadata(path)
        .map(|m| !m.permissions().readonly())
        .unwrap_or(false)
}

/// Free bytes on the filesystem backing `path` (statvfs `f_bavail * f_frsize`,
/// i.e. blocks available to an unprivileged user). `None` when it cannot be
/// determined (statvfs failure, or non-unix where free space is a documented
/// gap tied to the gated Windows validation); callers treat `None` as "unknown"
/// and never block on it.
#[cfg(unix)]
pub fn dir_free_bytes(path: &Path) -> Option<u64> {
    use std::os::unix::ffi::OsStrExt;
    let cstr = std::ffi::CString::new(path.as_os_str().as_bytes()).ok()?;
    let mut stat: libc::statvfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statvfs(cstr.as_ptr(), &mut stat) } != 0 {
        return None;
    }
    Some(stat.f_bavail as u64 * stat.f_frsize as u64)
}

/// Windows: GetDiskFreeSpaceExW (bytes disponibles para el usuario actual,
/// cuota incluida). Antes esto devolvía `None`, así que el guard "la tarjeta
/// no cabe" (ensure_source_fits) NUNCA saltaba en Windows — un DIT con el
/// disco lleno se enteraba a mitad de copia. Descubierto por el primer run
/// real del CI windows tras 428fb3a (2026-07-08): el propio test del guard
/// exige `dir_free_bytes(...).is_some()` sobre un dir real. Declaración
/// extern directa a kernel32 — cero dependencias nuevas.
#[cfg(windows)]
pub fn dir_free_bytes(path: &Path) -> Option<u64> {
    use std::os::windows::ffi::OsStrExt;
    #[link(name = "kernel32")]
    extern "system" {
        fn GetDiskFreeSpaceExW(
            lp_directory_name: *const u16,
            lp_free_bytes_available_to_caller: *mut u64,
            lp_total_number_of_bytes: *mut u64,
            lp_total_number_of_free_bytes: *mut u64,
        ) -> i32;
    }
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    let mut available: u64 = 0;
    let ok = unsafe {
        GetDiskFreeSpaceExW(
            wide.as_ptr(),
            &mut available,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    };
    (ok != 0).then_some(available)
}

#[cfg(not(any(unix, windows)))]
pub fn dir_free_bytes(_path: &Path) -> Option<u64> {
    None
}

/// Per-file size cap of a filesystem, by statfs type name. FAT32 (macOS
/// mounts it as "msdos", Linux as "vfat") tops out at 4 GiB - 1 — a single
/// camera clip over that is a guaranteed mid-copy write failure.
/// `None` = no practical cap known. Pure on purpose: the verdict is testable
/// without a real FAT32 mount; only `dir_fstype` touches the OS.
pub fn fs_max_file_bytes(fstype: &str) -> Option<u64> {
    match fstype.to_ascii_lowercase().as_str() {
        "msdos" | "fat" | "fat32" | "vfat" => Some(4 * 1024 * 1024 * 1024 - 1),
        _ => None,
    }
}

/// Compatibility verdict for known filesystem names. Production go/no-go
/// callers use `FileSizeCapability` below so an unknown filesystem is not
/// confused with a known filesystem that has no practical cap.
pub fn fs_supports_file_size(fstype: &str, largest_bytes: u64) -> bool {
    fs_max_file_bytes(fstype).is_none_or(|cap| largest_bytes <= cap)
}

/// Filesystem type name backing `path` ("apfs", "exfat", "msdos"/"vfat",
/// "ntfs", …). Implementado en las TRES plataformas (auditoría B09,
/// 2026-07-09 — antes era macOS-only y en Windows/Linux devolvía `None`, así
/// que el tope FAT32 por archivo jamás podía ni avisar ni bloquear allí).
/// `None` = filesystem desconocido/no clasificable. El plan lo expone como
/// no verificado y el guard bloquea clips mayores del techo seguro FAT32.
#[cfg(target_os = "macos")]
pub fn dir_fstype(path: &Path) -> Option<String> {
    use std::os::unix::ffi::OsStrExt;
    let cstr = std::ffi::CString::new(path.as_os_str().as_bytes()).ok()?;
    let mut stat: libc::statfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statfs(cstr.as_ptr(), &mut stat) } != 0 {
        return None;
    }
    let name = unsafe { std::ffi::CStr::from_ptr(stat.f_fstypename.as_ptr()) };
    Some(name.to_string_lossy().into_owned())
}

/// Linux: statfs solo da el magic numérico `f_type`; se mapean los que
/// importan al veredicto (FAT = tope 4 GiB) y los comunes para el plan.
#[cfg(target_os = "linux")]
pub fn dir_fstype(path: &Path) -> Option<String> {
    use std::os::unix::ffi::OsStrExt;
    let cstr = std::ffi::CString::new(path.as_os_str().as_bytes()).ok()?;
    let mut stat: libc::statfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statfs(cstr.as_ptr(), &mut stat) } != 0 {
        return None;
    }
    let name = match stat.f_type as i64 {
        0x4d44 => "vfat", // MSDOS_SUPER_MAGIC: FAT12/16/32 montado por el kernel
        0x2011BAB0 => "exfat",
        0x5346544e => "ntfs",
        0xEF53 => "ext4",
        0x58465342 => "xfs",
        0x9123683E => "btrfs",
        // FUSE (0x65735546: ntfs-3g/exfat viejos) y demás: no clasificable.
        _ => return None,
    };
    Some(name.to_string())
}

/// Windows: nombre real del filesystem del volumen que respalda `path`
/// ("FAT32", "exFAT", "NTFS") vía GetVolumePathNameW + GetVolumeInformationW.
/// extern directa a kernel32 — cero dependencias nuevas (patrón
/// dir_free_bytes). Minúsculas para casar con `fs_max_file_bytes`.
#[cfg(windows)]
pub fn dir_fstype(path: &Path) -> Option<String> {
    use std::os::windows::ffi::OsStrExt;
    #[link(name = "kernel32")]
    extern "system" {
        fn GetVolumePathNameW(
            lpsz_file_name: *const u16,
            lpsz_volume_path_name: *mut u16,
            cch_buffer_length: u32,
        ) -> i32;
        fn GetVolumeInformationW(
            lp_root_path_name: *const u16,
            lp_volume_name_buffer: *mut u16,
            n_volume_name_size: u32,
            lp_volume_serial_number: *mut u32,
            lp_maximum_component_length: *mut u32,
            lp_file_system_flags: *mut u32,
            lp_file_system_name_buffer: *mut u16,
            n_file_system_name_size: u32,
        ) -> i32;
    }
    let abs = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    let wide: Vec<u16> = abs.as_os_str().encode_wide().chain(Some(0)).collect();
    let mut volume_root = [0u16; 261];
    if unsafe { GetVolumePathNameW(wide.as_ptr(), volume_root.as_mut_ptr(), 261) } == 0 {
        return None;
    }
    let mut fs_name = [0u16; 64];
    let ok = unsafe {
        GetVolumeInformationW(
            volume_root.as_ptr(),
            std::ptr::null_mut(),
            0,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            fs_name.as_mut_ptr(),
            fs_name.len() as u32,
        )
    };
    if ok == 0 {
        return None;
    }
    let len = fs_name.iter().position(|&c| c == 0).unwrap_or(0);
    let name = String::from_utf16_lossy(&fs_name[..len]).to_ascii_lowercase();
    (!name.is_empty()).then_some(name)
}

#[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
pub fn dir_fstype(_path: &Path) -> Option<String> {
    None
}

/// does `dir` look like a camera card? Returns the marker found,
/// enriched with the identified vendor ("XDROOT · Sony XAVC/XDCAM") so the
/// warning can say WHOSE card the destination resembles. A card as
/// DESTINATION almost always means the operator swapped source and
/// destination — a warning, never a block (copying too much never loses
/// data). Identification comes from the card-signatures table
/// (`cardid::identify_card`; a bare top-level
/// CLIP dir is kept as a weak extra marker — too weak to IDENTIFY a card,
/// but a destination containing one still smells like reversed roles.
pub fn dir_card_structure(dir: &Path) -> Option<String> {
    if let Some(id) = crate::cardid::identify_card(dir) {
        return Some(match id.vendor {
            Some(vendor) => format!("{} · {} {}", id.marker, vendor, id.format),
            None => id.marker,
        });
    }
    for entry in std::fs::read_dir(dir).ok()?.flatten() {
        if entry.file_type().map(|t| t.is_dir()).unwrap_or(false)
            && entry
                .file_name()
                .to_string_lossy()
                .eq_ignore_ascii_case("CLIP")
        {
            return Some("CLIP".into());
        }
    }
    None
}

// ---------- fastest-disk-first (
// in after the audit found it never made the Rust cutover) ----------

/// Probe budget: 64 MB cap keeps a healthy disk under a second and a failing
/// one bounded; below 2 GB free the probe is skipped entirely (never stress a
/// nearly-full destination). Swap only on a CLEAR margin (>15%).
pub const PROBE_BYTES: u64 = 64 * 1024 * 1024;
pub const PROBE_MIN_FREE_BYTES: u64 = 2 * 1024 * 1024 * 1024;
pub const SPEED_SWAP_MARGIN: f64 = 1.15;

/// True when one path contains the other (or they are the same). Guard for
/// transposed form fields: the card is never probed — probing writes.
pub fn paths_overlap(a: Option<&Path>, b: Option<&Path>) -> bool {
    let (Some(a), Some(b)) = (a, b) else {
        return false;
    };
    let canon = |p: &Path| p.canonicalize().unwrap_or_else(|_| p.to_path_buf());
    let (a, b) = (canon(a), canon(b));
    a.starts_with(&b) || b.starts_with(&a)
}

/// Push OS write caches to the platter before timing stops — otherwise the
/// probe measures RAM. macOS needs F_FULLFSYNC; elsewhere fsync is the honest
/// best available.
fn full_fsync(file: &std::fs::File) -> std::io::Result<()> {
    #[cfg(target_os = "macos")]
    {
        use std::os::unix::io::AsRawFd;
        if unsafe { libc::fcntl(file.as_raw_fd(), libc::F_FULLFSYNC) } == 0 {
            return Ok(());
        }
    }
    file.sync_all()
}

/// Real write speed on `root` in MB/s, or `None` when it cannot be probed
/// safely (missing/unwritable root, unknown free space, or below `min_free`).
pub fn probe_write_speed_with(root: &Path, probe_bytes: u64, min_free: u64) -> Option<f64> {
    if !root.is_dir() {
        return None;
    }
    if min_free > 0 {
        let free = dir_free_bytes(root)?;
        if free < min_free {
            return None;
        }
    }
    let probe_path = root.join(format!(".onset_speed_probe_{}.tmp", std::process::id()));
    let chunk = vec![0u8; (4 * 1024 * 1024).min(probe_bytes as usize).max(1)];
    let result = (|| -> std::io::Result<f64> {
        use std::io::Write;
        let started = std::time::Instant::now();
        let mut file = std::fs::File::create(&probe_path)?;
        let mut written: u64 = 0;
        while written < probe_bytes {
            let step = chunk.len().min((probe_bytes - written) as usize);
            file.write_all(&chunk[..step])?;
            written += step as u64;
        }
        file.flush()?;
        full_fsync(&file)?;
        let elapsed = started.elapsed().as_secs_f64();
        if elapsed <= 0.0 || written == 0 {
            return Err(std::io::Error::other("probe sin datos"));
        }
        Ok((written as f64 / (1024.0 * 1024.0)) / elapsed)
    })();
    let _ = std::fs::remove_file(&probe_path);
    result.ok()
}

pub fn probe_write_speed(root: &Path) -> Option<f64> {
    probe_write_speed_with(root, PROBE_BYTES, PROBE_MIN_FREE_BYTES)
}

/// Outcome of the primary/backup ordering pass — always loud: the reason is
/// printed and written into the workflow log(s).
#[derive(Clone, Debug)]
pub struct RootOrderDecision {
    pub root: PathBuf,
    pub root2: Option<PathBuf>,
    pub swapped: bool,
    pub speeds_mbps: Vec<(PathBuf, Option<f64>)>,
    pub reason: String,
}

impl RootOrderDecision {
    /// Log/console lines.
    pub fn log_lines(&self) -> Vec<String> {
        let mut lines = vec![format!(
            "Root order: `{}` - {}",
            if self.swapped { "swapped" } else { "kept" },
            self.reason
        )];
        for (root, speed) in &self.speeds_mbps {
            lines.push(format!(
                "  {} -> {}",
                root.display(),
                speed
                    .map(|s| format!("{s:.0} MB/s escritura"))
                    .unwrap_or_else(|| "sonda no disponible".to_string())
            ));
        }
        lines
    }
}

/// Order primary/backup by measured write speed (fastest first) unless told to
/// keep the operator's order. Pure over the injected `prober` → unit-testable.
pub fn order_roots_by_speed_with(
    root: PathBuf,
    root2: Option<PathBuf>,
    keep_order: bool,
    source: Option<&Path>,
    prober: impl Fn(&Path) -> Option<f64>,
) -> RootOrderDecision {
    let mut decision = RootOrderDecision {
        root: root.clone(),
        root2: root2.clone(),
        swapped: false,
        speeds_mbps: Vec::new(),
        reason: String::new(),
    };
    let Some(root2) = root2 else {
        decision.reason = "sin root2".into();
        return decision;
    };
    if keep_order {
        decision.reason = "--keep-root-order".into();
        return decision;
    }
    if paths_overlap(source, Some(&root)) || paths_overlap(source, Some(&root2)) {
        decision.reason = "la fuente solapa con un root; no se sondea".into();
        return decision;
    }
    let speed1 = prober(&root);
    let speed2 = prober(&root2);
    decision.speeds_mbps = vec![(root.clone(), speed1), (root2.clone(), speed2)];
    match (speed1, speed2) {
        (Some(s1), Some(s2)) if s2 > s1 * SPEED_SWAP_MARGIN => {
            decision.root = root2.clone();
            decision.root2 = Some(root);
            decision.swapped = true;
            decision.reason = format!("root2 es claramente mas rapido ({s2:.0} vs {s1:.0} MB/s)");
        }
        (Some(s1), Some(s2)) => {
            decision.reason = format!("se mantiene el orden ({s1:.0} vs {s2:.0} MB/s)");
        }
        _ => {
            decision.reason = "sonda no disponible en algun root; se mantiene el orden".into();
        }
    }
    decision
}

pub fn order_roots_by_speed(
    root: PathBuf,
    root2: Option<PathBuf>,
    keep_order: bool,
    source: Option<&Path>,
) -> RootOrderDecision {
    order_roots_by_speed_with(root, root2, keep_order, source, probe_write_speed)
}

/// (total, largest single file) bytes an offload of `source` would copy: every
/// real file under it, using the same collect set as `offload::ingest` so the
/// estimate equals the copy. One walk feeds both the CABE/NO CABE preflight
/// and the per-file FAT32 cap check.
fn strict_file_sizes(root: &Path) -> Result<Vec<(String, u64)>> {
    collect_files_strict(root, false, &[], LinkPolicy::RejectAll)
        .map_err(|e| {
            WorkflowError(format!(
                "no se pudo inventariar {} de forma segura: {e}",
                root.display()
            ))
        })?
        .into_iter()
        .map(|(abs, rel)| {
            std::fs::metadata(&abs)
                .map(|meta| (rel, meta.len()))
                .map_err(|e| {
                    WorkflowError(format!(
                        "no se pudo medir {} durante el inventario: {e}",
                        abs.display()
                    ))
                })
        })
        .collect()
}

/// Compatibility API used by non-gating callers. Production preflight paths
/// call `strict_file_sizes` and propagate failures.
pub fn source_byte_stats(source: &Path) -> (u64, u64) {
    crate::common::collect_files(source, false, &[])
        .iter()
        .filter_map(|(abs, _)| std::fs::metadata(abs).ok().map(|m| m.len()))
        .fold((0, 0), |(total, largest), len| {
            (total + len, largest.max(len))
        })
}

/// Total bytes an offload of `source` would copy.
pub fn source_total_bytes(source: &Path) -> u64 {
    source_byte_stats(source).0
}

/// El ancestro existente más cercano de `path` (o `path` mismo si existe).
/// Auditoría B08: el guard de espacio medía el LEAF del root — que en el
/// primer ingest aún no existe — y `statvfs` fallaba con ENOENT, saltándose
/// el guard entero (fail-open). El volumen montado que lo contendrá SÍ es
/// medible: se sube por los ancestros hasta el primero real.
fn nearest_existing_ancestor(path: &Path) -> PathBuf {
    path.ancestors()
        .find(|p| p.exists())
        .map(Path::to_path_buf)
        .unwrap_or_else(|| path.to_path_buf())
}

/// Bytes del roll de destino que este re-ingest de verdad REUTILIZARÁ: solo
/// archivos con el mismo rel y el mismo tamaño que la fuente (los que el plan
/// convertirá en Compare/skip, no en Write). Auditoría B08: antes se
/// acreditaba TODO lo existente bajo el roll (`dir_total_bytes`), incluidos
/// bytes de otra tarjeta con otros nombres — que la copia no libera — y el
/// guard dejaba pasar ingestas que reventaban con ENOSPC a mitad.
fn existing_reusable_bytes(roll_dir: &Path, source_files: &[(String, u64)]) -> Result<u64> {
    if !roll_dir.exists() {
        return Ok(0);
    }
    let dest: std::collections::HashMap<String, u64> = strict_file_sizes(roll_dir)?
        .into_iter()
        .map(|(rel, size)| (portable_name(&rel), size))
        .collect();
    Ok(source_files
        .iter()
        .filter(|(rel, size)| dest.get(&portable_name(rel)) == Some(size))
        .map(|(_, size)| *size)
        .sum())
}

const FAT32_SAFE_CEILING: u64 = 4 * 1024 * 1024 * 1024 - 1;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum FileSizeCapability {
    Supported,
    Unsupported { max_bytes: u64 },
    Unknown,
}

fn file_size_capability(fstype: Option<&str>) -> FileSizeCapability {
    match fstype.map(str::to_ascii_lowercase).as_deref() {
        Some("msdos" | "fat" | "fat32" | "vfat") => FileSizeCapability::Unsupported {
            max_bytes: FAT32_SAFE_CEILING,
        },
        Some("apfs" | "exfat" | "ntfs" | "ext4" | "xfs" | "btrfs") => FileSizeCapability::Supported,
        _ => FileSizeCapability::Unknown,
    }
}

fn file_size_verdict(
    capability: FileSizeCapability,
    largest: u64,
) -> std::result::Result<(), String> {
    match capability {
        FileSizeCapability::Supported => Ok(()),
        FileSizeCapability::Unsupported { max_bytes } if largest <= max_bytes => Ok(()),
        FileSizeCapability::Unsupported { max_bytes } => Err(format!(
            "el filesystem admite como máximo {:.1} GB por archivo",
            bytes_to_gb(max_bytes)
        )),
        FileSizeCapability::Unknown if largest <= FAT32_SAFE_CEILING => Ok(()),
        FileSizeCapability::Unknown => Err(format!(
            "no se pudo verificar el límite por archivo del filesystem y el clip supera el techo seguro FAT32 de {:.1} GB",
            bytes_to_gb(FAT32_SAFE_CEILING)
        )),
    }
}

fn apply_file_size_plan_fields(entry: &mut Value, fstype: Option<&str>, largest: u64) {
    match file_size_capability(fstype) {
        FileSizeCapability::Supported => entry["largest_file_fits"] = json!(true),
        FileSizeCapability::Unsupported { max_bytes } => {
            entry["largest_file_fits"] = json!(largest <= max_bytes)
        }
        FileSizeCapability::Unknown => {
            entry["largest_file_fits"] = Value::Null;
            entry["filesystem_unverified"] =
                json!("no se pudo verificar el límite por archivo del filesystem");
        }
    }
}

/// Bytes -> GB rounded to one decimal, for human-facing plan output.
fn bytes_to_gb(bytes: u64) -> f64 {
    (bytes as f64 / 1e9 * 10.0).round() / 10.0
}

/// Refuse before any write if the card does not fit a destination, or if el
/// filesystem del destino no admite el clip más grande (FAT32: 4 GiB-1).
/// Auditoría B08+B09 (2026-07-09), tres endurecimientos:
///   1. El espacio se mide en el ancestro existente más cercano (el root del
///      primer ingest aún no existe; antes eso saltaba el guard entero).
///   2. Solo se acreditan bytes de destino que la copia REUTILIZARÁ (mismo
///      rel+tamaño que la fuente), no todo lo que haya bajo el roll.
///   3. Un volumen genuinamente inmedible sobre un ancestro real bloquea en
///      vez de continuar (fail-closed; unix y Windows tienen medición).
fn ensure_source_fits(
    layout: &LayoutSpec,
    roots: &[PathBuf],
    shootday: &str,
    roll: &str,
    media_kind: &str,
    source_files: &[(String, u64)],
) -> Result<()> {
    ensure_source_fits_with_fstype(
        layout,
        roots,
        shootday,
        roll,
        media_kind,
        source_files,
        dir_fstype,
    )
}

#[allow(clippy::too_many_arguments)]
fn ensure_source_fits_with_fstype(
    layout: &LayoutSpec,
    roots: &[PathBuf],
    shootday: &str,
    roll: &str,
    media_kind: &str,
    source_files: &[(String, u64)],
    fstype_for: impl Fn(&Path) -> Option<String>,
) -> Result<()> {
    let source_bytes: u64 = source_files.iter().map(|(_, size)| *size).sum();
    let largest_file = source_files.iter().map(|(_, size)| *size).max();
    for root in roots {
        let probe = nearest_existing_ancestor(root);
        // un clip que excede el tope por-archivo
        // del filesystem destino es un fallo garantizado a mitad de copia —
        // rechazar antes de newday, no avisar en el plan y reventar después.
        let fstype = fstype_for(&probe);
        if let Some(largest) = largest_file {
            file_size_verdict(file_size_capability(fstype.as_deref()), largest).map_err(
                |reason| {
                    WorkflowError(format!(
                    "NO SE PUEDE INGESTAR: {}: {reason}. Usa un volumen con filesystem verificado.",
                    root.display()
                ))
                },
            )?;
        }
        let Some(free) = dir_free_bytes(&probe) else {
            return Err(WorkflowError(format!(
                "NO SE PUEDE INGESTAR: no se pudo medir el espacio libre de {} \
                 (¿volumen desconectado o corrupto?). Reconecta el disco o usa otro.",
                root.display(),
            )));
        };
        let existing = existing_reusable_bytes(
            &production_roll_dir(layout, root, shootday, roll, media_kind),
            source_files,
        )?;
        if free.saturating_add(existing) < source_bytes {
            return Err(WorkflowError(format!(
                "NO SE PUEDE INGESTAR: la tarjeta ({:.1} GB) no cabe en {} ({:.1} GB libres). \
                 Libera espacio o usa otro disco.",
                bytes_to_gb(source_bytes),
                root.display(),
                bytes_to_gb(free),
            )));
        }
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub fn build_plan(
    root: &str,
    root2: Option<&str>,
    date: &str,
    episode_block: &str,
    day: &str,
    unit: &str,
    media_kind: &str,
    camera: &str,
    roll: &str,
    source: Option<&str>,
    probe_speed: bool,
    grammar: &RollGrammar,
    layout: &LayoutSpec,
) -> Result<Value> {
    let shootday = shootday_slug(date, episode_block, day, unit)?;
    let resolved = resolve_roll(
        layout,
        grammar,
        roll,
        Path::new(root),
        root2.map(Path::new),
        &shootday,
        camera,
        media_kind,
    );
    // Card size for the "does it fit?" preflight (only when a source is given and
    // exists); each root then reports free space and whether the card fits. The
    // same walk yields the largest single file for the FAT32 cap check (A8) and
    // los pares rel+tamaño para el crédito honesto de reutilizables (B08).
    let source_files: Option<Vec<(String, u64)>> = source
        .map(Path::new)
        .filter(|p| p.is_dir())
        .map(strict_file_sizes)
        .transpose()?;
    let source_bytes: Option<u64> = source_files
        .as_ref()
        .map(|files| files.iter().map(|(_, size)| *size).sum());
    let largest_file_bytes: Option<u64> = source_files
        .as_ref()
        .and_then(|files| files.iter().map(|(_, size)| *size).max());
    let mut role_roots = vec![("primary", root.to_string())];
    if let Some(root2) = root2 {
        if !root2.is_empty() {
            role_roots.push(("backup", root2.to_string()));
        }
    }
    let mut roots = Vec::new();
    for (role, root) in role_roots {
        let path = Path::new(&root);
        let mounted = path.is_dir();
        let writable = mounted && dir_writable(path);
        let mut entry = json!({
            "role": role,
            "root": root,
            "exists": mounted,
            "writable": writable,
            "roll_dir": production_roll_dir(layout, path, &shootday, &resolved, media_kind).to_string_lossy(),
            "report_dir": report_dir(layout, path, &shootday, camera, &resolved, media_kind).to_string_lossy(),
            "sync_dir": sync::sync_dir(layout, path, &shootday).to_string_lossy(),
        });
        if let Some(free) = dir_free_bytes(path) {
            entry["free_bytes"] = json!(free);
            entry["free_gb"] = json!(bytes_to_gb(free));
            if let (Some(needed), Some(files)) = (source_bytes, source_files.as_ref()) {
                // B08: crédito solo por lo que un re-ingest reutilizará de
                // verdad (mismo rel+tamaño), igual que el guard bloqueante.
                let existing = existing_reusable_bytes(
                    &production_roll_dir(layout, path, &shootday, &resolved, media_kind),
                    files,
                )?;
                entry["fits_source"] = json!(free.saturating_add(existing) >= needed);
            }
        }
        // FAT32/msdos caps a single file at 4 GiB - 1; warn here,
        // before a byte is copied, instead of failing mid-copy with a cryptic
        // Unknown stays visible as null + filesystem_unverified; the ingest
        // gate separately blocks oversized clips when capability is unknown.
        let fstype = dir_fstype(path);
        if let Some(ref name) = fstype {
            entry["fstype"] = json!(name);
        }
        if let Some(largest) = largest_file_bytes {
            apply_file_size_plan_fields(&mut entry, fstype.as_deref(), largest);
        }
        // a destination that LOOKS like a camera card almost
        // always means source/destination are swapped. Warning, never a block.
        if mounted {
            if let Some(marker) = dir_card_structure(path) {
                entry["card_structure"] = json!(marker);
            }
        }
        // Measured write speed, only on request (the probe writes 64 MB) and
        // never on a path overlapping the card.
        if probe_speed {
            let speed = if paths_overlap(source.map(Path::new), Some(path)) {
                None
            } else {
                probe_write_speed(path)
            };
            entry["write_speed_mbps"] = json!(speed);
        }
        roots.push(entry);
    }
    let mut plan = json!({
        "shootday": shootday,
        "media_kind": media_kind,
        "camera": camera,
        "roll": resolved,
        "roots": roots,
    });
    if let Some(bytes) = source_bytes {
        plan["source_bytes"] = json!(bytes);
        plan["source_gb"] = json!(bytes_to_gb(bytes));
    }
    if let Some(largest) = largest_file_bytes {
        plan["largest_file_bytes"] = json!(largest);
        plan["largest_file_gb"] = json!(bytes_to_gb(largest));
    }
    // Card-signatures table: name WHOSE card the
    // source is ("Sony · XAVC S") so a wrong card is caught at a glance,
    // before a byte is copied. Information only — unknown stays silent.
    if let Some(source) = source.map(Path::new).filter(|p| p.is_dir()) {
        if let Some(id) = crate::cardid::identify_card(source) {
            plan["source_card"] = json!({
                "label": id.label(),
                "vendor": id.vendor,
                "format": id.format,
                "marker": id.marker,
            });
        // Garantía #1: a source that is the INTERIOR of a card
        // (PRIVATE/M4ROOT/CLIP, CONTENTS/VIDEO) copies verified and still
        // loses sidecars — or P2's entire audio — when the card is
        // formatted. Warn BEFORE, naming the card root. Warning only: a
        // deliberate partial re-ingest stays possible.
        } else if let Some((card_root, id)) = crate::cardid::card_ancestor(source, 4) {
            plan["source_inside_card"] = json!({
                "label": id.label(),
                "card_root": card_root.to_string_lossy(),
            });
        }
    }
    Ok(plan)
}

// ---------- card intake ----------

pub struct CardIntakeRequest {
    pub source: PathBuf,
    pub root: PathBuf,
    pub root2: Option<PathBuf>,
    pub date: String,
    pub episode_block: String,
    pub day: String,
    pub unit: String,
    pub camera: String,
    pub roll: String,
    pub media_kind: String,
    pub pdf: bool,
    pub force: bool,
    pub skip_newday: bool,
    pub copy_plan_b: bool,
    pub asc_mhl: bool,
    pub make_proxies: bool,
    pub proxy_profile: String,
    /// Acceptable-format QC spec forwarded to the camera report. 0 width/height
    /// or `None` fps disables that check (no spurious warnings off UHD/25); a
    /// project/operator opts in.
    pub expected_width: i64,
    pub expected_height: i64,
    pub expected_fps: Option<f64>,
    /// Opt-in independent source re-read after copy (roadmap 15.2): catches a
    /// degrading card/reader; aborts the intake so the card is never released.
    pub verify_source: bool,
    /// Active project profile (cornerstone 16.C): drives the camera roster + slug
    /// (via ingest), the camera report's project name and the ASC-MHL DIT author.
    /// Defaults to the neutral seed, so the default path is unchanged.
    pub project: Project,
    /// Escape hatch for fastest-disk-first: keep the operator's
    /// primary/backup order even if the backup measures clearly faster.
    pub keep_root_order: bool,
    /// Where to declare which roll this intake writes, so that an undo can
    /// tell its files from those of any other card. Set by the job runner.
    pub claim: Option<PathBuf>,
    /// Derived: "manual" or "auto:<requested>"; set by `run_card_intake`.
    pub roll_mode_value: String,
    /// Derived: the root-order decision lines for the workflow logs; set by
    /// `run_card_intake` when a backup root is configured.
    pub root_order_lines: Vec<String>,
}

fn workflow_roots(req: &CardIntakeRequest) -> Vec<PathBuf> {
    let mut roots = vec![req.root.clone()];
    if let Some(root2) = &req.root2 {
        roots.push(root2.clone());
    }
    roots
}

pub fn validate_report(
    layout: &LayoutSpec,
    root: &Path,
    shootday: &str,
    camera: &str,
    roll: &str,
) -> Result<Value> {
    let base = report_dir(layout, root, shootday, camera, roll, "camera").join("CameraReport");
    let data_path = base.join("Report Data").join("data.json");
    let html_path = base.join("index.html");
    if !data_path.exists() {
        return Err(WorkflowError(format!(
            "missing data.json: {}",
            data_path.display()
        )));
    }
    if !html_path.exists() {
        return Err(WorkflowError(format!(
            "missing index.html: {}",
            html_path.display()
        )));
    }
    for name in [
        "resolve_metadata.csv",
        "resolve_metadata.ale",
        "alias_map.csv",
        "resolve_metadata.xml",
        "manifest.json",
    ] {
        let path = base.join("Report Data").join(name);
        if !path.exists() {
            return Err(WorkflowError(format!(
                "missing Resolve metadata file: {}",
                path.display()
            )));
        }
    }
    let manifest_path = base.join("Report Data").join("manifest.json");
    let manifest: Value = serde_json::from_str(&std::fs::read_to_string(&manifest_path)?)
        .map_err(|e| WorkflowError(format!("invalid manifest.json: {e}")))?;
    let artifacts = manifest
        .get("artifacts")
        .and_then(|v| v.as_array())
        .ok_or_else(|| WorkflowError("invalid manifest.json: missing artifacts array".into()))?;
    for artifact in artifacts {
        let rel = artifact
            .get("rel")
            .and_then(|v| v.as_str())
            .ok_or_else(|| WorkflowError("invalid manifest.json: artifact missing rel".into()))?;
        let rel_path = Path::new(rel);
        if rel_path.is_absolute()
            || rel_path.components().any(|component| {
                matches!(
                    component,
                    Component::ParentDir | Component::RootDir | Component::Prefix(_)
                )
            })
        {
            return Err(WorkflowError(format!("unsafe manifest rel path: {rel}")));
        }
        let artifact_path = base.join(rel_path);
        if !artifact_path.exists() {
            return Err(WorkflowError(format!(
                "manifest artifact missing: {}",
                artifact_path.display()
            )));
        }
    }
    let data: Value = serde_json::from_str(&std::fs::read_to_string(&data_path)?)
        .map_err(|e| WorkflowError(e.to_string()))?;
    let media = data["media"].as_array().cloned().unwrap_or_default();
    let counts: Vec<usize> = media
        .iter()
        .map(|item| {
            item.get("thumbnails")
                .and_then(|v| v.as_array())
                .map(|a| a.len())
                .unwrap_or(0)
        })
        .collect();
    if counts.iter().any(|count| *count != 3) {
        return Err(WorkflowError(format!(
            "expected 3 thumbnails per clip, got: {counts:?}"
        )));
    }
    for item in &media {
        for rel in item
            .get("thumbnails")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default()
        {
            if let Some(rel) = rel.as_str() {
                if !base.join(rel).exists() {
                    return Err(WorkflowError(format!(
                        "missing thumbnail: {}",
                        base.join(rel).display()
                    )));
                }
            }
        }
    }
    Ok(json!({
        "base": base.to_string_lossy(),
        "html": html_path.to_string_lossy(),
        "data": data_path.to_string_lossy(),
        "resolveCsv": base.join("Report Data").join("resolve_metadata.csv").to_string_lossy(),
        "resolveAle": base.join("Report Data").join("resolve_metadata.ale").to_string_lossy(),
        "aliasMap": base.join("Report Data").join("alias_map.csv").to_string_lossy(),
        "resolveXml": base.join("Report Data").join("resolve_metadata.xml").to_string_lossy(),
        "manifest": manifest_path.to_string_lossy(),
        "mediaCount": data.get("mediaCount").cloned().unwrap_or(Value::Null),
        "summary": data.get("summary").cloned().unwrap_or(json!({})),
        "thumbnailCounts": counts,
    }))
}

fn card_release_gate_lines(
    req: &CardIntakeRequest,
    shootday: &str,
    log_path: &Path,
) -> Vec<String> {
    let layout = &req.project.layout;
    let primary_roll = production_roll_dir(layout, &req.root, shootday, &req.roll, &req.media_kind);
    let backup_roll = req
        .root2
        .as_ref()
        .map(|root| production_roll_dir(layout, root, shootday, &req.roll, &req.media_kind));
    let is_sound = req.media_kind == "sound";
    let evidence = |item: &str, default: &str| -> String {
        match item {
            "Shootday name confirmed" => format!("`{shootday}`"),
            "Camera ID confirmed" => {
                format!("`{}`", if is_sound { "Sound" } else { &req.camera })
            }
            "Roll name unique" => format!("`{}` ({})", req.roll, req.roll_mode()),
            "Media copied to primary" => format!("`{}`", primary_roll.display()),
            "Media copied to backup" => backup_roll
                .as_ref()
                .map(|roll| format!("`{}`", roll.display()))
                .unwrap_or_else(|| "No `root2` configured".to_string()),
            "MHL/ASC MHL present where required" => format!(
                "`{}` or roll-root MHL",
                primary_roll
                    .join("ascmhl")
                    .join(format!("{}.mhl", req.roll))
                    .display()
            ),
            "Camera report generated" => {
                if is_sound {
                    "`N/A` for sound".to_string()
                } else {
                    format!(
                        "`{}`",
                        report_dir(
                            layout,
                            &req.root,
                            shootday,
                            &req.camera,
                            &req.roll,
                            "camera"
                        )
                        .join("CameraReport")
                        .display()
                    )
                }
            }
            "Resolve metadata generated" => {
                if is_sound {
                    "`N/A` for sound".to_string()
                } else {
                    "Report Data CSV/ALE/alias map".to_string()
                }
            }
            "Proxies generated outside OCF if required" => {
                if is_sound {
                    "`N/A` for sound".to_string()
                } else {
                    "`02_DAILIES/<shootday>/PROXIES_EDITORIAL/...` when `--make-proxies` is used"
                        .to_string()
                }
            }
            "Workflow log written" => format!("`{}`", log_path.display()),
            _ => default.to_string(),
        }
    };
    let mut lines = vec![
        "## Card Release Gate".to_string(),
        String::new(),
        "Fill each Status with `PASS`, `FAIL`, or `N/A`. Do not format the card until all required items are `PASS` or approved `N/A`.".to_string(),
        String::new(),
        "| Gate Item | Status | Evidence / Current Path | Owner |".to_string(),
        "|---|---|---|---|".to_string(),
    ];
    for (item, default, owner) in CARD_RELEASE_GATE_ITEMS {
        lines.push(format!(
            "| {item} | PASS / FAIL / N/A | {} | {owner} |",
            evidence(item, default)
        ));
    }
    lines.push(String::new());
    lines.push("### Hard Fail Conditions".to_string());
    lines.push(String::new());
    lines.extend(
        CARD_RELEASE_HARD_FAILS
            .iter()
            .map(|item| format!("- {item}")),
    );
    lines
}

impl CardIntakeRequest {
    fn roll_mode(&self) -> String {
        if self.roll_mode_value.is_empty() {
            "manual".to_string()
        } else {
            self.roll_mode_value.clone()
        }
    }

    pub fn new_roll_mode(&mut self, requested: &str) {
        self.roll_mode_value = if requested.eq_ignore_ascii_case("auto") {
            format!("auto:{requested}")
        } else {
            "manual".to_string()
        };
    }
}

fn command_block(title: &str, body: &str) -> Vec<String> {
    vec![
        String::new(),
        format!("### {title}"),
        String::new(),
        "```text".to_string(),
        if body.is_empty() {
            "(skipped)".to_string()
        } else {
            body.to_string()
        },
        "```".to_string(),
    ]
}

#[allow(clippy::too_many_arguments)]
fn write_card_log(
    req: &CardIntakeRequest,
    shootday: &str,
    validation: &Value,
    newday_output: &str,
    copy_output: &str,
    asc_mhl_output: &str,
    fallback_output: &str,
    proxy_output: &str,
    log_root: &Path,
) -> Result<PathBuf> {
    let card_dir = report_dir(
        &req.project.layout,
        log_root,
        shootday,
        &req.camera,
        &req.roll,
        "camera",
    );
    std::fs::create_dir_all(&card_dir)?;
    let log_path = card_dir.join("workflow_log.md");
    let summary = &validation["summary"];
    let join_list = |value: &Value| {
        value
            .as_array()
            .map(|arr| {
                arr.iter()
                    .filter_map(|v| v.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            })
            .unwrap_or_default()
    };
    let mut lines = vec![
        format!("# {} - Card Workflow Log", crate::branding::app_name()),
        String::new(),
        format!("Generated: {}", now_iso_seconds_tz()),
        format!("Shootday: `{shootday}`"),
        format!("Camera: `{}`", req.camera),
        format!("Roll/Card: `{}`", req.roll),
        format!("Roll mode: `{}`", req.roll_mode()),
        format!("Source: `{}`", req.source.display()),
        format!("Root: `{}`", req.root.display()),
        format!(
            "Root2: `{}`",
            req.root2
                .as_ref()
                .map(|r| r.display().to_string())
                .unwrap_or_else(|| "(none)".to_string())
        ),
    ];
    lines.extend(req.root_order_lines.iter().cloned());
    lines.extend([
        String::new(),
        "## Outputs".to_string(),
        String::new(),
        format!(
            "- Report package: `{}`",
            validation["base"].as_str().unwrap_or("")
        ),
        format!("- HTML: `{}`", validation["html"].as_str().unwrap_or("")),
        format!("- Data: `{}`", validation["data"].as_str().unwrap_or("")),
        format!(
            "- Resolve CSV: `{}`",
            validation["resolveCsv"].as_str().unwrap_or("")
        ),
        format!(
            "- Resolve ALE: `{}`",
            validation["resolveAle"].as_str().unwrap_or("")
        ),
        format!(
            "- Alias map: `{}`",
            validation["aliasMap"].as_str().unwrap_or("")
        ),
        format!(
            "- Resolve XML: `{}`",
            validation["resolveXml"].as_str().unwrap_or("")
        ),
        String::new(),
        "## Validation".to_string(),
        String::new(),
        format!("- Clips: `{}`", validation["mediaCount"]),
        format!(
            "- Duration: `{}`",
            summary["totalDurationText"].as_str().unwrap_or("")
        ),
        format!("- Size GB: `{}`", summary["totalSizeGB"]),
        format!("- Resolutions: `{}`", join_list(&summary["resolutions"])),
        format!("- FPS: `{}`", join_list(&summary["fps"])),
        format!(
            "- Warnings: `{}`",
            serde_json::to_string(&summary["warnings"]).unwrap_or_default()
        ),
        format!("- Thumbnails per clip: `{}`", validation["thumbnailCounts"]),
        String::new(),
    ]);
    lines.extend(card_release_gate_lines(req, shootday, &log_path));
    lines.extend(command_block("newday", newday_output));
    lines.extend(command_block("verified copy", copy_output));
    lines.extend(command_block("asc mhl", asc_mhl_output));
    lines.extend(command_block("fallback report", fallback_output));
    lines.extend(command_block("proxies", proxy_output));
    lines.push(String::new());
    std::fs::write(&log_path, lines.join("\n"))?;
    Ok(log_path)
}

fn write_sound_log(
    req: &CardIntakeRequest,
    shootday: &str,
    newday_output: &str,
    copy_output: &str,
    asc_mhl_output: &str,
    log_root: &Path,
) -> Result<PathBuf> {
    let layout = &req.project.layout;
    let card_dir = report_dir(layout, log_root, shootday, &req.camera, &req.roll, "sound");
    std::fs::create_dir_all(&card_dir)?;
    let log_path = card_dir.join("workflow_log.md");
    let primary_roll = production_roll_dir(layout, &req.root, shootday, &req.roll, "sound");
    let backup_line = req
        .root2
        .as_ref()
        .map(|root| {
            format!(
                "- Backup sound roll: `{}`",
                production_roll_dir(layout, root, shootday, &req.roll, "sound").display()
            )
        })
        .unwrap_or_else(|| "- Backup sound roll: `(none)`".to_string());
    let mut lines = vec![
        format!("# {} - Sound Workflow Log", crate::branding::app_name()),
        String::new(),
        format!("Generated: {}", now_iso_seconds_tz()),
        format!("Shootday: `{shootday}`"),
        "Media: `sound`".to_string(),
        format!("Roll/Card: `{}`", req.roll),
        format!("Roll mode: `{}`", req.roll_mode()),
        format!("Source: `{}`", req.source.display()),
        format!("Root: `{}`", req.root.display()),
        format!(
            "Root2: `{}`",
            req.root2
                .as_ref()
                .map(|r| r.display().to_string())
                .unwrap_or_else(|| "(none)".to_string())
        ),
    ];
    lines.extend(req.root_order_lines.iter().cloned());
    lines.extend([
        String::new(),
        "## Outputs".to_string(),
        String::new(),
        format!("- Primary sound roll: `{}`", primary_roll.display()),
        backup_line,
        format!(
            "- ASC MHL: `{}`",
            primary_roll
                .join("ascmhl")
                .join(format!("{}.mhl", req.roll))
                .display()
        ),
        String::new(),
    ]);
    lines.extend(card_release_gate_lines(req, shootday, &log_path));
    lines.extend(command_block("newday", newday_output));
    lines.extend(command_block("sound copy", copy_output));
    lines.extend(command_block("asc mhl", asc_mhl_output));
    lines.push(String::new());
    std::fs::write(&log_path, lines.join("\n"))?;
    Ok(log_path)
}

pub struct CardIntakeOutcome {
    pub shootday: String,
    pub roll: String,
    pub logs: Vec<PathBuf>,
    pub report_base: Option<String>,
    pub report_html: Option<String>,
    pub proxies_generated: bool,
}

/// Everything the intake can write for its roll, on every destination.
fn intake_claim(req: &CardIntakeRequest, roots: &[PathBuf], shootday: &str) -> crate::undo::Claim {
    let layout = &req.project.layout;
    let mut claim = crate::undo::Claim {
        roll: req.roll.clone(),
        ..Default::default()
    };
    for root in roots {
        // The copy cleans the roll name; the reports use it as typed.
        for roll in [req.roll.clone(), crate::common::safe_token(&req.roll)] {
            claim.dirs.push(production_roll_dir(
                layout,
                root,
                shootday,
                &roll,
                &req.media_kind,
            ));
            claim.dirs.push(report_dir(
                layout,
                root,
                shootday,
                &req.camera,
                &roll,
                &req.media_kind,
            ));
        }
        claim.dirs.extend(proxy::roll_output_dirs(
            layout,
            &req.project.dailies,
            root,
            shootday,
            &req.camera,
            &req.roll,
        ));
        claim.files.extend(
            offload::CHECKSUM_ALGOS
                .iter()
                .map(|algo| offload::checksum_path(layout, root, shootday, &req.roll, algo)),
        );
    }
    claim
}

/// The copy matters more than its undo: a claim that cannot be written is
/// reported, and the undo will refuse for lack of it.
fn warn_claim(result: std::result::Result<(), String>) {
    if let Err(err) = result {
        println!("AVISO: este volcado no se podrá deshacer: {err}");
    }
}

pub fn run_card_intake(req: &mut CardIntakeRequest) -> Result<CardIntakeOutcome> {
    let outcome = card_intake_steps(req)?;
    if let Some(path) = &req.claim {
        warn_claim(crate::undo::update_claim(path, |claim| {
            claim.completed = true
        }));
    }
    Ok(outcome)
}

fn card_intake_steps(req: &mut CardIntakeRequest) -> Result<CardIntakeOutcome> {
    if !MEDIA_KINDS.contains(&req.media_kind.as_str()) {
        return Err(WorkflowError(format!(
            "--media-kind invalido: {}",
            req.media_kind
        )));
    }
    // First of all, before the speed probe or any folder: never write to the
    // card, nor outside the folders of the day.
    for root in workflow_roots(req) {
        offload::refuse_root_on_source(&req.source, &root)
            .map_err(|e| WorkflowError(e.to_string()))?;
    }
    crate::common::check_folder_name("--roll", &req.roll)?;
    // The window leaves the camera empty for sound.
    if !req.camera.is_empty() {
        crate::common::check_folder_name("--camera", &req.camera)?;
    }
    // Fastest-disk-first: the measured-faster destination becomes
    // primary unless --keep-root-order. Decided BEFORE doctor/roll resolution so
    // every downstream path sees the final order; always loud (console + logs).
    if req.root2.is_some() {
        let order = order_roots_by_speed(
            req.root.clone(),
            req.root2.clone(),
            req.keep_root_order,
            Some(req.source.as_path()),
        );
        for line in order.log_lines() {
            println!("{line}");
        }
        req.root = order.root.clone();
        req.root2 = order.root2.clone();
        req.root_order_lines = order.log_lines();
    }
    // E2E drill finding: an existing but read-only destination
    // (dirty exFAT remount, wrong permissions) must fail HERE, in the
    // operator's language and naming the root — not as a raw os-error
    // mid-newday.
    for root in workflow_roots(req) {
        if root.is_dir() && !dir_writable(&root) {
            return Err(WorkflowError(crate::strings::trf(
                "engine.readonly_destination",
                &[("root", &root.display().to_string())],
            )));
        }
    }
    ensure_doctor_ok(
        Some(&req.root.to_string_lossy()),
        req.root2
            .as_ref()
            .map(|r| r.to_string_lossy().to_string())
            .as_deref(),
        Some(&req.source.to_string_lossy()),
    )?;
    let shootday = shootday_slug(&req.date, &req.episode_block, &req.day, &req.unit)?;
    let requested_roll = req.roll.clone();
    req.roll = resolve_roll(
        &req.project.layout,
        &req.project.roll,
        &req.roll,
        &req.root,
        req.root2.as_deref(),
        &shootday,
        &req.camera,
        &req.media_kind,
    );
    req.new_roll_mode(&requested_roll);

    let roots = workflow_roots(req);

    // Preflight: refuse before any write if the card does not fit a destination
    // (B08: rel+tamaño para acreditar solo lo reutilizable; B09: el clip más
    // grande decide el veredicto FAT32 bloqueante).
    let source_files = strict_file_sizes(&req.source)?;
    ensure_source_fits(
        &req.project.layout,
        &roots,
        &shootday,
        &req.roll,
        &req.media_kind,
        &source_files,
    )?;

    if let Some(path) = &req.claim {
        warn_claim(crate::undo::save_claim(
            &intake_claim(req, &roots, &shootday),
            path,
        ));
    }

    let mut newday_output = "(skipped)".to_string();
    if !req.skip_newday {
        let mut sections = Vec::new();
        for root in &roots {
            let slug = offload::newday(
                &req.project.layout,
                &req.project.cameras,
                root,
                &req.date,
                &req.episode_block,
                &req.day,
                &req.unit,
                false,
            )
            .map_err(|e| WorkflowError(e.to_string()))?;
            sections.push(format!(
                "### root: {}\nJornada: {slug}\nCreada en 01_PRODUCTION y 02_DAILIES.",
                root.display()
            ));
        }
        newday_output = sections.join("\n\n");
    }

    let mut verified_md5 = BTreeMap::new();
    let mut copy_output = "(skipped)".to_string();
    if req.copy_plan_b {
        let summary = offload::ingest_with_md5(
            &offload::IngestRequest {
                root: req.root.clone(),
                root2: req.root2.clone(),
                shootday: shootday.clone(),
                camera: req.camera.clone(),
                roll: Some(req.roll.clone()),
                source: req.source.clone(),
                layout: "netflix-fi".into(),
                media_kind: req.media_kind.clone(),
                dry_run: false,
                // NUNCA derivar overwrite
                // de `force`. Los presets llevan force:true (regenerar reportes);
                // si armara overwrite, re-ingestar un roll con contenido distinto
                // pisaria la OCF sellada en ambos destinos sin aviso — y la
                // tarjeta origen puede estar ya formateada. Re-ingestas identicas
                // siguen siendo idempotentes ("ya existe, hash ok"); las distintas
                // fallan con "existe distinto" y el operador decide a mano.
                overwrite: false,
                parallel_destinations: req.root2.is_some(),
                verify_source: req.verify_source,
                no_resume: false,
                project: req.project.clone(),
            },
            req.asc_mhl.then_some(&mut verified_md5),
        )
        .map_err(|e| WorkflowError(e.to_string()))?;
        if let Some(path) = &req.claim {
            warn_claim(crate::undo::update_claim(path, |claim| {
                claim.manifests = summary.manifests.clone()
            }));
        }
        if summary.failed > 0 {
            let mut message = crate::strings::trf(
                "engine.copy_failures",
                &[("n", &summary.failed.to_string())],
            );
            // The count alone sends the operator to open a manifest.
            if let Some(cause) = &summary.first_failure {
                message.push('\n');
                message.push_str(cause);
            }
            return Err(WorkflowError(message));
        }
        copy_output = format!(
            "mode   : {}\ncopied : {}\nskipped: {}\nfailed : {}\ntotal_bytes: {}\n{}",
            summary.mode,
            summary.copied,
            summary.skipped,
            summary.failed,
            summary.total_bytes,
            summary
                .manifests
                .iter()
                .map(|m| format!("manifest: {}", m.display()))
                .collect::<Vec<_>>()
                .join("\n")
        );
    }

    let mut asc_mhl_output = "(skipped)".to_string();
    if req.asc_mhl {
        let seal = |root: &Path| -> Result<String> {
            let roll_dir = production_roll_dir(
                &req.project.layout,
                root,
                &shootday,
                &req.roll,
                &req.media_kind,
            );
            if !roll_dir.exists() {
                return Err(WorkflowError(format!(
                    "cannot create ASC MHL; roll dir missing: {}",
                    roll_dir.display()
                )));
            }
            let section = {
                let created = ascmhl::create_for_intake(
                    &roll_dir,
                    &req.roll,
                    &req.project.ascmhl_author,
                    &verified_md5,
                )
                .map_err(|e| WorkflowError(e.to_string()))?;
                let verified = ascmhl::verify(&roll_dir, &req.roll, None)
                    .map_err(|e| WorkflowError(e.to_string()))?;
                if !verified.clean() {
                    return Err(WorkflowError(format!(
                        "ASC MHL verify failed on {}: missing={} mismatch={} size={} extra={}",
                        roll_dir.display(),
                        verified.missing,
                        verified.mismatch,
                        verified.size_mismatch,
                        verified.extra
                    )));
                }
                format!(
                    "### root: {}\nASC MHL OK\nmhl: {}\nfiles: {}\nbytes: {}\n\nASC MHL VERIFY\nOK: {}  MISSING: 0  MISMATCH: 0  SIZE_MISMATCH: 0  EXTRA: 0",
                    root.display(),
                    created.mhl.display(),
                    created.files,
                    created.bytes,
                    verified.ok
                )
            };
            Ok(section)
        };
        // Finish both independent verifications, then report in root order.
        asc_mhl_output = if let [primary, backup] = roots.as_slice() {
            std::thread::scope(|scope| {
                let other = scope.spawn(|| seal(backup));
                let first = seal(primary);
                let second = other.join().expect("MHL verification worker panicked");
                Ok::<_, WorkflowError>([first?, second?].join("\n\n"))
            })?
        } else {
            seal(&req.root)?
        };
    }

    if req.media_kind == "sound" {
        let mut logs = Vec::new();
        for root in &roots {
            logs.push(write_sound_log(
                req,
                &shootday,
                &newday_output,
                &copy_output,
                &asc_mhl_output,
                root,
            )?);
        }
        return Ok(CardIntakeOutcome {
            shootday,
            roll: req.roll.clone(),
            logs,
            report_base: None,
            report_html: None,
            proxies_generated: false,
        });
    }

    // camera: fallback report on every root
    let mut fallback_sections = Vec::new();
    for root in &roots {
        let result = report::build_report(&report::ReportRequest {
            source: req.source.clone(),
            output: None,
            root: Some(root.clone()),
            shootday: shootday.clone(),
            camera: req.camera.clone(),
            roll: req.roll.clone(),
            project: req.project.name.clone(),
            pdf: req.pdf,
            no_thumbnails: false,
            force: req.force,
            limit: None,
            expected_width: req.expected_width,
            expected_height: req.expected_height,
            expected_fps: req.expected_fps,
            layout: req.project.layout.clone(),
            no_color_metadata: false,
            color: Some(req.project.color.clone()),
        })
        .map_err(WorkflowError)?;
        fallback_sections.push(format!(
            "### root: {}\nReport OK\nclips: {}\nhtml: {}\ndata: {}",
            root.display(),
            result.media_count,
            result.html.display(),
            result.data.display()
        ));
    }
    let fallback_output = fallback_sections.join("\n\n");

    let mut validations = Vec::new();
    for root in &roots {
        validations.push((
            root.clone(),
            validate_report(&req.project.layout, root, &shootday, &req.camera, &req.roll)?,
        ));
    }

    let mut proxy_output = "(skipped)".to_string();
    if req.make_proxies {
        let mut sections = Vec::new();
        for root in &roots {
            let roll_source = production_roll_dir(
                &req.project.layout,
                root,
                &shootday,
                &req.roll,
                &req.media_kind,
            );
            let source = if roll_source.exists() {
                roll_source
            } else {
                req.source.clone()
            };
            let result = proxy::build_proxies(&proxy::ProxyRequest {
                root: root.clone(),
                shootday: shootday.clone(),
                camera: req.camera.clone(),
                roll: req.roll.clone(),
                source: Some(source),
                profile: req.proxy_profile.clone(),
                fps: 25,
                force: req.force,
                limit: None,
                layout: req.project.layout.clone(),
                dailies: req.project.dailies.clone(),
            })
            .map_err(WorkflowError)?;
            let profile_lines: Vec<String> = result
                .results
                .iter()
                .map(|item| {
                    format!(
                        "{}_output: {}\n{}_ok: {}/{}",
                        item.profile,
                        item.output.display(),
                        item.profile,
                        item.ok,
                        item.count
                    )
                })
                .collect();
            sections.push(format!(
                "### root: {}\nProxy OK\nclips: {}\n{}",
                root.display(),
                result.files,
                profile_lines.join("\n")
            ));
        }
        proxy_output = sections.join("\n\n");
    }

    let mut logs = Vec::new();
    for (root, validation) in &validations {
        logs.push(write_card_log(
            req,
            &shootday,
            validation,
            &newday_output,
            &copy_output,
            &asc_mhl_output,
            &fallback_output,
            &proxy_output,
            root,
        )?);
    }
    let primary_validation = &validations[0].1;
    Ok(CardIntakeOutcome {
        shootday,
        roll: req.roll.clone(),
        logs,
        report_base: primary_validation["base"].as_str().map(str::to_string),
        report_html: primary_validation["html"].as_str().map(str::to_string),
        proxies_generated: req.make_proxies,
    })
}

// ---------- standalone day-level proxies ----------

pub struct MakeProxiesRequest {
    pub root: PathBuf,
    pub root2: Option<PathBuf>,
    pub date: String,
    pub episode_block: String,
    pub day: String,
    pub unit: String,
    pub profile: String,
    pub force: bool,
    /// Active project profile (cornerstone 16.D): its roll grammar parses the
    /// rolls already on disk. Defaults to the neutral seed.
    pub project: Project,
}

pub struct MakeProxiesOutcome {
    pub shootday: String,
    pub rolls: usize,
    pub clips_ok: usize,
}

/// Generate video proxies for every standard camera roll already on disk for the
/// shootday, on each assigned root. Independent of card-intake: it reads the
/// verified copy in `Camera_Media/<roll>` (never the card) and writes only to
/// `02_DAILIES/.../PROXIES_EDITORIAL`/`DAILIES_REVIEW`. Prints per-roll progress
/// so the app's background job streams it.
pub fn run_make_proxies(req: &MakeProxiesRequest) -> Result<MakeProxiesOutcome> {
    let shootday = shootday_slug(&req.date, &req.episode_block, &req.day, &req.unit)?;
    let mut roots = vec![req.root.clone()];
    if let Some(root2) = &req.root2 {
        if !root2.as_os_str().is_empty() {
            roots.push(root2.clone());
        }
    }
    let mut rolls_done = 0usize;
    let mut clips_ok = 0usize;
    for root in &roots {
        let rolls = day_camera_rolls(&req.project.layout, &req.project.roll, root, &shootday);
        if rolls.is_empty() {
            println!("AVISO: sin rolls de camara en {}", root.display());
            continue;
        }
        for (camera, roll) in rolls {
            let roll_dir =
                production_roll_dir(&req.project.layout, root, &shootday, &roll, "camera");
            println!(
                "PASO: proxys {camera}/{roll} ({}) en {}",
                req.profile,
                root.display()
            );
            let result = proxy::build_proxies(&proxy::ProxyRequest {
                root: root.clone(),
                shootday: shootday.clone(),
                camera: camera.clone(),
                roll: roll.clone(),
                source: Some(roll_dir),
                profile: req.profile.clone(),
                fps: 25,
                force: req.force,
                limit: None,
                layout: req.project.layout.clone(),
                dailies: req.project.dailies.clone(),
            })
            .map_err(WorkflowError)?;
            for item in &result.results {
                println!(
                    "  {}: {}/{} -> {}",
                    item.profile,
                    item.ok,
                    item.count,
                    item.output.display()
                );
                clips_ok += item.ok;
            }
            rolls_done += 1;
        }
    }
    Ok(MakeProxiesOutcome {
        shootday,
        rolls: rolls_done,
        clips_ok,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    // ---- fastest-disk-first ----

    #[test]
    fn probe_write_speed_measures_and_cleans_up() {
        let tmp = tempfile::tempdir().unwrap();
        let speed = probe_write_speed_with(tmp.path(), 1024 * 1024, 0);
        assert!(speed.unwrap() > 0.0, "expected a positive MB/s");
        let leftovers: Vec<_> = std::fs::read_dir(tmp.path()).unwrap().collect();
        assert!(leftovers.is_empty(), "probe file must be cleaned up");
    }

    #[test]
    fn probe_write_speed_returns_none_on_missing_root() {
        assert!(probe_write_speed_with(Path::new("/no/existe/root"), 1024, 0).is_none());
    }

    #[test]
    fn probe_write_speed_skips_below_min_free() {
        let tmp = tempfile::tempdir().unwrap();
        assert!(probe_write_speed_with(tmp.path(), 1024, u64::MAX).is_none());
    }

    #[test]
    fn order_roots_swaps_when_backup_is_clearly_faster() {
        let a = PathBuf::from("/Volumes/A");
        let b = PathBuf::from("/Volumes/B");
        let decision = order_roots_by_speed_with(a.clone(), Some(b.clone()), false, None, |root| {
            if root == a.as_path() {
                Some(50.0)
            } else {
                Some(100.0)
            }
        });
        assert!(decision.swapped);
        assert_eq!(decision.root, b);
        assert_eq!(decision.root2, Some(a));
        assert!(
            decision.reason.contains("mas rapido"),
            "{}",
            decision.reason
        );
    }

    #[test]
    fn order_roots_keeps_order_inside_swap_margin() {
        let a = PathBuf::from("/Volumes/A");
        let b = PathBuf::from("/Volumes/B");
        // 110 vs 100 is inside the 15% margin: order kept.
        let decision = order_roots_by_speed_with(a.clone(), Some(b.clone()), false, None, |root| {
            if root == a.as_path() {
                Some(100.0)
            } else {
                Some(110.0)
            }
        });
        assert!(!decision.swapped);
        assert_eq!(decision.root, a);
    }

    #[test]
    fn order_roots_keep_order_flag_skips_probing() {
        let decision = order_roots_by_speed_with(
            PathBuf::from("/Volumes/A"),
            Some(PathBuf::from("/Volumes/B")),
            true,
            None,
            |_| panic!("keep-root-order must not probe"),
        );
        assert!(!decision.swapped);
        assert!(decision.reason.contains("--keep-root-order"));
    }

    #[test]
    fn order_roots_keeps_order_when_probe_unavailable() {
        let decision = order_roots_by_speed_with(
            PathBuf::from("/Volumes/A"),
            Some(PathBuf::from("/Volumes/B")),
            false,
            None,
            |root| {
                if root == Path::new("/Volumes/A") {
                    None
                } else {
                    Some(500.0)
                }
            },
        );
        assert!(!decision.swapped);
        assert!(
            decision.reason.contains("sonda no disponible"),
            "{}",
            decision.reason
        );
    }

    #[test]
    fn order_roots_skips_probe_when_source_overlaps_a_root() {
        // Transposed form fields: the card must NEVER be probed (probing writes).
        let decision = order_roots_by_speed_with(
            PathBuf::from("/Volumes/A"),
            Some(PathBuf::from("/Volumes/B")),
            false,
            Some(Path::new("/Volumes/B/card_subdir")),
            |_| panic!("overlapping source must not probe"),
        );
        assert!(!decision.swapped);
        assert!(decision.reason.contains("solapa"), "{}", decision.reason);
    }

    #[test]
    fn source_total_bytes_sums_real_files() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(tmp.path().join("a.mxf"), vec![0u8; 1000]).unwrap();
        std::fs::write(tmp.path().join("b.mov"), vec![0u8; 2345]).unwrap();
        // Hidden/system junk is not copied, so it must not count.
        std::fs::write(tmp.path().join(".DS_Store"), vec![0u8; 9999]).unwrap();
        assert_eq!(source_total_bytes(tmp.path()), 3345);
    }

    #[cfg(unix)]
    #[test]
    fn source_byte_stats_rejects_symlinked_media() {
        use std::os::unix::fs::symlink;

        let tmp = tempfile::tempdir().unwrap();
        let outside = tempfile::NamedTempFile::new().unwrap();
        symlink(outside.path(), tmp.path().join("external.mxf")).unwrap();

        let err = strict_file_sizes(tmp.path()).unwrap_err();
        assert!(err.0.contains("symlink rechazado"), "{}", err.0);
    }

    #[cfg(unix)]
    #[test]
    fn existing_reusable_bytes_rejects_symlinked_destination_entry() {
        use std::os::unix::fs::symlink;

        let tmp = tempfile::tempdir().unwrap();
        let roll = tmp.path().join("roll");
        std::fs::create_dir(&roll).unwrap();
        let outside = tempfile::NamedTempFile::new().unwrap();
        symlink(outside.path(), roll.join("external.mxf")).unwrap();

        let err = existing_reusable_bytes(&roll, &[]).unwrap_err();
        assert!(err.0.contains("symlink rechazado"), "{}", err.0);
    }

    #[test]
    fn file_size_capability_distinguishes_known_and_unknown_filesystems() {
        assert_eq!(
            file_size_capability(Some("apfs")),
            FileSizeCapability::Supported
        );
        assert_eq!(
            file_size_capability(Some("exfat")),
            FileSizeCapability::Supported
        );
        assert_eq!(
            file_size_capability(Some("ntfs")),
            FileSizeCapability::Supported
        );
        assert_eq!(
            file_size_capability(Some("fuseblk")),
            FileSizeCapability::Unknown
        );
        assert_eq!(file_size_capability(None), FileSizeCapability::Unknown);
        assert_eq!(
            file_size_capability(Some("vfat")),
            FileSizeCapability::Unsupported {
                max_bytes: FAT32_SAFE_CEILING
            }
        );
    }

    #[test]
    fn unknown_filesystem_blocks_only_clips_above_fat32_ceiling() {
        assert!(file_size_verdict(FileSizeCapability::Unknown, FAT32_SAFE_CEILING).is_ok());
        let err =
            file_size_verdict(FileSizeCapability::Unknown, FAT32_SAFE_CEILING + 1).unwrap_err();
        assert!(err.contains("no se pudo verificar"), "{err}");
    }

    #[test]
    fn unknown_filesystem_plan_is_null_and_visibly_unverified() {
        let mut entry = json!({});
        apply_file_size_plan_fields(&mut entry, Some("fuseblk"), FAT32_SAFE_CEILING + 1);
        assert!(entry["largest_file_fits"].is_null());
        assert!(entry["filesystem_unverified"]
            .as_str()
            .is_some_and(|reason| reason.contains("no se pudo verificar")));
    }

    #[test]
    fn ensure_source_fits_blocks_oversized_clip_on_unknown_fuse() {
        let tmp = tempfile::tempdir().unwrap();
        let files = vec![("CLIP/oversized.mxf".to_string(), FAT32_SAFE_CEILING + 1)];
        let err = ensure_source_fits_with_fstype(
            &LayoutSpec::default(),
            &[tmp.path().to_path_buf()],
            "20260617_EP_Day_MU",
            "C1_A001",
            "camera",
            &files,
            |_| Some("fuseblk".to_string()),
        )
        .unwrap_err();
        assert!(err.0.contains("no se pudo verificar"), "{}", err.0);
    }

    #[test]
    fn ensure_source_fits_blocks_oversized_clip_on_known_fat32() {
        let tmp = tempfile::tempdir().unwrap();
        let files = vec![("CLIP/oversized.mxf".to_string(), FAT32_SAFE_CEILING + 1)];
        let err = ensure_source_fits_with_fstype(
            &LayoutSpec::default(),
            &[tmp.path().to_path_buf()],
            "20260617_EP_Day_MU",
            "C1_A001",
            "camera",
            &files,
            |_| Some("vfat".to_string()),
        )
        .unwrap_err();
        assert!(err.0.contains("admite como máximo"), "{}", err.0);
    }

    #[test]
    fn ensure_source_fits_aborts_when_card_exceeds_free_space() {
        let tmp = tempfile::tempdir().unwrap();
        let roots = vec![tmp.path().to_path_buf()];
        // Confirm we can read free space here (the branch only fires when known).
        assert!(
            dir_free_bytes(tmp.path()).is_some(),
            "statvfs on a real dir"
        );
        // A card larger than any real disk never fits (no existing roll to credit).
        let huge = vec![("CLIP/huge.mxf".to_string(), u64::MAX / 2)];
        let layout = LayoutSpec::default();
        let err = ensure_source_fits(
            &layout,
            &roots,
            "20260617_EP_Day_MU",
            "C1_A001",
            "camera",
            &huge,
        )
        .unwrap_err();
        assert!(err.0.contains("no cabe"), "{}", err.0);
        // A zero-byte card always fits.
        assert!(ensure_source_fits(
            &layout,
            &roots,
            "20260617_EP_Day_MU",
            "C1_A001",
            "camera",
            &[]
        )
        .is_ok());
    }

    /// Auditoría B08-A: el root del PRIMER ingest aún no existe — antes
    /// statvfs fallaba con ENOENT y el guard se saltaba entero (fail-open):
    /// una tarjeta imposible "cabía" en un disco lleno. Ahora se mide el
    /// ancestro existente más cercano y la tarjeta imposible se rechaza.
    #[test]
    fn ensure_source_fits_measures_the_nearest_existing_ancestor() {
        let tmp = tempfile::tempdir().unwrap();
        let missing_root = tmp.path().join("PROYECTO_NUEVO").join("DEMO_FILM");
        assert!(!missing_root.exists());
        let huge = vec![("CLIP/huge.mxf".to_string(), u64::MAX / 2)];
        let err = ensure_source_fits(
            &LayoutSpec::default(),
            &[missing_root],
            "20260617_EP_Day_MU",
            "C1_A001",
            "camera",
            &huge,
        )
        .unwrap_err();
        assert!(err.0.contains("no cabe"), "{}", err.0);
    }

    /// Auditoría B08-B: el crédito de bytes existentes solo puede contar lo
    /// que este re-ingest REUTILIZARÁ (mismo rel + mismo tamaño). Bytes de
    /// otra tarjeta bajo el mismo roll no se liberan al copiar y acreditarlos
    /// garantizaba un ENOSPC a mitad de tarjeta.
    #[test]
    fn existing_reusable_bytes_credits_only_matching_rel_and_size() {
        let tmp = tempfile::tempdir().unwrap();
        let roll = tmp.path().join("roll");
        std::fs::create_dir_all(roll.join("CLIP")).unwrap();
        std::fs::write(roll.join("CLIP/match.mxf"), vec![0u8; 1000]).unwrap();
        std::fs::write(roll.join("CLIP/other_card.mxf"), vec![0u8; 5000]).unwrap();
        std::fs::write(roll.join("CLIP/wrong_size.mxf"), vec![0u8; 10]).unwrap();
        let source = vec![
            ("CLIP/match.mxf".to_string(), 1000u64),
            ("CLIP/wrong_size.mxf".to_string(), 999u64),
            ("CLIP/new.mxf".to_string(), 777u64),
        ];
        assert_eq!(existing_reusable_bytes(&roll, &source).unwrap(), 1000);
        assert_eq!(
            existing_reusable_bytes(&tmp.path().join("no-existe"), &source).unwrap(),
            0
        );
    }

    /// Auditoría B09: veredicto por-archivo BLOQUEANTE en el guard. En un
    /// filesystem sin tope (apfs/ext4/tmp del runner) un clip enorme no debe
    /// inventar una falsa alarma de cap — solo la de espacio libre.
    #[test]
    fn ensure_source_fits_does_not_false_alarm_the_per_file_cap() {
        let tmp = tempfile::tempdir().unwrap();
        let err = ensure_source_fits(
            &LayoutSpec::default(),
            &[tmp.path().to_path_buf()],
            "20260617_EP_Day_MU",
            "C1_A001",
            "camera",
            &[("CLIP/huge.mxf".to_string(), u64::MAX / 2)],
        )
        .unwrap_err();
        assert!(
            err.0.contains("no cabe") && !err.0.contains("por archivo"),
            "en un FS sin tope el error debe ser el de espacio, no el de cap: {}",
            err.0
        );
    }

    #[test]
    fn validate_report_requires_manifest_json_and_listed_artifacts() {
        let tmp = tempfile::tempdir().unwrap();
        let shootday = "20260617_EP_Day_MU";
        let base = report_dir(
            &LayoutSpec::default(),
            tmp.path(),
            shootday,
            "C1",
            "C1_A001",
            "camera",
        )
        .join("CameraReport");
        let data_dir = base.join("Report Data");
        std::fs::create_dir_all(&data_dir).unwrap();
        std::fs::write(base.join("index.html"), "<html></html>").unwrap();
        std::fs::write(
            data_dir.join("data.json"),
            r#"{"media":[],"mediaCount":0,"summary":{}}"#,
        )
        .unwrap();
        std::fs::write(data_dir.join("resolve_metadata.csv"), "a\n").unwrap();
        std::fs::write(data_dir.join("resolve_metadata.ale"), "a\n").unwrap();
        std::fs::write(data_dir.join("alias_map.csv"), "a\n").unwrap();
        std::fs::write(data_dir.join("resolve_metadata.xml"), "<r/>\n").unwrap();

        let missing = validate_report(
            &LayoutSpec::default(),
            tmp.path(),
            shootday,
            "C1",
            "C1_A001",
        )
        .unwrap_err();
        assert!(missing.0.contains("manifest.json"), "{}", missing.0);

        std::fs::write(
            data_dir.join("manifest.json"),
            r#"{"reportName":"fixture","createdAt":"test","artifacts":[{"kind":"data","rel":"Report Data/data.json"}]}"#,
        )
        .unwrap();
        let ok = validate_report(
            &LayoutSpec::default(),
            tmp.path(),
            shootday,
            "C1",
            "C1_A001",
        )
        .unwrap();
        assert!(ok["manifest"].as_str().unwrap().ends_with("manifest.json"));

        std::fs::write(
            data_dir.join("manifest.json"),
            r#"{"reportName":"fixture","createdAt":"test","artifacts":[{"kind":"data","rel":"../escape"}]}"#,
        )
        .unwrap();
        let unsafe_rel = validate_report(
            &LayoutSpec::default(),
            tmp.path(),
            shootday,
            "C1",
            "C1_A001",
        )
        .unwrap_err();
        assert!(
            unsafe_rel.0.contains("unsafe manifest rel path"),
            "{}",
            unsafe_rel.0
        );
    }
}
