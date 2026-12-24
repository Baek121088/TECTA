//! Wall drawing (Phase 8): press to start, drag and release to place a wall;
//! the chain continues from its end, and each further click places another
//! wall. Esc ends the chain, a second Esc leaves the tool. Points snap to
//! wall endpoints, onto wall lines (T junctions) and to the grid; Shift
//! constrains the angle to the rotation snap step; Ctrl disables snapping.

use bevy::prelude::*;
use bevy::window::PrimaryWindow;
use bevy_egui::input::EguiWantsInput;

use super::{
    SnapKind, Wall, WallInputSystems, build_mesh, geometry, plan_hit, plan_to_world, snap_point,
};
use crate::camera::{ViewportCamera, ViewportRegion};
use crate::ghost::{Fit, GhostStage, Ghosts};
use crate::history::{Change, History, HistoryRequest, ObjectSnapshot, Transaction};
use crate::scene::{ObjectId, ObjectIds};
use crate::snapping::{self, Snapping};
use crate::views::ViewMode;

pub struct WallToolPlugin;

impl Plugin for WallToolPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<EditorTool>()
            .init_resource::<WallDefaults>()
            .init_resource::<WallDraw>()
            .insert_gizmo_config(
                DrawGizmos,
                GizmoConfig {
                    line: GizmoLineConfig {
                        width: 2.5,
                        ..default()
                    },
                    depth_bias: -1.0,
                    ..default()
                },
            )
            .add_systems(Update, draw_walls.in_set(WallInputSystems))
            .add_systems(PostUpdate, (show_preview.before(GhostStage), draw_marker));
    }
}

/// What a left click in the viewport does.
#[derive(Resource, Default, Clone, Copy, PartialEq, Eq, Debug)]
pub enum EditorTool {
    #[default]
    Select,
    Wall,
    /// Select and bevel wall edges.
    Edge,
    /// Draw blocks; push/pull, inset and taper their faces.
    Mass,
    /// Cut windows, doors, niches and oculi into walls.
    Opening,
    /// Dormers, cross gables, chimneys and skylights on roofs.
    RoofPart,
    /// Drag opposite corners to place a parametric roof.
    Roof,
    /// Repeat the selection in a line, a ring or along a wall.
    Array,
    /// Draw and edit parametric fence and railing paths.
    Fence,
    /// Put materials on faces.
    Paint,
    /// Move the points, edges and faces of a shape.
    Shape,
}

/// How new walls are drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WallShape {
    Straight,
    /// Place the two ends, then move to bend and click.
    Arc,
}

/// Settings of newly drawn walls (meters).
#[derive(Resource, Clone, Copy, Debug)]
pub struct WallDefaults {
    pub level: u64,
    pub height: f32,
    pub thickness: f32,
    pub elevation: f32,
    pub shape: WallShape,
    /// Straight pieces per arc.
    pub segments: u32,
    /// Rounded joints between consecutive walls of a chain.
    pub corner_radius: f32,
}

impl Default for WallDefaults {
    fn default() -> Self {
        let wall = Wall::default();
        Self {
            level: 0,
            height: wall.height,
            thickness: wall.thickness,
            elevation: wall.elevation,
            shape: WallShape::Straight,
            segments: wall.segments,
            corner_radius: wall.corner_radius,
        }
    }
}

impl WallDefaults {
    fn wall(&self, start: Vec2, end: Vec2, bulge: f32) -> Wall {
        Wall {
            start,
            end,
            level: self.level,
            height: self.height.max(geometry::MIN_SIZE),
            thickness: self.thickness.max(geometry::MIN_SIZE),
            elevation: self.elevation,
            bulge,
            segments: self.segments.clamp(2, super::MAX_ARC_SEGMENTS),
            corner_radius: self.corner_radius.max(0.0),
            ..Wall::default()
        }
    }
}

/// Drawing state, also read by the status bar.
#[derive(Resource, Default)]
pub struct WallDraw {
    /// Start of the wall being drawn.
    anchor: Option<Vec2>,
    /// Arc mode: the placed end, while the bend is being chosen.
    chord_end: Option<Vec2>,
    /// Bend under the cursor in arc mode.
    bulge: f32,
    /// First point of the chain, to close loops.
    chain_start: Option<Vec2>,
    /// Snapped point under the cursor.
    hover: Option<(Vec2, SnapKind)>,
    /// Drawing is possible in this view.
    pub available: bool,
}

impl WallDraw {
    /// A wall is being drawn: its start is placed.
    pub fn drawing(&self) -> bool {
        self.anchor.is_some()
    }

