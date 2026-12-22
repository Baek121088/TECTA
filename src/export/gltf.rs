//! glTF 2.0 writer, binary (GLB) or JSON with external files, written by
//! hand (no extra crates).
//!
//! Nodes: one per scene object with its world transform, its parts as
//! children with local transforms, then one node per camera and light.
//! Meshes, materials and images are shared by index. Materials carry PBR
//! factors and the base colour, normal, metallic-roughness, occlusion and
//! emissive textures (images as PNG), with `KHR_texture_transform` for
//! tiled or rotated UVs and `KHR_materials_emissive_strength` for HDR
//! emission. Lights use `KHR_lights_punctual`.

use std::collections::HashMap;
use std::fmt::Write as _;

use bevy::math::Affine2;
use bevy::prelude::*;

use super::{CameraKind, ExportScene, LightKind, MaterialTextures};

/// Where binary data goes.
pub(super) enum Store<'a> {
    /// Everything in the GLB's BIN chunk.
    Embedded,
    /// External buffer and image files, by URI relative to the `.gltf`.
    Files { bin: &'a str, images: &'a [String] },
}

/// Buffer, buffer views and accessors being built.
#[derive(Default)]
struct Buffer {
    bin: Vec<u8>,
    views: Vec<String>,
    accessors: Vec<String>,
}

