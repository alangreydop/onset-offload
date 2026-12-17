//! Immediate proxy generator. Creates editorial ProRes
//! MOV proxies and/or review H.264 MP4s outside the OCF package via ffmpeg.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::common::safe_token_or_untitled;
use crate::probe::{ffprobe_json_strict, first_stream, probe_timecode, resolve_tool};
use crate::project::{DailiesSpec, ProxyRung};

/// Re-export of the canonical camera-media list; proxies cover every vendor
/// container, not just QuickTime/MP4 (see `common::CAMERA_MEDIA_EXTENSIONS`).
pub use crate::common::CAMERA_MEDIA_EXTENSIONS as MEDIA_EXTENSIONS;
/// `timecode` is the PROXY's start timecode (converted to the proxy rate);
/// `decode` is `hardware` / `software` for clips encoded in this run and empty
/// for `exists`/unreadable ones. Appended last so header-based readers of the
/// previous 12 columns keep working.
const MANIFEST_COLUMNS: [&str; 13] = [
    "profile",
    "roll",
    "camera",
    "source_filename",
    "source_path",
    "proxy_path",
    "timecode",
    "fps",
    "size_bytes",
    "duration_seconds",
    "status",
    "seconds_elapsed",
    "decode",
];

/// First line of a tool error, for a CSV cell.
fn one_line(text: &str) -> String {
    text.lines()
        .find(|l| !l.trim().is_empty())
        .unwrap_or("")
        .trim()
        .to_string()
}

pub struct ProxyRequest {
    pub root: PathBuf,
    pub shootday: String,
    pub camera: String,
    pub roll: String,
    pub source: Option<PathBuf>,
    pub profile: String,
    pub fps: i64,
    pub force: bool,
    pub limit: Option<usize>,
    /// Project layout for the FI dir names (cornerstone 16.G). Defaults to the
    /// neutral seed.
    pub layout: crate::project::LayoutSpec,
    /// Dailies look + proxy ladder. `profile` selects a rung by
    /// `id` from `dailies.ladder` (or `"both"` to render every rung, like the
    /// old hardcoded editorial+review pair).
    pub dailies: crate::project::DailiesSpec,
}

pub struct ProfileResult {
    pub profile: String,
    pub output: PathBuf,
    pub manifest: PathBuf,
    pub count: usize,
    pub ok: usize,
}

pub struct ProxyResult {
    pub source: PathBuf,
    pub files: usize,
    pub results: Vec<ProfileResult>,
}

struct ClipInfo {
    filename: String,
    stem: String,
    source_path: PathBuf,
    timecode: Option<String>,
    fps: Option<f64>,
    duration_seconds: Option<f64>,
}

fn probe_clip(ffprobe: &Path, path: &Path) -> Result<ClipInfo, String> {
    let probe = ffprobe_json_strict(ffprobe, path)?;
    let video = first_stream(&probe, "video").cloned().unwrap_or_default();
    let duration = probe
        .get("format")
        .and_then(|f| f.get("duration"))
        .and_then(|v| v.as_str())
        .and_then(|v| v.parse::<f64>().ok())
        .or_else(|| {
            video
                .get("duration")
                .and_then(|v| v.as_str())
                .and_then(|v| v.parse::<f64>().ok())
        });
    let fps = video
        .get("avg_frame_rate")
        .or_else(|| video.get("r_frame_rate"))
        .and_then(|v| v.as_str())
        .and_then(crate::common::rational_to_float);
    Ok(ClipInfo {
        filename: path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default(),
        stem: path
            .file_stem()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default(),
        source_path: path.to_path_buf(),
        timecode: probe_timecode(&probe),
        fps,
        duration_seconds: duration,
    })
}

/// probe del ClipGroup. Se probea el segmento
/// primario; con spanning, la duracion es la suma de los segmentos y el stem
/// es el id del clip (para un grupo de un archivo es identico al stem del
/// archivo — cero drift con el comportamiento historico).
fn probe_group(ffprobe: &Path, group: &crate::clips::ClipGroup) -> Result<ClipInfo, String> {
    let primary = group
        .essence
        .first()
        .ok_or_else(|| format!("clip sin essence: {}", group.id))?;
    let mut clip = probe_clip(ffprobe, primary)?;
    clip.stem = group.id.clone();
    if group.essence.len() > 1 {
        let mut total = clip.duration_seconds.unwrap_or(0.0);
        for segment in &group.essence[1..] {
            total += probe_clip(ffprobe, segment)?
                .duration_seconds
                .unwrap_or(0.0);
        }
        clip.duration_seconds = Some(total);
    }
    Ok(clip)
}

fn default_source(req: &ProxyRequest) -> PathBuf {
    req.source.clone().unwrap_or_else(|| {
        req.layout
            .production(&req.root, &req.shootday)
            .join(&req.layout.camera_media_dir)
            .join(safe_token_or_untitled(&req.roll))
    })
}

/// `PROXIES_<ID>` for any rung, EXCEPT the two ids inherited from before the
/// ladder existed, which keep their exact historical names
/// (see `proxy_output_dirs_keep_legacy_names`).
fn ladder_folder_name(rung_id: &str) -> String {
    match rung_id {
        "editorial" => "PROXIES_EDITORIAL".to_string(),
        "review" => "DAILIES_REVIEW".to_string(),
        other => format!("PROXIES_{}", other.to_uppercase()),
    }
}

