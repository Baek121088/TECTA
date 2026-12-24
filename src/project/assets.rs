//! Portable fallback data for static / imported shapes only. Each mesh,
//! material and texture is stored once, even across repeated placements.
use super::{
    Fallible,
    codec::{Pixels, cases, record},
};
use crate::{
    library::bundled::{self, KnownImages},
    materials::MaterialCache,
    textures,
};
use bevy::{
    asset::RenderAssetUsages,
    image::{ImageAddressMode, ImageSampler, ImageSamplerDescriptor},
    mesh::{PrimitiveTopology, VertexAttributeValues},
    prelude::*,
    render::render_resource::{Extent3d, TextureDimension, TextureFormat},
};
use std::{collections::HashMap, path::PathBuf};

#[derive(Resource, Default)]
pub(super) struct Sources(pub HashMap<AssetId<Mesh>, PathBuf>);

pub(super) struct Shape {
    pub source: Option<PathBuf>,
    positions: Vec<[f32; 3]>,
    normals: Vec<[f32; 3]>,
    uv: Vec<[f32; 2]>,
    tangents: Option<Vec<[f32; 4]>>,
    colors: Option<Vec<[f32; 4]>>,
    indices: Vec<u32>,
}
record!(Shape {
    source,
    positions,
    normals,
    uv,
    tangents,
    colors,
    indices
});

impl Shape {
    fn capture(mesh: &Mesh, source: Option<PathBuf>) -> Fallible<Self> {
        let Some(VertexAttributeValues::Float32x3(positions)) =
            mesh.attribute(Mesh::ATTRIBUTE_POSITION)
        else {
            return Err("Its shape has no points".into());
        };
        if mesh.primitive_topology() != PrimitiveTopology::TriangleList {
            return Err("Only plain shapes made of triangles can be saved".into());
        }
        let normals = match mesh.attribute(Mesh::ATTRIBUTE_NORMAL) {
            Some(VertexAttributeValues::Float32x3(n)) => n.clone(),
            _ => Vec::new(),
        };
        let uv = match mesh.attribute(Mesh::ATTRIBUTE_UV_0) {
            Some(VertexAttributeValues::Float32x2(v)) => v.clone(),
            _ => vec![[0.; 2]; positions.len()],
        };
        let four = |attr| match mesh.attribute(attr) {
            Some(VertexAttributeValues::Float32x4(v)) => Some(v.clone()),
            _ => None,
        };
        let indices = match mesh.indices() {
            Some(i) => i.iter().map(|v| v as u32).collect(),
            None => (0..positions.len() as u32).collect(),
        };
        Ok(Self {
            source,
            positions: positions.clone(),
            normals,
            uv,
            tangents: four(Mesh::ATTRIBUTE_TANGENT),
            colors: four(Mesh::ATTRIBUTE_COLOR),
            indices,
        })
    }

    fn valid(&self) -> bool {
        let n = self.positions.len();
        n > 0
            && !self.indices.is_empty()
            && self.indices.len().is_multiple_of(3)
            && self.indices.iter().all(|&i| (i as usize) < n)
            && self.uv.len() == n
            && (self.normals.is_empty() || self.normals.len() == n)
            && self.tangents.as_ref().is_none_or(|v| v.len() == n)
            && self.colors.as_ref().is_none_or(|v| v.len() == n)
    }

    fn build(self) -> Mesh {
        let mut mesh = crate::walls::build_mesh(crate::walls::geometry::MeshData {
            positions: self.positions,
            normals: self.normals,
            uvs: self.uv,
            indices: self.indices,
            ..default()
        });
        if mesh
            .attribute(Mesh::ATTRIBUTE_NORMAL)
            .is_some_and(|a| a.is_empty())
        {
            mesh.compute_smooth_normals();
        }
        if let Some(v) = self.tangents {
            mesh.insert_attribute(Mesh::ATTRIBUTE_TANGENT, v);
        }
        if let Some(v) = self.colors {
            mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, v);
        }
        mesh
    }
}

struct Finish {
    color: [f32; 4],
    emissive: [f32; 4],
    roughness: f32,
    metallic: f32,
    reflectance: f32,
    alpha: Alpha,
    double_sided: bool,
    unlit: bool,
    textures: [Option<usize>; 5],
}
enum Alpha {
    Opaque,
    Blend,
    Mask(f32),
}
cases!(Alpha {Opaque,Blend,Mask(cutoff)});
record!(Finish {
    color,
    emissive,
    roughness,
    metallic,
    reflectance,
    alpha,
    double_sided,
    unlit,
    textures
});

