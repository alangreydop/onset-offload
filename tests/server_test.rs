//.
use std::fs;

use onset_offload::server::config::{apply_preset, default_config, presets_from, presets_json};
use onset_offload::server::detect::{apply_source_identity, detect_source_identity};
use onset_offload::server::paths::{location_payload, normalize_destination_path};
use onset_offload::server::runner::{
    any_job_running, apply_progress_line, cancel_queued, card_intake_args, day_sync_prep_args,
    enqueue_or_start, get_job, make_proxies_args, notification_payload, notify_settled,
    parse_workflow_log_path, plan_args, queued_jobs, release_check_args, running_job_id,
    start_command_job, transcribe_sound_args, workflow_path_env, write_desktop_metadata,
    EnqueueResult,
};

/// Renderiza una ruta lógica de fixture con el separador de la plataforma:
/// normalize_destination_path pasa por PathBuf, y en Windows "/Volumes/x"
/// vuelve como "\\Volumes\\x" — las expectativas hardcodeadas con "/" solo
/// valían en unix (5ª capa del CI windows real, 2026-07-08).
/// Comando de "job de prueba" portable: los tests de cola hardcodeaban
/// `/bin/sh -c sleep` y en Windows morian al instante con "cannot find the
/// path specified" (7ª capa del CI windows real, 2026-07-08). En Windows,
/// PowerShell hace de sh: Start-Sleep y New-Item cubren sleep y touch.
fn sh_job(script_posix: &str) -> Vec<String> {
    #[cfg(windows)]
    {
        // cmd, no PowerShell: PS arranca en 1-3s en los runners y reventaba
        // el presupuesto de 6s de los wait-helpers (dispatch 28965447086).
        // El "sleep" es el truco del ping local (-n 2 ~ 1s, exit 0).
        let translated = script_posix
            .replace("sleep 0.2", "ping -n 2 127.0.0.1 > nul")
            .replace("sleep 0.3", "ping -n 2 127.0.0.1 > nul")
            .replace("touch ", "type nul > ");
        vec!["cmd".to_string(), "/C".to_string(), translated]
    }
    #[cfg(not(windows))]
    {
        vec![
            "/bin/sh".to_string(),
            "-c".to_string(),
            script_posix.to_string(),
        ]
    }
}

fn plat(s: &str) -> String {
    s.replace('/', std::path::MAIN_SEPARATOR_STR)
}

/// La familia de tests de cola comparte el runner GLOBAL del proceso: en
/// paralelo se pisan (flaky conocida en macOS bajo carga y 4 fallos en el
/// CI windows real, 2026-07-08). Serializados con un mutex de suite —
/// tolerante a poison para no encadenar fallos.
static QUEUE_TESTS: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[test]
fn default_config_applies_project_preset() {
    let config = default_config();
    assert_eq!(config["preset"], "main-unit");
    assert_eq!(config["episode_block"], "EP101");
    assert_eq!(config["day"], "Day01");
    assert_eq!(config["unit"], "MU");
    assert_eq!(config["proxy_profile"], "editorial");
    assert_eq!(config["roll"], "auto");
    assert_eq!(config["copy_plan_b"], true);
    assert_eq!(config["asc_mhl"], true);
    assert_eq!(config["make_proxies"], true);
    assert!(config["tags"].as_str().unwrap().contains("no-rename"));
}

#[test]
fn drone_preset_applies_camera_unit_and_proxy() {
    let config = apply_preset(default_config(), Some("drone"));
    assert_eq!(config["episode_block"], "EP101");
    // Policy (2026-06-14): the drone defaults to the MAIN unit like everything
    // else; DU is a manual-only choice via the unit field.
    assert_eq!(config["unit"], "MU");
    assert_eq!(config["camera"], "DRONE");
    assert_eq!(config["proxy_profile"], "review");
    assert!(config["tags"].as_str().unwrap().contains("drone"));
}

#[test]
fn unknown_preset_falls_back_to_default() {
    let config = apply_preset(default_config(), Some("legacy"));
    assert_eq!(config["preset"], "main-unit");
}

#[test]
fn load_config_preserves_custom_preset_values() {
    // A saved config with a preset id that is not a built-in must NOT be silently
    // overwritten with the built-in default on load (roadmap Bug 14.3). No other
    // test reads ONSET_CONFIG, so the global env var is safe here.
    let tmp = tempfile::tempdir().unwrap();
    let cfg = tmp.path().join("config.json");
    let saved = serde_json::json!({
        "preset": "my-custom-show",
        "episode_block": "MYSHOW",
        "day": "Day07",
        "unit": "B",
        "camera": "ALEXA35",
        "proxy_profile": "review",
        "make_proxies": false,
    });
    fs::write(&cfg, serde_json::to_string(&saved).unwrap()).unwrap();
    std::env::set_var("ONSET_CONFIG", &cfg);
    let config = onset_offload::server::config::load_config();
    std::env::remove_var("ONSET_CONFIG");

    assert_eq!(config["preset"], "my-custom-show");
    assert_eq!(config["episode_block"], "MYSHOW");
    assert_eq!(config["day"], "Day07");
    assert_eq!(config["unit"], "B");
    assert_eq!(config["camera"], "ALEXA35");
    assert_eq!(config["proxy_profile"], "review");
    assert_eq!(config["make_proxies"], false);
}

#[test]
fn detect_source_identity_from_camera_prefixes() {
    let tmp = tempfile::tempdir().unwrap();
    fs::create_dir(tmp.path().join("DCIM")).unwrap();
    fs::write(tmp.path().join("DCIM").join("A_CAM_0001.MXF"), b"camera").unwrap();
    fs::write(tmp.path().join("DCIM").join("A_CAM_0002.MXF"), b"camera").unwrap();

    let detection = detect_source_identity(&tmp.path().to_string_lossy());
    assert_eq!(detection["confidence"], "high");
    assert_eq!(detection["media_kind"], "camera");
    assert_eq!(detection["camera"], "A_CAM");
    assert_eq!(detection["unit"], "MU");
    assert_eq!(detection["roll"], "auto");
}

