//! The built-in textures. Most are worked out from a description of their
//! surface instead of read from files: colour, relief and roughness come from
//! the same surface, so they always agree. The rest are scans of real ones, in
//! `assets/library/textures` beside the program.
//!
//! A material names one as `builtin:<texture>/<map>` where it would name a
//! file; [`image`] draws it.

mod facade;

use std::f32::consts::FRAC_1_SQRT_2;
use std::path::Path;

use bevy::asset::RenderAssetUsages;
use bevy::image::{
    CompressedImageFormats, ImageAddressMode, ImageFilterMode, ImageSampler,
    ImageSamplerDescriptor, ImageType,
};
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};

const PREFIX: &str = "builtin:";
/// Texels along each side of what materials use.
pub(crate) const SIZE: u32 = 2048;

/// One texture and the size in metres it repeats at.
pub(crate) struct Texture {
    pub name: &'static str,
    pub tile: (f32, f32),
    /// Its colour from afar.
    pub mean: [f32; 3],
    /// What draws it; nothing for a scan.
    surface: Option<fn(&Tile, Vec2) -> Spot>,
}

/// A point of a surface.
#[derive(Clone, Copy)]
struct Spot {
    /// Metres above the surface's plane.
    height: f32,
    /// sRGB.
    color: Vec3,
    rough: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Map {
    Color,
    Normal,
    /// Occlusion, roughness and metal in R, G and B.
    Surface,
}

impl Map {
    const ALL: [(Map, &'static str); 3] = [
        (Map::Color, "color"),
        (Map::Normal, "normal"),
        (Map::Surface, "surface"),
    ];

    pub fn path(self, texture: &str) -> std::path::PathBuf {
        let name = Self::ALL.iter().find(|m| m.0 == self).map_or("", |m| m.1);
        format!("{PREFIX}{texture}/{name}").into()
    }
}

/// Whether `path` names a built-in texture, known here or not.
pub(crate) fn is_builtin(path: &Path) -> bool {
    path.to_str().is_some_and(|p| p.starts_with(PREFIX))
}

/// The texture and map `path` names.
pub(crate) fn find(path: &Path) -> Option<(&'static Texture, Map)> {
    let (name, map) = path.to_str()?.strip_prefix(PREFIX)?.split_once('/')?;
    let texture = TEXTURES.iter().find(|t| t.name == name)?;
    let map = Map::ALL.iter().find(|m| m.1 == map)?.0;
    Some((texture, map))
}

pub(crate) fn named(name: &str) -> Option<&'static Texture> {
    TEXTURES.iter().find(|t| t.name == name)
}

// ---------------------------------------------------------------- drawing

/// The three maps of `texture`, `size` texels a side, with smaller copies
/// for the distance.
pub(crate) fn draw(texture: &Texture, size: u32) -> [Image; 3] {
    let Some(of) = texture.surface else {
        return [Map::Color, Map::Normal, Map::Surface]
            .map(|map| scanned(texture, map, size).unwrap_or_else(|| placeholder(texture, map)));
    };
    let n = size as usize;
    let tile = Tile {
        size: Vec2::from(texture.tile),
    };
    let step = tile.size / size as f32;
    let empty = Spot {
        height: 0.0,
        color: Vec3::ZERO,
        rough: 1.0,
    };
    let mut spots = vec![empty; n * n];
    rows(&mut spots, n, |y, row| {
        for (x, spot) in row.iter_mut().enumerate() {
            *spot = of(&tile, (Vec2::new(x as f32, y as f32) + 0.5) * step);
        }
    });
    let heights: Vec<f32> = spots.iter().map(|s| s.height).collect();
    // How far a point lies below what is round it, near and a little wider.
    let texel = step.x.max(step.y);
    let radii = [0.004, 0.02].map(|r: f32| ((r / texel).round() as usize).clamp(1, n / 8));
    let near = radii.map(|r| blurred(&heights, n, r));
    let mut color = vec![[0u8; 4]; n * n];
    let mut normal = vec![[0u8; 4]; n * n];
    let mut surface = vec![[0u8; 4]; n * n];
    let byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    let open = |i: usize| {
        let sunk = (near[0][i] - heights[i]) / 0.004 + (near[1][i] - heights[i]) / 0.012;
        (1.0 - 0.55 * sunk.max(0.0)).clamp(0.25, 1.0)
    };
    rows(&mut color, n, |y, row| {
        for (x, out) in row.iter_mut().enumerate() {
            let i = y * n + x;
            // Hollows hold a little dirt.
            let c = spots[i].color * (0.72 + 0.28 * open(i));
            *out = [byte(c.x), byte(c.y), byte(c.z), 255];
        }
    });
    rows(&mut normal, n, |y, row| {
        for (x, out) in row.iter_mut().enumerate() {
            let at = |x: usize, y: usize| heights[(y % n) * n + x % n];
            let dx = (at(x + 1, y) - at(x + n - 1, y)) / (2.0 * step.x);
            let dy = (at(x, y + 1) - at(x, y + n - 1)) / (2.0 * step.y);
            // Rows go up a wall, against the map's own second axis.
            let v = Vec3::new(-dx, dy, 1.0).normalize() * 0.5 + 0.5;
            *out = [byte(v.x), byte(v.y), byte(v.z), 255];
        }
    });
    rows(&mut surface, n, |y, row| {
        for (x, out) in row.iter_mut().enumerate() {
            let i = y * n + x;
            *out = [
                byte(open(i)),
                byte(spots[i].rough.clamp(0.04, 1.0)),
                255,
                255,
            ];
        }
    });
    [
        finished(color, size, Map::Color),
        finished(normal, size, Map::Normal),
        finished(surface, size, Map::Surface),
    ]
}

/// One map of a scan, at most `size` texels a side.
fn scanned(texture: &Texture, map: Map, size: u32) -> Option<Image> {
    let kind = Map::ALL.iter().find(|m| m.0 == map)?.1;
    let file = crate::library::bundled::folder()?
        .join("textures")
        .join(format!("{}-{kind}.png", texture.name));
    let image = Image::from_buffer(
        &std::fs::read(file).ok()?,
        ImageType::Extension("png"),
        CompressedImageFormats::NONE,
        map == Map::Color,
        ImageSampler::default(),
        RenderAssetUsages::default(),
    )
    .ok()?;
    let mut n = image.width() as usize;
    let data = image.data?;
    if !n.is_power_of_two() || data.len() != n * n * 4 {
        return None;
    }
    let mut texels: Vec<[u8; 4]> = data.as_chunks::<4>().0.to_vec();
    if map == Map::Normal {
        // Files hold x and y alone; z is what is left of the length.
        for t in &mut texels {
            let [x, y] = [t[0], t[1]].map(|v| f32::from(v) / 127.5 - 1.0);
            let z = (1.0 - x * x - y * y).max(0.0).sqrt();
            t[2] = ((z * 0.5 + 0.5) * 255.0).round() as u8;
        }
    }
    while n > size.max(1) as usize {
        texels = halved(&texels, [n, n], map);
        n /= 2;
    }
    Some(finished(texels, n as u32, map))
}

/// One map, drawn small and at once, for thumbnails and exports of nothing
/// else.
pub(crate) fn image(texture: &Texture, map: Map, size: u32) -> Image {
    let [color, normal, surface] = draw(texture, size);
    match map {
        Map::Color => color,
        Map::Normal => normal,
        Map::Surface => surface,
    }
}

/// A single texel to show until the texture is drawn.
pub(crate) fn placeholder(texture: &Texture, map: Map) -> Image {
    let byte = |v: f32| (v * 255.0).round() as u8;
    let [r, g, b] = texture.mean.map(byte);
    let texel = match map {
        Map::Color => [r, g, b, 255],
        Map::Normal => [128, 128, 255, 255],
        Map::Surface => [255, 210, 255, 255],
    };
    finished(vec![texel], 1, map)
}

/// Runs `f` on every row of `n` items, on some of the processor's cores.
fn rows<T: Send>(items: &mut [T], n: usize, f: impl Fn(usize, &mut [T]) + Sync) {
    let threads = std::thread::available_parallelism().map_or(1, |c| c.get() / 2);
    let band = (items.len() / n).div_ceil(threads.clamp(1, 12)).max(1);
    std::thread::scope(|scope| {
        for (k, chunk) in items.chunks_mut(band * n).enumerate() {
            let f = &f;
            scope.spawn(move || {
                for (y, row) in chunk.chunks_mut(n).enumerate() {
                    f(k * band + y, row);
                }
            });
        }
    });
}

/// The mean over a square of `2r + 1`, wrapping round the edges.
fn blurred(v: &[f32], n: usize, r: usize) -> Vec<f32> {
    let pass = |v: &[f32]| {
        // Along the rows, and turned over: twice makes the square.
        let mut out = vec![0.0; n * n];
        rows(&mut out, n, |y, row| {
            let at = |x: usize| v[(x % n) * n + y];
            let mut sum: f32 = (n - r..=n + r).map(at).sum();
            for (x, o) in row.iter_mut().enumerate() {
                *o = sum / (2 * r + 1) as f32;
                sum += at(n + x + r + 1) - at(n + x - r);
            }
        });
        out
    };
    pass(&pass(v))
}

/// `texels`, so many wide and high, at half the size.
fn halved(texels: &[[u8; 4]], [w, h]: [usize; 2], map: Map) -> Vec<[u8; 4]> {
    let linear = |b: u8| (f32::from(b) / 255.0).powf(2.2);
    let half = (w / 2).max(1);
    let mut next = vec![[0u8; 4]; half * (h / 2).max(1)];
    for (i, out) in next.iter_mut().enumerate() {
        let (x, y) = (i % half * 2, i / half * 2);
        let four = [(0, 0), (1, 0), (0, 1), (1, 1)]
            .map(|(a, b)| texels[(y + b).min(h - 1) * w + (x + a).min(w - 1)]);
        let mean = |k: usize| four.iter().map(|t| f32::from(t[k])).sum::<f32>() / 4.0;
        let [r, g, b] = match map {
            Map::Color => [0, 1, 2].map(|k| {
                let light = four.iter().map(|t| linear(t[k])).sum::<f32>() / 4.0;
                (light.powf(1.0 / 2.2) * 255.0).round() as u8
            }),
            Map::Normal => {
                let v = Vec3::new(mean(0), mean(1), mean(2)) / 127.5 - 1.0;
                let v = (v.normalize_or(Vec3::Z) * 0.5 + 0.5) * 255.0;
                v.round().to_array().map(|c| c as u8)
            }
            Map::Surface => [mean(0), mean(1), mean(2)].map(|c| c.round() as u8),
        };
        *out = [r, g, b, mean(3).round() as u8];
    }
    next
}

/// The texels and after them their smaller copies, and how many sizes there are.
fn with_copies(texels: Vec<[u8; 4]>, mut size: [usize; 2], map: Map) -> (Vec<u8>, u32) {
    let mut data: Vec<u8> = texels.iter().flatten().copied().collect();
    let mut last = texels;
    let mut levels = 1;
    while size != [1, 1] {
        last = halved(&last, size, map);
        data.extend(last.iter().flatten());
        size = size.map(|n| (n / 2).max(1));
        levels += 1;
    }
    (data, levels)
}

/// Gives a model's own picture smaller copies, so that it does not shimmer
/// from afar.
pub(crate) fn add_copies(image: &mut Image, map: Map) {
    let d = &image.texture_descriptor;
    let size = [d.size.width as usize, d.size.height as usize];
    let plain = matches!(
        d.format,
        TextureFormat::Rgba8Unorm | TextureFormat::Rgba8UnormSrgb
    );
    let Some(old) = &image.data else { return };
    if d.mip_level_count != 1 || !plain || old.len() != size[0] * size[1] * 4 || old.is_empty() {
        return;
    }
    let (data, levels) = with_copies(old.as_chunks::<4>().0.to_vec(), size, map);
    image.data = Some(data);
    image.texture_descriptor.mip_level_count = levels;
    if let ImageSampler::Descriptor(s) = &mut image.sampler {
        s.mipmap_filter = ImageFilterMode::Linear;
        s.anisotropy_clamp = 16;
    }
}

/// The image with its smaller copies and a sampler that repeats it.
fn finished(texels: Vec<[u8; 4]>, size: u32, map: Map) -> Image {
    let (data, levels) = with_copies(texels, [size as usize; 2], map);
    let mut image = Image::new_fill(
        Extent3d {
            width: size,
            height: size,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        &[0; 4],
        if map == Map::Color {
            TextureFormat::Rgba8UnormSrgb
        } else {
            TextureFormat::Rgba8Unorm
        },
        RenderAssetUsages::default(),
    );
    image.data = Some(data);
    image.texture_descriptor.mip_level_count = levels;
    image.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
        address_mode_u: ImageAddressMode::Repeat,
        address_mode_v: ImageAddressMode::Repeat,
        mipmap_filter: ImageFilterMode::Linear,
        anisotropy_clamp: 16,
        ..ImageSamplerDescriptor::linear()
    });
    image
}

