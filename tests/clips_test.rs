//! atomicidad de clip multi-formato — núcleo `clips.rs`.
//! Un "clip" es la unidad real de cámara (essence + sidecars), no un archivo
//! suelto. La copia NO cambia (byte-a-byte de todo); esto es una vista de
//! agrupación única compartida por report/sync/verify.

use std::fs;
use std::path::Path;

use onset_offload::clips::{completeness_warnings, group_clips};

fn touch(path: &Path) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, b"x").unwrap();
}

/// Sony XDROOT: MP4 + XML por candidatos `{stem}M01.XML` -> `{stem}.XML`,
/// exactamente el mismo orden que `report.rs::sidecar_xml` usa hoy (sin
/// regresión del caso ya implementado).
#[test]
fn sony_xdroot_groups_mp4_with_xml_using_the_existing_candidate_order() {
    let tmp = tempfile::tempdir().unwrap();
    let roll = tmp.path().join("XDROOT/Clip");
    touch(&roll.join("C0001.MP4"));
    touch(&roll.join("C0001M01.XML"));
    touch(&roll.join("C0002.MP4"));
    touch(&roll.join("C0002.XML"));

    let groups = group_clips(tmp.path());
    assert_eq!(groups.len(), 2);
    assert_eq!(groups[0].id, "C0001");
    assert_eq!(groups[0].essence.len(), 1);
    assert_eq!(
        groups[0].sidecars[0].file_name().unwrap().to_str().unwrap(),
        "C0001M01.XML"
    );
    assert_eq!(
        groups[1].sidecars[0].file_name().unwrap().to_str().unwrap(),
        "C0002.XML"
    );
    assert!(completeness_warnings(tmp.path()).is_empty());
}

/// RED: la carpeta `.RDC` es el clip; los `.R3D` con spanning son UN solo
/// grupo con essence multiple, y el `.RMD` viaja como sidecar.
#[test]
fn red_rdc_folder_groups_spanning_segments_as_one_clip() {
    let tmp = tempfile::tempdir().unwrap();
    let rdc = tmp.path().join("A001_C001_0101A7.RDC");
    touch(&rdc.join("A001_C001_0101A7_001.R3D"));
    touch(&rdc.join("A001_C001_0101A7_002.R3D"));
    touch(&rdc.join("A001_C001_0101A7.RMD"));

    let groups = group_clips(tmp.path());
    assert_eq!(groups.len(), 1);
    assert_eq!(groups[0].id, "A001_C001_0101A7");
    assert_eq!(groups[0].essence.len(), 2);
    // Spanning ordenado: _001 antes que _002 (el primer segmento es el primario).
    assert!(groups[0].essence[0]
        .file_name()
        .unwrap()
        .to_str()
        .unwrap()
        .ends_with("_001.R3D"));
    assert_eq!(groups[0].sidecars.len(), 1);
}

/// RED sin `.RMD` NUNCA es incompleto: el RMD es metadata opcional de post,
/// no parte contractual del clip.
#[test]
fn red_without_rmd_is_never_incomplete() {
    let tmp = tempfile::tempdir().unwrap();
    let rdc = tmp.path().join("A001_C002_0101B8.RDC");
    touch(&rdc.join("A001_C002_0101B8_001.R3D"));

    let groups = group_clips(tmp.path());
    assert_eq!(groups.len(), 1);
    assert!(groups[0].missing_sidecars.is_empty());
    assert!(completeness_warnings(tmp.path()).is_empty());
}

/// Dos carpetas `.RDC` distintas jamás se fusionan aunque compartan prefijo
/// de nombre (agrupar por substring rompería tomas distintas).
#[test]
fn red_distinct_rdc_folders_stay_separate_clips() {
    let tmp = tempfile::tempdir().unwrap();
    touch(
        &tmp.path()
            .join("A001_C001_0101A7.RDC/A001_C001_0101A7_001.R3D"),
    );
    touch(
        &tmp.path()
            .join("A001_C001_0101A72.RDC/A001_C001_0101A72_001.R3D"),
    );

    let groups = group_clips(tmp.path());
    assert_eq!(groups.len(), 2);
    assert_ne!(groups[0].id, groups[1].id);
}

/// BRAW es autocontenido: sin `.sidecar` el clip esta completo; con
/// `.sidecar` (ajuste RAW guardado por Resolve) el archivo viaja en el grupo.
#[test]
fn braw_without_sidecar_is_complete_and_with_sidecar_pairs_it() {
    let tmp = tempfile::tempdir().unwrap();
    touch(&tmp.path().join("A001_08151512_C001.braw"));
    touch(&tmp.path().join("A001_08151512_C002.braw"));
    touch(&tmp.path().join("A001_08151512_C002.sidecar"));

    let groups = group_clips(tmp.path());
    assert_eq!(groups.len(), 2);
    assert!(groups[0].sidecars.is_empty());
    assert!(groups[0].missing_sidecars.is_empty());
    assert_eq!(groups[1].sidecars.len(), 1);
    assert!(completeness_warnings(tmp.path()).is_empty());
}

