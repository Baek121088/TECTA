//! Interior placement (Phase 22): floor, wall, ceiling and general surface
//! alignment modes, surface-distance and normal-axis rotation offsets editable
//! before and after placement, duplication keeping placement mode, grouping and
//! ungrouping with undo, and non-blocking collision-aware preview ghosts.

use std::collections::{HashMap, HashSet};
use std::f32::consts::PI;

use bevy::camera::CameraUpdateSystems;
use bevy::camera::primitives::Aabb;
use bevy::picking::mesh_picking::ray_cast::{MeshRayCast, MeshRayCastSettings, RayMeshHit};
use bevy::prelude::*;
use bevy::window::PrimaryWindow;
use bevy_egui::egui::{self, Color32, RichText};
use bevy_egui::input::EguiWantsInput;
use bevy_egui::{EguiContexts, EguiPrimaryContextPass};

use crate::camera::{ViewportCamera, ViewportRegion};
use crate::gizmo::GizmoInteraction;
use crate::glass::{GlassKind, GlassSurfaces};
use crate::history::{
    self, Change, EditRequest, History, HistoryRequest, ObjectSnapshot, SnapshotItem, Transaction,
};
use crate::levels::Levels;
use crate::look::Capture;
use crate::materials::MaterialFaceMesh;
use crate::paths::PathPieceMesh;
use crate::scene::{Ground, ObjectId, ObjectIds};
use crate::selection::{Selected, SelectionCounter};
use crate::snapping::{self, Snapping};
use crate::surfaces::Surface;
use crate::walls::{EditorTool, Wall, WallDetailMesh, WallInputSystems, plan_hit, plan_to_world};

/// Penetration margin (metres) below which flush contact with a floor/wall/
/// ceiling is not flagged as a collision.
const COLLISION_MARGIN: f32 = 0.005;

pub struct PlacementPlugin;

impl Plugin for PlacementPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<PlacementSettings>()
            .init_resource::<PlacementPreview>()
            .init_resource::<ActivePlaceSession>()
            .insert_gizmo_config(
                PlacementGizmos,
                GizmoConfig {
                    line: GizmoLineConfig {
                        width: 2.2,
                        ..default()
                    },
                    depth_bias: -1.0,
                    ..default()
                },
            )
            .add_systems(
                Update,
                place_session_input
                    .in_set(WallInputSystems)
                    .after(crate::walls::handles::HandleResetSystems)
                    .before(crate::gizmo::GizmoSystems),
            )
            .add_systems(
                PostUpdate,
                draw_placement_preview
                    .after(TransformSystems::Propagate)
                    .after(CameraUpdateSystems),
            )
            .add_systems(
                EguiPrimaryContextPass,
                placement_panel.after(crate::workspace::WorkspacePass),
            );
    }
}

/// How an interior object aligns to the surface under the cursor.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum PlacementMode {
    /// Upright on floors / upward-facing surfaces or active level plane.
    #[default]
    Floor,
    /// Upright (`+Y` world up) with back (`-Z`) flush against a vertical wall face.
    Wall,
    /// Hanging below a ceiling / downward-facing surface (`-Y`), top flush.
    Ceiling,
    /// Align local `+Y` to any hit surface normal (or keep world up).
    Surface,
}

impl PlacementMode {
    pub const ALL: [Self; 4] = [Self::Floor, Self::Wall, Self::Ceiling, Self::Surface];

    pub fn label(self) -> &'static str {
        match self {
            Self::Floor => "Floor",
            Self::Wall => "Wall",
            Self::Ceiling => "Ceiling",
            Self::Surface => "Surface",
        }
    }
}

/// Architectural placement state stored on placed objects so mode, surface
/// distance offset, and rotation around the surface normal remain editable
/// after placement and are preserved on duplication and undo/redo.
#[derive(Component, Clone, Copy, Debug, PartialEq)]
pub struct Placement {
    pub mode: PlacementMode,
    /// Distance away from the surface along its outward normal (metres).
    pub surface_offset: f32,
    /// Rotation around the effective surface normal (degrees).
    pub rotation_deg: f32,
    /// In `Surface` mode, keep local `+Y` aligned with world `+Y`.
    pub keep_world_up: bool,
    /// Surface anchor point in world space.
    pub anchor: Vec3,
    /// Hit surface normal in world space.
    pub normal: Vec3,
    /// Local axis-aligned bounds `(min, max)` in metres (at unit root scale).
    pub bounds_min: Vec3,
    pub bounds_max: Vec3,
}

impl Placement {
    /// Recomputes the world transform from stored mode, offsets, anchor,
    /// normal, and local bounds.
    pub fn aligned_transform(&self, base_scale: Vec3) -> Transform {
        let (mut xform, _) = compute_placement(
            self.mode,
            self.anchor,
            self.normal,
            self.surface_offset,
            self.rotation_deg,
            self.keep_world_up,
            self.bounds_min,
            self.bounds_max,
        );
        xform.scale = base_scale;
        xform
    }
}

/// Marker on a scene group container created with Group (`Ctrl+G`). Its child
/// objects move, duplicate, and delete together with full undo/redo.
#[derive(Component, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Group;

/// Global interior placement settings shared by Asset Library drops and
/// existing-object / duplicate-in-mode placement.
#[derive(Resource, Clone, Copy, Debug, PartialEq)]
pub struct PlacementSettings {
    pub open: bool,
    pub mode: PlacementMode,
    pub surface_offset: f32,
    pub rotation_deg: f32,
    pub keep_world_up: bool,
}

impl Default for PlacementSettings {
    fn default() -> Self {
        Self {
            open: false,
            mode: PlacementMode::Floor,
            surface_offset: 0.0,
            rotation_deg: 0.0,
            keep_world_up: false,
        }
    }
}

/// Live collision-aware ghost state rendered in the viewport during library
/// drag-and-drop or interactive object placement. Never blocks placement.
#[derive(Resource, Default, Clone, Debug)]
pub struct PlacementPreview {
    pub active: bool,
    pub transform: Transform,
    pub anchor: Vec3,
    pub normal: Vec3,
    pub bounds_min: Vec3,
    pub bounds_max: Vec3,
    pub colliding: bool,
    pub label: String,
}

#[derive(Default, Reflect, GizmoConfigGroup)]
struct PlacementGizmos;

