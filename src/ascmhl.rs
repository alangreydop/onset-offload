//! Minimal ASC MHL generator/verifier.
//!
//! Writes `Camera_Media/<roll>/ascmhl/<roll>.mhl` with MD5 hashes and verifies
//! an existing hashlist.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use crate::branding;
use crate::common::{
    collect_files_strict, md5_file, mtime_iso, now_iso_seconds_tz, portable_name, safe_token,
    xml_escape, LinkPolicy,
};
use crate::engine::{map_batch, CLIP_STREAMS};

pub const ASC_NS: &str = "urn:ASC:MHL:v2.0";

/// Display name used in the ASC MHL `<tool>` creatorinfo element.
pub fn app_name() -> String {
    format!("{} ASC MHL", branding::app_name())
}

/// Version used in the ASC MHL `<tool>` creatorinfo element — always matches
/// `Cargo.toml` via `branding::app_version()`.
pub fn app_version() -> String {
    branding::app_version()
}
const XSI_NS: &str = "http://www.w3.org/2001/XMLSchema-instance";

#[derive(Debug)]
pub struct AscMhlError(pub String);

impl std::fmt::Display for AscMhlError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}

impl std::error::Error for AscMhlError {}

impl From<std::io::Error> for AscMhlError {
    fn from(err: std::io::Error) -> Self {
        AscMhlError(err.to_string())
    }
}

type Result<T> = std::result::Result<T, AscMhlError>;

#[derive(Debug, Clone)]
pub struct HashEntry {
    pub relative_path: String,
    pub size: u64,
    pub last_modified: String,
    pub md5: String,
}

pub struct CreateResult {
    pub roll_dir: PathBuf,
    pub mhl: PathBuf,
    pub files: usize,
    pub bytes: u64,
}

pub struct VerifyResult {
    pub roll_dir: PathBuf,
    pub mhl: PathBuf,
    pub ok: usize,
    pub missing: usize,
    pub mismatch: usize,
    pub size_mismatch: usize,
    pub extra: usize,
    pub extra_paths: Vec<String>,
}

/// Every file of the roll an MHL must list: all that the copy brings, hidden
/// camera files included. Only system junk and the `ascmhl` dir are left out.
/// A symlink or an unreadable folder is an error, never a shorter list.
pub fn roll_files(roll_dir: &Path) -> std::io::Result<Vec<(PathBuf, String)>> {
    collect_files_strict(roll_dir, false, &["ascmhl"], LinkPolicy::RejectAll)
}

fn collect_hashes(roll_dir: &Path, verified: &BTreeMap<String, String>) -> Result<Vec<HashEntry>> {
    let mut entries = Vec::new();
    let mut matched = std::collections::BTreeSet::new();
    for (path, rel) in roll_files(roll_dir)? {
        let meta = std::fs::metadata(&path)?;
        let md5 = if let Some((key, source)) = verified.get_key_value(&portable_name(&rel)) {
            if !matched.insert(key) {
                return Err(AscMhlError(format!("ambiguous ASC MHL path: {rel}")));
            }
            source.clone()
        } else {
            // Standalone MHL creation and pre-existing clips still need a hash.
            md5_file(&path)?
        };
        entries.push(HashEntry {
            relative_path: rel,
            size: meta.len(),
            last_modified: mtime_iso(&path)?,
            md5,
        });
    }
    if matched.len() != verified.len() {
        return Err(AscMhlError(format!(
            "ASC MHL: verified files missing in {}",
            roll_dir.display()
        )));
    }
    if entries.is_empty() {
        return Err(AscMhlError(format!(
            "no files found to hash in {}",
            roll_dir.display()
        )));
    }
    Ok(entries)
}

pub fn mhl_path(roll_dir: &Path, roll: &str) -> PathBuf {
    roll_dir
        .join("ascmhl")
        .join(format!("{}.mhl", safe_token(roll)))
}

