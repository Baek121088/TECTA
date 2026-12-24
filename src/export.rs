//! Scene export for game engines and DCC tools: GLB, glTF and OBJ.
//!
//! The model is written, not the view: storeys and objects the view hides
//! still export. Each scene object is one node; its generated parts (wall
//! detail, fixture frames and glass, fence pieces, split material faces)
//! are child nodes with local transforms. Units are metres and axes are
//! Y up, right-handed, the editor's own, so nothing is converted. Meshes,
//! materials and textures are written once and shared by their users.
//!
//! - [`gltf`]: binary GLB, or a `.gltf` with its `.bin` and PNG textures;
//!   PBR materials with texture maps and UV transforms, and the scene's
//!   cameras and lights.
//! - [`obj`]: OBJ, MTL and texture PNGs, objects separate or merged.
//! - [`usd`]: USD text (`.usda`) with UsdPreviewSurface materials, texture
//!   PNGs, cameras and lights.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use bevy::asset::RenderAssetUsages;
use bevy::image::ImageFormat;
use bevy::math::Affine2;
use bevy::mesh::{Indices, PrimitiveTopology, VertexAttributeValues};
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};

use crate::rendering::OriginalMaterial;
use crate::scene::{Ground, ObjectId};
use crate::selection::Selected;

mod fbx;
mod gltf;
mod obj;
// Export-only optimization lives with the validation code.
#[path = "validation/export_optimize.rs"]
mod optimize;
mod usd;

pub struct ExportPlugin;

impl Plugin for ExportPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Export>()
            .add_systems(Update, run_export);
    }
}

/// The file format to export.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ExportFormat {
    #[default]
    Glb,
    Gltf,
    Obj,
    Usd,
    Fbx,
}

impl ExportFormat {
    pub const ALL: [Self; 5] = [Self::Glb, Self::Gltf, Self::Obj, Self::Usd, Self::Fbx];

    pub fn extension(self) -> &'static str {
        match self {
            Self::Glb => "glb",
            Self::Gltf => "gltf",
            Self::Obj => "obj",
            Self::Usd => "usda",
            Self::Fbx => "fbx",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Glb => "GLB",
            Self::Gltf => "glTF",
            Self::Obj => "OBJ",
            Self::Usd => "USD",
            Self::Fbx => "FBX",
        }
    }
}

/// Export settings and the last result, edited in the Output panel.
#[derive(Resource)]
pub struct Export {
    pub path: String,
    pub format: ExportFormat,
    /// OBJ only: write all objects as one merged object.
    pub merged: bool,
    pub selected_only: bool,
    pub include_ground: bool,
    /// glTF, USD and FBX: also write the scene's cameras and lights.
    pub include_cameras_lights: bool,
    pub requested: bool,
    // The MCP route stages its outputs and requires every texture to write.
    pub(crate) require_textures: bool,
    pub status: Option<String>,
    /// Export-only clean-up of the exported copy of the scene.
    pub optimize: crate::validation::OptimizeSettings,
    /// Geometry validation listed beside the export settings.
    pub validation: crate::validation::ValidationPanel,
}

impl Default for Export {
    fn default() -> Self {
        Self {
            path: "exports/tecta_scene.glb".into(),
            format: ExportFormat::Glb,
            merged: false,
            selected_only: false,
            include_ground: false,
            include_cameras_lights: true,
            requested: false,
            require_textures: false,
            status: None,
            optimize: Default::default(),
            validation: Default::default(),
        }
    }
}

/// One mesh ready to write.
struct MeshArrays {
    positions: Vec<[f32; 3]>,
    normals: Option<Vec<[f32; 3]>>,
    uvs: Option<Vec<[f32; 2]>>,
    tangents: Option<Vec<[f32; 4]>>,
    colors: Option<Vec<[f32; 4]>>,
    indices: Vec<u32>,
}

impl MeshArrays {
    fn from_mesh(mesh: &Mesh) -> Option<Self> {
        if mesh.primitive_topology() != PrimitiveTopology::TriangleList {
            return None;
        }
        let Some(VertexAttributeValues::Float32x3(positions)) =
            mesh.attribute(Mesh::ATTRIBUTE_POSITION)
        else {
            return None;
        };
        // Non-finite vertices cannot be written to any of the formats.
        if positions.is_empty() || positions.iter().flatten().any(|v| !v.is_finite()) {
            return None;
        }
        let normals = match mesh.attribute(Mesh::ATTRIBUTE_NORMAL) {
            Some(VertexAttributeValues::Float32x3(n)) if n.len() == positions.len() => {
                Some(n.clone())
            }
            _ => None,
        };
        let uvs = match mesh.attribute(Mesh::ATTRIBUTE_UV_0) {
            Some(VertexAttributeValues::Float32x2(uv)) if uv.len() == positions.len() => {
                Some(uv.clone())
            }
            _ => None,
        };
        // Tangents are only meaningful (and only valid glTF) with normals.
        let tangents = match mesh.attribute(Mesh::ATTRIBUTE_TANGENT) {
            Some(VertexAttributeValues::Float32x4(t))
                if t.len() == positions.len() && normals.is_some() =>
            {
                Some(t.clone())
            }
            _ => None,
        };
        let colors = match mesh.attribute(Mesh::ATTRIBUTE_COLOR) {
            Some(VertexAttributeValues::Float32x4(c)) if c.len() == positions.len() => {
                Some(c.clone())
            }
            _ => None,
        };
        let indices: Vec<u32> = match mesh.indices() {
            Some(Indices::U16(i)) => i.iter().map(|&v| u32::from(v)).collect(),
            Some(Indices::U32(i)) => i.clone(),
            None => (0..positions.len() as u32).collect(),
        };
        let count = positions.len() as u32;
        if indices.len() < 3 || indices.iter().any(|&i| i >= count) {
            return None;
        }
        Some(Self {
            positions: positions.clone(),
            normals,
            uvs,
            tangents,
            colors,
            indices,
        })
    }
}

