//! Placeable cinematic cameras, preview switching (viewport & picture-in-picture),
//! independent editor navigation, frustum gizmos, and composition guides.
//!
//! ## Export Compatibility
//! Every placed camera is a normal scene object (`ObjectId`, `Name`, `Transform`,
//! [`SceneCamera`]) carrying Bevy's [`Camera3d`] and [`Projection`] components
//! (with `Camera::is_active = false` unless previewed). That keeps inactive
//! cameras free on the GPU while allowing glTF export to pick up every placed
//! camera automatically.

pub mod guides;
pub(crate) mod ui;

use bevy::anti_alias::smaa::{Smaa, SmaaPreset};
use bevy::camera::visibility::VisibilitySystems;
use bevy::camera::{CameraUpdateSystems, Exposure, Hdr, Viewport};
use bevy::core_pipeline::prepass::DepthPrepass;
use bevy::core_pipeline::tonemapping::Tonemapping;
use bevy::light::{
    AtmosphereEnvironmentMapLight, EnvironmentMapLight, GeneratedEnvironmentMapLight,
    NotShadowCaster, Skybox,
};
use bevy::pbr::AtmosphereSettings;
use bevy::post_process::bloom::Bloom;
use bevy::post_process::dof::{DepthOfField, DepthOfFieldMode};
use bevy::prelude::*;
use bevy::render::view::ColorGrading;
use bevy::window::PrimaryWindow;
use bevy_egui::egui;

pub use self::guides::CompositionGuides;
use crate::camera::{SafeViewport, ViewportCamera};
use crate::glass::LiquidGlassTarget;
use crate::history::{Change, History, ObjectSnapshot, Transaction};
use crate::lighting::HdriEnvironment;
use crate::look::Look;
use crate::scene::{ObjectId, ObjectIds};
use crate::selection::{Selected, SelectionCounter};
use crate::views::ViewMode;

/// Minimum allowed near clipping plane distance, in metres.
pub const MIN_NEAR_CLIP: f32 = 0.001;
/// Maximum allowed near clipping plane distance, in metres.
pub const MAX_NEAR_CLIP: f32 = 100.0;
/// Minimum allowed separation between near and far clipping planes, in metres.
pub const MIN_CLIP_SPAN: f32 = 0.01;
/// Maximum allowed far clipping plane distance, in metres.
pub const MAX_FAR_CLIP: f32 = 100_000.0;

pub struct CamerasPlugin;

impl Plugin for CamerasPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<CameraPreview>()
            .init_resource::<EditorGuides>()
            .add_message::<SpawnCameraRequest>()
            .add_message::<SwitchCameraRequest>()
            .add_message::<AlignCameraToViewRequest>()
            .init_gizmo_group::<CameraOverlayGizmos>()
            .add_systems(
                Update,
                (
                    spawn_requested_cameras,
                    apply_switch_requests,
                    apply_align_to_view,
                    sync_scene_cameras,
                )
                    .chain(),
            )
            .add_systems(
                PostUpdate,
                (
                    sync_camera_preview
                        .after(crate::look::apply_look)
                        .after(crate::lighting::hdri::apply_hdri_environment)
                        .after(crate::camera::fit_viewport_camera)
                        .before(CameraUpdateSystems),
                    lend_view
                        .after(TransformSystems::Propagate)
                        .after(CameraUpdateSystems)
                        .before(VisibilitySystems::UpdateFrusta),
                    draw_camera_gizmos.after(TransformSystems::Propagate),
                ),
            );
    }
}

/// Custom gizmo group for camera frustum wireframes (automatically hidden during
/// clean viewport captures by `crate::look::run_capture`).
#[derive(Default, Reflect, GizmoConfigGroup)]
struct CameraOverlayGizmos;

/// Standard cinema & photography sensor gate presets (width × height in mm).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SensorPreset {
    #[default]
    FullFrame,
    Super35,
    ApsC,
    MicroFourThirds,
    MediumFormat,
    Custom,
}

impl SensorPreset {
    pub const ALL: [Self; 6] = [
        Self::FullFrame,
        Self::Super35,
        Self::ApsC,
        Self::MicroFourThirds,
        Self::MediumFormat,
        Self::Custom,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::FullFrame => "Full Frame (36×24 mm)",
            Self::Super35 => "Super 35 (24.89×18.66 mm)",
            Self::ApsC => "APS-C (23.5×15.6 mm)",
            Self::MicroFourThirds => "Micro 4/3 (17.3×13 mm)",
            Self::MediumFormat => "Medium Format (43.8×32.9 mm)",
            Self::Custom => "Custom",
        }
    }

    /// Physical `(width_mm, height_mm)` for built-in presets.
    pub fn dimensions_mm(self) -> Option<(f32, f32)> {
        match self {
            Self::FullFrame => Some((36.0, 24.0)),
            Self::Super35 => Some((24.89, 18.66)),
            Self::ApsC => Some((23.5, 15.6)),
            Self::MicroFourThirds => Some((17.3, 13.0)),
            Self::MediumFormat => Some((43.8, 32.9)),
            Self::Custom => None,
        }
    }
}

/// Target aspect ratio of a placed camera frame.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum CameraAspect {
    Free,
    #[default]
    Wide16x9,
    Scope239,
    Cinema185,
    Classic4x3,
    Square1x1,
    Portrait4x5,
    Sensor,
    Custom(f32),
}

impl CameraAspect {
    pub const PRESETS: [Self; 8] = [
        Self::Free,
        Self::Wide16x9,
        Self::Scope239,
        Self::Cinema185,
        Self::Classic4x3,
        Self::Square1x1,
        Self::Portrait4x5,
        Self::Sensor,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Free => "View",
            Self::Wide16x9 => "16:9",
            Self::Scope239 => "2.39:1",
            Self::Cinema185 => "1.85:1",
            Self::Classic4x3 => "4:3",
            Self::Square1x1 => "1:1",
            Self::Portrait4x5 => "4:5",
            Self::Sensor => "Frame shape",
            Self::Custom(_) => "Custom",
        }
    }

    /// Concrete `width / height` ratio for letterboxing/captures, or `None` when free.
    pub fn ratio(self, sensor_width_mm: f32, sensor_height_mm: f32) -> Option<f32> {
        match self {
            Self::Free => None,
            Self::Wide16x9 => Some(16.0 / 9.0),
            Self::Scope239 => Some(2.39),
            Self::Cinema185 => Some(1.85),
            Self::Classic4x3 => Some(4.0 / 3.0),
            Self::Square1x1 => Some(1.0),
            Self::Portrait4x5 => Some(0.8),
            Self::Sensor => Some(sensor_width_mm.max(1.0) / sensor_height_mm.max(1.0)),
            Self::Custom(r) => Some(if r.is_finite() {
                r.clamp(0.25, 4.0)
            } else {
                16.0 / 9.0
            }),
        }
    }
}

