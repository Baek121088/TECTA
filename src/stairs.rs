//! Stairs: straight flights and spiral (newel) stairs. A stair is a mass
//! that keeps its settings, so it stays adjustable: the Mass tool draws one
//! (Stair or Spiral shape) and its bar edits the picked one, rebuilding the
//! solid. A direct face edit turns it into a free mass, as a townhouse does.
//! "Cut floor above" opens the floor or flat ceiling the stair climbs
//! through; the opening stays where it was cut.

use bevy::prelude::*;
use std::f32::consts::TAU;

use crate::history::{Change, History, HistoryRequest, Transaction};
use crate::mass::{FaceRef, Mass, MassEdit, Target};
use crate::modules::MirrorAxis;
use crate::scene::ObjectId;
use crate::solid::{Solid, triangles};
use crate::surfaces::{Generated, Surface};
use crate::walls::EditorTool;
use crate::walls::railing::{self, POST_HALF, RAIL_HEIGHT, RailStyle, Square};

/// A comfortable rise per step.
pub const RISER: f32 = 0.175;
/// Radius of a spiral stair's newel post.
pub const NEWEL: f32 = 0.1;
/// Flat faces around the newel post.
const NEWEL_SIDES: usize = 16;
/// Headroom kept under a floor over a flight.
const HEADROOM: f32 = 2.1;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum StairKind {
    #[default]
    Straight,
    Spiral,
}

impl StairKind {
    pub const ALL: [Self; 2] = [Self::Straight, Self::Spiral];

    pub fn label(self) -> &'static str {
        match self {
            Self::Straight => "Straight",
            Self::Spiral => "Spiral",
        }
    }
}

/// A stair in its own space: a straight flight's foot is centred on the
/// origin and it climbs along +Z; a spiral turns about the origin.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stair {
    pub kind: StairKind,
    /// Across a flight; from the newel to the outer edge on a spiral.
    pub width: f32,
    /// Total rise, floor to floor.
    pub height: f32,
    pub steps: u32,
    /// Going of each tread; on a spiral, along its walking line.
    pub tread: f32,
    /// Filled to the floor (masonry); otherwise a sloped underside, or thin
    /// treads on a spiral.
    pub solid: bool,
    pub rail: RailStyle,
    /// Railing on the left and right of a flight going up; a spiral's
    /// railing is on its outer edge (`right`).
    pub left: bool,
    pub right: bool,
    /// A spiral turning clockwise going up, seen from above.
    pub clockwise: bool,
}

impl Default for Stair {
    fn default() -> Self {
        Self {
            kind: StairKind::Straight,
            width: 1.0,
            height: 3.0,
            steps: 17,
            tread: 0.28,
            solid: true,
            // A railing is something the user switches on.
            rail: RailStyle::None,
            left: false,
            right: true,
            clockwise: false,
        }
    }
}

/// Steps fitting `height` at a comfortable rise.
pub fn steps_for(height: f32) -> u32 {
    (height / RISER).round().clamp(1.0, 200.0) as u32
}

impl Stair {
    pub fn riser(&self) -> f32 {
        self.height / self.steps.max(1) as f32
    }

    /// Plan length of a flight.
    pub fn run(&self) -> f32 {
        self.tread * self.steps.max(1) as f32
    }

    fn outer(&self) -> f32 {
        NEWEL + self.width.max(0.3)
    }

    /// Radius of a spiral's walking line.
    fn walk(&self) -> f32 {
        NEWEL + self.width.max(0.3) * 0.5
    }

    /// Turn per step of a spiral, radians, counter-clockwise from above
    /// when positive.
    fn turn(&self) -> f32 {
        let turn = (self.tread / self.walk()).min(170f32.to_radians());
        if self.clockwise { -turn } else { turn }
    }

    /// Whole turns a spiral makes.
    pub fn turns(&self) -> f32 {
        self.turn().abs() * self.steps.max(1) as f32 / std::f32::consts::TAU
    }

    /// Plan point at angle `a` (counter-clockwise from above, from +X) and
    /// radius `r`.
    fn polar(a: f32, r: f32) -> Vec2 {
        Vec2::new(r * a.cos(), -r * a.sin())
    }

    /// The outline in plan (own space) of the opening this stair needs in a
    /// floor whose underside is `clear` above its foot.
    pub fn well(&self, clear: f32) -> Vec<Vec2> {
        match self.kind {
            StairKind::Straight => {
                let r = self.riser().max(1e-3);
                let first = (((clear - HEADROOM) / r).floor() + 1.0).max(1.0);
                let z0 = ((first - 1.0) * self.tread)
                    .clamp(0.0, self.run() - self.tread.min(self.run()));
                let h = self.width * 0.5;
                vec![
                    Vec2::new(-h, z0),
                    Vec2::new(h, z0),
                    Vec2::new(h, self.run()),
                    Vec2::new(-h, self.run()),
                ]
            }
            StairKind::Spiral => (0..24)
                .map(|i| Self::polar(std::f32::consts::TAU * i as f32 / 24.0, self.outer() + 0.05))
                .collect(),
        }
    }