#[test]
fn detect_source_identity_uses_the_project_cameras() {
    let tmp = tempfile::tempdir().unwrap();
    for n in 1..=2 {
        fs::write(tmp.path().join(format!("A_CAM_2_000{n}.MXF")), b"camera").unwrap();
    }
    let source = tmp.path().to_string_lossy().to_string();
    let cameras = vec!["A_CAM".to_string(), "A_CAM_2".to_string()];

    let detection = onset_offload::server::detect::detect_source_identity_for(&source, &cameras);
    assert_eq!(detection["confidence"], "high");
    // The longest matching name wins, whatever the order in the profile.
    assert_eq!(detection["camera"], "A_CAM_2");
    assert_eq!(detection["unit"], "MU");
}

#[test]
fn detect_source_identity_from_drone_prefix() {
    let tmp = tempfile::tempdir().unwrap();
    fs::create_dir(tmp.path().join("DCIM")).unwrap();
    fs::write(tmp.path().join("DCIM").join("DJI_0001.MP4"), b"drone").unwrap();
    fs::write(tmp.path().join("DCIM").join("DJI_0002.MP4"), b"drone").unwrap();

    let detection = detect_source_identity(&tmp.path().to_string_lossy());
    assert_eq!(detection["confidence"], "high");
    assert_eq!(detection["camera"], "DRONE");
    // Policy (2026-06-14): auto-detection always defaults to the MAIN unit.
    assert_eq!(detection["unit"], "MU");
    assert_eq!(detection["proxy_profile"], "review");
}

#[test]
fn detect_source_identity_new_bodies_d_cam_and_e_cam() {
    // Cards that name clips D_CAM_*/E_CAM_* auto-detect like A_CAM/B_CAM: high confidence, MU, editorial.
    for (prefix, camera) in [("D_CAM", "D_CAM"), ("E_CAM", "E_CAM")] {
        let tmp = tempfile::tempdir().unwrap();
        fs::create_dir(tmp.path().join("DCIM")).unwrap();
        fs::write(
            tmp.path().join("DCIM").join(format!("{prefix}_0001.MP4")),
            b"camera",
        )
        .unwrap();
        fs::write(
            tmp.path().join("DCIM").join(format!("{prefix}_0002.MP4")),
            b"camera",
        )
        .unwrap();
        let detection = detect_source_identity(&tmp.path().to_string_lossy());
        assert_eq!(detection["confidence"], "high", "{prefix} confidence");
        assert_eq!(detection["camera"], camera, "{prefix} camera");
        assert_eq!(detection["unit"], "MU", "{prefix} unit");
        assert_eq!(detection["proxy_profile"], "editorial", "{prefix} proxy");
        assert_eq!(detection["preset"], "main-unit", "{prefix} preset");
    }
}

#[test]
fn small_camera_is_main_unit_not_second_unit() {
    // The small camera must land in the MU shootday, not a separate SU folder. Guards both the source
    // detection rule and the "Cámara secundaria" preset.
    let tmp = tempfile::tempdir().unwrap();
    fs::create_dir(tmp.path().join("DCIM")).unwrap();
    fs::write(tmp.path().join("DCIM").join("C_CAM_0050.MP4"), b"camera").unwrap();
    fs::write(tmp.path().join("DCIM").join("C_CAM_0051.MP4"), b"camera").unwrap();
    let detection = detect_source_identity(&tmp.path().to_string_lossy());
    assert_eq!(detection["camera"], "C_CAM");
    assert_eq!(
        detection["unit"], "MU",
        "small camera detection must be main unit"
    );

    let preset = apply_preset(default_config(), Some("small-camera"));
    assert_eq!(preset["camera"], "C_CAM");
    assert_eq!(preset["unit"], "MU", "su-review preset must be main unit");
    assert_eq!(preset["proxy_profile"], "review");
}

#[test]
fn auto_detection_defaults_every_source_to_main_unit() {
    // Policy (2026-06-14): unless a unit is picked by hand, EVERY auto-detected
    // source — including the drone — lands in the MAIN unit (MU). DU/SU remain
    // valid only via manual selection (the unit field). Guards against the
    // "drone splits into its own DU folder" regression.
    for (prefix, camera) in [
        ("A_CAM", "A_CAM"),
        ("B_CAM", "B_CAM"),
        ("C_CAM", "C_CAM"),
        ("DJI", "DRONE"),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let dcim = tmp.path().join("DCIM");
        fs::create_dir(&dcim).unwrap();
        fs::write(dcim.join(format!("{prefix}_0001.MP4")), b"x").unwrap();
        fs::write(dcim.join(format!("{prefix}_0002.MP4")), b"x").unwrap();
        let detection = detect_source_identity(&tmp.path().to_string_lossy());
        assert_eq!(detection["camera"], camera, "camera for {prefix}");
        assert_eq!(
            detection["unit"], "MU",
            "{prefix} auto-detect must default to MU"
        );
    }
}

#[test]
fn detect_source_identity_from_sound_devices_wav_card() {
    let tmp = tempfile::tempdir().unwrap();
    for name in [
        "833_SD1_T001.WAV",
        "833_SD1_T002.WAV",
        "833_SD1_T003.WAV",
        "SOUND_REPORT.CSV",
    ] {
        fs::write(tmp.path().join(name), b"sound").unwrap();
    }

    let detection = detect_source_identity(&tmp.path().to_string_lossy());
    assert_eq!(detection["confidence"], "high");
    assert_eq!(detection["media_kind"], "sound");
    assert_eq!(detection["camera"], "SOUND");
    assert_eq!(detection["make_proxies"], false);
    assert_eq!(detection["pdf"], false);
}

#[test]
fn detect_source_identity_unknown_when_inaccessible() {
    let detection = detect_source_identity("/nonexistent/source/path");
    assert_eq!(detection["confidence"], "unknown");
    assert_eq!(detection["media_kind"], "unknown");
}

