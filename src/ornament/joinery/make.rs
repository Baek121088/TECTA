//! Tools to make fine work: mouldings drawn as real sections, with every
//! arris eased so that it catches the light, and with the grain of the
//! material running along each member.
//!
//! X runs along the wall, Y up, Z out of it.

use bevy::prelude::*;
use std::f32::consts::{PI, TAU};

use crate::solid::triangles;
use crate::walls::geometry::MeshData;

/// What a piece is made of; each is a mesh and a material of its own.
#[derive(Component, Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Stuff {
    Wood,
    Glass,
    Stone,
    Metal,
    Cloth,
}

impl Stuff {
    pub const ALL: [Self; 5] = [
        Self::Wood,
        Self::Glass,
        Self::Stone,
        Self::Metal,
        Self::Cloth,
    ];

    /// The name of its mesh, in the editor and in exported files.
    pub fn label(self) -> &'static str {
        match self {
            Self::Wood => "Wood",
            Self::Glass => "Glass",
            Self::Stone => "Stone",
            Self::Metal => "Metal",
            Self::Cloth => "Cloth",
        }
    }
}

pub(super) fn v(x: f32, y: f32) -> Vec2 {
    Vec2::new(x, y)
}

/// A corner turning less than this is part of a curve.
const CURVE_COS: f32 = 0.82;

/// A closed cross-section with the direction each point faces.
#[derive(Clone)]
pub(super) struct Profile {
    /// Position, direction and distance along the outline.
    rows: Vec<(Vec2, Vec2, f32)>,
    round: f32,
    /// The corners eased into two rows: the first of them, the corner, the
    /// outline's directions there and how much was cut off.
    corners: Vec<(usize, Vec2, [Vec2; 2], f32)>,
}

impl Profile {
    /// Shallow turns are shaded as curves; corners are eased by `ease`.
    pub fn new(points: &[Vec2], ease: f32) -> Self {
        let mut p: Vec<Vec2> = Vec::with_capacity(points.len());
        for &q in points {
            if p.last().is_none_or(|l| l.distance(q) > 1e-5) {
                p.push(q);
            }
        }
        while p.len() > 1 && p[0].distance(p[p.len() - 1]) < 1e-5 {
            p.pop();
        }
        let n = p.len();
        let area: f32 = (0..n).map(|i| p[i].perp_dot(p[(i + 1) % n])).sum();
        if area < 0.0 {
            p.reverse();
        }
        let mut rows = Vec::new();
        let mut corners = Vec::new();
        for i in 0..n {
            let (a, b, c) = (p[(i + n - 1) % n], p[i], p[(i + 1) % n]);
            let (d0, d1) = (b - a, c - b);
            let (l0, l1) = (d0.length(), d1.length());
            let (d0, d1) = (d0 / l0, d1 / l1);
            let (n0, n1) = (v(d0.y, -d0.x), v(d1.y, -d1.x));
            if n0.dot(n1) > CURVE_COS {
                // A long flat keeps its direction up to where a curve begins.
                let weigh = |l: f32, other: f32| if l > other * 2.5 { 1.0 } else { l };
                let (w0, w1) = match (l0 > l1 * 2.5, l1 > l0 * 2.5) {
                    (true, _) => (1.0, 0.0),
                    (_, true) => (0.0, 1.0),
                    _ => (weigh(l0, l1), weigh(l1, l0)),
                };
                rows.push((b, (n0 * w0 + n1 * w1).normalize()));
            } else {
                let r = ease.min(l0 * 0.32).min(l1 * 0.32);
                corners.push((rows.len(), b, [d0, d1], r));
                rows.push((b - d0 * r, n0));
                rows.push((b + d1 * r, n1));
            }
        }
        let mut s = 0.0;
        let mut out: Vec<(Vec2, Vec2, f32)> = Vec::with_capacity(rows.len());
        for (at, dir) in rows {
            s += out.last().map_or(0.0, |l| l.0.distance(at));
            out.push((at, dir, s));
        }
        let round = s + out[out.len() - 1].0.distance(out[0].0);
        Self {
            rows: out,
            round,
            corners,
        }
    }

    pub fn rect(x: [f32; 2], y: [f32; 2], ease: f32) -> Self {
        Self::new(
            &[v(x[0], y[0]), v(x[1], y[0]), v(x[1], y[1]), v(x[0], y[1])],
            ease,
        )
    }

