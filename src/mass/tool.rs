//! The Mass tool (M). Drag on the floor to draw a block, or from a centre
//! to draw a prism. Drag a face to push/pull it (1), extrude it (2), inset
//! it (3) or taper it (4); a click picks a face for typed amounts. Walls
//! work too: push/pull sets their height, thickness or length, extrude
//! grows a new part from them. Inset and loop cut (6 or Ctrl+R) create
//! editable wall panels. Snaps to the grid; Ctrl snaps nothing; Esc
//! cancels the drag, then drops the pick, then leaves.

use bevy::picking::mesh_picking::ray_cast::{MeshRayCast, MeshRayCastSettings};
use bevy::prelude::*;
use bevy::window::PrimaryWindow;
use bevy_egui::input::EguiWantsInput;

use super::panels::{PanelEdit, WallPanels, WallSurface};
use super::walls::{Growth, WallPart, classify, growth, pushed};
use super::{
    Mass, MassMesh,
    design::{self, Action, Desk},
};
use crate::camera::{ViewportCamera, ViewportRegion};
use crate::history::{Change, History, HistoryRequest, ObjectSnapshot, Transaction};
use crate::scene::{Ground, ObjectId, ObjectIds};
use crate::snapping::{self, Snapping};
use crate::walls::{EditorTool, Wall, WallDefaults, WallEdit, WallInputSystems, plan_hit};

pub struct MassToolPlugin;

impl Plugin for MassToolPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<MassDefaults>()
            .init_resource::<MassEdit>()
            .insert_gizmo_config(
                MassGizmos,
                GizmoConfig {
                    line: GizmoLineConfig {
                        width: 2.0,
                        ..default()
                    },
                    depth_bias: -0.005,
                    ..default()
                },
            )
            .add_systems(Update, mass_tool.in_set(WallInputSystems))
            .add_systems(
                PostUpdate,
                draw_guides
                    .after(super::rebuild)
                    .after(crate::walls::rebuild_walls),
            );
    }
}

#[derive(Default, Reflect, GizmoConfigGroup)]
struct MassGizmos;

/// How a new mass is drawn.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MassShape {
    /// Corner to corner; Shift keeps it square.
    #[default]
    Block,
    /// Centre to first corner.
    Prism,
    /// A straight flight: from its foot toward its top.
    Stair,
    /// A spiral stair: from its centre out to its edge.
    Spiral,
    /// An ornament, of the kind set in [`MassDefaults::ornament`].
    Ornament,
}

/// What dragging a face does.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MassOp {
    #[default]
    PushPull,
    Extrude,
    Inset,
    Taper,
    /// Chamfer or round the edge nearest the cursor.
    Bevel,
    /// Cut across a ring of four-sided faces.
    LoopCut,
}

impl MassOp {
    pub const ALL: [MassOp; 6] = [
        MassOp::PushPull,
        MassOp::Extrude,
        MassOp::Inset,
        MassOp::Taper,
        MassOp::Bevel,
        MassOp::LoopCut,
    ];

    /// Whether it works on the edge nearest the cursor rather than a face.
    pub fn on_edges(self) -> bool {
        matches!(self, Self::Bevel | Self::LoopCut)
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::PushPull => "Push/Pull",
            Self::Extrude => "Extrude",
            Self::Inset => "Inset",
            Self::Taper => "Taper",
            Self::Bevel => "Bevel",
            Self::LoopCut => "Loop cut",
        }
    }

    fn verb(self) -> &'static str {
        match self {
            Self::PushPull => "Push/pull face",
            Self::Extrude => "Extrude face",
            Self::Inset => "Inset face",
            Self::Taper => "Taper face",
            Self::Bevel => "Bevel edge",
            Self::LoopCut => "Loop cut",
        }
    }

    fn key(self) -> KeyCode {
        match self {
            Self::PushPull => KeyCode::Digit1,
            Self::Extrude => KeyCode::Digit2,
            Self::Inset => KeyCode::Digit3,
            Self::Taper => KeyCode::Digit4,
            Self::Bevel => KeyCode::Digit5,
            Self::LoopCut => KeyCode::Digit6,
        }
    }
}

#[derive(Resource, Clone, Copy, Debug, PartialEq)]
pub struct MassDefaults {
    pub shape: MassShape,
    pub inspect: bool,
    pub sides: u32,
    pub height: f32,
    pub op: MassOp,
    /// Typed amounts for the picked face.
    pub distance: f32,
    pub inset: f32,
    pub factor: f32,
    /// Bevel width (m) and its strips: one is a chamfer, more round it.
    pub bevel: f32,
    pub segments: u32,
    /// Loop cuts made at once; one follows the cursor, more share the
    /// edge evenly.
    pub cuts: u32,
    /// Settings of new stairs; their rise fits the storey.
    pub stair: crate::stairs::Stair,
    /// Settings of the next ornament.
    pub ornament: crate::ornament::Ornament,
    /// Its height above the level's floor.
    pub lift: f32,
}

impl Default for MassDefaults {
    fn default() -> Self {
        Self {
            shape: MassShape::Block,
            inspect: false,
            sides: 8,
            height: 3.0,
            op: MassOp::PushPull,
            distance: 1.0,
            inset: 0.25,
            factor: 0.5,
            bevel: 0.2,
            segments: 1,
            cuts: 1,
            stair: crate::stairs::Stair::default(),
            ornament: crate::ornament::OrnamentKind::Vault.part(),
            lift: 4.0,
        }
    }
}

impl MassDefaults {
    pub fn amount(&self, op: MassOp) -> f32 {
        match op {
            MassOp::PushPull | MassOp::Extrude => self.distance,
            MassOp::Inset => self.inset,
            MassOp::Taper => self.factor,
            MassOp::Bevel => self.bevel,
            MassOp::LoopCut => self.cuts as f32,
        }
    }

    /// Where loop cuts cross an edge, as fractions from its first end:
    /// one at `at` (snapped to `step` meters of the edge's `length`), or
    /// several sharing it evenly.
    fn cut_fractions(&self, at: f32, length: f32, step: Option<f32>) -> Vec<f32> {
        let cuts = self.cuts.clamp(1, 32);
        if cuts > 1 {
            return (1..=cuts).map(|k| k as f32 / (cuts + 1) as f32).collect();
        }
        let mut d = at * length;
        if let Some(step) = step {
            d = snapping::snap(d, step);
        }
        let margin = (super::ops::MIN_SIZE * 2.0 / length.max(1e-6)).min(0.5);
        vec![(d / length.max(1e-6)).clamp(margin, 1.0 - margin)]
    }

    /// A stair drawn from `start` to `end` on a storey `height` tall: its
    /// foot (a spiral's centre), its turn about +Y and its settings. A click
    /// keeps the bar's sizes and faces +Z; angles snap to 15° unless `free`.
    fn stair_from(
        &self,
        start: Vec2,
        end: Vec2,
        height: f32,
        free: bool,
    ) -> (Vec2, f32, crate::stairs::Stair) {
        use crate::stairs::{NEWEL, Stair, StairKind, steps_for};
        let mut stair = Stair {
            height,
            steps: steps_for(height),
            ..self.stair
        };
        let d = end - start;
        let snap_angle = |a: f32| {
            if free {
                a
            } else {
                let step = 15f32.to_radians();
                (a / step).round() * step
            }
        };
        let mut turn = 0.0;
        if self.shape == MassShape::Spiral {
            stair.kind = StairKind::Spiral;
            if d.length() >= 0.3 {
                let width = d.length() - NEWEL;
                stair.width = if free {
                    width
                } else {
                    snapping::snap(width, 0.05)
                }
                .max(0.3);
            }
            if d.length() >= 0.05 {
                // The first step starts toward the cursor.
                turn = snap_angle((-d.y).atan2(d.x));
            }
        } else {
            stair.kind = StairKind::Straight;
            if d.length() >= 0.3 {
                let tread = d.length() / stair.steps as f32;
                stair.tread = if free {
                    tread
                } else {
                    snapping::snap(tread, 0.01)
                }
                .clamp(0.12, 0.8);
                // Its own +Z toward the cursor.
                turn = snap_angle(d.x.atan2(d.y));
            }
        }
        (start, turn, stair)
    }

