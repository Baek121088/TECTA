//! Materials on single faces: the faces an object's paint names, the Paint
//! tool (C) and keeping paint on its faces while they are cut and moved.
//!
//! Paint is data on the object ([`FacePaint`]), one entry per face of a
//! solid or named part of a wall. The mesh is only taken apart for drawing,
//! in `materials::sync_materials`.

use std::collections::{HashMap, HashSet};

use bevy::ecs::system::SystemParam;
use bevy::picking::mesh_picking::ray_cast::{MeshRayCast, MeshRayCastSettings, RayMeshHit};
use bevy::prelude::*;
use bevy::window::{PrimaryWindow, WindowEvent};
use bevy_egui::input::EguiWantsInput;

use crate::camera::{ViewportCamera, ViewportRegion};
use crate::ghost::{Fit, Ghosts};
use crate::history::{Change, History, HistoryRequest, Transaction};
use crate::mass::panels::{WallPanels, WallSurface};
use crate::mass::{Mass, MassMesh};
use crate::materials::{MaterialId, MaterialLibrary, MaterialSlots, SlotAssignment, SurfaceSlot};
use crate::ornament::joinery::{STUFF, Stuff};
use crate::scene::{Ground, ObjectId};
use crate::surfaces::{GableWall, RoofSecond, Surface};
use crate::walls::detail::FacePart;
use crate::walls::fixtures::WallFixture;
use crate::walls::openings::OpeningFrame;
use crate::walls::{EditorTool, Face, Wall, WallDetailMesh, WallInputSystems};

pub(crate) mod pattern;

pub struct PaintPlugin;

impl Plugin for PaintPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Brush>()
            .init_resource::<PaintPreview>()
            .add_systems(Update, paint_tool.in_set(WallInputSystems))
            .add_systems(
                bevy_egui::EguiPrimaryContextPass,
                pattern::draw.after(crate::workspace::WorkspacePass),
            )
            .add_systems(
                PostUpdate,
                carry_paint
                    .after(crate::mass::rebuild)
                    .after(crate::walls::rebuild_walls)
                    .before(crate::materials::MaterialSyncPass),
            );
    }
}

/// Parts of a wall besides its two sides, which have slots of their own.
pub(crate) const START: u32 = 2;
pub(crate) const END: u32 = 3;
pub(crate) const TOP: u32 = 4;
pub(crate) const BOTTOM: u32 = 5;
/// The insides of a wall's openings.
pub(crate) const REVEAL: u32 = 6;
/// The wall parts by the names commands give them.
pub(crate) const PARTS: &[&str] = &["start", "end", "top", "bottom", "reveals"];
/// Faces of a wall cut into panels come from here on.
pub(crate) const PANEL: u32 = 16;

/// Materials of single faces, sorted by face.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FacePaint {
    /// The solid the faces are numbered on: [`topology`] of its faces.
    pub base: u64,
    pub of: Vec<(u32, SlotAssignment)>,
}

impl FacePaint {
    pub fn get(&self, face: u32) -> Option<&SlotAssignment> {
        let i = self.of.binary_search_by_key(&face, |(f, _)| *f).ok()?;
        Some(&self.of[i].1)
    }

    pub fn set(&mut self, face: u32, next: Option<SlotAssignment>) {
        match (self.of.binary_search_by_key(&face, |(f, _)| *f), next) {
            (Ok(i), Some(next)) => self.of[i].1 = next,
            (Ok(i), None) => {
                self.of.remove(i);
            }
            (Err(i), Some(next)) => self.of.insert(i, (face, next)),
            (Err(_), None) => {}
        }
    }

    /// Whether any entry depends on how the faces are numbered.
    fn numbered(&self, wall: bool) -> bool {
        self.of.iter().any(|(f, _)| !wall || *f >= PANEL)
    }
}

/// Identifies how the faces of a solid are numbered, not where they are.
/// Saved with projects, so it must not change between builds.
pub(crate) fn topology(faces: &[Vec<u32>]) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    let mut add = |v: u32| hash = (hash ^ u64::from(v)).wrapping_mul(0x0100_0000_01b3);
    for f in faces {
        add(f.len() as u32);
        f.iter().for_each(|&i| add(i));
    }
    hash
}

/// What a click with the brush covers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Target {
    Face(u32),
    Slot(SurfaceSlot),
    /// Everything the object is made of.
    Whole,
}

/// The solid whose face numbers paint on an object uses.
#[derive(Clone, Copy, Default)]
pub(crate) struct Faces<'a> {
    pub mass: Option<&'a MassMesh>,
    pub wall: Option<(&'a Wall, Option<&'a OpeningFrame>)>,
    pub panels: Option<&'a WallSurface>,
}

impl Faces<'_> {
    fn topology(&self) -> u64 {
        self.mass
            .map(|m| m.topology)
            .or(self.panels.map(|p| p.topology))
            .unwrap_or_default()
    }

    /// The face a triangle of the object's mesh belongs to, or none where
    /// one of the slots has it. `points` lie on the triangle.
    fn face(&self, triangle: usize, points: &[Vec3], normal: Vec3) -> Option<u32> {
        if let Some(mass) = self.mass {
            return mass.faces.get(triangle).copied();
        }
        let (wall, frame) = self.wall?;
        if let Some(p) = self.panels
            && let Some(&f) = p.triangles.get(triangle)
            && p.split.get(f as usize) == Some(&true)
        {
            return Some(PANEL + f);
        }
        wall_part(wall, frame, points, normal)
    }

    /// The paint on a triangle.
    pub fn paint<'p>(
        &self,
        paint: &'p FacePaint,
        triangle: usize,
        points: &[Vec3],
        normal: Vec3,
    ) -> Option<(u32, &'p SlotAssignment)> {
        let face = self.face(triangle, points, normal)?;
        let numbered = self.mass.is_some() || face >= PANEL;
        if numbered && paint.base != self.topology() {
            return None;
        }
        Some((face, paint.get(face)?))
    }
}

/// The part of a wall that is neither of its sides at `points`.
fn wall_part(
    wall: &Wall,
    frame: Option<&OpeningFrame>,
    points: &[Vec3],
    normal: Vec3,
) -> Option<u32> {
    let normal = normal.normalize_or_zero();
    let top = wall.elevation + wall.height;
    if normal.y > 0.7 {
        let high = points.iter().any(|p| p.y > top - 2e-3);
        return Some(if high { TOP } else { REVEAL });
    }
    if normal.y < -0.7 {
        let low = points.iter().any(|p| p.y < wall.elevation + 2e-3);
        return Some(if low { BOTTOM } else { REVEAL });
    }
    let side = |p: &Vec3| {
        frame.is_none_or(|f| {
            f.frame
                .locate(p.xz())
                .is_some_and(|(_, _, distance)| distance < 0.03)
        })
    };
    let line = wall.polyline();
    let n = line.len();
    let tangents = [line[1] - line[0], line[n - 1] - line[n - 2]].map(|t| t.normalize_or(Vec2::X));
    let across = normal.xz().normalize_or_zero();
    let centre = points.iter().map(|p| p.xz()).sum::<Vec2>() / points.len().max(1) as f32;
    // Mitred ends lean, but never along the wall's own side.
    for (end, tangent, part) in [
        (wall.start, tangents[0], START),
        (wall.end, tangents[1], END),
    ] {
        if across.dot(tangent).abs() > 0.35 && centre.distance(end) < wall.thickness * 1.5 {
            let within = frame.is_some_and(|f| !points.iter().all(side) && in_hole(f, points));
            return Some(if within { REVEAL } else { part });
        }
    }
    if points.iter().all(side) {
        return None;
    }
    Some(REVEAL)
}

