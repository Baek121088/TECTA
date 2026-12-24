//! Edge mode: hover, select and bevel individual wall edges. Edges are the
//! named wall and junction edges (`WallEdge`), so a selection survives
//! edits, undo and rebuilds. Click selects, Ctrl+click adds or removes,
//! dragging a selected edge away from it sets the bevel width of every
//! selected edge (snapped to the move step, Ctrl for none); one drag is one
//! undo step. Esc cancels a drag, then clears the selection, then leaves
//! the mode. B switches between Select and Edge.

use crate::selection::{Marquee, PointerButtons, clip_segment, pointer_buttons, toggle_held};
use bevy::camera::CameraUpdateSystems;
#[cfg(test)]
use bevy::input::ButtonState;
use bevy::picking::mesh_picking::ray_cast::{MeshRayCast, MeshRayCastSettings};
use bevy::prelude::*;
use bevy::window::{PrimaryWindow, WindowEvent};
use bevy_egui::input::EguiWantsInput;

use super::{
    Bevel, BevelProfile, EditorTool, Wall, WallEdge, WallEdgeLines, WallEdit, WallInputSystems,
};
use crate::camera::{ViewportCamera, ViewportRegion};
use crate::history::{History, Transaction};
use crate::scene::ObjectId;
use crate::snapping::{self, Snapping};

/// Cursor distance (px) within which an edge is hovered.
const HOVER_PX: f32 = 8.0;
/// Movement (px) after which a press on an edge becomes a width drag.
const DRAG_PX: f32 = 3.0;

pub struct WallEdgesPlugin;

impl Plugin for WallEdgesPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<EdgeSelection>()
            .init_resource::<EdgeTool>()
            .insert_gizmo_config(
                EdgeGizmos,
                GizmoConfig {
                    line: GizmoLineConfig {
                        width: 4.0,
                        ..default()
                    },
                    depth_bias: -0.0005,
                    ..default()
                },
            )
            .add_systems(
                Update,
                (switch_mode, pick_edges)
                    .chain()
                    .in_set(WallInputSystems)
                    .before(crate::gizmo::GizmoSystems),
            )
            .add_systems(
                PostUpdate,
                draw_edges
                    .after(TransformSystems::Propagate)
                    .after(CameraUpdateSystems),
            );
    }
}

/// Selected wall edges, in selection order.
#[derive(Resource, Default, Debug)]
pub struct EdgeSelection {
    pub edges: Vec<(ObjectId, WallEdge)>,
}

impl EdgeSelection {
    pub fn contains(&self, item: (ObjectId, WallEdge)) -> bool {
        self.edges.contains(&item)
    }

    /// Selected edges grouped by wall, in selection order.
    pub fn by_wall(&self) -> Vec<(ObjectId, Vec<WallEdge>)> {
        let mut groups: Vec<(ObjectId, Vec<WallEdge>)> = Vec::new();
        for (id, edge) in &self.edges {
            match groups.iter_mut().find(|(g, _)| g == id) {
                Some((_, edges)) => edges.push(*edge),
                None => groups.push((*id, vec![*edge])),
            }
        }
        groups
    }
}

/// Edge mode state, also read by the status bar.
#[derive(Resource, Default)]
pub struct EdgeTool {
    pub hovered: Option<(ObjectId, WallEdge)>,
    drag: Option<EdgeDrag>,
    pointer: Option<Vec2>,
    pub marquee: Marquee,
    /// Bevel width being dragged.
    pub readout: Option<f32>,
}

impl EdgeTool {
    pub fn modal(&self) -> bool {
        self.drag.as_ref().is_some_and(|d| d.modal.is_some())
    }
}

struct BevelInput {
    number: String,
    segments: u32,
    profile: BevelProfile,
    editing_segments: bool,
}

