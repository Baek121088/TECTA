//! Automatic deterministic metric UVs (Phase 21): 1 UV unit = 1 metre across
//! all generated architectural geometry (walls, opening reveals/sills/heads,
//! floors, ceilings, sloped roofs, domes, roof parts/trim, stairs, masses,
//! fixtures, and fence paths), with consistent orientation (+U along wall/eave,
//! +V up / up-slope) and uniform texel density across adjacent faces.
//!
//! Imported asset UVs are preserved untouched by default and only regenerated
//! when the user explicitly toggles [`AutoUv`] (undoable via [`History`]),
//! without mutating shared [`crate::library::Library`] prototype meshes.

use bevy::asset::RenderAssetUsages;
use bevy::camera::visibility::VisibilitySystems;
use bevy::mesh::{Indices, PrimitiveTopology, VertexAttributeValues};
use bevy::prelude::*;

use crate::scene::ObjectId;

pub struct UvPlugin;

impl Plugin for UvPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(
            PostUpdate,
            sync_auto_uvs
                .before(crate::materials::MaterialSyncPass)
                .before(VisibilitySystems::CalculateBounds),
        );
    }
}

/// Deterministic orthonormal metric UV basis `(u, v)` for a world-space face
/// normal `normal` (Y-up right-handed):
/// - Nearly horizontal faces (`|n.y| >= 0.999`): `u = +X`, `v = +Z`.
/// - Vertical & sloped faces: `u = normalize(Y × n)` (horizontal, running along
///   the wall or roof eave) and `v = normalize(n × u)` (in-plane, pointing up
///   or up the roof slope with `v.y > 0`).
///
/// Because `{u, v, n}` is orthonormal, every triangle lying in the plane of `n`
/// maps isometrically to UV space: 1 UV unit = 1 metre, with zero stretching.
pub fn basis_for_normal(normal: Vec3) -> (Vec3, Vec3) {
    let n = normal.normalize_or(Vec3::Y);
    if n.y.abs() >= 0.999 {
        (Vec3::X, Vec3::Z)
    } else {
        let u = Vec3::Y.cross(n).normalize_or(Vec3::X);
        let v = n.cross(u).normalize_or(Vec3::Y);
        (u, v)
    }
}

/// Projects world-space point `point` (metres) onto the deterministic metric UV
/// plane of `normal` (1 UV unit = 1 metre).
pub fn project(point: Vec3, normal: Vec3) -> Vec2 {
    let (u, v) = basis_for_normal(normal);
    Vec2::new(point.dot(u), point.dot(v))
}

/// Geometric face normal of quad `q`, oriented to agree with `fallback`.
pub fn quad_normal(q: [Vec3; 4], fallback: Vec3) -> Vec3 {
    let mut n = (q[2] - q[0]).cross(q[3] - q[1]);
    if n.length_squared() < 1e-12 {
        n = (q[1] - q[0]).cross(q[2] - q[0]);
    }
    let mut n = n.normalize_or(fallback.normalize_or(Vec3::Y));
    if fallback.length_squared() > 1e-12 && n.dot(fallback) < 0.0 {
        n = -n;
    }
    n
}

