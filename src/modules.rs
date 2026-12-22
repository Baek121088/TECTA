//! Smart repetition and reusable modules (Phase 23):
//! - Editable parametric linear, vertical, and mirrored arrays ([`SmartArray`])
//!   whose count, spacing, and mirror plane stay adjustable after creation with
//!   full undo/redo while sharing mesh and material handles.
//! - Reusable assemblies ([`AssemblyLibrary`]) captured from selected scene
//!   elements, preserving relative transforms, parent/child hierarchies,
//!   wall/surface/fixture links, and PBR material assignments while sharing
//!   mesh and material resources across instances.

use std::collections::{HashMap, HashSet};
use std::f32::consts::PI;

use bevy::camera::visibility::VisibilitySystems;
use bevy::prelude::*;
use bevy_egui::egui::{self, RichText};
use bevy_egui::{EguiContexts, EguiPrimaryContextPass};

use crate::array::MAX_COPIES;
use crate::glass::{GlassKind, GlassSurfaces};
use crate::history::{self, Change, History, ObjectSnapshot, SnapshotItem, Transaction};
use crate::levels::Levels;
use crate::look::Capture;
use crate::scene::{ObjectId, ObjectIds};
use crate::selection::{Selected, SelectionCounter};
use crate::walls::Face;
use crate::walls::fixtures::HingeSide;

pub struct ModulesPlugin;

impl Plugin for ModulesPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<AssemblyLibrary>()
            .init_resource::<SmartArrayRebuilds>()
            .add_systems(PostUpdate, remove_orphan_members.before(sync_smart_arrays))
            .add_systems(
                PostUpdate,
                sync_smart_arrays
                    .before(crate::walls::rebuild_walls)
                    .before(crate::surfaces::rebuild)
                    .before(crate::paths::rebuild_paths)
                    .before(crate::materials::MaterialSyncPass)
                    .before(VisibilitySystems::CalculateBounds),
            )
            .add_systems(
                EguiPrimaryContextPass,
                modules_panel.after(crate::workspace::WorkspacePass),
            );
    }
}

/// Type of editable repetition performed by a [`SmartArray`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum RepetitionKind {
    /// Linear array along a 3D spacing vector (`count` total instances).
    #[default]
    Linear,
    /// Vertical stacked array along `+Y` (`count` levels spaced by `vertical_spacing`).
    Vertical,
    /// Mirrored arrangement across an X or Z plane (`2` instances: original + mirror).
    Mirrored,
}

impl RepetitionKind {
    pub const ALL: [Self; 3] = [Self::Linear, Self::Vertical, Self::Mirrored];

    pub fn label(self) -> &'static str {
        match self {
            Self::Linear => "Linear",
            Self::Vertical => "Vertical",
            Self::Mirrored => "Mirrored",
        }
    }
}

/// Mirror symmetry plane axis (plane perpendicular to X or Z).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum MirrorAxis {
    /// Reflect across `x = coord` (`x' = 2*coord - x`).
    #[default]
    X,
    /// Reflect across `z = coord` (`z' = 2*coord - z`).
    Z,
}

impl MirrorAxis {
    pub const ALL: [Self; 2] = [Self::X, Self::Z];

    pub fn label(self) -> &'static str {
        match self {
            Self::X => "Across X",
            Self::Z => "Across Z",
        }
    }
}

/// Editable parametric repetition or mirrored arrangement stored as
/// architectural data. Generated instances live as [`ArrayMember`] children and
/// regenerate whenever `count`, `spacing`, `vertical_spacing`, `mirror_axis`,
/// `mirror_offset`, or the array's transform changes.
#[derive(Component, Clone, Debug)]
pub struct SmartArray {
    pub kind: RepetitionKind,
    /// Total number of instances for `Linear` and `Vertical` (1..=MAX_COPIES).
    pub count: u32,
    /// Step between consecutive instances in `Linear` mode (metres).
    pub spacing: Vec3,
    /// Floor-to-floor vertical step in `Vertical` mode (metres along +Y).
    pub vertical_spacing: f32,
    /// Plane orientation for `Mirrored` mode.
    pub mirror_axis: MirrorAxis,
    /// Signed mirror plane offset from the array's origin along `mirror_axis` (metres).
    pub mirror_offset: f32,
    /// Relative source snapshots (parents before children) centred around local `(0, 0, 0)`.
    pub source: Vec<ObjectSnapshot>,
}

impl PartialEq for SmartArray {
    /// Parameter equality; `source` is fixed after creation so ids stand in for it.
    fn eq(&self, other: &Self) -> bool {
        self.kind == other.kind
            && self.count == other.count
            && self.spacing == other.spacing
            && self.vertical_spacing == other.vertical_spacing
            && self.mirror_axis == other.mirror_axis
            && self.mirror_offset == other.mirror_offset
            && self.source.len() == other.source.len()
            && self
                .source
                .iter()
                .zip(&other.source)
                .all(|(a, b)| a.id == b.id)
    }
}

impl Default for SmartArray {
    fn default() -> Self {
        Self {
            kind: RepetitionKind::Linear,
            count: 3,
            spacing: Vec3::new(2.0, 0.0, 0.0),
            vertical_spacing: 3.0,
            mirror_axis: MirrorAxis::X,
            mirror_offset: 2.0,
            source: Vec::new(),
        }
    }
}

/// Marker on entities generated by a [`SmartArray`]. Snapshotting skips them
/// because [`SmartArray`] regenerates them deterministically from `source`.
#[derive(Component, Clone, Copy, Debug)]
pub struct ArrayMember {
    pub owner: Entity,
}

/// Tracks selective regeneration of [`SmartArray`] entities.
#[derive(Resource, Default, Debug)]
#[allow(dead_code)]
pub struct SmartArrayRebuilds {
    pub count: u64,
    pub last: Vec<ObjectId>,
}

/// Reflects a 2D plan point `(x, z)` across `axis = coord`.
pub fn mirror_point_2d(p: Vec2, axis: MirrorAxis, coord: f32) -> Vec2 {
    match axis {
        MirrorAxis::X => Vec2::new(2.0 * coord - p.x, p.y),
        MirrorAxis::Z => Vec2::new(p.x, 2.0 * coord - p.y),
    }
}

/// Reflects a 3D point across `axis = coord`.
pub fn mirror_point_3d(p: Vec3, axis: MirrorAxis, coord: f32) -> Vec3 {
    match axis {
        MirrorAxis::X => Vec3::new(2.0 * coord - p.x, p.y, p.z),
        MirrorAxis::Z => Vec3::new(p.x, p.y, 2.0 * coord - p.z),
    }
}

/// Reflects a rigid transform across `axis = coord` while preserving upright
/// positive scale (mirroring translation and horizontal yaw so backface culling
/// and normals stay valid).
pub fn mirror_transform(t: Transform, axis: MirrorAxis, coord: f32) -> Transform {
    let translation = mirror_point_3d(t.translation, axis, coord);
    let (yaw, pitch, roll) = t.rotation.to_euler(EulerRot::YXZ);
    let (nyaw, npitch, nroll) = match axis {
        MirrorAxis::X => (PI - yaw, pitch, -roll),
        MirrorAxis::Z => (-yaw, -pitch, -roll),
    };
    Transform {
        translation,
        rotation: Quat::from_euler(EulerRot::YXZ, nyaw, npitch, nroll),
        scale: t.scale,
    }
}

