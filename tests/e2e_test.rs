// full dual-root camera+sound intake,
// ASC MHL, reports, proxies and day-sync-prep, all inside a temp dir, driven
// through the real onset-offload binary (CARGO_BIN_EXE), with synthetic ffmpeg media.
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

fn make_video_card(card_dir: &Path, prefix: &str) {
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
        card_dir
            .join(format!("{prefix}_0001.mp4"))
            .to_str()
            .unwrap(),
    ]));
}

fn make_sound_card(card_dir: &Path) {
    fs::create_dir_all(card_dir).unwrap();
    run(Command::new("ffmpeg").args([
        "-hide_banner",
        "-loglevel",
        "error",
        "-y",
        "-f",
        "lavfi",
        "-i",
        "sine=frequency=440:duration=1",
        "-ar",
        "48000",
        card_dir.join("833_SD1_T001.WAV").to_str().unwrap(),
    ]));
    fs::write(card_dir.join("SOUND_REPORT.CSV"), "take,status\n1,ok\n").unwrap();
}

#[test]
fn e2e_dual_root_intake_sound_proxies_and_sync_prep() {
    if !have("ffmpeg") || !have("ffprobe") {
        eprintln!("skipping: ffmpeg/ffprobe required for E2E media fixture");
        return;
    }
    let bin = env!("CARGO_BIN_EXE_onset-offload");
    let tmp = tempfile::tempdir().unwrap();
    let primary = tmp.path().join("primary").join("DEMO_FILM");
    let backup = tmp.path().join("backup").join("DEMO_FILM");
    fs::create_dir_all(primary.parent().unwrap()).unwrap();
    fs::create_dir_all(backup.parent().unwrap()).unwrap();
    let c1_card = tmp.path().join("cards").join("C1");
    let c2_card = tmp.path().join("cards").join("C2");
    let sound_card = tmp.path().join("cards").join("SOUND");
    make_video_card(&c1_card, "A_CAM");
    make_video_card(&c2_card, "B_CAM");
    make_sound_card(&sound_card);

    let common = [
        "--root",
        primary.to_str().unwrap(),
        "--root2",
        backup.to_str().unwrap(),
        "--date",
        "2026-06-08",
        "--episode-block",
        "EP101",
        "--day",
        "DayE2E",
        "--unit",
        "MU",
    ];

    for (source, camera, roll) in [
        (&c1_card, "A_CAM", "A_CAM_A001"),
        (&c2_card, "B_CAM", "B_CAM_A001"),
    ] {
        run(Command::new(bin)
            .args([
                "workflow",
                "card-intake",
                "--source",
                source.to_str().unwrap(),
            ])
            .args(common)
            .args([
                "--media-kind",
                "camera",
                "--camera",
                camera,
                "--roll",
                roll,
                "--copy-plan-b",
                "--asc-mhl",
                "--make-proxies",
                "--proxy-profile",
                "review",
                "--force",
            ]));
    }

    run(Command::new(bin)
        .args([
            "workflow",
            "card-intake",
            "--source",
            sound_card.to_str().unwrap(),
        ])
        .args(common)
        .args([
            "--media-kind",
            "sound",
            "--camera",
            "SOUND",
            "--roll",
            "S001",
            "--copy-plan-b",
            "--asc-mhl",
            "--force",
        ]));

    run(Command::new(bin)
        .args(["workflow", "day-sync-prep"])
        .args(common)
        .args(["--xml-format", "fcp7", "--fps", "auto"]));

    let shootday = "20260608_EP101_DayE2E_MU";
    for root in [&primary, &backup] {
        assert!(root.starts_with(tmp.path()));
        for (camera, roll) in [("A_CAM", "A_CAM_A001"), ("B_CAM", "B_CAM_A001")] {
            let roll_dir = root
                .join("01_PRODUCTION")
                .join(shootday)
                .join("Camera_Media")
                .join(roll);
            assert!(roll_dir.exists());
            assert!(roll_dir.join("ascmhl").join(format!("{roll}.mhl")).exists());
            assert!(root
                .join("09_REPORTS")
                .join(shootday)
                .join(camera)
                .join(roll)
                .join("CameraReport")
                .join("index.html")
                .exists());
            assert!(root
                .join("02_DAILIES")
                .join(shootday)
                .join("DAILIES_REVIEW")
                .join(camera)
                .join(roll)
                .exists());
            assert!(root
                .join("09_REPORTS")
                .join(shootday)
                .join(camera)
                .join(roll)
                .join("workflow_log.md")
                .exists());
        }
        let sound_dir = root
            .join("01_PRODUCTION")
            .join(shootday)
            .join("Sound_Media")
            .join("S001");
        assert!(sound_dir.join("ascmhl").join("S001.mhl").exists());
        assert!(root
            .join("09_REPORTS")
            .join(shootday)
            .join("Sound")
            .join("S001")
            .join("workflow_log.md")
            .exists());

        let sync_dir = root.join("02_DAILIES").join(shootday).join("SYNC");
        let xml_text =
            fs::read_to_string(sync_dir.join(format!("{shootday}_sync_input.xml"))).unwrap();
        // Validated FCP7 grammar: <!DOCTYPE xmeml>, one video track per camera
        // (no <name>), audio expanded per channel. Track names are checked via
        // the CSV below; here we assert the structure. Navigate by path because
        // each <file> also nests <video>/<audio>.
        assert!(xml_text.contains("<!DOCTYPE xmeml>"));
        let doc = roxmltree::Document::parse_with_options(
            &xml_text,
            roxmltree::ParsingOptions {
                allow_dtd: true,
                ..Default::default()
            },
        )
        .unwrap();
        let xmeml = doc.root_element();
        let seq = xmeml
            .children()
            .find(|n| n.has_tag_name("sequence"))
            .unwrap();
        let media = seq.children().find(|n| n.has_tag_name("media")).unwrap();
        let video = media.children().find(|n| n.has_tag_name("video")).unwrap();
        let audio = media.children().find(|n| n.has_tag_name("audio")).unwrap();
        let video_tracks: Vec<_> = video
            .children()
            .filter(|n| n.has_tag_name("track"))
            .collect();
        assert_eq!(video_tracks.len(), 2);
        assert!(video_tracks
            .iter()
            .all(|t| t.children().find(|c| c.has_tag_name("name")).is_none()));
        assert!(audio.children().filter(|n| n.has_tag_name("track")).count() >= 1);

        let csv_text =
            fs::read_to_string(sync_dir.join(format!("{shootday}_sync_sources.csv"))).unwrap();
        let mut reader = csv::Reader::from_reader(csv_text.as_bytes());
        let headers = reader.headers().unwrap().clone();
        let track_col = headers.iter().position(|h| h == "track").unwrap();
        let path_col = headers.iter().position(|h| h == "path").unwrap();
        let mut tracks = std::collections::BTreeSet::new();
        for record in reader.records() {
            let record = record.unwrap();
            tracks.insert(record[track_col].to_string());
            assert!(record[path_col].contains(&root.to_string_lossy().to_string()));
        }
        assert_eq!(
            tracks,
            ["A_CAM", "B_CAM", "SOUND"]
                .iter()
                .map(|s| s.to_string())
                .collect()
        );
    }
}