impl BevelInput {
    fn key(&mut self, key: KeyCode) {
        match key {
            KeyCode::KeyP => {
                self.profile = match self.profile {
                    BevelProfile::Round => BevelProfile::Chamfer,
                    BevelProfile::Chamfer => BevelProfile::Round,
                }
            }
            KeyCode::KeyS => self.editing_segments = true,
            KeyCode::Backspace => {
                self.number.pop();
                self.editing_segments = false;
            }
            KeyCode::Period | KeyCode::NumpadDecimal | KeyCode::Comma
                if !self.number.contains('.') =>
            {
                self.number.push('.');
                self.editing_segments = false;
            }
            _ => {
                use KeyCode::*;
                let Some(digit) = [
                    Digit0, Digit1, Digit2, Digit3, Digit4, Digit5, Digit6, Digit7, Digit8, Digit9,
                ]
                .into_iter()
                .zip([
                    Numpad0, Numpad1, Numpad2, Numpad3, Numpad4, Numpad5, Numpad6, Numpad7,
                    Numpad8, Numpad9,
                ])
                .position(|(a, b)| key == a || key == b) else {
                    return;
                };
                if self.editing_segments {
                    self.segments = (digit as u32).max(1);
                    self.editing_segments = false;
                } else if self.number.len() < 12 {
                    self.number.push(char::from(b'0' + digit as u8));
                }
            }
        }
    }
}

struct EdgeDrag {
    modal: Option<BevelInput>,
    press: Vec2,
    /// An anchor on the pressed edge and its perpendicular in screen space.
    anchor: Vec2,
    normal: Vec2,
    px_per_meter: f32,
    start_width: f32,
    started: bool,
    remove_on_click: Option<(ObjectId, WallEdge)>,
}

#[derive(Default, Reflect, GizmoConfigGroup)]
struct EdgeGizmos;

// A quick chord can deliver Ctrl down, B and Ctrl up in one frame.
// The held state alone would misinterpret that sequence as plain B.
fn bevel_shortcut(keys: &ButtonInput<KeyCode>) -> bool {
    keys.just_pressed(KeyCode::KeyB)
        && (snapping::bypass_held(keys)
            || keys.any_just_released([KeyCode::ControlLeft, KeyCode::ControlRight]))
}

fn switch_mode(
    keys: Res<ButtonInput<KeyCode>>,
    mouse: Res<ButtonInput<MouseButton>>,
    egui_input: Res<EguiWantsInput>,
    mut tool: ResMut<EditorTool>,
) {
    if keys.just_pressed(KeyCode::KeyB)
        && !bevel_shortcut(&keys)
        && !egui_input.wants_any_keyboard_input()
        && !mouse.any_pressed([MouseButton::Left, MouseButton::Right, MouseButton::Middle])
    {
        *tool = if *tool == EditorTool::Edge {
            EditorTool::Select
        } else {
            EditorTool::Edge
        };
    }
}

/// World point on the edge under a ray through its projected segment. The
/// fraction along a screen segment is not the world-space fraction in perspective.
fn point_on_edge(ray: Ray3d, [a, b]: [Vec3; 2]) -> Vec3 {
    let normal = (b - a).cross(*ray.direction);
    let t = (ray.origin - a).cross(*ray.direction).dot(normal) / normal.length_squared();
    a.lerp(b, t.clamp(0.0, 1.0))
}

/// Width bevels of `edges` get when set to `width`; off at zero.
fn with_width(mut wall: Wall, edges: &[WallEdge], width: f32) -> Wall {
    for edge in edges {
        let b = wall.bevel.get(*edge);
        wall.bevel.set(
            *edge,
            Bevel {
                enabled: width > 1e-5,
                width,
                ..b
            },
        );
    }
    wall
}

type EdgeWall<'a> = (Entity, &'a ObjectId, &'a Wall, Option<&'a WallEdgeLines>);

struct EdgeHit {
    item: (ObjectId, WallEdge),
    segment: [Vec2; 2],
    point: Vec3,
}

/// The edges that make one line with `item`: those that begin where another
/// ends, level ones with level ones and upright ones with upright ones.
fn carrying_on(
    item: (ObjectId, WallEdge),
    lines: &[((ObjectId, WallEdge), [Vec3; 2])],
) -> Vec<(ObjectId, WallEdge)> {
    let upright = |[a, b]: [Vec3; 2]| (a.y - b.y).abs() > a.xz().distance(b.xz());
    let kind = lines.iter().find(|l| l.0 == item).map(|l| upright(l.1));
    let mut found = vec![item];
    let mut next = 0;
    while let Some(&current) = found.get(next) {
        next += 1;
        for (_, ends) in lines.iter().filter(|l| l.0 == current) {
            for &(other, [a, b]) in lines {
                let meets = ends
                    .iter()
                    .any(|p| p.distance(a) < 2e-3 || p.distance(b) < 2e-3);
                if meets && Some(upright([a, b])) == kind && !found.contains(&other) {
                    found.push(other);
                }
            }
        }
    }
    found
}

