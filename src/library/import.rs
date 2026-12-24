//! Worker-side readers. No ECS resources or file access on the render thread.
//!
//! New formats plug into
//! [`Importer`] and [`IMPORTERS`] without changing callers in `library.rs`.
use crate::walls::geometry::{MeshData, triangulate};
use bevy::{
    asset::RenderAssetUsages,
    gltf::gltf,
    image::{
        CompressedImageFormats, ImageAddressMode, ImageSampler, ImageSamplerDescriptor, ImageType,
    },
    prelude::*,
    render::render_resource::{Extent3d, TextureDimension, TextureFormat},
};
use std::{collections::HashMap, fs, path::Path};

mod fbx;
#[path = "usd.rs"]
mod usd;

pub type Read<T> = Result<T, String>;

/// Format-specific reader plugged into [`load`] / [`load_with`].
pub trait Importer: Sync {
    fn extensions(&self) -> &'static [&'static str];
    fn load(&self, path: &Path) -> Read<Model>;
}

struct GltfImporter;
impl Importer for GltfImporter {
    fn extensions(&self) -> &'static [&'static str] {
        &["glb", "gltf"]
    }
    fn load(&self, path: &Path) -> Read<Model> {
        gltf_model(path)
    }
}

struct ObjImporter;
impl Importer for ObjImporter {
    fn extensions(&self) -> &'static [&'static str] {
        &["obj"]
    }
    fn load(&self, path: &Path) -> Read<Model> {
        obj(path)
    }
}

struct FbxImporter;
impl Importer for FbxImporter {
    fn extensions(&self) -> &'static [&'static str] {
        &["fbx"]
    }
    fn load(&self, path: &Path) -> Read<Model> {
        fbx::load_fbx(path)
    }
}

const IMPORTERS: &[&dyn Importer] = &[&GltfImporter, &ObjImporter, &usd::UsdImporter, &FbxImporter];

pub struct Node {
    pub name: String,
    pub parent: Option<usize>,
    pub transform: Transform,
    pub part: Option<usize>,
}

pub struct Part {
    pub mesh: MeshData,
    pub tangents: Option<Vec<[f32; 4]>>,
    pub material: usize,
}

#[derive(Default)]
pub struct ImportedMaterial {
    pub material: StandardMaterial,
    pub base_color: Option<usize>,
    pub normal: Option<usize>,
    pub metallic_roughness: Option<usize>,
    pub occlusion: Option<usize>,
    pub emissive: Option<usize>,
    /// The built-in texture it wears instead of pictures of its own. Only
    /// what comes with TECTA names one: `builtin:<texture>` in glTF.
    pub builtin: Option<&'static crate::textures::Texture>,
}

#[derive(Default)]
pub struct Model {
    pub nodes: Vec<Node>,
    pub parts: Vec<Part>,
    pub materials: Vec<ImportedMaterial>,
    pub images: Vec<Image>,
    /// File-declared unit scale (metres per source unit), when present.
    pub unit_scale: Option<f32>,
    /// File-declared vertical axis (`Some(true)` = Z-up, `Some(false)` = Y-up).
    pub z_up: Option<bool>,
    /// Non-fatal import diagnostics (e.g. skipped line/point primitives).
    pub warnings: Vec<String>,
}

impl Model {
    /// Gives the pictures their smaller copies.
    pub(crate) fn add_picture_copies(&mut self) {
        use crate::textures::{Map, add_copies};
        for (i, image) in self.images.iter_mut().enumerate() {
            let map = if image.texture_descriptor.format.is_srgb() {
                Map::Color
            } else if self.materials.iter().any(|m| m.normal == Some(i)) {
                Map::Normal
            } else {
                Map::Surface
            };
            add_copies(image, map);
        }
    }
    fn node(
        &mut self,
        name: String,
        parent: Option<usize>,
        transform: Transform,
        part: Option<usize>,
    ) -> usize {
        let i = self.nodes.len();
        self.nodes.push(Node {
            name,
            parent,
            transform,
            part,
        });
        i
    }

    fn texture(&mut self, bytes: &[u8], kind: &str, is_srgb: bool) -> Read<usize> {
        let ty = if kind.contains('/') {
            ImageType::MimeType(kind)
        } else {
            ImageType::Extension(kind)
        };
        let image = Image::from_buffer(
            bytes,
            ty,
            CompressedImageFormats::NONE,
            is_srgb,
            ImageSampler::default(),
            default(),
        )
        .map_err(|e| format!("Texture: {e}"))?;
        self.images.push(image);
        Ok(self.images.len() - 1)
    }
}

/// Every file extension one of the [`IMPORTERS`] reads.
pub fn extensions() -> impl Iterator<Item = &'static str> {
    IMPORTERS
        .iter()
        .flat_map(|i| i.extensions().iter().copied())
}

pub fn load(path: &Path) -> Read<Model> {
    load_with(path, IMPORTERS)
}

pub fn load_with(path: &Path, importers: &[&dyn Importer]) -> Read<Model> {
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_lowercase();
    let Some(importer) = importers
        .iter()
        .find(|imp| imp.extensions().iter().any(|e| *e == ext))
    else {
        let supported: Vec<&str> = importers
            .iter()
            .flat_map(|imp| imp.extensions().iter().copied())
            .collect();
        return Err(format!(
            "Unsupported format. Supported: {}.",
            supported.join(", ")
        ));
    };
    let model = importer.load(path)?;
    if model.parts.is_empty() || !model.nodes.iter().any(|n| n.part.is_some()) {
        return Err(if model.warnings.is_empty() {
            "No triangle meshes in this scene.".into()
        } else {
            format!(
                "No triangle meshes in this scene ({}).",
                model.warnings.join(" ")
            )
        });
    }
    Ok(model)
}

fn dependency(path: &Path, relative: &str) -> Read<Vec<u8>> {
    let dir = path
        .parent()
        .ok_or("Missing asset directory")?
        .canonicalize()
        .map_err(|e| e.to_string())?;
    let file = dir.join(relative.replace("%20", " "));
    // Before looking: that alone would sign in to another computer.
    if crate::file_output::server(&file) != crate::file_output::server(&dir) {
        return Err("Keep model dependencies inside the model folder.".into());
    }
    let file = file
        .canonicalize()
        .map_err(|e| format!("{relative}: {e}"))?;
    if !file.starts_with(dir) {
        return Err("Keep model dependencies inside the model folder.".into());
    }
    fs::read(file).map_err(|e| e.to_string())
}