impl Finish {
    fn build(self, images: &[Handle<Image>]) -> StandardMaterial {
        let [
            base_color_texture,
            normal_map_texture,
            metallic_roughness_texture,
            occlusion_texture,
            emissive_texture,
        ] = self.textures.map(|v| v.map(|i| images[i].clone()));
        StandardMaterial {
            base_color: Color::LinearRgba(LinearRgba::from_f32_array(self.color)),
            emissive: LinearRgba::from_f32_array(self.emissive),
            perceptual_roughness: self.roughness,
            metallic: self.metallic,
            reflectance: self.reflectance,
            double_sided: self.double_sided,
            cull_mode: if self.double_sided {
                None
            } else {
                StandardMaterial::default().cull_mode
            },
            unlit: self.unlit,
            alpha_mode: match self.alpha {
                Alpha::Opaque => AlphaMode::Opaque,
                Alpha::Blend => AlphaMode::Blend,
                Alpha::Mask(t) => AlphaMode::Mask(t),
            },
            base_color_texture,
            normal_map_texture,
            metallic_roughness_texture,
            occlusion_texture,
            emissive_texture,
            ..default()
        }
    }
}

struct Texture {
    width: u32,
    height: u32,
    format: String,
    repeat: bool,
    data: Pixels,
}
record!(Texture {
    width,
    height,
    format,
    repeat,
    data
});

impl Texture {
    fn capture(img: &Image) -> Fallible<Self> {
        let img = &*crate::textures::largest(img);
        let d = &img.texture_descriptor;
        Ok(Self {
            width: d.size.width,
            height: d.size.height,
            format: format!("{:?}", d.format),
            repeat: matches!(&img.sampler,ImageSampler::Descriptor(s) if matches!(s.address_mode_u,ImageAddressMode::Repeat)),
            data: Pixels(img.data.clone().ok_or("Texture data unavailable")?),
        })
    }
    /// One that TECTA has itself, by its name alone.
    fn named(name: &str) -> Self {
        Self {
            width: 0,
            height: 0,
            format: name.to_owned(),
            repeat: true,
            data: Pixels(Vec::new()),
        }
    }
    fn is_named(&self) -> bool {
        self.data.0.is_empty() && bundled::is_name(&self.format)
    }
    fn format(&self) -> Fallible<TextureFormat> {
        use TextureFormat::*;
        let (format, bpp) = match self.format.as_str() {
            "R8Unorm" => (R8Unorm, 1),
            "Rg8Unorm" => (Rg8Unorm, 2),
            "Rgba8UnormSrgb" => (Rgba8UnormSrgb, 4),
            "Rgba8Unorm" => (Rgba8Unorm, 4),
            "Bgra8UnormSrgb" => (Bgra8UnormSrgb, 4),
            "Bgra8Unorm" => (Bgra8Unorm, 4),
            "R16Unorm" => (R16Unorm, 2),
            "Rg16Unorm" => (Rg16Unorm, 4),
            "Rgba16Unorm" => (Rgba16Unorm, 8),
            "Rgba16Float" => (Rgba16Float, 8),
            "Rgba32Float" => (Rgba32Float, 16),
            _ => return Err(format!("Unsupported project texture {}", self.format)),
        };
        if self.width == 0
            || self.height == 0
            || self.width > 32768
            || self.height > 32768
            || self.width as usize * self.height as usize * bpp != self.data.0.len()
        {
            return Err("Invalid texture size".into());
        }
        Ok(format)
    }
    fn build(self) -> Fallible<Image> {
        let format = self.format()?;
        let mut image = Image::new(
            Extent3d {
                width: self.width,
                height: self.height,
                depth_or_array_layers: 1,
            },
            TextureDimension::D2,
            self.data.0,
            format,
            RenderAssetUsages::default(),
        );
        if self.repeat {
            image.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
                address_mode_u: ImageAddressMode::Repeat,
                address_mode_v: ImageAddressMode::Repeat,
                ..ImageSamplerDescriptor::linear()
            });
        }
        Ok(image)
    }
}

#[derive(Default)]
pub(super) struct Table {
    pub shapes: Vec<Shape>,
    finishes: Vec<Finish>,
    textures: Vec<Texture>,
}
record!(Table {
    shapes,
    finishes,
    textures
});

pub(super) struct Restored {
    pub meshes: Vec<Handle<Mesh>>,
    pub materials: Vec<Handle<StandardMaterial>>,
    pub sources: Sources,
}