/// `image` without its smaller copies, for files.
pub(crate) fn largest(image: &Image) -> std::borrow::Cow<'_, Image> {
    use std::borrow::Cow;
    let d = &image.texture_descriptor;
    if d.mip_level_count <= 1 {
        return Cow::Borrowed(image);
    }
    let mut out = image.clone();
    out.texture_descriptor.mip_level_count = 1;
    if let (Some(data), Some(bytes)) = (&mut out.data, d.format.block_copy_size(None)) {
        data.truncate(d.size.width as usize * d.size.height as usize * bytes as usize);
    }
    Cow::Owned(out)
}

// ------------------------------------------------------------ ingredients

fn hash(x: i32, y: i32, seed: u32) -> u32 {
    let mut h = (x as u32).wrapping_mul(0x9e37_79b1)
        ^ (y as u32).wrapping_mul(0x85eb_ca77)
        ^ seed.wrapping_mul(0xc2b2_ae3d);
    h = (h ^ (h >> 15)).wrapping_mul(0x2c1b_3c6d);
    h = (h ^ (h >> 12)).wrapping_mul(0x297a_2d39);
    h ^ (h >> 15)
}

/// A number from 0 to 1 that belongs to a cell.
fn rand(x: i32, y: i32, seed: u32) -> f32 {
    (hash(x, y, seed) >> 8) as f32 / 16_777_216.0
}

