// ASC MHL + offload contracts.
use std::fs;
use std::path::Path;
use std::process::Command;

use onset_offload::ascmhl;
use onset_offload::offload;
use onset_offload::project::LayoutSpec;

fn mkdirs(path: &Path) {
    fs::create_dir_all(path).unwrap();
}

fn write_file(path: &Path, bytes: &[u8]) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, bytes).unwrap();
}

#[test]
fn ascmhl_create_and_verify_roundtrip() {
    let tmp = tempfile::tempdir().unwrap();
    let roll_dir = tmp.path().join("B_CAM_A001");
    mkdirs(&roll_dir.join("CLIP"));
    fs::write(
        roll_dir.join("CLIP").join("B_CAM_0001.MXF"),
        b"original camera file",
    )
    .unwrap();
    fs::write(roll_dir.join(".DS_Store"), b"junk").unwrap(); // must be skipped

    let result = ascmhl::create(
        &roll_dir,
        "B_CAM_A001",
        None,
        false,
        Some("Demo DIT"),
        None,
        None,
    )
    .unwrap();
    let mhl_path = roll_dir.join("ascmhl").join("B_CAM_A001.mhl");
    assert_eq!(result.files, 1);
    assert!(mhl_path.exists());

    let xml = fs::read_to_string(&mhl_path).unwrap();
    assert!(xml.contains("urn:ASC:MHL:v2.0"));
    assert!(xml.contains("CLIP/B_CAM_0001.MXF"));
    // MD5 of b"original camera file"
    assert!(xml.contains("9c0e0d36e6a173cfd0ff8c44d617aaff") || xml.contains("<md5"));

    let verify = ascmhl::verify(&roll_dir, "B_CAM_A001", None).unwrap();
    assert_eq!(verify.ok, 1);
    assert_eq!(verify.missing, 0);
    assert_eq!(verify.mismatch, 0);
    assert_eq!(verify.extra, 0);
}

#[test]
fn ascmhl_verify_detects_mismatch_and_extra() {
    let tmp = tempfile::tempdir().unwrap();
    let roll_dir = tmp.path().join("ROLL");
    mkdirs(&roll_dir);
    fs::write(roll_dir.join("a.mxf"), b"aaa").unwrap();
    ascmhl::create(&roll_dir, "ROLL", None, false, None, None, None).unwrap();

    fs::write(roll_dir.join("a.mxf"), b"bbb").unwrap();
    fs::write(roll_dir.join("extra.mxf"), b"new").unwrap();

    let verify = ascmhl::verify(&roll_dir, "ROLL", None).unwrap();
    assert_eq!(verify.mismatch, 1);
    assert_eq!(verify.extra, 1);
}

#[test]
fn ascmhl_refuses_overwrite_without_force() {
    let tmp = tempfile::tempdir().unwrap();
    let roll_dir = tmp.path().join("ROLL");
    mkdirs(&roll_dir);
    fs::write(roll_dir.join("a.mxf"), b"aaa").unwrap();
    ascmhl::create(&roll_dir, "ROLL", None, false, None, None, None).unwrap();
    assert!(ascmhl::create(&roll_dir, "ROLL", None, false, None, None, None).is_err());
    assert!(ascmhl::create(&roll_dir, "ROLL", None, true, None, None, None).is_ok());
}

#[test]
fn offload_camera_ocf_dir_netflix_fi_and_sound() {
    let camera = offload::camera_ocf_dir(
        &LayoutSpec::default(),
        Path::new("/Volumes/Primary/DEMO_FILM"),
        "20260608_EP101_Day01_MU",
        "netflix-fi",
        Some("B_CAM_A001"),
        "camera",
    )
    .unwrap();
    assert!(camera.ends_with(std::path::Path::new(
        "01_PRODUCTION/20260608_EP101_Day01_MU/Camera_Media/B_CAM_A001"
    )));

    let sound = offload::camera_ocf_dir(
        &LayoutSpec::default(),
        Path::new("/Volumes/Primary/DEMO_FILM"),
        "20260608_EP101_Day01_MU",
        "netflix-fi",
        Some("S001"),
        "sound",
    )
    .unwrap();
    assert!(sound.ends_with(std::path::Path::new(
        "01_PRODUCTION/20260608_EP101_Day01_MU/Sound_Media/S001"
    )));
}