fn in_hole(frame: &OpeningFrame, points: &[Vec3]) -> bool {
    points.iter().any(|p| {
        frame
            .locate(*p)
            .is_some_and(|(_, t, y)| frame.cuts.iter().any(|c| c.contains(t, y)))
    })
}

impl MaterialSlots {
    /// Covers `target`. `base` numbers the faces, `sides` tells whether the
    /// second slot is another side of the same thing (walls, floors).
    pub fn paint(&mut self, target: Target, next: Option<SlotAssignment>, base: u64, sides: bool) {
        match target {
            Target::Face(face) => {
                self.faces.set(face, next);
                self.faces.base = base;
            }
            Target::Slot(slot) => self.set(slot, next),
            // The brush finds the wood of a window; its stone stays stone.
            Target::Whole if self.faces.base == STUFF => self.primary = next,
            Target::Whole => {
                if sides {
                    self.secondary.clone_from(&next);
                }
                self.primary = next;
                self.faces = default();
            }
        }
    }

    pub fn at(&self, target: Target) -> Option<&SlotAssignment> {
        match target {
            Target::Face(face) => self.faces.get(face),
            Target::Slot(slot) => self.get(slot),
            Target::Whole => self.primary.as_ref(),
        }
    }

    /// Everything assigned anywhere on the object.
    pub fn all(&self) -> impl Iterator<Item = &SlotAssignment> {
        [&self.primary, &self.secondary]
            .into_iter()
            .flatten()
            .chain(self.faces.of.iter().map(|(_, a)| a))
    }
}

/// For meshes taken apart by material: the triangles of the whole mesh each
/// of this one's stands for.
#[derive(Component, Clone, Default)]
pub(crate) struct SourceTriangles(pub Vec<u32>);

/// Sees an object whose mesh was taken apart by material as one.
#[derive(SystemParam)]
pub(crate) struct Wholes<'w, 's> {
    parts: Query<'w, 's, &'static ChildOf, With<crate::materials::MaterialFaceMesh>>,
    sources: Query<'w, 's, &'static SourceTriangles>,
}

impl Wholes<'_, '_> {
    /// The object that `entity` draws a part of, or `entity` itself.
    pub fn of(&self, entity: Entity) -> Entity {
        self.parts.get(entity).map_or(entity, ChildOf::parent)
    }

    /// The object that was hit and the triangle of its whole mesh.
    pub fn hit(&self, entity: Entity, hit: &RayMeshHit) -> (Entity, Option<usize>) {
        let triangle = hit
            .triangle_index
            .and_then(|t| match self.sources.get(entity) {
                Ok(source) => source.0.get(t).map(|t| *t as usize),
                Err(_) => Some(t),
            });
        (self.of(entity), triangle)
    }
}

/// How far a click with the brush reaches.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Reach {
    #[default]
    Face,
    /// All that carries on from the face: a curved front, the outside of a
    /// building.
    Connected,
    Object,
}

impl Reach {
    pub const ALL: [Self; 3] = [Self::Face, Self::Connected, Self::Object];

    pub fn label(self) -> &'static str {
        match self {
            Self::Face => "Face",
            Self::Connected => "Connected",
            Self::Object => "Object",
        }
    }

    pub fn hint(self) -> &'static str {
        match self {
            Self::Face => "Only the face under the pointer",
            Self::Connected => {
                "The faces that carry on from it: a rounded front, or a building's whole outside"
            }
            Self::Object => "The whole object",
        }
    }
}

/// One place paint goes: the object, its ID and the part.
pub(crate) type Spot = (Entity, ObjectId, Target);

#[derive(Resource, Default)]
pub struct Brush {
    pub material: Option<MaterialId>,
    /// Takes paint off instead.
    pub erase: bool,
    pub reach: Reach,
    /// What was painted last: its pattern can be turned and sized.
    last: Vec<Spot>,
    /// The pattern there now.
    pub pattern: Option<SlotAssignment>,
    /// A new pattern from the bar, and whether that is the end of the edit.
    pub request: Option<(SlotAssignment, bool)>,
    /// The objects as they were when an edit of the pattern began.
    adjusting: Option<Vec<(Entity, ObjectId, MaterialSlots)>>,
    /// Lay patterns by hand instead of painting.
    pub arranging: bool,
    hand: Option<pattern::Hand>,
    /// A button of the bar for the pattern being laid.
    pub tidy: Option<pattern::Tidy>,
    stroke: Option<Stroke>,
}

#[derive(Default)]
struct Stroke {
    /// Every object touched, as it was and as it is.
    objects: HashMap<Entity, (ObjectId, Option<MaterialSlots>, MaterialSlots)>,
    done: HashSet<(Entity, Target)>,
}

/// The paint a click would leave, shown in its true colours. The objects'
/// own data stays as it is.
#[derive(Resource, Default, Debug, PartialEq)]
pub(crate) struct PaintPreview {
    pub on: Vec<(Entity, Target, u64, bool)>,
    pub next: Option<SlotAssignment>,
}

impl PaintPreview {
    /// `slots` with the preview on top, where `entity` has one.
    pub fn over(&self, entity: Entity, slots: Option<&MaterialSlots>) -> Option<MaterialSlots> {
        let mut out = None;
        for (_, target, base, sides) in self.on.iter().filter(|(e, ..)| *e == entity) {
            out.get_or_insert_with(|| slots.cloned().unwrap_or_default())
                .paint(*target, self.next.clone(), *base, *sides);
        }
        out
    }
}

type Paintable<'a> = (
    &'a ObjectId,
    Option<&'a MaterialSlots>,
    Option<(&'a Wall, Option<&'a OpeningFrame>)>,
    Option<(&'a WallSurface, &'a WallPanels)>,
    Option<&'a Surface>,
    Option<&'a WallFixture>,
    Option<(&'a Mass, &'a MassMesh)>,
);

/// Tells which part of which object a ray hit.
#[derive(SystemParam)]
pub(crate) struct FacePick<'w, 's> {
    pub objects: Query<'w, 's, Paintable<'static>, Without<Ground>>,
    walls: Query<'w, 's, (Entity, &'static ObjectId, &'static Wall)>,
    parents: Query<'w, 's, &'static ChildOf>,
    names: Query<'w, 's, &'static Name>,
    seconds: Query<'w, 's, &'static RoofSecond>,
    gables: Query<'w, 's, &'static GableWall>,
    details: Query<'w, 's, &'static WallDetailMesh>,
    stuffs: Query<'w, 's, &'static Stuff>,
    sources: Query<'w, 's, &'static SourceTriangles>,
}

