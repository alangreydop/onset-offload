//! Guess media kind, camera, unit and proxy profile from the file names on a
//! card. Only high-confidence detections are applied on their own.

use std::path::Path;

use serde_json::{json, Value};

use crate::server::config::preset_by_id;

pub const SOURCE_SCAN_LIMIT: usize = 5000;
const SOURCE_SKIP_DIRS: [&str; 4] = [
    ".Trashes",
    ".Spotlight-V100",
    ".fseventsd",
    ".TemporaryItems",
];
const SOURCE_SKIP_FILES: [&str; 1] = [".DS_Store"];

// (prefix, camera, unit, proxy_profile, preset)
const SOURCE_CAMERA_RULES: [(&str, &str, &str, &str, &str); 6] = [
    ("A_CAM", "A_CAM", "MU", "editorial", "main-unit"),
    ("B_CAM", "B_CAM", "MU", "editorial", "main-unit"),
    ("C_CAM", "C_CAM", "MU", "review", "small-camera"),
    ("D_CAM", "D_CAM", "MU", "editorial", "main-unit"),
    ("E_CAM", "E_CAM", "MU", "editorial", "main-unit"),
    // Everything detects into the main unit; other units are set by hand.
    ("DJI", "DRONE", "MU", "review", "drone"),
];

fn source_file_names(source: &str, limit: usize) -> Vec<String> {
    let root = Path::new(source);
    if !root.is_dir() {
        return Vec::new();
    }
    let mut names = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            return Vec::new();
        };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            let path = entry.path();
            if path.is_dir() {
                if !SOURCE_SKIP_DIRS.contains(&name.as_str()) {
                    stack.push(path);
                }
            } else {
                if SOURCE_SKIP_FILES.contains(&name.as_str()) || name.starts_with('.') {
                    continue;
                }
                names.push(name);
                if names.len() >= limit {
                    return names;
                }
            }
        }
    }
    names
}

fn unknown(reason: &str) -> Value {
    json!({
        "confidence": "unknown",
        "media_kind": "unknown",
        "reason": reason,
    })
}

fn has_word_token(name_upper: &str, token: &str) -> bool {
    // Pattern: (r"(^|[_ -])TOKEN([_ -]|$)")
    let separators = ['_', ' ', '-'];
    let mut start = 0;
    while let Some(pos) = name_upper[start..].find(token) {
        let absolute = start + pos;
        let before_ok = absolute == 0
            || name_upper[..absolute]
                .chars()
                .last()
                .map(|c| separators.contains(&c))
                .unwrap_or(false);
        let after = absolute + token.len();
        let after_ok = after == name_upper.len()
            || name_upper[after..]
                .chars()
                .next()
                .map(|c| separators.contains(&c))
                .unwrap_or(false);
        if before_ok && after_ok {
            return true;
        }
        start = absolute + 1;
        if start >= name_upper.len() {
            break;
        }
    }
    false
}

fn has_sd_slot_name(name_upper: &str) -> bool {
    // Pattern: (^|[_ -])SD\d+([_ -]|$)
    let separators = ['_', ' ', '-'];
    let bytes = name_upper.as_bytes();
    let mut i = 0;
    while i + 2 < bytes.len() + 1 {
        if let Some(pos) = name_upper[i..].find("SD") {
            let absolute = i + pos;
            let before_ok = absolute == 0
                || name_upper[..absolute]
                    .chars()
                    .last()
                    .map(|c| separators.contains(&c))
                    .unwrap_or(false);
            let digits_end = name_upper[absolute + 2..]
                .find(|c: char| !c.is_ascii_digit())
                .map(|offset| absolute + 2 + offset)
                .unwrap_or(name_upper.len());
            let has_digits = digits_end > absolute + 2;
            let after_ok = digits_end == name_upper.len()
                || name_upper[digits_end..]
                    .chars()
                    .next()
                    .map(|c| separators.contains(&c))
                    .unwrap_or(false);
            if before_ok && has_digits && after_ok {
                return true;
            }
            i = absolute + 1;
        } else {
            break;
        }
    }
    false
}

fn sound_score(names: &[String]) -> (usize, usize, bool) {
    let wav_count = names
        .iter()
        .filter(|name| name.to_lowercase().ends_with(".wav"))
        .count();
    let report_count = names
        .iter()
        .filter(|name| name.to_uppercase().contains("REPORT"))
        .count();
    let sound_named = names.iter().any(|name| {
        let upper = name.to_uppercase();
        has_word_token(&upper, "833") || has_sd_slot_name(&upper)
    });
    (wav_count, report_count, sound_named)
}

fn sound_detection(names: &[String], wav_count: usize, report_count: usize) -> Value {
    json!({
        "confidence": "high",
        "media_kind": "sound",
        "camera": "SOUND",
        "unit": "MU",
        "proxy_profile": "review",
        "preset": "sound",
        "roll": "auto",
        "make_proxies": false,
        "pdf": false,
        "reason": "mayoria WAV / Sound Devices",
        "file_count": names.len(),
        "wav_count": wav_count,
        "report_count": report_count,
    })
}

pub fn detect_source_identity(source: &str) -> Value {
    detect_source_identity_for(source, &[])
}

