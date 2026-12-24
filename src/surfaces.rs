//! Planar wall faces and their derived floor/ceiling meshes.
pub(crate) mod dome;
pub(crate) mod draw;
pub(crate) mod form;
mod height;
pub(crate) mod holes;
mod inspector;
mod part_tool;
pub(crate) mod parts;
pub(crate) mod profile;
mod roof_handles;
mod skeleton;
pub(crate) mod trim;
use crate::{
    history::{Change, History, ObjectSnapshot, Transaction},
    scene::{ObjectId, ObjectIds},
    walls::{
        Wall, WallAssets, build_mesh,
        geometry::{self, MeshData},
        plan_to_world,
    },
};
use bevy::prelude::*;
use bevy_egui::{EguiContexts, EguiPrimaryContextPass, egui};
pub(crate) use part_tool::{PartEdit, PartRequest};
use parts::{Fitted, RoofParts};
pub(crate) use parts::{MAX_PARTS, PartKind, RoofPart};

/// Which of a roof's parts fit on it (by slot) and the plan point their
/// positions are measured from, worked out from the data alone.
pub(crate) fn fit_parts<'a>(
    s: &Surface,
    rooms: &Rooms,
    others: impl Iterator<Item = &'a Surface>,
) -> Result<([bool; MAX_PARTS], Vec2), &'static str> {
    let plan = resolve(s, rooms, others)?;
    let centre = dome::centroid(&plan.points).map_or(Vec2::ZERO, |(c, _)| c);
    let made = plan.build_full()?;
    Ok((parts::fits(&made.fitted), centre))
}
use profile::Finial;
pub(crate) use profile::{Profile, Shape};

const EPS: f32 = geometry::CONNECT_TOLERANCE;
pub struct SurfacesPlugin;
impl Plugin for SurfacesPlugin {
    fn build(&self, app: &mut App) {
        part_tool::plugin(app);
        draw::plugin(app);
        app.init_resource::<SurfacePanel>()
            .init_resource::<Rooms>()
            .init_resource::<Preview>()
            .init_resource::<RoofDrag>()
            .add_systems(
                EguiPrimaryContextPass,
                (height::overlay, roof_handles::overlay, panel, sync_preview)
                    .chain()
                    .after(crate::workspace::WorkspacePass),
            )
            .add_systems(
                PostUpdate,
                rebuild.before(bevy::camera::visibility::VisibilitySystems::CalculateBounds),
            );
    }
}
#[derive(Resource, Default)]
pub struct SurfacePanel {
    pub open: bool,
    pub(crate) dock: Option<egui::Rect>,
    draft: Option<(Option<ObjectId>, Surface)>,
    paused: bool,
    manual: bool,
    mode: usize,
    ceiling_profile: Profile,
    roof_profile: Option<Profile>,
    roof_form: Option<form::Form>,
    editing: Option<ObjectId>,
    loaded: Option<Surface>,
    text: String,
    thickness: Option<f32>,
    elevation: f32,
    room: usize,
    error: String,
    /// Apply drops the floor openings of the surface being edited.
    drop_holes: bool,
}
#[derive(Component, Clone, Debug, PartialEq)]
pub struct Surface {
    pub level: u64,
    pub source: Vec<ObjectId>,
    pub polygon: Vec<Vec2>,
    pub ceiling: bool,
    pub roof: bool,
    pub profile: Profile,
    pub thickness: f32,
    pub elevation: f32,
    /// Dormers, cross gables, chimneys and skylights on a roof.
    pub parts: RoofParts,
    /// What a built-up roof is covered with and how it ends.
    pub form: form::Form,
    /// Openings through a floor or a flat ceiling (stairwells), as outlines
    /// in plan. They stay where they were cut.
    pub holes: Vec<Vec<Vec2>>,
}
// A new preview has no ObjectId so it never enters the scene tree, history
// or selection. An edit replaces only the resolved mesh inputs.
#[derive(Component)]
struct Temporary;
#[derive(Resource, Default, PartialEq)]
pub(crate) struct Preview(Option<(ObjectId, Surface)>);
impl Preview {
    fn effective<'a>(&'a self, id: Option<&ObjectId>, model: &'a Surface) -> &'a Surface {
        self.0
            .as_ref()
            .filter(|(key, _)| Some(key) == id)
            .map_or(model, |(_, value)| value)
    }
}
fn sync_preview(
    panel: Res<SurfacePanel>,
    mut preview: ResMut<Preview>,
    mut commands: Commands,
    mut temp: Query<(Entity, &mut Surface), With<Temporary>>,
) {
    let draft = panel.draft.as_ref().filter(|_| panel.open && !panel.paused);
    preview.set_if_neq(Preview(
        draft.and_then(|(id, s)| id.map(|key| (key, s.clone()))),
    ));
    let new = draft.filter(|(id, _)| id.is_none()).map(|(_, s)| s);
    if let Some((e, mut s)) = temp.iter_mut().next() {
        if let Some(value) = new {
            if *s != *value {
                *s = value.clone();
            }
        } else {
            commands.entity(e).despawn();
        }
    } else if let Some(value) = new {
        commands.spawn((Temporary, value.clone(), Transform::default()));
    }
}

#[derive(Clone, Debug)]
pub struct Room {
    pub shell: Vec<ObjectId>,
    pub perimeter: Vec<ObjectId>,
    pub lid: Option<Vec<Vec2>>,
    pub level: u64,
    pub source: Vec<ObjectId>,
    pub polygon: Vec<Vec2>,
    pub base: f32,
    pub top: f32,
}
#[derive(Resource, Default)]
pub struct Rooms(pub Vec<Room>, pub Vec<Room>);

pub(crate) fn clean(mut points: Vec<Vec2>) -> Option<Vec<Vec2>> {
    if points.len() > 4096
        || points
            .iter()
            .any(|p| !p.is_finite() || p.abs().max_element() > 1e6)
    {
        return None;
    }
    if points.len() > 1 && points[0].distance(*points.last()?) < EPS {
        points.pop();
    }
    let mut i = 0;
    while i < points.len() && points.len() >= 3 {
        let n = points.len();
        let a = points[i] - points[(i + n - 1) % n];
        let b = points[(i + 1) % n] - points[i];
        if a.length() < EPS || b.length() < EPS {
            return None;
        }
        if a.perp_dot(b).abs() < 1e-6 * a.length() * b.length() {
            if a.dot(b) < 0. {
                return None;
            }
            points.remove(i);
            i = i.saturating_sub(1);
        } else {
            i += 1;
        }
    }
    let n = points.len();
    if n < 3 || geometry::signed_area(&points).abs() < 1e-5 {
        return None;
    }
    for i in 0..n {
        for j in i + 2..n {
            if i == 0 && j == n - 1 {
                continue;
            }
            if geometry::segment_distance(
                points[i],
                points[(i + 1) % n],
                points[j],
                points[(j + 1) % n],
            ) < EPS
            {
                return None;
            }
        }
    }
    if geometry::signed_area(&points) < 0. {
        points.reverse();
    }
    (geometry::triangulate(&points).len() == n - 2).then_some(points)
}

fn manual_polygon(text: &str) -> Option<Vec<Vec2>> {
    let points = text
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|line| {
            let mut v = line
                .split(|c: char| c == ',' || c.is_whitespace())
                .filter(|s| !s.is_empty());
            let p = Vec2::new(v.next()?.parse().ok()?, v.next()?.parse().ok()?);
            v.next().is_none().then_some(p)
        })
        .collect::<Option<Vec<_>>>()?;
    clean(points)
}

// Split at intersections, then walk the next clockwise half-edge at each
// vertex. Only positive cycles bound rooms. Prune dead-end partitions first.
#[cfg(test)]
fn rooms(walls: &[(ObjectId, Wall)]) -> Vec<Room> {
    boundaries(walls).0
}
pub(crate) fn boundaries(walls: &[(ObjectId, Wall)]) -> Rooms {
    let valid: Vec<(ObjectId, Wall)> = walls
        .iter()
        .copied()
        .filter(|(_, w)| geometry::is_valid(w))
        .collect();
    if valid.is_empty() {
        return Rooms::default();
    }
    // Separate walls whose vertical ranges do not overlap into elementary
    // elevation bands so non-overlapping same-level walls never cut or
    // deduplicate each other in the 2D plan graph.
    let mut cuts = Vec::with_capacity(valid.len() * 2);
    for &(_, w) in &valid {
        cuts.push(w.elevation);
        cuts.push(w.elevation + w.height);
    }
    cuts.sort_by(f32::total_cmp);
    cuts.dedup_by(|a, b| (*a - *b).abs() <= EPS);
    let mut seen_slices = std::collections::HashSet::new();
    let mut seen_rooms = std::collections::HashSet::new();
    let mut seen_shells = std::collections::HashSet::new();
    let mut result = Rooms::default();
    for band in cuts.windows(2) {
        if band[1] - band[0] <= EPS {
            continue;
        }
        let mid = 0.5 * (band[0] + band[1]);
        let slice: Vec<(ObjectId, Wall)> = valid
            .iter()
            .copied()
            .filter(|(_, w)| w.elevation < mid && w.elevation + w.height > mid)
            .collect();
        if slice.is_empty() {
            continue;
        }
        let mut key: Vec<ObjectId> = slice.iter().map(|(id, _)| *id).collect();
        key.sort();
        if !seen_slices.insert(key) {
            continue;
        }
        let part = boundaries_slice(&slice);
        for room in part.0 {
            if seen_rooms.insert(room.source.clone()) {
                result.0.push(room);
            }
        }
        for shell in part.1 {
            if seen_shells.insert(shell.source.clone()) {
                result.1.push(shell);
            }
        }
    }
    result.0.sort_by(|a, b| a.source.cmp(&b.source));
    result.1.sort_by(|a, b| a.source.cmp(&b.source));
    result
}

