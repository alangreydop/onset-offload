//! Visual tokens and chrome for the "Consola" design system: color
//! constants, the egui style, hairline/check painting primitives and the
//! shared panel frames. Pure look — no state, no layout logic.
//!
//! Rediseño 2026-12 (`docs/decisions/0004-ui-redesign.md`): la paleta y las
//! medidas vienen de la propuesta aprobada (`propuesta/` y su generador
//! `herramientas/dibujo.py`): un solo nivel de recuadros (tarjeta sobre
//! lienzo), barras de cabecera/pie en su propio tono, rellenos semánticos
//! que pasan 4,5:1 con texto blanco y escala tipográfica 13/15/18/22.

#![cfg_attr(test, allow(dead_code))]

use super::*;
#[cfg(not(test))]
use std::sync::atomic::{AtomicU8, Ordering};

pub(crate) const VISUAL_SYSTEM_ID: &str = "onset-offload-ui-redesign-2026-12";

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

// Tokens — paleta de la propuesta 2026-12 (`herramientas/dibujo.py`,
// variables CSS `.dark`/`.light`). Capas por RELLENO: lienzo (`BG_0`) →
// tarjeta (`SURFACE_1`) → control (`SURFACE_3`); las barras de cabecera,
// pie y el panel de la Jornada usan su propio tono (`BAR`). Un solo nivel
// de recuadros: las tarjetas van sobre el lienzo con hairline, sin marcos
// anidados. Kept as zero-arg functions (not consts) so the theme can change
// at runtime.
#[allow(non_snake_case)]
pub(crate) fn BG_0() -> Color32 {
    match current_theme() {
        Theme::Dark => Color32::from_rgb(0x14, 0x14, 0x16),
        Theme::Light => Color32::from_rgb(0xf3, 0xf3, 0xf5),
    }
}
#[allow(non_snake_case)]
pub(crate) fn SURFACE_1() -> Color32 {
    match current_theme() {
        Theme::Dark => Color32::from_rgb(0x1f, 0x1f, 0x22),
        Theme::Light => Color32::from_rgb(0xff, 0xff, 0xff),
    }
}
/// Tono hundido: filas y campos dentro de una tarjeta, y el fondo del
/// registro. En oscuro es apenas más negro que el lienzo; en claro, apenas
/// más gris.
#[allow(non_snake_case)]
pub(crate) fn SURFACE_2() -> Color32 {
    match current_theme() {
        Theme::Dark => Color32::from_rgb(0x13, 0x13, 0x14),
        Theme::Light => Color32::from_rgb(0xf5, 0xf5, 0xf7),
    }
}
/// Control en reposo (`.btn`/`.in`/`.seg` del dibujo): el botón secundario
/// y el campo de formulario nacen en este tono, no en el de la tarjeta.
#[allow(non_snake_case)]
pub(crate) fn SURFACE_3() -> Color32 {
    match current_theme() {
        Theme::Dark => Color32::from_rgb(0x2c, 0x2c, 0x30),
        Theme::Light => Color32::from_rgb(0xe9, 0xe9, 0xed),
    }
}
/// Hover de un control en reposo. El dibujo es estático y no da hover; se
/// toma el ctl aclarado/oscurecido un paso en cada tema (decisión D-5 del
/// ledger) porque egui necesita diferencia visible entre reposo y hover.
#[allow(non_snake_case)]
pub(crate) fn HOVER() -> Color32 {
    match current_theme() {
        Theme::Dark => Color32::from_rgb(0x38, 0x38, 0x3c),
        Theme::Light => Color32::from_rgb(0xde, 0xde, 0xe3),
    }
}
/// Barras: cabecera, pie y panel de la Jornada (`--barr`).
#[allow(non_snake_case)]
pub(crate) fn BAR() -> Color32 {
    match current_theme() {
        Theme::Dark => Color32::from_rgb(0x1a, 0x1a, 0x1c),
        Theme::Light => Color32::from_rgb(0xff, 0xff, 0xff),
    }
}
/// Riel de las barras de capacidad y del progreso dentro del botón
/// (`--track`).
#[allow(non_snake_case)]
pub(crate) fn TRACK() -> Color32 {
    match current_theme() {
        Theme::Dark => Color32::from_rgb(0x3a, 0x3a, 0x3e),
        Theme::Light => Color32::from_rgb(0xd9, 0xd9, 0xde),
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
        Theme::Dark => Color32::from_rgb(0xa1, 0xa1, 0xa8),
        Theme::Light => Color32::from_rgb(0x63, 0x63, 0x68),
    }
}
#[allow(non_snake_case)]
pub(crate) fn FAINT() -> Color32 {
    match current_theme() {
        Theme::Dark => Color32::from_rgb(0x63, 0x63, 0x66),
        Theme::Light => Color32::from_rgb(0x8e, 0x8e, 0x93), // quaternaryLabel
    }
}
// Semantic accents. El azul de relleno es el de la propuesta: texto blanco
// encima da 4,87 (oscuro) y 5,31 (claro); el azul viejo (#0a84ff/#007aff)
// daba 3,65/4,02 y se descarta. `ink()` sigue dando la variante legible
// para escribir AZUL sobre superficie (--accl del dibujo).
#[allow(non_snake_case)]
pub(crate) fn ACCENT() -> Color32 {
    match current_theme() {
        Theme::Dark => Color32::from_rgb(0x0a, 0x6f, 0xdb),
        Theme::Light => Color32::from_rgb(0x00, 0x68, 0xd6),
    }
}
/// White text on an accent-filled control — legible on both the dark and
/// light accent blue, so (unlike the others) this one never changes; kept
/// as a real const rather than a theme-matched function.
pub(crate) const ACCENT_INK: Color32 = Color32::from_rgb(0xff, 0xff, 0xff);
/// Verde de VERIFICADO para texto e icono sobre superficie (--okl).
#[allow(non_snake_case)]
pub(crate) fn OK() -> Color32 {
    match current_theme() {
        Theme::Dark => Color32::from_rgb(0x30, 0xd1, 0x58),
        Theme::Light => Color32::from_rgb(0x34, 0xc7, 0x59),
    }
}
/// Verde de RELLENO (botón de liberar, `.rel` del dibujo): oscuro y saturado
/// para que el texto blanco pase de 4,5:1 (5,39 oscuro / 6,13 claro). El
/// `OK()` bright no pasaría con blanco encima.
#[allow(non_snake_case)]
pub(crate) fn OK_FILL() -> Color32 {
    match current_theme() {
        Theme::Dark => Color32::from_rgb(0x1f, 0x7a, 0x3a),
        Theme::Light => Color32::from_rgb(0x1a, 0x70, 0x34),
    }
}
#[allow(non_snake_case)]
pub(crate) fn WARN() -> Color32 {
    match current_theme() {
        Theme::Dark => Color32::from_rgb(0xff, 0x9f, 0x0a),
        Theme::Light => Color32::from_rgb(0xff, 0x95, 0x00),
    }
}
/// Rojo de AVISO (texto/icono): el rojo queda para el fallo, nunca para la
/// acción principal («Reintentar» es azul).
#[allow(non_snake_case)]
pub(crate) fn FAIL() -> Color32 {
    match current_theme() {
        Theme::Dark => Color32::from_rgb(0xff, 0x45, 0x3a),
        Theme::Light => Color32::from_rgb(0xff, 0x3b, 0x30),
    }
}
/// Rojo de RELLENO (deshacer con hold): lo bastante oscuro para el texto
/// blanco en los dos temas (5,9 / 6,7). El `FAIL()` bright no pasaría.
#[allow(non_snake_case)]
#[cfg(test)]
pub(crate) fn FAIL_FILL() -> Color32 {
    match current_theme() {
        Theme::Dark => Color32::from_rgb(0xc0, 0x27, 0x1d),
        Theme::Light => Color32::from_rgb(0xb4, 0x1f, 0x16),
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
/// Hairline base alpha: rgba(255,255,255,.09) oscuro y rgba(0,0,0,.10) claro
/// (los valores del dibujo), no los .07/.09 anteriores.
pub(crate) const HAIRLINE_ALPHA: u8 = 23;

/// Role -> semantic color: fuente/primario are accent (activo/primario),
/// backup is ok (verificado). Matches the design's `roleColor` map exactly.
#[cfg(test)]
pub(crate) fn slot_accent(field: &str) -> Color32 {
    match field {
        "root2" => OK(),
        _ => ACCENT(),
    }
}

// ---- Espaciados y alturas — rejilla 4/8/12/16/24 de la propuesta 2026-12.
// Cada métrica de control del rediseño se traza a uno de estos valores,
// nunca un número propio.
pub(crate) const SPACE_1: f32 = 4.0;
pub(crate) const SPACE_2: f32 = 8.0;
pub(crate) const SPACE_3: f32 = 12.0;
pub(crate) const SPACE_4: f32 = 16.0;
pub(crate) const SPACE_5: f32 = 24.0;
/// Campo/select/fila segmentada (`.in`/`.seg` del dibujo): 32, no 28 — en un
/// carro de DIT el blanco manda y 32 sigue siendo múltiplo de 8.
pub(crate) const CONTROL_H: f32 = 32.0;
/// Botón secundario de acción (`.btn` del dibujo).
pub(crate) const BUTTON_H: f32 = 32.0;
/// Botón grande del pie (`.big`) y héroe de acción (`.hero`): 48.
pub(crate) const HERO_H: f32 = 48.0;

// ---- Escala tipográfica aprobada: 13 / 15 / 18 / 22 ----
// 13 = etiquetas, ayuda, botones y controles; 15 = cuerpo y botón grande;
// 18 = nombre de disco y héroe; 22 = titular de estado y cifra de tiempo.
// El peso es una cara real (`sf_text`), no `.strong()`.
pub(crate) const TYPE_SMALL: f32 = 13.0;
pub(crate) const TYPE_BODY: f32 = 15.0;
pub(crate) const TYPE_TITLE: f32 = 18.0;
pub(crate) const TYPE_HEADLINE: f32 = 22.0;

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

// ---- Radios aprobados: 12 en tarjetas, 8 en controles y 10 en el héroe de
// 48 (`.hero`/`.big` del dibujo). El único nivel de recuadros del rediseño
// usa `RADIUS_CARD`; los marcos anidados viejos desaparecen.
pub(crate) const RADIUS_CARD: u8 = 12;
pub(crate) const RADIUS_CONTROL: u8 = 8;
pub(crate) const RADIUS_HERO: u8 = 10;

pub(crate) fn configure_style(ctx: &egui::Context) {
    let _visual_system_id = VISUAL_SYSTEM_ID;
    let mut style = (*ctx.global_style()).clone();
    // The egui-native chrome our own overrides below don't touch (text
    // cursor, window shadow, scrollbar defaults) still needs to match —
    // Rediseño 2026-12: el lienzo es BG_0 y las tarjetas/flujos se pintan a
    // mano sobre él; egui solo aporta el control genérico.
    style.visuals = match current_theme() {
        Theme::Dark => egui::Visuals::dark(),
        Theme::Light => egui::Visuals::light(),
    };
    style.visuals.window_fill = BG_0();
    style.visuals.panel_fill = BG_0();
    style.visuals.extreme_bg_color = BG_0();
    // El enlace se escribe con la variante legible del azul, no con el
    // relleno: #0a6fdb sobre #141416 no llega a 4,5:1.
    style.visuals.hyperlink_color = ink(ACCENT());
    // El texto de pista (hint) de los campos lleva color propio y opaco: la
    // prueba de color exige alfa 255 en todo lo que pinta, y el hint por
    // defecto viene con alfa.
    style.visuals.weak_text_color = Some(TEXT_SOFT());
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
    // Botón/segmento en reposo = ctl, como el `.btn` del dibujo.
    style.visuals.widgets.inactive.bg_fill = SURFACE_3();
    style.visuals.widgets.inactive.weak_bg_fill = SURFACE_3();
    style.visuals.widgets.inactive.bg_stroke = hairline_stroke();
    style.visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, TEXT_SOFT());
    style.visuals.widgets.hovered.bg_fill = HOVER();
    style.visuals.widgets.hovered.weak_bg_fill = HOVER();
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
        visuals.corner_radius = egui::CornerRadius::same(RADIUS_CONTROL);
    }
    style.spacing.item_spacing = egui::vec2(SPACE_3, SPACE_3);
    style.spacing.button_padding = egui::vec2(SPACE_3, SPACE_2);
    style.spacing.interact_size = egui::vec2(36.0, CONTROL_H);
    style.spacing.window_margin = egui::Margin::same(0);
    // La escala vive aquí también para los widgets de egui (ComboBox,
    // TextEdit): cuerpo 13, botón 13, monoespaciada 13 (el registro ya no
    // se queda en 12: la escala aprobada no tiene ese peldaño).
    style.text_styles.insert(
        egui::TextStyle::Body,
        egui::FontId::new(TYPE_SMALL, egui::FontFamily::Proportional),
    );
    style.text_styles.insert(
        egui::TextStyle::Button,
        egui::FontId::new(TYPE_SMALL, egui::FontFamily::Proportional),
    );
    style.text_styles.insert(
        egui::TextStyle::Monospace,
        egui::FontId::new(TYPE_SMALL, egui::FontFamily::Monospace),
    );
    ctx.set_global_style(style);
}

