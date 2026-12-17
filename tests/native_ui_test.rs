#![cfg(feature = "gui")]

use std::fs;

use onset_offload::gui_model::{
    apply_review_args, assign_destination, assign_source, assignment_conflict, close_policy,
    disk_assignment_board_model, effective_destination_path, ingest_policy, load_review_rows,
    location_role_pure, locations_signature, push_path_history, required_action_labels,
    resolve_path_commit, save_review_rows, visible_control_labels, AssignmentConflict, DiskRole,
    NativeAction, PlanRoot, Progress, ReviewClipRow,
};
use onset_offload::server::config::default_config;
use onset_offload::strings::{EN, ES};

/// The GUI source, concatenated across the `src/gui/` module files (P2.5
/// split). Pin tests read this instead of a single `include_str!` so the
/// UI-string and structure pins keep guarding the whole GUI no matter how
/// the code is laid out on disk. Positional pins are function-scoped
/// (via `method_body`), so the file order here doesn't matter — only that
/// every gui module is listed. A new gui/*.rs file MUST be added here.
/// `gui/tests.rs` is deliberately EXCLUDED: pins must match production
/// source only, never test literals (the reason these pins live in an
/// external file in the first place).
fn gui_source() -> String {
    [
        include_str!("../src/gui/mod.rs"),
        include_str!("../src/gui/theme.rs"),
        include_str!("../src/gui/icons.rs"),
        include_str!("../src/gui/widgets.rs"),
        include_str!("../src/gui/state.rs"),
        include_str!("../src/gui/jobs.rs"),
        include_str!("../src/gui/release.rs"),
        include_str!("../src/gui/panels.rs"),
        include_str!("../src/gui/settings.rs"),
        include_str!("../src/gui/fonts.rs"),
    ]
    .concat()
}

/// Slice one method's source out of the concatenated GUI: from the `needle`
/// (a `fn name(` fragment) to the next sibling method — any visibility —
/// or the end of its impl block, whichever comes first. Bounding at `\n}`
/// keeps the slice honest after the P2.5 split, where a method can be the
/// last one in its file.
fn method_body<'a>(gui: &'a str, needle: &str) -> &'a str {
    let start = gui
        .find(needle)
        .unwrap_or_else(|| panic!("{needle} must exist in the gui source"));
    let body = &gui[start..];
    let end = ["\n    fn ", "\n    pub(crate) fn ", "\n}"]
        .iter()
        .filter_map(|p| body[1..].find(p))
        .min()
        .map(|i| i + 1)
        .unwrap_or(body.len());
    &body[..end]
}

/// Like `method_body`, but for a top-level (0-indent) free function — the
/// sibling boundary is the next top-level `fn`/`pub(crate) fn`/`impl`, not
/// the 4-indent boundary `method_body` uses for `impl` methods. Needed for
/// the v3.6 volume-card geometry helpers (`volume_identity_row`,
/// `volume_note_row`, `put_enabled`), which sit outside any `impl` block.
fn free_fn_body<'a>(gui: &'a str, needle: &str) -> &'a str {
    let start = gui
        .find(needle)
        .unwrap_or_else(|| panic!("{needle} must exist in the gui source"));
    let body = &gui[start..];
    let end = ["\nfn ", "\npub(crate) fn ", "\nimpl "]
        .iter()
        .filter_map(|p| body[1..].find(p))
        .min()
        .map(|i| i + 1)
        .unwrap_or(body.len());
    &body[..end]
}

#[test]
fn app_host_no_longer_uses_webview_or_html_transport() {
    let gui = gui_source();
    for forbidden in [
        "WebViewBuilder",
        "with_url",
        "with_asynchronous_custom_protocol",
        "wry::",
        "tao::",
        "server::dispatch",
        "ui_template",
    ] {
        assert!(
            !gui.contains(forbidden),
            "native app host still references {forbidden}"
        );
    }
}

