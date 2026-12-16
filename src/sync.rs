//! Day-level sync prep package (collect sources, CSV manifest, FCP7 XML grouped by
//! camera track, markdown report).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::common::{now_iso_seconds_tz, path_uri, xml_escape};
use crate::probe::ffprobe_json;
use crate::project::LayoutSpec;

pub use crate::common::{CAMERA_MEDIA_EXTENSIONS, SOUND_MEDIA_EXTENSIONS};

#[derive(Debug, Clone, Default)]
pub struct SyncRow {
    pub media_kind: String,
    pub track: String,
    pub roll: String,
    pub source: String,
    pub path: String,
    pub filename: String,
    pub duration: String,
    pub fps: String,
    pub timecode: String,
    pub time_reference: String,
    pub audio_channels: String,
    pub sample_rate: String,
    pub codec: String,
    pub width: String,
    pub height: String,
    pub size: String,
    pub mtime: String,
}

/// Group camera rolls like `A_CAM_A001` onto the `A_CAM` track and all
/// sound rolls onto `SOUND`.
pub fn sync_track_name(media_kind: &str, roll: &str) -> String {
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

fn media_files(layout: &LayoutSpec, day_root: &Path, media_kind: &str) -> Vec<SyncRow> {
    let extensions: &[&str] = if media_kind == "sound" {
        &SOUND_MEDIA_EXTENSIONS
    } else {
        &CAMERA_MEDIA_EXTENSIONS
    };
    let base = day_root.join(layout.media_subdir(media_kind));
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
        if media_kind == "sound" {
            let mut stack = vec![roll_dir.clone()];
            while let Some(dir) = stack.pop() {
                let Ok(children) = std::fs::read_dir(&dir) else {
                    continue;
                };
                for child in children.flatten() {
                    let path = child.path();
                    if path.is_dir() {
                        let name = child.file_name().to_string_lossy().to_string();
                        // Sony XDROOT aux dirs (Sub = camera sub-proxies) are not clips.
                        if !crate::common::SONY_AUX_DIRS.contains(&name.as_str()) {
                            stack.push(path);
                        }
                    } else if path.is_file() {
                        // Ocultos (".DS_Store", AppleDouble "._*.mxf" en exFAT) no son clips.
                        let hidden = path
                            .file_name()
                            .map(|n| n.to_string_lossy().starts_with('.'))
                            .unwrap_or(true);
                        if hidden {
                            continue;
                        }
                        let ext = path
                            .extension()
                            .map(|e| format!(".{}", e.to_string_lossy().to_lowercase()))
                            .unwrap_or_default();
                        if extensions.contains(&ext.as_str()) {
                            files.push(path);
                        }
                    }
                }
            }
        } else {
            // una fila por ClipGroup — el segmento primario
            // representa al clip; el spanning no genera clips falsos en el
            // timeline. Misma vista de agrupacion que report/verify
            // (clips::group_clips, punto unico).
            files = crate::clips::group_clips(&roll_dir)
                .into_iter()
                .filter_map(|group| group.essence.into_iter().next())
                .collect();
        }
        files.sort_by_key(|p| p.to_string_lossy().to_lowercase());
        for path in files {
            rows.push(SyncRow {
                media_kind: media_kind.to_string(),
                roll: roll.clone(),
                track: sync_track_name(media_kind, &roll),
                source: roll.clone(),
                path: path.to_string_lossy().to_string(),
                filename: path
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_default(),
                ..Default::default()
            });
        }
    }
    rows
}

fn enrich_metadata(row: &mut SyncRow) {
    let path = Path::new(&row.path);
    if let Ok(meta) = std::fs::metadata(path) {
        row.size = meta.len().to_string();
        if let Ok(modified) = meta.modified() {
            if let Ok(epoch) = modified.duration_since(std::time::UNIX_EPOCH) {
                row.mtime = epoch.as_secs().to_string();
            }
        }
    }
    let Some(probe) = ffprobe_json(path) else {
        return;
    };
    let format = probe.get("format");
    if let Some(duration) = format
        .and_then(|f| f.get("duration"))
        .and_then(|d| d.as_str())
    {
        row.duration = duration.to_string();
    }
    // Sony MXF guarda el TC en format.tags; los WAV BWF llevan time_reference.
    let ftags = format.and_then(|f| f.get("tags"));
    if let Some(tc) = ftags
        .and_then(|t| t.get("timecode").or_else(|| t.get("TIMECODE")))
        .and_then(|v| v.as_str())
    {
        row.timecode = tc.to_string();
    }
    if let Some(tr) = ftags
        .and_then(|t| t.get("time_reference"))
        .and_then(|v| v.as_str())
    {
        row.time_reference = tr.to_string();
    }
    let mut total_channels = 0i64;
    if let Some(streams) = probe.get("streams").and_then(|s| s.as_array()) {
        for stream in streams {
            let codec_type = stream
                .get("codec_type")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            if row.codec.is_empty() {
                if let Some(codec) = stream.get("codec_name").and_then(|v| v.as_str()) {
                    row.codec = codec.to_string();
                }
            }
            if row.timecode.is_empty() {
                if let Some(tc) = stream
                    .get("tags")
                    .and_then(|t| t.get("timecode").or_else(|| t.get("TIMECODE")))
                    .and_then(|v| v.as_str())
                {
                    row.timecode = tc.to_string();
                }
            }
            if codec_type == "video" {
                if row.fps.is_empty() {
                    if let Some(fps) = stream
                        .get("avg_frame_rate")
                        .or_else(|| stream.get("r_frame_rate"))
                        .and_then(|v| v.as_str())
                    {
                        row.fps = fps.to_string();
                    }
                }
                if row.width.is_empty() {
                    if let Some(width) = stream.get("width").and_then(|v| v.as_i64()) {
                        row.width = width.to_string();
                        row.height = stream
                            .get("height")
                            .and_then(|v| v.as_i64())
                            .map(|h| h.to_string())
                            .unwrap_or_default();
                    }
                }
            }
            if codec_type == "audio" {
                if let Some(channels) = stream.get("channels").and_then(|v| v.as_i64()) {
                    total_channels += channels;
                }
                if row.sample_rate.is_empty() {
                    if let Some(rate) = stream.get("sample_rate").and_then(|v| v.as_str()) {
                        row.sample_rate = rate.to_string();
                    }
                }
            }
        }
    }
    if total_channels > 0 {
        row.audio_channels = total_channels.to_string();
    }
}

