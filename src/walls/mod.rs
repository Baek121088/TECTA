//! Parametric walls: data, junction-aware mesh rebuilds, drawing (Phase 8),
//! junctions (Phase 9, see [`geometry`]) and editing (Phase 10).
//!
//! A wall is pure data ([`Wall`]); its mesh is regenerated from that data
//! and never edited directly. Connections are not stored: walls are joined
//! wherever their endpoints coincide or an endpoint lies on another wall's
//! line, so they survive undo, redo and deletion without bookkeeping.

pub mod detail;
mod edges;
pub mod fixtures;
pub mod geometry;
pub(crate) mod handles;
pub(crate) mod height;
mod opening_tool;
pub mod openings;
pub(crate) mod railing;
mod tool;

use std::collections::{HashMap, HashSet};

use bevy::asset::RenderAssetUsages;
use bevy::camera::visibility::VisibilitySystems;
use bevy::mesh::{Indices, PrimitiveTopology};
use bevy::prelude::*;

use crate::history::Change;
use crate::mass::panels::{WallPanels, WallSurface};
use crate::materials::MaterialSlots;
use crate::scene::ObjectId;

pub use edges::{EdgeSelection, EdgeTool};
pub use opening_tool::{OpeningEdit, OpeningRequest};
pub use tool::{EditorTool, WallDefaults, WallDraw, WallShape};

/// Snap radii in logical pixels.
const ENDPOINT_SNAP_PX: f32 = 12.0;
const LINE_SNAP_PX: f32 = 8.0;

pub struct WallsPlugin;

/// Wall tool and endpoint handle input; runs before the gizmo and picking.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct WallInputSystems;

/// Applies the open wall edit. Undo/redo runs after it, so a closing edit
/// can never overwrite an undo in the same frame.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct WallEditSystems;

impl Plugin for WallsPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<WallLines>()
            .init_resource::<WallRebuilds>()
            .init_resource::<WallEdit>()
            .add_plugins((
                tool::WallToolPlugin,
                handles::WallHandlesPlugin,
                edges::WallEdgesPlugin,
                opening_tool::OpeningToolPlugin,
                fixtures::WallFixturesPlugin,
            ))
            .add_systems(Startup, create_assets)
            .add_systems(
                Update,
                apply_wall_edit
                    .in_set(WallEditSystems)
                    .after(WallInputSystems)
                    .after(crate::gizmo::GizmoSystems),
            )
            .add_systems(
                bevy_egui::EguiPrimaryContextPass,
                height::overlay.after(crate::workspace::WorkspacePass),
            )
            .add_systems(
                PostUpdate,
                (
                    rebuild_walls.before(VisibilitySystems::CalculateBounds),
                    crate::copies::follow_joints
                        .after(rebuild_walls)
                        .before(crate::mass::rebuild),
                ),
            );
    }
}

/// A wall on its centre line, in meters. `start` and `end` are plan
/// coordinates (x, z); the wall rises `height` from `elevation`. With a
/// non-zero `bulge` the centre line is a circular arc through both ends;
/// the thickness stays constant along it.
#[derive(Component, Clone, Copy, Debug, PartialEq)]
pub struct Wall {
    pub level: u64,
    pub start: Vec2,
    pub end: Vec2,
    pub height: f32,
    pub thickness: f32,
    pub elevation: f32,
    /// Signed distance of the arc's middle from the chord; positive bends to
    /// the left of start → end. 0 is straight; at most half the chord.
    pub bulge: f32,
    /// Straight pieces an arc is built from.
    pub segments: u32,
    /// Radius of the rounded joint where this wall meets one other straight
    /// wall end to end (the larger of the two walls' radii is used).
    pub corner_radius: f32,
    /// Bevels of the wall's own edges and the junction edges it owns.
    pub bevel: EdgeBevels,
    /// Mouldings, panelling, cladding and coping generated on the faces.
    pub detail: detail::WallDetail,
    /// Windows, doors, niches and oculi cut through the wall.
    pub openings: openings::WallOpenings,
}

impl Default for Wall {
    fn default() -> Self {
        Self {
            level: 0,
            start: Vec2::ZERO,
            end: Vec2::X,
            height: 3.0,
            thickness: 0.2,
            elevation: 0.0,
            bulge: 0.0,
            segments: 24,
            corner_radius: 0.0,
            bevel: EdgeBevels::default(),
            detail: detail::WallDetail::default(),
            openings: openings::WallOpenings::default(),
        }
    }
}

/// Bevel of one wall edge. Generated, never applied to data: the wall's
/// footprint, height and connections are unchanged.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bevel {
    pub enabled: bool,
    pub width: f32,
    pub segments: u32,
    pub profile: BevelProfile,
}

impl Default for Bevel {
    fn default() -> Self {
        Self {
            enabled: false,
            width: 0.02,
            segments: 3,
            profile: BevelProfile::Round,
        }
    }
}

/// A face of a wall: its two long sides and its two end caps.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Face {
    Left,
    Right,
    Start,
    End,
}

impl Face {
    pub const ALL: [Face; 4] = [Face::Left, Face::Right, Face::Start, Face::End];

    fn index(self) -> usize {
        self as usize
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Left => "left",
            Self::Right => "right",
            Self::Start => "start",
            Self::End => "end",
        }
    }
}

/// One of a wall's twelve edges, named by the faces that meet there, so it
/// stays the same edge through length, thickness, height and curve edits.
/// Left and right are relative to start → end.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum WallEdge {
    /// Where `Face` meets the top.
    Top(Face),
    /// Where `Face` meets the bottom.
    Bottom(Face),
    /// Upright edge where an end cap (`end` 0 start, 1 end) meets a side.
    Vertical { end: u8, left: bool },
    /// Upright edge shared with another wall at this end and side.
    Junction { end: u8, left: bool },
}

impl WallEdge {
    pub const COUNT: usize = 16;

    pub fn index(self) -> usize {
        match self {
            Self::Top(face) => face.index(),
            Self::Bottom(face) => 4 + face.index(),
            Self::Vertical { end, left } => 8 + end as usize * 2 + usize::from(!left),
            Self::Junction { end, left } => 12 + end as usize * 2 + usize::from(!left),
        }
    }

    pub fn label(self) -> String {
        match self {
            Self::Top(face) => format!("top {}", face.label()),
            Self::Bottom(face) => format!("bottom {}", face.label()),
            Self::Vertical { end, left } => format!(
                "{} {} corner",
                if end == 0 { "start" } else { "end" },
                if left { "left" } else { "right" }
            ),
            Self::Junction { end, left } => format!(
                "{} {} junction",
                if end == 0 { "start" } else { "end" },
                if left { "left" } else { "right" }
            ),
        }
    }
}