#[test]
fn offload_ingest_copies_verifies_and_writes_manifest_on_both_roots() {
    let tmp = tempfile::tempdir().unwrap();
    let source = tmp.path().join("card");
    mkdirs(&source.join("CLIP"));
    fs::write(
        source.join("CLIP").join("B_CAM_0001.MXF"),
        b"camera media payload",
    )
    .unwrap();
    fs::write(source.join(".DS_Store"), b"junk").unwrap();
    let primary = tmp.path().join("primary").join("DEMO_FILM");
    let backup = tmp.path().join("backup").join("DEMO_FILM");

    let summary = offload::ingest(&offload::IngestRequest {
        root: primary.clone(),
        root2: Some(backup.clone()),
        shootday: "20260608_EP101_Day01_MU".into(),
        camera: "B_CAM".into(),
        roll: Some("B_CAM_A001".into()),
        source: source.clone(),
        layout: "netflix-fi".into(),
        media_kind: "camera".into(),
        dry_run: false,
        overwrite: false,
        parallel_destinations: true,
        verify_source: false,
        no_resume: false,
        project: Default::default(),
    })
    .unwrap();

    assert_eq!(summary.copied, 2); // one file x two roots
    assert_eq!(summary.failed, 0);
    for root in [&primary, &backup] {
        let dest = root.join(
            "01_PRODUCTION/20260608_EP101_Day01_MU/Camera_Media/B_CAM_A001/CLIP/B_CAM_0001.MXF",
        );
        assert_eq!(fs::read(dest).unwrap(), b"camera media payload");
        // Multi-hash artifacts: one GNU `*sum`-format file per algo,
        // and no legacy sha256 file.
        let checksums_dir =
            root.join("01_PRODUCTION/20260608_EP101_Day01_MU/Reports/DIT/checksums");
        for algo in ["xxh64", "md5", "sha1"] {
            let path = checksums_dir.join(format!("B_CAM_A001_checksum_{algo}.txt"));
            let text = fs::read_to_string(&path)
                .unwrap_or_else(|_| panic!("missing {algo} checksum file"));
            assert!(text.contains("CLIP/B_CAM_0001.MXF"), "{algo}: {text}");
        }
        assert!(!checksums_dir
            .join("B_CAM_A001_checksum_sha256.txt")
            .exists());
        let dit = root.join("01_PRODUCTION/20260608_EP101_Day01_MU/Reports/DIT");
        let manifests: Vec<_> = fs::read_dir(&dit)
            .unwrap()
            .filter_map(Result::ok)
            .filter(|e| {
                e.file_name()
                    .to_string_lossy()
                    .starts_with("ingest_manifest_")
            })
            .collect();
        assert_eq!(manifests.len(), 1);
        let manifest = fs::read_to_string(manifests[0].path()).unwrap();
        let header = manifest.lines().next().unwrap();
        assert!(header.contains("xxh64") && header.contains("md5") && header.contains("sha1"));
        assert!(!header.contains("sha256"));
        assert!(manifest.contains("B_CAM_0001.MXF"));
        assert!(!manifest.contains(".DS_Store"));
    }

    // Re-ingest without overwrite: identical files are skipped, not failed.
    let again = offload::ingest(&offload::IngestRequest {
        root: primary.clone(),
        root2: Some(backup.clone()),
        shootday: "20260608_EP101_Day01_MU".into(),
        camera: "B_CAM".into(),
        roll: Some("B_CAM_A001".into()),
        source,
        layout: "netflix-fi".into(),
        media_kind: "camera".into(),
        dry_run: false,
        overwrite: false,
        parallel_destinations: false,
        verify_source: false,
        no_resume: false,
        project: Default::default(),
    })
    .unwrap();
    assert_eq!(again.copied, 0);
    assert_eq!(again.skipped, 2);
    assert_eq!(again.failed, 0);
}

