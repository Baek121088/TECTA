//! What the dressings of a street front are put together from. A part is
//! built against a flat wall: X along it, Y up, Z out from its face, and can
//! then be bent round a curved one.

use bevy::prelude::*;
use std::collections::HashMap;
use std::f32::consts::{PI, TAU};

use super::Piece;
use super::shape::{band, slab};
use crate::solid::{Solid, newell, triangles};
use crate::walls::railing::{mitres, sweep};

/// How far dressings reach into the wall they stand on.
pub(super) const SINK: f32 = 0.02;

/// Pieces as they are gathered.
#[derive(Default)]
pub(super) struct Kit {
    pieces: Vec<Piece>,
    /// Colour of the pieces that take the second material, while those are
    /// being added.
    second: Option<[f32; 4]>,
    /// Pieces so far with a face buried in the wall.
    buried: u32,
}

pub(super) fn v(x: f32, y: f32) -> Vec2 {
    Vec2::new(x, y)
}

impl Kit {
    pub fn add(&mut self, mut solid: Solid) {
        // Each piece reaching into the wall ends at a depth of its own, so
        // that no two of the hidden backs lie in one plane.
        let back = |p: &Vec3| (p.z + SINK).abs() < 1e-6;
        if solid.0.iter().any(back) {
            self.buried += 1;
            // The long pieces come first and keep a depth to themselves.
            let n = self.buried;
            let level = if n < 40 { n } else { 40 + n % 40 };
            let deeper = level as f32 * 0.00025;
            solid
                .0
                .iter_mut()
                .filter(|p| back(p))
                .for_each(|p| p.z -= deeper);
        }
        self.pieces.push(Piece {
            solid,
            second: self.second,
        });
    }

    /// Adds what `build` adds as pieces of the second material, showing this
    /// colour over it.
    pub fn tinted(&mut self, colour: [f32; 4], build: impl FnOnce(&mut Self)) {
        let before = self.second.replace(colour);
        build(self);
        self.second = before;
    }

    /// The pieces, bent round a wall of this radius where it is not 0.
    pub fn done(self, radius: f32) -> Vec<Piece> {
        let mut pieces = self.pieces;
        if radius > 0.0 {
            // A part never wraps more than three quarters of the way round.
            let reach = pieces
                .iter()
                .flat_map(|p| &p.solid.0)
                .fold(0.0f32, |m, p| m.max(p.x.abs()));
            let radius = radius.max(reach / (0.75 * PI)).max(0.3);
            for p in &mut pieces {
                p.solid = bend(&p.solid, radius);
            }
        }
        // The second material last: see `Ornament::second_from`.
        pieces.sort_by_key(|p| p.second.is_some());
        pieces
    }

    pub fn block(&mut self, x: [f32; 2], y: [f32; 2], z: [f32; 2]) {
        let outline = [v(x[0], y[0]), v(x[1], y[0]), v(x[1], y[1]), v(x[0], y[1])];
        self.plate(&outline, z[0], z[1]);
    }

    /// An outline in (x, y) between two depths.
    pub fn plate(&mut self, outline: &[Vec2], z0: f32, z1: f32) {
        self.add(slab(outline, z0, z1, |p, z| Vec3::new(p.x, p.y, z)));
    }

    /// An outline in (z, y) between two points along the wall.
    pub fn side(&mut self, outline: &[Vec2], x0: f32, x1: f32) {
        self.add(slab(outline, x0, x1, |p, x| Vec3::new(x, p.y, p.x)));
    }

    /// A moulding along the wall, its `profile` in (z, y) carried at the
    /// height `rise` gives for each of the stations `xs`.
    pub fn over(&mut self, profile: &[Vec2], xs: &[f32], rise: impl Fn(f32) -> f32) {
        let rings: Vec<Vec<Vec3>> = xs
            .iter()
            .map(|&x| {
                let up = rise(x);
                profile
                    .iter()
                    .map(|p| Vec3::new(x, p.y + up, p.x))
                    .collect()
            })
            .collect();
        self.add(sweep(&rings, false));
    }