    /// Length (m), plan angle (degrees) and, for arcs, radius (m) of the
    /// wall being drawn.
    pub fn readout(&self) -> Option<(f32, f32, Option<f32>)> {
        let anchor = self.anchor?;
        let end = self.chord_end.or(self.hover.map(|(p, _)| p))?;
        let d = end - anchor;
        let wall = Wall {
            start: anchor,
            end,
            bulge: if self.chord_end.is_some() {
                self.bulge
            } else {
                0.0
            },
            ..Wall::default()
        };
        let radius = wall.arc().map(|(_, r, _)| r);
        Some((d.length(), (-d.y).atan2(d.x).to_degrees(), radius))
    }

    /// The wall the cursor would place, for the preview.
    fn pending(&self, defaults: &WallDefaults) -> Option<Wall> {
        let anchor = self.anchor?;
        match self.chord_end {
            Some(end) => Some(defaults.wall(anchor, end, self.bulge)),
            None => self.hover.map(|(p, _)| defaults.wall(anchor, p, 0.0)),
        }
    }

    fn reset(&mut self) {
        self.anchor = None;
        self.chord_end = None;
        self.chain_start = None;
    }
}

#[derive(Default, Reflect, GizmoConfigGroup)]
struct DrawGizmos;

#[allow(clippy::too_many_arguments)]
fn draw_walls(
    mut commands: Commands,
    mouse: Res<ButtonInput<MouseButton>>,
    keys: Res<ButtonInput<KeyCode>>,
    egui_input: Res<EguiWantsInput>,
    region: Res<ViewportRegion>,
    view: Res<State<ViewMode>>,
    mut tool: ResMut<EditorTool>,
    mut draw: ResMut<WallDraw>,
    mut last_level: Local<u64>,
    defaults: Res<WallDefaults>,
    (snapping, mut history, mut ids, mut history_requests): (
        Res<Snapping>,
        ResMut<History>,
        ResMut<ObjectIds>,
        MessageReader<HistoryRequest>,
    ),
    window: Single<&Window, With<PrimaryWindow>>,
    camera: Single<(&Camera, &GlobalTransform), With<ViewportCamera>>,
    walls: Query<(&ObjectId, &Wall)>,
    mut ghosts: ResMut<Ghosts>,
) {
    // Undo/redo may remove the wall the chain continues from.
    if history_requests.read().count() > 0 || tool.is_changed() || *last_level != defaults.level {
        *last_level = defaults.level;
        draw.reset();
    }
    draw.hover = None;
    draw.available = matches!(view.get(), ViewMode::Perspective | ViewMode::Top);
    if *tool != EditorTool::Wall {
        return;
    }
    if keys.just_pressed(KeyCode::Escape) && !egui_input.wants_any_keyboard_input() {
        if draw.chord_end.is_some() {
            draw.chord_end = None;
        } else if draw.anchor.is_some() {
            draw.reset();
        } else {
            *tool = EditorTool::Select;
        }
        return;
    }
    if !draw.available {
        draw.reset();
        return;
    }
    let (camera, camera_transform) = *camera;
    let navigating = mouse.any_pressed([MouseButton::Right, MouseButton::Middle]);
    let usable = region.contains_cursor(&window) && !egui_input.wants_any_pointer_input();
    let Some(cursor) = window.cursor_position().filter(|_| usable && !navigating) else {
        return;
    };
    let Some(ray) = camera.viewport_to_world(camera_transform, cursor).ok() else {
        return;
    };
    let Some(raw) = plan_hit(ray, defaults.elevation) else {
        return;
    };

    let scene: Vec<(ObjectId, Wall)> = walls
        .iter()
        .filter(|(_, w)| w.level == defaults.level)
        .map(|(id, w)| (*id, *w))
        .collect();
    let bypass = snapping::bypass_held(&keys);
    let project = |p: Vec3| camera.world_to_viewport(camera_transform, p).ok();
    let grid = snapping.translate_step();
    let (mut point, mut kind) = snap_point(raw, cursor, project, &scene, |_| false, grid, bypass);
    // Shift: constrain the direction to the rotation step, length to the grid.
    let shift = keys.any_pressed([KeyCode::ShiftLeft, KeyCode::ShiftRight]);
    if let (Some(anchor), None, true, false) = (draw.anchor, draw.chord_end, shift, bypass) {
        let step = snapping.rotate_step().unwrap_or(15f32.to_radians());
        let d = raw - anchor;
        let angle = snapping::snap(d.y.atan2(d.x), step);
        let mut length = d.length();
        if let Some(step) = grid {
            length = snapping::snap(length, step);
        }
        point = anchor + Vec2::from_angle(angle) * length;
        kind = SnapKind::Grid;
    }
    draw.hover = Some((point, kind));

    // Arc mode, second step: the cursor's distance from the chord is the bend.
    if let (Some(anchor), Some(end)) = (draw.anchor, draw.chord_end) {
        let chord = defaults.wall(anchor, end, 0.0);
        draw.bulge = super::handles::bent(chord, raw, grid, bypass).bulge;
    }

    if mouse.just_pressed(MouseButton::Left) && draw.anchor.is_none() {
        draw.anchor = Some(point);
        draw.chain_start = Some(point);
    }
    if !mouse.just_released(MouseButton::Left) {
        return;
    }
    let Some(anchor) = draw.anchor else {
        return;
    };
    let (end, bulge) = match draw.chord_end {
        Some(end) => (end, draw.bulge),
        None => (point, 0.0),
    };
    let wall = defaults.wall(anchor, end, bulge);
    if !geometry::is_valid(&wall) {
        // A click without a drag starts a chain.
        return;
    }
    if defaults.shape == WallShape::Arc && draw.chord_end.is_none() {
        // Ends placed: next, choose the bend.
        draw.chord_end = Some(end);
        draw.bulge = 0.0;
        return;
    }
    let id = ids.next();
    let name = Name::new(format!("Wall {}", id.0));
    commands.spawn((name.clone(), id, wall, Transform::default()));
    ghosts.settle("wall");
    history.record(Transaction::new(
        if wall.is_curved() {
            "Draw curved wall"
        } else {
            "Draw wall"
        },
        vec![Change::Create(vec![ObjectSnapshot {
            id,
            name: Some(name),
            transform: Transform::default(),
            mesh: None,
            material: None,
            parent: None,
            wall: Some(wall),
            ..default()
        }])],
    ));
    draw.chord_end = None;
    // Closing the loop ends the chain; otherwise continue from the end.
    if draw.chain_start == Some(end) {
        draw.reset();
    } else {
        draw.anchor = Some(end);
    }
}

