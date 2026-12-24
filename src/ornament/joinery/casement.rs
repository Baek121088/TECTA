//! The tall casement window of a European town house: a pair of glazed
//! leaves under a fanlight, set back in a moulded stone surround with a
//! cornice on scrolled consoles, a weathered sill and an iron guard.

use bevy::prelude::*;
use std::f32::consts::{FRAC_PI_2, PI, TAU};

use super::make::{End, Maker, Profile, Stuff, chance, cyma, quarter, v};
use crate::ornament::{Kind, Value, part};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hood {
    Plain,
    Cornice,
    Consoles,
}

impl Value for Hood {
    fn number(self) -> f32 {
        match self {
            Self::Plain => 0.0,
            Self::Cornice => 1.0,
            Self::Consoles => 2.0,
        }
    }
    fn of(number: f32) -> Self {
        match number.round() as i32 {
            ..=0 => Self::Plain,
            1 => Self::Cornice,
            _ => Self::Consoles,
        }
    }
}

const HOODS: &[&str] = &["No cornice", "Cornice", "Cornice on consoles"];

part! {
    /// Fits the opening it stands in: panes, stones and mouldings are
    /// divided anew for every size.
    Casement {
        surround: f32 = 0.17, Kind::Metres, 0.0..=0.4, "Surround", "Width of the moulded stone round the opening; 0 for none";
        hood: Hood = Hood::Consoles, Kind::Choice(HOODS), 0.0..=2.0, "", "What crowns the window";
        sill: bool = true, Kind::Switch, 0.0..=1.0, "Sill", "A projecting stone sill";
        inset: f32 = 0.11, Kind::Metres, 0.02..=0.5, "Set back", "How far the window stands back from the face of the wall";
        fanlight: f32 = 0.26, Kind::Ratio, 0.0..=0.5, "Fanlight", "Part of the height above the transom; 0 for none";
        pane: f32 = 0.42, Kind::Metres, 0.15..=3.0, "Panes", "Height of the panes, about";
        guard: f32 = 0.4, Kind::Metres, 0.0..=1.2, "Guard", "Height of the wrought iron guard; 0 for none";
        curtain: f32 = 0.6, Kind::Ratio, 0.0..=1.0, "Curtains", "How far the curtains are drawn; 0 for none";
    }
}

/// How far the stone of the surround lines the reveal.
const LINING: f32 = 0.02;
const SINK: f32 = 0.03;

/// A cornice's section, `out` past the face it stands on and `up`; its back
/// lies `back` behind that face.
pub(super) fn cornice(tall: f32, out: f32, back: f32) -> Vec<Vec2> {
    let (h, o) = (tall / 0.17, out / 0.17);
    let p = |x: f32, y: f32| v(x * o, y * h);
    let mut line = vec![v(-back, 0.0), p(0.0, 0.0), p(0.007, 0.0), p(0.007, 0.01)];
    line.extend(cyma(p(0.009, 0.01), p(0.024, 0.03), true, 5));
    line.extend([
        p(0.028, 0.03),
        p(0.028, 0.072),
        p(0.052, 0.072),
        p(0.052, 0.077),
    ]);
    line.extend(quarter(p(0.052, 0.077), p(0.07, 0.092), true, 5));
    line.extend([
        p(0.074, 0.092),
        p(0.112, 0.092),
        // The drip under the corona.
        p(0.112, 0.098),
        p(0.12, 0.098),
        p(0.12, 0.09),
        p(0.13, 0.09),
        p(0.13, 0.124),
        p(0.135, 0.124),
        p(0.135, 0.129),
    ]);
    line.extend(cyma(p(0.136, 0.129), p(0.166, 0.158), true, 6));
    line.extend([p(0.17, 0.158), p(0.17, 0.168), v(-back, tall * 1.12)]);
    line
}

/// A scroll in iron: a C rolled up at both ends, one metre tall, its back
/// to the left.
fn scroll() -> Vec<Vec2> {
    const N: usize = 480;
    let (body, roll) = (2.3, TAU * 1.9);
    let mut angle = FRAC_PI_2 + (body + roll) * 0.5;
    let mut at = Vec2::ZERO;
    let mut turned = 0.0;
    let mut line = vec![at];
    for i in 0..N {
        let u = (2.0 * (i as f32 + 0.5) / N as f32 - 1.0).abs();
        let step = (body + roll * 5.0 * u.powi(4)) / N as f32;
        angle -= step * 0.5;
        at += Vec2::from_angle(angle) / N as f32;
        angle -= step * 0.5;
        // As many points as the curve is tight.
        turned += step;
        if turned > 0.17 || i + 1 == N {
            turned = 0.0;
            line.push(at);
        }
    }
    let (min, max) = line
        .iter()
        .fold((Vec2::MAX, Vec2::MIN), |(a, b), p| (a.min(*p), b.max(*p)));
    let tall = max.y - min.y;
    line.iter()
        .map(|p| v(p.x - min.x, p.y - (min.y + max.y) * 0.5) / tall)
        .collect()
}

/// Sizes everything is set out from. The origin is the middle of the foot of
/// the opening, on the face of the wall.
struct Work<'a> {
    kit: &'a mut Maker,
    wide: f32,
    tall: f32,
    deep: f32,
    /// How far the stone reaches into the wall behind its face, which lies
    /// over what clads the wall.
    sink: f32,
}

impl Casement {
    pub(super) fn cut(&self, _: Vec2, _: &mut crate::walls::openings::Opening) {}

