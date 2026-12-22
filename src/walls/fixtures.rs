//! Wall-attached window and door objects (Phase 16).
//!
//! Each [`WallFixture`] is an independent scene object ([`ObjectId`]) storing
//! pure architectural parameters: host wall ID, along-wall position, size,
//! sill, depth, alignment, hinge side and swing angle, or custom opening
//! metadata for an imported library asset. Its wall opening cut and generated
//! frame, leaf and glass meshes are derived non-destructively whenever the
//! fixture or its host wall changes; [`Wall`] data is never mutated.

use std::collections::{HashMap, HashSet};

use bevy::camera::visibility::VisibilitySystems;
use bevy::prelude::*;
use bevy_egui::{EguiContexts, EguiPrimaryContextPass, egui};

use super::geometry::MeshData;
use super::openings::{self, Cut, Frame, Opening, OpeningFrame};
use super::{Face, Wall, build_mesh};
use crate::history::{Change, History, ObjectSnapshot, Transaction};
use crate::scene::{ObjectId, ObjectIds};
use crate::selection::{SelectRequest, Selected};

#[derive(Resource, Default)]
pub(crate) struct FixtureAssets {
    pub frame: Handle<StandardMaterial>,
    pub glass: Handle<StandardMaterial>,
}

fn create_assets(mut commands: Commands, mut materials: ResMut<Assets<StandardMaterial>>) {
    commands.insert_resource(FixtureAssets {
        frame: materials.add(StandardMaterial {
            base_color: Color::srgb(0.42, 0.31, 0.22),
            perceptual_roughness: 0.72,
            reflectance: 0.35,
            ..default()
        }),
        glass: materials.add(StandardMaterial {
            base_color: Color::srgba(0.68, 0.84, 0.94, 0.34),
            alpha_mode: AlphaMode::Blend,
            perceptual_roughness: 0.08,
            reflectance: 0.9,
            double_sided: true,
            cull_mode: None,
            ..default()
        }),
    });
}

pub struct WallFixturesPlugin;

impl Plugin for WallFixturesPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<FixtureEdit>()
            .add_systems(Startup, create_assets)
            .add_systems(
                PostUpdate,
                sync_fixtures
                    .after(super::rebuild_walls)
                    .before(VisibilitySystems::CalculateBounds),
            )
            .add_systems(
                EguiPrimaryContextPass,
                panel.after(crate::workspace::WorkspacePass),
            );
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FixtureKind {
    #[default]
    Window,
    Door,
}

impl FixtureKind {
    pub const ALL: [Self; 2] = [Self::Window, Self::Door];

    pub fn label(self) -> &'static str {
        match self {
            Self::Window => "Window",
            Self::Door => "Door",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum HingeSide {
    #[default]
    Left,
    Right,
}

impl HingeSide {
    pub const ALL: [Self; 2] = [Self::Left, Self::Right];

    pub fn label(self) -> &'static str {
        match self {
            Self::Left => "Left",
            Self::Right => "Right",
        }
    }
}

/// Custom wall-opening metadata stored on a library asset entry. When the
/// asset is attached to a wall, the wall opening is cut from these dimensions,
/// never from the imported mesh bounds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OpeningMeta {
    pub kind: FixtureKind,
    pub width: f32,
    pub height: f32,
    /// Bottom above the host wall's base, in metres (0.0 for doors).
    pub sill: f32,
    /// Opening/frame depth in metres; 0.0 matches the host wall's thickness.
    pub depth: f32,
    /// Local anchor offset (along, up, outward) in metres from opening centre.
    pub anchor: Vec3,
}

impl Default for OpeningMeta {
    fn default() -> Self {
        Self {
            kind: FixtureKind::Window,
            width: 1.0,
            height: 1.4,
            sill: 0.9,
            depth: 0.0,
            anchor: Vec3::ZERO,
        }
    }
}

impl OpeningMeta {
    pub fn encode(&self) -> String {
        let kind = match self.kind {
            FixtureKind::Window => "window",
            FixtureKind::Door => "door",
        };
        format!(
            "{kind},{},{},{},{},{},{},{}",
            self.width,
            self.height,
            self.sill,
            self.depth,
            self.anchor.x,
            self.anchor.y,
            self.anchor.z,
        )
    }

    pub fn decode(text: &str) -> Option<Self> {
        if text.is_empty() {
            return None;
        }
        let mut p = text.split(',');
        let kind = match p.next()? {
            "window" => FixtureKind::Window,
            "door" => FixtureKind::Door,
            _ => return None,
        };
        let mut num = || p.next()?.parse::<f32>().ok().filter(|v| v.is_finite());
        let width = num()?;
        let height = num()?;
        let sill = num()?;
        let depth = num()?;
        let ax = num()?;
        let ay = num()?;
        let az = num()?;
        if width <= 0.0 || height <= 0.0 || sill < 0.0 || depth < 0.0 {
            return None;
        }
        Some(Self {
            kind,
            width,
            height,
            sill,
            depth,
            anchor: Vec3::new(ax, ay, az),
        })
    }
}

/// Wall-attached window or door object. Pure data; meshes and wall cuts are
/// regenerated non-destructively from it.
#[derive(Component, Clone, Debug, PartialEq)]
pub struct WallFixture {
    pub host: ObjectId,
    pub level: u64,
    pub kind: FixtureKind,
    /// Distance along the host wall's centre line from its start, in metres.
    pub at: f32,
    pub width: f32,
    pub height: f32,
    /// Bottom above the host wall's base, in metres.
    pub sill: f32,
    /// Frame depth in metres; 0.0 matches host wall thickness.
    pub depth: f32,
    /// Alignment offset along the front outward normal, in metres (0 = centred).
    pub align: f32,
    /// Front face of the host wall (defines outward normal and hinge left/right).
    pub front: Face,
    /// Procedural frame bar width in metres.
    pub frame_width: f32,
    /// Hinge side for doors (and casement windows).
    pub hinge: HingeSide,
    /// Swing angle in degrees (-135..=135; positive swings outward toward front).
    pub swing: f32,
    /// True when the geometry comes from an imported library asset's child nodes
    /// instead of procedural frame/leaf/glass meshes.
    pub imported: bool,
    /// Local anchor offset (along, up, outward) applied when seating imported
    /// asset children in the opening.
    pub anchor: Vec3,
}

