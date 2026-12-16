//! minimal i18n (`tr(key)`), no crate — explains why.
use onset_offload::strings::{
    current_lang, init_lang, lookup, resolve_lang, set_lang, tr, trf, Lang, EN, ES,
};

/// A key that intentionally has NO English entry, forever - the fixed point
/// that proves the fallback path without depending on migration progress
/// elsewhere (as more real keys gain EN translations, testing against them
/// would stop proving anything).
const ES_ONLY_PROBE: &str = "i18n.fallback_probe";
/// A template probe key, ES-only like `ES_ONLY_PROBE`, kept solely to pin
/// `trf`'s substitution behavior against a real table entry.
const TEMPLATE_PROBE: &str = "i18n.template_probe";

#[test]
fn tr_falls_back_to_spanish() {
    assert!(
        EN.get(ES_ONLY_PROBE).is_none(),
        "probe key must stay EN-absent"
    );
    let es_value = ES.get(ES_ONLY_PROBE).expect("probe key must exist in ES");
    assert_eq!(lookup(Lang::En, ES_ONLY_PROBE), *es_value);
    assert_eq!(lookup(Lang::Es, ES_ONLY_PROBE), *es_value);
}

#[test]
fn every_en_key_exists_in_es() {
    for key in EN.keys() {
        assert!(
            ES.contains_key(key),
            "EN key '{key}' has no ES counterpart - ES is the table of record"
        );
    }
}

/// `format!()` requires a literal format string, so a runtime `tr(key)`
/// result can't be fed to it directly for interpolated strings (e.g. "Trabajo
/// en curso: {job_id}"). `trf` substitutes named `{placeholder}`s by simple
/// string replace instead - no format macro involved.
#[test]
fn trf_substitutes_named_placeholders_in_the_translated_template() {
    let template = *ES
        .get(TEMPLATE_PROBE)
        .expect("template probe must exist in ES");
    assert!(template.contains("{name}") && template.contains("{count}"));

    let filled = trf(TEMPLATE_PROBE, &[("name", "Ana"), ("count", "3")]);
    assert!(
        !filled.contains('{'),
        "no placeholder should survive: {filled}"
    );
    assert!(filled.contains("Ana"));
    assert!(filled.contains('3'));

    assert_eq!(
        trf(ES_ONLY_PROBE, &[("nonexistent_placeholder", "unused")]),
        *ES.get(ES_ONLY_PROBE).unwrap(),
        "a placeholder absent from the template must be a no-op"
    );
}

/// Errores/mensajes de consola de
/// report/proxy/offload/main pasan por la tabla. El texto ES es el de
/// registro (byte a byte lo que el motor imprime hoy); toda clave nueva del
/// motor debe tener también su entrada EN.
#[test]
fn engine_strings_match_es_table() {
    for (key, es) in [
        ("engine.source_missing", "source no existe: {path}"),
        ("engine.no_clips", "no encontre clips de video en {path}"),
        (
            "engine.output_exists",
            "output ya existe y no esta vacio; usa --force: {path}",
        ),
        ("engine.tool_missing", "No encuentro {tool} en PATH"),
        ("engine.no_checksum", "no hay checksum en {path}"),
        ("engine.source_roll_fails", "source roll no verifica: {err}"),
        (
            "engine.missing_subcommand",
            "falta un subcomando (usa `onset-offload --help`)",
        ),
        (
            "engine.release_fail_banner",
            "*** HAY FALLOS: NO liberar tarjeta. Revisa el manifest. ***",
        ),
        ("engine.profile_invalid", "profile invalido: {profile}"),
    ] {
        assert_eq!(
            ES.get(key).copied(),
            Some(es),
            "clave de motor '{key}' no coincide con el texto de registro"
        );
        assert!(
            EN.contains_key(key),
            "clave de motor '{key}' sin traduccion EN"
        );
    }
}

/// Lote C: la familia de errores de seguridad "NO liberar tarjeta" y los
/// errores frecuentes de operador en workflow/offload. Con esto la
/// superficie de consola de seguridad queda cubierta; las ramas de error
/// raras que sigan en literal español caen al fallback de `tr` (se ven en
/// español, exactamente como hoy — nunca rompen).
#[test]
fn engine_batch_c_safety_errors_match_es_table() {
    for (key, es) in [
        (
            "engine.source_unstable",
            "SOURCE READ UNSTABLE: {path} devuelve bytes distintos en relecturas (esperado xxh64 {expected}, releido {reread}); el lector/tarjeta no es fiable — NO liberar tarjeta",
        ),
        (
            "engine.incomplete_copy",
            "INCOMPLETO en {root}: faltan {missing} archivo(s), {mismatch} con tamaño distinto vs la tarjeta — NO liberar tarjeta ({detail})",
        ),
        (
            "engine.roll_required",
            "--roll es obligatorio con --layout netflix-fi",
        ),
        (
            "engine.camera_invalid",
            "camera invalida '{camera}'. Validas: {valid}",
        ),
        (
            "engine.readonly_destination",
            "destino de solo lectura: {root} — repara el disco (fsck) o elige otro destino",
        ),
        (
            "engine.copy_failures",
            "plan-b copy reporto {n} fallos: NO liberar tarjeta",
        ),
    ] {
        assert_eq!(
            ES.get(key).copied(),
            Some(es),
            "clave de motor '{key}' no coincide con el texto de registro"
        );
        assert!(
            EN.contains_key(key),
            "clave de motor '{key}' sin traduccion EN"
        );
    }
}

