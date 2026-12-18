//! Offload workspace. Media selection adapts to the available width.
//! The footer stays visible while the workspace and journal scroll independently.

#![cfg_attr(test, allow(dead_code))]

use super::*;

pub(crate) const HEADER_H: f32 = 48.0;
pub(crate) const FOOTER_PAD_Y: f32 = 12.0;
pub(crate) const ASIDE_W: f32 = 296.0;
const MAIN_PAD_TOP: f32 = 20.0;
const MAIN_PAD_SIDE: f32 = 24.0;
const MAIN_PAD_BOTTOM: f32 = 16.0;
const MAIN_GAP: f32 = 20.0;

/// El panel de la Jornada vive a la derecha cuando hay sitio; en ventanas
/// estrechas se abre como superposición desde el botón de la cabecera.
pub(crate) fn use_wide_aside(width: f32, height: f32) -> bool {
    width >= 1200.0 && height >= 750.0
}

enum BoardAction {
    Assign { role: DiskRole, card: DiskCardState },
    Clear(DiskRole),
    ChoosePath { path: String, project_path: String },
    ShowConflict(AssignmentConflict),
}

struct RouteLayout {
    height: f32,
    tile: bool,
}

/// Lo que se puede soltar sobre una ficha del recorrido: el disco
/// arrastrado o seleccionado y, si lo hay, el conflicto que provoca.
struct BoardDrop<'a> {
    required_bytes: Option<u64>,
    candidate: Option<&'a DiskCardState>,
    conflict: Option<AssignmentConflict>,
}

/// Distinguishes a missing route from a configured route that needs physical
/// media attention. Both required cards can be present while the board is not
/// ready (disconnected, identity unknown, duplicate device, or no space).
pub(crate) fn required_board_roles_assigned(board: &DiskAssignmentBoardModel) -> bool {
    board.source.card.is_some() && board.primary.card.is_some()
}

pub(crate) fn route_endpoint_color(slot: &crate::gui_model::AssignmentSlotState) -> Color32 {
    match slot.card.as_ref() {
        Some(card) if card.connected && slot.conflict.is_none() => ACCENT(),
        Some(_) => WARN(),
        None => MUTED(),
    }
}

pub(crate) fn actionable_log_hint(log: &str) -> Option<&'static str> {
    let lower = log.to_lowercase();
    let has = |words: &[&str]| words.iter().any(|word| lower.contains(word));
    if has(&["ffmpeg", "ffprobe"]) && has(&["missing", "no encuentro", "cannot find"]) {
        Some(tr("solution.helpers_missing"))
    } else if has(&[
        "no space",
        "not enough space",
        "does not fit",
        "espacio insuficiente",
        "sin espacio",
        "no cabe",
    ]) {
        Some(tr("solution.no_space"))
    } else if has(&["read-only", "solo lectura"]) {
        Some(tr("solution.read_only"))
    } else if has(&[
        "source read unstable",
        "source roll fails",
        "source roll no",
    ]) {
        Some(tr("solution.card_unreliable"))
    } else if has(&["lectura del origen fallida"]) {
        Some(tr("solution.card_read"))
    } else if has(&["existe distinto"]) {
        Some(tr("solution.other_file"))
    } else if has(&["usa --force", "use --force"]) {
        Some(tr("solution.reports_exist"))
    } else if has(&["mismatch", "incomplete at", "incompleto en"]) {
        Some(tr("solution.copy_differs"))
    } else if (lower.contains("source") && has(&["missing", "does not exist", "no existe"]))
        || lower.contains("source no existe")
    {
        Some(tr("solution.source_missing"))
    } else if has(&[
        "input/output error",
        "device not configured",
        "no such file or directory",
    ]) {
        Some(tr("solution.disk_gone"))
    } else {
        None
    }
}

/// Nombre de volumen de una ruta (`/Volumes/CARD/x` → `CARD`): el titular y
/// el recorrido hablan de discos, no de monturas.
fn volume_name(path: &str) -> String {
    path.split("/Volumes/")
        .nth(1)
        .and_then(|rest| rest.split('/').next())
        .unwrap_or(path)
        .to_string()
}

/// Keep the engine line (including both hashes) in the log. Surface the
/// affected clip and recovery steps first, retaining unrecognised causes.
fn failure_summary(reason: Option<&str>, hint: Option<&str>) -> String {
    if let Some(line) = reason.and_then(|r| r.lines().find(|line| line.contains("VERIFY MISMATCH")))
    {
        let prefix = line.trim_start_matches("ERROR:").trim();
        if let Some((path, _)) = prefix.split_once(": VERIFY MISMATCH") {
            if let Some(name) = path.rsplit(['/', '\\']).next().filter(|s| !s.is_empty()) {
                return trf("guide.mismatch", &[("file", name)]);
            }
        }
        return tr("solution.copy_differs").into();
    }
    hint.or(reason)
        .unwrap_or_else(|| tr("hero.fail_sub"))
        .into()
}

/// A bounded, keyboard-readable summary. The full path is available even
/// when two volumes share the same visible prefix.
fn summary_cell(ui: &mut egui::Ui, caption: &str, value: &str, detail: &str) {
    ui.spacing_mut().item_spacing.y = SPACE_1;
    ui.add(egui::Label::new(sf_text(caption, TYPE_SMALL, WEIGHT_MEDIUM, MUTED())).truncate());
    let response = ui.add(
        egui::Label::new(sf_text(value, TYPE_BODY, WEIGHT_SEMIBOLD, TEXT()))
            .truncate()
            .selectable(false)
            .sense(egui::Sense::focusable_noninteractive()),
    );
    if response.has_focus() {
        focus_ring(ui.painter(), response.rect);
        response.show_tooltip_text(detail);
    } else {
        response.on_hover_text(detail);
    }
}

impl eframe::App for NativeApp {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        sync_appearance(ctx, &self.text_value("appearance"));
        // Atajos globales (spec 0004 req. 8): ⌘↩ volcar, ⌘. detener. El
        // detener pasa SIEMPRE por la confirmación habitual (`request_stop`).
        if let Some(action) = shortcut_from_input(ctx) {
            match action {
                ShortcutAction::Ingest => self.hero_primary(),
                ShortcutAction::Stop => {
                    if self.current_job_id.is_some() {
                        self.request_stop();
                    }
                }
            }
        }
        self.remember_window_size(ctx);
        if ctx.input(|i| i.viewport().close_requested()) {
            let should_close = close_policy(
                crate::server::runner::any_job_running(),
                !crate::server::runner::queued_jobs().is_empty(),
                confirm_close_with_job,
            );
            if !should_close {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            } else if let (Some(path), Some(size)) = (
                window::window_state_path(),
                self.window_pending.or(self.window_remembered),
            ) {
                let _ = window::save_window_size(&path, size);
            }
        }
        if self.jornada_overlay && ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.jornada_overlay = false;
        }
        self.refresh_locations_if_due();
        self.poll_job_if_due();
        ctx.request_repaint_after(Duration::from_millis(500));
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(BG_0())
                    .inner_margin(egui::Margin::same(0)),
            )
            .show_inside(ui, |ui| {
                let total = ui.available_size();
                let wide = use_wide_aside(total.x, total.y);
                // Cabecera fija arriba; el pie se acopla después (queda fijo
                // abajo), la Jornada a la derecha y el resto es la columna
                // central, que desplaza.
                egui::Panel::top("header")
                    .frame(panel_frame_header())
                    .show_inside(ui, |ui| {
                        ui.set_width(ui.available_width());
                        self.header(ui, !wide);
                    });
                egui::Panel::bottom("footer")
                    .frame(self.footer_frame())
                    .show_inside(ui, |ui| {
                        ui.set_width(ui.available_width());
                        self.footer(ui);
                    });
                if wide {
                    self.jornada_overlay = false;
                    egui::Panel::right("jornada")
                        .frame(self.aside_frame())
                        .resizable(false)
                        .exact_size(ASIDE_W)
                        .show_inside(ui, |ui| {
                            egui::ScrollArea::vertical()
                                .id_salt("jornada_scroll")
                                .auto_shrink([false, false])
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.spacing_mut().item_spacing.y = 4.0;
                                    self.journal_aside(ui);
                                });
                        });
                }
                let viewport_h = ui.available_height();
                egui::ScrollArea::vertical()
                    .id_salt("main_body_scroll")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        self.main_column(ui, viewport_h, !wide);
                    });
            });
        self.jornada_overlay(ui);
        self.undo_modal(ui.ctx());
    }
}

/// See `NativeApp::hero_face`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum HeroFace {
    Button,
    Copying,
    Verified,
}

impl NativeApp {
    fn footer_frame(&self) -> egui::Frame {
        egui::Frame::new()
            .fill(BAR())
            .inner_margin(egui::Margin::symmetric(SPACE_5 as i8, FOOTER_PAD_Y as i8))
    }

    fn aside_frame(&self) -> egui::Frame {
        egui::Frame::new().fill(BAR()).inner_margin(egui::Margin {
            top: MAIN_PAD_TOP as i8,
            bottom: MAIN_PAD_TOP as i8,
            left: 20,
            right: 20,
        })
    }

