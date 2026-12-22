//! Mass modelling: solid blocks made of planar faces. Draw a block or a
//! prism on the active floor, then push/pull, inset and taper its faces.
//! The faces are the model; the mesh is generated from them.

use bevy::asset::RenderAssetUsages;
use bevy::camera::visibility::VisibilitySystems;
use bevy::mesh::{Indices, PrimitiveTopology};
use bevy::prelude::*;

pub(crate) mod design;
mod edges;
pub mod ops;
pub(crate) mod panels;
mod tool;
pub mod walls;

pub(crate) use tool::{FaceRef, Target};
pub use tool::{MassDefaults, MassEdit, MassOp, MassShape};

pub struct MassPlugin;

impl Plugin for MassPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<design::Desk>()
            .add_systems(
                PostUpdate,
                design::focus.before(TransformSystems::Propagate),
            )
            .add_plugins(tool::MassToolPlugin)
            .add_systems(
                PostUpdate,
                rebuild.before(VisibilitySystems::CalculateBounds),
            );
    }
}

/// A closed solid in its entity's local space, in meters. Each face is a
/// loop of vertex indices, counter-clockwise seen from outside.
#[derive(Component, Clone, Debug, Default, PartialEq)]
pub struct Mass {
    pub level: u64,
    pub vertices: Vec<Vec3>,
    pub faces: Vec<Vec<u32>>,
    pub(crate) design: Option<design::House>,
    /// The stair this mass was built from; face edits drop it.
    pub(crate) stair: Option<crate::stairs::Stair>,
    /// The ornament this mass was built from; face edits drop it.
    pub(crate) ornament: Option<crate::ornament::Ornament>,
}

impl Mass {
    /// Lets go of the settings a direct edit no longer follows.
    pub(crate) fn free(&mut self) {
        self.design = None;
        self.stair = None;
        self.ornament = None;
    }

    /// Whether it still follows settings of its own.
    pub(crate) fn generated(&self) -> bool {
        self.design.is_some() || self.stair.is_some() || self.ornament.is_some()
    }

    /// The normal of every corner of every face, where a face meets others
    /// at a slight angle turned toward them: curves of an ornament shade
    /// as curves.
    fn smooth(&self) -> Vec<Vec<Vec3>> {
        // About 32 degrees: courses and arcs, not mouldings.
        const ALONG: f32 = 0.85;
        let normals: Vec<Vec3> = (0..self.faces.len()).map(|f| self.normal(f)).collect();
        let mut around = vec![Vec::new(); self.vertices.len()];
        for (f, face) in self.faces.iter().enumerate() {
            for &i in face {
                around[i as usize].push(f);
            }
        }
        self.faces
            .iter()
            .zip(&normals)
            .map(|(face, &n)| {
                face.iter()
                    .map(|&i| {
                        around[i as usize]
                            .iter()
                            .map(|&f| normals[f])
                            .filter(|m| m.dot(n) > ALONG)
                            .sum::<Vec3>()
                            .normalize_or(n)
                    })
                    .collect()
            })
            .collect()
    }
}

/// Generated with the mesh: the face each mesh triangle belongs to.
#[derive(Component, Default)]
pub(crate) struct MassMesh {
    pub faces: Vec<u32>,
    /// The first triangle of the second material, in ornaments that have one.
    pub second: Option<usize>,
    pub edges: Vec<(u32, u32)>,
}

impl MassMesh {
    pub fn face_of(&self, triangle: usize) -> Option<usize> {
        self.faces.get(triangle).map(|f| *f as usize)
    }
}

/// Mesh of `mass`, flat-shaded but for the curves of ornaments, with the
/// face of each triangle.
pub(crate) fn build(mass: &Mass) -> (Mesh, MassMesh) {
    let mut positions = Vec::new();
    let mut normals = Vec::new();
    let mut uvs = Vec::new();
    let mut indices = Vec::new();
    let mut faces = Vec::new();
    let smooth = mass.ornament.map(|_| mass.smooth());
    // A mesh saved by another build may have other faces: then no colours,
    // unless they can be told.
    let second = mass.ornament.and_then(|part| part.second_in(mass));
    let mut second_triangle = None;
    let mut colors: Vec<[f32; 4]> = Vec::new();
    for (f, face) in mass.faces.iter().enumerate() {
        let n = mass.normal(f);
        if face.len() < 3 || n == Vec3::ZERO {
            continue;
        }
        let (u, v) = mass.basis(f);
        let points: Vec<Vec3> = face.iter().map(|&i| mass.vertices[i as usize]).collect();
        let flat: Vec<Vec2> = points
            .iter()
            .map(|p| Vec2::new(p.dot(u), p.dot(v)))
            .collect();
        let base = positions.len() as u32;
        if let Some((from, colours)) = &second {
            colors.extend(points.iter().map(|_| colours[f]));
            if f == *from {
                second_triangle = Some(faces.len());
            }
        }
        for (k, p) in points.iter().enumerate() {
            positions.push(p.to_array());
            normals.push(smooth.as_ref().map_or(n, |s| s[f][k]).to_array());
            // Deterministic metric UVs (+U horizontal, +V up / up-slope).
            uvs.push(crate::uv::project(*p, n).to_array());
        }
        for [a, b, c] in crate::walls::geometry::triangulate(&flat) {
            indices.extend([base + a as u32, base + b as u32, base + c as u32]);
            faces.push(f as u32);
        }
    }
    let mut mesh = Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::default(),
    )
    .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, positions)
    .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, normals)
    .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, uvs)
    .with_inserted_indices(Indices::U32(indices));
    if !colors.is_empty() {
        mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, colors);
    }
    let parts = MassMesh {
        faces,
        second: second_triangle,
        edges: mass.edge_list(),
    };
    (mesh, parts)
}

pub(crate) fn rebuild(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    assets: Res<crate::walls::WallAssets>,
    changed: Query<(Entity, &Mass, Has<MeshMaterial3d<StandardMaterial>>), Changed<Mass>>,
) {
    for (entity, mass, has_material) in &changed {
        let (mesh, parts) = build(mass);
        let mut entity = commands.entity(entity);
        entity.remove::<bevy::camera::primitives::Aabb>();
        entity.insert((Mesh3d(meshes.add(mesh)), parts));
        // A display mode may have swapped the material; keep it.
        if !has_material {
            entity.insert(MeshMaterial3d(assets.material.clone()));
        }
    }
}
