//! Camera report. Probes clips with ffprobe, extracts three JPEG stills per clip
//! with ffmpeg, parses Sony *M01.XML sidecars, and writes a self-contained report
//! package plus Resolve metadata (CSV/ALE/alias map). Optional PDF (see report_pdf).

use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};
use std::process::Command;

use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::common::{now_iso_seconds_tz, safe_token_or_untitled, seconds_text};
use crate::metadata::{
    value_str, write_alias_map, write_amf_looks_for_report, write_metadata_ale, write_metadata_csv,
    write_resolve_metadata_xml,
};
use crate::probe::{
    ffprobe_json_strict, first_stream, probe_timecode, resolve_tool, run_checked_timeout,
    TOOL_TIMEOUT_QUICK,
};
use crate::strings::trf;

/// Display name used in report artifacts (HTML, JSON, PDF watermark). Taken from
/// the product branding so a white-label build never leaks a hardcoded name.
pub fn app_name() -> String {
    format!("{} Camera Report", crate::branding::app_name())
}

pub use crate::common::CAMERA_MEDIA_EXTENSIONS as MEDIA_EXTENSIONS;

pub struct ReportRequest {
    pub source: PathBuf,
    pub output: Option<PathBuf>,
    pub root: Option<PathBuf>,
    pub shootday: String,
    pub camera: String,
    pub roll: String,
    pub project: String,
    pub pdf: bool,
    pub no_thumbnails: bool,
    pub force: bool,
    pub limit: Option<usize>,
    pub expected_width: i64,
    pub expected_height: i64,
    pub expected_fps: Option<f64>,
    /// Project layout for the FI dir names (cornerstone 16.G). Defaults to the
    /// neutral seed via `LayoutSpec::default()`.
    pub layout: crate::project::LayoutSpec,
    /// ACES 2.0 / CDL color configuration. `None` keeps ALE/XML backwards
    /// compatible with the original Resolve/Avid column set.
    pub no_color_metadata: bool,
    pub color: Option<crate::project::ColorSpec>,
}

pub struct ReportResult {
    pub output: PathBuf,
    pub html: PathBuf,
    pub data: PathBuf,
    pub resolve_csv: PathBuf,
    pub resolve_ale: PathBuf,
    pub alias_map: PathBuf,
    pub resolve_xml: PathBuf,
    pub amf_paths: Vec<PathBuf>,
    pub manifest: PathBuf,
    pub pdf: Option<PathBuf>,
    pub media_count: usize,
    pub summary: Value,
}

// ---------- Sony sidecar XML ----------

fn bcd_pair(pair: &str) -> Option<u32> {
    let value = u32::from_str_radix(pair, 16).ok()? & 0x3F;
    let tens = (value >> 4) & 0x0F;
    let ones = value & 0x0F;
    if tens > 9 || ones > 9 {
        return None;
    }
    Some(tens * 10 + ones)
}

pub fn decode_sony_ltc(value: &str) -> Option<String> {
    if value.len() < 8 || !value.is_ascii() {
        return None;
    }
    let pairs: Vec<&str> = (0..4).map(|i| &value[i * 2..i * 2 + 2]).collect();
    let decoded: Vec<u32> = pairs
        .iter()
        .rev()
        .map(|p| bcd_pair(p))
        .collect::<Option<Vec<_>>>()?;
    Some(format!(
        "{:02}:{:02}:{:02}:{:02}",
        decoded[0], decoded[1], decoded[2], decoded[3]
    ))
}

// El lookup historico `sidecar_xml` (candidatos {stem}M01.XML -> {stem}.XML)
// vive ahora en clips.rs::xml_sidecar: el XML llega con el ClipGroup y este
// modulo solo lo parsea.

fn parse_sony_xml(path: Option<PathBuf>) -> Value {
    let Some(path) = path else {
        return json!({});
    };
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(_) => return json!({"xmlPath": path.to_string_lossy(), "xmlError": "read_error"}),
    };
    let doc = match roxmltree::Document::parse(&text) {
        Ok(doc) => doc,
        Err(_) => return json!({"xmlPath": path.to_string_lossy(), "xmlError": "parse_error"}),
    };
    fn set(data: &mut serde_json::Map<String, Value>, key: &str, value: Option<&str>) {
        if let Some(value) = value {
            data.insert(key.to_string(), json!(value));
        }
    }
    let mut data = serde_json::Map::new();
    data.insert("xmlPath".into(), json!(path.to_string_lossy()));
    for elem in doc.descendants().filter(|n| n.is_element()) {
        let name = elem.tag_name().name();
        let attr = |key: &str| elem.attribute(key);
        match name {
            "CreationDate" => set(&mut data, "creationDate", attr("value")),
            "Duration" => set(&mut data, "xmlDurationFrames", attr("value")),
            "LtcChange" if attr("frameCount") == Some("0") => {
                if let Some(decoded) = attr("value").and_then(decode_sony_ltc) {
                    data.insert("timecode".into(), json!(decoded));
                }
            }
            "VideoFrame" => {
                set(&mut data, "videoCodecXml", attr("videoCodec"));
                set(&mut data, "captureFpsXml", attr("captureFps"));
                set(&mut data, "formatFpsXml", attr("formatFps"));
            }
            "VideoLayout" => {
                set(&mut data, "widthXml", attr("pixel"));
                set(&mut data, "heightXml", attr("numOfVerticalLine"));
                set(&mut data, "aspectRatioXml", attr("aspectRatio"));
            }
            "AudioFormat" => set(&mut data, "audioChannelsXml", attr("numOfChannel")),
            "Device" => {
                set(&mut data, "manufacturer", attr("manufacturer"));
                set(&mut data, "modelName", attr("modelName"));
                set(&mut data, "serialNo", attr("serialNo"));
            }
            "Element" => {
                if attr("software").is_some() {
                    set(&mut data, "firmware", attr("software"));
                }
            }
            "Lens" => set(&mut data, "lens", attr("modelName")),
            "Item" => match attr("name") {
                Some("CaptureGammaEquation") => set(&mut data, "captureGamma", attr("value")),
                Some("CaptureColorPrimaries") => set(&mut data, "captureColor", attr("value")),
                Some("CodingEquations") => set(&mut data, "codingEquations", attr("value")),
                _ => {}
            },
            _ => {}
        }
    }
    Value::Object(data)
}

// ---------- timecode math ----------

fn tc_to_frames(timecode: &str, fps: i64) -> Option<i64> {
    let cleaned = timecode.replace(';', ":");
    let parts: Vec<&str> = cleaned.split(':').collect();
    if parts.len() != 4 {
        return None;
    }
    let values: Vec<i64> = parts
        .iter()
        .map(|p| p.parse().ok())
        .collect::<Option<_>>()?;
    let (hh, mm, ss, ff) = (values[0], values[1], values[2], values[3]);
    if mm > 59 || ss > 59 || ff >= fps {
        return None;
    }
    Some((((hh * 60) + mm) * 60 + ss) * fps + ff)
}

fn frames_to_tc(frame_count: i64, fps: i64) -> String {
    let frame_count = frame_count.max(0);
    let ff = frame_count % fps;
    let seconds = frame_count / fps;
    let ss = seconds % 60;
    let minutes = seconds / 60;
    let mm = minutes % 60;
    let hh = (minutes / 60) % 24;
    format!("{hh:02}:{mm:02}:{ss:02}:{ff:02}")
}

fn end_timecode(start_tc: Option<&str>, frames: Option<i64>, fps: Option<i64>) -> Option<String> {
    let (frames, fps) = (frames?, fps?);
    let start_frame = tc_to_frames(start_tc?, fps)?;
    Some(frames_to_tc(start_frame + frames, fps))
}

// ---------- probing ----------

