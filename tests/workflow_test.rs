//.
use std::fs;
use std::path::Path;

use onset_offload::project::{LayoutSpec, RollGrammar};
use onset_offload::sync;
use onset_offload::workflow;

fn custom_layout() -> LayoutSpec {
    LayoutSpec {
        production_dir: "01_FOOTAGE".into(),
        dailies_dir: "DAILIES".into(),
        reports_dir: "REPORTS".into(),
        camera_media_dir: "OCF".into(),
        sound_media_dir: "AUDIO".into(),
    }
}

fn mkdirs(path: &Path) {
    fs::create_dir_all(path).unwrap();
}

#[test]
fn workflow_sound_roll_dir_uses_sound_media() {
    let path = workflow::production_roll_dir(
        &LayoutSpec::default(),
        Path::new("/Volumes/Primary/DEMO_FILM"),
        "20260608_EP101_Day01_MU",
        "S001",
        "sound",
    );
    assert!(path.ends_with(std::path::Path::new(
        "01_PRODUCTION/20260608_EP101_Day01_MU/Sound_Media/S001"
    )));
}

#[test]
fn workflow_next_roll_sound_uses_s_numbering() {
    let tmp = tempfile::tempdir().unwrap();
    let shootday = "20260608_EP101_Day01_MU";
    mkdirs(
        &tmp.path()
            .join("01_PRODUCTION")
            .join(shootday)
            .join("Sound_Media")
            .join("S001"),
    );

    assert_eq!(
        workflow::next_roll(
            &LayoutSpec::default(),
            &RollGrammar::default(),
            tmp.path(),
            shootday,
            "SOUND",
            &[],
            "sound"
        ),
        "S002"
    );
}

#[test]
fn workflow_next_roll_camera_counts_across_roots() {
    let tmp = tempfile::tempdir().unwrap();
    let shootday = "20260608_EP101_Day01_MU";
    let primary = tmp.path().join("primary");
    let backup = tmp.path().join("backup");
    mkdirs(
        &primary
            .join("01_PRODUCTION")
            .join(shootday)
            .join("Camera_Media")
            .join("B_CAM_A001"),
    );
    mkdirs(
        &backup
            .join("01_PRODUCTION")
            .join(shootday)
            .join("Camera_Media")
            .join("B_CAM_A002"),
    );

    assert_eq!(
        workflow::next_roll(
            &LayoutSpec::default(),
            &RollGrammar::default(),
            &primary,
            shootday,
            "B_CAM",
            std::slice::from_ref(&backup),
            "camera"
        ),
        "B_CAM_A003"
    );
}

#[test]
fn shootday_slug_matches_python_format() {
    let slug = workflow::shootday_slug("2026-06-08", "EP101", "Day01", "MU").unwrap();
    assert_eq!(slug, "20260608_EP101_Day01_MU");
    assert!(workflow::shootday_slug("06/08/2026", "EP101", "Day01", "MU").is_err());
}

fn write_media_tree(root: &Path, shootday: &str) {
    let camera_a = root
        .join("01_PRODUCTION")
        .join(shootday)
        .join("Camera_Media")
        .join("A_CAM_A001");
    let camera_a2 = root
        .join("01_PRODUCTION")
        .join(shootday)
        .join("Camera_Media")
        .join("A_CAM_A002");
    let camera_b = root
        .join("01_PRODUCTION")
        .join(shootday)
        .join("Camera_Media")
        .join("B_CAM_A001");
    let sound = root
        .join("01_PRODUCTION")
        .join(shootday)
        .join("Sound_Media")
        .join("S001");
    for dir in [&camera_a, &camera_a2, &camera_b, &sound] {
        mkdirs(dir);
    }
    fs::write(camera_a.join("A_CAM_0001.MXF"), b"camera").unwrap();
    fs::write(camera_a2.join("A_CAM_0002.MXF"), b"camera").unwrap();
    fs::write(camera_b.join("B_CAM_0001.MXF"), b"camera").unwrap();
    fs::write(sound.join("833_SD1_T001.WAV"), b"sound").unwrap();
}

#[test]
fn day_sync_prep_generates_csv_report_and_xml_for_primary_and_backup() {
    let tmp = tempfile::tempdir().unwrap();
    let shootday = "20260608_EP101_Day01_MU";
    let primary = tmp.path().join("primary").join("DEMO_FILM");
    let backup = tmp.path().join("backup").join("DEMO_FILM");
    write_media_tree(&primary, shootday);
    write_media_tree(&backup, shootday);

    for root in [&primary, &backup] {
        sync::write_sync_package(&LayoutSpec::default(), root, shootday, "25").unwrap();
        let sync_dir = root.join("02_DAILIES").join(shootday).join("SYNC");
        let csv_path = sync_dir.join(format!("{shootday}_sync_sources.csv"));
        let report_path = sync_dir.join(format!("{shootday}_sync_prep_report.md"));
        let xml_path = sync_dir.join(format!("{shootday}_sync_input.xml"));
        assert!(csv_path.exists());
        assert!(report_path.exists());

        let csv_text = fs::read_to_string(&csv_path).unwrap();
        let mut reader = csv::Reader::from_reader(csv_text.as_bytes());
        let headers = reader.headers().unwrap().clone();
        let rows: Vec<Vec<String>> = reader
            .records()
            .map(|r| r.unwrap().iter().map(|s| s.to_string()).collect())
            .collect();
        let col = |name: &str| headers.iter().position(|h| h == name).unwrap();
        let media_kinds: Vec<&str> = rows.iter().map(|r| r[col("media_kind")].as_str()).collect();
        assert_eq!(media_kinds, ["camera", "camera", "camera", "sound"]);
        let rolls: std::collections::BTreeSet<&str> =
            rows.iter().map(|r| r[col("roll")].as_str()).collect();
        assert_eq!(
            rolls,
            ["A_CAM_A001", "A_CAM_A002", "B_CAM_A001", "S001"]
                .into_iter()
                .collect()
        );
        let tracks: Vec<&str> = rows.iter().map(|r| r[col("track")].as_str()).collect();
        assert_eq!(tracks, ["A_CAM", "A_CAM", "B_CAM", "SOUND"]);
        assert!(rows
            .iter()
            .all(|r| r[col("path")].contains("01_PRODUCTION")));

        let xml_text = fs::read_to_string(&xml_path).unwrap();
        assert!(xml_text.contains("<!DOCTYPE xmeml>"));
        let doc = roxmltree::Document::parse_with_options(
            &xml_text,
            roxmltree::ParsingOptions {
                allow_dtd: true,
                ..Default::default()
            },
        )
        .unwrap();
        let urls: Vec<_> = doc
            .descendants()
            .filter(|n| n.has_tag_name("pathurl"))
            .filter_map(|n| n.text())
            .collect();
        for row in &rows {
            let path = Path::new(&row[col("path")]);
            assert!(path.starts_with(root));
            let uri = onset_offload::common::path_uri(path);
            assert!(urls.contains(&uri.as_str()), "missing media URI {uri}");
        }
        let video = doc.descendants().find(|n| n.has_tag_name("video")).unwrap();
        let video_tracks: Vec<_> = video
            .children()
            .filter(|n| n.has_tag_name("track"))
            .collect();
        // One video track per camera (A_CAM, B_CAM), sorted by name.
        assert_eq!(video_tracks.len(), 2);
        // Validated grammar: tracks carry no <name> element.
        assert!(video_tracks
            .iter()
            .all(|t| t.children().find(|c| c.has_tag_name("name")).is_none()));
        // First track (A_CAM) holds its two clips.
        assert_eq!(
            video_tracks[0]
                .children()
                .filter(|n| n.has_tag_name("clipitem"))
                .count(),
            2
        );
        // Fake media has no audio streams -> one sound channel track, no camera audio.
        let audio = doc.descendants().find(|n| n.has_tag_name("audio")).unwrap();
        assert_eq!(
            audio.children().filter(|n| n.has_tag_name("track")).count(),
            1
        );

        let report = fs::read_to_string(&report_path).unwrap();
        assert!(!report.contains("No camera media found"));
    }
}