    /// La acción principal, idéntica a la del clic del héroe: el atajo ⌘↩ no
    /// abre un camino nuevo — si la ruta no está lista o un job de fondo la
    /// bloquea, no hace nada (el botón estaría deshabilitado).
    fn hero_primary(&mut self) {
        let board =
            disk_assignment_board_model(&self.config, &self.locations, &self.path_overrides);
        if self.jornada_overlay
            || self.pending_undo.is_some()
            || !(self.route_ready() && board.is_ready())
        {
            return;
        }
        self.run_action(NativeAction::Ingest);
    }

    /// Memoria de tamaño de ventana (spec 0004 req. 9): escribe al parar el
    /// arrastre (500ms sin cambio), nunca en cada frame.
    fn remember_window_size(&mut self, ctx: &egui::Context) {
        let Some(size) = ctx
            .input(|i| i.viewport().inner_rect)
            .map(|rect| window::clamp_window_size([rect.width(), rect.height()]))
        else {
            return;
        };
        if self.window_remembered == Some(size) {
            self.window_pending = None;
            return;
        }
        if self.window_pending != Some(size) {
            self.window_pending = Some(size);
            self.window_pending_at = Instant::now();
            return;
        }
        if self.window_pending_at.elapsed() >= Duration::from_millis(500) {
            if let Some(path) = window::window_state_path() {
                let _ = window::save_window_size(&path, size);
            }
            self.window_remembered = Some(size);
            self.window_pending = None;
        }
    }

