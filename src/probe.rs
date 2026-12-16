//! Tool discovery and ffprobe helpers shared by sync, proxy and report.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// PATH lookup like `shutil.which`.
/// Nombres de archivo candidatos de un tool por plataforma: en Windows los
/// binarios llevan `.exe` (choco, paquete portable), así que `which("ffmpeg")`
/// con el nombre pelado NUNCA encontraba nada — el doctor decía
/// "ffmpeg: missing" con ffmpeg instalado (primer run e2e real del CI
/// windows, 2026-07-08) y el intake completo abortaba.
fn tool_file_candidates(name: &str) -> Vec<String> {
    #[cfg(windows)]
    {
        vec![format!("{name}.exe"), name.to_string()]
    }
    #[cfg(not(windows))]
    {
        vec![name.to_string()]
    }
}

fn find_in_dir(dir: &Path, name: &str) -> Option<PathBuf> {
    tool_file_candidates(name)
        .into_iter()
        .map(|cand| dir.join(cand))
        .find(|p| p.is_file())
}

pub fn which(name: &str) -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        if let Some(found) = find_in_dir(&dir, name) {
            return Some(found);
        }
    }
    None
}

/// Resolve an external tool, preferring a signed helper bundled with the app over
/// an arbitrary PATH binary. The App Store / sandbox build ships ffmpeg/ffprobe as
/// bundled helpers; dev/CLI falls back to
/// PATH so nothing changes off-bundle. Order: ONSET_HELPERS_DIR, a `Helpers` dir
/// alongside the executable (`.app/Contents/Helpers` on macOS), then PATH.
pub fn resolve_tool(name: &str) -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("ONSET_HELPERS_DIR") {
        if let Some(found) = find_in_dir(Path::new(&dir), name) {
            return Some(found);
        }
    }
    if let Some(dir) = helpers_dir_next_to_exe() {
        if let Some(found) = find_in_dir(&dir, name) {
            return Some(found);
        }
    }
    which(name)
}

/// `.app/Contents/Helpers` (macOS) or a `Helpers` dir beside the binary
/// (Windows/Linux portable), if present.
fn helpers_dir_next_to_exe() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?;
    if let Some(contents) = dir.parent() {
        let helpers = contents.join("Helpers"); // .app/Contents/MacOS/.. -> Helpers
        if helpers.is_dir() {
            return Some(helpers);
        }
    }
    let beside = dir.join("Helpers");
    if beside.is_dir() {
        return Some(beside);
    }
    None
}

/// Presupuesto para herramientas de respuesta corta (probe de metadata,
/// extracción de un frame de thumbnail): segundos en operación normal,
/// así que 2 minutos solo se agotan con un proceso genuinamente colgado
/// o una tarjeta muriéndose.
pub const TOOL_TIMEOUT_QUICK: Duration = Duration::from_secs(120);

/// Presupuesto para encodes legítimamente largos (proxy de un clip entero,
/// whisper sobre una jornada de sonido): nunca debe matar un encode real,
/// solo cazar el cuelgue infinito. 2 horas por clip/archivo.
pub const TOOL_TIMEOUT_LONG: Duration = Duration::from_secs(2 * 3600);

/// Resultado de un proceso hijo corrido bajo presupuesto.
struct TimedOutput {
    success: bool,
    stdout: String,
    stderr: String,
}

/// Spawn con pipes, espera con `try_wait` y MATA al
/// hijo si agota `timeout`. Los pipes se leen desde hilos para que un hijo
/// verboso no se bloquee con el pipe lleno.
fn capture_with_timeout(cmd: &mut Command, timeout: Duration) -> Result<TimedOutput, String> {
    fn drain(pipe: Option<impl std::io::Read + Send + 'static>) -> std::thread::JoinHandle<String> {
        std::thread::spawn(move || {
            let mut buf = String::new();
            if let Some(mut pipe) = pipe {
                let _ = pipe.read_to_string(&mut buf);
            }
            buf
        })
    }
    let mut child = cmd
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .stdin(Stdio::null())
        .spawn()
        .map_err(|e| e.to_string())?;
    let out_reader = drain(child.stdout.take());
    let err_reader = drain(child.stderr.take());
    let started = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                return Ok(TimedOutput {
                    success: status.success(),
                    stdout: out_reader.join().unwrap_or_default(),
                    stderr: err_reader.join().unwrap_or_default(),
                });
            }
            Ok(None) => {
                if started.elapsed() > timeout {
                    let _ = child.kill();
                    let _ = child.wait();
                    let _ = out_reader.join();
                    let _ = err_reader.join();
                    return Err(format!(
                        "proceso colgado: matado tras {}s sin terminar",
                        timeout.as_secs()
                    ));
                }
                std::thread::sleep(Duration::from_millis(25));
            }
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(e.to_string());
            }
        }
    }
}

