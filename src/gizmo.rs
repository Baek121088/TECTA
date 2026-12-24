//! Transform gizmo: move (W), rotate (E) and scale (R) the selection.
//!
//! Renders sculpted 3D Liquid-Glass / satin-anodized handles (cylindrical
//! shafts, tapered cones, beveled scale cubes, translucent frosted plane tabs,
//! front-hemisphere rotation torus rings and a crystal center orb) that stay
//! constant size on screen and always render over scene geometry via reverse-Z
//! depth remapping. A crisp screen-space HUD adds drag guides, rotation sweep
//! wedges and live Liquid Glass numeric readouts.
//!
//! Hit-testing uses the exact same world-space handle geometry (`handle_shapes`)
//! as the visual placement, and every drag computes from a press-time snapshot
//! so motion never drifts and Esc restores the start exactly.

use std::f32::consts::{FRAC_PI_2, TAU};

use bevy::asset::{AssetPath, Handle as AssetHandle, embedded_asset, embedded_path};
use bevy::camera::CameraUpdateSystems;
use bevy::camera::primitives::Aabb;
use bevy::camera::visibility::NoFrustumCulling;
use bevy::light::NotShadowCaster;
use bevy::mesh::{Indices, PrimitiveTopology};
use bevy::picking::mesh_picking::ray_cast::{MeshRayCast, MeshRayCastSettings};
use bevy::prelude::*;
use bevy::render::render_resource::{AsBindGroup, ShaderType};
use bevy::shader::ShaderRef;
use bevy::window::PrimaryWindow;
use bevy_egui::egui::{self, Color32, FontId, Pos2, Stroke, pos2, vec2};
use bevy_egui::input::EguiWantsInput;
use bevy_egui::{EguiContexts, EguiPrimaryContextPass};

use crate::camera::{ViewportCamera, ViewportRegion};
use crate::glass::{GlassKind, GlassSurfaces};
use crate::history::{Change, History, Transaction};
use crate::look::Capture;
use crate::scene::ObjectId;
use crate::selection::Selected;
use crate::snapping::{self, Snapping, snap};
use crate::walls::{EditorTool, Wall};

/// Axis length on screen, in logical pixels.
const GIZMO_PX: f32 = 112.0;
/// Pointer distance at which a handle counts as hovered.
const HIT_PX: f32 = 10.5;
const RING_SEGMENTS: usize = 64;
const RING_RADIUS: f32 = 0.85;
/// Plane handles span this range along their two axes (fraction of size).
const PLANE_MIN: f32 = 0.26;
const PLANE_MAX: f32 = 0.45;
/// Axes shorter than this on screen point at the camera and are hidden.
const MIN_AXIS_PX: f32 = 14.0;
/// Planes and rings closer to edge-on than this (|cos|) are hidden or,
/// for rings, dragged in screen space.
const EDGE_ON: f32 = 0.2;
/// Scale factors never go below this, so scale stays invertible.
const MIN_SCALE_FACTOR: f32 = 0.01;

/// Traditional 3D axis palette: Red X, Green Y, Blue Z.
const AXIS_COLORS: [Color; 3] = [
    Color::srgb(1.0, 0.24, 0.20),
    Color::srgb(0.19, 0.82, 0.35),
    Color::srgb(0.06, 0.52, 1.0),
];
const AXIS_COLOR32: [Color32; 3] = [
    Color32::from_rgb(255, 69, 58),
    Color32::from_rgb(48, 209, 88),
    Color32::from_rgb(10, 132, 255),
];
const CENTER_COLOR: Color = Color::srgb(0.98, 0.98, 0.98);
const TRACKBALL_COLOR: Color = Color::srgb(0.80, 0.80, 0.80);

pub struct GizmoPlugin;

/// Gizmo input handling; selection picking runs after it.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct GizmoSystems;

impl Plugin for GizmoPlugin {
    fn build(&self, app: &mut App) {
        embedded_asset!(app, "gizmo.wesl");
        app.add_plugins(MaterialPlugin::<GizmoMaterial>::default())
            .init_resource::<GizmoMode>()
            .init_resource::<GizmoSpace>()
            .init_resource::<GizmoInteraction>()
            .init_resource::<GizmoHud>()
            .init_resource::<GizmoGuest>()
            .add_systems(Startup, spawn_gizmo_rig)
            .add_systems(
                Update,
                (mode_shortcuts, interact).chain().in_set(GizmoSystems),
            )
            .add_systems(
                PostUpdate,
                sync_gizmo_rig
                    .after(TransformSystems::Propagate)
                    .after(CameraUpdateSystems)
                    .after(crate::cameras::lend_view),
            )
            .add_systems(
                EguiPrimaryContextPass,
                draw_gizmo_overlay.after(crate::workspace::WorkspacePass),
            );
    }
}

#[derive(Resource, Default, Clone, Copy, PartialEq, Eq, Debug)]
pub enum GizmoMode {
    #[default]
    Translate,
    Rotate,
    Scale,
}

impl GizmoMode {
    pub const ALL: [GizmoMode; 3] = [Self::Translate, Self::Rotate, Self::Scale];

    pub fn label(self) -> &'static str {
        match self {
            Self::Translate => "Move",
            Self::Rotate => "Rotate",
            Self::Scale => "Size",
        }
    }

    pub fn shortcut(self) -> &'static str {
        match self {
            Self::Translate => "W",
            Self::Rotate => "E",
            Self::Scale => "R",
        }
    }

    fn key(self) -> KeyCode {
        match self {
            Self::Translate => KeyCode::KeyW,
            Self::Rotate => KeyCode::KeyE,
            Self::Scale => KeyCode::KeyR,
        }
    }
}

/// Orientation of move and rotate handles. Scale always uses the local
/// axes, since a non-uniform world-axis scale of a rotated object would shear.
#[derive(Resource, Default, Clone, Copy, PartialEq, Eq, Debug)]
pub enum GizmoSpace {
    #[default]
    World,
    Local,
}

impl GizmoSpace {
    pub fn label(self) -> &'static str {
        match self {
            Self::World => "World",
            Self::Local => "Own",
        }
    }
}

/// What the pointer is doing with the gizmo.
#[derive(Resource, Default)]
pub struct GizmoInteraction {
    hovered: Option<Handle>,
    drag: Option<Drag>,
    /// Another editor handle (wall endpoints) is hovered or dragged.
    pub other_hover: bool,
    pub other_drag: bool,
}

impl GizmoInteraction {
    /// A handle drag (gizmo or other) is in progress.
    pub fn is_dragging(&self) -> bool {
        self.drag.is_some() || self.other_drag
    }

    /// A handle owns the pointer: a press here must not select.
    pub fn wants_pointer(&self) -> bool {
        self.hovered.is_some() || self.is_dragging() || self.other_hover
    }
}

/// What another tool gives the gizmo to move instead of whole objects:
/// chosen points of a shape. The tool sets the place and moves its points by
/// what comes back.
#[derive(Resource, Default)]
pub(crate) struct GizmoGuest {
    /// Where the gizmo stands, and axes of its own for local space.
    pub place: Option<(Vec3, Quat)>,
    /// A drag that starts on the points themselves, at this cursor.
    pub grab: Option<(Vec2, Grab)>,
    /// How far things have moved, in world space, since the drag began.
    pub moved: Option<bevy::math::Affine3A>,
    /// The drag has just ended: true to keep it.
    pub done: Option<bool>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Grab {
    /// Any way, as the view faces.
    Free,
    /// Along its own Y axis.
    Along,
}

/// A grabbable part of the gizmo. `Plane(i)` is the plane normal to axis `i`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Handle {
    Axis(usize),
    Plane(usize),
    Center,
}

impl Handle {
    fn axis_index(self) -> Option<usize> {
        match self {
            Self::Axis(i) | Self::Plane(i) => Some(i),
            Self::Center => None,
        }
    }

    fn short_label(self, mode: GizmoMode) -> &'static str {
        match self {
            Self::Axis(0) => "X",
            Self::Axis(1) => "Y",
            Self::Axis(2) => "Z",
            Self::Plane(0) => "YZ",
            Self::Plane(1) => "XZ",
            Self::Plane(2) => "XY",
            Self::Center => match mode {
                GizmoMode::Scale => "Uniform",
                _ => "Free",
            },
            _ => "",
        }
    }

    fn accent(self) -> Color32 {
        match self.axis_index() {
            Some(i) => AXIS_COLOR32[i],
            None => Color32::from_rgb(235, 242, 255),
        }
    }
}

/// Placement of the gizmo in world space.
#[derive(Clone, Copy)]
struct Frame {
    pivot: Vec3,
    rotation: Quat,
    /// World length of an axis; keeps the gizmo GIZMO_PX long on screen.
    size: f32,
    /// Only the arrows: an ornament itself is dragged, over what it stands on.
    arrows: bool,
}

impl Frame {
    fn axis(&self, i: usize) -> Vec3 {
        self.rotation * [Vec3::X, Vec3::Y, Vec3::Z][i]
    }

    /// The two axes spanning the plane normal to axis `i`.
    fn plane_axes(&self, i: usize) -> (Vec3, Vec3) {
        (self.axis((i + 1) % 3), self.axis((i + 2) % 3))
    }
}

