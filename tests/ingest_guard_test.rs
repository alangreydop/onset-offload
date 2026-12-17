//! fuente y destino solapados — destino dentro de la
//! tarjeta, o fuente dentro del árbol de escritura del proyecto — es el
//! error humano que escribe DENTRO de la única copia mientras se lee.
//! Se canonicalizan las rutas al ingestar y se rechaza el solape en
//! cualquier dirección, antes de escribir un solo byte.

use std::fs;
use std::path::{Path, PathBuf};

use onset_offload::offload;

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

/// El caso mortal: elegir la propia tarjeta (o una carpeta dentro de ella)
/// como destino. Se rechaza sin escribir nada dentro de la fuente.
#[test]
fn ingest_refuses_a_destination_inside_the_source_card() {
    let tmp = tempfile::tempdir().unwrap();
    let source = card_with_one_clip(tmp.path());
    let root = source.join("backup_en_la_tarjeta");

    let err = offload::ingest(&request(&source, &root))
        .expect_err("a destination inside the source card must be refused");
    let msg = err.to_string();
    assert!(
        msg.contains("solapa") || msg.contains("overlap"),
        "refusal must explain the overlap: {msg}"
    );
    // La tarjeta queda intacta: solo CLIP/ dentro.
    let entries: Vec<String> = fs::read_dir(&source)
        .unwrap()
        .filter_map(Result::ok)
        .map(|e| e.file_name().to_string_lossy().to_string())
        .collect();
    assert_eq!(
        entries,
        vec!["CLIP"],
        "nothing may be written into the card"
    );
}

/// La inversa: usar como FUENTE una carpeta dentro del árbol de escritura
/// del mismo proyecto/día (p. ej. re-ingestar el roll ya sellado hacia sí
/// mismo). Leer y escribir el mismo árbol a la vez se rechaza.
#[test]
fn ingest_refuses_a_source_inside_the_destination_tree() {
    let tmp = tempfile::tempdir().unwrap();
    let source = card_with_one_clip(tmp.path());
    let root = tmp.path().join("primary").join("PROJ");
    // Ingesta legítima primero.
    offload::ingest(&request(&source, &root)).unwrap();
    let sealed_roll = root.join("01_PRODUCTION/20260608_EP101_Day01_MU/Camera_Media/B_CAM_A001");
    assert!(sealed_roll.is_dir());

    // Re-ingestar el roll sellado usando el MISMO árbol como destino.
    let err = offload::ingest(&request(&sealed_roll, &root))
        .expect_err("a source inside the destination tree must be refused");
    let msg = err.to_string();
    assert!(
        msg.contains("solapa") || msg.contains("overlap"),
        "refusal must explain the overlap: {msg}"
    );
}

/// Sin falsos positivos: carpetas hermanas del mismo disco son el caso
/// normal de campo (tarjeta montada y SSD del proyecto) y deben pasar.
#[test]
fn sibling_folders_on_the_same_disk_still_ingest_fine() {
    let tmp = tempfile::tempdir().unwrap();
    let source = card_with_one_clip(tmp.path());
    let root = tmp.path().join("primary").join("PROJ");

    let summary = offload::ingest(&request(&source, &root)).unwrap();
    assert_eq!(summary.copied, 1);
    assert_eq!(summary.failed, 0);
}

/// A failed copy says which file and why, not only how many failed.
#[test]
fn a_failed_copy_names_the_first_cause() {
    let tmp = tempfile::tempdir().unwrap();
    let source = card_with_one_clip(tmp.path());
    let root = tmp.path().join("disk");
    let good = offload::ingest(&request(&source, &root)).unwrap();
    assert_eq!(good.first_failure, None);

    // Another card with the same roll number.
    fs::write(source.join("CLIP/B_CAM_0001.MXF"), b"another card").unwrap();
    let bad = offload::ingest(&request(&source, &root)).unwrap();
    assert_eq!(bad.failed, 1);
    let cause = bad.first_failure.unwrap();
    assert!(
        cause.contains("CLIP/B_CAM_0001.MXF: existe distinto"),
        "{cause}"
    );
}