    pub fn disc(radius: f32, sides: usize) -> Self {
        let points: Vec<Vec2> = (0..sides)
            .map(|i| Vec2::from_angle(TAU * i as f32 / sides as f32) * radius)
            .collect();
        Self::new(&points, 0.0)
    }

    /// The same shape, `by` smaller all round.
    pub fn shrunk(&self, by: f32) -> Self {
        let mut out = self.clone();
        for r in &mut out.rows {
            r.0 -= r.1 * by;
        }
        // Eased corners shrink to sharp ones and never past that.
        for (i, at, [d0, d1], r) in &mut out.corners {
            let (n0, n1) = (self.rows[*i].1, self.rows[*i + 1].1);
            *at -= (n0 + n1) * (by / (1.0 + n0.dot(n1)).max(0.2));
            if d0.perp_dot(*d1) > 0.0 {
                *r = (*r - by).max(0.0);
            }
            out.rows[*i].0 = *at - *d0 * *r;
            out.rows[*i + 1].0 = *at + *d1 * *r;
        }
        out
    }
}

/// A quarter of an ellipse from `a` to `b`, leaving `a` along Y when `up`,
/// along X otherwise.
pub(super) fn quarter(a: Vec2, b: Vec2, up: bool, n: usize) -> Vec<Vec2> {
    (0..=n)
        .map(|i| {
            let (s, c) = (PI * 0.5 * i as f32 / n as f32).sin_cos();
            let t = if up { v(1.0 - c, s) } else { v(s, 1.0 - c) };
            a + (b - a) * t
        })
        .collect()
}

/// An S from `a` to `b`, level (along X) at both ends or, with `up`, upright.
pub(super) fn cyma(a: Vec2, b: Vec2, up: bool, n: usize) -> Vec<Vec2> {
    let m = (a + b) * 0.5;
    let mut out = quarter(a, m, up, n);
    let mut back = quarter(b, m, up, n);
    back.reverse();
    out.extend(back.into_iter().skip(1));
    out
}

/// How a run ends.
#[derive(Clone, Copy)]
pub(super) enum End {
    /// Butts against something: a plain cut.
    Cut,
    /// A stone's own end, its arris eased by this much.
    Eased(f32),
    /// Meets the next run in a corner: each point goes on by this much of
    /// its first section coordinate.
    Mitre(f32),
}

/// One cross-section in space: its points, directions and how far along.
struct Ring {
    at: Vec<Vec3>,
    face: Vec<Vec3>,
    along: Vec<f32>,
}

/// Meshes in the making, one for each [`Stuff`].
#[derive(Default)]
pub(super) struct Maker {
    pub meshes: [MeshData; Stuff::ALL.len()],
    /// Applied to all that is added.
    pub place: Transform,
    /// Counts pieces, so that each shows another part of its texture.
    piece: u32,
}

/// A repeatable number from 0 to 1.
pub(super) fn chance(seed: u32, i: u32) -> f32 {
    let mut h = seed.wrapping_mul(0x9e37_79b9) ^ i.wrapping_mul(0x85eb_ca6b);
    h = (h ^ (h >> 15)).wrapping_mul(0xc2b2_ae35);
    h ^= h >> 13;
    (h & 0xffff) as f32 / 65535.0
}

impl Maker {
    fn mesh(&mut self, stuff: Stuff) -> &mut MeshData {
        &mut self.meshes[stuff as usize]
    }