/// World-space geometry of one handle.
struct HandleShape {
    handle: Handle,
    /// Line strip, hit-tested in screen space.
    line: Vec<Vec3>,
    /// Filled area for hit-testing (plane tabs, center orb).
    area: Option<[Vec3; 4]>,
}

struct Drag {
    handle: Handle,
    mode: GizmoMode,
    frame: Frame,
    start_cursor: Vec2,
    motion: DragMotion,
    targets: Vec<Target>,
    /// It moves the guest, not objects.
    guest: bool,
    /// Live drag telemetry for visual feedback and numeric HUD.
    delta_world: Vec3,
    angle_rad: f32,
    start_radial: Option<Vec3>,
    scale_factor: f32,
}

enum DragMotion {
    /// Parameter along the axis line where it was grabbed.
    Axis { start: f32 },
    /// Grab point on the handle's plane.
    Plane { start: Vec3 },
    /// Angle accumulated from successive hits on the ring's plane.
    RingPlane { last: Vec3, angle: f32 },
    /// Ring nearly edge-on: angle from cursor travel along its screen tangent.
    RingScreen { tangent: Vec2, radius_px: f32 },
    /// Free move: grab point on the camera-facing plane through the pivot.
    ViewPlane { start: Vec3, normal: Vec3 },
    /// Scale factor from cursor travel along `direction` (window pixels).
    ScaleScreen { direction: Vec2, length_px: f32 },
}

/// Start state of one object being dragged.
struct Target {
    entity: Entity,
    id: ObjectId,
    local: Transform,
    world: Transform,
    parent: Option<GlobalTransform>,
    /// World-space bounding box corners at the start, for surface snapping.
    corners: Option<[Vec3; 8]>,
}

/// Selected objects the gizmo transforms. Walls and wall-attached fixtures are
/// edited through their parameters and endpoint handles instead.
type SelectedQuery<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static GlobalTransform,
        &'static Selected,
        Option<&'static crate::mass::Mass>,
        Has<ChildOf>,
    ),
    (
        Without<Wall>,
        Without<crate::walls::fixtures::WallFixture>,
        Without<crate::paths::FencePath>,
    ),
>;

/// Shader parameters for sculpted 3D gizmo handles.
#[derive(ShaderType, Clone, Copy, Debug)]
struct GizmoUniform {
    base_color: LinearRgba,
    pivot: Vec4,
    params: Vec4,
}

#[derive(Asset, TypePath, AsBindGroup, Clone)]
struct GizmoMaterial {
    #[uniform(0)]
    uniform: GizmoUniform,
    alpha_mode: AlphaMode,
}

impl Material for GizmoMaterial {
    fn fragment_shader() -> ShaderRef {
        ShaderRef::Path(
            AssetPath::from_path_buf(embedded_path!("gizmo.wesl")).with_source("embedded"),
        )
    }

    fn alpha_mode(&self) -> AlphaMode {
        self.alpha_mode
    }

    fn enable_prepass() -> bool {
        false
    }

    fn enable_shadows() -> bool {
        false
    }
}

/// Marker for the 3D gizmo handle entities (disjoint from scene and camera).
#[derive(Component)]
struct GizmoPart;

/// Persistent 3D mesh entities forming the transform gizmo rig.
#[derive(Resource)]
struct GizmoRig {
    move_axes: [(Entity, AssetHandle<GizmoMaterial>); 3],
    scale_axes: [(Entity, AssetHandle<GizmoMaterial>); 3],
    plane_tabs: [(Entity, AssetHandle<GizmoMaterial>); 3],
    plane_rims: [(Entity, AssetHandle<GizmoMaterial>); 3],
    rotate_rings: [(Entity, AssetHandle<GizmoMaterial>); 3],
    center_orb: (Entity, AssetHandle<GizmoMaterial>),
    trackball: (Entity, AssetHandle<GizmoMaterial>),
}

/// Snapshot passed to the screen-space egui overlay pass.
#[derive(Resource, Default)]
struct GizmoHud {
    active: bool,
    mode: GizmoMode,
    frame: Option<Frame>,
    hovered: Option<Handle>,
    drag: Option<DragHud>,
}

#[derive(Clone)]
struct DragHud {
    handle: Handle,
    mode: GizmoMode,
    start_frame: Frame,
    /// Along the direction of what the guest holds, not a named axis.
    out: bool,
    delta_world: Vec3,
    angle_rad: f32,
    start_radial: Option<Vec3>,
    scale_factor: f32,
}

fn spawn_gizmo_rig(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<GizmoMaterial>>,
) {
    let arrow_mesh = meshes.add(build_arrow_mesh());
    let scale_mesh = meshes.add(build_scale_handle_mesh());
    let plane_tab_mesh = meshes.add(build_plane_tab_mesh());
    let plane_rim_mesh = meshes.add(build_plane_rim_mesh());
    let ring_mesh = meshes.add(build_torus_mesh(RING_RADIUS, 0.024, 72, 16));
    let orb_mesh = meshes.add(Sphere::new(0.076).mesh().uv(28, 18));
    let trackball_mesh = meshes.add(Sphere::new(RING_RADIUS * 0.96).mesh().uv(36, 24));

    let mut spawn_part = |name: &str,
                          mesh: AssetHandle<Mesh>,
                          color: Color,
                          style: f32,
                          alpha: f32,
                          alpha_mode: AlphaMode|
     -> (Entity, AssetHandle<GizmoMaterial>) {
        let mat = materials.add(GizmoMaterial {
            uniform: GizmoUniform {
                base_color: color.into(),
                pivot: Vec4::ZERO,
                params: Vec4::new(0.0, style, alpha, 0.0),
            },
            alpha_mode,
        });
        let entity = commands
            .spawn((
                Name::new(name.to_owned()),
                GizmoPart,
                Mesh3d(mesh),
                MeshMaterial3d(mat.clone()),
                Transform::default(),
                GlobalTransform::default(),
                Visibility::Hidden,
                NotShadowCaster,
                NoFrustumCulling,
            ))
            .id();
        (entity, mat)
    };

    let move_axes = std::array::from_fn(|i| {
        spawn_part(
            "Gizmo Move Axis",
            arrow_mesh.clone(),
            AXIS_COLORS[i],
            0.0,
            1.0,
            AlphaMode::Blend,
        )
    });
    let scale_axes = std::array::from_fn(|i| {
        spawn_part(
            "Gizmo Scale Axis",
            scale_mesh.clone(),
            AXIS_COLORS[i],
            0.0,
            1.0,
            AlphaMode::Blend,
        )
    });
    let plane_tabs = std::array::from_fn(|i| {
        spawn_part(
            "Gizmo Plane Tab",
            plane_tab_mesh.clone(),
            AXIS_COLORS[i],
            2.0,
            0.24,
            AlphaMode::Blend,
        )
    });
    let plane_rims = std::array::from_fn(|i| {
        spawn_part(
            "Gizmo Plane Rim",
            plane_rim_mesh.clone(),
            AXIS_COLORS[i],
            0.0,
            0.92,
            AlphaMode::Blend,
        )
    });
    let rotate_rings = std::array::from_fn(|i| {
        spawn_part(
            "Gizmo Rotate Ring",
            ring_mesh.clone(),
            AXIS_COLORS[i],
            3.0,
            0.96,
            AlphaMode::Blend,
        )
    });
    let center_orb = spawn_part(
        "Gizmo Center Orb",
        orb_mesh,
        CENTER_COLOR,
        1.0,
        0.58,
        AlphaMode::Blend,
    );
    let trackball = spawn_part(
        "Gizmo Trackball",
        trackball_mesh,
        TRACKBALL_COLOR,
        1.0,
        0.045,
        AlphaMode::Blend,
    );

    commands.insert_resource(GizmoRig {
        move_axes,
        scale_axes,
        plane_tabs,
        plane_rims,
        rotate_rings,
        center_orb,
        trackball,
    });
}

