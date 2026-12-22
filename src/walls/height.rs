//! The height handle over a selected wall: drag it, or click it to type a
//! height and to choose what follows: the selected walls, every wall joined
//! to them, or the whole storey with everything above it.
use std::collections::HashSet;

use bevy::prelude::*;
use bevy::window::PrimaryWindow;
use bevy_egui::{EguiContexts, egui};

use super::{EditorTool, Wall, WallEdit, geometry::CONNECT_TOLERANCE, plan_to_world};
use crate::{
    camera::{SafeViewport, ViewportCamera},
    glass::GlassSurfaces,
    history::{History, Transaction},
    levels::{Levels, ResizeFloor},
    scene::ObjectId,
    selection::Selected,
    snapping::{self, Snapping},
    workspace::chrome,
};

const MIN_HEIGHT: f32 = 0.05;

/// What a height edit applies to.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Reach {
    #[default]
    Selected,
    Joined,
    Storey,
}

#[derive(Default)]
pub(super) struct State {
    reach: Reach,
    /// The card with the number and the reach is open.
    open: bool,
    drag: Option<Drag>,
    /// A storey height to apply once the preview has been taken back.
    storey: Option<ResizeFloor>,
}

struct Drag {
    /// Pointer height at the start; `None` for a drag of the number field.
    y: Option<f32>,
    start: f32,
    pixels_per_metre: f32,
    /// What the walls end up as, and the storey if that is what changes.
    height: f32,
    level: u64,
}

/// Walls at the same storey reached from `seeds` through shared ends and
/// T joints.
pub(crate) fn joined(walls: &[(ObjectId, Wall)], seeds: &[ObjectId]) -> HashSet<ObjectId> {
    let touches = |a: &Wall, b: &Wall| {
        let on = |p: Vec2, w: &Wall| {
            p.distance(w.start) <= CONNECT_TOLERANCE
                || p.distance(w.end) <= CONNECT_TOLERANCE
                || w.locate(p).is_some()
        };
        a.level == b.level && (on(a.start, b) || on(a.end, b) || on(b.start, a) || on(b.end, a))
    };
    let mut found: HashSet<ObjectId> = seeds.iter().copied().collect();
    let mut queue: Vec<Wall> = walls
        .iter()
        .filter(|(id, _)| found.contains(id))
        .map(|(_, w)| *w)
        .collect();
    while let Some(from) = queue.pop() {
        for (id, wall) in walls {
            if !found.contains(id) && touches(&from, wall) {
                found.insert(*id);
                queue.push(*wall);
            }
        }
    }
    found
}

/// The walls of a height edit as they become. The tops of walls that start
/// level with the grabbed one end level with it; `height` is measured on the
/// grabbed wall.
fn raised(
    walls: &[(ObjectId, Wall)],
    selected: &[ObjectId],
    grabbed: &Wall,
    reach: Reach,
    height: f32,
) -> Vec<(ObjectId, Wall)> {
    let joined = match reach {
        Reach::Joined => joined(walls, selected),
        _ => selected.iter().copied().collect(),
    };
    let top = grabbed.elevation + grabbed.height;
    walls
        .iter()
        .filter(|(id, w)| match reach {
            Reach::Storey => {
                w.level == grabbed.level && (w.elevation + w.height - top).abs() < 1e-3
            }
            _ => joined.contains(id),
        })
        .map(|(id, w)| {
            let mut w = *w;
            w.height = if reach == Reach::Selected {
                height
            } else {
                grabbed.elevation + height - w.elevation
            }
            .max(MIN_HEIGHT);
            (*id, w)
        })
        .collect()
}

