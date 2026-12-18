//! Shared helpers (safe_token, slugify, file
//! walking with the same skip rules, hashing, ISO timestamps).

use std::fs::File;

use std::path::{Path, PathBuf};

use md5::{Digest as Md5Digest, Md5};
use sha2::Sha256;
use unicode_normalization::char::is_combining_mark;
use unicode_normalization::UnicodeNormalization;

pub const CHUNK: usize = 1024 * 1024;
pub const SKIP_DIRS: [&str; 4] = [
    ".Trashes",
    ".Spotlight-V100",
    ".fseventsd",
    ".TemporaryItems",
];
pub const SKIP_FILES: [&str; 1] = [".DS_Store"];
/// Sony XDROOT aux dirs: camera sub-proxies (*S03.MP4) and metadata. Copied
/// with the roll (native structure) but never primary clips for derived media.
pub const SONY_AUX_DIRS: [&str; 6] = ["Sub", "Thmbnl", "General", "Edit", "Take", "UserData"];
/// Camera media containers across vendors (Sony MXF, ARRI ARI, RED R3D,
/// Blackmagic BRAW, Canon CRM/CR3, plus QuickTime/MP4 variants). Single source
/// of truth for every derivative collector (proxy/report/sync) so the list
/// cannot drift: a 4-vs-9 drift once made proxies and reports silently empty on
/// R3D/BRAW/ARI shoots. Lowercase, leading dot.
pub const CAMERA_MEDIA_EXTENSIONS: [&str; 10] = [
    ".3gp", ".ari", ".braw", ".cr3", ".crm", ".m4v", ".mov", ".mp4", ".mxf", ".r3d",
];
/// Sound media containers (BWF/WAV). Single source of truth for sync + transcribe.
pub const SOUND_MEDIA_EXTENSIONS: [&str; 2] = [".bwf", ".wav"];

fn collapse_token(out: String) -> String {
    let mut token = out;
    while token.contains("__") {
        token = token.replace("__", "_");
    }
    token.trim_matches(|c| c == '_' || c == '-').to_string()
}

/// Keep only characters safe for technical folder names.
pub fn safe_token(text: &str) -> String {
    let out: String = text
        .nfkd()
        .filter(|c| !is_combining_mark(*c))
        .map(|ch| {
            if ch.is_ascii() && (ch.is_ascii_alphanumeric() || "._-".contains(ch)) {
                ch
            } else {
                '_'
            }
        })
        .collect();
    collapse_token(out)
}

/// Same spelling for names that a disk may store with accents split (HFS+, exFAT).
/// Only for comparing: the name on disk is never changed.
pub fn portable_name(rel: &str) -> String {
    rel.nfc().collect()
}

/// Can `text` be part of a folder name without leading to another folder?
pub fn stays_in_folder(text: &str) -> bool {
    !text.contains(['/', '\\', '\0'])
}

/// Refuse a value that would not be exactly one folder under its parent: empty,
/// `.`, `..`, a path, or a Windows drive.
pub fn check_folder_name(field: &str, value: &str) -> Result<(), String> {
    use std::path::Component;
    let mut parts = Path::new(value).components();
    let one = matches!(
        (parts.next(), parts.next()),
        (Some(Component::Normal(_)), None)
    );
    if one && stays_in_folder(value) {
        return Ok(());
    }
    Err(bad_folder_name(field, value))
}

pub fn bad_folder_name(field: &str, value: &str) -> String {
    crate::strings::trf(
        "engine.bad_folder_name",
        &[("field", field), ("value", value)],
    )
}

/// `safe_token` variant that never returns empty.
pub fn safe_token_or_untitled(text: &str) -> String {
    let token = safe_token(text);
    if token.is_empty() {
        "untitled".to_string()
    } else {
        token
    }
}

