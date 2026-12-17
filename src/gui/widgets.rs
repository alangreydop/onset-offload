//! Reusable widgets and formatting helpers: buttons, chips, segmented
//! controls, switches, label/value pairs and the small text formatters
//! (GB labels, log-line coloring). Generic pieces the panels compose;
//! nothing here reads NativeApp state.

#![cfg_attr(test, allow(dead_code))]

use super::*;

pub(crate) fn gb_label(gb: f64) -> String {
    if gb >= 950.0 {
        format!("{:.1} TB", gb / 1024.0)
    } else {
        format!("{gb:.0} GB")
    }
}

/// "usado / total" per the reference volume card ("118 / 128 GB").
#[cfg(test)]
pub(crate) fn location_capacity_label(loc: &Value) -> String {
    let free = loc.get("free_gb").and_then(Value::as_f64);
    let total = loc.get("total_gb").and_then(Value::as_f64);
    match (free, total) {
        (Some(free), Some(total)) => {
            format!(
                "{} / {}",
                gb_label((total - free).max(0.0)),
                gb_label(total)
            )
        }
        _ => tr("status.capacity_unavailable").to_string(),
    }
}

/// Used-space fraction (0.0-1.0), when both figures are known.
#[cfg(test)]
pub(crate) fn usage_fraction(loc: &Value) -> Option<f32> {
    let free = loc.get("free_gb").and_then(Value::as_f64)?;
    let total = loc.get("total_gb").and_then(Value::as_f64)?;
    if total <= 0.0 {
        return None;
    }
    Some((((total - free) / total).clamp(0.0, 1.0)) as f32)
}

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

fn paint_dashed_target(painter: &egui::Painter, rect: egui::Rect, color: Color32) {
    let dash = 9.0;
    let gap = 7.0;
    let stroke = Stroke::new(1.0_f32, color);
    let mut x = rect.left() + 14.0;
    while x < rect.right() - 14.0 {
        let end = (x + dash).min(rect.right() - 14.0);
        painter.line_segment(
            [egui::pos2(x, rect.top()), egui::pos2(end, rect.top())],
            stroke,
        );
        painter.line_segment(
            [egui::pos2(x, rect.bottom()), egui::pos2(end, rect.bottom())],
            stroke,
        );
        x += dash + gap;
    }
    let mut y = rect.top() + 14.0;
    while y < rect.bottom() - 14.0 {
        let end = (y + dash).min(rect.bottom() - 14.0);
        painter.line_segment(
            [egui::pos2(rect.left(), y), egui::pos2(rect.left(), end)],
            stroke,
        );
        painter.line_segment(
            [egui::pos2(rect.right(), y), egui::pos2(rect.right(), end)],
            stroke,
        );
        y += dash + gap;
    }
}

fn compact_board_path(path: &str) -> String {
    const MAX: usize = 44;
    let chars: Vec<char> = path.chars().collect();
    if chars.len() <= MAX {
        return path.to_string();
    }
    format!(
        "…{}",
        chars[chars.len() - (MAX - 1)..].iter().collect::<String>()
    )
}

