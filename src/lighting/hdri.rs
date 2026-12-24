//! HDRI environment loading for skybox and real-time image-based lighting (IBL).
//!
//! Decodes equirectangular environment images into power-of-two `Rgba16Float`
//! cubemaps compatible with Bevy's [`Skybox`] and [`GeneratedEnvironmentMapLight`].
//!
//! Format support (without adding Cargo dependencies or features):
//! - **PNG** (`.png`): decoded via Bevy's enabled `png` feature (`Image::from_buffer`),
//!   converted from sRGB to linear radiance.
//! - **Radiance HDR** (`.hdr`, `.pic`): decoded via a self-contained pure-Rust
//!   RGBE (uncompressed & adaptive-RLE) reader into true linear HDR floats.
//! - **EXR** (`.exr`): requires Bevy's optional `exr` Cargo feature (not enabled
//!   in `Cargo.toml`), so EXR files fall back safely with a clear diagnostic.
//! - Missing, unreadable, or corrupt files always fall back safely to a built-in
//!   procedural studio/daylight sky cubemap.

use std::f32::consts::{PI, TAU};
use std::path::Path;

use bevy::asset::RenderAssetUsages;
use bevy::image::{CompressedImageFormats, ImageSampler, ImageType};
use bevy::light::{EnvironmentMapLight, GeneratedEnvironmentMapLight, Skybox};
use bevy::prelude::*;
use bevy::render::render_resource::{
    Extent3d, TextureDimension, TextureFormat, TextureViewDescriptor, TextureViewDimension,
};

use crate::camera::ViewportCamera;
use crate::dialog;
use crate::views::ViewMode;

/// Face resolution for the procedural fallback cubemap (power of two).
pub const FALLBACK_CUBEMAP_SIZE: u32 = 64;
/// Minimum cubemap face size generated from an equirectangular image.
const MIN_CUBEMAP_SIZE: u32 = 64;
/// Maximum cubemap face size generated from an equirectangular image.
const MAX_CUBEMAP_SIZE: u32 = 256;

/// Current loading state of the HDRI environment.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum HdriStatus {
    /// Using the built-in procedural studio sky cubemap (no file specified).
    #[default]
    Procedural,
    /// Successfully loaded and converted an environment image from disk.
    Loaded {
        path: String,
        width: u32,
        height: u32,
        format: &'static str,
    },
    /// File was missing, unsupported, or undecodable; fell back safely to procedural sky.
    Fallback { path: String, reason: String },
}

impl HdriStatus {
    pub fn summary(&self) -> String {
        match self {
            Self::Procedural => "Built-in studio sky".to_owned(),
            Self::Loaded {
                path,
                width,
                height,
                format,
            } => {
                let name = Path::new(path)
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or(path);
                format!("{name} ({width}×{height} {format})")
            }
            Self::Fallback { reason, .. } => format!("Using the built-in sky: {reason}"),
        }
    }

    pub fn is_fallback(&self) -> bool {
        matches!(self, Self::Fallback { .. })
    }
}

/// User-facing HDRI sky and image-based lighting settings.
///
/// Off by default so the existing draft view and cinematic sun/sky presets work
/// completely unchanged until the user enables an HDRI environment.
#[derive(Resource, Clone, Debug, PartialEq)]
pub struct HdriEnvironment {
    pub enabled: bool,
    /// Path to an equirectangular `.png` or `.hdr` file (empty = procedural sky).
    pub path: String,
    /// Horizontal rotation around the world Y axis, in degrees (`0..=360`).
    pub rotation_deg: f32,
    /// Environment intensity in cd/m² applied to both IBL and skybox.
    pub intensity: f32,
    /// Whether the environment cubemap is rendered as the background skybox.
    pub sky_visible: bool,
    /// Current load/fallback state (read-only in UI).
    pub status: HdriStatus,
    /// Set to force reloading `path` on the next update.
    pub reload_requested: bool,
    /// Set to launch the native file picker without blocking the viewport.
    pub browse_requested: bool,
}

