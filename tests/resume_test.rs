//! Resumable copy: checkpoint building blocks, seen from outside the crate.

use std::fs;
use std::process::Command;

use onset_offload::engine::copy::{
    copy_fan_out_multi_resumable, DestinationWriter, LocalWriter, ResumeFrom,
};
use onset_offload::engine::hash::{ExtraAlgos, HashCheckpoint, MultiHasher};

/// `MultiHasher::checkpoint`/`resume` must produce MD5/SHA1 digests matching
/// a single continuous pass over the same bytes (XXH64 is exempt — it
/// restarts fresh on resume and its value is discarded by the caller, who
/// recomputes it separately from the finished file).
#[test]
fn multi_hasher_checkpoint_and_resume_matches_continuous_hash() {
    let data = vec![0xa7u8; 3 * 1024 * 1024];
    let (first, second) = data.split_at(1024 * 1024);
    let algos = ExtraAlgos {
        md5: true,
        sha1: true,
    };

    let mut continuous = MultiHasher::new(algos);
    continuous.update(&data);
    let expected = continuous.finish();

    let mut first_half = MultiHasher::new(algos);
    first_half.update(first);
    let checkpoint = first_half.checkpoint().expect("both md5+sha1 active");

    let mut resumed = MultiHasher::resume(algos, &checkpoint).expect("resume succeeds");
    resumed.update(second);
    let actual = resumed.finish();

    assert_eq!(actual.md5, expected.md5);
    assert_eq!(actual.sha1, expected.sha1);
}

/// The checkpoint is the safety tripwire: if
/// `ExtraAlgos` ever loses md5 or sha1, no checkpoint is produced, so a
/// resume can never trust an unverified prefix.
#[test]
fn checkpoint_is_none_unless_both_legacy_checksums_are_active() {
    let xxh_only = MultiHasher::new(ExtraAlgos::default());
    assert!(xxh_only.checkpoint().is_none());

    let md5_only = MultiHasher::new(ExtraAlgos {
        md5: true,
        sha1: false,
    });
    assert!(md5_only.checkpoint().is_none());
}

fn part_path(dest: &std::path::Path) -> std::path::PathBuf {
    let mut name = dest.file_name().unwrap().to_os_string();
    name.push(".onsetpart");
    dest.with_file_name(name)
}

fn meta_path(dest: &std::path::Path) -> std::path::PathBuf {
    let mut name = dest.file_name().unwrap().to_os_string();
    name.push(".onsetpart.meta");
    dest.with_file_name(name)
}

fn quarantine_path(dest: &std::path::Path) -> std::path::PathBuf {
    let mut name = dest.file_name().unwrap().to_os_string();
    name.push(".onsetpart.quarantine");
    dest.with_file_name(name)
}

fn numbered_quarantine_path(dest: &std::path::Path, suffix: u32) -> std::path::PathBuf {
    let mut path = quarantine_path(dest).into_os_string();
    path.push(format!(".{suffix}"));
    std::path::PathBuf::from(path)
}

/// A `.onsetpart` at exactly `expected_offset` resumes by appending — the
/// finished file must be the untouched prefix plus whatever gets written
/// next, never a truncated or duplicated prefix.
#[test]
fn create_resuming_appends_when_length_matches_exactly() {
    let dir = tempfile::tempdir().unwrap();
    let dest = dir.path().join("clip.mov");
    fs::write(part_path(&dest), b"AAAA").unwrap();

    let mut writer = LocalWriter::create_resuming(&dest, 4).unwrap();
    writer.write_chunk(b"BBBB").unwrap();
    writer.finalize().unwrap();

    assert_eq!(fs::read(&dest).unwrap(), b"AAAABBBB");
}

