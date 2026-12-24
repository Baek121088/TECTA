//! Placeable architectural lights (point, spot, area) and HDRI environment IBL.
//!
//! ## Architectural Data Separation & Export Compatibility
//! - Every placed light is a normal selectable scene object carrying [`ObjectId`],
//!   [`Transform`], [`Name`], and canonical [`SceneLight`] parameters.
//! - Bevy's native [`PointLight`] and [`SpotLight`] components are synchronized
//!   directly onto the scene object entity from [`SceneLight`], so glTF
//!   `KHR_lights_punctual` export picks them up automatically without custom
//!   export hooks.
//! - **Area light approximation**: Bevy 0.20's `RectLight` requires the optional
//!   `area_light_luts` Cargo feature (not enabled in `Cargo.toml`), does not cast
//!   shadows, and is not part of `KHR_lights_punctual`. Therefore, `LightKind::Area`
//!   is represented as a glowing rectangular emissive panel mesh (`width × height`
//!   in local XY, [`NotShadowCaster`]) paired with a wide-angle Bevy [`SpotLight`]
//!   facing local `-Z` (`inner_angle = 32°`, `outer_angle = 78°`, specular
//!   `radius = 0.35 * sqrt(width * height)`). This gives real-time shadows,
//!   sized specular highlights, a visible softbox emitter, and clean single-light
//!   glTF export.

pub mod hdri;
pub(crate) mod ui;

use std::f32::consts::{FRAC_PI_2, PI, TAU};

use bevy::light::{NotShadowCaster, light_consts::lumens};
use bevy::prelude::*;

pub use self::hdri::HdriEnvironment;
use crate::camera::ViewportCamera;
use crate::history::{Change, History, ObjectSnapshot, Transaction};
use crate::levels::Levels;
use crate::scene::ObjectIds;
use crate::selection::{Selected, SelectionCounter};

/// Minimum correlated color temperature supported (candlelight), in Kelvin.
pub const MIN_TEMPERATURE_K: f32 = 1000.0;
/// Maximum correlated color temperature supported (deep blue sky), in Kelvin.
pub const MAX_TEMPERATURE_K: f32 = 40_000.0;

/// Wide cosine-like cone angles used by the Area light SpotLight approximation.
const AREA_INNER_ANGLE_DEG: f32 = 32.0;
const AREA_OUTER_ANGLE_DEG: f32 = 78.0;

pub struct LightingPlugin;

impl Plugin for LightingPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<HdriEnvironment>()
            .add_message::<SpawnLightRequest>()
            .init_gizmo_group::<LightOverlayGizmos>()
            .add_systems(Update, (spawn_requested_lights, sync_scene_lights).chain())
            .add_systems(
                PostUpdate,
                (
                    hdri::apply_hdri_environment.after(crate::look::apply_look),
                    draw_light_gizmos.after(TransformSystems::Propagate),
                ),
            );
    }
}

/// Custom gizmo group for viewport light indicators, automatically hidden during
/// clean viewport captures (`crate::look::Capture`).
#[derive(Default, Reflect, GizmoConfigGroup)]
struct LightOverlayGizmos;

/// Kind of placeable scene light.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LightKind {
    #[default]
    Point,
    Spot,
    Area,
}

impl LightKind {
    pub const ALL: [Self; 3] = [Self::Point, Self::Spot, Self::Area];

    pub fn label(self) -> &'static str {
        match self {
            Self::Point => "Point light",
            Self::Spot => "Spot light",
            Self::Area => "Area light",
        }
    }

    pub fn short_label(self) -> &'static str {
        match self {
            Self::Point => "Point",
            Self::Spot => "Spot",
            Self::Area => "Area",
        }
    }

    pub fn hint(self) -> &'static str {
        match self {
            Self::Point => "A bulb: light in every direction",
            Self::Spot => "A spotlight: a cone of light with a soft edge",
            Self::Area => "A glowing panel that lights a wide area",
        }
    }
}

/// Whether the light's tint comes from a Kelvin blackbody temperature or a custom color.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ColorSource {
    #[default]
    Temperature,
    Custom,
}

/// Physical intensity unit shown and edited in the inspector.
///
/// Internally [`SceneLight`] always stores canonical luminous flux in lumens (`lm`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum IntensityUnit {
    #[default]
    Lumens,
    Candela,
    WattsLed,
    WattsIncandescent,
}

impl IntensityUnit {
    pub const ALL: [Self; 4] = [
        Self::Lumens,
        Self::Candela,
        Self::WattsLed,
        Self::WattsIncandescent,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Lumens => "Lumens (lm)",
            Self::Candela => "Candela (cd)",
            Self::WattsLed => "Watts (LED ~90 lm/W)",
            Self::WattsIncandescent => "Watts (Inc. ~13.8 lm/W)",
        }
    }

    pub fn suffix(self) -> &'static str {
        match self {
            Self::Lumens => " lm",
            Self::Candela => " cd",
            Self::WattsLed | Self::WattsIncandescent => " W",
        }
    }

    /// Converts canonical luminous flux (lumens) into this display unit.
    pub fn display_from_lumens(self, lm: f32) -> f32 {
        match self {
            Self::Lumens => lm,
            Self::Candela => lumens_to_candela(lm),
            Self::WattsLed => lm / lumens::LUMENS_PER_LED_WATTS,
            Self::WattsIncandescent => lm / lumens::LUMENS_PER_INCANDESCENT_WATTS,
        }
    }

    /// Converts a value in this display unit into canonical luminous flux (lumens).
    pub fn to_lumens(self, value: f32) -> f32 {
        match self {
            Self::Lumens => value,
            Self::Candela => candela_to_lumens(value),
            Self::WattsLed => value * lumens::LUMENS_PER_LED_WATTS,
            Self::WattsIncandescent => value * lumens::LUMENS_PER_INCANDESCENT_WATTS,
        }
    }
}

