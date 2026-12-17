//! Visual tokens and chrome for the "Consola" design system: color
//! constants, the egui style, hairline/check painting primitives and the
//! shared panel frames. Pure look — no state, no layout logic.

#![cfg_attr(test, allow(dead_code))]

use super::*;
#[cfg(not(test))]
use std::sync::atomic::{AtomicU8, Ordering};

pub(crate) const VISUAL_SYSTEM_ID: &str = "onset-offload-native-consola-redesign-2026-07";

/// Resolved Dark/Light. Design v3 (README §Apariencia, guideline 08): the
/// app defaults to following the OS ("Automático"), which egui 0.34 already
/// tracks live via `ThemePreference::System` (its own default) — no
/// NSAppearance/objc2 code needed, `ctx.theme()` resolves it every frame.
/// This global atomic mirrors `strings.rs`'s `CURRENT_LANG`: every color
/// accessor below is called from deep inside panel-drawing code that has no
/// `&Context` handy, so `sync_appearance` (called once per frame from
/// `logic()`) is the single writer, and everything else just reads it.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Theme {
    Dark,
    Light,
}

#[cfg(not(test))]
static CURRENT_THEME: AtomicU8 = AtomicU8::new(0); // 0 = Dark, 1 = Light

// Tests run in parallel: one that switches the theme must not repaint others.
#[cfg(test)]
thread_local! {
    static TEST_THEME: std::cell::Cell<Theme> = const { std::cell::Cell::new(Theme::Dark) };
}

#[cfg(test)]
pub(crate) fn current_theme() -> Theme {
    TEST_THEME.get()
}

#[cfg(test)]
pub(crate) fn set_current_theme(theme: Theme) {
    TEST_THEME.set(theme);
}

#[cfg(not(test))]
pub(crate) fn current_theme() -> Theme {
    match CURRENT_THEME.load(Ordering::Relaxed) {
        1 => Theme::Light,
        _ => Theme::Dark,
    }
}

#[cfg(not(test))]
pub(crate) fn set_current_theme(theme: Theme) {
    CURRENT_THEME.store(if theme == Theme::Light { 1 } else { 0 }, Ordering::Relaxed);
}

/// `config["appearance"]` ("claro" | "oscuro" | anything else, including
/// empty/missing, is "automático" — same fallback discipline as `Lang`).
pub(crate) fn appearance_preference(config_value: &str) -> egui::ThemePreference {
    match config_value {
        "claro" => egui::ThemePreference::Light,
        "oscuro" => egui::ThemePreference::Dark,
        _ => egui::ThemePreference::System,
    }
}

/// Called once per frame from `logic()`: applies the operator's Apariencia
/// choice, then re-reads what that actually resolved to (in "Automático" /
/// `ThemePreference::System`, `ctx.theme()` tracks the OS live) and, only on
/// an actual change, updates the global + rebuilds the style — every color
/// accessor and `configure_style`'s egui-chrome overrides read from there.
pub(crate) fn sync_appearance(ctx: &egui::Context, config_value: &str) {
    ctx.set_theme(appearance_preference(config_value));
    let resolved = match ctx.theme() {
        egui::Theme::Dark => Theme::Dark,
        egui::Theme::Light => Theme::Light,
    };
    if resolved != current_theme() {
        set_current_theme(resolved);
        configure_style(ctx);
    }
}