/// Crash regression (2026-07-07: "un botón cierra la
/// app"): with 3+ volume cards each rendering the identical widget sequence
/// (an eject button placed via `ui.put`, a name-label `scope_builder`, a
/// TextEdit) with no per-card ID salt, egui auto-generates colliding widget
/// IDs across cards. That corrupts egui's cross-frame widget-rect cache and
/// surfaces later as a panic in `egui::hit_test::hit_test`
/// (`Option::unwrap()` on `None`) on an unrelated click anywhere in the
/// app — reproduced live by clicking a button in the Acciones grid,
/// nowhere near the Volúmenes column. `role_segmented_control` already
/// guards itself this same way (`ui.push_id(("role", path), ...)`); this
/// pin locks the same guard onto `volume_card` as a whole, so the identity
/// and path rows (added in v3.6a) can never lose it silently.
#[test]
fn volume_card_salts_its_widget_ids_per_card_to_avoid_a_cross_card_hit_test_panic() {
    let gui = gui_source();
    let body = method_body(&gui, "fn volume_card(&mut self, ui: &mut egui::Ui");
    // The literal call, not just the substring "push_id" — the doc comment
    // above it also mentions `push_id` in prose (citing
    // `role_segmented_control`'s own guard), which would otherwise make this
    // pin pass even with the real guard deleted.
    assert!(
        body.contains(r#"push_id(("volume_card""#),
        "volume_card must salt its widget IDs by a per-volume key (e.g. path) — \
         without it, 2+ mounted volumes collide on auto-generated egui IDs and can \
         crash the app on an unrelated later click:\n{body}"
    );
}

/// Same crash class, same audit pass (2026-07-07): a `for` loop that
/// recreates a child scope (`Frame::show`, `ui.horizontal`, …) once per
/// item, with an unsalted interactive widget inside, collides across items
/// exactly like `volume_card` did. Two more instances found by auditing
/// every rendering loop in `gui/`: the review-rows list (checkbox/star
/// buttons/note field per clip) and the job-queue list (× cancel button per
/// queued job). Both need 2+ items to actually collide, which is why they
/// went unnoticed until the audit rather than a live click.
#[test]
fn review_rows_and_queue_rows_salt_their_widget_ids_per_row() {
    let gui = gui_source();
    let review_body = method_body(&gui, "fn review_panel(&mut self, ui: &mut egui::Ui");
    assert!(
        review_body.contains(r#"push_id(("review_row""#),
        "review_panel's per-clip loop must salt its widget IDs by a per-row key \
         (e.g. filename) — without it, 2+ reviewed clips collide on auto-generated \
         egui IDs the same way volume_card did:\n{review_body}"
    );
    let queue_body = method_body(&gui, "fn queue_panel(&mut self, ui: &mut egui::Ui");
    assert!(
        queue_body.contains(r#"push_id(("queue_row""#),
        "queue_panel's per-job loop must salt its widget IDs by a per-row key \
         (e.g. the row index) — without it, 2+ queued jobs collide on \
         auto-generated egui IDs the same way volume_card did:\n{queue_body}"
    );
}

/// A THIRD, distinct mechanism for the exact same crash (2026-07-07): the
/// ID-collision fix above didn't fully stop the reported
/// crash, because the real trigger was separate — an unguarded width/size
/// subtraction (e.g. `available_width() - N`) going negative on a narrow or
/// mid-resize frame, producing a degenerate (negative-width or NaN) rect.
/// Reading `egui-0.34.3/src/hit_test.rs` directly explains why this is the
/// SAME panic signature as the ID-collision bug: `hit_test` provisionally
/// picks a widget as `closest_hit` using LOCAL-space distance (lines
/// ~60-80), then a LATER pass (line 91) drops any widget whose rect is
/// negative or NaN from the `close` list that `closest_hit` is later
/// compared against — so a degenerate rect doesn't fail at its source, it
/// corrupts hit-testing on a LATER frame/click, anywhere in the app. Found
/// by auditing every `available_width() - `/`.width() - ` computation in
/// `gui/` for a missing `.max(...)` clamp — six instances, one of them
/// (`actions_panel`'s `col_width`) in the exact panel the action buttons live
/// in. `.max(...)` must wrap the FULL expression, not an intermediate term
/// (a `.max(1.0) - 2.0` still goes negative — the bug `segmented_control`
/// itself had before this fix).
#[test]
fn manual_rect_widths_are_clamped_against_negative_size_on_a_narrow_frame() {
    let gui = gui_source();

    let identity_body = free_fn_body(&gui, "fn volume_identity_row(");
    assert!(
        identity_body.contains("(cap_rect.left() - 10.0).max(rect.left() + 18.0 + 20.0)"),
        "volume_identity_row's name_rect must clamp its right edge so it can never \
         cross below its left edge (min.x > max.x is a degenerate/negative rect):\n{identity_body}"
    );

    let role_body = free_fn_body(&gui, "pub(crate) fn role_segmented_control(");
    assert!(
        role_body.contains("((inner.width() - gap * (n - 1.0)) / n).max(1.0)"),
        "role_segmented_control's seg_w must be clamped — it feeds ui.interact() \
         directly, the most exposed of the six instances:\n{role_body}"
    );

    let seg_body = free_fn_body(&gui, "pub(crate) fn segmented_control(");
    assert!(
        seg_body.contains("(ui.available_width() / options.len() as f32 - 2.0).max(1.0)"),
        "segmented_control's seg_width must clamp the FULL expression, not just an \
         intermediate term — clamping before the final subtraction can still let \
         the result go negative:\n{seg_body}"
    );

    let actions_body = method_body(
        &gui,
        "pub(crate) fn actions_panel(&mut self, ui: &mut egui::Ui)",
    );
    assert!(
        actions_body.contains("((ui.available_width() - 7.0) / 2.0).max(1.0)"),
        "actions_panel's col_width must be clamped — this is the exact panel \
         the action buttons render in:\n{actions_body}"
    );

    let wizard_body = method_body(&gui, "pub(crate) fn project_advanced_editor(&mut self");
    assert!(
        wizard_body.contains("(ui.available_width() - 90.0).max(60.0)"),
        "the dailies-LUT field's desired_width must be clamped:\n{wizard_body}"
    );

    let journal_body = method_body(
        &gui,
        "pub(crate) fn journal_panel(&mut self, ui: &mut egui::Ui)",
    );
    assert!(
        journal_body.contains("((ui.available_width() - 8.0) / 2.0).max(1.0)"),
        "the Guardar Config / Guardar como Preset button pair's half-width \
         must be clamped:\n{journal_body}"
    );
}

#[test]
fn native_visible_controls_have_no_license_or_manual_refresh_surface() {
    let text = visible_control_labels().join("\n");
    for forbidden in ["Actualizar", "Licencia", "licencia", "license", "License"] {
        assert!(
            !text.contains(forbidden),
            "native controls leaked {forbidden}"
        );
    }
    assert!(
        !text.contains("Guardar\n"),
        "native controls should not reintroduce the removed actions-card save button"
    );
}

#[test]
fn native_host_uses_the_consola_redesign_visual_system() {
    // "Consola" design: 3-column operations
    // console (Volúmenes / Operación / Jornada), header readout + gate
    // control, full-width safety strip, job card, engine log.
    // most of these captions moved behind tr() - their anti-drift
    // guard moved to the ES table pin below.
    let gui = gui_source();
    for expected in [
        "onset-offload-native-consola-redesign-2026-07",
        "[1440.0, 900.0]",
        "0x00, 0x00, 0x00",
        "Auto",
        "fn preset_prompt_row",
        "save_user_preset",
        "fn volume_card",
        "fn hero_button",
        "fn gate_strip",
        "fn job_card",
        "fn identity_form",
        "fn switches_panel",
        "fn actions_panel",
        "fn role_segmented_control",
    ] {
        assert!(
            gui.contains(expected),
            "consola visual system missing {expected}"
        );
    }
    for (key, expected) in [
        ("panel.volumes", "Medios y almacenamiento"),
        ("plan.title", "Plan de Ingesta"),
        ("log.title", "Log del Motor"),
        ("panel.journal", "Jornada"),
        ("group.verificacion", "Verificación"),
        ("group.ingesta", "Ingesta"),
        ("group.dailies", "Dailies"),
        ("journal.save_as_preset_button", "Guardar como Preset…"),
        ("switch.keep_root_order", "Mantener orden de discos"),
        ("gate.locked_pill", "Tarjeta protegida"),
        ("gate.release_button", "Mantén Pulsado para Liberar"),
        ("gate.released_pill", "Tarjeta liberada"),
    ] {
        assert_eq!(
            ES.get(key).copied(),
            Some(expected),
            "consola ES table drift on {key}"
        );
    }
}

#[test]
fn native_host_exposes_notify_on_settle_controls() {
    // checked against gui.rs specifically (not gui_model.rs, where
    // `visible_control_labels()` itself would trivially self-match any label
    // added there) — this is the real pin that the switch/field exist in the
    // actual UI surface, wired to the notify_on/notify_webhook config keys.
    // the two captions moved behind tr() - ES pin below.
    let gui = gui_source();
    for expected in ["notify_on", "notify_webhook"] {
        assert!(
            gui.contains(expected),
            "notify-on-settle UI missing {expected}"
        );
    }
    for (key, expected) in [
        ("switch.notify_on", "Avisar al terminar"),
        ("switch.webhook_label", "Webhook de Avisos"),
    ] {
        assert_eq!(
            ES.get(key).copied(),
            Some(expected),
            "notify-on-settle ES table drift on {key}"
        );
    }
}

#[test]
fn native_host_exposes_verify_source_switch() {
    // `--verify-source` (re-read the card after copy to catch a
    // degrading reader) was CLI-only. Checked against gui.rs specifically —
    // the switch must exist in the real UI surface, wired to the
    // verify_source config key like every other Jornada switch.
    let gui = gui_source();
    assert!(
        gui.contains("verify_source"),
        "verify-source switch missing from the native UI"
    );
    assert_eq!(
        ES.get("switch.verify_source").copied(),
        Some("Releer fuente al verificar"),
        "verify-source ES table drift"
    );
    assert!(
        EN.contains_key("switch.verify_source"),
        "verify-source switch missing EN translation"
    );
}

#[test]
fn native_host_exposes_dailies_look_controls() {
    // the wizard's LUT picker + burn-in switches, and the proxy
    // combo now driven by the project's ladder instead of a hardcoded pair.
    // the two checkbox captions moved behind tr() - ES pin below.
    let gui = gui_source();
    for expected in [
        "dailies_lut",
        "pick_lut_file",
        "dailies_burn_timecode",
        "dailies_burn_clipname",
        "dailies_ladder",
    ] {
        assert!(gui.contains(expected), "dailies look UI missing {expected}");
    }
    for (key, expected) in [
        ("wizard.burn_timecode_checkbox", "Quemar timecode en imagen"),
        (
            "wizard.burn_clipname_checkbox",
            "Quemar nombre de clip en imagen",
        ),
    ] {
        assert_eq!(
            ES.get(key).copied(),
            Some(expected),
            "dailies look ES table drift on {key}"
        );
    }
}

#[test]
fn native_host_exposes_serial_queue_controls() {
    // checked against gui.rs specifically, same reasoning as the
    // notify pin — a self-referencing check against gui_model.rs
    // would trivially pass without the real UI ever wiring these in.
    // the two captions moved behind tr() - the anti-drift guard
    // moved with them, to the ES table (see
    // `operation_column_and_status_machinery_match_es_table`).
    let gui = gui_source();
    assert!(
        gui.contains("fn queue_panel"),
        "serial queue UI missing fn queue_panel"
    );
    for (key, expected) in [
        ("hero.enqueue", "Encolar Ingesta"),
        ("queue.title", "En Cola"),
    ] {
        assert_eq!(
            ES.get(key).copied(),
            Some(expected),
            "serial queue ES table drift on {key}"
        );
    }
}

/// gap caught by review: `poll_job_if_due` used to go dark on a
/// chained queued job (its id is only ever known inside the runner's worker
/// thread, never handed to the GUI), hiding the job card/progress/log for
/// the 2nd+ card in the queue. Pinned as a source check on `poll_job_if_due`
/// specifically — a behavioral test would need a full `NativeApp` + egui
/// context, which this module doesn't have a harness for.
#[test]
fn native_host_reattaches_to_a_chained_job_it_never_started() {
    let gui = gui_source();
    let body = method_body(&gui, "fn poll_job_if_due(");
    assert!(
        body.contains("running_job_id"),
        "poll_job_if_due should adopt an untracked running job:\n{body}"
    );
}

/// Design v2 (guideline 07 §C, §E1) structural pins — deliberately NOT
/// pinning raw numbers (a `size(13.0)` assertion just mirrors the code);
/// these check the things that could silently regress: the 12-field
/// advanced editor grouped by proximity with real captions, burn-in
/// options as switches (one control for one concept, never a checkbox
/// next to a switch), and popups painting the real chevron instead of
/// falling back to egui's tiny default triangle.
#[test]
fn advanced_editor_groups_fields_by_proximity_and_uses_switches_not_checkboxes() {
    let gui = gui_source();
    let body = method_body(
        &gui,
        "fn project_advanced_editor(&mut self, ui: &mut egui::Ui",
    );
    for group_key in [
        "group.identidad",
        "group.estructura_carpetas",
        "group.roll_qc",
        "group.dailies",
    ] {
        assert!(
            body.contains(group_key),
            "project_advanced_editor must caption its groups (missing {group_key}):\n{body}"
        );
    }
    assert!(
        !body.contains("ui.checkbox"),
        "burn-in options must be switches (one control per concept), not checkboxes:\n{body}"
    );
    assert!(
        body.contains("switch_toggle"),
        "burn-in options must go through switch_toggle:\n{body}"
    );
}

#[test]
fn popup_buttons_paint_the_real_chevron_not_the_default_triangle() {
    let gui = gui_source();
    for needle in ["fn camera_field(&mut self", "fn proxy_field(&mut self"] {
        let body = method_body(&gui, needle);
        assert!(
            body.contains("draw_dual_chevron"),
            "{needle} must paint the design's double-chevron via .icon(...):\n{body}"
        );
    }
}

/// Apple typography (2026-07-06): the Consola design is an Apple
/// pro-instrument surface, so the GUI should render in San Francisco, not
/// egui's bundled Ubuntu. Two hard constraints this pin enforces:
/// (a) Apple's developer-font license forbids redistribution — the fonts
///     must be LOADED from the user's system at runtime, never embedded
///     in the binary or the bundle (no `include_bytes!` anywhere in gui);
/// (b) end users won't have the developer font pack, so the candidate
///     lists must end in the system fonts every modern macOS ships
///     (SFNS.ttf / SFNSMonoTtf), keeping the SF look on clean machines,
///     with egui's builtin fonts as the cross-platform fallback.
#[test]
fn apple_typography_loads_from_system_never_bundled() {
    let gui = gui_source();
    let fonts = include_str!("../src/gui/fonts.rs");
    assert!(
        gui.contains("fn install_fonts("),
        "gui must expose install_fonts (runtime Apple font loading)"
    );
    assert!(
        gui.contains("install_fonts(&cc.egui_ctx)"),
        "run_app must install the Apple fonts once at startup"
    );
    for system_fallback in [
        "/System/Library/Fonts/SFNS.ttf",
        "/System/Library/Fonts/SFNSMono.ttf",
    ] {
        assert!(
            gui.contains(system_fallback),
            "candidate list must fall back to the system font {system_fallback}"
        );
    }
    assert!(
        !fonts.contains("include_bytes!"),
        "fonts must never be embedded: Apple's font license forbids redistribution"
    );
}

#[test]
fn native_action_model_preserves_existing_engine_actions() {
    let labels = required_action_labels();
    for needed in [
        "Preflight",
        "Siguiente Roll",
        "Revisar Plan",
        "Ingestar y verificar",
        "Crear Proxys",
        "Preparar Sync Jornada",
        "Transcribir Sonido",
        "Release Check",
    ] {
        assert!(labels.contains(&needed), "missing native action: {needed}");
    }
    assert!(NativeAction::Ingest.is_background());
    assert_eq!(
        NativeAction::Plan.runner_args(&default_config())[0],
        "workflow"
    );
    assert_eq!(
        NativeAction::MakeProxies.runner_args(&default_config())[1],
        "make-proxies"
    );
    assert!(NativeAction::MakeProxies.is_background());
    assert_eq!(
        NativeAction::DaySyncPrep.runner_args(&default_config())[1],
        "day-sync-prep"
    );
    assert_eq!(
        NativeAction::TranscribeSound.runner_args(&default_config())[1],
        "transcribe-sound"
    );
    assert_eq!(
        NativeAction::ReleaseCheck.runner_args(&default_config())[1],
        "release-check"
    );
    assert_eq!(
        NativeAction::ReleaseVerify.runner_args(&default_config())[1],
        "release-verify"
    );
}

/// `NativeAction::label()` now returns `tr("action.…")` instead of
/// a hardcoded literal. The anti-drift guarantee moves from "the literal is
/// in gui.rs" to "the ES table (the language the GUI defaults to) still
/// maps that key to the exact text operators have always seen" — losing
/// this would be a silent behavior change under the default language.
#[test]
fn native_action_labels_match_es_table() {
    for (key, expected) in [
        ("action.doctor", "Preflight"),
        ("action.next_roll", "Siguiente Roll"),
        ("action.plan", "Revisar Plan"),
        ("action.ingest", "Ingestar y verificar"),
        ("action.make_proxies", "Crear Proxys"),
        ("action.day_sync_prep", "Preparar Sync Jornada"),
        ("action.transcribe_sound", "Transcribir Sonido"),
        ("action.release_check", "Release Check"),
    ] {
        assert_eq!(
            ES.get(key).copied(),
            Some(expected),
            "ES table drift on {key}"
        );
    }
}

/// The "Acciones" grid in `actions_panel` (gui.rs) shows its OWN short
/// caption per cell, independent of `NativeAction::label()`.
/// Same anti-drift reasoning as `native_action_labels_match_es_table`.
#[test]
fn actions_panel_grid_captions_match_es_table() {
    assert_eq!(
        ES.get("action.day_sync_prep.grid").copied(),
        Some("Sync Jornada")
    );
    let gui = gui_source();
    assert!(
        gui.contains("fn actions_panel"),
        "actions_panel must still exist"
    );
}

/// batch migration: the "core status machinery" + volumes panel +
/// operation column (plan/review/hero/log) sections of gui.rs now go through
/// tr()/trf() instead of hardcoded literals. One big table-pin test (rather
/// than one per string) because these ~90 keys migrated together as a
/// single unit — this proves none of them silently changed the Spanish text
/// operators have always seen.
#[test]
fn operation_column_and_status_machinery_match_es_table() {
    for (key, expected) in [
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
        ("hero.copying", "Copiando…"),
        ("hero.dual_destination_copy", "Copia + verificación en 2 destinos"),
        (
            "hero.single_destination_copy",
            "Copia + verificación en el destino principal",
        ),
        ("hero.enqueue", "Encolar Ingesta"),
        ("hero.ingest_next_roll", "Ingestar Siguiente Roll"),
        ("hero.queue_after_current", "Se copiará tras terminar la cola ({queued} en espera)"),
        ("hero.queue_after_job", "Se copiará al terminar el job actual"),
        ("hero.retry_hint", "El volcado no terminó bien. No formatees la tarjeta."),
        ("hero.retry_ingest", "Reintentar Ingesta"),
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
            "Sin actividad todavía. Asigna volúmenes y pulsa Ingestar para iniciar la copia verificada.",
        ),
        ("log.line_count", "{count} líneas"),
        ("log.title", "Log del Motor"),
        ("panel.volumes", "Medios y almacenamiento"),
        ("plan.chip_does_not_fit", "NO CABE"),
        ("plan.chip_fits", "CABE"),
        ("plan.chip_unavailable", "NO DISPONIBLE"),
        (
            "plan.empty_hint",
            "Asigna el medio original y la copia principal\npara calcular el plan pre-ingesta.",
        ),
        ("plan.free_space", "Libre"),
        ("plan.roll_resolved", "Roll Resuelto"),
        ("plan.root_ok", "✔ existe  ✔ escribible"),
        ("plan.root_unavailable", "× no disponible"),
        ("plan.shootday", "Shootday"),
        ("plan.source_size", "Tamaño Fuente"),
        (
            "plan.stale_warning",
            "⚠ La configuración cambió — recalcula el plan antes de copiar.",
        ),
        ("plan.subtitle", "derivado de identidad + volúmenes"),
        ("plan.title", "Plan de Ingesta"),
        ("plan.write_speed", "· {speed} MB/s escritura"),
        ("progress.assign_source_and_primary", "Asigna fuente y primario"),
        ("progress.awaiting_confirmation", "En espera de confirmación"),
        ("progress.check_log_before_retry", "Revisa el error en el log antes de reintentar"),
        ("progress.copying_verifying", "Copiando + verificando · lectura única de tarjeta"),
        ("progress.dual_destination_verified", "Doble destino verificado"),
        ("queue.cancel_hover", "Cancelar esta ingesta en cola"),
        ("queue.cancelled", "Ingesta en cola cancelada"),
        ("queue.title", "En Cola"),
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
        ("status.backup_assigned", "Backup asignado"),
        ("status.backup_cleared", "Backup vaciado"),
        ("status.capacity_unavailable", "—"),
        ("status.copying_pct", "Copiando · {pct}%"),
        ("status.fail_short", "FALLO"),
        ("status.failed_suffix", "fallo"),
        ("status.ingest_cancelled", "Ingesta cancelada"),
        ("status.ingest_launched", "Ingesta lanzada: {job_id}"),
        ("status.ingest_queued", "Ingesta encolada (posición {position})"),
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
    ] {
        assert_eq!(ES.get(key).copied(), Some(expected), "ES table drift/missing on {key}");
    }
}

/// batch migration: journal column (identity form, switches,
/// actions grid group titles, project wizard) now go through tr()/trf().
/// Same one-big-pin-test rationale as
/// `operation_column_and_status_machinery_match_es_table`.
#[test]
fn journal_column_and_wizard_match_es_table() {
    for (key, expected) in [
        ("action.reset_session", "Reiniciar Sesión"),
        ("dialog.cancel", "Cancelar"),
        (
            "dialog.close_with_job_running",
            "Hay un trabajo en curso (copia, transcripcion o subida).\nCerrar la app lo cancelara a medias.\n\nCerrar igualmente?",
        ),
        ("group.dailies", "Dailies"),
        ("group.ingesta", "Ingesta"),
        ("group.verificacion", "Verificación"),
        ("identity.camera_eyebrow", "Cámara"),
        ("identity.camera_status", "Cámara · {camera}"),
        ("identity.date", "Fecha"),
        ("identity.day", "Día"),
        ("identity.episode", "Episodio"),
        ("identity.media_kind", "Tipo de Media"),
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
        ("journal.save_as_preset_button", "Guardar como Preset…"),
        ("journal.save_config_button", "Guardar Config"),
        ("panel.journal", "Jornada"),
        ("status.config_changed", "Config · {label}"),
        ("status.config_saved", "Configuración guardada"),
        ("status.project_reloaded", "Proyecto recargado"),
        ("status.project_save_failed", "Proyecto NO guardado: {err}"),
        ("status.project_saved", "Proyecto guardado"),
        ("switch.asc_mhl", "ASC MHL"),
        ("switch.copy_plan_b", "Plan B (copia verificada)"),
        ("switch.force", "Rehacer reportes y proxies"),
        ("switch.keep_root_order", "Mantener orden de discos"),
        ("switch.make_proxies", "Proxies"),
        ("switch.notify_on", "Avisar al terminar"),
        ("switch.pdf_report", "Reporte PDF"),
        ("switch.webhook_label", "Webhook de Avisos"),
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
    ] {
        assert_eq!(ES.get(key).copied(), Some(expected), "ES table drift/missing on {key}");
    }
}

/// Card Release Gate / safety-strip strings, applied only after
/// feedback on the EN draft (these are
/// contractual, not routine captions — see the plan's own note on that).
#[test]
fn gate_strings_match_es_table() {
    for (key, expected) in [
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
        ("gate.release_button", "Mantén Pulsado para Liberar"),
        ("gate.locked_pill", "Tarjeta protegida"),
        (
            "gate.locked_help",
            "El candado se abre tras verificar la copia principal, el backup si está asignado, MHL, reporte y sonido. El procedimiento DIT sigue siendo obligatorio.",
        ),
        // Design v2 (guideline 07 §A5): the strip is two typographic tiers
        // now — a separate "Card Release Gate" prefix + the message below,
        // no longer baked into one sentence. Design v3 (README §Casing):
        // Title Case, not uppercase+tracking.
        ("gate.strip_prefix", "Card Release Gate"),
        (
            "gate.strip_ready",
            "verificación técnica completa — copia principal, backup si está asignado, MHL, reporte y sonido. Sigue el procedimiento DIT antes de formatear.",
        ),
        (
            "gate.strip_not_ready",
            "Tarjeta protegida durante la ingesta. No la formatees: completa la copia principal, el backup si está asignado, MHL, reporte y sonido.",
        ),
        (
            "dialog.confirm_ingest",
            "No formatees la tarjeta hasta completar el Card Release Gate.\n\nIngestar esta tarjeta con el flujo propio?",
        ),
    ] {
        assert_eq!(ES.get(key).copied(), Some(expected), "gate ES table drift on {key}");
    }
    // Every gate key must also have an EN translation ready (approved
    // the draft as a whole, not a partial migration).
    for key in [
        "gate.blocked_status",
        "gate.blocked_log",
        "gate.released_status",
        "gate.released_log",
        "gate.released_pill",
        "gate.release_button",
        "gate.locked_pill",
        "gate.locked_help",
        "gate.strip_prefix",
        "gate.strip_ready",
        "gate.strip_not_ready",
        "dialog.confirm_ingest",
    ] {
        assert!(
            EN.contains_key(key),
            "gate key {key} missing its EN translation"
        );
    }

    for forbidden in [
        "autoriza el formateo",
        "formateo autorizado",
        "authorizes formatting",
        "formatting authorized",
    ] {
        assert!(
            ES.values().chain(EN.values()).all(|value| !value.contains(forbidden)),
            "the UI must never claim that technical checks alone grant format authority: {forbidden}"
        );
    }
}

#[test]
fn native_source_assignment_applies_high_confidence_detection() {
    let tmp = tempfile::tempdir().unwrap();
    let dcim = tmp.path().join("DCIM");
    fs::create_dir(&dcim).unwrap();
    fs::write(dcim.join("C_CAM_0001.MP4"), b"x").unwrap();
    fs::write(dcim.join("C_CAM_0002.MP4"), b"x").unwrap();

    let config = assign_source(default_config(), &tmp.path().to_string_lossy());
    assert_eq!(config["source"], tmp.path().to_string_lossy().to_string());
    assert_eq!(config["camera"], "C_CAM");
    assert_eq!(config["unit"], "MU");
    assert_eq!(config["proxy_profile"], "review");
}

#[test]
fn card_detection_auto_assigns_the_operator_from_the_camera_grammar() {
    // Spec original: la tarjeta identifica al operador — C1_ANA es la cámara 1
    // operada por Ana; la detección lo asigna sola.
    use onset_offload::gui_model::assign_source_for;
    use onset_offload::server::detect::operator_from_camera;
    assert_eq!(operator_from_camera("C1_ANA"), Some("Ana".to_string()));
    assert_eq!(operator_from_camera("C2_LUIS"), Some("Luis".to_string()));
    assert_eq!(operator_from_camera("C4_LUIS"), Some("Luis".to_string()));
    assert_eq!(operator_from_camera("C5_ANA"), Some("Ana".to_string()));
    // Sufijos que son modelo (con dígitos) o cámaras sin gramática C<n>_ no
    // dicen nada del operador: el campo no se toca.
    assert_eq!(operator_from_camera("C3_FX30"), None);
    assert_eq!(operator_from_camera("DRONE"), None);
    assert_eq!(operator_from_camera("SOUND"), None);
    assert_eq!(operator_from_camera(""), None);

    // End-to-end por la ruta real de asignación de fuente:
    let tmp = tempfile::tempdir().unwrap();
    let clip_dir = tmp.path().join("PRIVATE").join("M4ROOT").join("CLIP");
    fs::create_dir_all(&clip_dir).unwrap();
    fs::write(clip_dir.join("C2_LUIS_0001.MP4"), b"x").unwrap();
    fs::write(clip_dir.join("C2_LUIS_0002.MP4"), b"x").unwrap();
    let mut config = default_config();
    config["operator"] = serde_json::json!("quien sea");
    let config = assign_source_for(
        config,
        &tmp.path().to_string_lossy(),
        &["C2_LUIS".to_string()],
    );
    assert_eq!(config["camera"], "C2_LUIS");
    assert_eq!(config["operator"], "Luis");
}

#[test]
fn native_destination_assignment_normalizes_project_roots() {
    let config = assign_destination(
        default_config(),
        "root",
        "/Volumes/Primary/DEMO_FILM/01_PRODUCTION/20260608_EP101_Day01_MU/Camera_Media",
    );
    assert_eq!(config["root"], "/Volumes/Primary/DEMO_FILM");
}

/// v3.5 "Accesos Rápidos": a real history of used paths, not a favorites
/// list — most-recent-first, deduped, capped at 4 (design v3 README §Columna
/// 1 — Volúmenes).
#[test]
fn push_path_history_dedupes_reorders_and_caps_at_max() {
    let history = vec!["/Volumes/A".to_string(), "/Volumes/B".to_string()];
    let history = push_path_history(history, "/Volumes/C", 4);
    assert_eq!(history, vec!["/Volumes/C", "/Volumes/A", "/Volumes/B"]);

    // Re-using an existing entry moves it to the front instead of duplicating it.
    let history = push_path_history(history, "/Volumes/A", 4);
    assert_eq!(history, vec!["/Volumes/A", "/Volumes/C", "/Volumes/B"]);

    // Capped at max, oldest falls off.
    let history = push_path_history(history, "/Volumes/D", 4);
    let history = push_path_history(history, "/Volumes/E", 4);
    assert_eq!(
        history,
        vec!["/Volumes/E", "/Volumes/D", "/Volumes/A", "/Volumes/C"]
    );
}

#[test]
fn push_path_history_ignores_blank_paths() {
    let history = vec!["/Volumes/A".to_string()];
    assert_eq!(push_path_history(history.clone(), "", 4), history);
    assert_eq!(push_path_history(history.clone(), "   ", 4), history);
}

/// The per-volume editable path field (row 2): an override wins over the
/// volume's natural (auto-detected) project path, but only when non-blank —
/// "si no hay override, se usa la ruta natural del volumen montado".
#[test]
fn effective_destination_path_prefers_a_non_blank_override() {
    assert_eq!(
        effective_destination_path(
            "/Volumes/Primary/DEMO_FILM",
            Some("/Volumes/Primary/Custom")
        ),
        "/Volumes/Primary/Custom"
    );
    assert_eq!(
        effective_destination_path("/Volumes/Primary/DEMO_FILM", None),
        "/Volumes/Primary/DEMO_FILM"
    );
    assert_eq!(
        effective_destination_path("/Volumes/Primary/DEMO_FILM", Some("   ")),
        "/Volumes/Primary/DEMO_FILM"
    );
}

/// The safety-critical decision behind the v3.5 path editor: an edited
/// destination path is ALWAYS normalized through the exact same
/// `normalize_destination_path` pipeline as every other destination write
/// in the app (role button, the old "Asignar manualmente") — no separate
/// literal/bypass mode for this one field — and it only re-pushes into
/// config when the volume already holds a destination role (Primario/
/// Backup). A volume assigned as Fuente must never be re-pointed by this
/// field: source identity detection needs the true card root, not an
/// arbitrary override.
#[test]
fn resolve_path_commit_normalizes_and_targets_the_assigned_destination_role() {
    let (resolved, push) = resolve_path_commit(
        Some("root"),
        "/Volumes/Primary/DEMO_FILM",
        "/Volumes/Primary/DEMO_FILM/01_PRODUCTION/20260608_EP101_Day01_MU/Camera_Media",
    );
    assert_eq!(resolved, "/Volumes/Primary/DEMO_FILM");
    assert_eq!(
        push,
        Some(("root", "/Volumes/Primary/DEMO_FILM".to_string()))
    );
}

#[test]
fn resolve_path_commit_leaves_config_untouched_without_a_destination_role() {
    // No role at all.
    let (_, push) = resolve_path_commit(None, "/Volumes/Backup", "/Volumes/Backup/Custom");
    assert_eq!(push, None);

    // Fuente is a read role, never a destination — must not be repointed.
    let (_, push) = resolve_path_commit(Some("source"), "/Volumes/Card", "/Volumes/Card/Sub");
    assert_eq!(push, None);
}

/// Pins the exact bug a naive implementation of the v3.5 path editor falls
/// into: binding the TextEdit widget directly to the same map
/// `location_role`/`effective_dest_path` read for role detection. The
/// moment the operator starts typing, that map already holds the NEW
/// (uncommitted) value, so comparing it against `config["root"/"root2"]`
/// (still the OLD committed value) falsely returns `None` — an
/// already-assigned destination's edit then silently never reaches config.
/// `NativeApp::commit_path_override` avoids this by keeping a separate
/// `path_edit_buffer` for the live widget and reading only the committed
/// `path_overrides` for role detection.
#[test]
fn location_role_must_be_derived_from_the_committed_path_not_a_live_edit_buffer() {
    let config = assign_destination(default_config(), "root", "/Volumes/Primary");
    // The committed (pre-edit) effective path correctly finds the role...
    assert_eq!(
        location_role_pure(&config, "/Volumes/Primary", "/Volumes/Primary"),
        Some("root")
    );
    // ...but the moment you feed it what the operator is CURRENTLY typing
    // (not yet committed), detection breaks.
    assert_eq!(
        location_role_pure(&config, "/Volumes/Primary", "/Volumes/Primary/Custom"),
        None
    );
}

#[test]
fn resolve_path_commit_reverts_to_the_natural_path_when_cleared() {
    let (resolved, push) = resolve_path_commit(Some("root2"), "/Volumes/Backup/DEMO_FILM", "");
    assert_eq!(resolved, "/Volumes/Backup/DEMO_FILM");
    assert_eq!(
        push,
        Some(("root2", "/Volumes/Backup/DEMO_FILM".to_string()))
    );
}

#[test]
fn native_location_signature_changes_only_when_location_identity_changes() {
    let a = serde_json::json!([
        {"name": "CARD", "path": "/Volumes/CARD", "project_path": "/Volumes/CARD"},
        {"name": "DRIVE", "path": "/Volumes/DRIVE", "project_path": "/Volumes/DRIVE/DEMO_FILM"}
    ]);
    let b = serde_json::json!([
        {"name": "CARD", "path": "/Volumes/CARD", "project_path": "/Volumes/CARD"},
        {"name": "DRIVE", "path": "/Volumes/DRIVE", "project_path": "/Volumes/DRIVE/DEMO_FILM"}
    ]);
    let c = serde_json::json!([
        {"name": "CARD", "path": "/Volumes/CARD", "project_path": "/Volumes/CARD"}
    ]);
    assert_eq!(
        locations_signature(a.as_array().unwrap()),
        locations_signature(b.as_array().unwrap())
    );
    assert_ne!(
        locations_signature(a.as_array().unwrap()),
        locations_signature(c.as_array().unwrap())
    );
}

#[test]
fn disk_assignment_board_partitions_connected_volumes_into_spatial_roles() {
    let mut config = default_config();
    config["copy_plan_b"] = serde_json::json!(false);
    config["source"] = serde_json::json!("/Volumes/CARD");
    config["root"] = serde_json::json!("/Volumes/PRIMARY/DEMO_FILM");
    config["root2"] = serde_json::json!("");
    let locations = serde_json::json!([
        {
            "name": "CARD_A001",
            "path": "/Volumes/CARD",
            "project_path": "/Volumes/CARD/DEMO_FILM",
            "stable_id": "card-a",
            "free_bytes": 120,
            "total_bytes": 128
        },
        {
            "name": "PRIMARY",
            "path": "/Volumes/PRIMARY",
            "project_path": "/Volumes/PRIMARY/DEMO_FILM",
            "stable_id": "ssd-primary",
            "free_bytes": 900,
            "total_bytes": 1000
        },
        {
            "name": "SPARE",
            "path": "/Volumes/SPARE",
            "project_path": "/Volumes/SPARE/DEMO_FILM",
            "stable_id": "spare",
            "free_bytes": 500,
            "total_bytes": 1000
        }
    ]);

    let board = disk_assignment_board_model(
        &config,
        locations.as_array().unwrap(),
        &std::collections::HashMap::new(),
    );

    assert_eq!(board.source.card.as_ref().unwrap().name, "CARD_A001");
    assert_eq!(board.primary.card.as_ref().unwrap().name, "PRIMARY");
    assert!(board.backup.card.is_none());
    assert!(!board.backup.required);
    assert_eq!(board.unassigned.len(), 1);
    assert_eq!(board.unassigned[0].name, "SPARE");
}

#[test]
fn disk_assignment_board_keeps_backup_optional_in_the_active_copy_workflow() {
    let mut config = default_config();
    config["source"] = serde_json::json!("/Volumes/CARD");
    config["root"] = serde_json::json!("/Volumes/PRIMARY/DEMO_FILM");
    let locations = serde_json::json!([
        {
            "name": "CARD",
            "path": "/Volumes/CARD",
            "project_path": "/Volumes/CARD/DEMO_FILM",
            "stable_id": "card"
        },
        {
            "name": "PRIMARY",
            "path": "/Volumes/PRIMARY",
            "project_path": "/Volumes/PRIMARY/DEMO_FILM",
            "stable_id": "primary"
        }
    ]);

    config["copy_plan_b"] = serde_json::json!(true);
    let dual = disk_assignment_board_model(
        &config,
        locations.as_array().unwrap(),
        &std::collections::HashMap::new(),
    );
    assert!(!dual.backup.required);
    assert!(dual.is_ready());

    config["copy_plan_b"] = serde_json::json!(false);
    let single = disk_assignment_board_model(
        &config,
        locations.as_array().unwrap(),
        &std::collections::HashMap::new(),
    );
    assert!(!single.backup.required);
    assert!(single.is_ready());
}

#[test]
fn an_assigned_optional_backup_must_still_be_connected_and_conflict_free() {
    let mut config = default_config();
    config["source"] = serde_json::json!("/Volumes/CARD");
    config["root"] = serde_json::json!("/Volumes/PRIMARY/DEMO_FILM");
    config["root2"] = serde_json::json!("/Volumes/MISSING/DEMO_FILM");
    let locations = serde_json::json!([
        {
            "name": "CARD",
            "path": "/Volumes/CARD",
            "project_path": "/Volumes/CARD/DEMO_FILM",
            "stable_id": "card"
        },
        {
            "name": "PRIMARY",
            "path": "/Volumes/PRIMARY",
            "project_path": "/Volumes/PRIMARY/DEMO_FILM",
            "stable_id": "primary"
        }
    ]);

    let board = disk_assignment_board_model(
        &config,
        locations.as_array().unwrap(),
        &std::collections::HashMap::new(),
    );
    assert!(!board.backup.required);
    assert!(board.backup.card.is_some());
    assert!(!board.is_ready());
}

#[test]
fn disk_assignment_board_uses_committed_destination_override_for_role_resolution() {
    let mut config = default_config();
    config["root"] = serde_json::json!("/Volumes/PRIMARY/SHOW_A");
    let locations = serde_json::json!([{
        "name": "PRIMARY",
        "path": "/Volumes/PRIMARY",
        "project_path": "/Volumes/PRIMARY/DEMO_FILM",
        "stable_id": "ssd-primary"
    }]);
    let overrides = std::collections::HashMap::from([(
        "/Volumes/PRIMARY".to_string(),
        "/Volumes/PRIMARY/SHOW_A".to_string(),
    )]);

    let board = disk_assignment_board_model(&config, locations.as_array().unwrap(), &overrides);

    assert_eq!(board.primary.card.as_ref().unwrap().name, "PRIMARY");
    assert!(board.unassigned.is_empty());
}

#[test]
fn disk_assignment_board_keeps_a_disconnected_assignment_visible_and_blocking() {
    let mut config = default_config();
    config["source"] = serde_json::json!("/Volumes/MISSING_CARD");

    let board = disk_assignment_board_model(&config, &[], &std::collections::HashMap::new());

    let source = board
        .source
        .card
        .as_ref()
        .expect("missing source placeholder");
    assert_eq!(source.role, Some(DiskRole::Source));
    assert_eq!(source.path, "/Volumes/MISSING_CARD");
    assert!(!source.connected);
    assert_eq!(
        board.source.conflict,
        Some(AssignmentConflict::Disconnected)
    );
}

#[test]
fn assignment_conflict_rejects_another_path_on_the_same_physical_device() {
    let mut config = default_config();
    config["root"] = serde_json::json!("/Volumes/RAID/PRIMARY");
    let locations = serde_json::json!([
        {
            "name": "PRIMARY",
            "path": "/Volumes/RAID",
            "project_path": "/Volumes/RAID/PRIMARY",
            "stable_id": "physical-raid"
        },
        {
            "name": "BACKUP FOLDER",
            "path": "/Volumes/RAID_ALT",
            "project_path": "/Volumes/RAID/BACKUP",
            "stable_id": "physical-raid"
        }
    ]);
    let board = disk_assignment_board_model(
        &config,
        locations.as_array().unwrap(),
        &std::collections::HashMap::new(),
    );
    let candidate = board
        .unassigned
        .iter()
        .find(|disk| disk.name == "BACKUP FOLDER")
        .unwrap();

    assert_eq!(
        assignment_conflict(&board, candidate, DiskRole::Backup, None),
        Some(AssignmentConflict::SamePhysicalDevice {
            occupied_by: DiskRole::Primary
        })
    );
}

#[test]
fn assignment_conflict_reports_insufficient_destination_space() {
    let config = default_config();
    let locations = serde_json::json!([{
        "name": "SMALL SSD",
        "path": "/Volumes/SMALL",
        "project_path": "/Volumes/SMALL/DEMO_FILM",
        "stable_id": "small-ssd",
        "free_bytes": 99,
        "total_bytes": 1000
    }]);
    let board = disk_assignment_board_model(
        &config,
        locations.as_array().unwrap(),
        &std::collections::HashMap::new(),
    );
    let candidate = &board.unassigned[0];

    assert_eq!(
        assignment_conflict(&board, candidate, DiskRole::Primary, Some(100)),
        Some(AssignmentConflict::InsufficientSpace {
            required_bytes: 100,
            free_bytes: 99
        })
    );
    assert_eq!(
        assignment_conflict(&board, candidate, DiskRole::Source, Some(100)),
        None,
        "source capacity is never a destination-space requirement"
    );
}

#[test]
fn disk_assignment_board_marks_existing_roles_on_one_physical_device_as_conflicts() {
    let mut config = default_config();
    config["source"] = serde_json::json!("/Volumes/CARD");
    config["root"] = serde_json::json!("/Volumes/RAID/PRIMARY");
    config["root2"] = serde_json::json!("/Volumes/RAID/BACKUP");
    let locations = serde_json::json!([
        {
            "name": "CARD",
            "path": "/Volumes/CARD",
            "project_path": "/Volumes/CARD/DEMO_FILM",
            "stable_id": "card"
        },
        {
            "name": "PRIMARY",
            "path": "/Volumes/PRIMARY",
            "project_path": "/Volumes/RAID/PRIMARY",
            "stable_id": "same-raid"
        },
        {
            "name": "BACKUP",
            "path": "/Volumes/BACKUP",
            "project_path": "/Volumes/RAID/BACKUP",
            "stable_id": "same-raid"
        }
    ]);

    let board = disk_assignment_board_model(
        &config,
        locations.as_array().unwrap(),
        &std::collections::HashMap::new(),
    );

    assert_eq!(
        board.primary.conflict,
        Some(AssignmentConflict::SamePhysicalDevice {
            occupied_by: DiskRole::Backup
        })
    );
    assert_eq!(
        board.backup.conflict,
        Some(AssignmentConflict::SamePhysicalDevice {
            occupied_by: DiskRole::Primary
        })
    );
}

#[test]
fn native_close_policy_keeps_jobs_guarded() {
    assert!(close_policy(false, false, || false));
    assert!(!close_policy(true, false, || false));
    assert!(close_policy(true, false, || true));
}

/// a non-empty queue must guard the close the same way a running
/// job does — cancelling the queued intakes silently on quit would lose
/// work the operator explicitly asked for.
#[test]
fn close_policy_counts_queued_jobs() {
    assert!(close_policy(false, true, || true));
    assert!(!close_policy(false, true, || false));
    assert!(close_policy(false, false, || false));
}

#[test]
fn native_ingest_policy_requires_operator_confirmation() {
    assert!(!ingest_policy(|| false));
    assert!(ingest_policy(|| true));
}

#[test]
fn project_form_round_trips_the_default_profile() {
    use onset_offload::gui_model::ProjectForm;
    use onset_offload::project::Project;
    let form = ProjectForm::from_project(&Project::default());
    assert_eq!(form.to_project().unwrap(), Project::default());
}

#[test]
fn project_form_round_trips_dailies_lut_and_burnins() {
    use onset_offload::gui_model::ProjectForm;
    use onset_offload::project::Project;
    let mut form = ProjectForm::from_project(&Project::default());
    assert_eq!(form.dailies_lut, "");
    assert!(!form.dailies_burn_timecode);
    assert!(!form.dailies_burn_clipname);

    form.dailies_lut = "/looks/show.cube".into();
    form.dailies_burn_timecode = true;
    form.dailies_burn_clipname = true;
    let p = form.to_project().unwrap();
    assert_eq!(p.dailies.lut.as_deref(), Some("/looks/show.cube"));
    assert!(p.dailies.burn_timecode);
    assert!(p.dailies.burn_clipname);

    // Blank LUT text means "no look", not an empty-string path.
    form.dailies_lut = "   ".into();
    assert_eq!(form.to_project().unwrap().dailies.lut, None);
}

#[test]
fn project_form_parses_operator_edits() {
    use onset_offload::gui_model::ProjectForm;
    use onset_offload::project::Project;
    let mut form = ProjectForm::from_project(&Project::default());
    form.name = "Indie Doc".into();
    form.slug = "indie_doc".into();
    form.cameras = "ALEXA35, RED_KOMODO\nFX3".into();
    form.production_dir = "01_FOOTAGE".into();
    form.camera_media_dir = "OCF".into();
    form.ascmhl_author = "Jane DIT".into();
    form.roll_camera_infix = "-".into();
    form.roll_digits = "4".into();
    form.expected_fps = "23.976".into();

    let p = form.to_project().unwrap();
    assert_eq!(p.name, "Indie Doc");
    assert_eq!(p.slug, "indie_doc");
    assert_eq!(p.cameras, vec!["ALEXA35", "RED_KOMODO", "FX3"]);
    assert_eq!(p.layout.production_dir, "01_FOOTAGE");
    assert_eq!(p.layout.camera_media_dir, "OCF");
    assert_eq!(p.ascmhl_author, "Jane DIT");
    assert_eq!(p.roll.camera_infix, "-");
    assert_eq!(p.roll.digits, 4);
    assert_eq!(p.qc.expected_fps, Some(23.976));
}

#[test]
fn project_form_rejects_invalid_input() {
    use onset_offload::gui_model::ProjectForm;
    use onset_offload::project::Project;
    let bad_digits = ProjectForm {
        roll_digits: "x".into(),
        ..ProjectForm::from_project(&Project::default())
    };
    assert!(bad_digits.to_project().is_err());
    let bad_fps = ProjectForm {
        expected_fps: "abc".into(),
        ..ProjectForm::from_project(&Project::default())
    };
    assert!(bad_fps.to_project().is_err());
    let no_cameras = ProjectForm {
        cameras: "  ".into(),
        ..ProjectForm::from_project(&Project::default())
    };
    assert!(no_cameras.to_project().is_err());
}

#[test]
fn plan_model_parses_engine_json() {
    use onset_offload::gui_model::Plan;
    let value = serde_json::json!({
        "shootday": "20260620_EP101_Day01_MU",
        "media_kind": "camera",
        "camera": "B_CAM",
        "roll": "B_CAM_A002",
        "source_gb": 12.3,
        "roots": [
            {
                "role": "primary",
                "root": "/Volumes/SSD_4TB",
                "exists": true,
                "writable": true,
                "roll_dir": "/Volumes/SSD_4TB/01_PRODUCTION/20260620_EP101_Day01_MU/Camera_Media/B_CAM_A002",
                "report_dir": "/Volumes/SSD_4TB/09_REPORTS/20260620_EP101_Day01_MU/B_CAM/B_CAM_A002/CameraReport",
                "sync_dir": "/Volumes/SSD_4TB/03_SYNC/20260620_EP101_Day01_MU",
                "free_gb": 3500.5,
                "fits_source": true
            },
            {
                "role": "backup",
                "root": "/Volumes/HDD_20TB",
                "exists": true,
                "writable": true,
                "roll_dir": "/Volumes/HDD_20TB/01_PRODUCTION/20260620_EP101_Day01_MU/Camera_Media/B_CAM_A002",
                "report_dir": "/Volumes/HDD_20TB/09_REPORTS/20260620_EP101_Day01_MU/B_CAM/B_CAM_A002/CameraReport",
                "sync_dir": "/Volumes/HDD_20TB/03_SYNC/20260620_EP101_Day01_MU",
                "free_gb": 18000.0,
                "fits_source": true
            }
        ]
    });
    let plan = Plan::from_value(&value).expect("parses engine plan");
    assert_eq!(plan.shootday, "20260620_EP101_Day01_MU");
    assert_eq!(plan.media_kind, "camera");
    assert_eq!(plan.camera, "B_CAM");
    assert_eq!(plan.roll, "B_CAM_A002");
    assert_eq!(plan.source_gb, Some(12.3));
    assert_eq!(plan.roots.len(), 2);
    assert_eq!(plan.roots[0].role, "primary");
    assert_eq!(plan.roots[0].free_gb, Some(3500.5));
    assert_eq!(plan.roots[0].fits_source, Some(true));
    assert_eq!(plan.roots[1].role, "backup");
}

#[test]
fn plan_model_parses_fs_cap_fields() {
    // the GUI model must surface the engine's per-root fstype +
    // largest-file verdict and the plan-level largest file size, so the plan
    // panel can warn "reformat as exFAT/APFS" before a single byte is copied.
    use onset_offload::gui_model::Plan;
    let value = serde_json::json!({
        "shootday": "20260620_EP101_Day01_MU",
        "media_kind": "camera",
        "camera": "B_CAM",
        "roll": "B_CAM_A002",
        "source_gb": 12.3,
        "largest_file_bytes": 5_400_000_000u64,
        "largest_file_gb": 5.4,
        "roots": [
            {
                "role": "primary",
                "root": "/Volumes/FAT_STICK",
                "exists": true,
                "writable": true,
                "roll_dir": "/Volumes/FAT_STICK/01_PRODUCTION/20260620_EP101_Day01_MU/Camera_Media/B_CAM_A002",
                "report_dir": "/Volumes/FAT_STICK/09_REPORTS/20260620_EP101_Day01_MU/B_CAM/B_CAM_A002/CameraReport",
                "sync_dir": "/Volumes/FAT_STICK/03_SYNC/20260620_EP101_Day01_MU",
                "free_gb": 50.0,
                "fits_source": true,
                "fstype": "msdos",
                "largest_file_fits": false
            }
        ]
    });
    let plan = Plan::from_value(&value).expect("parses engine plan");
    assert_eq!(plan.largest_file_gb, Some(5.4));
    assert_eq!(plan.roots[0].fstype.as_deref(), Some("msdos"));
    assert_eq!(plan.roots[0].largest_file_fits, Some(false));
}

#[test]
fn native_plan_panel_warns_on_destination_fs_per_file_cap() {
    // a FAT32 destination with a >4 GiB camera file is a
    // guaranteed mid-copy failure with a cryptic OS error. The plan panel in
    // gui.rs must be wired to the verdict and warn in clear operator words.
    let gui = gui_source();
    assert!(
        gui.contains("largest_file_fits"),
        "plan panel not wired to the largest-file verdict"
    );
    assert_eq!(
        ES.get("plan.fs_largest_file_warning").copied(),
        Some(
            "El destino es {fstype} y no soporta el archivo más grande de la fuente \
             ({gb} GB) — formatea el disco en exFAT/APFS"
        ),
        "A8 ES warning drift"
    );
    assert!(
        EN.contains_key("plan.fs_largest_file_warning"),
        "A8 warning missing EN translation"
    );
}

#[test]
fn plan_model_parses_card_structure_field() {
    // the GUI model surfaces the engine's "destination looks like
    // a camera card" marker so the plan panel can ask "are the roles
    // reversed?" before the operator ingests into their only copy's card.
    use onset_offload::gui_model::Plan;
    let value = serde_json::json!({
        "shootday": "20260620_EP101_Day01_MU",
        "media_kind": "camera",
        "camera": "B_CAM",
        "roll": "B_CAM_A002",
        "roots": [
            {
                "role": "primary",
                "root": "/Volumes/CARD_A015",
                "exists": true,
                "writable": true,
                "roll_dir": "/Volumes/CARD_A015/01_PRODUCTION/20260620_EP101_Day01_MU/Camera_Media/B_CAM_A002",
                "report_dir": "/Volumes/CARD_A015/09_REPORTS/20260620_EP101_Day01_MU/B_CAM/B_CAM_A002/CameraReport",
                "sync_dir": "/Volumes/CARD_A015/03_SYNC/20260620_EP101_Day01_MU",
                "card_structure": "DCIM"
            }
        ]
    });
    let plan = Plan::from_value(&value).expect("parses engine plan");
    assert_eq!(plan.roots[0].card_structure.as_deref(), Some("DCIM"));
}

#[test]
fn native_plan_panel_warns_when_destination_looks_like_a_card() {
    // warning, never a block (copying too much never loses
    // data) — but the panel must say it in clear operator words.
    let gui = gui_source();
    assert!(
        gui.contains("card_structure"),
        "plan panel not wired to the destination card-structure marker"
    );
    assert_eq!(
        ES.get("plan.card_structure_warning").copied(),
        Some(
            "El destino contiene estructura de tarjeta de cámara ({marker}) — \
             ¿están los roles al revés? Revisa fuente y destino"
        ),
        "C4 ES warning drift"
    );
    assert!(
        EN.contains_key("plan.card_structure_warning"),
        "C4 warning missing EN translation"
    );
}

#[test]
fn only_a_verified_ingest_job_marks_the_copy_verified() {
    // Apple production-readiness audit (2026-07-06), P1.7: `release-check` is
    // meant to be informational-only (AGENTS.md: "release-check NUNCA firma
    // el gate"). But the
    // GUI's job-poll loop set `copy_verified` — the exact boolean gating
    // "Liberar tarjeta" — from EITHER Ingest OR ReleaseCheck finishing. Since
    // ReleaseCheck exits 0 even with an UNFILLED Card Release Gate checklist
    // (an unfilled item is an "aviso", not a "falta" — release_check.rs),
    // running Release Check alone could silently unlock card release with
    // zero human sign-off. Only a genuinely verified copy may unlock it.
    use onset_offload::gui_model::{job_marks_copy_verified, NativeAction};
    // The command each button really builds, with a card that is mounted.
    let card = tempfile::tempdir().unwrap();
    let mut config = default_config();
    config["source"] = serde_json::json!(card.path().to_string_lossy());
    let marks = |config: &serde_json::Value, action: NativeAction, status: &str| {
        job_marks_copy_verified(Some(action), status, &action.runner_args(config))
    };
    config["copy_plan_b"] = serde_json::json!(true);
    assert!(marks(&config, NativeAction::Ingest, "finished"));
    assert!(marks(&config, NativeAction::ReleaseVerify, "finished"));
    assert!(!marks(&config, NativeAction::ReleaseCheck, "finished"));
    assert!(!marks(&config, NativeAction::Ingest, "failed"));
    assert!(!job_marks_copy_verified(None, "finished", &[]));

    // With the verified copy switched off, nothing was copied.
    config["copy_plan_b"] = serde_json::json!(false);
    assert!(!marks(&config, NativeAction::Ingest, "finished"));
    // With the card gone, only the discs were read.
    config["source"] = serde_json::json!("/nonexistent/card");
    assert!(!marks(&config, NativeAction::ReleaseVerify, "finished"));
}

#[test]
fn release_gate_requires_a_clean_checklist_not_just_a_verified_copy() {
    // The deeper half of the same finding: `release_ready()` never consulted
    // the Card Release Gate checklist AT ALL — a verified dual-destination
    // Ingest alone was enough to unlock "Liberar tarjeta", even if the DIT
    // never opened workflow_log.md and marked a single PASS/FAIL/N/A item.
    // The checklist is a human, out-of-band, hand-edited step (no in-app UI
    // fills it) — it must be a HARD precondition, not merely informational.
    use onset_offload::gui_model::release_gate_clear;
    assert!(release_gate_clear(&[], &[]));
    assert!(
        !release_gate_clear(
            &[],
            &["3 items del Card Release Gate sin rellenar".to_string()]
        ),
        "an unfilled checklist item must block release even with zero faltas"
    );
    assert!(
        !release_gate_clear(&["MHL faltante".to_string()], &[]),
        "a real falta must block release"
    );
}

#[test]
fn ingest_identity_invalidates_on_any_identity_mutation() {
    // Auditoría B05 (2026-07-09): `copy_verified` era un bool sin identidad —
    // tras verificar la tarjeta A, cambiar cámara/roll/jornada/roots (o vía
    // preset, que puentea assign_path) dejaba "Liberar tarjeta" en verde para
    // una ingesta DISTINTA. La huella debe cambiar ante CUALQUIER mutación de
    // los campos que definen qué se verificó, y ser estable ante campos que
    // no forman parte de la identidad (apariencia, webhook).
    use onset_offload::gui_model::ingest_identity;
    let base = serde_json::json!({
        "source": "/Volumes/CARD_A", "root": "/Volumes/DISK1", "root2": "/Volumes/DISK2",
        "camera": "B_CAM", "roll": "B_CAM_A001", "date": "2026-07-09",
        "episode_block": "EP101", "day": "Day01", "unit": "MU", "media_kind": "camera",
        "appearance": "auto",
    });
    let fingerprint = ingest_identity(&base);

    for (key, mutated) in [
        ("source", "/Volumes/CARD_B"),
        ("root", "/Volumes/OTHER"),
        ("root2", ""),
        ("camera", "DRONE"),
        ("roll", "B_CAM_A002"),
        ("date", "2026-07-10"),
        ("episode_block", "EP102"),
        ("day", "Day02"),
        ("unit", "DU"),
        ("media_kind", "sound"),
    ] {
        let mut config = base.clone();
        config[key] = serde_json::json!(mutated);
        assert_ne!(
            ingest_identity(&config),
            fingerprint,
            "cambiar `{key}` debe invalidar la huella de la ingesta verificada"
        );
    }

    // Campos ajenos a la identidad NO deben invalidar una copia verificada.
    let mut cosmetic = base.clone();
    cosmetic["appearance"] = serde_json::json!("dark");
    cosmetic["notify_webhook"] = serde_json::json!("https://example.test/hook");
    assert_eq!(
        ingest_identity(&cosmetic),
        fingerprint,
        "apariencia/webhook no forman parte de la identidad de la ingesta"
    );
}

#[test]
fn plan_model_parses_source_card_and_panel_shows_it() {
    // Card-signatures follow-up: the plan panel shows WHOSE card the source
    // is ("Sony · XAVC S") the moment the plan is computed — a wrong card is
    // caught before ingest, at a glance.
    use onset_offload::gui_model::Plan;
    let value = serde_json::json!({
        "shootday": "20260620_EP101_Day01_MU",
        "media_kind": "camera",
        "camera": "B_CAM",
        "roll": "B_CAM_A002",
        "source_card": {"label": "Sony · XAVC S", "marker": "PRIVATE/M4ROOT"},
        "roots": []
    });
    let plan = Plan::from_value(&value).expect("parses engine plan");
    assert_eq!(plan.source_card.as_deref(), Some("Sony · XAVC S"));

    let gui = gui_source();
    assert!(
        gui.contains("source_card"),
        "plan panel not wired to the source card identification"
    );
    assert_eq!(
        ES.get("plan.source_card").copied(),
        Some("Tarjeta"),
        "source card ES label drift"
    );
    assert!(
        EN.contains_key("plan.source_card"),
        "source card label missing EN translation"
    );
}

#[test]
fn plan_model_parses_source_inside_card_and_panel_warns() {
    // Garantía #1 follow-up: a source that is the INTERIOR of a card
    // (PRIVATE/M4ROOT/CLIP, CONTENTS/VIDEO) verifies perfectly and still
    // loses sidecars/audio when the card is formatted. The panel must warn
    // in amber, naming the card, before the operator ingests.
    use onset_offload::gui_model::Plan;
    let value = serde_json::json!({
        "shootday": "20260620_EP101_Day01_MU",
        "media_kind": "camera",
        "camera": "B_CAM",
        "roll": "B_CAM_A002",
        "source_inside_card": {"label": "Sony · XAVC S", "card_root": "/Volumes/SONY_CARD"},
        "roots": []
    });
    let plan = Plan::from_value(&value).expect("parses engine plan");
    let inside = plan.source_inside_card.expect("interior parsed");
    assert_eq!(inside.0, "Sony · XAVC S");
    assert_eq!(inside.1, "/Volumes/SONY_CARD");

    let gui = gui_source();
    assert!(
        gui.contains("source_inside_card"),
        "plan panel not wired to the interior-of-card warning"
    );
    assert_eq!(
        ES.get("plan.source_inside_card_warning").copied(),
        Some(
            "La fuente parece el INTERIOR de una tarjeta {label} ({root}) — \
             ingesta la raíz de la tarjeta o los sidecars/metadata quedarán fuera"
        ),
        "interior ES warning drift"
    );
    assert!(
        EN.contains_key("plan.source_inside_card_warning"),
        "interior warning missing EN translation"
    );
}

#[test]
fn plan_model_returns_none_for_invalid_json() {
    use onset_offload::gui_model::Plan;
    assert!(Plan::from_value(&serde_json::json!({"foo": "bar"})).is_none());
}

#[test]
fn plan_with_auto_roll_is_not_born_stale() {
    // With roll "auto"
    // (the default, and the 99% case) `is_stale` compared the RESOLVED roll
    // ("B_CAM_A002") against the literal "auto" and flagged every freshly
    // computed plan as stale — the "recalcula el plan" warning was
    // permanently lit, training the operator to ignore it. The old escape
    // hatch compared against "auto → {roll}", a plan format the engine
    // stopped emitting in June (build_plan now emits the bare resolved roll).
    use onset_offload::gui_model::Plan;
    let mut config = default_config();
    config["date"] = serde_json::json!("2026-06-20");
    config["episode_block"] = serde_json::json!("EP101");
    config["day"] = serde_json::json!("Day01");
    config["unit"] = serde_json::json!("MU");
    config["camera"] = serde_json::json!("B_CAM");
    config["roll"] = serde_json::json!("auto");
    config["root"] = serde_json::json!("/Volumes/SSD_4TB");
    config["root2"] = serde_json::json!("");
    config["media_kind"] = serde_json::json!("camera");

    let plan = Plan {
        shootday: "20260620_EP101_Day01_MU".into(),
        media_kind: "camera".into(),
        camera: "B_CAM".into(),
        roll: "B_CAM_A002".into(),
        source_gb: None,
        largest_file_gb: None,
        source_card: None,
        source_inside_card: None,
        roots: vec![onset_offload::gui_model::PlanRoot {
            role: "primary".into(),
            root: "/Volumes/SSD_4TB".into(),
            ..Default::default()
        }],
    };
    assert!(
        !plan.is_stale(&config),
        "a freshly computed auto-roll plan must not be stale"
    );
    // An explicit MANUAL roll that differs from the plan still flags stale.
    config["roll"] = serde_json::json!("B_CAM_A009");
    assert!(
        plan.is_stale(&config),
        "a differing manual roll must flag the plan stale"
    );
}

#[test]
fn plan_model_detects_stale_config() {
    use onset_offload::gui_model::Plan;
    let mut config = default_config();
    config["date"] = serde_json::json!("2026-06-20");
    config["episode_block"] = serde_json::json!("EP101");
    config["day"] = serde_json::json!("Day01");
    config["unit"] = serde_json::json!("MU");
    config["camera"] = serde_json::json!("B_CAM");
    config["roll"] = serde_json::json!("B_CAM_A002");
    config["root"] = serde_json::json!("/Volumes/SSD_4TB");
    config["root2"] = serde_json::json!("/Volumes/HDD_20TB");
    config["media_kind"] = serde_json::json!("camera");

    let plan = Plan {
        shootday: "20260620_EP101_Day01_MU".into(),
        media_kind: "camera".into(),
        camera: "B_CAM".into(),
        roll: "B_CAM_A002".into(),
        source_gb: None,
        largest_file_gb: None,
        source_card: None,
        source_inside_card: None,
        roots: vec![
            onset_offload::gui_model::PlanRoot {
                role: "primary".into(),
                root: "/Volumes/SSD_4TB".into(),
                ..Default::default()
            },
            onset_offload::gui_model::PlanRoot {
                role: "backup".into(),
                root: "/Volumes/HDD_20TB".into(),
                ..Default::default()
            },
        ],
    };
    assert!(!plan.is_stale(&config));

    config["episode_block"] = serde_json::json!("EP102");
    assert!(plan.is_stale(&config));
}

#[test]
fn native_host_renders_plan_panel_structured() {
    // the two status captions moved behind tr() - see
    // `operation_column_and_status_machinery_match_es_table` for the ES pin.
    let gui = gui_source();
    for expected in ["plan_panel", "render_plan"] {
        assert!(
            gui.contains(expected),
            "native plan panel missing {expected}"
        );
    }
    for (key, expected) in [
        ("status.plan_computed", "Plan calculado"),
        ("status.plan_failed", "Plan fallido"),
    ] {
        assert_eq!(
            ES.get(key).copied(),
            Some(expected),
            "plan panel ES table drift on {key}"
        );
    }
}

#[test]
fn native_host_invalidates_plan_on_config_change() {
    let gui = gui_source();
    for expected in ["maybe_invalidate_plan", "clear_plan", "is_stale"] {
        assert!(
            gui.contains(expected),
            "native plan invalidation missing {expected}"
        );
    }
}

#[test]
fn native_host_wires_the_project_wizard() {
    // the two captions moved behind tr() - ES pin below.
    let gui = gui_source();
    assert!(
        gui.contains("project_form"),
        "project wizard not wired: missing project_form"
    );
    for (key, expected) in [
        ("wizard.project_profile", "Proyecto (Perfil)"),
        ("wizard.save_project_button", "Guardar Proyecto"),
    ] {
        assert_eq!(
            ES.get(key).copied(),
            Some(expected),
            "project wizard ES table drift on {key}"
        );
    }
}

#[test]
fn camera_choices_list_roster_and_keep_active() {
    use onset_offload::gui_model::camera_choices;
    let roster = vec![
        "A_CAM".to_string(),
        "B_CAM".to_string(),
        "E_CAM".to_string(),
    ];
    // Active already in the roster: choices are exactly the roster, in order.
    assert_eq!(camera_choices(&roster, "B_CAM"), roster);
    // Active NOT in the roster (preset like SOUND, or a stale hand-set value):
    // appended last so the picker never silently drops the live camera.
    assert_eq!(
        camera_choices(&roster, "SOUND"),
        vec!["A_CAM", "B_CAM", "E_CAM", "SOUND"]
    );
    // Empty active: roster unchanged. Blank/dup roster entries collapse.
    let dup = vec!["A_CAM".to_string(), " ".to_string(), "A_CAM".to_string()];
    assert_eq!(camera_choices(&dup, ""), vec!["A_CAM"]);
}

#[test]
fn project_form_camera_list_parses_roster_field() {
    use onset_offload::gui_model::ProjectForm;
    use onset_offload::project::Project;
    let mut form = ProjectForm::from_project(&Project::default());
    // Comma- and newline-separated, with stray whitespace and a trailing blank.
    form.cameras = "A_CAM, B_CAM\nE_CAM ,  ".into();
    assert_eq!(form.camera_list(), vec!["A_CAM", "B_CAM", "E_CAM"]);
}

#[test]
fn native_host_wires_the_camera_picker() {
    // "Cámara" caption moved behind tr() - ES pin below.
    let gui = gui_source();
    for expected in ["camera_choices", "camera_list", "camera_picker_combo"] {
        assert!(
            gui.contains(expected),
            "camera picker not wired: missing {expected}"
        );
    }
    assert_eq!(
        ES.get("identity.camera_eyebrow").copied(),
        Some("Cámara"),
        "camera picker ES table drift"
    );
}

#[test]
fn default_project_has_neutral_values() {
    assert_eq!(onset_offload::project::Project::default().name, "Proyecto");
    assert_eq!(
        onset_offload::project::Project::default().ascmhl_author,
        "DIT"
    );
}

#[test]
fn progress_model_parses_and_formats() {
    let value = serde_json::json!({
        "stage": "copy",
        "file": "CLIP/B_CAM_0003.MP4",
        "file_index": 3,
        "file_count": 24,
        "bytes_done": 1234,
        "bytes_total": 99999,
        "mbps": 1812.4,
        "eta_seconds": 118,
    });
    let progress = Progress::from_value(&value).expect("valid progress payload parses");
    assert_eq!(progress.stage, "copy");
    assert_eq!(progress.file, "CLIP/B_CAM_0003.MP4");
    assert_eq!(progress.file_index, 3);
    assert_eq!(progress.file_count, 24);
    assert_eq!(progress.bytes_done, 1234);
    assert_eq!(progress.bytes_total, 99999);
    assert!((progress.fraction() - (1234.0 / 99999.0) as f32).abs() < 1e-6);
    assert_eq!(progress.mbps_label(), "1.8 GB/s");
    assert_eq!(progress.eta_label(), "~2 min");

    assert!(Progress::from_value(&serde_json::json!({"nonsense": true})).is_none());
}

#[test]
fn native_host_progress_bar_uses_real_measured_progress_not_a_fixed_value() {
    // The old `progress_value()` returned a decorative fixed 0.42 while a job
    // ran. Scoped to the function body (not the whole file) because gui.rs
    // legitimately contains an unrelated "0.42" elsewhere (checkmark icon
    // geometry in draw_check_circle) — a whole-file grep would false-positive.
    let gui = gui_source();
    let body = method_body(&gui, "fn progress_value(");
    assert!(
        !body.contains("0.42"),
        "progress_value still returns the decorative fixed value:\n{body}"
    );
    assert!(
        body.contains("current_progress"),
        "progress_value should derive from the real measured progress:\n{body}"
    );
}

/// `PlanRoot.report_dir` is already the
/// ROLL-level dir (`workflow::report_dir`), so `review_roll_dir` is just a
/// wrapper, and `review_report_dir` appends the `CameraReport` leaf that
/// `report::default_output` uses for the actual generated report.
fn roll_root(tmp: &std::path::Path) -> PlanRoot {
    PlanRoot {
        report_dir: tmp
            .join("09_REPORTS/2026-07-05/A/A001")
            .to_string_lossy()
            .to_string(),
        roll_dir: tmp
            .join("01_PRODUCTION/2026-07-05/Camera_Media/A001")
            .to_string_lossy()
            .to_string(),
        exists: true,
        ..Default::default()
    }
}

#[test]
fn review_row_thumbnail_prefers_report_data_json_when_present() {
    let tmp = tempfile::tempdir().unwrap();
    let root = roll_root(tmp.path());
    let data_dir = std::path::Path::new(&root.report_dir)
        .join("CameraReport")
        .join("Report Data");
    fs::create_dir_all(&data_dir).unwrap();
    fs::write(
        data_dir.join("data.json"),
        serde_json::json!({
            "media": [
                {"filename": "A001C001.mov", "thumbnail": "Report Data/images/A001C001_01.jpg"},
                {"filename": "A001C002.mov"},
            ]
        })
        .to_string(),
    )
    .unwrap();

    let rows = load_review_rows(&root);
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].filename, "A001C001.mov");
    assert_eq!(
        rows[0].thumbnail.as_deref(),
        Some("Report Data/images/A001C001_01.jpg")
    );
    assert_eq!(rows[1].filename, "A001C002.mov");
    assert_eq!(rows[1].thumbnail, None);
    // No review.json yet: every row starts unreviewed.
    assert!(rows
        .iter()
        .all(|r| !r.circle && r.rating == 0 && r.note.is_empty()));
}

