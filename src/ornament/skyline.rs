//! What stands against the sky: chimneys with their pots, and the clock in
//! its stone hood.

use bevy::prelude::*;
use std::f32::consts::{FRAC_PI_2, PI, TAU};

use super::kit::{Kit, SINK, casing, cornice, disc, v};
use super::{Kind, PLAIN, Piece, part};

part! {
    /// The origin is the middle of its foot.
    ChimneyStack {
        width: f32 = 1.4, Kind::Metres, 0.3..=5.0, "W", "Width of the stack";
        depth: f32 = 0.5, Kind::Metres, 0.25..=2.0, "D", "Depth of the stack";
        height: f32 = 1.8, Kind::Metres, 0.4..=10.0, "H", "Height to the top of the cap";
        band: bool = true, Kind::Switch, 0.0..=1.0, "Band", "A projecting course under the cap";
        pots: u32 = 4, Kind::Count, 0..=16, "Pots", "Chimney pots; assign their material as Secondary";
        pot: f32 = 0.45, Kind::Metres, 0.15..=1.5, "Pot", "Height of a pot";
        sides: u32 = 12, Kind::Count, 6..=24, "Sides", "Flats round a pot";
    }
}

/// Terracotta over the pots' material.
const CLAY: [f32; 4] = [1.0, 0.5, 0.33, 1.0];

impl ChimneyStack {
    pub(super) fn footprint(&self) -> (Vec<Vec2>, f32) {
        let (x, z) = (self.width * 0.5, self.depth * 0.5);
        let outline = [v(-x, -z), v(x, -z), v(x, z), v(-x, z)];
        (outline.to_vec(), self.height + self.pot)
    }

    pub(super) fn dragged(self, d: Vec2) -> (Self, f32, f32) {
        let part = Self {
            width: d.length(),
            ..self
        };
        (part, 0.5, (-d.y).atan2(d.x))
    }

    pub(super) fn pieces(&self) -> Vec<Piece> {
        let mut kit = Kit::default();
        let (x, z, h) = (self.width * 0.5, self.depth * 0.5, self.height);
        kit.block([-x, x], [0.0, h - 0.26], [-z, z]);
        for (from, to, over) in [(0.26, 0.19, 0.035), (0.19, 0.07, 0.08), (0.07, 0.0, 0.03)] {
            kit.block(
                [-x - over, x + over],
                [h - from, h - to],
                [-z - over, z + over],
            );
        }
        if self.band && h > 0.9 {
            kit.block(
                [-x - 0.03, x + 0.03],
                [h - 0.55, h - 0.46],
                [-z - 0.03, z + 0.03],
            );
        }
        let n = self.pots;
        if n > 0 {
            let each = self.width / n as f32;
            let r = 0.15f32.min(each * 0.4).min(z * 0.7);
            let sides = (self.sides as usize).next_multiple_of(4);
            let tall = self.pot;
            kit.tinted(CLAY, |kit| {
                for i in 0..n {
                    let at = -x + each * (i as f32 + 0.5);
                    // A hollow, tapering pot under a rolled rim.
                    let shape = [
                        (1.0, 0.0),
                        (1.05, 0.1),
                        (0.78, 0.84),
                        (0.96, 0.88),
                        (0.96, 1.0),
                        (0.56, 1.0),
                        (0.56, 0.05),
                    ]
                    .map(|(a, b)| v(a * r, h + b * tall));
                    let start = kit.len();
                    kit.ring(&shape, sides);
                    kit.shift(start, Vec3::X * at);
                }
            });
        }
        kit.done(0.0)
    }
}

part! {
    /// A clock in a moulded ring under a curved hood. The origin is the
    /// middle of its foot on the wall face.
    Clock {
        dial: f32 = 1.2, Kind::Metres, 0.3..=5.0, "Dial", "Diameter of the dial";
        frame: f32 = 0.2, Kind::Metres, 0.05..=0.8, "Surround", "Width of the stone ring";
        hood: bool = true, Kind::Switch, 0.0..=1.0, "Hood", "A curved cornice over it on scrolled brackets";
        sill: bool = true, Kind::Switch, 0.0..=1.0, "Sill", "A moulded shelf under it";
        out: f32 = 0.3, Kind::Metres, 0.1..=1.0, "Out", "How far the hood stands out";
        detail: u32 = 12, Kind::Count, 6..=32, "Detail", "How finely circles are cut";
    }
}

