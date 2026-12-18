//! Controls that move: hold-to-confirm, progress painted inside a button, and
//! the short glides of the switch and the segmented control. Movement explains
//! a change of state; it never decides one.

use super::*;

/// How long a hold-to-confirm button must be held.
pub(crate) const HOLD_SECONDS: f32 = 1.2;
/// Longest step one frame may add to a hold. A stalled frame (a slow disk, a
/// native dialog) must not count as time the operator spent holding.
const HOLD_MAX_STEP: f32 = 0.1;
/// Switches, segments and the ingest button's change of shape.
pub(crate) const GLIDE_SECONDS: f32 = 0.16;
/// How long the ingest button stays green after a verified copy.
pub(crate) const VERIFIED_SECONDS: f32 = 2.0;

#[derive(Clone, Copy, Default)]
pub(crate) struct Hold {
    held: f32,
    /// Waiting for a release: the hold already fired, or the press began
    /// before the button was on screen.
    spent: bool,
    last_frame: Option<u64>,
}

impl Hold {
    /// One frame of the button. True exactly once per full, uninterrupted hold.
    pub(crate) fn advance(&mut self, pressed: bool, dt: f32, frame: u64) -> bool {
        let last = self.last_frame.replace(frame);
        if last == Some(frame) {
            // A second layout pass of the same frame is not more time.
            return false;
        }
        let was_on_screen = last.is_some_and(|last| last + 1 == frame);
        if !was_on_screen {
            self.held = 0.0;
            self.spent = pressed;
            return false;
        }
        if !pressed {
            self.held = 0.0;
            self.spent = false;
            return false;
        }
        if self.spent {
            return false;
        }
        self.held += dt.clamp(0.0, HOLD_MAX_STEP);
        if self.held < HOLD_SECONDS {
            return false;
        }
        self.held = 0.0;
        self.spent = true;
        true
    }

    fn fraction(&self) -> f32 {
        unit(self.held / HOLD_SECONDS)
    }
}

