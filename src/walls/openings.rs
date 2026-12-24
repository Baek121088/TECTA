//! Openings through walls: windows, doors, niches and round oculi with
//! flat, round, segmental or pointed heads, stepped orders (archivolts),
//! an arch ring, a sill ledge and belfry louvres.
//!
//! They are part of the wall's data, a fixed set of slots, so walls stay
//! `Copy` and every wall edit, undo, copy and level move carries them.
//! Positions run along the wall's centre line from its start, heights up
//! from its bottom. The mesh cuts them when it is built; one that no longer
//! fits (the wall got shorter or lower) is left out of the mesh and comes
//! back when the wall grows again. The data is never changed by fitting.

use std::f32::consts::{FRAC_PI_2, PI, TAU};

use bevy::prelude::*;

use super::Face;
use super::detail::DetailMesh;
use super::geometry::MeshData;

/// Opening slots per wall. One slot is a whole row (`count` repeats).
pub const MAX_OPENINGS: usize = 8;
/// Solid wall kept beside the wall's ends and between openings.
pub const PIER: f32 = 0.05;
/// Solid wall kept above the highest point of an opening.
pub const LINTEL: f32 = 0.05;
/// Wall kept behind a niche.
pub const SKIN: f32 = 0.02;
/// How far rings and sill ledges stand proud of the face.
pub const RELIEF: f32 = 0.035;
const LEDGE_HEIGHT: f32 = 0.07;
const LEDGE_OUT: f32 = 0.06;
const LEDGE_OVER: f32 = 0.06;
/// How far a balcony runs past each side of its opening.
const BALCONY_OVER: f32 = 0.3;
const BALCONY_SLAB: f32 = 0.15;
const BALCONY: Color = Color::srgb(0.74, 0.71, 0.65);
/// Points along an arched head (odd, so a pointed head has its apex).
const ARC_POINTS: usize = 17;
const CIRCLE_POINTS: usize = 32;

const RING: Color = Color::srgb(0.47, 0.24, 0.18);
const LEDGE: Color = Color::srgb(0.78, 0.75, 0.69);
const LOUVRE: Color = Color::srgb(0.33, 0.29, 0.25);

/// The shape of an opening's top.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Head {
    Flat,
    /// Semicircle.
    #[default]
    Round,
    /// Part of a circle, flatter than a semicircle.
    Segmental,
    /// Two arcs meeting at an apex (Gothic).
    Pointed,
    /// A round window (oculus): the width is its diameter.
    Circle,
}

impl Head {
    pub const ALL: [Head; 5] = [
        Head::Flat,
        Head::Round,
        Head::Segmental,
        Head::Pointed,
        Head::Circle,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Flat => "Flat",
            Self::Round => "Round",
            Self::Segmental => "Segmental",
            Self::Pointed => "Pointed",
            Self::Circle => "Oculus",
        }
    }

    /// Default rise for heads that have one, as a fraction of the width.
    pub fn default_rise(self) -> f32 {
        match self {
            Self::Segmental => 0.2,
            Self::Pointed => 0.87,
            _ => 0.5,
        }
    }

    /// Whether the rise can be set.
    pub fn has_rise(self) -> bool {
        matches!(self, Self::Segmental | Self::Pointed)
    }

    /// The rise's allowed range, as a fraction of the width.
    pub fn rise_range(self) -> (f32, f32) {
        match self {
            Self::Segmental => (0.05, 0.5),
            Self::Pointed => (0.5, 1.5),
            _ => (0.5, 0.5),
        }
    }
}

/// One opening, or a row of equal openings.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Opening {
    pub enabled: bool,
    /// Centre of the first opening, along the centre line from the start.
    pub at: f32,
    pub width: f32,
    /// Bottom above the wall's base (an oculus: its lowest point).
    pub sill: f32,
    /// From the bottom to the top of the head (not used by an oculus).
    pub height: f32,
    pub head: Head,
    /// Rise of a segmental or pointed head, as a fraction of the width.
    pub rise: f32,
    /// The side that gets the orders, the ring and the ledge.
    pub front: Face,
    /// Stepped reveals on the front, each `step` wider, higher and deeper.
    pub orders: u32,
    pub step: f32,
    /// Width of the arch ring around the head; 0 for none.
    pub ring: f32,
    /// A projecting sill ledge under the opening.
    pub ledge: bool,
    /// Slanted slats across the opening, as in a belfry.
    pub louvres: bool,
    /// A niche `depth` deep instead of a hole through the wall.
    pub blind: bool,
    pub depth: f32,
    /// Openings in the row, `spacing` apart centre to centre.
    pub count: u32,
    pub spacing: f32,
    /// A balcony on the front face at the opening's sill: a platform on
    /// corbels, `balcony_depth` deep, railed on its open sides.
    pub balcony: bool,
    pub balcony_depth: f32,
    pub balcony_rail: super::railing::RailStyle,
}

impl Default for Opening {
    fn default() -> Self {
        Self {
            enabled: false,
            at: 0.0,
            width: 0.9,
            sill: 0.9,
            height: 1.8,
            head: Head::Round,
            rise: Head::Round.default_rise(),
            front: Face::Left,
            orders: 0,
            step: 0.11,
            ring: 0.0,
            ledge: false,
            louvres: false,
            blind: false,
            depth: 0.1,
            count: 1,
            spacing: 1.8,
            balcony: false,
            balcony_depth: 0.9,
            balcony_rail: super::railing::RailStyle::Balusters,
        }
    }
}

impl Opening {
    /// From the lowest to the highest point.
    pub fn tall(&self) -> f32 {
        if self.head == Head::Circle {
            self.width
        } else {
            self.height
        }
    }

    fn half(&self) -> f32 {
        (self.width * 0.5).max(0.025)
    }

    /// Centres of the row's openings along the wall.
    pub fn centres(&self) -> impl Iterator<Item = f32> + '_ {
        (0..self.count.max(1)).map(move |k| self.at + k as f32 * self.spacing)
    }

    /// Half of the room one opening takes along the wall with `orders`
    /// orders: its width, the orders, and the ring or the ledge.
    pub fn reach(&self, orders: u32) -> f32 {
        let dressing = self
            .ring
            .max(0.0)
            .max(if self.ledge && self.head != Head::Circle {
                LEDGE_OVER
            } else {
                0.0
            })
            .max(if self.balcony && self.head != Head::Circle {
                BALCONY_OVER
            } else {
                0.0
            });
        self.half() + orders as f32 * self.step.max(0.0) + dressing
    }

    /// The opening's outline in (along, up), its bottom centre at (0, 0).
    #[cfg(test)]
    fn outline(&self) -> Vec<Vec2> {
        contour(0.0, self.half(), 0.0, arcs(self, 0.0), 0.0)
    }
}

/// The openings of one wall.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WallOpenings(pub [Opening; MAX_OPENINGS]);

impl Default for WallOpenings {
    fn default() -> Self {
        Self([Opening::default(); MAX_OPENINGS])
    }
}

impl WallOpenings {
    pub fn is_empty(&self) -> bool {
        self.0.iter().all(|o| !o.enabled)
    }

    /// Enabled openings with their slots.
    pub fn iter(&self) -> impl Iterator<Item = (usize, &Opening)> {
        self.0.iter().enumerate().filter(|(_, o)| o.enabled)
    }

    /// Puts `opening` in the first free slot.
    pub fn add(&mut self, opening: Opening) -> Option<usize> {
        let slot = self.0.iter().position(|o| !o.enabled)?;
        self.0[slot] = Opening {
            enabled: true,
            ..opening
        };
        Some(slot)
    }

    pub fn remove(&mut self, slot: usize) {
        if let Some(o) = self.0.get_mut(slot) {
            o.enabled = false;
        }
    }
}

/// Where a point of a wall's centre line is along it: distance from the
/// start of piece `start`→`end`, plus `offset` for the pieces before it.
/// On an arc piece, points are placed by their angle about the centre, so
/// both faces' corners at a joint between pieces get the same position.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Param {
    offset: f32,
    start: Vec2,
    end: Vec2,
    centre: Option<Vec2>,
}

impl Param {
    pub(crate) fn new(offset: f32, start: Vec2, end: Vec2, centre: Option<Vec2>) -> Self {
        Self {
            offset,
            start,
            end,
            centre,
        }
    }

    pub(crate) fn t(&self, p: Vec2) -> f32 {
        let length = self.start.distance(self.end);
        if length < 1e-9 {
            return self.offset;
        }
        if let Some(c) = self.centre {
            let (a, b, q) = (self.start - c, self.end - c, p - c);
            let sweep = a.perp_dot(b).atan2(a.dot(b));
            if sweep.abs() > 1e-6 {
                let angle = a.perp_dot(q).atan2(a.dot(q));
                return self.offset + length * angle / sweep;
            }
        }
        self.offset + (p - self.start).dot((self.end - self.start) / length)
    }
}

