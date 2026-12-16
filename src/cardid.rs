//! Camera-card identification by on-card structure (2026-07-06).
//!
//! Identifies WHOSE card a source folder is — Sony, Panasonic, Canon, RED,
//! ARRI, Blackmagic, DJI, GoPro, a generic DCF stills camera or an audio
//! recorder — from its folder markers, signature files and clip naming,
//! BEFORE a byte is copied. Signatures are cross-checked against
//! manufacturer docs, the PRONOM format registry, Adobe's XMP toolkit and
//! four open-source offload tools; see the table below.
//!
//! Two consumers:
//! - the pre-ingest plan shows the identified SOURCE to the operator
//!   ("Sony · XAVC S"), catching a wrong card before ingest;
//! - the destination warning names the vendor when the
//!   DESTINATION looks like a card (roles probably reversed).
//!
//! Identification is INFORMATION, never a gate: unknown stays silent and
//! nothing ever blocks on it. Structure markers rank above loose file
//! extensions (more reliable, per every tool surveyed).

use std::path::Path;

/// What a source folder was identified as.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CardId {
    /// Manufacturer, when the structure pins one down. `None` for the
    /// vendor-neutral signatures (AVCHD, generic DCF, audio recorders).
    pub vendor: Option<&'static str>,
    /// Recording format family ("XAVC S", "P2", "REDCODE", "BRAW", …).
    pub format: &'static str,
    /// The actual marker found, for saying WHY ("XDROOT", "LASTCLIP.TXT",
    /// "DCIM/100GOPRO", "A003C031_190321_R42L.mxf").
    pub marker: String,
}

impl CardId {
    fn known(vendor: &'static str, format: &'static str, marker: impl Into<String>) -> Self {
        Self {
            vendor: Some(vendor),
            format,
            marker: marker.into(),
        }
    }

    fn generic(format: &'static str, marker: impl Into<String>) -> Self {
        Self {
            vendor: None,
            format,
            marker: marker.into(),
        }
    }

    /// One operator-facing line: "Sony · XAVC S" or just the format for
    /// vendor-neutral hits. Product/format names are trade terms and stay
    /// untranslated (same policy as "exFAT/APFS" inside the A8 warning).
    pub fn label(&self) -> String {
        match self.vendor {
            Some(vendor) => format!("{vendor} · {}", self.format),
            None => self.format.to_string(),
        }
    }
}

/// Video/cinema extensions that veto the "audio recorder" verdict and count
/// as loose cinema clips. Mirrors the collect set of the tools surveyed.
const VIDEO_EXTENSIONS: [&str; 10] = [
    "braw", "r3d", "ari", "arx", "mxf", "mov", "mp4", "mts", "m2ts", "crm",
];

/// Sorted top-level entries, hidden/AppleDouble junk skipped. `None` when
/// the directory cannot be read (never guess over an unreadable source).
fn sorted_entries(dir: &Path) -> Option<(Vec<String>, Vec<String>)> {
    let mut dirs = Vec::new();
    let mut files = Vec::new();
    for entry in std::fs::read_dir(dir).ok()?.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if name.starts_with('.') || name.starts_with("._") {
            continue;
        }
        match entry.file_type() {
            Ok(t) if t.is_dir() => dirs.push(name),
            Ok(t) if t.is_file() => files.push(name),
            _ => {}
        }
    }
    dirs.sort();
    files.sort();
    Some((dirs, files))
}

fn has_dir(dirs: &[String], name: &str) -> bool {
    dirs.iter().any(|d| d.eq_ignore_ascii_case(name))
}

fn has_file(files: &[String], name: &str) -> bool {
    files.iter().any(|f| f.eq_ignore_ascii_case(name))
}

fn extension_of(name: &str) -> String {
    Path::new(name)
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default()
}

