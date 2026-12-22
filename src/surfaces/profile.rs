//! Build a height field as the lower envelope of planes. Clipping each
//! plane to its own region creates exact ridge and hip lines.
use super::parts::{self, Fitted, RoofParts};
use super::trim::{self, Trim};
use super::{EPS, MeshData, clean, geometry, plan_to_world, slab};
use bevy::{math::DVec2, prelude::*};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Shape {
    #[default]
    Flat,
    Cathedral,
    Barrel,
    Tray,
    Auto,
    Shed,
    Gable,
    Hip,
    Mansard,
    Dome,
    Spire,
}
impl Shape {
    pub fn label(self) -> &'static str {
        match self {
            Self::Flat => "Flat",
            Self::Cathedral => "Cathedral",
            Self::Barrel => "Barrel vault",
            Self::Tray => "Tray",
            Self::Auto => "Automatic",
            Self::Shed => "Shed",
            Self::Gable => "Gable",
            Self::Hip => "Hip",
            Self::Mansard => "Mansard",
            Self::Dome => "Dome",
            Self::Spire => "Spire",
        }
    }
    /// Lofted to one apex: the height is always in metres.
    pub fn is_dome(self) -> bool {
        matches!(self, Self::Dome | Self::Spire)
    }
}
/// What crowns the apex of a dome or spire.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Finial {
    #[default]
    None,
    Ball,
    Cross,
    BallCross,
}
impl Finial {
    pub const ALL: [Self; 4] = [Self::None, Self::Ball, Self::Cross, Self::BallCross];
    pub fn label(self) -> &'static str {
        match self {
            Self::None => "None",
            Self::Ball => "Ball",
            Self::Cross => "Cross",
            Self::BallCross => "Ball and cross",
        }
    }
    pub fn has_cross(self) -> bool {
        matches!(self, Self::Cross | Self::BallCross)
    }
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Profile {
    pub shape: Shape,
    pub pitch: f32,
    pub rise: f32,
    pub overhang: f32,
    // World plan directions -X, +X, -Z, +Z, in metres.
    pub extensions: [f32; 4],
    pub turn: f32,
    pub by_height: bool,
    /// Onion swelling of a dome, as a fraction of its radius.
    pub bulge: f32,
    pub finial: Finial,
    pub trim: Trim,
}
impl Default for Profile {
    fn default() -> Self {
        Self {
            shape: Shape::Flat,
            pitch: 30.,
            rise: 0.65,
            overhang: 0.,
            extensions: [0.; 4],
            turn: 0.,
            by_height: false,
            bulge: 0.,
            finial: Finial::None,
            trim: Trim {
                fascia: false,
                ridge: false,
                gutters: false,
            },
        }
    }
}