/// PBR factors of a material.
#[derive(Clone, Copy, Debug, PartialEq)]
struct MaterialFactors {
    base: [f32; 4],
    metallic: f32,
    roughness: f32,
    /// Linear emissive colour; may exceed 1 (HDR).
    emissive: [f32; 3],
    blend: bool,
    /// `Some(cutoff)` for alpha-tested materials.
    alpha_cutoff: Option<f32>,
    double_sided: bool,
    /// Texture coordinate transform (Phase 20 tiling, rotation, offset).
    uv_transform: Affine2,
}

impl MaterialFactors {
    fn from_material(m: &StandardMaterial) -> Self {
        let base = m.base_color.to_linear();
        let emissive = m.emissive;
        Self {
            base: [base.red, base.green, base.blue, base.alpha],
            metallic: m.metallic,
            roughness: m.perceptual_roughness,
            emissive: [emissive.red, emissive.green, emissive.blue].map(|c| c.max(0.0)),
            blend: !matches!(m.alpha_mode, AlphaMode::Opaque | AlphaMode::Mask(_)),
            alpha_cutoff: match m.alpha_mode {
                AlphaMode::Mask(cutoff) => Some(cutoff),
                _ => None,
            },
            double_sided: m.double_sided || m.cull_mode.is_none(),
            uv_transform: m.uv_transform,
        }
    }
}

impl Default for MaterialFactors {
    fn default() -> Self {
        Self {
            base: [0.8, 0.8, 0.8, 1.0],
            metallic: 0.0,
            roughness: 0.8,
            emissive: [0.0; 3],
            blend: false,
            alpha_cutoff: None,
            double_sided: false,
            uv_transform: Affine2::IDENTITY,
        }
    }
}

/// The texture maps of a material, as image assets.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct MaterialMaps {
    base: Option<AssetId<Image>>,
    normal: Option<AssetId<Image>>,
    metallic_roughness: Option<AssetId<Image>>,
    occlusion: Option<AssetId<Image>>,
    emissive: Option<AssetId<Image>>,
}

impl MaterialMaps {
    fn from_material(m: &StandardMaterial) -> Self {
        let id = |h: &Option<Handle<Image>>| h.as_ref().map(Handle::id);
        Self {
            base: id(&m.base_color_texture),
            normal: id(&m.normal_map_texture),
            metallic_roughness: id(&m.metallic_roughness_texture),
            occlusion: id(&m.occlusion_texture),
            emissive: id(&m.emissive_texture),
        }
    }
}

/// The texture maps of a material, as indices into the exported images.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct MaterialTextures {
    base: Option<usize>,
    normal: Option<usize>,
    metallic_roughness: Option<usize>,
    occlusion: Option<usize>,
    emissive: Option<usize>,
}

/// One mesh to write: a scene object's own mesh or one of its parts.
#[derive(Default)]
struct Item {
    name: String,
    /// World transform.
    transform: Transform,
    mesh: usize,
    material: usize,
    /// Index of the scene object (in [`ExportScene::owners`]).
    owner: usize,
    /// The mesh is on the object entity itself, not on a part.
    own: bool,
}