fn box_corners(min: Vec3, max: Vec3) -> [Vec3; 8] {
    [
        Vec3::new(min.x, min.y, min.z),
        Vec3::new(max.x, min.y, min.z),
        Vec3::new(min.x, max.y, min.z),
        Vec3::new(max.x, max.y, min.z),
        Vec3::new(min.x, min.y, max.z),
        Vec3::new(max.x, min.y, max.z),
        Vec3::new(min.x, max.y, max.z),
        Vec3::new(max.x, max.y, max.z),
    ]
}

/// Computes `(aligned_transform, effective_normal)` for placing an object with
/// local metre-space bounds `[bounds_min, bounds_max]` at surface hit
/// `(anchor, hit_normal)`.
#[allow(clippy::too_many_arguments)]
pub fn compute_placement(
    mode: PlacementMode,
    anchor: Vec3,
    hit_normal: Vec3,
    surface_offset: f32,
    rotation_deg: f32,
    keep_world_up: bool,
    bounds_min: Vec3,
    bounds_max: Vec3,
) -> (Transform, Vec3) {
    let offset = if surface_offset.is_finite() {
        surface_offset
    } else {
        0.0
    };
    let angle = if rotation_deg.is_finite() {
        rotation_deg.to_radians()
    } else {
        0.0
    };
    let corners = box_corners(bounds_min, bounds_max);

    let (eff_normal, rot) = match mode {
        PlacementMode::Floor => (Vec3::Y, Quat::from_rotation_y(angle)),
        PlacementMode::Wall => {
            let n = Vec3::new(hit_normal.x, 0.0, hit_normal.z).normalize_or(Vec3::Z);
            // Align local +Z with outward wall normal `n` and local +Y with world +Y,
            // so back (-Z) rests flush against the wall upright.
            let x_axis = Vec3::Y.cross(n).normalize_or(Vec3::X);
            let y_axis = n.cross(x_axis).normalize_or(Vec3::Y);
            let base = Quat::from_mat3(&Mat3::from_cols(x_axis, y_axis, n));
            let rot = Quat::from_axis_angle(n, angle) * base;
            (n, rot)
        }
        PlacementMode::Ceiling => {
            let n = Vec3::NEG_Y;
            // Upright hanging orientation, rotated around the ceiling normal (-Y).
            let rot = Quat::from_axis_angle(n, angle);
            (n, rot)
        }
        PlacementMode::Surface => {
            let n = hit_normal.normalize_or(Vec3::Y);
            let rot = if keep_world_up {
                Quat::from_rotation_y(angle)
            } else {
                let base = if n.dot(Vec3::Y) < -0.9999 {
                    Quat::from_rotation_x(PI)
                } else {
                    Quat::from_rotation_arc(Vec3::Y, n)
                };
                Quat::from_axis_angle(n, angle) * base
            };
            (n, rot)
        }
    };

    // Push the object along `eff_normal` so its nearest corner sits flush at
    // `anchor`, then add the user's `surface_offset`.
    let min_proj = corners
        .iter()
        .map(|&c| (rot * c).dot(eff_normal))
        .fold(f32::INFINITY, f32::min);
    let flush = if min_proj.is_finite() { -min_proj } else { 0.0 };
    let translation = anchor + eff_normal * (flush + offset);

    (
        Transform {
            translation,
            rotation: rot,
            scale: Vec3::ONE,
        },
        eff_normal,
    )
}

/// World-space AABB enclosing local bounds `[local_min, local_max]` under
/// `transform` (note: local bounds already include metre normalization, so
/// `transform.rotation` and `transform.translation` are applied directly;
/// scale is respected if `!= Vec3::ONE`).
pub fn world_aabb(transform: Transform, local_min: Vec3, local_max: Vec3) -> (Vec3, Vec3) {
    let mut min = Vec3::splat(f32::INFINITY);
    let mut max = Vec3::splat(f32::NEG_INFINITY);
    for c in box_corners(local_min, local_max) {
        let p = transform.transform_point(c);
        min = min.min(p);
        max = max.max(p);
    }
    (min, max)
}

/// Returns true if two world-space AABBs penetrate each other by more than
/// `margin` along all three axes (flush contact <= `margin` returns false).
pub fn boxes_overlap(a: (Vec3, Vec3), b: (Vec3, Vec3), margin: f32) -> bool {
    let m = margin.max(0.0);
    a.0.x + m < b.1.x
        && a.1.x - m > b.0.x
        && a.0.y + m < b.1.y
        && a.1.y - m > b.0.y
        && a.0.z + m < b.1.z
        && a.1.z - m > b.0.z
}

/// Tests whether `ghost` penetrates any obstacle AABB beyond
/// [`COLLISION_MARGIN`].
pub fn check_collision(
    ghost: (Vec3, Vec3),
    obstacles: impl IntoIterator<Item = (Vec3, Vec3)>,
) -> bool {
    obstacles
        .into_iter()
        .any(|obs| boxes_overlap(ghost, obs, COLLISION_MARGIN))
}

/// Selects the best surface hit `(anchor, normal)` for `mode` given sorted
/// raycast hits (nearest first) and active level `(elevation, height)`.
pub fn resolve_surface_hit(
    mode: PlacementMode,
    ray: Ray3d,
    level_elevation: f32,
    level_height: f32,
    hits: &[(Entity, RayMeshHit)],
    is_wall: impl Fn(Entity) -> bool,
) -> Option<(Vec3, Vec3)> {
    match mode {
        PlacementMode::Floor => {
            if let Some((_, hit)) = hits.iter().find(|(_, h)| h.normal.y > 0.5) {
                return Some((hit.point, hit.normal.normalize_or(Vec3::Y)));
            }
            plan_hit(ray, level_elevation).map(|p| (plan_to_world(p, level_elevation), Vec3::Y))
        }
        PlacementMode::Wall => {
            if let Some((_, hit)) = hits
                .iter()
                .find(|(e, h)| is_wall(*e) && h.normal.y.abs() < 0.45)
            {
                return Some((hit.point, hit.normal.normalize_or(Vec3::Z)));
            }
            if let Some((_, hit)) = hits.iter().find(|(_, h)| h.normal.y.abs() < 0.45) {
                return Some((hit.point, hit.normal.normalize_or(Vec3::Z)));
            }
            None
        }
        PlacementMode::Ceiling => {
            if let Some((_, hit)) = hits.iter().find(|(_, h)| h.normal.y < -0.5) {
                return Some((hit.point, hit.normal.normalize_or(Vec3::NEG_Y)));
            }
            let ceiling_y = level_elevation + level_height;
            plan_hit(ray, ceiling_y).map(|p| (plan_to_world(p, ceiling_y), Vec3::NEG_Y))
        }
        PlacementMode::Surface => {
            if let Some((_, hit)) = hits.first() {
                return Some((hit.point, hit.normal.normalize_or(Vec3::Y)));
            }
            plan_hit(ray, level_elevation).map(|p| (plan_to_world(p, level_elevation), Vec3::Y))
        }
    }
}

