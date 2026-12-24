//! Built-up roofs: a thin deck over eaves boards, soffit and gable walls,
//! covered with slates, tiles, shingles or seamed metal. The faces come from
//! the [`skeleton`](super::skeleton) of the outline, so any simple outline
//! gets clean ridges, hips and valleys, and every crease is finished inside
//! the two faces it parts: nothing laps or shares a plane.
use super::parts::{self, Fitted, PartKind, RoofParts};
use super::profile::{self, Profile, Shape, axis};
use super::skeleton::{Rise, Skeleton};
use super::{MeshData, plan_to_world};
use crate::ornament::joinery::roof::{self, Tone};
use crate::walls::geometry;
use bevy::prelude::*;
use std::collections::HashMap;

/// What lies on the roof.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Covering {
    Smooth,
    #[default]
    Slate,
    Clay,
    Shingle,
    Seam,
}
impl Covering {
    pub const ALL: [Self; 5] = [
        Self::Slate,
        Self::Clay,
        Self::Shingle,
        Self::Seam,
        Self::Smooth,
    ];
    pub fn label(self) -> &'static str {
        match self {
            Self::Smooth => "Smooth",
            Self::Slate => "Slate",
            Self::Clay => "Clay tile",
            Self::Shingle => "Shingle",
            Self::Seam => "Standing seam",
        }
    }
    /// Name in commands and files.
    pub fn key(self) -> &'static str {
        match self {
            Self::Smooth => "smooth",
            Self::Slate => "slate",
            Self::Clay => "clay",
            Self::Shingle => "shingle",
            Self::Seam => "seam",
        }
    }
    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|c| c.key() == key)
    }
    /// Colour without a material, linear.
    fn color(self) -> [f32; 3] {
        match self {
            Self::Smooth => [0.52, 0.51, 0.49],
            Self::Slate => [0.105, 0.125, 0.15],
            Self::Clay => [0.50, 0.17, 0.085],
            Self::Shingle => [0.27, 0.17, 0.10],
            Self::Seam => [0.27, 0.31, 0.33],
        }
    }
    /// Height of the caps on ridges and hips, at the crease and at the foot.
    fn cap(self) -> (f32, f32) {
        match self {
            Self::Clay => (0.105, 0.075),
            Self::Seam => (0.05, 0.038),
            Self::Smooth => (0.035, 0.018),
            _ => (0.055, 0.034),
        }
    }
}

/// How the roof ends over one edge of the building.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum End {
    Gable,
    Hip,
    /// A gable whose top slopes back.
    Clipped,
}
impl End {
    pub const ALL: [Self; 3] = [Self::Gable, Self::Clipped, Self::Hip];
    pub fn label(self) -> &'static str {
        match self {
            Self::Gable => "Gable",
            Self::Hip => "Sloped",
            Self::Clipped => "Clipped gable",
        }
    }
    pub fn key(self) -> &'static str {
        match self {
            Self::Gable => "gable",
            Self::Hip => "hip",
            Self::Clipped => "clipped",
        }
    }
    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|e| e.key() == key)
    }
}

/// Settings of a built-up roof. A roof without `layered` is the plain solid
/// of older projects.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Form {
    pub layered: bool,
    pub covering: Covering,
    /// Gables where the building ends, on a shape that has none of its own.
    pub gabled: bool,
    /// Ends set by hand: a plan point on the edge, from the centre of the
    /// outline, so they stay where they are when the walls are redrawn.
    pub ends: Vec<(Vec2, End)>,
}
impl Form {
    pub fn new(covering: Covering) -> Self {
        Self {
            layered: true,
            covering,
            gabled: false,
            ends: Vec::new(),
        }
    }
    /// Sets the end over the edge around `at`, measured from the centre.
    pub fn set_end(&mut self, at: Vec2, end: End) {
        self.ends.retain(|(p, _)| p.distance(at) > 0.3);
        if self.ends.len() < 64 {
            self.ends.push((at, end));
        }
    }
}

/// Whether `shape` can be built up; the others stay as they were.
pub(super) fn builds(shape: Shape) -> bool {
    matches!(
        shape,
        Shape::Auto | Shape::Shed | Shape::Gable | Shape::Hip | Shape::Mansard
    )
}

/// Triangles with a tint per corner.
#[derive(Default, Debug)]
pub(super) struct Layer {
    pub mesh: MeshData,
    pub tints: Vec<[f32; 3]>,
}
impl Layer {
    fn tint(&mut self, tint: [f32; 3]) {
        self.tints.resize(self.mesh.positions.len(), tint);
    }
    pub fn colors(&self, color: [f32; 3]) -> Vec<[f32; 4]> {
        self.tints
            .iter()
            .map(|t| [color[0] * t[0], color[1] * t[1], color[2] * t[2], 1.0])
            .collect()
    }
}

/// An end a person can change, for the handles in the view.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct EndSpot {
    /// Middle of the edge in plan, from the centre of the outline.
    pub key: Vec2,
    /// Where its handle stands.
    pub at: Vec3,
    pub end: End,
}

#[derive(Default, Debug)]
pub(super) struct Built {
    /// What the roof is made of: the deck, then from triangle `second` on
    /// the boards, soffits and dormer walls.
    pub main: Layer,
    pub second: usize,
    pub cover: Layer,
    /// Flashings, gutters, joinery: in their own colours.
    pub fittings: Layer,
    /// Walls up into the gables, with the plan line they stand on.
    pub gables: Vec<(Vec2, Vec2, MeshData)>,
    /// Panes of the roof parts.
    pub glass: Layer,
    pub fitted: Vec<Fitted>,
    /// The part that was asked for.
    pub piece: MeshData,
    pub ends: Vec<EndSpot>,
    /// Highest point, and the middle of the longest eave.
    pub peak: Vec3,
    /// Middles of the eaves.
    pub eaves: Vec<Vec3>,
}

/// Colours without a material, linear: what lies on the roof, and the rest.
pub(super) fn colors(covering: Covering) -> [[f32; 3]; 2] {
    [covering.color(), [0.80, 0.78, 0.73]]
}

const LEAD: [f32; 3] = [0.20, 0.22, 0.24];
const WHITE: [f32; 3] = [0.80, 0.79, 0.76];
const ZINC: [f32; 3] = [0.33, 0.35, 0.36];

/// How far the deck reaches past the boards.
const LIP: f32 = 0.035;
const DECK: f32 = 0.03;
/// The boards rest this far below the wall head.
const SEAT: f32 = 0.01;
/// Thickness of the walls up into the gables.
const GABLE_WALL: f32 = 0.2;
/// Slope width of caps and valley flashings.
const CAP: f32 = 0.13;
const VALLEY: f32 = 0.10;
/// Most triangles spent on tiles.
const BUDGET: f32 = 320_000.0;

/// What a border of a face is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Line {
    Eave,
    Verge,
    /// Parts two faces, high and low.
    Ridge,
    Valley,
    /// Parts two faces without needing a cap.
    Flush,
}

#[derive(Clone, Debug)]
struct Face {
    ring: Vec<usize>,
    lines: Vec<Line>,
    gradient: Vec2,
}

/// The faces of a roof: points in plan with the height over the wall head.
#[derive(Clone, Debug, Default)]
struct Frame {
    points: Vec<Vec3>,
    faces: Vec<Face>,
}

impl Frame {
    fn new(points: Vec<Vec3>, rings: Vec<(Vec<usize>, Vec2)>, level_eaves: bool) -> Self {
        let mut owner = HashMap::new();
        for (f, (ring, _)) in rings.iter().enumerate() {
            for i in 0..ring.len() {
                owner.insert((ring[i], ring[(i + 1) % ring.len()]), f);
            }
        }
        let low = points.iter().fold(f32::INFINITY, |m, p| m.min(p.y));
        let line = |f: usize, a: usize, b: usize| {
            let gradient = rings[f].1;
            let Some(&g) = owner.get(&(b, a)) else {
                let level = points[a].y.max(points[b].y) < low + 2e-3;
                return if level_eaves && level {
                    Line::Eave
                } else {
                    Line::Verge
                };
            };
            let other = rings[g].1;
            let n = |g: Vec2| Vec3::new(-g.x, 1.0, -g.y).normalize();
            if n(gradient).dot(n(other)) > 0.9659 {
                return Line::Flush;
            }
            // Inward from the border the lower of two planes is a ridge's.
            let inward = (points[b].xz() - points[a].xz()).normalize_or_zero().perp();
            if (gradient - other).dot(inward) < 0.0 {
                Line::Ridge
            } else if gradient.dot(other) > 0.0
                && gradient.perp_dot(other).abs() < 1e-3 * gradient.length() * other.length()
            {
                // An eave that eases off.
                Line::Flush
            } else {
                Line::Valley
            }
        };
        let faces = rings
            .iter()
            .enumerate()
            .map(|(f, (ring, gradient))| Face {
                ring: ring.clone(),
                lines: (0..ring.len())
                    .map(|i| line(f, ring[i], ring[(i + 1) % ring.len()]))
                    .collect(),
                gradient: *gradient,
            })
            .collect();
        Self { points, faces }
    }

    fn plan(&self, face: &Face) -> Vec<Vec2> {
        face.ring.iter().map(|&i| self.points[i].xz()).collect()
    }

    /// Height over the wall head of `face` at `p`.
    fn height(&self, face: &Face, p: Vec2) -> f32 {
        // From the nearest corner, where rounding matters least.
        let q = face
            .ring
            .iter()
            .map(|&i| self.points[i])
            .min_by(|a, b| {
                a.xz()
                    .distance_squared(p)
                    .total_cmp(&b.xz().distance_squared(p))
            })
            .unwrap_or_default();
        q.y + face.gradient.dot(p - q.xz())
    }

