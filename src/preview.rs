//! Thumbnails for the asset and material libraries, drawn in software so
//! they can be made on a background thread and need no scene of their own.
use bevy::prelude::*;
use bevy::render::render_resource::TextureFormat;
use bevy_egui::egui;

/// Samples per pixel along each side.
const SAMPLES: usize = 2;

/// Drawn on a background thread, then handed to egui.
pub(crate) type Picture = egui::ColorImage;

/// A small copy of a texture, in linear colour.
pub(crate) struct Texture {
    size: UVec2,
    texels: Vec<Vec3>,
}

impl Texture {
    /// Reads an 8-bit image, thinned to at most `limit` texels a side.
    pub(crate) fn new(image: &Image, limit: u32) -> Option<Self> {
        let format = image.texture_descriptor.format;
        let (channels, bgr) = match format {
            TextureFormat::Rgba8Unorm | TextureFormat::Rgba8UnormSrgb => (4, false),
            TextureFormat::Bgra8Unorm | TextureFormat::Bgra8UnormSrgb => (4, true),
            TextureFormat::Rg8Unorm => (2, false),
            TextureFormat::R8Unorm => (1, false),
            _ => return None,
        };
        let data = image.data.as_ref()?;
        let (w, h) = (image.width(), image.height());
        if w == 0 || h == 0 || data.len() < w as usize * h as usize * channels {
            return None;
        }
        let step = w.max(h).div_ceil(limit.max(1)).max(1);
        let size = UVec2::new(w.div_ceil(step), h.div_ceil(step));
        let mut texels = Vec::with_capacity(size.element_product() as usize);
        for y in 0..size.y {
            for x in 0..size.x {
                // The mean of the block keeps brick joints from flickering.
                let mut sum = Vec3::ZERO;
                let mut count = 0.0;
                let every = (step / 4).max(1) as usize;
                for v in (y * step..((y + 1) * step).min(h)).step_by(every) {
                    for u in (x * step..((x + 1) * step).min(w)).step_by(every) {
                        let i = (v as usize * w as usize + u as usize) * channels;
                        let c = |k: usize| f32::from(data[i + k]) / 255.0;
                        sum += match (channels, bgr) {
                            (4, true) => Vec3::new(c(2), c(1), c(0)),
                            (4, false) => Vec3::new(c(0), c(1), c(2)),
                            (2, _) => Vec3::new(c(0), c(1), 0.0),
                            _ => Vec3::splat(c(0)),
                        };
                        count += 1.0;
                    }
                }
                let mean = sum / count;
                texels.push(if format.is_srgb() { linear(mean) } else { mean });
            }
        }
        Some(Self { size, texels })
    }

    fn at(&self, uv: Vec2) -> Vec3 {
        let wrap = |v: f32, n: u32| {
            let v = v.rem_euclid(1.0);
            (if v.is_finite() { v * n as f32 } else { 0.0 } as u32).min(n - 1)
        };
        let (x, y) = (wrap(uv.x, self.size.x), wrap(uv.y, self.size.y));
        self.texels[(y * self.size.x + x) as usize]
    }
}

fn linear(c: Vec3) -> Vec3 {
    let c = Color::srgb(c.x, c.y, c.z).to_linear();
    Vec3::new(c.red, c.green, c.blue)
}

/// What a surface is made of, as far as a thumbnail shows it.
pub(crate) struct Look<'a> {
    /// Linear.
    pub color: Vec3,
    pub roughness: f32,
    pub metallic: f32,
    /// Linear, already multiplied by its strength.
    pub glow: Vec3,
    pub opacity: f32,
    pub color_map: Option<&'a Texture>,
    pub normal_map: Option<&'a Texture>,
}

impl Default for Look<'_> {
    fn default() -> Self {
        Self {
            color: Vec3::splat(0.6),
            roughness: 0.7,
            metallic: 0.0,
            glow: Vec3::ZERO,
            opacity: 1.0,
            color_map: None,
            normal_map: None,
        }
    }
}

