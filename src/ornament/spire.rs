//! Spires and pinnacles: a many-sided shaft under a steep cone, with gables
//! over the shaft's sides, crockets up its edges and a finial.

use bevy::prelude::*;
use std::f32::consts::{FRAC_PI_2, PI, TAU};

use super::kit::{Kit, SINK, leaf as carved, smooth, v};
use super::shape::{arch, band, corner, slab, turned};
use super::{Kind, Piece, part};

part! {
    /// A spire or pinnacle standing on the origin.
    Spire {
        sides: u32 = 8, Kind::Count, 3..=16, "Sides", "Sides in plan: 4 for a pinnacle, 8 for a spire";
        width: f32 = 1.6, Kind::Metres, 0.1..=40.0, "W", "Width across the flats";
        shaft: f32 = 1.0, Kind::Metres, 0.0..=60.0, "Shaft", "Height of the upright part under the cone";
        height: f32 = 4.6, Kind::Metres, 0.2..=120.0, "Cone", "Height of the cone itself";
        moulding: f32 = 0.08, Kind::Metres, 0.0..=1.5, "Moulding", "How far the band under the cone stands out; 0 for none";
        gables: bool = true, Kind::Switch, 0.0..=1.0, "Gables", "A small gable over each side of the shaft";
        crockets: u32 = 7, Kind::Count, 0..=40, "Crockets", "Leaves up every edge; 0 for none";
        crocket: f32 = 0.16, Kind::Metres, 0.02..=1.5, "Leaf", "Size of a crocket";
        finial: f32 = 0.6, Kind::Metres, 0.0..=8.0, "Finial", "Height of the finial above the cone; 0 for none";
    }
}

impl Spire {
    /// A square pinnacle `width` across and `height` tall in all.
    pub fn pinnacle(width: f32, height: f32) -> Self {
        Self {
            sides: 4,
            width,
            shaft: height * 0.35,
            height: height * 0.55,
            moulding: width * 0.06,
            gables: true,
            crockets: 5,
            crocket: width * 0.16,
            finial: height * 0.1,
        }
    }

    pub fn total(&self) -> f32 {
        self.shaft + self.height + self.finial
    }

    pub(super) fn footprint(&self) -> (Vec<Vec2>, f32) {
        let n = self.sides.max(3) as usize;
        let r = self.width * 0.5 / (PI / n as f32).cos();
        ((0..n).map(|i| corner(n, i) * r).collect(), self.total())
    }

    pub(super) fn dragged(self, d: Vec2) -> (Self, f32, f32) {
        // From the centre to a flat: everything keeps its proportions.
        let k = d.length() * 2.0 / self.width;
        let part = Self {
            width: self.width * k,
            shaft: self.shaft * k,
            height: self.height * k,
            moulding: self.moulding * k,
            crocket: self.crocket * k,
            finial: self.finial * k,
            ..self
        };
        (part, 0.0, 0.0)
    }

    pub(super) fn pieces(&self) -> Vec<Piece> {
        self.pieces_at(Vec2::ZERO, 0.0)
    }

    /// The cone's half width at its tip.
    fn tip(&self) -> f32 {
        (self.width * 0.03).clamp(0.008, 0.12)
    }

    /// The cone's half width `y` above its foot.
    fn cone(&self, y: f32) -> f32 {
        let half = self.width * 0.5;
        half + (self.tip() - half) * (y / self.height).clamp(0.0, 1.0)
    }