fn boundaries_slice(walls: &[(ObjectId, Wall)]) -> Rooms {
    if walls.is_empty() {
        return Rooms::default();
    }
    let segments = geometry::Layout::new(walls).boundary_segments();
    let mut outside = std::collections::HashSet::new();
    let mut vertices: Vec<Vec2> = Vec::new();
    let mut adj: Vec<Vec<(usize, ObjectId)>> = Vec::new();
    for &(a, b, id) in &segments {
        let d = b - a;
        let mut cuts = vec![0., 1.];
        for &(c, e, _) in &segments {
            let v = e - c;
            let den = d.perp_dot(v);
            if den.abs() < 1e-9 {
                continue;
            }
            let t = (c - a).perp_dot(v) / den;
            let u = (c - a).perp_dot(d) / den;
            if (0.0..1.).contains(&t) && (-EPS..=1. + EPS).contains(&u) {
                cuts.push(t);
            }
        }
        cuts.sort_by(f32::total_cmp);
        let mut prev: Option<usize> = None;
        for t in cuts {
            let point = a.lerp(b, t);
            let j = vertices
                .iter()
                .position(|p| p.distance(point) < EPS)
                .unwrap_or_else(|| {
                    vertices.push(point);
                    adj.push(vec![]);
                    vertices.len() - 1
                });
            if let Some(i) = prev
                && i != j
                && !adj[i].iter().any(|x| x.0 == j)
            {
                adj[i].push((j, id));
                adj[j].push((i, id));
            }
            prev = Some(j);
        }
    }
    while let Some(i) = adj.iter().position(|list| list.len() == 1) {
        let j = adj[i].pop().unwrap().0;
        adj[j].retain(|e| e.0 != i);
    }
    for (i, list) in adj.iter_mut().enumerate() {
        list.sort_by(|a, b| {
            (vertices[a.0] - vertices[i])
                .to_angle()
                .total_cmp(&(vertices[b.0] - vertices[i]).to_angle())
        });
    }
    // Associate interior rooms with their outer walk even when no wall
    // of the room touches the exterior.
    let mut component = vec![None; adj.len()];
    for root in 0..adj.len() {
        if component[root].is_some() {
            continue;
        }
        let mut stack = vec![root];
        while let Some(i) = stack.pop() {
            if component[i].is_some() {
                continue;
            }
            component[i] = Some(root);
            stack.extend(adj[i].iter().map(|e| e.0));
        }
    }
    let mut visited = std::collections::HashSet::new();
    let mut loops = vec![];
    let mut result = Rooms::default();
    for (i, list) in adj.iter().enumerate() {
        for &(j, id) in list {
            let (mut a, mut b, mut edge) = (i, j, id);
            let (mut polygon, mut source) = (vec![], vec![]);
            while visited.insert((a, b)) {
                polygon.push(vertices[a]);
                source.push(edge);
                let next = &adj[b];
                let k = next.iter().position(|x| x.0 == a).unwrap();
                a = b;
                (b, edge) = next[(k + next.len() - 1) % next.len()];
            }
            if polygon.len() < 3 || geometry::signed_area(&polygon).abs() < 1e-5 {
                continue;
            }
            let shell = geometry::signed_area(&polygon) < 0.;
            if shell {
                // Reverse the clockwise outside walk, keeping wall ids
                // aligned with their outgoing segments.
                polygon.reverse();
                source.reverse();
                source.rotate_left(1);
                for k in 0..polygon.len() {
                    outside.insert((
                        source[k],
                        polygon[k].to_array().map(f32::to_bits),
                        polygon[(k + 1) % polygon.len()]
                            .to_array()
                            .map(f32::to_bits),
                    ));
                }
            }
            loops.push((component[i], shell, polygon, source));
        }
    }
    let mut perimeter = std::collections::HashSet::new();
    let mut shells = std::collections::HashMap::new();
    let mut owners = vec![];
    for (key, shell, path, mut source) in loops {
        let Some(polygon) = clean(path.clone()) else {
            continue;
        };
        let widths: Vec<_> = source
            .iter()
            .enumerate()
            .map(|(i, id)| {
                let end = path[(i + 1) % path.len()];
                if outside.contains(&(
                    *id,
                    path[i].to_array().map(f32::to_bits),
                    end.to_array().map(f32::to_bits),
                )) {
                    perimeter.insert(*id);
                    walls.iter().find(|(key, _)| key == id).unwrap().1.thickness * 0.5
                } else {
                    0.
                }
            })
            .collect();
        let lid = profile::offset(&path, &widths);
        source.sort();
        source.dedup();
        let sides = walls.iter().filter(|(id, _)| source.contains(id));
        let base = sides
            .clone()
            .map(|(_, w)| w.elevation)
            .fold(f32::NEG_INFINITY, f32::max);
        let top = sides
            .map(|(_, w)| w.elevation + w.height)
            .fold(f32::INFINITY, f32::min);
        if top > base {
            let room = Room {
                level: walls[0].1.level,
                shell: vec![],
                perimeter: vec![],
                source,
                polygon,
                lid,
                base,
                top,
            };
            if shell {
                shells.insert(key, room.source.clone());
                result.1.push(room);
            } else {
                owners.push(key);
                result.0.push(room);
            }
        }
    }
    for (room, key) in result.0.iter_mut().zip(owners) {
        room.shell = shells.get(&key).cloned().unwrap_or_default();
    }
    for room in result.0.iter_mut().chain(&mut result.1) {
        room.perimeter = room
            .source
            .iter()
            .copied()
            .filter(|id| perimeter.contains(id))
            .collect();
    }
    result.0.sort_by(|a, b| a.source.cmp(&b.source));
    result.1.sort_by(|a, b| a.source.cmp(&b.source));
    result
}

pub(crate) fn slab(points: &[Vec2], y: f32, h: f32) -> MeshData {
    let mut data = MeshData::default();
    let uv = |p: Vec3| p.xz();
    for tri in geometry::triangulate(points) {
        for (height, n) in [(y, Vec3::NEG_Y), (y + h, Vec3::Y)] {
            data.triangle(tri.map(|i| plan_to_world(points[i], height)), n, uv);
        }
    }
    for (&a, &b) in points.iter().zip(points.iter().cycle().skip(1)) {
        let axis = (b - a).normalize();
        let n = plan_to_world(-axis.perp(), 0.);
        let side = |p: Vec3| crate::uv::project(p, n);
        let [p, q, r, s] = [
            plan_to_world(a, y),
            plan_to_world(b, y),
            plan_to_world(b, y + h),
            plan_to_world(a, y + h),
        ];
        data.triangle([p, q, r], n, side);
        data.triangle([p, r, s], n, side);
    }
    data
}

// Cache the resolved inputs, including the seat height of an attached roof.
// A drag translates its vertices without repeating clipping or triangulation.
#[derive(Clone, PartialEq)]
struct Plan {
    points: Vec<Vec2>,
    y: f32,
    /// How far below the roof the walls stand on the ground, for downspouts.
    drop: Option<f32>,
    parts: RoofParts,
    form: form::Form,
    /// Leave the covering off a large roof while it is being dragged.
    rough: bool,
    aim: form::Aim,
    /// Openings through a floor or a flat ceiling.
    holes: Vec<Vec<Vec2>>,
    thickness: f32,
    profile: Profile,
    ceiling: bool,
    roof: bool,
}
/// What a plan makes: the mesh, the roof parts that fit and, for a built-up
/// roof, the rest of it.
#[derive(Default)]
struct Made {
    mesh: MeshData,
    fitted: Vec<Fitted>,
    built: Option<Box<form::Built>>,
}
impl Plan {
    /// Whether the roof is built up rather than a plain solid.
    fn layered(&self) -> bool {
        self.roof && self.form.layered && form::builds(self.profile.shape)
    }
    fn build(&self) -> Result<MeshData, &'static str> {
        self.build_full().map(|made| made.mesh)
    }
    fn build_full(&self) -> Result<Made, &'static str> {
        let plain = |mesh: MeshData| Made {
            mesh,
            ..Default::default()
        };
        if self.layered() {
            if self.points.len() < 3 || self.thickness <= 0. || !self.y.is_finite() {
                return Err("Invalid surface dimensions.");
            }
            let mut form = self.form.clone();
            if self.rough && geometry::signed_area(&self.points).abs() > 250. {
                form.covering = form::Covering::Smooth;
            }
            let mut built = form::Order {
                profile: &self.profile,
                form: &form,
                points: &self.points,
                base: self.y,
                thickness: self.thickness,
                drop: self.drop,
                parts: &self.parts,
                aim: self.aim,
            }
            .build()?;
            return Ok(Made {
                mesh: std::mem::take(&mut built.main.mesh),
                fitted: std::mem::take(&mut built.fitted),
                built: Some(Box::new(built)),
            });
        }
        if !self.holes.is_empty() && !self.roof && self.points.len() >= 3 {
            if !self.ceiling {
                return Ok(plain(holes::slab_with_holes(
                    &self.points,
                    &self.holes,
                    self.y - self.thickness,
                    self.thickness,
                )));
            }
            if self.profile.choose(&self.points) == Shape::Flat
                && self.profile.extensions == [0.; 4]
            {
                if self.thickness <= 0. || !self.thickness.is_finite() {
                    return Err("Invalid surface dimensions.");
                }
                return Ok(plain(holes::slab_with_holes(
                    &self.points,
                    &self.holes,
                    self.y,
                    self.thickness,
                )));
            }
        }
        if self.ceiling {
            self.profile
                .build_full(
                    &self.points,
                    self.y,
                    self.thickness,
                    self.roof,
                    self.drop,
                    &self.parts,
                )
                .map(|(mesh, fitted)| Made {
                    mesh,
                    fitted,
                    built: None,
                })
        } else {
            Ok(plain(slab(
                &self.points,
                self.y - self.thickness,
                self.thickness,
            )))
        }
    }
    /// One of its parts by itself, to show before it is there.
    fn piece(&self, slot: usize) -> Option<MeshData> {
        let made = Plan {
            aim: form::Aim::Piece(slot),
            ..self.clone()
        }
        .build_full()
        .ok()?;
        if let Some(built) = made.built {
            return Some(built.piece).filter(|m| !m.indices.is_empty());
        }
        // A plain roof has its parts at the end of its mesh.
        let only = |parts: RoofParts| {
            Plan {
                parts,
                ..self.clone()
            }
            .build()
            .ok()
        };
        let mut one = RoofParts::default();
        one.0[slot] = self.parts.0[slot];
        let (bare, with) = (only(RoofParts::default())?, only(one)?);
        let (from, first) = (bare.positions.len(), bare.indices.len());
        (with.indices.len() > first).then(|| MeshData {
            positions: with.positions[from..].to_vec(),
            normals: with.normals[from..].to_vec(),
            uvs: with.uvs[from..].to_vec(),
            indices: with.indices[first..]
                .iter()
                .map(|i| i - from as u32)
                .collect(),
            ..default()
        })
    }
    fn same_shape(&self, other: &Self) -> bool {
        self.thickness == other.thickness
            && self.drop == other.drop
            && self.parts == other.parts
            && self.form == other.form
            && self.rough == other.rough
            && self.holes == other.holes
            && self.profile == other.profile
            && self.ceiling == other.ceiling
            && self.roof == other.roof
            && self.points == other.points
    }
}
#[derive(Component)]
pub(crate) struct Generated {
    plan: Plan,
    /// Roof parts as fitted, with plan points measured from `centre`.
    fitted: Vec<Fitted>,
    centre: Vec2,
    heights: Vec<f32>,
    anchor: Vec2,
    elevation: f32,
    /// Of a built-up roof: where its handles go.
    handles: Option<Handles>,
}
/// Where the handles of a roof stand, in the world.
pub(super) struct Handles {
    peak: Vec3,
    eaves: Vec<Vec3>,
    ends: Vec<form::EndSpot>,
}
/// The triangle a built-up roof's second material starts from. The first is
/// what lies on it; the second its boards, soffits and dormer walls.
#[derive(Component)]
pub(crate) struct RoofSecond(pub usize);
/// The meshes that go with a built-up roof's own, and which of its
/// materials were assigned when they were made.
#[derive(Component)]
pub(crate) struct RoofLayers {
    children: Vec<Entity>,
    assigned: [bool; 2],
}
/// A roof's gable, standing on the edge `a` to `b` at `y`. It takes on the
/// material of the wall it carries on.
#[derive(Component)]
pub(crate) struct GableWall {
    pub a: Vec2,
    pub b: Vec2,
    pub y: f32,
    pub host: Option<(ObjectId, crate::walls::Face)>,
}
/// The roof being dragged by a handle.
#[derive(Resource, Default)]
pub(crate) struct RoofDrag(pub Option<ObjectId>);

