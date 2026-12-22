//! USD export as text (`.usda`), written by hand (no extra crates).
//!
//! Stage: metres (`metersPerUnit = 1`), Y up, default prim `/TECTA`. Each
//! scene object is an `Xform` with its world transform; its own mesh and
//! its parts are `Mesh` children with local transforms. Materials are
//! `UsdPreviewSurface` networks in `/TECTA/Looks`, shared by binding, with
//! `UsdUVTexture` maps (base colour, normal, metallic and roughness read
//! from the packed glTF-style map's blue and green channels, occlusion,
//! emissive) through one `st` primvar reader and a `UsdTransform2d` for
//! tiled or rotated UVs. Texture PNGs are written next to the stage.
//! Cameras are `Camera` prims (millimetre apertures, 24 mm vertical
//! sensor); lights are `DistantLight` and `SphereLight` (spots with
//! `ShapingAPI`), with glTF-style intensities.

use std::collections::HashMap;
use std::fmt::Write as _;

use bevy::math::Affine2;
use bevy::prelude::*;

use super::{CameraKind, ExportScene, LightKind, MaterialFactors, MaterialTextures, MeshArrays};

/// A USD identifier: `[A-Za-z_][A-Za-z0-9_]*`.
fn identifier(text: &str, fallback: &str) -> String {
    let mut out: String = text
        .trim()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect();
    if out.is_empty() || out.chars().all(|c| c == '_') {
        out = fallback.into();
    }
    if out.starts_with(|c: char| c.is_ascii_digit()) {
        out.insert(0, '_');
    }
    out
}

/// Makes prim names unique among siblings.
#[derive(Default)]
struct Names(HashMap<String, usize>);

impl Names {
    fn unique(&mut self, text: &str, fallback: &str) -> String {
        let base = identifier(text, fallback);
        let count = self.0.entry(base.clone()).or_insert(0);
        *count += 1;
        if *count == 1 {
            base
        } else {
            format!("{base}_{count}")
        }
    }
}

fn num(v: f32) -> String {
    if v.is_finite() {
        let text = format!("{v:.6}");
        let text = text.trim_end_matches('0').trim_end_matches('.');
        if text == "-0" || text.is_empty() {
            "0".into()
        } else {
            text.into()
        }
    } else {
        "0".into()
    }
}

fn tuple<const N: usize>(v: [f32; N]) -> String {
    let parts: Vec<String> = v.iter().map(|x| num(*x)).collect();
    format!("({})", parts.join(", "))
}

fn array<const N: usize>(values: impl IntoIterator<Item = [f32; N]>) -> String {
    let parts: Vec<String> = values.into_iter().map(tuple).collect();
    format!("[{}]", parts.join(", "))
}

fn quoted(text: &str) -> String {
    let escaped: String = text
        .chars()
        .flat_map(|c| match c {
            '"' => vec!['\\', '"'],
            '\\' => vec!['\\', '\\'],
            c if c.is_control() => vec![' '],
            c => vec![c],
        })
        .collect();
    format!("\"{escaped}\"")
}

/// `matrix4d xformOp:transform`, row-vector convention (translation in the
/// last row), which is a column-major `Mat4` written column by column.
fn xform(out: &mut String, indent: &str, transform: &Transform) {
    let cols = transform.to_matrix().to_cols_array_2d();
    let rows: Vec<String> = cols
        .iter()
        .map(|c| {
            format!(
                "({}, {}, {}, {})",
                num(c[0]),
                num(c[1]),
                num(c[2]),
                num(c[3])
            )
        })
        .collect();
    let _ = writeln!(
        out,
        "{indent}matrix4d xformOp:transform = ( {} )",
        rows.join(", ")
    );
    let _ = writeln!(
        out,
        "{indent}uniform token[] xformOpOrder = [\"xformOp:transform\"]"
    );
}