fn mode_shortcuts(
    keys: Res<ButtonInput<KeyCode>>,
    mouse: Res<ButtonInput<MouseButton>>,
    egui_input: Res<EguiWantsInput>,
    interaction: Res<GizmoInteraction>,
    carried: Option<Res<crate::ornament::Carried>>,
    mut mode: ResMut<GizmoMode>,
) {
    // R turns an ornament on its way into the scene.
    if carried.is_some_and(|c| c.1) {
        return;
    }
    // W/E fly while RMB is held; modifiers belong to other shortcuts.
    let modifiers = [
        KeyCode::ControlLeft,
        KeyCode::ControlRight,
        KeyCode::AltLeft,
        KeyCode::AltRight,
    ];
    if mouse.pressed(MouseButton::Right)
        || keys.any_pressed(modifiers)
        || (keys.just_pressed(KeyCode::KeyR)
            && keys.any_just_released([KeyCode::ControlLeft, KeyCode::ControlRight]))
        || egui_input.wants_any_keyboard_input()
        || interaction.is_dragging()
    {
        return;
    }
    for candidate in GizmoMode::ALL {
        if keys.just_pressed(candidate.key()) {
            mode.set_if_neq(candidate);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn interact(
    mouse: Res<ButtonInput<MouseButton>>,
    keys: Res<ButtonInput<KeyCode>>,
    egui_input: Res<EguiWantsInput>,
    region: Res<ViewportRegion>,
    mode: Res<GizmoMode>,
    space: Res<GizmoSpace>,
    mut interaction: ResMut<GizmoInteraction>,
    window: Single<&Window, With<PrimaryWindow>>,
    camera: Single<(&Camera, &GlobalTransform), With<ViewportCamera>>,
    selected: SelectedQuery,
    parents: Query<&ChildOf>,
    globals: Query<&GlobalTransform>,
    // Grouped: systems take at most 16 parameters.
    (bounds, objects, snapping, mut history, tool, mut guest): (
        Query<&Aabb>,
        Query<&ObjectId>,
        Res<Snapping>,
        ResMut<History>,
        Res<EditorTool>,
        ResMut<GizmoGuest>,
    ),
    mut ray_cast: MeshRayCast,
    mut transforms: Query<&mut Transform>,
) {
    let (camera, camera_transform) = *camera;
    let cursor = window.cursor_position();

    if let Some(drag) = &mut interaction.drag {
        if drag.guest && guest.place.is_none() {
            interaction.drag = None;
            return;
        }
        if keys.just_pressed(KeyCode::Escape) {
            if drag.guest {
                guest.done = Some(false);
            }
            for target in &drag.targets {
                if let Ok(mut transform) = transforms.get_mut(target.entity) {
                    *transform = target.local;
                }
            }
            interaction.drag = None;
            return;
        }
        // Release (or focus loss, which releases all buttons) commits the
        // whole drag as one undoable transaction.
        if !mouse.pressed(MouseButton::Left) {
            if drag.guest {
                guest.done = Some(true);
                interaction.drag = None;
                return;
            }
            let changes = drag
                .targets
                .iter()
                .filter_map(|target| {
                    let now = *transforms.get(target.entity).ok()?;
                    (now != target.local).then_some(Change::Transform {
                        id: target.id,
                        before: target.local,
                        after: now,
                    })
                })
                .collect();
            history.record(Transaction::new(drag.mode.label(), changes));
            interaction.drag = None;
            return;
        }
        let ray = cursor.and_then(|c| camera.viewport_to_world(camera_transform, c).ok());
        if let (Some(cursor), Some(ray)) = (cursor, ray) {
            let snapping = (!snapping::bypass_held(&keys)).then_some(*snapping);
            let surface = snapping
                .filter(|s| s.surface && drag.mode == GizmoMode::Translate && !drag.guest)
                .and_then(|_| {
                    let is_surface = |entity: Entity| {
                        objects.contains(entity) && !drag.targets.iter().any(|t| t.entity == entity)
                    };
                    let settings = MeshRayCastSettings::default()
                        .with_filter(&is_surface)
                        .always_early_exit();
                    ray_cast
                        .cast_ray(ray, &settings)
                        .first()
                        .map(|(_, hit)| (hit.point, hit.normal))
                });
            let moved = update_drag(drag, cursor, ray, snapping, surface, &mut transforms);
            if drag.guest && moved.is_some() {
                guest.moved = moved;
            }
        }
        return;
    }
    let grab = guest.grab.take();

    interaction.hovered = None;
    let usable = (*tool == EditorTool::Select || guest.place.is_some())
        && !interaction.other_hover
        && !interaction.other_drag
        && region.contains_cursor(&window)
        && !egui_input.wants_any_pointer_input()
        && !mouse.any_pressed([MouseButton::Right, MouseButton::Middle]);
    let Some(cursor) = cursor.filter(|_| usable) else {
        return;
    };
    // Taking hold of the points themselves always moves them.
    let mode = if grab.is_some() {
        GizmoMode::Translate
    } else {
        *mode
    };
    let Some(frame) = gizmo_frame(&guest, &selected, mode, *space, camera, camera_transform) else {
        return;
    };
    let (frame, handle, at, cursor) = if let Some((from, grab)) = grab {
        let own = guest.place.map_or(frame.rotation, |(_, r)| r);
        let handle = match grab {
            Grab::Free => Handle::Center,
            Grab::Along => Handle::Axis(1),
        };
        let rotation = if grab == Grab::Along {
            own
        } else {
            frame.rotation
        };
        (Frame { rotation, ..frame }, handle, frame.pivot, from)
    } else {
        let shapes = handle_shapes(&frame, mode, camera, camera_transform);
        let Some((handle, at)) = hit_test(&shapes, cursor, camera, camera_transform) else {
            return;
        };
        interaction.hovered = Some(handle);
        if !mouse.just_pressed(MouseButton::Left) {
            return;
        }
        (frame, handle, at, cursor)
    };
    let Ok(ray) = camera.viewport_to_world(camera_transform, cursor) else {
        return;
    };
    let Some(motion) = start_motion(&frame, mode, handle, at, ray, camera, camera_transform) else {
        return;
    };
    let start_radial = match (mode, handle) {
        (GizmoMode::Rotate, Handle::Axis(i)) => {
            let axis = frame.axis(i);
            let raw = match &motion {
                DragMotion::RingPlane { last, .. } => *last,
                _ => at - frame.pivot,
            };
            let proj = raw - axis * raw.dot(axis);
            (proj.length_squared() > 1e-8).then(|| proj.normalize())
        }
        _ => None,
    };
    let own = guest.place.is_some();
    let targets = if own {
        Vec::new()
    } else {
        drag_targets(
            &selected,
            &parents,
            &globals,
            &bounds,
            &objects,
            &transforms,
        )
    };
    if own {
        guest.moved = Some(bevy::math::Affine3A::IDENTITY);
        guest.done = None;
    }
    interaction.drag = Some(Drag {
        handle,
        guest: own,
        mode,
        frame,
        start_cursor: cursor,
        motion,
        targets,
        delta_world: Vec3::ZERO,
        angle_rad: 0.0,
        start_radial,
        scale_factor: 1.0,
    });
}

/// Where the gizmo stands: with its guest, or at the selection.
fn gizmo_frame(
    guest: &GizmoGuest,
    selected: &SelectedQuery,
    mode: GizmoMode,
    space: GizmoSpace,
    camera: &Camera,
    camera_transform: &GlobalTransform,
) -> Option<Frame> {
    let Some((pivot, own)) = guest.place else {
        return selection_frame(selected, mode, space, camera, camera_transform);
    };
    let rotation = if space == GizmoSpace::Local {
        own
    } else {
        Quat::IDENTITY
    };
    frame_at(pivot, rotation, camera, camera_transform)
}

/// Gizmo placement for the current selection, or `None` with nothing selected.
fn selection_frame(
    selected: &SelectedQuery,
    mode: GizmoMode,
    space: GizmoSpace,
    camera: &Camera,
    camera_transform: &GlobalTransform,
) -> Option<Frame> {
    let (_, primary, _, mass, inside) = selected.iter().max_by_key(|item| item.2.0)?;
    // One object: its origin. Several: the center of their origins.
    let (min, max) =
        selected
            .iter()
            .fold((Vec3::MAX, Vec3::MIN), |(min, max), (_, transform, ..)| {
                let p = transform.translation();
                (min.min(p), max.max(p))
            });
    let pivot = (min + max) * 0.5;
    let rotation = if mode == GizmoMode::Scale || space == GizmoSpace::Local {
        primary.compute_transform().rotation
    } else {
        Quat::IDENTITY
    };
    let mut frame = frame_at(pivot, rotation, camera, camera_transform)?;
    frame.arrows = mode == GizmoMode::Translate
        && selected.iter().count() == 1
        && !inside
        && mass.is_some_and(|m| m.ornament.is_some());
    Some(frame)
}

fn frame_at(
    pivot: Vec3,
    rotation: Quat,
    camera: &Camera,
    camera_transform: &GlobalTransform,
) -> Option<Frame> {
    // Pixels per meter at the pivot, valid for perspective and orthographic.
    let origin = camera.world_to_viewport(camera_transform, pivot).ok()?;
    let up = camera
        .world_to_viewport(camera_transform, pivot + camera_transform.up() * 1.0)
        .ok()?;
    let px_per_meter = origin.distance(up);
    (px_per_meter > 1e-6).then(|| Frame {
        pivot,
        rotation,
        size: GIZMO_PX / px_per_meter,
        arrows: false,
    })
}

/// Projected length in pixels of the world segment `a`..`b`, if visible.
fn screen_length(camera: &Camera, camera_transform: &GlobalTransform, a: Vec3, b: Vec3) -> f32 {
    match (
        camera.world_to_viewport(camera_transform, a),
        camera.world_to_viewport(camera_transform, b),
    ) {
        (Ok(a), Ok(b)) => a.distance(b),
        _ => 0.0,
    }
}

/// Direction the camera looks at `point` from.
fn view_direction(camera_transform: &GlobalTransform, point: Vec3, orthographic: bool) -> Vec3 {
    if orthographic {
        *camera_transform.forward()
    } else {
        (point - camera_transform.translation()).normalize_or_zero()
    }
}

fn is_orthographic(camera: &Camera) -> bool {
    camera.clip_from_view().w_axis.w == 1.0
}

fn handle_shapes(
    frame: &Frame,
    mode: GizmoMode,
    camera: &Camera,
    camera_transform: &GlobalTransform,
) -> Vec<HandleShape> {
    let Frame { pivot, size, .. } = *frame;
    let view = view_direction(camera_transform, pivot, is_orthographic(camera));
    let mut shapes = Vec::new();

    match mode {
        GizmoMode::Translate | GizmoMode::Scale => {
            for i in 0..3 {
                let axis = frame.axis(i);
                let tip = pivot + axis * size;
                if screen_length(camera, camera_transform, pivot, tip) >= MIN_AXIS_PX {
                    shapes.push(HandleShape {
                        handle: Handle::Axis(i),
                        line: vec![pivot + axis * size * 0.16, tip],
                        area: None,
                    });
                }
                if !frame.arrows && frame.axis(i).dot(view).abs() >= EDGE_ON {
                    let (u, v) = frame.plane_axes(i);
                    let corner = |a: f32, b: f32| pivot + (u * a + v * b) * size;
                    let square = [
                        corner(PLANE_MIN, PLANE_MIN),
                        corner(PLANE_MAX, PLANE_MIN),
                        corner(PLANE_MAX, PLANE_MAX),
                        corner(PLANE_MIN, PLANE_MAX),
                    ];
                    shapes.push(HandleShape {
                        handle: Handle::Plane(i),
                        line: vec![square[0], square[1], square[2], square[3], square[0]],
                        area: Some(square),
                    });
                }
            }
            if !frame.arrows {
                // Screen-facing hit area around the crystal center orb.
                let (right, up) = (*camera_transform.right(), *camera_transform.up());
                let h = size * 0.095;
                let square = [
                    pivot + (-right - up) * h,
                    pivot + (right - up) * h,
                    pivot + (right + up) * h,
                    pivot + (-right + up) * h,
                ];
                shapes.push(HandleShape {
                    handle: Handle::Center,
                    line: vec![square[0], square[1], square[2], square[3], square[0]],
                    area: Some(square),
                });
            }
        }
        GizmoMode::Rotate => {
            for i in 0..3 {
                let (u, v) = frame.plane_axes(i);
                let radius = size * RING_RADIUS;
                let line = (0..=RING_SEGMENTS)
                    .map(|k| {
                        let t = k as f32 / RING_SEGMENTS as f32 * TAU;
                        pivot + (u * t.cos() + v * t.sin()) * radius
                    })
                    .collect();
                shapes.push(HandleShape {
                    handle: Handle::Axis(i),
                    line,
                    area: None,
                });
            }
        }
    }
    shapes
}

/// Nearest handle under the cursor and the world point grabbed on it.
fn hit_test(
    shapes: &[HandleShape],
    cursor: Vec2,
    camera: &Camera,
    camera_transform: &GlobalTransform,
) -> Option<(Handle, Vec3)> {
    let project = |p: Vec3| camera.world_to_viewport(camera_transform, p).ok();
    let mut best: Option<(f32, Handle, Vec3)> = None;
    for shape in shapes {
        let mut consider = |distance: f32, point: Vec3| {
            if distance <= HIT_PX && best.is_none_or(|(d, ..)| distance < d) {
                best = Some((distance, shape.handle, point));
            }
        };
        if let Some(area) = shape.area {
            let corners: Option<Vec<Vec2>> = area.iter().map(|p| project(*p)).collect();
            if corners.is_some_and(|c| inside_convex(&c, cursor)) {
                consider(0.0, (area[0] + area[2]) * 0.5);
            }
        }
        for pair in shape.line.windows(2) {
            let (Some(a), Some(b)) = (project(pair[0]), project(pair[1])) else {
                continue;
            };
            let (distance, t) = segment_distance(a, b, cursor);
            consider(distance, pair[0].lerp(pair[1], t));
        }
    }
    best.map(|(_, handle, point)| (handle, point))
}

/// Distance from `p` to segment `a`..`b`, and the parameter of the closest point.
fn segment_distance(a: Vec2, b: Vec2, p: Vec2) -> (f32, f32) {
    let ab = b - a;
    let t = if ab.length_squared() > 0.0 {
        ((p - a).dot(ab) / ab.length_squared()).clamp(0.0, 1.0)
    } else {
        0.0
    };
    (p.distance(a + ab * t), t)
}

fn inside_convex(corners: &[Vec2], p: Vec2) -> bool {
    let mut sign = 0.0;
    for i in 0..corners.len() {
        let (a, b) = (corners[i], corners[(i + 1) % corners.len()]);
        let cross = (b - a).perp_dot(p - a);
        if cross != 0.0 {
            if sign != 0.0 && cross.signum() != sign {
                return false;
            }
            sign = cross.signum();
        }
    }
    true
}

/// Parameter along the line `origin + dir * t` closest to the ray.
fn ray_line_param(ray: Ray3d, origin: Vec3, dir: Vec3) -> Option<f32> {
    let d = *ray.direction;
    let w = origin - ray.origin;
    let b = dir.dot(d);
    let denom = 1.0 - b * b;
    (denom > 1e-6).then(|| (b * d.dot(w) - dir.dot(w)) / denom)
}

fn ray_plane_hit(ray: Ray3d, point: Vec3, normal: Vec3) -> Option<Vec3> {
    let denom = ray.direction.dot(normal);
    if denom.abs() < 1e-6 {
        return None;
    }
    let t = (point - ray.origin).dot(normal) / denom;
    Some(ray.origin + *ray.direction * t)
}

fn start_motion(
    frame: &Frame,
    mode: GizmoMode,
    handle: Handle,
    grab: Vec3,
    ray: Ray3d,
    camera: &Camera,
    camera_transform: &GlobalTransform,
) -> Option<DragMotion> {
    let project = |p: Vec3| camera.world_to_viewport(camera_transform, p).ok();
    let pivot_px = project(frame.pivot)?;
    let axis_px =
        |i: usize| project(frame.pivot + frame.axis(i) * frame.size).map(|p| p - pivot_px);

    Some(match (mode, handle) {
        (GizmoMode::Translate, Handle::Axis(i)) => DragMotion::Axis {
            start: ray_line_param(ray, frame.pivot, frame.axis(i))?,
        },
        (GizmoMode::Translate, Handle::Plane(i)) => DragMotion::Plane {
            start: ray_plane_hit(ray, frame.pivot, frame.axis(i))?,
        },
        (GizmoMode::Translate, Handle::Center) => {
            let normal = *camera_transform.forward();
            DragMotion::ViewPlane {
                start: ray_plane_hit(ray, frame.pivot, normal)?,
                normal,
            }
        }
        (GizmoMode::Rotate, Handle::Axis(i)) => {
            let axis = frame.axis(i);
            match ray_plane_hit(ray, frame.pivot, axis) {
                Some(hit) if ray.direction.dot(axis).abs() >= EDGE_ON => DragMotion::RingPlane {
                    last: hit - frame.pivot,
                    angle: 0.0,
                },
                _ => {
                    // Edge-on: drag along the ring's tangent at the grab point.
                    let tangent_world = axis.cross(grab - frame.pivot).normalize_or_zero();
                    let tangent =
                        project(grab + tangent_world * frame.size * 0.1)? - project(grab)?;
                    DragMotion::RingScreen {
                        tangent: tangent.normalize_or_zero(),
                        radius_px: GIZMO_PX * RING_RADIUS,
                    }
                }
            }
        }
        (GizmoMode::Scale, Handle::Axis(i)) => {
            let along = axis_px(i)?;
            DragMotion::ScaleScreen {
                direction: along.normalize_or_zero(),
                length_px: along.length().max(1.0),
            }
        }
        (GizmoMode::Scale, Handle::Plane(i)) => {
            let along = axis_px((i + 1) % 3)?.normalize_or_zero()
                + axis_px((i + 2) % 3)?.normalize_or_zero();
            DragMotion::ScaleScreen {
                direction: along.normalize_or_zero(),
                length_px: GIZMO_PX,
            }
        }
        // Uniform scale: dragging up or right grows.
        (GizmoMode::Scale, Handle::Center) => DragMotion::ScaleScreen {
            direction: Vec2::new(1.0, -1.0).normalize(),
            length_px: GIZMO_PX,
        },
        _ => return None,
    })
}

/// Selected objects to move, without those whose ancestor is also selected
/// (they follow their parent).
fn drag_targets(
    selected: &SelectedQuery,
    parents: &Query<&ChildOf>,
    globals: &Query<&GlobalTransform>,
    bounds: &Query<&Aabb>,
    ids: &Query<&ObjectId>,
    transforms: &Query<&mut Transform>,
) -> Vec<Target> {
    selected
        .iter()
        .filter(|(entity, ..)| {
            !parents
                .iter_ancestors(*entity)
                .any(|ancestor| selected.contains(ancestor))
        })
        .filter_map(|(entity, global, ..)| {
            Some(Target {
                entity,
                id: *ids.get(entity).ok()?,
                local: *transforms.get(entity).ok()?,
                world: global.compute_transform(),
                parent: parents
                    .get(entity)
                    .ok()
                    .and_then(|child_of| globals.get(child_of.parent()).ok().copied()),
                corners: bounds.get(entity).ok().map(|aabb| {
                    let (center, half) = (Vec3::from(aabb.center), Vec3::from(aabb.half_extents));
                    std::array::from_fn(|k| {
                        let sign = Vec3::new(
                            if k & 1 == 0 { -1.0 } else { 1.0 },
                            if k & 2 == 0 { -1.0 } else { 1.0 },
                            if k & 4 == 0 { -1.0 } else { 1.0 },
                        );
                        global.transform_point(center + half * sign)
                    })
                }),
            })
        })
        .collect()
}

/// Applies the drag to the targets and tells how far it has gone. `snapping`
/// is `None` while bypassed; `surface` is the hit point and normal under the
/// cursor for surface snapping.
fn update_drag(
    drag: &mut Drag,
    cursor: Vec2,
    ray: Ray3d,
    snapping: Option<Snapping>,
    surface: Option<(Vec3, Vec3)>,
    transforms: &mut Query<&mut Transform>,
) -> Option<bevy::math::Affine3A> {
    let frame = drag.frame;
    let cursor_delta = cursor - drag.start_cursor;

    // The edit, as a function of each object's start world transform.
    enum Edit {
        Move(Vec3),
        Turn(Quat, f32),
        Resize(Vec3, f32),
    }
    let edit = match (&mut drag.motion, drag.handle) {
        (DragMotion::Axis { start }, Handle::Axis(i)) => {
            let axis = frame.axis(i);
            let t = ray_line_param(ray, frame.pivot, axis)?;
            let mut along = [0.0; 3];
            along[i] = t - *start;
            Edit::Move(snap_move(&frame, along, [i], snapping))
        }
        (DragMotion::Plane { start }, Handle::Plane(i)) => {
            let hit = ray_plane_hit(ray, frame.pivot, frame.axis(i))?;
            let along = (frame.rotation.inverse() * (hit - *start)).to_array();
            Edit::Move(snap_move(
                &frame,
                along,
                [(i + 1) % 3, (i + 2) % 3],
                snapping,
            ))
        }
        (DragMotion::ViewPlane { start, normal }, Handle::Center) => {
            let hit = ray_plane_hit(ray, frame.pivot, *normal)?;
            // Moves on all three axes; each one snaps.
            let along = (frame.rotation.inverse() * (hit - *start)).to_array();
            Edit::Move(snap_move(&frame, along, [0, 1, 2], snapping))
        }
        (DragMotion::RingPlane { last, angle }, Handle::Axis(i)) => {
            let axis = frame.axis(i);
            if let Some(hit) = ray_plane_hit(ray, frame.pivot, axis) {
                let now = hit - frame.pivot;
                if now.length_squared() > 1e-12 && last.length_squared() > 1e-12 {
                    // Unwrapped: sum of small signed steps, so full turns work.
                    *angle += axis.dot(last.cross(now)).atan2(last.dot(now));
                    *last = now;
                }
            }
            let snapped = snap_angle(*angle, snapping);
            Edit::Turn(Quat::from_axis_angle(axis, snapped), snapped)
        }
        (DragMotion::RingScreen { tangent, radius_px }, Handle::Axis(i)) => {
            let angle = cursor_delta.dot(*tangent) / *radius_px;
            let snapped = snap_angle(angle, snapping);
            Edit::Turn(Quat::from_axis_angle(frame.axis(i), snapped), snapped)
        }
        (
            DragMotion::ScaleScreen {
                direction,
                length_px,
            },
            handle,
        ) => {
            let mut factor = 1.0 + cursor_delta.dot(*direction) / *length_px;
            if let Some(step) = snapping.and_then(|s| s.scale_step()) {
                factor = snap(factor, step);
            }
            let factor = factor.max(MIN_SCALE_FACTOR);
            let mut factors = Vec3::splat(factor);
            match handle {
                Handle::Axis(i) => {
                    factors = Vec3::ONE;
                    factors[i] = factor;
                }
                Handle::Plane(i) => factors[i] = 1.0,
                Handle::Center => {}
            }
            Edit::Resize(factors, factor)
        }
        _ => return None,
    };
    // Surface snapping replaces the constrained move: the selection's
    // bounds rest on the surface under the cursor.
    let edit = match (edit, surface) {
        (Edit::Move(_), Some((point, normal))) => {
            let normal = normal.normalize_or_zero();
            let normal = if normal.dot(*ray.direction) > 0.0 {
                -normal
            } else {
                normal
            };
            let rest = drag
                .targets
                .iter()
                .flat_map(|t| t.corners.into_iter().flatten())
                .map(|corner| (frame.pivot - corner).dot(normal))
                .fold(None, |max: Option<f32>, d| {
                    Some(max.map_or(d, |m| m.max(d)))
                })
                .unwrap_or(0.0);
            Edit::Move(point + normal * rest - frame.pivot)
        }
        (edit, _) => edit,
    };

    match edit {
        Edit::Move(delta) => drag.delta_world = delta,
        Edit::Turn(_, angle) => drag.angle_rad = angle,
        Edit::Resize(_, factor) => drag.scale_factor = factor,
    }

    for target in &drag.targets {
        let start = target.world;
        let world = match edit {
            Edit::Move(delta) => start.with_translation(start.translation + delta),
            Edit::Turn(turn, _) => Transform {
                translation: frame.pivot + turn * (start.translation - frame.pivot),
                rotation: turn * start.rotation,
                scale: start.scale,
            },
            Edit::Resize(factors, _) => {
                // Offsets from the pivot scale in gizmo space; each object's
                // own scale scales along its local axes.
                let offset = frame.rotation.inverse() * (start.translation - frame.pivot);
                start
                    .with_translation(frame.pivot + frame.rotation * (offset * factors))
                    .with_scale(start.scale * factors)
            }
        };
        let local = match target.parent {
            Some(parent) => GlobalTransform::from(world).reparented_to(&parent),
            None => world,
        };
        if let Ok(mut transform) = transforms.get_mut(target.entity) {
            *transform = local;
        }
    }
    use bevy::math::Affine3A;
    let about = |by: Affine3A| {
        Affine3A::from_translation(frame.pivot) * by * Affine3A::from_translation(-frame.pivot)
    };
    Some(match edit {
        Edit::Move(delta) => Affine3A::from_translation(delta),
        Edit::Turn(turn, _) => about(Affine3A::from_quat(turn)),
        Edit::Resize(factors, _) => about(
            Affine3A::from_quat(frame.rotation)
                * Affine3A::from_scale(factors)
                * Affine3A::from_quat(frame.rotation.inverse()),
        ),
    })
}

/// World move from per-axis amounts in gizmo space, snapping the `moving`
/// axes. On world-aligned axes the pivot lands on the absolute grid; on
/// rotated (local) axes the distance moved snaps instead.
fn snap_move<const N: usize>(
    frame: &Frame,
    mut along: [f32; 3],
    moving: [usize; N],
    snapping: Option<Snapping>,
) -> Vec3 {
    if let Some(step) = snapping.and_then(|s| s.translate_step()) {
        let aligned = frame.rotation.angle_between(Quat::IDENTITY) < 1e-4;
        let pivot = frame.pivot.to_array();
        for i in moving {
            along[i] = if aligned {
                snap(pivot[i] + along[i], step) - pivot[i]
            } else {
                snap(along[i], step)
            };
        }
    }
    frame.rotation * Vec3::from_array(along)
}

fn snap_angle(angle: f32, snapping: Option<Snapping>) -> f32 {
    match snapping.and_then(|s| s.rotate_step()) {
        Some(step) => snap(angle, step),
        None => angle,
    }
}

/// Axis local orientation rotating `+Y` onto axis `i` (0=X, 1=Y, 2=Z).
fn axis_orientation(i: usize) -> Quat {
    match i {
        0 => Quat::from_rotation_z(-FRAC_PI_2),
        1 => Quat::IDENTITY,
        _ => Quat::from_rotation_x(FRAC_PI_2),
    }
}

/// Plane orientation mapping local `+X, +Z` onto `plane_axes(i)` with det = +1.
fn plane_orientation(i: usize) -> Quat {
    match i {
        // plane = (+Y, +Z), right-handed Y x (-X) = +Z
        0 => Quat::from_mat3(&Mat3::from_cols(Vec3::Y, Vec3::NEG_X, Vec3::Z)),
        // plane = (+Z, +X), right-handed Z x (-Y) = +X
        1 => Quat::from_mat3(&Mat3::from_cols(Vec3::Z, Vec3::NEG_Y, Vec3::X)),
        // plane = (+X, +Y), right-handed X x (-Z) = +Y
        _ => Quat::from_mat3(&Mat3::from_cols(Vec3::X, Vec3::NEG_Z, Vec3::Y)),
    }
}

/// Updates the sculpted 3D gizmo entities and records telemetry for the 2D HUD.
#[allow(clippy::too_many_arguments)]
fn sync_gizmo_rig(
    rig: Res<GizmoRig>,
    mode: Res<GizmoMode>,
    space: Res<GizmoSpace>,
    interaction: Res<GizmoInteraction>,
    (capture, tool, guest): (Res<Capture>, Res<EditorTool>, Res<GizmoGuest>),
    camera: Single<(&Camera, &GlobalTransform), With<ViewportCamera>>,
    selected: SelectedQuery,
    mut hud: ResMut<GizmoHud>,
    mut materials: ResMut<Assets<GizmoMaterial>>,
    mut parts: Query<
        (&mut Transform, &mut GlobalTransform, &mut Visibility),
        (With<GizmoPart>, Without<Selected>, Without<ViewportCamera>),
    >,
) {
    let hide_all = |parts: &mut Query<
        (&mut Transform, &mut GlobalTransform, &mut Visibility),
        (With<GizmoPart>, Without<Selected>, Without<ViewportCamera>),
    >| {
        for entity in rig
            .move_axes
            .iter()
            .chain(&rig.scale_axes)
            .chain(&rig.plane_tabs)
            .chain(&rig.plane_rims)
            .chain(&rig.rotate_rings)
            .map(|(e, _)| *e)
            .chain([rig.center_orb.0, rig.trackball.0])
        {
            if let Ok((_, _, mut vis)) = parts.get_mut(entity) {
                vis.set_if_neq(Visibility::Hidden);
            }
        }
    };

    if (*tool != EditorTool::Select && guest.place.is_none()) || capture.hiding() {
        hide_all(&mut parts);
        hud.active = false;
        hud.frame = None;
        hud.drag = None;
        return;
    }

    let (camera, camera_transform) = *camera;
    let active_mode = interaction.drag.as_ref().map_or(*mode, |drag| drag.mode);
    let Some(frame) = gizmo_frame(
        &guest,
        &selected,
        active_mode,
        *space,
        camera,
        camera_transform,
    ) else {
        hide_all(&mut parts);
        hud.active = false;
        hud.frame = None;
        hud.drag = None;
        return;
    };

    hud.active = true;
    hud.mode = active_mode;
    hud.frame = Some(frame);
    hud.hovered = interaction.hovered;
    hud.drag = interaction.drag.as_ref().map(|d| DragHud {
        handle: d.handle,
        mode: d.mode,
        start_frame: d.frame,
        out: d.guest
            && d.handle == Handle::Axis(1)
            && d.frame.rotation.angle_between(Quat::IDENTITY) > 1e-3,
        delta_world: d.delta_world,
        angle_rad: d.angle_rad,
        start_radial: d.start_radial,
        scale_factor: d.scale_factor,
    });

    let view = view_direction(camera_transform, frame.pivot, is_orthographic(camera));
    let dragged = interaction.drag.as_ref().map(|d| d.handle);
    let hovered = interaction.hovered;
    let scale_factor = interaction.drag.as_ref().map_or(1.0, |d| d.scale_factor);

    let state_of = |handle: Handle| -> f32 {
        if dragged == Some(handle) {
            2.0
        } else if dragged.is_some() {
            -1.0
        } else if hovered == Some(handle) {
            1.0
        } else {
            0.0
        }
    };

    hide_all(&mut parts);

    let mut show_part = |entity: Entity,
                         mat_handle: &AssetHandle<GizmoMaterial>,
                         transform: Transform,
                         state: f32,
                         base_alpha: f32,
                         depth_offset: f32,
                         opaque_when_solid: bool| {
        if let Ok((mut t, mut gt, mut vis)) = parts.get_mut(entity) {
            *t = transform;
            *gt = GlobalTransform::from(transform);
            vis.set_if_neq(Visibility::Visible);
        }
        if let Some(mut mat) = materials.get_mut(mat_handle) {
            mat.uniform.pivot = frame.pivot.extend(frame.size);
            mat.uniform.params.x = state;
            mat.uniform.params.z = base_alpha;
            mat.uniform.params.w = depth_offset;
            mat.alpha_mode = if opaque_when_solid && state >= 0.0 {
                AlphaMode::Opaque
            } else {
                AlphaMode::Blend
            };
        }
    };

    match active_mode {
        GizmoMode::Translate | GizmoMode::Scale => {
            let is_scale = active_mode == GizmoMode::Scale;
            for i in 0..3 {
                let axis = frame.axis(i);
                let tip = frame.pivot + axis * frame.size;
                let axis_visible =
                    screen_length(camera, camera_transform, frame.pivot, tip) >= MIN_AXIS_PX;
                if axis_visible {
                    let st = state_of(Handle::Axis(i));
                    let thickness = if st > 0.5 { 1.18 } else { 1.0 };
                    let stretch = if is_scale && dragged == Some(Handle::Axis(i)) {
                        scale_factor.clamp(0.45, 1.85)
                    } else {
                        1.0
                    };
                    let (entity, mat) = if is_scale {
                        &rig.scale_axes[i]
                    } else {
                        &rig.move_axes[i]
                    };
                    let entity = *entity;
                    let t = Transform {
                        translation: frame.pivot,
                        rotation: frame.rotation * axis_orientation(i),
                        scale: Vec3::new(
                            frame.size * thickness,
                            frame.size * stretch,
                            frame.size * thickness,
                        ),
                    };
                    show_part(entity, mat, t, st, 1.0, 0.00015, true);
                }

                if !frame.arrows && frame.axis(i).dot(view).abs() >= EDGE_ON {
                    let st = state_of(Handle::Plane(i));
                    let plane_rot = frame.rotation * plane_orientation(i);
                    let t = Transform {
                        translation: frame.pivot,
                        rotation: plane_rot,
                        scale: Vec3::splat(frame.size),
                    };
                    let (tab_e, ref tab_m) = rig.plane_tabs[i];
                    let (rim_e, ref rim_m) = rig.plane_rims[i];
                    let tab_alpha = if st > 1.5 {
                        0.54
                    } else if st > 0.5 {
                        0.44
                    } else {
                        0.28
                    };
                    show_part(tab_e, tab_m, t, st, tab_alpha, 0.00005, false);
                    show_part(rim_e, rim_m, t, st, 0.94, 0.00012, true);
                }
            }
            let center_state = state_of(Handle::Center);
            let orb_scale = if center_state > 0.5 { 1.22 } else { 1.0 };
            let orb_t = Transform {
                translation: frame.pivot,
                rotation: frame.rotation,
                scale: Vec3::splat(frame.size * orb_scale),
            };
            if !frame.arrows {
                show_part(
                    rig.center_orb.0,
                    &rig.center_orb.1,
                    orb_t,
                    center_state,
                    if center_state > 0.5 { 0.85 } else { 0.62 },
                    0.00028,
                    false,
                );
            }
        }
        GizmoMode::Rotate => {
            // Subtle frosted Liquid-Crystal trackball sphere framing the rings.
            let tb_t = Transform {
                translation: frame.pivot,
                rotation: Quat::IDENTITY,
                scale: Vec3::splat(frame.size),
            };
            show_part(
                rig.trackball.0,
                &rig.trackball.1,
                tb_t,
                if dragged.is_some() { 0.0 } else { 0.0 },
                0.035,
                0.00002,
                false,
            );

            for i in 0..3 {
                let st = state_of(Handle::Axis(i));
                let ring_boost = if st > 0.5 { 1.03 } else { 1.0 };
                let (entity, ref mat) = rig.rotate_rings[i];
                let t = Transform {
                    translation: frame.pivot,
                    rotation: frame.rotation * axis_orientation(i),
                    scale: Vec3::splat(frame.size * ring_boost),
                };
                show_part(entity, mat, t, st, 0.96, 0.00018, false);
            }

            // Small luminous center pivot bead for clear rotation reference.
            let orb_t = Transform {
                translation: frame.pivot,
                rotation: Quat::IDENTITY,
                scale: Vec3::splat(frame.size * 0.45),
            };
            show_part(
                rig.center_orb.0,
                &rig.center_orb.1,
                orb_t,
                0.0,
                0.52,
                0.00028,
                false,
            );
        }
    }
}

/// Screen-space Liquid Glass overlays for the gizmo: rotation silhouette halo,
/// active rotation wedge, axis rail guides, hover badges and live drag readout.
fn draw_gizmo_overlay(
    mut contexts: EguiContexts,
    hud: Res<GizmoHud>,
    capture: Res<Capture>,
    mut glass: ResMut<GlassSurfaces>,
    camera: Single<(&Camera, &GlobalTransform), With<ViewportCamera>>,
) -> Result {
    if !hud.active || capture.hiding() {
        return Ok(());
    }
    let Some(frame) = hud.frame else {
        return Ok(());
    };
    let ctx = contexts.ctx_mut()?;
    let ppp = ctx.pixels_per_point();
    let (camera, cam_xform) = *camera;
    let project = |p: Vec3| -> Option<Pos2> {
        let v = camera.world_to_viewport(cam_xform, p).ok()?;
        Some(pos2(v.x, v.y))
    };

    let painter = ctx.layer_painter(egui::LayerId::new(
        egui::Order::Background,
        egui::Id::new("gizmo_hud"),
    ));

    // Subtle frosted outer ring silhouette in Rotate mode (spatial trackball rim).
    if hud.mode == GizmoMode::Rotate
        && let Some(center) = project(frame.pivot)
    {
        let r = GIZMO_PX * RING_RADIUS * 1.07;
        painter.circle_stroke(
            center,
            r,
            Stroke::new(1.25, Color32::from_rgba_unmultiplied(215, 228, 255, 58)),
        );
    }

    // Active drag visual guides + live Liquid Glass numeric readout pill.
    if let Some(drag) = &hud.drag {
        let accent = drag.handle.accent();
        match (drag.mode, drag.handle) {
            (GizmoMode::Translate, Handle::Axis(i)) => {
                let axis = drag.start_frame.axis(i);
                let span = drag.start_frame.size * 18.0;
                if let (Some(a), Some(b)) = (
                    project(drag.start_frame.pivot - axis * span),
                    project(drag.start_frame.pivot + axis * span),
                ) {
                    painter.line_segment(
                        [a, b],
                        Stroke::new(
                            1.25,
                            Color32::from_rgba_unmultiplied(
                                accent.r(),
                                accent.g(),
                                accent.b(),
                                110,
                            ),
                        ),
                    );
                }
                if let (Some(s), Some(c)) = (
                    project(drag.start_frame.pivot),
                    project(drag.start_frame.pivot + drag.delta_world),
                ) {
                    painter.circle_filled(s, 3.5, Color32::from_white_alpha(190));
                    painter.line_segment([s, c], Stroke::new(2.0, accent));
                }
                let signed = drag.delta_world.dot(axis);
                let name = if drag.out { "Out" } else { ["X", "Y", "Z"][i] };
                let text = format!("{name}  {signed:+.3} m");
                paint_gizmo_pill(ctx, &mut glass, ppp, accent, &text, project(frame.pivot));
            }
            (GizmoMode::Translate, Handle::Plane(i)) => {
                if let (Some(s), Some(c)) = (
                    project(drag.start_frame.pivot),
                    project(drag.start_frame.pivot + drag.delta_world),
                ) {
                    painter.circle_filled(s, 3.5, Color32::from_white_alpha(190));
                    painter.line_segment([s, c], Stroke::new(1.6, accent));
                }
                let local = drag.start_frame.rotation.inverse() * drag.delta_world;
                let (u, v) = ((i + 1) % 3, (i + 2) % 3);
                let names = ["X", "Y", "Z"];
                let text = format!(
                    "{} {:+.2}  {} {:+.2} m",
                    names[u], local[u], names[v], local[v]
                );
                paint_gizmo_pill(ctx, &mut glass, ppp, accent, &text, project(frame.pivot));
            }
            (GizmoMode::Translate, Handle::Center) => {
                if let (Some(s), Some(c)) = (
                    project(drag.start_frame.pivot),
                    project(drag.start_frame.pivot + drag.delta_world),
                ) {
                    painter.circle_filled(s, 3.5, Color32::from_white_alpha(190));
                    painter.line_segment([s, c], Stroke::new(1.5, Color32::from_white_alpha(180)));
                }
                let d = drag.delta_world;
                let text = format!("{:+.2}, {:+.2}, {:+.2} m", d.x, d.y, d.z);
                paint_gizmo_pill(ctx, &mut glass, ppp, accent, &text, project(frame.pivot));
            }
            (GizmoMode::Rotate, Handle::Axis(i)) => {
                let axis = drag.start_frame.axis(i);
                let radius = frame.size * RING_RADIUS;
                if let (Some(r0), Some(center_2d)) = (drag.start_radial, project(frame.pivot)) {
                    let r1 = Quat::from_axis_angle(axis, drag.angle_rad) * r0;
                    // Draw filled translucent sweep sector in screen space.
                    let steps =
                        ((drag.angle_rad.abs().to_degrees() / 4.0).ceil() as usize).clamp(4, 90);
                    let mut prev = project(frame.pivot + r0 * radius);
                    let fill =
                        Color32::from_rgba_unmultiplied(accent.r(), accent.g(), accent.b(), 58);
                    for s in 1..=steps {
                        let a = drag.angle_rad * (s as f32 / steps as f32);
                        let p = frame.pivot + (Quat::from_axis_angle(axis, a) * r0) * radius;
                        if let (Some(p0), Some(p1)) = (prev, project(p)) {
                            painter.add(egui::Shape::convex_polygon(
                                vec![center_2d, p0, p1],
                                fill,
                                Stroke::NONE,
                            ));
                            prev = Some(p1);
                        }
                    }
                    if let Some(p0) = project(frame.pivot + r0 * radius) {
                        painter.line_segment(
                            [center_2d, p0],
                            Stroke::new(1.4, Color32::from_white_alpha(150)),
                        );
                    }
                    if let Some(p1) = project(frame.pivot + r1 * radius) {
                        painter.line_segment([center_2d, p1], Stroke::new(2.0, accent));
                        painter.circle_filled(p1, 3.5, Color32::WHITE);
                    }
                }
                let text = format!(
                    "{}  {:+.1}°",
                    ["X", "Y", "Z"][i],
                    drag.angle_rad.to_degrees()
                );
                paint_gizmo_pill(ctx, &mut glass, ppp, accent, &text, project(frame.pivot));
            }
            (GizmoMode::Scale, handle) => {
                let text = format!(
                    "{}  {:.2}×",
                    handle.short_label(GizmoMode::Scale),
                    drag.scale_factor
                );
                paint_gizmo_pill(ctx, &mut glass, ppp, accent, &text, project(frame.pivot));
            }
            _ => {}
        }
    } else if let Some(hovered) = hud.hovered {
        // Subtle floating axis tag beside the hovered handle.
        let anchor = match (hud.mode, hovered) {
            (GizmoMode::Translate | GizmoMode::Scale, Handle::Axis(i)) => {
                project(frame.pivot + frame.axis(i) * (frame.size * 1.15))
            }
            (GizmoMode::Translate | GizmoMode::Scale, Handle::Plane(i)) => {
                let (u, v) = frame.plane_axes(i);
                let mid = (PLANE_MIN + PLANE_MAX) * 0.5;
                project(frame.pivot + (u + v) * (frame.size * mid)).map(|p| p + vec2(0.0, -22.0))
            }
            (GizmoMode::Rotate, Handle::Axis(_)) => ctx
                .input(|i| i.pointer.latest_pos())
                .map(|p| p + vec2(16.0, -16.0)),
            (_, Handle::Center) => project(frame.pivot).map(|p| p + vec2(0.0, -28.0)),
            _ => None,
        };
        if let Some(pos) = anchor {
            let label = hovered.short_label(hud.mode);
            let accent = hovered.accent();
            let galley =
                painter.layout_no_wrap(label.to_owned(), FontId::proportional(12.5), accent);
            let pill = egui::Rect::from_center_size(pos, galley.size() + vec2(14.0, 6.0));
            painter.rect_filled(
                pill,
                crate::workspace::chrome::CONTROL_RADIUS,
                Color32::from_rgb(18, 22, 30),
            );
            painter.rect_stroke(
                pill,
                crate::workspace::chrome::CONTROL_RADIUS,
                Stroke::new(
                    1.0,
                    Color32::from_rgba_unmultiplied(accent.r(), accent.g(), accent.b(), 150),
                ),
                egui::StrokeKind::Inside,
            );
            painter.galley(
                pos2(
                    pill.center().x - galley.size().x * 0.5,
                    pill.center().y - galley.size().y * 0.5,
                ),
                galley,
                accent,
            );
        }
    }

    Ok(())
}

/// Floating Liquid Glass numeric readout pill while dragging the gizmo.
fn paint_gizmo_pill(
    ctx: &egui::Context,
    glass: &mut GlassSurfaces,
    ppp: f32,
    accent: Color32,
    text: &str,
    fallback: Option<Pos2>,
) {
    let anchor = ctx
        .input(|i| i.pointer.latest_pos())
        .map(|p| p + vec2(20.0, -24.0))
        .or_else(|| fallback.map(|p| p + vec2(0.0, -48.0)));
    let Some(pos) = anchor else {
        return;
    };
    let area = egui::Area::new(egui::Id::new("gizmo_live_readout"))
        .order(egui::Order::Tooltip)
        .interactable(false)
        .fixed_pos(pos)
        .show(ctx, |ui| {
            crate::workspace::chrome::glass_frame(
                crate::workspace::chrome::CONTROL_RADIUS,
                egui::Margin::symmetric(10, 5),
            )
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    let (dot, _) = ui.allocate_exact_size(vec2(7.0, 7.0), egui::Sense::hover());
                    ui.painter().circle_filled(dot.center(), 3.5, accent);
                    ui.label(
                        egui::RichText::new(text)
                            .monospace()
                            .size(13.0)
                            .color(Color32::from_rgb(245, 248, 255)),
                    );
                });
            });
        });
    glass.push_logical(
        area.response.rect,
        f32::from(crate::workspace::chrome::CONTROL_RADIUS),
        GlassKind::Pill,
        ppp,
    );
}

