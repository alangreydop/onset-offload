//! Day-readiness validation. Reports findings only and **never** signs the Card Release
//! Gate. Consolidates a jornada split across midnight via the day
//! group: each roll is verified in the
//! dated folder where it actually lives, on every root.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use crate::ascmhl::{mhl_path, ASC_NS};
use crate::common::{collect_files_strict, day_group_slugs, portable_name, LinkPolicy};
use crate::engine::{map_batch, CLIP_STREAMS};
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
        match crate::ascmhl::roll_files(roll_dir) {
            Ok(files) => files.len(),
            Err(err) => return vec![format!("no se pudo inventariar el roll {roll}: {err}")],
        }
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

type DayRolls = BTreeMap<String, BTreeSet<String>>;

/// Every roll folder of the day group, whatever its name: roll -> dated
/// folders it appears in, across all roots. The one list used both to check
/// the day and to re-hash it. A folder that cannot be listed is an error.
fn day_rolls(
    layout: &LayoutSpec,
    roots: &[PathBuf],
    shootday: &str,
    media_kind: &str,
) -> std::result::Result<DayRolls, String> {
    let mut rolls = DayRolls::new();
    for root in roots {
        for slug in day_group_slugs(root, shootday, &layout.production_dir) {
            let base = layout
                .production(root, &slug)
                .join(layout.media_subdir(media_kind));
            let unreadable = |err| format!("no se pudo listar {}: {err}", base.display());
            let entries = match std::fs::read_dir(&base) {
                Ok(entries) => entries,
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => continue,
                Err(err) => return Err(unreadable(err)),
            };
            for entry in entries {
                let entry = entry.map_err(unreadable)?;
                if entry.path().is_dir() {
                    rolls
                        .entry(entry.file_name().to_string_lossy().to_string())
                        .or_default()
                        .insert(slug.clone());
                }
            }
        }
    }
    Ok(rolls)
}

/// Result of reading every file of the day again.
#[derive(Debug, Default)]
pub struct Rehash {
    /// Rolls that match their record, counted once per root.
    pub ok: usize,
    pub errors: Vec<String>,
}

/// Read every roll of the day group again on every root and compare it with
/// its MHL, or with its checksum files when it has none. Finding nothing to
/// read is a failure. `say` gets one line per roll as it goes.
pub fn rehash_day(
    layout: &LayoutSpec,
    roots: &[PathBuf],
    shootday: &str,
    say: &mut dyn FnMut(&str),
) -> Rehash {
    let mut out = Rehash::default();
    for media_kind in ["camera", "sound"] {
        let rolls = match day_rolls(layout, roots, shootday, media_kind) {
            Ok(rolls) => rolls,
            Err(err) => {
                say(&format!("FALLO: {err}"));
                out.errors.push(err);
                continue;
            }
        };
        for (roll, slugs) in &rolls {
            for slug in slugs {
                for batch in roots.chunks(2) {
                    let checks = map_batch(batch, |_, root| {
                        rehash_roll(layout, root, slug, roll, media_kind)
                    });
                    for (root, result) in batch.iter().zip(checks) {
                        match result {
                            Ok(()) => {
                                say(&format!("OK: {roll} ({})", root.display()));
                                out.ok += 1;
                            }
                            Err(err) => {
                                let msg = format!("{roll} en {} — {err}", root.display());
                                say(&format!("FALLO: {msg}"));
                                out.errors.push(msg);
                            }
                        }
                    }
                }
            }
        }
    }
    if out.ok == 0 && out.errors.is_empty() {
        out.errors
            .push(trf("release.no_rolls", &[("shootday", shootday)]));
    }
    out
}

