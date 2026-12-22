//! Handles of selected walls: both ends and the middle. Dragging an end
//! moves it on the wall's elevation plane, with the drawing tool's snapping;
//! walls connected at that end or along the wall follow. Dragging the middle
//! bends the wall into an arc (back onto the chord straightens it). Esc
//! cancels; one drag is one undo step.

use std::collections::HashSet;

use bevy::camera::CameraUpdateSystems;
use bevy::prelude::*;
use bevy::window::PrimaryWindow;
use bevy_egui::input::EguiWantsInput;

use super::{EditorTool, Wall, WallEdit, WallInputSystems, plan_hit, plan_to_world, snap_point};
use crate::camera::{ViewportCamera, ViewportRegion};
use crate::gizmo::GizmoInteraction;
use crate::history::{History, Transaction};
use crate::scene::ObjectId;
use crate::selection::Selected;
use crate::snapping::{self, Snapping};

const HANDLE_PX: f32 = 7.0;
const HIT_PX: f32 = 10.0;
/// Handle index of the bend handle (0 and 1 are the ends).
const MIDDLE: usize = 2;

fn handle_point(wall: &Wall, handle: usize) -> Vec2 {
    if handle == MIDDLE {
        wall.point_at(0.5)
    } else {
        wall.endpoint(handle)
    }
}

/// `wall` bent so its middle passes `point`'s distance from the chord,
/// snapped to the move step, limited to a half circle.
pub fn bent(wall: Wall, point: Vec2, step: Option<f32>, bypass: bool) -> Wall {
    let chord = wall.end - wall.start;
    let left = Vec2::new(-chord.y, chord.x).normalize_or_zero();
    let mut bulge = (point - (wall.start + wall.end) * 0.5).dot(left);
    if let (Some(step), false) = (step, bypass) {
        bulge = snapping::snap(bulge, step);
    }
    let limit = wall.length() * 0.5;
    Wall {
        bulge: bulge.clamp(-limit, limit),
        ..wall
    }
}

pub struct WallHandlesPlugin;

impl Plugin for WallHandlesPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<HandleState>()
            .insert_gizmo_config(
                HandleGizmos,
                GizmoConfig {
                    line: GizmoLineConfig {
                        width: 3.0,
                        ..default()
                    },
                    depth_bias: -1.0,
                    ..default()
                },
            )
            .add_systems(
                Update,
                drag_handles
                    .in_set(WallInputSystems)
                    .in_set(HandleResetSystems)
                    .before(crate::gizmo::GizmoSystems),
            )
            .add_systems(
                PostUpdate,
                draw_handles
                    .after(TransformSystems::Propagate)
                    .after(CameraUpdateSystems),
            );
    }
}

#[derive(Default, Reflect, GizmoConfigGroup)]
struct HandleGizmos;

/// Resets the shared handle claims (`other_drag`, `other_hover`) each frame.
/// Other handle owners run after it so their claims are never erased.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct HandleResetSystems;

#[derive(Resource, Default)]
struct HandleState {
    hovered: Option<(ObjectId, usize)>,
    drag: Option<HandleDrag>,
}

struct HandleDrag {
    id: ObjectId,
    /// End 0 or 1, or `MIDDLE`.
    end: usize,
    /// Grabbed point minus the cursor's plane hit, so the handle doesn't jump.
    offset: Vec2,
    /// Walls that move with this end, excluded from snapping.
    moving: HashSet<ObjectId>,
}