    /// The face over `p`, or the nearest.
    fn over(&self, p: Vec2) -> usize {
        let mut best = (f32::INFINITY, 0);
        for (i, face) in self.faces.iter().enumerate() {
            let ring = self.plan(face);
            if parts::inside(&ring, p) {
                return i;
            }
            for (&a, &b) in ring.iter().zip(ring.iter().cycle().skip(1)) {
                let d = b - a;
                let t = ((p - a).dot(d) / d.length_squared().max(1e-9)).clamp(0.0, 1.0);
                let off = p.distance(a + d * t);
                if off < best.0 {
                    best = (off, i);
                }
            }
        }
        best.1
    }

    /// Adds a closed shell `depth` deep whose top lies `lift` over the
    /// frame. The underside and edges go to `below`.
    fn shell(&self, base: f32, lift: f32, depth: f32, above: &mut MeshData, below: &mut MeshData) {
        for face in &self.faces {
            let ring = self.plan(face);
            let normal = normal(face.gradient);
            for tri in geometry::triangulate(&ring) {
                let at = |y: f32| tri.map(|i| self.points[face.ring[i]] + Vec3::Y * (base + y));
                above.triangle(at(lift), normal, |p| crate::uv::project(p, normal));
                below.triangle(at(lift - depth), -normal, |p| {
                    crate::uv::project(p, -normal)
                });
            }
            for (i, line) in face.lines.iter().enumerate() {
                if !matches!(line, Line::Eave | Line::Verge) {
                    continue;
                }
                let a = self.points[face.ring[i]] + Vec3::Y * (base + lift);
                let b = self.points[face.ring[(i + 1) % face.ring.len()]] + Vec3::Y * (base + lift);
                let out = plan_to_world(-(b.xz() - a.xz()).normalize_or_zero().perp(), 0.0);
                let down = Vec3::Y * depth;
                let uv = |p: Vec3| crate::uv::project(p, out);
                below.triangle([a - down, b - down, b], out, uv);
                below.triangle([a - down, b, a], out, uv);
            }
        }
    }
}

fn normal(gradient: Vec2) -> Vec3 {
    Vec3::new(-gradient.x, 1.0, -gradient.y).normalize()
}

/// A ring drawn in by a width per edge; `None` where that turns it over.
fn inset(ring: &[Vec2], widths: &[f32]) -> Option<Vec<Vec2>> {
    let n = ring.len();
    let along: Vec<Vec2> = (0..n)
        .map(|i| (ring[(i + 1) % n] - ring[i]).normalize_or_zero())
        .collect();
    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        let j = (i + n - 1) % n;
        let (d, e) = (along[j], along[i]);
        let (u, v) = (d.perp() * widths[j], e.perp() * widths[i]);
        let det = d.perp_dot(e);
        out.push(
            ring[i]
                + if det.abs() < 0.02 {
                    (u + v) * 0.5
                } else {
                    u + d * ((v - u).perp_dot(e) / det)
                },
        );
    }
    (0..n)
        .all(|i| {
            let j = (i + 1) % n;
            ring[i].distance(ring[j]) < 2e-3
                || (out[j] - out[i]).dot(along[i]) > 0.15 * ring[i].distance(ring[j])
        })
        .then_some(out)
}

/// A repeatable number from 0 to 1.
fn chance(seed: [i32; 3]) -> f32 {
    let mut x = (seed[0] as u32)
        .wrapping_mul(0x9E37_79B1)
        .wrapping_add((seed[1] as u32).wrapping_mul(0x85EB_CA77))
        .wrapping_add((seed[2] as u32).wrapping_mul(0xC2B2_AE3D));
    x ^= x >> 15;
    x = x.wrapping_mul(0x2C1B_3C6D);
    x ^= x >> 12;
    x = x.wrapping_mul(0x297A_2D39);
    x ^= x >> 15;
    (x & 0xFF_FFFF) as f32 / 16_777_216.0
}

/// A face laid out flat: `u` along the eave and `v` up the slope, in metres.
struct Lay {
    origin: Vec3,
    along: Vec2,
    up: Vec2,
    /// Slope length per metre of plan.
    stretch: f32,
    gradient: Vec2,
    normal: Vec3,
    /// What is to be covered.
    ring: Vec<Vec2>,
    pieces: Vec<[Vec2; 3]>,
    /// Which sides of a piece are borders of the ring.
    borders: Vec<[bool; 3]>,
}

/// A rectangle of covering with a height at each corner: at the lower left,
/// lower right, upper right and upper left.
struct Plate {
    low: Vec2,
    high: Vec2,
    heights: [f32; 4],
    normals: [Vec3; 2],
    tint: [f32; 3],
    /// Draw the edges to the left and right.
    sides: bool,
}

impl Lay {
    fn new(gradient: Vec2, origin: Vec3, plan: &[Vec2]) -> Self {
        let up = gradient.normalize_or(Vec2::Y);
        let along = up.perp();
        let stretch = (1.0 + gradient.length_squared()).sqrt();
        let ring: Vec<Vec2> = plan
            .iter()
            .map(|p| {
                let d = *p - origin.xz();
                Vec2::new(d.dot(along), d.dot(up) * stretch)
            })
            .collect();
        let n = ring.len();
        let mut pieces = Vec::new();
        let mut borders = Vec::new();
        for [a, b, c] in geometry::triangulate(&ring) {
            let next = |i: usize, j: usize| (i + 1) % n == j || (j + 1) % n == i;
            let flip = (ring[b] - ring[a]).perp_dot(ring[c] - ring[a]) < 0.0;
            let [a, b, c] = if flip { [a, c, b] } else { [a, b, c] };
            pieces.push([ring[a], ring[b], ring[c]]);
            borders.push([next(a, b), next(b, c), next(c, a)]);
        }
        Self {
            origin,
            along,
            up,
            stretch,
            gradient,
            normal: normal(gradient),
            ring,
            pieces,
            borders,
        }
    }

    /// The point `raise` metres off the slope.
    fn at(&self, q: Vec2, raise: f32) -> Vec3 {
        let d = self.along * q.x + self.up * (q.y / self.stretch);
        self.origin
            + Vec3::new(
                d.x,
                self.gradient.dot(d) + raise * self.stretch.min(3.0),
                d.y,
            )
    }

    /// Range of `u` the ring covers between two heights up the slope.
    fn span(&self, lo: f32, hi: f32) -> Option<(f32, f32)> {
        let mut span: Option<(f32, f32)> = None;
        for (&a, &b) in self.ring.iter().zip(self.ring.iter().cycle().skip(1)) {
            let (a, b) = if a.y <= b.y { (a, b) } else { (b, a) };
            if b.y < lo || a.y > hi {
                continue;
            }
            let x = |y: f32| {
                if b.y - a.y < 1e-6 {
                    b.x
                } else {
                    a.x + (b.x - a.x) * ((y - a.y) / (b.y - a.y)).clamp(0.0, 1.0)
                }
            };
            for u in [
                x(lo.max(a.y)),
                x(hi.min(b.y)),
                if a.y >= lo { a.x } else { b.x },
            ] {
                let s = span.get_or_insert((u, u));
                *s = (s.0.min(u), s.1.max(u));
            }
        }
        span
    }

    /// Whether the rectangle lies inside, clear of every border.
    fn holds(&self, low: Vec2, high: Vec2) -> bool {
        if !parts::inside(&self.ring, (low + high) * 0.5) {
            return false;
        }
        self.ring
            .iter()
            .zip(self.ring.iter().cycle().skip(1))
            .all(|(&a, &b)| {
                // Clip the border against the rectangle.
                let d = b - a;
                let (mut t0, mut t1) = (0.0f32, 1.0f32);
                for (p, q) in [
                    (-d.x, a.x - low.x),
                    (d.x, high.x - a.x),
                    (-d.y, a.y - low.y),
                    (d.y, high.y - a.y),
                ] {
                    if p.abs() < 1e-9 {
                        if q <= 1e-5 {
                            return true;
                        }
                    } else if p < 0.0 {
                        t0 = t0.max(q / p);
                    } else {
                        t1 = t1.min(q / p);
                    }
                }
                t0 >= t1 - 1e-5
            })
    }

    fn plate(&self, layer: &mut Layer, plate: &Plate) {
        let Plate { low, high, .. } = *plate;
        let size = high - low;
        let [h0, h1, h2, h3] = plate.heights;
        let part = |q: Vec2| ((q.x - low.x) / size.x, (q.y - low.y) / size.y);
        let raise = |q: Vec2| {
            let (s, t) = part(q);
            (h0 + (h1 - h0) * s) * (1.0 - t) + (h3 + (h2 - h3) * s) * t
        };
        let facing = |q: Vec2| plate.normals[0].lerp(plate.normals[1], part(q).0);
        let uv = |p: Vec3| crate::uv::project(p, self.normal);
        // Corners with the kind of the edge that leaves each.
        const FRONT: u8 = 0;
        const SIDE: u8 = 1;
        const NONE: u8 = 2;
        let side = if plate.sides { SIDE } else { NONE };
        let whole = [
            (low, FRONT),
            (Vec2::new(high.x, low.y), side),
            (high, NONE),
            (Vec2::new(low.x, high.y), side),
        ];
        let mut draw = |ring: &[(Vec2, u8)]| {
            let top: Vec<Vec3> = ring.iter().map(|&(q, _)| self.at(q, raise(q))).collect();
            for i in 1..ring.len() - 1 {
                layer.mesh.smooth_triangle(
                    [top[0], top[i], top[i + 1]],
                    [facing(ring[0].0), facing(ring[i].0), facing(ring[i + 1].0)],
                    uv,
                );
            }
            layer.tint(plate.tint);
            for i in 0..ring.len() {
                let j = (i + 1) % ring.len();
                let (a, b) = (ring[i].0, ring[j].0);
                if ring[i].1 == NONE || raise(a).max(raise(b)) < 2e-3 {
                    continue;
                }
                let d = (b - a).normalize_or_zero();
                let out = self.along * d.y - self.up * (d.x / self.stretch);
                let out = Vec3::new(out.x, -d.x * self.gradient.length() / self.stretch, out.y);
                layer
                    .mesh
                    .triangle([self.at(a, 0.0), self.at(b, 0.0), top[j]], out, uv);
                layer
                    .mesh
                    .triangle([self.at(a, 0.0), top[j], top[i]], out, uv);
                layer.tint(plate.tint.map(|c| c * 0.62));
            }
        };
        if self.holds(low, high) {
            draw(&whole);
            return;
        }
        for (piece, borders) in self.pieces.iter().zip(&self.borders) {
            let mut ring = whole.to_vec();
            for k in 0..3 {
                let (a, b) = (piece[k], piece[(k + 1) % 3]);
                let d = b - a;
                let cut = if borders[k] { SIDE } else { NONE };
                let mut next = Vec::with_capacity(ring.len() + 1);
                for i in 0..ring.len() {
                    let ((p, edge), (q, _)) = (ring[i], ring[(i + 1) % ring.len()]);
                    let (s, t) = (d.perp_dot(p - a), d.perp_dot(q - a));
                    if s >= 0.0 {
                        next.push((p, edge));
                        if t < 0.0 {
                            next.push((p.lerp(q, s / (s - t)), cut));
                        }
                    } else if t >= 0.0 {
                        next.push((p.lerp(q, s / (s - t)), edge));
                    }
                }
                ring = next;
                if ring.len() < 3 {
                    break;
                }
            }
            if ring.len() >= 3 {
                draw(&ring);
            }
        }
    }

