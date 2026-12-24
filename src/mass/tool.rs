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
use crate::ghost::{Fit, GhostStage, Ghosts};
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
                    .after(crate::walls::rebuild_walls)
                    .before(GhostStage),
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
            Self::Extrude => "Grow",
            Self::Inset => "Inner frame",
            Self::Taper => "Narrow",
            Self::Bevel => "Round edge",
            Self::LoopCut => "Cut across",
        }
    }

    fn verb(self) -> &'static str {
        match self {
            Self::PushPull => "Push/pull face",
            Self::Extrude => "Grow face",
            Self::Inset => "Inner frame",
            Self::Taper => "Narrow face",
            Self::Bevel => "Round edge",
            Self::LoopCut => "Cut across",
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
            MassShape::Stair | MassShape::Spiral => None,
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

/// What letting go, or a click, would make.
#[derive(Clone, Debug, PartialEq)]
enum Sketch {
    Prism(Vec2, Vec<Vec2>, f32),
    Stair(Vec2, f32, crate::stairs::Stair),
}

impl Sketch {
    fn mesh(&self) -> Mesh {
        let mass = match self {
            Self::Prism(_, footprint, height) => Mass::extruded(0, footprint, *height),
            Self::Stair(.., stair) => stair.build(0),
        };
        super::build(&mass).0
    }

    /// Where it goes, over a floor at `elevation`.
    fn place(&self, elevation: f32) -> Transform {
        match self {
            Self::Prism(c, ..) => Transform::from_xyz(c.x, elevation, c.y),
            Self::Stair(p, turn, _) => {
                Transform::from_xyz(p.x, elevation, p.y).with_rotation(Quat::from_rotation_y(*turn))
            }
        }
    }

    /// What its mesh is made from: its shape, not its place.
    fn shape(&self) -> Self {
        match self.clone() {
            Self::Prism(_, footprint, height) => Self::Prism(Vec2::ZERO, footprint, height),
            Self::Stair(.., stair) => Self::Stair(Vec2::ZERO, 0.0, stair),
        }
    }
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
    /// More faces that move with it.
    pub more: Vec<Target>,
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
    sketch: Option<Sketch>,
    drag: Option<Drag>,
}

impl MassEdit {
    /// Whether a block is being drawn or a face dragged.
    pub fn busy(&self) -> bool {
        self.drag.is_some() || self.draw.is_some()
    }

    /// Every picked face, the last one first.
    pub fn faces(&self) -> impl Iterator<Item = Target> + '_ {
        self.picked.into_iter().chain(self.more.iter().copied())
    }

    fn has(&self, target: Target) -> bool {
        self.faces().any(|t| t.same(target))
    }

    /// Takes a face in or out of those picked.
    fn flip(&mut self, target: Target) {
        if self.picked.is_some_and(|t| t.same(target)) {
            self.picked = self.more.pop();
        } else if let Some(i) = self.more.iter().position(|t| t.same(target)) {
            self.more.remove(i);
        } else {
            self.more.extend(self.picked.replace(target));
        }
    }
}

impl Target {
    /// Whether both are the same face: a panel of a wall whichever part of
    /// it the pointer was on.
    fn same(self, other: Self) -> bool {
        match (self, other) {
            (Self::Wall(a), Self::Wall(b)) if a.panel.is_some() => {
                a.entity == b.entity && a.panel == b.panel
            }
            _ => self == other,
        }
    }
}