pub fn collect_sync_sources(
    layout: &LayoutSpec,
    root: &Path,
    shootday: &str,
) -> (Vec<SyncRow>, Vec<String>) {
    // Una jornada que cruza medianoche vive en varias carpetas con fechas
    // distintas; se recogen todas.
    let mut rows = Vec::new();
    for slug in crate::common::day_group_slugs(root, shootday, &layout.production_dir) {
        let day_root = layout.production(root, &slug);
        rows.extend(media_files(layout, &day_root, "camera"));
        rows.extend(media_files(layout, &day_root, "sound"));
    }
    let mut warnings = Vec::new();
    if !rows.iter().any(|row| row.media_kind == "camera") {
        warnings.push("No camera media found".to_string());
    }
    if !rows.iter().any(|row| row.media_kind == "sound") {
        warnings.push("No sound media found".to_string());
    }
    for row in &mut rows {
        enrich_metadata(row);
    }
    rows.sort_by(|a, b| {
        let key = |row: &SyncRow| {
            (
                row.media_kind.clone(),
                row.track.clone(),
                row.roll.clone(),
                if !row.timecode.is_empty() {
                    row.timecode.clone()
                } else {
                    row.mtime.clone()
                },
                row.filename.clone(),
            )
        };
        key(a).cmp(&key(b))
    });
    (rows, warnings)
}

const CSV_FIELDS: [&str; 17] = [
    "media_kind",
    "track",
    "roll",
    "source",
    "filename",
    "path",
    "duration",
    "fps",
    "timecode",
    "time_reference",
    "audio_channels",
    "sample_rate",
    "codec",
    "width",
    "height",
    "size",
    "mtime",
];

fn write_sync_csv(path: &Path, rows: &[SyncRow]) -> std::io::Result<()> {
    // Standard CSV: terminate rows
    // with CRLF (RFC 4180). The `csv` crate defaults to LF, so set CRLF here or
    // the day-sync-prep package diverges from the field-validated engine.
    let mut writer = csv::WriterBuilder::new()
        .terminator(csv::Terminator::CRLF)
        .from_path(path)?;
    writer.write_record(CSV_FIELDS)?;
    for row in rows {
        writer.write_record([
            row.media_kind.as_str(),
            row.track.as_str(),
            row.roll.as_str(),
            row.source.as_str(),
            row.filename.as_str(),
            row.path.as_str(),
            row.duration.as_str(),
            row.fps.as_str(),
            row.timecode.as_str(),
            row.time_reference.as_str(),
            row.audio_channels.as_str(),
            row.sample_rate.as_str(),
            row.codec.as_str(),
            row.width.as_str(),
            row.height.as_str(),
            row.size.as_str(),
            row.mtime.as_str(),
        ])?;
    }
    writer.flush()
}

fn clip_duration_frames(row: &SyncRow, fallback_fps: i64) -> i64 {
    let seconds: f64 = row.duration.parse().unwrap_or(0.0);
    ((seconds * fallback_fps as f64).round() as i64).max(fallback_fps)
}

// --- FCP7 grammar (validated Resolve replica) --------------------------------
// Calcado de "un XML de jornada real" (export FCP7 de Resolve aceptado por
// editor): pista de video por cámara, audio de cámara enlazado, WAV poly
// expandido canal a canal, clips concatenados por TC. Ver
// (gramática).
const SEQUENCE_START_TC_HOURS: i64 = 1;

struct ParamSpec {
    name: &'static str,
    id: &'static str,
    value: Option<&'static str>,
    vmin: &'static str,
    vmax: &'static str,
}
struct FilterSpec {
    name: &'static str,
    effect_id: &'static str,
    effect_type: &'static str,
    media_type: &'static str,
    category: &'static str,
    params: &'static [ParamSpec],
}