/// A straight run of one of the wall's long faces, with the positions
/// along the wall of its ends.
#[derive(Clone, Copy, Debug)]
pub(crate) struct SideEdge {
    pub a: Vec2,
    pub b: Vec2,
    pub ta: f32,
    pub tb: f32,
}

/// A wall's long faces as openings see them: where each point along the
/// wall lies on either face, and the room openings have.
#[derive(Clone, Debug, Default)]
pub struct Frame {
    /// Bottom of the wall.
    pub lo: f32,
    /// Usable heights: clear of the bevels along the bottom and top.
    pub bottom: f32,
    pub top: f32,
    /// Positions along the wall where both faces exist.
    pub free: (f32, f32),
    pub thickness: f32,
    /// Face runs of the Left and Right faces, by position.
    sides: [Vec<SideEdge>; 2],
    /// Ends of every face run: where a face bends.
    joints: Vec<f32>,
}

fn side_index(face: Face) -> Option<usize> {
    match face {
        Face::Left => Some(0),
        Face::Right => Some(1),
        _ => None,
    }
}

/// The other long face.
pub fn opposite(face: Face) -> Face {
    match face {
        Face::Right => Face::Left,
        _ => Face::Right,
    }
}

impl Frame {
    pub(crate) fn new(
        lo: f32,
        (bottom, top): (f32, f32),
        thickness: f32,
        mut sides: [Vec<SideEdge>; 2],
    ) -> Self {
        let mut joints = Vec::new();
        let mut ranges = [(f32::INFINITY, f32::NEG_INFINITY); 2];
        for (side, range) in sides.iter_mut().zip(&mut ranges) {
            side.retain(|e| (e.tb - e.ta).abs() > 1e-6 && e.a.is_finite() && e.b.is_finite());
            side.sort_by(|x, y| x.ta.min(x.tb).total_cmp(&y.ta.min(y.tb)));
            for e in side.iter() {
                range.0 = range.0.min(e.ta.min(e.tb));
                range.1 = range.1.max(e.ta.max(e.tb));
                joints.extend([e.ta, e.tb]);
            }
        }
        joints.sort_by(f32::total_cmp);
        joints.dedup_by(|a, b| (*a - *b).abs() < 1e-5);
        let free = (ranges[0].0.max(ranges[1].0), ranges[0].1.min(ranges[1].1));
        Self {
            lo,
            bottom,
            top,
            free: if free.0 < free.1 { free } else { (0.0, 0.0) },
            thickness,
            sides,
            joints,
        }
    }

    /// Where the Left and Right faces start and end, in plan: the corners
    /// that a joined wall moves.
    pub(crate) fn corners(&self) -> Option<[Vec2; 4]> {
        let ends = |side: &[SideEdge]| {
            let (first, last) = (side.first()?, side.last()?);
            Some([
                if first.ta < first.tb {
                    first.a
                } else {
                    first.b
                },
                if last.ta < last.tb { last.b } else { last.a },
            ])
        };
        let ([a, b], [c, d]) = (ends(&self.sides[0])?, ends(&self.sides[1])?);
        Some([a, b, c, d])
    }

    fn run(&self, face: Face, t: f32) -> Option<&SideEdge> {
        let side = &self.sides[side_index(face)?];
        side.iter()
            .find(|e| t >= e.ta.min(e.tb) - 1e-5 && t <= e.ta.max(e.tb) + 1e-5)
    }

    /// The point of `face` at `t` along the wall, in plan.
    pub fn point(&self, face: Face, t: f32) -> Option<Vec2> {
        let e = self.run(face, t)?;
        Some(e.a.lerp(e.b, (t - e.ta) / (e.tb - e.ta)))
    }

    /// The face's direction of increasing `t`, in plan.
    pub fn tangent(&self, face: Face, t: f32) -> Option<Vec2> {
        let e = self.run(face, t)?;
        Some(((e.b - e.a) * (e.tb - e.ta).signum()).normalize_or_zero())
    }

    /// The point `z` deep into the wall from the `front` face, at `t` along
    /// it and height `y`. Negative `z` stands in front of the face.
    pub fn at(&self, front: Face, t: f32, y: f32, z: f32) -> Option<Vec3> {
        let f = self.point(front, t)?;
        let b = self.point(opposite(front), t)?;
        let p = f + (b - f) * (z / self.thickness.max(1e-4));
        Some(Vec3::new(p.x, y, p.y))
    }

    /// Horizontal direction out of `face` at `t`.
    pub fn normal(&self, face: Face, t: f32) -> Vec3 {
        self.outward(face, t)
    }

    /// Horizontal direction out of the `front` face at `t`.
    fn outward(&self, front: Face, t: f32) -> Vec3 {
        match (self.point(front, t), self.point(opposite(front), t)) {
            (Some(f), Some(b)) => {
                let d = (f - b).normalize_or_zero();
                Vec3::new(d.x, 0.0, d.y)
            }
            _ => Vec3::ZERO,
        }
    }

    /// The nearest face run to plan point `p`: its face, the position
    /// along the wall, and the distance.
    pub fn locate(&self, p: Vec2) -> Option<(Face, f32, f32)> {
        let mut best: Option<(Face, f32, f32)> = None;
        for (face, side) in [Face::Left, Face::Right].into_iter().zip(&self.sides) {
            for e in side {
                let d = e.b - e.a;
                let f = ((p - e.a).dot(d) / d.length_squared().max(1e-12)).clamp(0.0, 1.0);
                let distance = p.distance(e.a + d * f);
                if best.is_none_or(|(_, _, b)| distance < b) {
                    best = Some((face, e.ta + (e.tb - e.ta) * f, distance));
                }
            }
        }
        best
    }

    /// Ends of the face runs between `a` and `b` (exclusive).
    fn joints_between(&self, a: f32, b: f32) -> impl Iterator<Item = f32> + '_ {
        let (lo, hi) = (a.min(b), a.max(b));
        self.joints
            .iter()
            .copied()
            .filter(move |t| *t > lo + 1e-5 && *t < hi - 1e-5)
    }
}

/// The head's circles for an opening of half width `h` with its bottom at
/// `b`: everything an outline needs besides its offset.
#[derive(Clone, Copy, Debug)]
enum Arcs {
    /// Top at `s`.
    Flat { s: f32 },
    /// Springing at `s`, centre (c, s), radius h.
    Round { s: f32 },
    /// Springing at `s`, centre (c, cy), radius r.
    Segmental { cy: f32, r: f32 },
    /// Springing at `s`; the right arc's centre is (c + h − r, s), the
    /// left's (c − h + r, s).
    Pointed { s: f32, r: f32 },
    /// Centre (c, cy), radius h.
    Circle { cy: f32 },
}

fn arcs(o: &Opening, b: f32) -> Arcs {
    let h = o.half();
    let w = 2.0 * h;
    let height = o.height.max(0.05);
    let (lo, hi) = o.head.rise_range();
    match o.head {
        Head::Flat => Arcs::Flat { s: b + height },
        Head::Round => Arcs::Round {
            s: b + (height - h).max(0.0),
        },
        Head::Segmental => {
            let f = o.rise.clamp(lo, hi) * w;
            let s = b + (height - f).max(0.0);
            let r = (h * h + f * f) / (2.0 * f);
            Arcs::Segmental { cy: s + f - r, r }
        }
        Head::Pointed => {
            let f = o.rise.clamp(lo, hi) * w;
            let s = b + (height - f).max(0.0);
            Arcs::Pointed {
                s,
                r: (h * h + f * f) / (2.0 * h),
            }
        }
        Head::Circle => Arcs::Circle { cy: b + h },
    }
}

/// Springing height: where the head starts.
fn springing(arcs: Arcs, h: f32) -> f32 {
    match arcs {
        Arcs::Flat { s } | Arcs::Round { s } | Arcs::Pointed { s, .. } => s,
        Arcs::Segmental { cy, r } => cy + (r * r - h * h).max(0.0).sqrt(),
        Arcs::Circle { cy } => cy,
    }
}