    /// Height of a spiral's railing: the usual one, lowered where the turn
    /// above comes closer, and `None` where there is no room for one.
    fn spiral_rail_height(&self) -> Option<f32> {
        let turn = self.turn().abs();
        if turn * self.steps as f32 <= TAU {
            return Some(RAIL_HEIGHT);
        }
        let riser = self.riser();
        let room = riser * TAU / turn - self.slab() - riser - 0.04;
        (room >= 0.35).then_some(room.min(RAIL_HEIGHT))
    }

    /// Thickness of a spiral's steps.
    fn slab(&self) -> f32 {
        let r = self.riser();
        if self.solid { r } else { r.min(0.06) }
    }

    /// The closed pieces of the stair. They touch but do not overlap.
    fn pieces(&self) -> Vec<Solid> {
        let mut out = Vec::new();
        let n = self.steps.clamp(1, 200);
        let r = self.riser();
        match self.kind {
            StairKind::Straight => {
                let t = self.tread.max(0.05);
                out.push(flight(n, r, t, self.width.max(0.3), self.solid));
                let x = self.width.max(0.3) * 0.5 - POST_HALF;
                for (side, on) in [(-1.0, self.left), (1.0, self.right)] {
                    if on {
                        let going = Going {
                            steps: n,
                            riser: r,
                            run: Run::Flight {
                                x: side * x,
                                tread: t,
                            },
                        };
                        out.extend(going.balustrade(self.rail, RAIL_HEIGHT));
                    }
                }
            }
            StairKind::Spiral => {
                let turn = self.turn();
                let outer = self.outer();
                let slab = self.slab();
                for k in 1..=n {
                    let (a0, a1) = ((k - 1) as f32 * turn, k as f32 * turn);
                    let top = k as f32 * r;
                    out.push(railing::extrude(
                        &Self::wedge(a0, a1, outer),
                        top - slab,
                        top,
                    ));
                }
                let height = self
                    .spiral_rail_height()
                    .filter(|_| self.rail != RailStyle::None && self.right);
                let post_top = self.height + height.map_or(0.0, |_| RAIL_HEIGHT);
                let ring: Vec<Vec2> = (0..NEWEL_SIDES)
                    .map(|i| Self::polar(TAU * i as f32 / NEWEL_SIDES as f32, NEWEL))
                    .collect();
                out.push(railing::extrude(&ring, 0.0, post_top));
                if let Some(height) = height {
                    let going = Going {
                        steps: n,
                        riser: r,
                        run: Run::Helix {
                            radius: outer - 0.05,
                            turn,
                        },
                    };
                    out.extend(going.balustrade(self.rail, height));
                }
            }
        }
        out
    }

    /// The plan outline of a spiral's step from angle `a0` to `a1`. Its
    /// inner side lies on the faces of the newel post, so the two meet
    /// without gap or overlap.
    fn wedge(a0: f32, a1: f32, outer: f32) -> Vec<Vec2> {
        let side = TAU / NEWEL_SIDES as f32;
        let on_newel = |a: f32| {
            let off = a.rem_euclid(side) - side * 0.5;
            Self::polar(a, NEWEL * (side * 0.5).cos() / off.cos())
        };
        let arcs = (((a1 - a0).abs() / 8f32.to_radians()).ceil() as usize).max(1);
        let mut outline = vec![on_newel(a0)];
        outline.extend(
            (0..=arcs).map(|i| Self::polar(a0 + (a1 - a0) * i as f32 / arcs as f32, outer)),
        );
        outline.push(on_newel(a1));
        // Back along the post, through each of its corners between.
        let (lo, hi) = (a0.min(a1), a0.max(a1));
        let mut corners: Vec<f32> = ((lo / side).floor() as i32..=(hi / side).ceil() as i32)
            .map(|i| i as f32 * side)
            .filter(|&a| a > lo + 1e-3 && a < hi - 1e-3)
            .collect();
        if a1 > a0 {
            corners.reverse();
        }
        outline.extend(corners.into_iter().map(|a| Self::polar(a, NEWEL)));
        outline
    }

    /// The same stair handed the other way: a flight's railings change
    /// sides, a spiral turns the other way.
    fn handed(self) -> Self {
        match self.kind {
            StairKind::Straight => Self {
                left: self.right,
                right: self.left,
                ..self
            },
            StairKind::Spiral => Self {
                clockwise: !self.clockwise,
                ..self
            },
        }
    }

    /// The settings of this stair's reflection across `axis` of its own
    /// space, and whether that also has to be turned half round about +Y.
    pub(crate) fn mirrored(self, axis: MirrorAxis) -> (Self, bool) {
        let turned = matches!(
            (self.kind, axis),
            (StairKind::Straight, MirrorAxis::Z) | (StairKind::Spiral, MirrorAxis::X)
        );
        (self.handed(), turned)
    }

    /// A saved stair mass, built afresh where that cannot move it: its mesh
    /// is what these settings, or their other hand, make. (Builds up to
    /// d0b2241 mirrored the vertices and left the settings as they were.)
    /// Any other mesh is kept exactly, as a free mass.
    pub(crate) fn restore(self, saved: Mass) -> Mass {
        match [(self, 1.0), (self.handed(), -1.0)]
            .into_iter()
            .find(|(stair, side)| stair.explains(&saved.vertices, *side))
        {
            Some((stair, _)) => stair.build(saved.level),
            None => Mass {
                stair: None,
                ..saved
            },
        }
    }

