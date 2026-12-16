//! el reporte itera ClipGroups en vez de archivos sueltos —
//! un row por clip (spanning colapsado), warning `clip_incomplete` por
//! convención de roll. Necesita ffmpeg/ffprobe reales (mismo patrón que
//! e2e_test.rs: skip silencioso si faltan).

use std::fs;
use std::path::Path;
use std::process::Command;

use onset_offload::project::LayoutSpec;
use onset_offload::report::{build_report, ReportRequest};

fn have(tool: &str) -> bool {
    Command::new(tool)
        .arg("-version")
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

/// Clip MP4 real y diminuto vía lavfi (mismo synth que e2e_test.rs).
fn make_clip(path: &Path) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let out = Command::new("ffmpeg")
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "testsrc=size=320x180:rate=25:duration=1",
            "-c:v",
            "libx264",
            "-pix_fmt",
            "yuv420p",
            "-f",
            "mp4",
        ])
        .arg(path)
        .output()
        .expect("spawn ffmpeg");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

fn req_for(source: &Path, output: &Path) -> ReportRequest {
    ReportRequest {
        source: source.to_path_buf(),
        output: Some(output.to_path_buf()),
        root: None,
        shootday: "20260705_EP101_Day01_MU".into(),
        camera: "C1".into(),
        roll: "C1_A001".into(),
        project: "P".into(),
        pdf: false,
        no_thumbnails: true,
        force: true,
        limit: None,
        expected_width: 0,
        expected_height: 0,
        expected_fps: None,
        layout: LayoutSpec::default(),
        no_color_metadata: true,
        color: None,
    }
}

fn report_data(output: &Path) -> serde_json::Value {
    let text = fs::read_to_string(output.join("Report Data/data.json")).unwrap();
    serde_json::from_str(&text).unwrap()
}

/// Roll con convención de XML (C0001 lo tiene, C0002 no): el item de C0002
/// lleva el warning `clip_incomplete`; el de C0001 no. AVISO en el reporte,
/// nunca bloqueo.
#[test]
fn report_marks_clip_incomplete_by_roll_convention() {
    if !have("ffmpeg") || !have("ffprobe") {
        eprintln!("skipping: ffmpeg/ffprobe required");
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let source = tmp.path().join("card");
    make_clip(&source.join("C0001.MP4"));
    make_clip(&source.join("C0002.MP4"));
    fs::write(source.join("C0001M01.XML"), "<NonRealTimeMeta/>").unwrap();

    let output = tmp.path().join("out");
    build_report(&req_for(&source, &output)).unwrap();

    let data = report_data(&output);
    let media = data["media"].as_array().unwrap();
    assert_eq!(media.len(), 2);
    let warnings_of = |name: &str| -> Vec<String> {
        media.iter().find(|m| m["filename"] == name).unwrap()["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .map(|w| w.as_str().unwrap().to_string())
            .collect()
    };
    assert!(
        warnings_of("C0002.MP4").contains(&"clip_incomplete".to_string()),
        "C0002 sin XML en roll con convencion debe avisar"
    );
    assert!(
        !warnings_of("C0001.MP4").contains(&"clip_incomplete".to_string()),
        "C0001 con XML no debe avisar"
    );
}

/// Spanning: los segmentos de un mismo clip (carpeta .RDC) son UNA fila del
/// reporte con sizeBytes sumado y la lista de segmentos, no N clips falsos.
/// (Los .R3D del fixture son MP4 reales para que ffprobe pueda probar el
/// primer segmento — a group_clips solo le importa la estructura.)
#[test]
fn report_collapses_spanning_segments_into_one_clip_row() {
    if !have("ffmpeg") || !have("ffprobe") {
        eprintln!("skipping: ffmpeg/ffprobe required");
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let source = tmp.path().join("card");
    let rdc = source.join("A001_C001_0101A7.RDC");
    make_clip(&rdc.join("A001_C001_0101A7_001.R3D"));
    make_clip(&rdc.join("A001_C001_0101A7_002.R3D"));

    let output = tmp.path().join("out");
    build_report(&req_for(&source, &output)).unwrap();

    let data = report_data(&output);
    let media = data["media"].as_array().unwrap();
    assert_eq!(media.len(), 1, "un clip, no un row por segmento");
    let item = &media[0];
    assert_eq!(item["clipId"], "A001_C001_0101A7");
    assert_eq!(item["essenceFiles"].as_array().unwrap().len(), 2);
    let seg_sum: u64 = ["A001_C001_0101A7_001.R3D", "A001_C001_0101A7_002.R3D"]
        .iter()
        .map(|n| fs::metadata(rdc.join(n)).unwrap().len())
        .sum();
    assert_eq!(item["sizeBytes"].as_u64().unwrap(), seg_sum);
    assert_eq!(data["summary"]["clipCount"], 1);
}

/// UN clip corrupto/ilegible no
/// puede matar el reporte ENTERO — el día del clip corrupto es exactamente
/// cuando más se necesita el reporte. El clip improbeable entra como fila
/// degradada con warning `probe_failed` (sin métricas) y el resto del roll
/// sale completo.
#[test]
fn report_degrades_per_clip_when_one_clip_is_unprobeable() {
    if !have("ffmpeg") || !have("ffprobe") {
        eprintln!("skipping: ffmpeg/ffprobe required");
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let source = tmp.path().join("card");
    make_clip(&source.join("C0001.MP4"));
    fs::write(source.join("C0002.MP4"), b"esto no es un video, es basura").unwrap();

    let output = tmp.path().join("out");
    build_report(&req_for(&source, &output))
        .expect("un clip corrupto no debe abortar el reporte del roll entero");

    let data = report_data(&output);
    let media = data["media"].as_array().unwrap();
    assert_eq!(media.len(), 2, "ambos clips deben estar en el reporte");
    let warnings_of = |name: &str| -> Vec<String> {
        media.iter().find(|m| m["filename"] == name).unwrap()["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .map(|w| w.as_str().unwrap().to_string())
            .collect()
    };
    assert!(
        warnings_of("C0002.MP4").contains(&"probe_failed".to_string()),
        "el clip corrupto debe declararse: {:?}",
        warnings_of("C0002.MP4")
    );
    assert!(
        !warnings_of("C0001.MP4").contains(&"probe_failed".to_string()),
        "el clip sano no debe llevar probe_failed"
    );
    assert_eq!(data["summary"]["clipCount"], 2);
}