/// Lote B: runner (labels de job, timeout de Preflight, avisos de
/// notificación), findings de release-check y las líneas de prosa de la
/// consola de main. Las líneas clave:valor tipo "clips: N" / "Report OK" /
/// "PASO n/m" quedan SIN traducir a propósito: son salida de consola
/// semiestructurada estable, no prosa.
#[test]
fn engine_batch_b_strings_match_es_table() {
    for (key, es) in [
        // runner.rs
        ("engine.job.card_intake", "Ingesta"),
        (
            "engine.preflight_timeout",
            "TIMEOUT: la comprobación tardó más de {seconds}s.\nCierra cualquier selector de carpetas abierto, revisa que los discos estén montados y vuelve a ejecutar Preflight.\n\n{partial}",
        ),
        ("engine.notify.verified", "verificado"),
        ("engine.notify.failed", "con fallos"),
        ("engine.notify.webhook_failed", "aviso (webhook) fallo: {err}"),
        ("engine.notify.command_failed", "aviso (comando) fallo: {err}"),
        // main.rs (prosa de consola)
        ("engine.release.falta", "FALTA: {finding}"),
        ("engine.release.aviso", "AVISO: {aviso}"),
        (
            "engine.no_camera_rolls",
            "Sin rolls de camara para {shootday} (revisa fecha/identidad y discos).",
        ),
        ("engine.day_line", "Jornada: {slug}"),
        ("engine.day_created", "Creada en 01_PRODUCTION y 02_DAILIES."),
        (
            "engine.transcribe_summary",
            "transcritos: {done}, ya existentes: {existing}",
        ),
        // release_check.rs (findings de consola, seguridad)
        ("release.mhl_missing", "falta el ASC MHL {path}"),
        ("release.mhl_unreadable", "ASC MHL ilegible {path}"),
        ("release.mhl_unreadable_err", "ASC MHL ilegible {path} ({err})"),
        (
            "release.mhl_count_mismatch",
            "el ASC MHL de {roll} cubre {n} ficheros pero el roll tiene {m}",
        ),
        (
            "release.mhl_placeholder_hash",
            "hash trial/placeholder en el ASC MHL de {roll}: '{hash}'",
        ),
        ("release.roll_missing", "roll {roll} ausente en {root}"),
        (
            "release.proxy_inside_ocf",
            "proxy dentro del OCF de {roll}: {path}",
        ),
        (
            "release.log_missing",
            "falta workflow_log.md de {roll} en {root}",
        ),
        (
            "release.log_no_gate",
            "workflow_log de {roll} en {root} no tiene la seccion Card Release Gate",
        ),
        (
            "release.gate_unfilled",
            "{n} items del gate sin rellenar en el workflow_log de {roll} ({root})",
        ),
        ("release.report_invalid", "report de {roll} en {root}: {err}"),
        (
            "release.no_rolls",
            "no hay rolls de camara ni sonido para {shootday} en ningun root (revisa fecha/episodio/dia/unidad y las raices)",
        ),
        // clips.rs (aviso de consola de verify)
        (
            "engine.clip_incomplete",
            "clip incompleto: {id} — falta sidecar {missing}",
        ),
    ] {
        assert_eq!(
            ES.get(key).copied(),
            Some(es),
            "clave de motor '{key}' no coincide con el texto de registro"
        );
        assert!(
            EN.contains_key(key),
            "clave de motor '{key}' sin traduccion EN"
        );
    }
}

#[test]
fn lang_parses_case_insensitively_and_defaults_to_spanish() {
    assert_eq!(Lang::parse("en"), Lang::En);
    assert_eq!(Lang::parse("EN"), Lang::En);
    assert_eq!(Lang::parse("es"), Lang::Es);
    assert_eq!(Lang::parse("fr"), Lang::Es);
    assert_eq!(Lang::parse(""), Lang::Es);
}

/// `resolve_lang`/`set_lang`/`current_lang`/`init_lang`/`tr` all touch
/// process-global state (an env var, a global atomic) — kept in ONE test so
/// it can't race against the other tests in this binary (cargo test runs
/// tests in the same binary concurrently by default).
#[test]
fn global_lang_state_env_config_and_tr_integration() {
    let config_en = serde_json::json!({"lang": "en"});
    let config_es = serde_json::json!({"lang": "es"});
    let config_empty = serde_json::json!({});

    std::env::remove_var("ONSET_LANG");
    assert_eq!(resolve_lang(&config_en), Lang::En);
    assert_eq!(resolve_lang(&config_es), Lang::Es);
    assert_eq!(resolve_lang(&config_empty), Lang::Es);

    // Env var always wins over a conflicting config value.
    std::env::set_var("ONSET_LANG", "en");
    assert_eq!(resolve_lang(&config_es), Lang::En);
    std::env::remove_var("ONSET_LANG");

    set_lang(Lang::En);
    assert_eq!(current_lang(), Lang::En);
    assert_eq!(tr(ES_ONLY_PROBE), *ES.get(ES_ONLY_PROBE).unwrap());

    set_lang(Lang::Es);
    assert_eq!(current_lang(), Lang::Es);

    init_lang(&config_en);
    assert_eq!(current_lang(), Lang::En);
    init_lang(&config_es);
    assert_eq!(current_lang(), Lang::Es);
}