    /// Lays the covering, tiles `scale` times their size.
    fn cover(&self, layer: &mut Layer, covering: Covering, scale: f32, seed: i32) {
        let (lo, hi) = self
            .ring
            .iter()
            .fold((f32::INFINITY, f32::NEG_INFINITY), |(lo, hi), q| {
                (lo.min(q.y), hi.max(q.y))
            });
        if !lo.is_finite() || hi - lo < 0.02 {
            return;
        }
        let (width, course) = match covering {
            Covering::Smooth => return,
            Covering::Seam => return self.seams(layer),
            Covering::Slate => (0.28, 0.21),
            Covering::Clay => (0.24, 0.34),
            Covering::Shingle => (0.17, 0.15),
        };
        let (width, course) = (width * scale, course * scale);
        let rows = ((hi - lo) / course).ceil() as i32;
        for row in 0..rows {
            let v = lo + row as f32 * course;
            let top = (v + course).min(hi + 1e-3);
            let Some((left, right)) = self.span(v, top) else {
                continue;
            };
            let shift = match covering {
                Covering::Clay => 0.0,
                Covering::Slate => (row & 1) as f32 * 0.5,
                _ => chance([row, 7, seed]),
            };
            let first = (left / width - shift).floor() as i32;
            let last = (right / width - shift).ceil() as i32;
            for column in first..last {
                let u = (column as f32 + shift) * width;
                let roll = |k: i32| chance([row, column, seed.wrapping_mul(31) + k]);
                let warm = 0.94 + 0.12 * roll(2);
                let tone = match covering {
                    Covering::Clay => 0.80 + 0.36 * roll(1),
                    Covering::Shingle => 0.62 + 0.62 * roll(1),
                    _ => 0.74 + 0.50 * roll(1),
                };
                let tint = [tone * warm, tone, tone * (2.0 - warm)];
                if covering == Covering::Clay {
                    self.pantile(layer, Vec2::new(u, v), Vec2::new(width, top - v), tint);
                    continue;
                }
                let gap = 0.002 * scale;
                let thick = match covering {
                    Covering::Shingle => 0.013 + 0.008 * roll(3),
                    _ => 0.010 + 0.005 * roll(3),
                };
                self.plate(
                    layer,
                    &Plate {
                        low: Vec2::new(u + gap, v),
                        high: Vec2::new(u + width - gap, top),
                        heights: [thick, thick, 0.0015, 0.0015],
                        normals: [self.normal; 2],
                        tint,
                        sides: true,
                    },
                );
            }
        }
    }

    /// One tile with a round roll and a flat pan.
    fn pantile(&self, layer: &mut Layer, at: Vec2, size: Vec2, tint: [f32; 3]) {
        const STRIPS: [f32; 6] = [0.0, 0.40, 0.55, 0.70, 0.85, 1.0];
        const ROLL: f32 = 0.055;
        let along = plan_to_world(self.along, 0.0);
        let shape = |s: f32| {
            let t = ((s - 0.40) / 0.60).clamp(0.0, 1.0);
            let angle = std::f32::consts::PI * t;
            let height = ROLL * angle.sin().max(0.0).powf(0.8) + 0.004;
            let lean = if s < 0.40 { 0.0 } else { angle.cos() };
            (height, (self.normal - along * lean * 0.85).normalize())
        };
        for pair in STRIPS.windows(2) {
            let ((h0, n0), (h1, n1)) = (shape(pair[0]), shape(pair[1]));
            let lift = 0.018;
            self.plate(
                layer,
                &Plate {
                    low: at + Vec2::new(size.x * pair[0], 0.0),
                    high: at + Vec2::new(size.x * pair[1], size.y),
                    heights: [h0 + lift, h1 + lift, h1, h0],
                    normals: if pair[0] == 0.0 {
                        [self.normal; 2]
                    } else {
                        [n0, n1]
                    },
                    tint,
                    sides: false,
                },
            );
        }
    }

    /// Upstanding seams from eave to ridge.
    fn seams(&self, layer: &mut Layer) {
        const EVERY: f32 = 0.45;
        const HALF: f32 = 0.011;
        const HIGH: f32 = 0.032;
        let (left, right) = self
            .ring
            .iter()
            .fold((f32::INFINITY, f32::NEG_INFINITY), |(lo, hi), q| {
                (lo.min(q.x), hi.max(q.x))
            });
        let along = plan_to_world(self.along, 0.0);
        let down = -plan_to_world(self.up, self.gradient.length()).normalize_or(Vec3::Y);
        let uv = |p: Vec3| crate::uv::project(p, self.normal);
        for k in (left / EVERY).ceil() as i32..=(right / EVERY).floor() as i32 {
            let u = k as f32 * EVERY;
            let mut crossings: Vec<f32> = self
                .ring
                .iter()
                .zip(self.ring.iter().cycle().skip(1))
                .filter(|(a, b)| (a.x > u) != (b.x > u))
                .map(|(a, b)| a.y + (b.y - a.y) * (u - a.x) / (b.x - a.x))
                .collect();
            crossings.sort_by(f32::total_cmp);
            for pair in crossings.as_chunks::<2>().0 {
                let (lo, hi) = (pair[0] + 0.004, pair[1] - 0.004);
                if hi - lo < 0.05 {
                    continue;
                }
                let p = |s: f32, v: f32, h: f32| self.at(Vec2::new(u + s * HALF, v), h);
                for (q, n) in [
                    (
                        [
                            p(-1., lo, 0.),
                            p(-1., hi, 0.),
                            p(-1., hi, HIGH),
                            p(-1., lo, HIGH),
                        ],
                        -along,
                    ),
                    (
                        [
                            p(1., lo, 0.),
                            p(1., hi, 0.),
                            p(1., hi, HIGH),
                            p(1., lo, HIGH),
                        ],
                        along,
                    ),
                    (
                        [
                            p(-1., lo, HIGH),
                            p(1., lo, HIGH),
                            p(1., hi, HIGH),
                            p(-1., hi, HIGH),
                        ],
                        self.normal,
                    ),
                    (
                        [
                            p(-1., lo, 0.),
                            p(1., lo, 0.),
                            p(1., lo, HIGH),
                            p(-1., lo, HIGH),
                        ],
                        down,
                    ),
                ] {
                    layer.mesh.smooth_quad(q, [n; 4], uv);
                }
                layer.tint([1.0; 3]);
            }
        }
    }
}

struct Finish {
    covering: Covering,
    caps: bool,
    scale: f32,
}