/// Recomputes deterministic per-face metric UVs (`1 UV unit = 1 metre`) on a
/// cloned copy of `source`, projecting each triangle in metre space using
/// `to_metres` (so scaled imported assets still receive true 1 UV = 1 m
/// density). Never mutates `source`.
pub fn regenerate_mesh_uvs(source: &Mesh, to_metres: Mat4) -> Option<Mesh> {
    let VertexAttributeValues::Float32x3(pos) = source.attribute(Mesh::ATTRIBUTE_POSITION)? else {
        return None;
    };
    let norms = match source.attribute(Mesh::ATTRIBUTE_NORMAL) {
        Some(VertexAttributeValues::Float32x3(n)) => Some(n.as_slice()),
        _ => None,
    };
    let had_tangents = source.attribute(Mesh::ATTRIBUTE_TANGENT).is_some();

    let indices: Vec<usize> = match source.indices() {
        Some(Indices::U32(idx)) => idx.iter().map(|&i| i as usize).collect(),
        Some(Indices::U16(idx)) => idx.iter().map(|&i| i as usize).collect(),
        None => (0..pos.len()).collect(),
    };

    let mut out_pos = Vec::with_capacity(indices.len());
    let mut out_norm = Vec::with_capacity(indices.len());
    let mut out_uv = Vec::with_capacity(indices.len());
    let mut out_idx = Vec::with_capacity(indices.len());

    let normal_mat = to_metres.inverse().transpose();

    for &[a, b, c] in indices.as_chunks::<3>().0 {
        if a >= pos.len() || b >= pos.len() || c >= pos.len() {
            continue;
        }
        let tri_idx = [a, b, c];
        let world_p = tri_idx.map(|i| to_metres.transform_point3(Vec3::from(pos[i])));
        let geo_n = (world_p[1] - world_p[0])
            .cross(world_p[2] - world_p[0])
            .normalize_or_zero();
        let fallback_n = norms
            .map(|ns| {
                let avg =
                    (Vec3::from(ns[a]) + Vec3::from(ns[b]) + Vec3::from(ns[c])).normalize_or_zero();
                normal_mat.transform_vector3(avg).normalize_or(Vec3::Y)
            })
            .unwrap_or(Vec3::Y);
        let face_n = if geo_n.length_squared() > 1e-12 {
            geo_n
        } else {
            fallback_n
        };
        let (u_axis, v_axis) = basis_for_normal(face_n);
        let base = out_pos.len() as u32;
        for (slot, &i) in tri_idx.iter().enumerate() {
            out_pos.push(pos[i]);
            let n = norms.map_or_else(
                || {
                    let local_n = (Vec3::from(pos[b]) - Vec3::from(pos[a]))
                        .cross(Vec3::from(pos[c]) - Vec3::from(pos[a]))
                        .normalize_or(Vec3::Y);
                    local_n.to_array()
                },
                |ns| ns[i],
            );
            out_norm.push(n);
            let wp = world_p[slot];
            out_uv.push([wp.dot(u_axis), wp.dot(v_axis)]);
        }
        out_idx.extend_from_slice(&[base, base + 1, base + 2]);
    }

    if out_idx.is_empty() {
        return None;
    }

    let mut mesh = Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::default(),
    )
    .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, out_pos)
    .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, out_norm)
    .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, out_uv)
    .with_inserted_indices(Indices::U32(out_idx));
    if had_tangents {
        let _ = mesh.generate_tangents();
    }
    Some(mesh)
}

/// Explicit opt-in flag on an imported (or generic) scene object requesting
/// deterministic metric UV regeneration. Defaults to off (`false`) so imported
/// UVs are always preserved unless the user explicitly asks to regenerate them.
#[derive(Component, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AutoUv(pub bool);

/// Saves an entity's original imported mesh handle before [`AutoUv`] swaps in
/// a regenerated copy, so undo or toggling off restores the exact original UVs
/// without touching the shared [`crate::library::Library`] prototype.
#[derive(Component)]
pub(crate) struct OriginalUvMesh(pub(crate) Handle<Mesh>);

type AutoUvRoot<'a> = (
    Entity,
    Option<&'a AutoUv>,
    &'a Transform,
    Option<&'a Mesh3d>,
    Option<&'a OriginalUvMesh>,
    Option<&'a Children>,
);

type AutoUvChild<'a> = (
    Entity,
    &'a Transform,
    Option<&'a Mesh3d>,
    Option<&'a OriginalUvMesh>,
    Option<&'a Children>,
);