/// A scene object: the parent node of its meshes.
struct Owner {
    name: String,
    /// World transform.
    transform: Transform,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum LightKind {
    Directional,
    Point { range: f32 },
    Spot { range: f32, inner: f32, outer: f32 },
}

/// A light in glTF terms: linear colour and intensity in lux (directional)
/// or candela (point and spot).
struct LightItem {
    name: String,
    transform: Transform,
    color: [f32; 3],
    intensity: f32,
    kind: LightKind,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum CameraKind {
    Perspective {
        yfov: f32,
        aspect: f32,
        znear: f32,
        zfar: f32,
    },
    Orthographic {
        xmag: f32,
        ymag: f32,
        znear: f32,
        zfar: f32,
    },
}

struct CameraItem {
    name: String,
    transform: Transform,
    kind: CameraKind,
}

/// Everything one export writes, independent of the file format.
#[derive(Default)]
struct ExportScene {
    meshes: Vec<MeshArrays>,
    materials: Vec<MaterialFactors>,
    maps: Vec<MaterialMaps>,
    items: Vec<Item>,
    owners: Vec<Owner>,
    lights: Vec<LightItem>,
    cameras: Vec<CameraItem>,
}

/// Which part of an image a texture file holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Channel {
    All,
    Red,
    Green,
    Blue,
}

/// Encodes one channel (as greyscale) or all channels of an image as PNG.
fn encode_png(image: &Image, channel: Channel) -> Result<Vec<u8>, String> {
    let mut source = crate::textures::largest(image).into_owned();
    // Linear and sRGB 8-bit RGBA share their bytes; PNG stores them as-is.
    if source.texture_descriptor.format == TextureFormat::Rgba8Unorm {
        source.texture_descriptor.format = TextureFormat::Rgba8UnormSrgb;
    }
    let rgba = source
        .try_into_dynamic()
        .map_err(|e| e.to_string())?
        .to_rgba8();
    let (width, height) = rgba.dimensions();
    let size = Extent3d {
        width,
        height,
        depth_or_array_layers: 1,
    };
    let out = match channel {
        Channel::All => Image::new(
            size,
            TextureDimension::D2,
            rgba.into_raw(),
            TextureFormat::Rgba8UnormSrgb,
            RenderAssetUsages::default(),
        ),
        Channel::Red | Channel::Green | Channel::Blue => {
            let k = match channel {
                Channel::Red => 0,
                Channel::Green => 1,
                _ => 2,
            };
            let grey: Vec<u8> = rgba
                .as_raw()
                .as_chunks::<4>()
                .0
                .iter()
                .map(|p| p[k])
                .collect();
            Image::new(
                size,
                TextureDimension::D2,
                grey,
                TextureFormat::R8Unorm,
                RenderAssetUsages::default(),
            )
        }
    };
    let format = ImageFormat::Png
        .as_image_crate_format()
        .ok_or("PNG encoding is not enabled")?;
    let mut bytes = Vec::new();
    out.try_into_dynamic()
        .map_err(|e| e.to_string())?
        .write_to(&mut std::io::Cursor::new(&mut bytes), format)
        .map_err(|e| e.to_string())?;
    Ok(bytes)
}

type ExportItem<'a> = (
    Entity,
    &'a Mesh3d,
    &'a GlobalTransform,
    Option<&'a MeshMaterial3d<StandardMaterial>>,
    Option<&'a OriginalMaterial>,
    Option<&'a Name>,
);

type ExportObject<'a> = (
    &'a ObjectId,
    Option<&'a Name>,
    Has<Selected>,
    Has<Ground>,
    Option<&'a GlobalTransform>,
);

type ExportLight<'a> = (
    Option<&'a Name>,
    &'a GlobalTransform,
    AnyOf<(&'a DirectionalLight, &'a PointLight, &'a SpotLight)>,
);

type ExportCamera<'a> = (Option<&'a Name>, &'a GlobalTransform, &'a Projection);