/// Lays the covering, caps and flashings on every face, whose top is at
/// `base` over the frame's heights.
fn finish(frame: &Frame, base: f32, finish: &Finish, cover: &mut Layer, fittings: &mut Layer) {
    for (seed, face) in frame.faces.iter().enumerate() {
        let ring = frame.plan(face);
        let n = ring.len();
        let slope = face.gradient.length();
        let flat = 1.0 / (1.0 + slope * slope).sqrt();
        let wanted: Vec<f32> = (0..n)
            .map(|i| {
                let d = (ring[(i + 1) % n] - ring[i]).normalize_or_zero().perp();
                // The width is measured on the slope.
                let climb = if slope > 1e-4 {
                    d.dot(face.gradient / slope).abs()
                } else {
                    0.0
                };
                let shrink = 1.0 - climb * climb * (1.0 - flat);
                shrink
                    * match face.lines[i] {
                        Line::Ridge if finish.caps => CAP,
                        Line::Valley => VALLEY,
                        _ => 0.0,
                    }
            })
            .collect();
        let Some((inner, share)) = [1.0f32, 0.6, 0.35, 0.18, 0.0].iter().find_map(|s| {
            let widths: Vec<f32> = wanted.iter().map(|w| w * s).collect();
            Some((inset(&ring, &widths)?, *s))
        }) else {
            continue;
        };
        let lifted = |p: Vec2, raise: f32| plan_to_world(p, base + frame.height(face, p) + raise);
        let up = normal(face.gradient);
        let uv = |p: Vec3| crate::uv::project(p, up);
        if slope > 0.02 {
            let start = frame.points[face.ring[0]];
            let lay = Lay::new(face.gradient, start + Vec3::Y * base, &inner);
            lay.cover(cover, finish.covering, finish.scale, seed as i32);
        }
        if share == 0.0 {
            continue;
        }
        let (crest, foot) = finish.covering.cap();
        for i in 0..n {
            let j = (i + 1) % n;
            let (a, b, c, d) = (ring[i], ring[j], inner[j], inner[i]);
            let length = a.distance(b);
            if wanted[i] == 0.0 || length < 1e-3 {
                continue;
            }
            if face.lines[i] == Line::Valley {
                let q = [a, b, c, d].map(|p| lifted(p, 0.003));
                fittings.mesh.smooth_quad(q, [up; 4], uv);
                fittings.tint(LEAD);
                continue;
            }
            // Ridge tiles, each lapping the next a little.
            let rise = lifted(b, 0.0).distance(lifted(a, 0.0));
            let units = match finish.covering {
                Covering::Smooth | Covering::Seam => 1,
                _ => ((rise / 0.38).round() as usize).clamp(1, 400),
            };
            // Both faces of a ridge must agree on which way it laps.
            let forward = (b.x, b.y) > (a.x, a.y);
            let out = (d + c - a - b).normalize_or_zero();
            let foot_side = plan_to_world(out, 0.0);
            for k in 0..units {
                let (s, t) = (k as f32 / units as f32, (k + 1) as f32 / units as f32);
                let lap = |low: bool, end: bool| if low && !end { 0.012 } else { 0.0 };
                let (ls, lt) = if forward {
                    (lap(true, k == 0), 0.0)
                } else {
                    (0.0, lap(true, k + 1 == units))
                };
                let (p, q) = (a.lerp(b, s), a.lerp(b, t));
                let (r, w) = (d.lerp(c, t), d.lerp(c, s));
                let tone = 0.86 + 0.2 * chance([k as i32, i as i32, seed as i32]);
                let tint = [tone; 3];
                let top = [
                    lifted(p, crest + ls),
                    lifted(q, crest + lt),
                    lifted(r, foot + lt),
                    lifted(w, foot + ls),
                ];
                let face_up = (top[1] - top[0]).cross(top[3] - top[0]).normalize_or(up);
                let face_up = if face_up.y < 0.0 { -face_up } else { face_up };
                cover.mesh.smooth_quad(top, [face_up; 4], uv);
                cover.tint(tint);
                let side = [lifted(w, 0.0), lifted(r, 0.0), top[2], top[3]];
                cover.mesh.smooth_quad(side, [foot_side; 4], uv);
                // The end of a lapped tile, and of the row where nothing
                // meets it.
                let along = plan_to_world((b - a) / length, 0.0);
                let before = face.lines[(i + n - 1) % n];
                let after = face.lines[j];
                let open = |line: Line| line != Line::Ridge;
                let mut end = |p: Vec2, w: Vec2, ls: f32, from: f32, out: Vec3| {
                    let q = [
                        lifted(p, from * (crest + 0.0)),
                        lifted(w, from * foot),
                        lifted(w, foot + ls),
                        lifted(p, crest + ls),
                    ];
                    cover.mesh.smooth_quad(q, [out; 4], uv);
                };
                if k == 0 && open(before) {
                    end(p, w, ls, 0.0, -along);
                } else if ls > 0.0 {
                    end(p, w, ls, 1.0, -along);
                }
                if k + 1 == units && open(after) {
                    end(q, r, lt, 0.0, along);
                } else if lt > 0.0 {
                    end(q, r, lt, 1.0, along);
                }
                cover.tint(tint.map(|c| c * 0.6));
            }
        }
    }
}

/// A round pipe through `path`.
fn pipe(mesh: &mut MeshData, path: &[Vec3], radius: f32) {
    const SIDES: usize = 8;
    let n = path.len();
    let ring = |i: usize| {
        let before = (path[i] - path[i.saturating_sub(1)]).normalize_or_zero();
        let after = (path[(i + 1).min(n - 1)] - path[i]).normalize_or_zero();
        let along = (before + after).normalize_or(Vec3::NEG_Y);
        let x = along.any_orthonormal_vector();
        let x = if along.y.abs() > 0.3 {
            (Vec3::X - along * along.x).normalize_or(x)
        } else {
            x
        };
        let y = along.cross(x);
        std::array::from_fn::<(Vec3, Vec3), SIDES, _>(|k| {
            let (s, c) = (k as f32 / SIDES as f32 * std::f32::consts::TAU).sin_cos();
            let out = x * c + y * s;
            (path[i] + out * radius, out)
        })
    };
    for i in 0..n - 1 {
        let (a, b) = (ring(i), ring(i + 1));
        for k in 0..SIDES {
            let l = (k + 1) % SIDES;
            mesh.smooth_quad(
                [a[k].0, a[l].0, b[l].0, b[k].0],
                [a[k].1, a[l].1, b[l].1, b[k].1],
                |p| Vec2::new(k as f32 * 0.03, p.y),
            );
        }
    }
}

/// Half-round gutters along the eaves of `frame`, and pipes down to the
/// ground `drop` below the wall head at the corners of `wall`.
fn gutters(
    frame: &Frame,
    top: f32,
    base: f32,
    drop: Option<f32>,
    overhang: f32,
    fittings: &mut Layer,
) {
    const RADIUS: f32 = 0.065;
    const ARC: usize = 6;
    let eaves: Vec<(Vec2, Vec2, f32)> = frame
        .faces
        .iter()
        .flat_map(|f| {
            let n = f.ring.len();
            (0..n)
                .filter(|&i| f.lines[i] == Line::Eave)
                .map(move |i| (f.ring[i], f.ring[(i + 1) % n]))
        })
        .map(|(a, b)| {
            let (a, b) = (frame.points[a], frame.points[b]);
            (a.xz(), b.xz(), a.y)
        })
        .collect();
    let out = |e: &(Vec2, Vec2, f32)| -(e.1 - e.0).normalize_or_zero().perp();
    // The gutter's section, from its back edge round to the front and back
    // inside: metres out, and down.
    let mut section = Vec::new();
    for k in 0..=ARC {
        let (s, c) = (k as f32 / ARC as f32 * std::f32::consts::PI).sin_cos();
        section.push(Vec2::new(0.004 + RADIUS * (1.0 - c), RADIUS * s));
    }
    for k in (0..=ARC).rev() {
        let (s, c) = (k as f32 / ARC as f32 * std::f32::consts::PI).sin_cos();
        let r = RADIUS - 0.006;
        section.push(Vec2::new(0.004 + RADIUS - r * c, r * s));
    }
    for e in &eaves {
        let normal = out(e);
        let y = top + e.2 - 0.012;
        let mitre = |other: Option<&(Vec2, Vec2, f32)>| {
            other.map_or(normal, |o| {
                let m = out(o);
                (m + normal) / (1.0 + m.dot(normal)).max(0.2)
            })
        };
        let before = eaves.iter().find(|o| o.1.distance(e.0) < 2e-3);
        let after = eaves.iter().find(|o| o.0.distance(e.1) < 2e-3);
        let ring = |p: Vec2, across: Vec2| -> Vec<Vec3> {
            section
                .iter()
                .map(|q| plan_to_world(p + across * q.x, y - q.y))
                .collect()
        };
        let (a, b) = (ring(e.0, mitre(before)), ring(e.1, mitre(after)));
        let m = section.len();
        for i in 0..m {
            let j = (i + 1) % m;
            let d = section[j] - section[i];
            // Counter-clockwise from below: outward is to the right.
            let n = plan_to_world(normal * -d.y, 0.0) * -1.0 + Vec3::Y * -d.x;
            fittings.mesh.smooth_quad(
                [a[i], b[i], b[j], a[j]],
                [n.normalize_or(Vec3::Y); 4],
                |p| crate::uv::project(p, Vec3::Y),
            );
        }
        for (ring, open, way) in [(&a, before.is_none(), -1.0), (&b, after.is_none(), 1.0)] {
            if open {
                let n = plan_to_world((e.1 - e.0).normalize_or_zero() * way, 0.0);
                for i in 1..ARC {
                    fittings
                        .mesh
                        .triangle([ring[0], ring[i], ring[i + 1]], n, |p| {
                            crate::uv::project(p, n)
                        });
                }
            }
        }
        fittings.tint(ZINC);
        // A pipe where the eaves turn outward or stop.
        let Some(drop) = drop.filter(|d| *d > 0.5) else {
            continue;
        };
        let along = (e.1 - e.0).normalize_or_zero();
        let turns = after.is_none_or(|o| along.perp_dot(o.1 - o.0) > 1e-3);
        if !turns || e.0.distance(e.1) < 1.0 {
            continue;
        }
        let back = overhang + 0.12;
        let head = e.1 - along * back + normal * (0.004 + RADIUS);
        let wall = e.1 - along * back - normal * (overhang - 0.055);
        let low = y - RADIUS;
        let mut path = vec![
            plan_to_world(head, low + 0.01),
            plan_to_world(head, low - 0.06),
        ];
        let bend = head.distance(wall);
        path.push(plan_to_world(wall, low - 0.06 - bend * 0.6));
        path.push(plan_to_world(wall, base - drop));
        pipe(&mut fittings.mesh, &path, 0.038);
        fittings.tint(ZINC);
    }
}

/// Heights over the wall head by how far the outline has moved in.
struct Climb {
    stops: Vec<f64>,
    slopes: Vec<f64>,
    /// Where the wall is.
    zero: f64,
}
impl Climb {
    fn at(&self, run: f64) -> f64 {
        let raw = |run: f64| {
            let mut from = 0.0;
            let mut height = 0.0;
            for (i, slope) in self.slopes.iter().enumerate() {
                let to = self.stops.get(i).copied().unwrap_or(f64::INFINITY);
                height += (run.min(to) - from).max(0.0) * slope;
                from = to;
            }
            height
        };
        raw(run) - raw(self.zero)
    }
}