/// Bevels of a wall's own edges and shared junctions, off by default.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct EdgeBevels(pub [Bevel; WallEdge::COUNT]);

impl EdgeBevels {
    pub fn get(&self, edge: WallEdge) -> Bevel {
        self.0[edge.index()]
    }

    pub fn set(&mut self, edge: WallEdge, bevel: Bevel) {
        self.0[edge.index()] = bevel;
    }

    /// The four top edges, as the Details "Top edges" preset edits them.
    pub fn tops() -> [WallEdge; 4] {
        Face::ALL.map(WallEdge::Top)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BevelProfile {
    Chamfer,
    Round,
}

impl BevelProfile {
    pub fn label(self) -> &'static str {
        match self {
            Self::Chamfer => "Flat cut",
            Self::Round => "Round",
        }
    }
}

/// Bulges smaller than this are straight.
const STRAIGHT_BULGE: f32 = 1e-4;
pub const MAX_ARC_SEGMENTS: u32 = 128;

impl Wall {
    /// Chord length between the ends.
    pub fn length(&self) -> f32 {
        self.start.distance(self.end)
    }

    pub fn endpoint(&self, end: usize) -> Vec2 {
        if end == 0 { self.start } else { self.end }
    }

    pub fn with_endpoint(mut self, end: usize, point: Vec2) -> Self {
        if end == 0 {
            self.start = point;
        } else {
            self.end = point;
        }
        self
    }

    /// Keeps the start, the direction and the curvature; moves the end.
    pub fn with_length(mut self, length: f32) -> Self {
        let dir = (self.end - self.start).normalize_or(Vec2::X);
        let ratio = length / self.length().max(1e-6);
        self.end = self.start + dir * length;
        self.bulge *= ratio;
        self
    }

    /// Bulge limited to a half circle.
    pub fn clamped_bulge(&self) -> f32 {
        let limit = self.length() * 0.5;
        self.bulge.clamp(-limit, limit)
    }

    pub fn is_curved(&self) -> bool {
        self.clamped_bulge().abs() > STRAIGHT_BULGE
    }

    /// Centre, radius and signed sweep (radians) of a curved wall.
    pub fn arc(&self) -> Option<(Vec2, f32, f32)> {
        if !self.is_curved() {
            return None;
        }
        let bulge = self.clamped_bulge();
        let chord = self.length();
        let radius = (chord * chord * 0.25 + bulge * bulge) / (2.0 * bulge.abs());
        let dir = (self.end - self.start) / chord;
        let left = Vec2::new(-dir.y, dir.x);
        let middle = (self.start + self.end) * 0.5 + left * bulge;
        let centre = middle - left * bulge.signum() * radius;
        let sweep = 2.0 * (self.start - centre).angle_to(middle - centre);
        Some((centre, radius, sweep))
    }

    /// The centre line as points from start to end (two for a straight wall).
    pub fn polyline(&self) -> Vec<Vec2> {
        let Some((centre, _, sweep)) = self.arc() else {
            return vec![self.start, self.end];
        };
        let n = self.segments.clamp(2, MAX_ARC_SEGMENTS);
        let from = self.start - centre;
        let mut points: Vec<Vec2> = (0..=n)
            .map(|k| centre + Vec2::from_angle(sweep * k as f32 / n as f32).rotate(from))
            .collect();
        // Exact ends, so joints keep coinciding.
        points[0] = self.start;
        points[n as usize] = self.end;
        points
    }

    /// Length along the centre line.
    pub fn path_length(&self) -> f32 {
        self.polyline()
            .windows(2)
            .map(|w| w[0].distance(w[1]))
            .sum()
    }

    /// Fraction (0–1) along the centre line of `p`, if `p` lies on it.
    pub fn locate(&self, p: Vec2) -> Option<f32> {
        let points = self.polyline();
        let total = self.path_length();
        if total < geometry::MIN_SIZE {
            return None;
        }
        let mut walked = 0.0;
        for w in points.windows(2) {
            let length = w[0].distance(w[1]);
            if length > 0.0 {
                let dir = (w[1] - w[0]) / length;
                let s = (p - w[0]).dot(dir);
                let tol = geometry::CONNECT_TOLERANCE;
                if (-tol..=length + tol).contains(&s)
                    && p.distance(w[0] + dir * s.clamp(0.0, length)) <= tol
                {
                    return Some(((walked + s.clamp(0.0, length)) / total).clamp(0.0, 1.0));
                }
            }
            walked += length;
        }
        None
    }

