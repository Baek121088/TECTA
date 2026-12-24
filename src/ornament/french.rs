//! French windows in moulded stone surrounds under pediments, and the stone
//! dormers that carry such a window above the eaves.

use bevy::prelude::*;

use super::kit::{Kit, SINK, casing, cornice, course, disc, opening, segment, smooth, steps, v};
use super::{Kind, PLAIN, Piece, Value, part};
use crate::walls::railing::mitres;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pediment {
    None,
    Cornice,
    Triangle,
    Segment,
}

impl Value for Pediment {
    fn number(self) -> f32 {
        match self {
            Self::None => 0.0,
            Self::Cornice => 1.0,
            Self::Triangle => 2.0,
            Self::Segment => 3.0,
        }
    }
    fn of(number: f32) -> Self {
        match number.round() as i32 {
            ..=0 => Self::None,
            1 => Self::Cornice,
            2 => Self::Triangle,
            _ => Self::Segment,
        }
    }
}

const PEDIMENTS: &[&str] = &["No pediment", "Cornice", "Triangle", "Segment"];

part! {
    /// Stands against a wall without cutting it: the origin is the middle of
    /// its threshold on the wall face, and it faces +Z.
    FrenchWindow {
        width: f32 = 1.1, Kind::Metres, 0.5..=4.0, "W", "Width of the opening";
        height: f32 = 2.2, Kind::Metres, 0.8..=6.0, "H", "Height of the opening";
        arch: f32 = 0.0, Kind::Ratio, 0.0..=0.5, "Arch", "Rise of the head over the width: 0 is flat, 0.5 round";
        frame: f32 = 0.16, Kind::Metres, 0.05..=0.5, "Surround", "Width of the stone surround";
        pediment: Pediment = Pediment::Cornice, Kind::Choice(PEDIMENTS), 0.0..=3.0, "", "What crowns the window";
        keystone: bool = false, Kind::Switch, 0.0..=1.0, "Keystone", "A keystone over the head";
        sill: bool = true, Kind::Switch, 0.0..=1.0, "Sill", "A moulded threshold";
        bars: u32 = 3, Kind::Count, 0..=6, "Bars", "Glazing bars across each leaf";
        glass: bool = true, Kind::Switch, 0.0..=1.0, "Glass", "Panes of glass; assign their material as Secondary";
        radius: f32 = 0.0, Kind::Metres, 0.0..=100.0, "Curve", "Radius of the curved wall it stands on; 0 for a straight one";
        detail: u32 = 10, Kind::Count, 4..=24, "Detail", "How finely curves are cut";
    }
}

/// The opening of a window: its size, the rise of its head and the width of
/// its surround.
#[derive(Clone, Copy)]
struct Hole {
    wide: f32,
    tall: f32,
    rise: f32,
    frame: f32,
    detail: usize,
}

impl Hole {
    fn new(wide: f32, tall: f32, arch: f32, frame: f32, detail: u32) -> Self {
        let rise = (arch * wide).min(tall * 0.35);
        // Shallower than the casements are wide would fold them over.
        let rise = if rise < 0.03 { 0.0 } else { rise.max(0.08) };
        Self {
            wide,
            tall,
            rise,
            frame: frame.min(wide * 0.3),
            detail: detail as usize,
        }
    }

    fn line(self, out: f32) -> Vec<Vec2> {
        opening(self.wide, self.tall, self.rise, out, self.detail)
    }