/// `_<id>.<container>` for any rung, except the two legacy ids' historical
/// suffixes (`_proxy`/`_review`, independent of `rung.container`).
fn ladder_suffix(rung: &ProxyRung) -> String {
    match rung.id.as_str() {
        "editorial" => format!("_proxy.{}", rung.container),
        "review" => format!("_review.{}", rung.container),
        other => format!("_{other}.{}", rung.container),
    }
}

fn output_dir(req: &ProxyRequest, rung: &ProxyRung) -> Result<PathBuf, String> {
    Ok(req
        .layout
        .dailies(&req.root, &req.shootday)
        .join(ladder_folder_name(&rung.id))
        .join(safe_token_or_untitled(&req.camera))
        .join(safe_token_or_untitled(&req.roll)))
}

/// Every folder where the proxies of one roll can land, one per ladder rung.
pub fn roll_output_dirs(
    layout: &crate::project::LayoutSpec,
    dailies: &DailiesSpec,
    root: &Path,
    shootday: &str,
    camera: &str,
    roll: &str,
) -> Vec<PathBuf> {
    dailies
        .ladder
        .iter()
        .map(|rung| {
            layout
                .dailies(root, shootday)
                .join(ladder_folder_name(&rung.id))
                .join(safe_token_or_untitled(camera))
                .join(safe_token_or_untitled(roll))
        })
        .collect()
}

fn output_path(base_dir: &Path, clip_stem: &str, rung: &ProxyRung) -> PathBuf {
    let stem = safe_token_or_untitled(clip_stem);
    base_dir.join(format!("{stem}{}", ladder_suffix(rung)))
}

/// Plan every output name before the first encode. Historical names remain
/// byte-for-byte unchanged when their case-folded candidate is unique. A
/// colliding set (same stem, case-only difference, or equal sanitized token)
/// receives deterministic `__NN` discriminators while names that are unique
/// are reserved first, so a discriminator can never steal another clip's
/// historical filename.
fn allocate_output_paths(
    base_dir: &Path,
    groups: &[crate::clips::ClipGroup],
    rung: &ProxyRung,
) -> Vec<PathBuf> {
    let suffix = ladder_suffix(rung);
    let stems: Vec<String> = groups
        .iter()
        .map(|group| safe_token_or_untitled(&group.id))
        .collect();
    let historical: Vec<PathBuf> = groups
        .iter()
        .map(|group| output_path(base_dir, &group.id, rung))
        .collect();
    let folded: Vec<String> = historical
        .iter()
        .map(|path| path.to_string_lossy().to_lowercase())
        .collect();
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    for key in &folded {
        *counts.entry(key).or_default() += 1;
    }

    let mut planned = vec![PathBuf::new(); groups.len()];
    let mut taken = BTreeSet::new();
    let mut colliding = Vec::new();
    for (index, key) in folded.iter().enumerate() {
        if counts.get(key.as_str()) == Some(&1) {
            planned[index] = historical[index].clone();
            taken.insert(key.clone());
        } else {
            colliding.push(index);
        }
    }

    // group_clips is already sorted, but make this helper deterministic even
    // for callers/tests that supply another discovery order. The exact path
    // is a tie-breaker after its case-folded portable form.
    colliding.sort_by_key(|&index| {
        let source = groups[index]
            .essence
            .first()
            .map(|path| path.to_string_lossy().replace('\\', "/"))
            .unwrap_or_default();
        (source.to_lowercase(), source, groups[index].id.clone())
    });

    for index in colliding {
        for ordinal in 1usize.. {
            let candidate = base_dir.join(format!("{}__{ordinal:02}{suffix}", stems[index]));
            let key = candidate.to_string_lossy().to_lowercase();
            if taken.insert(key) {
                planned[index] = candidate;
                break;
            }
        }
    }
    planned
}

/// Escape a value for embedding inside an ffmpeg filtergraph option already
/// wrapped in single quotes (this is ffmpeg's own filter-argument escaping,
/// unrelated to shell quoting — `ffmpeg_argv` returns argv elements, never a
/// shell string). A literal single quote closes the quote, escapes itself,
/// and reopens the quote (ffmpeg's own convention); `:` and `\` get a
/// backslash because the filter's own `option=value` parser splits on `:`
/// even inside a quoted value.
fn escape_ffmpeg_value(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            ':' => out.push_str("\\:"),
            '\'' => out.push_str("'\\''"),
            other => out.push(other),
        }
    }
    out
}

