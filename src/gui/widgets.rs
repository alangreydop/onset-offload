//! Reusable widgets and formatting helpers: buttons, chips, segmented
//! controls, switches, label/value pairs and the small text formatters
//! (GB labels, log-line coloring). Generic pieces the panels compose;
//! nothing here reads NativeApp state.
//!
//! Rediseño 2026-12 (`docs/decisions/0004-ui-redesign.md`): escala
//! tipográfica 13/15/18/22, radios 8 en controles (10 en el héroe), rellenos
//! con contraste ≥4,5:1 y nombres accesibles + anillo de foco en los
//! controles propios (egui no los dibuja ni los nombra solos).

#![cfg_attr(test, allow(dead_code))]

use super::*;

pub(crate) fn gb_label(gb: f64) -> String {
    if gb >= 950.0 {
        format!("{:.1} TB", gb / 1024.0)
    } else {
        format!("{gb:.0} GB")
    }
}

/// Used-space fraction (0.0-1.0), when both figures are known. Lo usa la
/// barra de capacidad de las fichas del recorrido.
pub(crate) fn log_line_count(log: &str) -> usize {
    log.lines().filter(|line| !line.trim().is_empty()).count()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LogSeverity {
    Fail,
    Warn,
    Ok,
    Plain,
}

/// Severity of one engine log line. The engine writes in Spanish or in
/// English, so both vocabularies count, whatever the window's language is.
pub(crate) fn log_severity(line: &str) -> LogSeverity {
    const FAIL_WORDS: [&str; 13] = [
        "error",
        "fallo",
        "fallid",
        "failed",
        "failure",
        "mismatch",
        "unstable",
        "incomplet",
        "no verifica",
        "no cabe",
        "does not fit",
        "no liberar",
        "not release",
    ];
    const WARN_WORDS: [&str; 5] = ["aviso", "warn", "timeout", "falta", "missing"];
    const OK_WORDS: [&str; 8] = [
        " ok",
        "✓",
        "verificad",
        "verified",
        "sellado",
        "sealed",
        "liberad",
        "complet",
    ];
    let lower = line.to_lowercase();
    // A count of zero is good news: "failed : 0", "0 errores".
    let zero = lower
        .split(|c: char| !c.is_alphanumeric())
        .any(|word| word == "0")
        && !lower
            .split(|c: char| !c.is_alphanumeric())
            .any(|word| word != "0" && word.parse::<u64>().is_ok());
    let has = |words: &[&str]| words.iter().any(|word| lower.contains(word));
    if has(&FAIL_WORDS) {
        if zero && !lower.starts_with("error") {
            LogSeverity::Plain
        } else {
            LogSeverity::Fail
        }
    } else if has(&WARN_WORDS) {
        LogSeverity::Warn
    } else if lower.starts_with("ok") || has(&OK_WORDS) {
        LogSeverity::Ok
    } else {
        LogSeverity::Plain
    }
}

pub(crate) fn log_line_color(line: &str) -> Color32 {
    match log_severity(line) {
        LogSeverity::Fail => ink(FAIL()),
        LogSeverity::Warn => ink(WARN()),
        LogSeverity::Ok => ink(OK()),
        LogSeverity::Plain => TEXT_SOFT(),
    }
}

/// The log without its opening block, which repeats the command. Its options
/// and folder names are not something the engine said.
fn engine_lines(log: &str) -> impl Iterator<Item = &str> {
    let body = match log.strip_prefix("Comando:") {
        Some(rest) => rest.split_once("\n\n").map_or("", |(_, body)| body),
        None => log,
    };
    body.lines().map(str::trim)
}

/// What went wrong, for the notice under the ingest button: the engine's
/// final error with the detail it puts on the next lines or, without one, the
/// first line that reports a failure. The closing banner ("*** … ***") only
/// says that something did.
pub(crate) fn failure_text(log: &str) -> Option<String> {
    const MAX: usize = 300;
    let lines: Vec<&str> = engine_lines(log)
        .filter(|line| !line.is_empty() && !line.starts_with("***"))
        .collect();
    let text = match lines.iter().rposition(|line| line.starts_with("ERROR:")) {
        Some(at) => lines[at..lines.len().min(at + 3)].join("\n"),
        None => lines
            .iter()
            .find(|line| log_severity(line) == LogSeverity::Fail)?
            .to_string(),
    };
    Some(if text.chars().count() > MAX {
        format!("{}…", text.chars().take(MAX).collect::<String>())
    } else {
        text
    })
}

/// What to do about a failure. Only the failure decides: a warning elsewhere
/// in the log must not choose the advice. A log without one (the preflight
/// list) is read whole, except for the command.
pub(crate) fn log_hint(log: &str) -> Option<&'static str> {
    let text =
        failure_text(log).unwrap_or_else(|| engine_lines(log).collect::<Vec<_>>().join("\n"));
    panels::actionable_log_hint(&text)
}