const FCP7_VIDEO_FILTERS: [FilterSpec; 3] = [
    FilterSpec {
        name: "Basic Motion",
        effect_id: "basic",
        effect_type: "motion",
        media_type: "video",
        category: "motion",
        params: &[
            ParamSpec {
                name: "Scale",
                id: "scale",
                value: Some("100"),
                vmin: "1",
                vmax: "10000",
            },
            ParamSpec {
                name: "Center",
                id: "center",
                value: None,
                vmin: "",
                vmax: "",
            },
            ParamSpec {
                name: "Rotation",
                id: "rotation",
                value: Some("0"),
                vmin: "-100000",
                vmax: "100000",
            },
            ParamSpec {
                name: "Anchor Point",
                id: "centerOffset",
                value: None,
                vmin: "",
                vmax: "",
            },
        ],
    },
    FilterSpec {
        name: "Crop",
        effect_id: "crop",
        effect_type: "motion",
        media_type: "video",
        category: "motion",
        params: &[
            ParamSpec {
                name: "left",
                id: "left",
                value: Some("0"),
                vmin: "0",
                vmax: "100",
            },
            ParamSpec {
                name: "right",
                id: "right",
                value: Some("0"),
                vmin: "0",
                vmax: "100",
            },
            ParamSpec {
                name: "top",
                id: "top",
                value: Some("0"),
                vmin: "0",
                vmax: "100",
            },
            ParamSpec {
                name: "bottom",
                id: "bottom",
                value: Some("0"),
                vmin: "0",
                vmax: "100",
            },
        ],
    },
    FilterSpec {
        name: "Opacity",
        effect_id: "opacity",
        effect_type: "motion",
        media_type: "video",
        category: "motion",
        params: &[ParamSpec {
            name: "opacity",
            id: "opacity",
            value: Some("100"),
            vmin: "0",
            vmax: "100",
        }],
    },
];
const FCP7_AUDIO_FILTERS: [FilterSpec; 2] = [
    FilterSpec {
        name: "Audio Levels",
        effect_id: "audiolevels",
        effect_type: "audiolevels",
        media_type: "audio",
        category: "audiolevels",
        params: &[ParamSpec {
            name: "Level",
            id: "level",
            value: Some("1"),
            vmin: "1e-05",
            vmax: "31.6228",
        }],
    },
    FilterSpec {
        name: "Audio Pan",
        effect_id: "audiopan",
        effect_type: "audiopan",
        media_type: "audio",
        category: "audiopan",
        params: &[ParamSpec {
            name: "Pan",
            id: "pan",
            value: Some("0"),
            vmin: "-1",
            vmax: "1",
        }],
    },
];

/// Minimal XML element tree kept in memory so the
/// emitted document parses to the same structure (order, text, attributes).
struct El {
    tag: String,
    attrs: Vec<(String, String)>,
    children: Vec<El>,
    text: Option<String>,
}
impl El {
    fn new(tag: &str) -> El {
        El {
            tag: tag.to_string(),
            attrs: Vec::new(),
            children: Vec::new(),
            text: None,
        }
    }
    fn attr(mut self, k: &str, v: &str) -> El {
        self.attrs.push((k.to_string(), v.to_string()));
        self
    }
    fn with_text(mut self, t: &str) -> El {
        self.text = Some(t.to_string());
        self
    }
    fn leaf(tag: &str, text: &str) -> El {
        El::new(tag).with_text(text)
    }
    fn push(&mut self, child: El) {
        self.children.push(child);
    }
    fn serialize(&self, out: &mut String, indent: usize) {
        let pad = "    ".repeat(indent);
        out.push_str(&pad);
        out.push('<');
        out.push_str(&self.tag);
        for (k, v) in &self.attrs {
            out.push_str(&format!(" {}=\"{}\"", k, xml_escape(v)));
        }
        if self.children.is_empty() && self.text.is_none() {
            out.push_str(" />\n");
        } else if self.children.is_empty() {
            out.push('>');
            out.push_str(&xml_escape(self.text.as_deref().unwrap_or("")));
            out.push_str(&format!("</{}>\n", self.tag));
        } else {
            out.push_str(">\n");
            for child in &self.children {
                child.serialize(out, indent + 1);
            }
            out.push_str(&pad);
            out.push_str(&format!("</{}>\n", self.tag));
        }
    }
}

pub fn timecode_to_frames(timecode: &str, fps: i64) -> i64 {
    let cleaned = timecode.trim().replace(';', ":");
    let parts: Vec<&str> = cleaned.split(':').collect();
    if parts.len() != 4 {
        return 0;
    }
    let nums: Result<Vec<i64>, _> = parts.iter().map(|p| p.parse::<i64>()).collect();
    match nums {
        Ok(n) => ((n[0] * 3600 + n[1] * 60 + n[2]) * fps) + n[3],
        Err(_) => 0,
    }
}

pub fn frames_to_timecode(frames: i64, fps: i64) -> String {
    let frames = frames.max(0);
    let total_seconds = frames / fps;
    let frame = frames % fps;
    format!(
        "{:02}:{:02}:{:02}:{:02}",
        total_seconds / 3600,
        (total_seconds % 3600) / 60,
        total_seconds % 60,
        frame
    )
}

pub fn row_timecode_frames(row: &SyncRow, fps: i64) -> i64 {
    if !row.timecode.is_empty() {
        return timecode_to_frames(&row.timecode, fps);
    }
    if let (Ok(tr), Ok(sr)) = (
        row.time_reference.parse::<i64>(),
        row.sample_rate.parse::<f64>(),
    ) {
        if sr != 0.0 {
            return (tr as f64 / sr * fps as f64) as i64;
        }
    }
    0
}

/// Sequence frame rate for the FCP7 grammar: the integer `timebase` (the frame
/// grid FCP7 counts in), whether the real rate is the NTSC 1000/1001 reduction,
/// and whether timecode is drop-frame. Per Apple's FCP7 XML spec, drop-frame is
/// valid only at a 30 fps timebase, so `drop` implies `ntsc && timebase == 30`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rate {
    pub timebase: i64,
    pub ntsc: bool,
    pub drop: bool,
}

impl Rate {
    /// A plain integer (PAL/film) rate: no NTSC reduction, non-drop. Used by the
    /// existing 25 fps callers so their output stays byte-identical.
    pub fn non_drop(timebase: i64) -> Self {
        Rate {
            timebase: timebase.max(1),
            ntsc: false,
            drop: false,
        }
    }