    /// Cabecera de marca: símbolo + nombre, lectura de identidad y preset.
    /// Sin pastillas de estado ni control de gate: el titular los lleva.
    pub(crate) fn header(&mut self, ui: &mut egui::Ui, mini: bool) {
        ui.scope(|ui| {
            ui.set_height(HEADER_H);
            ui.horizontal_centered(|ui| {
                let symbol_rect = brand_symbol_rect(ui, 27.0);
                draw_brand_symbol(ui.painter(), symbol_rect, TEXT(), true);
                ui.add_space(SPACE_2);
                ui.label(sf_text(
                    crate::branding::app_name(),
                    TYPE_BODY,
                    WEIGHT_SEMIBOLD,
                    TEXT(),
                ));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    self.header_preset_picker(ui);
                    ui.add_space(SPACE_3);
                    if mini {
                        if ui
                            .add(styled_button(
                                tr("panel.journal"),
                                ButtonTone::Solid,
                                0.0,
                                WEIGHT_MEDIUM,
                            ))
                            .clicked()
                        {
                            self.jornada_overlay = !self.jornada_overlay;
                        }
                        ui.add_space(SPACE_3);
                    }
                    if ui.available_width() >= 280.0 {
                        self.identity_readout(ui);
                    }
                });
            });
            // Hairline de la junta con el cuerpo.
            let rect = ui.max_rect();
            ui.painter().line_segment(
                [
                    egui::pos2(rect.left(), rect.bottom()),
                    egui::pos2(rect.right(), rect.bottom()),
                ],
                hairline_stroke(),
            );
        });
    }

    fn header_preset_picker(&mut self, ui: &mut egui::Ui) {
        let selected = self.text_value("preset");
        let presets = self.presets.clone();
        let active_label = presets
            .iter()
            .find(|preset| preset.get("id").and_then(Value::as_str) == Some(&selected))
            .map(|preset| self.preset_label(preset))
            .unwrap_or_else(|| tr("route.preset_none").to_string());
        ui.spacing_mut().icon_width = 16.0;
        egui::ComboBox::from_id_salt("header_preset")
            .selected_text(active_label)
            .width(190.0)
            .truncate()
            .icon(|_ui, rect, _visuals, _open| draw_dual_chevron(_ui.painter(), rect))
            .show_ui(ui, |ui| {
                for preset in &presets {
                    let id = preset.get("id").and_then(Value::as_str).unwrap_or("");
                    let label = self.preset_label(preset);
                    if ui.selectable_label(id == selected, &label).clicked() && id != selected {
                        self.config = apply_preset_id(self.config.clone(), id);
                        self.set_status(
                            StatusTone::Idle,
                            trf("journal.preset_applied", &[("label", &label)]),
                        );
                        self.save_current_config();
                        self.maybe_invalidate_plan();
                    }
                }
            });
    }

    /// `2026-07-04 · EP101 · Day01 · MU` — derivado de los campos de
    /// identidad, nunca editado desde aquí. El roll vive en la Jornada.
    pub(crate) fn identity_readout(&self, ui: &mut egui::Ui) {
        let ident = format!(
            "{} · {} · {} · {}",
            self.text_value("date"),
            self.text_value("episode_block"),
            self.text_value("day"),
            self.text_value("unit"),
        );
        ui.add(egui::Label::new(RichText::new(ident).size(TYPE_SMALL).color(MUTED())).truncate());
    }

    /// Columna central: titular, avisos, cola, recorrido, otros discos y
    /// pliegues anclados al pie cuando hay sitio.
    fn main_column(&mut self, ui: &mut egui::Ui, viewport_h: f32, mini: bool) {
        let pad = if mini { 20.0 } else { MAIN_PAD_SIDE };
        ui.horizontal(|ui| {
            ui.add_space(pad);
            ui.vertical(|ui| {
                ui.set_width((ui.available_width() - pad).max(1.0));
                ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
                ui.add_space(if mini { 14.0 } else { MAIN_PAD_TOP });
                let gap = if mini { 14.0 } else { MAIN_GAP };
                self.headline(ui);
                if !self.is_job_running()
                    && !self.released
                    && !self.status.is_empty()
                    && !self.release_verified()
                    && matches!(self.status_tone(), StatusTone::Idle | StatusTone::Ok)
                {
                    ui.add_space(SPACE_2);
                    ui.add(
                        egui::Label::new(
                            RichText::new(&self.status).size(TYPE_SMALL).color(MUTED()),
                        )
                        .wrap(),
                    );
                }
                ui.add_space(gap);
                self.notice_row(ui);
                self.queue_strip(ui);
                self.route(ui, viewport_h, mini);
                ui.add_space(gap);
                self.others_row(ui);
                ui.add_space(SPACE_3);
                ui.add_space(SPACE_2);
                self.folds(ui);
                ui.add_space(MAIN_PAD_BOTTOM);
            });
            ui.add_space(pad);
        });
    }

    /// El único titular de estado (spec 0004 req. 1): icono + 26/600 +
    /// subtítulo 15, y a la derecha lo que el estado manda (tiempo/velocidad,
    /// «Ver registro», liberar con hold o la pastilla de protegida).
    fn headline(&mut self, ui: &mut egui::Ui) {
        let facts = self.headline_facts();
        let shape = headline_state(&facts);
        let source = if facts.copying {
            self.active_route
                .as_ref()
                .map(|r| volume_name(&r.source))
                .filter(|n| !n.is_empty())
                .unwrap_or_else(|| tr("label.card_fallback").into())
        } else if facts.failed && self.failed_source.is_some() {
            volume_name(self.failed_source.as_deref().unwrap_or_default())
        } else {
            volume_name(&self.text_value("source"))
        };
        let destination_count = ["root", "root2"]
            .iter()
            .map(|key| self.text_value(key))
            .filter(|path| !path.trim().is_empty())
            .count();
        let board =
            disk_assignment_board_model(&self.config, &self.locations, &self.path_overrides);
        let title = match shape.title_key {
            "hero.empty_title" if required_board_roles_assigned(&board) => {
                tr("guide.blocked").to_string()
            }
            "hero.empty_title" if board.source.card.is_some() => {
                tr("guide.destination").to_string()
            }
            "hero.ready_title" => trf(shape.title_key, &[("source", &source)]),
            "hero.copy_title" => trf(shape.title_key, &[("source", &source)]),
            "hero.fail_title" => trf(shape.title_key, &[("source", &source)]),
            "hero.verified_title" => trf(
                shape.title_key,
                &[
                    ("source", &source),
                    ("disks", &destination_count.to_string()),
                ],
            ),
            _ => tr(shape.title_key).to_string(),
        };
        let subtitle = match shape.sub_key {
            "hero.empty_sub" if required_board_roles_assigned(&board) => {
                tr("hero.resolve_route_issues").to_string()
            }

            "hero.fail_sub" => match &self.ingest_outcome {
                Some(IngestOutcome::Failed { reason, hint }) => {
                    failure_summary(reason.as_deref(), *hint)
                }
                _ => tr(shape.sub_key).to_string(),
            },
            _ => tr(shape.sub_key).to_string(),
        };
        let (icon, color) = match (shape.icon, shape.tone) {
            (HeadIcon::SdCard, HeadlineTone::Neutral) => (AppIcon::MediaCard, MUTED()),
            (HeadIcon::SdCard, _) => (AppIcon::MediaCard, ink(ACCENT())),
            (HeadIcon::Lock, _) => (AppIcon::Lock, ink(ACCENT())),
            (HeadIcon::Warning, HeadlineTone::Fail) => (AppIcon::Warning, ink(FAIL())),
            (HeadIcon::Warning, _) => (AppIcon::Warning, ink(WARN())),
            (HeadIcon::ShieldCheck, _) => (AppIcon::ShieldCheck, ink(OK())),
        };
        ui.horizontal_top(|ui| {
            let (icon_rect, _) =
                ui.allocate_exact_size(egui::vec2(26.0, 26.0), egui::Sense::hover());
            draw_app_icon(ui.painter(), icon_rect, icon, color);
            ui.add_space(SPACE_3);
            ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
                let reserve = if facts.copying || facts.verified {
                    248.0
                } else if facts.failed {
                    136.0
                } else {
                    0.0
                };
                ui.set_width((ui.available_width() - reserve).max(1.0));
                ui.add(
                    egui::Label::new(sf_text(title, TYPE_HEADLINE, WEIGHT_SEMIBOLD, TEXT())).wrap(),
                );
                ui.add_space(SPACE_1);
                ui.add(
                    egui::Label::new(
                        RichText::new(subtitle)
                            .size(if facts.failed { TYPE_BODY } else { TYPE_SMALL })
                            .color(MUTED()),
                    )
                    .wrap(),
                );
            });
            if facts.copying || facts.failed || facts.verified {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::TOP), |ui| {
                    self.headline_extra(ui, &facts);
                });
            }
        });
    }

    fn headline_extra(&mut self, ui: &mut egui::Ui, facts: &HeadlineFacts) {
        if facts.copying {
            if let Some(progress) = &self.current_progress {
                ui.with_layout(egui::Layout::top_down(egui::Align::Max), |ui| {
                    ui.label(sf_text(
                        trf("hero.time_left", &[("eta", &progress.eta_label())]),
                        TYPE_HEADLINE,
                        WEIGHT_SEMIBOLD,
                        TEXT(),
                    ));
                    let mut parts = vec![progress.mbps_label()];
                    if progress.file_count > 0 {
                        parts.push(trf(
                            "hero.file_count",
                            &[
                                ("n", &progress.file_index.to_string()),
                                ("total", &progress.file_count.to_string()),
                            ],
                        ));
                    }
                    ui.label(
                        RichText::new(parts.join(", "))
                            .size(TYPE_SMALL)
                            .color(MUTED()),
                    );
                });
            }
            return;
        }
        if facts.failed {
            if ui
                .add(styled_button(
                    tr("hero.see_log"),
                    ButtonTone::Solid,
                    0.0,
                    WEIGHT_MEDIUM,
                ))
                .clicked()
            {
                self.fold_log_open = true;
                self.reveal_log = true;
            }
            return;
        }
        if facts.verified && !facts.released {
            if self.release_ready() {
                let fired = hold_button(
                    ui,
                    "release_hold_headline",
                    tr("gate.release_button"),
                    OK_FILL(),
                    ACCENT_INK,
                    220.0,
                );
                if fired {
                    self.release_card();
                }
            } else {
                // Verificado pero el gate mande: la pastilla lo dice y el
                // subtítulo lleva el motivo (gate.strip_not_ready).
                status_icon_chip(ui, AppIcon::Lock, tr("gate.locked_pill"), WARN());
            }
        }
    }

    /// Avisos que NO son el estado del titular: la tarjeta anterior fallida
    /// y los avisos/errores sueltos (gate bloqueado, preset, etc.). El
    /// motivo de un volcado fallido o detenido ya vive en el titular.
    fn notice_row(&mut self, ui: &mut egui::Ui) {
        let facts = self.headline_facts();
        let mut painted = false;
        if let Some(source) = self.failed_before.clone() {
            let text = trf("hero.failed_before", &[("source", &source)]);
            if notice_box(ui, FAIL(), &text, Some(tr("hero.dismiss"))) {
                self.failed_before = None;
            }
            painted = true;
        }
        if !facts.failed && !facts.stopped {
            if let Some((tone, text)) = self.notice() {
                let color = if tone == StatusTone::Fail {
                    FAIL()
                } else {
                    WARN()
                };
                if notice_box(ui, color, &text, None) {
                    self.fold_log_open = true;
                    self.reveal_log = true;
                }
                painted = true;
            }
        }
        if painted {
            ui.add_space(SPACE_2);
        }
    }

    fn queue_strip(&mut self, ui: &mut egui::Ui) {
        if queued_jobs().is_empty() {
            return;
        }
        self.queue_panel(ui);
        ui.add_space(SPACE_2);
    }

    /// Branch only when both the media name and capacity fit beside each other.
    fn route(&mut self, ui: &mut egui::Ui, viewport_h: f32, mini: bool) {
        let board =
            disk_assignment_board_model(&self.config, &self.locations, &self.path_overrides);
        let locked = self.is_job_running();
        let required_bytes = self
            .current_plan
            .as_ref()
            .and_then(|plan| plan.source_gb)
            .map(|gb| (gb * 1_073_741_824.0).ceil() as u64);
        let candidate = (!locked)
            .then(|| self.active_board_candidate(&board))
            .flatten();
        let height = if viewport_h < 410.0 {
            60.0
        } else if mini || viewport_h < 650.0 {
            72.0
        } else {
            84.0
        };
        let mut action = None;
        let width = ui.available_width();
        let split = width >= 840.0 && viewport_h >= 580.0;
        let frame = egui::Frame::new()
            .fill(SURFACE_1())
            .stroke(hairline_stroke())
            .corner_radius(egui::CornerRadius::same(RADIUS_CONTROL));
        let mut render = |ui: &mut egui::Ui, role, height| {
            let conflict = candidate
                .as_ref()
                .and_then(|card| assignment_conflict(&board, card, role, required_bytes));
            let picked = self.route_card(
                ui,
                role,
                &board,
                BoardDrop {
                    required_bytes,
                    candidate: candidate.as_ref(),
                    conflict,
                },
                locked,
                RouteLayout {
                    height,
                    tile: split,
                },
            );
            action = action.take().or(picked);
        };
        if split {
            let gap = 64.0;
            let source_w = ((width - gap) * 0.36).round();
            let target_w = width - gap - source_w;
            let h = if mini { 100.0 } else { 112.0 };
            let start = ui.next_widget_position();
            let mut tile = |pos, w, role, h| {
                let mut col = ui.new_child(
                    egui::UiBuilder::new()
                        .max_rect(egui::Rect::from_min_size(pos, egui::vec2(w, h)))
                        .layout(egui::Layout::top_down(egui::Align::Min)),
                );
                frame.show(&mut col, |ui| render(ui, role, h)).response.rect
            };
            let source = tile(start, source_w, DiskRole::Source, h * 2.0 + 16.0);
            let primary = tile(
                start + egui::vec2(source_w + gap, 0.),
                target_w,
                DiskRole::Primary,
                h,
            );
            let backup = tile(
                primary.left_bottom() + egui::vec2(0., 14.),
                target_w,
                DiskRole::Backup,
                h,
            );
            ui.advance_cursor_after_rect(source.union(primary).union(backup));
            // Endpoints show assignment, never verification.
            let origin = source.right_center();
            let mid = origin.x + gap * 0.5;
            for (end, slot) in [
                (primary.left_center(), &board.primary),
                (backup.left_center(), &board.backup),
            ] {
                let color = if slot.card.is_none() || board.source.card.is_none() {
                    TRACK()
                } else {
                    route_endpoint_color(slot)
                };
                let path = egui::epaint::CubicBezierShape::from_points_stroke(
                    [
                        origin,
                        egui::pos2(mid + 10., origin.y),
                        egui::pos2(mid - 10., end.y),
                        end,
                    ],
                    false,
                    Color32::TRANSPARENT,
                    Stroke::new(1.6_f32, color),
                );
                ui.painter().add(path);
                ui.painter().circle_filled(end, 3.0, color);
            }
            ui.painter()
                .circle_filled(origin, 3.0, route_endpoint_color(&board.source));
        } else {
            frame.show(ui, |ui| {
                ui.set_width(ui.available_width());
                for role in [DiskRole::Source, DiskRole::Primary, DiskRole::Backup] {
                    if role != DiskRole::Source {
                        hairline(ui);
                    }
                    render(ui, role, height);
                }
            });
        }
        if let Some(action) = action {
            self.apply_board_action(action);
        }
        if ui.ctx().input(|input| input.pointer.any_released()) {
            self.dragged_disk_path = None;
        }
        if ui.ctx().input(|input| input.key_pressed(egui::Key::Escape)) {
            self.selected_disk_path = None;
            self.dragged_disk_path = None;
        }
        if let Some(path) = self.dragged_disk_path.as_deref() {
            if let Some(card) = board.unassigned.iter().find(|card| card.path == path) {
                if let Some(pos) = ui.ctx().pointer_interact_pos() {
                    egui::Area::new(egui::Id::new("disk_drag_preview"))
                        .order(egui::Order::Tooltip)
                        .fixed_pos(pos + egui::vec2(14.0, 14.0))
                        .show(ui.ctx(), |ui| {
                            egui::Frame::new()
                                .fill(SURFACE_3())
                                .stroke(Stroke::new(1.5_f32, ACCENT()))
                                .corner_radius(egui::CornerRadius::same(RADIUS_CONTROL))
                                .inner_margin(egui::Margin::symmetric(12, 8))
                                .show(ui, |ui| {
                                    ui.horizontal(|ui| {
                                        let (icon_rect, _) = ui.allocate_exact_size(
                                            egui::vec2(24.0, 24.0),
                                            egui::Sense::hover(),
                                        );
                                        draw_media_thumbnail(
                                            ui.painter(),
                                            icon_rect,
                                            AppIcon::StorageDrive,
                                            ACCENT(),
                                            if card.connected {
                                                PhysicalMediaState::Ready
                                            } else {
                                                PhysicalMediaState::Disconnected
                                            },
                                        );
                                        ui.label(sf_text(
                                            &card.name,
                                            TYPE_SMALL,
                                            WEIGHT_SEMIBOLD,
                                            TEXT(),
                                        ));
                                    });
                                });
                        });
                }
            }
        }
    }

    /// Each media position is a drop target and a keyboard-accessible media picker.
    fn route_card(
        &mut self,
        ui: &mut egui::Ui,
        role: DiskRole,
        board: &DiskAssignmentBoardModel,
        drop: BoardDrop,
        locked: bool,
        RouteLayout { height, tile }: RouteLayout,
    ) -> Option<BoardAction> {
        let slot = board.slot(role);
        let optional = if slot.required {
            String::new()
        } else {
            format!(" · {}", tr("board.optional"))
        };
        let (label, helper) = match role {
            DiskRole::Source => (tr("role.source"), tr("board.source_empty")),
            DiskRole::Primary => (tr("role.primary"), tr("board.primary_empty")),
            DiskRole::Backup => (tr("role.backup"), tr("board.backup_empty")),
        };
        let conflict_label = slot
            .conflict
            .as_ref()
            .map(assignment_conflict_label)
            .or_else(|| drop.conflict.as_ref().map(assignment_conflict_label));
        let invalid = drop.conflict.is_some() || slot.conflict.is_some();
        let empty = slot.card.is_none();
        let next = empty
            && !locked
            && (role == DiskRole::Source
                || (role == DiskRole::Primary && board.source.card.is_some()));
        let (rect, response) = ui.allocate_exact_size(
            egui::vec2(ui.available_width().max(1.0), height),
            if locked {
                egui::Sense::hover()
            } else {
                egui::Sense::click()
            },
        );
        let assigned_name = slot
            .card
            .as_ref()
            .map(|card| card.name.clone())
            .unwrap_or_else(|| helper.to_string());
        let accessible = format!(
            "{}{optional} · {assigned_name} · {}",
            label,
            conflict_label.as_deref().unwrap_or_else(|| if empty {
                tr("route.unassigned")
            } else {
                tr("status.ready")
            })
        );
        response.widget_info(|| {
            egui::WidgetInfo::labeled(egui::WidgetType::Button, !locked, accessible.clone())
        });
        if locked {
            response.clone().on_hover_text(tr("board.locked"));
        }
        let painter = ui.painter_at(rect);
        let hover = !locked && response.hovered();
        let accent = if invalid { ink(FAIL()) } else { ink(ACCENT()) };
        let guided = next || (empty && drop.candidate.is_some());
        if guided || invalid || hover {
            painter.rect_filled(
                rect.shrink(1.0),
                6,
                if invalid {
                    tint(FAIL(), 20)
                } else if guided {
                    tint(ACCENT(), 20)
                } else {
                    tint(MUTED(), 14)
                },
            );
        }
        if guided || invalid {
            let stripe = egui::Rect::from_center_size(
                egui::pos2(rect.left() + 2.0, rect.center().y),
                egui::vec2(3.0, height - 20.0),
            );
            painter.rect_filled(stripe, 2, accent);
        }
        if response.has_focus() {
            focus_ring(ui.painter(), rect.shrink(3.0));
        }
        if !locked && (empty || drop.candidate.is_some()) {
            response
                .clone()
                .on_hover_cursor(egui::CursorIcon::PointingHand);
        }
        let source_tile = tile && role == DiskRole::Source;
        let compact = !tile && rect.width() < 760.0;
        let inset = if compact { 12.0 } else { 18.0 };
        let cy = rect.center().y;
        let left = rect.left() + inset;
        let right = rect.right() - inset;
        let heading_y = if tile {
            rect.top() + if source_tile { 32. } else { 22. }
        } else {
            cy
        };
        let icon_size = if source_tile { 32.0 } else { 24.0 };
        let icon = egui::Rect::from_center_size(
            egui::pos2(left + icon_size / 2., heading_y),
            egui::vec2(icon_size, icon_size),
        );
        let role_x = icon.right() + 10.;
        let name_x = if tile {
            left
        } else {
            role_x + if compact { 158. } else { 194. }
        };
        let name_y = if tile && !source_tile { cy + 15. } else { cy };
        let action_w = if compact { 110. } else { 142. };
        let cap_w = if source_tile {
            right - left
        } else if compact {
            162.
        } else {
            192.
        };
        let cap_x = right - cap_w - if tile { 0. } else { action_w };
        let cap_y = if source_tile {
            rect.bottom() - 42.
        } else {
            name_y
        };
        let cell = |x: f32, y: f32, w: f32, h: f32| {
            egui::Rect::from_min_size(egui::pos2(x, y), egui::vec2(w.max(1.0), h))
        };
        let mut card_action = None;
        let title_color = if invalid {
            accent
        } else if !slot.required && empty {
            MUTED()
        } else {
            TEXT()
        };
        let role_text = if empty && role != DiskRole::Backup {
            format!(
                "{} · {label}",
                if role == DiskRole::Source { "1" } else { "2" }
            )
        } else {
            label.to_owned()
        };
        row_text(
            ui,
            cell(
                role_x,
                heading_y - 11.0,
                if tile {
                    right - role_x - if source_tile { 60. } else { 204. }
                } else {
                    name_x - role_x - 4.
                },
                22.0,
            ),
            &role_text,
            TYPE_BODY,
            WEIGHT_MEDIUM,
            title_color,
        );
        if let Some(card) = &slot.card {
            draw_role_media_thumbnail(
                &painter,
                // Reserve the thumbnail padding without shrinking the icon on assignment.
                icon.expand(icon.width() / 3.0),
                role,
                route_endpoint_color(slot),
                physical_state_for_slot(card, invalid),
            );
            let path = if role == DiskRole::Source {
                &card.path
            } else {
                &card.project_path
            };
            let text_w = if source_tile {
                right - left
            } else {
                cap_x - name_x - 12.
            };
            row_text(
                ui,
                cell(name_x, name_y - 23.0, text_w, 24.0),
                &card.name,
                if compact { TYPE_BODY } else { TYPE_TITLE },
                WEIGHT_SEMIBOLD,
                TEXT(),
            );
            row_text(
                ui,
                cell(name_x, name_y + 2.0, text_w, 20.0),
                path,
                TYPE_SMALL,
                WEIGHT_MEDIUM,
                MUTED(),
            );
            row_text(
                ui,
                cell(cap_x, cap_y - 19.0, cap_w, 20.0),
                &bytes_capacity_label(card),
                TYPE_SMALL,
                WEIGHT_MEDIUM,
                TEXT_SOFT(),
            );
            let bar = cell(cap_x, cap_y + 8.0, cap_w - if tile { 0. } else { 18. }, 4.0);
            painter.rect_filled(bar, 2, TRACK());
            if let Some((free, total)) = card
                .free_bytes
                .zip(card.total_bytes)
                .filter(|(_, t)| *t > 0)
            {
                let fraction = (1.0 - free as f32 / total as f32).clamp(0.0, 1.0);
                let mut fill = bar;
                fill.set_width(bar.width() * fraction);
                painter.rect_filled(fill, 2, if invalid { accent } else { MUTED() });
            }
            if locked {
                draw_app_icon(
                    &painter,
                    egui::Rect::from_center_size(
                        egui::pos2(right - 10.0, heading_y),
                        egui::vec2(16.0, 16.0),
                    ),
                    AppIcon::Lock,
                    MUTED(),
                );
            } else {
                let folder = role != DiskRole::Source && card.connected;
                let x = right - action_w;
                if folder
                    && row_link(
                        ui,
                        if tile {
                            cell(right - 202., heading_y - 12., 132., 24.)
                        } else {
                            cell(x, cy - 25.0, action_w, 24.0)
                        },
                        tr("board.change_folder"),
                    )
                {
                    card_action = Some(BoardAction::ChoosePath {
                        path: card.path.clone(),
                        project_path: card.project_path.clone(),
                    });
                }
                if row_link(
                    ui,
                    if tile {
                        cell(right - 60., heading_y - 12., 60., 24.)
                    } else {
                        cell(x, cy + if folder { 1.0 } else { -12.0 }, action_w, 24.0)
                    },
                    tr("board.clear"),
                ) {
                    card_action = Some(BoardAction::Clear(role));
                }
            }
        } else {
            draw_app_icon(
                &painter,
                icon,
                role_media_icon(role),
                if guided || invalid { accent } else { MUTED() },
            );
            let hint = match role {
                DiskRole::Source => tr("route.source_hint"),
                DiskRole::Primary => tr("route.primary_hint"),
                DiskRole::Backup => tr("route.backup_hint"),
            };
            let picker_y = if source_tile {
                rect.bottom() - 42.
            } else {
                name_y
            };
            let picker_w = if source_tile {
                right - left
            } else if compact {
                182.0
            } else {
                204.0
            };
            row_text(
                ui,
                cell(
                    name_x,
                    name_y - 11.0,
                    if source_tile {
                        right - left
                    } else {
                        right - name_x - picker_w - 12.0
                    },
                    22.0,
                ),
                hint,
                TYPE_SMALL,
                WEIGHT_MEDIUM,
                MUTED(),
            );
            if !locked {
                let cy = picker_y;
                let picker = cell(right - picker_w, cy - 17.0, picker_w, 34.0);
                let on = guided || hover;
                painter.rect_filled(picker, 6, if on { tint(ACCENT(), 24) } else { SURFACE_3() });
                let prompt = drop
                    .candidate
                    .map(|c| trf("guide.assign", &[("name", &c.name)]))
                    .unwrap_or_else(|| helper.into());
                let color = if on || invalid { accent } else { TEXT_SOFT() };
                row_text(
                    ui,
                    cell(picker.left() + 12.0, cy - 11.0, picker_w - 36.0, 22.0),
                    &prompt,
                    TYPE_SMALL,
                    WEIGHT_SEMIBOLD,
                    color,
                );
                let x = right - 16.0;
                painter.add(egui::Shape::line(
                    vec![
                        egui::pos2(x - 4.0, cy - 2.0),
                        egui::pos2(x, cy + 2.0),
                        egui::pos2(x + 4.0, cy - 2.0),
                    ],
                    Stroke::new(1.5_f32, color),
                ));
            }
        }
        if let Some(reason) = conflict_label {
            ui.horizontal_wrapped(|ui| {
                ui.add_space(inset);
                ui.add(
                    egui::Label::new(RichText::new(reason).size(TYPE_SMALL).color(ink(FAIL())))
                        .wrap(),
                );
            });
            ui.add_space(SPACE_2);
        }
        if let Some(action) = card_action {
            return Some(action);
        }
        if locked {
            return None;
        }
        let drop_released = response.contains_pointer()
            && self.dragged_disk_path.is_some()
            && ui.ctx().input(|input| input.pointer.any_released());
        if (response.clicked() || drop_released) && drop.candidate.is_some() {
            if let Some(conflict) = drop.conflict {
                return Some(BoardAction::ShowConflict(conflict));
            }
            return Some(BoardAction::Assign {
                role,
                card: drop.candidate.cloned().expect("candidate checked"),
            });
        }
        if empty && drop.candidate.is_none() {
            let mut choice = None;
            egui::Popup::menu(&response)
                .at_position(egui::pos2(
                    (rect.right() - 328.0).max(rect.left()),
                    if source_tile {
                        rect.bottom() - 24.
                    } else {
                        rect.center().y + 16.0
                    },
                ))
                .width(310.0)
                .show(|ui| {
                    ui.strong(label);
                    ui.separator();
                    if board.unassigned.is_empty() {
                        ui.label(tr("board.empty_tray"));
                    }
                    egui::ScrollArea::vertical()
                        .max_height(240.0)
                        .show(ui, |ui| {
                            for card in &board.unassigned {
                                let conflict =
                                    assignment_conflict(board, card, role, drop.required_bytes);
                                let detail = conflict
                                    .as_ref()
                                    .map(assignment_conflict_label)
                                    .unwrap_or_else(|| bytes_capacity_label(card));
                                let row =
                                    egui::Button::new(format!("{}  ·  {}", card.name, detail))
                                        .wrap()
                                        .min_size(egui::vec2(ui.available_width(), 36.0));
                                if ui
                                    .add_enabled(conflict.is_none(), row)
                                    .on_hover_text(&card.path)
                                    .clicked()
                                {
                                    choice = Some(BoardAction::Assign {
                                        role,
                                        card: card.clone(),
                                    });
                                    ui.close();
                                }
                            }
                        });
                });
            return choice;
        }
        None
    }

    fn active_board_candidate(&self, board: &DiskAssignmentBoardModel) -> Option<DiskCardState> {
        let path = self
            .dragged_disk_path
            .as_deref()
            .or(self.selected_disk_path.as_deref())?;
        board
            .unassigned
            .iter()
            .find(|card| card.path == path)
            .cloned()
    }

    fn apply_board_action(&mut self, action: BoardAction) {
        match action {
            BoardAction::Assign { role, card } => {
                let value = if role == DiskRole::Source {
                    card.path
                } else {
                    card.project_path
                };
                self.assign_path(role.field(), &value);
                self.selected_disk_path = None;
                self.dragged_disk_path = None;
            }
            BoardAction::Clear(role) => {
                self.clear_path(role.field());
                self.selected_disk_path = None;
            }
            BoardAction::ChoosePath { path, project_path } => {
                self.choose_volume_path(&path, &project_path);
            }
            BoardAction::ShowConflict(conflict) => {
                self.set_status(StatusTone::Warn, assignment_conflict_label(&conflict));
            }
        }
    }

    /// «Otros discos conectados»: fichas arrastrables de lo que no tiene
    /// función todavía.
    fn others_row(&mut self, ui: &mut egui::Ui) {
        let board =
            disk_assignment_board_model(&self.config, &self.locations, &self.path_overrides);
        let locked = self.is_job_running();
        let title = if self.any_role_assigned() {
            tr("board.others_title")
        } else {
            tr("board.connected_title")
        };
        ui.label(sf_text(title, TYPE_BODY, WEIGHT_SEMIBOLD, TEXT()));
        ui.add_space(SPACE_2);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = egui::vec2(SPACE_3, SPACE_2);
            let available = ui.available_width();
            let columns = ((available + SPACE_3) / (218.0 + SPACE_3))
                .floor()
                .clamp(1.0, 4.0);
            let row_width = ((available + SPACE_3) / columns - SPACE_3).floor();
            if board.unassigned.is_empty() {
                ui.label(
                    RichText::new(tr("volumes.none_mounted"))
                        .size(TYPE_SMALL)
                        .color(MUTED()),
                );
                return;
            }
            for card in &board.unassigned {
                let selected = self.selected_disk_path.as_deref() == Some(card.path.as_str());
                let response = disk_card(
                    ui,
                    ("others", &card.path),
                    card,
                    selected,
                    locked,
                    row_width,
                );
                if response.clicked() {
                    self.selected_disk_path = if selected {
                        None
                    } else {
                        Some(card.path.clone())
                    };
                }
                if response.drag_started() || response.dragged() {
                    self.selected_disk_path = Some(card.path.clone());
                    self.dragged_disk_path = Some(card.path.clone());
                }
            }
        });
    }

    /// Pliegues de la columna central: Plan de copia, Acciones y
    /// verificación, Registro. El dibujo los ocultaba en ventana mínima; aquí
    /// siguen accesibles («Ver registro» del fallo necesita destino).
    fn folds(&mut self, ui: &mut egui::Ui) {
        hairline(ui);
        let plan_summary = if self.current_plan.is_none() && !self.route_ready() {
            tr("fold.plan_empty").to_string()
        } else {
            tr("fold.plan_summary").to_string()
        };
        if collapsible_header_row(
            ui,
            self.fold_plan_open,
            tr("fold.plan_title"),
            "list",
            Some(&plan_summary),
        )
        .clicked()
        {
            self.fold_plan_open = !self.fold_plan_open;
        }
        if self.fold_plan_open {
            ui.add_space(SPACE_2);
            self.plan_panel(ui);
            ui.add_space(SPACE_3);
        }
        hairline(ui);
        if collapsible_header_row(
            ui,
            self.fold_actions_open,
            tr("fold.actions_title"),
            "sliders",
            None,
        )
        .clicked()
        {
            self.fold_actions_open = !self.fold_actions_open;
        }
        if self.fold_actions_open {
            ui.add_space(SPACE_2);
            self.actions_panel(ui);
            ui.add_space(SPACE_3);
        }
        hairline(ui);
        let log_lines = log_line_count(&self.log);
        let log_summary = if log_lines == 0 {
            tr("fold.log_empty").to_string()
        } else {
            trf("fold.log_lines", &[("count", &log_lines.to_string())])
        };
        let reveal = std::mem::take(&mut self.reveal_log);
        let row = collapsible_header_row(
            ui,
            self.fold_log_open,
            tr("fold.log_title"),
            "terminal",
            Some(&log_summary),
        );
        if row.clicked() {
            self.fold_log_open = !self.fold_log_open;
        }
        if reveal {
            self.fold_log_open = true;
            row.scroll_to_me(Some(egui::Align::Min));
        }
        if self.fold_log_open {
            ui.add_space(SPACE_2);
            self.log_panel(ui, 0.0);
        }
    }

    /// Barra inferior fija: héroe con el progreso dentro y los botones
    /// grandes del estado (cola, detener). Detener/velocidad/tiempo/causa
    /// siguen en la primera pantalla: el tiempo y la velocidad viven en el
    /// titular, detener aquí.
    pub(crate) fn confirmation_roll(&self) -> String {
        let roll = self.text_value("roll");
        if !roll.trim().is_empty() && !roll.eq_ignore_ascii_case("auto") {
            return roll;
        }
        self.current_plan
            .as_ref()
            .filter(|plan| !self.plan_used && !plan.is_stale(&self.config))
            .map(|plan| plan.roll.clone())
            .filter(|value| !value.is_empty() && !value.eq_ignore_ascii_case("auto"))
            .unwrap_or_else(|| tr("guide.auto_roll").into())
    }

    fn destination_summary(&self, ui: &mut egui::Ui, route: &IntakeRoute, copying: bool) {
        let count = route.destinations.len();
        let kind = tr("guide.single");
        let narrow = ui.available_width() < 520.0;
        ui.columns(1 + count, |cols| {
            if copying {
                let file = self
                    .current_progress
                    .as_ref()
                    .map(|p| p.file.as_str())
                    .unwrap_or_default();
                let name = file.rsplit(['/', '\\']).next().unwrap_or_default();
                if name.is_empty() {
                    summary_cell(
                        &mut cols[0],
                        tr("role.source"),
                        &volume_name(&route.source),
                        &route.source,
                    );
                } else {
                    summary_cell(&mut cols[0], tr("guide.file"), name, file);
                }
            } else {
                let camera = self.text_value("camera");
                let roll = self.confirmation_roll();
                let detail = format!("{camera} · {roll}");
                summary_cell(&mut cols[0], &camera, &roll, &detail);
            }
            let captions = if count == 1 {
                [kind, ""]
            } else if narrow {
                [tr("role.primary_short"), tr("role.backup_short")]
            } else {
                [tr("role.primary"), tr("role.backup")]
            };
            for (col, (caption, path)) in cols[1..]
                .iter_mut()
                .zip(captions.into_iter().zip(&route.destinations))
            {
                summary_cell(col, caption, &volume_name(path), path);
            }
        });
    }

    pub(crate) fn footer(&mut self, ui: &mut egui::Ui) {
        let rect = ui.max_rect();
        let top = rect.top() - FOOTER_PAD_Y;
        ui.painter().line_segment(
            [egui::pos2(rect.left(), top), egui::pos2(rect.right(), top)],
            hairline_stroke(),
        );
        let board =
            disk_assignment_board_model(&self.config, &self.locations, &self.path_overrides);
        let route_ready = self.route_ready() && board.is_ready();
        let face = self.hero_face();
        if face == HeroFace::Copying {
            if let Some(route) = self
                .active_route
                .as_ref()
                .filter(|r| !r.destinations.is_empty())
            {
                self.destination_summary(ui, route, true);
                ui.add_space(SPACE_2);
            }
        }
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = SPACE_3;
            let avail = ui.available_width();
            if face == HeroFace::Copying {
                let queue_w = if route_ready { 148.0 + SPACE_3 } else { 0.0 };
                let stop_w = 108.0;
                let full = egui::vec2((avail - queue_w - stop_w - SPACE_3).max(200.0), HERO_H);
                let morph = ui.ctx().animate_bool_with_time(
                    ui.id().with("hero_morph"),
                    true,
                    GLIDE_SECONDS,
                );
                self.hero_progress(ui, full, face, morph, None);
                if route_ready
                    && ui
                        .add_sized([148.0, HERO_H], big_button(tr("hero.enqueue")))
                        .on_hover_text(tr("hero.queue_after_job"))
                        .clicked()
                {
                    self.run_action(NativeAction::Ingest);
                }
                if ui
                    .add_sized([stop_w, HERO_H], big_button(tr("job.stop")))
                    .on_hover_text(tr("job.stop_hover"))
                    .clicked()
                {
                    self.request_stop();
                }
                return;
            }
            let (label, tone, enabled, hint) = if self.is_job_running() {
                if route_ready {
                    (
                        tr("hero.enqueue").to_string(),
                        ButtonTone::Accent,
                        true,
                        None,
                    )
                } else {
                    (
                        self.hero_job_label().to_string(),
                        ButtonTone::Ghost,
                        false,
                        None,
                    )
                }
            } else if !route_ready {
                (
                    tr("hero.ready_action").to_string(),
                    ButtonTone::Ghost,
                    false,
                    None,
                )
            } else if self.ingest_failed()
                || matches!(self.ingest_outcome, Some(IngestOutcome::Stopped))
            {
                (
                    tr("hero.retry_action").to_string(),
                    ButtonTone::Accent,
                    true,
                    Some("⌘↩"),
                )
            } else if self.release_verified() {
                (
                    tr("hero.next_action").to_string(),
                    ButtonTone::Sec,
                    true,
                    Some("⌘↩"),
                )
            } else {
                (
                    tr("hero.ready_action").to_string(),
                    ButtonTone::Accent,
                    true,
                    Some("⌘↩"),
                )
            };
            let width = if avail >= 520.0 && !self.is_job_running() {
                let key = match (board.source.card.is_some(), board.primary.card.is_some()) {
                    (false, false) => "guide.both",
                    (false, true) => "guide.source",
                    (true, false) => "guide.primary",
                    _ => "guide.blocked",
                };
                let width = if avail < 780.0 && !self.release_verified() {
                    228.0
                } else {
                    264.0
                };
                let summary = tr(key);
                ui.allocate_ui_with_layout(
                    egui::vec2(avail - width - SPACE_3, HERO_H),
                    egui::Layout::left_to_right(egui::Align::Center),
                    |ui| {
                        ui.set_width(avail - width - SPACE_3);
                        if route_ready {
                            ui.vertical(|ui| {
                                self.destination_summary(
                                    ui,
                                    &IntakeRoute::from_config(&self.config),
                                    false,
                                )
                            });
                            return;
                        }
                        app_icon(ui, AppIcon::MediaCard, 20.0, MUTED());
                        ui.add(
                            egui::Label::new(sf_text(
                                summary,
                                TYPE_BODY,
                                WEIGHT_MEDIUM,
                                TEXT_SOFT(),
                            ))
                            .truncate(),
                        )
                        .on_hover_text(summary);
                    },
                );
                width
            } else {
                avail
            };
            let mut button = hero_button(&label, tone);
            if let Some(hint) = hint {
                button = button.shortcut_text(RichText::new(hint).color(
                    if matches!(tone, ButtonTone::Accent) {
                        ACCENT_INK
                    } else {
                        TEXT()
                    },
                ));
            }
            let clicked = ui
                .add_enabled_ui(enabled, |ui| {
                    ui.add_sized(egui::vec2(width, HERO_H), button)
                })
                .inner
                .clicked();
            if clicked {
                self.hero_primary();
            }
        });
    }

    /// Superposición de la Jornada en ventanas estrechas: velo + ventana con
    /// el mismo contenido del panel derecho, cierre por botón o Escape.
    fn jornada_overlay(&mut self, ui: &mut egui::Ui) {
        if !self.jornada_overlay {
            return;
        }
        let rect = ui.ctx().content_rect();
        ui.painter().rect_filled(rect, 0, veil(140));
        if ui
            .interact(rect, ui.id().with("jornada_scrim"), egui::Sense::click())
            .clicked()
        {
            self.jornada_overlay = false;
        }
        egui::Window::new(tr("panel.journal"))
            .resizable(false)
            .collapsible(false)
            .movable(false)
            .default_width(ASIDE_W + 56.0)
            .default_pos(egui::pos2(
                rect.right() - ASIDE_W - 72.0,
                rect.top() + HEADER_H + 8.0,
            ))
            .frame(self.aside_frame())
            .show(ui.ctx(), |ui| {
                ui.horizontal(|ui| {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui
                            .add(styled_button(
                                tr("dialog.close"),
                                ButtonTone::Ghost,
                                0.0,
                                WEIGHT_MEDIUM,
                            ))
                            .clicked()
                        {
                            self.jornada_overlay = false;
                        }
                    });
                });
                egui::ScrollArea::vertical()
                    .id_salt("jornada_overlay_scroll")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        self.journal_aside(ui);
                    });
            });
    }

    /// El héroe como barra de progreso: el relleno toma el ancho del
    /// porcentaje y el texto vive dentro. Un poll por segundo: se desliza
    /// entre lecturas, por job.
    pub(crate) fn hero_progress(
        &self,
        ui: &mut egui::Ui,
        full: egui::Vec2,
        face: HeroFace,
        morph: f32,
        _queue_label: Option<&str>,
    ) -> bool {
        let (rect, _) = ui.allocate_exact_size(full, egui::Sense::hover());
        let verified = face == HeroFace::Verified;
        let done = unit(self.progress_value());
        let shown = if verified {
            1.0
        } else {
            unit(ui.ctx().animate_value_with_time(
                ui.id().with(("hero_fill", &self.current_job_id)),
                done,
                JOB_POLL_INTERVAL.as_secs_f32(),
            ))
        };
        let label = if verified {
            tr("hero.verified").to_string()
        } else if self.current_progress.is_none() {
            self.hero_job_label().to_string()
        } else if done >= 1.0 {
            tr("hero.finishing").to_string()
        } else {
            trf(
                "hero.copying_pct",
                &[("pct", &((shown * 100.0).floor() as i32).to_string())],
            )
        };
        let (fill, ink) = if verified {
            (OK_FILL(), ACCENT_INK)
        } else if done >= 1.0 {
            // Sellos y reporte pueden tardar con la barra llena: un repintado
            // lento distingue «sigue trabajando» de «se colgó».
            ui.ctx().request_repaint_after(Duration::from_millis(33));
            (ACCENT(), ACCENT_INK)
        } else {
            (ACCENT(), ACCENT_INK)
        };
        let _ = morph;
        paint_fill(
            ui,
            rect,
            RADIUS_HERO,
            shown,
            &label,
            egui::FontId::new(TYPE_TITLE, weight_family(WEIGHT_SEMIBOLD)),
            &FillColors {
                base: SURFACE_3(),
                fill,
                text: TEXT(),
                text_on_fill: ink,
            },
        );
        if verified {
            // Wake up to hand the button back when the green moment ends.
            ui.ctx().request_repaint_after(Duration::from_millis(100));
        }
        false
    }

    /// What the ingest button shows. Green means verified, never "100% of the
    /// bytes": a finished copy still has its seals and report to write.
    pub(crate) fn hero_face(&self) -> HeroFace {
        if self.current_job_id.is_some() {
            return if self.job_is_copy() {
                HeroFace::Copying
            } else {
                HeroFace::Button
            };
        }
        let fresh = self
            .verified_at
            .is_some_and(|at| at.elapsed().as_secs_f32() < VERIFIED_SECONDS);
        if fresh && self.release_verified() {
            HeroFace::Verified
        } else {
            HeroFace::Button
        }
    }

    /// "En cola" sin marco: una fila por ingesta encolada con su etiqueta
    /// congelada y una [×] para cancelarla.
    pub(crate) fn queue_panel(&mut self, ui: &mut egui::Ui) {
        let labels = queued_jobs();
        let mut cancel_index: Option<usize> = None;
        ui.horizontal(|ui| {
            eyebrow(ui, tr("queue.title"));
            self.queue_paused_row(ui);
        });
        for (i, label) in labels.iter().enumerate() {
            ui.push_id(("queue_row", i), |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(format!("{}. {label}", i + 1))
                            .size(TYPE_SMALL)
                            .color(TEXT_SOFT()),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui
                            .add(
                                egui::Button::new(
                                    RichText::new("×").size(TYPE_SMALL).color(MUTED()),
                                )
                                .frame(false),
                            )
                            .on_hover_text(tr("queue.cancel_hover"))
                            .clicked()
                        {
                            cancel_index = Some(i);
                        }
                    });
                });
            });
        }
        if let Some(i) = cancel_index {
            cancel_queued(i);
            self.set_status(StatusTone::Idle, tr("queue.cancelled"));
        }
    }

    /// "With the disks in place, the plan only needs computing".
    pub(crate) fn plan_hint_key(&self) -> &'static str {
        if self.route_ready() {
            "plan.ready_hint"
        } else {
            "plan.empty_hint"
        }
    }

    /// Contenido del pliegue «Plan de copia»: sin marco propio (el pliegue
    /// lleva la fila y el hairline).
    pub(crate) fn plan_panel(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            panel_icon(ui, "list");
            eyebrow(ui, tr("plan.title"));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(
                    RichText::new(tr("plan.subtitle"))
                        .size(TYPE_SMALL)
                        .color(MUTED()),
                );
            });
        });
        ui.add_space(SPACE_3);
        let plan = self.current_plan.clone();
        let stale = match &plan {
            Some(plan) => {
                ui.horizontal(|ui| {
                    plan_stat(ui, tr("plan.shootday"), &plan.shootday);
                    ui.add_space(SPACE_5);
                    plan_stat(ui, tr("plan.roll_resolved"), &plan.roll);
                    ui.add_space(SPACE_5);
                    if let Some(gb) = plan.source_gb {
                        plan_stat(ui, tr("plan.source_size"), &format!("{:.1} GB", gb));
                    }
                    if let Some(card) = &plan.source_card {
                        ui.add_space(SPACE_5);
                        plan_stat(ui, tr("plan.source_card"), card);
                    }
                });
                // Garantía #1: la fuente es el INTERIOR de una tarjeta.
                if let Some((label, root)) = &plan.source_inside_card {
                    ui.add_space(SPACE_2);
                    ui.add(
                        egui::Label::new(
                            RichText::new(trf(
                                "plan.source_inside_card_warning",
                                &[("label", label), ("root", root)],
                            ))
                            .size(TYPE_SMALL)
                            .strong()
                            .color(ink(WARN())),
                        )
                        .wrap(),
                    );
                }
                ui.add_space(SPACE_3);
                for root in &plan.roots {
                    self.render_plan_root(ui, root, plan.largest_file_gb);
                    ui.add_space(SPACE_2);
                }
                plan.is_stale(&self.config)
            }
            None => {
                ui.vertical_centered(|ui| {
                    ui.add_space(SPACE_2);
                    ui.add(
                        egui::Label::new(
                            RichText::new(tr(self.plan_hint_key()))
                                .size(TYPE_SMALL)
                                .color(MUTED()),
                        )
                        .wrap(),
                    );
                    ui.add_space(SPACE_2);
                    if self.route_ready()
                        && ui
                            .add_enabled(
                                !self.is_job_running(),
                                styled_button(
                                    tr("action.plan"),
                                    ButtonTone::Solid,
                                    0.0,
                                    WEIGHT_MEDIUM,
                                ),
                            )
                            .clicked()
                    {
                        self.run_action(NativeAction::Plan);
                    }
                    ui.add_space(SPACE_1);
                });
                false
            }
        };
        if stale {
            ui.add_space(SPACE_1);
            ui.add(
                egui::Label::new(
                    RichText::new(tr("plan.stale_warning"))
                        .size(TYPE_SMALL)
                        .color(ink(WARN())),
                )
                .wrap(),
            );
        }
    }

    pub(crate) fn render_plan_root(
        &self,
        ui: &mut egui::Ui,
        root: &crate::gui_model::PlanRoot,
        largest_file_gb: Option<f64>,
    ) {
        nested_frame().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                let label = format!("{} · {}", capitalize(&root.role), root.root);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if root.exists && root.writable {
                        ui.label(
                            RichText::new(tr("plan.root_ok"))
                                .size(TYPE_SMALL)
                                .color(MUTED()),
                        );
                    } else {
                        ui.label(sf_text(
                            tr("plan.root_unavailable"),
                            TYPE_SMALL,
                            WEIGHT_BOLD,
                            ink(FAIL()),
                        ));
                    }
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        ui.add(
                            egui::Label::new(sf_text(label, TYPE_SMALL, WEIGHT_SEMIBOLD, TEXT()))
                                .truncate(),
                        );
                    });
                });
            });
            ui.add_space(SPACE_1);
            ui.add(
                egui::Label::new(
                    RichText::new(&root.roll_dir)
                        .monospace()
                        .size(TYPE_SMALL)
                        .color(MUTED()),
                )
                .truncate(),
            );
            ui.add_space(SPACE_2);
            ui.horizontal(|ui| {
                if let Some(free) = root.free_gb {
                    metric_pair(ui, tr("plan.free_space"), &gb_label(free));
                }
                if let Some(speed) = root.write_speed_mbps {
                    ui.add_space(SPACE_2);
                    ui.add(
                        egui::Label::new(
                            RichText::new(trf(
                                "plan.write_speed",
                                &[("speed", &format!("{speed:.0}"))],
                            ))
                            .size(TYPE_SMALL)
                            .color(MUTED()),
                        )
                        .truncate(),
                    );
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if !root.exists {
                        chip_label(ui, tr("plan.chip_unavailable"), FAIL());
                    } else if root.fits_source == Some(false) {
                        chip_label(ui, tr("plan.chip_does_not_fit"), FAIL());
                    } else if root.fits_source == Some(true) {
                        ui.label(sf_text(
                            tr("plan.chip_fits"),
                            TYPE_SMALL,
                            WEIGHT_BOLD,
                            ink(OK()),
                        ));
                    }
                });
            });
            if root.largest_file_fits == Some(false) {
                ui.add_space(SPACE_2);
                let gb = largest_file_gb
                    .map(|gb| format!("{gb:.1}"))
                    .unwrap_or_else(|| "?".into());
                ui.add(
                    egui::Label::new(
                        RichText::new(trf(
                            "plan.fs_largest_file_warning",
                            &[
                                ("fstype", root.fstype.as_deref().unwrap_or("?")),
                                ("gb", &gb),
                            ],
                        ))
                        .size(TYPE_SMALL)
                        .strong()
                        .color(ink(FAIL())),
                    )
                    .wrap(),
                );
            }
            if let Some(marker) = &root.card_structure {
                ui.add_space(SPACE_2);
                ui.add(
                    egui::Label::new(
                        RichText::new(trf("plan.card_structure_warning", &[("marker", marker)]))
                            .size(TYPE_SMALL)
                            .strong()
                            .color(ink(WARN())),
                    )
                    .wrap(),
                );
            }
        });
    }

    /// "Revisión de clips" (vive en el panel de la Jornada, abajo).
    pub(crate) fn review_panel(&mut self, ui: &mut egui::Ui) {
        let Some(plan) = self.current_plan.clone() else {
            return;
        };
        let Some(primary) = plan.roots.iter().find(|r| r.exists).cloned() else {
            return;
        };
        let key = format!("{}|{}|{}", plan.shootday, plan.camera, plan.roll);
        if self.review_rows_key != key {
            self.review_rows = crate::gui_model::load_review_rows(&primary);
            self.review_rows_key = key;
        }
        ui.horizontal(|ui| {
            panel_icon(ui, "files");
            eyebrow(ui, tr("review.title"));
        });
        ui.add_space(SPACE_2);
        if self.review_rows.is_empty() {
            ui.add(
                egui::Label::new(
                    RichText::new(tr("review.empty"))
                        .size(TYPE_SMALL)
                        .color(MUTED()),
                )
                .wrap(),
            );
        }
        for row in &mut self.review_rows {
            ui.push_id(("review_row", &row.filename), |ui| {
                nested_frame().show(ui, |ui| {
                    ui.horizontal(|ui| {
                        if let Some(thumb) = &row.thumbnail {
                            let abs = crate::gui_model::review_report_dir(&primary).join(thumb);
                            ui.add(
                                egui::Image::from_uri(format!("file://{}", abs.display()))
                                    .fit_to_exact_size(egui::vec2(64.0, 36.0)),
                            );
                        } else {
                            ui.add_space(64.0);
                        }
                        ui.vertical(|ui| {
                            ui.add(
                                egui::Label::new(
                                    RichText::new(&row.filename).size(TYPE_SMALL).color(TEXT()),
                                )
                                .truncate(),
                            );
                            ui.horizontal(|ui| {
                                ui.checkbox(&mut row.circle, "Circle");
                                for star in 1..=5u8 {
                                    if ui.selectable_label(row.rating >= star, "★").clicked() {
                                        row.rating = if row.rating == star { 0 } else { star };
                                    }
                                }
                            });
                            ui.add(
                                egui::TextEdit::singleline(&mut row.note)
                                    .hint_text(tr("review.note_hint"))
                                    .desired_width(ui.available_width()),
                            );
                        });
                    });
                });
            });
            ui.add_space(SPACE_1);
        }
        ui.add_space(SPACE_1);
        ui.horizontal(|ui| {
            if ui.button(tr("review.save_button")).clicked() {
                self.save_review_clicked(&plan);
            }
            if ui.button(tr("review.apply_button")).clicked() {
                self.apply_review_clicked(&plan);
            }
        });
    }

    pub(crate) fn save_review_clicked(&mut self, plan: &crate::gui_model::Plan) {
        let mut ok = true;
        for root in plan.roots.iter().filter(|r| r.exists) {
            if let Err(err) = crate::gui_model::save_review_rows(root, &self.review_rows) {
                ok = false;
                self.set_status(
                    StatusTone::Fail,
                    trf(
                        "review.save_failed",
                        &[("root", &root.root), ("err", &err.to_string())],
                    ),
                );
            }
        }
        if ok {
            self.set_status(StatusTone::Ok, tr("review.saved"));
        }
    }

    /// Synchronous (like Doctor/NextRoll): `apply-review` only rewrites
    /// CSV/ALE/HTML from existing data, no ffmpeg/ffprobe.
    pub(crate) fn apply_review_clicked(&mut self, plan: &crate::gui_model::Plan) {
        self.save_review_clicked(plan);
        let mut all_ok = true;
        let mut outputs = Vec::new();
        for root in plan.roots.iter().filter(|r| r.exists) {
            let result = run_sync(
                &crate::gui_model::apply_review_args(root),
                SYNC_TIMEOUT_SECONDS,
            );
            all_ok &= result.get("ok").and_then(Value::as_bool) == Some(true);
            outputs.push(
                result
                    .get("output")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
            );
        }
        self.log = outputs.join("\n\n");
        let (tone, key) = if all_ok {
            (StatusTone::Ok, "review.applied")
        } else {
            (StatusTone::Fail, "review.apply_failed")
        };
        self.set_status(tone, tr(key));
    }

    /// Contenido del pliegue «Registro»: superficie hundida, severidad por
    /// línea y la pista accionable cuando el motor la reconoce.
    pub(crate) fn log_panel(&mut self, ui: &mut egui::Ui, fill_budget: f32) {
        egui::Frame::new()
            .fill(LOG_BG())
            .stroke(hairline_stroke())
            .corner_radius(egui::CornerRadius::same(RADIUS_CARD))
            .inner_margin(egui::Margin::symmetric(SPACE_4 as i8, SPACE_3 as i8))
            .show(ui, |ui| {
                ui.set_min_height((fill_budget - 26.0).max(180.0));
                let title = ui.horizontal(|ui| {
                    panel_icon(ui, "terminal");
                    eyebrow(ui, tr("log.title"));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.add(
                            egui::Label::new(
                                RichText::new(trf(
                                    "log.line_count",
                                    &[("count", &log_line_count(&self.log).to_string())],
                                ))
                                .size(TYPE_SMALL)
                                .color(MUTED()),
                            )
                            .truncate(),
                        );
                        ui.add_space(SPACE_2);
                        self.auto_badge(ui, "Auto");
                    });
                });
                if title.response.hovered() {
                    // El auto-refresco del registro se controla desde la ficha.
                }
                ui.add_space(SPACE_2);
                if let Some(hint) = log_hint(&self.log) {
                    egui::Frame::new()
                        .fill(tint(ACCENT(), 18))
                        .stroke(Stroke::new(1.0_f32, tint(ACCENT(), 55)))
                        .corner_radius(egui::CornerRadius::same(RADIUS_CONTROL))
                        .inner_margin(egui::Margin::symmetric(10, 8))
                        .show(ui, |ui| {
                            ui.label(sf_text(
                                tr("solution.title"),
                                TYPE_SMALL,
                                WEIGHT_BOLD,
                                ACCENT(),
                            ));
                            ui.add_space(SPACE_1);
                            ui.add(
                                egui::Label::new(
                                    RichText::new(hint).size(TYPE_SMALL).color(TEXT_SOFT()),
                                )
                                .wrap(),
                            );
                        });
                    ui.add_space(SPACE_2);
                }
                let has_log = !self.log.trim().is_empty();
                if !has_log {
                    ui.add(
                        egui::Label::new(
                            RichText::new(tr("log.empty"))
                                .size(TYPE_SMALL)
                                .color(MUTED()),
                        )
                        .wrap(),
                    );
                } else {
                    let lines: Vec<&str> = self.log.lines().collect();
                    let tail_start = lines.len().saturating_sub(400);
                    if tail_start > 0 {
                        ui.add(
                            egui::Label::new(
                                RichText::new(trf(
                                    "log.earlier_lines",
                                    &[("count", &tail_start.to_string())],
                                ))
                                .size(TYPE_SMALL)
                                .color(MUTED()),
                            )
                            .wrap(),
                        );
                    }
                    for line in &lines[tail_start..] {
                        ui.add(
                            egui::Label::new(
                                RichText::new(*line)
                                    .monospace()
                                    .size(TYPE_SMALL)
                                    .color(log_line_color(line)),
                            )
                            .wrap(),
                        );
                    }
                }
            });
    }

    /// Badge de auto-refresco (accent en vivo, mudo en pausa).
    pub(crate) fn auto_badge(&mut self, ui: &mut egui::Ui, label: &str) {
        let color = if self.auto_refresh { ACCENT() } else { MUTED() };
        if ui
            .add(
                egui::Label::new(sf_text(label, TYPE_SMALL, WEIGHT_SEMIBOLD, color))
                    .sense(egui::Sense::click()),
            )
            .on_hover_text(trf(
                "volumes.auto_refresh_hover",
                &[
                    ("secs", &LOCATION_REFRESH_INTERVAL.as_secs().to_string()),
                    (
                        "action",
                        if self.auto_refresh {
                            tr("volumes.pause")
                        } else {
                            tr("volumes.resume")
                        },
                    ),
                ],
            ))
            .clicked()
        {
            self.auto_refresh = !self.auto_refresh;
            self.last_location_refresh = Instant::now() - LOCATION_REFRESH_INTERVAL;
        }
    }
}