    /// Surround, casements and glass.
    fn fill(self, kit: &mut Kit, bars: u32, glass: bool, keystone: bool) {
        let h = self.wide * 0.5;
        kit.round(&casing(self.frame, 0.09), |o| self.line(o), false);
        let wood = 0.065f32.min(self.wide * 0.09);
        let section = [v(-wood, -SINK), v(0.0, -SINK), v(0.0, 0.05), v(-wood, 0.05)];
        kit.round(&section, |o| self.line(o), false);
        let inner = h - wood;
        let head = self.tall - wood;
        let (foot, stile) = (0.11, wood * 0.65);
        kit.block([-inner, inner], [0.003, foot], [-SINK, 0.047]);
        // Under an arch the leaves stop at a transom at the springing.
        let leaf = if self.rise > 0.0 {
            let spring = self.tall - self.rise;
            kit.block(
                [-inner, inner],
                [spring - 0.035, spring + 0.035],
                [-SINK, 0.045],
            );
            if head > spring + 0.06 {
                kit.block([-0.022, 0.022], [spring + 0.035, head], [-SINK, 0.038]);
            }
            spring - 0.035
        } else {
            head
        };
        // Two leaves, each a frame with a panel at its foot in tall windows,
        // bars between the panes and a bead round every pane.
        kit.block([-stile, stile], [foot, leaf], [-SINK, 0.043]);
        let side = 0.045f32.min(inner * 0.16);
        let panel = if leaf > 1.75 { leaf * 0.17 } else { 0.0 };
        let low = if panel > 0.0 {
            foot + panel + 0.06
        } else {
            foot
        };
        let edge = inner - side;
        let rail = side.min((leaf - low) * 0.06);
        for s in [-1.0f32, 1.0] {
            let x = |a: f32, b: f32| [(s * a).min(s * b), (s * a).max(s * b)];
            kit.block(x(edge, inner), [foot, leaf], [-SINK, 0.041]);
            kit.block(x(stile, edge), [leaf - rail, leaf], [-SINK, 0.0415]);
            let bead = |kit: &mut Kit, y: [f32; 2], out: f32| {
                let x = x(stile, edge);
                let w = 0.011f32.min((x[1] - x[0]) * 0.12).min((y[1] - y[0]) * 0.12);
                let rect = |o: f32| {
                    vec![
                        v(x[0] - o, y[0] - o),
                        v(x[0] - o, y[1] + o),
                        v(x[1] + o, y[1] + o),
                        v(x[1] + o, y[0] - o),
                    ]
                };
                let line = [
                    v(-w, 0.0),
                    v(0.002, 0.0),
                    v(0.002, out),
                    v(-w * 0.3, out - w * 0.2),
                    v(-w * 0.75, out - w * 0.7),
                    v(-w, out - w * 1.3),
                ];
                kit.round(&line, rect, true);
            };
            if panel > 0.0 {
                // The panel: a raised field inside a bead.
                kit.block(x(stile, edge), [foot + panel, low], [-SINK, 0.0405]);
                kit.block(x(stile, edge), [foot, foot + panel], [-SINK, 0.02]);
                bead(kit, [foot, foot + panel], 0.036);
                let m = 0.035f32.min((edge - stile) * 0.2);
                let field = x(stile + m, edge - m);
                kit.block(field, [foot + m, foot + panel - m], [-SINK, 0.029]);
            }
            let clear = leaf - rail - low;
            let half = 0.011f32.min(clear * 0.02);
            let each = clear / (bars + 1) as f32;
            for i in 0..=bars {
                let y = low + each * i as f32;
                if i > 0 {
                    kit.block(x(stile, edge), [y - half, y + half], [-SINK, 0.036]);
                }
                let a = if i > 0 { y + half } else { y };
                let b = if i < bars { y + each - half } else { y + each };
                bead(kit, [a, b], 0.033);
            }
        }
        // The meeting edge: a round bead with a handle on it.
        let from = kit.len();
        let r = 0.013f32.min(stile * 0.5);
        kit.lathe(0.0, 0.0, &[v(r, foot + 0.004), v(r, leaf - 0.004)], 12);
        let grip = foot + (leaf - foot) * 0.44;
        kit.lump(
            Vec3::new(0.0, grip, r * 1.5),
            Vec3::new(r * 1.2, r * 2.6, r * 1.4),
        );
        kit.shift(from, Vec3::Z * 0.043);
        if keystone {
            let (low, high) = (self.tall - 0.04, self.tall + self.frame + 0.05);
            let w = (self.wide * 0.08).max(0.06);
            let stone = [v(-w * 0.7, low), v(w * 0.7, low), v(w, high), v(-w, high)];
            kit.plate(&stone, -SINK, 0.13);
            let tall = high - low;
            if tall > 0.14 {
                kit.console(0.0, w * 1.15, high - 0.012, tall - 0.03, 0.17, true);
            }
        }
        if glass {
            let pane: Vec<Vec2> = self
                .line(-0.006)
                .into_iter()
                .map(|p| v(p.x, p.y.max(0.01)))
                .collect();
            kit.tinted(PLAIN, |kit| kit.plate(&pane, -SINK, 0.015));
        }
    }
}

