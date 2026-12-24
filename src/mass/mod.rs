//! Mass modelling: solid blocks made of planar faces. Draw a block or a
//! prism on the active floor, then push/pull, inset and taper its faces.
//! The faces are the model; the mesh is generated from them.

use bevy::asset::RenderAssetUsages;
use bevy::camera::visibility::VisibilitySystems;
use bevy::mesh::{Indices, PrimitiveTopology};
use bevy::prelude::*;

mod bend;
pub(crate) mod design;
mod edges;
pub mod ops;
pub(crate) mod panels;
pub(crate) mod round;
pub(crate) mod shape;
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
    /// How it is drawn: rounded edges and smooth curves.
    pub(crate) finish: round::Finish,
    /// The object this is an editable copy of. That one waits, out of sight,
    /// for as long as the copy is there.
    pub(crate) copy_of: Option<crate::scene::ObjectId>,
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
    pub(crate) fn smooth(&self) -> Vec<Vec<Vec3>> {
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
                            .filter(|m| m.dot(n) > round::ALONG)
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
    /// How the faces are numbered.
    pub topology: u64,
}

impl MassMesh {
    pub fn face_of(&self, triangle: usize) -> Option<usize> {
        self.faces.get(triangle).map(|f| *f as usize)
    }
}

#[derive(Default)]
struct Sheet {
    positions: Vec<[f32; 3]>,
    normals: Vec<[f32; 3]>,
    uvs: Vec<[f32; 2]>,
    indices: Vec<u32>,
    faces: Vec<u32>,
}

impl Sheet {
    /// Adds a polygon that belongs to face `from`, whose texture faces
    /// `along`. Without `normals` it is flat; where it is warped each of its
    /// triangles is.
    fn face(&mut self, points: &[Vec3], normals: Option<&[Vec3]>, from: usize, along: Vec3) {
        let (n, triangles) = crate::solid::triangles(points);
        if n == Vec3::ZERO {
            return;
        }
        let along = if along == Vec3::ZERO { n } else { along };
        let warped =
            normals.is_none() && points.iter().any(|p| (*p - points[0]).dot(n).abs() > 1e-3);
        let mut corner = |p: Vec3, n: Vec3| {
            self.positions.push(p.to_array());
            self.normals.push(n.to_array());
            // Deterministic metric UVs (+U horizontal, +V up / up-slope).
            self.uvs.push(crate::uv::project(p, along).to_array());
            self.positions.len() as u32 - 1
        };
        if warped {
            for t in triangles {
                let [a, b, c] = t.map(|i| points[i]);
                let own = (b - a).cross(c - a).normalize_or(n);
                self.indices.extend([a, b, c].map(|p| corner(p, own)));
                self.faces.push(from as u32);
            }
            return;
        }
        let base: Vec<u32> = points
            .iter()
            .enumerate()
            .map(|(i, p)| corner(*p, normals.map_or(n, |s| s[i])))
            .collect();
        for t in triangles {
            self.indices.extend(t.map(|i| base[i]));
            self.faces.push(from as u32);
        }
    }
}

/// Mesh of `mass`, flat-shaded but for the curves of ornaments, with the
/// face of each triangle.
pub(crate) fn build(mass: &Mass) -> (Mesh, MassMesh) {
    let mut sheet = Sheet::default();
    // A mesh saved by another build may have other faces: then no colours,
    // unless they can be told.
    let second = mass.ornament.and_then(|part| part.second_in(mass));
    let mut second_triangle = None;
    let mut colors: Vec<[f32; 4]> = Vec::new();
    let finish = mass.finish;
    if finish.round > 0.0 && mass.ornament.is_none() {
        let segments = match finish.round {
            r if r < 0.02 => 2,
            r if r < 0.1 => 4,
            _ => 6,
        };
        let skin = mass.skin(finish.round, segments, finish.smooth, None);
        for patch in &skin.patches {
            let points: Vec<Vec3> = patch
                .ring
                .iter()
                .map(|(i, _)| skin.points[*i as usize])
                .collect();
            let normals: Vec<Vec3> = patch.ring.iter().map(|(_, n)| *n).collect();
            sheet.face(&points, Some(&normals), patch.from, mass.normal(patch.from));
        }
    } else {
        let smooth = (mass.ornament.is_some() || finish.smooth).then(|| mass.smooth());
        for (f, face) in mass.faces.iter().enumerate() {
            let n = mass.normal(f);
            if face.len() < 3 || n == Vec3::ZERO {
                continue;
            }
            let points: Vec<Vec3> = face.iter().map(|&i| mass.vertices[i as usize]).collect();
            if let Some((from, _)) = &second
                && f == *from
            {
                second_triangle = Some(sheet.faces.len());
            }
            sheet.face(&points, smooth.as_ref().map(|s| &s[f][..]), f, n);
            if let Some((_, colours)) = &second {
                colors.resize(sheet.positions.len(), colours[f]);
            }
        }
    }
    let Sheet {
        positions,
        normals,
        uvs,
        indices,
        faces,
    } = sheet;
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
        topology: crate::paint::topology(&mass.faces),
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