/// The wall whose head runs along `a` to `b` at `y`, and its outer face.
pub(crate) fn wall_under<'a>(
    walls: impl Iterator<Item = (&'a ObjectId, &'a Wall)>,
    a: Vec2,
    b: Vec2,
    y: f32,
) -> Option<(ObjectId, crate::walls::Face)> {
    let along = (b - a).normalize_or_zero();
    let mid = (a + b) * 0.5;
    walls
        .filter_map(|(id, w)| {
            let d = (w.end - w.start).normalize_or_zero();
            let off = geometry::segment_distance(mid, mid, w.start, w.end);
            let level = (w.elevation + w.height - y).abs();
            (w.bulge.abs() < 1e-3
                && d.dot(along).abs() > 0.99
                && off < w.thickness * 0.5 + 0.12
                && level < 0.6)
                .then(|| {
                    // The outline runs counter-clockwise: outside is right.
                    let face = if d.dot(along) > 0. {
                        crate::walls::Face::Right
                    } else {
                        crate::walls::Face::Left
                    };
                    (off + level, *id, face)
                })
        })
        .min_by(|x, y| x.0.total_cmp(&y.0))
        .map(|(_, id, face)| (id, face))
}
/// The slab a stair can open in `s`, worked out from the data alone, for
/// a surface whose mesh is not built yet: as [`Generated::slab`].
pub(crate) fn slab_of<'a>(
    s: &Surface,
    rooms: &Rooms,
    others: impl Iterator<Item = &'a Surface>,
) -> Option<(Vec<Vec2>, f32, f32)> {
    let generated = Generated {
        plan: resolve(s, rooms, others).ok()?,
        fitted: Vec::new(),
        centre: Vec2::ZERO,
        heights: Vec::new(),
        anchor: Vec2::ZERO,
        elevation: s.elevation,
        handles: None,
    };
    generated
        .slab()
        .map(|(points, bottom, top)| (points.to_vec(), bottom, top))
}
impl Generated {
    /// A floor's or flat ceiling's outline in plan, and the bottom and top
    /// of its slab: what a stair can open.
    pub(crate) fn slab(&self) -> Option<(&[Vec2], f32, f32)> {
        let p = &self.plan;
        if p.roof {
            return None;
        }
        if !p.ceiling {
            return Some((&p.points, p.y - p.thickness, p.y));
        }
        (p.profile.choose(&p.points) == Shape::Flat && p.profile.extensions == [0.; 4]).then_some((
            &p.points[..],
            p.y,
            p.y + p.thickness,
        ))
    }
}
#[derive(Component)]
struct SurfaceError(&'static str);

pub(crate) fn rebuild(
    mut commands: Commands,
    walls: Query<(&ObjectId, Ref<Wall>)>,
    mut removed: RemovedComponents<Wall>,
    mut deleted: RemovedComponents<Surface>,
    mut rooms: ResMut<Rooms>,
    surfaces: Query<(Entity, Option<&ObjectId>, Ref<Surface>)>,
    preview: Res<Preview>,
    mut last_edit: Local<Option<ObjectId>>,
    mut existing: Query<(&Mesh3d, &mut Generated)>,
    mut meshes: ResMut<Assets<Mesh>>,
    assets: Res<WallAssets>,
    dragged: Option<Res<RoofDrag>>,
    layers: Query<(&RoofLayers, Option<&crate::materials::MaterialSlots>)>,
    slots: Query<&crate::materials::MaterialSlots, With<Surface>>,
) {
    let assigned = |slots: Option<&crate::materials::MaterialSlots>| {
        [
            slots.is_some_and(|s| s.primary.is_some()),
            slots.is_some_and(|s| s.secondary.is_some()),
        ]
    };
    // The colours of a built-up roof give way to a material.
    let repaint = |entity: Entity| {
        layers
            .get(entity)
            .is_ok_and(|(l, slots)| l.assigned != assigned(slots))
    };
    let dirty = removed.read().count() > 0 || walls.iter().any(|(_, w)| w.is_changed());
    if dirty {
        let mut groups = std::collections::BTreeMap::<u64, Vec<_>>::new();
        for (id, w) in &walls {
            groups.entry(w.level).or_default().push((*id, *w));
        }
        let mut next = Rooms::default();
        for group in groups.values() {
            let r = boundaries(group);
            next.0.extend(r.0);
            next.1.extend(r.1);
        }
        *rooms = next;
    }
    let deleted = deleted.read().count() > 0;
    let mut ceiling_levels = std::collections::HashSet::new();
    let previous = *last_edit;
    let current = preview.0.as_ref().map(|v| v.0);
    *last_edit = current;
    let refresh = |id: Option<&ObjectId>| {
        preview.is_changed() && id.is_some() && (id.copied() == current || id.copied() == previous)
    };
    let held = dragged.as_ref().and_then(|d| d.0);
    // A large roof gets its covering back when its handle is let go.
    let unfinished = |entity: Entity, id: Option<&ObjectId>| {
        held.is_none_or(|held| id != Some(&held))
            && existing.get(entity).is_ok_and(|(_, g)| g.plan.rough)
    };
    let unfinished: std::collections::HashSet<Entity> = surfaces
        .iter()
        .filter(|(e, id, s)| s.roof && unfinished(*e, *id))
        .map(|(e, ..)| e)
        .collect();
    let mut changed = dirty || deleted || !unfinished.is_empty();
    for (entity, id, s) in &surfaces {
        changed |= repaint(entity);
        if s.is_changed() || refresh(id) {
            changed = true;
            if s.ceiling && !s.roof {
                ceiling_levels.insert(s.level);
            }
        }
    }
    if !changed {
        return;
    }
    for (entity, id, model) in &surfaces {
        let s = preview.effective(id, &model);
        if !model.is_changed()
            && !refresh(id)
            && !repaint(entity)
            && !unfinished.contains(&entity)
            && !(dirty && !s.source.is_empty())
            && !(s.roof && !s.source.is_empty() && (deleted || ceiling_levels.contains(&s.level)))
        {
            continue;
        }
        let plan = resolve(
            s,
            &rooms,
            surfaces
                .iter()
                .map(|(_, id, s)| preview.effective(id, s.into_inner())),
        )
        .map(|mut plan| {
            plan.rough = id.is_some() && held == id.copied();
            // A preview does without tiles: their lines would hide its form.
            if id.is_none() {
                plan.form.covering = form::Covering::Smooth;
            }
            plan
        });
        if let Ok(plan) = &plan
            && !repaint(entity)
            && let Ok((handle, mut cache)) = existing.get_mut(entity)
            && cache.plan.same_shape(plan)
        {
            if plan.layered() && cache.plan.y != plan.y {
                // Its layers move with it: build it again below.
            } else if cache.plan.y == plan.y {
                if cache.elevation != s.elevation {
                    cache.elevation = s.elevation;
                }
                continue;
            } else if let Some(mut mesh) = meshes.get_mut(&handle.0)
                && let Ok(bevy::mesh::VertexAttributeValues::Float32x3(vertices)) =
                    mesh.try_attribute_mut(Mesh::ATTRIBUTE_POSITION)
                && vertices.len() == cache.heights.len()
            {
                for (p, h) in vertices.iter_mut().zip(&cache.heights) {
                    p[1] = plan.y + h;
                }
                let rise = Vec3::Y * (plan.y - cache.plan.y);
                for line in cache.fitted.iter_mut().flat_map(|f| &mut f.lines) {
                    line[0] += rise;
                    line[1] += rise;
                }
                cache.plan.y = plan.y;
                cache.elevation = s.elevation;
                commands
                    .entity(entity)
                    .remove::<bevy::camera::primitives::Aabb>();
                continue;
            }
        }
        for child in layers.get(entity).iter().flat_map(|(l, _)| &l.children) {
            commands.entity(*child).try_despawn();
        }
        let mut e = commands.entity(entity);
        e.remove::<(bevy::camera::primitives::Aabb, RoofLayers, RoofSecond)>();
        match plan.and_then(|plan| plan.build_full().map(|data| (plan, data))) {
            Ok((plan, made)) => {
                let (data, fitted, built) = (made.mesh, made.fitted, made.built);
                let centre = dome::centroid(&plan.points).map_or(Vec2::ZERO, |(c, _)| c);
                let heights = data.positions.iter().map(|p| p[1] - plan.y).collect();
                let anchor = data
                    .positions
                    .iter()
                    .filter(|p| (p[1] - plan.y).abs() < EPS)
                    .map(|p| Vec2::new(p[0], p[2]))
                    .max_by(|a, b| a.x.total_cmp(&b.x))
                    .unwrap_or(plan.points[0]);
                e.remove::<SurfaceError>();
                let y = plan.y;
                let covering = plan.form.covering;
                let handles = built.as_ref().map(|b| Handles {
                    peak: b.peak,
                    eaves: b.eaves.clone(),
                    ends: b.ends.clone(),
                });
                let mut mesh = build_mesh(data);
                let own = assigned(slots.get(entity).ok());
                let paint = form::colors(covering);
                // A material brings its own colour.
                let color = |i: usize| if own[i] { [1.; 3] } else { paint[i] };
                if let Some(built) = &built {
                    let mut colors = built.main.colors(color(0));
                    let from = built.second * 3;
                    let below = built.main.colors(color(1));
                    colors[from..].copy_from_slice(&below[from..]);
                    mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, colors);
                    e.insert(RoofSecond(built.second));
                }
                e.insert((
                    Generated {
                        plan,
                        fitted,
                        centre,
                        heights,
                        anchor,
                        elevation: s.elevation,
                        handles,
                    },
                    Mesh3d(meshes.add(mesh)),
                    MeshMaterial3d(assets.material.clone()),
                ));
                let Some(built) = built else {
                    continue;
                };
                let form::Built {
                    cover,
                    fittings,
                    glass,
                    gables,
                    ..
                } = *built;
                let mut children = Vec::new();
                for (name, part, layer, color, material) in [
                    (
                        "Roof covering",
                        Some(crate::walls::detail::FacePart::A),
                        cover,
                        color(0),
                        &assets.detail,
                    ),
                    ("Roof fittings", None, fittings, [1.; 3], &assets.detail),
                    ("Roof windows", None, glass, [1.; 3], &assets.pane),
                ] {
                    if layer.mesh.indices.is_empty() {
                        continue;
                    }
                    let colors = layer.colors(color);
                    let mesh = build_mesh(layer.mesh)
                        .with_inserted_attribute(Mesh::ATTRIBUTE_COLOR, colors);
                    children.push(
                        commands
                            .spawn((
                                Name::new(name),
                                crate::walls::WallDetailMesh(part),
                                Mesh3d(meshes.add(mesh)),
                                MeshMaterial3d(material.clone()),
                                Transform::default(),
                                ChildOf(entity),
                            ))
                            .id(),
                    );
                }
                for (a, b, data) in gables {
                    let child = commands.spawn((
                        Name::new("Gable"),
                        GableWall {
                            a,
                            b,
                            y,
                            host: None,
                        },
                        crate::walls::WallDetailMesh(None),
                        Mesh3d(meshes.add(build_mesh(data))),
                        MeshMaterial3d(assets.material.clone()),
                        Transform::default(),
                        ChildOf(entity),
                    ));
                    children.push(child.id());
                }
                commands.entity(entity).insert(RoofLayers {
                    children,
                    assigned: own,
                });
            }
            Err(error) => {
                e.remove::<(Mesh3d, Generated)>()
                    .insert(SurfaceError(error));
            }
        }
    }
}