/// Applies or restores explicit [`AutoUv`] regeneration on scene objects and
/// their mesh descendants.
pub(crate) fn sync_auto_uvs(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut removed: RemovedComponents<AutoUv>,
    roots: Query<AutoUvRoot, With<ObjectId>>,
    children_q: Query<AutoUvChild>,
) {
    let removed_list: Vec<Entity> = removed.read().collect();

    for (root, auto_uv, root_xform, root_mesh, root_orig, root_children) in &roots {
        let active = auto_uv.is_some_and(|a| a.0);
        let was_removed = removed_list.contains(&root);
        if !active && !was_removed && root_orig.is_none() && auto_uv.is_none() {
            continue;
        }

        // Only scale/rotation of the root matters for metric UV density (strip
        // root translation so moving an object doesn't shift its local UVs).
        let root_scale_rot = Transform {
            translation: Vec3::ZERO,
            rotation: root_xform.rotation,
            scale: root_xform.scale,
        }
        .to_matrix();

        // Handle root mesh if present.
        if active {
            if root_orig.is_none()
                && let Some(mesh_3d) = root_mesh
                && let Some(src) = meshes.get(&mesh_3d.0)
                && let Some(regen) = regenerate_mesh_uvs(src, root_scale_rot)
            {
                let original = mesh_3d.0.clone();
                let new_handle = meshes.add(regen);
                commands
                    .entity(root)
                    .insert((OriginalUvMesh(original), Mesh3d(new_handle)));
            }
        } else if let Some(orig) = root_orig {
            commands
                .entity(root)
                .insert(Mesh3d(orig.0.clone()))
                .remove::<OriginalUvMesh>();
        }

        // Traverse descendant mesh nodes (e.g. imported glTF/OBJ hierarchy).
        let mut stack: Vec<(Entity, Mat4)> = root_children
            .into_iter()
            .flatten()
            .map(|&e| (e, root_scale_rot))
            .collect();
        while let Some((child, parent_mat)) = stack.pop() {
            let Ok((ce, cxform, cmesh, corig, cchildren)) = children_q.get(child) else {
                continue;
            };
            let local_to_metres = parent_mat * cxform.to_matrix();
            if let Some(sub) = cchildren {
                for s in sub.iter() {
                    stack.push((s, local_to_metres));
                }
            }
            if active {
                if corig.is_none()
                    && let Some(mesh_3d) = cmesh
                    && let Some(src) = meshes.get(&mesh_3d.0)
                    && let Some(regen) = regenerate_mesh_uvs(src, local_to_metres)
                {
                    let original = mesh_3d.0.clone();
                    let new_handle = meshes.add(regen);
                    commands
                        .entity(ce)
                        .insert((OriginalUvMesh(original), Mesh3d(new_handle)));
                }
            } else if let Some(orig) = corig {
                commands
                    .entity(ce)
                    .insert(Mesh3d(orig.0.clone()))
                    .remove::<OriginalUvMesh>();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history::{Change, History, HistoryPlugin, HistoryRequest, Transaction};
    use crate::library::Instance;
    use crate::scene::ObjectIds;
    use crate::surfaces::{Profile, Shape};
    use crate::walls::Wall;
    use crate::walls::geometry::{Layout, MeshData};
    use crate::walls::openings::{Head, Opening, WallOpenings};

    fn triangle_density_ratios(data: &MeshData) -> Vec<(Vec3, f32)> {
        let mut out = Vec::new();
        for &[i0, i1, i2] in data.indices.as_chunks::<3>().0 {
            let p0 = Vec3::from(data.positions[i0 as usize]);
            let p1 = Vec3::from(data.positions[i1 as usize]);
            let p2 = Vec3::from(data.positions[i2 as usize]);
            let world_area = (p1 - p0).cross(p2 - p0).length() * 0.5;
            if world_area < 1e-6 {
                continue;
            }
            let u0 = Vec2::from(data.uvs[i0 as usize]);
            let u1 = Vec2::from(data.uvs[i1 as usize]);
            let u2 = Vec2::from(data.uvs[i2 as usize]);
            let uv_area = (u1 - u0).perp_dot(u2 - u0).abs() * 0.5;
            let n = (p1 - p0).cross(p2 - p0).normalize_or_zero();
            out.push((n, uv_area / world_area));
        }
        out
    }

    #[test]
    fn texel_density_equal_across_wall_face_reveal_and_sill() {
        // Wall angled at 30° with a window opening (vertical jamb reveals +
        // horizontal sill and flat head) to stress non-axis-aligned UVs.
        let mut openings = WallOpenings::default();
        openings.0[0] = Opening {
            enabled: true,
            at: 2.5,
            width: 1.2,
            sill: 0.9,
            height: 1.3,
            head: Head::Flat,
            count: 1,
            ..default()
        };
        let angle = 30f32.to_radians();
        let wall = Wall {
            start: Vec2::ZERO,
            end: Vec2::new(5.0 * angle.cos(), 5.0 * angle.sin()),
            height: 3.0,
            thickness: 0.25,
            openings,
            ..default()
        };
        let layout = Layout::new(&[(ObjectId(1), wall)]);
        let mesh = layout.mesh(0);
        let ratios = triangle_density_ratios(&mesh);
        assert!(!ratios.is_empty());

        let mut saw_wall_side = false;
        let mut saw_reveal_jamb = false;
        let mut saw_horizontal = false;
        let wall_dir = (wall.end - wall.start).normalize();
        for (n, ratio) in &ratios {
            assert!(
                (*ratio - 1.0).abs() < 1e-3,
                "texel density mismatch on face with normal {n:?}: ratio={ratio}"
            );
            if n.y.abs() > 0.9 {
                saw_horizontal = true;
            } else {
                let n2 = Vec2::new(n.x, n.z).normalize_or_zero();
                if n2.dot(wall_dir).abs() > 0.9 {
                    saw_reveal_jamb = true;
                } else {
                    saw_wall_side = true;
                }
            }
        }
        assert!(saw_wall_side, "expected wall side triangles");
        assert!(saw_reveal_jamb, "expected opening reveal jamb triangles");
        assert!(
            saw_horizontal,
            "expected horizontal sill/head/cap triangles"
        );

        // Verify vertical edges on walls & reveals have +V pointing up (+Y).
        for &[i0, i1, i2] in mesh.indices.as_chunks::<3>().0 {
            for (a, b) in [(i0, i1), (i1, i2), (i2, i0)] {
                let pa = Vec3::from(mesh.positions[a as usize]);
                let pb = Vec3::from(mesh.positions[b as usize]);
                let dp = pb - pa;
                if dp.y > 0.2 && Vec2::new(dp.x, dp.z).length() < 1e-4 {
                    let ua = Vec2::from(mesh.uvs[a as usize]);
                    let ub = Vec2::from(mesh.uvs[b as usize]);
                    let duv = ub - ua;
                    assert!(
                        (duv.y - dp.y).abs() < 1e-3 && duv.x.abs() < 1e-3,
                        "vertical edge should map to +V in metres: dp={dp:?}, duv={duv:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn sloped_roof_has_no_stretch_and_eave_slope_orientation() {
        let profile = Profile {
            shape: Shape::Gable,
            pitch: 45.0,
            ..default()
        };
        let rect = [
            Vec2::new(0.0, 0.0),
            Vec2::new(6.0, 0.0),
            Vec2::new(6.0, 4.0),
            Vec2::new(0.0, 4.0),
        ];
        let mesh = profile
            .build_with(&rect, 3.0, 0.2, true, None)
            .expect("gable roof should build");

        let mut sloped_tris = 0;
        for &[i0, i1, i2] in mesh.indices.as_chunks::<3>().0 {
            let p = [i0, i1, i2].map(|i| Vec3::from(mesh.positions[i as usize]));
            let u = [i0, i1, i2].map(|i| Vec2::from(mesh.uvs[i as usize]));
            let n = (p[1] - p[0]).cross(p[2] - p[0]).normalize_or_zero();
            let world_area = (p[1] - p[0]).cross(p[2] - p[0]).length() * 0.5;
            if world_area < 1e-5 {
                continue;
            }
            // Every edge's UV length equals its world length in metres (zero stretch).
            for (a, b) in [(0, 1), (1, 2), (2, 0)] {
                let wlen = p[a].distance(p[b]);
                let ulen = u[a].distance(u[b]);
                assert!(
                    (ulen - wlen).abs() < 1e-3,
                    "stretched edge on normal {n:?}: world={wlen}, uv={ulen}"
                );
            }
            if n.y > 0.2 && n.y < 0.95 {
                sloped_tris += 1;
                // Check orientation: U along eave (horizontal), V up the slope (+Y).
                for (a, b) in [(0, 1), (1, 2), (2, 0)] {
                    let dp = p[b] - p[a];
                    let du = u[b] - u[a];
                    if dp.length() < 0.1 {
                        continue;
                    }
                    if dp.y.abs() < 1e-4 {
                        // Horizontal eave/ridge edge runs purely along U.
                        assert!(
                            du.y.abs() < 1e-3 && (du.x.abs() - dp.length()).abs() < 1e-3,
                            "eave edge should align with U: dp={dp:?}, du={du:?}"
                        );
                    } else if du.x.abs() < 1e-3 {
                        // Pure slope edge runs +V upward.
                        assert!(
                            du.y.signum() == dp.y.signum()
                                && (du.y.abs() - dp.length()).abs() < 1e-3,
                            "slope edge should run +V up slope: dp={dp:?}, du={du:?}"
                        );
                    }
                }
            }
        }
        assert!(sloped_tris > 0, "expected sloped roof triangles");
    }

    #[test]
    fn metric_uvs_are_deterministic_across_rebuilds() {
        let mut openings = WallOpenings::default();
        openings.0[0] = Opening {
            enabled: true,
            at: 2.0,
            width: 1.0,
            sill: 0.8,
            height: 1.2,
            head: Head::Round,
            count: 1,
            ..default()
        };
        let wall = Wall {
            start: Vec2::new(0.0, 0.0),
            end: Vec2::new(4.0, 2.0),
            openings,
            ..default()
        };
        let m1 = Layout::new(&[(ObjectId(1), wall)]).mesh(0);
        let m2 = Layout::new(&[(ObjectId(1), wall)]).mesh(0);
        assert_eq!(m1.uvs, m2.uvs);

        let profile = Profile {
            shape: Shape::Hip,
            pitch: 35.0,
            ..default()
        };
        let poly = [
            Vec2::new(0.0, 0.0),
            Vec2::new(5.0, 0.0),
            Vec2::new(5.0, 4.0),
            Vec2::new(0.0, 4.0),
        ];
        let r1 = profile.build_with(&poly, 3.0, 0.2, true, None).unwrap();
        let r2 = profile.build_with(&poly, 3.0, 0.2, true, None).unwrap();
        assert_eq!(r1.uvs, r2.uvs);
    }

    #[test]
    fn imported_uvs_preserved_by_default_and_explicit_regeneration_is_undoable() {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .init_resource::<Assets<Mesh>>()
            .init_resource::<Assets<StandardMaterial>>()
            .init_resource::<ObjectIds>()
            .init_resource::<crate::selection::SelectionCounter>()
            .init_resource::<crate::gizmo::GizmoInteraction>()
            .init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<ButtonInput<MouseButton>>()
            .init_resource::<bevy_egui::input::EguiWantsInput>()
            .add_plugins(HistoryPlugin)
            .add_systems(PostUpdate, sync_auto_uvs);
        app.update();

        // Build an imported-style mesh (100×200 cm quad scaled by 0.01 on the
        // Instance root = 1m × 2m in world space) with distinct custom UVs.
        let sentinel_uvs = vec![[0.11, 0.22], [0.33, 0.44], [0.55, 0.66], [0.77, 0.88]];
        let imported_mesh = Mesh::new(
            PrimitiveTopology::TriangleList,
            RenderAssetUsages::default(),
        )
        .with_inserted_attribute(
            Mesh::ATTRIBUTE_POSITION,
            vec![
                [0.0, 0.0, 0.0],
                [100.0, 0.0, 0.0],
                [100.0, 200.0, 0.0],
                [0.0, 200.0, 0.0],
            ],
        )
        .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, vec![[0.0, 0.0, 1.0]; 4])
        .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, sentinel_uvs.clone())
        .with_inserted_indices(Indices::U32(vec![0, 1, 2, 0, 2, 3]));
        let shared_handle = app
            .world_mut()
            .resource_mut::<Assets<Mesh>>()
            .add(imported_mesh);

        let root_id = app.world_mut().resource_mut::<ObjectIds>().next();
        let child_id = app.world_mut().resource_mut::<ObjectIds>().next();
        let root_ent = app
            .world_mut()
            .spawn((
                root_id,
                Instance { level: 0 },
                Transform::from_scale(Vec3::splat(0.01)),
                Visibility::Inherited,
            ))
            .id();
        let child_ent = app
            .world_mut()
            .spawn((
                child_id,
                ChildOf(root_ent),
                Transform::IDENTITY,
                Visibility::Inherited,
                Mesh3d(shared_handle.clone()),
            ))
            .id();

        // 1. Default: imported UVs and shared mesh handle are preserved untouched.
        app.update();
        assert_eq!(
            app.world().get::<Mesh3d>(child_ent).unwrap().0.id(),
            shared_handle.id()
        );
        let current_uvs = match app
            .world()
            .resource::<Assets<Mesh>>()
            .get(&shared_handle)
            .unwrap()
            .attribute(Mesh::ATTRIBUTE_UV_0)
            .unwrap()
        {
            VertexAttributeValues::Float32x2(v) => v.clone(),
            _ => panic!("expected Float32x2 UVs"),
        };
        assert_eq!(current_uvs, sentinel_uvs);

        // 2. Explicit regeneration (undoable via Change::AutoUv).
        app.world_mut().entity_mut(root_ent).insert(AutoUv(true));
        app.world_mut()
            .resource_mut::<History>()
            .record(Transaction::new(
                "Lay the pattern out anew",
                vec![Change::AutoUv {
                    id: root_id,
                    before: AutoUv(false),
                    after: AutoUv(true),
                }],
            ));
        app.update();

        let regen_handle = app.world().get::<Mesh3d>(child_ent).unwrap().0.clone();
        assert_ne!(
            regen_handle.id(),
            shared_handle.id(),
            "regeneration must clone mesh so shared library prototype UVs stay intact"
        );
        // Shared prototype still has exact sentinel UVs!
        let proto_uvs = match app
            .world()
            .resource::<Assets<Mesh>>()
            .get(&shared_handle)
            .unwrap()
            .attribute(Mesh::ATTRIBUTE_UV_0)
            .unwrap()
        {
            VertexAttributeValues::Float32x2(v) => v.clone(),
            _ => panic!("expected Float32x2"),
        };
        assert_eq!(proto_uvs, sentinel_uvs);

        // Regenerated mesh UVs span 1.0 m × 2.0 m (respecting root scale 0.01).
        let regen_uvs = match app
            .world()
            .resource::<Assets<Mesh>>()
            .get(&regen_handle)
            .unwrap()
            .attribute(Mesh::ATTRIBUTE_UV_0)
            .unwrap()
        {
            VertexAttributeValues::Float32x2(v) => v.clone(),
            _ => panic!("expected Float32x2"),
        };
        let min_u = regen_uvs.iter().map(|v| v[0]).fold(f32::INFINITY, f32::min);
        let max_u = regen_uvs
            .iter()
            .map(|v| v[0])
            .fold(f32::NEG_INFINITY, f32::max);
        let min_v = regen_uvs.iter().map(|v| v[1]).fold(f32::INFINITY, f32::min);
        let max_v = regen_uvs
            .iter()
            .map(|v| v[1])
            .fold(f32::NEG_INFINITY, f32::max);
        assert!(
            ((max_u - min_u) - 1.0).abs() < 1e-4,
            "expected 1.0 m U span"
        );
        assert!(
            ((max_v - min_v) - 2.0).abs() < 1e-4,
            "expected 2.0 m V span"
        );

        // 3. Undo restores original imported mesh handle and UVs.
        app.world_mut().write_message(HistoryRequest::Undo);
        app.update();
        assert_eq!(
            app.world().get::<Mesh3d>(child_ent).unwrap().0.id(),
            shared_handle.id()
        );

        // 4. Redo re-applies metric UV regeneration.
        app.world_mut().write_message(HistoryRequest::Redo);
        app.update();
        assert_ne!(
            app.world().get::<Mesh3d>(child_ent).unwrap().0.id(),
            shared_handle.id()
        );
    }
}