    /// Whether `saved` holds the steps these settings make. Only what every
    /// generator has made alike is compared: not the railings.
    fn explains(&self, saved: &[Vec3], side: f32) -> bool {
        let near = |a: Vec3, b: Vec3| a.distance_squared(b) < 1e-8;
        let n = self.steps.clamp(1, 200);
        let r = self.riser();
        match self.kind {
            // A flight's first vertices are its side profile, the left side
            // first: reflected across X it starts on the other one.
            StairKind::Straight => {
                let (steps, _) =
                    flight(n, r, self.tread.max(0.05), self.width.max(0.3), self.solid);
                saved.len() >= steps.len()
                    && steps
                        .iter()
                        .zip(saved)
                        .all(|(&v, &s)| near(v * Vec3::new(side, 1.0, 1.0), s))
            }
            // The outer corners of every step.
            StairKind::Spiral => (1..=n).all(|k| {
                let top = k as f32 * r;
                [k - 1, k].into_iter().all(|edge| {
                    let p = Self::polar(edge as f32 * self.turn(), self.outer());
                    [top - self.slab(), top]
                        .into_iter()
                        .all(|y| saved.iter().any(|&s| near(Vec3::new(p.x, y, p.y), s)))
                })
            }),
        }
    }

    /// The stair as a mass on `level`.
    pub fn build(&self, level: u64) -> Mass {
        let mut mass = Mass {
            level,
            stair: Some(*self),
            ..default()
        };
        for (vertices, faces) in self.pieces() {
            let base = mass.vertices.len() as u32;
            mass.vertices.extend(vertices);
            mass.faces.extend(
                faces
                    .into_iter()
                    .map(|f| f.into_iter().map(|i| i + base).collect()),
            );
        }
        mass
    }
}

/// A flight's side profile, extruded across its width. The profile is in
/// (along, up); its loop is made counter-clockwise so the faces look out.
fn flight(n: u32, r: f32, t: f32, w: f32, solid: bool) -> (Vec<Vec3>, Vec<Vec<u32>>) {
    let mut profile = vec![Vec2::new(0.0, 0.0), Vec2::new(0.0, r)];
    for k in 1..n {
        profile.push(Vec2::new(k as f32 * t, k as f32 * r));
        profile.push(Vec2::new(k as f32 * t, (k + 1) as f32 * r));
    }
    let (run, rise) = (n as f32 * t, n as f32 * r);
    profile.push(Vec2::new(run, rise));
    if solid {
        profile.push(Vec2::new(run, 0.0));
    } else {
        // A sloped underside a waist below the inner corners of the steps,
        // never through the floor at the foot or the top.
        let drop = (0.15 * (r * r + t * t).sqrt() / t).min(0.8 * rise);
        profile.push(Vec2::new(run, rise - drop));
        profile.push(Vec2::new(drop * t / r.max(1e-4), 0.0));
    }
    let area: f32 = profile
        .iter()
        .zip(profile.iter().cycle().skip(1))
        .map(|(a, b)| a.perp_dot(*b))
        .sum();
    if area < 0.0 {
        profile.reverse();
    }
    let m = profile.len() as u32;
    let mut vertices = Vec::new();
    for x in [-w * 0.5, w * 0.5] {
        vertices.extend(profile.iter().map(|p| Vec3::new(x, p.y, p.x)));
    }
    // Left cap (looking -X) in profile order, right cap reversed, then a
    // quad per profile edge.
    let mut faces = vec![(0..m).collect::<Vec<u32>>(), (m..2 * m).rev().collect()];
    for i in 0..m {
        let j = (i + 1) % m;
        faces.push(vec![i, m + i, m + j, j]);
    }
    (vertices, faces)
}

/// The line a railing follows.
enum Run {
    /// Straight, `x` across from the middle of the flight.
    Flight { x: f32, tread: f32 },
    /// Around the newel post at `radius`, turning `turn` radians per step.
    Helix { radius: f32, turn: f32 },
}

/// A railing over the steps. Positions along it are counted in steps: step
/// `k` lies from `k - 1` to `k`.
struct Going {
    steps: u32,
    riser: f32,
    run: Run,
}

impl Going {
    /// Plan point, plan direction and height of the line through the nosings.
    fn at(&self, s: f32) -> (Vec2, Vec2, f32) {
        match self.run {
            Run::Flight { x, tread } => (
                Vec2::new(x, s * tread),
                Vec2::Y,
                self.riser + (s * tread - 0.03) * self.riser / tread,
            ),
            Run::Helix { radius, turn } => {
                let a = s * turn;
                (
                    Stair::polar(a, radius),
                    Vec2::new(-a.sin(), -a.cos()) * turn.signum(),
                    self.riser + s * self.riser,
                )
            }
        }
    }