#[test]
fn day_sync_prep_warns_when_sound_missing() {
    let tmp = tempfile::tempdir().unwrap();
    let shootday = "20260608_EP101_Day01_MU";
    let camera = tmp
        .path()
        .join("01_PRODUCTION")
        .join(shootday)
        .join("Camera_Media")
        .join("B_CAM_A001");
    mkdirs(&camera);
    fs::write(camera.join("B_CAM_0001.MXF"), b"camera").unwrap();

    sync::write_sync_package(&LayoutSpec::default(), tmp.path(), shootday, "25").unwrap();

    let report = tmp
        .path()
        .join("02_DAILIES")
        .join(shootday)
        .join("SYNC")
        .join(format!("{shootday}_sync_prep_report.md"));
    assert!(fs::read_to_string(report)
        .unwrap()
        .contains("No sound media found"));
}

#[test]
fn day_sync_prep_warns_when_camera_missing() {
    let tmp = tempfile::tempdir().unwrap();
    let shootday = "20260608_EP101_Day01_MU";
    let sound = tmp
        .path()
        .join("01_PRODUCTION")
        .join(shootday)
        .join("Sound_Media")
        .join("S001");
    mkdirs(&sound);
    fs::write(sound.join("833_SD1_T001.WAV"), b"sound").unwrap();

    sync::write_sync_package(&LayoutSpec::default(), tmp.path(), shootday, "25").unwrap();

    let report = tmp
        .path()
        .join("02_DAILIES")
        .join(shootday)
        .join("SYNC")
        .join(format!("{shootday}_sync_prep_report.md"));
    assert!(fs::read_to_string(report)
        .unwrap()
        .contains("No camera media found"));
}

#[test]
fn sync_track_name_groups_rolls_by_camera() {
    assert_eq!(sync::sync_track_name("camera", "A_CAM_A001"), "A_CAM");
    assert_eq!(sync::sync_track_name("camera", "DRONE_A007"), "DRONE");
    assert_eq!(sync::sync_track_name("camera", "WEIRD"), "WEIRD");
    assert_eq!(sync::sync_track_name("sound", "S001"), "SOUND");
}

#[test]
fn build_plan_resolves_auto_roll_and_dual_output_dirs() {
    let tmp = tempfile::tempdir().unwrap();
    let shootday = "20260608_EP101_Day01_MU";
    let primary = tmp.path().join("primary").join("DEMO_FILM");
    let backup = tmp.path().join("backup").join("DEMO_FILM");
    mkdirs(
        &primary
            .join("01_PRODUCTION")
            .join(shootday)
            .join("Camera_Media")
            .join("A_CAM_A001"),
    );
    mkdirs(&backup);

    let plan = workflow::build_plan(
        &primary.to_string_lossy(),
        Some(&backup.to_string_lossy()),
        "2026-06-08",
        "EP101",
        "Day01",
        "MU",
        "camera",
        "A_CAM",
        "auto",
        None,
        false,
        &RollGrammar::default(),
        &LayoutSpec::default(),
    )
    .unwrap();

    assert_eq!(plan["shootday"], shootday);
    assert_eq!(plan["media_kind"], "camera");
    assert_eq!(plan["roll"], "A_CAM_A002");
    let roots = plan["roots"].as_array().unwrap();
    let roles: Vec<&str> = roots.iter().map(|r| r["role"].as_str().unwrap()).collect();
    assert_eq!(roles, ["primary", "backup"]);
    for root in roots {
        assert!(Path::new(root["roll_dir"].as_str().unwrap())
            .ends_with(format!("01_PRODUCTION/{shootday}/Camera_Media/A_CAM_A002")));
        assert_eq!(root["exists"], true);
    }
    assert!(Path::new(roots[0]["sync_dir"].as_str().unwrap())
        .ends_with(format!("02_DAILIES/{shootday}/SYNC")));
}

#[test]
fn build_plan_flags_unmounted_root_and_keeps_explicit_sound_roll() {
    let tmp = tempfile::tempdir().unwrap();
    let primary = tmp.path().join("primary").join("DEMO_FILM"); // not created

    let plan = workflow::build_plan(
        &primary.to_string_lossy(),
        None,
        "2026-06-08",
        "EP101",
        "Day01",
        "MU",
        "sound",
        "SOUND",
        "S007",
        None,
        false,
        &RollGrammar::default(),
        &LayoutSpec::default(),
    )
    .unwrap();

    assert_eq!(plan["roll"], "S007");
    let roots = plan["roots"].as_array().unwrap();
    assert_eq!(roots.len(), 1);
    assert_eq!(roots[0]["role"], "primary");
    assert_eq!(roots[0]["exists"], false);
    assert!(Path::new(roots[0]["roll_dir"].as_str().unwrap())
        .ends_with("01_PRODUCTION/20260608_EP101_Day01_MU/Sound_Media/S007"));
}