fn write_mhl(
    path: &Path,
    entries: &[HashEntry],
    author: Option<&str>,
    location: Option<&str>,
    comment: Option<&str>,
) -> Result<()> {
    let created = now_iso_seconds_tz();
    let host = hostname::get()
        .map(|h| h.to_string_lossy().to_string())
        .unwrap_or_else(|_| "unknown".to_string());
    let mut xml = String::new();
    let _ = writeln!(xml, "<?xml version='1.0' encoding='UTF-8'?>");
    let _ = writeln!(
        xml,
        "<hashlist xmlns=\"{ASC_NS}\" xmlns:xsi=\"{XSI_NS}\" version=\"2.0\" xsi:schemaLocation=\"{ASC_NS} ASCMHL.xsd\">"
    );
    let _ = writeln!(xml, "  <creatorinfo>");
    let _ = writeln!(
        xml,
        "    <creationdate>{}</creationdate>",
        xml_escape(&created)
    );
    let _ = writeln!(xml, "    <hostname>{}</hostname>", xml_escape(&host));
    let _ = writeln!(
        xml,
        "    <tool version=\"{}\">{}</tool>",
        xml_escape(&app_version()),
        xml_escape(&app_name())
    );
    if let Some(author) = author {
        let _ = writeln!(
            xml,
            "    <author role=\"DIT\">{}</author>",
            xml_escape(author)
        );
    }
    if let Some(location) = location {
        let _ = writeln!(xml, "    <location>{}</location>", xml_escape(location));
    }
    if let Some(comment) = comment {
        let _ = writeln!(xml, "    <comment>{}</comment>", xml_escape(comment));
    }
    let _ = writeln!(xml, "  </creatorinfo>");
    let _ = writeln!(xml, "  <processinfo>");
    let _ = writeln!(xml, "    <process>transfer</process>");
    let _ = writeln!(xml, "    <ignore>");
    let mut patterns: Vec<&str> = crate::common::SKIP_DIRS
        .iter()
        .chain(crate::common::SKIP_FILES.iter())
        .copied()
        .chain(std::iter::once("ascmhl"))
        .collect();
    patterns.sort();
    for pattern in patterns {
        let _ = writeln!(xml, "      <pattern>{}</pattern>", xml_escape(pattern));
    }
    let _ = writeln!(xml, "    </ignore>");
    let _ = writeln!(xml, "  </processinfo>");
    let _ = writeln!(xml, "  <hashes>");
    let hashdate = now_iso_seconds_tz();
    for entry in entries {
        let _ = writeln!(xml, "    <hash>");
        let _ = writeln!(
            xml,
            "      <path size=\"{}\" lastmodificationdate=\"{}\">{}</path>",
            entry.size,
            xml_escape(&entry.last_modified),
            xml_escape(&entry.relative_path)
        );
        let _ = writeln!(
            xml,
            "      <md5 action=\"original\" hashdate=\"{}\">{}</md5>",
            xml_escape(&hashdate),
            entry.md5
        );
        let _ = writeln!(xml, "    </hash>");
    }
    let _ = writeln!(xml, "  </hashes>");
    let _ = writeln!(xml, "</hashlist>");
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(path, xml)?;
    Ok(())
}

pub fn read_mhl(path: &Path) -> Result<Vec<HashEntry>> {
    let text = std::fs::read_to_string(path)
        .map_err(|_| AscMhlError(format!("MHL does not exist: {}", path.display())))?;
    let doc = roxmltree::Document::parse(&text)
        .map_err(|_| AscMhlError(format!("invalid XML: {}", path.display())))?;
    let root = doc.root_element();
    if root.tag_name().name() != "hashlist" || root.tag_name().namespace() != Some(ASC_NS) {
        return Err(AscMhlError(format!(
            "not an ASC MHL hashlist: {}",
            path.display()
        )));
    }
    let mut entries = Vec::new();
    for item in doc
        .descendants()
        .filter(|n| n.has_tag_name((ASC_NS, "hash")))
    {
        let path_el = item.children().find(|n| n.has_tag_name((ASC_NS, "path")));
        let md5_el = item.children().find(|n| n.has_tag_name((ASC_NS, "md5")));
        let (Some(path_el), Some(md5_el)) = (path_el, md5_el) else {
            continue;
        };
        let (Some(rel), Some(digest)) = (path_el.text(), md5_el.text()) else {
            continue;
        };
        if rel.is_empty() || digest.is_empty() {
            continue;
        }
        let size = path_el
            .attribute("size")
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or(0);
        entries.push(HashEntry {
            relative_path: rel.to_string(),
            size,
            last_modified: path_el
                .attribute("lastmodificationdate")
                .unwrap_or("")
                .to_string(),
            md5: digest.trim().to_lowercase(),
        });
    }
    if entries.is_empty() {
        return Err(AscMhlError(format!(
            "no md5 hashes found in {}",
            path.display()
        )));
    }
    Ok(entries)
}

pub fn create(
    roll_dir: &Path,
    roll: &str,
    output: Option<&Path>,
    force: bool,
    author: Option<&str>,
    location: Option<&str>,
    comment: Option<&str>,
) -> Result<CreateResult> {
    if !roll_dir.is_dir() {
        return Err(AscMhlError(format!(
            "roll dir does not exist: {}",
            roll_dir.display()
        )));
    }
    let path = output
        .map(Path::to_path_buf)
        .unwrap_or_else(|| mhl_path(roll_dir, roll));
    if path.exists() && !force {
        return Err(AscMhlError(format!(
            "MHL exists; use --force to overwrite: {}",
            path.display()
        )));
    }
    let entries = collect_hashes(roll_dir, &BTreeMap::new())?;
    save_entries(roll_dir, path, entries, author, location, comment)
}