/// Converts focal length and sensor height (both in mm) into vertical FOV in radians.
pub fn focal_length_to_vfov_rad(focal_length_mm: f32, sensor_height_mm: f32) -> f32 {
    let f = if focal_length_mm.is_finite() {
        focal_length_mm.clamp(1.0, 2000.0)
    } else {
        35.0
    };
    let h = if sensor_height_mm.is_finite() {
        sensor_height_mm.clamp(1.0, 200.0)
    } else {
        24.0
    };
    2.0 * (0.5 * h / f).atan()
}

/// Converts vertical FOV (in radians) and sensor height (in mm) back into focal length (in mm).
pub fn vfov_rad_to_focal_length(vfov_rad: f32, sensor_height_mm: f32) -> f32 {
    let fov = if vfov_rad.is_finite() {
        vfov_rad.clamp(1.0_f32.to_radians(), 170.0_f32.to_radians())
    } else {
        45.0_f32.to_radians()
    };
    let h = if sensor_height_mm.is_finite() {
        sensor_height_mm.clamp(1.0, 200.0)
    } else {
        24.0
    };
    (0.5 * h) / (0.5 * fov).tan()
}

/// Validates and clamps `(near, far)` clipping planes so `near > 0` and `far > near`.
pub fn validate_clip_planes(near: f32, far: f32) -> (f32, f32) {
    let near = if near.is_finite() && near > 0.0 {
        near.clamp(MIN_NEAR_CLIP, MAX_NEAR_CLIP)
    } else {
        0.1
    };
    let min_far = near + MIN_CLIP_SPAN;
    let far = if far.is_finite() && far > 0.0 {
        far.clamp(min_far, MAX_FAR_CLIP)
    } else {
        1000.0_f32.max(min_far)
    };
    (near, far)
}

/// Canonical architectural parameters of a placeable cinematic camera.
#[derive(Component, Clone, Copy, Debug, PartialEq)]
pub struct SceneCamera {
    pub sensor_preset: SensorPreset,
    pub sensor_width_mm: f32,
    pub sensor_height_mm: f32,
    pub focal_length_mm: f32,
    pub aspect: CameraAspect,
    pub near: f32,
    pub far: f32,
    pub depth_of_field: bool,
    pub focus_distance: f32,
    pub aperture_f_stops: f32,
    pub guides: CompositionGuides,
}

impl Default for SceneCamera {
    fn default() -> Self {
        Self {
            sensor_preset: SensorPreset::FullFrame,
            sensor_width_mm: 36.0,
            sensor_height_mm: 24.0,
            focal_length_mm: 35.0,
            aspect: CameraAspect::Wide16x9,
            near: 0.1,
            far: 1000.0,
            depth_of_field: false,
            focus_distance: 6.0,
            aperture_f_stops: 2.8,
            guides: CompositionGuides {
                rule_of_thirds: true,
                golden_ratio: false,
                center: false,
                safe_areas: false,
            },
        }
    }
}

impl SceneCamera {
    pub fn apply_sensor_preset(&mut self, preset: SensorPreset) {
        self.sensor_preset = preset;
        if let Some((w, h)) = preset.dimensions_mm() {
            self.sensor_width_mm = w;
            self.sensor_height_mm = h;
        }
    }

    pub fn vertical_fov_rad(self) -> f32 {
        focal_length_to_vfov_rad(self.focal_length_mm, self.sensor_height_mm)
    }

    pub fn vertical_fov_deg(self) -> f32 {
        self.vertical_fov_rad().to_degrees()
    }

    /// Updates `focal_length_mm` to match a requested vertical FOV in degrees,
    /// keeping focal length and FOV mutually consistent.
    pub fn set_vertical_fov_deg(&mut self, vfov_deg: f32) {
        self.focal_length_mm =
            vfov_rad_to_focal_length(vfov_deg.to_radians(), self.sensor_height_mm)
                .clamp(4.0, 500.0);
    }

    pub fn horizontal_fov_deg(self) -> f32 {
        let ratio = self.export_aspect_ratio();
        let half_v = self.vertical_fov_rad() * 0.5;
        (2.0 * (half_v.tan() * ratio).atan()).to_degrees()
    }

    pub fn validated_clip(self) -> (f32, f32) {
        validate_clip_planes(self.near, self.far)
    }

    /// Concrete aspect ratio for letterboxing & captures (`None` when `Free`).
    pub fn frame_aspect_ratio(self) -> Option<f32> {
        self.aspect
            .ratio(self.sensor_width_mm, self.sensor_height_mm)
    }

    /// Concrete aspect ratio for frustum visualization, PiP, and glTF camera export.
    pub fn export_aspect_ratio(self) -> f32 {
        self.frame_aspect_ratio()
            .unwrap_or_else(|| self.sensor_width_mm.max(1.0) / self.sensor_height_mm.max(1.0))
    }

    /// Builds the synchronized Bevy [`PerspectiveProjection`].
    pub fn to_perspective_projection(self) -> PerspectiveProjection {
        let (near, far) = self.validated_clip();
        PerspectiveProjection {
            fov: self.vertical_fov_rad(),
            aspect_ratio: self.export_aspect_ratio(),
            near,
            far,
            ..default()
        }
    }

    /// Builds Bevy's [`DepthOfField`] component for this camera's lens and sensor.
    pub fn to_depth_of_field(self) -> DepthOfField {
        DepthOfField {
            mode: DepthOfFieldMode::Bokeh,
            focal_distance: self.focus_distance.clamp(0.1, 500.0),
            sensor_height: self.sensor_height_mm.clamp(1.0, 200.0) / 1000.0,
            aperture_f_stops: self.aperture_f_stops.clamp(0.7, 32.0),
            ..default()
        }
    }
}

/// How an active placed camera is previewed in the editor.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PreviewMode {
    /// Placed camera renders full-window; editor camera is paused (transform untouched).
    #[default]
    Viewport,
    /// Editor camera stays active full-window; placed camera renders in a corner inset.
    PictureInPicture,
}

/// Active camera preview state.
#[derive(Resource, Default, Clone, Debug, PartialEq)]
pub struct CameraPreview {
    /// Stable [`ObjectId`] of the previewed placed camera, or `None` for the editor camera.
    pub active: Option<ObjectId>,
    pub mode: PreviewMode,
    /// Logical egui rect of the live PiP inset (when active in PiP mode) for framing UI.
    pub pip_rect: Option<egui::Rect>,
}

impl CameraPreview {
    /// Returns `true` when a placed camera currently occupies the full viewport,
    /// pausing the editor camera without altering its transform.
    pub fn blocks_editor_camera(&self) -> bool {
        self.active.is_some() && self.mode == PreviewMode::Viewport
    }
}

/// Extra composition guide toggles for the editor camera (extending `Look.thirds`).
#[derive(Resource, Default, Clone, Copy, Debug, PartialEq, Eq)]
pub struct EditorGuides {
    pub golden_ratio: bool,
    pub center: bool,
    pub safe_areas: bool,
}

/// Spawn a new placed camera aligned to the current editor view.
#[derive(Message, Clone, Copy, Debug, Default)]
pub struct SpawnCameraRequest;