enum Gesture {
    /// Faces of a mass, from the mass as it was at the press. `scale` is world
    /// meters per local meter along the normal.
    Face {
        entity: Entity,
        faces: Vec<usize>,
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
    /// The height, thickness or length of walls, through the wall edit
    /// session so connected walls follow.
    Wall { of: Vec<(WallFace, Wall)> },
    Panel {
        face: WallFace,
        recipe: Recipe,
        before: WallPanels,
        after: WallPanels,
        solid: Mass,
    },
    /// A new mass growing out of a wall face.
    Grow {
        from: Entity,
        growth: Growth,
        level: u64,
        id: ObjectId,
        entity: Option<Entity>,
        made: Option<(Transform, Mass, usize)>,
    },
}

impl Gesture {
    fn is_of(&self, wanted: Entity) -> bool {
        match self {
            Self::Face { entity, .. } => *entity == wanted,
            Self::Edge { edge, .. } => edge.face.entity == wanted,
            Self::Wall { of } => of.iter().any(|(f, _)| f.entity == wanted),
            Self::Panel { face, .. } => face.entity == wanted,
            Self::Grow { from, .. } => *from == wanted,
        }
    }
}

/// The panels of one wall that an operation takes, and the wall's ends.
#[derive(Clone)]
struct Recipe {
    panels: Vec<usize>,
    ends: Vec<usize>,
}

impl Recipe {
    fn edits(&self, op: MassOp, amount: f32) -> Vec<PanelEdit> {
        match (op, &self.panels[..]) {
            (MassOp::PushPull | MassOp::Extrude, [_, _, ..]) => vec![PanelEdit::Together(
                self.panels.clone(),
                self.ends.clone(),
                amount,
            )],
            (_, panels) => panels
                .iter()
                .filter_map(|&f| PanelEdit::face(op, f, amount))
                .collect(),
        }
    }

    /// The edits, and how much of the amount every one of them takes.
    fn applied(&self, op: MassOp, amount: f32, solid: &Mass) -> (Vec<PanelEdit>, f32) {
        let mut solid = solid.clone();
        let edits = self.edits(op, amount);
        let least = edits
            .iter()
            .map(|e| e.apply(&mut solid))
            .reduce(|a, b| if b.abs() < a.abs() { b } else { a })
            .unwrap_or(0.0);
        (if least == 0.0 { Vec::new() } else { edits }, least)
    }
}

struct Drag {
    /// One for every object that takes part.
    gestures: Vec<Gesture>,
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

/// Applies an operation to faces of a mass; returns the amount that every one
/// of them took. Faces that are pushed or drawn out together and meet stay
/// joined.
fn apply(
    mass: &mut Mass,
    faces: &[usize],
    op: MassOp,
    amount: f32,
    world: &GlobalTransform,
) -> f32 {
    if faces.len() > 1 && matches!(op, MassOp::PushPull | MassOp::Extrude) {
        return mass.draw_together(faces, &[], amount);
    }
    faces
        .iter()
        .map(|&face| match op {
            MassOp::PushPull => mass.push_pull(face, amount),
            MassOp::Extrude => mass.extrude(face, amount),
            MassOp::Inset => mass.inset_world(face, amount, world),
            MassOp::Taper => mass.taper(face, amount),
            MassOp::Bevel | MassOp::LoopCut => 0.0,
        })
        .reduce(|a, b| if b.abs() < a.abs() { b } else { a })
        .unwrap_or(0.0)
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
            WallPart::Bottom => "Grow from the top or a side".to_owned(),
            WallPart::Left | WallPart::Right if wall.is_curved() => {
                "A curved side can't grow; use the top".to_owned()
            }
            _ => "Drag to grow a new part".to_owned(),
        },
        MassOp::Inset | MassOp::LoopCut => "Choose a wall without openings or rounded edges".into(),
        MassOp::Taper => "Narrow needs the face of a block".into(),
        MassOp::Bevel => "Use Edge (B) to round a wall's edges".into(),
    }
}