/// Light of a plain studio from direction `d`, blurred by `rough`: a warm
/// floor, a bright sky, a window up to the left and a strip to the right.
fn studio(d: Vec3, rough: f32) -> Vec3 {
    let soft = 0.06 + rough * 0.9;
    let up = ((d.y / soft).clamp(-1.0, 1.0) + 1.0) * 0.5;
    let base = Vec3::new(0.15, 0.14, 0.13).lerp(Vec3::new(0.62, 0.68, 0.76), up);
    let lobe = |toward: Vec3, size: f32, power: f32| {
        let wide = size + rough * rough * 1.4;
        let off = (1.0 - d.dot(toward.normalize())) / wide;
        power * (size / wide) * (-off * off * 2.0).exp()
    };
    base + Vec3::new(1.0, 0.97, 0.92) * lobe(Vec3::new(-0.6, 0.75, 0.65), 0.10, 5.0)
        + Vec3::new(0.85, 0.92, 1.0) * lobe(Vec3::new(0.95, 0.2, 0.25), 0.05, 2.2)
}

/// Colour of a point with normal `n` seen from direction `v`.
fn shade(look: &Look, color: Vec3, n: Vec3, v: Vec3) -> Vec3 {
    let key = Vec3::new(-0.5, 0.75, 0.62).normalize();
    let sky = Vec3::new(0.17, 0.165, 0.16).lerp(Vec3::new(0.42, 0.46, 0.52), n.y * 0.5 + 0.5);
    let diffuse = sky + Vec3::new(1.0, 0.96, 0.9) * n.dot(key).max(0.0) * 0.95;
    let f0 = Vec3::splat(0.04).lerp(color, look.metallic);
    let edge = (1.0 - n.dot(v).clamp(0.0, 1.0)).powi(5) * (1.0 - look.roughness * 0.75);
    let fresnel = f0 + (Vec3::splat(1.0) - f0) * edge;
    let reflected = studio(2.0 * n.dot(v) * n - v, look.roughness);
    color * diffuse * (1.0 - look.metallic) + reflected * fresnel + look.glow
}

/// Linear light to what the screen shows, holding back the highlights.
fn tone(c: Vec3) -> Vec3 {
    let c = c * 1.05;
    let c = c * (Vec3::splat(1.0) + c * 0.12) / (Vec3::splat(1.0) + c * 0.42);
    let s = Color::linear_rgb(c.x, c.y, c.z).to_srgba();
    Vec3::new(s.red, s.green, s.blue).clamp(Vec3::ZERO, Vec3::ONE)
}

/// Averages the samples of each pixel. A sample is linear colour and
/// coverage.
fn develop(size: usize, samples: &[Vec4]) -> Picture {
    let wide = size * SAMPLES;
    let mut pixels = Vec::with_capacity(size * size);
    for y in 0..size {
        for x in 0..size {
            let mut sum = Vec4::ZERO;
            for v in 0..SAMPLES {
                for u in 0..SAMPLES {
                    let s = samples[(y * SAMPLES + v) * wide + x * SAMPLES + u];
                    sum += (tone(s.truncate()) * s.w).extend(s.w);
                }
            }
            let mean = sum / (SAMPLES * SAMPLES) as f32;
            let c = (mean * 255.0).round();
            pixels.push(egui::Color32::from_rgba_premultiplied(
                c.x as u8, c.y as u8, c.z as u8, c.w as u8,
            ));
        }
    }
    Picture::new([size, size], pixels)
}