/// Head from the top of the right jamb to the top of the left, for an
/// outline `e` wider all round.
fn head(c: f32, h: f32, arcs: Arcs, e: f32) -> Vec<Vec2> {
    let he = h + e;
    let n = ARC_POINTS - 1;
    match arcs {
        Arcs::Flat { s } => vec![Vec2::new(c + he, s + e), Vec2::new(c - he, s + e)],
        Arcs::Round { s } => (0..=n)
            .map(|k| {
                let a = PI * k as f32 / n as f32;
                Vec2::new(c + he * a.cos(), s + he * a.sin())
            })
            .collect(),
        Arcs::Segmental { cy, r } => {
            let re = r + e;
            let a0 = (re * re - he * he).max(0.0).sqrt().atan2(he);
            (0..=n)
                .map(|k| {
                    let a = a0 + (PI - 2.0 * a0) * k as f32 / n as f32;
                    Vec2::new(c + re * a.cos(), cy + re * a.sin())
                })
                .collect()
        }
        Arcs::Pointed { s, r } => {
            let re = r + e;
            let apex = ((r - h) / re).clamp(-1.0, 1.0).acos();
            let half = n / 2;
            let mut points: Vec<Vec2> = (0..=half)
                .map(|k| {
                    let a = apex * k as f32 / half as f32;
                    Vec2::new(c + h - r + re * a.cos(), s + re * a.sin())
                })
                .collect();
            points.extend((0..half).rev().map(|k| {
                let a = apex * k as f32 / half as f32;
                Vec2::new(c - h + r - re * a.cos(), s + re * a.sin())
            }));
            points
        }
        Arcs::Circle { cy } => (0..CIRCLE_POINTS)
            .map(|k| {
                let a = -FRAC_PI_2 + TAU * k as f32 / CIRCLE_POINTS as f32;
                Vec2::new(c + he * a.cos(), cy + he * a.sin())
            })
            .collect(),
    }
}

/// Outline of an opening `e` wider all round, counter-clockwise in
/// (along, up): bottom left, bottom right, then the head from right to
/// left. An oculus is just its circle.
fn contour(c: f32, h: f32, b: f32, arcs: Arcs, e: f32) -> Vec<Vec2> {
    if matches!(arcs, Arcs::Circle { .. }) {
        return head(c, h, arcs, e);
    }
    let mut points = vec![Vec2::new(c - h - e, b), Vec2::new(c + h + e, b)];
    points.extend(head(c, h, arcs, e));
    points
}

/// One opening of a row as the mesh cuts it.
#[derive(Clone, Debug)]
pub struct Cut {
    pub slot: usize,
    /// Set when this cut comes from a wall-attached [`super::fixtures::WallFixture`]
    /// rather than a wall opening slot.
    pub fixture: Option<crate::scene::ObjectId>,
    pub front: Face,
    pub bottom: f32,
    /// Outlines from the opening itself (0) out to the outermost order,
    /// as (along, up).
    pub orders: Vec<Vec<Vec2>>,
    /// The outermost outline with the ring: what the opening covers on its
    /// front face.
    pub outline: Vec<Vec2>,
    step: f32,
    /// How deep the innermost order goes: the thickness when through.
    end: f32,
    through: bool,
    circle: bool,
    /// Outline points where the reveal shades smoothly.
    smooth: Vec<bool>,
    ring: Option<(Vec<Vec2>, Vec<Vec2>)>,
    ledge: Option<(f32, f32)>,
    louvres: Option<(f32, f32)>,
    /// From, to, depth and railing of a balcony.
    balcony: Option<(f32, f32, f32, super::railing::RailStyle)>,
}

impl Cut {
    /// All the room it takes on the wall's faces.
    fn room(&self) -> Rect {
        let mut room = Rect::from_corners(self.outline[0], self.outline[0]);
        for p in &self.outline {
            room = room.union_point(*p);
        }
        if self.balcony.is_some() {
            room.min.y -= BALCONY_SLAB;
        } else if self.ledge.is_some() {
            room.min.y -= LEDGE_HEIGHT;
        }
        room
    }

    /// Whether (t, y) lies on the opening, its orders or its ring.
    pub fn contains(&self, t: f32, y: f32) -> bool {
        // A line through a corner of the outline crosses none of its edges:
        // look right beside it.
        [t, t + 1e-4, t - 1e-4]
            .into_iter()
            .find_map(|t| Some((t, span(&self.outline, t)?)))
            .is_some_and(|(t, (lo, hi))| y >= lo.y(t) - 1e-4 && y <= hi.y(t) + 1e-4)
    }
}

/// A wall's faces and fitted openings as of its last rebuild, for picking
/// and outlines. Generated with the mesh, never saved.
#[derive(Component, Clone, Debug, Default)]
pub struct OpeningFrame {
    pub frame: Frame,
    pub cuts: Vec<Cut>,
}

impl OpeningFrame {
    /// The face nearest a point on the wall, the position along the wall
    /// and the height.
    pub fn locate(&self, p: Vec3) -> Option<(Face, f32, f32)> {
        let (face, t, _) = self.frame.locate(Vec2::new(p.x, p.z))?;
        Some((face, t, p.y))
    }

    /// The opening covering (t, y), if any (wall-slot openings only).
    pub fn cut_at(&self, t: f32, y: f32) -> Option<&Cut> {
        self.cuts
            .iter()
            .find(|c| c.fixture.is_none() && c.slot < MAX_OPENINGS && c.contains(t, y))
    }

    /// Where `ray` goes into an opening: the point on the wall's face, which
    /// way that face looks, and how far off it is. There is no wall to hit.
    pub(crate) fn entry(&self, ray: Ray3d) -> Option<(Vec3, Vec3, f32)> {
        self.cuts
            .iter()
            .filter(|c| c.fixture.is_none() && c.slot < MAX_OPENINGS)
            .flat_map(|c| [(c, Face::Left), (c, Face::Right)])
            .filter_map(|(c, face)| {
                let room = c.room();
                let middle = self.frame.at(face, room.center().x, room.center().y, 0.0)?;
                let normal = self.frame.normal(face, room.center().x);
                if normal.dot(*ray.direction) >= 0.0 {
                    return None;
                }
                let d = ray.intersect_plane(middle, InfinitePlane3d::new(normal))?;
                let p = ray.get_point(d);
                let (_, t, y) = self.locate(p)?;
                c.contains(t, y).then_some((p, normal, d))
            })
            .min_by(|a, b| a.2.total_cmp(&b.2))
    }

    /// The cut generated for wall-attached fixture `id`, if it fitted.
    pub fn fixture_cut(&self, id: crate::scene::ObjectId) -> Option<&Cut> {
        self.cuts.iter().find(|c| c.fixture == Some(id))
    }
}

/// The height above the wall's base that new windows get, when it is set;
/// without it they go where the pointer is.
#[derive(Resource, Clone, Copy, Debug, Default, PartialEq)]
pub struct SillLock(pub Option<f32>);

impl OpeningFrame {
    /// The sill an opening of a height takes when its lower edge is held at
    /// `want` above the wall's base: level with another opening nearby, on
    /// the floor when close to it, or else on the grid.
    pub(crate) fn sill(&self, want: f32, tall: f32, step: Option<f32>, own: Option<usize>) -> f32 {
        let highest = (self.frame.top - LINTEL - self.frame.lo - tall).max(0.0);
        let Some(step) = step else {
            return want.clamp(0.0, highest);
        };
        // What is as tall as a door stands on the floor more readily.
        let floor = if tall > 1.8 { 0.6 } else { 0.25 };
        let level = self
            .cuts
            .iter()
            .filter(|c| c.fixture != Some(PREVIEWED))
            .filter(|c| c.fixture.is_some() || Some(c.slot) != own)
            .map(|c| c.bottom - self.frame.lo)
            .filter(|s| (s - want).abs() < 0.12)
            .min_by(|a, b| (a - want).abs().total_cmp(&(b - want).abs()));
        let sill = match level {
            Some(level) => level,
            None if want < floor => 0.0,
            None => (want / step).round() * step,
        };
        sill.clamp(0.0, highest)
    }

    /// The sill of a new opening whose middle is held at height `y`.
    pub(crate) fn sill_at(&self, y: f32, tall: f32, step: Option<f32>, lock: SillLock) -> f32 {
        lock.0
            .unwrap_or_else(|| self.sill(y - self.frame.lo - tall * 0.5, tall, step, None))
    }
}

/// Stands for the opening being previewed among a wall's fixtures.
const PREVIEWED: crate::scene::ObjectId = crate::scene::ObjectId(u64::MAX);

/// An opening a wall shows before it is there: the wall really is cut, but
/// its data stays as it is. The tool asks again every frame.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Hole {
    pub wall: Entity,
    pub opening: Opening,
    /// A point of the face it is cut in, and the direction out of it. The
    /// pointer is followed on this plane, as the hole itself has no surface.
    pub plane: (Vec3, Vec3),
}

#[derive(Resource, Default)]
pub(crate) struct HolePreview {
    pub want: Option<Hole>,
    /// What the walls were last built with.
    pub shown: Option<Hole>,
}

impl HolePreview {
    /// Adds the opening to those of `wall`'s fixtures.
    pub(super) fn cut(
        &self,
        wall: Entity,
        id: crate::scene::ObjectId,
        extra: &mut std::collections::HashMap<
            crate::scene::ObjectId,
            Vec<(crate::scene::ObjectId, Opening)>,
        >,
    ) {
        if let Some(hole) = self.shown.as_ref().filter(|h| h.wall == wall) {
            extra.entry(id).or_default().push((PREVIEWED, hole.opening));
        }
    }

