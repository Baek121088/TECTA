//! The ground floor of a street front: arches of voussoirs on coursed piers,
//! awnings and sign bands.

use bevy::prelude::*;

use super::kit::{Kit, SINK, casing, cornice, opening, v};
use super::shape::arch;
use super::{Kind, PLAIN, Piece, part};

/// Steps of the fine curve a half arch is measured on.
const FINE: usize = 256;
/// The shortest a voussoir may be along the arch.
const STONE: f32 = 0.06;

fn length(line: &[Vec2]) -> f32 {
    line.windows(2).map(|w| w[0].distance(w[1])).sum()
}

/// Positions along `line`, as fractional indices, that cut it into `n` equal
/// lengths. `line` and `n` are alike left and right, and so is the result.
fn spaced(line: &[Vec2], n: usize) -> Vec<f32> {
    let total = length(line);
    let last = (line.len() - 1) as f32;
    let (mut i, mut walked) = (0, 0.0);
    let mut half: Vec<f32> = (0..n / 2)
        .map(|k| {
            let want = total * k as f32 / n as f32;
            while walked + line[i].distance(line[i + 1]) < want {
                walked += line[i].distance(line[i + 1]);
                i += 1;
            }
            i as f32 + (want - walked) / line[i].distance(line[i + 1]).max(1e-9)
        })
        .collect();
    let mirrored: Vec<f32> = half.iter().rev().map(|t| last - t).collect();
    half.push(last * 0.5);
    half.extend(mirrored);
    half
}

part! {
    /// The origin is the middle of the opening's foot on the wall face.
    ShopArch {
        width: f32 = 2.8, Kind::Metres, 0.8..=10.0, "W", "Clear width of the opening";
        height: f32 = 4.2, Kind::Metres, 1.8..=10.0, "H", "Height to the crown of the arch";
        arch: f32 = 0.5, Kind::Ratio, 0.08..=0.5, "Arch", "Rise over the width: 0.5 is round";
        pier: f32 = 0.55, Kind::Metres, 0.15..=2.0, "Pier", "Width of the pier each side";
        ring: f32 = 0.45, Kind::Metres, 0.15..=1.2, "Ring", "Height of the voussoirs";
        stones: u32 = 11, Kind::Count, 3..=31, "Stones", "Voussoirs; an even number takes one more, a narrow arch fewer";
        keystone: bool = true, Kind::Switch, 0.0..=1.0, "Keystone", "A larger stone at the crown";
        glass: bool = true, Kind::Switch, 0.0..=1.0, "Glass", "Shop front with glass; assign it as Secondary";
        radius: f32 = 0.0, Kind::Metres, 0.0..=100.0, "Curve", "Radius of the curved wall it stands on; 0 for a straight one";
    }
}

impl ShopArch {
    fn rise(&self) -> f32 {
        (self.arch * self.width).min(self.height - 1.0)
    }

    pub(super) fn footprint(&self) -> (Vec<Vec2>, f32) {
        let x = self.width * 0.5 + self.pier;
        let outline = [v(-x, 0.0), v(x, 0.0), v(x, 0.2), v(-x, 0.2)];
        (outline.to_vec(), self.height + self.ring)
    }

    pub(super) fn dragged(self, d: Vec2) -> (Self, f32, f32) {
        let part = Self {
            width: d.length() - 2.0 * self.pier,
            ..self
        };
        (part, 0.5, (-d.y).atan2(d.x))
    }

    pub(super) fn pieces(&self) -> Vec<Piece> {
        let mut kit = Kit::default();
        let (h, rise) = (self.width * 0.5, self.rise());
        let spring = self.height - rise;
        let impost = spring - 0.14;
        let courses = (impost / 0.45).round().max(1.0) as usize;
        let each = impost / courses as f32;
        for s in [-1.0f32, 1.0] {
            let x = |a: f32, b: f32| [(s * a).min(s * b), (s * a).max(s * b)];
            let (inner, outer) = (h, h + self.pier);
            // A backing closes the joints between the courses.
            kit.block(
                x(inner + 0.004, outer - 0.004),
                [0.002, impost - 0.001],
                [-SINK, 0.09],
            );
            for i in 0..courses {
                let y = [i as f32 * each + 0.028, (i + 1) as f32 * each];
                kit.block(x(inner, outer), y, [-SINK, 0.14]);
            }
            kit.block(
                x(inner - 0.05, outer + 0.04),
                [impost, spring],
                [-SINK, 0.19],
            );
        }
        // A narrow arch takes fewer stones, so that none ends in a point.
        let room = (length(&arch(h, rise, 0.0, FINE)) / STONE) as usize;
        let stones = ((self.stones | 1) as usize).min(((room.max(3) - 1) | 1).max(3));
        // Two steps of the curve to a stone, all of them alike along it.
        let at = spaced(&arch(h, rise, self.ring * 0.5, FINE), 2 * stones);
        let line = |out: f32| -> Vec<Vec2> {
            let fine = arch(h, rise, out, FINE);
            at.iter()
                .map(|&t| {
                    let i = (t as usize).min(fine.len() - 2);
                    let p = fine[i].lerp(fine[i + 1], t - i as f32);
                    v(p.x, p.y + spring)
                })
                .collect()
        };
        let back = [
            v(0.004, -SINK),
            v(0.004, 0.09),
            v(self.ring - 0.004, 0.09),
            v(self.ring - 0.004, -SINK),
        ];
        kit.round(&back, line, false);
        let (near, far) = (line(0.0), line(self.ring));
        let proud = line(self.ring + 0.13);
        for i in 0..stones {
            let key = self.keystone && i == stones / 2;
            let outer = if key { &proud } else { &far };
            let cut = |l: &[Vec2]| {
                let (a, b, c) = (l[2 * i], l[2 * i + 1], l[2 * i + 2]);
                // Joints of a centimetre and a half between the stones,
                // narrower where a stone is short.
                let gap = |from: Vec2| from.move_towards(b, 0.008f32.min(from.distance(b) * 0.3));
                [gap(a), b, gap(c)]
            };
            let mut stone = cut(&near).to_vec();
            stone.extend(cut(outer).into_iter().rev());
            kit.plate(&stone, -SINK, if key { 0.22 } else { 0.14 });
        }
        if self.glass {
            self.front(&mut kit, rise);
        }
        kit.done(self.radius)
    }