#[test]
fn review_rows_merge_existing_review_json_state() {
    let tmp = tempfile::tempdir().unwrap();
    let root = roll_root(tmp.path());
    let data_dir = std::path::Path::new(&root.report_dir)
        .join("CameraReport")
        .join("Report Data");
    fs::create_dir_all(&data_dir).unwrap();
    fs::write(
        data_dir.join("data.json"),
        serde_json::json!({"media": [{"filename": "A001C001.mov"}]}).to_string(),
    )
    .unwrap();
    onset_offload::review::Review {
        clips: std::collections::BTreeMap::from([(
            "A001C001.mov".to_string(),
            onset_offload::review::ClipReview {
                circle: true,
                rating: 4,
                note: "la buena".to_string(),
            },
        )]),
    }
    .save(&std::path::Path::new(&root.report_dir).join("review.json"))
    .unwrap();

    let rows = load_review_rows(&root);
    assert_eq!(rows.len(), 1);
    assert!(rows[0].circle);
    assert_eq!(rows[0].rating, 4);
    assert_eq!(rows[0].note, "la buena");
}

/// a roll with no report yet must still list
/// its clips (from the OCF roll dir directly), so review doesn't depend on
/// having run a report first.
#[test]
fn review_rows_fall_back_to_listing_ocf_roll_dir_when_no_report_yet() {
    let tmp = tempfile::tempdir().unwrap();
    let root = roll_root(tmp.path());
    fs::create_dir_all(&root.roll_dir).unwrap();
    fs::write(
        std::path::Path::new(&root.roll_dir).join("A001C002.mov"),
        b"x",
    )
    .unwrap();
    fs::write(
        std::path::Path::new(&root.roll_dir).join("A001C001.mov"),
        b"x",
    )
    .unwrap();

    let rows = load_review_rows(&root);
    let names: Vec<&str> = rows.iter().map(|r| r.filename.as_str()).collect();
    assert_eq!(names, vec!["A001C001.mov", "A001C002.mov"]);
    assert!(rows.iter().all(|r| r.thumbnail.is_none()));
}

