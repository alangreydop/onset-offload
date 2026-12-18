//! Minimal i18n: `tr(key)` looks up a `&'static str`
//! in the current language's table.
//!
//! Spanish (`ES`) is the table of record: every key must exist there. `EN`
//! only needs the keys migrated so far — `tr` falls back to the Spanish
//! value for anything EN hasn't got yet, so a partially-migrated table never
//! shows a raw key to the operator.
//!
//! Language selection: `ONSET_LANG` env var (used by tests, e.g.
//! `ONSET_LANG=en cargo test`) takes priority; otherwise the persisted
//! `config["lang"]`; otherwise Spanish. Call `init_lang` once at process
//! startup (CLI `main()` and the GUI's `NativeApp::new()`); the resolved
//! language is then cached in a global atomic so per-call lookups (some of
//! them on every egui frame) never touch the environment or config again.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::LazyLock;

use serde_json::Value;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lang {
    Es,
    En,
}

impl Lang {
    /// Case-insensitive; anything unrecognized (including empty) is Spanish.
    pub fn parse(raw: &str) -> Self {
        if raw.eq_ignore_ascii_case("en") {
            Lang::En
        } else {
            Lang::Es
        }
    }
}

static CURRENT_LANG: AtomicU8 = AtomicU8::new(0); // 0 = Es, 1 = En

pub fn current_lang() -> Lang {
    match CURRENT_LANG.load(Ordering::Relaxed) {
        1 => Lang::En,
        _ => Lang::Es,
    }
}

pub fn set_lang(lang: Lang) {
    CURRENT_LANG.store(if lang == Lang::En { 1 } else { 0 }, Ordering::Relaxed);
}

/// `ONSET_LANG` env var, else `config["lang"]`, else Spanish. Pure - does
/// not touch the global; call `init_lang` to also apply the result.
pub fn resolve_lang(config: &Value) -> Lang {
    if let Ok(raw) = std::env::var("ONSET_LANG") {
        return Lang::parse(&raw);
    }
    config
        .get("lang")
        .and_then(Value::as_str)
        .map(Lang::parse)
        .unwrap_or(Lang::Es)
}

/// Resolve and apply the process language. Call once at startup.
pub fn init_lang(config: &Value) {
    set_lang(resolve_lang(config));
}