/// The "ahead" root: its `.onsetpart` is LONGER than the common resume offset
/// (it kept receiving chunks after a sibling root died). It must be
/// truncated to `expected_offset` before appending, or the bytes beyond the
/// offset would be duplicated by the resumed stream.
#[test]
fn create_resuming_truncates_a_longer_partial() {
    let dir = tempfile::tempdir().unwrap();
    let dest = dir.path().join("clip.mov");
    fs::write(part_path(&dest), b"AAAABBBB").unwrap(); // 8 bytes, resume offset is 4

    let mut writer = LocalWriter::create_resuming(&dest, 4).unwrap();
    writer.write_chunk(b"CCCC").unwrap();
    writer.finalize().unwrap();

    assert_eq!(fs::read(&dest).unwrap(), b"AAAACCCC");
}

/// A `.onsetpart` shorter than the expected offset requires explicit recovery;
/// resume must not discard it or silently switch to a fresh copy.
#[test]
fn create_resuming_rejects_and_retains_a_shorter_partial() {
    let dir = tempfile::tempdir().unwrap();
    let dest = dir.path().join("clip.mov");
    fs::write(part_path(&dest), b"AA").unwrap(); // 2 bytes, expected offset is 4

    assert!(LocalWriter::create_resuming(&dest, 4).is_err());
    assert_eq!(fs::read(part_path(&dest)).unwrap(), b"AA");
    assert!(!dest.exists());
}

/// No `.onsetpart` at all is likewise an explicit recovery failure.
#[test]
fn create_resuming_rejects_a_missing_partial() {
    let dir = tempfile::tempdir().unwrap();
    let dest = dir.path().join("clip.mov");

    assert!(LocalWriter::create_resuming(&dest, 4).is_err());
    assert!(!dest.exists());
}

#[cfg(unix)]
#[test]
fn create_resuming_rejects_a_static_symlink_without_touching_its_target() {
    use std::os::unix::fs::symlink;

    let dir = tempfile::tempdir().unwrap();
    let dest = dir.path().join("clip.mov");
    let victim = dir.path().join("victim.bin");
    fs::write(&victim, b"victim intact").unwrap();
    symlink(&victim, part_path(&dest)).unwrap();

    assert!(LocalWriter::create_resuming(&dest, 4).is_err());
    assert_eq!(fs::read(&victim).unwrap(), b"victim intact");
    assert!(!dest.exists());
}

#[test]
fn dropping_a_deferred_resume_retains_the_partial_as_evidence() {
    let dir = tempfile::tempdir().unwrap();
    let dest = dir.path().join("clip.mov");
    fs::write(part_path(&dest), b"AAAA").unwrap();

    let mut writer = LocalWriter::create_resuming_deferred(&dest, 4).unwrap();
    writer.write_chunk(b"BBBB").unwrap();
    drop(writer);

    assert_eq!(fs::read(part_path(&dest)).unwrap(), b"AAAABBBB");
    assert!(!dest.exists());
}