#[test]
fn build_plan_reports_free_space_and_fit() {
    // With a source, the plan must report card size and per-root free space so the
    // operator sees whether the card fits before ingesting (roadmap 15.1).
    let tmp = tempfile::tempdir().unwrap();
    let source = tmp.path().join("card");
    mkdirs(&source);
    fs::write(source.join("A001_C001.mxf"), vec![0u8; 4096]).unwrap();
    let root = tmp.path().join("primary").join("DEMO_FILM");
    mkdirs(&root);

    let plan = workflow::build_plan(
        &root.to_string_lossy(),
        None,
        "2026-06-17",
        "EP101",
        "Day01",
        "MU",
        "camera",
        "B_CAM",
        "auto",
        Some(&source.to_string_lossy()),
        false,
        &RollGrammar::default(),
        &LayoutSpec::default(),
    )
    .unwrap();

    assert!(plan["source_bytes"].as_u64().unwrap() >= 4096);
    assert!(plan["source_gb"].as_f64().is_some());
    let r0 = &plan["roots"][0];
    assert!(
        r0["free_bytes"].as_u64().is_some(),
        "free_bytes missing: {r0}"
    );
    assert_eq!(
        r0["fits_source"], true,
        "tiny card must fit a real disk: {r0}"
    );
}

#[test]
fn fat32_per_file_cap_verdict_is_pure_and_case_insensitive() {
    // FAT32/msdos caps a single file at 4 GiB - 1; a camera clip
    // over that is a guaranteed mid-copy failure. The verdict is a pure
    // function (fstype + size), deliberately separated from the statfs
    // syscall, so this test never needs a real FAT32 mount.
    const FAT32_CAP: u64 = 4 * 1024 * 1024 * 1024 - 1;
    for fstype in ["msdos", "MSDOS", "fat32", "vfat", "fat"] {
        assert_eq!(
            workflow::fs_max_file_bytes(fstype),
            Some(FAT32_CAP),
            "{fstype} must carry the FAT32 cap"
        );
        assert!(
            workflow::fs_supports_file_size(fstype, FAT32_CAP),
            "{fstype}: a file at the cap fits"
        );
        assert!(
            !workflow::fs_supports_file_size(fstype, FAT32_CAP + 1),
            "{fstype}: a file over the cap must not fit"
        );
    }
    for fstype in ["apfs", "exfat", "hfs", "ntfs", "smbfs", ""] {
        assert_eq!(
            workflow::fs_max_file_bytes(fstype),
            None,
            "{fstype} has no practical per-file cap"
        );
        assert!(
            workflow::fs_supports_file_size(fstype, u64::MAX),
            "{fstype}: no cap means everything fits"
        );
    }
}

#[test]
fn build_plan_reports_fstype_and_largest_file_fit_per_root() {
    // the plan carries the source's largest file and, per root,
    // the destination fstype plus whether that file fits its per-file cap.
    // A dev tempdir sits on a capless filesystem (apfs/ext4), so the verdict
    // here is always "fits" — the FAT32 branch is covered by the pure test.
    let tmp = tempfile::tempdir().unwrap();
    let source = tmp.path().join("card");
    mkdirs(&source);
    fs::write(source.join("A001_C001.mxf"), vec![0u8; 4096]).unwrap();
    fs::write(source.join("A001_C002.mxf"), vec![0u8; 8192]).unwrap();
    let root = tmp.path().join("primary").join("DEMO_FILM");
    mkdirs(&root);

    let plan = workflow::build_plan(
        &root.to_string_lossy(),
        None,
        "2026-06-17",
        "EP101",
        "Day01",
        "MU",
        "camera",
        "B_CAM",
        "auto",
        Some(&source.to_string_lossy()),
        false,
        &RollGrammar::default(),
        &LayoutSpec::default(),
    )
    .unwrap();

    assert_eq!(plan["largest_file_bytes"].as_u64(), Some(8192));
    assert!(plan["largest_file_gb"].as_f64().is_some());
    #[cfg(target_os = "macos")]
    {
        let r0 = &plan["roots"][0];
        assert!(
            r0["fstype"].as_str().is_some_and(|s| !s.is_empty()),
            "fstype missing: {r0}"
        );
        assert_eq!(
            r0["largest_file_fits"], true,
            "capless dev fs must fit the largest file: {r0}"
        );
    }
}

#[test]
fn card_structure_detection_flags_each_marker_and_ignores_project_roots() {
    // a DESTINATION that looks like a camera card (DCIM, XDROOT,
    // PRIVATE/M4ROOT, CLIP, *.RDC) almost always means the operator swapped
    // source and destination. Detection is top-level (cheap, runs on every
    // plan recompute) and case-insensitive (FAT cards).
    let tmp = tempfile::tempdir().unwrap();

    let clean = tmp.path().join("clean").join("DEMO_FILM");
    mkdirs(&clean.join("01_PRODUCTION"));
    assert_eq!(workflow::dir_card_structure(&clean), None);

    // The marker now carries the identified vendor (card-signatures table);
    // vendor-neutral hits stay bare.
    let dcim = tmp.path().join("card_DCIM");
    mkdirs(&dcim.join("DCIM"));
    assert_eq!(
        workflow::dir_card_structure(&dcim).as_deref(),
        Some("DCIM"),
        "bare DCIM must be detected"
    );
    let xdroot = tmp.path().join("card_XDROOT");
    mkdirs(&xdroot.join("XDROOT"));
    assert_eq!(
        workflow::dir_card_structure(&xdroot).as_deref(),
        Some("XDROOT · Sony XAVC/XDCAM"),
        "XDROOT must be detected and named"
    );
    // A top-level CLIP dir is too weak to IDENTIFY a card but still smells
    // like reversed roles — kept as a bare warning marker.
    let clip = tmp.path().join("card_CLIP");
    mkdirs(&clip.join("CLIP"));
    assert_eq!(
        workflow::dir_card_structure(&clip).as_deref(),
        Some("CLIP"),
        "weak CLIP marker must be kept for the destination warning"
    );

    let lowercase = tmp.path().join("card_lower");
    mkdirs(&lowercase.join("dcim"));
    assert_eq!(
        workflow::dir_card_structure(&lowercase).as_deref(),
        Some("dcim"),
        "detection must be case-insensitive (marker keeps the real name)"
    );

    let sony = tmp.path().join("card_sony");
    mkdirs(&sony.join("PRIVATE").join("M4ROOT"));
    assert_eq!(
        workflow::dir_card_structure(&sony).as_deref(),
        Some("PRIVATE/M4ROOT · Sony XAVC S"),
        "Sony PRIVATE/M4ROOT must be detected one level deep"
    );

    let red = tmp.path().join("card_red");
    mkdirs(&red.join("A001_C001.RDC"));
    assert_eq!(
        workflow::dir_card_structure(&red).as_deref(),
        Some("A001_C001.RDC · RED REDCODE"),
        "a RED .RDC clip folder must be detected"
    );

    // PRIVATE alone (no M4ROOT) is not enough — no false alarm.
    let private_only = tmp.path().join("card_private");
    mkdirs(&private_only.join("PRIVATE"));
    assert_eq!(workflow::dir_card_structure(&private_only), None);
}