    /// Where `ray` meets the face the previewed hole is cut in, if that is
    /// inside the hole: the wall, the point and the distance.
    pub fn hit(
        &self,
        ray: Ray3d,
        frame: impl Fn(Entity) -> Option<OpeningFrame>,
    ) -> Option<(Entity, Vec3, f32)> {
        let hole = self.shown.as_ref()?;
        let d = ray.intersect_plane(hole.plane.0, InfinitePlane3d::new(hole.plane.1))?;
        let p = ray.get_point(d);
        let frame = frame(hole.wall)?;
        let (_, t, y) = frame.locate(p)?;
        frame
            .cuts
            .iter()
            .any(|c| c.fixture == Some(PREVIEWED) && c.contains(t, y))
            .then_some((hole.wall, p, d))
    }
}

/// Why an opening has no place on a wall.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoRoom {
    Taller,
    Wider,
    Taken,
    Edge,
    Full,
}

impl NoRoom {
    pub fn label(self) -> &'static str {
        match self {
            Self::Taller => "Taller than this wall",
            Self::Wider => "Wider than this wall",
            Self::Taken => "Another opening is in the way",
            Self::Edge => "Too close to the end of the wall",
            Self::Full => "This wall has all its opening rows: pick one to change it",
        }
    }
}

/// How `opening` would be cut beside what the wall has already, or why not.
pub(crate) fn try_fit(
    frame: &OpeningFrame,
    openings: &WallOpenings,
    opening: &Opening,
) -> Result<Vec<Cut>, NoRoom> {
    let taken: Vec<Rect> = frame
        .cuts
        .iter()
        .filter(|c| c.fixture.is_some_and(|id| id != PREVIEWED))
        .map(Cut::room)
        .collect();
    let cuts: Vec<Cut> = resolve_all(&frame.frame, openings, &[(PREVIEWED, *opening)])
        .into_iter()
        .filter(|c| c.fixture == Some(PREVIEWED))
        .filter(|c| {
            let own = c.room();
            taken.iter().all(|t| !crowded(t, &own))
        })
        .collect();
    if !cuts.is_empty() {
        return Ok(cuts);
    }
    if !preview(&frame.frame, opening).is_empty() {
        return Err(NoRoom::Taken);
    }
    let (left, right) = frame.frame.free;
    if 2.0 * opening.reach(opening.orders) > right - left - 2.0 * PIER {
        return Err(NoRoom::Wider);
    }
    let middle = Opening {
        at: (left + right) * 0.5,
        count: 1,
        ..*opening
    };
    Err(if preview(&frame.frame, &middle).is_empty() {
        NoRoom::Taller
    } else {
        NoRoom::Edge
    })
}

/// The outline of `opening` on the plane its face has at `at`, whether it
/// fits there or not.
pub(crate) fn loose_outline(
    frame: &Frame,
    opening: &Opening,
    (point, normal): (Vec3, Vec3),
    at: (f32, f32),
) -> Vec<Vec3> {
    let along = frame
        .tangent(opening.front, at.0)
        .map_or(Vec3::X, |t| Vec3::new(t.x, 0.0, t.y));
    let shape = arcs(opening, frame.lo + opening.sill);
    contour(
        opening.at,
        opening.half(),
        frame.lo + opening.sill,
        shape,
        0.0,
    )
    .iter()
    .map(|p| point + along * (p.x - at.0) + Vec3::Y * (p.y - at.1) + normal * 0.01)
    .collect()
}

/// A flat pane filling `cut`, halfway into the wall.
pub(crate) fn pane(frame: &Frame, cut: &Cut) -> Vec<Vec3> {
    cut.orders[0]
        .iter()
        .filter_map(|p| frame.at(cut.front, p.x, p.y, cut.end * 0.5))
        .collect()
}

/// A mesh of flat outlines.
pub(crate) fn sheets(outlines: &[Vec<Vec3>]) -> Mesh {
    let mut data = MeshData::default();
    for points in outlines.iter().filter(|p| p.len() >= 3) {
        let up = Vec3::Y;
        let along = (points[1] - points[0]).normalize_or(Vec3::X);
        let flat: Vec<Vec2> = points
            .iter()
            .map(|p| Vec2::new((*p - points[0]).dot(along), (*p - points[0]).dot(up)))
            .collect();
        let n = along.cross(up).normalize_or(Vec3::Z);
        for [a, b, c] in super::geometry::triangulate(&flat) {
            data.triangle([points[a], points[b], points[c]], n, |p| p.xy());
        }
    }
    super::build_mesh(data)
}

/// Fits a wall's openings into `frame`: every opening that has room, in
/// slot order; one that overlaps an earlier one or runs off the wall is
/// left out.
pub fn resolve(frame: &Frame, openings: &WallOpenings) -> Vec<Cut> {
    resolve_all(frame, openings, &[])
}

/// Fits a wall's own openings plus any attached fixture openings `(fixture_id, opening)`.
pub fn resolve_all(
    frame: &Frame,
    openings: &WallOpenings,
    extra: &[(crate::scene::ObjectId, Opening)],
) -> Vec<Cut> {
    let mut cuts: Vec<Cut> = Vec::new();
    let thickness = frame.thickness;
    if frame.free.1 - frame.free.0 < 0.05 || thickness <= 0.0 {
        return cuts;
    }
    let items = openings.iter().map(|(slot, o)| (slot, None, *o)).chain(
        extra
            .iter()
            .filter(|(_, o)| o.enabled)
            .map(|(id, o)| (usize::MAX, Some(*id), *o)),
    );
    for (slot, fixture, o) in items {
        let o = &o;
        let h = o.half();
        let circle = o.head == Head::Circle;
        let through = !o.blind;
        let end = if through {
            thickness
        } else {
            o.depth.clamp(0.01, (thickness - SKIN).max(0.01))
        };
        let step = o.step.max(0.0);
        let orders = if step > 0.005 {
            o.orders.min(((end - 0.01) / step).floor().max(0.0) as u32)
        } else {
            0
        };
        let e = orders as f32 * step;
        let ring = o.ring.max(0.0);
        let reach = o.reach(orders);
        // Heights relative to the bottom, which can then move to fit.
        let probe = arcs(o, 0.0);
        let top = contour(0.0, h, 0.0, probe, e + ring)
            .iter()
            .map(|p| p.y)
            .fold(0.0f32, f32::max);
        let below = if circle { e + ring } else { 0.0 };
        let lowest = frame.bottom + below;
        let highest = frame.top - LINTEL - top;
        if highest < lowest - 1e-5 {
            continue;
        }
        let b = (frame.lo + o.sill).clamp(lowest, highest.max(lowest));
        let shape = arcs(o, b);
        for c in o.centres() {
            let (left, right) = (c - reach, c + reach);
            if left < frame.free.0 + PIER || right > frame.free.1 - PIER {
                continue;
            }
            let outlines: Vec<Vec<Vec2>> = (0..=orders)
                .map(|k| contour(c, h, b, shape, k as f32 * step))
                .collect();
            let n = outlines[0].len();
            let apex = matches!(shape, Arcs::Pointed { .. }).then_some(2 + (ARC_POINTS - 1) / 2);
            let smooth = (0..n)
                .map(|i| {
                    if circle {
                        true
                    } else {
                        !matches!(shape, Arcs::Flat { .. }) && i > 2 && i + 1 < n && Some(i) != apex
                    }
                })
                .collect();
            let band = (ring > 0.005).then(|| (head(c, h, shape, e), head(c, h, shape, e + ring)));
            let balcony =
                (o.balcony && !circle && b - BALCONY_SLAB >= frame.bottom - 1e-5).then(|| {
                    let over = (e + BALCONY_OVER).max(o.ring.max(0.0));
                    (
                        c - h - over,
                        c + h + over,
                        o.balcony_depth.clamp(0.2, 5.0),
                        o.balcony_rail,
                    )
                });
            let ledge = (o.ledge
                && !circle
                && balcony.is_none()
                && b - LEDGE_HEIGHT >= frame.bottom - 1e-5)
                .then_some((c - h - e - LEDGE_OVER, c + h + e + LEDGE_OVER));
            let spring = springing(shape, h);
            let louvres = (o.louvres && !circle && spring - b > 0.2).then_some((b, spring));
            let cut = Cut {
                slot,
                fixture,
                front: o.front,
                bottom: b,
                outline: contour(c, h, b, shape, e + ring),
                orders: outlines,
                step,
                end,
                through,
                circle,
                smooth,
                ring: band,
                ledge,
                louvres,
                balcony,
            };
            let own = cut.room();
            if cuts.iter().all(|c| !crowded(&c.room(), &own)) {
                cuts.push(cut);
            }
        }
    }
    cuts
}

