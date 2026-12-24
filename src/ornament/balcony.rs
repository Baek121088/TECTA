//! Balconies: a moulded stone shelf on scrolled brackets, railed in iron or
//! in turned stone balusters, straight or round a curved wall.

use bevy::prelude::*;
use std::f32::consts::{FRAC_PI_2, PI};

use super::kit::{Kit, SINK, disc, spiral, v};
use super::{Kind, Piece, Value, part};

/// Wrought iron over its material, linear.
pub(super) const IRON: [f32; 4] = [0.025, 0.027, 0.032, 1.0];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BalconyStyle {
    Iron,
    Stone,
}

impl Value for BalconyStyle {
    fn number(self) -> f32 {
        match self {
            Self::Iron => 0.0,
            Self::Stone => 1.0,
        }
    }
    fn of(number: f32) -> Self {
        if number < 0.5 {
            Self::Iron
        } else {
            Self::Stone
        }
    }
}

part! {
    /// Stands on the face of a wall, its origin in the middle where the
    /// floor of the balcony meets it; it reaches out along +Z.
    Balcony {
        style: BalconyStyle = BalconyStyle::Iron, Kind::Choice(&["Iron", "Stone"]), 0.0..=1.0, "", "Wrought iron or stone balusters";
        width: f32 = 2.4, Kind::Metres, 0.5..=30.0, "W", "Width, along the wall";
        depth: f32 = 0.6, Kind::Metres, 0.15..=2.0, "D", "How far it stands out; small for a window guard";
        rail: f32 = 1.0, Kind::Metres, 0.5..=1.6, "Rail", "Height of the railing over the floor";
        slab: f32 = 0.18, Kind::Metres, 0.08..=0.5, "Slab", "Thickness of the shelf";
        brackets: u32 = 3, Kind::Count, 0..=12, "Brackets", "Scrolled brackets under the shelf";
        spacing: f32 = 0.14, Kind::Metres, 0.09..=0.4, "Spacing", "Distance between bars; balusters stand a little wider";
        radius: f32 = 0.0, Kind::Metres, 0.0..=100.0, "Curve", "Radius of the curved wall it stands on; 0 for a straight one";
    }
}

/// Middles of `n` equal bays from `a` to `b`, `n` by the wanted size.
fn bays(a: f32, b: f32, size: f32) -> (Vec<f32>, f32) {
    let n = ((b - a) / size).round().max(1.0) as usize;
    let step = (b - a) / n as f32;
    ((0..n).map(|i| a + step * (i as f32 + 0.5)).collect(), step)
}

impl Balcony {
    pub(super) fn footprint(&self) -> (Vec<Vec2>, f32) {
        let (x, z) = (self.width * 0.5, self.depth);
        let outline = [v(-x, 0.0), v(x, 0.0), v(x, z), v(-x, z)];
        (outline.to_vec(), self.rail)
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
        let (half, depth, slab) = (self.width * 0.5, self.depth, self.slab);
        let under = slab * 0.45;
        kit.block([-half, half], [-under, 0.0], [-SINK, depth]);
        let inset = 0.09f32.min(depth * 0.5);
        let rim = [
            v(-inset, -slab),
            v(-inset * 0.55, -slab),
            v(-inset * 0.45, -slab + (slab - under) * 0.45),
            v(-0.012, -under - 0.015),
            v(-0.012, -under),
            v(-inset, -under),
        ];
        kit.returned(&rim, half, depth, 0.0);
        let tall = (depth * 0.9).clamp(0.2, 0.7);
        let wide = 0.16f32.min(half / (self.brackets.max(1) as f32 * 1.5));
        for i in 0..self.brackets {
            let edge = half - wide - 0.04;
            let x = if self.brackets == 1 {
                0.0
            } else {
                -edge + 2.0 * edge * i as f32 / (self.brackets - 1) as f32
            };
            kit.console(
                x,
                wide,
                -slab,
                tall,
                (depth - inset) * 0.85,
                self.brackets <= 8,
            );
        }
        match self.style {
            BalconyStyle::Iron => kit.tinted(IRON, |kit| self.iron(kit)),
            BalconyStyle::Stone => self.stone(&mut kit),
        }
        kit.done(self.radius)
    }

    /// A rail along the front and both sides between the corners `x`, `z`.
    fn run(kit: &mut Kit, x: f32, z: f32, y: [f32; 2], thick: f32) {
        let t = thick * 0.5;
        kit.block([-x - t, x + t], y, [z - t, z + t]);
        // The sides end against the front one, a hair lower and narrower so
        // that they never share a face with it.
        let y = [y[0] + 0.002, y[1] - 0.002];
        for s in [-1.0f32, 1.0] {
            let a = s * x - t + 0.001;
            kit.block([a, a + thick - 0.002], y, [-SINK, z - t]);
        }
    }