/// Ends of the building that a gable suits, unless set by hand.
fn gable_ends(outline: &[Vec2], turn: f32) -> Vec<bool> {
    let n = outline.len();
    let mut gable = vec![false; n];
    let along = |i: usize| (outline[(i + 1) % n] - outline[i]).normalize_or_zero();
    // Square enough corners at both ends.
    let square = |i: usize| {
        let (a, b, c) = (along((i + n - 1) % n), along(i), along((i + 1) % n));
        a.perp_dot(b) > 0.7 && b.perp_dot(c) > 0.7
    };
    if n == 4 && (0..4).all(square) {
        let ridge = Vec2::from_angle(turn.to_radians()).rotate(axis(outline));
        let first = usize::from(along(0).dot(ridge).abs() > along(1).dot(ridge).abs());
        gable[first] = true;
        gable[first + 2] = true;
        return gable;
    }
    let Ok(hips) = Skeleton::new(&double(outline), &vec![Rise::Slope; n], &[], None) else {
        return gable;
    };
    let mut ends: Vec<usize> = hips
        .regions
        .iter()
        .filter(|r| r.ring.len() == 3)
        .filter_map(|r| r.edge)
        .filter(|&i| square(i))
        .collect();
    ends.sort_by(|&i, &j| {
        let length = |i: usize| outline[i].distance(outline[(i + 1) % n]);
        length(i).total_cmp(&length(j))
    });
    for i in ends {
        if !gable[(i + 1) % n] && !gable[(i + n - 1) % n] {
            gable[i] = true;
        }
    }
    gable
}

fn double(points: &[Vec2]) -> Vec<bevy::math::DVec2> {
    points.iter().map(|p| p.as_dvec2()).collect()
}

/// What a roof is built for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Aim {
    #[default]
    Whole,
    /// Only to see which of its parts fit.
    Fits,
    /// To see one of them by itself.
    Piece(usize),
}

pub(super) struct Order<'a> {
    pub profile: &'a Profile,
    pub form: &'a Form,
    /// The outside of the walls, counter-clockwise.
    pub points: &'a [Vec2],
    pub base: f32,
    pub thickness: f32,
    pub drop: Option<f32>,
    pub parts: &'a RoofParts,
    pub aim: Aim,
}

const FIT: &str = "The overhang does not fit this outline. Reduce it.";