fn probe_clip(
    ffprobe: &Path,
    group: &crate::clips::ClipGroup,
    source: &Path,
    req: &ReportRequest,
    output: &Path,
) -> Result<Value, String> {
    // la unidad es el ClipGroup. Se probea el segmento primario
    // (essence[0]); con spanning, el tamano es la suma de los segmentos.
    let path = group
        .essence
        .first()
        .ok_or_else(|| format!("clip sin essence: {}", group.id))?;
    let probe = ffprobe_json_strict(ffprobe, path)?;
    let video = first_stream(&probe, "video").cloned().unwrap_or_default();
    let audio_streams: Vec<&Value> = probe
        .get("streams")
        .and_then(|s| s.as_array())
        .map(|streams| {
            streams
                .iter()
                .filter(|s| s.get("codec_type").and_then(|t| t.as_str()) == Some("audio"))
                .collect()
        })
        .unwrap_or_default();
    let format = probe.get("format").cloned().unwrap_or_default();
    // El XML de clip viene del grupo (mismo orden de candidatos que el
    // `sidecar_xml` historico — los adapters lo replican, sin regresion Sony).
    let xml_path = group
        .sidecars
        .iter()
        .find(|s| {
            s.extension()
                .map(|e| e.to_string_lossy().eq_ignore_ascii_case("xml"))
                .unwrap_or(false)
        })
        .cloned();
    let xml = parse_sony_xml(xml_path);

    let duration = [format.get("duration"), video.get("duration")]
        .into_iter()
        .flatten()
        .filter_map(value_str)
        .find_map(|v| v.parse::<f64>().ok());
    let bit_rate = [format.get("bit_rate"), video.get("bit_rate")]
        .into_iter()
        .flatten()
        .filter_map(value_str)
        .find_map(|v| v.parse::<i64>().ok());

    let rel = path
        .strip_prefix(source)
        .unwrap_or(path)
        .to_string_lossy()
        .to_string();
    let size: u64 = group
        .essence
        .iter()
        .map(|p| std::fs::metadata(p).map(|m| m.len()).unwrap_or(0))
        .sum();
    let essence_files: Vec<String> = group
        .essence
        .iter()
        .map(|p| {
            p.strip_prefix(source)
                .unwrap_or(p)
                .to_string_lossy()
                .to_string()
        })
        .collect();
    // La fps se MIDE en los paquetes cuando los campos declarados se
    // contradicen: `avg_frame_rate` miente sobre material de cámara correcto
    // (ver `probe::stream_fps`). De aquí salen `fpsText` (HTML/CSV/ALE), el
    // resumen de tasas del lote, el aviso `fps_not_*` y la fps de Resolve.
    let fps = crate::probe::stream_fps(ffprobe, path, &video);
    let timecode = probe_timecode(&probe).or_else(|| {
        xml.get("timecode")
            .and_then(|v| v.as_str())
            .map(str::to_string)
    });

    let nb_frames = video
        .get("nb_frames")
        .and_then(value_str)
        .filter(|v| v.chars().all(|c| c.is_ascii_digit()) && !v.is_empty());
    let frame_count: Value = match nb_frames {
        Some(v) => json!(v.parse::<i64>().unwrap_or(0)),
        None => xml.get("xmlDurationFrames").cloned().unwrap_or(Value::Null),
    };
    let width = video
        .get("width")
        .cloned()
        .filter(|v| !v.is_null())
        .or_else(|| xml.get("widthXml").cloned());
    let height = video
        .get("height")
        .cloned()
        .filter(|v| !v.is_null())
        .or_else(|| xml.get("heightXml").cloned());
    let fps_text = fps
        .map(|f| {
            let text = format!("{f:.3}");
            text.trim_end_matches('0').trim_end_matches('.').to_string()
        })
        .unwrap_or_else(|| "-".to_string());

    let stem = path
        .file_stem()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    let mut item = json!({
        "filename": path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default(),
        "stem": stem,
        "clipId": group.id,
        "essenceFiles": essence_files,
        "missingSidecars": group.missing_sidecars,
        "relativePath": rel,
        "sourcePath": path.to_string_lossy(),
        "sizeBytes": size,
        "sizeGB": (size as f64 / 1e9 * 1000.0).round() / 1000.0,
        "durationSeconds": duration,
        "durationText": seconds_text(duration),
        "frameCount": frame_count,
        "timecode": timecode,
        "codec": video.get("codec_name").cloned().unwrap_or(Value::Null),
        "codecLongName": video.get("codec_long_name").cloned().unwrap_or(Value::Null),
        "profile": video.get("profile").cloned().unwrap_or(Value::Null),
        "width": width,
        "height": height,
        "resolution": format!(
            "{}x{}",
            item_dim(&video, &xml, "width", "widthXml"),
            item_dim(&video, &xml, "height", "heightXml"),
        ),
        "fps": fps,
        "fpsText": fps_text,
        "pixFmt": video.get("pix_fmt").cloned().unwrap_or(Value::Null),
        "bitRateMbps": bit_rate.map(|b| (b as f64 / 1e6 * 100.0).round() / 100.0),
        "colorSpace": video.get("color_space").cloned().unwrap_or(Value::Null),
        "colorTransfer": video.get("color_transfer").cloned().unwrap_or(Value::Null),
        "colorPrimaries": video.get("color_primaries").cloned().unwrap_or(Value::Null),
        "audioStreams": audio_streams.len(),
        "audioChannels": audio_streams.iter().filter_map(|s| s.get("channels").and_then(|c| c.as_i64())).sum::<i64>(),
        "audioSampleRate": audio_streams.iter().find_map(|s| s.get("sample_rate").cloned().filter(|v| !v.is_null())),
        "audioBits": audio_streams.iter().find_map(|s| s.get("bits_per_sample").cloned().filter(|v| !v.is_null())),
        "creationTime": format.get("tags").and_then(|t| t.get("creation_time")).cloned()
            .or_else(|| xml.get("creationDate").cloned()),
        "xml": xml,
    });
    add_resolve_metadata(&mut item, req, output);
    Ok(item)
}

/// Fila degradada para un clip que ffprobe no pudo leer: misma
/// forma que un item probeado — filename/rutas/tamaño reales, metricas en
/// null — mas `probeError` con el error crudo. `classify_warnings` la marca
/// `probe_failed`; los writers ALE/CSV/HTML toleran nulls via sus defaults.
fn probe_failed_item(
    group: &crate::clips::ClipGroup,
    source: &Path,
    req: &ReportRequest,
    output: &Path,
    error: &str,
) -> Value {
    let path = group.essence.first().cloned().unwrap_or_default();
    let rel = path
        .strip_prefix(source)
        .unwrap_or(&path)
        .to_string_lossy()
        .to_string();
    let size: u64 = group
        .essence
        .iter()
        .map(|p| std::fs::metadata(p).map(|m| m.len()).unwrap_or(0))
        .sum();
    let essence_files: Vec<String> = group
        .essence
        .iter()
        .map(|p| {
            p.strip_prefix(source)
                .unwrap_or(p)
                .to_string_lossy()
                .to_string()
        })
        .collect();
    let stem = path
        .file_stem()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    let mut item = json!({
        "filename": path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default(),
        "stem": stem,
        "clipId": group.id,
        "essenceFiles": essence_files,
        "missingSidecars": group.missing_sidecars,
        "relativePath": rel,
        "sourcePath": path.to_string_lossy(),
        "sizeBytes": size,
        "sizeGB": (size as f64 / 1e9 * 1000.0).round() / 1000.0,
        "durationSeconds": Value::Null,
        "durationText": "-",
        "frameCount": Value::Null,
        "timecode": Value::Null,
        "codec": Value::Null,
        "codecLongName": Value::Null,
        "profile": Value::Null,
        "width": Value::Null,
        "height": Value::Null,
        "resolution": "-",
        "fps": Value::Null,
        "fpsText": "-",
        "pixFmt": Value::Null,
        "bitRateMbps": Value::Null,
        "colorSpace": Value::Null,
        "colorTransfer": Value::Null,
        "colorPrimaries": Value::Null,
        "audioStreams": 0,
        "audioChannels": 0,
        "audioSampleRate": Value::Null,
        "audioBits": Value::Null,
        "creationTime": Value::Null,
        "xml": json!({}),
        "probeError": error,
    });
    add_resolve_metadata(&mut item, req, output);
    item
}

fn item_dim(video: &Value, xml: &Value, key: &str, xml_key: &str) -> String {
    video
        .get(key)
        .and_then(value_str)
        .or_else(|| xml.get(xml_key).and_then(value_str))
        .unwrap_or_else(|| "-".to_string())
}

fn resolve_fps(item: &Value, expected_fps: Option<f64>) -> Option<i64> {
    let value = item.get("fps").and_then(|v| v.as_f64()).or(expected_fps)?;
    let fps = value.round() as i64;
    (fps > 0).then_some(fps)
}

fn duration_frames(item: &Value, fps: Option<i64>) -> Option<i64> {
    if let Some(existing) = item.get("frameCount").and_then(|v| match v {
        Value::Number(n) => n.as_i64(),
        Value::String(s) => s.parse().ok(),
        _ => None,
    }) {
        return Some(existing);
    }
    let fps = fps?;
    let duration = item.get("durationSeconds").and_then(|v| v.as_f64())?;
    Some((duration * fps as f64).round() as i64)
}

fn add_resolve_metadata(item: &mut Value, req: &ReportRequest, output: &Path) {
    let fps = resolve_fps(item, req.expected_fps);
    let frames = duration_frames(item, fps);
    let stem = item
        .get("stem")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let clip_alias = format!(
        "{}__{}",
        safe_token_or_untitled(&req.roll),
        safe_token_or_untitled(&stem)
    );
    let rel = item
        .get("relativePath")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let prod_path = req.root.as_ref().map(|root| {
        req.layout
            .production(root, &req.shootday)
            .join(&req.layout.camera_media_dir)
            .join(&req.roll)
            .join(&rel)
            .to_string_lossy()
            .to_string()
    });
    let source_path = item
        .get("sourcePath")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let timecode = item.get("timecode").cloned().unwrap_or(Value::Null);
    let end_tc = end_timecode(timecode.as_str(), frames, fps);
    item["clipAlias"] = json!(clip_alias);
    item["reelName"] = json!(req.roll);

    let mut resolve_obj = serde_json::Map::new();
    resolve_obj.insert("clipName".to_string(), json!(clip_alias));
    resolve_obj.insert("tape".to_string(), json!(req.roll));
    resolve_obj.insert("cameraRoll".to_string(), json!(req.roll));
    resolve_obj.insert(
        "sourceFilename".to_string(),
        item.get("filename").cloned().unwrap_or(Value::Null),
    );
    resolve_obj.insert("sourceRelativePath".to_string(), json!(rel));
    resolve_obj.insert(
        "sourcePath".to_string(),
        json!(prod_path.clone().unwrap_or(source_path.clone())),
    );
    resolve_obj.insert("originalSourcePath".to_string(), json!(source_path));
    resolve_obj.insert("productionPath".to_string(), json!(prod_path));
    resolve_obj.insert("startTimecode".to_string(), timecode.clone());
    resolve_obj.insert("endTimecode".to_string(), json!(end_tc));
    resolve_obj.insert("durationFrames".to_string(), json!(frames));
    resolve_obj.insert("fps".to_string(), json!(fps));

    if let Some(color) = req.color.as_ref().filter(|_| !req.no_color_metadata) {
        let amf_dir = format!("Report Data/ACES/{}", safe_token_or_untitled(&req.roll));
        let amf_rel = format!("{}/{}.amf", amf_dir, safe_token_or_untitled(&clip_alias));
        let mut color_obj = serde_json::Map::new();
        color_obj.insert("idt".to_string(), json!(color.aces_idt.clone()));
        color_obj.insert("odt".to_string(), json!(color.aces_odt.clone()));
        color_obj.insert(
            "slope".to_string(),
            json!(format!(
                "{:.6} {:.6} {:.6}",
                color.lmt_sop.slope[0], color.lmt_sop.slope[1], color.lmt_sop.slope[2]
            )),
        );
        color_obj.insert(
            "offset".to_string(),
            json!(format!(
                "{:.6} {:.6} {:.6}",
                color.lmt_sop.offset[0], color.lmt_sop.offset[1], color.lmt_sop.offset[2]
            )),
        );
        color_obj.insert(
            "power".to_string(),
            json!(format!(
                "{:.6} {:.6} {:.6}",
                color.lmt_sop.power[0], color.lmt_sop.power[1], color.lmt_sop.power[2]
            )),
        );
        color_obj.insert(
            "saturation".to_string(),
            json!(format!("{:.6}", color.lmt_saturation)),
        );
        color_obj.insert(
            "lmt".to_string(),
            json!(format!(
                "LMT.{}.CDL.sop.{:.4}.{:.4}.{:.4}.{:.4}.{:.4}.{:.4}.{:.4}.{:.4}.{:.4}.sat.{:.4}",
                safe_token_or_untitled(&req.roll),
                color.lmt_sop.slope[0],
                color.lmt_sop.slope[1],
                color.lmt_sop.slope[2],
                color.lmt_sop.offset[0],
                color.lmt_sop.offset[1],
                color.lmt_sop.offset[2],
                color.lmt_sop.power[0],
                color.lmt_sop.power[1],
                color.lmt_sop.power[2],
                color.lmt_saturation
            )),
        );
        resolve_obj.insert("color".to_string(), Value::Object(color_obj));
        resolve_obj.insert("acesAmf".to_string(), json!(amf_rel));
        item["acesAmfAbs"] = json!(format!(
            "{}/Report Data/ACES/{}/{}.amf",
            output.to_string_lossy(),
            safe_token_or_untitled(&req.roll),
            safe_token_or_untitled(&clip_alias)
        ));
    }

    item["resolve"] = Value::Object(resolve_obj);
}