    /// The glazed shop front inside the arch.
    fn front(&self, kit: &mut Kit, rise: f32) {
        let h = self.width * 0.5;
        let spring = self.height - rise;
        let line = |out: f32| opening(self.width, self.height, rise, out, 16);
        let wood = 0.08f32.min(self.width * 0.05);
        // Not as wide as the imposts reach in: the two faces would be one.
        let wood = if (wood - 0.05).abs() < 0.002 {
            0.047
        } else {
            wood
        };
        let stall = 0.5f32.min(spring * 0.3);
        kit.tinted(PLAIN, |kit| {
            let pane: Vec<Vec2> = line(-0.006)
                .into_iter()
                .map(|p| v(p.x, p.y.max(0.01)))
                .collect();
            kit.plate(&pane, -SINK, 0.012);
        });
        let section = [v(-wood, -SINK), v(0.0, -SINK), v(0.0, 0.06), v(-wood, 0.06)];
        kit.round(&section, line, false);
        let inner = h - wood;
        kit.block([-inner, inner], [0.003, stall], [-SINK, 0.055]);
        kit.block(
            [-inner, inner],
            [spring - 0.09, spring - 0.002],
            [-SINK, 0.057],
        );
        let lights = (self.width / 1.0).round().clamp(2.0, 6.0) as u32;
        for i in 1..lights {
            let x = -inner + 2.0 * inner * i as f32 / lights as f32;
            kit.block(
                [x - 0.028, x + 0.028],
                [stall, spring - 0.09],
                [-SINK, 0.05],
            );
        }
        // Spokes of the fanlight.
        if rise > 0.35 {
            for k in [-1.0f32, 0.0, 1.0] {
                let top = v(
                    k * inner * 0.62,
                    spring + (rise - wood) * (1.0 - 0.3 * k.abs()),
                );
                let from = v(k * inner * 0.2, spring);
                kit.bar(&[from, top], 0.045, 0.06 - 0.004 * k.abs(), |p, o| {
                    Vec3::new(p.x, p.y, 0.014 + o)
                });
            }
        }
    }
}

part! {
    /// The origin is on the wall, level with the lowest hem of the valance.
    Awning {
        width: f32 = 3.0, Kind::Metres, 0.6..=20.0, "W", "Width";
        out: f32 = 1.1, Kind::Metres, 0.2..=3.0, "Out", "How far it reaches out";
        drop: f32 = 0.55, Kind::Metres, 0.1..=2.0, "Drop", "Fall of the canvas from the wall to the front";
        valance: f32 = 0.25, Kind::Metres, 0.0..=0.8, "Valance", "Depth of the scalloped hem; 0 for none";
        stripe: f32 = 0.4, Kind::Metres, 0.1..=2.0, "Stripe", "Width of a stripe and of a scallop";
        stripes: bool = false, Kind::Switch, 0.0..=1.0, "Stripes", "Every other stripe takes the Secondary material";
        cheeks: bool = true, Kind::Switch, 0.0..=1.0, "Cheeks", "Canvas closing both ends";
        arms: bool = true, Kind::Switch, 0.0..=1.0, "Arms", "A bar along the front on two arms";
        radius: f32 = 0.0, Kind::Metres, 0.0..=100.0, "Curve", "Radius of the curved wall it stands on; 0 for a straight one";
    }
}

impl Awning {
    fn count(&self) -> usize {
        // Odd, so that both ends are alike.
        (((self.width / self.stripe).round().max(1.0) as usize) | 1).min(99)
    }

    /// Whether any stripe takes the second material.
    pub(super) fn striped(&self) -> bool {
        self.stripes && self.count() > 1
    }