    /// A moulding at height `y` along the front and both sides of a
    /// rectangle against the wall, `half` wide each way and `depth` deep:
    /// `profile` in (out from the rectangle's edge, up). With no depth it
    /// returns to the wall round both ends of a straight run.
    pub fn returned(&mut self, profile: &[Vec2], half: f32, depth: f32, y: f32) {
        let ring = |side: f32, back: bool| -> Vec<Vec3> {
            profile
                .iter()
                .map(|p| {
                    let out = if depth > 0.0 { p.x } else { p.x.max(0.0) };
                    let front = if depth > 0.0 { depth + p.x } else { out };
                    let z = if back { -SINK } else { front };
                    Vec3::new(side * (half + out), p.y + y, z)
                })
                .collect()
        };
        self.add(sweep(
            &[
                ring(-1.0, true),
                ring(-1.0, false),
                ring(1.0, false),
                ring(1.0, true),
            ],
            false,
        ));
    }

    /// Turned about an upright axis through (x, z): `profile` in (radius, y).
    pub fn lathe(&mut self, x: f32, z: f32, profile: &[Vec2], sides: usize) {
        let rings: Vec<Vec<Vec3>> = profile
            .iter()
            .map(|p| {
                (0..sides)
                    .map(|i| {
                        let d = Vec2::from_angle(TAU * (i as f32 + 0.5) / sides as f32) * p.x;
                        Vec3::new(x + d.x, p.y, z + d.y)
                    })
                    .collect()
            })
            .collect();
        self.add(sweep(&rings, false));
    }

    /// A cross-section in (radius, y) turned right round the upright axis.
    pub fn ring(&mut self, section: &[Vec2], sides: usize) {
        let rings: Vec<Vec<Vec3>> = (0..sides)
            .map(|i| {
                let d = Vec2::from_angle(TAU * (i as f32 + 0.5) / sides as f32);
                section
                    .iter()
                    .map(|p| Vec3::new(d.x * p.x, p.y, d.y * p.x))
                    .collect()
            })
            .collect();
        self.add(sweep(&rings, true));
    }

    /// How many pieces there are, to [`Self::shift`] later ones.
    pub fn len(&self) -> usize {
        self.pieces.len()
    }

    /// Moves every piece from number `from` on.
    pub fn shift(&mut self, from: usize, by: Vec3) {
        for piece in &mut self.pieces[from..] {
            piece.solid.0.iter_mut().for_each(|p| *p += by);
        }
    }

    /// A rounded lump: carved fruit and flowers.
    pub fn lump(&mut self, centre: Vec3, half: Vec3) {
        const SIDES: usize = 8;
        let rings: Vec<Vec<Vec3>> = [-0.94f32, -0.6, 0.0, 0.6, 0.94]
            .iter()
            .map(|&t| {
                let r = (1.0 - t * t).sqrt();
                (0..SIDES)
                    .map(|i| {
                        let d = Vec2::from_angle(TAU * (i as f32 + 0.5) / SIDES as f32) * r;
                        centre + half * Vec3::new(d.x, t, d.y)
                    })
                    .collect()
            })
            .collect();
        self.add(sweep(&rings, false));
    }

    /// A flat bar of width `wide` and thickness `thick` along a path in a
    /// plane that `place` puts in space (path point, distance in front).
    pub fn bar(&mut self, path: &[Vec2], wide: f32, thick: f32, place: impl Fn(Vec2, f32) -> Vec3) {
        let across = mitres(path, false);
        let (w, t) = (wide * 0.5, thick * 0.5);
        let rings: Vec<Vec<Vec3>> = path
            .iter()
            .zip(&across)
            .map(|(&p, &m)| {
                [(-w, -t), (w, -t), (w, t), (-w, t)]
                    .map(|(a, b)| place(p + m * a, b))
                    .to_vec()
            })
            .collect();
        self.add(sweep(&rings, false));
    }

