//! per-roll clip review (circle takes, ratings,
//! notes) — `review.json`, independent of the report's own `data.json`.
use std::process::Command;

use onset_offload::review::{ClipReview, Review};

/// Round-trip through disk preserves every field, and merging a partial
/// edit (only some clips touched) never drops clips the edit didn't mention
///.
#[test]
fn review_round_trips_and_merges() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("review.json");

    let mut review = Review::default();
    review.clips.insert(
        "B_CAM_0001.MP4".to_string(),
        ClipReview {
            circle: true,
            rating: 4,
            note: "la buena".to_string(),
        },
    );
    review.clips.insert(
        "B_CAM_0002.MP4".to_string(),
        ClipReview {
            circle: false,
            rating: 2,
            note: String::new(),
        },
    );
    review.save(&path).unwrap();

    let loaded = Review::load(&path);
    assert_eq!(loaded, review);

    // A partial edit: only clip 0001's rating changes, plus a brand new
    // clip 0003 is added. Clip 0002 isn't mentioned at all.
    let mut edit = Review::default();
    edit.clips.insert(
        "B_CAM_0001.MP4".to_string(),
        ClipReview {
            circle: true,
            rating: 5,
            note: "la buena".to_string(),
        },
    );
    edit.clips.insert(
        "B_CAM_0003.MP4".to_string(),
        ClipReview {
            circle: true,
            rating: 0,
            note: String::new(),
        },
    );

    let mut merged = loaded;
    merged.merge(&edit);

    assert_eq!(merged.clips["B_CAM_0001.MP4"].rating, 5); // overwritten
    assert_eq!(merged.clips["B_CAM_0002.MP4"].rating, 2); // untouched, kept
    assert!(merged.clips["B_CAM_0003.MP4"].circle); // new, added

    // A missing/never-saved file loads as an empty review, never an error.
    let missing = Review::load(&tmp.path().join("nope.json"));
    assert!(missing.clips.is_empty());
}

/// `onset-offload report apply-review --report-dir <dir>` ('s
/// named CLI subcommand) end to end: real binary, real process boundary.
#[test]
fn report_apply_review_cli_rewrites_outputs() {
    let bin = env!("CARGO_BIN_EXE_onset-offload");
    let tmp = tempfile::tempdir().unwrap();
    let report_dir = tmp.path().join("report_out");
    let data_dir = report_dir.join("Report Data");
    std::fs::create_dir_all(&data_dir).unwrap();
    std::fs::write(
        data_dir.join("data.json"),
        serde_json::json!({
            "media": [{
                "filename": "A001C001.mov",
                "resolve": {"clipName": "C1_A001__A001C001", "sourceFilename": "A001C001.mov"},
            }]
        })
        .to_string(),
    )
    .unwrap();
    std::fs::write(report_dir.join("index.html"), "<html>stale</html>").unwrap();

    let mut review = Review::default();
    review.clips.insert(
        "A001C001.mov".to_string(),
        ClipReview {
            circle: true,
            rating: 3,
            note: "cli path".to_string(),
        },
    );
    review.save(&report_dir.join("review.json")).unwrap();

    let out = Command::new(bin)
        .args([
            "report",
            "apply-review",
            "--report-dir",
            report_dir.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );

    let csv = std::fs::read_to_string(data_dir.join("resolve_metadata.csv")).unwrap();
    assert!(csv.contains("cli path"), "{csv}");
}