// ---------------------------------------------------------------------------
// Procedural smooth 3D gizmo meshes (built once at startup)
// ---------------------------------------------------------------------------

struct MeshBuilder {
    positions: Vec<[f32; 3]>,
    normals: Vec<[f32; 3]>,
    indices: Vec<u32>,
}

impl MeshBuilder {
    fn new() -> Self {
        Self {
            positions: Vec::new(),
            normals: Vec::new(),
            indices: Vec::new(),
        }
    }

    fn push_vertex(&mut self, p: Vec3, n: Vec3) -> u32 {
        let idx = self.positions.len() as u32;
        self.positions.push(p.to_array());
        self.normals.push(n.normalize_or(Vec3::Y).to_array());
        idx
    }

    fn push_tri(&mut self, a: u32, b: u32, c: u32) {
        self.indices.extend_from_slice(&[a, b, c]);
    }

    fn push_quad(&mut self, a: u32, b: u32, c: u32, d: u32) {
        self.push_tri(a, b, c);
        self.push_tri(a, c, d);
    }

    /// Lathe surface of revolution along `+Y` from profile `(radius, y)` rings.
    fn add_lathe(&mut self, profile: &[(f32, f32)], segments: usize) {
        for w in profile.windows(2) {
            let (r0, y0) = w[0];
            let (r1, y1) = w[1];
            let dr = r1 - r0;
            let dy = y1 - y0;
            // Outward radial normal perpendicular to the profile segment.
            let seg_len = (dr * dr + dy * dy).sqrt().max(1e-6);
            let nr = dy / seg_len;
            let ny = -dr / seg_len;
            let base = self.positions.len() as u32;
            for s in 0..=segments {
                let a = TAU * s as f32 / segments as f32;
                let (sa, ca) = a.sin_cos();
                let n = Vec3::new(ca * nr, ny, sa * nr);
                self.push_vertex(Vec3::new(ca * r0, y0, sa * r0), n);
                self.push_vertex(Vec3::new(ca * r1, y1, sa * r1), n);
            }
            for s in 0..segments as u32 {
                let i = base + s * 2;
                self.push_quad(i, i + 1, i + 3, i + 2);
            }
        }
    }