#[test]
fn build_plan_identifies_the_source_card() {
    // Card-signatures follow-up: the plan names WHOSE card the source is
    // ("Sony · XAVC S") before a byte is copied, so a wrong card is caught
    // at a glance. Identification is information, never a gate.
    let tmp = tempfile::tempdir().unwrap();
    let source = tmp.path().join("CARD_A015");
    mkdirs(&source.join("PRIVATE").join("M4ROOT").join("CLIP"));
    fs::write(
        source
            .join("PRIVATE")
            .join("M4ROOT")
            .join("CLIP")
            .join("C0001.MP4"),
        vec![0u8; 4096],
    )
    .unwrap();
    let root = tmp.path().join("primary").join("DEMO_FILM");
    mkdirs(&root);

    let plan = workflow::build_plan(
        &root.to_string_lossy(),
        None,
        "2026-06-17",
        "EP101",
        "Day01",
        "MU",
        "camera",
        "B_CAM",
        "auto",
        Some(&source.to_string_lossy()),
        false,
        &RollGrammar::default(),
        &LayoutSpec::default(),
    )
    .unwrap();

    assert_eq!(
        plan["source_card"]["label"], "Sony · XAVC S",
        "source card label missing: {}",
        plan["source_card"]
    );
    assert_eq!(plan["source_card"]["marker"], "PRIVATE/M4ROOT");

    // A plain folder source carries no identification at all.
    let folder = tmp.path().join("folder_source");
    mkdirs(&folder);
    fs::write(folder.join("A001_C001.mxf"), vec![0u8; 64]).unwrap();
    let plan = workflow::build_plan(
        &root.to_string_lossy(),
        None,
        "2026-06-17",
        "EP101",
        "Day01",
        "MU",
        "camera",
        "B_CAM",
        "auto",
        Some(&folder.to_string_lossy()),
        false,
        &RollGrammar::default(),
        &LayoutSpec::default(),
    )
    .unwrap();
    assert!(
        plan.get("source_card").is_none(),
        "plain folder must not identify: {}",
        plan["source_card"]
    );
}

#[test]
fn build_plan_warns_when_source_is_the_interior_of_a_card() {
    // Garantía #1: ingesting PRIVATE/M4ROOT/CLIP copies the MP4s verified
    // and silently leaves the XML sidecars/proxies on a card that then gets
    // formatted. The plan must warn BEFORE, naming the card root.
    let tmp = tempfile::tempdir().unwrap();
    let card = tmp.path().join("SONY_CARD");
    mkdirs(&card.join("PRIVATE").join("M4ROOT").join("CLIP"));
    fs::write(
        card.join("PRIVATE")
            .join("M4ROOT")
            .join("CLIP")
            .join("C0001.MP4"),
        vec![0u8; 64],
    )
    .unwrap();
    let root = tmp.path().join("primary").join("DEMO_FILM");
    mkdirs(&root);

    let source = card.join("PRIVATE").join("M4ROOT").join("CLIP");
    let plan = workflow::build_plan(
        &root.to_string_lossy(),
        None,
        "2026-06-17",
        "EP101",
        "Day01",
        "MU",
        "camera",
        "B_CAM",
        "auto",
        Some(&source.to_string_lossy()),
        false,
        &RollGrammar::default(),
        &LayoutSpec::default(),
    )
    .unwrap();

    let inside = &plan["source_inside_card"];
    assert_eq!(
        inside["label"], "Sony · XAVC S",
        "interior warning missing: {inside}"
    );
    assert_eq!(
        inside["card_root"],
        card.to_string_lossy().to_string(),
        "interior warning must name the card root: {inside}"
    );
    // The card ROOT as source carries no interior warning.
    let plan = workflow::build_plan(
        &root.to_string_lossy(),
        None,
        "2026-06-17",
        "EP101",
        "Day01",
        "MU",
        "camera",
        "B_CAM",
        "auto",
        Some(&card.to_string_lossy()),
        false,
        &RollGrammar::default(),
        &LayoutSpec::default(),
    )
    .unwrap();
    assert!(
        plan.get("source_inside_card").is_none(),
        "card root must not flag as interior"
    );
}

#[test]
fn destination_card_structure_names_the_vendor_signatures() {
    // C4 reinforced by the signature table: BPAV (Sony XDCAM EX) and
    // LASTCLIP.TXT (Panasonic P2) now also flag a card-looking DESTINATION,
    // and the marker carries the vendor for the warning text.
    let tmp = tempfile::tempdir().unwrap();

    let sony = tmp.path().join("sony_ex");
    mkdirs(&sony.join("BPAV"));
    assert_eq!(
        workflow::dir_card_structure(&sony).as_deref(),
        Some("BPAV · Sony XDCAM EX"),
    );

    let p2 = tmp.path().join("p2");
    mkdirs(&p2);
    fs::write(p2.join("LASTCLIP.TXT"), b"x").unwrap();
    assert_eq!(
        workflow::dir_card_structure(&p2).as_deref(),
        Some("LASTCLIP.TXT · Panasonic P2"),
    );
}

