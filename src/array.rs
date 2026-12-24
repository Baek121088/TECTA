//! The Array tool (T): repeats the selection as real copies, in a line, in
//! a ring around a centre, or along a wall (turning with its curve). The bar
//! sets how many and how far; the viewport sets the rest: drag to set the
//! line's step, click to place the ring's centre, click a wall to follow it.
//! Enter (or the bar's button) makes the copies as one undoable step and
//! selects the whole set, so it can be arrayed again (a row, then a grid);
//! Ctrl snaps nothing; Esc drops the drag, then leaves.
//!
//! Copies are ordinary objects. Walls, floors, ceilings and roofs are moved
//! through their own data; one on walls goes with copies of all its walls
//! (and is left out otherwise); everything else moves by its transform.

use std::collections::{HashMap, HashSet};

use bevy::camera::primitives::Aabb;
use bevy::picking::mesh_picking::ray_cast::{MeshRayCast, MeshRayCastSettings};
use bevy::prelude::*;
use bevy::window::PrimaryWindow;
use bevy_egui::input::EguiWantsInput;

use crate::camera::{ViewportCamera, ViewportRegion};
use crate::ghost::{Drawn, Fit, GhostStage, Ghosts, Piece};
use crate::history::{
    self, Change, History, HistoryRequest, ObjectSnapshot, SnapshotItem, Transaction,
};
use crate::paint::Wholes;
use crate::scene::{Ground, ObjectId, ObjectIds};
use crate::selection::{Selected, SelectionCounter};
use crate::snapping::{self, Snapping};
use crate::walls::{EditorTool, Wall, WallInputSystems};

/// Most copies one array makes.
pub const MAX_COPIES: u32 = 200;

pub struct ArrayPlugin;

impl Plugin for ArrayPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<ArrayEdit>()
            .insert_gizmo_config(
                ArrayGizmos,
                GizmoConfig {
                    line: GizmoLineConfig {
                        width: 1.5,
                        ..default()
                    },
                    depth_bias: -0.01,
                    ..default()
                },
            )
            .add_systems(Update, array_tool.in_set(WallInputSystems))
            .add_systems(PostUpdate, draw_preview.before(GhostStage));
    }
}

#[derive(Default, Reflect, GizmoConfigGroup)]
struct ArrayGizmos;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArrayMode {
    Line,
    Ring,
    Wall,
}

impl ArrayMode {
    pub const ALL: [Self; 3] = [Self::Line, Self::Ring, Self::Wall];