fn mesh_prim(
    out: &mut String,
    indent: &str,
    name: &str,
    mesh: &MeshArrays,
    local: &Transform,
    material: &str,
    double_sided: bool,
) {
    let _ = writeln!(
        out,
        "{indent}def Mesh \"{name}\" (\n{indent}    prepend apiSchemas = [\"MaterialBindingAPI\"]\n{indent})\n{indent}{{"
    );
    let inner = format!("{indent}    ");
    if *local != Transform::IDENTITY {
        xform(out, &inner, local);
    }
    let triangles = mesh.indices.len() / 3;
    let _ = writeln!(
        out,
        "{inner}int[] faceVertexCounts = [{}]",
        vec!["3"; triangles].join(", ")
    );
    let ids: Vec<String> = mesh.indices[..triangles * 3]
        .iter()
        .map(u32::to_string)
        .collect();
    let _ = writeln!(out, "{inner}int[] faceVertexIndices = [{}]", ids.join(", "));
    let _ = writeln!(
        out,
        "{inner}point3f[] points = {}",
        array(mesh.positions.iter().copied())
    );
    let (lo, hi) =
        mesh.positions
            .iter()
            .fold(([f32::MAX; 3], [f32::MIN; 3]), |(mut lo, mut hi), p| {
                for i in 0..3 {
                    lo[i] = lo[i].min(p[i]);
                    hi[i] = hi[i].max(p[i]);
                }
                (lo, hi)
            });
    let _ = writeln!(
        out,
        "{inner}float3[] extent = [{}, {}]",
        tuple(lo),
        tuple(hi)
    );
    if let Some(normals) = &mesh.normals {
        let _ = writeln!(
            out,
            "{inner}normal3f[] normals = {} (\n{inner}    interpolation = \"vertex\"\n{inner})",
            array(normals.iter().copied())
        );
    }
    if let Some(uvs) = &mesh.uvs {
        // USD texture space has its origin at the bottom left.
        let _ = writeln!(
            out,
            "{inner}texCoord2f[] primvars:st = {} (\n{inner}    interpolation = \"vertex\"\n{inner})",
            array(uvs.iter().map(|uv| [uv[0], 1.0 - uv[1]]))
        );
    }
    let _ = writeln!(out, "{inner}uniform token orientation = \"rightHanded\"");
    let _ = writeln!(out, "{inner}uniform token subdivisionScheme = \"none\"");
    if double_sided {
        let _ = writeln!(out, "{inner}uniform bool doubleSided = true");
    }
    let _ = writeln!(out, "{inner}rel material:binding = <{material}>");
    let _ = writeln!(out, "{indent}}}");
}