impl WallFixture {
    pub fn window(host: ObjectId, level: u64, at: f32) -> Self {
        Self {
            host,
            level,
            kind: FixtureKind::Window,
            at,
            width: 1.2,
            height: 1.4,
            sill: 0.9,
            depth: 0.0,
            align: 0.0,
            front: Face::Left,
            frame_width: 0.06,
            hinge: HingeSide::Left,
            swing: 0.0,
            imported: false,
            anchor: Vec3::ZERO,
        }
    }

    pub fn door(host: ObjectId, level: u64, at: f32) -> Self {
        Self {
            host,
            level,
            kind: FixtureKind::Door,
            at,
            width: 0.95,
            height: 2.1,
            sill: 0.0,
            depth: 0.0,
            align: 0.0,
            front: Face::Left,
            frame_width: 0.06,
            hinge: HingeSide::Left,
            swing: 35.0,
            imported: false,
            anchor: Vec3::ZERO,
        }
    }

    pub fn from_meta(host: ObjectId, level: u64, at: f32, front: Face, meta: OpeningMeta) -> Self {
        Self {
            host,
            level,
            kind: meta.kind,
            at,
            width: meta.width.max(0.1),
            height: meta.height.max(0.1),
            sill: meta.sill.max(0.0),
            depth: meta.depth.max(0.0),
            align: 0.0,
            front,
            frame_width: 0.06,
            hinge: HingeSide::Left,
            swing: 0.0,
            imported: true,
            anchor: meta.anchor,
        }
    }

    /// Wall opening cut derived purely from this fixture's architectural data
    /// (or custom opening metadata for imported assets), never from mesh bounds.
    pub fn as_opening(&self) -> Opening {
        Opening {
            enabled: true,
            at: self.at,
            width: self.width.max(0.1),
            sill: self.sill.max(0.0),
            height: self.height.max(0.1),
            head: openings::Head::Flat,
            front: self.front,
            count: 1,
            ..default()
        }
    }

    fn effective_depth(&self, wall_thickness: f32) -> f32 {
        if self.depth > 0.01 {
            self.depth
        } else {
            wall_thickness.max(0.04)
        }
    }

    fn clamped_frame(&self) -> f32 {
        let max_fw = (self.width.max(0.1) * 0.4).min(self.height.max(0.1) * 0.4);
        self.frame_width.clamp(0.02, max_fw.max(0.02))
    }

    /// Local transform of the swinging leaf/sash around its hinge pivot.
    /// Positive `swing` rotates the free edge outward (`+Z` toward `front`).
    pub fn pivot_transform(&self, wall_thickness: f32) -> Transform {
        let w = self.width.max(0.1);
        let h = self.height.max(0.1);
        let d = self.effective_depth(wall_thickness);
        let fw = self.clamped_frame();
        let leaf_t = (d * 0.26).clamp(0.03, 0.06);
        let x = match self.hinge {
            HingeSide::Left => -w * 0.5 + fw,
            HingeSide::Right => w * 0.5 - fw,
        };
        let y = match self.kind {
            FixtureKind::Door => -h * 0.5,
            FixtureKind::Window => -h * 0.5 + fw,
        };
        let z = if self.swing >= 0.0 {
            leaf_t * 0.5
        } else {
            -leaf_t * 0.5
        };
        let angle = self.swing.clamp(-135.0, 135.0).to_radians();
        // Quat::from_rotation_y(yaw) maps (+X) -> (cos, 0, -sin) and (-X) -> (-cos, 0, +sin).
        let yaw = match self.hinge {
            HingeSide::Left => -angle,
            HingeSide::Right => angle,
        };
        Transform {
            translation: Vec3::new(x, y, z),
            rotation: Quat::from_rotation_y(yaw),
            scale: Vec3::ONE,
        }
    }
}

/// Generated procedural child meshes (leaf/sash and glass) owned by a
/// [`WallFixture`]. Have no [`ObjectId`] so they stay out of scene history.
#[derive(Component)]
pub(crate) struct FixtureParts {
    leaf: Entity,
    glass: Option<Entity>,
}

#[derive(Component)]
struct FixturePartMesh;

/// Appends an axis-aligned closed box `[min, max]` with outward normals and
/// metre-scale UVs to `mesh`.
fn push_box(mesh: &mut MeshData, min: Vec3, max: Vec3) {
    if max.x <= min.x + 1e-5 || max.y <= min.y + 1e-5 || max.z <= min.z + 1e-5 {
        return;
    }
    let c = [
        Vec3::new(min.x, min.y, min.z),
        Vec3::new(max.x, min.y, min.z),
        Vec3::new(max.x, max.y, min.z),
        Vec3::new(min.x, max.y, min.z),
        Vec3::new(min.x, min.y, max.z),
        Vec3::new(max.x, min.y, max.z),
        Vec3::new(max.x, max.y, max.z),
        Vec3::new(min.x, max.y, max.z),
    ];
    let faces = [
        ([4, 5, 6, 7], Vec3::Z, true),
        ([1, 0, 3, 2], Vec3::NEG_Z, true),
        ([5, 1, 2, 6], Vec3::X, false),
        ([0, 4, 7, 3], Vec3::NEG_X, false),
        ([3, 7, 6, 2], Vec3::Y, false),
        ([0, 1, 5, 4], Vec3::NEG_Y, false),
    ];
    for (q, n, _) in faces {
        let uv = |p: Vec3| crate::uv::project(p, n);
        mesh.triangle([c[q[0]], c[q[1]], c[q[2]]], n, uv);
        mesh.triangle([c[q[0]], c[q[2]], c[q[3]]], n, uv);
    }
}