/// Snaps `anchor` along the tangent plane of `normal` when snapping is active.
pub fn snap_anchor(anchor: Vec3, normal: Vec3, step: Option<f32>, bypass: bool) -> Vec3 {
    let Some(step) = step.filter(|_| !bypass) else {
        return anchor;
    };
    let n = normal.normalize_or(Vec3::Y);
    if n.y.abs() > 0.9 {
        Vec3::new(
            snapping::snap(anchor.x, step),
            anchor.y,
            snapping::snap(anchor.z, step),
        )
    } else {
        // Snap height and lateral position along wall plane while keeping anchor on the surface.
        let (u, v) = crate::uv::basis_for_normal(n);
        let d_n = anchor.dot(n);
        let d_u = snapping::snap(anchor.dot(u), step);
        let d_v = snapping::snap(anchor.dot(v), step);
        n * d_n + u * d_u + v * d_v
    }
}

/// Collects world-space AABBs of scene objects for collision-aware previews,
/// excluding `Ground` and any entity in `ignored`.
pub(crate) fn collect_obstacle_aabbs(
    ignored: &HashSet<Entity>,
    meshes: &Query<(Entity, &Aabb, &GlobalTransform), Without<Ground>>,
    parents: &Query<&ChildOf>,
    objects: &Query<(), (With<ObjectId>, Without<Ground>)>,
) -> Vec<(Vec3, Vec3)> {
    let mut out = Vec::new();
    for (entity, aabb, global) in meshes {
        if ignored.contains(&entity) {
            continue;
        }
        // Only collide with entities owned by a scene object (skip gizmos/UI).
        let mut cur = Some(entity);
        let mut owned = false;
        let mut skip = false;
        while let Some(e) = cur {
            if ignored.contains(&e) {
                skip = true;
                break;
            }
            if objects.contains(e) {
                owned = true;
            }
            cur = parents.get(e).ok().map(ChildOf::parent);
        }
        if !owned || skip {
            continue;
        }
        let center = Vec3::from(aabb.center);
        let half = Vec3::from(aabb.half_extents);
        let mut min = Vec3::splat(f32::INFINITY);
        let mut max = Vec3::splat(f32::NEG_INFINITY);
        for c in box_corners(center - half, center + half) {
            let p = global.transform_point(c);
            min = min.min(p);
            max = max.max(p);
        }
        if min.is_finite() && max.is_finite() {
            out.push((min, max));
        }
    }
    out
}

/// Computes combined local-space bounds `[min, max]` of an entity and its
/// descendant meshes in `root`'s coordinate space (metres, with root scale
/// baked in if `include_root_scale` is true).
pub(crate) fn subtree_local_bounds(
    root: Entity,
    root_global: GlobalTransform,
    children_q: &Query<&Children>,
    bounds_q: &Query<(&Aabb, &GlobalTransform)>,
) -> (Vec3, Vec3) {
    let inv = root_global.to_matrix().inverse();
    let mut min = Vec3::splat(f32::INFINITY);
    let mut max = Vec3::splat(f32::NEG_INFINITY);
    let mut stack = vec![root];
    while let Some(e) = stack.pop() {
        if let Ok((aabb, g)) = bounds_q.get(e) {
            let center = Vec3::from(aabb.center);
            let half = Vec3::from(aabb.half_extents);
            for c in box_corners(center - half, center + half) {
                let local = inv.transform_point3(g.transform_point(c));
                min = min.min(local);
                max = max.max(local);
            }
        }
        if let Ok(ch) = children_q.get(e) {
            stack.extend(ch.iter());
        }
    }
    if min.is_finite() && max.is_finite() && (max - min).length_squared() > 1e-6 {
        (min, max)
    } else {
        (Vec3::new(-0.25, 0.0, -0.25), Vec3::new(0.25, 0.5, 0.25))
    }
}

enum SessionKind {
    Move {
        entity: Entity,
        id: ObjectId,
        before_transform: Transform,
        before_placement: Option<Placement>,
        base_scale: Vec3,
    },
    Duplicate {
        snapshots: Vec<ObjectSnapshot>,
        base_scale: Vec3,
    },
}

#[derive(Resource, Default)]
pub struct ActivePlaceSession {
    kind: Option<SessionKind>,
    bounds_min: Vec3,
    bounds_max: Vec3,
    label: String,
    request_move: bool,
    request_duplicate: bool,
}

impl ActivePlaceSession {
    pub fn active(&self) -> bool {
        self.kind.is_some()
    }

