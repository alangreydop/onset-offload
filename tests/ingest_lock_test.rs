//! dos instancias (GUI + CLI, o doble GUI) no pueden
//! ingestar el mismo roll a la vez. La cola serial es in-process; entre
//! procesos el guard es un lockfile por roll-dir (`.oo-ingest.lock` con el
//! PID dentro, creado O_EXCL, limpiado al terminar). Dotfile a propósito:
//! los walkers de copia/MHL/completeness saltan ocultos, así que el lock
//! jamás aparece como "extra" en ningún gate.

use std::fs;
use std::path::{Path, PathBuf};

use onset_offload::offload;
use onset_offload::project::LayoutSpec;

fn card_with_one_clip(tmp: &Path) -> PathBuf {
    let source = tmp.join("card");
    fs::create_dir_all(source.join("CLIP")).unwrap();
    fs::write(source.join("CLIP").join("B_CAM_0001.MXF"), b"payload").unwrap();
    source
}

fn request(source: &Path, root: &Path) -> offload::IngestRequest {
    offload::IngestRequest {
        root: root.to_path_buf(),
        root2: None,
        shootday: "20260608_EP101_Day01_MU".into(),
        camera: "B_CAM".into(),
        roll: Some("B_CAM_A001".into()),
        source: source.to_path_buf(),
        layout: "netflix-fi".into(),
        media_kind: "camera".into(),
        dry_run: false,
        overwrite: false,
        parallel_destinations: false,
        verify_source: false,
        no_resume: false,
        project: Default::default(),
    }
}

fn roll_lock_path(root: &Path) -> PathBuf {
    offload::camera_ocf_dir(
        &LayoutSpec::default(),
        root,
        "20260608_EP101_Day01_MU",
        "netflix-fi",
        Some("B_CAM_A001"),
        "camera",
    )
    .unwrap()
    .join(".oo-ingest.lock")
}

/// El caso: otro proceso VIVO ya está copiando este roll. La
/// segunda ingesta debe RECHAZAR con mensaje claro, sin tocar la copia en
/// curso ni su lock.
#[test]
fn ingest_refuses_a_roll_locked_by_a_live_process() {
    let tmp = tempfile::tempdir().unwrap();
    let source = card_with_one_clip(tmp.path());
    let root = tmp.path().join("primary").join("PROJ");
    let lock = roll_lock_path(&root);
    fs::create_dir_all(lock.parent().unwrap()).unwrap();
    // Nuestro propio PID: un proceso vivo garantizado.
    fs::write(&lock, std::process::id().to_string()).unwrap();

    let err = offload::ingest(&request(&source, &root))
        .expect_err("a locked roll must refuse the second ingest");
    let msg = err.to_string();
    assert!(
        msg.contains("ingesta") || msg.contains("ingest"),
        "the refusal must explain there is a running ingest: {msg}"
    );
    // La copia rival no se toca: ni archivo copiado ni lock alterado.
    let dest_clip = lock.parent().unwrap().join("CLIP").join("B_CAM_0001.MXF");
    assert!(!dest_clip.exists(), "refused ingest must not copy anything");
    assert_eq!(
        fs::read_to_string(&lock).unwrap(),
        std::process::id().to_string(),
        "the live holder's lock must stay untouched"
    );
}

/// Lock huérfano de un proceso MUERTO (crash/kill -9 a mitad de copia): se
/// limpia solo y la ingesta procede; al terminar bien, el lock desaparece.
#[test]
fn ingest_clears_a_stale_lock_and_cleans_up_after_itself() {
    let tmp = tempfile::tempdir().unwrap();
    let source = card_with_one_clip(tmp.path());
    let root = tmp.path().join("primary").join("PROJ");
    let lock = roll_lock_path(&root);
    fs::create_dir_all(lock.parent().unwrap()).unwrap();
    // Un PID garantizado muerto: hijo ya esperado (reaped).
    let mut child = std::process::Command::new(std::env::current_exe().unwrap())
        .arg("--list")
        .stdout(std::process::Stdio::null())
        .spawn()
        .expect("spawn test process");
    let dead_pid = child.id();
    child.wait().unwrap();
    fs::write(&lock, dead_pid.to_string()).unwrap();

    let summary = offload::ingest(&request(&source, &root)).unwrap();
    assert_eq!(summary.copied, 1);
    assert_eq!(summary.failed, 0);
    let dest_clip = lock.parent().unwrap().join("CLIP").join("B_CAM_0001.MXF");
    assert!(dest_clip.exists(), "stale lock must not block the ingest");
    assert!(
        !lock.exists(),
        "the lock must be removed when the ingest finishes"
    );
}

/// Ingesta normal sin lock previo: adquiere y libera sin dejar rastro, en
/// TODOS los roots (el backup también se lockea — es el mismo roll).
#[test]
fn dual_destination_ingest_locks_and_releases_both_roots() {
    let tmp = tempfile::tempdir().unwrap();
    let source = card_with_one_clip(tmp.path());
    let primary = tmp.path().join("primary").join("PROJ");
    let backup = tmp.path().join("backup").join("PROJ");
    let mut req = request(&source, &primary);
    req.root2 = Some(backup.clone());
    req.parallel_destinations = true;

    let summary = offload::ingest(&req).unwrap();
    assert_eq!(summary.copied, 2);
    for root in [&primary, &backup] {
        assert!(
            !roll_lock_path(root).exists(),
            "no lock may remain on {} after a clean finish",
            root.display()
        );
    }
}