fn rehash_roll(
    layout: &LayoutSpec,
    root: &Path,
    slug: &str,
    roll: &str,
    media_kind: &str,
) -> std::result::Result<(), String> {
    let roll_dir = production_roll_dir(layout, root, slug, roll, media_kind);
    if !roll_dir.is_dir() {
        return Err("el roll no está en este disco".to_string());
    }
    let (clean, detail) = if mhl_path(&roll_dir, roll).exists() {
        let found = crate::ascmhl::verify(&roll_dir, roll, None).map_err(|e| e.to_string())?;
        (
            found.clean(),
            format!(
                "missing:{} mismatch:{} extra:{}",
                found.missing, found.mismatch, found.extra
            ),
        )
    } else {
        let found = crate::offload::verify(layout, root, slug, roll, media_kind)
            .map_err(|e| e.to_string())?;
        (
            found.missing == 0 && found.mismatch == 0 && found.extra == 0,
            format!(
                "missing:{} mismatch:{} extra:{}",
                found.missing, found.mismatch, found.extra
            ),
        )
    };
    if clean {
        Ok(())
    } else {
        Err(detail)
    }
}

/// The card to compare with the copies in a full verification.
pub struct Card<'a> {
    pub source: &'a Path,
    /// `auto` accepts any roll of the day that holds the whole card.
    pub roll: &'a str,
    pub media_kind: &'a str,
}

/// MD5 recorded for each file of a roll: the same record `rehash_roll` checks.
fn recorded_md5(
    layout: &LayoutSpec,
    root: &Path,
    slug: &str,
    roll: &str,
    media_kind: &str,
) -> std::result::Result<BTreeMap<String, String>, String> {
    let roll_dir = production_roll_dir(layout, root, slug, roll, media_kind);
    let mhl = mhl_path(&roll_dir, roll);
    if mhl.exists() {
        return Ok(crate::ascmhl::read_mhl(&mhl)
            .map_err(|e| e.to_string())?
            .into_iter()
            .map(|entry| (portable_name(&entry.relative_path), entry.md5))
            .collect());
    }
    let path = crate::offload::checksum_path(layout, root, slug, roll, "md5");
    let text = std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(text
        .lines()
        .filter(|line| !line.starts_with('#'))
        .filter_map(|line| line.split_once("  "))
        .map(|(md5, rel)| (portable_name(rel), md5.to_lowercase()))
        .collect())
}

/// Read the whole card and find the roll that holds every one of its files,
/// with the same content, on every root. Returns the roll name.
pub fn find_card_copy(
    layout: &LayoutSpec,
    roots: &[PathBuf],
    shootday: &str,
    card: &Card,
) -> std::result::Result<String, String> {
    let files = collect_files_strict(card.source, false, &[], LinkPolicy::RejectAll)
        .map_err(|e| format!("no se pudo leer la tarjeta: {e}"))?;
    if files.is_empty() {
        return Err("la tarjeta no tiene ficheros: no hay nada que comprobar".to_string());
    }
    let mut candidates: Vec<(String, Vec<BTreeMap<String, String>>)> = Vec::new();
    for (roll, slugs) in day_rolls(layout, roots, shootday, card.media_kind)? {
        if !card.roll.eq_ignore_ascii_case("auto")
            && roll != card.roll
            && roll != crate::common::safe_token(card.roll)
        {
            continue;
        }
        for slug in &slugs {
            let records: std::result::Result<Vec<_>, _> = roots
                .iter()
                .map(|root| recorded_md5(layout, root, slug, &roll, card.media_kind))
                .collect();
            // A roll with no readable record on some root cannot prove anything.
            if let Ok(records) = records {
                candidates.push((roll.clone(), records));
            }
        }
    }
    // A missing name rules out a roll without reading gigabytes of unrelated
    // media. A positive match still requires every hash on every destination.
    let absent = |rel: &str| {
        format!(
        "ningún roll de la jornada contiene la tarjeta entera en todos los discos (falta o es distinto: {rel})"
    )
    };
    let mut inventory = Vec::with_capacity(files.len());
    for (path, rel) in files {
        let key = portable_name(&rel);
        candidates.retain(|(_, records)| records.iter().all(|r| r.contains_key(&key)));
        if candidates.is_empty() {
            return Err(absent(&rel));
        }
        inventory.push((path, key));
    }
    for batch in inventory.chunks(CLIP_STREAMS) {
        let hashes = map_batch(batch, |_, (path, _)| {
            crate::common::md5_file(path)
                .map_err(|e| format!("no se pudo leer {} de la tarjeta: {e}", path.display()))
        });
        for ((_, key), hash) in batch.iter().zip(hashes) {
            let hash = hash?;
            candidates.retain(|(_, records)| records.iter().all(|r| r[key] == hash));
            if candidates.is_empty() {
                return Err(absent(key));
            }
        }
    }
    Ok(candidates.remove(0).0)
}