    pub fn cancel(&mut self) {
        self.kind = None;
    }
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn place_session_input(
    mut commands: Commands,
    (mouse, keys, egui_input, region, tool): (
        Res<ButtonInput<MouseButton>>,
        Res<ButtonInput<KeyCode>>,
        Res<EguiWantsInput>,
        Res<ViewportRegion>,
        Res<EditorTool>,
    ),
    (levels, snapping, mut settings, mut preview, mut session, mut gizmo): (
        Res<Levels>,
        Res<Snapping>,
        ResMut<PlacementSettings>,
        ResMut<PlacementPreview>,
        ResMut<ActivePlaceSession>,
        ResMut<GizmoInteraction>,
    ),
    (mut history, mut ids, mut counter, mut history_requests): (
        ResMut<History>,
        ResMut<ObjectIds>,
        ResMut<SelectionCounter>,
        MessageReader<HistoryRequest>,
    ),
    window: Single<&Window, With<PrimaryWindow>>,
    camera: Single<(&Camera, &GlobalTransform), With<ViewportCamera>>,
    (selected, parents, children_q, bounds_q, globals, objects_snap, ids_q): (
        Query<Entity, With<Selected>>,
        Query<&ChildOf>,
        Query<&Children>,
        Query<(&Aabb, &GlobalTransform)>,
        Query<&GlobalTransform>,
        Query<SnapshotItem>,
        Query<(Entity, &ObjectId)>,
    ),
    (mut ray_cast, scene_aabbs, scene_objs, walls, face_meshes, detail_meshes, path_pieces): (
        MeshRayCast,
        Query<(Entity, &Aabb, &GlobalTransform), Without<Ground>>,
        Query<(), (With<ObjectId>, Without<Ground>)>,
        Query<(), With<Wall>>,
        Query<&ChildOf, With<MaterialFaceMesh>>,
        Query<&ChildOf, With<WallDetailMesh>>,
        Query<&ChildOf, With<PathPieceMesh>>,
    ),
) {
    let typing = egui_input.wants_any_keyboard_input();
    let ctrl = keys.any_pressed([KeyCode::ControlLeft, KeyCode::ControlRight]);
    let shift = keys.any_pressed([KeyCode::ShiftLeft, KeyCode::ShiftRight]);

    if history_requests.read().count() > 0 || *tool != EditorTool::Select {
        if session.active() {
            session.cancel();
            preview.active = false;
            gizmo.other_drag = false;
        }
        return;
    }

    // Ctrl+Shift+D triggers Duplicate & Place (preserving the object's placement mode).
    if ctrl && shift && keys.just_pressed(KeyCode::KeyD) && !typing && !session.active() {
        session.request_duplicate = true;
    }

    // Start Move or Duplicate-in-Mode session from UI button or shortcut.
    let start_move = std::mem::take(&mut session.request_move);
    let start_dup = std::mem::take(&mut session.request_duplicate);
    if (start_move || start_dup)
        && let Some(&root) = history::selected_roots(&selected, &parents).first()
        && let Ok(item) = objects_snap.get(root)
        && item.wall.is_none()
        && item.surface.is_none()
        && item.fixture.is_none()
        && item.fence.is_none()
        && let Ok(&root_global) = globals.get(root)
    {
        let (bmin, bmax) = subtree_local_bounds(root, root_global, &children_q, &bounds_q);
        // Preserve existing Placement mode & offsets when duplicating or re-placing!
        if let Some(p) = item.placement {
            settings.mode = p.mode;
            settings.surface_offset = p.surface_offset;
            settings.rotation_deg = p.rotation_deg;
            settings.keep_world_up = p.keep_world_up;
        }
        let base_scale = item.transform.scale;
        let label = item
            .name
            .map_or_else(|| format!("Object {}", item.id.0), |n| n.to_string());
        if start_move {
            session.kind = Some(SessionKind::Move {
                entity: root,
                id: *item.id,
                before_transform: *item.transform,
                before_placement: item.placement.copied(),
                base_scale,
            });
        } else {
            let mut snaps = Vec::new();
            history::snapshot_tree(root, &objects_snap, &mut snaps);
            session.kind = Some(SessionKind::Duplicate {
                snapshots: snaps,
                base_scale,
            });
        }
        session.bounds_min = bmin;
        session.bounds_max = bmax;
        session.label = label;
    }

    if !session.active() {
        return;
    }

    if keys.just_pressed(KeyCode::Escape) && !typing {
        session.cancel();
        preview.active = false;
        gizmo.other_drag = false;
        return;
    }

    // Quick keyboard adjustments while placing.
    if !typing {
        for (key, mode) in [
            (KeyCode::Digit1, PlacementMode::Floor),
            (KeyCode::Digit2, PlacementMode::Wall),
            (KeyCode::Digit3, PlacementMode::Ceiling),
            (KeyCode::Digit4, PlacementMode::Surface),
        ] {
            if keys.just_pressed(key) {
                settings.mode = mode;
            }
        }
        if keys.just_pressed(KeyCode::KeyR) {
            let step = snapping.rotate_step().unwrap_or(15.0);
            let dir = if shift { -1.0 } else { 1.0 };
            settings.rotation_deg = (settings.rotation_deg + dir * step).rem_euclid(360.0);
        }
    }

    gizmo.other_drag = true;
    preview.active = false;

    if egui_input.wants_any_pointer_input() {
        return;
    }
    let Some(cursor) = window.cursor_position() else {
        return;
    };
    if !region
        .0
        .is_some_and(|r| r.as_rect().contains(cursor * window.scale_factor()))
    {
        return;
    }
    let (camera, cam_xform) = *camera;
    let Ok(ray) = camera.viewport_to_world(cam_xform, cursor) else {
        return;
    };

    // Ignore the moving object's own subtree during raycast & collision check.
    let mut ignored = HashSet::new();
    if let Some(SessionKind::Move { entity, .. }) = &session.kind {
        let mut stack = vec![*entity];
        while let Some(e) = stack.pop() {
            ignored.insert(e);
            if let Ok(ch) = children_q.get(e) {
                stack.extend(ch.iter());
            }
        }
    }

    let filter = |e: Entity| {
        if ignored.contains(&e) {
            return false;
        }
        let owner = face_meshes
            .get(e)
            .or_else(|_| detail_meshes.get(e))
            .or_else(|_| path_pieces.get(e))
            .map_or(e, ChildOf::parent);
        if ignored.contains(&owner) {
            return false;
        }
        scene_objs.contains(owner)
    };
    let rc_settings = MeshRayCastSettings::default().with_filter(&filter);
    let hits = ray_cast.cast_ray(ray, &rc_settings);
    let level = levels.current();
    let is_wall_hit = |e: Entity| {
        let owner = face_meshes
            .get(e)
            .or_else(|_| detail_meshes.get(e))
            .map_or(e, ChildOf::parent);
        walls.contains(owner)
    };
    let Some((raw_anchor, hit_normal)) = resolve_surface_hit(
        settings.mode,
        ray,
        level.elevation,
        level.height,
        hits,
        is_wall_hit,
    ) else {
        return;
    };

    let anchor = snap_anchor(
        raw_anchor,
        hit_normal,
        snapping.translate_step(),
        snapping::bypass_held(&keys),
    );
    let (aligned, eff_normal) = compute_placement(
        settings.mode,
        anchor,
        hit_normal,
        settings.surface_offset,
        settings.rotation_deg,
        settings.keep_world_up,
        session.bounds_min,
        session.bounds_max,
    );

    let ghost_box = world_aabb(aligned, session.bounds_min, session.bounds_max);
    let obstacles = collect_obstacle_aabbs(&ignored, &scene_aabbs, &parents, &scene_objs);
    let colliding = check_collision(ghost_box, obstacles);

    preview.active = true;
    preview.transform = aligned;
    preview.anchor = anchor;
    preview.normal = eff_normal;
    preview.bounds_min = session.bounds_min;
    preview.bounds_max = session.bounds_max;
    preview.colliding = colliding;
    preview.label = session.label.clone();

    // Commit on left click — NEVER blocked by `colliding`.
    if !mouse.just_pressed(MouseButton::Left) {
        return;
    }

    let placement_comp = Placement {
        mode: settings.mode,
        surface_offset: settings.surface_offset,
        rotation_deg: settings.rotation_deg,
        keep_world_up: settings.keep_world_up,
        anchor,
        normal: eff_normal,
        bounds_min: session.bounds_min,
        bounds_max: session.bounds_max,
    };

    match &session.kind {
        Some(SessionKind::Move {
            entity,
            id,
            before_transform,
            before_placement,
            base_scale,
        }) => {
            let mut next_xform = aligned;
            next_xform.scale = *base_scale;
            commands
                .entity(*entity)
                .insert((next_xform, placement_comp));
            history.record(Transaction::new(
                "Place object",
                vec![
                    Change::Transform {
                        id: *id,
                        before: *before_transform,
                        after: next_xform,
                    },
                    Change::Placement {
                        id: *id,
                        before: *before_placement,
                        after: Some(placement_comp),
                    },
                ],
            ));
            session.cancel();
            preview.active = false;
            gizmo.other_drag = false;
        }
        Some(SessionKind::Duplicate {
            snapshots,
            base_scale,
        }) => {
            let existing: HashMap<ObjectId, Entity> =
                ids_q.iter().map(|(e, id)| (*id, e)).collect();
            let mut remap = HashMap::new();
            let copies: Vec<ObjectSnapshot> = snapshots
                .iter()
                .enumerate()
                .map(|(idx, original)| {
                    let id = ids.next();
                    remap.insert(original.id, id);
                    let mut snap = ObjectSnapshot {
                        id,
                        name: original
                            .name
                            .as_ref()
                            .map(|n| Name::new(format!("{n} copy"))),
                        parent: original.parent.map(|p| remap.get(&p).copied().unwrap_or(p)),
                        ..original.clone()
                    };
                    if idx == 0 {
                        let mut xform = aligned;
                        xform.scale = *base_scale;
                        snap.transform = xform;
                        snap.parent = None;
                        snap.placement = Some(placement_comp);
                    }
                    snap
                })
                .collect();
            for e in &selected {
                commands.entity(e).remove::<Selected>();
            }
            let mut spawned = HashMap::new();
            for (idx, copy) in copies.iter().enumerate() {
                let entity = history::spawn_snapshot(&mut commands, copy, &mut spawned, &existing);
                if idx == 0 {
                    commands.entity(entity).insert(counter.next());
                }
            }
            history.record(Transaction::new(
                "Duplicate & place",
                vec![Change::Create(copies)],
            ));
            // Plain click finishes; Shift+click keeps stamping copies in the same mode!
            if !shift {
                session.cancel();
                preview.active = false;
                gizmo.other_drag = false;
            }
        }
        None => {}
    }
}

fn draw_placement_preview(
    mut gizmos: Gizmos<PlacementGizmos>,
    preview: Res<PlacementPreview>,
    capture: Res<Capture>,
) {
    if !preview.active || capture.hiding() {
        return;
    }
    let color = if preview.colliding {
        Color::srgb(1.0, 0.28, 0.18)
    } else {
        Color::srgb(0.25, 0.85, 0.95)
    };
    let c = box_corners(preview.bounds_min, preview.bounds_max)
        .map(|p| preview.transform.transform_point(p));
    let edges = [
        (0, 1),
        (1, 3),
        (3, 2),
        (2, 0),
        (4, 5),
        (5, 7),
        (7, 6),
        (6, 4),
        (0, 4),
        (1, 5),
        (2, 6),
        (3, 7),
    ];
    for (a, b) in edges {
        gizmos.line(c[a], c[b], color);
    }
    if preview.colliding {
        // Cross diagonals highlight overlap clearly while still allowing drop.
        gizmos.line(c[0], c[7], color);
        gizmos.line(c[1], c[6], color);
    }
    // Draw surface anchor ring and outward normal arrow.
    let n = preview.normal.normalize_or(Vec3::Y);
    let rot = if n.dot(Vec3::Z) < -0.9999 {
        Quat::from_rotation_x(PI)
    } else {
        Quat::from_rotation_arc(Vec3::Z, n)
    };
    gizmos.circle(
        Isometry3d::new(preview.anchor + n * 0.005, rot),
        0.14,
        color,
    );
    gizmos.line(preview.anchor, preview.anchor + n * 0.35, color);
}

#[derive(Default)]
struct OpenPlacementEdit {
    active: Option<(ObjectId, Transform, Placement)>,
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn placement_panel(
    mut ctx: EguiContexts,
    mut settings: ResMut<PlacementSettings>,
    preview: Res<PlacementPreview>,
    mut session: ResMut<ActivePlaceSession>,
    snapping: Res<Snapping>,
    capture: Res<Capture>,
    mut glass: ResMut<GlassSurfaces>,
    mut commands: Commands,
    mut history: ResMut<History>,
    mut edits: MessageWriter<EditRequest>,
    mut open_edit: Local<OpenPlacementEdit>,
    selected_q: Query<(
        Entity,
        &ObjectId,
        &Selected,
        &Transform,
        Option<&Placement>,
        Has<Group>,
        Has<Wall>,
        Has<Surface>,
        Has<crate::walls::fixtures::WallFixture>,
        Has<crate::paths::FencePath>,
    )>,
    parents: Query<&ChildOf>,
    selected_only: Query<Entity, With<Selected>>,
) -> Result {
    if !settings.open || capture.hiding() {
        return Ok(());
    }
    let egui_ctx = ctx.ctx_mut()?;
    let mut open = !crate::workspace::chrome::take_evicted(egui_ctx, "Interior placement");

    let roots = history::selected_roots(&selected_only, &parents);
    let movable_roots = roots
        .iter()
        .filter(|&&e| {
            selected_q
                .get(e)
                .is_ok_and(|(_, _, _, _, _, _, w, s, f, p)| !w && !s && !f && !p)
        })
        .count();
    let any_group = selected_q.iter().any(|(_, _, _, _, _, g, ..)| g);
    let primary = selected_q
        .iter()
        .max_by_key(|(_, _, sel, ..)| sel.0)
        .map(|(e, id, _, xf, pl, _, w, s, f, p)| (e, *id, *xf, pl.copied(), !w && !s && !f && !p));

    if let Some((active_id, before_xf, before_pl)) = open_edit.active
        && primary.map(|p| p.1) != Some(active_id)
    {
        open_edit.active = None;
        if let Some((_, _, _, cur_xf, Some(cur_pl), ..)) =
            selected_q.iter().find(|(_, id, ..)| **id == active_id)
            && (*cur_xf != before_xf || *cur_pl != before_pl)
        {
            history.record(Transaction::new(
                "Adjust placement",
                vec![
                    Change::Transform {
                        id: active_id,
                        before: before_xf,
                        after: *cur_xf,
                    },
                    Change::Placement {
                        id: active_id,
                        before: Some(before_pl),
                        after: Some(*cur_pl),
                    },
                ],
            ));
        }
    }

    let rot_step = snapping.rotate_step().unwrap_or(15.0);
    let mut post_edit: Option<(Entity, ObjectId, Transform, Placement, Placement, bool)> = None;

    let frame = crate::workspace::chrome::safe_window(egui_ctx, "Interior placement", 322.0, true)
        .frame(crate::workspace::chrome::glass_window_frame())
        .open(&mut open)
        .default_width(292.0)
        .resizable(false)
        .show(egui_ctx, |ui| {
            ui.strong("Placement mode");
            ui.horizontal_wrapped(|ui| {
                for mode in PlacementMode::ALL {
                    ui.selectable_value(&mut settings.mode, mode, mode.label());
                }
            });
            if settings.mode == PlacementMode::Surface {
                ui.checkbox(&mut settings.keep_world_up, "Keep world up");
            }

            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.label("Offset");
                ui.add(
                    egui::DragValue::new(&mut settings.surface_offset)
                        .range(-5.0..=5.0)
                        .speed(0.01)
                        .max_decimals(3)
                        .suffix(" m"),
                );
                if ui.small_button("0").clicked() {
                    settings.surface_offset = 0.0;
                }
            });
            ui.horizontal(|ui| {
                ui.label("Rotate");
                ui.add(
                    egui::DragValue::new(&mut settings.rotation_deg)
                        .range(-360.0..=360.0)
                        .speed(1.0)
                        .max_decimals(1)
                        .suffix("°"),
                );
                if ui.small_button(format!("-{rot_step:.0}°")).clicked() {
                    settings.rotation_deg = (settings.rotation_deg - rot_step).rem_euclid(360.0);
                }
                if ui.small_button(format!("+{rot_step:.0}°")).clicked() {
                    settings.rotation_deg = (settings.rotation_deg + rot_step).rem_euclid(360.0);
                }
            });

            if preview.active {
                ui.separator();
                if preview.colliding {
                    ui.label(
                        RichText::new("Overlap detected (placement allowed)")
                            .color(Color32::from_rgb(255, 110, 85)),
                    );
                } else {
                    ui.weak(format!("Placing {} (clear)", preview.label));
                }
            }

            ui.separator();
            ui.strong("Selection");
            ui.horizontal_wrapped(|ui| {
                let can_place = primary.is_some_and(|p| p.4);
                if ui
                    .add_enabled(can_place, egui::Button::new("Place at cursor"))
                    .on_hover_text("Reposition selected object using active placement mode")
                    .clicked()
                {
                    session.request_move = true;
                }
                if ui
                    .add_enabled(can_place, egui::Button::new("Duplicate & place"))
                    .on_hover_text(
                        "Duplicate keeping placement mode (Ctrl+Shift+D; Shift+click to stamp)",
                    )
                    .clicked()
                {
                    session.request_duplicate = true;
                }
                if session.active() && ui.button("Cancel").clicked() {
                    session.cancel();
                }
            });
            ui.horizontal(|ui| {
                if ui
                    .add_enabled(movable_roots >= 2, egui::Button::new("Group (Ctrl+G)"))
                    .on_hover_text(
                        "Group selected objects so they move, duplicate and delete together",
                    )
                    .clicked()
                {
                    edits.write(EditRequest::GroupSelected);
                }
                if ui
                    .add_enabled(any_group, egui::Button::new("Ungroup"))
                    .on_hover_text("Ungroup selected group (Ctrl+Shift+G)")
                    .clicked()
                {
                    edits.write(EditRequest::UngroupSelected);
                }
            });

            // After-placement offset & mode editing on selected object.
            if let Some((entity, obj_id, cur_xf, Some(before_pl), true)) = primary {
                ui.separator();
                ui.strong("Placed object offsets");
                let mut next = before_pl;
                let mut dragging = false;
                ui.horizontal_wrapped(|ui| {
                    for mode in PlacementMode::ALL {
                        ui.selectable_value(&mut next.mode, mode, mode.label());
                    }
                });
                if next.mode == PlacementMode::Surface {
                    ui.checkbox(&mut next.keep_world_up, "Keep world up");
                }
                ui.horizontal(|ui| {
                    ui.label("Offset");
                    let r = ui.add(
                        egui::DragValue::new(&mut next.surface_offset)
                            .range(-5.0..=5.0)
                            .speed(0.01)
                            .max_decimals(3)
                            .suffix(" m"),
                    );
                    dragging |= r.dragged() || r.has_focus();
                });
                ui.horizontal(|ui| {
                    ui.label("Rotate");
                    let r = ui.add(
                        egui::DragValue::new(&mut next.rotation_deg)
                            .range(-360.0..=360.0)
                            .speed(1.0)
                            .max_decimals(1)
                            .suffix("°"),
                    );
                    dragging |= r.dragged() || r.has_focus();
                    if ui.small_button(format!("-{rot_step:.0}°")).clicked() {
                        next.rotation_deg = (next.rotation_deg - rot_step).rem_euclid(360.0);
                    }
                    if ui.small_button(format!("+{rot_step:.0}°")).clicked() {
                        next.rotation_deg = (next.rotation_deg + rot_step).rem_euclid(360.0);
                    }
                });
                post_edit = Some((entity, obj_id, cur_xf, before_pl, next, dragging));
            }
        });

