//! The storey lift: a floating vertical Liquid Glass capsule stacked cleanly
//! below the left tool dock to step up/down floors or add one on top.
//! Page Up and Page Down do the same.

use bevy::prelude::*;
use bevy_egui::EguiContexts;
use bevy_egui::egui::{self, Color32, FontId, Stroke, pos2, vec2};
use bevy_egui::input::EguiWantsInput;

use super::LeftDockAnchor;
use super::chrome::{
    ACCENT_BRIGHT, CONTROL_RADIUS, DOCK_PADDING, MARGIN, MUTED, RAISED, RULE, TEXT, TOOL_SIZE,
    show_glass_area,
};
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
}

#[allow(clippy::too_many_arguments)]
pub(super) fn floor_lift(
    mut contexts: EguiContexts,
    mut levels: ResMut<Levels>,
    mut history: ResMut<History>,
    mut ids: ResMut<ObjectIds>,
    mut glass: ResMut<GlassSurfaces>,
    left_anchor: Res<LeftDockAnchor>,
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
    let screen = ctx.viewport_rect();
    let mut press = None;
    if !busy && !wants.wants_any_keyboard_input() {
        if keys.just_pressed(KeyCode::PageUp) {
            press = Some(Press::Up);
        } else if keys.just_pressed(KeyCode::PageDown) {
            press = Some(Press::Down);
        }
    }

    let above = levels.neighbour(true).map(|r| r.name.clone());
    let below = levels.neighbour(false).map(|r| r.name.clone());
    let current = levels.current().clone();
    let label = levels.label(current.id);
    let stack: Vec<(u64, f32)> = levels.stack().iter().map(|r| (r.id, r.elevation)).collect();
    let has_above = above.is_some();
    let mut show_above = levels.show_above;

    let height = 32.0 * 2.0 + 44.0 + 8.0 + 30.0 + 12.0;
    let preferred_y = left_anchor.0 + 10.0;
    let y = preferred_y.min((screen.bottom() - MARGIN - height).max(MARGIN));

    show_glass_area(
        ctx,
        &mut glass,
        "floor_lift",
        pos2(MARGIN, y),
        egui::Align2::LEFT_TOP,
        egui::Margin::same(DOCK_PADDING),
        GlassKind::Capsule,
        |ui| {
            ui.set_width(TOOL_SIZE);
            ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
            ui.vertical(|ui| {
                let up_hint = match &above {
                    Some(name) => format!("Up to {name}  (Page Up)"),
                    None => "Add a floor above  (Page Up)".to_owned(),
                };
                if lift_button(ui, true, has_above, !busy)
                    .on_hover_text(up_hint)
                    .on_disabled_hover_text(busy_hint)
                    .clicked()
                {
                    press = Some(Press::Up);
                }
                floor_label(
                    ui,
                    &label,
                    &current.name,
                    current.elevation,
                    &stack,
                    current.id,
                    show_above,
                );
                let down_hint = match &below {
                    Some(name) => format!("Down to {name}  (Page Down)"),
                    None => "This is the lowest floor".to_owned(),
                };
                if lift_button(ui, false, true, !busy && below.is_some())
                    .on_hover_text(down_hint.clone())
                    .on_disabled_hover_text(if busy {
                        busy_hint.to_owned()
                    } else {
                        down_hint
                    })
                    .clicked()
                {
                    press = Some(Press::Down);
                }
                let rect = ui.allocate_space(vec2(TOOL_SIZE, 8.0)).1;
                ui.painter().hline(
                    rect.x_range().shrink(7.0),
                    rect.center().y,
                    Stroke::new(1.0, RULE),
                );
                let (rect, response) =
                    ui.allocate_exact_size(vec2(TOOL_SIZE, 30.0), egui::Sense::click());
                let response = response.on_hover_text(if show_above {
                    "Floors above are shown. Click to hide them"
                } else {
                    "Floors above are hidden. Click to show them"
                });
                if response.hovered() {
                    ui.painter().rect_filled(rect, CONTROL_RADIUS, RAISED);
                }
                let (icon, color) = if show_above {
                    (Icon::Eye, ACCENT_BRIGHT)
                } else {
                    (Icon::EyeOff, MUTED)
                };
                icons::paint(
                    ui.painter(),
                    egui::Rect::from_center_size(rect.center(), vec2(17.0, 17.0)),
                    icon,
                    color,
                );
                if response.clicked() {
                    show_above = !show_above;
                }
            });
        },
    );

    if show_above != levels.show_above {
        levels.show_above = show_above;
    }
    match press {
        Some(Press::Up) if !busy => {
            if !levels.step(true) {
                let before = levels.clone();
                levels.add_above(ids.next().0);
                let after = levels.clone();
                history.record(Transaction::new(
                    "Add floor",
                    vec![Change::Levels { before, after }],
                ));
            }
        }
        Some(Press::Down) if !busy => {
            levels.step(false);
        }
        _ => {}
    }
    Ok(())
}

/// The up or down arrow; up shows a plus when it adds a floor.
fn lift_button(ui: &mut egui::Ui, up: bool, step: bool, enabled: bool) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(
        vec2(TOOL_SIZE, 32.0),
        if enabled {
            egui::Sense::click()
        } else {
            egui::Sense::hover()
        },
    );
    let painter = ui.painter();
    if enabled && response.hovered() {
        painter.rect_filled(rect, CONTROL_RADIUS, RAISED);
    }
    let color = if !enabled {
        MUTED.gamma_multiply(0.42)
    } else if response.hovered() {
        Color32::WHITE
    } else {
        TEXT
    };
    let icon = match (up, step) {
        (true, true) => Icon::ChevronUp,
        (true, false) => Icon::Plus,
        _ => Icon::ChevronDown,
    };
    icons::paint(
        painter,
        egui::Rect::from_center_size(rect.center(), vec2(18.0, 18.0)),
        icon,
        color,
    );
    if enabled {
        response
    } else {
        response.on_hover_cursor(egui::CursorIcon::NotAllowed)
    }
}

/// The storey name, and a slab line per storey with the active one lit in azure.
fn floor_label(
    ui: &mut egui::Ui,
    label: &str,
    name: &str,
    elevation: f32,
    stack: &[(u64, f32)],
    active: u64,
    show_above: bool,
) {
    let (rect, response) = ui.allocate_exact_size(vec2(TOOL_SIZE, 44.0), egui::Sense::hover());
    response.on_hover_text(format!("{name}  ·  floor at {elevation:+.2} m"));
    let painter = ui.painter();
    painter.text(
        pos2(rect.center().x, rect.top() + 15.0),
        egui::Align2::CENTER_CENTER,
        label,
        FontId::proportional(15.5),
        Color32::WHITE,
    );
    let shown: Vec<_> = stack.iter().rev().take(7).collect();
    let floor = stack
        .iter()
        .find(|(id, _)| *id == active)
        .map_or(0.0, |(_, e)| *e);
    let spacing = if shown.len() > 1 {
        (13.0 / (shown.len() - 1) as f32).min(4.0)
    } else {
        0.0
    };
    let top = rect.top() + 29.0;
    for (i, (id, e)) in shown.iter().enumerate() {
        let y = top + i as f32 * spacing;
        let (half, color) = if *id == active {
            (9.0, ACCENT_BRIGHT)
        } else if *e > floor + 1e-4 && !show_above {
            (5.0, MUTED.gamma_multiply(0.4))
        } else {
            (5.0, MUTED)
        };
        painter.hline(
            (rect.center().x - half)..=(rect.center().x + half),
            y,
            Stroke::new(2.0, color),
        );
    }
}