#[test]
fn make_proxies_day_level_generates_proxies_on_both_roots() {
    if !have("ffmpeg") || !have("ffprobe") {
        eprintln!("skipping: ffmpeg/ffprobe required for proxy fixture");
        return;
    }
    let bin = env!("CARGO_BIN_EXE_onset-offload");
    let tmp = tempfile::tempdir().unwrap();
    let primary = tmp.path().join("primary").join("DEMO_FILM");
    let backup = tmp.path().join("backup").join("DEMO_FILM");
    fs::create_dir_all(primary.parent().unwrap()).unwrap();
    fs::create_dir_all(backup.parent().unwrap()).unwrap();
    let card = tmp.path().join("cards").join("C2");
    make_video_card(&card, "B_CAM");

    let common = [
        "--root",
        primary.to_str().unwrap(),
        "--root2",
        backup.to_str().unwrap(),
        "--date",
        "2026-06-13",
        "--episode-block",
        "EP101",
        "--day",
        "DayProxy",
        "--unit",
        "MU",
    ];

    // Intake WITHOUT --make-proxies: the rolls land on disk with no proxies yet.
    run(Command::new(bin)
        .args([
            "workflow",
            "card-intake",
            "--source",
            card.to_str().unwrap(),
        ])
        .args(common)
        .args([
            "--media-kind",
            "camera",
            "--camera",
            "B_CAM",
            "--roll",
            "B_CAM_A001",
            "--copy-plan-b",
            "--asc-mhl",
            "--force",
        ]));

    let shootday = "20260613_EP101_DayProxy_MU";
    let review_proxy = |root: &Path| {
        root.join("02_DAILIES")
            .join(shootday)
            .join("DAILIES_REVIEW")
            .join("B_CAM")
            .join("B_CAM_A001")
            .join("B_CAM_0001_review.mp4")
    };
    // No proxy file yet: intake ran without --make-proxies (the newday skeleton
    // may pre-create DAILIES_REVIEW, so assert the file, not the dir).
    for root in [&primary, &backup] {
        assert!(!review_proxy(root).exists());
    }

    // The standalone day-level proxy action.
    run(Command::new(bin)
        .args(["workflow", "make-proxies"])
        .args(common)
        .args(["--profile", "review"]));

    for root in [&primary, &backup] {
        assert!(
            review_proxy(root).exists(),
            "missing proxy on {}",
            root.display()
        );
    }
}