/// A physical volume in the board's central staging tray. `Button` supplies
/// focus/Enter/Space behavior; `click_and_drag` adds direct manipulation
/// without making drag the only interaction.
pub(crate) fn disk_card(
    ui: &mut egui::Ui,
    id: impl std::hash::Hash,
    card: &crate::gui_model::DiskCardState,
    selected: bool,
    locked: bool,
    width: f32,
) -> egui::Response {
    let physical_state = if !card.connected {
        tr("board.error.disconnected")
    } else if card.stable_id.is_none() {
        tr("board.error.identity_unknown")
    } else {
        tr("board.ready")
    };
    let accessible_label = format!(
        "{} · {} · {}",
        card.name,
        bytes_capacity_label(card),
        physical_state
    );
    let response = ui
        .push_id(id, |ui| {
            let fill = if selected {
                tint(ACCENT(), 38)
            } else {
                SURFACE_2()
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
                    .corner_radius(egui::CornerRadius::same(12))
                    .min_size(egui::vec2(width.max(220.0), 72.0))
                    .wrap_mode(egui::TextWrapMode::Wrap)
                    .sense(egui::Sense::click_and_drag())
                    .selected(selected),
            )
            .on_hover_text(tr("board.disk_help"))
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
    let icon_color = if selected { ACCENT() } else { MUTED() };
    let state = if !card.connected {
        PhysicalMediaState::Disconnected
    } else if card.stable_id.is_none() {
        PhysicalMediaState::Warning
    } else {
        PhysicalMediaState::Ready
    };
    let painter = ui.painter_at(response.rect);
    draw_media_thumbnail(
        &painter,
        egui::Rect::from_center_size(
            egui::pos2(response.rect.left() + 60.0, response.rect.center().y),
            egui::vec2(76.0, 76.0),
        ),
        AppIcon::StorageDrive,
        icon_color,
        state,
    );
    painter.text(
        egui::pos2(
            response.rect.left() + 135.0,
            response.rect.center().y - 10.0,
        ),
        egui::Align2::LEFT_CENTER,
        &card.name,
        egui::FontId::new(14.0, weight_family(WEIGHT_SEMIBOLD)),
        TEXT(),
    );
    painter.text(
        egui::pos2(
            response.rect.left() + 135.0,
            response.rect.center().y + 11.0,
        ),
        egui::Align2::LEFT_CENTER,
        bytes_capacity_label(card),
        egui::FontId::new(12.0, egui::FontFamily::Proportional),
        MUTED(),
    );
    response
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum SlotVisualState {
    Empty,
    Assigned,
    Valid,
    Warning,
    Invalid,
    Locked,
}

fn physical_state_for_slot(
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

fn draw_empty_assignment_target(
    painter: &egui::Painter,
    rect: egui::Rect,
    role: crate::gui_model::DiskRole,
    helper: &str,
    color: Color32,
) {
    let center = if role == crate::gui_model::DiskRole::Source {
        egui::pos2(rect.center().x, rect.center().y - 8.0)
    } else {
        // Below the slot's own title.
        egui::pos2(rect.center().x, rect.center().y + 7.0)
    };
    if role == crate::gui_model::DiskRole::Source {
        draw_media_thumbnail(
            painter,
            egui::Rect::from_center_size(center, egui::vec2(100.0, 100.0)),
            AppIcon::MediaCard,
            color,
            PhysicalMediaState::Ready,
        );
    } else {
        let plus_rect = egui::Rect::from_center_size(center, egui::vec2(38.0, 38.0));
        draw_app_icon(painter, plus_rect, AppIcon::Plus, color);
    }
    let helper_offset = if role == crate::gui_model::DiskRole::Source {
        46.0
    } else {
        23.0
    };
    painter.text(
        egui::pos2(rect.center().x, center.y + helper_offset),
        egui::Align2::CENTER_TOP,
        helper,
        egui::FontId::new(12.0, egui::FontFamily::Proportional),
        color,
    );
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

/// One spatial role target. It is a real button so keyboard and assistive
/// input can assign the currently-selected disk exactly like a drop.
pub(crate) fn assignment_slot(
    ui: &mut egui::Ui,
    id: impl std::hash::Hash,
    label: &str,
    helper: &str,
    slot: &crate::gui_model::AssignmentSlotState,
    visual: SlotVisualState,
    min_height: f32,
) -> egui::Response {
    let color = ACCENT();
    let (fill, stroke, text_color) = match visual {
        SlotVisualState::Valid => (tint(color, 48), Stroke::new(2.0_f32, color), TEXT()),
        SlotVisualState::Warning => (tint(WARN(), 28), Stroke::new(1.5_f32, WARN()), TEXT()),
        SlotVisualState::Invalid => (tint(FAIL(), 34), Stroke::new(2.0_f32, FAIL()), ink(FAIL())),
        SlotVisualState::Assigned => (
            tint(color, 24),
            Stroke::new(1.0_f32, tint(color, 128)),
            TEXT(),
        ),
        SlotVisualState::Locked => (SURFACE_2(), hairline_stroke(), MUTED()),
        SlotVisualState::Empty => (
            SURFACE_2(),
            Stroke::new(1.0_f32, tint(MUTED(), 110)),
            TEXT_SOFT(),
        ),
    };
    let optional = if slot.required {
        String::new()
    } else {
        format!(" · {}", tr("board.optional"))
    };
    let assigned = slot
        .card
        .as_ref()
        .map(|card| card.name.as_str())
        .unwrap_or(helper);
    let conflict = slot
        .conflict
        .as_ref()
        .map(assignment_conflict_label)
        .unwrap_or_else(|| tr("board.ready").to_string());
    let accessible_label = format!("{label}{optional} · {assigned} · {conflict}");
    let response = ui
        .push_id(id, |ui| {
            ui.add_enabled(
                visual != SlotVisualState::Locked,
                egui::Button::new("")
                    .fill(fill)
                    .stroke(stroke)
                    .corner_radius(egui::CornerRadius::same(16))
                    .min_size(egui::vec2(ui.available_width().max(1.0), min_height))
                    .wrap_mode(egui::TextWrapMode::Wrap)
                    .sense(egui::Sense::click()),
            )
        })
        .inner;
    response.widget_info(|| {
        egui::WidgetInfo::labeled(
            egui::WidgetType::Button,
            visual != SlotVisualState::Locked,
            accessible_label.clone(),
        )
    });
    let painter = ui.painter_at(response.rect);
    painter.text(
        response.rect.left_top() + egui::vec2(14.0, 14.0),
        egui::Align2::LEFT_TOP,
        format!("{label}{optional}"),
        egui::FontId::new(14.0, weight_family(WEIGHT_SEMIBOLD)),
        text_color,
    );
    if let Some(card) = &slot.card {
        let media_state = physical_state_for_slot(card, slot.conflict.is_some());
        draw_role_media_thumbnail(
            &painter,
            egui::Rect::from_min_size(
                response.rect.left_top() + egui::vec2(14.0, 39.0),
                egui::vec2(56.0, 56.0),
            ),
            slot.role,
            color,
            media_state,
        );
        painter.text(
            response.rect.left_top() + egui::vec2(82.0, 43.0),
            egui::Align2::LEFT_TOP,
            &card.name,
            egui::FontId::new(14.0, weight_family(WEIGHT_SEMIBOLD)),
            TEXT(),
        );
        painter.text(
            response.rect.left_top() + egui::vec2(82.0, 64.0),
            egui::Align2::LEFT_TOP,
            bytes_capacity_label(card),
            egui::FontId::new(12.0, egui::FontFamily::Proportional),
            MUTED(),
        );
        if let Some(conflict) = &slot.conflict {
            let compact_warning = response.rect.height() < 160.0;
            let warning_rect = egui::Rect::from_min_size(
                response.rect.left_top()
                    + egui::vec2(
                        if compact_warning { 82.0 } else { 14.0 },
                        if compact_warning { 90.0 } else { 112.0 },
                    ),
                egui::vec2(15.0, 15.0),
            );
            let warning_color = if matches!(
                conflict,
                crate::gui_model::AssignmentConflict::MissingPhysicalIdentity
            ) {
                WARN()
            } else {
                FAIL()
            };
            draw_app_icon(&painter, warning_rect, AppIcon::Warning, warning_color);
            painter.text(
                warning_rect.right_center() + egui::vec2(5.0, 0.0),
                egui::Align2::LEFT_CENTER,
                assignment_conflict_label(conflict),
                egui::FontId::new(12.0, weight_family(WEIGHT_SEMIBOLD)),
                ink(warning_color),
            );
        } else {
            painter.text(
                response.rect.left_bottom() + egui::vec2(14.0, -14.0),
                egui::Align2::LEFT_BOTTOM,
                compact_board_path(&card.project_path),
                egui::FontId::new(12.0, egui::FontFamily::Monospace),
                MUTED(),
            );
        }
    } else {
        if visual == SlotVisualState::Empty {
            paint_dashed_target(&painter, response.rect.shrink(1.0), tint(MUTED(), 130));
        }
        draw_empty_assignment_target(&painter, response.rect, slot.role, helper, text_color);
    }
    let hover = match visual {
        SlotVisualState::Locked => tr("board.locked"),
        SlotVisualState::Valid => tr("board.drag_valid"),
        SlotVisualState::Warning => tr("board.error.identity_help"),
        SlotVisualState::Invalid => tr("board.drag_invalid"),
        SlotVisualState::Assigned => tr("board.disk_help"),
        SlotVisualState::Empty => helper,
    };
    response.on_hover_text(hover)
}

/// Compact state chip with a real icon, used where emoji would otherwise
/// change appearance by OS/font and break the product's visual language.
pub(crate) fn status_icon_chip(ui: &mut egui::Ui, icon: AppIcon, label: &str, color: Color32) {
    egui::Frame::new()
        .fill(tint(color, 24))
        .stroke(Stroke::new(1.0_f32, tint(color, 70)))
        .corner_radius(egui::CornerRadius::same(12))
        .inner_margin(egui::Margin::symmetric(9, 5))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 5.0;
                app_icon(ui, icon, 14.0, color);
                ui.label(sf_text(label, 12.0, WEIGHT_SEMIBOLD, color));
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
    ui.add_space(6.0);
    let mut clicked = false;
    egui::Frame::new()
        .fill(tint(color, 20))
        .stroke(Stroke::new(1.0_f32, tint(color, 70)))
        .corner_radius(egui::CornerRadius::same(9))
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
                            egui::Label::new(RichText::new(text).size(13.0).color(TEXT())).wrap(),
                        );
                    });
                });
            });
        });
    clicked
}