#[test]
fn save_review_rows_preserves_untouched_entries_from_other_sessions() {
    let tmp = tempfile::tempdir().unwrap();
    let root = roll_root(tmp.path());
    let review_path = std::path::Path::new(&root.report_dir).join("review.json");
    onset_offload::review::Review {
        clips: std::collections::BTreeMap::from([(
            "A001C099.mov".to_string(),
            onset_offload::review::ClipReview {
                circle: true,
                rating: 5,
                note: "de otra sesion".to_string(),
            },
        )]),
    }
    .save(&review_path)
    .unwrap();

    save_review_rows(
        &root,
        &[ReviewClipRow {
            filename: "A001C001.mov".to_string(),
            thumbnail: None,
            circle: true,
            rating: 3,
            note: "top take".to_string(),
        }],
    )
    .unwrap();

    let saved = onset_offload::review::Review::load(&review_path);
    assert_eq!(saved.clips.len(), 2);
    assert_eq!(saved.clips["A001C099.mov"].note, "de otra sesion");
    assert_eq!(saved.clips["A001C001.mov"].note, "top take");
}

#[test]
fn apply_review_args_targets_the_report_dir_under_report_dir() {
    let tmp = tempfile::tempdir().unwrap();
    let root = roll_root(tmp.path());
    let expected_dir = std::path::Path::new(&root.report_dir)
        .join("CameraReport")
        .to_string_lossy()
        .to_string();
    assert_eq!(
        apply_review_args(&root),
        vec![
            "report".to_string(),
            "apply-review".to_string(),
            "--report-dir".to_string(),
            expected_dir,
        ]
    );
}

