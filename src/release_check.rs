//! Day-readiness validation. Reports findings only and **never** signs the Card Release
//! Gate. Consolidates a jornada split across midnight via the day
//! group: each roll is verified in the
//! dated folder where it actually lives, on every root.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use crate::ascmhl::{mhl_path, ASC_NS};
use crate::common::{collect_files_strict, day_group_slugs, LinkPolicy};
use crate::project::LayoutSpec;
use crate::strings::trf;
use crate::workflow::{production_roll_dir, report_dir, validate_report};

pub const GATE_DISCLAIMER: &str =
    "Este chequeo NO autoriza liberar ni formatear tarjetas: el Card Release Gate \
     del workflow_log lo rellena y firma el DIT.";

/// Names left out when counting the files an ASC MHL chain manifest covers.
const SEAL_SKIP_NAMES: [&str; 10] = [
    ".DS_Store",
    "Thumbs.db",
    "desktop.ini",
    ".Spotlight-V100",
    ".Trashes",
    ".fseventsd",
    ".TemporaryItems",
    ".DocumentRevisions-V100",
    "System Volume Information",
    "$RECYCLE.BIN",
];

fn is_system(name: &str) -> bool {
    SEAL_SKIP_NAMES.contains(&name) || name.starts_with(".Trash") || name.starts_with("._")
}

fn camera_from_roll(roll: &str, media_kind: &str) -> String {
    if media_kind == "sound" {
        return "SOUND".to_string();
    }
    // Full-match of `(.+)_A\d{3}`.
    if roll.len() > 5 {
        let (head, tail) = roll.split_at(roll.len() - 5);
        if !head.is_empty()
            && tail.starts_with("_A")
            && tail[2..].chars().all(|c| c.is_ascii_digit())
        {
            return head.to_string();
        }
    }
    roll.to_string()
}

/// Count sealed files a chain manifest covers: skip system names and the
/// `ascmhl` dir.
fn sealed_file_count(roll_dir: &Path) -> usize {
    let mut count = 0;
    let mut stack = vec![roll_dir.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            let path = entry.path();
            if path.is_dir() {
                if !is_system(&name) && name != "ascmhl" {
                    stack.push(path);
                }
            } else if path.is_file() && !is_system(&name) {
                count += 1;
            }
        }
    }
    count
}

fn strict_scan_metadata(path: &Path) -> std::io::Result<std::fs::Metadata> {
    let meta = std::fs::symlink_metadata(path).map_err(|err| {
        std::io::Error::new(
            err.kind(),
            format!("no se pudo leer metadata de {}: {err}", path.display()),
        )
    })?;
    if meta.file_type().is_symlink() {
        return Err(std::io::Error::other(format!(
            "symlink rechazado al inspeccionar derivados: {}",
            path.display()
        )));
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 {
            return Err(std::io::Error::other(format!(
                "reparse point rechazado al inspeccionar derivados: {}",
                path.display()
            )));
        }
    }
    Ok(meta)
}

fn proxy_artifacts_inside(roll_dir: &Path) -> std::io::Result<Vec<PathBuf>> {
    let mut hits = Vec::new();
    let root = roll_dir.canonicalize().map_err(|err| {
        std::io::Error::new(
            err.kind(),
            format!("no se pudo canonicalizar {}: {err}", roll_dir.display()),
        )
    })?;
    let mut visited = BTreeSet::new();
    let mut stack = vec![roll_dir.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let meta = strict_scan_metadata(&dir)?;
        if !meta.is_dir() {
            return Err(std::io::Error::other(format!(
                "se esperaba un directorio al inspeccionar derivados: {}",
                dir.display()
            )));
        }
        let canonical = dir.canonicalize().map_err(|err| {
            std::io::Error::new(
                err.kind(),
                format!("no se pudo canonicalizar {}: {err}", dir.display()),
            )
        })?;
        if !canonical.starts_with(&root) {
            return Err(std::io::Error::other(format!(
                "directorio fuera del OCF al inspeccionar derivados: {}",
                dir.display()
            )));
        }
        if !visited.insert(canonical) {
            continue;
        }
        let entries = std::fs::read_dir(&dir).map_err(|err| {
            std::io::Error::new(
                err.kind(),
                format!("no se pudo leer directorio {}: {err}", dir.display()),
            )
        })?;
        for entry in entries {
            let entry = entry.map_err(|err| {
                std::io::Error::new(
                    err.kind(),
                    format!("no se pudo leer una entrada de {}: {err}", dir.display()),
                )
            })?;
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().to_lowercase();
            let meta = strict_scan_metadata(&path)?;
            if meta.is_dir() {
                // These are the exact directory families emitted by
                // proxy::ladder_folder_name: both legacy rungs and every
                // custom rung. Match case-insensitively because the same OCF
                // may be inspected on a case-sensitive or insensitive host.
                if name.starts_with("proxies") || name == "dailies_review" {
                    hits.push(path.clone());
                }
                stack.push(path);
            } else if meta.is_file()
                && (name.contains("_proxy")
                    || name.contains("_review")
                    || name.ends_with(".prproxy"))
            {
                hits.push(path);
            } else if !meta.is_file() {
                return Err(std::io::Error::other(format!(
                    "tipo de entrada no soportado al inspeccionar derivados: {}",
                    path.display()
                )));
            }
        }
    }
    hits.sort();
    Ok(hits)
}