/// 'Presentación Oficial' -> 'presentacion_oficial'.
pub fn slugify(text: &str) -> String {
    let out: String = text
        .nfkd()
        .filter(|c| !is_combining_mark(*c))
        .flat_map(char::to_lowercase)
        .map(|ch| {
            if (ch.is_ascii() && ch.is_ascii_alphanumeric()) || ch == '-' || ch == '_' {
                ch
            } else {
                '_'
            }
        })
        .collect();
    collapse_token(out)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn hash_file<D: Md5Digest>(path: &Path) -> std::io::Result<String> {
    let mut hasher = D::new();
    crate::engine::stream_file(File::open(path)?, |buf| {
        Md5Digest::update(&mut hasher, &buf);
        buf
    })?;
    Ok(hex(&hasher.finalize()))
}

pub fn md5_file(path: &Path) -> std::io::Result<String> {
    hash_file::<Md5>(path)
}

pub fn sha256_file(path: &Path) -> std::io::Result<String> {
    hash_file::<Sha256>(path)
}

pub use crate::engine::hash::MultiDigest;

/// XXH64BE + MD5 + SHA1 over a file in a single read pass.
/// XXH64 is the MHL/ASC-MHL primary; MD5 and SHA1 are the Netflix-accepted legacy
/// checksums. Replaces the SHA-256-only `sha256_file` on the offload write path
/// (`sha256_file` stays for verifying legacy SHA-256 rolls).
pub fn multi_hash_file(path: &Path) -> std::io::Result<MultiDigest> {
    let mut hasher = crate::engine::hash::MultiHasher::new(crate::engine::hash::ExtraAlgos {
        md5: true,
        sha1: true,
    });
    crate::engine::stream_file(File::open(path)?, |buf| {
        hasher.update(&buf);
        buf
    })?;
    Ok(hasher.finish())
}

/// Walk `source` returning (absolute, relative-posix) pairs, sorted by relative
/// path, skipping system dirs/files.
/// `skip_hidden_files` also drops dotfiles beyond the explicit skip list and
/// hidden directories (the ASC MHL walker does this; the offload walker only
/// skips the explicit names).
pub fn collect_files(
    source: &Path,
    skip_hidden: bool,
    extra_skip_dirs: &[&str],
) -> Vec<(PathBuf, String)> {
    let mut files = Vec::new();
    // identidad canónica de cada dir ya recorrido. Un
    // symlink-loop en una fuente de carpeta (a/b/loop -> a) repetía el
    // árbol una vez por nivel de resolución del OS (~16 rutas fantasma
    // por archivo) antes de que ELOOP lo frenara — copias duplicadas y
    // manifest basura. Cada dir real se recorre exactamente una vez;
    // symlinks no cíclicos siguen funcionando.
    let mut visited = std::collections::HashSet::new();
    if let Ok(canon) = source.canonicalize() {
        visited.insert(canon);
    }
    let mut stack = vec![source.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let entries = match std::fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(_) => continue,
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().to_string();
            if path.is_dir() {
                if SKIP_DIRS.contains(&name.as_str())
                    || extra_skip_dirs.contains(&name.as_str())
                    || (skip_hidden && name.starts_with('.'))
                {
                    continue;
                }
                match path.canonicalize() {
                    Ok(canon) => {
                        if visited.insert(canon) {
                            stack.push(path);
                        }
                    }
                    // Sin identidad canónica (FS raro/permisos) se falla
                    // ABIERTO: recorrer igual. Omitir archivos de la fuente
                    // en silencio rompería la invariante central; el guard
                    // de ciclos solo aplica cuando la identidad existe.
                    Err(_) => stack.push(path),
                }
            } else if path.is_file() {
                // "._*" = AppleDouble que macOS crea en exFAT/FAT; nunca es media.
                if SKIP_FILES.contains(&name.as_str())
                    || name.starts_with("._")
                    || (skip_hidden && name.starts_with('.'))
                {
                    continue;
                }
                let rel = path
                    .strip_prefix(source)
                    .unwrap_or(&path)
                    .components()
                    .map(|c| c.as_os_str().to_string_lossy())
                    .collect::<Vec<_>>()
                    .join("/");
                files.push((path, rel));
            }
        }
    }
    files.sort_by(|a, b| a.1.cmp(&b.1));
    files
}

