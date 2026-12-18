//! Sound Devices transcription with whisper.cpp. Reads BWF/iXML scene/take/track metadata,
//! extracts mono 16 kHz audio with ffmpeg, runs `whisper-cli`, writes
//! txt/srt/json per take plus a markdown report, and mirrors to the backup root.
//! A jornada split across midnight reads
//! sound from every dated folder and writes under the canonical slug.

use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use crate::common::{
    canonical_shootday, day_group_slugs, now_iso_seconds_tz, SONY_AUX_DIRS, SOUND_MEDIA_EXTENSIONS,
};

pub const TRANSCRIPT_FORMATS: [&str; 3] = ["txt", "srt", "json"];
pub const WHISPER_MODEL_BASE_URL: &str =
    "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/";
const SOUND_PROBE_MAX_DEPTH: usize = 4;

/// Default (writable/user) models dir: `<app data dir>/models`.
pub fn default_models_dir() -> PathBuf {
    crate::branding::data_dir().join("models")
}

#[derive(Debug, Default, Clone)]
pub struct BwfMeta {
    pub scene: String,
    pub take: String,
    pub tracks: String,
    pub description: String,
}

#[derive(Debug, Clone)]
struct SoundRow {
    roll: String,
    path: PathBuf,
    filename: String,
}

#[derive(Debug, Clone)]
pub struct TranscriptResult {
    pub filename: String,
    pub roll: String,
    pub scene: String,
    pub take: String,
    pub tracks: String,
    pub status: String,
}

pub struct TranscribeRequest {
    pub root: PathBuf,
    pub root2: Option<PathBuf>,
    pub shootday: String,
    pub language: String,
    pub whisper_bin: Option<String>,
    pub whisper_bin_env: Option<String>,
    pub model: Option<String>,
    pub model_env: Option<String>,
    pub models_dir: PathBuf,
    pub force: bool,
    pub source: Option<String>,
    pub volumes_dir: PathBuf,
    /// Project layout for the FI dir names (cornerstone 16.G). Defaults to the
    /// neutral seed.
    pub layout: crate::project::LayoutSpec,
}

#[derive(Debug)]
pub struct TranscribeOutcome {
    pub canonical: String,
    pub done: usize,
    pub total: usize,
    pub report: PathBuf,
}

/// Extractor signature so tests can bypass ffmpeg.
pub type ExtractFn = fn(&Path, &Path) -> Result<(), String>;

fn transcripts_dir(layout: &crate::project::LayoutSpec, root: &Path, shootday: &str) -> PathBuf {
    layout.dailies(root, shootday).join("TRANSCRIPTS")
}

fn ext_matches(path: &Path, exts: &[&str]) -> bool {
    path.extension()
        .map(|e| format!(".{}", e.to_string_lossy().to_lowercase()))
        .map(|e| exts.contains(&e.as_str()))
        .unwrap_or(false)
}

// --- tool / model resolution -------------------------------------------------

pub fn find_whisper_bin(flag: Option<&str>, env: Option<&str>) -> Option<String> {
    if let Some(f) = flag.filter(|s| !s.is_empty()) {
        return Some(f.to_string());
    }
    if let Some(e) = env.filter(|s| !s.is_empty()) {
        return Some(e.to_string());
    }
    crate::probe::resolve_tool("whisper-cli").map(|p| p.to_string_lossy().to_string())
}

/// Resolve the whisper model to use. Order: explicit `flag`, then
/// `ONSET_WHISPER_MODEL` (`env`), then the writable/user `models_dir` (a model the
/// operator downloaded with `--download-model`), then the read-only model
/// **bundled with the app** (`bundled_models_dir`) so transcription works offline
/// out of the box. Within a directory the largest `ggml-*.bin` wins (best
/// quality). A user-managed model thus overrides the shipped default — quality can
/// be upgraded without a new build.
pub fn resolve_whisper_model(
    flag: Option<&str>,
    env: Option<&str>,
    models_dir: &Path,
) -> Option<String> {
    let mut dirs = vec![models_dir.to_path_buf()];
    if let Some(bundled) = bundled_models_dir() {
        if bundled.as_path() != models_dir {
            dirs.push(bundled);
        }
    }
    resolve_whisper_model_in(flag, env, &dirs)
}

