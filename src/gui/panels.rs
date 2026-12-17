//! The console layout: eframe frame loop, header, the three columns
//! (Volumenes / Operacion / Jornada) and their panels — volumes,
//! queue, plan, review, hero action, job card and engine log.

#![cfg_attr(test, allow(dead_code))]

use super::*;

// HIG-layout pass (2026-07-06, agreed against the Consola spec): the body
// hands each column an explicit viewport so panels can FILL it — the
// volumes panel "ocupa toda la columna" and the engine log is "flex-grow"
// in the spec — instead of leaving dead canvas under short content.
/// Space above the columns (spec body padding-top: clamp 12-16).
pub(crate) const BODY_TOP_GAP: f32 = 14.0;
/// Space below the columns (spec body padding-bottom: clamp 16-24). Was 0:
/// panels used to run into the window edge once they filled the column.
pub(crate) const BODY_BOTTOM_MARGIN: f32 = 20.0;
/// At compact workstation heights the primary action leaves the scrolling
/// board and stays visible in a fixed footer. This reserves the 44pt button,
/// its blocking reason, egui's row rhythm, and frame margins without clipping.
pub(crate) const STICKY_HERO_HEIGHT: f32 = 96.0;
/// Collapsed "Edición avanzada" panel (16px margins + ~22px header + the
/// hairline) plus the 12px gap above it — reserved when sizing the log so
/// the editor keeps its slot INSIDE the column viewport (measured live at
/// 1440x900: 58 left the editor eating the bottom margin).
pub(crate) const EDITOR_COLLAPSED_RESERVE: f32 = 72.0;

pub(crate) fn sticky_hero_for_height(viewport_height: f32) -> bool {
    viewport_height <= 720.0
}

enum BoardAction {
    Assign { role: DiskRole, card: DiskCardState },
    Clear(DiskRole),
    ChoosePath { path: String, project_path: String },
    ShowConflict(AssignmentConflict),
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

/// Height each column may occupy. The old code captured `available_height`
/// BEFORE spending the top gap, so columns overflowed the window by 14px.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn column_viewport(total: f32) -> f32 {
    (total - BODY_TOP_GAP - BODY_BOTTOM_MARGIN).max(0.0)
}

/// Extra frame height the engine log should absorb: whatever the viewport
/// has left after the content above it and the collapsed-editor reserve.
/// 0 (keep the floor) when the editor is expanded — the column scrolls
/// then — or in stacked/flow mode where no viewport is handed down.
pub(crate) fn log_fill_height(viewport_h: f32, used_above: f32, editor_open: bool) -> f32 {
    if editor_open || viewport_h <= 0.0 {
        return 0.0;
    }
    (viewport_h - used_above - EDITOR_COLLAPSED_RESERVE).max(0.0)
}

/// Places `widget` at the exact `rect`, optionally disabled — the manual-rect
/// equivalent of `ui.add_enabled(enabled, widget)`. `ui.put` alone has no
/// disabled toggle, and the volume card's path row (guideline 09 §4.2) needs
/// both pixel-exact placement AND the existing "disabled while a job is
/// running" behavior.
#[cfg(test)]
fn put_enabled(
    ui: &mut egui::Ui,
    rect: egui::Rect,
    enabled: bool,
    widget: impl egui::Widget,
) -> egui::Response {
    let mut builder =
        egui::UiBuilder::new()
            .max_rect(rect)
            .layout(egui::Layout::centered_and_justified(
                egui::Direction::TopDown,
            ));
    if !enabled {
        builder = builder.disabled();
    }
    ui.scope_builder(builder, |ui| ui.add(widget)).inner
}

/// guideline 09 §4.1: identity row (dot/name/capacity/eject), fixed height
/// 28px — rects computed by hand (name starts at x=18, eject pinned 28×28
/// to the right edge, capacity's right edge 10px left of eject) so the
/// alignment never depends on egui's automatic layout or inherited
/// `item_spacing`. Returns whether the eject button was clicked.
#[cfg(test)]
fn volume_identity_row(ui: &mut egui::Ui, name: &str, loc: &Value, dot_color: Color32) -> bool {
    let (rect, _) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 28.0), egui::Sense::hover());
    let cy = rect.center().y;

    ui.painter()
        .circle_filled(egui::pos2(rect.left() + 4.0, cy), 4.0, dot_color);

    // Reference eject ⏏: retires the volume from the list and clears its
    // role. UI-only — never unmounts the disk. 28×28, the macOS HIG minimum
    // click target, pinned to the card's right edge.
    let eject_rect = egui::Rect::from_min_size(
        egui::pos2(rect.right() - CONTROL_H, cy - CONTROL_H / 2.0),
        egui::vec2(CONTROL_H, CONTROL_H),
    );
    let eject_clicked = ui
        .put(
            eject_rect,
            egui::Button::new(RichText::new("⏏").size(14.0).color(MUTED()))
                .fill(Color32::TRANSPARENT)
                .stroke(Stroke::NONE)
                .corner_radius(egui::CornerRadius::same(7)),
        )
        .on_hover_text(tr("volumes.eject_hover"))
        .clicked();

    // Capacity: measured by its own text, right edge 10px left of eject —
    // never a hardcoded width guess (the old fragile "130px" magic number).
    let cap_galley = ui.painter().layout_no_wrap(
        location_capacity_label(loc),
        egui::FontId::proportional(11.0),
        MUTED(),
    );
    let cap_rect = egui::Rect::from_min_size(
        egui::pos2(eject_rect.left() - 10.0 - cap_galley.size().x, rect.top()),
        egui::vec2(cap_galley.size().x, rect.height()),
    );
    ui.painter().galley(
        egui::pos2(cap_rect.left(), cy - cap_galley.size().y / 2.0),
        cap_galley,
        MUTED(),
    );

    // Name: x in [18, cap.left-10] — the flexible element, truncates with
    // ellipsis instead of ever wrapping or pushing the eject button.
    //
    // Crash fix (2026-07-07, second recurrence of the same symptom after the
    // ID-collision fix): on a narrow/transitional frame (e.g. mid window
    // resize), `cap_rect.left() - 10.0` can fall BELOW `rect.left() + 18.0`,
    // producing a NEGATIVE-width rect (`Rect::from_min_max` doesn't clamp).
    // egui's hit_test provisionally picks a widget as `closest_hit` using
    // LOCAL-space distance, then LATER drops any widget whose rect is
    // negative/NaN from the `close` list it's compared against — so a
    // degenerate rect here doesn't fail loudly at the source, it corrupts
    // hit-testing on a LATER frame/click, anywhere in the app (see
    // `egui-0.34.3/src/hit_test.rs` lines 68-70 vs. 91). `.max(20.0)`
    // guarantees the name always gets at least a sliver of width, matching
    // the same defensive pattern `path_row`'s `field_rect` already uses.
    let name_right = (cap_rect.left() - 10.0).max(rect.left() + 18.0 + 20.0);
    let name_rect = egui::Rect::from_min_max(
        egui::pos2(rect.left() + 18.0, rect.top()),
        egui::pos2(name_right, rect.bottom()),
    );
    ui.scope_builder(
        egui::UiBuilder::new()
            .max_rect(name_rect)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
        |ui| {
            ui.add(
                egui::Label::new(RichText::new(name).size(13.0).strong().color(TEXT())).truncate(),
            );
        },
    );

    eject_clicked
}

/// guideline 09 §4.3: conditional status-note row (~13px), indented 18px to
/// align with the name/path rows above it — no longer squeezed under the
/// capacity figure the way it used to be.
#[cfg(test)]
fn volume_note_row(ui: &mut egui::Ui, text: &str, color: Color32) {
    ui.horizontal(|ui| {
        ui.add_space(18.0);
        ui.label(sf_text(text, 12.0, WEIGHT_SEMIBOLD, color));
    });
}

#[cfg(test)]
fn route_step_header(ui: &mut egui::Ui, number: &str, label: &str, color: Color32) {
    ui.horizontal(|ui| {
        egui::Frame::new()
            .fill(tint(color, 38))
            .corner_radius(egui::CornerRadius::same(255))
            .inner_margin(egui::Margin::symmetric(7, 3))
            .show(ui, |ui| {
                ui.label(sf_text(number, 12.0, WEIGHT_BOLD, color));
            });
        ui.label(sf_text(label, 12.0, WEIGHT_BOLD, TEXT()));
    });
}