    fn add_box(&mut self, center: Vec3, half: Vec3) {
        let faces = [
            (Vec3::X, Vec3::Y, Vec3::Z),
            (Vec3::NEG_X, Vec3::Y, Vec3::NEG_Z),
            (Vec3::Y, Vec3::Z, Vec3::X),
            (Vec3::NEG_Y, Vec3::X, Vec3::Z),
            (Vec3::Z, Vec3::X, Vec3::Y),
            (Vec3::NEG_Z, Vec3::Y, Vec3::X),
        ];
        for (n, u, v) in faces {
            let c = center + n * (n.abs().dot(half));
            let su = u * (u.abs().dot(half));
            let sv = v * (v.abs().dot(half));
            let a = self.push_vertex(c - su - sv, n);
            let b = self.push_vertex(c + su - sv, n);
            let d = self.push_vertex(c + su + sv, n);
            let e = self.push_vertex(c - su + sv, n);
            self.push_quad(a, b, d, e);
        }
    }

    fn finish(self) -> Mesh {
        let mut mesh = Mesh::new(PrimitiveTopology::TriangleList, default());
        mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, self.positions);
        mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, self.normals);
        mesh.insert_indices(Indices::U32(self.indices));
        mesh
    }
}

/// Sleek tapered cylindrical shaft + sculpted arrow cone along `+Y` (0.15..1.05).
fn build_arrow_mesh() -> Mesh {
    let mut b = MeshBuilder::new();
    let profile = [
        (0.0, 0.14),
        (0.018, 0.15),
        (0.023, 0.175),
        (0.020, 0.72),
        (0.068, 0.72),
        (0.070, 0.738),
        (0.005, 1.040),
        (0.0, 1.048),
    ];
    b.add_lathe(&profile, 28);
    b.finish()
}