/// Pure, directory-injected core of [`resolve_whisper_model`] — no env/exe
/// lookups, so it is deterministic under parallel tests. `dirs` are searched in
/// order; the largest `ggml-*.bin` in the first directory that has one wins.
pub fn resolve_whisper_model_in(
    flag: Option<&str>,
    env: Option<&str>,
    dirs: &[PathBuf],
) -> Option<String> {
    if let Some(f) = flag.filter(|s| !s.is_empty()) {
        return Some(f.to_string());
    }
    if let Some(e) = env.filter(|s| !s.is_empty()) {
        return Some(e.to_string());
    }
    dirs.iter().find_map(|d| largest_model_in(d))
}

/// The largest `ggml-*.bin` in `dir` (best quality), or `None` if the directory
/// has none or does not exist.
fn largest_model_in(dir: &Path) -> Option<String> {
    if !dir.is_dir() {
        return None;
    }
    let mut candidates: Vec<(u64, PathBuf)> = std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .map(|n| {
                    let n = n.to_string_lossy();
                    n.starts_with("ggml-") && n.ends_with(".bin")
                })
                .unwrap_or(false)
        })
        .map(|p| (std::fs::metadata(&p).map(|m| m.len()).unwrap_or(0), p))
        .collect();
    candidates.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    candidates
        .into_iter()
        .next()
        .map(|(_, p)| p.to_string_lossy().to_string())
}

/// Read-only models dir shipped *inside* the app: `ONSET_MODELS_DIR`, then
/// `.app/Contents/Resources/models` (macOS) / a `models` dir beside the binary
/// (Windows/Linux portable). Mirrors `probe::resolve_tool`'s bundle-first idiom so
/// a model shipped with the app transcribes offline out of the box — DIT carts are
/// frequently off-line on set.
pub fn bundled_models_dir() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("ONSET_MODELS_DIR") {
        let p = PathBuf::from(dir);
        if p.is_dir() {
            return Some(p);
        }
    }
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?;
    if let Some(contents) = dir.parent() {
        let bundled = contents.join("Resources").join("models"); // .app/Contents/MacOS/.. -> Resources/models
        if bundled.is_dir() {
            return Some(bundled);
        }
    }
    let beside = dir.join("models");
    if beside.is_dir() {
        return Some(beside);
    }
    None
}

pub fn model_url(name: &str) -> String {
    format!("{WHISPER_MODEL_BASE_URL}ggml-{name}.bin")
}

pub fn model_dest(name: &str, models_dir: &Path) -> PathBuf {
    models_dir.join(format!("ggml-{name}.bin"))
}

/// Download a ggml model over HTTPS in-process — no `curl` subprocess, so the
/// sandbox / App Store build spawns nothing
/// §2.2). Needs the `model-download` build feature, whose rustls TLS pulls a C crypto
/// backend the lean cross-compile build omits.
#[cfg(feature = "model-download")]
pub fn download_whisper_model(name: &str, models_dir: &Path) -> Result<PathBuf, String> {
    std::fs::create_dir_all(models_dir).map_err(|e| e.to_string())?;
    let dest = model_dest(name, models_dir);
    let partial = dest.with_extension("bin.part");
    let resp = ureq::get(&model_url(name))
        .call()
        .map_err(|e| format!("no se pudo descargar el modelo {name}: {e}"))?;
    let mut reader = resp.into_reader();
    let mut file = std::fs::File::create(&partial).map_err(|e| e.to_string())?;
    if let Err(e) = std::io::copy(&mut reader, &mut file) {
        drop(file);
        let _ = std::fs::remove_file(&partial);
        return Err(format!("no se pudo escribir el modelo {name}: {e}"));
    }
    drop(file);
    std::fs::rename(&partial, &dest).map_err(|e| e.to_string())?;
    Ok(dest)
}

/// Lean build (no `model-download`): can't fetch over HTTPS without bundling a C crypto
/// backend, so the model must be pre-installed.
#[cfg(not(feature = "model-download"))]
pub fn download_whisper_model(_name: &str, models_dir: &Path) -> Result<PathBuf, String> {
    let _ = std::fs::create_dir_all(models_dir);
    Err(
        "la descarga de modelos requiere el build con la feature 'model-download' (TLS); \
         instala el modelo manualmente"
            .to_string(),
    )
}

// --- BWF / iXML metadata -----------------------------------------------------