/// Like [`detect_source_identity`], also recognising the project's own cameras
/// when their files start with the camera name. Those win over the built-in
/// rules, and the longest matching name wins among them.
pub fn detect_source_identity_for(source: &str, cameras: &[String]) -> Value {
    let names = source_file_names(source, SOURCE_SCAN_LIMIT);
    if names.is_empty() {
        return unknown("source no accesible");
    }
    let upper_names: Vec<String> = names.iter().map(|n| n.to_uppercase()).collect();
    if let Some((camera, count)) = best_project_camera(&upper_names, cameras) {
        return json!({
            "media_kind": "camera",
            "camera": camera,
            "unit": "MU",
            "proxy_profile": "editorial",
            "preset": crate::server::config::DEFAULT_PRESET_ID,
            "confidence": camera_confidence(count, names.len()),
            "roll": "auto",
            "reason": format!("cámara del proyecto {camera}"),
            "file_count": names.len(),
            "match_count": count,
        });
    }
    let mut best_prefix = SOURCE_CAMERA_RULES[0].0;
    let mut best_count = 0usize;
    for (prefix, ..) in SOURCE_CAMERA_RULES {
        let count = upper_names
            .iter()
            .filter(|name| name.starts_with(prefix))
            .count();
        if count > best_count {
            best_prefix = prefix;
            best_count = count;
        }
    }
    let (wav_count, report_count, sound_named) = sound_score(&names);
    let sound_ratio = wav_count as f64 / names.len().max(1) as f64;
    let sound_confident = wav_count >= 2 && (sound_ratio >= 0.6 || sound_named);
    if sound_confident && best_count == 0 {
        return sound_detection(&names, wav_count, report_count);
    }
    if best_count > 0 {
        let (prefix, camera, unit, proxy_profile, preset) = SOURCE_CAMERA_RULES
            .into_iter()
            .find(|(p, ..)| *p == best_prefix)
            .unwrap();
        let confidence = camera_confidence(best_count, names.len());
        return json!({
            "media_kind": "camera",
            "camera": camera,
            "unit": unit,
            "proxy_profile": proxy_profile,
            "preset": preset,
            "confidence": confidence,
            "roll": "auto",
            "reason": format!("prefijo de archivo {prefix}"),
            "file_count": names.len(),
            "match_count": best_count,
        });
    }
    if sound_confident {
        return sound_detection(&names, wav_count, report_count);
    }
    unknown("sin patron conocido")
}

fn camera_confidence(matches: usize, files: usize) -> &'static str {
    if matches >= 2 || matches * 2 >= files {
        "high"
    } else {
        "medium"
    }
}

/// The project camera most files are named after. Cameras already covered by
/// the built-in rules keep their own unit and proxy settings.
fn best_project_camera<'a>(
    upper_names: &[String],
    cameras: &'a [String],
) -> Option<(&'a str, usize)> {
    let custom: Vec<(&str, String)> = cameras
        .iter()
        .map(|camera| (camera.as_str(), camera.trim().to_uppercase()))
        .filter(|(_, upper)| {
            !upper.is_empty() && !SOURCE_CAMERA_RULES.iter().any(|rule| rule.1 == upper)
        })
        .collect();
    let mut counts = vec![0usize; custom.len()];
    for name in upper_names {
        let hit = custom
            .iter()
            .enumerate()
            .filter(|(_, (_, upper))| {
                name.strip_prefix(upper.as_str())
                    .is_some_and(|rest| !rest.starts_with(|c: char| c.is_alphanumeric()))
            })
            .max_by_key(|(_, (_, upper))| upper.len());
        if let Some((index, _)) = hit {
            counts[index] += 1;
        }
    }
    let (index, &count) = counts.iter().enumerate().max_by_key(|(_, count)| **count)?;
    (count > 0).then(|| (custom[index].0, count))
}

/// Operator encoded in the camera id (original spec: the card names the
/// operator — `A_CAM` is camera 1 operated by Ana). Grammar: `C<n>_<NAME>`
/// where NAME is purely alphabetic → capitalized operator ("ANA" → "Ana").
/// Model-suffixed ids (C_CAM) or ungoverned cameras (DRONE, SOUND) say
/// nothing about the operator → None, and the field is left untouched.
pub fn operator_from_camera(camera: &str) -> Option<String> {
    let (head, suffix) = camera.split_once('_')?;
    let digits = head.strip_prefix('C')?;
    if digits.is_empty() || !digits.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    if suffix.is_empty() || !suffix.chars().all(|c| c.is_ascii_alphabetic()) {
        return None;
    }
    let mut chars = suffix.chars();
    let first = chars.next()?.to_ascii_uppercase();
    Some(format!("{first}{}", chars.as_str().to_ascii_lowercase()))
}

pub fn apply_source_identity(config: &Value, detection: &Value) -> Value {
    if detection.get("confidence").and_then(|c| c.as_str()) != Some("high") {
        return config.clone();
    }
    let mut merged = config.clone();
    for key in [
        "preset",
        "media_kind",
        "camera",
        "unit",
        "proxy_profile",
        "roll",
        "make_proxies",
        "pdf",
    ] {
        if let Some(value) = detection.get(key) {
            merged[key] = value.clone();
        }
    }
    // The card also names the operator (A_CAM → Ana): auto-assign it whenever
    // the detected camera carries one; otherwise keep whatever was set.
    if let Some(operator) = detection
        .get("camera")
        .and_then(|c| c.as_str())
        .and_then(operator_from_camera)
    {
        merged["operator"] = json!(operator);
    }
    if let Some(preset_id) = detection.get("preset").and_then(|p| p.as_str()) {
        let preset = preset_by_id(Some(preset_id));
        let tags = preset
            .get("tags")
            .and_then(|t| t.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|v| v.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            })
            .unwrap_or_default();
        merged["tags"] = json!(tags);
    }
    merged
}