    if let Some(frame) = frame {
        glass.push_logical(
            frame.response.rect,
            f32::from(crate::workspace::chrome::PANEL_RADIUS),
            GlassKind::Sheet,
            egui_ctx.pixels_per_point(),
        );
    }
    settings.open = open;

    if let Some((entity, obj_id, cur_xf, before_pl, next_pl, dragging)) = post_edit {
        if next_pl != before_pl {
            let next_xf = next_pl.aligned_transform(cur_xf.scale);
            commands.entity(entity).insert((next_xf, next_pl));
        }
        if dragging {
            if open_edit.active.is_none() {
                open_edit.active = Some((obj_id, cur_xf, before_pl));
            }
        } else if let Some((active_id, start_xf, start_pl)) = open_edit.active.take() {
            if active_id == obj_id && next_pl != start_pl {
                let next_xf = next_pl.aligned_transform(cur_xf.scale);
                history.record(Transaction::new(
                    "Adjust placement",
                    vec![
                        Change::Transform {
                            id: obj_id,
                            before: start_xf,
                            after: next_xf,
                        },
                        Change::Placement {
                            id: obj_id,
                            before: Some(start_pl),
                            after: Some(next_pl),
                        },
                    ],
                ));
            }
        } else if next_pl != before_pl {
            let next_xf = next_pl.aligned_transform(cur_xf.scale);
            history.record(Transaction::new(
                "Adjust placement",
                vec![
                    Change::Transform {
                        id: obj_id,
                        before: cur_xf,
                        after: next_xf,
                    },
                    Change::Placement {
                        id: obj_id,
                        before: Some(before_pl),
                        after: Some(next_pl),
                    },
                ],
            ));
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history::{HistoryPlugin, HistoryRequest};

    fn test_app() -> App {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, TransformPlugin))
            .init_resource::<Assets<Mesh>>()
            .init_resource::<Assets<StandardMaterial>>()
            .init_resource::<ObjectIds>()
            .init_resource::<SelectionCounter>()
            .init_resource::<GizmoInteraction>()
            .init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<ButtonInput<MouseButton>>()
            .init_resource::<bevy_egui::input::EguiWantsInput>()
            .add_plugins(HistoryPlugin);
        app.update();
        app
    }

