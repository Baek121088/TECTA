//! French windows in moulded stone surrounds under pediments, and the stone
//! dormers that carry such a window above the eaves.

use bevy::prelude::*;

use super::kit::{Kit, SINK, casing, cornice, course, opening, segment, spiral, steps, v};
use super::{Kind, PLAIN, Piece, Value, part};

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
        width: f32 = 1.3, Kind::Metres, 0.5..=4.0, "W", "Width of the opening";
        height: f32 = 2.6, Kind::Metres, 0.8..=6.0, "H", "Height of the opening";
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
        kit.block([-stile, stile], [foot, leaf], [-SINK, 0.043]);
        for i in 1..=bars {
            let y = foot + (leaf - foot) * i as f32 / (bars + 1) as f32;
            for s in [-1.0f32, 1.0] {
                let (a, b) = (s * stile, s * inner);
                kit.block([a.min(b), a.max(b)], [y - 0.014, y + 0.014], [-SINK, 0.031]);
            }
        }
        if keystone {
            let (low, high) = (self.tall - 0.04, self.tall + self.frame + 0.05);
            let w = (self.wide * 0.08).max(0.06);
            let stone = [v(-w * 0.7, low), v(w * 0.7, low), v(w, high), v(-w, high)];
            kit.plate(&stone, -SINK, 0.13);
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
            let tympanum = [v(-reach, top), v(reach, top), v(0.0, top + rise)];
            kit.plate(&tympanum, -SINK, 0.06);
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
            kit.block(x, [0.001, top - 0.16], [-0.012, 0.11]);
            // A hair under the surround's top, which it meets.
            kit.block(
                [x[0] - 0.025, x[1] + 0.025],
                [top - 0.16, top - 0.002],
                [-0.012, 0.135],
            );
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
        kit.block(
            [-half + 0.01, half - 0.01],
            [top - 0.05, body + 0.01],
            [back + 0.01, -0.036],
        );
        if self.scrolls {
            let tall = self.height * 0.62;
            let wide = (self.width * 0.3).min(0.45);
            for s in [-1.0f32, 1.0] {
                // A sweeping bracket from the pier's side down to a curl.
                let mut side = vec![v(s * (half - 0.01), 0.002), v(s * (half + wide), 0.002)];
                side.extend((0..=12).map(|i| {
                    let t = i as f32 / 12.0;
                    let x = half + wide * (1.0 - t).powi(2) * 0.95 + 0.04;
                    v(s * x, 0.12 + (tall - 0.12) * t)
                }));
                side.push(v(s * (half - 0.01), tall));
                kit.plate(&side, -0.01, 0.07);
                let r = wide * 0.42;
                let c = v(s * (half + wide - r), r * 0.9 + 0.015);
                let from = if s > 0.0 { 0.0 } else { std::f32::consts::PI };
                let curl = spiral(c, [r * 0.85, r * 0.25], [from, from + s * 8.5], 24);
                kit.bar(&curl, r * 0.2, 0.035, |p, o| Vec3::new(p.x, p.y, 0.08 + o));
            }
        }
        kit.done(0.0)
    }
}