/// Restrict long names to their own column. Text must not absorb a slot click.
fn row_text(
    ui: &mut egui::Ui,
    rect: egui::Rect,
    text: &str,
    size: f32,
    weight: u16,
    color: Color32,
) {
    let label = egui::Label::new(sf_text(text, size, weight, color))
        .selectable(false)
        .sense(egui::Sense::hover())
        .truncate();
    let mut col = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(rect)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    col.spacing_mut().interact_size.y = rect.height();
    col.add(label).on_hover_text(text);
}

fn row_link(ui: &mut egui::Ui, rect: egui::Rect, label: &str) -> bool {
    let mut col = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(rect)
            .layout(egui::Layout::right_to_left(egui::Align::Center)),
    );
    col.spacing_mut().interact_size.y = rect.height();
    let response = col
        .add(
            egui::Label::new(sf_text(label, TYPE_SMALL, WEIGHT_MEDIUM, ink(ACCENT())))
                .selectable(false)
                .sense(egui::Sense::click()),
        )
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    if response.has_focus() {
        focus_ring(ui.painter(), response.rect);
    }
    response.clicked()
}

/// Botón grande del pie (`.big` del dibujo): 48px, radio 10, 15/500.
fn big_button(label: &str) -> egui::Button<'static> {
    egui::Button::new(sf_text(label, TYPE_BODY, WEIGHT_MEDIUM, TEXT()))
        .fill(SURFACE_3())
        .stroke(Stroke::NONE)
        .corner_radius(egui::CornerRadius::same(RADIUS_HERO))
        .min_size(egui::vec2(0.0, HERO_H))
}
