//! La fps de un clip se MIDE en los timestamps de los paquetes, no se lee de
//! `avg_frame_rate`. Comparar/confiar en los campos declarados falla en las dos
//! direcciones (medido en esta Mac el 2026-08-13):
//!
//! - Falso positivo: un ProRes 50p de cámara Sony
//!   (`A001_07291604_C004.MOV`) declara `r=50/1` y `avg=17000/343` (49,563)
//!   porque UN sample se sostiene 208 ms a los 16,365 s; sus otros 1104
//!   paquetes van a 20,0 ms. Es 50p, y el reporte decía 49,563 — con
//!   `--expected-fps 50` levantaba `fps_not_50` sobre material correcto.
//! - Falso negativo: un fichero genuinamente VFR puede declarar una tasa que
//!   ningún paquete cumple; aquí el fixture declara `r=30/1` y `avg=300/23`
//!   (13,04) mientras la cadencia real es de 10 fps.
//!
//! Los dos fixtures se fabrican con ffmpeg y se pasan por el binario real.
use std::fs;
use std::path::Path;
use std::process::Command;

fn have(tool: &str) -> bool {
    Command::new(tool)
        .arg("-version")
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

fn run(cmd: &mut Command) -> String {
    let output = cmd.output().expect("spawn failed");
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(output.status.success(), "{:?}\n{text}", cmd);
    text
}

/// Reproduce la patología del ProRes de cámara: 50p constante (20,0 ms por
/// paquete) con UN sample sostenido 208 ms, que es lo que arrastra
/// `avg_frame_rate` por debajo de la tasa real. `setts` reescribe los
/// timestamps del contenedor sin recodificar, así que la cadencia queda exacta.
fn make_cfr_50p_with_held_sample(dir: &Path) {
    fs::create_dir_all(dir).unwrap();
    let clean = dir.join("clean.mov");
    run(Command::new("ffmpeg").args([
        "-hide_banner",
        "-loglevel",
        "error",
        "-y",
        "-f",
        "lavfi",
        "-i",
        "testsrc=size=320x180:rate=50:duration=3",
        "-c:v",
        "prores_ks",
        "-profile:v",
        "0",
        "-video_track_timescale",
        "1000",
        clean.to_str().unwrap(),
    ]));
    run(Command::new("ffmpeg").args([
        "-hide_banner",
        "-loglevel",
        "error",
        "-y",
        "-i",
        clean.to_str().unwrap(),
        "-c",
        "copy",
        "-bsf:v",
        r"setts=ts=if(gte(N\,100)\,PTS+188\,PTS)",
        "-video_track_timescale",
        "1000",
        dir.join("A001_C001.mov").to_str().unwrap(),
    ]));
    fs::remove_file(&clean).unwrap();
}

/// Control positivo: VFR de verdad — 60 frames a 30 fps y luego 10 fps.
fn make_vfr(dir: &Path) {
    fs::create_dir_all(dir).unwrap();
    run(Command::new("ffmpeg").args([
        "-hide_banner",
        "-loglevel",
        "error",
        "-y",
        "-f",
        "lavfi",
        "-i",
        "testsrc=size=320x180:rate=30:duration=6",
        "-vf",
        "setpts='if(lt(N,60), N/30, 2+(N-60)/10)/TB'",
        "-fps_mode",
        "passthrough",
        "-c:v",
        "libx264",
        "-pix_fmt",
        "yuv420p",
        dir.join("A002_C001.mp4").to_str().unwrap(),
    ]));
}

/// La otra patología del MISMO roll Sony (`A001_07291603_C003.MOV`): declara
/// `r=50/1` y `avg=275000/5499` (50,009). Las dos tasas concuerdan, así que no
/// hay que medir nada — pero si se devuelve el avg con ruido, el roll aparece
/// con dos frame rates distintos en el resumen del lote y en el ALE.
fn make_50p_with_noisy_avg(dir: &Path, name: &str) {
    fs::create_dir_all(dir).unwrap();
    let clean = dir.join("noisy_src.mov");
    run(Command::new("ffmpeg").args([
        "-hide_banner",
        "-loglevel",
        "error",
        "-y",
        "-f",
        "lavfi",
        "-i",
        "testsrc=size=320x180:rate=50:duration=3",
        "-c:v",
        "prores_ks",
        "-profile:v",
        "0",
        "-video_track_timescale",
        "1000",
        clean.to_str().unwrap(),
    ]));
    // Acortar el último sample dos ms empuja `avg_frame_rate` justo por encima
    // de 50 sin romper la cadencia, igual que el clip real.
    run(Command::new("ffmpeg").args([
        "-hide_banner",
        "-loglevel",
        "error",
        "-y",
        "-i",
        clean.to_str().unwrap(),
        "-c",
        "copy",
        "-bsf:v",
        r"setts=duration=if(eq(N\,149)\,18\,20)",
        "-video_track_timescale",
        "1000",
        dir.join(name).to_str().unwrap(),
    ]));
    fs::remove_file(&clean).unwrap();
}

/// `report generate` sobre `source`, devolviendo el data.json completo.
fn report_data(bin: &str, source: &Path, output: &Path, expected_fps: &str) -> serde_json::Value {
    run(Command::new(bin).args([
        "report",
        "generate",
        "--source",
        source.to_str().unwrap(),
        "--output",
        output.to_str().unwrap(),
        "--shootday",
        "20260813_TEST",
        "--camera",
        "C1_TEST",
        "--roll",
        "C1_TEST_A001",
        "--no-thumbnails",
        "--force",
        "--expected-fps",
        expected_fps,
    ]));
    serde_json::from_str(&fs::read_to_string(output.join("Report Data").join("data.json")).unwrap())
        .unwrap()
}

fn report_item(bin: &str, source: &Path, output: &Path, expected_fps: &str) -> serde_json::Value {
    report_data(bin, source, output, expected_fps)["media"][0].clone()
}

fn warnings(item: &serde_json::Value) -> Vec<String> {
    item["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap().to_string())
        .collect()
}

#[test]
fn cfr_50p_with_a_held_sample_reports_50_not_the_avg_frame_rate() {
    if !have("ffmpeg") || !have("ffprobe") {
        eprintln!("skipping: ffmpeg/ffprobe required for the fps fixtures");
        return;
    }
    let bin = env!("CARGO_BIN_EXE_onset-offload");
    let tmp = tempfile::tempdir().unwrap();
    let source = tmp.path().join("card");
    make_cfr_50p_with_held_sample(&source);

    let item = report_item(bin, &source, &tmp.path().join("out"), "50");

    // El fichero es 50p: eso es lo que va al HTML/CSV/ALE y al resumen del lote.
    assert_eq!(item["fpsText"].as_str(), Some("50"), "{item}");
    assert!(
        (item["fps"].as_f64().unwrap() - 50.0).abs() < 0.001,
        "{item}"
    );
    // Y con el spec de producción a 50 no puede haber aviso: el material cumple.
    let w = warnings(&item);
    assert!(!w.iter().any(|x| x.starts_with("fps_not")), "{w:?}");
}

/// Lo que ve un DIT al abrir el reporte de un roll: UNA tasa, no dos. Los dos
/// clips son 50p y ensucian `avg_frame_rate` de las dos maneras que hace la
/// Sony — uno con un sample sostenido, otro con el último acortado.
#[test]
fn a_single_camera_roll_summarises_as_one_frame_rate() {
    if !have("ffmpeg") || !have("ffprobe") {
        eprintln!("skipping: ffmpeg/ffprobe required for the fps fixtures");
        return;
    }
    let bin = env!("CARGO_BIN_EXE_onset-offload");
    let tmp = tempfile::tempdir().unwrap();
    let source = tmp.path().join("card");
    make_cfr_50p_with_held_sample(&source);
    make_50p_with_noisy_avg(&source, "A001_C002.mov");

    let data = report_data(bin, &source, &tmp.path().join("out"), "50");

    assert_eq!(data["media"].as_array().unwrap().len(), 2, "{data}");
    assert_eq!(
        data["summary"]["fps"],
        serde_json::json!(["50"]),
        "el roll debe resumirse como una sola tasa, fue {}",
        data["summary"]["fps"]
    );
    for item in data["media"].as_array().unwrap() {
        let w = warnings(item);
        assert!(
            !w.iter().any(|x| x.starts_with("fps_not")),
            "{}: {w:?}",
            item["filename"]
        );
    }
}

#[test]
fn genuinely_vfr_media_reports_the_measured_cadence_not_a_declared_rate() {
    if !have("ffmpeg") || !have("ffprobe") {
        eprintln!("skipping: ffmpeg/ffprobe required for the fps fixtures");
        return;
    }
    let bin = env!("CARGO_BIN_EXE_onset-offload");
    let tmp = tempfile::tempdir().unwrap();
    let source = tmp.path().join("card");
    make_vfr(&source);

    let item = report_item(bin, &source, &tmp.path().join("out"), "30");

    // Declara r=30/1 y avg=300/23 (13,04); los paquetes van a 100 ms la mayor
    // parte del fichero. Se reporta lo medido, no un número que nadie cumple.
    let fps = item["fps"].as_f64().unwrap();
    assert!((fps - 10.0).abs() < 0.5, "esperaba ~10 medido, fue {fps}");
    // Y contra un spec de 30 el aviso SÍ debe saltar: aquí no cumple de verdad.
    let w = warnings(&item);
    assert!(w.contains(&"fps_not_30".to_string()), "{w:?}");
}