fn flip_face(face: Face) -> Face {
    match face {
        Face::Left => Face::Right,
        Face::Right => Face::Left,
        other => other,
    }
}

/// Applies a translation offset `delta` to a root snapshot (updating
/// world-coordinate data on walls, surfaces, and fence paths, or `transform` on
/// everything else).
pub fn offset_snapshot(snap: &mut ObjectSnapshot, delta: Vec3) {
    let delta2 = Vec2::new(delta.x, delta.z);
    if let Some(wall) = &mut snap.wall {
        wall.start += delta2;
        wall.end += delta2;
        wall.elevation += delta.y;
    } else if let Some(surface) = &mut snap.surface {
        if surface.source.is_empty() {
            for p in &mut surface.polygon {
                *p += delta2;
            }
            surface.elevation += delta.y;
        }
        for p in surface.holes.iter_mut().flatten() {
            *p += delta2;
        }
    } else if let Some(fence) = &mut snap.fence {
        for p in &mut fence.points {
            *p += delta2;
        }
        fence.elevation += delta.y;
    } else if snap.fixture.is_none() {
        snap.transform.translation += delta;
    }
    if let Some(pl) = &mut snap.placement {
        pl.anchor += delta;
    }
}

/// Mirrors a root snapshot across `axis = coord`, keeping architectural data
/// (wall bulge/openings, surface winding, mass normals, fixture hinge/side,
/// fence points, and placement normal/anchor) geometrically valid.
///
/// Returns whether the root's own frame was turned half round about +Y (a
/// mirrored stair or ornament can need that), so what hangs from it has to be turned back.
pub fn mirror_snapshot(snap: &mut ObjectSnapshot, axis: MirrorAxis, coord: f32) -> bool {
    let mut turned = false;
    if let Some(wall) = &mut snap.wall {
        wall.start = mirror_point_2d(wall.start, axis, coord);
        wall.end = mirror_point_2d(wall.end, axis, coord);
        wall.bulge = -wall.bulge;
        for opening in &mut wall.openings.0 {
            if opening.enabled {
                opening.front = flip_face(opening.front);
            }
        }
    } else if let Some(surface) = &mut snap.surface {
        if surface.source.is_empty() {
            for p in &mut surface.polygon {
                *p = mirror_point_2d(*p, axis, coord);
            }
            surface.polygon.reverse();
        }
        // Measured from the middle of the roof.
        let ends = surface.form.ends.iter_mut().map(|(at, _)| at);
        for at in ends.chain(surface.parts.0.iter_mut().map(|p| &mut p.at)) {
            *at = mirror_point_2d(*at, axis, 0.0);
        }
        for hole in &mut surface.holes {
            for p in hole.iter_mut() {
                *p = mirror_point_2d(*p, axis, coord);
            }
            hole.reverse();
        }
    } else if let Some(fence) = &mut snap.fence {
        for p in &mut fence.points {
            *p = mirror_point_2d(*p, axis, coord);
        }
    } else if let Some(fixture) = &mut snap.fixture {
        fixture.front = flip_face(fixture.front);
        fixture.hinge = match fixture.hinge {
            HingeSide::Left => HingeSide::Right,
            HingeSide::Right => HingeSide::Left,
        };
    } else if let Some(mass) = &mut snap.mass {
        // Mirror local vertices around local origin and flip face winding so
        // outward normals remain closed and valid; mirror root translation.
        if let Some(stair) = mass.stair {
            // A stair stays one: its mirror image is another setting of it,
            // so the bar and the next load keep it mirrored.
            let (stair, half) = stair.mirrored(axis);
            *mass = stair.build(mass.level);
            turned = half;
            if turned {
                snap.transform.rotation *= Quat::from_rotation_y(PI);
            }
        } else if mass.ornament.is_some() {
            // Alike left and right: only where it stands and faces changes.
            let q = snap.transform.rotation;
            snap.transform.rotation = match axis {
                MirrorAxis::X => Quat::from_xyzw(q.x, -q.y, -q.z, q.w),
                MirrorAxis::Z => Quat::from_xyzw(-q.x, -q.y, q.z, q.w),
            };
            turned = crate::ornament::Ornament::mirrored(axis);
            if turned {
                snap.transform.rotation *= Quat::from_rotation_y(PI);
            }
        } else {
            for v in &mut mass.vertices {
                match axis {
                    MirrorAxis::X => v.x = -v.x,
                    MirrorAxis::Z => v.z = -v.z,
                }
            }
            for face in &mut mass.faces {
                face.reverse();
            }
        }
        snap.transform.translation = mirror_point_3d(snap.transform.translation, axis, coord);
    } else {
        snap.transform = mirror_transform(snap.transform, axis, coord);
    }

    if let Some(pl) = &mut snap.placement {
        pl.anchor = mirror_point_3d(pl.anchor, axis, coord);
        pl.normal = match axis {
            MirrorAxis::X => Vec3::new(-pl.normal.x, pl.normal.y, pl.normal.z),
            MirrorAxis::Z => Vec3::new(pl.normal.x, pl.normal.y, -pl.normal.z),
        };
    }
    turned
}

/// Computes the anchor `(mean_x, min_y, mean_z)` of a set of root snapshots
/// using their world transforms / architectural geometry.
fn anchor_of(snapshots: &[ObjectSnapshot], worlds: &HashMap<ObjectId, Transform>) -> Vec3 {
    let mut sum_xz = Vec2::ZERO;
    let mut count = 0usize;
    let mut min_y = f32::INFINITY;
    for snap in snapshots {
        if snap.parent.is_some() {
            continue;
        }
        if let Some(w) = &snap.wall {
            sum_xz += w.start.midpoint(w.end);
            min_y = min_y.min(w.elevation);
            count += 1;
        } else if let Some(s) = &snap.surface {
            if !s.polygon.is_empty() {
                let c = s.polygon.iter().copied().sum::<Vec2>() / s.polygon.len() as f32;
                sum_xz += c;
                min_y = min_y.min(s.elevation);
                count += 1;
            }
        } else if let Some(f) = &snap.fence {
            if !f.points.is_empty() {
                let c = f.points.iter().copied().sum::<Vec2>() / f.points.len() as f32;
                sum_xz += c;
                min_y = min_y.min(f.elevation);
                count += 1;
            }
        } else if snap.fixture.is_none() {
            let t = worlds.get(&snap.id).copied().unwrap_or(snap.transform);
            sum_xz += Vec2::new(t.translation.x, t.translation.z);
            min_y = min_y.min(t.translation.y);
            count += 1;
        }
    }
    if count == 0 || !min_y.is_finite() {
        Vec3::ZERO
    } else {
        let xz = sum_xz / count as f32;
        Vec3::new(xz.x, min_y, xz.y)
    }
}