#[test]
fn offload_newday_creates_netflix_layout() {
    let tmp = tempfile::tempdir().unwrap();
    let slug = offload::newday(
        &LayoutSpec::default(),
        &["ALEXA".to_string(), "B_CAM".to_string()],
        tmp.path(),
        "2026-06-20",
        "EP101",
        "Day01",
        "MU",
        false,
    )
    .unwrap();
    assert_eq!(slug, "20260620_EP101_Day01_MU");
    for sub in [
        "01_PRODUCTION/20260620_EP101_Day01_MU/Camera_Media",
        "01_PRODUCTION/20260620_EP101_Day01_MU/Sound_Media",
        "01_PRODUCTION/20260620_EP101_Day01_MU/Reports/DIT",
        "02_DAILIES/20260620_EP101_Day01_MU/SYNC",
        "09_REPORTS/20260620_EP101_Day01_MU/DIT",
        "09_REPORTS/20260620_EP101_Day01_MU/ALEXA",
        "02_DAILIES/20260620_EP101_Day01_MU/PROXIES_EDITORIAL/B_CAM",
    ] {
        assert!(tmp.path().join(sub).is_dir(), "missing {sub}");
    }
    // Only the project's own cameras get folders.
    assert!(!tmp
        .path()
        .join("09_REPORTS/20260620_EP101_Day01_MU/A_CAM")
        .exists());
}

#[test]
fn offload_ingest_skips_appledouble_files() {
    let tmp = tempfile::tempdir().unwrap();
    let source = tmp.path().join("card");
    mkdirs(&source);
    fs::write(source.join("B_CAM_0001.MXF"), b"camera").unwrap();
    fs::write(source.join("._B_CAM_0001.MXF"), b"appledouble junk").unwrap();
    let primary = tmp.path().join("primary").join("DEMO_FILM");

    let summary = offload::ingest(&offload::IngestRequest {
        root: primary.clone(),
        root2: None,
        shootday: "20260611_EP101_DayXF_MU".into(),
        camera: "B_CAM".into(),
        roll: Some("B_CAM_A001".into()),
        source,
        layout: "netflix-fi".into(),
        media_kind: "camera".into(),
        dry_run: false,
        overwrite: false,
        parallel_destinations: false,
        verify_source: false,
        no_resume: false,
        project: Default::default(),
    })
    .unwrap();

    assert_eq!(summary.copied, 1);
    let roll_dir = primary.join("01_PRODUCTION/20260611_EP101_DayXF_MU/Camera_Media/B_CAM_A001");
    assert!(roll_dir.join("B_CAM_0001.MXF").exists());
    assert!(!roll_dir.join("._B_CAM_0001.MXF").exists());
}

#[test]
fn offload_ingest_with_verify_source_succeeds_on_stable_card() {
    // The optional independent source re-read must not produce false positives on
    // a healthy card (roadmap 15.2): a normal dual-root ingest still succeeds.
    let tmp = tempfile::tempdir().unwrap();
    let source = tmp.path().join("card");
    mkdirs(&source);
    fs::write(source.join("B_CAM_0001.MXF"), b"steady camera bytes").unwrap();
    let primary = tmp.path().join("primary").join("DEMO_FILM");
    let backup = tmp.path().join("backup").join("DEMO_FILM");

    let summary = offload::ingest(&offload::IngestRequest {
        root: primary.clone(),
        root2: Some(backup.clone()),
        shootday: "20260617_EP101_Day01_MU".into(),
        camera: "B_CAM".into(),
        roll: Some("B_CAM_A001".into()),
        source,
        layout: "netflix-fi".into(),
        media_kind: "camera".into(),
        dry_run: false,
        overwrite: false,
        parallel_destinations: true,
        verify_source: true,
        no_resume: false,
        project: Default::default(),
    })
    .unwrap();

    assert_eq!(summary.copied, 2); // one file x two roots
    assert_eq!(summary.failed, 0);
    for root in [&primary, &backup] {
        assert!(root
            .join("01_PRODUCTION/20260617_EP101_Day01_MU/Camera_Media/B_CAM_A001/B_CAM_0001.MXF")
            .exists());
    }
}