    pub fn label(self) -> &'static str {
        match self {
            Self::Line => "Line",
            Self::Ring => "Ring",
            Self::Wall => "Along wall",
        }
    }

    pub fn hint(self) -> &'static str {
        match self {
            Self::Line => "Copies a fixed step apart; drag in the view to set the step",
            Self::Ring => "Copies turned around a centre; click in the view to place it",
            Self::Wall => "Copies spaced along a wall, turning with its curve; click the wall",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ArraySettings {
    pub mode: ArrayMode,
    /// Copies made; the original is not counted.
    pub count: u32,
    /// Line: the move from one copy to the next.
    pub step: Vec3,
    /// Ring: the centre in plan; the selection's own centre until placed.
    pub centre: Option<Vec2>,
    /// Ring: the turn from one copy to the next, degrees, counter-clockwise
    /// seen from above.
    pub angle: f32,
    /// Ring: the rise from one copy to the next (a spiral).
    pub rise: f32,
    /// Along wall: the wall followed.
    pub path: Option<ObjectId>,
    /// Along wall: the distance between copies along it; negative runs
    /// toward the wall's start.
    pub spacing: f32,
    /// Along wall: as many as fit before the wall ends, not `count`.
    pub fill: bool,
}

impl Default for ArraySettings {
    fn default() -> Self {
        Self {
            mode: ArrayMode::Line,
            count: 3,
            step: Vec3::new(2.0, 0.0, 0.0),
            centre: None,
            angle: 30.0,
            rise: 0.0,
            path: None,
            spacing: 2.0,
            fill: true,
        }
    }
}

#[derive(Resource, Default)]
pub struct ArrayEdit {
    pub settings: ArraySettings,
    /// The outcome of the last attempt, shown in the bar.
    pub note: Option<String>,
    /// Text by the cursor.
    pub readout: Option<String>,
    /// Set by the bar: make the copies.
    pub apply: bool,
    /// Objects selected (counted from the top) and the copies they would make.
    pub selected: usize,
    pub copies: usize,
    /// The followed wall's name, for the bar.
    pub path_name: Option<String>,
    drag: Option<Drag>,
    ghosts: Vec<Piece>,
    marks: Vec<[Vec3; 2]>,
}

impl ArrayEdit {
    /// Whether a drag is in progress.
    pub fn busy(&self) -> bool {
        self.drag.is_some()
    }
}

struct Drag {
    /// Base-plane point under the cursor at the press.
    grab: Vec3,
    /// The step before the drag.
    before: Vec3,
}

/// Nearest point of `path` to `p`: its distance along the path, the point
/// and the path's direction there.
fn project(path: &[Vec2], p: Vec2) -> (f32, Vec2, Vec2) {
    let mut best = (f32::INFINITY, 0.0, path[0], Vec2::X);
    let mut walked = 0.0;
    for w in path.windows(2) {
        let d = w[1] - w[0];
        let length = d.length();
        if length < 1e-6 {
            continue;
        }
        let f = ((p - w[0]).dot(d) / (length * length)).clamp(0.0, 1.0);
        let q = w[0] + d * f;
        let distance = p.distance(q);
        if distance < best.0 {
            best = (distance, walked + length * f, q, d / length);
        }
        walked += length;
    }
    (best.1, best.2, best.3)
}

/// The point at distance `s` along `path` and the direction there, which
/// turns smoothly through the vertices of a curved wall's pieces.
fn point_at(path: &[Vec2], s: f32) -> (Vec2, Vec2) {
    let directions: Vec<Vec2> = path
        .windows(2)
        .map(|w| (w[1] - w[0]).normalize_or(Vec2::X))
        .collect();
    let n = directions.len();
    let between = |k: usize| (directions[k - 1] + directions[k]).normalize_or(directions[k]);
    // At the ends of a curve the direction turns on past the first and last
    // pieces by as much as it turns within them.
    let at_vertex = |k: usize| match k {
        _ if n == 1 => directions[0],
        0 => (directions[0] * 2.0 - between(1)).normalize_or(directions[0]),
        k if k >= n => (directions[n - 1] * 2.0 - between(n - 1)).normalize_or(directions[n - 1]),
        k => between(k),
    };
    let mut walked = 0.0;
    for (k, w) in path.windows(2).enumerate() {
        let length = w[0].distance(w[1]);
        if s <= walked + length || k == n - 1 {
            let f = ((s - walked) / length.max(1e-6)).clamp(0.0, 1.0);
            // A straight wall keeps one direction; a curve's turns between
            // the averaged directions at its vertices.
            let t = if n == 1 {
                directions[0]
            } else {
                at_vertex(k)
                    .lerp(at_vertex(k + 1), f)
                    .normalize_or(directions[k])
            };
            return (w[0].lerp(w[1], f), t);
        }
        walked += length;
    }
    (path[path.len() - 1], at_vertex(n))
}

fn path_length(path: &[Vec2]) -> f32 {
    path.windows(2).map(|w| w[0].distance(w[1])).sum()
}

/// The rigid moves (a turn about the vertical, then a shift) taking the
/// selection to each copy, in order. `centre` is the selection's centre in
/// plan; `path` the centre line of the followed wall.
pub(crate) fn placements(s: &ArraySettings, centre: Vec2, path: Option<&[Vec2]>) -> Vec<Transform> {
    let count = s.count.clamp(1, MAX_COPIES) as usize;
    let to3 = |p: Vec2| Vec3::new(p.x, 0.0, p.y);
    match s.mode {
        ArrayMode::Line => {
            if s.step.length() < 1e-3 {
                return Vec::new();
            }
            (1..=count)
                .map(|i| Transform::from_translation(s.step * i as f32))
                .collect()
        }
        ArrayMode::Ring => {
            if s.angle.abs() < 1e-3 && s.rise.abs() < 1e-4 {
                return Vec::new();
            }
            let c = to3(s.centre.unwrap_or(centre));
            (1..=count)
                .map(|i| {
                    let turn = Quat::from_rotation_y((s.angle * i as f32).to_radians());
                    Transform {
                        translation: c - turn * c + Vec3::Y * (s.rise * i as f32),
                        rotation: turn,
                        scale: Vec3::ONE,
                    }
                })
                .collect()
        }
        ArrayMode::Wall => {
            let Some(path) = path.filter(|p| p.len() >= 2) else {
                return Vec::new();
            };
            let length = path_length(path);
            if s.spacing.abs() < 0.05 || length < 0.05 {
                return Vec::new();
            }
            // The start's direction is taken as the copies' is, so a curve
            // adds no twist.
            let s0 = project(path, centre).0;
            let (q0, t0) = point_at(path, s0);
            let mut out = Vec::new();
            for i in 1..=MAX_COPIES as usize {
                if !s.fill && i > count {
                    break;
                }
                let at = s0 + s.spacing * i as f32;
                if !(-1e-4..=length + 1e-4).contains(&at) {
                    break;
                }
                let (q, t) = point_at(path, at.clamp(0.0, length));
                // The turn about +Y taking the direction at the start to the
                // direction here (plan y is world z).
                let angle = (t0.y * t.x - t0.x * t.y).atan2(t0.dot(t));
                let turn = Quat::from_rotation_y(angle);
                out.push(Transform {
                    translation: to3(q) - turn * to3(q0),
                    rotation: turn,
                    scale: Vec3::ONE,
                });
            }
            out
        }
    }
}

/// Puts `move_` on a wall's own data.
fn move_wall(wall: &mut Wall, move_: &Transform) {
    let plan = |p: Vec2| move_.transform_point(Vec3::new(p.x, 0.0, p.y)).xz();
    wall.start = plan(wall.start);
    wall.end = plan(wall.end);
    wall.elevation += move_.translation.y;
}

/// Puts `move_` on a roof, floor or ceiling. One on walls follows them, so
/// only what is measured in plan axes turns with it; one drawn as a polygon
/// (in plan) moves its polygon and height.
fn move_surface(surface: &mut crate::surfaces::Surface, move_: &Transform) {
    for part in surface.parts.0.iter_mut() {
        part.at = (move_.rotation * Vec3::new(part.at.x, 0.0, part.at.y)).xz();
    }
    for (at, _) in surface.form.ends.iter_mut() {
        *at = (move_.rotation * Vec3::new(at.x, 0.0, at.y)).xz();
    }
    if surface.source.is_empty() {
        for p in surface.polygon.iter_mut() {
            *p = move_.transform_point(Vec3::new(p.x, 0.0, p.y)).xz();
        }
    }
    // Openings through floors are in plan, wherever the floor's outline is.
    for p in surface.holes.iter_mut().flatten() {
        *p = move_.transform_point(Vec3::new(p.x, 0.0, p.y)).xz();
    }
    if surface.source.is_empty() {
        surface.elevation += move_.translation.y;
    }
}

/// The copies of `snapshots` (parents first, roots of the selection in
/// `roots`) for each move. Roofs, floors and ceilings on walls that are not
/// all copied are left out; their count is returned.
pub(crate) fn copies(
    snapshots: &[ObjectSnapshot],
    moves: &[Transform],
    worlds: &HashMap<ObjectId, (Transform, Option<GlobalTransform>)>,
    ids: &mut impl FnMut() -> ObjectId,
) -> (Vec<ObjectSnapshot>, usize) {
    let present: HashSet<ObjectId> = snapshots.iter().map(|s| s.id).collect();
    let kept: Vec<&ObjectSnapshot> = snapshots
        .iter()
        .filter(|s| {
            s.surface
                .as_ref()
                .is_none_or(|surface| surface.source.iter().all(|id| present.contains(id)))
        })
        .collect();
    let left_out = snapshots.len() - kept.len();
    let mut out = Vec::new();
    for move_ in moves {
        let mut remap = HashMap::new();
        for original in &kept {
            remap.insert(original.id, ids());
        }
        for original in &kept {
            let mut copy = (*original).clone();
            copy.id = remap[&original.id];
            let inside = original.parent.and_then(|p| remap.get(&p).copied());
            copy.parent = inside.or(original.parent);
            if let Some(surface) = &mut copy.surface
                && !surface.source.is_empty()
            {
                for id in &mut surface.source {
                    *id = remap.get(id).copied().unwrap_or(*id);
                }
                surface.source.sort();
            }
            // What moves with a copied parent stays put in it.
            if inside.is_none() {
                if let Some(wall) = &mut copy.wall {
                    move_wall(wall, move_);
                } else if let Some(surface) = &mut copy.surface {
                    move_surface(surface, move_);
                } else if let Some(fence) = &mut copy.fence {
                    for p in &mut fence.points {
                        *p = move_.transform_point(Vec3::new(p.x, 0.0, p.y)).xz();
                    }
                    fence.elevation += move_.translation.y;
                } else if let Some((world, parent)) = worlds.get(&original.id) {
                    let world = move_.mul_transform(*world);
                    copy.transform = match parent {
                        Some(parent) => GlobalTransform::from(world).reparented_to(parent),
                        None => world,
                    };
                }
            }
            out.push(copy);
        }
    }
    (out, left_out)
}

/// Outline of an object for the preview: a wall's centre line at its foot
/// and top, or the box around anything else.
pub(crate) fn outline(
    wall: Option<&Wall>,
    aabb: Option<&Aabb>,
    global: &GlobalTransform,
    lines: &mut Vec<[Vec3; 2]>,
) {
    if let Some(w) = wall {
        let path = w.polyline();
        let (y0, y1) = (w.elevation, w.elevation + w.height);
        for pair in path.windows(2) {
            for y in [y0, y1] {
                lines.push([
                    Vec3::new(pair[0].x, y, pair[0].y),
                    Vec3::new(pair[1].x, y, pair[1].y),
                ]);
            }
        }
        for p in [path[0], path[path.len() - 1]] {
            lines.push([Vec3::new(p.x, y0, p.y), Vec3::new(p.x, y1, p.y)]);
        }
        return;
    }
    let Some(aabb) = aabb else {
        let p = global.translation();
        for d in [Vec3::X, Vec3::Y, Vec3::Z] {
            lines.push([p - d * 0.2, p + d * 0.2]);
        }
        return;
    };
    let (c, h) = (Vec3::from(aabb.center), Vec3::from(aabb.half_extents));
    let corner = |k: usize| {
        let sign = Vec3::new(
            if k & 1 == 0 { -1.0 } else { 1.0 },
            if k & 2 == 0 { -1.0 } else { 1.0 },
            if k & 4 == 0 { -1.0 } else { 1.0 },
        );
        global.transform_point(c + h * sign)
    };
    for k in 0..8 {
        for bit in [1, 2, 4] {
            if k & bit == 0 {
                lines.push([corner(k), corner(k | bit)]);
            }
        }
    }
}

type WallItem<'a> = (Entity, &'a ObjectId, &'a Wall, Option<&'a Name>);