pub(crate) fn bytes_capacity_label(card: &crate::gui_model::DiskCardState) -> String {
    let gb = |bytes: u64| gb_label(bytes as f64 / 1_073_741_824.0);
    match (card.free_bytes, card.total_bytes) {
        (Some(free), Some(total)) => trf(
            "board.capacity_free",
            &[("free", &gb(free)), ("total", &gb(total))],
        ),
        _ => tr("status.capacity_unavailable").to_string(),
    }
}

/// Anillo de foco visible para controles propios: egui no lo pinta solo y
/// sin él el orden de teclado queda invisible (spec 0004, req. 10).
pub(crate) fn focus_ring(painter: &egui::Painter, rect: egui::Rect) {
    painter.rect_stroke(
        rect.expand(2.0),
        egui::CornerRadius::same(RADIUS_CONTROL + 2),
        Stroke::new(2.0_f32, ink(ACCENT())),
        egui::StrokeKind::Outside,
    );
}

/// Equal-width drive buttons support both keyboard selection and dragging.
pub(crate) fn disk_card(
    ui: &mut egui::Ui,
    id: impl std::hash::Hash,
    card: &crate::gui_model::DiskCardState,
    selected: bool,
    locked: bool,
    row_width: f32,
) -> egui::Response {
    let physical_state = if !card.connected {
        tr("board.error.disconnected")
    } else if card.stable_id.is_none() {
        tr("board.error.identity_unknown")
    } else {
        tr("status.ready")
    };
    let accessible_label = format!(
        "{} · {} · {}",
        card.name,
        bytes_capacity_label(card),
        physical_state
    );
    let width = row_width;
    let h_pad = 12.0;
    if width > ui.available_size_before_wrap().x {
        ui.end_row();
    }
    let response = ui
        .push_id(id, |ui| {
            let fill = if selected {
                tint(ACCENT(), 30)
            } else {
                SURFACE_1()
            };
            let stroke = if selected {
                Stroke::new(1.5_f32, ACCENT())
            } else {
                hairline_stroke()
            };
            ui.add_enabled(
                !locked,
                egui::Button::new("")
                    .fill(fill)
                    .stroke(stroke)
                    .corner_radius(egui::CornerRadius::same(RADIUS_CONTROL))
                    .min_size(egui::vec2(width, 60.0))
                    .sense(egui::Sense::click_and_drag())
                    .selected(selected),
            )
            .on_hover_text(format!("{}\n{}", card.path, tr("board.disk_help")))
            .on_hover_cursor(egui::CursorIcon::PointingHand)
        })
        .inner;
    response.widget_info(|| {
        egui::WidgetInfo::selected(
            egui::WidgetType::Button,
            !locked,
            selected,
            accessible_label.clone(),
        )
    });
    if response.has_focus() {
        focus_ring(&ui.painter_at(response.rect), response.rect);
    }
    let icon_color = if selected { ACCENT() } else { MUTED() };
    let state = if !card.connected {
        PhysicalMediaState::Disconnected
    } else if card.stable_id.is_none() {
        PhysicalMediaState::Warning
    } else {
        PhysicalMediaState::Ready
    };
    let painter = ui.painter_at(response.rect);
    let cy = response.rect.center().y;
    let icon_rect = egui::Rect::from_center_size(
        egui::pos2(response.rect.left() + h_pad + 9.0, cy),
        egui::vec2(18.0, 18.0),
    );
    draw_media_thumbnail(
        &painter,
        icon_rect,
        AppIcon::StorageDrive,
        icon_color,
        state,
    );
    let x = response.rect.left() + h_pad + 30.0;
    let max_width = (response.rect.right() - x - h_pad).max(1.0);
    for (text, offset, size, weight, color) in [
        (card.name.clone(), -10.0, TYPE_BODY, WEIGHT_SEMIBOLD, TEXT()),
        (
            bytes_capacity_label(card),
            10.0,
            TYPE_SMALL,
            WEIGHT_MEDIUM,
            MUTED(),
        ),
    ] {
        let font = egui::FontId::new(size, weight_family(weight));
        let mut job = egui::text::LayoutJob::simple_singleline(text, font, color);
        job.wrap.max_rows = 1;
        job.wrap.max_width = max_width;
        job.wrap.break_anywhere = true;
        let galley = ui.fonts_mut(|f| f.layout_job(job));
        painter.galley(
            egui::pos2(x, cy + offset - galley.size().y * 0.5),
            galley,
            color,
        );
    }
    response
}