/// One `UsdPreviewSurface` material network.
fn material_prim(
    out: &mut String,
    index: usize,
    m: &MaterialFactors,
    t: &MaterialTextures,
    images: &[String],
) {
    let path = format!("/TECTA/Looks/Material_{index}");
    let _ = writeln!(out, "        def Material \"Material_{index}\"\n        {{");
    let _ = writeln!(
        out,
        "            token outputs:surface.connect = <{path}/Surface.outputs:surface>"
    );
    let mut inputs = String::new();
    let mut nodes = String::new();
    let any_texture = [
        t.base,
        t.normal,
        t.metallic_roughness,
        t.occlusion,
        t.emissive,
    ]
    .iter()
    .any(|i| i.is_some_and(|i| i < images.len()));
    if any_texture {
        let _ = writeln!(
            nodes,
            "            def Shader \"Uv\"\n            {{\n                uniform token info:id = \"UsdPrimvarReader_float2\"\n                string inputs:varname = \"st\"\n                float2 outputs:result\n            }}"
        );
    }
    let uv_source = if m.uv_transform != Affine2::IDENTITY && any_texture {
        // Bevy transforms UVs with a top-left origin; USD's st has its
        // origin at the bottom left (st = flip(uv)), so conjugate by the
        // flip: st' = F M F st + (e + F t - F M F e), F = diag(1, -1),
        // e = (0, 1).
        let flip = Mat2::from_diagonal(Vec2::new(1.0, -1.0));
        let matrix = flip * m.uv_transform.matrix2 * flip;
        let e = Vec2::Y;
        let translation = e + flip * m.uv_transform.translation - matrix * e;
        let (x, y) = (matrix.x_axis, matrix.y_axis);
        let scale = [x.length(), y.length()];
        let rotation = x.y.atan2(x.x).to_degrees();
        let _ = writeln!(
            nodes,
            "            def Shader \"UvTransform\"\n            {{\n                uniform token info:id = \"UsdTransform2d\"\n                float2 inputs:in.connect = <{path}/Uv.outputs:result>\n                float inputs:rotation = {}\n                float2 inputs:scale = {}\n                float2 inputs:translation = {}\n                float2 outputs:result\n            }}",
            num(rotation),
            tuple(scale),
            tuple(translation.to_array()),
        );
        "UvTransform"
    } else {
        "Uv"
    };
    let mut texture = |name: &str, image: Option<usize>, srgb: bool, extra: &str| {
        let image = image.filter(|&i| i < images.len())?;
        let _ = writeln!(
            nodes,
            "            def Shader \"{name}\"\n            {{\n                uniform token info:id = \"UsdUVTexture\"\n                asset inputs:file = @{}@\n                float2 inputs:st.connect = <{path}/{uv_source}.outputs:result>\n                token inputs:sourceColorSpace = \"{}\"\n                token inputs:wrapS = \"repeat\"\n                token inputs:wrapT = \"repeat\"\n{extra}                float3 outputs:rgb\n                float outputs:r\n                float outputs:g\n                float outputs:b\n                float outputs:a\n            }}",
            images[image],
            if srgb { "sRGB" } else { "raw" },
        );
        Some(format!("{path}/{name}"))
    };
    match texture("BaseColor", t.base, true, "") {
        Some(node) => {
            let _ = writeln!(
                inputs,
                "                color3f inputs:diffuseColor.connect = <{node}.outputs:rgb>"
            );
        }
        None => {
            let _ = writeln!(
                inputs,
                "                color3f inputs:diffuseColor = {}",
                tuple([m.base[0], m.base[1], m.base[2]].map(|c| c.clamp(0.0, 1.0)))
            );
        }
    }
    match texture("MetallicRoughness", t.metallic_roughness, false, "") {
        Some(node) => {
            let _ = writeln!(
                inputs,
                "                float inputs:metallic.connect = <{node}.outputs:b>\n                float inputs:roughness.connect = <{node}.outputs:g>"
            );
        }
        None => {
            let _ = writeln!(
                inputs,
                "                float inputs:metallic = {}\n                float inputs:roughness = {}",
                num(m.metallic.clamp(0.0, 1.0)),
                num(m.roughness.clamp(0.0, 1.0))
            );
        }
    }
    if let Some(node) = texture(
        "Normal",
        t.normal,
        false,
        "                float4 inputs:scale = (2, 2, 2, 1)\n                float4 inputs:bias = (-1, -1, -1, 0)\n",
    ) {
        let _ = writeln!(
            inputs,
            "                normal3f inputs:normal.connect = <{node}.outputs:rgb>"
        );
    }
    if let Some(node) = texture("Occlusion", t.occlusion, false, "") {
        let _ = writeln!(
            inputs,
            "                float inputs:occlusion.connect = <{node}.outputs:r>"
        );
    }
    match texture("Emissive", t.emissive, true, "") {
        Some(node) => {
            let _ = writeln!(
                inputs,
                "                color3f inputs:emissiveColor.connect = <{node}.outputs:rgb>"
            );
        }
        None => {
            let _ = writeln!(
                inputs,
                "                color3f inputs:emissiveColor = {}",
                tuple(m.emissive.map(|c| c.max(0.0)))
            );
        }
    }
    if m.blend || m.alpha_cutoff.is_some() {
        let _ = writeln!(
            inputs,
            "                float inputs:opacity = {}",
            num(m.base[3].clamp(0.0, 1.0))
        );
    }
    if let Some(cutoff) = m.alpha_cutoff {
        let _ = writeln!(
            inputs,
            "                float inputs:opacityThreshold = {}",
            num(cutoff.clamp(0.0, 1.0))
        );
    }
    let _ = write!(
        out,
        "            def Shader \"Surface\"\n            {{\n                uniform token info:id = \"UsdPreviewSurface\"\n                int inputs:useSpecularWorkflow = 0\n{inputs}                token outputs:surface\n            }}\n{nodes}"
    );
    let _ = writeln!(out, "        }}");
}