impl Order<'_> {
    /// The edges of `outline` and how each carries the roof.
    fn ends(&self, outline: &[Vec2], centre: Vec2) -> Vec<(End, bool)> {
        let n = outline.len();
        let gable = self.profile.shape == Shape::Gable || self.form.gabled;
        let mut ends: Vec<(End, bool)> = if gable {
            gable_ends(outline, self.profile.turn)
                .into_iter()
                .map(|g| (if g { End::Gable } else { End::Hip }, true))
                .collect()
        } else {
            vec![(End::Hip, true); n]
        };
        for (i, end) in ends.iter_mut().enumerate() {
            let d = |i: usize| outline[(i + 1) % n] - outline[i % n];
            let (a, b, c) = (d(i + n - 1), d(i), d(i + 1));
            // A gable needs an outward corner at both ends.
            let sharp = |u: Vec2, v: Vec2| u.perp_dot(v) > 0.2 * u.length() * v.length();
            end.1 = sharp(a, b) && sharp(b, c);
        }
        for (at, end) in &self.form.ends {
            let p = centre + *at;
            let near = (0..n).min_by(|&i, &j| {
                let off = |i: usize| {
                    let (a, b) = (outline[i], outline[(i + 1) % n]);
                    p.distance((a + b) * 0.5) + geometry::segment_distance(p, p, a, b)
                };
                off(i).total_cmp(&off(j))
            });
            if let Some(i) = near.filter(|&i| ends[i].1) {
                ends[i].0 = *end;
            }
        }
        ends
    }

    /// The faces over the walls grown by `grow`.
    fn frame(&self, grow: f32, centre: Vec2) -> Result<(Frame, Vec<Vec2>), &'static str> {
        let outline = if grow > 1e-4 {
            profile::offset(self.points, &vec![grow; self.points.len()]).ok_or(FIT)?
        } else {
            self.points.to_vec()
        };
        if self.profile.shape == Shape::Shed {
            return Ok((self.lean_to(&outline, grow), outline));
        }
        let n = outline.len();
        let rises: Vec<Rise> = self
            .ends(&outline, centre)
            .iter()
            .enumerate()
            .map(|(i, (end, _))| match end {
                End::Hip => Rise::Slope,
                End::Gable => Rise::Upright(f64::INFINITY),
                End::Clipped => {
                    // Measured from the wall, so the boards agree.
                    let half = (outline[i].distance(outline[(i + 1) % n]) * 0.5 - grow).max(0.1);
                    Rise::Upright(f64::from(grow + half * 0.55))
                }
            })
            .collect();
        let plan = double(&outline);
        let mansard = self.profile.shape == Shape::Mansard;
        let zero = f64::from(grow);
        let reach = if mansard || self.profile.by_height {
            Skeleton::new(&plan, &rises, &[], None)?.reach() - zero
        } else {
            0.0
        };
        if (mansard || self.profile.by_height) && reach < 0.05 {
            return Err("Not enough room for this profile.");
        }
        let shoulder = zero + (reach * 0.3).min(1.6);
        let mut slope = f64::from(self.profile.pitch).to_radians().tan();
        let upper = |slope: f64| (slope * 0.25).clamp(0.2, 0.55).min(slope);
        if self.profile.by_height {
            let rise = f64::from(self.profile.rise.max(0.01));
            slope = rise / reach;
            if mansard {
                // The upper part follows the lower, so close in on it.
                for _ in 0..24 {
                    let low = shoulder - zero;
                    let made = low * slope + (reach - low) * upper(slope);
                    slope *= rise / made.max(1e-6);
                }
            }
        }
        let mut climb = Climb {
            stops: vec![],
            slopes: vec![slope],
            zero,
        };
        if slope > 1.2 && grow > 0.05 {
            // A steep roof eases off over its eaves.
            climb.stops.push(zero);
            climb.slopes.insert(0, 0.62);
        }
        if mansard {
            climb.stops.push(shoulder);
            climb.slopes.push(upper(slope));
        }
        let made = Skeleton::new(&plan, &rises, &climb.stops, None)?;
        let points = made
            .points
            .iter()
            .map(|p| Vec3::new(p.at.x as f32, climb.at(p.run) as f32, p.at.y as f32))
            .collect();
        let rings = made
            .regions
            .iter()
            .filter(|r| !r.upright)
            .map(|r| {
                let gradient = r.edge.map_or(Vec2::ZERO, |edge| {
                    let (_, inward) = made.run_at(edge, plan[edge]);
                    (inward * climb.slopes[r.band]).as_vec2()
                });
                (r.ring.clone(), gradient)
            })
            .collect();
        Ok((Frame::new(points, rings, true), outline))
    }

    /// One plane, rising away from the lowest side.
    fn lean_to(&self, outline: &[Vec2], _grow: f32) -> Frame {
        let up = Vec2::from_angle(self.profile.turn.to_radians())
            .rotate(axis(self.points))
            .perp();
        let (lo, hi) = profile::range(self.points, up);
        let slope = if self.profile.by_height {
            self.profile.rise / (hi - lo).max(0.1)
        } else {
            self.profile.pitch.to_radians().tan()
        };
        let points = outline
            .iter()
            .map(|p| plan_to_world(*p, (p.dot(up) - lo) * slope))
            .collect();
        Frame::new(
            points,
            vec![((0..outline.len()).collect(), up * slope)],
            true,
        )
    }

    pub fn build(&self) -> Result<Built, &'static str> {
        let centre = super::dome::centroid(self.points).map_or(Vec2::ZERO, |(c, _)| c);
        let trim = self.profile.trim;
        let overhang = self.profile.overhang.max(0.0);
        let boards = trim.fascia;
        let lip = if boards { LIP } else { 0.0 };
        let (deck, outline) = self.frame(overhang + lip, centre)?;
        let slope = f64::from(self.profile.pitch).to_radians().tan().min(1.0) as f32;
        let thick = self.thickness * (1.0 + slope * slope).sqrt();
        let base = self.base - SEAT;
        // Heights of the deck's top and of the boards' over the frame.
        let depth = if boards { thick } else { 0.0 };
        let top = if boards { depth + DECK } else { thick };
        let mut out = Built::default();
        let mut below = Layer::default();
        if boards {
            deck.shell(base, top, DECK, &mut out.main.mesh, &mut Default::default());
            // The lip belongs to the covering, all round.
            let mut lip = MeshData::default();
            deck.shell(base, top, DECK, &mut Default::default(), &mut lip);
            append(&mut out.main.mesh, lip);
        } else {
            deck.shell(base, top, top, &mut out.main.mesh, &mut below.mesh);
        }
        out.main.tint([1.0; 3]);
        below.tint([1.0; 3]);
        let body = if boards {
            let (body, _) = self.frame(overhang, centre)?;
            let mut above = MeshData::default();
            // A little into the deck, so the two never share a face.
            let into = DECK * 0.2;
            body.shell(
                base,
                depth + into,
                depth + into,
                &mut above,
                &mut below.mesh,
            );
            append(&mut below.mesh, above);
            below.tint([1.0; 3]);
            body
        } else {
            deck.clone()
        };
        // Tiles, thinned out over very large roofs.
        let area: f32 = deck
            .faces
            .iter()
            .map(|f| {
                geometry::signed_area(&deck.plan(f)).abs()
                    * (1.0 + f.gradient.length_squared()).sqrt()
            })
            .sum();
        let each = match self.form.covering {
            Covering::Clay => 20.0 / (0.24 * 0.34),
            Covering::Shingle => 8.0 / (0.17 * 0.15),
            _ => 8.0 / (0.28 * 0.21),
        };
        let how = Finish {
            covering: self.form.covering,
            caps: trim.ridge,
            scale: (area * each / BUDGET).sqrt().max(1.0),
        };
        let whole = self.aim == Aim::Whole;
        if whole {
            finish(&deck, base + top, &how, &mut out.cover, &mut out.fittings);
        }
        if trim.gutters && whole {
            gutters(
                &body,
                base + depth,
                self.base,
                self.drop,
                overhang,
                &mut out.fittings,
            );
        }
        let boarded = outline_of(&body);
        if whole {
            self.gables(&body, base, depth.max(top * 0.6), &mut out);
        }
        let host = parts::Host {
            outline: &boarded,
            centre,
            // Just within the boards, where parts may reach.
            eave: base + top + 0.004 + body.points.iter().fold(f32::INFINITY, |m, p| m.min(p.y)),
            face: &|p: Vec2| {
                let index = deck.over(p);
                let face = &deck.faces[index];
                parts::Face {
                    index,
                    top: base + top + deck.height(face, p),
                    gradient: face.gradient,
                }
            },
        };
        let mut trial = MeshData::default();
        out.fitted = parts::add(&mut trial, &host, self.parts);
        for fitted in &out.fitted {
            if self.aim == Aim::Fits || matches!(self.aim, Aim::Piece(s) if s != fitted.slot) {
                continue;
            }
            let made = build_part(&self.parts.0[fitted.slot], &host, &how);
            if self.aim != Aim::Whole {
                out.piece = made.whole();
                continue;
            }
            let own = [
                &mut out.main,
                &mut below,
                &mut out.cover,
                &mut out.fittings,
                &mut out.glass,
            ];
            for (layer, more) in own.into_iter().zip(made.layers()) {
                append(&mut layer.mesh, more.mesh);
                layer.tints.extend(more.tints);
            }
        }
        out.main.tint([1.0; 3]);
        out.second = out.main.mesh.indices.len() / 3;
        append(&mut out.main.mesh, below.mesh);
        out.main.tints.extend(below.tints);
        // Handles.
        let n = outline.len();
        if self.profile.shape != Shape::Shed {
            for (i, (end, can)) in self.ends(&outline, centre).into_iter().enumerate() {
                if can && n <= 40 {
                    let (a, b) = (outline[i], outline[(i + 1) % n]);
                    let mid = (a + b) * 0.5;
                    out.ends.push(EndSpot {
                        key: mid - centre,
                        at: plan_to_world(mid, base + top),
                        end,
                    });
                }
            }
        }
        let lifted = |p: Vec3| p + Vec3::Y * (base + top);
        out.peak = deck
            .points
            .iter()
            .copied()
            .max_by(|a, b| a.y.total_cmp(&b.y))
            .map_or(Vec3::ZERO, |peak| {
                // The middle of a level ridge.
                let level: Vec<Vec3> = deck
                    .points
                    .iter()
                    .copied()
                    .filter(|p| p.y > peak.y - 1e-3)
                    .collect();
                let mid = level.iter().sum::<Vec3>() / level.len() as f32;
                let near = level
                    .into_iter()
                    .min_by(|a, b| a.distance(mid).total_cmp(&b.distance(mid)))
                    .unwrap_or(peak);
                lifted(
                    if parts::inside(&outline, mid.xz())
                        && (deck.height(&deck.faces[deck.over(mid.xz())], mid.xz()) - peak.y).abs()
                            < 0.02
                    {
                        mid
                    } else {
                        near
                    },
                )
            });
        out.eaves = deck
            .faces
            .iter()
            .flat_map(|f| {
                (0..f.ring.len())
                    .filter(|&i| f.lines[i] == Line::Eave)
                    .map(|i| (f.ring[i], f.ring[(i + 1) % f.ring.len()]))
            })
            .map(|(a, b)| (deck.points[a], deck.points[b]))
            .filter(|(a, b)| a.distance(*b) > 0.5)
            .map(|(a, b)| lifted((a + b) * 0.5))
            .collect();
        if out
            .main
            .mesh
            .positions
            .iter()
            .chain(&out.cover.mesh.positions)
            .flatten()
            .any(|v| !v.is_finite())
            || out.main.mesh.indices.is_empty()
        {
            return Err("Invalid surface profile.");
        }
        Ok(out)
    }

    /// Carries the walls up to the underside where it leaves them.
    fn gables(&self, frame: &Frame, base: f32, depth: f32, out: &mut Built) {
        let n = self.points.len();
        let along = |i: usize| (self.points[(i + 1) % n] - self.points[i]).normalize_or_zero();
        // The inner face, mitred at the corners.
        let inner = |i: usize| {
            let (d, e) = (along((i + n - 1) % n), along(i));
            let (u, v) = (d.perp(), e.perp());
            self.points[i] + (u + v) * GABLE_WALL / (1.0 + u.dot(v)).max(0.3)
        };
        for i in 0..n {
            let (a, b) = (self.points[i], self.points[(i + 1) % n]);
            let (c, d) = (inner(i), inner((i + 1) % n));
            if (d - c).dot(b - a) <= 0.0 {
                continue;
            }
            // Only where the roof leaves the wall line.
            let under = |face: &Face, p: Vec2| base + frame.height(face, p) - self.base;
            let inward = along(i).perp();
            let clear = frame.faces.iter().any(|face| {
                let run = clip(&frame.plan(face), a + inward * 1e-3, inward);
                let run = clip(&run, a + inward * 2e-3, -inward);
                let run = clip(&run, a, along(i));
                clip(&run, b, -along(i))
                    .iter()
                    .any(|&p| under(face, p) > 0.03)
            });
            if !clear {
                continue;
            }
            // Up into the boards, so no light shows.
            let sunk = depth * 0.5;
            let mut mesh = MeshData::default();
            let strip = [a, b, d, c];
            let side = |k: usize| (strip[(k + 1) % 4] - strip[k]).normalize_or_zero();
            for face in &frame.faces {
                let ring = frame.plan(face);
                for tri in geometry::triangulate(&ring) {
                    // The piece of the wall under this part of the roof.
                    let mut piece = tri.map(|k| ring[k]).to_vec();
                    for (k, &at) in strip.iter().enumerate() {
                        piece = clip(&piece, at, side(k).perp());
                    }
                    if let Some(up) = face.gradient.try_normalize() {
                        let foot = ring[0] - up * (under(face, ring[0]) / face.gradient.length());
                        piece = clip(&piece, foot, up);
                    }
                    if piece.len() < 3 || geometry::signed_area(&piece).abs() < 1e-7 {
                        continue;
                    }
                    let top = |p: Vec2| self.base + under(face, p).max(0.0) + sunk;
                    let up = normal(face.gradient);
                    for k in 1..piece.len() - 1 {
                        let q = [piece[0], piece[k], piece[k + 1]];
                        let head = q.map(|p| plan_to_world(p, top(p)));
                        mesh.triangle(head, up, |v| crate::uv::project(v, up));
                        let foot = q.map(|p| plan_to_world(p, self.base));
                        mesh.triangle(foot, Vec3::NEG_Y, |v| crate::uv::project(v, Vec3::NEG_Y));
                    }
                    // Its sides, where they are the wall's.
                    for (k, &p) in piece.iter().enumerate() {
                        let q = piece[(k + 1) % piece.len()];
                        let on = |s: usize| {
                            let off = |v: Vec2| (v - strip[s]).dot(side(s).perp()).abs();
                            off(p) < 1e-4 && off(q) < 1e-4
                        };
                        let Some(s) = (0..4).find(|&s| on(s)) else {
                            continue;
                        };
                        // An end that runs into the next wall's is not seen.
                        if s % 2 == 1 && top(p).max(top(q)) - self.base <= sunk + 0.02 {
                            continue;
                        }
                        let n = plan_to_world(-side(s).perp(), 0.0);
                        mesh.smooth_quad(
                            [
                                plan_to_world(p, self.base),
                                plan_to_world(q, self.base),
                                plan_to_world(q, top(q)),
                                plan_to_world(p, top(p)),
                            ],
                            [n; 4],
                            |v| crate::uv::project(v, n),
                        );
                    }
                }
            }
            if !mesh.indices.is_empty() {
                out.gables.push((a, b, mesh));
            }
        }
    }
}

/// What of a convex outline lies on the side of `at` that `inward` points to.
fn clip(ring: &[Vec2], at: Vec2, inward: Vec2) -> Vec<Vec2> {
    let mut out = Vec::with_capacity(ring.len() + 1);
    for (&a, &b) in ring.iter().zip(ring.iter().cycle().skip(1)) {
        let (s, t) = ((a - at).dot(inward), (b - at).dot(inward));
        if s >= 0.0 {
            out.push(a);
        }
        if (s < 0.0) != (t < 0.0) {
            out.push(a.lerp(b, s / (s - t)));
        }
    }
    out
}

/// The outer ring of a frame.
fn outline_of(frame: &Frame) -> Vec<Vec2> {
    let mut next = HashMap::new();
    for face in &frame.faces {
        for i in 0..face.ring.len() {
            if matches!(face.lines[i], Line::Eave | Line::Verge) {
                next.insert(face.ring[i], face.ring[(i + 1) % face.ring.len()]);
            }
        }
    }
    let Some(&start) = next.keys().min() else {
        return Vec::new();
    };
    let mut ring = vec![frame.points[start].xz()];
    let mut at = start;
    while let Some(&n) = next.get(&at) {
        if n == start || ring.len() > next.len() {
            break;
        }
        ring.push(frame.points[n].xz());
        at = n;
    }
    ring
}

pub(super) fn append(mesh: &mut MeshData, part: MeshData) {
    let base = mesh.positions.len() as u32;
    mesh.positions.extend(part.positions);
    mesh.normals.extend(part.normals);
    mesh.uvs.extend(part.uvs);
    mesh.indices
        .extend(part.indices.into_iter().map(|i| i + base));
}