/// A flower between two leaves in the field of a pediment that rises `rise`
/// over `y` and reaches `half` each side.
fn tympanum(kit: &mut Kit, half: f32, y: f32, rise: f32) {
    let r = (rise * 0.3).min(half * 0.2);
    if r < 0.04 {
        return;
    }
    let from = kit.len();
    let c = v(0.0, y + rise * 0.4);
    kit.rosette(c, r, r * 0.55, 8);
    for s in [-1.0f32, 1.0] {
        // Curling away from the flower along the foot of the field.
        let line = [
            v(r * 1.02, c.y + r * 0.1),
            v(half * 0.3, y + rise * 0.5),
            v(half * 0.44, y + rise * 0.3),
            v(half * 0.6, y + rise * 0.16),
        ];
        let spine: Vec<Vec3> = smooth(line, 12)
            .into_iter()
            .enumerate()
            .map(|(i, p)| Vec3::new(s * p.x, p.y, 0.008 + 0.014 * (i as f32 / 12.0)))
            .collect();
        kit.leaf(&spine, Vec3::Y * s, rise * 0.34, 4);
    }
    kit.shift(from, Vec3::Z * 0.06);
}

/// A frieze on the line `y` reaching `half` each side, under a pediment.
/// Returns the highest point.
fn crest(kit: &mut Kit, kind: Pediment, half: f32, y: f32) -> f32 {
    if kind == Pediment::None {
        return y;
    }
    let top = y + 0.14;
    kit.block([-half, half], [y, top], [-SINK, 0.07]);
    let (tall, out) = (0.15, 0.15);
    kit.returned(&cornice(tall, out), half, 0.0, top);
    let top = top + tall;
    let reach = half + out;
    // The raking or bowed moulding over the level one.
    let rake = cornice(0.12, 0.16);
    match kind {
        Pediment::Triangle => {
            let rise = reach * 0.36;
            let field = [v(-reach, top), v(reach, top), v(0.0, top + rise)];
            kit.plate(&field, -SINK, 0.06);
            tympanum(kit, reach * 0.8, top, rise * 0.86);
            kit.over(&rake, &[-reach, 0.0, reach], |x| {
                top + rise * (1.0 - x.abs() / reach)
            });
            top + rise + 0.12
        }
        Pediment::Segment => {
            let rise = reach * 0.34;
            let xs = steps(-reach, reach, 20);
            let arc: Vec<Vec2> = xs
                .iter()
                .map(|&x| v(x, top + segment(reach, rise, x)))
                .collect();
            // The ends lie on the chord already.
            kit.plate(&arc, -SINK, 0.06);
            tympanum(kit, reach, top, rise);
            kit.over(&rake, &xs, |x| top + segment(reach, rise, x));
            top + rise + 0.12
        }
        _ => top,
    }
}

impl FrenchWindow {
    fn hole(&self) -> Hole {
        Hole::new(self.width, self.height, self.arch, self.frame, self.detail)
    }

    fn half(&self) -> f32 {
        self.width * 0.5 + self.hole().frame
    }

    pub(super) fn footprint(&self) -> (Vec<Vec2>, f32) {
        let x = self.half();
        let outline = [v(-x, 0.0), v(x, 0.0), v(x, 0.2), v(-x, 0.2)];
        (outline.to_vec(), self.height + self.hole().frame)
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
        let hole = self.hole();
        hole.fill(&mut kit, self.bars, self.glass, self.keystone);
        let half = self.half();
        if self.sill {
            kit.returned(&course(0.1, 0.12), half + 0.02, 0.0, -0.1);
        }
        let over = if self.keystone { 0.07 } else { 0.012 };
        let y = self.height + hole.frame + over;
        if self.pediment != Pediment::None && self.width > 0.7 && self.height > 1.0 {
            // Brackets hang from the cornice over the surround's corners.
            let wide = (hole.frame * 0.62).min(0.13);
            for s in [-1.0f32, 1.0] {
                let x = s * (half + 0.036 - wide * 0.56);
                kit.console(x, wide, y + 0.139, wide * 2.7, 0.142, true);
            }
        }
        crest(&mut kit, self.pediment, half + 0.04, y);
        kit.done(self.radius)
    }
}