/// Fixed ffmpeg codec/container args for a ladder rung's `codec` id. Keyed by
/// name (not stored per-rung) so a preset's exact flags can change without
/// touching every project's saved ladder. `prores_proxy` (profile 0) is a
/// addition alongside the plan's named `prores_lt`/`prores_hq` (1|3)
/// — today's editorial default is profile 0 and the plan's own codec list
/// has no id for it.
fn codec_args(codec: &str) -> Vec<String> {
    let parts: &[&str] = match codec {
        "prores_proxy" => &[
            "-c:v",
            "prores_ks",
            "-profile:v",
            "0",
            "-vendor",
            "apl0",
            "-pix_fmt",
            "yuv422p10le",
            "-c:a",
            "pcm_s16le",
            "-ar",
            "48000",
        ],
        "prores_lt" => &[
            "-c:v",
            "prores_ks",
            "-profile:v",
            "1",
            "-vendor",
            "apl0",
            "-pix_fmt",
            "yuv422p10le",
            "-c:a",
            "pcm_s16le",
            "-ar",
            "48000",
        ],
        "prores_hq" => &[
            "-c:v",
            "prores_ks",
            "-profile:v",
            "3",
            "-vendor",
            "apl0",
            "-pix_fmt",
            "yuv422p10le",
            "-c:a",
            "pcm_s16le",
            "-ar",
            "48000",
        ],
        "dnxhr" => &[
            "-c:v",
            "dnxhd",
            "-profile:v",
            "dnxhr_sq",
            "-pix_fmt",
            "yuv422p",
            "-c:a",
            "pcm_s16le",
            "-ar",
            "48000",
        ],
        "h265" => &[
            "-c:v",
            "libx265",
            "-preset",
            "fast",
            "-crf",
            "20",
            "-pix_fmt",
            "yuv420p",
            "-c:a",
            "aac",
            "-b:a",
            "192k",
            "-movflags",
            "+faststart",
        ],
        _ => &[
            // "h264" and any unknown codec fall back to the historical review
            // preset — matches today's behavior (the old `else` branch had no
            // third case) rather than silently emitting an empty command.
            "-c:v",
            "libx264",
            "-preset",
            "fast",
            "-crf",
            "20",
            "-pix_fmt",
            "yuv420p",
            "-c:a",
            "aac",
            "-b:a",
            "192k",
            "-movflags",
            "+faststart",
        ],
    };
    parts.iter().map(|s| s.to_string()).collect()
}

/// Pure: the `-vf <chain> <codec args>` portion of the ffmpeg command for one
/// rung. Chain order is `lut3d` -> `scale` -> `drawtext` TC ->
/// `drawtext` clipname (burn-ins after scale so text isn't rescaled).
/// Doesn't include `-i`/`-map`/`-r`/metadata/`-y`/`-n`/the output path — those
/// stay in `ffmpeg_cmd`, unchanged from before this phase, which is also why
/// `dailies_spec_default_preserves_current_behavior` can compare this
/// function's output literally against yesterday's hardcoded blocks.
/// `output` is accepted (matching the plan's named signature) but unused by
/// this preset-only implementation; `fps` is an addition the plan's
/// signature omitted but `rate=` (drawtext's timecode option) requires.
fn ffmpeg_argv(
    rung: &ProxyRung,
    dailies: &DailiesSpec,
    input: &Path,
    _output: &Path,
    start_tc: Option<&str>,
    fps: i64,
) -> Vec<String> {
    let mut vf_parts: Vec<String> = Vec::new();
    if let Some(lut) = &dailies.lut {
        vf_parts.push(format!("lut3d='{}'", escape_ffmpeg_value(lut)));
    }
    if let Some(scale) = &rung.scale {
        vf_parts.push(format!("scale={scale}:flags=lanczos,setsar=1"));
    }
    if dailies.burn_timecode {
        if let Some(tc) = start_tc {
            vf_parts.push(format!(
                "drawtext=timecode='{}':rate={fps}:fontcolor=white:box=1:boxcolor=black@0.5:x=10:y=h-th-10",
                escape_ffmpeg_value(tc)
            ));
        }
    }
    if dailies.burn_clipname {
        let stem = input
            .file_stem()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_default();
        vf_parts.push(format!(
            "drawtext=text='{}':fontcolor=white:box=1:boxcolor=black@0.5:x=10:y=10",
            escape_ffmpeg_value(&stem)
        ));
    }
    let mut argv = Vec::new();
    if !vf_parts.is_empty() {
        argv.push("-vf".to_string());
        argv.push(vf_parts.join(","));
    }
    argv.extend(codec_args(&rung.codec));
    argv
}

/// Pure: the source timecode re-expressed at the proxy's frame rate, keeping
/// HH:MM:SS and scaling only the frame field (`ff_out = ff_src × out / src`).
/// ffmpeg's `-timecode` reads the frames at the OUTPUT rate, so a 100 fps
/// source's `16:27:03:44` passed verbatim to a 25 fps proxy would land at
/// `16:27:04:19`. The source rate is rounded to its nominal timebase (29.97 →
/// 30). Tolerates ffprobe's trailing commas/spaces; `None` when the text is not
/// a valid timecode (then no `-timecode` is written at all).
fn convert_timecode(tc: &str, src_fps: Option<f64>, out_fps: i64) -> Option<String> {
    let clean = tc.trim().trim_end_matches([',', ';', ' ']).trim();
    let fields: Vec<&str> = clean.split([':', ';']).collect();
    let [hh, mm, ss, ff] = fields.as_slice() else {
        return None;
    };
    let parse = |s: &str| (s.len() == 2).then(|| s.parse::<i64>().ok()).flatten();
    let (hh, mm, ss, ff) = (parse(hh)?, parse(mm)?, parse(ss)?, parse(ff)?);
    if hh > 23 || mm > 59 || ss > 59 {
        return None;
    }
    let src_base = src_fps.map(|f| f.round() as i64).filter(|&b| b > 0);
    let frames = match src_base {
        Some(base) if base != out_fps && out_fps > 0 => (ff * out_fps / base).min(out_fps - 1),
        _ => ff,
    };
    Some(format!("{hh:02}:{mm:02}:{ss:02}:{frames:02}"))
}