fn bytes(path: &Path, uri: &str) -> Read<Vec<u8>> {
    if !uri.starts_with("data:") {
        return dependency(path, uri);
    }
    let (_, encoded) = uri
        .split_once(";base64,")
        .ok_or("Expected a base64 data URI")?;
    let mut out = Vec::new();
    let (mut acc, mut bits) = (0u32, 0);
    for c in encoded.bytes() {
        let val = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' => break,
            _ => return Err("Invalid base64 data".into()),
        };
        acc = acc << 6 | u32::from(val);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    Ok(out)
}

fn load_gltf_image(
    path: &Path,
    buffers: &[Vec<u8>],
    model: &mut Model,
    cache: &mut HashMap<(usize, bool), usize>,
    src: gltf::Image<'_>,
    is_srgb: bool,
) -> Read<usize> {
    if let Some(&i) = cache.get(&(src.index(), is_srgb)) {
        return Ok(i);
    }
    let id = match src.source() {
        gltf::image::Source::View { view, mime_type } => {
            let data = buffers
                .get(view.buffer().index())
                .and_then(|buf| buf.get(view.offset()..view.offset() + view.length()))
                .ok_or("Invalid image view")?;
            model.texture(data, mime_type, is_srgb)?
        }
        gltf::image::Source::Uri { uri, mime_type } => {
            let kind = mime_type
                .or_else(|| uri.strip_prefix("data:")?.split_once(';').map(|s| s.0))
                .or_else(|| uri.rsplit_once('.').map(|s| s.1))
                .ok_or("Unknown texture type")?;
            model.texture(&bytes(path, uri)?, kind, is_srgb)?
        }
    };
    // Pictures repeat in glTF; hardly any file asks for anything else.
    model.images[id].sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
        address_mode_u: ImageAddressMode::Repeat,
        address_mode_v: ImageAddressMode::Repeat,
        ..ImageSamplerDescriptor::linear()
    });
    cache.insert((src.index(), is_srgb), id);
    Ok(id)
}

fn expand_gltf_indices(mode: gltf::mesh::Mode, raw: Vec<u32>) -> Option<Vec<u32>> {
    match mode {
        gltf::mesh::Mode::Triangles => Some(raw),
        gltf::mesh::Mode::TriangleStrip => {
            let mut out = Vec::with_capacity(raw.len().saturating_sub(2) * 3);
            for i in 0..raw.len().saturating_sub(2) {
                let [a, b, c] = if i.is_multiple_of(2) {
                    [raw[i], raw[i + 1], raw[i + 2]]
                } else {
                    [raw[i + 1], raw[i], raw[i + 2]]
                };
                if a != b && b != c && a != c {
                    out.extend([a, b, c]);
                }
            }
            Some(out)
        }
        gltf::mesh::Mode::TriangleFan => {
            let mut out = Vec::with_capacity(raw.len().saturating_sub(2) * 3);
            for i in 1..raw.len().saturating_sub(1) {
                let [a, b, c] = [raw[0], raw[i], raw[i + 1]];
                if a != b && b != c && a != c {
                    out.extend([a, b, c]);
                }
            }
            Some(out)
        }
        gltf::mesh::Mode::Points
        | gltf::mesh::Mode::Lines
        | gltf::mesh::Mode::LineLoop
        | gltf::mesh::Mode::LineStrip => None,
    }
}