#[allow(clippy::too_many_arguments)]
fn pick_edges(
    mouse: Res<ButtonInput<MouseButton>>,
    keys: Res<ButtonInput<KeyCode>>,
    egui_input: Res<EguiWantsInput>,
    region: Res<ViewportRegion>,
    mut tool: ResMut<EditorTool>,
    (snapping, mut edit, mut history): (Res<Snapping>, ResMut<WallEdit>, ResMut<History>),
    mut state: ResMut<EdgeTool>,
    mut selection: ResMut<EdgeSelection>,
    (window, mut window_events): (
        Single<(Entity, &Window), With<PrimaryWindow>>,
        MessageReader<WindowEvent>,
    ),
    camera: Single<(&Camera, &GlobalTransform), With<ViewportCamera>>,
    walls: Query<EdgeWall>,
    mut ray_cast: MeshRayCast,
    scroll: Res<bevy::input::mouse::AccumulatedMouseScroll>,
    mut keyboard: MessageReader<bevy::input::keyboard::KeyboardInput>,
) {
    let (window_id, window) = *window;
    let pressed: Vec<_> = keyboard
        .read()
        .filter(|event| event.window == window_id && event.state.is_pressed())
        .map(|event| event.key_code)
        .collect();
    let PointerButtons { press, release } =
        pointer_buttons(window_id, &mut state.pointer, window_events.read());
    // Edges of walls that were deleted, or that a junction now hides, go.
    let exists = |(id, edge): &(ObjectId, WallEdge)| {
        walls.iter().any(|(_, i, _, lines)| {
            i == id && lines.is_none_or(|l| !l.hidden && l.lines.iter().any(|(e, _)| e == edge))
        })
    };
    if selection.edges.iter().any(|e| !exists(e)) {
        selection.edges.retain(exists);
    }
    state.hovered = None;
    state.readout = None;
    if *tool != EditorTool::Edge {
        state.marquee = default();
        if state.drag.take().is_some_and(|drag| drag.started) {
            edit.cancel();
        }
        return;
    }
    let (camera, camera_transform) = *camera;
    let project = |p: Vec3| camera.world_to_viewport(camera_transform, p).ok();
    let cursor = window.cursor_position();

    if (keys.just_pressed(KeyCode::Escape) && !egui_input.wants_any_keyboard_input())
        || (state.modal() && (!window.focused || mouse.just_pressed(MouseButton::Right)))
    {
        if state.marquee.pending() {
            state.marquee = default();
        } else if let Some(drag) = state.drag.take() {
            if drag.started {
                edit.cancel();
            }
        } else if !selection.edges.is_empty() {
            selection.edges.clear();
        } else {
            *tool = EditorTool::Select;
        }
        return;
    }

    if mouse.any_pressed([MouseButton::Right, MouseButton::Middle]) {
        state.marquee = default();
    }
    if state.drag.is_none() && !state.marquee.pending() {
        let pointer = press.or(cursor);
        let Some(pointer) = pointer.filter(|p| {
            region
                .0
                .is_some_and(|rect| rect.as_rect().contains(*p * window.scale_factor()))
                && !egui_input.wants_any_pointer_input()
                && !mouse.any_pressed([MouseButton::Right, MouseButton::Middle])
        }) else {
            return;
        };
        let modal =
            bevel_shortcut(&keys) && !egui_input.wants_any_keyboard_input() && !edit.is_open();
        let hit = if modal && !selection.edges.is_empty() {
            let item = *selection.edges.last().unwrap();
            walls.iter().find_map(|(_, id, _, lines)| {
                if *id != item.0 {
                    return None;
                }
                let (_, [a, b]) = lines?.lines.iter().find(|(e, _)| *e == item.1)?;
                Some(EdgeHit {
                    item,
                    segment: [project(*a)?, project(*b)?],
                    point: a.midpoint(*b),
                })
            })
        } else {
            visible_edge(pointer, camera, camera_transform, &walls, &mut ray_cast)
        };
        state.hovered = hit.as_ref().map(|hit| hit.item);
        if !modal && press.is_none() && !mouse.just_pressed(MouseButton::Left) {
            return;
        }
        let toggle = !modal && toggle_held(&keys);
        if let Some(EdgeHit {
            item,
            segment,
            point,
        }) = hit
        {
            if keys.any_pressed([KeyCode::AltLeft, KeyCode::AltRight]) && !modal {
                // Every edge that carries on from it, over the joined walls.
                if !toggle {
                    selection.edges.clear();
                }
                let lines: Vec<_> = walls
                    .iter()
                    .filter_map(|(_, id, _, lines)| Some((*id, lines.filter(|l| !l.hidden)?)))
                    .flat_map(|(id, l)| l.lines.iter().map(move |(e, s)| ((id, *e), *s)))
                    .collect();
                for next in carrying_on(item, &lines) {
                    if !selection.contains(next) {
                        selection.edges.push(next);
                    }
                }
                return;
            }
            let already_selected = selection.contains(item);
            if !already_selected {
                if !toggle {
                    selection.edges.clear();
                }
                selection.edges.push(item);
            }

            let (id, edge) = item;
            let Some(bevel) = walls
                .iter()
                .find_map(|(_, i, wall, _)| (*i == id).then(|| wall.bevel.get(edge)))
            else {
                return;
            };
            let normal = (segment[1] - segment[0]).normalize().perp();
            let world_normal =
                camera_transform.right() * normal.x - camera_transform.up() * normal.y;
            let (Some(a), Some(b)) = (project(point), project(point + world_normal)) else {
                return;
            };
            if modal {
                edit.begin(walls.iter().map(|(_, i, w, _)| (*i, *w)));
            }
            state.drag = Some(EdgeDrag {
                modal: modal.then(|| BevelInput {
                    number: String::new(),
                    segments: bevel.segments,
                    profile: bevel.profile,
                    editing_segments: false,
                }),
                press: pointer,
                anchor: segment[0],
                normal,
                px_per_meter: (b - a).dot(normal).abs().max(1e-3),
                start_width: if bevel.enabled { bevel.width } else { 0.0 },
                started: modal,
                remove_on_click: (toggle && already_selected).then_some(item),
            });
        } else if !modal {
            state.marquee.begin(pointer, toggle);
        }
    }
    if state.marquee.pending() {
        if let Some(p) = release.or(cursor) {
            state.marquee.update(p);
        }
        if !mouse.pressed(MouseButton::Left) {
            let gesture = std::mem::take(&mut state.marquee);
            if !gesture.toggle {
                selection.edges.clear();
            }
            if let Some(rect) = gesture.bounds {
                let is_wall = |entity| walls.contains(entity);
                let settings = MeshRayCastSettings::default()
                    .with_filter(&is_wall)
                    .always_early_exit();
                let mut hits = Vec::new();
                for (_, id, _, lines) in &walls {
                    let Some(lines) = lines.filter(|l| !l.hidden) else {
                        continue;
                    };
                    for &(edge, [a, b]) in &lines.lines {
                        let item = (*id, edge);
                        if hits.contains(&item) {
                            continue;
                        }
                        let (Some(sa), Some(sb)) = (project(a), project(b)) else {
                            continue;
                        };
                        if sa.distance_squared(sb) < 1.0 {
                            continue;
                        }
                        let Some([p, q]) = clip_segment(rect, sa, sb) else {
                            continue;
                        };
                        let samples = (p.distance(q) / 12.).ceil().clamp(1., 64.) as usize;
                        if (0..samples).any(|i| {
                            let anchor = p.lerp(q, (i as f32 + 0.5) / samples as f32);
                            let Ok(ray) = camera.viewport_to_world(camera_transform, anchor) else {
                                return false;
                            };
                            let depth =
                                (point_on_edge(ray, [a, b]) - ray.origin).dot(*ray.direction);
                            ray_cast
                                .cast_ray(ray, &settings)
                                .first()
                                .is_none_or(|(_, hit)| depth <= hit.distance + 0.002)
                        }) {
                            hits.push(item);
                        }
                    }
                }
                for item in hits {
                    if selection.contains(item) {
                        selection.edges.retain(|e| *e != item);
                    } else {
                        selection.edges.push(item);
                    }
                }
            }
        }
        return;
    }

    let Some(mut drag) = state.drag.take() else {
        return;
    };
    let held = if drag.modal.is_some() {
        !mouse.just_pressed(MouseButton::Left)
            && !keys.any_just_pressed([KeyCode::Enter, KeyCode::NumpadEnter])
    } else {
        mouse.pressed(MouseButton::Left)
    };
    let pointer = if drag.modal.is_some() {
        cursor.or(Some(drag.press))
    } else {
        release.or(if held { cursor } else { None })
    };
    if let Some(pointer) = pointer
        && (drag.started
            || (!edit.is_open() && (pointer - drag.press).dot(drag.normal).abs() >= DRAG_PX))
    {
        if !drag.started {
            edit.begin(walls.iter().map(|(_, i, w, _)| (*i, *w)));
            drag.started = true;
        }
        let away = (pointer - drag.anchor).dot(drag.normal).abs()
            - (drag.press - drag.anchor).dot(drag.normal).abs();
        let mut width = if drag.modal.is_some() {
            drag.start_width + pointer.distance(drag.press) / drag.px_per_meter
        } else {
            (drag.start_width + away / drag.px_per_meter).max(0.0)
        };
        if let (Some(step), false) = (snapping.translate_step(), snapping::bypass_held(&keys)) {
            width = snapping::snap(width, step).max(0.0);
        }
        if let Some(input) = &mut drag.modal {
            for key in pressed {
                input.key(key);
            }
            let steps = crate::navigation::wheel_notches(&scroll).round() as i32;
            input.segments = (input.segments as i32 + steps).clamp(1, 16) as u32;
            if let Ok(value) = input.number.parse::<f32>() {
                width = value;
            }
        }
        for (id, edges) in selection.by_wall() {
            if let Some(start) = edit.start_of(id) {
                let mut wall = with_width(start, &edges, width);
                if let Some(input) = &drag.modal {
                    for &edge in &edges {
                        let mut b = wall.bevel.get(edge);
                        b.segments = input.segments;
                        b.profile = input.profile;
                        wall.bevel.set(edge, b);
                    }
                }
                if let Some((_, _, _, Some(lines))) = walls.iter().find(|(_, i, ..)| **i == id) {
                    lines.pair_bevels(&mut wall, &edges);
                }
                edit.set(id, wall);
            }
        }
        state.readout = Some(width);
    }
    if held {
        state.drag = Some(drag);
    } else if drag.started {
        history.record(Transaction::new("Round edges", edit.finish()));
    } else if let Some(item) = drag.remove_on_click {
        selection.edges.retain(|edge| *edge != item);
    }
}