    #[test]
    fn wall_alignment_orientation_and_offset() {
        // Wall-mounted sconce/frame: local bounds [-0.4, 0.4] × [-0.3, 0.3] × [-0.05, 0.05].
        let bmin = Vec3::new(-0.4, -0.3, -0.05);
        let bmax = Vec3::new(0.4, 0.3, 0.05);

        // Straight wall facing +Z at z = 0.10, with 0.02 m surface offset.
        let (xform, n) = compute_placement(
            PlacementMode::Wall,
            Vec3::new(2.0, 1.5, 0.10),
            Vec3::Z,
            0.02,
            0.0,
            false,
            bmin,
            bmax,
        );
        assert!((n - Vec3::Z).length() < 1e-5);
        // Upright (+Y == world +Y) and front (+Z == wall normal +Z).
        assert!((xform.rotation * Vec3::Y - Vec3::Y).length() < 1e-5);
        assert!((xform.rotation * Vec3::Z - Vec3::Z).length() < 1e-5);
        // Back face sits at z = 0.10 + 0.02 = 0.12 => center at z = 0.17.
        assert!((xform.translation - Vec3::new(2.0, 1.5, 0.17)).length() < 1e-5);

        // Angled wall facing normalize(1, 0, 1) with 90° rotation around wall normal.
        let wall_n = Vec3::new(1.0, 0.2, 1.0); // Slight Y tilt ignored in Wall mode (stays upright!)
        let expected_n = Vec3::new(1.0, 0.0, 1.0).normalize();
        let (rot_xform, eff_n) = compute_placement(
            PlacementMode::Wall,
            Vec3::new(1.0, 1.5, 1.0),
            wall_n,
            0.05,
            90.0,
            false,
            bmin,
            bmax,
        );
        assert!((eff_n - expected_n).length() < 1e-5);
        // Front (+Z) still faces straight out along wall normal after 90° spin around normal.
        assert!((rot_xform.rotation * Vec3::Z - expected_n).length() < 1e-5);
        // Back face distance along eff_n from anchor equals exact surface_offset (0.05 m).
        let (wmin, _) = world_aabb(rot_xform, bmin, bmax);
        let back_dist = box_corners(bmin, bmax)
            .iter()
            .map(|&c| (rot_xform.transform_point(c) - Vec3::new(1.0, 1.5, 1.0)).dot(eff_n))
            .fold(f32::INFINITY, f32::min);
        assert!(
            (back_dist - 0.05).abs() < 1e-4,
            "back_dist={back_dist}, wmin={wmin:?}"
        );
    }