fn save_entries(
    roll_dir: &Path,
    path: PathBuf,
    entries: Vec<HashEntry>,
    author: Option<&str>,
    location: Option<&str>,
    comment: Option<&str>,
) -> Result<CreateResult> {
    write_mhl(&path, &entries, author, location, comment)?;
    Ok(CreateResult {
        roll_dir: roll_dir.to_path_buf(),
        mhl: path,
        files: entries.len(),
        bytes: entries.iter().map(|entry| entry.size).sum(),
    })
}

pub(crate) fn create_for_intake(
    roll_dir: &Path,
    roll: &str,
    author: &str,
    verified: &BTreeMap<String, String>,
) -> Result<CreateResult> {
    let entries = collect_hashes(roll_dir, verified)?;
    save_entries(
        roll_dir,
        mhl_path(roll_dir, roll),
        entries,
        Some(author),
        None,
        Some("Internal ASC MHL alternative; verify before card release."),
    )
}

pub fn verify(roll_dir: &Path, roll: &str, mhl: Option<&Path>) -> Result<VerifyResult> {
    if !roll_dir.is_dir() {
        return Err(AscMhlError(format!(
            "roll dir does not exist: {}",
            roll_dir.display()
        )));
    }
    let path = mhl
        .map(Path::to_path_buf)
        .unwrap_or_else(|| mhl_path(roll_dir, roll));
    if !path.exists() {
        return Err(AscMhlError(format!(
            "MHL does not exist: {}",
            path.display()
        )));
    }
    let entries = read_mhl(&path)?;
    let mut ok = 0;
    let mut missing = 0;
    let mut mismatch = 0;
    let mut size_mismatch = 0;
    for batch in entries.chunks(CLIP_STREAMS) {
        let checks = map_batch(batch, |_, entry| -> Result<_> {
            // Resolve every manifest path beneath the roll before opening it.
            let target =
                crate::common::resolve_regular_file_beneath(roll_dir, &entry.relative_path)
                    .map_err(AscMhlError)?;
            if !target.exists() {
                return Ok(None);
            }
            let size = std::fs::metadata(&target)?.len();
            Ok(Some((size == entry.size, md5_file(&target)? == entry.md5)))
        });
        for check in checks {
            let Some((size_ok, hash_ok)) = check? else {
                missing += 1;
                continue;
            };
            if !size_ok {
                size_mismatch += 1;
            }
            if hash_ok {
                ok += 1;
            } else {
                mismatch += 1;
            }
        }
    }
    let listed: std::collections::HashSet<String> = entries
        .iter()
        .map(|entry| portable_name(&entry.relative_path))
        .collect();
    let extras: Vec<String> = roll_files(roll_dir)?
        .into_iter()
        .map(|(_, rel)| rel)
        .filter(|rel| !listed.contains(&portable_name(rel)))
        .collect();
    Ok(VerifyResult {
        roll_dir: roll_dir.to_path_buf(),
        mhl: path,
        ok,
        missing,
        mismatch,
        size_mismatch,
        extra: extras.len(),
        extra_paths: extras.into_iter().take(10).collect(),
    })
}

impl VerifyResult {
    pub fn clean(&self) -> bool {
        self.missing == 0 && self.mismatch == 0 && self.size_mismatch == 0 && self.extra == 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn intake_catches_changes_after_copy_and_hashes_preexisting_files() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        let clip = dir.join("new.mov");
        std::fs::write(&clip, b"good").unwrap();
        let expected = BTreeMap::from([("new.mov".into(), md5_file(&clip).unwrap())]);
        std::fs::write(dir.join("old.mov"), b"existing").unwrap();
        std::fs::write(&clip, b"evil").unwrap();
        create_for_intake(dir, "ROLL", "DIT", &expected).unwrap();
        let check = verify(dir, "ROLL", None).unwrap();
        assert_eq!((check.ok, check.mismatch), (1, 1));
        std::fs::remove_file(clip).unwrap();
        assert!(create_for_intake(dir, "ROLL", "DIT", &expected).is_err());
    }

    #[test]
    fn mhl_creatorinfo_uses_product_branding_and_cargo_version() {
        let tmp = tempfile::tempdir().unwrap();
        let roll_dir = tmp.path().join("ROLL");
        std::fs::create_dir_all(&roll_dir).unwrap();
        std::fs::write(roll_dir.join("clip.mxf"), b"payload").unwrap();
        create(
            &roll_dir,
            "ROLL",
            None,
            false,
            Some("Test DIT"),
            Some("Madrid"),
            None,
        )
        .unwrap();
        let xml = std::fs::read_to_string(roll_dir.join("ascmhl").join("ROLL.mhl")).unwrap();
        let expected_name = app_name();
        let expected_version = app_version();
        assert!(
            xml.contains(&format!(">{}</tool>", expected_name)),
            "MHL creatorinfo should contain tool name '{expected_name}', got: {xml}"
        );
        assert!(
            xml.contains(&format!("version=\"{}\"", expected_version)),
            "MHL creatorinfo should contain Cargo version '{expected_version}', got: {xml}"
        );
    }
}
