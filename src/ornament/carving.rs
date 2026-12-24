//! Carved stone: cornices on brackets, single consoles and garlands.

use bevy::prelude::*;
use std::f32::consts::{PI, TAU};

use super::kit::{Kit, SINK, cornice, course, steps, v};
use super::{Kind, Piece, part};
use crate::walls::railing::{mitres, sweep};

part! {
    /// The origin is the middle of its foot on the wall face.
    Cornice {
        width: f32 = 3.0, Kind::Metres, 0.5..=40.0, "W", "Length along the wall, with its returns";
        height: f32 = 0.36, Kind::Metres, 0.1..=2.0, "H", "Height of the crowning moulding";
        out: f32 = 0.36, Kind::Metres, 0.08..=2.0, "Out", "How far it stands out";
        frieze: f32 = 0.28, Kind::Metres, 0.0..=1.5, "Frieze", "Height of the plain band under it";
        brackets: f32 = 0.55, Kind::Metres, 0.0..=4.0, "Brackets", "Distance between brackets; 0 for none";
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
        let ground = (out * 0.1).min(0.05);
        if fr > 0.02 {
            kit.block([-half, half], [0.0, fr], [-SINK, ground]);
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
        // Brackets carry the corona, a hair inside it.
        let top = fr + h * 0.425;
        let tall = (fr * 0.86 + h * 0.42).max(0.15);
        // With little frieze their feet would lie in the cornice's underside.
        let tall = if (top - tall).abs() < 0.004 {
            top - 0.004
        } else {
            tall
        };
        // Nor may their necks end level with a face of the bed moulding.
        let level = |tall: f32| {
            let neck = top - tall * 0.07;
            [fr, fr + h * 0.16, fr + h * 0.3]
                .iter()
                .any(|y| (neck - y).abs() < 0.002)
        };
        let tall = if level(tall) {
            tall * 0.94 - 0.03
        } else {
            tall
        };
        // Of a great many each is plainer.
        let fine = at.len() <= 14 && tall > 0.2;
        for &x in &at {
            kit.console(x, wide, top, tall, out * 0.7, fine);
        }
        if fr > 0.12 {
            // A bead along the foot, and a flower between two brackets.
            let bead = (fr * 0.14).min(0.05);
            kit.returned(&course(bead, ground + bead * 0.7), half, 0.0, 0.002);
            for w in at.windows(2) {
                let r = ((w[1] - w[0] - wide * 1.4) * 0.36).min((fr - bead) * 0.34);
                if r > 0.03 && fine {
                    let c = v((w[0] + w[1]) * 0.5, bead + (fr - bead) * 0.52);
                    let from = kit.len();
                    kit.rosette(c, r, r * 0.55, 8);
                    kit.shift(from, Vec3::Z * ground);
                }
            }
        }
        let clear = |x: f32, r: f32| at.iter().all(|c| (c - x).abs() > wide * 0.56 + r);
        if self.dentils {
            let size = h * 0.105;
            let n = (2.0 * half / (size * 1.75)).floor().max(1.0) as usize;
            let step = 2.0 * half / n as f32;
            let eggs = n <= 90 && h > 0.2;
            for i in 0..n {
                let x = -half + step * (i as f32 + 0.5);
                if !clear(x, size * 0.5) {
                    continue;
                }
                kit.block(
                    [x - size * 0.5, x + size * 0.5],
                    [fr + h * 0.175, fr + h * 0.29],
                    [-SINK, out * 0.36],
                );
                if eggs {
                    let c = Vec3::new(x, fr + h * 0.35, out * 0.362);
                    kit.bead(c, Vec3::new(size * 0.42, h * 0.047, out * 0.05));
                }
            }
        }
        kit.done(self.radius)
    }
}

part! {
    /// A scrolled bracket under a cap. The origin is the middle of its foot
    /// on the wall face.
    Console {
        width: f32 = 0.2, Kind::Metres, 0.05..=1.0, "W", "Width";
        height: f32 = 0.62, Kind::Metres, 0.15..=3.0, "H", "Height";
        out: f32 = 0.28, Kind::Metres, 0.05..=1.5, "Out", "How far it stands out at the top";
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
        let cap = h * 0.12;
        let top = h - cap;
        let tall = if self.drop { top * 0.72 } else { top };
        kit.console(0.0, w, top, tall, out, true);
        // A moulded cap, returned to the wall on both sides.
        let over = out * 0.16;
        kit.returned(&cornice(cap, over), w * 0.55, out, top);
        kit.block(
            [-w * 0.55 - over * 0.05, w * 0.55 + over * 0.05],
            [top + 0.001, h - 0.001],
            [-SINK, out + over * 0.05],
        );
        if self.drop {
            // Bellflowers one out of the other, and a berry at the end.
            let room = top - tall;
            let mut y = room * 1.06;
            for (i, size) in [0.44, 0.36, 0.28].into_iter().enumerate() {
                let long = room * size;
                let z = w * (0.1 - 0.02 * i as f32);
                for (k, (lean, thick)) in [(-0.62f32, 0.0), (0.62, 0.0), (0.0, 1.0)]
                    .into_iter()
                    .enumerate()
                {
                    // Roots of leaves in one plane would flicker.
                    let y = y - k as f32 * 0.0008;
                    let spine: Vec<Vec3> = (0..=6)
                        .map(|k| {
                            let t = k as f32 / 6.0;
                            let swell = (PI * (0.15 + 0.8 * t)).sin();
                            Vec3::new(
                                lean * w * size * 0.62 * t,
                                y - long * t * (1.0 - 0.12 * lean.abs()),
                                z * (0.5 + 0.35 * thick) + w * 0.16 * swell,
                            )
                        })
                        .collect();
                    let across = Vec3::new(1.0, lean * 0.45, 0.0).normalize();
                    kit.leaf(&spine, across, w * size * 0.86, 1);
                }
                y -= long * 0.72;
            }
            let r = (room * 0.09).min(w * 0.16);
            kit.lump(Vec3::new(0.0, r * 1.05, w * 0.09), Vec3::splat(r));
        }
        kit.done(0.0)
    }
}

part! {
    /// A swag of fruit and leaves between two rosettes. The origin is the
    /// middle of its foot on the wall face.
    Garland {
        width: f32 = 1.4, Kind::Metres, 0.4..=8.0, "W", "Distance between the rosettes";
        drop: f32 = 0.3, Kind::Metres, 0.0..=2.0, "Drop", "How far the middle hangs";
        thick: f32 = 0.18, Kind::Metres, 0.04..=0.5, "Thick", "Thickness of the swag";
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
        // The swag: one body, full in the middle, under leaves and fruit.
        let at = |i: usize| {
            let u = -1.0 + 2.0 * i as f32 / count as f32;
            v(u * half, top - drop * (1.0 - u * u))
        };
        let girth = |i: usize| {
            let u = -1.0 + 2.0 * i as f32 / count as f32;
            t * (0.2 + 0.28 * (1.0 - u * u))
        };
        let path: Vec<Vec2> = (0..=count).map(at).collect();
        let across = mitres(&path, false);
        let rings: Vec<Vec<Vec3>> = path
            .iter()
            .zip(&across)
            .enumerate()
            .map(|(i, (&p, m))| {
                let (across, r) = (m.normalize_or_zero(), girth(i));
                (0..12)
                    .map(|k| {
                        let a = TAU * (k as f32 + 0.5) / 12.0;
                        let q = p + across * a.cos() * r;
                        Vec3::new(q.x, q.y, r * 0.55 + a.sin() * r * 0.8)
                    })
                    .collect()
            })
            .collect();
        kit.add(sweep(&rings, false));
        // Leaves lie over it like tiles, from both ends toward the middle.
        let step = length / count as f32;
        // A thin one is a plain cord.
        let carved = t > 0.07;
        for i in 1..count {
            if i == count / 2 || !carved {
                continue;
            }
            let toward = if i < count / 2 { 1.0f32 } else { -1.0 };
            let (p, r) = (at(i), girth(i));
            let side = across[i].normalize_or_zero();
            let along = -side.perp() * toward;
            let long = (step * 1.9).max(r * 1.2);
            // Both halves are laid alike: each leaf has its mirror image.
            for lean in [-1.0f32, 0.0, 1.0] {
                // Each root in a plane of its own.
                let p = p + along * ((lean + toward * 0.25) * 0.0015);
                let spine: Vec<Vec3> = (0..=6)
                    .map(|k| {
                        let f = k as f32 / 6.0;
                        let q =
                            p + along * (long * (f - 0.35)) + side * (lean * r * (0.62 + 0.5 * f));
                        let rise = 1.28 - 0.5 * lean.abs() + 0.26 * (PI * (0.1 + 0.8 * f)).sin();
                        q.extend(r * rise + (i % 4) as f32 * 0.0011)
                    })
                    .collect();
                let flat = side * toward;
                let tilt = Vec3::new(flat.x, flat.y, -0.55 * lean * toward).normalize();
                kit.leaf(&spine, tilt, r * 1.15, 1);
            }
        }
        // Fruit on its front, far enough apart not to touch each other.
        let apart = (t * 1.15 / step).ceil().max(2.0) as usize;
        for i in 1..count {
            let from_end = i.min(count - i);
            if !(count / 2 - from_end).is_multiple_of(apart) {
                continue;
            }
            let (c, r) = (at(i), girth(i));
            let middle = i == count / 2;
            let big = r * if middle { 0.6 } else { 0.42 };
            kit.lump(Vec3::new(c.x, c.y, r * 1.5), Vec3::splat(big));
            let near = big * 0.72;
            for s in [-1.0f32, 1.0] {
                if middle {
                    kit.lump(
                        Vec3::new(c.x + s * big * 1.2, c.y + near * 0.5, r * 1.36),
                        Vec3::splat(near),
                    );
                }
                kit.lump(
                    Vec3::new(c.x, c.y + s * (big + near * 0.55), r * 1.3),
                    Vec3::splat(near * 0.9),
                );
            }
        }
        for s in [-1.0f32, 1.0] {
            kit.rosette(v(s * half, top), t * 0.62, t * 0.62, 6);
            if !self.ribbons {
                continue;
            }
            // Two tails of ribbon from under each flower, one longer.
            for (k, (lean, long)) in [(0.16f32, 1.0f32), (0.52, 0.68)].into_iter().enumerate() {
                let low = (top - drop - t * 0.9).max(0.0);
                let fall = (top - low) * long;
                let wide = t * 0.26;
                // A short ribbon sways less, or it folds over.
                let sway = (t * 0.16).min(fall * 0.045);
                let line: Vec<Vec2> = (0..=18)
                    .map(|k| {
                        let f = k as f32 / 18.0;
                        let x = half + t * lean * f + (f * 8.5).sin() * sway;
                        v(s * x, top - fall * f)
                    })
                    .collect();
                let depth = t * (0.16 + 0.07 * k as f32);
                let ripple = sway * 0.8;
                kit.bar(&line, wide, t * 0.05, |p, o| {
                    let f = (top - p.y) / fall.max(1e-3);
                    Vec3::new(p.x, p.y, depth + ripple * (f * 10.0).sin() + o)
                });
            }
        }
        kit.done(self.radius)
    }
}
