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
use crate::ornament::joinery::{self, Design, Stuff};
use crate::scene::{ObjectId, ObjectIds};
use crate::selection::{SelectRequest, Selected};

#[derive(Resource, Default)]
pub(crate) struct FixtureAssets {
    paint: Handle<StandardMaterial>,
    pane: Handle<StandardMaterial>,
    stone: Handle<StandardMaterial>,
    iron: Handle<StandardMaterial>,
    cloth: Handle<StandardMaterial>,
    pub frame: Handle<StandardMaterial>,
    pub glass: Handle<StandardMaterial>,
}

impl FixtureAssets {
    fn of(&self, stuff: Stuff) -> Handle<StandardMaterial> {
        match stuff {
            Stuff::Wood => &self.paint,
            Stuff::Glass => &self.pane,
            Stuff::Stone => &self.stone,
            Stuff::Metal => &self.iron,
            Stuff::Cloth => &self.cloth,
        }
        .clone()
    }
}

fn create_assets(mut commands: Commands, mut materials: ResMut<Assets<StandardMaterial>>) {
    let mut plain = |color: Color, rough: f32, metallic: f32| {
        materials.add(StandardMaterial {
            base_color: color,
            perceptual_roughness: rough,
            metallic,
            reflectance: 0.4,
            ..default()
        })
    };
    let paint = plain(Color::srgb(0.9, 0.89, 0.85), 0.45, 0.0);
    let stone = plain(Color::srgb(0.8, 0.74, 0.62), 0.9, 0.0);
    let iron = plain(Color::srgb(0.07, 0.07, 0.075), 0.5, 0.2);
    let cloth = plain(Color::srgb(0.86, 0.82, 0.73), 0.95, 0.0);
    commands.insert_resource(FixtureAssets {
        paint,
        stone,
        iron,
        cloth,
        // What it mirrors shows in full; the room behind only a little dimmer.
        pane: materials.add(StandardMaterial {
            base_color: Color::srgba(0.016, 0.022, 0.02, 0.3),
            alpha_mode: AlphaMode::Premultiplied,
            perceptual_roughness: 0.04,
            reflectance: 0.6,
            ..default()
        }),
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
            .init_resource::<Sliding>()
            .add_systems(Update, slide.in_set(super::WallInputSystems))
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
    /// What stands in the opening, in place of a plain frame and leaf.
    pub design: Option<Design>,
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
            design: None,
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
            design: None,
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
            design: None,
        }
    }

    /// A design at the size it comes in.
    pub fn designed(host: ObjectId, level: u64, at: f32, front: Face, design: Design) -> Self {
        let [width, height, sill] = design.size();
        Self {
            width,
            height,
            sill,
            front,
            design: Some(design),
            ..Self::window(host, level, at)
        }
    }

    /// What a design has to know of its wall: how thick it is, and how far
    /// what covers its front stands out behind the window's stone.
    pub fn depths(&self, wall: &Wall) -> [f32; 2] {
        // The brackets hang so far below the sill.
        let foot = self.sill - 0.27;
        [wall.thickness, wall.detail.cover(self.front, foot)]
    }

    /// Wall opening cut derived purely from this fixture's architectural data
    /// (or custom opening metadata for imported assets), never from mesh bounds.
    pub fn as_opening(&self) -> Opening {
        let mut opening = Opening {
            enabled: true,
            at: self.at,
            width: self.width.max(0.1),
            sill: self.sill.max(0.0),
            height: self.height.max(0.1),
            head: openings::Head::Flat,
            front: self.front,
            count: 1,
            ..default()
        };
        if let Some(design) = &self.design {
            design.cut(Vec2::new(opening.width, opening.height), &mut opening);
        }
        opening
    }

    /// Puts its size right for its design, after it was `was`.
    pub(crate) fn fit(&mut self, was: Vec2) {
        if let Some(design) = &self.design {
            let size = design.fit(was, Vec2::new(self.width, self.height));
            (self.width, self.height) = size.into();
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
pub(crate) struct FixturePartMesh;

/// The meshes of a [`Design`] other than the first, which is the object's own.
#[derive(Component)]
pub(crate) struct DesignParts(Vec<Entity>);

/// Meshes of designs in use: a street has many windows of one kind.
#[derive(Default)]
pub(crate) struct Made(Vec<(MadeKey, Vec<(Stuff, Handle<Mesh>)>)>);
type MadeKey = (&'static str, Vec<u32>);

impl Made {
    fn of(
        &mut self,
        design: &Design,
        fixture: &WallFixture,
        [deep, cover]: [f32; 2],
        meshes: &mut Assets<Mesh>,
    ) -> Vec<(Stuff, Handle<Mesh>)> {
        let mut numbers = design.numbers();
        numbers.extend([fixture.width, fixture.height, deep, cover, fixture.swing]);
        let key = (
            design.key(),
            numbers.iter().map(|n| n.to_bits()).collect::<Vec<_>>(),
        );
        if let Some(i) = self.0.iter().position(|(k, _)| *k == key) {
            let row = self.0.remove(i);
            let made = row.1.clone();
            self.0.push(row);
            return made;
        }
        let size = Vec2::new(fixture.width.max(0.1), fixture.height.max(0.1));
        let made: Vec<_> = design
            .meshes(size, [deep, cover], fixture.swing)
            .into_iter()
            .map(|(stuff, data)| (stuff, meshes.add(build_mesh(data))))
            .collect();
        if self.0.len() >= 24 {
            self.0.remove(0);
        }
        self.0.push((key, made.clone()));
        made
    }
}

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

/// Where `fixture` would sit in a wall, or why there is no room for it.
pub(crate) fn seat(
    frame: &OpeningFrame,
    wall: &Wall,
    fixture: &WallFixture,
) -> Result<Transform, openings::NoRoom> {
    let cuts = openings::try_fit(frame, &wall.openings, &fixture.as_opening())?;
    cuts.first()
        .and_then(|cut| placement(&frame.frame, cut, fixture))
        .ok_or(openings::NoRoom::Edge)
}

/// Where `fixture` would be on the face it is held over (a point of it and
/// the direction out), room or not.
pub(crate) fn loose_seat(
    frame: &Frame,
    fixture: &WallFixture,
    (point, normal): (Vec3, Vec3),
) -> Transform {
    let y = frame.lo + fixture.sill.max(0.0) + fixture.height.max(0.1) * 0.5;
    let rotation = Quat::from_mat3(&Mat3::from_cols(
        Vec3::Y.cross(normal).normalize_or(Vec3::X),
        Vec3::Y,
        normal,
    ));
    let centre = point.with_y(y) - normal * (frame.thickness * 0.5 - 0.01);
    Transform::from_translation(centre + rotation * fixture.anchor).with_rotation(rotation)
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub(crate) fn sync_fixtures(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    assets: Res<FixtureAssets>,
    walls: Query<(&ObjectId, Ref<Wall>, Ref<OpeningFrame>)>,
    mut removed_walls: RemovedComponents<Wall>,
    mut fixtures: Query<(
        Entity,
        &ObjectId,
        Ref<WallFixture>,
        &mut Transform,
        Option<&FixtureParts>,
        Option<&DesignParts>,
    )>,
    mut made: Local<Made>,
) {
    let wall_removed = removed_walls.read().count() > 0;
    let mut dirty_hosts = HashSet::new();
    let mut host_map: HashMap<ObjectId, (&Wall, &OpeningFrame)> = HashMap::new();
    for (id, wall, frame) in &walls {
        if frame.is_changed() || wall.is_changed() {
            dirty_hosts.insert(*id);
        }
        host_map.insert(*id, (wall.into_inner(), frame.into_inner()));
    }
    for (entity, id, fixture, mut transform, parts, designed) in &mut fixtures {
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
            for part in designed.iter().flat_map(|d| &d.0) {
                commands.entity(*part).try_despawn();
            }
            commands.entity(entity).remove::<DesignParts>();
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
        for part in designed.iter().flat_map(|d| &d.0) {
            commands.entity(*part).try_despawn();
        }
        if let Some(design) = &fixture.design {
            if let Some(parts) = parts {
                commands.entity(parts.leaf).try_despawn();
                if let Some(glass) = parts.glass {
                    commands.entity(glass).try_despawn();
                }
                commands.entity(entity).remove::<FixtureParts>();
            }
            let mut pieces = Vec::new();
            let depths = fixture.depths(wall);
            for (stuff, mesh) in made.of(design, &fixture, depths, &mut meshes) {
                let material = MeshMaterial3d(assets.of(stuff));
                if stuff == Stuff::Wood {
                    let mut own = commands.entity(entity);
                    own.insert(Mesh3d(mesh));
                    if parts.is_some() || designed.is_none() {
                        own.insert(material);
                    }
                    continue;
                }
                let mut piece = commands.spawn((
                    Name::new(stuff.label()),
                    FixturePartMesh,
                    stuff,
                    Mesh3d(mesh),
                    material,
                    Visibility::Inherited,
                    ChildOf(entity),
                ));
                if stuff == Stuff::Glass {
                    piece.insert(bevy::light::NotShadowCaster);
                }
                pieces.push(piece.id());
            }
            commands.entity(entity).insert(DesignParts(pieces));
            continue;
        }
        commands.entity(entity).remove::<DesignParts>();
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

/// A placed window or door that the pointer moves over its wall.
#[derive(Resource, Default)]
pub(crate) struct Sliding(Option<Slide>);

struct Slide {
    entity: Entity,
    id: ObjectId,
    before: WallFixture,
    press: Vec2,
    moved: bool,
    /// Where it was held, along the wall and up.
    grab: (f32, f32),
    plane: (Vec3, Vec3),
}

impl Sliding {
    pub fn active(&self) -> bool {
        self.0.is_some()
    }
}

/// Drags windows and doors along and up their wall: those that are selected
/// with the Select tool, any with the Opening tool. Ctrl moves freely.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub(crate) fn slide(
    (mouse, keys): (Res<ButtonInput<MouseButton>>, Res<ButtonInput<KeyCode>>),
    egui_input: Res<bevy_egui::input::EguiWantsInput>,
    tool: Res<super::EditorTool>,
    snapping: Res<crate::snapping::Snapping>,
    lock: Res<openings::SillLock>,
    region: Res<crate::camera::ViewportRegion>,
    (window, mut events, mut position): (
        Single<(Entity, &Window), With<bevy::window::PrimaryWindow>>,
        MessageReader<bevy::window::WindowEvent>,
        Local<Option<Vec2>>,
    ),
    camera: Single<(&Camera, &GlobalTransform), With<crate::camera::ViewportCamera>>,
    mut sliding: ResMut<Sliding>,
    mut history: ResMut<History>,
    mut ghosts: ResMut<crate::ghost::Ghosts>,
    mut select: MessageWriter<SelectRequest>,
    mut ray_cast: bevy::picking::mesh_picking::ray_cast::MeshRayCast,
    (drawn, parents): (Query<&InheritedVisibility>, Query<&ChildOf>),
    walls: Query<(&ObjectId, &Wall, &OpeningFrame)>,
    mut fixtures: Query<(&ObjectId, &mut WallFixture, Has<Selected>)>,
) {
    use super::EditorTool;
    let (window_id, window) = *window;
    let buttons = crate::selection::pointer_buttons(window_id, &mut position, events.read());
    let usable = matches!(*tool, EditorTool::Select | EditorTool::Opening);
    let (camera, view) = *camera;
    if let Some(mut held) = sliding.0.take() {
        let Ok((_, mut fixture, _)) = fixtures.get_mut(held.entity) else {
            return;
        };
        if !usable || keys.just_pressed(KeyCode::Escape) || !window.focused {
            fixture.set_if_neq(held.before);
            return;
        }
        let released = buttons.release.is_some() || !mouse.pressed(MouseButton::Left);
        let pointer = buttons.release.or(window.cursor_position());
        held.moved |= pointer.is_some_and(|p| p.distance(held.press) > 4.0);
        let host = walls.iter().find(|(id, ..)| **id == held.before.host);
        let on_wall = pointer
            .and_then(|p| camera.viewport_to_world(view, p).ok())
            .and_then(|ray| {
                let (at, out) = held.plane;
                let d = ray.intersect_plane(at, InfinitePlane3d::new(out))?;
                host?.2.locate(ray.get_point(d))
            });
        if held.moved
            && let (Some((_, wall, frame)), Some((_, t, y))) = (host, on_wall)
        {
            let step = snapping
                .translate_step()
                .filter(|_| !crate::snapping::bypass_held(&keys));
            // The others on the wall; its own hole is no obstacle.
            let mut frame = frame.clone();
            frame.cuts.retain(|c| c.fixture != Some(held.id));
            let mut next = held.before.clone();
            next.at = held.before.at + t - held.grab.0;
            if let Some(step) = step {
                next.at = crate::snapping::snap(next.at, step);
            }
            if next.kind == FixtureKind::Window && lock.0.is_none() {
                let want = held.before.sill + y - held.grab.1;
                next.sill = frame.sill(want, next.height, step, None);
            }
            match seat(&frame, wall, &next) {
                Ok(_) => {
                    ghosts.say(
                        crate::ghost::Fit::Snapped,
                        format!("{:.2} m along  ·  sill {:.2} m", next.at, next.sill),
                    );
                    fixture.set_if_neq(next);
                }
                Err(why) => ghosts.say(crate::ghost::Fit::Blocked, why.label()),
            }
        }
        if !released {
            sliding.0 = Some(held);
        } else if *fixture != held.before {
            history.record(Transaction::new(
                format!("Move {}", held.before.kind.label().to_lowercase()),
                vec![Change::Fixture {
                    id: held.id,
                    before: held.before,
                    after: fixture.clone(),
                }],
            ));
        }
        return;
    }
    let Some(press) = buttons.press.filter(|p| {
        usable
            && mouse.pressed(MouseButton::Left)
            && !crate::selection::toggle_held(&keys)
            && !egui_input.wants_any_pointer_input()
            && !mouse.any_pressed([MouseButton::Right, MouseButton::Middle])
            && region
                .0
                .is_some_and(|r| r.as_rect().contains(*p * window.scale_factor()))
    }) else {
        return;
    };
    let Ok(ray) = camera.viewport_to_world(view, press) else {
        return;
    };
    let visible = |e: Entity| drawn.get(e).is_ok_and(|v| v.get());
    let settings = bevy::picking::mesh_picking::ray_cast::MeshRayCastSettings::default()
        .with_filter(&visible)
        .always_early_exit();
    let Some(hit) = ray_cast.cast_ray(ray, &settings).first().map(|h| h.0) else {
        return;
    };
    let Some(entity) = std::iter::once(hit)
        .chain(parents.iter_ancestors(hit))
        .find(|e| fixtures.contains(*e))
    else {
        return;
    };
    let Ok((id, fixture, selected)) = fixtures.get(entity) else {
        return;
    };
    let Some((_, _, frame)) = walls.iter().find(|(id, ..)| **id == fixture.host) else {
        return;
    };
    if !selected && *tool == EditorTool::Select {
        return;
    }
    let out = frame.frame.normal(fixture.front, fixture.at);
    let Some(at) = frame.frame.point(fixture.front, fixture.at) else {
        return;
    };
    let plane = (Vec3::new(at.x, 0.0, at.y), out);
    let Some((_, t, y)) = ray
        .intersect_plane(plane.0, InfinitePlane3d::new(out))
        .and_then(|d| frame.locate(ray.get_point(d)))
    else {
        return;
    };
    if !selected {
        select.write(SelectRequest {
            target: Some(entity),
            toggle: false,
        });
    }
    sliding.0 = Some(Slide {
        entity,
        id: *id,
        before: fixture.clone(),
        press,
        moved: false,
        grab: (t, y),
        plane,
    });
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
    slots: Query<(Entity, &ObjectId, Option<&crate::materials::MaterialSlots>), With<WallFixture>>,
    mut library: ResMut<crate::materials::MaterialLibrary>,
    mut lock: ResMut<openings::SillLock>,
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
    let mut style: Option<(ObjectId, Option<Design>)> = None;

    crate::workspace::docks::settings(egui_ctx, &mut glass, "Windows & doors", 314.0, |ui| {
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
                            draft.design = None;
                        }
                    }
                }
                if draft.imported {
                    ui.weak("Imported");
                }
            });
            if !draft.imported && draft.kind == FixtureKind::Window {
                let label = |d: Option<Design>| d.map_or("Plain", |d| d.label());
                egui::ComboBox::from_id_salt("fixture_design")
                    .selected_text(label(draft.design))
                    .show_ui(ui, |ui| {
                        let all = Design::all().into_iter().map(Some);
                        for d in std::iter::once(None).chain(all) {
                            let same = d.map(|d| d.key()) == draft.design.map(|d| d.key());
                            if ui.selectable_label(same, label(d)).clicked() && !same {
                                style = Some((*id, d));
                            }
                        }
                    })
                    .response
                    .on_hover_text("What stands in the opening");
            }
            ui.separator();
            crate::workspace::chrome::properties("fixture_fields").show(ui, |ui| {
                let mut drag = |ui: &mut egui::Ui,
                                label: &str,
                                val: &mut f32,
                                range: std::ops::RangeInclusive<f32>,
                                speed: f64,
                                suffix: &str| {
                    ui.label(label);
                    let r = ui.add_sized(
                        crate::workspace::chrome::field(ui),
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
                if draft.kind == FixtureKind::Window {
                    ui.label("");
                    crate::workspace::chrome::padlock(ui, &mut lock, draft.sill, true);
                    ui.end_row();
                }
                let plain = draft.design.is_none();
                if plain {
                    drag(ui, "Depth", &mut draft.depth, 0.0..=2.0, 0.01, " m");
                    drag(ui, "Align", &mut draft.align, -1.0..=1.0, 0.005, " m");
                }
                if !draft.imported && plain {
                    drag(ui, "Frame", &mut draft.frame_width, 0.02..=0.3, 0.005, " m");
                }
                ui.label("Front face");
                ui.horizontal(|ui| {
                    for f in [Face::Left, Face::Right] {
                        ui.selectable_value(&mut draft.front, f, f.label());
                    }
                });
                ui.end_row();
                if let Some(design) = draft.design {
                    if design.opens() {
                        drag(ui, "Swing", &mut draft.swing, -100.0..=100.0, 1.0, "°");
                    }
                } else if !draft.imported {
                    ui.label("Hinge");
                    ui.horizontal(|ui| {
                        for h in HingeSide::ALL {
                            ui.selectable_value(&mut draft.hinge, h, h.label());
                        }
                    });
                    ui.end_row();
                    drag(ui, "Swing", &mut draft.swing, -135.0..=135.0, 1.0, "°");
                } else {
                    drag(
                        ui,
                        "Shift sideways",
                        &mut draft.anchor.x,
                        -5.0..=5.0,
                        0.01,
                        " m",
                    );
                    drag(ui, "Shift up", &mut draft.anchor.y, -5.0..=5.0, 0.01, " m");
                    drag(ui, "Shift out", &mut draft.anchor.z, -5.0..=5.0, 0.01, " m");
                }
            });
            if let Some(design) = &mut draft.design {
                ui.separator();
                let mut numbers = design.numbers();
                ui.horizontal_wrapped(|ui| {
                    for (param, value) in design.params().iter().zip(&mut numbers) {
                        crate::workspace::ornament_bar::field(ui, param, value);
                        active |= ui.ctx().egui_is_using_pointer();
                    }
                });
                *design = design.with(&numbers);
            }
            draft.fit(Vec2::new(current.width, current.height));
            if draft != *current {
                next_value = Some((*id, draft));
            }
        }
    });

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

    // A design brings its paint, stone and iron along.
    if let Some((id, design)) = style
        && let Some((_, mut current, _)) = fixtures.iter_mut().find(|(k, ..)| **k == id)
        && let Some((entity, _, painted)) = slots.iter().find(|(_, k, _)| **k == id)
    {
        let before = current.clone();
        current.design = design;
        let size = Vec2::new(current.width, current.height);
        current.fit(size);
        let mut changes = vec![Change::Fixture {
            id,
            before,
            after: current.clone(),
        }];
        if let Some(design) = &design {
            let (after, added) = library.noting(|lib| joinery::materials(design, lib));
            changes.splice(0..0, added);
            commands.entity(entity).insert(after.clone());
            changes.push(Change::Materials {
                id,
                before: painted.cloned(),
                after,
            });
        }
        history.record(Transaction::new("Change window style", changes));
        return Ok(());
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
                pane: default(),
                material: default(),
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