/// Converts isotropic luminous flux in lumens to luminous intensity in candela (`lm / 4π`),
/// matching Bevy's `PointLight`/`SpotLight` and glTF `KHR_lights_punctual` convention.
pub fn lumens_to_candela(lm: f32) -> f32 {
    lm / (4.0 * PI)
}

/// Converts luminous intensity in candela to isotropic luminous flux in lumens (`cd * 4π`).
pub fn candela_to_lumens(cd: f32) -> f32 {
    cd * (4.0 * PI)
}

/// Converts a correlated color temperature in Kelvin (`1000..=40000`) to normalized
/// sRGB `[r, g, b]` in `0.0..=1.0` using Tanner Helland's Planckian locus fit.
pub fn kelvin_to_srgb(kelvin: f32) -> [f32; 3] {
    let k = if kelvin.is_finite() {
        kelvin.clamp(MIN_TEMPERATURE_K, MAX_TEMPERATURE_K)
    } else {
        6500.0
    };
    let temp = k / 100.0;

    let r = if temp <= 66.0 {
        1.0
    } else {
        (329.698_73 * (temp - 60.0).powf(-0.133_204_76) / 255.0).clamp(0.0, 1.0)
    };

    let g = if temp <= 66.0 {
        ((99.470_8 * temp.ln() - 161.119_57) / 255.0).clamp(0.0, 1.0)
    } else {
        (288.122_16 * (temp - 60.0).powf(-0.075_514_85) / 255.0).clamp(0.0, 1.0)
    };

    let b = if temp >= 66.0 {
        1.0
    } else if temp <= 19.0 {
        0.0
    } else {
        ((138.517_73 * (temp - 10.0).ln() - 305.044_8) / 255.0).clamp(0.0, 1.0)
    };

    [r, g, b]
}

/// Converts a correlated color temperature in Kelvin to a Bevy [`Color`].
pub fn kelvin_to_color(kelvin: f32) -> Color {
    let [r, g, b] = kelvin_to_srgb(kelvin);
    Color::srgb(r, g, b)
}

/// Canonical architectural parameters of a placeable scene light.
#[derive(Component, Clone, Copy, Debug, PartialEq)]
pub struct SceneLight {
    pub kind: LightKind,
    pub enabled: bool,
    pub color_source: ColorSource,
    /// Correlated color temperature in Kelvin (`1000..=40000`).
    pub temperature_k: f32,
    /// Custom sRGB `[r, g, b]` color when `color_source == ColorSource::Custom`.
    pub color_srgb: [f32; 3],
    /// Canonical luminous flux in lumens (`lm`).
    pub intensity_lumens: f32,
    /// Display/editing unit in the inspector.
    pub unit: IntensityUnit,
    /// Maximum illumination cut-off range in metres.
    pub range: f32,
    /// Physical emitter sphere radius in metres (Point and Spot specular highlights).
    pub radius: f32,
    /// Spot inner cone half-angle in degrees (`0..=outer_angle_deg`).
    pub inner_angle_deg: f32,
    /// Spot outer cone half-angle in degrees (`1..=89`).
    pub outer_angle_deg: f32,
    /// Area light panel width along local X, in metres.
    pub width: f32,
    /// Area light panel height along local Y, in metres.
    pub height: f32,
    /// Whether shadow maps are enabled for this light.
    pub shadows: bool,
}

impl Default for SceneLight {
    fn default() -> Self {
        Self::point()
    }
}

impl SceneLight {
    pub fn point() -> Self {
        Self {
            kind: LightKind::Point,
            enabled: true,
            color_source: ColorSource::Temperature,
            temperature_k: 3200.0,
            color_srgb: [1.0, 1.0, 1.0],
            intensity_lumens: 25_000.0,
            unit: IntensityUnit::Lumens,
            range: 16.0,
            radius: 0.12,
            inner_angle_deg: 20.0,
            outer_angle_deg: 38.0,
            width: 1.5,
            height: 0.8,
            shadows: true,
        }
    }

    pub fn spot() -> Self {
        Self {
            kind: LightKind::Spot,
            temperature_k: 3500.0,
            intensity_lumens: 40_000.0,
            range: 20.0,
            radius: 0.08,
            inner_angle_deg: 20.0,
            outer_angle_deg: 38.0,
            ..Self::point()
        }
    }

    pub fn area() -> Self {
        Self {
            kind: LightKind::Area,
            temperature_k: 4500.0,
            intensity_lumens: 35_000.0,
            range: 16.0,
            width: 1.5,
            height: 0.8,
            ..Self::point()
        }
    }

    pub fn of_kind(kind: LightKind) -> Self {
        match kind {
            LightKind::Point => Self::point(),
            LightKind::Spot => Self::spot(),
            LightKind::Area => Self::area(),
        }
    }

    /// Resolved emission color from either Kelvin temperature or custom sRGB.
    pub fn effective_color(&self) -> Color {
        match self.color_source {
            ColorSource::Temperature => kelvin_to_color(self.temperature_k),
            ColorSource::Custom => Color::srgb(
                self.color_srgb[0].clamp(0.0, 1.0),
                self.color_srgb[1].clamp(0.0, 1.0),
                self.color_srgb[2].clamp(0.0, 1.0),
            ),
        }
    }

    /// Resolved luminous power in lumens (`0.0` when disabled).
    pub fn effective_lumens(&self) -> f32 {
        if self.enabled {
            self.intensity_lumens.max(0.0)
        } else {
            0.0
        }
    }