/// Pure: does `ffmpeg -hwaccels` list VideoToolbox?
fn videotoolbox_listed(listing: &str) -> bool {
    listing.lines().any(|line| line.trim() == "videotoolbox")
}

/// Hardware decode is available for this ffmpeg binary (macOS VideoToolbox).
/// Asked once per binary and cached: `-hwaccels` is cheap but proxies run per
/// clip. Off-macOS always false (no `-hwaccel` flag is ever written there).
fn videotoolbox_available(ffmpeg: &Path) -> bool {
    if !cfg!(target_os = "macos") {
        return false;
    }
    static CACHE: std::sync::OnceLock<std::sync::Mutex<BTreeMap<PathBuf, bool>>> =
        std::sync::OnceLock::new();
    let cache = CACHE.get_or_init(Default::default);
    if let Some(known) = cache.lock().ok().and_then(|c| c.get(ffmpeg).copied()) {
        return known;
    }
    let listed = Command::new(ffmpeg)
        .args(["-hide_banner", "-hwaccels"])
        .output()
        .map(|out| videotoolbox_listed(&String::from_utf8_lossy(&out.stdout)))
        .unwrap_or(false);
    if let Ok(mut c) = cache.lock() {
        c.insert(ffmpeg.to_path_buf(), listed);
    }
    listed
}

fn ffmpeg_cmd(
    ffmpeg: &Path,
    clip: &ClipInfo,
    concat_list: Option<&Path>,
    req: &ProxyRequest,
    rung: &ProxyRung,
    proxy_path: &Path,
    hardware_decode: bool,
) -> Command {
    let mut cmd = Command::new(ffmpeg);
    cmd.args([
        "-hide_banner",
        "-loglevel",
        "error",
        if req.force { "-y" } else { "-n" },
    ]);
    // Input option: must precede its `-i`. Decode only — the encoder and every
    // other argument stay exactly as the preset pins them.
    if hardware_decode {
        cmd.args(["-hwaccel", "videotoolbox"]);
    }
    let proxy_tc = clip
        .timecode
        .as_deref()
        .and_then(|tc| convert_timecode(tc, clip.fps, req.fps));
    match concat_list {
        // Spanning: los segmentos entran como UNA entrada via el demuxer
        // concat (mismos parametros de codec entre segmentos de camara).
        Some(list) => {
            cmd.args(["-f", "concat", "-safe", "0", "-i"]);
            cmd.arg(list);
        }
        None => {
            cmd.arg("-i");
            cmd.arg(&clip.source_path);
        }
    }
    cmd.args(["-map", "0:v:0", "-map", "0:a?"]);
    cmd.args(ffmpeg_argv(
        rung,
        &req.dailies,
        &clip.source_path,
        proxy_path,
        proxy_tc.as_deref(),
        req.fps,
    ));
    cmd.args(["-r", &req.fps.to_string()]);
    let clip_alias = format!(
        "{}__{}",
        safe_token_or_untitled(&req.roll),
        safe_token_or_untitled(&clip.stem)
    );
    cmd.args(["-metadata", &format!("title={clip_alias}")]);
    cmd.args(["-metadata", &format!("reel_name={}", req.roll)]);
    cmd.args(["-metadata", &format!("camera_roll={}", req.roll)]);
    if let Some(tc) = &proxy_tc {
        cmd.args(["-timecode", tc]);
    }
    cmd.arg(proxy_path);
    cmd
}

