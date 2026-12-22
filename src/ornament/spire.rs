//! Spires and pinnacles: a many-sided shaft under a steep cone, with gables
//! over the shaft's sides, crockets up its edges and a finial.

use bevy::prelude::*;
use std::f32::consts::PI;

use super::shape::{corner, slab, turned};
use super::{Kind, Piece, part};

part! {
    /// A spire or pinnacle standing on the origin.
    Spire {
        sides: u32 = 8, Kind::Count, 3..=16, "Sides", "Sides in plan: 4 for a pinnacle, 8 for a spire";
        width: f32 = 3.0, Kind::Metres, 0.1..=40.0, "W", "Width across the flats";
        shaft: f32 = 2.0, Kind::Metres, 0.0..=60.0, "Shaft", "Height of the upright part under the cone";
        height: f32 = 10.0, Kind::Metres, 0.2..=120.0, "Cone", "Height of the cone itself";
        moulding: f32 = 0.12, Kind::Metres, 0.0..=1.5, "Moulding", "How far the band under the cone stands out; 0 for none";
        gables: bool = true, Kind::Switch, 0.0..=1.0, "Gables", "A small gable over each side of the shaft";
        crockets: u32 = 7, Kind::Count, 0..=40, "Crockets", "Leaves up every edge; 0 for none";
        crocket: f32 = 0.22, Kind::Metres, 0.02..=1.5, "Leaf", "Size of a crocket";
        finial: f32 = 1.0, Kind::Metres, 0.0..=8.0, "Finial", "Height of the finial above the cone; 0 for none";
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
            profile.push(Vec2::new(half, base));
        }
        profile.push(Vec2::new(half, foot));
        // The band under the cone, whose top sheds water.
        if out > 1e-3 {
            let rise = (out * 0.8).min(self.height * 0.05);
            profile.extend([
                Vec2::new(half + out, foot + rise),
                Vec2::new(half + out, foot + rise * 2.0),
                Vec2::new(self.cone(rise * 3.0), foot + rise * 3.0),
            ]);
        }
        profile.push(Vec2::new(tip, top));
        let knop = (self.finial * 0.16).max(tip * 1.4);
        if self.finial > 1e-3 {
            // A stem, a knop and a bud.
            let f = self.finial;
            profile.extend([
                Vec2::new(tip * 0.8, top + f * 0.3),
                Vec2::new(knop, top + f * 0.38),
                Vec2::new(knop, top + f * 0.46),
                Vec2::new(tip * 0.8, top + f * 0.54),
                Vec2::new(knop * 0.7, top + f * 0.72),
                Vec2::new((tip * 0.3).max(0.005), top + f),
            ]);
        }
        for p in &mut profile {
            p.x *= k;
        }
        let mut pieces = vec![Piece::stone(turned(n, &profile, centre))];
        if self.gables {
            pieces.extend(self.gable_pieces(centre, foot, n, out));
        }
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
                    size * 0.55,
                )
            }));
        }
        if self.finial > 1e-3 {
            // Four leaves round the knop.
            pieces.extend((0..4).map(|i| {
                let d = Vec2::from_angle(PI * 0.5 * i as f32);
                leaf(
                    centre,
                    d,
                    tip * 0.5,
                    top + self.finial * 0.36,
                    knop * 1.9,
                    knop * 0.7,
                )
            }));
        }
        pieces
    }

    fn gable_pieces(&self, centre: Vec2, foot: f32, n: usize, out: f32) -> Vec<Piece> {
        let half = self.width * 0.5;
        let side = half * (PI / n as f32).tan();
        let front = half + out + side * 0.12;
        let tall = (side * 2.4).min(self.height * 0.45);
        // Deep enough to end inside the cone at the gable's point.
        let back = (self.cone(tall) * 0.6).min(half * 0.6);
        let wide = side * 0.98;
        let low = foot - (side * 0.2).min(self.shaft * 0.5);
        (0..n)
            .map(|i| {
                // Each ends at a height of its own: they run into each other
                // at the corners, and their undersides would flicker.
                let low = low + (i + 1) as f32 * 0.0004;
                let shoulder = if foot - low > 1e-3 { foot } else { low };
                let mut outline = vec![
                    Vec2::new(wide, shoulder),
                    Vec2::new(0.0, foot + tall),
                    Vec2::new(-wide, shoulder),
                ];
                if foot - low > 1e-3 {
                    outline.extend([Vec2::new(-wide, low), Vec2::new(wide, low)]);
                }
                // Between two corners.
                let d = (corner(n, i) + corner(n, (i + 1) % n)).normalize();
                let across = Vec2::new(-d.y, d.x);
                Piece::stone(slab(&outline, back, front, |p, t| {
                    let q = centre + d * t + across * p.x;
                    Vec3::new(q.x, p.y, q.y)
                }))
            })
            .collect()
    }
}

/// A curled leaf growing outward along `d` from `from`, `reach` long and
/// `wide` across, its root at height `y`.
fn leaf(centre: Vec2, d: Vec2, from: f32, y: f32, reach: f32, wide: f32) -> Piece {
    let across = Vec2::new(-d.y, d.x);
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
    .map(|(a, b)| Vec2::new(from + a * reach, y + b * reach));
    Piece::stone(slab(&hook, -wide * 0.5, wide * 0.5, |p, t| {
        let q = centre + d * p.x + across * t;
        Vec3::new(q.x, p.y, q.y)
    }))
}