    /// Clamped `(inner_rad, outer_rad)` cone half-angles in radians.
    pub fn spot_angles_rad(&self) -> (f32, f32) {
        let outer = self.outer_angle_deg.clamp(1.0, 89.0);
        let inner = self.inner_angle_deg.clamp(0.0, outer);
        (inner.to_radians(), outer.to_radians())
    }

    /// Effective specular source radius derived from area panel dimensions.
    pub fn area_specular_radius(&self) -> f32 {
        let w = self.width.max(0.05);
        let h = self.height.max(0.05);
        (w * h).sqrt() * 0.35
    }

    /// Builds the corresponding Bevy [`PointLight`] component.
    pub fn to_point_light(self) -> PointLight {
        PointLight {
            color: self.effective_color(),
            intensity: self.effective_lumens(),
            range: self.range.max(0.1),
            radius: self.radius.max(0.0),
            shadow_maps_enabled: self.shadows,
            ..default()
        }
    }

    /// Builds the corresponding Bevy [`SpotLight`] component (for both Spot and Area).
    pub fn to_spot_light(self) -> SpotLight {
        let (inner_angle, outer_angle, radius) = match self.kind {
            LightKind::Area => (
                AREA_INNER_ANGLE_DEG.to_radians(),
                AREA_OUTER_ANGLE_DEG.to_radians(),
                self.area_specular_radius(),
            ),
            _ => {
                let (inner, outer) = self.spot_angles_rad();
                (inner, outer, self.radius.max(0.0))
            }
        };
        SpotLight {
            color: self.effective_color(),
            intensity: self.effective_lumens(),
            range: self.range.max(0.1),
            radius,
            shadow_maps_enabled: self.shadows,
            inner_angle,
            outer_angle,
            ..default()
        }
    }
}

/// Request to spawn a new placeable scene light and record it in [`History`].
#[derive(Message, Clone, Copy, Debug, PartialEq, Eq)]
pub struct SpawnLightRequest(pub LightKind);

/// Tracks the proxy mesh geometry currently attached to a [`SceneLight`] entity so
/// meshes are regenerated only when kind or area dimensions change.
#[derive(Component, Clone, Copy, Debug, PartialEq)]
struct LightProxy {
    kind: LightKind,
    width: f32,
    height: f32,
    material_handle_id: AssetId<StandardMaterial>,
}

fn build_proxy_mesh(light: &SceneLight) -> Mesh {
    match light.kind {
        LightKind::Point => Sphere::new(0.10).mesh().uv(16, 12),
        LightKind::Spot => {
            // Orient cone so the open lens base faces -Z (the SpotLight emission direction).
            let mut mesh = Mesh::from(Cone::new(0.11, 0.24));
            mesh.rotate_by(Quat::from_rotation_x(-FRAC_PI_2));
            mesh
        }
        LightKind::Area => Mesh::from(Cuboid::new(
            light.width.max(0.05),
            light.height.max(0.05),
            0.02,
        )),
    }
}

fn proxy_material(light: &SceneLight) -> StandardMaterial {
    let color = light.effective_color();
    let linear = LinearRgba::from(color);
    let emissive = if light.enabled {
        let boost = match light.kind {
            LightKind::Area => 3.5,
            LightKind::Point | LightKind::Spot => 5.0,
        };
        LinearRgba::rgb(
            linear.red * boost,
            linear.green * boost,
            linear.blue * boost,
        )
    } else {
        LinearRgba::BLACK
    };
    StandardMaterial {
        base_color: if light.enabled {
            color
        } else {
            Color::srgb(0.28, 0.28, 0.28)
        },
        emissive,
        perceptual_roughness: 0.45,
        reflectance: 0.2,
        ..default()
    }
}

#[allow(clippy::too_many_arguments)]
fn spawn_requested_lights(
    mut requests: MessageReader<SpawnLightRequest>,
    mut commands: Commands,
    mut ids: ResMut<ObjectIds>,
    mut counter: ResMut<SelectionCounter>,
    mut history: ResMut<History>,
    levels: Option<Res<Levels>>,
    camera: Option<Single<&GlobalTransform, With<ViewportCamera>>>,
    selected: Query<Entity, With<Selected>>,
    existing_lights: Query<&SceneLight>,
) {
    let mut existing_count = existing_lights.iter().count();
    for request in requests.read() {
        let kind = request.0;
        let light = SceneLight::of_kind(kind);
        let id = ids.next();
        existing_count += 1;
        let name = Name::new(format!("{} {}", kind.label(), existing_count));

        let base_y = levels.as_ref().map_or(0.0, |l| l.current().elevation);
        let position = match &camera {
            Some(cam) => {
                let candidate = cam.translation() + cam.forward().as_vec3() * 3.5;
                Vec3::new(candidate.x, candidate.y.max(base_y + 1.2), candidate.z)
            }
            None => Vec3::new(0.0, base_y + 2.6, 0.0),
        };
        let transform = match kind {
            LightKind::Point => Transform::from_translation(position),
            // Spot and Area lights emit along local -Z; aim straight down by default.
            LightKind::Spot | LightKind::Area => {
                Transform::from_translation(position).looking_to(Vec3::NEG_Y, Vec3::Z)
            }
        };

        for entity in &selected {
            commands.entity(entity).remove::<Selected>();
        }
        commands.spawn((
            id,
            name.clone(),
            transform,
            Visibility::Inherited,
            light,
            counter.next(),
        ));

        let snapshot = ObjectSnapshot {
            id,
            name: Some(name.clone()),
            transform,
            light: Some(light),
            ..default()
        };
        history.record(Transaction::new(
            format!("Add {name}"),
            vec![Change::Create(vec![snapshot])],
        ));
    }
}