impl Default for HdriEnvironment {
    fn default() -> Self {
        Self {
            enabled: false,
            path: String::new(),
            rotation_deg: 0.0,
            intensity: 800.0,
            sky_visible: true,
            status: HdriStatus::Procedural,
            reload_requested: false,
            browse_requested: false,
        }
    }
}

impl HdriEnvironment {
    /// World-space yaw rotation applied to the skybox and environment map.
    pub fn rotation_quat(&self) -> Quat {
        Quat::from_rotation_y(self.rotation_deg.to_radians())
    }

    /// Sets a file path, enables HDRI mode, and queues a reload.
    pub fn load_file(&mut self, path: impl Into<String>) {
        self.path = path.into();
        self.enabled = true;
        self.reload_requested = true;
    }

    /// Clears the file path and reverts to the procedural fallback cubemap.
    pub fn clear_file(&mut self) {
        self.path.clear();
        self.reload_requested = true;
    }
}

/// Decoded linear floating-point equirectangular panorama.
#[derive(Clone, Debug)]
pub struct EquirectImage {
    pub width: u32,
    pub height: u32,
    /// Linear RGB radiance pixels, row-major from top-left (`y = 0` is zenith `+Y`).
    pub pixels: Vec<[f32; 3]>,
}

/// Reasons an HDRI file failed to load (triggering procedural fallback).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HdriError {
    MissingFile(String),
    UnsupportedFormat(String),
    DecodeFailed(String),
}

impl std::fmt::Display for HdriError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::MissingFile(msg) | Self::UnsupportedFormat(msg) | Self::DecodeFailed(msg) => {
                f.write_str(msg)
            }
        }
    }
}

/// Decoded cubemap image together with source metadata.
pub struct LoadedHdri {
    pub cubemap: Image,
    pub width: u32,
    pub height: u32,
    pub format: &'static str,
}

/// Runtime cache for the active HDRI cubemap and async file picker.
#[derive(Default)]
pub(crate) struct HdriRuntime {
    applied: bool,
    loaded_path: Option<String>,
    cubemap: Option<Handle<Image>>,
    pending_browse: Option<dialog::Pending>,
}

/// Loads an HDRI file from disk and converts it to a power-of-two `Rgba16Float` cubemap.
pub fn load_hdri_cubemap(path: &Path) -> Result<LoadedHdri, HdriError> {
    if path.as_os_str().is_empty() {
        return Err(HdriError::MissingFile("No sky picture chosen".into()));
    }
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();

    if ext == "exr" {
        return Err(HdriError::UnsupportedFormat(
            "EXR requires the bevy/exr Cargo feature (not enabled)".into(),
        ));
    }

    let bytes = std::fs::read(path)
        .map_err(|e| HdriError::MissingFile(format!("Could not read '{}': {e}", path.display())))?;
    if bytes.is_empty() {
        return Err(HdriError::DecodeFailed(format!(
            "'{}' is empty",
            path.display()
        )));
    }

    let (equirect, format) = match ext.as_str() {
        "hdr" | "pic" => (decode_radiance_hdr(&bytes)?, "HDR"),
        "png" => (decode_png_equirect(&bytes)?, "PNG"),
        other => {
            // Attempt Bevy's configured image decoder; if the format feature isn't enabled
            // or the bytes are invalid, report a clean fallback error.
            let decoded = decode_bevy_image(&bytes, other)?;
            (decoded, "Image")
        }
    };

    let face_size = (equirect.width / 4)
        .next_power_of_two()
        .clamp(MIN_CUBEMAP_SIZE, MAX_CUBEMAP_SIZE);
    let cubemap = equirect_to_cubemap(&equirect, face_size);
    Ok(LoadedHdri {
        cubemap,
        width: equirect.width,
        height: equirect.height,
        format,
    })
}