/// Whether two openings leave no wall between them.
fn crowded(a: &Rect, b: &Rect) -> bool {
    let near = a.inflate(PIER - 1e-5);
    near.min.x < b.max.x && near.max.x > b.min.x && near.min.y < b.max.y && near.max.y > b.min.y
}

/// The holes in the Left and Right faces, as (along, up) outlines.
pub(crate) fn holes(cuts: &[Cut]) -> [Vec<Vec<Vec2>>; 2] {
    let mut holes = [Vec::new(), Vec::new()];
    for cut in cuts {
        let (Some(front), Some(back)) = (side_index(cut.front), side_index(opposite(cut.front)))
        else {
            continue;
        };
        holes[front].push(cut.orders.last().unwrap().clone());
        if cut.through {
            holes[back].push(cut.orders[0].clone());
        }
    }
    holes
}

/// Holes of one face run from `a` (at `ta` along the wall) to `b` (at
/// `tb`), `length` long, mapped to the run's own (distance from `a`, up).
pub(crate) fn on_run(holes: &[Vec<Vec2>], ta: f32, tb: f32, length: f32) -> Vec<Vec<Vec2>> {
    if (tb - ta).abs() < 1e-6 {
        return Vec::new();
    }
    let (lo, hi) = (ta.min(tb), ta.max(tb));
    let scale = length / (tb - ta);
    holes
        .iter()
        .filter(|hole| {
            let (a, b) = x_range(hole);
            b > lo && a < hi
        })
        .map(|hole| {
            hole.iter()
                .map(|p| Vec2::new((p.x - ta) * scale, p.y))
                .collect()
        })
        .collect()
}

fn x_range(points: &[Vec2]) -> (f32, f32) {
    points
        .iter()
        .fold((f32::INFINITY, f32::NEG_INFINITY), |(a, b), p| {
            (a.min(p.x), b.max(p.x))
        })
}

/// A straight edge, read as a height at any `x`.
#[derive(Clone, Copy, Debug)]
struct Seg(Vec2, Vec2);

impl Seg {
    fn y(&self, x: f32) -> f32 {
        let d = self.1.x - self.0.x;
        if d.abs() < 1e-9 {
            self.0.y.min(self.1.y)
        } else {
            self.0.y + (self.1.y - self.0.y) * (x - self.0.x) / d
        }
    }
}

/// The lower and upper edges of an outline that a vertical line at `x`
/// crosses (every opening's outline is crossed at most twice).
fn span(outline: &[Vec2], x: f32) -> Option<(Seg, Seg)> {
    let n = outline.len();
    let mut lower: Option<(f32, Seg)> = None;
    let mut upper: Option<(f32, Seg)> = None;
    for i in 0..n {
        let (p, q) = (outline[i], outline[(i + 1) % n]);
        if !(p.x.min(q.x) < x && x < p.x.max(q.x)) {
            continue;
        }
        let seg = Seg(p, q);
        let y = seg.y(x);
        if lower.is_none_or(|(l, _)| y < l) {
            lower = Some((y, seg));
        }
        if upper.is_none_or(|(u, _)| y > u) {
            upper = Some((y, seg));
        }
    }
    match (lower, upper) {
        (Some((l, lower)), Some((u, upper))) if u > l => Some((lower, upper)),
        _ => None,
    }
}

/// Whether an outline reaches into the rectangle `x0..x1` × `y0..y1`.
pub(crate) fn overlaps(outline: &[Vec2], x0: f32, x1: f32, y0: f32, y1: f32) -> bool {
    let (a, b) = x_range(outline);
    if b <= x0 || a >= x1 {
        return false;
    }
    let inset = ((x1 - x0) * 1e-3).min(1e-4);
    let xs = [x0 + inset, x1 - inset, a + inset, b - inset];
    xs.into_iter()
        .chain(outline.iter().map(|p| p.x))
        .filter(|x| *x > x0 && *x < x1)
        .any(|x| span(outline, x).is_some_and(|(lo, hi)| lo.y(x) < y1 && hi.y(x) > y0))
}

/// The outlines openings take on each face, as plan points with heights,
/// for the wall's dressing to keep clear of: by face side, +1 Left
/// (detail face A) and -1 Right.
pub fn clearances(frame: &Frame, cuts: &[Cut]) -> Vec<(f32, Vec<(Vec2, f32)>)> {
    let mut out = Vec::new();
    for cut in cuts {
        let back = opposite(cut.front);
        let faces = [(cut.front, &cut.outline), (back, &cut.orders[0])];
        for (face, outline) in faces.into_iter().take(if cut.through { 2 } else { 1 }) {
            let side = if face == Face::Left { 1.0 } else { -1.0 };
            let points = outline
                .iter()
                .filter_map(|p| frame.point(face, p.x).map(|q| (q, p.y)))
                .collect();
            out.push((side, points));
        }
    }
    out
}

/// Column breaks: `x0`, `x1` and every given x between them, sorted.
fn breaks(x0: f32, x1: f32, xs: impl Iterator<Item = f32>) -> Vec<f32> {
    let mut out = vec![x0, x1];
    out.extend(xs.filter(|x| *x > x0 && *x < x1));
    out.sort_by(f32::total_cmp);
    out.dedup_by(|a, b| (*a - *b).abs() < 1e-6);
    out
}

/// The band `x0..x1` × `y0..y1` of a face without `holes`, as quads
/// (bottom left, bottom right, top right, top left) in vertical strips.
pub(crate) fn band(x0: f32, x1: f32, y0: f32, y1: f32, holes: &[Vec<Vec2>]) -> Vec<[Vec2; 4]> {
    let xs = breaks(x0, x1, holes.iter().flatten().map(|p| p.x));
    let mut out = Vec::new();
    for w in xs.windows(2) {
        let (xa, xb) = (w[0], w[1]);
        if xb - xa < 1e-6 {
            continue;
        }
        let mid = 0.5 * (xa + xb);
        // From hole to hole upwards.
        let mut spans: Vec<(Seg, Seg)> = holes.iter().filter_map(|hole| span(hole, mid)).collect();
        spans.sort_by(|a, b| a.0.y(mid).total_cmp(&b.0.y(mid)));
        let clamp = |y: f32| y.clamp(y0, y1);
        let mut from = (y0, y0);
        for (lower, upper) in spans {
            let to = (clamp(lower.y(xa)), clamp(lower.y(xb)));
            if to.0 - from.0 > 1e-6 || to.1 - from.1 > 1e-6 {
                out.push([
                    Vec2::new(xa, from.0),
                    Vec2::new(xb, from.1),
                    Vec2::new(xb, to.1),
                    Vec2::new(xa, to.0),
                ]);
            }
            from = (clamp(upper.y(xa)), clamp(upper.y(xb)));
        }
        if from.0.min(from.1) < y1 - 1e-6 {
            out.push([
                Vec2::new(xa, from.0),
                Vec2::new(xb, from.1),
                Vec2::new(xb, y1),
                Vec2::new(xa, y1),
            ]);
        }
    }
    out
}

/// The area of `outer` without `inner`, as quads in vertical strips, with
/// extra column breaks at `extra`.
fn region(outer: &[Vec2], inner: Option<&[Vec2]>, extra: &[f32]) -> Vec<[Vec2; 4]> {
    let (x0, x1) = x_range(outer);
    let xs = breaks(
        x0,
        x1,
        outer
            .iter()
            .chain(inner.into_iter().flatten())
            .map(|p| p.x)
            .chain(extra.iter().copied()),
    );
    let mut out = Vec::new();
    for w in xs.windows(2) {
        let (xa, xb) = (w[0], w[1]);
        if xb - xa < 1e-6 {
            continue;
        }
        let mid = 0.5 * (xa + xb);
        let Some((ol, ou)) = span(outer, mid) else {
            continue;
        };
        let quad = |l: Seg, u: Seg| {
            [
                Vec2::new(xa, l.y(xa)),
                Vec2::new(xb, l.y(xb)),
                Vec2::new(xb, u.y(xb)),
                Vec2::new(xa, u.y(xa)),
            ]
        };
        match inner.and_then(|i| span(i, mid)) {
            None => out.push(quad(ol, ou)),
            Some((il, iu)) => {
                out.push(quad(ol, il));
                out.push(quad(iu, ou));
            }
        }
    }
    out
}

/// A direction in the face's (along, up) plane, in the world.
fn lift(frame: &Frame, front: Face, t: f32, d: Vec2) -> Vec3 {
    let tangent = frame.tangent(front, t).unwrap_or(Vec2::X);
    Vec3::new(tangent.x * d.x, d.y, tangent.y * d.x)
}

