//! Cross-platform product iconography.
//!
//! The UI renders a curated local subset of the official Bootstrap Icons SVG
//! library instead of approximating symbols with ad-hoc painter geometry.
//! Assets are embedded in the executable, rasterized at the exact display
//! size and tinted by egui. No icon download occurs at runtime.

use super::*;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum AppIcon {
    MediaCard,
    StorageDrive,
    Ingest,
    PrimaryCopy,
    SafetyCopy,
    Verify,
    Manifest,
    Report,
    Lock,
    Warning,
    Disconnected,
    Folder,
    List,
    Terminal,
    Sliders,
    Calendar,
    Plus,
}

fn svg_asset(icon: AppIcon) -> (&'static str, &'static [u8]) {
    match icon {
        AppIcon::MediaCard => (
            "bytes://onset-icons/bootstrap/sd-card.svg",
            include_bytes!("../../assets/icons/bootstrap/sd-card.svg"),
        ),
        AppIcon::StorageDrive => (
            "bytes://onset-icons/bootstrap/device-ssd.svg",
            include_bytes!("../../assets/icons/bootstrap/device-ssd.svg"),
        ),
        AppIcon::Ingest => (
            "bytes://onset-icons/bootstrap/copy.svg",
            include_bytes!("../../assets/icons/bootstrap/copy.svg"),
        ),
        AppIcon::PrimaryCopy => (
            "bytes://onset-icons/bootstrap/copy.svg",
            include_bytes!("../../assets/icons/bootstrap/copy.svg"),
        ),
        AppIcon::SafetyCopy => (
            "bytes://onset-icons/bootstrap/database-check.svg",
            include_bytes!("../../assets/icons/bootstrap/database-check.svg"),
        ),
        AppIcon::Verify => (
            "bytes://onset-icons/bootstrap/check-circle.svg",
            include_bytes!("../../assets/icons/bootstrap/check-circle.svg"),
        ),
        AppIcon::Manifest => (
            "bytes://onset-icons/bootstrap/files.svg",
            include_bytes!("../../assets/icons/bootstrap/files.svg"),
        ),
        AppIcon::Report => (
            "bytes://onset-icons/bootstrap/file-earmark-text.svg",
            include_bytes!("../../assets/icons/bootstrap/file-earmark-text.svg"),
        ),
        AppIcon::Lock => (
            "bytes://onset-icons/bootstrap/lock.svg",
            include_bytes!("../../assets/icons/bootstrap/lock.svg"),
        ),
        AppIcon::Warning => (
            "bytes://onset-icons/bootstrap/exclamation-triangle.svg",
            include_bytes!("../../assets/icons/bootstrap/exclamation-triangle.svg"),
        ),
        AppIcon::Disconnected => (
            "bytes://onset-icons/bootstrap/arrow-clockwise.svg",
            include_bytes!("../../assets/icons/bootstrap/arrow-clockwise.svg"),
        ),
        AppIcon::Folder => (
            "bytes://onset-icons/bootstrap/folder.svg",
            include_bytes!("../../assets/icons/bootstrap/folder.svg"),
        ),
        AppIcon::List => (
            "bytes://onset-icons/bootstrap/list-ul.svg",
            include_bytes!("../../assets/icons/bootstrap/list-ul.svg"),
        ),
        AppIcon::Terminal => (
            "bytes://onset-icons/bootstrap/terminal.svg",
            include_bytes!("../../assets/icons/bootstrap/terminal.svg"),
        ),
        AppIcon::Sliders => (
            "bytes://onset-icons/bootstrap/sliders.svg",
            include_bytes!("../../assets/icons/bootstrap/sliders.svg"),
        ),
        AppIcon::Calendar => (
            "bytes://onset-icons/bootstrap/calendar.svg",
            include_bytes!("../../assets/icons/bootstrap/calendar.svg"),
        ),
        AppIcon::Plus => (
            "bytes://onset-icons/bootstrap/plus-circle.svg",
            include_bytes!("../../assets/icons/bootstrap/plus-circle.svg"),
        ),
    }
}

/// Paint an embedded SVG at the exact target pixel size. The white source
/// fill is multiplied by `color`, preserving all semantic state tints.
pub(crate) fn draw_app_icon(
    painter: &egui::Painter,
    rect: egui::Rect,
    icon: AppIcon,
    color: Color32,
) {
    let (uri, bytes) = svg_asset(icon);
    let ctx = painter.ctx();
    ctx.include_bytes(uri, bytes);
    let pixels = (rect.size() * ctx.pixels_per_point()).round();
    let size_hint = egui::load::SizeHint::Size {
        width: pixels.x.max(1.0) as u32,
        height: pixels.y.max(1.0) as u32,
        maintain_aspect_ratio: true,
    };
    match ctx.try_load_texture(uri, egui::TextureOptions::LINEAR, size_hint) {
        Ok(egui::load::TexturePoll::Ready { texture }) => {
            painter.image(
                texture.id,
                rect,
                egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)),
                color,
            );
        }
        Ok(egui::load::TexturePoll::Pending { .. }) => ctx.request_repaint(),
        // Headless layout tests intentionally construct a bare egui context
        // without image loaders. Runtime installs the SVG loader once in
        // `run_app`; keeping this branch quiet lets those tests exercise the
        // complete layout without inventing a second painter fallback.
        Err(_) => {}
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum PhysicalMediaState {
    Ready,
    Warning,
    Disconnected,
}