/// Loads `path` into a cubemap, or safely falls back to the procedural sky cubemap
/// whenever the path is empty, missing, unsupported, or undecodable.
pub fn load_hdri_cubemap_or_fallback(path: &str) -> (Image, HdriStatus) {
    let trimmed = path.trim().trim_matches('"');
    if trimmed.is_empty() {
        return (
            procedural_sky_cubemap(FALLBACK_CUBEMAP_SIZE),
            HdriStatus::Procedural,
        );
    }
    match load_hdri_cubemap(Path::new(trimmed)) {
        Ok(loaded) => (
            loaded.cubemap,
            HdriStatus::Loaded {
                path: trimmed.to_owned(),
                width: loaded.width,
                height: loaded.height,
                format: loaded.format,
            },
        ),
        Err(err) => (
            procedural_sky_cubemap(FALLBACK_CUBEMAP_SIZE),
            HdriStatus::Fallback {
                path: trimmed.to_owned(),
                reason: err.to_string(),
            },
        ),
    }
}

/// Decodes a PNG buffer using Bevy's enabled `png` decoder into linear RGB floats.
fn decode_png_equirect(bytes: &[u8]) -> Result<EquirectImage, HdriError> {
    decode_bevy_image(bytes, "png")
}

fn decode_bevy_image(bytes: &[u8], ext: &str) -> Result<EquirectImage, HdriError> {
    let image = Image::from_buffer(
        bytes,
        ImageType::Extension(ext),
        CompressedImageFormats::NONE,
        true,
        ImageSampler::default(),
        RenderAssetUsages::default(),
    )
    .map_err(|e| HdriError::DecodeFailed(format!("Failed to decode .{ext}: {e}")))?;

    let dyn_img = image
        .try_into_dynamic()
        .map_err(|e| HdriError::DecodeFailed(format!("Unsupported pixel layout: {e}")))?;
    let rgb = dyn_img.to_rgb16();
    let (width, height) = (rgb.width(), rgb.height());
    if width == 0 || height == 0 {
        return Err(HdriError::DecodeFailed("Image has zero dimensions".into()));
    }
    let mut pixels = Vec::with_capacity((width as usize) * (height as usize));
    for p in rgb.pixels() {
        let [r, g, b] = p.0;
        pixels.push([
            srgb_to_linear(f32::from(r) / 65535.0),
            srgb_to_linear(f32::from(g) / 65535.0),
            srgb_to_linear(f32::from(b) / 65535.0),
        ]);
    }
    Ok(EquirectImage {
        width,
        height,
        pixels,
    })
}