pub(crate) fn status_text_chip(ui: &mut egui::Ui, label: &str, color: Color32) {
    egui::Frame::new()
        .fill(tint(color, 24))
        .stroke(Stroke::new(1.0_f32, tint(color, 68)))
        .corner_radius(egui::CornerRadius::same(9))
        .inner_margin(egui::Margin::symmetric(17, 7))
        .show(ui, |ui| {
            ui.label(sf_text(label, 12.0, WEIGHT_SEMIBOLD, color));
        });
}

/// L1 caption (design v3 §Casing, guideline 08 + README — corrected from
/// guideline 07's uppercase+tracking): Title Case, 11/600, no case
/// transform, no extra tracking. Apple's own nav/section labels are never
/// uppercase — that was validated against real screenshots after guideline
/// 07 shipped. A real Semibold face (not `.strong()`'s color-only emphasis)
/// still carries the hierarchy. Used for every panel/action-family caption
/// ("Volúmenes", "Plan de Ingesta", the Edición Avanzada group captions,
/// etc.) — the source strings themselves must already be Title Case.
pub(crate) fn eyebrow(ui: &mut egui::Ui, text: &str) {
    ui.label(sf_text(text, 12.0, WEIGHT_SEMIBOLD, MUTED()));
}

/// `icon`: one of the 6 design-v3 panel-caption icon names (guideline 08),
/// drawn between the disclosure triangle and the title — the only 2 of the
/// 6 that live behind this shared collapsible-row painter instead of a
/// plain `ui.horizontal` + `eyebrow()` (Edición Avanzada, Proyecto (Perfil)).
pub(crate) fn collapsible_header_row(
    ui: &mut egui::Ui,
    open: bool,
    title: &str,
    icon: &str,
    trailing: Option<&str>,
) -> egui::Response {
    let width = ui.available_width();
    let (rect, response) = ui.allocate_exact_size(egui::vec2(width, 44.0), egui::Sense::click());
    let painter = ui.painter();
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
    painter.text(
        egui::pos2(rect.left() + 38.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        title,
        egui::FontId::new(14.0, egui::FontFamily::Proportional),
        TEXT(),
    );
    if let Some(trailing) = trailing {
        painter.text(
            egui::pos2(rect.right(), rect.center().y),
            egui::Align2::RIGHT_CENTER,
            trailing,
            egui::FontId::new(12.0, egui::FontFamily::Proportional),
            ink(ACCENT()),
        );
    }
    response
}

/// Rounded pill chip (presets, config chips). `active` fills with `accent`.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn chip_response(
    ui: &mut egui::Ui,
    id: impl std::hash::Hash,
    label: &str,
    active: bool,
    row_width: f32,
) -> egui::Response {
    let (fill, text_color) = if active {
        (ACCENT(), ACCENT_INK)
    } else {
        (SURFACE_3(), TEXT_SOFT())
    };
    // Pre-lay the label bounded to the FULL panel width (`row_width`, captured
    // by the caller before the wrapped row), NOT the leftover sliver
    // (`available_width`). A flexible wrapping label reports a ~1-glyph min
    // width inside `horizontal_wrapped`, so egui squeezes the chip into the
    // sliver at the row's edge (text collapses to one letter per line and the
    // pill spills past the panel — a bug seen in use). A pre-laid galley has a
    // FIXED size, so the row wraps at chip boundaries; and a chip whose text is
    // wider than the whole panel wraps to two lines WITHIN the panel instead of
    // overflowing (design spec: "los componentes deben tolerar wrap"). A
    // horizontal layout's own `max_rect` is unbounded on the main axis, which is
    // why the width has to come from the caller.
    let h_pad = 12.0_f32;
    // guideline 10 §A.2: 26px FIXED height, radius = height/2 = 13 (pill).
    // Deriving the height from the galley's own line-height metric (the old
    // `galley.size().y + v_pad*2`) made the pill's height — and therefore
    // its pill radius — drift by a px or two across weights/fonts.
    const CHIP_H: f32 = 26.0;
    let wrap_width = (row_width - h_pad * 2.0).max(1.0);
    // Design v2 §A3: presets/config chips are 12/600 — a real Semibold
    // face, set directly on the FontId since this helper pre-lays its own
    // galley instead of going through `RichText`.
    let galley = ui.painter().layout(
        label.to_owned(),
        egui::FontId::new(12.0, weight_family(WEIGHT_SEMIBOLD)),
        text_color,
        wrap_width,
    );
    // Paint the pill manually so its footprint is EXACTLY the pre-laid galley
    // plus padding — no re-layout against the frame's own (large) available
    // width, which is what would otherwise let the label expand and overflow.
    let _ = id;
    let desired = egui::vec2(galley.size().x + h_pad * 2.0, CHIP_H);
    let (rect, response) = ui.allocate_exact_size(desired, egui::Sense::click());
    ui.painter()
        .rect_filled(rect, egui::CornerRadius::same((CHIP_H / 2.0) as u8), fill);
    // Vertically centered on the rect's true center, not a fixed top-offset
    // — the volume-card capacity figure had exactly this bug (a manually
    // painted glyph whose visual center didn't match a box-height guess).
    ui.painter().galley(
        egui::pos2(rect.left() + h_pad, rect.center().y - galley.size().y / 2.0),
        galley,
        text_color,
    );
    response
}