/// Run a command capturing stdout, killing it after `timeout`. Returns stdout
/// on success (exit 0), None otherwise — mirrors the tolerant ffprobe wrapper.
pub fn run_capture_timeout(cmd: &mut Command, timeout: Duration) -> Option<String> {
    let output = capture_with_timeout(cmd, timeout).ok()?;
    output.success.then_some(output.stdout)
}

/// `ffprobe -print_format json -show_format -show_streams`, 10s budget,
/// returning None on any failure.
pub fn ffprobe_json(path: &Path) -> Option<serde_json::Value> {
    let ffprobe = resolve_tool("ffprobe")?;
    let output = run_capture_timeout(
        Command::new(ffprobe).args([
            "-v",
            "error",
            "-print_format",
            "json",
            "-show_format",
            "-show_streams",
            &path.to_string_lossy(),
        ]),
        Duration::from_secs(10),
    )?;
    let value: serde_json::Value = serde_json::from_str(&output).ok()?;
    value.is_object().then_some(value)
}

/// Strict ffprobe (error surfaced) for proxy/report probing.
/// corre bajo el presupuesto rápido — un probe que tarda 2 minutos es un
/// proceso colgado o una tarjeta muriéndose, y el clip degrada
/// (`probe_failed`, D1) en vez de colgar el job entero.
pub fn ffprobe_json_strict(ffprobe: &Path, path: &Path) -> Result<serde_json::Value, String> {
    let output = capture_with_timeout(
        Command::new(ffprobe).args([
            "-v",
            "error",
            "-print_format",
            "json",
            "-show_format",
            "-show_streams",
            &path.to_string_lossy(),
        ]),
        TOOL_TIMEOUT_QUICK,
    )?;
    if !output.success {
        let stderr = output.stderr.trim().to_string();
        return Err(if stderr.is_empty() {
            "fallo ffprobe".to_string()
        } else {
            stderr
        });
    }
    serde_json::from_str(&output.stdout).map_err(|_| "ffprobe no devolvio JSON valido".to_string())
}

/// Run a command to completion under a budget, surfacing stderr on failure
/// and KILLING the child if it hangs past `timeout`. The old
/// unbounded `run_checked` is gone on purpose: every external media tool
/// must state its budget.
pub fn run_checked_timeout(cmd: &mut Command, timeout: Duration) -> Result<(), String> {
    let output = capture_with_timeout(cmd, timeout)?;
    if !output.success {
        let stderr = output.stderr.trim().to_string();
        return Err(if stderr.is_empty() {
            "fallo comando".to_string()
        } else {
            stderr
        });
    }
    Ok(())
}

/// First stream of a type from a probe result.
pub fn first_stream<'a>(
    probe: &'a serde_json::Value,
    stream_type: &str,
) -> Option<&'a serde_json::Value> {
    probe
        .get("streams")?
        .as_array()?
        .iter()
        .find(|s| s.get("codec_type").and_then(|t| t.as_str()) == Some(stream_type))
}

/// format.tags.timecode or any stream tags.timecode.
pub fn probe_timecode(probe: &serde_json::Value) -> Option<String> {
    if let Some(tc) = probe
        .get("format")
        .and_then(|f| f.get("tags"))
        .and_then(|t| t.get("timecode"))
        .and_then(|v| v.as_str())
    {
        return Some(tc.to_string());
    }
    probe.get("streams")?.as_array()?.iter().find_map(|s| {
        s.get("tags")
            .and_then(|t| t.get("timecode"))
            .and_then(|v| v.as_str())
            .map(str::to_string)
    })
}

/// Media files under a source dir filtered by extension set, sorted
///.
pub fn media_files(source: &Path, extensions: &[&str]) -> Vec<PathBuf> {
    crate::common::collect_files(source, true, &crate::common::SONY_AUX_DIRS)
        .into_iter()
        .map(|(abs, _)| abs)
        .filter(|path| {
            path.extension()
                .map(|e| format!(".{}", e.to_string_lossy().to_lowercase()))
                .map(|ext| extensions.contains(&ext.as_str()))
                .unwrap_or(false)
        })
        .collect()
}