// ---------- thumbnails ----------

fn thumbnail_points(duration: Option<f64>) -> Vec<(String, String)> {
    match duration {
        None => vec![
            ("01".into(), "0".into()),
            ("02".into(), "0".into()),
            ("03".into(), "0".into()),
        ],
        Some(d) if d <= 0.0 => {
            vec![
                ("01".into(), "0".into()),
                ("02".into(), "0".into()),
                ("03".into(), "0".into()),
            ]
        }
        Some(d) => {
            let last = (d - 0.2).max(0.0);
            [d * 0.15, d * 0.50, d * 0.85]
                .iter()
                .enumerate()
                .map(|(i, &p)| {
                    (
                        format!("{:02}", i + 1),
                        format!("{:.3}", p.clamp(0.0, last)),
                    )
                })
                .collect()
        }
    }
}

fn write_thumbnails(
    ffmpeg: &Path,
    item: &Value,
    images_dir: &Path,
    output_dir: &Path,
) -> Vec<String> {
    let mut thumbnails = Vec::new();
    let stem = safe_token_or_untitled(item.get("stem").and_then(|v| v.as_str()).unwrap_or(""));
    let duration = item.get("durationSeconds").and_then(|v| v.as_f64());
    let source = item
        .get("sourcePath")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    for (label, second) in thumbnail_points(duration) {
        let out_path = images_dir.join(format!("{stem}_{label}.jpg"));
        let mut cmd = Command::new(ffmpeg);
        cmd.args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-y",
            "-ss",
            &second,
            "-i",
            source,
        ])
        .args(["-frames:v", "1", "-vf", "scale=960:-2"])
        .arg(&out_path);
        if run_checked_timeout(&mut cmd, TOOL_TIMEOUT_QUICK).is_err() {
            continue;
        }
        if let Ok(rel) = out_path.strip_prefix(output_dir) {
            thumbnails.push(rel.to_string_lossy().to_string());
        }
    }
    thumbnails
}

// ---------- summary / warnings ----------

fn classify_warnings(item: &Value, req: &ReportRequest) -> Vec<String> {
    let mut warnings = Vec::new();
    let dim = |key: &str| -> i64 {
        item.get(key)
            .map(|v| match v {
                Value::Number(n) => n.as_i64().unwrap_or(0),
                Value::String(s) => s.parse().unwrap_or(0),
                _ => 0,
            })
            .unwrap_or(0)
    };
    if req.expected_width > 0 && dim("width") < req.expected_width {
        warnings.push(format!("width_below_{}", req.expected_width));
    }
    if req.expected_height > 0 && dim("height") < req.expected_height {
        warnings.push(format!("height_below_{}", req.expected_height));
    }
    if let (Some(expected), Some(actual)) =
        (req.expected_fps, item.get("fps").and_then(|v| v.as_f64()))
    {
        if (actual - expected).abs() > 0.01 {
            warnings.push(format!("fps_not_{expected}"));
        }
    }
    if item.get("timecode").map(|v| v.is_null()).unwrap_or(true) {
        warnings.push("missing_timecode".to_string());
    }
    let xml_empty = item
        .get("xml")
        .and_then(|v| v.as_object())
        .map(|o| o.is_empty())
        .unwrap_or(true);
    if xml_empty {
        warnings.push("missing_sidecar_xml".to_string());
    }
    // ffprobe no pudo leer el clip — la fila existe degradada en
    // vez de abortar el reporte; este warning la señala en HTML/CSV/ALE.
    if item.get("probeError").and_then(|v| v.as_str()).is_some() {
        warnings.push("probe_failed".to_string());
    }
    // sidecar esperado por convencion del roll y ausente. AVISO
    // informativo (nunca bloquea nada), distinto de missing_sidecar_xml:
    // este dice "tus companeros de roll SI tienen XML".
    let incomplete = item
        .get("missingSidecars")
        .and_then(|v| v.as_array())
        .map(|a| !a.is_empty())
        .unwrap_or(false);
    if incomplete {
        warnings.push("clip_incomplete".to_string());
    }
    warnings
}

/// Stamp each media item with its review state, keyed by
/// `filename` against `review.clips`. A clip with no matching entry is left
/// untouched — `write_metadata_csv`/`write_metadata_ale` treat a missing
/// `review` key exactly like an unreviewed clip (empty Circle/Star, CSV
/// Comments keeps its historical fixed text).
pub(crate) fn apply_review_to_media(media: &mut [Value], review: &crate::review::Review) {
    for item in media.iter_mut() {
        let Some(filename) = item.get("filename").and_then(|v| v.as_str()) else {
            continue;
        };
        if let Some(clip) = review.clips.get(filename) {
            item["review"] = json!({
                "circle": clip.circle,
                "rating": clip.rating,
                "note": clip.note,
            });
        }
    }
}

fn summary(media: &mut [Value], req: &ReportRequest) -> Value {
    let total_duration: f64 = media
        .iter()
        .map(|m| {
            m.get("durationSeconds")
                .and_then(|v| v.as_f64())
                .unwrap_or(0.0)
        })
        .sum();
    let total_size: u64 = media
        .iter()
        .map(|m| m.get("sizeBytes").and_then(|v| v.as_u64()).unwrap_or(0))
        .sum();
    let collect_set = |media: &[Value], key: &str| -> Vec<String> {
        let set: std::collections::BTreeSet<String> = media
            .iter()
            .filter_map(|m| m.get(key).and_then(value_str))
            .filter(|v| !v.is_empty())
            .collect();
        set.into_iter().collect()
    };
    let resolutions = collect_set(media, "resolution");
    let codecs = collect_set(media, "codec");
    let fps_values = collect_set(media, "fpsText");
    let mut warnings: BTreeMap<String, i64> = BTreeMap::new();
    for item in media.iter_mut() {
        let item_warnings = classify_warnings(item, req);
        for warning in &item_warnings {
            *warnings.entry(warning.clone()).or_insert(0) += 1;
        }
        item["warnings"] = json!(item_warnings);
    }
    json!({
        "clipCount": media.len(),
        "totalDurationSeconds": (total_duration * 1000.0).round() / 1000.0,
        "totalDurationText": seconds_text(Some(total_duration)),
        "totalSizeBytes": total_size,
        "totalSizeGB": (total_size as f64 / 1e9 * 1000.0).round() / 1000.0,
        "resolutions": resolutions,
        "codecs": codecs,
        "fps": fps_values,
        "warnings": warnings,
    })
}

// ---------- HTML / metadata outputs ----------

