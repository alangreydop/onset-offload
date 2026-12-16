//! un ffmpeg/ffprobe/whisper colgado con un archivo
//! patológico no puede colgar el job para siempre (cola bloqueada, DIT a
//! ciegas). Todo proceso externo de la cadena de media corre con un
//! presupuesto de tiempo y se MATA al agotarlo, degradando solo esa pieza
//! (clip/proxy/transcript), nunca el job entero ni la cola.

use std::process::Command;
use std::time::{Duration, Instant};

use onset_offload::probe::{run_checked_timeout, TOOL_TIMEOUT_LONG, TOOL_TIMEOUT_QUICK};

/// El caso: el proceso ni termina ni falla. Con presupuesto de
/// 1s debe volver como Err en pocos segundos (no los 30 del sleep) y el
/// mensaje debe decir que se mató por colgado, para que el reporte/log del
/// DIT explique QUÉ pasó.
#[test]
#[cfg(unix)]
fn hung_process_is_killed_after_the_timeout() {
    let started = Instant::now();
    let result = run_checked_timeout(Command::new("/bin/sleep").arg("30"), Duration::from_secs(1));
    let elapsed = started.elapsed();
    let err = result.expect_err("a hung process must come back as Err");
    assert!(
        elapsed < Duration::from_secs(10),
        "the kill must not wait for the child: took {elapsed:?}"
    );
    assert!(
        err.contains("colgado") || err.contains("matado"),
        "error must explain the hang-kill: {err}"
    );
}

/// Un comando sano que termina bien no se ve afectado por el presupuesto.
#[test]
#[cfg(unix)]
fn healthy_process_still_succeeds_under_a_budget() {
    let result = run_checked_timeout(
        Command::new("/bin/sh").args(["-c", "exit 0"]),
        Duration::from_secs(30),
    );
    assert_eq!(result, Ok(()));
}

/// Un comando que FALLA (no cuelga) sigue devolviendo su stderr real — el
/// timeout no puede tragarse el diagnóstico de los errores normales.
#[test]
#[cfg(unix)]
fn failing_process_still_surfaces_its_stderr() {
    let err = run_checked_timeout(
        Command::new("/bin/sh").args(["-c", "echo boom >&2; exit 1"]),
        Duration::from_secs(30),
    )
    .expect_err("non-zero exit must be Err");
    assert!(err.contains("boom"), "stderr lost: {err}");
}

/// Presupuestos: el rápido (probe/thumbnail, operaciones de segundos) debe
/// ser corto de verdad; el largo (proxy/whisper, encodes legítimos de
/// minutos) debe ser lo bastante holgado para nunca matar un encode real,
/// pero finito para cazar cuelgues infinitos.
#[test]
fn budgets_are_sane() {
    assert!(TOOL_TIMEOUT_QUICK >= Duration::from_secs(30));
    assert!(TOOL_TIMEOUT_QUICK <= Duration::from_secs(600));
    assert!(TOOL_TIMEOUT_LONG >= Duration::from_secs(1800));
    assert!(TOOL_TIMEOUT_LONG.as_secs() < 24 * 3600);
}

/// Pin estructural: ninguna pieza de la cadena de media vuelve al camino
/// sin límite. `run_checked` (espera infinita) desaparece de probe.rs y
/// cada call site externo usa la variante con presupuesto.
#[test]
fn no_unbounded_external_runs_remain_in_the_media_chain() {
    let probe = include_str!("../src/probe.rs");
    assert!(
        !probe.contains("pub fn run_checked("),
        "probe.rs must not keep the unbounded run_checked"
    );
    assert!(
        probe.contains("pub fn run_checked_timeout("),
        "probe.rs must expose run_checked_timeout"
    );
    // ffprobe estricto (report/proxy) corre con presupuesto.
    let strict_start = probe
        .find("fn ffprobe_json_strict(")
        .expect("ffprobe_json_strict must exist");
    let strict_body = &probe[strict_start
        ..probe[strict_start..]
            .find("\npub fn ")
            .map(|i| i + strict_start)
            .unwrap_or(probe.len())];
    assert!(
        strict_body.contains("TOOL_TIMEOUT_QUICK") && !strict_body.contains(".output()"),
        "ffprobe_json_strict must run under the quick budget, not unbounded .output()"
    );

    for (file, src, needle) in [
        (
            "report.rs (thumbnails)",
            include_str!("../src/report.rs"),
            "run_checked_timeout",
        ),
        (
            "proxy.rs (encode)",
            include_str!("../src/proxy.rs"),
            "run_checked_timeout",
        ),
        (
            "transcribe.rs (wav+whisper)",
            include_str!("../src/transcribe.rs"),
            "run_checked_timeout",
        ),
    ] {
        assert!(
            src.contains(needle),
            "{file} must use the budgeted runner ({needle})"
        );
        assert!(
            !src.contains("run_checked("),
            "{file} must not call the old unbounded run_checked"
        );
    }
}