/// Quads of the (along, up) plane at depth `z`, facing out of the front.
fn emit_plane(mesh: &mut MeshData, frame: &Frame, front: Face, z: f32, quads: &[[Vec2; 4]]) {
    for q in quads {
        let corners = q.map(|p| frame.at(front, p.x, p.y, z));
        let Some(corners) = corners.into_iter().collect::<Option<Vec<_>>>() else {
            continue;
        };
        let quad = [corners[0], corners[1], corners[2], corners[3]];
        let normals = q.map(|p| frame.outward(front, p.x));
        let face_n = crate::uv::quad_normal(quad, normals[0]);
        mesh.smooth_quad(quad, normals, |p| crate::uv::project(p, face_n));
    }
}

/// The reveal of `outline` from depth `za` to `zb`: one strip per outline
/// edge, split where the faces bend, facing into the opening.
fn tunnel(
    mesh: &mut MeshData,
    frame: &Frame,
    cut: &Cut,
    outline: &[Vec2],
    (za, zb): (f32, f32),
    skip_sill: bool,
) {
    let n = outline.len();
    let edge_normal = |i: usize| {
        let d = outline[(i + 1) % n] - outline[i];
        Vec2::new(-d.y, d.x).normalize_or_zero()
    };
    let vertex_normal = |i: usize, edge: usize| {
        if cut.smooth.get(i).copied().unwrap_or(false) {
            (edge_normal((i + n - 1) % n) + edge_normal(i)).normalize_or(edge_normal(edge))
        } else {
            edge_normal(edge)
        }
    };
    for i in 0..n {
        if skip_sill && !cut.circle && i == 0 {
            continue;
        }
        let j = (i + 1) % n;
        let (p, q) = (outline[i], outline[j]);
        let (np, nq) = (vertex_normal(i, i), vertex_normal(j, i));
        let mut points = vec![(p, np)];
        let flat = edge_normal(i);
        for t in frame.joints_between(p.x, q.x) {
            let f = (t - p.x) / (q.x - p.x);
            points.push((p.lerp(q, f), np.lerp(nq, f).normalize_or(flat)));
        }
        points.push((q, nq));
        if p.x > q.x {
            points[1..].sort_by(|a, b| b.0.x.total_cmp(&a.0.x));
        } else {
            points[1..].sort_by(|a, b| a.0.x.total_cmp(&b.0.x));
        }
        for w in points.windows(2) {
            let ((a, na), (b, nb)) = (w[0], w[1]);
            let corners = [
                frame.at(cut.front, a.x, a.y, za),
                frame.at(cut.front, b.x, b.y, za),
                frame.at(cut.front, b.x, b.y, zb),
                frame.at(cut.front, a.x, a.y, zb),
            ];
            let [Some(c0), Some(c1), Some(c2), Some(c3)] = corners else {
                continue;
            };
            let (n3a, n3b) = (
                lift(frame, cut.front, a.x, na),
                lift(frame, cut.front, b.x, nb),
            );
            let quad = [c0, c1, c2, c3];
            let face_n = crate::uv::quad_normal(quad, (n3a + n3b).normalize_or(n3a));
            mesh.smooth_quad(quad, [n3a, n3b, n3b, n3a], |p| {
                crate::uv::project(p, face_n)
            });
        }
    }
}

/// The wall-body faces of an opening: the reveals of every order, the
/// steps between orders, and the back of a niche.
pub(crate) fn reveal(mesh: &mut MeshData, frame: &Frame, cut: &Cut) {
    let outer = cut.orders.len() - 1;
    let skip_sill = cut.bottom <= frame.lo + 1e-3;
    let joints: Vec<f32> = frame.joints.clone();
    for order in (0..=outer).rev() {
        let za = (outer - order) as f32 * cut.step;
        let zb = if order == 0 { cut.end } else { za + cut.step };
        tunnel(mesh, frame, cut, &cut.orders[order], (za, zb), skip_sill);
        if order > 0 {
            let quads = region(&cut.orders[order], Some(&cut.orders[order - 1]), &joints);
            emit_plane(mesh, frame, cut.front, zb, &quads);
        }
    }
    if !cut.through {
        let quads = region(&cut.orders[0], None, &joints);
        emit_plane(mesh, frame, cut.front, cut.end, &quads);
    }
}

/// A flat quad facing the side `hint` points to.
fn flat(data: &mut MeshData, q: [Vec3; 4], hint: Vec3) {
    let mut n = (q[2] - q[0]).cross(q[3] - q[1]);
    if n.length_squared() < 1e-14 {
        return;
    }
    if n.dot(hint) < 0.0 {
        n = -n;
    }
    let n = n.normalize();
    data.smooth_quad(q, [n; 4], |p| crate::uv::project(p, n));
}

/// A balcony in front of `front` from `t0` to `t1` along the wall, its
/// floor at `y`: a slab split at the face's joints, two corbels under it and
/// a railing on its three open sides.
fn balcony(
    out: &mut DetailMesh,
    frame: &Frame,
    front: Face,
    y: f32,
    (t0, t1): (f32, f32),
    depth: f32,
    rail: super::railing::RailStyle,
) {
    let point = |t: f32, y: f32, z: f32| frame.at(front, t, y, z);
    // Stations along the wall: its joints, and enough to follow a curve.
    let mut ts = vec![t0];
    let pieces = ((t1 - t0) / 0.25).ceil().max(1.0) as usize;
    for k in 1..pieces {
        ts.push(t0 + (t1 - t0) * k as f32 / pieces as f32);
    }
    ts.extend(frame.joints_between(t0, t1));
    ts.push(t1);
    ts.sort_by(f32::total_cmp);
    ts.dedup_by(|a, b| (*a - *b).abs() < 1e-4);
    let (y0, z1) = (y - BALCONY_SLAB, -depth);
    for w in ts.windows(2) {
        let (ta, tb) = (w[0], w[1]);
        let out_dir = frame.outward(front, 0.5 * (ta + tb));
        for ((ya, za), (yb, zb), hint) in [
            ((y, z1), (y, 0.0), Vec3::Y),
            ((y0, z1), (y0, 0.0), Vec3::NEG_Y),
            ((y0, z1), (y, z1), out_dir),
        ] {
            if let (Some(a), Some(b), Some(c), Some(d)) = (
                point(ta, ya, za),
                point(tb, ya, za),
                point(tb, yb, zb),
                point(ta, yb, zb),
            ) {
                flat(&mut out.data, [a, b, c, d], hint);
            }
        }
    }
    for (t, sign) in [(t0, -1.0f32), (t1, 1.0)] {
        let along = lift(frame, front, t, Vec2::new(sign, 0.0));
        if let (Some(a), Some(b), Some(c), Some(d)) = (
            point(t, y0, z1),
            point(t, y0, 0.0),
            point(t, y, 0.0),
            point(t, y, z1),
        ) {
            flat(&mut out.data, [a, b, c, d], along);
        }
    }
    // Corbels: deep at the wall, sloping up to the slab's edge.
    let reach = depth * 0.8;
    // Never through the floor under a low balcony.
    let drop = (depth * 0.45).clamp(0.2, 0.6).min(y0 - frame.bottom);
    let corbels: &[f32] = if drop >= 0.1 {
        &[t0 + 0.2, t1 - 0.2]
    } else {
        &[]
    };
    for &t in corbels {
        let (a, b) = (t - 0.09, t + 0.09);
        let section = [
            (0.0, y0 - drop),
            (0.0, y0),
            (-reach, y0),
            (-reach, y0 - 0.1),
        ];
        let corner = |t: f32, i: usize| point(t, section[i].1, section[i].0);
        let out_dir = frame.outward(front, t);
        for (i, j) in [(0, 1), (1, 2), (2, 3), (3, 0)] {
            let mid_z = 0.5 * (section[i].0 + section[j].0);
            let mid_y = 0.5 * (section[i].1 + section[j].1);
            if let (Some(p), Some(q), Some(r), Some(s), Some(m), Some(c)) = (
                corner(a, i),
                corner(b, i),
                corner(b, j),
                corner(a, j),
                point(t, mid_y, mid_z),
                point(t, y0 - drop * 0.4, -reach * 0.4),
            ) {
                // The side faces the way out of the section's middle.
                let hint = (m - c) + out_dir * 1e-3;
                flat(&mut out.data, [p, q, r, s], hint);
            }
        }
        for (t, sign) in [(a, -1.0f32), (b, 1.0)] {
            let along = lift(frame, front, t, Vec2::new(sign, 0.0));
            if let (Some(p), Some(q), Some(r), Some(s)) =
                (corner(t, 0), corner(t, 1), corner(t, 2), corner(t, 3))
            {
                flat(&mut out.data, [p, q, r, s], along);
            }
        }
    }
    paint(out, BALCONY);
    // The railing, just inside the slab's open edges.
    let inset = 0.05;
    let mut path = Vec::new();
    path.extend(point(t0 + inset, y, -0.02));
    path.extend(point(t0 + inset, y, z1 + inset));
    for &t in &ts[1..ts.len() - 1] {
        if t > t0 + inset && t < t1 - inset {
            path.extend(point(t, y, z1 + inset));
        }
    }
    path.extend(point(t1 - inset, y, z1 + inset));
    path.extend(point(t1 - inset, y, -0.02));
    for piece in super::railing::balustrade(&path, rail, super::railing::RAIL_HEIGHT) {
        crate::solid::push(&mut out.data, &piece);
    }
    paint(out, BALCONY);
}