    /// `size` of the opening in a wall `deep` thick, whose cladding stands
    /// out by `cover`; `swing` opens the leaves, in degrees (inwards if
    /// negative).
    pub(super) fn build(&self, kit: &mut Maker, size: Vec2, [deep, cover]: [f32; 2], swing: f32) {
        let mut w = Work {
            kit,
            wide: size.x,
            tall: size.y,
            deep,
            sink: SINK + cover,
        };
        let inset = self.inset.min(deep - 0.1).max(0.015);
        let lining = if self.surround > 0.02 { LINING } else { 0.0 };
        // The mason's work stands in front of the cladding, the joiner's
        // where it would be without.
        w.kit.place.translation.z = cover;
        if lining > 0.0 {
            w.surround(self.surround, inset + cover);
            if self.hood != Hood::Plain {
                w.hood(self.surround, self.hood == Hood::Consoles);
            }
        }
        if self.sill {
            w.sill(self.surround, inset + cover, self.hood == Hood::Consoles);
        }
        w.kit.place = Transform::default();
        let foot = if self.sill { 0.03 } else { 0.0 };
        w.joinery(self, lining, foot, inset, swing);
        if self.guard > 0.1 && self.guard < size.y * 0.7 {
            w.guard(self.guard, lining, foot, inset);
        }
        if self.curtain > 0.02 && swing.abs() < 5.0 {
            w.curtains(self.curtain, lining, inset);
        }
    }
}

/// Only the glazed leaves in their frame, for an opening that others trim;
/// all of it lies behind `inset`.
pub(super) fn leaves(kit: &mut Maker, size: Vec2, inset: f32, fanlight: f32, pane: f32) {
    let set = Casement {
        fanlight,
        pane,
        ..default()
    };
    Work {
        kit,
        wide: size.x,
        tall: size.y,
        deep: 0.3,
        sink: SINK,
    }
    .joinery(&set, 0.0, 0.0, inset, 0.0);
}