    /// Point at a fraction (0–1) along the centre line.
    pub fn point_at(&self, fraction: f32) -> Vec2 {
        let points = self.polyline();
        let mut remaining = fraction.clamp(0.0, 1.0) * self.path_length();
        for w in points.windows(2) {
            let length = w[0].distance(w[1]);
            if remaining <= length && length > 0.0 {
                return w[0].lerp(w[1], remaining / length);
            }
            remaining -= length;
        }
        self.end
    }
}

pub fn plan_to_world(p: Vec2, y: f32) -> Vec3 {
    Vec3::new(p.x, y, p.y)
}

#[derive(Resource)]
pub struct WallAssets {
    pub material: Handle<StandardMaterial>,
    /// Generated detail; its colour comes from the vertices.
    pub detail: Handle<StandardMaterial>,
    /// Window glass: it mirrors the sky, and shows the room a little dimmer.
    pub pane: Handle<StandardMaterial>,
}

/// The child entities holding a wall's generated detail meshes. Kept apart from
/// the wall mesh so selection outlines and edge picking see the wall only.
#[derive(Component)]
pub struct DetailChildren(Vec<(Option<detail::FacePart>, Entity)>);

/// Which faces of a wall had a material when its detail was last built.
#[derive(Component, Clone, Copy, PartialEq, Eq)]
pub(crate) struct DetailTint([bool; 2]);

/// Marks a wall's generated detail mesh; clicking it selects the wall.
/// Holds the face whose material the mesh is made of, if it follows one.
#[derive(Component)]
pub struct WallDetailMesh(pub Option<detail::FacePart>);

fn create_assets(mut commands: Commands, mut materials: ResMut<Assets<StandardMaterial>>) {
    commands.insert_resource(WallAssets {
        material: materials.add(StandardMaterial {
            base_color: Color::srgb(0.72, 0.72, 0.70),
            perceptual_roughness: 0.9,
            reflectance: 0.3,
            ..default()
        }),
        detail: materials.add(StandardMaterial {
            base_color: Color::WHITE,
            perceptual_roughness: 0.62,
            reflectance: 0.35,
            ..default()
        }),
        pane: materials.add(StandardMaterial {
            base_color: Color::srgba(0.016, 0.022, 0.02, 0.3),
            alpha_mode: AlphaMode::Premultiplied,
            perceptual_roughness: 0.04,
            reflectance: 0.6,
            ..default()
        }),
    });
}

/// Each wall's data as of its last rebuild, to find the neighbours of a
/// wall that moved away or was deleted.
#[derive(Resource, Default)]
pub(crate) struct WallLines(HashMap<Entity, Wall>);

/// How many wall meshes the last rebuild regenerated, and in total.
#[derive(Resource, Default, Debug)]
pub struct WallRebuilds {
    pub last: usize,
    pub total: u64,
}

/// Walls whose junctions may change when the `dirty` lines (old and new
/// positions of edited or deleted walls) change: those touching or
/// crossing any of them.
pub fn affected<T: Copy + Eq + std::hash::Hash>(dirty: &[Wall], walls: &[(T, Wall)]) -> HashSet<T> {
    walls
        .iter()
        .filter(|(_, wall)| {
            let line = wall.polyline();
            dirty.iter().any(|d| {
                let dirty_line = d.polyline();
                dirty_line.windows(2).any(|a| {
                    line.windows(2).any(|b| {
                        geometry::segment_distance(a[0], a[1], b[0], b[1])
                            <= geometry::CONNECT_TOLERANCE * 10.0
                    })
                })
            })
        })
        .map(|(key, _)| *key)
        .collect()
}

/// How far a wall's geometry reaches in plan: its centre line, half its
/// thickness, its corner rounding and a margin for junction tolerances.
fn reach(wall: &Wall) -> Rect {
    let line = wall.polyline();
    let (min, max) = line
        .iter()
        .fold((Vec2::INFINITY, Vec2::NEG_INFINITY), |(lo, hi), p| {
            (lo.min(*p), hi.max(*p))
        });
    let pad = wall.thickness.abs() * 0.5 + wall.corner_radius.max(0.0) + 0.25;
    if !(min.is_finite() && max.is_finite() && pad.is_finite()) {
        // Never leave a malformed wall out of a layout.
        return Rect::from_corners(Vec2::splat(-f32::MAX), Vec2::splat(f32::MAX));
    }
    Rect::from_corners(min - pad, max + pad)
}

fn overlaps(a: &Rect, b: &Rect) -> bool {
    a.min.x <= b.max.x && b.min.x <= a.max.x && a.min.y <= b.max.y && b.min.y <= a.max.y
}

pub fn build_mesh(data: geometry::MeshData) -> Mesh {
    let mut mesh = Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::default(),
    )
    .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, data.positions)
    .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, data.normals)
    .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, data.uvs)
    .with_inserted_indices(Indices::U32(data.indices));
    if !data.colors.is_empty() {
        mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, data.colors);
    }
    mesh
}

#[allow(clippy::too_many_arguments)]
/// Selectable edges of a wall, generated with its mesh (world space, at the
/// sharp position).
#[derive(Component, Default, Debug)]
pub struct WallEdgeLines {
    pub hidden: bool,
    pub lines: Vec<(WallEdge, [Vec3; 2])>,
    pub junction_widths: [Option<f32>; 4],
    pub paired_ends: [bool; 2],
}

