// Sound transcription
// cross-midnight case. Hermetic: whisper is a fake script and ffmpeg is
// bypassed via an injected copy extractor.
//
// POSIX-only harness: the fake whisper is a `sh` script made executable via
// mode bits — neither exists on Windows. Found by the first real windows-rust
// CI run (2026-07-08, run 28755947686): this file failed the whole job at
// compile time (E0433/E0599).
#![cfg(unix)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use onset_offload::transcribe::{
    find_whisper_bin, model_dest, model_url, read_bwf_metadata, resolve_whisper_model,
    resolve_whisper_model_in, run_transcribe_sound, volume_has_sound_files, whisper_argv,
    TranscribeRequest,
};

const SHOOTDAY: &str = "20260612_EP101_Day02_MU";
const PRE: &str = "20260612_EP101_Day02_MU";
const POST: &str = "20260613_EP101_Day02_MU";

const IXML: &[u8] = b"<?xml version=\"1.0\" encoding=\"UTF-8\"?>\
<BWFXML><IXML_VERSION>1.5</IXML_VERSION>\
<SCENE>12A</SCENE><TAKE>03</TAKE>\
<TRACK_LIST><TRACK_COUNT>2</TRACK_COUNT>\
<TRACK><CHANNEL_INDEX>1</CHANNEL_INDEX><NAME>BOOM</NAME></TRACK>\
<TRACK><CHANNEL_INDEX>2</CHANNEL_INDEX><NAME>LAV CONSUELO</NAME></TRACK>\
</TRACK_LIST></BWFXML>";

fn mkdirs(path: &Path) {
    fs::create_dir_all(path).unwrap();
}

fn chunk(id: &[u8; 4], payload: &[u8]) -> Vec<u8> {
    let mut v = id.to_vec();
    v.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    v.extend_from_slice(payload);
    if payload.len() % 2 == 1 {
        v.push(0);
    }
    v
}

fn write_wav_with_ixml(path: &Path) {
    // struct.pack("<HHIIHH", 1, 1, 16000, 32000, 2, 16)
    let mut fmt = Vec::new();
    fmt.extend_from_slice(&1u16.to_le_bytes());
    fmt.extend_from_slice(&1u16.to_le_bytes());
    fmt.extend_from_slice(&16000u32.to_le_bytes());
    fmt.extend_from_slice(&32000u32.to_le_bytes());
    fmt.extend_from_slice(&2u16.to_le_bytes());
    fmt.extend_from_slice(&16u16.to_le_bytes());
    let mut body = chunk(b"fmt ", &fmt);
    body.extend(chunk(b"iXML", IXML));
    body.extend(chunk(b"data", &[0u8; 32]));
    let mut riff = b"RIFF".to_vec();
    riff.extend_from_slice(&((4 + body.len()) as u32).to_le_bytes());
    riff.extend_from_slice(b"WAVE");
    riff.extend_from_slice(&body);
    if let Some(parent) = path.parent() {
        mkdirs(parent);
    }
    fs::write(path, riff).unwrap();
}

fn make_fake_whisper(tmp: &Path) -> (PathBuf, PathBuf) {
    let log = tmp.join("whisper_calls.log");
    let script = tmp.join("fake-whisper-cli");
    let body = format!(
        "#!/bin/sh\n\
         out=\"\"\n\
         prev=\"\"\n\
         for arg in \"$@\"; do\n\
         if [ \"$prev\" = \"--output-file\" ]; then out=\"$arg\"; fi\n\
         prev=\"$arg\"\n\
         done\n\
         printf '%s\\n' \"$*\" >> \"{log}\"\n\
         echo transcripcion > \"$out.txt\"\n\
         echo 1 > \"$out.srt\"\n\
         echo '{{}}' > \"$out.json\"\n",
        log = log.display()
    );
    fs::write(&script, body).unwrap();
    let mut perms = fs::metadata(&script).unwrap().permissions();
    perms.set_mode(0o755);
    fs::set_permissions(&script, perms).unwrap();
    (script, log)
}

fn copy_extract(src: &Path, dst: &Path) -> Result<(), String> {
    fs::copy(src, dst).map(|_| ()).map_err(|e| e.to_string())
}

