// Day-readiness validation, including days split across midnight.
use std::fs;
use std::path::{Path, PathBuf};

use onset_offload::ascmhl;
use onset_offload::project::LayoutSpec;
use onset_offload::release_check::{release_check_findings, release_verify, Card};

const SHOOTDAY: &str = "20260612_EP101_Day02_MU";
const PRE: &str = "20260612_EP101_Day02_MU";
const POST: &str = "20260613_EP101_Day02_MU";

fn mkdirs(path: &Path) {
    fs::create_dir_all(path).unwrap();
}

/// Build a camera roll with OCF, optional MHL, CameraReport report and workflow log,
/// ready for a clean release check.
fn build_camera_roll(root: &Path, slug: &str, roll: &str, with_mhl: bool) -> PathBuf {
    let roll_dir = root
        .join("01_PRODUCTION")
        .join(slug)
        .join("Camera_Media")
        .join(roll);
    mkdirs(&roll_dir);
    fs::write(roll_dir.join("A001C001.MXF"), b"ocf bytes").unwrap();
    if with_mhl {
        ascmhl::create(&roll_dir, roll, None, false, None, None, None).unwrap();
    }
    let camera = roll
        .rsplit_once("_A")
        .map(|(h, _)| h.to_string())
        .unwrap_or_else(|| roll.to_string());
    let report_base = root.join("09_REPORTS").join(slug).join(&camera).join(roll);
    let data_dir = report_base.join("CameraReport").join("Report Data");
    mkdirs(&data_dir);
    fs::write(
        report_base.join("CameraReport").join("index.html"),
        "<html></html>",
    )
    .unwrap();
    fs::write(
        data_dir.join("data.json"),
        r#"{"mediaCount":1,"media":[],"summary":{}}"#,
    )
    .unwrap();
    fs::write(data_dir.join("resolve_metadata.csv"), "a\n").unwrap();
    fs::write(data_dir.join("resolve_metadata.ale"), "a\n").unwrap();
    fs::write(data_dir.join("alias_map.csv"), "a\n").unwrap();
    fs::write(data_dir.join("resolve_metadata.xml"), "<r/>\n").unwrap();
    fs::write(
        data_dir.join("manifest.json"),
        r#"{"reportName":"fixture","createdAt":"test","artifacts":[]}"#,
    )
    .unwrap();
    fs::write(
        report_base.join("workflow_log.md"),
        "# log\n\n## Card Release Gate\n\n| x | PASS / FAIL / N/A | y | z |\n",
    )
    .unwrap();
    roll_dir
}

fn joined(findings: &[String]) -> String {
    findings.join("\n")
}

// --- single day ---------------------------------------

#[test]
fn passes_on_complete_day() {
    let tmp = tempfile::tempdir().unwrap();
    let primary = tmp.path().join("primary");
    let backup = tmp.path().join("backup");
    build_camera_roll(&primary, SHOOTDAY, "B_CAM_A001", true);
    build_camera_roll(&backup, SHOOTDAY, "B_CAM_A001", true);

    let (faltas, _avisos) =
        release_check_findings(&LayoutSpec::default(), &[primary, backup], SHOOTDAY);

    assert!(faltas.is_empty(), "unexpected faltas: {faltas:?}");
}

#[test]
fn flags_roll_missing_on_backup() {
    let tmp = tempfile::tempdir().unwrap();
    let primary = tmp.path().join("primary");
    let backup = tmp.path().join("backup");
    build_camera_roll(&primary, SHOOTDAY, "B_CAM_A001", true);

    let (faltas, _) =
        release_check_findings(&LayoutSpec::default(), &[primary, backup.clone()], SHOOTDAY);

    let out = joined(&faltas);
    assert!(out.contains("B_CAM_A001"));
    assert!(out.contains(&backup.display().to_string()));
}

#[test]
fn flags_missing_mhl() {
    let tmp = tempfile::tempdir().unwrap();
    let primary = tmp.path().join("primary");
    build_camera_roll(&primary, SHOOTDAY, "B_CAM_A001", false);

    let (faltas, _) = release_check_findings(&LayoutSpec::default(), &[primary], SHOOTDAY);

    assert!(joined(&faltas).to_lowercase().contains("mhl"));
}