/// Black over the dial's material.
const BLACK: [f32; 4] = [0.02, 0.02, 0.025, 1.0];

impl Clock {
    /// Height of the middle of the dial.
    fn middle(&self) -> f32 {
        self.dial * 0.5 + self.frame + 0.16
    }

    fn half(&self) -> f32 {
        self.dial * 0.5 + self.frame + 0.2
    }

    pub(super) fn footprint(&self) -> (Vec<Vec2>, f32) {
        let x = self.half();
        let outline = [v(-x, 0.0), v(x, 0.0), v(x, self.out), v(-x, self.out)];
        (outline.to_vec(), self.middle() + x)
    }

    pub(super) fn dragged(self, d: Vec2) -> (Self, f32, f32) {
        let part = Self {
            dial: d.length() - 2.0 * (self.frame + 0.2),
            ..self
        };
        (part, 0.5, (-d.y).atan2(d.x))
    }

    pub(super) fn pieces(&self) -> Vec<Piece> {
        let mut kit = Kit::default();
        let (r, f) = (self.dial * 0.5, self.frame);
        let c = v(0.0, self.middle());
        let n = self.detail as usize * 4;
        kit.round(&casing(f, 0.14), |o| disc(c, r + o, n), true);
        kit.tinted(PLAIN, |kit| kit.plate(&disc(c, r - 0.002, n), -SINK, 0.03));
        kit.tinted(BLACK, |kit| {
            // Hour marks.
            for i in 0..12 {
                let along = Vec2::from_angle(TAU * i as f32 / 12.0 + FRAC_PI_2);
                let across = along.perp() * r * if i % 3 == 0 { 0.04 } else { 0.022 };
                let (a, b) = (c + along * r * 0.7, c + along * r * 0.86);
                kit.plate(
                    &[a - across, b - across, b + across, a + across],
                    0.02,
                    0.04,
                );
            }
            let rim = [
                v(-0.012 * r, 0.02),
                v(0.012 * r, 0.02),
                v(0.012 * r, 0.036),
                v(-0.012 * r, 0.036),
            ];
            kit.round(&rim, |o| disc(c, r * 0.93 + o, n), true);
            // Six o'clock: the hands stay alike left and right.
            let hand = |wide: f32, tip: f32, tail: f32| {
                [
                    v(-wide, c.y - tail),
                    v(wide, c.y - tail),
                    v(wide * 0.35, c.y + tip),
                    v(-wide * 0.35, c.y + tip),
                ]
            };
            kit.plate(&hand(r * 0.05, r * 0.82, r * 0.16), 0.042, 0.05);
            kit.plate(&hand(r * 0.075, -r * 0.55, 0.0), 0.053, 0.061);
            kit.plate(&disc(c, r * 0.085, 16), 0.025, 0.07);
        });
        let reach = r + f + 0.004;
        if self.hood {
            let curve = |o: f32| -> Vec<Vec2> {
                (0..=n / 2)
                    .map(|i| {
                        let a = PI - PI * i as f32 / (n / 2) as f32;
                        c + Vec2::from_angle(a) * (reach + o)
                    })
                    .collect()
            };
            let section = [
                v(0.0, -SINK),
                v(0.0, self.out * 0.45),
                v(0.05, self.out * 0.55),
                v(0.07, self.out * 0.9),
                v(0.13, self.out),
                v(0.15, -SINK),
            ];
            kit.round(&section, curve, false);
            for s in [-1.0f32, 1.0] {
                let x = s * (reach + 0.075);
                kit.console(x, 0.14, c.y - 0.001, r * 0.8 + 0.1, self.out * 0.8);
            }
            let key = [
                v(-0.07, c.y + reach - 0.03),
                v(0.07, c.y + reach - 0.03),
                v(0.11, c.y + reach + 0.22),
                v(-0.11, c.y + reach + 0.22),
            ];
            kit.plate(&key, -SINK, self.out + 0.02);
        }
        if self.sill {
            kit.returned(&cornice(0.14, 0.14), reach, 0.0, c.y - reach - 0.141);
        }
        kit.done(0.0)
    }
}
