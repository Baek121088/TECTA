//! Slate domes: courses of slates over a bulging profile, with lead ribs, a
//! lead kerb at the foot and a finial.

use bevy::prelude::*;
use std::f32::consts::{FRAC_PI_2, TAU};

use super::kit::{Kit, disc, v};
use super::{Kind, PLAIN, Piece, part};

part! {
    /// The origin is the middle of its foot.
    SlateDome {
        width: f32 = 5.0, Kind::Metres, 1.0..=30.0, "W", "Diameter at the foot";
        height: f32 = 4.2, Kind::Metres, 0.5..=30.0, "H", "Height without the finial";
        fullness: f32 = 2.2, Kind::Ratio, 1.2..=4.0, "Full", "1.2 is nearly a cone, 2 round, more is squarer in the shoulders";
        courses: u32 = 22, Kind::Count, 4..=60, "Courses", "Courses of slates";
        ribs: u32 = 8, Kind::Count, 0..=24, "Ribs", "Lead ribs up the dome";
        finial: f32 = 0.7, Kind::Metres, 0.0..=4.0, "Finial", "Height of the finial; 0 for none";
        sides: u32 = 48, Kind::Count, 12..=96, "Sides", "Flats round the dome";
    }
}

/// How near the apex the dome is cut off, under the finial.
const TOP: f32 = 0.97;

impl SlateDome {
    /// Radius at the fraction `t` of the height.
    fn at(&self, t: f32) -> f32 {
        self.width * 0.5 * (1.0 - t.powf(self.fullness)).max(0.0).powf(0.6)
    }

    pub(super) fn footprint(&self) -> (Vec<Vec2>, f32) {
        let outline = disc(Vec2::ZERO, self.width * 0.5, 24);
        (outline, self.height + self.finial)
    }

    pub(super) fn dragged(self, d: Vec2) -> (Self, f32, f32) {
        let k = d.length() / self.width;
        let part = Self {
            width: d.length(),
            height: self.height * k,
            finial: self.finial * k,
            ..self
        };
        (part, 0.5, 0.0)
    }

    pub(super) fn pieces(&self) -> Vec<Piece> {
        let mut kit = Kit::default();
        // In fours: alike left and right, front and back.
        let sides = (self.sides as usize).next_multiple_of(4);
        let n = self.courses as usize;
        let lip = (self.width * 0.004).clamp(0.008, 0.03);
        let mut slates = Vec::new();
        for i in 0..n {
            let (a, b) = (TOP * i as f32 / n as f32, TOP * (i + 1) as f32 / n as f32);
            slates.push(v(self.at(a) + lip, self.height * a / TOP));
            slates.push(v(self.at(b), self.height * b / TOP));
        }
        kit.lathe(0.0, 0.0, &slates, sides);
        let apex = self.at(TOP);
        let r = self.width * 0.5;
        kit.tinted(PLAIN, |kit| {
            let kerb = (self.width * 0.035).min(0.3);
            kit.ring(
                &[
                    v(r - kerb, -kerb * 0.5),
                    v(r + kerb, -kerb * 0.5),
                    v(r + kerb, kerb * 0.15),
                    v(r + kerb * 0.6, kerb * 0.6),
                    v(r - kerb, kerb * 0.6),
                ],
                sides,
            );
            // Ribs run up from the kerb to the collar.
            let thick = (self.width * 0.016).min(0.14);
            for k in 0..self.ribs {
                let angle = FRAC_PI_2 + TAU * k as f32 / self.ribs as f32;
                let (sin, cos) = angle.sin_cos();
                let path: Vec<Vec2> = (0..=20)
                    .map(|i| {
                        let t = 0.012 + (TOP - 0.022) * i as f32 / 20.0;
                        v(self.at(t) + lip, self.height * t / TOP)
                    })
                    .collect();
                kit.bar(&path, thick * 0.9, thick, |p, o| {
                    Vec3::new(cos * p.x - sin * o, p.y, sin * p.x + cos * o)
                });
            }
            let cap = (apex * 0.25).max(0.04);
            let y = self.height;
            kit.lathe(
                0.0,
                0.0,
                &[
                    v(apex + cap * 0.6, y - cap * 0.7),
                    v(apex + cap, y - cap * 0.2),
                    v(apex + cap * 0.3, y + cap * 0.5),
                    v(apex * 0.5, y + cap),
                ],
                sides,
            );
            if self.finial > 0.05 {
                let tall = self.finial;
                let w = (tall * 0.2).min(apex.max(0.05));
                let shape = [
                    (0.7, 0.0),
                    (0.35, 0.12),
                    (0.3, 0.26),
                    (0.8, 0.36),
                    (0.95, 0.46),
                    (0.7, 0.56),
                    (0.2, 0.64),
                    (0.16, 0.82),
                    (0.3, 0.87),
                    (0.08, 1.0),
                ]
                .map(|(a, b)| v(a * w, y + cap * 0.5 + b * tall));
                kit.lathe(0.0, 0.0, &shape, 12);
            }
        });
        kit.done(0.0)
    }
}