    fn frames_to_timecode(&self, frames: i64) -> String {
        if self.drop {
            df_frames_to_timecode(frames, self.timebase)
        } else {
            frames_to_timecode(frames, self.timebase)
        }
    }

    fn timecode_to_frames(&self, timecode: &str) -> i64 {
        if self.drop {
            df_timecode_to_frames(timecode, self.timebase)
        } else {
            timecode_to_frames(timecode, self.timebase)
        }
    }

    fn row_timecode_frames(&self, row: &SyncRow) -> i64 {
        if !row.timecode.is_empty() {
            return self.timecode_to_frames(&row.timecode);
        }
        if let (Ok(tr), Ok(sr)) = (
            row.time_reference.parse::<i64>(),
            row.sample_rate.parse::<f64>(),
        ) {
            if sr != 0.0 {
                return (tr as f64 / sr * self.timebase as f64) as i64;
            }
        }
        0
    }
}

/// Drop-frame timecode string -> absolute frame number (SMPTE: drop 2 frame
/// numbers at the start of every minute except minutes divisible by 10).
fn df_timecode_to_frames(timecode: &str, timebase: i64) -> i64 {
    let cleaned = timecode.trim().replace(';', ":");
    let parts: Vec<&str> = cleaned.split(':').collect();
    if parts.len() != 4 {
        return 0;
    }
    let nums: Result<Vec<i64>, _> = parts.iter().map(|p| p.parse::<i64>()).collect();
    let Ok(n) = nums else { return 0 };
    let (hh, mm, ss, ff) = (n[0], n[1], n[2], n[3]);
    let drop = drop_count(timebase);
    let total_minutes = hh * 60 + mm;
    ((hh * 3600 + mm * 60 + ss) * timebase + ff) - drop * (total_minutes - total_minutes / 10)
}

/// Absolute frame number -> drop-frame timecode string (inverse of the above;
/// the canonical SMPTE/Heidelberger algorithm).
fn df_frames_to_timecode(frames: i64, timebase: i64) -> String {
    let frames = frames.max(0);
    let drop = drop_count(timebase);
    let frames_per_10min = timebase * 60 * 10 - drop * 9;
    let frames_per_min = timebase * 60 - drop;
    let d = frames / frames_per_10min;
    let m = frames % frames_per_10min;
    let adjusted = if m > drop {
        frames + drop * 9 * d + drop * ((m - drop) / frames_per_min)
    } else {
        frames + drop * 9 * d
    };
    format!(
        "{:02}:{:02}:{:02};{:02}",
        adjusted / timebase / 3600,
        (adjusted / timebase / 60) % 60,
        (adjusted / timebase) % 60,
        adjusted % timebase
    )
}

/// Frame numbers dropped per minute for a drop-frame timebase (2 at 30 fps).
fn drop_count(timebase: i64) -> i64 {
    // 0.066666 * fps rounded = 2 at 30. Only timebase 30 is drop-frame in FCP7.
    ((timebase as f64) * 0.066_666).round() as i64
}

fn row_channels(row: &SyncRow) -> i64 {
    row.audio_channels.parse::<i64>().unwrap_or(0)
}

/// The same card re-ingested into two rolls yields identical copies (same name
/// and size); the validated reference places each clip once, keeping the
/// largest (a smaller same-name copy is a truncated re-ingest).
pub fn dedupe_sync_rows(rows: &[SyncRow]) -> (Vec<SyncRow>, Vec<String>) {
    let row_size = |r: &SyncRow| r.size.parse::<i64>().unwrap_or(0);
    let mut keys: Vec<(String, String, String)> = Vec::new();
    let mut groups: Vec<Vec<usize>> = Vec::new();
    for (i, row) in rows.iter().enumerate() {
        let key = (
            row.media_kind.clone(),
            row.track.clone(),
            row.filename.clone(),
        );
        match keys.iter().position(|k| k == &key) {
            Some(p) => groups[p].push(i),
            None => {
                keys.push(key);
                groups.push(vec![i]);
            }
        }
    }
    let mut keep = vec![false; rows.len()];
    let mut warnings = Vec::new();
    for idxs in &groups {
        if idxs.len() == 1 {
            keep[idxs[0]] = true;
            continue;
        }
        let keep_idx = *idxs
            .iter()
            .max_by(|&&a, &&b| {
                (row_size(&rows[a]), &rows[a].roll).cmp(&(row_size(&rows[b]), &rows[b].roll))
            })
            .unwrap();
        keep[keep_idx] = true;
        for &i in idxs {
            if i == keep_idx {
                continue;
            }
            if row_size(&rows[i]) != row_size(&rows[keep_idx]) {
                warnings.push(format!(
                    "Posible copia incompleta omitida del XML: {} ({} bytes; se usa {} con {} bytes)",
                    rows[i].path, rows[i].size, rows[keep_idx].roll, rows[keep_idx].size
                ));
            } else {
                warnings.push(format!(
                    "Duplicado identico omitido del XML: {} (se usa la copia de {})",
                    rows[i].path, rows[keep_idx].roll
                ));
            }
        }
    }
    let kept = rows
        .iter()
        .enumerate()
        .filter(|(i, _)| keep[*i])
        .map(|(_, r)| r.clone())
        .collect();
    (kept, warnings)
}