#[allow(clippy::too_many_arguments)]
pub(crate) fn run_export(
    mut export: ResMut<Export>,
    meshes: Res<Assets<Mesh>>,
    materials: Res<Assets<StandardMaterial>>,
    images: Res<Assets<Image>>,
    items: Query<ExportItem>,
    parents: Query<&ChildOf>,
    objects: Query<ExportObject>,
    lights: Query<ExportLight>,
    cameras: Query<ExportCamera, With<Camera3d>>,
    (masses, arrays): (
        Query<&crate::mass::Mass>,
        Query<&crate::modules::SmartArray>,
    ),
) {
    if !std::mem::take(&mut export.requested) {
        return;
    }
    // The scene object an entity belongs to: itself or its nearest ancestor.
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
    let replaced = crate::copies::replaced(
        masses
            .iter()
            .chain(arrays.iter().flat_map(crate::copies::repeated)),
    );
    let mut scene = ExportScene::default();
    let mut mesh_index: HashMap<AssetId<Mesh>, usize> = HashMap::new();
    let mut material_index: HashMap<Option<AssetId<StandardMaterial>>, usize> = HashMap::new();
    let mut owner_index: HashMap<Entity, usize> = HashMap::new();
    let mut skipped = 0;
    for (entity, mesh, transform, material, original, name) in &items {
        let Some(object) = owner(entity) else {
            continue;
        };
        let Ok((id, object_name, selected, ground, object_transform)) = objects.get(object) else {
            continue;
        };
        // Its editable copy goes in its place.
        if replaced.contains(id) {
            continue;
        }
        // The model, not the view: hidden storeys and filters still export.
        if ground && !export.include_ground {
            continue;
        }
        if export.selected_only && !selected {
            continue;
        }
        let mesh_id = mesh.0.id();
        let index = match mesh_index.get(&mesh_id) {
            Some(&i) => i,
            None => {
                let Some(data) = meshes.get(mesh_id).and_then(MeshArrays::from_mesh) else {
                    skipped += 1;
                    continue;
                };
                scene.meshes.push(data);
                mesh_index.insert(mesh_id, scene.meshes.len() - 1);
                scene.meshes.len() - 1
            }
        };
        // Random viewport colours are a display mode; export the real material.
        let handle = original.map(|o| o.0.id()).or(material.map(|m| m.0.id()));
        let material = *material_index.entry(handle).or_insert_with(|| {
            let source = handle.and_then(|h| materials.get(h));
            scene
                .materials
                .push(source.map_or_else(MaterialFactors::default, MaterialFactors::from_material));
            scene
                .maps
                .push(source.map_or_else(MaterialMaps::default, MaterialMaps::from_material));
            scene.materials.len() - 1
        });
        let object_label =
            object_name.map_or_else(|| format!("Object {}", id.0), |n| n.to_string());
        let owner = *owner_index.entry(object).or_insert_with(|| {
            scene.owners.push(Owner {
                name: object_label.clone(),
                transform: writable(
                    object_transform
                        .map_or(*transform, |t| *t)
                        .compute_transform(),
                ),
            });
            scene.owners.len() - 1
        });
        // Parts such as generated wall detail are named after their object.
        let own = entity == object;
        let label = if own {
            object_label
        } else {
            format!("{object_label} {}", name.map_or("Part", |n| n.as_str()))
        };
        scene.items.push(Item {
            name: label,
            transform: writable(transform.compute_transform()),
            mesh: index,
            material,
            owner,
            own,
        });
    }
    if scene.items.is_empty() {
        export.status = Some(if export.selected_only {
            "Nothing to export: select objects or clear \"Selected only\"".into()
        } else {
            "Nothing to export".into()
        });
        return;
    }
    let optimized = optimize::apply(&mut scene, &export.optimize).summary();
    let scene_format = export.format != ExportFormat::Obj;
    if scene_format && export.include_cameras_lights && !export.selected_only {
        collect_lights(&lights, &mut scene.lights);
        collect_cameras(&cameras, &mut scene.cameras);
    }
    let extension = export.format.extension();
    let path = PathBuf::from(export.path.trim());
    let path = if path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case(extension))
    {
        path
    } else {
        path.with_extension(extension)
    };
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty())
        && let Err(error) = std::fs::create_dir_all(dir)
    {
        export.status = Some(format!("Export failed: {error}"));
        return;
    }
    let written = match export.format {
        ExportFormat::Glb => write_gltf_files(&path, &scene, &images, true),
        ExportFormat::Gltf => write_gltf_files(&path, &scene, &images, false),
        ExportFormat::Obj => write_obj_files(&path, &scene, export.merged, &images),
        ExportFormat::Usd => write_with_textures(&path, &scene, &images, |t, uris| {
            usd::write_usda(&scene, t, uris).into_bytes()
        }),
        ExportFormat::Fbx => write_with_textures(&path, &scene, &images, |t, uris| {
            fbx::encode(&fbx::document(&scene, t, uris))
        }),
    };
    export.status = Some(match written {
        Ok((_, _, failed)) if failed > 0 && export.require_textures => {
            format!("Export failed: {failed} textures could not be written")
        }
        Ok((size, extra, _)) => {
            let shown = std::fs::canonicalize(&path).unwrap_or(path);
            let triangles: usize = scene
                .items
                .iter()
                .map(|n| scene.meshes[n.mesh].indices.len() / 3)
                .sum();
            let mut text = format!(
                "Exported {} objects, {} triangles, {:.1} MB to {}{extra}",
                scene.owners.len(),
                triangles,
                size as f64 / 1_048_576.0,
                shown.display()
            );
            text.push_str(&optimized);
            if skipped > 0 {
                let _ = write!(text, " ({skipped} unsupported meshes skipped)");
            }
            text
        }
        Err(error) => format!("Export failed: {error}"),
    });
}

/// A transform the writers can serialize: finite parts and a unit rotation.
/// An object scaled to zero has no rotation left to decompose.
fn writable(t: Transform) -> Transform {
    let rotation = if t.rotation.is_finite() && t.rotation.length_squared() > 1e-6 {
        t.rotation.normalize()
    } else {
        Quat::IDENTITY
    };
    Transform {
        translation: if t.translation.is_finite() {
            t.translation
        } else {
            Vec3::ZERO
        },
        rotation,
        scale: if t.scale.is_finite() {
            t.scale
        } else {
            Vec3::ONE
        },
    }
}

/// Bevy lights in glTF units: lux for directional lights; point and spot
/// lumens become candela (lm / 4π, the convention Bevy also uses).
fn collect_lights(lights: &Query<ExportLight>, out: &mut Vec<LightItem>) {
    let candela = |lumens: f32| lumens / (4.0 * std::f32::consts::PI);
    let linear = |c: Color| {
        let c = c.to_linear();
        [c.red, c.green, c.blue]
    };
    for (name, transform, (directional, point, spot)) in lights {
        let (color, intensity, kind, fallback) = if let Some(l) = directional {
            (
                linear(l.color),
                l.illuminance,
                LightKind::Directional,
                "Sun",
            )
        } else if let Some(l) = point {
            (
                linear(l.color),
                candela(l.intensity),
                LightKind::Point { range: l.range },
                "Point light",
            )
        } else if let Some(l) = spot {
            (
                linear(l.color),
                candela(l.intensity),
                LightKind::Spot {
                    range: l.range,
                    inner: l.inner_angle,
                    outer: l.outer_angle,
                },
                "Spot light",
            )
        } else {
            continue;
        };
        out.push(LightItem {
            name: name.map_or_else(|| fallback.to_string(), |n| n.to_string()),
            transform: transform.compute_transform(),
            color,
            intensity,
            kind,
        });
    }
}