#[test]
fn offload_ingest_uses_project_roster_and_slug() {
    // A custom Project profile accepts a camera the default roster rejects and
    // stamps its own slug in the manifest (cornerstone 16.B).
    let tmp = tempfile::tempdir().unwrap();
    let source = tmp.path().join("card");
    mkdirs(&source);
    fs::write(source.join("ALEXA35_0001.mxf"), b"arri payload").unwrap();
    let primary = tmp.path().join("primary").join("MY_FILM");

    let project = onset_offload::project::Project {
        cameras: vec!["ALEXA35".to_string()],
        slug: "my_film".to_string(),
        ..Default::default()
    };

    let summary = offload::ingest(&offload::IngestRequest {
        root: primary.clone(),
        root2: None,
        shootday: "20260617_EP101_Day01_MU".into(),
        camera: "ALEXA35".into(), // not in the default VALID_CAMERAS roster
        roll: Some("ALEXA35_A001".into()),
        source,
        layout: "netflix-fi".into(),
        media_kind: "camera".into(),
        dry_run: false,
        overwrite: false,
        parallel_destinations: false,
        verify_source: false,
        no_resume: false,
        project,
    })
    .unwrap();

    assert_eq!(summary.copied, 1);
    assert_eq!(summary.failed, 0);
    let dit = primary.join("01_PRODUCTION/20260617_EP101_Day01_MU/Reports/DIT");
    let manifest = fs::read_dir(&dit)
        .unwrap()
        .filter_map(Result::ok)
        .find(|e| {
            e.file_name()
                .to_string_lossy()
                .starts_with("ingest_manifest_")
        })
        .unwrap();
    let text = fs::read_to_string(manifest.path()).unwrap();
    assert!(
        text.contains("my_film"),
        "manifest must carry the project slug"
    );
}

#[test]
fn offload_restore_copies_verified_roll_to_new_root() {
    let tmp = tempfile::tempdir().unwrap();
    let source_card = tmp.path().join("card");
    write_file(
        &source_card.join("CLIP/B_CAM_0001.MXF"),
        b"camera media payload",
    );
    let backup = tmp.path().join("backup").join("DEMO_FILM");
    let restored = tmp.path().join("restored").join("DEMO_FILM");
    let shootday = "20260618_EP101_Day01_MU";
    let roll = "B_CAM_A001";

    offload::ingest(&offload::IngestRequest {
        root: backup.clone(),
        root2: None,
        shootday: shootday.into(),
        camera: "B_CAM".into(),
        roll: Some(roll.into()),
        source: source_card,
        layout: "netflix-fi".into(),
        media_kind: "camera".into(),
        dry_run: false,
        overwrite: false,
        parallel_destinations: false,
        verify_source: false,
        no_resume: false,
        project: Default::default(),
    })
    .unwrap();
    let source_roll = backup.join(format!("01_PRODUCTION/{shootday}/Camera_Media/{roll}"));
    ascmhl::create(&source_roll, roll, None, false, None, None, None).unwrap();

    let summary = offload::restore(&offload::RestoreRequest {
        source_root: backup.clone(),
        dest_root: restored.clone(),
        shootday: shootday.into(),
        roll: roll.into(),
        layout: "netflix-fi".into(),
        media_kind: "camera".into(),
        overwrite: false,
        project: Default::default(),
    })
    .unwrap();

    assert_eq!(summary.source_verify.ok, 1);
    assert_eq!(summary.dest_verify.ok, 1);
    assert!(summary.copied >= 5, "roll + three checksum files + MHL");
    let restored_roll = restored.join(format!("01_PRODUCTION/{shootday}/Camera_Media/{roll}"));
    assert_eq!(
        fs::read(restored_roll.join("CLIP/B_CAM_0001.MXF")).unwrap(),
        b"camera media payload"
    );
    assert!(restored_roll.join(format!("ascmhl/{roll}.mhl")).exists());
    for algo in ["xxh64", "md5", "sha1"] {
        assert!(restored
            .join(format!(
                "01_PRODUCTION/{shootday}/Reports/DIT/checksums/{roll}_checksum_{algo}.txt"
            ))
            .exists());
    }
    let verify =
        offload::verify(&LayoutSpec::default(), &restored, shootday, roll, "camera").unwrap();
    assert_eq!(verify.ok, 1);
    assert_eq!(verify.missing, 0);
    assert_eq!(verify.mismatch, 0);
    assert_eq!(verify.extra, 0);
}