/// Look up `key` in a specific language — used by `tr` and by tests that
/// need to pin table contents without depending on the global. `key` is
/// `&'static str` (every call site passes a literal) so a missing key can
/// fall back to returning the key itself as a visible bug indicator.
pub fn lookup(lang: Lang, key: &'static str) -> &'static str {
    match lang {
        Lang::En => EN.get(key).copied().unwrap_or_else(|| es_lookup(key)),
        Lang::Es => es_lookup(key),
    }
}

fn es_lookup(key: &'static str) -> &'static str {
    ES.get(key).copied().unwrap_or(key)
}

/// Translate `key` for the current process language (see `init_lang`).
pub fn tr(key: &'static str) -> &'static str {
    lookup(current_lang(), key)
}

/// Translate `key`, substituting `{placeholder}`s by simple string replace.
/// `format!()` requires a compile-time literal format string, so a runtime
/// `tr(key)` result can't be passed to it for templates like "Trabajo en
/// curso: {job_id}" — this is the minimal alternative (no format-string
/// parsing, just literal `{name}` substring replace per pair).
pub fn trf(key: &'static str, args: &[(&str, &str)]) -> String {
    let mut s = tr(key).to_string();
    for (name, value) in args {
        s = s.replace(&format!("{{{name}}}"), value);
    }
    s
}

/// Spanish strings — the table of record; every key used by `tr` must exist
/// here (enforced by `every_en_key_exists_in_es` plus per-module table
/// pins, e.g. `native_action_labels_match_es_table`).
pub static ES: LazyLock<HashMap<&'static str, &'static str>> = LazyLock::new(|| {
    HashMap::from([
        // Intentionally EN-absent forever: the fixed point
        // `tr_falls_back_to_spanish` pins the fallback path against,
        // independent of how much real migration progress has happened.
        ("i18n.fallback_probe", "solo en espanol (sonda de prueba)"),
        // ES-only, kept solely to pin `trf`'s substitution in strings_test.rs.
        ("i18n.template_probe", "Hola {name}, tienes {count} items"),
        // `NativeAction::label()` (gui_model.rs) — the action buttons/menu
        // entries operators press to run a workflow step.
        ("action.doctor", "Comprobar equipo"),
        ("action.next_roll", "Siguiente roll"),
        ("action.plan", "Revisar plan"),
        ("action.ingest", "Volcar y verificar"),
        ("action.make_proxies", "Crear proxies"),
        ("action.day_sync_prep", "Preparar sincronización"),
        ("action.transcribe_sound", "Transcribir sonido"),
        ("action.release_check", "Revisar entrega"),
        ("action.release_verify", "Verificar liberación"),
        // `actions_panel`'s (gui.rs) grid cells — short captions distinct
        // from `label()` above for these 5 (the rest reuse the same key).
        ("action.day_sync_prep.grid", "Sincronizar jornada"),
        // P1.6 (auditoria produccion-Apple 2026-07-06): diagnostico visible
        // de security-scoped bookmarks — antes se descartaba en silencio.
        (
            "bookmark.remember_failed",
            "No se pudo recordar el acceso a {path} — puede que tengas que volver a seleccionarlo tras reiniciar la app",
        ),
        (
            "bookmark.restore_partial_failure",
            "{count} acceso(s) a volumenes no se pudieron restaurar — vuelve a seleccionarlos si hace falta",
        ),
        // batch: "core status machinery" + volumes panel +
        // operation column (plan/review/hero/log), gui.rs.
        ("dialog.choose_volume_path", "Elige una carpeta dentro del volumen"),
        ("error.save_config_failed", "No se pudo guardar config: {err}"),
        ("hero.assign_route_first", "Asigna la ruta primero"),
        ("hero.background_job_active", "Job en segundo plano activo"),
        (
            "hero.complete_route",
            "Completa la ruta: medio original + copia principal",
        ),
        (
            "hero.resolve_route_issues",
            "Revisa los medios marcados y vuelve a validar",
        ),
        ("hero.dismiss", "Entendido"),
        ("hero.failed_before", "Falló el volcado de {source}, que iba antes en la cola. No formatees esa tarjeta."),
        ("hero.file_count", "Archivo {n} de {total}"),
        ("hero.ingest_stopped", "La copia está incompleta. No formatees la tarjeta."),
        ("hero.see_log", "Ver registro"),
        ("hero.time_left", "Quedan {eta}"),
        ("guide.destination", "Elige el disco de destino"),
        ("guide.blocked", "Revisa los discos asignados"),
        ("guide.both", "Origen y destino pendientes"),
        ("guide.source", "Falta la tarjeta de origen"),
        ("guide.primary", "Falta el disco de destino"),
        ("guide.single", "Un destino"),
        ("guide.dual", "Dos destinos"),
        ("guide.auto_roll", "Roll automático"),
        ("guide.file", "Archivo"),
        ("guide.mismatch", "La copia de {file} no coincide con el original. Reintenta el volcado. Si vuelve a fallar, revisa el cable, el lector y el disco."),
        ("guide.preferences", "Preferencias"),
        ("guide.options", "Opciones de volcado"),
        ("guide.assign", "Usar {name}"),
        ("hero.empty_title", "Elige la tarjeta de origen"),
        ("hero.empty_sub", "Pulsa para elegir un medio o arrastra un disco desde la lista."),
        ("hero.ready_title", "Listo para volcar {source}"),
        ("hero.ready_sub", "Se verificará cada archivo después de copiarlo."),
        ("hero.copy_title", "Volcando {source}"),
        ("hero.copy_sub", "No extraigas la tarjeta ni desconectes los discos."),
        ("hero.fail_title", "El volcado ha fallado. No formatees {source}"),
        (
            "hero.fail_sub",
            "Mira el registro: la causa está ahí. Nada de lo copiado se puede usar todavía.",
        ),
        ("hero.stopped_title", "Volcado detenido"),
        (
            "hero.stopped_sub",
            "La tarjeta sigue en la app: reanuda o mira el registro para saber por qué.",
        ),
        (
            "hero.verified_title",
            "{source} verificada · Destinos: {disks}",
        ),
        (
            "hero.verified_sub",
            "Mantén pulsado para liberar la tarjeta. El formateo lo decide y firma el DIT.",
        ),
        (
            "hero.released_sub",
            "Tarjeta liberada. Guarda el registro y entrega la copia al DIT.",
        ),
        ("hero.ready_action", "Volcar y verificar"),
        ("hero.retry_action", "Reintentar el volcado"),
        ("hero.next_action", "Volver a volcar esta tarjeta"),
        ("job.undo_label", "Deshacer volcado"),
        ("progress.single_destination_verified", "Copia principal verificada"),
        ("plan.ready_hint", "Discos asignados. Calcula el plan para comprobar\nel espacio y el roll antes de copiar."),
        ("status.plan_stale", "Plan obsoleto — recalcula"),
        ("status.warn_short", "Aviso"),
        ("solution.card_unreliable", "La tarjeta o el lector no dan siempre los mismos datos. Prueba con otro lector o cable y repite el volcado. No formatees la tarjeta."),
        ("solution.card_read", "No se ha podido leer un archivo de la tarjeta. Prueba con otro lector o cable y repite el volcado. No formatees la tarjeta."),
        ("solution.other_file", "En el disco ya hay otro archivo con ese nombre, y no se ha tocado. Comprueba el número de roll: puede ser el de otra tarjeta."),
        ("solution.reports_exist", "Esta tarjeta ya tiene reportes. Activa «Rehacer informes y proxies» y reintenta."),
        ("solution.copy_differs", "La copia no coincide con la tarjeta. Repite el volcado; si vuelve a pasar, cambia de cable, lector o disco. No formatees la tarjeta."),
        ("solution.disk_gone", "Se ha perdido el acceso a un archivo o a un disco. Comprueba que la tarjeta y los discos siguen conectados y reintenta."),
        ("hero.copying", "Copiando…"),
        ("hero.copying_pct", "Copiando y verificando, {pct} %"),
        ("hero.finishing", "Cerrando el volcado…"),
        ("hero.verified", "Copia verificada"),
        ("hero.job_running", "En curso…"),
        ("hero.dual_destination_copy", "Copia + verificación en 2 destinos"),
        (
            "hero.single_destination_copy",
            "Copia + verificación en el destino principal",
        ),
        ("hero.enqueue", "Añadir a la cola"),
        ("hero.ingest_next_roll", "Volcar siguiente roll"),
        ("hero.queue_after_current", "Se copiará tras terminar la cola ({queued} en espera)"),
        ("hero.queue_after_job", "Se copiará al terminar el job actual"),
        ("hero.retry_hint", "El volcado no terminó bien. No formatees la tarjeta."),
        ("hero.retry_ingest", "Reintentar Volcado"),
        ("hero.verified_on_two", "Verificado en 2 destinos"),
        ("hero.verified_on_one", "Verificado en 1 destino"),
        ("job.status_done", "Trabajo terminado"),
        ("job.status_failed", "Trabajo fallido"),
        ("job.status_missing", "Trabajo no encontrado"),
        ("job.status_other", "Trabajo: {other}"),
        ("job.status_running", "Trabajo en curso: {job_id}"),
        ("label.card_fallback", "Tarjeta"),
        ("label.disk_fallback", "Disco"),
        ("log.earlier_lines", "… {count} líneas anteriores"),
        (
            "log.empty",
            "Sin actividad todavía. Asigna los discos y pulsa «Volcar y verificar» para iniciar la copia verificada.",
        ),
        ("log.line_count", "{count} líneas"),
        ("log.title", "Log del Motor"),
        ("panel.volumes", "Medios y almacenamiento"),
        (
            "plan.card_structure_warning",
            "El destino contiene estructura de tarjeta de cámara ({marker}) — \
             ¿están los roles al revés? Revisa fuente y destino",
        ),
        ("plan.chip_does_not_fit", "NO CABE"),
        ("plan.chip_fits", "CABE"),
        ("plan.chip_unavailable", "NO DISPONIBLE"),
        (
            "plan.empty_hint",
            "Asigna el medio original y la copia principal\npara calcular el plan pre-ingesta.",
        ),
        ("plan.free_space", "Libre"),
        (
            "plan.fs_largest_file_warning",
            "El destino es {fstype} y no soporta el archivo más grande de la fuente \
             ({gb} GB) — formatea el disco en exFAT/APFS",
        ),
        ("plan.roll_resolved", "Roll Resuelto"),
        ("plan.root_ok", "✔ existe  ✔ escribible"),
        ("plan.root_unavailable", "× no disponible"),
        ("plan.shootday", "Shootday"),
        ("plan.source_card", "Tarjeta"),
        (
            "plan.source_inside_card_warning",
            "La fuente parece el INTERIOR de una tarjeta {label} ({root}) — \
             ingesta la raíz de la tarjeta o los sidecars/metadata quedarán fuera",
        ),
        ("plan.source_size", "Tamaño Fuente"),
        (
            "plan.stale_warning",
            "⚠ La configuración cambió — recalcula el plan antes de copiar.",
        ),
        ("plan.subtitle", "derivado de identidad + volúmenes"),
        ("plan.title", "Plan de copia"),
        ("plan.write_speed", "· {speed} MB/s escritura"),
        ("progress.assign_source_and_primary", "Asigna fuente y primario"),
        ("progress.awaiting_confirmation", "En espera de confirmación"),
        ("progress.check_log_before_retry", "Revisa el error en el log antes de reintentar"),
        ("progress.copying_verifying", "Copiando + verificando · lectura única de tarjeta"),
        ("progress.job_in_progress", "En curso · sigue el detalle en el Log del Motor"),
        ("progress.dual_destination_verified", "Doble destino verificado"),
        ("queue.cancel_hover", "Cancelar este volcado en cola"),
        ("queue.cancelled", "Volcado en cola cancelado"),
        ("queue.title", "En cola"),
        ("review.applied", "Revisión aplicada al reporte"),
        ("review.apply_button", "Aplicar al Reporte"),
        ("review.apply_failed", "Aplicar revisión al reporte falló"),
        ("review.empty", "Sin clips todavía en este roll."),
        ("review.note_hint", "Nota corta"),
        ("review.save_button", "Guardar"),
        ("review.save_failed", "Guardar revisión falló en {root}: {err}"),
        ("review.saved", "Revisión guardada"),
        ("review.title", "Revisión de clips"),
        ("role.backup", "Copia de seguridad"),
        ("role.primary", "Copia principal"),
        ("role.source", "Medio original"),
        ("role.backup_short", "Seguridad"),
        ("role.primary_short", "Principal"),
        ("role.source_short", "Original"),
        ("route.title", "Flujo de ingesta"),
        ("route.subtitle", "configura de izquierda a derecha"),
        ("route.preset", "Preset"),
        ("route.preset_none", "Selecciona un preset"),
        ("route.preset_help", "Aplica jornada, cámara y opciones"),
        ("route.source_help", "Tarjeta o medio que se leerá sin modificar"),
        ("route.primary_help", "Primera copia de trabajo verificada"),
        ("route.backup_help", "Segunda copia en otro disco físico"),
        ("route.unassigned", "Sin asignar"),
        ("board.title", "Asignación de medios"),
        ("board.subtitle", "Coloca cada disco en su función antes de copiar"),
        ("board.detected", "Discos detectados"),
        ("board.detected_help", "Selecciona o arrastra un disco a una zona"),
        ("board.empty_tray", "Conecta un medio para empezar"),
        ("route.media", "Medio"),
        ("route.source_hint", "Tarjeta o disco con el material original"),
        ("route.primary_hint", "Disco que recibirá los archivos"),
        ("route.backup_hint", "Opcional · Otro disco físico"),
        ("board.source_empty", "Elegir tarjeta"),
        ("board.primary_empty", "Elegir disco de destino"),
        ("board.backup_empty", "Añadir otro disco"),
        ("board.optional", "opcional"),
        ("board.capacity_free", "{free} libres de {total}"),
        ("board.disk_help", "Selecciona con clic o arrastra a una función"),
        ("board.clear", "Quitar"),
        ("board.change_folder", "Cambiar carpeta"),
        ("board.locked", "Asignación bloqueada mientras hay un trabajo en curso"),
        ("board.ready", "Ruta preparada"),
        ("board.incomplete", "Asigna el medio original y la copia principal"),
        ("board.needs_attention", "Corrige los avisos de la ruta"),
        ("board.error.disconnected", "Disco desconectado — reconéctalo o quítalo"),
        ("board.error.identity_unknown", "No se puede verificar la identidad física"),
        (
            "board.error.identity_help",
            "No se pudo identificar el dispositivo. Reconéctalo o vuelve a seleccionarlo.",
        ),
        ("board.error.same_device", "Ya es el mismo dispositivo que {role}"),
        ("board.error.no_space", "Necesita {required}; solo hay {free} libres"),
        ("board.drag_valid", "Suelta para asignar"),
        ("board.drag_invalid", "Este disco no puede ocupar esta función"),
        ("board.details", "Detalles de ingesta"),
        ("board.flow.source", "Original"),
        ("board.flow.single", "Copia principal"),
        ("board.flow.dual", "Copia principal + seguridad"),
        ("board.flow.prepare", "Prepara la ruta de copia"),
        ("board.flow.copying", "Copiando y verificando · {pct}%"),
        ("board.flow.help", "El recorrido se convierte en progreso medido durante la copia y verificación"),
        ("solution.title", "Cómo resolverlo"),
        (
            "solution.helpers_missing",
            "Faltan herramientas de vídeo. Si usas el paquete oficial, vuelve a descargar o extraer la carpeta completa: ffmpeg y ffprobe deben estar dentro de Helpers. En una instalación manual, instala FFmpeg y reinicia la aplicación.",
        ),
        (
            "solution.no_space",
            "El destino no tiene espacio suficiente. Elige otra ruta o disco en Copia principal/Copia de seguridad y vuelve a calcular el plan antes de ingerir.",
        ),
        (
            "solution.read_only",
            "El destino está en solo lectura. Comprueba el montaje y los permisos, o elige otro disco escribible.",
        ),
        (
            "solution.source_missing",
            "El medio original ya no está disponible. Reconecta la tarjeta y vuelve a seleccionarla antes de reintentar.",
        ),
        ("status.backup_assigned", "Backup asignado"),
        ("status.backup_cleared", "Backup vaciado"),
        // Compact em-dash in the card's fixed capacity slot; a long phrase
        // wrapped to two lines and broke the row's rhythm (design: capacity is
        // a `flex:0 0 auto` right-aligned figure).
        ("status.capacity_unavailable", "—"),
        ("status.copying_pct", "Copiando · {pct}%"),
        ("status.job_running", "{label} · en curso"),
        ("status.fail_short", "FALLO"),
        ("status.failed_suffix", "fallo"),
        ("status.ingest_cancelled", "Volcado cancelado"),
        ("status.ingest_launched", "Volcado lanzado: {job_id}"),
        ("status.ingest_queued", "Volcado en cola (posición {position})"),
        ("status.launched_suffix", "lanzado: {job_id}"),
        ("status.no_route", "Sin ruta"),
        ("status.ok_suffix", "OK"),
        ("status.path_assigned", "Ruta asignada"),
        ("status.path_cleared", "Ruta vaciada"),
        ("status.plan_computed", "Plan calculado"),
        ("status.plan_failed", "Plan fallido"),
        ("status.primary_assigned", "Destino primario asignado"),
        ("status.primary_cleared", "Destino primario vaciado"),
        ("status.ready", "Listo"),
        ("status.reset_blocked_by_running_job", "No se puede reiniciar con trabajo en curso"),
        ("status.route_incomplete", "Ruta incompleta"),
        ("status.route_ready", "Ruta lista"),
        ("status.source_assigned", "Fuente asignada"),
        ("status.source_cleared", "Fuente vaciada"),
        ("status.verified", "Verificado"),
        ("volumes.almost_full", "Casi lleno"),
        ("volumes.auto_refresh_hover", "Refresco automático cada {secs}s (clic para {action})"),
        ("volumes.choose_path", "Elegir…"),
        ("volumes.eject_hover", "Ocultar de la lista (no desmonta el disco)"),
        (
            "volumes.none_mounted",
            "Sin volúmenes montados.\nConecta la tarjeta y los dos discos.",
        ),
        ("volumes.pause", "pausar"),
        (
            "volumes.quick_access_empty",
            "Las rutas que uses aparecerán aquí para reutilizarlas sin volver a escribirlas.",
        ),
        ("volumes.quick_access", "Accesos Rápidos"),
        ("volumes.resume", "reanudar"),
        ("volumes.show_hidden", "Mostrar {hidden} oculto(s)"),
        // batch: journal column (identity form, switches, actions
        // grid group titles, project wizard), gui.rs.
        ("action.reset_session", "Reiniciar sesión"),
        ("dialog.cancel", "Cancelar"),
        (
            "dialog.close_with_job_running",
            "Hay un trabajo en curso (copia, transcripción o generación de proxies).\nCerrar la app lo cancelará a medias.\n\nCerrar igualmente?",
        ),
        ("board.others_title", "Otros discos conectados"),
        ("board.connected_title", "Discos conectados"),
        ("fold.plan_title", "Plan de copia"),
        ("fold.plan_summary", "Espacio, carpetas y roll"),
        ("fold.plan_empty", "Asigna los discos para calcularlo"),
        ("fold.actions_title", "Acciones y verificación"),
        ("fold.log_title", "Registro"),
        ("fold.log_lines", "{count} líneas"),
        ("fold.log_empty", "Vacío"),
        ("dialog.close", "Cerrar"),
        ("group.dailies", "Dailies"),
        ("group.ingesta", "Volcado"),
        ("group.verificacion", "Verificación"),
        // Design v2 §C2: the 12-field advanced editor grouped by proximity
        // (identidad / estructura de carpetas / roll y qc / dailies), each
        // with its own L1 caption — reuses "group.dailies" for the 4th.
        ("group.identidad", "Identidad"),
        ("group.estructura_carpetas", "Estructura de Carpetas"),
        ("group.roll_qc", "Roll y QC"),
        ("identity.camera_eyebrow", "Cámara"),
        ("identity.camera_status", "Cámara · {camera}"),
        ("identity.date", "Fecha"),
        ("identity.day", "Día"),
        ("identity.episode", "Episodio"),
        ("identity.media_kind", "Tipo de medio"),
        ("identity.media_kind_camera", "Cámara"),
        ("identity.media_kind_sound", "Sonido"),
        ("identity.no_camera", "— sin cámara —"),
        ("identity.operator", "Operador"),
        ("identity.roll", "Roll"),
        ("identity.roll_auto", "Auto"),
        ("identity.roll_manual", "Manual"),
        ("identity.unit", "Unidad"),
        ("journal.preset_applied", "Preset · {label}"),
        ("journal.preset_name_hint", "Nombre del Preset"),
        ("journal.preset_save_failed", "Preset NO guardado: {err}"),
        ("journal.preset_saved", "Preset guardado · {label}"),
        ("journal.save_as_preset_button", "Crear preset…"),
        ("journal.save_config_button", "Guardar"),
        ("panel.journal", "Jornada"),
        ("status.config_changed", "Config · {label}"),
        ("status.config_saved", "Configuración guardada"),
        ("status.project_reloaded", "Proyecto recargado"),
        ("status.project_save_failed", "Proyecto NO guardado: {err}"),
        ("status.project_saved", "Proyecto guardado"),
        ("switch.asc_mhl", "ASC MHL"),
        ("switch.copy_plan_b", "Copia verificada"),
        ("switch.force", "Rehacer informes y proxies"),
        ("switch.keep_root_order", "Mantener orden de discos"),
        ("switch.make_proxies", "Proxies"),
        ("switch.notify_on", "Avisar al terminar"),
        ("switch.state_on", "activado"),
        ("switch.state_off", "desactivado"),
        // Design v3 (README §Apariencia, guideline 08): Claro/Oscuro/
        // Automático segmented control. "auto"/"claro"/"oscuro" are the
        // literal `config["appearance"]` values `appearance_preference`
        // matches on — these 3 keys are only ever shown as labels.
        ("appearance.label", "Apariencia"),
        ("appearance.language", "Idioma"),
        ("appearance.lang_es", "Español"),
        ("appearance.lang_en", "English"),
        ("appearance.automatic", "Automático"),
        ("appearance.light", "Claro"),
        ("appearance.dark", "Oscuro"),
        ("switch.pdf_report", "Informe PDF"),
        ("switch.verify_source", "Releer fuente al verificar"),
        ("switch.webhook_label", "Webhook de Avisos"),
        ("switch.help.copy_plan_b", "Copia y verifica en el destino principal y, si se asigna, también en la copia de seguridad."),
        ("switch.help.asc_mhl", "Genera la cadena ASC MHL junto al reporte, fuera del directorio OCF del roll."),
        ("switch.help.verify_source", "Vuelve a leer el medio original tras copiar para detectar una tarjeta o lector degradándose."),
        ("switch.help.make_proxies", "Genera proxies de revisión fuera del roll OCF usando el perfil seleccionado."),
        ("switch.help.pdf_report", "Incluye un reporte PDF en la carpeta Reports de la jornada con identidad, archivos y resultados QC."),
        ("switch.help.force", "Al repetir una ingesta, vuelve a generar los reportes y proxies que ya existen. Nunca desactiva verificaciones ni sobrescribe el material original."),
        ("switch.help.keep_root_order", "Mantiene manualmente Copia principal y Copia de seguridad; desactivado permite priorizar el disco más rápido."),
        ("switch.help.notify_on", "Envía el aviso configurado cuando termina el trabajo, sin liberar automáticamente la tarjeta."),
        ("wizard.advanced_edit", "Edición Avanzada"),
        ("wizard.burn_clipname_checkbox", "Quemar nombre de clip en imagen"),
        ("wizard.burn_timecode_checkbox", "Quemar timecode en imagen"),
        ("wizard.camera_roster_label", "Roster de Cámaras (coma o línea por cámara)"),
        ("wizard.dailies_look_label", "Dailies (Look)"),
        ("wizard.field_ascmhl_author", "Autor ASC-MHL"),
        ("wizard.field_camera_media_dir", "Camera Media Dir"),
        ("wizard.field_dailies_dir", "Dailies Dir"),
        ("wizard.field_name", "Nombre"),
        ("wizard.field_production_dir", "Producción Dir"),
        ("wizard.field_qc_fps", "QC Fps (vacío = sin chequeo)"),
        ("wizard.field_qc_min_height", "QC Alto Min"),
        ("wizard.field_qc_min_width", "QC Ancho Min"),
        ("wizard.field_reports_dir", "Reports Dir"),
        ("wizard.field_roll_camera_infix", "Roll Infijo Cámara"),
        ("wizard.field_roll_digits", "Roll Dígitos"),
        ("wizard.field_roll_sound_prefix", "Roll Prefijo Sonido"),
        ("wizard.field_slug", "Slug"),
        ("wizard.field_sound_media_dir", "Sound Media Dir"),
        ("wizard.lut_hint", "LUT .cube (vacío = sin look)"),
        ("wizard.pick_button", "Elegir…"),
        ("wizard.pick_lut_title", "Selecciona la LUT 3D (.cube)"),
        ("wizard.project_profile", "Proyecto (Perfil)"),
        ("wizard.reload_button", "Recargar"),
        ("wizard.save_project_button", "Guardar Proyecto"),
        ("wizard.summary_dit", "DIT"),
        ("wizard.summary_project", "Proyecto"),
        ("wizard.summary_roll", "Rollo"),
        // Card Release Gate / safety-strip strings, applied only
        // after feedback on the EN draft -
        // these are contractual, not routine captions.
        ("gate.blocked_status", "Card Release Gate bloqueado"),
        (
            "gate.blocked_log",
            "Card Release Gate bloqueado: falta verificacion completa",
        ),
        ("gate.released_status", "Tarjeta liberada"),
        (
            "gate.released_log",
            "Tarjeta liberada por el operador · sigue el procedimiento DIT",
        ),
        ("gate.released_pill", "Tarjeta liberada"),
        ("gate.release_button", "Mantén para liberar"),
        ("gate.locked_pill", "Liberación pendiente"),
        (
            "gate.locked_help",
            "El candado se abre tras verificar la copia principal, el backup si está asignado, MHL, reporte y sonido. El procedimiento DIT sigue siendo obligatorio.",
        ),
        // Design v2 (guideline 07 §A5): the strip is now two typographic
        // tiers — a fixed prefix (rendered uppercase+tracked, like an
        // `eyebrow()` caption) and the message. The prefix used to be
        // baked into these two message strings ("Card Release Gate: ");
        // it now renders separately, so the message keys carry only the
        // substantive text.
        ("gate.strip_prefix", "Card Release Gate"),
        (
            "gate.strip_ready",
            "verificación técnica completa — copia principal, backup si está asignado, MHL, reporte y sonido. Sigue el procedimiento DIT antes de formatear.",
        ),
        (
            "gate.strip_not_ready",
            "No formatees la tarjeta. Revisa las copias, el MHL, el reporte y el sonido antes de liberarla.",
        ),
        (
            "dialog.confirm_ingest",
            "No formatees la tarjeta hasta completar el Card Release Gate.\n\nVolcar esta tarjeta con el flujo propio?",
        ),
        // Errores/mensajes de
        // CONSOLA de report/proxy/offload/main. Los textos escritos en
        // ARTEFACTOS del paquete (workflow_log.md, manifests, reportes MD)
        // NO se traducen: son contratos parseados (release_check lee el
        // workflow_log) y registros de entrega estables.
        ("engine.source_missing", "source no existe: {path}"),
        (
            "engine.roll_locked",
            "otra ingesta esta copiando este roll ahora mismo (PID {pid}): {path}. Espera a que termine; si es un resto de un crash, borra ese archivo.",
        ),
        (
            "engine.bad_folder_name",
            "{field} no puede ser «{value}»: tiene que ser un nombre de carpeta, sin barras y distinto de . y ..",
        ),
        (
            "engine.source_dest_overlap",
            "fuente y destino se solapan: {source} <-> {dest}. Elige un destino fuera de la tarjeta/fuente.",
        ),
        ("engine.no_clips", "no encontre clips de video en {path}"),
        (
            "engine.output_exists",
            "output ya existe y no esta vacio; usa --force: {path}",
        ),
        ("engine.tool_missing", "No encuentro {tool} en PATH"),
        ("engine.no_checksum", "no hay checksum en {path}"),
        ("engine.source_roll_fails", "source roll no verifica: {err}"),
        // NO migrados a proposito: "lectura del origen fallida" y "ya
        // existe, hash ok" viven en las filas del manifest del roll —
        // artefacto de registro, no consola.
        (
            "engine.missing_subcommand",
            "falta un subcomando (usa `onset-offload --help`)",
        ),
        (
            "engine.release_fail_banner",
            "*** HAY FALLOS: NO liberar tarjeta. Revisa el manifest. ***",
        ),
        ("engine.profile_invalid", "profile invalido: {profile}"),
        // Lote B: runner (labels de job, timeout, notificaciones), prosa de
        // consola de main y findings de release-check. Las lineas
        // clave:valor ("clips: N", "Report OK", "PASO n/m") quedan sin
        // traducir: salida de consola semiestructurada estable.
        ("engine.job.card_intake", "Ingesta"),
        (
            "engine.preflight_timeout",
            "TIMEOUT: la comprobación tardó más de {seconds}s.\nCierra cualquier selector de carpetas abierto, revisa que los discos estén montados y vuelve a ejecutar Preflight.\n\n{partial}",
        ),
        ("engine.notify.verified", "verificado"),
        ("engine.notify.failed", "con fallos"),
        ("engine.notify.cancelled", "detenido"),
        ("job.stop", "Detener"),
        ("job.stop_hover", "Para este trabajo y todo lo que lanzó (copia, proxies, transcripción)"),
        ("job.status_cancelled", "Trabajo detenido"),
        ("status.stopping", "Deteniendo…"),
        ("dialog.confirm_stop", "¿Detener el trabajo en curso?\n\nSe para ahora mismo. Si es un volcado, después podrás conservar lo copiado para reanudarlo o deshacerlo."),
        ("dialog.undo_offer", "Volcado detenido.\n\nLo que ha escrito este volcado: {files} ficheros ({size}) en\n{roots}\n\nDeshacer borra solo lo que creó este volcado en los destinos, nunca la tarjeta. Conservar lo deja ahí para reanudarlo relanzando la misma ingesta."),
        ("dialog.undo_button", "Mantén pulsado para deshacer"),
        ("dialog.keep_button", "Conservar lo copiado"),
        ("status.undo_launched", "Deshaciendo el volcado ({job_id})…"),
        ("status.undo_refused", "No se puede deshacer: {reason}"),
        ("status.undo_nothing", "El volcado se detuvo antes de escribir nada."),
        ("status.kept", "Lo copiado se conserva: relanza la misma ingesta para reanudar."),
        ("queue.paused", "Cola en pausa tras detener"),
        ("queue.resume", "Reanudar cola"),
        ("queue.resumed", "Cola reanudada"),
        ("engine.notify.webhook_failed", "aviso (webhook) fallo: {err}"),
        (
            "engine.notify.webhook_not_http",
            "la dirección tiene que empezar por http:// o https://",
        ),
        ("engine.notify.command_failed", "aviso (comando) fallo: {err}"),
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
        (
            "release.gate_failed",
            "«{item}» está marcado FAIL en el workflow_log de {roll} ({root})",
        ),
        ("release.report_invalid", "report de {roll} en {root}: {err}"),
        (
            "release.no_rolls",
            "no hay rolls de camara ni sonido para {shootday} en ningun root (revisa fecha/episodio/dia/unidad y las raices)",
        ),
        (
            "engine.clip_incomplete",
            "clip incompleto: {id} — falta sidecar {missing}",
        ),
        // Lote C: familia de seguridad "NO liberar tarjeta" + errores
        // frecuentes de operador (workflow/offload).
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
            "La copia registró {n} fallos: NO liberar tarjeta",
        ),
    ])
});

/// English strings — only the keys migrated so far.
pub static EN: LazyLock<HashMap<&'static str, &'static str>> = LazyLock::new(|| {
    HashMap::from([
        ("action.doctor", "Preflight"),
        ("action.next_roll", "Next Roll"),
        ("action.plan", "Review Plan"),
        ("action.ingest", "Offload & verify"),
        ("action.make_proxies", "Create Proxies"),
        ("action.day_sync_prep", "Prepare Day Sync"),
        ("action.transcribe_sound", "Transcribe Sound"),
        ("action.release_check", "Release Check"),
        ("action.release_verify", "Release Verify"),
        ("action.day_sync_prep.grid", "Sync Day"),
        (
            "bookmark.remember_failed",
            "Could not remember access to {path} — you may need to reselect it after restarting the app",
        ),
        (
            "bookmark.restore_partial_failure",
            "{count} volume access(es) could not be restored — reselect them if needed",
        ),
        ("dialog.choose_volume_path", "Choose a folder inside the volume"),
        ("error.save_config_failed", "Could not save config: {err}"),
        ("hero.assign_route_first", "Assign the route first"),
        ("hero.background_job_active", "Background job active"),
        (
            "hero.complete_route",
            "Complete the route: original media + primary copy",
        ),
        (
            "hero.resolve_route_issues",
            "Review the marked media and validate again",
        ),
        ("hero.dismiss", "Got it"),
        ("hero.failed_before", "The ingest of {source}, earlier in the queue, failed. Do not format that card."),
        ("hero.file_count", "File {n} of {total}"),
        ("hero.ingest_stopped", "The copy is incomplete. Do not format the card."),
        ("hero.see_log", "See log"),
        ("hero.time_left", "{eta} left"),
        ("guide.destination", "Choose a destination drive"),
        ("guide.blocked", "Review the assigned drives"),
        ("guide.both", "Choose source and destination"),
        ("guide.source", "Choose the source card"),
        ("guide.primary", "Choose the destination drive"),
        ("guide.single", "One destination"),
        ("guide.dual", "Two destinations"),
        ("guide.auto_roll", "Automatic roll"),
        ("guide.file", "File"),
        ("guide.mismatch", "The copy of {file} does not match the original. Retry the offload. If it fails again, check the cable, reader and drive."),
        ("guide.preferences", "Preferences"),
        ("guide.options", "Offload options"),
        ("guide.assign", "Use {name}"),
        ("hero.empty_title", "Choose the source card"),
        ("hero.empty_sub", "Click to select media or drag a drive from the list."),
        ("hero.ready_title", "Ready to ingest {source}"),
        ("hero.ready_sub", "Each file will be verified after copying."),
        ("hero.copy_title", "Ingesting {source}"),
        ("hero.copy_sub", "Keep the card and drives connected."),
        ("hero.fail_title", "The ingest failed. Do not format {source}"),
        (
            "hero.fail_sub",
            "Check the log: the cause is there. Nothing copied can be used yet.",
        ),
        ("hero.stopped_title", "Ingest stopped"),
        (
            "hero.stopped_sub",
            "The card stays in the app: retry or check the log to know why.",
        ),
        (
            "hero.verified_title",
            "{source} verified · Destinations: {disks}",
        ),
        (
            "hero.verified_sub",
            "Hold to release the card. The DIT decides and signs formatting.",
        ),
        (
            "hero.released_sub",
            "Card released. Keep the log and hand the copy to the DIT.",
        ),
        ("hero.ready_action", "Offload and verify"),
        ("hero.retry_action", "Retry the ingest"),
        ("hero.next_action", "Copy this card again"),
        ("job.undo_label", "Undo ingest"),
        ("progress.single_destination_verified", "Primary copy verified"),
        ("plan.ready_hint", "Disks assigned. Compute the plan to check\nspace and roll before copying."),
        ("status.plan_stale", "Plan out of date — compute it again"),
        ("status.warn_short", "Warning"),
        ("solution.card_unreliable", "The card or the reader does not always return the same data. Try another reader or cable and repeat the ingest. Do not format the card."),
        ("solution.card_read", "A file on the card could not be read. Try another reader or cable and repeat the ingest. Do not format the card."),
        ("solution.other_file", "The disk already has a different file with that name, and it was not touched. Check the roll number: it may belong to another card."),
        ("solution.reports_exist", "This card already has reports. Turn on \"Redo reports and proxies\" and retry."),
        ("solution.copy_differs", "The copy does not match the card. Repeat the ingest; if it happens again, change the cable, reader or disk. Do not format the card."),
        ("solution.disk_gone", "A file or a disk can no longer be reached. Check that the card and the disks are still connected, then retry."),
        ("hero.copying", "Copying…"),
        ("hero.copying_pct", "Copying and verifying, {pct} %"),
        ("hero.finishing", "Finishing the ingest…"),
        ("hero.verified", "Copy verified"),
        ("hero.job_running", "In progress…"),
        (
            "hero.dual_destination_copy",
            "Copy + verification to 2 destinations",
        ),
        (
            "hero.single_destination_copy",
            "Copy + verification to the primary destination",
        ),
        ("hero.enqueue", "Add to queue"),
        ("hero.ingest_next_roll", "Offload Next Roll"),
        (
            "hero.queue_after_current",
            "Will copy after the queue finishes ({queued} waiting)",
        ),
        (
            "hero.queue_after_job",
            "Will copy when the current job finishes",
        ),
        ("hero.retry_hint", "The ingest did not finish properly. Do not format the card."),
        ("hero.retry_ingest", "Retry Offload"),
        ("hero.verified_on_two", "Verified on 2 destinations"),
        ("hero.verified_on_one", "Verified on 1 destination"),
        ("job.status_done", "Job finished"),
        ("job.status_failed", "Job failed"),
        ("job.status_missing", "Job not found"),
        ("job.status_other", "Job: {other}"),
        ("job.status_running", "Job running: {job_id}"),
        ("label.card_fallback", "Card"),
        ("label.disk_fallback", "Disk"),
        ("log.earlier_lines", "… {count} earlier lines"),
        (
            "log.empty",
            "No activity yet. Assign volumes and press Ingest to start the verified copy.",
        ),
        ("log.line_count", "{count} lines"),
        ("log.title", "Engine Log"),
        ("panel.volumes", "Media and storage"),
        (
            "plan.card_structure_warning",
            "Destination contains a camera-card structure ({marker}) — \
             are the roles reversed? Check source and destination",
        ),
        ("plan.chip_does_not_fit", "DOESN'T FIT"),
        ("plan.chip_fits", "FITS"),
        ("plan.chip_unavailable", "NOT AVAILABLE"),
        (
            "plan.empty_hint",
            "Assign the original media and the primary copy\nto compute the pre-ingest plan.",
        ),
        ("plan.free_space", "Free"),
        (
            "plan.fs_largest_file_warning",
            "Destination is {fstype} and cannot hold the source's largest file \
             ({gb} GB) — reformat the disk as exFAT/APFS",
        ),
        ("plan.roll_resolved", "Resolved Roll"),
        ("plan.root_ok", "✔ exists  ✔ writable"),
        ("plan.root_unavailable", "× not available"),
        ("plan.shootday", "Shootday"),
        ("plan.source_card", "Card"),
        (
            "plan.source_inside_card_warning",
            "The source looks like the INSIDE of a {label} card ({root}) — \
             ingest the card root or sidecars/metadata will be left behind",
        ),
        ("plan.source_size", "Source Size"),
        (
            "plan.stale_warning",
            "⚠ Configuration changed — recompute the plan before copying.",
        ),
        ("plan.subtitle", "derived from identity + volumes"),
        ("plan.title", "Copy Plan"),
        ("plan.write_speed", "· {speed} MB/s write"),
        (
            "progress.assign_source_and_primary",
            "Assign source and primary",
        ),
        ("progress.awaiting_confirmation", "Awaiting confirmation"),
        (
            "progress.check_log_before_retry",
            "Check the error in the log before retrying",
        ),
        (
            "progress.copying_verifying",
            "Copying + verifying · single card read",
        ),
        (
            "progress.job_in_progress",
            "In progress · follow the detail in the Engine Log",
        ),
        (
            "progress.dual_destination_verified",
            "Dual destination verified",
        ),
        ("queue.cancel_hover", "Cancel this queued ingest"),
        ("queue.cancelled", "Queued offload cancelled"),
        ("queue.title", "Queued"),
        ("review.applied", "Review applied to the report"),
        ("review.apply_button", "Apply to Report"),
        (
            "review.apply_failed",
            "Applying the review to the report failed",
        ),
        ("review.empty", "No clips yet on this roll."),
        ("review.note_hint", "Short note"),
        ("review.save_button", "Save"),
        (
            "review.save_failed",
            "Saving the review failed on {root}: {err}",
        ),
        ("review.saved", "Review saved"),
        ("review.title", "Clip review"),
        ("role.backup", "Safety copy"),
        ("role.primary", "Primary copy"),
        ("role.source", "Original media"),
        ("role.backup_short", "Safety"),
        ("role.primary_short", "Primary"),
        ("role.source_short", "Original"),
        ("route.title", "Ingest workflow"),
        ("route.subtitle", "configure from left to right"),
        ("route.preset", "Preset"),
        ("route.preset_none", "Select a preset"),
        ("route.preset_help", "Applies shootday, camera and options"),
        ("route.source_help", "Card or media read without modification"),
        ("route.primary_help", "First verified working copy"),
        ("route.backup_help", "Second copy on another physical disk"),
        ("route.unassigned", "Not assigned"),
        ("board.title", "Media assignment"),
        ("board.subtitle", "Place each disk in its role before copying"),
        ("board.detected", "Detected disks"),
        ("board.detected_help", "Select or drag a disk into a role"),
        ("board.empty_tray", "Connect media to begin"),
        ("route.media", "Media"),
        ("route.source_hint", "Card or drive with original footage"),
        ("route.primary_hint", "Drive that will receive the files"),
        ("route.backup_hint", "Optional · Another physical drive"),
        ("board.source_empty", "Choose card"),
        ("board.primary_empty", "Choose destination drive"),
        ("board.backup_empty", "Add another drive"),
        ("board.optional", "optional"),
        ("board.capacity_free", "{free} free of {total}"),
        ("board.disk_help", "Click to select or drag into a role"),
        ("board.clear", "Remove"),
        ("board.change_folder", "Change folder"),
        ("board.locked", "Assignment is locked while a job is running"),
        ("board.ready", "Route ready"),
        ("board.incomplete", "Assign the original media and primary copy"),
        ("board.needs_attention", "Resolve the route warnings"),
        ("board.error.disconnected", "Drive disconnected — reconnect or remove it"),
        ("board.error.identity_unknown", "Physical identity cannot be verified"),
        (
            "board.error.identity_help",
            "The device could not be identified. Reconnect or select it again.",
        ),
        ("board.error.same_device", "This is the same device already used for {role}"),
        ("board.error.no_space", "Needs {required}; only {free} is free"),
        ("board.drag_valid", "Drop to assign"),
        ("board.drag_invalid", "This disk cannot take this role"),
        ("board.details", "Ingest details"),
        ("board.flow.source", "Original"),
        ("board.flow.single", "Primary copy"),
        ("board.flow.dual", "Primary + safety copy"),
        ("board.flow.prepare", "Prepare the copy route"),
        ("board.flow.copying", "Copying and verifying · {pct}%"),
        ("board.flow.help", "The route becomes measured progress while copying and verifying"),
        ("solution.title", "How to fix it"),
        (
            "solution.helpers_missing",
            "Video tools are missing. If you use the official package, download or extract the complete folder again: ffmpeg and ffprobe must be inside Helpers. For a manual installation, install FFmpeg and restart the application.",
        ),
        (
            "solution.no_space",
            "The destination does not have enough space. Choose another path or disk for Primary copy/Safety copy, then recalculate the plan before ingesting.",
        ),
        (
            "solution.read_only",
            "The destination is read-only. Check the mount and permissions, or choose another writable disk.",
        ),
        (
            "solution.source_missing",
            "The original media is no longer available. Reconnect the card and select it again before retrying.",
        ),
        ("status.backup_assigned", "Backup assigned"),
        ("status.backup_cleared", "Backup cleared"),
        ("status.capacity_unavailable", "—"),
        ("status.copying_pct", "Copying · {pct}%"),
        ("status.job_running", "{label} · in progress"),
        ("status.fail_short", "FAILED"),
        ("status.failed_suffix", "failed"),
        ("status.ingest_cancelled", "Offload cancelled"),
        ("status.ingest_launched", "Offload started: {job_id}"),
        (
            "status.ingest_queued",
            "Offload queued (position {position})",
        ),
        ("status.launched_suffix", "started: {job_id}"),
        ("status.no_route", "No route"),
        ("status.ok_suffix", "OK"),
        ("status.path_assigned", "Path assigned"),
        ("status.path_cleared", "Path cleared"),
        ("status.plan_computed", "Plan computed"),
        ("status.plan_failed", "Plan failed"),
        ("status.primary_assigned", "Primary destination assigned"),
        ("status.primary_cleared", "Primary destination cleared"),
        ("status.ready", "Ready"),
        (
            "status.reset_blocked_by_running_job",
            "Can't reset while a job is running",
        ),
        ("status.route_incomplete", "Incomplete route"),
        ("status.route_ready", "Route ready"),
        ("status.source_assigned", "Source assigned"),
        ("status.source_cleared", "Source cleared"),
        ("status.verified", "Verified"),
        ("volumes.almost_full", "Almost full"),
        (
            "volumes.auto_refresh_hover",
            "Auto-refresh every {secs}s (click to {action})",
        ),
        ("volumes.choose_path", "Choose…"),
        (
            "volumes.eject_hover",
            "Hide from the list (does not unmount the disk)",
        ),
        (
            "volumes.none_mounted",
            "No volumes mounted.\nConnect the card and both disks.",
        ),
        ("volumes.pause", "pause"),
        (
            "volumes.quick_access_empty",
            "Paths you use will show up here so you can reuse them without retyping.",
        ),
        ("volumes.quick_access", "Quick Access"),
        ("volumes.resume", "resume"),
        ("volumes.show_hidden", "Show {hidden} hidden"),
        ("action.reset_session", "Reset Session"),
        ("dialog.cancel", "Cancel"),
        ("board.others_title", "Other connected drives"),
        ("board.connected_title", "Connected drives"),
        ("fold.plan_title", "Copy plan"),
        ("fold.plan_summary", "Space, folders and roll"),
        ("fold.plan_empty", "Assign drives to calculate the plan"),
        ("fold.actions_title", "Actions and verification"),
        ("fold.log_title", "Log"),
        ("fold.log_lines", "{count} lines"),
        ("fold.log_empty", "Empty"),
        ("dialog.close", "Close"),
        (
            "dialog.close_with_job_running",
            "A job is running (copy, transcription, or proxy generation).\nClosing the app will cancel it midway.\n\nClose anyway?",
        ),
        ("group.dailies", "Dailies"),
        ("group.ingesta", "Offload"),
        ("group.verificacion", "Verification"),
        ("group.identidad", "Identity"),
        ("group.estructura_carpetas", "Folder Structure"),
        ("group.roll_qc", "Roll & QC"),
        ("identity.camera_eyebrow", "Camera"),
        ("identity.camera_status", "Camera · {camera}"),
        ("identity.date", "Date"),
        ("identity.day", "Day"),
        ("identity.episode", "Episode"),
        ("identity.media_kind", "Media Type"),
        ("identity.media_kind_camera", "Camera"),
        ("identity.media_kind_sound", "Sound"),
        ("identity.no_camera", "— no camera —"),
        ("identity.operator", "Operator"),
        ("identity.roll", "Roll"),
        ("identity.roll_auto", "Auto"),
        ("identity.roll_manual", "Manual"),
        ("identity.unit", "Unit"),
        ("journal.preset_applied", "Preset · {label}"),
        ("journal.preset_name_hint", "Preset Name"),
        ("journal.preset_save_failed", "Preset NOT saved: {err}"),
        ("journal.preset_saved", "Preset saved · {label}"),
        ("journal.save_as_preset_button", "Save as Preset…"),
        ("journal.save_config_button", "Save"),
        ("panel.journal", "Day"),
        ("status.config_changed", "Config · {label}"),
        ("status.config_saved", "Configuration saved"),
        ("status.project_reloaded", "Project reloaded"),
        ("status.project_save_failed", "Project NOT saved: {err}"),
        ("status.project_saved", "Project saved"),
        ("switch.asc_mhl", "ASC MHL"),
        ("switch.copy_plan_b", "Verified copy"),
        ("switch.force", "Redo reports and proxies"),
        ("switch.keep_root_order", "Keep disk order"),
        ("switch.make_proxies", "Proxies"),
        ("switch.notify_on", "Notify on finish"),
        ("switch.state_on", "on"),
        ("switch.state_off", "off"),
        ("appearance.label", "Appearance"),
        ("appearance.language", "Language"),
        ("appearance.lang_es", "Español"),
        ("appearance.lang_en", "English"),
        ("appearance.automatic", "Automatic"),
        ("appearance.light", "Light"),
        ("appearance.dark", "Dark"),
        ("switch.pdf_report", "PDF report"),
        ("switch.verify_source", "Re-read source on verify"),
        ("switch.webhook_label", "Notification Webhook"),
        ("switch.help.copy_plan_b", "Copies and verifies to the primary destination and, when assigned, the safety copy too."),
        ("switch.help.asc_mhl", "Generates the ASC MHL chain beside the report, outside the roll OCF directory."),
        ("switch.help.verify_source", "Reads the original media again after copying to detect a degrading card or reader."),
        ("switch.help.make_proxies", "Generates review proxies outside the OCF roll using the selected profile."),
        ("switch.help.pdf_report", "Includes a PDF in the shootday Reports folder with identity, files and QC results."),
        ("switch.help.force", "When an ingest is repeated, makes the reports and proxies that already exist again. It never disables verification or overwrites the original footage."),
        ("switch.help.keep_root_order", "Keeps Primary copy and Safety copy manually assigned; off allows the faster disk to lead."),
        ("switch.help.notify_on", "Sends the configured notification when the job finishes without automatically releasing the card."),
        ("wizard.advanced_edit", "Advanced Edit"),
        ("wizard.burn_clipname_checkbox", "Burn clip name into image"),
        ("wizard.burn_timecode_checkbox", "Burn timecode into image"),
        ("wizard.camera_roster_label", "Camera Roster (comma or one per line)"),
        ("wizard.dailies_look_label", "Dailies (Look)"),
        ("wizard.field_ascmhl_author", "ASC-MHL Author"),
        ("wizard.field_camera_media_dir", "Camera Media Dir"),
        ("wizard.field_dailies_dir", "Dailies Dir"),
        ("wizard.field_name", "Name"),
        ("wizard.field_production_dir", "Production Dir"),
        ("wizard.field_qc_fps", "QC Fps (empty = no check)"),
        ("wizard.field_qc_min_height", "QC Min Height"),
        ("wizard.field_qc_min_width", "QC Min Width"),
        ("wizard.field_reports_dir", "Reports Dir"),
        ("wizard.field_roll_camera_infix", "Roll Camera Infix"),
        ("wizard.field_roll_digits", "Roll Digits"),
        ("wizard.field_roll_sound_prefix", "Roll Sound Prefix"),
        ("wizard.field_slug", "Slug"),
        ("wizard.field_sound_media_dir", "Sound Media Dir"),
        ("wizard.lut_hint", "LUT .cube (empty = no look)"),
        ("wizard.pick_button", "Choose…"),
        ("wizard.pick_lut_title", "Select the 3D LUT (.cube)"),
        ("wizard.project_profile", "Project (Profile)"),
        ("wizard.reload_button", "Reload"),
        ("wizard.save_project_button", "Save Project"),
        ("wizard.summary_dit", "DIT"),
        ("wizard.summary_project", "Project"),
        ("wizard.summary_roll", "Roll"),
        ("gate.blocked_status", "Card Release Gate blocked"),
        (
            "gate.blocked_log",
            "Card Release Gate blocked: full verification is missing",
        ),
        ("gate.released_status", "Card released"),
        (
            "gate.released_log",
            "Card released by the operator · follow the DIT procedure",
        ),
        ("gate.released_pill", "Card released"),
        ("gate.release_button", "Hold to release"),
        ("gate.locked_pill", "Release pending"),
        (
            "gate.locked_help",
            "The lock opens after the primary copy, backup if assigned, MHL, report, and sound are verified. The DIT procedure is still required.",
        ),
        ("gate.strip_prefix", "Card Release Gate"),
        (
            "gate.strip_ready",
            "technical verification complete — primary copy, backup if assigned, MHL, report, and sound. Follow the DIT procedure before formatting.",
        ),
        (
            "gate.strip_not_ready",
            "Do not format the card. Check the copies, MHL, report and sound before release.",
        ),
        (
            "dialog.confirm_ingest",
            "Do not format the card until the Card Release Gate is complete.\n\nOffload this card with its own workflow?",
        ),
        // Engine console messages. The
        // release banner mirrors the approved vocabulary for the gate
        // strip ("DO NOT format the card").
        ("engine.source_missing", "source does not exist: {path}"),
        (
            "engine.roll_locked",
            "another ingest is copying this roll right now (PID {pid}): {path}. Wait for it to finish; if it is a leftover from a crash, delete that file.",
        ),
        (
            "engine.bad_folder_name",
            "{field} cannot be \"{value}\": it must be a folder name, with no slashes, and not . or ..",
        ),
        (
            "engine.source_dest_overlap",
            "source and destination overlap: {source} <-> {dest}. Pick a destination outside the card/source.",
        ),
        ("engine.no_clips", "no video clips found in {path}"),
        (
            "engine.output_exists",
            "output already exists and is not empty; use --force: {path}",
        ),
        ("engine.tool_missing", "Cannot find {tool} on PATH"),
        ("engine.no_checksum", "no checksum in {path}"),
        ("engine.source_roll_fails", "source roll fails verification: {err}"),
        (
            "engine.missing_subcommand",
            "missing subcommand (use `onset-offload --help`)",
        ),
        (
            "engine.release_fail_banner",
            "*** FAILURES FOUND: do NOT release the card. Check the manifest. ***",
        ),
        ("engine.profile_invalid", "invalid profile: {profile}"),
        // Engine batch B (runner, main console prose, release-check findings).
        ("engine.job.card_intake", "Ingest"),
        (
            "engine.preflight_timeout",
            "TIMEOUT: the check took more than {seconds}s.\nClose any open folder picker, check that the disks are mounted, and run Preflight again.\n\n{partial}",
        ),
        ("engine.notify.verified", "verified"),
        ("engine.notify.failed", "with failures"),
        ("engine.notify.cancelled", "stopped"),
        ("job.stop", "Stop"),
        ("job.stop_hover", "Stop this job and everything it launched (copy, proxies, transcription)"),
        ("job.status_cancelled", "Job stopped"),
        ("status.stopping", "Stopping…"),
        ("dialog.confirm_stop", "Stop the running job?\n\nIt stops right now. If it is an ingest, you can then keep what was copied to resume it, or undo it."),
        ("dialog.undo_offer", "Ingest stopped.\n\nWhat this ingest wrote: {files} files ({size}) on\n{roots}\n\nUndo deletes only what this ingest created on the destinations, never the card. Keep leaves it there so re-running the same ingest resumes it."),
        ("dialog.undo_button", "Hold to undo ingest"),
        ("dialog.keep_button", "Keep what was copied"),
        ("status.undo_launched", "Undoing the ingest ({job_id})…"),
        ("status.undo_refused", "Cannot undo: {reason}"),
        ("status.undo_nothing", "The ingest stopped before writing anything."),
        ("status.kept", "What was copied is kept: re-run the same ingest to resume."),
        ("queue.paused", "Queue paused after a stop"),
        ("queue.resume", "Resume queue"),
        ("queue.resumed", "Queue resumed"),
        (
            "engine.notify.webhook_failed",
            "notification (webhook) failed: {err}",
        ),
        (
            "engine.notify.webhook_not_http",
            "the address must start with http:// or https://",
        ),
        (
            "engine.notify.command_failed",
            "notification (command) failed: {err}",
        ),
        ("engine.release.falta", "MISSING: {finding}"),
        ("engine.release.aviso", "WARNING: {aviso}"),
        (
            "engine.no_camera_rolls",
            "No camera rolls for {shootday} (check date/identity and disks).",
        ),
        ("engine.day_line", "Shoot day: {slug}"),
        ("engine.day_created", "Created in 01_PRODUCTION and 02_DAILIES."),
        (
            "engine.transcribe_summary",
            "transcribed: {done}, already existing: {existing}",
        ),
        ("release.mhl_missing", "missing ASC MHL {path}"),
        ("release.mhl_unreadable", "unreadable ASC MHL {path}"),
        ("release.mhl_unreadable_err", "unreadable ASC MHL {path} ({err})"),
        (
            "release.mhl_count_mismatch",
            "the ASC MHL for {roll} covers {n} files but the roll has {m}",
        ),
        (
            "release.mhl_placeholder_hash",
            "trial/placeholder hash in the ASC MHL for {roll}: '{hash}'",
        ),
        ("release.roll_missing", "roll {roll} missing in {root}"),
        (
            "release.proxy_inside_ocf",
            "proxy inside the OCF of {roll}: {path}",
        ),
        (
            "release.log_missing",
            "missing workflow_log.md for {roll} in {root}",
        ),
        (
            "release.log_no_gate",
            "workflow_log for {roll} in {root} has no Card Release Gate section",
        ),
        (
            "release.gate_unfilled",
            "{n} gate items unfilled in the workflow_log for {roll} ({root})",
        ),
        (
            "release.gate_failed",
            "\"{item}\" is marked FAIL in the workflow_log for {roll} ({root})",
        ),
        ("release.report_invalid", "report for {roll} in {root}: {err}"),
        (
            "release.no_rolls",
            "no camera or sound rolls for {shootday} in any root (check date/episode/day/unit and the roots)",
        ),
        (
            "engine.clip_incomplete",
            "incomplete clip: {id} — missing sidecar {missing}",
        ),
        // Batch C safety errors — mirror the gate approved vocabulary
        // ("do NOT release/format the card").
        (
            "engine.source_unstable",
            "SOURCE READ UNSTABLE: {path} returns different bytes across re-reads (expected xxh64 {expected}, re-read {reread}); the reader/card is not reliable — do NOT release the card",
        ),
        (
            "engine.incomplete_copy",
            "INCOMPLETE at {root}: {missing} file(s) missing, {mismatch} with different size vs the card — do NOT release the card ({detail})",
        ),
        (
            "engine.roll_required",
            "--roll is required with --layout netflix-fi",
        ),
        (
            "engine.camera_invalid",
            "invalid camera '{camera}'. Valid: {valid}",
        ),
        (
            "engine.readonly_destination",
            "read-only destination: {root} — repair the disk (fsck) or choose another destination",
        ),
        (
            "engine.copy_failures",
            "Copy reported {n} failures: do NOT release the card",
        ),
    ])
});