impl WallEdgeLines {
    /// The first selected side supplies the complete profile for its pair.
    pub fn pair_bevels(&self, wall: &mut Wall, edges: &[WallEdge]) {
        for &edge in edges {
            if let WallEdge::Junction { end, left } = edge
                && self.paired_ends[end as usize]
            {
                wall.bevel.set(
                    WallEdge::Junction { end, left: !left },
                    wall.bevel.get(edge),
                );
            }
        }
    }
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub(crate) fn rebuild_walls(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    assets: Res<WallAssets>,
    changed: Query<(Entity, &Wall), Changed<Wall>>,
    mut removed: RemovedComponents<Wall>,
    walls: Query<(Entity, &ObjectId, &Wall)>,
    previous_edges: Query<&WallEdgeLines>,
    panels: Query<(Entity, Ref<WallPanels>), With<Wall>>,
    (detail_children, slots, tints): (
        Query<&DetailChildren>,
        Query<(Entity, &Wall, Option<&MaterialSlots>)>,
        Query<&DetailTint>,
    ),
    (fixtures, mut removed_fixtures, mut fixture_hosts): (
        Query<(Entity, &ObjectId, Ref<fixtures::WallFixture>)>,
        RemovedComponents<fixtures::WallFixture>,
        Local<HashMap<Entity, ObjectId>>,
    ),
    mut lines: ResMut<WallLines>,
    mut stats: ResMut<WallRebuilds>,
    mut holes: Option<ResMut<openings::HolePreview>>,
) {
    let mut dirty = Vec::new();
    let mut rebuild: HashSet<Entity> = HashSet::new();
    let mut dirty_fixture_hosts: HashSet<ObjectId> = HashSet::new();
    for entity in removed.read() {
        dirty.extend(lines.0.remove(&entity));
    }
    for (entity, wall) in &changed {
        dirty.extend(lines.0.insert(entity, *wall));
        dirty.push(*wall);
        rebuild.insert(entity);
    }
    // Face edits never move a junction. Only rebuild their own wall.
    for (entity, edits) in &panels {
        if edits.is_changed() {
            rebuild.insert(entity);
        }
    }
    // Cladding takes on the material of its face: build it again when a face
    // gains or loses one.
    let tint = |entity: Entity| {
        let slots = slots.get(entity).ok().and_then(|(_, _, s)| s);
        [
            slots.is_some_and(|s| s.primary.is_some()),
            slots.is_some_and(|s| s.secondary.is_some()),
        ]
    };
    for (entity, wall, _) in &slots {
        let before = tints.get(entity).map_or([false; 2], |t| t.0);
        if !wall.detail.is_empty() && before != tint(entity) {
            rebuild.insert(entity);
        }
    }
    for entity in removed_fixtures.read() {
        if let Some(old_host) = fixture_hosts.remove(&entity) {
            dirty_fixture_hosts.insert(old_host);
        }
    }
    for (entity, _, fixture) in &fixtures {
        if fixture.is_changed() {
            if let Some(old_host) = fixture_hosts.insert(entity, fixture.host) {
                dirty_fixture_hosts.insert(old_host);
            }
            dirty_fixture_hosts.insert(fixture.host);
        }
    }
    if !dirty_fixture_hosts.is_empty() {
        for (entity, id, _) in &walls {
            if dirty_fixture_hosts.contains(id) {
                rebuild.insert(entity);
            }
        }
    }
    if let Some(holes) = &mut holes
        && (holes.want.is_some() || holes.shown.is_some())
    {
        let want = holes.want.take();
        if want != holes.shown {
            rebuild.extend(
                [&want, &holes.shown]
                    .into_iter()
                    .flatten()
                    .map(|h| h.wall)
                    .filter(|e| walls.contains(*e)),
            );
            holes.shown = want;
        }
    }
    if dirty.is_empty() && rebuild.is_empty() {
        stats.last = 0;
        return;
    }
    let all: Vec<(Entity, ObjectId, Wall)> = walls.iter().map(|(e, id, w)| (e, *id, *w)).collect();
    let keyed: Vec<(Entity, Wall)> = all.iter().map(|(e, _, w)| (*e, *w)).collect();
    rebuild.extend(affected(&dirty, &keyed));

    let mut extra_openings: HashMap<ObjectId, Vec<(ObjectId, openings::Opening)>> = HashMap::new();
    for (_, id, fixture) in &fixtures {
        extra_openings
            .entry(fixture.host)
            .or_default()
            .push((*id, fixture.as_opening()));
    }
    if let Some(holes) = &holes {
        for (entity, id, _) in &all {
            holes.cut(*entity, *id, &mut extra_openings);
        }
    }
    for list in extra_openings.values_mut() {
        list.sort_by_key(|(id, _)| *id);
    }

    let mut groups = std::collections::BTreeMap::<u64, Vec<_>>::new();
    for item in all {
        groups.entry(item.2.level).or_default().push(item);
    }
    for (level, level_all) in groups {
        // Lay out only the walls around the edit: junctions, roundings,
        // tees and detail joins all need contact, so walls beyond the
        // second ring cannot change the result. A whole-level layout costs
        // O(n²) and made each edit in a 400-wall scene take ~30 ms.
        let seeds: Vec<Rect> = level_all
            .iter()
            .filter(|(entity, ..)| rebuild.contains(entity))
            .map(|(_, _, wall)| reach(wall))
            .chain(dirty.iter().filter(|w| w.level == level).map(reach))
            .collect();
        if seeds.is_empty() {
            continue;
        }
        let boxes: Vec<Rect> = level_all.iter().map(|(_, _, wall)| reach(wall)).collect();
        let ring1: Vec<usize> = (0..level_all.len())
            .filter(|&i| seeds.iter().any(|s| overlaps(&boxes[i], s)))
            .collect();
        let ring1_boxes: Vec<Rect> = ring1.iter().map(|&i| boxes[i]).collect();
        let ring2: Vec<usize> = (0..level_all.len())
            .filter(|&i| ring1_boxes.iter().any(|b| overlaps(&boxes[i], b)))
            .collect();
        let in_ring1: HashSet<Entity> = ring1.iter().map(|&i| level_all[i].0).collect();
        let mut subset: Vec<_> = ring2.iter().map(|&i| level_all[i]).collect();
        let mut scene: Vec<(ObjectId, Wall)> = subset.iter().map(|(_, id, w)| (*id, *w)).collect();
        let mut layout = geometry::Layout::new_with_openings(&scene, &extra_openings);
        // A nearby junction along the same face can limit a bevel's width
        // without its wall touching the wall that moved. Only ring-one
        // walls have all their neighbours in the layout.
        let narrowed: Vec<_> = subset
            .iter()
            .enumerate()
            .filter_map(|(index, (entity, _, wall))| {
                (in_ring1.contains(entity)
                    && !rebuild.contains(entity)
                    && wall.bevel.0[WallEdge::COUNT - 4..]
                        .iter()
                        .any(|bevel| bevel.enabled)
                    && previous_edges
                        .get(*entity)
                        .is_ok_and(|old| old.junction_widths != layout.junction_widths(index)))
                .then_some(*wall)
            })
            .collect();
        if !narrowed.is_empty() {
            rebuild.extend(affected(&narrowed, &keyed));
        }
        // A wall to rebuild outside ring one needs the whole level.
        if level_all
            .iter()
            .any(|(entity, ..)| rebuild.contains(entity) && !in_ring1.contains(entity))
        {
            subset = level_all.clone();
            scene = subset.iter().map(|(_, id, w)| (*id, *w)).collect();
            layout = geometry::Layout::new_with_openings(&scene, &extra_openings);
        }
        let level_walls: Vec<Wall> = scene.iter().map(|(_, w)| *w).collect();
        for (index, (entity, _, wall)) in subset.iter().enumerate() {
            if !rebuild.contains(entity) {
                continue;
            }
            let data = layout.mesh(index);
            let edits = panels.get(*entity).ok();
            let mut owner = commands.entity(*entity);
            owner.remove::<bevy::camera::primitives::Aabb>();
            let mesh = if let Some((surface, replacement)) = WallSurface::generate(
                &layout,
                index,
                wall,
                &data,
                edits.as_ref().map(|(_, p)| &**p),
            ) {
                owner.insert(surface);
                replacement.unwrap_or_else(|| build_mesh(data))
            } else {
                owner.remove::<WallSurface>();
                build_mesh(data)
            };
            let clear = openings::clearances(layout.frame(index), layout.cuts(index));
            let mut generated = detail::build_clear(&level_walls, index, &clear);
            layout.dress(index, &mut generated);
            let mut old = detail_children
                .get(*entity)
                .map_or_else(|_| Vec::new(), |c| c.0.clone());
            let mut kept = Vec::new();
            let assigned = tint(*entity);
            for (face, data, colors) in generated.parts(assigned) {
                let detail_mesh =
                    Mesh3d(meshes.add(
                        build_mesh(data).with_inserted_attribute(Mesh::ATTRIBUTE_COLOR, colors),
                    ));
                let child = if let Some(i) = old.iter().position(|(f, _)| *f == face) {
                    let child = old.swap_remove(i).1;
                    commands.entity(child).try_insert(detail_mesh);
                    child
                } else {
                    commands
                        .spawn((
                            Name::new("Detail"),
                            WallDetailMesh(face),
                            detail_mesh,
                            MeshMaterial3d(assets.detail.clone()),
                            Transform::default(),
                            ChildOf(*entity),
                        ))
                        .id()
                };
                kept.push((face, child));
            }
            for (_, child) in old {
                commands.entity(child).try_despawn();
            }
            commands
                .entity(*entity)
                .insert((DetailChildren(kept), DetailTint(assigned)));
            commands.entity(*entity).insert((
                Mesh3d(meshes.add(mesh)),
                MeshMaterial3d(assets.material.clone()),
                WallEdgeLines {
                    hidden: false,
                    lines: layout.edge_lines(index),
                    junction_widths: layout.junction_widths(index),
                    paired_ends: layout.paired_ends(index),
                },
                openings::OpeningFrame {
                    frame: layout.frame(index).clone(),
                    cuts: layout.cuts(index).to_vec(),
                },
            ));
        }
    }
    stats.last = rebuild.len();
    stats.total += rebuild.len() as u64;
}

/// An edit of wall data in progress (endpoint drag or Details field) that
/// keeps connected walls attached. Callers set the new data of the walls
/// they edit; every other wall with an endpoint on an edited wall's start
/// line follows it, keeping its relative position along that wall.
#[derive(Resource, Default)]
pub struct WallEdit {
    session: Option<Session>,
}

struct Session {
    start: Vec<(ObjectId, Wall)>,
    targets: HashMap<ObjectId, Wall>,
    closing: bool,
}

impl WallEdit {
    pub fn is_open(&self) -> bool {
        self.session.is_some()
    }