/// Normalizes `snapshots` (parents before children) into a relative template
/// centred on `anchor`, returning `(anchor, relative_snapshots)`.
pub fn normalize_template(
    snapshots: &[ObjectSnapshot],
    worlds: &HashMap<ObjectId, Transform>,
) -> (Vec3, Vec<ObjectSnapshot>) {
    let present: HashSet<ObjectId> = snapshots.iter().map(|s| s.id).collect();
    let roots_fixed: Vec<ObjectSnapshot> = snapshots
        .iter()
        .map(|s| {
            let mut copy = s.clone();
            if copy.parent.is_some_and(|p| !present.contains(&p)) {
                copy.parent = None;
                if let Some(&world) = worlds.get(&copy.id) {
                    copy.transform = world;
                }
            } else if copy.parent.is_none()
                && let Some(&world) = worlds.get(&copy.id)
            {
                copy.transform = world;
            }
            copy
        })
        .collect();
    let anchor = anchor_of(&roots_fixed, worlds);
    let relative = roots_fixed
        .into_iter()
        .map(|mut s| {
            if s.parent.is_none() {
                offset_snapshot(&mut s, -anchor);
            }
            s
        })
        .collect();
    (anchor, relative)
}

/// Remaps one copy of `template` with fresh IDs, preserving internal parent,
/// surface-source, and fixture-host references, and keeping all shared
/// `Handle<Mesh>`, `Handle<StandardMaterial>`, and `MaterialSlots` intact.
fn instantiate_one(
    template: &[ObjectSnapshot],
    ids: &mut impl FnMut() -> ObjectId,
    level: Option<u64>,
    mut transform_root: impl FnMut(&mut ObjectSnapshot),
) -> Vec<ObjectSnapshot> {
    let mut remap = HashMap::with_capacity(template.len());
    for orig in template {
        remap.insert(orig.id, ids());
    }
    let mut out = Vec::with_capacity(template.len());
    for orig in template {
        let mut copy = orig.clone();
        copy.id = remap[&orig.id];
        copy.parent = orig.parent.and_then(|p| remap.get(&p).copied());
        if let Some(surface) = &mut copy.surface {
            if !surface.source.is_empty() {
                for sid in &mut surface.source {
                    if let Some(&new_id) = remap.get(sid) {
                        *sid = new_id;
                    }
                }
                surface.source.sort();
            }
            if let Some(lvl) = level {
                surface.level = lvl;
            }
        }
        if let Some(fixture) = &mut copy.fixture {
            if let Some(&new_host) = remap.get(&fixture.host) {
                fixture.host = new_host;
            }
            if let Some(lvl) = level {
                fixture.level = lvl;
            }
        }
        if let Some(lvl) = level {
            if let Some(w) = &mut copy.wall {
                w.level = lvl;
            }
            if let Some(f) = &mut copy.fence {
                f.level = lvl;
            }
            if let Some(m) = &mut copy.mass {
                m.level = lvl;
            }
            if let Some(i) = &mut copy.instance {
                i.level = lvl;
            }
        }
        if copy.parent.is_none() {
            transform_root(&mut copy);
        }
        out.push(copy);
    }
    out
}

/// Generates all instance snapshots for a [`SmartArray`] relative to its local
/// space (or shifted by `world_origin` for world-coordinate components such as
/// walls, surfaces, and fence paths).
pub fn generate_array_instances(
    array: &SmartArray,
    world_origin: Vec3,
    ids: &mut impl FnMut() -> ObjectId,
) -> Vec<ObjectSnapshot> {
    if array.source.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    match array.kind {
        RepetitionKind::Linear => {
            let count = array.count.clamp(1, MAX_COPIES);
            for k in 0..count {
                let delta = array.spacing * k as f32;
                out.extend(instantiate_one(&array.source, ids, None, |snap| {
                    // World-space architectural primitives (Wall/Surface/Fence)
                    // live at `world_origin + delta`; transform-based objects
                    // sit as children of the SmartArray at local `delta`.
                    let shift =
                        if snap.wall.is_some() || snap.surface.is_some() || snap.fence.is_some() {
                            world_origin + delta
                        } else {
                            delta
                        };
                    offset_snapshot(snap, shift);
                }));
            }
        }
        RepetitionKind::Vertical => {
            let count = array.count.clamp(1, MAX_COPIES);
            let step = Vec3::Y * array.vertical_spacing;
            for k in 0..count {
                let delta = step * k as f32;
                out.extend(instantiate_one(&array.source, ids, None, |snap| {
                    let shift =
                        if snap.wall.is_some() || snap.surface.is_some() || snap.fence.is_some() {
                            world_origin + delta
                        } else {
                            delta
                        };
                    offset_snapshot(snap, shift);
                }));
            }
        }
        RepetitionKind::Mirrored => {
            // Original instance (k = 0).
            out.extend(instantiate_one(&array.source, ids, None, |snap| {
                if snap.wall.is_some() || snap.surface.is_some() || snap.fence.is_some() {
                    offset_snapshot(snap, world_origin);
                }
            }));
            // Mirrored instance (k = 1) across `mirror_axis = mirror_offset`
            // (in local space, or `world_origin.{x|z} + mirror_offset` for world-space primitives).
            let world_coord = match array.mirror_axis {
                MirrorAxis::X => world_origin.x + array.mirror_offset,
                MirrorAxis::Z => world_origin.z + array.mirror_offset,
            };
            let mut turned = HashSet::new();
            let mut mirrored = instantiate_one(&array.source, ids, None, |snap| {
                if snap.wall.is_some() || snap.surface.is_some() || snap.fence.is_some() {
                    offset_snapshot(snap, world_origin);
                    mirror_snapshot(snap, array.mirror_axis, world_coord);
                } else if mirror_snapshot(snap, array.mirror_axis, array.mirror_offset) {
                    turned.insert(snap.id);
                }
            });
            // Children of a turned mass stay where they were.
            let back = Transform::from_rotation(Quat::from_rotation_y(PI));
            for child in &mut mirrored {
                if child.parent.is_some_and(|p| turned.contains(&p)) {
                    child.transform = back.mul_transform(child.transform);
                }
            }
            out.extend(mirrored);
        }
    }
    out
}

/// Despawns generated members whose array was deleted or undone away
/// (world-space walls, surfaces and fences are not children of the array).
fn remove_orphan_members(
    mut commands: Commands,
    mut removed: RemovedComponents<SmartArray>,
    members: Query<(Entity, &ArrayMember)>,
) {
    let gone: HashSet<Entity> = removed.read().collect();
    if gone.is_empty() {
        return;
    }
    for (entity, member) in &members {
        if gone.contains(&member.owner) {
            commands.entity(entity).try_despawn();
        }
    }
}