fn clip_base(filename: &str, used: &mut std::collections::BTreeSet<String>) -> String {
    let mut base = filename.to_string();
    let mut counter = 2;
    while used.contains(&base) {
        base = format!("{filename} ({counter})");
        counter += 1;
    }
    used.insert(base.clone());
    base
}

fn layout(indices: &[usize], rows: &[SyncRow], rate: Rate) -> Vec<(usize, i64, i64)> {
    let mut ordered = indices.to_vec();
    ordered.sort_by(|&a, &b| {
        (rate.row_timecode_frames(&rows[a]), &rows[a].filename)
            .cmp(&(rate.row_timecode_frames(&rows[b]), &rows[b].filename))
    });
    let mut out = Vec::new();
    let mut cursor = 0i64;
    for i in ordered {
        let dur = clip_duration_frames(&rows[i], rate.timebase);
        out.push((i, cursor, dur));
        cursor += dur;
    }
    out
}

fn el_rate(rate: Rate) -> El {
    let mut el = El::new("rate");
    el.push(El::leaf("timebase", &rate.timebase.to_string()));
    el.push(El::leaf("ntsc", if rate.ntsc { "TRUE" } else { "FALSE" }));
    el
}

fn el_timecode(frames: i64, rate: Rate, with_frame: bool) -> El {
    let mut tc = El::new("timecode");
    tc.push(El::leaf("string", &rate.frames_to_timecode(frames)));
    if with_frame {
        tc.push(El::leaf("frame", &frames.to_string()));
    }
    tc.push(El::leaf(
        "displayformat",
        if rate.drop { "DF" } else { "NDF" },
    ));
    tc.push(el_rate(rate));
    tc
}

fn push_clip_header(clip: &mut El, row: &SyncRow, start: i64, duration: i64, rate: Rate) {
    clip.push(El::leaf("name", &row.filename));
    clip.push(El::leaf("duration", &duration.to_string()));
    clip.push(el_rate(rate));
    clip.push(El::leaf("start", &start.to_string()));
    clip.push(El::leaf("end", &(start + duration).to_string()));
    clip.push(El::leaf("enabled", "TRUE"));
    clip.push(El::leaf("in", "0"));
    clip.push(El::leaf("out", &duration.to_string()));
}

fn el_file_def(file_id: &str, row: &SyncRow, duration: i64, rate: Rate) -> El {
    let mut file = El::new("file").attr("id", file_id);
    file.push(El::leaf("duration", &duration.to_string()));
    file.push(el_rate(rate));
    file.push(El::leaf("name", &row.filename));
    file.push(El::leaf("pathurl", &path_uri(Path::new(&row.path))));
    let is_sound = row.media_kind == "sound";
    file.push(el_timecode(rate.row_timecode_frames(row), rate, is_sound));
    let mut media = El::new("media");
    if !is_sound {
        let mut video = El::new("video");
        video.push(El::leaf("duration", &duration.to_string()));
        if !row.width.is_empty() {
            let mut ch = El::new("samplecharacteristics");
            ch.push(El::leaf("width", &row.width));
            ch.push(El::leaf("height", &row.height));
            video.push(ch);
        }
        media.push(video);
    }
    let channels = row_channels(row);
    if channels > 0 {
        let mut audio = El::new("audio");
        audio.push(El::leaf("channelcount", &channels.to_string()));
        media.push(audio);
    }
    file.push(media);
    file
}

fn push_filters(clip: &mut El, specs: &[FilterSpec], start: i64, end: i64) {
    for spec in specs {
        let mut filter = El::new("filter");
        filter.push(El::leaf("enabled", "TRUE"));
        filter.push(El::leaf("start", &start.to_string()));
        filter.push(El::leaf("end", &end.to_string()));
        let mut effect = El::new("effect");
        effect.push(El::leaf("name", spec.name));
        effect.push(El::leaf("effectid", spec.effect_id));
        effect.push(El::leaf("effecttype", spec.effect_type));
        effect.push(El::leaf("mediatype", spec.media_type));
        effect.push(El::leaf("effectcategory", spec.category));
        for p in spec.params {
            let mut param = El::new("parameter");
            param.push(El::leaf("name", p.name));
            param.push(El::leaf("parameterid", p.id));
            match p.value {
                None => {
                    let mut value = El::new("value");
                    value.push(El::leaf("horiz", "0"));
                    value.push(El::leaf("vert", "0"));
                    param.push(value);
                }
                Some(v) => {
                    param.push(El::leaf("value", v));
                    param.push(El::leaf("valuemin", p.vmin));
                    param.push(El::leaf("valuemax", p.vmax));
                }
            }
            effect.push(param);
        }
        filter.push(effect);
        clip.push(filter);
    }
}

fn push_links(
    clip: &mut El,
    refs: &[(String, &str)],
    own_id: &str,
    emitted: &std::collections::BTreeSet<String>,
) {
    // Resolve marca mediatype solo en links a clipitems ya emitidos en el doc.
    for (ref_id, media_type) in refs {
        let mut link = El::new("link");
        link.push(El::leaf("linkclipref", ref_id));
        if ref_id != own_id && emitted.contains(ref_id) {
            link.push(El::leaf("mediatype", media_type));
        }
        clip.push(link);
    }
}

fn sound_channel_id(base: &str, channel: i64) -> String {
    format!("{} {}", base, if channel == 1 { 0 } else { channel })
}

