//! Cinematic look: a physically based sky and sun, exposure, filmic
//! tonemapping, bloom, ambient occlusion, depth of field, haze, light shafts
//! and grading on the viewport camera, plus lens, frame guides and clean
//! viewport captures.
//!
//! Off by default: the editor view stays as it was. Turning it on adds the
//! effects to the camera; turning it off removes them and restores the
//! draft sun, exposure, field of view and anti-aliasing. Orthographic views
//! always render in draft.

use std::path::PathBuf;

use bevy::anti_alias::smaa::{Smaa, SmaaPreset};
use bevy::camera::primitives::Aabb;
use bevy::camera::{Exposure, Hdr};
use bevy::core_pipeline::prepass::DepthPrepass;
use bevy::core_pipeline::tonemapping::Tonemapping;
use bevy::gizmos::config::GizmoConfigStore;
use bevy::light::atmosphere::ScatteringMedium;
use bevy::light::{
    Atmosphere, AtmosphereEnvironmentMapLight, FogVolume, SunDisk, VolumetricFog, VolumetricLight,
    light_consts::lux,
};
use bevy::pbr::{
    AtmosphereSettings, ContactShadows, DistanceFog, FogFalloff, ScreenSpaceAmbientOcclusion,
};
use bevy::post_process::bloom::Bloom;
use bevy::post_process::dof::{DepthOfField, DepthOfFieldMode};
use bevy::post_process::effect_stack::{ChromaticAberration, Vignette};
use bevy::prelude::*;
use bevy::render::view::ColorGrading;
use bevy::render::view::screenshot::{Screenshot, ScreenshotCaptured};
use bevy_egui::egui;

use crate::camera::{ViewportCamera, ViewportRegion};
use crate::selection::Selected;
use crate::views::ViewMode;

/// The editor's own field of view, restored when the look is turned off.
const DRAFT_FOV_DEGREES: f32 = 45.0;
/// Full-frame sensor height, for focal length and depth of field.
const SENSOR_HEIGHT_MM: f32 = 24.0;

pub struct LookPlugin;

impl Plugin for LookPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Look>()
            .init_resource::<Capture>()
            .init_resource::<CaptureResult>()
            .add_systems(
                PostUpdate,
                (focus_on_selection, apply_look, apply_lens, run_capture).chain(),
            );
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    AgX,
    Aces,
    TonyMcMapface,
    Filmic,
}

impl Tone {
    pub const ALL: [Self; 4] = [Self::AgX, Self::Aces, Self::TonyMcMapface, Self::Filmic];

    pub fn label(self) -> &'static str {
        match self {
            Self::AgX => "AgX",
            Self::Aces => "ACES",
            Self::TonyMcMapface => "Tony McMapface",
            Self::Filmic => "Filmic",
        }
    }

    fn mapping(self) -> Tonemapping {
        match self {
            Self::AgX => Tonemapping::AgX,
            Self::Aces => Tonemapping::AcesFitted,
            Self::TonyMcMapface => Tonemapping::TonyMcMapface,
            Self::Filmic => Tonemapping::BlenderFilmic,
        }
    }
}

/// Frame guides drawn over the viewport.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Aspect {
    Free,
    Wide,
    Scope,
    Square,
    Portrait,
}