/// Regenerates [`ArrayMember`] children ONLY for [`SmartArray`] entities whose
/// parameters (or transform, for world-space wall/surface/fence arrays) changed.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub fn sync_smart_arrays(
    mut commands: Commands,
    mut ids: ResMut<ObjectIds>,
    mut rebuilds: ResMut<SmartArrayRebuilds>,
    changed: Query<
        (Entity, &ObjectId, &SmartArray, &Transform),
        Or<(Changed<SmartArray>, Changed<Transform>)>,
    >,
    members: Query<(Entity, &ArrayMember)>,
) {
    if changed.is_empty() {
        return;
    }
    rebuilds.last.clear();

    for (array_entity, array_id, array, array_xform) in &changed {
        // Despawn old generated members for THIS array only.
        for (member_ent, member) in &members {
            if member.owner == array_entity {
                commands.entity(member_ent).try_despawn();
            }
        }

        let instances =
            generate_array_instances(array, array_xform.translation, &mut || ids.next());
        let existing = HashMap::new();
        let mut spawned = HashMap::new();
        for snap in &instances {
            let child = history::spawn_snapshot(&mut commands, snap, &mut spawned, &existing);
            commands.entity(child).insert(ArrayMember {
                owner: array_entity,
            });
            // Root members of transform-based objects parent to `array_entity`
            // so moving/hiding the array moves/hides them automatically.
            // World-space architectural primitives (Wall/Surface/Fence) stay
            // linked via `ArrayMember { owner }` without double-translating.
            let is_world_prim =
                snap.wall.is_some() || snap.surface.is_some() || snap.fence.is_some();
            if snap.parent.is_none() && !is_world_prim {
                commands.entity(child).insert(ChildOf(array_entity));
            }
        }
        rebuilds.count += 1;
        rebuilds.last.push(*array_id);
    }
}

/// Stable identifier of a saved reusable assembly in [`AssemblyLibrary`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct AssemblyId(pub u64);

/// Reusable architectural assembly / module saved from selected scene elements.
/// Preserves relative transforms, hierarchies, linked wall/surface/fixture IDs,
/// PBR material assignments (`MaterialSlots`), and shared `Handle<Mesh>` /
/// `Handle<StandardMaterial>` handles.
#[derive(Clone, Debug)]
pub struct Assembly {
    pub id: AssemblyId,
    pub name: String,
    pub members: Vec<ObjectSnapshot>,
}

/// Library of saved reusable assemblies/modules.
#[derive(Resource, Default)]
pub struct AssemblyLibrary {
    pub open: bool,
    pub selected: Option<AssemblyId>,
    assemblies: Vec<Assembly>,
    next_id: u64,
    draft_name: String,
    pub notice: String,
}

impl AssemblyLibrary {
    pub fn list(&self) -> &[Assembly] {
        &self.assemblies
    }

    pub fn get(&self, id: AssemblyId) -> Option<&Assembly> {
        self.assemblies.iter().find(|a| a.id == id)
    }

    /// The id the next saved assembly gets, for project files.
    pub(crate) fn next_id(&self) -> u64 {
        self.next_id
    }

    /// Replaces the saved assemblies with a project's.
    pub(crate) fn replace(&mut self, assemblies: Vec<Assembly>, next_id: u64) {
        let after = assemblies.iter().map(|a| a.id.0 + 1).max().unwrap_or(0);
        self.next_id = next_id.max(after);
        self.assemblies = assemblies;
        self.selected = None;
    }

    /// Saves `snapshots` (captured via `snapshot_tree`) as a reusable assembly
    /// preserving relative transforms and materials.
    pub fn save_from_snapshots(
        &mut self,
        name: impl Into<String>,
        snapshots: &[ObjectSnapshot],
        worlds: &HashMap<ObjectId, Transform>,
    ) -> Option<AssemblyId> {
        if snapshots.is_empty() {
            return None;
        }
        let (_, relative) = normalize_template(snapshots, worlds);
        let id = AssemblyId(self.next_id.max(1));
        self.next_id = id.0 + 1;
        let name = name.into();
        let name = if name.trim().is_empty() {
            format!("Module {}", id.0)
        } else {
            name.trim().to_owned()
        };
        self.assemblies.push(Assembly {
            id,
            name,
            members: relative,
        });
        self.selected = Some(id);
        Some(id)
    }

    /// Instantiates saved assembly `id` at world anchor `at` on `level`,
    /// returning remapped [`ObjectSnapshot`]s that share all mesh and material
    /// handles with the template.
    pub fn instantiate(
        &self,
        id: AssemblyId,
        at: Vec3,
        level: u64,
        ids: &mut impl FnMut() -> ObjectId,
    ) -> Option<Vec<ObjectSnapshot>> {
        let asm = self.get(id)?;
        Some(instantiate_one(&asm.members, ids, Some(level), |snap| {
            offset_snapshot(snap, at);
        }))
    }

    pub fn remove(&mut self, id: AssemblyId) -> bool {
        let Some(pos) = self.assemblies.iter().position(|a| a.id == id) else {
            return false;
        };
        self.assemblies.remove(pos);
        if self.selected == Some(id) {
            self.selected = self.assemblies.first().map(|a| a.id);
        }
        true
    }
}

#[derive(Default)]
struct OpenArrayEdit {
    active: Option<(ObjectId, SmartArray)>,
}

/// The selected array's settings, written back only when one of them changed:
/// a mutable borrow alone would rebuild its members (and use up object ids)
/// every frame. True while a field is being dragged or typed in.
fn edit_array(ui: &mut egui::Ui, array: &mut Mut<SmartArray>) -> bool {
    let mut edited = (**array).clone();
    let dragging = array_fields(ui, &mut edited);
    array.set_if_neq(edited);
    dragging
}

