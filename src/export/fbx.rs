//! Binary FBX 7.4 export, written by hand (no FBX SDK or extra crates).
//!
//! Units are metres (`UnitScaleFactor = 100`, FBX's centimetre base), axes
//! Y up and right-handed, matching the editor. Each scene object is a
//! `Null` model with its world transform; its own mesh and its parts are
//! `Mesh` child models with local transforms. Geometry is shared between
//! models using the same mesh. Materials are Phong surfaces (diffuse,
//! emissive, opacity, shininess from roughness) shared by connection, with
//! diffuse, normal and emissive textures referenced by relative path to
//! PNGs written next to the file. Cameras and lights are models with
//! camera and light attributes, rotated from FBX's default view axes.

use std::collections::HashMap;

use bevy::math::{Affine2, EulerRot};
use bevy::prelude::*;

use super::{CameraKind, ExportScene, LightKind, MaterialTextures, MeshArrays};

/// One property of an FBX node record.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Prop {
    I32(i32),
    I64(i64),
    F64(f64),
    Str(String),
    /// A name in FBX's `Name\0\x01Class` form.
    Name(String, &'static str),
    I32s(Vec<i32>),
    F64s(Vec<f64>),
}

/// An FBX node record.
#[derive(Clone, Debug, Default)]
pub(super) struct Node {
    pub name: &'static str,
    pub props: Vec<Prop>,
    pub children: Vec<Node>,
}

impl Node {
    fn new(name: &'static str, props: Vec<Prop>) -> Self {
        Self {
            name,
            props,
            children: Vec::new(),
        }
    }

    fn with(mut self, child: Node) -> Self {
        self.children.push(child);
        self
    }
}

fn prop_bytes(prop: &Prop, out: &mut Vec<u8>) {
    let string = |out: &mut Vec<u8>, bytes: &[u8]| {
        out.push(b'S');
        out.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
        out.extend_from_slice(bytes);
    };
    match prop {
        Prop::I32(v) => {
            out.push(b'I');
            out.extend_from_slice(&v.to_le_bytes());
        }
        Prop::I64(v) => {
            out.push(b'L');
            out.extend_from_slice(&v.to_le_bytes());
        }
        Prop::F64(v) => {
            out.push(b'D');
            out.extend_from_slice(&v.to_le_bytes());
        }
        Prop::Str(s) => string(out, s.as_bytes()),
        Prop::Name(name, class) => {
            let mut bytes = name.as_bytes().to_vec();
            bytes.extend_from_slice(b"\x00\x01");
            bytes.extend_from_slice(class.as_bytes());
            string(out, &bytes);
        }
        Prop::I32s(values) => {
            out.push(b'i');
            out.extend_from_slice(&(values.len() as u32).to_le_bytes());
            out.extend_from_slice(&0u32.to_le_bytes());
            out.extend_from_slice(&((values.len() * 4) as u32).to_le_bytes());
            for v in values {
                out.extend_from_slice(&v.to_le_bytes());
            }
        }
        Prop::F64s(values) => {
            out.push(b'd');
            out.extend_from_slice(&(values.len() as u32).to_le_bytes());
            out.extend_from_slice(&0u32.to_le_bytes());
            out.extend_from_slice(&((values.len() * 8) as u32).to_le_bytes());
            for v in values {
                out.extend_from_slice(&v.to_le_bytes());
            }
        }
    }
}

/// Writes a node record at `out.len()` (absolute offsets, as FBX needs).
fn node_bytes(node: &Node, out: &mut Vec<u8>) {
    let start = out.len();
    out.extend_from_slice(&[0; 12]);
    out.push(node.name.len() as u8);
    out.extend_from_slice(node.name.as_bytes());
    let props_start = out.len();
    for prop in &node.props {
        prop_bytes(prop, out);
    }
    let props_len = out.len() - props_start;
    // Like the FBX SDK, end a node with a null record when it has children
    // or no properties.
    if !node.children.is_empty() || node.props.is_empty() {
        for child in &node.children {
            node_bytes(child, out);
        }
        out.extend_from_slice(&[0; 13]);
    }
    let end = out.len() as u32;
    out[start..start + 4].copy_from_slice(&end.to_le_bytes());
    out[start + 4..start + 8].copy_from_slice(&(node.props.len() as u32).to_le_bytes());
    out[start + 8..start + 12].copy_from_slice(&(props_len as u32).to_le_bytes());
}