impl Buffer {
    fn view(&mut self, bytes: &[u8], target: Option<u32>) -> usize {
        while !self.bin.len().is_multiple_of(4) {
            self.bin.push(0);
        }
        let offset = self.bin.len();
        self.bin.extend_from_slice(bytes);
        let mut view = format!(
            r#"{{"buffer":0,"byteOffset":{offset},"byteLength":{}"#,
            bytes.len()
        );
        if let Some(target) = target {
            let _ = write!(view, r#","target":{target}"#);
        }
        view.push('}');
        self.views.push(view);
        self.views.len() - 1
    }

    fn floats<const N: usize>(&mut self, data: &[[f32; N]], kind: &str, bounds: bool) -> usize {
        let bytes: Vec<u8> = data
            .iter()
            .flatten()
            .flat_map(|v| v.to_le_bytes())
            .collect();
        let view = self.view(&bytes, Some(34962));
        let mut accessor = format!(
            r#"{{"bufferView":{view},"componentType":5126,"count":{},"type":"{kind}""#,
            data.len()
        );
        if bounds {
            let mut min = [f32::MAX; N];
            let mut max = [f32::MIN; N];
            for v in data {
                for i in 0..N {
                    min[i] = min[i].min(v[i]);
                    max[i] = max[i].max(v[i]);
                }
            }
            let _ = write!(accessor, r#","min":{},"max":{}"#, list(&min), list(&max));
        }
        accessor.push('}');
        self.accessors.push(accessor);
        self.accessors.len() - 1
    }

    fn indices(&mut self, data: &[u32]) -> usize {
        let bytes: Vec<u8> = data.iter().flat_map(|v| v.to_le_bytes()).collect();
        let view = self.view(&bytes, Some(34963));
        self.accessors.push(format!(
            r#"{{"bufferView":{view},"componentType":5125,"count":{},"type":"SCALAR"}}"#,
            data.len()
        ));
        self.accessors.len() - 1
    }
}

pub(super) fn list(values: &[f32]) -> String {
    let parts: Vec<String> = values.iter().map(|v| number(*v)).collect();
    format!("[{}]", parts.join(","))
}

/// A JSON number; glTF readers reject NaN and infinities.
pub(super) fn number(v: f32) -> String {
    if v.is_finite() {
        let text = format!("{v}");
        if text.contains('.') || text.contains('e') {
            text
        } else {
            format!("{text}.0")
        }
    } else {
        "0.0".into()
    }
}

pub(super) fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out
}

/// A node before serialization.
#[derive(Default)]
struct Node {
    name: String,
    transform: Transform,
    mesh: Option<usize>,
    camera: Option<usize>,
    light: Option<usize>,
    children: Vec<usize>,
}

fn trs(t: &Transform) -> String {
    format!(
        r#""translation":{},"rotation":{},"scale":{}"#,
        list(&t.translation.to_array()),
        list(&t.rotation.normalize().to_array()),
        list(&t.scale.to_array()),
    )
}

/// `KHR_texture_transform` for a non-identity UV transform. glTF applies
/// `T * R * S` with `R = [cos sin; -sin cos]`, so the rotation is read
/// back from the transform's first column.
fn texture_transform(uv: &Affine2) -> Option<String> {
    if *uv == Affine2::IDENTITY {
        return None;
    }
    let (x, y) = (uv.matrix2.x_axis, uv.matrix2.y_axis);
    let scale = [x.length(), y.length()];
    let rotation = if scale[0] > f32::EPSILON {
        (-x.y).atan2(x.x)
    } else {
        0.0
    };
    Some(format!(
        r#"{{"offset":{},"rotation":{},"scale":{}}}"#,
        list(&uv.translation.to_array()),
        number(rotation),
        list(&scale),
    ))
}

fn use_extension(name: &'static str, used: &mut Vec<&'static str>) {
    if !used.contains(&name) {
        used.push(name);
    }
}

/// Serializes the scene. Returns the JSON and the binary buffer.
pub(super) fn write(
    scene: &ExportScene,
    textures: &[MaterialTextures],
    pngs: &[Vec<u8>],
    store: Store<'_>,
) -> (String, Vec<u8>) {
    let mut buffer = Buffer::default();
    let mut extensions_used: Vec<&'static str> = Vec::new();

    // Meshes: one glTF mesh per (mesh, material) pair, attributes shared.
    let mut gltf_meshes: Vec<String> = Vec::new();
    let mut pairs: HashMap<(usize, usize), usize> = HashMap::new();
    let mut attributes: HashMap<usize, String> = HashMap::new();
    let mut mesh_for = |mesh: usize, material: usize, buffer: &mut Buffer| {
        if let Some(&index) = pairs.get(&(mesh, material)) {
            return index;
        }
        let attrs = attributes
            .entry(mesh)
            .or_insert_with(|| {
                let m = &scene.meshes[mesh];
                let mut attrs = format!(
                    r#""POSITION":{}"#,
                    buffer.floats(&m.positions, "VEC3", true)
                );
                if let Some(n) = &m.normals {
                    let _ = write!(attrs, r#","NORMAL":{}"#, buffer.floats(n, "VEC3", false));
                }
                if let Some(t) = &m.tangents {
                    let _ = write!(attrs, r#","TANGENT":{}"#, buffer.floats(t, "VEC4", false));
                }
                if let Some(uv) = &m.uvs {
                    let _ = write!(
                        attrs,
                        r#","TEXCOORD_0":{}"#,
                        buffer.floats(uv, "VEC2", false)
                    );
                }
                if let Some(c) = &m.colors {
                    let _ = write!(attrs, r#","COLOR_0":{}"#, buffer.floats(c, "VEC4", false));
                }
                let _ = write!(attrs, r#"}},"indices":{}"#, buffer.indices(&m.indices));
                attrs
            })
            .clone();
        gltf_meshes.push(format!(
            r#"{{"primitives":[{{"attributes":{{{attrs},"material":{material},"mode":4}}]}}"#
        ));
        pairs.insert((mesh, material), gltf_meshes.len() - 1);
        gltf_meshes.len() - 1
    };

    // Nodes: objects with their parts as children.
    let mut nodes: Vec<Node> = Vec::new();
    let mut roots: Vec<usize> = Vec::new();
    let mut owner_node: Vec<Option<usize>> = vec![None; scene.owners.len()];
    for item in &scene.items {
        let gltf_mesh = mesh_for(item.mesh, item.material, &mut buffer);
        let owner = &scene.owners[item.owner];
        let parent = *owner_node[item.owner].get_or_insert_with(|| {
            nodes.push(Node {
                name: owner.name.clone(),
                transform: owner.transform,
                ..default()
            });
            roots.push(nodes.len() - 1);
            nodes.len() - 1
        });
        if item.own && nodes[parent].mesh.is_none() {
            nodes[parent].mesh = Some(gltf_mesh);
            continue;
        }
        let parent_matrix = owner.transform.to_matrix();
        if parent_matrix.determinant().abs() > f32::EPSILON {
            let local = parent_matrix.inverse() * item.transform.to_matrix();
            nodes.push(Node {
                name: item.name.clone(),
                transform: Transform::from_matrix(local),
                mesh: Some(gltf_mesh),
                ..default()
            });
            let child = nodes.len() - 1;
            nodes[parent].children.push(child);
        } else {
            // A degenerate parent cannot carry children; keep the part in
            // world space at the root.
            nodes.push(Node {
                name: item.name.clone(),
                transform: item.transform,
                mesh: Some(gltf_mesh),
                ..default()
            });
            roots.push(nodes.len() - 1);
        }
    }
    for (i, camera) in scene.cameras.iter().enumerate() {
        nodes.push(Node {
            name: camera.name.clone(),
            transform: camera.transform,
            camera: Some(i),
            ..default()
        });
        roots.push(nodes.len() - 1);
    }
    for (i, light) in scene.lights.iter().enumerate() {
        nodes.push(Node {
            name: light.name.clone(),
            transform: light.transform,
            light: Some(i),
            ..default()
        });
        roots.push(nodes.len() - 1);
    }
    let node_json: Vec<String> = nodes
        .iter()
        .map(|n| {
            let mut text = format!(r#"{{"name":"{}",{}"#, escape(&n.name), trs(&n.transform));
            if let Some(mesh) = n.mesh {
                let _ = write!(text, r#","mesh":{mesh}"#);
            }
            if let Some(camera) = n.camera {
                let _ = write!(text, r#","camera":{camera}"#);
            }
            if let Some(light) = n.light {
                let _ = write!(
                    text,
                    r#","extensions":{{"KHR_lights_punctual":{{"light":{light}}}}}"#
                );
            }
            if !n.children.is_empty() {
                let children: Vec<String> = n.children.iter().map(usize::to_string).collect();
                let _ = write!(text, r#","children":[{}]"#, children.join(","));
            }
            text.push('}');
            text
        })
        .collect();

    // Materials.
    let empty = MaterialTextures::default();
    let materials: Vec<String> = scene
        .materials
        .iter()
        .enumerate()
        .map(|(i, m)| {
            let t = textures.get(i).unwrap_or(&empty);
            let transform = texture_transform(&m.uv_transform);
            let info = |index: usize, used: &mut Vec<&'static str>| {
                let mut text = format!(r#"{{"index":{index}"#);
                if let Some(tt) = &transform {
                    use_extension("KHR_texture_transform", used);
                    let _ = write!(text, r#","extensions":{{"KHR_texture_transform":{tt}}}"#);
                }
                text.push('}');
                text
            };
            let mut pbr = format!(
                r#""baseColorFactor":{},"metallicFactor":{},"roughnessFactor":{}"#,
                list(&m.base.map(|c| c.clamp(0.0, 1.0))),
                number(m.metallic.clamp(0.0, 1.0)),
                number(m.roughness.clamp(0.0, 1.0)),
            );
            if let Some(index) = t.base {
                let _ = write!(
                    pbr,
                    r#","baseColorTexture":{}"#,
                    info(index, &mut extensions_used)
                );
            }
            if let Some(index) = t.metallic_roughness {
                let _ = write!(
                    pbr,
                    r#","metallicRoughnessTexture":{}"#,
                    info(index, &mut extensions_used)
                );
            }
            let strength = m.emissive.iter().copied().fold(0.0f32, f32::max);
            let emissive = if strength > 1.0 {
                m.emissive.map(|c| c / strength)
            } else {
                m.emissive
            };
            let mut text = format!(
                r#"{{"name":"Material {i}","pbrMetallicRoughness":{{{pbr}}},"emissiveFactor":{}"#,
                list(&emissive)
            );
            if let Some(index) = t.normal {
                let _ = write!(text, r#","normalTexture":{}"#, info(index, &mut extensions_used));
            }
            if let Some(index) = t.occlusion {
                let _ = write!(
                    text,
                    r#","occlusionTexture":{}"#,
                    info(index, &mut extensions_used)
                );
            }
            if let Some(index) = t.emissive {
                let _ = write!(
                    text,
                    r#","emissiveTexture":{}"#,
                    info(index, &mut extensions_used)
                );
            }
            if let Some(cutoff) = m.alpha_cutoff {
                let _ = write!(
                    text,
                    r#","alphaMode":"MASK","alphaCutoff":{}"#,
                    number(cutoff.clamp(0.0, 1.0))
                );
            } else if m.blend {
                text.push_str(r#","alphaMode":"BLEND""#);
            }
            if m.double_sided {
                text.push_str(r#","doubleSided":true"#);
            }
            if strength > 1.0 {
                use_extension("KHR_materials_emissive_strength", &mut extensions_used);
                let _ = write!(
                    text,
                    r#","extensions":{{"KHR_materials_emissive_strength":{{"emissiveStrength":{}}}}}"#,
                    number(strength)
                );
            }
            text.push('}');
            text
        })
        .collect();

    // Images, one texture per image, one repeating sampler.
    let images: Vec<String> = match &store {
        Store::Embedded => pngs
            .iter()
            .map(|png| {
                let view = buffer.view(png, None);
                format!(r#"{{"bufferView":{view},"mimeType":"image/png"}}"#)
            })
            .collect(),
        Store::Files { images, .. } => images
            .iter()
            .map(|uri| format!(r#"{{"uri":"{}","mimeType":"image/png"}}"#, escape(uri)))
            .collect(),
    };
    let texture_json: Vec<String> = (0..images.len())
        .map(|i| format!(r#"{{"sampler":0,"source":{i}}}"#))
        .collect();

    // Cameras and lights.
    let cameras: Vec<String> = scene
        .cameras
        .iter()
        .map(|c| match c.kind {
            CameraKind::Perspective {
                yfov,
                aspect,
                znear,
                zfar,
            } => {
                let znear = znear.max(1e-4);
                let mut text = format!(
                    r#"{{"name":"{}","type":"perspective","perspective":{{"yfov":{},"znear":{}"#,
                    escape(&c.name),
                    number(yfov.clamp(1e-3, std::f32::consts::PI - 1e-3)),
                    number(znear),
                );
                if aspect.is_finite() && aspect > 0.0 {
                    let _ = write!(text, r#","aspectRatio":{}"#, number(aspect));
                }
                if zfar.is_finite() && zfar > znear {
                    let _ = write!(text, r#","zfar":{}"#, number(zfar));
                }
                text.push_str("}}");
                text
            }
            CameraKind::Orthographic {
                xmag,
                ymag,
                znear,
                zfar,
            } => format!(
                r#"{{"name":"{}","type":"orthographic","orthographic":{{"xmag":{},"ymag":{},"znear":{},"zfar":{}}}}}"#,
                escape(&c.name),
                number(xmag.max(1e-4)),
                number(ymag.max(1e-4)),
                number(znear.max(0.0)),
                number(zfar.max(znear.max(0.0) + 1e-3)),
            ),
        })
        .collect();
    let lights: Vec<String> = scene
        .lights
        .iter()
        .map(|l| {
            let mut text = format!(
                r#"{{"name":"{}","color":{},"intensity":{}"#,
                escape(&l.name),
                list(&l.color.map(|c| c.clamp(0.0, 1.0))),
                number(l.intensity.max(0.0)),
            );
            match l.kind {
                LightKind::Directional => text.push_str(r#","type":"directional""#),
                LightKind::Point { range } => {
                    text.push_str(r#","type":"point""#);
                    if range.is_finite() && range > 0.0 {
                        let _ = write!(text, r#","range":{}"#, number(range));
                    }
                }
                LightKind::Spot {
                    range,
                    inner,
                    outer,
                } => {
                    let outer = outer.clamp(1e-3, std::f32::consts::FRAC_PI_2);
                    let inner = inner.clamp(0.0, outer - 1e-4);
                    let _ = write!(
                        text,
                        r#","type":"spot","spot":{{"innerConeAngle":{},"outerConeAngle":{}}}"#,
                        number(inner),
                        number(outer)
                    );
                    if range.is_finite() && range > 0.0 {
                        let _ = write!(text, r#","range":{}"#, number(range));
                    }
                }
            }
            text.push('}');
            text
        })
        .collect();
    if !lights.is_empty() {
        use_extension("KHR_lights_punctual", &mut extensions_used);
    }

    let root_list: Vec<String> = roots.iter().map(usize::to_string).collect();
    let mut json = format!(
        r#"{{"asset":{{"version":"2.0","generator":"TECTA {}"}},"scene":0,"scenes":[{{"name":"TECTA","nodes":[{}]}}],"nodes":[{}],"meshes":[{}],"materials":[{}]"#,
        env!("CARGO_PKG_VERSION"),
        root_list.join(","),
        node_json.join(","),
        gltf_meshes.join(","),
        materials.join(","),
    );
    if !images.is_empty() {
        let _ = write!(
            json,
            r#","textures":[{}],"images":[{}],"samplers":[{{"magFilter":9729,"minFilter":9987,"wrapS":10497,"wrapT":10497}}]"#,
            texture_json.join(","),
            images.join(","),
        );
    }
    if !cameras.is_empty() {
        let _ = write!(json, r#","cameras":[{}]"#, cameras.join(","));
    }
    let byte_length = buffer.bin.len().next_multiple_of(4);
    let buffer_uri = match &store {
        Store::Embedded => String::new(),
        Store::Files { bin, .. } => format!(r#","uri":"{}""#, escape(bin)),
    };
    let _ = write!(
        json,
        r#","accessors":[{}],"bufferViews":[{}],"buffers":[{{"byteLength":{byte_length}{buffer_uri}}}]"#,
        buffer.accessors.join(","),
        buffer.views.join(","),
    );
    if !extensions_used.is_empty() {
        let used: Vec<String> = extensions_used
            .iter()
            .map(|e| format!(r#""{e}""#))
            .collect();
        let _ = write!(json, r#","extensionsUsed":[{}]"#, used.join(","));
    }
    if !lights.is_empty() {
        let _ = write!(
            json,
            r#","extensions":{{"KHR_lights_punctual":{{"lights":[{}]}}}}"#,
            lights.join(",")
        );
    }
    json.push('}');
    let mut bin = buffer.bin;
    bin.resize(byte_length, 0);
    (json, bin)
}

/// Packs JSON and binary buffer into a GLB container.
pub(super) fn glb(json: String, bin: Vec<u8>) -> Vec<u8> {
    let mut json = json.into_bytes();
    while !json.len().is_multiple_of(4) {
        json.push(b' ');
    }
    let mut bin = bin;
    while !bin.len().is_multiple_of(4) {
        bin.push(0);
    }
    let total = 12 + 8 + json.len() + 8 + bin.len();
    let mut out = Vec::with_capacity(total);
    out.extend_from_slice(b"glTF");
    out.extend_from_slice(&2u32.to_le_bytes());
    out.extend_from_slice(&(total as u32).to_le_bytes());
    out.extend_from_slice(&(json.len() as u32).to_le_bytes());
    out.extend_from_slice(b"JSON");
    out.extend_from_slice(&json);
    out.extend_from_slice(&(bin.len() as u32).to_le_bytes());
    out.extend_from_slice(b"BIN\0");
    out.extend_from_slice(&bin);
    out
}

#[cfg(test)]
mod tests {
    use super::super::{CameraItem, Item, LightItem, MaterialFactors, MeshArrays, Owner};
    use super::*;
    use bevy::gltf::gltf::{Gltf, camera::Projection as GltfProjection, khr_lights_punctual};

    fn cube() -> MeshArrays {
        let mesh = Mesh::from(Cuboid::new(1.0, 1.0, 1.0));
        MeshArrays::from_mesh(&mesh).expect("triangle mesh")
    }

    fn chunk(bytes: &[u8], at: usize) -> (u32, &[u8], &[u8]) {
        let len = u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
        let kind = &bytes[at + 4..at + 8];
        (len, kind, &bytes[at + 8..at + 8 + len as usize])
    }

    /// A wall with a part, a floor sharing the cube mesh, a camera and a
    /// light, with one textured, tiled, HDR-emissive material.
    fn scene() -> ExportScene {
        ExportScene {
            meshes: vec![cube()],
            materials: vec![
                MaterialFactors {
                    emissive: [4.0, 2.0, 0.0],
                    uv_transform: Affine2::from_scale_angle_translation(
                        Vec2::splat(2.0),
                        0.5,
                        Vec2::new(0.25, 0.0),
                    ),
                    alpha_cutoff: Some(0.4),
                    ..default()
                },
                MaterialFactors::default(),
            ],
            maps: Vec::new(),
            owners: vec![
                Owner {
                    name: "A \"quoted\" wall".into(),
                    transform: Transform::from_xyz(1.0, 2.0, 3.0)
                        .with_rotation(Quat::from_rotation_y(0.5)),
                },
                Owner {
                    name: "Floor".into(),
                    transform: Transform::default(),
                },
            ],
            items: vec![
                Item {
                    name: "A \"quoted\" wall".into(),
                    transform: Transform::from_xyz(1.0, 2.0, 3.0)
                        .with_rotation(Quat::from_rotation_y(0.5)),
                    mesh: 0,
                    material: 0,
                    owner: 0,
                    own: true,
                },
                Item {
                    name: "Detail".into(),
                    transform: Transform::from_xyz(1.0, 3.0, 3.0)
                        .with_rotation(Quat::from_rotation_y(0.5)),
                    mesh: 0,
                    material: 1,
                    owner: 0,
                    own: false,
                },
                Item {
                    name: "Floor".into(),
                    transform: Transform::default(),
                    mesh: 0,
                    material: 0,
                    owner: 1,
                    own: true,
                },
            ],
            lights: vec![
                LightItem {
                    name: "Sun".into(),
                    transform: Transform::default(),
                    color: [1.0; 3],
                    intensity: 8000.0,
                    kind: LightKind::Directional,
                },
                LightItem {
                    name: "Spot".into(),
                    transform: Transform::from_xyz(0.0, 3.0, 0.0),
                    color: [1.0, 0.5, 0.2],
                    intensity: 100.0,
                    kind: LightKind::Spot {
                        range: 10.0,
                        inner: 0.4,
                        outer: 0.4,
                    },
                },
            ],
            cameras: vec![CameraItem {
                name: "Camera".into(),
                transform: Transform::from_xyz(0.0, 1.6, 5.0),
                kind: CameraKind::Perspective {
                    yfov: 0.8,
                    aspect: 1.5,
                    znear: 0.1,
                    zfar: f32::INFINITY,
                },
            }],
        }
    }

    fn png() -> Vec<u8> {
        let image = Image::new_fill(
            bevy::render::render_resource::Extent3d {
                width: 1,
                height: 1,
                depth_or_array_layers: 1,
            },
            bevy::render::render_resource::TextureDimension::D2,
            &[255, 0, 0, 255],
            bevy::render::render_resource::TextureFormat::Rgba8UnormSrgb,
            bevy::asset::RenderAssetUsages::default(),
        );
        super::super::encode_png(&image, super::super::Channel::All).unwrap()
    }

    #[test]
    fn glb_layout_is_valid() {
        let (json, bin) = write(&scene(), &[], &[], Store::Embedded);
        let bytes = glb(json, bin);
        assert_eq!(&bytes[0..4], b"glTF");
        assert_eq!(
            u32::from_le_bytes(bytes[8..12].try_into().unwrap()) as usize,
            bytes.len()
        );
        let (json_len, kind, json) = chunk(&bytes, 12);
        assert_eq!(kind, b"JSON");
        assert_eq!(json_len % 4, 0);
        let text = std::str::from_utf8(json).unwrap();
        assert!(text.contains(r#"A \"quoted\" wall"#));
        let (bin_len, kind, _) = chunk(&bytes, 20 + json_len as usize);
        assert_eq!(kind, b"BIN\0");
        assert_eq!(bin_len % 4, 0);
    }

    #[test]
    fn independent_parser_reads_hierarchy_materials_cameras_and_lights() {
        let textures = [MaterialTextures {
            base: Some(0),
            normal: Some(0),
            metallic_roughness: Some(0),
            occlusion: Some(0),
            emissive: Some(0),
        }];
        let (json, bin) = write(&scene(), &textures, &[png()], Store::Embedded);
        let doc = Gltf::from_slice(&glb(json, bin)).expect("valid glTF");

        // Roots: two objects, a camera, two lights. The part is a child.
        let root: Vec<_> = doc.scenes().next().unwrap().nodes().collect();
        assert_eq!(root.len(), 5);
        let wall = &root[0];
        assert_eq!(wall.name(), Some("A \"quoted\" wall"));
        let children: Vec<_> = wall.children().collect();
        assert_eq!(children.len(), 1);
        // The child's local transform is relative to the wall.
        let (t, r, _) = children[0].transform().decomposed();
        assert!((Vec3::from_array(t) - Vec3::Y).length() < 1e-5, "{t:?}");
        assert!(Quat::from_array(r).angle_between(Quat::IDENTITY) < 1e-5);

        // The cube is shared: one mesh per (mesh, material) pair, so the
        // wall and floor (same material) share one glTF mesh.
        assert_eq!(doc.meshes().count(), 2);
        assert_eq!(
            wall.mesh().unwrap().index(),
            root[1].mesh().unwrap().index()
        );

        let material = doc.materials().next().unwrap();
        let pbr = material.pbr_metallic_roughness();
        let base = pbr.base_color_texture().expect("base colour texture");
        let tt = base.texture_transform().expect("texture transform");
        assert!((tt.scale()[0] - 2.0).abs() < 1e-5);
        // glTF rotates the other way from Bevy's UV transform; Bevy's own
        // loader negates it back, so 0.5 here reads as -0.5 in glTF.
        assert!((tt.rotation() + 0.5).abs() < 1e-5);
        assert!((tt.offset()[0] - 0.25).abs() < 1e-5);
        assert!(pbr.metallic_roughness_texture().is_some());
        assert!(material.normal_texture().is_some());
        assert!(material.occlusion_texture().is_some());
        assert!(material.emissive_texture().is_some());
        assert_eq!(material.emissive_strength(), Some(4.0));
        assert_eq!(material.emissive_factor(), [1.0, 0.5, 0.0]);
        assert_eq!(
            material.alpha_mode(),
            bevy::gltf::gltf::material::AlphaMode::Mask
        );
        assert_eq!(doc.textures().count(), 1);

        let camera = root[2].camera().expect("camera node");
        let GltfProjection::Perspective(p) = camera.projection() else {
            panic!("perspective camera expected");
        };
        assert_eq!(p.yfov(), 0.8);
        assert_eq!(p.zfar(), None);

        let lights: Vec<_> = doc.lights().unwrap().collect();
        assert_eq!(lights.len(), 2);
        assert!(matches!(
            lights[0].kind(),
            khr_lights_punctual::Kind::Directional
        ));
        let khr_lights_punctual::Kind::Spot {
            inner_cone_angle,
            outer_cone_angle,
        } = lights[1].kind()
        else {
            panic!("spot light expected");
        };
        // Equal cone angles are made valid: inner < outer.
        assert!(inner_cone_angle < outer_cone_angle);
        assert_eq!(root[4].light().unwrap().index(), 1);
    }

    #[test]
    fn external_files_are_referenced_by_uri() {
        let uris = ["s_textures/t0.png".to_string()];
        let textures = [MaterialTextures {
            base: Some(0),
            ..default()
        }];
        let (json, bin) = write(
            &scene(),
            &textures,
            &[png()],
            Store::Files {
                bin: "s.bin",
                images: &uris,
            },
        );
        let doc = Gltf::from_slice(json.as_bytes()).expect("valid glTF");
        assert!(doc.blob.is_none());
        let buffer = doc.buffers().next().unwrap();
        assert_eq!(buffer.length(), bin.len());
        assert!(matches!(
            buffer.source(),
            bevy::gltf::gltf::buffer::Source::Uri("s.bin")
        ));
        assert!(matches!(
            doc.images().next().unwrap().source(),
            bevy::gltf::gltf::image::Source::Uri {
                uri: "s_textures/t0.png",
                ..
            }
        ));
    }

    #[test]
    fn numbers_are_json() {
        assert_eq!(number(1.0), "1.0");
        assert_eq!(number(f32::NAN), "0.0");
        assert_eq!(number(0.25), "0.25");
    }
}