    /// Opens a session over all walls, if none is open.
    pub fn begin(&mut self, walls: impl IntoIterator<Item = (ObjectId, Wall)>) {
        if self.session.is_none() {
            self.session = Some(Session {
                start: walls.into_iter().collect(),
                targets: HashMap::new(),
                closing: false,
            });
        }
    }

    /// The wall's data when the session opened.
    pub fn start_of(&self, id: ObjectId) -> Option<Wall> {
        let session = self.session.as_ref()?;
        session
            .start
            .iter()
            .find(|(i, _)| *i == id)
            .map(|(_, w)| *w)
    }

    /// Walls as they were when the session opened.
    pub fn start_walls(&self) -> &[(ObjectId, Wall)] {
        self.session.as_ref().map_or(&[], |s| s.start.as_slice())
    }

    pub fn set(&mut self, id: ObjectId, wall: Wall) {
        if let Some(session) = &mut self.session
            && geometry::is_valid(&wall)
        {
            session.targets.insert(id, wall);
        }
    }

    /// Closes the session and returns its changes; the final data is
    /// applied this frame.
    pub fn finish(&mut self) -> Vec<Change> {
        let Some(session) = &mut self.session else {
            return Vec::new();
        };
        session.closing = true;
        resolve(&session.start, &session.targets)
            .into_iter()
            .zip(&session.start)
            .filter(|(after, (_, before))| after != before)
            .map(|(after, (id, before))| Change::Wall {
                id: *id,
                before: *before,
                after,
            })
            .collect()
    }

    /// Closes the session and restores every wall's start data.
    pub fn cancel(&mut self) {
        if let Some(session) = &mut self.session {
            session.targets.clear();
            session.closing = true;
        }
    }
}

/// Final data of every session wall: the targets, plus followers.
fn resolve(start: &[(ObjectId, Wall)], targets: &HashMap<ObjectId, Wall>) -> Vec<Wall> {
    let moved: Vec<(ObjectId, Wall, Wall)> = start
        .iter()
        .filter_map(|(id, before)| targets.get(id).map(|after| (*id, *before, *after)))
        .collect();
    start
        .iter()
        .map(|(id, before)| {
            let others: Vec<(Wall, Wall)> = moved
                .iter()
                .filter(|(other, w, _)| other != id && w.level == before.level)
                .map(|(_, b, a)| (*b, *a))
                .collect();
            match targets.get(id) {
                // An edited wall's untouched ends still follow the others,
                // so walls edited together stay joined.
                Some(target) => {
                    let mut wall = *target;
                    for end in 0..2 {
                        if target.endpoint(end) == before.endpoint(end)
                            && let Some(p) = follow_point(before.endpoint(end), &others)
                        {
                            wall = wall.with_endpoint(end, p);
                        }
                    }
                    if geometry::is_valid(&wall) {
                        wall
                    } else {
                        *target
                    }
                }
                None => follow(*before, &others),
            }
        })
        .collect()
}

/// Moves `wall`'s endpoints that lay on a moved wall's old line to the same
/// relative place on its new line (corners keep meeting, T stems stay on
/// their host).
pub fn follow(mut wall: Wall, moved: &[(Wall, Wall)]) -> Wall {
    for end in 0..2 {
        if let Some(p) = follow_point(wall.endpoint(end), moved) {
            wall = wall.with_endpoint(end, p);
        }
    }
    wall
}

/// Where `p` goes if it lay on a moved wall's old line.
fn follow_point(p: Vec2, moved: &[(Wall, Wall)]) -> Option<Vec2> {
    let tol = geometry::CONNECT_TOLERANCE;
    for (before, after) in moved {
        // Exact endpoints map exactly, so corners keep coinciding.
        if p.distance(before.start) <= tol {
            return Some(after.start);
        }
        if p.distance(before.end) <= tol {
            return Some(after.end);
        }
        // Along the centre line (straight or curved): same relative place.
        if let Some(fraction) = before.locate(p) {
            return Some(after.point_at(fraction));
        }
    }
    None
}

fn apply_wall_edit(mut edit: ResMut<WallEdit>, mut walls: Query<(&ObjectId, &mut Wall)>) {
    let Some(session) = &edit.session else {
        return;
    };
    let resolved: HashMap<ObjectId, Wall> = session
        .start
        .iter()
        .map(|(id, _)| *id)
        .zip(resolve(&session.start, &session.targets))
        .collect();
    for (id, mut wall) in &mut walls {
        if let Some(target) = resolved.get(id) {
            wall.set_if_neq(*target);
        }
    }
    if session.closing {
        edit.session = None;
    }
}

/// How a drawn or dragged point was placed.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SnapKind {
    Endpoint,
    Line,
    Grid,
    Free,
}