    /// A moulding round an opening: `section` in (out from the opening, out
    /// from the wall), along the lines `curve` gives for each offset.
    pub fn round(&mut self, section: &[Vec2], curve: impl Fn(f32) -> Vec<Vec2>, closed: bool) {
        self.add(band(section, curve, closed, |p, z| Vec3::new(p.x, p.y, z)));
    }

    /// A scrolled bracket: `wide` across at `x`, from `top` down `tall`,
    /// standing out `out`.
    pub fn console(&mut self, x: f32, wide: f32, top: f32, tall: f32, out: f32) {
        const N: usize = 14;
        let cap = tall * 0.12;
        let mut side = vec![
            v(-SINK, top - tall),
            v(-SINK, top),
            v(out, top),
            v(out, top - cap),
        ];
        // An S from a full scroll at the top to a small one at the foot.
        side.extend((0..=N).map(|i| {
            let t = i as f32 / N as f32;
            let fall = t * t * (3.0 - 2.0 * t);
            let z = out * (0.92 - 0.72 * fall + 0.1 * (TAU * t).sin());
            v(z, top - cap - (tall - cap) * t)
        }));
        let w = wide * 0.5;
        self.side(&side, x - w, x + w);
        // The eyes of the scrolls, showing on both sides.
        for (z, y, r) in [
            (out * 0.66, top - cap - tall * 0.17, out * 0.2),
            (out * 0.16, top - tall * 0.9, out * 0.1),
        ] {
            let r = r.min(tall * 0.14);
            self.side(&disc(v(z, y), r, 12), x - w * 1.14, x + w * 1.14);
        }
    }
}

/// A circle's corners.
pub(super) fn disc(c: Vec2, r: f32, n: usize) -> Vec<Vec2> {
    (0..n)
        .map(|i| c + Vec2::from_angle(TAU * i as f32 / n as f32) * r)
        .collect()
}

/// A spiral about `c` from angle `from` to `to`, its radius going from
/// `start` to `end`.
pub(super) fn spiral(c: Vec2, radius: [f32; 2], angle: [f32; 2], n: usize) -> Vec<Vec2> {
    (0..=n)
        .map(|i| {
            let t = i as f32 / n as f32;
            let r = radius[0] + (radius[1] - radius[0]) * t;
            c + Vec2::from_angle(angle[0] + (angle[1] - angle[0]) * t) * r
        })
        .collect()
}

/// `n` equal steps from `a` to `b`.
pub(super) fn steps(a: f32, b: f32, n: usize) -> Vec<f32> {
    (0..=n).map(|i| a + (b - a) * i as f32 / n as f32).collect()
}

/// Scales a profile drawn in a unit square: x how far it stands out, y up.
/// Points on the wall go into it.
fn scaled<const N: usize>(unit: [(f32, f32); N], tall: f32, out: f32) -> Vec<Vec2> {
    unit.iter()
        .map(|&(z, y)| v(if z <= 0.0 { -SINK } else { z * out }, y * tall))
        .collect()
}

/// A full cornice: bed moulding, corona and cyma under a sloped top.
pub(super) fn cornice(tall: f32, out: f32) -> Vec<Vec2> {
    scaled(
        [
            (0.0, 0.0),
            (0.12, 0.0),
            (0.12, 0.08),
            (0.2, 0.11),
            (0.27, 0.18),
            (0.31, 0.27),
            (0.32, 0.34),
            (0.76, 0.36),
            (0.76, 0.6),
            (0.81, 0.62),
            (0.83, 0.7),
            (0.89, 0.79),
            (0.97, 0.85),
            (1.0, 0.86),
            (1.0, 0.94),
            (0.0, 1.0),
        ],
        tall,
        out,
    )
}

