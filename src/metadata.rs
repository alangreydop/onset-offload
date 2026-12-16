//! Resolve/Avid metadata writers (CSV, ALE, alias map, XML) plus ACES 2.0 AMF
//! look files. All functions are pure writers over the report JSON model so
//! `report.rs` stays focused on probing and orchestration.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use crate::common::safe_token_or_untitled;

const CSV_COLUMNS: [&str; 21] = [
    "File Name",
    "Clip Name",
    "Clip Alias",
    "Reel Name",
    "Tape",
    "Camera Roll",
    "Roll/Card #",
    "Start TC",
    "End TC",
    "Duration Frames",
    "FPS",
    "Camera #",
    "Source File",
    "Source Path",
    "Source Relative Path",
    "Original Source Path",
    "Resolution",
    "Codec",
    "Comments",
    // --- review columns (appended, never reordered — Avid/Resolve
    // import by position for the columns above).
    "Circle",
    "Star",
];

const ALIAS_COLUMNS: [&str; 12] = [
    "clip_alias",
    "reel_name",
    "source_filename",
    "source_relative_path",
    "source_path",
    "original_source_path",
    "start_tc",
    "end_tc",
    "duration_frames",
    "fps",
    "camera",
    "shootday",
];

const ALE_COLUMNS: [&str; 24] = [
    // --- Resolve/Avid core columns (indices 0-9). Never change order or remove.
    "Name",
    "Tape",
    "Start",
    "End",
    "Tracks",
    "FPS",
    "Source File",
    "Source Path",
    "Camera Roll",
    "Clip Alias",
    // --- Editorial/project columns (10-12)
    "Camera",
    "Shootday",
    "Roll/Card #",
    // --- ACES 2.0 / CDL color columns (13-20). Empty unless color is configured.
    "ACES_AMF",
    "ACES_IDT",
    "ACES_LMT",
    "ACES_ODT",
    "CDL_Slope",
    "CDL_Offset",
    "CDL_Power",
    "CDL_Saturation",
    // --- review columns (appended, never reordered).
    "Circle",
    "Star",
    "Comments",
];