fn gltf_model(path: &Path) -> Read<Model> {
    let doc = gltf::Gltf::open(path).map_err(|e| e.to_string())?;
    let mut model = Model {
        // glTF 2.0 specifies metres and right-handed Y-up coordinates.
        unit_scale: Some(1.0),
        z_up: Some(false),
        ..default()
    };
    let mut buffers = vec![];
    for b in doc.buffers() {
        let data = match b.source() {
            gltf::buffer::Source::Bin => doc.blob.clone().ok_or("Missing binary chunk")?,
            gltf::buffer::Source::Uri(uri) => bytes(path, uri)?,
        };
        if data.len() < b.length() {
            return Err("Truncated glTF buffer".into());
        }
        buffers.push(data);
    }
    let mut textures = HashMap::new();
    for m in doc.materials() {
        let pbr = m.pbr_metallic_roughness();
        let [r, g, b, a] = pbr.base_color_factor();
        let mut material = StandardMaterial {
            base_color: Color::linear_rgba(r, g, b, a),
            metallic: pbr.metallic_factor(),
            perceptual_roughness: pbr.roughness_factor(),
            emissive: LinearRgba::from_f32_array_no_alpha(m.emissive_factor())
                * m.emissive_strength().unwrap_or(1.0),
            double_sided: m.double_sided(),
            ..default()
        };
        if m.double_sided() {
            material.cull_mode = None;
        }
        material.alpha_mode = match m.alpha_mode() {
            gltf::material::AlphaMode::Blend => AlphaMode::Blend,
            gltf::material::AlphaMode::Mask => AlphaMode::Mask(m.alpha_cutoff().unwrap_or(0.5)),
            _ => AlphaMode::Opaque,
        };
        let base_color = pbr
            .base_color_texture()
            .map(|t| {
                load_gltf_image(
                    path,
                    &buffers,
                    &mut model,
                    &mut textures,
                    t.texture().source(),
                    true,
                )
            })
            .transpose()?;
        let normal = m
            .normal_texture()
            .map(|t| {
                load_gltf_image(
                    path,
                    &buffers,
                    &mut model,
                    &mut textures,
                    t.texture().source(),
                    false,
                )
            })
            .transpose()?;
        let metallic_roughness = pbr
            .metallic_roughness_texture()
            .map(|t| {
                load_gltf_image(
                    path,
                    &buffers,
                    &mut model,
                    &mut textures,
                    t.texture().source(),
                    false,
                )
            })
            .transpose()?;
        let occlusion = m
            .occlusion_texture()
            .map(|t| {
                load_gltf_image(
                    path,
                    &buffers,
                    &mut model,
                    &mut textures,
                    t.texture().source(),
                    false,
                )
            })
            .transpose()?;
        let emissive = m
            .emissive_texture()
            .map(|t| {
                load_gltf_image(
                    path,
                    &buffers,
                    &mut model,
                    &mut textures,
                    t.texture().source(),
                    true,
                )
            })
            .transpose()?;
        model.materials.push(ImportedMaterial {
            material,
            base_color,
            normal,
            metallic_roughness,
            occlusion,
            emissive,
            builtin: m
                .name()
                .and_then(|n| n.strip_prefix("builtin:"))
                .and_then(|n| crate::textures::named(n.split('|').next()?)),
        });
    }
    let fallback = model.materials.len();
    model.materials.push(ImportedMaterial::default());
    let mut groups = vec![];
    let mut skipped_non_triangles = 0usize;
    for mesh in doc.meshes() {
        let mut parts = vec![];
        for primitive in mesh.primitives() {
            let reader = primitive.reader(|b| buffers.get(b.index()).map(Vec::as_slice));
            let positions: Vec<_> = match reader.read_positions() {
                Some(iter) => iter.collect(),
                None => return Err("Missing vertex positions".into()),
            };
            let raw_indices: Vec<u32> = reader
                .read_indices()
                .map(|i| i.into_u32().collect())
                .unwrap_or_else(|| (0..positions.len() as u32).collect());
            let Some(indices) = expand_gltf_indices(primitive.mode(), raw_indices) else {
                skipped_non_triangles += 1;
                continue;
            };
            let uvs = reader
                .read_tex_coords(0)
                .map(|u| u.into_f32().collect())
                .unwrap_or_else(|| vec![[0.; 2]; positions.len()]);
            let normals = reader
                .read_normals()
                .map(Iterator::collect)
                .unwrap_or_default();
            let tangents: Option<Vec<[f32; 4]>> = reader
                .read_tangents()
                .map(Iterator::collect)
                .filter(|t: &Vec<[f32; 4]>| {
                    t.len() == positions.len() && t.iter().flatten().all(|v| v.is_finite())
                });
            let colors = reader
                .read_colors(0)
                .map(|c| c.into_rgba_f32().collect::<Vec<_>>())
                .filter(|c| c.len() == positions.len() && c.iter().flatten().all(|v| v.is_finite()))
                .unwrap_or_default();
            let mut data = MeshData {
                positions,
                indices,
                normals,
                uvs,
                colors,
            };
            validate(&mut data)?;
            parts.push(model.parts.len());
            model.parts.push(Part {
                mesh: data,
                tangents,
                material: primitive.material().index().unwrap_or(fallback),
            });
        }
        groups.push(parts);
    }
    if skipped_non_triangles > 0 {
        model.warnings.push(format!(
            "Skipped {skipped_non_triangles} non-triangle primitive(s) (lines/points)."
        ));
    }
    let scene = doc
        .default_scene()
        .or_else(|| doc.scenes().next())
        .ok_or("Missing glTF scene")?;
    let mut stack: Vec<_> = scene.nodes().map(|n| (n, None)).collect();
    let mut seen = std::collections::HashSet::new();
    while let Some((node, parent)) = stack.pop() {
        if !seen.insert(node.index()) {
            return Err("Cyclic or repeated glTF node".into());
        }
        let (t, r, s) = node.transform().decomposed();
        let transform = Transform {
            translation: t.into(),
            rotation: Quat::from_array(r),
            scale: s.into(),
        };
        if !transform.to_matrix().is_finite() {
            return Err("Non-finite transform".into());
        }
        let name = node
            .name()
            .map(str::to_owned)
            .unwrap_or_else(|| format!("Node {}", node.index()));
        let i = model.node(name, parent, transform, None);
        if let Some(mesh) = node.mesh() {
            for &part in &groups[mesh.index()] {
                model.node(
                    mesh.name().unwrap_or("Mesh").into(),
                    Some(i),
                    default(),
                    Some(part),
                );
            }
        }
        stack.extend(node.children().map(|child| (child, Some(i))));
    }
    Ok(model)
}

fn validate(data: &mut MeshData) -> Read<()> {
    let n = data.positions.len();
    if n == 0
        || data.indices.is_empty()
        || !data.indices.len().is_multiple_of(3)
        || data.indices.iter().any(|&i| i as usize >= n)
        || data.uvs.len() != n
        || (!data.normals.is_empty() && data.normals.len() != n)
        || data
            .positions
            .iter()
            .flatten()
            .chain(data.normals.iter().flatten())
            .chain(data.uvs.iter().flatten())
            .any(|v| !v.is_finite())
    {
        return Err("Invalid triangle data".into());
    }
    if data.normals.is_empty() {
        let mut normals = vec![Vec3::ZERO; n];
        for tri in data.indices.as_chunks::<3>().0 {
            let [p, q, r] = [0, 1, 2].map(|i| Vec3::from(data.positions[tri[i] as usize]));
            let normal = (q - p).cross(r - p);
            for &i in tri {
                normals[i as usize] += normal;
            }
        }
        data.normals = normals
            .into_iter()
            .map(|v| v.normalize_or(Vec3::Y).to_array())
            .collect();
    }
    Ok(())
}

fn float(s: Option<&str>) -> Read<f32> {
    s.and_then(|s| s.parse::<f32>().ok())
        .filter(|v| v.is_finite())
        .ok_or("Expected a finite number".into())
}

fn lookup<T: Copy>(list: &[T], s: &str) -> Read<T> {
    let index = s.parse::<i64>().map_err(|_| "Invalid OBJ index")?;
    let i = if index < 0 {
        list.len() as i64 + index
    } else {
        index - 1
    };
    list.get(i as usize)
        .copied()
        .ok_or("OBJ index outside vertex buffer".into())
}

/// Strips standard MTL texture options (such as `-bm 1.0`, `-s 1 1 1`) and
/// returns the texture filename.
fn mtl_map_path<'a>(mut words: impl Iterator<Item = &'a str>) -> Option<String> {
    let mut parts = Vec::new();
    while let Some(token) = words.next() {
        let skip = match token {
            "-blendu" | "-blendv" | "-clamp" | "-imfchan" | "-texres" | "-bm" | "-boost" => 1,
            "-mm" => 2,
            "-o" | "-s" | "-t" => 3,
            _ if token.starts_with('-') => 0,
            _ => {
                parts.push(token);
                parts.extend(words);
                break;
            }
        };
        for _ in 0..skip {
            let _ = words.next();
        }
    }
    (!parts.is_empty()).then(|| parts.join(" "))
}

fn decode_mtl_image(path: &Path, mtl_file: &str, rel: &str, is_srgb: bool) -> Read<Image> {
    let texture = Path::new(mtl_file)
        .parent()
        .unwrap_or(Path::new(""))
        .join(rel);
    let data = dependency(path, &texture.to_string_lossy())?;
    let ext = rel.rsplit('.').next().unwrap_or("");
    Image::from_buffer(
        &data,
        ImageType::Extension(ext),
        CompressedImageFormats::NONE,
        is_srgb,
        ImageSampler::default(),
        default(),
    )
    .map_err(|e| format!("Texture: {e}"))
}

