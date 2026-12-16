//! card-intake QC must not be hardcoded to UHD 3840x2160 @ 25 fps.
//! A shoot at any other format used to get spurious width/height/fps warnings on
//! every clip. RED before the fix: card-intake passed literal 3840/2160/25 with
//! no override. Driven through the real binary with a non-UHD/24fps fixture.
use std::fs;
use std::path::Path;
use std::process::Command;

fn have(tool: &str) -> bool {
    Command::new(tool)
        .arg("-version")
        .output()
        .map(|o| o.status.success())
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

// 320x180 @ 24 fps: not UHD, not 25 fps.
fn make_card(card_dir: &Path) {
    fs::create_dir_all(card_dir).unwrap();
    run(Command::new("ffmpeg").args([
        "-hide_banner",
        "-loglevel",
        "error",
        "-y",
        "-f",
        "lavfi",
        "-i",
        "testsrc=size=320x180:rate=24:duration=1",
        "-c:v",
        "libx264",
        "-pix_fmt",
        "yuv420p",
        card_dir.join("B_CAM_0001.mp4").to_str().unwrap(),
    ]));
}

fn clip_warnings(report_data: &Path) -> Vec<String> {
    let data: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(report_data).unwrap()).unwrap();
    data["media"][0]["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap().to_string())
        .collect()
}

#[test]
fn card_intake_qc_format_is_configurable_not_hardcoded_uhd25() {
    if !have("ffmpeg") || !have("ffprobe") {
        eprintln!("skipping: ffmpeg/ffprobe required for QC format fixture");
        return;
    }
    let bin = env!("CARGO_BIN_EXE_onset-offload");
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("primary").join("PROJECT");
    fs::create_dir_all(root.parent().unwrap()).unwrap();
    let card = tmp.path().join("card");
    make_card(&card);

    let common = [
        "--root",
        root.to_str().unwrap(),
        "--date",
        "2026-06-17",
        "--episode-block",
        "EP101",
        "--day",
        "DayQC",
        "--unit",
        "MU",
        "--media-kind",
        "camera",
        "--camera",
        "B_CAM",
        "--roll",
        "B_CAM_A001",
    ];

    let shootday = "20260617_EP101_DayQC_MU";
    let report_data = root
        .join("09_REPORTS")
        .join(shootday)
        .join("B_CAM")
        .join("B_CAM_A001")
        .join("CameraReport")
        .join("Report Data")
        .join("data.json");
    let ale = report_data.with_file_name("resolve_metadata.ale");

    // (a) Default: no acceptable-format spec -> no spurious resolution/fps warnings.
    run(Command::new(bin)
        .args([
            "workflow",
            "card-intake",
            "--source",
            card.to_str().unwrap(),
        ])
        .args(common)
        .arg("--force"));
    let w = clip_warnings(&report_data);
    assert!(!w.iter().any(|x| x.starts_with("width_below")), "{w:?}");
    assert!(!w.iter().any(|x| x.starts_with("height_below")), "{w:?}");
    assert!(!w.iter().any(|x| x.starts_with("fps_not")), "{w:?}");

    // (c) ALE editorial header must reflect the footage, not a hardcoded 1080.
    let ale_text = fs::read_to_string(&ale).unwrap();
    assert!(
        ale_text.contains("VIDEO_FORMAT\tCUSTOM"),
        "ALE VIDEO_FORMAT should be CUSTOM for a 180-tall clip, got:\n{ale_text}"
    );
    assert!(
        !ale_text.contains("VIDEO_FORMAT\t1080"),
        "ALE still hardcoded 1080"
    );

    // (b) Explicit UHD25 spec re-flags the same clip (override is honored).
    run(Command::new(bin)
        .args([
            "workflow",
            "card-intake",
            "--source",
            card.to_str().unwrap(),
        ])
        .args(common)
        .args([
            "--force",
            "--expected-width",
            "3840",
            "--expected-height",
            "2160",
            "--expected-fps",
            "25",
        ]));
    let w = clip_warnings(&report_data);
    assert!(w.contains(&"width_below_3840".to_string()), "{w:?}");
    assert!(w.contains(&"height_below_2160".to_string()), "{w:?}");
    assert!(w.contains(&"fps_not_25".to_string()), "{w:?}");
}
