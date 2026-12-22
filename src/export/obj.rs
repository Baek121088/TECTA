//! Wavefront OBJ/MTL writer for the scene export.
//!
//! Geometry is written in world space (metres, Y up, the editor's own
//! axes), with normals transformed by the inverse transpose and winding
//! flipped for mirrored transforms. Texture coordinates are flipped to
//! OBJ's bottom-left origin. Objects are written either as one OBJ object
//! each or merged into a single object; names are kept as `o`/`g` names.
//! MTL colours (`Kd`, `Ke`) are sRGB, matching TECTA's own importer; PBR
//! values use the common `Pr`/`Pm` extension and texture maps are written
//! as files next to the MTL and referenced by relative path.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::path::Path;

use bevy::prelude::*;

use super::{Channel, Item, MaterialFactors, MeshArrays, encode_png};

/// Texture files one material refers to, relative to the MTL file.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct TextureRefs {
    pub base: Option<String>,
    pub normal: Option<String>,
    pub roughness: Option<String>,
    pub metallic: Option<String>,
    pub occlusion: Option<String>,
    pub emissive: Option<String>,
}

/// The OBJ and MTL text of one export.
pub(super) struct ObjFiles {
    pub obj: String,
    pub mtl: String,
}

/// An OBJ-safe identifier: no whitespace or control characters.
fn identifier(text: &str, fallback: &str) -> String {
    let out: String = text
        .trim()
        .chars()
        .map(|c| {
            if c.is_whitespace() || c.is_control() || c == '#' {
                '_'
            } else {
                c
            }
        })
        .collect();
    if out.is_empty() { fallback.into() } else { out }
}