impl Aspect {
    pub const ALL: [Self; 5] = [
        Self::Free,
        Self::Wide,
        Self::Scope,
        Self::Square,
        Self::Portrait,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Free => "View",
            Self::Wide => "16:9",
            Self::Scope => "2.39:1",
            Self::Square => "1:1",
            Self::Portrait => "4:5",
        }
    }

    pub(crate) fn ratio(self) -> Option<f32> {
        match self {
            Self::Free => None,
            Self::Wide => Some(16.0 / 9.0),
            Self::Scope => Some(2.39),
            Self::Square => Some(1.0),
            Self::Portrait => Some(0.8),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LookPreset {
    Morning,
    Noon,
    GoldenHour,
    Overcast,
    BlueHour,
    Interior,
}

impl LookPreset {
    pub const ALL: [Self; 6] = [
        Self::Morning,
        Self::Noon,
        Self::GoldenHour,
        Self::Overcast,
        Self::BlueHour,
        Self::Interior,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Morning => "Morning",
            Self::Noon => "Noon",
            Self::GoldenHour => "Golden hour",
            Self::Overcast => "Overcast",
            Self::BlueHour => "Blue hour",
            Self::Interior => "Interior",
        }
    }
}

/// Everything the cinematic look controls.
#[derive(Resource, Clone, Copy, Debug, PartialEq)]
pub struct Look {
    pub enabled: bool,
    /// Hour of the day; sets the sun's height.
    pub time: f32,
    /// Compass direction of the sun, degrees.
    pub azimuth: f32,
    /// Sun strength relative to clear-sky sunlight.
    pub sun: f32,
    pub sun_disk: bool,
    /// Camera exposure, EV100.
    pub exposure: f32,
    pub tone: Tone,
    pub bloom: f32,
    pub ambient_occlusion: bool,
    pub contact_shadows: bool,
    /// Distance haze, 0 (clear) to 1 (dense).
    pub haze: f32,
    pub light_shafts: bool,
    pub shaft_density: f32,
    pub focal_length: f32,
    pub depth_of_field: bool,
    pub f_stop: f32,
    pub focus: f32,
    pub vignette: f32,
    pub aberration: f32,
    pub temperature: f32,
    pub tint: f32,
    pub saturation: f32,
    pub contrast: f32,
    pub aspect: Aspect,
    pub thirds: bool,
}

impl Default for Look {
    fn default() -> Self {
        let mut look = Self {
            enabled: false,
            time: 0.0,
            azimuth: 0.0,
            sun: 1.0,
            sun_disk: true,
            exposure: 0.0,
            tone: Tone::AgX,
            bloom: 0.0,
            ambient_occlusion: true,
            contact_shadows: true,
            haze: 0.0,
            light_shafts: false,
            shaft_density: 0.25,
            focal_length: 35.0,
            depth_of_field: false,
            f_stop: 2.8,
            focus: 6.0,
            vignette: 0.0,
            aberration: 0.0,
            temperature: 0.0,
            tint: 0.0,
            saturation: 1.0,
            contrast: 1.0,
            aspect: Aspect::Free,
            thirds: false,
        };
        look.apply_preset(LookPreset::Morning);
        look
    }
}

impl Look {
    /// Sets the light and grade of a preset; lens, guides and effect
    /// switches stay as they are.
    pub fn apply_preset(&mut self, preset: LookPreset) {
        let (time, azimuth, sun, exposure, bloom, haze, temperature, saturation, contrast) =
            match preset {
                LookPreset::Morning => (9.3, 118.0, 1.0, 13.7, 0.05, 0.02, 0.0, 1.06, 1.04),
                LookPreset::Noon => (12.5, 160.0, 1.0, 15.0, 0.06, 0.03, 0.0, 1.0, 1.05),
                LookPreset::GoldenHour => (17.7, 250.0, 1.0, 13.6, 0.12, 0.12, 0.0, 1.08, 1.1),
                LookPreset::Overcast => (13.0, 180.0, 0.18, 12.6, 0.05, 0.35, -0.08, 0.85, 0.95),
                LookPreset::BlueHour => (18.75, 265.0, 1.0, 10.0, 0.18, 0.18, -0.15, 0.95, 1.08),
                LookPreset::Interior => (15.5, 210.0, 1.0, 11.0, 0.16, 0.0, 0.05, 1.0, 1.06),
            };
        self.time = time;
        self.azimuth = azimuth;
        self.sun = sun;
        self.sun_disk = preset != LookPreset::Overcast;
        self.exposure = exposure;
        self.bloom = bloom;
        self.haze = haze;
        self.temperature = temperature;
        self.tint = 0.0;
        self.saturation = saturation;
        self.contrast = contrast;
        self.vignette = match preset {
            LookPreset::Interior => 0.25,
            LookPreset::Morning => 0.08,
            _ => 0.18,
        };
        self.light_shafts = preset == LookPreset::Interior;
    }

    /// Whether the look is on and not set aside by the flat view.
    pub(crate) fn shown(&self, display: Option<&crate::rendering::DisplaySettings>) -> bool {
        self.enabled && display.is_none_or(|d| d.shadows)
    }

    /// Turns the look on or off. It needs light and shadow, so it brings
    /// them back from the flat view.
    pub(crate) fn show(&mut self, on: bool, display: &mut crate::rendering::DisplaySettings) {
        self.enabled = on;
        display.shadows |= on;
    }

    /// Light thrown back by all that the sun shines on, in cd/m²: the light
    /// of the sky alone is a deep blue that leaves dark things black.
    pub(crate) fn fill(&self) -> f32 {
        let high = (-self.sun_direction().y / 0.5).clamp(0.0, 1.0);
        40.0 + 14000.0 * high * self.sun.max(0.0)
    }

    /// Direction the sunlight travels (from the sun into the scene).
    pub fn sun_direction(&self) -> Vec3 {
        // A simple day arc: rises at 6, peaks at 12 near 62°, sets at 18.
        let day = (self.time - 6.0) / 12.0 * std::f32::consts::PI;
        let elevation = (62f32.to_radians() * day.sin()).max(-0.12)
            + if (6.0..=18.0).contains(&self.time) {
                0.0
            } else {
                -0.12
            };
        let azimuth = self.azimuth.to_radians();
        let to_sun = Vec3::new(
            elevation.cos() * azimuth.sin(),
            elevation.sin(),
            -elevation.cos() * azimuth.cos(),
        );
        -to_sun.normalize()
    }

    /// Vertical field of view of the lens on a full-frame sensor.
    pub fn fov(&self) -> f32 {
        2.0 * (SENSOR_HEIGHT_MM * 0.5 / self.focal_length.max(4.0)).atan()
    }
}

/// What the look changed, to restore it when turned off.
#[derive(Default)]
pub(crate) struct Draft {
    active: bool,
    sun: Option<(Entity, DirectionalLight, Transform)>,
    atmosphere: Option<Entity>,
    fog_volume: Option<Entity>,
    medium: Option<Handle<ScatteringMedium>>,
}

/// The effects of the look that any camera showing the scene takes.
pub(crate) fn effects(cam: &mut EntityCommands, look: &Look) {
    if look.bloom > 0.0 {
        cam.insert(Bloom {
            intensity: look.bloom,
            ..Bloom::NATURAL
        });
    } else {
        cam.remove::<Bloom>();
    }
    if look.ambient_occlusion {
        cam.insert(ScreenSpaceAmbientOcclusion::default());
    } else {
        cam.remove::<ScreenSpaceAmbientOcclusion>();
    }
    if look.contact_shadows {
        cam.insert(ContactShadows::default());
    } else {
        cam.remove::<ContactShadows>();
    }
    if look.haze > 0.001 {
        let visibility = 400.0 / (0.05 + look.haze * 8.0);
        cam.insert(DistanceFog {
            color: Color::srgb(0.62, 0.68, 0.76),
            directional_light_color: Color::srgba(1.0, 0.86, 0.7, 0.5),
            directional_light_exponent: 24.0,
            falloff: FogFalloff::from_visibility_colors(
                visibility,
                Color::srgb(0.35, 0.4, 0.48),
                Color::srgb(0.8, 0.84, 0.9),
            ),
        });
    } else {
        cam.remove::<DistanceFog>();
    }
    if look.vignette > 0.001 {
        cam.insert(Vignette {
            intensity: look.vignette,
            ..default()
        });
    } else {
        cam.remove::<Vignette>();
    }
    if look.aberration > 0.0001 {
        cam.insert(ChromaticAberration {
            intensity: look.aberration,
            ..default()
        });
    } else {
        cam.remove::<ChromaticAberration>();
    }
}

/// Takes [`effects`] off again.
pub(crate) fn plain(cam: &mut EntityCommands) {
    cam.remove::<(
        Bloom,
        ScreenSpaceAmbientOcclusion,
        ContactShadows,
        DistanceFog,
        Vignette,
        ChromaticAberration,
    )>();
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub(crate) fn apply_look(
    mut commands: Commands,
    look: Res<Look>,
    hdri: Option<Res<crate::lighting::HdriEnvironment>>,
    view: Res<State<ViewMode>>,
    mut draft: Local<Draft>,
    mut media: ResMut<Assets<ScatteringMedium>>,
    camera: Single<
        (Entity, &mut Exposure, &mut Tonemapping, &mut ColorGrading),
        With<ViewportCamera>,
    >,
    mut suns: Query<(Entity, &mut DirectionalLight, &mut Transform), Without<ViewportCamera>>,
    display: Option<Res<crate::rendering::DisplaySettings>>,
) {
    let active = look.shown(display.as_deref()) && *view.get() == ViewMode::Perspective;
    if !active && !draft.active {
        return;
    }
    let hdri_active = hdri.as_ref().is_some_and(|h| h.enabled);
    let hdri_changed = hdri.as_ref().is_some_and(|h| h.is_changed());
    let (camera, mut exposure, mut tonemapping, mut grading) = camera.into_inner();
    if !active {
        // Back to the editor's draft view.
        commands.entity(camera).remove::<(
            Bloom,
            AtmosphereSettings,
            AtmosphereEnvironmentMapLight,
            ScreenSpaceAmbientOcclusion,
            ContactShadows,
            DistanceFog,
            DepthOfField,
            Vignette,
            ChromaticAberration,
            Smaa,
            VolumetricFog,
        )>();
        commands
            .entity(camera)
            .remove::<Hdr>()
            .insert(Msaa::Sample4);
        *grading = ColorGrading::default();
        *exposure = Exposure::default();
        *tonemapping = Tonemapping::default();
        if let Some((entity, light, transform)) = draft.sun.take()
            && let Ok((_, mut l, mut t)) = suns.get_mut(entity)
        {
            *l = light;
            *t = transform;
            commands
                .entity(entity)
                .remove::<(SunDisk, VolumetricLight)>();
        }
        for entity in [draft.atmosphere.take(), draft.fog_volume.take()]
            .into_iter()
            .flatten()
        {
            commands.entity(entity).despawn();
        }
        draft.active = false;
        return;
    }
    let first = !draft.active;
    if !first && !look.is_changed() && !view.is_changed() && !hdri_changed {
        return;
    }
    draft.active = true;

    // Sun: physical strength, positioned by the time of day.
    if draft.sun.is_none()
        && let Some((entity, light, transform)) = suns.iter().next()
    {
        draft.sun = Some((entity, light.clone(), *transform));
    }
    if let Some((entity, _, _)) = draft.sun
        && let Ok((_, mut light, mut transform)) = suns.get_mut(entity)
    {
        light.illuminance = lux::RAW_SUNLIGHT * look.sun.max(0.0);
        light.color = Color::WHITE;
        light.shadow_maps_enabled = true;
        *transform = Transform::default().looking_to(look.sun_direction(), Vec3::Y);
        let mut sun = commands.entity(entity);
        if look.sun_disk {
            sun.insert(SunDisk::EARTH);
        } else {
            sun.insert(SunDisk {
                angular_size: SunDisk::EARTH.angular_size,
                intensity: 0.0,
            });
        }
        if look.light_shafts {
            sun.insert(VolumetricLight);
        } else {
            sun.remove::<VolumetricLight>();
        }
    }

    // Sky: an Earth-like atmosphere that also lights the scene (deferred when HDRI is active).
    if hdri_active {
        if let Some(entity) = draft.atmosphere.take() {
            commands.entity(entity).despawn();
        }
    } else if draft.atmosphere.is_none() {
        let medium = draft
            .medium
            .get_or_insert_with(|| media.add(ScatteringMedium::default()))
            .clone();
        draft.atmosphere = Some(commands.spawn(Atmosphere::earth(medium)).id());
    }

    *exposure = Exposure {
        ev100: look.exposure,
    };
    *tonemapping = look.tone.mapping();
    let mut cam = commands.entity(camera);
    cam.insert((
        Hdr,
        Msaa::Off,
        Smaa {
            preset: SmaaPreset::High,
        },
    ));
    if hdri_active {
        cam.remove::<(AtmosphereSettings, AtmosphereEnvironmentMapLight)>();
    } else {
        // Only once: the light of the sky is worked out anew every time it
        // is inserted, and is black until then.
        cam.insert_if_new((
            AtmosphereSettings::default(),
            AtmosphereEnvironmentMapLight::default(),
        ));
    }
    effects(&mut cam, &look);
    if look.depth_of_field {
        cam.insert((
            DepthPrepass,
            DepthOfField {
                mode: DepthOfFieldMode::Bokeh,
                focal_distance: look.focus.max(0.1),
                sensor_height: SENSOR_HEIGHT_MM / 1000.0,
                aperture_f_stops: look.f_stop.max(0.5),
                ..default()
            },
        ));
    } else {
        cam.remove::<DepthOfField>();
    }
    *grading = ColorGrading::default();
    grading.global.temperature = look.temperature;
    grading.global.tint = look.tint;
    grading.global.post_saturation = look.saturation;
    grading.shadows.contrast = look.contrast;
    grading.midtones.contrast = look.contrast;
    grading.highlights.contrast = look.contrast;
    if look.light_shafts {
        cam.insert(VolumetricFog {
            ambient_intensity: 0.0,
            ..default()
        });
        if draft.fog_volume.is_none() {
            draft.fog_volume = Some(
                commands
                    .spawn((
                        Name::new("Light shafts"),
                        FogVolume::default(),
                        Transform::from_xyz(0.0, 6.0, 0.0).with_scale(Vec3::new(60.0, 12.0, 60.0)),
                    ))
                    .id(),
            );
        }
        if let Some(entity) = draft.fog_volume {
            commands.entity(entity).insert(FogVolume {
                density_factor: look.shaft_density * 0.2,
                ..default()
            });
        }
    } else {
        commands.entity(camera).remove::<VolumetricFog>();
        if let Some(entity) = draft.fog_volume.take() {
            commands.entity(entity).despawn();
        }
    }
}

/// Focal length in cinematic perspective, the draft field of view otherwise.
fn apply_lens(
    look: Res<Look>,
    view: Res<State<ViewMode>>,
    mut projection: Single<&mut Projection, With<ViewportCamera>>,
) {
    if *view.get() != ViewMode::Perspective {
        return;
    }
    let Projection::Perspective(perspective) = &mut **projection else {
        return;
    };
    let fov = if look.enabled {
        look.fov()
    } else {
        DRAFT_FOV_DEGREES.to_radians()
    };
    if (perspective.fov - fov).abs() > 1e-5 {
        perspective.fov = fov;
    }
}

/// A clean capture of the viewport: editor helpers are hidden for the
/// frames it takes, then the window image is cropped to the frame guide.
#[derive(Resource, Default)]
pub struct Capture {
    pub requested: bool,
    pub focus_requested: bool,
    pub status: Option<String>,
    /// Frames left before the screenshot is taken.
    countdown: u8,
    in_flight: bool,
    /// Gizmo groups that were on, to switch back on afterwards.
    hidden: Vec<std::any::TypeId>,
    grid_hidden: Vec<Entity>,
}

impl Capture {
    /// Whether helpers and guides are hidden for a capture.
    pub fn hiding(&self) -> bool {
        self.countdown > 0 || self.in_flight
    }
}

/// Last capture outcome, written by the screenshot observer.
#[derive(Resource, Default)]
struct CaptureResult(Option<String>);

/// The frame guide inside a viewport rectangle.
pub fn guide_rect(viewport: egui::Rect, aspect: Aspect) -> egui::Rect {
    let Some(ratio) = aspect.ratio() else {
        return viewport;
    };
    let (w, h) = (viewport.width(), viewport.height());
    let size = if w / h > ratio {
        egui::vec2(h * ratio, h)
    } else {
        egui::vec2(w, w / ratio)
    };
    egui::Rect::from_center_size(viewport.center(), size)
}

#[allow(clippy::too_many_arguments)]
fn run_capture(
    mut commands: Commands,
    mut capture: ResMut<Capture>,
    look: Res<Look>,
    preview: Option<Res<crate::cameras::CameraPreview>>,
    scene_cameras: Query<(&crate::scene::ObjectId, &crate::cameras::SceneCamera)>,
    region: Res<ViewportRegion>,
    mut gizmos: ResMut<GizmoConfigStore>,
    mut grid: Query<(Entity, &mut Visibility), With<MeshMaterial3d<crate::grid::GridMaterial>>>,
    mut result: ResMut<CaptureResult>,
) {
    if let Some(message) = result.0.take() {
        capture.status = Some(message);
        capture.in_flight = false;
        // Helpers come back.
        let restore = std::mem::take(&mut capture.hidden);
        for (id, config, _) in gizmos.iter_mut() {
            if restore.contains(id) {
                config.enabled = true;
            }
        }
        for entity in std::mem::take(&mut capture.grid_hidden) {
            if let Ok((_, mut visibility)) = grid.get_mut(entity) {
                *visibility = Visibility::Inherited;
            }
        }
    }
    if capture.requested && !capture.hiding() {
        capture.requested = false;
        if region.0.is_none() {
            capture.status = Some("Nothing to capture: the view is hidden".into());
            return;
        }
        let mut hidden = Vec::new();
        for (id, config, _) in gizmos.iter_mut() {
            if config.enabled {
                config.enabled = false;
                hidden.push(*id);
            }
        }
        capture.hidden = hidden;
        capture.grid_hidden = grid
            .iter_mut()
            .filter(|(_, v)| **v != Visibility::Hidden)
            .map(|(e, mut v)| {
                *v = Visibility::Hidden;
                e
            })
            .collect();
        // Two frames so the hidden helpers have left the rendered image.
        capture.countdown = 3;
        capture.status = Some("Capturing…".into());
        return;
    }
    if capture.countdown > 0 {
        capture.countdown -= 1;
        if capture.countdown == 0 {
            let Some(rect) = region.0 else {
                capture.in_flight = true;
                result.0 = Some("Capture cancelled".into());
                return;
            };
            // Crop to the active camera's frame guide (or editor Look aspect), in physical pixels.
            let viewport = egui::Rect::from_min_max(
                egui::pos2(rect.min.x as f32, rect.min.y as f32),
                egui::pos2(rect.max.x as f32, rect.max.y as f32),
            );
            let crop = if let Some(active_id) = preview
                .as_ref()
                .filter(|p| p.blocks_editor_camera())
                .and_then(|p| p.active)
                && let Some((_, cam)) = scene_cameras.iter().find(|(id, _)| **id == active_id)
            {
                crate::cameras::guides::frame_rect(viewport, cam.frame_aspect_ratio())
            } else {
                guide_rect(viewport, look.aspect)
            };
            let crop = [
                crop.min.x.round().max(0.0) as u32,
                crop.min.y.round().max(0.0) as u32,
                crop.width().round() as u32,
                crop.height().round() as u32,
            ];
            let path = capture_path();
            capture.in_flight = true;
            commands.spawn(Screenshot::primary_window()).observe(
                move |captured: On<ScreenshotCaptured>, mut result: ResMut<CaptureResult>| {
                    result.0 = Some(save_capture(&captured.image, crop, &path));
                },
            );
        }
    }
}

fn capture_path() -> PathBuf {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    PathBuf::from("captures").join(format!("tecta_{stamp}.png"))
}

fn save_capture(image: &Image, [x, y, w, h]: [u32; 4], path: &std::path::Path) -> String {
    let dynamic = match image.clone().try_into_dynamic() {
        Ok(image) => image,
        Err(error) => return format!("Capture failed: {error}"),
    };
    let x = x.min(dynamic.width().saturating_sub(1));
    let y = y.min(dynamic.height().saturating_sub(1));
    let w = w.min(dynamic.width() - x).max(1);
    let h = h.min(dynamic.height() - y).max(1);
    if let Some(dir) = path.parent()
        && let Err(error) = std::fs::create_dir_all(dir)
    {
        return format!("Capture failed: {error}");
    }
    match dynamic.crop_imm(x, y, w, h).to_rgb8().save(path) {
        Ok(()) => {
            let shown = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_owned());
            format!("Saved {w}×{h} to {}", shown.display())
        }
        Err(error) => format!("Capture failed: {error}"),
    }
}

/// Sets the focus distance to the most recently selected object when
/// [`Capture::focus_requested`] is set.
fn focus_on_selection(
    mut capture: ResMut<Capture>,
    mut look: ResMut<Look>,
    camera: Single<&GlobalTransform, With<ViewportCamera>>,
    selected: Query<(&GlobalTransform, Option<&Aabb>, &Selected), Without<ViewportCamera>>,
) {
    if !std::mem::take(&mut capture.focus_requested) {
        return;
    }
    let target = selected
        .iter()
        .max_by_key(|(_, _, s)| s.0)
        .map(|(t, aabb, _)| t.transform_point(aabb.map_or(Vec3::ZERO, |a| a.center.into())));
    match target {
        Some(point) => {
            look.focus = point.distance(camera.translation()).max(0.1);
            look.depth_of_field = true;
        }
        None => capture.status = Some("Select an object to focus on".into()),
    }
}