/// A plain band with a rounded underside.
pub(super) fn course(tall: f32, out: f32) -> Vec<Vec2> {
    scaled(
        [
            (0.0, 0.0),
            (0.45, 0.0),
            (0.45, 0.16),
            (0.62, 0.24),
            (0.82, 0.38),
            (0.94, 0.52),
            (1.0, 0.54),
            (1.0, 0.86),
            (0.0, 1.0),
        ],
        tall,
        out,
    )
}

/// The moulding round an opening, in (from its edge, out from the wall).
pub(super) fn casing(wide: f32, out: f32) -> Vec<Vec2> {
    [
        (0.0, -1.0),
        (0.0, 0.45),
        (0.34, 0.5),
        (0.38, 0.68),
        (0.72, 0.72),
        (0.78, 1.0),
        (1.0, 1.0),
        (1.0, -1.0),
    ]
    .iter()
    .map(|&(a, z)| v(a * wide, if z < 0.0 { -SINK } else { z * out }))
    .collect()
}

/// The outline of an opening `out` outside itself, from the foot of its left
/// jamb over the head to the foot of the right one. `rise` is the height of
/// its arched head; 0 for a flat one.
pub(super) fn opening(wide: f32, tall: f32, rise: f32, out: f32, n: usize) -> Vec<Vec2> {
    let h = wide * 0.5;
    if rise < 1e-3 {
        return vec![
            v(-h - out, 0.0),
            v(-h - out, tall + out),
            v(h + out, tall + out),
            v(h + out, 0.0),
        ];
    }
    let spring = tall - rise;
    let mut line = vec![v(-h - out, 0.0)];
    line.extend(
        super::shape::arch(h, rise, out, n)
            .into_iter()
            .map(|p| v(p.x, p.y + spring)),
    );
    line.push(v(h + out, 0.0));
    line
}

/// How far the arch of half span `a` and rise `f` stands over its springing
/// at `x`: a segment of a circle, for hoods.
pub(super) fn segment(a: f32, f: f32, x: f32) -> f32 {
    let f = f.max(1e-4);
    let r = (a * a + f * f) / (2.0 * f);
    (r * r - x * x).max(0.0).sqrt() - (r - f)
}