/// The wall a click would place, at its real height and thickness.
fn show_preview(
    draw: Res<WallDraw>,
    tool: Res<EditorTool>,
    defaults: Res<WallDefaults>,
    mut ghosts: ResMut<Ghosts>,
) {
    if *tool != EditorTool::Wall {
        return;
    }
    let Some(wall) = draw.pending(&defaults) else {
        return;
    };
    let length = wall.path_length();
    if !geometry::is_valid(&wall) {
        return;
    }
    let meets = draw
        .hover
        .is_some_and(|(_, kind)| matches!(kind, SnapKind::Endpoint | SnapKind::Line));
    let fit = if meets && draw.chord_end.is_none() {
        Fit::Snapped
    } else {
        Fit::Ready
    };
    ghosts.show_made("wall", fit, &wall, Transform::default(), || {
        build_mesh(geometry::mesh(&[(ObjectId(0), wall)], 0))
    });
    ghosts.say(fit, format!("{length:.2} m  ·  {:.2} m high", wall.height));
}

/// Marks the snapped point: green on an endpoint, cyan on a wall line.
fn draw_marker(
    mut gizmos: Gizmos<DrawGizmos>,
    draw: Res<WallDraw>,
    tool: Res<EditorTool>,
    defaults: Res<WallDefaults>,
    camera: Single<(&Camera, &GlobalTransform), With<ViewportCamera>>,
) {
    let (Some((point, kind)), EditorTool::Wall) = (draw.hover, *tool) else {
        return;
    };
    let (camera, camera_transform) = *camera;
    let world = plan_to_world(point, defaults.elevation);
    let Ok(screen) = camera.world_to_viewport(camera_transform, world) else {
        return;
    };
    // Constant 7 px radius on screen.
    let Ok(ray) = camera.viewport_to_world(camera_transform, screen + Vec2::new(7.0, 0.0)) else {
        return;
    };
    let radius = plan_hit(ray, defaults.elevation)
        .map_or(0.05, |p| p.distance(point))
        .clamp(0.001, 10.0);
    let color = match kind {
        SnapKind::Endpoint => Color::srgb_u8(201, 150, 62),
        SnapKind::Line => Color::srgb(0.68, 0.68, 0.68),
        SnapKind::Grid | SnapKind::Free => Color::srgb(0.95, 0.95, 0.95),
    };
    let flat = Isometry3d::new(world, Quat::from_rotation_x(std::f32::consts::FRAC_PI_2));
    gizmos.circle(flat, radius, color);
    if let Some(anchor) = draw.anchor {
        gizmos.line(plan_to_world(anchor, defaults.elevation), world, color);
    }
}
