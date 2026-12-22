//! Export-only optimization. Mounted as a child of `export` so it can see
//! the export scene; it works on that copy and never touches editor data.

use std::collections::HashMap;
use std::fmt::Write as _;

use bevy::prelude::*;

use super::{ExportScene, Item, MeshArrays, Owner};
use crate::validation::OptimizeSettings;
use crate::validation::mesh::{self, RawMesh};

/// What the optimizer changed, for the export status line.
#[derive(Default, Debug, PartialEq, Eq)]
pub struct Report {
    pub welded: usize,
    pub dropped_triangles: usize,
    pub dropped_items: usize,
    pub merged_from: usize,
    pub merged_into: usize,
}

impl Report {
    pub fn summary(&self) -> String {
        let mut parts = Vec::new();
        if self.welded > 0 {
            parts.push(format!("{} vertices welded", self.welded));
        }
        if self.dropped_triangles > 0 {
            parts.push(format!(
                "{} degenerate triangles dropped",
                self.dropped_triangles
            ));
        }
        if self.dropped_items > 0 {
            parts.push(format!("{} empty parts dropped", self.dropped_items));
        }
        if self.merged_into > 0 {
            parts.push(format!(
                "{} meshes merged into {}",
                self.merged_from, self.merged_into
            ));
        }
        if parts.is_empty() {
            return String::new();
        }
        let mut text = String::from(" - optimized: ");
        let _ = write!(text, "{}", parts.join(", "));
        text
    }
}

fn to_raw(m: MeshArrays) -> RawMesh {
    RawMesh {
        positions: m.positions,
        normals: m.normals,
        uvs: m.uvs,
        tangents: m.tangents,
        colors: m.colors,
        indices: m.indices,
    }
}

fn to_arrays(m: RawMesh) -> MeshArrays {
    MeshArrays {
        positions: m.positions,
        normals: m.normals,
        uvs: m.uvs,
        tangents: m.tangents,
        colors: m.colors,
        indices: m.indices,
    }
}

/// Applies the enabled optimizations to the export scene.
pub fn apply(scene: &mut ExportScene, settings: &OptimizeSettings) -> Report {
    let mut report = Report::default();
    if !settings.any() {
        return report;
    }
    // Per-mesh clean-up. Shared meshes are cleaned once for all instances.
    let mut empty = vec![false; scene.meshes.len()];
    if settings.weld || settings.drop_degenerate {
        for (i, slot) in scene.meshes.iter_mut().enumerate() {
            let mut raw = to_raw(std::mem::replace(
                slot,
                MeshArrays {
                    positions: Vec::new(),
                    normals: None,
                    uvs: None,
                    tangents: None,
                    colors: None,
                    indices: Vec::new(),
                },
            ));
            if settings.drop_degenerate {
                report.dropped_triangles += mesh::drop_degenerate(&mut raw);
            }
            if settings.weld {
                report.welded += mesh::weld(&mut raw);
            }
            empty[i] = raw.indices.is_empty();
            *slot = to_arrays(raw);
        }
        let before = scene.items.len();
        scene.items.retain(|item| !empty[item.mesh]);
        report.dropped_items = before - scene.items.len();
    }
    if settings.merge_by_material {
        merge_by_material(scene, &mut report);
    }
    report
}

/// Bakes meshes that share a material (and vertex layout) into one world
/// space mesh. Meshes several items instance stay separate, so instancing
/// survives.
fn merge_by_material(scene: &mut ExportScene, report: &mut Report) {
    let mut users = vec![0usize; scene.meshes.len()];
    for item in &scene.items {
        users[item.mesh] += 1;
    }
    type Key = (usize, [bool; 4]);
    let mut groups: HashMap<Key, Vec<usize>> = HashMap::new();
    for (i, item) in scene.items.iter().enumerate() {
        if users[item.mesh] != 1 {
            continue;
        }
        let m = &scene.meshes[item.mesh];
        let layout = [
            m.normals.is_some(),
            m.uvs.is_some(),
            m.tangents.is_some(),
            m.colors.is_some(),
        ];
        groups.entry((item.material, layout)).or_default().push(i);
    }
    let mut groups: Vec<(Key, Vec<usize>)> = groups
        .into_iter()
        .filter(|(_, members)| members.len() > 1)
        .collect();
    if groups.is_empty() {
        return;
    }
    groups.sort_by_key(|(_, members)| members[0]);
    let mut remove = vec![false; scene.items.len()];
    let mut added: Vec<(usize, Item)> = Vec::new();
    for (n, ((material, _), members)) in groups.iter().enumerate() {
        let mut merged: Option<RawMesh> = None;
        for &i in members {
            let item = &scene.items[i];
            let mut raw = to_raw(clone_arrays(&scene.meshes[item.mesh]));
            mesh::transform(&mut raw, &item.transform);
            match &mut merged {
                Some(all) => mesh::append(all, &raw),
                None => merged = Some(raw),
            }
            remove[i] = true;
        }
        let Some(merged) = merged else { continue };
        if merged.positions.len() >= u32::MAX as usize {
            for &i in members {
                remove[i] = false;
            }
            continue;
        }
        scene.meshes.push(to_arrays(merged));
        scene.owners.push(Owner {
            name: format!("Merged {}", n + 1),
            transform: Transform::IDENTITY,
        });
        report.merged_from += members.len();
        report.merged_into += 1;
        added.push((
            members[0],
            Item {
                name: format!("Merged {}", n + 1),
                transform: Transform::IDENTITY,
                mesh: scene.meshes.len() - 1,
                material: *material,
                owner: scene.owners.len() - 1,
                own: false,
            },
        ));
    }
    // The merged item takes the place of its first member.
    let mut items = Vec::with_capacity(scene.items.len());
    for (i, item) in std::mem::take(&mut scene.items).into_iter().enumerate() {
        if let Some(pos) = added.iter().position(|(first, _)| *first == i) {
            items.push(added.swap_remove(pos).1);
        } else if !remove[i] {
            items.push(item);
        }
    }
    scene.items = items;
}