    /// Length of one step along the line, and along the inner side of
    /// something `half` wide to each side of it.
    fn going(&self, half: f32) -> (f32, f32) {
        match self.run {
            Run::Flight { tread, .. } => (tread, tread),
            Run::Helix { radius, turn } => (radius * turn.abs(), (radius - half) * turn.abs()),
        }
    }

    /// Height of the tread under position `s`.
    fn floor(&self, s: f32) -> f32 {
        (s.floor() + 1.0).clamp(1.0, self.steps as f32) * self.riser
    }

    /// Stations from `a` to `b` through `marks`, close enough together that
    /// a curve reads as one, each with its offset to the left.
    fn stations(&self, a: f32, b: f32, marks: &[f32]) -> (Vec<f32>, Vec<Vec3>, Vec<Vec2>) {
        // No station within a centimetre of an end: an end lies on a post's
        // face, a millimetre off the curve.
        let margin = 0.01 / self.going(0.0).0;
        let mut s = vec![a, b];
        s.extend(
            marks
                .iter()
                .copied()
                .filter(|&m| m > a + margin && m < b - margin),
        );
        s.sort_by(f32::total_cmp);
        s.dedup_by(|x, y| (*x - *y).abs() < 1e-3);
        if let Run::Helix { turn, .. } = self.run {
            let widest = 8f32.to_radians() / turn.abs();
            let mut fine = vec![s[0]];
            for w in s.windows(2) {
                let n = ((w[1] - w[0]) / widest).ceil().max(1.0) as usize;
                fine.extend((1..=n).map(|i| w[0] + (w[1] - w[0]) * i as f32 / n as f32));
            }
            s = fine;
        }
        let points: Vec<Vec2> = s.iter().map(|&s| self.at(s).0).collect();
        let mut offsets = railing::mitres(&points, false);
        // Ends are cut square to the line there.
        offsets[0] = railing::left(self.at(a).1);
        *offsets.last_mut().expect("two ends") = railing::left(self.at(b).1);
        let line = s
            .iter()
            .zip(&points)
            .map(|(&s, p)| Vec3::new(p.x, self.at(s).2, p.y))
            .collect();
        (s, line, offsets)
    }

    fn balustrade(&self, style: RailStyle, height: f32) -> Vec<Solid> {
        let steps = self.steps;
        if style == RailStyle::None || steps < 2 {
            return Vec::new();
        }
        if style == RailStyle::Parapet {
            return self.parapet(height);
        }
        let (rail_half, depth) = match style {
            RailStyle::Bars => (0.022, 0.04),
            _ => (0.035, 0.055),
        };
        let (spacing, half) = match style {
            RailStyle::Bars => (0.11, 0.009),
            _ => (0.13, 0.022),
        };
        let (along, inside) = self.going(POST_HALF);
        // A post stands wholly on the first step and on the top one.
        let inset = POST_HALF / inside + 1e-3 / along;
        if inset >= 0.5 {
            return Vec::new();
        }
        let ends = [inset, (steps - 1) as f32 + inset];
        let mut out = Vec::new();
        for s in ends {
            let (p, d, y) = self.at(s);
            out.push(railing::extrude(
                &Square::new(p, d, POST_HALF).corners(),
                self.floor(s),
                y + height + 0.03,
            ));
        }
        // The rails run between the posts' faces.
        let face = POST_HALF / along;
        let (a, b) = (ends[0] + face, ends[1] - face);
        // Balusters and bars: evenly over each step's free length.
        let clear = (half + 0.004) / self.going(half).1;
        let mut balusters = Vec::new();
        let mut marks = Vec::new();
        for k in 1..steps {
            let lo = if k == 1 {
                ends[0] + inset
            } else {
                (k - 1) as f32
            };
            let hi = (k as f32).min(ends[1] - inset);
            if hi - lo < 2.0 * clear {
                continue;
            }
            let count = (((hi - lo) * along / spacing).round().max(1.0) as usize)
                .min(((hi - lo) / (2.0 * clear)) as usize);
            for j in 0..count {
                let s = lo + (hi - lo) * (j as f32 + 0.5) / count as f32;
                balusters.push(s);
                marks.extend([
                    s - clear,
                    s + clear,
                    lo + (hi - lo) * j as f32 / count as f32,
                ]);
            }
            marks.push(hi);
        }
        // A flight's rail is one straight length.
        if matches!(self.run, Run::Flight { .. }) {
            marks.clear();
        }
        let (_, mut line, mut offsets) = self.stations(a, b, &marks);
        // Each end lies flat on its post's face.
        for (end, s, post, out) in [(0, a, ends[0], 1.0), (line.len() - 1, b, ends[1], -1.0)] {
            let (p, d, _) = self.at(post);
            let p = p + d * out * POST_HALF;
            line[end] = Vec3::new(p.x, self.at(s).2, p.y);
            offsets[end] = railing::left(d);
        }
        let rail = |lo: f32, hi: f32, half: f32| {
            let section = [
                Vec2::new(-half, lo),
                Vec2::new(half, lo),
                Vec2::new(half, hi),
                Vec2::new(-half, hi),
            ];
            railing::sweep(&railing::rings(&line, &offsets, &section), false)
        };
        let handrail = rail(height - depth, height, rail_half);
        // The bottom rail clears the nosings, above a line that runs a
        // little under them.
        let dip = match self.run {
            Run::Flight { tread, .. } => 0.03 * self.riser / tread,
            Run::Helix { .. } => 0.0,
        };
        let low = (dip + 0.002).max(0.03);
        let bottom = (style == RailStyle::Balusters && low + 0.05 < height - depth - 0.05)
            .then(|| rail(low, low + 0.05, 0.03));
        let under = RailFace::of(&handrail, false);
        let over = bottom.as_ref().map(|b| RailFace::of(b, true));
        for s in balusters {
            // Upright, square to the rail where it stands, and cut to the
            // slope of what it meets above and below.
            let (p0, p1) = (self.at(s - clear).0, self.at(s + clear).0);
            let at = Square::new((p0 + p1) * 0.5, p1 - p0, half).corners();
            let line = self.at(s).2;
            let top = at.map(|q| under.height(q, line + height));
            let foot = at.map(|q| match &over {
                Some(rail) => rail.height(q, line),
                None => Some(self.floor(s)),
            });
            let ring = |y: [Option<f32>; 4]| -> Option<Vec<Vec3>> {
                (0..4)
                    .map(|i| Some(Vec3::new(at[i].x, y[i]?, at[i].y)))
                    .collect()
            };
            if let (Some(foot), Some(top)) = (ring(foot), ring(top))
                && foot.iter().zip(&top).all(|(f, t)| t.y > f.y + 0.01)
            {
                out.push(railing::sweep(&[foot, top], false));
            }
        }
        out.push(handrail);
        out.extend(bottom);
        out
    }