/// Reads the scalar red/luma channel (0..=255) at `(x, y)` from a decoded image.
fn sample_luma(img: &Image, x: u32, y: u32, out_w: u32, out_h: u32) -> u8 {
    let iw = img.texture_descriptor.size.width.max(1);
    let ih = img.texture_descriptor.size.height.max(1);
    let sx = ((u64::from(x) * u64::from(iw)) / u64::from(out_w)) as usize;
    let sy = ((u64::from(y) * u64::from(ih)) / u64::from(out_h)) as usize;
    let pixel = sy * iw as usize + sx;
    let Some(data) = img.data.as_deref() else {
        return 255;
    };
    let byte = match img.texture_descriptor.format {
        TextureFormat::R8Unorm => data.get(pixel),
        TextureFormat::Rg8Unorm => data.get(pixel * 2),
        TextureFormat::Rgba8Unorm | TextureFormat::Rgba8UnormSrgb => data.get(pixel * 4),
        TextureFormat::Bgra8Unorm | TextureFormat::Bgra8UnormSrgb => data.get(pixel * 4 + 2),
        TextureFormat::R16Unorm => data.get(pixel * 2 + 1),
        TextureFormat::Rgba16Unorm => data.get(pixel * 8 + 1),
        _ => None,
    };
    byte.copied().unwrap_or(255)
}

/// Loads a standalone texture file (e.g. PNG) for PBR materials, sharing
/// Phase 14's image decoding path. When `repeat` is true, configures Repeat
/// wrap addressing so UV tiling and real-world scaling tile seamlessly.
pub(crate) fn load_texture_image(path: &Path, is_srgb: bool, repeat: bool) -> Read<Image> {
    if let Some((texture, map)) = crate::textures::find(path) {
        return Ok(crate::textures::image(texture, map, 1024));
    }
    let data = fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let ext = path.extension().and_then(|s| s.to_str()).unwrap_or("");
    let sampler = if repeat {
        ImageSampler::Descriptor(ImageSamplerDescriptor {
            address_mode_u: ImageAddressMode::Repeat,
            address_mode_v: ImageAddressMode::Repeat,
            ..ImageSamplerDescriptor::linear()
        })
    } else {
        ImageSampler::default()
    };
    Image::from_buffer(
        &data,
        ImageType::Extension(ext),
        CompressedImageFormats::NONE,
        is_srgb,
        sampler,
        default(),
    )
    .map_err(|e| format!("Texture {}: {e}", path.display()))
}

/// Packs optional scalar roughness (`G`) and metallic (`B`) maps into
/// glTF/Bevy's linear RGBA8 metallic-roughness layout.
pub(crate) fn pack_metallic_roughness(
    rough: Option<&Image>,
    metal: Option<&Image>,
) -> Option<Image> {
    let base = rough.or(metal)?;
    let w = base.texture_descriptor.size.width;
    let h = base.texture_descriptor.size.height;
    if w == 0 || h == 0 {
        return None;
    }
    let mut out = Vec::with_capacity((w as usize) * (h as usize) * 4);
    for y in 0..h {
        for x in 0..w {
            let g = rough.map_or(255, |img| sample_luma(img, x, y, w, h));
            let b = metal.map_or(255, |img| sample_luma(img, x, y, w, h));
            out.extend_from_slice(&[255, g, b, 255]);
        }
    }
    Some(Image::new(
        Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        out,
        TextureFormat::Rgba8Unorm,
        RenderAssetUsages::default(),
    ))
}

fn mtl(path: &Path, file: &str, model: &mut Model, names: &mut HashMap<String, usize>) -> Read<()> {
    let content = String::from_utf8(dependency(path, file)?).map_err(|e| e.to_string())?;
    let mut i = 0;
    struct PendingPbr {
        rough_explicit: bool,
        metal_explicit: bool,
        rough_map: Option<Image>,
        metal_map: Option<Image>,
    }
    let mut pending: HashMap<usize, PendingPbr> = HashMap::new();
    for line in content.lines() {
        let mut w = line.split('#').next().unwrap().split_whitespace();
        match w.next() {
            Some("newmtl") => {
                i = model.materials.len();
                names.insert(w.collect::<Vec<_>>().join(" "), i);
                model.materials.push(ImportedMaterial::default());
            }
            Some("Kd") => {
                model.materials[i].material.base_color =
                    Color::srgb(float(w.next())?, float(w.next())?, float(w.next())?)
            }
            Some("Ke") => {
                model.materials[i].material.emissive =
                    Color::srgb(float(w.next())?, float(w.next())?, float(w.next())?).to_linear();
            }
            Some("Pm") => {
                model.materials[i].material.metallic = float(w.next())?.clamp(0.0, 1.0);
                pending
                    .entry(i)
                    .or_insert(PendingPbr {
                        rough_explicit: false,
                        metal_explicit: false,
                        rough_map: None,
                        metal_map: None,
                    })
                    .metal_explicit = true;
            }
            Some("Pr") => {
                model.materials[i].material.perceptual_roughness = float(w.next())?.clamp(0.0, 1.0);
                pending
                    .entry(i)
                    .or_insert(PendingPbr {
                        rough_explicit: false,
                        metal_explicit: false,
                        rough_map: None,
                        metal_map: None,
                    })
                    .rough_explicit = true;
            }
            Some("Ns") => {
                let ns = float(w.next())?.max(0.0);
                let state = pending.entry(i).or_insert(PendingPbr {
                    rough_explicit: false,
                    metal_explicit: false,
                    rough_map: None,
                    metal_map: None,
                });
                if !state.rough_explicit {
                    model.materials[i].material.perceptual_roughness =
                        (2.0 / (ns + 2.0)).sqrt().clamp(0.04, 1.0);
                }
            }
            Some("d") => {
                let a = float(w.next())?.clamp(0.0, 1.0);
                model.materials[i].material.base_color.set_alpha(a);
                if a < 1. {
                    model.materials[i].material.alpha_mode = AlphaMode::Blend;
                }
            }
            Some("Tr") => {
                let a = (1.0 - float(w.next())?).clamp(0.0, 1.0);
                model.materials[i].material.base_color.set_alpha(a);
                if a < 1. {
                    model.materials[i].material.alpha_mode = AlphaMode::Blend;
                }
            }
            Some("map_Kd") => {
                if let Some(rel) = mtl_map_path(w) {
                    let img = decode_mtl_image(path, file, &rel, true)?;
                    model.images.push(img);
                    model.materials[i].base_color = Some(model.images.len() - 1);
                }
            }
            Some("map_Bump" | "bump" | "norm") => {
                if let Some(rel) = mtl_map_path(w) {
                    let img = decode_mtl_image(path, file, &rel, false)?;
                    model.images.push(img);
                    model.materials[i].normal = Some(model.images.len() - 1);
                }
            }
            Some("map_Ke") => {
                if let Some(rel) = mtl_map_path(w) {
                    let img = decode_mtl_image(path, file, &rel, true)?;
                    model.images.push(img);
                    model.materials[i].emissive = Some(model.images.len() - 1);
                }
            }
            Some("map_ao" | "map_Ka") => {
                if let Some(rel) = mtl_map_path(w) {
                    let img = decode_mtl_image(path, file, &rel, false)?;
                    model.images.push(img);
                    model.materials[i].occlusion = Some(model.images.len() - 1);
                }
            }
            Some("map_Pr") => {
                if let Some(rel) = mtl_map_path(w) {
                    let img = decode_mtl_image(path, file, &rel, false)?;
                    pending
                        .entry(i)
                        .or_insert(PendingPbr {
                            rough_explicit: false,
                            metal_explicit: false,
                            rough_map: None,
                            metal_map: None,
                        })
                        .rough_map = Some(img);
                }
            }
            Some("map_Pm") => {
                if let Some(rel) = mtl_map_path(w) {
                    let img = decode_mtl_image(path, file, &rel, false)?;
                    pending
                        .entry(i)
                        .or_insert(PendingPbr {
                            rough_explicit: false,
                            metal_explicit: false,
                            rough_map: None,
                            metal_map: None,
                        })
                        .metal_map = Some(img);
                }
            }
            _ => {}
        }
    }
    for (idx, p) in pending {
        if let Some(packed) = pack_metallic_roughness(p.rough_map.as_ref(), p.metal_map.as_ref()) {
            model.images.push(packed);
            model.materials[idx].metallic_roughness = Some(model.images.len() - 1);
            if p.rough_map.is_some() && !p.rough_explicit {
                model.materials[idx].material.perceptual_roughness = 1.0;
            }
            if p.metal_map.is_some() && !p.metal_explicit {
                model.materials[idx].material.metallic = 1.0;
            }
        }
    }
    Ok(())
}