pub(crate) fn physical_state_for_slot(
    card: &crate::gui_model::DiskCardState,
    has_conflict: bool,
) -> PhysicalMediaState {
    if !card.connected {
        PhysicalMediaState::Disconnected
    } else if has_conflict || card.stable_id.is_none() {
        PhysicalMediaState::Warning
    } else {
        PhysicalMediaState::Ready
    }
}

pub(crate) fn assignment_conflict_label(conflict: &crate::gui_model::AssignmentConflict) -> String {
    use crate::gui_model::{AssignmentConflict, DiskRole};
    match conflict {
        AssignmentConflict::Disconnected => tr("board.error.disconnected").to_string(),
        AssignmentConflict::MissingPhysicalIdentity => {
            tr("board.error.identity_unknown").to_string()
        }
        AssignmentConflict::SamePhysicalDevice { occupied_by } => {
            let role = match occupied_by {
                DiskRole::Source => tr("role.source"),
                DiskRole::Primary => tr("role.primary"),
                DiskRole::Backup => tr("role.backup"),
            };
            trf("board.error.same_device", &[("role", role)])
        }
        AssignmentConflict::InsufficientSpace {
            required_bytes,
            free_bytes,
        } => trf(
            "board.error.no_space",
            &[
                (
                    "required",
                    &gb_label(*required_bytes as f64 / 1_073_741_824.0),
                ),
                ("free", &gb_label(*free_bytes as f64 / 1_073_741_824.0)),
            ],
        ),
    }
}

/// Compact state chip with a real icon, used where emoji would otherwise
/// change appearance by OS/font and break the product's visual language.
pub(crate) fn status_icon_chip(ui: &mut egui::Ui, icon: AppIcon, label: &str, color: Color32) {
    egui::Frame::new()
        .fill(tint(color, 24))
        .stroke(Stroke::new(1.0_f32, tint(color, 70)))
        .corner_radius(egui::CornerRadius::same(RADIUS_CONTROL))
        .inner_margin(egui::Margin::symmetric(9, 5))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 5.0;
                app_icon(ui, icon, 14.0, color);
                ui.label(sf_text(label, TYPE_SMALL, WEIGHT_SEMIBOLD, color));
            });
        });
}

/// A tinted box with a message and, optionally, one button. Returns whether
/// the button was clicked.
pub(crate) fn notice_box(
    ui: &mut egui::Ui,
    color: Color32,
    text: &str,
    button: Option<&str>,
) -> bool {
    ui.add_space(SPACE_2);
    let mut clicked = false;
    egui::Frame::new()
        .fill(tint(color, 20))
        .stroke(Stroke::new(1.0_f32, tint(color, 70)))
        .corner_radius(egui::CornerRadius::same(RADIUS_CONTROL))
        .inner_margin(egui::Margin::symmetric(12, 8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                app_icon(ui, AppIcon::Warning, 16.0, color);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if let Some(button) = button {
                        clicked = ui
                            .add(styled_button(
                                button,
                                ButtonTone::Solid,
                                0.0,
                                WEIGHT_SEMIBOLD,
                            ))
                            .clicked();
                    }
                    ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
                        ui.add(
                            egui::Label::new(RichText::new(text).size(TYPE_SMALL).color(TEXT()))
                                .wrap(),
                        );
                    });
                });
            });
        });
    clicked
}

/// Panel/section caption: 13/600 muted, Title Case en la propia cadena
/// (design v3 §Casing: sin mayúsculas forzadas ni tracking).
pub(crate) fn eyebrow(ui: &mut egui::Ui, text: &str) {
    ui.label(sf_text(text, TYPE_SMALL, WEIGHT_SEMIBOLD, MUTED()));
}