/// Switch camera preview to `Some(id)` or return to the editor camera (`None`).
#[derive(Message, Clone, Copy, Debug, PartialEq, Eq)]
pub struct SwitchCameraRequest(pub Option<ObjectId>);

/// Explicitly align a placed camera's transform to the current editor view (undoable).
#[derive(Message, Clone, Copy, Debug, PartialEq, Eq)]
pub struct AlignCameraToViewRequest(pub ObjectId);

/// Marker attached once a placed camera has received its Bevy `Camera3d`,
/// `Projection`, and selectable proxy mesh.
#[derive(Component)]
struct CameraProxy;

/// Builds a sleek camera body mesh placed strictly behind the lens plane
/// (`z >= +0.05 m`) so looking through the camera along `-Z` never sees its own proxy.
fn build_camera_proxy_mesh() -> Mesh {
    let mut mesh = Mesh::from(Cuboid::new(0.22, 0.16, 0.28));
    mesh.translate_by(Vec3::new(0.0, 0.0, 0.19));
    mesh
}

fn camera_proxy_material() -> StandardMaterial {
    StandardMaterial {
        base_color: Color::srgb(0.18, 0.20, 0.23),
        metallic: 0.45,
        perceptual_roughness: 0.45,
        ..default()
    }
}

#[allow(clippy::too_many_arguments)]
fn spawn_requested_cameras(
    mut requests: MessageReader<SpawnCameraRequest>,
    mut commands: Commands,
    mut ids: ResMut<ObjectIds>,
    mut counter: ResMut<SelectionCounter>,
    mut history: ResMut<History>,
    editor_cam: Option<Single<&Transform, With<ViewportCamera>>>,
    selected: Query<Entity, With<Selected>>,
    existing: Query<&SceneCamera>,
) {
    let mut count = existing.iter().count();
    for _ in requests.read() {
        let id = ids.next();
        count += 1;
        let name = Name::new(format!("Camera {count}"));
        let transform = editor_cam.as_ref().map_or_else(
            || Transform::from_xyz(4.5, 3.5, 6.0).looking_at(Vec3::new(0.0, 0.4, 0.0), Vec3::Y),
            |t| ***t,
        );
        let cam = SceneCamera::default();

        for entity in &selected {
            commands.entity(entity).remove::<Selected>();
        }
        commands.spawn((
            id,
            name.clone(),
            transform,
            Visibility::Inherited,
            cam,
            counter.next(),
        ));

        let snapshot = ObjectSnapshot {
            id,
            name: Some(name.clone()),
            transform,
            camera: Some(cam),
            ..default()
        };
        history.record(Transaction::new(
            format!("Add {name}"),
            vec![Change::Create(vec![snapshot])],
        ));
    }
}

fn apply_switch_requests(
    mut requests: MessageReader<SwitchCameraRequest>,
    mut preview: ResMut<CameraPreview>,
    cameras: Query<&ObjectId, With<SceneCamera>>,
) {
    for SwitchCameraRequest(target) in requests.read() {
        match target {
            None => preview.active = None,
            Some(id) => {
                if cameras.iter().any(|existing| existing == id) {
                    preview.active = Some(*id);
                }
            }
        }
    }
}

#[allow(clippy::type_complexity)]
fn apply_align_to_view(
    mut requests: MessageReader<AlignCameraToViewRequest>,
    mut history: ResMut<History>,
    editor_cam: Option<Single<&Transform, (With<ViewportCamera>, Without<SceneCamera>)>>,
    mut cameras: Query<(&ObjectId, &mut Transform), With<SceneCamera>>,
) {
    let Some(editor_transform) = editor_cam.map(|t| **t) else {
        for _ in requests.read() {}
        return;
    };
    for AlignCameraToViewRequest(target_id) in requests.read() {
        if let Some((_, mut cam_transform)) = cameras.iter_mut().find(|(id, _)| **id == *target_id)
        {
            let before = *cam_transform;
            let after = editor_transform;
            if before != after {
                *cam_transform = after;
                history.record(Transaction::new(
                    "Align camera to view",
                    vec![Change::Transform {
                        id: *target_id,
                        before,
                        after,
                    }],
                ));
            }
        }
    }
}

/// Synchronizes every [`SceneCamera`] entity with its Bevy [`Camera3d`], [`Camera`],
/// [`Projection`], and selectable proxy mesh.
#[allow(clippy::type_complexity)]
fn sync_scene_cameras(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    preview: Res<CameraPreview>,
    mut cameras: Query<
        (
            Entity,
            &ObjectId,
            &SceneCamera,
            Option<&mut Projection>,
            Option<&CameraProxy>,
        ),
        Or<(Changed<SceneCamera>, Without<CameraProxy>)>,
    >,
) {
    for (entity, id, scene_cam, projection, proxy) in &mut cameras {
        let desired = scene_cam.to_perspective_projection();
        let is_active = preview.active == Some(*id);

        if let Some(mut proj) = projection {
            match &mut *proj {
                Projection::Perspective(persp) => {
                    persp.fov = desired.fov;
                    persp.near = desired.near;
                    persp.far = desired.far;
                    if !is_active {
                        persp.aspect_ratio = desired.aspect_ratio;
                    }
                }
                _ => *proj = Projection::Perspective(desired),
            }
        } else {
            commands
                .entity(entity)
                .insert(Projection::Perspective(desired));
        }

        if proxy.is_none() {
            let mesh_handle = meshes.add(build_camera_proxy_mesh());
            let mat_handle = materials.add(camera_proxy_material());
            commands.entity(entity).insert((
                Camera3d::default(),
                Camera {
                    is_active: false,
                    order: 0,
                    ..default()
                },
                Mesh3d(mesh_handle),
                MeshMaterial3d(mat_handle),
                NotShadowCaster,
                CameraProxy,
            ));
        }
    }
}

#[derive(Default)]
struct PreviewRuntime {
    last_active: Option<Entity>,
    last_mode: PreviewMode,
    editor_had_glass: bool,
}

/// Computes the physical PiP viewport rectangle (clamped strictly inside the window)
/// and its matching logical egui rectangle.
pub(crate) fn compute_pip_rects(
    window_physical: UVec2,
    scale_factor: f32,
    safe: Option<egui::Rect>,
    aspect_ratio: f32,
) -> Option<(Viewport, egui::Rect)> {
    if window_physical.x < 64 || window_physical.y < 64 || scale_factor <= 0.0 {
        return None;
    }
    let ratio = aspect_ratio.clamp(0.4, 3.0);
    let safe_rect = safe.unwrap_or_else(|| {
        egui::Rect::from_min_max(
            egui::pos2(16.0, 64.0),
            egui::pos2(
                window_physical.x as f32 / scale_factor - 16.0,
                window_physical.y as f32 / scale_factor - 56.0,
            ),
        )
    });
    let max_w = (safe_rect.width() * 0.34).clamp(160.0, 340.0);
    let max_h = (safe_rect.height() * 0.34).clamp(110.0, 240.0);
    let (w, h) = if max_w / max_h > ratio {
        (max_h * ratio, max_h)
    } else {
        (max_w, max_w / ratio)
    };
    let margin = 12.0;
    let logical = egui::Rect::from_min_size(
        egui::pos2(safe_rect.left() + margin, safe_rect.bottom() - margin - h),
        egui::vec2(w, h),
    );
    let px_x = (logical.min.x * scale_factor)
        .round()
        .clamp(0.0, (window_physical.x.saturating_sub(2)) as f32) as u32;
    let px_y = (logical.min.y * scale_factor)
        .round()
        .clamp(0.0, (window_physical.y.saturating_sub(2)) as f32) as u32;
    let px_w = ((logical.width() * scale_factor).round() as u32)
        .max(2)
        .min(window_physical.x - px_x);
    let px_h = ((logical.height() * scale_factor).round() as u32)
        .max(2)
        .min(window_physical.y - px_y);
    if px_w < 2 || px_h < 2 {
        return None;
    }
    Some((
        Viewport {
            physical_position: UVec2::new(px_x, px_y),
            physical_size: UVec2::new(px_w, px_h),
            ..default()
        },
        logical,
    ))
}