/// Synchronizes every [`SceneLight`] entity with its Bevy [`PointLight`]/[`SpotLight`],
/// selectable fixture proxy mesh, and glowing material.
#[allow(clippy::type_complexity)]
fn sync_scene_lights(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut lights: Query<
        (
            Entity,
            &SceneLight,
            Option<&mut LightProxy>,
            Option<&mut PointLight>,
            Option<&mut SpotLight>,
            Option<&mut Mesh3d>,
        ),
        Or<(Changed<SceneLight>, Without<LightProxy>)>,
    >,
) {
    for (entity, light, proxy, point, spot, mesh) in &mut lights {
        // 1. Synchronize native Bevy punctual light components for real-time lighting & glTF export.
        match light.kind {
            LightKind::Point => {
                let desired = light.to_point_light();
                if let Some(mut existing) = point {
                    *existing = desired;
                } else {
                    commands.entity(entity).insert(desired);
                }
                if spot.is_some() {
                    commands.entity(entity).remove::<SpotLight>();
                }
            }
            LightKind::Spot | LightKind::Area => {
                let desired = light.to_spot_light();
                if let Some(mut existing) = spot {
                    *existing = desired;
                } else {
                    commands.entity(entity).insert(desired);
                }
                if point.is_some() {
                    commands.entity(entity).remove::<PointLight>();
                }
            }
        }

        // 2. Synchronize selectable non-shadow-casting proxy mesh and emissive material.
        let needs_mesh = match &proxy {
            None => true,
            Some(p) => {
                p.kind != light.kind
                    || (light.kind == LightKind::Area
                        && ((p.width - light.width).abs() > 1e-4
                            || (p.height - light.height).abs() > 1e-4))
            }
        };

        if let Some(mut existing_proxy) = proxy {
            if needs_mesh {
                let new_mesh = meshes.add(build_proxy_mesh(light));
                if let Some(mut m) = mesh {
                    m.0 = new_mesh;
                } else {
                    commands.entity(entity).insert(Mesh3d(new_mesh));
                }
                existing_proxy.kind = light.kind;
                existing_proxy.width = light.width;
                existing_proxy.height = light.height;
            }
            if let Some(mut mat) = materials.get_mut(existing_proxy.material_handle_id) {
                *mat = proxy_material(light);
            }
        } else {
            let mesh_handle = meshes.add(build_proxy_mesh(light));
            let mat_handle = materials.add(proxy_material(light));
            let mat_id = mat_handle.id();
            commands.entity(entity).insert((
                Mesh3d(mesh_handle),
                MeshMaterial3d(mat_handle),
                NotShadowCaster,
                LightProxy {
                    kind: light.kind,
                    width: light.width,
                    height: light.height,
                    material_handle_id: mat_id,
                },
            ));
        }
    }
}

/// Draws viewport light wireframes (direction rays, spot cones, area frames)
/// using [`LightOverlayGizmos`], which clean captures hide automatically.
fn draw_light_gizmos(
    mut gizmos: Gizmos<LightOverlayGizmos>,
    lights: Query<(&SceneLight, &GlobalTransform, Has<Selected>)>,
) {
    for (light, transform, selected) in &lights {
        let origin = transform.translation();
        let base = light.effective_color();
        let alpha = if selected { 0.9 } else { 0.45 };
        let color = base.with_alpha(alpha);

        match light.kind {
            LightKind::Point => {
                // Small 3-axis starburst around the bulb.
                let r = 0.22;
                for axis in [Vec3::X, Vec3::Y, Vec3::Z] {
                    gizmos.line(origin - axis * r, origin + axis * r, color);
                }
                if selected {
                    let preview_r = light.range.min(8.0);
                    let ring_color = base.with_alpha(0.28);
                    draw_circle(
                        &mut gizmos,
                        origin,
                        Vec3::X,
                        Vec3::Z,
                        preview_r,
                        32,
                        ring_color,
                    );
                    draw_circle(
                        &mut gizmos,
                        origin,
                        Vec3::X,
                        Vec3::Y,
                        preview_r,
                        32,
                        ring_color,
                    );
                }
            }
            LightKind::Spot => {
                let (_, rot, _) = transform.to_scale_rotation_translation();
                let forward = rot * Vec3::NEG_Z;
                let right = rot * Vec3::X;
                let up = rot * Vec3::Y;

                let preview_len = if selected {
                    light.range.clamp(0.5, 4.0)
                } else {
                    0.9
                };
                gizmos.line(origin, origin + forward * preview_len, color);

                let (inner, outer) = light.spot_angles_rad();
                let outer_r = preview_len * outer.tan();
                let center = origin + forward * preview_len;
                draw_circle(&mut gizmos, center, right, up, outer_r, 32, color);

                if selected {
                    for dir in [right, -right, up, -up] {
                        gizmos.line(origin, center + dir * outer_r, color);
                    }
                    if inner > 0.01 {
                        let inner_r = preview_len * inner.tan();
                        draw_circle(
                            &mut gizmos,
                            center,
                            right,
                            up,
                            inner_r,
                            24,
                            base.with_alpha(0.5),
                        );
                    }
                }
            }
            LightKind::Area => {
                let (_, rot, _) = transform.to_scale_rotation_translation();
                let right = rot * Vec3::X;
                let up = rot * Vec3::Y;
                let forward = rot * Vec3::NEG_Z;
                let hw = light.width.max(0.05) * 0.5;
                let hh = light.height.max(0.05) * 0.5;
                let c0 = origin - right * hw - up * hh;
                let c1 = origin + right * hw - up * hh;
                let c2 = origin + right * hw + up * hh;
                let c3 = origin - right * hw + up * hh;
                gizmos.line(c0, c1, color);
                gizmos.line(c1, c2, color);
                gizmos.line(c2, c3, color);
                gizmos.line(c3, c0, color);
                // Emission direction indicator along local -Z.
                let arrow_len = if selected { 0.85 } else { 0.45 };
                gizmos.line(origin, origin + forward * arrow_len, color);
            }
        }
    }
}