/// Design v2 §C1: a labeled field sized by the CALLER'S width (the caller
/// passes a column sub-`ui`, so this fills it, matching `identity_field`'s
/// own pattern) with its label directly above (4px gap) — replaces the old
/// shared `egui::Grid` layout, whose single label column sized itself to
/// the widest label across all 14 rows, pushing every field to start
/// ~220px in regardless of its own label's length. `mono` selects SF Mono
/// for path-like values (folder structure fields).
pub(crate) fn advanced_field(ui: &mut egui::Ui, label: &str, value: &mut String, mono: bool) {
    ui.vertical(|ui| {
        ui.label(RichText::new(label).size(12.0).color(MUTED()));
        ui.add_space(SPACE_1);
        let width = ui.available_width();
        let font = if mono {
            egui::FontId::monospace(13.0)
        } else {
            egui::FontId::proportional(13.0)
        };
        ui.add(
            egui::TextEdit::singleline(value)
                .desired_width(width)
                .background_color(SURFACE_2())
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
        ui.add(egui::Label::new(RichText::new(label).size(12.0).color(MUTED())).wrap());
        ui.add_space(SPACE_1);
        ui.add(
            egui::TextEdit::singleline(value)
                .desired_width(96.0)
                .background_color(SURFACE_2())
                .text_color(TEXT())
                .margin(egui::Margin::symmetric(9, 6)),
        );
    });
}

/// A neutral macOS-style segmented control (Unidad, Tipo de media, Roll
/// Auto/Manual): container SURFACE_2() + hairline, active segment SURFACE_3() +
/// TEXT(), inactive transparent + MUTED(). Returns the newly-picked value.
pub(crate) fn segmented_control(
    ui: &mut egui::Ui,
    id: impl std::hash::Hash,
    options: &[&str],
    active: &str,
) -> Option<String> {
    let mut picked = None;
    ui.push_id(id, |ui| {
        egui::Frame::new()
            .fill(SURFACE_2())
            .stroke(hairline_stroke())
            .corner_radius(egui::CornerRadius::same(7))
            .inner_margin(egui::Margin::same(2))
            .show(ui, |ui| {
                // The active pill is painted under the labels, so its slot is
                // reserved before them and filled once their rects are known.
                let pill = ui.painter().add(egui::Shape::Noop);
                let mut cells: Vec<egui::Rect> = Vec::with_capacity(options.len());
                ui.horizontal(|ui| {
                    // Crash-class fix (2026-07-07, see role_segmented_control):
                    // the old `.max(1.0) - 2.0` clamped BEFORE subtracting,
                    // so the result itself could still go negative on a
                    // narrow frame. Clamp AFTER.
                    let seg_width = (ui.available_width() / options.len() as f32 - 2.0).max(1.0);
                    for option in options {
                        let on = *option == active;
                        let text = if on { TEXT() } else { MUTED() };
                        let resp = ui.add_sized(
                            // Design v2 §B: every regular control (fields,
                            // selects, segmented) shares CONTROL_H (28, the
                            // macOS HIG minimum target) — was 26.
                            egui::vec2(seg_width, CONTROL_H),
                            egui::Button::new(sf_text(*option, 12.0, WEIGHT_SEMIBOLD, text))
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
                            SURFACE_3(),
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

/// The role segmented control on each volume row: Fuente | Primario | Backup | —.
/// Active segment fills with the role's semantic color (accent/accent/ok);
/// roles are unique (assigning one clears any prior holder — see `assign_path`).
///
/// guideline 09 §4.5: outer 32px (`BUTTON_H`), 2px padding, 4 equal cells
/// with an exact 2px gap, cell height 28px (`CONTROL_H`), cell radius 6.
/// Drawn with manual rects (not `ui.horizontal`) exactly like the spec's own
/// recipe — the 2px gap must never depend on an inherited `item_spacing`.
#[cfg(test)]
pub(crate) fn role_segmented_control(
    ui: &mut egui::Ui,
    id: impl std::hash::Hash,
    active: Option<&'static str>,
) -> Option<&'static str> {
    let mut picked = None;
    let segments: [(&str, &'static str); 4] = [
        (tr("role.source_short"), "source"),
        (tr("role.primary_short"), "root"),
        (tr("role.backup_short"), "root2"),
        ("—", "none"),
    ];
    ui.push_id(id, |ui| {
        let (outer, _) = ui.allocate_exact_size(
            egui::vec2(ui.available_width(), BUTTON_H),
            egui::Sense::hover(),
        );
        ui.painter()
            .rect_filled(outer, egui::CornerRadius::same(8), SURFACE_3());
        let inner = outer.shrink(2.0);
        let gap = 2.0;
        let n = segments.len() as f32;
        // Crash fix (2026-07-07): on a narrow/transitional frame (e.g. mid
        // window resize, or a very small `available_width`), this could go
        // to 0 or negative, handing `ui.interact` a degenerate rect
        // (`Rect::from_min_size` doesn't clamp). egui's hit_test
        // provisionally picks a widget as `closest_hit` from LOCAL-space
        // distance, then LATER drops any negative/NaN rect from the `close`
        // list it gets compared against — so a degenerate rect here doesn't
        // fail at the source, it corrupts hit-testing on a LATER
        // frame/click, anywhere in the app (`egui-0.34.3/src/hit_test.rs`
        // lines 68-70 vs. 91). `.max(1.0)` keeps every segment interactable
        // (if visually squeezed) instead of degenerate.
        let seg_w = ((inner.width() - gap * (n - 1.0)) / n).max(1.0);
        for (i, (label, field)) in segments.iter().enumerate() {
            let x = inner.left() + (i as f32) * (seg_w + gap);
            let seg = egui::Rect::from_min_size(
                egui::pos2(x, inner.top()),
                egui::vec2(seg_w, inner.height()),
            );
            let on = active == Some(*field) || (*field == "none" && active.is_none());
            let resp = ui.interact(seg, ui.id().with(i), egui::Sense::click());
            // Reference roleColor map: fuente/primario accent, backup ok,
            // "—" active = MUTED() fill (a visible gray pill). Inactive
            // cells get a barely-there hover tint — not in the spec, but a
            // 4-way toggle with zero hover feedback reads as unresponsive.
            let (fill, text_color) = if on && *field != "none" {
                (slot_accent(field), ACCENT_INK)
            } else if on {
                (MUTED(), ACCENT_INK)
            } else if resp.hovered() {
                (veil(20), TEXT_SOFT())
            } else {
                (Color32::TRANSPARENT, TEXT_SOFT())
            };
            ui.painter()
                .rect_filled(seg, egui::CornerRadius::same(6), fill);
            ui.painter().text(
                seg.center(),
                egui::Align2::CENTER_CENTER,
                *label,
                egui::FontId::new(12.0, weight_family(WEIGHT_SEMIBOLD)),
                text_color,
            );
            if resp.clicked() && !on {
                picked = Some(*field);
            }
        }
    });
    picked
}

/// iOS-style switch (5 rows in the Jornada panel: Plan B, ASC MHL, Proxies,
/// Reporte PDF, Force). ON = ok green track, knob right; OFF = SURFACE_3() track.
pub(crate) fn switch_toggle(ui: &mut egui::Ui, id: impl std::hash::Hash, on: bool) -> bool {
    let mut clicked = false;
    ui.push_id(id, |ui| {
        let (rect, response) = ui.allocate_exact_size(egui::vec2(36.0, 22.0), egui::Sense::click());
        clicked = response.clicked();
        let t = ui
            .ctx()
            .animate_bool_with_time(ui.id().with("knob"), on, GLIDE_SECONDS);
        let fill = SURFACE_3().lerp_to_gamma(OK(), t);
        ui.painter()
            .rect_filled(rect, egui::CornerRadius::same(11), fill);
        // The knob widens while it travels and is round again at each end.
        let stretch = 4.0 * t * (1.0 - t) * 5.0;
        let knob = egui::Rect::from_center_size(
            egui::pos2(
                egui::lerp(rect.left() + 11.0..=rect.right() - 11.0, t),
                rect.center().y,
            ),
            egui::vec2(18.0 + stretch, 18.0 - stretch * 0.3),
        );
        ui.painter().rect_filled(
            knob,
            egui::CornerRadius::same(9),
            Color32::from_rgb(255, 255, 255),
        );
    });
    clicked
}

#[derive(Clone, Copy)]
pub(crate) enum ButtonTone {
    Ghost,
    Solid,
    Accent,
    Danger,
}

/// Design v2 §A3/§B9: 12.5 was an orphan value with no role in the named
/// scale — every secondary button is 13pt now (height BUTTON_H=32, already
/// correct). Weight is explicit per call site: 600 for regular actions
/// (save config, "Elegir fuente…"), 700 for the one safety-critical
/// exception — the gate release button (§ gate_control) — matching the
/// spec's distinct "13/700" call there.
pub(crate) fn styled_button(
    label: impl Into<String>,
    tone: ButtonTone,
    min_width: f32,
    weight: u16,
) -> egui::Button<'static> {
    let (fill, stroke, text) = match tone {
        ButtonTone::Ghost => (Color32::TRANSPARENT, hairline_stroke(), MUTED()),
        ButtonTone::Solid => (SURFACE_3(), Stroke::NONE, TEXT_SOFT()),
        ButtonTone::Accent => (ACCENT(), Stroke::NONE, ACCENT_INK),
        ButtonTone::Danger => (FAIL(), Stroke::NONE, ACCENT_INK),
    };
    egui::Button::new(sf_text(label.into(), 13.0, weight, text))
        .fill(fill)
        .stroke(stroke)
        .corner_radius(egui::CornerRadius::same(8))
        .min_size(egui::vec2(min_width, BUTTON_H))
}

/// The single primary action (hero button): 44px, radius 10, one of four
/// tones the Ingest state machine drives (primary/running/danger/disabled).
pub(crate) fn hero_button(label: &str, tone: ButtonTone) -> egui::Button<'static> {
    let (fill, stroke, text) = match tone {
        ButtonTone::Accent => (ACCENT(), Stroke::NONE, ACCENT_INK),
        ButtonTone::Danger => (FAIL(), Stroke::NONE, ACCENT_INK),
        ButtonTone::Ghost => (
            tint(ACCENT(), 34),
            Stroke::new(1.0_f32, tint(ACCENT(), 85)),
            ACCENT(),
        ),
        _ => (SURFACE_2(), hairline_stroke(), TEXT_SOFT()),
    };
    egui::Button::new(sf_text(label, 15.0, WEIGHT_SEMIBOLD, text))
        .fill(fill)
        .stroke(stroke)
        .corner_radius(egui::CornerRadius::same(10))
        .min_size(egui::vec2(0.0, HERO_H))
}

/// Compact identity readout used by `project_profile_summary`. The label is
/// short and known (Extend: never wraps); the value is operator-entered and
/// unbounded (Truncate: stays on one line with an ellipsis, instead of the
/// old plain-wrap behavior that turned "Mountain Road" into three stacked
/// lines in the narrow Jornada column's 2-column grid).
/// Label + value pair for a metrics row ("Libre" + "3500.5 GB"). The
/// 3-column shell zeroes `item_spacing.x` and children inherit it, which
/// glued these pairs into "Libre0 GB" — so the gap lives HERE, explicit,
/// immune to whatever spacing the context inherited.
pub(crate) fn metric_pair(ui: &mut egui::Ui, label: &str, value: &str) {
    ui.label(RichText::new(label).size(12.0).color(MUTED()));
    ui.add_space(5.0);
    ui.label(sf_text(value, 12.0, WEIGHT_SEMIBOLD, TEXT_SOFT()));
}

/// One stat of the pre-ingest plan's header row (Shootday / Roll resuelto /
/// Tamaño fuente). Same wrap discipline as `summary_chip`: the label is
/// short and known (Extend: never wraps), the value is derived but can be
/// squeezed by a narrow Operación column (Truncate: one line + ellipsis,
/// instead of the letter-per-line vertical strip plain wrapping produced
/// at a 1024px window).
pub(crate) fn plan_stat(ui: &mut egui::Ui, label: &str, value: &str) {
    ui.vertical(|ui| {
        ui.add(
            egui::Label::new(RichText::new(label).size(12.0).color(MUTED()))
                .wrap_mode(egui::TextWrapMode::Extend),
        );
        ui.add(
            egui::Label::new(sf_text(value, 13.0, WEIGHT_SEMIBOLD, TEXT()))
                .wrap_mode(egui::TextWrapMode::Truncate),
        );
    });
}

pub(crate) fn summary_chip(ui: &mut egui::Ui, label: &str, value: String) {
    ui.vertical(|ui| {
        ui.add(
            egui::Label::new(sf_text(label, 12.0, WEIGHT_SEMIBOLD, MUTED()))
                .wrap_mode(egui::TextWrapMode::Extend),
        );
        ui.add_space(3.0);
        ui.add(
            egui::Label::new(sf_text(value, 13.0, WEIGHT_SEMIBOLD, TEXT()))
                .wrap_mode(egui::TextWrapMode::Truncate),
        );
    });
}

/// The plan's CABE/NO CABE/NO DISPONIBLE verdict chip — design v2: 11/700
/// ("el fallo SIEMPRE grita"), matching its plain-text "CABE" 11/700 sibling.
pub(crate) fn chip_label(ui: &mut egui::Ui, text: &str, color: Color32) {
    egui::Frame::new()
        .fill(tint(color, 34))
        .corner_radius(egui::CornerRadius::same(6))
        .inner_margin(egui::Margin::symmetric(9, 3))
        .show(ui, |ui| {
            ui.label(sf_text(text, 12.0, WEIGHT_BOLD, color));
        });
}

pub(crate) fn capitalize(s: &str) -> String {
    let mut chars = s.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
        None => String::new(),
    }
}