    /// A low wall standing on the treads, its top following the nosings,
    /// under a coping.
    fn parapet(&self, height: f32) -> Vec<Solid> {
        let (along, _) = self.going(0.06);
        let start = match self.run {
            Run::Flight { tread, .. } => (0.03 / tread).min(0.5),
            Run::Helix { .. } => 0.0,
        };
        let past = start.max(0.06 / along).min(1.0);
        let (a, b) = (start, (self.steps - 1) as f32 + past);
        let marks: Vec<f32> = (1..self.steps).map(|k| k as f32).collect();
        let (s, line, offsets) = self.stations(a, b, &marks);
        let cap = height - 0.06;
        let coping = [
            Vec2::new(-0.085, cap),
            Vec2::new(0.085, cap),
            Vec2::new(0.085, height),
            Vec2::new(-0.085, height),
        ];
        let top = railing::rings(
            &line,
            &offsets,
            &[Vec2::new(-0.06, cap), Vec2::new(0.06, cap)],
        );
        // The height of the tread under each length between two stations.
        let floors: Vec<f32> = s
            .windows(2)
            .map(|w| self.floor((w[0] + w[1]) * 0.5))
            .collect();
        let mut vertices: Vec<Vec3> = Vec::new();
        let mut known = std::collections::HashMap::new();
        let mut vertex = |station: usize, side: usize, y: f32| -> u32 {
            *known
                .entry((station, side, y.to_bits()))
                .or_insert_with(|| {
                    let p = top[station][side];
                    vertices.push(Vec3::new(p.x, y, p.z));
                    vertices.len() as u32 - 1
                })
        };
        let mut faces: Vec<Vec<u32>> = Vec::new();
        for (i, &floor) in floors.iter().enumerate() {
            let j = i + 1;
            let y = |station: usize, side: usize| top[station][side].y;
            // Heights the neighbouring lengths add to an upright edge.
            let below = (i > 0).then(|| floors[i - 1]).filter(|&f| f > floor);
            let above = floors.get(j).copied().filter(|&f| f > floor);
            for side in 0..2 {
                let mut face = vec![vertex(i, side, floor), vertex(j, side, floor)];
                face.extend(above.map(|f| vertex(j, side, f)));
                face.push(vertex(j, side, y(j, side)));
                face.push(vertex(i, side, y(i, side)));
                face.extend(below.map(|f| vertex(i, side, f)));
                if side == 1 {
                    face.reverse();
                }
                faces.push(face);
            }
            faces.push(vec![
                vertex(i, 0, floor),
                vertex(i, 1, floor),
                vertex(j, 1, floor),
                vertex(j, 0, floor),
            ]);
            let [l0, r0, r1, l1] = [
                vertex(i, 0, y(i, 0)),
                vertex(i, 1, y(i, 1)),
                vertex(j, 1, y(j, 1)),
                vertex(j, 0, y(j, 0)),
            ];
            faces.extend([vec![l0, l1, r1], vec![l0, r1, r0]]);
            // The riser between this tread and the next.
            if let Some(&next) = floors.get(j)
                && next != floor
            {
                faces.push(vec![
                    vertex(j, 0, floor),
                    vertex(j, 1, floor),
                    vertex(j, 1, next),
                    vertex(j, 0, next),
                ]);
            }
        }
        // The two ends.
        for (station, floor) in [(0, floors[0]), (s.len() - 1, floors[floors.len() - 1])] {
            let mut face = vec![
                vertex(station, 0, floor),
                vertex(station, 0, top[station][0].y),
                vertex(station, 1, top[station][1].y),
                vertex(station, 1, floor),
            ];
            if station != 0 {
                face.reverse();
            }
            faces.push(face);
        }
        let mut wall = (vertices, faces);
        railing::outward(&mut wall);
        vec![
            wall,
            railing::sweep(&railing::rings(&line, &offsets, &coping), false),
        ]
    }
}