/// Dark and light hairlines aren't a simple alpha swap on the same base —
/// the proposal gives light its own value (rgba(0,0,0,.10) ≈ alpha 26),
/// distinct from dark's rgba(255,255,255,.09) (`HAIRLINE_ALPHA` = 23) —
/// hence a full per-theme match instead of reusing `veil`.
pub(crate) fn hairline_color() -> Color32 {
    match current_theme() {
        Theme::Dark => Color32::from_rgba_unmultiplied(255, 255, 255, HAIRLINE_ALPHA),
        Theme::Light => Color32::from_rgba_unmultiplied(0, 0, 0, 26),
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

/// Campo/formulario hundido dentro de una tarjeta: ctl, radio 8, sin borde
/// (`.in` del dibujo).
pub(crate) fn nested_frame() -> egui::Frame {
    egui::Frame::new()
        .fill(SURFACE_3())
        .corner_radius(egui::CornerRadius::same(RADIUS_CONTROL))
        .inner_margin(egui::Margin::same(12))
}

/// Cabecera y pie: barra propia (BAR), sin borde, margen horizontal 24. El
/// hairline de la junta lo pinta quien usa el marco.
pub(crate) fn panel_frame_header() -> egui::Frame {
    egui::Frame::new()
        .fill(BAR())
        .inner_margin(egui::Margin::symmetric(SPACE_5 as i8, 0))
}