pub fn write_fcp7_xml(
    path: &Path,
    shootday: &str,
    rows: &[SyncRow],
    rate: Rate,
) -> std::io::Result<()> {
    use std::collections::BTreeSet;
    let deduped = dedupe_sync_rows(rows).0;

    let mut camera_tracks: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    let mut sound_idx: Vec<usize> = Vec::new();
    for (i, row) in deduped.iter().enumerate() {
        if row.media_kind == "sound" {
            sound_idx.push(i);
        } else {
            camera_tracks.entry(row.track.clone()).or_default().push(i);
        }
    }

    let mut used_bases: BTreeSet<String> = BTreeSet::new();
    // (base, row index, start, duration) per camera track, in sorted-camera order.
    let mut camera_layouts: Vec<Vec<(String, usize, i64, i64)>> = Vec::new();
    for idxs in camera_tracks.values() {
        let mut track_layout = Vec::new();
        for (i, start, dur) in layout(idxs, &deduped, rate) {
            let base = clip_base(&deduped[i].filename, &mut used_bases);
            track_layout.push((base, i, start, dur));
        }
        camera_layouts.push(track_layout);
    }
    let mut sound_layout: Vec<(String, usize, i64, i64)> = Vec::new();
    for (i, start, dur) in layout(&sound_idx, &deduped, rate) {
        let base = clip_base(&deduped[i].filename, &mut used_bases);
        sound_layout.push((base, i, start, dur));
    }
    let sound_track_count = sound_layout
        .iter()
        .map(|(_, i, _, _)| row_channels(&deduped[*i]).max(1))
        .max()
        .unwrap_or(0);

    let mut track_ends: Vec<i64> = camera_layouts
        .iter()
        .filter_map(|v| v.last().map(|(_, _, s, d)| s + d))
        .collect();
    if let Some((_, _, s, d)) = sound_layout.last() {
        track_ends.push(s + d);
    }
    let sequence_duration = track_ends.into_iter().max().unwrap_or(0);

    let mut emitted: BTreeSet<String> = BTreeSet::new();

    // Video tracks (one per camera, sorted by name; no <name> element).
    let mut video = El::new("video");
    for track_layout in &camera_layouts {
        let mut track = El::new("track");
        for (base, i, start, dur) in track_layout {
            let row = &deduped[*i];
            let mut clip = El::new("clipitem").attr("id", &format!("{base} 0"));
            push_clip_header(&mut clip, row, *start, *dur, rate);
            clip.push(el_file_def(&format!("{base} 2"), row, *dur, rate));
            clip.push(El::leaf("compositemode", "normal"));
            push_filters(&mut clip, &FCP7_VIDEO_FILTERS, 0, *dur);
            if row_channels(row) > 0 {
                let refs = vec![
                    (format!("{base} 0"), "video"),
                    (format!("{base} 3"), "audio"),
                ];
                push_links(&mut clip, &refs, &format!("{base} 0"), &emitted);
            }
            clip.push(El::new("comments"));
            emitted.insert(format!("{base} 0"));
            track.push(clip);
        }
        track.push(El::leaf("enabled", "TRUE"));
        track.push(El::leaf("locked", "FALSE"));
        video.push(track);
    }
    // Video format block: dimensions of the first camera clip that has them.
    let format_row = camera_layouts
        .iter()
        .flatten()
        .map(|(_, i, _, _)| &deduped[*i])
        .find(|r| !r.width.is_empty());
    let mut format_el = El::new("format");
    let mut characteristics = El::new("samplecharacteristics");
    if let Some(row) = format_row {
        characteristics.push(El::leaf("width", &row.width));
        characteristics.push(El::leaf("height", &row.height));
    }
    characteristics.push(El::leaf("pixelaspectratio", "square"));
    characteristics.push(el_rate(rate));
    let mut codec = El::new("codec");
    let mut appdata = El::new("appspecificdata");
    appdata.push(El::leaf("appname", "Final Cut Pro"));
    appdata.push(El::leaf("appmanufacturer", "Apple Inc."));
    let mut data = El::new("data");
    data.push(El::new("qtcodec"));
    appdata.push(data);
    codec.push(appdata);
    characteristics.push(codec);
    format_el.push(characteristics);
    video.push(format_el);

    // Audio: one camera-audio track per camera with audio, then sound channels.
    let mut audio = El::new("audio");
    for track_layout in &camera_layouts {
        if !track_layout
            .iter()
            .any(|(_, i, _, _)| row_channels(&deduped[*i]) > 0)
        {
            continue;
        }
        let mut track = El::new("track");
        for (base, i, start, dur) in track_layout {
            let row = &deduped[*i];
            if row_channels(row) == 0 {
                continue;
            }
            let mut clip = El::new("clipitem").attr("id", &format!("{base} 3"));
            push_clip_header(&mut clip, row, *start, *dur, rate);
            clip.push(El::new("file").attr("id", &format!("{base} 2")));
            let mut sourcetrack = El::new("sourcetrack");
            sourcetrack.push(El::leaf("mediatype", "audio"));
            sourcetrack.push(El::leaf("trackindex", "1"));
            clip.push(sourcetrack);
            push_filters(&mut clip, &FCP7_AUDIO_FILTERS, 0, *dur);
            let refs = vec![
                (format!("{base} 0"), "video"),
                (format!("{base} 3"), "audio"),
            ];
            push_links(&mut clip, &refs, &format!("{base} 3"), &emitted);
            clip.push(El::new("comments"));
            emitted.insert(format!("{base} 3"));
            track.push(clip);
        }
        track.push(El::leaf("enabled", "TRUE"));
        track.push(El::leaf("locked", "FALSE"));
        audio.push(track);
    }
    for channel in 1..=sound_track_count {
        let mut track = El::new("track");
        for (base, i, start, dur) in &sound_layout {
            let row = &deduped[*i];
            let channels = row_channels(row).max(1);
            if channel > channels {
                continue;
            }
            let own_id = sound_channel_id(base, channel);
            let mut clip = El::new("clipitem").attr("id", &own_id);
            push_clip_header(&mut clip, row, *start, *dur, rate);
            if channel == 1 {
                clip.push(el_file_def(&format!("{base} 1"), row, *dur, rate));
            } else {
                clip.push(El::new("file").attr("id", &format!("{base} 1")));
            }
            let mut sourcetrack = El::new("sourcetrack");
            sourcetrack.push(El::leaf("mediatype", "audio"));
            sourcetrack.push(El::leaf("trackindex", &channel.to_string()));
            clip.push(sourcetrack);
            push_filters(&mut clip, &FCP7_AUDIO_FILTERS, 0, *dur);
            // Links are a set; emit the canonical ascending channel order.
            let refs: Vec<(String, &str)> = (1..=channels)
                .map(|idx| (sound_channel_id(base, idx), "audio"))
                .collect();
            push_links(&mut clip, &refs, &own_id, &emitted);
            clip.push(El::new("comments"));
            emitted.insert(own_id);
            track.push(clip);
        }
        track.push(El::leaf("enabled", "TRUE"));
        track.push(El::leaf("locked", "FALSE"));
        audio.push(track);
    }

    let mut sequence = El::new("sequence");
    sequence.push(El::leaf("name", &format!("{shootday}_sync_input")));
    sequence.push(El::leaf("duration", &sequence_duration.to_string()));
    sequence.push(el_rate(rate));
    sequence.push(El::leaf("in", "-1"));
    sequence.push(El::leaf("out", "-1"));
    sequence.push(el_timecode(
        SEQUENCE_START_TC_HOURS * 3600 * rate.timebase,
        rate,
        true,
    ));
    let mut media = El::new("media");
    media.push(video);
    media.push(audio);
    sequence.push(media);
    let mut xmeml = El::new("xmeml").attr("version", "5");
    xmeml.push(sequence);

    let mut out = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE xmeml>\n");
    xmeml.serialize(&mut out, 0);
    std::fs::write(path, out)
}