const VERSION: u32 = 7400;

/// Serializes top-level nodes as a binary FBX file.
pub(super) fn encode(nodes: &[Node]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(b"Kaydara FBX Binary  \x00\x1a\x00");
    out.extend_from_slice(&VERSION.to_le_bytes());
    for node in nodes {
        node_bytes(node, &mut out);
    }
    out.extend_from_slice(&[0; 13]);
    // Footer, as written by the FBX SDK.
    out.extend_from_slice(&[
        0xfa, 0xbc, 0xab, 0x09, 0xd0, 0xc8, 0xd4, 0x66, 0xb1, 0x76, 0xfb, 0x83, 0x1c, 0xf7, 0x26,
        0x7e,
    ]);
    out.extend_from_slice(&[0; 4]);
    let pad = match out.len() % 16 {
        0 => 16,
        r => 16 - r,
    };
    out.extend(std::iter::repeat_n(0u8, pad));
    out.extend_from_slice(&VERSION.to_le_bytes());
    out.extend_from_slice(&[0; 120]);
    out.extend_from_slice(&[
        0xf8, 0x5a, 0x8c, 0x6a, 0xde, 0xf5, 0xd9, 0x7e, 0xec, 0xe9, 0x0c, 0xe3, 0x75, 0x8f, 0x29,
        0x0b,
    ]);
    out
}

/// `P: "name", "type", "label", "flags", values...` in a `Properties70`.
fn p(name: &str, ty: &str, label: &str, values: Vec<Prop>) -> Node {
    let mut props = vec![
        Prop::Str(name.into()),
        Prop::Str(ty.into()),
        Prop::Str(label.into()),
        Prop::Str(if ty.starts_with("Lcl") {
            "A".into()
        } else {
            String::new()
        }),
    ];
    props.extend(values);
    Node::new("P", props)
}

fn p_vec(name: &str, ty: &str, label: &str, v: [f64; 3]) -> Node {
    p(name, ty, label, v.iter().map(|x| Prop::F64(*x)).collect())
}

fn p_f(name: &str, v: f64) -> Node {
    p(name, "double", "Number", vec![Prop::F64(v)])
}

fn p_i(name: &str, v: i32) -> Node {
    p(name, "int", "Integer", vec![Prop::I32(v)])
}

fn properties(list: Vec<Node>) -> Node {
    Node {
        name: "Properties70",
        props: Vec::new(),
        children: list,
    }
}

/// `Lcl Translation`, `Lcl Rotation` (XYZ Euler degrees) and `Lcl Scaling`.
fn transform_props(t: &Transform) -> Vec<Node> {
    // FBX's default XYZ order composes as Rz * Ry * Rx.
    let (z, y, x) = t.rotation.normalize().to_euler(EulerRot::ZYX);
    let f = |v: Vec3| v.to_array().map(f64::from);
    vec![
        p_vec("Lcl Translation", "Lcl Translation", "", f(t.translation)),
        p_vec(
            "Lcl Rotation",
            "Lcl Rotation",
            "",
            [x, y, z].map(|a| f64::from(a.to_degrees())),
        ),
        p_vec("Lcl Scaling", "Lcl Scaling", "", f(t.scale)),
    ]
}

fn model(id: i64, name: &str, kind: &'static str, transform: &Transform) -> Node {
    let mut list = transform_props(transform);
    list.push(p_i("DefaultAttributeIndex", 0));
    Node::new(
        "Model",
        vec![
            Prop::I64(id),
            Prop::Name(name.into(), "Model"),
            Prop::Str(kind.into()),
        ],
    )
    .with(Node::new("Version", vec![Prop::I32(232)]))
    .with(properties(list))
    .with(Node::new("Culling", vec![Prop::Str("CullingOff".into())]))
}