/// Outcome of a full verification; `clean` is the only pass.
#[derive(Debug, Default)]
pub struct DayProof {
    pub faltas: Vec<String>,
    pub avisos: Vec<String>,
    pub rehash: Rehash,
    /// The roll that holds the card, when a card was given and matched.
    pub card_roll: Option<String>,
    pub card_error: Option<String>,
}

impl DayProof {
    pub fn clean(&self) -> bool {
        self.faltas.is_empty()
            && self.rehash.ok > 0
            && self.rehash.errors.is_empty()
            && self.card_error.is_none()
    }
}

/// Full verification: the checks of `release_check_findings`, then every file
/// of the day read again and, if a card is given, the card read and matched.
pub fn release_verify(
    layout: &LayoutSpec,
    roots: &[PathBuf],
    shootday: &str,
    card: Option<&Card>,
    say: &mut dyn FnMut(&str),
) -> DayProof {
    let (faltas, avisos) = release_check_findings(layout, roots, shootday);
    let mut proof = DayProof {
        faltas,
        avisos,
        ..DayProof::default()
    };
    for finding in &proof.faltas {
        say(&trf("engine.release.falta", &[("finding", finding)]));
    }
    for aviso in &proof.avisos {
        say(&trf("engine.release.aviso", &[("aviso", aviso)]));
    }
    if !proof.faltas.is_empty() {
        return proof;
    }
    proof.rehash = rehash_day(layout, roots, shootday, say);
    if let (true, Some(card)) = (proof.rehash.errors.is_empty(), card) {
        match find_card_copy(layout, roots, shootday, card) {
            Ok(roll) => {
                say(&format!(
                    "OK: la tarjeta está entera en {roll}, en todos los discos"
                ));
                proof.card_roll = Some(roll);
            }
            Err(err) => {
                say(&format!("FALLO: {err}"));
                proof.card_error = Some(err);
            }
        }
    }
    proof
}

/// The Status column of the Card Release Gate table in a workflow log.
#[derive(Debug, Default, PartialEq, Eq)]
struct GateRows {
    total: usize,
    failed: Vec<String>,
    /// Neither PASS, FAIL nor N/A on its own.
    unfilled: usize,
}

fn gate_rows(log_text: &str) -> GateRows {
    let mut rows = GateRows::default();
    let table = log_text
        .lines()
        .map(str::trim)
        .skip_while(|line| !line.starts_with("## Card Release Gate"))
        .skip(1)
        .take_while(|line| !line.starts_with('#'))
        .filter(|line| line.starts_with('|'));
    for line in table {
        let mut cells = line.trim_matches('|').split('|').map(str::trim);
        let item = cells.next().unwrap_or_default();
        let status = cells.next().unwrap_or_default();
        let is_rule = !item.is_empty() && item.chars().all(|c| "-: ".contains(c));
        if item == "Gate Item" || is_rule {
            continue;
        }
        rows.total += 1;
        match status
            .trim_matches(|c| "*`_ ".contains(c))
            .to_uppercase()
            .as_str()
        {
            "PASS" | "N/A" => {}
            "FAIL" => rows.failed.push(item.to_string()),
            _ => rows.unfilled += 1,
        }
    }
    rows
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
        let roll_slugs = match day_rolls(layout, roots, shootday, media_kind) {
            Ok(rolls) => rolls,
            Err(err) => {
                faltas.push(err);
                continue;
            }
        };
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
                        let rows = gate_rows(&log_text);
                        if rows.total == 0 {
                            faltas.push(trf(
                                "release.log_no_gate",
                                &[("roll", roll), ("root", &root.display().to_string())],
                            ));
                        } else {
                            for item in &rows.failed {
                                faltas.push(trf(
                                    "release.gate_failed",
                                    &[
                                        ("item", item),
                                        ("roll", roll),
                                        ("root", &root.display().to_string()),
                                    ],
                                ));
                            }
                            if rows.unfilled > 0 {
                                avisos.push(trf(
                                    "release.gate_unfilled",
                                    &[
                                        ("n", &rows.unfilled.to_string()),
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