/// A fraction that is safe to paint: finite and between 0 and 1.
pub(crate) fn unit(value: f32) -> f32 {
    if value.is_finite() {
        value.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

/// Colors of a control that fills from left to right. The label is drawn once
/// per side, so it stays readable on both.
pub(crate) struct FillColors {
    pub base: Color32,
    pub fill: Color32,
    pub text: Color32,
    pub text_on_fill: Color32,
}

pub(crate) fn paint_fill(
    ui: &egui::Ui,
    rect: egui::Rect,
    radius: u8,
    fraction: f32,
    label: &str,
    font: egui::FontId,
    colors: &FillColors,
) {
    let radius = egui::CornerRadius::same(radius);
    let split = rect.left() + rect.width() * unit(fraction);
    let left = egui::Rect::from_min_max(rect.min, egui::pos2(split, rect.bottom()));
    let right = egui::Rect::from_min_max(egui::pos2(split, rect.top()), rect.max);
    ui.painter().rect_filled(rect, radius, colors.base);
    for (side, color) in [(left, None), (right, Some(colors.text))] {
        if side.width() <= 0.0 {
            continue;
        }
        let painter = ui.painter().with_clip_rect(side.intersect(ui.clip_rect()));
        if color.is_none() {
            painter.rect_filled(rect, radius, colors.fill);
        }
        painter.text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            label,
            font.clone(),
            color.unwrap_or(colors.text_on_fill),
        );
    }
}

/// A button that acts only after being held for `HOLD_SECONDS`, with the
/// pointer or with Space/Enter while it has the focus. Letting go or leaving
/// the button starts over. A screen reader's "press" acts directly: it has no
/// way to hold, and it is never an accidental click.
pub(crate) fn hold_button(
    ui: &mut egui::Ui,
    id: impl std::hash::Hash,
    label: &str,
    accent: Color32,
    ink: Color32,
    min_width: f32,
) -> bool {
    // El hold es un control de seguridad: tamaño y peso fijos (48px, 15/600),
    // como el héroe — no hay variante pequeña que se pueda colar.
    let font = egui::FontId::new(TYPE_BODY, weight_family(WEIGHT_SEMIBOLD));
    let height = HERO_H;
    let text_width = ui
        .painter()
        .layout_no_wrap(label.to_string(), font.clone(), ink)
        .size()
        .x;
    let size = egui::vec2((text_width + 28.0).max(min_width), height);
    let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
    let id = ui.id().with(id);
    // Not `Sense::click`: egui drops a press as "too long for a click" after
    // 0.8 s, before the hold is complete.
    let response = ui
        .interact(rect, id, egui::Sense::click_and_drag())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, label));

    let (dt, focused, key_down, assistive) = ui.input(|i| {
        (
            i.unstable_dt,
            i.focused,
            i.key_down(egui::Key::Space) || i.key_down(egui::Key::Enter),
            i.has_accesskit_action_request(id, egui::accesskit::Action::Click),
        )
    });
    let by_pointer = response.is_pointer_button_down_on() && response.contains_pointer();
    let by_key = response.has_focus() && key_down;
    let pressed = focused && (by_pointer || by_key);
    let frame = ui.ctx().cumulative_frame_nr();
    let mut hold: Hold = ui.data(|d| d.get_temp(id)).unwrap_or_default();
    let fired = hold.advance(pressed, dt, frame) || assistive;
    ui.data_mut(|d| d.insert_temp(id, hold));
    if pressed {
        ui.ctx().request_repaint();
    }

    let strength = if response.hovered() { 0.42 } else { 0.32 };
    paint_fill(
        ui,
        rect,
        8,
        hold.fraction(),
        label,
        font,
        &FillColors {
            base: SURFACE_3().lerp_to_gamma(accent, strength),
            fill: accent,
            text: TEXT(),
            text_on_fill: ink,
        },
    );
    if response.has_focus() {
        ui.painter().rect_stroke(
            rect.expand(2.0),
            egui::CornerRadius::same(10),
            Stroke::new(2.0_f32, ACCENT()),
            egui::StrokeKind::Outside,
        );
    }
    fired
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fires(frames: usize, dt: f32) -> usize {
        let mut hold = Hold::default();
        hold.advance(false, dt, 1);
        (0..frames)
            .filter(|n| hold.advance(true, dt, 2 + *n as u64))
            .count()
    }

    #[test]
    fn a_hold_fires_once_and_only_when_complete() {
        assert_eq!(fires(60, 0.016), 0, "under a second");
        assert_eq!(fires(400, 0.016), 1, "one press, one action");
    }

    #[test]
    fn a_stalled_frame_is_not_time_held() {
        assert_eq!(fires(1, 30.0), 0);
        assert_eq!(fires(5, 30.0), 0);
    }

    #[test]
    fn a_second_pass_of_the_same_frame_does_not_count_twice() {
        let mut hold = Hold::default();
        hold.advance(false, 0.1, 1);
        let mut fired_at = None;
        for frame in 2..40 {
            for _pass in 0..2 {
                if hold.advance(true, 0.1, frame) {
                    fired_at = Some(frame);
                }
            }
        }
        let frames_needed = (HOLD_SECONDS / 0.1).round() as u64;
        let at = fired_at.expect("a second pass broke the hold");
        assert!(at.abs_diff(1 + frames_needed) <= 1, "fired at {at}");
    }

    #[test]
    fn letting_go_starts_over() {
        let mut hold = Hold::default();
        hold.advance(false, 0.1, 1);
        for frame in 2..12 {
            assert!(!hold.advance(true, 0.1, frame));
        }
        assert!(!hold.advance(false, 0.1, 12));
        for frame in 13..23 {
            assert!(!hold.advance(true, 0.1, frame), "old time was kept");
        }
    }

    #[test]
    fn a_button_that_went_away_forgets_the_hold() {
        let mut hold = Hold::default();
        hold.advance(false, 0.1, 1);
        for frame in 2..12 {
            assert!(!hold.advance(true, 0.1, frame));
        }
        for frame in 50..90 {
            assert!(!hold.advance(true, 0.1, frame), "acted without a new press");
        }
    }

    #[test]
    fn painted_fractions_are_always_finite() {
        assert_eq!(unit(f32::NAN), 0.0);
        assert_eq!(unit(f32::INFINITY), 0.0);
        assert_eq!(unit(1.7), 1.0);
        assert_eq!(unit(-1.0), 0.0);
    }
}