    #[test]
    fn ceiling_placement_and_surface_world_up() {
        // Hanging pendant with local Y in [0.0, 0.6].
        let bmin = Vec3::new(-0.2, 0.0, -0.2);
        let bmax = Vec3::new(0.2, 0.6, 0.2);
        let (xform, n) = compute_placement(
            PlacementMode::Ceiling,
            Vec3::new(1.0, 3.0, 2.0),
            Vec3::NEG_Y,
            0.10,
            45.0,
            false,
            bmin,
            bmax,
        );
        assert!((n - Vec3::NEG_Y).length() < 1e-5);
        // Upright (+Y stays +Y), top of pendant sits at 3.0 - 0.10 = 2.90 => origin at 2.30.
        assert!((xform.rotation * Vec3::Y - Vec3::Y).length() < 1e-5);
        assert!((xform.translation - Vec3::new(1.0, 2.30, 2.0)).length() < 1e-5);

        // Surface mode on a 45° slope: aligned vs keep_world_up.
        let slope_n = Vec3::new(0.0, 1.0, 1.0).normalize();
        let (aligned, _) = compute_placement(
            PlacementMode::Surface,
            Vec3::ZERO,
            slope_n,
            0.0,
            0.0,
            false,
            bmin,
            bmax,
        );
        assert!((aligned.rotation * Vec3::Y - slope_n).length() < 1e-5);

        let (upright, _) = compute_placement(
            PlacementMode::Surface,
            Vec3::ZERO,
            slope_n,
            0.0,
            0.0,
            true,
            bmin,
            bmax,
        );
        assert!((upright.rotation * Vec3::Y - Vec3::Y).length() < 1e-5);
    }

    #[test]
    fn collision_preview_flags_overlap_without_blocking() {
        let bmin = Vec3::new(-0.5, 0.0, -0.5);
        let bmax = Vec3::new(0.5, 1.0, 0.5);
        let wall_obstacle = (Vec3::new(-5.0, 0.0, -0.2), Vec3::new(5.0, 3.0, 0.0));
        let floor_obstacle = (Vec3::new(-5.0, -0.2, -5.0), Vec3::new(5.0, 0.0, 5.0));

        // Flush on floor AND flush against wall z=0 -> NOT colliding.
        let (flush_xf, _) = compute_placement(
            PlacementMode::Floor,
            Vec3::new(0.0, 0.0, 0.5),
            Vec3::Y,
            0.0,
            0.0,
            false,
            bmin,
            bmax,
        );
        let flush_box = world_aabb(flush_xf, bmin, bmax);
        assert!(!check_collision(flush_box, [wall_obstacle, floor_obstacle]));

        // Pushed 0.1 m into the wall -> colliding flag is true, yet transform is still produced!
        let (overlap_xf, _) = compute_placement(
            PlacementMode::Floor,
            Vec3::new(0.0, 0.0, 0.4),
            Vec3::Y,
            0.0,
            0.0,
            false,
            bmin,
            bmax,
        );
        let overlap_box = world_aabb(overlap_xf, bmin, bmax);
        assert!(check_collision(
            overlap_box,
            [wall_obstacle, floor_obstacle]
        ));
    }