#[test]
fn apply_source_identity_updates_config_without_touching_routes() {
    let mut config = default_config();
    config["source"] = "/Volumes/Card".into();
    config["root"] = "/Volumes/Primary/DEMO_FILM".into();
    let detection = serde_json::json!({
        "confidence": "high",
        "media_kind": "camera",
        "camera": "C_CAM",
        "unit": "SU",
        "proxy_profile": "review",
        "roll": "auto",
    });

    let updated = apply_source_identity(&config, &detection);
    assert_eq!(updated["source"], "/Volumes/Card");
    assert_eq!(updated["root"], "/Volumes/Primary/DEMO_FILM");
    assert_eq!(updated["camera"], "C_CAM");
    assert_eq!(updated["unit"], "SU");
}

#[test]
fn apply_source_identity_ignores_medium_confidence() {
    let config = default_config();
    let detection = serde_json::json!({
        "confidence": "medium",
        "media_kind": "camera",
        "camera": "A_CAM",
    });
    assert_eq!(apply_source_identity(&config, &detection), config);
}

#[test]
#[cfg(not(windows))]
fn workflow_path_env_prepends_tool_paths() {
    let path = workflow_path_env("/usr/bin:/bin");
    let parts: Vec<&str> = path.split(':').collect();
    assert_eq!(&parts[..2], &["/opt/homebrew/bin", "/usr/local/bin"]);
    assert!(parts.contains(&"/usr/bin"));
    // no duplicates
    let dedup: std::collections::BTreeSet<&str> = parts.iter().copied().collect();
    assert_eq!(dedup.len(), parts.len());
}

// Auditoría B12 (2026-07-09): en Windows el PATH se dividía por ':' literal, así
// que "C:\\Tools\\ffmpeg\\bin;C:\\Windows\\System32" se rompía por los dos-puntos
// de la letra de unidad y el directorio de ffmpeg quedaba pegado a basura,
// inalcanzable para el hijo. Doctor lo veía "missing" y abortaba el card-intake.
// El separador de LISTA de PATH es ';' en Windows: split_paths/join_paths debe
// preservar cada componente con su letra de unidad intacta, y NO anteponer los
// prefijos Unix (/opt/homebrew, /usr/bin) que allí no existen.
#[test]
#[cfg(windows)]
fn workflow_path_env_preserves_windows_drive_letters() {
    let path = workflow_path_env(r"C:\Tools\ffmpeg\bin;C:\Windows\System32");
    let parts: Vec<&str> = path.split(';').collect();
    assert!(
        parts.contains(&r"C:\Tools\ffmpeg\bin"),
        "el dir de ffmpeg debe sobrevivir como componente propio: {parts:?}"
    );
    assert!(parts.contains(&r"C:\Windows\System32"), "{parts:?}");
    // Sin prefijos Unix inventados en Windows.
    assert!(
        !parts.iter().any(|p| p.starts_with('/')),
        "no anteponer prefijos Unix en Windows: {parts:?}"
    );
}

#[test]
fn prune_finished_jobs_keeps_running_and_newest_finished() {
    use onset_offload::server::runner::prune_finished_jobs;
    let mut jobs = std::collections::HashMap::new();
    for seq in 0..8 {
        jobs.insert(
            format!("finished-{seq}"),
            serde_json::json!({"id": format!("finished-{seq}"), "status": "finished", "seq": seq}),
        );
    }
    jobs.insert(
        "running-old".to_string(),
        serde_json::json!({"id": "running-old", "status": "running", "seq": 0}),
    );
    jobs.insert(
        "failed-new".to_string(),
        serde_json::json!({"id": "failed-new", "status": "failed", "seq": 99}),
    );

    prune_finished_jobs(&mut jobs, 4);

    // Running jobs survive regardless of age; only the newest N settled jobs stay.
    assert!(jobs.contains_key("running-old"));
    assert!(jobs.contains_key("failed-new"));
    assert!(jobs.contains_key("finished-7"));
    assert!(jobs.contains_key("finished-6"));
    assert!(jobs.contains_key("finished-5"));
    assert!(!jobs.contains_key("finished-4"));
    assert!(!jobs.contains_key("finished-0"));
    assert_eq!(jobs.len(), 5);
}

#[test]
fn card_intake_args_honor_keep_root_order() {
    // escape hatch: the GUI switch pins the operator's disk order.
    let mut data = default_config();
    assert!(!card_intake_args(&data).contains(&"--keep-root-order".to_string()));
    data["keep_root_order"] = serde_json::json!(true);
    assert!(card_intake_args(&data).contains(&"--keep-root-order".to_string()));
}

#[test]
fn card_intake_args_honor_verify_source() {
    // the source re-read after copy (degrading card/reader) existed
    // only as a CLI flag; the GUI switch must reach the engine through the
    // frozen job command.
    let mut data = default_config();
    assert!(!card_intake_args(&data).contains(&"--verify-source".to_string()));
    data["verify_source"] = serde_json::json!(true);
    assert!(card_intake_args(&data).contains(&"--verify-source".to_string()));
}

#[test]
fn normalize_destination_path_cases() {
    assert_eq!(
        normalize_destination_path("/Volumes/Primary/DEMO_FILM"),
        plat("/Volumes/Primary/DEMO_FILM")
    );
    assert_eq!(
        normalize_destination_path(
            "/Volumes/Primary/DEMO_FILM/01_PRODUCTION/20260608_EP101_Day01_MU/Camera_Media"
        ),
        plat("/Volumes/Primary/DEMO_FILM")
    );
    assert_eq!(normalize_destination_path(""), "");
}

#[test]
fn normalize_destination_path_uses_existing_project_child() {
    let tmp = tempfile::tempdir().unwrap();
    let disk = tmp.path().join("SSD_4TB");
    let project_root = disk.join("DEMO_FILM");
    fs::create_dir_all(&project_root).unwrap();
    assert_eq!(
        normalize_destination_path(&disk.to_string_lossy()),
        project_root.to_string_lossy().to_string()
    );
}

#[test]
fn location_payload_uses_project_child() {
    let tmp = tempfile::tempdir().unwrap();
    let disk = tmp.path().join("SSD_4TB");
    let project_root = disk.join("DEMO_FILM");
    fs::create_dir_all(&project_root).unwrap();

    let payload = location_payload(&disk);
    assert_eq!(payload["name"], "SSD_4TB");
    assert_eq!(payload["path"], disk.to_string_lossy().to_string());
    assert_eq!(
        payload["project_path"],
        project_root.to_string_lossy().to_string()
    );
}