fn draw_circle(
    gizmos: &mut Gizmos<LightOverlayGizmos>,
    center: Vec3,
    axis_a: Vec3,
    axis_b: Vec3,
    radius: f32,
    segments: usize,
    color: Color,
) {
    for i in 0..segments {
        let a0 = (i as f32 / segments as f32) * TAU;
        let a1 = ((i + 1) as f32 / segments as f32) * TAU;
        let p0 = center + (axis_a * a0.cos() + axis_b * a0.sin()) * radius;
        let p1 = center + (axis_a * a1.cos() + axis_b * a1.sin()) * radius;
        gizmos.line(p0, p1, color);
    }
}

#[cfg(test)]
mod tests {
    use super::hdri::{
        FALLBACK_CUBEMAP_SIZE, HdriEnvironment, HdriStatus, apply_hdri_environment,
        decode_radiance_hdr, load_hdri_cubemap_or_fallback,
    };
    use super::*;
    use crate::camera::ViewportCamera;
    use crate::history::{EditRequest, History, HistoryPlugin, HistoryRequest};
    use crate::look::{Look, LookPreset, apply_look};
    use crate::scene::ObjectId;
    use crate::views::ViewMode;
    use bevy::camera::Exposure;
    use bevy::core_pipeline::tonemapping::Tonemapping;
    use bevy::light::atmosphere::ScatteringMedium;
    use bevy::light::{
        Atmosphere, AtmosphereEnvironmentMapLight, GeneratedEnvironmentMapLight, Skybox, SunDisk,
    };
    use bevy::pbr::AtmosphereSettings;
    use bevy::render::render_resource::{TextureFormat, TextureViewDimension};
    use bevy::render::view::ColorGrading;
    use bevy::state::app::StatesPlugin;

    #[test]
    fn physical_unit_conversions_round_trip() {
        let lm = 12_566.371_f32;
        assert!((lumens_to_candela(4.0 * PI) - 1.0).abs() < 1e-5);
        assert!((candela_to_lumens(1.0) - 4.0 * PI).abs() < 1e-5);

        for unit in IntensityUnit::ALL {
            let converted = unit.display_from_lumens(lm);
            let back = unit.to_lumens(converted);
            assert!(
                (back - lm).abs() < 1e-2,
                "round-trip failed for {unit:?}: {lm} -> {converted} -> {back}"
            );
        }

        // Physical wattage checks matching Bevy light_consts::lumens.
        assert!((IntensityUnit::WattsLed.to_lumens(10.0) - 900.0).abs() < 1e-3);
        assert!((IntensityUnit::WattsIncandescent.to_lumens(100.0) - 1380.0).abs() < 1e-3);
    }

    #[test]
    fn kelvin_to_srgb_physical_curve_and_clamping() {
        let warm = kelvin_to_srgb(2700.0);
        assert!(warm[0] > warm[1] && warm[1] > warm[2], "warm={warm:?}");

        let daylight = kelvin_to_srgb(6500.0);
        assert!(
            daylight[0] > 0.95 && daylight[1] > 0.95 && daylight[2] > 0.95,
            "daylight={daylight:?}"
        );

        let cool = kelvin_to_srgb(10_000.0);
        assert!(cool[2] > cool[1] && cool[1] > cool[0], "cool={cool:?}");

        // Extreme and non-finite inputs clamp cleanly without NaN.
        for k in [0.0, -500.0, 100.0, 100_000.0, f32::NAN, f32::INFINITY] {
            let rgb = kelvin_to_srgb(k);
            for c in rgb {
                assert!(
                    c.is_finite() && (0.0..=1.0).contains(&c),
                    "k={k} rgb={rgb:?}"
                );
            }
        }
    }

    fn light_test_app() -> App {
        let mut app = App::new();
        app.add_plugins(HistoryPlugin)
            .init_resource::<Assets<Mesh>>()
            .init_resource::<Assets<StandardMaterial>>()
            .init_resource::<ObjectIds>()
            .init_resource::<SelectionCounter>()
            .init_resource::<crate::gizmo::GizmoInteraction>()
            .init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<ButtonInput<MouseButton>>()
            .init_resource::<bevy_egui::input::EguiWantsInput>()
            .add_message::<SpawnLightRequest>()
            .add_systems(Update, (spawn_requested_lights, sync_scene_lights).chain());
        app
    }