fn collect_cameras(cameras: &Query<ExportCamera, With<Camera3d>>, out: &mut Vec<CameraItem>) {
    for (name, transform, projection) in cameras {
        let kind = match projection {
            Projection::Perspective(p) => CameraKind::Perspective {
                yfov: p.fov,
                aspect: p.aspect_ratio,
                znear: p.near,
                zfar: p.far,
            },
            Projection::Orthographic(o) => CameraKind::Orthographic {
                xmag: o.area.width() * 0.5,
                ymag: o.area.height() * 0.5,
                znear: o.near.max(0.0),
                zfar: o.far,
            },
            _ => continue,
        };
        out.push(CameraItem {
            name: name.map_or_else(|| "Camera".to_string(), |n| n.to_string()),
            transform: transform.compute_transform(),
            kind,
        });
    }
}

/// Encodes every texture the materials use once, in first-use order.
/// Returns the per-material image indices, the PNG bytes and how many
/// images could not be encoded (their maps are left out).
fn gltf_textures(
    maps: &[MaterialMaps],
    images: &Assets<Image>,
) -> (Vec<MaterialTextures>, Vec<Vec<u8>>, usize) {
    let mut index: HashMap<AssetId<Image>, Option<usize>> = HashMap::new();
    let mut pngs = Vec::new();
    let mut failed = 0;
    let mut image = |id: Option<AssetId<Image>>| {
        let id = id?;
        *index.entry(id).or_insert_with(|| {
            let png = images
                .get(id)
                .ok_or_else(|| "image not loaded".to_string())
                .and_then(|i| encode_png(i, Channel::All));
            match png {
                Ok(bytes) => {
                    pngs.push(bytes);
                    Some(pngs.len() - 1)
                }
                Err(error) => {
                    warn!("glTF export: texture not written: {error}");
                    failed += 1;
                    None
                }
            }
        })
    };
    let textures = maps
        .iter()
        .map(|m| MaterialTextures {
            base: image(m.base),
            normal: image(m.normal),
            metallic_roughness: image(m.metallic_roughness),
            occlusion: image(m.occlusion),
            emissive: image(m.emissive),
        })
        .collect();
    (textures, pngs, failed)
}

/// Writes a GLB, or a `.gltf` with its `.bin` and textures next to it.
/// Returns the bytes written and a note for the status line.
fn write_gltf_files(
    path: &Path,
    scene: &ExportScene,
    images: &Assets<Image>,
    binary: bool,
) -> std::io::Result<(usize, String, usize)> {
    let (textures, pngs, failed) = gltf_textures(&scene.maps, images);
    let stem = path
        .file_stem()
        .map_or_else(|| "scene".into(), |s| s.to_string_lossy().into_owned());
    let dir = path.parent().unwrap_or(Path::new(""));
    let mut size = 0;
    if binary {
        let (json, bin) = gltf::write(scene, &textures, &pngs, gltf::Store::Embedded);
        let bytes = gltf::glb(json, bin);
        std::fs::write(path, &bytes)?;
        size += bytes.len();
    } else {
        let texture_dir = format!("{stem}_textures");
        let uris: Vec<String> = (0..pngs.len())
            .map(|i| format!("{texture_dir}/t{i}.png"))
            .collect();
        if !pngs.is_empty() {
            std::fs::create_dir_all(dir.join(&texture_dir))?;
        }
        for (uri, png) in uris.iter().zip(&pngs) {
            std::fs::write(dir.join(uri), png)?;
            size += png.len();
        }
        let bin_uri = format!("{stem}.bin");
        let (json, bin) = gltf::write(
            scene,
            &textures,
            &pngs,
            gltf::Store::Files {
                bin: &bin_uri,
                images: &uris,
            },
        );
        std::fs::write(dir.join(&bin_uri), &bin)?;
        std::fs::write(path, &json)?;
        size += bin.len() + json.len();
    }
    let mut note = String::new();
    if !pngs.is_empty() {
        let _ = write!(note, " with {} textures", pngs.len());
    }
    if !scene.lights.is_empty() || !scene.cameras.is_empty() {
        let _ = write!(
            note,
            ", {} lights and {} cameras",
            scene.lights.len(),
            scene.cameras.len()
        );
    }
    if failed > 0 {
        let _ = write!(note, " ({failed} textures could not be written)");
    }
    Ok((size, note, failed))
}