// ---------- frame rate ----------

/// Diferencia relativa bajo la cual dos tasas declaradas son la misma y no
/// merece la pena abrir el fichero otra vez.
const FPS_AGREE_TOLERANCE: f64 = 0.001;
/// Margen con el que una cadencia medida CONFIRMA una tasa declarada. Se
/// devuelve entonces la declarada (50, no 49,998): es el número que el DIT
/// escribe en el parte y el que espera editorial.
const FPS_CONFIRM_TOLERANCE: f64 = 0.01;
/// A partir de este tamaño se leen solo los primeros `PACKET_SAMPLE` paquetes.
const PACKET_SAMPLE_THRESHOLD: u64 = 200 * 1024 * 1024;
/// Cabeceras de paquete leídas en un fichero grande: 0,4 s sobre un ProRes de
/// 4 GB (medido), frente a varios segundos leyéndolo entero.
const PACKET_SAMPLE: usize = 600;
/// Por debajo de esto no hay muestra para hablar de cadencia.
const MIN_PACKETS: usize = 10;

fn relative_difference(a: f64, b: f64) -> f64 {
    let scale = a.abs().max(b.abs());
    if scale == 0.0 {
        0.0
    } else {
        (a - b).abs() / scale
    }
}

/// Cadencia real del vídeo, medida en los timestamps de los paquetes: la
/// MEDIANA de los deltas entre `pts_time`, en fps.
///
/// Se ordenan los timestamps porque en long-GOP (XAVC, H.264 con B-frames) los
/// paquetes llegan en orden de decodificación, no de presentación. La mediana
/// —y no la media— es lo que hace que un sample sostenido aislado no arrastre
/// el resultado: es exactamente lo que le pasa a `avg_frame_rate`.
pub fn measured_fps(ffprobe: &Path, path: &Path) -> Option<f64> {
    let mut cmd = Command::new(ffprobe);
    cmd.args([
        "-v",
        "quiet",
        "-select_streams",
        "v:0",
        "-show_entries",
        "packet=pts_time",
        "-of",
        "csv=p=0",
    ]);
    if std::fs::metadata(path)
        .map(|m| m.len() > PACKET_SAMPLE_THRESHOLD)
        .unwrap_or(false)
    {
        cmd.args(["-read_intervals", &format!("%+#{PACKET_SAMPLE}")]);
    }
    cmd.arg(path);
    let output = run_capture_timeout(&mut cmd, TOOL_TIMEOUT_QUICK)?;
    let mut timestamps: Vec<f64> = output
        .split_whitespace()
        .filter_map(|line| line.trim_end_matches(',').parse::<f64>().ok())
        .collect();
    if timestamps.len() < MIN_PACKETS {
        return None;
    }
    timestamps.sort_by(f64::total_cmp);
    let mut deltas: Vec<f64> = timestamps.windows(2).map(|w| w[1] - w[0]).collect();
    deltas.sort_by(f64::total_cmp);
    let median = deltas[deltas.len() / 2];
    (median > 0.0).then(|| 1.0 / median)
}

/// Decide la fps a partir de las dos tasas declaradas y, solo si hace falta,
/// de la cadencia medida (`measure` se llama de forma perezosa: el chequeo más
/// rápido primero).
///
/// Reglas, en orden:
/// 1. Las declaradas coinciden -> esa, sin tocar el disco.
/// 2. No coinciden -> se mide. Si la cadencia confirma una de las dos, esa.
/// 3. La medición no confirma ninguna -> la medida: es lo que hacen los
///    paquetes, y no se devuelve un número que el fichero no cumple.
/// 4. Sin medición fiable (ffprobe falla, menos de 10 paquetes) -> se conserva
///    el comportamiento histórico (`avg_frame_rate` primero) en vez de inventar.
fn pick_fps<F>(declared_r: Option<f64>, declared_avg: Option<f64>, measure: F) -> Option<f64>
where
    F: FnOnce() -> Option<f64>,
{
    let (Some(r), Some(avg)) = (declared_r, declared_avg) else {
        return declared_avg.or(declared_r);
    };
    // Coinciden: es la misma tasa, y se devuelve `r_frame_rate` porque es la
    // NOMINAL exacta (50/1, 30000/1001) mientras `avg_frame_rate` llega con
    // ruido — otro clip del mismo roll Sony declara `avg=275000/5499`
    // (50,009), y devolver eso pinta el roll con dos tasas distintas en el
    // resumen del lote y en el ALE.
    if relative_difference(r, avg) <= FPS_AGREE_TOLERANCE {
        return Some(r);
    }
    let Some(measured) = measure() else {
        return Some(avg);
    };
    [r, avg]
        .into_iter()
        .find(|declared| relative_difference(*declared, measured) <= FPS_CONFIRM_TOLERANCE)
        .or(Some(measured))
}

