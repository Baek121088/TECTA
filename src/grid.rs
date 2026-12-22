//! World-space construction grid.
//!
//! A large plane carries the grid shader and follows the camera across the
//! active construction plane (ground in perspective and top views, the view
//! plane in front and right views), so the grid is effectively infinite.

use std::f32::consts::FRAC_PI_2;

use bevy::asset::{AssetPath, embedded_asset, embedded_path};
use bevy::light::NotShadowCaster;
use bevy::prelude::*;
use bevy::render::render_resource::AsBindGroup;
use bevy::shader::ShaderRef;

use crate::camera::ViewportCamera;
use crate::views::ViewMode;

/// Edge length of the grid plane in meters. It must cover the distance fade
/// in perspective and the widest orthographic view.
const GRID_SIZE: f32 = 8000.0;

pub struct GridPlugin;

impl Plugin for GridPlugin {
    fn build(&self, app: &mut App) {
        embedded_asset!(app, "grid.wesl");
        app.add_plugins(MaterialPlugin::<GridMaterial>::default())
            .add_systems(Startup, spawn_grid)
            .add_systems(
                PostUpdate,
                follow_camera.before(TransformSystems::Propagate),
            );
    }
}

/// The grid is drawn entirely by its shader and has no parameters.
#[derive(Asset, TypePath, AsBindGroup, Clone, Default)]
pub struct GridMaterial {}

impl Material for GridMaterial {
    fn fragment_shader() -> ShaderRef {
        ShaderRef::Path(
            AssetPath::from_path_buf(embedded_path!("grid.wesl")).with_source("embedded"),
        )
    }

    fn alpha_mode(&self) -> AlphaMode {
        AlphaMode::Blend
    }

    fn enable_prepass() -> bool {
        false
    }

    fn enable_shadows() -> bool {
        false
    }
}

#[derive(Component)]
struct Grid;

fn spawn_grid(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<GridMaterial>>,
) {
    commands.spawn((
        Name::new("Grid"),
        Grid,
        Mesh3d(meshes.add(Plane3d::default().mesh().size(GRID_SIZE, GRID_SIZE))),
        MeshMaterial3d(materials.add(GridMaterial::default())),
        NotShadowCaster,
    ));
}

/// Keeps the grid under the camera, on the plane of the current view.
fn follow_camera(
    mode: Res<State<ViewMode>>,
    levels: Res<crate::levels::Levels>,
    camera: Single<&Transform, (With<ViewportCamera>, Without<Grid>)>,
    mut grid: Single<&mut Transform, With<Grid>>,
) {
    let eye = camera.translation;
    // The plan grid lies on the floor being worked on.
    let floor = levels.current().elevation;
    let (rotation, position) = match mode.get() {
        // Plane3d faces +Y.
        ViewMode::Perspective | ViewMode::Top => (Quat::IDENTITY, Vec3::new(eye.x, floor, eye.z)),
        ViewMode::Front => (
            Quat::from_rotation_x(FRAC_PI_2),
            Vec3::new(eye.x, eye.y, 0.0),
        ),
        ViewMode::Right => (
            Quat::from_rotation_z(-FRAC_PI_2),
            Vec3::new(0.0, eye.y, eye.z),
        ),
    };
    grid.rotation = rotation;
    grid.translation = position;
}
