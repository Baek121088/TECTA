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
    /// Where along the wall the pieces that keep their shape on a curved one
    /// are fixed to it, by number.
    fixed: HashMap<usize, f32>,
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

    /// Colours what follows, until [`Self::tint_back`] with what this gives.
    pub fn tint(&mut self, colour: [f32; 4]) -> Option<[f32; 4]> {
        self.second.replace(colour)
    }

    pub fn tint_back(&mut self, old: Option<[f32; 4]>) {
        self.second = old;
    }

    /// Turned about an axis out of the wall at `c`: `profile` in (radius,
    /// out from the wall).
    pub fn lathe_out(&mut self, c: Vec2, profile: &[Vec2], sides: usize) {
        let rings: Vec<Vec<Vec3>> = profile
            .iter()
            .map(|p| {
                disc(c, p.x, sides)
                    .into_iter()
                    .map(|q| q.extend(p.y))
                    .collect()
            })
            .collect();
        self.add(sweep(&rings, false));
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
            for (i, p) in pieces.iter_mut().enumerate() {
                let at = self.fixed.get(&i).copied();
                p.solid = match at.filter(|&at| stands(&p.solid, at, radius)) {
                    Some(at) => turn(&p.solid, at, radius),
                    None => bend(&p.solid, radius),
                };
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

    /// A moulding round all four sides of an upright block about the origin,
    /// `half` (x, z) in plan: `section` in (out from its faces, height).
    pub fn belt(&mut self, section: &[Vec2], half: Vec2) {
        let rings: Vec<Vec<Vec3>> = [(-1.0f32, -1.0f32), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)]
            .iter()
            .map(|&(a, b)| {
                section
                    .iter()
                    .map(|p| Vec3::new(a * (half.x + p.x), p.y, b * (half.y + p.x)))
                    .collect()
            })
            .collect();
        self.add(sweep(&rings, true));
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

    /// Carved work from piece number `from` on is one thing about `x`: on a
    /// curved wall it is turned to face out as it is, not bent.
    pub fn whole(&mut self, from: usize, x: f32) {
        self.fixed.extend((from..self.pieces.len()).map(|i| (i, x)));
    }

    /// How many pieces there are, to [`Self::shift`] later ones.
    pub fn len(&self) -> usize {
        self.pieces.len()
    }

    /// Moves every piece from number `from` on.
    pub fn shift(&mut self, from: usize, by: Vec3) {
        for (&i, x) in &mut self.fixed {
            if i >= from {
                *x += by.x;
            }
        }
        for piece in &mut self.pieces[from..] {
            piece.solid.0.iter_mut().for_each(|p| *p += by);
        }
    }

    /// A rounded lump: carved fruit and flowers.
    pub fn lump(&mut self, centre: Vec3, half: Vec3) {
        if half.min_element() < 0.006 {
            return self.bead(centre, half);
        }
        self.egg(
            centre,
            half,
            12,
            &[0.97, 0.8, 0.45, 0.0, -0.45, -0.8, -0.97],
        );
    }

    /// A small lump, for beads and carved bands of many.
    pub fn bead(&mut self, centre: Vec3, half: Vec3) {
        if half.min_element() < FINEST {
            return;
        }
        self.egg(centre, half, 8, &[0.92, 0.5, -0.5, -0.92]);
    }

    fn egg(&mut self, centre: Vec3, half: Vec3, sides: usize, levels: &[f32]) {
        let rings: Vec<Vec<Vec3>> = levels
            .iter()
            .map(|&t| {
                let r = (1.0 - t * t).sqrt();
                (0..sides)
                    .map(|i| {
                        let d = Vec2::from_angle(TAU * (i as f32 + 0.5) / sides as f32) * r;
                        centre + half * Vec3::new(d.x, t, d.y)
                    })
                    .collect()
            })
            .collect();
        self.add(sweep(&rings, false));
        self.whole(self.len() - 1, centre.x);
    }

    /// A carved leaf along `spine`, `wide` at its widest: a raised rib down
    /// the middle, hollows beside it and edges cut into `lobes`. It faces
    /// along the spine crossed with `across`.
    pub fn leaf(&mut self, spine: &[Vec3], across: Vec3, wide: f32, lobes: usize) {
        if wide > 4.0 * FINEST {
            self.add(leaf(spine, across, wide, lobes));
            let middle = spine[spine.len() / 2].x;
            self.whole(self.len() - 1, middle);
        }
    }

    /// An open flower against the wall about `c`: petals round a bud on a
    /// disc, standing out `out`.
    pub fn rosette(&mut self, c: Vec2, r: f32, out: f32, petals: usize) {
        let from = self.len();
        self.plate(&disc(c, r, 24), -SINK, out * 0.3);
        let wide = (TAU * 0.62 * r / petals as f32) * 1.02;
        for k in 0..petals {
            let d = Vec2::from_angle(TAU * k as f32 / petals as f32 + PI * 0.5);
            let spine: Vec<Vec3> = (0..=8)
                .map(|i| {
                    let t = i as f32 / 8.0;
                    let p = c + d * r * (0.12 + 0.86 * t);
                    p.extend(out * (0.34 + 0.42 * (PI * (0.1 + 0.75 * t)).sin()))
                })
                .collect();
            self.leaf(&spine, d.perp().extend(0.0), wide, 1);
        }
        let bud = Vec3::new(r * 0.24, r * 0.24, out * 0.36);
        self.lump(c.extend(out * 0.62), bud);
        self.whole(from, c.x);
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

    /// A round moulding of radius `r` along a path in a plane, as
    /// [`Self::bar`].
    pub fn roll(&mut self, path: &[Vec2], r: f32, sides: usize, place: impl Fn(Vec2, f32) -> Vec3) {
        let across = mitres(path, false);
        let rings: Vec<Vec<Vec3>> = path
            .iter()
            .zip(&across)
            .map(|(&p, &m)| {
                (0..sides)
                    .map(|i| {
                        let d = Vec2::from_angle(TAU * (i as f32 + 0.5) / sides as f32) * r;
                        place(p + m * d.x, d.y)
                    })
                    .collect()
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
    /// standing out `out`. A `fine` one is carved: raised scrolls on both
    /// sides and a leaf down its front.
    pub fn console(&mut self, x: f32, wide: f32, top: f32, tall: f32, out: f32, fine: bool) {
        let from = self.len();
        self.scrolled(x, wide, top, tall, out, fine);
        self.whole(from, x);
    }

    fn scrolled(&mut self, x: f32, wide: f32, top: f32, tall: f32, out: f32, fine: bool) {
        let s = Scroll::new(top, tall, out);
        let w = wide * 0.5;
        // Too small to carve.
        let fine = fine && s.r1 > 0.014 && s.r2 > 0.008 && w > 0.018;
        // A slab on top, then two cheeks with a hollow front between them.
        self.block([x - w * 1.1, x + w * 1.1], [s.under, top], [-SINK, out]);
        let side = s.outline();
        if !fine {
            self.side(&side, x - w, x + w);
            for (c, r) in [(s.high, s.r1), (s.low, s.r2)] {
                self.side(&disc(c, r * 0.55, 12), x - w * 1.12, x + w * 1.12);
            }
            return;
        }
        let cheek = w * 0.58;
        self.side(&side, x - w, x - cheek);
        self.side(&side, x + cheek, x + w);
        let hollow: Vec<Vec2> = side
            .iter()
            .map(|p| v(if p.x > 0.0 { p.x * 0.88 } else { p.x }, p.y))
            .collect();
        self.side(&hollow, x - cheek, x + cheek);
        let band = s.r1 * 0.16;
        let line = s.relief(band * 0.62);
        let proud = (w * 0.2).min(s.r1 * 0.3);
        for m in [-1.0f32, 1.0] {
            self.bar(&line, band, proud, |p, o| {
                Vec3::new(x + m * (w + o), p.y, p.x)
            });
            for (c, r) in [(s.high, s.r1), (s.low, s.r2)] {
                self.lump(
                    Vec3::new(x + m * w, c.y, c.x),
                    Vec3::new(proud * 0.95, r * 0.24, r * 0.24),
                );
            }
        }
        // The leaf lies in the hollow and lifts its tip off it.
        let n = 16;
        let spine: Vec<Vec3> = (0..=n)
            .map(|i| {
                let t = i as f32 / n as f32;
                let p = s.front(0.02 + 0.96 * t);
                let lift = out * (0.03 + 0.17 * t.powi(3));
                Vec3::new(x, p.y, p.x * 0.88 + lift)
            })
            .collect();
        self.leaf(
            &spine,
            Vec3::X,
            (cheek * 1.9).min(tall * 0.45).min(s.r1 * 2.4),
            4,
        );
    }
}

/// The side view of a scrolled bracket, in (z, y): a large scroll at its
/// top, a small one at its foot and an S between them.
struct Scroll {
    top: f32,
    foot: f32,
    under: f32,
    high: Vec2,
    r1: f32,
    low: Vec2,
    r2: f32,
}

/// Where the S leaves the upper scroll and meets the lower one.
const LEAVE: f32 = -0.96;
const MEET: f32 = 0.61;

impl Scroll {
    fn new(top: f32, tall: f32, out: f32) -> Self {
        let under = top - tall * 0.07;
        let rest = tall * 0.93;
        let r1 = (out * 0.4).min(rest * 0.24);
        let r2 = (r1 * 0.62).min(out * 0.3).min(rest * 0.14);
        Self {
            top,
            foot: top - tall,
            under,
            high: v(out * 0.96 - r1, under - r1),
            r1,
            low: v(r2 + out * 0.03, top - tall + r2),
            r2,
        }
    }

    /// The S, `inset` inside the outline.
    fn s(&self, inset: f32, t: f32) -> Vec2 {
        let on = |c: Vec2, r: f32, a: f32| c + Vec2::from_angle(a) * (r - inset);
        let (a, b) = (on(self.high, self.r1, LEAVE), on(self.low, self.r2, MEET));
        let k = (a.distance(b) * 0.38).min((a.y - b.y).abs());
        // Clockwise at either end, and never back into the wall.
        let along = |a: f32| -Vec2::from_angle(a).perp();
        let clear = self.high.x * 0.06;
        let (m, n) = (along(LEAVE), along(MEET));
        let (p, q) = (
            a + m * k.min((a.x - clear).max(0.0) / -m.x),
            b - n * k.min((b.x - clear).max(0.0) / n.x),
        );
        let u = 1.0 - t;
        a * u.powi(3) + p * (3.0 * u * u * t) + q * (3.0 * u * t * t) + b * t.powi(3)
    }

    /// Down the front, from the nose of the upper scroll to the lower one.
    fn front(&self, t: f32) -> Vec2 {
        if t < 0.25 {
            self.high + Vec2::from_angle(LEAVE * (t / 0.25)) * self.r1
        } else {
            self.s(0.0, (t - 0.25) / 0.75)
        }
    }

    fn outline(&self) -> Vec<Vec2> {
        debug_assert!(self.top > self.foot);
        let arc = |c: Vec2, r: f32, from: f32, to: f32, n: usize| {
            (0..=n).map(move |i| {
                let a = from + (to - from) * i as f32 / n as f32;
                c + Vec2::from_angle(a) * r
            })
        };
        let mut line = vec![v(-SINK, self.under)];
        line.extend(arc(self.high, self.r1, PI * 0.5, LEAVE, 14));
        line.extend((1..10).map(|i| self.s(0.0, i as f32 / 10.0)));
        line.extend(arc(self.low, self.r2, MEET, -PI * 0.5, 10));
        line.push(v(-SINK, self.foot));
        line
    }

    /// The raised line on the side: out of the upper scroll's eye, down the
    /// S and into the lower one's.
    fn relief(&self, inset: f32) -> Vec<Vec2> {
        const TURNS: f32 = 1.3 * TAU;
        let mut line: Vec<Vec2> = (0..24)
            .map(|i| {
                let t = i as f32 / 24.0;
                let r = self.r1 * 0.3 + (self.r1 * 0.7 - inset) * t;
                self.high + Vec2::from_angle(LEAVE + TURNS * (1.0 - t)) * r
            })
            .collect();
        line.extend((0..=8).map(|i| self.s(inset, i as f32 / 8.0)));
        line.extend((1..=20).map(|i| {
            let t = i as f32 / 20.0;
            let r = (self.r2 - inset) + (self.r2 * 0.4 - self.r2 + inset) * t;
            self.low + Vec2::from_angle(MEET - TURNS * t) * r
        }));
        line
    }
}

/// Half the size of the least thing that is carved: the mesher drops
/// triangles much smaller.
const FINEST: f32 = 0.003;

/// See [`Kit::leaf`].
pub(super) fn leaf(spine: &[Vec3], across: Vec3, wide: f32, lobes: usize) -> Solid {
    let last = spine.len() - 1;
    let long: f32 = spine.windows(2).map(|p| p[0].distance(p[1])).sum();
    // Broader or thicker than this it would fold over in its curls.
    let wide = wide.min(long * 0.8);
    let small = wide < 0.045;
    let rings: Vec<Vec<Vec3>> = spine
        .iter()
        .enumerate()
        .map(|(i, &p)| {
            let t = i as f32 / last as f32;
            let along = (spine[(i + 1).min(last)] - spine[i.saturating_sub(1)]).normalize_or_zero();
            let up = along.cross(across).normalize_or(Vec3::Z);
            // Narrow at the root, full in the middle, drawn to a point.
            let body = 0.12 + 0.88 * (PI * (0.14 + 0.86 * t)).sin().max(0.0).powf(0.8);
            let cut = 0.74 + 0.26 * (PI * lobes as f32 * t).sin().abs();
            let w = wide * 0.5 * body * if lobes > 1 { cut } else { 1.0 };
            let h = (w * 0.42).min(long * 0.06);
            if small {
                return [(-1.0, 0.1), (0.0, 1.0), (1.0, 0.1), (0.0, -0.4)]
                    .map(|(a, b)| p + across * (a * w) + up * (b * h))
                    .to_vec();
            }
            let top = [
                (-1.0, 0.12),
                (-0.62, 0.62),
                (-0.2, 0.42),
                (0.0, 1.0),
                (0.2, 0.42),
                (0.62, 0.62),
                (1.0, 0.12),
            ];
            let under = [(0.8, -0.3), (-0.8, -0.3)];
            top.iter()
                .chain(&under)
                .map(|&(a, b)| p + across * (a * w) + up * (b * h))
                .collect()
        })
        .collect();
    sweep(&rings, false)
}

/// A line in `n` smooth steps through `points`.
pub(super) fn smooth<const N: usize>(points: [Vec2; N], n: usize) -> Vec<Vec2> {
    (0..=n)
        .map(|i| {
            let t = i as f32 / n as f32 * (N - 1) as f32;
            let k = (t as usize).min(N - 2);
            let f = t - k as f32;
            let at = |i: isize| points[(k as isize + i).clamp(0, N as isize - 1) as usize];
            let (a, b, c, d) = (at(-1), at(0), at(1), at(2));
            let (m, q) = ((c - a) * 0.5, (d - b) * 0.5);
            let (f2, f3) = (f * f, f * f * f);
            b * (2.0 * f3 - 3.0 * f2 + 1.0)
                + m * (f3 - 2.0 * f2 + f)
                + c * (3.0 * f2 - 2.0 * f3)
                + q * (f3 - f2)
        })
        .collect()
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

/// A full cornice: bed moulding, corona and cyma under a sloped top. Its
/// dentils stand on the band from 0.18 to 0.3 of its height, its eggs on the
/// round from there to 0.4, under a corona that starts at 0.42.
pub(super) fn cornice(tall: f32, out: f32) -> Vec<Vec2> {
    let wave = |t: f32| t * t * (3.0 - 2.0 * t);
    // A small one has plainer curves.
    let n = if tall.min(out) < 0.06 { 2 } else { 5 };
    let mut unit = vec![(0.0, 0.0), (0.1, 0.0), (0.1, 0.045)];
    unit.extend((1..=n).map(|i| {
        let t = i as f32 / n as f32;
        (0.1 + 0.14 * wave(t), 0.045 + 0.115 * t)
    }));
    unit.extend([(0.26, 0.16), (0.26, 0.3), (0.29, 0.3)]);
    unit.extend((1..=n).map(|i| {
        let (sin, cos) = (PI * 0.5 * i as f32 / n as f32).sin_cos();
        (0.29 + 0.12 * sin, 0.3 + 0.1 * (1.0 - cos))
    }));
    unit.extend([(0.41, 0.42), (0.76, 0.42), (0.76, 0.62), (0.79, 0.625)]);
    unit.extend((0..=n).map(|i| {
        let t = i as f32 / n as f32;
        (0.79 + 0.18 * wave(t), 0.655 + 0.225 * t)
    }));
    unit.extend([(1.0, 0.885), (1.0, 0.945), (0.0, 1.0)]);
    unit.into_iter()
        .map(|(z, y)| v(if z <= 0.0 { -SINK } else { z * out }, y * tall))
        .collect()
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

/// Whether a solid fixed at `at` can keep its shape on a wall of this
/// radius: the wall falls away from it by less than it is sunk in.
fn stands(solid: &Solid, at: f32, radius: f32) -> bool {
    let reach = solid.0.iter().fold(0.0f32, |m, p| m.max((p.x - at).abs()));
    reach * reach < 2.0 * radius * SINK * 0.7
}

/// Turns a solid built against a flat wall to face out of a curved one at
/// `at`.
fn turn(solid: &Solid, at: f32, radius: f32) -> Solid {
    let turn = Quat::from_rotation_y(at / radius);
    let vertices = solid
        .0
        .iter()
        .map(|p| turn * Vec3::new(p.x - at, p.y, p.z + radius) - Vec3::Z * radius)
        .collect();
    (vertices, solid.1.clone())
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