    #[test]
    fn spawn_and_sync_point_spot_area_lights() {
        let mut app = light_test_app();
        for kind in LightKind::ALL {
            app.world_mut().write_message(SpawnLightRequest(kind));
        }
        app.update();
        // Second update lets newly spawned entities receive their Bevy light components via sync.
        app.update();

        let world = app.world_mut();
        let lights: Vec<_> = world
            .query::<(
                Entity,
                &ObjectId,
                &SceneLight,
                Option<&PointLight>,
                Option<&SpotLight>,
                Option<&Mesh3d>,
                Option<&NotShadowCaster>,
            )>()
            .iter(world)
            .map(|(e, id, l, p, s, m, nsc)| {
                (
                    *id,
                    e,
                    *l,
                    p.copied(),
                    s.copied(),
                    m.is_some(),
                    nsc.is_some(),
                )
            })
            .collect();
        assert_eq!(lights.len(), 3);

        for (_, _, scene_light, point, spot, has_mesh, has_nsc) in &lights {
            assert!(*has_mesh, "placed lights need a selectable proxy mesh");
            assert!(*has_nsc, "proxy mesh must not self-shadow");
            match scene_light.kind {
                LightKind::Point => {
                    let p = point.expect("Point light must have Bevy PointLight");
                    assert!(spot.is_none());
                    assert_eq!(p.intensity, scene_light.intensity_lumens);
                    assert_eq!(p.range, scene_light.range);
                    assert_eq!(p.shadow_maps_enabled, scene_light.shadows);
                }
                LightKind::Spot => {
                    let s = spot.expect("Spot light must have Bevy SpotLight");
                    assert!(point.is_none());
                    let (inner, outer) = scene_light.spot_angles_rad();
                    assert!((s.inner_angle - inner).abs() < 1e-5);
                    assert!((s.outer_angle - outer).abs() < 1e-5);
                    assert_eq!(s.shadow_maps_enabled, scene_light.shadows);
                }
                LightKind::Area => {
                    let s = spot.expect("Area light approximates with Bevy SpotLight");
                    assert!(point.is_none());
                    assert!((s.outer_angle - AREA_OUTER_ANGLE_DEG.to_radians()).abs() < 1e-5);
                    assert!((s.radius - scene_light.area_specular_radius()).abs() < 1e-5);
                    assert_eq!(s.shadow_maps_enabled, scene_light.shadows);
                }
            }
        }

        // Switching Point -> Spot and disabling zeroes intensity cleanly.
        let point_entity = lights
            .iter()
            .find(|(_, _, l, ..)| l.kind == LightKind::Point)
            .unwrap()
            .1;
        {
            let mut l = app.world_mut().get_mut::<SceneLight>(point_entity).unwrap();
            l.kind = LightKind::Spot;
            l.enabled = false;
        }
        app.update();
        assert!(app.world().get::<PointLight>(point_entity).is_none());
        let spot = app.world().get::<SpotLight>(point_entity).unwrap();
        assert_eq!(spot.intensity, 0.0);
    }

    #[test]
    fn light_edits_and_lifecycle_undo_redo() {
        let mut app = light_test_app();

        // 1. Spawn a Spot light (recorded as Change::Create).
        app.world_mut()
            .write_message(SpawnLightRequest(LightKind::Spot));
        app.update();
        app.update();

        let (entity, id, initial) = {
            let world = app.world_mut();
            let (e, id, l) = world
                .query::<(Entity, &ObjectId, &SceneLight)>()
                .single(world)
                .unwrap();
            (e, *id, *l)
        };
        assert_eq!(initial.kind, LightKind::Spot);
        assert!(app.world().get::<SpotLight>(entity).is_some());

        // 2. Edit light parameters and record Change::Light.
        let edited = SceneLight {
            temperature_k: 6500.0,
            intensity_lumens: 12_000.0,
            outer_angle_deg: 60.0,
            inner_angle_deg: 30.0,
            shadows: false,
            ..initial
        };
        *app.world_mut().get_mut::<SceneLight>(entity).unwrap() = edited;
        app.world_mut()
            .resource_mut::<History>()
            .record(Transaction::new(
                "Edit light",
                vec![Change::Light {
                    id,
                    before: initial,
                    after: edited,
                }],
            ));
        app.update();
        let spot_after = *app.world().get::<SpotLight>(entity).unwrap();
        assert_eq!(spot_after.intensity, 12_000.0);
        assert!(!spot_after.shadow_maps_enabled);
        assert!((spot_after.outer_angle - 60.0_f32.to_radians()).abs() < 1e-5);

        // 3. Undo parameter edit -> restores SceneLight AND Bevy SpotLight.
        app.world_mut().write_message(HistoryRequest::Undo);
        app.update();
        app.update();
        assert_eq!(*app.world().get::<SceneLight>(entity).unwrap(), initial);
        let spot_undone = *app.world().get::<SpotLight>(entity).unwrap();
        assert_eq!(spot_undone.intensity, initial.intensity_lumens);
        assert!(spot_undone.shadow_maps_enabled);

        // 4. Redo parameter edit -> re-applies SceneLight AND Bevy SpotLight.
        app.world_mut().write_message(HistoryRequest::Redo);
        app.update();
        app.update();
        assert_eq!(*app.world().get::<SceneLight>(entity).unwrap(), edited);
        assert_eq!(
            app.world().get::<SpotLight>(entity).unwrap().intensity,
            12_000.0
        );

        // 5. Duplicate selected light -> 2 lights with independent SpotLight components.
        app.world_mut()
            .write_message(EditRequest::DuplicateSelected);
        app.update();
        app.update();
        let count = {
            let world = app.world_mut();
            world
                .query::<(&SceneLight, &SpotLight)>()
                .iter(world)
                .count()
        };
        assert_eq!(count, 2);

        // 6. Undo duplicate -> back to 1 light; Delete + Undo restores with same ObjectId.
        app.world_mut().write_message(HistoryRequest::Undo);
        app.update();
        app.world_mut().entity_mut(entity).insert(Selected(99));
        app.world_mut().write_message(EditRequest::DeleteSelected);
        app.update();
        let remaining = {
            let world = app.world_mut();
            world.query::<&SceneLight>().iter(world).count()
        };
        assert_eq!(remaining, 0);

        app.world_mut().write_message(HistoryRequest::Undo);
        app.update();
        app.update();
        let restored = {
            let world = app.world_mut();
            world
                .query::<(&ObjectId, &SceneLight, &SpotLight)>()
                .iter(world)
                .map(|(i, l, s)| (*i, *l, *s))
                .collect::<Vec<_>>()
        };
        assert_eq!(restored.len(), 1);
        assert_eq!(restored[0].0, id);
        assert_eq!(restored[0].1, edited);
        assert_eq!(restored[0].2.intensity, 12_000.0);
    }

