//! Carved stone: cornices on brackets, single consoles and garlands.

use bevy::prelude::*;
use std::f32::consts::TAU;

use super::kit::{Kit, SINK, cornice, disc, steps, v};
use super::{Kind, Piece, part};
use crate::walls::railing::{mitres, sweep};

part! {
    /// The origin is the middle of its foot on the wall face.
    Cornice {
        width: f32 = 4.0, Kind::Metres, 0.5..=40.0, "W", "Length along the wall, with its returns";
        height: f32 = 0.4, Kind::Metres, 0.1..=2.0, "H", "Height of the crowning moulding";
        out: f32 = 0.45, Kind::Metres, 0.08..=2.0, "Out", "How far it stands out";
        frieze: f32 = 0.3, Kind::Metres, 0.0..=1.5, "Frieze", "Height of the plain band under it";
        brackets: f32 = 0.7, Kind::Metres, 0.0..=4.0, "Brackets", "Distance between brackets; 0 for none";
        dentils: bool = true, Kind::Switch, 0.0..=1.0, "Dentils", "A row of small blocks in the bed moulding";
        radius: f32 = 0.0, Kind::Metres, 0.0..=100.0, "Curve", "Radius of the curved wall it stands on; 0 for a straight one";
    }
}

impl Cornice {
    pub(super) fn footprint(&self) -> (Vec<Vec2>, f32) {
        let x = self.width * 0.5;
        let outline = [v(-x, 0.0), v(x, 0.0), v(x, self.out), v(-x, self.out)];
        (outline.to_vec(), self.frieze + self.height)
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
        let (h, fr) = (self.height, self.frieze);
        // The returns are part of the width: a narrow one stands out less.
        let out = self.out.min(self.width * 0.5 - 0.1);
        let half = self.width * 0.5 - out;
        kit.returned(&cornice(h, out), half, 0.0, fr);
        if fr > 0.02 {
            kit.block([-half, half], [0.0, fr], [-SINK, (out * 0.1).min(0.05)]);
        }
        let wide = (h * 0.34).min(half * 0.5);
        let mut at = Vec::new();
        if self.brackets > 0.0 {
            let room = half - wide;
            let bays = (2.0 * room / self.brackets.max(wide * 1.8))
                .round()
                .max(1.0) as usize;
            at = steps(-room, room, bays);
        }
        // Brackets carry the corona.
        let top = fr + h * 0.36;
        let tall = (fr * 0.9 + h * 0.36).max(0.15);
        // With little frieze their feet would lie in the cornice's underside.
        let tall = if (top - tall).abs() < 0.004 {
            top - 0.004
        } else {
            tall
        };
        for &x in &at {
            kit.console(x, wide, top, tall, out * 0.72);
        }
        if self.dentils {
            let size = h * 0.11;
            let n = (2.0 * half / (size * 1.9)).floor().max(1.0) as usize;
            let step = 2.0 * half / n as f32;
            for i in 0..n {
                let x = -half + step * (i as f32 + 0.5);
                if at.iter().any(|c| (c - x).abs() < wide * 0.6 + size) {
                    continue;
                }
                kit.block(
                    [x - size * 0.5, x + size * 0.5],
                    [fr + h * 0.09, fr + h * 0.26],
                    [-SINK, out * 0.42],
                );
            }
        }
        kit.done(self.radius)
    }
}

part! {
    /// A scrolled bracket under a cap. The origin is the middle of its foot
    /// on the wall face.
    Console {
        width: f32 = 0.24, Kind::Metres, 0.05..=1.0, "W", "Width";
        height: f32 = 0.8, Kind::Metres, 0.15..=3.0, "H", "Height";
        out: f32 = 0.35, Kind::Metres, 0.05..=1.5, "Out", "How far it stands out at the top";
        drop: bool = true, Kind::Switch, 0.0..=1.0, "Drop", "Carved fruit hanging under the scroll";
    }
}

impl Console {
    pub(super) fn footprint(&self) -> (Vec<Vec2>, f32) {
        let x = self.width * 0.6;
        let outline = [v(-x, 0.0), v(x, 0.0), v(x, self.out), v(-x, self.out)];
        (outline.to_vec(), self.height)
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
        let (w, h, out) = (self.width, self.height, self.out);
        let cap = h * 0.08;
        let top = h - cap;
        let tall = if self.drop { top * 0.66 } else { top };
        kit.console(0.0, w, top, tall, out);
        kit.returned(&cornice(cap, out * 0.12), w * 0.5 + 0.015, out + 0.008, top);
        kit.block(
            [-w * 0.5 - 0.012, w * 0.5 + 0.012],
            [top + 0.001, h - 0.001],
            [-SINK, out + 0.008],
        );
        if self.drop {
            let room = top - tall;
            let mut y = room * 0.82;
            for (i, size) in [0.42, 0.34, 0.25, 0.15].into_iter().enumerate() {
                let half = Vec3::new(w * size, room * size * 0.5, w * size * 0.55);
                let z = half.z * 0.6 - i as f32 * 0.001;
                kit.lump(Vec3::new(0.0, y, z), half);
                y -= room * size * 0.72;
            }
        }
        kit.done(0.0)
    }
}