    /// Adds a grid of points (rows of equal length) as a surface.
    /// `flip` says it is wound the other way.
    pub fn grid(&mut self, stuff: Stuff, rows: &[Vec<(Vec3, Vec3, Vec2)>], both: bool) {
        let place = self.place;
        let mirrored = place.scale.x * place.scale.y * place.scale.z < 0.0;
        let mesh = self.mesh(stuff);
        let base = mesh.positions.len() as u32;
        let wide = rows[0].len() as u32;
        for row in rows {
            for (p, n, uv) in row {
                mesh.positions.push(place.transform_point(*p).to_array());
                let n = place.rotation * (*n * place.scale.signum());
                mesh.normals.push(n.normalize_or(Vec3::Y).to_array());
                mesh.uvs.push(uv.to_array());
            }
        }
        // Which way round they lie, by how they are shaded.
        let mut turned = 0.0;
        for i in 0..rows.len() - 1 {
            for j in 0..wide as usize - 1 {
                let (a, b, c) = (rows[i][j], rows[i][j + 1], rows[i + 1][j]);
                let cross = (b.0 - a.0).cross(c.0 - a.0);
                turned += cross.dot(a.1 + b.1 + c.1);
            }
        }
        let flip = (turned < 0.0) != mirrored;
        for i in 0..rows.len() as u32 - 1 {
            for j in 0..wide - 1 {
                let a = base + i * wide + j;
                let quad = [a, a + 1, a + 1 + wide, a + wide];
                let p = quad.map(|k| Vec3::from(mesh.positions[k as usize]));
                for t in [[0usize, 1, 2], [0, 2, 3]] {
                    let area = (p[t[1]] - p[t[0]]).cross(p[t[2]] - p[t[0]]);
                    if area.length_squared() < 1e-18 {
                        continue;
                    }
                    let t = if flip { [t[0], t[2], t[1]] } else { t };
                    mesh.indices.extend(t.map(|k| quad[k]));
                }
            }
        }
        if both {
            let back: Vec<Vec<_>> = rows
                .iter()
                .map(|r| {
                    r.iter()
                        .map(|(p, n, uv)| (*p - *n * 0.0003, -*n, *uv))
                        .collect()
                })
                .collect();
            self.grid(stuff, &back, false);
        }
    }

    /// A flat polygon facing `n`.
    fn cap(&mut self, stuff: Stuff, ring: &[Vec3], n: Vec3, shift: Vec2) {
        let mut p: Vec<Vec3> = Vec::with_capacity(ring.len());
        for &q in ring {
            if p.last().is_none_or(|l| l.distance(q) > 1e-6) {
                p.push(q);
            }
        }
        if p.len() > 1 && p[0].distance(p[p.len() - 1]) < 1e-6 {
            p.pop();
        }
        let (own, tris) = triangles(&p);
        let place = self.place;
        let mirrored = place.scale.x * place.scale.y * place.scale.z < 0.0;
        let flip = (own.dot(n) < 0.0) != mirrored;
        let facing = (place.rotation * (n * place.scale.signum())).to_array();
        let u = if n.x.abs() > 0.7 { Vec3::Z } else { Vec3::X };
        let w = if n.y.abs() > 0.7 {
            Vec3::Z
        } else {
            Vec3::NEG_Y
        };
        let mesh = self.mesh(stuff);
        let base = mesh.positions.len() as u32;
        for q in &p {
            mesh.positions.push(place.transform_point(*q).to_array());
            mesh.normals.push(facing);
            mesh.uvs
                .push((Vec2::new(q.dot(u), q.dot(w)) + shift).to_array());
        }
        for t in tris {
            let t = t.map(|i| base + i as u32);
            mesh.indices
                .extend(if flip { [t[0], t[2], t[1]] } else { t });
        }
    }

    /// Where the next piece begins on its texture.
    fn shift(&mut self) -> Vec2 {
        self.piece += 1;
        v(chance(self.piece, 1), chance(self.piece, 2)) * 2.0
    }

    fn skin(&mut self, stuff: Stuff, profile: &Profile, rings: &[Ring], level: bool, shift: Vec2) {
        let rows: Vec<Vec<(Vec3, Vec3, Vec2)>> = rings
            .iter()
            .map(|r| {
                let mut row: Vec<_> = (0..profile.rows.len())
                    .map(|j| {
                        let (s, l) = (profile.rows[j].2, r.along[j]);
                        // Grain runs along V; beds of stone lie level.
                        let uv = if level { v(l, -s) } else { v(s, -l) };
                        (r.at[j], r.face[j], uv + shift)
                    })
                    .collect();
                let first = row[0];
                let turn = if level {
                    v(0.0, -profile.round)
                } else {
                    v(profile.round, 0.0)
                };
                row.push((first.0, first.1, first.2 + turn));
                row
            })
            .collect();
        self.grid(stuff, &rows, false);
    }

