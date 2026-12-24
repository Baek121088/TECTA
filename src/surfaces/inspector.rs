//! Section drawings share the same left-to-right span and baseline.
use super::{Shape, egui};
use egui::{Color32, Stroke, vec2};
pub(super) fn heading(ui: &mut egui::Ui, text: &str) {
    ui.add_space(8.);
    ui.label(egui::RichText::new(text).size(14.0).strong());
    ui.add_space(3.);
}

pub(super) fn profiles(ui: &mut egui::Ui, options: &[Shape], current: &mut Shape) {
    let cols = if options.len() == 4 && ui.available_width() > 310. {
        4
    } else if options.len() == 4 {
        2
    } else {
        3
    };
    let width =
        (ui.available_width() - (cols - 1) as f32 * ui.spacing().item_spacing.x) / cols as f32;
    for row in options.chunks(cols) {
        ui.horizontal(|ui| {
            for &kind in row {
                let selected = *current == kind;
                let (rect, response) =
                    ui.allocate_exact_size(vec2(width, 51.), egui::Sense::click());
                if response.clicked() {
                    *current = kind;
                }
                response.widget_info(|| {
                    egui::WidgetInfo::selected(
                        egui::WidgetType::Button,
                        true,
                        selected,
                        kind.label(),
                    )
                });
                let visuals = ui.style().interact_selectable(&response, selected);
                let painter = ui.painter();
                let r = visuals.corner_radius;
                painter.rect_filled(rect, r, visuals.bg_fill);
                if selected || response.has_focus() {
                    painter.rect_stroke(
                        rect,
                        r,
                        ui.visuals().selection.stroke,
                        egui::StrokeKind::Inside,
                    );
                } else {
                    painter.rect_stroke(
                        rect,
                        r,
                        Stroke::new(1.0, Color32::from_rgba_unmultiplied(255, 255, 255, 24)),
                        egui::StrokeKind::Inside,
                    );
                }
                let c = rect.center();
                let color = if selected {
                    ui.visuals().selection.stroke.color
                } else {
                    visuals.fg_stroke.color
                };
                let path: &[(f32, f32)] = match kind {
                    Shape::Flat => &[(-22., 0.), (22., 0.)],
                    Shape::Barrel => &[
                        (-22., 6.),
                        (-20., 1.),
                        (-15., -3.),
                        (-8., -6.),
                        (0., -7.),
                        (8., -6.),
                        (15., -3.),
                        (20., 1.),
                        (22., 6.),
                    ],
                    Shape::Tray => &[
                        (-22., 6.),
                        (-16., 6.),
                        (-12., -4.),
                        (12., -4.),
                        (16., 6.),
                        (22., 6.),
                    ],
                    Shape::Hip => &[(-22., 6.), (-10., -6.), (10., -6.), (22., 6.)],
                    Shape::Mansard => &[(-22., 6.), (-17., -4.), (0., -8.), (17., -4.), (22., 6.)],
                    Shape::Shed => &[(-22., 6.), (22., -7.)],
                    Shape::Dome => &[
                        (-22., 6.),
                        (-20.3, 0.3),
                        (-15.6, -4.6),
                        (-8.4, -7.9),
                        (0., -9.),
                        (8.4, -7.9),
                        (15.6, -4.6),
                        (20.3, 0.3),
                        (22., 6.),
                    ],
                    Shape::Spire => &[(-22., 6.), (0., -15.), (22., 6.)],
                    _ => &[(-22., 6.), (0., -7.), (22., 6.)],
                };
                let pos = |x, y| c + vec2(x, y - 10.);
                painter.add(egui::Shape::line(
                    path.iter().map(|&(x, y)| pos(x, y)).collect(),
                    Stroke::new(1.6, color),
                ));
                if kind == Shape::Auto {
                    painter.line_segment([pos(0., -7.), pos(0., 6.)], Stroke::new(1., color));
                }
                for &(x, y) in [path[0], path[path.len() - 1]].iter() {
                    painter.line_segment([pos(x, y), pos(x, 10.)], Stroke::new(1., color));
                }
                painter.text(
                    c + vec2(0., 12.),
                    egui::Align2::CENTER_CENTER,
                    kind.label(),
                    egui::FontId::proportional(12.),
                    color,
                );
            }
        });
    }
}