/// Parses DCC/CAD header comments for declared units (e.g. `# Units: cm`,
/// `# metersPerUnit 0.01`) and vertical axis (`# up_axis = Z`, `# z-up`).
fn parse_obj_comment(comment: &str, unit_scale: &mut Option<f32>, z_up: &mut Option<bool>) {
    let lower = comment.to_lowercase();
    let tokens: Vec<&str> = lower
        .split(|c: char| {
            !(c.is_ascii_alphanumeric() || c == '.' || c == '_' || c == '-' || c == '+')
        })
        .filter(|s| !s.is_empty())
        .collect();
    if unit_scale.is_none() {
        for pair in tokens.windows(2) {
            if matches!(
                pair[0],
                "metersperunit" | "meters_per_unit" | "metres_per_unit" | "unit_scale"
            ) && let Ok(v) = pair[1].parse::<f32>()
                && v.is_finite()
                && v > 0.0
            {
                *unit_scale = Some(v);
                break;
            }
        }
    }
    if unit_scale.is_none() && tokens.iter().any(|t| matches!(*t, "unit" | "units")) {
        for &tok in &tokens {
            let scale = match tok {
                "mm" | "millimeter" | "millimeters" | "millimetre" | "millimetres" => Some(0.001),
                "cm" | "centimeter" | "centimeters" | "centimetre" | "centimetres" => Some(0.01),
                "m" | "meter" | "meters" | "metre" | "metres" => Some(1.0),
                "in" | "inch" | "inches" => Some(0.0254),
                "ft" | "foot" | "feet" => Some(0.3048),
                _ => None,
            };
            if let Some(v) = scale {
                *unit_scale = Some(v);
                break;
            }
        }
    }
    if z_up.is_none() {
        if tokens.iter().any(|t| matches!(*t, "z_up" | "z-up")) {
            *z_up = Some(true);
        } else if tokens.iter().any(|t| matches!(*t, "y_up" | "y-up")) {
            *z_up = Some(false);
        } else {
            for i in 0..tokens.len() {
                let axis_token = if matches!(tokens[i], "up_axis" | "up-axis") {
                    tokens.get(i + 1).copied()
                } else if tokens[i] == "up" && tokens.get(i + 1) == Some(&"axis") {
                    tokens.get(i + 2).copied()
                } else {
                    None
                };
                match axis_token {
                    Some("z" | "+z") => {
                        *z_up = Some(true);
                        break;
                    }
                    Some("y" | "+y") => {
                        *z_up = Some(false);
                        break;
                    }
                    _ => {}
                }
            }
        }
    }
}