#[test]
fn offload_restore_refuses_unverified_source() {
    let tmp = tempfile::tempdir().unwrap();
    let backup = tmp.path().join("backup").join("DEMO_FILM");
    let restored = tmp.path().join("restored").join("DEMO_FILM");
    let shootday = "20260618_EP101_Day01_MU";
    let roll = "B_CAM_A001";
    write_file(
        &backup.join(format!(
            "01_PRODUCTION/{shootday}/Camera_Media/{roll}/CLIP/B_CAM_0001.MXF"
        )),
        b"camera media payload",
    );

    let err = offload::restore(&offload::RestoreRequest {
        source_root: backup,
        dest_root: restored,
        shootday: shootday.into(),
        roll: roll.into(),
        layout: "netflix-fi".into(),
        media_kind: "camera".into(),
        overwrite: false,
        project: Default::default(),
    })
    .unwrap_err();

    assert!(err.0.contains("source roll no verifica"), "{}", err.0);
    assert!(err.0.contains("no hay checksum"), "{}", err.0);
}

#[test]
fn offload_restore_refuses_different_existing_destination_without_overwrite() {
    let tmp = tempfile::tempdir().unwrap();
    let source_card = tmp.path().join("card");
    write_file(
        &source_card.join("CLIP/B_CAM_0001.MXF"),
        b"camera media payload",
    );
    let backup = tmp.path().join("backup").join("DEMO_FILM");
    let restored = tmp.path().join("restored").join("DEMO_FILM");
    let shootday = "20260618_EP101_Day01_MU";
    let roll = "B_CAM_A001";

    offload::ingest(&offload::IngestRequest {
        root: backup.clone(),
        root2: None,
        shootday: shootday.into(),
        camera: "B_CAM".into(),
        roll: Some(roll.into()),
        source: source_card,
        layout: "netflix-fi".into(),
        media_kind: "camera".into(),
        dry_run: false,
        overwrite: false,
        parallel_destinations: false,
        verify_source: false,
        no_resume: false,
        project: Default::default(),
    })
    .unwrap();
    let conflicting = restored.join(format!(
        "01_PRODUCTION/{shootday}/Camera_Media/{roll}/CLIP/B_CAM_0001.MXF"
    ));
    write_file(&conflicting, b"partial wrong bytes");

    let err = offload::restore(&offload::RestoreRequest {
        source_root: backup,
        dest_root: restored,
        shootday: shootday.into(),
        roll: roll.into(),
        layout: "netflix-fi".into(),
        media_kind: "camera".into(),
        overwrite: false,
        project: Default::default(),
    })
    .unwrap_err();

    assert!(
        err.0.contains("existe distinto; usa --overwrite"),
        "{}",
        err.0
    );
    assert_eq!(fs::read(conflicting).unwrap(), b"partial wrong bytes");
}

