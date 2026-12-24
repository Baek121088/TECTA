//! What stands against the sky: chimneys with their pots, and the clock in
//! its stone hood.

use bevy::prelude::*;
use std::f32::consts::{FRAC_PI_2, PI, TAU};

use super::kit::{Kit, SINK, cornice, disc, v};
use super::{Kind, PLAIN, Piece, part};

part! {
    /// The origin is the middle of its foot.
    ChimneyStack {
        width: f32 = 0.9, Kind::Metres, 0.3..=5.0, "W", "Width of the stack";
        depth: f32 = 0.5, Kind::Metres, 0.25..=2.0, "D", "Depth of the stack";
        height: f32 = 1.3, Kind::Metres, 0.4..=10.0, "H", "Height to the top of the cap";
        band: bool = true, Kind::Switch, 0.0..=1.0, "Band", "A projecting course under the cap";
        pots: u32 = 2, Kind::Count, 0..=16, "Pots", "Chimney pots; assign their material as Secondary";
        pot: f32 = 0.42, Kind::Metres, 0.15..=1.5, "Pot", "Height of a pot";
        sides: u32 = 20, Kind::Count, 6..=24, "Sides", "Flats round a pot";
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
        let half = v(x, z);
        kit.block([-x, x], [0.0, h - 0.05], [-z, z]);
        // A plinth that sheds water, strips up the corners, and a cap of
        // three courses under a sloped bed for the pots.
        let foot = (h * 0.12).min(0.16);
        kit.belt(
            &[
                v(-0.02, 0.0015),
                v(0.035, 0.0015),
                v(0.035, foot * 0.7),
                v(0.004, foot),
                v(-0.02, foot),
            ],
            half,
        );
        let neck = h - 0.34;
        let strip = (x.min(z) * 0.36).min(0.13);
        if neck > foot + 0.12 {
            for a in [-1.0f32, 1.0] {
                for b in [-1.0f32, 1.0] {
                    let (p, q) = (a * (x - strip), a * (x + 0.012));
                    let (r, s) = (b * (z - strip), b * (z + 0.012));
                    kit.block(
                        [p.min(q), p.max(q)],
                        [foot * 0.6, neck],
                        [r.min(s), r.max(s)],
                    );
                }
            }
        }
        let roll = |kit: &mut Kit, y: f32, r: f32, out: f32| {
            let mut round = vec![v(-0.02, y - r)];
            round.extend((0..=8).map(|i| {
                let (sin, cos) = (PI * (i as f32 / 8.0 - 0.5)).sin_cos();
                v(out + r * cos, y + r * sin)
            }));
            round.push(v(-0.02, y + r));
            kit.belt(&round, half);
        };
        if self.band && h > 0.9 {
            roll(&mut kit, neck - 0.12, 0.022, 0.02);
        }
        roll(&mut kit, neck + 0.01, 0.016, 0.014);
        // The cap spreads in a hollow curve under a plain slab.
        let mut cap = vec![v(-0.02, neck + 0.03), v(0.016, neck + 0.03)];
        cap.extend((1..=7).map(|i| {
            let (sin, cos) = (FRAC_PI_2 * i as f32 / 7.0).sin_cos();
            v(0.016 + 0.075 * (1.0 - cos), neck + 0.03 + 0.09 * sin)
        }));
        cap.extend([
            v(0.105, neck + 0.12),
            v(0.105, h - 0.115),
            v(0.095, h - 0.105),
            v(0.06, h - 0.105),
            v(0.06, h - 0.06),
            v(0.045, h - 0.045),
            v(-0.02, h),
        ]);
        kit.belt(&cap, half);
        kit.block(
            [-x + 0.012, x - 0.012],
            [h - 0.06, h - 0.002],
            [-z + 0.012, z - 0.012],
        );
        let n = self.pots;
        if n > 0 {
            let each = self.width / n as f32;
            let r = 0.15f32.min(each * 0.4).min(z * 0.7);
            // Small ones have fewer sides and rings.
            let most = ((TAU * r / 0.012) as usize / 4 * 4).max(8);
            let sides = (self.sides as usize).next_multiple_of(4).min(most);
            let tall = self.pot;
            kit.tinted(CLAY, |kit| {
                for i in 0..n {
                    let at = -x + each * (i as f32 + 0.5);
                    // A hollow, tapering pot: a splayed foot, two rings and a
                    // rolled rim.
                    let shape = [
                        (1.0, -0.02),
                        (1.0, 0.05),
                        (0.93, 0.08),
                        (0.86, 0.14),
                        (0.83, 0.34),
                        (0.8, 0.6),
                        (0.86, 0.615),
                        (0.86, 0.645),
                        (0.78, 0.66),
                        (0.75, 0.82),
                        (0.79, 0.86),
                        (0.9, 0.885),
                        (0.97, 0.92),
                        (0.97, 0.965),
                        (0.9, 1.0),
                        (0.66, 1.0),
                        (0.6, 0.96),
                        (0.6, 0.05),
                    ]
                    .map(|(a, b)| v(a * r, h + b * tall));
                    let mut shape = shape.to_vec();
                    if tall < 0.2 || r < 0.05 {
                        shape = [0, 4, 11, 14, 15, 17].map(|i| shape[i]).to_vec();
                    }
                    let start = kit.len();
                    kit.ring(&shape, sides);
                    // A dark bottom, or the roof would show through.
                    let floor = [v(0.62 * r, h + 0.1 * tall), v(0.62 * r, h + 0.3 * tall)];
                    let old = kit.tint([0.02, 0.018, 0.016, 1.0]);
                    kit.lathe(0.0, 0.0, &floor, sides);
                    kit.tint_back(old);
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
        dial: f32 = 0.8, Kind::Metres, 0.3..=5.0, "Dial", "Diameter of the dial";
        frame: f32 = 0.16, Kind::Metres, 0.05..=0.8, "Surround", "Width of the stone ring";
        hood: bool = true, Kind::Switch, 0.0..=1.0, "Hood", "A curved cornice over it on scrolled brackets";
        sill: bool = true, Kind::Switch, 0.0..=1.0, "Sill", "A moulded shelf under it";
        out: f32 = 0.24, Kind::Metres, 0.1..=1.0, "Out", "How far the hood stands out";
        detail: u32 = 16, Kind::Count, 6..=32, "Detail", "How finely circles are cut";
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
        // The ring: a cove by the dial, a string of beads and a bold roll.
        let deep = 0.14f32.min(f * 0.8);
        let mut ring = vec![v(0.0, -SINK), v(0.0, deep * 0.3)];
        ring.extend((1..=5).map(|i| {
            let (sin, cos) = (FRAC_PI_2 * i as f32 / 5.0).sin_cos();
            v(f * 0.3 * (1.0 - cos), deep * (0.3 + 0.3 * sin))
        }));
        ring.extend([v(f * 0.5, deep * 0.6), v(f * 0.52, deep * 0.72)]);
        ring.extend((0..=8).map(|i| {
            let (sin, cos) = (PI * i as f32 / 8.0).sin_cos();
            v(f * (0.76 - 0.2 * cos), deep * (0.72 + 0.28 * sin))
        }));
        ring.extend([v(f, deep * 0.72), v(f, -SINK)]);
        kit.round(&ring, |o| disc(c, r + o, n), true);
        let bead = f * 0.07;
        let beads = ((TAU * (r + f * 0.4) / (bead * 2.5)) as usize / 4 * 4).clamp(8, 96);
        for i in 0..beads {
            let d = Vec2::from_angle(TAU * (i as f32 + 0.5) / beads as f32);
            let p = c + d * (r + f * 0.4);
            kit.bead(p.extend(deep * 0.6), Vec3::splat(bead));
        }
        kit.tinted(PLAIN, |kit| kit.plate(&disc(c, r - 0.002, n), -SINK, 0.03));
        kit.tinted(BLACK, |kit| {
            // Batons at the hours, two at twelve, and a track of minutes.
            let baton = |kit: &mut Kit, along: Vec2, aside: f32, from: f32, to: f32, wide: f32| {
                let across = along.perp();
                let (a, b) = (
                    c + along * r * from + across * aside * r,
                    c + along * r * to + across * aside * r,
                );
                let w = across * wide * r;
                kit.plate(&[a - w * 0.72, b - w, b + w, a + w * 0.72], 0.02, 0.036);
            };
            for i in 0..12 {
                let along = Vec2::from_angle(TAU * i as f32 / 12.0 + FRAC_PI_2);
                match i {
                    0 => {
                        for s in [-1.0f32, 1.0] {
                            baton(kit, along, s * 0.042, 0.6, 0.82, 0.024);
                        }
                    }
                    _ if i % 3 == 0 => baton(kit, along, 0.0, 0.6, 0.82, 0.034),
                    _ => baton(kit, along, 0.0, 0.66, 0.82, 0.02),
                }
            }
            if r > 0.2 {
                for i in (0..60).filter(|i| i % 5 != 0) {
                    let along = Vec2::from_angle(TAU * i as f32 / 60.0 + FRAC_PI_2);
                    baton(kit, along, 0.0, 0.875, 0.93, 0.006);
                }
            }
            for at in [0.86, 0.945] {
                let w = 0.006 * r;
                let line = [v(-w, 0.02), v(w, 0.02), v(w, 0.034), v(-w, 0.034)];
                kit.round(&line, |o| disc(c, r * at + o, n), true);
            }
            // Six o'clock: the hands stay alike left and right. Each is a
            // blade that swells into a leaf near its tip.
            let hand = |up: f32, long: f32, tail: f32, wide: f32| -> Vec<Vec2> {
                let half = [
                    (-tail, 0.55),
                    (0.0, 0.7),
                    (0.55, 0.42),
                    (0.66, 1.0),
                    (0.76, 0.8),
                    (0.86, 0.3),
                    (1.0, 0.06),
                ];
                let right = half
                    .iter()
                    .map(|&(a, b)| v(b * wide * r, c.y + up * a * long * r));
                let left = half
                    .iter()
                    .rev()
                    .map(|&(a, b)| v(-b * wide * r, c.y + up * a * long * r));
                right.chain(left).collect()
            };
            kit.plate(&hand(1.0, 0.84, 0.2, 0.05), 0.044, 0.052);
            kit.plate(&hand(-1.0, 0.56, 0.0, 0.075), 0.055, 0.063);
            kit.lathe_out(
                c,
                &[v(r * 0.075, 0.025), v(r * 0.075, 0.066), v(r * 0.04, 0.078)],
                20,
            );
        });
        let reach = r + f + 0.004;
        if self.hood {
            let arc = |o: f32| -> Vec<Vec2> {
                (0..=n / 2)
                    .map(|i| {
                        let a = PI - PI * i as f32 / (n / 2) as f32;
                        c + Vec2::from_angle(a) * (reach + o)
                    })
                    .collect()
            };
            let out = self.out;
            let mut section = vec![v(0.0, -SINK), v(0.0, out * 0.4)];
            section.extend((1..=5).map(|i| {
                let (sin, cos) = (FRAC_PI_2 * i as f32 / 5.0).sin_cos();
                v(0.05 * (1.0 - cos), out * (0.4 + 0.3 * sin))
            }));
            section.extend([v(0.052, out * 0.88), v(0.095, out * 0.88)]);
            section.extend((1..=5).map(|i| {
                let t = i as f32 / 5.0;
                v(
                    0.095 + 0.04 * t,
                    out * (0.88 + 0.12 * t * t * (3.0 - 2.0 * t)),
                )
            }));
            section.extend([v(0.15, out), v(0.165, -SINK)]);
            kit.round(&section, arc, false);
            for s in [-1.0f32, 1.0] {
                let x = s * (reach + 0.0825);
                kit.console(x, 0.13, c.y - 0.001, r * 0.8 + 0.1, out * 0.86, true);
            }
            // The keystone: a wedge with a leaf up its face.
            let (low, high) = (c.y + reach - 0.03, c.y + reach + 0.2);
            let key = [v(-0.065, low), v(0.065, low), v(0.1, high), v(-0.1, high)];
            kit.plate(&key, -SINK, out + 0.02);
            let spine: Vec<Vec3> = (0..=16)
                .map(|i| {
                    let t = i as f32 / 16.0;
                    let y = high - 0.012 - (high - low - 0.02) * t;
                    Vec3::new(0.0, y, out + 0.022 + 0.05 * t.powi(3))
                })
                .collect();
            kit.leaf(&spine, Vec3::X, 0.13, 4);
        }
        if self.sill {
            kit.returned(&cornice(0.14, 0.14), reach, 0.0, c.y - reach - 0.141);
        }
        kit.done(0.0)
    }
}