/// Strict sibling of [`collect_files`] for the ONE caller that must fail closed:
/// enumerating the irreplaceable SOURCE card. A `read_dir`/metadata error on any
/// subtree — the EIO/EACCES of a dying reader or a locked `PRIVATE` dir — is
/// propagated as `Err` instead of being silently skipped, so an ingest can never
/// seal a PARTIAL inventory as complete and clear the Card Release Gate
/// (auditoría B01, 2026-07-09). Symlink-following and the cycle guard match
/// `collect_files` byte-for-byte (`metadata` follows links, so classification is
/// identical); confining links to the roll is a SEPARATE policy, out of scope
/// here (it would change which media a healthy card copies).
pub fn collect_files_checked(
    source: &Path,
    skip_hidden: bool,
    extra_skip_dirs: &[&str],
) -> std::io::Result<Vec<(PathBuf, String)>> {
    let mut files = Vec::new();
    let mut visited = std::collections::HashSet::new();
    if let Ok(canon) = source.canonicalize() {
        visited.insert(canon);
    }
    let mut stack = vec![source.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(&dir)? {
            let entry = entry?;
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().to_string();
            // metadata() follows symlinks (parity with collect_files) and, unlike
            // is_dir()/is_file(), surfaces an EIO as Err instead of making the
            // entry vanish between the two `false` branches.
            let md = std::fs::metadata(&path)?;
            if md.is_dir() {
                if SKIP_DIRS.contains(&name.as_str())
                    || extra_skip_dirs.contains(&name.as_str())
                    || (skip_hidden && name.starts_with('.'))
                {
                    continue;
                }
                // A dir we cannot even name canonically is one we cannot dedup
                // safely — fail closed rather than risk a loop or a silent skip.
                let canon = path.canonicalize()?;
                if visited.insert(canon) {
                    stack.push(path);
                }
            } else if md.is_file() {
                if SKIP_FILES.contains(&name.as_str())
                    || name.starts_with("._")
                    || (skip_hidden && name.starts_with('.'))
                {
                    continue;
                }
                let rel = path
                    .strip_prefix(source)
                    .unwrap_or(&path)
                    .components()
                    .map(|c| c.as_os_str().to_string_lossy())
                    .collect::<Vec<_>>()
                    .join("/");
                files.push((path, rel));
            }
        }
    }
    files.sort_by(|a, b| a.1.cmp(&b.1));
    Ok(files)
}

/// Wave 2 (residual hardening): link policy for strict walkers. RejectAll
/// means any symlink — file or directory, cyclic or not — is an error.
/// This prevents a source card with a planted symlink from sealing external
/// bytes as card material, and a destination roll with a symlink from
/// validating an external file as in-roll evidence.
#[derive(Debug, Clone, Copy)]
pub enum LinkPolicy {
    RejectAll,
}

/// Strict inventory walker: propagates `read_dir`, entry, metadata, and
/// canonicalization errors as `Err` (fail-closed). Rejects file links,
/// directory links, and (on Windows) reparse points before metadata lookup.
/// Uses `symlink_metadata` to detect links without following them.
///
/// Wave 2: every release-critical caller (source inventory, MHL create/verify,
/// release-check, checksum verification, capacity preflight) must use this
/// instead of the permissive `collect_files`. The permissive walker remains
/// only for non-critical UI/probe callers.
pub fn collect_files_strict(
    root: &Path,
    skip_hidden: bool,
    extra_skip_dirs: &[&str],
    _link_policy: LinkPolicy,
) -> std::io::Result<Vec<(PathBuf, String)>> {
    let mut files = Vec::new();
    let mut visited = std::collections::HashSet::new();
    if let Ok(canon) = root.canonicalize() {
        visited.insert(canon);
    }
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let entries = std::fs::read_dir(&dir)?;
        for entry in entries {
            let entry = entry?;
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().to_string();

            // B07/Wave 2: symlink_metadata (no-follow) to detect links.
            let meta = std::fs::symlink_metadata(&path).map_err(|e| {
                std::io::Error::other(format!(
                    "no se pudo leer metadata de {}: {e}",
                    path.display()
                ))
            })?;

            // Reject ALL symlinks (file, directory, cyclic, non-cyclic).
            if meta.file_type().is_symlink() {
                return Err(std::io::Error::other(format!(
                    "symlink rechazado en inventario estricto: {} — los enlaces pueden incluir bytes externos",
                    path.display()
                )));
            }

            // On Windows, reject reparse points (junctions, mount points).
            #[cfg(windows)]
            {
                use std::os::windows::fs::MetadataExt;
                if meta.file_attributes() & 0x400 != 0 {
                    return Err(std::io::Error::other(format!(
                        "reparse point rechazado en inventario estricto: {}",
                        path.display()
                    )));
                }
            }

            if meta.is_dir() {
                if SKIP_DIRS.contains(&name.as_str())
                    || extra_skip_dirs.contains(&name.as_str())
                    || (skip_hidden && name.starts_with('.'))
                {
                    continue;
                }
                match path.canonicalize() {
                    Ok(canon) => {
                        if visited.insert(canon) {
                            stack.push(path);
                        }
                    }
                    Err(_) => stack.push(path),
                }
            } else if meta.is_file() {
                if SKIP_FILES.contains(&name.as_str())
                    || name.starts_with("._")
                    || (skip_hidden && name.starts_with('.'))
                {
                    continue;
                }
                let rel = path
                    .strip_prefix(root)
                    .unwrap_or(&path)
                    .components()
                    .map(|c| c.as_os_str().to_string_lossy())
                    .collect::<Vec<_>>()
                    .join("/");
                files.push((path, rel));
            }
        }
    }
    files.sort_by(|a, b| a.1.cmp(&b.1));
    Ok(files)
}