/// A mesh's geometry, with `uv_transform` baked into its texture
/// coordinates.
fn geometry(id: i64, name: &str, mesh: &MeshArrays, uv_transform: Affine2) -> Node {
    let triangles = mesh.indices.len() / 3;
    let vertices: Vec<f64> = mesh
        .positions
        .iter()
        .flat_map(|p| p.map(f64::from))
        .collect();
    // The last index of each polygon is stored as `-(i + 1)`.
    let polygon: Vec<i32> = mesh.indices[..triangles * 3]
        .iter()
        .enumerate()
        .map(|(k, &i)| {
            if k % 3 == 2 {
                -(i as i32) - 1
            } else {
                i as i32
            }
        })
        .collect();
    let mut node = Node::new(
        "Geometry",
        vec![
            Prop::I64(id),
            Prop::Name(name.into(), "Geometry"),
            Prop::Str("Mesh".into()),
        ],
    )
    .with(Node::new("GeometryVersion", vec![Prop::I32(124)]))
    .with(Node::new("Vertices", vec![Prop::F64s(vertices)]))
    .with(Node::new("PolygonVertexIndex", vec![Prop::I32s(polygon)]));
    let mut layer =
        Node::new("Layer", vec![Prop::I32(0)]).with(Node::new("Version", vec![Prop::I32(100)]));
    let element = |ty: &str| {
        Node::new("LayerElement", vec![])
            .with(Node::new("Type", vec![Prop::Str(ty.into())]))
            .with(Node::new("TypedIndex", vec![Prop::I32(0)]))
    };
    if let Some(normals) = &mesh.normals {
        let values: Vec<f64> = normals.iter().flat_map(|n| n.map(f64::from)).collect();
        node = node.with(
            Node::new("LayerElementNormal", vec![Prop::I32(0)])
                .with(Node::new("Version", vec![Prop::I32(101)]))
                .with(Node::new("Name", vec![Prop::Str(String::new())]))
                .with(Node::new(
                    "MappingInformationType",
                    vec![Prop::Str("ByVertice".into())],
                ))
                .with(Node::new(
                    "ReferenceInformationType",
                    vec![Prop::Str("Direct".into())],
                ))
                .with(Node::new("Normals", vec![Prop::F64s(values)])),
        );
        layer = layer.with(element("LayerElementNormal"));
    }
    if let Some(uvs) = &mesh.uvs {
        // FBX UVs have their origin at the bottom left.
        let values: Vec<f64> = uvs
            .iter()
            .map(|uv| uv_transform.transform_point2(Vec2::from(*uv)))
            .flat_map(|uv| [f64::from(uv.x), f64::from(1.0 - uv.y)])
            .collect();
        let index: Vec<i32> = (0..uvs.len() as i32).collect();
        node = node.with(
            Node::new("LayerElementUV", vec![Prop::I32(0)])
                .with(Node::new("Version", vec![Prop::I32(101)]))
                .with(Node::new("Name", vec![Prop::Str("UVMap".into())]))
                .with(Node::new(
                    "MappingInformationType",
                    vec![Prop::Str("ByVertice".into())],
                ))
                .with(Node::new(
                    "ReferenceInformationType",
                    vec![Prop::Str("IndexToDirect".into())],
                ))
                .with(Node::new("UV", vec![Prop::F64s(values)]))
                .with(Node::new("UVIndex", vec![Prop::I32s(index)])),
        );
        layer = layer.with(element("LayerElementUV"));
    }
    node = node.with(
        Node::new("LayerElementMaterial", vec![Prop::I32(0)])
            .with(Node::new("Version", vec![Prop::I32(101)]))
            .with(Node::new("Name", vec![Prop::Str(String::new())]))
            .with(Node::new(
                "MappingInformationType",
                vec![Prop::Str("AllSame".into())],
            ))
            .with(Node::new(
                "ReferenceInformationType",
                vec![Prop::Str("IndexToDirect".into())],
            ))
            .with(Node::new("Materials", vec![Prop::I32s(vec![0])])),
    );
    layer = layer.with(element("LayerElementMaterial"));
    node.with(layer)
}

/// Linear to sRGB for FBX's display-referred colours.
fn srgb(c: [f32; 3]) -> [f64; 3] {
    let s = Color::linear_rgb(c[0], c[1], c[2]).to_srgba();
    [s.red, s.green, s.blue].map(|v| f64::from(v.clamp(0.0, 1.0)))
}

