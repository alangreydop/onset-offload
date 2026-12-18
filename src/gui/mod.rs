//! Native desktop app for Onset-Offload. This is a Rust egui surface over the
//! existing Rust engine modules: no HTML template, no WebView, no local UI
//! protocol. The dev `onset-offload server` remains available separately.
//!
//! Visual language: "Consola" — rediseño 2026-12
//! (`docs/decisions/0004-ui-redesign.md`): un solo titular de estado, un
//! recorrido visible de la tarjeta a sus copias, el panel de la Jornada a la
//! derecha y una barra inferior fija con la acción principal y el progreso
//! dentro. Portado de la propuesta aprobada (`propuesta/`, generador
//! `herramientas/dibujo.py`). Divergencias documentadas en 0004 y en el
//! ledger de la Mission.

use std::time::{Duration, Instant};

use eframe::egui::{self, Color32, RichText, Stroke};
use serde_json::{json, Value};

use crate::{
    bookmarks,
    gui_model::{
        apply_preset_id, assign_destination, assign_source_for, assignment_conflict,
        camera_choices, close_policy, disk_assignment_board_model, effective_destination_path,
        ingest_policy, location_role_pure, locations_signature, push_path_history,
        resolve_path_commit, AssignmentConflict, DiskAssignmentBoardModel, DiskCardState, DiskRole,
        GateIdentity, NativeAction, Plan, Progress, ProjectForm, LOCATION_REFRESH_INTERVAL,
    },
    server::{
        config::{load_config, presets, save_config},
        paths::{list_storage_locations, normalize_destination_path, NativeVolumeIdentityResolver},
        runner::{
            cancel_queued, card_intake_cmd, engine_job, enqueue_or_start, get_job, plan_response,
            queued_jobs, run_sync, running_job_id, EnqueueResult, SYNC_TIMEOUT_SECONDS,
        },
    },
    strings::{tr, trf},
};

mod fonts;
mod icons;
mod jobs;
mod motion;
mod panels;
mod release;
mod settings;
mod state;
mod stop;
mod theme;
mod widgets;
mod window;

pub(crate) use fonts::*;
pub(crate) use icons::*;
pub(crate) use jobs::*;
pub(crate) use motion::*;
pub(crate) use state::*;
pub(crate) use theme::*;
pub(crate) use widgets::*;

const WINDOW_SIZE: [f32; 2] = [1440.0, 900.0];
const WINDOW_MIN_SIZE: [f32; 2] = [1024.0, 700.0];
const JOB_POLL_INTERVAL: Duration = Duration::from_secs(1);
/// "Accesos Rápidos" cap (design v3 README §Columna 1 — Volúmenes): "máx. 4,
/// más reciente primero, dedupe".
const MAX_PATH_HISTORY: usize = 4;

/// Atajos aprobados en la propuesta 2026-12: ⌘↩ volcar y ⌘. detener (siempre
/// por la confirmación habitual). Liberar y deshacer NO tienen atajo: exigen
/// mantener pulsado 1,2 s y eso no se salta con teclado. El enum es
/// exhaustivo a propósito — añadir una variante rompe la prueba
/// `shortcuts_map_to_exactly_ingest_and_stop`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum ShortcutAction {
    Ingest,
    Stop,
}

/// Consume los atajos globales del frame, si los hubo. Vive aquí (y no en un
/// widget) porque es una orden de la app, no de un control.
pub(crate) fn shortcut_from_input(ctx: &egui::Context) -> Option<ShortcutAction> {
    let ingest = egui::KeyboardShortcut::new(egui::Modifiers::COMMAND, egui::Key::Enter);
    let stop = egui::KeyboardShortcut::new(egui::Modifiers::COMMAND, egui::Key::Period);
    ctx.input_mut(|i| {
        if i.consume_shortcut(&ingest) {
            return Some(ShortcutAction::Ingest);
        }
        if i.consume_shortcut(&stop) {
            return Some(ShortcutAction::Stop);
        }
        None
    })
}

pub fn run_app(_host: &str, _port: u16) -> Result<(), String> {
    // Aplica el idioma UNA vez al arrancar (ONSET_LANG env, si no
    // config["lang"], si no español). `init_lang` existía
    // pero nadie lo llamaba, así que cambiar el idioma no hacía nada.
    crate::strings::init_lang(&crate::server::config::load_config());
    // La ventana recuerda su tamaño entre sesiones (spec 0004 req. 9): lo
    // recordado, si hay y es saneado; si no, el tamaño por defecto.
    let initial_size = window::window_state_path()
        .and_then(|path| window::load_window_size(&path))
        .unwrap_or(WINDOW_SIZE);
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(crate::branding::app_name())
            .with_inner_size(initial_size)
            .with_min_inner_size(WINDOW_MIN_SIZE),
        ..Default::default()
    };
    let app_name = crate::branding::app_name();
    eframe::run_native(
        &app_name,
        options,
        Box::new(|cc| {
            configure_style(&cc.egui_ctx);
            // Apple typography (HIG): SF Pro for UI text, SF Mono for the
            // engine log, New York registered for reading surfaces. Loaded
            // from the system at runtime (the license forbids bundling);
            // silently keeps egui's builtin fonts when unavailable.
            fonts::install_fonts(&cc.egui_ctx);
            // thumbnails in the "Revisión de clips" panel are
            // loaded via `egui::Image` from disk paths (the JPGs the report
            // already generates) - registered once here, never per-frame.
            egui_extras::install_image_loaders(&cc.egui_ctx);
            Ok(Box::new(NativeApp::new()))
        }),
    )
    .map_err(|err| err.to_string())
}

#[cfg(test)]
mod tests;
