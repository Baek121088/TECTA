//! The ground floor of a street front: arches of voussoirs on coursed piers,
//! awnings and sign bands.

use bevy::prelude::*;

use super::kit::{Kit, SINK, casing, cornice, course, disc, opening, v};
use super::shape::arch;
use super::{Kind, PLAIN, Piece, part};
use crate::walls::railing::sweep;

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
        width: f32 = 2.0, Kind::Metres, 0.8..=10.0, "W", "Clear width of the opening";
        height: f32 = 2.5, Kind::Metres, 1.8..=10.0, "H", "Height to the crown of the arch";
        arch: f32 = 0.5, Kind::Ratio, 0.08..=0.5, "Arch", "Rise over the width: 0.5 is round";
        pier: f32 = 0.42, Kind::Metres, 0.15..=2.0, "Pier", "Width of the pier each side";
        ring: f32 = 0.32, Kind::Metres, 0.15..=1.2, "Ring", "Height of the voussoirs";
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
            // The impost, moulded, and a plinth at the foot.
            let middle = s * (inner + outer) * 0.5;
            let from = kit.len();
            kit.returned(
                &cornice(spring - impost, 0.06),
                self.pier * 0.5 + 0.004,
                0.142,
                impost,
            );
            kit.block(
                [-self.pier * 0.5 - 0.005, self.pier * 0.5 + 0.005],
                [impost + 0.001, spring - 0.0005],
                [-SINK, 0.146],
            );
            kit.shift(from, Vec3::X * middle);
            let foot = (each * 0.6).min(0.24);
            kit.block(
                x(inner - 0.012, outer + 0.022),
                [0.001, foot],
                [-SINK, 0.168],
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
            // Its edges are cut back, so that every stone shows.
            let proud = if key { 0.2 } else { 0.14 };
            kit.plate(&stone, -SINK, proud - 0.014);
            let middle = stone.iter().sum::<Vec2>() / stone.len() as f32;
            let size = stone
                .iter()
                .fold(f32::MAX, |m, p| m.min(p.distance(middle)));
            if size > 0.04 {
                let k = 1.0 - 0.012 / size;
                let face: Vec<Vec2> = stone.iter().map(|p| middle + (*p - middle) * k).collect();
                kit.plate(&face, -SINK, proud);
            }
            if key && self.ring > 0.2 && self.width > 1.2 {
                let (low, high) = (self.height, self.height + self.ring + 0.13);
                let wide = stone[0].distance(stone[2]).min(0.3);
                kit.console(0.0, wide * 0.62, high - 0.03, high - low - 0.05, 0.36, true);
            }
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
                [x - 0.024, x + 0.024],
                [stall, spring - 0.09],
                [-SINK, 0.044],
            );
            // A slim round shaft on every upright.
            let bar = [(0.012, stall + 0.02), (0.012, spring - 0.1)].map(|(r, y)| v(r, y));
            let from = kit.len();
            kit.lathe(0.0, 0.0, &bar, 12);
            kit.shift(from, Vec3::new(x, 0.0, 0.044));
        }
        // A sill rail over raised panels, one under each light.
        kit.returned(&course(0.05, 0.075), inner - 0.076, 0.0, stall - 0.02);
        let each = 2.0 * inner / lights as f32;
        let (low, high) = (stall * 0.16, stall * 0.84);
        if high - low > 0.14 && each > 0.3 {
            for i in 0..lights {
                let x = -inner + each * (i as f32 + 0.5);
                let w = each * 0.5 - 0.06;
                let rect = |o: f32| {
                    vec![
                        v(x - w - o, low - o),
                        v(x - w - o, high + o),
                        v(x + w + o, high + o),
                        v(x + w + o, low - o),
                    ]
                };
                let bead = [
                    v(-0.026, 0.04),
                    v(-0.026, 0.056),
                    v(-0.016, 0.068),
                    v(-0.006, 0.066),
                    v(0.0, 0.056),
                    v(0.0, 0.04),
                ];
                kit.round(&bead, rect, true);
                let inside: Vec<Vec2> = rect(-0.055);
                kit.plate(&inside, 0.03, 0.062);
            }
        }
        // Spokes of the fanlight.
        if rise > 0.35 {
            for k in [-1.0f32, 0.0, 1.0] {
                let top = v(
                    k * inner * 0.62,
                    spring + (rise - wood) * (1.0 - 0.3 * k.abs()),
                );
                let from = v(k * inner * 0.2, spring);
                kit.bar(&[from, top], 0.036, 0.06 - 0.004 * k.abs(), |p, o| {
                    Vec3::new(p.x, p.y, 0.014 + o)
                });
            }
            // They spring from a half round over the transom.
            let hub = (inner * 0.24).min(rise * 0.4);
            let line = |o: f32| -> Vec<Vec2> {
                (0..=16)
                    .map(|i| {
                        let a = std::f32::consts::PI * (1.0 - i as f32 / 16.0);
                        v(0.0, spring) + Vec2::from_angle(a) * (hub + o)
                    })
                    .collect()
            };
            let ring = [
                v(-0.02, -SINK),
                v(0.02, -SINK),
                v(0.02, 0.047),
                v(-0.02, 0.047),
            ];
            kit.round(&ring, line, false);
        }
    }
}