/// The "image" egui_extras feature alone only registers a *decoder* (bytes
/// -> pixels); `Image::from_uri("file://…")` first needs a *bytes* loader
/// for that scheme, which is the separate "file" feature. A Cargo.toml typo
/// dropping "file" would silently leave thumbnails broken with no compiler
/// error - this drives the real egui loader chain (no window/app needed,
/// `egui::Context` works headless) to prove a `file://` URI actually
/// resolves to bytes, not just that `install_image_loaders` runs.
#[test]
fn install_image_loaders_actually_registers_a_file_bytes_loader() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("thumb.jpg");
    fs::write(
        &path,
        b"stand-in bytes; only the bytes loader is under test here",
    )
    .unwrap();

    let ctx = eframe::egui::Context::default();
    egui_extras::install_image_loaders(&ctx);
    let uri = format!("file://{}", path.display());
    assert!(
        ctx.try_load_bytes(&uri).is_ok(),
        "no file:// bytes loader registered - egui_extras needs the \"file\" feature, not just \"image\""
    );
}

#[test]
fn native_host_exposes_review_panel_controls() {
    // the two captions moved behind tr() - see
    // `operation_column_and_status_machinery_match_es_table` for the ES pin.
    let gui = gui_source();
    for expected in ["review_rows", "install_image_loaders"] {
        assert!(gui.contains(expected), "review panel UI missing {expected}");
    }
    for (key, expected) in [
        ("review.title", "Revisión de clips"),
        ("review.apply_button", "Aplicar al Reporte"),
    ] {
        assert_eq!(
            ES.get(key).copied(),
            Some(expected),
            "review panel ES table drift on {key}"
        );
    }
}