    pub(super) fn footprint(&self) -> (Vec<Vec2>, f32) {
        let x = self.width * 0.5;
        let outline = [v(-x, 0.0), v(x, 0.0), v(x, self.out), v(-x, self.out)];
        (outline.to_vec(), self.valance + self.drop)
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
        let (half, out, drop) = (self.width * 0.5, self.out, self.drop);
        let n = self.count();
        let each = self.width / n as f32;
        let low = self.valance;
        let canvas = [
            v(-SINK, low + drop),
            v(out, low),
            v(out, low + 0.02),
            v(-SINK, low + drop + 0.02),
        ];
        for i in 0..n {
            let x0 = -half + each * i as f32;
            let x1 = if i + 1 == n { half } else { x0 + each };
            let cloth = |kit: &mut Kit| {
                kit.side(&canvas, x0, x1);
                if low > 0.02 {
                    let mid = (x0 + x1) * 0.5;
                    let mut hem = vec![v(x0, low + 0.012), v(x0, low * 0.45)];
                    hem.extend((1..8).map(|k| {
                        let t = k as f32 / 8.0;
                        let dip = (std::f32::consts::PI * t).sin();
                        v(x0 + (mid - x0) * 2.0 * t, low * 0.45 * (1.0 - dip))
                    }));
                    hem.extend([v(x1, low * 0.45), v(x1, low + 0.012)]);
                    // Hung on the front edge: nothing of it runs along the canvas.
                    kit.plate(&hem, out, out + 0.012);
                }
            };
            if self.stripes && i % 2 == 1 {
                kit.tinted([0.45, 0.45, 0.45, 1.0], cloth);
            } else {
                cloth(&mut kit);
            }
        }
        if self.cheeks {
            let cheek = [
                v(-SINK, low + 0.003),
                v(out - 0.04, low + 0.006),
                v(-SINK, low + drop - 0.004),
            ];
            for s in [-1.0f32, 1.0] {
                let (a, b) = (s * (half - 0.014), s * (half - 0.003));
                kit.side(&cheek, a.min(b), a.max(b));
            }
        }
        if self.arms {
            // The irons stay in the first material: the second is the stripes'.
            kit.block(
                [-half - 0.02, half + 0.02],
                [low - 0.016, low + 0.008],
                [out - 0.028, out - 0.006],
            );
            let arm = [
                v(-SINK, low + drop * 0.1),
                v(out - 0.02, low - 0.012),
                v(out - 0.02, low + 0.006),
                v(-SINK, low + drop * 0.1 + 0.03),
            ];
            for s in [-1.0f32, 1.0] {
                let (a, b) = (s * (half + 0.001), s * (half + 0.022));
                kit.side(&arm, a.min(b), a.max(b));
            }
        }
        kit.done(self.radius)
    }
}

part! {
    /// A board for a shop's name in a moulded frame. The origin is the middle
    /// of its foot on the wall face.
    SignBand {
        width: f32 = 3.6, Kind::Metres, 0.5..=30.0, "W", "Width of the board and its frame";
        height: f32 = 0.55, Kind::Metres, 0.2..=2.0, "H", "Height of the board and its frame";
        frame: f32 = 0.08, Kind::Metres, 0.02..=0.4, "Frame", "Width of the moulding round the board";
        out: f32 = 0.1, Kind::Metres, 0.03..=0.6, "Out", "How far the frame stands out";
        hood: bool = true, Kind::Switch, 0.0..=1.0, "Cornice", "A small cornice over it";
        ends: bool = true, Kind::Switch, 0.0..=1.0, "Ends", "Scrolled brackets at both ends";
        radius: f32 = 0.0, Kind::Metres, 0.0..=100.0, "Curve", "Radius of the curved wall it stands on; 0 for a straight one";
    }
}

impl SignBand {
    pub(super) fn footprint(&self) -> (Vec<Vec2>, f32) {
        let x = self.width * 0.5;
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
        let (half, h, out) = (self.width * 0.5, self.height, self.out);
        let f = self.frame.min(h * 0.3).min(self.width * 0.3);
        let inner = half - f;
        // The board is dark, over the second material.
        kit.tinted([0.09, 0.09, 0.1, 1.0], |kit| {
            kit.block([-inner, inner], [f, h - f], [-SINK, out * 0.55]);
        });
        let rect = |o: f32| {
            vec![
                v(-inner - o, f - o),
                v(-inner - o, h - f + o),
                v(inner + o, h - f + o),
                v(inner + o, f - o),
            ]
        };
        kit.round(&casing(f, out), rect, true);
        if self.hood {
            let tall = (h * 0.22).min(0.2);
            let end = if self.ends { h * 0.34 } else { 0.0 };
            kit.returned(&cornice(tall, out + 0.08), half + end, 0.0, h + 0.002);
        }
        if self.ends {
            let w = (h * 0.28).min(0.3);
            for s in [-1.0f32, 1.0] {
                kit.console(s * (half + w * 0.62), w, h, h, out + 0.06);
            }
        }
        kit.done(self.radius)
    }
}