/// Latest `ascmhl/NNNN_*.mhl` (chain manifest) if any.
fn chain_manifest_path(roll_dir: &Path) -> Option<PathBuf> {
    let mut candidates: Vec<PathBuf> = std::fs::read_dir(roll_dir.join("ascmhl"))
        .map(|rd| {
            rd.flatten()
                .map(|e| e.path())
                .filter(|p| {
                    let n = p
                        .file_name()
                        .map(|x| x.to_string_lossy().to_string())
                        .unwrap_or_default();
                    n.ends_with(".mhl")
                        && n.len() > 5
                        && n.as_bytes()[..4].iter().all(u8::is_ascii_digit)
                        && n.as_bytes()[4] == b'_'
                })
                .collect()
        })
        .unwrap_or_default();
    candidates.sort();
    candidates.into_iter().next_back()
}

/// Manifest sanity: present, parseable, hash count == file count, and no
/// trial/placeholder hashes. Accepts both `<roll>.mhl` (MD5, 32 hex) and
/// `NNNN_*.mhl` (XXH64BE, 16 hex). Does not re-hash (that is `ascmhl verify`).
fn check_roll_mhl(roll_dir: &Path, roll: &str) -> Vec<String> {
    let stdlib_path = mhl_path(roll_dir, roll);
    let (mhl_file, chain_manifest) = if stdlib_path.exists() {
        (stdlib_path, false)
    } else if let Some(path) = chain_manifest_path(roll_dir) {
        (path, true)
    } else {
        return vec![trf(
            "release.mhl_missing",
            &[("path", &stdlib_path.display().to_string())],
        )];
    };

    let Ok(text) = std::fs::read_to_string(&mhl_file) else {
        return vec![trf(
            "release.mhl_unreadable",
            &[("path", &mhl_file.display().to_string())],
        )];
    };
    let doc = match roxmltree::Document::parse(&text) {
        Ok(doc) => doc,
        Err(err) => {
            return vec![trf(
                "release.mhl_unreadable_err",
                &[
                    ("path", &mhl_file.display().to_string()),
                    ("err", &err.to_string()),
                ],
            )]
        }
    };
    let hashes: Vec<_> = doc
        .descendants()
        .filter(|n| n.has_tag_name((ASC_NS, "hash")))
        .collect();

    let mut findings = Vec::new();
    let media_count = if chain_manifest {
        sealed_file_count(roll_dir)
    } else {
        collect_files_strict(roll_dir, true, &["ascmhl"], LinkPolicy::RejectAll)
            .map(|v| v.len())
            .unwrap_or(0)
    };
    if hashes.len() != media_count {
        findings.push(trf(
            "release.mhl_count_mismatch",
            &[
                ("roll", roll),
                ("n", &hashes.len().to_string()),
                ("m", &media_count.to_string()),
            ],
        ));
    }
    // Valid hash formats: md5 (32 hex) or xxh64 (16 hex).
    for item in &hashes {
        let mut valid = false;
        let mut value = String::new();
        for (tag, len) in [("md5", 32usize), ("xxh64", 16usize)] {
            if let Some(el) = item.children().find(|n| n.has_tag_name((ASC_NS, tag))) {
                value = el.text().unwrap_or("").trim().to_lowercase();
                valid = value.len() == len && value.chars().all(|c| c.is_ascii_hexdigit());
                break;
            }
        }
        if !valid {
            let shown = if value.is_empty() {
                "(vacio)".to_string()
            } else {
                value
            };
            findings.push(trf(
                "release.mhl_placeholder_hash",
                &[("roll", roll), ("hash", &shown)],
            ));
            break;
        }
    }
    findings
}