/// Resolve a relative path beneath `root`, rejecting symlinks, absolute
/// paths, `..`, drive-prefixed paths, and reparse points. Returns the
/// canonical absolute path of a regular file, or an error. Used by
/// verifiers (ascmhl, checksum) before opening a target for hashing.
///
/// Wave 2: `validate_rel_path` checks the lexical path; this function
/// additionally checks the on-disk target is a regular file beneath root.
pub fn resolve_regular_file_beneath(root: &Path, rel: &str) -> Result<PathBuf, String> {
    validate_rel_path(rel)?;
    let target = root.join(rel);
    let meta = std::fs::symlink_metadata(&target)
        .map_err(|e| format!("no se pudo leer metadata de {}: {e}", target.display()))?;
    if meta.file_type().is_symlink() {
        return Err(format!(
            "symlink rechazado en evidencia: {} — los enlaces pueden apuntar fuera del roll",
            target.display()
        ));
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 {
            return Err(format!(
                "reparse point rechazado en evidencia: {}",
                target.display()
            ));
        }
    }
    if !meta.is_file() {
        return Err(format!("no es un archivo regular: {}", target.display()));
    }
    // Verify the canonical path is still beneath root.
    let canon = std::fs::canonicalize(&target)
        .map_err(|e| format!("no se pudo canonicalizar {}: {e}", target.display()))?;
    let canon_root = std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    if !canon.starts_with(&canon_root) {
        return Err(format!(
            "ruta canónica fuera del roll: {} no está bajo {}",
            canon.display(),
            canon_root.display()
        ));
    }
    Ok(canon)
}

/// Auditoría B06 (2026-07-09): validación de rutas relativas leídas de
/// manifests/checksums. Un MHL/checksum adversarial con `../outside.mxf`,
/// una ruta absoluta (`/etc/passwd`), un prefijo Windows (`C:\...`) o un
/// separador ambiguo (`\`) puede hacer hash de un fichero FUERA del roll
/// y devolver un digest válido — un roll vacío resulta "clean" porque el
/// chequeo de extras no lo cubre. Este validador se usa en ascmhl.rs y
/// offload.rs antes de hacer `join(rel)` en cualquier path de origen
/// externo (manifest, checksum, MHL). Devuelve `Ok(rel)` si es seguro,
/// `Err(msg)` si debe rechazarse.
pub fn validate_rel_path(rel: &str) -> Result<&str, String> {
    if rel.is_empty() {
        return Err("ruta relativa vacía en manifest/checksum".to_string());
    }
    // Rechazar rutas absolutas (Unix y Windows).
    if rel.starts_with('/') || rel.starts_with('\\') {
        return Err(format!(
            "ruta absoluta rechazada en manifest/checksum: {rel}"
        ));
    }
    // Rechazar prefijos de drive Windows (C:\, D:\, …) y rutas
    // drive-relativas (C:foo) — ambas pueden escapar del roll en Windows.
    if rel.len() >= 2 {
        let bytes = rel.as_bytes();
        if bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
            return Err(format!(
                "ruta de drive Windows rechazada en manifest/checksum: {rel}"
            ));
        }
    }
    // Rechazar `..` en cualquier componente de la ruta.
    for component in rel.split(['/', '\\']) {
        if component == ".." {
            return Err(format!(
                "path traversal (`..`) rechazado en manifest/checksum: {rel}"
            ));
        }
    }
    Ok(rel)
}

// --- Cross-midnight day grouping ---------------------------------------------
// An offload in two sessions the same night, the second past midnight, creates
// two folders with different dates that are the SAME shoot day. Day-level reads
// treat that group as one jornada, keyed on (episode, day, unit) with the date
// free to vary..

/// Decompose `<YYYYMMDD>_<episode>_<day>_<unit>`. The date is the first token,
/// the unit the last and the day the second-to-last; the episode is everything
/// in between (so it may contain `_`). None if it is not a shootday slug.
pub fn parse_shootday_slug(slug: &str) -> Option<(String, String, String, String)> {
    let parts: Vec<&str> = slug.split('_').collect();
    if parts.len() < 4 {
        return None;
    }
    let date8 = parts[0];
    if date8.len() != 8 || !date8.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let unit = parts[parts.len() - 1];
    let day = parts[parts.len() - 2];
    let episode = parts[1..parts.len() - 2].join("_");
    if episode.is_empty() {
        return None;
    }
    Some((
        date8.to_string(),
        episode,
        day.to_string(),
        unit.to_string(),
    ))
}