    /// The pieces with the foot at `centre` (x, z) and `base`.
    pub(super) fn pieces_at(&self, centre: Vec2, base: f32) -> Vec<Piece> {
        let n = self.sides.max(3) as usize;
        let half = self.width * 0.5;
        // Corner radius over apothem.
        let k = 1.0 / (PI / n as f32).cos();
        let foot = base + self.shaft;
        let top = foot + self.height;
        let tip = self.tip();
        let out = self.moulding.min(half * 0.6);
        let mut profile = Vec::new();
        if self.shaft > 1e-3 {
            profile.push(v(half, base));
        }
        profile.push(v(half, foot));
        // The band under the cone: a hollow, a fillet and a slope that sheds
        // water.
        let rise = (out * 0.8).min(self.height * 0.05);
        if out > 1e-3 {
            profile.extend((1..=4).map(|i| {
                let (sin, cos) = (FRAC_PI_2 * i as f32 / 4.0).sin_cos();
                v(half + out * 0.86 * (1.0 - cos), foot + rise * sin)
            }));
            profile.extend([
                v(half + out, foot + rise * 1.02),
                v(half + out, foot + rise * 1.7),
                v(half + out * 0.9, foot + rise * 1.95),
                v(self.cone(rise * 3.2), foot + rise * 3.2),
            ]);
        }
        profile.push(v(tip, top));
        for p in &mut profile {
            p.x *= k;
        }
        let mut pieces = vec![Piece::stone(turned(n, &profile, centre))];
        if self.gables {
            pieces.extend(self.gable_pieces(centre, foot, n, out));
        }
        if self.gables && self.shaft > 1e-3 && n <= 8 {
            pieces.extend(self.panels(centre, base, foot, n));
        }
        // A roll up every edge, under the leaves.
        let (low, high) = (self.height * 0.1, self.height * 0.985);
        let thick = |y: f32| (self.cone(y) * 0.055).max(tip * 0.42);
        if n <= 8 && self.width > 0.15 {
            pieces.extend((0..n).map(|i| {
                let rings: Vec<Vec<Vec3>> = [low, high]
                    .iter()
                    .map(|&y| {
                        let c = centre + corner(n, i) * (self.cone(y) * k);
                        (0..8)
                            .map(|j| {
                                let d = Vec2::from_angle(TAU * (j as f32 + 0.5) / 8.0);
                                let q = c + d * thick(y);
                                Vec3::new(q.x, foot + y, q.y)
                            })
                            .collect()
                    })
                    .collect();
                Piece::stone(crate::walls::railing::sweep(&rings, false))
            }));
        }
        // Of a great many leaves each is plainer.
        let many = self.crockets as usize * n > 80;
        for j in 0..self.crockets {
            // Clear of the gables and the finial.
            let t = 0.12 + 0.83 * (j as f32 + 0.5) / self.crockets as f32;
            let y = self.height * t;
            let r = self.cone(y) * k;
            // Smaller toward the top, and never touching the next.
            let size =
                (self.crocket * (1.15 - 0.65 * t)).min(self.height * 0.8 / self.crockets as f32);
            pieces.extend((0..n).map(|i| {
                leaf(
                    centre,
                    corner(n, i),
                    // Off the axis, or opposite leaves would share an edge.
                    (r - size * 0.35).max(tip * 0.5),
                    foot + y,
                    size * 1.35,
                    size * 0.95,
                    many,
                )
            }));
        }
        if self.finial > 1e-3 {
            pieces.extend(self.finial_pieces(centre, top, tip));
        }
        pieces
    }

    /// A stem, a knop between two whorls of leaves, and a bud.
    fn finial_pieces(&self, centre: Vec2, top: f32, tip: f32) -> Vec<Piece> {
        let f = self.finial;
        let knop = (f * 0.16).max(tip * 1.4);
        let shape = [
            (tip * 0.86, -0.03),
            (tip * 0.72, 0.1),
            (tip * 0.72, 0.2),
            (knop * 0.7, 0.225),
            (knop * 0.76, 0.25),
            (knop * 0.7, 0.275),
            (tip * 0.7, 0.3),
            (tip * 0.8, 0.36),
            (knop * 0.62, 0.4),
            (knop * 0.94, 0.45),
            (knop, 0.49),
            (knop * 0.94, 0.53),
            (knop * 0.62, 0.58),
            (tip * 0.6, 0.62),
            (tip * 0.55, 0.7),
            (knop * 0.42, 0.76),
            (knop * 0.58, 0.82),
            (knop * 0.5, 0.88),
            (knop * 0.24, 0.94),
            ((tip * 0.3).max(0.005), 1.0),
        ]
        .map(|(r, y)| v(r, top + y * f));
        let mut kit = Kit::default();
        kit.lathe(centre.x, centre.y, &shape, 16);
        let mut pieces = kit.done(0.0);
        for (turn, y, size) in [(0.0, 0.34, 2.0), (0.5, 0.6, 1.35)] {
            pieces.extend((0..4).map(|i| {
                let d = Vec2::from_angle(FRAC_PI_2 * (i as f32 + turn));
                leaf(
                    centre,
                    d,
                    tip * 0.5,
                    top + f * y,
                    knop * size,
                    knop * size * 0.62,
                    false,
                )
            }));
        }
        pieces
    }

    /// Half the width of a gable, its height over the shaft and how far its
    /// foot reaches below that.
    fn gable(&self, n: usize) -> (f32, f32, f32) {
        let side = self.width * 0.5 * (PI / n as f32).tan();
        (
            side,
            (side * 2.4).min(self.height * 0.45),
            (side * 0.2).min(self.shaft * 0.5),
        )
    }

    /// A pointed blind arch on every side of the shaft.
    fn panels(&self, centre: Vec2, base: f32, foot: f32, n: usize) -> Vec<Piece> {
        let half = self.width * 0.5;
        let (side, _, drop) = self.gable(n);
        let drop = if self.gables { drop } else { 0.0 };
        let (a, bar) = (side * 0.58, side * 0.13);
        let (low, high) = (base + side * 0.32, foot - drop - side * 0.16);
        let rise = a * 1.35;
        if high - low < rise + side * 0.4 || side < 0.06 {
            return Vec::new();
        }
        let proud = bar * 0.75;
        let section = [
            v(0.0, -SINK.min(half * 0.2)),
            v(bar, -SINK.min(half * 0.2)),
            v(bar, proud * 0.55),
            v(bar * 0.62, proud),
            v(bar * 0.3, proud),
            v(0.0, proud * 0.25),
        ];
        let line = |o: f32| -> Vec<Vec2> {
            let mut line = vec![v(-a - o, low)];
            line.extend(
                arch(a, rise, o, 8)
                    .into_iter()
                    .map(|p| p + Vec2::Y * (high - rise - bar)),
            );
            line.push(v(a + o, low));
            line
        };
        (0..n)
            .map(|i| {
                let d = (corner(n, i) + corner(n, (i + 1) % n)).normalize();
                let across = v(-d.y, d.x);
                Piece::stone(band(&section, line, false, |p, o| {
                    let q = centre + d * (half + o) + across * p.x;
                    Vec3::new(q.x, p.y, q.y)
                }))
            })
            .collect()
    }