fn paint(out: &mut DetailMesh, color: Color) {
    let c = color.to_linear().to_f32_array();
    out.colors.resize(out.data.positions.len(), c);
}

/// The dressing of an opening, outside the wall body: the arch ring, the
/// sill ledge and the louvres.
pub(crate) fn dress(out: &mut DetailMesh, frame: &Frame, cut: &Cut) {
    let front = cut.front;
    let at = |p: Vec2, z: f32| frame.at(front, p.x, p.y, z);
    if let Some((inner, outer)) = &cut.ring {
        let closed = cut.circle;
        let n = inner.len();
        let count = if closed { n } else { n - 1 };
        for i in 0..count {
            let j = (i + 1) % n;
            let toward = frame.outward(front, 0.5 * (inner[i].x + inner[j].x));
            if let (Some(a), Some(b), Some(c), Some(d)) = (
                at(inner[i], -RELIEF),
                at(inner[j], -RELIEF),
                at(outer[j], -RELIEF),
                at(outer[i], -RELIEF),
            ) {
                flat(&mut out.data, [a, b, c, d], toward);
            }
            for (line, sign) in [(outer, -1.0f32), (inner, 1.0)] {
                let (p, q) = (line[i], line[j]);
                let d = q - p;
                let normal = lift(frame, front, p.x, Vec2::new(-d.y, d.x) * sign);
                if let (Some(a), Some(b), Some(c), Some(e)) =
                    (at(p, -RELIEF), at(q, -RELIEF), at(q, 0.0), at(p, 0.0))
                {
                    flat(&mut out.data, [a, b, c, e], normal);
                }
            }
        }
        if !closed {
            for (end, next) in [(0, 1), (n - 1, n - 2)] {
                let d = outer[end] - inner[end];
                let mut normal = Vec2::new(-d.y, d.x);
                if normal.dot(inner[next] - inner[end]) > 0.0 {
                    normal = -normal;
                }
                let normal = lift(frame, front, inner[end].x, normal);
                if let (Some(a), Some(b), Some(c), Some(e)) = (
                    at(inner[end], -RELIEF),
                    at(outer[end], -RELIEF),
                    at(outer[end], 0.0),
                    at(inner[end], 0.0),
                ) {
                    flat(&mut out.data, [a, b, c, e], normal);
                }
            }
        }
        paint(out, RING);
    }
    if let Some((t0, t1)) = cut.ledge {
        let (y0, y1) = (cut.bottom - LEDGE_HEIGHT, cut.bottom);
        let mut ts = vec![t0];
        ts.extend(frame.joints_between(t0, t1));
        ts.push(t1);
        let point = |t: f32, y: f32, z: f32| frame.at(front, t, y, z);
        for w in ts.windows(2) {
            let (ta, tb) = (w[0], w[1]);
            let out_dir = frame.outward(front, 0.5 * (ta + tb));
            let faces = [
                ((y1, -LEDGE_OUT), (y1, 0.0), Vec3::Y),
                ((y0, -LEDGE_OUT), (y0, 0.0), Vec3::NEG_Y),
                ((y0, -LEDGE_OUT), (y1, -LEDGE_OUT), out_dir),
            ];
            for ((ya, za), (yb, zb), hint) in faces {
                if let (Some(a), Some(b), Some(c), Some(d)) = (
                    point(ta, ya, za),
                    point(tb, ya, za),
                    point(tb, yb, zb),
                    point(ta, yb, zb),
                ) {
                    flat(&mut out.data, [a, b, c, d], hint);
                }
            }
        }
        for (t, sign) in [(t0, -1.0f32), (t1, 1.0)] {
            let along = lift(frame, front, t, Vec2::new(sign, 0.0));
            if let (Some(a), Some(b), Some(c), Some(d)) = (
                point(t, y0, -LEDGE_OUT),
                point(t, y0, 0.0),
                point(t, y1, 0.0),
                point(t, y1, -LEDGE_OUT),
            ) {
                flat(&mut out.data, [a, b, c, d], along);
            }
        }
        paint(out, LEDGE);
    }
    if let Some((t0, t1, depth, rail)) = cut.balcony {
        balcony(out, frame, front, cut.bottom, (t0, t1), depth, rail);
    }
    if let Some((y0, y1)) = cut.louvres {
        let outer = cut.orders.len() - 1;
        let (za, zb) = (outer as f32 * cut.step, cut.end);
        let zc = 0.5 * (za + zb);
        let dz = ((zb - za) * 0.35).clamp(0.01, 0.15);
        let rise = 1.4 * dz;
        let thick = 0.022;
        let pitch = (rise * 0.85).max(0.08);
        let (t0, t1) = (cut.orders[0][0].x, cut.orders[0][1].x);
        let mut y = y0 + 0.04;
        let mut slats = 0;
        while y + rise + thick < y1 - 0.02 && slats < 48 {
            // Low at the front, so rain runs out.
            let section = [
                (y + thick, zc - dz),
                (y + rise + thick, zc + dz),
                (y + rise, zc + dz),
                (y, zc - dz),
            ];
            let up = Vec3::Y;
            let out_dir = frame.outward(front, 0.5 * (t0 + t1));
            for k in 0..4 {
                let ((ya, za), (yb, zb)) = (section[k], section[(k + 1) % 4]);
                let hint = match k {
                    0 => up + out_dir,
                    1 => -out_dir,
                    2 => -up - out_dir,
                    _ => out_dir,
                };
                if let (Some(a), Some(b), Some(c), Some(d)) = (
                    frame.at(front, t0, ya, za),
                    frame.at(front, t1, ya, za),
                    frame.at(front, t1, yb, zb),
                    frame.at(front, t0, yb, zb),
                ) {
                    flat(&mut out.data, [a, b, c, d], hint);
                }
            }
            y += pitch;
            slats += 1;
        }
        paint(out, LOUVRE);
    }
}

/// How `opening` alone would be cut on a wall: empty if it does not fit.
pub fn preview(frame: &Frame, opening: &Opening) -> Vec<Cut> {
    let mut openings = WallOpenings::default();
    openings.add(*opening);
    resolve(frame, &openings)
}

/// Outlines of `cut` on its front face, in the world, slightly in front.
pub fn world_outline(frame: &Frame, cut: &Cut) -> Vec<Vec3> {
    cut.outline
        .iter()
        .filter_map(|p| frame.at(cut.front, p.x, p.y, -0.004))
        .collect()
}