#[test]
fn flags_mhl_count_mismatch() {
    let tmp = tempfile::tempdir().unwrap();
    let primary = tmp.path().join("primary");
    let roll_dir = build_camera_roll(&primary, SHOOTDAY, "B_CAM_A001", true);
    // A file landed after the MHL was sealed.
    fs::write(roll_dir.join("A001C002.MXF"), b"late bytes").unwrap();

    let (faltas, _) = release_check_findings(&LayoutSpec::default(), &[primary], SHOOTDAY);

    let out = joined(&faltas);
    assert!(out.contains('1') && out.contains('2'));
}

#[test]
fn flags_trial_hashes() {
    let tmp = tempfile::tempdir().unwrap();
    let primary = tmp.path().join("primary");
    let roll_dir = build_camera_roll(&primary, SHOOTDAY, "B_CAM_A001", false);
    let mhl_dir = roll_dir.join("ascmhl");
    mkdirs(&mhl_dir);
    fs::write(
        mhl_dir.join("B_CAM_A001.mhl"),
        "<?xml version=\"1.0\"?>\
         <hashlist xmlns=\"urn:ASC:MHL:v2.0\" version=\"2.0\"><hashes>\
         <hash><path size=\"9\">A001C001.MXF</path>\
         <md5 action=\"original\">TRIAL-VERSION</md5></hash>\
         </hashes></hashlist>",
    )
    .unwrap();

    let (faltas, _) = release_check_findings(&LayoutSpec::default(), &[primary], SHOOTDAY);

    let out = joined(&faltas).to_lowercase();
    assert!(out.contains("trial") || out.contains("placeholder"));
}

#[test]
fn flags_proxies_inside_ocf() {
    let tmp = tempfile::tempdir().unwrap();
    let primary = tmp.path().join("primary");
    let roll_dir = build_camera_roll(&primary, SHOOTDAY, "B_CAM_A001", false);
    fs::write(roll_dir.join("A001C001_proxy.mov"), b"proxy").unwrap();
    ascmhl::create(&roll_dir, "B_CAM_A001", None, false, None, None, None).unwrap();

    let (faltas, _) = release_check_findings(&LayoutSpec::default(), &[primary], SHOOTDAY);

    assert!(joined(&faltas).to_lowercase().contains("prox"));
}

#[test]
fn flags_every_generated_derivative_convention_inside_ocf() {
    let tmp = tempfile::tempdir().unwrap();
    let primary = tmp.path().join("primary");
    let roll_dir = build_camera_roll(&primary, SHOOTDAY, "B_CAM_A001", false);

    let generated_files = [
        roll_dir.join("A001C001_proxy.mov"),
        roll_dir.join("A001C001_review.mp4"),
        roll_dir.join("A001C001.prproxy"),
    ];
    for path in &generated_files {
        fs::write(path, b"derived").unwrap();
    }

    let generated_dirs = [
        roll_dir.join("PROXIES_EDITORIAL"),
        roll_dir.join("DAILIES_REVIEW"),
        roll_dir.join("PROXIES_ARCHIVAL"),
    ];
    for path in &generated_dirs {
        mkdirs(path);
        fs::write(path.join("derived.bin"), b"derived").unwrap();
    }

    // Seal after creating the fixtures so the assertion below cannot pass via
    // an unrelated MHL count mismatch: every expected path must be named by
    // the derivative-inside-OCF finding itself.
    ascmhl::create(&roll_dir, "B_CAM_A001", None, false, None, None, None).unwrap();

    let (faltas, _) = release_check_findings(&LayoutSpec::default(), &[primary], SHOOTDAY);
    let out = joined(&faltas);

    for path in generated_files.iter().chain(generated_dirs.iter()) {
        assert!(
            out.contains(&path.display().to_string()),
            "missing derivative finding for {}:\n{out}",
            path.display()
        );
    }
}