fn visible_edge(
    cursor: Vec2,
    camera: &Camera,
    camera_transform: &GlobalTransform,
    walls: &Query<EdgeWall>,
    ray_cast: &mut MeshRayCast,
) -> Option<EdgeHit> {
    let project = |p: Vec3| camera.world_to_viewport(camera_transform, p).ok();
    let is_wall = |entity: Entity| walls.contains(entity);
    let settings = MeshRayCastSettings::default()
        .with_filter(&is_wall)
        .always_early_exit();
    let mut best: Option<(f32, f32, EdgeHit)> = None;
    for (_, id, _, lines) in walls {
        let Some(lines) = lines.filter(|l| !l.hidden) else {
            continue;
        };
        for (edge, [a, b]) in &lines.lines {
            let (Some(sa), Some(sb)) = (project(*a), project(*b)) else {
                continue;
            };
            let ab = sb - sa;
            if ab.length_squared() < 1.0 {
                continue;
            }
            let t = ((cursor - sa).dot(ab) / ab.length_squared()).clamp(0.0, 1.0);
            let anchor = sa + ab * t;
            let d = cursor.distance(anchor);
            if d > HOVER_PX || best.as_ref().is_some_and(|(bd, ..)| d > *bd + 0.5) {
                continue;
            }
            // Cast through the edge itself. With the cursor a few pixels off
            // an upright seam, a ray through the cursor may hit a different
            // face and wrongly reject the visible edge.
            let Ok(ray) = camera.viewport_to_world(camera_transform, anchor) else {
                continue;
            };
            let point = point_on_edge(ray, [*a, *b]);
            let depth = (point - ray.origin).dot(*ray.direction);
            if ray_cast
                .cast_ray(ray, &settings)
                .first()
                .is_some_and(|(_, hit)| depth > hit.distance + 0.002)
            {
                continue;
            }
            if best
                .as_ref()
                .is_none_or(|(bd, bdepth, _)| d < bd - 0.5 || (d < bd + 0.5 && depth < *bdepth))
            {
                best = Some((
                    d,
                    depth,
                    EdgeHit {
                        item: (*id, *edge),
                        segment: [sa, sb],
                        point,
                    },
                ));
            }
        }
    }
    best.map(|(_, _, hit)| hit)
}