/// Sleek shaft + chamfered/rounded 3D cube tip for Scale mode along `+Y`.
fn build_scale_handle_mesh() -> Mesh {
    let mut b = MeshBuilder::new();
    let shaft = [(0.0, 0.15), (0.017, 0.16), (0.021, 0.18), (0.019, 0.85)];
    b.add_lathe(&shaft, 24);

    // Sculpted chamfered cube at y = 0.91 (core + beveled outer caps).
    let center = Vec3::new(0.0, 0.91, 0.0);
    let h = 0.060;
    let bevel = 0.014;
    let inner = h - bevel;
    // Build a smooth rounded-box by projecting a subdivided cube onto a superellipsoid.
    let res = 4usize;
    let faces = [
        (Vec3::X, Vec3::Y, Vec3::Z),
        (Vec3::NEG_X, Vec3::Y, Vec3::NEG_Z),
        (Vec3::Y, Vec3::Z, Vec3::X),
        (Vec3::NEG_Y, Vec3::X, Vec3::Z),
        (Vec3::Z, Vec3::X, Vec3::Y),
        (Vec3::NEG_Z, Vec3::Y, Vec3::X),
    ];
    for (n, u, v) in faces {
        let base = b.positions.len() as u32;
        for iy in 0..=res {
            let ty = iy as f32 / res as f32 * 2.0 - 1.0;
            for ix in 0..=res {
                let tx = ix as f32 / res as f32 * 2.0 - 1.0;
                let p_cube = (n + u * tx + v * ty) * h;
                let clamped = p_cube.clamp(Vec3::splat(-inner), Vec3::splat(inner));
                let delta = p_cube - clamped;
                let dir = delta.normalize_or(n);
                let p = center + clamped + dir * bevel;
                b.push_vertex(p, dir);
            }
        }
        let stride = (res + 1) as u32;
        for iy in 0..res as u32 {
            for ix in 0..res as u32 {
                let a = base + iy * stride + ix;
                b.push_quad(a, a + 1, a + stride + 1, a + stride);
            }
        }
    }
    b.finish()
}