    #[test]
    fn group_move_and_undo_preserve_members() {
        let mut app = test_app();
        let id1 = app.world_mut().resource_mut::<ObjectIds>().next();
        let id2 = app.world_mut().resource_mut::<ObjectIds>().next();
        let s1 = app.world_mut().resource_mut::<SelectionCounter>().next();
        let s2 = app.world_mut().resource_mut::<SelectionCounter>().next();
        let e1 = app
            .world_mut()
            .spawn((
                id1,
                Name::new("Chair A"),
                Transform::from_xyz(1.0, 0.0, 0.0),
                GlobalTransform::from_xyz(1.0, 0.0, 0.0),
                Visibility::Inherited,
                s1,
            ))
            .id();
        let e2 = app
            .world_mut()
            .spawn((
                id2,
                Name::new("Chair B"),
                Transform::from_xyz(3.0, 0.0, 0.0),
                GlobalTransform::from_xyz(3.0, 0.0, 0.0),
                Visibility::Inherited,
                s2,
            ))
            .id();
        app.update();

        // 1. Group selected objects.
        app.world_mut().write_message(EditRequest::GroupSelected);
        app.update();

        let (group_ent, group_id, group_xf) = {
            let mut q = app
                .world_mut()
                .query_filtered::<(Entity, &ObjectId, &Transform), With<Group>>();
            let (e, id, xf) = q.single(app.world()).expect("group should exist");
            (e, *id, *xf)
        };
        assert!((group_xf.translation - Vec3::new(2.0, 0.0, 0.0)).length() < 1e-5);
        assert_eq!(app.world().get::<ChildOf>(e1).unwrap().parent(), group_ent);
        assert_eq!(app.world().get::<ChildOf>(e2).unwrap().parent(), group_ent);
        // Local transforms keep exact world positions (1,0,0) and (3,0,0).
        assert!(
            (app.world().get::<Transform>(e1).unwrap().translation - Vec3::new(-1.0, 0.0, 0.0))
                .length()
                < 1e-5
        );
        assert!(
            (app.world().get::<Transform>(e2).unwrap().translation - Vec3::new(1.0, 0.0, 0.0))
                .length()
                < 1e-5
        );

        // 2. Move the group by (+5, 0, 0) -> both children follow together!
        let moved_xf = Transform::from_xyz(7.0, 0.0, 0.0);
        *app.world_mut().get_mut::<Transform>(group_ent).unwrap() = moved_xf;
        app.world_mut()
            .resource_mut::<History>()
            .record(Transaction::new(
                "Move group",
                vec![Change::Transform {
                    id: group_id,
                    before: group_xf,
                    after: moved_xf,
                }],
            ));
        app.update();
        assert!(
            (app.world()
                .get::<GlobalTransform>(e1)
                .unwrap()
                .translation()
                - Vec3::new(6.0, 0.0, 0.0))
            .length()
                < 1e-4
        );
        assert!(
            (app.world()
                .get::<GlobalTransform>(e2)
                .unwrap()
                .translation()
                - Vec3::new(8.0, 0.0, 0.0))
            .length()
                < 1e-4
        );

        // 3. Undo move -> group and both children return to (1,0,0) & (3,0,0).
        app.world_mut().write_message(HistoryRequest::Undo);
        app.update();
        assert!(
            (app.world()
                .get::<GlobalTransform>(e1)
                .unwrap()
                .translation()
                - Vec3::new(1.0, 0.0, 0.0))
            .length()
                < 1e-4
        );
        assert!(
            (app.world()
                .get::<GlobalTransform>(e2)
                .unwrap()
                .translation()
                - Vec3::new(3.0, 0.0, 0.0))
            .length()
                < 1e-4
        );

        // 4. Undo group -> group despawns, members stay alive unparented at original world positions!
        app.world_mut().write_message(HistoryRequest::Undo);
        app.update();
        let mut gq = app.world_mut().query_filtered::<Entity, With<Group>>();
        assert_eq!(gq.iter(app.world()).count(), 0);
        assert!(app.world().get::<ChildOf>(e1).is_none());
        assert!(app.world().get::<ChildOf>(e2).is_none());
        assert!(
            (app.world().get::<Transform>(e1).unwrap().translation - Vec3::new(1.0, 0.0, 0.0))
                .length()
                < 1e-5
        );
        assert!(
            (app.world().get::<Transform>(e2).unwrap().translation - Vec3::new(3.0, 0.0, 0.0))
                .length()
                < 1e-5
        );
    }

    #[test]
    fn duplicate_keeps_placement_mode_and_offsets() {
        let mut app = test_app();
        let id = app.world_mut().resource_mut::<ObjectIds>().next();
        let sel = app.world_mut().resource_mut::<SelectionCounter>().next();
        let placement = Placement {
            mode: PlacementMode::Wall,
            surface_offset: 0.04,
            rotation_deg: 90.0,
            keep_world_up: true,
            anchor: Vec3::new(2.0, 1.5, 0.1),
            normal: Vec3::Z,
            bounds_min: Vec3::new(-0.3, -0.3, -0.05),
            bounds_max: Vec3::new(0.3, 0.3, 0.05),
        };
        let orig = app
            .world_mut()
            .spawn((
                id,
                Name::new("Sconce"),
                placement.aligned_transform(Vec3::ONE),
                placement,
                Visibility::Inherited,
                sel,
            ))
            .id();
        app.update();

        app.world_mut()
            .write_message(EditRequest::DuplicateSelected);
        app.update();

        let mut q = app.world_mut().query::<(Entity, &Placement)>();
        let copies: Vec<_> = q
            .iter(app.world())
            .filter(|(e, _)| *e != orig)
            .map(|(_, p)| *p)
            .collect();
        assert_eq!(copies.len(), 1);
        assert_eq!(copies[0], placement);
    }
}