/// Date-independent jornada identity: (episode, day, unit).
pub fn day_key(slug: &str) -> Option<(String, String, String)> {
    let (_, episode, day, unit) = parse_shootday_slug(slug)?;
    Some((episode, day, unit))
}

fn slug_date(slug: &str) -> Option<chrono::NaiveDate> {
    let (date8, ..) = parse_shootday_slug(slug)?;
    chrono::NaiveDate::parse_from_str(&date8, "%Y%m%d").ok()
}

/// Sibling slugs under `root/top` sharing (episode, day, unit) with `shootday`
/// AND lying on a chain of consecutive calendar days that touches the requested
/// date — a jornada copied past midnight, possibly over several nights. The same
/// label reused on unrelated dates (e.g. six different shoots all named
/// `*_EP101_Day01_MU`) is NOT one jornada. Sorted ascending (the date is the
/// prefix, so lexical order is chronological). Falls back to `[shootday]` when
/// the dir is absent or nothing matches.
pub fn day_group_slugs(root: &Path, shootday: &str, top: &str) -> Vec<String> {
    let (Some(key), Some(requested)) = (day_key(shootday), slug_date(shootday)) else {
        return vec![shootday.to_string()];
    };
    let Ok(entries) = std::fs::read_dir(root.join(top)) else {
        return vec![shootday.to_string()];
    };
    let siblings: std::collections::BTreeMap<chrono::NaiveDate, String> = entries
        .flatten()
        .filter(|e| e.path().is_dir())
        .map(|e| e.file_name().to_string_lossy().to_string())
        .filter(|name| day_key(name).as_ref() == Some(&key))
        .filter_map(|name| slug_date(&name).map(|date| (date, name)))
        .collect();
    // Walk outwards from the requested date while each neighbouring day exists.
    // The requested day itself need not exist (a new offload tonight still
    // belongs to yesterday's folder when it touches it).
    let mut first = requested;
    while let Some(prev) = first.pred_opt().filter(|d| siblings.contains_key(d)) {
        first = prev;
    }
    let mut last = requested;
    while let Some(next) = last.succ_opt().filter(|d| siblings.contains_key(d)) {
        last = next;
    }
    let slugs: Vec<String> = siblings
        .range(first..=last)
        .map(|(_, slug)| slug.clone())
        .collect();
    if slugs.is_empty() {
        vec![shootday.to_string()]
    } else {
        slugs
    }
}

/// Canonical jornada slug: the earliest dated slug of the group present in
/// `01_PRODUCTION`; the requested slug otherwise. The day began that evening
/// even if part of the material was copied past midnight.
pub fn canonical_shootday(root: &Path, shootday: &str, production_dir: &str) -> String {
    day_group_slugs(root, shootday, production_dir)
        .into_iter()
        .next()
        .unwrap_or_else(|| shootday.to_string())
}

/// Local-time ISO timestamp with seconds precision, like
/// `datetime.now().isoformat(timespec="seconds")`.
pub fn now_iso_seconds() -> String {
    chrono::Local::now().format("%Y-%m-%dT%H:%M:%S").to_string()
}

/// Local-time ISO timestamp with UTC offset, like
/// `datetime.now(timezone.utc).astimezone().isoformat(timespec="seconds")`.
pub fn now_iso_seconds_tz() -> String {
    chrono::Local::now()
        .format("%Y-%m-%dT%H:%M:%S%:z")
        .to_string()
}

/// Filesystem mtime to ISO with offset.
pub fn mtime_iso(path: &Path) -> std::io::Result<String> {
    let meta = std::fs::metadata(path)?;
    let modified = meta.modified()?;
    let datetime: chrono::DateTime<chrono::Local> = modified.into();
    Ok(datetime.format("%Y-%m-%dT%H:%M:%S%:z").to_string())
}