/// End-to-end (engine API only, no `offload.rs` orchestration):
/// two destination roots each already hold the exact same partial prefix on
/// disk, matching a `MultiHasher` checkpoint taken at that offset.
/// `copy_fan_out_multi_resumable` must produce, at BOTH roots, a file
/// byte-identical to a full continuous copy — and a source digest matching
/// a full continuous hash — never a truncated, duplicated, or divergent
/// result at either root.
#[test]
fn copy_fan_out_multi_resumable_continues_from_checkpoint_across_multiple_roots() {
    let dir = tempfile::tempdir().unwrap();
    let source_path = dir.path().join("source.bin");
    let data: Vec<u8> = (0..3 * 1024 * 1024).map(|i| (i % 251) as u8).collect();
    fs::write(&source_path, &data).unwrap();

    let split = 1024 * 1024usize;
    let (prefix, _suffix) = data.split_at(split);

    let algos = ExtraAlgos {
        md5: true,
        sha1: true,
    };
    let mut continuous = MultiHasher::new(algos);
    continuous.update(&data);
    let expected = continuous.finish();

    let mut checkpoint_hasher = MultiHasher::new(algos);
    checkpoint_hasher.update(prefix);
    let checkpoint = checkpoint_hasher.checkpoint().unwrap();

    let dest_a = dir.path().join("root_a").join("clip.bin");
    let dest_b = dir.path().join("root_b").join("clip.bin");
    for dest in [&dest_a, &dest_b] {
        fs::create_dir_all(dest.parent().unwrap()).unwrap();
        fs::write(part_path(dest), prefix).unwrap();
    }

    let writers: Vec<Box<dyn DestinationWriter>> = vec![
        Box::new(LocalWriter::create_resuming(&dest_a, split as u64).unwrap()),
        Box::new(LocalWriter::create_resuming(&dest_b, split as u64).unwrap()),
    ];

    let outcome = copy_fan_out_multi_resumable(
        &source_path,
        writers,
        algos,
        Some(ResumeFrom {
            offset: split as u64,
            checkpoint,
        }),
        None,
        None,
    )
    .expect("resumed copy succeeds");

    assert!(outcome.destinations.iter().all(|d| d.result.is_ok()));
    assert_eq!(outcome.source_md5, expected.md5);
    assert_eq!(outcome.source_sha1, expected.sha1);
    assert_eq!(fs::read(&dest_a).unwrap(), data);
    assert_eq!(fs::read(&dest_b).unwrap(), data);
}

/// Mirrors `offload.rs`'s private `ResumeMeta` field-for-field (same JSON
/// shape, no `#[serde(rename)]` anywhere) so this test can write a sidecar
/// the real binary will accept, without exposing that type outside the crate.
#[derive(serde::Serialize)]
struct TestResumeMeta {
    source_size: u64,
    source_mtime_nanos: i64,
    offset: u64,
    checkpoint: HashCheckpoint,
}