/// ARRI clip naming: `<Cam><Reel 3d>C<Clip 3d>_<YYMMDD>_<CameraID>` — e.g.
/// `A003C031_190321_R42L`. ALEXA cards have NO marker folder (clips sit
/// flat in the root under ARRI UDF), so the naming pattern IS the signature.
fn is_arri_clip_name(stem: &str) -> bool {
    let b = stem.as_bytes();
    b.len() >= 16
        && b[0].is_ascii_uppercase()
        && b[1..4].iter().all(u8::is_ascii_digit)
        && b[4] == b'C'
        && b[5..8].iter().all(u8::is_ascii_digit)
        && b[8] == b'_'
        && b[9..15].iter().all(u8::is_ascii_digit)
        && b[15] == b'_'
}

/// DCF subdirectory: three digits + five freely-chosen filename characters
/// (JEITA CP-3461); "100MSDCF", "100CANON", "100MEDIA", "100ABCDE"…
fn is_dcf_subdir(name: &str) -> bool {
    let b = name.as_bytes();
    b.len() == 8 && b[..3].iter().all(u8::is_ascii_digit)
}

/// Identify the DCIM flavor from its first recognizable subdirectory.
fn identify_dcim(dir: &Path, dcim_name: &str) -> CardId {
    let generic = CardId::generic("DCIM", dcim_name);
    let Some((subdirs, _)) = sorted_entries(&dir.join(dcim_name)) else {
        return generic;
    };
    for sub in &subdirs {
        let upper = sub.to_ascii_uppercase();
        let marker = format!("{dcim_name}/{sub}");
        if upper.ends_with("GOPRO") {
            return CardId::known("GoPro", "DCIM", marker);
        }
        if upper.starts_with("DJI_") || (is_dcf_subdir(sub) && upper.ends_with("MEDIA")) {
            return CardId::known("DJI", "DCIM", marker);
        }
        if is_dcf_subdir(sub) && upper.ends_with("MSDCF") {
            return CardId::known("Sony", "DCIM", marker);
        }
        if is_dcf_subdir(sub) && upper.ends_with("CANON") {
            return CardId::known("Canon", "DCIM", marker);
        }
    }
    match subdirs.iter().find(|s| is_dcf_subdir(s)) {
        Some(sub) => CardId::generic("DCIM", format!("{dcim_name}/{sub}")),
        None => generic,
    }
}

/// Is `dir` the INTERIOR of a camera card? Walks up to `max_levels`
/// ancestors; if `dir` itself does not identify as a card but an ancestor
/// does, the source is a subfolder of that card — the classic operator slip
/// of picking "where the clips are" in Finder (`PRIVATE/M4ROOT/CLIP`,
/// `CONTENTS/VIDEO`) as the ingest source. Copying an interior verifies
/// perfectly and still LOSES material: sidecar XMLs, proxies, thumbnails —
/// or, on P2, the entire audio (separate MXF essence). Returns the card
/// root and its identification so the plan can warn with names. Warning
/// only — a deliberate partial re-ingest stays possible.
pub fn card_ancestor(dir: &Path, max_levels: usize) -> Option<(std::path::PathBuf, CardId)> {
    if identify_card(dir).is_some() {
        return None; // the source IS the card root — correctly assigned
    }
    let mut current = dir;
    for _ in 0..max_levels {
        current = current.parent()?;
        if let Some(id) = identify_card(current) {
            return Some((current.to_path_buf(), id));
        }
    }
    None
}