fn log_lines(log: &Path) -> usize {
    fs::read_to_string(log)
        .map(|t| t.lines().count())
        .unwrap_or(0)
}

fn base_req(tmp: &Path, whisper: &Path, model: &Path) -> TranscribeRequest {
    TranscribeRequest {
        root: tmp.join("primary"),
        root2: None,
        shootday: SHOOTDAY.to_string(),
        language: "es".to_string(),
        whisper_bin: Some(whisper.display().to_string()),
        whisper_bin_env: None,
        model: Some(model.display().to_string()),
        model_env: None,
        models_dir: tmp.join("unused_models"),
        force: false,
        source: None,
        volumes_dir: tmp.join("Volumes"),
        layout: Default::default(),
    }
}

fn make_model(tmp: &Path) -> PathBuf {
    let m = tmp.join("ggml-test.bin");
    fs::write(&m, b"m").unwrap();
    m
}

// --- BWF / iXML --------------------------------------------------------------

#[test]
fn read_bwf_metadata_parses_scene_take_and_tracks() {
    let tmp = tempfile::tempdir().unwrap();
    let wav = tmp.path().join("T01.wav");
    write_wav_with_ixml(&wav);

    let meta = read_bwf_metadata(&wav);

    assert_eq!(meta.scene, "12A");
    assert_eq!(meta.take, "03");
    assert_eq!(meta.tracks, "BOOM, LAV CONSUELO");
}

#[test]
fn read_bwf_metadata_tolerates_non_wav() {
    let tmp = tempfile::tempdir().unwrap();
    let bogus = tmp.path().join("x.wav");
    fs::write(&bogus, b"not a riff file").unwrap();

    let meta = read_bwf_metadata(&bogus);

    assert!(meta.scene.is_empty() && meta.take.is_empty());
}

// --- tool/model resolution ---------------------------------------------------

#[test]
fn find_whisper_bin_priority() {
    assert_eq!(
        find_whisper_bin(Some("/flag"), Some("/env")),
        Some("/flag".to_string())
    );
    assert_eq!(
        find_whisper_bin(None, Some("/env")),
        Some("/env".to_string())
    );
}

#[test]
fn resolve_whisper_model_priority() {
    let tmp = tempfile::tempdir().unwrap();
    let models = tmp.path().join("models");
    mkdirs(&models);
    fs::write(models.join("ggml-small.bin"), vec![b's'; 10]).unwrap();
    fs::write(models.join("ggml-large-v3.bin"), vec![b'l'; 100]).unwrap();

    assert_eq!(
        resolve_whisper_model(Some("/flag.bin"), Some("/env.bin"), &models),
        Some("/flag.bin".to_string())
    );
    assert_eq!(
        resolve_whisper_model(None, Some("/env.bin"), &models),
        Some("/env.bin".to_string())
    );
    // Largest ggml wins.
    assert_eq!(
        resolve_whisper_model(None, None, &models),
        Some(models.join("ggml-large-v3.bin").display().to_string())
    );
    assert_eq!(
        resolve_whisper_model(None, None, &tmp.path().join("missing")),
        None
    );
}