/// Pure-Rust Radiance RGBE (`.hdr`) decoder supporting uncompressed and new-style
/// adaptive-RLE scanlines into linear floating-point RGB.
pub fn decode_radiance_hdr(bytes: &[u8]) -> Result<EquirectImage, HdriError> {
    // Parse ASCII header lines until an empty line.
    let mut cursor = 0usize;
    let mut found_magic = false;
    let mut exposure = 1.0_f32;
    let mut header_done = false;

    while cursor < bytes.len() {
        let start = cursor;
        while cursor < bytes.len() && bytes[cursor] != b'\n' {
            cursor += 1;
        }
        let end = if cursor > start && bytes[cursor - 1] == b'\r' {
            cursor - 1
        } else {
            cursor
        };
        if cursor < bytes.len() {
            cursor += 1; // skip '\n'
        }
        let line = std::str::from_utf8(&bytes[start..end])
            .map_err(|_| HdriError::DecodeFailed("Invalid UTF-8 in HDR header".into()))?
            .trim();

        if start == 0 {
            if line.starts_with("#?RADIANCE") || line.starts_with("#?RGBE") {
                found_magic = true;
            } else {
                return Err(HdriError::DecodeFailed(
                    "Not a Radiance HDR file (missing #?RADIANCE header)".into(),
                ));
            }
            continue;
        }
        if line.is_empty() {
            header_done = true;
            break;
        }
        if let Some(rest) = line.strip_prefix("EXPOSURE=")
            && let Ok(val) = rest.trim().parse::<f32>()
            && val.is_finite()
            && val > 0.0
        {
            exposure *= val;
        }
    }

    if !found_magic || !header_done {
        return Err(HdriError::DecodeFailed("Incomplete HDR header".into()));
    }

    // Read resolution string (e.g. "-Y 512 +X 1024").
    let res_start = cursor;
    while cursor < bytes.len() && bytes[cursor] != b'\n' {
        cursor += 1;
    }
    let res_end = if cursor > res_start && bytes[cursor - 1] == b'\r' {
        cursor - 1
    } else {
        cursor
    };
    if cursor < bytes.len() {
        cursor += 1;
    }
    let res_line = std::str::from_utf8(&bytes[res_start..res_end])
        .map_err(|_| HdriError::DecodeFailed("Invalid HDR resolution line".into()))?
        .trim();
    let tokens: Vec<&str> = res_line.split_whitespace().collect();
    if tokens.len() != 4 {
        return Err(HdriError::DecodeFailed(format!(
            "Unsupported HDR resolution line: '{res_line}'"
        )));
    }
    let (flip_y, height, flip_x, width) = match (tokens[0], tokens[2]) {
        ("-Y", "+X") => (false, tokens[1], false, tokens[3]),
        ("+Y", "+X") => (true, tokens[1], false, tokens[3]),
        ("-Y", "-X") => (false, tokens[1], true, tokens[3]),
        ("+Y", "-X") => (true, tokens[1], true, tokens[3]),
        _ => {
            return Err(HdriError::DecodeFailed(format!(
                "Unsupported HDR axis order: '{res_line}'"
            )));
        }
    };
    let width: u32 = width
        .parse()
        .map_err(|_| HdriError::DecodeFailed("Invalid HDR width".into()))?;
    let height: u32 = height
        .parse()
        .map_err(|_| HdriError::DecodeFailed("Invalid HDR height".into()))?;
    if width == 0 || height == 0 || width > 16384 || height > 16384 {
        return Err(HdriError::DecodeFailed(format!(
            "HDR dimensions out of range: {width}×{height}"
        )));
    }

    let w = width as usize;
    let h = height as usize;
    let mut pixels = vec![[0.0_f32; 3]; w * h];
    let mut scanline = vec![[0u8; 4]; w];
    let inv_exposure = 1.0 / exposure;

    for y in 0..h {
        let is_new_rle = (8..=0x7fff).contains(&w)
            && cursor + 4 <= bytes.len()
            && bytes[cursor] == 2
            && bytes[cursor + 1] == 2
            && ((usize::from(bytes[cursor + 2]) << 8) | usize::from(bytes[cursor + 3])) == w;

        if is_new_rle {
            cursor += 4;
            for channel in 0..4 {
                let mut x = 0usize;
                while x < w {
                    if cursor >= bytes.len() {
                        return Err(HdriError::DecodeFailed("Truncated HDR RLE scanline".into()));
                    }
                    let count = bytes[cursor];
                    cursor += 1;
                    if count > 128 {
                        let run = (count - 128) as usize;
                        if cursor >= bytes.len() || x + run > w {
                            return Err(HdriError::DecodeFailed("Corrupt HDR RLE run".into()));
                        }
                        let value = bytes[cursor];
                        cursor += 1;
                        for px in &mut scanline[x..x + run] {
                            px[channel] = value;
                        }
                        x += run;
                    } else {
                        let run = count as usize;
                        if run == 0 || cursor + run > bytes.len() || x + run > w {
                            return Err(HdriError::DecodeFailed("Corrupt HDR RLE literal".into()));
                        }
                        for i in 0..run {
                            scanline[x + i][channel] = bytes[cursor + i];
                        }
                        cursor += run;
                        x += run;
                    }
                }
            }
        } else {
            let need = w * 4;
            if cursor + need > bytes.len() {
                return Err(HdriError::DecodeFailed(
                    "Truncated uncompressed HDR scanline".into(),
                ));
            }
            for (x, px) in scanline.iter_mut().enumerate() {
                let base = cursor + x * 4;
                *px = [
                    bytes[base],
                    bytes[base + 1],
                    bytes[base + 2],
                    bytes[base + 3],
                ];
            }
            cursor += need;
        }

        let dst_y = if flip_y { h - 1 - y } else { y };
        for (x, &[r, g, b, e]) in scanline.iter().enumerate() {
            let dst_x = if flip_x { w - 1 - x } else { x };
            let rgb = rgbe_to_linear(r, g, b, e);
            pixels[dst_y * w + dst_x] = [
                rgb[0] * inv_exposure,
                rgb[1] * inv_exposure,
                rgb[2] * inv_exposure,
            ];
        }
    }

    Ok(EquirectImage {
        width,
        height,
        pixels,
    })
}