pub(crate) fn value_str(value: &Value) -> Option<String> {
    match value {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

pub(crate) fn opt(value: Option<&Value>) -> String {
    value.and_then(value_str).unwrap_or_default()
}

/// Escape a string so it never contains tabs/newlines inside an ALE field.
pub(crate) fn ale_value(value: String) -> String {
    value.replace(['\t', '\r', '\n'], " ")
}

/// Escape XML attribute / text content. Minimal but sufficient for UTF-8 paths
/// and metadata; does not attempt full HTML entity coverage.
pub(crate) fn xml_esc(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

pub fn write_metadata_csv(path: &Path, report: &Value) -> Result<(), String> {
    let mut writer = csv::Writer::from_path(path).map_err(|e| e.to_string())?;
    writer
        .write_record(CSV_COLUMNS)
        .map_err(|e| e.to_string())?;
    for item in report["media"].as_array().cloned().unwrap_or_default() {
        let resolve = item.get("resolve").cloned().unwrap_or(json!({}));
        let fps = resolve
            .get("fps")
            .and_then(value_str)
            .unwrap_or_else(|| opt(item.get("fpsText")));
        let review = item.get("review");
        let comments = review
            .and_then(|r| r.get("note"))
            .and_then(value_str)
            .filter(|note| !note.is_empty())
            .unwrap_or_else(|| {
                "OCF filename preserved; Resolve clip alias generated from roll + source filename."
                    .to_string()
            });
        writer
            .write_record([
                opt(item.get("filename")),
                opt(resolve.get("clipName")),
                opt(item.get("clipAlias")),
                opt(resolve.get("reelName")),
                opt(resolve.get("tape")),
                opt(resolve.get("cameraRoll")),
                opt(report.get("roll")),
                opt(resolve.get("startTimecode")),
                opt(resolve.get("endTimecode")),
                opt(resolve.get("durationFrames")),
                fps,
                opt(report.get("camera")),
                opt(resolve.get("sourceFilename")),
                opt(resolve.get("sourcePath")),
                opt(resolve.get("sourceRelativePath")),
                opt(resolve.get("originalSourcePath")),
                opt(item.get("resolution")),
                opt(item.get("codec")),
                comments,
                review_circle(review),
                review_star(review),
            ])
            .map_err(|e| e.to_string())?;
    }
    writer.flush().map_err(|e| e.to_string())
}

/// `"Y"` if the clip is circled, else empty — Avid's own ALE convention for
/// a boolean column.
fn review_circle(review: Option<&Value>) -> String {
    let circled = review
        .and_then(|r| r.get("circle"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    if circled {
        "Y".to_string()
    } else {
        String::new()
    }
}

/// `"1"`..`"5"`, or empty for an unset (0) rating.
fn review_star(review: Option<&Value>) -> String {
    let rating = review
        .and_then(|r| r.get("rating"))
        .and_then(Value::as_u64)
        .unwrap_or(0);
    if rating == 0 {
        String::new()
    } else {
        rating.to_string()
    }
}

pub fn write_alias_map(path: &Path, report: &Value) -> Result<(), String> {
    let mut writer = csv::Writer::from_path(path).map_err(|e| e.to_string())?;
    writer
        .write_record(ALIAS_COLUMNS)
        .map_err(|e| e.to_string())?;
    for item in report["media"].as_array().cloned().unwrap_or_default() {
        let resolve = item.get("resolve").cloned().unwrap_or(json!({}));
        let fps = resolve
            .get("fps")
            .and_then(value_str)
            .unwrap_or_else(|| opt(item.get("fpsText")));
        writer
            .write_record([
                opt(item.get("clipAlias")),
                opt(resolve.get("reelName")),
                opt(resolve.get("sourceFilename")),
                opt(resolve.get("sourceRelativePath")),
                opt(resolve.get("sourcePath")),
                opt(resolve.get("originalSourcePath")),
                opt(resolve.get("startTimecode")),
                opt(resolve.get("endTimecode")),
                opt(resolve.get("durationFrames")),
                fps,
                opt(report.get("camera")),
                opt(report.get("shootday")),
            ])
            .map_err(|e| e.to_string())?;
    }
    writer.flush().map_err(|e| e.to_string())
}

/// Avid ALE `VIDEO_FORMAT` token derived from the dominant clip height. Avid has
/// numeric tokens only for HD/SD rasters; UHD/4K/6K and anything non-standard are
/// written as `CUSTOM` (a 2160 shoot must never be mislabeled `1080`).
pub fn ale_video_format(media: &[Value]) -> String {
    let height_of = |item: &Value| -> Option<i64> {
        match item.get("height") {
            Some(Value::Number(n)) => n.as_i64(),
            Some(Value::String(s)) => s.parse().ok(),
            _ => None,
        }
        .filter(|h| *h > 0)
    };
    let mut counts: BTreeMap<i64, usize> = BTreeMap::new();
    for item in media {
        if let Some(h) = height_of(item) {
            *counts.entry(h).or_insert(0) += 1;
        }
    }
    // Most frequent height wins; ties break to the taller raster (BTreeMap order).
    let dominant = counts
        .into_iter()
        .max_by(|a, b| a.1.cmp(&b.1).then(a.0.cmp(&b.0)));
    match dominant.map(|(h, _)| h) {
        Some(1080) => "1080".to_string(),
        Some(720) => "720".to_string(),
        _ => "CUSTOM".to_string(),
    }
}

pub fn write_metadata_ale(path: &Path, report: &Value) -> Result<(), String> {
    let media = report["media"].as_array().cloned().unwrap_or_default();
    let fps = media
        .iter()
        .find_map(|item| {
            item.get("resolve")
                .and_then(|r| r.get("fps"))
                .and_then(value_str)
        })
        .unwrap_or_else(|| "25".to_string());
    let mut lines = vec![
        "Heading".to_string(),
        "FIELD_DELIM\tTABS".to_string(),
        format!("VIDEO_FORMAT\t{}", ale_video_format(&media)),
        "AUDIO_FORMAT\t48khz".to_string(),
        format!("FPS\t{fps}"),
        String::new(),
        "Column".to_string(),
        ALE_COLUMNS.join("\t"),
        String::new(),
        "Data".to_string(),
    ];
    for item in &media {
        let resolve = item.get("resolve").cloned().unwrap_or(json!({}));
        let fps_value = resolve
            .get("fps")
            .and_then(value_str)
            .unwrap_or_else(|| opt(item.get("fpsText")));
        let clip_alias = opt(item.get("clipAlias"));
        let amf_rel = resolve
            .get("acesAmf")
            .and_then(value_str)
            .unwrap_or_default();
        let color = resolve.get("color").cloned().unwrap_or(json!({}));
        let cdl_slope = color.get("slope").and_then(value_str).unwrap_or_default();
        let cdl_offset = color.get("offset").and_then(value_str).unwrap_or_default();
        let cdl_power = color.get("power").and_then(value_str).unwrap_or_default();
        let values = [
            opt(resolve.get("clipName")),
            opt(resolve.get("tape")),
            opt(resolve.get("startTimecode")),
            opt(resolve.get("endTimecode")),
            "V".to_string(),
            fps_value,
            opt(resolve.get("sourceFilename")),
            opt(resolve.get("sourcePath")),
            opt(resolve.get("cameraRoll")),
            clip_alias.clone(),
            // --- editorial/project columns
            opt(report.get("camera")),
            opt(report.get("shootday")),
            opt(report.get("roll")),
            // --- ACES / CDL columns
            amf_rel,
            color.get("idt").and_then(value_str).unwrap_or_default(),
            color.get("lmt").and_then(value_str).unwrap_or_default(),
            color.get("odt").and_then(value_str).unwrap_or_default(),
            cdl_slope,
            cdl_offset,
            cdl_power,
            color
                .get("saturation")
                .and_then(value_str)
                .unwrap_or_default(),
            // --- review columns
            review_circle(item.get("review")),
            review_star(item.get("review")),
            item.get("review")
                .and_then(|r| r.get("note"))
                .and_then(value_str)
                .unwrap_or_default(),
        ];
        lines.push(
            values
                .into_iter()
                .map(ale_value)
                .collect::<Vec<_>>()
                .join("\t"),
        );
    }
    std::fs::write(path, lines.join("\n") + "\n").map_err(|e| e.to_string())
}

/// Resolve `resolve_metadata.xml` — per-roll clip list consumed by Resolve's
/// media import / metadata reconcile workflow.
pub fn write_resolve_metadata_xml(path: &Path, report: &Value) -> Result<(), String> {
    let mut out = String::new();
    out.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    out.push_str("<ResolveMetadata>\n");
    for item in report["media"].as_array().cloned().unwrap_or_default() {
        let resolve = item.get("resolve").cloned().unwrap_or(json!({}));
        out.push_str("  <Clip>\n");
        xml_child(&mut out, "ClipName", &opt(resolve.get("clipName")));
        xml_child(&mut out, "ReelName", &opt(resolve.get("reelName")));
        xml_child(&mut out, "Tape", &opt(resolve.get("tape")));
        xml_child(&mut out, "CameraRoll", &opt(resolve.get("cameraRoll")));
        xml_child(
            &mut out,
            "SourceFilename",
            &opt(resolve.get("sourceFilename")),
        );
        xml_child(&mut out, "SourcePath", &opt(resolve.get("sourcePath")));
        xml_child(
            &mut out,
            "SourceRelativePath",
            &opt(resolve.get("sourceRelativePath")),
        );
        xml_child(
            &mut out,
            "OriginalSourcePath",
            &opt(resolve.get("originalSourcePath")),
        );
        xml_child(
            &mut out,
            "StartTimecode",
            &opt(resolve.get("startTimecode")),
        );
        xml_child(&mut out, "EndTimecode", &opt(resolve.get("endTimecode")));
        xml_child(
            &mut out,
            "DurationFrames",
            &opt(resolve.get("durationFrames")),
        );
        xml_child(&mut out, "FPS", &opt(resolve.get("fps")));
        xml_child(&mut out, "Camera", &opt(report.get("camera")));
        xml_child(&mut out, "Shootday", &opt(report.get("shootday")));
        xml_child(&mut out, "Roll", &opt(report.get("roll")));
        if let Some(color) = resolve.get("color") {
            out.push_str("    <Color>\n");
            xml_child(&mut out, "ACES_IDT", &opt(color.get("idt")));
            xml_child(&mut out, "ACES_LMT", &opt(color.get("lmt")));
            xml_child(&mut out, "ACES_ODT", &opt(color.get("odt")));
            xml_child(&mut out, "CDL_Slope", &opt(color.get("slope")));
            xml_child(&mut out, "CDL_Offset", &opt(color.get("offset")));
            xml_child(&mut out, "CDL_Power", &opt(color.get("power")));
            xml_child(&mut out, "CDL_Saturation", &opt(color.get("saturation")));
            xml_child(&mut out, "ACES_AMF", &opt(resolve.get("acesAmf")));
            out.push_str("    </Color>\n");
        }
        out.push_str("  </Clip>\n");
    }
    out.push_str("</ResolveMetadata>\n");
    std::fs::write(path, out).map_err(|e| e.to_string())
}

fn xml_child(out: &mut String, tag: &str, value: &str) {
    if value.is_empty() {
        out.push_str(&format!("    <{tag}/>\n"));
    } else {
        out.push_str(&format!("    <{tag}>{}</{tag}>\n", xml_esc(value)));
    }
}

/// ACES 2.0 AMF (ACES Metadata File) per-clip look. Contains a minimal but
/// schema-valid `ProcessList` with an InputTransform, a CDL-based LMT, and an
/// OutputTransform. File name is derived from clip alias; path is relative to
/// the report output.
pub fn write_amf_look(path: &Path, report: &Value, item: &Value) -> Result<(), String> {
    let resolve = item.get("resolve").cloned().unwrap_or(json!({}));
    let color = resolve.get("color").cloned().unwrap_or(json!({}));
    let clip_name = opt(resolve.get("clipName"));
    let roll = opt(report.get("roll"));

    let idt = opt(color.get("idt"));
    let odt = opt(color.get("odt"));
    let lmt = opt(color.get("lmt"));
    let slope = parse_triplet(&opt(color.get("slope")));
    let offset = parse_triplet(&opt(color.get("offset")));
    let power = parse_triplet(&opt(color.get("power")));
    let saturation = opt(color.get("saturation")).parse::<f64>().unwrap_or(1.0);

    let mut out = String::new();
    out.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    out.push_str("<ACESMetadataFile xmlns=\"urn:AMPAS:aces:amf:ver:2.0\" version=\"2.0\">\n");
    out.push_str("  <Pipeline>\n");
    // Input Transform
    if !idt.is_empty() {
        out.push_str(&format!(
            "    <InputTransform applied=\"false\">\n      <TransformID>{}</TransformID>\n    </InputTransform>\n",
            xml_esc(&idt)
        ));
    }
    // LMT via CDL
    if !lmt.is_empty() || slope.is_some() {
        out.push_str("    <LookTransform applied=\"true\" description=\"onset CDL\">\n");
        out.push_str("      <ProcessList id=\"cdl-lmt\" version=\"1.3\">\n");
        out.push_str("        <ASC_CDL id=\"cdl\">\n");
        out.push_str("          <SOP>\n");
        if let Some(v) = slope {
            out.push_str(&format!(
                "            <Slope>{:.6} {:.6} {:.6}</Slope>\n",
                v[0], v[1], v[2]
            ));
        }
        if let Some(v) = offset {
            out.push_str(&format!(
                "            <Offset>{:.6} {:.6} {:.6}</Offset>\n",
                v[0], v[1], v[2]
            ));
        }
        if let Some(v) = power {
            out.push_str(&format!(
                "            <Power>{:.6} {:.6} {:.6}</Power>\n",
                v[0], v[1], v[2]
            ));
        }
        out.push_str("          </SOP>\n");
        out.push_str(&format!(
            "          <Saturation>{saturation:.6}</Saturation>\n"
        ));
        out.push_str("        </ASC_CDL>\n");
        out.push_str("      </ProcessList>\n");
        out.push_str("    </LookTransform>\n");
    }
    // Output Transform
    if !odt.is_empty() {
        out.push_str(&format!(
            "    <OutputTransform applied=\"false\">\n      <TransformID>{}</TransformID>\n    </OutputTransform>\n",
            xml_esc(&odt)
        ));
    }
    out.push_str("  </Pipeline>\n");
    out.push_str("  <ClipName>");
    out.push_str(&xml_esc(&clip_name));
    out.push_str("</ClipName>\n");
    out.push_str("  <Sequence>");
    out.push_str(&xml_esc(&roll));
    out.push_str("</Sequence>\n");
    out.push_str("</ACESMetadataFile>\n");

    std::fs::create_dir_all(path.parent().unwrap_or(Path::new("."))).map_err(|e| e.to_string())?;
    std::fs::write(path, out).map_err(|e| e.to_string())
}

/// Per-roll master AMF. It carries the same color pipeline as the per-clip AMFs
/// and references each per-clip AMF path from inside the Pipeline block.
pub fn write_amf_roll_master(path: &Path, report: &Value, media: &[Value]) -> Result<(), String> {
    let Some(first_color_item) = media
        .iter()
        .find(|item| item.get("resolve").and_then(|r| r.get("color")).is_some())
    else {
        return Ok(());
    };
    let resolve = first_color_item
        .get("resolve")
        .cloned()
        .unwrap_or(json!({}));
    let color = resolve.get("color").cloned().unwrap_or(json!({}));
    let roll = opt(report.get("roll"));
    let idt = opt(color.get("idt"));
    let odt = opt(color.get("odt"));
    let lmt = opt(color.get("lmt"));
    let slope = parse_triplet(&opt(color.get("slope")));
    let offset = parse_triplet(&opt(color.get("offset")));
    let power = parse_triplet(&opt(color.get("power")));
    let saturation = opt(color.get("saturation")).parse::<f64>().unwrap_or(1.0);

    let mut out = String::new();
    out.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    out.push_str("<ACESMetadataFile xmlns=\"urn:AMPAS:aces:amf:ver:2.0\" version=\"2.0\">\n");
    out.push_str("  <Pipeline>\n");
    if !idt.is_empty() {
        out.push_str(&format!(
            "    <InputTransform applied=\"false\">\n      <TransformID>{}</TransformID>\n    </InputTransform>\n",
            xml_esc(&idt)
        ));
    }
    if !lmt.is_empty() || slope.is_some() {
        out.push_str("    <LookTransform applied=\"true\" description=\"roll CDL\">\n");
        out.push_str("      <ProcessList id=\"roll-cdl-lmt\" version=\"1.3\">\n");
        out.push_str("        <ASC_CDL id=\"roll-cdl\">\n");
        out.push_str("          <SOP>\n");
        if let Some(v) = slope {
            out.push_str(&format!(
                "            <Slope>{:.6} {:.6} {:.6}</Slope>\n",
                v[0], v[1], v[2]
            ));
        }
        if let Some(v) = offset {
            out.push_str(&format!(
                "            <Offset>{:.6} {:.6} {:.6}</Offset>\n",
                v[0], v[1], v[2]
            ));
        }
        if let Some(v) = power {
            out.push_str(&format!(
                "            <Power>{:.6} {:.6} {:.6}</Power>\n",
                v[0], v[1], v[2]
            ));
        }
        out.push_str("          </SOP>\n");
        out.push_str(&format!(
            "          <Saturation>{saturation:.6}</Saturation>\n"
        ));
        out.push_str("        </ASC_CDL>\n");
        out.push_str("      </ProcessList>\n");
        out.push_str("    </LookTransform>\n");
    }
    if !odt.is_empty() {
        out.push_str(&format!(
            "    <OutputTransform applied=\"false\">\n      <TransformID>{}</TransformID>\n    </OutputTransform>\n",
            xml_esc(&odt)
        ));
    }
    for item in media {
        let rel = item
            .get("resolve")
            .and_then(|r| r.get("acesAmf"))
            .and_then(value_str)
            .unwrap_or_default();
        if rel.is_empty() {
            continue;
        }
        let file_name = Path::new(&rel)
            .file_name()
            .map(|name| name.to_string_lossy().to_string())
            .unwrap_or(rel);
        out.push_str(&format!(
            "    <ClipAMF path=\"{}\" />\n",
            xml_esc(&file_name)
        ));
    }
    out.push_str("  </Pipeline>\n");
    out.push_str("  <ClipName>");
    out.push_str(&xml_esc(&roll));
    out.push_str("</ClipName>\n");
    out.push_str("  <Sequence>");
    out.push_str(&xml_esc(&roll));
    out.push_str("</Sequence>\n");
    out.push_str("</ACESMetadataFile>\n");

    std::fs::create_dir_all(path.parent().unwrap_or(Path::new("."))).map_err(|e| e.to_string())?;
    std::fs::write(path, out).map_err(|e| e.to_string())
}

fn parse_triplet(value: &str) -> Option<[f64; 3]> {
    let parts: Vec<&str> = value.split_whitespace().collect();
    if parts.len() == 3 {
        if let (Ok(a), Ok(b), Ok(c)) = (parts[0].parse(), parts[1].parse(), parts[2].parse()) {
            return Some([a, b, c]);
        }
    }
    None
}

/// Write every per-clip AMF file referenced by the report's `acesAmfAbs` fields.
/// Returns the list of written absolute paths.
pub fn write_amf_looks_for_report(report: &Value) -> Result<Vec<PathBuf>, String> {
    let mut written = Vec::new();
    let media = report["media"].as_array().cloned().unwrap_or_default();
    for item in &media {
        let Some(abs) = item
            .get("acesAmfAbs")
            .and_then(|v| v.as_str())
            .map(PathBuf::from)
        else {
            continue;
        };
        if let Some(parent) = abs.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        write_amf_look(&abs, report, item)?;
        written.push(abs);
    }
    if let Some(first) = written.first() {
        let roll = safe_token_or_untitled(&opt(report.get("roll")));
        let master = first
            .parent()
            .unwrap_or(Path::new("."))
            .join(format!("{roll}.amf"));
        write_amf_roll_master(&master, report, &media)?;
        written.push(master);
    }
    Ok(written)
}