// The shipping app bundles a read-only model so transcription works offline out
// of the box, but a model the operator downloaded must still win (quality upgrade
// without a new build). `resolve_whisper_model_in` is the pure, dir-injected core
// (writable dir first, then the bundled dir) — tested with no process-global env
// so it never races the parallel orchestration tests in this file.
#[test]
fn resolve_whisper_model_in_prefers_writable_then_bundle() {
    let tmp = tempfile::tempdir().unwrap();
    let writable = tmp.path().join("writable");
    let bundle = tmp.path().join("bundle");
    mkdirs(&writable);
    mkdirs(&bundle);
    // The bundled default is the big one; the operator downloaded a small one.
    fs::write(bundle.join("ggml-large-v3.bin"), vec![b'l'; 500]).unwrap();
    fs::write(writable.join("ggml-base.bin"), vec![b'b'; 50]).unwrap();
    let dirs = [writable.clone(), bundle.clone()];

    // Explicit flag / env always win over any directory.
    assert_eq!(
        resolve_whisper_model_in(Some("/flag.bin"), None, &dirs),
        Some("/flag.bin".to_string())
    );
    assert_eq!(
        resolve_whisper_model_in(None, Some("/env.bin"), &dirs),
        Some("/env.bin".to_string())
    );

    // No flag/env: a model in the writable dir wins over the bundled default,
    // even though it is smaller (user override beats the shipped model).
    assert_eq!(
        resolve_whisper_model_in(None, None, &dirs),
        Some(writable.join("ggml-base.bin").display().to_string())
    );

    // Writable dir empty (e.g. a stale models dir from a failed download): fall
    // through to the bundled model so the app still transcribes offline.
    fs::remove_file(writable.join("ggml-base.bin")).unwrap();
    assert_eq!(
        resolve_whisper_model_in(None, None, &dirs),
        Some(bundle.join("ggml-large-v3.bin").display().to_string())
    );

    // Nothing anywhere → None (caller surfaces the clear "no model" error).
    fs::remove_file(bundle.join("ggml-large-v3.bin")).unwrap();
    assert_eq!(resolve_whisper_model_in(None, None, &dirs), None);
    assert_eq!(resolve_whisper_model_in(None, None, &[]), None);
}

#[test]
fn whisper_argv_is_built_by_single_wrapper() {
    let argv = whisper_argv(
        "/opt/whisper-cli",
        "/m/ggml.bin",
        Path::new("/in16k.wav"),
        Path::new("/out/T01"),
        "es",
    );
    assert_eq!(argv[0], "/opt/whisper-cli");
    assert!(argv.iter().any(|a| a == "-m") && argv.iter().any(|a| a == "/m/ggml.bin"));
    for flag in [
        "--output-txt",
        "--output-srt",
        "--output-json",
        "--output-file",
        "--language",
    ] {
        assert!(argv.iter().any(|a| a == flag), "missing {flag}");
    }
    assert!(argv.iter().any(|a| a == "/out/T01"));
    assert!(argv.iter().any(|a| a == "/in16k.wav"));
}

#[test]
fn model_url_and_dest() {
    assert_eq!(
        model_url("small"),
        "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-small.bin"
    );
    assert_eq!(
        model_dest("small", Path::new("/models")),
        PathBuf::from("/models/ggml-small.bin")
    );
}

#[test]
fn volume_sound_probe_is_depth_limited() {
    let tmp = tempfile::tempdir().unwrap();
    let volume = tmp.path().join("DISK");
    write_wav_with_ixml(
        &volume
            .join("a")
            .join("b")
            .join("c")
            .join("d")
            .join("e")
            .join("profundo.wav"),
    );
    assert!(!volume_has_sound_files(&volume, 4));

    write_wav_with_ixml(&volume.join("20260611").join("toma.wav"));
    assert!(volume_has_sound_files(&volume, 4));
}

// --- orchestration -----------------------------------------------------------

#[test]
fn transcribe_sound_writes_outputs_report_and_mirror() {
    let tmp = tempfile::tempdir().unwrap();
    let (whisper, log) = make_fake_whisper(tmp.path());
    let model = make_model(tmp.path());
    mkdirs(&tmp.path().join("backup"));
    write_wav_with_ixml(
        &tmp.path()
            .join("primary")
            .join("01_PRODUCTION")
            .join(SHOOTDAY)
            .join("Sound_Media")
            .join("S001")
            .join("T01.wav"),
    );
    let mut req = base_req(tmp.path(), &whisper, &model);
    req.root2 = Some(tmp.path().join("backup"));

    run_transcribe_sound(&req, copy_extract).unwrap();

    let out_dir = tmp
        .path()
        .join("primary")
        .join("02_DAILIES")
        .join(SHOOTDAY)
        .join("TRANSCRIPTS");
    for ext in ["txt", "srt", "json"] {
        assert!(out_dir.join("S001").join(format!("T01.{ext}")).exists());
    }
    let report =
        fs::read_to_string(out_dir.join(format!("{SHOOTDAY}_transcripts_report.md"))).unwrap();
    assert!(report.contains("12A") && report.contains("03") && report.contains("BOOM"));
    assert!(tmp
        .path()
        .join("backup")
        .join("02_DAILIES")
        .join(SHOOTDAY)
        .join("TRANSCRIPTS")
        .join("S001")
        .join("T01.txt")
        .exists());

    // Idempotent re-run does not invoke the fake again.
    let before = log_lines(&log);
    run_transcribe_sound(&req, copy_extract).unwrap();
    assert_eq!(log_lines(&log), before);
}