#[test]
fn offload_restore_cli_roundtrip() {
    let bin = env!("CARGO_BIN_EXE_onset-offload");
    let tmp = tempfile::tempdir().unwrap();
    let source_card = tmp.path().join("card");
    write_file(
        &source_card.join("CLIP/B_CAM_0001.MXF"),
        b"camera media payload",
    );
    let backup = tmp.path().join("backup").join("DEMO_FILM");
    let restored = tmp.path().join("restored").join("DEMO_FILM");
    let shootday = "20260618_EP101_Day01_MU";
    let roll = "B_CAM_A001";

    offload::ingest(&offload::IngestRequest {
        root: backup.clone(),
        root2: None,
        shootday: shootday.into(),
        camera: "B_CAM".into(),
        roll: Some(roll.into()),
        source: source_card,
        layout: "netflix-fi".into(),
        media_kind: "camera".into(),
        dry_run: false,
        overwrite: false,
        parallel_destinations: false,
        verify_source: false,
        no_resume: false,
        project: Default::default(),
    })
    .unwrap();

    let out = Command::new(bin)
        .args([
            "offload",
            "restore",
            "--source-root",
            backup.to_str().unwrap(),
            "--dest-root",
            restored.to_str().unwrap(),
            "--shootday",
            shootday,
            "--roll",
            roll,
        ])
        .output()
        .unwrap();
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(out.status.success(), "{text}");
    assert!(text.contains("source OK: 1"), "{text}");
    assert!(text.contains("dest OK: 1"), "{text}");
    assert_eq!(
        fs::read(restored.join(format!(
            "01_PRODUCTION/{shootday}/Camera_Media/{roll}/CLIP/B_CAM_0001.MXF"
        )))
        .unwrap(),
        b"camera media payload"
    );
}

/// the Rust ingest's own re-ingest contract (
/// Rust only covered it via restore). Identical dest = skip; divergent dest =
/// loud per-file failure without --overwrite, and the dest is never rewritten.
#[test]
fn offload_reingest_skips_identical_and_fails_different_without_overwrite() {
    let tmp = tempfile::tempdir().unwrap();
    let source = tmp.path().join("card");
    mkdirs(&source.join("CLIP"));
    fs::write(source.join("CLIP/B_CAM_0001.MXF"), b"payload uno").unwrap();
    fs::write(source.join("CLIP/B_CAM_0002.MXF"), b"payload dos").unwrap();
    let primary = tmp.path().join("primary").join("DEMO_FILM");
    let request = |source: &std::path::Path| offload::IngestRequest {
        root: primary.clone(),
        root2: None,
        shootday: "20260608_EP101_Day01_MU".into(),
        camera: "B_CAM".into(),
        roll: Some("B_CAM_A001".into()),
        source: source.to_path_buf(),
        layout: "netflix-fi".into(),
        media_kind: "camera".into(),
        dry_run: false,
        overwrite: false,
        parallel_destinations: true,
        verify_source: false,
        no_resume: false,
        project: Default::default(),
    };

    let first = offload::ingest(&request(&source)).unwrap();
    assert_eq!((first.copied, first.skipped, first.failed), (2, 0, 0));

    // Re-ingest untouched: everything skips as "ya existe, hash ok".
    let rerun = offload::ingest(&request(&source)).unwrap();
    assert_eq!((rerun.copied, rerun.skipped, rerun.failed), (0, 2, 0));

    // Mutate one destination file (same size, different bytes — the partial/
    // corrupted-copy shape). Without --overwrite it must FAIL loudly, never
    // skip silently, and never rewrite the divergent destination.
    let dest = primary
        .join("01_PRODUCTION/20260608_EP101_Day01_MU/Camera_Media/B_CAM_A001/CLIP/B_CAM_0001.MXF");
    fs::write(&dest, b"payload MAL").unwrap();
    let diverged = offload::ingest(&request(&source)).unwrap();
    assert_eq!(diverged.failed, 1, "divergent dest must fail loudly");
    assert_eq!(diverged.skipped, 1);
    assert_eq!(fs::read(&dest).unwrap(), b"payload MAL", "dest untouched");
    let manifest_text = fs::read_to_string(diverged.manifests.last().unwrap()).unwrap();
    assert!(
        manifest_text.contains("existe distinto; usa --overwrite"),
        "{manifest_text}"
    );
}