#[allow(clippy::too_many_arguments)]
fn drag_handles(
    mouse: Res<ButtonInput<MouseButton>>,
    keys: Res<ButtonInput<KeyCode>>,
    egui_input: Res<EguiWantsInput>,
    region: Res<ViewportRegion>,
    tool: Res<EditorTool>,
    snapping: Res<Snapping>,
    mut state: ResMut<HandleState>,
    mut gizmo: ResMut<GizmoInteraction>,
    (mut edit, mut history): (ResMut<WallEdit>, ResMut<History>),
    window: Single<&Window, With<PrimaryWindow>>,
    camera: Single<(&Camera, &GlobalTransform), With<ViewportCamera>>,
    walls: Query<(&ObjectId, &Wall, Has<Selected>)>,
) {
    let (camera, camera_transform) = *camera;
    let cursor = window.cursor_position();
    let project = |p: Vec3| camera.world_to_viewport(camera_transform, p).ok();

    if let Some(drag) = &state.drag {
        if keys.just_pressed(KeyCode::Escape) {
            edit.cancel();
            state.drag = None;
        } else if !mouse.pressed(MouseButton::Left) {
            let label = if drag.end == MIDDLE {
                "Bend wall"
            } else {
                "Move wall end"
            };
            history.record(Transaction::new(label, edit.finish()));
            state.drag = None;
        } else if let Some(cursor) = cursor
            && let Some(start) = edit.start_of(drag.id)
            && let Ok(ray) = camera.viewport_to_world(camera_transform, cursor)
            && let Some(hit) = plan_hit(ray, start.elevation)
        {
            let raw = hit + drag.offset;
            let bypass = snapping::bypass_held(&keys);
            if drag.end == MIDDLE {
                edit.set(drag.id, bent(start, raw, snapping.translate_step(), bypass));
                gizmo.other_drag = true;
                gizmo.other_hover = false;
                return;
            }
            let (point, _) = snap_point(
                raw,
                cursor,
                project,
                edit.start_walls(),
                |id| drag.moving.contains(&id),
                snapping.translate_step(),
                bypass,
            );
            edit.set(drag.id, start.with_endpoint(drag.end, point));
        }
        gizmo.other_drag = state.drag.is_some();
        gizmo.other_hover = false;
        return;
    }

    state.hovered = None;
    gizmo.other_drag = false;
    gizmo.other_hover = false;
    let usable = *tool == EditorTool::Select
        && region.contains_cursor(&window)
        && !egui_input.wants_any_pointer_input()
        && !mouse.any_pressed([MouseButton::Right, MouseButton::Middle])
        && !gizmo.is_dragging();
    let Some(cursor) = cursor.filter(|_| usable) else {
        return;
    };
    let mut best: Option<(f32, ObjectId, usize)> = None;
    for (id, wall, selected) in &walls {
        if !selected {
            continue;
        }
        for end in 0..3 {
            let Some(screen) = project(plan_to_world(handle_point(wall, end), wall.elevation))
            else {
                continue;
            };
            let d = screen.distance(cursor);
            if d <= HIT_PX && best.is_none_or(|(b, ..)| d < b) {
                best = Some((d, *id, end));
            }
        }
    }
    let Some((_, id, end)) = best else {
        return;
    };
    state.hovered = Some((id, end));
    gizmo.other_hover = true;

    if !mouse.just_pressed(MouseButton::Left) {
        return;
    }
    let Some(wall) = walls.iter().find(|(i, ..)| **i == id).map(|(_, w, _)| *w) else {
        return;
    };
    let Some(hit) = camera
        .viewport_to_world(camera_transform, cursor)
        .ok()
        .and_then(|ray| plan_hit(ray, wall.elevation))
    else {
        return;
    };
    let grabbed = handle_point(&wall, end);
    // Walls with an endpoint on this one move with it: don't snap to them.
    let mut moving: HashSet<ObjectId> = walls
        .iter()
        .filter(|(_, other, _)| {
            [other.start, other.end]
                .iter()
                .any(|p| wall.locate(*p).is_some())
        })
        .map(|(i, ..)| *i)
        .collect();
    moving.insert(id);
    edit.begin(
        walls
            .iter()
            .filter(|(_, w, _)| w.level == wall.level)
            .map(|(i, w, _)| (*i, *w)),
    );
    state.drag = Some(HandleDrag {
        id,
        end,
        offset: grabbed - hit,
        moving,
    });
    gizmo.other_drag = true;
}

fn draw_handles(
    mut gizmos: Gizmos<HandleGizmos>,
    state: Res<HandleState>,
    tool: Res<EditorTool>,
    camera: Single<(&Camera, &GlobalTransform), With<ViewportCamera>>,
    walls: Query<(&ObjectId, &Wall), With<Selected>>,
) {
    if *tool != EditorTool::Select {
        return;
    }
    let (camera, camera_transform) = *camera;
    let active = state.drag.as_ref().map(|d| (d.id, d.end)).or(state.hovered);
    let facing = camera_transform.rotation();
    for (id, wall) in &walls {
        for end in 0..3 {
            let world = plan_to_world(handle_point(wall, end), wall.elevation);
            // Screen-constant size from pixels per meter at the handle.
            let (Ok(a), Ok(b)) = (
                camera.world_to_viewport(camera_transform, world),
                camera.world_to_viewport(camera_transform, world + camera_transform.up() * 1.0),
            ) else {
                continue;
            };
            let px_per_meter = a.distance(b).max(1e-6);
            let is_active = active == Some((*id, end));
            let color = if is_active {
                Color::srgb_u8(255, 255, 255)
            } else {
                Color::srgb(0.84, 0.84, 0.84)
            };
            let radius = (if is_active {
                HANDLE_PX * 1.25
            } else {
                HANDLE_PX
            }) / px_per_meter;
            if end == MIDDLE {
                // A crisp diamond, so the bend handle reads apart from the ends.
                let (r, u) = (
                    camera_transform.right() * radius,
                    camera_transform.up() * radius,
                );
                gizmos.linestrip(
                    [world + u, world + r, world - u, world - r, world + u],
                    color,
                );
            } else {
                gizmos.circle(Isometry3d::new(world, facing), radius, color);
                if is_active {
                    gizmos.circle(
                        Isometry3d::new(world, facing),
                        radius * 1.45,
                        Color::srgba(1.0, 1.0, 1.0, 0.45),
                    );
                }
            }
        }
    }
}