#[test]
fn transcribe_sound_fails_without_model() {
    let tmp = tempfile::tempdir().unwrap();
    let (whisper, _log) = make_fake_whisper(tmp.path());
    write_wav_with_ixml(
        &tmp.path()
            .join("primary")
            .join("01_PRODUCTION")
            .join(SHOOTDAY)
            .join("Sound_Media")
            .join("S001")
            .join("T01.wav"),
    );
    let mut req = base_req(tmp.path(), &whisper, Path::new("/nope.bin"));
    req.model = None;
    req.model_env = None;
    req.models_dir = tmp.path().join("no_models");

    let err = run_transcribe_sound(&req, copy_extract).unwrap_err();
    assert!(err.contains("modelo"));
}

#[test]
fn transcribe_sound_requires_mounted_root() {
    let tmp = tempfile::tempdir().unwrap();
    let (whisper, _log) = make_fake_whisper(tmp.path());
    let model = make_model(tmp.path());
    let req = base_req(tmp.path(), &whisper, &model); // primary does not exist

    let err = run_transcribe_sound(&req, copy_extract).unwrap_err();
    assert!(err.contains("no esta montado"));
}

#[test]
fn transcribe_sound_falls_back_to_card_source() {
    let tmp = tempfile::tempdir().unwrap();
    let (whisper, log) = make_fake_whisper(tmp.path());
    let model = make_model(tmp.path());
    let card = tmp.path().join("833 SD2");
    write_wav_with_ixml(&card.join("20260611").join("104-T001.wav"));
    write_wav_with_ixml(&card.join("T02.wav"));
    write_wav_with_ixml(&card.join(".Trashes").join("fantasma.wav"));
    mkdirs(&tmp.path().join("primary"));
    let mut req = base_req(tmp.path(), &whisper, &model);
    req.source = Some(card.display().to_string());

    run_transcribe_sound(&req, copy_extract).unwrap();

    let out_dir = tmp
        .path()
        .join("primary")
        .join("02_DAILIES")
        .join(SHOOTDAY)
        .join("TRANSCRIPTS")
        .join("833_SD2");
    assert!(out_dir.join("104-T001.txt").exists());
    assert!(out_dir.join("T02.txt").exists());
    assert!(!out_dir.join("fantasma.txt").exists());
    assert_eq!(log_lines(&log), 2);
}

#[test]
fn transcribe_sound_prefers_ingested_over_card() {
    let tmp = tempfile::tempdir().unwrap();
    let (whisper, log) = make_fake_whisper(tmp.path());
    let model = make_model(tmp.path());
    let card = tmp.path().join("833 SD2");
    write_wav_with_ixml(&card.join("T01.wav"));
    write_wav_with_ixml(
        &tmp.path()
            .join("primary")
            .join("01_PRODUCTION")
            .join(SHOOTDAY)
            .join("Sound_Media")
            .join("S001")
            .join("T01.wav"),
    );
    let mut req = base_req(tmp.path(), &whisper, &model);
    req.source = Some(card.display().to_string());

    run_transcribe_sound(&req, copy_extract).unwrap();

    let out_dir = tmp
        .path()
        .join("primary")
        .join("02_DAILIES")
        .join(SHOOTDAY)
        .join("TRANSCRIPTS");
    assert!(out_dir.join("S001").join("T01.txt").exists());
    assert!(!out_dir.join("833_SD2").exists());
    assert_eq!(log_lines(&log), 1);
}

