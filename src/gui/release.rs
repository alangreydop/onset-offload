//! Card Release Gate — the safety core in one reviewable file: the
//! cached checklist re-check, the readiness predicates, the release
//! action, and the header control + full-width safety strip that
//! surface it. The gate NEVER clears while faltas or avisos remain.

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

    /// Header-right gate control: bloqueado (fail pill) / listo (ok button,
    /// held to confirm) / liberado (neutral pill). The full-width safety strip below
    /// the header carries the matching explanatory sentence.
    pub(crate) fn gate_control(&mut self, ui: &mut egui::Ui) {
        if self.released {
            egui::Frame::new()
                .fill(SURFACE_3())
                .corner_radius(egui::CornerRadius::same(255))
                .inner_margin(egui::Margin::symmetric(14, 7))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        let (icon, _) =
                            ui.allocate_exact_size(egui::vec2(13.0, 13.0), egui::Sense::hover());
                        draw_app_icon(ui.painter(), icon, AppIcon::Verify, OK());
                        ui.add_space(4.0);
                        ui.label(sf_text(
                            tr("gate.released_pill"),
                            13.0,
                            WEIGHT_SEMIBOLD,
                            TEXT_SOFT(),
                        ));
                    });
                });
            return;
        }
        let ready = self.release_ready();
        if ready {
            // Design v2: the release button is 13/700, distinct from every
            // other secondary button's 600 — the single most safety-
            // critical action in the app earns the heaviest available weight.
            // Held, not clicked: the next thing that happens to a released
            // card is that someone formats it.
            if hold_button(
                ui,
                "release_card",
                tr("gate.release_button"),
                OK(),
                Color32::from_rgb(0x04, 0x21, 0x0d),
                150.0,
            ) {
                self.release_card();
            }
        } else {
            egui::Frame::new()
                .fill(SURFACE_3())
                .corner_radius(egui::CornerRadius::same(255))
                .inner_margin(egui::Margin::symmetric(14, 7))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        let (lock, _) =
                            ui.allocate_exact_size(egui::vec2(13.0, 14.0), egui::Sense::hover());
                        draw_app_icon(ui.painter(), lock, AppIcon::Lock, ACCENT());
                        ui.label(sf_text(
                            tr("gate.locked_pill"),
                            13.0,
                            WEIGHT_SEMIBOLD,
                            TEXT_SOFT(),
                        ));
                    });
                })
                .response
                .on_hover_text(tr("gate.locked_help"));
        }
    }

    /// Full-width Card Release Gate safety strip. Present until liberated;
    /// disappears afterwards (the header pill still confirms the release).
    /// Design v3 (README §Casing, corrected from guideline 07 §A5/§B4): the
    /// "Card Release Gate" prefix is Title Case, not uppercase+tracked — the
    /// uppercase treatment was the earlier (wrong) reading of Apple's own
    /// convention, corrected after cross-checking real screenshots. Still
    /// two typographic tiers (11/700 prefix, 12/500 message) separating the
    /// WHAT (this is the gate) from the WHY, baseline-aligned, 10px gap.
    pub(crate) fn gate_strip(&self, ui: &mut egui::Ui) {
        if self.released {
            return;
        }
        let ready = self.release_ready();
        let (color, message) = if ready {
            (OK(), tr("gate.strip_ready"))
        } else {
            (ACCENT(), tr("gate.strip_not_ready"))
        };
        egui::Frame::new()
            .fill(tint(color, 20))
            .stroke(Stroke::new(1.0_f32, tint(color, 51)))
            .inner_margin(egui::Margin::symmetric(20, 8))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.vertical_centered(|ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(sf_text(tr("gate.strip_prefix"), 12.0, WEIGHT_BOLD, color));
                        ui.add_space(10.0);
                        ui.label(sf_text(message, 12.0, WEIGHT_MEDIUM, color));
                    });
                });
            });
    }
}