/// Even spacing for a row of `opening`s across the free length of a wall:
/// equal piers between the openings and at both ends. Returns the first
/// centre and the spacing.
pub fn even(frame: &Frame, opening: &Opening) -> Option<(f32, f32)> {
    let n = opening.count.max(1) as f32;
    let reach = opening.reach(opening.orders);
    let (a, b) = (frame.free.0 + PIER, frame.free.1 - PIER);
    let length = b - a;
    let gap = (length - n * 2.0 * reach) / (n + 1.0);
    if gap < PIER {
        return None;
    }
    Some((a + gap + reach, 2.0 * reach + gap))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::ObjectId;
    use crate::walls::Wall;
    use crate::walls::geometry::Layout;

    fn wall() -> Wall {
        Wall {
            start: Vec2::ZERO,
            end: Vec2::new(6.0, 0.0),
            height: 4.0,
            thickness: 0.4,
            ..Wall::default()
        }
    }

    fn window(head: Head) -> Opening {
        Opening {
            enabled: true,
            at: 3.0,
            head,
            rise: head.default_rise(),
            ..Opening::default()
        }
    }

    fn with(mut w: Wall, o: Opening) -> Wall {
        w.openings.add(o);
        w
    }

    fn mesh(w: Wall) -> MeshData {
        Layout::new(&[(ObjectId(1), w)]).mesh(0)
    }

    fn finite(m: &MeshData) {
        assert!(m.positions.iter().flatten().all(|v| v.is_finite()));
        assert!(m.normals.iter().flatten().all(|v| v.is_finite()));
        assert!(m.indices.iter().all(|&i| (i as usize) < m.positions.len()));
    }

    #[test]
    fn every_head_reaches_its_height() {
        for head in Head::ALL {
            let o = window(head);
            let points = o.outline();
            let top = points.iter().map(|p| p.y).fold(f32::MIN, f32::max);
            let bottom = points.iter().map(|p| p.y).fold(f32::MAX, f32::min);
            let expected = if head == Head::Circle {
                o.width
            } else {
                o.height
            };
            assert!((top - expected).abs() < 1e-3, "{head:?}: {top}");
            assert!(bottom.abs() < 1e-3, "{head:?}: {bottom}");
        }
    }

    #[test]
    fn windows_go_above_one_another_and_level_with_others() {
        let wall = Wall {
            end: Vec2::new(6.0, 0.0),
            height: 6.0,
            thickness: 0.3,
            ..default()
        };
        let window = |at: f32, sill: f32| Opening {
            enabled: true,
            at,
            width: 1.0,
            height: 1.2,
            sill,
            ..default()
        };
        let mut openings = WallOpenings::default();
        for (at, sill) in [(2.0, 0.9), (2.3, 3.4), (2.0, 1.5)] {
            openings.add(window(at, sill)).unwrap();
        }
        let wall = Wall { openings, ..wall };
        let layout = Layout::new(&[(crate::scene::ObjectId(1), wall)]);
        // The third runs into the first.
        let slots: Vec<_> = layout.cuts(0).iter().map(|c| c.slot).collect();
        assert_eq!(slots, [0, 1]);
        crate::walls::geometry::tests::assert_manifold(&[layout.mesh(0)]);

        let frame = OpeningFrame {
            frame: layout.frame(0).clone(),
            cuts: layout.cuts(0).to_vec(),
        };
        let step = Some(0.1);
        // Its middle where the pointer is, on the grid.
        assert!((frame.sill_at(2.53, 1.0, step, SillLock(None)) - 2.0).abs() < 1e-4);
        // Level with the window that is there.
        assert!((frame.sill_at(1.34, 1.0, step, SillLock(None)) - 0.9).abs() < 1e-4);
        // On the floor, a door from further up.
        assert_eq!(frame.sill_at(0.6, 1.0, step, SillLock(None)), 0.0);
        assert_eq!(frame.sill_at(1.5, 2.1, step, SillLock(None)), 0.0);
        // Never through the top, and as set when it is.
        assert!((frame.sill_at(9.0, 1.0, step, SillLock(None)) - (5.0 - LINTEL)).abs() < 1e-4);
        assert_eq!(frame.sill_at(2.5, 1.0, step, SillLock(Some(1.1))), 1.1);
    }

    #[test]
    fn a_ray_through_a_hole_finds_the_opening() {
        let w = with(wall(), window(Head::Flat));
        let (at, up) = (w.openings.0[0].at, w.openings.0[0].sill + 0.4);
        let layout = Layout::new(&[(ObjectId(1), w)]);
        let frame = OpeningFrame {
            frame: layout.frame(0).clone(),
            cuts: layout.cuts(0).to_vec(),
        };
        let to = frame.frame.at(Face::Left, at, up, 0.0).unwrap();
        let out = frame.frame.normal(Face::Left, at);
        let ray = |from: Vec3| Ray3d::new(from, Dir3::new(to - from).unwrap());
        let (p, normal, d) = frame.entry(ray(to + out * 3.0)).unwrap();
        assert!(p.distance(to) < 1e-3 && normal.dot(out) > 0.99 && (d - 3.0).abs() < 1e-3);
        // From inside the room it is the other face that is met first.
        let (_, normal, _) = frame.entry(ray(to - out * 3.0)).unwrap();
        assert!(normal.dot(out) < -0.99);
        let beside = Ray3d::new(to + out * 3.0 + Vec3::Y * 4.0, Dir3::new(-out).unwrap());
        assert!(frame.entry(beside).is_none());
    }

    #[test]
    fn a_window_cuts_both_faces_and_adds_reveals() {
        let plain = mesh(wall());
        for head in Head::ALL {
            let cut = mesh(with(wall(), window(head)));
            finite(&cut);
            assert!(cut.indices.len() > plain.indices.len(), "{head:?}");
            // No face triangle of either long face covers the hole's centre.
            let centre = Vec2::new(3.0, 0.9 + 0.4);
            for tri in cut.indices.chunks(3) {
                let p: Vec<Vec3> = tri
                    .iter()
                    .map(|&i| Vec3::from(cut.positions[i as usize]))
                    .collect();
                let on_face = p.iter().all(|v| (v.z.abs() - 0.2).abs() < 1e-4);
                if !on_face || p.iter().any(|v| v.z.signum() != p[0].z.signum()) {
                    continue;
                }
                let (a, b, c) = (p[0].xy(), p[1].xy(), p[2].xy());
                let area = |u: Vec2, v: Vec2, w: Vec2| (v - u).perp_dot(w - u);
                let inside = [area(a, b, centre), area(b, c, centre), area(c, a, centre)];
                assert!(
                    !(inside.iter().all(|s| *s > 1e-6) || inside.iter().all(|s| *s < -1e-6)),
                    "{head:?}: a face still covers the opening"
                );
            }
        }
    }

    #[test]
    fn fitting_never_changes_the_data() {
        let w = with(wall(), window(Head::Round));
        let short = Wall {
            end: Vec2::new(1.0, 0.0),
            ..w
        };
        let layout = Layout::new(&[(ObjectId(1), short)]);
        assert!(layout.cuts(0).is_empty());
        assert_eq!(short.openings, w.openings);
        let layout = Layout::new(&[(ObjectId(1), w)]);
        assert_eq!(layout.cuts(0).len(), 1);
    }

    #[test]
    fn a_row_repeats_and_spreads_evenly() {
        let mut o = window(Head::Pointed);
        o.count = 3;
        o.spacing = 1.5;
        o.at = 1.5;
        let w = with(wall(), o);
        let layout = Layout::new(&[(ObjectId(1), w)]);
        assert_eq!(layout.cuts(0).len(), 3);
        let frame = layout.frame(0);
        o.count = 4;
        let (at, spacing) = even(&frame, &o).unwrap();
        let first = at - o.reach(0);
        let last = at + 3.0 * spacing + o.reach(0);
        assert!((first - frame.free.0 - (frame.free.1 - last)).abs() < 1e-4);
    }

    #[test]
    fn orders_rings_and_niches_build() {
        let mut o = window(Head::Round);
        o.orders = 3;
        o.ring = 0.12;
        o.ledge = true;
        o.louvres = true;
        let w = with(wall(), o);
        finite(&mesh(w));
        let layout = Layout::new(&[(ObjectId(1), w)]);
        let mut dressing = DetailMesh::default();
        layout.dress(0, &mut dressing);
        assert!(!dressing.data.positions.is_empty());
        assert_eq!(dressing.colors.len(), dressing.data.positions.len());
        o.blind = true;
        finite(&mesh(with(wall(), o)));
    }

    #[test]
    fn a_balcony_stands_on_straight_and_curved_walls() {
        let mut o = window(Head::Round);
        o.sill = 1.2;
        o.ledge = true;
        o.balcony = true;
        for bulge in [0.0, 1.5] {
            let mut w = with(wall(), o);
            w.bulge = bulge;
            let layout = Layout::new(&[(ObjectId(1), w)]);
            let cut = &layout.cuts(0)[0];
            let (t0, t1, depth, _) = cut.balcony.unwrap();
            assert!(cut.ledge.is_none());
            assert!(t1 - t0 > o.width + 0.5 && (depth - 0.9).abs() < 1e-6);
            let mut dressing = DetailMesh::default();
            layout.dress(0, &mut dressing);
            assert!(
                dressing
                    .data
                    .positions
                    .iter()
                    .all(|p| p.iter().all(|v| v.is_finite()))
            );
            assert_eq!(dressing.colors.len(), dressing.data.positions.len());
            // The platform's top is at the sill, and stands out in front.
            let top = dressing
                .data
                .positions
                .iter()
                .map(|p| p[1])
                .fold(f32::MIN, f32::max);
            assert!((top - (cut.bottom + crate::walls::railing::RAIL_HEIGHT)).abs() < 0.05);
        }
    }

    #[test]
    fn openings_follow_a_curved_wall() {
        let mut w = with(wall(), window(Head::Round));
        w.bulge = 1.5;
        let layout = Layout::new(&[(ObjectId(1), w)]);
        assert_eq!(layout.cuts(0).len(), 1);
        finite(&layout.mesh(0));
    }

    #[test]
    fn a_door_reaches_the_floor_and_a_tall_one_is_lowered() {
        let mut o = window(Head::Flat);
        o.sill = 0.0;
        o.height = 2.1;
        let layout = Layout::new(&[(ObjectId(1), with(wall(), o))]);
        assert!(layout.cuts(0)[0].bottom.abs() < 1e-6);
        o.sill = 3.0;
        let layout = Layout::new(&[(ObjectId(1), with(wall(), o))]);
        let cut = &layout.cuts(0)[0];
        assert!(cut.bottom + 2.1 <= 4.0 - LINTEL + 1e-4);
    }
}