// Tokens — "Consola" design tokens (styles.css
// for dark, README §Apariencia for light). Layering is by FILL, not border:
// surfaces get progressively lighter from canvas -> panel -> control, except
// SURFACE_2() which is a RECESSED/inset tone (darker than the panel it sits in
// in dark mode) used for nested rows and form fields. Kept as zero-arg
// functions (not consts) so the theme can change at runtime; the ALLCAPS
// names are deliberate — every call site is the exact old constant plus
// `()`, nothing else changed.
#[allow(non_snake_case)]
pub(crate) fn BG_0() -> Color32 {
    match current_theme() {
        Theme::Dark => Color32::from_rgb(0x00, 0x00, 0x00),
        Theme::Light => Color32::from_rgb(0xec, 0xec, 0xee),
    }
}
#[allow(non_snake_case)]
pub(crate) fn SURFACE_1() -> Color32 {
    match current_theme() {
        Theme::Dark => Color32::from_rgb(0x1c, 0x1c, 0x1e),
        Theme::Light => Color32::from_rgb(0xff, 0xff, 0xff),
    }
}
#[allow(non_snake_case)]
pub(crate) fn SURFACE_2() -> Color32 {
    match current_theme() {
        Theme::Dark => Color32::from_rgb(0x13, 0x13, 0x14),
        Theme::Light => Color32::from_rgb(0xf5, 0xf5, 0xf7),
    }
}
#[allow(non_snake_case)]
pub(crate) fn SURFACE_3() -> Color32 {
    match current_theme() {
        Theme::Dark => Color32::from_rgb(0x2c, 0x2c, 0x2e),
        Theme::Light => Color32::from_rgb(0xe5, 0xe5, 0xea),
    }
}
// DESIGN-QUESTION: README §Apariencia never gives the engine log's light
// value (only the 4 generic surfaces). Using SURFACE_2() light (#f5f5f7) —
// the same "nested/recessed" role LOG_BG() plays in dark mode relative to
// SURFACE_1() — until the design settles it.
#[allow(non_snake_case)]
pub(crate) fn LOG_BG() -> Color32 {
    match current_theme() {
        Theme::Dark => Color32::from_rgb(0x0d, 0x0d, 0x0e),
        Theme::Light => Color32::from_rgb(0xf5, 0xf5, 0xf7),
    }
}
#[allow(non_snake_case)]
pub(crate) fn TEXT() -> Color32 {
    match current_theme() {
        Theme::Dark => Color32::from_rgb(0xf5, 0xf5, 0xf7),
        Theme::Light => Color32::from_rgb(0x1d, 0x1d, 0x1f), // label
    }
}
#[allow(non_snake_case)]
pub(crate) fn TEXT_SOFT() -> Color32 {
    match current_theme() {
        Theme::Dark => Color32::from_rgb(0xd1, 0xd1, 0xd6),
        Theme::Light => Color32::from_rgb(0x3a, 0x3a, 0x3c), // secondaryLabel
    }
}
#[allow(non_snake_case)]
pub(crate) fn MUTED() -> Color32 {
    match current_theme() {
        Theme::Dark => Color32::from_rgb(0x98, 0x98, 0x9d),
        Theme::Light => Color32::from_rgb(0x6e, 0x6e, 0x73), // tertiaryLabel
    }
}
#[allow(non_snake_case)]
pub(crate) fn FAINT() -> Color32 {
    match current_theme() {
        Theme::Dark => Color32::from_rgb(0x63, 0x63, 0x66),
        Theme::Light => Color32::from_rgb(0x8e, 0x8e, 0x93), // quaternaryLabel
    }
}
// Semantic accents: light values are Apple's own official light-background
// variants (more saturated than dark, by contrast) — not the same hex
// reused, per README §Apariencia.
#[allow(non_snake_case)]
pub(crate) fn ACCENT() -> Color32 {
    match current_theme() {
        Theme::Dark => Color32::from_rgb(0x0a, 0x84, 0xff),
        Theme::Light => Color32::from_rgb(0x00, 0x7a, 0xff),
    }
}
/// White text on an accent-filled control — legible on both the dark and
/// light accent blue, so (unlike the others) this one never changes; kept
/// as a real const rather than a theme-matched function.
pub(crate) const ACCENT_INK: Color32 = Color32::from_rgb(0xff, 0xff, 0xff);
#[allow(non_snake_case)]
pub(crate) fn OK() -> Color32 {
    match current_theme() {
        Theme::Dark => Color32::from_rgb(0x30, 0xd1, 0x58),
        Theme::Light => Color32::from_rgb(0x34, 0xc7, 0x59),
    }
}
#[allow(non_snake_case)]
pub(crate) fn WARN() -> Color32 {
    match current_theme() {
        Theme::Dark => Color32::from_rgb(0xff, 0x9f, 0x0a),
        Theme::Light => Color32::from_rgb(0xff, 0x95, 0x00),
    }
}
#[allow(non_snake_case)]
pub(crate) fn FAIL() -> Color32 {
    match current_theme() {
        Theme::Dark => Color32::from_rgb(0xff, 0x45, 0x3a),
        Theme::Light => Color32::from_rgb(0xff, 0x3b, 0x30),
    }
}
/// The shade of a semantic colour to WRITE with. The system colours are made
/// for fills: as small text on their own tint, green and orange stay near 2:1
/// on the light theme, where 4.5:1 is the minimum to be readable. Anything
/// that is not one of the four semantic colours comes back untouched.
pub(crate) fn ink(color: Color32) -> Color32 {
    let dark = current_theme() == Theme::Dark;
    if color == ACCENT() {
        if dark {
            Color32::from_rgb(0x4d, 0xa6, 0xff)
        } else {
            Color32::from_rgb(0x00, 0x55, 0xb3)
        }
    } else if color == FAIL() {
        if dark {
            Color32::from_rgb(0xff, 0x7a, 0x70)
        } else {
            Color32::from_rgb(0xb4, 0x1f, 0x16)
        }
    } else if color == OK() && !dark {
        Color32::from_rgb(0x12, 0x66, 0x2b)
    } else if color == WARN() && !dark {
        Color32::from_rgb(0x85, 0x47, 0x00)
    } else {
        color
    }
}