/// Serializes the scene to USDA text. `images` are the texture file paths
/// relative to the stage, by image index.
pub(super) fn write_usda(
    scene: &ExportScene,
    textures: &[MaterialTextures],
    images: &[String],
) -> String {
    let mut out = String::new();
    let _ = writeln!(
        out,
        "#usda 1.0\n(\n    defaultPrim = \"TECTA\"\n    doc = \"TECTA {} USD export\"\n    metersPerUnit = 1\n    upAxis = \"Y\"\n)\n",
        env!("CARGO_PKG_VERSION")
    );
    let _ = writeln!(out, "def Xform \"TECTA\" (\n    kind = \"assembly\"\n)\n{{");

    // Objects, with their meshes as children.
    let mut names = Names::default();
    let empty = MaterialTextures::default();
    for (o, owner) in scene.owners.iter().enumerate() {
        let items: Vec<_> = scene.items.iter().filter(|i| i.owner == o).collect();
        if items.is_empty() {
            continue;
        }
        let prim = names.unique(&owner.name, "Object");
        let _ = writeln!(out, "    def Xform \"{prim}\"\n    {{");
        let _ = writeln!(
            out,
            "        custom string userProperties:tecta:name = {}",
            quoted(&owner.name)
        );
        xform(&mut out, "        ", &owner.transform);
        let parent = owner.transform.to_matrix();
        let invertible = parent.determinant().abs() > f32::EPSILON;
        let mut children = Names::default();
        for item in items {
            let local = if item.own {
                Transform::IDENTITY
            } else if invertible {
                Transform::from_matrix(parent.inverse() * item.transform.to_matrix())
            } else {
                item.transform
            };
            let name = if item.own {
                children.unique("Mesh", "Mesh")
            } else {
                let part = item
                    .name
                    .strip_prefix(&owner.name)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or("Part");
                children.unique(part, "Part")
            };
            let material = &scene.materials[item.material];
            mesh_prim(
                &mut out,
                "        ",
                &name,
                &scene.meshes[item.mesh],
                &local,
                &format!("/TECTA/Looks/Material_{}", item.material),
                material.double_sided,
            );
        }
        let _ = writeln!(out, "    }}");
    }

    // Cameras.
    for camera in &scene.cameras {
        let prim = names.unique(&camera.name, "Camera");
        let _ = writeln!(out, "    def Camera \"{prim}\"\n    {{");
        xform(&mut out, "        ", &camera.transform);
        match camera.kind {
            CameraKind::Perspective {
                yfov,
                aspect,
                znear,
                zfar,
            } => {
                let vertical = 24.0f32;
                let aspect = if aspect.is_finite() && aspect > 0.0 {
                    aspect
                } else {
                    1.5
                };
                let focal = vertical * 0.5 / (yfov.clamp(1e-3, 3.1) * 0.5).tan();
                let far = if zfar.is_finite() { zfar } else { 1.0e6 };
                let _ = writeln!(
                    out,
                    "        token projection = \"perspective\"\n        float focalLength = {}\n        float verticalAperture = {}\n        float horizontalAperture = {}\n        float2 clippingRange = {}",
                    num(focal),
                    num(vertical),
                    num(vertical * aspect),
                    tuple([znear.max(1e-4), far.max(znear + 1e-3)]),
                );
            }
            CameraKind::Orthographic {
                xmag,
                ymag,
                znear,
                zfar,
            } => {
                // Orthographic apertures are in tenths of a scene unit.
                let _ = writeln!(
                    out,
                    "        token projection = \"orthographic\"\n        float horizontalAperture = {}\n        float verticalAperture = {}\n        float2 clippingRange = {}",
                    num(xmag * 20.0),
                    num(ymag * 20.0),
                    tuple([znear.max(0.0), zfar.max(znear + 1e-3)]),
                );
            }
        }
        let _ = writeln!(out, "    }}");
    }

    // Lights.
    for light in &scene.lights {
        let (kind, fallback) = match light.kind {
            LightKind::Directional => ("DistantLight", "Sun"),
            LightKind::Point { .. } => ("SphereLight", "PointLight"),
            LightKind::Spot { .. } => ("SphereLight", "SpotLight"),
        };
        let prim = names.unique(&light.name, fallback);
        let schemas = if matches!(light.kind, LightKind::Spot { .. }) {
            " (\n        prepend apiSchemas = [\"ShapingAPI\"]\n    )"
        } else {
            ""
        };
        let _ = writeln!(out, "    def {kind} \"{prim}\"{schemas}\n    {{");
        xform(&mut out, "        ", &light.transform);
        let _ = writeln!(
            out,
            "        color3f inputs:color = {}\n        float inputs:intensity = {}",
            tuple(light.color.map(|c| c.clamp(0.0, 1.0))),
            num(light.intensity.max(0.0)),
        );
        match light.kind {
            LightKind::Directional => {
                let _ = writeln!(out, "        float inputs:angle = 0.53");
            }
            LightKind::Point { .. } => {
                let _ = writeln!(
                    out,
                    "        bool treatAsPoint = true\n        float inputs:radius = 0"
                );
            }
            LightKind::Spot { inner, outer, .. } => {
                let outer = outer.clamp(1e-3, std::f32::consts::FRAC_PI_2);
                let softness = if outer > 0.0 {
                    (1.0 - inner.clamp(0.0, outer) / outer).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                let _ = writeln!(
                    out,
                    "        bool treatAsPoint = true\n        float inputs:radius = 0\n        float inputs:shaping:cone:angle = {}\n        float inputs:shaping:cone:softness = {}",
                    num(outer.to_degrees()),
                    num(softness),
                );
            }
        }
        let _ = writeln!(out, "    }}");
    }

    // Materials.
    let _ = writeln!(out, "    def Scope \"Looks\"\n    {{");
    for (i, m) in scene.materials.iter().enumerate() {
        material_prim(&mut out, i, m, textures.get(i).unwrap_or(&empty), images);
    }
    let _ = writeln!(out, "    }}");
    let _ = writeln!(out, "}}");
    out
}

#[cfg(test)]
mod tests {
    use super::super::{CameraItem, Item, LightItem, Owner};
    use super::*;

    fn cube() -> MeshArrays {
        let mesh = Mesh::from(Cuboid::new(1.0, 1.0, 1.0));
        MeshArrays::from_mesh(&mesh).expect("triangle mesh")
    }

    pub(in super::super) fn scene() -> ExportScene {
        ExportScene {
            meshes: vec![cube()],
            materials: vec![
                MaterialFactors {
                    base: [0.5, 0.25, 0.1, 1.0],
                    metallic: 0.9,
                    roughness: 0.3,
                    uv_transform: Affine2::from_scale(Vec2::splat(2.0)),
                    ..default()
                },
                MaterialFactors::default(),
            ],
            maps: Vec::new(),
            owners: vec![
                Owner {
                    name: "Wall 1".into(),
                    transform: Transform::from_xyz(2.0, 0.5, 0.0),
                },
                Owner {
                    name: "1st floor".into(),
                    transform: Transform::from_scale(Vec3::new(4.0, 0.2, 4.0)),
                },
            ],
            items: vec![
                Item {
                    name: "Wall 1".into(),
                    transform: Transform::from_xyz(2.0, 0.5, 0.0),
                    mesh: 0,
                    material: 0,
                    owner: 0,
                    own: true,
                },
                Item {
                    name: "Wall 1 Detail".into(),
                    transform: Transform::from_xyz(2.0, 1.5, 0.0),
                    mesh: 0,
                    material: 1,
                    owner: 0,
                    own: false,
                },
                Item {
                    name: "1st floor".into(),
                    transform: Transform::from_scale(Vec3::new(4.0, 0.2, 4.0)),
                    mesh: 0,
                    material: 1,
                    owner: 1,
                    own: true,
                },
            ],
            lights: vec![
                LightItem {
                    name: "Sun".into(),
                    transform: Transform::from_xyz(-5.0, 9.0, 3.0).looking_at(Vec3::ZERO, Vec3::Y),
                    color: [1.0; 3],
                    intensity: 8000.0,
                    kind: LightKind::Directional,
                },
                LightItem {
                    name: "Spot".into(),
                    transform: Transform::from_xyz(0.0, 3.0, 0.0),
                    color: [1.0, 0.8, 0.6],
                    intensity: 50.0,
                    kind: LightKind::Spot {
                        range: 10.0,
                        inner: 0.2,
                        outer: 0.4,
                    },
                },
            ],
            cameras: vec![CameraItem {
                name: "Viewport Camera".into(),
                transform: Transform::from_xyz(4.5, 3.5, 6.0),
                kind: CameraKind::Perspective {
                    yfov: 45f32.to_radians(),
                    aspect: 1.5,
                    znear: 0.1,
                    zfar: 1000.0,
                },
            }],
        }
    }

    #[test]
    fn identifiers_are_valid_and_unique() {
        assert_eq!(identifier("1st floor", "x"), "_1st_floor");
        assert_eq!(identifier("  ", "Object"), "Object");
        assert_eq!(identifier("Wall-1 (A)", "x"), "Wall_1__A_");
        let mut names = Names::default();
        assert_eq!(names.unique("Wall", "x"), "Wall");
        assert_eq!(names.unique("Wall", "x"), "Wall_2");
    }

    #[test]
    fn stage_has_units_hierarchy_bindings_cameras_and_lights() {
        let textures = [MaterialTextures {
            base: Some(0),
            metallic_roughness: Some(1),
            ..default()
        }];
        let images = [
            "s_textures/t0.png".to_string(),
            "s_textures/t1.png".to_string(),
        ];
        let text = write_usda(&scene(), &textures, &images);
        assert!(text.starts_with("#usda 1.0"));
        assert!(text.contains("metersPerUnit = 1"));
        assert!(text.contains("upAxis = \"Y\""));
        assert!(text.contains("def Xform \"Wall_1\""));
        assert!(text.contains("def Xform \"_1st_floor\""));
        assert!(text.contains("def Mesh \"Detail\""));
        assert_eq!(text.matches("def Mesh ").count(), 3);
        assert!(text.contains("rel material:binding = </TECTA/Looks/Material_1>"));
        assert!(text.contains("asset inputs:file = @s_textures/t0.png@"));
        assert!(text.contains(
            "inputs:roughness.connect = </TECTA/Looks/Material_0/MetallicRoughness.outputs:g>"
        ));
        assert!(text.contains("info:id = \"UsdTransform2d\""));
        assert!(text.contains("def Camera \"Viewport_Camera\""));
        assert!(text.contains("def DistantLight \"Sun\""));
        assert!(text.contains("def SphereLight \"Spot\""));
        // Balanced braces and brackets: a cheap structural check.
        assert_eq!(text.matches('{').count(), text.matches('}').count());
        assert_eq!(text.matches('(').count(), text.matches(')').count());
        assert_eq!(text.matches('[').count(), text.matches(']').count());
    }

    #[test]
    fn camera_focal_length_matches_field_of_view() {
        let text = write_usda(&scene(), &[], &[]);
        let focal: f32 = text
            .lines()
            .find_map(|l| l.trim().strip_prefix("float focalLength = "))
            .unwrap()
            .parse()
            .unwrap();
        // 24 mm vertical aperture at 45 degrees.
        let fov = 2.0 * (12.0 / focal).atan();
        assert!((fov - 45f32.to_radians()).abs() < 1e-4);
    }
}