/// Outer frame of a procedural window (4 bars) or door (jambs + head).
pub fn frame_mesh(fixture: &WallFixture, wall_thickness: f32) -> MeshData {
    let mut mesh = MeshData::default();
    let w = fixture.width.max(0.1);
    let h = fixture.height.max(0.1);
    let d = fixture.effective_depth(wall_thickness);
    let fw = fixture.clamped_frame();
    let (hw, hh, hd) = (w * 0.5, h * 0.5, d * 0.5);
    let inset = 0.0005;
    // Left and right jambs.
    push_box(
        &mut mesh,
        Vec3::new(-hw, -hh, -hd),
        Vec3::new(-hw + fw, hh, hd),
    );
    push_box(
        &mut mesh,
        Vec3::new(hw - fw, -hh, -hd),
        Vec3::new(hw, hh, hd),
    );
    // Head bar (micro-inset joinery reveal avoids coplanar non-manifold seams).
    push_box(
        &mut mesh,
        Vec3::new(-hw + fw + inset, hh - fw, -hd + inset),
        Vec3::new(hw - fw - inset, hh, hd - inset),
    );
    // Sill bar on windows.
    if fixture.kind == FixtureKind::Window {
        push_box(
            &mut mesh,
            Vec3::new(-hw + fw + inset, -hh, -hd + inset),
            Vec3::new(hw - fw - inset, -hh + fw, hd - inset),
        );
    }
    mesh
}

/// Swinging door leaf or window sash in hinge-pivot local space.
pub fn leaf_mesh(fixture: &WallFixture, wall_thickness: f32) -> MeshData {
    let mut mesh = MeshData::default();
    let w = fixture.width.max(0.1);
    let h = fixture.height.max(0.1);
    let d = fixture.effective_depth(wall_thickness);
    let fw = fixture.clamped_frame();
    let inner_w = (w - 2.0 * fw).max(0.04);
    let inner_h = match fixture.kind {
        FixtureKind::Door => (h - fw).max(0.04),
        FixtureKind::Window => (h - 2.0 * fw).max(0.04),
    };
    let leaf_t = (d * 0.26).clamp(0.03, 0.06);
    let inset = 0.0005;
    let (x0, x1) = match fixture.hinge {
        HingeSide::Left => (0.0, inner_w),
        HingeSide::Right => (-inner_w, 0.0),
    };
    let (z0, z1) = if fixture.swing >= 0.0 {
        (-leaf_t, 0.0)
    } else {
        (0.0, leaf_t)
    };
    match fixture.kind {
        FixtureKind::Door => {
            // Solid door leaf with an upper glass lite when tall enough.
            let stile = (fw * 1.4).min(inner_w * 0.25);
            let lite_lo = inner_h * 0.56;
            let lite_hi = inner_h - stile;
            if inner_w > stile * 2.5 && lite_hi > lite_lo + 0.15 {
                // Lower solid panel.
                push_box(
                    &mut mesh,
                    Vec3::new(x0, 0.0, z0),
                    Vec3::new(x1, lite_lo, z1),
                );
                // Left and right stiles beside the lite.
                push_box(
                    &mut mesh,
                    Vec3::new(x0, lite_lo + inset, z0 + inset),
                    Vec3::new(x0 + stile, lite_hi - inset, z1 - inset),
                );
                push_box(
                    &mut mesh,
                    Vec3::new(x1 - stile, lite_lo + inset, z0 + inset),
                    Vec3::new(x1, lite_hi - inset, z1 - inset),
                );
                // Top rail.
                push_box(
                    &mut mesh,
                    Vec3::new(x0, lite_hi, z0),
                    Vec3::new(x1, inner_h, z1),
                );
            } else {
                push_box(
                    &mut mesh,
                    Vec3::new(x0, 0.0, z0),
                    Vec3::new(x1, inner_h, z1),
                );
            }
        }
        FixtureKind::Window => {
            // Perimeter sash frame + centre mullion when wide.
            let sash = (fw * 0.7).clamp(0.02, (inner_w * 0.25).min(inner_h * 0.25));
            push_box(
                &mut mesh,
                Vec3::new(x0, 0.0, z0),
                Vec3::new(x0 + sash, inner_h, z1),
            );
            push_box(
                &mut mesh,
                Vec3::new(x1 - sash, 0.0, z0),
                Vec3::new(x1, inner_h, z1),
            );
            push_box(
                &mut mesh,
                Vec3::new(x0 + sash + inset, 0.0, z0 + inset),
                Vec3::new(x1 - sash - inset, sash, z1 - inset),
            );
            push_box(
                &mut mesh,
                Vec3::new(x0 + sash + inset, inner_h - sash, z0 + inset),
                Vec3::new(x1 - sash - inset, inner_h, z1 - inset),
            );
            if inner_w > 0.9 {
                let mid = (x0 + x1) * 0.5;
                let half_m = sash * 0.45;
                push_box(
                    &mut mesh,
                    Vec3::new(mid - half_m, sash + inset, z0 + 2.0 * inset),
                    Vec3::new(mid + half_m, inner_h - sash - inset, z1 - 2.0 * inset),
                );
            }
        }
    }
    mesh
}