fn draw_edges(
    mut gizmos: Gizmos<EdgeGizmos>,
    tool: Res<EditorTool>,
    state: Res<EdgeTool>,
    selection: Res<EdgeSelection>,
    walls: Query<(&ObjectId, &WallEdgeLines)>,
) {
    if *tool != EditorTool::Edge {
        return;
    }
    for (id, lines) in &walls {
        if lines.hidden {
            continue;
        }
        for (edge, [a, b]) in &lines.lines {
            let item = (*id, *edge);
            // Grey would be lost on a wall.
            let color = if selection.contains(item) {
                Color::srgb(1.0, 0.62, 0.2)
            } else if state.hovered == Some(item) {
                Color::WHITE
            } else {
                continue;
            };
            gizmos.line(*a, *b, color);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quick_ctrl_b_does_not_leave_edge_mode() {
        let mut keys = ButtonInput::default();
        keys.press(KeyCode::ControlLeft);
        keys.press(KeyCode::KeyB);
        keys.release(KeyCode::ControlLeft);
        assert!(bevel_shortcut(&keys));
    }

    #[test]
    fn modal_bevel_accepts_offset_segments_and_profile() {
        use KeyCode::*;
        let mut input = BevelInput {
            number: String::new(),
            segments: 3,
            profile: BevelProfile::Chamfer,
            editing_segments: false,
        };
        for key in [Digit3, Period, Digit3, Digit9, KeyS, Digit6, KeyP] {
            input.key(key);
        }
        assert_eq!(input.number.parse::<f32>(), Ok(3.39));
        assert_eq!(input.segments, 6);
        assert_eq!(input.profile, BevelProfile::Round);
    }

    #[test]
    fn quick_drag_preserves_press_and_release_positions() {
        use bevy::{input::mouse::MouseButtonInput, window::CursorMoved};

        let window = World::new().spawn_empty().id();
        let from = Vec2::new(30.0, 40.0);
        let to = Vec2::new(62.0, 40.0);
        let move_to = |position| {
            WindowEvent::CursorMoved(CursorMoved {
                window,
                position,
                delta: None,
            })
        };
        let button = |state| {
            WindowEvent::MouseButtonInput(MouseButtonInput {
                window,
                button: MouseButton::Left,
                state,
            })
        };
        let mut cursor = None;
        let events = [
            move_to(from),
            button(ButtonState::Pressed),
            move_to(to),
            button(ButtonState::Released),
        ];
        let positions = pointer_buttons(window, &mut cursor, &events);
        assert_eq!(positions.press, Some(from));
        assert_eq!(positions.release, Some(to));
    }

    #[test]
    fn perspective_ray_recovers_world_point_on_upright_edge() {
        let segment = [Vec3::new(1.0, -1.0, -2.0), Vec3::new(1.0, 3.0, -2.0)];
        let point = segment[0].lerp(segment[1], 0.75);
        let eye = Vec3::new(6.0, 5.0, 4.0);
        let ray = Ray3d::new(eye, Dir3::new(point - eye).unwrap());
        assert!(point_on_edge(ray, segment).distance(point) < 1e-5);
    }
}
