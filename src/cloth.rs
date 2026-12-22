//! Architectural fabric. Positions stay local to the rail / cloth transform.
//! Only a running simulation steps. Restoring history always pauses playback.
pub(crate) mod fit;
mod panel;
mod solver;

pub(crate) use panel::Panel;
use solver::Support;

use crate::{
    scene::ObjectId,
    walls::{build_mesh, geometry::MeshData},
};
use bevy::camera::{primitives::Aabb, visibility::VisibilitySystems};
use bevy::prelude::*;

pub struct ClothPlugin;
impl Plugin for ClothPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(
            PostUpdate,
            simulate
                .after(TransformSystems::Propagate)
                .before(crate::materials::MaterialSyncPass)
                .before(VisibilitySystems::CalculateBounds),
        );
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Pins {
    Top,
    Ends,
    Corners,
    None,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Shape {
    Box,
    Sphere,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Settings {
    pub(crate) curtain: bool,
    pub(crate) size: Vec2,
    pub(crate) cells: UVec2,
    pub(crate) pins: Pins,
    pub(crate) mass: f32,
    pub(crate) gravity: f32,
    pub(crate) damping: f32,
    pub(crate) stretch: f32,
    pub(crate) bend: f32,
    pub(crate) wind: Vec3,
    pub(crate) pressure: f32,
    pub(crate) ground: f32,
    pub(crate) support: Option<ObjectId>,
    pub(crate) shape: Shape,
}

impl Settings {
    pub(crate) fn new(curtain: bool, ground: f32) -> Self {
        Self {
            curtain,
            size: Vec2::new(2., 2.),
            cells: UVec2::splat(20),
            pins: if curtain { Pins::Top } else { Pins::None },
            mass: 0.3,
            gravity: 9.81,
            damping: 3.0,
            stretch: 0.95,
            bend: 0.25,
            wind: Vec3::Z,
            pressure: 0.,
            ground,
            support: None,
            shape: Shape::Box,
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Snapshot {
    pub(crate) settings: Settings,
    positions: Vec<Vec3>,
}

crate::project::codec::cases!(Pins {
    Top,
    Ends,
    Corners,
    None
});
crate::project::codec::cases!(Shape { Box, Sphere });
crate::project::codec::record!(Settings {
    curtain,
    size,
    cells,
    pins,
    mass,
    gravity,
    damping,
    stretch,
    bend,
    wind,
    pressure,
    ground,
    support,
    shape
});
crate::project::codec::record!(Snapshot {
    settings,
    positions
});

impl Snapshot {
    #[cfg(test)]
    pub(crate) fn project_fixture() -> Cloth {
        let mut cloth = Cloth::new(Settings {
            support: Some(ObjectId(1)),
            pressure: 0.8,
            ..Settings::new(true, -2.)
        });
        cloth.points.last_mut().unwrap().current.z += 0.3;
        cloth
    }

    pub(crate) fn valid_grid(&self) -> bool {
        let s = self.settings;
        (4..=48).contains(&s.cells.x)
            && (4..=48).contains(&s.cells.y)
            && s.size.min_element() > 0.
            && s.mass > 0.
            && self.positions.len() == ((s.cells.x + 1) * (s.cells.y + 1)) as usize
    }

    pub(crate) fn new(settings: Settings) -> Box<Self> {
        Box::new(Self {
            settings,
            positions: Vec::new(),
        })
    }

    pub(crate) fn restore(&self) -> Cloth {
        let mut cloth = Cloth::new(self.settings);
        if self.positions.len() == cloth.points.len() {
            for (point, &p) in cloth.points.iter_mut().zip(&self.positions) {
                point.current = p;
                point.previous = p;
            }
        }
        cloth
    }
}

#[derive(Clone, Debug)]
pub(crate) enum State {
    Live(Box<Snapshot>),
    Baked(Handle<Mesh>),
}

impl State {
    pub(crate) fn apply(&self, commands: &mut Commands, entity: Entity) {
        let mut object = commands.entity(entity);
        match self {
            Self::Live(snapshot) => {
                // Never write into a mesh retained by bake history or static copies.
                object.remove::<Mesh3d>().insert(snapshot.restore());
            }
            Self::Baked(mesh) => {
                object
                    .remove::<(Cloth, Aabb)>()
                    .insert(Mesh3d(mesh.clone()));
            }
        }
    }
}

struct Point {
    rest: Vec3,
    current: Vec3,
    previous: Vec3,
    pinned: bool,
}

struct Link {
    a: usize,
    b: usize,
    length: f32,
    stiffness: f32,
}

#[derive(Component)]
pub(crate) struct Cloth {
    pub(crate) settings: Settings,
    points: Vec<Point>,
    links: Vec<Link>,
    pub(crate) running: bool,
    quiet_steps: u32,
    accumulator: f32,
}

impl Cloth {
    /// Tells one shape of the fabric from another.
    pub(crate) fn shape_id(&self) -> u64 {
        self.points
            .iter()
            .flat_map(|p| p.current.to_array())
            .fold(0xcbf2_9ce4_8422_2325, |hash, v| {
                (hash ^ u64::from(v.to_bits())).wrapping_mul(0x0100_0000_01b3)
            })
    }

    pub(crate) fn at_rest(&self) -> bool {
        self.quiet_steps >= solver::REST_STEPS
    }

    pub(crate) fn snapshot(&self) -> Box<Snapshot> {
        Box::new(Snapshot {
            settings: self.settings,
            positions: self.points.iter().map(|p| p.current).collect(),
        })
    }

    /// Duplicate the back with opposite winding and normals for single-sided
    /// materials and exporters. Project the *rest* fabric so prints follow folds.
    pub(crate) fn mesh(&self) -> Mesh {
        let mut data = MeshData::default();
        let mut normals = vec![Vec3::ZERO; self.points.len()];
        let stride = self.settings.cells.x as usize + 1;
        let fallback = if self.settings.curtain {
            Vec3::Z
        } else {
            Vec3::Y
        };
        let offset = self.points.len() as u32;
        for i in 0..self.points.len() - stride {
            if (i + 1).is_multiple_of(stride) {
                continue;
            }
            for [a, b, c] in [[i, i + stride, i + 1], [i + 1, i + stride, i + stride + 1]] {
                let p = self.points[a].current;
                let n = (self.points[b].current - p).cross(self.points[c].current - p);
                if n.length_squared() < 1e-16 {
                    continue;
                }
                for k in [a, b, c] {
                    normals[k] += n;
                }
                let [a, b, c] = [a, b, c].map(|k| k as u32);
                data.indices
                    .extend([a, b, c, c + offset, b + offset, a + offset]);
            }
        }
        for sign in [1., -1.] {
            for (point, n) in self.points.iter().zip(&normals) {
                data.positions.push(point.current.to_array());
                data.uvs
                    .push(crate::uv::project(point.rest, fallback).to_array());
                data.normals
                    .push((n.normalize_or(fallback) * sign).to_array());
            }
        }
        build_mesh(data)
    }
}

pub(crate) fn simulate(
    mut commands: Commands,
    time: Res<Time>,
    mut meshes: ResMut<Assets<Mesh>>,
    objects: Query<(&ObjectId, &GlobalTransform, &Aabb), Without<Cloth>>,
    mut cloths: Query<(Entity, &GlobalTransform, &mut Cloth, Option<&Mesh3d>)>,
) {
    for (entity, transform, mut cloth, mesh) in &mut cloths {
        if cloth.running {
            let support = cloth.settings.support.and_then(|id| {
                let (_, t, bounds) = objects.iter().find(|(key, ..)| **key == id)?;
                Some(Support::new(t, bounds, cloth.settings.shape))
            });
            if !cloth.advance(time.delta_secs(), transform.to_matrix(), support) && mesh.is_some() {
                continue;
            }
        } else if mesh.is_some() {
            continue;
        }
        let updated = cloth.mesh();
        if let Some(mut target) = mesh.and_then(|m| meshes.get_mut(m.id())) {
            *target = updated;
        } else {
            commands.entity(entity).insert(Mesh3d(meshes.add(updated)));
        }
        commands.entity(entity).remove::<Aabb>();
    }
}

#[cfg(test)]
mod tests;