    /// The plan centre and local footprint of a block or prism dragged
    /// from `start` to `end`.
    fn sketch(&self, start: Vec2, end: Vec2, square: bool) -> Option<(Vec2, Vec<Vec2>)> {
        match self.shape {
            MassShape::Block => {
                let mut d = end - start;
                if square {
                    let side = d.x.abs().max(d.y.abs());
                    d = Vec2::new(side.copysign(d.x), side.copysign(d.y));
                }
                let half = d.abs() * 0.5;
                (half.min_element() >= 0.025).then(|| {
                    (
                        start + d * 0.5,
                        vec![
                            Vec2::new(-half.x, -half.y),
                            Vec2::new(half.x, -half.y),
                            Vec2::new(half.x, half.y),
                            Vec2::new(-half.x, half.y),
                        ],
                    )
                })
            }
            MassShape::Prism => {
                let d = end - start;
                let radius = d.length();
                let sides = self.sides.clamp(3, 64);
                (radius >= 0.05).then(|| {
                    let angle = d.y.atan2(d.x);
                    let points = (0..sides)
                        .map(|i| {
                            Vec2::from_angle(
                                angle + std::f32::consts::TAU * i as f32 / sides as f32,
                            ) * radius
                        })
                        .collect();
                    (start, points)
                })
            }
            MassShape::Stair | MassShape::Spiral | MassShape::Ornament => None,
        }
    }
}

/// An edge of a mass face: its two vertices in the face's loop order,
/// where along it the cursor is, and where loop cuts would cross it.
#[derive(Clone, Debug, PartialEq)]
pub struct EdgePick {
    pub face: FaceRef,
    pub a: u32,
    pub b: u32,
    pub cuts: Vec<f32>,
}

/// One face of one mass.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FaceRef {
    pub entity: Entity,
    pub face: usize,
}

/// One face of one wall.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WallFace {
    pub entity: Entity,
    pub id: ObjectId,
    pub part: WallPart,
    pub panel: Option<usize>,
}

impl WallFace {
    fn panel_for(self, op: MassOp, surface: &WallSurface) -> Option<usize> {
        let f = self.panel?;
        let split = *surface.split.get(f)?;
        (op == MassOp::Inset || (split && matches!(op, MassOp::PushPull | MassOp::Extrude)))
            .then_some(f)
    }
}

fn set_panels(
    commands: &mut Commands,
    history: Option<&mut History>,
    face: WallFace,
    op: MassOp,
    before: &WallPanels,
    after: WallPanels,
) {
    if let Some(history) = history
        && before != &after
    {
        history.record(Transaction::new(
            op.verb(),
            vec![Change::WallPanels {
                id: face.id,
                before: before.clone(),
                after: after.clone(),
            }],
        ));
    }
    commands.entity(face.entity).insert(after);
}

/// A face the tool works on: of a mass, or of a wall.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    Mass(FaceRef),
    Wall(WallFace),
}

#[derive(Resource, Default)]
pub struct MassEdit {
    pub hover: Option<Target>,
    /// The face typed amounts apply to.
    pub picked: Option<Target>,
    /// Live measure of the drag, or a note on the hovered face.
    pub readout: Option<String>,
    /// A typed operation from the bar, for the picked face.
    pub request: Option<MassOp>,
    /// The edge under the cursor, for bevel and loop cut, and the edge last
    /// clicked, for typed amounts.
    pub edge: Option<EdgePick>,
    pub picked_edge: Option<EdgePick>,
    wall_loop: Option<super::panels::WallLoop>,
    /// Where the hovered wall was hit, and its outward direction there.
    wall_hit: Option<(Vec3, Vec3)>,
    ground: Option<Vec2>,
    draw: Option<Vec2>,
    end: Option<Vec2>,
    sketch: Option<(Vec2, Vec<Vec2>)>,
    drag: Option<Drag>,
}

impl MassEdit {
    /// Whether a block is being drawn or a face dragged.
    pub fn busy(&self) -> bool {
        self.drag.is_some() || self.draw.is_some()
    }
}

enum Gesture {
    /// A mass face, from the mass as it was at the press. `scale` is world
    /// meters per local meter along the normal.
    Face {
        face: FaceRef,
        before: Mass,
        scale: f32,
    },
    /// A mass edge being bevelled, from the mass as it was at the press.
    /// `scale` is world meters per local meter.
    Edge {
        edge: EdgePick,
        before: Mass,
        scale: f32,
        /// Whether the edge takes a bevel at all (flat edges don't).
        bevels: bool,
    },
    /// A wall's height, thickness or length, through the wall edit session
    /// so connected walls follow.
    Wall { face: WallFace, before: Wall },
    Panel {
        face: WallFace,
        index: usize,
        before: WallPanels,
        solid: Mass,
        last: f32,
    },
    /// A new mass growing out of a wall face.
    Grow {
        growth: Growth,
        level: u64,
        id: ObjectId,
        entity: Option<Entity>,
        made: Option<(Transform, Mass, usize)>,
    },
}

struct Drag {
    gesture: Gesture,
    op: MassOp,
    /// World point and unit direction the face moves along.
    origin: Vec3,
    axis: Vec3,
    /// At the press: the position along the axis (push/pull, extrude) or
    /// the distance from the centre in the face plane (inset, taper).
    start: f32,
    press: Vec2,
    metres_per_pixel: f32,
    head_on: bool,
    moved: bool,
}

fn apply(mass: &mut Mass, face: usize, op: MassOp, amount: f32) -> f32 {
    match op {
        MassOp::PushPull => mass.push_pull(face, amount),
        MassOp::Extrude => mass.extrude(face, amount),
        MassOp::Inset => mass.inset(face, amount),
        MassOp::Taper => mass.taper(face, amount),
        MassOp::Bevel | MassOp::LoopCut => 0.0,
    }
}

/// Applies an edge operation; returns the bevel width applied (local), or
/// 1 for a loop cut made, 0 when nothing changed.
fn apply_edge(mass: &mut Mass, edge: &EdgePick, op: MassOp, amount: f32, segments: u32) -> f32 {
    match op {
        MassOp::Bevel => mass.bevel(edge.a, edge.b, amount, segments),
        MassOp::LoopCut => {
            if mass.loop_cut(edge.a, edge.b, &edge.cuts) {
                1.0
            } else {
                0.0
            }
        }
        _ => 0.0,
    }
}

/// World meters per local meter of a mass (its mean scale).
fn mean_scale(world: &GlobalTransform) -> f32 {
    let s = world.compute_transform().scale.abs();
    ((s.x + s.y + s.z) / 3.0).max(1e-4)
}

// A quick chord may arrive entirely within a single frame.
fn loop_shortcut(keys: &ButtonInput<KeyCode>) -> bool {
    keys.just_pressed(KeyCode::KeyR)
        && (snapping::bypass_held(keys)
            || keys.any_just_released([KeyCode::ControlLeft, KeyCode::ControlRight]))
}

fn face_area(m: &Mass, f: usize) -> f32 {
    let ring = &m.faces[f];
    let p = |i: u32| m.vertices[i as usize] - m.vertices[ring[0] as usize];
    ring.windows(2)
        .map(|w| p(w[0]).cross(p(w[1])))
        .sum::<Vec3>()
        .length()
        * 0.5
}

/// Where along the line (`origin`, `axis`) the ray passes closest.
fn axis_param(ray: Ray3d, origin: Vec3, axis: Vec3) -> Option<f32> {
    let d = *ray.direction;
    let w = origin - ray.origin;
    let b = axis.dot(d);
    let denominator = 1.0 - b * b;
    (denominator > 1e-4).then(|| (b * d.dot(w) - axis.dot(w)) / denominator)
}