#[cfg(test)]
fn route_path_step(
    ui: &mut egui::Ui,
    number: &str,
    label: &str,
    path: &str,
    color: Color32,
    help: &str,
) {
    nested_frame().show(ui, |ui| {
        route_step_header(ui, number, label, color);
        ui.add_space(7.0);
        let value = if path.trim().is_empty() {
            tr("route.unassigned").to_string()
        } else {
            path.to_string()
        };
        ui.add(
            egui::Label::new(RichText::new(value).monospace().size(12.0).color(
                if path.trim().is_empty() {
                    MUTED()
                } else {
                    TEXT_SOFT()
                },
            ))
            .truncate(),
        )
        .on_hover_text(if path.trim().is_empty() { help } else { path });
        ui.add_space(5.0);
        ui.label(RichText::new(help).size(12.0).color(MUTED()));
    });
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

fn column_resize_handle(ui: &mut egui::Ui, id: &str, height: f32, width: f32) -> f32 {
    let (rect, response) = ui
        .push_id(id, |ui| {
            ui.allocate_exact_size(egui::vec2(width.max(6.0), height), egui::Sense::drag())
        })
        .inner;
    let response = response.on_hover_cursor(egui::CursorIcon::ResizeHorizontal);
    let color = if response.dragged() || response.hovered() {
        tint(ACCENT(), 120)
    } else {
        hairline_color()
    };
    ui.painter().line_segment(
        [
            egui::pos2(rect.center().x, rect.top() + 8.0),
            egui::pos2(rect.center().x, rect.bottom() - 8.0),
        ],
        Stroke::new(if response.hovered() { 2.0 } else { 1.0_f32 }, color),
    );
    response.drag_delta().x
}

impl eframe::App for NativeApp {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        sync_appearance(ctx, &self.text_value("appearance"));
        if ctx.input(|i| i.viewport().close_requested()) {
            let should_close = close_policy(
                crate::server::runner::any_job_running(),
                !crate::server::runner::queued_jobs().is_empty(),
                confirm_close_with_job,
            );
            if !should_close {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            }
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
                ui.vertical(|ui| {
                    self.header(ui);
                    self.gate_strip(ui);
                    ui.add_space(1.0); // let the header's border show under the gate strip
                    let sticky_hero = sticky_hero_for_height(ui.ctx().content_rect().height());
                    let sticky_height = if sticky_hero {
                        // Progress and notices make the footer grow.
                        self.sticky_hero_height.max(STICKY_HERO_HEIGHT)
                    } else {
                        0.0
                    };
                    let gap = ui.spacing().item_spacing.y;
                    let body_height = (ui.available_height() - sticky_height - gap).max(1.0);
                    ui.allocate_ui_with_layout(
                        egui::vec2(ui.available_width(), body_height),
                        egui::Layout::top_down(egui::Align::Min),
                        |ui| {
                            egui::ScrollArea::vertical()
                                .id_salt("main_body_scroll")
                                .auto_shrink([false, false])
                                .show(ui, |ui| {
                                    ui.set_min_width(ui.available_width());
                                    self.body(ui);
                                });
                        },
                    );
                    if sticky_hero {
                        let footer = egui::Frame::new()
                            .fill(SURFACE_1())
                            .stroke(Stroke::new(1.0_f32, tint(MUTED(), 52)))
                            .inner_margin(egui::Margin::symmetric(20, 8))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                self.hero_section(ui);
                            });
                        let used = footer.response.rect.height();
                        if (used - self.sticky_hero_height).abs() > 0.5 {
                            self.sticky_hero_height = used;
                            ui.ctx().request_repaint();
                        }
                    }
                });
            });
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
    /// Fixed 56px top bar: logo + app name, identity readout, status pill,
    /// and the Card Release Gate control at the far right.
    ///
    /// Brand mark (2026-07-07, `Downloads/brand/onset-offload-logo/`):
    /// painter-drawn symbol (ring+check+chevron, monochrome theme text
    /// color — never the accent, per the brand's own rule) plus a stacked
    /// ONSET/OFFLOAD wordmark. Tracking on both lines is the same
    /// letter-spacing⁄font-size ratio as the design's reference SVG
    /// (`logo-horizontal.svg`: 9/39 for ONSET, 17.5/12.5 for OFFLOAD — the
    /// wider OFFLOAD ratio is what stretches 7 small letters out to
    /// ONSET's width despite the smaller font).
    pub(crate) fn header(&mut self, ui: &mut egui::Ui) {
        panel_frame_header().show(ui, |ui| {
            ui.set_height(56.0);
            ui.horizontal_centered(|ui| {
                ui.add_space(4.0);
                let symbol_rect = brand_symbol_rect(ui, 27.0);
                draw_brand_symbol(ui.painter(), symbol_rect, TEXT(), true);
                ui.add_space(10.0);
                ui.vertical(|ui| {
                    ui.add_space(4.0);
                    ui.label(
                        sf_text("ONSET", 13.0, WEIGHT_MEDIUM, TEXT())
                            .extra_letter_spacing(13.0 * (9.0 / 39.0)),
                    );
                    ui.label(
                        sf_text("OFFLOAD", 9.0, 400, MUTED())
                            .extra_letter_spacing(9.0 * (17.5 / 12.5)),
                    );
                });
                ui.add_space(14.0);
                let (div, _) = ui.allocate_exact_size(egui::vec2(1.0, 20.0), egui::Sense::hover());
                ui.painter().rect_filled(div, 0, hairline_color());
                ui.add_space(14.0);
                self.identity_readout(ui);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    self.gate_control(ui);
                    ui.add_space(12.0);
                    self.status_pill(ui);
                });
            });
        });
    }

    /// `2026-07-04 · EP101 · Day01 · MU` + `Roll <resolved>`, all derived from
    /// the identity fields (and the last computed plan, when it resolves the
    /// roll) — never independently edited from here.
    pub(crate) fn identity_readout(&self, ui: &mut egui::Ui) {
        let ident = format!(
            "{} · {} · {} · {}",
            self.text_value("date"),
            self.text_value("episode_block"),
            self.text_value("day"),
            self.text_value("unit"),
        );
        ui.label(RichText::new(ident).size(13.0).color(TEXT_SOFT()));
        ui.label(RichText::new(" · ").size(13.0).color(FAINT()));
        ui.label(RichText::new("Roll").size(13.0).color(MUTED()));
        let roll = self
            .current_plan
            .as_ref()
            .map(|p| p.roll.clone())
            .unwrap_or_else(|| self.text_value("roll"));
        // Design v2 §A4: the Roll is the most-glanced-at datum on screen —
        // it was living at the same level as plain metadata (13/600); now
        // 15/700, matching the header's own title weight.
        ui.label(sf_text(roll, 15.0, WEIGHT_BOLD, TEXT()));
    }

    pub(crate) fn status_pill(&self, ui: &mut egui::Ui) {
        let color = self.display_status_color();
        egui::Frame::new()
            .fill(SURFACE_3())
            .corner_radius(egui::CornerRadius::same(255))
            .inner_margin(egui::Margin::symmetric(12, 6))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    let (dot, _) =
                        ui.allocate_exact_size(egui::vec2(8.0, 13.0), egui::Sense::hover());
                    if self.status_glow() {
                        ui.painter()
                            .circle_filled(dot.center(), 4.0, tint(color, 76));
                    }
                    ui.painter().circle_filled(dot.center(), 4.0, color);
                    ui.label(sf_text(
                        self.display_status(),
                        13.0,
                        WEIGHT_SEMIBOLD,
                        TEXT(),
                    ));
                });
            });
    }

    /// Disk-first workspace. Assignment is the hero interaction; operational
    /// metadata and logs live in a secondary workbench below it.
    pub(crate) fn body(&mut self, ui: &mut egui::Ui) {
        ui.add_space(BODY_TOP_GAP);
        ui.horizontal(|ui| {
            ui.add_space(20.0);
            ui.allocate_ui_with_layout(
                egui::vec2((ui.available_width() - 40.0).max(1.0), 0.0),
                egui::Layout::top_down(egui::Align::Min),
                |ui| self.disk_assignment_board_panel(ui),
            );
            ui.add_space(20.0);
        });
        ui.add_space(12.0);
        let lower_height = (ui.clip_rect().height() - BODY_BOTTOM_MARGIN).clamp(240.0, 720.0);
        ui.horizontal(|ui| {
            ui.add_space(20.0);
            ui.allocate_ui_with_layout(
                egui::vec2((ui.available_width() - 40.0).max(1.0), lower_height),
                egui::Layout::top_down(egui::Align::Min),
                |ui| self.lower_workbench(ui, lower_height),
            );
            ui.add_space(20.0);
        });
    }

    /// Spatial assignment board: source on the left,
    /// unassigned physical media in the centre, destinations grouped right.
    pub(crate) fn disk_assignment_board_panel(&mut self, ui: &mut egui::Ui) {
        let board =
            disk_assignment_board_model(&self.config, &self.locations, &self.path_overrides);
        let locked = self.is_job_running();
        let required_bytes = self
            .current_plan
            .as_ref()
            .and_then(|plan| plan.source_gb)
            .map(|gb| (gb * 1_073_741_824.0).ceil() as u64);
        let mut action = None;

        panel_frame().show(ui, |ui| {
            ui.horizontal(|ui| {
                app_icon(ui, AppIcon::Ingest, 14.0, MUTED());
                ui.add_space(5.0);
                ui.vertical(|ui| {
                    ui.label(sf_text(tr("board.title"), 16.0, WEIGHT_BOLD, TEXT()));
                    ui.label(
                        RichText::new(tr("board.subtitle"))
                            .size(12.0)
                            .color(MUTED()),
                    );
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if locked {
                        status_icon_chip(ui, AppIcon::Lock, tr("board.locked"), WARN());
                    } else if board.is_ready() {
                        status_icon_chip(ui, AppIcon::Ingest, tr("board.ready"), ACCENT());
                    } else if required_board_roles_assigned(&board) {
                        status_text_chip(ui, tr("board.needs_attention"), WARN());
                    } else {
                        status_text_chip(ui, tr("board.incomplete"), WARN());
                    }
                });
            });
            ui.add_space(10.0);
            egui::Frame::new()
                .fill(SURFACE_2())
                .stroke(hairline_stroke())
                .corner_radius(egui::CornerRadius::same(10))
                .inner_margin(egui::Margin::symmetric(10, 7))
                .show(ui, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(sf_text(
                            format!("1 · {}", tr("route.preset")),
                            12.0,
                            WEIGHT_SEMIBOLD,
                            TEXT_SOFT(),
                        ));
                        self.board_preset_picker(ui);
                        ui.label(
                            RichText::new(tr("route.preset_help"))
                                .size(12.0)
                                .color(MUTED()),
                        );
                    });
                });
            ui.add_space(8.0);

            let width = ui.available_width();
            let board_row_height = 224.0;
            let handle_width = 8.0;
            let min_source = 220.0;
            let min_tray = 280.0;
            let min_dest = 270.0;
            let wide_minimum = min_source + min_tray + min_dest + handle_width * 2.0;
            if width < wide_minimum {
                ui.vertical(|ui| {
                    action = self.board_source_region(ui, &board, required_bytes, locked, 190.0);
                    ui.add_space(10.0);
                    self.unassigned_disk_tray(ui, &board, locked);
                    ui.add_space(10.0);
                    let destination_action =
                        self.board_destination_region(ui, &board, required_bytes, locked);
                    if action.is_none() {
                        action = destination_action;
                    }
                });
            } else {
                let usable_width = (width - handle_width * 2.0).max(1.0);
                let max_source = (usable_width - min_tray - min_dest).max(min_source);
                let source_w = self.media_panel_width.clamp(min_source, max_source);
                let max_dest = (usable_width - min_tray - source_w).max(min_dest);
                let dest_w = self.destination_panel_width.clamp(min_dest, max_dest);
                let tray_w = (usable_width - source_w - dest_w).max(min_tray);
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    ui.allocate_ui_with_layout(
                        egui::vec2(source_w, 0.0),
                        egui::Layout::top_down(egui::Align::Min),
                        |ui| {
                            action = self.board_source_region(
                                ui,
                                &board,
                                required_bytes,
                                locked,
                                board_row_height,
                            );
                        },
                    );
                    let source_delta = column_resize_handle(
                        ui,
                        "board_source_resize",
                        board_row_height,
                        handle_width,
                    );
                    if source_delta != 0.0 {
                        self.media_panel_width =
                            (source_w + source_delta).clamp(min_source, max_source);
                    }
                    ui.allocate_ui_with_layout(
                        egui::vec2(tray_w, 0.0),
                        egui::Layout::top_down(egui::Align::Min),
                        |ui| self.unassigned_disk_tray(ui, &board, locked),
                    );
                    let destination_delta = column_resize_handle(
                        ui,
                        "board_destination_resize",
                        board_row_height,
                        handle_width,
                    );
                    if destination_delta != 0.0 {
                        self.destination_panel_width =
                            (dest_w - destination_delta).clamp(min_dest, max_dest);
                    }
                    ui.allocate_ui_with_layout(
                        egui::vec2(dest_w, 0.0),
                        egui::Layout::top_down(egui::Align::Min),
                        |ui| {
                            let destination_action =
                                self.board_destination_region(ui, &board, required_bytes, locked);
                            if action.is_none() {
                                action = destination_action;
                            }
                        },
                    );
                });
            }

            ui.add_space(4.0);
            self.board_flow_strip(ui, &board);
            if !sticky_hero_for_height(ui.ctx().content_rect().height()) {
                ui.add_space(8.0);
                self.hero_section(ui);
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
                                    .corner_radius(egui::CornerRadius::same(10))
                                    .inner_margin(egui::Margin::symmetric(12, 8))
                                    .show(ui, |ui| {
                                        ui.horizontal(|ui| {
                                            let (icon_rect, _) = ui.allocate_exact_size(
                                                egui::vec2(30.0, 30.0),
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
                                                12.0,
                                                WEIGHT_SEMIBOLD,
                                                TEXT(),
                                            ));
                                        });
                                    });
                            });
                    }
                }
            }
        });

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
    }

    fn board_source_region(
        &mut self,
        ui: &mut egui::Ui,
        board: &DiskAssignmentBoardModel,
        required_bytes: Option<u64>,
        locked: bool,
        height: f32,
    ) -> Option<BoardAction> {
        let candidate = self.active_board_candidate(board);
        let conflict = candidate
            .as_ref()
            .and_then(|card| assignment_conflict(board, card, DiskRole::Source, required_bytes));
        self.board_slot(
            ui,
            board.slot(DiskRole::Source),
            candidate.as_ref(),
            conflict,
            locked,
            height,
        )
    }

    fn board_destination_region(
        &mut self,
        ui: &mut egui::Ui,
        board: &DiskAssignmentBoardModel,
        required_bytes: Option<u64>,
        locked: bool,
    ) -> Option<BoardAction> {
        let candidate = self.active_board_candidate(board);
        let primary_conflict = candidate
            .as_ref()
            .and_then(|card| assignment_conflict(board, card, DiskRole::Primary, required_bytes));
        let mut action = self.board_slot(
            ui,
            board.slot(DiskRole::Primary),
            candidate.as_ref(),
            primary_conflict,
            locked,
            120.0,
        );
        ui.add_space(4.0);
        let candidate = self.active_board_candidate(board);
        let backup_conflict = candidate
            .as_ref()
            .and_then(|card| assignment_conflict(board, card, DiskRole::Backup, required_bytes));
        let backup_action = self.board_slot(
            ui,
            board.slot(DiskRole::Backup),
            candidate.as_ref(),
            backup_conflict,
            locked,
            120.0,
        );
        if action.is_none() {
            action = backup_action;
        }
        action
    }

    fn board_flow_strip(&self, ui: &mut egui::Ui, board: &DiskAssignmentBoardModel) {
        let active = self.current_job_id.is_some();
        let backup_assigned = board.backup.card.is_some();
        let route_slots = if backup_assigned { 3.0 } else { 2.0 };
        let slot_ready = |slot: &crate::gui_model::AssignmentSlotState| {
            slot.card
                .as_ref()
                .is_some_and(|card| card.connected && slot.conflict.is_none())
        };
        let assigned_slots = [
            slot_ready(&board.source),
            slot_ready(&board.primary),
            backup_assigned && slot_ready(&board.backup),
        ]
        .into_iter()
        .filter(|assigned| *assigned)
        .count() as f32;
        let fraction = if active {
            self.progress_value()
        } else {
            (assigned_slots / route_slots).clamp(0.0, 1.0)
        };
        let destination = if backup_assigned {
            tr("board.flow.dual")
        } else {
            tr("board.flow.single")
        };
        let status = if active {
            trf(
                "board.flow.copying",
                &[("pct", &self.progress_percent().to_string())],
            )
        } else if board.is_ready() {
            tr("board.ready").to_string()
        } else if required_board_roles_assigned(board) {
            tr("board.needs_attention").to_string()
        } else {
            tr("board.flow.prepare").to_string()
        };

        ui.horizontal(|ui| {
            ui.label(sf_text(
                tr("board.flow.source"),
                12.0,
                WEIGHT_SEMIBOLD,
                TEXT(),
            ));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(sf_text(destination, 12.0, WEIGHT_SEMIBOLD, TEXT()));
                ui.label(RichText::new(status).size(12.0).color(MUTED()));
            });
        });

        let (rect, response) =
            ui.allocate_exact_size(egui::vec2(ui.available_width(), 22.0), egui::Sense::hover());
        let start = egui::pos2(rect.left() + 6.0, rect.center().y);
        let end = egui::pos2(rect.right() - 6.0, rect.center().y);
        let progress_end = egui::pos2(egui::lerp(start.x..=end.x, fraction), rect.center().y);
        let painter = ui.painter_at(rect);
        painter.add(egui::Shape::line(
            vec![start, end],
            Stroke::new(3.0_f32, tint(MUTED(), 80)),
        ));
        painter.add(egui::Shape::line(
            vec![start, progress_end],
            Stroke::new(3.0_f32, ACCENT()),
        ));
        painter.circle_filled(start, 4.5, route_endpoint_color(&board.source));
        let destination_color = if board.is_ready() {
            ACCENT()
        } else if board.primary.card.is_some() {
            WARN()
        } else {
            MUTED()
        };
        painter.circle_filled(end, 4.5, destination_color);
        response.on_hover_text(tr("board.flow.help"));
    }

    fn board_preset_picker(&mut self, ui: &mut egui::Ui) {
        let selected = self.text_value("preset");
        let presets = self.presets.clone();
        let active_label = presets
            .iter()
            .find(|preset| preset.get("id").and_then(Value::as_str) == Some(&selected))
            .map(|preset| self.preset_label(preset))
            .unwrap_or_else(|| tr("route.preset_none").to_string());
        egui::ComboBox::from_id_salt("board_preset")
            .selected_text(active_label)
            .width(190.0)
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

    fn unassigned_disk_tray(
        &mut self,
        ui: &mut egui::Ui,
        board: &DiskAssignmentBoardModel,
        locked: bool,
    ) {
        egui::Frame::new()
            .fill(SURFACE_2())
            .stroke(hairline_stroke())
            .corner_radius(egui::CornerRadius::same(16))
            .inner_margin(egui::Margin::same(12))
            .show(ui, |ui| {
                ui.set_min_height(200.0);
                ui.horizontal(|ui| {
                    ui.label(sf_text(tr("board.detected"), 13.0, WEIGHT_SEMIBOLD, TEXT()));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        self.auto_badge(ui, "Auto · 4s");
                    });
                });
                ui.label(
                    RichText::new(tr("board.detected_help"))
                        .size(12.0)
                        .color(MUTED()),
                );
                ui.add_space(10.0);
                if board.unassigned.is_empty() {
                    let (empty_rect, _) = ui.allocate_exact_size(
                        egui::vec2(ui.available_width(), 126.0),
                        egui::Sense::hover(),
                    );
                    let center = egui::pos2(empty_rect.center().x, empty_rect.center().y - 12.0);
                    let media_rect = egui::Rect::from_center_size(center, egui::vec2(48.0, 48.0));
                    draw_media_thumbnail(
                        ui.painter(),
                        media_rect,
                        AppIcon::StorageDrive,
                        FAINT(),
                        PhysicalMediaState::Warning,
                    );
                    let plus_rect = egui::Rect::from_center_size(
                        media_rect.right_bottom() - egui::vec2(3.0, 3.0),
                        egui::vec2(19.0, 19.0),
                    );
                    ui.painter()
                        .circle_filled(plus_rect.center(), 10.0, SURFACE_2());
                    draw_app_icon(ui.painter(), plus_rect, AppIcon::Plus, FAINT());
                    ui.painter().text(
                        egui::pos2(center.x, center.y + 32.0),
                        egui::Align2::CENTER_TOP,
                        tr("board.empty_tray"),
                        egui::FontId::new(12.0, egui::FontFamily::Proportional),
                        MUTED(),
                    );
                } else {
                    let gap = 8.0;
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = gap;
                        for card in &board.unassigned {
                            let selected =
                                self.selected_disk_path.as_deref() == Some(card.path.as_str());
                            let response = disk_card(
                                ui,
                                ("board_disk", &card.path),
                                card,
                                selected,
                                locked,
                                ui.available_width(),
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
            });
    }

    fn board_slot(
        &mut self,
        ui: &mut egui::Ui,
        slot: &crate::gui_model::AssignmentSlotState,
        candidate: Option<&DiskCardState>,
        candidate_conflict: Option<AssignmentConflict>,
        locked: bool,
        min_height: f32,
    ) -> Option<BoardAction> {
        let role = slot.role;
        let conflict_visual = |conflict: Option<&AssignmentConflict>| {
            if matches!(conflict, Some(AssignmentConflict::MissingPhysicalIdentity)) {
                SlotVisualState::Warning
            } else {
                SlotVisualState::Invalid
            }
        };
        let visual = if locked {
            SlotVisualState::Locked
        } else if candidate.is_some() {
            if candidate_conflict.is_some() {
                conflict_visual(candidate_conflict.as_ref())
            } else {
                SlotVisualState::Valid
            }
        } else if slot.conflict.is_some() {
            conflict_visual(slot.conflict.as_ref())
        } else if slot.card.is_some() {
            SlotVisualState::Assigned
        } else {
            SlotVisualState::Empty
        };
        let (label, helper) = match role {
            DiskRole::Source => (tr("role.source"), tr("board.source_empty")),
            DiskRole::Primary => (tr("role.primary"), tr("board.primary_empty")),
            DiskRole::Backup => (tr("role.backup"), tr("board.backup_empty")),
        };
        let response = assignment_slot(
            ui,
            ("board_slot", role.field()),
            label,
            helper,
            slot,
            visual,
            min_height,
        );
        let drop_released = response.hovered()
            && self.dragged_disk_path.is_some()
            && ui.ctx().input(|input| input.pointer.any_released());
        if (response.clicked() || drop_released) && candidate.is_some() {
            if let Some(conflict) = candidate_conflict {
                return Some(BoardAction::ShowConflict(conflict));
            }
            return Some(BoardAction::Assign {
                role,
                card: candidate.cloned().expect("candidate checked"),
            });
        }
        if let Some(conflict) = &candidate_conflict {
            ui.add_space(4.0);
            let color = if matches!(conflict, AssignmentConflict::MissingPhysicalIdentity) {
                WARN()
            } else {
                FAIL()
            };
            ui.add(
                egui::Label::new(
                    RichText::new(assignment_conflict_label(conflict))
                        .size(12.0)
                        .color(color),
                )
                .wrap(),
            );
        }
        if let Some(card) = &slot.card {
            ui.add_space(5.0);
            ui.horizontal(|ui| {
                if role != DiskRole::Source
                    && card.connected
                    && ui
                        .add_enabled(
                            !locked,
                            styled_button(
                                tr("board.change_folder"),
                                ButtonTone::Ghost,
                                0.0,
                                WEIGHT_MEDIUM,
                            ),
                        )
                        .clicked()
                {
                    return Some(BoardAction::ChoosePath {
                        path: card.path.clone(),
                        project_path: card.project_path.clone(),
                    });
                }
                if ui
                    .add_enabled(
                        !locked,
                        styled_button(tr("board.clear"), ButtonTone::Ghost, 0.0, WEIGHT_MEDIUM),
                    )
                    .clicked()
                {
                    return Some(BoardAction::Clear(role));
                }
                None
            })
            .inner
        } else {
            None
        }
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

    pub(crate) fn lower_workbench(&mut self, ui: &mut egui::Ui, height: f32) {
        panel_frame().show(ui, |ui| {
            let response = collapsible_header_row(
                ui,
                self.ingest_details_open,
                tr("board.details"),
                "list",
                None,
            );
            if response.clicked() {
                self.ingest_details_open = !self.ingest_details_open;
            }
            if !self.ingest_details_open {
                return;
            }
            ui.add_space(8.0);
            let work_height = (height - 76.0).max(180.0);
            let width = ui.available_width();
            if width < 760.0 {
                egui::ScrollArea::vertical()
                    .id_salt("workbench_stacked")
                    .max_height(work_height)
                    .show(ui, |ui| {
                        self.operation_column(ui, 0.0);
                        ui.add_space(12.0);
                        self.journal_column(ui);
                    });
            } else {
                let handle_width = 8.0;
                let min_operation = 360.0;
                let journal_w = self
                    .journal_panel_width
                    .clamp(300.0, (width - min_operation - handle_width).max(300.0));
                let operation_w = (width - journal_w - handle_width).max(min_operation);
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    ui.allocate_ui_with_layout(
                        egui::vec2(operation_w, work_height),
                        egui::Layout::top_down(egui::Align::Min),
                        |ui| {
                            egui::ScrollArea::vertical()
                                .id_salt("workbench_operation")
                                .max_height(work_height)
                                .show(ui, |ui| self.operation_column(ui, work_height));
                        },
                    );
                    let delta = column_resize_handle(
                        ui,
                        "workbench_column_resize",
                        work_height,
                        handle_width,
                    );
                    if delta != 0.0 {
                        let max_journal = (width - min_operation - handle_width).max(300.0);
                        self.journal_panel_width = (journal_w - delta).clamp(300.0, max_journal);
                    }
                    ui.allocate_ui_with_layout(
                        egui::vec2(journal_w, work_height),
                        egui::Layout::top_down(egui::Align::Min),
                        |ui| {
                            egui::ScrollArea::vertical()
                                .id_salt("workbench_journal")
                                .max_height(work_height)
                                .show(ui, |ui| self.journal_column(ui));
                        },
                    );
                });
            }
        });
    }

    /// The operator's actual reading order, kept above the detailed panels:
    /// preset -> original media -> primary copy -> safety copy.  The volume
    /// cards below remain the place where a physical disk is assigned, while
    /// this strip makes the route and every role unambiguous at a glance.
    #[cfg(test)]
    pub(crate) fn workflow_route_panel(&mut self, ui: &mut egui::Ui) {
        panel_frame().show(ui, |ui| {
            ui.horizontal(|ui| {
                panel_icon(ui, "list");
                eyebrow(ui, tr("route.title"));
                ui.add_space(8.0);
                ui.label(
                    RichText::new(tr("route.subtitle"))
                        .size(12.0)
                        .color(MUTED()),
                );
            });
            ui.add_space(10.0);
            let selected = self.text_value("preset");
            let presets = self.presets.clone();
            ui.columns(4, |cols| {
                nested_frame().show(&mut cols[0], |ui| {
                    route_step_header(ui, "1", tr("route.preset"), ACCENT());
                    ui.add_space(7.0);
                    let active_label = presets
                        .iter()
                        .find(|preset| preset.get("id").and_then(Value::as_str) == Some(&selected))
                        .map(|preset| self.preset_label(preset))
                        .unwrap_or_else(|| tr("route.preset_none").to_string());
                    egui::ComboBox::from_id_salt("route_preset")
                        .selected_text(active_label)
                        .width(ui.available_width())
                        .show_ui(ui, |ui| {
                            for preset in &presets {
                                let id = preset.get("id").and_then(Value::as_str).unwrap_or("");
                                let label = self.preset_label(preset);
                                if ui.selectable_label(id == selected, &label).clicked()
                                    && id != selected
                                {
                                    self.config = apply_preset_id(self.config.clone(), id);
                                    self.status =
                                        trf("journal.preset_applied", &[("label", &label)]);
                                    self.save_current_config();
                                    self.maybe_invalidate_plan();
                                }
                            }
                        });
                    ui.add_space(5.0);
                    ui.label(
                        RichText::new(tr("route.preset_help"))
                            .size(12.0)
                            .color(MUTED()),
                    );
                });
                route_path_step(
                    &mut cols[1],
                    "2",
                    tr("role.source"),
                    &self.text_value("source"),
                    ACCENT(),
                    tr("route.source_help"),
                );
                route_path_step(
                    &mut cols[2],
                    "3",
                    tr("role.primary"),
                    &self.text_value("root"),
                    ACCENT(),
                    tr("route.primary_help"),
                );
                route_path_step(
                    &mut cols[3],
                    "4",
                    tr("role.backup"),
                    &self.text_value("root2"),
                    OK(),
                    tr("route.backup_help"),
                );
            });
        });
    }

    // ===================== COLUMN 1 · VOLÚMENES =====================

    #[cfg(test)]
    pub(crate) fn volumes_panel(&mut self, ui: &mut egui::Ui, fill_h: f32) {
        panel_frame().show(ui, |ui| {
            // guideline 09 §0 "regla de oro": el ritmo vertical de este panel
            // no es uniforme (10/10/10, con huecos condicionales de 8 para el
            // enlace de ocultos) — item_spacing en 0 y cada hueco a mano con
            // add_space, nunca el espaciado implícito.
            ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
            if fill_h > 0.0 {
                // Spec: the volumes panel "ocupa toda la columna". Subtract
                // the frame chrome (16px inner margins top+bottom) plus a
                // 4px slack so a rounding hair never summons the scrollbar.
                ui.set_min_height(fill_h - 36.0);
            }
            ui.horizontal(|ui| {
                panel_icon(ui, "drive");
                eyebrow(ui, tr("panel.volumes"));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    self.auto_badge(ui, "Auto · 4s");
                });
            });
            ui.add_space(10.0);
            let visible: Vec<Value> = self
                .locations
                .iter()
                .filter(|loc| {
                    let path = loc.get("path").and_then(Value::as_str).unwrap_or("");
                    !self.ejected.contains(path)
                })
                .cloned()
                .collect();
            if visible.is_empty() {
                ui.vertical_centered(|ui| {
                    ui.add_space(16.0);
                    // Design v2: empty-state text is 13 muted (was the
                    // orphan 12.5).
                    ui.label(
                        RichText::new(tr("volumes.none_mounted"))
                            .size(13.0)
                            .color(MUTED()),
                    );
                    ui.add_space(16.0);
                });
            } else {
                for (index, loc) in visible.iter().enumerate() {
                    if index > 0 {
                        // guideline 09 §3: "add_space(10) entre tarjetas".
                        ui.add_space(10.0);
                    }
                    self.volume_card(ui, loc);
                }
            }
            // guideline 09 §3: "...y tras la última" — one trailing gap
            // whether the last row was a card or the empty state, so the
            // divider below always sits exactly 10px away.
            ui.add_space(10.0);
            let hidden = self.ejected.len();
            if hidden > 0 {
                if ui
                    .add(
                        egui::Label::new(
                            RichText::new(trf(
                                "volumes.show_hidden",
                                &[("hidden", &hidden.to_string())],
                            ))
                            .size(12.0)
                            .color(ink(ACCENT())),
                        )
                        .sense(egui::Sense::click()),
                    )
                    .clicked()
                {
                    self.ejected.clear();
                }
                ui.add_space(8.0);
            }
            hairline(ui);
            ui.add_space(10.0);
            // v3.5: "Asignar manualmente" (3 global pick buttons) is retired
            // — each volume now has its own row-2 path editor. In its place,
            // "Accesos Rápidos": a real history of paths used (not a
            // favorites list), most-recent-first, deduped, capped at 4.
            ui.label(
                RichText::new(tr("volumes.quick_access"))
                    .size(12.0)
                    .strong()
                    .color(MUTED()),
            );
            ui.add_space(6.0);
            let history = self.path_history();
            if history.is_empty() {
                ui.label(
                    RichText::new(tr("volumes.quick_access_empty"))
                        .size(12.0)
                        .color(MUTED()),
                );
            } else {
                let mut applied: Option<String> = None;
                for entry in &history {
                    let resp = ui
                        .add(
                            egui::Button::new(
                                RichText::new(entry)
                                    .monospace()
                                    .size(12.0)
                                    .color(TEXT_SOFT()),
                            )
                            .fill(SURFACE_3())
                            .stroke(Stroke::NONE)
                            .corner_radius(egui::CornerRadius::same(7))
                            .min_size(egui::vec2(ui.available_width(), 26.0))
                            .truncate(),
                        )
                        .on_hover_text(entry);
                    if resp.clicked() {
                        applied = Some(entry.clone());
                    }
                    ui.add_space(SPACE_1);
                }
                if let Some(picked) = applied {
                    self.apply_quick_access(&picked);
                }
            }
        });
    }

    /// Small blinking "AUTO" badge (accent while live-refreshing, static gray
    /// when the operator has paused auto-refresh).
    pub(crate) fn auto_badge(&mut self, ui: &mut egui::Ui, label: &str) {
        let color = if self.auto_refresh { ACCENT() } else { MUTED() };
        // Design v2 §A2: 10px was the type scale's absolute floor with no
        // real role — 11/600 is the honest minimum for a badge read at a
        // glance. Design v3 §Casing: no uppercase/tracking (see `eyebrow`).
        if ui
            .add(
                egui::Label::new(sf_text(label, 12.0, WEIGHT_SEMIBOLD, color))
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

    /// Slim usage bar (fill = used fraction, tinted by the assigned role's
    /// color; warn tint when nearly full regardless of role), animated ~0.18s.
    #[cfg(test)]
    pub(crate) fn usage_bar(&self, ui: &mut egui::Ui, path: &str, used: f32, tint_color: Color32) {
        let animated =
            ui.ctx()
                .animate_value_with_time(egui::Id::new(("usage_bar", path)), used, 0.18);
        let width = ui.available_width();
        let (rect, _) = ui.allocate_exact_size(egui::vec2(width, 4.0), egui::Sense::hover());
        let painter = ui.painter();
        painter.rect_filled(rect, egui::CornerRadius::same(2), veil(20));
        if animated > 0.0 {
            let mut fill = rect;
            fill.set_width((rect.width() * animated).max(3.0));
            painter.rect_filled(fill, egui::CornerRadius::same(2), tint_color);
        }
    }

    /// guideline 09 §4.2: destination-path row, fixed height 24px, indented
    /// 18px (aligned with the name above it). Text field flexible,
    /// "Elegir…" auto-width (measured text + 8px padding each side), gap 6
    /// between them. Bound to the same `path_edit_buffer`/`commit_path_override`
    /// wiring v3.5 introduced — only the geometry changed here.
    #[cfg(test)]
    fn path_row(&mut self, ui: &mut egui::Ui, path: &str, project_path: &str, locked: bool) {
        let (rect, _) =
            ui.allocate_exact_size(egui::vec2(ui.available_width(), 24.0), egui::Sense::hover());
        let natural = project_path.to_string();
        let vol_path = path.to_string();
        let seed = self.effective_dest_path(&vol_path, &natural);

        let indent = 18.0;
        let gap = 6.0;
        let choose_label = tr("volumes.choose_path");
        let choose_galley = ui.painter().layout_no_wrap(
            choose_label.to_string(),
            egui::FontId::new(12.0, weight_family(WEIGHT_MEDIUM)),
            MUTED(),
        );
        // 8px padding each side (§4.2) PLUS egui's own internal
        // `button_padding` (4px each side by default) that `egui::Button`
        // adds on top of whatever rect it's given — omitting it was making
        // "Elegir…" wrap to two lines instead of staying on one.
        let internal_pad = ui.spacing().button_padding.x;
        let button_w = choose_galley.size().x + 16.0 + internal_pad * 2.0;

        let field_rect = egui::Rect::from_min_size(
            egui::pos2(rect.left() + indent, rect.top()),
            egui::vec2((rect.width() - indent - gap - button_w).max(60.0), 24.0),
        );
        let button_rect = egui::Rect::from_min_size(
            egui::pos2(field_rect.right() + gap, rect.top()),
            egui::vec2(button_w, 24.0),
        );

        let text_resp = {
            let entry = self
                .path_edit_buffer
                .entry(vol_path.clone())
                .or_insert_with(|| seed.clone());
            put_enabled(
                ui,
                field_rect,
                !locked,
                egui::TextEdit::singleline(entry)
                    .background_color(SURFACE_3())
                    .text_color(TEXT_SOFT())
                    .font(egui::FontId::monospace(11.0))
                    .margin(egui::Margin::symmetric(8, 4)),
            )
        };
        if text_resp.gained_focus() {
            self.last_focused_vol = Some(vol_path.clone());
        }
        if text_resp.lost_focus() {
            let typed = self
                .path_edit_buffer
                .get(&vol_path)
                .cloned()
                .unwrap_or_default();
            self.commit_path_override(&vol_path, &natural, &typed);
        }

        let choose_clicked = put_enabled(
            ui,
            button_rect,
            !locked,
            egui::Button::new(sf_text(choose_label, 12.0, WEIGHT_MEDIUM, MUTED()))
                .fill(SURFACE_3())
                .stroke(Stroke::NONE)
                .corner_radius(egui::CornerRadius::same(6)),
        )
        .clicked();
        if choose_clicked {
            self.choose_volume_path(&vol_path, &natural);
        }
    }

    #[cfg(test)]
    pub(crate) fn volume_card(&mut self, ui: &mut egui::Ui, loc: &Value) {
        let name = loc
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or(tr("label.disk_fallback"));
        let path = loc.get("path").and_then(Value::as_str).unwrap_or("");
        let project_path = loc
            .get("project_path")
            .and_then(Value::as_str)
            .unwrap_or(path);
        // v3.5: the role check (and the segmented control below) must key
        // off the EFFECTIVE path — an override already normalized into
        // config["root"/"root2"] no longer equals the volume's natural
        // `project_path`, and comparing against the stale natural value
        // would make an already-assigned card show as unassigned.
        let effective_path = self.effective_dest_path(path, project_path);
        let role = self.location_role(path, &effective_path);
        let used = usage_fraction(loc);
        let low = used.map(|u| u >= 0.9).unwrap_or(false);
        let dot_color = if low {
            WARN()
        } else {
            role.map(slot_accent).unwrap_or(FAINT())
        };
        let locked = self.is_job_running();
        let mut eject_clicked = false;
        // Crash fix: every volume card renders the SAME sequence of widgets
        // (eject button placed via `ui.put`, a name-label `scope_builder`,
        // a TextEdit + "Elegir…" button). Without an explicit per-card ID
        // salt, egui auto-generates widget IDs from call order alone — with
        // 2+ cards calling identical code, their eject buttons/TextEdits
        // collide on the SAME id. That corrupts egui's cross-frame widget
        // rect cache and surfaces later as a panic in
        // `egui::hit_test::hit_test` (`Option::unwrap()` on `None`) on an
        // unrelated click anywhere in the app — reproduced by clicking
        // "Conectar S3". `role_segmented_control` already guards itself
        // this same way (`ui.push_id(("role", path), ...)`); the identity
        // and path rows never got the same treatment when they moved to
        // manual rects in v3.6a. Salting the whole card by `path` (stable,
        // unique per mounted volume) fixes both rows at once.
        ui.push_id(("volume_card", path), |ui| {
            nested_frame().show(ui, |ui| {
                ui.set_width(ui.available_width());
                // guideline 09 §0/§4 "regla de oro": el ritmo interno de la
                // tarjeta NO es uniforme (4/8/8, más 4 condicional para la nota)
                // — item_spacing en 0, cada hueco a mano. La fila de identidad y
                // el control de rol usan rects manuales (§4.1/§4.5) en vez de
                // layout automático, para que su alineación no dependa en
                // absoluto del item_spacing heredado.
                ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);

                eject_clicked = volume_identity_row(ui, name, loc, dot_color);
                ui.add_space(4.0);

                // v3.5 row 2: editable destination path — bound to a SEPARATE
                // live scratch buffer (`path_edit_buffer`), never to
                // `path_overrides` directly — the latter is what role detection
                // reads, and a widget mutating it on every keystroke would make
                // an already-assigned destination stop matching its config
                // value the instant the operator starts typing (see
                // `commit_path_override`'s doc comment). Only blur
                // (`commit_path_override`) normalizes + propagates into config.
                self.path_row(ui, path, project_path, locked);

                // guideline 09 §4.3: conditional note, its own indented row —
                // NOT squeezed under the capacity figure in row 1.
                if low {
                    ui.add_space(4.0);
                    volume_note_row(ui, tr("volumes.almost_full"), WARN());
                }

                ui.add_space(8.0);
                self.usage_bar(ui, path, used.unwrap_or(0.0), dot_color);
                ui.add_space(8.0);
                ui.add_enabled_ui(!locked, |ui| {
                    if let Some(field) = role_segmented_control(ui, ("role", path), role) {
                        if field == "none" {
                            if let Some(current) = role {
                                self.clear_path(current);
                            }
                        } else {
                            let value = if field == "source" {
                                path.to_string()
                            } else {
                                self.effective_dest_path(path, project_path)
                            };
                            self.assign_path(field, &value);
                        }
                    }
                });
            });
        });
        if eject_clicked {
            if let Some(current) = role {
                self.clear_path(current);
            }
            self.path_overrides.remove(path);
            self.path_edit_buffer.remove(path);
            if self.last_focused_vol.as_deref() == Some(path) {
                self.last_focused_vol = None;
            }
            self.ejected.insert(path.to_string());
        }
    }

    // ===================== COLUMN 2 · OPERACIÓN =====================

    pub(crate) fn operation_column(&mut self, ui: &mut egui::Ui, viewport_h: f32) {
        self.plan_panel(ui);
        ui.add_space(12.0);
        // Advanced configuration used to be the final item below a growing
        // log, so operators discovered it only by accident. Keep its compact
        // header next to the plan it modifies, before the primary action.
        self.project_advanced_editor(ui);
        if self.current_plan.is_some() {
            ui.add_space(12.0);
            self.review_panel(ui);
        }
        if self.job_card_visible() {
            ui.add_space(12.0);
            self.job_card(ui);
        }
        if !queued_jobs().is_empty() {
            ui.add_space(12.0);
            self.queue_panel(ui);
        }
        ui.add_space(12.0);
        // Spec: the engine log is flex-grow — it absorbs whatever the
        // column has left, keeping the collapsed editor's slot below it.
        let log_budget = log_fill_height(
            viewport_h,
            ui.min_rect().height(),
            self.project_advanced_open,
        );
        self.log_panel(ui, log_budget);
    }

    /// "En cola" list under the job card: one row per queued
    /// intake with its frozen label and a [×] to cancel it.
    pub(crate) fn queue_panel(&mut self, ui: &mut egui::Ui) {
        let labels = queued_jobs();
        let mut cancel_index: Option<usize> = None;
        panel_frame().show(ui, |ui| {
            eyebrow(ui, tr("queue.title"));
            ui.add_space(8.0);
            self.queue_paused_row(ui);
            for (i, label) in labels.iter().enumerate() {
                // Same guard as volume_card/review_panel: a fresh
                // `ui.horizontal` per row with an unsalted "×" button would
                // collide auto-generated ids across rows once 2+ jobs are
                // queued. `i` is stable for the duration of this render pass.
                ui.push_id(("queue_row", i), |ui| {
                    ui.horizontal(|ui| {
                        // Design v2 §A3: 12.5 -> 13 (orphan value, whole app).
                        ui.label(
                            RichText::new(format!("{}. {label}", i + 1))
                                .size(13.0)
                                .color(TEXT_SOFT()),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui
                                .add(
                                    egui::Button::new(RichText::new("×").size(13.0).color(MUTED()))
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
        });
        if let Some(i) = cancel_index {
            cancel_queued(i);
            self.set_status(StatusTone::Idle, tr("queue.cancelled"));
        }
    }

    /// With the disks in place, the plan only needs computing: do not ask for
    /// an assignment that is already done.
    pub(crate) fn plan_hint_key(&self) -> &'static str {
        if self.route_ready() {
            "plan.ready_hint"
        } else {
            "plan.empty_hint"
        }
    }

    pub(crate) fn plan_panel(&mut self, ui: &mut egui::Ui) {
        panel_frame().show(ui, |ui| {
            ui.horizontal(|ui| {
                panel_icon(ui, "list");
                eyebrow(ui, tr("plan.title"));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(RichText::new(tr("plan.subtitle")).size(12.0).color(MUTED()));
                });
            });
            ui.add_space(12.0);
            let plan = self.current_plan.clone();
            let stale = match &plan {
                Some(plan) => {
                    ui.horizontal(|ui| {
                        plan_stat(ui, tr("plan.shootday"), &plan.shootday);
                        ui.add_space(20.0);
                        plan_stat(ui, tr("plan.roll_resolved"), &plan.roll);
                        ui.add_space(20.0);
                        if let Some(gb) = plan.source_gb {
                            plan_stat(ui, tr("plan.source_size"), &format!("{:.1} GB", gb));
                        }
                        // Card-signatures table: WHOSE card the source is
                        // ("Sony · XAVC S") — a wrong card caught at a glance.
                        if let Some(card) = &plan.source_card {
                            ui.add_space(20.0);
                            plan_stat(ui, tr("plan.source_card"), card);
                        }
                    });
                    // Garantía #1: the source is the INTERIOR of a card
                    // (PRIVATE/M4ROOT/CLIP, CONTENTS/VIDEO). It would copy
                    // verified — and lose the sidecars (or P2's audio) when
                    // the card is formatted. Amber: warning, never a block.
                    if let Some((label, root)) = &plan.source_inside_card {
                        ui.add_space(8.0);
                        ui.label(
                            RichText::new(trf(
                                "plan.source_inside_card_warning",
                                &[("label", label), ("root", root)],
                            ))
                            .size(12.0)
                            .strong()
                            .color(ink(WARN())),
                        );
                    }
                    ui.add_space(12.0);
                    for root in &plan.roots {
                        self.render_plan_root(ui, root, plan.largest_file_gb);
                        ui.add_space(8.0);
                    }
                    plan.is_stale(&self.config)
                }
                None => {
                    ui.vertical_centered(|ui| {
                        ui.add_space(8.0);
                        // Design v2 §A3: 12.5 -> 13 (body text).
                        ui.label(
                            RichText::new(tr(self.plan_hint_key()))
                                .size(13.0)
                                .color(MUTED()),
                        );
                        ui.add_space(8.0);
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
                        ui.add_space(4.0);
                    });
                    false
                }
            };
            // "Revisar plan" lives in the Acciones panel (Ingesta family),
            // exactly as the reference lays it out.
            if stale {
                ui.add_space(4.0);
                ui.label(
                    RichText::new(tr("plan.stale_warning"))
                        .size(12.0)
                        .color(ink(WARN())),
                );
            }
        });
    }

    /// "Revisión de clips": circle takes / star ratings / short
    /// notes per clip of the resolved roll, saved to a roll-level
    /// `review.json` and applied into the report's CSV/ALE/HTML on demand.
    /// Only shown once a plan resolved a roll (`operation_column` gates it).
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

        panel_frame().show(ui, |ui| {
            egui::CollapsingHeader::new(RichText::new(tr("review.title")).size(13.0).strong())
                .default_open(false)
                .show(ui, |ui| {
                    if self.review_rows.is_empty() {
                        ui.label(RichText::new(tr("review.empty")).size(12.0).color(MUTED()));
                    }
                    for row in &mut self.review_rows {
                        // Crash fix (same class as volume_card, 2026-07-07):
                        // a fresh `nested_frame` per loop iteration, each
                        // with an IDENTICAL internal widget sequence
                        // (checkbox, 5 star buttons, TextEdit) and no
                        // per-row ID salt, makes egui auto-generate the
                        // SAME id for every row's controls once there are
                        // 2+ clips — corrupting egui's cross-frame widget
                        // rect cache and risking a hit_test panic later on
                        // an unrelated click. `filename` is stable and
                        // unique per row.
                        ui.push_id(("review_row", &row.filename), |ui| {
                            nested_frame().show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    if let Some(thumb) = &row.thumbnail {
                                        let abs = crate::gui_model::review_report_dir(&primary)
                                            .join(thumb);
                                        ui.add(
                                            egui::Image::from_uri(format!(
                                                "file://{}",
                                                abs.display()
                                            ))
                                            .fit_to_exact_size(egui::vec2(64.0, 36.0)),
                                        );
                                    } else {
                                        ui.add_space(64.0);
                                    }
                                    ui.vertical(|ui| {
                                        // Design v2: 12.5 -> 13 (body text, whole app).
                                        ui.label(
                                            RichText::new(&row.filename).size(13.0).color(TEXT()),
                                        );
                                        ui.horizontal(|ui| {
                                            ui.checkbox(&mut row.circle, "Circle");
                                            for star in 1..=5u8 {
                                                if ui
                                                    .selectable_label(row.rating >= star, "★")
                                                    .clicked()
                                                {
                                                    row.rating =
                                                        if row.rating == star { 0 } else { star };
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
                        ui.add_space(4.0);
                    }
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        if ui.button(tr("review.save_button")).clicked() {
                            self.save_review_clicked(&plan);
                        }
                        if ui.button(tr("review.apply_button")).clicked() {
                            self.apply_review_clicked(&plan);
                        }
                    });
                });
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
    /// CSV/ALE/HTML from existing data, no ffmpeg/ffprobe, so it doesn't
    /// need the background job queue.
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
                // Right side first: the status must claim its width BEFORE
                // the title truncates, or a long root path (network mount,
                // deep folder) truncates against the FULL row and paints
                // under the status text.
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if root.exists && root.writable {
                        ui.label(RichText::new(tr("plan.root_ok")).size(12.0).color(MUTED()));
                    } else {
                        // Design v2: fail text is real 700 now, not `.strong()`'s no-op.
                        ui.label(sf_text(
                            tr("plan.root_unavailable"),
                            12.0,
                            WEIGHT_BOLD,
                            FAIL(),
                        ));
                    }
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        ui.add(
                            // Design v2 §A3: 12.5 -> 13/600.
                            egui::Label::new(sf_text(label, 13.0, WEIGHT_SEMIBOLD, TEXT()))
                                .truncate(),
                        );
                    });
                });
            });
            ui.add_space(5.0);
            ui.label(
                RichText::new(&root.roll_dir)
                    .monospace()
                    .size(12.0)
                    .color(MUTED()),
            );
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if let Some(free) = root.free_gb {
                    metric_pair(ui, tr("plan.free_space"), &gb_label(free));
                }
                if let Some(speed) = root.write_speed_mbps {
                    ui.add_space(8.0);
                    ui.label(
                        RichText::new(trf(
                            "plan.write_speed",
                            &[("speed", &format!("{speed:.0}"))],
                        ))
                        .size(12.0)
                        .color(MUTED()),
                    );
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if !root.exists {
                        chip_label(ui, tr("plan.chip_unavailable"), FAIL());
                    } else if root.fits_source == Some(false) {
                        chip_label(ui, tr("plan.chip_does_not_fit"), FAIL());
                    } else if root.fits_source == Some(true) {
                        // "CABE" 11/700 plain text — the fail sibling is
                        // already a real 700 via `chip_label`.
                        ui.label(sf_text(tr("plan.chip_fits"), 12.0, WEIGHT_BOLD, OK()));
                    }
                });
            });
            // the destination filesystem cannot hold the source's
            // largest file (FAT32 caps a file at 4 GiB - 1) — a guaranteed
            // mid-copy failure, so it warns HERE, before a byte is copied.
            if root.largest_file_fits == Some(false) {
                ui.add_space(6.0);
                let gb = largest_file_gb
                    .map(|gb| format!("{gb:.1}"))
                    .unwrap_or_else(|| "?".into());
                ui.label(
                    RichText::new(trf(
                        "plan.fs_largest_file_warning",
                        &[
                            ("fstype", root.fstype.as_deref().unwrap_or("?")),
                            ("gb", &gb),
                        ],
                    ))
                    .size(12.0)
                    .strong()
                    .color(ink(FAIL())),
                );
            }
            // the destination contains a camera-card structure —
            // the roles are probably reversed. Warning, never a block.
            if let Some(marker) = &root.card_structure {
                ui.add_space(6.0);
                ui.label(
                    RichText::new(trf("plan.card_structure_warning", &[("marker", marker)]))
                        .size(12.0)
                        .strong()
                        .color(ink(WARN())),
                );
            }
        });
    }

    /// What the ingest button shows. Green means verified, never "100% of the
    /// bytes": a finished copy still has its seals and report to write.
    pub(crate) fn hero_face(&self) -> HeroFace {
        if self.current_job_id.is_some() {
            return if matches!(self.current_job_action, Some(NativeAction::Ingest)) {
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

    /// The ingest button as a progress bar. The bar itself takes no clicks;
    /// queueing the next card has its own button beside it. Returns whether
    /// that button was clicked.
    pub(crate) fn hero_progress(
        &self,
        ui: &mut egui::Ui,
        full: egui::Vec2,
        face: HeroFace,
        morph: f32,
        queue_label: Option<&str>,
    ) -> bool {
        let (rect, _) = ui.allocate_exact_size(full, egui::Sense::hover());
        let verified = face == HeroFace::Verified;
        let queue_label = queue_label.filter(|_| !verified);
        let queue_width = if queue_label.is_some() {
            (rect.width() * 0.32).min(180.0) * morph
        } else {
            0.0
        };
        let bar = egui::Rect::from_min_max(
            rect.min,
            egui::pos2(rect.right() - queue_width, rect.bottom()),
        );
        let done = unit(self.progress_value());
        // One poll a second: glide between readings, per job.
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
        } else if done >= 1.0 {
            tr("hero.finishing").to_string()
        } else {
            trf(
                "hero.copying_pct",
                &[("pct", &((shown * 100.0).floor() as i32).to_string())],
            )
        };
        let (fill, ink) = if verified {
            (OK(), Color32::from_rgb(0x04, 0x21, 0x0d))
        } else if done >= 1.0 {
            // Seals and reports can take a while with the bar already full:
            // a slow pulse tells "still working" from "stuck".
            let wave = ui.input(|i| (i.time * 2.5).sin()) as f32 * 0.5 + 0.5;
            ui.ctx().request_repaint_after(Duration::from_millis(33));
            (ACCENT().lerp_to_gamma(SURFACE_3(), 0.3 * wave), ACCENT_INK)
        } else {
            (ACCENT(), ACCENT_INK)
        };
        paint_fill(
            ui,
            bar,
            10,
            shown,
            &label,
            egui::FontId::new(15.0, weight_family(WEIGHT_SEMIBOLD)),
            &FillColors {
                base: ACCENT().lerp_to_gamma(SURFACE_3(), morph),
                fill,
                text: TEXT(),
                text_on_fill: ink,
            },
        );
        if verified {
            // Wake up to hand the button back when the green moment ends.
            ui.ctx().request_repaint_after(Duration::from_millis(100));
        }
        let Some(queue_label) = queue_label.filter(|_| morph >= 1.0) else {
            return false;
        };
        let queue = egui::Rect::from_min_max(
            egui::pos2((bar.right() + SPACE_2).min(rect.right() - 1.0), rect.top()),
            rect.max,
        );
        ui.put(queue, hero_button(queue_label, ButtonTone::Solid))
            .clicked()
    }

    /// The one primary action, driven entirely by existing state: no route
    /// (disabled) / ready (accent "Ingestar y verificar") / running (ghost pulse-ish) /
    /// last job failed (danger "Reintentar ingesta") / verified (accent
    /// "Ingestar siguiente roll").
    pub(crate) fn hero_section(&mut self, ui: &mut egui::Ui) {
        let board =
            disk_assignment_board_model(&self.config, &self.locations, &self.path_overrides);
        let route_ready = self.route_ready() && board.is_ready();
        let required_roles_assigned = required_board_roles_assigned(&board);
        let backup_assigned = board.backup.card.is_some();
        let (label, caption, tone, enabled) = if self.is_job_running() {
            // a job already running no longer blocks a second
            // intake outright — it queues instead, as long as the route is
            // actually complete (nothing to freeze into a cmd otherwise).
            if route_ready {
                let queued = queued_jobs().len();
                let caption = if queued > 0 {
                    trf(
                        "hero.queue_after_current",
                        &[("queued", &queued.to_string())],
                    )
                } else {
                    tr("hero.queue_after_job").to_string()
                };
                (
                    tr("hero.enqueue").to_string(),
                    caption,
                    ButtonTone::Solid,
                    true,
                )
            } else {
                (
                    // Third call site of the copy-mislabel (see
                    // `hero_job_label`): an SSO login used to render the
                    // hero as "Copiando…".
                    self.hero_job_label().to_string(),
                    tr("hero.background_job_active").to_string(),
                    ButtonTone::Ghost,
                    false,
                )
            }
        } else if !route_ready {
            let caption = if required_roles_assigned {
                tr("hero.resolve_route_issues")
            } else if self.any_role_assigned() {
                tr("hero.complete_route")
            } else {
                tr("hero.assign_route_first")
            };
            (
                tr("action.ingest").to_string(),
                caption.to_string(),
                ButtonTone::Solid,
                false,
            )
        } else if self.ingest_failed() {
            (
                tr("hero.retry_ingest").to_string(),
                tr("hero.retry_hint").to_string(),
                ButtonTone::Danger,
                true,
            )
        } else if self.release_verified() {
            (
                tr("hero.ingest_next_roll").to_string(),
                self.verified_caption(),
                ButtonTone::Accent,
                true,
            )
        } else {
            (
                tr("action.ingest").to_string(),
                tr(if backup_assigned {
                    "hero.dual_destination_copy"
                } else {
                    "hero.single_destination_copy"
                })
                .to_string(),
                ButtonTone::Accent,
                true,
            )
        };
        ui.vertical(|ui| {
            ui.set_width(ui.available_width());
            let full = egui::vec2(ui.available_width(), HERO_H);
            let face = self.hero_face();
            // 0 is the button, 1 is the bar.
            let morph = ui.ctx().animate_bool_with_time(
                ui.id().with("hero_morph"),
                face != HeroFace::Button,
                GLIDE_SECONDS,
            );
            let clicked = if face == HeroFace::Button {
                ui.add_enabled_ui(enabled, |ui| ui.add_sized(full, hero_button(&label, tone)))
                    .inner
                    .clicked()
            } else {
                self.hero_progress(ui, full, face, morph, enabled.then_some(label.as_str()))
            };
            if clicked {
                self.run_action(NativeAction::Ingest);
            }
            ui.add_space(2.0);
            ui.vertical_centered(|ui| {
                ui.label(RichText::new(caption).size(12.0).color(MUTED()));
            });
            self.running_row(ui);
            self.notices(ui);
        });
    }

    /// Speed, time left, current file and Stop, right under the bar: during a
    /// copy they are what the operator looks for, so they cannot sit below the
    /// fold.
    fn running_row(&mut self, ui: &mut egui::Ui) {
        if self.current_job_id.is_none() {
            return;
        }
        ui.add_space(4.0);
        let mut stop = false;
        ui.horizontal(|ui| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                stop = ui
                    .push_id("hero_stop", |ui| {
                        ui.add(styled_button(
                            tr("job.stop"),
                            ButtonTone::Solid,
                            0.0,
                            WEIGHT_SEMIBOLD,
                        ))
                        .on_hover_text(tr("job.stop_hover"))
                        .clicked()
                    })
                    .inner;
                ui.add_space(8.0);
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    let Some(progress) = &self.current_progress else {
                        ui.label(
                            RichText::new(self.display_status())
                                .size(13.0)
                                .color(TEXT_SOFT()),
                        );
                        return;
                    };
                    ui.spacing_mut().item_spacing.x = 16.0;
                    ui.label(sf_text(
                        trf("hero.time_left", &[("eta", &progress.eta_label())]),
                        13.0,
                        WEIGHT_SEMIBOLD,
                        TEXT(),
                    ));
                    ui.label(
                        RichText::new(progress.mbps_label())
                            .size(13.0)
                            .color(TEXT_SOFT()),
                    );
                    if progress.file_count > 0 {
                        ui.label(
                            RichText::new(trf(
                                "hero.file_count",
                                &[
                                    ("n", &progress.file_index.to_string()),
                                    ("total", &progress.file_count.to_string()),
                                ],
                            ))
                            .size(13.0)
                            .color(TEXT_SOFT()),
                        );
                    }
                    ui.add(
                        egui::Label::new(
                            RichText::new(&progress.file)
                                .size(12.0)
                                .color(MUTED())
                                .monospace(),
                        )
                        .truncate(),
                    );
                });
            });
        });
        if stop {
            self.request_stop();
        }
    }

    /// What went wrong and what to do, next to the button it affects.
    fn notices(&mut self, ui: &mut egui::Ui) {
        if let Some(source) = self.failed_before.clone() {
            let text = trf("hero.failed_before", &[("source", &source)]);
            if notice_box(ui, FAIL(), &text, Some(tr("hero.dismiss"))) {
                self.failed_before = None;
            }
        }
        if let Some((tone, text)) = self.notice() {
            let color = if tone == StatusTone::Fail {
                FAIL()
            } else {
                WARN()
            };
            let button = self.ingest_failed().then(|| tr("hero.see_log"));
            if notice_box(ui, color, &text, button) {
                self.ingest_details_open = true;
                self.reveal_log = true;
            }
        }
    }

    pub(crate) fn job_card(&mut self, ui: &mut egui::Ui) {
        let color = self.display_status_color();
        egui::Frame::new()
            .fill(SURFACE_1())
            .stroke(hairline_stroke())
            .corner_radius(egui::CornerRadius::same(16))
            .inner_margin(egui::Margin::same(0))
            .show(ui, |ui| {
                let rect = ui.max_rect();
                ui.painter().rect_filled(
                    egui::Rect::from_min_max(
                        rect.left_top(),
                        egui::pos2(rect.left() + 3.0, rect.bottom()),
                    ),
                    egui::CornerRadius {
                        nw: 16,
                        sw: 16,
                        ne: 0,
                        se: 0,
                    },
                    color,
                );
                ui.add_space(2.0);
                egui::Frame::new()
                    // Design v2 §B3: uniform 16 (was 16/14) — matches every
                    // other panel's padding on the grid.
                    .inner_margin(egui::Margin::same(SPACE_4 as i8))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            if self.released || self.release_verified() {
                                let (icon, _) = ui.allocate_exact_size(
                                    egui::vec2(18.0, 18.0),
                                    egui::Sense::hover(),
                                );
                                draw_check_circle(ui.painter(), icon, OK());
                                ui.add_space(4.0);
                            } else {
                                let (dot, _) = ui.allocate_exact_size(
                                    egui::vec2(8.0, 13.0),
                                    egui::Sense::hover(),
                                );
                                ui.painter().circle_filled(dot.center(), 4.0, color);
                            }
                            ui.label(sf_text(
                                self.display_status(),
                                13.0,
                                WEIGHT_SEMIBOLD,
                                TEXT(),
                            ));
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    // R1 (SDD_ABORTAR_VOLCADO): stop the
                                    // running job — rightmost, away from the
                                    // percentage so it is never hit by habit.
                                    if self.current_job_id.is_some()
                                        && ui
                                            .button(tr("job.stop"))
                                            .on_hover_text(tr("job.stop_hover"))
                                            .clicked()
                                    {
                                        self.request_stop();
                                    }
                                    ui.add_space(8.0);
                                    // "% 13/700 tabular" — the one figure
                                    // in this row worth the heaviest weight.
                                    ui.label(sf_text(
                                        format!("{}%", self.progress_percent()),
                                        13.0,
                                        WEIGHT_BOLD,
                                        TEXT(),
                                    ));
                                },
                            );
                        });
                        ui.add_space(10.0);
                        // CRASH FIX (2026-07-08): `desired_width(f32::INFINITY)`
                        // makes egui's ProgressBar `allocate_exact_size` an
                        // INFINITY-wide rect (progress_bar.rs:119-123 takes the
                        // value literally — it does NOT clamp to available).
                        // That INFINITY becomes the Operación column's content
                        // width, the ScrollArea's scroll math turns it into a
                        // NaN (∞−∞ / ∞÷∞), and the NaN propagates down as a
                        // degenerate widget rect — asserted by egui in debug
                        // (`max_rect is NaN`) and, in release, detonating the
                        // `hit_test.rs:365` `unwrap` on the NEXT pointer click
                        // ANYWHERE in the app ("al clicar botones con una
                        // copia activa se cierra"). Fill the bounded column
                        // width explicitly, like every other widget here.
                        let bar_width = ui.available_width();
                        ui.add(
                            egui::ProgressBar::new(self.progress_value())
                                .desired_width(bar_width)
                                .desired_height(5.0)
                                .fill(color)
                                .animate(self.current_job_id.is_some())
                                .corner_radius(egui::CornerRadius::same(3)),
                        );
                        ui.add_space(9.0);
                        ui.label(
                            RichText::new(self.progress_label())
                                .size(12.0)
                                .color(TEXT_SOFT()),
                        );
                        if let Some(progress) = self.current_progress.clone() {
                            ui.add_space(6.0);
                            ui.horizontal(|ui| {
                                // Same inherited zero item_spacing as the
                                // plan's metric row: without explicit gaps
                                // this renders glued ("120 MB/s·ETA 3m").
                                ui.label(
                                    RichText::new(progress.mbps_label())
                                        .size(12.0)
                                        .color(MUTED()),
                                );
                                ui.add_space(5.0);
                                ui.label(RichText::new("·").size(12.0).color(FAINT()));
                                ui.add_space(5.0);
                                ui.label(
                                    RichText::new(format!("ETA {}", progress.eta_label()))
                                        .size(12.0)
                                        .color(MUTED()),
                                );
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(progress.file)
                                                    .size(12.0)
                                                    .color(MUTED())
                                                    .monospace(),
                                            )
                                            .truncate(),
                                        );
                                    },
                                );
                            });
                        }
                    });
            });
    }

    pub(crate) fn log_panel(&mut self, ui: &mut egui::Ui, fill_budget: f32) {
        egui::Frame::new()
            .fill(LOG_BG())
            .stroke(hairline_stroke())
            .corner_radius(egui::CornerRadius::same(16))
            .inner_margin(egui::Margin::symmetric(14, 12))
            .show(ui, |ui| {
                // 180 content floor always; with a fill budget, grow to it
                // (26 = 12px vertical margins x2 + hairline + rounding slack).
                ui.set_min_height((fill_budget - 26.0).max(180.0));
                let reveal = std::mem::take(&mut self.reveal_log);
                let title = ui.horizontal(|ui| {
                    panel_icon(ui, "terminal");
                    eyebrow(ui, tr("log.title"));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(
                            RichText::new(trf(
                                "log.line_count",
                                &[("count", &log_line_count(&self.log).to_string())],
                            ))
                            .size(12.0)
                            .color(MUTED()),
                        );
                        ui.add_space(8.0);
                        self.auto_badge(ui, "Auto");
                    });
                });
                if reveal {
                    title.response.scroll_to_me(Some(egui::Align::Min));
                }
                ui.add_space(8.0);
                if let Some(hint) = log_hint(&self.log) {
                    egui::Frame::new()
                        .fill(tint(ACCENT(), 18))
                        .stroke(Stroke::new(1.0_f32, tint(ACCENT(), 55)))
                        .corner_radius(egui::CornerRadius::same(8))
                        .inner_margin(egui::Margin::symmetric(10, 8))
                        .show(ui, |ui| {
                            ui.label(sf_text(tr("solution.title"), 12.0, WEIGHT_BOLD, ACCENT()));
                            ui.add_space(3.0);
                            ui.label(RichText::new(hint).size(12.0).color(TEXT_SOFT()));
                        });
                    ui.add_space(8.0);
                }
                let has_log = !self.log.trim().is_empty();
                if !has_log {
                    ui.add(
                        egui::Label::new(RichText::new(tr("log.empty")).size(13.0).color(MUTED()))
                            .wrap(),
                    );
                } else {
                    // Per-line severity coloring like the reference log: red for
                    // errors, orange for warnings, green for verified/ok lines.
                    // Only the tail is rendered (long ingest logs stay snappy).
                    let lines: Vec<&str> = self.log.lines().collect();
                    let tail_start = lines.len().saturating_sub(400);
                    if tail_start > 0 {
                        ui.label(
                            RichText::new(trf(
                                "log.earlier_lines",
                                &[("count", &tail_start.to_string())],
                            ))
                            .size(12.0)
                            .color(MUTED()),
                        );
                    }
                    for line in &lines[tail_start..] {
                        ui.add(
                            egui::Label::new(
                                RichText::new(*line)
                                    .monospace()
                                    .size(12.0)
                                    .color(log_line_color(line)),
                            )
                            .wrap(),
                        );
                    }
                }
            });
    }

    // ===================== COLUMN 3 · JORNADA + ACCIONES =====================

    pub(crate) fn journal_column(&mut self, ui: &mut egui::Ui) {
        self.journal_panel(ui);
        ui.add_space(12.0);
        self.actions_panel(ui);
        ui.add_space(12.0);
        self.project_profile_summary(ui);
    }

    pub(crate) fn journal_panel(&mut self, ui: &mut egui::Ui) {
        panel_frame().show(ui, |ui| {
            ui.horizontal(|ui| {
                panel_icon(ui, "calendar");
                eyebrow(ui, tr("panel.journal"));
            });
            ui.add_space(10.0);
            // Preset selection now leads the full-width route strip. Jornada
            // contains only the identity/options affected by that preset.
            self.identity_form(ui);
            ui.add_space(4.0);
            self.roll_row(ui);
            ui.add_space(12.0);
            hairline(ui);
            ui.add_space(10.0);
            self.switches_panel(ui);
            ui.add_space(12.0);
            hairline(ui);
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                // Crash-class fix (2026-07-07, see role_segmented_control in
                // widgets.rs): unguarded, this goes negative on a narrow/
                // transitional frame and hands `add_sized` a degenerate size.
                let half = ((ui.available_width() - 8.0) / 2.0).max(1.0);
                // Design v2 §B9: 34 -> BUTTON_H (32) — the "Guardar" pair
                // gets no special height, same as every other button.
                let save = ui.add_sized(
                    egui::vec2(half, BUTTON_H),
                    egui::Button::new(sf_text(
                        tr("journal.save_config_button"),
                        13.0,
                        WEIGHT_SEMIBOLD,
                        ACCENT_INK,
                    ))
                    .fill(ACCENT())
                    .stroke(Stroke::NONE)
                    .corner_radius(egui::CornerRadius::same(8)),
                );
                if save.clicked() && self.save_current_config() {
                    self.set_status(StatusTone::Idle, tr("status.config_saved"));
                }
                ui.add_space(8.0);
                // capture the current config as a named user
                // preset (persisted at <data dir>/presets.json).
                if ui
                    .add(
                        egui::Button::new(sf_text(
                            tr("journal.save_as_preset_button"),
                            13.0,
                            WEIGHT_SEMIBOLD,
                            TEXT_SOFT(),
                        ))
                        .fill(SURFACE_3())
                        .stroke(Stroke::NONE)
                        .corner_radius(egui::CornerRadius::same(8))
                        .min_size(egui::vec2(half, BUTTON_H)),
                    )
                    .clicked()
                    && self.preset_prompt.is_none()
                {
                    self.preset_prompt = Some(String::new());
                }
            });
            self.preset_prompt_row(ui);
        });
    }
}