/// The upward or downward faces of a rail, to stand balusters against.
struct RailFace(Vec<[Vec3; 3]>);

impl RailFace {
    fn of(solid: &Solid, up: bool) -> Self {
        let mut out = Vec::new();
        for face in &solid.1 {
            let p: Vec<Vec3> = face.iter().map(|&i| solid.0[i as usize]).collect();
            let (n, tris) = triangles(&p);
            if (up && n.y > 0.5) || (!up && n.y < -0.5) {
                out.extend(tris.into_iter().map(|t| t.map(|i| p[i])));
            }
        }
        Self(out)
    }

    /// The height of the surface over the plan point `q`: the one nearest
    /// `near`, as a spiral's rail passes over itself.
    fn height(&self, q: Vec2, near: f32) -> Option<f32> {
        let heights = self.0.iter().filter_map(|t| {
            let [a, b, c] = t.map(|p| p.xz());
            let area = (b - a).perp_dot(c - a);
            if area.abs() < 1e-9 {
                return None;
            }
            let v = (q - a).perp_dot(c - a) / area;
            let w = (b - a).perp_dot(q - a) / area;
            (v >= -1e-3 && w >= -1e-3 && v + w <= 1.0 + 1e-3)
                .then(|| t[0].y + (t[1].y - t[0].y) * v + (t[2].y - t[0].y) * w)
        });
        heights.min_by(|a, b| (a - near).abs().total_cmp(&(b - near).abs()))
    }
}

/// What the stair row of the Mass bar asks for.
#[derive(Clone, Copy, Debug)]
pub enum StairRequest {
    /// New settings for a stair, applied live.
    Set(Entity, Stair),
    /// The settings are final: record the edit.
    Commit,
    /// Open the floors this stair climbs through.
    CutFloor(Entity),
}

#[derive(Resource, Default)]
pub struct StairEdit {
    pub requests: Vec<StairRequest>,
    /// The outcome of the last request, shown in the bar.
    pub note: Option<String>,
    /// The stair as it was before the bar's live edit began.
    pending: Option<(Entity, ObjectId, Mass)>,
}

pub struct StairsPlugin;

impl Plugin for StairsPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<StairEdit>()
            .add_systems(Update, apply_requests);
    }
}

fn commit(
    edit: &mut StairEdit,
    masses: &Query<(&ObjectId, &mut Mass, &Transform)>,
    history: &mut History,
) {
    if let Some((entity, id, before)) = edit.pending.take()
        && let Ok((_, mass, _)) = masses.get(entity)
        && *mass != before
    {
        history.record(Transaction::new(
            "Edit stair",
            vec![Change::Mass {
                id,
                before,
                after: mass.clone(),
            }],
        ));
    }
}

/// A floor's or flat ceiling's slab: its id, outline, bottom and top.
pub(crate) type Slab = (ObjectId, Vec<Vec2>, f32, f32);

/// Where a stair standing at `transform` climbs through `slabs`: the
/// opening to cut and the slabs that need it.
pub(crate) fn opening_over(
    stair: &Stair,
    transform: &Transform,
    slabs: &[Slab],
) -> (Vec<Vec2>, Vec<ObjectId>) {
    let base = transform.translation.y;
    let top = base + stair.height;
    let world = |outline: Vec<Vec2>| -> Vec<Vec2> {
        outline
            .iter()
            .map(|p| transform.transform_point(Vec3::new(p.x, 0.0, p.y)).xz())
            .collect()
    };
    let footprint = world(stair.well(f32::NEG_INFINITY));
    // The slabs the stair climbs through at its top: the floor above, a
    // ceiling resting on the walls, or both.
    let mut through = Vec::new();
    let mut lowest = f32::INFINITY;
    for (id, outline, bottom, slab_top) in slabs {
        if *bottom < base + 0.5 || *bottom > top + 0.05 || *slab_top < top - 0.6 {
            continue;
        }
        let meets = footprint
            .iter()
            .any(|p| crate::surfaces::holes::contains(outline, *p))
            || outline
                .iter()
                .any(|p| crate::surfaces::holes::contains(&footprint, *p));
        if meets {
            through.push(*id);
            lowest = lowest.min(*bottom);
        }
    }
    // One opening for all of them, from the lowest underside, so the
    // stairwell's edge is straight through.
    (world(stair.well(lowest - base)), through)
}

/// Whether `surface` already has this opening.
pub(crate) fn knows_hole(surface: &Surface, hole: &[Vec2]) -> bool {
    surface
        .holes
        .iter()
        .any(|h| h.len() == hole.len() && h.iter().zip(hole).all(|(a, b)| a.distance(*b) < 1e-3))
}