/// System colors carry meaning (accent=activo/primario, ok=verificado/backup,
/// warn=aviso, fail=el color más importante) — never repurposed for decoration.
/// Hairline base alpha, dark mode: rgba(255,255,255,.07). Light mode uses a
/// different base color AND alpha (rgba(0,0,0,.09), README §Apariencia) —
/// see `hairline_stroke`/`hairline_color`, which can't share one constant.
pub(crate) const HAIRLINE_ALPHA: u8 = 18;

/// Role -> semantic color: fuente/primario are accent (activo/primario),
/// backup is ok (verificado). Matches the design's `roleColor` map exactly.
#[cfg(test)]
pub(crate) fn slot_accent(field: &str) -> Color32 {
    match field {
        "root2" => OK(),
        _ => ACCENT(),
    }
}

// ---- Design v2 spacing/height tokens (guideline 07 §B10) — an 8pt grid
// with a 4pt subgrid; every panel/control metric in the redesign traces
// back to one of these values, never a bespoke number. (§B10 also names a
// 24 "página" step; nothing in the egui port needs it yet — add it back
// the day a real call site does, rather than carry a dead constant.)
pub(crate) const SPACE_1: f32 = 4.0;
pub(crate) const SPACE_2: f32 = 8.0;
pub(crate) const SPACE_3: f32 = 12.0;
pub(crate) const SPACE_4: f32 = 16.0;
pub(crate) const SPACE_5: f32 = 20.0;
/// Regular control height (fields, selects, segmented rows, eject) — the
/// macOS HIG minimum click target, and a multiple of 4.
pub(crate) const CONTROL_H: f32 = 28.0;
/// Secondary/action button height (save, action grid).
pub(crate) const BUTTON_H: f32 = 32.0;
/// The one hero action (Ingestar).
pub(crate) const HERO_H: f32 = 44.0;

// ---- Design v2 type scale (guideline 07 §A + README "Tipografía v2") ----
// Weight is now a REAL font face, not `.strong()` (which only recolors
// text in egui — never changes the glyph outline). 400/Regular has no
// separate family: it's `FontFamily::Proportional`, already SF Pro Text
// Regular via `fonts::definitions()`.
pub(crate) const WEIGHT_MEDIUM: u16 = 500;
pub(crate) const WEIGHT_SEMIBOLD: u16 = 600;
pub(crate) const WEIGHT_BOLD: u16 = 700;

/// The named egui family for a design weight. 400 (or anything else
/// unrecognized) is the default Proportional face.
pub(crate) fn weight_family(weight: u16) -> egui::FontFamily {
    match weight {
        700 => family_bold(),
        600 => family_semibold(),
        500 => family_medium(),
        _ => egui::FontFamily::Proportional,
    }
}

/// Build a `RichText` at a design weight instead of `.strong()`'s
/// color-only "emphasis". The single point every weighted text callsite
/// routes through, so weight selection logic lives in exactly one place.
pub(crate) fn sf_text(text: impl Into<String>, size: f32, weight: u16, color: Color32) -> RichText {
    RichText::new(text.into())
        .size(size)
        .family(weight_family(weight))
        .color(ink(color))
}