part! {
    /// A swag of fruit and leaves between two rosettes. The origin is the
    /// middle of its foot on the wall face.
    Garland {
        width: f32 = 1.8, Kind::Metres, 0.4..=8.0, "W", "Distance between the rosettes";
        drop: f32 = 0.4, Kind::Metres, 0.0..=2.0, "Drop", "How far the middle hangs";
        thick: f32 = 0.22, Kind::Metres, 0.04..=0.5, "Thick", "Thickness of the swag";
        ribbons: bool = true, Kind::Switch, 0.0..=1.0, "Ribbons", "Ribbons hanging from the rosettes";
        radius: f32 = 0.0, Kind::Metres, 0.0..=100.0, "Curve", "Radius of the curved wall it stands on; 0 for a straight one";
    }
}

impl Garland {
    /// How far the middle really hangs: a narrow swag no further than lets
    /// its bottom bend round the thinnest one.
    fn sag(&self) -> f32 {
        self.drop.min((self.width * 0.5).powi(2) / 0.055)
    }

    /// Height of the rosettes over the origin.
    fn top(&self) -> f32 {
        self.sag() + self.thick
    }

    pub(super) fn footprint(&self) -> (Vec<Vec2>, f32) {
        let (x, z) = (self.width * 0.5 + self.thick, self.thick);
        let outline = [v(-x, 0.0), v(x, 0.0), v(x, z), v(-x, z)];
        (outline.to_vec(), self.top() + self.thick)
    }

    pub(super) fn dragged(self, d: Vec2) -> (Self, f32, f32) {
        let part = Self {
            width: d.length(),
            drop: self.drop * d.length() / self.width,
            ..self
        };
        (part, 0.5, (-d.y).atan2(d.x))
    }

    pub(super) fn pieces(&self) -> Vec<Piece> {
        let mut kit = Kit::default();
        let (half, top) = (self.width * 0.5, self.top());
        // No thicker than the bend at the bottom can carry, or it folds.
        let drop = self.sag();
        let bend = half * half / (2.0 * drop.max(0.01));
        let t = self.thick.min(bend * 1.1).max(0.03);
        let length = self.width + drop * 1.6;
        // Even, so that one section is the middle one.
        let count = 2 * (length / (t * 0.8)).round().clamp(4.0, 40.0) as usize;
        // The swag: one body, full in the middle and gathered at intervals.
        let at = |i: usize| {
            let u = -1.0 + 2.0 * i as f32 / count as f32;
            v(u * half, top - drop * (1.0 - u * u))
        };
        let girth = |i: usize| {
            let u = -1.0 + 2.0 * i as f32 / count as f32;
            let swell = [1.0, 0.76][i.min(count - i) % 2];
            t * (0.28 + 0.34 * (1.0 - u * u)) * swell
        };
        let path: Vec<Vec2> = (0..=count).map(at).collect();
        let rings: Vec<Vec<Vec3>> = path
            .iter()
            .zip(mitres(&path, false))
            .enumerate()
            .map(|(i, (&p, m))| {
                let (across, r) = (m.normalize_or_zero(), girth(i));
                (0..8)
                    .map(|k| {
                        let a = TAU * (k as f32 + 0.5) / 8.0;
                        let q = p + across * a.cos() * r;
                        Vec3::new(q.x, q.y, r * 0.55 + a.sin() * r * 0.8)
                    })
                    .collect()
            })
            .collect();
        kit.add(sweep(&rings, false));
        // Fruit on its front, far enough apart not to touch each other.
        let apart = (t / (length / count as f32) * 0.75).ceil().max(1.0) as usize;
        for i in 1..count {
            let from_end = i.min(count - i);
            if !(count / 2 - from_end).is_multiple_of(apart) {
                continue;
            }
            let r = girth(i);
            let step = (count / 2 - from_end) / apart;
            let jog = [0.22, -0.18, 0.03][step % 3] * r;
            let c = at(i);
            kit.lump(
                Vec3::new(c.x, c.y + jog, r * 1.17),
                Vec3::new(r * 0.66, r * 0.7, r * 0.6),
            );
            // Smaller fruit and leaves crowding the top and bottom.
            for (side, size) in [(1.0f32, 0.5), (-1.0, 0.44)] {
                let high = side * r * (0.82 + 0.06 * (step % 2) as f32);
                kit.lump(
                    Vec3::new(c.x, c.y + high, r * (0.72 + 0.05 * side)),
                    Vec3::new(r * size * 1.1, r * size, r * size * 0.9),
                );
            }
        }
        for s in [-1.0f32, 1.0] {
            let c = v(s * half, top);
            kit.plate(&disc(c, t * 0.62, 16), -SINK, t * 0.55);
            kit.plate(&disc(c, t * 0.34, 12), t * 0.5, t * 0.82);
            if self.ribbons {
                let low = (top - drop - t * 0.9).max(0.0);
                let path: Vec<Vec2> = (0..=10)
                    .map(|k| {
                        let f = k as f32 / 10.0;
                        // A short ribbon sways less, or it folds over.
                        let sway = (f * 9.0).sin() * (t * 0.22).min((top - low) * 0.06);
                        v(s * (half + t * 0.2 * f + sway), top - (top - low) * f)
                    })
                    .collect();
                kit.bar(&path, t * 0.3, t * 0.14, |p, o| {
                    Vec3::new(p.x, p.y, t * 0.2 + o)
                });
            }
        }
        kit.done(self.radius)
    }
}