fn smooth(a: f32, b: f32, v: f32) -> f32 {
    let t = ((v - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn rgb(r: u8, g: u8, b: u8) -> Vec3 {
    Vec3::new(f32::from(r), f32::from(g), f32::from(b)) / 255.0
}

/// One of `colors`, or something between two that follow each other.
fn among(colors: &[Vec3], t: f32) -> Vec3 {
    let at = t.clamp(0.0, 0.9999) * (colors.len() - 1) as f32;
    let i = at as usize;
    colors[i].lerp(colors[i + 1], at.fract())
}

/// The piece of a surface that repeats.
struct Tile {
    size: Vec2,
}

/// The cell of a net of cells a point is nearest to.
struct Cell {
    /// Distance to the edge towards the next cell, in cells.
    edge: f32,
    /// Distance to its centre, in cells.
    centre: f32,
    id: IVec2,
    /// From the centre.
    from: Vec2,
}

impl Tile {
    /// How many cells of `size` metres fit, a whole number.
    fn cells(&self, size: Vec2) -> IVec2 {
        (self.size / size).round().as_ivec2().max(IVec2::ONE)
    }

    /// Smooth noise from -1 to 1 with features of `size` metres.
    fn noise(&self, p: Vec2, size: Vec2, seed: u32) -> f32 {
        let n = self.cells(size);
        let q = p / self.size * n.as_vec2();
        let cell = q.floor();
        let f = q - cell;
        let c = cell.as_ivec2();
        let corner = |dx: i32, dy: i32| {
            let h = hash((c.x + dx).rem_euclid(n.x), (c.y + dy).rem_euclid(n.y), seed);
            const D: [Vec2; 8] = [
                Vec2::new(1.0, 0.0),
                Vec2::new(-1.0, 0.0),
                Vec2::new(0.0, 1.0),
                Vec2::new(0.0, -1.0),
                Vec2::new(FRAC_1_SQRT_2, FRAC_1_SQRT_2),
                Vec2::new(-FRAC_1_SQRT_2, FRAC_1_SQRT_2),
                Vec2::new(FRAC_1_SQRT_2, -FRAC_1_SQRT_2),
                Vec2::new(-FRAC_1_SQRT_2, -FRAC_1_SQRT_2),
            ];
            D[(h & 7) as usize].dot(f - Vec2::new(dx as f32, dy as f32))
        };
        let u = f * f * f * (f * (f * 6.0 - 15.0) + 10.0);
        let low = corner(0, 0).lerp(corner(1, 0), u.x);
        let high = corner(0, 1).lerp(corner(1, 1), u.x);
        (low.lerp(high, u.y) * 1.5).clamp(-1.0, 1.0)
    }

    /// Noise of `octaves` sizes, each half the one before.
    fn fbm(&self, p: Vec2, size: Vec2, octaves: u32, seed: u32) -> f32 {
        let (mut sum, mut weight, mut total) = (0.0, 1.0, 0.0);
        let mut size = size;
        for i in 0..octaves {
            sum += weight * self.noise(p, size, seed + i * 101);
            total += weight;
            weight *= 0.5;
            size *= 0.5;
        }
        sum / total
    }

    fn cloud(&self, p: Vec2, size: f32, octaves: u32, seed: u32) -> f32 {
        self.fbm(p, Vec2::splat(size), octaves, seed)
    }

    /// Irregular cells about `size` metres large.
    fn cell(&self, p: Vec2, size: Vec2, jitter: f32, seed: u32) -> Cell {
        let n = self.cells(size);
        let q = p / self.size * n.as_vec2();
        let c = q.floor().as_ivec2();
        let mut best = (f32::MAX, IVec2::ZERO, Vec2::ZERO);
        let mut near = [(Vec2::ZERO, IVec2::ZERO); 25];
        let mut k = 0;
        for dy in -2..=2 {
            for dx in -2..=2 {
                let at = c + IVec2::new(dx, dy);
                let id = IVec2::new(at.x.rem_euclid(n.x), at.y.rem_euclid(n.y));
                let shift = Vec2::new(rand(id.x, id.y, seed), rand(id.x, id.y, seed + 1)) - 0.5;
                let from = q - (at.as_vec2() + 0.5 + shift * jitter);
                near[k] = (from, id);
                k += 1;
                if from.length_squared() < best.0 {
                    best = (from.length_squared(), id, from);
                }
            }
        }
        let mut edge = f32::MAX;
        for (from, _) in near {
            let to = best.2 - from;
            let length = to.length();
            if length > 1e-4 {
                // The line halfway to the other centre.
                edge = edge.min((from.length_squared() - best.0) / (2.0 * length));
            }
        }
        Cell {
            edge,
            centre: best.0.sqrt(),
            id: best.1,
            from: best.2,
        }
    }
}

/// A block, brick or board: its number and where in it a point lies.
struct Block {
    id: IVec2,
    /// From its middle, in metres.
    at: Vec2,
    half: Vec2,
}

impl Block {
    fn rand(&self, seed: u32) -> f32 {
        rand(self.id.x, self.id.y, seed)
    }

    /// Distance to its edge, with corners rounded by `r`; below 0 outside.
    fn inside(&self, r: f32) -> f32 {
        let q = self.at.abs() - self.half + r;
        r - (q.max(Vec2::ZERO).length() + q.max_element().min(0.0))
    }

    /// A slight lean of its own: what the height is off by at the point.
    fn lean(&self, amount: f32, seed: u32) -> f32 {
        let tilt = Vec2::new(self.rand(seed), self.rand(seed + 1)) - 0.5;
        (self.at / self.half).dot(tilt) * amount + (self.rand(seed + 2) - 0.5) * amount
    }
}

/// Rows of blocks `width` long, every other row shifted by half of one. Their
/// ends move by up to `loose` of a length.
fn courses(tile: &Tile, p: Vec2, width: f32, height: f32, loose: f32, seed: u32) -> Block {
    let n = tile.cells(Vec2::new(width, height));
    let size = tile.size / n.as_vec2();
    let row = ((p.y / size.y).floor() as i32).rem_euclid(n.y);
    let shift = if row % 2 == 0 { 0.0 } else { 0.5 };
    let x = p.x / size.x - shift;
    let joint = |i: i32| i as f32 + (rand(i.rem_euclid(n.x), row, seed) - 0.5) * loose;
    let mut i = x.floor() as i32;
    if x < joint(i) {
        i -= 1;
    } else if x >= joint(i + 1) {
        i += 1;
    }
    let (a, b) = (joint(i), joint(i + 1));
    Block {
        id: IVec2::new(i.rem_euclid(n.x), row),
        at: Vec2::new(
            (x - (a + b) * 0.5) * size.x,
            (p.y / size.y).rem_euclid(1.0) * size.y - size.y * 0.5,
        ),
        half: Vec2::new((b - a) * size.x, size.y) * 0.5,
    }
}

/// Bricks with a long and a short side by turns in every row, each short one
/// over the middle of a long one.
fn flemish(tile: &Tile, p: Vec2) -> (Block, bool) {
    let n = tile.cells(Vec2::new(0.3375, 0.075));
    let size = tile.size / n.as_vec2();
    let row = ((p.y / size.y).floor() as i32).rem_euclid(n.y);
    let x = p.x / size.x + if row % 2 == 0 { 0.0 } else { 0.5 };
    let i = x.floor();
    let f = x - i;
    let header = f >= 2.0 / 3.0;
    let (a, b) = if header {
        (2.0 / 3.0, 1.0)
    } else {
        (0.0, 2.0 / 3.0)
    };
    let block = Block {
        id: IVec2::new(
            ((i as i32) * 2 + i32::from(header)).rem_euclid(n.x * 2),
            row,
        ),
        at: Vec2::new(
            (f - (a + b) * 0.5) * size.x,
            (p.y / size.y).rem_euclid(1.0) * size.y - size.y * 0.5,
        ),
        half: Vec2::new((b - a) * size.x, size.y) * 0.5,
    };
    (block, header)
}

// --------------------------------------------------------------- surfaces

/// Fine grit and the marks of weather that every stone and brick has.
fn grit(t: &Tile, p: Vec2) -> f32 {
    t.cloud(p, 0.012, 3, 900)
}

/// Small holes of odd shapes, in swarms, about `size` metres apart: 0 none
/// to 1 deep in one.
fn holes(t: &Tile, p: Vec2, size: f32, share: f32, seed: u32) -> f32 {
    let bend = Vec2::new(
        t.cloud(p, size * 0.4, 2, seed + 5),
        t.cloud(p, size * 0.4, 2, seed + 6),
    ) * size
        * 0.2;
    let hole = t.cell(p + bend, Vec2::splat(size), 0.95, seed);
    let swarm = t.cloud(p, size * 14.0, 3, seed + 7) * 0.5;
    let r = rand(hole.id.x, hole.id.y, seed + 3) - 1.0 + share + swarm * share * 2.0;
    if r <= 0.0 {
        return 0.0;
    }
    let wide = 0.05 + (r / share).min(1.5).powi(3) * 0.2;
    (1.0 - smooth(wide * 0.3, wide, hole.centre)) * (0.4 + 0.6 * (r / share).min(1.0))
}

/// Dirt washed down a wall: 0 clean to 1.
fn washed(t: &Tile, p: Vec2) -> f32 {
    let runs = t.fbm(p, Vec2::new(0.09, 1.1), 4, 910);
    let patches = t.cloud(p, 0.8, 4, 920);
    smooth(0.0, 0.9, runs * 0.6 + patches * 0.7 + 0.15)
}

fn stone(t: &Tile, p: Vec2, seed: u32) -> (f32, Vec3) {
    // Beds: layers a little harder or softer than the next.
    let bend = t.cloud(p, 0.5, 3, seed) * 0.05;
    let beds = t.fbm(
        p + Vec2::new(0.0, bend),
        Vec2::new(0.8, 0.045),
        3,
        seed + 10,
    );
    let fleck = t.cloud(p, 0.03, 4, seed + 20);
    let c = among(
        &[
            rgb(172, 154, 124),
            rgb(196, 180, 150),
            rgb(210, 197, 170),
            rgb(219, 208, 184),
        ],
        0.55 + beds * 0.3 + fleck * 0.35,
    );
    // Shells and small holes.
    let pit = holes(t, p, 0.022, 0.2, seed + 30);
    let h = beds * 0.0003 + fleck * 0.00035 + grit(t, p) * 0.00025 - pit * 0.0012;
    (h, c * (1.0 - pit * 0.25))
}

fn limestone(t: &Tile, p: Vec2) -> Spot {
    let (height, c) = stone(t, p, 40);
    let dirt = washed(t, p);
    Spot {
        height,
        color: c.lerp(rgb(128, 118, 100), dirt * 0.18),
        rough: 0.84 + grit(t, p) * 0.06,
    }
}

fn ashlar(t: &Tile, p: Vec2) -> Spot {
    let b = courses(t, p, 0.6, 0.3, 0.3, 60);
    // Every block was cut from another place in the quarry.
    let own = Vec2::new(b.rand(61), b.rand(62)) * t.size;
    let (h, mut c) = stone(t, p + own, 40);
    c *= 0.93 + 0.13 * b.rand(63);
    c = c.lerp(rgb(206, 186, 146), b.rand(64) * 0.35);
    let chips = t.cloud(p, 0.03, 3, 65).max(0.0) * 0.003;
    let d = b.inside(0.004) - 0.0025 - chips;
    let face = smooth(-0.0005, 0.005, d);
    // Fine lines of the chisel, slanting another way on each block.
    let slant = Vec2::from_angle(b.rand(66) * 0.7 - 0.35);
    let along = p.dot(slant.perp());
    let tooled = t.noise(
        Vec2::new(p.x + along * 0.2, p.y),
        Vec2::new(0.004, 0.09),
        67,
    ) * 0.00018;
    let mortar = rgb(176, 166, 146) * (0.93 + 0.1 * grit(t, p));
    let dirt = washed(t, p);
    // Dirt gathers under the upper edge of a joint.
    let shade = (1.0 - smooth(0.0, 0.03, b.at.y + b.half.y)) * 0.25;
    Spot {
        height: (h + tooled + b.lean(0.0012, 68)) * face - (1.0 - face) * 0.004
            + (1.0 - face) * grit(t, p) * 0.0004,
        color: mortar
            .lerp(c, face)
            .lerp(rgb(112, 103, 88), dirt * 0.22 + shade * dirt),
        rough: 0.86 + grit(t, p) * 0.06,
    }
}

fn rusticated(t: &Tile, p: Vec2) -> Spot {
    let b = courses(t, p, 0.8, 0.4, 0.0, 80);
    let own = Vec2::new(b.rand(81), b.rand(82)) * t.size;
    let (h, mut c) = stone(t, p + own, 40);
    c *= 0.94 + 0.12 * b.rand(83);
    let d = b.inside(0.012) - 0.002;
    // A wide sloping channel, a drawn margin, then the rock face.
    let channel = smooth(0.0, 0.026, d);
    let margin = smooth(0.038, 0.062, d + t.cloud(p, 0.05, 2, 84) * 0.006);
    let q = p + own;
    let ridges = 1.0 - t.cloud(q, 0.16, 4, 85).abs() * 2.0;
    let rock = t.cloud(q, 0.22, 5, 86) * 0.012 + ridges * 0.006 + 0.012;
    let dirt = washed(t, p);
    Spot {
        height: h - (1.0 - channel) * 0.022 + margin * rock,
        color: c
            .lerp(rgb(98, 90, 77), (1.0 - channel) * 0.35 + dirt * 0.2)
            .lerp(rgb(226, 216, 194), (margin * ridges.max(0.0)) * 0.12),
        rough: 0.88 + grit(t, p) * 0.06,
    }
}

fn rubble(t: &Tile, p: Vec2) -> Spot {
    let bent = p + Vec2::new(t.cloud(p, 0.12, 3, 100), t.cloud(p, 0.12, 3, 101)) * 0.016;
    let size = Vec2::new(0.25, 0.154);
    let cell = t.cell(bent, size, 0.72, 102);
    let id = cell.id;
    let r = |k: u32| rand(id.x, id.y, k);
    let own = Vec2::new(r(103), r(104)) * t.size;
    let d = cell.edge * size.y - 0.011 + t.cloud(p, 0.02, 3, 105) * 0.003;
    let face = smooth(0.0, 0.016, d);
    let q = p + own;
    let cleft = t.cloud(q, 0.09, 5, 106);
    let palette = [
        rgb(120, 112, 101),
        rgb(158, 146, 126),
        rgb(177, 163, 137),
        rgb(143, 136, 127),
        rgb(164, 139, 108),
    ];
    let c = among(&palette, r(107)) * (0.93 + cleft * 0.16 + t.cloud(q, 0.018, 3, 108) * 0.1);
    let tilt = cell.from.dot(Vec2::new(r(109), r(110)) - 0.5);
    let sand = t.cloud(p, 0.006, 2, 111);
    let mortar = rgb(181, 171, 150) * (0.95 + sand * 0.09 + t.cloud(p, 0.3, 3, 112) * 0.08);
    Spot {
        height: face * (0.012 + cleft * 0.005 + tilt * 0.008) + (1.0 - face) * sand * 0.0007,
        color: mortar.lerp(c, face),
        rough: 0.9 + sand * 0.05,
    }
}

fn marble(t: &Tile, p: Vec2) -> Spot {
    let bent = p + Vec2::new(t.cloud(p, 0.7, 5, 120), t.cloud(p, 0.7, 5, 121)) * 0.28;
    let vein = |size: Vec2, seed: u32, width: f32| {
        1.0 - smooth(0.0, width, t.fbm(bent, size, 3, seed).abs())
    };
    let strong = vein(Vec2::new(0.9, 0.55), 122, 0.05) * smooth(-0.2, 0.5, t.cloud(p, 0.5, 3, 123));
    let fine = vein(Vec2::new(0.3, 0.22), 124, 0.035) * 0.35;
    let cloud = t.cloud(bent, 0.6, 4, 125) * 0.5 + 0.5;
    let c = rgb(240, 238, 233)
        .lerp(rgb(212, 212, 211), cloud * 0.55)
        .lerp(rgb(128, 130, 134), (strong * 0.7 + fine).min(0.85));
    Spot {
        height: t.cloud(p, 0.4, 2, 126) * 0.0001,
        color: c,
        rough: 0.2 + cloud * 0.05,
    }
}

fn granite(t: &Tile, p: Vec2) -> Spot {
    let bent = p + Vec2::new(t.cloud(p, 0.008, 2, 140), t.cloud(p, 0.008, 2, 141)) * 0.003;
    let a = t.cell(bent, Vec2::splat(0.0075), 1.0, 142);
    let b = t.cell(bent, Vec2::splat(0.0045), 1.0, 145);
    let (r, s) = (rand(a.id.x, a.id.y, 148), rand(b.id.x, b.id.y, 149));
    let mut c = match r {
        r if r < 0.42 => rgb(168, 166, 162),
        r if r < 0.72 => rgb(196, 192, 186),
        r if r < 0.86 => rgb(178, 160, 148),
        _ => rgb(120, 119, 119),
    };
    let mica = s > 0.84;
    if mica {
        c = rgb(48, 47, 47);
    }
    c *= 0.95 + t.cloud(p, 0.5, 3, 150) * 0.08;
    Spot {
        height: t.cloud(p, 0.006, 2, 151) * 0.00025,
        color: c,
        rough: if mica { 0.42 } else { 0.62 },
    }
}

fn brick(t: &Tile, p: Vec2, fired: &[Vec3], ends: Vec3, mortar: Vec3, age: f32) -> Spot {
    let (b, header) = flemish(t, p);
    let own = Vec2::new(b.rand(160), b.rand(161)) * t.size;
    let q = p + own;
    let chips = t.cloud(q, 0.028, 4, 162);
    let d = b.inside(0.004) - 0.0048 - chips.max(0.0) * 0.004 * (0.4 + age);
    let face = smooth(-0.0008, 0.0028, d);
    let mottled = t.cloud(q, 0.07, 4, 163);
    let mut c = among(
        fired,
        (b.rand(164) * 0.8 + 0.1 + mottled * 0.22).clamp(0.0, 1.0),
    );
    if header && b.rand(165) > 0.62 {
        c = c.lerp(ends, 0.55 + 0.3 * b.rand(166));
    }
    c *= 0.92 + 0.13 * b.rand(167) + t.cloud(q, 0.009, 3, 168) * 0.12;
    // Sand and small stones in the clay leave holes; the wire cut drags.
    let pit = holes(t, q, 0.014, 0.24, 180);
    c *= 1.0 - pit * 0.35;
    // Salt and lime that came out of the wall.
    let bloom = smooth(0.25, 0.8, t.cloud(p, 0.5, 5, 173)) * age;
    c = c.lerp(rgb(206, 196, 180), bloom * 0.28);
    let sand = t.cloud(p, 0.0055, 2, 174);
    let joint = mortar * (0.95 + sand * 0.12 + t.cloud(p, 0.25, 3, 175) * 0.08);
    let dirt = washed(t, p) * age;
    Spot {
        height: face * (b.lean(0.0018, 176) + chips * 0.0007 + grit(t, q) * 0.0004 - pit * 0.0016)
            - (1.0 - face) * (0.0055 - sand * 0.0006),
        color: joint.lerp(c, face).lerp(rgb(70, 60, 52), dirt * 0.22),
        rough: 0.88 + sand * 0.05,
    }
}

fn red_brick(t: &Tile, p: Vec2) -> Spot {
    brick(
        t,
        p,
        &[
            rgb(124, 54, 40),
            rgb(152, 70, 50),
            rgb(168, 84, 58),
            rgb(178, 98, 70),
        ],
        rgb(84, 48, 44),
        rgb(188, 178, 160),
        0.55,
    )
}

fn stock_brick(t: &Tile, p: Vec2) -> Spot {
    brick(
        t,
        p,
        &[
            rgb(130, 106, 74),
            rgb(168, 142, 98),
            rgb(186, 162, 116),
            rgb(176, 140, 100),
        ],
        rgb(104, 86, 70),
        rgb(166, 158, 142),
        1.0,
    )
}

fn white_brick(t: &Tile, p: Vec2) -> Spot {
    // Limewash over brickwork: it follows the joints and wears off the edges.
    let mut s = red_brick(t, p);
    let worn = smooth(0.42, 0.75, t.cloud(p, 0.22, 5, 190) + grit(t, p) * 0.25);
    let wash = rgb(226, 220, 207) * (0.97 + t.cloud(p, 0.06, 3, 191) * 0.05);
    s.color = wash.lerp(s.color, worn * 0.85);
    s.height *= 0.75;
    s.rough = 0.92;
    s
}

fn lime_render(t: &Tile, p: Vec2) -> Spot {
    // Sweeps of the trowel, crossing each other.
    let bent = p + Vec2::new(t.cloud(p, 0.6, 2, 200), t.cloud(p, 0.6, 2, 201)) * 0.12;
    let sweep =
        t.fbm(bent, Vec2::new(0.4, 0.05), 3, 202) + t.fbm(bent, Vec2::new(0.07, 0.34), 3, 203);
    let wave = t.cloud(p, 0.45, 3, 204);
    let sand = t.cloud(p, 0.004, 2, 205);
    let c = rgb(220, 206, 180).lerp(
        rgb(200, 180, 148),
        (t.cloud(p, 0.7, 5, 206) * 0.6 + 0.35).clamp(0.0, 1.0) * 0.6,
    ) * (0.985 + sweep * 0.03 + sand * 0.03);
    // Hairline cracks here and there.
    let crack = t.cell(bent, Vec2::splat(0.42), 1.0, 207);
    let open = (1.0 - smooth(0.0, 0.0028, crack.edge)) * smooth(0.1, 0.5, t.cloud(p, 0.5, 2, 208));
    Spot {
        height: wave * 0.0016 + sweep * 0.00045 + sand * 0.00016 - open * 0.0006,
        color: (c * (1.0 - open * 0.3)).lerp(rgb(128, 116, 98), washed(t, p) * 0.16),
        rough: 0.9 + sand * 0.05,
    }
}

fn roughcast(t: &Tile, p: Vec2) -> Spot {
    let a = t.cell(p, Vec2::splat(0.011), 1.0, 220);
    let b = t.cell(p, Vec2::splat(0.006), 1.0, 223);
    let lump = |c: &Cell, k: u32| (1.0 - c.centre * 1.5).max(0.0) * rand(c.id.x, c.id.y, k);
    let h = lump(&a, 226) * 0.0042 + lump(&b, 227) * 0.0018;
    let c = rgb(214, 208, 195) * (0.96 + t.cloud(p, 0.6, 4, 228) * 0.05);
    Spot {
        height: h + t.cloud(p, 0.4, 2, 229) * 0.001,
        color: c.lerp(rgb(120, 113, 101), washed(t, p) * 0.2),
        rough: 0.94,
    }
}

/// Wood with its grain along `x`: how dark, and its height.
fn grain(t: &Tile, p: Vec2, seed: u32) -> (f32, f32) {
    let wave = t.fbm(p, Vec2::new(0.9, 0.09), 3, seed);
    // Growth rings cut lengthwise: lines that swell and close.
    let ring = ((wave * 7.0).rem_euclid(1.0) - 0.5).abs() * 2.0;
    let ring = smooth(0.35, 1.0, ring);
    let streak = t.fbm(p, Vec2::new(0.5, 0.006), 3, seed + 10);
    let pore = smooth(0.35, 0.75, t.noise(p, Vec2::new(0.03, 0.0016), seed + 20));
    (
        (ring * 0.4 + streak * 0.35 + 0.3 + pore * 0.3).clamp(0.0, 1.0),
        -ring * 0.00012 - pore * 0.00025 + streak * 0.0001,
    )
}

fn oak(dark: f32, own: f32) -> Vec3 {
    among(
        &[
            rgb(196, 158, 110),
            rgb(178, 136, 88),
            rgb(150, 108, 66),
            rgb(112, 76, 44),
        ],
        dark * 0.75 + own * 0.3 - 0.05,
    )
}

fn boards(t: &Tile, p: Vec2) -> Spot {
    let b = courses(t, p, 1.2, 0.15, 0.55, 240);
    let q = p + Vec2::new(b.rand(241), b.rand(242)) * t.size;
    let (dark, h) = grain(t, q, 243);
    let d = b.inside(0.002);
    let face = smooth(0.0006, 0.0032, d);
    Spot {
        height: h + b.lean(0.0005, 244) - (1.0 - face) * 0.0022,
        color: oak(dark, b.rand(245)) * (0.35 + 0.65 * face),
        rough: 0.42 + dark * 0.16,
    }
}

fn herringbone(t: &Tile, p: Vec2) -> Spot {
    const LONG: i32 = 5;
    let w = t.size.x / 20.0;
    let q = p / w;
    let c = q.floor().as_ivec2();
    let f = q - q.floor();
    let m = (c.x - c.y).rem_euclid(2 * LONG);
    let long = LONG as f32;
    // Lying boards and standing ones take turns along every diagonal.
    let (id, along, across, standing) = if m < LONG {
        (IVec2::new(c.x - m, c.y), m as f32 + f.x, f.y, false)
    } else {
        let k = 2 * LONG - 1 - m;
        (IVec2::new(c.x, c.y - k), k as f32 + f.y, f.x, true)
    };
    let b = Block {
        id: IVec2::new(
            id.x.rem_euclid(20),
            id.y.rem_euclid(20) + if standing { 50 } else { 0 },
        ),
        at: Vec2::new(along - long * 0.5, across - 0.5) * w,
        half: Vec2::new(long, 1.0) * w * 0.5,
    };
    let own = Vec2::new(b.rand(261), b.rand(262)) * t.size;
    let (dark, h) = grain(t, b.at + own, 243);
    let face = smooth(0.0005, 0.0026, b.inside(0.001));
    Spot {
        height: h + b.lean(0.0004, 263) - (1.0 - face) * 0.0018,
        color: oak(dark, b.rand(264) * 1.1) * (0.35 + 0.65 * face),
        rough: 0.34 + dark * 0.14,
    }
}

fn painted_wood(t: &Tile, p: Vec2) -> Spot {
    // Grain and strokes of the brush run up.
    let q = Vec2::new(p.y, p.x);
    let turned = Tile {
        size: Vec2::new(t.size.y, t.size.x),
    };
    let (dark, h) = grain(&turned, q, 280);
    let stroke = turned.fbm(q, Vec2::new(0.35, 0.0035), 3, 290);
    let wear = smooth(0.5, 0.85, t.cloud(p, 0.12, 5, 291));
    let c = rgb(236, 233, 224) * (0.985 + stroke * 0.018 - dark * 0.02);
    Spot {
        height: h * 0.7 + stroke * 0.00007,
        color: c.lerp(rgb(204, 196, 178), wear * 0.25),
        rough: 0.4 + stroke * 0.05 + wear * 0.12,
    }
}

fn weathered_wood(t: &Tile, p: Vec2) -> Spot {
    let b = courses(t, p, 2.4, 0.2, 0.4, 300);
    let q = p + Vec2::new(b.rand(301), b.rand(302)) * t.size;
    let (dark, h) = grain(t, q, 303);
    let split = smooth(0.62, 0.8, t.noise(q, Vec2::new(0.5, 0.008), 304));
    let d = b.inside(0.004) - t.cloud(p, 0.06, 3, 305).max(0.0) * 0.003;
    let face = smooth(0.001, 0.006, d);
    let c = among(
        &[rgb(172, 164, 152), rgb(140, 130, 117), rgb(98, 88, 77)],
        dark * 0.8 + b.rand(306) * 0.25,
    );
    Spot {
        height: h * 4.0 + b.lean(0.003, 307) - split * 0.002 - (1.0 - face) * 0.007,
        color: c * (1.0 - split * 0.55) * (0.25 + 0.75 * face),
        rough: 0.9,
    }
}

/// Rows that lie over the one below: the lower end stands out. `lap` is how
/// far; gives the piece and its height.
fn lapped(t: &Tile, p: Vec2, width: f32, height: f32, lap: f32, seed: u32) -> (Block, f32) {
    let ragged = t.cloud(p, 0.05, 3, seed + 1) * 0.0025;
    let mut b = courses(t, p + Vec2::new(0.0, ragged), width, height, 0.0, seed);
    let up = (b.at.y + b.half.y) / (2.0 * b.half.y);
    // Each hangs a little higher or lower.
    let drop = (b.rand(seed + 2) - 0.5) * 0.06;
    let up = (up - drop).clamp(0.0, 1.0);
    b.at.y = (up * 2.0 - 1.0) * b.half.y;
    let gap = smooth(0.0004, 0.0022, b.half.x - b.at.x.abs() - 0.0008);
    // Falls off quickly at the lower end, so the edge casts a line of shade.
    let edge = smooth(0.0, 0.012, up);
    let h = lap * (1.0 - up) * edge + b.lean(lap * 0.35, seed + 3);
    (b, h * gap - (1.0 - gap) * lap * 0.8)
}

fn slates(t: &Tile, p: Vec2) -> Spot {
    let (b, h) = lapped(t, p, 0.25, 0.2, 0.008, 320);
    let q = p + Vec2::new(b.rand(325), b.rand(326)) * t.size;
    // Split along the bed: flat steps with thin edges.
    let v = t.cloud(q, 0.13, 4, 327) * 4.0;
    let step = v.floor() + smooth(0.0, 0.16, v.fract());
    let c = among(
        &[
            rgb(62, 68, 78),
            rgb(82, 88, 98),
            rgb(96, 100, 106),
            rgb(88, 84, 98),
            rgb(92, 102, 98),
        ],
        b.rand(328) * 0.9 + 0.05,
    ) * (0.95 + t.cloud(q, 0.05, 4, 329) * 0.16);
    let moss = smooth(0.45, 0.8, t.cloud(p, 0.3, 5, 330));
    let gap = h < -0.003;
    Spot {
        height: h + step * 0.0004 + grit(t, q) * 0.0001,
        color: c.lerp(rgb(118, 124, 104), moss * 0.28) * if gap { 0.45 } else { 1.0 },
        rough: 0.55 + moss * 0.25 + grit(t, q) * 0.05,
    }
}

fn clay_tiles(t: &Tile, p: Vec2) -> Spot {
    let (b, h) = lapped(t, p, 0.165, 0.1, 0.011, 340);
    let q = p + Vec2::new(b.rand(345), b.rand(346)) * t.size;
    let c = among(
        &[
            rgb(122, 60, 42),
            rgb(158, 82, 54),
            rgb(176, 98, 64),
            rgb(150, 84, 66),
            rgb(108, 66, 54),
        ],
        b.rand(347) * 0.9 + 0.05 + t.cloud(q, 0.05, 3, 348) * 0.12,
    ) * (0.96 + t.cloud(q, 0.008, 2, 349) * 0.1);
    let lichen = smooth(0.38, 0.7, t.cloud(p, 0.2, 6, 350));
    let x = b.at.x / b.half.x;
    let gap = h < -0.004;
    Spot {
        height: h + (1.0 - x * x) * 0.0022 + grit(t, q) * 0.0003,
        color: c.lerp(rgb(150, 144, 118), lichen * 0.35) * if gap { 0.4 } else { 1.0 },
        rough: 0.86,
    }
}

fn zinc(t: &Tile, p: Vec2) -> Spot {
    let n = (t.size.x / 0.5).round();
    let x = p.x / t.size.x * n;
    let sheet = x.floor() as i32;
    let at = (x.fract() - 0.5) * t.size.x / n;
    // A seam standing up between the sheets.
    let seam = 0.25 - at.abs();
    let ridge = 1.0 - smooth(0.006, 0.013, seam);
    let r = rand(sheet, 0, 360);
    let patina = t.cloud(p + r * 1.7, 0.35, 5, 361);
    let buckle = t.fbm(p, Vec2::new(0.28, 0.7), 2, 362 + sheet as u32 * 7);
    let runs = t.fbm(p, Vec2::new(0.02, 0.9), 3, 363);
    let c = rgb(138, 146, 152)
        .lerp(rgb(104, 112, 120), (patina * 0.7 + 0.4).clamp(0.0, 1.0))
        .lerp(rgb(172, 178, 180), smooth(0.2, 0.8, runs) * 0.25);
    Spot {
        height: ridge * 0.022 + buckle * 0.0011,
        color: c * (0.96 + r * 0.07),
        rough: 0.42 + patina * 0.12,
    }
}

fn setts(t: &Tile, p: Vec2) -> Spot {
    let bent = p + Vec2::new(t.cloud(p, 0.3, 2, 380), t.cloud(p, 0.3, 2, 381)) * 0.02;
    let b = courses(t, bent.rem_euclid(t.size), 0.13, 0.1, 0.35, 382);
    let q = p + Vec2::new(b.rand(383), b.rand(384)) * t.size;
    let worn = t.cloud(q, 0.05, 4, 385);
    let d = b.inside(0.022) - 0.005 + worn * 0.002;
    // Rounded by a century of wheels, not cut to a ridge.
    let round = (b.at / b.half).abs().min(Vec2::ONE);
    let round = Vec2::new(round.x.powi(4), round.y.powi(3));
    let dome = (1.0 - round.x) * (1.0 - round.y) * smooth(-0.004, 0.01, d);
    let c = among(
        &[
            rgb(92, 90, 88),
            rgb(122, 118, 112),
            rgb(140, 132, 122),
            rgb(112, 108, 112),
        ],
        b.rand(386),
    ) * (0.95 + worn * 0.14 + t.cloud(q, 0.007, 2, 387) * 0.12);
    let sand = t.cloud(p, 0.007, 3, 388);
    let moss = smooth(0.0, 0.5, t.cloud(p, 0.4, 4, 389));
    let joint = rgb(98, 88, 74).lerp(rgb(74, 82, 50), moss * 0.7) * (0.95 + sand * 0.2);
    let face = smooth(0.0, 0.007, d);
    Spot {
        height: dome * 0.014
            + face * (worn * 0.0015 + b.lean(0.004, 390))
            + (1.0 - face) * sand * 0.001,
        color: joint.lerp(c, face),
        // Feet have polished the tops.
        rough: 0.92 - dome * 0.34 + worn * 0.08,
    }
}

fn flags(t: &Tile, p: Vec2) -> Spot {
    let b = courses(t, p, 0.8, 0.5, 0.5, 400);
    let q = p + Vec2::new(b.rand(401), b.rand(402)) * t.size;
    let d = b.inside(0.006) - 0.004 - t.cloud(p, 0.04, 3, 403).max(0.0) * 0.004;
    let face = smooth(0.0, 0.007, d);
    let riven = t.cloud(q, 0.3, 5, 404) * 3.0;
    let step = riven.floor() + smooth(0.0, 0.25, riven.fract());
    let c = among(
        &[
            rgb(142, 132, 114),
            rgb(164, 152, 130),
            rgb(150, 146, 136),
            rgb(172, 154, 122),
        ],
        b.rand(405) + t.cloud(q, 0.2, 4, 406) * 0.2,
    ) * (0.96 + t.cloud(q, 0.02, 4, 407) * 0.1);
    let sand = t.cloud(p, 0.006, 2, 408);
    Spot {
        height: face * (step * 0.0009 + b.lean(0.003, 409) + grit(t, q) * 0.0004)
            - (1.0 - face) * (0.007 - sand * 0.0008),
        color: (rgb(112, 103, 86) * (0.95 + sand * 0.12)).lerp(c, face),
        rough: 0.8 + sand * 0.05,
    }
}

fn wrought_iron(t: &Tile, p: Vec2) -> Spot {
    // Hammer marks under old paint.
    let blow = t.cell(p, Vec2::splat(0.022), 1.0, 420);
    let dent = blow.centre * blow.centre;
    let rust = smooth(0.52, 0.8, t.cloud(p, 0.09, 6, 423));
    Spot {
        height: dent * 0.0005 + t.cloud(p, 0.004, 2, 424) * 0.00006 + rust * 0.0001,
        color: (rgb(38, 38, 40) * (1.0 + t.cloud(p, 0.05, 3, 425) * 0.12))
            .lerp(rgb(92, 56, 36), rust * 0.6),
        rough: 0.44 + rust * 0.4 + t.cloud(p, 0.03, 3, 426) * 0.06,
    }
}

fn verdigris(t: &Tile, p: Vec2) -> Spot {
    let runs = t.fbm(p, Vec2::new(0.035, 0.8), 4, 440);
    let patch = t.cloud(p, 0.35, 6, 441);
    let fine = t.cloud(p, 0.03, 4, 443);
    // Bare brown copper is left only where water never stands.
    let bare = smooth(0.18, 0.6, patch * 0.8 + runs * 0.55 + fine * 0.25);
    let c = among(
        &[
            rgb(92, 128, 112),
            rgb(116, 156, 138),
            rgb(134, 172, 154),
            rgb(158, 190, 172),
        ],
        0.5 + runs * 0.45 - patch * 0.25 + fine * 0.2,
    );
    Spot {
        height: fine * 0.00025 - bare * 0.0001,
        color: c.lerp(rgb(96, 82, 62), bare * 0.7),
        rough: 0.82 - bare * 0.25,
    }
}

/// A scan that covers `side` metres.
const fn scan(name: &'static str, side: f32, mean: [f32; 3]) -> Texture {
    Texture {
        name,
        tile: (side, side),
        mean,
        surface: None,
    }
}

/// Every built-in texture. Names are saved with projects: never rename one.
pub(crate) const TEXTURES: &[Texture] = &[
    Texture {
        name: "limestone",
        tile: (2.0, 2.0),
        mean: [0.77, 0.71, 0.6],
        surface: Some(limestone),
    },
    Texture {
        name: "ashlar",
        tile: (2.4, 2.4),
        mean: [0.74, 0.68, 0.56],
        surface: Some(ashlar),
    },
    Texture {
        name: "rusticated",
        tile: (2.4, 2.4),
        mean: [0.72, 0.66, 0.55],
        surface: Some(rusticated),
    },
    Texture {
        name: "rubble",
        tile: (2.0, 2.0),
        mean: [0.6, 0.55, 0.47],
        surface: Some(rubble),
    },
    Texture {
        name: "marble",
        tile: (2.0, 2.0),
        mean: [0.88, 0.87, 0.86],
        surface: Some(marble),
    },
    Texture {
        name: "granite",
        tile: (0.8, 0.8),
        mean: [0.62, 0.61, 0.59],
        surface: Some(granite),
    },
    Texture {
        name: "red-brick",
        tile: (2.025, 2.1),
        mean: [0.58, 0.33, 0.26],
        surface: Some(red_brick),
    },
    Texture {
        name: "stock-brick",
        tile: (2.025, 2.1),
        mean: [0.6, 0.51, 0.38],
        surface: Some(stock_brick),
    },
    Texture {
        name: "limewashed-brick",
        tile: (2.025, 2.1),
        mean: [0.86, 0.83, 0.78],
        surface: Some(white_brick),
    },
    Texture {
        name: "lime-render",
        tile: (2.0, 2.0),
        mean: [0.82, 0.76, 0.65],
        surface: Some(lime_render),
    },
    Texture {
        name: "roughcast",
        tile: (1.2, 1.2),
        mean: [0.78, 0.75, 0.7],
        surface: Some(roughcast),
    },
    Texture {
        name: "painted-wood",
        tile: (1.0, 1.0),
        mean: [0.91, 0.9, 0.86],
        surface: Some(painted_wood),
    },
    Texture {
        name: "oak-boards",
        tile: (2.4, 2.1),
        mean: [0.62, 0.46, 0.3],
        surface: Some(boards),
    },
    Texture {
        name: "oak-herringbone",
        tile: (1.8, 1.8),
        mean: [0.62, 0.46, 0.3],
        surface: Some(herringbone),
    },
    Texture {
        name: "weathered-boards",
        tile: (2.4, 2.4),
        mean: [0.52, 0.49, 0.44],
        surface: Some(weathered_wood),
    },
    Texture {
        name: "slates",
        tile: (2.0, 2.0),
        mean: [0.34, 0.36, 0.39],
        surface: Some(slates),
    },
    Texture {
        name: "clay-tiles",
        tile: (1.98, 2.0),
        mean: [0.57, 0.33, 0.24],
        surface: Some(clay_tiles),
    },
    Texture {
        name: "standing-seam-zinc",
        tile: (2.0, 2.0),
        mean: [0.48, 0.51, 0.54],
        surface: Some(zinc),
    },
    Texture {
        name: "granite-setts",
        tile: (2.08, 2.0),
        mean: [0.43, 0.41, 0.38],
        surface: Some(setts),
    },
    Texture {
        name: "stone-flags",
        tile: (2.4, 2.0),
        mean: [0.6, 0.56, 0.48],
        surface: Some(flags),
    },
    Texture {
        name: "wrought-iron",
        tile: (0.6, 0.6),
        mean: [0.16, 0.15, 0.15],
        surface: Some(wrought_iron),
    },
    Texture {
        name: "verdigris",
        tile: (1.6, 1.6),
        mean: [0.48, 0.62, 0.55],
        surface: Some(verdigris),
    },
    Texture {
        name: "fishscale-copper",
        tile: (1.6, 1.6),
        mean: [0.52, 0.36, 0.26],
        surface: Some(facade::fishscale_copper),
    },
    Texture {
        name: "fishscale-slate",
        tile: (2.0, 2.0),
        mean: [0.31, 0.32, 0.35],
        surface: Some(facade::fishscale_slate),
    },
    Texture {
        name: "cedar-shakes",
        tile: (1.96, 2.0),
        mean: [0.49, 0.36, 0.25],
        surface: Some(facade::cedar_shakes),
    },
    Texture {
        name: "charred-timber",
        tile: (1.4, 1.4),
        mean: [0.12, 0.12, 0.12],
        surface: Some(facade::charred_timber),
    },
    Texture {
        name: "board-batten",
        tile: (2.4, 2.4),
        mean: [0.8, 0.8, 0.76],
        surface: Some(facade::board_batten),
    },
    Texture {
        name: "timber-slats",
        tile: (1.2, 1.2),
        mean: [0.42, 0.28, 0.18],
        surface: Some(facade::timber_slats),
    },
    Texture {
        name: "oiled-teak",
        tile: (1.0, 1.0),
        mean: [0.56, 0.36, 0.21],
        surface: Some(facade::oiled_teak),
    },
    Texture {
        name: "corrugated-metal",
        tile: (1.52, 1.52),
        mean: [0.55, 0.57, 0.59],
        surface: Some(facade::corrugated_metal),
    },
    Texture {
        name: "weathering-steel",
        tile: (2.4, 2.4),
        mean: [0.42, 0.26, 0.18],
        surface: Some(facade::weathering_steel),
    },
    Texture {
        name: "aged-bronze",
        tile: (0.8, 0.8),
        mean: [0.32, 0.24, 0.16],
        surface: Some(facade::aged_bronze),
    },
    Texture {
        name: "board-concrete",
        tile: (2.4, 2.4),
        mean: [0.6, 0.59, 0.56],
        surface: Some(facade::board_concrete),
    },
    Texture {
        name: "concrete-panels",
        tile: (2.4, 2.4),
        mean: [0.6, 0.59, 0.57],
        surface: Some(facade::concrete_panels),
    },
    Texture {
        name: "travertine",
        tile: (2.4, 2.4),
        mean: [0.84, 0.77, 0.66],
        surface: Some(facade::travertine),
    },
    Texture {
        name: "ledge-stone",
        tile: (1.8, 1.8),
        mean: [0.44, 0.4, 0.35],
        surface: Some(facade::ledge_stone),
    },
    Texture {
        name: "long-brick",
        tile: (1.92, 2.0),
        mean: [0.28, 0.25, 0.24],
        surface: Some(facade::long_brick),
    },
    Texture {
        name: "glazed-tile",
        tile: (1.6, 1.6),
        mean: [0.15, 0.34, 0.3],
        surface: Some(facade::glazed_tile),
    },
    Texture {
        name: "trowelled-stucco",
        tile: (2.0, 2.0),
        mean: [0.86, 0.81, 0.72],
        surface: Some(facade::trowelled_stucco),
    },
    Texture {
        name: "herringbone-brick",
        tile: (1.35, 1.35),
        mean: [0.52, 0.31, 0.24],
        surface: Some(facade::herringbone_brick),
    },
    Texture {
        name: "cobblestones",
        tile: (1.76, 1.76),
        mean: [0.44, 0.4, 0.36],
        surface: Some(facade::cobblestones),
    },
    Texture {
        name: "checkered-tiles",
        tile: (1.68, 1.68),
        mean: [0.51, 0.49, 0.46],
        surface: Some(facade::checkered_tiles),
    },
    scan("aged-oak", 0.5, [0.42, 0.38, 0.34]),
    scan("old-planks", 2.0, [0.38, 0.33, 0.28]),
    scan("oak", 1.8, [0.63, 0.49, 0.34]),
    scan("walnut", 1.8, [0.54, 0.41, 0.32]),
    scan("dark-oak", 0.6, [0.26, 0.19, 0.13]),
    scan("peeling-paint", 0.8, [0.28, 0.26, 0.23]),
    scan("sandstone", 2.0, [0.44, 0.38, 0.32]),
    scan("castle-stone", 2.0, [0.63, 0.51, 0.38]),
    scan("white-stone-blocks", 2.0, [0.7, 0.64, 0.56]),
    scan("grey-stone-wall", 1.7, [0.44, 0.4, 0.37]),
    scan("old-plaster", 2.0, [0.77, 0.75, 0.7]),
    scan("clay-plaster", 2.0, [0.45, 0.35, 0.24]),
    scan("thatch", 1.0, [0.5, 0.42, 0.31]),
    scan("medieval-brick", 2.0, [0.51, 0.39, 0.31]),
    scan("worn-roof-tiles", 2.5, [0.57, 0.31, 0.17]),
    scan("dark-red-brick", 1.0, [0.42, 0.33, 0.29]),
    scan("crumbling-plaster", 1.9, [0.58, 0.51, 0.44]),
    scan("cast-concrete", 2.2, [0.55, 0.55, 0.53]),
    scan("painted-iron", 1.0, [0.86, 0.86, 0.86]),
    scan("canvas", 0.3, [0.89, 0.89, 0.89]),
    scan("forged-iron", 0.6, [0.25, 0.25, 0.25]),
    scan("rusted-iron", 0.8, [0.65, 0.53, 0.45]),
    scan("lead", 0.8, [0.65, 0.69, 0.7]),
    scan("brushed-steel", 0.6, [0.76, 0.77, 0.79]),
    scan("old-brass", 0.5, [0.98, 0.87, 0.6]),
    scan("bronze", 0.6, [0.42, 0.32, 0.26]),
    scan("green-copper", 0.8, [0.55, 0.72, 0.67]),
    scan("black-steel", 0.5, [0.18, 0.18, 0.21]),
    scan("leaf", 0.12, [0.7, 0.75, 0.62]),
];

#[cfg(test)]
mod tests {
    use super::*;

    fn texel(image: &Image, x: u32, y: u32) -> [f32; 3] {
        let i = ((y * image.width() + x) * 4) as usize;
        let data = image.data.as_ref().unwrap();
        [0, 1, 2].map(|k| f32::from(data[i + k]) / 255.0)
    }

    #[test]
    fn every_texture_repeats_without_a_seam_and_looks_as_it_says() {
        const N: u32 = 256;
        for t in TEXTURES {
            let [color, normal, surface] = draw(t, N);
            let mut sum = [0.0; 3];
            // Steps from one row or column to the next, inside and over the edge.
            let (mut across, mut inside) = (0.0, 0.0f32);
            for a in 0..N {
                for b in 0..N {
                    let c = texel(&color, a, b);
                    (0..3).for_each(|k| sum[k] += c[k] / (N * N) as f32);
                }
                let diff =
                    |p: [f32; 3], q: [f32; 3]| (0..3).map(|k| (p[k] - q[k]).abs()).sum::<f32>();
                across += diff(texel(&color, 0, a), texel(&color, N - 1, a));
                across += diff(texel(&color, a, 0), texel(&color, a, N - 1));
                let mut most = 0.0f32;
                for k in [31, 77, 102, 150, 201] {
                    most = most.max(diff(texel(&color, k, a), texel(&color, k + 1, a)));
                    most = most.max(diff(texel(&color, a, k), texel(&color, a, k + 1)));
                }
                inside += most * 2.0;
            }
            assert!(
                across <= inside * 1.3 + 2.0,
                "{}: {across} {inside}",
                t.name
            );
            for k in 0..3 {
                assert!(
                    (sum[k] - t.mean[k]).abs() < 0.09,
                    "{}: mean {sum:?}, said {:?}",
                    t.name,
                    t.mean
                );
            }
            // Mostly flat, and rough within reason.
            let z: f32 = (0..N).map(|a| texel(&normal, a, a)[2]).sum::<f32>() / N as f32;
            assert!(z > 0.85, "{}: {z}", t.name);
            assert!(texel(&surface, 5, 9)[1] > 0.1, "{}", t.name);
        }
    }

    #[test]
    fn scans_are_read_and_a_missing_one_is_plain() {
        for t in TEXTURES.iter().filter(|t| t.surface.is_none()) {
            for (map, _) in Map::ALL {
                let image = scanned(t, map, 512).unwrap_or_else(|| panic!("{} {map:?}", t.name));
                assert_eq!(image.width(), 512, "{}", t.name);
            }
        }
        let gone = scan("gone", 1.0, [0.5; 3]);
        assert_eq!(draw(&gone, 256).map(|i| i.width()), [1; 3]);
    }

    #[test]
    fn smaller_copies_follow_and_are_left_out_of_files() {
        let t = named("ashlar").unwrap();
        let image = image(t, Map::Color, 64);
        assert_eq!(image.texture_descriptor.mip_level_count, 7);
        let texels: u32 = (0..7).map(|k| (64u32 >> k).pow(2)).sum();
        assert_eq!(image.data.as_ref().unwrap().len() as u32, texels * 4);
        let file = largest(&image);
        assert_eq!(file.data.as_ref().unwrap().len(), 64 * 64 * 4);
        assert_eq!(file.texture_descriptor.mip_level_count, 1);
    }

    #[test]
    fn a_models_own_picture_gets_smaller_copies_and_keeps_its_holes() {
        let picture = |w: u32, h: u32| {
            let size = Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            };
            let texel = [200, 100, 50, 0];
            let format = TextureFormat::Rgba8UnormSrgb;
            let usage = RenderAssetUsages::default();
            Image::new_fill(size, TextureDimension::D2, &texel, format, usage)
        };
        let mut square = picture(8, 8);
        add_copies(&mut square, Map::Color);
        assert_eq!(square.texture_descriptor.mip_level_count, 4);
        let data = square.data.as_ref().unwrap();
        assert_eq!(data.len(), (64 + 16 + 4 + 1) * 4);
        assert_eq!(data[data.len() - 1], 0);
        let mut long = picture(3, 9);
        add_copies(&mut long, Map::Color);
        assert_eq!(long.texture_descriptor.mip_level_count, 4);
        let data = long.data.as_ref().unwrap();
        assert_eq!(data.len(), (27 + 4 + 2 + 1) * 4);
        // Every copy keeps the colour, the last one too.
        assert!(
            data.as_chunks::<4>()
                .0
                .iter()
                .all(|t| t[0].abs_diff(200) <= 1)
        );
    }

    #[test]
    fn names_are_found_again() {
        for t in TEXTURES {
            for (map, _) in Map::ALL {
                let path = map.path(t.name);
                assert!(is_builtin(&path));
                let (found, kind) = find(&path).unwrap();
                assert_eq!((found.name, kind), (t.name, map));
            }
        }
        assert!(find(Path::new("builtin:gone/color")).is_none());
        assert!(is_builtin(Path::new("builtin:gone/color")));
        assert!(!is_builtin(Path::new(r"C:\textures\color.png")));
    }
}