/// The layers of one roof part.
#[derive(Default)]
struct Part {
    main: Layer,
    below: Layer,
    cover: Layer,
    fittings: Layer,
    glass: Layer,
}

impl Part {
    fn layers(self) -> [Layer; 5] {
        [self.main, self.below, self.cover, self.fittings, self.glass]
    }

    fn whole(self) -> MeshData {
        let mut whole = MeshData::default();
        for layer in self.layers() {
            append(&mut whole, layer.mesh);
        }
        whole
    }

    /// Takes in what was made about the origin, its axes laid along `x`, `y`
    /// and `z` at `at`.
    fn stand(&mut self, pieces: roof::Pieces, at: Vec3, [x, y, z]: [Vec3; 3]) {
        let turn = |p: [f32; 3]| x * p[0] + y * p[1] + z * p[2];
        for (tone, mut mesh) in pieces {
            for p in &mut mesh.positions {
                *p = (at + turn(*p)).to_array();
            }
            for n in &mut mesh.normals {
                *n = turn(*n).to_array();
            }
            let (layer, tint) = match tone {
                Tone::Wall => (&mut self.below, [1.0; 3]),
                Tone::Glass => (&mut self.glass, [1.0; 3]),
                Tone::Paint => (&mut self.fittings, WHITE),
                Tone::Lead => (&mut self.fittings, LEAD),
                Tone::Iron => (&mut self.fittings, [0.035, 0.037, 0.04]),
                Tone::Stone => (&mut self.fittings, [0.42, 0.40, 0.37]),
                Tone::Clay => (&mut self.fittings, [0.46, 0.19, 0.10]),
                Tone::Cloth => (&mut self.fittings, [0.62, 0.57, 0.48]),
                Tone::Dark => (&mut self.fittings, [0.012, 0.012, 0.013]),
            };
            append(&mut layer.mesh, mesh);
            layer.tint(tint);
        }
    }
}

/// A part as it would look on an endless slope: to show it where it does
/// not fit. `hit` is a point on the roof, `eave` the height of its eaves.
pub(super) fn loose(
    part: &parts::RoofPart,
    covering: Covering,
    centre: Vec2,
    eave: f32,
    hit: Vec3,
    gradient: Vec2,
) -> Option<MeshData> {
    if part.kind.gabled() && gradient.length() < 0.05 {
        return None;
    }
    let host = parts::Host {
        outline: &[],
        centre,
        eave,
        face: &|p: Vec2| parts::Face {
            index: 0,
            top: hit.y + gradient.dot(p - hit.xz()),
            gradient,
        },
    };
    let how = Finish {
        covering,
        caps: true,
        scale: 1.0,
    };
    Some(build_part(part, &host, &how).whole())
}