fn write_sync_report(
    path: &Path,
    shootday: &str,
    rows: &[SyncRow],
    warnings: &[String],
    xml_path: &Path,
    csv_path: &Path,
) -> std::io::Result<()> {
    let camera_count = rows.iter().filter(|row| row.media_kind == "camera").count();
    let sound_count = rows.iter().filter(|row| row.media_kind == "sound").count();
    let mut lines = vec![
        "# Sync Prep Report".to_string(),
        String::new(),
        format!("Generated: {}", now_iso_seconds_tz()),
        format!("Shootday: `{shootday}`"),
        String::new(),
        "## Outputs".to_string(),
        String::new(),
        format!("- Sync XML: `{}`", xml_path.display()),
        format!("- Source CSV: `{}`", csv_path.display()),
        String::new(),
        "## Source Counts".to_string(),
        String::new(),
        format!("- Camera clips: `{camera_count}`"),
        format!("- Sound files: `{sound_count}`"),
        format!("- Total rows: `{}`", rows.len()),
        String::new(),
        "## Warnings".to_string(),
        String::new(),
    ];
    if warnings.is_empty() {
        lines.push("- None".to_string());
    } else {
        lines.extend(warnings.iter().map(|warning| format!("- {warning}")));
    }
    lines.extend([
        String::new(),
        "## Sync Notes".to_string(),
        String::new(),
        "- Import this XML in the sync tool or editor as the clean day timeline.".to_string(),
        "- Keep cameras and sound on separate tracks before synchronizing.".to_string(),
        "- The XML references original files under `01_PRODUCTION`; do not move sealed rolls after prep."
            .to_string(),
    ]);
    std::fs::write(path, lines.join("\n") + "\n")
}

/// Build the sequence [`Rate`] from the `--fps` flag (or "auto", reading the
/// footage's frame rate). The timebase is the rounded integer rate (30000/1001 ->
/// 30); ntsc is set when the source is the 1000/1001 reduction (rational denom
/// 1001, or a non-integer explicit `--fps` like "29.97"); drop is NTSC at a 30 fps
/// timebase (Apple's FCP7 rule that DF is valid only at 30 fps).
fn sync_prep_rate(requested: &str, rows: &[SyncRow]) -> Result<Rate, String> {
    let (timebase, ntsc) = if requested != "auto" {
        let value = requested
            .parse::<f64>()
            .map_err(|_| "--fps debe ser auto o un numero".to_string())?;
        rate_from_value(value)
    } else {
        rows.iter()
            .find_map(|row| rate_from_fps_field(&row.fps))
            .unwrap_or((25, false))
    };
    let timebase = timebase.max(1);
    Ok(Rate {
        timebase,
        ntsc,
        drop: ntsc && timebase == 30,
    })
}

/// `(timebase, ntsc)` from a ffprobe fps field: "num/denom" (denom 1001 => NTSC)
/// or a bare number. Returns `None` for an empty/unparseable field.
fn rate_from_fps_field(raw: &str) -> Option<(i64, bool)> {
    if let Some((left, right)) = raw.split_once('/') {
        let (num, denom) = (left.parse::<f64>().ok()?, right.parse::<f64>().ok()?);
        if denom == 0.0 {
            return None;
        }
        let timebase = (num / denom).round() as i64;
        return Some((timebase, denom == 1001.0));
    }
    if raw.is_empty() {
        return None;
    }
    raw.parse::<f64>().ok().map(rate_from_value)
}