part! {
    /// Stands on a roof or a cornice: the origin is the middle of the foot of
    /// its front, which faces +Z; it reaches back to -Z.
    Dormer {
        width: f32 = 1.0, Kind::Metres, 0.5..=3.0, "W", "Width of the window";
        height: f32 = 1.5, Kind::Metres, 0.6..=3.5, "H", "Height of the window";
        arch: f32 = 0.2, Kind::Ratio, 0.0..=0.5, "Arch", "Rise of the window's head over its width";
        pier: f32 = 0.2, Kind::Metres, 0.08..=0.8, "Pier", "Width of the stone piers beside it";
        pediment: Pediment = Pediment::Segment, Kind::Choice(PEDIMENTS), 0.0..=3.0, "", "What crowns the dormer";
        scrolls: bool = true, Kind::Switch, 0.0..=1.0, "Scrolls", "Carved volutes at the sides";
        length: f32 = 1.6, Kind::Metres, 0.3..=6.0, "Back", "How far the body reaches back into the roof";
        bars: u32 = 2, Kind::Count, 0..=6, "Bars", "Glazing bars across each leaf";
        glass: bool = true, Kind::Switch, 0.0..=1.0, "Glass", "Panes of glass; assign their material as Secondary";
        detail: u32 = 10, Kind::Count, 4..=24, "Detail", "How finely curves are cut";
    }
}

impl Dormer {
    fn hole(&self) -> Hole {
        Hole::new(self.width, self.height, self.arch, 0.1, self.detail)
    }

    fn half(&self) -> f32 {
        self.width * 0.5 + self.hole().frame + self.pier
    }

    pub(super) fn footprint(&self) -> (Vec<Vec2>, f32) {
        let (x, z) = (self.half(), self.length);
        let outline = [v(-x, -z), v(x, -z), v(x, 0.0), v(-x, 0.0)];
        (outline.to_vec(), self.height + 0.5)
    }

    pub(super) fn dragged(self, d: Vec2) -> (Self, f32, f32) {
        let part = Self {
            width: d.length() - 2.0 * (self.pier + 0.1),
            ..self
        };
        (part, 0.5, (-d.y).atan2(d.x))
    }