/// Activates/deactivates placed cameras for Viewport or Picture-in-Picture preview
/// and mirrors active look/HDRI/DoF components without modifying the editor camera transform.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn sync_camera_preview(
    mut commands: Commands,
    mut preview: ResMut<CameraPreview>,
    mut runtime: Local<PreviewRuntime>,
    look: Res<Look>,
    hdri: Res<HdriEnvironment>,
    (view, display): (
        Res<State<ViewMode>>,
        Option<Res<crate::rendering::DisplaySettings>>,
    ),
    safe_viewport: Option<Res<SafeViewport>>,
    window: Option<Single<&Window, With<PrimaryWindow>>>,
    mut editor_cam: Query<
        (
            Entity,
            &mut Camera,
            Option<Ref<Exposure>>,
            Option<Ref<Tonemapping>>,
            Option<Ref<ColorGrading>>,
            Option<Ref<Skybox>>,
            Option<Ref<GeneratedEnvironmentMapLight>>,
            Option<&LiquidGlassTarget>,
            Has<AtmosphereSettings>,
        ),
        (With<ViewportCamera>, Without<SceneCamera>),
    >,
    mut placed: Query<
        (Entity, &ObjectId, Ref<SceneCamera>, &mut Camera),
        (With<Camera3d>, Without<ViewportCamera>),
    >,
) {
    // Resolve active placed camera entity; auto-exit if deleted/undone.
    let active_entity = preview.active.and_then(|target_id| {
        placed
            .iter()
            .find(|(_, id, _, _)| **id == target_id)
            .map(|(e, ..)| e)
    });
    if preview.active.is_some() && active_entity.is_none() {
        preview.active = None;
    }

    // Deactivate previously active placed camera when switching or exiting.
    if let Some(prev) = runtime.last_active
        && Some(prev) != active_entity
        && let Ok((e, _, _, mut cam)) = placed.get_mut(prev)
    {
        cam.is_active = false;
        cam.order = 0;
        cam.viewport = None;
        clear_preview_components(&mut commands, e);
    }

    // Mirror editor camera settings (read-only on Transform!) and manage editor camera active/glass state.
    let mut editor_look = (
        Exposure::default(),
        Tonemapping::default(),
        ColorGrading::default(),
        None::<Skybox>,
        None::<GeneratedEnvironmentMapLight>,
    );
    let lit = display.as_ref().is_none_or(|d| d.shadows);
    let hdri_on = hdri.enabled && lit;
    let mut fresh = look.is_changed()
        || hdri.is_changed()
        || view.is_changed()
        || display.as_ref().is_some_and(|d| d.is_changed());
    let cinematic = look.enabled && lit && *view.get() == ViewMode::Perspective;
    if let Ok((e_ent, mut e_cam, exp, tone, grade, sky, gen_env, has_glass, has_sky)) =
        editor_cam.single_mut()
    {
        if let Some(exp) = exp {
            fresh |= exp.is_changed();
            editor_look.0 = *exp;
        }
        if let Some(tone) = tone {
            fresh |= tone.is_changed();
            editor_look.1 = *tone;
        }
        if let Some(grade) = grade {
            fresh |= grade.is_changed();
            editor_look.2 = (*grade).clone();
        }
        if let Some(sky) = sky {
            fresh |= sky.is_changed();
            editor_look.3 = Some((*sky).clone());
        }
        if let Some(light) = gen_env {
            fresh |= light.is_changed();
            editor_look.4 = Some((*light).clone());
        }

        let blocks_editor = preview.blocks_editor_camera();
        // All cameras take the light of the sky from the first one that has
        // a sky, and one that is not drawn has an empty one: no light.
        if blocks_editor && has_sky {
            commands
                .entity(e_ent)
                .remove::<(AtmosphereSettings, AtmosphereEnvironmentMapLight)>();
        } else if !blocks_editor && !has_sky && cinematic && !hdri_on {
            commands.entity(e_ent).insert((
                AtmosphereSettings::default(),
                AtmosphereEnvironmentMapLight::default(),
            ));
        }
        if blocks_editor {
            if e_cam.is_active {
                e_cam.is_active = false;
            }
            if has_glass.is_some() {
                runtime.editor_had_glass = true;
                commands.entity(e_ent).remove::<LiquidGlassTarget>();
            }
        } else {
            let drawable = window.as_ref().is_none_or(|w| {
                let s = w.physical_size();
                s.x > 0 && s.y > 0
            });
            if e_cam.is_active != drawable {
                e_cam.is_active = drawable;
            }
            if runtime.editor_had_glass && has_glass.is_none() {
                commands.entity(e_ent).insert(LiquidGlassTarget);
                runtime.editor_had_glass = false;
            }
        }
    }

    let Some(target) = active_entity else {
        preview.pip_rect = None;
        runtime.last_active = None;
        return;
    };

    let mode = preview.mode;
    let mode_changed = runtime.last_active != Some(target) || runtime.last_mode != mode;

    if let Ok((e, _, scene_cam, mut cam)) = placed.get_mut(target) {
        let drawable = window.as_ref().is_none_or(|w| {
            let s = w.physical_size();
            s.x > 0 && s.y > 0
        });

        match mode {
            PreviewMode::Viewport => {
                preview.pip_rect = None;
                cam.is_active = drawable;
                cam.order = 0;
                cam.viewport = None;
                commands.entity(e).insert(LiquidGlassTarget);
            }
            PreviewMode::PictureInPicture => {
                let pip = window.as_ref().and_then(|w| {
                    compute_pip_rects(
                        w.physical_size(),
                        w.scale_factor(),
                        safe_viewport.as_ref().and_then(|s| s.0),
                        scene_cam.export_aspect_ratio(),
                    )
                });
                if let Some((vp, logical)) = pip {
                    preview.pip_rect = Some(logical);
                    cam.is_active = drawable;
                    cam.order = 1;
                    cam.viewport = Some(vp);
                } else {
                    preview.pip_rect = None;
                    cam.is_active = false;
                }
                if mode_changed {
                    commands.entity(e).remove::<LiquidGlassTarget>();
                }
            }
        }

        // Inserting the sky's light works it out anew, so this waits until
        // there is something new to show.
        if fresh || mode_changed || scene_cam.is_changed() {
            let mut ent = commands.entity(e);
            ent.insert((editor_look.0, editor_look.1, editor_look.2));
            if cinematic {
                ent.insert((
                    Hdr,
                    Msaa::Off,
                    Smaa {
                        preset: SmaaPreset::High,
                    },
                ));
                crate::look::effects(&mut ent, &look);
                if hdri_on {
                    ent.remove::<(AtmosphereSettings, AtmosphereEnvironmentMapLight)>();
                } else {
                    ent.insert_if_new((
                        AtmosphereSettings::default(),
                        AtmosphereEnvironmentMapLight::default(),
                    ));
                }
            } else {
                crate::look::plain(&mut ent);
                ent.remove::<(Hdr, Smaa, AtmosphereSettings, AtmosphereEnvironmentMapLight)>()
                    .insert(Msaa::Sample4);
            }
            if scene_cam.depth_of_field {
                ent.insert((DepthPrepass, scene_cam.to_depth_of_field()));
            } else {
                ent.remove::<DepthOfField>();
            }
            if hdri_on {
                if let Some(sky) = editor_look.3 {
                    ent.insert(sky);
                } else {
                    ent.remove::<Skybox>();
                }
                if let Some(gen_env) = editor_look.4 {
                    ent.insert(gen_env);
                }
            } else {
                ent.remove::<Skybox>();
                if !cinematic {
                    ent.remove::<(GeneratedEnvironmentMapLight, EnvironmentMapLight)>();
                }
            }
        }
    }

    runtime.last_active = Some(target);
    runtime.last_mode = mode;
}