#[test]
fn card_intake_args_use_independent_workflow() {
    let mut data = default_config();
    data["source"] = "/Volumes/Card".into();
    data["root"] = "/Volumes/Primary/DEMO_FILM".into();
    data["root2"] = "/Volumes/Backup/DEMO_FILM".into();
    data["date"] = "2026-06-08".into();

    let args = card_intake_args(&data);
    assert!(args.contains(&"card-intake".to_string()));
    assert!(args.contains(&"--copy-plan-b".to_string()));
    assert!(args.contains(&"--asc-mhl".to_string()));
    assert!(args.contains(&"--make-proxies".to_string()));
}

#[test]
fn card_intake_args_for_sound_skip_camera_derivatives() {
    let mut data = default_config();
    data["source"] = "/Volumes/SoundCard".into();
    data["root"] = "/Volumes/Primary/DEMO_FILM".into();
    data["date"] = "2026-06-08".into();
    data["media_kind"] = "sound".into();
    data["camera"] = "SOUND".into();
    data["make_proxies"] = false.into();
    data["pdf"] = false.into();

    let args = card_intake_args(&data);
    let kind_pos = args.iter().position(|a| a == "--media-kind").unwrap();
    assert_eq!(args[kind_pos + 1], "sound");
    assert!(!args.contains(&"--make-proxies".to_string()));
    assert!(!args.contains(&"--pdf".to_string()));
}

#[test]
fn card_intake_args_normalize_internal_destination_roots() {
    let mut data = default_config();
    data["source"] = "/Volumes/Card".into();
    data["root"] = "/Volumes/Primary/DEMO_FILM/01_PRODUCTION".into();
    data["root2"] = "/Volumes/Backup/DEMO_FILM/09_REPORTS".into();
    data["date"] = "2026-06-08".into();

    let args = card_intake_args(&data);
    assert!(args.contains(&plat("/Volumes/Primary/DEMO_FILM")));
    assert!(args.contains(&plat("/Volumes/Backup/DEMO_FILM")));
    assert!(!args.contains(&plat("/Volumes/Primary/DEMO_FILM/01_PRODUCTION")));
}

#[test]
fn make_proxies_args_are_day_level_and_carry_no_source() {
    let mut data = default_config();
    data["source"] = "/Volumes/Card".into();
    data["root"] = "/Volumes/Primary/DEMO_FILM/01_PRODUCTION".into();
    data["root2"] = "/Volumes/Backup/DEMO_FILM".into();
    data["date"] = "2026-06-13".into();
    data["proxy_profile"] = "review".into();

    let args = make_proxies_args(&data);
    assert_eq!(args[0], "workflow");
    assert_eq!(args[1], "make-proxies");
    // Destination roots are normalized to the project root; the card source is
    // never passed (the day scan reads the on-disk rolls per root).
    assert!(args.contains(&plat("/Volumes/Primary/DEMO_FILM")));
    assert!(args.contains(&plat("/Volumes/Backup/DEMO_FILM")));
    assert!(!args.contains(&"--source".to_string()));
    assert!(!args.contains(&"/Volumes/Card".to_string()));
    let profile_pos = args.iter().position(|a| a == "--profile").unwrap();
    assert_eq!(args[profile_pos + 1], "review");
    let date_pos = args.iter().position(|a| a == "--date").unwrap();
    assert_eq!(args[date_pos + 1], "2026-06-13");
}

#[test]
fn day_sync_prep_args_use_current_project_identity() {
    let mut data = default_config();
    data["root"] = "/Volumes/Primary/DEMO_FILM/01_PRODUCTION".into();
    data["root2"] = "/Volumes/Backup/DEMO_FILM/09_REPORTS".into();
    data["date"] = "2026-06-08".into();

    let args = day_sync_prep_args(&data);
    assert!(args.contains(&"day-sync-prep".to_string()));
    assert!(args.contains(&plat("/Volumes/Primary/DEMO_FILM")));
    assert!(args.contains(&plat("/Volumes/Backup/DEMO_FILM")));
    let fmt_pos = args.iter().position(|a| a == "--xml-format").unwrap();
    assert_eq!(args[fmt_pos + 1], "fcp7");
}

#[test]
fn plan_args_target_plan_subcommand_with_identity() {
    let mut data = default_config();
    data["source"] = "/Volumes/Card".into();
    data["root"] = "/Volumes/Primary/DEMO_FILM".into();
    data["root2"] = "/Volumes/Backup/DEMO_FILM".into();
    data["date"] = "2026-06-08".into();
    data["camera"] = "B_CAM".into();

    let args = plan_args(&data);
    assert!(args.contains(&"plan".to_string()));
    // the app's plan preview always shows measured disk speeds.
    assert!(args.contains(&"--probe-speed".to_string()));
    assert!(args.contains(&"--media-kind".to_string()));
    assert!(args.contains(&"--roll".to_string()));
    let cam_pos = args.iter().position(|a| a == "--camera").unwrap();
    assert_eq!(args[cam_pos + 1], "B_CAM");
}

#[test]
fn parse_workflow_log_path_from_output() {
    let tmp = tempfile::tempdir().unwrap();
    let log_path = tmp.path().join("workflow_log.md");
    let output = format!(
        "Workflow OK\nroll: B_CAM_A001\nlog: {}\n",
        log_path.display()
    );
    assert_eq!(parse_workflow_log_path(&output), Some(log_path));

    // Dual root: card-intake prints the PRIMARY log first, then the backup's.
    // The desktop metadata must land next to the PRIMARY log (2026-06-11
    // finding, kept as a Python-parity quirk until  fixed it).
    let primary_log = tmp.path().join("primario").join("workflow_log.md");
    let backup_log = tmp.path().join("backup").join("workflow_log.md");
    let output = format!(
        "Workflow OK\nlog: {}\nlog: {}\n",
        primary_log.display(),
        backup_log.display()
    );
    assert_eq!(parse_workflow_log_path(&output), Some(primary_log));
}