/// (faltas, avisos). faltas are blocking findings; avisos are warnings.
pub fn release_check_findings(
    layout: &LayoutSpec,
    roots: &[PathBuf],
    shootday: &str,
) -> (Vec<String>, Vec<String>) {
    let mut faltas: Vec<String> = Vec::new();
    let mut avisos: Vec<String> = Vec::new();
    let mut total_rolls = 0usize;

    for media_kind in ["camera", "sound"] {
        let folder = layout.media_subdir(media_kind);
        // roll -> dated slugs it appears in (union across roots).
        let mut roll_slugs: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        for root in roots {
            for slug in day_group_slugs(root, shootday, &layout.production_dir) {
                let base = layout.production(root, &slug).join(folder);
                if let Ok(entries) = std::fs::read_dir(&base) {
                    for entry in entries.flatten() {
                        if entry.path().is_dir() {
                            roll_slugs
                                .entry(entry.file_name().to_string_lossy().to_string())
                                .or_default()
                                .insert(slug.clone());
                        }
                    }
                }
            }
        }
        total_rolls += roll_slugs.len();

        for (roll, slugs) in &roll_slugs {
            let camera = camera_from_roll(roll, media_kind);
            for slug in slugs {
                for root in roots {
                    let roll_dir = production_roll_dir(layout, root, slug, roll, media_kind);
                    if !roll_dir.is_dir() {
                        faltas.push(trf(
                            "release.roll_missing",
                            &[("roll", roll), ("root", &root.display().to_string())],
                        ));
                        continue;
                    }
                    faltas.extend(check_roll_mhl(&roll_dir, roll));
                    match proxy_artifacts_inside(&roll_dir) {
                        Ok(hits) => {
                            for hit in hits {
                                faltas.push(trf(
                                    "release.proxy_inside_ocf",
                                    &[("roll", roll), ("path", &hit.display().to_string())],
                                ));
                            }
                        }
                        Err(err) => faltas.push(format!(
                            "no se pudo inspeccionar derivados dentro del OCF de {roll}: {err}"
                        )),
                    }
                    let log_path = report_dir(layout, root, slug, &camera, roll, media_kind)
                        .join("workflow_log.md");
                    if !log_path.exists() {
                        faltas.push(trf(
                            "release.log_missing",
                            &[("roll", roll), ("root", &root.display().to_string())],
                        ));
                    } else {
                        let log_text = std::fs::read_to_string(&log_path).unwrap_or_default();
                        if !log_text.contains("## Card Release Gate") {
                            faltas.push(trf(
                                "release.log_no_gate",
                                &[("roll", roll), ("root", &root.display().to_string())],
                            ));
                        } else {
                            let unfilled = log_text.matches("PASS / FAIL / N/A").count();
                            if unfilled > 0 {
                                avisos.push(trf(
                                    "release.gate_unfilled",
                                    &[
                                        ("n", &unfilled.to_string()),
                                        ("roll", roll),
                                        ("root", &root.display().to_string()),
                                    ],
                                ));
                            }
                        }
                    }
                    if media_kind == "camera" {
                        if let Err(err) = validate_report(layout, root, slug, &camera, roll) {
                            faltas.push(trf(
                                "release.report_invalid",
                                &[
                                    ("roll", roll),
                                    ("root", &root.display().to_string()),
                                    ("err", &err.to_string()),
                                ],
                            ));
                        }
                    }
                }
            }
        }
    }

    if total_rolls == 0 {
        faltas.push(trf("release.no_rolls", &[("shootday", shootday)]));
    }
    (faltas, avisos)
}