/// Fila desplegable de los pliegues («Plan de copia», «Registro»…): 44px,
/// triángulo + icono + título 15/600 + resumen a la derecha. Control propio:
/// registra nombre accesible y pinta anillo de foco (spec 0004, req. 10);
/// egui convierte Space/Enter en clic para lo que tiene el foco.
pub(crate) fn collapsible_header_row(
    ui: &mut egui::Ui,
    open: bool,
    title: &str,
    icon: &str,
    trailing: Option<&str>,
) -> egui::Response {
    let width = ui.available_width();
    let (rect, response) = ui.allocate_exact_size(egui::vec2(width, 60.0), egui::Sense::click());
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::Button, true, open, title.to_string())
    });
    let painter = ui.painter();
    if response.has_focus() {
        focus_ring(painter, rect);
    }
    let cx = rect.left() + 6.0;
    let cy = rect.center().y;
    let points = if open {
        vec![
            egui::pos2(cx - 5.0, cy - 2.5),
            egui::pos2(cx + 5.0, cy - 2.5),
            egui::pos2(cx, cy + 4.0),
        ]
    } else {
        vec![
            egui::pos2(cx - 2.5, cy - 5.0),
            egui::pos2(cx - 2.5, cy + 5.0),
            egui::pos2(cx + 4.0, cy),
        ]
    };
    painter.add(egui::Shape::convex_polygon(points, MUTED(), Stroke::NONE));
    draw_panel_icon(
        painter,
        egui::Rect::from_min_size(
            egui::pos2(rect.left() + 16.0, cy - 7.0),
            egui::vec2(14.0, 14.0),
        ),
        icon,
    );
    if let Some(trailing) = trailing {
        painter.text(
            egui::pos2(rect.right() - 4.0, rect.center().y),
            egui::Align2::RIGHT_CENTER,
            trailing,
            egui::FontId::new(TYPE_SMALL, egui::FontFamily::Proportional),
            MUTED(),
        );
    }
    ui.scope_builder(
        egui::UiBuilder::new()
            .max_rect(egui::Rect::from_min_max(
                egui::pos2(rect.left() + 38.0, rect.top()),
                egui::pos2(rect.right() - 120.0, rect.bottom()),
            ))
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
        |ui| {
            ui.add(egui::Label::new(sf_text(title, TYPE_BODY, WEIGHT_SEMIBOLD, TEXT())).truncate());
        },
    );
    response
}

/// Design v2 §C1: a labeled field sized by the CALLER'S width with its
/// label directly above (4px gap). `mono` selects SF Mono for path-like
/// values (folder structure fields). El campo nace en ctl, como `.in` del
/// dibujo.
pub(crate) fn advanced_field(ui: &mut egui::Ui, label: &str, value: &mut String, mono: bool) {
    ui.vertical(|ui| {
        ui.label(RichText::new(label).size(TYPE_SMALL).color(MUTED()));
        ui.add_space(SPACE_1);
        let width = ui.available_width();
        let font = if mono {
            egui::FontId::monospace(TYPE_SMALL)
        } else {
            egui::FontId::proportional(TYPE_SMALL)
        };
        ui.add(
            egui::TextEdit::singleline(value)
                .desired_width(width)
                .background_color(SURFACE_3())
                .text_color(TEXT())
                .font(font)
                .margin(egui::Margin::symmetric(9, 6)),
        );
    });
}

/// Design v2 §C1/§C2 group 3 ("Roll y QC"): a narrow field for short values
/// (roll prefixes, QC numbers) capped at 96px — "un campo nunca más ancho
/// que su dato razonable". Meant for `ui.horizontal_wrapped`.
pub(crate) fn narrow_advanced_field(ui: &mut egui::Ui, label: &str, value: &mut String) {
    ui.vertical(|ui| {
        ui.set_max_width(96.0);
        ui.add(egui::Label::new(RichText::new(label).size(TYPE_SMALL).color(MUTED())).wrap());
        ui.add_space(SPACE_1);
        ui.add(
            egui::TextEdit::singleline(value)
                .desired_width(96.0)
                .background_color(SURFACE_3())
                .text_color(TEXT())
                .margin(egui::Margin::symmetric(9, 6)),
        );
    });
}

