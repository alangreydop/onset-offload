//! un symlink-loop en una fuente de carpeta (APFS; las
//! tarjetas FAT/exFAT no tienen symlinks). El RED reveló el modo de fallo
//! REAL: el walker no giraba para siempre (el OS corta con ELOOP a ~16
//! niveles de resolución) sino que devolvía cada archivo ~16 veces con
//! rutas fantasma a través del ciclo — 16 copias duplicadas del mismo
//! clip y manifest basura en una ingesta. `collect_files` detecta dirs ya
//! visitados por identidad canónica y recorre cada dir real una sola vez.
//!
//! Solo POSIX: `std::os::unix::fs::symlink` no existe en Windows (y crear
//! symlinks allí exige privilegios); el caso de campo es un cart APFS.
#![cfg(unix)]

use std::fs;
use std::sync::mpsc;
use std::time::Duration;

use onset_offload::common::{collect_files, collect_files_checked};

/// El caso: `a/b/loop -> a`. El walker debe terminar (no
/// colgarse) y devolver exactamente los archivos reales una sola vez.
#[test]
#[cfg(unix)]
fn collect_files_survives_a_symlink_loop() {
    let tmp = tempfile::tempdir().unwrap();
    let a = tmp.path().join("a");
    let b = a.join("b");
    fs::create_dir_all(&b).unwrap();
    fs::write(a.join("real_1.mov"), b"x").unwrap();
    fs::write(b.join("real_2.mov"), b"y").unwrap();
    std::os::unix::fs::symlink(&a, b.join("loop")).unwrap();

    // En un hilo con presupuesto: si el walker cicla, el test falla por
    // timeout en vez de colgar el runner entero.
    let source = a.clone();
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(collect_files(&source, false, &[]));
    });
    let files = rx
        .recv_timeout(Duration::from_secs(10))
        .expect("collect_files must terminate on a symlink loop");
    let rels: Vec<&str> = files.iter().map(|(_, rel)| rel.as_str()).collect();
    assert_eq!(rels, vec!["b/real_2.mov", "real_1.mov"]);
}

/// Un symlink legítimo (sin ciclo) hacia una carpeta EXTERNA sigue
/// funcionando: el guard corta repeticiones, no symlinks en sí.
#[test]
#[cfg(unix)]
fn collect_files_still_follows_a_non_cyclic_symlink() {
    let tmp = tempfile::tempdir().unwrap();
    let source = tmp.path().join("source");
    let external = tmp.path().join("external");
    fs::create_dir_all(&source).unwrap();
    fs::create_dir_all(&external).unwrap();
    fs::write(external.join("clip.mov"), b"x").unwrap();
    std::os::unix::fs::symlink(&external, source.join("linked")).unwrap();

    let files = collect_files(&source, false, &[]);
    let rels: Vec<&str> = files.iter().map(|(_, rel)| rel.as_str()).collect();
    assert_eq!(rels, vec!["linked/clip.mov"]);
}

/// Auditoría B01: la enumeración fail-closed del origen debe ABORTAR ante un
/// subárbol/entrada ilegible en vez de sellar un inventario parcial. Un symlink
/// roto es el disparador determinista (mismo en cualquier usuario, incl. root):
/// `collect_files` (lenient) lo salta EN SILENCIO y devuelve solo el clip real
/// —la vía por la que una tarjeta incompleta llegaría a "copia verificada"—,
/// mientras `collect_files_checked` propaga el error.
#[test]
#[cfg(unix)]
fn collect_files_checked_fails_closed_on_unreadable_entry() {
    let tmp = tempfile::tempdir().unwrap();
    let source = tmp.path().join("card");
    fs::create_dir_all(&source).unwrap();
    fs::write(source.join("A001.MOV"), b"real clip").unwrap();
    // Symlink a un objetivo inexistente: metadata() falla al seguirlo.
    std::os::unix::fs::symlink(source.join("missing_target"), source.join("dead.MOV")).unwrap();

    // Lenient: se traga el symlink roto y devuelve un inventario PARCIAL sin error.
    let lenient = collect_files(&source, false, &[]);
    let rels: Vec<&str> = lenient.iter().map(|(_, rel)| rel.as_str()).collect();
    assert_eq!(rels, vec!["A001.MOV"], "la lenient omite el symlink roto");

    // Strict: falla cerrado, nunca devuelve un inventario parcial silencioso.
    assert!(
        collect_files_checked(&source, false, &[]).is_err(),
        "collect_files_checked debe abortar ante una entrada ilegible"
    );
}

/// Wave 2 RED: collect_files_strict must reject ALL symlinks (file and
/// directory), not just loops. The current collect_files FOLLOWS non-cyclic
/// symlinks to external media — that means a source card with a symlink can
// seal external bytes as card material. collect_files_strict must return Err.
#[cfg(unix)]
#[test]
fn collect_files_strict_rejects_external_file_symlink() {
    use std::os::unix::fs::symlink;
    let tmp = tempfile::tempdir().unwrap();
    let source = tmp.path().join("card");
    let external = tmp.path().join("outside");
    fs::create_dir_all(&source).unwrap();
    fs::write(&external, b"external bytes").unwrap();
    // Plant a file symlink inside the source pointing outside.
    symlink(&external, source.join("escape.mxf")).unwrap();
    fs::write(source.join("legit.mxf"), b"real").unwrap();

    // collect_files_strict must FAIL — the symlink can pull external bytes.
    let result = onset_offload::common::collect_files_strict(
        &source,
        false,
        &[],
        onset_offload::common::LinkPolicy::RejectAll,
    );
    assert!(
        result.is_err(),
        "collect_files_strict must reject file symlinks"
    );
    let err = result.unwrap_err().to_string();
    assert!(
        err.contains("escape.mxf") || err.contains("symlink"),
        "error must name the symlink: {err}"
    );
}

/// Wave 2 RED: same for a directory symlink.
#[cfg(unix)]
#[test]
fn collect_files_strict_rejects_external_directory_symlink() {
    use std::os::unix::fs::symlink;
    let tmp = tempfile::tempdir().unwrap();
    let source = tmp.path().join("card");
    let external = tmp.path().join("external_dir");
    fs::create_dir_all(&source).unwrap();
    fs::create_dir_all(&external).unwrap();
    fs::write(external.join("clip.mov"), b"external").unwrap();
    // Plant a directory symlink inside the source pointing outside.
    symlink(&external, source.join("linked")).unwrap();

    let result = onset_offload::common::collect_files_strict(
        &source,
        false,
        &[],
        onset_offload::common::LinkPolicy::RejectAll,
    );
    assert!(
        result.is_err(),
        "collect_files_strict must reject directory symlinks"
    );
}

/// Wave 2 RED: validate_rel_path must reject Windows drive-relative paths
/// like "C:clip.mxf" (no backslash after colon) on ALL platforms.
#[test]
fn validate_rel_path_rejects_drive_relative_path() {
    let result = onset_offload::common::validate_rel_path("C:clip.mxf");
    assert!(
        result.is_err(),
        "C:clip.mxf must be rejected as a drive-relative path"
    );
}