    /// A straight member from `from` to `to`: its section's X lies along `a`
    /// and Y along `b`.
    pub fn run(
        &mut self,
        stuff: Stuff,
        profile: &Profile,
        [from, to]: [Vec3; 2],
        [a, b]: [Vec3; 2],
        ends: [End; 2],
    ) {
        let long = from.distance(to);
        if long < 1e-5 {
            return;
        }
        let dir = (to - from) / long;
        let shift = self.shift();
        let level = stuff == Stuff::Stone && dir.y.abs() < 0.7;
        let point = |p: Vec2| a * p.x + b * p.y;
        let mut rings = Vec::new();
        for (end, at, out) in [(ends[0], from, -dir), (ends[1], to, dir)] {
            let ring = |back: f32, profile: &Profile, face: Option<Vec3>| {
                let mut r = Ring {
                    at: vec![],
                    face: vec![],
                    along: vec![],
                };
                for (p, n, _) in &profile.rows {
                    let p = *p;
                    let on = match end {
                        End::Mitre(k) => k * p.x,
                        _ => -back,
                    };
                    let q = at + point(p) + out * on;
                    r.along.push((q - from).dot(dir));
                    r.at.push(q);
                    r.face.push(face.unwrap_or_else(|| point(*n)));
                }
                r
            };
            let mut own = match end {
                End::Eased(r) => {
                    let r = r.min(long * 0.3);
                    vec![
                        ring(r, profile, None),
                        ring(0.0, &profile.shrunk(r), Some(out)),
                    ]
                }
                _ => vec![ring(0.0, profile, None)],
            };
            if !matches!(end, End::Mitre(_)) {
                let last = own.last().unwrap().at.clone();
                self.cap(stuff, &last, out, shift);
            }
            if rings.is_empty() {
                own.reverse();
            }
            rings.extend(own);
        }
        self.skin(stuff, profile, &rings, level, shift);
    }

    /// Runs along a path of corners, mitred; the section's X lies to the
    /// path's outer side (`out` gives it for each stretch), Y along `b`.
    pub fn follow(
        &mut self,
        stuff: Stuff,
        profile: &Profile,
        path: &[Vec3],
        out: &[Vec3],
        b: Vec3,
        ends: [End; 2],
    ) {
        for (i, a) in out.iter().enumerate() {
            let closed = path.len() == out.len();
            let (from, to) = (path[i], path[(i + 1) % path.len()]);
            let dir = (to - from).normalize_or_zero();
            // How far the section's X carries past a corner.
            let k = |next: Vec3, dir: Vec3| {
                let c = a.dot(next).clamp(-0.999, 1.0);
                let turn = ((1.0 - c) / (1.0 + c)).sqrt();
                End::Mitre(if next.dot(dir) > 0.0 { turn } else { -turn })
            };
            let n = out.len();
            let start = if i == 0 && !closed {
                ends[0]
            } else {
                k(out[(i + n - 1) % n], -dir)
            };
            let end = if i + 1 == n && !closed {
                ends[1]
            } else {
                k(out[(i + 1) % n], dir)
            };
            self.run(stuff, profile, [from, to], [*a, b], [start, end]);
        }
    }

    /// Four mitred runs round a rectangle, the section's X pointing inwards
    /// and its Y out of the wall.
    pub fn frame(&mut self, stuff: Stuff, profile: &Profile, x: [f32; 2], y: [f32; 2]) {
        let p = |x, y| Vec3::new(x, y, 0.0);
        let path = [p(x[0], y[0]), p(x[0], y[1]), p(x[1], y[1]), p(x[1], y[0])];
        self.follow(
            stuff,
            profile,
            &path,
            &[Vec3::X, Vec3::NEG_Y, Vec3::NEG_X, Vec3::Y],
            Vec3::Z,
            [End::Cut; 2],
        );
    }

    /// A block with eased edges; its grain runs along its longest side.
    pub fn block(&mut self, stuff: Stuff, min: Vec3, max: Vec3, ease: f32) {
        let size = max - min;
        if size.min_element() < 1e-4 {
            return;
        }
        let mid = (min + max) * 0.5;
        let (dir, a, b) = if size.x >= size.y && size.x >= size.z {
            (Vec3::X, Vec3::Z, Vec3::Y)
        } else if size.y >= size.z {
            (Vec3::Y, Vec3::X, Vec3::Z)
        } else {
            (Vec3::Z, Vec3::X, Vec3::Y)
        };
        let half = |d: Vec3| size.dot(d) * 0.5;
        let profile = Profile::rect([-half(a), half(a)], [-half(b), half(b)], ease);
        self.run(
            stuff,
            &profile,
            [mid - dir * half(dir), mid + dir * half(dir)],
            [a, b],
            [End::Eased(ease); 2],
        );
    }