fn clone_arrays(m: &MeshArrays) -> MeshArrays {
    MeshArrays {
        positions: m.positions.clone(),
        normals: m.normals.clone(),
        uvs: m.uvs.clone(),
        tangents: m.tangents.clone(),
        colors: m.colors.clone(),
        indices: m.indices.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn quad(offset: f32) -> MeshArrays {
        MeshArrays {
            positions: vec![
                [offset, 0., 0.],
                [offset + 1., 0., 0.],
                [offset + 1., 1., 0.],
                [offset, 0., 0.],
                [offset + 1., 1., 0.],
                [offset, 1., 0.],
            ],
            normals: Some(vec![[0., 0., 1.]; 6]),
            uvs: None,
            tangents: None,
            colors: None,
            indices: vec![0, 1, 2, 3, 4, 5],
        }
    }

    fn scene(items: &[(usize, usize, Vec3)], meshes: Vec<MeshArrays>) -> ExportScene {
        let mut s = ExportScene {
            meshes,
            ..default()
        };
        for (n, &(mesh, material, at)) in items.iter().enumerate() {
            s.owners.push(Owner {
                name: format!("o{n}"),
                transform: Transform::IDENTITY,
            });
            s.items.push(Item {
                name: format!("i{n}"),
                transform: Transform::from_translation(at),
                mesh,
                material,
                owner: n,
                own: true,
            });
        }
        s
    }

    fn all() -> OptimizeSettings {
        OptimizeSettings {
            weld: true,
            drop_degenerate: true,
            merge_by_material: true,
        }
    }

    #[test]
    fn disabled_settings_change_nothing() {
        let mut s = scene(&[(0, 0, Vec3::ZERO)], vec![quad(0.)]);
        let r = apply(&mut s, &OptimizeSettings::default());
        assert_eq!(r, Report::default());
        assert_eq!(s.meshes[0].positions.len(), 6);
    }

    #[test]
    fn weld_reduces_vertices_not_triangles() {
        let mut s = scene(&[(0, 0, Vec3::ZERO)], vec![quad(0.)]);
        let settings = OptimizeSettings {
            weld: true,
            ..default()
        };
        let r = apply(&mut s, &settings);
        assert_eq!(r.welded, 2);
        assert_eq!(s.meshes[0].positions.len(), 4);
        assert_eq!(s.meshes[0].indices.len(), 6);
    }

    #[test]
    fn merges_shared_material_with_baked_transforms() {
        let mut s = scene(
            &[
                (0, 0, Vec3::ZERO),
                (1, 0, Vec3::new(10., 0., 0.)),
                (2, 1, Vec3::ZERO),
            ],
            vec![quad(0.), quad(0.), quad(0.)],
        );
        let r = apply(&mut s, &all());
        assert_eq!((r.merged_from, r.merged_into), (2, 1));
        assert_eq!(s.items.len(), 2);
        let merged = &s.items[0];
        assert_eq!(merged.transform, Transform::IDENTITY);
        let m = &s.meshes[merged.mesh];
        assert_eq!(m.indices.len(), 12);
        let max_x = m.positions.iter().map(|p| p[0]).fold(f32::MIN, f32::max);
        assert_eq!(max_x, 11.0);
        assert_eq!(s.items[1].material, 1);
    }

    #[test]
    fn instanced_meshes_are_not_merged() {
        let mut s = scene(&[(0, 0, Vec3::ZERO), (0, 0, Vec3::X * 5.0)], vec![quad(0.)]);
        let r = apply(&mut s, &all());
        assert_eq!(r.merged_into, 0);
        assert_eq!(s.items.len(), 2);
        assert_eq!(s.items[0].mesh, s.items[1].mesh);
    }

    #[test]
    fn items_left_without_triangles_are_dropped() {
        let degenerate = MeshArrays {
            positions: vec![[0.; 3]; 3],
            normals: None,
            uvs: None,
            tangents: None,
            colors: None,
            indices: vec![0, 1, 2],
        };
        let mut s = scene(
            &[(0, 0, Vec3::ZERO), (1, 0, Vec3::ZERO)],
            vec![quad(0.), degenerate],
        );
        let settings = OptimizeSettings {
            drop_degenerate: true,
            ..default()
        };
        let r = apply(&mut s, &settings);
        assert_eq!(r.dropped_items, 1);
        assert_eq!(s.items.len(), 1);
    }
}