pub fn read_bwf_metadata(path: &Path) -> BwfMeta {
    let mut meta = BwfMeta::default();
    let Ok(mut file) = std::fs::File::open(path) else {
        return meta;
    };
    let mut header = [0u8; 12];
    if file.read_exact(&mut header).is_err() || &header[..4] != b"RIFF" || &header[8..12] != b"WAVE"
    {
        return meta;
    }
    loop {
        let mut chunk_header = [0u8; 8];
        if file.read_exact(&mut chunk_header).is_err() {
            break;
        }
        let chunk_id = &chunk_header[..4];
        let size = u32::from_le_bytes([
            chunk_header[4],
            chunk_header[5],
            chunk_header[6],
            chunk_header[7],
        ]) as u64;
        if chunk_id == b"iXML" {
            let mut payload = vec![0u8; size as usize];
            if file.read_exact(&mut payload).is_err() {
                break;
            }
            let text = String::from_utf8_lossy(&payload);
            let text =
                text.trim_matches(|c| c == '\0' || c == ' ' || c == '\n' || c == '\r' || c == '\t');
            if let Ok(doc) = roxmltree::Document::parse(text) {
                let find = |tag: &str| {
                    doc.descendants()
                        .find(|n| n.has_tag_name(tag))
                        .and_then(|n| n.text())
                        .unwrap_or("")
                        .trim()
                        .to_string()
                };
                meta.scene = find("SCENE");
                meta.take = find("TAKE");
                let names: Vec<String> = doc
                    .descendants()
                    .filter(|n| n.has_tag_name("TRACK"))
                    .filter_map(|track| {
                        track
                            .descendants()
                            .find(|n| n.has_tag_name("NAME"))
                            .and_then(|n| n.text())
                            .map(|s| s.trim().to_string())
                            .filter(|s| !s.is_empty())
                    })
                    .collect();
                meta.tracks = names.join(", ");
            }
            if size & 1 == 1 {
                let _ = file.seek(SeekFrom::Current(1));
            }
        } else if chunk_id == b"bext" {
            let mut payload = vec![0u8; size.min(256) as usize];
            if file.read_exact(&mut payload).is_err() {
                break;
            }
            let end = payload
                .iter()
                .position(|&b| b == 0)
                .unwrap_or(payload.len());
            meta.description = String::from_utf8_lossy(&payload[..end]).trim().to_string();
            // Skip the rest of the bext chunk + padding.
            let consumed = payload.len() as u64;
            let _ = file.seek(SeekFrom::Current(
                (size - consumed) as i64 + (size & 1) as i64,
            ));
        } else {
            let _ = file.seek(SeekFrom::Current((size + (size & 1)) as i64));
        }
    }
    meta
}

// --- transcription -----------------------------------------------------------

pub fn extract_wav16k(src: &Path, dst: &Path) -> Result<(), String> {
    let ffmpeg = crate::probe::resolve_tool("ffmpeg")
        .ok_or("ffmpeg no esta disponible; instala ffmpeg para extraer audio mono 16 kHz")?;
    // presupuesto largo — extraer audio de una jornada entera
    // es legítimamente lento; solo caza el cuelgue infinito.
    crate::probe::run_checked_timeout(
        std::process::Command::new(ffmpeg)
            .args(["-y", "-v", "error", "-i"])
            .arg(src)
            .args(["-ac", "1", "-ar", "16000"])
            .arg(dst),
        crate::probe::TOOL_TIMEOUT_LONG,
    )
}

pub fn whisper_argv(
    whisper_bin: &str,
    model: &str,
    wav16k: &Path,
    out_base: &Path,
    language: &str,
) -> Vec<String> {
    // Single builder for the whisper-cli argv: if brew changes flags, touch here.
    vec![
        whisper_bin.to_string(),
        "-m".into(),
        model.to_string(),
        "--language".into(),
        language.to_string(),
        "--output-txt".into(),
        "--output-srt".into(),
        "--output-json".into(),
        "--output-file".into(),
        out_base.to_string_lossy().to_string(),
        "-f".into(),
        wav16k.to_string_lossy().to_string(),
    ]
}

fn file_stem(path: &Path) -> String {
    // Whisper concatenates ".txt" to the literal output-file; dotted Sound
    // Devices stems ("104.5-T003") must keep every component before the suffix.
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    match name.rsplit_once('.') {
        Some((stem, _ext)) if !stem.is_empty() => stem.to_string(),
        _ => name,
    }
}