#[cfg(unix)]
#[test]
fn derivative_scan_rejects_symlinks_instead_of_following_or_skipping_them() {
    use std::os::unix::fs::symlink;

    let tmp = tempfile::tempdir().unwrap();
    let primary = tmp.path().join("primary");
    let roll_dir = build_camera_roll(&primary, SHOOTDAY, "B_CAM_A001", true);
    let external = tmp.path().join("external.mov");
    fs::write(&external, b"external bytes").unwrap();
    let link = roll_dir.join("linked.mov");
    symlink(&external, &link).unwrap();

    let (faltas, _) = release_check_findings(&LayoutSpec::default(), &[primary], SHOOTDAY);
    let out = joined(&faltas).to_lowercase();

    assert!(
        out.contains("symlink"),
        "expected a blocking link finding:\n{out}"
    );
    assert!(
        out.contains(&link.display().to_string().to_lowercase()),
        "the finding must identify the rejected link:\n{out}"
    );
}

#[test]
fn flags_missing_report_and_log() {
    let tmp = tempfile::tempdir().unwrap();
    let primary = tmp.path().join("primary");
    // OCF + MHL but no report, no log.
    let roll_dir = primary
        .join("01_PRODUCTION")
        .join(SHOOTDAY)
        .join("Camera_Media")
        .join("B_CAM_A001");
    mkdirs(&roll_dir);
    fs::write(roll_dir.join("A001C001.MXF"), b"ocf").unwrap();
    ascmhl::create(&roll_dir, "B_CAM_A001", None, false, None, None, None).unwrap();

    let (faltas, _) = release_check_findings(&LayoutSpec::default(), &[primary], SHOOTDAY);

    let out = joined(&faltas);
    assert!(out.contains("workflow_log"));
    assert!(out.contains("data.json") || out.contains("CameraReport"));
}

#[test]
fn counts_unfilled_gate_items_as_warning() {
    let tmp = tempfile::tempdir().unwrap();
    let primary = tmp.path().join("primary");
    build_camera_roll(&primary, SHOOTDAY, "B_CAM_A001", true);

    let (faltas, avisos) = release_check_findings(&LayoutSpec::default(), &[primary], SHOOTDAY);

    assert!(faltas.is_empty(), "unexpected faltas: {faltas:?}");
    assert!(!avisos.is_empty());
}

#[test]
fn covers_sound_rolls() {
    let tmp = tempfile::tempdir().unwrap();
    let primary = tmp.path().join("primary");
    let sound = primary
        .join("01_PRODUCTION")
        .join(SHOOTDAY)
        .join("Sound_Media")
        .join("S001");
    mkdirs(&sound);
    fs::write(sound.join("T01.wav"), b"wav").unwrap();

    let (faltas, _) = release_check_findings(&LayoutSpec::default(), &[primary], SHOOTDAY);

    assert!(joined(&faltas).contains("S001"));
}

#[test]
fn accepts_chain_xxh64_manifest() {
    let tmp = tempfile::tempdir().unwrap();
    let primary = tmp.path().join("primary");
    let roll_dir = build_camera_roll(&primary, SHOOTDAY, "B_CAM_A001", false);
    let mhl_dir = roll_dir.join("ascmhl");
    mkdirs(&mhl_dir);
    fs::write(
        mhl_dir.join("0001_B_CAM_A001_2026-06-12_080000Z.mhl"),
        "<?xml version=\"1.0\"?>\
         <hashlist xmlns=\"urn:ASC:MHL:v2.0\" version=\"2.0\"><hashes>\
         <hash><path size=\"9\">A001C001.MXF</path>\
         <xxh64 action=\"original\">ef46db3751d8e999</xxh64></hash>\
         </hashes></hashlist>",
    )
    .unwrap();

    let (faltas, _) = release_check_findings(&LayoutSpec::default(), &[primary], SHOOTDAY);

    assert!(faltas.is_empty(), "unexpected faltas: {faltas:?}");
}

#[test]
fn flags_empty_shootday() {
    let tmp = tempfile::tempdir().unwrap();
    let primary = tmp.path().join("primary");
    mkdirs(&primary);

    let (faltas, _) = release_check_findings(&LayoutSpec::default(), &[primary], SHOOTDAY);

    assert!(joined(&faltas).to_lowercase().contains("no hay rolls"));
}

