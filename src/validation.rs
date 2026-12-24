//! Geometry validation and export-only optimization.
//!
//! - The validator checks every scene mesh (degenerate triangles, NaN data,
//!   normals, UVs, winding, non-manifold edges, duplicate vertices) and every
//!   material and texture reference, and lists the issues in the Output
//!   panel; clicking an issue selects the offending object. It only reads.
//! - [`OptimizeSettings`] drive the export-only clean-up in
//!   `export_optimize`: it runs on the export copy of the scene, so editor
//!   data and generated meshes are never changed.

use std::collections::HashMap;

use bevy::prelude::*;

use crate::export::Export;
use crate::scene::ObjectId;
use crate::selection::SelectRequest;

pub(crate) mod mesh;

use mesh::{Finding, RawMesh, Severity};

pub struct ValidationPlugin;

impl Plugin for ValidationPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Update, (run_validation, apply_select).chain());
    }
}

/// Export-only optimizations, chosen in the Output panel. All off by default.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct OptimizeSettings {
    /// Merge vertices identical in every attribute.
    pub weld: bool,
    /// Remove zero-area triangles and the vertices only they used.
    pub drop_degenerate: bool,
    /// Bake meshes sharing a material into one. Instanced meshes stay apart.
    pub merge_by_material: bool,
}

impl OptimizeSettings {
    pub fn any(self) -> bool {
        self.weld || self.drop_degenerate || self.merge_by_material
    }
}

/// One problem found on a scene object.
#[derive(Clone, Debug)]
pub struct Issue {
    /// The scene object to select.
    pub object: Entity,
    pub object_name: String,
    /// The generated part the problem is on, when not the object itself.
    pub part: Option<String>,
    pub severity: Severity,
    pub message: String,
}

/// Panel state: the last result and pending requests from the UI. Lives in
/// the `Export` resource so the Output panel needs no extra system param.
#[derive(Default)]
pub struct ValidationPanel {
    pub requested: bool,
    pub select: Option<Entity>,
    pub issues: Vec<Issue>,
    pub status: Option<String>,
}

type Meshes<'a> = (
    Entity,
    &'a Mesh3d,
    Option<&'a MeshMaterial3d<StandardMaterial>>,
    Option<&'a Name>,
);

pub(crate) fn run_validation(
    mut export: ResMut<Export>,
    meshes: Res<Assets<Mesh>>,
    materials: Res<Assets<StandardMaterial>>,
    images: Res<Assets<Image>>,
    items: Query<Meshes>,
    parents: Query<&ChildOf>,
    objects: Query<(&ObjectId, Option<&Name>)>,
) {
    let panel = &mut export.validation;
    if !std::mem::take(&mut panel.requested) {
        return;
    }
    let owner = |entity: Entity| {
        let mut current = Some(entity);
        while let Some(e) = current {
            if objects.contains(e) {
                return Some(e);
            }
            current = parents.get(e).ok().map(ChildOf::parent);
        }
        None
    };
    let mut mesh_cache: HashMap<AssetId<Mesh>, Vec<Finding>> = HashMap::new();
    let mut issues = Vec::new();
    let mut mesh_count = 0;
    let mut checked_objects = std::collections::HashSet::new();
    for (entity, mesh, material, name) in &items {
        let Some(object) = owner(entity) else {
            continue;
        };
        let Ok((id, object_name)) = objects.get(object) else {
            continue;
        };
        checked_objects.insert(object);
        mesh_count += 1;
        let object_name = object_name.map_or_else(|| format!("Object {}", id.0), |n| n.to_string());
        let part = (entity != object).then(|| name.map_or("Part".into(), |n| n.to_string()));
        let mut push = |severity: Severity, message: String| {
            issues.push(Issue {
                object,
                object_name: object_name.clone(),
                part: part.clone(),
                severity,
                message,
            });
        };

        let findings =
            mesh_cache
                .entry(mesh.0.id())
                .or_insert_with(|| match meshes.get(mesh.0.id()) {
                    None => vec![Finding {
                        code: mesh::Code::Empty,
                        severity: Severity::Error,
                        count: 1,
                    }],
                    Some(m) => match RawMesh::read(m) {
                        Ok((raw, mut found)) => {
                            found.extend(mesh::check(&raw));
                            found
                        }
                        Err(found) => found,
                    },
                });
        for f in findings.iter() {
            push(f.severity, f.message());
        }

        match material {
            None => push(
                Severity::Warning,
                "No material assigned; exports with the default gray".into(),
            ),
            Some(handle) => match materials.get(&handle.0) {
                None => push(
                    Severity::Error,
                    "Material asset is missing or not loaded".into(),
                ),
                Some(m) => {
                    for (slot, texture) in [
                        ("base colour", &m.base_color_texture),
                        ("normal", &m.normal_map_texture),
                        ("metallic-roughness", &m.metallic_roughness_texture),
                        ("occlusion", &m.occlusion_texture),
                        ("emissive", &m.emissive_texture),
                    ] {
                        if let Some(t) = texture
                            && images.get(t).is_none()
                        {
                            push(
                                Severity::Error,
                                format!("The {slot} texture is missing or not loaded"),
                            );
                        }
                    }
                    let c = m.base_color.to_linear();
                    if ![
                        c.red,
                        c.green,
                        c.blue,
                        c.alpha,
                        m.metallic,
                        m.perceptual_roughness,
                    ]
                    .iter()
                    .all(|v| v.is_finite())
                    {
                        push(
                            Severity::Error,
                            "The material has values that are not real numbers".into(),
                        );
                    }
                }
            },
        }
    }
    issues.sort_by(|a, b| {
        b.severity
            .cmp(&a.severity)
            .then_with(|| a.object_name.cmp(&b.object_name))
    });
    let count = |s: Severity| issues.iter().filter(|i| i.severity == s).count();
    panel.status = Some(format!(
        "Checked {} objects, {mesh_count} shapes: {} errors, {} warnings, {} notes",
        checked_objects.len(),
        count(Severity::Error),
        count(Severity::Warning),
        count(Severity::Info),
    ));
    panel.issues = issues;
}

fn apply_select(mut export: ResMut<Export>, mut requests: MessageWriter<SelectRequest>) {
    if let Some(target) = export.validation.select.take() {
        requests.write(SelectRequest {
            target: Some(target),
            toggle: false,
        });
    }
}