#[test]
fn build_plan_warns_when_destination_looks_like_a_camera_card() {
    // the plan carries the marker per root; a warning, never a
    // block — fits/free-space reporting must be unaffected.
    let tmp = tempfile::tempdir().unwrap();
    let source = tmp.path().join("folder_source");
    mkdirs(&source);
    fs::write(source.join("A001_C001.mxf"), vec![0u8; 4096]).unwrap();
    let root = tmp.path().join("CARD_A015");
    mkdirs(&root.join("DCIM"));

    let plan = workflow::build_plan(
        &root.to_string_lossy(),
        None,
        "2026-06-17",
        "EP101",
        "Day01",
        "MU",
        "camera",
        "B_CAM",
        "auto",
        Some(&source.to_string_lossy()),
        false,
        &RollGrammar::default(),
        &LayoutSpec::default(),
    )
    .unwrap();

    let r0 = &plan["roots"][0];
    assert_eq!(
        r0["card_structure"], "DCIM",
        "destination card structure missing: {r0}"
    );
    assert_eq!(r0["exists"], true, "aviso, no bloqueo: {r0}");
}

#[test]
fn day_sync_prep_ignores_appledouble_files() {
    let tmp = tempfile::tempdir().unwrap();
    let shootday = "20260611_EP101_DayXF_MU";
    let camera = tmp
        .path()
        .join("01_PRODUCTION")
        .join(shootday)
        .join("Camera_Media")
        .join("B_CAM_A001");
    let sound = tmp
        .path()
        .join("01_PRODUCTION")
        .join(shootday)
        .join("Sound_Media")
        .join("S001");
    mkdirs(&camera);
    mkdirs(&sound);
    fs::write(camera.join("B_CAM_0001.MXF"), b"camera").unwrap();
    fs::write(camera.join("._B_CAM_0001.MXF"), b"appledouble junk").unwrap();
    fs::write(sound.join("833_SD1_T001.WAV"), b"sound").unwrap();
    fs::write(sound.join("._833_SD1_T001.WAV"), b"appledouble junk").unwrap();

    let (rows, _warnings) =
        sync::collect_sync_sources(&LayoutSpec::default(), tmp.path(), shootday);

    let filenames: Vec<&str> = rows.iter().map(|row| row.filename.as_str()).collect();
    assert_eq!(filenames, ["B_CAM_0001.MXF", "833_SD1_T001.WAV"]);
}

#[test]
fn day_sync_prep_ignores_sony_sub_clips() {
    let tmp = tempfile::tempdir().unwrap();
    let shootday = "20260611_EP101_DaySub_MU";
    let roll = tmp
        .path()
        .join("01_PRODUCTION")
        .join(shootday)
        .join("Camera_Media")
        .join("A_CAM_A001");
    mkdirs(&roll.join("XDROOT").join("Clip"));
    mkdirs(&roll.join("XDROOT").join("Sub"));
    fs::write(
        roll.join("XDROOT").join("Clip").join("A_CAM_0001.MXF"),
        b"primary",
    )
    .unwrap();
    fs::write(
        roll.join("XDROOT").join("Sub").join("A_CAM_0001S03.MP4"),
        b"camera sub proxy",
    )
    .unwrap();

    let (rows, _warnings) =
        sync::collect_sync_sources(&LayoutSpec::default(), tmp.path(), shootday);

    let filenames: Vec<&str> = rows.iter().map(|row| row.filename.as_str()).collect();
    assert_eq!(filenames, ["A_CAM_0001.MXF"]);
}

#[test]
fn proxy_report_media_scan_ignores_sony_sub_clips() {
    let tmp = tempfile::tempdir().unwrap();
    mkdirs(&tmp.path().join("XDROOT").join("Clip"));
    mkdirs(&tmp.path().join("XDROOT").join("Sub"));
    fs::write(
        tmp.path()
            .join("XDROOT")
            .join("Clip")
            .join("A_CAM_0001.MXF"),
        b"primary",
    )
    .unwrap();
    fs::write(
        tmp.path()
            .join("XDROOT")
            .join("Sub")
            .join("A_CAM_0001S03.MP4"),
        b"sub",
    )
    .unwrap();

    let files = onset_offload::probe::media_files(tmp.path(), &[".mxf", ".mp4"]);

    let names: Vec<String> = files
        .iter()
        .filter_map(|p| p.file_name().map(|n| n.to_string_lossy().to_string()))
        .collect();
    assert_eq!(names, ["A_CAM_0001.MXF"]);
}

#[test]
fn day_camera_rolls_lists_standard_rolls_and_skips_non_rolls() {
    let tmp = tempfile::tempdir().unwrap();
    let shootday = "20260613_EP101_Day03_MU";
    let camera_media = tmp
        .path()
        .join("01_PRODUCTION")
        .join(shootday)
        .join("Camera_Media");
    for roll in ["B_CAM_A001", "B_CAM_A002", "C_CAM_A001", "DRONE_A001"] {
        mkdirs(&camera_media.join(roll));
    }
    // Non-standard names must be skipped, never guessed into a camera/roll.
    mkdirs(&camera_media.join("IPHONE"));
    fs::write(camera_media.join("notes.txt"), b"x").unwrap();

    let rolls = workflow::day_camera_rolls(
        &LayoutSpec::default(),
        &RollGrammar::default(),
        tmp.path(),
        shootday,
    );
    assert_eq!(
        rolls,
        vec![
            ("B_CAM".to_string(), "B_CAM_A001".to_string()),
            ("B_CAM".to_string(), "B_CAM_A002".to_string()),
            ("C_CAM".to_string(), "C_CAM_A001".to_string()),
            ("DRONE".to_string(), "DRONE_A001".to_string()),
        ]
    );
}

#[test]
fn day_camera_rolls_empty_when_no_camera_media() {
    let tmp = tempfile::tempdir().unwrap();
    assert!(workflow::day_camera_rolls(
        &LayoutSpec::default(),
        &RollGrammar::default(),
        tmp.path(),
        "20260613_EP101_Day03_MU"
    )
    .is_empty());
}