#[test]
fn write_desktop_metadata_next_to_workflow_log() {
    let tmp = tempfile::tempdir().unwrap();
    let log_path = tmp.path().join("workflow_log.md");
    fs::write(&log_path, "# log").unwrap();
    let data = apply_preset(default_config(), Some("drone"));
    let job = serde_json::json!({
        "id": "abc123",
        "status": "finished",
        "returncode": 0,
        "elapsed": 1.2,
        "cmd": ["onset-offload", "workflow", "card-intake"],
        "output": format!("Workflow OK\nlog: {}\n", log_path.display()),
    });

    let metadata_path = write_desktop_metadata(&data, &job).unwrap();
    assert_eq!(metadata_path, tmp.path().join("desktop_job_metadata.json"));
    let payload = fs::read_to_string(&metadata_path).unwrap();
    assert!(payload.contains(&format!(
        "\"app\": \"{}\"",
        onset_offload::branding::DEFAULT_APP_NAME
    )));
    assert!(payload.contains("\"id\": \"drone\""));
    assert!(payload.contains("\"proxy_profile\": \"review\""));
}

#[test]
fn presets_json_exposes_five_presets() {
    let presets: serde_json::Value = serde_json::from_str(&presets_json()).unwrap();
    let ids: Vec<&str> = presets
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["id"].as_str().unwrap())
        .collect();
    assert_eq!(
        ids,
        ["main-unit", "drone", "small-camera", "sound", "studio-qc",]
    );
}

#[test]
fn presets_from_loads_external_catalog_else_builtin() {
    // Externalized preset catalog (cornerstone 16.E): a non-empty external JSON
    // array overrides the built-in; missing/garbage falls back. Pure function, no
    // env, so it cannot race parallel tests.
    let tmp = tempfile::tempdir().unwrap();

    // No external -> the five built-in presets.
    let builtin = presets_from(None);
    assert_eq!(builtin.as_array().unwrap().len(), 5);

    // A valid custom catalog overrides.
    let custom = tmp.path().join("presets.json");
    fs::write(
        &custom,
        r#"[{"id":"indie-doc","name":"Indie Doc","values":{"unit":"DOC","camera":"FX3"}}]"#,
    )
    .unwrap();
    let external = presets_from(Some(&custom));
    let ids: Vec<&str> = external
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, ["indie-doc"]);

    // Garbage / empty -> fall back to the built-in.
    let garbage = tmp.path().join("bad.json");
    fs::write(&garbage, b"not json {{{").unwrap();
    assert_eq!(presets_from(Some(&garbage)).as_array().unwrap().len(), 5);
    let empty = tmp.path().join("empty.json");
    fs::write(&empty, b"[]").unwrap();
    assert_eq!(presets_from(Some(&empty)).as_array().unwrap().len(), 5);
}

// --- WP9: app server --------------------------

#[test]
fn day_level_job_args_carry_subcommand_identity_flags() {
    let data = serde_json::json!({
        "root": "/tmp/proj",
        "date": "2026-06-13",
        "episode_block": "EP101",
        "day": "Day02",
        "unit": "MU",
    });

    let t = transcribe_sound_args(&data);
    assert_eq!(&t[0..2], &["workflow", "transcribe-sound"]);
    for f in [
        "--date",
        "2026-06-13",
        "--episode-block",
        "EP101",
        "--day",
        "Day02",
        "--unit",
        "MU",
    ] {
        assert!(t.contains(&f.to_string()), "transcribe args missing {f}");
    }
    // day-level jobs use day-identity (no --media-kind/--camera, unlike intake).
    assert!(!t.iter().any(|a| a == "--media-kind"));

    assert_eq!(
        &release_check_args(&data)[0..2],
        &["workflow", "release-check"]
    );
}

// --- Transport-agnostic dispatch: one routing table for both the
// tiny_http dev server and the in-process WebView transport, so the app can drop
// the open TCP socket.

#[test]
fn user_presets_merge_after_builtins_and_env_still_overrides_all() {
    use onset_offload::server::config::{merged_presets_from, save_user_preset_at};
    let tmp = tempfile::tempdir().unwrap();
    let user = tmp.path().join("presets.json");

    // Save a user preset from a live config.
    let mut config = default_config();
    config["camera"] = serde_json::json!("E_CAM");
    config["proxy_profile"] = serde_json::json!("review");
    config["make_proxies"] = serde_json::json!(false);
    let saved = save_user_preset_at(&user, "Doc B-cam Ana", &config).unwrap();
    assert_eq!(saved["id"], "user-doc_b-cam_ana");
    assert_eq!(saved["values"]["camera"], "E_CAM");
    assert_eq!(saved["values"]["proxy_profile"], "review");
    assert_eq!(saved["values"]["make_proxies"], false);

    // Re-saving the same name updates, never duplicates.
    config["camera"] = serde_json::json!("A_CAM");
    save_user_preset_at(&user, "Doc B-cam Ana", &config).unwrap();
    let merged = merged_presets_from(None, Some(&user));
    let arr = merged.as_array().unwrap();
    assert_eq!(arr.len(), 6, "5 builtins + 1 user preset");
    assert_eq!(arr[5]["id"], "user-doc_b-cam_ana");
    assert_eq!(arr[5]["values"]["camera"], "A_CAM");

    // Garbage user file never breaks the app: builtins only.
    fs::write(&user, "not json").unwrap();
    assert_eq!(
        merged_presets_from(None, Some(&user))
            .as_array()
            .unwrap()
            .len(),
        5
    );

    // A white-label env catalog (16.E) remains a TOTAL replacement: the user
    // catalog is ignored while it is active.
    let external = tmp.path().join("external.json");
    fs::write(
        &external,
        r#"[{"id": "acme-base", "name": "Acme", "tags": [], "values": {}}]"#,
    )
    .unwrap();
    save_user_preset_at(&user, "Mio", &default_config()).unwrap();
    let overridden = merged_presets_from(Some(&external), Some(&user));
    assert_eq!(overridden.as_array().unwrap().len(), 1);
    assert_eq!(overridden[0]["id"], "acme-base");
}