/// the engine emits one `PROGRESO <json>` line per completed file
/// (at minimum) so the runner/GUI can show real bytes/MB-s/ETA instead of a
/// decorative fixed bar.
#[test]
fn offload_ingest_emits_progress_lines() {
    let bin = env!("CARGO_BIN_EXE_onset-offload");
    let tmp = tempfile::tempdir().unwrap();
    let source = tmp.path().join("card");
    write_file(&source.join("CLIP/B_CAM_0001.MXF"), b"payload one");
    write_file(
        &source.join("CLIP/B_CAM_0002.MXF"),
        b"payload two is a little longer than one",
    );
    write_file(&source.join("CLIP/B_CAM_0003.MXF"), b"payload three");
    let primary = tmp.path().join("primary").join("DEMO_FILM");

    let out = Command::new(bin)
        .args([
            "offload",
            "ingest",
            "--root",
            primary.to_str().unwrap(),
            "--shootday",
            "20260705_EP101_Day01_MU",
            "--camera",
            "B_CAM",
            "--roll",
            "B_CAM_A001",
            "--source",
            source.to_str().unwrap(),
        ])
        .env("ONSET_PROJECT", tmp.path().join("project.json"))
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout).to_string();
    assert!(
        out.status.success(),
        "{stdout}{}",
        String::from_utf8_lossy(&out.stderr)
    );

    let progress_lines: Vec<&str> = stdout
        .lines()
        .filter_map(|l| l.strip_prefix("PROGRESO "))
        .collect();
    assert!(
        progress_lines.len() >= 3,
        "expected >=3 PROGRESO lines, got {}:\n{stdout}",
        progress_lines.len()
    );

    let mut last_bytes_done: u64 = 0;
    let mut bytes_total: u64 = 0;
    for line in &progress_lines {
        let value: serde_json::Value =
            serde_json::from_str(line).unwrap_or_else(|e| panic!("invalid JSON ({e}): {line}"));
        let bytes_done = value["bytes_done"].as_u64().expect("bytes_done");
        assert!(
            bytes_done >= last_bytes_done,
            "bytes_done went backwards: {bytes_done} < {last_bytes_done}"
        );
        last_bytes_done = bytes_done;
        bytes_total = value["bytes_total"].as_u64().expect("bytes_total");
        assert_eq!(value["file_count"], 3);
    }
    assert_eq!(
        last_bytes_done, bytes_total,
        "final line must reach the total"
    );
    assert!(bytes_total > 0);
}

/// Auditoría B06 (2026-07-09): un MHL adversarial con `../outside.mxf`
/// hacía hash de un fichero fuera del roll y devolvía un digest válido.
/// Ahora validate_rel_path rechaza `..`, absolutos y prefijos Windows antes
/// del join.
#[test]
fn ascmhl_verify_rejects_path_traversal_in_mhl() {
    let tmp = tempfile::tempdir().unwrap();
    let roll_dir = tmp.path().join("ROLL");
    mkdirs(&roll_dir);
    // Un fichero "outside" que NO está dentro del roll.
    let outside = tmp.path().join("outside.mxf");
    fs::write(&outside, b"secret bytes").unwrap();

    // Crear un MHL válido primero para obtener el formato.
    fs::write(roll_dir.join("legit.mxf"), b"legit").unwrap();
    ascmhl::create(&roll_dir, "ROLL", None, false, None, None, None).unwrap();
    let mhl_path = roll_dir.join("ascmhl").join("ROLL.mhl");
    let mut xml = fs::read_to_string(&mhl_path).unwrap();

    // Inyectar una entrada con path traversal.
    let md5_outside = onset_offload::common::md5_file(&outside).unwrap();
    let traversal_entry = format!(
        "    <hash>\n      <path size=\"11\">../outside.mxf</path>\n      <md5 action=\"original\" hashdate=\"x\">{}</md5>\n    </hash>\n",
        md5_outside
    );
    xml = xml.replace("</hashes>", &format!("{traversal_entry}</hashes>"));
    fs::write(&mhl_path, xml).unwrap();

    let result = ascmhl::verify(&roll_dir, "ROLL", None);
    assert!(result.is_err(), "verify must reject path traversal");
    let err = result.err().unwrap().0;
    assert!(
        err.contains("path traversal") || err.contains(".."),
        "error must name the traversal: {err}"
    );
}