/// macOS-style segmented control (Unidad, Tipo de media, Roll Auto/Manual):
/// contenedor ctl + radio 8, segmento activo en azul de relleno con texto
/// blanco (`.seg .on` del dibujo), inactivo transparente + MUTED(). Devuelve
/// el valor recién elegido.
pub(crate) fn segmented_control(
    ui: &mut egui::Ui,
    id: impl std::hash::Hash,
    options: &[&str],
    active: &str,
) -> Option<String> {
    let mut picked = None;
    ui.push_id(id, |ui| {
        egui::Frame::new()
            .fill(SURFACE_3())
            .corner_radius(egui::CornerRadius::same(RADIUS_CONTROL))
            .inner_margin(egui::Margin::same(2))
            .show(ui, |ui| {
                // The active pill is painted under the labels, so its slot is
                // reserved before them and filled once their rects are known.
                let pill = ui.painter().add(egui::Shape::Noop);
                let mut cells: Vec<egui::Rect> = Vec::with_capacity(options.len());
                ui.horizontal(|ui| {
                    // Crash-class fix (2026-07-07): clamp AFTER subtracting,
                    // or a narrow frame still yields a negative cell.
                    ui.spacing_mut().item_spacing.x = 2.0;
                    let seg_width = (ui.available_width() / options.len() as f32 - 2.0).max(1.0);
                    for option in options {
                        let on = *option == active;
                        let text = if on { ACCENT_INK } else { MUTED() };
                        let resp = ui.add_sized(
                            egui::vec2(seg_width, CONTROL_H - 4.0),
                            egui::Button::new(sf_text(*option, TYPE_SMALL, WEIGHT_SEMIBOLD, text))
                                .fill(Color32::TRANSPARENT)
                                .stroke(Stroke::NONE)
                                .corner_radius(egui::CornerRadius::same(6)),
                        );
                        cells.push(resp.rect);
                        if resp.clicked() && !on {
                            picked = Some(option.to_string());
                        }
                    }
                });
                if let Some(index) = options.iter().position(|option| *option == active) {
                    // Animate the position in the row, not pixels: resizing
                    // the window must not make the pill drift.
                    let at = ui.ctx().animate_value_with_time(
                        ui.id().with("pill"),
                        index as f32,
                        GLIDE_SECONDS,
                    );
                    ui.painter().set(
                        pill,
                        egui::Shape::rect_filled(
                            pill_rect(&cells, at),
                            egui::CornerRadius::same(6),
                            ACCENT(),
                        ),
                    );
                }
            });
    });
    picked
}

/// The pill between two cells of a row: `at` 1.5 is halfway from cell 1 to 2.
pub(crate) fn pill_rect(cells: &[egui::Rect], at: f32) -> egui::Rect {
    let last = cells.len().saturating_sub(1);
    let at = if at.is_finite() {
        at.clamp(0.0, last as f32)
    } else {
        0.0
    };
    let from = cells[at.floor() as usize];
    let to = cells[at.ceil() as usize];
    from.lerp_towards(&to, at.fract())
}

/// The knob follows the accent color. Keyboard focus surrounds the track.
pub(crate) fn switch_toggle(
    ui: &mut egui::Ui,
    id: impl std::hash::Hash,
    on: bool,
    label: &str,
) -> bool {
    let mut clicked = false;
    ui.push_id(id, |ui| {
        let (rect, response) = ui.allocate_exact_size(egui::vec2(34.0, 20.0), egui::Sense::click());
        clicked = response.clicked();
        let state = if on {
            tr("switch.state_on")
        } else {
            tr("switch.state_off")
        };
        response.widget_info(|| {
            egui::WidgetInfo::selected(
                egui::WidgetType::Button,
                true,
                on,
                format!("{label} · {state}"),
            )
        });
        if response.has_focus() {
            focus_ring(&ui.painter_at(rect), rect);
        }
        let t = ui
            .ctx()
            .animate_bool_with_time(ui.id().with("knob"), on, GLIDE_SECONDS);
        let fill = SURFACE_3().lerp_to_gamma(ACCENT(), t);
        ui.painter()
            .rect_filled(rect, egui::CornerRadius::same(10), fill);
        // The knob widens while it travels and is round again at each end.
        let stretch = 4.0 * t * (1.0 - t) * 5.0;
        let knob = egui::Rect::from_center_size(
            egui::pos2(
                egui::lerp(rect.left() + 10.0..=rect.right() - 10.0, t),
                rect.center().y,
            ),
            egui::vec2(16.0 + stretch, 16.0 - stretch * 0.3),
        );
        ui.painter().rect_filled(
            knob,
            egui::CornerRadius::same(8),
            Color32::from_rgb(255, 255, 255),
        );
    });
    clicked
}

#[derive(Clone, Copy)]
pub(crate) enum ButtonTone {
    Ghost,
    Solid,
    Sec,
    Accent,
}