#[test]
fn roll_grammar_is_configurable_per_project() {
    // A custom roll grammar (4 digits, "-" infix, "SND" sound prefix) changes the
    // generated and parsed roll names (cornerstone 16.D).
    let grammar = onset_offload::project::RollGrammar {
        camera_infix: "-".to_string(),
        sound_prefix: "SND".to_string(),
        digits: 4,
    };
    let tmp = tempfile::tempdir().unwrap();
    let shootday = "20260617_EP101_Day01_MU";
    // No existing rolls -> first reel is number 1 at the configured width.
    assert_eq!(
        workflow::next_roll(
            &LayoutSpec::default(),
            &grammar,
            tmp.path(),
            shootday,
            "B_CAM",
            &[],
            "camera"
        ),
        "B_CAM-0001"
    );
    assert_eq!(
        workflow::next_roll(
            &LayoutSpec::default(),
            &grammar,
            tmp.path(),
            shootday,
            "SOUND",
            &[],
            "sound"
        ),
        "SND0001"
    );
    assert_eq!(
        workflow::camera_from_roll(&grammar, "B_CAM-0042"),
        Some("B_CAM".to_string())
    );
    // Wrong width / default infix must not parse under the custom grammar.
    assert_eq!(workflow::camera_from_roll(&grammar, "B_CAM_A001"), None);
}

#[test]
fn path_builders_respect_custom_layout() {
    // The FI dir names are per-project (cornerstone 16.G); the builders must honor
    // a custom LayoutSpec, not the hardcoded literals.
    let layout = custom_layout();
    let root = Path::new("/v/PROJ");
    let sd = "20260617_EP101_Day01_MU";
    assert!(
        workflow::production_roll_dir(&layout, root, sd, "B_CAM_A001", "camera")
            .ends_with("01_FOOTAGE/20260617_EP101_Day01_MU/OCF/B_CAM_A001")
    );
    assert!(
        workflow::production_roll_dir(&layout, root, sd, "S001", "sound")
            .ends_with("01_FOOTAGE/20260617_EP101_Day01_MU/AUDIO/S001")
    );
    assert!(
        workflow::report_dir(&layout, root, sd, "B_CAM", "B_CAM_A001", "camera")
            .ends_with("REPORTS/20260617_EP101_Day01_MU/B_CAM/B_CAM_A001")
    );
    assert!(sync::sync_dir(&layout, root, sd).ends_with("DAILIES/20260617_EP101_Day01_MU/SYNC"));
}

#[test]
fn card_intake_lands_ocf_under_custom_layout() {
    // A sound card-intake (ffmpeg-free) with a custom-layout Project must write the
    // OCF and seal the MHL under the project's dir names (cornerstone 16.G).
    let tmp = tempfile::tempdir().unwrap();
    let source = tmp.path().join("sound_card");
    mkdirs(&source);
    fs::write(source.join("833_SD1_T001.WAV"), b"audio").unwrap();
    let root = tmp.path().join("primary").join("MY_FILM");
    mkdirs(root.parent().unwrap());

    let project = onset_offload::project::Project {
        layout: custom_layout(),
        ..Default::default()
    };

    let mut req = workflow::CardIntakeRequest {
        source,
        root: root.clone(),
        root2: None,
        date: "2026-06-17".into(),
        episode_block: "EP101".into(),
        day: "Day01".into(),
        unit: "MU".into(),
        camera: "SOUND".into(),
        roll: "S001".into(),
        media_kind: "sound".into(),
        pdf: false,
        force: true,
        skip_newday: false,
        copy_plan_b: true,
        asc_mhl: true,
        make_proxies: false,
        proxy_profile: "review".into(),
        expected_width: 0,
        expected_height: 0,
        expected_fps: None,
        verify_source: false,
        project,
        claim: None,
        keep_root_order: true, // tests never probe real disks
        roll_mode_value: String::new(),
        root_order_lines: Vec::new(),
    };

    workflow::run_card_intake(&mut req).unwrap();

    let sd = "20260617_EP101_Day01_MU";
    let ocf = root.join("01_FOOTAGE").join(sd).join("AUDIO").join("S001");
    assert!(
        ocf.join("833_SD1_T001.WAV").exists(),
        "OCF under custom layout"
    );
    assert!(
        ocf.join("ascmhl").join("S001.mhl").exists(),
        "MHL under custom layout"
    );
    // The default tree must NOT be created under a custom layout.
    assert!(
        !root.join("01_PRODUCTION").exists(),
        "no default-layout tree"
    );
}

#[cfg(unix)]
#[test]
fn card_intake_rejects_external_source_symlink_before_publishing_destination() {
    let tmp = tempfile::tempdir().unwrap();
    let source = tmp.path().join("sound_card");
    mkdirs(&source);
    fs::write(source.join("833_SD1_T001.WAV"), b"audio").unwrap();
    let outside = tmp.path().join("outside.WAV");
    fs::write(&outside, b"external audio").unwrap();
    std::os::unix::fs::symlink(&outside, source.join("escape.WAV")).unwrap();

    let root = tmp.path().join("primary").join("MY_FILM");
    mkdirs(root.parent().unwrap());
    let mut req = workflow::CardIntakeRequest {
        source,
        root: root.clone(),
        root2: None,
        date: "2026-06-17".into(),
        episode_block: "EP101".into(),
        day: "Day01".into(),
        unit: "MU".into(),
        camera: "SOUND".into(),
        roll: "S001".into(),
        media_kind: "sound".into(),
        pdf: false,
        force: true,
        skip_newday: false,
        copy_plan_b: true,
        asc_mhl: false,
        make_proxies: false,
        proxy_profile: "review".into(),
        expected_width: 0,
        expected_height: 0,
        expected_fps: None,
        verify_source: false,
        project: onset_offload::project::Project::default(),
        claim: None,
        keep_root_order: true,
        roll_mode_value: String::new(),
        root_order_lines: Vec::new(),
    };

    let err = match workflow::run_card_intake(&mut req) {
        Ok(_) => panic!("card-intake must reject every source symlink"),
        Err(err) => err.to_string(),
    };
    assert!(
        err.contains("symlink") || err.contains("enlace"),
        "operator error must explain the rejected link: {err}"
    );
    assert!(
        !root
            .join("01_PRODUCTION/20260617_EP101_Day01_MU/Sound_Media/S001")
            .exists(),
        "source inventory must fail before publishing the destination roll"
    );
}

