//! Slate domes: courses of slates over a bulging profile, with lead ribs, a
//! lead kerb at the foot and a finial.

use bevy::prelude::*;
use std::f32::consts::{FRAC_PI_2, PI, TAU};

use super::kit::{Kit, disc, v};
use super::{Kind, PLAIN, Piece, part};
use crate::walls::railing::sweep;

part! {
    /// The origin is the middle of its foot.
    SlateDome {
        width: f32 = 3.0, Kind::Metres, 1.0..=30.0, "W", "Diameter at the foot";
        height: f32 = 2.6, Kind::Metres, 0.5..=30.0, "H", "Height without the finial";
        fullness: f32 = 2.2, Kind::Ratio, 1.2..=4.0, "Full", "1.2 is nearly a cone, 2 round, more is squarer in the shoulders";
        courses: u32 = 22, Kind::Count, 4..=60, "Courses", "Courses of slates";
        ribs: u32 = 8, Kind::Count, 0..=24, "Ribs", "Lead ribs up the dome";
        finial: f32 = 0.55, Kind::Metres, 0.0..=4.0, "Finial", "Height of the finial; 0 for none";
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
        // Every course is a drum of slates that starts a little below the
        // top of the last one, its joints over the middles of those below.
        let r0 = self.at(0.0);
        // Half as many where they would get too narrow, from an odd course
        // on: joints of the two never lie over each other then.
        let narrow = (0..n)
            .find(|&i| i % 2 == 1 && self.at(TOP * i as f32 / n as f32) < r0 * 0.45)
            .unwrap_or(n);
        for i in 0..n {
            let (a, b) = (TOP * i as f32 / n as f32, TOP * (i + 1) as f32 / n as f32);
            let (ra, rb) = (self.at(a), self.at(b));
            let (ya, yb) = (self.height * a / TOP, self.height * b / TOP);
            let ya = if i == 0 { ya } else { ya - (yb - ya) * 0.1 };
            let count = if i >= narrow && sides >= 16 {
                sides / 2
            } else {
                sides
            };
            let step = TAU / count as f32;
            let turn = if i % 2 == 0 { 0.5 } else { 0.0 };
            let ring = |r: f32, y: f32, thick: f32| -> Vec<Vec3> {
                (0..count)
                    .flat_map(|k| {
                        // Neighbours are never quite as thick.
                        let uneven = ((k * 7 + i * 5) % 11) as f32 / 11.0;
                        let more = if k % 2 == 0 { 0.0 } else { 0.55 } + 0.4 * uneven;
                        let r = r + thick * (1.0 + 0.45 * more);
                        [0.0, 1.0].map(|e| {
                            let angle = step * (k as f32 + turn + e);
                            Vec3::new(angle.cos() * r, y, angle.sin() * r)
                        })
                    })
                    .collect()
            };
            // Long slates are several faces long.
            let m = (v(ra, ya).distance(v(rb, yb)).ceil() as usize).max(1);
            let rings: Vec<Vec<Vec3>> = (0..=m)
                .map(|j| {
                    let t = j as f32 / m as f32;
                    let p = v(ra, ya).lerp(v(rb, yb), t);
                    ring(p.x, p.y, lip * (1.0 - 0.5 * t))
                })
                .collect();
            kit.add(sweep(&rings, false));
        }
        let apex = self.at(TOP);
        let r = self.width * 0.5;
        kit.tinted(PLAIN, |kit| {
            let kerb = (self.width * 0.035).min(0.3);
            // A gutter: a cyma under a rolled edge.
            let mut gutter = vec![v(r - kerb, -kerb * 0.6), v(r + kerb * 0.35, -kerb * 0.6)];
            gutter.extend((0..=5).map(|i| {
                let t = i as f32 / 5.0;
                let wave = t * t * (3.0 - 2.0 * t);
                v(r + kerb * (0.4 + 0.45 * wave), kerb * (-0.5 + 0.6 * t))
            }));
            gutter.extend((0..=6).map(|i| {
                let (sin, cos) = (PI * (i as f32 / 6.0 - 0.4)).sin_cos();
                v(r + kerb * (0.86 + 0.14 * cos), kerb * (0.24 + 0.12 * sin))
            }));
            gutter.extend([v(r + kerb * 0.45, kerb * 0.42), v(r - kerb, kerb * 0.6)]);
            kit.ring(&gutter, sides);
            // Ribs run up from the kerb to the collar.
            let thick = (self.width * 0.016).min(0.14);
            for k in 0..self.ribs {
                let angle = FRAC_PI_2 + TAU * k as f32 / self.ribs as f32;
                let (sin, cos) = angle.sin_cos();
                let path = |from: f32, to: f32| -> Vec<Vec2> {
                    (0..=20)
                        .map(|i| {
                            let t = from + (to - from) * i as f32 / 20.0;
                            v(self.at(t) + lip, self.height * t / TOP)
                        })
                        .collect()
                };
                let place =
                    |p: Vec2, o: f32| Vec3::new(cos * p.x - sin * o, p.y, sin * p.x + cos * o);
                // A roll on a flat strip.
                kit.roll(&path(0.012, TOP - 0.01), thick * 0.55, 10, place);
                kit.bar(&path(0.02, TOP - 0.018), thick * 0.5, thick * 2.3, place);
            }
            let cap = (apex * 0.25).max(0.04);
            let y = self.height;
            kit.lathe(
                0.0,
                0.0,
                &[
                    v(apex + cap * 0.55, y - cap * 0.8),
                    v(apex + cap * 0.8, y - cap * 0.7),
                    v(apex + cap * 0.96, y - cap * 0.5),
                    v(apex + cap, y - cap * 0.28),
                    v(apex + cap * 0.94, y - cap * 0.06),
                    v(apex + cap * 0.78, y + cap * 0.1),
                    v(apex + cap * 0.5, y + cap * 0.16),
                    v(apex * 0.9, y + cap * 0.3),
                    v(apex * 0.68, y + cap * 0.62),
                    v(apex * 0.5, y + cap),
                ],
                sides,
            );
            if self.finial > 0.05 {
                let tall = self.finial;
                let w = (tall * 0.2).min(apex.max(0.05));
                let shape = [
                    (0.95, 0.0),
                    (0.95, 0.03),
                    (0.6, 0.06),
                    (0.38, 0.12),
                    (0.3, 0.2),
                    (0.34, 0.26),
                    (0.56, 0.28),
                    (0.56, 0.305),
                    (0.4, 0.32),
                    (0.66, 0.35),
                    (0.88, 0.4),
                    (0.96, 0.46),
                    (0.88, 0.52),
                    (0.66, 0.57),
                    (0.36, 0.6),
                    (0.22, 0.64),
                    (0.16, 0.74),
                    (0.14, 0.82),
                    (0.26, 0.845),
                    (0.3, 0.875),
                    (0.22, 0.905),
                    (0.1, 0.93),
                    (0.08, 1.0),
                ]
                .map(|(a, b)| v(a * w, y + cap * 0.5 + b * tall));
                kit.lathe(0.0, 0.0, &shape, if w < 0.06 { 12 } else { 24 });
            }
        });
        kit.done(0.0)
    }
}
