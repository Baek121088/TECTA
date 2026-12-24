//! Path-based construction (Phase 17): draggable fence and railing paths with
//! snapping, modular spacing, orientation along segments, corner pieces at
//! bends, end pieces at open terminals, editable control points, undo/redo,
//! and reuse of registered asset library entries.
//!
//! Architectural path data lives in [`FencePath`], strictly separate from
//! generated procedural meshes and instanced library piece children. Procedural
//! geometry builds directly on [`crate::walls::railing`].

use std::collections::HashMap;
use std::path::PathBuf;

use bevy::camera::CameraUpdateSystems;
use bevy::camera::visibility::VisibilitySystems;
use bevy::prelude::*;
use bevy::window::PrimaryWindow;
use bevy_egui::input::EguiWantsInput;

use crate::camera::{ViewportCamera, ViewportRegion};
use crate::gizmo::GizmoInteraction;
use crate::history::{self, Change, History, HistoryRequest, ObjectSnapshot, Transaction};
use crate::library::{Library, ReusableAsset};
use crate::look::Capture;
use crate::rendering::OriginalMaterial;
use crate::scene::{ObjectId, ObjectIds};
use crate::selection::{Selected, SelectionCounter};
use crate::snapping::{self, Snapping};
use crate::solid::Solid;
use crate::views::ViewMode;
use crate::walls::geometry::MeshData;
use crate::walls::railing::{self, End, POST_HALF, RAIL_HEIGHT, RailStyle, Square};
use crate::walls::{
    EditorTool, SnapKind, Wall, WallInputSystems, build_mesh, plan_hit, plan_to_world, snap_point,
};

/// Minimum valid distance between consecutive control points (metres).
pub const MIN_SEGMENT: f32 = 0.02;
/// Minimum modular spacing between posts/panels (metres).
pub const MIN_SPACING: f32 = 0.25;
/// Maximum modular spacing between posts/panels (metres).
pub const MAX_SPACING: f32 = 20.0;
/// Default modular spacing along fence/railing segments (metres).
pub const DEFAULT_SPACING: f32 = 1.8;
/// Cosine threshold below which an interior bend receives a [`PieceKind::Corner`]
/// (~15 degrees).
const CORNER_DOT_THRESHOLD: f32 = 0.965;
/// Screen-space snap radius for control-point handles and closing a loop (logical px).
const HANDLE_PX: f32 = 7.0;
const HIT_PX: f32 = 11.0;
const CLOSE_SNAP_PX: f32 = 14.0;
const DRAG_THRESHOLD_PX: f32 = 5.0;

pub struct PathsPlugin;

impl Plugin for PathsPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<FenceDefaults>()
            .init_resource::<FenceDraw>()
            .init_resource::<FenceHandleState>()
            .init_resource::<FencePathRebuilds>()
            .insert_gizmo_config(
                FenceGizmos,
                GizmoConfig {
                    line: GizmoLineConfig {
                        width: 2.5,
                        ..default()
                    },
                    depth_bias: -1.0,
                    ..default()
                },
            )
            .add_systems(Startup, create_assets)
            .add_systems(
                Update,
                (
                    draw_fence_tool.in_set(WallInputSystems),
                    edit_fence_handles
                        .in_set(WallInputSystems)
                        .after(crate::walls::handles::HandleResetSystems)
                        .before(crate::gizmo::GizmoSystems),
                ),
            )
            .add_systems(
                PostUpdate,
                (
                    rebuild_paths.before(VisibilitySystems::CalculateBounds),
                    draw_fence_gizmos
                        .after(TransformSystems::Propagate)
                        .after(CameraUpdateSystems)
                        .before(crate::ghost::GhostStage),
                ),
            );
    }
}

/// Optional registered library assets for each modular role along a
/// [`FencePath`]. Stored as catalog paths so architectural data stays pure and
/// undoable; [`rebuild_paths`] resolves them to shared handles from [`Library`]
/// without copying meshes.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PathAssets {
    pub post: Option<PathBuf>,
    pub panel: Option<PathBuf>,
    pub corner: Option<PathBuf>,
    pub end: Option<PathBuf>,
}

impl PathAssets {
    pub fn for_kind(&self, kind: PieceKind) -> Option<&PathBuf> {
        match kind {
            PieceKind::Post => self.post.as_ref(),
            PieceKind::Panel => self.panel.as_ref(),
            PieceKind::Corner => self.corner.as_ref(),
            PieceKind::End => self.end.as_ref(),
        }
    }

    pub fn any_assigned(&self) -> bool {
        self.post.is_some() || self.panel.is_some() || self.corner.is_some() || self.end.is_some()
    }

    pub fn iter(&self) -> impl Iterator<Item = &PathBuf> {
        [&self.post, &self.panel, &self.corner, &self.end]
            .into_iter()
            .flatten()
    }
}

/// Parametric fence or railing path: pure architectural data, separate from
/// generated meshes and instanced library children.
#[derive(Component, Clone, Debug, PartialEq)]
pub struct FencePath {
    pub level: u64,
    /// Base elevation in metres.
    pub elevation: f32,
    /// Control points in plan `(x, z)` in metres.
    pub points: Vec<Vec2>,
    /// Connect the last control point back to the first when at least 3 valid
    /// points exist.
    pub closed: bool,
    /// Procedural railing style from [`crate::walls::railing::RailStyle`].
    pub style: RailStyle,
    /// Height above `elevation` in metres.
    pub height: f32,
    /// Target modular spacing along each segment in metres.
    pub spacing: f32,
    /// Optional registered library assets reused for modular pieces.
    pub assets: PathAssets,
}

impl Default for FencePath {
    fn default() -> Self {
        Self {
            level: 0,
            elevation: 0.0,
            points: Vec::new(),
            closed: false,
            style: RailStyle::Balusters,
            height: RAIL_HEIGHT,
            spacing: DEFAULT_SPACING,
            assets: PathAssets::default(),
        }
    }
}

impl FencePath {
    /// Moves control point `index` to `point`. Returns `false` if out of range
    /// or non-finite.
    pub fn move_point(&mut self, index: usize, point: Vec2) -> bool {
        if !point.is_finite() || index >= self.points.len() {
            return false;
        }
        self.points[index] = point;
        true
    }

    /// Inserts a control point at `index` (clamped to `0..=points.len()`).
    pub fn insert_point(&mut self, index: usize, point: Vec2) -> bool {
        if !point.is_finite() {
            return false;
        }
        let at = index.min(self.points.len());
        self.points.insert(at, point);
        true
    }

    /// Splits segment `segment` at fraction `t` in `(0, 1)` by inserting a new
    /// control point. Returns the inserted point index.
    pub fn insert_on_segment(&mut self, segment: usize, t: f32) -> Option<usize> {
        let count = self.raw_segment_count();
        if segment >= count || !t.is_finite() {
            return None;
        }
        let a = self.points[segment];
        let b = self.points[(segment + 1) % self.points.len()];
        let p = a.lerp(b, t.clamp(0.05, 0.95));
        let insert_at = segment + 1;
        self.insert_point(insert_at, p).then_some(insert_at)
    }

    /// Removes control point `index`. Returns the removed point, or `None` if
    /// out of range.
    pub fn remove_point(&mut self, index: usize) -> Option<Vec2> {
        if index >= self.points.len() {
            return None;
        }
        Some(self.points.remove(index))
    }

    /// Number of raw control-point segments (including closing edge if closed
    /// with at least 3 points).
    pub fn raw_segment_count(&self) -> usize {
        if self.points.len() < 2 {
            0
        } else if self.closed && self.points.len() >= 3 {
            self.points.len()
        } else {
            self.points.len() - 1
        }
    }

    /// Endpoints `(a, b)` of raw segment `index`.
    pub fn raw_segment(&self, index: usize) -> Option<(Vec2, Vec2)> {
        if index >= self.raw_segment_count() {
            return None;
        }
        Some((
            self.points[index],
            self.points[(index + 1) % self.points.len()],
        ))
    }
}

/// Modular piece role along a [`FencePath`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PieceKind {
    /// Start or finish terminal piece on an open path.
    End,
    /// Corner piece at a bend between consecutive segments.
    Corner,
    /// Modular intermediate (or collinear vertex) post.
    Post,
    /// Modular panel / railing bay spanning between consecutive posts.
    Panel,
}