/// `force` NUNCA se traduce en
/// sobrescritura del OCF. Los presets semilla llevan force:true (lo necesitan
/// para regenerar reportes); si eso armara overwrite, re-ingestar un roll con
/// contenido DISTINTO (tarjeta B en el roll de la tarjeta A) pisaría la OCF
/// sellada en ambos destinos sin aviso — y la tarjeta A puede estar ya
/// formateada (AGENTS: never touch OCF originals). El segundo intake debe
/// FALLAR y los bytes originales deben quedar intactos.
#[test]
fn card_intake_with_force_never_overwrites_a_differing_ocf() {
    let tmp = tempfile::tempdir().unwrap();
    let source = tmp.path().join("sound_card");
    mkdirs(&source);
    fs::write(source.join("833_SD1_T001.WAV"), b"take one - card A").unwrap();
    let root = tmp.path().join("primary").join("MY_FILM");
    mkdirs(root.parent().unwrap());

    let mut req = workflow::CardIntakeRequest {
        source: source.clone(),
        root: root.clone(),
        root2: None,
        date: "2026-06-17".into(),
        episode_block: "EP101".into(),
        day: "Day01".into(),
        unit: "MU".into(),
        camera: "SOUND".into(),
        roll: "S001".into(),
        media_kind: "sound".into(),
        pdf: false,
        force: true, // el default de los presets — no puede ser destructivo
        skip_newday: false,
        copy_plan_b: true,
        asc_mhl: false,
        make_proxies: false,
        proxy_profile: "review".into(),
        expected_width: 0,
        expected_height: 0,
        expected_fps: None,
        verify_source: false,
        project: onset_offload::project::Project::default(),
        claim: None,
        keep_root_order: true,
        roll_mode_value: String::new(),
        root_order_lines: Vec::new(),
    };
    workflow::run_card_intake(&mut req).unwrap();

    let ocf = root
        .join("01_PRODUCTION")
        .join("20260617_EP101_Day01_MU")
        .join("Sound_Media")
        .join("S001")
        .join("833_SD1_T001.WAV");
    assert_eq!(fs::read(&ocf).unwrap(), b"take one - card A");

    // "Tarjeta B": mismo roll, mismo nombre de archivo, bytes DISTINTOS.
    fs::write(source.join("833_SD1_T001.WAV"), b"take TWO - card B!!").unwrap();
    let msg = match workflow::run_card_intake(&mut req) {
        Ok(_) => String::new(),
        Err(err) => err.to_string(),
    };
    assert!(
        !msg.is_empty(),
        "re-ingestar contenido distinto en un roll existente debe fallar"
    );
    assert!(
        msg.contains("NO liberar tarjeta") || msg.contains("existe distinto"),
        "el fallo debe ser el guard de sobrescritura, no otro: {msg}"
    );
    // La OCF original queda intacta en el destino.
    assert_eq!(
        fs::read(&ocf).unwrap(),
        b"take one - card A",
        "la OCF sellada fue sobrescrita — violacion de 'never touch OCF originals'"
    );
}

#[test]
fn card_intake_threads_project_into_mhl_author_and_manifest() {
    // A sound card-intake (no ffmpeg: sound has no camera report) with a custom
    // Project must brand the ASC-MHL author and stamp the project slug in the
    // ingest manifest (cornerstone 16.C).
    let tmp = tempfile::tempdir().unwrap();
    let source = tmp.path().join("sound_card");
    mkdirs(&source);
    fs::write(source.join("833_SD1_T001.WAV"), b"sound payload").unwrap();
    let root = tmp.path().join("primary").join("MY_FILM");
    mkdirs(root.parent().unwrap());

    let project = onset_offload::project::Project {
        name: "My Film".to_string(),
        slug: "my_film".to_string(),
        ascmhl_author: "Custom DIT".to_string(),
        ..Default::default()
    };

    let mut req = workflow::CardIntakeRequest {
        source,
        root: root.clone(),
        root2: None,
        date: "2026-06-17".into(),
        episode_block: "EP101".into(),
        day: "Day01".into(),
        unit: "MU".into(),
        camera: "SOUND".into(),
        roll: "S001".into(),
        media_kind: "sound".into(),
        pdf: false,
        force: true,
        skip_newday: false,
        copy_plan_b: true,
        asc_mhl: true,
        make_proxies: false,
        proxy_profile: "review".into(),
        expected_width: 0,
        expected_height: 0,
        expected_fps: None,
        verify_source: false,
        project,
        claim: None,
        keep_root_order: true, // tests never probe real disks
        roll_mode_value: String::new(),
        root_order_lines: Vec::new(),
    };

    workflow::run_card_intake(&mut req).unwrap();

    let shootday = "20260617_EP101_Day01_MU";
    let mhl = root
        .join("01_PRODUCTION")
        .join(shootday)
        .join("Sound_Media")
        .join("S001")
        .join("ascmhl")
        .join("S001.mhl");
    let mhl_xml = fs::read_to_string(&mhl).unwrap();
    assert!(
        mhl_xml.contains("Custom DIT"),
        "MHL must carry the project DIT author"
    );

    let dit = root
        .join("01_PRODUCTION")
        .join(shootday)
        .join("Reports")
        .join("DIT");
    let manifest = fs::read_dir(&dit)
        .unwrap()
        .filter_map(Result::ok)
        .find(|e| {
            e.file_name()
                .to_string_lossy()
                .starts_with("ingest_manifest_")
        })
        .unwrap();
    assert!(
        fs::read_to_string(manifest.path())
            .unwrap()
            .contains("my_film"),
        "manifest must carry the project slug"
    );
}

#[test]
fn build_plan_probe_speed_reports_write_speed_per_root() {
    //
    let tmp = tempfile::tempdir().unwrap();
    let primary = tmp.path().join("primary");
    let backup = tmp.path().join("backup");
    mkdirs(&primary);
    mkdirs(&backup);

    let plan = workflow::build_plan(
        &primary.to_string_lossy(),
        Some(&backup.to_string_lossy()),
        "2026-07-05",
        "EP101",
        "Day01",
        "MU",
        "camera",
        "B_CAM",
        "auto",
        None,
        true,
        &RollGrammar::default(),
        &LayoutSpec::default(),
    )
    .unwrap();
    for root in plan["roots"].as_array().unwrap() {
        assert!(
            root["write_speed_mbps"].is_number(),
            "probe requested: expected a measured speed, got {root}"
        );
    }

    // Without the request the probe never runs (it writes to the disks).
    let plan = workflow::build_plan(
        &primary.to_string_lossy(),
        Some(&backup.to_string_lossy()),
        "2026-07-05",
        "EP101",
        "Day01",
        "MU",
        "camera",
        "B_CAM",
        "auto",
        None,
        false,
        &RollGrammar::default(),
        &LayoutSpec::default(),
    )
    .unwrap();
    for root in plan["roots"].as_array().unwrap() {
        assert!(root.get("write_speed_mbps").is_none());
    }
}