/// Writes a USD or FBX file from `encode` and its texture PNGs next to it,
/// referenced by relative path. Returns the bytes written and a note for
/// the status line.
fn write_with_textures(
    path: &Path,
    scene: &ExportScene,
    images: &Assets<Image>,
    encode: impl FnOnce(&[MaterialTextures], &[String]) -> Vec<u8>,
) -> std::io::Result<(usize, String, usize)> {
    let (textures, pngs, failed) = gltf_textures(&scene.maps, images);
    let stem = path
        .file_stem()
        .map_or_else(|| "scene".into(), |s| s.to_string_lossy().into_owned());
    let dir = path.parent().unwrap_or(Path::new(""));
    let texture_dir = format!("{stem}_textures");
    let uris: Vec<String> = (0..pngs.len())
        .map(|i| format!("{texture_dir}/t{i}.png"))
        .collect();
    let mut size = 0;
    if !pngs.is_empty() {
        std::fs::create_dir_all(dir.join(&texture_dir))?;
    }
    for (uri, png) in uris.iter().zip(&pngs) {
        std::fs::write(dir.join(uri), png)?;
        size += png.len();
    }
    let text = encode(&textures, &uris);
    std::fs::write(path, &text)?;
    size += text.len();
    let mut note = String::new();
    if !pngs.is_empty() {
        let _ = write!(note, " with {} textures", pngs.len());
    }
    if !scene.lights.is_empty() || !scene.cameras.is_empty() {
        let _ = write!(
            note,
            ", {} lights and {} cameras",
            scene.lights.len(),
            scene.cameras.len()
        );
    }
    if failed > 0 {
        let _ = write!(note, " ({failed} textures could not be written)");
    }
    Ok((size, note, failed))
}