/// `(timebase, ntsc)` from a decimal rate: a non-integer value (29.97, 23.976)
/// means the NTSC 1000/1001 reduction; an integer (24, 25, 30) does not.
fn rate_from_value(value: f64) -> (i64, bool) {
    let timebase = value.round() as i64;
    (timebase, (value - value.round()).abs() > 1e-6)
}

pub fn sync_dir(layout: &LayoutSpec, root: &Path, shootday: &str) -> PathBuf {
    layout.dailies(root, shootday).join("SYNC")
}

/// Generate the full sync prep package for one root. Returns the SYNC dir.
pub fn write_sync_package(
    layout: &LayoutSpec,
    root: &Path,
    shootday: &str,
    fps: &str,
) -> Result<PathBuf, String> {
    // El paquete consolidado vive bajo la fecha canonica (la mas temprana del
    // grupo), no bajo la fecha con que se ejecuto el comando.
    let canonical = crate::common::canonical_shootday(root, shootday, &layout.production_dir);
    let (rows, mut warnings) = collect_sync_sources(layout, root, shootday);
    // El reporte avisa de re-ingestas omitidas del XML (dedupe).
    warnings.extend(dedupe_sync_rows(&rows).1);
    let target = sync_dir(layout, root, &canonical);
    std::fs::create_dir_all(&target).map_err(|e| e.to_string())?;
    let csv_path = target.join(format!("{canonical}_sync_sources.csv"));
    let xml_path = target.join(format!("{canonical}_sync_input.xml"));
    let report_path = target.join(format!("{canonical}_sync_prep_report.md"));
    let rate = sync_prep_rate(fps, &rows)?;
    write_sync_csv(&csv_path, &rows).map_err(|e| e.to_string())?;
    write_fcp7_xml(&xml_path, &canonical, &rows, rate).map_err(|e| e.to_string())?;
    write_sync_report(
        &report_path,
        &canonical,
        &rows,
        &warnings,
        &xml_path,
        &csv_path,
    )
    .map_err(|e| e.to_string())?;
    Ok(target)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn camera_row_fps(fps: &str) -> SyncRow {
        SyncRow {
            media_kind: "camera".into(),
            track: "C1".into(),
            roll: "C1_A001".into(),
            source: "C1_A001".into(),
            path: "/x/C1_A001/A.MXF".into(),
            filename: "A.MXF".into(),
            duration: "10.0".into(),
            fps: fps.into(),
            timecode: "01:00:00:00".into(),
            time_reference: String::new(),
            audio_channels: "2".into(),
            sample_rate: "48000".into(),
            codec: "h264".into(),
            width: "1920".into(),
            height: "1080".into(),
            size: "1".into(),
            mtime: "1".into(),
        }
    }

    #[test]
    fn df_timecode_round_trips_known_smpte_vectors() {
        // 29.97 drop-frame: published SMPTE values incl. the every-10th-minute
        // boundary where NO frames are dropped.
        for (tc, frame) in [
            ("00:00:00;00", 0),
            ("00:01:00;02", 1800),
            ("00:09:59;29", 17981),
            ("00:10:00;00", 17982),
        ] {
            assert_eq!(df_timecode_to_frames(tc, 30), frame, "parse {tc}");
            assert_eq!(df_frames_to_timecode(frame, 30), tc, "format {frame}");
        }
    }

    #[test]
    fn sync_prep_rate_classifies_ntsc_and_drop() {
        // auto, from the footage rational
        let r = sync_prep_rate("auto", &[camera_row_fps("30000/1001")]).unwrap();
        assert_eq!((r.timebase, r.ntsc, r.drop), (30, true, true));
        let r = sync_prep_rate("auto", &[camera_row_fps("24000/1001")]).unwrap();
        assert_eq!((r.timebase, r.ntsc, r.drop), (24, true, false));
        let r = sync_prep_rate("auto", &[camera_row_fps("60000/1001")]).unwrap();
        assert_eq!((r.timebase, r.ntsc, r.drop), (60, true, false));
        let r = sync_prep_rate("auto", &[camera_row_fps("25/1")]).unwrap();
        assert_eq!((r.timebase, r.ntsc, r.drop), (25, false, false));
        // explicit --fps: a non-integer means NTSC reduction
        let r = sync_prep_rate("29.97", &[]).unwrap();
        assert_eq!((r.timebase, r.ntsc, r.drop), (30, true, true));
        let r = sync_prep_rate("23.976", &[]).unwrap();
        assert_eq!((r.timebase, r.ntsc, r.drop), (24, true, false));
        let r = sync_prep_rate("25", &[]).unwrap();
        assert_eq!((r.timebase, r.ntsc, r.drop), (25, false, false));
        // no footage rate -> the 25 fps seed (preserves the legacy default)
        let r = sync_prep_rate("auto", &[]).unwrap();
        assert_eq!((r.timebase, r.ntsc, r.drop), (25, false, false));
    }

    #[test]
    fn non_drop_rate_matches_the_legacy_integer_helpers() {
        // The PAL/integer path must be byte-identical to the pre-existing helpers.
        let r = Rate::non_drop(25);
        assert_eq!(r.frames_to_timecode(918800), frames_to_timecode(918800, 25));
        assert_eq!(
            r.timecode_to_frames("10:12:32:00"),
            timecode_to_frames("10:12:32:00", 25)
        );
    }
}