fn transcribe_file(
    whisper_bin: &str,
    model: &str,
    row: &SoundRow,
    out_dir: &Path,
    language: &str,
    force: bool,
    extract: ExtractFn,
) -> Result<TranscriptResult, String> {
    let stem = file_stem(&row.path);
    let roll_dir = out_dir.join(&row.roll);
    let out_base = roll_dir.join(&stem);
    let outputs: Vec<PathBuf> = TRANSCRIPT_FORMATS
        .iter()
        .map(|fmt| roll_dir.join(format!("{stem}.{fmt}")))
        .collect();
    let meta = read_bwf_metadata(&row.path);
    let mut result = TranscriptResult {
        filename: row.filename.clone(),
        roll: row.roll.clone(),
        scene: meta.scene,
        take: meta.take,
        tracks: meta.tracks,
        status: String::new(),
    };
    if !force && outputs.iter().all(|p| p.exists()) {
        result.status = "skipped".to_string();
        return Ok(result);
    }
    std::fs::create_dir_all(&roll_dir).map_err(|e| e.to_string())?;
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let tmp =
        std::env::temp_dir().join(format!("onset_transcribe_{}_{}", std::process::id(), nanos));
    std::fs::create_dir_all(&tmp).map_err(|e| e.to_string())?;
    let wav16k = tmp.join(format!("{stem}_16k.wav"));
    let outcome = (|| {
        extract(&row.path, &wav16k)?;
        // whisper sobre horas de sonido es lento de verdad —
        // presupuesto largo, pero finito: un modelo colgado no puede dejar
        // la transcripción de la jornada girando para siempre.
        crate::probe::run_checked_timeout(
            std::process::Command::new(
                &whisper_argv(whisper_bin, model, &wav16k, &out_base, language)[0],
            )
            .args(&whisper_argv(whisper_bin, model, &wav16k, &out_base, language)[1..]),
            crate::probe::TOOL_TIMEOUT_LONG,
        )
    })();
    let _ = std::fs::remove_dir_all(&tmp);
    outcome?;
    result.status = "done".to_string();
    Ok(result)
}

fn write_transcripts_report(
    report_path: &Path,
    shootday: &str,
    model: &str,
    results: &[TranscriptResult],
) -> Result<(), String> {
    let mut lines = vec![
        format!("# Transcripts {shootday}"),
        String::new(),
        format!("Generated: {}", now_iso_seconds_tz()),
        format!("Model: `{model}`"),
        format!("Files: {}", results.len()),
        String::new(),
        "| File | Roll | Scene | Take | Tracks | Status |".to_string(),
        "| --- | --- | --- | --- | --- | --- |".to_string(),
    ];
    let dash = |s: &str| {
        if s.is_empty() {
            "-".to_string()
        } else {
            s.to_string()
        }
    };
    for r in results {
        lines.push(format!(
            "| {} | {} | {} | {} | {} | {} |",
            r.filename,
            r.roll,
            dash(&r.scene),
            dash(&r.take),
            dash(&r.tracks),
            r.status
        ));
    }
    lines.push(String::new());
    std::fs::write(report_path, lines.join("\n")).map_err(|e| e.to_string())
}

fn mirror_transcripts(src_dir: &Path, dst_dir: &Path) {
    let mut stack = vec![src_dir.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else if path.is_file() {
                if let Ok(rel) = path.strip_prefix(src_dir) {
                    let target = dst_dir.join(rel);
                    if let Some(parent) = target.parent() {
                        let _ = std::fs::create_dir_all(parent);
                    }
                    let _ = std::fs::copy(&path, &target);
                }
            }
        }
    }
}

// --- source discovery --------------------------------------------------------

fn sound_rows_in(layout: &crate::project::LayoutSpec, day_root: &Path) -> Vec<SoundRow> {
    let base = day_root.join(&layout.sound_media_dir);
    let mut rows = Vec::new();
    let Ok(entries) = std::fs::read_dir(&base) else {
        return rows;
    };
    let mut roll_dirs: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect();
    roll_dirs.sort_by_key(|p| {
        p.file_name()
            .map(|n| n.to_string_lossy().to_lowercase())
            .unwrap_or_default()
    });
    for roll_dir in roll_dirs {
        let roll = roll_dir
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        let mut files = Vec::new();
        let mut stack = vec![roll_dir.clone()];
        while let Some(dir) = stack.pop() {
            let Ok(children) = std::fs::read_dir(&dir) else {
                continue;
            };
            for child in children.flatten() {
                let path = child.path();
                let name = child.file_name().to_string_lossy().to_string();
                if path.is_dir() {
                    if !SONY_AUX_DIRS.contains(&name.as_str()) {
                        stack.push(path);
                    }
                } else if path.is_file()
                    && !name.starts_with('.')
                    && ext_matches(&path, &SOUND_MEDIA_EXTENSIONS)
                {
                    files.push(path);
                }
            }
        }
        files.sort_by_key(|p| p.to_string_lossy().to_lowercase());
        for path in files {
            let filename = path
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default();
            rows.push(SoundRow {
                roll: roll.clone(),
                path,
                filename,
            });
        }
    }
    rows
}

