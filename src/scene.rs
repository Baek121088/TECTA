//! Test scene: a matte gray cube on a neutral ground plane, lit by a sun.

use bevy::light::CascadeShadowConfigBuilder;
use bevy::prelude::*;

/// Reference plane, excluded from marquee selection.
#[derive(Component)]
pub struct Ground;

pub struct ScenePlugin;

impl Plugin for ScenePlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<ObjectIds>()
            .add_systems(Startup, (spawn_starter_objects, spawn_sun));
    }
}

/// Stable identity of a scene object. Unlike `Entity`, it is never reused,
/// so it can be referenced across sessions. Only scene objects carry one;
/// editor helpers (grid, cameras) do not and are never selectable.
#[derive(Component, Default, Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ObjectId(pub u64);

/// Source of new [`ObjectId`]s.
#[derive(Resource, Default, Clone, Copy)]
pub struct ObjectIds {
    last: u64,
}

impl ObjectIds {
    pub(crate) fn high_water(&self) -> u64 {
        self.last
    }

    pub(crate) fn reserve_through(&mut self, id: u64) {
        self.last = self.last.max(id);
    }

    pub fn next(&mut self) -> ObjectId {
        self.last += 1;
        ObjectId(self.last)
    }
}

/// The objects of a new project, shared by app start and File ▸ New.
pub(crate) fn spawn_starter_objects(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut ids: ResMut<ObjectIds>,
) {
    // Ground plane, 40 m x 40 m.
    commands.spawn((
        Ground,
        Name::new("Ground"),
        ids.next(),
        Mesh3d(meshes.add(ground_mesh())),
        MeshMaterial3d(materials.add(StandardMaterial {
            base_color: Color::srgb(0.41, 0.405, 0.39),
            perceptual_roughness: 1.0,
            reflectance: 0.2,
            ..default()
        })),
    ));

    // Keep the centre pivot while making the starter cube face-editable.
    let mut cube = crate::mass::Mass::block(0, Vec3::ONE);
    for p in &mut cube.vertices {
        *p -= Vec3::Y * 0.5;
    }
    commands.spawn((
        Name::new("Cube"),
        ids.next(),
        cube,
        MeshMaterial3d(materials.add(StandardMaterial {
            base_color: Color::srgb(0.6, 0.6, 0.6),
            perceptual_roughness: 0.9,
            reflectance: 0.3,
            ..default()
        })),
        Transform::from_xyz(0.0, 0.5, 0.0),
    ));
}

const GROUND_SIZE: f32 = 40.0;

/// The ground plane, its texture coordinates in metres like every wall's, so
/// a paving stone is as large as it is in a wall.
pub(crate) fn ground_mesh() -> Mesh {
    let mut mesh = Mesh::from(Plane3d::default().mesh().size(GROUND_SIZE, GROUND_SIZE));
    if let Some(bevy::mesh::VertexAttributeValues::Float32x2(uvs)) =
        mesh.attribute_mut(Mesh::ATTRIBUTE_UV_0)
    {
        for uv in uvs {
            *uv = uv.map(|c| c * GROUND_SIZE);
        }
    }
    mesh
}

/// Whether this is the ground as older projects saved it: one repeat of a
/// texture over all of it.
pub(crate) fn is_stretched_ground(mesh: &Mesh) -> bool {
    use bevy::mesh::VertexAttributeValues::{Float32x2, Float32x3};
    let (Some(Float32x3(points)), Some(Float32x2(uvs))) = (
        mesh.attribute(Mesh::ATTRIBUTE_POSITION),
        mesh.attribute(Mesh::ATTRIBUTE_UV_0),
    ) else {
        return false;
    };
    let half = GROUND_SIZE * 0.5;
    points.len() == 4
        && points
            .iter()
            .all(|p| (p[0].abs() - half).abs() < 1e-3 && (p[2].abs() - half).abs() < 1e-3)
        && uvs.iter().flatten().all(|c| (-1e-3..=1.001).contains(c))
}

fn spawn_sun(mut commands: Commands) {
    // Sun. Gaussian PCF (the camera default) softens the shadow edges.
    commands.spawn((
        Name::new("Sun"),
        DirectionalLight {
            illuminance: 8_000.0,
            shadow_maps_enabled: true,
            ..default()
        },
        CascadeShadowConfigBuilder {
            num_cascades: 2,
            maximum_distance: 40.0,
            first_cascade_far_bound: 8.0,
            ..default()
        }
        .build(),
        // Key light from the upper left so the shadow falls into view.
        Transform::from_xyz(-5.0, 9.0, 3.0).looking_at(Vec3::ZERO, Vec3::Y),
    ));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_paving_stone_on_the_ground_has_its_true_size() {
        let ground = ground_mesh();
        let Some(bevy::mesh::VertexAttributeValues::Float32x2(uvs)) =
            ground.attribute(Mesh::ATTRIBUTE_UV_0)
        else {
            panic!("the ground has texture coordinates");
        };
        let widest = uvs.iter().flatten().copied().fold(0.0, f32::max);
        assert_eq!(widest, GROUND_SIZE, "one unit is a metre");
        assert!(!is_stretched_ground(&ground));
        let old = Mesh::from(Plane3d::default().mesh().size(GROUND_SIZE, GROUND_SIZE));
        assert!(is_stretched_ground(&old));
        assert!(!is_stretched_ground(&Mesh::from(Cuboid::default())));
    }
}