/// A ball of the material.
pub(crate) fn ball(size: usize, look: &Look) -> Picture {
    let wide = size * SAMPLES;
    let mut samples = vec![Vec4::ZERO; wide * wide];
    // Seen slightly from above, so both the poles and the seam stay hidden.
    let tilt = Quat::from_rotation_x(0.35) * Quat::from_rotation_y(0.5);
    for y in 0..wide {
        for x in 0..wide {
            let p = (Vec2::new(x as f32, y as f32) + 0.5) / wide as f32 * 2.0 - 1.0;
            let p = Vec2::new(p.x, -p.y) / 0.94;
            let r2 = p.length_squared();
            if r2 > 1.0 {
                continue;
            }
            let n = Vec3::new(p.x, p.y, (1.0 - r2).sqrt());
            let q = tilt * n;
            let uv = Vec2::new(
                q.x.atan2(q.z) / std::f32::consts::PI * 1.5,
                -q.y.clamp(-1.0, 1.0).asin() / std::f32::consts::PI * 1.5,
            );
            let mut bent = n;
            if let Some(map) = look.normal_map {
                let t = map.at(uv) * 2.0 - 1.0;
                let side = Vec3::Y.cross(n).normalize_or(Vec3::X);
                let up = n.cross(side);
                bent = (side * t.x + up * t.y + n * t.z.max(0.2)).normalize_or(n);
            }
            let color = look.color * look.color_map.map_or(Vec3::ONE, |m| m.at(uv));
            let mut c = shade(look, color, bent, Vec3::Z);
            if look.opacity < 1.0 {
                // A chequered backdrop shows through, bent as by glass.
                let b = p * 0.8 + n.truncate() * 0.35;
                let dark = ((b.x * 3.0).floor() + (b.y * 3.0).floor()).rem_euclid(2.0) < 1.0;
                let back = Vec3::splat(if dark { 0.05 } else { 0.32 });
                let rim = (1.0 - n.z).powi(3);
                c = (back * (Vec3::splat(0.35) + color * 0.65))
                    .lerp(c, (look.opacity * 0.8 + rim).min(1.0))
                    + studio(2.0 * n.z * n - Vec3::Z, look.roughness) * 0.05;
            }
            samples[y * wide + x] = c.extend(1.0);
        }
    }
    develop(size, &samples)
}

/// A corner of a triangle to draw.
#[derive(Clone, Copy)]
pub(crate) struct Corner {
    pub position: Vec3,
    pub normal: Vec3,
    pub uv: Vec2,
}

/// Triangles of a model in the world, each with what it is made of.
pub(crate) struct Piece<'a> {
    pub look: Look<'a>,
    pub triangles: Vec<[Corner; 3]>,
}