fn array_fields(ui: &mut egui::Ui, array: &mut SmartArray) -> bool {
    let mut dragging = false;
    ui.horizontal(|ui| {
        for kind in RepetitionKind::ALL {
            ui.selectable_value(&mut array.kind, kind, kind.label());
        }
    });
    match array.kind {
        RepetitionKind::Linear => {
            ui.horizontal(|ui| {
                ui.label("Count");
                let r = ui.add(
                    egui::DragValue::new(&mut array.count)
                        .range(1..=MAX_COPIES)
                        .speed(0.1),
                );
                dragging |= r.dragged() || r.has_focus();
            });
            ui.horizontal(|ui| {
                ui.label("Step");
                let spacing = &mut array.spacing;
                for (v, p) in [
                    (&mut spacing.x, "X "),
                    (&mut spacing.y, "Y "),
                    (&mut spacing.z, "Z "),
                ] {
                    let r = ui.add(
                        egui::DragValue::new(v)
                            .range(-200.0..=200.0)
                            .speed(0.02)
                            .max_decimals(2)
                            .prefix(p),
                    );
                    dragging |= r.dragged() || r.has_focus();
                }
            });
        }
        RepetitionKind::Vertical => {
            ui.horizontal(|ui| {
                ui.label("Floors");
                let r = ui.add(
                    egui::DragValue::new(&mut array.count)
                        .range(1..=MAX_COPIES)
                        .speed(0.1),
                );
                dragging |= r.dragged() || r.has_focus();
                ui.label("Height");
                let r2 = ui.add(
                    egui::DragValue::new(&mut array.vertical_spacing)
                        .range(-50.0..=50.0)
                        .speed(0.02)
                        .max_decimals(2)
                        .suffix(" m"),
                );
                dragging |= r2.dragged() || r2.has_focus();
            });
        }
        RepetitionKind::Mirrored => {
            ui.horizontal(|ui| {
                for axis in MirrorAxis::ALL {
                    ui.selectable_value(&mut array.mirror_axis, axis, axis.label());
                }
            });
            ui.horizontal(|ui| {
                ui.label("Plane offset");
                let r = ui.add(
                    egui::DragValue::new(&mut array.mirror_offset)
                        .range(-200.0..=200.0)
                        .speed(0.02)
                        .max_decimals(2)
                        .suffix(" m"),
                );
                dragging |= r.dragged() || r.has_focus();
            });
        }
    }
    dragging
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn modules_panel(
    mut ctx: EguiContexts,
    mut lib: ResMut<AssemblyLibrary>,
    levels: Res<Levels>,
    capture: Res<Capture>,
    mut glass: ResMut<GlassSurfaces>,
    mut commands: Commands,
    (mut history, mut ids, mut counter, mut open_edit): (
        ResMut<History>,
        ResMut<ObjectIds>,
        ResMut<SelectionCounter>,
        Local<OpenArrayEdit>,
    ),
    (selected, parents, globals): (
        Query<Entity, With<Selected>>,
        Query<&ChildOf>,
        Query<&GlobalTransform>,
    ),
    // Both read the same components, so only one may be borrowed at a time.
    mut arrays: ParamSet<(
        Query<SnapshotItem>,
        Query<(Entity, &ObjectId, &mut SmartArray, Option<&Selected>)>,
    )>,
    members_q: Query<(Entity, &ArrayMember)>,
) -> Result {
    if !lib.open || capture.hiding() {
        return Ok(());
    }
    let egui_ctx = ctx.ctx_mut()?;
    let mut open = !crate::workspace::chrome::take_evicted(egui_ctx, "Modules & Arrays");

    let roots = history::selected_roots(&selected, &parents);
    let selected_array_id = arrays
        .p1()
        .iter()
        .filter_map(|(_, id, _, sel)| sel.map(|s| (s.0, *id)))
        .max_by_key(|(order, _)| *order)
        .map(|(_, id)| id);

    // Commit open edit if selection changed.
    if let Some((active_id, before)) = &open_edit.active
        && selected_array_id != Some(*active_id)
    {
        let active_id = *active_id;
        let before = before.clone();
        open_edit.active = None;
        if let Some((_, _, cur, _)) = arrays.p1().iter().find(|(_, id, ..)| **id == active_id)
            && *cur != before
        {
            history.record(Transaction::new(
                "Edit array",
                vec![Change::SmartArray {
                    id: active_id,
                    before,
                    after: cur.clone(),
                }],
            ));
        }
    }

    let mut create_array_kind: Option<RepetitionKind> = None;
    let mut save_module = false;
    let mut place_module: Option<AssemblyId> = None;
    let mut place_module_array: Option<AssemblyId> = None;
    let mut delete_module: Option<AssemblyId> = None;
    let mut dissolve_array: Option<(Entity, ObjectId)> = None;
    let mut array_edit: Option<(ObjectId, SmartArray, SmartArray, bool)> = None;

    let frame = crate::workspace::chrome::safe_window(egui_ctx, "Modules & Arrays", 334.0, true)
        .frame(crate::workspace::chrome::glass_window_frame())
        .open(&mut open)
        .default_width(304.0)
        .resizable(false)
        .show(egui_ctx, |ui| {
            // 1. Editable Parametric Arrays
            ui.strong("Editable arrays");
            ui.weak("Create live linear, vertical, or mirrored arrays from selection.");
            ui.add_enabled_ui(!roots.is_empty(), |ui| {
                ui.horizontal_wrapped(|ui| {
                    for kind in RepetitionKind::ALL {
                        if ui.button(format!("+ {}", kind.label())).clicked() {
                            create_array_kind = Some(kind);
                        }
                    }
                });
            });

            if let Some(target_id) = selected_array_id
                && let Some((ent, _, mut array, _)) =
                    arrays.p1().iter_mut().find(|(_, id, ..)| **id == target_id)
            {
                ui.separator();
                ui.strong("Selected array");
                let before = array.clone();
                let dragging = edit_array(ui, &mut array);
                if ui
                    .button("Make real (ungroup array)")
                    .on_hover_text("Convert generated instances into independent editable objects")
                    .clicked()
                {
                    dissolve_array = Some((ent, target_id));
                }
                array_edit = Some((target_id, before, array.clone(), dragging));
            }

            // 2. Reusable Assemblies / Modules
            ui.separator();
            ui.strong("Reusable modules (assemblies)");
            ui.horizontal(|ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut lib.draft_name)
                        .desired_width(156.0)
                        .hint_text("Module name"),
                );
                if ui
                    .add_enabled(!roots.is_empty(), egui::Button::new("Save selection"))
                    .on_hover_text(
                        "Save selected objects as a reusable assembly keeping relative transforms and materials",
                    )
                    .clicked()
                {
                    save_module = true;
                }
            });
            if !lib.notice.is_empty() {
                ui.label(RichText::new(&lib.notice).small());
            }

            egui::ScrollArea::vertical()
                .id_salt("assemblies_list")
                .max_height(170.0)
                .show(ui, |ui| {
                    if lib.list().is_empty() {
                        ui.weak("No saved modules yet.");
                    }
                    let mut next_sel = lib.selected;
                    for asm in lib.list() {
                        let is_sel = next_sel == Some(asm.id);
                        ui.horizontal(|ui| {
                            if ui
                                .selectable_label(
                                    is_sel,
                                    format!("{} ({})", asm.name, asm.members.len()),
                                )
                                .clicked()
                            {
                                next_sel = Some(asm.id);
                            }
                            if ui.small_button("Place").clicked() {
                                place_module = Some(asm.id);
                            }
                            if ui.small_button("Array").clicked() {
                                place_module_array = Some(asm.id);
                            }
                            if ui.small_button("×").on_hover_text("Delete module").clicked() {
                                delete_module = Some(asm.id);
                            }
                        });
                    }
                    lib.selected = next_sel;
                });
        });

    if let Some(frame) = frame {
        glass.push_logical(
            frame.response.rect,
            f32::from(crate::workspace::chrome::PANEL_RADIUS),
            GlassKind::Sheet,
            egui_ctx.pixels_per_point(),
        );
    }
    lib.open = open;

    // Handle live SmartArray parameter edits with coalesced undo.
    if let Some((target_id, before, after, dragging)) = array_edit {
        if dragging {
            if open_edit.active.is_none() {
                open_edit.active = Some((target_id, before));
            }
        } else if let Some((active_id, start)) = open_edit.active.take() {
            if active_id == target_id && after != start {
                history.record(Transaction::new(
                    "Edit array",
                    vec![Change::SmartArray {
                        id: target_id,
                        before: start,
                        after,
                    }],
                ));
            }
        } else if after != before {
            history.record(Transaction::new(
                "Edit array",
                vec![Change::SmartArray {
                    id: target_id,
                    before,
                    after,
                }],
            ));
        }
    }

    // Dissolve editable SmartArray into independent objects (undoable).
    if let Some((array_ent, _array_id)) = dissolve_array {
        let mut snaps = Vec::new();
        for (m_ent, m) in &members_q {
            if m.owner != array_ent {
                continue;
            }
            let start = snaps.len();
            history::snapshot_tree_with_members(m_ent, &arrays.p0(), &mut snaps);
            // Roots become free objects at their world transform.
            if let (Some(first), Ok(g)) = (snaps.get_mut(start), globals.get(m_ent))
                && first.wall.is_none()
                && first.surface.is_none()
                && first.fence.is_none()
            {
                first.parent = None;
                first.transform = g.compute_transform();
            } else if let Some(first) = snaps.get_mut(start) {
                first.parent = None;
            }
            commands
                .entity(m_ent)
                .remove::<(ArrayMember, ChildOf)>()
                .insert(snaps[start].transform);
        }
        let mut array_snap = Vec::new();
        history::snapshot_tree(array_ent, &arrays.p0(), &mut array_snap);
        commands.entity(array_ent).despawn();
        history.record(Transaction::new(
            "Make array real",
            vec![Change::Delete(array_snap), Change::Create(snaps)],
        ));
    }

    // Helper to capture selected root snapshots & world transforms.
    let capture_selected =
        |objects: &Query<SnapshotItem>| -> (Vec<ObjectSnapshot>, HashMap<ObjectId, Transform>) {
            let mut snaps = Vec::new();
            let mut worlds = HashMap::new();
            for &root in &roots {
                history::snapshot_tree(root, objects, &mut snaps);
                if let (Ok(item), Ok(g)) = (objects.get(root), globals.get(root)) {
                    worlds.insert(*item.id, g.compute_transform());
                }
            }
            (snaps, worlds)
        };

    if let Some(kind) = create_array_kind {
        let (snaps, worlds) = capture_selected(&arrays.p0());
        if !snaps.is_empty() {
            let (anchor, relative) = normalize_template(&snaps, &worlds);
            let arr = SmartArray {
                kind,
                vertical_spacing: levels.current().height.max(0.5),
                source: relative,
                ..default()
            };
            let id = ids.next();
            let arr_snap = ObjectSnapshot {
                id,
                name: Some(Name::new(format!("{} array {}", kind.label(), id.0))),
                transform: Transform::from_translation(anchor),
                smart_array: Some(Box::new(arr)),
                ..default()
            };
            // Replace original selection with the editable SmartArray as one undoable step.
            for snap in snaps.iter().rev() {
                if let Some(e) = arrays
                    .p0()
                    .iter()
                    .find(|item| *item.id == snap.id)
                    .map(|item| item.entity)
                {
                    commands.entity(e).despawn();
                }
            }
            for e in &selected {
                commands.entity(e).remove::<Selected>();
            }
            let mut spawned = HashMap::new();
            let existing = HashMap::new();
            let ent = history::spawn_snapshot(&mut commands, &arr_snap, &mut spawned, &existing);
            commands.entity(ent).insert(counter.next());
            history.record(Transaction::new(
                format!("Create {} array", kind.label()),
                vec![Change::Delete(snaps), Change::Create(vec![arr_snap])],
            ));
            lib.notice = format!("Created editable {} array.", kind.label());
        }
    }

    if save_module {
        let (snaps, worlds) = capture_selected(&arrays.p0());
        let name = std::mem::take(&mut lib.draft_name);
        if lib.save_from_snapshots(name, &snaps, &worlds).is_some() {
            lib.notice = "Saved reusable module.".into();
        }
    }

    if let Some(id) = delete_module {
        lib.remove(id);
    }

    if let Some(asm_id) = place_module {
        let level = levels.current();
        let at = Vec3::new(0.0, level.elevation, 0.0);
        if let Some(snaps) = lib.instantiate(asm_id, at, level.id, &mut || ids.next()) {
            let name = lib
                .get(asm_id)
                .map_or("module".to_owned(), |a| a.name.clone());
            let new_ids: HashSet<ObjectId> = snaps.iter().map(|s| s.id).collect();
            for e in &selected {
                commands.entity(e).remove::<Selected>();
            }
            let mut spawned = HashMap::new();
            let existing = HashMap::new();
            for snap in &snaps {
                let ent = history::spawn_snapshot(&mut commands, snap, &mut spawned, &existing);
                if snap.parent.is_none_or(|p| !new_ids.contains(&p)) {
                    commands.entity(ent).insert(counter.next());
                }
            }
            history.record(Transaction::new(
                format!("Place module {name}"),
                vec![Change::Create(snaps)],
            ));
            lib.notice = format!("Placed module {name} on {}.", level.name);
        }
    }

    if let Some(asm_id) = place_module_array
        && let Some(asm) = lib.get(asm_id).cloned()
    {
        let level = levels.current();
        let arr = SmartArray {
            kind: RepetitionKind::Linear,
            vertical_spacing: level.height.max(0.5),
            source: asm.members,
            ..default()
        };
        let id = ids.next();
        let arr_snap = ObjectSnapshot {
            id,
            name: Some(Name::new(format!("{} array", asm.name))),
            transform: Transform::from_xyz(0.0, level.elevation, 0.0),
            smart_array: Some(Box::new(arr)),
            ..default()
        };
        for e in &selected {
            commands.entity(e).remove::<Selected>();
        }
        let mut spawned = HashMap::new();
        let existing = HashMap::new();
        let ent = history::spawn_snapshot(&mut commands, &arr_snap, &mut spawned, &existing);
        commands.entity(ent).insert(counter.next());
        history.record(Transaction::new(
            format!("Place {} array", asm.name),
            vec![Change::Create(vec![arr_snap])],
        ));
        lib.notice = format!("Placed {} as editable array.", asm.name);
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history::{HistoryPlugin, HistoryRequest};
    use crate::materials::{MaterialId, MaterialSlots, SlotAssignment};
    use crate::surfaces::Surface;
    use crate::walls::Wall;
    use crate::walls::fixtures::WallFixture;

    fn test_app() -> App {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, TransformPlugin))
            .init_resource::<Assets<Mesh>>()
            .init_resource::<Assets<StandardMaterial>>()
            .init_resource::<ObjectIds>()
            .init_resource::<SelectionCounter>()
            .init_resource::<crate::gizmo::GizmoInteraction>()
            .init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<ButtonInput<MouseButton>>()
            .init_resource::<bevy_egui::input::EguiWantsInput>()
            .init_resource::<AssemblyLibrary>()
            .init_resource::<SmartArrayRebuilds>()
            .add_plugins(HistoryPlugin)
            .add_systems(PostUpdate, sync_smart_arrays);
        app.update();
        app
    }

    #[test]
    fn showing_an_array_in_the_panel_does_not_rebuild_it() {
        let mut app = test_app();
        let array = SmartArray {
            source: vec![ObjectSnapshot {
                id: ObjectId(900),
                ..default()
            }],
            ..default()
        };
        let id = app.world_mut().resource_mut::<ObjectIds>().next();
        let entity = app.world_mut().spawn((id, Transform::IDENTITY, array)).id();
        app.update();
        let built = app.world().resource::<SmartArrayRebuilds>().count;
        for kind in RepetitionKind::ALL {
            app.world_mut().get_mut::<SmartArray>(entity).unwrap().kind = kind;
            app.update();
            let shown = app.world().resource::<SmartArrayRebuilds>().count;
            let free = app.world_mut().resource_mut::<ObjectIds>().next().0;
            for _ in 0..3 {
                let mut array = app.world_mut().get_mut::<SmartArray>(entity).unwrap();
                egui::__run_test_ui(|ui| {
                    edit_array(ui, &mut array);
                });
                app.update();
            }
            assert_eq!(app.world().resource::<SmartArrayRebuilds>().count, shown);
            let now = app.world_mut().resource_mut::<ObjectIds>().next().0;
            assert_eq!(now, free + 1, "showing the array used up ids");
        }
        // Only setting each kind rebuilt it, not showing it.
        assert_eq!(
            app.world().resource::<SmartArrayRebuilds>().count,
            built + 3
        );
    }

    #[test]
    fn editable_linear_and_vertical_array_updates_and_undo_redo() {
        let mut app = test_app();
        let shared_mesh = app
            .world_mut()
            .resource_mut::<Assets<Mesh>>()
            .add(Mesh::from(Cuboid::new(0.5, 1.0, 0.5)));
        let shared_mat = app
            .world_mut()
            .resource_mut::<Assets<StandardMaterial>>()
            .add(StandardMaterial::default());
        let mat_slots = MaterialSlots {
            primary: Some(SlotAssignment::new(MaterialId(7), Vec2::ONE)),
            secondary: None,
        };

        let src_snap = ObjectSnapshot {
            id: ObjectId(900),
            name: Some(Name::new("Column")),
            transform: Transform::IDENTITY,
            mesh: Some(shared_mesh.clone()),
            material: Some(shared_mat.clone()),
            materials: Some(mat_slots.clone()),
            ..default()
        };
        let initial = SmartArray {
            kind: RepetitionKind::Linear,
            count: 3,
            spacing: Vec3::new(2.0, 0.0, 0.0),
            vertical_spacing: 3.0,
            source: vec![src_snap],
            ..default()
        };
        let arr_id = app.world_mut().resource_mut::<ObjectIds>().next();
        let arr_ent = app
            .world_mut()
            .spawn((
                arr_id,
                Transform::IDENTITY,
                Visibility::Inherited,
                initial.clone(),
            ))
            .id();
        app.update();

        // 3 linear instances at x = 0, 2, 4 sharing exact mesh, material & MaterialSlots.
        let mut xs: Vec<f32> = Vec::new();
        {
            let mut q = app.world_mut().query::<(
                &ArrayMember,
                &Transform,
                &Mesh3d,
                &MeshMaterial3d<StandardMaterial>,
                &MaterialSlots,
            )>();
            for (m, xf, mesh, mat, slots) in q.iter(app.world()) {
                assert_eq!(m.owner, arr_ent);
                assert_eq!(mesh.0.id(), shared_mesh.id());
                assert_eq!(mat.0.id(), shared_mat.id());
                assert_eq!(*slots, mat_slots);
                xs.push(xf.translation.x);
            }
        }
        xs.sort_by(f32::total_cmp);
        assert_eq!(xs, vec![0.0, 2.0, 4.0]);

        // Edit array to Vertical stack of 5 floors spaced 3.2 m apart.
        let edited = SmartArray {
            kind: RepetitionKind::Vertical,
            count: 5,
            vertical_spacing: 3.2,
            ..initial.clone()
        };
        *app.world_mut().get_mut::<SmartArray>(arr_ent).unwrap() = edited.clone();
        app.world_mut()
            .resource_mut::<History>()
            .record(Transaction::new(
                "Edit array",
                vec![Change::SmartArray {
                    id: arr_id,
                    before: initial.clone(),
                    after: edited.clone(),
                }],
            ));
        app.update();

        let mut ys: Vec<f32> = Vec::new();
        {
            let mut q = app.world_mut().query::<(&ArrayMember, &Transform)>();
            for (m, xf) in q.iter(app.world()) {
                assert_eq!(m.owner, arr_ent);
                ys.push(xf.translation.y);
            }
        }
        ys.sort_by(f32::total_cmp);
        assert_eq!(ys.len(), 5);
        for (k, y) in ys.iter().enumerate() {
            assert!((*y - k as f32 * 3.2).abs() < 1e-4);
        }

        // Undo restores 3 linear instances; Redo brings back 5 vertical instances.
        app.world_mut().write_message(HistoryRequest::Undo);
        app.update();
        let count_after_undo = app
            .world_mut()
            .query::<&ArrayMember>()
            .iter(app.world())
            .count();
        assert_eq!(count_after_undo, 3);

        app.world_mut().write_message(HistoryRequest::Redo);
        app.update();
        let count_after_redo = app
            .world_mut()
            .query::<&ArrayMember>()
            .iter(app.world())
            .count();
        assert_eq!(count_after_redo, 5);
    }

    #[test]
    fn mirrored_arrangement_mirrors_walls_surfaces_fixtures_and_transforms() {
        let mut wall = Wall {
            start: Vec2::new(0.0, 0.0),
            end: Vec2::new(4.0, 0.0),
            bulge: 0.6,
            ..default()
        };
        wall.openings.0[0].enabled = true;
        wall.openings.0[0].front = Face::Left;

        let mut wall_snap = ObjectSnapshot {
            id: ObjectId(1),
            wall: Some(wall),
            ..default()
        };
        mirror_snapshot(&mut wall_snap, MirrorAxis::X, 5.0);
        let mw = wall_snap.wall.unwrap();
        assert!((mw.start - Vec2::new(10.0, 0.0)).length() < 1e-5);
        assert!((mw.end - Vec2::new(6.0, 0.0)).length() < 1e-5);
        assert!((mw.bulge + 0.6).abs() < 1e-5);
        assert_eq!(mw.openings.0[0].front, Face::Right);

        // Floor polygon keeps positive (CCW) signed area after mirror!
        let mut surf_snap = ObjectSnapshot {
            id: ObjectId(2),
            surface: Some(Surface {
                level: 0,
                source: Vec::new(),
                polygon: vec![
                    Vec2::new(0.0, 0.0),
                    Vec2::new(2.0, 0.0),
                    Vec2::new(2.0, 3.0),
                    Vec2::new(0.0, 3.0),
                ],
                ceiling: false,
                roof: false,
                profile: default(),
                thickness: 0.2,
                elevation: 0.0,
                parts: default(),
                form: default(),
                holes: Vec::new(),
            }),
            ..default()
        };
        mirror_snapshot(&mut surf_snap, MirrorAxis::X, 4.0);
        let poly = &surf_snap.surface.as_ref().unwrap().polygon;
        let area: f32 = poly
            .iter()
            .zip(poly.iter().cycle().skip(1))
            .map(|(a, b)| a.x * b.y - b.x * a.y)
            .sum::<f32>()
            * 0.5;
        assert!(
            area > 5.9,
            "mirrored surface must keep CCW winding, area={area}"
        );

        // Door fixture flips hinge side and front face.
        let mut fix_snap = ObjectSnapshot {
            id: ObjectId(3),
            fixture: Some(WallFixture::door(ObjectId(1), 0, 1.5)),
            ..default()
        };
        mirror_snapshot(&mut fix_snap, MirrorAxis::Z, 0.0);
        let mf = fix_snap.fixture.as_ref().unwrap();
        assert_eq!(mf.front, Face::Right);
        assert_eq!(mf.hinge, HingeSide::Right);

        // Transform mirrors across Z without negative scale.
        let mut obj_snap = ObjectSnapshot {
            id: ObjectId(4),
            transform: Transform::from_xyz(1.0, 0.5, 2.0),
            ..default()
        };
        mirror_snapshot(&mut obj_snap, MirrorAxis::Z, 0.0);
        assert!((obj_snap.transform.translation - Vec3::new(1.0, 0.5, -2.0)).length() < 1e-5);
        assert_eq!(obj_snap.transform.scale, Vec3::ONE);
    }

    #[test]
    fn assembly_preserves_relative_transforms_materials_and_shares_resources() {
        let mut app = test_app();
        let mesh_a = app
            .world_mut()
            .resource_mut::<Assets<Mesh>>()
            .add(Mesh::from(Cuboid::new(1.0, 1.0, 1.0)));
        let mat_a = app
            .world_mut()
            .resource_mut::<Assets<StandardMaterial>>()
            .add(StandardMaterial::default());
        let slots_a = MaterialSlots {
            primary: Some(SlotAssignment::new(MaterialId(3), Vec2::splat(2.0))),
            secondary: None,
        };
        let slots_b = MaterialSlots {
            primary: Some(SlotAssignment::new(MaterialId(5), Vec2::ONE)),
            secondary: None,
        };

        let snaps = vec![
            ObjectSnapshot {
                id: ObjectId(10),
                name: Some(Name::new("Desk")),
                transform: Transform::from_xyz(10.0, 1.0, 4.0),
                mesh: Some(mesh_a.clone()),
                material: Some(mat_a.clone()),
                materials: Some(slots_a.clone()),
                ..default()
            },
            ObjectSnapshot {
                id: ObjectId(11),
                name: Some(Name::new("Chair")),
                transform: Transform::from_xyz(12.0, 1.0, 4.0),
                mesh: Some(mesh_a.clone()),
                material: Some(mat_a.clone()),
                materials: Some(slots_b.clone()),
                ..default()
            },
        ];
        let mut worlds = HashMap::new();
        worlds.insert(ObjectId(10), snaps[0].transform);
        worlds.insert(ObjectId(11), snaps[1].transform);

        let mut lib = AssemblyLibrary::default();
        let asm_id = lib
            .save_from_snapshots("Workstation", &snaps, &worlds)
            .expect("assembly should save");

        let mut next_id = 100u64;
        let mut alloc = || {
            let id = ObjectId(next_id);
            next_id += 1;
            id
        };
        let inst1 = lib
            .instantiate(asm_id, Vec3::new(0.0, 0.0, 0.0), 0, &mut alloc)
            .unwrap();
        let inst2 = lib
            .instantiate(asm_id, Vec3::new(5.0, 3.0, 2.0), 1, &mut alloc)
            .unwrap();

        // Exact relative offset (+2 m along X) preserved in both instances.
        assert!(
            ((inst1[1].transform.translation - inst1[0].transform.translation)
                - Vec3::new(2.0, 0.0, 0.0))
            .length()
                < 1e-5
        );
        assert!(
            ((inst2[1].transform.translation - inst2[0].transform.translation)
                - Vec3::new(2.0, 0.0, 0.0))
            .length()
                < 1e-5
        );
        assert!((inst2[0].transform.translation - Vec3::new(4.0, 3.0, 2.0)).length() < 1e-5);
        // Materials & mesh handles are shared across both instances!
        assert_eq!(inst1[0].materials, Some(slots_a.clone()));
        assert_eq!(inst1[1].materials, Some(slots_b.clone()));
        assert_eq!(inst2[0].materials, Some(slots_a));
        assert_eq!(inst2[1].materials, Some(slots_b));
        assert_eq!(inst1[0].mesh.as_ref().unwrap().id(), mesh_a.id());
        assert_eq!(inst2[0].mesh.as_ref().unwrap().id(), mesh_a.id());
        assert_eq!(inst1[0].material.as_ref().unwrap().id(), mat_a.id());
        assert_eq!(inst2[0].material.as_ref().unwrap().id(), mat_a.id());
    }

    #[test]
    fn assembly_remaps_wall_fixture_and_surface_links_per_instance() {
        let wall_id = ObjectId(1);
        let snaps = vec![
            ObjectSnapshot {
                id: wall_id,
                wall: Some(Wall {
                    start: Vec2::ZERO,
                    end: Vec2::new(4.0, 0.0),
                    ..default()
                }),
                ..default()
            },
            ObjectSnapshot {
                id: ObjectId(2),
                fixture: Some(WallFixture::window(wall_id, 0, 2.0)),
                ..default()
            },
            ObjectSnapshot {
                id: ObjectId(3),
                surface: Some(Surface {
                    level: 0,
                    source: vec![wall_id],
                    polygon: Vec::new(),
                    ceiling: false,
                    roof: false,
                    profile: default(),
                    thickness: 0.2,
                    elevation: 0.0,
                    parts: default(),
                    form: default(),
                    holes: Vec::new(),
                }),
                ..default()
            },
        ];
        let mut lib = AssemblyLibrary::default();
        let asm_id = lib
            .save_from_snapshots("Wall Bay", &snaps, &HashMap::new())
            .unwrap();
        let mut next = 50u64;
        let placed = lib
            .instantiate(asm_id, Vec3::new(10.0, 0.0, 0.0), 2, &mut || {
                let id = ObjectId(next);
                next += 1;
                id
            })
            .unwrap();
        let new_wall_id = placed[0].id;
        assert_ne!(new_wall_id, wall_id);
        assert_eq!(placed[0].wall.unwrap().level, 2);
        assert_eq!(placed[1].fixture.as_ref().unwrap().host, new_wall_id);
        assert_eq!(placed[1].fixture.as_ref().unwrap().level, 2);
        assert_eq!(
            placed[2].surface.as_ref().unwrap().source,
            vec![new_wall_id]
        );
        assert_eq!(placed[2].surface.as_ref().unwrap().level, 2);
    }

    #[test]
    fn editing_one_smart_array_regenerates_only_that_array() {
        let mut app = test_app();
        let make_arr = |app: &mut App, x: f32| {
            let id = app.world_mut().resource_mut::<ObjectIds>().next();
            let arr = SmartArray {
                kind: RepetitionKind::Linear,
                count: 2,
                spacing: Vec3::new(1.0, 0.0, 0.0),
                source: vec![ObjectSnapshot {
                    id: ObjectId(999),
                    transform: Transform::IDENTITY,
                    ..default()
                }],
                ..default()
            };
            let ent = app
                .world_mut()
                .spawn((
                    id,
                    Transform::from_xyz(x, 0.0, 0.0),
                    Visibility::Inherited,
                    arr,
                ))
                .id();
            (ent, id)
        };
        let (ent_a, id_a) = make_arr(&mut app, 0.0);
        let (_ent_b, _id_b) = make_arr(&mut app, 10.0);
        app.update();
        assert_eq!(app.world().resource::<SmartArrayRebuilds>().count, 2);

        // Edit only array A.
        app.world_mut().get_mut::<SmartArray>(ent_a).unwrap().count = 4;
        app.update();
        let rb = app.world().resource::<SmartArrayRebuilds>();
        assert_eq!(rb.count, 3);
        assert_eq!(rb.last, vec![id_a]);
    }
}