    fn gable_pieces(&self, centre: Vec2, foot: f32, n: usize, out: f32) -> Vec<Piece> {
        let half = self.width * 0.5;
        let (side, tall, drop) = self.gable(n);
        let front = half + out + side * 0.12;
        // Deep enough to end inside the cone at the gable's point.
        let back = (self.cone(tall) * 0.6).min(half * 0.6);
        let wide = side * 0.98;
        let low = foot - drop;
        // A coping up both slopes, standing out a little, and a ring in the
        // field below it.
        let slope = tall / wide;
        let steep = (1.0 + slope * slope).sqrt();
        let coping = (side * 0.13).min(tall * 0.1);
        let carved_too = n <= 8 && side > 0.05 && tall > side;
        let mut pieces = Vec::new();
        for i in 0..n {
            // Each ends at a height of its own: they run into each other
            // at the corners, and their undersides would flicker.
            let level = (i + 1) as f32 * 0.0004;
            let low = low + level;
            let shoulder = if foot - low > 1e-3 { foot } else { low };
            let mut outline = vec![v(wide, shoulder), v(0.0, foot + tall), v(-wide, shoulder)];
            if foot - low > 1e-3 {
                outline.extend([v(-wide, low), v(wide, low)]);
            }
            // Between two corners.
            let d = (corner(n, i) + corner(n, (i + 1) % n)).normalize();
            let across = v(-d.y, d.x);
            let at = |p: Vec2, t: f32| {
                let q = centre + d * t + across * p.x;
                Vec3::new(q.x, p.y, q.y)
            };
            pieces.push(Piece::stone(slab(&outline, back, front, at)));
            if !carved_too {
                continue;
            }
            let section = [
                v(-coping, front - coping),
                v(coping * 0.5, front - coping * 2.0),
                v(coping * 0.5, front + coping * 0.45),
                v(0.0, front + coping * 0.8),
                v(-coping * 0.5, front + coping * 0.55),
                v(-coping, front + coping * 0.15),
            ];
            let rake = |o: f32| {
                let o = o + level * 0.5;
                vec![
                    v(-wide - o * steep / slope, foot + level + n as f32 * 0.0004),
                    v(0.0, foot + tall + o * steep),
                    v(wide + o * steep / slope, foot + level + n as f32 * 0.0004),
                ]
            };
            pieces.push(Piece::stone(band(&section, rake, false, at)));
            let (c, r) = (v(0.0, foot + tall * 0.3), side * 0.27);
            let ring = [
                v(-side * 0.05, front - 0.3 * coping),
                v(side * 0.05, front - 0.3 * coping),
                v(side * 0.04, front + coping * 0.4),
                v(-side * 0.02, front + coping * 0.4),
            ];
            let circle = |o: f32| -> Vec<Vec2> {
                (0..16)
                    .map(|k| c + Vec2::from_angle(TAU * k as f32 / 16.0) * (r + o))
                    .collect()
            };
            pieces.push(Piece::stone(band(&ring, circle, true, at)));
        }
        pieces
    }
}

/// A curled leaf growing outward along `d` from `from`, `reach` long and
/// `wide` across, its root at height `y`: carved, or a plain hook.
fn leaf(centre: Vec2, d: Vec2, from: f32, y: f32, reach: f32, wide: f32, plain: bool) -> Piece {
    let across = v(-d.y, d.x);
    // One too small to carve is plain too.
    if !plain && wide > 0.035 {
        let line = [
            v(0.0, 0.0),
            v(0.42, 0.1),
            v(0.78, 0.4),
            v(0.9, 0.8),
            v(0.68, 1.04),
            v(0.46, 0.92),
        ];
        let spine: Vec<Vec3> = smooth(line, 10)
            .into_iter()
            .map(|p| {
                let q = centre + d * (from + p.x * reach);
                Vec3::new(q.x, y + p.y * reach, q.y)
            })
            .collect();
        // Its ribbed side looks out and down.
        let side = Vec3::new(d.x, 0.0, d.y).cross(Vec3::Y);
        return Piece::stone(carved(&spine, side, wide, 3));
    }
    let hook = [
        (0.0, 0.0),
        (0.45, 0.02),
        (0.85, 0.28),
        (1.0, 0.62),
        (0.88, 0.86),
        (0.66, 0.8),
        (0.7, 0.58),
        (0.5, 0.46),
        (0.0, 0.62),
    ]
    .map(|(a, b)| v(from + a * reach, y + b * reach));
    Piece::stone(slab(&hook, -wide * 0.29, wide * 0.29, |p, t| {
        let q = centre + d * p.x + across * t;
        Vec3::new(q.x, p.y, q.y)
    }))
}