/// How far from `origin` the ray meets the plane through it.
fn plane_radius(ray: Ray3d, origin: Vec3, normal: Vec3) -> Option<f32> {
    let denominator = ray.direction.dot(normal);
    if denominator.abs() < 1e-4 {
        return None;
    }
    let t = (origin - ray.origin).dot(normal) / denominator;
    (t > 0.0).then(|| (ray.origin + *ray.direction * t - origin).length())
}

type MassItem<'a> = (
    &'a ObjectId,
    &'a mut Mass,
    &'a GlobalTransform,
    Option<&'a MassMesh>,
);

type WallItem<'a> = (Entity, &'a ObjectId, &'a Wall);

/// The walls of `level`, as wall layouts take them.
fn level_walls(walls: &Query<WallItem>, level: u64) -> Vec<(ObjectId, Wall)> {
    walls
        .iter()
        .filter(|(_, _, w)| w.level == level)
        .map(|(_, id, w)| (*id, *w))
        .collect()
}

/// How a new part grows out of a wall face, if it can.
fn wall_growth(walls: &Query<WallItem>, face: WallFace) -> Option<(Growth, u64)> {
    let (_, _, wall) = walls.get(face.entity).ok()?;
    let scene = level_walls(walls, wall.level);
    let index = scene.iter().position(|(id, _)| *id == face.id)?;
    Some((growth(&scene, index, face.part)?, wall.level))
}

fn part_name(id: ObjectId) -> Name {
    Name::new(format!("Part {}", id.0))
}

/// What the active operation does to a wall face, shown on hover.
fn wall_note(op: MassOp, wall: &Wall, part: WallPart) -> String {
    match op {
        MassOp::PushPull => match part.measure(wall) {
            Some((name, value)) => format!("{name} {value:.3} m"),
            None if part == WallPart::Bottom => "Pull the top to change the height".to_owned(),
            None => "A curved wall's ends don't stretch".to_owned(),
        },
        MassOp::Extrude => match part {
            WallPart::Bottom => "Extrude from the top or a side".to_owned(),
            WallPart::Left | WallPart::Right if wall.is_curved() => {
                "A curved side can't extrude; extrude the top".to_owned()
            }
            _ => "Drag to grow a new part".to_owned(),
        },
        MassOp::Inset | MassOp::LoopCut => "Choose a straight wall with unbroken faces".into(),
        MassOp::Taper => "Taper needs a mass face".into(),
        MassOp::Bevel => "Use Edge (B) to bevel a wall".into(),
    }
}

/// Puts back what a drag changed.
fn abandon(
    drag: Drag,
    masses: &mut Query<MassItem>,
    wall_edit: &mut WallEdit,
    commands: &mut Commands,
) {
    match drag.gesture {
        Gesture::Face { face, before, .. }
        | Gesture::Edge {
            edge: EdgePick { face, .. },
            before,
            ..
        } => {
            if let Ok((_, mut mass, ..)) = masses.get_mut(face.entity) {
                if *mass != before {
                    *mass = before;
                }
            }
        }
        Gesture::Wall { .. } => wall_edit.cancel(),
        Gesture::Panel {
            face, before, last, ..
        } => {
            if last != 0. {
                commands.entity(face.entity).insert(before);
            }
        }
        Gesture::Grow {
            entity: Some(entity),
            ..
        } => commands.entity(entity).despawn(),
        Gesture::Grow { .. } => {}
    }
}