fn sanitize_roll(name: &str) -> String {
    // Same as re.sub(r"[^\w.-]+", "_", name).strip("_") or "CARD".
    let mut out = String::new();
    let mut last_us = false;
    for c in name.chars() {
        if c.is_alphanumeric() || c == '_' || c == '.' || c == '-' {
            out.push(c);
            last_us = false;
        } else if !last_us {
            out.push('_');
            last_us = true;
        }
    }
    let trimmed = out.trim_matches('_').to_string();
    if trimmed.is_empty() {
        "CARD".to_string()
    } else {
        trimmed
    }
}

fn card_sound_files(source: &Path) -> Vec<SoundRow> {
    let mut rows = Vec::new();
    if !source.exists() {
        return rows;
    }
    let roll = sanitize_roll(
        &source
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default(),
    );
    let mut files: Vec<PathBuf> = Vec::new();
    let mut stack = vec![source.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(children) = std::fs::read_dir(&dir) else {
            continue;
        };
        for child in children.flatten() {
            let path = child.path();
            if path.is_dir() {
                stack.push(path);
            } else if path.is_file() {
                // Hidden anywhere in the relative path (.Trashes, AppleDouble) is not media.
                let hidden = path
                    .strip_prefix(source)
                    .map(|rel| {
                        rel.components()
                            .any(|c| c.as_os_str().to_string_lossy().starts_with('.'))
                    })
                    .unwrap_or(true);
                if !hidden && ext_matches(&path, &SOUND_MEDIA_EXTENSIONS) {
                    files.push(path);
                }
            }
        }
    }
    files.sort_by_key(|p| p.to_string_lossy().to_lowercase());
    for path in files {
        let filename = path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        rows.push(SoundRow {
            roll: roll.clone(),
            path,
            filename,
        });
    }
    rows
}

pub fn volume_has_sound_files(volume: &Path, max_depth: usize) -> bool {
    let base_depth = volume.components().count();
    let mut stack = vec![volume.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        let depth = dir.components().count() - base_depth;
        for entry in entries.flatten() {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().to_string();
            if path.is_dir() {
                if depth < max_depth
                    && !name.starts_with('.')
                    && !SONY_AUX_DIRS.contains(&name.as_str())
                {
                    stack.push(path);
                }
            } else if path.is_file()
                && !name.starts_with('.')
                && ext_matches(&path, &SOUND_MEDIA_EXTENSIONS)
            {
                return true;
            }
        }
    }
    false
}

fn strip_trailing_index(name: &str) -> String {
    // "833 SD2" -> "833 sd" (drop trailing digits + separators), lowercased.
    let lower = name.to_lowercase();
    let trimmed =
        lower.trim_end_matches(|c: char| c.is_ascii_digit() || c == ' ' || c == '_' || c == '-');
    trimmed.trim().to_string()
}