    pub(super) fn pieces(&self) -> Vec<Piece> {
        let mut kit = Kit::default();
        let hole = self.hole();
        hole.fill(&mut kit, self.bars, self.glass, true);
        let half = self.half();
        let top = self.height + hole.frame;
        let back = -self.length;
        kit.block([-half, half], [0.004, top - 0.003], [back, -0.012]);
        for s in [-1.0f32, 1.0] {
            let (a, b) = (s * (half - self.pier), s * half);
            let x = [a.min(b), a.max(b)];
            let (middle, wide) = ((a + b) * 0.5, self.pier * 0.5);
            kit.block(x, [0.001, top - 0.16], [-0.012, 0.11]);
            // A foot and a moulded cap round the pier.
            kit.block(
                [x[0] - 0.018, x[1] + 0.018],
                [0.0015, 0.13],
                [-0.0125, 0.128],
            );
            let from = kit.len();
            kit.returned(&cornice(0.158, 0.05), wide + 0.002, 0.112, top - 0.16);
            // A hair under the surround's top, which it meets.
            kit.block(
                [-wide - 0.004, wide + 0.004],
                [top - 0.159, top - 0.0035],
                [-0.012, 0.114],
            );
            // A sunk panel up its face.
            let (w, low, high) = (wide - 0.035, 0.18, top - 0.21);
            if w > 0.02 && high - low > 0.2 {
                let rect = |o: f32| {
                    vec![
                        v(-w - o, low - o),
                        v(-w - o, high + o),
                        v(w + o, high + o),
                        v(w + o, low - o),
                    ]
                };
                let bead = [
                    v(0.0, 0.1),
                    v(0.014, 0.1),
                    v(0.014, 0.116),
                    v(0.007, 0.121),
                    v(0.0, 0.116),
                ];
                kit.round(&bead, rect, true);
            }
            kit.shift(from, Vec3::X * middle);
        }
        kit.returned(&course(0.12, 0.1), half, 0.0, -0.12);
        let y = top + 0.085;
        // The entablature that the keystone stands against.
        kit.block([-half, half], [top, y], [-SINK, 0.1]);
        let high = crest(&mut kit, self.pediment, half, y);
        // The roof behind the pediment, on a body of its own.
        let reach = half + 0.15;
        // The roof ends a little inside the moulding under it.
        let edge = reach - 0.002;
        // Clear of the underside of the raking moulding.
        let base = y + 0.292;
        let (roof, body) = match self.pediment {
            Pediment::Triangle => {
                let rise = reach * 0.36 + 0.1;
                (
                    vec![v(-edge, base), v(edge, base), v(0.0, base + rise)],
                    base,
                )
            }
            Pediment::Segment => (
                steps(-edge, edge, 20)
                    .into_iter()
                    .map(|x| v(x, base + 0.09 + segment(reach, reach * 0.34, x)))
                    .chain([v(edge, base), v(-edge, base)])
                    .collect(),
                base,
            ),
            _ => (
                vec![
                    v(-half, high),
                    v(half, high),
                    v(half * 0.6, high + 0.25),
                    v(-half * 0.6, high + 0.25),
                ],
                high,
            ),
        };
        kit.plate(&roof, back, -0.022);
        // Lead rolls over the roof, from front to back.
        let over = |x: f32| match self.pediment {
            Pediment::Triangle => base + (reach * 0.36 + 0.1) * (1.0 - x.abs() / edge),
            Pediment::Segment => base + 0.09 + segment(reach, reach * 0.34, x),
            _ => high + 0.25,
        };
        let span = match self.pediment {
            Pediment::Triangle | Pediment::Segment => edge * 0.84,
            _ => half * 0.5,
        };
        let count = (span * 2.0 / 0.42).round().max(1.0) as usize * 2;
        for x in steps(-span, span, count) {
            let round: Vec<Vec2> = disc(v(x, over(x) + 0.003), 0.017, 10);
            kit.plate(&round, back - 0.003, -0.02);
        }
        kit.block(
            [-half + 0.01, half - 0.01],
            [top - 0.05, body + 0.01],
            [back + 0.01, -0.036],
        );
        if self.scrolls {
            // A bracket sweeps down the pier's side and rolls up at its foot.
            let tall = self.height * 0.66;
            let wide = (self.width * 0.3).min(0.45).min(tall * 0.5);
            let r = wide * 0.36;
            let c = v(half + wide - r, r + 0.004);
            // Up the outside: round the roll, then a hollow curve to the top.
            let hollow = smooth(
                [
                    c + Vec2::from_angle(1.9) * r,
                    v(half + wide * 0.3, tall * 0.42),
                    v(half + wide * 0.14, tall * 0.7),
                    v(half + wide * 0.1, tall * 0.94),
                ],
                12,
            );
            for s in [-1.0f32, 1.0] {
                let at = |p: Vec2| v(s * p.x, p.y);
                let mut side = vec![at(v(half - 0.01, 0.003)), at(v(c.x, 0.004))];
                side.extend(
                    (1..=14)
                        .map(|i| at(c + Vec2::from_angle(-1.571 + 3.471 * i as f32 / 14.0) * r)),
                );
                side.extend(hollow[1..].iter().map(|&p| at(p)));
                side.push(at(v(half + wide * 0.1, tall)));
                side.push(at(v(half - 0.01, tall)));
                kit.plate(&side, -0.01, 0.07);
                // The raised edge, down the curve and into the roll's eye.
                let band = r * 0.2;
                let inside = mitres(&hollow, false);
                let mut line: Vec<Vec2> = (1..hollow.len())
                    .rev()
                    .map(|i| at(hollow[i] + inside[i] * band * 0.62))
                    .collect();
                line.extend((0..=30).map(|i| {
                    let t = i as f32 / 30.0;
                    let q = (r - band * 0.62) * (1.0 - 0.66 * t);
                    at(c + Vec2::from_angle(1.9 - 8.6 * t) * q)
                }));
                kit.bar(&line, band, 0.03, |p, o| Vec3::new(p.x, p.y, 0.072 + o));
                kit.lump(at(c).extend(0.07), Vec3::new(r * 0.24, r * 0.24, 0.03));
                kit.block(
                    [
                        (s * (half - 0.013)).min(s * (half + wide * 0.18)),
                        (s * (half - 0.013)).max(s * (half + wide * 0.18)),
                    ],
                    [tall - 0.002, tall + 0.045],
                    [-0.0125, 0.085],
                );
            }
        }
        kit.done(0.0)
    }
}