pub(crate) fn configure_style(ctx: &egui::Context) {
    let _visual_system_id = VISUAL_SYSTEM_ID;
    let mut style = (*ctx.global_style()).clone();
    // The egui-native chrome our own overrides below don't touch (text
    // cursor, window shadow, scrollbar defaults) still needs to match —
    // Design v3 §Apariencia.
    style.visuals = match current_theme() {
        Theme::Dark => egui::Visuals::dark(),
        Theme::Light => egui::Visuals::light(),
    };
    style.visuals.window_fill = SURFACE_1();
    style.visuals.panel_fill = SURFACE_1();
    style.visuals.extreme_bg_color = BG_0();
    style.visuals.hyperlink_color = ACCENT();
    style.visuals.selection.bg_fill = ACCENT();
    style.visuals.selection.stroke = Stroke::new(1.0_f32, ACCENT());
    // Disabled controls must remain identifiable in a field UI without
    // looking active. egui's 0.5 default made the primary ingest action
    // almost disappear against the dark surface at the 1024px minimum.
    style.visuals.disabled_alpha = 0.70;
    style.visuals.widgets.noninteractive.bg_fill = SURFACE_1();
    style.visuals.widgets.noninteractive.weak_bg_fill = SURFACE_2();
    style.visuals.widgets.noninteractive.bg_stroke = hairline_stroke();
    style.visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, TEXT());
    style.visuals.widgets.inactive.bg_fill = SURFACE_2();
    style.visuals.widgets.inactive.weak_bg_fill = SURFACE_2();
    style.visuals.widgets.inactive.bg_stroke = hairline_stroke();
    style.visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, TEXT_SOFT());
    style.visuals.widgets.hovered.bg_fill = SURFACE_3();
    style.visuals.widgets.hovered.weak_bg_fill = SURFACE_3();
    style.visuals.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, soft_accent());
    style.visuals.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, TEXT());
    style.visuals.widgets.active.bg_fill = SURFACE_3();
    style.visuals.widgets.active.weak_bg_fill = SURFACE_3();
    style.visuals.widgets.active.bg_stroke = Stroke::new(1.0_f32, ACCENT());
    style.visuals.widgets.active.fg_stroke = Stroke::new(1.0_f32, TEXT());
    for visuals in [
        &mut style.visuals.widgets.noninteractive,
        &mut style.visuals.widgets.inactive,
        &mut style.visuals.widgets.hovered,
        &mut style.visuals.widgets.active,
    ] {
        visuals.corner_radius = egui::CornerRadius::same(7);
    }
    style.spacing.item_spacing = egui::vec2(10.0, 9.0);
    style.spacing.button_padding = egui::vec2(12.0, 7.0);
    // Design v2 §B5: 30 -> CONTROL_H (28, the macOS HIG minimum target).
    style.spacing.interact_size = egui::vec2(36.0, CONTROL_H);
    style.spacing.window_margin = egui::Margin::same(0);
    style.text_styles.insert(
        egui::TextStyle::Body,
        egui::FontId::new(13.0, egui::FontFamily::Proportional),
    );
    style.text_styles.insert(
        egui::TextStyle::Button,
        egui::FontId::new(13.0, egui::FontFamily::Proportional),
    );
    style.text_styles.insert(
        egui::TextStyle::Monospace,
        egui::FontId::new(12.0, egui::FontFamily::Monospace),
    );
    ctx.set_global_style(style);
}

/// Dark and light hairlines aren't a simple alpha swap on the same base —
/// README §Apariencia gives light its own value (rgba(0,0,0,.09), ≈ alpha
/// 23), distinct from dark's rgba(255,255,255,.07) (`HAIRLINE_ALPHA` = 18)
/// — hence a full per-theme match instead of reusing `veil`.
pub(crate) fn hairline_color() -> Color32 {
    match current_theme() {
        Theme::Dark => Color32::from_rgba_unmultiplied(255, 255, 255, HAIRLINE_ALPHA),
        Theme::Light => Color32::from_rgba_unmultiplied(0, 0, 0, 23),
    }
}

