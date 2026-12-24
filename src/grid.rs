//! World-space construction grid.
//!
//! A plane carries the grid shader and lies on the active construction plane
//! (the floor being worked on in perspective and top views, the view plane in
//! front and right views). It reaches as far as the scene does and a little
//! beyond, and grows with it.

use std::f32::consts::FRAC_PI_2;

use bevy::asset::{AssetPath, embedded_asset, embedded_path};
use bevy::camera::primitives::Aabb;
use bevy::light::NotShadowCaster;
use bevy::prelude::*;
use bevy::render::render_resource::AsBindGroup;
use bevy::shader::ShaderRef;

use crate::ghost::Preview;
use crate::scene::{Ground, ObjectId};
use crate::views::ViewMode;

/// The grid ends on multiples of this, in meters.
const STEP: f32 = 5.0;
/// Free room around the scene, and half the size of an empty scene's grid.
const MARGIN: f32 = 4.0;
const EMPTY: f32 = 10.0;

/// Whether the construction grid shows. Not saved: it belongs to the editor.
#[derive(Resource, Clone, Copy, PartialEq, Eq)]
pub(crate) struct GridView {
    pub shown: bool,
}

impl Default for GridView {
    fn default() -> Self {
        Self { shown: true }
    }
}

pub struct GridPlugin;

impl Plugin for GridPlugin {
    fn build(&self, app: &mut App) {
        embedded_asset!(app, "grid.wesl");
        app.init_resource::<GridView>()
            .add_plugins(MaterialPlugin::<GridMaterial>::default())
            .add_systems(Startup, spawn_grid)
            .add_systems(PostUpdate, fit_scene.before(TransformSystems::Propagate));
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
        Mesh3d(meshes.add(Plane3d::default().mesh().size(1.0, 1.0))),
        MeshMaterial3d(materials.add(GridMaterial::default())),
        NotShadowCaster,
    ));
}

/// The sides of the grid along one axis for what reaches from `min` to `max`.
fn reach(min: f32, max: f32) -> (f32, f32) {
    if min > max {
        return (-EMPTY, EMPTY);
    }
    let middle = (min + max) * 0.5;
    let half = ((max - min) * 0.5 + MARGIN).max(EMPTY - STEP * 0.5);
    (
        ((middle - half) / STEP).floor() * STEP,
        ((middle + half) / STEP).ceil() * STEP,
    )
}

/// Lays the grid under the scene, on the plane of the current view.
#[allow(clippy::type_complexity)]
fn fit_scene(
    mode: Res<State<ViewMode>>,
    view: Res<GridView>,
    levels: Res<crate::levels::Levels>,
    scene: Query<
        (&GlobalTransform, &Aabb, &InheritedVisibility),
        (Or<(With<ObjectId>, With<Preview>)>, Without<Ground>),
    >,
    grid: Single<(&mut Transform, &mut Visibility), With<Grid>>,
) {
    let (mut transform, mut visibility) = grid.into_inner();
    if view.is_changed() {
        *visibility = if view.shown {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        };
    }
    if !view.shown {
        return;
    }
    let (mut min, mut max) = (Vec3::MAX, Vec3::MIN);
    for (at, bounds, _) in scene.iter().filter(|(.., visible)| visible.get()) {
        let at = at.affine();
        let middle = at.transform_point3a(bounds.center);
        let half = at.matrix3.abs() * bounds.half_extents;
        min = min.min((middle - half).into());
        max = max.max((middle + half).into());
    }
    let sides = [0, 1, 2].map(|i| reach(min[i], max[i]));
    let middle = Vec3::from(sides.map(|(a, b)| (a + b) * 0.5));
    let size = Vec3::from(sides.map(|(a, b)| b - a));
    // The plan grid lies on the floor being worked on.
    let floor = levels.current().elevation;
    // Plane3d faces +Y.
    let (rotation, translation, scale) = match mode.get() {
        ViewMode::Perspective | ViewMode::Top => (
            Quat::IDENTITY,
            middle.with_y(floor),
            Vec3::new(size.x, 1.0, size.z),
        ),
        ViewMode::Front => (
            Quat::from_rotation_x(FRAC_PI_2),
            middle.with_z(0.0),
            Vec3::new(size.x, 1.0, size.y),
        ),
        ViewMode::Right => (
            Quat::from_rotation_z(-FRAC_PI_2),
            middle.with_x(0.0),
            Vec3::new(size.y, 1.0, size.z),
        ),
    };
    transform.set_if_neq(Transform {
        translation,
        rotation,
        scale,
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_grid_is_as_large_as_the_scene_needs() {
        // Nothing there: twenty metres round the middle.
        assert_eq!(reach(f32::MAX, f32::MIN), (-10.0, 10.0));
        // A small object: no less than that.
        assert_eq!(reach(-0.5, 0.5), (-10.0, 10.0));
        // A house far off: under it and a little round it, on whole steps.
        assert_eq!(reach(100.0, 130.0), (95.0, 135.0));
    }
}