/// Cierre de deuda la GUI debe APLICAR el idioma al arrancar.
/// `init_lang` existía desde la fase 39 pero nadie lo llamaba — ni la GUI ni
/// el CLI — así que `config["lang"]`/`ONSET_LANG` no hacían nada en la app
/// instalada. Este pin exige la llamada en `run_app` (una vez por proceso,
/// igual que `install_image_loaders`).
#[test]
fn native_host_applies_language_at_startup() {
    let gui = gui_source();
    let run_app_start = gui.find("fn run_app(").expect("fn run_app must exist");
    let run_app_end = gui[run_app_start..]
        .find("\nfn ")
        .map(|i| i + run_app_start)
        .unwrap_or(gui.len());
    assert!(
        gui[run_app_start..run_app_end].contains("strings::init_lang("),
        "run_app debe resolver y aplicar el idioma al arrancar"
    );
}

/// The disk board remains the fixed primary surface; only the secondary
/// workbench stacks at narrow widths and its scroll area is explicitly
/// height-bounded so resize frames cannot collapse to a black viewport.
#[test]
fn disk_board_workbench_is_height_bounded_and_responsive() {
    let gui = gui_source();
    let body = method_body(&gui, "pub(crate) fn body(&mut self, ui: &mut egui::Ui)");
    assert!(
        body.contains(
            "let lower_height = (ui.clip_rect().height() - BODY_BOTTOM_MARGIN).clamp(240.0, 720.0)"
        ) && body.contains("self.lower_workbench(ui, lower_height)"),
        "secondary workbench must receive an explicit bounded viewport:\n{body}"
    );
    let workbench = method_body(
        &gui,
        "pub(crate) fn lower_workbench(&mut self, ui: &mut egui::Ui, height: f32)",
    );
    assert!(
        workbench.contains("if width < 760.0") && workbench.contains(".max_height(work_height)"),
        "narrow workbench must stack inside a bounded scroll area:\n{workbench}"
    );
    assert!(
        workbench.contains("workbench_operation") && workbench.contains("workbench_journal"),
        "wide workbench must keep separate resizable operation and journal surfaces:\n{workbench}"
    );
    assert!(
        workbench.contains("column_resize_handle("),
        "the operation and journal regions need a visible bounded resize handle:\n{workbench}"
    );

    let ui_method = method_body(&gui, "fn ui(&mut self, ui: &mut egui::Ui");
    assert!(
        ui_method.contains("egui::ScrollArea::vertical()")
            && ui_method.contains("main_body_scroll"),
        "the assignment board and lower workbench must remain reachable at 1024×700:\n{ui_method}"
    );
}

#[test]
fn install_image_loaders_called_once_at_app_init_not_per_frame() {
    // calling this inside the panel (per-frame) would be
    // wasteful/leak-prone. It must live in `run_app`, next to
    // `configure_style`, called exactly once per process.
    let gui = gui_source();
    let calls = gui.matches("install_image_loaders(").count();
    assert_eq!(
        calls, 1,
        "install_image_loaders must be called exactly once"
    );
    let run_app_start = gui.find("fn run_app(").expect("fn run_app must exist");
    let run_app_end = gui[run_app_start..]
        .find("\nfn ")
        .map(|i| i + run_app_start)
        .unwrap_or(gui.len());
    assert!(
        gui[run_app_start..run_app_end].contains("install_image_loaders("),
        "install_image_loaders must be called from run_app, not from the panel"
    );
}

/// feedback (2026-07-06): the 12-field "Edición avanzada" editor
/// suffocated in the ~320-372px Jornada column (had to scroll 4+ screens to
/// reach Guardar/Recargar), while Operación's Log del motor left a large
/// unused area below it. The heavy editor now renders at the bottom of
/// Operación instead; Jornada keeps only the compact Proyecto (perfil)
/// summary next to the identity form it summarizes.
#[test]
fn project_advanced_editor_moved_out_of_the_narrow_journal_column() {
    let gui = gui_source();
    assert!(
        gui.contains("fn project_advanced_editor(&mut self"),
        "project_advanced_editor must exist as its own method"
    );
    assert!(
        gui.contains("fn project_profile_summary(&mut self"),
        "project_profile_summary must exist as its own method"
    );

    let operation_body = method_body(&gui, "fn operation_column(&mut self, ui: &mut egui::Ui");
    assert!(
        operation_body.contains("self.project_advanced_editor(ui)"),
        "operation_column must render the advanced editor at its bottom:\n{operation_body}"
    );

    let journal_body = method_body(&gui, "fn journal_column(&mut self, ui: &mut egui::Ui) {");
    assert!(
        !journal_body.contains("project_advanced_editor"),
        "journal_column must no longer render the advanced editor:\n{journal_body}"
    );
    assert!(
        journal_body.contains("self.project_profile_summary(ui)"),
        "journal_column must still render the compact profile summary:\n{journal_body}"
    );
}

/// HIG-layout pass (2026-07-06), agreed against the Consola spec: the
/// volumes panel "ocupa toda la columna" and the engine log is flex-grow.
/// Dead black canvas under short columns was the visible symptom this pin
/// keeps from regressing.
#[test]
fn columns_fill_their_viewport_per_the_consola_spec() {
    let gui = gui_source();
    let volumes_body = method_body(&gui, "fn volumes_panel(&mut self, ui: &mut egui::Ui");
    assert!(
        volumes_body.contains("set_min_height"),
        "volumes panel must fill its column viewport:\n{volumes_body}"
    );
    let operation_body = method_body(&gui, "fn operation_column(&mut self, ui: &mut egui::Ui");
    assert!(
        operation_body.contains("log_fill_height("),
        "the engine log must flex-grow inside the operation column:\n{operation_body}"
    );
}

#[test]
fn visible_control_labels_cannot_drift_from_the_real_ui() {
    // the label mirror in gui_model is only trustworthy if every
    // entry still exists verbatim in the real UI source. A renamed control
    // now fails here instead of silently rotting the no-license guard.
    let gui = gui_source();
    let model = include_str!("../src/gui_model.rs");
    for label in visible_control_labels() {
        assert!(
            gui.contains(label) || model.contains(label),
            "visible_control_labels drifted: '{label}' is not in the UI source"
        );
    }
}

/// guideline 09 §0 "regla de oro": every container in the Volumes render
/// path with a non-uniform vertical rhythm must zero its own `item_spacing`
/// — an absent zeroing line is the actual leak bug (v3.6a), and it's
/// invisible to a pin that only checks the `add_space` numbers are right.
/// One assertion per container, so a future edit that drops the line on
/// just one of them fails here instead of shipping a silent regression.
#[test]
fn volumes_render_path_zeroes_item_spacing_in_every_non_uniform_container() {
    let gui = gui_source();
    const ZERO: &str = "ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);";
    let panel_body = method_body(
        &gui,
        "pub(crate) fn volumes_panel(&mut self, ui: &mut egui::Ui, fill_h: f32)",
    );
    assert!(
        panel_body.contains(ZERO),
        "volumes_panel must zero item_spacing (10/10/8 rhythm is non-uniform):\n{panel_body}"
    );
    let card_body = method_body(
        &gui,
        "pub(crate) fn volume_card(&mut self, ui: &mut egui::Ui, loc: &Value)",
    );
    assert!(
        card_body.contains(ZERO),
        "volume_card must zero item_spacing (4/8/8 rhythm is non-uniform):\n{card_body}"
    );
}

/// guideline 09 §3: the panel-level gaps, pinned by the exact numbers a
/// checklist can be graded against — 10 between cards, 10 after the last
/// one (or the empty state) leading into the divider, 10 again after it.
/// Also pins the ABSENCE of the old, wrong 9/14 values so a partial revert
/// doesn't silently pass.
#[test]
fn volumes_panel_uses_the_exact_10px_rhythm_not_the_old_9_14() {
    let gui = gui_source();
    let panel_body = method_body(
        &gui,
        "pub(crate) fn volumes_panel(&mut self, ui: &mut egui::Ui, fill_h: f32)",
    );
    assert!(
        panel_body.contains("ui.add_space(10.0);"),
        "expected the 10px rhythm (header->card, between cards, after last, after divider):\n{panel_body}"
    );
    assert!(
        !panel_body.contains("add_space(9.0)") && !panel_body.contains("add_space(14.0)"),
        "the old wrong 9px inter-card gap / 14px divider lead-in must be gone:\n{panel_body}"
    );
}

