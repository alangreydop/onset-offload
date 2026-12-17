//! Deshacer un volcado real.
//! A real camera card-intake (copy + MHL + report + immediate proxies) to two
//! roots, snapshotted first exactly as the job runner does, then undone: every
//! root must come back byte-identical — the WHOLE root, not just the scopes, so
//! a write outside the snapshot's scopes fails this test (completeness).
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use onset_offload::project::{LayoutSpec, Project};
use onset_offload::undo;
use onset_offload::workflow;

const DATE: &str = "2026-09-17";
const DAY: &str = "20260917_EP101_Day01_MU";

fn have(tool: &str) -> bool {
    Command::new(tool)
        .arg("-version")
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

fn write(path: &Path, body: &[u8]) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, body).unwrap();
}

/// Path → (content, mtime) for every entry under `root` (dirs map to None).
fn tree(root: &Path) -> BTreeMap<PathBuf, Option<(Vec<u8>, std::time::SystemTime)>> {
    let mut out = BTreeMap::new();
    if !root.exists() {
        return out;
    }
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for entry in fs::read_dir(&dir).unwrap().flatten() {
            let path = entry.path();
            let rel = path.strip_prefix(root).unwrap().to_path_buf();
            let meta = fs::symlink_metadata(&path).unwrap();
            if meta.is_dir() {
                out.insert(rel, None);
                stack.push(path);
            } else {
                out.insert(
                    rel,
                    Some((fs::read(&path).unwrap(), meta.modified().unwrap())),
                );
            }
        }
    }
    out
}

fn make_card(card: &Path) {
    let clip = card
        .join("PRIVATE")
        .join("M4ROOT")
        .join("CLIP")
        .join("B_CAM_0001.MP4");
    fs::create_dir_all(clip.parent().unwrap()).unwrap();
    let status = Command::new("ffmpeg")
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
            "-timecode",
            "10:00:00:00",
        ])
        .arg(&clip)
        .status()
        .unwrap();
    assert!(status.success());
}

fn request(card: &Path, primary: &Path, backup: &Path) -> workflow::CardIntakeRequest {
    workflow::CardIntakeRequest {
        source: card.to_path_buf(),
        root: primary.to_path_buf(),
        root2: Some(backup.to_path_buf()),
        date: DATE.into(),
        episode_block: "EP101".into(),
        day: "Day01".into(),
        unit: "MU".into(),
        camera: "B_CAM".into(),
        roll: "auto".into(),
        media_kind: "camera".into(),
        pdf: false,
        force: false,
        skip_newday: false,
        copy_plan_b: true,
        asc_mhl: true,
        make_proxies: true,
        proxy_profile: "review".into(),
        expected_width: 0,
        expected_height: 0,
        expected_fps: None,
        verify_source: false,
        project: Project::default(),
        claim: None,
        keep_root_order: true,
        roll_mode_value: String::new(),
        root_order_lines: Vec::new(),
    }
}

#[test]
fn undo_of_a_real_intake_restores_both_roots_and_frees_the_roll() {
    if !have("ffmpeg") || !have("ffprobe") {
        eprintln!("skip: ffmpeg/ffprobe not available");
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let card = tmp.path().join("card");
    make_card(&card);
    let primary = tmp.path().join("primary").join("DEMO_FILM");
    let backup = tmp.path().join("backup").join("DEMO_FILM");
    // The primary already holds another roll of the same jornada and another
    // shoot altogether: the wrong disk that already had material.
    write(
        &primary
            .join("01_PRODUCTION")
            .join(DAY)
            .join("Camera_Media")
            .join("A_CAM_A001")
            .join("C1_0001.MP4"),
        b"preexisting roll",
    );
    write(
        &primary
            .join("09_REPORTS")
            .join(DAY)
            .join("A_CAM")
            .join("A_CAM_A001")
            .join("r.md"),
        b"old",
    );
    write(
        &primary
            .join("01_PRODUCTION")
            .join("20260611_EP101_Day01_MU")
            .join("x.MP4"),
        b"dia 01",
    );
    fs::create_dir_all(&backup).unwrap();
    let before_primary = tree(&primary);
    let before_backup = tree(&backup);
    let before_card = tree(&card);

    // Exactly what the runner does before spawning a card-intake.
    let scopes = undo::intake_scopes(
        &[primary.clone(), backup.clone()],
        DAY,
        &LayoutSpec::default(),
    );
    let snapshot_path = tmp
        .path()
        .join("jobs")
        .join("job-1")
        .join(undo::SNAPSHOT_FILENAME);
    undo::save_snapshot(&undo::take_snapshot("job-1", &scopes), &snapshot_path).unwrap();

    let mut req = request(&card, &primary, &backup);
    let claim_path = undo::claim_path(&snapshot_path);
    req.claim = Some(claim_path.clone());
    workflow::run_card_intake(&mut req).unwrap();
    // Stopped one instant before the end: everything written, nothing finished.
    undo::update_claim(&claim_path, |claim| {
        assert!(claim.completed, "a whole intake says it finished");
        claim.completed = false;
    })
    .unwrap();
    let roll_dir = primary
        .join("01_PRODUCTION")
        .join(DAY)
        .join("Camera_Media")
        .join("B_CAM_A001");
    assert!(roll_dir.exists(), "the intake allocated B_CAM_A001");
    assert!(
        tree(&primary) != before_primary,
        "the intake wrote something"
    );
    undo::mark_settled(&snapshot_path, "cancelled").unwrap();

    // Criterion 8: the CLI dry-run lists and deletes nothing.
    let exe = env!("CARGO_BIN_EXE_onset-offload");
    let dry = Command::new(exe)
        .args(["workflow", "undo-ingest", "--snapshot"])
        .arg(&snapshot_path)
        .arg("--dry-run")
        .output()
        .unwrap();
    let listing = String::from_utf8_lossy(&dry.stdout);
    assert!(
        dry.status.success(),
        "{listing}\n{}",
        String::from_utf8_lossy(&dry.stderr)
    );
    assert!(listing.contains("B_CAM_0001.MP4"), "{listing}");
    assert!(roll_dir.exists(), "dry-run deleted nothing");

    let real = Command::new(exe)
        .args(["workflow", "undo-ingest", "--snapshot"])
        .arg(&snapshot_path)
        .output()
        .unwrap();
    assert!(
        real.status.success(),
        "{}",
        String::from_utf8_lossy(&real.stderr)
    );

    // Criteria 3 + 4: both roots are back, the preexisting material intact.
    assert_eq!(
        tree(&primary),
        before_primary,
        "primary root restored exactly"
    );
    assert_eq!(tree(&backup), before_backup, "backup root restored exactly");
    // Criterion 5: the card was never touched.
    assert_eq!(tree(&card), before_card, "source untouched");

    // Criterion 7: the next intake gets the same roll back — no gap.
    let mut again = request(&card, &primary, &backup);
    workflow::run_card_intake(&mut again).unwrap();
    assert!(roll_dir.exists(), "roll B_CAM_A001 reused after the undo");
    assert!(!primary
        .join("01_PRODUCTION")
        .join(DAY)
        .join("Camera_Media")
        .join("B_CAM_A002")
        .exists());
}