part! {
    /// The origin is on the wall, level with the lowest hem of the valance.
    Awning {
        width: f32 = 2.4, Kind::Metres, 0.6..=20.0, "W", "Width";
        out: f32 = 0.95, Kind::Metres, 0.2..=3.0, "Out", "How far it reaches out";
        drop: f32 = 0.5, Kind::Metres, 0.1..=2.0, "Drop", "Fall of the canvas from the wall to the front";
        valance: f32 = 0.2, Kind::Metres, 0.0..=0.8, "Valance", "Depth of the scalloped hem; 0 for none";
        stripe: f32 = 0.22, Kind::Metres, 0.1..=2.0, "Stripe", "Width of a stripe and of a scallop";
        stripes: bool = true, Kind::Switch, 0.0..=1.0, "Stripes", "Every other stripe takes the Secondary material";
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
        (outline.to_vec(), self.valance + self.drop + 0.13)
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
        const THICK: f32 = 0.012;
        // The canvas hangs a little between the wall and the front bar.
        let sag = (out * 0.05).min(drop * 0.16);
        let fall = |t: f32| {
            v(
                -SINK + (out + SINK) * t,
                low + drop * (1.0 - t) - sag * 4.0 * t * (1.0 - t),
            )
        };
        const M: usize = 10;
        let piped = low > 0.06 && n <= 60;
        for i in 0..n {
            let x0 = -half + each * i as f32;
            let x1 = if i + 1 == n { half } else { x0 + each };
            let odd = i % 2 == 1;
            let hem = |k: usize| {
                let t = k as f32 / 12.0;
                let dip = (std::f32::consts::PI * t).sin();
                v(x0 + (x1 - x0) * t, low * (0.45 - 0.4 * dip))
            };
            let cloth = |kit: &mut Kit| {
                let rings: Vec<Vec<Vec3>> = (0..=M)
                    .map(|i| {
                        let p = fall(i as f32 / M as f32);
                        [(x0, 0.0), (x1, 0.0), (x1, THICK), (x0, THICK)]
                            .map(|(x, up)| Vec3::new(x, p.y + up, p.x))
                            .to_vec()
                    })
                    .collect();
                kit.add(sweep(&rings, false));
                if low > 0.02 {
                    let mut flap = vec![v(x0, low + THICK * 0.6)];
                    flap.extend((0..=12).map(hem));
                    flap.push(v(x1, low + THICK * 0.6));
                    // Hung on the front edge: nothing of it runs along the canvas.
                    kit.plate(&flap, out, out + THICK);
                }
            };
            // Piping in the other colour along every scallop.
            // Neighbours meet, and are never in one plane.
            let trim = |kit: &mut Kit| {
                let line: Vec<Vec2> = (0..=12).map(hem).collect();
                kit.bar(
                    &line,
                    0.014,
                    THICK * (1.7 + 0.1 * (i % 4) as f32),
                    |p, o| Vec3::new(p.x, p.y, out + THICK * 0.5 + o),
                );
            };
            if self.stripes && odd {
                kit.tinted(PLAIN, cloth);
            } else {
                cloth(&mut kit);
            }
            if piped {
                if self.stripes && n > 1 && !odd {
                    kit.tinted(PLAIN, trim);
                } else {
                    trim(&mut kit);
                }
            }
        }
        if self.cheeks {
            let mut cheek = vec![v(-SINK, low + 0.003)];
            cheek.extend((0..M).rev().map(|i| {
                let p = fall(i as f32 / M as f32);
                v(p.x, (p.y - 0.004).max(low + 0.006))
            }));
            for s in [-1.0f32, 1.0] {
                let (a, b) = (s * (half - 0.014), s * (half - 0.003));
                kit.side(&cheek, a.min(b), a.max(b));
            }
        }
        if self.arms {
            // The case the canvas rolls into, a round bar along the front
            // and an arm on either side with its elbow.
            let y = low + drop;
            let mut case = vec![v(-SINK, y + 0.018)];
            case.extend((0..=10).map(|i| {
                let a = std::f32::consts::PI * (i as f32 / 10.0 - 0.5);
                v(0.06 + 0.05 * a.cos(), y + 0.072 + 0.054 * a.sin())
            }));
            case.push(v(-SINK, y + 0.126));
            kit.side(&case, -half - 0.03, half + 0.03);
            let bar = disc(v(out - 0.017, low - 0.012), 0.013, 12);
            kit.side(&bar, -half - 0.03, half + 0.03);
            let from = v(0.0, low + drop * 0.16);
            let to = v(out - 0.017, low - 0.012);
            for s in [-1.0f32, 1.0] {
                let x = s * (half + 0.0165);
                kit.bar(&[from, to], 0.024, 0.018, |p, o| {
                    Vec3::new(x + s * o, p.y, p.x)
                });
                let plate = [
                    v(-SINK, from.y - 0.05),
                    v(0.014, from.y - 0.05),
                    v(0.014, from.y + 0.05),
                    v(-SINK, from.y + 0.05),
                ];
                kit.side(&plate, x - 0.028, x + 0.028);
                kit.lump(Vec3::new(x, to.y, to.x), Vec3::splat(0.021));
            }
        }
        kit.done(self.radius)
    }
}

part! {
    /// A board for a shop's name in a moulded frame. The origin is the middle
    /// of its foot on the wall face.
    SignBand {
        width: f32 = 2.4, Kind::Metres, 0.5..=30.0, "W", "Width of the board and its frame";
        height: f32 = 0.45, Kind::Metres, 0.2..=2.0, "H", "Height of the board and its frame";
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
                kit.console(s * (half + w * 0.62), w, h, h, out + 0.06, true);
            }
        }
        kit.done(self.radius)
    }
}