#[test]
fn saved_user_preset_applies_through_apply_preset_path() {
    use onset_offload::server::config::{preset_by_id_in, save_user_preset_at};
    let tmp = tempfile::tempdir().unwrap();
    let user = tmp.path().join("presets.json");
    let mut config = default_config();
    config["camera"] = serde_json::json!("D_CAM");
    config["unit"] = serde_json::json!("DU");
    let saved = save_user_preset_at(&user, "Segunda unidad Luis", &config).unwrap();

    let catalog = onset_offload::server::config::merged_presets_from(None, Some(&user));
    let found = preset_by_id_in(&catalog, saved["id"].as_str());
    assert_eq!(found["values"]["camera"], "D_CAM");
    assert_eq!(found["values"]["unit"], "DU");
    // An empty name is refused in Spanish.
    assert!(save_user_preset_at(&user, "   ", &config)
        .unwrap_err()
        .contains("nombre"));
}

/// `PROGRESO <json>` lines from the engine are routed into
/// `job["progress"]` instead of the visible log, but only when the JSON
/// actually parses — free text that happens to start with "PROGRESO " (the
/// literal word, not the protocol) must fall through as a normal log line.
#[test]
fn apply_progress_line_routes_progress_out_of_the_log() {
    let mut job = serde_json::json!({"status": "running", "output": ""});

    let is_progress = apply_progress_line(
        &mut job,
        r#"PROGRESO {"stage":"copy","file":"CLIP/A.MXF","file_index":1,"file_count":3,"bytes_done":10,"bytes_total":30,"mbps":50.0,"eta_seconds":2}"#,
    );
    assert!(is_progress);
    assert_eq!(job["progress"]["stage"], "copy");
    assert_eq!(job["progress"]["file_index"], 1);
    assert_eq!(job["output"], ""); // never appended to the visible output

    let is_progress = apply_progress_line(&mut job, "PROGRESO esto no es json");
    assert!(!is_progress);

    let is_progress = apply_progress_line(&mut job, "copiando CLIP/A.MXF...");
    assert!(!is_progress);
}

/// the notification payload summarizes a settled job — subject
/// (roll if present, else the action label), verified/failed verb, GB (when
/// the engine printed a `total_bytes: N (X.XX GB)` line), and a humanized
/// duration from `job["elapsed"]` (present on every job, roll or not).
#[test]
fn notification_payload_summarizes_job() {
    let finished = serde_json::json!({
        "status": "finished",
        "elapsed": 512.3,
        "cmd": ["onset-offload", "workflow", "card-intake", "--roll", "B_CAM_A001"],
        "output": "\n--- RESUMEN ---\nmode   : serial\ncopied : 2\nskipped: 0\nfailed : 0\ntotal_bytes: 126890000 (0.12 GB)\n",
        "id": "abc123",
    });
    let payload = notification_payload(&finished, "Ingesta");
    assert_eq!(payload["status"], "finished");
    assert_eq!(payload["job_id"], "abc123");
    assert_eq!(
        payload["message"],
        "B_CAM_A001 verificado · 0.12 GB · 8m 32s"
    );

    // A day-level job: no --roll, no total_bytes line — falls back to the
    // action label and omits the GB segment, but never breaks the format.
    let failed = serde_json::json!({
        "status": "failed",
        "elapsed": 3.0,
        "cmd": ["onset-offload", "workflow", "release-check"],
        "output": "ERROR: findings pendientes\n",
        "id": "def456",
    });
    let payload = notification_payload(&failed, "Release check");
    assert_eq!(payload["status"], "failed");
    assert_eq!(payload["message"], "Release check con fallos · 3s");
}

/// `notify_settled` fires the injected notifier exactly once per
/// settled (finished|failed) job, and never for a still-`running` one — the
/// real curl/notify_cmd transport is a separate fn not exercised here.
#[test]
fn settled_job_triggers_notifier_once() {
    let calls = std::cell::Cell::new(0u32);
    let bump = |_payload: serde_json::Value| calls.set(calls.get() + 1);

    let running = serde_json::json!({"status": "running", "elapsed": 1.0, "cmd": []});
    notify_settled(&running, "Ingesta", bump);
    assert_eq!(calls.get(), 0, "must not fire while running");

    let finished = serde_json::json!({"status": "finished", "elapsed": 12.0, "cmd": []});
    notify_settled(&finished, "Ingesta", bump);
    assert_eq!(calls.get(), 1);

    let failed = serde_json::json!({"status": "failed", "elapsed": 1.0, "cmd": []});
    notify_settled(&failed, "Ingesta", bump);
    assert_eq!(calls.get(), 2);
}