fn resolve_sound_card(
    requested: Option<&str>,
    roots: &[PathBuf],
    volumes_dir: &Path,
) -> Option<PathBuf> {
    if let Some(req) = requested {
        let p = PathBuf::from(req);
        if p.exists() {
            return Some(p);
        }
    }
    let skip: Vec<PathBuf> = roots
        .iter()
        .filter_map(|r| std::fs::canonicalize(r).ok())
        .collect();
    let mut volumes: Vec<PathBuf> = std::fs::read_dir(volumes_dir)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            let name = p
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default();
            !p.is_symlink()
                && p.is_dir()
                && !name.starts_with('.')
                && std::fs::canonicalize(p)
                    .map(|c| !skip.contains(&c))
                    .unwrap_or(true)
        })
        .collect();
    let prefix = requested
        .map(|r| {
            let name = Path::new(r)
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default();
            strip_trailing_index(&name)
        })
        .unwrap_or_default();
    volumes.sort_by(|a, b| {
        let an = a
            .file_name()
            .map(|n| n.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        let bn = b
            .file_name()
            .map(|n| n.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        let a_sibling = !prefix.is_empty() && an.starts_with(&prefix);
        let b_sibling = !prefix.is_empty() && bn.starts_with(&prefix);
        b_sibling.cmp(&a_sibling).then(an.cmp(&bn))
    });
    volumes
        .into_iter()
        .find(|v| volume_has_sound_files(v, SOUND_PROBE_MAX_DEPTH))
}

// --- orchestration -----------------------------------------------------------

pub fn run_transcribe_sound(
    req: &TranscribeRequest,
    extract: ExtractFn,
) -> Result<TranscribeOutcome, String> {
    for root in std::iter::once(&req.root).chain(req.root2.iter()) {
        if !root.exists() {
            return Err(format!("el root {} no esta montado", root.display()));
        }
    }
    let canonical = canonical_shootday(&req.root, &req.shootday, &req.layout.production_dir);
    let whisper_bin = find_whisper_bin(req.whisper_bin.as_deref(), req.whisper_bin_env.as_deref())
        .ok_or(
            "whisper-cli no esta instalado: instala whisper-cpp (brew install whisper-cpp), \
         define ONSET_WHISPER_BIN o pasa --whisper-bin",
        )?;
    let model = resolve_whisper_model(
        req.model.as_deref(),
        req.model_env.as_deref(),
        &req.models_dir,
    )
    .ok_or(
        "no hay modelo whisper: pasa --model, define ONSET_WHISPER_MODEL o descarga uno con \
         --download-model small",
    )?;

    // Sound across the whole day group (a cross-midnight day is split by date).
    let mut rows: Vec<SoundRow> = Vec::new();
    for slug in day_group_slugs(&req.root, &req.shootday, &req.layout.production_dir) {
        rows.extend(sound_rows_in(
            &req.layout,
            &req.layout.production(&req.root, &slug),
        ));
    }

    let mut card: Option<PathBuf> = None;
    if rows.is_empty() {
        let mut roots = vec![req.root.clone()];
        if let Some(r2) = &req.root2 {
            roots.push(r2.clone());
        }
        card = resolve_sound_card(req.source.as_deref(), &roots, &req.volumes_dir);
        if let Some(c) = &card {
            rows = card_sound_files(c);
            if !rows.is_empty() {
                println!(
                    "Sound_Media sin WAVs: transcribiendo desde la tarjeta {}",
                    c.display()
                );
            }
        }
    }

    if rows.is_empty() {
        let sound_media = req
            .layout
            .production(&req.root, &canonical)
            .join(&req.layout.sound_media_dir);
        let mut message = format!("no hay WAVs de sonido en {}", sound_media.display());
        if !sound_media.exists() {
            message.push_str(" (la carpeta no existe)");
        }
        if let Some(c) = &card {
            message.push_str(&format!(" ni en la tarjeta {}", c.display()));
        } else if let Some(src) = &req.source {
            message.push_str(&format!(
                "; la tarjeta {src} no esta montada y ningun otro volumen montado tiene WAVs"
            ));
        } else {
            message.push_str(" ni en ningun volumen montado");
        }
        return Err(message);
    }

    let out_dir = transcripts_dir(&req.layout, &req.root, &canonical);
    std::fs::create_dir_all(&out_dir).map_err(|e| e.to_string())?;
    let mut results = Vec::new();
    for row in &rows {
        let result = transcribe_file(
            &whisper_bin,
            &model,
            row,
            &out_dir,
            &req.language,
            req.force,
            extract,
        )?;
        println!("{}: {}", row.filename, result.status);
        results.push(result);
    }
    let report = out_dir.join(format!("{canonical}_transcripts_report.md"));
    write_transcripts_report(&report, &canonical, &model, &results)?;
    if let Some(root2) = &req.root2 {
        mirror_transcripts(&out_dir, &transcripts_dir(&req.layout, root2, &canonical));
    }
    let done = results.iter().filter(|r| r.status == "done").count();
    Ok(TranscribeOutcome {
        canonical,
        done,
        total: results.len(),
        report,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    // `bundled_models_dir` is the env/exe glue around the pure precedence core
    // (`resolve_whisper_model_in`, integration-tested). This is the ONLY test in
    // the lib-test process that touches the process-global `ONSET_MODELS_DIR`, so
    // setting/removing it here cannot race another test (mirrors the
    // `ONSET_HELPERS_DIR` pattern in probe.rs).
    #[test]
    fn bundled_models_dir_honors_env_override() {
        let tmp = tempfile::tempdir().unwrap();
        std::env::set_var("ONSET_MODELS_DIR", tmp.path());
        assert_eq!(bundled_models_dir().as_deref(), Some(tmp.path()));
        std::env::remove_var("ONSET_MODELS_DIR");
        // No override and no model dir beside the test binary → nothing bundled.
        assert_eq!(bundled_models_dir(), None);
    }
}