/// La fps del stream de vídeo, con los declarados como vía rápida y los
/// paquetes como juez cuando se contradicen.
///
/// No basta con leer `avg_frame_rate` (ni compararlo con `r_frame_rate`): un
/// ProRes 50p de cámara Sony con UN sample sostenido 208 ms declara
/// `avg=17000/343` (49,563) siendo 50p exacto, y el reporte lo daba por
/// material fuera de spec. Medido en esta Mac el 2026-08-13 sobre
/// `A001_07291604_C004.MOV`.
pub fn stream_fps(ffprobe: &Path, path: &Path, video: &serde_json::Value) -> Option<f64> {
    let declared = |key: &str| {
        video
            .get(key)
            .and_then(|v| v.as_str())
            .and_then(crate::common::rational_to_float)
    };
    pick_fps(declared("r_frame_rate"), declared("avg_frame_rate"), || {
        measured_fps(ffprobe, path)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Los números son los del ProRes Sony real: r=50/1, avg=17000/343 y
    /// paquetes a 20,0 ms.
    #[test]
    fn measured_cadence_breaks_the_tie_between_declared_rates() {
        let sony_avg = 17000.0 / 343.0;
        assert_eq!(
            pick_fps(Some(50.0), Some(sony_avg), || Some(50.0)),
            Some(50.0),
            "la cadencia confirma r_frame_rate: se reporta 50, no 49,563"
        );
        // VFR de verdad: ninguna declarada describe lo que hacen los paquetes.
        assert_eq!(
            pick_fps(Some(30.0), Some(300.0 / 23.0), || Some(10.0)),
            Some(10.0),
            "sin confirmación, manda lo medido"
        );
        // Vía rápida: si coinciden no se mide (el closure entraría en pánico).
        assert_eq!(
            pick_fps(Some(25.0), Some(25.0), || panic!("no debe medir")),
            Some(25.0)
        );
        // Y coincidiendo manda la nominal, no el avg con ruido: son los
        // números reales de `A001_07291603_C003.MOV`, del mismo roll Sony.
        assert_eq!(
            pick_fps(Some(50.0), Some(275000.0 / 5499.0), || panic!(
                "no debe medir"
            )),
            Some(50.0),
            "el roll entero debe leerse 50, no 50,009 en unos clips y 50 en otros"
        );
        // NTSC no se toca: la nominal ya es la exacta.
        assert_eq!(
            pick_fps(Some(30000.0 / 1001.0), Some(30000.0 / 1001.0), || panic!(
                "no debe medir"
            )),
            Some(30000.0 / 1001.0)
        );
        // Sin medición fiable no se inventa: comportamiento histórico.
        assert_eq!(
            pick_fps(Some(50.0), Some(sony_avg), || None),
            Some(sony_avg)
        );
        // Un solo campo utilizable (avg="0/0" no parsea) sigue dando fps.
        assert_eq!(pick_fps(Some(25.0), None, || None), Some(25.0));
        assert_eq!(pick_fps(None, None, || None), None);
    }

    #[test]
    fn resolve_tool_prefers_bundled_helper_then_falls_back_to_path() {
        let tmp = tempfile::tempdir().unwrap();
        let helper = tmp.path().join("ffmpeg");
        std::fs::write(&helper, b"#!/bin/sh\n").unwrap();
        std::env::set_var("ONSET_HELPERS_DIR", tmp.path());
        // A bundled helper wins over PATH.
        assert_eq!(resolve_tool("ffmpeg").as_deref(), Some(helper.as_path()));
        // A name with no bundled helper and not on PATH resolves to None.
        assert_eq!(resolve_tool("onset-offload-no-such-tool-xyz"), None);
        std::env::remove_var("ONSET_HELPERS_DIR");
    }
}
