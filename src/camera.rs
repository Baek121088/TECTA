//! Viewport camera and the overlay camera that draws the workspace UI.
//!
//! The 3D camera renders full-bleed across the entire window so floating
//! Liquid Glass chrome can refract and blur the live 3D scene behind it.
//! [`ViewportRegion`] tracks the full physical 3D render area; [`SafeViewport`]
//! tracks the unobstructed logical region between floating panels.

use bevy::camera::visibility::RenderLayers;
use bevy::camera::{CameraOutputMode, CameraUpdateSystems};
use bevy::prelude::*;
use bevy::render::render_resource::BlendState;
use bevy::window::PrimaryWindow;
use bevy_egui::{EguiGlobalSettings, EguiPostUpdateSet, PrimaryEguiContext, egui};

use crate::glass::LiquidGlassTarget;
use crate::navigation::FlyCamera;

/// Initial flight speed in meters per second.
const DEFAULT_FLY_SPEED: f32 = 4.0;

pub struct CameraPlugin;

impl Plugin for CameraPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<ViewportRegion>()
            .init_resource::<SafeViewport>()
            .add_systems(Startup, spawn_cameras)
            // Apply the region the UI computed this frame before Bevy updates
            // camera projections, so resizing never shows a stretched frame.
            .configure_sets(
                PostUpdate,
                EguiPostUpdateSet::EndPass.before(CameraUpdateSystems),
            )
            .add_systems(
                PostUpdate,
                fit_viewport_camera
                    .after(EguiPostUpdateSet::EndPass)
                    .before(CameraUpdateSystems),
            );
    }
}

/// Window area rendered by the 3D viewport, in physical pixels (full window).
#[derive(Resource, Default, Clone, Copy, PartialEq)]
pub struct ViewportRegion(pub Option<URect>);

impl ViewportRegion {
    /// Whether the window's cursor is inside the viewport.
    pub fn contains_cursor(&self, window: &Window) -> bool {
        match (window.physical_cursor_position(), self.0) {
            (Some(pos), Some(rect)) => rect.as_rect().contains(pos),
            _ => false,
        }
    }
}

/// Unobstructed logical viewport area between floating Liquid Glass chrome
/// (top islands, left dock, right inspector and bottom status pill), in egui
/// logical points.
#[derive(Resource, Default, Clone, Copy, PartialEq)]
pub struct SafeViewport(pub Option<egui::Rect>);

/// Marks the camera that renders the 3D scene.
#[derive(Component)]
pub struct ViewportCamera;

fn spawn_cameras(mut commands: Commands, mut egui_settings: ResMut<EguiGlobalSettings>) {
    // The UI gets its own camera instead of attaching to the 3D one.
    egui_settings.auto_create_primary_context = false;

    let view = Transform::from_xyz(4.5, 3.5, 6.0).looking_at(Vec3::new(0.0, 0.4, 0.0), Vec3::Y);
    commands.spawn((
        Name::new("Viewport Camera"),
        ViewportCamera,
        LiquidGlassTarget,
        FlyCamera::new(&view, DEFAULT_FLY_SPEED),
        Camera3d::default(),
        Projection::Perspective(PerspectiveProjection {
            fov: 45f32.to_radians(),
            ..default()
        }),
        view,
    ));

    // Full-window overlay that renders only egui, blended over the scene.
    commands.spawn((
        Name::new("UI Camera"),
        PrimaryEguiContext,
        Camera2d,
        // A texture of its own. Multisampled, it would share the one of the
        // draft view, and lay the last picture drawn there, such as a camera
        // inset and its empty surroundings, over the whole window again.
        Msaa::Off,
        RenderLayers::none(),
        Camera {
            order: 10,
            output_mode: CameraOutputMode::Write {
                blend_state: Some(BlendState::ALPHA_BLENDING),
                clear_color: ClearColorConfig::None,
            },
            clear_color: ClearColorConfig::Custom(Color::NONE),
            ..default()
        },
    ));
}

pub(crate) fn fit_viewport_camera(
    mut region: ResMut<ViewportRegion>,
    preview: Option<Res<crate::cameras::CameraPreview>>,
    window: Single<&Window, With<PrimaryWindow>>,
    mut camera: Single<&mut Camera, With<ViewportCamera>>,
) {
    let window_size = window.physical_size();
    let full = (window_size.x > 0 && window_size.y > 0)
        .then(|| URect::from_corners(UVec2::ZERO, window_size));
    region.set_if_neq(ViewportRegion(full));

    // Minimized windows have no drawable area: stop rendering instead of
    // falling back to an invalid surface. Full-viewport placed camera preview
    // also pauses the editor camera without altering its transform.
    let active = full.is_some() && !preview.is_some_and(|p| p.blocks_editor_camera());
    if camera.is_active != active {
        camera.is_active = active;
    }
    if camera.viewport.is_some() {
        camera.viewport = None;
    }
}