#[allow(clippy::too_many_arguments)]
fn mass_tool(
    mut commands: Commands,
    mouse: Res<ButtonInput<MouseButton>>,
    keys: Res<ButtonInput<KeyCode>>,
    egui_input: Res<EguiWantsInput>,
    region: Res<ViewportRegion>,
    mut tool: ResMut<EditorTool>,
    mut defaults: ResMut<MassDefaults>,
    mut edit: ResMut<MassEdit>,
    (floor, mut wall_edit, walls, frames, levels, surfaces, visibility): (
        Res<WallDefaults>,
        ResMut<WallEdit>,
        Query<WallItem>,
        Query<&crate::walls::openings::OpeningFrame>,
        Res<crate::levels::Levels>,
        Query<(&WallSurface, Option<&WallPanels>)>,
        Query<&InheritedVisibility, With<Wall>>,
    ),
    (snapping, mut history, mut ids, mut history_requests): (
        Res<Snapping>,
        ResMut<History>,
        ResMut<ObjectIds>,
        MessageReader<HistoryRequest>,
    ),
    (window, mut events, mut position, mut desk): (
        Single<(Entity, &Window), With<PrimaryWindow>>,
        MessageReader<bevy::window::WindowEvent>,
        Local<Option<Vec2>>,
        ResMut<Desk>,
    ),
    camera: Single<(&Camera, &GlobalTransform), With<ViewportCamera>>,
    mut ray_cast: MeshRayCast,
    objects: Query<(), (With<ObjectId>, Without<Ground>)>,
    mut masses: Query<MassItem>,
) {
    let (window_id, window) = *window;
    let buttons = crate::selection::pointer_buttons(window_id, &mut position, events.read());
    let typing = egui_input.wants_any_keyboard_input();
    let ctrl = keys.any_pressed([KeyCode::ControlLeft, KeyCode::ControlRight]);
    if keys.just_pressed(KeyCode::KeyM) && !typing && !ctrl {
        *tool = if *tool == EditorTool::Mass {
            EditorTool::Select
        } else {
            EditorTool::Mass
        };
    }
    if loop_shortcut(&keys)
        && !mouse.pressed(MouseButton::Right)
        && !typing
        && !edit.busy()
        && matches!(*tool, EditorTool::Select | EditorTool::Mass)
    {
        tool.set_if_neq(EditorTool::Mass);
        defaults.inspect = false;
        defaults.op = MassOp::LoopCut;
    }
    // Undo/redo or a tool change ends any gesture and puts it back.
    let history_changed = history_requests.read().count() > 0;
    if history_changed && matches!(edit.picked, Some(Target::Wall(_))) {
        // A replay can give the same face number to a different panel.
        edit.picked = None;
        edit.request = None;
    }
    if history_changed || tool.is_changed() || *tool != EditorTool::Mass {
        if let Some(drag) = edit.drag.take() {
            abandon(drag, &mut masses, &mut wall_edit, &mut commands);
        }
        edit.draw = None;
        edit.picked_edge = None;
    }
    edit.hover = None;
    edit.edge = None;
    edit.wall_loop = None;
    edit.wall_hit = None;
    edit.ground = None;
    edit.readout = None;
    edit.sketch = None;
    if *tool != EditorTool::Mass {
        edit.picked = None;
        edit.request = None;
        desk.action = None;
        return;
    }
    let still_there = match edit.picked {
        Some(Target::Mass(face)) => masses
            .get(face.entity)
            .is_ok_and(|(_, mass, ..)| face.face < mass.faces.len()),
        Some(Target::Wall(face)) => {
            walls.contains(face.entity)
                && face.panel.is_none_or(|f| {
                    surfaces
                        .get(face.entity)
                        .is_ok_and(|(s, _)| f < s.solid.faces.len())
                })
        }
        None => true,
    };
    if !still_there {
        edit.picked = None;
    }
    if !typing && edit.drag.is_none() {
        if keys.just_pressed(KeyCode::KeyI) {
            defaults.inspect = !defaults.inspect;
        }
        for op in MassOp::ALL {
            if keys.just_pressed(op.key()) {
                defaults.inspect = false;
                defaults.op = op;
            }
        }
    }
    if keys.just_pressed(KeyCode::Escape) && !typing {
        if let Some(drag) = edit.drag.take() {
            abandon(drag, &mut masses, &mut wall_edit, &mut commands);
        } else if edit.draw.take().is_none() && edit.picked.take().is_none() {
            *tool = EditorTool::Select;
        }
        return;
    }

    if let Some(action) = desk.action.take()
        && !edit.busy()
    {
        desk.note.clear();
        if matches!(action, Action::Create) {
            let id = ids.next();
            let transform = Transform::from_xyz(desk.origin.x, floor.elevation, desk.origin.y);
            let mass = desk.house.build(floor.level);
            let name = Name::new(format!("Townhouse {}", id.0));
            desk.frame = Some(design::bounds(&mass, &GlobalTransform::from(transform)));
            let entity = commands
                .spawn((id, name.clone(), mass.clone(), transform))
                .id();
            edit.picked = Some(Target::Mass(FaceRef { entity, face: 0 }));
            history.record(Transaction::new(
                "Add townhouse",
                vec![Change::Create(vec![ObjectSnapshot {
                    id,
                    name: Some(name),
                    mass: Some(mass),
                    transform,
                    ..default()
                }])],
            ));
            return;
        }
        if let Some(Target::Mass(f)) = edit.picked
            && let Ok((id, mut mass, world, _)) = masses.get_mut(f.entity)
        {
            if matches!(action, Action::Frame) {
                desk.frame = Some(design::bounds(&mass, world));
                return;
            }
            let before = mass.clone();
            let mut after = before.clone();
            after.free();
            let label = match action {
                Action::Divide if after.divide(f.face, desk.cols, desk.rows).is_some() => {
                    "Divide face"
                }
                Action::Panels
                    if after.panels(f.face, desk.cols, desk.rows, desk.ratio, desk.depth) =>
                {
                    "Recess panels"
                }
                Action::Update if mass.design.is_some() => {
                    after = desk.house.build(mass.level);
                    edit.picked = Some(Target::Mass(FaceRef {
                        entity: f.entity,
                        face: 0,
                    }));
                    "Update townhouse"
                }
                _ => {
                    desk.note =
                        "Choose a larger rectangular face. Recesses need a vertical face.".into();
                    return;
                }
            };
            if before != after {
                *mass = after.clone();
                history.record(Transaction::new(
                    label,
                    vec![Change::Mass {
                        id: *id,
                        before,
                        after,
                    }],
                ));
            }
        }
        return;
    }

    // A typed amount from the bar, applied to the picked face.
    if let Some(op) = edit.request.take()
        && !defaults.inspect
        && let Some(target) = edit.picked
    {
        let amount = defaults.amount(op);
        match target {
            Target::Mass(face) if op.on_edges() => {
                if let Some(edge) = edit.picked_edge.clone().filter(|e| e.face == face)
                    && let Ok((id, mut mass, world, _)) = masses.get_mut(face.entity)
                {
                    let scale = mean_scale(world);
                    let mut edge = edge;
                    if op == MassOp::LoopCut {
                        edge.cuts = defaults.cut_fractions(0.5, 1.0, None);
                    }
                    let before = mass.clone();
                    let mut after = before.clone();
                    let applied =
                        apply_edge(&mut after, &edge, op, amount / scale, defaults.segments);
                    desk.note = if applied == 0.0 {
                        "This edge can't take it: click an edge of the mass first".into()
                    } else if op == MassOp::Bevel && (applied * scale - amount).abs() > 1e-4 {
                        format!("Limited to {:.3}", applied * scale)
                    } else {
                        String::new()
                    };
                    if after != before {
                        after.free();
                        *mass = after.clone();
                        edit.picked_edge = None;
                        history.record(Transaction::new(
                            op.verb(),
                            vec![Change::Mass {
                                id: *id,
                                before,
                                after,
                            }],
                        ));
                    }
                } else {
                    desk.note = "Click an edge of the mass first".into();
                }
            }
            Target::Mass(face) => {
                if let Ok((id, mut mass, world, _)) = masses.get_mut(face.entity) {
                    let before = mass.clone();
                    let mut after = before.clone();
                    let scale = if op == MassOp::Inset {
                        1.
                    } else {
                        world
                            .affine()
                            .transform_vector3(mass.normal(face.face))
                            .length()
                            .max(1e-4)
                    };
                    let requested = if op == MassOp::Taper {
                        amount
                    } else {
                        amount / scale
                    };
                    let applied = if op == MassOp::Inset {
                        after.inset_world(face.face, requested, world)
                    } else {
                        apply(&mut after, face.face, op, requested)
                    };
                    desk.note = if (requested - applied).abs() > 1e-4 {
                        format!(
                            "Limited to {:.3}",
                            if op == MassOp::Taper {
                                applied
                            } else {
                                applied * scale
                            }
                        )
                    } else {
                        String::new()
                    };
                    if after != before {
                        after.free();
                        *mass = after.clone();
                        history.record(Transaction::new(
                            op.verb(),
                            vec![Change::Mass {
                                id: *id,
                                before,
                                after,
                            }],
                        ));
                    }
                }
            }
            Target::Wall(face)
                if surfaces
                    .get(face.entity)
                    .is_ok_and(|(s, _)| face.panel_for(op, s).is_some()) =>
            {
                let Ok((surface, edits)) = surfaces.get(face.entity) else {
                    return;
                };
                let Some(action) = face.panel.and_then(|f| PanelEdit::face(op, f, amount)) else {
                    return;
                };
                let applied = action.apply(&mut surface.solid.clone());
                desk.note = if (applied - amount).abs() > 1e-4 {
                    format!("Limited to {applied:.3} m")
                } else {
                    String::new()
                };
                if applied != 0. {
                    let before = edits.cloned().unwrap_or_default();
                    let mut after = before.clone();
                    after.0.push(action);
                    set_panels(&mut commands, Some(&mut history), face, op, &before, after);
                }
            }
            Target::Wall(face) => match op {
                MassOp::PushPull => {
                    if let Ok((_, _, wall)) = walls.get(face.entity)
                        && let Some(after) = pushed(wall, face.part, amount)
                        && !wall_edit.is_open()
                    {
                        wall_edit.begin(level_walls(&walls, wall.level));
                        wall_edit.set(face.id, after);
                        history.record(Transaction::new("Push/pull wall", wall_edit.finish()));
                    }
                }
                MassOp::Extrude => {
                    if let Some((growth, level)) = wall_growth(&walls, face)
                        && let Some((transform, mass, cap)) = growth.mass(level, amount)
                    {
                        let id = ids.next();
                        let entity = commands
                            .spawn((part_name(id), id, mass.clone(), transform))
                            .id();
                        history.record(Transaction::new(
                            "Extrude from wall",
                            vec![Change::Create(vec![ObjectSnapshot {
                                id,
                                name: Some(part_name(id)),
                                transform,
                                mass: Some(mass),
                                ..default()
                            }])],
                        ));
                        edit.picked = Some(Target::Mass(FaceRef { entity, face: cap }));
                    }
                }
                MassOp::Inset | MassOp::Taper | MassOp::Bevel | MassOp::LoopCut => {}
            },
        }
    }

    let (camera, camera_transform) = *camera;
    let cursor = if edit.busy() {
        buttons.release
    } else {
        buttons.press
    }
    .or(window.cursor_position());
    let ray = cursor.and_then(|c| camera.viewport_to_world(camera_transform, c).ok());
    let bypass = snapping::bypass_held(&keys);
    let grid = snapping.translate_step().filter(|_| !bypass);

    // A drag follows the cursor from how things were at the press.
    if let Some(mut drag) = edit.drag.take() {
        let released = !mouse.pressed(MouseButton::Left);
        let delta = cursor.unwrap_or(drag.press) - drag.press;
        drag.moved |= delta.length() >= 4.;
        if !drag.moved || !window.focused {
            if released || !window.focused {
                abandon(drag, &mut masses, &mut wall_edit, &mut commands);
            } else {
                edit.drag = Some(drag);
            }
            return;
        }
        let along = ray
            .and_then(|r| axis_param(r, drag.origin, drag.axis))
            .unwrap_or(drag.start);
        let radius = ray
            .and_then(|r| plane_radius(r, drag.origin, drag.axis))
            .unwrap_or(drag.start);
        let mut moved = if drag.head_on {
            -delta.y * drag.metres_per_pixel
        } else {
            along - drag.start
        };
        let readout = match &mut drag.gesture {
            Gesture::Face {
                face,
                before,
                scale,
            } => {
                let Ok((id, mut mass, world, _)) = masses.get_mut(face.entity) else {
                    return;
                };
                let mut after = before.clone();
                let readout = match drag.op {
                    MassOp::PushPull | MassOp::Extrude => {
                        if let Some(step) = grid {
                            moved = snapping::snap(moved, step);
                        }
                        let applied =
                            apply(&mut after, face.face, drag.op, moved / *scale) * *scale;
                        format!("{applied:+.3} m")
                    }
                    MassOp::Inset => {
                        let mut t = delta.length() * drag.metres_per_pixel;
                        if let Some(step) = grid {
                            t = snapping::snap(t, step);
                        }
                        let applied = after.inset_world(face.face, t, world);
                        format!("Inset {applied:.3} m")
                    }
                    MassOp::Taper => {
                        let mut factor = if drag.start < drag.metres_per_pixel * 12. {
                            1. - delta.y * 0.01
                        } else {
                            radius / drag.start
                        };
                        if !bypass {
                            factor = snapping::snap(factor, 0.05);
                        }
                        if (factor - 1.0).abs() < 1e-4 {
                            "Scale 1.00×".to_owned()
                        } else {
                            format!("Scale {:.2}×", after.taper(face.face, factor))
                        }
                    }
                    // Edge operations drag as `Gesture::Edge`.
                    MassOp::Bevel | MassOp::LoopCut => String::new(),
                };
                if after != *before {
                    after.free();
                }
                if *mass != after {
                    *mass = after;
                }
                if released && *mass != *before {
                    history.record(Transaction::new(
                        drag.op.verb(),
                        vec![Change::Mass {
                            id: *id,
                            before: before.clone(),
                            after: mass.clone(),
                        }],
                    ));
                }
                Some(readout)
            }
            Gesture::Edge {
                edge,
                before,
                scale,
                bevels,
            } => {
                let Ok((id, mut mass, ..)) = masses.get_mut(edge.face.entity) else {
                    return;
                };
                let mut width = delta.length() * drag.metres_per_pixel;
                if let Some(step) = grid {
                    width = snapping::snap(width, step.min(0.05));
                }
                let mut after = before.clone();
                let applied =
                    apply_edge(&mut after, edge, drag.op, width / *scale, defaults.segments)
                        * *scale;
                if after != *before {
                    after.free();
                }
                if *mass != after {
                    *mass = after;
                }
                if released && *mass != *before {
                    history.record(Transaction::new(
                        drag.op.verb(),
                        vec![Change::Mass {
                            id: *id,
                            before: before.clone(),
                            after: mass.clone(),
                        }],
                    ));
                    // Its vertices are new now: pick the edge again to type.
                    edit.picked_edge = None;
                }
                Some(if *bevels {
                    format!("Bevel {:.3} m", applied.max(0.0))
                } else {
                    "This edge can't bevel (flat, or too short)".to_owned()
                })
            }
            Gesture::Panel {
                face,
                index,
                before,
                solid,
                last,
            } => {
                let mut amount = if drag.op == MassOp::Inset {
                    delta.length() * drag.metres_per_pixel
                } else {
                    moved
                };
                if let Some(step) = grid {
                    amount = snapping::snap(amount, step.min(0.05));
                }
                let Some(action) = PanelEdit::face(drag.op, *index, amount) else {
                    return;
                };
                let applied = action.apply(&mut solid.clone());
                if applied != *last || (released && applied != 0.) {
                    let mut after = before.clone();
                    if applied != 0. {
                        after.0.push(action);
                    }
                    set_panels(
                        &mut commands,
                        released.then_some(&mut *history),
                        *face,
                        drag.op,
                        before,
                        after,
                    );
                    *last = applied;
                }
                Some(format!("{} {applied:.3} m", drag.op.label()))
            }
            Gesture::Wall { face, before } => {
                let mut readout = None;
                if let Some((name, value)) = face.part.measure(before) {
                    let mut target = value + moved;
                    if let Some(step) = grid {
                        // Thickness in finer steps than the plan grid.
                        let step = match face.part {
                            WallPart::Left | WallPart::Right => step.min(0.05),
                            _ => step,
                        };
                        target = snapping::snap(target, step);
                    }
                    if let Some(after) = pushed(before, face.part, target - value) {
                        wall_edit.set(face.id, after);
                        let now = face.part.measure(&after).map_or(target, |m| m.1);
                        readout = Some(format!("{name} {now:.3} m"));
                    }
                }
                if released {
                    history.record(Transaction::new("Push/pull wall", wall_edit.finish()));
                }
                readout
            }
            Gesture::Grow {
                growth,
                level,
                id,
                entity,
                made,
            } => {
                if let Some(step) = grid {
                    moved = snapping::snap(moved, step);
                }
                *made = growth.mass(*level, moved);
                match (&*made, *entity) {
                    (Some((transform, mass, _)), Some(e)) => {
                        commands.entity(e).insert((mass.clone(), *transform));
                    }
                    (Some((transform, mass, _)), None) => {
                        *entity = Some(
                            commands
                                .spawn((part_name(*id), *id, mass.clone(), *transform))
                                .id(),
                        );
                    }
                    (None, Some(e)) => {
                        commands.entity(e).despawn();
                        *entity = None;
                    }
                    (None, None) => {}
                }
                if released && let (Some((transform, mass, cap)), Some(e)) = (made.clone(), *entity)
                {
                    history.record(Transaction::new(
                        "Extrude from wall",
                        vec![Change::Create(vec![ObjectSnapshot {
                            id: *id,
                            name: Some(part_name(*id)),
                            transform,
                            mass: Some(mass),
                            ..default()
                        }])],
                    ));
                    edit.picked = Some(Target::Mass(FaceRef {
                        entity: e,
                        face: cap,
                    }));
                }
                Some(format!("Extrude {:.3} m", moved.max(0.0)))
            }
        };
        edit.readout = readout;
        if !released {
            edit.drag = Some(drag);
        }
        return;
    }

    let navigating = mouse.any_pressed([MouseButton::Right, MouseButton::Middle]);
    let usable = cursor.is_some_and(|c| {
        region
            .0
            .is_some_and(|r| r.as_rect().contains(c * window.scale_factor()))
    }) && !egui_input.wants_any_pointer_input();
    let pointing = ray.filter(|_| usable && !navigating);

    // The nearest object under the cursor: a mass face or a wall face.
    let mut nearest = f32::INFINITY;
    if let Some(ray) = pointing {
        let is_object = |entity| objects.contains(entity);
        let settings = MeshRayCastSettings::default()
            .with_filter(&is_object)
            .always_early_exit();
        if let Some((entity, hit)) = ray_cast.cast_ray(ray, &settings).first() {
            nearest = hit.distance;
            if let Ok((_, mass, world, Some(cache))) = masses.get(*entity) {
                if let Some(face) = hit.triangle_index.and_then(|t| cache.face_of(t))
                    && face < mass.faces.len()
                {
                    let face = FaceRef {
                        entity: *entity,
                        face,
                    };
                    edit.hover = Some(Target::Mass(face));
                    // The edge an edge operation would work on.
                    let local = world.affine().inverse().transform_point3(hit.point);
                    if defaults.op.on_edges()
                        && !defaults.inspect
                        && let Some((a, b, at)) = mass.nearest_edge(face.face, local)
                    {
                        let length = world
                            .transform_point(mass.vertices[a as usize])
                            .distance(world.transform_point(mass.vertices[b as usize]));
                        let cuts = defaults.cut_fractions(at, length, grid);
                        let ring = (defaults.op == MassOp::LoopCut)
                            .then(|| mass.edge_ring(a, b))
                            .flatten();
                        if edit.draw.is_none() {
                            edit.readout = Some(match defaults.op {
                                MassOp::Bevel => "Drag to bevel this edge".to_owned(),
                                _ if ring.is_none() => {
                                    "Loop cuts run across four-sided faces".to_owned()
                                }
                                _ if defaults.cuts > 1 => format!("Click: {} cuts", defaults.cuts),
                                _ => format!("Click to cut  ·  {:.3} m", cuts[0] * length),
                            });
                        }
                        edit.edge = Some(EdgePick { face, a, b, cuts });
                    }
                }
            } else if frames.get(*entity).ok().is_some_and(|f| {
                f.locate(hit.point)
                    .is_some_and(|(_, t, y)| f.cut_at(t, y).is_some())
            }) {
                // A sill or a jamb is not the wall's top or end.
                if edit.draw.is_none() {
                    edit.readout =
                        Some("An opening: change it with the Opening tool (O)".to_owned());
                }
            } else if let Ok((_, id, wall)) = walls.get(*entity) {
                let (part, axis) = classify(wall, hit.point, hit.normal);
                let panel = surfaces.get(*entity).ok().and_then(|(s, _)| {
                    let f = *s.triangles.get(hit.triangle_index?)? as usize;
                    Some((f, &s.solid))
                });
                let face = WallFace {
                    entity: *entity,
                    id: *id,
                    part,
                    panel: panel.map(|(f, _)| f),
                };
                edit.hover = Some(Target::Wall(face));
                edit.wall_hit = Some((hit.point, panel.map_or(axis, |(f, m)| m.normal(f))));
                if edit.draw.is_none() {
                    let mut note = wall_note(defaults.op, wall, part);
                    if let Some((f, m)) = panel {
                        if defaults.inspect {
                            note = format!("Wall face {}  ·  {:.3} m²", f + 1, face_area(m, f));
                        } else if defaults.op == MassOp::LoopCut {
                            if let Some((a, b, at)) = m.nearest_edge(f, hit.point) {
                                let length =
                                    m.vertices[a as usize].distance(m.vertices[b as usize]);
                                let cuts = defaults.cut_fractions(at, length, grid);
                                let candidates: Vec<_> = walls
                                    .iter()
                                    .filter_map(|(id, _, w)| {
                                        if w.level != wall.level
                                            || !visibility.get(id).is_ok_and(|v| v.get())
                                        {
                                            return None;
                                        }
                                        Some((id, surfaces.get(id).ok()?.0))
                                    })
                                    .collect();
                                edit.wall_loop =
                                    super::panels::trace(*entity, a, b, &cuts, &candidates);
                                let count = edit.wall_loop.as_ref().map_or(0, |p| p.targets.len());
                                note = if count == 0 {
                                    "Choose a continuous quad strip".into()
                                } else if count > 1 {
                                    format!("{} walls  ·  Cuts {}", count, cuts.len())
                                } else if cuts.len() > 1 {
                                    format!("Click for {} cuts", cuts.len())
                                } else {
                                    format!("Click to cut  ·  {:.3} m", cuts[0] * length)
                                };
                                edit.edge = Some(EdgePick {
                                    face: FaceRef {
                                        entity: *entity,
                                        face: f,
                                    },
                                    a,
                                    b,
                                    cuts,
                                });
                            }
                        } else if defaults.op == MassOp::Inset {
                            note = "Drag to inset or click to enter width".into();
                        } else if surfaces
                            .get(*entity)
                            .is_ok_and(|(s, _)| face.panel_for(defaults.op, s).is_some())
                        {
                            note = format!("{} wall panel", defaults.op.label());
                        }
                    }
                    edit.readout = Some(note);
                }
            }
        }
        // The floor of the active level, unless something stands in front.
        let elevation = floor.elevation;
        if let Some(p) = plan_hit(ray, elevation)
            && (Vec3::new(p.x, elevation, p.y) - ray.origin).length() < nearest + 1e-3
        {
            edit.ground = Some(match grid {
                Some(step) => Vec2::new(snapping::snap(p.x, step), snapping::snap(p.y, step)),
                None => p,
            });
        }
    }

    if defaults.inspect && edit.draw.is_none() {
        if let Some(Target::Mass(f)) = edit.hover
            && let Ok((_, m, t, _)) = masses.get(f.entity)
        {
            let points = m.faces[f.face]
                .iter()
                .map(|&v| t.transform_point(m.vertices[v as usize]))
                .collect::<Vec<_>>();
            let area = points
                .windows(2)
                .map(|p| (p[0] - points[0]).cross(p[1] - points[0]))
                .sum::<Vec3>()
                .length()
                * 0.5;
            edit.readout = Some(format!("Face {}   {:.3} m²", f.face + 1, area));
        }
        if pointing.is_some() && mouse.just_pressed(MouseButton::Left) {
            edit.picked = edit.hover;
        }
        return;
    }

    // Drawing a footprint.
    if let Some(start) = edit.draw {
        if edit.ground.is_some() {
            edit.end = edit.ground;
        }
        if matches!(defaults.shape, MassShape::Stair | MassShape::Spiral) {
            let free = snapping::bypass_held(&keys);
            let (foot, turn, stair) = defaults.stair_from(
                start,
                edit.end.unwrap_or(start),
                levels.current().height,
                free,
            );
            let rotation = Quat::from_rotation_y(turn);
            let outline = stair
                .well(f32::NEG_INFINITY)
                .into_iter()
                .map(|p| (rotation * Vec3::new(p.x, 0.0, p.y)).xz())
                .collect();
            edit.sketch = Some((foot, outline));
            edit.readout = Some(match stair.kind {
                crate::stairs::StairKind::Straight => format!(
                    "{} steps  ·  rise {:.3}  ·  tread {:.3}  ·  run {:.2} m",
                    stair.steps,
                    stair.riser(),
                    stair.tread,
                    stair.run()
                ),
                crate::stairs::StairKind::Spiral => format!(
                    "R {:.2} m  ·  {} steps  ·  {:.2} turns",
                    stair.width + crate::stairs::NEWEL,
                    stair.steps,
                    stair.turns()
                ),
            });
            if mouse.pressed(MouseButton::Left) {
                return;
            }
            edit.draw = None;
            let mass = stair.build(floor.level);
            let id = ids.next();
            let kind = match stair.kind {
                crate::stairs::StairKind::Straight => "Stair",
                crate::stairs::StairKind::Spiral => "Spiral stair",
            };
            let name = Name::new(format!("{kind} {}", id.0));
            let transform =
                Transform::from_xyz(foot.x, floor.elevation, foot.y).with_rotation(rotation);
            let entity = commands
                .spawn((name.clone(), id, mass.clone(), transform))
                .id();
            edit.picked = Some(Target::Mass(FaceRef { entity, face: 0 }));
            history.record(Transaction::new(
                format!("Draw {}", kind.to_lowercase()),
                vec![Change::Create(vec![ObjectSnapshot {
                    id,
                    name: Some(name),
                    transform,
                    mass: Some(mass),
                    ..default()
                }])],
            ));
            return;
        }
        if defaults.shape == MassShape::Ornament {
            let free = snapping::bypass_held(&keys);
            let end = edit.end.unwrap_or(start);
            let (foot, turn, part) = defaults.ornament.drawn(start, end, free);
            let rotation = Quat::from_rotation_y(turn);
            let (outline, _) = part.footprint();
            edit.readout = Some(match part.kind() {
                crate::ornament::OrnamentKind::Buttress => {
                    format!("Span {:.2} m", start.distance(end))
                }
                _ => {
                    let half = outline.iter().fold(Vec2::ZERO, |m, p| m.max(p.abs()));
                    format!("{:.2} × {:.2} m", half.x * 2.0, half.y * 2.0)
                }
            });
            let outline = outline
                .into_iter()
                .map(|p| (rotation * Vec3::new(p.x, 0.0, p.y)).xz())
                .collect();
            edit.sketch = Some((foot, outline));
            if mouse.pressed(MouseButton::Left) {
                return;
            }
            edit.draw = None;
            let mass = part.build(floor.level);
            let id = ids.next();
            let name = Name::new(format!("{} {}", part.kind().label(), id.0));
            let transform = Transform::from_xyz(foot.x, floor.elevation + defaults.lift, foot.y)
                .with_rotation(rotation);
            let entity = commands
                .spawn((name.clone(), id, mass.clone(), transform))
                .id();
            edit.picked = Some(Target::Mass(FaceRef { entity, face: 0 }));
            history.record(Transaction::new(
                format!("Draw {}", part.kind().label().to_lowercase()),
                vec![Change::Create(vec![ObjectSnapshot {
                    id,
                    name: Some(name),
                    transform,
                    mass: Some(mass),
                    ..default()
                }])],
            ));
            return;
        }
        let square = keys.any_pressed([KeyCode::ShiftLeft, KeyCode::ShiftRight]);
        let sketch = edit.end.and_then(|end| defaults.sketch(start, end, square));
        edit.readout = sketch.as_ref().map(|(_, points)| match defaults.shape {
            MassShape::Block => {
                let size = (points[2] - points[0]).abs();
                format!("{:.3} × {:.3} m", size.x, size.y)
            }
            MassShape::Prism => {
                format!("R {:.3} m · {} sides", points[0].length(), points.len())
            }
            _ => String::new(),
        });
        edit.sketch = sketch.clone();
        if mouse.pressed(MouseButton::Left) {
            return;
        }
        edit.draw = None;
        let Some((centre, footprint)) = sketch else {
            return;
        };
        let mass = Mass::extruded(floor.level, &footprint, defaults.height);
        let id = ids.next();
        let kind = match defaults.shape {
            MassShape::Block => "Block",
            _ => "Prism",
        };
        let name = Name::new(format!("{kind} {}", id.0));
        let transform = Transform::from_xyz(centre.x, floor.elevation, centre.y);
        let entity = commands
            .spawn((name.clone(), id, mass.clone(), transform))
            .id();
        edit.picked = Some(Target::Mass(FaceRef { entity, face: 0 }));
        history.record(Transaction::new(
            format!("Draw {}", kind.to_lowercase()),
            vec![Change::Create(vec![ObjectSnapshot {
                id,
                name: Some(name),
                transform,
                mass: Some(mass),
                ..default()
            }])],
        ));
        return;
    }

    let Some(ray) = pointing else {
        return;
    };
    if !mouse.just_pressed(MouseButton::Left) {
        return;
    }
    let op = defaults.op;
    desk.note.clear();
    let Some(press) = cursor else {
        return;
    };
    let sensitivity = |p: Vec3| {
        let project = |q| camera.world_to_viewport(camera_transform, q).ok();
        match (project(p), project(p + camera_transform.up() * 1.)) {
            (Some(a), Some(b)) => 1. / a.distance(b).max(0.01),
            _ => 0.01,
        }
    };
    match edit.hover {
        Some(Target::Mass(target)) if op.on_edges() => {
            let Some(edge) = edit.edge.clone() else {
                return;
            };
            let Ok((id, mut mass, transform, _)) = masses.get_mut(target.entity) else {
                return;
            };
            edit.picked = Some(Target::Mass(target));
            edit.picked_edge = Some(edge.clone());
            if op == MassOp::LoopCut {
                // A click cuts at once.
                let before = mass.clone();
                let mut after = before.clone();
                if apply_edge(&mut after, &edge, op, 0.0, 0) > 0.0 {
                    after.free();
                    *mass = after.clone();
                    history.record(Transaction::new(
                        op.verb(),
                        vec![Change::Mass {
                            id: *id,
                            before,
                            after,
                        }],
                    ));
                    // The vertices moved on: a typed cut needs a new click.
                    edit.picked_edge = None;
                } else {
                    desk.note = if mass.edge_ring(edge.a, edge.b).is_some() {
                        "Too near a corner to cut there".into()
                    } else {
                        "Loop cuts run across four-sided faces".into()
                    };
                }
                return;
            }
            let mid = transform.transform_point(
                (mass.vertices[edge.a as usize] + mass.vertices[edge.b as usize]) * 0.5,
            );
            edit.drag = Some(Drag {
                press,
                metres_per_pixel: sensitivity(mid),
                head_on: false,
                moved: false,
                gesture: Gesture::Edge {
                    bevels: mass.clone().bevel(edge.a, edge.b, 1.0, 1) > 0.0,
                    edge,
                    before: mass.clone(),
                    scale: mean_scale(transform),
                },
                op,
                origin: mid,
                axis: Vec3::Y,
                start: 0.0,
            });
        }
        Some(Target::Mass(target)) => {
            let Ok((_, mass, transform, _)) = masses.get(target.entity) else {
                return;
            };
            edit.picked_edge = None;
            let centre = mass.centroid(target.face);
            let origin = transform.transform_point(centre);
            let along = transform.transform_point(centre + mass.normal(target.face)) - origin;
            let scale = along.length().max(1e-4);
            let axis = along / scale;
            let start = match op {
                MassOp::PushPull | MassOp::Extrude => axis_param(ray, origin, axis).or(Some(0.)),
                MassOp::Inset | MassOp::Taper => plane_radius(ray, origin, axis),
                MassOp::Bevel | MassOp::LoopCut => None,
            };
            edit.picked = Some(Target::Mass(target));
            if let Some(start) = start {
                edit.drag = Some(Drag {
                    press,
                    metres_per_pixel: sensitivity(origin),
                    head_on: ray.direction.dot(axis).abs() > 0.98,
                    moved: false,
                    gesture: Gesture::Face {
                        face: target,
                        before: mass.clone(),
                        scale,
                    },
                    op,
                    origin,
                    axis,
                    start,
                });
            }
        }
        Some(Target::Wall(face)) => {
            let (Ok((_, _, wall)), Some((origin, axis))) = (walls.get(face.entity), edit.wall_hit)
            else {
                return;
            };
            edit.picked = Some(Target::Wall(face));
            edit.picked_edge = None;
            if let Ok((surface, edits)) = surfaces.get(face.entity) {
                if op == MassOp::LoopCut {
                    let Some(edge) = edit.edge.take() else { return };
                    let Some(plan) = edit.wall_loop.take() else {
                        return;
                    };
                    let mut changes = Vec::new();
                    let mut pending = Vec::new();
                    for (entity, a, b) in plan.targets {
                        let (Ok((surface, edits)), Ok((_, id, _))) =
                            (surfaces.get(entity), walls.get(entity))
                        else {
                            return;
                        };
                        let action = PanelEdit::Cut(a, b, edge.cuts.clone());
                        if action.apply(&mut surface.solid.clone()) == 0. {
                            desk.note =
                                "Too close to a corner. Move the cut or reduce the count.".into();
                            return;
                        }
                        let before = edits.cloned().unwrap_or_default();
                        let mut after = before.clone();
                        after.0.push(action);
                        changes.push(Change::WallPanels {
                            id: *id,
                            before,
                            after: after.clone(),
                        });
                        pending.push((entity, after));
                    }
                    // Validate the whole strip before touching any wall.
                    for (entity, after) in pending {
                        commands.entity(entity).insert(after);
                    }
                    history.record(Transaction::new(op.verb(), changes));
                    // The old face ID now refers to just one of the strips.
                    edit.picked = None;
                    edit.hover = None;
                    return;
                }
                if let Some(index) = face.panel_for(op, surface) {
                    edit.drag = Some(Drag {
                        press,
                        metres_per_pixel: sensitivity(origin),
                        head_on: ray.direction.dot(axis).abs() > 0.98,
                        moved: false,
                        op,
                        origin,
                        axis,
                        start: axis_param(ray, origin, axis).unwrap_or(0.),
                        gesture: Gesture::Panel {
                            face,
                            index,
                            before: edits.cloned().unwrap_or_default(),
                            solid: surface.solid.clone(),
                            last: 0.,
                        },
                    });
                    return;
                }
            }
            let start = axis_param(ray, origin, axis).unwrap_or(0.);
            let gesture = match op {
                MassOp::PushPull if face.part.measure(wall).is_some() && !wall_edit.is_open() => {
                    wall_edit.begin(level_walls(&walls, wall.level));
                    Gesture::Wall {
                        face,
                        before: *wall,
                    }
                }
                MassOp::Extrude => {
                    let Some((growth, level)) = wall_growth(&walls, face) else {
                        return;
                    };
                    Gesture::Grow {
                        growth,
                        level,
                        id: ids.next(),
                        entity: None,
                        made: None,
                    }
                }
                _ => return,
            };
            edit.drag = Some(Drag {
                press,
                metres_per_pixel: sensitivity(origin),
                head_on: ray.direction.dot(axis).abs() > 0.98,
                moved: false,
                gesture,
                op,
                origin,
                axis,
                start,
            });
        }
        None => {
            if let Some(p) = edit.ground {
                edit.draw = Some(p);
                edit.end = Some(p);
                edit.picked = None;
            }
        }
    }
}