/// Glazing pane in hinge-pivot local space (moves with the leaf/sash).
pub fn glass_mesh(fixture: &WallFixture, wall_thickness: f32) -> MeshData {
    let mut mesh = MeshData::default();
    let w = fixture.width.max(0.1);
    let h = fixture.height.max(0.1);
    let d = fixture.effective_depth(wall_thickness);
    let fw = fixture.clamped_frame();
    let inner_w = (w - 2.0 * fw).max(0.04);
    let inner_h = match fixture.kind {
        FixtureKind::Door => (h - fw).max(0.04),
        FixtureKind::Window => (h - 2.0 * fw).max(0.04),
    };
    let leaf_t = (d * 0.26).clamp(0.03, 0.06);
    let glass_t = 0.012;
    let z_mid = if fixture.swing >= 0.0 {
        -leaf_t * 0.5
    } else {
        leaf_t * 0.5
    };
    let (z0, z1) = (z_mid - glass_t * 0.5, z_mid + glass_t * 0.5);
    let (x0, x1) = match fixture.hinge {
        HingeSide::Left => (0.0, inner_w),
        HingeSide::Right => (-inner_w, 0.0),
    };
    match fixture.kind {
        FixtureKind::Window => {
            let sash = (fw * 0.7).clamp(0.02, (inner_w * 0.25).min(inner_h * 0.25));
            push_box(
                &mut mesh,
                Vec3::new(x0 + sash, sash, z0),
                Vec3::new(x1 - sash, inner_h - sash, z1),
            );
        }
        FixtureKind::Door => {
            let stile = (fw * 1.4).min(inner_w * 0.25);
            let lite_lo = inner_h * 0.56;
            let lite_hi = inner_h - stile;
            if inner_w > stile * 2.5 && lite_hi > lite_lo + 0.15 {
                push_box(
                    &mut mesh,
                    Vec3::new(x0 + stile, lite_lo, z0),
                    Vec3::new(x1 - stile, lite_hi, z1),
                );
            }
        }
    }
    mesh
}