/// Secondary button: 13/weight explícito, ctl en reposo. `Sec` lleva hairline
/// (el héroe verificado); el rojo bright queda para avisos y los rellenos de
/// color (OK/FAIL fill) para los botones de seguridad.
pub(crate) fn styled_button(
    label: impl Into<String>,
    tone: ButtonTone,
    min_width: f32,
    weight: u16,
) -> egui::Button<'static> {
    let (fill, stroke, text) = match tone {
        ButtonTone::Ghost => (Color32::TRANSPARENT, hairline_stroke(), MUTED()),
        ButtonTone::Solid => (SURFACE_3(), Stroke::NONE, TEXT()),
        ButtonTone::Sec => (SURFACE_3(), hairline_stroke(), TEXT()),
        ButtonTone::Accent => (ACCENT(), Stroke::NONE, ACCENT_INK),
    };
    egui::Button::new(sf_text(label.into(), TYPE_SMALL, weight, text))
        .fill(fill)
        .stroke(stroke)
        .corner_radius(egui::CornerRadius::same(RADIUS_CONTROL))
        .min_size(egui::vec2(min_width, BUTTON_H))
}

/// The single primary action (hero button): 48px, radio 10, 18/600.
/// `Ghost` es el estado desactivado (ctl + texto mudo), no un acento fantasma.
pub(crate) fn hero_button(label: &str, tone: ButtonTone) -> egui::Button<'static> {
    let (fill, stroke, text) = match tone {
        ButtonTone::Accent => (ACCENT(), Stroke::NONE, ACCENT_INK),
        ButtonTone::Sec => (SURFACE_3(), hairline_stroke(), TEXT()),
        ButtonTone::Ghost => (SURFACE_3(), hairline_stroke(), MUTED()),
        ButtonTone::Solid => (SURFACE_3(), hairline_stroke(), MUTED()),
    };
    egui::Button::new(sf_text(label, TYPE_TITLE, WEIGHT_SEMIBOLD, text))
        .fill(fill)
        .stroke(stroke)
        .corner_radius(egui::CornerRadius::same(RADIUS_HERO))
        .min_size(egui::vec2(0.0, HERO_H))
}

/// Label + value pair for a metrics row ("Libre" + "3500.5 GB"). The
/// 3-column shell zeroes `item_spacing.x` and children inherit it, which
/// glued these pairs into "Libre0 GB" — so the gap lives HERE, explicit.
pub(crate) fn metric_pair(ui: &mut egui::Ui, label: &str, value: &str) {
    ui.label(RichText::new(label).size(TYPE_SMALL).color(MUTED()));
    ui.add_space(5.0);
    ui.label(sf_text(value, TYPE_SMALL, WEIGHT_SEMIBOLD, TEXT_SOFT()));
}

/// One stat of the pre-ingest plan's header row (Shootday / Roll resuelto /
/// Tamaño fuente): etiqueta 13 muted, valor 15/600 truncado a una línea.
pub(crate) fn plan_stat(ui: &mut egui::Ui, label: &str, value: &str) {
    ui.vertical(|ui| {
        ui.add(
            egui::Label::new(RichText::new(label).size(TYPE_SMALL).color(MUTED()))
                .wrap_mode(egui::TextWrapMode::Extend),
        );
        ui.add(
            egui::Label::new(sf_text(value, TYPE_BODY, WEIGHT_SEMIBOLD, TEXT()))
                .wrap_mode(egui::TextWrapMode::Truncate),
        );
    });
}

pub(crate) fn summary_chip(ui: &mut egui::Ui, label: &str, value: String) {
    ui.vertical(|ui| {
        ui.add(
            egui::Label::new(sf_text(label, TYPE_SMALL, WEIGHT_SEMIBOLD, MUTED()))
                .wrap_mode(egui::TextWrapMode::Extend),
        );
        ui.add_space(SPACE_1);
        ui.add(
            egui::Label::new(sf_text(value, TYPE_SMALL, WEIGHT_SEMIBOLD, TEXT()))
                .wrap_mode(egui::TextWrapMode::Truncate),
        );
    });
}

/// The plan's CABE/NO CABE/NO DISPONIBLE verdict chip — 13/700 («el fallo
/// SIEMPRE grita»), matching its plain-text "CABE" 13/700 sibling.
pub(crate) fn chip_label(ui: &mut egui::Ui, text: &str, color: Color32) {
    egui::Frame::new()
        .fill(tint(color, 34))
        .corner_radius(egui::CornerRadius::same(6))
        .inner_margin(egui::Margin::symmetric(9, 3))
        .show(ui, |ui| {
            ui.label(sf_text(text, TYPE_SMALL, WEIGHT_BOLD, ink(color)));
        });
}

pub(crate) fn capitalize(s: &str) -> String {
    let mut chars = s.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
        None => String::new(),
    }
}