    fn assert_valid_cubemap(image: &Image, expected_size: u32) {
        let size = image.texture_descriptor.size;
        assert_eq!(size.width, expected_size);
        assert_eq!(size.height, expected_size);
        assert_eq!(size.depth_or_array_layers, 6);
        assert!(size.width.is_power_of_two());
        assert_eq!(image.texture_descriptor.format, TextureFormat::Rgba16Float);
        assert_eq!(
            image
                .texture_view_descriptor
                .as_ref()
                .and_then(|v| v.dimension),
            Some(TextureViewDimension::Cube)
        );
        let expected_bytes = (expected_size as usize) * (expected_size as usize) * 6 * 8;
        assert_eq!(image.data.as_ref().map(Vec::len), Some(expected_bytes));
    }

    #[test]
    fn hdri_missing_undecodable_and_exr_fall_back_safely() {
        // Empty path -> clean procedural sky.
        let (img, status) = load_hdri_cubemap_or_fallback("");
        assert_eq!(status, HdriStatus::Procedural);
        assert_valid_cubemap(&img, FALLBACK_CUBEMAP_SIZE);

        // Missing file -> fallback with clear diagnostic.
        let missing = std::env::temp_dir().join("tecta_does_not_exist_phase25.hdr");
        let (img, status) = load_hdri_cubemap_or_fallback(&missing.display().to_string());
        assert!(status.is_fallback(), "expected fallback, got {status:?}");
        assert_valid_cubemap(&img, FALLBACK_CUBEMAP_SIZE);

        // EXR -> clear Cargo feature diagnostic + procedural fallback.
        let (img, status) = load_hdri_cubemap_or_fallback("skies/studio.exr");
        assert!(matches!(
            status,
            HdriStatus::Fallback { ref reason, .. } if reason.contains("bevy/exr")
        ));
        assert_valid_cubemap(&img, FALLBACK_CUBEMAP_SIZE);

        // Undecodable corrupt PNG and corrupt HDR -> fallback safely without panic.
        let dir = std::env::temp_dir().join(format!("tecta_hdri_corrupt_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();

        let bad_png = dir.join("corrupt.png");
        std::fs::write(&bad_png, b"not a valid png file").unwrap();
        let (img, status) = load_hdri_cubemap_or_fallback(&bad_png.display().to_string());
        assert!(
            status.is_fallback(),
            "corrupt PNG must fall back: {status:?}"
        );
        assert_valid_cubemap(&img, FALLBACK_CUBEMAP_SIZE);

        let bad_hdr = dir.join("corrupt.hdr");
        std::fs::write(&bad_hdr, b"#?RADIANCE\n\n-Y 4 +X 8\ntruncated").unwrap();
        let (img, status) = load_hdri_cubemap_or_fallback(&bad_hdr.display().to_string());
        assert!(
            status.is_fallback(),
            "corrupt HDR must fall back: {status:?}"
        );
        assert_valid_cubemap(&img, FALLBACK_CUBEMAP_SIZE);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn hdri_decodes_png_and_radiance_hdr_to_cubemap() {
        let dir = std::env::temp_dir().join(format!("tecta_hdri_ok_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();

        // 1. Valid 4x2 PNG written via Bevy Image + DynamicImage::save.
        let mut png_img = Image::new_fill(
            bevy::render::render_resource::Extent3d {
                width: 4,
                height: 2,
                depth_or_array_layers: 1,
            },
            bevy::render::render_resource::TextureDimension::D2,
            &[200, 180, 160, 255],
            TextureFormat::Rgba8UnormSrgb,
            bevy::asset::RenderAssetUsages::default(),
        );
        png_img.data = Some([200, 180, 160, 255].repeat(8));
        let png_path = dir.join("sky.png");
        png_img
            .try_into_dynamic()
            .unwrap()
            .to_rgb8()
            .save(&png_path)
            .unwrap();

        let (cube, status) = load_hdri_cubemap_or_fallback(&png_path.display().to_string());
        assert_eq!(
            status,
            HdriStatus::Loaded {
                path: png_path.display().to_string(),
                width: 4,
                height: 2,
                format: "PNG",
            }
        );
        assert_valid_cubemap(&cube, FALLBACK_CUBEMAP_SIZE);

        // 2. Valid 8x4 Radiance .hdr with RLE scanlines encoding linear radiance > 1.0.
        let mut hdr_bytes = b"#?RADIANCE\nFORMAT=32-bit_rle_rgbe\n\n-Y 4 +X 8\n".to_vec();
        // RGBE [128, 128, 128, 130] => (128.5) * 2^(130-136) = 128.5 / 64 ≈ 2.0078 (> 1.0 HDR!).
        for _y in 0..4 {
            hdr_bytes.extend_from_slice(&[2, 2, 0, 8]); // new-style RLE header for width=8
            for ch_val in [128u8, 128, 128, 130] {
                hdr_bytes.push(128 + 8); // run of 8 identical bytes
                hdr_bytes.push(ch_val);
            }
        }
        let decoded = decode_radiance_hdr(&hdr_bytes).unwrap();
        assert_eq!((decoded.width, decoded.height), (8, 4));
        assert!(decoded.pixels[0][0] > 1.9 && decoded.pixels[0][0] < 2.1);

        let hdr_path = dir.join("studio.hdr");
        std::fs::write(&hdr_path, &hdr_bytes).unwrap();
        let (cube, status) = load_hdri_cubemap_or_fallback(&hdr_path.display().to_string());
        assert_eq!(
            status,
            HdriStatus::Loaded {
                path: hdr_path.display().to_string(),
                width: 8,
                height: 4,
                format: "HDR",
            }
        );
        assert_valid_cubemap(&cube, FALLBACK_CUBEMAP_SIZE);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn hdri_environment_system_applies_rotation_intensity_and_fallback() {
        let mut app = App::new();
        app.add_plugins(StatesPlugin)
            .init_state::<ViewMode>()
            .init_resource::<Assets<Image>>()
            .init_resource::<HdriEnvironment>()
            .add_systems(Update, apply_hdri_environment);

        let cam = app.world_mut().spawn(ViewportCamera).id();

        // Disabled by default: nothing attached to the camera.
        app.update();
        assert!(app.world().get::<Skybox>(cam).is_none());
        assert!(
            app.world()
                .get::<GeneratedEnvironmentMapLight>(cam)
                .is_none()
        );

        // Enable with a missing path -> safe fallback + rotation + intensity applied.
        {
            let mut hdri = app.world_mut().resource_mut::<HdriEnvironment>();
            hdri.load_file("missing_env_phase25.hdr");
            hdri.rotation_deg = 90.0;
            hdri.intensity = 1500.0;
        }
        app.update();

        assert!(
            app.world()
                .resource::<HdriEnvironment>()
                .status
                .is_fallback()
        );
        let sky = app.world().get::<Skybox>(cam).expect("Skybox attached");
        assert_eq!(sky.brightness, 1500.0);
        let expected_rot = Quat::from_rotation_y(FRAC_PI_2);
        assert!(sky.rotation.abs_diff_eq(expected_rot, 1e-5));

        let gen_env = app
            .world()
            .get::<GeneratedEnvironmentMapLight>(cam)
            .expect("GeneratedEnvironmentMapLight attached");
        assert_eq!(gen_env.intensity, 1500.0);
        assert!(gen_env.rotation.abs_diff_eq(expected_rot, 1e-5));

        // Disabling HDRI cleanly removes Skybox & GeneratedEnvironmentMapLight.
        app.world_mut().resource_mut::<HdriEnvironment>().enabled = false;
        app.update();
        assert!(app.world().get::<Skybox>(cam).is_none());
        assert!(
            app.world()
                .get::<GeneratedEnvironmentMapLight>(cam)
                .is_none()
        );
    }

    #[test]
    fn existing_sun_and_sky_presets_unchanged() {
        // HDRI is off by default so existing Look presets run unchanged.
        assert!(!HdriEnvironment::default().enabled);

        let expected = [
            (LookPreset::Morning, 9.3, 118.0, 1.0, true, 13.7, false),
            (LookPreset::Noon, 12.5, 160.0, 1.0, true, 15.0, false),
            (LookPreset::GoldenHour, 17.7, 250.0, 1.0, true, 13.6, false),
            (LookPreset::Overcast, 13.0, 180.0, 0.18, false, 12.6, false),
            (LookPreset::BlueHour, 18.75, 265.0, 1.0, true, 10.0, false),
            (LookPreset::Interior, 15.5, 210.0, 1.0, true, 11.0, true),
        ];
        for (preset, time, azimuth, sun, sun_disk, exposure, shafts) in expected {
            let mut look = Look::default();
            look.apply_preset(preset);
            assert_eq!(look.time, time, "{preset:?}");
            assert_eq!(look.azimuth, azimuth, "{preset:?}");
            assert_eq!(look.sun, sun, "{preset:?}");
            assert_eq!(look.sun_disk, sun_disk, "{preset:?}");
            assert_eq!(look.exposure, exposure, "{preset:?}");
            assert_eq!(look.light_shafts, shafts, "{preset:?}");
            let dir = look.sun_direction();
            assert!(dir.is_finite() && (dir.length() - 1.0).abs() < 1e-4);
        }

        // Verify Look's apply_look still creates Atmosphere + SunDisk + Exposure when HDRI is off,
        // defers Atmosphere while HDRI is active, and restores Atmosphere when HDRI turns back off.
        let mut app = App::new();
        app.add_plugins(StatesPlugin)
            .init_state::<ViewMode>()
            .init_resource::<Look>()
            .init_resource::<HdriEnvironment>()
            .init_resource::<Assets<ScatteringMedium>>()
            .add_systems(Update, apply_look);

        let cam = app
            .world_mut()
            .spawn((
                ViewportCamera,
                Exposure::default(),
                Tonemapping::default(),
                ColorGrading::default(),
            ))
            .id();
        let sun = app
            .world_mut()
            .spawn((DirectionalLight::default(), Transform::default()))
            .id();

        {
            let mut look = app.world_mut().resource_mut::<Look>();
            look.apply_preset(LookPreset::Noon);
            look.enabled = true;
        }
        app.update();

        assert!(app.world().get::<AtmosphereSettings>(cam).is_some());
        assert!(
            app.world()
                .get::<AtmosphereEnvironmentMapLight>(cam)
                .is_some()
        );
        assert!(app.world().get::<SunDisk>(sun).is_some());
        assert_eq!(app.world().get::<Exposure>(cam).unwrap().ev100, 15.0);
        let atmo_count = {
            let world = app.world_mut();
            world.query::<&Atmosphere>().iter(world).count()
        };
        assert_eq!(atmo_count, 1);

        // Turning HDRI on defers procedural Atmosphere without disturbing Sun or Exposure.
        app.world_mut().resource_mut::<HdriEnvironment>().enabled = true;
        app.update();
        assert!(app.world().get::<AtmosphereSettings>(cam).is_none());
        assert!(
            app.world()
                .get::<AtmosphereEnvironmentMapLight>(cam)
                .is_none()
        );
        assert_eq!(app.world().get::<Exposure>(cam).unwrap().ev100, 15.0);

        // Turning HDRI back off restores the procedural Atmosphere sky.
        app.world_mut().resource_mut::<HdriEnvironment>().enabled = false;
        app.update();
        assert!(app.world().get::<AtmosphereSettings>(cam).is_some());
        assert!(
            app.world()
                .get::<AtmosphereEnvironmentMapLight>(cam)
                .is_some()
        );
    }
}