const CSS: &str = r#"
@page { size: A4; margin: 12mm; }
* { box-sizing: border-box; -webkit-print-color-adjust: exact; print-color-adjust: exact; }
body { margin: 0; font-family: -apple-system, BlinkMacSystemFont, "Helvetica Neue", Arial, sans-serif; color: #171717; background: #f3f4f6; }
.page { max-width: 1200px; margin: 0 auto; padding: 28px; }
header { background: #111; color: #fff; padding: 24px 28px; border-radius: 6px; }
h1 { margin: 0 0 8px; font-size: 28px; letter-spacing: 0; }
h2 { margin: 28px 0 12px; font-size: 18px; color: #b3122b; border-bottom: 1px solid #ddd; padding-bottom: 6px; }
.meta { color: #ddd; font-size: 13px; line-height: 1.45; }
.stats { display: grid; grid-template-columns: repeat(4, 1fr); gap: 10px; margin: 16px 0 0; }
.stat { background: #222; border: 1px solid #343434; border-radius: 6px; padding: 12px; }
.stat b { display: block; font-size: 20px; margin-bottom: 3px; }
.stat span { color: #bbb; font-size: 12px; }
.warning { background: #fff4d8; border: 1px solid #e5bd56; border-radius: 5px; padding: 10px 12px; margin: 14px 0; color: #5d4300; }
table { width: 100%; border-collapse: collapse; background: #fff; border-radius: 6px; overflow: hidden; }
th { background: #b3122b; color: #fff; text-align: left; font-size: 12px; padding: 8px; }
td { border-bottom: 1px solid #e6e6e6; padding: 8px; font-size: 12px; vertical-align: top; }
.clips { display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 14px; }
.clip { background: #fff; border: 1px solid #ddd; border-radius: 6px; overflow: hidden; break-inside: avoid; }
.thumbs { display: grid; grid-template-columns: repeat(3, 1fr); gap: 2px; background: #111; }
.thumbs img { width: 100%; aspect-ratio: 16 / 9; object-fit: cover; display: block; background: #111; }
.clip-body { padding: 12px; }
.clip h3 { margin: 0 0 8px; font-size: 15px; }
.grid { display: grid; grid-template-columns: 110px 1fr; gap: 4px 10px; font-size: 12px; }
.label { color: #666; }
.badges { margin-top: 8px; }
.badge { display: inline-block; font-size: 11px; background: #eee; border-radius: 999px; padding: 3px 7px; margin: 0 4px 4px 0; }
.badge.warn { background: #fff4d8; color: #5d4300; }
footer { margin-top: 24px; color: #666; font-size: 11px; }
@media print {
  body { background: #fff; }
  .page { padding: 0; }
  .clips { grid-template-columns: repeat(2, 1fr); }
}
"#;

fn esc(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#x27;")
}

fn field(item: &Value, key: &str) -> String {
    item.get(key)
        .and_then(value_str)
        .unwrap_or_else(|| "-".to_string())
}

fn img_src(relative_path: &str) -> String {
    use percent_encoding::{utf8_percent_encode, AsciiSet, NON_ALPHANUMERIC};
    const KEEP: &AsciiSet = &NON_ALPHANUMERIC
        .remove(b'/')
        .remove(b'.')
        .remove(b'_')
        .remove(b'-');
    utf8_percent_encode(relative_path, KEEP).to_string()
}

fn render_html(report: &Value) -> String {
    let summary_data = &report["summary"];
    let warnings = summary_data
        .get("warnings")
        .and_then(|v| v.as_object())
        .cloned()
        .unwrap_or_default();
    let warning_html = if warnings.is_empty() {
        String::new()
    } else {
        let joined = warnings
            .iter()
            .map(|(k, v)| format!("{k}={v}"))
            .collect::<Vec<_>>()
            .join(", ");
        format!(
            "<div class=\"warning\"><b>QC warnings:</b> {}</div>",
            esc(&joined)
        )
    };
    let media = report["media"].as_array().cloned().unwrap_or_default();
    let rows: String = media
        .iter()
        .map(|item| {
            format!(
                "<tr><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td></tr>",
                esc(&field(item, "filename")),
                esc(&field(item, "resolution")),
                esc(&field(item, "fpsText")),
                esc(&field(item, "codec")),
                esc(&field(item, "timecode")),
                esc(&field(item, "durationText")),
                esc(&field(item, "sizeGB")),
            )
        })
        .collect();
    let cards: String = media
        .iter()
        .map(|item| {
            let xml = item.get("xml").cloned().unwrap_or(json!({}));
            let resolve = item.get("resolve").cloned().unwrap_or(json!({}));
            let thumbnails: Vec<String> = item
                .get("thumbnails")
                .and_then(|v| v.as_array())
                .map(|arr| arr.iter().filter_map(|v| v.as_str().map(str::to_string)).collect())
                .unwrap_or_default();
            let image_html = if thumbnails.is_empty() {
                String::new()
            } else {
                let imgs: String = thumbnails
                    .iter()
                    .enumerate()
                    .map(|(index, image)| {
                        format!(
                            "<img src=\"{}\" alt=\"{} thumbnail {}\">",
                            img_src(image),
                            esc(&field(item, "filename")),
                            index + 1
                        )
                    })
                    .collect();
                format!("<div class=\"thumbs\">{imgs}</div>")
            };
            let mut badges = String::new();
            if let Some(item_warnings) = item.get("warnings").and_then(|v| v.as_array()) {
                for warning in item_warnings.iter().filter_map(|v| v.as_str()) {
                    badges.push_str(&format!("<span class=\"badge warn\">{}</span>", esc(warning)));
                }
            }
            for value in [
                item.get("profile"),
                item.get("pixFmt"),
                xml.get("captureGamma"),
                xml.get("captureColor"),
            ]
            .into_iter()
            .flatten()
            .filter_map(value_str)
            {
                badges.push_str(&format!("<span class=\"badge\">{}</span>", esc(&value)));
            }
            // circle take / star rating badges, from review.json via
            // `apply_review_to_media` — absent unless the clip was reviewed.
            if let Some(review) = item.get("review") {
                if review
                    .get("circle")
                    .and_then(Value::as_bool)
                    .unwrap_or(false)
                {
                    badges.push_str("<span class=\"badge circle\">\u{2b55}</span>");
                }
                let rating = review.get("rating").and_then(Value::as_u64).unwrap_or(0);
                if rating > 0 {
                    let stars = "\u{2b50}".repeat(rating as usize);
                    badges.push_str(&format!("<span class=\"badge star\">{stars}</span>"));
                }
            }
            let res_field = |key: &str| {
                resolve
                    .get(key)
                    .and_then(value_str)
                    .unwrap_or_else(|| "-".to_string())
            };
            let xml_field = |key: &str| xml.get(key).and_then(value_str).unwrap_or_default();
            format!(
                concat!(
                    "<article class=\"clip\">{image}<div class=\"clip-body\">",
                    "<h3>{filename}</h3>",
                    "<div class=\"grid\">",
                    "<div class=\"label\">Clip Alias</div><div>{alias}</div>",
                    "<div class=\"label\">Reel Name</div><div>{reel}</div>",
                    "<div class=\"label\">Resolution</div><div>{resolution}</div>",
                    "<div class=\"label\">FPS</div><div>{fps}</div>",
                    "<div class=\"label\">Duration</div><div>{duration} / {frames} frames</div>",
                    "<div class=\"label\">Timecode</div><div>{timecode}</div>",
                    "<div class=\"label\">Camera</div><div>{manufacturer} {model} SN {serial}</div>",
                    "<div class=\"label\">Lens</div><div>{lens}</div>",
                    "<div class=\"label\">Audio</div><div>{astreams} streams / {achannels} ch / {arate} Hz / {abits} bit</div>",
                    "<div class=\"label\">Path</div><div>{path}</div>",
                    "</div>",
                    "<div class=\"badges\">{badges}</div>",
                    "</div></article>"
                ),
                image = image_html,
                filename = esc(&field(item, "filename")),
                alias = esc(&res_field("clipName")),
                reel = esc(&res_field("reelName")),
                resolution = esc(&field(item, "resolution")),
                fps = esc(&field(item, "fpsText")),
                duration = esc(&field(item, "durationText")),
                frames = esc(&field(item, "frameCount")),
                timecode = esc(&field(item, "timecode")),
                manufacturer = esc(&xml_field("manufacturer")),
                model = esc(&xml_field("modelName")),
                serial = esc(&xml_field("serialNo")),
                lens = esc(&xml_field("lens")),
                astreams = esc(&field(item, "audioStreams")),
                achannels = esc(&field(item, "audioChannels")),
                arate = esc(&field(item, "audioSampleRate")),
                abits = esc(&field(item, "audioBits")),
                path = esc(&field(item, "relativePath")),
                badges = badges,
            )
        })
        .collect();
    let s = |key: &str| report.get(key).and_then(value_str).unwrap_or_default();
    format!(
        concat!(
            "<!doctype html>\n<html lang=\"es\">\n<head>\n  <meta charset=\"utf-8\">\n",
            "  <title>{title}</title>\n  <style>{css}</style>\n</head>\n<body>\n",
            "  <div class=\"page\">\n    <header>\n      <h1>{title}</h1>\n",
            "      <div class=\"meta\">\n        Project: {project}<br>\n",
            "        Shootday: {shootday} · Camera: {camera} · Roll: {roll}<br>\n",
            "        Source: {source}<br>\n        Generated: {created} · Tool: {tool}\n      </div>\n",
            "      <div class=\"stats\">\n",
            "        <div class=\"stat\"><b>{clips}</b><span>clips</span></div>\n",
            "        <div class=\"stat\"><b>{duration}</b><span>duration</span></div>\n",
            "        <div class=\"stat\"><b>{size} GB</b><span>media size</span></div>\n",
            "        <div class=\"stat\"><b>{resolutions}</b><span>resolution</span></div>\n",
            "      </div>\n    </header>\n    {warnings}\n    <h2>Summary</h2>\n    <table>\n",
            "      <thead><tr><th>Clip</th><th>Resolution</th><th>FPS</th><th>Codec</th><th>TC</th><th>Duration</th><th>GB</th></tr></thead>\n",
            "      <tbody>{rows}</tbody>\n    </table>\n    <h2>Clip Details</h2>\n",
            "    <section class=\"clips\">{cards}</section>\n",
            "    <footer>Fallback report generated without writing inside the OCF roll. It is a camera report only; it is not an MHL/ASC MHL.</footer>\n",
            "  </div>\n</body>\n</html>"
        ),
        title = esc(&s("reportName")),
        css = CSS,
        project = esc(&s("project")),
        shootday = esc(&s("shootday")),
        camera = esc(&s("camera")),
        roll = esc(&s("roll")),
        source = esc(&s("sourcePath")),
        created = esc(&s("createdAt")),
        tool = esc(&format!("{} {}", crate::report::app_name(), crate::branding::app_version())),
        clips = report["summary"]["clipCount"],
        duration = esc(report["summary"]["totalDurationText"].as_str().unwrap_or("-")),
        size = report["summary"]["totalSizeGB"],
        resolutions = esc(
            &report["summary"]["resolutions"]
                .as_array()
                .map(|arr| arr.iter().filter_map(|v| v.as_str()).collect::<Vec<_>>().join(", "))
                .filter(|v| !v.is_empty())
                .unwrap_or_else(|| "-".to_string())
        ),
        warnings = warning_html,
        rows = rows,
        cards = cards,
    )
}

fn default_output(req: &ReportRequest) -> Result<PathBuf, String> {
    if let Some(output) = &req.output {
        return Ok(output.clone());
    }
    let root = req
        .root
        .as_ref()
        .ok_or("usa --output o bien --root + --shootday + --camera + --roll")?;
    for (field, value) in [
        ("--shootday", req.shootday.clone()),
        ("--camera", safe_token_or_untitled(&req.camera)),
        ("--roll", safe_token_or_untitled(&req.roll)),
    ] {
        crate::common::check_folder_name(field, &value)?;
    }
    Ok(req
        .layout
        .reports(root, &req.shootday)
        .join(safe_token_or_untitled(&req.camera))
        .join(safe_token_or_untitled(&req.roll))
        .join("CameraReport"))
}

pub(crate) fn build_report_model(
    req: &ReportRequest,
    media: &[Value],
    summary_value: Value,
    source: &Path,
    output: &Path,
) -> Value {
    let report_name = safe_token_or_untitled(&format!("{}_{}", req.shootday, req.roll));
    json!({
        "app": crate::branding::app_name(),
        "version": crate::branding::app_version(),
        "createdAt": now_iso_seconds_tz(),
        "project": req.project,
        "shootday": req.shootday,
        "camera": req.camera,
        "roll": req.roll,
        "reportName": report_name,
        "sourcePath": source.to_string_lossy(),
        "outputPath": output.to_string_lossy(),
        "mediaCount": media.len(),
        "summary": summary_value,
        "media": media,
    })
}

#[derive(Clone)]
struct ManifestArtifact {
    kind: String,
    path: PathBuf,
    clip_alias: Option<String>,
    roll_master: Option<String>,
}

impl ManifestArtifact {
    fn new(kind: &str, path: PathBuf) -> Self {
        Self {
            kind: kind.to_string(),
            path,
            clip_alias: None,
            roll_master: None,
        }
    }

    fn with_clip_alias(mut self, clip_alias: &str) -> Self {
        self.clip_alias = Some(clip_alias.to_string());
        self
    }

    fn with_roll_master(mut self, roll: &str) -> Self {
        self.roll_master = Some(roll.to_string());
        self
    }
}

fn sha256_file(path: &Path) -> Result<String, String> {
    let data = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(Sha256::digest(data)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect())
}

fn rel_artifact_path(output: &Path, path: &Path) -> Result<String, String> {
    let rel = path
        .strip_prefix(output)
        .map_err(|_| format!("artifact outside report output: {}", path.display()))?;
    if rel.components().any(|component| {
        matches!(
            component,
            Component::ParentDir | Component::RootDir | Component::Prefix(_)
        )
    }) {
        return Err(format!("unsafe manifest path: {}", rel.display()));
    }
    Ok(rel
        .components()
        .filter_map(|component| match component {
            Component::Normal(part) => Some(part.to_string_lossy().to_string()),
            Component::CurDir => None,
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("/"))
}

fn write_report_manifest(
    manifest_path: &Path,
    output: &Path,
    report: &Value,
    artifacts: &[ManifestArtifact],
) -> Result<(), String> {
    let mut artifact_values = Vec::new();
    for artifact in artifacts {
        let rel = rel_artifact_path(output, &artifact.path)?;
        let mut obj = serde_json::Map::new();
        obj.insert("kind".to_string(), json!(artifact.kind));
        obj.insert("path".to_string(), json!(rel.clone()));
        obj.insert("rel".to_string(), json!(rel));
        obj.insert("sha256".to_string(), json!(sha256_file(&artifact.path)?));
        if let Some(clip_alias) = &artifact.clip_alias {
            obj.insert("clip_alias".to_string(), json!(clip_alias));
        }
        if let Some(roll_master) = &artifact.roll_master {
            obj.insert("roll_master".to_string(), json!(roll_master));
        }
        artifact_values.push(Value::Object(obj));
    }
    let manifest = json!({
        "reportName": report.get("reportName").and_then(|v| v.as_str()).unwrap_or("report"),
        "createdAt": report.get("createdAt").and_then(|v| v.as_str()).unwrap_or(""),
        "artifacts": artifact_values,
    });
    if let Some(parent) = manifest_path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    std::fs::write(
        manifest_path,
        serde_json::to_string_pretty(&manifest).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())
}

fn amf_manifest_artifact(path: &Path, report: &Value) -> ManifestArtifact {
    let roll = safe_token_or_untitled(
        report
            .get("roll")
            .and_then(|v| v.as_str())
            .unwrap_or_default(),
    );
    let master_name = format!("{roll}.amf");
    if path.file_name().and_then(|name| name.to_str()) == Some(master_name.as_str()) {
        return ManifestArtifact::new("amf", path.to_path_buf()).with_roll_master(&roll);
    }
    for item in report["media"].as_array().cloned().unwrap_or_default() {
        let abs = item
            .get("acesAmfAbs")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        if abs == path.to_string_lossy() {
            let alias = item
                .get("clipAlias")
                .and_then(|v| v.as_str())
                .or_else(|| {
                    item.get("resolve")
                        .and_then(|r| r.get("clipName"))
                        .and_then(|v| v.as_str())
                })
                .unwrap_or("");
            return ManifestArtifact::new("amf", path.to_path_buf()).with_clip_alias(alias);
        }
    }
    ManifestArtifact::new("amf", path.to_path_buf())
}

pub fn build_report(req: &ReportRequest) -> Result<ReportResult, String> {
    let source = req
        .source
        .canonicalize()
        .unwrap_or_else(|_| req.source.clone());
    if !source.is_dir() {
        return Err(trf(
            "engine.source_missing",
            &[("path", &source.display().to_string())],
        ));
    }
    let output = default_output(req)?;
    if output.exists()
        && output
            .read_dir()
            .map(|mut d| d.next().is_some())
            .unwrap_or(false)
        && !req.force
    {
        return Err(trf(
            "engine.output_exists",
            &[("path", &output.display().to_string())],
        ));
    }
    let ffprobe = resolve_tool("ffprobe")
        .ok_or_else(|| trf("engine.tool_missing", &[("tool", "ffprobe")]))?;
    let ffmpeg =
        resolve_tool("ffmpeg").ok_or_else(|| trf("engine.tool_missing", &[("tool", "ffmpeg")]))?;
    // la unidad del reporte es el ClipGroup (spanning colapsado,
    // sidecars del grupo), no el archivo suelto. La agrupacion viene del
    // punto unico clips::group_clips — misma vista que sync/verify.
    let mut groups = crate::clips::group_clips(&source);
    if let Some(limit) = req.limit {
        groups.truncate(limit);
    }
    if groups.is_empty() {
        return Err(trf(
            "engine.no_clips",
            &[("path", &source.display().to_string())],
        ));
    }

    let data_dir = output.join("Report Data");
    let images_dir = data_dir.join("images");
    let pdf_dir = output.join("PDFs");
    std::fs::create_dir_all(&images_dir).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(&pdf_dir).map_err(|e| e.to_string())?;

    let mut media = Vec::new();
    for group in &groups {
        // un clip corrupto NO puede
        // abortar el reporte del roll entero — degrada a una fila con warning
        // `probe_failed` y el resto del roll sale completo. La copia/verify no
        // dependen del probe (byte a byte), asi que la integridad no cambia.
        let mut item = match probe_clip(&ffprobe, group, &source, req, &output) {
            Ok(item) => item,
            Err(err) => probe_failed_item(group, &source, req, &output, &err),
        };
        let probe_failed = item.get("probeError").is_some();
        if !req.no_thumbnails && !probe_failed {
            let thumbnails = write_thumbnails(&ffmpeg, &item, &images_dir, &output);
            if !thumbnails.is_empty() {
                item["thumbnail"] = json!(thumbnails[0]);
                item["thumbnails"] = json!(thumbnails);
            }
        }
        media.push(item);
    }

    // ACES Metadata Files live inside Report Data/ACES so Resolve can import the
    // whole directory as a roll-level look package. Pre-create it before any
    // per-clip path is materialized.
    if req.color.is_some() && !req.no_color_metadata {
        std::fs::create_dir_all(data_dir.join("ACES")).map_err(|e| e.to_string())?;
    }

    let report_name = safe_token_or_untitled(&format!("{}_{}", req.shootday, req.roll));
    let summary_value = summary(&mut media, req);
    let report = build_report_model(req, &media, summary_value, &source, &output);

    let data_path = data_dir.join("data.json");
    std::fs::write(
        &data_path,
        serde_json::to_string_pretty(&report).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;

    let csv_path = data_dir.join("resolve_metadata.csv");
    let ale_path = data_dir.join("resolve_metadata.ale");
    let alias_path = data_dir.join("alias_map.csv");
    let xml_path = data_dir.join("resolve_metadata.xml");
    write_metadata_csv(&csv_path, &report)?;
    write_metadata_ale(&ale_path, &report)?;
    write_alias_map(&alias_path, &report)?;
    write_resolve_metadata_xml(&xml_path, &report)?;
    let amf_paths = write_amf_looks_for_report(&report)?;

    let html_path = output.join("index.html");
    std::fs::write(&html_path, render_html(&report)).map_err(|e| e.to_string())?;

    let pdf_path = if req.pdf {
        // Native PDF drawn from the report model — no headless Chrome, so the
        // sandbox/App Store build spawns no browser and the PDF works on
        // mac/win/linux and from the CLI.
        let pdf = pdf_dir.join(format!("{report_name}_Camera_Report.pdf"));
        crate::report_pdf::render_report_pdf(&report, &pdf)?;
        Some(pdf)
    } else {
        None
    };

    let manifest_path = data_dir.join("manifest.json");
    let mut artifacts = vec![
        ManifestArtifact::new("html", html_path.clone()),
        ManifestArtifact::new("data", data_path.clone()),
        ManifestArtifact::new("resolve_csv", csv_path.clone()),
        ManifestArtifact::new("resolve_ale", ale_path.clone()),
        ManifestArtifact::new("alias_map", alias_path.clone()),
        ManifestArtifact::new("resolve_xml", xml_path.clone()),
    ];
    for amf in &amf_paths {
        artifacts.push(amf_manifest_artifact(amf, &report));
    }
    if let Some(pdf) = &pdf_path {
        artifacts.push(ManifestArtifact::new("pdf", pdf.clone()));
    }
    write_report_manifest(&manifest_path, &output, &report, &artifacts)?;

    Ok(ReportResult {
        output,
        html: html_path,
        data: data_path,
        resolve_csv: csv_path,
        resolve_ale: ale_path,
        alias_map: alias_path,
        resolve_xml: xml_path,
        amf_paths,
        manifest: manifest_path,
        pdf: pdf_path,
        media_count: report["mediaCount"].as_u64().unwrap_or(0) as usize,
        summary: report["summary"].clone(),
    })
}

/// `review.json` lives at ROLL level (
/// `09_REPORTS/<shootday>/<camera>/<roll>/review.json`), one directory above
/// `report_dir` (which is that roll dir's `CameraReport` child - see
/// `default_output`). That keeps it out of `build_report`'s "output ya
/// existe y no esta vacio" emptiness check, and lets a roll be reviewed
/// before any report exists (item 4). Falls back to `report_dir` itself for
/// a custom `--output` that isn't nested under a roll dir.
fn resolve_review_path(report_dir: &Path) -> PathBuf {
    if let Some(parent) = report_dir.parent() {
        let roll_level = parent.join("review.json");
        if roll_level.exists() {
            return roll_level;
        }
    }
    let local = report_dir.join("review.json");
    if local.exists() {
        return local;
    }
    report_dir
        .parent()
        .map(|parent| parent.join("review.json"))
        .unwrap_or(local)
}

/// `onset-offload report apply-review`: rewrite CSV/ALE/HTML from the
/// EXISTING `Report Data/data.json` + `review.json` sidecar — never
/// re-probes media, never touches thumbnails/PDF/manifest/alias_map/XML,
/// never opens anything under the OCF roll (AGENTS.md: never modify OCF).
/// `report_dir` is the same directory `build_report` returned as `output`.
pub fn apply_review(report_dir: &Path) -> Result<(), String> {
    let data_dir = report_dir.join("Report Data");
    let data_path = data_dir.join("data.json");
    let text =
        std::fs::read_to_string(&data_path).map_err(|e| format!("{}: {e}", data_path.display()))?;
    let mut report: Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;

    let review = crate::review::Review::load(&resolve_review_path(report_dir));
    let mut media: Vec<Value> = report["media"].as_array().cloned().unwrap_or_default();
    apply_review_to_media(&mut media, &review);
    report["media"] = json!(media);

    write_metadata_csv(&data_dir.join("resolve_metadata.csv"), &report)?;
    write_metadata_ale(&data_dir.join("resolve_metadata.ale"), &report)?;
    std::fs::write(report_dir.join("index.html"), render_html(&report)).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bcd_ltc_decodes_sony_value() {
        // Sony stores LTC as reversed BCD pairs: ff ss mm hh.
        assert_eq!(decode_sony_ltc("1025"), None);
        assert_eq!(decode_sony_ltc("10253011"), Some("11:30:25:10".to_string()));
        assert_eq!(decode_sony_ltc("xx253011"), None);
    }

    #[test]
    fn tc_math_roundtrip() {
        assert_eq!(tc_to_frames("01:00:00:00", 25), Some(90000));
        assert_eq!(frames_to_tc(90025, 25), "01:00:01:00");
        assert_eq!(
            end_timecode(Some("10:00:00:00"), Some(50), Some(25)),
            Some("10:00:02:00".to_string())
        );
    }

    #[test]
    fn thumbnail_points_cover_clip() {
        let points = thumbnail_points(Some(10.0));
        assert_eq!(points.len(), 3);
        assert_eq!(points[0].1, "1.500");
        assert_eq!(points[1].1, "5.000");
        assert_eq!(points[2].1, "8.500");
        assert_eq!(thumbnail_points(None).len(), 3);
    }

    #[test]
    fn ale_video_format_maps_height_to_avid_token() {
        use crate::metadata::ale_video_format;
        // UHD/4K/6K have no Avid token -> CUSTOM (never mislabel a 2160 shoot 1080).
        assert_eq!(ale_video_format(&[json!({"height": 2160})]), "CUSTOM");
        assert_eq!(ale_video_format(&[json!({"height": 1080})]), "1080");
        assert_eq!(ale_video_format(&[json!({"height": 720})]), "720");
        // Dominant clip height wins; string heights (from XML sidecars) parse.
        let mixed = vec![
            json!({"height": "2160"}),
            json!({"height": "2160"}),
            json!({"height": 1080}),
        ];
        assert_eq!(ale_video_format(&mixed), "CUSTOM");
        // No media / no height -> CUSTOM, not a hardcoded 1080.
        assert_eq!(ale_video_format(&[]), "CUSTOM");
    }

    #[test]
    fn classify_warnings_respects_acceptable_format_spec() {
        let item = json!({"width": 1920, "height": 1080, "fps": 24.0, "timecode": "01:00:00:00", "xml": {"k": "v"}});
        // No spec (0/0/None): a non-UHD/24fps clip raises no resolution/fps warning.
        let lax = req_with_spec(0, 0, None);
        let w = classify_warnings(&item, &lax);
        assert!(!w.iter().any(|x| x.starts_with("width_below")), "{w:?}");
        assert!(!w.iter().any(|x| x.starts_with("height_below")), "{w:?}");
        assert!(!w.iter().any(|x| x.starts_with("fps_not")), "{w:?}");
        // Explicit UHD25 spec flags the same clip (override honored).
        let strict = req_with_spec(3840, 2160, Some(25.0));
        let w = classify_warnings(&item, &strict);
        assert!(w.contains(&"width_below_3840".to_string()), "{w:?}");
        assert!(w.contains(&"height_below_2160".to_string()), "{w:?}");
        assert!(w.contains(&"fps_not_25".to_string()), "{w:?}");
    }

    #[test]
    fn report_json_uses_product_branding_and_cargo_version() {
        use crate::branding;
        let req = ReportRequest {
            source: std::path::PathBuf::from("/tmp/x"),
            output: None,
            root: None,
            shootday: "20260617_EP_Day_MU".into(),
            camera: "C1".into(),
            roll: "C1_A001".into(),
            project: "P".into(),
            pdf: false,
            no_thumbnails: true,
            force: false,
            limit: None,
            expected_width: 0,
            expected_height: 0,
            expected_fps: None,
            layout: crate::project::LayoutSpec::default(),
            no_color_metadata: false,
            color: None,
        };
        let report = build_report_model(
            &req,
            &[],
            serde_json::Value::Null,
            std::path::Path::new("/tmp/x"),
            std::path::Path::new("/tmp/out"),
        );
        assert_eq!(report["app"].as_str().unwrap(), branding::app_name());
        assert_eq!(report["version"].as_str().unwrap(), branding::APP_VERSION);
        assert!(report["reportName"].as_str().is_some());
    }

    fn report_with_media(
        media: Vec<Value>,
        color: Option<crate::project::ColorSpec>,
    ) -> (ReportRequest, Value) {
        let req = ReportRequest {
            source: std::path::PathBuf::from("/tmp/x"),
            output: Some(
                std::env::temp_dir().join(format!("onset_test_report_{}", std::process::id())),
            ),
            root: None,
            shootday: "20260617_EP_Day_MU".into(),
            camera: "C1".into(),
            roll: "C1_A001".into(),
            project: "P".into(),
            pdf: false,
            no_thumbnails: true,
            force: true,
            limit: None,
            expected_width: 0,
            expected_height: 0,
            expected_fps: None,
            layout: crate::project::LayoutSpec::default(),
            no_color_metadata: false,
            color,
        };
        let mut media = media;
        let summary_value = summary(&mut media, &req);
        let report = build_report_model(
            &req,
            &media,
            summary_value,
            std::path::Path::new("/tmp/x"),
            req.output.as_ref().unwrap(),
        );
        (req, report)
    }

    #[test]
    fn metadata_xml_roundtrip_contains_clip_fields() {
        let item = json!({
            "filename": "A001C001.mov",
            "clipAlias": "C1_A001__A001C001",
            "resolve": {
                "clipName": "C1_A001__A001C001",
                "reelName": "C1_A001",
                "tape": "C1_A001",
                "cameraRoll": "C1_A001",
                "sourceFilename": "A001C001.mov",
                "sourcePath": "/prod/clip.mov",
                "sourceRelativePath": "A001C001.mov",
                "originalSourcePath": "/card/A001C001.mov",
                "startTimecode": "10:00:00:00",
                "endTimecode": "10:00:01:00",
                "durationFrames": "25",
                "fps": "25",
            }
        });
        let (req, report) = report_with_media(vec![item], None);
        let out = req.output.as_ref().unwrap().clone();
        std::fs::create_dir_all(&out).unwrap();
        let xml_path = out.join("resolve_metadata.xml");
        write_resolve_metadata_xml(&xml_path, &report).unwrap();
        let text = std::fs::read_to_string(&xml_path).unwrap();
        assert!(text.contains("A001C001.mov"), "{text}");
        assert!(text.contains("C1_A001__A001C001"), "{text}");
        assert!(text.contains("10:00:00:00"), "{text}");
    }

    #[test]
    fn amf_look_written_when_color_spec_present() {
        let color = color_spec();
        let item = json!({
            "filename": "A001C001.mov",
            "stem": "A001C001",
            "clipAlias": "C1_A001__A001C001",
            "resolve": {
                "clipName": "C1_A001__A001C001",
                "acesAmf": "Report Data/ACES/C1_A001/C1_A001__A001C001.amf",
                "color": {
                    "idt": color.aces_idt,
                    "odt": color.aces_odt,
                    "slope": "1.100000 1.000000 0.900000",
                    "offset": "0.010000 0.000000 -0.010000",
                    "power": "1.000000 1.000000 1.000000",
                    "saturation": "1.050000",
                    "lmt": "LMT.C1_A001.CDL.sop...",
                }
            },
            "acesAmfAbs": std::env::temp_dir()
                .join("onset_amf_test/C1_A001__A001C001.amf")
                .to_string_lossy()
                .to_string(),
        });
        let (_req, report) = report_with_media(vec![item], Some(color));
        let amf_paths = write_amf_looks_for_report(&report).unwrap();
        assert_eq!(amf_paths.len(), 2);
        let text = std::fs::read_to_string(&amf_paths[0]).unwrap();
        assert!(text.contains("ACESMetadataFile"), "{text}");
        assert!(text.contains("ACES.Rec709.100nits"), "{text}");
    }

    #[test]
    fn amf_writer_includes_roll_master_file() {
        let color = color_spec();
        let tmp = tempfile::tempdir().unwrap();
        let amf_dir = tmp.path().join("Report Data").join("ACES").join("C1_A001");
        let item = |alias: &str| {
            json!({
                "filename": format!("{alias}.mov"),
                "clipAlias": alias,
                "resolve": {
                    "clipName": alias,
                    "acesAmf": format!("Report Data/ACES/C1_A001/{alias}.amf"),
                    "color": {
                        "idt": color.aces_idt,
                        "odt": color.aces_odt,
                        "slope": "1.100000 1.000000 0.900000",
                        "offset": "0.010000 0.000000 -0.010000",
                        "power": "1.000000 1.000000 1.000000",
                        "saturation": "1.050000",
                        "lmt": "LMT.C1_A001.CDL.sop...",
                    }
                },
                "acesAmfAbs": amf_dir.join(format!("{alias}.amf")).to_string_lossy().to_string(),
            })
        };
        let (_req, report) = report_with_media(
            vec![item("C1_A001__A001C001"), item("C1_A001__A001C002")],
            Some(color),
        );

        let amf_paths = write_amf_looks_for_report(&report).unwrap();

        assert_eq!(amf_paths.len(), 3, "per-clip AMFs plus one roll master");
        let master = amf_dir.join("C1_A001.amf");
        assert!(amf_paths.contains(&master), "{amf_paths:?}");
        let text = std::fs::read_to_string(master).unwrap();
        assert!(text.contains("<ACESMetadataFile"), "{text}");
        assert!(text.contains("C1_A001__A001C001.amf"), "{text}");
        assert!(text.contains("C1_A001__A001C002.amf"), "{text}");
    }

    #[test]
    fn metadata_xml_roundtrip_escapes_and_links_relative_amf() {
        let item = json!({
            "filename": "A&B <C> \"D\" 'E'.mov",
            "clipAlias": "C1_A001__A_B_C_D_E",
            "resolve": {
                "clipName": "A&B <C> \"D\" 'E'",
                "reelName": "C1_A001",
                "tape": "C1_A001",
                "cameraRoll": "C1_A001",
                "sourceFilename": "A&B <C> \"D\" 'E'.mov",
                "sourcePath": "/prod/A&B <C> \"D\" 'E'.mov",
                "sourceRelativePath": "A&B <C> \"D\" 'E'.mov",
                "originalSourcePath": "/card/A&B <C> \"D\" 'E'.mov",
                "startTimecode": "10:00:00:00",
                "endTimecode": "10:00:01:00",
                "durationFrames": "25",
                "fps": "25",
                "acesAmf": "Report Data/ACES/C1_A001/C1_A001__A_B_C_D_E.amf",
                "color": {"idt": "IDT & <safe>", "odt": "ODT", "lmt": "LMT", "slope": "1 1 1", "offset": "0 0 0", "power": "1 1 1", "saturation": "1"},
            }
        });
        let (_req, report) = report_with_media(vec![item], Some(color_spec()));
        let out = tempfile::tempdir().unwrap();
        let xml_path = out.path().join("resolve_metadata.xml");
        write_resolve_metadata_xml(&xml_path, &report).unwrap();

        let text = std::fs::read_to_string(&xml_path).unwrap();
        let doc = roxmltree::Document::parse(&text).unwrap();
        let clip = doc.descendants().find(|n| n.has_tag_name("Clip")).unwrap();
        let source = clip
            .children()
            .find(|n| n.has_tag_name("SourceFilename"))
            .unwrap()
            .text()
            .unwrap();
        assert_eq!(source, "A&B <C> \"D\" 'E'.mov");
        let amf = clip
            .descendants()
            .find(|n| n.has_tag_name("ACES_AMF"))
            .unwrap()
            .text()
            .unwrap();
        assert_eq!(amf, "Report Data/ACES/C1_A001/C1_A001__A_B_C_D_E.amf");
        assert!(!std::path::Path::new(amf).is_absolute(), "{amf}");
        assert!(!amf.split('/').any(|part| part == ".."), "{amf}");
    }

    #[test]
    fn no_color_metadata_skips_color_fields_and_amf_path() {
        let mut req = req_with_spec(0, 0, None);
        req.color = Some(color_spec());
        req.no_color_metadata = true;
        let output = tempfile::tempdir().unwrap();
        let mut item = json!({
            "stem": "A001C001",
            "filename": "A001C001.mov",
            "relativePath": "A001C001.mov",
            "sourcePath": "/card/A001C001.mov",
            "timecode": "10:00:00:00",
            "durationSeconds": 1.0,
            "fps": 25.0,
        });

        add_resolve_metadata(&mut item, &req, output.path());

        assert!(item.get("acesAmfAbs").is_none(), "{item}");
        assert!(item["resolve"].get("color").is_none(), "{item}");
        assert!(item["resolve"].get("acesAmf").is_none(), "{item}");
    }

    #[test]
    fn ale_and_csv_carry_review_columns() {
        use crate::review::{ClipReview, Review};
        let mut review = Review::default();
        review.clips.insert(
            "A001C001.mov".to_string(),
            ClipReview {
                circle: true,
                rating: 4,
                note: "la buena".to_string(),
            },
        );
        // Second clip is NOT in the review at all — must fall back cleanly
        // (empty Circle/Star, CSV Comments keeps today's fixed text).
        let items = vec![
            json!({
                "filename": "A001C001.mov",
                "resolve": {"clipName": "C1_A001__A001C001", "sourceFilename": "A001C001.mov"},
            }),
            json!({
                "filename": "A001C002.mov",
                "resolve": {"clipName": "C1_A001__A001C002", "sourceFilename": "A001C002.mov"},
            }),
        ];
        let (_req, mut report) = report_with_media(items, None);
        let mut media: Vec<Value> = report["media"].as_array().cloned().unwrap_or_default();
        apply_review_to_media(&mut media, &review);
        report["media"] = json!(media);

        let out = tempfile::tempdir().unwrap();
        let csv_path = out.path().join("resolve_metadata.csv");
        let ale_path = out.path().join("resolve_metadata.ale");
        write_metadata_csv(&csv_path, &report).unwrap();
        write_metadata_ale(&ale_path, &report).unwrap();

        let mut csv_reader = csv::Reader::from_path(&csv_path).unwrap();
        let headers = csv_reader.headers().unwrap().clone();
        let header_names: Vec<&str> = headers.iter().collect();
        assert_eq!(&header_names[header_names.len() - 2..], ["Circle", "Star"]);
        let circle_col = headers.iter().position(|h| h == "Circle").unwrap();
        let star_col = headers.iter().position(|h| h == "Star").unwrap();
        let comments_col = headers.iter().position(|h| h == "Comments").unwrap();
        let rows: Vec<csv::StringRecord> = csv_reader.records().collect::<Result<_, _>>().unwrap();
        assert_eq!(&rows[0][circle_col], "Y");
        assert_eq!(&rows[0][star_col], "4");
        assert_eq!(&rows[0][comments_col], "la buena");
        assert_eq!(&rows[1][circle_col], "");
        assert_eq!(&rows[1][star_col], "");
        assert_eq!(
            &rows[1][comments_col],
            "OCF filename preserved; Resolve clip alias generated from roll + source filename."
        );

        let ale_text = std::fs::read_to_string(&ale_path).unwrap();
        let mut lines = ale_text.lines();
        let columns = lines
            .find(|line| *line == "Column")
            .and_then(|_| lines.next())
            .unwrap();
        let cols: Vec<&str> = columns.split('\t').collect();
        assert_eq!(&cols[cols.len() - 3..], ["Circle", "Star", "Comments"]);
        let data_rows: Vec<&str> = ale_text
            .lines()
            .skip_while(|line| *line != "Data")
            .skip(1)
            .collect();
        let first_fields: Vec<&str> = data_rows[0].split('\t').collect();
        assert_eq!(
            &first_fields[first_fields.len() - 3..],
            ["Y", "4", "la buena"]
        );
        let second_fields: Vec<&str> = data_rows[1].split('\t').collect();
        assert_eq!(&second_fields[second_fields.len() - 3..], ["", "", ""]);
    }

    /// `apply_review` rewrites
    /// CSV/ALE/HTML from an existing `data.json` + `review.json` — it must
    /// NEVER re-probe or otherwise touch the original OCF media (AGENTS.md:
    /// never modify OCF), which this pins by checking the source file's
    /// mtime is bit-for-bit unchanged after the call.
    ///
    /// `review.json` lives at ROLL level (one directory above `report_dir`,
    /// i.e. `report_dir`'s parent) per — NOT
    /// inside `report_dir` itself. That matters because `build_report`'s
    /// "output ya existe y no esta vacio" guard (see `build_report` above)
    /// treats any file inside `output` as reason to demand `--force`; a
    /// `review.json` saved before a report ever ran (item 4: review doesn't
    /// depend on the report existing) must never trip that guard.
    #[test]
    fn apply_review_rewrites_outputs_without_touching_media() {
        use crate::review::{ClipReview, Review};

        let tmp = tempfile::tempdir().unwrap();
        let media_file = tmp.path().join("card/A001C001.mov");
        std::fs::create_dir_all(media_file.parent().unwrap()).unwrap();
        std::fs::write(&media_file, b"fake ocf bytes").unwrap();
        let mtime_before = std::fs::metadata(&media_file).unwrap().modified().unwrap();

        let roll_dir = tmp.path().join("09_REPORTS/2026-07-05/A/A001");
        let report_dir = roll_dir.join("CameraReport");
        let data_dir = report_dir.join("Report Data");
        std::fs::create_dir_all(&data_dir).unwrap();
        let item = json!({
            "filename": "A001C001.mov",
            "resolve": {"clipName": "C1_A001__A001C001", "sourceFilename": "A001C001.mov"},
        });
        let (_req, report) = report_with_media(vec![item], None);
        std::fs::write(
            data_dir.join("data.json"),
            serde_json::to_string(&report).unwrap(),
        )
        .unwrap();
        std::fs::write(report_dir.join("index.html"), "<html>stale</html>").unwrap();

        let mut review = Review::default();
        review.clips.insert(
            "A001C001.mov".to_string(),
            ClipReview {
                circle: true,
                rating: 5,
                note: "top take".to_string(),
            },
        );
        // Roll level, NOT inside report_dir - this is the part that was RED
        // before `resolve_review_path` looked at `report_dir.parent()` first.
        review.save(&roll_dir.join("review.json")).unwrap();

        apply_review(&report_dir).unwrap();

        let csv = std::fs::read_to_string(data_dir.join("resolve_metadata.csv")).unwrap();
        assert!(csv.contains("top take"), "{csv}");
        let ale = std::fs::read_to_string(data_dir.join("resolve_metadata.ale")).unwrap();
        assert!(ale.contains("top take"), "{ale}");
        let html = std::fs::read_to_string(report_dir.join("index.html")).unwrap();
        assert!(html.contains("badge circle"), "{html}");
        assert!(!html.contains("stale"), "{html}");

        let mtime_after = std::fs::metadata(&media_file).unwrap().modified().unwrap();
        assert_eq!(
            mtime_before, mtime_after,
            "apply-review must never touch OCF media"
        );
    }

    /// A custom `--output` (no roll-level parent to speak of) still works if
    /// `review.json` was saved directly inside that output dir — the local
    /// fallback `resolve_review_path` uses when the roll-level candidate
    /// doesn't exist.
    #[test]
    fn apply_review_falls_back_to_report_dir_when_no_roll_level_review_exists() {
        use crate::review::{ClipReview, Review};

        let tmp = tempfile::tempdir().unwrap();
        let report_dir = tmp.path().join("custom_output");
        let data_dir = report_dir.join("Report Data");
        std::fs::create_dir_all(&data_dir).unwrap();
        let item = json!({
            "filename": "A001C001.mov",
            "resolve": {"clipName": "C1_A001__A001C001", "sourceFilename": "A001C001.mov"},
        });
        let (_req, report) = report_with_media(vec![item], None);
        std::fs::write(
            data_dir.join("data.json"),
            serde_json::to_string(&report).unwrap(),
        )
        .unwrap();

        let mut review = Review::default();
        review.clips.insert(
            "A001C001.mov".to_string(),
            ClipReview {
                circle: false,
                rating: 2,
                note: "fallback path".to_string(),
            },
        );
        review.save(&report_dir.join("review.json")).unwrap();

        apply_review(&report_dir).unwrap();

        let csv = std::fs::read_to_string(data_dir.join("resolve_metadata.csv")).unwrap();
        assert!(csv.contains("fallback path"), "{csv}");
    }

    #[test]
    fn ale_columns_are_import_friendly_and_empty_without_color() {
        let item = json!({
            "filename": "A\t001C001.mov",
            "clipAlias": "C1_A001__A001C001",
            "height": 2160,
            "fpsText": "25",
            "resolve": {
                "clipName": "C1_A001__A001C001",
                "reelName": "C1_A001",
                "tape": "C1_A001",
                "cameraRoll": "C1_A001",
                "sourceFilename": "A\t001C001.mov",
                "sourcePath": "/prod/A\t001C001.mov",
                "sourceRelativePath": "A\t001C001.mov",
                "originalSourcePath": "/card/A\t001C001.mov",
                "startTimecode": "10:00:00:00",
                "endTimecode": "10:00:01:00",
                "durationFrames": "25",
                "fps": "25",
            }
        });
        let (_req, report) = report_with_media(vec![item], None);
        let out = tempfile::tempdir().unwrap();
        let ale_path = out.path().join("resolve_metadata.ale");
        write_metadata_ale(&ale_path, &report).unwrap();
        let text = std::fs::read_to_string(ale_path).unwrap();
        let mut lines = text.lines();
        assert!(text.contains("VIDEO_FORMAT\tCUSTOM"), "{text}");
        let columns = lines
            .find(|line| *line == "Column")
            .and_then(|_| lines.next())
            .unwrap();
        let first_ten: Vec<&str> = columns.split('\t').take(10).collect();
        assert_eq!(
            first_ten,
            [
                "Name",
                "Tape",
                "Start",
                "End",
                "Tracks",
                "FPS",
                "Source File",
                "Source Path",
                "Camera Roll",
                "Clip Alias"
            ]
        );
        let data = text
            .lines()
            .skip_while(|line| *line != "Data")
            .nth(1)
            .unwrap();
        let fields: Vec<&str> = data.split('\t').collect();
        assert_eq!(fields.len(), 24, "{data}");
        // 13..21: ACES/CDL columns, empty without color. 21..24:
        // Circle/Star/Comments, empty for a clip with no review.json entry.
        assert_eq!(
            fields[13..24],
            ["", "", "", "", "", "", "", "", "", "", ""],
            "{data}"
        );
        assert!(!fields
            .iter()
            .any(|field| field.contains('\n') || field.contains('\r')));
    }

    #[test]
    fn artifact_manifest_records_metadata_sha_and_amf_details() {
        let tmp = tempfile::tempdir().unwrap();
        let output = tmp.path();
        let data_dir = output.join("Report Data");
        std::fs::create_dir_all(data_dir.join("ACES/C1_A001")).unwrap();
        let html = output.join("index.html");
        let data = data_dir.join("data.json");
        let clip_amf = data_dir.join("ACES/C1_A001/C1_A001__A001C001.amf");
        let master_amf = data_dir.join("ACES/C1_A001/C1_A001.amf");
        std::fs::write(&html, "<html></html>").unwrap();
        std::fs::write(&data, "{}").unwrap();
        std::fs::write(&clip_amf, "<ACESMetadataFile/>").unwrap();
        std::fs::write(&master_amf, "<ACESMetadataFile/>").unwrap();
        let report = json!({
            "reportName": "20260617_C1_A001",
            "createdAt": "2026-06-19T00:00:00Z",
        });
        let manifest_path = data_dir.join("manifest.json");

        write_report_manifest(
            &manifest_path,
            output,
            &report,
            &[
                ManifestArtifact::new("html", html.clone()),
                ManifestArtifact::new("data", data.clone()),
                ManifestArtifact::new("amf", clip_amf.clone()).with_clip_alias("C1_A001__A001C001"),
                ManifestArtifact::new("amf", master_amf.clone()).with_roll_master("C1_A001"),
            ],
        )
        .unwrap();

        let manifest: Value =
            serde_json::from_str(&std::fs::read_to_string(manifest_path).unwrap()).unwrap();
        assert_eq!(manifest["reportName"], "20260617_C1_A001");
        let artifacts = manifest["artifacts"].as_array().unwrap();
        assert_eq!(artifacts.len(), 4);
        assert_eq!(artifacts[0]["rel"], "index.html");
        assert_eq!(artifacts[0]["path"], "index.html");
        assert_eq!(artifacts[0]["sha256"].as_str().unwrap().len(), 64);
        assert_eq!(artifacts[2]["clip_alias"], "C1_A001__A001C001");
        assert_eq!(artifacts[3]["roll_master"], "C1_A001");
    }

    #[test]
    fn report_result_fields_match_new_outputs() {
        // build_report_model-based smoke: ReportResult must expose resolve_xml
        // and amf_paths so callers can surface them in CLI logs.
        let result = ReportResult {
            output: std::path::PathBuf::from("/out"),
            html: std::path::PathBuf::from("/out/index.html"),
            data: std::path::PathBuf::from("/out/Report Data/data.json"),
            resolve_csv: std::path::PathBuf::from("/out/Report Data/resolve_metadata.csv"),
            resolve_ale: std::path::PathBuf::from("/out/Report Data/resolve_metadata.ale"),
            alias_map: std::path::PathBuf::from("/out/Report Data/alias_map.csv"),
            resolve_xml: std::path::PathBuf::from("/out/Report Data/resolve_metadata.xml"),
            amf_paths: vec![std::path::PathBuf::from(
                "/out/Report Data/ACES/C1_A001/x.amf",
            )],
            manifest: std::path::PathBuf::from("/out/Report Data/manifest.json"),
            pdf: None,
            media_count: 1,
            summary: json!({"clipCount": 1}),
        };
        assert_eq!(
            result.resolve_xml.file_name().unwrap(),
            "resolve_metadata.xml"
        );
        assert_eq!(result.amf_paths.len(), 1);
        assert_eq!(result.manifest.file_name().unwrap(), "manifest.json");
    }

    #[test]
    fn csv_and_ale_writers_use_metadata_module() {
        let item = json!({
            "filename": "A001C001.mov",
            "clipAlias": "C1_A001__A001C001",
            "fpsText": "25",
            "resolution": "3840x2160",
            "codec": "ProRes",
            "resolve": {
                "clipName": "C1_A001__A001C001",
                "reelName": "C1_A001",
                "tape": "C1_A001",
                "cameraRoll": "C1_A001",
                "sourceFilename": "A001C001.mov",
                "sourcePath": "/prod/clip.mov",
                "sourceRelativePath": "A001C001.mov",
                "originalSourcePath": "/card/A001C001.mov",
                "startTimecode": "10:00:00:00",
                "endTimecode": "10:00:01:00",
                "durationFrames": "25",
                "fps": "25",
            }
        });
        let (req, report) = report_with_media(vec![item], None);
        let out = req.output.as_ref().unwrap().clone();
        std::fs::create_dir_all(&out).unwrap();
        write_metadata_csv(&out.join("resolve_metadata.csv"), &report).unwrap();
        write_metadata_ale(&out.join("resolve_metadata.ale"), &report).unwrap();
        write_alias_map(&out.join("alias_map.csv"), &report).unwrap();
        let csv = std::fs::read_to_string(out.join("resolve_metadata.csv")).unwrap();
        assert!(csv.contains("A001C001.mov"), "{csv}");
        let ale = std::fs::read_to_string(out.join("resolve_metadata.ale")).unwrap();
        assert!(ale.contains("C1_A001__A001C001"), "{ale}");
    }

    #[test]
    fn req_with_spec_helper_compiles() {
        let _ = req_with_spec(0, 0, None);
    }

    fn req_with_spec(w: i64, h: i64, fps: Option<f64>) -> ReportRequest {
        ReportRequest {
            source: std::path::PathBuf::from("/tmp/x"),
            output: None,
            root: None,
            shootday: "20260617_EP_Day_MU".into(),
            camera: "C1".into(),
            roll: "C1_A001".into(),
            project: "P".into(),
            pdf: false,
            no_thumbnails: true,
            force: false,
            limit: None,
            expected_width: w,
            expected_height: h,
            expected_fps: fps,
            layout: crate::project::LayoutSpec::default(),
            no_color_metadata: false,
            color: None,
        }
    }

    fn color_spec() -> crate::project::ColorSpec {
        crate::project::ColorSpec {
            aces_idt: "ACESproxy.ACEScct.1000nits".to_string(),
            aces_odt: "ACES.Rec709.100nits".to_string(),
            lmt_sop: crate::project::Sop {
                slope: [1.1, 1.0, 0.9],
                offset: [0.01, 0.0, -0.01],
                power: [1.0, 1.0, 1.0],
            },
            lmt_saturation: 1.05,
        }
    }
}