#[allow(clippy::too_many_arguments)]
pub(super) fn overlay(
    mut contexts: EguiContexts,
    (camera, window, safe, capture): (
        Single<(&Camera, &GlobalTransform), With<ViewportCamera>>,
        Single<&Window, With<PrimaryWindow>>,
        Res<SafeViewport>,
        Res<crate::look::Capture>,
    ),
    mut glass: ResMut<GlassSurfaces>,
    levels: Res<Levels>,
    snap: Res<Snapping>,
    tool: Res<EditorTool>,
    mut history: ResMut<History>,
    mut edit: ResMut<WallEdit>,
    mut floors: MessageWriter<ResizeFloor>,
    mut state: Local<State>,
    objects: Query<(&ObjectId, &Wall, &InheritedVisibility, Option<&Selected>)>,
) -> Result {
    // The preview of a storey's walls is put back before the storey itself
    // changes, so both go the same way through undo.
    if !edit.is_open()
        && let Some(request) = state.storey.take()
    {
        floors.write(request);
    }
    if capture.hiding() || (*tool != EditorTool::Select && state.drag.is_none()) {
        return Ok(());
    }
    let ctx = contexts.ctx_mut()?;
    let grabbed = objects
        .iter()
        .filter_map(|(id, w, visible, s)| visible.get().then_some((s?.0, *id, *w)))
        .max_by_key(|(order, ..)| *order)
        .map(|(_, id, w)| (id, w));
    let (escape, down, pointer, ctrl) = ctx.input(|i| {
        (
            i.key_pressed(egui::Key::Escape),
            i.pointer.primary_down(),
            i.pointer.interact_pos(),
            i.modifiers.ctrl,
        )
    });
    let Some((id, wall)) = grabbed else {
        state.open = false;
        if state.drag.take().is_some() {
            edit.cancel();
        }
        return Ok(());
    };
    // Something else, such as an end handle or the inspector, is editing.
    if state.drag.is_none() && (edit.is_open() || state.storey.is_some()) {
        return Ok(());
    }
    let start = edit.start_of(id).unwrap_or(wall);
    let mut finish = false;
    let mut target = None;
    if let Some(drag) = &mut state.drag {
        if escape || !window.focused {
            state.drag = None;
            edit.cancel();
            return Ok(());
        }
        if let Some(from) = drag.y {
            if let Some(p) = pointer {
                let raw = drag.start + (from - p.y) / drag.pixels_per_metre;
                let step = snap.translate_step().filter(|_| !ctrl);
                target = Some(step.map_or(raw, |step| snapping::snap(raw, step)));
            }
            finish = !down;
        }
    }

    // The handle: a dimension line up the middle of the wall.
    let Some(viewport) = safe.0 else {
        return Ok(());
    };
    let ppp = ctx.pixels_per_point();
    let (camera, view) = *camera;
    let middle = wall.point_at(0.5);
    let project = |y: f32| {
        let p = camera
            .world_to_viewport(view, plan_to_world(middle, y))
            .ok()?
            * window.scale_factor()
            / ppp;
        Some(egui::pos2(p.x, p.y))
    };
    let top = wall.elevation + wall.height;
    if viewport.width() > 200.
        && viewport.height() > 90.
        && let Some(anchor) = project(top)
    {
        let half = egui::vec2(66., 18.);
        let at = viewport.shrink2(half).clamp(anchor - egui::vec2(0., 34.));
        let ink = egui::Color32::from_white_alpha(200);
        let painter = ctx
            .layer_painter(egui::LayerId::new(
                egui::Order::Background,
                egui::Id::new("wall height line"),
            ))
            .with_clip_rect(viewport);
        if let Some(base) = project(wall.elevation) {
            painter.line_segment([base, anchor], (1.5, ink));
            for p in [base, anchor] {
                painter.line_segment([p - egui::vec2(6., 0.), p + egui::vec2(6., 0.)], (1.5, ink));
            }
        }
        let response = chrome::handle_badge(
            ctx,
            &mut glass,
            "wall height",
            at,
            &format!("↕  {:.2} m", wall.height),
            egui::CursorIcon::ResizeVertical,
            "Wall height · Drag up or down · Ctrl for free movement · Click to type",
        );
        if response.clicked() {
            state.open = !state.open;
        }
        if response.drag_started_by(egui::PointerButton::Primary)
            && state.drag.is_none()
            && let Some(origin) = ctx.input(|i| i.pointer.press_origin())
        {
            let pixels_per_metre = project(top + 0.1)
                .map_or(100., |q| (q.y - anchor.y).abs() * 10.)
                .max(25.);
            state.drag = Some(Drag {
                y: Some(origin.y),
                start: start.height,
                pixels_per_metre,
                height: start.height,
                level: wall.level,
            });
        }
        if state.open {
            let below = egui::pos2(at.x, at.y + 22.);
            let storey = levels
                .rows
                .iter()
                .find(|r| r.id == wall.level)
                .map(|r| (r.name.clone(), r.height));
            let state = &mut *state;
            chrome::show_glass_area(
                ctx,
                &mut glass,
                "wall height card",
                below,
                egui::Align2::CENTER_TOP,
                egui::Margin::symmetric(12, 10),
                crate::glass::GlassKind::Sheet,
                |ui| {
                    ui.set_max_width(230.);
                    ui.horizontal(|ui| {
                        ui.label("Height");
                        let mut height = wall.height;
                        let field = ui.add(
                            egui::DragValue::new(&mut height)
                                .range(MIN_HEIGHT..=1000.0)
                                .speed(0.02)
                                .max_decimals(3)
                                .suffix(" m"),
                        );
                        if field.changed() {
                            target = Some(height);
                            if state.drag.is_none() {
                                state.drag = Some(Drag {
                                    y: None,
                                    start: start.height,
                                    pixels_per_metre: 1.,
                                    height,
                                    level: wall.level,
                                });
                            }
                        }
                        if state.drag.as_ref().is_some_and(|d| d.y.is_none())
                            && !field.dragged()
                            && !field.has_focus()
                        {
                            finish = true;
                        }
                    });
                    ui.weak("Applies to");
                    for (reach, label, hint) in [
                        (Reach::Selected, "Selected walls", "Only what is selected"),
                        (
                            Reach::Joined,
                            "Joined walls",
                            "Every wall connected to the selection, level at the top",
                        ),
                        (
                            Reach::Storey,
                            "Whole floor and above",
                            "The storey height: walls, ceiling, roof and the floors above follow",
                        ),
                    ] {
                        ui.radio_value(&mut state.reach, reach, label)
                            .on_hover_text(hint);
                    }
                    if let Some((name, height)) = storey
                        && (wall.height - height).abs() > 1e-3
                        && ui.button(format!("Match {name} ({height:.2} m)")).clicked()
                    {
                        target = Some(height);
                        finish = true;
                    }
                },
            );
        }
    }

    if let Some(height) = target {
        let height = height.clamp(MIN_HEIGHT, 1000.0);
        if !edit.is_open() {
            edit.begin(objects.iter().map(|(id, w, ..)| (*id, *w)));
        }
        let selected: Vec<ObjectId> = objects
            .iter()
            .filter(|(.., s)| s.is_some())
            .map(|(id, ..)| *id)
            .collect();
        let changed = raised(edit.start_walls(), &selected, &start, state.reach, height);
        for (id, wall) in changed {
            edit.set(id, wall);
        }
        if let Some(drag) = &mut state.drag {
            drag.height = height;
        }
    }
    if finish {
        let height = target.or(state.drag.as_ref().map(|d| d.height));
        let level = state.drag.as_ref().map_or(wall.level, |d| d.level);
        state.drag = None;
        // Walls that do not reach the storey's top change by themselves.
        let top = start.elevation + start.height;
        let storey = levels
            .rows
            .iter()
            .find(|r| r.id == level && (r.elevation + r.height - top).abs() < 1e-3);
        if state.reach == Reach::Storey
            && let (Some(height), Some(row)) = (height, storey)
        {
            edit.cancel();
            if (height - start.height).abs() > 1e-5 {
                state.storey = Some(ResizeFloor {
                    level,
                    height: row.height + height - start.height,
                });
            }
        } else {
            let changes = edit.finish();
            if !changes.is_empty() {
                history.record(Transaction::new("Wall height", changes));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wall(id: u64, a: (f32, f32), b: (f32, f32), elevation: f32) -> (ObjectId, Wall) {
        let wall = Wall {
            start: a.into(),
            end: b.into(),
            elevation,
            height: 3.0 - elevation,
            ..Wall::default()
        };
        (ObjectId(id), wall)
    }

    #[test]
    fn height_reaches_the_chosen_walls_and_keeps_tops_level() {
        let walls = [
            wall(1, (0., 0.), (4., 0.), 0.),
            wall(2, (4., 0.), (4., 3.), 0.5),
            wall(3, (2., 0.), (2., 3.), 0.),
            wall(4, (9., 0.), (9., 3.), 0.),
        ];
        let grabbed = walls[0].1;
        let ids = |reach| {
            raised(&walls, &[ObjectId(1)], &grabbed, reach, 4.0)
                .into_iter()
                .inspect(|(_, w)| assert!((w.elevation + w.height - 4.0).abs() < 1e-5))
                .map(|(id, _)| id.0)
                .collect::<Vec<_>>()
        };
        assert_eq!(ids(Reach::Selected), [1]);
        assert_eq!(ids(Reach::Joined), [1, 2, 3]);
        assert_eq!(ids(Reach::Storey), [1, 2, 3, 4]);
    }
}