pub(crate) fn generate<'a>(
    s: &Surface,
    rooms: &Rooms,
    others: impl Iterator<Item = &'a Surface>,
) -> Result<MeshData, &'static str> {
    resolve(s, rooms, others)?.build()
}

fn resolve<'a>(
    s: &Surface,
    rooms: &Rooms,
    others: impl Iterator<Item = &'a Surface>,
) -> Result<Plan, &'static str> {
    let mut y = s.elevation;
    let mut drop = None;
    let points = if s.source.is_empty() {
        &s.polygon
    } else {
        let group = if s.roof { &rooms.1 } else { &rooms.0 };
        let r = group
            .iter()
            .find(|r| r.source == s.source)
            .ok_or("The source boundary is open or has changed.")?;
        y += if s.ceiling { r.top } else { r.base };
        if s.roof {
            // Seat the roof above the highest linked ceiling in this building.
            let mut seat = r.top;
            for ceiling in others.filter(|c| c.ceiling && !c.roof && c.level == s.level) {
                if let Some(room) = rooms
                    .0
                    .iter()
                    .find(|room| room.source == ceiling.source && room.shell == r.source)
                {
                    let rise = if ceiling.profile.shape == Shape::Flat {
                        0.
                    } else {
                        ceiling.profile.rise
                    };
                    seat = seat.max(room.top + ceiling.elevation + ceiling.thickness + rise);
                }
            }
            y += seat - r.top;
            if s.profile.trim.gutters {
                drop = Some(y - r.base);
            }
        }
        if s.ceiling {
            r.lid
                .as_ref()
                .ok_or("The wall outline intersects itself. Check wall thickness and corners.")?
        } else {
            &r.polygon
        }
    };
    Ok(Plan {
        points: points.clone(),
        y,
        drop,
        parts: if s.roof { s.parts } else { default() },
        form: if s.roof { s.form.clone() } else { default() },
        rough: false,
        aim: form::Aim::Whole,
        holes: if s.roof { Vec::new() } else { s.holes.clone() },
        thickness: s.thickness,
        profile: s.profile,
        ceiling: s.ceiling,
        roof: s.roof,
    })
}

/// The docked editor, clipped to the space the drawer reserved for it. It
/// shares the drawer's layer: the sheet fill is opaque, so anything on a
/// lower layer is painted over and cannot be seen.
fn dock_ui(ctx: &egui::Context, rect: egui::Rect) -> egui::Ui {
    use crate::workspace::docks::{DRAWER_ID, on_sheet};
    on_sheet(ctx, DRAWER_ID, "surface_editor", rect)
}