fn generate_profile(
    req: &ProxyRequest,
    ffprobe: &Path,
    ffmpeg: &Path,
    rung: &ProxyRung,
    groups: &[crate::clips::ClipGroup],
) -> Result<ProfileResult, String> {
    let out_dir = output_dir(req, rung)?;
    std::fs::create_dir_all(&out_dir).map_err(|e| e.to_string())?;
    let output_paths = allocate_output_paths(&out_dir, groups, rung);
    let mut writer_rows: Vec<Vec<String>> = Vec::new();
    let mut ok = 0;
    let hardware = videotoolbox_available(ffmpeg);
    for (group, proxy_path) in groups.iter().zip(output_paths) {
        // R7 (SDD_SUBIDAS_PROXIES_JORNADAS): a clip that cannot be read (an
        // interrupted recording with no `moov` atom, 2026-09-21) is recorded
        // as an error and the rest of the roll still gets its proxies.
        let clip = match probe_group(ffprobe, group) {
            Ok(clip) => clip,
            Err(err) => {
                let source = group.essence.first().cloned().unwrap_or_default();
                writer_rows.push(vec![
                    rung.id.clone(),
                    req.roll.clone(),
                    req.camera.clone(),
                    source
                        .file_name()
                        .map(|n| n.to_string_lossy().to_string())
                        .unwrap_or_else(|| group.id.clone()),
                    source.to_string_lossy().to_string(),
                    proxy_path.to_string_lossy().to_string(),
                    String::new(),
                    String::new(),
                    "0".to_string(),
                    String::new(),
                    format!("error: {}", one_line(&err)),
                    "0.000".to_string(),
                    String::new(),
                ]);
                continue;
            }
        };
        let mut decode = String::new();
        let (status, elapsed) = if proxy_path.exists() && !req.force {
            ("exists".to_string(), 0.0)
        } else {
            // Lista del demuxer concat, solo para clips con spanning. Vive
            // junto al proxy mientras corre ffmpeg y se borra al terminar.
            let concat_list = if group.essence.len() > 1 {
                let list_path = out_dir.join(format!(
                    "{}_segments.txt",
                    safe_token_or_untitled(&clip.stem)
                ));
                let body: String = group
                    .essence
                    .iter()
                    .map(|segment| {
                        format!(
                            "file '{}'\n",
                            segment.to_string_lossy().replace('\'', "'\\''")
                        )
                    })
                    .collect();
                std::fs::write(&list_path, body).map_err(|e| e.to_string())?;
                Some(list_path)
            } else {
                None
            };
            let started = std::time::Instant::now();
            // presupuesto largo — un encode real de un clip
            // entero tarda minutos, pero un ffmpeg colgado con un archivo
            // patológico se mata en vez de bloquear la cola para siempre.
            let run = |hw: bool| {
                crate::probe::run_checked_timeout(
                    &mut ffmpeg_cmd(
                        ffmpeg,
                        &clip,
                        concat_list.as_deref(),
                        req,
                        rung,
                        &proxy_path,
                        hw,
                    ),
                    crate::probe::TOOL_TIMEOUT_LONG,
                )
            };
            // R6: hardware decode first (8x on a 100 fps HEVC clip, measured
            // 2026-09-21); if VideoToolbox rejects this clip, drop its partial
            // output and redo it in software — the manifest says which.
            let mut result = if hardware {
                run(true)
            } else {
                Err(String::new())
            };
            if hardware && result.is_ok() {
                decode = "hardware".to_string();
            } else {
                if hardware {
                    let _ = std::fs::remove_file(&proxy_path);
                }
                result = run(false);
                decode = "software".to_string();
            }
            if let Some(list) = &concat_list {
                let _ = std::fs::remove_file(list);
            }
            match result {
                Ok(_) => ("ok".to_string(), started.elapsed().as_secs_f64()),
                Err(err) => {
                    // A failed encode must not leave a partial behind: the next
                    // run would take it as "exists" and never redo it.
                    let _ = std::fs::remove_file(&proxy_path);
                    (
                        format!("error: {}", one_line(&err)),
                        started.elapsed().as_secs_f64(),
                    )
                }
            }
        };
        if status == "ok" || status == "exists" {
            ok += 1;
        }
        let size = std::fs::metadata(&proxy_path).map(|m| m.len()).unwrap_or(0);
        writer_rows.push(vec![
            rung.id.clone(),
            req.roll.clone(),
            req.camera.clone(),
            clip.filename.clone(),
            clip.source_path.to_string_lossy().to_string(),
            proxy_path.to_string_lossy().to_string(),
            clip.timecode
                .as_deref()
                .and_then(|tc| convert_timecode(tc, clip.fps, req.fps))
                .unwrap_or_default(),
            clip.fps.map(|v| v.to_string()).unwrap_or_default(),
            size.to_string(),
            clip.duration_seconds
                .map(|v| v.to_string())
                .unwrap_or_default(),
            status,
            format!("{elapsed:.3}"),
            decode,
        ]);
    }
    let manifest = out_dir.join(format!(
        "{}_{}_manifest.csv",
        safe_token_or_untitled(&req.roll),
        rung.id
    ));
    let mut writer = csv::Writer::from_path(&manifest).map_err(|e| e.to_string())?;
    writer
        .write_record(MANIFEST_COLUMNS)
        .map_err(|e| e.to_string())?;
    for row in &writer_rows {
        writer.write_record(row).map_err(|e| e.to_string())?;
    }
    writer.flush().map_err(|e| e.to_string())?;
    Ok(ProfileResult {
        profile: rung.id.clone(),
        output: out_dir,
        manifest,
        count: writer_rows.len(),
        ok,
    })
}