/// One sanitized segment of a [`FencePath`] with positive length.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PathSegment {
    pub a: Vec2,
    pub b: Vec2,
    pub dir: Vec2,
    pub length: f32,
}

/// Computed placement for one modular piece along a [`FencePath`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PiecePlacement {
    pub kind: PieceKind,
    /// Base anchor in world space (`y = elevation`). For [`PieceKind::Panel`],
    /// this is the midpoint of the bay.
    pub position: Vec3,
    /// Unit plan direction `(x, z)` aligning local `+X` of the piece.
    pub direction: Vec2,
    /// Fitted bay length in metres for [`PieceKind::Panel`]; `0.0` for point pieces.
    pub span: f32,
}

/// Pure modular layout computed from a [`FencePath`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PathLayout {
    pub segments: Vec<PathSegment>,
    pub placements: Vec<PiecePlacement>,
    pub closed: bool,
    pub total_length: f32,
}

/// Quaternion rotating local `+X` to plan direction `(dir.x, 0.0, dir.y)`.
pub fn rotation_along(dir: Vec2) -> Quat {
    let d = dir.normalize_or(Vec2::X);
    Quat::from_rotation_y((-d.y).atan2(d.x))
}

impl PathLayout {
    /// Computes sanitized segments and modular piece placements for `path`.
    /// Invalid paths (fewer than 2 distinct finite points, zero-length
    /// segments) never panic and return an empty layout when no valid segment
    /// remains.
    pub fn compute(path: &FencePath) -> Self {
        let mut pts: Vec<Vec2> = Vec::with_capacity(path.points.len());
        for &p in &path.points {
            if !p.is_finite() {
                continue;
            }
            if pts.last().is_none_or(|prev| prev.distance(p) > MIN_SEGMENT) {
                pts.push(p);
            }
        }
        if path.closed && pts.len() >= 2 && pts.last().unwrap().distance(pts[0]) <= MIN_SEGMENT {
            pts.pop();
        }
        if pts.len() < 2 {
            return Self::default();
        }
        let effectively_closed = path.closed && pts.len() >= 3;
        let seg_count = if effectively_closed {
            pts.len()
        } else {
            pts.len() - 1
        };

        let mut segments = Vec::with_capacity(seg_count);
        let mut total_length = 0.0;
        for i in 0..seg_count {
            let a = pts[i];
            let b = pts[(i + 1) % pts.len()];
            let delta = b - a;
            let length = delta.length();
            if length > MIN_SEGMENT && length.is_finite() {
                segments.push(PathSegment {
                    a,
                    b,
                    dir: delta / length,
                    length,
                });
                total_length += length;
            }
        }
        if segments.is_empty() {
            return Self::default();
        }

        let y = if path.elevation.is_finite() {
            path.elevation
        } else {
            0.0
        };
        let to3 = |p: Vec2| Vec3::new(p.x, y, p.y);
        let spacing = if path.spacing.is_finite() {
            path.spacing.clamp(MIN_SPACING, MAX_SPACING)
        } else {
            DEFAULT_SPACING
        };

        let mut placements = Vec::new();
        let n_seg = segments.len();

        // 1. Vertices: End pieces at open terminals, Corner pieces at bends,
        //    or Post pieces at collinear interior vertices.
        if effectively_closed {
            for i in 0..n_seg {
                let d0 = segments[(i + n_seg - 1) % n_seg].dir;
                let d1 = segments[i].dir;
                let dot = d0.dot(d1).clamp(-1.0, 1.0);
                let bisector = (d0 + d1).normalize_or(Vec2::new(-d0.y, d0.x));
                let is_corner = dot < CORNER_DOT_THRESHOLD;
                placements.push(PiecePlacement {
                    kind: if is_corner {
                        PieceKind::Corner
                    } else {
                        PieceKind::Post
                    },
                    position: to3(segments[i].a),
                    direction: bisector,
                    span: 0.0,
                });
            }
        } else {
            // Start terminal (points inward along segment 0).
            placements.push(PiecePlacement {
                kind: PieceKind::End,
                position: to3(segments[0].a),
                direction: segments[0].dir,
                span: 0.0,
            });
            // Interior vertices.
            for i in 1..n_seg {
                let d0 = segments[i - 1].dir;
                let d1 = segments[i].dir;
                let dot = d0.dot(d1).clamp(-1.0, 1.0);
                let bisector = (d0 + d1).normalize_or(Vec2::new(-d0.y, d0.x));
                let is_corner = dot < CORNER_DOT_THRESHOLD;
                placements.push(PiecePlacement {
                    kind: if is_corner {
                        PieceKind::Corner
                    } else {
                        PieceKind::Post
                    },
                    position: to3(segments[i].a),
                    direction: bisector,
                    span: 0.0,
                });
            }
            // End terminal (points inward opposite the last segment).
            let last = segments[n_seg - 1];
            placements.push(PiecePlacement {
                kind: PieceKind::End,
                position: to3(last.b),
                direction: -last.dir,
                span: 0.0,
            });
        }

        // 2. Modular bays and intermediate posts evenly fitted along each segment.
        for seg in &segments {
            let bays = (seg.length / spacing).round().max(1.0) as usize;
            let bay_len = seg.length / bays as f32;
            for k in 1..bays {
                let p = seg.a.lerp(seg.b, k as f32 / bays as f32);
                placements.push(PiecePlacement {
                    kind: PieceKind::Post,
                    position: to3(p),
                    direction: seg.dir,
                    span: 0.0,
                });
            }
            for k in 0..bays {
                let p0 = seg.a.lerp(seg.b, k as f32 / bays as f32);
                let p1 = seg.a.lerp(seg.b, (k + 1) as f32 / bays as f32);
                placements.push(PiecePlacement {
                    kind: PieceKind::Panel,
                    position: to3(p0.midpoint(p1)),
                    direction: seg.dir,
                    span: bay_len,
                });
            }
        }

        Self {
            segments,
            placements,
            closed: effectively_closed,
            total_length,
        }
    }
}

/// The closed, outward-facing parts of every placement in `layout` whose
/// [`PieceKind`] is not supplied by a ready library asset. They touch but do
/// not overlap: rails stop at the faces of the posts, and a parapet is one
/// wall mitred at the bends.
fn procedural_solids(
    path: &FencePath,
    layout: &PathLayout,
    has_asset: impl Fn(PieceKind) -> bool,
) -> Vec<Solid> {
    let mut out = Vec::new();
    if layout.placements.is_empty() {
        return out;
    }
    let h = if path.height.is_finite() {
        path.height.clamp(0.2, 6.0)
    } else {
        RAIL_HEIGHT
    };
    let y0 = if path.elevation.is_finite() {
        path.elevation
    } else {
        0.0
    };
    // A parapet runs through: posts inside it would only poke out of it.
    let wall = path.style == RailStyle::Parapet && !has_asset(PieceKind::Panel);
    if wall {
        let mut points: Vec<Vec2> = layout.segments.iter().map(|s| s.a).collect();
        if !layout.closed {
            points.extend(layout.segments.last().map(|s| s.b));
        }
        let line: Vec<Vec3> = points.iter().map(|p| Vec3::new(p.x, y0, p.y)).collect();
        let offsets = railing::mitres(&points, layout.closed);
        let section = railing::coped(0.06, 0.085, 0.0, (h - 0.06).max(0.05), h);
        out.push(railing::sweep(
            &railing::rings(&line, &offsets, &section),
            layout.closed,
        ));
    }
    let square = |placement: &PiecePlacement| {
        let half = match placement.kind {
            PieceKind::End => 0.058,
            PieceKind::Corner => 0.055,
            _ => POST_HALF,
        };
        Square::new(placement.position.xz(), placement.direction, half)
    };
    for placement in &layout.placements {
        if has_asset(placement.kind) {
            continue;
        }
        match placement.kind {
            // Terminal newel post and distinct cap finial.
            PieceKind::End if !wall => {
                let shaft_top = y0 + h + 0.06;
                out.push(railing::pier(
                    square(placement),
                    0.072,
                    y0,
                    shaft_top,
                    shaft_top + 0.036,
                ));
            }
            // Corner post oriented along the bend bisector, and its cap.
            PieceKind::Corner if !wall => {
                let shaft_top = y0 + h + 0.045;
                out.push(railing::pier(
                    square(placement),
                    0.068,
                    y0,
                    shaft_top,
                    shaft_top + 0.030,
                ));
            }
            PieceKind::Post if !wall => {
                out.push(railing::extrude(
                    &square(placement).corners(),
                    y0,
                    y0 + h + 0.03,
                ));
            }
            PieceKind::Panel => {
                if wall || path.style == RailStyle::None || placement.span <= MIN_SEGMENT {
                    continue;
                }
                bay(&mut out, path.style, layout, placement, (y0, h), &square);
            }
            _ => {}
        }
    }
    out
}