/// Snaps a plan point: to a wall endpoint near the cursor, else onto a
/// wall's line (a T junction), else to the grid. `grid` is `None` when
/// snapping is off; `bypass` (Ctrl) disables all snapping.
pub fn snap_point(
    raw: Vec2,
    cursor: Vec2,
    project: impl Fn(Vec3) -> Option<Vec2>,
    walls: &[(ObjectId, Wall)],
    exclude: impl Fn(ObjectId) -> bool,
    grid: Option<f32>,
    bypass: bool,
) -> (Vec2, SnapKind) {
    if bypass {
        return (raw, SnapKind::Free);
    }
    let candidates = walls
        .iter()
        .filter(|(id, w)| !exclude(*id) && geometry::is_valid(w));
    let mut best: Option<(f32, Vec2)> = None;
    for (_, wall) in candidates.clone() {
        for p in [wall.start, wall.end] {
            if let Some(screen) = project(plan_to_world(p, wall.elevation)) {
                let d = screen.distance(cursor);
                if d <= ENDPOINT_SNAP_PX && best.is_none_or(|(b, _)| d < b) {
                    best = Some((d, p));
                }
            }
        }
    }
    if let Some((_, p)) = best {
        return (p, SnapKind::Endpoint);
    }
    for (_, wall) in candidates {
        // Onto the centre line the geometry uses (an arc's straight pieces).
        for piece in wall.polyline().windows(2) {
            let length = piece[0].distance(piece[1]);
            if length <= 0.0 {
                continue;
            }
            let dir = (piece[1] - piece[0]) / length;
            let s = (raw - piece[0]).dot(dir).clamp(0.0, length);
            let p = piece[0] + dir * s;
            let tol = geometry::CONNECT_TOLERANCE;
            if p.distance(wall.start) <= tol || p.distance(wall.end) <= tol {
                continue;
            }
            if let Some(screen) = project(plan_to_world(p, wall.elevation)) {
                let d = screen.distance(cursor);
                if d <= LINE_SNAP_PX && best.is_none_or(|(b, _)| d < b) {
                    best = Some((d, p));
                }
            }
        }
    }
    if let Some((_, p)) = best {
        return (p, SnapKind::Line);
    }
    match grid {
        Some(step) => (
            Vec2::new(
                crate::snapping::snap(raw.x, step),
                crate::snapping::snap(raw.y, step),
            ),
            SnapKind::Grid,
        ),
        None => (raw, SnapKind::Free),
    }
}