/// B06 parte 2: ruta absoluta en el MHL debe rechazarse.
#[test]
fn ascmhl_verify_rejects_absolute_path_in_mhl() {
    let tmp = tempfile::tempdir().unwrap();
    let roll_dir = tmp.path().join("ROLL");
    mkdirs(&roll_dir);
    fs::write(roll_dir.join("a.mxf"), b"aaa").unwrap();
    ascmhl::create(&roll_dir, "ROLL", None, false, None, None, None).unwrap();
    let mhl_path = roll_dir.join("ascmhl").join("ROLL.mhl");
    let mut xml = fs::read_to_string(&mhl_path).unwrap();

    let abs_entry = "    <hash>\n      <path size=\"3\">/etc/passwd</path>\n      <md5 action=\"original\" hashdate=\"x\">deadbeef</md5>\n    </hash>\n";
    xml = xml.replace("</hashes>", &format!("{abs_entry}</hashes>"));
    fs::write(&mhl_path, xml).unwrap();

    let result = ascmhl::verify(&roll_dir, "ROLL", None);
    assert!(result.is_err(), "verify must reject absolute path");
}

/// B06 parte 3: el checksum de offload.rs también debe rechazar `../`.
#[test]
fn offload_verify_rejects_path_traversal_in_checksum() {
    let tmp = tempfile::tempdir().unwrap();
    let layout = LayoutSpec::default();
    let root = tmp.path().join("DISK1");
    let roll_dir = onset_offload::offload::camera_ocf_dir(
        &layout,
        &root,
        "20260617_EP101_Day01_MU",
        "netflix-fi",
        Some("C1_A001"),
        "camera",
    )
    .unwrap();
    fs::create_dir_all(&roll_dir).unwrap();
    fs::write(roll_dir.join("a.mxf"), b"aaa").unwrap();

    // Un fichero fuera del roll.
    let outside = tmp.path().join("outside.mxf");
    fs::write(&outside, b"secret").unwrap();

    // Escribir un checksum con path traversal.
    let md5_outside = onset_offload::common::md5_file(&outside).unwrap();
    let checksum_path = onset_offload::offload::checksum_path(
        &layout,
        &root,
        "20260617_EP101_Day01_MU",
        "C1_A001",
        "md5",
    );
    fs::create_dir_all(checksum_path.parent().unwrap()).unwrap();
    fs::write(
        &checksum_path,
        format!(
            "{}  ../outside.mxf\n{}  a.mxf\n",
            md5_outside,
            onset_offload::common::md5_file(&roll_dir.join("a.mxf")).unwrap()
        ),
    )
    .unwrap();

    let result = offload::verify(
        &layout,
        &root,
        "20260617_EP101_Day01_MU",
        "C1_A001",
        "camera",
    );
    assert!(
        result.is_err(),
        "offload verify must reject path traversal: {:?}",
        result
    );
    let err = result.unwrap_err().0;
    assert!(
        err.contains("path traversal") || err.contains(".."),
        "error must name the traversal: {err}"
    );
}

/// Wave 2 RED: an in-roll symlink pointing to an external file with identical
/// bytes must fail ascmhl::verify. The verifier currently hashes through the
/// link and reports OK because the digest matches.
#[cfg(unix)]
#[test]
fn ascmhl_verify_fails_on_in_roll_symlink_to_external_file() {
    use std::os::unix::fs::symlink;
    let tmp = tempfile::tempdir().unwrap();
    let roll_dir = tmp.path().join("ROLL");
    mkdirs(&roll_dir);
    fs::write(roll_dir.join("clip.mxf"), b"identical bytes").unwrap();
    ascmhl::create(&roll_dir, "ROLL", None, false, None, None, None).unwrap();

    // Replace the real file with a symlink to an external file with the same content.
    let external = tmp.path().join("outside.mxf");
    fs::write(&external, b"identical bytes").unwrap();
    fs::remove_file(roll_dir.join("clip.mxf")).unwrap();
    symlink(&external, roll_dir.join("clip.mxf")).unwrap();

    let result = ascmhl::verify(&roll_dir, "ROLL", None);
    assert!(
        result.is_err(),
        "ascmhl::verify must reject an in-roll symlink to an external file"
    );
    let err = result.err().unwrap().0;
    assert!(
        err.contains("symlink") || err.contains("link"),
        "error must name the symlink: {err}"
    );
}