fn texture_node(id: i64, name: &str, file: &str) -> Node {
    Node::new(
        "Texture",
        vec![
            Prop::I64(id),
            Prop::Name(name.into(), "Texture"),
            Prop::Str(String::new()),
        ],
    )
    .with(Node::new(
        "Type",
        vec![Prop::Str("TextureVideoClip".into())],
    ))
    .with(Node::new("Version", vec![Prop::I32(202)]))
    .with(Node::new(
        "TextureName",
        vec![Prop::Name(name.into(), "Texture")],
    ))
    .with(Node::new("Media", vec![Prop::Name(name.into(), "Video")]))
    .with(Node::new("FileName", vec![Prop::Str(file.into())]))
    .with(Node::new("RelativeFilename", vec![Prop::Str(file.into())]))
}

fn video_node(id: i64, name: &str, file: &str) -> Node {
    Node::new(
        "Video",
        vec![
            Prop::I64(id),
            Prop::Name(name.into(), "Video"),
            Prop::Str("Clip".into()),
        ],
    )
    .with(Node::new("Type", vec![Prop::Str("Clip".into())]))
    .with(properties(vec![p(
        "Path",
        "KString",
        "XRefUrl",
        vec![Prop::Str(file.into())],
    )]))
    .with(Node::new("UseMipMap", vec![Prop::I32(0)]))
    .with(Node::new("Filename", vec![Prop::Str(file.into())]))
    .with(Node::new("RelativeFilename", vec![Prop::Str(file.into())]))
}

fn connect(kind: &str, child: i64, parent: i64, property: Option<&str>) -> Node {
    let mut props = vec![Prop::Str(kind.into()), Prop::I64(child), Prop::I64(parent)];
    if let Some(property) = property {
        props.push(Prop::Str(property.into()));
    }
    Node::new("C", props)
}