#[allow(clippy::too_many_arguments)]
fn apply_requests(
    mut edit: ResMut<StairEdit>,
    mut mass_edit: ResMut<MassEdit>,
    tool: Res<EditorTool>,
    mut history: ResMut<History>,
    mut history_requests: MessageReader<HistoryRequest>,
    mut masses: Query<(&ObjectId, &mut Mass, &Transform)>,
    mut surfaces: Query<(&ObjectId, &mut Surface, Option<&Generated>)>,
) {
    if history_requests.read().count() > 0 {
        edit.pending = None;
    }
    if tool.is_changed() && *tool != EditorTool::Mass {
        commit(&mut edit, &masses, &mut history);
        edit.note = None;
    }
    for request in std::mem::take(&mut edit.requests) {
        match request {
            StairRequest::Set(entity, stair) => {
                if edit.pending.as_ref().is_some_and(|p| p.0 != entity) {
                    commit(&mut edit, &masses, &mut history);
                }
                let Ok((id, mut mass, _)) = masses.get_mut(entity) else {
                    continue;
                };
                if mass.stair.is_none() || mass.stair == Some(stair) {
                    continue;
                }
                if edit.pending.is_none() {
                    edit.pending = Some((entity, *id, mass.clone()));
                }
                *mass = stair.build(mass.level);
                edit.note = None;
                // The faces were rebuilt: keep the pick on one that exists.
                mass_edit.picked = Some(Target::Mass(FaceRef { entity, face: 0 }));
            }
            StairRequest::Commit => commit(&mut edit, &masses, &mut history),
            StairRequest::CutFloor(entity) => {
                commit(&mut edit, &masses, &mut history);
                let Ok((_, mass, transform)) = masses.get(entity) else {
                    continue;
                };
                let Some(stair) = mass.stair else {
                    continue;
                };
                let slabs: Vec<Slab> = surfaces
                    .iter()
                    .filter_map(|(id, _, generated)| {
                        let (outline, bottom, top) = generated.and_then(|g| g.slab())?;
                        Some((*id, outline.to_vec(), bottom, top))
                    })
                    .collect();
                let (hole, through) = opening_over(&stair, transform, &slabs);
                let mut changes = Vec::new();
                for (id, mut surface, _) in &mut surfaces {
                    if !through.contains(id) || knows_hole(&surface, &hole) {
                        continue;
                    }
                    let before = surface.clone();
                    surface.holes.push(hole.clone());
                    changes.push(Change::Surface {
                        id: *id,
                        before,
                        after: surface.clone(),
                    });
                }
                edit.note = Some(match (through.len(), changes.len()) {
                    (0, _) => "No floor or flat ceiling over this stair to open".to_owned(),
                    (_, 0) => "Already open over this stair".to_owned(),
                    (_, 1) => "Opened 1 floor".to_owned(),
                    (_, n) => format!("Opened {n} floors"),
                });
                if !changes.is_empty() {
                    history.record(Transaction::new("Cut floor for stair", changes));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::solid::check::{Report, of_solid};
    use crate::walls::geometry::{self, MeshData, tests::assert_manifold};

    /// One closed piece as a mesh, its faces ear-clipped like a mass's.
    fn mesh((vertices, faces): &(Vec<Vec3>, Vec<Vec<u32>>)) -> MeshData {
        let mut data = MeshData::default();
        for face in faces {
            let p: Vec<Vec3> = face.iter().map(|&i| vertices[i as usize]).collect();
            let mut n = Vec3::ZERO;
            for i in 0..p.len() {
                let (a, b) = (p[i], p[(i + 1) % p.len()]);
                n += Vec3::new(
                    (a.y - b.y) * (a.z + b.z),
                    (a.z - b.z) * (a.x + b.x),
                    (a.x - b.x) * (a.y + b.y),
                );
            }
            let n = n.normalize();
            let u = n.any_orthonormal_vector();
            let v = n.cross(u);
            let flat: Vec<Vec2> = p.iter().map(|q| Vec2::new(q.dot(u), q.dot(v))).collect();
            for t in geometry::triangulate(&flat) {
                data.triangle(t.map(|i| p[i]), n, |q| crate::uv::project(q, n));
            }
        }
        data
    }

    #[test]
    fn every_stair_piece_is_closed() {
        for kind in StairKind::ALL {
            for solid in [true, false] {
                for rail in RailStyle::ALL {
                    let stair = Stair {
                        kind,
                        solid,
                        rail,
                        left: true,
                        ..default()
                    };
                    for piece in stair.pieces() {
                        assert_manifold(&[mesh(&piece)]);
                    }
                }
            }
        }
    }

    fn railed(kind: StairKind, rail: RailStyle) -> Stair {
        Stair {
            kind,
            rail,
            left: true,
            ..default()
        }
    }

    /// The owner's spiral: W 1, H 3, 35 steps, tread 0.18.
    fn owner() -> Stair {
        Stair {
            kind: StairKind::Spiral,
            width: 1.0,
            height: 3.0,
            steps: 35,
            tread: 0.18,
            ..railed(StairKind::Spiral, RailStyle::Balusters)
        }
    }

    fn cases() -> Vec<(String, Stair)> {
        let mut out = Vec::new();
        for solid in [true, false] {
            for rail in RailStyle::ALL {
                for clockwise in [false, true] {
                    for right in [true, false] {
                        let s = Stair {
                            solid,
                            rail,
                            clockwise,
                            right,
                            ..owner()
                        };
                        out.push((
                            format!("owner {solid} {rail:?} cw={clockwise} outer={right}"),
                            s,
                        ));
                    }
                }
                out.push((
                    format!("straight {solid} {rail:?}"),
                    Stair {
                        solid,
                        ..railed(StairKind::Straight, rail)
                    },
                ));
                for (name, steps, height, tread) in [
                    ("spiral under a turn", 12, 2.1, 0.28),
                    ("few steps", 3, 0.6, 0.3),
                    ("many steps", 60, 9.0, 0.25),
                    ("one step", 1, 0.2, 0.3),
                ] {
                    for kind in StairKind::ALL {
                        out.push((
                            format!("{kind:?} {name} {solid} {rail:?}"),
                            Stair {
                                steps,
                                height,
                                tread,
                                solid,
                                ..railed(kind, rail)
                            },
                        ));
                    }
                }
            }
        }
        out
    }

    #[test]
    fn stair_parts_are_closed_and_clear_of_each_other() {
        let mut report = Report::default();
        for (name, stair) in cases() {
            let parts: Vec<_> = stair.pieces().iter().map(of_solid).collect();
            report.add(name, &parts, true);
        }
        report.finish();
    }

    #[test]
    fn a_new_stair_has_no_railing() {
        assert_eq!(Stair::default().rail, RailStyle::None);
        assert_eq!(
            crate::mass::MassDefaults::default().stair.rail,
            RailStyle::None
        );
        assert!(!crate::mass::design::House::default().rail);
        for kind in StairKind::ALL {
            let stair = Stair { kind, ..default() };
            // Only the flight, or the steps and the newel post.
            let posts = usize::from(kind == StairKind::Spiral);
            let steps = if posts == 1 { stair.steps as usize } else { 1 };
            assert_eq!(stair.pieces().len(), steps + posts);
        }
    }

    #[test]
    fn stair_masses_pass_validation_and_stay_editable() {
        use crate::validation::mesh::{Code, RawMesh, check};
        for kind in StairKind::ALL {
            for rail in RailStyle::ALL {
                let stair = Stair {
                    kind,
                    rail,
                    left: true,
                    ..owner()
                };
                let mass = stair.build(0);
                for f in 0..mass.faces.len() {
                    let (n, at) = (mass.normal(f), mass.centroid(f));
                    assert!(n.is_normalized(), "{kind:?} {rail:?} face {f}");
                    for &i in &mass.faces[f] {
                        let off = (mass.vertices[i as usize] - at).dot(n);
                        assert!(off.abs() < 1e-4, "{kind:?} {rail:?} face {f} bent {off}");
                    }
                }
                let (mesh, map) = crate::mass::build(&mass);
                let triangles: usize = mass.faces.iter().map(|f| f.len() - 2).sum();
                assert_eq!(map.faces.len(), triangles, "{kind:?} {rail:?}");
                let (raw, _) = RawMesh::read(&mesh).unwrap();
                for finding in check(&raw) {
                    // Parts that touch share edges; that is the only report.
                    assert!(
                        matches!(finding.code, Code::NonManifold | Code::DuplicateVertices),
                        "{kind:?} {rail:?} {finding:?}"
                    );
                }
                // The top of the first step can still be pushed and pulled.
                let top = (0..mass.faces.len())
                    .find(|&f| {
                        mass.normal(f).y > 0.999
                            && (mass.centroid(f).y - stair.riser()).abs() < 1e-4
                    })
                    .unwrap();
                let mut edited = mass.clone();
                assert!(edited.push_pull(top, 0.05) > 0.0, "{kind:?} {rail:?}");
            }
        }
    }

    #[test]
    fn stairs_reach_the_floor_above_exactly() {
        for kind in StairKind::ALL {
            let stair = Stair {
                kind,
                height: 3.2,
                steps: steps_for(3.2),
                rail: RailStyle::None,
                ..default()
            };
            let mass = stair.build(0);
            let top = mass.vertices.iter().map(|v| v.y).fold(f32::MIN, f32::max);
            let foot = mass.vertices.iter().map(|v| v.y).fold(f32::MAX, f32::min);
            assert!((top - 3.2).abs() < 1e-4, "{kind:?} {top}");
            assert!(foot.abs() < 1e-4);
            if kind == StairKind::Straight {
                let run = mass.vertices.iter().map(|v| v.z).fold(f32::MIN, f32::max);
                assert!((run - stair.run()).abs() < 1e-4);
            }
        }
    }

    #[test]
    fn a_stairwell_starts_where_headroom_runs_out() {
        let stair = Stair {
            height: 3.0,
            steps: 17,
            ..default()
        };
        // Underside 2.8 m up: steps above 0.7 m need the opening.
        let well = stair.well(2.8);
        let first = ((0.7 / stair.riser()).floor() + 1.0 - 1.0) * stair.tread;
        assert!((well[0].y - first).abs() < 1e-4);
        assert!((well[2].y - stair.run()).abs() < 1e-4);
    }
}