pub fn build_proxies(req: &ProxyRequest) -> Result<ProxyResult, String> {
    for (field, value) in [
        ("--shootday", req.shootday.clone()),
        ("--camera", safe_token_or_untitled(&req.camera)),
        ("--roll", safe_token_or_untitled(&req.roll)),
    ] {
        crate::common::check_folder_name(field, &value)?;
    }
    let source = default_source(req);
    if !source.is_dir() {
        return Err(crate::strings::trf(
            "engine.source_missing",
            &[("path", &source.display().to_string())],
        ));
    }
    let ffprobe = resolve_tool("ffprobe")
        .ok_or_else(|| crate::strings::trf("engine.tool_missing", &[("tool", "ffprobe")]))?;
    let ffmpeg = resolve_tool("ffmpeg")
        .ok_or_else(|| crate::strings::trf("engine.tool_missing", &[("tool", "ffmpeg")]))?;
    // el proxy itera ClipGroups — misma vista de
    // agrupacion unica que report/sync/verify (clips::group_clips).
    let mut groups = crate::clips::group_clips(&source);
    if let Some(limit) = req.limit {
        groups.truncate(limit);
    }
    if groups.is_empty() {
        return Err(crate::strings::trf(
            "engine.no_clips",
            &[("path", &source.display().to_string())],
        ));
    }
    // `profile` names a rung id from the project's ladder — `"both"` (the old
    // hardcoded editorial+review pair) now means "every rung in the ladder".
    let rungs: Vec<&ProxyRung> = if req.profile == "both" {
        req.dailies.ladder.iter().collect()
    } else {
        let rung = req
            .dailies
            .ladder
            .iter()
            .find(|r| r.id == req.profile)
            .ok_or_else(|| {
                crate::strings::trf("engine.profile_invalid", &[("profile", &req.profile)])
            })?;
        vec![rung]
    };
    let mut results = Vec::new();
    for rung in rungs {
        results.push(generate_profile(req, &ffprobe, &ffmpeg, rung, &groups)?);
    }
    Ok(ProxyResult {
        source,
        files: groups.len(),
        results,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project::{DailiesSpec, ProxyRung};

    fn editorial_rung() -> ProxyRung {
        ProxyRung {
            id: "editorial".to_string(),
            codec: "prores_proxy".to_string(),
            scale: Some("1920:-2".to_string()),
            container: "mov".to_string(),
        }
    }

    fn review_rung() -> ProxyRung {
        ProxyRung {
            id: "review".to_string(),
            codec: "h264".to_string(),
            scale: Some("1920:-2".to_string()),
            container: "mp4".to_string(),
        }
    }

    // --- timecode conversion (SDD_SUBIDAS_PROXIES_JORNADAS R5) --------------
    // A 100 fps DJI Action 5 clip starting at 16:27:03:44 must give a 25 fps
    // proxy starting at 16:27:03:11. Passed through verbatim, ffmpeg reads
    // frame 44 at 25 fps as +1 s 19 f → 16:27:04:19 (≈0,8 s off).

    #[test]
    fn timecode_converts_frames_to_the_proxy_rate() {
        let cases = [
            ("16:27:03:44", 100.0, "16:27:03:11"),
            ("15:49:09:18", 100.0, "15:49:09:04"),
            ("10:00:00:24", 25.0, "10:00:00:24"),
            ("01:00:00:29", 30.0, "01:00:00:24"),
            ("12:00:00:49", 50.0, "12:00:00:24"),
            ("01:00:00;29", 29.97, "01:00:00:24"),
        ];
        for (src, fps, expected) in cases {
            assert_eq!(
                convert_timecode(src, Some(fps), 25).as_deref(),
                Some(expected),
                "{src} @ {fps}"
            );
        }
    }

    #[test]
    fn timecode_tolerates_ffprobe_punctuation_and_rejects_garbage() {
        assert_eq!(
            convert_timecode("16:07:36:42, ", Some(100.0), 25).as_deref(),
            Some("16:07:36:10")
        );
        assert_eq!(convert_timecode("not a timecode", Some(25.0), 25), None);
        assert_eq!(convert_timecode("25:00:00:00", Some(25.0), 25), None);
    }

    #[test]
    fn timecode_without_source_rate_is_kept_as_is() {
        assert_eq!(
            convert_timecode("01:02:03:04", None, 25).as_deref(),
            Some("01:02:03:04")
        );
    }

    // --- hardware decode (R6) ------------------------------------------------

    #[test]
    fn hwaccel_is_detected_only_when_ffmpeg_lists_videotoolbox() {
        assert!(videotoolbox_listed(
            "Hardware acceleration methods:\nvideotoolbox\n"
        ));
        assert!(!videotoolbox_listed("Hardware acceleration methods:\n\n"));
        assert!(!videotoolbox_listed(
            "Hardware acceleration methods:\ncuda\nvaapi\n"
        ));
    }

    fn sample_clip() -> ClipInfo {
        ClipInfo {
            filename: "DJI_0001.MP4".to_string(),
            stem: "DJI_0001".to_string(),
            source_path: PathBuf::from("/card/DJI_0001.MP4"),
            timecode: Some("16:27:03:44".to_string()),
            fps: Some(100.0),
            duration_seconds: Some(10.0),
        }
    }

    fn sample_request() -> ProxyRequest {
        ProxyRequest {
            root: PathBuf::from("/dest"),
            shootday: "20260917_EP101_Day01_MU".to_string(),
            camera: "DJI_ACTION_5".to_string(),
            roll: "DJI_ACTION_5".to_string(),
            source: None,
            profile: "review".to_string(),
            fps: 25,
            force: true,
            limit: None,
            layout: crate::project::LayoutSpec::default(),
            dailies: DailiesSpec::default(),
        }
    }

    fn argv_of(cmd: &Command) -> Vec<String> {
        cmd.get_args()
            .map(|a| a.to_string_lossy().to_string())
            .collect()
    }

    #[test]
    fn ffmpeg_cmd_puts_hwaccel_before_the_input_only_when_asked() {
        let clip = sample_clip();
        let req = sample_request();
        let out = Path::new("/out/DJI_0001_review.mp4");
        let hw = argv_of(&ffmpeg_cmd(
            Path::new("ffmpeg"),
            &clip,
            None,
            &req,
            &review_rung(),
            out,
            true,
        ));
        let i = hw.iter().position(|a| a == "-i").unwrap();
        let h = hw
            .iter()
            .position(|a| a == "-hwaccel")
            .expect("-hwaccel present");
        assert!(h < i && hw[h + 1] == "videotoolbox");
        let sw = argv_of(&ffmpeg_cmd(
            Path::new("ffmpeg"),
            &clip,
            None,
            &req,
            &review_rung(),
            out,
            false,
        ));
        assert!(!sw.iter().any(|a| a == "-hwaccel"));
    }

    #[test]
    fn ffmpeg_cmd_writes_the_converted_timecode() {
        let clip = sample_clip();
        let req = sample_request();
        let argv = argv_of(&ffmpeg_cmd(
            Path::new("ffmpeg"),
            &clip,
            None,
            &req,
            &review_rung(),
            Path::new("/out/DJI_0001_review.mp4"),
            false,
        ));
        let t = argv.iter().position(|a| a == "-timecode").unwrap();
        assert_eq!(argv[t + 1], "16:27:03:11");
    }

    /// The default ladder's rungs, run through `ffmpeg_argv` with a no-op
    /// `DailiesSpec` (no LUT, no burn-ins — today's behavior), must produce
    /// EXACTLY the argv `ffmpeg_cmd` builds today for "editorial"/"review".
    /// This is the no-drift pin: any change to a
    /// codec preset/profile/vendor/pix_fmt/audio setting fails here first.
    #[test]
    fn dailies_spec_default_preserves_current_behavior() {
        let dailies = DailiesSpec::default();
        let input = Path::new("/card/CLIP_0001.MXF");
        let output = Path::new("/out/CLIP_0001_proxy.mov");

        let editorial_argv = ffmpeg_argv(&editorial_rung(), &dailies, input, output, None, 25);
        assert_eq!(
            editorial_argv,
            vec![
                "-vf",
                "scale=1920:-2:flags=lanczos,setsar=1",
                "-c:v",
                "prores_ks",
                "-profile:v",
                "0",
                "-vendor",
                "apl0",
                "-pix_fmt",
                "yuv422p10le",
                "-c:a",
                "pcm_s16le",
                "-ar",
                "48000",
            ]
        );

        let review_argv = ffmpeg_argv(&review_rung(), &dailies, input, output, None, 25);
        assert_eq!(
            review_argv,
            vec![
                "-vf",
                "scale=1920:-2:flags=lanczos,setsar=1",
                "-c:v",
                "libx264",
                "-preset",
                "fast",
                "-crf",
                "20",
                "-pix_fmt",
                "yuv420p",
                "-c:a",
                "aac",
                "-b:a",
                "192k",
                "-movflags",
                "+faststart",
            ]
        );
    }

    /// LUT + both burn-ins + scale, all at once, with fixtures chosen to
    /// exercise ffmpeg filtergraph escaping: a LUT path with a space and an
    /// accented character, and a clip whose stem needs no escaping itself
    /// (the `:` case is covered by the timecode value, which always needs
    /// escaping for the colons framerate separators demand).
    #[test]
    fn ffmpeg_argv_builds_lut_scale_and_burnins() {
        let dailies = DailiesSpec {
            lut: Some("/looks/Día 1 Look.cube".to_string()),
            burn_timecode: true,
            burn_clipname: true,
            ladder: vec![],
        };
        let rung = ProxyRung {
            id: "editorial".to_string(),
            codec: "prores_lt".to_string(),
            scale: Some("1920:-2".to_string()),
            container: "mov".to_string(),
        };
        let input = Path::new("/card/CLIP_0099.MXF");
        let output = Path::new("/out/CLIP_0099_proxy.mov");

        let argv = ffmpeg_argv(&rung, &dailies, input, output, Some("01:00:00:00"), 25);

        assert_eq!(argv[0], "-vf");
        assert_eq!(
            argv[1],
            "lut3d='/looks/Día 1 Look.cube',\
             scale=1920:-2:flags=lanczos,setsar=1,\
             drawtext=timecode='01\\:00\\:00\\:00':rate=25:fontcolor=white:box=1:boxcolor=black@0.5:x=10:y=h-th-10,\
             drawtext=text='CLIP_0099':fontcolor=white:box=1:boxcolor=black@0.5:x=10:y=10"
        );
        assert_eq!(
            &argv[2..],
            [
                "-c:v",
                "prores_ks",
                "-profile:v",
                "1",
                "-vendor",
                "apl0",
                "-pix_fmt",
                "yuv422p10le",
                "-c:a",
                "pcm_s16le",
                "-ar",
                "48000",
            ]
        );
    }

    /// A LUT path containing a literal single quote must not break out of
    /// the `lut3d='...'` quoting.
    #[test]
    fn ffmpeg_argv_escapes_a_literal_single_quote_in_the_lut_path() {
        let dailies = DailiesSpec {
            lut: Some("/looks/DIT's Look.cube".to_string()),
            burn_timecode: false,
            burn_clipname: false,
            ladder: vec![],
        };
        let argv = ffmpeg_argv(
            &editorial_rung(),
            &dailies,
            Path::new("/card/a.mxf"),
            Path::new("/out/a.mov"),
            None,
            25,
        );
        assert_eq!(
            argv[1],
            "lut3d='/looks/DIT'\\''s Look.cube',scale=1920:-2:flags=lanczos,setsar=1"
        );
    }

    /// Custom ladder ids get `PROXIES_<ID>` / `_<id>.<container>`; the two
    /// legacy ids keep their EXACT historical folder/suffix names
    /// (`PROXIES_EDITORIAL`/`DAILIES_REVIEW`, not `PROXIES_REVIEW`).
    #[test]
    fn proxy_output_dirs_keep_legacy_names() {
        let req = ProxyRequest {
            root: PathBuf::from("/root"),
            shootday: "20260705_EP101_Day01_MU".to_string(),
            camera: "B_CAM".to_string(),
            roll: "B_CAM_A001".to_string(),
            source: None,
            profile: "editorial".to_string(),
            fps: 25,
            force: false,
            limit: None,
            layout: crate::project::LayoutSpec::default(),
            dailies: DailiesSpec::default(),
        };

        // Aserciones por COMPONENTE de ruta, no por substring con "/" — en
        // Windows el separador es "\\" y el substring nunca aparece (primer
        // run real del CI windows tras 428fb3a, 2026-07-08).
        let has_component =
            |dir: &std::path::Path, name: &str| dir.components().any(|c| c.as_os_str() == name);
        let editorial_dir = output_dir(&req, &editorial_rung()).unwrap();
        assert!(has_component(&editorial_dir, "PROXIES_EDITORIAL"));

        let review_dir = output_dir(&req, &review_rung()).unwrap();
        assert!(has_component(&review_dir, "DAILIES_REVIEW"));

        let custom = ProxyRung {
            id: "archival".to_string(),
            codec: "dnxhr".to_string(),
            scale: None,
            container: "mxf".to_string(),
        };
        let custom_dir = output_dir(&req, &custom).unwrap();
        assert!(has_component(&custom_dir, "PROXIES_ARCHIVAL"));

        let clip = ClipInfo {
            filename: "a.mxf".to_string(),
            stem: "a".to_string(),
            source_path: PathBuf::from("/card/a.mxf"),
            timecode: None,
            fps: None,
            duration_seconds: None,
        };
        assert_eq!(
            output_path(&custom_dir, &clip.stem, &custom)
                .file_name()
                .unwrap()
                .to_string_lossy(),
            "a_archival.mxf"
        );
    }

    fn clip_group(id: &str, source: &str) -> crate::clips::ClipGroup {
        crate::clips::ClipGroup {
            id: id.to_string(),
            essence: vec![PathBuf::from(source)],
            sidecars: Vec::new(),
            missing_sidecars: Vec::new(),
        }
    }

    #[test]
    fn output_allocation_is_deterministic_and_case_insensitive_collision_safe() {
        let base = Path::new("/out");
        let rung = review_rung();
        let groups = vec![
            clip_group("UNIQUE", "/card/unique.mov"),
            clip_group("Clip", "/card/a/Clip.mov"),
            clip_group("clip", "/card/b/clip.mov"),
            clip_group("A:B", "/card/c/A:B.mov"),
            clip_group("A?B", "/card/d/A?B.mov"),
            // A unique stem that resembles a discriminator still keeps the
            // exact historical safe-token spelling.
            clip_group("A_B_01", "/card/e/A_B_01.mov"),
        ];

        let paths = allocate_output_paths(base, &groups, &rung);
        let folded: std::collections::BTreeSet<String> = paths
            .iter()
            .map(|path| path.to_string_lossy().to_lowercase())
            .collect();
        assert_eq!(folded.len(), paths.len(), "planned paths: {paths:?}");
        assert_eq!(
            paths[0].file_name().unwrap().to_string_lossy(),
            "UNIQUE_review.mp4",
            "a unique clip keeps its historical filename"
        );
        assert_eq!(
            paths[5].file_name().unwrap().to_string_lossy(),
            "A_B_01_review.mp4",
            "unique historical candidates remain unchanged"
        );

        let mut reversed = groups.clone();
        reversed.reverse();
        let reversed_paths = allocate_output_paths(base, &reversed, &rung);
        let by_source = |items: &[crate::clips::ClipGroup], outputs: &[PathBuf]| {
            items
                .iter()
                .zip(outputs)
                .map(|(group, output)| {
                    (
                        group.essence[0].clone(),
                        output.file_name().unwrap().to_os_string(),
                    )
                })
                .collect::<std::collections::BTreeMap<_, _>>()
        };
        assert_eq!(
            by_source(&groups, &paths),
            by_source(&reversed, &reversed_paths),
            "allocation must not depend on discovery order"
        );
    }
}