fn obj(path: &Path) -> Read<Model> {
    let source = fs::read_to_string(path).map_err(|e| e.to_string())?;
    let mut model = Model::default();
    model.materials.push(ImportedMaterial::default());
    let mut names = HashMap::new();
    let (mut pos, mut norm, mut uv) = (Vec::<Vec3>::new(), Vec::<Vec3>::new(), Vec::<Vec2>::new());
    let (mut object, mut group, mut material) = (None, None, 0);
    let mut part = None;
    let mut skipped_non_triangles = 0usize;
    let mut skipped_degenerate = 0usize;
    for (line_no, line) in source.lines().enumerate() {
        if let Some((_, comment)) = line.split_once('#') {
            parse_obj_comment(comment, &mut model.unit_scale, &mut model.z_up);
        }
        let mut w = line.split('#').next().unwrap().split_whitespace();
        let Some(code) = w.next() else { continue };
        match code {
            "v" | "vn" => {
                let p = Vec3::new(float(w.next())?, float(w.next())?, float(w.next())?);
                if code == "v" {
                    pos.push(p);
                } else {
                    norm.push(p.normalize_or_zero());
                }
            }
            "vt" => uv.push(Vec2::new(float(w.next())?, 1. - float(w.next())?)),
            "mtllib" => mtl(
                path,
                &w.collect::<Vec<_>>().join(" "),
                &mut model,
                &mut names,
            )?,
            "usemtl" => {
                material = *names.get(&w.collect::<Vec<_>>().join(" ")).unwrap_or(&0);
                part = None;
            }
            "o" | "g" => {
                let name = w.collect::<Vec<_>>().join(" ");
                if code == "o" {
                    object = Some(model.node(name, None, default(), None));
                    group = None;
                } else {
                    group = Some(model.node(name, object, default(), None));
                }
                part = None;
            }
            "l" | "p" => {
                skipped_non_triangles += 1;
            }
            "f" => {
                let mut face = vec![];
                for vertex in w {
                    let mut fields = vertex.split('/');
                    let p = lookup(&pos, fields.next().unwrap())?;
                    let tex = fields
                        .next()
                        .filter(|s| !s.is_empty())
                        .map(|s| lookup(&uv, s))
                        .transpose()?
                        .unwrap_or_default();
                    let n = fields
                        .next()
                        .filter(|s| !s.is_empty())
                        .map(|s| lookup(&norm, s))
                        .transpose()?
                        .unwrap_or_default();
                    face.push((p, tex, n));
                }
                if !(3..=4096).contains(&face.len()) {
                    return Err(format!("Invalid face on line {}", line_no + 1));
                }
                let normal = face
                    .windows(2)
                    .map(|w| (w[0].0 - face[0].0).cross(w[1].0 - face[0].0))
                    .sum::<Vec3>()
                    .try_normalize();
                // A triangle is kept however thin: the ear clipper is for
                // polygons, and passes over what looks straight to it.
                let (normal, triangles) = match normal {
                    Some(normal) if face.len() == 3 => (normal, vec![[0, 1, 2]]),
                    Some(normal) => {
                        let axis = normal.any_orthonormal_vector();
                        let plane: Vec<_> = face
                            .iter()
                            .map(|v| Vec2::new(v.0.dot(axis), v.0.dot(normal.cross(axis))))
                            .collect();
                        let triangles = triangulate(&plane);
                        if triangles.len() != face.len() - 2 {
                            return Err("Invalid OBJ polygon".into());
                        }
                        (normal, triangles)
                    }
                    // A triangle with no area shows nothing.
                    None if face.len() == 3 => {
                        skipped_degenerate += 1;
                        continue;
                    }
                    None => return Err("Degenerate OBJ face".into()),
                };
                let index = *part.get_or_insert_with(|| {
                    let i = model.parts.len();
                    model.parts.push(Part {
                        mesh: MeshData::default(),
                        tangents: None,
                        material,
                    });
                    model.node(
                        format!("Mesh {}", i + 1),
                        group.or(object),
                        default(),
                        Some(i),
                    );
                    i
                });
                let data = &mut model.parts[index].mesh;
                for i in triangles.into_iter().flatten() {
                    let (p, t, n) = face[i];
                    data.indices.push(data.positions.len() as u32);
                    data.positions.push(p.to_array());
                    data.uvs.push(t.to_array());
                    data.normals.push(n.normalize_or(normal).to_array());
                }
            }
            _ => {}
        }
    }
    if skipped_non_triangles > 0 {
        model.warnings.push(format!(
            "Skipped {skipped_non_triangles} line/point element(s)."
        ));
    }
    if skipped_degenerate > 0 {
        model.warnings.push(format!(
            "Skipped {skipped_degenerate} triangle(s) with no area."
        ));
    }
    for part in &mut model.parts {
        validate(&mut part.mesh)?;
    }
    Ok(model)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn crc32(bytes: &[u8]) -> u32 {
        let mut crc = 0xffff_ffffu32;
        for &b in bytes {
            crc ^= u32::from(b);
            for _ in 0..8 {
                crc = if crc & 1 != 0 {
                    (crc >> 1) ^ 0xedb8_8320
                } else {
                    crc >> 1
                };
            }
        }
        !crc
    }

    fn png_chunk(kind: &[u8; 4], data: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(12 + data.len());
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        out.extend_from_slice(kind);
        out.extend_from_slice(data);
        let mut body = Vec::with_capacity(4 + data.len());
        body.extend_from_slice(kind);
        body.extend_from_slice(data);
        out.extend_from_slice(&crc32(&body).to_be_bytes());
        out
    }

    pub(super) fn png_1x1(rgba: [u8; 4]) -> Vec<u8> {
        let mut out = vec![137, 80, 78, 71, 13, 10, 26, 10];
        let ihdr = [0, 0, 0, 1, 0, 0, 0, 1, 8, 6, 0, 0, 0];
        out.extend(png_chunk(b"IHDR", &ihdr));
        let raw = [0u8, rgba[0], rgba[1], rgba[2], rgba[3]];
        let mut s1 = 1u32;
        let mut s2 = 0u32;
        for &b in &raw {
            s1 = (s1 + u32::from(b)) % 65521;
            s2 = (s2 + s1) % 65521;
        }
        let adler = (s2 << 16) | s1;
        let mut zlib = vec![0x78, 0x01, 0x01, 0x05, 0x00, 0xfa, 0xff];
        zlib.extend_from_slice(&raw);
        zlib.extend_from_slice(&adler.to_be_bytes());
        out.extend(png_chunk(b"IDAT", &zlib));
        out.extend(png_chunk(b"IEND", &[]));
        out
    }

    fn pack_glb(json: &str, bin: &[u8]) -> Vec<u8> {
        let mut padded = json.to_owned();
        while !padded.len().is_multiple_of(4) {
            padded.push(' ');
        }
        let mut bin_padded = bin.to_vec();
        while !bin_padded.len().is_multiple_of(4) {
            bin_padded.push(0);
        }
        let mut glb = b"glTF".to_vec();
        for value in [
            2u32,
            (28 + padded.len() + bin_padded.len()) as u32,
            padded.len() as u32,
        ] {
            glb.extend(value.to_le_bytes());
        }
        glb.extend(b"JSON");
        glb.extend(padded.as_bytes());
        glb.extend((bin_padded.len() as u32).to_le_bytes());
        glb.extend(b"BIN\0");
        glb.extend(bin_padded);
        glb
    }

    fn temp_dir(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("tecta-import-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn minimal_models() {
        let dir = temp_dir("minimal");
        let obj = dir.join("quad.obj");
        fs::write(dir.join("quad.mtl"), "newmtl brick\nKd 1 0 0").unwrap();
        fs::write(&obj,"mtllib quad.mtl\no Wall\ng Panel\nusemtl brick\nv 0 0 0\nv 1 0 0\nv 1 1 0\nv 0 1 0\nvt 0.2 0.3\nf -4/1 -3/1 -2/1 -1/1").unwrap();
        let m = load(&obj).unwrap();
        assert_eq!(m.parts[0].mesh.indices.len(), 6);
        assert_eq!(m.parts[0].mesh.uvs[0], [0.2, 0.7]);
        assert_eq!(m.parts[0].material, 1);
        assert_eq!(m.nodes[2].parent, Some(1));
        fs::write(&obj, "v 0 0 0\nf 1 2 3").unwrap();
        assert!(load(&obj).is_err());
        let bin: Vec<_> = [0f32, 0., 0., 1., 0., 0., 0., 1., 0.]
            .into_iter()
            .flat_map(f32::to_le_bytes)
            .collect();
        let json = r#"{"asset":{"version":"2.0"},"scenes":[{"nodes":[0]}],"nodes":[{"translation":[1,2,3],"mesh":0}],"meshes":[{"primitives":[{"attributes":{"POSITION":0}}]}],"accessors":[{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3","min":[0,0,0],"max":[1,1,0]}],"bufferViews":[{"buffer":0,"byteLength":36}],"buffers":[{"byteLength":36}]}"#;
        fs::write(dir.join("tri.bin"), &bin).unwrap();
        fs::write(
            dir.join("tri.gltf"),
            json.replace("\"buffers\":[{", "\"buffers\":[{\"uri\":\"tri.bin\","),
        )
        .unwrap();
        fs::write(dir.join("tri.glb"), pack_glb(json, &bin)).unwrap();
        for file in ["tri.gltf", "tri.glb"] {
            let model = load(&dir.join(file)).unwrap();
            assert_eq!(model.nodes[0].transform.translation, Vec3::new(1., 2., 3.));
            assert_eq!(model.parts[0].mesh.normals[0], [0., 0., 1.]);
            assert_eq!(model.unit_scale, Some(1.0));
            assert_eq!(model.z_up, Some(false));
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn gltf_pbr_maps_and_tangents() {
        let dir = temp_dir("pbr");
        let mut bin = Vec::new();
        let pos_bytes: Vec<u8> = [0f32, 0., 0., 1., 0., 0., 0., 1., 0.]
            .into_iter()
            .flat_map(f32::to_le_bytes)
            .collect();
        let tan_bytes: Vec<u8> = [1f32, 0., 0., 1., 1., 0., 0., 1., 1., 0., 0., 1.]
            .into_iter()
            .flat_map(f32::to_le_bytes)
            .collect();
        let img_base = png_1x1([200, 100, 50, 255]);
        let img_norm = png_1x1([128, 128, 255, 255]);
        let img_orm = png_1x1([220, 180, 40, 255]);
        let img_emit = png_1x1([255, 200, 0, 255]);

        let push = |buf: &mut Vec<u8>, data: &[u8]| -> (usize, usize) {
            while !buf.len().is_multiple_of(4) {
                buf.push(0);
            }
            let off = buf.len();
            buf.extend_from_slice(data);
            (off, data.len())
        };
        let (p_off, p_len) = push(&mut bin, &pos_bytes);
        let (t_off, t_len) = push(&mut bin, &tan_bytes);
        let (b_off, b_len) = push(&mut bin, &img_base);
        let (n_off, n_len) = push(&mut bin, &img_norm);
        let (o_off, o_len) = push(&mut bin, &img_orm);
        let (e_off, e_len) = push(&mut bin, &img_emit);

        let json = format!(
            r#"{{"asset":{{"version":"2.0"}},"scenes":[{{"nodes":[0]}}],"nodes":[{{"mesh":0}}],"meshes":[{{"primitives":[{{"attributes":{{"POSITION":0,"TANGENT":1}},"material":0}}]}}],"materials":[{{"pbrMetallicRoughness":{{"baseColorTexture":{{"index":0}},"metallicRoughnessTexture":{{"index":2}}}},"normalTexture":{{"index":1}},"occlusionTexture":{{"index":2}},"emissiveTexture":{{"index":3}},"emissiveFactor":[1,1,1]}}],"textures":[{{"source":0}},{{"source":1}},{{"source":2}},{{"source":3}}],"images":[{{"bufferView":2,"mimeType":"image/png"}},{{"bufferView":3,"mimeType":"image/png"}},{{"bufferView":4,"mimeType":"image/png"}},{{"bufferView":5,"mimeType":"image/png"}}],"accessors":[{{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3","min":[0,0,0],"max":[1,1,0]}},{{"bufferView":1,"componentType":5126,"count":3,"type":"VEC4"}}],"bufferViews":[{{"buffer":0,"byteOffset":{p_off},"byteLength":{p_len}}},{{"buffer":0,"byteOffset":{t_off},"byteLength":{t_len}}},{{"buffer":0,"byteOffset":{b_off},"byteLength":{b_len}}},{{"buffer":0,"byteOffset":{n_off},"byteLength":{n_len}}},{{"buffer":0,"byteOffset":{o_off},"byteLength":{o_len}}},{{"buffer":0,"byteOffset":{e_off},"byteLength":{e_len}}}],"buffers":[{{"byteLength":{}}}]}}"#,
            bin.len()
        );
        let path = dir.join("pbr.glb");
        fs::write(&path, pack_glb(&json, &bin)).unwrap();
        let model = load(&path).unwrap();
        let mat = &model.materials[0];
        let base_i = mat.base_color.unwrap();
        let norm_i = mat.normal.unwrap();
        let mr_i = mat.metallic_roughness.unwrap();
        let ao_i = mat.occlusion.unwrap();
        let emit_i = mat.emissive.unwrap();
        // ORM texture is shared linearly between metallic_roughness and occlusion.
        assert_eq!(mr_i, ao_i);
        assert_eq!(model.images.len(), 4);
        assert_eq!(
            model.images[base_i].texture_descriptor.format,
            TextureFormat::Rgba8UnormSrgb
        );
        assert_eq!(
            model.images[emit_i].texture_descriptor.format,
            TextureFormat::Rgba8UnormSrgb
        );
        assert_eq!(
            model.images[norm_i].texture_descriptor.format,
            TextureFormat::Rgba8Unorm
        );
        assert_eq!(
            model.images[mr_i].texture_descriptor.format,
            TextureFormat::Rgba8Unorm
        );
        assert_eq!(model.parts[0].tangents.as_ref().unwrap().len(), 3);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn gltf_non_triangle_primitives_convert_or_warn() {
        let dir = temp_dir("prims");
        let bin: Vec<u8> = [0f32, 0., 0., 1., 0., 0., 0., 1., 0., 1., 1., 0.]
            .into_iter()
            .flat_map(f32::to_le_bytes)
            .collect();
        // mode 5 = TRIANGLE_STRIP, mode 6 = TRIANGLE_FAN, mode 1 = LINES.
        let json = format!(
            r#"{{"asset":{{"version":"2.0"}},"scenes":[{{"nodes":[0]}}],"nodes":[{{"mesh":0}}],"meshes":[{{"primitives":[{{"attributes":{{"POSITION":0}},"mode":5}},{{"attributes":{{"POSITION":0}},"mode":6}},{{"attributes":{{"POSITION":0}},"mode":1}}]}}],"accessors":[{{"bufferView":0,"componentType":5126,"count":4,"type":"VEC3","min":[0,0,0],"max":[1,1,0]}}],"bufferViews":[{{"buffer":0,"byteLength":{}}}],"buffers":[{{"byteLength":{}}}]}}"#,
            bin.len(),
            bin.len()
        );
        let path = dir.join("mixed.glb");
        fs::write(&path, pack_glb(&json, &bin)).unwrap();
        let model = load(&path).unwrap();
        assert_eq!(model.parts.len(), 2);
        assert_eq!(model.parts[0].mesh.indices, vec![0, 1, 2, 2, 1, 3]);
        assert_eq!(model.parts[1].mesh.indices, vec![0, 1, 2, 0, 2, 3]);
        assert_eq!(model.warnings.len(), 1);
        assert!(model.warnings[0].contains("Skipped 1 non-triangle"));

        let lines_only = format!(
            r#"{{"asset":{{"version":"2.0"}},"scenes":[{{"nodes":[0]}}],"nodes":[{{"mesh":0}}],"meshes":[{{"primitives":[{{"attributes":{{"POSITION":0}},"mode":1}}]}}],"accessors":[{{"bufferView":0,"componentType":5126,"count":4,"type":"VEC3","min":[0,0,0],"max":[1,1,0]}}],"bufferViews":[{{"buffer":0,"byteLength":{}}}],"buffers":[{{"byteLength":{}}}]}}"#,
            bin.len(),
            bin.len()
        );
        let lines_path = dir.join("lines.glb");
        fs::write(&lines_path, pack_glb(&lines_only, &bin)).unwrap();
        let err = load(&lines_path).err().unwrap();
        assert!(err.contains("Skipped 1 non-triangle"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn obj_keeps_thin_triangles_and_skips_flat_ones() {
        let path = std::env::temp_dir().join(format!("tecta-thin-{}.obj", std::process::id()));
        // A sliver as TECTA's own exporter wrote it, then one with no area.
        let text = "v 4.987744 16.638 -4.542482\nv 5.0795 16.70928 -4.503533\n\
                    v 5.061159 16.695024 -4.511319\nv 0 0 0\nv 1 0 0\nv 2 0 0\n\
                    f 1 2 3\nf 4 5 6\n";
        fs::write(&path, text).unwrap();
        let model = obj(&path);
        fs::remove_file(&path).unwrap();
        let model = model.unwrap();
        assert_eq!(model.parts[0].mesh.indices.len(), 3);
        assert_eq!(model.warnings, ["Skipped 1 triangle(s) with no area."]);
    }

    #[test]
    fn obj_pbr_maps_units_axes_and_lines() {
        let dir = temp_dir("obj-pbr");
        fs::write(dir.join("base.png"), png_1x1([180, 90, 45, 255])).unwrap();
        fs::write(dir.join("norm.png"), png_1x1([128, 128, 255, 255])).unwrap();
        fs::write(dir.join("rough.png"), png_1x1([120, 120, 120, 255])).unwrap();
        fs::write(dir.join("metal.png"), png_1x1([200, 200, 200, 255])).unwrap();
        fs::write(dir.join("ao.png"), png_1x1([240, 240, 240, 255])).unwrap();
        fs::write(dir.join("emit.png"), png_1x1([255, 128, 0, 255])).unwrap();
        fs::write(
            dir.join("mat.mtl"),
            "newmtl stone\nKd 0.8 0.7 0.6\nKe 0.1 0.2 0.3\nTr 0.2\nmap_Kd base.png\nmap_Bump -bm 1.0 norm.png\nmap_Pr rough.png\nmap_Pm metal.png\nmap_ao ao.png\nmap_Ke emit.png\n",
        )
        .unwrap();
        let obj_path = dir.join("wall.obj");
        fs::write(
            &obj_path,
            "# Units: cm\n# up_axis = Z\nmtllib mat.mtl\nusemtl stone\nv 0 0 0\nv 100 0 0\nv 100 100 0\nv 0 100 0\nvt 0 0\nvt 1 0\nvt 1 1\nvt 0 1\nl 1 2\nf 1/1 2/2 3/3 4/4\n",
        )
        .unwrap();
        let model = load(&obj_path).unwrap();
        assert_eq!(model.unit_scale, Some(0.01));
        assert_eq!(model.z_up, Some(true));
        assert_eq!(model.warnings.len(), 1);
        assert!(model.warnings[0].contains("line/point"));
        let mat = &model.materials[1];
        assert!(mat.base_color.is_some());
        assert!(mat.normal.is_some());
        assert!(mat.occlusion.is_some());
        assert!(mat.emissive.is_some());
        let mr_i = mat.metallic_roughness.unwrap();
        assert_eq!(
            model.images[mr_i].texture_descriptor.format,
            TextureFormat::Rgba8Unorm
        );
        assert_eq!(
            model.images[mr_i].data.as_ref().unwrap(),
            &[255, 120, 200, 255]
        );
        assert_eq!(mat.material.metallic, 1.0);
        assert_eq!(mat.material.perceptual_roughness, 1.0);
        assert_eq!(mat.material.alpha_mode, AlphaMode::Blend);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn extensible_custom_importer_dispatch() {
        struct DummyUsd;
        impl Importer for DummyUsd {
            fn extensions(&self) -> &'static [&'static str] {
                &["usda"]
            }
            fn load(&self, _: &Path) -> Read<Model> {
                let mut m = Model {
                    unit_scale: Some(0.01),
                    z_up: Some(true),
                    ..default()
                };
                m.materials.push(ImportedMaterial::default());
                m.parts.push(Part {
                    mesh: MeshData {
                        positions: vec![[0., 0., 0.], [1., 0., 0.], [0., 1., 0.]],
                        normals: vec![[0., 0., 1.]; 3],
                        uvs: vec![[0., 0.]; 3],
                        indices: vec![0, 1, 2],
                        ..default()
                    },
                    tangents: None,
                    material: 0,
                });
                m.node("Root".into(), None, default(), Some(0));
                Ok(m)
            }
        }
        let custom: [&dyn Importer; 1] = [&DummyUsd];
        let model = load_with(Path::new("scene.USDA"), &custom).unwrap();
        assert_eq!(model.unit_scale, Some(0.01));
        assert_eq!(model.z_up, Some(true));
        let err = load_with(Path::new("scene.stl"), &custom).err().unwrap();
        assert!(err.contains("usda"));
    }
}