#[test]
fn chain_count_ignores_windows_junk() {
    let tmp = tempfile::tempdir().unwrap();
    let primary = tmp.path().join("primary");
    let roll_dir = build_camera_roll(&primary, SHOOTDAY, "B_CAM_A001", false);
    fs::write(roll_dir.join("Thumbs.db"), b"junk").unwrap();
    fs::write(roll_dir.join("desktop.ini"), b"junk").unwrap();
    let mhl_dir = roll_dir.join("ascmhl");
    mkdirs(&mhl_dir);
    fs::write(
        mhl_dir.join("0001_B_CAM_A001_2026-06-12_080000Z.mhl"),
        "<?xml version=\"1.0\"?>\
         <hashlist xmlns=\"urn:ASC:MHL:v2.0\" version=\"2.0\"><hashes>\
         <hash><path size=\"9\">A001C001.MXF</path>\
         <xxh64 action=\"original\">ef46db3751d8e999</xxh64></hash>\
         </hashes></hashlist>",
    )
    .unwrap();

    let (faltas, _) = release_check_findings(&LayoutSpec::default(), &[primary], SHOOTDAY);

    assert!(faltas.is_empty(), "unexpected faltas: {faltas:?}");
}

// --- cross-midnight -------

#[test]
fn passes_on_complete_split_day() {
    let tmp = tempfile::tempdir().unwrap();
    let primary = tmp.path().join("primary");
    let backup = tmp.path().join("backup");
    for root in [&primary, &backup] {
        build_camera_roll(root, PRE, "A_CAM_A001", true);
        build_camera_roll(root, POST, "B_CAM_A001", true);
    }

    // Operator runs after midnight (date=POST).
    let (faltas, _) = release_check_findings(&LayoutSpec::default(), &[primary, backup], POST);

    assert!(!joined(&faltas).contains("ausente"));
    assert!(faltas.is_empty(), "unexpected faltas: {faltas:?}");
}

#[test]
fn covers_pre_midnight_roll_missing_on_backup() {
    let tmp = tempfile::tempdir().unwrap();
    let primary = tmp.path().join("primary");
    let backup = tmp.path().join("backup");
    build_camera_roll(&primary, PRE, "A_CAM_A001", true);
    build_camera_roll(&primary, POST, "B_CAM_A001", true);
    build_camera_roll(&backup, POST, "B_CAM_A001", true); // backup never got the pre-midnight roll

    let (faltas, _) =
        release_check_findings(&LayoutSpec::default(), &[primary, backup.clone()], POST);

    let out = joined(&faltas);
    assert!(out.contains("A_CAM_A001"));
    assert!(out.contains(&backup.display().to_string()));
}

#[test]
fn validates_mhl_of_pre_midnight_roll() {
    let tmp = tempfile::tempdir().unwrap();
    let primary = tmp.path().join("primary");
    let backup = tmp.path().join("backup");
    for root in [&primary, &backup] {
        build_camera_roll(root, PRE, "A_CAM_A001", false); // pre-midnight roll has no MHL
        build_camera_roll(root, POST, "B_CAM_A001", true);
    }

    let (faltas, _) = release_check_findings(&LayoutSpec::default(), &[primary, backup], POST);

    let out = joined(&faltas);
    assert!(out.to_lowercase().contains("mhl"));
    assert!(out.contains("A_CAM_A001"));
}

/// Wave 4 N02 RED: a same-size bit flip in a media file after intake must
/// be detected by a fresh full verification. The structural release-check
/// (count/syntax only) passes; the fresh verify (full re-hash) must fail.
#[test]
fn fresh_verify_detects_same_size_mutation() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let roll_dir = build_camera_roll(root, "20260612_EP101_Day02_MU", "B_CAM_A001", true);

    // Structural check passes (MHL exists, file count matches).
    let layout = LayoutSpec::default();
    let (faltas, _avisos) =
        release_check_findings(&layout, &[root.to_path_buf()], "20260612_EP101_Day02_MU");
    assert!(
        faltas.is_empty(),
        "structural check must pass before mutation: {faltas:?}"
    );

    // Mutate one byte of the media file WITHOUT changing its size.
    let clip = roll_dir.join("A001C001.MXF");
    let original = fs::read(&clip).unwrap();
    let mut mutated = original.clone();
    if !mutated.is_empty() {
        mutated[0] ^= 0xFF; // flip one bit
    }
    assert_eq!(mutated.len(), original.len(), "size must not change");
    fs::write(&clip, &mutated).unwrap();

    // Structural check STILL passes (count and syntax unchanged).
    let (faltas, _avisos) =
        release_check_findings(&layout, &[root.to_path_buf()], "20260612_EP101_Day02_MU");
    assert!(
        faltas.is_empty(),
        "structural check must still pass after same-size mutation"
    );

    // But fresh full verify (re-hash) must detect the mismatch.
    let verify_result = onset_offload::ascmhl::verify(&roll_dir, "B_CAM_A001", None);
    assert!(
        verify_result.is_err() || verify_result.as_ref().map(|r| r.mismatch).unwrap_or(0) > 0,
        "fresh full verify must detect a same-size bit flip — structural check alone is insufficient"
    );
}