    fn iron(&self, kit: &mut Kit) {
        let x = self.width * 0.5 - 0.045;
        let z = self.depth - 0.045;
        let h = self.rail;
        Self::run(kit, x, z, [h - 0.045, h], 0.06);
        Self::run(kit, x, z, [h - 0.19, h - 0.165], 0.026);
        Self::run(kit, x, z, [0.09, 0.115], 0.026);
        for s in [-1.0f32, 1.0] {
            kit.block(
                [s * x - 0.019, s * x + 0.019],
                [0.0, h - 0.045],
                [z - 0.019, z + 0.019],
            );
        }
        let (front, step) = bays(-x, x, self.spacing);
        let bar = |kit: &mut Kit, x: f32, z: f32| {
            kit.block(
                [x - 0.008, x + 0.008],
                [0.0, h - 0.045],
                [z - 0.008, z + 0.008],
            );
        };
        for i in 1..front.len() {
            bar(kit, -x + step * i as f32, z);
        }
        let (side, side_step) = bays(0.0, z, self.spacing);
        for s in [-1.0f32, 1.0] {
            for i in 1..side.len() {
                bar(kit, s * x, side_step * i as f32);
            }
        }
        // A ring in each bay of the frieze, and scrolls below.
        let place = |p: Vec2, out: f32| Vec3::new(p.x, p.y, z + out);
        let ring = (step * 0.5 - 0.014).min(0.052);
        let room = h - 0.19 - 0.115;
        for (i, &c) in front.iter().enumerate() {
            let hoop = |kit: &mut Kit, y: f32, r: f32| {
                let section = [
                    v(-0.0055, z - 0.0045),
                    v(0.0055, z - 0.0045),
                    v(0.0055, z + 0.0045),
                    v(-0.0055, z + 0.0045),
                ];
                kit.round(&section, |o| disc(v(c, y), r + o, 14), true);
            };
            if ring > 0.018 {
                hoop(kit, h - 0.105, ring);
            }
            let r = (step * 0.5 - 0.016).min(room * 0.22);
            if r < 0.022 {
                continue;
            }
            // Curls turn towards the middle from both sides.
            let turn = if i < front.len() / 2 { 1.0 } else { -1.0 };
            if front.len() % 2 == 1 && i == front.len() / 2 {
                // Wide enough to hold on to the bars beside it; left out
                // where a low rail has no room for that.
                let wide = step * 0.5 - 0.009;
                if wide <= room * 0.5 {
                    hoop(kit, 0.115 + room * 0.5, wide);
                }
                continue;
            }
            for (y, up) in [(0.115 + r + 0.004, 1.0f32), (h - 0.19 - r - 0.004, -1.0)] {
                let from = -FRAC_PI_2 * up;
                let to = from + turn * up * 2.6 * PI;
                let curl = spiral(v(c, y), [r, r * 0.3], [from, to], 26);
                kit.bar(&curl, 0.01, 0.008, place);
            }
        }
    }

    fn stone(&self, kit: &mut Kit) {
        let die = 0.16f32.min(self.depth * 0.6);
        let x = self.width * 0.5 - die * 0.5 - 0.02;
        let z = self.depth - die * 0.5 - 0.02;
        let h = self.rail;
        let cap = 0.1;
        for s in [-1.0f32, 1.0] {
            kit.block(
                [s * x - die * 0.5, s * x + die * 0.5],
                // Die and plinths stand in the slab, each to its own depth.
                [-0.0015, h - cap],
                [z - die * 0.5, z + die * 0.5],
            );
        }
        // Plinth between the corner dies and back to the wall.
        let t = die * 0.4;
        kit.block(
            [-x + die * 0.5, x - die * 0.5],
            [-0.001, 0.09],
            [z - t, z + t],
        );
        for s in [-1.0f32, 1.0] {
            kit.block(
                [s * x - t, s * x + t],
                [-0.0005, 0.088],
                [-SINK, z - die * 0.5],
            );
        }
        let top = [
            v(-die, h - cap),
            v(-0.022, h - cap),
            v(0.0, h - cap + 0.035),
            v(0.0, h),
            v(-die, h),
        ];
        kit.returned(&top, x + die * 0.5, z + die * 0.5, 0.0);
        let tall = h - cap - 0.09;
        let fat = (die * 0.4).min(0.06);
        let shape = [
            (0.75, 0.0),
            (0.75, 0.08),
            (0.45, 0.12),
            (0.8, 0.22),
            (1.0, 0.34),
            (0.82, 0.48),
            (0.45, 0.72),
            (0.38, 0.84),
            (0.7, 0.9),
            (0.7, 1.0),
        ]
        .map(|(r, y)| v(r * fat, 0.09 + y * tall));
        let wanted = (self.spacing * 1.4).max(fat * 2.3);
        let (front, _) = bays(-x + die * 0.5, x - die * 0.5, wanted);
        for c in front {
            kit.lathe(c, z, &shape, 10);
        }
        let (side, _) = bays(0.02, z - die * 0.5, wanted);
        if z - die * 0.5 > fat * 2.3 {
            for s in [-1.0f32, 1.0] {
                for &c in &side {
                    kit.lathe(s * x, c, &shape, 10);
                }
            }
        }
    }
}