/// Builds a dormer, cross gable, chimney or skylight that fits.
fn build_part(part: &parts::RoofPart, host: &parts::Host, how: &Finish) -> Part {
    let mut out = Part::default();
    let mut at = host.centre + part.at;
    let face = (host.face)(at);
    let down = (-face.gradient).try_normalize().unwrap_or(Vec2::Y);
    let across = down.perp();
    let slope = face.gradient.length();
    let half = part.width * 0.5;
    let front_out = plan_to_world(down, 0.0);
    let axes = [Vec3::Y.cross(front_out), Vec3::Y, front_out];
    // How far tiles stand out of the deck.
    let raise = how.covering.cap().1.max(0.02);
    match part.kind {
        PartKind::Dormer | PartKind::CrossGable => {
            let mut front = face.top;
            let mut wall = part.height.max(0.0);
            let cross = part.kind == PartKind::CrossGable;
            if cross {
                at += down * ((face.top - host.eave) / slope);
                front = host.eave;
                wall = 0.0;
            }
            let pitch = part.pitch.to_radians().tan();
            let eave = front + wall;
            let rise = half * pitch;
            // The eaves of a cross gable are the roof's own.
            let over = if cross { 0.0 } else { 0.10f32.min(half * 0.3) };
            let reach = if cross { 0.02 } else { 0.12 };
            let shape = roof::Front {
                width: part.width,
                wall,
                pitch,
                over,
                nose: reach,
                slope,
                raise,
            };
            // The walls, from inside the roof up to their own eaves.
            // At the eaves it only has to meet the boards.
            let deep = if cross { 0.12 } else { 0.35 };
            let back = (rise + wall) / slope + 0.05;
            let foot = plan_to_world(at, front);
            let place = |x: f32, y: f32, z: f32| foot + axes[0] * x + axes[1] * y + axes[2] * z;
            let below = &mut out.below;
            let flat = |mesh: &mut MeshData, ring: &[Vec3], n: Vec3| {
                for i in 1..ring.len() - 1 {
                    mesh.triangle([ring[0], ring[i], ring[i + 1]], n, |p| {
                        crate::uv::project(p, n)
                    });
                }
            };
            let top = |x: f32| wall + (half - x.abs()) * pitch;
            let front_face = |mesh: &mut MeshData, ring: &[[f32; 2]]| {
                let ring: Vec<Vec3> = ring.iter().map(|p| place(p[0], p[1], 0.0)).collect();
                flat(mesh, &ring, front_out);
            };
            if let Some(light) = shape.light() {
                // Round the opening, which is lined up to the window.
                let (a, b) = (light.min, light.max);
                for ring in [
                    vec![[-half, -deep], [a.x, -deep], [a.x, top(a.x)], [-half, wall]],
                    vec![[b.x, -deep], [half, -deep], [half, wall], [b.x, top(b.x)]],
                    vec![[a.x, -deep], [b.x, -deep], [b.x, a.y], [a.x, a.y]],
                    vec![
                        [a.x, b.y],
                        [b.x, b.y],
                        [b.x, top(b.x)],
                        [0.0, top(0.0)],
                        [a.x, top(a.x)],
                    ],
                ] {
                    front_face(&mut below.mesh, &ring);
                }
                let corners = [[a.x, a.y], [b.x, a.y], [b.x, b.y], [a.x, b.y]];
                for (i, n) in [axes[1], -axes[0], -axes[1], axes[0]]
                    .into_iter()
                    .enumerate()
                {
                    let (p, q) = (corners[i], corners[(i + 1) % 4]);
                    flat(
                        &mut below.mesh,
                        &[
                            place(p[0], p[1], 0.0),
                            place(q[0], q[1], 0.0),
                            place(q[0], q[1], -roof::BACK),
                            place(p[0], p[1], -roof::BACK),
                        ],
                        n,
                    );
                }
            } else {
                front_face(
                    &mut below.mesh,
                    &[
                        [-half, -deep],
                        [half, -deep],
                        [half, wall],
                        [0.0, wall + rise],
                        [-half, wall],
                    ],
                );
            }
            if !cross {
                for s in [-1.0f32, 1.0] {
                    let x = s * half;
                    flat(
                        &mut below.mesh,
                        &[
                            place(x, -deep, 0.0),
                            place(x, -deep, -back),
                            place(x, wall, -back),
                            place(x, wall, 0.0),
                        ],
                        axes[0] * s,
                    );
                }
            }
            below.tint([1.0; 3]);
            // Its own roof: two faces that run back into the slope.
            let lift = 0.05;
            let nose = at + down * reach;
            let run = |y: f32| at - down * ((y - front) / slope);
            let low = eave - over * pitch;
            let (ridge_back, eave_back) = (run(eave + rise + lift), run(low + lift));
            let wide = across * (half + over);
            let points = vec![
                plan_to_world(nose, eave + rise),
                plan_to_world(ridge_back, eave + rise),
                plan_to_world(eave_back + wide, low),
                plan_to_world(nose + wide, low),
                plan_to_world(eave_back - wide, low),
                plan_to_world(nose - wide, low),
            ];
            let g = across * pitch;
            let turn = |ring: Vec<usize>| {
                let plan: Vec<Vec2> = ring.iter().map(|&i| points[i].xz()).collect();
                if geometry::signed_area(&plan) < 0.0 {
                    ring.into_iter().rev().collect()
                } else {
                    ring
                }
            };
            let rings = vec![(turn(vec![0, 3, 2, 1]), -g), (turn(vec![0, 1, 4, 5]), g)];
            let frame = Frame::new(points, rings, false);
            frame.shell(0.0, lift, lift, &mut out.main.mesh, &mut out.below.mesh);
            out.main.tint([1.0; 3]);
            out.below.tint([1.0; 3]);
            finish(&frame, lift, how, &mut out.cover, &mut out.fittings);
            let work = if cross {
                roof::gable(&shape)
            } else {
                roof::dormer(&shape)
            };
            out.stand(work, foot, axes);
        }
        PartKind::Chimney => {
            let long = part.depth.max(0.01) * 0.5;
            let around: Vec<parts::Face> = [-1.0, 0.0, 1.0]
                .into_iter()
                .flat_map(|x| [-1.0, 0.0, 1.0].map(|y| at + across * x * half + down * y * long))
                .map(|p| (host.face)(p))
                .collect();
            let tops = || around.iter().map(|f| f.top);
            let same = around.iter().all(|f| f.index == face.index);
            let stack = roof::Stack {
                half: Vec2::new(half, long),
                low: tops().fold(f32::INFINITY, f32::min) - 0.3 - face.top,
                high: tops().fold(f32::NEG_INFINITY, f32::max) + part.height.max(0.05) - face.top,
                slope: (same && slope > 0.02).then_some(slope),
                raise,
            };
            out.stand(roof::chimney(&stack), plan_to_world(at, face.top), axes);
        }
        PartKind::Skylight => {
            let normal = normal(face.gradient);
            let up = Vec3::new(-down.x, slope, -down.y).normalize();
            let work = roof::skylight(part.width, part.depth.max(0.01), raise);
            out.stand(
                work,
                plan_to_world(at, face.top),
                [up.cross(normal), up, normal],
            );
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::super::skeleton::tests::{Dice, outlines, random_plan};
    use super::super::trim::Trim;
    use super::*;
    use crate::solid::check::{Report, of_mesh, parts as solids};

    fn profile(shape: Shape, overhang: f32) -> Profile {
        Profile {
            shape,
            overhang,
            pitch: if shape == Shape::Mansard { 65. } else { 36. },
            trim: Trim {
                fascia: true,
                ridge: true,
                gutters: true,
            },
            ..default()
        }
    }

    fn order<'a>(
        profile: &'a Profile,
        form: &'a Form,
        points: &'a [Vec2],
        parts: &'a RoofParts,
    ) -> Order<'a> {
        Order {
            profile,
            form,
            points,
            base: 3.0,
            thickness: 0.15,
            drop: Some(3.0),
            parts,
            aim: Aim::Whole,
        }
    }

    const SHAPES: [Shape; 5] = [
        Shape::Auto,
        Shape::Hip,
        Shape::Gable,
        Shape::Shed,
        Shape::Mansard,
    ];

    #[test]
    fn every_outline_is_roofed_and_closed() {
        let none = RoofParts::default();
        let mut report = Report::default();
        for (name, outline) in outlines() {
            let points: Vec<Vec2> = outline.iter().map(|p| p.as_vec2()).collect();
            for shape in SHAPES {
                for overhang in [0.0, 0.4] {
                    for fascia in [true, false] {
                        let mut p = profile(shape, overhang);
                        p.trim.fascia = fascia;
                        let form = Form::new(Covering::Smooth);
                        let case = format!("{name} {shape:?} {overhang} boards={fascia}");
                        let built = order(&p, &form, &points, &none)
                            .build()
                            .unwrap_or_else(|e| panic!("{case}: {e}"));
                        report.add(case, &solids(&of_mesh(&built.main.mesh)), false);
                    }
                }
            }
        }
        report.finish();
    }

    #[test]
    fn random_plans_are_roofed() {
        let mut dice = Dice(5);
        let none = RoofParts::default();
        for i in 0..200 {
            let points: Vec<Vec2> = random_plan(&mut dice)
                .iter()
                .map(|p| p.as_vec2() * 2.0)
                .collect();
            for shape in SHAPES {
                let p = profile(shape, 0.35);
                let form = Form::new(Covering::Smooth);
                if let Err(e) = order(&p, &form, &points, &none).build() {
                    panic!("plan {i} {shape:?}: {e} {points:?}");
                }
            }
        }
    }

    #[test]
    fn coverings_stay_on_the_roof() {
        let none = RoofParts::default();
        for (name, outline) in outlines() {
            let points: Vec<Vec2> = outline.iter().map(|p| p.as_vec2()).collect();
            for covering in Covering::ALL {
                for shape in [Shape::Hip, Shape::Gable] {
                    let p = profile(shape, 0.3);
                    let form = Form::new(covering);
                    let built = order(&p, &form, &points, &none).build().unwrap();
                    let box_of = |m: &MeshData| {
                        m.positions
                            .iter()
                            .fold((Vec3::INFINITY, Vec3::NEG_INFINITY), |(lo, hi), p| {
                                (lo.min(Vec3::from(*p)), hi.max(Vec3::from(*p)))
                            })
                    };
                    let (deck, tiles) = (box_of(&built.main.mesh), box_of(&built.cover.mesh));
                    assert!(
                        covering == Covering::Smooth || !built.cover.mesh.indices.is_empty(),
                        "{name} {covering:?}"
                    );
                    if built.cover.mesh.indices.is_empty() {
                        continue;
                    }
                    assert!(
                        tiles.0.cmpge(deck.0 - 0.02).all() && tiles.1.cmple(deck.1 + 0.16).all(),
                        "{name} {covering:?} {shape:?}: {tiles:?} over {deck:?}"
                    );
                    assert_eq!(built.cover.tints.len(), built.cover.mesh.positions.len());
                    assert_eq!(built.main.tints.len(), built.main.mesh.positions.len());
                }
            }
        }
    }

    #[test]
    fn every_kind_of_part_fits() {
        let points = [
            Vec2::ZERO,
            Vec2::new(12., 0.),
            Vec2::new(12., 9.),
            Vec2::new(0., 9.),
        ];
        for shape in [Shape::Auto, Shape::Hip, Shape::Gable] {
            for overhang in [0., 0.35] {
                for boards in [true, false] {
                    for kind in PartKind::ALL {
                        let mut p = profile(shape, overhang);
                        p.trim.fascia = boards;
                        let mut parts = RoofParts::default();
                        parts.0[0] = parts::RoofPart {
                            enabled: true,
                            at: Vec2::new(0.4, -2.4),
                            ..parts::RoofPart::preset(kind)
                        };
                        let built = order(&p, &Form::new(Covering::Slate), &points, &parts)
                            .build()
                            .unwrap();
                        assert_eq!(built.fitted.len(), 1, "{shape:?} {overhang} {kind:?}");
                    }
                }
            }
        }
    }

    /// Tiles cover the whole of each face: as much area in plan as the deck,
    /// less what caps and flashings take.
    #[test]
    fn slates_leave_no_holes() {
        let none = RoofParts::default();
        for (name, outline) in outlines() {
            let points: Vec<Vec2> = outline.iter().map(|p| p.as_vec2()).collect();
            let mut p = profile(Shape::Hip, 0.3);
            p.trim.ridge = false;
            p.trim.gutters = false;
            let form = Form::new(Covering::Slate);
            let built = order(&p, &form, &points, &none).build().unwrap();
            let plan = |layer: &Layer| -> f32 {
                layer
                    .mesh
                    .indices
                    .as_chunks::<3>()
                    .0
                    .iter()
                    .map(|t| t.map(|i| Vec3::from(layer.mesh.positions[i as usize])))
                    .filter(|t| (t[1] - t[0]).cross(t[2] - t[0]).normalize_or_zero().y > 0.5)
                    .map(|t| {
                        (t[1].xz() - t[0].xz())
                            .perp_dot(t[2].xz() - t[0].xz())
                            .abs()
                            * 0.5
                    })
                    .sum()
            };
            let grown = profile::offset(&points, &vec![0.3 + LIP; points.len()]).unwrap();
            let whole = geometry::signed_area(&grown);
            let covered = plan(&built.cover) + plan(&built.fittings);
            assert!(
                (0.95..1.01).contains(&(covered / whole)),
                "{name}: {covered} of {whole}"
            );
        }
    }

    #[test]
    fn ends_set_by_hand_stay_on_their_edge() {
        let none = RoofParts::default();
        let points = [
            Vec2::ZERO,
            Vec2::X * 9.0,
            Vec2::new(9.0, 5.0),
            Vec2::Y * 5.0,
        ];
        let p = profile(Shape::Hip, 0.3);
        let mut form = Form::new(Covering::Smooth);
        form.set_end(Vec2::new(4.5, 0.0), End::Gable);
        let gables = |points: &[Vec2], form: &Form| {
            order(&p, form, points, &none).build().unwrap().gables.len()
        };
        assert_eq!(gables(&points, &form), 1);
        // The same outline started from another corner.
        let mut turned = points;
        turned.rotate_left(1);
        assert_eq!(gables(&turned, &form), 1);
        form.set_end(Vec2::new(4.5, 0.0), End::Hip);
        assert_eq!(form.ends.len(), 1);
        assert_eq!(gables(&points, &form), 0);
    }

    /// Walls into gables beside a sharp corner once came out through the
    /// next face of the roof.
    #[test]
    fn gable_walls_stay_under_the_roof() {
        let mut dice = Dice(77);
        let none = RoofParts::default();
        let mut walls = 0;
        for i in 0..250 {
            let n = 3 + i % 3;
            let mut turns: Vec<f64> = (0..n)
                .map(|_| dice.roll() * std::f64::consts::TAU)
                .collect();
            turns.sort_by(f64::total_cmp);
            let points: Vec<Vec2> = turns
                .iter()
                .map(|&a| Vec2::from_angle(a as f32) * (3.0 + dice.roll() as f32 * 5.0))
                .collect();
            let apart = (0..n).all(|k| points[k].distance(points[(k + 1) % n]) > 1.0);
            if geometry::signed_area(&points) < 6.0 || !apart {
                continue;
            }
            let mut p = profile(SHAPES[i % SHAPES.len()], 0.3);
            p.pitch = 15.0 + dice.roll() as f32 * 50.0;
            p.trim.fascia = false;
            let centre = super::super::dome::centroid(&points).map_or(Vec2::ZERO, |(c, _)| c);
            let mut form = Form::new(Covering::Smooth);
            for k in 0..n {
                let end = [End::Hip, End::Gable, End::Clipped][(dice.roll() * 3.0) as usize % 3];
                form.set_end((points[k] + points[(k + 1) % n]) * 0.5 - centre, end);
            }
            let order = order(&p, &form, &points, &none);
            let Ok(built) = order.build() else {
                continue;
            };
            let (deck, _) = order.frame(p.overhang, centre).unwrap();
            let slope = p.pitch.to_radians().tan().min(1.0);
            let top = 3.0 - SEAT + 0.15 * (1.0 + slope * slope).sqrt();
            for (_, _, wall) in &built.gables {
                walls += 1;
                for t in wall.indices.as_chunks::<3>().0 {
                    let [a, b, c] = t.map(|i| Vec3::from(wall.positions[i as usize]));
                    for v in [a, b, c, (a + b) * 0.5, (b + c) * 0.5, (a + b + c) / 3.0] {
                        let face = &deck.faces[deck.over(v.xz())];
                        let over = v.y - top - deck.height(face, v.xz());
                        assert!(over < 0.02, "plan {i}: {over} at {v:?} of {points:?}");
                    }
                }
            }
        }
        assert!(walls > 100, "{walls}");
    }
}