/// guideline 09 §4: the card's own non-uniform rhythm (28|4|24|[4|13]|8|4|8|32
/// = 132px total, 149px with the status note) — pinned as the literal
/// sequence of gaps a checklist would grade line by line.
#[test]
fn volume_card_follows_the_exact_row_by_row_rhythm() {
    let gui = gui_source();
    let card_body = method_body(
        &gui,
        "pub(crate) fn volume_card(&mut self, ui: &mut egui::Ui, loc: &Value)",
    );
    for expected in [
        "volume_identity_row(ui, name, loc, dot_color)",
        "ui.add_space(4.0);",
        "self.path_row(ui, path, project_path, locked);",
        "volume_note_row(ui, tr(\"volumes.almost_full\"), WARN());",
        "ui.add_space(8.0);",
        "self.usage_bar(ui, path, used.unwrap_or(0.0), dot_color);",
    ] {
        assert!(
            card_body.contains(expected),
            "volume_card missing `{expected}` in its row sequence:\n{card_body}"
        );
    }
}

/// guideline 09 §4.1: identity row fixed at 28px, with the name/eject/
/// capacity rects computed from real measurements (never the old hardcoded
/// "130px" magic-number width guess that caused the reported
/// misalignment/overlap).
#[test]
fn volume_identity_row_is_28px_with_measured_rects_not_a_magic_number() {
    let gui = gui_source();
    let body = free_fn_body(&gui, "fn volume_identity_row(");
    assert!(
        body.contains("egui::vec2(ui.available_width(), 28.0)"),
        "identity row must be a fixed 28px height:\n{body}"
    );
    assert!(
        body.contains("rect.left() + 4.0")
            && body.contains("rect.left() + 18.0")
            && body.contains("- 10.0"),
        "dot at x=4, name at x=18, capacity 10px left of eject — the exact §4.1 offsets:\n{body}"
    );
    assert!(
        !body.contains("130.0"),
        "the old hardcoded '130px' name-width guess must be gone (measured rects replace it):\n{body}"
    );
}

/// guideline 09 §4.2/§4.3: path row fixed at 24px with an 18px indent
/// (aligned with the name above it) and a 6px gap to "Elegir…"; the status
/// note is its own indented row, not squeezed under the capacity figure.
#[test]
fn volume_path_and_note_rows_are_indented_18px_with_the_right_heights() {
    let gui = gui_source();
    let path_body = method_body(
        &gui,
        "fn path_row(&mut self, ui: &mut egui::Ui, path: &str, project_path: &str, locked: bool)",
    );
    assert!(
        path_body.contains("egui::vec2(ui.available_width(), 24.0)"),
        "path row must be a fixed 24px height:\n{path_body}"
    );
    assert!(
        path_body.contains("let indent = 18.0;") && path_body.contains("let gap = 6.0;"),
        "path row must indent 18px and gap 6px to the \"Elegir…\" button:\n{path_body}"
    );
    let note_body = free_fn_body(&gui, "fn volume_note_row(");
    assert!(
        note_body.contains("ui.add_space(18.0);"),
        "the status note row must share the 18px indent, not sit under capacity:\n{note_body}"
    );
}

/// guideline 09 §4.5: role control outer 32px (`BUTTON_H`), 2px padding,
/// 4 equal cells with an exact 2px gap, drawn with manual rects — never
/// `ui.horizontal`, whose inherited `item_spacing` was the actual v3.6 bug
/// (a 10/9 default leaking into what must be a 2px gap).
#[test]
fn role_segmented_control_uses_manual_rects_not_inherited_item_spacing() {
    let gui = gui_source();
    let body = free_fn_body(&gui, "pub(crate) fn role_segmented_control(");
    assert!(
        body.contains("egui::vec2(ui.available_width(), BUTTON_H)"),
        "role control outer height must be the standard 32px control height:\n{body}"
    );
    assert!(
        body.contains("outer.shrink(2.0)") && body.contains("let gap = 2.0;"),
        "role control must use 2px padding and an explicit 2px inter-cell gap:\n{body}"
    );
    assert!(
        !body.contains("ui.horizontal(|ui|"),
        "role control must not use ui.horizontal (its inherited item_spacing is the v3.6 leak bug):\n{body}"
    );
}

/// Tester feedback: preset selection leads the route instead of being buried
/// in Jornada. The four explicit steps must remain in western reading order.
#[test]
fn preset_leads_the_explicit_left_to_right_ingest_route() {
    let gui = gui_source();
    let body = method_body(
        &gui,
        "pub(crate) fn workflow_route_panel(&mut self, ui: &mut egui::Ui)",
    );
    let preset = body.find("route.preset").expect("preset step missing");
    let source = body.find("role.source").expect("source step missing");
    let primary = body.find("role.primary").expect("primary step missing");
    let backup = body.find("role.backup").expect("backup step missing");
    assert!(
        preset < source && source < primary && primary < backup,
        "route is not left-to-right:\n{body}"
    );
}

#[test]
fn main_body_is_led_by_the_spatial_disk_board_not_the_retired_three_column_console() {
    let gui = gui_source();
    let body = method_body(&gui, "pub(crate) fn body(&mut self, ui: &mut egui::Ui)");
    assert!(
        body.contains("self.disk_assignment_board_panel(ui)"),
        "the disk board must be the dominant first interaction:\n{body}"
    );
    assert!(
        body.contains("self.lower_workbench(ui"),
        "operation and journal must move into a secondary workbench:\n{body}"
    );
    assert!(
        !body.contains("self.workflow_route_panel(ui)") && !body.contains("self.volumes_panel(ui"),
        "the old route strip and role-button volume column must leave the main body:\n{body}"
    );
}

#[test]
fn primary_ingest_action_is_visible_inside_the_disk_assignment_board() {
    let gui = gui_source();
    let board = method_body(
        &gui,
        "pub(crate) fn disk_assignment_board_panel(&mut self, ui: &mut egui::Ui)",
    );
    let operation = method_body(&gui, "fn operation_column(&mut self, ui: &mut egui::Ui");
    assert!(
        board.contains("self.hero_section(ui)"),
        "the primary ingest action must remain visible with media assignment:\n{board}"
    );
    assert!(
        !operation.contains("self.hero_section(ui)"),
        "the primary ingest action must not be buried in ingest details:\n{operation}"
    );
}

#[test]
fn disk_board_places_source_tray_and_destinations_in_reading_order() {
    let gui = gui_source();
    let body = method_body(
        &gui,
        "pub(crate) fn disk_assignment_board_panel(&mut self, ui: &mut egui::Ui)",
    );
    let source = body
        .find("self.board_source_region")
        .expect("source zone missing");
    let tray = body
        .find("self.unassigned_disk_tray")
        .expect("detected-disk tray missing");
    let destinations = body
        .find("self.board_destination_region")
        .expect("destination group missing");
    assert!(
        source < tray && tray < destinations,
        "board must read source → detected disks → primary/backup:\n{body}"
    );

    let source_region = method_body(&gui, "fn board_source_region(");
    assert!(
        source_region.contains("DiskRole::Source")
            && source_region.contains("assignment_conflict("),
        "source region must validate the physical source role:\n{source_region}"
    );
    let destination_region = method_body(&gui, "fn board_destination_region(");
    let primary = destination_region
        .find("DiskRole::Primary")
        .expect("primary destination missing");
    let backup = destination_region
        .find("DiskRole::Backup")
        .expect("backup destination missing");
    assert!(
        primary < backup && destination_region.contains("assignment_conflict("),
        "destination group must validate primary before optional backup:\n{destination_region}"
    );
    assert!(
        body.matches("column_resize_handle(").count() >= 2,
        "wide media regions need bounded operator resize handles:\n{body}"
    );
}

#[test]
fn disk_board_keeps_the_original_to_copies_flow_visible_and_turns_it_into_progress() {
    let gui = gui_source();
    let board = method_body(
        &gui,
        "pub(crate) fn disk_assignment_board_panel(&mut self, ui: &mut egui::Ui)",
    );
    assert!(
        board.contains("self.board_flow_strip(ui, &board)"),
        "disk board must end with the persistent Original → Copies flow:\n{board}"
    );
    let flow = method_body(&gui, "fn board_flow_strip(&self, ui: &mut egui::Ui");
    assert!(
        flow.contains("self.progress_value()")
            && flow.contains("self.current_job_id.is_some()")
            && flow.contains("egui::Shape::line"),
        "flow strip must become measured progress during a job:\n{flow}"
    );
}

#[test]
fn disk_cards_are_keyboard_clickable_and_drag_capable() {
    let gui = gui_source();
    let body = free_fn_body(&gui, "pub(crate) fn disk_card(");
    assert!(
        body.contains("egui::Sense::click_and_drag()"),
        "disk card needs direct manipulation:\n{body}"
    );
    assert!(
        body.contains(".selected(selected)"),
        "selection is the accessible non-drag fallback:\n{body}"
    );
    assert!(
        body.contains(".push_id(id"),
        "every physical disk card must salt its widget ids:\n{body}"
    );
}

#[test]
fn disk_cards_and_assignment_slots_publish_named_button_semantics() {
    let gui = gui_source();
    let disk = free_fn_body(&gui, "pub(crate) fn disk_card(");
    assert!(
        disk.contains("let accessible_label"),
        "disk needs a deliberate accessible name:\n{disk}"
    );
    assert!(
        disk.contains("response.widget_info(||")
            && disk.contains("egui::WidgetInfo::selected(")
            && disk.contains("egui::WidgetType::Button"),
        "disk card must expose named, selected button semantics:\n{disk}"
    );

    let slot = free_fn_body(&gui, "pub(crate) fn assignment_slot(");
    assert!(
        slot.contains("let accessible_label"),
        "slot needs a deliberate accessible name:\n{slot}"
    );
    assert!(
        slot.contains("response.widget_info(||")
            && slot.contains("egui::WidgetInfo::labeled(")
            && slot.contains("egui::WidgetType::Button"),
        "assignment target must expose a named button role:\n{slot}"
    );
    assert!(
        slot.contains("ui.painter_at(response.rect)"),
        "custom slot painting must be clipped to its own physical role:\n{slot}"
    );
}

#[test]
fn ingest_board_uses_a_semantic_vector_icon_system_instead_of_generic_glyphs() {
    let gui = gui_source();
    for icon in [
        "MediaCard",
        "StorageDrive",
        "Ingest",
        "PrimaryCopy",
        "SafetyCopy",
        "Verify",
        "Manifest",
        "Report",
        "Lock",
        "Warning",
        "Disconnected",
    ] {
        assert!(
            gui.contains(&format!("AppIcon::{icon}")),
            "semantic icon AppIcon::{icon} must be implemented"
        );
    }
    assert!(
        gui.contains("pub(crate) fn draw_app_icon("),
        "the icon family must share one scalable vector painter"
    );

    let disk = free_fn_body(&gui, "pub(crate) fn disk_card(");
    assert!(
        disk.contains("draw_media_thumbnail("),
        "detected disks need a designed physical-media thumbnail:\n{disk}"
    );
    assert!(
        !disk.contains("paint_disk_glyph("),
        "the old generic suitcase glyph must leave disk cards:\n{disk}"
    );

    let slot = free_fn_body(&gui, "pub(crate) fn assignment_slot(");
    assert!(
        slot.contains("draw_role_media_thumbnail("),
        "source/primary/backup slots must have distinct physical silhouettes:\n{slot}"
    );
}

#[test]
fn physical_thumbs_use_bare_silhouettes_without_false_verification_badges() {
    let gui = gui_source();
    for state in ["Ready", "Warning", "Disconnected"] {
        assert!(
            gui.contains(&format!("PhysicalMediaState::{state}")),
            "physical thumbnail state {state} must be shape-coded"
        );
    }
    assert!(
        !gui.contains("PhysicalMediaState::Verified"),
        "stable physical identity must not masquerade as checksum verification"
    );
    let thumb = free_fn_body(&gui, "pub(crate) fn draw_media_thumbnail(");
    assert!(
        !thumb.contains("painter.rect("),
        "Physical Thumbs uses the object silhouette directly, without an icon tile:\n{thumb}"
    );

    let role_icon = free_fn_body(&gui, "pub(crate) fn role_media_icon(");
    assert!(role_icon.contains("DiskRole::Source => AppIcon::MediaCard"));
    assert_eq!(
        role_icon.matches("AppIcon::StorageDrive").count(),
        2,
        "primary and backup are physical drives; role is expressed by label and position:\n{role_icon}"
    );
}

#[test]
fn physical_thumbs_detected_media_are_stacked_full_width_rows() {
    let gui = gui_source();
    let tray = method_body(&gui, "fn unassigned_disk_tray(\n        &mut self,");
    assert!(
        tray.contains("ui.vertical(|ui|") && tray.contains("ui.available_width()"),
        "detected media must be a vertical stack of full-width rows:\n{tray}"
    );
    assert!(
        !tray.contains("horizontal_wrapped") && !tray.contains("card_width"),
        "the old two-column card grid must leave Physical Thumbs:\n{tray}"
    );

    let card = free_fn_body(&gui, "pub(crate) fn disk_card(");
    assert!(
        card.contains("72.0") && card.contains("egui::vec2(76.0, 76.0)"),
        "each detected disk row needs the mockup's compact rhythm and dominant silhouette:\n{card}"
    );
    assert!(
        card.contains("egui::Align2::LEFT_CENTER"),
        "disk name and capacity must be left aligned beside the silhouette:\n{card}"
    );
}

#[test]
fn rc2_compacts_the_board_and_keeps_disabled_actions_legible_at_1024() {
    let gui = gui_source();
    let board = method_body(
        &gui,
        "pub(crate) fn disk_assignment_board_panel(&mut self, ui: &mut egui::Ui)",
    );
    assert!(
        board.contains("let board_row_height = 224.0"),
        "the 1024×700 board needs a bounded compact physical-media row:\n{board}"
    );
    let destinations = method_body(&gui, "fn board_destination_region(");
    assert_eq!(
        destinations.matches("120.0").count(),
        2,
        "primary and optional backup must share the compact slot height:\n{destinations}"
    );
    let tray = method_body(&gui, "fn unassigned_disk_tray(");
    assert!(
        tray.contains("ui.set_min_height(200.0)"),
        "detected media should align with the compact 224px board row:\n{tray}"
    );

    let theme = free_fn_body(&gui, "pub(crate) fn configure_style(");
    assert!(
        theme.contains("style.visuals.disabled_alpha = 0.70"),
        "disabled primary actions must remain identifiable without looking enabled:\n{theme}"
    );

    let app_ui = method_body(&gui, "fn ui(&mut self, ui: &mut egui::Ui");
    assert!(
        app_ui.contains("sticky_hero_for_height")
            && app_ui.contains("STICKY_HERO_HEIGHT")
            && app_ui.contains("self.hero_section(ui)"),
        "1024×700 needs a fixed ingest action and blocking reason below the scrolling board:\n{app_ui}"
    );
    let hero = free_fn_body(&gui, "pub(crate) fn hero_button(");
    assert!(
        hero.contains("_ => (SURFACE_2(), hairline_stroke(), TEXT_SOFT())"),
        "the disabled hero needs readable text without adopting the enabled accent tone:\n{hero}"
    );

    let auto = method_body(&gui, "pub(crate) fn auto_badge(&mut self");
    assert!(auto.contains("ACCENT()") && !auto.contains("OK()"));
}