/// The rails and uprights of one bay, between the faces of its two posts.
fn bay(
    out: &mut Vec<Solid>,
    style: RailStyle,
    layout: &PathLayout,
    placement: &PiecePlacement,
    (y0, h): (f32, f32),
    square: &impl Fn(&PiecePlacement) -> Square,
) {
    let d = placement.direction;
    let span = placement.span;
    let a = placement.position.xz() - d * span * 0.5;
    let b = placement.position.xz() + d * span * 0.5;
    // The post at `p` and the direction in which a bend's other bay leaves.
    let end = |p: Vec2, along: Vec2| {
        let post = layout
            .placements
            .iter()
            .filter(|q| q.kind != PieceKind::Panel)
            .find(|q| q.position.xz().distance(p) < 1e-3)
            .map_or_else(|| Square::new(p, along, POST_HALF), square);
        let other = layout
            .segments
            .iter()
            .flat_map(|s| [(s.a, s.dir), (s.b, -s.dir)])
            .find(|(at, leaving)| at.distance(p) < 1e-3 && leaving.dot(along) < 0.9999)
            .map(|(_, leaving)| leaving);
        End { post, other }
    };
    let ends = (end(a, d), end(b, -d));
    let rail = |half: f32| railing::strip(&[a, b], half, ends.0, ends.1);
    let (rail_half, depth, low, spacing, half) = match style {
        RailStyle::Bars => (0.022, 0.04, (0.018, 0.04, 0.07), 0.11, 0.009),
        _ => (0.035, 0.055, (0.03, 0.03, 0.08), 0.13, 0.022),
    };
    let top_lo = (h - depth).max(0.12);
    let Some(top) = rail(rail_half) else {
        return;
    };
    // How far the handrail's ends reach into the bay from each post.
    let near_a = railing::reach(a, d, rail_half, ends.0);
    let near_b = railing::reach(b, -d, rail_half, ends.1);
    out.push(railing::extrude(&top, y0 + top_lo, y0 + h));
    if let Some(bottom) = rail(low.0) {
        out.push(railing::extrude(&bottom, y0 + low.1, y0 + low.2));
    }
    let (lo, hi) = (y0 + low.2, y0 + top_lo);
    if hi <= lo + 0.01 {
        return;
    }
    let trim = (span * 0.1).min(0.004);
    let length = span - 2.0 * trim;
    let n = (length / spacing).round().max(1.0) as usize;
    for k in 1..n {
        let t = trim + length * k as f32 / n as f32;
        if t - half < near_a || span - t - half < near_b {
            continue;
        }
        out.push(railing::extrude(
            &Square::new(a + d * t, d, half).corners(),
            lo,
            hi,
        ));
    }
}

/// Generates procedural geometry for every placement in `layout` whose
/// [`PieceKind`] is not supplied by a ready library asset. Builds directly on
/// [`crate::walls::railing`].
pub fn procedural_mesh(
    path: &FencePath,
    layout: &PathLayout,
    has_asset: impl Fn(PieceKind) -> bool,
) -> MeshData {
    let mut mesh = MeshData::default();
    for solid in procedural_solids(path, layout, has_asset) {
        crate::solid::push(&mut mesh, &solid);
    }
    mesh
}

/// Marker on generated library-asset piece children of a [`FencePath`].
/// Has no [`ObjectId`], so it stays out of scene history and outliner; clicking
/// it picks its parent [`FencePath`].
#[derive(Component)]
pub struct PathPieceMesh;

/// Shared material for procedural fence and railing paths.
#[derive(Resource)]
pub struct FenceAssets {
    pub material: Handle<StandardMaterial>,
}

fn create_assets(mut commands: Commands, mut materials: ResMut<Assets<StandardMaterial>>) {
    let material = materials.add(StandardMaterial {
        base_color: Color::srgb(0.76, 0.77, 0.78),
        perceptual_roughness: 0.72,
        metallic: 0.08,
        ..default()
    });
    commands.insert_resource(FenceAssets { material });
}

/// Counts path rebuilds and records which paths rebuilt on the most recent
/// pass, so callers and tests can verify only affected paths regenerate.
#[derive(Resource, Default, Debug)]
#[allow(dead_code)]
pub struct FencePathRebuilds {
    pub count: u64,
    pub last: Vec<ObjectId>,
}

/// Defaults for newly drawn fence and railing paths.
#[derive(Resource, Clone, Debug)]
pub struct FenceDefaults {
    pub level: u64,
    pub elevation: f32,
    pub style: RailStyle,
    pub height: f32,
    pub spacing: f32,
    pub closed: bool,
    pub assets: PathAssets,
}

impl Default for FenceDefaults {
    fn default() -> Self {
        Self {
            level: 0,
            elevation: 0.0,
            style: RailStyle::Balusters,
            height: RAIL_HEIGHT,
            spacing: DEFAULT_SPACING,
            closed: false,
            assets: PathAssets::default(),
        }
    }
}

/// Live drawing state for the Fence/Railing Path tool.
#[derive(Resource, Default)]
pub struct FenceDraw {
    /// Placed control points of the draft polyline.
    pub points: Vec<Vec2>,
    /// Snapped cursor point in plan.
    hover: Option<(Vec2, SnapKind)>,
    /// True when hovering close to `points[0]` with at least 3 points.
    close_hover: bool,
    /// Active left-button press awaiting click-or-drag release.
    press: Option<Vec2>,
    /// True once pointer moved beyond drag threshold since press.
    dragged: bool,
    /// Drawing is possible in the current view.
    pub available: bool,
    /// UI request to commit the current draft path.
    pub commit_requested: bool,
    /// UI request to cancel the current draft path.
    pub cancel_requested: bool,
}

impl FenceDraw {
    pub fn drawing(&self) -> bool {
        !self.points.is_empty()
    }

    /// `(points_count, last_segment_length, total_length)` for status readout.
    pub fn readout(&self) -> Option<(usize, f32, f32)> {
        if self.points.is_empty() {
            return None;
        }
        let mut total: f32 = self.points.windows(2).map(|w| w[0].distance(w[1])).sum();
        let last_seg = if let Some((h, _)) = self.hover {
            let d = self.points.last().unwrap().distance(h);
            total += d;
            d
        } else {
            0.0
        };
        Some((self.points.len(), last_seg, total))
    }

    pub fn reset(&mut self) {
        self.points.clear();
        self.close_hover = false;
        self.press = None;
        self.dragged = false;
        self.commit_requested = false;
        self.cancel_requested = false;
    }
}

#[derive(Default, Reflect, GizmoConfigGroup)]
struct FenceGizmos;

#[derive(Resource, Default)]
struct FenceHandleState {
    hovered_point: Option<(Entity, ObjectId, usize)>,
    hovered_mid: Option<(Entity, ObjectId, usize)>,
    drag: Option<FencePointDrag>,
}

struct FencePointDrag {
    entity: Entity,
    id: ObjectId,
    index: usize,
    before: FencePath,
    offset: Vec2,
}

#[allow(clippy::too_many_arguments)]
fn snap_fence_point(
    raw: Vec2,
    cursor: Vec2,
    project: impl Fn(Vec3) -> Option<Vec2> + Copy,
    walls: &[(ObjectId, Wall)],
    fences: &[(&ObjectId, &FencePath)],
    exclude_fence: Option<(ObjectId, usize)>,
    step: Option<f32>,
    bypass: bool,
) -> (Vec2, SnapKind) {
    if !bypass {
        let mut best: Option<(f32, Vec2)> = None;
        for &(fid, fence) in fences {
            for (idx, &p) in fence.points.iter().enumerate() {
                if exclude_fence == Some((*fid, idx)) {
                    continue;
                }
                if let Some(screen) = project(plan_to_world(p, fence.elevation)) {
                    let d = screen.distance(cursor);
                    if d <= HIT_PX && best.is_none_or(|(bd, _)| d < bd) {
                        best = Some((d, p));
                    }
                }
            }
        }
        if let Some((_, p)) = best {
            return (p, SnapKind::Endpoint);
        }
    }
    snap_point(raw, cursor, project, walls, |_| false, step, bypass)
}