#[test]
fn transcribe_sound_autodetects_mounted_card() {
    let tmp = tempfile::tempdir().unwrap();
    let (whisper, log) = make_fake_whisper(tmp.path());
    let model = make_model(tmp.path());
    let volumes = tmp.path().join("Volumes");
    write_wav_with_ixml(
        &volumes
            .join("833 SD1")
            .join("20260611")
            .join("104-T001.wav"),
    );
    write_wav_with_ixml(&volumes.join("AAA WORK").join("musica").join("tema.wav"));
    mkdirs(&volumes.join("ZZ VACIO"));
    mkdirs(&tmp.path().join("primary"));
    let mut req = base_req(tmp.path(), &whisper, &model);
    req.source = Some(volumes.join("833 SD2").display().to_string()); // requested card not mounted
    req.volumes_dir = volumes.clone();

    run_transcribe_sound(&req, copy_extract).unwrap();

    let out_dir = tmp
        .path()
        .join("primary")
        .join("02_DAILIES")
        .join(SHOOTDAY)
        .join("TRANSCRIPTS");
    assert!(out_dir.join("833_SD1").join("104-T001.txt").exists());
    assert!(!out_dir.join("AAA_WORK").exists());
    assert_eq!(log_lines(&log), 1);
}

#[test]
fn transcribe_sound_error_lists_sound_media_and_card() {
    let tmp = tempfile::tempdir().unwrap();
    let (whisper, _log) = make_fake_whisper(tmp.path());
    let model = make_model(tmp.path());
    let card = tmp.path().join("833 SD2");
    mkdirs(&card); // exists but empty
    mkdirs(&tmp.path().join("primary"));
    let mut req = base_req(tmp.path(), &whisper, &model);
    req.source = Some(card.display().to_string());

    let err = run_transcribe_sound(&req, copy_extract).unwrap_err();
    assert!(err.contains("Sound_Media"));
    assert!(err.contains("ni en la tarjeta"));
    assert!(err.contains("833 SD2"));
}

#[test]
fn transcribe_sound_idempotent_with_dotted_stems() {
    let tmp = tempfile::tempdir().unwrap();
    let (whisper, log) = make_fake_whisper(tmp.path());
    let model = make_model(tmp.path());
    write_wav_with_ixml(
        &tmp.path()
            .join("primary")
            .join("01_PRODUCTION")
            .join(SHOOTDAY)
            .join("Sound_Media")
            .join("S001")
            .join("104.5-T003.wav"),
    );
    let req = base_req(tmp.path(), &whisper, &model);

    run_transcribe_sound(&req, copy_extract).unwrap();
    let out_dir = tmp
        .path()
        .join("primary")
        .join("02_DAILIES")
        .join(SHOOTDAY)
        .join("TRANSCRIPTS")
        .join("S001");
    assert!(out_dir.join("104.5-T003.txt").exists());

    let before = log_lines(&log);
    run_transcribe_sound(&req, copy_extract).unwrap();
    assert_eq!(log_lines(&log), before);
}

// --- cross-midnight ----------------------------------------------------------

#[test]
fn transcribe_reads_sound_from_post_midnight_and_writes_canonical() {
    let tmp = tempfile::tempdir().unwrap();
    let (whisper, _log) = make_fake_whisper(tmp.path());
    let model = make_model(tmp.path());
    let primary = tmp.path().join("primary");
    // Camera-only pre-midnight folder; the sound roll lands post-midnight.
    mkdirs(
        &primary
            .join("01_PRODUCTION")
            .join(PRE)
            .join("Camera_Media")
            .join("C1_A001"),
    );
    write_wav_with_ixml(
        &primary
            .join("01_PRODUCTION")
            .join(POST)
            .join("Sound_Media")
            .join("S001")
            .join("T01.wav"),
    );
    let mut req = base_req(tmp.path(), &whisper, &model);
    req.shootday = POST.to_string(); // operator runs after midnight

    run_transcribe_sound(&req, copy_extract).unwrap();

    let out_dir = primary.join("02_DAILIES").join(PRE).join("TRANSCRIPTS");
    assert!(out_dir.join("S001").join("T01.txt").exists());
    assert!(out_dir
        .join(format!("{PRE}_transcripts_report.md"))
        .exists());
}