/// Double-sided rounded translucent plane tab in XZ over `[PLANE_MIN, PLANE_MAX]`.
fn build_plane_tab_mesh() -> Mesh {
    let mut b = MeshBuilder::new();
    let lo = PLANE_MIN;
    let hi = PLANE_MAX;
    let r = 0.022;
    let mut ring = Vec::new();
    let corners = [
        (hi - r, lo + r, -FRAC_PI_2),
        (hi - r, hi - r, 0.0),
        (lo + r, hi - r, FRAC_PI_2),
        (lo + r, lo + r, std::f32::consts::PI),
    ];
    for (cx, cz, start) in corners {
        for s in 0..=4 {
            let a = start + FRAC_PI_2 * s as f32 / 4.0;
            ring.push(Vec3::new(cx + a.cos() * r, 0.0, cz + a.sin() * r));
        }
    }
    let center = Vec3::new((lo + hi) * 0.5, 0.0, (lo + hi) * 0.5);
    // Front (+Y) and back (-Y) fans so the glass tab reads cleanly from either side.
    for normal in [Vec3::Y, Vec3::NEG_Y] {
        let c_idx = b.push_vertex(center, normal);
        let first = b.positions.len() as u32;
        for &p in &ring {
            b.push_vertex(p, normal);
        }
        let n = ring.len() as u32;
        for i in 0..n {
            let a = first + i;
            let next = first + (i + 1) % n;
            if normal.y > 0.0 {
                b.push_tri(c_idx, next, a);
            } else {
                b.push_tri(c_idx, a, next);
            }
        }
    }
    b.finish()
}