/// Builds the FBX document. `images` are texture file paths relative to the
/// FBX file, by image index.
pub(super) fn document(
    scene: &ExportScene,
    textures: &[MaterialTextures],
    images: &[String],
) -> Vec<Node> {
    let mut next_id = 1_000_000i64;
    let mut id = || {
        next_id += 1;
        next_id
    };
    let mut objects = Node::new("Objects", vec![]);
    let mut connections = Node::new("Connections", vec![]);
    let mut counts: HashMap<&'static str, usize> = HashMap::new();
    let mut count = |kind: &'static str| *counts.entry(kind).or_insert(0) += 1;

    // Materials and their textures.
    let empty = MaterialTextures::default();
    let mut material_ids = Vec::new();
    let mut texture_ids: HashMap<usize, i64> = HashMap::new();
    for (i, m) in scene.materials.iter().enumerate() {
        let mid = id();
        material_ids.push(mid);
        let shininess = (1.0 - f64::from(m.roughness.clamp(0.0, 1.0))).powi(2) * 100.0;
        let opacity = if m.blend || m.alpha_cutoff.is_some() {
            f64::from(m.base[3].clamp(0.0, 1.0))
        } else {
            1.0
        };
        objects.children.push(
            Node::new(
                "Material",
                vec![
                    Prop::I64(mid),
                    Prop::Name(format!("Material_{i}"), "Material"),
                    Prop::Str(String::new()),
                ],
            )
            .with(Node::new("Version", vec![Prop::I32(102)]))
            .with(Node::new("ShadingModel", vec![Prop::Str("phong".into())]))
            .with(Node::new("MultiLayer", vec![Prop::I32(0)]))
            .with(properties(vec![
                p_vec(
                    "DiffuseColor",
                    "Color",
                    "",
                    srgb([m.base[0], m.base[1], m.base[2]]),
                ),
                p_f("DiffuseFactor", 1.0),
                p_vec("EmissiveColor", "Color", "", srgb(m.emissive)),
                p_f("EmissiveFactor", 1.0),
                p_vec(
                    "SpecularColor",
                    "Color",
                    "",
                    [0.04 + 0.96 * f64::from(m.metallic.clamp(0.0, 1.0)); 3],
                ),
                p_f("Shininess", shininess),
                p_f("ShininessExponent", shininess),
                p_f("Opacity", opacity),
                p_f("TransparencyFactor", 1.0 - opacity),
            ])),
        );
        count("Material");
        let t = textures.get(i).unwrap_or(&empty);
        for (image, property) in [
            (t.base, "DiffuseColor"),
            (t.normal, "NormalMap"),
            (t.emissive, "EmissiveColor"),
        ] {
            let Some(image) = image.filter(|&k| k < images.len()) else {
                continue;
            };
            let tid = *texture_ids.entry(image).or_insert_with(|| {
                let tid = id();
                let vid = id();
                let name = format!("Texture_{image}");
                objects
                    .children
                    .push(texture_node(tid, &name, &images[image]));
                objects
                    .children
                    .push(video_node(vid, &format!("Video_{image}"), &images[image]));
                connections.children.push(connect("OO", vid, tid, None));
                count("Texture");
                count("Video");
                tid
            });
            connections
                .children
                .push(connect("OP", tid, mid, Some(property)));
        }
    }

    // Shared geometry, then objects with their mesh models. Geometry is
    // shared per mesh, or per mesh and material when the material moves
    // its texture coordinates.
    let mut geometry_ids: HashMap<(usize, Option<usize>), i64> = HashMap::new();
    for (o, owner) in scene.owners.iter().enumerate() {
        let items: Vec<_> = scene.items.iter().filter(|i| i.owner == o).collect();
        if items.is_empty() {
            continue;
        }
        let oid = id();
        objects
            .children
            .push(model(oid, &owner.name, "Null", &owner.transform));
        connections.children.push(connect("OO", oid, 0, None));
        count("Model");
        let parent = owner.transform.to_matrix();
        let invertible = parent.determinant().abs() > f32::EPSILON;
        for item in items {
            let local = if item.own {
                Transform::IDENTITY
            } else if invertible {
                Transform::from_matrix(parent.inverse() * item.transform.to_matrix())
            } else {
                item.transform
            };
            let uv_transform = scene.materials[item.material].uv_transform;
            let key = (
                item.mesh,
                (uv_transform != Affine2::IDENTITY).then_some(item.material),
            );
            let name = if item.own {
                format!("{} Mesh", owner.name)
            } else {
                item.name.clone()
            };
            let gid = *geometry_ids.entry(key).or_insert_with(|| {
                let gid = id();
                objects
                    .children
                    .push(geometry(gid, &name, &scene.meshes[item.mesh], uv_transform));
                count("Geometry");
                gid
            });
            let mid = id();
            objects.children.push(model(mid, &name, "Mesh", &local));
            count("Model");
            connections.children.push(connect("OO", mid, oid, None));
            connections.children.push(connect("OO", gid, mid, None));
            connections
                .children
                .push(connect("OO", material_ids[item.material], mid, None));
        }
    }

    // Cameras look along +X and lights along -Y in FBX; rotate from the
    // editor's -Z.
    let camera_fix = Quat::from_rotation_y(std::f32::consts::FRAC_PI_2);
    let light_fix = Quat::from_rotation_x(std::f32::consts::FRAC_PI_2);
    for camera in &scene.cameras {
        let aid = id();
        let mid = id();
        let mut props = Vec::new();
        let (near, far) = match camera.kind {
            CameraKind::Perspective {
                yfov,
                aspect,
                znear,
                zfar,
            } => {
                let aspect = if aspect.is_finite() && aspect > 0.0 {
                    aspect
                } else {
                    1.5
                };
                // 36 x 24 mm film gate, expressed in inches.
                let height_in = 24.0 / 25.4;
                props.push(p_f("FilmHeight", height_in));
                props.push(p_f("FilmWidth", height_in * f64::from(aspect)));
                props.push(p_f(
                    "FocalLength",
                    12.0 / f64::from((yfov.clamp(1e-3, 3.1) * 0.5).tan()),
                ));
                props.push(p_i("ApertureMode", 3));
                let xfov = 2.0 * ((yfov * 0.5).tan() * aspect).atan();
                props.push(p_f("FieldOfView", f64::from(xfov.to_degrees())));
                props.push(p_f("FieldOfViewX", f64::from(xfov.to_degrees())));
                props.push(p_f("FieldOfViewY", f64::from(yfov.to_degrees())));
                props.push(p_i("CameraProjectionType", 0));
                (znear, if zfar.is_finite() { zfar } else { 1.0e6 })
            }
            CameraKind::Orthographic {
                ymag, znear, zfar, ..
            } => {
                props.push(p_i("CameraProjectionType", 1));
                props.push(p_f("OrthoZoom", f64::from(ymag)));
                (znear, zfar)
            }
        };
        // Clip planes in centimetres, FBX's base unit.
        props.push(p_f("NearPlane", f64::from(near.max(1e-4)) * 100.0));
        props.push(p_f("FarPlane", f64::from(far.max(near + 1e-3)) * 100.0));
        objects.children.push(
            Node::new(
                "NodeAttribute",
                vec![
                    Prop::I64(aid),
                    Prop::Name(camera.name.clone(), "NodeAttribute"),
                    Prop::Str("Camera".into()),
                ],
            )
            .with(Node::new("TypeFlags", vec![Prop::Str("Camera".into())]))
            .with(Node::new("GeometryVersion", vec![Prop::I32(124)]))
            .with(properties(props)),
        );
        let mut t = camera.transform;
        t.rotation *= camera_fix;
        objects
            .children
            .push(model(mid, &camera.name, "Camera", &t));
        connections.children.push(connect("OO", mid, 0, None));
        connections.children.push(connect("OO", aid, mid, None));
        count("NodeAttribute");
        count("Model");
    }
    for light in &scene.lights {
        let aid = id();
        let mid = id();
        let (kind, extra) = match light.kind {
            LightKind::Point { .. } => (0, Vec::new()),
            LightKind::Directional => (1, Vec::new()),
            LightKind::Spot { inner, outer, .. } => (
                2,
                vec![
                    p_f("InnerAngle", f64::from(inner.to_degrees() * 2.0)),
                    p_f("OuterAngle", f64::from(outer.to_degrees() * 2.0)),
                ],
            ),
        };
        let mut props = vec![
            p_i("LightType", kind),
            p_vec(
                "Color",
                "Color",
                "",
                light.color.map(|c| f64::from(c.clamp(0.0, 1.0))),
            ),
            // FBX intensity is a percentage: readers divide by 100, which
            // gives back lux (directional) or candela (point and spot).
            p_f("Intensity", f64::from(light.intensity.max(0.0)) * 100.0),
            p_i("CastShadows", 1),
        ];
        props.extend(extra);
        objects.children.push(
            Node::new(
                "NodeAttribute",
                vec![
                    Prop::I64(aid),
                    Prop::Name(light.name.clone(), "NodeAttribute"),
                    Prop::Str("Light".into()),
                ],
            )
            .with(Node::new("TypeFlags", vec![Prop::Str("Light".into())]))
            .with(Node::new("GeometryVersion", vec![Prop::I32(124)]))
            .with(properties(props)),
        );
        let mut t = light.transform;
        t.rotation *= light_fix;
        objects.children.push(model(mid, &light.name, "Light", &t));
        connections.children.push(connect("OO", mid, 0, None));
        connections.children.push(connect("OO", aid, mid, None));
        count("NodeAttribute");
        count("Model");
    }

    let header = Node::new("FBXHeaderExtension", vec![])
        .with(Node::new("FBXHeaderVersion", vec![Prop::I32(1003)]))
        .with(Node::new("FBXVersion", vec![Prop::I32(VERSION as i32)]))
        .with(Node::new("EncryptionType", vec![Prop::I32(0)]))
        .with(Node::new(
            "Creator",
            vec![Prop::Str(format!("TECTA {}", env!("CARGO_PKG_VERSION")))],
        ));
    let global = Node::new("GlobalSettings", vec![])
        .with(Node::new("Version", vec![Prop::I32(1000)]))
        .with(properties(vec![
            p_i("UpAxis", 1),
            p_i("UpAxisSign", 1),
            p_i("FrontAxis", 2),
            p_i("FrontAxisSign", 1),
            p_i("CoordAxis", 0),
            p_i("CoordAxisSign", 1),
            p_i("OriginalUpAxis", 1),
            p_i("OriginalUpAxisSign", 1),
            // FBX's base unit is the centimetre: 100 = metres.
            p_f("UnitScaleFactor", 100.0),
            p_f("OriginalUnitScaleFactor", 100.0),
        ]));
    let mut definitions = Node::new("Definitions", vec![])
        .with(Node::new("Version", vec![Prop::I32(100)]))
        .with(Node::new(
            "Count",
            vec![Prop::I32(counts.values().sum::<usize>() as i32 + 1)],
        ))
        .with(
            Node::new("ObjectType", vec![Prop::Str("GlobalSettings".into())])
                .with(Node::new("Count", vec![Prop::I32(1)])),
        );
    let mut kinds: Vec<_> = counts.into_iter().collect();
    kinds.sort();
    for (kind, n) in kinds {
        definitions = definitions.with(
            Node::new("ObjectType", vec![Prop::Str(kind.into())])
                .with(Node::new("Count", vec![Prop::I32(n as i32)])),
        );
    }
    let documents = Node::new("Documents", vec![])
        .with(Node::new("Count", vec![Prop::I32(1)]))
        .with(
            Node::new(
                "Document",
                vec![
                    Prop::I64(1),
                    Prop::Str("Scene".into()),
                    Prop::Str("Scene".into()),
                ],
            )
            .with(Node::new("RootNode", vec![Prop::I64(0)])),
        );
    vec![
        header,
        global,
        documents,
        Node::new("References", vec![]).with(Node::new("Count", vec![Prop::I32(0)])),
        definitions,
        objects,
        connections,
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A minimal FBX reader for the writer's own records, independent of
    /// the writer's offsets bookkeeping.
    fn read(bytes: &[u8], at: &mut usize) -> Option<(String, usize, usize)> {
        let u32_at = |i: usize| u32::from_le_bytes(bytes[i..i + 4].try_into().unwrap()) as usize;
        let end = u32_at(*at);
        if end == 0 {
            *at += 13;
            return None;
        }
        let props = u32_at(*at + 4);
        let props_len = u32_at(*at + 8);
        let name_len = bytes[*at + 12] as usize;
        let name = String::from_utf8(bytes[*at + 13..*at + 13 + name_len].to_vec()).unwrap();
        let mut child = *at + 13 + name_len + props_len;
        let mut children = 0;
        while child < end {
            if read(bytes, &mut child).is_some() {
                children += 1;
            }
        }
        assert_eq!(child, end, "{name}: children must end at the node end");
        *at = end;
        Some((name, props, children))
    }

    #[test]
    fn records_have_consistent_offsets_and_footer() {
        let nodes = vec![
            Node::new("A", vec![Prop::I32(1), Prop::Str("x".into())])
                .with(Node::new("B", vec![Prop::F64s(vec![1.0, 2.0])])),
            Node::new("C", vec![Prop::Name("Wall".into(), "Model")]),
        ];
        let bytes = encode(&nodes);
        assert!(bytes.starts_with(b"Kaydara FBX Binary  \x00\x1a\x00"));
        let mut at = 27;
        let a = read(&bytes, &mut at).unwrap();
        assert_eq!(a, ("A".into(), 2, 1));
        let c = read(&bytes, &mut at).unwrap();
        assert_eq!(c, ("C".into(), 1, 0));
        assert!(read(&bytes, &mut at).is_none());
        assert!(bytes.ends_with(&[
            0xf5, 0xd9, 0x7e, 0xec, 0xe9, 0x0c, 0xe3, 0x75, 0x8f, 0x29, 0x0b
        ]));
    }

    #[test]
    fn polygon_indices_mark_the_last_corner() {
        let mesh = MeshArrays {
            positions: vec![[0.0; 3]; 4],
            normals: None,
            uvs: None,
            tangents: None,
            colors: None,
            indices: vec![0, 1, 2, 0, 2, 3],
        };
        let node = geometry(7, "Box", &mesh, Affine2::IDENTITY);
        let polygon = node
            .children
            .iter()
            .find(|n| n.name == "PolygonVertexIndex")
            .unwrap();
        assert_eq!(polygon.props[0], Prop::I32s(vec![0, 1, -3, 0, 2, -4]));
    }

    #[test]
    fn rotation_is_written_as_xyz_euler_degrees() {
        let t = Transform::from_rotation(Quat::from_euler(EulerRot::ZYX, 0.3, 0.2, 0.1));
        let props = transform_props(&t);
        let Prop::F64(x) = props[1].props[4] else {
            panic!()
        };
        let Prop::F64(z) = props[1].props[6] else {
            panic!()
        };
        assert!((x - 0.1f64.to_degrees()).abs() < 1e-3);
        assert!((z - 0.3f64.to_degrees()).abs() < 1e-3);
    }
}