/// Bends a solid built against a flat wall round one whose face has this
/// radius, its centre behind. It is cut into strips first, so that long
/// faces follow the curve; upright and level faces stay flat.
pub(super) fn bend(solid: &Solid, radius: f32) -> Solid {
    // Strips that stay within 3 mm of the true curve.
    let step = (8.0 * radius * 0.003).sqrt().min(radius * PI / 12.0);
    let mut vertices = solid.0.clone();
    let (lo, hi) = vertices.iter().fold((f32::MAX, f32::MIN), |(lo, hi), p| {
        (lo.min(p.x), hi.max(p.x))
    });
    // A cut this near a corner goes through it: it would leave a sliver.
    const ON: f32 = 1.5e-3;
    // Pieces shorter than a strip, as curls and balusters, are only moved.
    let cuts = if hi - lo < step {
        0..0
    } else {
        (lo / step).floor() as i32..(hi / step).ceil() as i32 + 1
    };
    let mut faces: Vec<Vec<u32>> = Vec::new();
    for f in &solid.1 {
        let p: Vec<Vec3> = f.iter().map(|&i| vertices[i as usize]).collect();
        if convex(&p) {
            faces.push(f.clone());
        } else {
            faces.extend(triangles(&p).1.iter().map(|t| t.map(|i| f[i]).to_vec()));
        }
    }
    for k in cuts {
        let c = k as f32 * step;
        let mut cut: HashMap<(u32, u32), u32> = HashMap::new();
        let mut next = Vec::with_capacity(faces.len());
        for f in faces {
            // Read before any point is added.
            let sides: Vec<_> = f
                .iter()
                .map(|&i| {
                    let d = vertices[i as usize].x - c;
                    if d.abs() < ON {
                        std::cmp::Ordering::Equal
                    } else {
                        d.total_cmp(&0.0)
                    }
                })
                .collect();
            let has = |s| sides.contains(&s);
            if !(has(std::cmp::Ordering::Less) && has(std::cmp::Ordering::Greater)) {
                next.push(f);
                continue;
            }
            let (mut left, mut right) = (Vec::new(), Vec::new());
            for (n, &a) in f.iter().enumerate() {
                let b = f[(n + 1) % f.len()];
                let (sa, sb) = (sides[n], sides[(n + 1) % f.len()]);
                if sa.is_le() {
                    left.push(a);
                }
                if sa.is_ge() {
                    right.push(a);
                }
                if sa.is_ne() && sb.is_ne() && sa != sb {
                    let key = (a.min(b), a.max(b));
                    let i = *cut.entry(key).or_insert_with(|| {
                        let (p, q) = (vertices[key.0 as usize], vertices[key.1 as usize]);
                        let mut m = p.lerp(q, (c - p.x) / (q.x - p.x));
                        m.x = c;
                        vertices.push(m);
                        vertices.len() as u32 - 1
                    });
                    left.push(i);
                    right.push(i);
                }
            }
            next.push(left);
            next.push(right);
        }
        faces = next;
    }
    for p in &mut vertices {
        let k = (p.x / step).floor();
        let t = p.x / step - k;
        let radial = |k: f32| {
            let (sin, cos) = (k * step / radius).sin_cos();
            Vec3::new(sin, 0.0, cos)
        };
        let out = radial(k).lerp(radial(k + 1.0), t) * (radius + p.z);
        *p = Vec3::new(out.x, p.y, out.z - radius);
    }
    let mut flat = Vec::with_capacity(faces.len());
    for f in faces {
        let p: Vec<Vec3> = f.iter().map(|&i| vertices[i as usize]).collect();
        let n = newell(&p).normalize_or_zero();
        if f.len() == 3 || p.iter().all(|q| (*q - p[0]).dot(n).abs() < 5e-6) {
            flat.push(f);
        } else {
            flat.extend(fan(&p).into_iter().map(|t| t.map(|i| f[i]).to_vec()));
        }
    }
    unsliver(&mut vertices, &mut flat);
    (vertices, flat)
}

/// Triangles thinner than this have no surface of their own to speak of: the
/// mesher would drop them and leave the solid open.
const SLIVER: f32 = 2e-4;

/// The longest side of a sliver triangle, from its corner `n` to the next.
fn sliver(p: [Vec3; 3]) -> Option<usize> {
    let side = |i: usize| p[i].distance(p[(i + 1) % 3]);
    let long = (0..3).max_by(|&a, &b| side(a).total_cmp(&side(b)))?;
    let twice = (p[1] - p[0]).cross(p[2] - p[0]).length();
    (twice <= SLIVER * side(long)).then_some(long)
}

