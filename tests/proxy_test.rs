//! dailies look (LUT + burn-ins) integration,
//! ffmpeg-gated.
use std::fs;
use std::path::Path;
use std::process::Command;

use onset_offload::project::{DailiesSpec, LayoutSpec, ProxyRung};
use onset_offload::proxy::{build_proxies, ProxyRequest};

fn have(tool: &str) -> bool {
    Command::new(tool)
        .arg("-version")
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

/// Some ffmpeg builds omit `drawtext` (needs `--enable-libfreetype` at
/// compile time) — this local build does. Gate the burn-in half of the
/// drill separately from plain `have("ffmpeg")` so the test degrades to
/// "LUT only" here instead of failing on an environment limitation, while
/// still exercising the real thing wherever `drawtext` IS compiled in
///.
fn has_filter(name: &str) -> bool {
    Command::new("ffmpeg")
        .args(["-hide_banner", "-filters"])
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).contains(name))
        .unwrap_or(false)
}

fn run(cmd: &mut Command) -> String {
    let output = cmd.output().expect("spawn failed");
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(output.status.success(), "{:?}\n{text}", cmd);
    text
}

fn make_video_card(card_dir: &Path) {
    fs::create_dir_all(card_dir).unwrap();
    run(Command::new("ffmpeg").args([
        "-hide_banner",
        "-loglevel",
        "error",
        "-y",
        "-f",
        "lavfi",
        "-i",
        "testsrc=size=320x180:rate=25:duration=1",
        "-f",
        "lavfi",
        "-i",
        "sine=frequency=1000:duration=1",
        "-c:v",
        "libx264",
        "-pix_fmt",
        "yuv420p",
        "-c:a",
        "aac",
        "-timecode",
        "01:00:00:00",
        card_dir.join("B_CAM_0001.mp4").to_str().unwrap(),
    ]));
}

/// A minimal identity 3D LUT (size 2, corners of the RGB cube map to
/// themselves) — enough to exercise the `lut3d` filter without altering the
/// image, per the plan's own acceptance drill ("LUT identidad").
fn write_identity_cube(path: &Path) {
    let cube = "LUT_3D_SIZE 2\n\
                0.0 0.0 0.0\n\
                1.0 0.0 0.0\n\
                0.0 1.0 0.0\n\
                1.0 1.0 0.0\n\
                0.0 0.0 1.0\n\
                1.0 0.0 1.0\n\
                0.0 1.0 1.0\n\
                1.0 1.0 1.0\n";
    fs::write(path, cube).unwrap();
}

/// Segmento sintético de 1s sin audio (los segmentos de spanning comparten
/// parámetros de códec, como en una cámara real).
fn make_segment(path: &Path) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    run(Command::new("ffmpeg")
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "testsrc=size=320x180:rate=25:duration=1",
            "-c:v",
            "libx264",
            "-pix_fmt",
            "yuv420p",
            "-f",
            "mp4",
        ])
        .arg(path));
}

/// Cierre de deuda el proxy itera ClipGroups — un clip con
/// spanning (carpeta .RDC con dos segmentos) produce UN solo proxy que
/// cubre ambos segmentos (concat), no un proxy por segmento. (Los .R3D del
/// fixture son MP4 reales, igual que en report_clips_test.rs: a la
/// agrupación solo le importa la estructura y ffmpeg necesita poder
/// decodificar.)
#[test]
fn proxy_concats_spanning_segments_into_one_output() {
    if !have("ffmpeg") || !have("ffprobe") {
        eprintln!("skipping: ffmpeg/ffprobe required for the proxy fixture");
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let card = tmp.path().join("card");
    let rdc = card.join("A001_C001_0101A7.RDC");
    make_segment(&rdc.join("A001_C001_0101A7_001.R3D"));
    make_segment(&rdc.join("A001_C001_0101A7_002.R3D"));

    let req = ProxyRequest {
        root: tmp.path().join("primary"),
        shootday: "20260705_EP101_Day01_MU".to_string(),
        camera: "R1_RED".to_string(),
        roll: "R1_RED_A001".to_string(),
        source: Some(card),
        profile: "review".to_string(),
        fps: 25,
        force: true,
        limit: None,
        layout: LayoutSpec::default(),
        dailies: DailiesSpec {
            lut: None,
            burn_timecode: false,
            burn_clipname: false,
            ladder: vec![ProxyRung {
                id: "review".to_string(),
                codec: "h264".to_string(),
                scale: Some("640:-2".to_string()),
                container: "mp4".to_string(),
            }],
        },
    };

    let result = build_proxies(&req).unwrap();
    assert_eq!(result.files, 1, "un clip agrupado, no dos sueltos");
    let profile_result = &result.results[0];
    assert_eq!(profile_result.count, 1, "una fila de manifest por clip");
    assert_eq!(profile_result.ok, 1);

    let outputs: Vec<_> = fs::read_dir(&profile_result.output)
        .unwrap()
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("mp4"))
        .collect();
    assert_eq!(outputs.len(), 1, "un solo proxy: {outputs:?}");

    // La duración debe cubrir AMBOS segmentos (~2s), no solo el primero.
    let dur = run(Command::new("ffprobe").args([
        "-v",
        "error",
        "-show_entries",
        "format=duration",
        "-of",
        "csv=p=0",
        outputs[0].to_str().unwrap(),
    ]));
    let dur: f64 = dur.trim().parse().unwrap();
    assert!(dur > 1.5, "el proxy debe concatenar los segmentos: {dur}s");
}