/// Where the cursor ray meets the horizontal plane at `elevation`, in plan
/// coordinates; `None` behind the camera or at grazing angles.
pub fn plan_hit(ray: Ray3d, elevation: f32) -> Option<Vec2> {
    if ray.direction.y.abs() < 0.02 {
        return None;
    }
    let t = (elevation - ray.origin.y) / ray.direction.y;
    (t > 0.0 && t < 10_000.0).then(|| {
        let p = ray.origin + *ray.direction * t;
        Vec2::new(p.x, p.z)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wall(x0: f32, z0: f32, x1: f32, z1: f32) -> Wall {
        Wall {
            start: Vec2::new(x0, z0),
            end: Vec2::new(x1, z1),
            height: 3.0,
            thickness: 0.2,
            elevation: 0.0,
            ..Wall::default()
        }
    }

    #[test]
    fn rebuild_scope_is_touching_walls_only() {
        let walls = [
            (1, wall(0.0, 0.0, 4.0, 0.0)),   // edited
            (2, wall(4.0, 0.0, 4.0, 4.0)),   // corner neighbour
            (3, wall(2.0, 0.0, 2.0, -3.0)),  // T stem on the edited wall
            (4, wall(10.0, 0.0, 14.0, 0.0)), // far away
            (5, wall(0.0, 5.0, 4.0, 5.0)),   // parallel, not touching
        ];
        let set = affected(&[walls[0].1], &walls);
        assert_eq!(set, HashSet::from([1, 2, 3]));
        // A deleted wall's old line still finds its old neighbours.
        let set = affected(&[wall(4.0, 0.0, 4.0, 4.0)], &walls[2..]);
        assert!(set.is_empty());
    }

    #[test]
    fn rebuild_system_touches_affected_walls_only() {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, AssetPlugin::default()))
            .init_asset::<Mesh>()
            .init_asset::<StandardMaterial>()
            .init_resource::<WallLines>()
            .init_resource::<WallRebuilds>()
            .add_systems(Startup, create_assets)
            .add_systems(Update, rebuild_walls);
        let spawn = |app: &mut App, id: u64, w: Wall| app.world_mut().spawn((ObjectId(id), w)).id();
        let a = spawn(&mut app, 1, wall(0.0, 0.0, 4.0, 0.0));
        let b = spawn(&mut app, 2, wall(4.0, 0.0, 4.0, 4.0));
        let far = spawn(&mut app, 3, wall(20.0, 0.0, 24.0, 0.0));
        app.update();
        assert_eq!(app.world().resource::<WallRebuilds>().last, 3);
        for e in [a, b, far] {
            assert!(
                app.world().get::<Mesh3d>(e).is_some(),
                "every wall gets a mesh"
            );
            assert!(
                app.world()
                    .get::<WallEdgeLines>(e)
                    .is_some_and(|l| !l.lines.is_empty()),
                "and its selectable edges"
            );
        }
        app.update();
        assert_eq!(
            app.world().resource::<WallRebuilds>().last,
            0,
            "nothing changed"
        );

        // Editing `a` rebuilds `a` and its corner neighbour, not the far wall.
        let mesh_far = app.world().get::<Mesh3d>(far).unwrap().0.clone();
        app.world_mut().get_mut::<Wall>(a).unwrap().height = 2.0;
        app.update();
        assert_eq!(app.world().resource::<WallRebuilds>().last, 2);
        assert_eq!(app.world().get::<Mesh3d>(far).unwrap().0, mesh_far);
        // Thickness, corner radius and curve edits rebuild the junction live.
        let edits: [fn(&mut Wall); 3] = [
            |w| w.thickness = 0.4,
            |w| w.corner_radius = 0.5,
            |w| w.bulge = 0.8,
        ];
        for edit in edits {
            edit(&mut app.world_mut().get_mut::<Wall>(a).unwrap());
            app.update();
            assert_eq!(app.world().resource::<WallRebuilds>().last, 2);
        }

        // Deleting `a` rebuilds its old neighbour.
        app.world_mut().entity_mut(a).despawn();
        app.update();
        assert_eq!(app.world().resource::<WallRebuilds>().last, 1);
    }

    #[test]
    fn corner_follows_dragged_endpoint() {
        let a = wall(0.0, 0.0, 4.0, 0.0);
        let b = wall(4.0, 0.0, 4.0, 4.0);
        let moved = a.with_endpoint(1, Vec2::new(5.0, 1.0));
        let followed = follow(b, &[(a, moved)]);
        assert_eq!(followed.start, Vec2::new(5.0, 1.0));
        assert_eq!(followed.end, b.end);
    }

    #[test]
    fn t_stem_stays_on_moved_host() {
        let host = wall(0.0, 0.0, 4.0, 0.0);
        let stem = wall(1.0, 0.0, 1.0, 3.0); // a quarter along the host
        let moved = Wall {
            start: Vec2::new(0.0, 2.0),
            end: Vec2::new(8.0, 2.0),
            ..host
        };
        let followed = follow(stem, &[(host, moved)]);
        assert_eq!(followed.start, Vec2::new(2.0, 2.0));
        assert_eq!(followed.end, stem.end);
        // Unconnected walls do not move.
        let far = wall(10.0, 10.0, 12.0, 10.0);
        assert_eq!(follow(far, &[(host, moved)]), far);
    }

    #[test]
    fn session_resolves_and_reports_changes() {
        let mut edit = WallEdit::default();
        let (a, b) = (wall(0.0, 0.0, 4.0, 0.0), wall(4.0, 0.0, 4.0, 4.0));
        edit.begin([(ObjectId(1), a), (ObjectId(2), b)]);
        edit.set(ObjectId(1), a.with_length(6.0));
        // Invalid targets (zero length) are ignored.
        edit.set(ObjectId(1), a.with_endpoint(1, a.start));
        let changes = edit.finish();
        assert_eq!(changes.len(), 2, "the edited wall and its corner neighbour");
        let Change::Wall { after, .. } = &changes[1] else {
            panic!("wall change expected");
        };
        assert_eq!(after.start, Vec2::new(6.0, 0.0));
    }

    #[test]
    fn walls_edited_together_stay_joined() {
        let (a, b) = (wall(0.0, 0.0, 4.0, 0.0), wall(4.0, 0.0, 4.0, 4.0));
        let mut edit = WallEdit::default();
        edit.begin([(ObjectId(1), a), (ObjectId(2), b)]);
        edit.set(ObjectId(1), a.with_length(6.0));
        edit.set(ObjectId(2), b.with_length(5.0));
        let changes = edit.finish();
        let after = |id: u64| {
            changes.iter().find_map(|c| match c {
                Change::Wall { id: i, after, .. } if i.0 == id => Some(*after),
                _ => None,
            })
        };
        let (a2, b2) = (after(1).unwrap(), after(2).unwrap());
        assert_eq!(b2.start, a2.end, "the shared corner stays shared");
        assert_eq!(a2.end, Vec2::new(6.0, 0.0));

        // A closed loop of four walls, all lengthened, stays closed.
        let square = [
            wall(0.0, 0.0, 4.0, 0.0),
            wall(4.0, 0.0, 4.0, 4.0),
            wall(4.0, 4.0, 0.0, 4.0),
            wall(0.0, 4.0, 0.0, 0.0),
        ];
        let start: Vec<(ObjectId, Wall)> = square
            .iter()
            .enumerate()
            .map(|(i, w)| (ObjectId(i as u64), *w))
            .collect();
        let targets: HashMap<ObjectId, Wall> = start
            .iter()
            .map(|(id, w)| (*id, w.with_length(5.0)))
            .collect();
        let resolved = resolve(&start, &targets);
        for i in 0..4 {
            assert_eq!(
                resolved[i].end,
                resolved[(i + 1) % 4].start,
                "joint {i} stays shared"
            );
        }
    }

    #[test]
    fn snapping_priority() {
        let walls = [(ObjectId(1), wall(0.0, 0.0, 4.0, 0.0))];
        // Screen = plan × 100 px.
        let project = |p: Vec3| Some(Vec2::new(p.x, p.z) * 100.0);
        let at = |p: Vec2| (p, p * 100.0);
        let (raw, cursor) = at(Vec2::new(4.05, 0.05));
        let snapped = snap_point(raw, cursor, project, &walls, |_| false, Some(0.5), false);
        assert_eq!(snapped, (Vec2::new(4.0, 0.0), SnapKind::Endpoint));
        let (raw, cursor) = at(Vec2::new(2.33, 0.04));
        let snapped = snap_point(raw, cursor, project, &walls, |_| false, Some(0.5), false);
        assert_eq!(snapped.1, SnapKind::Line);
        assert!((snapped.0 - Vec2::new(2.33, 0.0)).length() < 1e-6);
        let (raw, cursor) = at(Vec2::new(2.33, 1.4));
        let snapped = snap_point(raw, cursor, project, &walls, |_| false, Some(0.5), false);
        assert_eq!(snapped, (Vec2::new(2.5, 1.5), SnapKind::Grid));
        let snapped = snap_point(raw, cursor, project, &walls, |_| false, Some(0.5), true);
        assert_eq!(snapped, (raw, SnapKind::Free));
    }

    fn after_of(changes: &[Change], id: u64) -> Option<Wall> {
        changes.iter().find_map(|c| match c {
            Change::Wall { id: i, after, .. } if i.0 == id => Some(*after),
            _ => None,
        })
    }

    #[test]
    fn thickness_and_bevel_edits_keep_connections() {
        let (a, b) = (wall(0.0, 0.0, 4.0, 0.0), wall(4.0, 0.0, 4.0, 4.0));
        let mut edit = WallEdit::default();
        edit.begin([(ObjectId(1), a), (ObjectId(2), b)]);
        let thick = Wall {
            thickness: 0.5,
            bevel: {
                let mut bevel = EdgeBevels::default();
                bevel.set(
                    WallEdge::Top(Face::Left),
                    Bevel {
                        enabled: true,
                        ..Bevel::default()
                    },
                );
                bevel
            },
            ..a
        };
        edit.set(ObjectId(1), thick);
        let changes = edit.finish();
        assert_eq!(changes.len(), 1, "the neighbour's data is unchanged");
        let Change::Wall { before, after, .. } = changes[0] else {
            panic!("wall change expected");
        };
        assert_eq!((before, after), (a, thick), "one undoable change");
    }

    #[test]
    fn walls_on_a_curve_follow_its_bend() {
        let arc = Wall {
            bulge: 1.0,
            ..wall(0.0, 0.0, 4.0, 0.0)
        };
        // A stem starting a quarter along the curve.
        let on = arc.point_at(0.25);
        assert!(arc.locate(on).is_some_and(|f| (f - 0.25).abs() < 1e-3));
        let stem = wall(on.x, on.y, on.x, on.y + 3.0);
        let mut edit = WallEdit::default();
        edit.begin([(ObjectId(1), arc), (ObjectId(2), stem)]);
        let bent = Wall { bulge: 1.8, ..arc };
        edit.set(ObjectId(1), bent);
        let changes = edit.finish();
        let moved = after_of(&changes, 2).expect("the stem follows");
        assert!(bent.locate(moved.start).is_some(), "still on the curve");
        assert_eq!(moved.end, stem.end, "its far end stays");
        // A corner at the curve's end stays exact.
        assert_eq!(bent.polyline().last(), Some(&bent.end));
    }

    #[test]
    fn length_edit_keeps_the_curve_shape() {
        let arc = Wall {
            bulge: 1.0,
            ..wall(0.0, 0.0, 4.0, 0.0)
        };
        let longer = arc.with_length(8.0);
        assert_eq!(longer.end, Vec2::new(8.0, 0.0));
        assert!((longer.bulge - 2.0).abs() < 1e-5);
        assert!(longer.path_length() > longer.length());
    }

    /// Profiling (Phase 30): a 400-wall district with arched openings.
    /// Run with `cargo test --release --locked -- --ignored --nocapture
    /// wall_rebuild_profile`.
    #[test]
    #[ignore = "profiling, not a check"]
    fn wall_rebuild_profile() {
        use std::time::Instant;
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, AssetPlugin::default()))
            .init_asset::<Mesh>()
            .init_asset::<StandardMaterial>()
            .init_resource::<WallLines>()
            .init_resource::<WallRebuilds>()
            .add_systems(Startup, create_assets)
            .add_systems(Update, rebuild_walls);
        let mut id = 0;
        let mut first = None;
        for i in 0..10 {
            for j in 0..10 {
                let (x, z) = (i as f32 * 6.0, j as f32 * 6.0);
                let corners = [(x, z), (x + 4.0, z), (x + 4.0, z + 4.0), (x, z + 4.0)];
                for k in 0..4 {
                    let (a, b) = (corners[k], corners[(k + 1) % 4]);
                    let mut w = wall(a.0, a.1, b.0, b.1);
                    if k % 2 == 0 {
                        w.openings.add(openings::Opening {
                            at: 2.0,
                            ..default()
                        });
                    }
                    id += 1;
                    let e = app.world_mut().spawn((ObjectId(id), w)).id();
                    first.get_or_insert(e);
                }
            }
        }
        app.update();
        let start = Instant::now();
        app.update();
        let idle = start.elapsed();
        // Respawn-free full rebuild: touch every wall.
        let start = Instant::now();
        let mut walls = app.world_mut().query::<&mut Wall>();
        for mut w in walls.iter_mut(app.world_mut()) {
            w.set_changed();
        }
        app.update();
        let full = start.elapsed();
        let start = Instant::now();
        app.world_mut()
            .get_mut::<Wall>(first.unwrap())
            .unwrap()
            .height = 3.2;
        app.update();
        let edit = start.elapsed();
        let rebuilt = app.world().resource::<WallRebuilds>().last;
        println!(
            "walls {id}: full rebuild {full:?}, one edit {edit:?} ({rebuilt} rebuilt), idle frame {idle:?}"
        );
    }

    /// Edits lay out only the walls around them (Phase 30). Every wall an
    /// edit rebuilds must come out exactly as a whole-level layout makes it.
    #[test]
    fn local_layout_matches_whole_level_layout() {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, AssetPlugin::default()))
            .init_asset::<Mesh>()
            .init_asset::<StandardMaterial>()
            .init_resource::<WallLines>()
            .init_resource::<WallRebuilds>()
            .add_systems(Startup, create_assets)
            .add_systems(Update, rebuild_walls);
        // Three rooms sharing walls (tees and corners), an arc, a rounded
        // corner, bevelled junctions, openings and a second level.
        let mut walls = vec![
            wall(0.0, 0.0, 12.0, 0.0),
            wall(12.0, 0.0, 12.0, 4.0),
            wall(12.0, 4.0, 0.0, 4.0),
            wall(0.0, 4.0, 0.0, 0.0),
            wall(4.0, 0.0, 4.0, 4.0),
            wall(8.0, 0.0, 8.0, 4.0),
            wall(12.0, 4.0, 16.0, 8.0),
            wall(16.0, 8.0, 20.0, 8.0),
            wall(30.0, 0.0, 34.0, 0.0),
        ];
        walls[2].openings.add(openings::Opening {
            at: 6.0,
            ..default()
        });
        walls[6].bulge = 1.0;
        walls[6].segments = 8;
        walls[7].corner_radius = 0.6;
        for w in &mut walls[..4] {
            for bevel in &mut w.bevel.0[WallEdge::COUNT - 4..] {
                bevel.enabled = true;
                bevel.width = 0.05;
            }
        }
        let mut upper = wall(0.0, 0.0, 12.0, 0.0);
        upper.level = 1;
        walls.push(upper);
        let entities: Vec<Entity> = walls
            .iter()
            .enumerate()
            .map(|(i, w)| app.world_mut().spawn((ObjectId(i as u64 + 1), *w)).id())
            .collect();
        app.update();
        for (step, &edited) in entities.iter().enumerate() {
            {
                let mut w = app.world_mut().get_mut::<Wall>(edited).unwrap();
                w.height += 0.1;
                w.thickness = if step % 2 == 0 { 0.25 } else { 0.2 };
            }
            app.update();
            let mut query = app.world_mut().query::<(&ObjectId, &Wall, &Mesh3d)>();
            let mut rows: Vec<(ObjectId, Wall, Handle<Mesh>)> = query
                .iter(app.world())
                .map(|(id, w, m)| (*id, *w, m.0.clone()))
                .collect();
            rows.sort_by_key(|(id, ..)| *id);
            for level in [0, 1] {
                let scene: Vec<(ObjectId, Wall)> = rows
                    .iter()
                    .filter(|(_, w, _)| w.level == level)
                    .map(|(id, w, _)| (*id, *w))
                    .collect();
                let layout = geometry::Layout::new_with_openings(&scene, &HashMap::new());
                let handles = rows.iter().filter(|(_, w, _)| w.level == level);
                for (index, (id, _, handle)) in handles.enumerate() {
                    let mesh = app.world().resource::<Assets<Mesh>>().get(handle).unwrap();
                    let Some(bevy::mesh::VertexAttributeValues::Float32x3(positions)) =
                        mesh.attribute(Mesh::ATTRIBUTE_POSITION)
                    else {
                        panic!("positions");
                    };
                    assert_eq!(
                        positions,
                        &layout.mesh(index).positions,
                        "wall {} after editing wall {}",
                        id.0,
                        step + 1
                    );
                }
            }
        }
    }
}