#[allow(clippy::too_many_arguments)]
fn array_tool(
    mouse: Res<ButtonInput<MouseButton>>,
    keys: Res<ButtonInput<KeyCode>>,
    egui_input: Res<EguiWantsInput>,
    region: Res<ViewportRegion>,
    mut tool: ResMut<EditorTool>,
    mut edit: ResMut<ArrayEdit>,
    (snapping, mut history, mut history_requests): (
        Res<Snapping>,
        ResMut<History>,
        MessageReader<HistoryRequest>,
    ),
    (window, mut events, mut position): (
        Single<(Entity, &Window), With<PrimaryWindow>>,
        MessageReader<bevy::window::WindowEvent>,
        Local<Option<Vec2>>,
    ),
    camera: Single<(&Camera, &GlobalTransform), With<ViewportCamera>>,
    mut ray_cast: MeshRayCast,
    (mut commands, mut ids, mut counter): (Commands, ResMut<ObjectIds>, ResMut<SelectionCounter>),
    (selected, parents, globals, bounds, drawn, wholes): (
        Query<Entity, With<Selected>>,
        Query<&ChildOf>,
        Query<&GlobalTransform>,
        Query<&Aabb>,
        Drawn,
        Wholes,
    ),
    objects: Query<SnapshotItem>,
    pickable: Query<(), (With<ObjectId>, Without<Ground>)>,
    walls: Query<WallItem>,
    all_ids: Query<(Entity, &ObjectId)>,
) {
    let (window_id, window) = *window;
    let buttons = crate::selection::pointer_buttons(window_id, &mut position, events.read());
    let typing = egui_input.wants_any_keyboard_input();
    let ctrl = keys.any_pressed([KeyCode::ControlLeft, KeyCode::ControlRight]);
    if keys.just_pressed(KeyCode::KeyT) && !typing && !ctrl {
        *tool = if *tool == EditorTool::Array {
            EditorTool::Select
        } else {
            EditorTool::Array
        };
    }
    let active = *tool == EditorTool::Array;
    if history_requests.read().count() > 0 {
        edit.drag = None;
    }
    edit.readout = None;
    edit.ghosts.clear();
    edit.marks.clear();
    if !active {
        if let Some(drag) = edit.drag.take() {
            edit.settings.step = drag.before;
        }
        edit.apply = false;
        return;
    }
    if tool.is_changed() {
        edit.note = None;
    }
    if keys.just_pressed(KeyCode::Escape) && !typing {
        if let Some(drag) = edit.drag.take() {
            edit.settings.step = drag.before;
        } else {
            *tool = EditorTool::Select;
        }
        return;
    }
    if !typing && edit.drag.is_none() {
        for (key, mode) in [
            (KeyCode::Digit1, ArrayMode::Line),
            (KeyCode::Digit2, ArrayMode::Ring),
            (KeyCode::Digit3, ArrayMode::Wall),
        ] {
            if keys.just_pressed(key) {
                edit.settings.mode = mode;
            }
        }
        if keys.any_just_pressed([KeyCode::Enter, KeyCode::NumpadEnter]) {
            edit.apply = true;
        }
    }

    // The selection, from the top: its outline and centre.
    let roots = history::selected_roots(&selected, &parents);
    let mut outlines = Vec::new();
    for root in &roots {
        let Ok(global) = globals.get(*root) else {
            continue;
        };
        outline(
            walls.get(*root).ok().map(|w| w.2),
            bounds.get(*root).ok(),
            global,
            &mut outlines,
        );
    }
    let (low, high) = outlines.iter().flatten().fold(
        (Vec3::splat(f32::INFINITY), Vec3::splat(f32::NEG_INFINITY)),
        |(lo, hi), p| (lo.min(*p), hi.max(*p)),
    );
    let centre = ((low + high) * 0.5).xz();
    let base = if low.y.is_finite() { low.y } else { 0.0 };
    edit.selected = roots.len();

    let path_wall = edit
        .settings
        .path
        .and_then(|id| walls.iter().find(|w| *w.1 == id));
    edit.path_name = path_wall.map(|w| w.3.map_or_else(|| "Wall".to_owned(), |n| n.to_string()));
    if path_wall.is_none() {
        edit.settings.path = None;
    }
    let path = path_wall.map(|w| w.2.polyline());
    let moves = if roots.is_empty() {
        Vec::new()
    } else {
        placements(&edit.settings, centre, path.as_deref())
    };
    edit.copies = moves.len();

    // Viewport input.
    let (camera, camera_transform) = *camera;
    let cursor = buttons.press.or(window.cursor_position());
    let ray = cursor.and_then(|c| camera.viewport_to_world(camera_transform, c).ok());
    let grid = snapping
        .translate_step()
        .filter(|_| !snapping::bypass_held(&keys));
    let snap = |v: f32| grid.map_or(v, |step| snapping::snap(v, step));
    let on_base = |ray: Ray3d| {
        let d = ray.intersect_plane(Vec3::Y * base, InfinitePlane3d::new(Vec3::Y))?;
        Some(ray.get_point(d))
    };
    let navigating = mouse.any_pressed([MouseButton::Right, MouseButton::Middle]);
    let usable = cursor.is_some_and(|c| {
        region
            .0
            .is_some_and(|r| r.as_rect().contains(c * window.scale_factor()))
    }) && !egui_input.wants_any_pointer_input()
        && !navigating;
    let pressed = buttons.press.is_some() && usable;

    if let Some(drag) = edit.drag.take() {
        let released = buttons.release.is_some() || !mouse.pressed(MouseButton::Left);
        if let Some(p) = ray.and_then(on_base) {
            let d = p - drag.grab;
            edit.settings.step = Vec3::new(snap(d.x), drag.before.y, snap(d.z));
        }
        let step = edit.settings.step;
        edit.readout = Some(format!(
            "Step {:.2} m  ({:.2}, {:.2})",
            step.xz().length(),
            step.x,
            step.z
        ));
        if !released {
            edit.drag = Some(drag);
        } else if edit.settings.step.length() < 1e-3 {
            edit.settings.step = drag.before;
        }
    } else if let Some(ray) = ray.filter(|_| usable) {
        match edit.settings.mode {
            ArrayMode::Line => {
                if roots.is_empty() {
                    edit.readout = Some("Select objects to repeat first".into());
                } else if let Some(p) = on_base(ray) {
                    edit.readout = Some("Drag to set the step".into());
                    if pressed {
                        edit.drag = Some(Drag {
                            grab: p,
                            before: edit.settings.step,
                        });
                    }
                }
            }
            ArrayMode::Ring => {
                let is_object = |entity| pickable.contains(wholes.of(entity));
                let settings = MeshRayCastSettings::default()
                    .with_filter(&is_object)
                    .always_early_exit();
                let first = ray_cast.cast_ray(ray, &settings).first().cloned();
                // A curved wall offers its own centre: an apse or a drum.
                let arc = first
                    .as_ref()
                    .filter(|_| !snapping::bypass_held(&keys))
                    .and_then(|(entity, _)| walls.get(wholes.of(*entity)).ok())
                    .and_then(|w| Some((w.2.arc()?.0, w.2.elevation)));
                let hit = first.map(|(_, hit)| hit.point).or_else(|| {
                    let d = ray.intersect_plane(Vec3::ZERO, InfinitePlane3d::new(Vec3::Y))?;
                    Some(ray.get_point(d))
                });
                if let Some(p) = hit {
                    let (at, y) = match arc {
                        Some((c, y)) => (c, y),
                        None => (Vec2::new(snap(p.x), snap(p.z)), p.y),
                    };
                    edit.readout = Some(if arc.is_some() {
                        format!(
                            "Click: centre of this curved wall ({:.2}, {:.2})",
                            at.x, at.y
                        )
                    } else {
                        format!("Click: centre here ({:.2}, {:.2})", at.x, at.y)
                    });
                    for d in [Vec3::X, Vec3::Z] {
                        edit.marks.push([
                            Vec3::new(at.x, y, at.y) - d * 0.3,
                            Vec3::new(at.x, y, at.y) + d * 0.3,
                        ]);
                    }
                    if pressed {
                        edit.settings.centre = Some(at);
                    }
                }
            }
            ArrayMode::Wall => {
                let is_object = |entity| pickable.contains(wholes.of(entity));
                let settings = MeshRayCastSettings::default()
                    .with_filter(&is_object)
                    .always_early_exit();
                if let Some((entity, _)) = ray_cast.cast_ray(ray, &settings).first()
                    && let Ok((_, id, wall, _)) = walls.get(wholes.of(*entity))
                {
                    edit.readout = Some(format!(
                        "Click: follow this wall ({:.2} m)",
                        wall.path_length()
                    ));
                    let y = wall.elevation + 0.02;
                    for pair in wall.polyline().windows(2) {
                        edit.marks.push([
                            Vec3::new(pair[0].x, y, pair[0].y),
                            Vec3::new(pair[1].x, y, pair[1].y),
                        ]);
                    }
                    if pressed {
                        edit.settings.path = Some(*id);
                    }
                } else {
                    edit.readout = Some("Click a wall to follow".into());
                }
            }
        }
    }

    // What the copies will be.
    if edit.selected > 0 {
        let whole: Vec<_> = roots.iter().flat_map(|root| drawn.under(*root)).collect();
        for move_ in moves.iter().take(crate::ghost::MAX_SHAPES) {
            let place = move_.to_matrix();
            edit.ghosts.extend(whole.iter().map(|(mesh, at)| {
                Piece::Shared(mesh.clone(), Transform::from_matrix(place * at.to_matrix()))
            }));
        }
    }
    match edit.settings.mode {
        ArrayMode::Ring => {
            let c = edit.settings.centre.unwrap_or(centre);
            let c3 = Vec3::new(c.x, base, c.y);
            for d in [Vec3::X, Vec3::Z] {
                edit.marks.push([c3 - d * 0.5, c3 + d * 0.5]);
            }
            edit.marks.push([c3, Vec3::new(centre.x, base, centre.y)]);
        }
        ArrayMode::Wall => {
            if let (Some(path), Some(w)) = (&path, path_wall) {
                let y = w.2.elevation + 0.02;
                for pair in path.windows(2) {
                    edit.marks.push([
                        Vec3::new(pair[0].x, y, pair[0].y),
                        Vec3::new(pair[1].x, y, pair[1].y),
                    ]);
                }
            }
        }
        ArrayMode::Line => {}
    }

    if !std::mem::take(&mut edit.apply) {
        return;
    }
    if roots.is_empty() {
        edit.note = Some("Select objects to repeat first".into());
        return;
    }
    if moves.is_empty() {
        edit.note = Some(
            match edit.settings.mode {
                ArrayMode::Line => "Set a step first: drag in the view",
                ArrayMode::Ring => "Set a turn or a rise first",
                ArrayMode::Wall if path.is_none() => "Click a wall to follow first",
                ArrayMode::Wall => "No room along this wall: shorter spacing, or the other way",
            }
            .into(),
        );
        return;
    }
    let mut snapshots = Vec::new();
    for root in &roots {
        history::snapshot_tree(*root, &objects, &mut snapshots);
    }
    let mut worlds = HashMap::new();
    for root in &roots {
        if let (Ok(item), Ok(global)) = (objects.get(*root), globals.get(*root)) {
            let parent = parents
                .get(*root)
                .ok()
                .and_then(|c| globals.get(c.parent()).ok().copied());
            worlds.insert(*item.id, (global.compute_transform(), parent));
        }
    }
    let (made, left_out) = copies(&snapshots, &moves, &worlds, &mut || ids.next());
    if made.is_empty() {
        edit.note = Some("Nothing here can be repeated".into());
        return;
    }
    let existing: HashMap<ObjectId, Entity> = all_ids.iter().map(|(e, id)| (*id, e)).collect();
    let new_ids: HashSet<ObjectId> = made.iter().map(|c| c.id).collect();
    let mut spawned = HashMap::new();
    for copy in &made {
        let entity = history::spawn_snapshot(&mut commands, copy, &mut spawned, &existing);
        if copy.parent.is_none_or(|p| !new_ids.contains(&p)) {
            commands.entity(entity).insert(counter.next());
        }
    }
    let label = format!(
        "Repeat {} × {}",
        moves.len(),
        match roots.len() {
            1 => "object".to_owned(),
            n => format!("{n} objects"),
        }
    );
    history.record(Transaction::new(label, vec![Change::Create(made)]));
    edit.note = Some(format!(
        "Made {} {}; the whole set is selected{}",
        moves.len(),
        if moves.len() == 1 { "copy" } else { "copies" },
        if left_out > 0 {
            "; a roof, floor or ceiling whose walls are not all selected was left out"
        } else {
            ""
        }
    ));
}