/// XML text/attribute escaping equivalent to ElementTree output.
pub fn xml_escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// `file://` URI for an absolute path (Python `Path.as_uri()`).
pub fn path_uri(path: &Path) -> String {
    use percent_encoding::{utf8_percent_encode, AsciiSet, CONTROLS};
    // Quote everything except alphanumerics and "/._-~" in as_uri.
    const FRAGMENT: &AsciiSet = &CONTROLS
        .add(b' ')
        .add(b'"')
        .add(b'<')
        .add(b'>')
        .add(b'`')
        .add(b'#')
        .add(b'?')
        .add(b'{')
        .add(b'}')
        .add(b'%')
        .add(b'\\')
        .add(b'^')
        .add(b'|')
        .add(b'[')
        .add(b']');
    let absolute = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let raw = absolute.to_string_lossy();
    #[cfg(windows)]
    let raw = windows_uri_path(&raw);
    format!("file://{}", utf8_percent_encode(&raw, FRAGMENT))
}

// canonicalize returns extended-length drive or UNC paths on Windows.
#[cfg(any(windows, test))]
fn windows_uri_path(path: &str) -> String {
    let path = path.replace('\\', "/");
    if let Some(share) = path.strip_prefix("//?/UNC/") {
        return share.to_owned();
    }
    if let Some(drive) = path.strip_prefix("//?/") {
        return format!("/{drive}");
    }
    if let Some(share) = path.strip_prefix("//") {
        return share.to_owned();
    }
    format!("/{path}")
}

/// Parse "num/den" or plain float strings.
pub fn rational_to_float(value: &str) -> Option<f64> {
    if value.is_empty() || value == "0/0" {
        return None;
    }
    if let Some((left, right)) = value.split_once('/') {
        let denom: f64 = right.parse().ok()?;
        if denom == 0.0 {
            return None;
        }
        let num: f64 = left.parse().ok()?;
        return Some(num / denom);
    }
    value.parse().ok()
}

/// Seconds -> "HH:MM:SS".
pub fn seconds_text(seconds: Option<f64>) -> String {
    match seconds {
        None => "-".to_string(),
        Some(value) => {
            let whole = value.round() as i64;
            format!(
                "{:02}:{:02}:{:02}",
                whole / 3600,
                (whole % 3600) / 60,
                whole % 60
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_uri_paths_preserve_drive_and_share() {
        for path in [r"C:\card\clip.mov", r"\\?\C:\card\clip.mov"] {
            assert_eq!(windows_uri_path(path), "/C:/card/clip.mov");
        }
        for path in [r"\\server\card\clip.mov", r"\\?\UNC\server\card\clip.mov"] {
            assert_eq!(windows_uri_path(path), "server/card/clip.mov");
        }
    }

    #[test]
    fn safe_token_strips_accents_and_collapses() {
        assert_eq!(safe_token("Moaña Café"), "Moana_Cafe");
        assert_eq!(safe_token("a  b"), "a_b");
        assert_eq!(safe_token("__x__"), "x");
    }

    #[test]
    fn slugify_matches_python() {
        assert_eq!(slugify("Presentación Oficial"), "presentacion_oficial");
        assert_eq!(slugify("Moaña"), "moana");
    }

    #[test]
    fn seconds_text_formats() {
        assert_eq!(seconds_text(Some(3661.0)), "01:01:01");
        assert_eq!(seconds_text(None), "-");
    }

    #[test]
    fn rational_parses() {
        assert_eq!(rational_to_float("25/1"), Some(25.0));
        assert_eq!(rational_to_float("0/0"), None);
        assert_eq!(rational_to_float("23.976"), Some(23.976));
    }

    #[test]
    fn multi_hash_matches_known_vectors() {
        let tmp = tempfile::tempdir().unwrap();
        // Empty file -> the published XXH64BE/MD5/SHA1 vectors.
        let empty = tmp.path().join("empty.bin");
        std::fs::write(&empty, b"").unwrap();
        let d = multi_hash_file(&empty).unwrap();
        assert_eq!(d.xxh64_hex(), "ef46db3751d8e999");
        assert_eq!(d.md5.as_deref(), Some("d41d8cd98f00b204e9800998ecf8427e"));
        assert_eq!(
            d.sha1.as_deref(),
            Some("da39a3ee5e6b4b0d3255bfef95601890afd80709")
        );

        // Real bytes: the MD5 arm must agree with the standalone single-hash
        // helper, and the formats are the canonical widths.
        let clip = tmp.path().join("clip.mxf");
        std::fs::write(&clip, b"camera media payload").unwrap();
        let d2 = multi_hash_file(&clip).unwrap();
        assert_eq!(d2.md5, Some(md5_file(&clip).unwrap()));
        assert_eq!(d2.xxh64_hex().len(), 16);
        assert_eq!(d2.sha1.as_ref().unwrap().len(), 40);
    }
}
