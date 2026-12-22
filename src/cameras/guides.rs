//! Composition guides (rule of thirds, golden ratio, center, safe areas) and
//! letterbox/pillarbox frame geometry shared by viewport overlays and captures.

use bevy_egui::egui::{self, Color32, Pos2, Rect, Stroke, pos2, vec2};

/// Golden ratio conjugate `1 / phi = (sqrt(5) - 1) / 2`.
pub const GOLDEN_MINOR: f32 = 0.381_966;
/// Golden ratio major cut `1 - 1 / phi`? Note: `1 / phi ≈ 0.618034`, `1 - 1/phi ≈ 0.381966`.
pub const GOLDEN_MAJOR: f32 = 0.618_034;
/// Standard broadcast action-safe inset (90% of frame width and height).
pub const ACTION_SAFE_SCALE: f32 = 0.90;
/// Standard broadcast title-safe inset (80% of frame width and height).
pub const TITLE_SAFE_SCALE: f32 = 0.80;

/// Toggleable composition overlays drawn inside the active camera frame.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CompositionGuides {
    pub rule_of_thirds: bool,
    pub golden_ratio: bool,
    pub center: bool,
    pub safe_areas: bool,
}

impl CompositionGuides {
    pub fn any(self) -> bool {
        self.rule_of_thirds || self.golden_ratio || self.center || self.safe_areas
    }
}

/// Precomputed screen-space geometry for frame letterboxing and composition guides.
#[derive(Clone, Debug, PartialEq)]
pub struct GuideGeometry {
    /// Active image frame fitted inside the viewport with the requested aspect ratio.
    pub frame: Rect,
    /// Darkened letterbox or pillarbox strips outside `frame`.
    pub masks: Vec<Rect>,
    /// Rule-of-thirds line coordinates: `([x1, x2], [y1, y2])`.
    pub thirds: Option<([f32; 2], [f32; 2])>,
    /// Golden-ratio (phi grid) line coordinates: `([x1, x2], [y1, y2])`.
    pub golden: Option<([f32; 2], [f32; 2])>,
    /// Center point of the frame when center crosshair is enabled.
    pub center: Option<Pos2>,
    /// Broadcast action-safe rectangle (90% of frame).
    pub action_safe: Option<Rect>,
    /// Broadcast title-safe rectangle (80% of frame).
    pub title_safe: Option<Rect>,
}

/// Computes the centered frame rectangle inside `viewport` for an optional aspect ratio (`w / h`).
pub fn frame_rect(viewport: Rect, aspect_ratio: Option<f32>) -> Rect {
    let Some(ratio) = aspect_ratio.filter(|r| r.is_finite() && *r > 0.0) else {
        return viewport;
    };
    let w = viewport.width();
    let h = viewport.height();
    if w <= 0.0 || h <= 0.0 {
        return viewport;
    }
    let size = if w / h > ratio {
        vec2(h * ratio, h)
    } else {
        vec2(w, w / ratio)
    };
    Rect::from_center_size(viewport.center(), size)
}