impl Work<'_> {
    fn surround(&mut self, wide: f32, inset: f32) {
        let (h, top) = (self.wide * 0.5, self.tall);
        let k = wide / 0.17;
        let deep = inset + 0.02;
        // Out from the opening's edge, and out of the wall.
        let mut line = vec![v(-LINING, -deep), v(-LINING, 0.012)];
        line.extend(quarter(
            v(-LINING, 0.012),
            v(-LINING + 0.01, 0.022),
            true,
            4,
        ));
        line.extend([v(0.05 * k, 0.022), v(0.05 * k, 0.026)]);
        // A bead between the two flat bands.
        let bead = v(0.057 * k, 0.026);
        line.extend((0..=8).map(|i| {
            let (s, c) = (PI * i as f32 / 8.0).sin_cos();
            bead + v(-0.006 * c, 0.007 * s)
        }));
        line.extend([v(0.064 * k, 0.03), v(0.112 * k, 0.03), v(0.112 * k, 0.034)]);
        line.extend(cyma(v(0.114 * k, 0.034), v(0.144 * k, 0.056), true, 6));
        line.extend([
            v(0.148 * k, 0.058),
            v(0.17 * k, 0.058),
            v(0.17 * k, -self.sink),
            v(0.004, -self.sink),
            v(0.004, -deep),
        ]);
        let profile = Profile::new(&line, 0.0022);
        // What shows at the bottom of the joints.
        let core = Profile::new(
            &[
                v(-LINING + 0.006, -deep),
                v(-LINING + 0.006, 0.014),
                v(0.105 * k, 0.021),
                v(0.148 * k, 0.046),
                v(0.17 * k - 0.007, 0.046),
                v(0.17 * k - 0.007, -self.sink),
                v(0.004, -self.sink),
                v(0.004, -deep),
            ],
            0.0,
        );
        const JOINT: f32 = 0.0015;
        const EASE: f32 = 0.0035;
        let head = top - LINING - 0.012;
        let stones = ((head / 0.42).round() as usize).max(1);
        for s in [-1.0f32, 1.0] {
            let x = s * h;
            let axes = [Vec3::X * s, Vec3::Z];
            for i in 0..stones {
                let y = |i: usize| head * i as f32 / stones as f32;
                self.kit.run(
                    Stuff::Stone,
                    &profile,
                    [
                        Vec3::new(x, y(i) + JOINT, 0.0),
                        Vec3::new(x, y(i + 1) - JOINT, 0.0),
                    ],
                    axes,
                    [End::Eased(EASE); 2],
                );
            }
            self.kit.run(
                Stuff::Stone,
                &core,
                [Vec3::new(x, 0.004, 0.0), Vec3::new(x, top, 0.0)],
                axes,
                [End::Cut, End::Mitre(1.0)],
            );
        }
        // The lintel: end stones that turn the corner, and more between them
        // over a wide opening.
        let n = ((self.wide / 0.75).round() as usize).max(1) | 1;
        let cut = |i: usize| -h + self.wide * i as f32 / n as f32;
        for i in 0..n {
            let (first, last) = (i == 0, i + 1 == n);
            let mut path = Vec::new();
            let mut out = Vec::new();
            if first {
                path.push(Vec3::new(-h, head + JOINT, 0.0));
                out.push(Vec3::NEG_X);
            }
            let x = |x: f32, corner: bool, side: f32| {
                Vec3::new(if corner { x } else { x + side * JOINT }, top, 0.0)
            };
            path.push(x(cut(i), first, 1.0));
            out.push(Vec3::Y);
            path.push(x(cut(i + 1), last, -1.0));
            if last {
                path.push(Vec3::new(h, head + JOINT, 0.0));
                out.push(Vec3::X);
            }
            self.kit.follow(
                Stuff::Stone,
                &profile,
                &path,
                &out,
                Vec3::Z,
                [End::Eased(EASE); 2],
            );
        }
        self.kit.run(
            Stuff::Stone,
            &core,
            [Vec3::new(-h, top, 0.0), Vec3::new(h, top, 0.0)],
            [Vec3::Y, Vec3::Z],
            [End::Mitre(1.0); 2],
        );
    }

    fn hood(&mut self, surround: f32, consoles: bool) {
        let half = self.wide * 0.5 + surround;
        let foot = self.tall + surround;
        let frieze = 0.13;
        self.kit.block(
            Stuff::Stone,
            Vec3::new(-half, foot + 0.001, -self.sink),
            Vec3::new(half, foot + frieze, 0.03),
            0.003,
        );
        // A sunk panel's raised field on the frieze.
        self.kit.block(
            Stuff::Stone,
            Vec3::new(-half + 0.05, foot + 0.03, 0.02),
            Vec3::new(half - 0.05, foot + frieze - 0.03, 0.036),
            0.005,
        );
        let y = foot + frieze;
        let (reach, face) = if consoles {
            for s in [-1.0f32, 1.0] {
                let x = s * (half + 0.062);
                // The strip of wall stone the console stands on.
                self.kit.block(
                    Stuff::Stone,
                    Vec3::new(x - 0.058, y - 0.4, -self.sink),
                    Vec3::new(x + 0.058, y, 0.016),
                    0.003,
                );
                self.console(x, y, 0.1, 0.33, 0.135);
            }
            (half + 0.12, 0.07)
        } else {
            (half, 0.03)
        };
        let (tall, out) = (0.15, 0.15);
        let back = face + self.sink;
        let path = [
            Vec3::new(-reach, y, -self.sink),
            Vec3::new(-reach, y, face),
            Vec3::new(reach, y, face),
            Vec3::new(reach, y, -self.sink),
        ];
        self.kit.follow(
            Stuff::Stone,
            &Profile::new(&cornice(tall, out, back), 0.002),
            &path,
            &[Vec3::NEG_X, Vec3::Z, Vec3::X],
            Vec3::Y,
            [End::Cut; 2],
        );
        // Dentils on the flat band under the corona.
        let (k, o) = (tall / 0.17, out / 0.17);
        let (low, high) = (y + 0.033 * k, y + 0.0725 * k);
        let (from, to) = (0.02 * o, 0.05 * o);
        let front = reach + to;
        let n = (2.0 * front / 0.047).round().max(3.0) as usize;
        let pitch = 2.0 * front / (n as f32 - 0.36);
        let thick = pitch * 0.64;
        for i in 0..n {
            let x = -front + pitch * i as f32;
            self.kit.block(
                Stuff::Stone,
                Vec3::new(x, low, face + from),
                Vec3::new(x + thick, high, face + to),
                0.0018,
            );
        }
        for s in [-1.0f32, 1.0] {
            let mut z = face + to - thick - pitch;
            while z > 0.0 {
                let (a, b) = (s * (reach + from), s * (reach + to));
                self.kit.block(
                    Stuff::Stone,
                    Vec3::new(a.min(b), low, z),
                    Vec3::new(a.max(b), high, z + thick),
                    0.0018,
                );
                z -= pitch;
            }
        }
    }

    /// A scrolled bracket under `top`, `tall` high and `out` deep.
    fn console(&mut self, x: f32, top: f32, wide: f32, tall: f32, out: f32) {
        // The cap it carries the cornice on.
        let cap = 0.035;
        let back = self.sink - 0.01;
        let mut line = vec![v(-back, 0.0), v(out + 0.004, 0.0)];
        line.extend(cyma(v(out + 0.004, 0.006), v(out + 0.022, 0.024), true, 5));
        line.extend([v(out + 0.024, 0.024), v(out + 0.024, cap), v(-back, cap)]);
        let w = wide * 0.5;
        self.kit.run(
            Stuff::Stone,
            &Profile::new(&line, 0.0015),
            [
                Vec3::new(x - w - 0.008, top - cap, 0.0),
                Vec3::new(x + w + 0.008, top - cap, 0.0),
            ],
            [Vec3::Z, Vec3::Y],
            [End::Eased(0.002); 2],
        );
        // Its face falls in an S from the roll at the head to a small one at
        // the foot, both turned back on themselves.
        let (head, foot) = (out * 0.44, out * 0.22);
        let y0 = top - cap - head;
        let y1 = top - cap - (tall - foot);
        let c0 = v(out - head, y0);
        let c1 = v(foot * 0.9, y1);
        let arc = |c: Vec2, r: f32, a: f32, b: f32, n: usize| -> Vec<Vec2> {
            (0..=n)
                .map(|i| c + Vec2::from_angle(a + (b - a) * i as f32 / n as f32) * r)
                .collect()
        };
        let mut spine = arc(c0, head, 2.2, -0.75, 16);
        let from = *spine.last().unwrap();
        let mut end = arc(c1, foot, 0.9, -2.4, 14);
        let to = end[0];
        // A Bezier between the rolls that leaves and meets them smoothly.
        let (d0, d1) = (
            Vec2::from_angle(-0.75 - FRAC_PI_2),
            Vec2::from_angle(0.9 - FRAC_PI_2),
        );
        let reach = from.distance(to) * 0.42;
        spine.extend((1..16).map(|i| {
            let t = i as f32 / 16.0;
            let (a, b, c, d) = (from, from + d0 * reach, to - d1 * reach, to);
            let u = 1.0 - t;
            a * (u * u * u) + b * (3.0 * u * u * t) + c * (3.0 * u * t * t) + d * (t * t * t)
        }));
        spine.append(&mut end);
        // The solid behind the face.
        let mut side = vec![v(-back, top - cap), v(0.02, top - cap)];
        side.extend((0..spine.len()).map(|i| {
            let next = spine[(i + 1).min(spine.len() - 1)];
            let along = (next - spine[i.saturating_sub(1)]).normalize_or_zero();
            spine[i] + v(along.y, -along.x) * 0.004
        }));
        side.push(v(-back, y1 - foot));
        let body = Profile::new(&side, 0.0);
        self.kit.run(
            Stuff::Stone,
            &body,
            [
                Vec3::new(x - w * 0.88, 0.0, 0.0),
                Vec3::new(x + w * 0.88, 0.0, 0.0),
            ],
            [Vec3::Z, Vec3::Y],
            [End::Eased(0.002); 2],
        );
        // The fluted band that rolls over it: ridges across its width.
        let mut band = vec![v(-w, -0.006)];
        const FLUTES: usize = 3;
        let edge = w * 0.2;
        band.extend([v(-w, 0.006), v(-w + edge, 0.006)]);
        let pitch = (w - edge) * 2.0 / FLUTES as f32;
        for f in 0..FLUTES {
            let from = -w + edge + pitch * f as f32;
            band.extend((1..8).map(|i| {
                let t = i as f32 / 8.0;
                v(from + pitch * t, 0.0065 - 0.0075 * (PI * t).sin())
            }));
            band.push(v(from + pitch, 0.006));
        }
        band.extend([v(w, 0.006), v(w, -0.006)]);
        let band = Profile::new(
            &band.iter().map(|p| v(p.y, p.x)).collect::<Vec<_>>(),
            0.0012,
        );
        let path: Vec<Vec2> = spine;
        self.kit.bend(
            Stuff::Stone,
            &band,
            &path,
            Vec3::new(x, 0.0, 0.0),
            [Vec3::Z, Vec3::Y],
            |_| 1.0,
        );
        // The eyes of the rolls, and the spirals that wind out of them.
        for (c, r) in [(c0, head), (c1, foot)] {
            for s in [-1.0f32, 1.0] {
                let face = x + s * w * 0.88;
                let coil: Vec<Vec2> = (0..=34)
                    .map(|i| {
                        let t = i as f32 / 34.0;
                        let a = 1.6 - s * 0.0 - t * TAU * 1.6;
                        Vec2::from_angle(a) * (r * (0.9 - 0.68 * t))
                    })
                    .collect();
                self.kit.bend(
                    Stuff::Stone,
                    &Profile::disc(r * 0.09, 10),
                    &coil,
                    Vec3::new(face, c.y, c.x),
                    [Vec3::Z, Vec3::Y],
                    |t| 1.0 - 0.45 * t,
                );
                let eye: Vec<Vec2> = (0..=5)
                    .map(|i| {
                        let (sin, cos) = (FRAC_PI_2 * i as f32 / 5.0).sin_cos();
                        v(cos * r * 0.2, sin * r * 0.13)
                    })
                    .collect();
                self.kit.turned(
                    Stuff::Stone,
                    Vec3::new(face, c.y, c.x),
                    Vec3::X * s,
                    &eye,
                    16,
                );
            }
        }
    }

    fn sill(&mut self, surround: f32, inset: f32, brackets: bool) {
        let h = self.wide * 0.5;
        let half = h + surround + 0.045;
        let out = 0.115;
        // Falls to the front; a groove below throws the water off.
        let mut line = vec![v(-self.sink, 0.022), v(0.0, 0.021), v(out - 0.012, 0.006)];
        line.extend(quarter(v(out - 0.012, 0.006), v(out, -0.008), false, 5));
        line.extend([v(out, -0.04)]);
        line.extend(quarter(v(out, -0.04), v(out - 0.009, -0.05), true, 4));
        line.extend([
            v(out - 0.02, -0.05),
            v(out - 0.02, -0.043),
            v(out - 0.032, -0.043),
            v(out - 0.032, -0.05),
            v(0.074, -0.05),
        ]);
        line.extend(cyma(v(0.07, -0.054), v(0.036, -0.086), true, 6));
        line.extend([v(0.034, -0.09), v(0.034, -0.1), v(-self.sink, -0.1)]);
        let profile = Profile::new(&line, 0.0025);
        let n = ((2.0 * half / 1.3).round() as usize).max(1);
        for i in 0..n {
            let x = |i: usize| -half + 2.0 * half * i as f32 / n as f32;
            let (a, b) = (
                x(i) + if i > 0 { 0.0015 } else { 0.0 },
                x(i + 1) - if i + 1 < n { 0.0015 } else { 0.0 },
            );
            self.kit.run(
                Stuff::Stone,
                &profile,
                [Vec3::new(a, 0.0, 0.0), Vec3::new(b, 0.0, 0.0)],
                [Vec3::Z, Vec3::Y],
                [End::Eased(0.004); 2],
            );
        }
        // Through the opening, up to the window.
        let tread = [
            v(-inset - 0.03, -0.01),
            v(-inset - 0.03, 0.034),
            v(0.002, 0.0205),
            v(0.002, -0.01),
        ];
        self.kit.run(
            Stuff::Stone,
            &Profile::new(&tread, 0.0),
            [Vec3::new(-h, 0.0, 0.0), Vec3::new(h, 0.0, 0.0)],
            [Vec3::Z, Vec3::Y],
            [End::Cut; 2],
        );
        if brackets {
            for s in [-1.0f32, 1.0] {
                let x = s * (h + surround * 0.5);
                self.console(x, -0.1, surround * 0.62, 0.17, 0.075);
            }
        }
    }

    fn joinery(&mut self, set: &Casement, lining: f32, foot: f32, inset: f32, swing: f32) {
        const DEEP: f32 = 0.07;
        const WOOD: f32 = 0.046;
        const STOP: f32 = 0.057;
        let half = self.wide * 0.5 - lining;
        let (low, high) = (foot, self.tall - lining);
        let z = -inset;
        // The fixed frame, let into the stone a little.
        let lip = if lining > 0.0 { 0.004 } else { 0.0 };
        let mut line = vec![v(-lip, -DEEP), v(-lip, 0.0), v(WOOD - 0.018, 0.0)];
        line.extend(quarter(v(WOOD - 0.016, -0.002), v(WOOD, -0.014), false, 5));
        // Behind the leaves it closes the gap round them.
        line.extend([
            v(WOOD, -STOP),
            v(WOOD + 0.009, -STOP),
            v(WOOD + 0.009, -DEEP),
        ]);
        let frame = Profile::new(&line, 0.0015);
        self.kit.place.translation.z = z;
        self.kit
            .frame(Stuff::Wood, &frame, [-half, half], [low, high]);
        let (inner, bottom, top) = (half - WOOD, low + WOOD, high - WOOD);
        // Its foot throws rain clear of the joint with the sill.
        let nose = [
            v(-0.02, 0.004),
            v(-0.02, 0.05),
            v(0.004, 0.05),
            v(0.026, 0.03),
            v(0.028, 0.012),
            v(0.02, 0.012),
            v(0.018, 0.016),
            v(0.012, 0.016),
            v(0.008, 0.004),
        ];
        self.kit.run(
            Stuff::Wood,
            &Profile::new(&nose.map(|p| p + v(0.0, low - 0.004)), 0.003),
            [Vec3::X * -half, Vec3::X * half],
            [Vec3::Z, Vec3::Y],
            [End::Cut; 2],
        );

        let tall = top - bottom;
        let fan = set.fanlight * self.tall;
        let mut head = top;
        if fan > 0.2 && tall - fan > 0.4 {
            // A moulded transom, and the fixed light above it.
            let y = top - fan;
            const T: f32 = 0.066;
            let mut line = vec![v(-DEEP, -0.009), v(-STOP, -0.009), v(-STOP, 0.0)];
            line.extend([v(-0.002, 0.0), v(0.004, 0.006)]);
            line.extend(cyma(v(0.005, 0.012), v(0.03, 0.036), true, 6));
            line.extend([
                v(0.033, 0.036),
                v(0.033, 0.05),
                v(0.0, T),
                v(-STOP, T),
                v(-STOP, T + 0.009),
                v(-DEEP, T + 0.009),
            ]);
            self.kit.run(
                Stuff::Wood,
                &Profile::new(&line, 0.0018),
                [Vec3::new(-inner, y - T, 0.0), Vec3::new(inner, y - T, 0.0)],
                [Vec3::Z, Vec3::Y],
                [End::Cut; 2],
            );
            head = y - T;
            let lights = ((2.0 * inner / 0.5).round() as usize).max(1);
            self.sash(
                [-inner + 0.002, inner - 0.002],
                [y + 0.002, top - 0.002],
                0.044,
                0.044,
                [lights, 1],
            );
        }

        // Two leaves, or one in a narrow window.
        let pair = 2.0 * inner > 0.62;
        let rows = (((head - bottom) / set.pane).round() as usize).max(1);
        let sides: &[f32] = if pair { &[-1.0, 1.0] } else { &[-1.0] };
        let place = self.kit.place;
        for &s in sides {
            let wide = if pair { inner } else { 2.0 * inner };
            // Hung at the outer side; drawn from the hinge inwards.
            let hinge = Vec3::new(s * (inner - 0.002), 0.0, -0.012);
            let turn = Quat::from_rotation_y(-s * swing.clamp(-100.0, 100.0).to_radians());
            self.kit.place = place * Transform::from_translation(hinge).with_rotation(turn);
            let x = |a: f32, b: f32| {
                let (a, b) = (-s * a, -s * b);
                [a.min(b), a.max(b)]
            };
            // Wide leaves have upright bars too.
            let cols = ((wide / 0.62).round() as usize).max(1);
            let end = wide - if pair { 0.003 } else { 0.004 };
            self.sash(
                x(0.0, end),
                [bottom + 0.003, head - 0.003],
                0.056,
                0.092,
                [cols, rows],
            );
            // The bar that sheds rain at its foot.
            let mut drip = vec![v(-0.004, 0.0), v(-0.004, 0.05)];
            drip.extend(cyma(v(0.002, 0.05), v(0.03, 0.016), false, 6));
            drip.extend([
                v(0.032, 0.014),
                v(0.032, 0.004),
                v(0.02, 0.004),
                v(0.018, 0.008),
            ]);
            drip.extend([v(0.01, 0.008), v(0.006, 0.0)]);
            let y = bottom + 0.018;
            let [a, b] = x(0.012, end - if pair { 0.03 } else { 0.012 });
            self.kit.run(
                Stuff::Wood,
                &Profile::new(&drip, 0.0012),
                [Vec3::new(a, y, 0.0), Vec3::new(b, y, 0.0)],
                [Vec3::Z, Vec3::Y],
                [End::Eased(0.003); 2],
            );
            // The moulded strip that covers the joint of the pair.
            if pair && s < 0.0 {
                let mut strip = vec![v(-0.024, -0.004), v(-0.024, 0.005), v(-0.019, 0.005)];
                strip.extend((0..=10).map(|i| {
                    let (sin, cos) = (PI * i as f32 / 10.0).sin_cos();
                    v(-0.0155 * cos, 0.006 + 0.0115 * sin)
                }));
                strip.extend([v(0.019, 0.005), v(0.024, 0.005), v(0.024, -0.004)]);
                self.kit.run(
                    Stuff::Wood,
                    &Profile::new(&strip, 0.0012),
                    [
                        Vec3::new(end, bottom + 0.004, 0.0),
                        Vec3::new(end, head - 0.004, 0.0),
                    ],
                    [Vec3::X, Vec3::Z],
                    [End::Eased(0.002); 2],
                );
                self.bolt(end, [bottom + 0.03, head - 0.03]);
            }
            // Hinges on the inside.
            for t in [0.14, 0.86] {
                let y = bottom + (head - bottom) * t;
                let line = [
                    v(0.0, -0.05),
                    v(0.004, -0.048),
                    v(0.007, -0.042),
                    v(0.007, 0.042),
                    v(0.004, 0.048),
                    v(0.0, 0.05),
                ];
                self.kit
                    .turned(Stuff::Metal, Vec3::new(0.0, y, -0.052), Vec3::Y, &line, 12);
            }
        }
        self.kit.place = Transform::default();
    }

    /// The long bolt on the inside of a pair of leaves, and its handle.
    fn bolt(&mut self, x: f32, y: [f32; 2]) {
        let z = -0.058;
        let rod = |r: f32| Profile::disc(r, 12);
        self.kit.run(
            Stuff::Metal,
            &rod(0.006),
            [Vec3::new(x, y[0], z), Vec3::new(x, y[1], z)],
            [Vec3::X, Vec3::Z],
            [End::Cut; 2],
        );
        let mid = y[0] + (y[1] - y[0]) * 0.45;
        for (at, tall) in [(y[0] + 0.06, 0.03), (mid, 0.09), (y[1] - 0.06, 0.03)] {
            self.kit.block(
                Stuff::Metal,
                Vec3::new(x - 0.013, at - tall * 0.5, z - 0.004),
                Vec3::new(x + 0.013, at + tall * 0.5, z + 0.018),
                0.002,
            );
        }
        let grip = [
            v(0.0, 0.0),
            v(0.006, 0.002),
            v(0.005, 0.02),
            v(0.007, 0.05),
            v(0.009, 0.08),
            v(0.007, 0.1),
            v(0.0, 0.105),
        ];
        self.kit.turned(
            Stuff::Metal,
            Vec3::new(x, mid, z - 0.018),
            Vec3::new(0.3, -0.95, 0.0).normalize(),
            &grip,
            12,
        );
    }

    /// A glazed sash between `x` and `y`: its stiles and rails, glazing bars
    /// between the panes, the putty round each and the glass.
    fn sash(&mut self, x: [f32; 2], y: [f32; 2], stile: f32, rail: f32, panes: [usize; 2]) {
        const DEEP: f32 = 0.042;
        const GLASS: f32 = -0.016;
        const EASE: f32 = 0.0014;
        let wood = |kit: &mut Maker, a: [f32; 2], b: [f32; 2], front: f32| {
            kit.block(
                Stuff::Wood,
                Vec3::new(a[0], b[0], -DEEP),
                Vec3::new(a[1], b[1], front),
                EASE,
            );
        };
        let (l, r) = (x[0] + stile, x[1] - stile);
        let (b, t) = (y[0] + rail, y[1] - stile);
        wood(self.kit, [x[0], l], y, 0.0);
        wood(self.kit, [r, x[1]], y, 0.0);
        // Rails a hair behind the stiles, where the joint shows.
        for (y, out) in [([y[0], b], -0.0006), ([t, y[1]], -0.0006)] {
            let bar = Profile::rect([-DEEP, out], y, EASE);
            self.kit.run(
                Stuff::Wood,
                &bar,
                [Vec3::X * (l - 0.001), Vec3::X * (r + 0.001)],
                [Vec3::Z, Vec3::Y],
                [End::Cut; 2],
            );
        }
        const BAR: f32 = 0.013;
        let [cols, rows] = panes;
        let at = |from: f32, to: f32, i: usize, n: usize| from + (to - from) * i as f32 / n as f32;
        // The nose of a bar, flat in front and moulded behind.
        let mut nose = vec![v(-BAR, GLASS - 0.004), v(-0.005, -0.001), v(0.005, -0.001)];
        nose.extend([v(BAR, GLASS - 0.004), v(BAR, GLASS - 0.008)]);
        nose.extend(quarter(
            v(BAR, GLASS - 0.008),
            v(0.004, -DEEP + 0.002),
            true,
            5,
        ));
        nose.extend(
            quarter(v(-BAR, GLASS - 0.008), v(-0.004, -DEEP + 0.002), true, 5)
                .into_iter()
                .rev(),
        );
        let nose = Profile::new(&nose, 0.001);
        for i in 1..rows {
            let y = at(b, t, i, rows);
            self.kit.run(
                Stuff::Wood,
                &nose,
                [Vec3::new(l - 0.002, y, 0.0), Vec3::new(r + 0.002, y, 0.0)],
                [Vec3::Y, Vec3::Z],
                [End::Cut; 2],
            );
        }
        for i in 1..cols {
            let x = at(l, r, i, cols);
            self.kit.run(
                Stuff::Wood,
                &nose,
                [
                    Vec3::new(x, b - 0.002, 0.0002),
                    Vec3::new(x, t + 0.002, 0.0002),
                ],
                [Vec3::X, Vec3::Z],
                [End::Cut; 2],
            );
        }
        // Putty outside, a moulding inside.
        let putty = Profile::new(
            &[
                v(-0.002, GLASS - 0.001),
                v(-0.002, -0.003),
                v(0.0, -0.003),
                v(0.009, GLASS + 0.002),
                v(0.0095, GLASS - 0.001),
            ],
            0.0006,
        );
        let mut line = vec![
            v(-0.002, GLASS - 0.004),
            v(0.01, GLASS - 0.004),
            v(0.01, GLASS - 0.008),
        ];
        line.extend(quarter(
            v(0.01, GLASS - 0.009),
            v(0.0, -DEEP + 0.004),
            true,
            5,
        ));
        line.push(v(-0.002, -DEEP + 0.004));
        let inside = Profile::new(&line, 0.0008);
        for i in 0..cols {
            for j in 0..rows {
                // Half a bar's flat nose, which the putty runs up to.
                let trim = |i: usize| if i == 0 { 0.0 } else { 0.005 };
                let px = [
                    at(l, r, i, cols) + trim(i),
                    at(l, r, i + 1, cols) - trim(cols - 1 - i),
                ];
                let py = [
                    at(b, t, j, rows) + trim(j),
                    at(b, t, j + 1, rows) - trim(rows - 1 - j),
                ];
                self.kit.frame(Stuff::Wood, &putty, px, py);
                self.kit.frame(Stuff::Wood, &inside, px, py);
                self.glass(px, py, GLASS - 0.0025);
            }
        }
    }

    /// Drawn glass is never quite flat: every pane leans its own way and
    /// waves a little, which breaks up what it mirrors.
    fn glass(&mut self, x: [f32; 2], y: [f32; 2], z: f32) {
        let seed = (((x[0] + 50.0) * 731.0) as u32) ^ (((y[0] + 50.0) * 977.0) as u32) << 8;
        let r = |i: u32| chance(seed, i) - 0.5;
        let lean = v(r(1), r(2)) * 0.014;
        let (a, b, p) = (3.0 + r(3) * 2.0, 5.0 + r(4) * 3.0, r(5) * TAU);
        let (cols, rows) = (8, 10);
        let grid: Vec<Vec<(Vec3, Vec3, Vec2)>> = (0..=rows)
            .map(|j| {
                (0..=cols)
                    .map(|i| {
                        let q = v(
                            x[0] + (x[1] - x[0]) * i as f32 / cols as f32,
                            y[0] + (y[1] - y[0]) * j as f32 / rows as f32,
                        );
                        let wave = v(
                            (q.x * a * 3.0 + q.y * b + p).sin(),
                            (q.y * b * 2.2 + q.x * a + p * 2.0).cos(),
                        ) * 0.005;
                        let n = Vec3::new(lean.x + wave.x, lean.y + wave.y, 1.0).normalize();
                        (Vec3::new(q.x, q.y, z), n, q)
                    })
                    .collect()
            })
            .collect();
        self.kit.grid(Stuff::Glass, &grid, false);
        let back: Vec<Vec<_>> = grid
            .iter()
            .map(|r| {
                r.iter()
                    .map(|(p, n, uv)| (*p - Vec3::Z * 0.004, -*n, *uv))
                    .collect()
            })
            .collect();
        self.kit.grid(Stuff::Glass, &back, false);
    }

    fn guard(&mut self, tall: f32, lining: f32, foot: f32, inset: f32) {
        let half = self.wide * 0.5 - lining + 0.006;
        let z = -(inset * 0.42).max(0.02);
        let (low, high) = (foot + 0.06, foot + tall);
        let m = Stuff::Metal;
        // A moulded hand rail over a flat bar, and a bar at the foot.
        let mut rail = vec![v(-0.019, 0.0), v(-0.021, 0.004)];
        rail.extend(quarter(v(-0.021, 0.005), v(0.0, 0.014), true, 6));
        rail.extend(
            quarter(v(0.021, 0.005), v(0.0, 0.014), true, 6)
                .into_iter()
                .rev()
                .skip(1),
        );
        rail.extend([v(0.021, 0.004), v(0.019, 0.0)]);
        let line = |y: f32| [Vec3::new(-half, y, z), Vec3::new(half, y, z)];
        self.kit.run(
            m,
            &Profile::new(&rail, 0.001),
            line(high),
            [Vec3::Z, Vec3::Y],
            [End::Cut; 2],
        );
        let flat = Profile::rect([-0.0125, 0.0125], [-0.004, 0.004], 0.001);
        for y in [high - 0.004, low] {
            self.kit
                .run(m, &flat, line(y), [Vec3::Z, Vec3::Y], [End::Cut; 2]);
        }
        let (a, b) = (low + 0.004, high - 0.008);
        let bay_tall = b - a;
        let n = ((2.0 * half / (bay_tall * 0.78).clamp(0.16, 0.34)).round() as usize).max(1);
        let bay = 2.0 * half / n as f32;
        let upright = Profile::rect([-0.006, 0.006], [-0.006, 0.006], 0.001);
        for i in 1..n {
            let x = -half + bay * i as f32;
            self.kit.run(
                m,
                &upright,
                [Vec3::new(x, a, z), Vec3::new(x, b, z)],
                [Vec3::X, Vec3::Z],
                [End::Cut; 2],
            );
            // A turned knop halfway up.
            let knop = [
                v(0.006, -0.018),
                v(0.011, -0.015),
                v(0.011, -0.011),
                v(0.0135, -0.006),
                v(0.0145, 0.0),
                v(0.0135, 0.006),
                v(0.011, 0.011),
                v(0.011, 0.015),
                v(0.006, 0.018),
            ];
            self.kit
                .turned(m, Vec3::new(x, (a + b) * 0.5, z), Vec3::Y, &knop, 16);
        }
        // Scrolls back to back in every bay, held by a collar.
        let shape = scroll();
        let own = shape.iter().fold(0.0f32, |w, p| w.max(p.x));
        let strap = Profile::rect([-0.0025, 0.0025], [-0.007, 0.007], 0.0008);
        let clear = bay * 0.5 - 0.007;
        let tall = (bay_tall - 0.006).min(clear / own);
        let thick = 0.0032;
        for i in 0..n {
            let x = -half + bay * (i as f32 + 0.5);
            let y = (a + b) * 0.5;
            for s in [-1.0f32, 1.0] {
                let path: Vec<Vec2> = shape
                    .iter()
                    .map(|p| v(s * (p.x * tall + thick), p.y * tall))
                    .collect();
                self.kit.bend(
                    m,
                    &strap,
                    &path,
                    Vec3::new(x, y, z),
                    [Vec3::X, Vec3::Y],
                    |_| 1.0,
                );
                for end in [path[0], path[path.len() - 1]] {
                    self.kit.ball(m, Vec3::new(x + end.x, y + end.y, z), 0.0085);
                }
            }
            self.kit.block(
                m,
                Vec3::new(x - 0.009, y - 0.011, z - 0.009),
                Vec3::new(x + 0.009, y + 0.011, z + 0.009),
                0.0015,
            );
            // Spikes fill the bay above and below, where it is tall.
            let left = (bay_tall - tall) * 0.5;
            if left > 0.02 {
                for (from, to) in [(a, a + left), (b - left, b)] {
                    self.kit.run(
                        m,
                        &upright,
                        [Vec3::new(x, from, z), Vec3::new(x, to, z)],
                        [Vec3::X, Vec3::Z],
                        [End::Cut; 2],
                    );
                }
            }
        }
    }

    /// Curtains tied back at both sides, in deep folds.
    fn curtains(&mut self, drawn: f32, lining: f32, inset: f32) {
        // Right up to the wall, behind the lining.
        let half = self.wide * 0.5 - 0.012;
        let z = -(inset + 0.15).min(self.deep + 0.02);
        let (low, high) = (0.04, self.tall - lining - 0.02);
        const TIE: f32 = 0.36;
        let (cols, rows) = (96usize, 14usize);
        let folds = (half * drawn / 0.07).round().max(3.0);
        let smooth = |t: f32| t * t * (3.0 - 2.0 * t);
        for s in [-1.0f32, 1.0] {
            let point = |i: f32, j: f32| {
                let (u, t) = (i / cols as f32, j / rows as f32);
                let free = drawn >= 0.98;
                let gather = if free {
                    1.0
                } else if t > TIE {
                    0.4 + 0.6 * smooth((t - TIE) / (1.0 - TIE))
                } else {
                    0.4 + 0.22 * smooth(1.0 - t / TIE)
                };
                let wide = half * drawn * gather;
                let a = TAU * folds * u + s * 0.7;
                let wander = 0.35 * (t * 4.0 + u * 9.0).sin();
                let deep = (0.019 * (0.45 + 0.55 * gather)).min(wide / folds * 0.5)
                    * (0.8 + 0.3 * (u * 23.0).sin());
                Vec3::new(
                    // Rounder where a fold turns, steeper between.
                    s * (half - wide * u + 0.36 * wide / (TAU * folds) * (a * 2.0).sin()),
                    low + (high - low) * t,
                    z + deep * (a + wander).sin() + deep * 0.18 * (2.0 * a + 1.0 + wander).sin(),
                )
            };
            let grid: Vec<Vec<(Vec3, Vec3, Vec2)>> = (0..=rows)
                .map(|j| {
                    (0..=cols)
                        .map(|i| {
                            let (i, j) = (i as f32, j as f32);
                            let du = point(i + 0.3, j) - point(i - 0.3, j);
                            let dt = point(i, j + 0.3) - point(i, j - 0.3);
                            // Folds may turn back on themselves.
                            let n = (du.cross(dt) * -s).normalize_or(Vec3::Z);
                            (point(i, j), n, v(i * 0.02, -j * 0.08))
                        })
                        .collect()
                })
                .collect();
            self.kit.grid(Stuff::Cloth, &grid, true);
        }
    }
}