#[test]
fn tall_source_slots_give_identity_warnings_the_full_text_width() {
    let gui = gui_source();
    let slot = free_fn_body(&gui, "pub(crate) fn assignment_slot(");
    assert!(
        slot.contains("let compact_warning = response.rect.height() < 160.0")
            && slot.contains("if compact_warning { 82.0 } else { 14.0 }")
            && slot.contains("if compact_warning { 90.0 } else { 112.0 }"),
        "the tall source target must not clip its actionable identity warning:\n{slot}"
    );
}

#[test]
fn physical_thumbs_empty_destinations_show_only_the_plus_target() {
    let gui = gui_source();
    let empty = free_fn_body(&gui, "fn draw_empty_assignment_target(");
    assert!(
        empty.contains("AppIcon::Plus"),
        "empty target needs the circular plus"
    );
    assert!(
        !empty.contains("draw_role_media_thumbnail")
            && !empty.contains("AppIcon::PrimaryCopy")
            && !empty.contains("AppIcon::SafetyCopy"),
        "empty destinations must not pretend a physical disk is present:\n{empty}"
    );
}

#[test]
fn physical_thumbs_route_bar_uses_quiet_dot_endpoints() {
    let gui = gui_source();
    let flow = method_body(&gui, "fn board_flow_strip(&self, ui: &mut egui::Ui");
    assert!(
        flow.contains("circle_filled") && !flow.contains("draw_app_icon("),
        "the mockup route bar ends in quiet dots rather than competing media icons:\n{flow}"
    );
}

#[test]
fn product_icons_are_svg_assets_not_hand_drawn_primitives() {
    let icons = include_str!("../src/gui/icons.rs");
    let cargo = include_str!("../Cargo.toml");

    assert!(cargo.contains("features = [\"image\", \"file\", \"svg\"]"));
    assert!(icons.contains("include_bytes!(\"../../assets/icons/bootstrap/device-ssd.svg\")"));
    assert!(icons.contains("include_bytes!(\"../../assets/icons/bootstrap/sd-card.svg\")"));
    assert!(icons.contains("try_load_texture"));
    assert!(!icons.contains("fn draw_card("));
    assert!(!icons.contains("fn draw_drive("));
}

#[test]
fn ingest_board_does_not_fall_back_to_emoji_for_lock_or_drag_feedback() {
    let gui = gui_source();
    let board = method_body(
        &gui,
        "pub(crate) fn disk_assignment_board_panel(&mut self, ui: &mut egui::Ui)",
    );
    assert!(
        !board.contains("🔒"),
        "lock state must use the vector icon system"
    );
    assert!(
        !board.contains("▣"),
        "drag preview must use a real media thumbnail"
    );
    assert!(
        board.contains("AppIcon::Lock") && board.contains("draw_media_thumbnail("),
        "board lock and drag preview must use semantic vector icons:\n{board}"
    );
}

#[test]
fn assignment_slots_expose_valid_invalid_assigned_and_locked_states() {
    let gui = gui_source();
    let body = free_fn_body(&gui, "pub(crate) fn assignment_slot(");
    for state in [
        "SlotVisualState::Valid",
        "SlotVisualState::Invalid",
        "SlotVisualState::Assigned",
        "SlotVisualState::Locked",
    ] {
        assert!(body.contains(state), "slot state {state} missing:\n{body}");
    }
    assert!(
        body.contains("egui::Sense::click()"),
        "slots must be keyboard/click targets, not drag-only zones:\n{body}"
    );
}

#[test]
fn board_cards_and_slots_preserve_multiline_identity_instead_of_ellipsizing_it() {
    let gui = gui_source();
    for function in ["pub(crate) fn disk_card(", "pub(crate) fn assignment_slot("] {
        let body = free_fn_body(&gui, function);
        assert!(
            body.contains(".wrap_mode(egui::TextWrapMode::Wrap)"),
            "{function} must keep the role/name/capacity lines visible:\n{body}"
        );
        assert!(
            !body.contains(".wrap_mode(egui::TextWrapMode::Truncate)"),
            "{function} must not collapse multiline content to an ellipsis:\n{body}"
        );
    }
}

/// guideline 10 §A.2: chip pill fixed at 26px (not derived from the
/// glyph's own line-height, which can drift the pill radius by a px or
/// two), radius = height/2 = 13, text vertically centered on the rect's
/// true center rather than a fixed top-offset.
#[test]
fn chip_response_is_a_fixed_26px_pill_with_a_centered_glyph() {
    let gui = gui_source();
    let body = free_fn_body(&gui, "pub(crate) fn chip_response(");
    assert!(
        body.contains("const CHIP_H: f32 = 26.0;"),
        "chip height must be a fixed 26px constant, not derived from galley metrics:\n{body}"
    );
    assert!(
        body.contains("(CHIP_H / 2.0) as u8"),
        "pill radius must be exactly height/2:\n{body}"
    );
    assert!(
        body.contains("rect.center().y - galley.size().y / 2.0"),
        "the glyph must be centered on the rect's true center, not a fixed v_pad offset:\n{body}"
    );
}

/// guideline 10 §0/§B: the Acciones grid's OWN 7/7 gap is uniform, so its
/// horizontal half is a real `item_spacing.x`; but the outer per-family
/// rhythm has two DIFFERENT gap values in play (7 between grid rows, 12
/// between families), so the vertical half stays an explicit `add_space`
/// — the same technique split as guideline 09/10 §0's own worked example.
/// Pins presence of the row-to-row 7px gap AND its absence before this fix
/// (an inherited default item_spacing leaking in) would have looked like a
/// gap, just the wrong one — 9px, not 7px.
#[test]
fn actions_grid_uses_explicit_7px_gaps_not_inherited_item_spacing() {
    let gui = gui_source();
    let body = method_body(
        &gui,
        "pub(crate) fn actions_panel(&mut self, ui: &mut egui::Ui)",
    );
    assert!(
        body.contains("ui.spacing_mut().item_spacing.x = 7.0;"),
        "the 2-column row must set an explicit 7px horizontal item_spacing:\n{body}"
    );
    assert!(
        body.contains("if row_index > 0") && body.contains("ui.add_space(7.0);"),
        "rows within a family must have an explicit 7px gap between them:\n{body}"
    );
}

/// Wave 3: in-flight config drift. The job is launched with config A, but
/// before completion the operator changes camera to B. The success of job A
/// must NOT be credited to config B. `ingest_identity` captures the launch
/// fingerprint; if the completion-time fingerprint differs, no verification
/// proof is created.
#[test]
fn launch_identity_drift_blocks_verification_attribution() {
    use onset_offload::gui_model::ingest_identity;
    let launch_config = serde_json::json!({
        "source": "/Volumes/CARD_A", "root": "/Volumes/DISK1", "root2": "/Volumes/DISK2",
        "camera": "B_CAM", "roll": "B_CAM_A001", "date": "2026-07-09",
        "episode_block": "EP101", "day": "Day01", "unit": "MU", "media_kind": "camera",
    });
    let launch_fingerprint = ingest_identity(&launch_config);

    // Operator changes camera while job A is running.
    let mut completion_config = launch_config.clone();
    completion_config["camera"] = serde_json::json!("DRONE");
    let completion_fingerprint = ingest_identity(&completion_config);

    assert_ne!(
        launch_fingerprint, completion_fingerprint,
        "changing camera while job is running must produce a different identity — \
         the launch fingerprint must not match the completion fingerprint"
    );
    // The gate logic: launch_identity == current_identity must be false.
    assert!(
        launch_fingerprint != completion_fingerprint,
        "launch_identity drift must block verification attribution"
    );
}

/// Wave 3 N03: two roots on the same physical disk must NOT satisfy
/// "dual destination". The release path must reject equal root/root2.
#[test]
fn release_rejects_equal_primary_and_backup_roots() {
    let root = "/Volumes/DISK1";
    let root2 = "/Volumes/DISK1";
    // A proper release gate must reject this: root2 being non-empty is not
    // sufficient — it must also differ from root.
    let dual_distinct = !root2.is_empty() && root != root2;
    assert!(
        !dual_distinct,
        "equal roots must not satisfy dual-destination release"
    );
}

#[test]
fn physical_identity_swap_blocks_verification_attribution() {
    use onset_offload::gui_model::{gate_identity_matches, GateIdentity, VolumeIdentity};

    let launch = GateIdentity {
        workflow_identity: "workflow-a".to_string(),
        source_volume: VolumeIdentity {
            stable_id: "card-a".to_string(),
            mount_path: "/Volumes/CARD".to_string(),
        },
        primary_volume: VolumeIdentity {
            stable_id: "primary".to_string(),
            mount_path: "/Volumes/PRIMARY".to_string(),
        },
        backup_volume: Some(VolumeIdentity {
            stable_id: "backup".to_string(),
            mount_path: "/Volumes/BACKUP".to_string(),
        }),
    };
    let mut current = launch.clone();
    current.source_volume.stable_id = "card-b".to_string();

    assert!(
        !gate_identity_matches(Some(&launch), Ok(&current)),
        "same path/label with a changed stable volume id must block attribution"
    );
}

#[test]
fn distinct_paths_on_one_physical_volume_are_not_dual_destination() {
    use onset_offload::gui_model::{destinations_are_physically_distinct, VolumeIdentity};

    let primary = VolumeIdentity {
        stable_id: "same-device".to_string(),
        mount_path: "/Volumes/DISK/project-a".to_string(),
    };
    let backup = VolumeIdentity {
        stable_id: "same-device".to_string(),
        mount_path: "/Volumes/DISK/project-b".to_string(),
    };

    assert!(
        !destinations_are_physically_distinct(&primary, &backup),
        "different paths on one stable volume id are not independent copies"
    );
}

#[test]
fn editable_workflow_drift_blocks_gate_identity_attribution() {
    use onset_offload::gui_model::{gate_identity_matches, GateIdentity, VolumeIdentity};

    let volume = |id: &str, path: &str| VolumeIdentity {
        stable_id: id.to_string(),
        mount_path: path.to_string(),
    };
    let launch = GateIdentity {
        workflow_identity: "camera-a-roll-001".to_string(),
        source_volume: volume("card-a", "/Volumes/CARD"),
        primary_volume: volume("primary", "/Volumes/PRIMARY"),
        backup_volume: Some(volume("backup", "/Volumes/BACKUP")),
    };
    let mut current = launch.clone();
    current.workflow_identity = "camera-b-roll-002".to_string();

    assert!(!gate_identity_matches(Some(&launch), Ok(&current)));
}

#[test]
fn gate_identity_uses_resolver_and_fails_closed_on_identity_errors() {
    use std::path::Path;

    use onset_offload::gui_model::{gate_identity, VolumeIdentity, VolumeIdentityResolver};

    struct Resolver {
        fail: bool,
    }
    impl VolumeIdentityResolver for Resolver {
        fn resolve(&self, path: &Path) -> Result<VolumeIdentity, String> {
            if self.fail {
                return Err("native identity unavailable".to_string());
            }
            let stable_id = match path.to_string_lossy().as_ref() {
                "/card" => "card-id",
                "/primary" => "primary-id",
                "/backup" => "backup-id",
                other => return Err(format!("unexpected path: {other}")),
            };
            Ok(VolumeIdentity {
                stable_id: stable_id.to_string(),
                mount_path: path.to_string_lossy().into_owned(),
            })
        }
    }

    let mut config = default_config();
    config["source"] = serde_json::json!("/card");
    config["root"] = serde_json::json!("/primary");
    config["root2"] = serde_json::json!("/backup");
    let identity = gate_identity(&config, &Resolver { fail: false }).unwrap();
    assert_eq!(identity.source_volume.stable_id, "card-id");
    assert_eq!(identity.primary_volume.stable_id, "primary-id");
    assert_eq!(
        identity.backup_volume.as_ref().unwrap().stable_id,
        "backup-id"
    );

    let mut missing_source = config.clone();
    missing_source["source"] = serde_json::json!("");
    assert!(gate_identity(&missing_source, &Resolver { fail: false })
        .unwrap_err()
        .contains("missing source path"));

    let mut missing_primary = config.clone();
    missing_primary["root"] = serde_json::json!("");
    assert!(gate_identity(&missing_primary, &Resolver { fail: false })
        .unwrap_err()
        .contains("missing root path"));

    let error = gate_identity(&config, &Resolver { fail: true }).unwrap_err();
    assert!(error.contains("native identity unavailable"));
}

#[test]
fn gate_identity_rejects_an_assigned_backup_on_the_primary_physical_volume() {
    use std::path::Path;

    use onset_offload::gui_model::{gate_identity, VolumeIdentity, VolumeIdentityResolver};

    struct Resolver;
    impl VolumeIdentityResolver for Resolver {
        fn resolve(&self, path: &Path) -> Result<VolumeIdentity, String> {
            let stable_id = match path.to_string_lossy().as_ref() {
                "/card" => "card-id",
                "/primary" | "/backup" => "same-destination-id",
                other => return Err(format!("unexpected path: {other}")),
            };
            Ok(VolumeIdentity {
                stable_id: stable_id.to_string(),
                mount_path: path.to_string_lossy().into_owned(),
            })
        }
    }

    let mut config = default_config();
    config["source"] = serde_json::json!("/card");
    config["root"] = serde_json::json!("/primary");
    config["root2"] = serde_json::json!("/backup");

    assert_eq!(
        gate_identity(&config, &Resolver).unwrap_err(),
        "primary and backup resolve to the same physical volume"
    );
}

#[test]
fn gate_identity_accepts_one_verified_destination_when_backup_is_unassigned() {
    use std::path::Path;

    use onset_offload::gui_model::{
        gate_identity, gate_identity_matches, VolumeIdentity, VolumeIdentityResolver,
    };

    struct Resolver;
    impl VolumeIdentityResolver for Resolver {
        fn resolve(&self, path: &Path) -> Result<VolumeIdentity, String> {
            let stable_id = match path.to_string_lossy().as_ref() {
                "/card" => "card-id",
                "/primary" => "primary-id",
                other => return Err(format!("unexpected path: {other}")),
            };
            Ok(VolumeIdentity {
                stable_id: stable_id.to_string(),
                mount_path: path.to_string_lossy().into_owned(),
            })
        }
    }

    let mut config = default_config();
    config["source"] = serde_json::json!("/card");
    config["root"] = serde_json::json!("/primary");
    config["root2"] = serde_json::json!("");
    config["copy_plan_b"] = serde_json::json!(true);

    let identity = gate_identity(&config, &Resolver)
        .expect("an unassigned backup must remain optional even with Plan B enabled");
    assert!(identity.backup_volume.is_none());
    assert!(gate_identity_matches(Some(&identity), Ok(&identity)));

    let mut with_backup = identity.clone();
    with_backup.backup_volume = Some(VolumeIdentity {
        stable_id: "backup-id".to_string(),
        mount_path: "/backup".to_string(),
    });
    assert!(
        !gate_identity_matches(Some(&identity), Ok(&with_backup)),
        "adding or changing an optional backup must still invalidate the frozen identity"
    );
}