// serial queue. These three tests share the process-global
// JOBS/QUEUE statics WITH EACH OTHER (no other test in this file starts a
// background job), so they serialize on this lock rather than risk
// interleaving under the default parallel test runner.
static QUEUE_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn wait_for_status(job_id: &str, status: &str) {
    for _ in 0..300 {
        if get_job(job_id)["status"] == status {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    panic!(
        "job {job_id} never reached status {status}: {:?}",
        get_job(job_id)
    );
}

fn wait_until(mut condition: impl FnMut() -> bool) {
    for _ in 0..300 {
        if condition() {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    panic!("condition never became true within the timeout");
}

/// Every queue test MUST call this before returning (releasing
/// `QUEUE_TEST_LOCK`): a chained job settling sets `status: finished` and
/// pops the queue in the SAME worker thread, but that thread's OWN trailing
/// work (notify check, chain-the-next-job) can still be in flight for a few
/// more milliseconds after the file it wrote already exists on disk.
/// Releasing the lock before this fully quiesces lets the NEXT queue test
/// observe a stray "running" job and misreport `Started` as `Queued` — the
/// bug that caused one real (if rare) flake before this helper existed.
fn wait_idle() {
    wait_until(|| !any_job_running() && queued_jobs().is_empty());
}

/// gap caught by review, not by the plan's named tests: when a
/// chained job auto-starts from the queue, its id was never handed back to
/// the GUI, so `poll_job_if_due` (gated on `self.current_job_id`) would go
/// dark on it — no job card, no progress bar, no log — even though it was
/// really running. `running_job_id` is the seam the GUI polls to re-attach.
#[test]
fn running_job_id_tracks_the_single_active_job() {
    let _serial = QUEUE_TESTS.lock().unwrap_or_else(|e| e.into_inner());

    let _guard = QUEUE_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    assert_eq!(running_job_id(), None);
    let id = start_command_job(sh_job("sleep 0.2"), None);
    assert_eq!(running_job_id(), Some(id.clone()));
    wait_for_status(&id, "finished");
    wait_idle();
    assert_eq!(running_job_id(), None);
}

#[test]
fn enqueue_while_running_reports_position() {
    let _serial = QUEUE_TESTS.lock().unwrap_or_else(|e| e.into_inner());

    let _guard = QUEUE_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let first = enqueue_or_start("A".into(), sh_job("sleep 0.3"), None);
    let EnqueueResult::Started(first_id) = first else {
        panic!("first enqueue must start immediately: {first:?}")
    };

    let second = enqueue_or_start("B".into(), vec!["/bin/echo".into(), "b".into()], None);
    assert_eq!(second, EnqueueResult::Queued(1));
    let third = enqueue_or_start("C".into(), vec!["/bin/echo".into(), "c".into()], None);
    assert_eq!(third, EnqueueResult::Queued(2));
    assert_eq!(queued_jobs(), vec!["B".to_string(), "C".to_string()]);

    // Let the chain fully drain so later tests start from a quiesced state.
    wait_for_status(&first_id, "finished");
    wait_idle();
}

#[test]
fn queue_starts_next_job_on_settle() {
    let _serial = QUEUE_TESTS.lock().unwrap_or_else(|e| e.into_inner());

    let _guard = QUEUE_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let tmp = tempfile::tempdir().unwrap();
    let marker_a = tmp.path().join("a.done");
    let marker_b = tmp.path().join("b.done");

    let first = enqueue_or_start(
        "A".into(),
        sh_job(&format!("sleep 0.2 && touch {}", marker_a.display())),
        None,
    );
    let EnqueueResult::Started(first_id) = first else {
        panic!("first enqueue must start immediately: {first:?}")
    };
    let second = enqueue_or_start(
        "B".into(),
        sh_job(&format!("touch {}", marker_b.display())),
        None,
    );
    assert_eq!(second, EnqueueResult::Queued(1));

    // While A is still running, B must not have started yet — a single job
    // at a time is the whole point of the serial queue.
    assert!(!marker_b.exists(), "B started before A settled");

    wait_for_status(&first_id, "finished");
    assert!(marker_a.exists());
    wait_until(|| marker_b.exists());
    wait_idle();
}

#[test]
fn cancel_queued_removes_item() {
    let _serial = QUEUE_TESTS.lock().unwrap_or_else(|e| e.into_inner());

    let _guard = QUEUE_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let first = enqueue_or_start("A".into(), sh_job("sleep 0.3"), None);
    let EnqueueResult::Started(first_id) = first else {
        panic!("first enqueue must start immediately: {first:?}")
    };
    enqueue_or_start("B".into(), vec!["/bin/echo".into(), "b".into()], None);
    enqueue_or_start("C".into(), vec!["/bin/echo".into(), "c".into()], None);
    assert_eq!(queued_jobs(), vec!["B".to_string(), "C".to_string()]);

    cancel_queued(0);
    assert_eq!(queued_jobs(), vec!["C".to_string()]);

    wait_for_status(&first_id, "finished");
    wait_idle();
}

/// acceptance drill: two real fixture cards, real `onset-offload workflow
/// card-intake` subprocesses through the actual `enqueue_or_start` path —
/// queuing the 2nd while the 1st runs, both land verified at their own roll.
#[test]
fn two_card_intakes_queue_and_land_in_order() {
    let _serial = QUEUE_TESTS.lock().unwrap_or_else(|e| e.into_inner());

    let _guard = QUEUE_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let tmp = tempfile::tempdir().unwrap();
    let card_a = tmp.path().join("card_a");
    fs::create_dir_all(&card_a).unwrap();
    fs::write(card_a.join("S001_0001.WAV"), b"card a payload").unwrap();
    let card_b = tmp.path().join("card_b");
    fs::create_dir_all(&card_b).unwrap();
    fs::write(card_b.join("S002_0001.WAV"), b"card b payload").unwrap();
    let primary = tmp.path().join("primary").join("DEMO_FILM");
    fs::create_dir_all(&primary).unwrap();

    // media_kind "sound" skips report/ffprobe generation entirely (see
    // workflow::run_card_intake) — the fixture is a fake WAV, so this avoids
    // an unrelated ffprobe failure on the queue's own drill.
    let config_for = |source: &std::path::Path, roll: &str| {
        serde_json::json!({
            "source": source.to_string_lossy(),
            "root": primary.to_string_lossy(),
            "date": "2026-07-05", "episode_block": "EP101", "day": "Day01", "unit": "MU",
            "media_kind": "sound", "roll": roll,
            "copy_plan_b": true, "asc_mhl": false, "make_proxies": false, "pdf": false, "force": true,
        })
    };
    std::env::set_var("ONSET_PROJECT", tmp.path().join("project.json"));

    // `card_intake_cmd` resolves the binary via `current_exe()`, which inside
    // a test process is the test harness itself, not `onset-offload` — build the cmd
    // against the real compiled binary instead, same as the CLI tests do.
    let bin = env!("CARGO_BIN_EXE_onset-offload").to_string();
    let cmd_for = |config: &serde_json::Value| {
        let mut cmd = vec![bin.clone()];
        cmd.extend(card_intake_args(config));
        cmd
    };
    let cmd_a = cmd_for(&config_for(&card_a, "S001"));
    let cmd_b = cmd_for(&config_for(&card_b, "S002"));

    let first = enqueue_or_start("A".into(), cmd_a, None);
    let EnqueueResult::Started(first_id) = first else {
        panic!("first enqueue must start immediately: {first:?}")
    };
    let second = enqueue_or_start("B".into(), cmd_b, None);
    assert_eq!(second, EnqueueResult::Queued(1));

    wait_for_status(&first_id, "finished");
    // Wait for the WHOLE chain (B included) to fully settle, not just for the
    // queue to empty or B's file to land — a subprocess can still be running
    // its own trailing steps for a moment after the file it wrote exists.
    wait_idle();
    std::env::remove_var("ONSET_PROJECT");

    let ocf_a =
        primary.join("01_PRODUCTION/20260705_EP101_Day01_MU/Sound_Media/S001/S001_0001.WAV");
    let ocf_b =
        primary.join("01_PRODUCTION/20260705_EP101_Day01_MU/Sound_Media/S002/S002_0001.WAV");
    assert!(ocf_a.exists());
    assert!(ocf_b.exists());

    // The runner told the engine where to declare its roll: without it, an
    // undo could not tell this card from the next one.
    let job = onset_offload::server::runner::get_job(&first_id);
    let snapshot = std::path::PathBuf::from(job["snapshot"].as_str().unwrap());
    let claim = onset_offload::undo::load_claim(&onset_offload::undo::claim_path(&snapshot))
        .unwrap()
        .expect("the job left no claim");
    assert_eq!(claim.roll, "S001");
    assert!(claim.completed);
}

/// mientras hay un job vivo la
/// máquina NO puede dormirse — un DIT cerrando la tapa o el ahorro de energía
/// en batería a mitad de una copia de 400 GB es EL escenario de campo. En
/// macOS el spawn del job se envuelve con `/usr/bin/caffeinate -dims`
/// (display/idle/disk/system): la assertion vive y muere con el proceso.
#[cfg(target_os = "macos")]
#[test]
fn job_spawn_argv_is_wrapped_with_caffeinate_on_macos() {
    let argv = onset_offload::server::runner::keep_awake_argv(vec![
        "onset-offload".into(),
        "workflow".into(),
    ]);
    assert_eq!(argv[0], "/usr/bin/caffeinate");
    assert_eq!(argv[1], "-dims");
    assert_eq!(
        &argv[2..],
        &["onset-offload".to_string(), "workflow".to_string()]
    );
}

/// El envoltorio aplica SOLO al argv del spawn: el `cmd` guardado en el job
/// queda sin envolver porque `job_action_label` indexa `cmd[2]` y la UI lo
/// muestra tal cual (envolverlo desplazaría los índices y rompería labels y
/// notificaciones).
#[test]
fn start_command_job_spawns_through_keep_awake_but_stores_the_bare_cmd() {
    let runner = include_str!("../src/server/runner.rs");
    assert!(
        runner.contains("keep_awake_argv(cmd.clone())"),
        "el spawn debe pasar por keep_awake_argv"
    );
    assert!(
        runner.contains(r#""cmd": cmd.clone()"#),
        "el job debe guardar el cmd SIN envolver (job_action_label indexa cmd[2])"
    );
}

/// config y presets se escriben
/// de forma atómica (temp + rename en el mismo directorio). Un corte de luz a
/// mitad de un `fs::write` in-place trunca el JSON y el DIT pierde su config
/// del día (la carga tolera el JSON roto cayendo a defaults, pero los datos
/// se pierden igual). Con temp+rename, o queda la versión vieja o la nueva —
/// nunca una a medias.
#[test]
fn atomic_write_replaces_content_and_leaves_no_temp_behind() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("nested").join("config.json");

    // Crea padres y escribe la primera versión.
    onset_offload::server::config::atomic_write(&path, b"{\"v\":1}").unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), b"{\"v\":1}");

    // Reemplaza una existente (el rename debe pisar el destino).
    onset_offload::server::config::atomic_write(&path, b"{\"v\":2}").unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), b"{\"v\":2}");

    // Sin temporales huérfanos junto al archivo.
    let leftovers: Vec<_> = std::fs::read_dir(path.parent().unwrap())
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().to_string())
        .filter(|n| n != "config.json")
        .collect();
    assert!(leftovers.is_empty(), "temporales huérfanos: {leftovers:?}");
}