/// Puts back what a drag changed.
fn abandon(
    drag: Drag,
    masses: &mut Query<MassItem>,
    wall_edit: &mut WallEdit,
    commands: &mut Commands,
) {
    for gesture in drag.gestures {
        match gesture {
            Gesture::Face { entity, before, .. }
            | Gesture::Edge {
                edge:
                    EdgePick {
                        face: FaceRef { entity, .. },
                        ..
                    },
                before,
                ..
            } => {
                if let Ok((_, mut mass, ..)) = masses.get_mut(entity) {
                    if *mass != before {
                        *mass = before;
                    }
                }
            }
            Gesture::Wall { .. } => wall_edit.cancel(),
            Gesture::Panel {
                face,
                before,
                after,
                ..
            } => {
                if after != before {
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
}

/// What an operation on `targets` changes: those of one object together, that
/// of the first target first. Faces that cannot take part are left out.
fn gather(
    targets: impl Iterator<Item = Target>,
    op: MassOp,
    masses: &Query<MassItem>,
    walls: &Query<WallItem>,
    surfaces: &Query<(&WallSurface, Option<&WallPanels>)>,
    ids: &mut ObjectIds,
) -> Vec<Gesture> {
    let mut out: Vec<Gesture> = Vec::new();
    for target in targets {
        match target {
            Target::Mass(face) => {
                let known = out.iter_mut().find_map(|g| match g {
                    Gesture::Face { entity, faces, .. } if *entity == face.entity => Some(faces),
                    _ => None,
                });
                if let Some(faces) = known {
                    faces.push(face.face);
                } else if let Ok((_, mass, world, _)) = masses.get(face.entity) {
                    out.push(Gesture::Face {
                        entity: face.entity,
                        faces: vec![face.face],
                        before: mass.clone(),
                        scale: world
                            .affine()
                            .transform_vector3(mass.normal(face.face))
                            .length()
                            .max(1e-4),
                    });
                }
            }
            Target::Wall(face) => {
                if let Ok((surface, edits)) = surfaces.get(face.entity)
                    && let Some(panel) = face.panel_for(op, surface)
                {
                    let known = out.iter_mut().find_map(|g| match g {
                        Gesture::Panel {
                            face: f, recipe, ..
                        } if f.entity == face.entity => Some(recipe),
                        _ => None,
                    });
                    if let Some(recipe) = known {
                        recipe.panels.push(panel);
                        continue;
                    }
                    let before = edits.cloned().unwrap_or_default();
                    out.push(Gesture::Panel {
                        face,
                        recipe: Recipe {
                            panels: vec![panel],
                            ends: surface.end_faces(),
                        },
                        after: before.clone(),
                        before,
                        solid: surface.solid.clone(),
                    });
                    continue;
                }
                let Ok((_, _, wall)) = walls.get(face.entity) else {
                    continue;
                };
                match op {
                    MassOp::PushPull if face.part.measure(wall).is_some() => {
                        let of = out.iter_mut().find_map(|g| match g {
                            Gesture::Wall { of } => Some(of),
                            _ => None,
                        });
                        match of {
                            None => out.push(Gesture::Wall {
                                of: vec![(face, *wall)],
                            }),
                            // One session holds the walls of one level, and
                            // each of them once.
                            Some(of)
                                if of[0].1.level == wall.level
                                    && of.iter().all(|(f, _)| f.id != face.id) =>
                            {
                                of.push((face, *wall));
                            }
                            Some(_) => {}
                        }
                    }
                    MassOp::Extrude => {
                        if let Some((growth, level)) = wall_growth(walls, face) {
                            out.push(Gesture::Grow {
                                from: face.entity,
                                growth,
                                level,
                                id: ids.next(),
                                entity: None,
                                made: None,
                            });
                        }
                    }
                    _ => {}
                }
            }
        }
    }
    out
}

/// Opens the wall edit session that a gesture on walls needs, or drops the
/// gesture while another edit has it.
fn open_walls(gestures: &mut Vec<Gesture>, wall_edit: &mut WallEdit, walls: &Query<WallItem>) {
    let busy = wall_edit.is_open();
    gestures.retain(|g| {
        let Gesture::Wall { of } = g else {
            return true;
        };
        if !busy {
            wall_edit.begin(level_walls(walls, of[0].1.level));
        }
        !busy
    });
}

/// Shows a gesture at an amount in metres, or the factor of a taper. Returns
/// how much of it was applied and the words for it.
fn show(
    gesture: &mut Gesture,
    op: MassOp,
    amount: f32,
    masses: &mut Query<MassItem>,
    wall_edit: &mut WallEdit,
    commands: &mut Commands,
) -> Option<(f32, String)> {
    match gesture {
        Gesture::Face {
            entity,
            faces,
            before,
            scale,
        } => {
            let (_, mut mass, world, _) = masses.get_mut(*entity).ok()?;
            let mut after = before.clone();
            let (applied, text) = match op {
                MassOp::Taper if (amount - 1.0).abs() < 1e-4 => (amount, "Size 1.00×".to_owned()),
                MassOp::Taper => {
                    let applied = apply(&mut after, faces, op, amount, world);
                    (applied, format!("Size {applied:.2}×"))
                }
                MassOp::Inset => {
                    let applied = apply(&mut after, faces, op, amount, world);
                    (applied, format!("Inner frame {applied:.3} m"))
                }
                _ => {
                    let applied = apply(&mut after, faces, op, amount / *scale, world) * *scale;
                    (applied, format!("{applied:+.3} m"))
                }
            };
            if after != *before {
                after.free();
            }
            if *mass != after {
                *mass = after;
            }
            Some((applied, text))
        }
        Gesture::Panel {
            face,
            recipe,
            before,
            solid,
            after,
        } => {
            let (edits, applied) = recipe.applied(op, amount, solid);
            let mut next = before.clone();
            next.0.extend(edits);
            if next != *after {
                commands.entity(face.entity).insert(next.clone());
                *after = next;
            }
            Some((applied, format!("{} {applied:.3} m", op.label())))
        }
        Gesture::Wall { of } => {
            let mut out = None;
            for (face, before) in of {
                let Some(after) = pushed(before, face.part, amount) else {
                    continue;
                };
                wall_edit.set(face.id, after);
                if let (Some((name, now)), Some((_, was))) =
                    (face.part.measure(&after), face.part.measure(before))
                    && out.is_none()
                {
                    out = Some((now - was, format!("{name} {now:.3} m")));
                }
            }
            out
        }
        Gesture::Grow {
            growth,
            level,
            id,
            entity,
            made,
            ..
        } => {
            *made = growth.mass(*level, amount);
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
            let applied = amount.max(0.0);
            Some((applied, format!("Grow {applied:.3} m")))
        }
        Gesture::Edge { .. } => None,
    }
}

/// Puts what gestures have shown in the history, as one step.
fn record(
    gestures: Vec<Gesture>,
    op: MassOp,
    masses: &Query<MassItem>,
    wall_edit: &mut WallEdit,
    history: &mut History,
    edit: &mut MassEdit,
) {
    let mut label = op.verb();
    let mut changes = Vec::new();
    let mut grown = Vec::new();
    for gesture in gestures {
        match gesture {
            Gesture::Face { entity, before, .. } => {
                if let Ok((id, mass, ..)) = masses.get(entity)
                    && *mass != before
                {
                    changes.push(Change::Mass {
                        id: *id,
                        before,
                        after: mass.clone(),
                    });
                }
            }
            Gesture::Panel {
                face,
                before,
                after,
                ..
            } => {
                if after != before {
                    changes.push(Change::WallPanels {
                        id: face.id,
                        before,
                        after,
                    });
                }
            }
            Gesture::Wall { .. } => {
                label = "Push/pull wall";
                changes.extend(wall_edit.finish());
            }
            Gesture::Grow {
                id,
                entity: Some(entity),
                made: Some((transform, mass, cap)),
                ..
            } => {
                label = "Grow from wall";
                changes.push(Change::Create(vec![ObjectSnapshot {
                    id,
                    name: Some(part_name(id)),
                    transform,
                    mass: Some(mass),
                    ..default()
                }]));
                grown.push(Target::Mass(FaceRef { entity, face: cap }));
            }
            Gesture::Grow { .. } | Gesture::Edge { .. } => {}
        }
    }
    if !grown.is_empty() {
        edit.picked = grown.pop();
        edit.more = grown;
    }
    if !changes.is_empty() {
        history.record(Transaction::new(label, changes));
    }
}

/// The faces in a row with `target`, across the edge nearest to `at`: round
/// the object, and on over the walls that join.
fn round(
    target: Target,
    at: Vec3,
    masses: &Query<MassItem>,
    walls: &[(Entity, ObjectId, &WallSurface)],
) -> Vec<Target> {
    let found = match target {
        Target::Mass(face) => masses
            .get(face.entity)
            .ok()
            .and_then(|(_, mass, world, _)| {
                let local = world.affine().inverse().transform_point3(at);
                let (a, b, _) = mass.nearest_edge(face.face, local)?;
                let ring = mass.edge_ring(a, b)?;
                let of = |f| {
                    Target::Mass(FaceRef {
                        entity: face.entity,
                        face: f,
                    })
                };
                Some(ring.faces.into_iter().map(of).collect::<Vec<_>>())
            }),
        Target::Wall(face) => face.panel.and_then(|panel| {
            let (.., own) = walls.iter().find(|(e, ..)| *e == face.entity)?;
            let (a, b, _) = own.solid.nearest_edge(panel, own.flat(at))?;
            let all: Vec<_> = walls.iter().map(|(e, _, s)| (*e, *s)).collect();
            let plan = super::panels::trace(face.entity, a, b, &[], &all)?;
            let mut out = Vec::new();
            for (entity, a, b) in plan.targets {
                let (_, id, surface) = walls.iter().find(|(e, ..)| *e == entity)?;
                let ring = surface.solid.edge_ring(a, b)?;
                for f in ring.faces.into_iter().filter(|&f| !surface.covered(f)) {
                    out.push(Target::Wall(WallFace {
                        entity,
                        id: *id,
                        part: surface.part(f),
                        panel: Some(f),
                    }));
                }
            }
            Some(out)
        }),
    };
    found.filter(|f| !f.is_empty()).unwrap_or(vec![target])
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
    (snapping, mut history, mut ids, mut history_requests, mut ghosts): (
        Res<Snapping>,
        ResMut<History>,
        ResMut<ObjectIds>,
        MessageReader<HistoryRequest>,
        ResMut<Ghosts>,
    ),
    (window, mut events, mut position, mut desk): (
        Single<(Entity, &Window), With<PrimaryWindow>>,
        MessageReader<bevy::window::WindowEvent>,
        Local<Option<Vec2>>,
        ResMut<Desk>,
    ),
    camera: Single<(&Camera, &GlobalTransform), With<ViewportCamera>>,
    mut ray_cast: MeshRayCast,
    (objects, wholes): (
        Query<(), (With<ObjectId>, Without<Ground>)>,
        crate::paint::Wholes,
    ),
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
    if history_changed && (!edit.more.is_empty() || matches!(edit.picked, Some(Target::Wall(_)))) {
        // A replay can give the same face number to a different panel.
        edit.picked = None;
        edit.more.clear();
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
        edit.more.clear();
        edit.request = None;
        desk.action = None;
        return;
    }
    let there = |target: &Target| match *target {
        Target::Mass(face) => masses
            .get(face.entity)
            .is_ok_and(|(_, mass, ..)| face.face < mass.faces.len()),
        Target::Wall(face) => {
            walls.contains(face.entity)
                && face.panel.is_none_or(|f| {
                    surfaces
                        .get(face.entity)
                        .is_ok_and(|(s, _)| f < s.solid.faces.len())
                })
        }
    };
    edit.more.retain(there);
    if !edit.picked.as_ref().is_some_and(there) {
        edit.picked = edit.more.pop();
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
        edit.more.clear();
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

    // A typed amount from the bar, applied to the picked faces.
    if let Some(op) = edit.request.take()
        && !defaults.inspect
        && let Some(target) = edit.picked
    {
        let amount = defaults.amount(op);
        if op.on_edges() {
            if let Target::Mass(face) = target {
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
                        "This edge can't take it: click an edge of the block first".into()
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
                    desk.note = "Click an edge of the block first".into();
                }
            }
        } else {
            let mut gestures = gather(edit.faces(), op, &masses, &walls, &surfaces, &mut ids);
            open_walls(&mut gestures, &mut wall_edit, &walls);
            let mut least = amount;
            for gesture in &mut gestures {
                let shown = show(
                    gesture,
                    op,
                    amount,
                    &mut masses,
                    &mut wall_edit,
                    &mut commands,
                );
                if let Some((applied, _)) = shown
                    && applied.abs() < least.abs()
                {
                    least = applied;
                }
            }
            desk.note = if (least - amount).abs() > 1e-4 {
                format!("Limited to {least:.3}")
            } else {
                String::new()
            };
            record(
                gestures,
                op,
                &masses,
                &mut wall_edit,
                &mut history,
                &mut edit,
            );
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
                // A plain click on one of several leaves just that one.
                edit.more.clear();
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
        let moved = if drag.head_on {
            -delta.y * drag.metres_per_pixel
        } else {
            along - drag.start
        };
        if let [
            Gesture::Edge {
                edge,
                before,
                scale,
                bevels,
            },
        ] = &mut drag.gestures[..]
        {
            let Ok((id, mut mass, ..)) = masses.get_mut(edge.face.entity) else {
                return;
            };
            let mut width = delta.length() * drag.metres_per_pixel;
            if let Some(step) = grid {
                width = snapping::snap(width, step.min(0.05));
            }
            let mut after = before.clone();
            let applied =
                apply_edge(&mut after, edge, drag.op, width / *scale, defaults.segments) * *scale;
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
            edit.readout = Some(if *bevels {
                format!("Rounding {:.3} m", applied.max(0.0))
            } else {
                "This edge can't be rounded (flat, or too short)".to_owned()
            });
            if !released {
                edit.drag = Some(drag);
            }
            return;
        }
        // The face under the pointer tells how far; the others go as far.
        let snap = |v: f32, step: Option<f32>| step.map_or(v, |s| snapping::snap(v, s));
        let fine = grid.map(|step| step.min(0.05));
        let amount = match (&drag.gestures[..], drag.op) {
            (_, MassOp::Taper) => {
                let factor = if drag.start < drag.metres_per_pixel * 12. {
                    1. - delta.y * 0.01
                } else {
                    radius / drag.start
                };
                if bypass {
                    factor
                } else {
                    snapping::snap(factor, 0.05)
                }
            }
            ([Gesture::Panel { .. }, ..], MassOp::Inset) => {
                snap(delta.length() * drag.metres_per_pixel, fine)
            }
            (_, MassOp::Inset) => snap(delta.length() * drag.metres_per_pixel, grid),
            ([Gesture::Panel { .. }, ..], _) => snap(moved, fine),
            ([Gesture::Wall { of }, ..], _) => {
                let (face, before) = &of[0];
                let value = face.part.measure(before).map_or(0.0, |m| m.1);
                // Thickness in finer steps than the plan grid.
                let step = match face.part {
                    WallPart::Left | WallPart::Right => fine,
                    _ => grid,
                };
                snap(value + moved, step) - value
            }
            _ => snap(moved, grid),
        };
        let mut readout = None;
        for gesture in &mut drag.gestures {
            let shown = show(
                gesture,
                drag.op,
                amount,
                &mut masses,
                &mut wall_edit,
                &mut commands,
            );
            readout = readout.or(shown.map(|s| s.1));
        }
        let faces = 1 + edit.more.len();
        if faces > 1
            && let Some(text) = &mut readout
        {
            text.push_str(&format!("  ·  {faces} faces"));
        }
        if released {
            record(
                std::mem::take(&mut drag.gestures),
                drag.op,
                &masses,
                &mut wall_edit,
                &mut history,
                &mut edit,
            );
        }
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
    let mut touched = None;
    if let Some(ray) = pointing {
        let is_object = |entity| objects.contains(wholes.of(entity));
        let settings = MeshRayCastSettings::default()
            .with_filter(&is_object)
            .always_early_exit();
        if let Some((entity, hit)) = ray_cast.cast_ray(ray, &settings).first() {
            // The faces of a painted object are in several meshes.
            let (entity, triangle) = wholes.hit(*entity, hit);
            let entity = &entity;
            nearest = hit.distance;
            touched = Some(hit.point);
            if let Ok((_, mass, world, Some(cache))) = masses.get(*entity) {
                if let Some(face) = triangle.and_then(|t| cache.face_of(t))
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
                                MassOp::Bevel => "Drag to round this edge".to_owned(),
                                _ if ring.is_none() => {
                                    "Cuts run across four-sided faces".to_owned()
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
                    let f = *s.triangles.get(triangle?)? as usize;
                    Some((f, s))
                });
                let face = WallFace {
                    entity: *entity,
                    id: *id,
                    part,
                    panel: panel.map(|(f, _)| f),
                };
                edit.hover = Some(Target::Wall(face));
                edit.wall_hit = Some((
                    hit.point,
                    panel.map_or(axis, |(f, s)| s.outward(f, hit.point)),
                ));
                if edit.draw.is_none() {
                    let mut note = wall_note(defaults.op, wall, part);
                    if let Some((f, s)) = panel {
                        let m = &s.solid;
                        if defaults.inspect {
                            note = format!("Wall face {}  ·  {:.3} m²", f + 1, face_area(m, f));
                        } else if defaults.op == MassOp::LoopCut {
                            if let Some((a, b, at)) = m.nearest_edge(f, s.flat(hit.point)) {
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
                                    "Choose faces with four sides in a row".into()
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
                            note =
                                "Drag to draw an inner frame, or click and type its width".into();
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

    // Shift takes one more face in, or out; Alt all that carry on from it.
    let shift = keys.any_pressed([KeyCode::ShiftLeft, KeyCode::ShiftRight]);
    let alt = keys.any_pressed([KeyCode::AltLeft, KeyCode::AltRight]);
    if (shift || alt)
        && mouse.just_pressed(MouseButton::Left)
        && edit.draw.is_none()
        && let (Some(target), Some(at)) = (edit.hover, touched)
    {
        edit.picked_edge = None;
        if !alt {
            edit.flip(target);
            return;
        }
        if !shift {
            edit.picked = None;
            edit.more.clear();
        }
        let shown: Vec<_> = walls
            .iter()
            .filter(|(e, ..)| visibility.get(*e).is_ok_and(|v| v.get()))
            .filter_map(|(e, id, _)| Some((e, *id, surfaces.get(e).ok()?.0)))
            .collect();
        for face in round(target, at, &masses, &shown) {
            if !edit.has(face) {
                let last = edit.picked.replace(face);
                edit.more.extend(last);
            }
        }
        return;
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
            edit.more.clear();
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
            edit.sketch = Some(Sketch::Stair(foot, turn, stair));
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
            ghosts.settle("mass");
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
        edit.sketch = sketch
            .clone()
            .map(|(centre, points)| Sketch::Prism(centre, points, defaults.height));
        if mouse.pressed(MouseButton::Left) {
            return;
        }
        edit.draw = None;
        let Some((centre, footprint)) = sketch else {
            return;
        };
        ghosts.settle("mass");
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
    // What a click here would place, before it.
    if let (Some(p), None) = (edit.ground, edit.hover) {
        let free = snapping::bypass_held(&keys);
        edit.sketch = match defaults.shape {
            MassShape::Stair | MassShape::Spiral => {
                let (foot, turn, stair) = defaults.stair_from(p, p, levels.current().height, free);
                Some(Sketch::Stair(foot, turn, stair))
            }
            MassShape::Block | MassShape::Prism => None,
        };
    }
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
    // One of several picked faces moves them all.
    let along = match edit.hover {
        Some(target) if !op.on_edges() && edit.has(target) => {
            let others: Vec<Target> = edit.faces().filter(|t| !t.same(target)).collect();
            edit.more.clone_from(&others);
            others
        }
        _ => {
            edit.more.clear();
            Vec::new()
        }
    };
    let gestures = |target: Target, ids: &mut ObjectIds, masses: &Query<MassItem>| {
        gather(
            std::iter::once(target).chain(along.iter().copied()),
            op,
            masses,
            &walls,
            &surfaces,
            ids,
        )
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
                        "Cuts run across four-sided faces".into()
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
                gestures: vec![Gesture::Edge {
                    bevels: mass.clone().bevel(edge.a, edge.b, 1.0, 1) > 0.0,
                    edge,
                    before: mass.clone(),
                    scale: mean_scale(transform),
                }],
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
            let out = transform.transform_point(centre + mass.normal(target.face)) - origin;
            let axis = out / out.length().max(1e-4);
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
                    gestures: {
                        let mut found = gestures(Target::Mass(target), &mut ids, &masses);
                        open_walls(&mut found, &mut wall_edit, &walls);
                        found
                    },
                    op,
                    origin,
                    axis,
                    start,
                });
            }
        }
        Some(Target::Wall(face)) => {
            let Some((origin, axis)) = edit.wall_hit else {
                return;
            };
            edit.picked = Some(Target::Wall(face));
            edit.picked_edge = None;
            if surfaces.contains(face.entity) {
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
            }
            let start = axis_param(ray, origin, axis).unwrap_or(0.);
            let mut found = gestures(Target::Wall(face), &mut ids, &masses);
            open_walls(&mut found, &mut wall_edit, &walls);
            // What was pressed itself cannot take this.
            if !found.first().is_some_and(|g| g.is_of(face.entity)) {
                if found.iter().any(|g| matches!(g, Gesture::Wall { .. })) {
                    wall_edit.cancel();
                }
                return;
            }
            edit.drag = Some(Drag {
                press,
                metres_per_pixel: sensitivity(origin),
                head_on: ray.direction.dot(axis).abs() > 0.98,
                moved: false,
                gestures: found,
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
                && f < s.solid.faces.len()
            {
                return s.outline(f);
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
    mut ghosts: ResMut<Ghosts>,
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
        let highlighted: Vec<&Vec<u32>> = edit
            .faces()
            .chain(edit.hover)
            .filter_map(|target| {
                let Target::Wall(face) = target else {
                    return None;
                };
                if face.entity != entity {
                    return None;
                }
                surface.solid.faces.get(face.panel?)
            })
            .collect();
        for &(a, b) in &surface.edges {
            if highlighted
                .iter()
                .any(|ring| ring.contains(&a) && ring.contains(&b))
            {
                continue;
            }
            gizmos.linestrip(surface.line(a, b), edge);
        }
    }
    let mut outline = |target: Target, color: Color| {
        let points = face_outline(target, &masses, &walls, &surfaces);
        if !points.is_empty() {
            gizmos.linestrip(points.iter().copied().chain(points.first().copied()), color);
        }
    };
    for face in edit.faces() {
        outline(face, PICKED);
    }
    if let Some(face) = edit.hover.filter(|f| !edit.has(*f)) {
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
    if let Some(sketch) = &edit.sketch {
        let at = sketch.place(floor.elevation);
        ghosts.show_made("mass", Fit::Ready, &sketch.shape(), at, || sketch.mesh());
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