/// Canon Cinema RAW Light: CRM + XML de clip con el mismo stem.
#[test]
fn canon_crm_pairs_clip_xml() {
    let tmp = tempfile::tempdir().unwrap();
    touch(&tmp.path().join("A001C001_250101AB/A001C001_250101AB.CRM"));
    touch(&tmp.path().join("A001C001_250101AB/A001C001_250101AB.XML"));

    let groups = group_clips(tmp.path());
    assert_eq!(groups.len(), 1);
    assert_eq!(groups[0].essence.len(), 1);
    assert_eq!(groups[0].sidecars.len(), 1);
}

/// ARRI: MXF + XML con el mismo stem (tambien en minusculas, que es como lo
/// escriben algunos firmwares).
#[test]
fn arri_mxf_pairs_same_stem_xml() {
    let tmp = tempfile::tempdir().unwrap();
    touch(&tmp.path().join("A001C001_230101_R1AB.mxf"));
    touch(&tmp.path().join("A001C001_230101_R1AB.xml"));

    let groups = group_clips(tmp.path());
    assert_eq!(groups.len(), 1);
    assert_eq!(groups[0].sidecars.len(), 1);
}

/// Regla de convención por roll: el XML solo es OBLIGATORIO si otros clips
/// del mismo roll SÍ lo tienen. Un roll sin ningún XML no avisa nada (esa
/// cámara no los produce); un roll donde solo falta uno, avisa ese uno.
#[test]
fn roll_convention_flags_only_the_clip_missing_xml_when_siblings_have_it() {
    let with_convention = tempfile::tempdir().unwrap();
    touch(&with_convention.path().join("C0001.MP4"));
    touch(&with_convention.path().join("C0001M01.XML"));
    touch(&with_convention.path().join("C0002.MP4"));

    let groups = group_clips(with_convention.path());
    let missing: Vec<&str> = groups
        .iter()
        .filter(|g| !g.missing_sidecars.is_empty())
        .map(|g| g.id.as_str())
        .collect();
    assert_eq!(missing, vec!["C0002"]);
    let warnings = completeness_warnings(with_convention.path());
    assert_eq!(warnings.len(), 1);
    assert!(warnings[0].contains("clip incompleto"));
    assert!(warnings[0].contains("C0002"));

    let no_convention = tempfile::tempdir().unwrap();
    touch(&no_convention.path().join("C0001.MP4"));
    touch(&no_convention.path().join("C0002.MP4"));
    assert!(completeness_warnings(no_convention.path()).is_empty());
}

/// Fallback plano: media sin adapter reconocido es un grupo de 1 archivo,
/// completo por definición y sin avisos (el fallback nunca marca
/// incompleto). Archivos no-media no son grupos.
#[test]
fn flat_fallback_treats_unrecognized_media_as_complete_single_groups() {
    let tmp = tempfile::tempdir().unwrap();
    touch(&tmp.path().join("drone.mov"));
    touch(&tmp.path().join("notes.txt"));

    let groups = group_clips(tmp.path());
    assert_eq!(groups.len(), 1);
    assert_eq!(groups[0].essence.len(), 1);
    assert!(groups[0].missing_sidecars.is_empty());
    assert!(completeness_warnings(tmp.path()).is_empty());
}

/// El fallback plano SÍ empareja el XML de clip cuando existe (hoy
/// `report.rs::sidecar_xml` lo encuentra para CUALQUIER media probeada, con
/// o sin vendor reconocido — sin este pairing el reporte perdería metadata
/// XML en rolls sin firma de vendor). Sigue sin exigir nada: nunca marca
/// incompleto.
#[test]
fn flat_fallback_still_pairs_clip_xml_so_report_metadata_survives() {
    let tmp = tempfile::tempdir().unwrap();
    touch(&tmp.path().join("drone.mov"));
    touch(&tmp.path().join("drone.XML"));

    let groups = group_clips(tmp.path());
    assert_eq!(groups.len(), 1);
    assert_eq!(groups[0].sidecars.len(), 1);
    assert!(groups[0].missing_sidecars.is_empty());
    assert!(completeness_warnings(tmp.path()).is_empty());
}

/// La enumeración respeta las mismas reglas que probe::media_files: aux dirs
/// de Sony (Sub = sub-proxies de cámara) y ocultos no son clips.
#[test]
fn group_clips_skips_sony_aux_dirs_and_hidden_files() {
    let tmp = tempfile::tempdir().unwrap();
    touch(&tmp.path().join("C0001.MP4"));
    touch(&tmp.path().join("C0001M01.XML"));
    touch(&tmp.path().join("Sub/C0001S03.MP4"));
    touch(&tmp.path().join("._C0001.MP4"));

    let groups = group_clips(tmp.path());
    assert_eq!(groups.len(), 1);
    assert_eq!(groups[0].id, "C0001");
}