/// Takes the slivers out of a closed solid and keeps it closed: the face
/// across a sliver's long side is split at the corner the sliver had there.
/// Every face is convex.
fn unsliver(vertices: &mut Vec<Vec3>, faces: &mut Vec<Vec<u32>>) {
    let corners = |f: &[u32], v: &[Vec3]| [0, 1, 2].map(|i| v[f[i] as usize]);
    // A flat face the mesher cannot take whole is fanned from its middle.
    let mut n = 0;
    while n < faces.len() {
        let f = &faces[n];
        if f.len() > 3 {
            let p: Vec<Vec3> = f.iter().map(|&i| vertices[i as usize]).collect();
            let (_, tris) = triangles(&p);
            if tris.len() + 2 < f.len() || tris.iter().any(|t| sliver(t.map(|i| p[i])).is_some()) {
                let spokes = from_middle(vertices, faces.swap_remove(n));
                faces.extend(spokes);
                continue;
            }
        }
        n += 1;
    }
    // Each split moves a sliver on; a few rounds settle them all.
    for _ in 0..faces.len() {
        let Some((at, long)) = faces.iter().enumerate().find_map(|(at, f)| {
            (f.len() == 3)
                .then(|| sliver(corners(f, vertices)))
                .flatten()
                .map(|long| (at, long))
        }) else {
            return;
        };
        let f = faces[at].clone();
        // Two corners all but on one another become one. Splitting would
        // only hand such a sliver back and forth.
        let side = |i: usize| vertices[f[i] as usize].distance(vertices[f[(i + 1) % 3] as usize]);
        if let Some(short) = (0..3).find(|&i| side(i) < CLOSE) {
            merge(faces, f[(short + 1) % 3], f[short]);
            continue;
        }
        let (from, to, odd) = (f[long], f[(long + 1) % 3], f[(long + 2) % 3]);
        // The neighbour runs along the long side the other way.
        let Some((other, after)) = faces.iter().enumerate().find_map(|(other, g)| {
            (0..g.len())
                .find(|&i| g[i] == to && g[(i + 1) % g.len()] == from)
                .map(|i| (other, i))
        }) else {
            // None does: the surface is closed without this one.
            faces.swap_remove(at);
            continue;
        };
        let mut split = faces[other].clone();
        split.insert(after + 1, odd);
        faces.swap_remove(at.max(other));
        faces.swap_remove(at.min(other));
        if split.len() == 4 {
            // Across the new corner, so that neither half is a sliver.
            split.rotate_left((after + 1) % 4);
            faces.push(vec![split[0], split[1], split[2]]);
            faces.push(vec![split[0], split[2], split[3]]);
        } else {
            let spokes = from_middle(vertices, split);
            faces.extend(spokes);
        }
    }
}

/// Corners of a sliver nearer than this are one.
const CLOSE: f32 = 1e-3;

/// Puts corner `to` wherever `from` was, and drops the faces that are left
/// with fewer than three.
fn merge(faces: &mut Vec<Vec<u32>>, from: u32, to: u32) {
    faces.retain_mut(|f| {
        f.iter_mut().filter(|i| **i == from).for_each(|i| *i = to);
        f.dedup();
        if f.len() > 1 && f.first() == f.last() {
            f.pop();
        }
        f.len() >= 3
    });
}

/// A convex face as triangles round a new corner in its middle.
fn from_middle(vertices: &mut Vec<Vec3>, face: Vec<u32>) -> Vec<Vec<u32>> {
    let sum: Vec3 = face.iter().map(|&i| vertices[i as usize]).sum();
    let middle = vertices.len() as u32;
    vertices.push(sum / face.len() as f32);
    (0..face.len())
        .map(|i| vec![face[i], face[(i + 1) % face.len()], middle])
        .collect()
}

fn convex(p: &[Vec3]) -> bool {
    let n = newell(p);
    let m = p.len();
    m == 3
        || (0..m).all(|i| {
            let (a, b, c) = (p[i], p[(i + 1) % m], p[(i + 2) % m]);
            (b - a).cross(c - b).dot(n) >= -1e-7 * n.length()
        })
}

/// Triangles of a convex loop from the corner that makes the least of them
/// as large as it can be.
fn fan(p: &[Vec3]) -> Vec<[usize; 3]> {
    let m = p.len();
    let from = |s: usize| (1..m - 1).map(move |i| [s, (s + i) % m, (s + i + 1) % m]);
    let least = |s: usize| {
        from(s)
            .map(|t| {
                (p[t[1]] - p[t[0]])
                    .cross(p[t[2]] - p[t[0]])
                    .length_squared()
            })
            .fold(f32::MAX, f32::min)
    };
    let best = (0..m)
        .max_by(|&a, &b| least(a).total_cmp(&least(b)))
        .unwrap_or(0);
    from(best).collect()
}