impl FacePick<'_, '_> {
    /// The object `entity` is part of.
    pub fn owner(&self, mut entity: Entity) -> Option<Entity> {
        loop {
            if self.objects.contains(entity) {
                return Some(entity);
            }
            entity = self.parents.get(entity).ok()?.parent();
        }
    }

    /// The triangle of the whole mesh that was hit.
    fn triangle(&self, entity: Entity, hit: &RayMeshHit) -> Option<usize> {
        let t = hit.triangle_index?;
        match self.sources.get(entity) {
            Ok(source) => source.0.get(t).map(|t| *t as usize),
            Err(_) => Some(t),
        }
    }

    fn faces<'a>(
        &self,
        item: &<Paintable<'a> as bevy::ecs::query::QueryData>::Item<'a, 'a>,
    ) -> Faces<'a> {
        let (_, _, wall, panels, _, _, mass) = item;
        Faces {
            mass: mass.map(|(_, mesh)| mesh),
            wall: *wall,
            panels: panels.filter(|(_, p)| !p.0.is_empty()).map(|(s, _)| s),
        }
    }

    pub fn target(&self, entity: Entity, hit: &RayMeshHit) -> Option<Spot> {
        let mut owner = self.owner(entity)?;
        let side = |face: Face| {
            Target::Slot(if face == Face::Right {
                SurfaceSlot::Secondary
            } else {
                SurfaceSlot::Primary
            })
        };
        // A gable is made of the wall it stands on.
        if let Some((host, face)) = self.gables.get(entity).ok().and_then(|g| g.host)
            && let Some((wall, id, _)) = self.walls.iter().find(|(_, id, _)| **id == host)
        {
            owner = wall;
            return Some((owner, *id, side(face)));
        }
        let item = self.objects.get(owner).ok()?;
        let faces = self.faces(&item);
        let (id, _, wall, _, surface, fixture, _) = item;
        let own = entity == owner || self.sources.contains(entity);
        let triangle = self.triangle(entity, hit);
        let target = if wall.is_some() {
            if let Ok(WallDetailMesh(part)) = self.details.get(entity) {
                side(match part {
                    Some(FacePart::B) => Face::Right,
                    _ => Face::Left,
                })
            } else if let Some(face) =
                triangle.and_then(|t| faces.face(t, &[hit.point], hit.normal))
            {
                Target::Face(face)
            } else {
                let frame = wall.and_then(|(_, f)| f);
                side(
                    frame
                        .and_then(|f| f.locate(hit.point))
                        .map_or(Face::Left, |l| l.0),
                )
            }
        } else if surface.is_some() {
            let below = self
                .seconds
                .get(owner)
                .is_ok_and(|s| own && triangle.is_some_and(|t| t >= s.0));
            Target::Slot(
                if below || self.gables.contains(entity) || hit.normal.y < -0.1 {
                    SurfaceSlot::Secondary
                } else {
                    SurfaceSlot::Primary
                },
            )
        } else if let Ok(stuff) = self.stuffs.get(entity) {
            stuff.target()
        } else if fixture.is_some()
            && self
                .names
                .get(entity)
                .is_ok_and(|n| n.as_str().eq_ignore_ascii_case("Glass"))
        {
            Target::Slot(SurfaceSlot::Secondary)
        } else if faces.mass.is_some() {
            Target::Face(faces.face(triangle?, &[hit.point], hit.normal)?)
        } else {
            Target::Slot(SurfaceSlot::Primary)
        };
        Some((owner, *id, target))
    }

    /// What numbers the faces of `entity`, and whether its two slots are
    /// sides of the same thing.
    pub fn base(&self, entity: Entity) -> (u64, bool) {
        self.objects.get(entity).map_or((0, false), |item| {
            let faces = self.faces(&item);
            if item.5.is_some_and(|f| f.design.is_some()) {
                return (STUFF, false);
            }
            (faces.topology(), item.2.is_some() || item.4.is_some())
        })
    }

    /// Every place a click on `spot` covers.
    pub fn reach(&self, spot: Spot, reach: Reach) -> Vec<Spot> {
        let (entity, id, target) = spot;
        match reach {
            Reach::Face => vec![spot],
            Reach::Object => vec![(entity, id, Target::Whole)],
            Reach::Connected => {
                let Ok((_, _, wall, panels, _, _, mass)) = self.objects.get(entity) else {
                    return vec![spot];
                };
                match target {
                    Target::Face(face) if mass.is_some() => {
                        let (mass, mesh) = mass.unwrap();
                        let second = mesh.second.and_then(|t| mesh.faces.get(t));
                        flood(mass, face as usize)
                            .into_iter()
                            .map(|f| f as u32)
                            .filter(|f| second.is_none_or(|s| (*f >= *s) == (face >= *s)))
                            .map(|f| (entity, id, Target::Face(f)))
                            .collect()
                    }
                    Target::Face(face) if face >= PANEL => {
                        let Some((surface, _)) = panels else {
                            return vec![spot];
                        };
                        flood(&surface.solid, (face - PANEL) as usize)
                            .into_iter()
                            .filter(|f| surface.split.get(*f) == Some(&true))
                            .map(|f| (entity, id, Target::Face(PANEL + f as u32)))
                            .collect()
                    }
                    Target::Slot(slot) if wall.is_some() => {
                        let walls: Vec<_> = self.walls.iter().map(|(e, i, w)| (e, *i, w)).collect();
                        run(&walls, entity, slot)
                            .into_iter()
                            .map(|(e, i, slot)| (e, i, Target::Slot(slot)))
                            .collect()
                    }
                    _ => vec![spot],
                }
            }
        }
    }
}

/// Faces that carry on smoothly from `from`.
pub(crate) fn flood(mass: &Mass, from: usize) -> Vec<usize> {
    // About 40 degrees: the steps of a round front, not its corners.
    const ALONG: f32 = 0.76;
    if from >= mass.faces.len() {
        return Vec::new();
    }
    let mut across: HashMap<(u32, u32), usize> = HashMap::new();
    for (f, face) in mass.faces.iter().enumerate() {
        for (i, &a) in face.iter().enumerate() {
            across.insert((a, face[(i + 1) % face.len()]), f);
        }
    }
    let normals: Vec<Vec3> = (0..mass.faces.len()).map(|f| mass.normal(f)).collect();
    let mut seen = HashSet::from([from]);
    let mut out = vec![from];
    let mut next = 0;
    while let Some(&f) = out.get(next) {
        next += 1;
        let face = &mass.faces[f];
        for (i, &a) in face.iter().enumerate() {
            if let Some(&g) = across.get(&(face[(i + 1) % face.len()], a))
                && normals[f].dot(normals[g]) > ALONG
                && seen.insert(g)
            {
                out.push(g);
            }
        }
    }
    out.sort_unstable();
    out
}