    /// A member along a curve in the plane of `right` and `up` through `at`:
    /// the section's X lies across the curve, Y out of the plane.
    pub fn bend(
        &mut self,
        stuff: Stuff,
        profile: &Profile,
        path: &[Vec2],
        at: Vec3,
        [right, up]: [Vec3; 2],
        size: impl Fn(f32) -> f32,
    ) {
        let n = path.len();
        let normal = right.cross(up);
        let shift = self.shift();
        let mut along = 0.0;
        let mut rings = Vec::with_capacity(n);
        for i in 0..n {
            let d = (path[(i + 1).min(n - 1)] - path[i.saturating_sub(1)]).normalize_or(Vec2::Y);
            if i > 0 {
                along += path[i].distance(path[i - 1]);
            }
            let across = right * -d.y + up * d.x;
            let k = size(i as f32 / (n - 1) as f32);
            let centre = at + right * path[i].x + up * path[i].y;
            rings.push(Ring {
                at: profile
                    .rows
                    .iter()
                    .map(|(p, ..)| centre + across * (p.x * k) + normal * (p.y * k))
                    .collect(),
                face: profile
                    .rows
                    .iter()
                    .map(|(_, f, _)| across * f.x + normal * f.y)
                    .collect(),
                along: vec![along; profile.rows.len()],
            });
        }
        let ends = [(0, 1), (n - 1, n - 2)].map(|(e, next)| {
            let d = (path[e] - path[next]).normalize_or_zero();
            (e, right * d.x + up * d.y)
        });
        for (e, out) in ends {
            let ring = rings[e].at.clone();
            self.cap(stuff, &ring, out, shift);
        }
        self.skin(stuff, profile, &rings, false, shift);
    }

    /// Turned on a lathe about `axis` through `at`: `line` holds (radius,
    /// height) from the foot to the top. Open ends are closed flat.
    pub fn turned(&mut self, stuff: Stuff, at: Vec3, axis: Vec3, line: &[Vec2], sides: usize) {
        let mut line = line.to_vec();
        if line[0].x > 1e-4 {
            line.insert(0, v(0.0, line[0].y));
        }
        let top = line[line.len() - 1];
        if top.x > 1e-4 {
            line.push(v(0.0, top.y));
        }
        let right = axis.any_orthonormal_vector();
        let up = axis.cross(right);
        let shift = self.shift();
        let n = line.len();
        let mut rows = Vec::new();
        let mut row = |p: Vec2, face: Vec2, s: f32| {
            let r: Vec<(Vec3, Vec3, Vec2)> = (0..=sides)
                .map(|j| {
                    let (sin, cos) = (TAU * (j % sides) as f32 / sides as f32).sin_cos();
                    let d = right * cos + up * sin;
                    let round = TAU * p.x.max(0.004) * j as f32 / sides as f32;
                    (
                        at + axis * p.y + d * p.x,
                        axis * face.y + d * face.x,
                        v(round, -s) + shift,
                    )
                })
                .collect();
            rows.push(r);
        };
        let mut s = 0.0;
        for i in 0..n {
            let face = |a: Vec2, b: Vec2| {
                let d = (b - a).normalize_or_zero();
                v(d.y, -d.x)
            };
            let before = (i > 0).then(|| face(line[i - 1], line[i]));
            let after = (i + 1 < n).then(|| face(line[i], line[i + 1]));
            if i > 0 {
                s += line[i].distance(line[i - 1]);
            }
            match (before, after) {
                (Some(a), Some(b)) if a.dot(b) > CURVE_COS => {
                    row(line[i], (a + b).normalize(), s);
                }
                (a, b) => {
                    for f in [a, b].into_iter().flatten() {
                        row(line[i], f, s);
                    }
                }
            }
        }
        self.grid(stuff, &rows, false);
    }

    pub fn ball(&mut self, stuff: Stuff, at: Vec3, radius: f32) {
        let line: Vec<Vec2> = (0..=8)
            .map(|i| {
                let (s, c) = (PI * i as f32 / 8.0).sin_cos();
                v(if i % 8 == 0 { 0.0 } else { s }, -c) * radius
            })
            .collect();
        self.turned(stuff, at, Vec3::Y, &line, 14);
    }
}