/// save_config y el guardado de presets deben pasar por atomic_write — un
/// fs::write in-place directo reintroduce el truncado por corte de luz.
#[test]
fn config_and_presets_are_saved_atomically() {
    let src = include_str!("../src/server/config.rs");
    assert!(
        !src.contains("std::fs::write"),
        "config.rs no debe escribir in-place; usa atomic_write"
    );
    assert!(
        src.matches("atomic_write(").count() >= 3,
        "save_config y save_user_preset deben usar atomic_write"
    );
}

/// Incidente tester 2026-07-09 (captura real): la app en Windows no descubría
/// NINGUNA unidad — ni la tarjeta ni los discos externos ni el interno —
/// porque platform_storage_paths solo miraba /Volumes (macOS) y /media|/mnt
/// (Linux). En Windows debe enumerar las letras montadas (fijas + extraíbles)
/// con nombre legible tipo Explorador ("LUMIX (L:)") y stats de espacio (el
/// guard "la tarjeta no cabe" las necesita). Corre en Windows real (CI/dev).
#[cfg(windows)]
#[test]
fn windows_descubre_unidades_con_nombre_y_espacio() {
    use onset_offload::server::paths::{list_storage_locations, platform_storage_paths};
    let paths = platform_storage_paths();
    assert!(
        paths
            .iter()
            .any(|p| p.to_string_lossy().to_uppercase().starts_with("C:")),
        "el disco del sistema debe aparecer (el DIT también usa internos): {paths:?}"
    );
    let locations = list_storage_locations(&serde_json::json!({}));
    let c = locations
        .iter()
        .find(|l| {
            l["path"]
                .as_str()
                .unwrap_or("")
                .to_uppercase()
                .starts_with("C:")
        })
        .expect("payload de la unidad del sistema");
    assert!(
        c["total_bytes"].as_u64().unwrap_or(0) > 0,
        "stats de espacio en Windows (GetDiskFreeSpaceExW): {c}"
    );
    assert!(
        !c["name"].as_str().unwrap_or("").is_empty(),
        "nombre legible de la unidad: {c}"
    );
}