#[inline]
fn rgbe_to_linear(r: u8, g: u8, b: u8, e: u8) -> [f32; 3] {
    if e == 0 {
        return [0.0; 3];
    }
    let scale = 2.0_f32.powi(i32::from(e) - (128 + 8));
    [
        (f32::from(r) + 0.5) * scale,
        (f32::from(g) + 0.5) * scale,
        (f32::from(b) + 0.5) * scale,
    ]
}

#[inline]
fn srgb_to_linear(c: f32) -> f32 {
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

/// Matches Bevy's `bevy_pbr/src/render/utils.wesl::sample_cube_dir` so our cubemap
/// faces align identically with both `Skybox` and `GeneratedEnvironmentMapLight`.
#[inline]
fn cube_face_direction(face: u32, u: f32, v: f32) -> Vec3 {
    let uc = 2.0 * u - 1.0;
    let vc = 2.0 * v - 1.0;
    let dir = match face {
        0 => Vec3::new(1.0, -vc, -uc),  // +X
        1 => Vec3::new(-1.0, -vc, uc),  // -X
        2 => Vec3::new(uc, 1.0, vc),    // +Y
        3 => Vec3::new(uc, -1.0, -vc),  // -Y
        4 => Vec3::new(uc, -vc, 1.0),   // +Z
        _ => Vec3::new(-uc, -vc, -1.0), // -Z
    };
    dir.normalize()
}

/// Converts an equirectangular panorama into a 6-face `Rgba16Float` cubemap `Image`.
pub fn equirect_to_cubemap(src: &EquirectImage, face_size: u32) -> Image {
    let size = face_size.next_power_of_two().clamp(16, 1024);
    let mut data = Vec::with_capacity((size as usize) * (size as usize) * 6 * 8);

    let inv_size = 1.0 / size as f32;
    for face in 0..6u32 {
        for y in 0..size {
            let v = (y as f32 + 0.5) * inv_size;
            for x in 0..size {
                let u = (x as f32 + 0.5) * inv_size;
                let cube_dir = cube_face_direction(face, u, v);
                // Skybox negates Z when sampling cubemaps (left-handed cubemap space).
                let world_dir = Vec3::new(cube_dir.x, cube_dir.y, -cube_dir.z);
                let rgb = sample_equirect_bilinear(src, world_dir);
                push_rgba16f(&mut data, rgb);
            }
        }
    }

    cubemap_image_from_rgba16f(size, data)
}

fn sample_equirect_bilinear(src: &EquirectImage, dir: Vec3) -> [f32; 3] {
    let u = (dir.z.atan2(dir.x) / TAU + 0.5).rem_euclid(1.0);
    let v = (0.5 - dir.y.clamp(-1.0, 1.0).asin() / PI).clamp(0.0, 1.0);

    let w = src.width as usize;
    let h = src.height as usize;
    let fx = u * w as f32 - 0.5;
    let fy = v * h as f32 - 0.5;

    let x0 = fx.floor() as isize;
    let y0 = fy.floor() as isize;
    let tx = fx - x0 as f32;
    let ty = fy - y0 as f32;

    let xi0 = x0.rem_euclid(w as isize) as usize;
    let xi1 = (x0 + 1).rem_euclid(w as isize) as usize;
    let yi0 = y0.clamp(0, (h - 1) as isize) as usize;
    let yi1 = (y0 + 1).clamp(0, (h - 1) as isize) as usize;

    let c00 = src.pixels[yi0 * w + xi0];
    let c10 = src.pixels[yi0 * w + xi1];
    let c01 = src.pixels[yi1 * w + xi0];
    let c11 = src.pixels[yi1 * w + xi1];

    let mut out = [0.0_f32; 3];
    for i in 0..3 {
        let top = c00[i] + (c10[i] - c00[i]) * tx;
        let bot = c01[i] + (c11[i] - c01[i]) * tx;
        out[i] = top + (bot - top) * ty;
    }
    out
}

/// Procedural studio/daylight sky cubemap used as the safe fallback whenever no
/// HDRI file is chosen or the chosen file cannot be read or decoded.
pub fn procedural_sky_cubemap(face_size: u32) -> Image {
    let size = face_size.next_power_of_two().clamp(16, 256);
    let mut data = Vec::with_capacity((size as usize) * (size as usize) * 6 * 8);
    let sun_dir = Vec3::new(-0.45, 0.55, -0.70).normalize();
    let inv_size = 1.0 / size as f32;

    for face in 0..6u32 {
        for y in 0..size {
            let v = (y as f32 + 0.5) * inv_size;
            for x in 0..size {
                let u = (x as f32 + 0.5) * inv_size;
                let cube_dir = cube_face_direction(face, u, v);
                let dir = Vec3::new(cube_dir.x, cube_dir.y, -cube_dir.z);
                let rgb = procedural_sky_color(dir, sun_dir);
                push_rgba16f(&mut data, rgb);
            }
        }
    }

    cubemap_image_from_rgba16f(size, data)
}

fn procedural_sky_color(dir: Vec3, sun_dir: Vec3) -> [f32; 3] {
    let horizon = Vec3::new(0.72, 0.78, 0.86);
    let zenith = Vec3::new(0.16, 0.34, 0.68);
    let ground = Vec3::new(0.16, 0.15, 0.14);

    let base = if dir.y >= 0.0 {
        let t = dir.y.powf(0.55);
        horizon.lerp(zenith, t)
    } else {
        let t = (-dir.y).powf(0.45);
        horizon.lerp(ground, t)
    };

    // Subtle soft sun halo for pleasant specular highlights in IBL.
    let sun_dot = dir.dot(sun_dir).max(0.0);
    let halo = Vec3::new(1.0, 0.92, 0.78) * (sun_dot.powf(24.0) * 1.4 + sun_dot.powf(180.0) * 6.0);
    (base + halo).to_array()
}

fn cubemap_image_from_rgba16f(size: u32, data: Vec<u8>) -> Image {
    let mut image = Image::new(
        Extent3d {
            width: size,
            height: size,
            depth_or_array_layers: 6,
        },
        TextureDimension::D2,
        data,
        TextureFormat::Rgba16Float,
        RenderAssetUsages::all(),
    );
    image.texture_view_descriptor = Some(TextureViewDescriptor {
        dimension: Some(TextureViewDimension::Cube),
        ..Default::default()
    });
    image
}

#[inline]
fn push_rgba16f(out: &mut Vec<u8>, rgb: [f32; 3]) {
    let vals = [
        f32_to_f16(rgb[0]),
        f32_to_f16(rgb[1]),
        f32_to_f16(rgb[2]),
        f32_to_f16(1.0),
    ];
    for v in vals {
        out.extend_from_slice(&v.to_le_bytes());
    }
}

/// Converts a non-negative linear radiance float to IEEE-754 binary16, clamping
/// NaN/negative values to `0.0` and huge values to the max finite half (`65504.0`).
pub(crate) fn f32_to_f16(value: f32) -> u16 {
    if !value.is_finite() || value <= 0.0 {
        return 0;
    }
    let clamped = value.min(65504.0);
    let bits = clamped.to_bits();
    let exp = ((bits >> 23) & 0xff) as i32 - 127;
    let mant = bits & 0x007f_ffff;

    if exp < -24 {
        0
    } else if exp < -14 {
        // Subnormal half-float.
        let shift = (-14 - exp) as u32;
        let sub = (mant | 0x0080_0000) >> (shift + 13);
        sub as u16
    } else {
        let half_exp = ((exp + 15) as u16) << 10;
        let half_mant = (mant >> 13) as u16;
        // Round to nearest even.
        let round = (mant & 0x1000) != 0 && ((mant & 0x0fff) != 0 || (half_mant & 1) != 0);
        half_exp | half_mant.saturating_add(u16::from(round))
    }
}

/// Synchronizes [`HdriEnvironment`] with Bevy's [`Skybox`],
/// [`GeneratedEnvironmentMapLight`], and [`EnvironmentMapLight`] on the viewport camera.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub(crate) fn apply_hdri_environment(
    mut commands: Commands,
    mut hdri: ResMut<HdriEnvironment>,
    (view, display): (
        Res<State<ViewMode>>,
        Option<Res<crate::rendering::DisplaySettings>>,
    ),
    mut images: ResMut<Assets<Image>>,
    mut runtime: Local<HdriRuntime>,
    mut camera: Query<
        (
            Entity,
            Option<&mut EnvironmentMapLight>,
            Option<&mut Skybox>,
            Option<&bevy::light::AtmosphereEnvironmentMapLight>,
        ),
        With<ViewportCamera>,
    >,
) {
    if let Some(files) = dialog::take(&mut runtime.pending_browse)
        && let Some(path) = files.first()
    {
        hdri.load_file(path.display().to_string());
    }
    if hdri.browse_requested {
        hdri.browse_requested = false;
        if runtime.pending_browse.is_none() {
            runtime.pending_browse = dialog::show(
                dialog::Kind::Open,
                "Choose a sky picture",
                dialog::SKIES,
                Path::new(&hdri.path),
            );
        }
    }

    let Ok((cam_entity, env_map_light, skybox, sky)) = camera.single_mut() else {
        return;
    };

    let lit = display.is_none_or(|d| d.shadows);
    let active = hdri.enabled && lit && *view.get() == ViewMode::Perspective;
    if !active {
        if runtime.applied {
            commands
                .entity(cam_entity)
                .remove::<(Skybox, GeneratedEnvironmentMapLight, EnvironmentMapLight)>();
            // The light of the drawn sky went with it: work it out again.
            if let Some(sky) = sky {
                commands.entity(cam_entity).insert(sky.clone());
            }
            runtime.applied = false;
        }
        return;
    }

    let need_reload = hdri.reload_requested
        || runtime.cubemap.is_none()
        || runtime.loaded_path.as_deref() != Some(hdri.path.as_str());
    if need_reload {
        hdri.reload_requested = false;
        let (image, status) = load_hdri_cubemap_or_fallback(&hdri.path);
        let handle = images.add(image);
        hdri.status = status;
        runtime.loaded_path = Some(hdri.path.clone());
        runtime.cubemap = Some(handle);
        // Remove stale generated EnvironmentMapLight so Bevy re-filters the new cubemap.
        commands.entity(cam_entity).remove::<EnvironmentMapLight>();
    }

    let Some(cubemap) = runtime.cubemap.clone() else {
        return;
    };

    let intensity = hdri.intensity.max(0.0);
    let rotation = hdri.rotation_quat();

    if need_reload || !runtime.applied || hdri.is_changed() || view.is_changed() {
        commands
            .entity(cam_entity)
            .insert(GeneratedEnvironmentMapLight {
                environment_map: cubemap.clone(),
                intensity,
                rotation,
                affects_lightmapped_mesh_diffuse: true,
            });
        // Update already-generated EnvironmentMapLight live when only intensity/rotation changed.
        if !need_reload && let Some(mut env) = env_map_light {
            env.intensity = intensity;
            env.rotation = rotation;
        }
        if hdri.sky_visible {
            if let Some(mut sky) = skybox
                && !need_reload
            {
                sky.image = Some(cubemap);
                sky.brightness = intensity;
                sky.rotation = rotation;
            } else {
                commands.entity(cam_entity).insert(Skybox {
                    image: Some(cubemap),
                    brightness: intensity,
                    rotation,
                });
            }
        } else {
            commands.entity(cam_entity).remove::<Skybox>();
        }
        runtime.applied = true;
    }
}