/// The walls that carry on from one side of `from`, round every corner, with
/// the side of each that faces the same way: a building's outside, or the
/// inside of a room.
fn run(
    walls: &[(Entity, ObjectId, &Wall)],
    from: Entity,
    slot: SurfaceSlot,
) -> Vec<(Entity, ObjectId, SurfaceSlot)> {
    let Some(first) = walls.iter().position(|(e, ..)| *e == from) else {
        return Vec::new();
    };
    // Directions leaving a wall's ends into it.
    let away = |w: &Wall, end: bool| {
        let line = w.polyline();
        let n = line.len();
        if end {
            line[n - 2] - line[n - 1]
        } else {
            line[1] - line[0]
        }
        .normalize_or(Vec2::X)
    };
    let mut out = vec![(from, walls[first].1, slot)];
    let mut seen = HashSet::from([(first, slot)]);
    // +1: the side to the left of start to end.
    let left = if slot == SurfaceSlot::Primary {
        1.0
    } else {
        -1.0
    };
    for forward in [true, false] {
        let (mut at, mut leaving_end) = (first, forward);
        // The side to keep to, seen in the direction of travel.
        let keep = if forward { left } else { -left };
        loop {
            let (_, _, wall) = walls[at];
            let corner = if leaving_end { wall.end } else { wall.start };
            let back = away(wall, leaving_end);
            let next = walls
                .iter()
                .enumerate()
                .filter(|(_, (_, _, w))| {
                    w.level == wall.level && (w.elevation - wall.elevation).abs() < 0.01
                })
                .flat_map(|(i, (_, _, w))| [(i, *w, false), (i, *w, true)])
                .filter(|(i, w, end)| {
                    (*i != at || *end != leaving_end)
                        && (if *end { w.end } else { w.start }).distance(corner) < 0.02
                })
                .min_by(|a, b| {
                    // The first wall met turning from this one over the side
                    // that is kept to.
                    let turn = |(_, w, end): &(usize, &Wall, bool)| {
                        let to = away(w, *end);
                        let angle = back.perp_dot(to).atan2(back.dot(to)) * -keep;
                        angle.rem_euclid(std::f32::consts::TAU)
                    };
                    turn(a).total_cmp(&turn(b))
                });
            let Some((i, _, met_end)) = next else {
                break;
            };
            // Met at its start, it is walked start to end.
            let side = if met_end { -keep } else { keep };
            let slot = if side > 0.0 {
                SurfaceSlot::Primary
            } else {
                SurfaceSlot::Secondary
            };
            if !seen.insert((i, slot)) {
                break;
            }
            out.push((walls[i].0, walls[i].1, slot));
            (at, leaving_end) = (i, !met_end);
        }
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn paint_tool(
    mut commands: Commands,
    mouse: Res<ButtonInput<MouseButton>>,
    keys: Res<ButtonInput<KeyCode>>,
    egui_input: Res<EguiWantsInput>,
    region: Res<ViewportRegion>,
    mut tool: ResMut<EditorTool>,
    mut brush: ResMut<Brush>,
    mut lib: ResMut<MaterialLibrary>,
    mut preview: ResMut<PaintPreview>,
    (mut history, mut history_requests, mut ghosts): (
        ResMut<History>,
        MessageReader<HistoryRequest>,
        ResMut<Ghosts>,
    ),
    (window, mut events, mut position): (
        Single<(Entity, &Window), With<PrimaryWindow>>,
        MessageReader<WindowEvent>,
        Local<Option<Vec2>>,
    ),
    camera: Single<(&Camera, &GlobalTransform), With<ViewportCamera>>,
    mut ray_cast: MeshRayCast,
    (drawn, meshes): (Query<(&Mesh3d, &GlobalTransform)>, Res<Assets<Mesh>>),
    pick: FacePick,
) {
    let (window_id, window) = *window;
    let buttons = crate::selection::pointer_buttons(window_id, &mut position, events.read());
    let mut show = PaintPreview::default();
    // Undo while painting, or another tool: what was painted stays put.
    let undone = history_requests.read().count() > 0;
    if undone {
        brush.stroke = None;
    }
    if *tool != EditorTool::Paint {
        finish(&mut brush, &mut history, &lib);
        brush.arranging = false;
        brush.hand = None;
        if !brush.last.is_empty() {
            brush.last.clear();
        }
        preview.set_if_neq(show);
        return;
    }
    if undone {
        brush.adjusting = None;
        brush.request = None;
    }
    if brush.last.iter().any(|(e, ..)| !pick.objects.contains(*e)) {
        brush.last.clear();
    }
    if undone || brush.last.is_empty() || !brush.arranging {
        brush.hand = None;
    }
    adjust(&mut commands, &mut brush, &mut history, &pick);
    if brush.material.is_none_or(|id| lib.get(id).is_none()) {
        brush.material = lib.selected.or_else(|| lib.list().first().map(|m| m.id));
    }
    let typing = egui_input.wants_any_keyboard_input();
    if keys.just_pressed(KeyCode::Escape) && !typing {
        if let Some(stroke) = brush.stroke.take() {
            for (entity, (_, before, _)) in stroke.objects {
                restore(&mut commands, entity, before);
            }
        } else if brush.arranging {
            brush.arranging = false;
        } else {
            *tool = EditorTool::Select;
        }
        preview.set_if_neq(show);
        return;
    }
    if !typing {
        if keys.just_pressed(KeyCode::KeyV) {
            brush.arranging = !brush.arranging;
        }
        for (key, reach) in [KeyCode::Digit1, KeyCode::Digit2, KeyCode::Digit3]
            .into_iter()
            .zip(Reach::ALL)
        {
            if keys.just_pressed(key) {
                brush.reach = reach;
            }
        }
        if keys.just_pressed(KeyCode::KeyN) {
            brush.erase = !brush.erase;
        }
    }

    let navigating = mouse.any_pressed([MouseButton::Right, MouseButton::Middle]);
    let cursor = buttons.press.or(window.cursor_position()).filter(|c| {
        region
            .0
            .is_some_and(|r| r.as_rect().contains(*c * window.scale_factor()))
    });
    let (camera, view) = *camera;
    let ray = cursor
        .filter(|_| !navigating && !egui_input.wants_any_pointer_input())
        .and_then(|c| camera.viewport_to_world(view, c).ok());
    let under = ray.and_then(|ray| {
        // The ground hides what is under it, but takes no paint.
        let settings = MeshRayCastSettings::default().always_early_exit();
        let visible = |e: Entity| pick.owner(e).is_some();
        let settings = settings.with_filter(&visible);
        let (entity, hit) = ray_cast.cast_ray(ray, &settings).first()?;
        Some((pick.target(*entity, hit)?, *entity, hit.clone()))
    });
    let spot = under.as_ref().map(|u| u.0);

    if let Some((entity, _, target)) = spot
        && brush.stroke.is_none()
        && !typing
    {
        let slots = pick.objects.get(entity).ok().and_then(|o| o.1);
        // Alt: take up the material that is there.
        if keys.any_pressed([KeyCode::AltLeft, KeyCode::AltRight]) {
            let there = slots.and_then(|s| s.at(target).or(s.primary.as_ref()));
            let named = there.and_then(|a| lib.get(a.material));
            ghosts.say(
                Fit::Snapped,
                named.map_or("Nothing painted here".to_owned(), |m| {
                    format!("Pick up {}", m.name)
                }),
            );
            if let Some(id) = named.map(|m| m.id)
                && buttons.press.is_some()
            {
                brush.material = Some(id);
                brush.erase = false;
                lib.selected = Some(id);
            }
            preview.set_if_neq(show);
            return;
        }
        // R: turn the pattern under the pointer.
        if keys.just_pressed(KeyCode::KeyR)
            && let Some(slots) = slots
            && let Some(mut next) = slots.at(target).cloned()
        {
            next.rotation_deg = (next.rotation_deg + 90.0).rem_euclid(360.0);
            let (base, sides) = pick.base(entity);
            let mut after = slots.clone();
            after.paint(target, Some(next), base, sides);
            history.record(Transaction::new(
                "Turn pattern",
                vec![Change::Materials {
                    id: spot.unwrap().1,
                    before: Some(slots.clone()),
                    after: after.clone(),
                }],
            ));
            commands.entity(entity).insert(after);
            brush.last = spot.into_iter().collect();
            return;
        }
    }

    if brush.arranging {
        finish(&mut brush, &mut history, &lib);
        let pointer = pattern::Pointer {
            at: cursor,
            ray,
            press: buttons.press.is_some() && ray.is_some(),
            release: buttons.release.is_some() || !mouse.pressed(MouseButton::Left),
            loose: crate::snapping::bypass_held(&keys),
            camera,
            view,
        };
        pattern::arrange(
            &mut brush,
            &pick,
            under,
            &pointer,
            &drawn,
            &meshes,
            &lib,
            &mut ghosts,
        );
        preview.set_if_neq(show);
        return;
    }

    let Some(def) = brush.material.and_then(|id| lib.get(id)) else {
        preview.set_if_neq(show);
        return;
    };
    let next = (!brush.erase).then(|| SlotAssignment::new(def.id, def.default_scale));
    if let Some(spot) = spot {
        let spots = pick.reach(spot, brush.reach);
        if buttons.press.is_some() {
            finish(&mut brush, &mut history, &lib);
            brush.stroke = Some(default());
            brush.last.clear();
        }
        if let Some(stroke) = &mut brush.stroke {
            let mut laid_now = Vec::new();
            for &(entity, id, target) in &spots {
                if !stroke.done.insert((entity, target)) {
                    continue;
                }
                let current = pick.objects.get(entity).ok().and_then(|o| o.1);
                let (_, _, now) = stroke.objects.entry(entity).or_insert_with(|| {
                    (id, current.cloned(), current.cloned().unwrap_or_default())
                });
                let (base, sides) = pick.base(entity);
                // The pattern keeps the size and turn it had there.
                let laid = next.clone().map(|next| match now.at(target) {
                    Some(there) if there.material == next.material => there.clone(),
                    _ => next,
                });
                now.paint(target, laid, base, sides);
                commands.entity(entity).insert(now.clone());
                if next.is_some() {
                    laid_now.push((entity, id, target));
                }
            }
            brush.last.extend(laid_now);
        } else {
            show.on = spots
                .iter()
                .map(|&(entity, _, target)| {
                    let (base, sides) = pick.base(entity);
                    (entity, target, base, sides)
                })
                .collect();
            show.next = next;
        }
    }
    if buttons.release.is_some() || !mouse.pressed(MouseButton::Left) {
        finish(&mut brush, &mut history, &lib);
    }
    preview.set_if_neq(show);
}

/// The paint seen on `target`: its own, or what covers the whole object.
/// `sides`: the other side of a wall or floor shows the main one until it
/// has its own.
fn effective(slots: &MaterialSlots, target: Target, sides: bool) -> Option<&SlotAssignment> {
    let whole = match target {
        Target::Face(_) => slots.faces.base != STUFF,
        Target::Slot(_) => sides,
        Target::Whole => false,
    };
    slots
        .at(target)
        .or_else(|| slots.primary.as_ref().filter(|_| whole))
}

/// Gives what was painted last the pattern the bar asks for, all of it, as
/// one undo step per edit.
fn adjust(commands: &mut Commands, brush: &mut Brush, history: &mut History, pick: &FacePick) {
    let slots = |e: Entity| pick.objects.get(e).ok().and_then(|o| o.1);
    let shown = brush
        .last
        .first()
        .and_then(|(e, _, target)| effective(slots(*e)?, *target, pick.base(*e).1))
        .cloned();
    if brush.pattern != shown {
        brush.pattern = shown;
    }
    let Some((next, done)) = brush.request.take() else {
        return;
    };
    let mut objects: Vec<(Entity, ObjectId, MaterialSlots)> = Vec::new();
    for &(entity, id, target) in &brush.last {
        let i = match objects.iter().position(|(e, ..)| *e == entity) {
            Some(i) => i,
            None => {
                let Some(slots) = slots(entity) else {
                    continue;
                };
                objects.push((entity, id, slots.clone()));
                objects.len() - 1
            }
        };
        let (base, sides) = pick.base(entity);
        if let Some(there) = effective(&objects[i].2, target, sides) {
            let next = SlotAssignment {
                material: there.material,
                ..next.clone()
            };
            objects[i].2.paint(target, Some(next), base, sides);
        }
    }
    let before = brush.adjusting.take().unwrap_or_else(|| {
        objects
            .iter()
            .filter_map(|(e, id, _)| Some((*e, *id, slots(*e)?.clone())))
            .collect()
    });
    for (entity, _, after) in &objects {
        commands.entity(*entity).insert(after.clone());
    }
    if !done {
        brush.adjusting = Some(before);
        return;
    }
    let changes = before
        .into_iter()
        .filter_map(|(entity, id, before)| {
            let after = objects.iter().find(|(e, ..)| *e == entity)?.2.clone();
            (before != after).then_some(Change::Materials {
                id,
                before: Some(before),
                after,
            })
        })
        .collect();
    history.record(Transaction::new("Adjust pattern", changes));
}

fn restore(commands: &mut Commands, entity: Entity, before: Option<MaterialSlots>) {
    let Ok(mut entity) = commands.get_entity(entity) else {
        return;
    };
    match before {
        Some(before) => entity.try_insert(before),
        None => entity.try_remove::<MaterialSlots>(),
    };
}

/// Ends a stroke as one undo step.
fn finish(brush: &mut Brush, history: &mut History, lib: &MaterialLibrary) {
    let Some(stroke) = brush.stroke.take() else {
        return;
    };
    let mut changes: Vec<_> = stroke
        .objects
        .into_values()
        .filter(|(_, before, after)| match before {
            Some(before) => before != after,
            None => !after.is_empty(),
        })
        .map(|(id, before, after)| Change::Materials { id, before, after })
        .collect();
    changes.sort_by_key(|c| match c {
        Change::Materials { id, .. } => id.0,
        _ => 0,
    });
    let name = brush.material.and_then(|id| lib.get(id));
    let label = match name {
        Some(m) if !brush.erase => format!("Paint {}", m.name),
        _ => "Remove paint".to_owned(),
    };
    history.record(Transaction::new(label, changes));
}

/// The solid an object's paint was last seen on, and what its paint became
/// through edits of its faces, to go back when they are taken back.
#[derive(Component)]
pub(crate) struct PaintMemory {
    solid: Mass,
    topology: u64,
    /// Paint before and after an edit of the faces.
    steps: Vec<[FacePaint; 2]>,
}

/// Keeps paint on its faces when an edit numbers them anew.
#[allow(clippy::type_complexity)]
fn carry_paint(
    mut commands: Commands,
    mut painted: Query<
        (
            Entity,
            &mut MaterialSlots,
            Option<(&Mass, Ref<MassMesh>)>,
            Option<Ref<WallSurface>>,
            Option<&mut PaintMemory>,
        ),
        Or<(With<MassMesh>, With<WallSurface>)>,
    >,
) {
    for (entity, mut slots, mass, panels, memory) in &mut painted {
        let wall = mass.is_none();
        if !slots.faces.numbered(wall) {
            continue;
        }
        let (solid, topology, fresh) = if let Some((mass, mesh)) = &mass {
            (*mass, mesh.topology, mesh.is_changed())
        } else if let Some(panels) = &panels {
            (&panels.solid, panels.topology, panels.is_changed())
        } else {
            continue;
        };
        if slots.faces.base == topology {
            match memory {
                Some(mut memory) if fresh || memory.topology != topology => {
                    memory.solid = solid.clone();
                    memory.topology = topology;
                }
                None => {
                    commands.entity(entity).insert(PaintMemory {
                        solid: solid.clone(),
                        topology,
                        steps: Vec::new(),
                    });
                }
                _ => {}
            }
            continue;
        }
        let before = slots.faces.clone();
        let Some(mut memory) = memory.filter(|m| m.topology == before.base) else {
            // Nothing tells which faces these were.
            slots.faces.of.retain(|(f, _)| wall && *f < PANEL);
            slots.faces.base = topology;
            continue;
        };
        let known = memory.steps.iter().rev().find_map(|[a, b]| {
            if *b == before && a.base == topology {
                Some(a)
            } else if *a == before && b.base == topology {
                Some(b)
            } else {
                None
            }
        });
        let after = known.cloned().unwrap_or_else(|| {
            let first = if wall { PANEL } else { 0 };
            let mut after = FacePaint {
                base: topology,
                of: before
                    .of
                    .iter()
                    .filter(|(f, _)| *f < first)
                    .cloned()
                    .collect(),
            };
            for (f, from) in inherit(&memory.solid, solid).into_iter().enumerate() {
                let paint = from.and_then(|g| before.get(first + g as u32));
                if let Some(paint) = paint {
                    after.of.push((first + f as u32, paint.clone()));
                }
            }
            after
        });
        if known_missing(&memory.steps, &before, &after) {
            memory.steps.push([before, after.clone()]);
            if memory.steps.len() > 16 {
                memory.steps.remove(0);
            }
        }
        memory.solid = solid.clone();
        memory.topology = topology;
        slots.faces = after;
    }
}

fn known_missing(steps: &[[FacePaint; 2]], before: &FacePaint, after: &FacePaint) -> bool {
    !steps
        .iter()
        .any(|[a, b]| (a == before && b == after) || (a == after && b == before))
}

/// For each face of `new`, the face of `old` it comes from.
pub(crate) fn inherit(old: &Mass, new: &Mass) -> Vec<Option<usize>> {
    let ring = |face: &[u32]| {
        let start = (0..face.len()).min_by_key(|&i| face[i]).unwrap_or(0);
        let mut ring = face.to_vec();
        ring.rotate_left(start);
        ring
    };
    let by_ring: HashMap<Vec<u32>, usize> = old
        .faces
        .iter()
        .enumerate()
        .map(|(f, face)| (ring(face), f))
        .collect();
    let old_normals: Vec<Vec3> = (0..old.faces.len()).map(|f| old.normal(f)).collect();
    // A point surely inside a face, also in one with a notch.
    let inside = |m: &Mass, f: usize| -> Option<Vec3> {
        let face = &m.faces[f];
        let at = |i: usize| m.vertices.get(face[i] as usize).copied();
        let points: Vec<Vec3> = (0..face.len()).map(at).collect::<Option<_>>()?;
        let (u, v) = m.basis(f);
        let flat: Vec<Vec2> = points
            .iter()
            .map(|p| Vec2::new(p.dot(u), p.dot(v)))
            .collect();
        crate::walls::geometry::triangulate(&flat)
            .into_iter()
            .map(|t| t.map(|i| points[i]))
            .max_by(|a, b| {
                let area = |t: &[Vec3; 3]| (t[1] - t[0]).cross(t[2] - t[0]).length_squared();
                area(a).total_cmp(&area(b))
            })
            .map(|[a, b, c]| (a + b + c) / 3.0)
    };
    let covers = |f: usize, p: Vec3| {
        let face = &old.faces[f];
        let n = old_normals[f];
        let Some(first) = face.first() else {
            return false;
        };
        if (p - old.vertices[*first as usize]).dot(n).abs() > 2e-3 {
            return false;
        }
        let (u, v) = old.basis(f);
        let q = Vec2::new(p.dot(u), p.dot(v));
        let mut odd = false;
        for (i, &a) in face.iter().enumerate() {
            let [a, b] = [a, face[(i + 1) % face.len()]].map(|i| {
                let p = old.vertices[i as usize];
                Vec2::new(p.dot(u), p.dot(v))
            });
            if (a.y > q.y) != (b.y > q.y) && q.x < (b.x - a.x) * (q.y - a.y) / (b.y - a.y) + a.x {
                odd = !odd;
            }
        }
        odd
    };
    let mut out: Vec<Option<usize>> = (0..new.faces.len())
        .map(|f| {
            let n = new.normal(f);
            let p = inside(new, f)?;
            (0..old.faces.len()).find(|&g| old_normals[g].dot(n) > 0.99 && covers(g, p))
        })
        .collect();
    let mut taken: HashSet<usize> = out.iter().flatten().copied().collect();
    // A face that moved: the same corners, or the same place in the list and
    // the same direction.
    for f in 0..new.faces.len() {
        if out[f].is_some() {
            continue;
        }
        let n = new.normal(f);
        let same = by_ring.get(&ring(&new.faces[f])).copied().or_else(|| {
            (f < old.faces.len() && old_normals[f].dot(n) > 0.99 && !taken.contains(&f))
                .then_some(f)
        });
        if let Some(g) = same {
            out[f] = Some(g);
            taken.insert(g);
        }
    }
    // One in between, like a bevel or the side of a recess, goes with the
    // faces round it: the one it shares the most of its edge with.
    let mut across: HashMap<(u32, u32), usize> = HashMap::new();
    for (f, face) in new.faces.iter().enumerate() {
        for (i, &a) in face.iter().enumerate() {
            across.insert((a, face[(i + 1) % face.len()]), f);
        }
    }
    for f in 0..new.faces.len() {
        if out[f].is_some() {
            continue;
        }
        let face = &new.faces[f];
        let mut share: Vec<(usize, f32)> = Vec::new();
        for (i, &a) in face.iter().enumerate() {
            let b = face[(i + 1) % face.len()];
            if let Some(g) = across.get(&(b, a)).and_then(|&g| out[g]) {
                let length = new.vertices[a as usize].distance(new.vertices[b as usize]);
                match share.iter_mut().find(|(h, _)| *h == g) {
                    Some((_, sum)) => *sum += length,
                    None => share.push((g, length)),
                }
            }
        }
        out[f] = share
            .into_iter()
            .reduce(|a, b| if b.1 > a.1 + 1e-4 { b } else { a })
            .map(|(g, _)| g);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::materials::tests::{spawn_wall, test_app};
    use crate::materials::{MaterialFaceMesh, MaterialSyncPass, SplitSource};
    use crate::scene::ObjectIds;

    fn block(w: f32, h: f32, d: f32) -> Mass {
        Mass::block(0, Vec3::new(w, h, d))
    }

    fn paint_app() -> App {
        let mut app = test_app();
        app.insert_resource(crate::walls::WallAssets {
            pane: default(),
            material: default(),
            detail: default(),
        })
        .init_resource::<PaintPreview>()
        .add_systems(
            PostUpdate,
            (crate::mass::rebuild, carry_paint)
                .chain()
                .before(MaterialSyncPass),
        );
        app
    }

    fn spawn(app: &mut App, mass: Mass) -> (Entity, ObjectId) {
        let id = app.world_mut().resource_mut::<ObjectIds>().next();
        let e = app
            .world_mut()
            .spawn((id, mass, Transform::IDENTITY, Visibility::Inherited))
            .id();
        app.update();
        (e, id)
    }

    fn material(app: &mut App, name: &str) -> SlotAssignment {
        let id = app
            .world_mut()
            .resource_mut::<MaterialLibrary>()
            .create(name);
        SlotAssignment::new(id, Vec2::ONE)
    }

    fn put(app: &mut App, e: Entity, face: u32, next: &SlotAssignment) {
        let base = topology(&app.world().get::<Mass>(e).unwrap().faces);
        let mut slots = app
            .world()
            .get::<MaterialSlots>(e)
            .cloned()
            .unwrap_or_default();
        slots.paint(Target::Face(face), Some(next.clone()), base, false);
        app.world_mut().entity_mut(e).insert(slots);
        app.update();
    }

    fn triangles(app: &App, e: Entity) -> usize {
        let mesh = &app.world().get::<Mesh3d>(e).unwrap().0;
        let mesh = app.world().resource::<Assets<Mesh>>().get(mesh).unwrap();
        mesh.indices().unwrap().len() / 3
    }

    fn parts(app: &mut App) -> Vec<Entity> {
        app.world_mut()
            .query_filtered::<Entity, With<MaterialFaceMesh>>()
            .iter(app.world())
            .collect()
    }

    fn toward(m: &Mass, dir: Vec3) -> usize {
        (0..m.faces.len())
            .max_by(|a, b| m.normal(*a).dot(dir).total_cmp(&m.normal(*b).dot(dir)))
            .unwrap()
    }

    #[test]
    fn painted_faces_are_drawn_apart_and_come_together_again() {
        let mut app = paint_app();
        let mass = block(2.0, 3.0, 1.0);
        let (top, east) = (toward(&mass, Vec3::Y), toward(&mass, Vec3::X));
        let (e, _) = spawn(&mut app, mass);
        assert_eq!(triangles(&app, e), 12);
        let whole = app.world().get::<Mesh3d>(e).unwrap().0.clone();
        let [brick, stone] = ["Brick", "Stone"].map(|n| material(&mut app, n));
        put(&mut app, e, top as u32, &brick);
        put(&mut app, e, east as u32, &brick);
        // One mesh per material, not per face.
        let two = parts(&mut app);
        assert_eq!(two.len(), 1);
        assert_eq!((triangles(&app, e), triangles(&app, two[0])), (8, 4));
        put(&mut app, e, east as u32, &stone);
        let three = parts(&mut app);
        assert_eq!(three.len(), 2);
        assert_eq!(triangles(&app, e), 8);
        // Each part still knows the triangles of the whole mesh.
        let faces = &app.world().get::<MassMesh>(e).unwrap().faces;
        let mut seen: Vec<u32> = Vec::new();
        for part in three.iter().chain([&e]) {
            let source = &app.world().get::<SourceTriangles>(*part).unwrap().0;
            assert_eq!(source.len(), triangles(&app, *part));
            seen.extend(source);
            if part != &e {
                let of: HashSet<u32> = source.iter().map(|t| faces[*t as usize]).collect();
                assert!(of == HashSet::from([top as u32]) || of == HashSet::from([east as u32]));
            }
        }
        seen.sort_unstable();
        assert_eq!(seen, (0..12).collect::<Vec<_>>());
        assert_eq!(app.world().get::<SplitSource>(e).unwrap().original, whole);
        // Without paint it is the one mesh it was.
        app.world_mut()
            .entity_mut(e)
            .insert(MaterialSlots::default());
        app.update();
        assert!(parts(&mut app).is_empty());
        assert_eq!(app.world().get::<Mesh3d>(e).unwrap().0, whole);
        assert!(app.world().get::<SplitSource>(e).is_none());
        assert!(app.world().get::<SourceTriangles>(e).is_none());
    }

    #[test]
    fn a_preview_shows_paint_and_changes_no_data() {
        let mut app = paint_app();
        let mass = block(2.0, 3.0, 1.0);
        let base = topology(&mass.faces);
        let top = toward(&mass, Vec3::Y) as u32;
        let (e, _) = spawn(&mut app, mass);
        let brick = material(&mut app, "Brick");
        *app.world_mut().resource_mut::<PaintPreview>() = PaintPreview {
            on: vec![(e, Target::Face(top), base, false)],
            next: Some(brick),
        };
        app.update();
        assert_eq!(parts(&mut app).len(), 1);
        assert!(app.world().get::<MaterialSlots>(e).is_none());
        *app.world_mut().resource_mut::<PaintPreview>() = default();
        app.update();
        assert!(parts(&mut app).is_empty());
        assert_eq!(triangles(&app, e), 12);
    }

    #[test]
    fn paint_stays_on_its_faces_while_they_are_cut_and_moved() {
        let mut app = paint_app();
        let mass = block(4.0, 3.0, 2.0);
        let (top, east) = (toward(&mass, Vec3::Y), toward(&mass, Vec3::X));
        let (e, _) = spawn(&mut app, mass.clone());
        let [brick, stone] = ["Brick", "Stone"].map(|n| material(&mut app, n));
        put(&mut app, e, top as u32, &brick);
        put(&mut app, e, east as u32, &stone);
        let painted = app.world().get::<MaterialSlots>(e).unwrap().clone();

        let paint_towards = |app: &App, dir: Vec3| {
            let mass = app.world().get::<Mass>(e).unwrap();
            let slots = app.world().get::<MaterialSlots>(e).unwrap();
            assert_eq!(slots.faces.base, topology(&mass.faces));
            (0..mass.faces.len())
                .filter(|f| mass.normal(*f).dot(dir) > 0.99)
                .map(|f| slots.faces.get(f as u32).map(|a| a.material))
                .collect::<Vec<_>>()
        };
        // Raising the roof keeps the numbers.
        let mut taller = mass.clone();
        taller.push_pull(top, 1.0);
        app.world_mut().entity_mut(e).insert(taller.clone());
        app.update();
        assert_eq!(paint_towards(&app, Vec3::Y), [Some(brick.material)]);
        // A recess on the painted side: every new face there is stone.
        let mut recessed = taller.clone();
        assert!(recessed.inset(east, 0.3) > 0.0);
        app.world_mut().entity_mut(e).insert(recessed);
        app.update();
        let sides = paint_towards(&app, Vec3::X);
        assert!(sides.len() > 1);
        assert!(sides.iter().all(|m| *m == Some(stone.material)));
        assert_eq!(paint_towards(&app, Vec3::Y), [Some(brick.material)]);
        assert!(paint_towards(&app, Vec3::Z).iter().all(Option::is_none));
        // Taking the edit back brings back exactly the paint there was.
        app.world_mut().entity_mut(e).insert(taller);
        app.update();
        assert_eq!(app.world().get::<MaterialSlots>(e), Some(&painted));
    }

    #[test]
    fn a_round_front_is_covered_at_once_but_not_its_ends() {
        let drum = Mass::prism(0, 24, 1.0, 0.0, 3.0);
        let side = toward(&drum, Vec3::X);
        assert_eq!(flood(&drum, side).len(), 24);
        assert_eq!(flood(&drum, toward(&drum, Vec3::Y)).len(), 1);
        let cube = block(1.0, 1.0, 1.0);
        assert_eq!(flood(&cube, 0), [0]);
    }

    #[test]
    fn connected_walls_are_covered_on_the_side_that_was_clicked() {
        // Two rooms side by side: six outer walls and one between them.
        let p = |x: f32, z: f32| Vec2::new(x, z);
        let lines = [
            (p(0., 0.), p(4., 0.)),
            (p(4., 0.), p(8., 0.)),
            (p(8., 0.), p(8., 5.)),
            (p(8., 5.), p(4., 5.)),
            // Drawn the other way round.
            (p(0., 5.), p(4., 5.)),
            (p(0., 5.), p(0., 0.)),
            (p(4., 0.), p(4., 5.)),
        ];
        let walls: Vec<Wall> = lines
            .into_iter()
            .map(|(start, end)| Wall {
                start,
                end,
                ..default()
            })
            .collect();
        let list: Vec<_> = walls
            .iter()
            .enumerate()
            .map(|(i, w)| {
                (
                    Entity::from_raw_u32(i as u32 + 1).unwrap(),
                    ObjectId(i as u64),
                    w,
                )
            })
            .collect();
        // Which side of a wall looks out of the building.
        let outer = |i: usize| {
            let w = &walls[i];
            let along = (w.end - w.start).normalize();
            let mid = w.start.midpoint(w.end);
            let mut out = mid + along.perp() * w.thickness * 0.5;
            if (out - p(4., 2.5)).abs().cmplt(p(4., 2.5)).all() {
                out = mid - along.perp() * w.thickness * 0.5;
            }
            let layout = crate::walls::geometry::Layout::new(&[(ObjectId(i as u64), *w)]);
            match layout.frame(0).locate(out).unwrap().0 {
                Face::Right => SurfaceSlot::Secondary,
                _ => SurfaceSlot::Primary,
            }
        };
        let mut got: Vec<_> = run(&list, list[0].0, outer(0))
            .into_iter()
            .map(|(_, id, slot)| (id.0 as usize, slot == SurfaceSlot::Primary))
            .collect();
        got.sort_unstable();
        let want: Vec<_> = (0..6)
            .map(|i| (i, outer(i) == SurfaceSlot::Primary))
            .collect();
        assert_eq!(got, want);
        // The inside of one room: its four walls, the middle one among them.
        let inside = match outer(0) {
            SurfaceSlot::Primary => SurfaceSlot::Secondary,
            SurfaceSlot::Secondary => SurfaceSlot::Primary,
        };
        let mut room: Vec<_> = run(&list, list[0].0, inside)
            .into_iter()
            .map(|(_, id, _)| id.0)
            .collect();
        room.sort_unstable();
        assert_eq!(room, [0, 4, 5, 6]);
    }

    #[test]
    fn the_other_side_shows_the_main_material_until_it_has_its_own() {
        let mut app = paint_app();
        let [main, own] = ["Plaster", "Brick"].map(|n| material(&mut app, n));
        let mut slots = MaterialSlots {
            primary: Some(main.clone()),
            ..default()
        };
        let other = Target::Slot(SurfaceSlot::Secondary);
        assert_eq!(effective(&slots, other, true), Some(&main));
        // The glass of a window has nothing of its frame's.
        assert_eq!(effective(&slots, other, false), None);
        slots.secondary = Some(own.clone());
        assert_eq!(effective(&slots, other, true), Some(&own));
    }

    #[test]
    fn a_walls_top_and_ends_take_paint_of_their_own() {
        let mut app = paint_app();
        let (e, _) = spawn_wall(&mut app, Vec2::ZERO, Vec2::new(4.0, 0.0));
        let whole = triangles(&app, e);
        let [render, brick, slate] = ["Render", "Brick", "Slate"].map(|n| material(&mut app, n));
        let mut slots = MaterialSlots {
            primary: Some(render.clone()),
            secondary: Some(render),
            ..default()
        };
        slots.paint(Target::Face(TOP), Some(slate), 0, true);
        slots.paint(Target::Face(START), Some(brick), 0, true);
        app.world_mut().entity_mut(e).insert(slots);
        app.update();
        let extra = parts(&mut app);
        // The other side, the top and one end.
        assert_eq!(extra.len(), 3);
        let sum: usize = extra.iter().map(|p| triangles(&app, *p)).sum();
        assert_eq!(sum + triangles(&app, e), whole);
        let mut at_end = 0;
        for part in extra {
            let mesh = &app.world().get::<Mesh3d>(part).unwrap().0;
            let mesh = app.world().resource::<Assets<Mesh>>().get(mesh).unwrap();
            let points = mesh
                .attribute(Mesh::ATTRIBUTE_POSITION)
                .and_then(|a| a.as_float3())
                .unwrap();
            let all = |f: fn(&[f32; 3]) -> bool| points.iter().all(f);
            at_end += usize::from(all(|p| p[0].abs() < 0.2) || all(|p| p[1] > 2.99));
        }
        assert_eq!(at_end, 2);
    }
}