/// LUT identidad + burn-in de timecode ('s named
/// ffmpeg-gated RED test): the resulting proxy must exist, be a valid,
/// probeable video, and use the codec its rung asked for — proof the new
/// `-vf lut3d=...,scale=...,drawtext=timecode=...` chain is accepted by a
/// real ffmpeg, not just internally self-consistent.
#[test]
fn proxy_with_lut_and_tc_burnin_produces_playable_output() {
    if !have("ffmpeg") || !have("ffprobe") {
        eprintln!("skipping: ffmpeg/ffprobe required for the proxy fixture");
        return;
    }
    let burn_timecode = has_filter("drawtext");
    if !burn_timecode {
        eprintln!(
            "note: this ffmpeg has no drawtext filter (needs --enable-libfreetype); \
             running the LUT-only half of the drill. Confirm burn-in \
             separately on a build that has it."
        );
    }
    let tmp = tempfile::tempdir().unwrap();
    let card = tmp.path().join("card");
    make_video_card(&card);
    let lut = tmp.path().join("identity.cube");
    write_identity_cube(&lut);

    let req = ProxyRequest {
        root: tmp.path().join("primary"),
        shootday: "20260705_EP101_Day01_MU".to_string(),
        camera: "B_CAM".to_string(),
        roll: "B_CAM_A001".to_string(),
        source: Some(card),
        profile: "editorial".to_string(),
        fps: 25,
        force: true,
        limit: None,
        layout: LayoutSpec::default(),
        dailies: DailiesSpec {
            lut: Some(lut.to_string_lossy().to_string()),
            burn_timecode,
            burn_clipname: false,
            ladder: vec![ProxyRung {
                id: "editorial".to_string(),
                codec: "prores_proxy".to_string(),
                scale: Some("1920:-2".to_string()),
                container: "mov".to_string(),
            }],
        },
    };

    let result = build_proxies(&req).unwrap();
    assert_eq!(result.results.len(), 1);
    let profile_result = &result.results[0];
    assert_eq!(profile_result.ok, 1);

    let proxy_path = fs::read_dir(&profile_result.output)
        .unwrap()
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .find(|p| p.extension().and_then(|e| e.to_str()) == Some("mov"))
        .expect("a .mov proxy was written");
    assert!(fs::metadata(&proxy_path).unwrap().len() > 0);

    // JSON, not CSV: ffprobe ≥ 9 also prints the `stream_groups` section, so a
    // `-of csv` query for v:0 comes back as "prores\n\nprores" for ONE stream.
    let probe = run(Command::new("ffprobe").args([
        "-v",
        "error",
        "-select_streams",
        "v",
        "-show_entries",
        "stream=codec_name",
        "-of",
        "json",
        proxy_path.to_str().unwrap(),
    ]));
    let parsed: serde_json::Value = serde_json::from_str(&probe).unwrap();
    let codecs: Vec<&str> = parsed["streams"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|s| s["codec_name"].as_str())
        .collect();
    assert_eq!(codecs, vec!["prores"], "exactly one ProRes video stream");
}