#[test]
fn card_intake_logs_the_root_order_decision() {
    // the primary/backup order decision is always loud — it
    // lands in the workflow log.
    let tmp = tempfile::tempdir().unwrap();
    let source = tmp.path().join("sound_card");
    mkdirs(&source);
    fs::write(source.join("833_SD1_T001.WAV"), b"sound payload").unwrap();
    let primary = tmp.path().join("primary").join("PROJECT");
    let backup = tmp.path().join("backup").join("PROJECT");
    mkdirs(primary.parent().unwrap());
    mkdirs(backup.parent().unwrap());

    let mut req = workflow::CardIntakeRequest {
        source,
        root: primary.clone(),
        root2: Some(backup),
        date: "2026-07-05".into(),
        episode_block: "EP101".into(),
        day: "Day01".into(),
        unit: "MU".into(),
        camera: "SOUND".into(),
        roll: "S001".into(),
        media_kind: "sound".into(),
        pdf: false,
        force: true,
        skip_newday: false,
        copy_plan_b: true,
        asc_mhl: false,
        make_proxies: false,
        proxy_profile: "review".into(),
        expected_width: 0,
        expected_height: 0,
        expected_fps: None,
        verify_source: false,
        project: Default::default(),
        claim: None,
        keep_root_order: true,
        roll_mode_value: String::new(),
        root_order_lines: Vec::new(),
    };
    workflow::run_card_intake(&mut req).unwrap();

    let log = primary.join("09_REPORTS/20260705_EP101_Day01_MU/Sound/S001/workflow_log.md");
    let text = fs::read_to_string(&log).unwrap();
    assert!(
        text.contains("Root order: `kept` - --keep-root-order"),
        "{text}"
    );
}

// Solo POSIX: el harness simula read-only vía bits de modo (chmod), que en
// Windows no existen (ACLs) y cuyo import ni siquiera compila allí.
#[cfg(unix)]
#[test]
fn card_intake_fails_in_spanish_on_readonly_root() {
    // E2E drill finding: a read-only destination must fail with a
    // Spanish, path-naming error — not a raw "Permission denied (os error 13)".
    use std::os::unix::fs::PermissionsExt;
    let tmp = tempfile::tempdir().unwrap();
    let source = tmp.path().join("sound_card");
    mkdirs(&source);
    fs::write(source.join("833_SD1_T001.WAV"), b"x").unwrap();
    let root = tmp.path().join("disco_ro").join("PROYECTO");
    mkdirs(&root);
    fs::set_permissions(&root, fs::Permissions::from_mode(0o555)).unwrap();

    let mut req = workflow::CardIntakeRequest {
        source,
        root: root.clone(),
        root2: None,
        date: "2026-07-05".into(),
        episode_block: "EP101".into(),
        day: "Day01".into(),
        unit: "MU".into(),
        camera: "SOUND".into(),
        roll: "S001".into(),
        media_kind: "sound".into(),
        pdf: false,
        force: true,
        skip_newday: false,
        copy_plan_b: true,
        asc_mhl: false,
        make_proxies: false,
        proxy_profile: "review".into(),
        expected_width: 0,
        expected_height: 0,
        expected_fps: None,
        verify_source: false,
        project: Default::default(),
        claim: None,
        keep_root_order: true,
        roll_mode_value: String::new(),
        root_order_lines: Vec::new(),
    };
    let err = match workflow::run_card_intake(&mut req) {
        Err(err) => err,
        Ok(_) => panic!("read-only root must fail"),
    };
    fs::set_permissions(&root, fs::Permissions::from_mode(0o755)).unwrap();
    assert!(
        err.0.contains("solo lectura"),
        "error must name the read-only state in Spanish: {}",
        err.0
    );
    assert!(
        err.0.contains("PROYECTO"),
        "error must name the offending root: {}",
        err.0
    );
}

/// Auditoría B17 (2026-07-09, descubierto al verificar B12): `doctor` resolvía
/// ffmpeg/ffprobe con `which` (solo PATH), ignorando los `Helpers/` que el
/// paquete self-contained SÍ empaqueta y que el motor usa vía `resolve_tool`.
/// Como `ensure_doctor_ok` trata "missing" como fatal, un build con ffmpeg
/// EMBEBIDO pero sin ffmpeg en el PATH del sistema (todo tester Windows/macOS
/// limpio) abortaba el card-intake entero con "doctor failed". El doctor debe
/// mirar donde mira el motor: ONSET_HELPERS_DIR / Helpers junto al exe / PATH.
/// Subproceso con entorno controlado (PATH sin ffmpeg) — el escenario real de
/// una máquina limpia de tester, sin tocar el env del proceso de tests.
#[test]
fn doctor_sees_bundled_helpers_not_just_path() {
    let bin = env!("CARGO_BIN_EXE_onset-offload");
    let tmp = tempfile::tempdir().unwrap();
    let helpers = tmp.path().join("Helpers");
    fs::create_dir_all(&helpers).unwrap();
    for tool in ["ffmpeg", "ffprobe"] {
        let path = helpers.join(tool);
        fs::write(&path, "#!/bin/sh\nexit 0\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        }
    }
    let out = std::process::Command::new(bin)
        .args(["workflow", "doctor"])
        .env("PATH", tmp.path().join("empty-path"))
        .env("ONSET_HELPERS_DIR", &helpers)
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    for tool in ["ffmpeg:", "ffprobe:"] {
        let line = stdout
            .lines()
            .find(|l| l.starts_with(tool))
            .unwrap_or_else(|| panic!("doctor debe listar {tool}\n{stdout}"));
        assert!(
            !line.contains("missing"),
            "doctor debe ver el helper embebido via resolve_tool: {line}"
        );
    }
}