/// The silhouette is the thumbnail. Ready media remains visually neutral;
/// only actionable exceptions receive a compact, shape-distinct badge.
pub(crate) fn draw_media_thumbnail(
    painter: &egui::Painter,
    rect: egui::Rect,
    icon: AppIcon,
    color: Color32,
    state: PhysicalMediaState,
) {
    let media_rect = rect.shrink(rect.width() * 0.20);
    draw_app_icon(painter, media_rect, icon, color);
    let (badge_icon, badge_color) = match state {
        PhysicalMediaState::Ready => return,
        PhysicalMediaState::Warning => (AppIcon::Warning, WARN()),
        PhysicalMediaState::Disconnected => (AppIcon::Disconnected, FAIL()),
    };

    let badge_side = (rect.width() * 0.30).clamp(14.0, 20.0);
    let badge = egui::Rect::from_center_size(
        egui::pos2(
            media_rect.right() + 1.0,
            media_rect.top() + badge_side * 0.62,
        ),
        egui::vec2(badge_side, badge_side),
    );
    painter.rect_filled(
        badge,
        egui::CornerRadius::same((badge.width() * 0.22).round() as u8),
        SURFACE_1(),
    );
    draw_app_icon(painter, badge.shrink(3.0), badge_icon, badge_color);
}

pub(crate) fn role_media_icon(role: crate::gui_model::DiskRole) -> AppIcon {
    match role {
        crate::gui_model::DiskRole::Source => AppIcon::MediaCard,
        crate::gui_model::DiskRole::Primary => AppIcon::StorageDrive,
        crate::gui_model::DiskRole::Backup => AppIcon::StorageDrive,
    }
}

pub(crate) fn draw_role_media_thumbnail(
    painter: &egui::Painter,
    rect: egui::Rect,
    role: crate::gui_model::DiskRole,
    color: Color32,
    state: PhysicalMediaState,
) {
    draw_media_thumbnail(painter, rect, role_media_icon(role), color, state);
}

pub(crate) fn app_icon(ui: &mut egui::Ui, icon: AppIcon, size: f32, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(size, size), egui::Sense::hover());
    draw_app_icon(ui.painter(), rect, icon, color);
}

pub(crate) fn draw_panel_icon(painter: &egui::Painter, rect: egui::Rect, name: &str) {
    let icon = match name {
        "drive" => AppIcon::StorageDrive,
        "list" => AppIcon::List,
        "terminal" => AppIcon::Terminal,
        "sliders" => AppIcon::Sliders,
        "calendar" => AppIcon::Calendar,
        "folder" => AppIcon::Folder,
        _ => return,
    };
    draw_app_icon(painter, rect, icon, MUTED());
}

pub(crate) fn panel_icon(ui: &mut egui::Ui, name: &str) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(14.0, 14.0), egui::Sense::hover());
    draw_panel_icon(ui.painter(), rect, name);
    ui.add_space(6.0);
}

/// Brand mark from the 2026-07-07 identity. This remains original
/// Onset artwork rather than third-party product iconography.
pub(crate) fn draw_brand_symbol(
    painter: &egui::Painter,
    rect: egui::Rect,
    color: Color32,
    with_check: bool,
) {
    let scale = rect.width() / 120.0;
    let to_pos = |x: f32, y: f32| rect.min + egui::vec2(x * scale, y * scale);
    let stroke = |w: f32| Stroke::new(w * scale, color);
    painter.circle_stroke(to_pos(40.0, 50.0), 29.0 * scale, stroke(11.0));
    if with_check {
        painter.add(egui::Shape::line(
            vec![to_pos(27.0, 50.0), to_pos(36.0, 59.0), to_pos(53.0, 38.0)],
            stroke(10.0),
        ));
    }
    painter.add(egui::Shape::line(
        vec![to_pos(80.0, 30.0), to_pos(106.0, 50.0), to_pos(80.0, 70.0)],
        stroke(12.0),
    ));
}

pub(crate) fn brand_symbol_rect(ui: &mut egui::Ui, height: f32) -> egui::Rect {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(height * 1.2, height), egui::Sense::hover());
    rect
}