fn draw_preview(
    edit: Res<ArrayEdit>,
    tool: Res<EditorTool>,
    mut gizmos: Gizmos<ArrayGizmos>,
    mut ghosts: ResMut<Ghosts>,
) {
    if *tool != EditorTool::Array {
        return;
    }
    if !edit.ghosts.is_empty() {
        ghosts.show("array", Fit::Ready, edit.ghosts.clone());
    }
    for [a, b] in &edit.marks {
        gizmos.line(*a, *b, Color::srgb(1.0, 0.62, 0.2));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::surfaces::Surface;

    fn snapshot(id: u64) -> ObjectSnapshot {
        ObjectSnapshot {
            id: ObjectId(id),
            name: None,
            transform: Transform::IDENTITY,
            mesh: None,
            material: None,
            parent: None,
            wall: None,
            panels: None,
            surface: None,
            instance: None,
            mass: None,
            fixture: None,
            fence: None,
            cloth: None,
            materials: None,
            auto_uv: None,
            placement: None,
            group: false,
            light: None,
            camera: None,
            smart_array: None,
        }
    }

    fn roof_on(source: Vec<ObjectId>) -> Surface {
        Surface {
            level: 0,
            source,
            polygon: vec![],
            ceiling: false,
            roof: true,
            profile: default(),
            thickness: 0.2,
            elevation: 0.,
            parts: default(),
            form: default(),
            holes: vec![],
        }
    }

    fn counter() -> impl FnMut() -> ObjectId {
        let mut next = 100;
        move || {
            next += 1;
            ObjectId(next)
        }
    }

    #[test]
    fn a_line_makes_count_copies_a_step_apart() {
        let s = ArraySettings {
            count: 4,
            step: Vec3::new(1.5, 0.0, 0.0),
            ..default()
        };
        let moves = placements(&s, Vec2::ZERO, None);
        assert_eq!(moves.len(), 4);
        let mut thing = snapshot(1);
        thing.transform.translation = Vec3::new(0.0, 0.0, 2.0);
        let worlds = HashMap::from([(ObjectId(1), (thing.transform, None))]);
        let (made, left_out) = copies(&[thing], &moves, &worlds, &mut counter());
        assert_eq!((made.len(), left_out), (4, 0));
        assert!((made[3].transform.translation - Vec3::new(6.0, 0.0, 2.0)).length() < 1e-5);
    }

    #[test]
    fn a_ring_of_walls_takes_its_roof_along() {
        // A closed square of walls with a roof on them.
        let corners = [
            Vec2::new(4., -1.),
            Vec2::new(6., -1.),
            Vec2::new(6., 1.),
            Vec2::new(4., 1.),
        ];
        let mut snapshots: Vec<ObjectSnapshot> = (0..4)
            .map(|k| {
                let mut s = snapshot(k as u64 + 1);
                s.wall = Some(Wall {
                    start: corners[k],
                    end: corners[(k + 1) % 4],
                    ..Wall::default()
                });
                s
            })
            .collect();
        let mut roof = snapshot(5);
        roof.surface = Some(roof_on((1..=4).map(ObjectId).collect()));
        snapshots.push(roof);
        let s = ArraySettings {
            mode: ArrayMode::Ring,
            count: 3,
            centre: Some(Vec2::ZERO),
            angle: 90.0,
            ..default()
        };
        let moves = placements(&s, Vec2::new(5., 0.), None);
        let (made, left_out) = copies(&snapshots, &moves, &HashMap::new(), &mut counter());
        assert_eq!((made.len(), left_out), (15, 0));
        for copy in made.chunks(5) {
            let walls: Vec<ObjectId> = copy[..4].iter().map(|c| c.id).collect();
            let mut sorted = walls.clone();
            sorted.sort();
            assert_eq!(copy[4].surface.as_ref().unwrap().source, sorted);
            for (k, c) in copy[..4].iter().enumerate() {
                let w = c.wall.unwrap();
                assert!((w.start.distance(w.end) - 2.0).abs() < 1e-4, "wall {k}");
            }
        }
        // A quarter turn counter-clockwise from above takes +X to -Z.
        let first = made[0].wall.unwrap();
        assert!(
            (first.start - Vec2::new(-1., -4.)).length() < 1e-4,
            "{first:?}"
        );
    }

    #[test]
    fn a_roof_without_all_its_walls_is_left_out() {
        let mut wall = snapshot(1);
        wall.wall = Some(Wall::default());
        let mut roof = snapshot(2);
        roof.surface = Some(roof_on(vec![ObjectId(1), ObjectId(9)]));
        let moves = [Transform::from_xyz(3.0, 0.0, 0.0)];
        let (made, left_out) = copies(&[wall, roof], &moves, &HashMap::new(), &mut counter());
        assert_eq!((made.len(), left_out), (1, 1));
        assert!((made[0].wall.unwrap().start - Vec2::new(3.0, 0.0)).length() < 1e-5);
    }

    #[test]
    fn a_drawn_floor_moves_its_polygon() {
        let mut floor = snapshot(1);
        floor.surface = Some(crate::surfaces::Surface {
            source: vec![],
            polygon: vec![Vec2::ZERO, Vec2::X, Vec2::ONE],
            roof: false,
            ..roof_on(vec![])
        });
        let s = ArraySettings {
            mode: ArrayMode::Ring,
            count: 1,
            centre: Some(Vec2::ZERO),
            angle: 180.0,
            rise: 3.0,
            ..default()
        };
        let moves = placements(&s, Vec2::ZERO, None);
        let (made, _) = copies(&[floor], &moves, &HashMap::new(), &mut counter());
        let surface = made[0].surface.as_ref().unwrap();
        assert!((surface.polygon[2] - Vec2::new(-1., -1.)).length() < 1e-5);
        assert!((surface.elevation - 3.0).abs() < 1e-5);
        assert_eq!(made[0].transform, Transform::IDENTITY);
    }

    #[test]
    fn copies_along_a_curved_wall_turn_with_it() {
        // A half circle of radius 5 around the origin, from (5, 0) to (-5, 0).
        let mut wall = Wall {
            start: Vec2::new(5., 0.),
            end: Vec2::new(-5., 0.),
            segments: 24,
            ..Wall::default()
        };
        wall.bulge = 5.0;
        let path = wall.polyline();
        let s = ArraySettings {
            mode: ArrayMode::Wall,
            spacing: 1.0,
            fill: true,
            ..default()
        };
        // Something standing just inside the wall's start.
        let moves = placements(&s, Vec2::new(4.5, 0.0), Some(&path));
        let length = path_length(&path);
        assert_eq!(moves.len(), (length / 1.0).floor() as usize);
        for m in &moves {
            // The copy keeps its distance from the curve's centre, and turns
            // with the curve: what stood on a radius stays on one.
            let p = m.transform_point(Vec3::new(4.5, 0.0, 0.0)).xz();
            let q = m.transform_point(Vec3::new(5.0, 0.0, 0.0)).xz();
            assert!((p.length() - 4.5).abs() < 0.02, "{p}");
            assert!(p.normalize().distance(q.normalize()) < 0.003, "{p} {q}");
        }
        let s = ArraySettings {
            fill: false,
            count: 2,
            ..s
        };
        assert_eq!(placements(&s, Vec2::new(4.5, 0.0), Some(&path)).len(), 2);
    }
}