fn review_request(card: &Path, root: &Path) -> ProxyRequest {
    ProxyRequest {
        root: root.to_path_buf(),
        shootday: "20260917_EP101_Day01_MU".to_string(),
        camera: "ONBOARD".to_string(),
        roll: "ONBOARD_002".to_string(),
        source: Some(card.to_path_buf()),
        profile: "review".to_string(),
        fps: 25,
        force: false,
        limit: None,
        layout: LayoutSpec::default(),
        dailies: DailiesSpec {
            lut: None,
            burn_timecode: false,
            burn_clipname: false,
            ladder: vec![ProxyRung {
                id: "review".to_string(),
                codec: "h264".to_string(),
                scale: Some("1920:-2".to_string()),
                container: "mp4".to_string(),
            }],
        },
    }
}

fn manifest_rows(path: &Path) -> Vec<std::collections::HashMap<String, String>> {
    let mut reader = csv::Reader::from_path(path).unwrap();
    let headers = reader.headers().unwrap().clone();
    reader
        .records()
        .map(|r| {
            let r = r.unwrap();
            headers
                .iter()
                .map(str::to_string)
                .zip(r.iter().map(str::to_string))
                .collect()
        })
        .collect()
}

/// R7 (SDD_SUBIDAS_PROXIES_JORNADAS): 2026-09-21, an AiM SmartyCam clip with no
/// `moov` atom (recording cut off) aborted the whole ONBOARD_002 roll. A clip
/// that cannot be read is an error row; the rest of the roll gets its proxies,
/// and nothing half-written is left to be mistaken for a finished proxy.
#[test]
fn a_corrupt_clip_is_reported_and_does_not_stop_the_roll() {
    if !have("ffmpeg") || !have("ffprobe") {
        eprintln!("skip: ffmpeg/ffprobe not available");
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let card = tmp.path().join("card");
    make_video_card(&card); // B_CAM_0001.mp4, playable
    fs::write(
        card.join("SCHD0771.mp4"),
        b"\x00\x00\x00\x20ftypmp42 no moov atom here",
    )
    .unwrap();

    let result = build_proxies(&review_request(&card, &tmp.path().join("primary"))).unwrap();
    let profile = &result.results[0];
    assert_eq!((profile.ok, profile.count), (1, 2));

    let rows = manifest_rows(&profile.manifest);
    let bad = rows
        .iter()
        .find(|r| r["source_filename"] == "SCHD0771.mp4")
        .unwrap();
    assert!(bad["status"].starts_with("error"), "{bad:?}");
    let good = rows
        .iter()
        .find(|r| r["source_filename"] == "B_CAM_0001.mp4")
        .unwrap();
    assert_eq!(good["status"], "ok");
    assert!(Path::new(&good["proxy_path"]).exists());
    assert!(
        !Path::new(&bad["proxy_path"]).exists(),
        "no partial left behind"
    );
}

/// R6 + R5 end to end on the real encoder: the proxy carries the source
/// timecode (25 fps in, 25 fps out → unchanged) and, on macOS with a
/// VideoToolbox-capable ffmpeg, it was decoded in hardware.
#[test]
fn review_proxy_keeps_timecode_and_reports_the_decoder() {
    if !have("ffmpeg") || !have("ffprobe") {
        eprintln!("skip: ffmpeg/ffprobe not available");
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let card = tmp.path().join("card");
    make_video_card(&card); // -timecode 01:00:00:00
    let result = build_proxies(&review_request(&card, &tmp.path().join("primary"))).unwrap();
    let rows = manifest_rows(&result.results[0].manifest);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["status"], "ok");
    assert_eq!(rows[0]["timecode"], "01:00:00:00");
    let hw = String::from_utf8_lossy(
        &Command::new("ffmpeg")
            .args(["-hide_banner", "-hwaccels"])
            .output()
            .unwrap()
            .stdout,
    )
    .lines()
    .any(|l| l.trim() == "videotoolbox");
    let expected = if cfg!(target_os = "macos") && hw {
        "hardware"
    } else {
        "software"
    };
    assert_eq!(rows[0]["decode"], expected);
    let tc = run(Command::new("ffprobe").args([
        "-v",
        "error",
        "-show_entries",
        "stream_tags=timecode",
        "-of",
        "json",
        rows[0]["proxy_path"].as_str(),
    ]));
    assert!(tc.contains("01:00:00:00"), "{tc}");
}