/// Identify a camera card from its top-level structure. `None` = not a card
/// (or unreadable) — callers stay silent, identification never blocks.
pub fn identify_card(dir: &Path) -> Option<CardId> {
    let (dirs, files) = sorted_entries(dir)?;

    // Anti-signatures first: a backup disk NEVER identifies as a card, even
    // with a DCIM copied somewhere inside (never scan a backup as footage).
    let is_backup = |name: &str| {
        name == "Backups.backupdb"
            || name.ends_with(".sparsebundle")
            || name.ends_with(".backupbundle")
    };
    if dirs.iter().chain(files.iter()).any(|n| is_backup(n)) {
        return None;
    }

    // --- Structure markers (most reliable, checked before extensions) ---
    if has_dir(&dirs, "XDROOT") {
        return Some(CardId::known("Sony", "XAVC/XDCAM", "XDROOT"));
    }
    if has_file(&files, "DISCMETA.XML") {
        return Some(CardId::known("Sony", "XDCAM", "DISCMETA.XML"));
    }
    if has_dir(&dirs, "PRIVATE") {
        let (private_dirs, _) = sorted_entries(&dir.join("PRIVATE")).unwrap_or_default();
        if has_dir(&private_dirs, "M4ROOT") {
            return Some(CardId::known("Sony", "XAVC S", "PRIVATE/M4ROOT"));
        }
        if has_dir(&private_dirs, "AVCHD") {
            return Some(CardId::generic("AVCHD", "PRIVATE/AVCHD"));
        }
    }
    if has_dir(&dirs, "BPAV") {
        return Some(CardId::known("Sony", "XDCAM EX", "BPAV"));
    }
    if has_dir(&dirs, "MP_ROOT") {
        return Some(CardId::known("Sony", "MP4", "MP_ROOT"));
    }
    if has_file(&files, "LASTCLIP.TXT") {
        return Some(CardId::known("Panasonic", "P2", "LASTCLIP.TXT"));
    }
    if has_dir(&dirs, "CONTENTS") {
        let (contents, _) = sorted_entries(&dir.join("CONTENTS")).unwrap_or_default();
        if let Some(clips) = contents
            .iter()
            .find(|d| d.to_ascii_uppercase().starts_with("CLIPS"))
        {
            return Some(CardId::known("Canon", "XF", format!("CONTENTS/{clips}")));
        }
        if has_dir(&contents, "VIDEO") && has_dir(&contents, "AUDIO") {
            return Some(CardId::known("Panasonic", "P2", "CONTENTS/VIDEO+AUDIO"));
        }
    }
    if has_dir(&dirs, "BDMV") {
        return Some(CardId::generic("AVCHD", "BDMV"));
    }
    if let Some(red) = dirs.iter().find(|d| {
        let upper = d.to_ascii_uppercase();
        upper.ends_with(".RDM") || upper.ends_with(".RDC")
    }) {
        return Some(CardId::known("RED", "REDCODE", red.clone()));
    }

    // --- Loose clip files in the root (marker-less cameras) ---
    for file in &files {
        let stem = Path::new(file)
            .file_stem()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_default();
        match extension_of(file).as_str() {
            "braw" => return Some(CardId::known("Blackmagic", "BRAW", file.clone())),
            "r3d" => return Some(CardId::known("RED", "REDCODE", file.clone())),
            "ari" | "arx" => return Some(CardId::known("ARRI", "ARRIRAW", file.clone())),
            "crm" => return Some(CardId::known("Canon", "Cinema RAW Light", file.clone())),
            "mxf" if is_arri_clip_name(&stem) => {
                return Some(CardId::known("ARRI", "MXF", file.clone()));
            }
            _ => {}
        }
    }

    // --- DCIM (any DCF camera; flavor from the subdirectory naming) ---
    if let Some(dcim) = dirs.iter().find(|d| d.eq_ignore_ascii_case("DCIM")) {
        return Some(identify_dcim(dir, dcim));
    }

    // --- Audio recorder: loose broadcast WAVs and NO video anywhere in the
    // root (a mixed work folder must not identify) ---
    let has_wav = files.iter().any(|f| extension_of(f) == "wav");
    let has_video = files
        .iter()
        .any(|f| VIDEO_EXTENSIONS.contains(&extension_of(f).as_str()));
    if has_wav && !has_video {
        let first = files
            .iter()
            .find(|f| extension_of(f) == "wav")
            .cloned()
            .unwrap_or_default();
        return Some(CardId::generic("WAV", first));
    }

    None
}