fn panel(
    levels: Res<crate::levels::Levels>,
    mut ctx: EguiContexts,
    mut state: ResMut<SurfacePanel>,
    errors: Query<(Option<&ObjectId>, &SurfaceError)>,
    rooms: Res<Rooms>,
    mut ids: ResMut<ObjectIds>,
    mut commands: Commands,
    mut history: ResMut<History>,
    mut surfaces: Query<(&ObjectId, &mut Surface, Option<&crate::selection::Selected>)>,
) -> Result {
    if !state.open {
        if state.loaded.is_some()
            || state.dock.is_some()
            || state.draft.is_some()
            || state.thickness.is_some()
        {
            *state = default();
        }
        return Ok(());
    }
    state.draft = None;
    let Some(rect) = state.dock else {
        return Ok(());
    };
    let state = &mut *state;
    let level = levels.current();
    let selected = surfaces
        .iter()
        .filter(|(_, s, sel)| sel.is_some() && s.level == level.id)
        .max_by_key(|(_, _, sel)| sel.map(|v| v.0))
        .map(|(id, s, _)| (*id, s.clone()));
    if state.editing.is_some() && selected.is_none() {
        *state = default();
        return Ok(());
    }
    // A viewport drag or history edit can change just the elevation. Keep any
    // pending shape and edge edits in the panel when the other values match.
    if let Some((id, current)) = &selected
        && state.editing == Some(*id)
        && let Some(old) = state.loaded.as_mut()
        && old.elevation != current.elevation
    {
        old.elevation = current.elevation;
        if old == current && state.mode == 1 && current.ceiling && !current.roof {
            state.elevation = current.elevation
                - if current.source.is_empty() {
                    level.elevation + level.height
                } else {
                    0.
                };
        }
    }
    if selected.as_ref().map(|x| x.0) != state.editing
        || selected.as_ref().map(|x| &x.1) != state.loaded.as_ref()
    {
        state.loaded = selected.as_ref().map(|x| x.1.clone());
        state.editing = selected.as_ref().map(|x| x.0);
        state.error.clear();
        state.drop_holes = false;
        if let Some((_, s)) = &selected {
            state.mode = if s.roof { 2 } else { usize::from(s.ceiling) };
            state.manual = s.source.is_empty();
            if state.manual {
                state.text = s
                    .polygon
                    .iter()
                    .map(|p| format!("{}, {}", p.x, p.y))
                    .collect::<Vec<_>>()
                    .join("\n");
            }
            let group = if s.roof { &rooms.1 } else { &rooms.0 };
            state.room = group
                .iter()
                .filter(|r| r.level == level.id)
                .position(|r| r.source == s.source)
                .unwrap_or(0);
            state.thickness = Some(s.thickness);
            state.elevation = s.elevation
                - if state.manual {
                    level.elevation + if s.ceiling { level.height } else { 0. }
                } else {
                    0.
                };
            if s.roof {
                state.roof_profile = Some(s.profile);
                state.roof_form = Some(s.form.clone());
            } else if s.ceiling {
                state.ceiling_profile = s.profile;
            }
        }
    }
    let ctx = ctx.ctx_mut()?;
    let mut dock = dock_ui(ctx, rect);
    dock.horizontal(|ui| {
        let mut live = !state.paused;
        crate::workspace::chrome::checkbox(ui, &mut live, "Live preview");
        state.paused = !live;
    });
    dock.separator();
    if !state.open {
        *state = default();
        return Ok(());
    }
    let mut actions_rect = dock.available_rect_before_wrap();
    actions_rect.min.y = (actions_rect.max.y - 40.).max(actions_rect.min.y);
    let mut actions = dock.new_child(egui::UiBuilder::new().max_rect(actions_rect));
    actions.separator();
    egui::ScrollArea::vertical()
        .max_height((dock.available_height() - 46.).max(1.))
        .id_salt("surface_fields")
        .auto_shrink([false, false])
        .show(&mut dock, |ui| {
            ui.horizontal(|ui| {
                let width = (ui.available_width() - 2. * ui.spacing().item_spacing.x) / 3.;
                for (i, label) in ["Floor", "Ceiling", "Roof"].into_iter().enumerate() {
                    if ui
                        .add_sized(
                            [width, 30.],
                            egui::Button::new(label).selected(state.mode == i),
                        )
                        .clicked()
                        && state.mode != i
                    {
                        state.mode = i;
                        state.room = 0;
                        state.error.clear();
                    }
                }
            });
            let roof = state.mode == 2;
            let ceiling = state.mode != 0;
            let kind = ["Floor", "Ceiling", "Roof"][state.mode];
            let group = if roof { &rooms.1 } else { &rooms.0 };
            let local: Vec<_> = group.iter().filter(|r| r.level == level.id).collect();
            if state.room >= local.len() {
                state.room = 0;
            }
            inspector::heading(ui, "Boundary");
            ui.horizontal(|ui| {
                ui.selectable_value(
                    &mut state.manual,
                    false,
                    if roof {
                        "Building outline"
                    } else {
                        "Wall boundary"
                    },
                );
                ui.selectable_value(&mut state.manual, true, "Manual polygon");
            });
            if state.manual {
                ui.label("One X, Z pair per line in metres");
                ui.add(
                    egui::TextEdit::multiline(&mut state.text)
                        .desired_rows(4)
                        .hint_text("0, 0\n5, 0\n5, 4\n0, 4"),
                );
            } else {
                if local.is_empty() {
                    ui.label("Close a wall loop on this level first.");
                }
                egui::ScrollArea::vertical()
                    .max_height(105.)
                    .show(ui, |ui| {
                        for (i, r) in local.iter().enumerate() {
                            let area = geometry::signed_area(if ceiling {
                                r.lid.as_deref().unwrap_or(&r.polygon)
                            } else {
                                &r.polygon
                            });
                            ui.selectable_value(
                                &mut state.room,
                                i,
                                format!(
                                    "{} {}    {:.2} m²    ·    {} walls",
                                    if roof { "Building" } else { "Room" },
                                    i + 1,
                                    area,
                                    r.source.len()
                                ),
                            );
                        }
                    });
            }
            let outline = || {
                if state.manual {
                    manual_polygon(&state.text)
                } else {
                    local.get(state.room).and_then(|r| r.lid.clone())
                }
            };
            let mut profile = if roof {
                state.roof_profile.unwrap_or_else(draw::roof_profile)
            } else if ceiling {
                state.ceiling_profile
            } else {
                Profile::default()
            };
            if ceiling {
                let options: &[Shape] = if roof {
                    &draw::SHAPES
                } else {
                    &[Shape::Flat, Shape::Cathedral, Shape::Barrel, Shape::Tray]
                };
                inspector::heading(ui, "Shape");
                let before = profile.shape;
                inspector::profiles(ui, options, &mut profile.shape);
                draw::retune(&mut profile, before);
                // A new dome starts as a hemisphere, a spire three times
                // as tall as its radius, instead of a flat lid.
                if profile.shape != before
                    && profile.shape.is_dome()
                    && let Some(rise) = outline()
                        .as_deref()
                        .and_then(|p| dome::natural_rise(profile.shape, p))
                {
                    profile.rise = rise;
                }
            }
            let mut roof_form = state.roof_form.clone().unwrap_or_else(draw::roof_form);
            if roof && form::builds(profile.shape) {
                draw::form_fields(ui, &mut roof_form, profile.shape);
            }
            let shape = if roof && roof_form.layered && profile.shape == Shape::Auto {
                if roof_form.gabled {
                    Shape::Gable
                } else {
                    Shape::Hip
                }
            } else if profile.shape == Shape::Auto {
                let outline = outline();
                let chosen = outline
                    .as_deref()
                    .map_or(Shape::Auto, |p| profile.choose(p));
                ui.weak(format!(
                    "{}  ·  aligned to the building footprint",
                    chosen.label()
                ));
                chosen
            } else {
                profile.shape
            };
            inspector::heading(ui, "Dimensions");
            egui::Grid::new("surface_parameters")
                .min_col_width(116.)
                .num_columns(2)
                .show(ui, |ui| {
                    let field = |ui: &mut egui::Ui,
                                 label: &str,
                                 value: &mut f32,
                                 min: f32,
                                 max: f32,
                                 suffix: &str| {
                        ui.label(label);
                        ui.add(
                            egui::DragValue::new(value)
                                .range(min..=max)
                                .speed(if suffix == "°" { 0.5 } else { 0.01 })
                                .suffix(suffix),
                        );
                        ui.end_row();
                    };
                    field(
                        ui,
                        "Thickness",
                        state.thickness.get_or_insert(0.15),
                        0.01,
                        10.,
                        " m",
                    );
                    if ceiling && !roof {
                        let datum = if state.manual {
                            level.height
                        } else {
                            local
                                .get(state.room)
                                .map_or(level.height, |r| r.top - level.elevation)
                        };
                        let mut height = datum + state.elevation;
                        field(ui, "Height above level", &mut height, -10000., 10000., " m");
                        state.elevation = height - datum;
                    } else {
                        field(
                            ui,
                            "Extra height",
                            &mut state.elevation,
                            -10000.,
                            10000.,
                            " m",
                        );
                    }
                    if roof {
                        field(ui, "Overhang", &mut profile.overhang, 0., 10., " m");
                    }
                    if shape.is_dome() {
                        field(ui, "Height", &mut profile.rise, 0.01, 100., " m");
                        if shape == Shape::Dome {
                            field(
                                ui,
                                "Onion bulge",
                                &mut profile.bulge,
                                0.,
                                dome::MAX_BULGE,
                                "",
                            );
                        }
                        ui.label("Finial");
                        egui::ComboBox::from_id_salt("roof_finial")
                            .selected_text(profile.finial.label())
                            .show_ui(ui, |ui| {
                                for finial in Finial::ALL {
                                    ui.selectable_value(
                                        &mut profile.finial,
                                        finial,
                                        finial.label(),
                                    );
                                }
                            });
                        ui.end_row();
                        if profile.finial.has_cross() {
                            field(ui, "Cross facing", &mut profile.turn, -180., 180., "°");
                        }
                    } else if shape != Shape::Flat {
                        if roof {
                            ui.label("Control by");
                            ui.horizontal(|ui| {
                                ui.selectable_value(&mut profile.by_height, false, "Pitch");
                                ui.selectable_value(&mut profile.by_height, true, "Height");
                            });
                            ui.end_row();
                        }
                        if !roof || profile.by_height {
                            field(ui, "Rise", &mut profile.rise, 0.01, 100., " m");
                        } else {
                            field(ui, "Pitch", &mut profile.pitch, 1., 80., "°");
                        }
                        // A built-up roof follows its walls.
                        if matches!(
                            shape,
                            Shape::Shed | Shape::Gable | Shape::Barrel | Shape::Cathedral
                        ) && (shape == Shape::Shed || !roof || !roof_form.layered)
                        {
                            field(ui, "Which way is up", &mut profile.turn, -180., 180., "°");
                        }
                    }
                });
            if roof && !shape.is_dome() {
                inspector::heading(ui, "Trim");
                crate::workspace::chrome::checkbox(ui, &mut profile.trim.fascia, "Fascia and rake boards");
                if shape != Shape::Flat {
                    crate::workspace::chrome::checkbox(ui, &mut profile.trim.ridge, "Ridge and hip caps");
                }
                crate::workspace::chrome::checkbox(ui, &mut profile.trim.gutters, "Gutters and downspouts");
            }
            if roof {
                state.roof_profile = Some(profile);
                state.roof_form = Some(roof_form);
            } else if ceiling {
                ui.separator();
                ui.horizontal(|ui| {
                    ui.strong("Edge extensions");
                    if ui.small_button("Flush").clicked() {
                        profile.extensions = [0.; 4];
                    }
                });
                egui::Grid::new("ceiling_extensions")
                    .num_columns(4)
                    .show(ui, |ui| {
                        for (i, label) in ["−X", "+X", "−Z", "+Z"].iter().enumerate() {
                            ui.label(*label);
                            ui.add(
                                egui::DragValue::new(&mut profile.extensions[i])
                                    .speed(0.01)
                                    .range(0.0..=100.)
                                    .suffix(" m"),
                            );
                            if i % 2 == 1 {
                                ui.end_row();
                            }
                        }
                    });

                state.ceiling_profile = profile;
            }
            if let Some((_, s)) = selected
                .as_ref()
                .filter(|(_, s)| !s.holes.is_empty() && !s.roof && s.roof == roof && s.ceiling == ceiling)
            {
                ui.add_space(4.);
                ui.horizontal(|ui| {
                    let n = s.holes.len();
                    ui.label(format!("{n} opening{} for stairs", if n == 1 { "" } else { "s" }));
                    crate::workspace::chrome::checkbox(ui, &mut state.drop_holes, "Remove on Apply").on_hover_text(
                        "Openings stay where they were cut: remove them when a stair moves or goes, then cut again from the stair",
                    );
                });
            }
            let make = || -> Result<Surface, &'static str> {
                let (source, polygon) = if state.manual {
                    (
                        vec![],
                        manual_polygon(&state.text)
                            .ok_or("Enter at least three points without crossing edges.")?,
                    )
                } else {
                    (
                        local
                            .get(state.room)
                            .ok_or("Choose a closed boundary.")?
                            .source
                            .clone(),
                        vec![],
                    )
                };
                let base = if state.manual {
                    level.elevation + if ceiling { level.height } else { 0. }
                } else {
                    0.
                };
                Ok(Surface {
                    level: level.id,
                    source,
                    polygon,
                    ceiling,
                    roof,
                    profile,
                    thickness: state.thickness.unwrap(),
                    elevation: base + state.elevation,
                    // Parts stay with the roof being edited; a new one has none.
                    parts: selected
                        .as_ref()
                        .filter(|(_, s)| s.roof && roof)
                        .map_or(default(), |(_, s)| s.parts),
                    form: if roof {
                        state.roof_form.clone().unwrap_or_else(draw::roof_form)
                    } else {
                        default()
                    },
                    // So do floor openings, unless they are being removed.
                    holes: selected
                        .as_ref()
                        .filter(|(_, s)| !s.roof && !roof && s.ceiling == ceiling && !state.drop_holes)
                        .map_or(Vec::new(), |(_, s)| s.holes.clone()),
                })
            };
            let editing = selected
                .as_ref()
                .filter(|(_, s)| s.roof == roof && s.ceiling == ceiling);
            let target_id = editing.map(|e| e.0);
            let target = make();
            let duplicate = target.as_ref().is_ok_and(|t| {
                !t.source.is_empty()
                    && surfaces.iter().any(|(id, s, _)| {
                        Some(*id) != target_id
                            && s.source == t.source
                            && s.ceiling == ceiling
                            && s.roof == roof
                    })
            });
            if !duplicate && let Ok(t) = &target {
                state.draft = Some((target_id, t.clone()));
            }
            ui.add_space(6.);
            ui.separator();
            if duplicate {
                ui.weak(format!("Select the existing {kind} in Scene to edit it."));
            }
            if let Err(reason) = &target {
                ui.weak(*reason);
            }
            let (add, apply, cancel) = actions
                .horizontal(|ui| {
                    let valid = target.is_ok() && !duplicate;
                    let apply = editing.is_some()
                        && ui
                            .add_enabled(valid, egui::Button::new("Apply").selected(true))
                            .clicked();
                    let can_copy = state.manual
                        || editing.is_some_and(|(_, s)| {
                            target.as_ref().is_ok_and(|t| t.source != s.source)
                        });
                    let add = (editing.is_none() || can_copy)
                        && ui
                            .add_enabled(
                                valid,
                                egui::Button::new(if editing.is_some() {
                                    "Add copy".to_owned()
                                } else {
                                    format!("Add {kind}")
                                })
                                .selected(editing.is_none()),
                            )
                            .clicked();
                    let cancel = ui.button("Cancel").clicked();
                    (add, apply, cancel)
                })
                .inner;
            if cancel {
                state.open = false;
                return;
            }
            if add || apply {
                let mut save = || -> Result<(), String> {
                    let target = make()?;
                    let changed = editing.filter(|_| apply).map(|e| e.0);
                    if !target.source.is_empty()
                        && surfaces.iter().any(|(id, s, _)| {
                            Some(*id) != changed
                                && s.source == target.source
                                && s.ceiling == ceiling
                                && s.roof == roof
                        })
                    {
                        return Err(format!("Select the existing {kind} in Scene to edit it."));
                    }
                    generate(&target, &rooms, surfaces.iter().map(|(_, s, _)| s))?;
                    if let Some(id) = changed {
                        let (_, mut s, _) =
                            surfaces.iter_mut().find(|(key, ..)| **key == id).unwrap();
                        if *s != target {
                            let before = s.clone();
                            *s = target.clone();
                            history.record(Transaction::new(
                                format!("Edit {kind}"),
                                vec![Change::Surface {
                                    id,
                                    before,
                                    after: target,
                                }],
                            ));
                        }
                    } else {
                        let id = ids.next();
                        let name = Name::new(format!("{kind} {}", id.0));
                        commands.spawn((id, name.clone(), target.clone(), Transform::default()));
                        history.record(Transaction::new(
                            format!("Add {kind}"),
                            vec![Change::Create(vec![ObjectSnapshot {
                                id,
                                name: Some(name),
                                surface: Some(target),
                                ..default()
                            }])],
                        ));
                    }
                    Ok(())
                };
                state.error = save().err().unwrap_or_default();
                if state.error.is_empty() {
                    state.open = false;
                    return;
                }
            }
            if !state.error.is_empty() {
                ui.strong(format!("!  {}", state.error));
            }
            if let Some((_, error)) = errors.iter().find(|(key, _)| key.copied() == target_id) {
                ui.strong(format!("!  {}", error.0));
            }
        });
    if !state.open {
        *state = default();
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn lines(points: &[Vec2]) -> Vec<(ObjectId, Wall)> {
        points
            .iter()
            .zip(points.iter().cycle().skip(1))
            .enumerate()
            .map(|(i, (&start, &end))| {
                (
                    ObjectId(i as u64),
                    Wall {
                        start,
                        end,
                        ..default()
                    },
                )
            })
            .collect()
    }
    #[test]
    fn drag_roof_links_a_matching_shell_and_ctrl_keeps_a_free_rectangle() {
        let pts = [Vec2::ZERO, Vec2::X * 6., Vec2::new(6., 4.), Vec2::Y * 4.];
        let rooms = boundaries(&lines(&pts));
        let levels = crate::levels::Levels::default();
        let draw = draw::RoofDraw::default();
        let roof = draw
            .surface(levels.current(), &rooms, pts[2], pts[0], false)
            .unwrap();
        assert_eq!(roof.source, rooms.1[0].source);
        assert!(roof.polygon.is_empty());
        assert!(generate(&roof, &rooms, std::iter::empty()).is_ok());
        let free = draw
            .surface(levels.current(), &rooms, pts[1], pts[3], true)
            .unwrap();
        assert!(free.source.is_empty());
        assert_eq!(free.polygon, pts);
        assert_eq!(free.elevation, levels.current().height);
        assert!(
            draw.surface(levels.current(), &rooms, pts[0], pts[1], false)
                .is_none()
        );
    }

    #[test]
    fn ceiling_matches_outer_faces_and_roof_spans_partitions() {
        let mut walls = lines(&[Vec2::ZERO, Vec2::X * 6., Vec2::new(6., 4.), Vec2::Y * 4.]);
        walls[0].1.thickness = 0.4;
        walls.push((
            ObjectId(8),
            Wall {
                start: Vec2::new(2., 0.),
                end: Vec2::new(2., 4.),
                ..default()
            },
        ));
        let rooms = boundaries(&walls);
        assert_eq!((rooms.0.len(), rooms.1.len()), (2, 1));
        let area = |r: &Room| geometry::signed_area(r.lid.as_ref().unwrap());
        let total = 6.2 * 4.3;
        assert!((area(&rooms.1[0]) - total).abs() < EPS);
        assert!((rooms.0.iter().map(area).sum::<f32>() - total).abs() < EPS);
        assert!(!rooms.1[0].source.contains(&ObjectId(8)));
    }
    #[test]
    fn independent_extensions_preserve_the_other_edges() {
        let rect = [Vec2::ZERO, Vec2::X * 6., Vec2::new(6., 4.), Vec2::Y * 4.];
        for shape in [Shape::Flat, Shape::Barrel, Shape::Tray, Shape::Cathedral] {
            let p = Profile {
                shape,
                extensions: [0., 0.8, 0.25, 0.5],
                ..default()
            };
            let mesh = p.build(&rect, 3., 0.15, false).unwrap();
            let mut lo = Vec2::splat(f32::INFINITY);
            let mut hi = -lo;
            for &[x, _, z] in &mesh.positions {
                lo = lo.min(Vec2::new(x, z));
                hi = hi.max(Vec2::new(x, z));
            }
            assert!(lo.distance(Vec2::new(0., -0.25)) < EPS);
            assert!(hi.distance(Vec2::new(6.8, 4.5)) < EPS);
            geometry::tests::assert_manifold(&[mesh]);
        }
        let l = manual_polygon(
            "0,0
6,0
6,2
2,2
2,5
0,5",
        )
        .unwrap();
        let p = Profile {
            extensions: [0., 0.4, 0., 0.2],
            ..default()
        };
        geometry::tests::assert_manifold(&[p.build(&l, 3., 0.1, false).unwrap()]);
    }
    #[test]
    fn a_built_roof_keeps_its_layers_in_step() {
        let mut app = App::new();
        app.init_resource::<Rooms>()
            .init_resource::<Preview>()
            .init_resource::<RoofDrag>()
            .init_resource::<Assets<Mesh>>()
            .insert_resource(WallAssets {
                pane: default(),
                material: default(),
                detail: default(),
            })
            .add_systems(Update, rebuild);
        // Large enough to lose its covering while it is dragged.
        let walls = lines(&[
            Vec2::ZERO,
            Vec2::X * 20.,
            Vec2::new(20., 16.),
            Vec2::Y * 16.,
        ]);
        let rooms = boundaries(&walls);
        for wall in walls {
            app.world_mut().spawn(wall);
        }
        let mut s = draw::RoofDraw::default()
            .surface(
                crate::levels::Levels::default().current(),
                &Rooms(vec![], rooms.1.clone()),
                Vec2::ZERO,
                Vec2::new(20., 16.),
                false,
            )
            .unwrap();
        s.form.gabled = true;
        let id = ObjectId(30);
        let roof = app.world_mut().spawn((id, s)).id();
        app.update();
        let layers = |app: &mut App| {
            let w = app.world_mut();
            let children = w.get::<Children>(roof).map_or(vec![], |c| c.to_vec());
            let mut names: Vec<String> = children
                .iter()
                .map(|e| w.get::<Name>(*e).unwrap().to_string())
                .collect();
            names.sort();
            names
        };
        assert_eq!(
            layers(&mut app),
            ["Gable", "Gable", "Roof covering", "Roof fittings"]
        );
        let tiles = |app: &mut App| {
            let w = app.world_mut();
            let mut q = w.query::<(&Name, &Mesh3d)>();
            let mesh = q
                .iter(w)
                .find(|(n, _)| n.as_str() == "Roof covering")
                .map(|(_, m)| m.0.clone());
            mesh.map_or(0, |m| {
                w.resource::<Assets<Mesh>>()
                    .get(&m)
                    .unwrap()
                    .count_vertices()
            })
        };
        let whole = tiles(&mut app);
        app.world_mut().resource_mut::<RoofDrag>().0 = Some(id);
        app.world_mut()
            .get_mut::<Surface>(roof)
            .unwrap()
            .profile
            .pitch = 40.;
        app.update();
        assert!(
            tiles(&mut app) * 10 < whole,
            "{} of {whole}",
            tiles(&mut app)
        );
        // Letting go brings it back without another edit.
        app.world_mut().resource_mut::<RoofDrag>().0 = None;
        app.update();
        assert!(tiles(&mut app) * 2 > whole);
        let mesh = app.world().get::<Mesh3d>(roof).unwrap().0.clone();
        app.update();
        assert_eq!(app.world().get::<Mesh3d>(roof).unwrap().0, mesh);
        // Back to a plain solid, nothing of it stays.
        app.world_mut().get_mut::<Surface>(roof).unwrap().form = default();
        app.update();
        assert!(layers(&mut app).is_empty());
        assert!(app.world().get::<RoofSecond>(roof).is_none());
    }
    #[test]
    fn a_gable_finds_the_wall_below_it() {
        let walls = lines(&[Vec2::ZERO, Vec2::X * 6., Vec2::new(6., 4.), Vec2::Y * 4.]);
        let top = walls[1].1.elevation + walls[1].1.height;
        let find = |a: Vec2, b: Vec2, y: f32| {
            wall_under(walls.iter().map(|(id, w)| (id, w)), a, b, y).map(|h| h.0)
        };
        let (a, b) = (Vec2::new(6.05, -0.05), Vec2::new(6.05, 4.05));
        assert_eq!(find(a, b, top), Some(walls[1].0));
        assert_eq!(find(a, b, top + 3.), None);
        assert_eq!(find(a + Vec2::X * 2., b + Vec2::X * 2., top), None);
    }
    #[test]
    fn a_click_finds_the_topmost_storey() {
        let storey = |lo: Vec2, hi: Vec2, base: f32, top: f32, id: u64| Room {
            shell: vec![],
            perimeter: vec![],
            lid: Some(vec![lo, Vec2::new(hi.x, lo.y), hi, Vec2::new(lo.x, hi.y)]),
            level: id,
            source: vec![ObjectId(id)],
            polygon: vec![],
            base,
            top,
        };
        let rooms = [
            storey(Vec2::ZERO, Vec2::new(10., 8.), 0., 3., 1),
            storey(Vec2::ZERO, Vec2::new(10., 8.), 3., 6., 2),
            storey(Vec2::new(20., 0.), Vec2::new(30., 8.), 0., 3., 3),
            // A small tower on the last one is not its roof.
            storey(Vec2::new(24., 3.), Vec2::new(26., 5.), 3., 9., 4),
        ];
        let from = Vec3::new(5., 1.5, 40.);
        let look = |to: Vec3| {
            let ray = Ray3d::new(from, Dir3::new(to - from).unwrap());
            draw::building_at(&rooms, ray).map(|r| r.level)
        };
        // The wall of the ground floor stands for the whole building.
        assert_eq!(look(Vec3::new(5., 1.5, 8.)), Some(2));
        assert_eq!(look(Vec3::new(28., 1.5, 8.)), Some(3));
        assert_eq!(look(Vec3::new(25., 8., 5.)), Some(4));
        assert_eq!(look(Vec3::new(5., 20., 8.)), None);
    }
    #[test]
    fn height_edits_reuse_the_ceiling_and_roof_meshes() {
        let mut app = App::new();
        app.init_resource::<Rooms>()
            .init_resource::<Preview>()
            .init_resource::<Assets<Mesh>>()
            .insert_resource(WallAssets {
                pane: default(),
                material: default(),
                detail: default(),
            })
            .add_systems(Update, rebuild);
        let walls = lines(&[Vec2::ZERO, Vec2::X * 6., Vec2::new(6., 4.), Vec2::Y * 4.]);
        let rooms = boundaries(&walls);
        for wall in walls {
            app.world_mut().spawn(wall);
        }
        let s = Surface {
            level: 0,
            source: rooms.0[0].source.clone(),
            polygon: vec![],
            ceiling: true,
            roof: false,
            profile: Profile {
                shape: Shape::Barrel,
                ..default()
            },
            thickness: 0.15,
            elevation: 0.,
            parts: default(),
            form: default(),
            holes: vec![],
        };
        let lid = app.world_mut().spawn((ObjectId(21), s.clone())).id();
        let roof = app
            .world_mut()
            .spawn(Surface {
                roof: true,
                source: rooms.1[0].source.clone(),
                profile: Profile {
                    shape: Shape::Hip,
                    ..default()
                },
                ..s
            })
            .id();
        app.update();
        let read = |app: &App, e| {
            let m = app.world().get::<Mesh3d>(e).unwrap();
            let mesh = app.world().resource::<Assets<Mesh>>().get(&m.0).unwrap();
            let bevy::mesh::VertexAttributeValues::Float32x3(positions) =
                mesh.try_attribute(Mesh::ATTRIBUTE_POSITION).unwrap()
            else {
                panic!()
            };
            (m.0.id(), positions.clone())
        };
        let before = [lid, roof].map(|e| read(&app, e));
        let mut draft = app.world().get::<Surface>(lid).unwrap().clone();
        draft.elevation = 0.52;
        app.insert_resource(Preview(Some((ObjectId(21), draft))));
        app.update();
        assert!((read(&app, roof).1[0][1] - before[1].1[0][1] - 0.52).abs() < EPS);
        app.insert_resource(Preview::default());
        app.update();
        assert!((read(&app, roof).1[0][1] - before[1].1[0][1]).abs() < EPS);
        for offset in [0.27, 1.2, 0.] {
            app.world_mut().get_mut::<Surface>(lid).unwrap().elevation = offset;
            app.update();
            for (e, (id, points)) in [lid, roof].into_iter().zip(&before) {
                let (now, moved) = read(&app, e);
                assert_eq!(*id, now);
                for (a, b) in points.iter().zip(moved) {
                    assert!((b[1] - a[1] - offset).abs() < EPS);
                }
            }
        }
        app.world_mut()
            .get_mut::<Surface>(lid)
            .unwrap()
            .profile
            .extensions[0] = 0.2;
        app.update();
        assert_ne!(before[0].0, read(&app, lid).0);
        assert_eq!(before[1].0, read(&app, roof).0);
    }
    #[test]
    fn docked_panel_paints_over_the_drawer_fill_and_takes_clicks() {
        use crate::workspace::chrome;
        let ctx = egui::Context::default();
        // Without this the fading-in sheet is not yet filled with its own colour.
        ctx.all_styles_mut(|style| style.animation_time = 0.);
        let mut glass = crate::glass::GlassSurfaces::default();
        let mut button = egui::Rect::NOTHING;
        let mut clicked = false;
        // Settle, hover, press, release.
        for step in 0..5 {
            let pos = button.center();
            let press = |pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Default::default(),
            };
            let input = egui::RawInput {
                events: match step {
                    2 => vec![egui::Event::PointerMoved(pos)],
                    3 => vec![press(true)],
                    4 => vec![press(false)],
                    _ => vec![],
                },
                ..Default::default()
            };
            let output = ctx.run_ui(input, |ui| {
                let ctx = ui.ctx().clone();
                let (sheet, ()) = chrome::show_glass_area(
                    &ctx,
                    &mut glass,
                    crate::workspace::docks::DRAWER_ID,
                    egui::pos2(100., 100.),
                    egui::Align2::LEFT_TOP,
                    egui::Margin::same(12),
                    crate::glass::GlassKind::Sheet,
                    |ui| {
                        ui.set_min_size(egui::vec2(300., 400.));
                    },
                );
                let response = dock_ui(&ctx, sheet.shrink(12.)).button("Apply");
                button = response.rect;
                clicked |= response.clicked();
            });
            // Frames group their shapes, so compare positions in paint order.
            fn flatten<'a>(shape: &'a egui::Shape, out: &mut Vec<&'a egui::Shape>) {
                match shape {
                    egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| flatten(s, out)),
                    shape => out.push(shape),
                }
            }
            let mut shapes = Vec::new();
            output
                .shapes
                .iter()
                .for_each(|s| flatten(&s.shape, &mut shapes));
            let fill = shapes
                .iter()
                .position(|s| matches!(s, egui::Shape::Rect(r) if r.fill == chrome::PANEL_FILL));
            let label = shapes
                .iter()
                .position(|s| matches!(s, egui::Shape::Text(t) if t.galley.text() == "Apply"));
            // The first frame of an area is an invisible sizing pass.
            if step > 0 {
                assert!(fill.unwrap() < label.unwrap(), "{fill:?} {label:?}");
            }
            output.drop_without_applying_deltas();
        }
        assert!(clicked);
    }
    #[test]
    fn preview_is_reversible_and_new_items_have_no_scene_identity() {
        let mut app = App::new();
        app.init_resource::<Rooms>()
            .init_resource::<Preview>()
            .init_resource::<SurfacePanel>()
            .init_resource::<Assets<Mesh>>()
            .insert_resource(WallAssets {
                pane: default(),
                material: default(),
                detail: default(),
            })
            .add_systems(Update, (sync_preview, rebuild).chain());
        let original = Surface {
            level: 0,
            source: vec![],
            polygon: vec![Vec2::ZERO, Vec2::X * 6., Vec2::new(6., 4.), Vec2::Y * 4.],
            ceiling: true,
            roof: false,
            profile: default(),
            thickness: 0.15,
            elevation: 3.,
            parts: default(),
            form: default(),
            holes: vec![],
        };
        let id = ObjectId(51);
        let entity = app.world_mut().spawn((id, original.clone())).id();
        let mut draft = original.clone();
        draft.elevation = 3.45;
        draft.profile.extensions[1] = 0.7;
        draft.profile.shape = Shape::Tray;
        app.insert_resource(SurfacePanel {
            open: true,
            draft: Some((Some(id), draft.clone())),
            ..default()
        });
        app.update();
        let cache = app.world().get::<Generated>(entity).unwrap();
        assert_eq!(cache.plan.y, 3.45);
        assert_eq!(cache.plan.profile, draft.profile);
        assert_eq!(app.world().get::<Surface>(entity), Some(&original));
        app.world_mut().resource_mut::<SurfacePanel>().paused = true;
        app.update();
        let cache = app.world().get::<Generated>(entity).unwrap();
        assert_eq!(cache.plan.y, 3.);
        assert_eq!(cache.plan.profile, original.profile);
        app.insert_resource(SurfacePanel {
            open: true,
            draft: Some((None, draft)),
            ..default()
        });
        app.update();
        let ghost = app
            .world_mut()
            .query_filtered::<Entity, With<Temporary>>()
            .single(app.world())
            .unwrap();
        assert!(app.world().get::<ObjectId>(ghost).is_none());
        assert!(app.world().get::<Mesh3d>(ghost).is_some());
        app.world_mut().resource_mut::<SurfacePanel>().open = false;
        app.update();
        assert!(app.world().get_entity(ghost).is_err());
        assert_eq!(app.world().get::<Surface>(entity), Some(&original));
    }
    #[test]
    fn central_room_controls_roof_height() {
        let mut walls = lines(&[Vec2::ZERO, Vec2::X * 6., Vec2::splat(6.), Vec2::Y * 6.]);
        for x in [2., 4.] {
            for (start, end) in [
                (Vec2::new(x, 0.), Vec2::new(x, 6.)),
                (Vec2::new(0., x), Vec2::new(6., x)),
            ] {
                walls.push((
                    ObjectId(walls.len() as u64 + 10),
                    Wall {
                        start,
                        end,
                        ..default()
                    },
                ));
            }
        }
        let rooms = boundaries(&walls);
        let central = rooms.0.iter().find(|r| r.perimeter.is_empty()).unwrap();
        let ceiling = Surface {
            level: central.level,
            source: central.source.clone(),
            polygon: vec![],
            ceiling: true,
            roof: false,
            profile: Profile {
                shape: Shape::Tray,
                ..default()
            },
            thickness: 0.1,
            elevation: 0.,
            parts: default(),
            form: default(),
            holes: vec![],
        };
        let roof = Surface {
            source: rooms.1[0].source.clone(),
            roof: true,
            profile: default(),
            ..ceiling.clone()
        };
        let mesh = generate(&roof, &rooms, [&ceiling].into_iter()).unwrap();
        let bottom = mesh
            .positions
            .iter()
            .map(|p| p[1])
            .fold(f32::INFINITY, f32::min);
        assert!((bottom - central.top - 0.75).abs() < EPS);
    }
    #[test]
    fn roof_and_ceiling_profiles_are_closed() {
        let rect = [Vec2::ZERO, Vec2::X * 6., Vec2::new(6., 4.), Vec2::Y * 4.];
        for shape in [
            Shape::Flat,
            Shape::Barrel,
            Shape::Cathedral,
            Shape::Tray,
            Shape::Auto,
            Shape::Shed,
            Shape::Gable,
            Shape::Hip,
            Shape::Mansard,
            Shape::Dome,
            Shape::Spire,
        ] {
            let roof = !matches!(shape, Shape::Barrel | Shape::Cathedral | Shape::Tray);
            let p = Profile {
                shape,
                overhang: 0.2,
                by_height: true,
                rise: 1.5,
                ..default()
            };
            let mesh = p.build(&rect, 3., 0.15, roof).unwrap();
            let max = mesh
                .positions
                .iter()
                .map(|v| v[1])
                .fold(f32::NEG_INFINITY, f32::max);
            assert!(
                (max - if shape == Shape::Flat { 3.15 } else { 4.65 }).abs() < EPS,
                "{shape:?}"
            );

            geometry::tests::assert_manifold(&[mesh]);
        }
    }
    #[test]
    fn rotated_and_concave_roofs() {
        let d = Vec2::from_angle(0.63);
        let rect = [Vec2::ZERO, Vec2::X * 8., Vec2::new(8., 4.), Vec2::Y * 4.].map(|p| d.rotate(p));
        let p = Profile {
            shape: Shape::Gable,
            pitch: 45.,
            ..default()
        };
        let mesh = p.build(&rect, 3., 0.1, true).unwrap();
        assert!(mesh.positions.iter().any(|v| (v[1] - 5.1).abs() < EPS));
        let l = manual_polygon("0,0\n6,0\n6,2\n2,2\n2,5\n0,5").unwrap();
        assert_eq!(
            Profile {
                shape: Shape::Auto,
                ..default()
            }
            .choose(&l),
            Shape::Gable
        );
        geometry::tests::assert_manifold(&[p.build(&l, 0., 0.1, true).unwrap()]);
        assert!(
            Profile {
                shape: Shape::Hip,
                ..default()
            }
            .build(&l, 0., 0.1, true)
            .is_err()
        );
    }
    #[test]
    fn manual_and_concave() {
        assert!(manual_polygon("0,0\n1,1\n1,0\n0,1").is_none());
        assert!(manual_polygon("NaN,0\n1,0\n0,1").is_none());
        let p = manual_polygon("0,0\n3,0\n3,1\n1,1\n1,3\n0,3").unwrap();
        assert_eq!(geometry::signed_area(&p), 5.);
        let mut w = lines(&p);
        assert_eq!(rooms(&w).len(), 1);
        assert_eq!(slab(&p, 1., 0.2).indices.len(), 60);
        w.pop();
        assert!(rooms(&w).is_empty());
    }
    #[test]
    fn floors_follow_bevelled_boundary() {
        let mut w = lines(&[Vec2::ZERO, Vec2::X * 6., Vec2::ONE * 6., Vec2::Y * 6.]);
        for left in [false, true] {
            w[0].1.bevel.set(
                crate::walls::WallEdge::Junction { end: 0, left },
                crate::walls::Bevel {
                    enabled: true,
                    width: 3.39,
                    segments: 6,
                    ..default()
                },
            );
        }
        let r = rooms(&w);
        assert_eq!(r.len(), 1);
        assert!(r[0].polygon.len() > 6 && geometry::signed_area(&r[0].polygon) < 35.);
    }
    #[test]
    fn partitioned_room() {
        let mut w = lines(&[Vec2::ZERO, Vec2::X, Vec2::ONE, Vec2::Y]);
        w.push((
            ObjectId(5),
            Wall {
                start: Vec2::new(0.5, 0.),
                end: Vec2::new(0.5, 1.),
                ..default()
            },
        ));
        let found = rooms(&w);
        assert_eq!(found.len(), 2);
        assert!(
            found
                .iter()
                .all(|r| r.perimeter.len() == 3 && !r.perimeter.contains(&ObjectId(5)))
        );
    }
    #[test]
    fn upper_wall_crossing_lower_room_preserves_lower_room() {
        let mut w = lines(&[Vec2::ZERO, Vec2::X * 4., Vec2::ONE * 4., Vec2::Y * 4.]);
        w.push((
            ObjectId(5),
            Wall {
                start: Vec2::new(2., 0.),
                end: Vec2::new(2., 4.),
                elevation: 3.,
                height: 3.,
                ..default()
            },
        ));
        let found = boundaries(&w);
        assert_eq!(found.0.len(), 1);
        assert_eq!(
            found.0[0].source,
            vec![ObjectId(0), ObjectId(1), ObjectId(2), ObjectId(3)]
        );
        assert_eq!((found.0[0].base, found.0[0].top), (0., 3.));
        assert!((geometry::signed_area(&found.0[0].polygon) - 16.).abs() < 1e-4);
        assert_eq!(found.1.len(), 1);
    }
    #[test]
    fn stacked_rooms_same_level_different_elevations_are_both_detected() {
        let rect = [Vec2::ZERO, Vec2::X * 4., Vec2::ONE * 4., Vec2::Y * 4.];
        let mut w = lines(&rect);
        for (i, mut upper) in lines(&rect).into_iter().enumerate() {
            upper.0 = ObjectId(i as u64 + 4);
            upper.1.elevation = 3.;
            upper.1.height = 3.;
            w.push(upper);
        }
        let found = boundaries(&w);
        assert_eq!(found.0.len(), 2);
        assert_eq!(found.1.len(), 2);
        assert_eq!(
            found.0[0].source,
            vec![ObjectId(0), ObjectId(1), ObjectId(2), ObjectId(3)]
        );
        assert_eq!((found.0[0].base, found.0[0].top), (0., 3.));
        assert_eq!(
            found.0[1].source,
            vec![ObjectId(4), ObjectId(5), ObjectId(6), ObjectId(7)]
        );
        assert_eq!((found.0[1].base, found.0[1].top), (3., 6.));
        assert!(
            found
                .0
                .iter()
                .all(|r| (geometry::signed_area(&r.polygon) - 16.).abs() < 1e-4)
        );
    }
    #[test]
    fn shared_double_height_wall_separates_lower_and_upper_rooms() {
        let rect = [Vec2::ZERO, Vec2::X * 4., Vec2::ONE * 4., Vec2::Y * 4.];
        let mut w = lines(&rect);
        w[0].1.height = 6.;
        for (i, mut upper) in lines(&rect).into_iter().skip(1).enumerate() {
            upper.0 = ObjectId(i as u64 + 4);
            upper.1.elevation = 3.;
            upper.1.height = 3.;
            w.push(upper);
        }
        let found = rooms(&w);
        assert_eq!(found.len(), 2);
        assert_eq!(
            found[0].source,
            vec![ObjectId(0), ObjectId(1), ObjectId(2), ObjectId(3)]
        );
        assert_eq!((found[0].base, found[0].top), (0., 3.));
        assert_eq!(
            found[1].source,
            vec![ObjectId(0), ObjectId(4), ObjectId(5), ObjectId(6)]
        );
        assert_eq!((found[1].base, found[1].top), (3., 6.));
    }
}