/// While a placed camera fills the viewport, the paused editor camera sees
/// what it sees: every tool asks the editor camera what is under the pointer.
/// Only the values worked out each frame are lent. The editor camera's own
/// `Transform` and `Projection` stay as they are, and count again afterwards.
#[allow(clippy::type_complexity)]
pub(crate) fn lend_view(
    preview: Res<CameraPreview>,
    mut lent: Local<bool>,
    mut editor: Query<
        (&Transform, &Projection, &mut GlobalTransform, &mut Camera),
        (With<ViewportCamera>, Without<SceneCamera>),
    >,
    placed: Query<(&ObjectId, &GlobalTransform, &Camera), With<SceneCamera>>,
) {
    let Ok((own, projection, mut view, mut camera)) = editor.single_mut() else {
        return;
    };
    let shown = preview
        .active
        .filter(|_| preview.blocks_editor_camera())
        .and_then(|id| placed.iter().find(|(other, ..)| **other == id));
    let (to, clip) = match shown {
        Some((_, to, shown)) => (*to, shown.computed.clip_from_view),
        None if *lent => (GlobalTransform::from(*own), projection.get_clip_from_view()),
        None => return,
    };
    *lent = shown.is_some();
    view.set_if_neq(to);
    if camera.computed.clip_from_view != clip {
        camera.computed.clip_from_view = clip;
    }
}

fn clear_preview_components(commands: &mut Commands, entity: Entity) {
    crate::look::plain(&mut commands.entity(entity));
    commands.entity(entity).remove::<(
        LiquidGlassTarget,
        DepthOfField,
        DepthPrepass,
        Skybox,
        GeneratedEnvironmentMapLight,
        EnvironmentMapLight,
        AtmosphereSettings,
        AtmosphereEnvironmentMapLight,
        Hdr,
        Bloom,
        Smaa,
    )>();
}