// Intersect the offset supporting lines. Each edge has its own distance,
// so room partitions can remain on the shared centre plane.
pub fn offset(points: &[Vec2], widths: &[f32]) -> Option<Vec<Vec2>> {
    let n = points.len();
    if n < 3 || n != widths.len() {
        return None;
    }
    let dirs: Vec<_> = (0..n)
        .map(|i| (points[(i + 1) % n] - points[i]).normalize())
        .collect();
    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        let j = (i + n - 1) % n;
        let (a, b) = (dirs[j], dirs[i]);
        let (u, v) = (-a.perp() * widths[j], -b.perp() * widths[i]);
        let det = a.perp_dot(b);
        if det.abs() < 1e-5 {
            if a.dot(b) < 0. {
                return None;
            }
            if (u - v).length() > EPS {
                out.push(points[i] + u);
            }
            out.push(points[i] + v);
        } else {
            let step = u + a * ((v - u).perp_dot(b) / det);
            if step.length() > 16. * widths[i].max(widths[j]) + EPS {
                return None;
            }
            out.push(points[i] + step);
        }
    }
    if out.len() == n && (0..n).any(|i| (out[(i + 1) % n] - out[i]).dot(dirs[i]) < EPS) {
        return None;
    }
    clean(out)
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::solid::check::{Report, of_mesh, parts};

    fn outlines() -> Vec<(&'static str, Vec<Vec2>)> {
        let rect = vec![Vec2::ZERO, Vec2::X * 6., Vec2::new(6., 4.), Vec2::Y * 4.];
        let l = vec![
            Vec2::ZERO,
            Vec2::X * 6.,
            Vec2::new(6., 2.),
            Vec2::new(2., 2.),
            Vec2::new(2., 5.),
            Vec2::Y * 5.,
        ];
        let turn = |p: &[Vec2], a: f32| -> Vec<Vec2> {
            p.iter()
                .map(|&q| Vec2::from_angle(a).rotate(q) + Vec2::new(17.3, -41.7))
                .collect()
        };
        vec![
            ("rotated rect", turn(&rect, 0.63)),
            ("rotated L", turn(&l, 2.2)),
            ("rect", rect),
            ("L", l),
        ]
    }

    #[test]
    fn every_roof_is_closed() {
        let trims = [
            Trim::default(),
            Trim {
                fascia: true,
                ridge: false,
                gutters: true,
            },
            Trim {
                fascia: true,
                ridge: true,
                gutters: true,
            },
        ];
        let mut report = Report::default();
        for (name, points) in outlines() {
            for shape in [
                Shape::Flat,
                Shape::Shed,
                Shape::Gable,
                Shape::Hip,
                Shape::Mansard,
                Shape::Dome,
                Shape::Spire,
                Shape::Auto,
            ] {
                for overhang in [0., 0.3] {
                    for trim in trims {
                        let profile = Profile {
                            shape,
                            overhang,
                            trim,
                            pitch: 35.,
                            rise: 1.5,
                            by_height: shape.is_dome(),
                            ..default()
                        };
                        let built = profile.build_with(&points, 3., 0.15, true, Some(3.));
                        // Hips and mansards need a convex outline, and these
                        // domes and spires do not fit an L. Everything else
                        // has to build.
                        if matches!(name, "L" | "rotated L")
                            && matches!(
                                shape,
                                Shape::Hip | Shape::Mansard | Shape::Dome | Shape::Spire
                            )
                        {
                            assert!(built.is_err(), "{name} {shape:?} builds now: check it");
                            continue;
                        }
                        let mesh =
                            built.unwrap_or_else(|e| panic!("{name} {shape:?} did not build: {e}"));
                        let bare = Profile {
                            trim: Trim::default(),
                            ..profile
                        }
                        .build(&points, 3., 0.15, true)
                        .unwrap();
                        let all = of_mesh(&mesh);
                        let (roof, extra) = all.split_at(bare.indices.len() / 3);
                        let case = format!(
                            "{name} {shape:?} overhang={overhang} trim={} caps={}",
                            trim.any(),
                            trim.ridge
                        );
                        // Ridge caps lap the rake boards and each other.
                        let lapped = trim.ridge && !(shape == Shape::Shed && points.len() == 4);
                        report.add(case.clone(), &parts(roof), false);
                        if !extra.is_empty() {
                            report.add(format!("{case} trim pieces"), &parts(extra), !lapped);
                        }
                    }
                }
            }
        }
        report.finish();
    }
}
fn convex(p: &[Vec2]) -> bool {
    (0..p.len()).all(|i| {
        let a = p[i];
        let b = p[(i + 1) % p.len()];
        let c = p[(i + 2) % p.len()];
        (b - a).perp_dot(c - b) >= -1e-6
    })
}
pub(super) fn range(p: &[Vec2], d: Vec2) -> (f32, f32) {
    p.iter()
        .map(|v| v.dot(d))
        .fold((f32::INFINITY, f32::NEG_INFINITY), |(lo, hi), v| {
            (lo.min(v), hi.max(v))
        })
}
// Use the long axis of the smallest wall-aligned bounding rectangle.
pub(super) fn axis(points: &[Vec2]) -> Vec2 {
    let mut area = f32::INFINITY;
    let mut result = Vec2::X;
    for (&a, &b) in points.iter().zip(points.iter().cycle().skip(1)) {
        let d = (b - a).normalize();
        let (l, r) = range(points, d);
        let (t, b) = range(points, d.perp());
        let size = (r - l) * (b - t);
        if size < area - 1e-5 {
            area = size;
            result = if r - l >= b - t { d } else { d.perp() };
        }
    }
    if result.x < -1e-5 || (result.x.abs() < 1e-5 && result.y < 0.) {
        -result
    } else {
        result
    }
}
#[derive(Clone, Copy)]
struct Plane(Vec2, f32);
impl Plane {
    fn at(self, p: Vec2) -> f32 {
        self.0.dot(p) + self.1
    }
}
fn clip(poly: &[DVec2], a: Plane, b: Plane) -> Vec<DVec2> {
    // Nearly parallel facets of a vault amplify single precision errors.
    let normal = a.0.as_dvec2() - b.0.as_dvec2();
    let constant = f64::from(a.1) - f64::from(b.1);
    let mut out = vec![];
    for (&p, &q) in poly.iter().zip(poly.iter().cycle().skip(1)) {
        let d = normal.dot(p) + constant;
        let e = normal.dot(q) + constant;
        if d <= 0. {
            out.push(p);
        }
        if (d < 0. && e > 0.) || (d > 0. && e < 0.) {
            out.push(p.lerp(q, d / (d - e)));
        }
    }
    out.dedup_by(|a, b| a.distance(*b) < 1e-6);
    if out.len() > 1 && out[0].distance(*out.last().unwrap()) < 1e-6 {
        out.pop();
    }
    out
}
impl Profile {
    fn extend(self, points: &[Vec2]) -> Option<Vec<Vec2>> {
        let [left, right, back, front] = self.extensions;
        // Blend smoothly along arcs. Equal settings give an exact parallel offset.
        let widths: Vec<_> = points
            .iter()
            .zip(points.iter().cycle().skip(1))
            .map(|(&a, &b)| {
                let n = -(b - a).normalize().perp();
                let x = if n.x < 0. { left } else { right };
                let z = if n.y < 0. { back } else { front };
                n.x * n.x * x + n.y * n.y * z
            })
            .collect();
        offset(points, &widths)
    }
    pub fn choose(self, points: &[Vec2]) -> Shape {
        if self.shape != Shape::Auto {
            return self.shape;
        }
        if convex(points) && points.len() <= 32 {
            Shape::Hip
        } else {
            Shape::Gable
        }
    }
    #[cfg(test)]
    pub fn build(
        self,
        points: &[Vec2],
        base: f32,
        thickness: f32,
        roof: bool,
    ) -> Result<MeshData, &'static str> {
        self.build_with(points, base, thickness, roof, None)
    }
    /// Like [`Self::build`], with the ground `drop` metres below the
    /// underside if known, for downspouts.
    #[cfg(test)]
    pub fn build_with(
        self,
        points: &[Vec2],
        base: f32,
        thickness: f32,
        roof: bool,
        drop: Option<f32>,
    ) -> Result<MeshData, &'static str> {
        self.build_full(points, base, thickness, roof, drop, &RoofParts::default())
            .map(|(mesh, _)| mesh)
    }
    /// Builds the roof or ceiling over `points`, with the ground `drop`
    /// metres below the underside if known (for downspouts) and `parts`
    /// fitted on a roof; returns the parts that fit.
    pub(super) fn build_full(
        self,
        points: &[Vec2],
        base: f32,
        thickness: f32,
        roof: bool,
        drop: Option<f32>,
        roof_parts: &RoofParts,
    ) -> Result<(MeshData, Vec<Fitted>), &'static str> {
        // Parts are placed from the centre of the outline before overhang.
        let centre = super::dome::centroid(points).map_or(Vec2::ZERO, |(c, _)| c);
        if points.len() < 3 || !base.is_finite() || thickness <= 0. || !thickness.is_finite() {
            return Err("Invalid surface dimensions.");
        }
        let expanded;
        let points = if roof && self.overhang > 0. {
            expanded = offset(points, &vec![self.overhang; points.len()])
                .ok_or("Overhang intersects the outline. Reduce it.")?;
            expanded.as_slice()
        } else if !roof && self.extensions != [0.; 4] {
            expanded = self
                .extend(points)
                .ok_or("Ceiling edges intersect. Reduce the extension.")?;
            expanded.as_slice()
        } else {
            points
        };
        let shape = self.choose(points);
        if shape.is_dome() {
            if !roof {
                return Err("Domes and spires are for roofs.");
            }
            // A cross faces the same way a gable would.
            let across = Vec2::from_angle(self.turn.to_radians())
                .rotate(axis(points))
                .perp();
            return super::dome::build(&self, shape, points, base, thickness, across)
                .map(|mesh| (mesh, Vec::new()));
        }
        let n = points.len();
        let out: Vec<Vec2> = (0..n)
            .map(|k| -(points[(k + 1) % n] - points[k]).normalize_or_zero().perp())
            .collect();
        if shape == Shape::Flat {
            let mut mesh = slab(points, base, thickness);
            if roof && self.trim.any() {
                let edges = trim::Edges {
                    eaves: (0..n)
                        .map(|k| (points[k], points[(k + 1) % n], k))
                        .collect(),
                    ..default()
                };
                let trim = Trim {
                    ridge: false,
                    ..self.trim
                };
                let eave = base + thickness;
                trim::dress(&mut mesh, trim, points, &out, (base, eave), &edges, drop);
            }
            let mut fitted = Vec::new();
            if roof {
                let face = |_: Vec2| parts::Face {
                    index: 0,
                    top: base + thickness,
                    gradient: Vec2::ZERO,
                };
                let host = parts::Host {
                    outline: points,
                    centre,
                    eave: base + thickness,
                    face: &face,
                };
                fitted = parts::add(&mut mesh, &host, roof_parts);
            }
            return Ok((mesh, fitted));
        }
        let is_convex = convex(points);
        let direction = Vec2::from_angle(self.turn.to_radians())
            .rotate(axis(points))
            .perp();
        let (lo, hi) = range(points, direction);
        let half = (hi - lo) * 0.5;
        let mut planes = vec![];
        match shape {
            Shape::Shed => planes.push(Plane(direction, -lo)),
            Shape::Gable | Shape::Cathedral => {
                planes.extend([Plane(direction, -lo), Plane(-direction, hi)])
            }
            Shape::Barrel => {
                // Piecewise circular arc, sampled at equal angle intervals.
                let sample = |i: usize| {
                    let t = std::f32::consts::PI * i as f32 / 24.;
                    Vec2::new(lo + half * (1. - t.cos()), half * t.sin().max(0.))
                };
                for i in 0..24 {
                    let a = sample(i);
                    let b = sample(i + 1);
                    let m = (b.y - a.y) / (b.x - a.x);
                    planes.push(Plane(direction * m, a.y - m * a.x));
                }
            }
            Shape::Hip | Shape::Mansard | Shape::Tray => {
                if !is_convex || points.len() > 128 {
                    return Err(
                        "Use Gable, Shed or Flat for a concave or highly detailed roof. For ceilings use Barrel, Cathedral or Flat.",
                    );
                }
                for (&a, &b) in points.iter().zip(points.iter().cycle().skip(1)) {
                    let n = (b - a).normalize().perp();
                    planes.push(Plane(n, -n.dot(a)));
                }
                if shape == Shape::Mansard {
                    let shoulder = half * 0.32;
                    for i in 0..points.len() {
                        let Plane(n, c) = planes[i];
                        planes.push(Plane(n * 0.25, c * 0.25 + shoulder * 0.75));
                    }
                }
                if shape == Shape::Tray {
                    planes.push(Plane(Vec2::ZERO, half * 0.28));
                }
            }
            _ => unreachable!(),
        }
        // Return vaulted soffits to the wall heads at the ends. Without
        // the return a vault would leave an open arch above the end wall.
        if matches!(shape, Shape::Cathedral | Shape::Barrel) && is_convex && points.len() <= 128 {
            for (&a, &b) in points.iter().zip(points.iter().cycle().skip(1)) {
                let inward = (b - a).normalize().perp();
                if inward.dot(direction).abs() < 0.99999 {
                    let n = inward * 12.;
                    planes.push(Plane(n, -n.dot(a)));
                }
            }
        }
        // Concave footprints are split first so clipping cannot bridge a notch.
        let parts = if is_convex {
            vec![points.to_vec()]
        } else {
            geometry::triangulate(points)
                .into_iter()
                .map(|tri| tri.map(|i| points[i]).to_vec())
                .collect()
        };
        let mut faces = vec![];
        let mut peak = 0f32;
        // Coincident ridges are computed from different clipping orders.
        // Reuse the same coordinates and elevations on both faces.
        let mut vertices = Vec::<Vec2>::new();
        for part in parts {
            let part: Vec<_> = part.iter().map(|p| p.as_dvec2()).collect();
            for (i, &a) in planes.iter().enumerate() {
                let mut poly = part.clone();
                for (j, &b) in planes.iter().enumerate() {
                    if i != j {
                        poly = clip(&poly, a, b);
                    }
                    if poly.len() < 3 {
                        break;
                    }
                }
                let mut poly: Vec<_> = poly.iter().map(|p| p.as_vec2()).collect();
                for p in &mut poly {
                    if let Some(q) = vertices.iter().find(|q| q.distance(*p) < 1e-5) {
                        *p = *q;
                    } else {
                        vertices.push(*p);
                    }
                }
                poly.dedup();
                if poly.len() > 1 && poly.first() == poly.last() {
                    poly.pop();
                }
                if poly.len() < 3 || geometry::signed_area(&poly) < 1e-8 {
                    continue;
                }
                for &p in &poly {
                    peak = peak.max(a.at(p));
                }
                faces.push((i, poly));
            }
        }
        if peak < EPS {
            return Err("Not enough room for this profile.");
        }
        let scale = if !roof || self.by_height {
            self.rise / peak
        } else {
            self.pitch.to_radians().tan()
        };
        let mut mesh = MeshData::default();
        let rise_at = |p: Vec2| planes.iter().map(|a| a.at(p)).fold(peak, f32::min).max(0.) * scale;
        let top_at = |p: Vec2| base + thickness + rise_at(p);
        let dressed = roof && self.trim.any();
        let mut edges = trim::Edges::default();
        for (plane, poly) in &faces {
            let poly = poly.as_slice();
            let point = |p: Vec2, top: bool| {
                let rise = planes.iter().map(|a| a.at(p)).fold(peak, f32::min).max(0.) * scale;
                let dy = match (roof, top) {
                    (true, true) => thickness + rise,
                    (true, false) => 0.,
                    (false, true) => thickness + self.rise,
                    (false, false) => rise,
                };
                plan_to_world(p, base + dy)
            };
            for i in 1..poly.len() - 1 {
                for top in [false, true] {
                    let tri = [poly[0], poly[i], poly[i + 1]].map(|p| point(p, top));
                    let mut n = (tri[1] - tri[0]).cross(tri[2] - tri[0]).normalize_or_zero();
                    if (n.y > 0.) != top {
                        n = -n;
                    }
                    mesh.triangle(tri, n, |p| crate::uv::project(p, n));
                }
            }
            // Close only perimeter edges, never shared ridges or valleys.
            for (&a, &b) in poly.iter().zip(poly.iter().cycle().skip(1)) {
                let Some(dir) = (b - a).try_normalize() else {
                    continue;
                };
                let edge = points
                    .iter()
                    .zip(points.iter().cycle().skip(1))
                    .position(|(&p, &q)| {
                        let d = (q - p).normalize();
                        d.dot(dir) > 0.99999
                            && (a - p).perp_dot(d).abs() < 2e-5
                            && (b - p).perp_dot(d).abs() < 2e-5
                            && (a - p).dot(d) >= -EPS
                            && (b - q).dot(d) <= EPS
                    });
                let Some(k) = edge else {
                    // A crease between two planes is a ridge or a hip: the
                    // roof is their lower envelope, so it has no valleys.
                    let i = *plane;
                    let other = ((i + 1)..planes.len()).find(|&j| {
                        (planes[j].at(a) - planes[i].at(a)).abs() < 1e-4
                            && (planes[j].at(b) - planes[i].at(b)).abs() < 1e-4
                    });
                    if dressed && let Some(j) = other {
                        let mid = (a + b) * 0.5 + dir.perp() * 0.01;
                        let into_i = if planes[i].at(mid) < planes[j].at(mid) {
                            dir.perp()
                        } else {
                            -dir.perp()
                        };
                        let side = |plane: Plane, d: Vec2| {
                            let at = |p: Vec2| {
                                base + thickness + plane.at(p + d * trim::CAP_WIDTH) * scale
                            };
                            (d, at(a), at(b))
                        };
                        edges.ridges.push(trim::Ridge {
                            a,
                            b,
                            top: (top_at(a), top_at(b)),
                            sides: [side(planes[i], into_i), side(planes[j], -into_i)],
                        });
                    }
                    continue;
                };
                if dressed {
                    if rise_at(a) < 1e-3 && rise_at(b) < 1e-3 {
                        edges.eaves.push((a, b, k));
                    } else {
                        edges.rakes.push((a, b, k, top_at(a), top_at(b)));
                        if shape == Shape::Shed && (top_at(a) - top_at(b)).abs() < 1e-5 {
                            edges
                                .high_edges
                                .push((a, b, k, top_at(a), trim::CAP_WIDTH * scale));
                        }
                    }
                }
                let n = plan_to_world(-dir.perp(), 0.);
                let uv = |v: Vec3| crate::uv::project(v, n);
                let [p, q, r, s] = [
                    point(a, false),
                    point(b, false),
                    point(b, true),
                    point(a, true),
                ];
                mesh.triangle([p, q, r], n, uv);
                mesh.triangle([p, r, s], n, uv);
            }
        }
        if dressed {
            let eave = base + thickness;
            trim::dress(
                &mut mesh,
                self.trim,
                points,
                &out,
                (base, eave),
                &edges,
                drop,
            );
        }
        let mut fitted = Vec::new();
        if roof {
            // The face under a point is the lowest plane there; above the
            // peak the roof is flat.
            let face = |p: Vec2| {
                let (index, value) = planes.iter().enumerate().map(|(i, a)| (i, a.at(p))).fold(
                    (usize::MAX, peak),
                    |best, next| {
                        if next.1 < best.1 { next } else { best }
                    },
                );
                parts::Face {
                    index,
                    top: base + thickness + value.max(0.) * scale,
                    gradient: planes.get(index).map_or(Vec2::ZERO, |a| a.0 * scale),
                }
            };
            let host = parts::Host {
                outline: points,
                centre,
                eave: base + thickness,
                face: &face,
            };
            fitted = parts::add(&mut mesh, &host, roof_parts);
        }
        if mesh.indices.is_empty() || mesh.positions.iter().flatten().any(|v| !v.is_finite()) {
            return Err("Invalid surface profile.");
        }
        Ok((mesh, fitted))
    }
}