/// World transform of `fixture` seated in `cut` on `frame`.
fn placement(frame: &Frame, cut: &Cut, fixture: &WallFixture) -> Option<Transform> {
    let front = frame.point(fixture.front, fixture.at)?;
    let back = frame.point(openings::opposite(fixture.front), fixture.at)?;
    let centre = front.midpoint(back);
    let out = (front - back).normalize_or_zero();
    if out == Vec2::ZERO {
        return None;
    }
    let z_axis = Vec3::new(out.x, 0.0, out.y);
    let y_axis = Vec3::Y;
    let x_axis = y_axis.cross(z_axis).normalize_or(Vec3::X);
    let rotation = Quat::from_mat3(&Mat3::from_cols(x_axis, y_axis, z_axis));
    let centre_y = cut.bottom + fixture.height.max(0.1) * 0.5;
    let base = Vec3::new(centre.x, centre_y, centre.y) + z_axis * fixture.align;
    let translation = if fixture.imported {
        base + rotation * fixture.anchor
    } else {
        base
    };
    Some(Transform {
        translation,
        rotation,
        scale: Vec3::ONE,
    })
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub(crate) fn sync_fixtures(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    assets: Res<FixtureAssets>,
    walls: Query<(&ObjectId, &Wall, Ref<OpeningFrame>)>,
    mut removed_walls: RemovedComponents<Wall>,
    mut fixtures: Query<(
        Entity,
        &ObjectId,
        Ref<WallFixture>,
        &mut Transform,
        Option<&FixtureParts>,
    )>,
) {
    let wall_removed = removed_walls.read().count() > 0;
    let mut dirty_hosts = HashSet::new();
    let mut host_map: HashMap<ObjectId, (&Wall, &OpeningFrame)> = HashMap::new();
    for (id, wall, frame) in &walls {
        if frame.is_changed() {
            dirty_hosts.insert(*id);
        }
        host_map.insert(*id, (wall, frame.into_inner()));
    }
    for (entity, id, fixture, mut transform, parts) in &mut fixtures {
        let needs_sync =
            fixture.is_changed() || wall_removed || dirty_hosts.contains(&fixture.host);
        if !needs_sync {
            continue;
        }
        let fitted = host_map.get(&fixture.host).and_then(|(wall, frame)| {
            let cut = frame.fixture_cut(*id)?;
            let xform = placement(&frame.frame, cut, &fixture)?;
            Some((*wall, xform))
        });
        let Some((wall, xform)) = fitted else {
            // Host wall missing or too short: keep fixture data non-destructively,
            // remove generated meshes until the host can accommodate it again.
            if !fixture.imported {
                commands
                    .entity(entity)
                    .remove::<(Mesh3d, MeshMaterial3d<StandardMaterial>, FixtureParts)>();
                if let Some(parts) = parts {
                    commands.entity(parts.leaf).try_despawn();
                    if let Some(glass) = parts.glass {
                        commands.entity(glass).try_despawn();
                    }
                }
            }
            continue;
        };
        transform.set_if_neq(xform);
        commands
            .entity(entity)
            .remove::<bevy::camera::primitives::Aabb>();
        if fixture.imported {
            continue;
        }
        let frame_handle = meshes.add(build_mesh(frame_mesh(&fixture, wall.thickness)));
        let leaf_handle = meshes.add(build_mesh(leaf_mesh(&fixture, wall.thickness)));
        let glass_data = glass_mesh(&fixture, wall.thickness);
        let pivot = fixture.pivot_transform(wall.thickness);
        commands
            .entity(entity)
            .insert((Mesh3d(frame_handle), MeshMaterial3d(assets.frame.clone())));
        let leaf = if let Some(existing) = parts {
            commands
                .entity(existing.leaf)
                .try_insert((Mesh3d(leaf_handle), pivot));
            existing.leaf
        } else {
            commands
                .spawn((
                    Name::new("Leaf"),
                    FixturePartMesh,
                    Mesh3d(leaf_handle),
                    MeshMaterial3d(assets.frame.clone()),
                    pivot,
                    Visibility::Inherited,
                    ChildOf(entity),
                ))
                .id()
        };
        let glass = match (glass_data.positions.is_empty(), parts.and_then(|p| p.glass)) {
            (true, Some(old)) => {
                commands.entity(old).try_despawn();
                None
            }
            (true, None) => None,
            (false, Some(old)) => {
                let handle = meshes.add(build_mesh(glass_data));
                commands.entity(old).try_insert((Mesh3d(handle), pivot));
                Some(old)
            }
            (false, None) => {
                let handle = meshes.add(build_mesh(glass_data));
                Some(
                    commands
                        .spawn((
                            Name::new("Glass"),
                            FixturePartMesh,
                            Mesh3d(handle),
                            MeshMaterial3d(assets.glass.clone()),
                            pivot,
                            Visibility::Inherited,
                            ChildOf(entity),
                        ))
                        .id(),
                )
            }
        };
        commands.entity(entity).insert(FixtureParts { leaf, glass });
    }
}

/// Tracks an in-progress live inspector edit on a [`WallFixture`] so one drag
/// records one undoable [`Change::Fixture`] transaction.
#[derive(Resource, Default)]
struct FixtureEdit {
    open: Option<(ObjectId, WallFixture)>,
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn panel(
    mut ctx: EguiContexts,
    mut edit: ResMut<FixtureEdit>,
    mut commands: Commands,
    mut ids: ResMut<ObjectIds>,
    mut history: ResMut<History>,
    mut select: MessageWriter<SelectRequest>,
    capture: Res<crate::look::Capture>,
    mut glass: ResMut<crate::glass::GlassSurfaces>,
    walls: Query<(&ObjectId, &Wall, &Selected)>,
    mut fixtures: Query<(&ObjectId, &mut WallFixture, Option<&Selected>)>,
) -> Result {
    if capture.hiding() {
        return Ok(());
    }
    let selected_fixture = fixtures
        .iter()
        .filter_map(|(id, f, s)| Some((*id, f.clone(), s?.0)))
        .max_by_key(|(.., order)| *order);
    let selected_wall = if selected_fixture.is_none() {
        let all: Vec<_> = walls.iter().collect();
        (all.len() == 1).then(|| (*all[0].0, *all[0].1))
    } else {
        None
    };

    // Commit any finished live edit when selection changes away.
    if let Some((open_id, _)) = &edit.open
        && selected_fixture.as_ref().map(|(id, ..)| *id) != Some(*open_id)
        && let Some((id, before)) = edit.open.take()
        && let Some((_, current, _)) = fixtures.iter().find(|(k, ..)| **k == id)
        && *current != before
    {
        history.record(Transaction::new(
            "Edit window / door",
            vec![Change::Fixture {
                id,
                before,
                after: current.clone(),
            }],
        ));
    }

    if selected_fixture.is_none() && selected_wall.is_none() {
        return Ok(());
    }
    let egui_ctx = ctx.ctx_mut()?;
    let mut active = false;
    let mut next_value: Option<(ObjectId, WallFixture)> = None;
    let mut spawn_kind: Option<(ObjectId, Wall, FixtureKind)> = None;

    let frame = crate::workspace::chrome::safe_window(egui_ctx, "Windows & doors", 314.0, false)
        .frame(crate::workspace::chrome::glass_window_frame())
        .default_width(284.)
        .resizable(false)
        .show(egui_ctx, |ui| {
            if let Some((wall_id, wall)) = selected_wall {
                ui.label("Attach to selected wall");
                ui.horizontal(|ui| {
                    if ui.button("+ Window").clicked() {
                        spawn_kind = Some((wall_id, wall, FixtureKind::Window));
                    }
                    if ui.button("+ Door").clicked() {
                        spawn_kind = Some((wall_id, wall, FixtureKind::Door));
                    }
                });
            }
            if let Some((id, current, _)) = &selected_fixture {
                let mut draft = current.clone();
                ui.horizontal(|ui| {
                    for kind in FixtureKind::ALL {
                        if ui
                            .selectable_label(draft.kind == kind, kind.label())
                            .clicked()
                            && draft.kind != kind
                        {
                            draft.kind = kind;
                            if kind == FixtureKind::Door {
                                draft.sill = 0.0;
                            }
                        }
                    }
                    if draft.imported {
                        ui.weak("Imported");
                    }
                });
                ui.separator();
                egui::Grid::new("fixture_fields")
                    .num_columns(2)
                    .spacing([6.0, 4.0])
                    .show(ui, |ui| {
                        let mut drag = |ui: &mut egui::Ui,
                                        label: &str,
                                        val: &mut f32,
                                        range: std::ops::RangeInclusive<f32>,
                                        speed: f64,
                                        suffix: &str| {
                            ui.label(label);
                            let r = ui.add(
                                egui::DragValue::new(val)
                                    .range(range)
                                    .speed(speed)
                                    .suffix(suffix)
                                    .max_decimals(3),
                            );
                            active |= r.dragged() || r.has_focus();
                            ui.end_row();
                        };
                        drag(ui, "Along", &mut draft.at, 0.0..=1000.0, 0.02, " m");
                        drag(ui, "Width", &mut draft.width, 0.2..=20.0, 0.02, " m");
                        drag(ui, "Height", &mut draft.height, 0.2..=20.0, 0.02, " m");
                        drag(ui, "Sill", &mut draft.sill, 0.0..=20.0, 0.02, " m");
                        drag(ui, "Depth", &mut draft.depth, 0.0..=2.0, 0.01, " m");
                        drag(ui, "Align", &mut draft.align, -1.0..=1.0, 0.005, " m");
                        if !draft.imported {
                            drag(ui, "Frame", &mut draft.frame_width, 0.02..=0.3, 0.005, " m");
                        }
                        ui.label("Front face");
                        ui.horizontal(|ui| {
                            for f in [Face::Left, Face::Right] {
                                ui.selectable_value(&mut draft.front, f, f.label());
                            }
                        });
                        ui.end_row();
                        if !draft.imported {
                            ui.label("Hinge");
                            ui.horizontal(|ui| {
                                for h in HingeSide::ALL {
                                    ui.selectable_value(&mut draft.hinge, h, h.label());
                                }
                            });
                            ui.end_row();
                            drag(ui, "Swing", &mut draft.swing, -135.0..=135.0, 1.0, "°");
                        } else {
                            drag(ui, "Anchor X", &mut draft.anchor.x, -5.0..=5.0, 0.01, " m");
                            drag(ui, "Anchor Y", &mut draft.anchor.y, -5.0..=5.0, 0.01, " m");
                            drag(ui, "Anchor Z", &mut draft.anchor.z, -5.0..=5.0, 0.01, " m");
                        }
                    });
                if draft != *current {
                    next_value = Some((*id, draft));
                }
            }
        });
    if let Some(frame) = frame {
        glass.push_logical(
            frame.response.rect,
            f32::from(crate::workspace::chrome::PANEL_RADIUS),
            crate::glass::GlassKind::Sheet,
            egui_ctx.pixels_per_point(),
        );
    }

    if let Some((wall_id, wall, kind)) = spawn_kind {
        let id = ids.next();
        let at = (wall.length() * 0.5).max(0.1);
        let fixture = match kind {
            FixtureKind::Window => WallFixture::window(wall_id, wall.level, at),
            FixtureKind::Door => WallFixture::door(wall_id, wall.level, at),
        };
        let name = Name::new(format!("{} {}", kind.label(), id.0));
        let entity = commands
            .spawn((
                id,
                name.clone(),
                Transform::default(),
                Visibility::Inherited,
                fixture.clone(),
            ))
            .id();
        select.write(SelectRequest {
            target: Some(entity),
            toggle: false,
        });
        history.record(Transaction::new(
            format!("Add {}", kind.label()),
            vec![Change::Create(vec![ObjectSnapshot {
                id,
                name: Some(name),
                transform: Transform::default(),
                fixture: Some(fixture),
                ..default()
            }])],
        ));
    }

    if let Some((id, draft)) = next_value {
        if edit.open.is_none()
            && let Some((_, current, _)) = fixtures.iter().find(|(k, ..)| **k == id)
        {
            edit.open = Some((id, current.clone()));
        }
        if let Some((_, mut current, _)) = fixtures.iter_mut().find(|(k, ..)| **k == id) {
            *current = draft;
        }
    }
    if !active
        && let Some((id, before)) = edit.open.take()
        && let Some((_, current, _)) = fixtures.iter().find(|(k, ..)| **k == id)
        && *current != before
    {
        history.record(Transaction::new(
            "Edit window / door",
            vec![Change::Fixture {
                id,
                before,
                after: current.clone(),
            }],
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gizmo::GizmoInteraction;
    use crate::history::{EditRequest, HistoryPlugin, HistoryRequest};
    use crate::selection::SelectionCounter;
    use crate::walls::geometry::tests::assert_manifold;
    use crate::walls::{WallAssets, WallEdit, WallLines, WallRebuilds, rebuild_walls};

    fn test_app() -> App {
        let mut app = App::new();
        app.add_plugins(HistoryPlugin)
            .init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<ButtonInput<MouseButton>>()
            .init_resource::<bevy_egui::input::EguiWantsInput>()
            .init_resource::<GizmoInteraction>()
            .init_resource::<ObjectIds>()
            .init_resource::<SelectionCounter>()
            .init_resource::<WallLines>()
            .init_resource::<WallRebuilds>()
            .init_resource::<WallEdit>()
            .init_resource::<Assets<Mesh>>()
            .init_resource::<Assets<StandardMaterial>>()
            .init_resource::<FixtureAssets>()
            .insert_resource(WallAssets {
                material: default(),
                preview: default(),
                detail: default(),
            })
            .add_systems(PostUpdate, (rebuild_walls, sync_fixtures).chain());
        app
    }

    #[test]
    fn frame_leaf_and_glass_meshes_are_closed_and_pivot_swings_around_hinge() {
        let wall_t = 0.2;
        for mut fixture in [
            WallFixture::window(ObjectId(1), 0, 2.0),
            WallFixture::door(ObjectId(1), 0, 2.0),
        ] {
            assert_manifold(&[frame_mesh(&fixture, wall_t)]);
            assert_manifold(&[leaf_mesh(&fixture, wall_t)]);
            let glass = glass_mesh(&fixture, wall_t);
            assert!(!glass.positions.is_empty());
            assert_manifold(&[glass]);

            // Left hinge: swinging +90 deg swings free edge outward (+Z),
            // while the hinge edge stays stationary at local x = -w/2 + fw.
            fixture.hinge = HingeSide::Left;
            fixture.swing = 90.0;
            let p_left = fixture.pivot_transform(wall_t);
            let hinge_pt = p_left.transform_point(Vec3::ZERO);
            assert!((hinge_pt.x - (-fixture.width * 0.5 + fixture.frame_width)).abs() < 1e-4);
            let free_edge = p_left.transform_point(Vec3::new(0.8, 0.0, 0.0));
            assert!(
                free_edge.z > 0.75,
                "left hinge +90 should swing outward (+Z)"
            );

            // Right hinge: swinging +90 deg swings free edge (-X) outward (+Z),
            // and -90 deg swings it inward (-Z).
            fixture.hinge = HingeSide::Right;
            fixture.swing = 90.0;
            let p_right_out = fixture.pivot_transform(wall_t);
            let free_out = p_right_out.transform_point(Vec3::new(-0.8, 0.0, 0.0));
            assert!(
                free_out.z > 0.75,
                "right hinge +90 should swing outward (+Z)"
            );
            fixture.swing = -90.0;
            let p_right_in = fixture.pivot_transform(wall_t);
            let free_in = p_right_in.transform_point(Vec3::new(-0.8, 0.0, 0.0));
            assert!(
                free_in.z < -0.75,
                "right hinge -90 should swing inward (-Z)"
            );
        }
    }

    #[test]
    fn metadata_driven_cut_uses_opening_meta_not_mesh_bounds() {
        let mut app = test_app();
        let wall_id = app.world_mut().resource_mut::<ObjectIds>().next();
        let wall_entity = app
            .world_mut()
            .spawn((
                wall_id,
                Wall {
                    start: Vec2::ZERO,
                    end: Vec2::new(6.0, 0.0),
                    height: 3.0,
                    thickness: 0.2,
                    ..default()
                },
                Transform::default(),
            ))
            .id();

        // Imported asset has a tiny 0.2 m mesh, while its OpeningMeta declares
        // a 1.4 m x 2.1 m door opening. The wall must cut 1.4 x 2.1.
        let meta = OpeningMeta {
            kind: FixtureKind::Door,
            width: 1.4,
            height: 2.1,
            sill: 0.0,
            depth: 0.25,
            anchor: Vec3::new(0.0, -1.05, 0.05),
        };
        assert_eq!(OpeningMeta::decode(&meta.encode()), Some(meta));
        let fixture_id = app.world_mut().resource_mut::<ObjectIds>().next();
        let child_id = app.world_mut().resource_mut::<ObjectIds>().next();
        let tiny_mesh = app
            .world_mut()
            .resource_mut::<Assets<Mesh>>()
            .add(Mesh::from(Cuboid::new(0.2, 0.2, 0.2)));
        let fixture_entity = app
            .world_mut()
            .spawn((
                fixture_id,
                Transform::default(),
                WallFixture::from_meta(wall_id, 0, 3.0, Face::Left, meta),
            ))
            .id();
        app.world_mut().spawn((
            child_id,
            Transform::default(),
            Mesh3d(tiny_mesh),
            ChildOf(fixture_entity),
        ));
        app.update();

        // Wall architectural data stays untouched (openings slot array still empty).
        assert!(
            app.world()
                .get::<Wall>(wall_entity)
                .unwrap()
                .openings
                .is_empty()
        );
        let frame = app.world().get::<OpeningFrame>(wall_entity).unwrap();
        let cut = frame
            .fixture_cut(fixture_id)
            .expect("wall must have cut from OpeningMeta");
        let xs: Vec<f32> = cut.orders[0].iter().map(|p| p.x).collect();
        let ys: Vec<f32> = cut.orders[0].iter().map(|p| p.y).collect();
        let cut_w = xs.iter().copied().fold(f32::NEG_INFINITY, f32::max)
            - xs.iter().copied().fold(f32::INFINITY, f32::min);
        let cut_h = ys.iter().copied().fold(f32::NEG_INFINITY, f32::max)
            - ys.iter().copied().fold(f32::INFINITY, f32::min);
        assert!(
            (cut_w - 1.4).abs() < 1e-4,
            "expected 1.4 m cut, got {cut_w}"
        );
        assert!(
            (cut_h - 2.1).abs() < 1e-4,
            "expected 2.1 m cut, got {cut_h}"
        );
        // Imported fixture carries no generated procedural frame mesh on its root.
        assert!(app.world().get::<Mesh3d>(fixture_entity).is_none());
        // Anchor offset was applied to the fixture root transform.
        let t = app.world().get::<Transform>(fixture_entity).unwrap();
        assert!((t.translation.y - 0.0).abs() < 1e-4);
    }

    #[test]
    fn openings_regenerate_on_fixture_move_wall_edit_and_removal() {
        let mut app = test_app();
        let wall_id = app.world_mut().resource_mut::<ObjectIds>().next();
        let wall_entity = app
            .world_mut()
            .spawn((
                wall_id,
                Wall {
                    start: Vec2::ZERO,
                    end: Vec2::new(6.0, 0.0),
                    height: 3.0,
                    thickness: 0.2,
                    ..default()
                },
                Transform::default(),
            ))
            .id();
        let fixture_id = app.world_mut().resource_mut::<ObjectIds>().next();
        let fixture_entity = app
            .world_mut()
            .spawn((
                fixture_id,
                Transform::default(),
                WallFixture::door(wall_id, 0, 2.0),
            ))
            .id();
        app.update();

        let cut = app
            .world()
            .get::<OpeningFrame>(wall_entity)
            .unwrap()
            .fixture_cut(fixture_id)
            .unwrap();
        assert!(cut.contains(2.0, 1.0));
        assert!(app.world().get::<Mesh3d>(fixture_entity).is_some());
        let leaf = app
            .world()
            .get::<FixtureParts>(fixture_entity)
            .unwrap()
            .leaf;
        let rot_before = app.world().get::<Transform>(leaf).unwrap().rotation;

        // Move fixture along wall and edit swing pivot.
        {
            let mut f = app
                .world_mut()
                .get_mut::<WallFixture>(fixture_entity)
                .unwrap();
            f.at = 4.0;
            f.swing = 80.0;
        }
        app.update();
        let cut = app
            .world()
            .get::<OpeningFrame>(wall_entity)
            .unwrap()
            .fixture_cut(fixture_id)
            .unwrap();
        assert!(!cut.contains(2.0, 1.0));
        assert!(cut.contains(4.0, 1.0));
        assert_ne!(
            app.world().get::<Transform>(leaf).unwrap().rotation,
            rot_before
        );

        // Shorten host wall so the door at 4.0 m no longer fits -> wall heals,
        // fixture data stays preserved non-destructively.
        app.world_mut().get_mut::<Wall>(wall_entity).unwrap().end = Vec2::new(2.0, 0.0);
        app.update();
        assert!(
            app.world()
                .get::<OpeningFrame>(wall_entity)
                .unwrap()
                .fixture_cut(fixture_id)
                .is_none()
        );
        assert!(app.world().get::<WallFixture>(fixture_entity).is_some());
        assert!(app.world().get::<Mesh3d>(fixture_entity).is_none());

        // Lengthen wall back -> opening and meshes return automatically.
        app.world_mut().get_mut::<Wall>(wall_entity).unwrap().end = Vec2::new(6.0, 0.0);
        app.update();
        assert!(
            app.world()
                .get::<OpeningFrame>(wall_entity)
                .unwrap()
                .fixture_cut(fixture_id)
                .is_some()
        );
        assert!(app.world().get::<Mesh3d>(fixture_entity).is_some());

        // Removing the fixture heals the host wall non-destructively.
        app.world_mut().despawn(fixture_entity);
        app.update();
        assert!(
            app.world()
                .get::<OpeningFrame>(wall_entity)
                .unwrap()
                .cuts
                .is_empty()
        );
    }

    #[test]
    fn fixture_create_edit_delete_and_undo_redo() {
        let mut app = test_app();
        let wall_id = app.world_mut().resource_mut::<ObjectIds>().next();
        let wall_entity = app
            .world_mut()
            .spawn((
                wall_id,
                Wall {
                    start: Vec2::ZERO,
                    end: Vec2::new(6.0, 0.0),
                    height: 3.0,
                    thickness: 0.2,
                    ..default()
                },
                Transform::default(),
            ))
            .id();
        let fixture_id = app.world_mut().resource_mut::<ObjectIds>().next();
        let before = WallFixture::door(wall_id, 0, 2.5);
        let after = WallFixture {
            at: 3.5,
            width: 1.2,
            hinge: HingeSide::Right,
            swing: -60.0,
            ..before.clone()
        };
        let fixture_entity = app
            .world_mut()
            .spawn((
                fixture_id,
                Transform::default(),
                before.clone(),
                Selected(1),
            ))
            .id();
        app.world_mut()
            .resource_mut::<History>()
            .record(Transaction::new(
                "Add Door",
                vec![Change::Create(vec![ObjectSnapshot {
                    id: fixture_id,
                    transform: Transform::default(),
                    fixture: Some(before.clone()),
                    ..default()
                }])],
            ));
        app.update();
        assert!(
            app.world()
                .get::<OpeningFrame>(wall_entity)
                .unwrap()
                .fixture_cut(fixture_id)
                .is_some()
        );

        // Undo create -> fixture gone and host wall healed.
        app.world_mut().write_message(HistoryRequest::Undo);
        app.update();
        assert!(app.world().get::<WallFixture>(fixture_entity).is_none());
        assert!(
            app.world()
                .get::<OpeningFrame>(wall_entity)
                .unwrap()
                .cuts
                .is_empty()
        );

        // Redo create -> fixture and wall cut return.
        app.world_mut().write_message(HistoryRequest::Redo);
        app.update();
        let restored = app
            .world_mut()
            .query::<(Entity, &ObjectId, &WallFixture)>()
            .iter(app.world())
            .find(|(_, id, _)| **id == fixture_id)
            .map(|(e, _, _)| e)
            .unwrap();
        assert!(
            app.world()
                .get::<OpeningFrame>(wall_entity)
                .unwrap()
                .fixture_cut(fixture_id)
                .is_some()
        );

        // Record edit (move + resize + hinge/swing) -> undo -> redo.
        *app.world_mut().get_mut::<WallFixture>(restored).unwrap() = after.clone();
        app.world_mut()
            .resource_mut::<History>()
            .record(Transaction::new(
                "Edit window / door",
                vec![Change::Fixture {
                    id: fixture_id,
                    before: before.clone(),
                    after: after.clone(),
                }],
            ));
        app.update();
        assert!(
            app.world()
                .get::<OpeningFrame>(wall_entity)
                .unwrap()
                .fixture_cut(fixture_id)
                .unwrap()
                .contains(3.5, 1.0)
        );
        app.world_mut().write_message(HistoryRequest::Undo);
        app.update();
        assert_eq!(app.world().get::<WallFixture>(restored), Some(&before));
        assert!(
            app.world()
                .get::<OpeningFrame>(wall_entity)
                .unwrap()
                .fixture_cut(fixture_id)
                .unwrap()
                .contains(2.5, 1.0)
        );
        app.world_mut().write_message(HistoryRequest::Redo);
        app.update();
        assert_eq!(app.world().get::<WallFixture>(restored), Some(&after));

        // Delete selected fixture -> wall heals -> undo restores with same ObjectId.
        app.world_mut().entity_mut(restored).insert(Selected(2));
        app.world_mut().write_message(EditRequest::DeleteSelected);
        app.update();
        assert!(
            app.world()
                .get::<OpeningFrame>(wall_entity)
                .unwrap()
                .cuts
                .is_empty()
        );
        app.world_mut().write_message(HistoryRequest::Undo);
        app.update();
        assert!(
            app.world()
                .get::<OpeningFrame>(wall_entity)
                .unwrap()
                .fixture_cut(fixture_id)
                .is_some()
        );
    }
}