/// Draws 3D viewing frustum gizmos for placed cameras (skipped for a camera
/// currently occupying the full viewport).
fn draw_camera_gizmos(
    mut gizmos: Gizmos<CameraOverlayGizmos>,
    preview: Res<CameraPreview>,
    cameras: Query<(&ObjectId, &SceneCamera, &GlobalTransform, Has<Selected>)>,
) {
    for (id, cam, transform, selected) in &cameras {
        if preview.blocks_editor_camera() && preview.active == Some(*id) {
            continue;
        }
        let (_, rot, origin) = transform.to_scale_rotation_translation();
        let forward = rot * Vec3::NEG_Z;
        let right = rot * Vec3::X;
        let up = rot * Vec3::Y;

        let (near, far) = cam.validated_clip();
        let near_d = near.clamp(0.15, 0.6);
        let far_d = far.clamp(near_d + 0.5, if selected { 5.0 } else { 2.4 });
        let tan_half_v = (cam.vertical_fov_rad() * 0.5).tan();
        let aspect = cam.export_aspect_ratio();

        let rect_corners = |dist: f32| -> [Vec3; 4] {
            let hh = dist * tan_half_v;
            let hw = hh * aspect;
            let c = origin + forward * dist;
            [
                c - right * hw - up * hh,
                c + right * hw - up * hh,
                c + right * hw + up * hh,
                c - right * hw + up * hh,
            ]
        };

        let is_previewed = preview.active == Some(*id);
        let color = if selected {
            Color::srgba(1.0, 1.0, 1.0, 0.92)
        } else if is_previewed {
            Color::srgba(0.65, 0.90, 1.0, 0.85)
        } else {
            Color::srgba(0.78, 0.82, 0.88, 0.45)
        };

        let n = rect_corners(near_d);
        let f = rect_corners(far_d);
        for i in 0..4 {
            let next = (i + 1) % 4;
            gizmos.line(n[i], n[next], color);
            gizmos.line(f[i], f[next], color);
            gizmos.line(origin, f[i], color);
        }

        // Up-indicator triangle above the far frustum top edge so roll is clear.
        let top_mid = (f[2] + f[3]) * 0.5;
        let top_w = (f[2] - f[3]).length() * 0.16;
        let peak = top_mid + up * (top_w * 1.1);
        let left_pt = top_mid - right * top_w;
        let right_pt = top_mid + right * top_w;
        gizmos.line(left_pt, peak, color);
        gizmos.line(peak, right_pt, color);
        gizmos.line(right_pt, left_pt, color);

        // Subtle focus-plane rectangle when selected with Depth of Field enabled.
        if selected && cam.depth_of_field {
            let focus_d = cam.focus_distance.clamp(near_d, far.min(30.0));
            let fp = rect_corners(focus_d);
            let focus_color = Color::srgba(1.0, 0.85, 0.45, 0.55);
            for i in 0..4 {
                gizmos.line(fp[i], fp[(i + 1) % 4], focus_color);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::guides::{
        ACTION_SAFE_SCALE, CompositionGuides, GOLDEN_MAJOR, GOLDEN_MINOR, TITLE_SAFE_SCALE,
        compute_guides, frame_rect,
    };
    use super::*;
    use crate::history::{EditRequest, HistoryPlugin, HistoryRequest};
    use bevy::camera::CameraProjection;
    use bevy::state::app::StatesPlugin;
    use bevy_egui::egui::{Rect, pos2};

    #[test]
    fn focal_length_and_sensor_to_fov_and_back() {
        for preset in [
            SensorPreset::FullFrame,
            SensorPreset::Super35,
            SensorPreset::ApsC,
            SensorPreset::MicroFourThirds,
            SensorPreset::MediumFormat,
        ] {
            let (_, sensor_h) = preset.dimensions_mm().unwrap();
            for focal in [14.0_f32, 24.0, 35.0, 50.0, 85.0, 200.0] {
                let vfov = focal_length_to_vfov_rad(focal, sensor_h);
                assert!(vfov > 0.0 && vfov < std::f32::consts::PI);
                let back = vfov_rad_to_focal_length(vfov, sensor_h);
                assert!(
                    (back - focal).abs() < 1e-3,
                    "preset={preset:?} focal={focal} vfov={} back={back}",
                    vfov.to_degrees()
                );
            }
        }

        // Verify SceneCamera bidirectional setter keeps focal length and Projection FOV in sync.
        let mut cam = SceneCamera::default();
        cam.apply_sensor_preset(SensorPreset::Super35);
        cam.set_vertical_fov_deg(40.0);
        assert!((cam.vertical_fov_deg() - 40.0).abs() < 1e-3);
        let proj = cam.to_perspective_projection();
        assert!((proj.fov.to_degrees() - 40.0).abs() < 1e-3);
        // Smaller sensor height yields shorter focal length for the same vertical FOV.
        let s35_focal = cam.focal_length_mm;
        cam.apply_sensor_preset(SensorPreset::FullFrame);
        cam.set_vertical_fov_deg(40.0);
        assert!(cam.focal_length_mm > s35_focal);
    }

    #[test]
    fn clipping_validation_enforces_positive_ordered_planes() {
        assert_eq!(validate_clip_planes(0.2, 500.0), (0.2, 500.0));

        // Non-positive or NaN near/far fall back safely.
        let (n, f) = validate_clip_planes(0.0, -10.0);
        assert!(n >= MIN_NEAR_CLIP && f >= n + MIN_CLIP_SPAN);

        let (n, f) = validate_clip_planes(f32::NAN, f32::INFINITY);
        assert!(n.is_finite() && f.is_finite() && n >= MIN_NEAR_CLIP && f >= n + MIN_CLIP_SPAN);

        // Inverted planes (near > far) push far past near + MIN_CLIP_SPAN.
        let (n, f) = validate_clip_planes(25.0, 5.0);
        assert_eq!(n, 25.0);
        assert!((f - (25.0 + MIN_CLIP_SPAN)).abs() < 1e-5);

        // Extreme values clamp inside safe GPU bounds.
        let (n, f) = validate_clip_planes(10_000.0, 1_000_000.0);
        assert_eq!(n, MAX_NEAR_CLIP);
        assert_eq!(f, MAX_FAR_CLIP);

        let cam = SceneCamera {
            near: -5.0,
            far: 0.0,
            ..SceneCamera::default()
        };
        let proj = cam.to_perspective_projection();
        assert!(proj.near > 0.0 && proj.far > proj.near);
    }

    fn camera_test_app() -> App {
        let mut app = App::new();
        app.add_plugins((StatesPlugin, HistoryPlugin))
            .init_state::<ViewMode>()
            .init_resource::<Assets<Mesh>>()
            .init_resource::<Assets<StandardMaterial>>()
            .init_resource::<ObjectIds>()
            .init_resource::<SelectionCounter>()
            .init_resource::<CameraPreview>()
            .init_resource::<EditorGuides>()
            .init_resource::<Look>()
            .init_resource::<HdriEnvironment>()
            .init_resource::<crate::gizmo::GizmoInteraction>()
            .init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<ButtonInput<MouseButton>>()
            .init_resource::<bevy_egui::input::EguiWantsInput>()
            .add_message::<SpawnCameraRequest>()
            .add_message::<SwitchCameraRequest>()
            .add_message::<AlignCameraToViewRequest>()
            .add_systems(
                Update,
                (
                    spawn_requested_cameras,
                    apply_switch_requests,
                    apply_align_to_view,
                    sync_scene_cameras,
                    sync_camera_preview,
                )
                    .chain(),
            );
        app
    }

    #[test]
    fn only_a_camera_that_is_drawn_has_a_sky() {
        let mut app = camera_test_app();
        app.init_resource::<Assets<bevy::light::atmosphere::ScatteringMedium>>()
            .add_systems(Update, crate::look::apply_look.before(sync_camera_preview));
        let editor = app
            .world_mut()
            .spawn((
                ViewportCamera,
                Camera3d::default(),
                Exposure::default(),
                Tonemapping::default(),
                ColorGrading::default(),
            ))
            .id();
        let id = app.world_mut().resource_mut::<ObjectIds>().next();
        let placed = app.world_mut().spawn((id, SceneCamera::default())).id();
        let skies = |app: &App| {
            [editor, placed].map(|e| app.world().get::<AtmosphereSettings>(e).is_some())
        };
        app.update();
        app.world_mut().write_message(SwitchCameraRequest(Some(id)));
        app.update();
        app.update();
        // The look comes on while the placed camera fills the viewport.
        app.world_mut().resource_mut::<Look>().enabled = true;
        app.update();
        app.update();
        assert_eq!(skies(&app), [false, true]);
        // Back in the editor's own view.
        app.world_mut().write_message(SwitchCameraRequest(None));
        app.update();
        app.update();
        assert_eq!(skies(&app), [true, false]);
        app.world_mut().resource_mut::<Look>().enabled = false;
        app.update();
        app.update();
        assert_eq!(skies(&app), [false, false]);
    }

    #[test]
    fn tools_point_through_the_camera_that_is_shown() {
        let mut app = camera_test_app();
        app.add_plugins(TransformPlugin)
            .add_systems(PostUpdate, lend_view.after(TransformSystems::Propagate));
        // What the renderer works out for a camera of this lens.
        let camera = |projection: &PerspectiveProjection| {
            let mut camera = Camera::default();
            camera.computed.target_info = Some(bevy::camera::RenderTargetInfo {
                physical_size: UVec2::new(1600, 900),
                scale_factor: 1.0,
            });
            camera.computed.clip_from_view = projection.get_clip_from_view();
            camera
        };
        let wide = PerspectiveProjection {
            fov: 1.0,
            aspect_ratio: 16.0 / 9.0,
            ..default()
        };
        let own = Transform::from_xyz(8.0, 5.0, 11.0).looking_at(Vec3::ZERO, Vec3::Y);
        let editor = app
            .world_mut()
            .spawn((
                ViewportCamera,
                Camera3d::default(),
                camera(&wide),
                Projection::Perspective(wide.clone()),
                own,
            ))
            .id();
        let id = app.world_mut().resource_mut::<ObjectIds>().next();
        let lens = SceneCamera::default();
        let from = Transform::from_xyz(-6.0, 1.5, 2.0).looking_at(Vec3::Y, Vec3::Y);
        let placed = app.world_mut().spawn((id, from, lens)).id();
        app.update();
        let seen = camera(&PerspectiveProjection {
            aspect_ratio: 16.0 / 9.0,
            ..lens.to_perspective_projection()
        });
        app.world_mut().entity_mut(placed).insert(seen);
        app.update();

        let rays = |app: &App, entity: Entity| {
            let camera = app.world().get::<Camera>(entity).unwrap();
            let view = app.world().get::<GlobalTransform>(entity).unwrap();
            [(800.0, 450.0), (120.0, 90.0), (1500.0, 700.0)].map(|(x, y)| {
                let ray = camera.viewport_to_world(view, Vec2::new(x, y)).unwrap();
                (ray.origin, *ray.direction)
            })
        };
        let same = |a: [(Vec3, Vec3); 3], b: [(Vec3, Vec3); 3]| {
            a.iter()
                .zip(b)
                .all(|(a, b)| a.0.distance(b.0) < 1e-4 && a.1.distance(b.1) < 1e-4)
        };
        let before = rays(&app, editor);
        assert!(!same(before, rays(&app, placed)));

        app.world_mut().write_message(SwitchCameraRequest(Some(id)));
        app.update();
        assert!(same(rays(&app, editor), rays(&app, placed)));
        // It follows the camera, also while the editor's own is moved.
        app.world_mut()
            .get_mut::<Transform>(placed)
            .unwrap()
            .translation
            .y += 2.0;
        app.world_mut()
            .get_mut::<Transform>(editor)
            .unwrap()
            .translation
            .y += 3.0;
        app.update();
        assert!(same(rays(&app, editor), rays(&app, placed)));

        // In a corner it leaves the editor's view alone, and so does leaving.
        app.world_mut()
            .get_mut::<Transform>(editor)
            .unwrap()
            .translation = own.translation;
        app.world_mut().resource_mut::<CameraPreview>().mode = PreviewMode::PictureInPicture;
        app.update();
        assert!(same(rays(&app, editor), before));
        app.world_mut().resource_mut::<CameraPreview>().mode = PreviewMode::Viewport;
        app.update();
        assert!(!same(rays(&app, editor), before));
        app.world_mut().write_message(SwitchCameraRequest(None));
        app.update();
        assert!(same(rays(&app, editor), before));
        assert_eq!(*app.world().get::<Transform>(editor).unwrap(), own);
    }

    #[test]
    fn switching_cameras_keeps_editor_camera_transform_unchanged() {
        let mut app = camera_test_app();
        let editor_transform =
            Transform::from_xyz(8.0, 5.0, 11.0).looking_at(Vec3::new(1.0, 0.5, -2.0), Vec3::Y);
        let editor_cam = app
            .world_mut()
            .spawn((
                ViewportCamera,
                LiquidGlassTarget,
                Camera3d::default(),
                Camera::default(),
                editor_transform,
            ))
            .id();

        let id1 = app.world_mut().resource_mut::<ObjectIds>().next();
        let id2 = app.world_mut().resource_mut::<ObjectIds>().next();
        let t1 = Transform::from_xyz(-3.0, 2.0, 4.0).looking_at(Vec3::ZERO, Vec3::Y);
        let t2 = Transform::from_xyz(0.0, 10.0, 0.1).looking_at(Vec3::ZERO, Vec3::Y);
        let c1 = app
            .world_mut()
            .spawn((id1, Name::new("Camera 1"), t1, SceneCamera::default()))
            .id();
        let c2 = app
            .world_mut()
            .spawn((id2, Name::new("Camera 2"), t2, SceneCamera::default()))
            .id();

        app.update();
        app.update();

        // Placed cameras carry Camera3d + Projection and stay inactive by default.
        assert!(app.world().get::<Camera3d>(c1).is_some());
        assert!(app.world().get::<Projection>(c1).is_some());
        assert!(!app.world().get::<Camera>(c1).unwrap().is_active);
        assert!(!app.world().get::<Camera>(c2).unwrap().is_active);
        assert!(app.world().get::<Camera>(editor_cam).unwrap().is_active);

        // Switch to Camera 1 (full viewport).
        app.world_mut()
            .write_message(SwitchCameraRequest(Some(id1)));
        app.update();
        assert!(app.world().get::<Camera>(c1).unwrap().is_active);
        assert!(!app.world().get::<Camera>(c2).unwrap().is_active);
        assert!(!app.world().get::<Camera>(editor_cam).unwrap().is_active);
        assert_eq!(
            *app.world().get::<Transform>(editor_cam).unwrap(),
            editor_transform
        );

        // Switch to Camera 2.
        app.world_mut()
            .write_message(SwitchCameraRequest(Some(id2)));
        app.update();
        assert!(!app.world().get::<Camera>(c1).unwrap().is_active);
        assert!(app.world().get::<Camera>(c2).unwrap().is_active);
        assert!(!app.world().get::<Camera>(editor_cam).unwrap().is_active);
        assert_eq!(
            *app.world().get::<Transform>(editor_cam).unwrap(),
            editor_transform
        );

        // Return to Editor camera -> exact same transform, placed cameras inactive again.
        app.world_mut().write_message(SwitchCameraRequest(None));
        app.update();
        assert!(app.world().get::<Camera>(editor_cam).unwrap().is_active);
        assert!(!app.world().get::<Camera>(c1).unwrap().is_active);
        assert!(!app.world().get::<Camera>(c2).unwrap().is_active);
        assert_eq!(
            *app.world().get::<Transform>(editor_cam).unwrap(),
            editor_transform
        );
        assert_eq!(*app.world().get::<Transform>(c1).unwrap(), t1);
        assert_eq!(*app.world().get::<Transform>(c2).unwrap(), t2);

        // Deleting an active preview camera safely resets preview to None.
        app.world_mut()
            .write_message(SwitchCameraRequest(Some(id1)));
        app.update();
        app.world_mut().despawn(c1);
        app.update();
        assert_eq!(app.world().resource::<CameraPreview>().active, None);
        assert!(app.world().get::<Camera>(editor_cam).unwrap().is_active);
    }

    #[test]
    fn align_to_view_is_undoable() {
        let mut app = camera_test_app();
        let editor_transform =
            Transform::from_xyz(6.0, 4.0, 9.0).looking_at(Vec3::new(0.0, 1.0, 0.0), Vec3::Y);
        let editor_cam = app
            .world_mut()
            .spawn((
                ViewportCamera,
                Camera3d::default(),
                Camera::default(),
                editor_transform,
            ))
            .id();

        let id = app.world_mut().resource_mut::<ObjectIds>().next();
        let original_transform =
            Transform::from_xyz(-4.0, 1.5, -2.0).looking_at(Vec3::ZERO, Vec3::Y);
        let cam_entity = app
            .world_mut()
            .spawn((
                id,
                Name::new("Camera 1"),
                original_transform,
                SceneCamera::default(),
            ))
            .id();
        app.update();

        // Explicit align copies editor transform onto placed camera and records History.
        app.world_mut().write_message(AlignCameraToViewRequest(id));
        app.update();
        assert_eq!(
            *app.world().get::<Transform>(cam_entity).unwrap(),
            editor_transform
        );
        assert_eq!(
            *app.world().get::<Transform>(editor_cam).unwrap(),
            editor_transform
        );

        // Undo restores the placed camera's original transform.
        app.world_mut().write_message(HistoryRequest::Undo);
        app.update();
        assert_eq!(
            *app.world().get::<Transform>(cam_entity).unwrap(),
            original_transform
        );

        // Redo reapplies the aligned transform.
        app.world_mut().write_message(HistoryRequest::Redo);
        app.update();
        assert_eq!(
            *app.world().get::<Transform>(cam_entity).unwrap(),
            editor_transform
        );
    }

    #[test]
    fn camera_parameter_edits_and_dof_undo_redo() {
        let mut app = camera_test_app();
        app.world_mut().spawn((
            ViewportCamera,
            Camera3d::default(),
            Camera::default(),
            Transform::from_xyz(3.0, 2.0, 5.0),
        ));

        // Spawn via SpawnCameraRequest (undoable Change::Create).
        app.world_mut().write_message(SpawnCameraRequest);
        app.update();
        app.update();

        let (entity, id, initial) = {
            let world = app.world_mut();
            let (e, id, cam) = world
                .query::<(Entity, &ObjectId, &SceneCamera)>()
                .single(world)
                .unwrap();
            (e, *id, *cam)
        };

        // Edit lens, sensor, clipping, and DoF; record Change::Camera.
        let mut edited = initial;
        edited.apply_sensor_preset(SensorPreset::Super35);
        edited.focal_length_mm = 85.0;
        edited.near = 0.25;
        edited.far = 250.0;
        edited.depth_of_field = true;
        edited.focus_distance = 12.0;
        edited.aperture_f_stops = 1.8;

        *app.world_mut().get_mut::<SceneCamera>(entity).unwrap() = edited;
        app.world_mut()
            .resource_mut::<History>()
            .record(Transaction::new(
                "Edit camera",
                vec![Change::Camera {
                    id,
                    before: initial,
                    after: edited,
                }],
            ));
        // Preview the camera so DepthOfField is attached too.
        app.world_mut().write_message(SwitchCameraRequest(Some(id)));
        app.update();
        app.update();

        let Projection::Perspective(persp) = app.world().get::<Projection>(entity).unwrap() else {
            panic!("expected perspective projection");
        };
        assert!((persp.fov - edited.vertical_fov_rad()).abs() < 1e-5);
        assert_eq!(persp.near, 0.25);
        assert_eq!(persp.far, 250.0);
        let dof = app
            .world()
            .get::<DepthOfField>(entity)
            .expect("DepthOfField synced when enabled");
        assert_eq!(dof.focal_distance, 12.0);
        assert_eq!(dof.aperture_f_stops, 1.8);
        assert!((dof.sensor_height - 18.66 / 1000.0).abs() < 1e-5);

        // Undo restores initial lens/projection and removes DepthOfField.
        app.world_mut().write_message(HistoryRequest::Undo);
        app.update();
        app.update();
        assert_eq!(*app.world().get::<SceneCamera>(entity).unwrap(), initial);
        assert!(app.world().get::<DepthOfField>(entity).is_none());

        // Redo re-applies edited lens and DepthOfField.
        app.world_mut().write_message(HistoryRequest::Redo);
        app.update();
        app.update();
        assert_eq!(*app.world().get::<SceneCamera>(entity).unwrap(), edited);
        assert!(app.world().get::<DepthOfField>(entity).is_some());

        // Duplicate + Undo keeps cameras independent.
        app.world_mut()
            .write_message(EditRequest::DuplicateSelected);
        app.update();
        app.update();
        let cam_count = {
            let world = app.world_mut();
            world
                .query::<(&SceneCamera, &Camera3d)>()
                .iter(world)
                .count()
        };
        assert_eq!(cam_count, 2);
    }

    #[test]
    fn guide_geometry_for_aspect_ratios() {
        // 16:9 inside a 4:3 (1200x900) viewport -> horizontal letterbox (full width, 675 height).
        let vp_4x3 = Rect::from_min_max(pos2(0.0, 0.0), pos2(1200.0, 900.0));
        let all_guides = CompositionGuides {
            rule_of_thirds: true,
            golden_ratio: true,
            center: true,
            safe_areas: true,
        };
        let g = compute_guides(vp_4x3, Some(16.0 / 9.0), all_guides);
        assert!((g.frame.width() - 1200.0).abs() < 1e-3);
        assert!((g.frame.height() - 675.0).abs() < 1e-3);
        assert!((g.frame.min.y - 112.5).abs() < 1e-3);
        assert_eq!(g.masks.len(), 2, "top and bottom letterbox bars");

        // Rule of thirds lines at 1/3 and 2/3 of frame.
        let (tx, ty) = g.thirds.unwrap();
        assert!((tx[0] - 400.0).abs() < 1e-3);
        assert!((tx[1] - 800.0).abs() < 1e-3);
        assert!((ty[0] - (112.5 + 225.0)).abs() < 1e-3);
        assert!((ty[1] - (112.5 + 450.0)).abs() < 1e-3);

        // Golden ratio lines at 0.381966 and 0.618034 of frame.
        let (gx, gy) = g.golden.unwrap();
        assert!((gx[0] - 1200.0 * GOLDEN_MINOR).abs() < 1e-2);
        assert!((gx[1] - 1200.0 * GOLDEN_MAJOR).abs() < 1e-2);
        assert!((gy[0] - (112.5 + 675.0 * GOLDEN_MINOR)).abs() < 1e-2);
        assert!((gy[1] - (112.5 + 675.0 * GOLDEN_MAJOR)).abs() < 1e-2);

        // Center and safe areas (90% action, 80% title).
        let c = g.center.unwrap();
        assert!((c.x - 600.0).abs() < 1e-3 && (c.y - 450.0).abs() < 1e-3);
        let action = g.action_safe.unwrap();
        let title = g.title_safe.unwrap();
        assert!((action.width() - 1200.0 * ACTION_SAFE_SCALE).abs() < 1e-2);
        assert!((action.height() - 675.0 * ACTION_SAFE_SCALE).abs() < 1e-2);
        assert!((title.width() - 1200.0 * TITLE_SAFE_SCALE).abs() < 1e-2);
        assert!((title.height() - 675.0 * TITLE_SAFE_SCALE).abs() < 1e-2);

        // Portrait 4:5 inside 16:9 (1600x900) -> vertical pillarbox (720 width, 900 height).
        let vp_16x9 = Rect::from_min_max(pos2(0.0, 0.0), pos2(1600.0, 900.0));
        let portrait = compute_guides(vp_16x9, Some(0.8), CompositionGuides::default());
        assert!((portrait.frame.width() - 720.0).abs() < 1e-3);
        assert!((portrait.frame.height() - 900.0).abs() < 1e-3);
        assert_eq!(portrait.masks.len(), 2, "left and right pillarbox bars");
        assert!(portrait.thirds.is_none() && portrait.golden.is_none());

        // Free aspect ratio returns full viewport unmodified.
        assert_eq!(frame_rect(vp_16x9, None), vp_16x9);
    }
}