fn constrain_angle(anchor: Vec2, target: Vec2, step_deg: f32) -> Vec2 {
    let delta = target - anchor;
    let len = delta.length();
    if len < 1e-4 {
        return target;
    }
    let angle = delta.y.atan2(delta.x);
    let step = step_deg.to_radians();
    let snapped = (angle / step).round() * step;
    anchor + Vec2::new(snapped.cos(), snapped.sin()) * len
}

type FenceRebuildItem<'a> = (
    Entity,
    &'a ObjectId,
    &'a FencePath,
    Option<&'a Mesh3d>,
    Option<&'a MeshMaterial3d<StandardMaterial>>,
    Option<&'a OriginalMaterial>,
    Option<&'a Children>,
);

/// Regenerates procedural meshes and shared library-asset piece children ONLY
/// for [`FencePath`] entities that changed (or whose referenced library asset
/// newly finished loading).
#[allow(clippy::too_many_arguments)]
pub fn rebuild_paths(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    assets: Option<Res<FenceAssets>>,
    mut library: Option<ResMut<Library>>,
    mut last_lib_gen: Local<u64>,
    mut rebuilds: ResMut<FencePathRebuilds>,
    changed: Query<FenceRebuildItem, Changed<FencePath>>,
    all_paths: Query<FenceRebuildItem>,
    piece_meshes: Query<(), With<PathPieceMesh>>,
) {
    // Request background loading for any catalog asset referenced by any fence.
    let lib_gen = if let Some(lib) = library.as_deref_mut() {
        for (_, _, path, _, _, _, _) in &all_paths {
            for asset_path in path.assets.iter() {
                lib.request_load(asset_path);
            }
        }
        lib.ready_generation()
    } else {
        0
    };
    let lib_updated = lib_gen != *last_lib_gen;
    *last_lib_gen = lib_gen;

    let mut to_rebuild: Vec<Entity> = changed.iter().map(|(e, ..)| e).collect();
    if lib_updated {
        for (entity, _, path, ..) in &all_paths {
            if path.assets.any_assigned() && !to_rebuild.contains(&entity) {
                to_rebuild.push(entity);
            }
        }
    }
    if to_rebuild.is_empty() {
        return;
    }

    rebuilds.last.clear();
    let default_mat = assets.as_ref().map(|a| a.material.clone());

    for entity in to_rebuild {
        let Ok((_, id, path, existing_mesh, existing_mat, original_mat, children)) =
            all_paths.get(entity)
        else {
            continue;
        };

        // Remove old generated library-asset piece children for THIS path only.
        if let Some(children) = children {
            for child in children.iter() {
                if piece_meshes.contains(child) {
                    commands.entity(child).despawn();
                }
            }
        }

        let layout = PathLayout::compute(path);
        let resolved: HashMap<PieceKind, ReusableAsset> = if let Some(lib) = library.as_deref() {
            [
                PieceKind::Post,
                PieceKind::Panel,
                PieceKind::Corner,
                PieceKind::End,
            ]
            .into_iter()
            .filter_map(|kind| {
                let asset_path = path.assets.for_kind(kind)?;
                let reusable = lib.reusable(asset_path)?;
                Some((kind, reusable))
            })
            .collect()
        } else {
            HashMap::new()
        };

        let proc_data = procedural_mesh(path, &layout, |k| resolved.contains_key(&k));
        if proc_data.positions.is_empty() {
            if existing_mesh.is_some() {
                commands.entity(entity).remove::<Mesh3d>();
            }
        } else {
            let built = build_mesh(proc_data);
            if let Some(handle) = existing_mesh {
                if let Some(mut slot) = meshes.get_mut(&handle.0) {
                    *slot = built;
                } else {
                    commands.entity(entity).insert(Mesh3d(meshes.add(built)));
                }
            } else {
                commands.entity(entity).insert(Mesh3d(meshes.add(built)));
            }
            if existing_mat.is_none()
                && original_mat.is_none()
                && let Some(mat) = &default_mat
            {
                commands.entity(entity).insert(MeshMaterial3d(mat.clone()));
            }
        }

        // Spawn shared library-asset piece children (reusing Library handles,
        // never copying mesh data).
        for placement in &layout.placements {
            let Some(asset) = resolved.get(&placement.kind) else {
                continue;
            };
            let scale = if placement.kind == PieceKind::Panel {
                Vec3::new(
                    (placement.span / asset.span_x.max(0.05)).max(0.05),
                    1.0,
                    1.0,
                )
            } else {
                Vec3::ONE
            };
            let piece_matrix = Transform {
                translation: placement.position,
                rotation: rotation_along(placement.direction),
                scale,
            }
            .to_matrix();
            for part in &asset.parts {
                let local = Transform::from_matrix(piece_matrix * part.transform.to_matrix());
                commands.spawn((
                    PathPieceMesh,
                    ChildOf(entity),
                    Name::new(format!("{:?}", placement.kind)),
                    local,
                    Visibility::Inherited,
                    Mesh3d(part.mesh.clone()),
                    MeshMaterial3d(part.material.clone()),
                ));
            }
        }

        rebuilds.count += 1;
        rebuilds.last.push(*id);
    }
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn draw_fence_tool(
    mut commands: Commands,
    mouse: Res<ButtonInput<MouseButton>>,
    keys: Res<ButtonInput<KeyCode>>,
    egui_input: Res<EguiWantsInput>,
    region: Res<ViewportRegion>,
    view: Res<State<ViewMode>>,
    mut tool: ResMut<EditorTool>,
    mut draw: ResMut<FenceDraw>,
    defaults: Res<FenceDefaults>,
    (snapping, mut history, mut ids, mut history_requests): (
        Res<Snapping>,
        ResMut<History>,
        ResMut<ObjectIds>,
        MessageReader<HistoryRequest>,
    ),
    (selected, mut counter): (Query<Entity, With<Selected>>, ResMut<SelectionCounter>),
    window: Single<&Window, With<PrimaryWindow>>,
    camera: Single<(&Camera, &GlobalTransform), With<ViewportCamera>>,
    (walls, fences): (Query<(&ObjectId, &Wall)>, Query<(&ObjectId, &FencePath)>),
) {
    let typing = egui_input.wants_any_keyboard_input();
    let ctrl = keys.any_pressed([KeyCode::ControlLeft, KeyCode::ControlRight]);
    if keys.just_pressed(KeyCode::KeyP) && !typing && !ctrl && *tool != EditorTool::Edge {
        *tool = if *tool == EditorTool::Fence {
            EditorTool::Select
        } else {
            EditorTool::Fence
        };
    }

    if *tool != EditorTool::Fence {
        draw.reset();
        draw.hover = None;
        return;
    }

    if history_requests.read().count() > 0 {
        draw.reset();
    }

    if std::mem::take(&mut draw.cancel_requested) {
        draw.reset();
    }

    if keys.just_pressed(KeyCode::Escape) && !typing {
        if draw.drawing() {
            draw.reset();
        } else {
            *tool = EditorTool::Select;
        }
        return;
    }

    // Helper to commit the current draft path.
    let mut commit = |points: Vec<Vec2>, closed: bool| {
        if points.len() < 2 {
            return;
        }
        let fence = FencePath {
            level: defaults.level,
            elevation: defaults.elevation,
            points,
            closed,
            style: defaults.style,
            height: defaults.height,
            spacing: defaults.spacing,
            assets: defaults.assets.clone(),
        };
        if PathLayout::compute(&fence).segments.is_empty() {
            return;
        }
        let id = ids.next();
        let snap = ObjectSnapshot {
            id,
            name: Some(Name::new(format!("Fence {}", id.0))),
            transform: Transform::IDENTITY,
            fence: Some(fence),
            ..default()
        };
        for e in &selected {
            commands.entity(e).remove::<Selected>();
        }
        let mut spawned = HashMap::new();
        let existing = HashMap::new();
        let entity = history::spawn_snapshot(&mut commands, &snap, &mut spawned, &existing);
        commands.entity(entity).insert(counter.next());
        history.record(Transaction::new(
            "Draw fence path",
            vec![Change::Create(vec![snap])],
        ));
    };

    let finish_now = std::mem::take(&mut draw.commit_requested)
        || (!typing && keys.any_just_pressed([KeyCode::Enter, KeyCode::NumpadEnter]));
    if finish_now && draw.points.len() >= 2 {
        let pts = std::mem::take(&mut draw.points);
        let closed = defaults.closed && pts.len() >= 3;
        commit(pts, closed);
        draw.reset();
        return;
    }

    // Right-click commits an active path (when not orbiting with RMB hold).
    if mouse.just_pressed(MouseButton::Right)
        && draw.points.len() >= 2
        && !egui_input.wants_any_pointer_input()
    {
        let pts = std::mem::take(&mut draw.points);
        let closed = defaults.closed && pts.len() >= 3;
        commit(pts, closed);
        draw.reset();
        return;
    }

    draw.available = matches!(*view.get(), ViewMode::Perspective | ViewMode::Top);
    draw.hover = None;
    draw.close_hover = false;
    if !draw.available || egui_input.wants_any_pointer_input() {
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
    let (camera, camera_transform) = *camera;
    let Ok(ray) = camera.viewport_to_world(camera_transform, cursor) else {
        return;
    };
    let Some(mut raw) = plan_hit(ray, defaults.elevation) else {
        return;
    };

    let bypass = snapping::bypass_held(&keys);
    let shift = keys.any_pressed([KeyCode::ShiftLeft, KeyCode::ShiftRight]);
    if shift && let Some(&anchor) = draw.points.last() {
        let step_deg = snapping.rotate_step().unwrap_or(15.0);
        raw = constrain_angle(anchor, raw, step_deg);
    }

    let project = |p: Vec3| camera.world_to_viewport(camera_transform, p).ok();
    let wall_list: Vec<_> = walls.iter().map(|(id, w)| (*id, *w)).collect();
    let fence_list: Vec<_> = fences.iter().collect();

    // Check close-to-start snap when 3+ points are placed.
    let (snapped, kind) = if !bypass
        && draw.points.len() >= 3
        && let Some(start_px) = project(plan_to_world(draw.points[0], defaults.elevation))
        && start_px.distance(cursor) <= CLOSE_SNAP_PX
    {
        draw.close_hover = true;
        (draw.points[0], SnapKind::Endpoint)
    } else {
        snap_fence_point(
            raw,
            cursor,
            project,
            &wall_list,
            &fence_list,
            None,
            snapping.translate_step(),
            bypass,
        )
    };
    draw.hover = Some((snapped, kind));

    // Support both click-to-place and click-drag-to-place.
    if mouse.just_pressed(MouseButton::Left) {
        draw.press = Some(cursor);
        draw.dragged = false;
        if draw.close_hover && draw.points.len() >= 3 {
            let pts = std::mem::take(&mut draw.points);
            commit(pts, true);
            draw.reset();
            return;
        }
        if draw
            .points
            .last()
            .is_none_or(|prev| prev.distance(snapped) > MIN_SEGMENT)
        {
            draw.points.push(snapped);
        }
    } else if mouse.pressed(MouseButton::Left)
        && let Some(press) = draw.press
        && press.distance(cursor) > DRAG_THRESHOLD_PX
    {
        draw.dragged = true;
    } else if mouse.just_released(MouseButton::Left) {
        if draw.dragged {
            if draw.close_hover && draw.points.len() >= 3 {
                let pts = std::mem::take(&mut draw.points);
                commit(pts, true);
                draw.reset();
                return;
            }
            if draw
                .points
                .last()
                .is_none_or(|prev| prev.distance(snapped) > MIN_SEGMENT)
            {
                draw.points.push(snapped);
            }
        }
        draw.press = None;
        draw.dragged = false;
    }
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn edit_fence_handles(
    mouse: Res<ButtonInput<MouseButton>>,
    keys: Res<ButtonInput<KeyCode>>,
    egui_input: Res<EguiWantsInput>,
    region: Res<ViewportRegion>,
    tool: Res<EditorTool>,
    draw: Res<FenceDraw>,
    snapping: Res<Snapping>,
    mut state: ResMut<FenceHandleState>,
    mut gizmo: ResMut<GizmoInteraction>,
    mut history: ResMut<History>,
    window: Single<&Window, With<PrimaryWindow>>,
    camera: Single<(&Camera, &GlobalTransform), With<ViewportCamera>>,
    walls: Query<(&ObjectId, &Wall)>,
    mut fences: Query<(Entity, &ObjectId, &mut FencePath, Has<Selected>)>,
) {
    let (camera, camera_transform) = *camera;
    let cursor = window.cursor_position();
    let project = |p: Vec3| camera.world_to_viewport(camera_transform, p).ok();

    if let Some(drag) = state.drag.take() {
        if keys.just_pressed(KeyCode::Escape) {
            if let Ok((_, _, mut fence, _)) = fences.get_mut(drag.entity) {
                *fence = drag.before;
            }
            gizmo.other_drag = false;
            return;
        }
        if !mouse.pressed(MouseButton::Left) {
            if let Ok((_, _, fence, _)) = fences.get(drag.entity)
                && *fence != drag.before
            {
                history.record(Transaction::new(
                    "Move fence point",
                    vec![Change::FencePath {
                        id: drag.id,
                        before: drag.before,
                        after: fence.clone(),
                    }],
                ));
            }
            gizmo.other_drag = false;
            return;
        }
        if let Some(cursor) = cursor
            && let Ok(ray) = camera.viewport_to_world(camera_transform, cursor)
            && let Some(hit) = plan_hit(ray, drag.before.elevation)
        {
            let raw = hit + drag.offset;
            let bypass = snapping::bypass_held(&keys);
            let wall_list: Vec<_> = walls.iter().map(|(id, w)| (*id, *w)).collect();
            let fence_list: Vec<(ObjectId, FencePath)> = fences
                .iter()
                .map(|(_, id, f, _)| (*id, f.clone()))
                .collect();
            let fence_refs: Vec<(&ObjectId, &FencePath)> =
                fence_list.iter().map(|(id, f)| (id, f)).collect();
            let (snapped, _) = snap_fence_point(
                raw,
                cursor,
                project,
                &wall_list,
                &fence_refs,
                Some((drag.id, drag.index)),
                snapping.translate_step(),
                bypass,
            );
            if let Ok((_, _, mut fence, _)) = fences.get_mut(drag.entity) {
                fence.move_point(drag.index, snapped);
            }
        }
        state.drag = Some(drag);
        gizmo.other_drag = true;
        gizmo.other_hover = false;
        return;
    }

    state.hovered_point = None;
    state.hovered_mid = None;
    let usable = (*tool == EditorTool::Select || (*tool == EditorTool::Fence && !draw.drawing()))
        && !egui_input.wants_any_pointer_input()
        && !gizmo.is_dragging();
    if !usable {
        return;
    }
    let Some(cursor) = cursor else {
        return;
    };
    if !region
        .0
        .is_some_and(|r| r.as_rect().contains(cursor * window.scale_factor()))
    {
        return;
    }

    // 1. Check control-point handles on selected fence paths.
    let mut best_pt: Option<(f32, Entity, ObjectId, usize, Vec2, f32)> = None;
    for (entity, id, fence, selected) in &fences {
        if !selected {
            continue;
        }
        for (i, &p) in fence.points.iter().enumerate() {
            let world = plan_to_world(p, fence.elevation);
            if let Some(screen) = project(world) {
                let d = screen.distance(cursor);
                if d <= HIT_PX && best_pt.is_none_or(|b| d < b.0) {
                    best_pt = Some((d, entity, *id, i, p, fence.elevation));
                }
            }
        }
    }

    if let Some((_, entity, id, index, point, elevation)) = best_pt {
        state.hovered_point = Some((entity, id, index));
        gizmo.other_hover = true;
        // Left-click starts moving this control point.
        if mouse.just_pressed(MouseButton::Left)
            && let Ok(ray) = camera.viewport_to_world(camera_transform, cursor)
            && let Some(hit) = plan_hit(ray, elevation)
            && let Ok((_, _, fence, _)) = fences.get(entity)
        {
            state.drag = Some(FencePointDrag {
                entity,
                id,
                index,
                before: fence.clone(),
                offset: point - hit,
            });
            gizmo.other_drag = true;
            return;
        }
        // Right-click deletes the hovered control point (when > 2 remain).
        if mouse.just_pressed(MouseButton::Right)
            && let Ok((_, _, mut fence, _)) = fences.get_mut(entity)
            && fence.points.len() > 2
        {
            let before = fence.clone();
            if fence.remove_point(index).is_some() {
                let after = fence.clone();
                history.record(Transaction::new(
                    "Delete fence point",
                    vec![Change::FencePath { id, before, after }],
                ));
            }
        }
        return;
    }

    // 2. Check segment midpoint handles for inserting a new control point.
    let mut best_mid: Option<(f32, Entity, ObjectId, usize)> = None;
    for (entity, id, fence, selected) in &fences {
        if !selected {
            continue;
        }
        for seg in 0..fence.raw_segment_count() {
            let Some((a, b)) = fence.raw_segment(seg) else {
                continue;
            };
            if a.distance(b) < 0.2 {
                continue;
            }
            let mid = a.midpoint(b);
            if let Some(screen) = project(plan_to_world(mid, fence.elevation)) {
                let d = screen.distance(cursor);
                if d <= HIT_PX && best_mid.is_none_or(|b| d < b.0) {
                    best_mid = Some((d, entity, *id, seg));
                }
            }
        }
    }

    if let Some((_, entity, id, seg)) = best_mid {
        state.hovered_mid = Some((entity, id, seg));
        gizmo.other_hover = true;
        if mouse.just_pressed(MouseButton::Left)
            && let Ok((_, _, mut fence, _)) = fences.get_mut(entity)
        {
            let before = fence.clone();
            if fence.insert_on_segment(seg, 0.5).is_some() {
                let after = fence.clone();
                history.record(Transaction::new(
                    "Insert fence point",
                    vec![Change::FencePath { id, before, after }],
                ));
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_fence_gizmos(
    mut gizmos: Gizmos<FenceGizmos>,
    tool: Res<EditorTool>,
    draw: Res<FenceDraw>,
    defaults: Res<FenceDefaults>,
    state: Res<FenceHandleState>,
    capture: Res<Capture>,
    camera: Single<(&Camera, &GlobalTransform), With<ViewportCamera>>,
    fences: Query<(Entity, &FencePath, Has<Selected>)>,
    mut ghosts: ResMut<crate::ghost::Ghosts>,
) {
    if capture.hiding() {
        return;
    }
    let (camera, camera_transform) = *camera;
    let world_radius = |pos: Vec3, px: f32| -> f32 {
        let Ok(screen) = camera.world_to_viewport(camera_transform, pos) else {
            return 0.08;
        };
        let Ok(r0) = camera.viewport_to_world(camera_transform, screen) else {
            return 0.08;
        };
        let Ok(r1) = camera.viewport_to_world(camera_transform, screen + Vec2::X * px) else {
            return 0.08;
        };
        let dist = camera_transform.translation().distance(pos);
        r0.get_point(dist).distance(r1.get_point(dist))
    };

    // 1. Live draft path preview when Fence tool is active.
    if *tool == EditorTool::Fence {
        let y = defaults.elevation + 0.02;
        let line_color = Color::srgb(0.32, 0.78, 0.98);
        let tick_color = Color::srgba(0.95, 0.85, 0.35, 0.9);
        let mut preview_pts = draw.points.clone();
        if let Some((h, kind)) = draw.hover {
            let color = match kind {
                SnapKind::Endpoint => Color::srgb(1.0, 0.78, 0.2),
                SnapKind::Line => Color::srgb(0.35, 0.85, 1.0),
                SnapKind::Grid => Color::srgb(0.9, 0.95, 1.0),
                SnapKind::Free => Color::srgba(0.85, 0.85, 0.85, 0.8),
            };
            let pos = plan_to_world(h, y);
            let r = world_radius(pos, if draw.close_hover { 10.0 } else { 6.0 });
            gizmos.circle(
                Isometry3d::new(pos, Quat::from_rotation_x(std::f32::consts::FRAC_PI_2)),
                r,
                color,
            );
            if preview_pts
                .last()
                .is_none_or(|p| p.distance(h) > MIN_SEGMENT)
            {
                preview_pts.push(h);
            }
        }
        if preview_pts.len() >= 2 {
            let preview_fence = FencePath {
                level: defaults.level,
                elevation: defaults.elevation,
                points: preview_pts,
                closed: draw.close_hover,
                style: defaults.style,
                height: defaults.height,
                spacing: defaults.spacing,
                assets: PathAssets::default(),
            };
            let layout = PathLayout::compute(&preview_fence);
            let meets = draw.close_hover
                || draw
                    .hover
                    .is_some_and(|(_, k)| matches!(k, SnapKind::Endpoint | SnapKind::Line));
            let fit = if meets {
                crate::ghost::Fit::Snapped
            } else {
                crate::ghost::Fit::Ready
            };
            ghosts.show_made("fence", fit, &preview_fence, default(), || {
                build_mesh(procedural_mesh(&preview_fence, &layout, |_| false))
            });
            for seg in &layout.segments {
                gizmos.line(plan_to_world(seg.a, y), plan_to_world(seg.b, y), line_color);
            }
            for placement in &layout.placements {
                if placement.kind != PieceKind::Panel {
                    let p = placement.position + Vec3::Y * 0.02;
                    let r = world_radius(p, 4.0);
                    let col = match placement.kind {
                        PieceKind::End => Color::srgb(1.0, 0.55, 0.25),
                        PieceKind::Corner => Color::srgb(1.0, 0.82, 0.25),
                        _ => tick_color,
                    };
                    gizmos.circle(
                        Isometry3d::new(p, Quat::from_rotation_x(std::f32::consts::FRAC_PI_2)),
                        r,
                        col,
                    );
                }
            }
        }
    }

    // 2. Control-point and midpoint handles on selected fence paths.
    for (entity, fence, selected) in &fences {
        if !selected {
            continue;
        }
        let y = fence.elevation + 0.02;
        for seg in 0..fence.raw_segment_count() {
            let Some((a, b)) = fence.raw_segment(seg) else {
                continue;
            };
            gizmos.line(
                plan_to_world(a, y),
                plan_to_world(b, y),
                Color::srgba(0.32, 0.78, 0.98, 0.85),
            );
            if a.distance(b) >= 0.2 {
                let mid = plan_to_world(a.midpoint(b), y);
                let hovered = state
                    .hovered_mid
                    .is_some_and(|(e, _, s)| e == entity && s == seg);
                let r = world_radius(mid, if hovered { 6.5 } else { 4.2 });
                let col = if hovered {
                    Color::srgb(0.35, 1.0, 0.55)
                } else {
                    Color::srgba(0.65, 0.9, 1.0, 0.65)
                };
                gizmos.line(mid - Vec3::X * r, mid + Vec3::X * r, col);
                gizmos.line(mid - Vec3::Z * r, mid + Vec3::Z * r, col);
            }
        }
        for (i, &p) in fence.points.iter().enumerate() {
            let pos = plan_to_world(p, y);
            let active = state
                .drag
                .as_ref()
                .is_some_and(|d| d.entity == entity && d.index == i)
                || state
                    .hovered_point
                    .is_some_and(|(e, _, idx)| e == entity && idx == i);
            let r = world_radius(pos, if active { HANDLE_PX + 2.0 } else { HANDLE_PX });
            let col = if active {
                Color::srgb(1.0, 0.82, 0.22)
            } else {
                Color::srgb(0.95, 0.98, 1.0)
            };
            gizmos.circle(
                Isometry3d::new(pos, Quat::from_rotation_x(std::f32::consts::FRAC_PI_2)),
                r,
                col,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history::{HistoryPlugin, HistoryRequest};
    use crate::walls::geometry::tests::assert_manifold;

    fn test_app() -> App {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .init_resource::<Assets<Mesh>>()
            .init_resource::<Assets<StandardMaterial>>()
            .init_resource::<ObjectIds>()
            .init_resource::<SelectionCounter>()
            .init_resource::<crate::gizmo::GizmoInteraction>()
            .init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<ButtonInput<MouseButton>>()
            .init_resource::<bevy_egui::input::EguiWantsInput>()
            .init_resource::<Library>()
            .init_resource::<FencePathRebuilds>()
            .add_plugins(HistoryPlugin)
            .add_systems(Startup, create_assets)
            .add_systems(PostUpdate, rebuild_paths);
        app.update();
        app
    }

    #[test]
    fn modular_spacing_fits_segments_evenly_and_orients_pieces() {
        let fence = FencePath {
            points: vec![Vec2::new(0.0, 0.0), Vec2::new(5.0, 0.0)],
            spacing: 1.5,
            elevation: 0.5,
            ..default()
        };
        let layout = PathLayout::compute(&fence);
        assert_eq!(layout.segments.len(), 1);
        assert!((layout.total_length - 5.0).abs() < 1e-5);

        // 5.0 / 1.5 = 3.33 -> rounds to 3 equal bays of 5/3 m, with 2 intermediate posts.
        let posts: Vec<_> = layout
            .placements
            .iter()
            .filter(|p| p.kind == PieceKind::Post)
            .collect();
        let panels: Vec<_> = layout
            .placements
            .iter()
            .filter(|p| p.kind == PieceKind::Panel)
            .collect();
        assert_eq!(posts.len(), 2);
        assert_eq!(panels.len(), 3);
        let expected_bay = 5.0 / 3.0;
        for (k, post) in posts.iter().enumerate() {
            let expected_x = expected_bay * (k + 1) as f32;
            assert!((post.position.x - expected_x).abs() < 1e-4);
            assert!((post.position.y - 0.5).abs() < 1e-5);
            assert!((post.direction - Vec2::X).length() < 1e-5);
        }
        for (k, panel) in panels.iter().enumerate() {
            let expected_mid = expected_bay * (k as f32 + 0.5);
            assert!((panel.position.x - expected_mid).abs() < 1e-4);
            assert!((panel.span - expected_bay).abs() < 1e-4);
            let rotated_x = rotation_along(panel.direction) * Vec3::X;
            assert!((rotated_x - Vec3::X).length() < 1e-5);
        }

        // Verify orientation along an angled segment (+Z direction).
        let angled = FencePath {
            points: vec![Vec2::new(0.0, 0.0), Vec2::new(0.0, 4.0)],
            spacing: 2.0,
            ..default()
        };
        let layout_z = PathLayout::compute(&angled);
        let panel_z = layout_z
            .placements
            .iter()
            .find(|p| p.kind == PieceKind::Panel)
            .unwrap();
        let rotated_x = rotation_along(panel_z.direction) * Vec3::X;
        assert!(
            (rotated_x - Vec3::Z).length() < 1e-5,
            "local +X should align with +Z, got {rotated_x:?}"
        );
    }

    #[test]
    fn corners_at_bends_and_end_pieces_at_open_terminals() {
        // Open L-shape with a collinear midpoint on the first run and a 90° bend.
        let open = FencePath {
            points: vec![
                Vec2::new(0.0, 0.0),
                Vec2::new(2.0, 0.0),
                Vec2::new(4.0, 0.0),
                Vec2::new(4.0, 4.0),
            ],
            closed: false,
            spacing: 2.0,
            ..default()
        };
        let layout = PathLayout::compute(&open);
        let ends: Vec<_> = layout
            .placements
            .iter()
            .filter(|p| p.kind == PieceKind::End)
            .collect();
        let corners: Vec<_> = layout
            .placements
            .iter()
            .filter(|p| p.kind == PieceKind::Corner)
            .collect();
        assert_eq!(ends.len(), 2, "open path must have 2 end pieces");
        assert!((ends[0].position - Vec3::new(0.0, 0.0, 0.0)).length() < 1e-5);
        assert!((ends[0].direction - Vec2::X).length() < 1e-5);
        assert!((ends[1].position - Vec3::new(4.0, 0.0, 4.0)).length() < 1e-5);
        assert!((ends[1].direction - Vec2::NEG_Y).length() < 1e-5);

        // Only the 90° bend at (4, 0) is a corner; the collinear point (2, 0) is a Post.
        assert_eq!(corners.len(), 1);
        assert!((corners[0].position - Vec3::new(4.0, 0.0, 0.0)).length() < 1e-5);
        let expected_bisector = Vec2::new(1.0, 1.0).normalize();
        assert!((corners[0].direction - expected_bisector).length() < 1e-4);
        assert!(
            layout
                .placements
                .iter()
                .any(|p| p.kind == PieceKind::Post && (p.position.x - 2.0).abs() < 1e-4),
            "collinear interior vertex should be a Post, not a Corner"
        );

        // Closed rectangle: 0 end pieces, 4 corner pieces.
        let closed = FencePath {
            points: vec![
                Vec2::new(0.0, 0.0),
                Vec2::new(4.0, 0.0),
                Vec2::new(4.0, 3.0),
                Vec2::new(0.0, 3.0),
            ],
            closed: true,
            spacing: 2.0,
            ..default()
        };
        let closed_layout = PathLayout::compute(&closed);
        assert!(closed_layout.closed);
        assert_eq!(
            closed_layout
                .placements
                .iter()
                .filter(|p| p.kind == PieceKind::End)
                .count(),
            0
        );
        assert_eq!(
            closed_layout
                .placements
                .iter()
                .filter(|p| p.kind == PieceKind::Corner)
                .count(),
            4
        );
    }

    #[test]
    fn invalid_paths_handled_safely_and_procedural_meshes_are_closed() {
        // 0 points, 1 point, zero-length segment, non-finite coordinates.
        let empty = FencePath {
            points: vec![],
            ..default()
        };
        assert!(PathLayout::compute(&empty).placements.is_empty());

        let single = FencePath {
            points: vec![Vec2::new(1.0, 2.0)],
            ..default()
        };
        assert!(PathLayout::compute(&single).placements.is_empty());

        let zero_len = FencePath {
            points: vec![Vec2::new(1.0, 1.0), Vec2::new(1.0, 1.0)],
            ..default()
        };
        let zero_layout = PathLayout::compute(&zero_len);
        assert!(zero_layout.placements.is_empty());
        assert!(
            procedural_mesh(&zero_len, &zero_layout, |_| false)
                .positions
                .is_empty()
        );

        let mixed = FencePath {
            points: vec![
                Vec2::new(0.0, 0.0),
                Vec2::new(0.0, 0.0),
                Vec2::new(f32::NAN, 1.0),
                Vec2::new(3.0, 0.0),
            ],
            spacing: 1.5,
            ..default()
        };
        let mixed_layout = PathLayout::compute(&mixed);
        assert_eq!(mixed_layout.segments.len(), 1);
        assert!((mixed_layout.total_length - 3.0).abs() < 1e-5);

        // Two-point closed path degrades safely to an open single-segment path.
        let two_closed = FencePath {
            points: vec![Vec2::ZERO, Vec2::new(2.0, 0.0)],
            closed: true,
            ..default()
        };
        let two_layout = PathLayout::compute(&two_closed);
        assert!(!two_layout.closed);
        assert_eq!(two_layout.segments.len(), 1);

        // Every RailStyle produces closed, outward-facing manifold geometry.
        let l_shape = FencePath {
            points: vec![
                Vec2::new(0.0, 0.0),
                Vec2::new(3.6, 0.0),
                Vec2::new(3.6, 2.4),
            ],
            spacing: 1.8,
            ..default()
        };
        let l_layout = PathLayout::compute(&l_shape);
        for style in RailStyle::ALL {
            let f = FencePath {
                style,
                ..l_shape.clone()
            };
            assert!(
                !procedural_mesh(&f, &l_layout, |_| false)
                    .positions
                    .is_empty()
            );
            for solid in procedural_solids(&f, &l_layout, |_| false) {
                let mut mesh = MeshData::default();
                crate::solid::push(&mut mesh, &solid);
                assert_manifold(&[mesh]);
            }
        }
    }

    #[test]
    fn fence_parts_are_closed_and_clear_of_each_other() {
        use crate::solid::check::{Report, of_solid};
        let turn = |deg: f32| {
            vec![
                Vec2::ZERO,
                Vec2::X * 3.6,
                Vec2::X * 3.6 + Vec2::from_angle(deg.to_radians()) * 2.4,
            ]
        };
        let square = vec![Vec2::ZERO, Vec2::X * 3., Vec2::new(3., 2.), Vec2::Y * 2.];
        let cases = [
            ("straight", vec![Vec2::ZERO, Vec2::X * 4.], false),
            ("right", turn(90.), false),
            ("acute", turn(145.), false),
            ("very acute", turn(160.), false),
            ("obtuse", turn(40.), false),
            ("slight bend", turn(10.), false),
            ("closed", square, true),
            (
                "short bay",
                vec![Vec2::ZERO, Vec2::X * 0.4, Vec2::new(0.4, 2.)],
                false,
            ),
        ];
        let mut report = Report::default();
        for style in RailStyle::ALL {
            for (name, points, closed) in &cases {
                let fence = FencePath {
                    points: points.clone(),
                    closed: *closed,
                    style,
                    elevation: 1.5,
                    ..default()
                };
                let layout = PathLayout::compute(&fence);
                let parts: Vec<_> = procedural_solids(&fence, &layout, |_| false)
                    .iter()
                    .map(of_solid)
                    .collect();
                report.add(format!("{name} {style:?}"), &parts, true);
            }
        }
        report.finish();
    }

    #[test]
    fn control_point_edits_regenerate_only_affected_path_and_undo_redo() {
        let mut app = test_app();

        let id_a = app.world_mut().resource_mut::<ObjectIds>().next();
        let id_b = app.world_mut().resource_mut::<ObjectIds>().next();
        let fence_a = FencePath {
            points: vec![Vec2::new(0.0, 0.0), Vec2::new(4.0, 0.0)],
            spacing: 2.0,
            ..default()
        };
        let fence_b = FencePath {
            points: vec![Vec2::new(0.0, 5.0), Vec2::new(4.0, 5.0)],
            spacing: 2.0,
            ..default()
        };
        let entity_a = app
            .world_mut()
            .spawn((
                id_a,
                Transform::IDENTITY,
                Visibility::Inherited,
                fence_a.clone(),
            ))
            .id();
        let entity_b = app
            .world_mut()
            .spawn((
                id_b,
                Transform::IDENTITY,
                Visibility::Inherited,
                fence_b.clone(),
            ))
            .id();
        app.update();

        assert_eq!(app.world().resource::<FencePathRebuilds>().count, 2);
        assert!(app.world().get::<Mesh3d>(entity_a).is_some());
        assert!(app.world().get::<Mesh3d>(entity_b).is_some());

        // 1. Insert a control point on path A's segment -> ONLY path A regenerates.
        let before_insert = app.world().get::<FencePath>(entity_a).unwrap().clone();
        let mut after_insert = before_insert.clone();
        assert_eq!(after_insert.insert_on_segment(0, 0.5), Some(1));
        assert!(after_insert.move_point(1, Vec2::new(2.0, 2.0)));
        *app.world_mut().get_mut::<FencePath>(entity_a).unwrap() = after_insert.clone();
        app.world_mut()
            .resource_mut::<History>()
            .record(Transaction::new(
                "Insert fence point",
                vec![Change::FencePath {
                    id: id_a,
                    before: before_insert.clone(),
                    after: after_insert.clone(),
                }],
            ));
        app.update();

        let rebuilds = app.world().resource::<FencePathRebuilds>();
        assert_eq!(rebuilds.count, 3, "only path A should rebuild");
        assert_eq!(rebuilds.last, vec![id_a]);
        assert_eq!(
            app.world().get::<FencePath>(entity_a).unwrap().points.len(),
            3
        );
        assert_eq!(
            *app.world().get::<FencePath>(entity_b).unwrap(),
            fence_b,
            "path B must remain untouched"
        );

        // 2. Delete the inserted control point -> ONLY path A regenerates.
        let mut after_delete = after_insert.clone();
        assert!(after_delete.remove_point(1).is_some());
        *app.world_mut().get_mut::<FencePath>(entity_a).unwrap() = after_delete.clone();
        app.world_mut()
            .resource_mut::<History>()
            .record(Transaction::new(
                "Delete fence point",
                vec![Change::FencePath {
                    id: id_a,
                    before: after_insert.clone(),
                    after: after_delete.clone(),
                }],
            ));
        app.update();
        assert_eq!(app.world().resource::<FencePathRebuilds>().count, 4);
        assert_eq!(app.world().resource::<FencePathRebuilds>().last, vec![id_a]);
        assert_eq!(
            app.world().get::<FencePath>(entity_a).unwrap().points.len(),
            2
        );

        // 3. Undo delete -> restores 3-point bent path and regenerates ONLY path A.
        app.world_mut().write_message(HistoryRequest::Undo);
        app.update();
        assert_eq!(
            *app.world().get::<FencePath>(entity_a).unwrap(),
            after_insert
        );
        assert_eq!(app.world().resource::<FencePathRebuilds>().last, vec![id_a]);

        // 4. Undo insert -> restores original 2-point straight path.
        app.world_mut().write_message(HistoryRequest::Undo);
        app.update();
        assert_eq!(
            *app.world().get::<FencePath>(entity_a).unwrap(),
            before_insert
        );

        // 5. Redo insert -> brings back 3-point bent path.
        app.world_mut().write_message(HistoryRequest::Redo);
        app.update();
        assert_eq!(
            *app.world().get::<FencePath>(entity_a).unwrap(),
            after_insert
        );
    }

    #[test]
    fn library_asset_pieces_reuse_shared_mesh_handles() {
        let mut app = test_app();

        let post_mesh = app
            .world_mut()
            .resource_mut::<Assets<Mesh>>()
            .add(Mesh::from(Cuboid::new(0.1, 1.0, 0.1)));
        let panel_mesh = app
            .world_mut()
            .resource_mut::<Assets<Mesh>>()
            .add(Mesh::from(Cuboid::new(2.0, 0.9, 0.05)));
        let shared_mat = app
            .world_mut()
            .resource_mut::<Assets<StandardMaterial>>()
            .add(StandardMaterial::default());

        let post_path = PathBuf::from("fence_post.glb");
        let panel_path = PathBuf::from("fence_panel.glb");
        {
            let mut lib = app.world_mut().resource_mut::<Library>();
            lib.insert_ready_for_test(
                post_path.clone(),
                post_mesh.clone(),
                shared_mat.clone(),
                0.1,
            );
            lib.insert_ready_for_test(
                panel_path.clone(),
                panel_mesh.clone(),
                shared_mat.clone(),
                2.0,
            );
        }

        let id = app.world_mut().resource_mut::<ObjectIds>().next();
        let fence = FencePath {
            points: vec![Vec2::new(0.0, 0.0), Vec2::new(5.0, 0.0)],
            spacing: 1.5, // 3 bays of 5/3 m, 2 intermediate posts
            assets: PathAssets {
                post: Some(post_path),
                panel: Some(panel_path),
                corner: None,
                end: None,
            },
            ..default()
        };
        let entity = app
            .world_mut()
            .spawn((id, Transform::IDENTITY, Visibility::Inherited, fence))
            .id();
        app.update();

        // End pieces remain procedural on the root entity.
        assert!(app.world().get::<Mesh3d>(entity).is_some());

        // Generated child pieces reuse the exact library mesh & material handles
        // without copying mesh assets.
        let mut post_children = 0;
        let mut panel_children = 0;
        let mut q = app.world_mut().query_filtered::<(
            &ChildOf,
            &Mesh3d,
            &MeshMaterial3d<StandardMaterial>,
            &Transform,
        ), With<PathPieceMesh>>();
        for (parent, mesh, mat, transform) in q.iter(app.world()) {
            assert_eq!(parent.parent(), entity);
            assert_eq!(mat.0.id(), shared_mat.id());
            if mesh.0.id() == post_mesh.id() {
                post_children += 1;
            } else if mesh.0.id() == panel_mesh.id() {
                panel_children += 1;
                // Natural span_x = 2.0 m fitted into bay_len = 5/3 m => scale.x = 5/6.
                assert!((transform.scale.x - (5.0 / 6.0)).abs() < 1e-4);
            } else {
                panic!("unexpected mesh handle: not reused from Library");
            }
        }
        assert_eq!(post_children, 2, "expected 2 instanced post pieces");
        assert_eq!(panel_children, 3, "expected 3 instanced panel pieces");
    }
}
