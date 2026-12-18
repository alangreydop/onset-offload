//! Card Release Gate — the safety core in one reviewable file: the
//! cached checklist re-check, the readiness predicates and the release
//! action. The gate NEVER clears while faltas or avisos remain.
//!
//! Rediseño 2026-12 (`docs/decisions/0004-ui-redesign.md`): el control de
//! cabecera y la franja de seguridad desaparecieron; el titular de estado
//! lleva el hold de liberación (`headline_extra` en `panels.rs`) y la
//! pastilla de protegida. Las condiciones no cambian: `release_ready` y
//! `release_card` siguen siendo la única puerta.

use super::*;

impl NativeApp {
    /// Recompute whether the Card Release Gate checklist currently allows
    /// release (see `release_gate_clear` field doc). Read-only file walk —
    /// callers must gate this behind a timer or a job-settle event, never
    /// call it from a per-frame render path.
    pub(crate) fn refresh_release_gate_clear(&mut self) {
        let root = normalize_destination_path(&self.text_value("root"));
        if root.trim().is_empty() {
            self.release_gate_clear = false;
            return;
        }
        let mut roots = vec![std::path::PathBuf::from(root)];
        let root2 = normalize_destination_path(&self.text_value("root2"));
        if !root2.trim().is_empty() {
            roots.push(std::path::PathBuf::from(root2));
        }
        let Ok(shootday) = crate::workflow::shootday_slug(
            &self.text_value("date"),
            &self.text_value("episode_block"),
            &self.text_value("day"),
            &self.text_value("unit"),
        ) else {
            self.release_gate_clear = false;
            return;
        };
        let layout = crate::project::Project::load(&crate::project::project_path()).layout;
        let (faltas, avisos) =
            crate::release_check::release_check_findings(&layout, &roots, &shootday);
        self.release_gate_clear = crate::gui_model::release_gate_clear(&faltas, &avisos);
    }

    pub(crate) fn release_verified(&self) -> bool {
        // B05: la copia solo cuenta como verificada para la identidad EXACTA
        // que se ingirió. Cambiar cámara/roll/jornada/fuente/roots — directo
        // o vía preset — hace que la huella actual difiera de la capturada al
        // verificar, y el gate se cierra sin depender de resets dispersos.
        let current = self.current_gate_identity();
        let identity_intact = current
            .as_ref()
            .map(|identity| self.verified_identity.as_ref() == Some(identity))
            .unwrap_or(false);
        // `gate_identity` fails closed when either native ID is unavailable
        // or both destination folders live on the same physical filesystem.
        self.copy_verified && identity_intact
    }

    pub(crate) fn release_ready(&self) -> bool {
        self.route_ready()
            && !self.is_job_running()
            && self.release_verified()
            && self.release_gate_clear
    }

    pub(crate) fn release_card(&mut self) {
        if !self.release_ready() {
            self.set_status(StatusTone::Warn, tr("gate.blocked_status"));
            self.append_log_line(tr("gate.blocked_log"));
            return;
        }
        self.released = true;
        self.set_status(StatusTone::Ok, tr("gate.released_status"));
        self.append_log_line(tr("gate.released_log"));
    }
}