/// Computes all guide rectangles and lines for a given `viewport`, `aspect_ratio`, and guide flags.
pub fn compute_guides(
    viewport: Rect,
    aspect_ratio: Option<f32>,
    guides: CompositionGuides,
) -> GuideGeometry {
    let frame = frame_rect(viewport, aspect_ratio);
    let mut masks = Vec::new();
    if aspect_ratio.is_some() {
        for r in [
            Rect::from_min_max(viewport.min, pos2(viewport.max.x, frame.min.y)),
            Rect::from_min_max(pos2(viewport.min.x, frame.max.y), viewport.max),
            Rect::from_min_max(
                pos2(viewport.min.x, frame.min.y),
                pos2(frame.min.x, frame.max.y),
            ),
            Rect::from_min_max(
                pos2(frame.max.x, frame.min.y),
                pos2(viewport.max.x, frame.max.y),
            ),
        ] {
            if r.width() > 0.5 && r.height() > 0.5 {
                masks.push(r);
            }
        }
    }

    let thirds = guides.rule_of_thirds.then(|| {
        let xs = [
            frame.min.x + frame.width() / 3.0,
            frame.min.x + frame.width() * (2.0 / 3.0),
        ];
        let ys = [
            frame.min.y + frame.height() / 3.0,
            frame.min.y + frame.height() * (2.0 / 3.0),
        ];
        (xs, ys)
    });

    let golden = guides.golden_ratio.then(|| {
        let xs = [
            frame.min.x + frame.width() * GOLDEN_MINOR,
            frame.min.x + frame.width() * GOLDEN_MAJOR,
        ];
        let ys = [
            frame.min.y + frame.height() * GOLDEN_MINOR,
            frame.min.y + frame.height() * GOLDEN_MAJOR,
        ];
        (xs, ys)
    });

    let center = guides.center.then(|| frame.center());

    let (action_safe, title_safe) = if guides.safe_areas {
        (
            Some(Rect::from_center_size(
                frame.center(),
                frame.size() * ACTION_SAFE_SCALE,
            )),
            Some(Rect::from_center_size(
                frame.center(),
                frame.size() * TITLE_SAFE_SCALE,
            )),
        )
    } else {
        (None, None)
    };

    GuideGeometry {
        frame,
        masks,
        thirds,
        golden,
        center,
        action_safe,
        title_safe,
    }
}

/// Paints the letterbox/pillarbox matte and enabled composition guides onto the viewport painter.
pub fn paint_composition_guides(painter: &egui::Painter, geom: &GuideGeometry, show_border: bool) {
    let shade = Color32::from_black_alpha(150);
    for mask in &geom.masks {
        painter.rect_filled(*mask, 0.0, shade);
    }
    if show_border || !geom.masks.is_empty() {
        painter.rect_stroke(
            geom.frame,
            0.0,
            Stroke::new(1.0, Color32::from_white_alpha(140)),
            egui::StrokeKind::Inside,
        );
    }

    if let Some((xs, ys)) = geom.thirds {
        let stroke = Stroke::new(1.0, Color32::from_white_alpha(75));
        for x in xs {
            painter.vline(x, geom.frame.y_range(), stroke);
        }
        for y in ys {
            painter.hline(geom.frame.x_range(), y, stroke);
        }
    }

    if let Some((xs, ys)) = geom.golden {
        let stroke = Stroke::new(1.0, Color32::from_rgba_unmultiplied(255, 214, 130, 95));
        for x in xs {
            painter.vline(x, geom.frame.y_range(), stroke);
        }
        for y in ys {
            painter.hline(geom.frame.x_range(), y, stroke);
        }
    }

    if let Some(c) = geom.center {
        let stroke = Stroke::new(1.0, Color32::from_white_alpha(135));
        let arm = 12.0;
        let gap = 4.0;
        painter.line_segment([pos2(c.x - arm, c.y), pos2(c.x - gap, c.y)], stroke);
        painter.line_segment([pos2(c.x + gap, c.y), pos2(c.x + arm, c.y)], stroke);
        painter.line_segment([pos2(c.x, c.y - arm), pos2(c.x, c.y - gap)], stroke);
        painter.line_segment([pos2(c.x, c.y + gap), pos2(c.x, c.y + arm)], stroke);
    }

    if let Some(action) = geom.action_safe {
        painter.rect_stroke(
            action,
            0.0,
            Stroke::new(1.0, Color32::from_white_alpha(70)),
            egui::StrokeKind::Inside,
        );
    }
    if let Some(title) = geom.title_safe {
        painter.rect_stroke(
            title,
            0.0,
            Stroke::new(1.0, Color32::from_white_alpha(52)),
            egui::StrokeKind::Inside,
        );
    }
}