/// Delicate L-shaped solid corner rim hugging the outer two edges of a plane tab.
fn build_plane_rim_mesh() -> Mesh {
    let mut b = MeshBuilder::new();
    let thickness = 0.0075;
    let span = (PLANE_MAX - PLANE_MIN) * 0.5;
    let mid = (PLANE_MIN + PLANE_MAX) * 0.5;
    b.add_box(
        Vec3::new(PLANE_MAX, 0.0, mid),
        Vec3::new(thickness, thickness, span + thickness),
    );
    b.add_box(
        Vec3::new(mid, 0.0, PLANE_MAX),
        Vec3::new(span + thickness, thickness, thickness),
    );
    b.finish()
}

/// Smooth 3D torus lying in the XZ plane (axis `+Y`), for Rotate rings.
fn build_torus_mesh(major_r: f32, minor_r: f32, major_seg: usize, minor_seg: usize) -> Mesh {
    let mut b = MeshBuilder::new();
    for i in 0..=major_seg {
        let u = TAU * i as f32 / major_seg as f32;
        let (su, cu) = u.sin_cos();
        let radial = Vec3::new(cu, 0.0, su);
        let ring_center = radial * major_r;
        for j in 0..=minor_seg {
            let v = TAU * j as f32 / minor_seg as f32;
            let (sv, cv) = v.sin_cos();
            let normal = radial * cv + Vec3::Y * sv;
            b.push_vertex(ring_center + normal * minor_r, normal);
        }
    }
    let stride = (minor_seg + 1) as u32;
    for i in 0..major_seg as u32 {
        for j in 0..minor_seg as u32 {
            let a = i * stride + j;
            let c = (i + 1) * stride + j;
            b.push_quad(a, a + 1, c + 1, c);
        }
    }
    b.finish()
}