pub(crate) fn hairline_stroke() -> Stroke {
    Stroke::new(1.0_f32, hairline_color())
}

pub(crate) fn soft_accent() -> Color32 {
    tint(ACCENT(), 120)
}

pub(crate) fn tint(color: Color32, alpha: u8) -> Color32 {
    Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), alpha)
}

#[cfg(test)]
pub(crate) fn veil(alpha: u8) -> Color32 {
    let base = match current_theme() {
        Theme::Dark => Color32::WHITE,
        Theme::Light => Color32::BLACK,
    };
    tint(base, alpha)
}

pub(crate) fn hairline(ui: &mut egui::Ui) {
    let (rect, _) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 1.0), egui::Sense::hover());
    ui.painter()
        .line_segment([rect.left_center(), rect.right_center()], hairline_stroke());
}

/// Outlined check-in-circle used for the "complete" job state.
pub(crate) fn draw_check_circle(painter: &egui::Painter, rect: egui::Rect, color: Color32) {
    let c = rect.center();
    let radius = (rect.width().min(rect.height()) / 2.0) - 1.0;
    let stroke = Stroke::new(2.0_f32, color);
    painter.circle_stroke(c, radius, stroke);
    painter.add(egui::Shape::line(
        vec![
            egui::pos2(c.x - radius * 0.42, c.y + radius * 0.04),
            egui::pos2(c.x - radius * 0.08, c.y + radius * 0.38),
            egui::pos2(c.x + radius * 0.45, c.y - radius * 0.34),
        ],
        stroke,
    ));
}

/// macOS pop-up-button double-chevron (up + down carets stacked), ~11x16 at
/// 1.5 stroke, painted rather than relying on egui's default tiny downward
/// triangle or a hardcoded Unicode glyph (design v2 §E1 — feedback
/// "flechas muy pequeñas"). Always MUTED() regardless of hover/open state:
/// the spec wants a quiet, fixed indicator, not a focus ring.
pub(crate) fn draw_dual_chevron(painter: &egui::Painter, rect: egui::Rect) {
    let stroke = Stroke::new(1.5_f32, MUTED());
    let cx = rect.center().x;
    let half_w = rect.width() * 0.32;
    let top_y = rect.top() + rect.height() * 0.30;
    painter.add(egui::Shape::line(
        vec![
            egui::pos2(cx - half_w, top_y + 3.0),
            egui::pos2(cx, top_y),
            egui::pos2(cx + half_w, top_y + 3.0),
        ],
        stroke,
    ));
    let bottom_y = rect.bottom() - rect.height() * 0.30;
    painter.add(egui::Shape::line(
        vec![
            egui::pos2(cx - half_w, bottom_y - 3.0),
            egui::pos2(cx, bottom_y),
            egui::pos2(cx + half_w, bottom_y - 3.0),
        ],
        stroke,
    ));
}

/// Standard panel chrome: SURFACE_1() fill, hairline border, 16px radius (design
/// v3 §Radios, guideline 08: nod to macOS Tahoe's more generous, continuous
/// corners — the one Tahoe trait that is 100% flat-fill, no material).
/// All three columns' top-level panels use this.
pub(crate) fn panel_frame() -> egui::Frame {
    egui::Frame::new()
        .fill(SURFACE_1())
        .stroke(hairline_stroke())
        .corner_radius(egui::CornerRadius::same(16))
        .inner_margin(egui::Margin::same(SPACE_4 as i8))
}

/// Nested/recessed row inside a panel (volume cards, destination cards):
/// SURFACE_2(), no border, 12px radius (design v3 §Radios, was 10). Design v2
/// §B2: padding is a uniform 12 now (was 12/11 — an orphan vertical value
/// with no role in the 8pt grid).
pub(crate) fn nested_frame() -> egui::Frame {
    egui::Frame::new()
        .fill(SURFACE_2())
        .corner_radius(egui::CornerRadius::same(12))
        .inner_margin(egui::Margin::same(12))
}

pub(crate) fn panel_frame_header() -> egui::Frame {
    egui::Frame::new()
        .fill(SURFACE_1())
        .stroke(hairline_stroke())
        .inner_margin(egui::Margin::symmetric(SPACE_5 as i8, 0))
}