/// Writes the OBJ, its MTL and texture PNGs next to it. Returns the bytes
/// written and a note for the status line.
fn write_obj_files(
    path: &Path,
    scene: &ExportScene,
    merged: bool,
    images: &Assets<Image>,
) -> std::io::Result<(usize, String, usize)> {
    let stem = path
        .file_stem()
        .map_or_else(|| "scene".into(), |s| s.to_string_lossy().into_owned());
    let dir = path.parent().unwrap_or(Path::new(""));
    let texture_dir = format!("{stem}_textures");
    // One file per (image, channel); the packed metallic-roughness map is
    // split into the single-channel maps MTL readers expect.
    let mut files: HashMap<(AssetId<Image>, Channel), Option<String>> = HashMap::new();
    let mut failed = 0;
    let mut saved = 0;
    let mut size = 0;
    let mut file = |id: Option<AssetId<Image>>, channel: Channel, suffix: &str| {
        let id = id?;
        let next = files.len();
        files
            .entry((id, channel))
            .or_insert_with(|| {
                let image = images.get(id)?;
                let name = format!("{texture_dir}/t{next}{suffix}.png");
                let target = dir.join(&name);
                let result = std::fs::create_dir_all(dir.join(&texture_dir))
                    .map_err(|e| e.to_string())
                    .and_then(|()| obj::save_png(image, channel, &target));
                match result {
                    Ok(()) => {
                        saved += 1;
                        size += std::fs::metadata(&target).map_or(0, |m| m.len() as usize);
                        Some(name)
                    }
                    Err(error) => {
                        warn!("OBJ export: texture not written: {error}");
                        failed += 1;
                        None
                    }
                }
            })
            .clone()
    };
    let textures: Vec<obj::TextureRefs> = scene
        .maps
        .iter()
        .map(|m| obj::TextureRefs {
            base: file(m.base, Channel::All, ""),
            normal: file(m.normal, Channel::All, ""),
            // glTF packing: roughness in green, metallic in blue.
            roughness: file(m.metallic_roughness, Channel::Green, "_roughness"),
            metallic: file(m.metallic_roughness, Channel::Blue, "_metallic"),
            occlusion: file(m.occlusion, Channel::Red, "_occlusion"),
            emissive: file(m.emissive, Channel::All, ""),
        })
        .collect();
    let mtl_file = format!("{stem}.mtl");
    let out = obj::write_obj(
        &scene.meshes,
        &scene.materials,
        &textures,
        &scene.items,
        merged,
        &stem,
        &mtl_file,
    );
    std::fs::write(dir.join(&mtl_file), &out.mtl)?;
    std::fs::write(path, &out.obj)?;
    size += out.obj.len() + out.mtl.len();
    let mut note = format!(" with {mtl_file}");
    if saved > 0 {
        let _ = write!(note, " and {saved} textures in {texture_dir}");
    }
    if failed > 0 {
        let _ = write!(note, " ({failed} textures could not be written)");
    }
    Ok((size, note, failed))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cube() -> MeshArrays {
        let mesh = Mesh::from(Cuboid::new(1.0, 1.0, 1.0));
        MeshArrays::from_mesh(&mesh).expect("triangle mesh")
    }

    /// A textured two-object scene: a wall with a detail part and a floor.
    fn textured_scene(images: &mut Assets<Image>) -> ExportScene {
        let size = Extent3d {
            width: 2,
            height: 2,
            depth_or_array_layers: 1,
        };
        let mut image = |format| {
            images
                .add(Image::new_fill(
                    size,
                    TextureDimension::D2,
                    &[255, 128, 64, 255],
                    format,
                    RenderAssetUsages::default(),
                ))
                .id()
        };
        let base = image(TextureFormat::Rgba8UnormSrgb);
        let orm = image(TextureFormat::Rgba8Unorm);
        ExportScene {
            meshes: vec![cube()],
            materials: vec![
                MaterialFactors {
                    metallic: 1.0,
                    roughness: 0.3,
                    uv_transform: Affine2::from_scale(Vec2::splat(2.0)),
                    ..default()
                },
                MaterialFactors::default(),
            ],
            maps: vec![
                MaterialMaps {
                    base: Some(base),
                    metallic_roughness: Some(orm),
                    occlusion: Some(orm),
                    ..default()
                },
                MaterialMaps::default(),
            ],
            owners: vec![
                Owner {
                    name: "Wall 1".into(),
                    transform: Transform::from_xyz(2.0, 0.5, 0.0),
                },
                Owner {
                    name: "Floor".into(),
                    // An object's own mesh shares the object's transform.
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
                    name: "Floor".into(),
                    transform: Transform::from_scale(Vec3::new(4.0, 0.2, 4.0)),
                    mesh: 0,
                    material: 1,
                    owner: 1,
                    own: true,
                },
            ],
            lights: vec![LightItem {
                name: "Sun".into(),
                transform: Transform::from_xyz(-5.0, 9.0, 3.0).looking_at(Vec3::ZERO, Vec3::Y),
                color: [1.0; 3],
                intensity: 8000.0,
                kind: LightKind::Directional,
            }],
            cameras: vec![CameraItem {
                name: "Viewport Camera".into(),
                transform: Transform::from_xyz(4.5, 3.5, 6.0),
                kind: CameraKind::Perspective {
                    yfov: 45f32.to_radians(),
                    aspect: 16.0 / 9.0,
                    znear: 0.1,
                    zfar: 1000.0,
                },
            }],
        }
    }

    /// The directory sample exports go to: `TECTA_EXPORT_OUT` (kept, for an
    /// independent importer check) or a temporary one (removed).
    fn out_dir(name: &str) -> (PathBuf, bool) {
        match std::env::var_os("TECTA_EXPORT_OUT") {
            Some(dir) => (PathBuf::from(dir), true),
            None => (
                std::env::temp_dir().join(format!("tecta_{name}_{}", std::process::id())),
                false,
            ),
        }
    }

    #[test]
    fn png_encoding_keeps_pixels_and_splits_channels() {
        let image = Image::new(
            Extent3d {
                width: 2,
                height: 1,
                depth_or_array_layers: 1,
            },
            TextureDimension::D2,
            vec![200, 100, 50, 255, 10, 20, 30, 255],
            TextureFormat::Rgba8Unorm,
            RenderAssetUsages::default(),
        );
        let load = |bytes: &[u8]| {
            Image::from_buffer(
                bytes,
                bevy::image::ImageType::Extension("png"),
                bevy::image::CompressedImageFormats::NONE,
                false,
                bevy::image::ImageSampler::Default,
                RenderAssetUsages::default(),
            )
            .unwrap()
        };
        let all = load(&encode_png(&image, Channel::All).unwrap());
        assert_eq!(all.width(), 2);
        assert_eq!(
            all.data.as_deref().unwrap(),
            &[200, 100, 50, 255, 10, 20, 30, 255]
        );
        let green = load(&encode_png(&image, Channel::Green).unwrap());
        let data = green.data.as_deref().unwrap();
        // A grey PNG loads as one channel, or expanded to RGBA.
        if green.texture_descriptor.format == TextureFormat::R8Unorm {
            assert_eq!(data, &[100, 20]);
        } else {
            assert_eq!((data[0], data[4]), (100, 20));
        }
    }

    /// Writes the textured scene through the same path as the Output panel.
    #[test]
    fn obj_files_with_textures_are_written() {
        let mut images = Assets::<Image>::default();
        let scene = textured_scene(&mut images);
        let (dir, keep) = out_dir("obj");
        std::fs::create_dir_all(&dir).unwrap();
        for merged in [false, true] {
            let name = if merged { "merged.obj" } else { "separate.obj" };
            let path = dir.join(name);
            let (size, note, _) = write_obj_files(&path, &scene, merged, &images).unwrap();
            assert!(size > 0);
            // Base colour, roughness, metallic and occlusion files.
            assert!(note.contains("4 textures"), "{note}");
            let stem = name.trim_end_matches(".obj");
            let mtl = std::fs::read_to_string(dir.join(format!("{stem}.mtl"))).unwrap();
            for map in ["map_Kd", "map_Pr", "map_Pm", "map_ao"] {
                let line = mtl.lines().find(|l| l.starts_with(map)).unwrap();
                let file = line.split_once(' ').unwrap().1;
                assert!(dir.join(file).is_file(), "{file} missing");
            }
        }
        if !keep {
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    /// GLB and glTF file sets parse with the `gltf` crate (independent of
    /// this writer) and reference files that exist.
    #[test]
    fn gltf_and_glb_files_are_written() {
        use bevy::gltf::gltf::Gltf;
        let mut images = Assets::<Image>::default();
        let scene = textured_scene(&mut images);
        let (dir, keep) = out_dir("gltf");
        std::fs::create_dir_all(&dir).unwrap();

        let glb = dir.join("scene.glb");
        let (size, note, _) = write_gltf_files(&glb, &scene, &images, true).unwrap();
        assert!(note.contains("2 textures"), "{note}");
        let bytes = std::fs::read(&glb).unwrap();
        assert_eq!(bytes.len(), size);
        let doc = Gltf::from_slice(&bytes).expect("valid GLB");
        assert_eq!(doc.images().count(), 2);
        assert!(doc.blob.is_some());

        let gltf = dir.join("scene.gltf");
        write_gltf_files(&gltf, &scene, &images, false).unwrap();
        let doc = Gltf::from_slice(&std::fs::read(&gltf).unwrap()).expect("valid glTF");
        let buffer = doc.buffers().next().unwrap();
        let bevy::gltf::gltf::buffer::Source::Uri(uri) = buffer.source() else {
            panic!("external buffer expected");
        };
        assert_eq!(
            std::fs::metadata(dir.join(uri)).unwrap().len() as usize,
            buffer.length()
        );
        for image in doc.images() {
            let bevy::gltf::gltf::image::Source::Uri { uri, .. } = image.source() else {
                panic!("external image expected");
            };
            assert!(dir.join(uri).is_file(), "{uri} missing");
        }
        if !keep {
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    /// The USD stage is written with its textures and reads back through
    /// TECTA's own USDA importer (written separately, Phase 28D).
    #[test]
    fn usd_files_are_written_and_import_back() {
        let mut images = Assets::<Image>::default();
        let scene = textured_scene(&mut images);
        let (dir, keep) = out_dir("usd");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("scene.usda");
        let (_, note, _) = write_with_textures(&path, &scene, &images, |t, uris| {
            usd::write_usda(&scene, t, uris).into_bytes()
        })
        .unwrap();
        assert!(note.contains("2 textures"), "{note}");
        let text = std::fs::read_to_string(&path).unwrap();
        for line in text.lines().filter(|l| l.contains("asset inputs:file")) {
            let file = line.split('@').nth(1).unwrap();
            assert!(dir.join(file).is_file(), "{file} missing");
        }
        let model = crate::library::import::load(&path).expect("USDA import");
        // Three meshes: wall, its detail part and the floor.
        assert_eq!(model.parts.len(), 3);
        assert_eq!(model.unit_scale, Some(1.0));
        assert_eq!(model.z_up, Some(false));
        // The detail part keeps its world position through the hierarchy.
        let world = |mut i: usize| {
            let mut t = model.nodes[i].transform;
            while let Some(p) = model.nodes[i].parent {
                t = model.nodes[p].transform * t;
                i = p;
            }
            t
        };
        let detail = model
            .nodes
            .iter()
            .position(|n| n.name.contains("Detail"))
            .expect("detail node");
        assert!((world(detail).translation - Vec3::new(2.0, 1.5, 0.0)).length() < 1e-4);
        if !keep {
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    /// The FBX file is written with its textures; every texture path in it
    /// resolves next to the file.
    #[test]
    fn fbx_files_are_written_with_their_textures() {
        let mut images = Assets::<Image>::default();
        let scene = textured_scene(&mut images);
        let (dir, keep) = out_dir("fbx");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("scene.fbx");
        let (_, note, _) = write_with_textures(&path, &scene, &images, |t, uris| {
            fbx::encode(&fbx::document(&scene, t, uris))
        })
        .unwrap();
        assert!(note.contains("2 textures"), "{note}");
        let bytes = std::fs::read(&path).unwrap();
        assert!(bytes.starts_with(b"Kaydara FBX Binary  \x00\x1a\x00"));
        assert_eq!(&bytes[23..27], &7400u32.to_le_bytes());
        for i in 0..2 {
            assert!(dir.join(format!("scene_textures/t{i}.png")).is_file());
        }
        if !keep {
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    /// The exported FBX loads back through the library importer with the same
    /// parts, hierarchy world positions, metres and Y up.
    #[test]
    fn fbx_files_import_back() {
        let mut images = Assets::<Image>::default();
        let scene = textured_scene(&mut images);
        let (dir, keep) = out_dir("fbx_roundtrip");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("scene.fbx");
        write_with_textures(&path, &scene, &images, |t, uris| {
            fbx::encode(&fbx::document(&scene, t, uris))
        })
        .unwrap();
        let model = crate::library::import::load(&path).expect("FBX import");
        // Three meshes: wall, its detail part and the floor.
        assert_eq!(model.parts.len(), 3);
        assert_eq!(model.unit_scale, Some(1.0));
        assert_eq!(model.z_up, Some(false));
        let world = |mut i: usize| {
            let mut t = model.nodes[i].transform;
            while let Some(p) = model.nodes[i].parent {
                t = model.nodes[p].transform * t;
                i = p;
            }
            t
        };
        let detail = model
            .nodes
            .iter()
            .position(|n| n.name.contains("Detail"))
            .expect("detail node");
        assert!((world(detail).translation - Vec3::new(2.0, 1.5, 0.0)).length() < 1e-4);
        let wall = model
            .nodes
            .iter()
            .position(|n| n.name == "Wall 1")
            .expect("wall node");
        assert!((world(wall).translation - Vec3::new(2.0, 0.5, 0.0)).length() < 1e-4);
        if !keep {
            let _ = std::fs::remove_dir_all(&dir);
        }
    }
}