const PICKED: Color = Color::srgb(0.79, 0.59, 0.24);

/// The outline of a face in world space.
fn face_outline(
    target: Target,
    masses: &Query<(&Mass, &GlobalTransform, &InheritedVisibility, &MassMesh)>,
    walls: &Query<&Wall>,
    surfaces: &Query<(Entity, &WallSurface, &InheritedVisibility)>,
) -> Vec<Vec3> {
    match target {
        Target::Mass(face) => masses
            .get(face.entity)
            .ok()
            .and_then(|(mass, transform, _, _)| {
                mass.faces.get(face.face).map(|loop_| {
                    loop_
                        .iter()
                        .map(|&i| transform.transform_point(mass.vertices[i as usize]))
                        .collect()
                })
            })
            .unwrap_or_default(),
        Target::Wall(face) => {
            if let Some(f) = face.panel
                && let Ok((_, s, _)) = surfaces.get(face.entity)
                && let Some(ring) = s.solid.faces.get(f)
            {
                return ring.iter().map(|&i| s.solid.vertices[i as usize]).collect();
            }
            walls
                .get(face.entity)
                .map(|wall| super::walls::outline(wall, face.part))
                .unwrap_or_default()
        }
    }
}

/// Edges of every mass, the hovered and picked faces, and the footprint
/// being drawn.
#[allow(clippy::too_many_arguments)]
fn draw_guides(
    mut gizmos: Gizmos<MassGizmos>,
    tool: Res<EditorTool>,
    edit: Res<MassEdit>,
    defaults: Res<MassDefaults>,
    floor: Res<WallDefaults>,
    masses: Query<(&Mass, &GlobalTransform, &InheritedVisibility, &MassMesh)>,
    walls: Query<&Wall>,
    surfaces: Query<(Entity, &WallSurface, &InheritedVisibility)>,
    levels: Res<crate::levels::Levels>,
) {
    if *tool != EditorTool::Mass {
        return;
    }
    let edge = Color::srgba(0.06, 0.06, 0.06, 0.6);
    for (mass, transform, visible, cache) in &masses {
        // Houses and stairs show their form without every edge.
        if !visible.get() || mass.generated() {
            continue;
        }
        for &(a, b) in &cache.edges {
            gizmos.line(
                transform.transform_point(mass.vertices[a as usize]),
                transform.transform_point(mass.vertices[b as usize]),
                edge,
            );
        }
    }
    for (entity, surface, visible) in &surfaces {
        if !visible.get() || surface.edges.is_empty() {
            continue;
        }
        // Avoid drawing a dark line at exactly the same depth as a face
        // highlight. Only the two highlighted loops need this check.
        let highlighted = [edit.picked, edit.hover].map(|target| {
            let Target::Wall(face) = target? else {
                return None;
            };
            if face.entity != entity {
                return None;
            }
            surface.solid.faces.get(face.panel?)
        });
        for &(a, b) in &surface.edges {
            if highlighted
                .iter()
                .flatten()
                .any(|ring| ring.contains(&a) && ring.contains(&b))
            {
                continue;
            }
            gizmos.line(
                surface.solid.vertices[a as usize],
                surface.solid.vertices[b as usize],
                edge,
            );
        }
    }
    let mut outline = |target: Target, color: Color| {
        let points = face_outline(target, &masses, &walls, &surfaces);
        if !points.is_empty() {
            gizmos.linestrip(points.iter().copied().chain(points.first().copied()), color);
        }
    };
    if let Some(face) = edit.picked {
        outline(face, PICKED);
    }
    if let Some(face) = edit.hover.filter(|f| Some(*f) != edit.picked) {
        outline(face, Color::WHITE);
    }
    // The edge an edge operation would take, or where a loop cut would run.
    if let Some(plan) = &edit.wall_loop {
        for &[a, b] in &plan.lines {
            gizmos.line(a, b, PICKED);
        }
    } else if let Some(pick) = &edit.edge
        && edit.drag.is_none()
        && let Some((mass, world)) = masses.get(pick.face.entity).ok().map(|(m, t, ..)| (m, *t))
        && (pick.a as usize) < mass.vertices.len()
        && (pick.b as usize) < mass.vertices.len()
    {
        let at = |v: u32| world.transform_point(mass.vertices[v as usize]);
        match defaults.op {
            MassOp::LoopCut => {
                if let Some(ring) = mass.edge_ring(pick.a, pick.b) {
                    for t in &pick.cuts {
                        let points = ring.edges.iter().map(|&(u, v)| at(u).lerp(at(v), *t));
                        let first = ring.edges.first().map(|&(u, v)| at(u).lerp(at(v), *t));
                        let last = ring.closed.then_some(first).flatten();
                        gizmos.linestrip(points.chain(last), PICKED);
                    }
                }
            }
            _ => {
                let (a, b) = (at(pick.a), at(pick.b));
                // A little thicker: the edge and two copies just off it.
                let off = (b - a).any_orthonormal_vector() * 0.01;
                for d in [Vec3::ZERO, off, -off] {
                    gizmos.line(a + d, b + d, PICKED);
                }
            }
        }
    }
    if let Some((centre, footprint)) = &edit.sketch {
        let ornament = defaults.shape == MassShape::Ornament;
        let lift = if ornament { defaults.lift } else { 0.0 };
        let (centre, base) = (*centre, floor.elevation + lift);
        let at = move |p: Vec2, y: f32| Vec3::new(centre.x + p.x, base + y, centre.y + p.y);
        let ring = |y: f32| {
            footprint
                .iter()
                .chain(footprint.first())
                .map(move |p| at(*p, y))
        };
        let height = if matches!(defaults.shape, MassShape::Stair | MassShape::Spiral) {
            levels.current().height
        } else if ornament {
            defaults.ornament.footprint().1
        } else {
            defaults.height
        };
        gizmos.linestrip(ring(0.0), PICKED);
        gizmos.linestrip(ring(height), PICKED);
        for p in footprint {
            gizmos.line(at(*p, 0.0), at(*p, height), PICKED);
        }
    } else if let (Some(p), None) = (edit.ground, edit.hover) {
        let c = Vec3::new(p.x, floor.elevation, p.y);
        gizmos.line(c - Vec3::X * 0.15, c + Vec3::X * 0.15, Color::WHITE);
        gizmos.line(c - Vec3::Z * 0.15, c + Vec3::Z * 0.15, Color::WHITE);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loop_shortcut_handles_fast_and_held_chords() {
        let mut keys = ButtonInput::default();
        keys.press(KeyCode::KeyR);
        assert!(!loop_shortcut(&keys));
        keys.press(KeyCode::ControlLeft);
        assert!(loop_shortcut(&keys));
        keys.release(KeyCode::ControlLeft);
        assert!(loop_shortcut(&keys));
        keys.clear();
        assert!(!loop_shortcut(&keys));
    }

    #[test]
    fn single_cut_snaps_and_multiple_cuts_are_even() {
        let mut settings = MassDefaults::default();
        assert_eq!(settings.cut_fractions(0.46, 4., Some(0.5)), vec![0.5]);
        assert_eq!(settings.cut_fractions(0.46, 4., None), vec![0.46]);
        settings.cuts = 3;
        assert_eq!(
            settings.cut_fractions(0.46, 4., Some(0.5)),
            vec![0.25, 0.5, 0.75]
        );
    }
}