/// Full end-to-end resume through the real `onset-offload offload ingest` CLI
///. Models "interrupted mid-copy"
/// by hand-crafting a valid `.onsetpart` + checkpoint sidecar — the plan's own
/// documented alternative to a timing-based `kill -9` drill.
///
/// Proven WITHOUT depending on progress-line timing: right before the second
/// run, the source's PREFIX (the range before the checkpoint's offset) is
/// corrupted in place, preserving size and mtime. A genuine resume never
/// re-reads that range, so the finished file is still byte-correct (its
/// prefix came from the `.onsetpart`, written before the corruption). If the
/// code silently fell back to a full copy instead, the corrupted bytes would
/// leak into the final file and this assertion would catch it.
#[test]
fn ingest_resumes_partial_onsetpart() {
    let bin = env!("CARGO_BIN_EXE_onset-offload");
    let tmp = tempfile::tempdir().unwrap();
    let source_dir = tmp.path().join("card");
    let rel = "CLIP/B_CAM_0001.MXF";
    let source_file = source_dir.join(rel);
    let data: Vec<u8> = (0..3 * 1024 * 1024).map(|i| (i % 199) as u8).collect();
    fs::create_dir_all(source_file.parent().unwrap()).unwrap();
    fs::write(&source_file, &data).unwrap();

    let primary = tmp.path().join("primary").join("DEMO_FILM");
    let project_path = tmp.path().join("project.json");
    let args = [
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
        source_dir.to_str().unwrap(),
    ];

    // First run: a normal, full, correct copy — the simplest reliable way to
    // learn `dest`'s real path without re-implementing the Netflix-FI layout
    // convention inside the test.
    let out = Command::new(bin)
        .args(args)
        .env("ONSET_PROJECT", &project_path)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    let manifest_path = stdout
        .lines()
        .find_map(|l| l.strip_prefix("manifest: "))
        .expect("first run prints a manifest path");
    let csv_text = fs::read_to_string(manifest_path).unwrap();
    let mut reader = csv::Reader::from_reader(csv_text.as_bytes());
    let headers = reader.headers().unwrap().clone();
    let dest_col = headers
        .iter()
        .position(|h| h == "destination_path")
        .unwrap();
    let record = reader.records().next().unwrap().unwrap();
    let dest = std::path::PathBuf::from(&record[dest_col]);
    assert_eq!(fs::read(&dest).unwrap(), data);

    // Craft the checkpoint from the ORIGINAL, uncorrupted prefix.
    let offset = 1024 * 1024u64;
    let prefix = &data[..offset as usize];
    let mut hasher = MultiHasher::new(ExtraAlgos {
        md5: true,
        sha1: true,
    });
    hasher.update(prefix);
    let checkpoint = hasher.checkpoint().unwrap();
    let source_mtime = fs::metadata(&source_file).unwrap().modified().unwrap();
    let source_mtime_nanos = source_mtime
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos() as i64;

    fs::remove_file(&dest).unwrap();
    fs::write(part_path(&dest), prefix).unwrap();
    let meta = TestResumeMeta {
        source_size: data.len() as u64,
        source_mtime_nanos,
        offset,
        checkpoint,
    };
    fs::write(meta_path(&dest), serde_json::to_string(&meta).unwrap()).unwrap();

    // Auditoría B02: corromper el prefijo de la fuente IN PLACE — mismo tamaño,
    // misma mtime — es exactamente el vector que un resume ingenuo NO detecta
    // (nunca relee ese rango; el hash de fuente sale del checkpoint + destino).
    // Antes el resume "tenía éxito" reproduciendo los bytes VIEJOS y sellaba un
    // Frankenstein. La re-verificación forzada de fuente tras un resume debe
    // ahora CAZARLO: releer la fuente entera, ver que no respalda el digest y
    // fallar en vez de certificar.
    let mut corrupted = data.clone();
    for b in &mut corrupted[..offset as usize] {
        *b ^= 0xff;
    }
    fs::write(&source_file, &corrupted).unwrap();
    let f = fs::OpenOptions::new()
        .write(true)
        .open(&source_file)
        .unwrap();
    f.set_modified(source_mtime).unwrap();
    drop(f);

    // Existing evidence must never be overwritten when the failed partial is
    // quarantined; the new run must allocate the numbered sibling.
    fs::write(quarantine_path(&dest), b"older evidence").unwrap();

    // Second run: the pre-resume barrier compares the source and partial
    // prefixes before appending, fails, manifests the reason, and quarantines
    // the untouched partial under a non-releaseable name.
    let out2 = Command::new(bin)
        .args(args)
        .env("ONSET_PROJECT", &project_path)
        .output()
        .unwrap();
    let stdout2 = String::from_utf8_lossy(&out2.stdout).to_string();
    assert!(
        !out2.status.success(),
        "un prefijo de fuente cambiado (igual tamaño+mtime) NO debe certificarse \
         como copia verificada; stdout:\n{stdout2}"
    );
    assert!(
        stdout2.contains("failed : 1"),
        "el fallo debe quedar reflejado en el resumen; \
         stdout:\n{stdout2}"
    );
    assert!(
        !dest.exists(),
        "un resume fallido nunca debe publicar el nombre OCF final: {}",
        dest.display()
    );
    assert_eq!(
        fs::read(quarantine_path(&dest)).unwrap(),
        b"older evidence",
        "una cuarentena anterior nunca debe sobrescribirse"
    );
    assert_eq!(
        fs::read(numbered_quarantine_path(&dest, 1)).unwrap(),
        prefix,
        "el parcial rechazado debe quedar como evidencia explícita no publicable"
    );

    let manifest_path = stdout2
        .lines()
        .find_map(|line| line.strip_prefix("manifest: "))
        .expect("el fallo de resume también genera manifest");
    let manifest = fs::read_to_string(manifest_path).unwrap();
    assert!(manifest.contains("failed"));
    assert!(manifest.contains("RESUME PREFIX"));
    assert!(manifest.contains("onsetpart.quarantine.1"));
}