impl Table {
    pub fn validate(&self) -> Fallible<()> {
        if self.shapes.iter().any(|s| !s.valid())
            || self
                .finishes
                .iter()
                .flat_map(|f| f.textures.iter().flatten())
                .any(|&i| i >= self.textures.len())
        {
            return Err("Invalid mesh or texture reference".into());
        }
        for img in self.textures.iter().filter(|i| !i.is_named()) {
            img.format()?;
        }
        Ok(())
    }
    pub fn contains(&self, mesh: Option<usize>, material: Option<usize>) -> bool {
        mesh.is_none_or(|i| i < self.shapes.len())
            && material.is_none_or(|i| i < self.finishes.len())
    }
    pub fn restore(self, world: &mut World) -> Fallible<Restored> {
        // Built-in textures are drawn, not read, and shared with the rest.
        let drawn: Vec<_> = self
            .textures
            .iter()
            .map(|t| t.is_named().then(|| textures::find(t.format.as_ref()))?)
            .collect();
        let mut pictures = bundled::Pictures::default();
        let images = self
            .textures
            .into_iter()
            .map(|t| {
                if t.is_named() {
                    Ok((pictures.get(&t.format), Some(t.format)))
                } else {
                    Ok((t.build()?, None))
                }
            })
            .collect::<Fallible<Vec<_>>>()?;
        let images: Vec<_> = images
            .into_iter()
            .map(|(image, name)| {
                let image = world.resource_mut::<Assets<Image>>().add(image);
                if let Some(name) = name {
                    world
                        .get_resource_or_init::<KnownImages>()
                        .keep(&image, name);
                }
                image
            })
            .collect();
        let materials = self
            .finishes
            .into_iter()
            .map(|f| {
                let texture = f.textures[0].and_then(|i| drawn[i]).map(|t| t.0);
                let material = f.build(&images);
                let Some(texture) = texture else {
                    return world
                        .resource_mut::<Assets<StandardMaterial>>()
                        .add(material);
                };
                world.init_resource::<MaterialCache>();
                world.resource_scope(|world, mut known: Mut<KnownImages>| {
                    world.resource_scope(|world, mut cache: Mut<MaterialCache>| {
                        world.resource_scope(|world, mut images: Mut<Assets<Image>>| {
                            let mut materials = world.resource_mut::<Assets<StandardMaterial>>();
                            known.dress(material, texture, &mut cache, &mut images, &mut materials)
                        })
                    })
                })
            })
            .collect();
        let mut sources = Sources::default();
        let meshes = self
            .shapes
            .into_iter()
            .map(|mut s| {
                let source = s.source.take();
                let h = world.resource_mut::<Assets<Mesh>>().add(s.build());
                if let Some(path) = source {
                    sources.0.insert(h.id(), path);
                }
                h
            })
            .collect();
        Ok(Restored {
            meshes,
            materials,
            sources,
        })
    }
}

#[derive(Default)]
pub(super) struct Index {
    pub table: Table,
    pub sources: HashMap<AssetId<Mesh>, PathBuf>,
    meshes: HashMap<AssetId<Mesh>, usize>,
    materials: HashMap<AssetId<StandardMaterial>, usize>,
    images: HashMap<AssetId<Image>, usize>,
}

impl Index {
    pub fn mesh(&mut self, world: &World, h: &Handle<Mesh>) -> Fallible<usize> {
        if let Some(&i) = self.meshes.get(&h.id()) {
            return Ok(i);
        }
        let mesh = world
            .resource::<Assets<Mesh>>()
            .get(h)
            .ok_or("Its shape is not available")?;
        let shape = Shape::capture(mesh, self.sources.get(&h.id()).cloned())?;
        let i = self.table.shapes.len();
        self.table.shapes.push(shape);
        self.meshes.insert(h.id(), i);
        Ok(i)
    }
    pub fn material(&mut self, world: &World, h: &Handle<StandardMaterial>) -> Fallible<usize> {
        if let Some(&i) = self.materials.get(&h.id()) {
            return Ok(i);
        }
        let m = world
            .resource::<Assets<StandardMaterial>>()
            .get(h)
            .ok_or("Material unavailable")?;
        let mut textures = [None; 5];
        for (slot, handle) in textures.iter_mut().zip([
            &m.base_color_texture,
            &m.normal_map_texture,
            &m.metallic_roughness_texture,
            &m.occlusion_texture,
            &m.emissive_texture,
        ]) {
            if let Some(h) = handle {
                if let Some(&i) = self.images.get(&h.id()) {
                    *slot = Some(i);
                } else {
                    let img = world
                        .resource::<Assets<Image>>()
                        .get(h)
                        .ok_or("Texture unavailable")?;
                    let i = self.table.textures.len();
                    let known = world.get_resource::<KnownImages>();
                    let texture = match known.and_then(|k| k.name(h)) {
                        Some(name) => Texture::named(name),
                        None => Texture::capture(img)?,
                    };
                    self.table.textures.push(texture);
                    self.images.insert(h.id(), i);
                    *slot = Some(i);
                }
            }
        }
        let i = self.table.finishes.len();
        self.materials.insert(h.id(), i);
        self.table.finishes.push(Finish {
            color: m.base_color.to_linear().to_f32_array(),
            emissive: m.emissive.to_f32_array(),
            roughness: m.perceptual_roughness,
            metallic: m.metallic,
            reflectance: m.reflectance,
            alpha: match m.alpha_mode {
                AlphaMode::Opaque => Alpha::Opaque,
                AlphaMode::Mask(t) => Alpha::Mask(t),
                _ => Alpha::Blend,
            },
            double_sided: m.double_sided || m.cull_mode.is_none(),
            unlit: m.unlit,
            textures,
        });
        Ok(i)
    }
}
