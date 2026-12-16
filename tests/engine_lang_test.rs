//! Cierre de deuda el binario CLI resuelve el idioma al
//! arrancar (`init_lang`) y los mensajes de motor operator-visible pasan por
//! `tr()`. El español sigue siendo el idioma por defecto y el texto de
//! registro; los ARTEFACTOS del paquete (workflow_log.md, manifests) no se
//! traducen — son contratos parseados (p. ej. por release_check).

use std::process::Command;

fn bin() -> &'static str {
    env!("CARGO_BIN_EXE_onset-offload")
}

fn run_report_on_missing_source(lang: Option<&str>) -> String {
    let mut cmd = Command::new(bin());
    cmd.args([
        "report",
        "generate",
        "--source",
        "/nonexistent_onset_lang_probe",
        "--shootday",
        "20260705_EP101_Day01_MU",
        "--camera",
        "C1",
        "--roll",
        "C1_A001",
        "--no-thumbnails",
    ]);
    cmd.env_remove("ONSET_LANG");
    if let Some(lang) = lang {
        cmd.env("ONSET_LANG", lang);
    }
    let out = cmd.output().expect("spawn onset-offload");
    format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
}

/// Con ONSET_LANG=en el error de motor sale en inglés: prueba de que main()
/// llama a init_lang Y de que el mensaje migró a tr().
#[test]
fn engine_cli_speaks_english_under_onset_lang_en() {
    let text = run_report_on_missing_source(Some("en"));
    assert!(
        text.contains("source does not exist"),
        "esperaba el error en ingles, salio: {text}"
    );
}

/// Sin ONSET_LANG el motor sigue hablando español, byte a byte el texto de
/// registro de siempre (cero drift para el operador actual).
#[test]
fn engine_cli_defaults_to_spanish() {
    let text = run_report_on_missing_source(None);
    assert!(
        text.contains("source no existe"),
        "esperaba el error en espanol, salio: {text}"
    );
}