// --- full verification and the hand-filled checklist -----------------------

/// A complete day with one roll on both roots; `gate` fills its checklist row.
fn day_with_gate(tmp: &Path, gate: &str) -> Vec<PathBuf> {
    let roots = vec![tmp.join("primary"), tmp.join("backup")];
    for root in &roots {
        build_camera_roll(root, SHOOTDAY, "B_CAM_A001", true);
        let log = root
            .join("09_REPORTS")
            .join(SHOOTDAY)
            .join("B_CAM/B_CAM_A001/workflow_log.md");
        let text = fs::read_to_string(&log).unwrap();
        fs::write(&log, text.replace("PASS / FAIL / N/A", gate)).unwrap();
    }
    roots
}

#[test]
fn full_verification_reads_the_files_again() {
    let tmp = tempfile::tempdir().unwrap();
    let layout = LayoutSpec::default();
    let roots = day_with_gate(tmp.path(), "PASS");
    let check = || release_verify(&layout, &roots, SHOOTDAY, None, &mut |_| ());
    let clean = check();
    assert!(clean.clean(), "{clean:?}");
    assert_eq!(clean.rehash.ok, 2);

    let clip = roots[1]
        .join("01_PRODUCTION")
        .join(SHOOTDAY)
        .join("Camera_Media/B_CAM_A001/A001C001.MXF");
    fs::write(clip, b"0cf bytes").unwrap();
    let damaged = check();
    assert!(damaged.faltas.is_empty(), "the size still matches");
    assert!(!damaged.clean());
}

#[test]
fn full_verification_fails_when_the_card_is_not_in_the_copies() {
    let tmp = tempfile::tempdir().unwrap();
    let roots = day_with_gate(tmp.path(), "PASS");
    let source = tmp.path().join("card");
    mkdirs(&source);
    let check = |body: &[u8]| {
        fs::write(source.join("A001C001.MXF"), body).unwrap();
        let card = Card {
            source: &source,
            roll: "auto",
            media_kind: "camera",
        };
        release_verify(
            &LayoutSpec::default(),
            &roots,
            SHOOTDAY,
            Some(&card),
            &mut |_| (),
        )
    };
    assert!(check(b"ocf bytes").clean());
    assert!(!check(b"new bytes").clean());
}

#[test]
fn only_a_checklist_filled_with_pass_or_na_leaves_nothing_pending() {
    for (gate, faltas, avisos) in [
        ("PASS", 0, 0),
        ("**n/a**", 0, 0),
        ("FAIL", 2, 0),
        ("PASS / FAIL / N/A", 0, 2),
        ("PASS / FAIL", 0, 2),
        ("", 0, 2),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let roots = day_with_gate(tmp.path(), gate);
        let found = release_check_findings(&LayoutSpec::default(), &roots, SHOOTDAY);
        assert_eq!(
            (found.0.len(), found.1.len()),
            (faltas, avisos),
            "{gate}: {found:?}"
        );
    }
}

#[test]
fn card_inventory_reports_a_missing_name_before_hashing_unrelated_clips() {
    let tmp = tempfile::tempdir().unwrap();
    let roots = day_with_gate(tmp.path(), "PASS");
    let source = tmp.path().join("card");
    mkdirs(&source);
    fs::write(source.join("A001C001.MXF"), b"new bytes").unwrap();
    fs::write(source.join("Z-last.MXF"), b"not copied").unwrap();
    let card = Card {
        source: &source,
        roll: "auto",
        media_kind: "camera",
    };
    let reason = onset_offload::release_check::find_card_copy(
        &LayoutSpec::default(),
        &roots,
        SHOOTDAY,
        &card,
    )
    .unwrap_err();
    assert!(reason.contains("Z-last.MXF"), "{reason}");
}