/// A finite number in OBJ's plain decimal notation.
fn num(v: f32) -> String {
    if v.is_finite() {
        // Six decimals (micrometres for positions), trailing zeros trimmed.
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

fn triple(v: [f32; 3]) -> String {
    format!("{} {} {}", num(v[0]), num(v[1]), num(v[2]))
}

/// The MTL name of a material index.
fn material_name(index: usize) -> String {
    format!("material_{index}")
}

/// Linear to sRGB transfer for MTL colours.
fn to_srgb(c: [f32; 3]) -> [f32; 3] {
    let srgb = Color::linear_rgb(c[0], c[1], c[2]).to_srgba();
    [srgb.red, srgb.green, srgb.blue].map(|v| v.clamp(0.0, 1.0))
}

/// Serializes the scene to OBJ and MTL text. `mtl_file` is the MTL file
/// name the OBJ refers to (relative to the OBJ).
pub(super) fn write_obj(
    meshes: &[MeshArrays],
    materials: &[MaterialFactors],
    textures: &[TextureRefs],
    items: &[Item],
    merged: bool,
    scene_name: &str,
    mtl_file: &str,
) -> ObjFiles {
    let mut obj = String::new();
    let _ = writeln!(obj, "# TECTA {} OBJ export", env!("CARGO_PKG_VERSION"));
    let _ = writeln!(obj, "# Units: metres. Axes: Y up, right-handed.");
    let _ = writeln!(obj, "mtllib {mtl_file}");
    if merged {
        let _ = writeln!(obj, "o {}", identifier(scene_name, "scene"));
    }
    let mut used: HashMap<String, usize> = HashMap::new();
    // OBJ indices are 1-based and global across the file.
    let (mut v_base, mut vt_base, mut vn_base) = (1usize, 1usize, 1usize);
    let mut current_material = None;
    for item in items {
        let mesh = &meshes[item.mesh];
        let base_name = identifier(&item.name, "object");
        let count = used.entry(base_name.clone()).or_insert(0);
        *count += 1;
        let name = if *count == 1 {
            base_name
        } else {
            format!("{base_name}_{count}")
        };
        if merged {
            let _ = writeln!(obj, "g {name}");
        } else {
            let _ = writeln!(obj, "o {name}");
            current_material = None;
        }
        let matrix = item.transform.to_matrix();
        let linear = Mat3::from_mat4(matrix);
        let det = linear.determinant();
        let normal_matrix = if det.abs() > f32::EPSILON {
            linear.inverse().transpose()
        } else {
            linear
        };
        for p in &mesh.positions {
            let w = matrix.transform_point3(Vec3::from_array(*p));
            let _ = writeln!(obj, "v {}", triple(w.to_array()));
        }
        if let Some(uvs) = &mesh.uvs {
            for uv in uvs {
                let _ = writeln!(obj, "vt {} {}", num(uv[0]), num(1.0 - uv[1]));
            }
        }
        if let Some(normals) = &mesh.normals {
            for n in normals {
                let n = (normal_matrix * Vec3::from_array(*n)).normalize_or_zero();
                let _ = writeln!(obj, "vn {}", triple(n.to_array()));
            }
        }
        if current_material != Some(item.material) {
            let _ = writeln!(obj, "usemtl {}", material_name(item.material));
            current_material = Some(item.material);
        }
        let has_uv = mesh.uvs.is_some();
        let has_n = mesh.normals.is_some();
        let corner = |i: u32| {
            let i = i as usize;
            match (has_uv, has_n) {
                (true, true) => format!("{}/{}/{}", v_base + i, vt_base + i, vn_base + i),
                (true, false) => format!("{}/{}", v_base + i, vt_base + i),
                (false, true) => format!("{}//{}", v_base + i, vn_base + i),
                (false, false) => format!("{}", v_base + i),
            }
        };
        for &[a, b, c] in mesh.indices.as_chunks::<3>().0 {
            let (a, b, c) = if det < 0.0 { (a, c, b) } else { (a, b, c) };
            let _ = writeln!(obj, "f {} {} {}", corner(a), corner(b), corner(c));
        }
        let n = mesh.positions.len();
        v_base += n;
        if has_uv {
            vt_base += n;
        }
        if has_n {
            vn_base += n;
        }
    }

    let mut mtl = String::new();
    let _ = writeln!(mtl, "# TECTA {} MTL export", env!("CARGO_PKG_VERSION"));
    for (i, m) in materials.iter().enumerate() {
        let empty = TextureRefs::default();
        let t = textures.get(i).unwrap_or(&empty);
        let roughness = m.roughness.clamp(0.0, 1.0);
        let _ = writeln!(mtl, "\nnewmtl {}", material_name(i));
        let _ = writeln!(
            mtl,
            "Kd {}",
            triple(to_srgb([m.base[0], m.base[1], m.base[2]]))
        );
        let _ = writeln!(mtl, "Ka 0 0 0");
        let _ = writeln!(mtl, "Ks 0.5 0.5 0.5");
        // Blinn-Phong exponent for readers without PBR support.
        let _ = writeln!(mtl, "Ns {}", num((1.0 - roughness).powi(2) * 1000.0));
        let _ = writeln!(mtl, "Ke {}", triple(to_srgb(m.emissive)));
        let _ = writeln!(mtl, "d {}", num(m.base[3].clamp(0.0, 1.0)));
        let _ = writeln!(mtl, "illum 2");
        let _ = writeln!(mtl, "Pr {}", num(roughness));
        let _ = writeln!(mtl, "Pm {}", num(m.metallic.clamp(0.0, 1.0)));
        if let Some(file) = &t.base {
            let _ = writeln!(mtl, "map_Kd {file}");
            if m.blend {
                let _ = writeln!(mtl, "map_d {file}");
            }
        }
        if let Some(file) = &t.normal {
            let _ = writeln!(mtl, "map_Bump {file}");
        }
        if let Some(file) = &t.roughness {
            let _ = writeln!(mtl, "map_Pr {file}");
        }
        if let Some(file) = &t.metallic {
            let _ = writeln!(mtl, "map_Pm {file}");
        }
        if let Some(file) = &t.emissive {
            let _ = writeln!(mtl, "map_Ke {file}");
        }
        if let Some(file) = &t.occlusion {
            let _ = writeln!(mtl, "map_ao {file}");
        }
    }
    ObjFiles { obj, mtl }
}

/// Writes one channel (or all) of an image as a PNG file.
pub(super) fn save_png(image: &Image, channel: Channel, path: &Path) -> Result<(), String> {
    let bytes = encode_png(image, channel)?;
    std::fs::write(path, bytes).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tri() -> MeshArrays {
        MeshArrays {
            positions: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
            normals: Some(vec![[0.0, 0.0, 1.0]; 3]),
            uvs: Some(vec![[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]]),
            tangents: None,
            colors: None,
            indices: vec![0, 1, 2],
        }
    }

    fn item(name: &str, transform: Transform, material: usize) -> Item {
        Item {
            name: name.into(),
            transform,
            mesh: 0,
            material,
            ..default()
        }
    }

    fn lines<'a>(text: &'a str, prefix: &str) -> Vec<&'a str> {
        text.lines().filter(|l| l.starts_with(prefix)).collect()
    }

    #[test]
    fn separate_objects_keep_names_world_space_and_global_indices() {
        let items = [
            item("Wall 1", Transform::from_xyz(10.0, 0.0, 0.0), 0),
            item("Wall 1", Transform::default(), 1),
        ];
        let files = write_obj(
            &[tri()],
            &[MaterialFactors::default(), MaterialFactors::default()],
            &[],
            &items,
            false,
            "scene",
            "scene.mtl",
        );
        assert!(files.obj.contains("mtllib scene.mtl"));
        // Names are made safe and unique.
        assert_eq!(lines(&files.obj, "o "), ["o Wall_1", "o Wall_1_2"]);
        // World transform applied to the first object.
        assert_eq!(lines(&files.obj, "v ")[1], "v 11 0 0");
        // OBJ's V axis points up: v' = 1 - v.
        assert_eq!(lines(&files.obj, "vt ")[0], "vt 0 1");
        // The second object's faces refer to its own vertices, 1-based.
        assert_eq!(
            lines(&files.obj, "f "),
            ["f 1/1/1 2/2/2 3/3/3", "f 4/4/4 5/5/5 6/6/6"]
        );
        assert_eq!(
            lines(&files.obj, "usemtl "),
            ["usemtl material_0", "usemtl material_1"]
        );
        assert_eq!(lines(&files.mtl, "newmtl ").len(), 2);
    }

    #[test]
    fn merged_export_is_one_object_with_named_groups() {
        let items = [
            item("A", Transform::default(), 0),
            item("B", Transform::default(), 0),
        ];
        let files = write_obj(
            &[tri()],
            &[MaterialFactors::default()],
            &[],
            &items,
            true,
            "My scene",
            "s.mtl",
        );
        assert_eq!(lines(&files.obj, "o "), ["o My_scene"]);
        assert_eq!(lines(&files.obj, "g "), ["g A", "g B"]);
        // One material switch for both parts.
        assert_eq!(lines(&files.obj, "usemtl ").len(), 1);
    }

    #[test]
    fn mirrored_transform_flips_winding_and_keeps_normals_outward() {
        let items = [item(
            "M",
            Transform::from_scale(Vec3::new(-1.0, 1.0, 1.0)),
            0,
        )];
        let files = write_obj(
            &[tri()],
            &[MaterialFactors::default()],
            &[],
            &items,
            false,
            "s",
            "s.mtl",
        );
        assert_eq!(lines(&files.obj, "f "), ["f 1/1/1 3/3/3 2/2/2"]);
        // A +Z normal stays +Z under an X mirror.
        assert_eq!(lines(&files.obj, "vn ")[0], "vn 0 0 1");
    }

    #[test]
    fn meshes_without_uvs_or_normals_use_short_face_forms() {
        let mut bare = tri();
        bare.uvs = None;
        let mut flat = tri();
        flat.uvs = None;
        flat.normals = None;
        let items = [
            Item {
                name: "a".into(),
                transform: Transform::default(),
                mesh: 0,
                material: 0,
                ..default()
            },
            Item {
                name: "b".into(),
                transform: Transform::default(),
                mesh: 1,
                material: 0,
                ..default()
            },
        ];
        let files = write_obj(
            &[bare, flat],
            &[MaterialFactors::default()],
            &[],
            &items,
            false,
            "s",
            "s.mtl",
        );
        assert_eq!(lines(&files.obj, "f "), ["f 1//1 2//2 3//3", "f 4 5 6"]);
        assert!(lines(&files.obj, "vt ").is_empty());
    }

    #[test]
    fn mtl_writes_pbr_values_and_texture_references() {
        let material = MaterialFactors {
            base: [1.0, 0.0, 0.0, 0.5],
            metallic: 1.0,
            roughness: 0.25,
            blend: true,
            ..default()
        };
        let refs = TextureRefs {
            base: Some("s_textures/t0.png".into()),
            normal: Some("s_textures/t1.png".into()),
            roughness: Some("s_textures/t2_roughness.png".into()),
            metallic: Some("s_textures/t2_metallic.png".into()),
            occlusion: Some("s_textures/t3.png".into()),
            emissive: Some("s_textures/t4.png".into()),
        };
        let files = write_obj(
            &[tri()],
            &[material],
            &[refs],
            &[item("x", Transform::default(), 0)],
            false,
            "s",
            "s.mtl",
        );
        let mtl = &files.mtl;
        for line in [
            "Kd 1 0 0",
            "d 0.5",
            "Pr 0.25",
            "Pm 1",
            "map_Kd s_textures/t0.png",
            "map_d s_textures/t0.png",
            "map_Bump s_textures/t1.png",
            "map_Pr s_textures/t2_roughness.png",
            "map_Pm s_textures/t2_metallic.png",
            "map_ao s_textures/t3.png",
            "map_Ke s_textures/t4.png",
        ] {
            assert!(mtl.lines().any(|l| l == line), "missing {line:?} in\n{mtl}");
        }
    }
}