/// A model from the front, right and above, filling the picture.
pub(crate) fn model(size: usize, pieces: &[Piece]) -> Picture {
    let view = Transform::from_xyz(1.0, 0.75, 1.5)
        .looking_at(Vec3::ZERO, Vec3::Y)
        .rotation
        .inverse();
    let (mut min, mut max) = (Vec2::INFINITY, Vec2::NEG_INFINITY);
    for corner in pieces.iter().flat_map(|p| p.triangles.iter().flatten()) {
        let p = (view * corner.position).truncate();
        if p.is_finite() {
            (min, max) = (min.min(p), max.max(p));
        }
    }
    let wide = size * SAMPLES;
    let mut samples = vec![Vec4::ZERO; wide * wide];
    if !min.is_finite() {
        return develop(size, &samples);
    }
    let mut depth = vec![f32::NEG_INFINITY; wide * wide];
    let scale = 0.92 * wide as f32 / (max - min).max_element().max(1e-6);
    let middle = min.midpoint(max);
    for piece in pieces {
        for tri in &piece.triangles {
            let eye = tri.map(|c| view * c.position);
            if eye.iter().any(|p| !p.is_finite()) {
                continue;
            }
            let on = eye.map(|p| {
                let p = (p.truncate() - middle) * scale;
                Vec2::new(p.x, -p.y) + wide as f32 * 0.5
            });
            let area = (on[1] - on[0]).perp_dot(on[2] - on[0]);
            if area.abs() < 1e-9 {
                continue;
            }
            let low = on[0].min(on[1]).min(on[2]).floor().max(Vec2::ZERO);
            let high = on[0]
                .max(on[1])
                .max(on[2])
                .ceil()
                .min(Vec2::splat(wide as f32));
            for y in low.y as usize..high.y as usize {
                for x in low.x as usize..high.x as usize {
                    let p = Vec2::new(x as f32, y as f32) + 0.5;
                    let a = (on[1] - p).perp_dot(on[2] - p) / area;
                    let b = (on[2] - p).perp_dot(on[0] - p) / area;
                    let c = 1.0 - a - b;
                    if a < 0.0 || b < 0.0 || c < 0.0 {
                        continue;
                    }
                    let z = a * eye[0].z + b * eye[1].z + c * eye[2].z;
                    let i = y * wide + x;
                    if z <= depth[i] {
                        continue;
                    }
                    let look = &piece.look;
                    // Panes let what is behind them show.
                    let cover = look.opacity.clamp(0.25, 1.0);
                    if cover >= 0.99 {
                        depth[i] = z;
                    }
                    let mut n = view
                        * (tri[0].normal * a + tri[1].normal * b + tri[2].normal * c)
                            .normalize_or_zero();
                    if n == Vec3::ZERO {
                        n = (eye[1] - eye[0])
                            .cross(eye[2] - eye[0])
                            .normalize_or(Vec3::Z);
                    }
                    if n.z < 0.0 {
                        n = -n;
                    }
                    let uv = tri[0].uv * a + tri[1].uv * b + tri[2].uv * c;
                    let color = look.color * look.color_map.map_or(Vec3::ONE, |m| m.at(uv));
                    let light = shade(look, color, n, Vec3::Z);
                    let under = samples[i];
                    let w = cover + under.w * (1.0 - cover);
                    let mixed =
                        (light * cover + under.truncate() * under.w * (1.0 - cover)) / w.max(1e-6);
                    samples[i] = mixed.extend(w);
                }
            }
        }
    }
    develop(size, &samples)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mean(p: &Picture) -> [f32; 4] {
        let mut sum = [0.0; 4];
        for c in &p.pixels {
            for (s, v) in sum.iter_mut().zip(c.to_array()) {
                *s += f32::from(v) / p.pixels.len() as f32;
            }
        }
        sum
    }

    #[test]
    fn a_ball_shows_its_colour_on_a_clear_ground() {
        let red = ball(
            48,
            &Look {
                color: Vec3::new(0.6, 0.02, 0.02),
                ..default()
            },
        );
        assert_eq!(red.size, [48, 48]);
        assert_eq!(red.pixels[0].a(), 0);
        assert_eq!(red.pixels[24 * 48 + 24].a(), 255);
        let [r, g, b, _] = mean(&red);
        assert!(r > 2.0 * g && r > 2.0 * b, "{r} {g} {b}");
    }

    #[test]
    fn the_nearer_triangle_hides_the_other() {
        let quad = |z: f32, color: Vec3| {
            let c = |x: f32, y: f32| Corner {
                position: Vec3::new(x, y, z),
                normal: Vec3::Z,
                uv: Vec2::ZERO,
            };
            Piece {
                look: Look { color, ..default() },
                triangles: vec![
                    [c(-1., -1.), c(1., -1.), c(1., 1.)],
                    [c(-1., -1.), c(1., 1.), c(-1., 1.)],
                ],
            }
        };
        // Drawn in either order, green stands in front.
        for order in [[0.0, 0.05], [0.05, 0.0]] {
            let pieces = order.map(|z| {
                quad(
                    z,
                    if z > 0.0 {
                        Vec3::new(0.0, 0.5, 0.0)
                    } else {
                        Vec3::new(0.5, 0.0, 0.0)
                    },
                )
            });
            let middle = model(40, &pieces).pixels[20 * 40 + 20];
            assert!(middle.g() > middle.r(), "{middle:?}");
        }
    }
}
