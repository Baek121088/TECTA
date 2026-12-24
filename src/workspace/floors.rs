//! The floors panel at the top left of the canvas: pick a floor, add one on
//! top, show or hide the floors above. Page Up and Page Down step through them.

use bevy::prelude::*;
use bevy_egui::EguiContexts;
use bevy_egui::egui::{self, Color32, FontId, Stroke, vec2};
use bevy_egui::input::EguiWantsInput;

use super::Canvas;
use super::chrome::{
    ACCENT_FILL, CONTROL_RADIUS, LABEL, MUTED, RAISED, RULE, TEXT, show_glass_area,
};
use super::docks::INSET;
use super::icons::{self, Icon};
use crate::gizmo::GizmoInteraction;
use crate::glass::{GlassKind, GlassSurfaces};
use crate::history::{Change, History, Transaction};
use crate::levels::Levels;
use crate::look::Capture;
use crate::scene::ObjectIds;
use crate::walls::{EdgeTool, WallDraw};

enum Press {
    Up,
    Down,
    Add,
    To(u64),
}

const BUTTON: f32 = 50.0;
/// Width of the whole panel.
pub(super) const WIDTH: f32 = BUTTON + 14.0;
const FLOOR: f32 = 34.0;

#[allow(clippy::too_many_arguments)]
pub(super) fn floor_lift(
    mut contexts: EguiContexts,
    mut levels: ResMut<Levels>,
    mut history: ResMut<History>,
    mut ids: ResMut<ObjectIds>,
    mut glass: ResMut<GlassSurfaces>,
    canvas: Res<Canvas>,
    keys: Res<ButtonInput<KeyCode>>,
    wants: Res<EguiWantsInput>,
    (draw, gizmo, edge, capture, mass): (
        Res<WallDraw>,
        Res<GizmoInteraction>,
        Res<EdgeTool>,
        Res<Capture>,
        Res<crate::mass::MassEdit>,
    ),
) -> Result {
    if capture.hiding() {
        return Ok(());
    }
    // Mid-gesture the drawing plane must not move under the cursor.
    let busy =
        draw.drawing() || gizmo.is_dragging() || gizmo.other_hover || edge.modal() || mass.busy();
    let busy_hint = if draw.drawing() {
        "Finish the wall being drawn first (Esc ends it)"
    } else {
        "Finish the current edit first"
    };
    let ctx = contexts.ctx_mut()?;
    let mut press = None;
    if !busy && !wants.wants_any_keyboard_input() {
        if keys.just_pressed(KeyCode::PageUp) {
            press = Some(Press::Up);
        } else if keys.just_pressed(KeyCode::PageDown) {
            press = Some(Press::Down);
        }
    }

    let above = levels.neighbour(true).is_some();
    // The highest floor first, as in the building.
    let floors: Vec<_> = levels
        .stack()
        .into_iter()
        .rev()
        .map(|r| (r.id, levels.label(r.id), r.name.clone(), r.elevation))
        .collect();
    let active = levels.active;
    let floor = levels.current().elevation;
    let mut show_above = levels.show_above;
    // The active floor stays in sight when there are more than fit.
    let seen = egui::Id::new("floors_seen");
    let moved = ctx.data_mut(|data| {
        let last = data.get_temp::<u64>(seen);
        data.insert_temp(seen, active);
        last != Some(active)
    });

    let room = (canvas.0.height() - 2.0 * INSET - 118.0).max(FLOOR);
    show_glass_area(
        ctx,
        &mut glass,
        "floor_lift",
        canvas.0.min + vec2(INSET, INSET),
        egui::Align2::LEFT_TOP,
        egui::Margin::symmetric(6, 7),
        GlassKind::Capsule,
        |ui| {
            ui.set_width(BUTTON);
            ui.spacing_mut().item_spacing = vec2(0.0, 2.0);
            let (rect, _) = ui.allocate_exact_size(vec2(BUTTON, 20.0), egui::Sense::hover());
            ui.painter().text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                "Floors",
                FontId::proportional(13.0),
                LABEL,
            );
            let hint = if above {
                "Add a floor on top"
            } else {
                "Add a floor on top  (Page Up)"
            };
            if button(
                ui,
                28.0,
                "Add floor",
                !busy,
                false,
                |painter, rect, color| {
                    paint_icon(painter, rect, Icon::Plus, 20.0, color);
                },
            )
            .on_hover_text(hint)
            .on_disabled_hover_text(busy_hint)
            .clicked()
            {
                press = Some(Press::Add);
            }
            egui::ScrollArea::vertical()
                .max_height(room)
                .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
                .show(ui, |ui| {
                    for (id, label, name, elevation) in &floors {
                        let on = *id == active;
                        let hidden = *elevation > floor + 1e-4 && !show_above;
                        let response =
                            button(ui, FLOOR, name, !busy, on, |painter, rect, color| {
                                painter.text(
                                    rect.center(),
                                    egui::Align2::CENTER_CENTER,
                                    label,
                                    FontId::proportional(15.0),
                                    if hidden {
                                        color.gamma_multiply(0.55)
                                    } else {
                                        color
                                    },
                                );
                            })
                            .on_hover_text(format!(
                                "{name}  ·  floor at {elevation:+.2} m  (Page Up / Page Down)"
                            ))
                            .on_disabled_hover_text(busy_hint);
                        if on && moved {
                            response.scroll_to_me(None);
                        }
                        if response.clicked() && !on {
                            press = Some(Press::To(*id));
                        }
                    }
                });
            let (rect, _) = ui.allocate_exact_size(vec2(BUTTON, 5.0), egui::Sense::hover());
            ui.painter()
                .hline(rect.x_range(), rect.center().y, Stroke::new(1.0, RULE));
            let (icon, hint) = if show_above {
                (Icon::Eye, "Floors above are shown. Click to hide them")
            } else {
                (Icon::EyeOff, "Floors above are hidden. Click to show them")
            };
            if button(
                ui,
                30.0,
                "Show floors above",
                true,
                false,
                |painter, rect, color| {
                    paint_icon(painter, rect, icon, 20.0, color);
                },
            )
            .on_hover_text(hint)
            .clicked()
            {
                show_above = !show_above;
            }
        },
    );

    if show_above != levels.show_above {
        levels.show_above = show_above;
    }
    match press {
        // Above the highest floor there is only a new one.
        Some(key @ (Press::Up | Press::Add)) if !busy => {
            if matches!(key, Press::Add) || !levels.step(true) {
                let before = levels.clone();
                levels.add_above(ids.next().0);
                let after = levels.clone();
                history.record(Transaction::new(
                    "Add floor",
                    vec![Change::Levels { before, after }],
                ));
            }
        }
        Some(Press::To(id)) if !busy => {
            levels.active = id;
            if let Some(row) = levels.rows.iter_mut().find(|r| r.id == id) {
                row.visible = true;
            }
        }
        Some(Press::Down) if !busy => {
            levels.step(false);
        }
        _ => {}
    }
    Ok(())
}

fn paint_icon(painter: &egui::Painter, rect: egui::Rect, icon: Icon, size: f32, color: Color32) {
    let place = egui::Rect::from_center_size(rect.center(), vec2(size, size));
    icons::paint(painter, place, icon, color);
}

fn button(
    ui: &mut egui::Ui,
    height: f32,
    name: &str,
    enabled: bool,
    on: bool,
    paint: impl FnOnce(&egui::Painter, egui::Rect, Color32),
) -> egui::Response {
    ui.add_enabled_ui(enabled, |ui| {
        let (rect, response) = ui.allocate_exact_size(vec2(BUTTON, height), egui::Sense::click());
        response.widget_info(|| {
            egui::WidgetInfo::selected(egui::WidgetType::Button, enabled, on, name)
        });
        let lit = response.hovered() || response.has_focus();
        if on {
            ui.painter().rect_filled(rect, CONTROL_RADIUS, ACCENT_FILL);
        } else if lit {
            ui.painter().rect_filled(rect, CONTROL_RADIUS, RAISED);
        }
        let color = if on || lit { TEXT } else { MUTED };
        paint(ui.painter(), rect, color);
        response
    })
    .inner
}
