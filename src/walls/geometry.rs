//! Wall footprints with resolved junctions, and the meshes built from them.
//!
//! Pure functions over wall data, without ECS, so junction handling can be
//! tested directly. Plan coordinates are (x, z) in meters; `left` is the
//! side of a wall's direction given by `perp(dir) = (-dir.y, dir.x)`.
//!
//! Junction rules:
//! - **Node** (endpoints coincide): walls are sorted by angle around the
//!   point; each wall's side lines are intersected with its neighbours', and
//!   with three or more walls each end runs corner → node → corner, so the
//!   walls tile the node exactly.
//! - **T** (an endpoint lies on another wall's line): the host stays
//!   straight; the stem stops at the host's near face, or runs to its far
//!   face when the host does not cover the stem's full height.
//! - **Crossing**: one wall stays whole and the other is cut into pieces
//!   that stop at its faces. The whole wall is the one whose height range
//!   covers the other's (the lower id when both do); when neither does, the
//!   walls simply overlap.
//!
//! Vertical faces shared with a neighbour are emitted only where the
//! neighbour does not cover them, so steps between different heights close
//! and nothing coincides.

use bevy::prelude::*;

use std::cell::OnceCell;

use super::openings::{self, Cut, Frame, Opening, Param, SideEdge};
use super::{Bevel, BevelProfile, Face, Wall, WallEdge};
use crate::scene::ObjectId;

mod junctions;
use junctions::Junctions;

/// Distance at which endpoints coincide or lie on a wall's line.
pub const CONNECT_TOLERANCE: f32 = 1e-4;
/// Walls shorter, thinner or lower than this produce no geometry.
pub const MIN_SIZE: f32 = 0.01;
/// Corners further than this many half-thicknesses from their joint fall
/// back to a square end (no spikes at acute angles).
const MITER_LIMIT: f32 = 8.0;
/// Walls at a node whose directions differ by less than this (radians) are
/// treated as unjoined (e.g. a duplicate on top of the original).
const SAME_DIRECTION: f32 = 0.0175;

/// Whether a wall's data can produce geometry.
pub fn is_valid(wall: &Wall) -> bool {
    let values = [wall.bulge, wall.corner_radius];
    piece_valid(wall, MIN_SIZE)
        && values.iter().all(|v| v.is_finite())
        && wall.bevel.0.iter().all(|b| b.width.is_finite())
        // The inner faces of the arc's straight pieces must stay clear of
        // the centre, or the wall would turn inside out.
        && wall.arc().is_none_or(|(_, radius, sweep)| {
            let n = wall.segments.clamp(2, super::MAX_ARC_SEGMENTS) as f32;
            radius * (sweep.abs() / (2.0 * n)).cos() > wall.thickness * 0.5 * 1.01
        })
}

/// Finite data, `min_length` long, with real thickness and height.
fn piece_valid(wall: &Wall, min_length: f32) -> bool {
    let values = [
        wall.start.x,
        wall.start.y,
        wall.end.x,
        wall.end.y,
        wall.height,
        wall.thickness,
        wall.elevation,
    ];
    values.iter().all(|v| v.is_finite())
        && wall.start.distance(wall.end) >= min_length
        && wall.thickness >= MIN_SIZE
        && wall.height >= MIN_SIZE
}

/// Straight pieces shorter than this are merged away.
const MIN_PIECE: f32 = 1e-4;

fn perp(v: Vec2) -> Vec2 {
    Vec2::new(-v.y, v.x)
}

fn range(wall: &Wall) -> (f32, f32) {
    (wall.elevation, wall.elevation + wall.height)
}

/// Whether `a`'s height range contains `b`'s.
fn covers(a: &Wall, b: &Wall) -> bool {
    let (a0, a1) = range(a);
    let (b0, b1) = range(b);
    a0 <= b0 + 1e-6 && a1 >= b1 - 1e-6
}

/// Intersection of lines `p + u·s` and `q + v·r`.
fn line_hit(p: Vec2, u: Vec2, q: Vec2, v: Vec2) -> Option<Vec2> {
    let denom = u.perp_dot(v);
    if denom.abs() < 1e-6 {
        return None;
    }
    let s = (q - p).perp_dot(v) / denom;
    Some(p + u * s)
}

/// Parameter along `a..b` (0 to length) of the projection of `p`, and its distance.
fn project(a: Vec2, b: Vec2, p: Vec2) -> (f32, f32) {
    let dir = (b - a).normalize();
    let s = (p - a).dot(dir);
    let closest = a + dir * s.clamp(0.0, a.distance(b));
    (s, p.distance(closest))
}

/// Parameters along both segments where their interiors properly cross.
fn crossing(a: &Wall, b: &Wall) -> Option<(f32, f32)> {
    let (u, v) = (a.end - a.start, b.end - b.start);
    let denom = u.perp_dot(v);
    if denom.abs() < 1e-9 {
        return None;
    }
    let s = (b.start - a.start).perp_dot(v) / denom;
    let t = (b.start - a.start).perp_dot(u) / denom;
    let (la, lb) = (u.length(), v.length());
    let inside =
        |x: f32, len: f32| x * len > CONNECT_TOLERANCE && (1.0 - x) * len > CONNECT_TOLERANCE;
    (inside(s, la) && inside(t, lb)).then_some((s * la, t * lb))
}

/// One end of a footprint piece, in the wall's own left/right terms.
#[derive(Clone, Debug)]
struct Cap {
    left: Vec2,
    right: Vec2,
    /// Node point between the corners, for joints of three or more walls.
    middle: Option<Vec2>,
    /// Height ranges of neighbours covering the cap's faces: left half
    /// (left → middle or right) and right half (middle → right).
    cover_left: Vec<(f32, f32)>,
    cover_right: Vec<(f32, f32)>,
}

impl Cap {
    fn square(point: Vec2, left: Vec2, half: f32) -> Self {
        Self {
            left: point + left * half,
            right: point - left * half,
            middle: None,
            cover_left: Vec::new(),
            cover_right: Vec::new(),
        }
    }
}

/// A convex-or-not footprint polygon with per-edge face coverage.
#[derive(Clone, Debug, Default)]
pub struct Footprint {
    /// Outline, closed implicitly (last connects to first).
    pub points: Vec<Vec2>,
    /// Neighbour height ranges covering edge `i` (points[i] → points[i+1]).
    pub cover: Vec<Vec<(f32, f32)>>,
    /// Which face of the wall edge `i` belongs to.
    pub sides: Vec<EdgeSide>,
}

/// The wall face a footprint edge lies on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EdgeSide {
    Face(Face),
    /// A cap between pieces of one wall, or at a crossing cut.
    Joint,
}

impl Footprint {
    pub fn area(&self) -> f32 {
        signed_area(&self.points).abs()
    }
}

pub(crate) fn signed_area(points: &[Vec2]) -> f32 {
    let n = points.len();
    (0..n)
        .map(|i| points[i].perp_dot(points[(i + 1) % n]))
        .sum::<f32>()
        * 0.5
}

/// Where along the wall a cap's side corners sit.
fn along(wall: &Wall, p: Vec2) -> f32 {
    (p - wall.start).dot((wall.end - wall.start).normalize())
}

/// Footprint pieces of wall `index` with every junction resolved.
#[cfg(test)]
pub fn footprints(walls: &[(ObjectId, Wall)], index: usize) -> Vec<Footprint> {
    Layout::new(walls).footprints(index)
}

/// Mesh of wall `index` among `walls`.
pub fn mesh(walls: &[(ObjectId, Wall)], index: usize) -> MeshData {
    Layout::new(walls).mesh(index)
}

/// One straight piece of a wall.
struct Piece {
    owner: usize,
    id: ObjectId,
    wall: Wall,
    /// Whether the piece's start and end are the wall's real ends.
    first: bool,
    last: bool,
    /// Centre of the arc the piece follows (curved walls, rounded joints).
    centre: Option<Vec2>,
}

/// Every wall as straight pieces: arcs as chords, rounded joints as short
/// arcs. Pieces of one wall share exact points, so the straight junction
/// rules join them seamlessly and keep the thickness constant. Footprints
/// and solids are computed on demand and kept, so a rebuild only works on
/// the walls it needs and their neighbours.
pub struct Layout {
    pieces: Vec<Piece>,
    flat: Vec<(ObjectId, Wall)>,
    walls: Vec<Wall>,
    extra_openings: Vec<Vec<(ObjectId, Opening)>>,
    /// Each wall's faces as openings see them, and its fitted openings.
    plans: Vec<OnceCell<(Frame, Vec<Cut>)>>,
    ends: Vec<[Vec2; 2]>,
    bevels: Vec<[Bevel; WallEdge::COUNT]>,
    base: Vec<OnceCell<Vec<Footprint>>>,
    solids: Vec<OnceCell<Vec<Solid>>>,
    junctions: OnceCell<Junctions>,
}

impl Layout {
    pub fn new(walls: &[(ObjectId, Wall)]) -> Self {
        Self::new_with_openings(walls, &std::collections::HashMap::new())
    }

    pub fn new_with_openings(
        walls: &[(ObjectId, Wall)],
        extra: &std::collections::HashMap<ObjectId, Vec<(ObjectId, Opening)>>,
    ) -> Self {
        let mut pieces = Vec::new();
        for (index, (id, wall)) in walls.iter().enumerate() {
            if !is_valid(wall) {
                continue;
            }
            let (line, centres) = centre_line(walls, index);
            let count = line.len() - 1;
            for (k, w) in line.windows(2).enumerate() {
                if w[0].distance(w[1]) >= MIN_PIECE {
                    let piece = Wall {
                        start: w[0],
                        end: w[1],
                        bulge: 0.0,
                        corner_radius: 0.0,
                        ..*wall
                    };
                    pieces.push(Piece {
                        owner: index,
                        id: *id,
                        wall: piece,
                        first: k == 0,
                        last: k + 1 == count,
                        centre: centres[k],
                    });
                }
            }
        }
        let flat = pieces.iter().map(|p| (p.id, p.wall)).collect();
        let n = pieces.len();
        Self {
            pieces,
            flat,
            walls: walls.iter().map(|(_, w)| *w).collect(),
            extra_openings: walls
                .iter()
                .map(|(id, _)| extra.get(id).cloned().unwrap_or_default())
                .collect(),
            plans: walls.iter().map(|_| OnceCell::new()).collect(),
            ends: walls
                .iter()
                .map(|(_, wall)| [wall.start, wall.end])
                .collect(),
            bevels: walls.iter().map(|(_, w)| effective_bevels(w)).collect(),
            base: (0..n).map(|_| OnceCell::new()).collect(),
            solids: (0..n).map(|_| OnceCell::new()).collect(),
            junctions: OnceCell::new(),
        }
    }

    fn owned(&self, index: usize) -> impl Iterator<Item = usize> + '_ {
        (0..self.pieces.len()).filter(move |k| self.pieces[*k].owner == index)
    }

    fn base(&self, k: usize) -> &[Footprint] {
        self.base[k].get_or_init(|| {
            let piece = &self.pieces[k];
            straight_footprints(&self.flat, k, piece.first, piece.last)
        })
    }

    fn solids(&self, k: usize) -> &[Solid] {
        self.solids[k].get_or_init(|| {
            let piece = &self.pieces[k];
            let bevels = &self.bevels[piece.owner];
            self.base(k)
                .iter()
                .enumerate()
                .map(|(foot, fp)| {
                    Solid::new(&piece.wall, piece.centre, fp, bevels, |vertex| {
                        self.junctions().patches.get(&(k, foot, vertex))
                    })
                })
                .collect()
        })
    }

    fn junctions(&self) -> &Junctions {
        self.junctions.get_or_init(|| Junctions::new(self))
    }

    pub(crate) fn boundary_segments(&self) -> Vec<(Vec2, Vec2, ObjectId)> {
        let mut result = vec![];
        let paths = &self.junctions().paths;
        for (k, piece) in self.pieces.iter().enumerate() {
            let mut line = paths
                .get(&(k, 0))
                .cloned()
                .unwrap_or_else(|| vec![piece.wall.start]);
            if let Some(end) = paths.get(&(k, 1)) {
                line.extend_from_slice(end);
            } else {
                line.push(piece.wall.end);
            }
            for w in line.windows(2) {
                if w[0].distance(w[1]) > CONNECT_TOLERANCE {
                    result.push((w[0], w[1], piece.id));
                }
            }
        }
        result
    }

    pub fn paired_ends(&self, index: usize) -> [bool; 2] {
        self.junctions().paired[index]
    }

    pub fn junction_widths(&self, index: usize) -> [Option<f32>; 4] {
        let mut widths = [None; 4];
        for edge in &self.junctions().edges[index] {
            widths[edge.edge.index() - (WallEdge::COUNT - 4)] = Some(edge.width);
        }
        widths
    }

    /// Footprints of wall `index` before any bevel.
    pub fn footprints(&self, index: usize) -> Vec<Footprint> {
        self.owned(index)
            .flat_map(|k| self.base(k).iter().cloned())
            .collect()
    }

    /// Pieces whose centre lines touch piece `k`'s (possible shared faces).
    fn touching(&self, k: usize) -> Vec<usize> {
        let w = &self.pieces[k].wall;
        (0..self.pieces.len())
            .filter(|m| {
                let o = &self.pieces[*m].wall;
                segment_distance(w.start, w.end, o.start, o.end) <= CONNECT_TOLERANCE * 10.0
            })
            .collect()
    }

    /// Wall `index`'s pieces with where each lies along its centre line.
    fn params(&self, index: usize) -> Vec<(usize, Param)> {
        let mut offset = 0.0;
        self.owned(index)
            .map(|k| {
                let piece = &self.pieces[k];
                let param = Param::new(offset, piece.wall.start, piece.wall.end, piece.centre);
                offset += piece.wall.start.distance(piece.wall.end);
                (k, param)
            })
            .collect()
    }

    fn plan(&self, index: usize) -> &(Frame, Vec<Cut>) {
        self.plans[index].get_or_init(|| {
            let wall = &self.walls[index];
            let (lo, hi) = range(wall);
            let (mut bottom, mut top) = (lo, hi);
            let mut sides = [Vec::new(), Vec::new()];
            for (k, param) in self.params(index) {
                for solid in self.solids(k) {
                    for (face, a, b, top_bevel, bottom_bevel) in solid.side_edges() {
                        let side = if face == Face::Left { 0 } else { 1 };
                        sides[side].push(SideEdge {
                            a,
                            b,
                            ta: param.t(a),
                            tb: param.t(b),
                        });
                        top = top.min(hi - top_bevel);
                        bottom = bottom.max(lo + bottom_bevel);
                    }
                }
            }
            let frame = Frame::new(lo, (bottom, top), wall.thickness, sides);
            let extra = &self.extra_openings[index];
            let cuts = if wall.openings.is_empty() && extra.is_empty() {
                Vec::new()
            } else {
                openings::resolve_all(&frame, &wall.openings, extra)
            };
            (frame, cuts)
        })
    }

    /// Wall `index`'s long faces as openings see them.
    pub fn frame(&self, index: usize) -> &Frame {
        &self.plan(index).0
    }

    /// Wall `index`'s openings as the mesh cuts them.
    pub fn cuts(&self, index: usize) -> &[Cut] {
        &self.plan(index).1
    }

    /// Adds the dressing of wall `index`'s openings (rings, ledges,
    /// louvres) to its detail mesh.
    pub fn dress(&self, index: usize, out: &mut super::detail::DetailMesh) {
        let (frame, cuts) = self.plan(index);
        for cut in cuts {
            openings::dress(out, frame, cut);
        }
    }

    /// Mesh of wall `index`.
    pub fn mesh(&self, index: usize) -> MeshData {
        let mut mesh = MeshData::default();
        let (frame, cuts) = self.plan(index);
        let holes = (!cuts.is_empty()).then(|| openings::holes(cuts));
        for (k, param) in self.params(index) {
            let touching = self.touching(k);
            // Neighbours' faces only matter where a bevel changes a shared
            // face (an edge strip or a cut corner beside it); otherwise the
            // junction cover decides, as without bevels.
            let involved = touching
                .iter()
                .any(|m| self.bevels[self.pieces[*m].owner].iter().any(|b| b.enabled));
            for (n, solid) in self.solids(k).iter().enumerate() {
                let others: Vec<&Solid> = if involved {
                    touching
                        .iter()
                        .flat_map(|m| {
                            self.solids(*m)
                                .iter()
                                .enumerate()
                                .filter(move |(j, _)| !(*m == k && *j == n))
                                .map(|(_, s)| s)
                        })
                        .collect()
                } else {
                    Vec::new()
                };
                solid.mesh(&mut mesh, &others, holes.as_ref().map(|h| (&param, h)));
            }
        }
        for cut in cuts {
            openings::reveal(&mut mesh, frame, cut);
        }
        mesh
    }

    /// The selectable edges of wall `index` where its own faces meet: line
    /// segments in world space, at the sharp position (before bevelling).
    /// Edges hidden by a junction are absent.
    pub fn edge_lines(&self, index: usize) -> Vec<(WallEdge, [Vec3; 2])> {
        let mut lines: Vec<_> = self.junctions().edges[index]
            .iter()
            .map(|edge| (edge.edge, edge.line))
            .collect();
        for k in self.owned(index) {
            let wall = &self.pieces[k].wall;
            let (lo, hi) = range(wall);
            for (foot, fp) in self.base(k).iter().enumerate() {
                let n = fp.points.len();
                let patch = |i| self.junctions().patches.get(&(k, foot, i));
                for i in 0..n {
                    let EdgeSide::Face(face) = fp.sides[i] else {
                        continue;
                    };
                    if !fp.cover[i].is_empty() {
                        continue;
                    }
                    // The sharp extensions are no longer pickable once a
                    // junction replaces them with a curved run.
                    let mut add = |a: Vec2, b: Vec2| {
                        lines.push((WallEdge::Top(face), [a.extend_y(hi), b.extend_y(hi)]));
                        lines.push((WallEdge::Bottom(face), [a.extend_y(lo), b.extend_y(lo)]));
                    };
                    let j = (i + 1) % n;
                    let (mut a, mut b) = (fp.points[i], fp.points[j]);
                    if let Some(profile) = patch(i) {
                        for w in profile.points.windows(2) {
                            add(w[0], w[1]);
                        }
                        a = *profile.points.last().unwrap();
                    }
                    if let Some(profile) = patch(j) {
                        for w in profile.points.windows(2) {
                            add(w[0], w[1]);
                        }
                        b = profile.points[0];
                    }
                    add(a, b);
                }
                for i in 0..n {
                    if let Some(edge) = corner_edge(fp, (i + n - 1) % n, i) {
                        let v = fp.points[i];
                        lines.push((edge, [v.extend_y(lo), v.extend_y(hi)]));
                    }
                }
            }
        }
        lines
    }
}

trait PlanExt {
    fn extend_y(self, y: f32) -> Vec3;
}

impl PlanExt for Vec2 {
    fn extend_y(self, y: f32) -> Vec3 {
        Vec3::new(self.x, y, self.y)
    }
}

/// The upright wall edge at the vertex between footprint edges `prev` and
/// `next`, if both are exposed and one is an end cap and the other a side.
fn corner_edge(fp: &Footprint, prev: usize, next: usize) -> Option<WallEdge> {
    let (end, left, cap, side) = end_corner(fp, prev, next)?;
    if !fp.cover[cap].is_empty() || !fp.cover[side].is_empty() {
        return None;
    }
    Some(WallEdge::Vertical { end, left })
}

/// End number, side, cap edge index and wall side edge index at a vertex.
fn end_corner(fp: &Footprint, prev: usize, next: usize) -> Option<(u8, bool, usize, usize)> {
    let (EdgeSide::Face(a), EdgeSide::Face(b)) = (fp.sides[prev], fp.sides[next]) else {
        return None;
    };
    let (cap, side, cap_index, side_index) = match (a, b) {
        (Face::Start | Face::End, Face::Left | Face::Right) => (a, b, prev, next),
        (Face::Left | Face::Right, Face::Start | Face::End) => (b, a, next, prev),
        _ => return None,
    };
    Some((
        u8::from(cap == Face::End),
        side == Face::Left,
        cap_index,
        side_index,
    ))
}

/// Bevels as the geometry uses them: disabled or degenerate ones off, widths
/// limited so opposite bevels never meet (sides together at most 90 % of the
/// thickness, top and bottom of a face 90 % of the height, caps 90 % of the
/// length, corners 45 % of thickness and length). The single place widths
/// are limited; the Details readout uses it too.
pub fn effective_bevels(wall: &Wall) -> [Bevel; WallEdge::COUNT] {
    if !is_valid(wall) {
        return [Bevel {
            enabled: false,
            width: 0.0,
            ..Bevel::default()
        }; WallEdge::COUNT];
    }
    let mut out = wall.bevel.0.map(|mut b| {
        b.segments = b.segments.clamp(1, 16);
        if !b.enabled || !b.width.is_finite() || b.width <= 1e-5 {
            b.enabled = false;
            b.width = 0.0;
        }
        b
    });
    let width = |out: &[Bevel; WallEdge::COUNT], e: WallEdge| out[e.index()].width;
    let limit_pair = |out: &mut [Bevel; WallEdge::COUNT], a: WallEdge, b: WallEdge, total: f32| {
        let sum = width(out, a) + width(out, b);
        if sum > total && sum > 0.0 {
            let f = total / sum;
            out[a.index()].width *= f;
            out[b.index()].width *= f;
        }
    };
    let (t, h, l) = (wall.thickness, wall.height, wall.path_length());
    for row in [WallEdge::Top as fn(Face) -> WallEdge, WallEdge::Bottom] {
        limit_pair(&mut out, row(Face::Left), row(Face::Right), 0.9 * t);
        limit_pair(&mut out, row(Face::Start), row(Face::End), 0.9 * l);
    }
    for face in Face::ALL {
        limit_pair(
            &mut out,
            WallEdge::Top(face),
            WallEdge::Bottom(face),
            0.9 * h,
        );
    }
    for end in 0..2 {
        for left in [true, false] {
            let b = &mut out[WallEdge::Vertical { end, left }.index()];
            b.width = b.width.min(0.45 * t).min(0.45 * l);
        }
    }
    for b in &mut out {
        if b.width <= 1e-5 {
            b.enabled = false;
            b.width = 0.0;
        }
    }
    out
}

/// The centre line the geometry uses: the wall's own (straight or arc),
/// with each end rounded where the wall meets exactly one other straight
/// wall and either has a corner radius. Also the arc centre of each
/// segment, for smooth shading.
fn centre_line(walls: &[(ObjectId, Wall)], index: usize) -> (Vec<Vec2>, Vec<Option<Vec2>>) {
    let wall = walls[index].1;
    let mut line = wall.polyline();
    if let Some((centre, _, _)) = wall.arc() {
        let n = line.len() - 1;
        return (line, vec![Some(centre); n]);
    }
    let mut centres = vec![None];
    if let Some((arc, centre)) = fillet(walls, index, 0) {
        centres.splice(0..0, vec![Some(centre); arc.len() - 1]);
        line.splice(0..1, arc);
    }
    if let Some((mut arc, centre)) = fillet(walls, index, 1) {
        arc.reverse();
        centres.extend(vec![Some(centre); arc.len() - 1]);
        let last = line.len() - 1;
        line.splice(last.., arc);
    }
    (line, centres)
}

/// Half of a rounded joint at `end` of wall `index`: points from the middle
/// of the rounding to where it meets the straight wall, and the rounding's
/// centre. Both walls compute the same middle point, so their halves meet
/// exactly.
fn fillet(walls: &[(ObjectId, Wall)], index: usize, end: usize) -> Option<(Vec<Vec2>, Vec2)> {
    let wall = walls[index].1;
    let point = wall.endpoint(end);
    let mut neighbours = walls.iter().enumerate().filter(|(i, (_, w))| {
        *i != index
            && is_valid(w)
            && (w.start.distance(point) <= CONNECT_TOLERANCE
                || w.end.distance(point) <= CONNECT_TOLERANCE)
    });
    let (_, (_, other)) = neighbours.next()?;
    if neighbours.next().is_some() || other.is_curved() {
        return None; // Only plain two-wall corners are rounded.
    }
    let mut radius = wall.corner_radius.max(other.corner_radius);
    if radius <= 1e-4 || !radius.is_finite() {
        return None;
    }
    let out_of = |w: &Wall| {
        if w.start.distance(point) <= CONNECT_TOLERANCE {
            (w.end - w.start).normalize()
        } else {
            (w.start - w.end).normalize()
        }
    };
    let (u, v) = (out_of(&wall), out_of(other));
    let angle = u.angle_to(v).abs();
    if !(0.05..=std::f32::consts::PI - 0.05).contains(&angle) {
        return None; // Nearly straight or folded back: nothing to round.
    }
    // The inside of the rounding needs a positive radius too.
    radius = radius.max(wall.thickness.max(other.thickness) * 0.55);
    let half = angle * 0.5;
    let mut tangent = radius / half.tan();
    let limit = 0.45 * wall.length().min(other.length());
    if tangent > limit {
        tangent = limit;
        radius = tangent * half.tan();
    }
    let bisector = (u + v).normalize();
    let centre = point + bisector * (radius / half.sin());
    let middle = centre - bisector * radius;
    let touch = point + u * tangent;
    let sweep = (middle - centre).angle_to(touch - centre);
    let n = (wall.segments.max(other.segments) / 4).clamp(2, 16);
    let mut arc: Vec<Vec2> = (0..=n)
        .map(|k| centre + Vec2::from_angle(sweep * k as f32 / n as f32).rotate(middle - centre))
        .collect();
    arc[n as usize] = touch;
    Some((arc, centre))
}

/// Footprint pieces of straight piece `index` against all other pieces.
fn straight_footprints(
    walls: &[(ObjectId, Wall)],
    index: usize,
    first: bool,
    last: bool,
) -> Vec<Footprint> {
    let (id, wall) = walls[index];
    if !piece_valid(&wall, MIN_PIECE) {
        return Vec::new();
    }
    let others: Vec<(ObjectId, Wall)> = walls
        .iter()
        .enumerate()
        .filter(|(i, (_, w))| *i != index && piece_valid(w, MIN_PIECE))
        .map(|(_, item)| *item)
        .collect();
    let dir = (wall.end - wall.start).normalize();
    let left = perp(dir);
    let half = wall.thickness * 0.5;

    let start = end_cap(&wall, wall.start, dir, &others);
    let end = end_cap(&wall, wall.end, -dir, &others);

    // Cut points where this wall passes through a crossing host.
    let mut cuts: Vec<(f32, Cap, Cap)> = Vec::new();
    for (other_id, other) in &others {
        let Some((s, _)) = crossing(&wall, other) else {
            continue;
        };
        let cut = covers(other, &wall) && (!covers(&wall, other) || other_id.0 < id.0);
        if !cut {
            continue;
        }
        let other_dir = (other.end - other.start).normalize();
        let other_left = perp(other_dir);
        let other_half = other.thickness * 0.5;
        // Face of the host facing this wall's start, and the opposite one.
        let near_side = -dir.dot(other_left).signum();
        let face = |side: f32| other.start + other_left * other_half * side;
        let hit = |offset: f32, side: f32| {
            line_hit(wall.start + left * offset, dir, face(side), other_dir)
        };
        let (Some(l1), Some(r1), Some(l2), Some(r2)) = (
            hit(half, near_side),
            hit(-half, near_side),
            hit(half, -near_side),
            hit(-half, -near_side),
        ) else {
            continue;
        };
        let cover = vec![range(other)];
        let before = Cap {
            left: l1,
            right: r1,
            middle: None,
            cover_left: cover.clone(),
            cover_right: Vec::new(),
        };
        let after = Cap {
            left: l2,
            right: r2,
            middle: None,
            cover_left: cover,
            cover_right: Vec::new(),
        };
        cuts.push((s, before, after));
    }
    cuts.sort_by(|a, b| a.0.total_cmp(&b.0));

    let mut pieces = Vec::new();
    let mut piece_start = start;
    for (_, before, after) in cuts {
        pieces.push((piece_start, before));
        piece_start = after;
    }
    pieces.push((piece_start, end));

    let whole = pieces.len() == 1;
    let count = pieces.len();
    pieces
        .into_iter()
        .enumerate()
        .filter_map(|(k, (start, end))| {
            let sides = (
                if first && k == 0 {
                    EdgeSide::Face(Face::Start)
                } else {
                    EdgeSide::Joint
                },
                if last && k + 1 == count {
                    EdgeSide::Face(Face::End)
                } else {
                    EdgeSide::Joint
                },
            );
            if whole {
                let (start, end) = untangle(&wall, start, end, half, left);
                piece(start, end, sides)
            } else {
                // Pieces between close crossings may vanish entirely.
                ordered(&wall, &start, &end)
                    .then(|| piece(start, end, sides))
                    .flatten()
            }
        })
        .collect()
}

/// Falls back to square ends where corners cross over (short walls between
/// acute corners), so every footprint keeps a positive area.
fn untangle(wall: &Wall, start: Cap, end: Cap, half: f32, left: Vec2) -> (Cap, Cap) {
    let ok = |s: &Cap, e: &Cap| ordered(wall, s, e);
    if ok(&start, &end) {
        return (start, end);
    }
    let start_sq = Cap::square(wall.start, left, half);
    let end_sq = Cap::square(wall.end, left, half);
    if ok(&start_sq, &end) {
        return (start_sq, end);
    }
    if ok(&start, &end_sq) {
        return (start, end_sq);
    }
    (start_sq, end_sq)
}

/// Whether a piece's start corners come before its end corners on both sides.
fn ordered(wall: &Wall, start: &Cap, end: &Cap) -> bool {
    along(wall, start.left) < along(wall, end.left) - 1e-5
        && along(wall, start.right) < along(wall, end.right) - 1e-5
}

fn piece(start: Cap, end: Cap, (start_side, end_side): (EdgeSide, EdgeSide)) -> Option<Footprint> {
    let mut points = Vec::new();
    let mut cover = Vec::new();
    let mut sides = Vec::new();
    // start: right → (middle) → left, along the start cap.
    points.push(start.right);
    if let Some(middle) = start.middle {
        cover.push(start.cover_right.clone());
        points.push(middle);
        cover.push(start.cover_left.clone());
        sides.extend([start_side; 2]);
    } else {
        cover.push(start.cover_left.clone());
        sides.push(start_side);
    }
    points.push(start.left);
    // Left face to the end cap.
    cover.push(Vec::new());
    sides.push(EdgeSide::Face(Face::Left));
    points.push(end.left);
    if let Some(middle) = end.middle {
        cover.push(end.cover_left.clone());
        points.push(middle);
        cover.push(end.cover_right.clone());
        sides.extend([end_side; 2]);
    } else {
        cover.push(end.cover_left.clone());
        sides.push(end_side);
    }
    points.push(end.right);
    // Right face back to the start.
    cover.push(Vec::new());
    sides.push(EdgeSide::Face(Face::Right));

    let footprint = Footprint {
        points,
        cover,
        sides,
    };
    (footprint.area() > 1e-8 && footprint.points.iter().all(|p| p.is_finite())).then_some(footprint)
}

/// Cap at `point`, an endpoint of `wall`; `out` points from it into the wall.
fn end_cap(wall: &Wall, point: Vec2, out: Vec2, others: &[(ObjectId, Wall)]) -> Cap {
    let half = wall.thickness * 0.5;
    // Left of the wall's own direction, whichever end this is.
    let dir = (wall.end - wall.start).normalize();
    let wall_left = perp(dir);
    let is_start = out.dot(dir) > 0.0;
    let square = Cap::square(point, wall_left, half);

    // Node: other walls with an endpoint here.
    let mut members: Vec<(Vec2, Wall)> = vec![(out, *wall)];
    for (_, other) in others {
        for (p, q) in [(other.start, other.end), (other.end, other.start)] {
            if p.distance(point) <= CONNECT_TOLERANCE {
                members.push(((q - p).normalize(), *other));
            }
        }
    }
    if members.len() > 1 {
        let duplicate = members[1..]
            .iter()
            .any(|(u, _)| u.angle_to(out).abs() < SAME_DIRECTION);
        let mut members: Vec<(Vec2, Wall)> = members
            .iter()
            .enumerate()
            .filter(|(i, (u, _))| {
                !members
                    .iter()
                    .enumerate()
                    .any(|(j, (v, _))| j != *i && u.angle_to(*v).abs() < SAME_DIRECTION)
            })
            .map(|(_, m)| *m)
            .collect();
        if duplicate || members.len() < 2 {
            return square;
        }
        return node_cap(wall, point, out, is_start, &mut members).unwrap_or(square);
    }

    // T: this end lies on another wall's line.
    for (_, host) in others {
        let (s, distance) = project(host.start, host.end, point);
        let host_length = host.start.distance(host.end);
        if distance > CONNECT_TOLERANCE
            || s <= CONNECT_TOLERANCE
            || s >= host_length - CONNECT_TOLERANCE
        {
            continue;
        }
        let host_dir = (host.end - host.start).normalize();
        let host_left = perp(host_dir);
        let side = out.dot(host_left);
        if side.abs() < 0.05 {
            continue; // Nearly parallel: no clean joint.
        }
        // Stop at the near face, or the far face when the host is lower.
        let near = side.signum();
        let face_side = if covers(host, wall) { near } else { -near };
        let face = point + host_left * host.thickness * 0.5 * face_side;
        let hit = |offset: f32| line_hit(point + wall_left * offset, dir, face, host_dir);
        let (Some(l), Some(r)) = (hit(half), hit(-half)) else {
            continue;
        };
        let limit = MITER_LIMIT * half.max(host.thickness * 0.5);
        if l.distance(point) > limit || r.distance(point) > limit {
            return square;
        }
        return Cap {
            left: l,
            right: r,
            middle: None,
            cover_left: vec![range(host)],
            cover_right: Vec::new(),
        };
    }
    square
}

/// Corners at a node of two or more walls (`members[0]` is this wall).
fn node_cap(
    wall: &Wall,
    point: Vec2,
    out: Vec2,
    is_start: bool,
    members: &mut [(Vec2, Wall)],
) -> Option<Cap> {
    let half = wall.thickness * 0.5;
    let angle = |u: Vec2| u.y.atan2(u.x);
    members.sort_by(|a, b| angle(a.0).total_cmp(&angle(b.0)));
    let me = members.iter().position(|(u, w)| *u == out && w == wall)?;
    let n = members.len();
    let (next_dir, next) = members[(me + 1) % n]; // counter-clockwise: on our left
    let (prev_dir, prev) = members[(me + n - 1) % n]; // clockwise: on our right

    let out_left = perp(out);
    // Our left side meets the next wall's right side, and vice versa.
    let left = line_hit(
        point + out_left * half,
        out,
        point - perp(next_dir) * next.thickness * 0.5,
        next_dir,
    )
    .unwrap_or(point + out_left * half);
    let right = line_hit(
        point - out_left * half,
        out,
        point + perp(prev_dir) * prev.thickness * 0.5,
        prev_dir,
    )
    .unwrap_or(point - out_left * half);

    let limit = MITER_LIMIT
        * members
            .iter()
            .map(|(_, w)| w.thickness * 0.5)
            .fold(half, f32::max);
    if left.distance(point) > limit || right.distance(point) > limit {
        return None;
    }
    let middle = (n >= 3).then_some(point);
    // Coverage of the faces between corners and node: the neighbour sharing each.
    let (cover_out_left, cover_out_right) = if n >= 3 {
        (vec![range(&next)], vec![range(&prev)])
    } else {
        (vec![range(&next)], Vec::new())
    };
    // Convert from the outward direction's left/right to the wall's own.
    Some(if is_start {
        Cap {
            left,
            right,
            middle,
            cover_left: cover_out_left,
            cover_right: cover_out_right,
        }
    } else if n >= 3 {
        Cap {
            left: right,
            right: left,
            middle,
            cover_left: cover_out_right,
            cover_right: cover_out_left,
        }
    } else {
        Cap {
            left: right,
            right: left,
            middle,
            cover_left: cover_out_left,
            cover_right: Vec::new(),
        }
    })
}

/// Triangle mesh data in world space.
#[derive(Clone, Default, Debug)]
pub struct MeshData {
    pub positions: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
    pub uvs: Vec<[f32; 2]>,
    /// A linear colour over the material for each point, or none at all.
    pub colors: Vec<[f32; 4]>,
    pub indices: Vec<u32>,
}

impl MeshData {
    /// Adds a flat triangle, wound so its face normal agrees with `normal`.
    pub(crate) fn triangle(&mut self, corners: [Vec3; 3], normal: Vec3, uv: impl Fn(Vec3) -> Vec2) {
        self.smooth_triangle(corners, [normal; 3], uv);
    }

    /// Adds a triangle with a normal per corner, wound to agree with them.
    /// Degenerate triangles are skipped.
    pub(crate) fn smooth_triangle(
        &mut self,
        mut corners: [Vec3; 3],
        mut normals: [Vec3; 3],
        uv: impl Fn(Vec3) -> Vec2,
    ) {
        let face = (corners[1] - corners[0]).cross(corners[2] - corners[0]);
        if face.length_squared() < 1e-14 {
            return;
        }
        if face.dot(normals[0] + normals[1] + normals[2]) < 0.0 {
            corners.swap(1, 2);
            normals.swap(1, 2);
        }
        let base = self.positions.len() as u32;
        for (corner, normal) in corners.into_iter().zip(normals) {
            self.positions.push(corner.to_array());
            self.normals.push(normal.normalize_or(Vec3::Y).to_array());
            self.uvs.push(uv(corner).to_array());
        }
        self.indices.extend([base, base + 1, base + 2]);
    }

    pub(crate) fn smooth_quad(
        &mut self,
        q: [Vec3; 4],
        n: [Vec3; 4],
        uv: impl Fn(Vec3) -> Vec2 + Copy,
    ) {
        self.smooth_triangle([q[0], q[1], q[2]], [n[0], n[1], n[2]], uv);
        self.smooth_triangle([q[0], q[2], q[3]], [n[0], n[2], n[3]], uv);
    }
}

/// A footprint edge with what the mesh needs to know about it.
#[derive(Clone, Debug)]
struct EdgeInfo {
    cover: Vec<(f32, f32)>,
    /// The long face it lies on, if any (not end caps or cut corners).
    side: Option<Face>,
    /// Arc centre of a curved face, for normals that shade smoothly.
    centre: Option<Vec2>,
    /// Bevels of its top and bottom edge, as used.
    top: Option<Bevel>,
    bottom: Option<Bevel>,
}

/// One footprint piece with its bevels resolved: the outline after upright
/// corners are cut, and rings of the outline at every profile height.
struct Solid {
    points: Vec<Vec2>,
    edges: Vec<EdgeInfo>,
    levels: Vec<f32>,
    rings: Vec<Vec<Vec2>>,
    lo: f32,
    hi: f32,
    ccw: bool,
}

#[derive(Clone)]
struct CornerProfile {
    points: Vec<Vec2>,
    centre: Option<Vec2>,
}

/// Inset of a profile at `r` (0 where it leaves the face, 1 at the top).
fn profile_offset(profile: BevelProfile, r: f32) -> f32 {
    match profile {
        BevelProfile::Chamfer => r,
        BevelProfile::Round => 1.0 - (1.0 - r * r).max(0.0).sqrt(),
    }
}

/// Height fraction of a profile's `k`-th of `n` points.
fn profile_rise(profile: BevelProfile, k: u32, n: u32) -> f32 {
    let t = k as f32 / n as f32;
    match profile {
        BevelProfile::Chamfer => t,
        BevelProfile::Round => (t * std::f32::consts::FRAC_PI_2).sin(),
    }
}

impl Solid {
    fn new<'a>(
        wall: &Wall,
        centre: Option<Vec2>,
        fp: &Footprint,
        bevels: &[Bevel; WallEdge::COUNT],
        junction: impl Fn(usize) -> Option<&'a CornerProfile>,
    ) -> Self {
        let (lo, hi) = range(wall);
        let ccw = signed_area(&fp.points) > 0.0;
        let n = fp.points.len();
        let edge_info = |i: usize| {
            let exposed = fp.cover[i].is_empty();
            let pick = |row: fn(Face) -> WallEdge| match fp.sides[i] {
                EdgeSide::Face(face) if exposed => {
                    Some(bevels[row(face).index()]).filter(|b| b.enabled)
                }
                _ => None,
            };
            EdgeInfo {
                cover: fp.cover[i].clone(),
                side: match fp.sides[i] {
                    EdgeSide::Face(face @ (Face::Left | Face::Right)) => Some(face),
                    _ => None,
                },
                centre: match fp.sides[i] {
                    EdgeSide::Face(Face::Left | Face::Right) => centre,
                    _ => None,
                },
                top: pick(WallEdge::Top),
                bottom: pick(WallEdge::Bottom),
            }
        };

        // Upright corners: cut the outline in plan.
        let mut points = Vec::new();
        let mut edges: Vec<EdgeInfo> = Vec::new();
        for i in 0..n {
            let prev = (i + n - 1) % n;
            let cut = junction(i).cloned().or_else(|| {
                corner_edge(fp, prev, i)
                    .map(|edge| bevels[edge.index()])
                    .filter(|b| b.enabled)
                    .and_then(|b| corner_cut(&fp.points, i, b, ccw))
            });
            match cut {
                Some(CornerProfile {
                    points: arc,
                    centre: arc_centre,
                }) => {
                    let (before, after) = (edge_info(prev), edge_info(i));
                    // The top and bottom bevels wrap around the corner when
                    // both faces have the same one.
                    let wrap = |a: Option<Bevel>, b: Option<Bevel>| a.filter(|_| a == b);
                    let corner = EdgeInfo {
                        cover: Vec::new(),
                        side: None,
                        centre: arc_centre,
                        top: wrap(before.top, after.top),
                        bottom: wrap(before.bottom, after.bottom),
                    };
                    for (k, p) in arc.iter().enumerate() {
                        points.push(*p);
                        edges.push(if k + 1 < arc.len() {
                            corner.clone()
                        } else {
                            after.clone()
                        });
                    }
                }
                None => {
                    points.push(fp.points[i]);
                    edges.push(edge_info(i));
                }
            }
        }

        let mut solid = Self {
            points,
            edges,
            levels: vec![lo, hi],
            rings: Vec::new(),
            lo,
            hi,
            ccw,
        };
        // Narrow the bevels, and finally drop them, where the outline would
        // turn inside out.
        let full = solid.edges.clone();
        for attempt in 0..7 {
            let scale = if attempt == 6 {
                0.0
            } else {
                0.5f32.powi(attempt)
            };
            for (edge, original) in solid.edges.iter_mut().zip(&full) {
                let narrow = |b: Option<Bevel>| {
                    b.map(|b| Bevel {
                        width: b.width * scale,
                        ..b
                    })
                    .filter(|b| b.width > 1e-5)
                };
                edge.top = narrow(original.top);
                edge.bottom = narrow(original.bottom);
            }
            if solid.build_rings() {
                break;
            }
        }
        solid
    }

    /// Inset of edge `i` at height `y`.
    fn inset_at(&self, i: usize, y: f32) -> f32 {
        let edge = &self.edges[i];
        if let Some(b) = edge.top {
            let r = (y - (self.hi - b.width)) / b.width;
            if r > 1e-6 {
                return b.width * profile_offset(b.profile, r.min(1.0));
            }
        }
        if let Some(b) = edge.bottom {
            let r = (self.lo + b.width - y) / b.width;
            if r > 1e-6 {
                return b.width * profile_offset(b.profile, r.min(1.0));
            }
        }
        0.0
    }

    /// Levels at every profile point of every edge, and the outline inset
    /// at each. False if an inset turns the outline inside out.
    fn build_rings(&mut self) -> bool {
        let mut levels = vec![self.lo, self.hi];
        for edge in &self.edges {
            if let Some(b) = edge.top {
                levels.extend(
                    (0..=b.segments).map(|k| {
                        self.hi - b.width + b.width * profile_rise(b.profile, k, b.segments)
                    }),
                );
            }
            if let Some(b) = edge.bottom {
                levels.extend(
                    (0..=b.segments).map(|k| {
                        self.lo + b.width - b.width * profile_rise(b.profile, k, b.segments)
                    }),
                );
            }
        }
        levels.sort_by(f32::total_cmp);
        levels.dedup_by(|a, b| (*a - *b).abs() < 1e-6);
        let mut rings = Vec::with_capacity(levels.len());
        for &y in &levels {
            let distances: Vec<f32> = (0..self.edges.len()).map(|i| self.inset_at(i, y)).collect();
            if distances.iter().all(|d| *d == 0.0) {
                rings.push(self.points.clone());
                continue;
            }
            // A margin, so the top never becomes a sliver.
            let margin: Vec<f32> = distances.iter().map(|d| d * 1.05).collect();
            if inset(&self.points, &margin).is_none() {
                return false;
            }
            match inset(&self.points, &distances) {
                Some(ring) => rings.push(ring),
                None => return false,
            }
        }
        self.levels = levels;
        self.rings = rings;
        true
    }

    /// The long-face edges: face, ends, and the widths of their top and
    /// bottom bevels.
    fn side_edges(&self) -> impl Iterator<Item = (Face, Vec2, Vec2, f32, f32)> + '_ {
        let n = self.points.len();
        (0..n).filter_map(move |i| {
            let edge = &self.edges[i];
            edge.side.map(|face| {
                (
                    face,
                    self.points[i],
                    self.points[(i + 1) % n],
                    edge.top.map_or(0.0, |b| b.width),
                    edge.bottom.map_or(0.0, |b| b.width),
                )
            })
        })
    }

    fn outward(&self, i: usize) -> Vec2 {
        let n = self.points.len();
        let edge = self.points[(i + 1) % n] - self.points[i];
        if self.ccw { -perp(edge) } else { perp(edge) }.normalize_or_zero()
    }

    /// Horizontal normal of edge `i`'s face at `p`: radial on curved faces.
    fn side_normal(&self, i: usize, p: Vec2) -> Vec3 {
        let flat = self.outward(i);
        let n = match self.edges[i].centre {
            Some(c) => {
                let r = (p - c).normalize_or(flat);
                if r.dot(flat) < 0.0 { -r } else { r }
            }
            None => flat,
        };
        Vec3::new(n.x, 0.0, n.y)
    }

    /// Bands of edge `i` that lie in its face's plane (no inset at either
    /// level), as (band, s at lower level, s at upper level) along the edge
    /// from `points[i]`.
    fn on_plane(&self, i: usize, origin: Vec2, dir: Vec2) -> Vec<Trap> {
        let n = self.points.len();
        let s = |p: Vec2| (p - origin).dot(dir);
        (0..self.levels.len() - 1)
            .filter(|&k| {
                self.inset_at(i, self.levels[k]) == 0.0
                    && self.inset_at(i, self.levels[k + 1]) == 0.0
            })
            .map(|k| {
                let (r0, r1) = (&self.rings[k], &self.rings[k + 1]);
                let (a0, b0) = (s(r0[i]), s(r0[(i + 1) % n]));
                let (a1, b1) = (s(r1[i]), s(r1[(i + 1) % n]));
                Trap {
                    y0: self.levels[k],
                    y1: self.levels[k + 1],
                    lo: (a0.min(b0), a1.min(b1)),
                    hi: (a0.max(b0), a1.max(b1)),
                }
            })
            .collect()
    }

    /// Adds this solid's faces. `others` are touching solids whose faces on
    /// the same planes hide this one's (only passed where bevels are
    /// involved; otherwise the junction cover decides).
    fn mesh(
        &self,
        mesh: &mut MeshData,
        others: &[&Solid],
        cut: Option<(&Param, &[Vec<Vec<Vec2>>; 2])>,
    ) {
        let n = self.points.len();
        if n < 3 || self.rings.is_empty() {
            return;
        }
        let plan_uv = |p: Vec3| Vec2::new(p.x, p.z);
        let top = self.rings.last().unwrap();
        for tri in triangulate(top) {
            mesh.triangle(tri.map(|i| top[i].extend_y(self.hi)), Vec3::Y, plan_uv);
        }
        let bottom = &self.rings[0];
        for tri in triangulate(bottom) {
            mesh.triangle(
                tri.map(|i| bottom[i].extend_y(self.lo)),
                Vec3::NEG_Y,
                plan_uv,
            );
        }

        for i in 0..n {
            let (a, b) = (self.points[i], self.points[(i + 1) % n]);
            let length = a.distance(b);
            if length < 1e-6 {
                continue;
            }
            let dir = (b - a) / length;
            let side_uv = move |p: Vec3| Vec2::new(Vec2::new(p.x, p.z).dot(dir), p.y);

            // Bevel strips between rings where the edge is inset.
            for k in 0..self.levels.len() - 1 {
                let (y0, y1) = (self.levels[k], self.levels[k + 1]);
                if self.inset_at(i, y0) == 0.0 && self.inset_at(i, y1) == 0.0 {
                    continue;
                }
                let (r0, r1) = (&self.rings[k], &self.rings[k + 1]);
                let quad = [
                    r0[i].extend_y(y0),
                    r0[(i + 1) % n].extend_y(y0),
                    r1[(i + 1) % n].extend_y(y1),
                    r1[i].extend_y(y1),
                ];
                let top_band = y0 + y1 > self.lo + self.hi;
                let bevel = if top_band {
                    self.edges[i].top
                } else {
                    self.edges[i].bottom
                };
                let Some(bevel) = bevel else {
                    continue;
                };
                let up = if top_band { Vec3::Y } else { Vec3::NEG_Y };
                let normal_at = |p: Vec3| match bevel.profile {
                    BevelProfile::Round => {
                        // Along the quarter circle: the side's normal at
                        // the face, straight up (or down) at the cap.
                        let r = if top_band {
                            (p.y - (self.hi - bevel.width)) / bevel.width
                        } else {
                            (self.lo + bevel.width - p.y) / bevel.width
                        }
                        .clamp(0.0, 1.0);
                        let side = self.side_normal(i, Vec2::new(p.x, p.z));
                        side * (1.0 - r * r).sqrt() + up * r
                    }
                    BevelProfile::Chamfer => Vec3::ZERO,
                };
                let normals = match bevel.profile {
                    BevelProfile::Round => quad.map(normal_at),
                    BevelProfile::Chamfer => {
                        // 45° in its profile: halfway between the side's
                        // normal and up, so it is smooth along curved faces
                        // and stays a hard edge against the side and cap.
                        quad.map(|p| {
                            (self.side_normal(i, Vec2::new(p.x, p.z)) + up).normalize_or_zero()
                        })
                    }
                };
                if normals[0] == Vec3::ZERO {
                    continue;
                }
                let face_n = crate::uv::quad_normal(quad, normals[0]);
                mesh.smooth_quad(quad, normals, |p| crate::uv::project(p, face_n));
            }

            // Upright parts in the face's plane, without the openings.
            let own = self.on_plane(i, a, dir);
            let opposing: Vec<Trap> = others
                .iter()
                .flat_map(|other| other.facing(a, dir))
                .collect();
            let holes = match (cut, self.edges[i].side) {
                (Some((param, holes)), Some(face)) => {
                    let side = if face == Face::Left { 0 } else { 1 };
                    openings::on_run(&holes[side], param.t(a), param.t(b), length)
                }
                _ => Vec::new(),
            };
            let quad = |mesh: &mut MeshData, q: [(f32, f32); 4]| {
                let corners = q.map(|(s, y)| (a + dir * s).extend_y(y));
                let normals = corners.map(|p| self.side_normal(i, Vec2::new(p.x, p.z)));
                mesh.smooth_quad(corners, normals, side_uv);
            };
            let emit = |mesh: &mut MeshData, t: &Trap| {
                let whole = [
                    (t.lo.0, t.y0),
                    (t.hi.0, t.y0),
                    (t.hi.1, t.y1),
                    (t.lo.1, t.y1),
                ];
                let (c0, c1) = (t.lo.0.max(t.lo.1), t.hi.0.min(t.hi.1));
                if holes.is_empty() || c1 <= c0 {
                    quad(mesh, whole);
                    return;
                }
                // Slanted ends (beside bevels) stay whole; openings keep
                // clear of them.
                quad(
                    mesh,
                    [(t.lo.0, t.y0), (c0, t.y0), (c0, t.y1), (t.lo.1, t.y1)],
                );
                quad(
                    mesh,
                    [(c1, t.y0), (t.hi.0, t.y0), (t.hi.1, t.y1), (c1, t.y1)],
                );
                for q in openings::band(c0, c1, t.y0, t.y1, &holes) {
                    quad(mesh, q.map(|p| (p.x, p.y)));
                }
            };
            for t in &own {
                if opposing.is_empty() {
                    // Junction cover: neighbour height ranges hide the face.
                    for (y0, y1) in uncovered(t.y0, t.y1, &self.edges[i].cover) {
                        emit(mesh, &t.between(y0, y1));
                    }
                } else {
                    for part in t.minus(&opposing) {
                        emit(mesh, &part);
                    }
                }
            }
        }
    }

    /// This solid's upright faces lying on the line `origin + dir·s` and
    /// facing the other way, in that line's `s`.
    fn facing(&self, origin: Vec2, dir: Vec2) -> Vec<Trap> {
        let n = self.points.len();
        let mut traps = Vec::new();
        for j in 0..n {
            let (p, q) = (self.points[j], self.points[(j + 1) % n]);
            let length = p.distance(q);
            if length < 1e-6 || ((q - p) / length).dot(dir) > -0.9999 {
                continue;
            }
            let off = |x: Vec2| (x - origin).perp_dot(dir).abs();
            if off(p) > CONNECT_TOLERANCE * 10.0 || off(q) > CONNECT_TOLERANCE * 10.0 {
                continue;
            }
            traps.extend(self.on_plane(j, origin, dir));
        }
        traps
    }
}

/// A trapezoid in a face's plane: between heights `y0` and `y1`, from `lo`
/// to `hi` along the face, each given at (y0, y1).
#[derive(Clone, Copy, Debug)]
struct Trap {
    y0: f32,
    y1: f32,
    lo: (f32, f32),
    hi: (f32, f32),
}

fn lerp_at(v: (f32, f32), t: f32) -> f32 {
    v.0 + (v.1 - v.0) * t
}

impl Trap {
    /// The part between heights `a` and `b` (within the trapezoid).
    fn between(&self, a: f32, b: f32) -> Trap {
        let span = (self.y1 - self.y0).max(1e-12);
        let (ta, tb) = ((a - self.y0) / span, (b - self.y0) / span);
        Trap {
            y0: a,
            y1: b,
            lo: (lerp_at(self.lo, ta), lerp_at(self.lo, tb)),
            hi: (lerp_at(self.hi, ta), lerp_at(self.hi, tb)),
        }
    }

    /// This trapezoid minus the union of `others`, as trapezoids.
    fn minus(&self, others: &[Trap]) -> Vec<Trap> {
        // Split heights: every overlapping band edge.
        let mut cuts = vec![self.y0, self.y1];
        for o in others {
            for y in [o.y0, o.y1] {
                if y > self.y0 + 1e-6 && y < self.y1 - 1e-6 {
                    cuts.push(y);
                }
            }
        }
        cuts.sort_by(f32::total_cmp);
        cuts.dedup_by(|a, b| (*a - *b).abs() < 1e-6);
        let mut out = Vec::new();
        for band in cuts.windows(2) {
            let (ya, yb) = (band[0], band[1]);
            let me = self.between(ya, yb);
            let parts: Vec<Trap> = others
                .iter()
                .filter(|o| o.y0 <= ya + 1e-6 && o.y1 >= yb - 1e-6)
                .map(|o| o.between(ya, yb))
                .collect();
            // Further split where any two bounds cross, so their order is
            // fixed within each piece.
            let mut bounds = vec![me.lo, me.hi];
            for p in &parts {
                bounds.extend([p.lo, p.hi]);
            }
            let mut ts = vec![0.0, 1.0];
            for x in 0..bounds.len() {
                for y in x + 1..bounds.len() {
                    let (f, g) = (bounds[x], bounds[y]);
                    let (d0, d1) = (f.0 - g.0, f.1 - g.1);
                    if d0 * d1 < 0.0 {
                        ts.push(d0 / (d0 - d1));
                    }
                }
            }
            ts.sort_by(f32::total_cmp);
            ts.dedup_by(|a, b| (*a - *b).abs() < 1e-6);
            for t in ts.windows(2) {
                let (yc, yd) = (ya + (yb - ya) * t[0], ya + (yb - ya) * t[1]);
                let me = me.between(yc, yd);
                let mut covered: Vec<Trap> = parts.iter().map(|p| p.between(yc, yd)).collect();
                let mid = |v: (f32, f32)| (v.0 + v.1) * 0.5;
                covered.sort_by(|p, q| mid(p.lo).total_cmp(&mid(q.lo)));
                let mut cursor = me.lo;
                for c in covered {
                    if mid(c.hi) <= mid(cursor) {
                        continue;
                    }
                    if mid(c.lo) > mid(cursor) {
                        let end = if mid(c.lo) < mid(me.hi) { c.lo } else { me.hi };
                        out.push(Trap {
                            lo: cursor,
                            hi: end,
                            ..me
                        });
                    }
                    cursor = c.hi;
                    if mid(cursor) >= mid(me.hi) {
                        break;
                    }
                }
                if mid(cursor) < mid(me.hi) {
                    out.push(Trap {
                        lo: cursor,
                        hi: me.hi,
                        ..me
                    });
                }
            }
        }
        out.retain(|t| (t.hi.0 - t.lo.0 + t.hi.1 - t.lo.1) * (t.y1 - t.y0) > 1e-10);
        out
    }
}

/// An upright corner of `points` at vertex `i` cut by `bevel`: the points
/// replacing it (from the previous edge to the next) and, for a rounded
/// cut, the rounding's centre. `None` at reflex corners.
fn corner_cut(points: &[Vec2], i: usize, bevel: Bevel, ccw: bool) -> Option<CornerProfile> {
    let n = points.len();
    let (prev, v, next) = (points[(i + n - 1) % n], points[i], points[(i + 1) % n]);
    let turn = (v - prev).perp_dot(next - v);
    if (turn > 0.0) != ccw || turn.abs() < 1e-9 {
        return None; // Reflex or straight: nothing to cut away.
    }
    let width = bevel
        .width
        .min(0.45 * v.distance(prev))
        .min(0.45 * v.distance(next));
    if width <= 1e-5 {
        return None;
    }
    let (u1, u2) = ((prev - v).normalize(), (next - v).normalize());
    Some(corner_profile(v, u1, u2, Bevel { width, ..bevel }))
}

fn corner_profile(v: Vec2, u1: Vec2, u2: Vec2, bevel: Bevel) -> CornerProfile {
    let width = bevel.width;
    let (t1, t2) = (v + u1 * width, v + u2 * width);
    match bevel.profile {
        BevelProfile::Chamfer => CornerProfile {
            points: vec![t1, t2],
            centre: None,
        },
        BevelProfile::Round => {
            let half = u1.angle_to(u2).abs() * 0.5;
            let centre = v + (u1 + u2).normalize() * (width / half.cos());
            let sweep = (t1 - centre).angle_to(t2 - centre);
            let steps = bevel.segments.clamp(1, 16);
            let mut arc: Vec<Vec2> = (0..=steps)
                .map(|k| {
                    centre + Vec2::from_angle(sweep * k as f32 / steps as f32).rotate(t1 - centre)
                })
                .collect();
            arc[0] = t1;
            arc[steps as usize] = t2;
            CornerProfile {
                points: arc,
                centre: Some(centre),
            }
        }
    }
}

/// The outline with edge `i` moved inward by `distances[i]`, or `None` if
/// that would flip an edge or the outline.
fn inset(points: &[Vec2], distances: &[f32]) -> Option<Vec<Vec2>> {
    let n = points.len();
    let ccw = signed_area(points) > 0.0;
    let line = |i: usize| {
        let (a, b) = (points[i], points[(i + 1) % n]);
        let edge = b - a;
        let inward = if ccw { perp(edge) } else { -perp(edge) }.normalize_or_zero();
        (a + inward * distances[i], edge, inward * distances[i])
    };
    let result: Vec<Vec2> = (0..n)
        .map(|i| {
            let (p0, e0, shift0) = line((i + n - 1) % n);
            let (p1, e1, shift1) = line(i);
            // Parallel neighbours (an arc's tangent end): take the larger shift.
            line_hit(p0, e0, p1, e1).unwrap_or(
                points[i]
                    + if shift1.length_squared() >= shift0.length_squared() {
                        shift1
                    } else {
                        shift0
                    },
            )
        })
        .collect();
    let flipped = (0..n).any(|i| {
        let before = points[(i + 1) % n] - points[i];
        let after = result[(i + 1) % n] - result[i];
        before.length() > 1e-6 && after.dot(before) <= 0.0
    });
    let area = signed_area(&result);
    let valid = !flipped
        && result.iter().all(|p| p.is_finite())
        && area.abs() > 1e-9
        && (area > 0.0) == ccw;
    valid.then_some(result)
}

/// Parts of `lo..hi` not covered by any of `cover`.
fn uncovered(lo: f32, hi: f32, cover: &[(f32, f32)]) -> Vec<(f32, f32)> {
    let mut spans = vec![(lo, hi)];
    for &(c0, c1) in cover {
        spans = spans
            .into_iter()
            .flat_map(|(a, b)| {
                let mut parts = Vec::new();
                if c0 > a {
                    parts.push((a, b.min(c0)));
                }
                if c1 < b {
                    parts.push((a.max(c1), b));
                }
                parts
            })
            .filter(|(a, b)| b - a > 1e-5)
            .collect();
    }
    spans
}

/// Ear-clipping triangulation of a simple polygon (either winding).
pub(crate) fn triangulate(points: &[Vec2]) -> Vec<[usize; 3]> {
    let mut remaining: Vec<usize> = (0..points.len()).collect();
    let orientation = signed_area(points).signum();
    let mut triangles = Vec::new();
    let mut guard = 0;
    while remaining.len() > 3 && guard < points.len() * points.len() {
        guard += 1;
        let n = remaining.len();
        let mut clipped = false;
        for k in 0..n {
            let (i0, i1, i2) = (
                remaining[(k + n - 1) % n],
                remaining[k],
                remaining[(k + 1) % n],
            );
            let (a, b, c) = (points[i0], points[i1], points[i2]);
            if (b - a).perp_dot(c - b) * orientation <= 0.0 || straight(a, b, c) {
                continue; // reflex or collinear
            }
            let inside = remaining.iter().any(|&j| {
                j != i0 && j != i1 && j != i2 && in_triangle(points[j], a, b, c, orientation)
            });
            if inside {
                continue;
            }
            triangles.push([i0, i1, i2]);
            remaining.remove(k);
            clipped = true;
            break;
        }
        if !clipped {
            // Degenerate leftovers (collinear points): drop one vertex.
            remaining.remove(0);
        }
    }
    if remaining.len() == 3 {
        let (a, b, c) = (
            points[remaining[0]],
            points[remaining[1]],
            points[remaining[2]],
        );
        if !straight(a, b, c) {
            triangles.push([remaining[0], remaining[1], remaining[2]]);
        }
    }
    triangles
}

/// How close to a line, in metres, a point counts as on it.
const ON_LINE: f32 = 5e-6;

/// Whether one of the three corners lies on the line of the other two.
fn straight(a: Vec2, b: Vec2, c: Vec2) -> bool {
    let longest = a.distance(b).max(b.distance(c)).max(c.distance(a));
    (b - a).perp_dot(c - b).abs() <= ON_LINE * longest
}

/// Inside the triangle or on its border.
fn in_triangle(p: Vec2, a: Vec2, b: Vec2, c: Vec2, orientation: f32) -> bool {
    [(a, b), (b, c), (c, a)]
        .iter()
        .all(|&(u, v)| (v - u).perp_dot(p - u) * orientation >= -ON_LINE * u.distance(v))
}

/// Shortest distance between segments `a0..a1` and `b0..b1`.
pub fn segment_distance(a0: Vec2, a1: Vec2, b0: Vec2, b1: Vec2) -> f32 {
    let crossed = {
        let (u, v) = (a1 - a0, b1 - b0);
        let denom = u.perp_dot(v);
        denom.abs() > 1e-12 && {
            let s = (b0 - a0).perp_dot(v) / denom;
            let t = (b0 - a0).perp_dot(u) / denom;
            (0.0..=1.0).contains(&s) && (0.0..=1.0).contains(&t)
        }
    };
    if crossed {
        return 0.0;
    }
    let point_segment = |p: Vec2, a: Vec2, b: Vec2| {
        let ab = b - a;
        let t = if ab.length_squared() > 0.0 {
            ((p - a).dot(ab) / ab.length_squared()).clamp(0.0, 1.0)
        } else {
            0.0
        };
        p.distance(a + ab * t)
    };
    point_segment(a0, b0, b1)
        .min(point_segment(a1, b0, b1))
        .min(point_segment(b0, a0, a1))
        .min(point_segment(b1, a0, a1))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    fn wall(x0: f32, z0: f32, x1: f32, z1: f32) -> Wall {
        Wall {
            start: Vec2::new(x0, z0),
            end: Vec2::new(x1, z1),
            height: 3.0,
            thickness: 0.2,
            elevation: 0.0,
            ..Wall::default()
        }
    }

    fn scene(walls: &[Wall]) -> Vec<(ObjectId, Wall)> {
        walls
            .iter()
            .enumerate()
            .map(|(i, w)| (ObjectId(i as u64 + 1), *w))
            .collect()
    }

    fn total_area(walls: &[Wall]) -> f32 {
        let scene = scene(walls);
        (0..scene.len())
            .flat_map(|i| footprints(&scene, i))
            .map(|f| f.area())
            .sum()
    }

    fn assert_close(actual: f32, expected: f32) {
        assert!(
            (actual - expected).abs() < 1e-4,
            "area {actual} != expected {expected} (gap if less, overlap if more)"
        );
    }

    #[test]
    fn single_wall_is_a_box() {
        assert_close(total_area(&[wall(0.0, 0.0, 4.0, 0.0)]), 0.8);
    }

    #[test]
    fn l_corner_has_no_gap_or_overlap() {
        // Union: [-0.1, 4] x [-0.1, 0.1] plus [-0.1, 0.1] x [0.1, 4].
        let walls = [wall(0.0, 0.0, 4.0, 0.0), wall(0.0, 0.0, 0.0, 4.0)];
        assert_close(total_area(&walls), 0.82 + 0.78);
        // Either drawing direction gives the same result.
        let walls = [wall(4.0, 0.0, 0.0, 0.0), wall(0.0, 4.0, 0.0, 0.0)];
        assert_close(total_area(&walls), 0.82 + 0.78);
    }

    #[test]
    fn oblique_corner_has_no_gap_or_overlap() {
        // Two walls at 60°: union area = sum minus the shared corner region,
        // checked against the same walls joined by a square fill.
        let a = wall(0.0, 0.0, 4.0, 0.0);
        let dir = Vec2::from_angle(60f32.to_radians());
        let b = Wall {
            end: dir * 4.0,
            ..wall(0.0, 0.0, 0.0, 0.0)
        };
        let scene = scene(&[a, b]);
        let pieces: Vec<Footprint> = (0..2).flat_map(|i| footprints(&scene, i)).collect();
        // Mitred pieces share one edge: their union is their sum, and each
        // stays a simple quadrilateral.
        assert_eq!(pieces.len(), 2);
        assert!(pieces.iter().all(|p| p.points.len() == 4));
        let shared = pieces[0]
            .points
            .iter()
            .filter(|p| pieces[1].points.iter().any(|q| q.distance(**p) < 1e-5))
            .count();
        assert_eq!(shared, 2, "mitred walls meet along one common edge");
    }

    #[test]
    fn t_junction_stops_at_host_face() {
        // Host [-2, 2] x [-0.1, 0.1]; stem from the face at z = 0.1 to 3.
        let walls = [wall(-2.0, 0.0, 2.0, 0.0), wall(0.0, 0.0, 0.0, 3.0)];
        assert_close(total_area(&walls), 0.8 + 0.2 * 2.9);
    }

    #[test]
    fn t_junction_with_different_thickness() {
        let host = Wall {
            thickness: 0.4,
            ..wall(-2.0, 0.0, 2.0, 0.0)
        };
        let stem = wall(0.0, 0.0, 0.0, 3.0);
        assert_close(total_area(&[host, stem]), 4.0 * 0.4 + 0.2 * 2.8);
    }

    #[test]
    fn crossing_cuts_one_wall() {
        let walls = [wall(-2.0, 0.0, 2.0, 0.0), wall(0.0, -2.0, 0.0, 2.0)];
        assert_close(total_area(&walls), 0.8 + 0.8 - 0.04);
        let scene = scene(&walls);
        assert_eq!(footprints(&scene, 0).len(), 1, "lower id stays whole");
        assert_eq!(footprints(&scene, 1).len(), 2, "the other is cut in two");
    }

    #[test]
    fn three_way_node_fills_the_centre() {
        let walls = [
            wall(0.0, 0.0, 3.0, 0.0),
            wall(0.0, 0.0, 0.0, 3.0),
            wall(0.0, 0.0, -3.0, 0.0),
        ];
        assert_close(total_area(&walls), 1.2 + 0.2 * 2.9);
        let walls = [
            wall(0.0, 0.0, 3.0, 0.0),
            wall(0.0, 0.0, 0.0, 3.0),
            wall(0.0, 0.0, -3.0, 0.0),
            wall(0.0, 0.0, 0.0, -3.0),
        ];
        assert_close(total_area(&walls), 1.2 + 1.2 - 0.04);
    }

    #[test]
    fn shorter_stem_faces_close_the_step() {
        // A 1 m stem against a 3 m host: the host's face above the stem is
        // the host's own; the stem's end face is fully covered and omitted.
        let host = wall(-2.0, 0.0, 2.0, 0.0);
        let stem = Wall {
            height: 1.0,
            ..wall(0.0, 0.0, 0.0, 3.0)
        };
        let scene1 = scene(&[host, stem]);
        let short_mesh = mesh(&scene1, 1);
        // Box minus the hidden end face: top 2 + bottom 2 + 3 sides × 2.
        assert_eq!(short_mesh.indices.len() / 3, 2 + 2 + 3 * 2);

        // A taller stem shows its part above the host on both host faces.
        let tall = Wall {
            height: 5.0,
            ..wall(0.0, 0.0, 0.0, 3.0)
        };
        let scene2 = scene(&[host, tall]);
        let pieces = footprints(&scene2, 1);
        assert_close(pieces.iter().map(Footprint::area).sum(), 0.2 * 3.1);
        let tall_mesh = mesh(&scene2, 1);
        assert_eq!(tall_mesh.indices.len() / 3, 2 + 2 + 4 * 2);
    }

    #[test]
    fn normals_point_away_from_the_wall() {
        let walls = [
            wall(0.0, 0.0, 4.0, 0.0),
            wall(0.0, 0.0, 0.0, 4.0),
            wall(2.0, -2.0, 2.0, 2.0),
        ];
        let scene = scene(&walls);
        for (i, w) in walls.iter().enumerate() {
            let mesh = mesh(&scene, i);
            for tri in mesh.indices.chunks(3) {
                let p: [Vec3; 3] =
                    std::array::from_fn(|k| Vec3::from(mesh.positions[tri[k] as usize]));
                let normal = Vec3::from(mesh.normals[tri[0] as usize]);
                let face = (p[1] - p[0]).cross(p[2] - p[0]);
                assert!(face.dot(normal) > 0.0, "winding matches the normal");
                if normal.y == 0.0 {
                    // Side faces point away from the wall's line.
                    let centre = (p[0] + p[1] + p[2]) / 3.0;
                    let c = Vec2::new(centre.x, centre.z);
                    let dir = (w.end - w.start).normalize();
                    let s = (c - w.start).dot(dir).clamp(0.0, w.start.distance(w.end));
                    let closest = w.start + dir * s;
                    let away = c - closest;
                    if away.length() > 1e-4 {
                        assert!(Vec2::new(normal.x, normal.z).dot(away) > -1e-4);
                    }
                }
            }
        }
    }

    #[test]
    fn invalid_inputs_are_safe() {
        let cases = [
            wall(1.0, 1.0, 1.0, 1.0), // zero length
            Wall {
                thickness: 0.0,
                ..wall(0.0, 0.0, 1.0, 0.0)
            }, // no thickness
            Wall {
                height: -1.0,
                ..wall(0.0, 0.0, 1.0, 0.0)
            }, // negative height
            Wall {
                start: Vec2::new(f32::NAN, 0.0),
                ..wall(0.0, 0.0, 1.0, 0.0)
            },
        ];
        for case in cases {
            assert!(!is_valid(&case));
            let scene = scene(&[case, wall(0.0, 0.0, 4.0, 0.0)]);
            assert!(footprints(&scene, 0).is_empty());
            // A valid neighbour is unaffected by the invalid wall.
            assert_close(footprints(&scene, 1).iter().map(Footprint::area).sum(), 0.8);
        }
    }

    fn assert_finite(walls: &[Wall]) {
        let scene = scene(walls);
        for i in 0..walls.len() {
            let pieces = footprints(&scene, i);
            for piece in &pieces {
                assert!(piece.area() > 0.0);
            }
            let mesh = mesh(&scene, i);
            assert!(mesh.positions.iter().flatten().all(|v| v.is_finite()));
        }
    }

    #[test]
    fn degenerate_layouts_stay_finite() {
        // Exact duplicate on top of a wall (what Ctrl+D makes).
        assert_finite(&[wall(0.0, 0.0, 4.0, 0.0), wall(0.0, 0.0, 4.0, 0.0)]);
        // 5° acute corner.
        let dir = Vec2::from_angle(5f32.to_radians());
        let acute = Wall {
            end: dir * 4.0,
            ..wall(0.0, 0.0, 0.0, 0.0)
        };
        assert_finite(&[wall(0.0, 0.0, 4.0, 0.0), acute]);
        // A short wall between two acute corners.
        let a = Wall {
            start: Vec2::from_angle(170f32.to_radians()) * 3.0,
            ..wall(0.0, 0.0, 0.0, 0.0)
        };
        let b = wall(0.0, 0.0, 0.05, 0.0);
        let c = Wall {
            start: Vec2::new(0.05, 0.0),
            end: Vec2::new(0.05, 0.0) + Vec2::from_angle(10f32.to_radians()) * 3.0,
            ..wall(0.0, 0.0, 0.0, 0.0)
        };
        assert_finite(&[a, b, c]);
        // Straight continuation of different thickness.
        let thick = Wall {
            thickness: 0.4,
            ..wall(4.0, 0.0, 8.0, 0.0)
        };
        assert_finite(&[wall(0.0, 0.0, 4.0, 0.0), thick]);
        assert_close(total_area(&[wall(0.0, 0.0, 4.0, 0.0), thick]), 0.8 + 1.6);
    }

    #[test]
    fn segment_distance_cases() {
        let d = segment_distance(
            Vec2::ZERO,
            Vec2::X,
            Vec2::new(0.5, -1.0),
            Vec2::new(0.5, 1.0),
        );
        assert_eq!(d, 0.0);
        let d = segment_distance(
            Vec2::ZERO,
            Vec2::X,
            Vec2::new(2.0, 0.0),
            Vec2::new(3.0, 0.0),
        );
        assert!((d - 1.0).abs() < 1e-6);
    }

    fn mesh_of(walls: &[Wall], i: usize) -> MeshData {
        mesh(&scene(walls), i)
    }

    fn bounds(mesh: &MeshData) -> (Vec3, Vec3) {
        mesh.positions.iter().map(|p| Vec3::from(*p)).fold(
            (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN)),
            |(lo, hi), p| (lo.min(p), hi.max(p)),
        )
    }

    fn assert_winding(mesh: &MeshData) {
        for tri in mesh.indices.chunks(3) {
            let p: [Vec3; 3] = std::array::from_fn(|k| Vec3::from(mesh.positions[tri[k] as usize]));
            let normal = Vec3::from(mesh.normals[tri[0] as usize]);
            assert!(normal.is_finite() && (normal.length() - 1.0).abs() < 1e-3);
            let face = (p[1] - p[0]).cross(p[2] - p[0]);
            assert!(face.dot(normal) > -1e-7, "winding matches the normal");
        }
    }

    #[test]
    fn half_circle_keeps_its_thickness() {
        // Radius 2 half circle: footprint = π · r · t.
        let arc = Wall {
            bulge: 2.0,
            segments: 64,
            ..wall(-2.0, 0.0, 2.0, 0.0)
        };
        assert!(arc.is_curved());
        let (centre, radius, sweep) = arc.arc().unwrap();
        assert!(centre.length() < 1e-4 && (radius - 2.0).abs() < 1e-4);
        assert!((sweep.abs() - std::f32::consts::PI).abs() < 1e-4);
        let n = 64.0;
        let exact = std::f32::consts::PI * 2.0 * 0.2;
        // Chord pieces: the polygonal ring is slightly smaller than the arc.
        let polygon = exact * (std::f32::consts::PI / n).sin() / (std::f32::consts::PI / n);
        let area = total_area(&[arc]);
        assert!((area - polygon).abs() < 2e-3, "area {area} vs {polygon}");
        // Every point of the mesh is within half the thickness of the arc.
        for p in &mesh_of(&[arc], 0).positions {
            let d = Vec2::new(p[0], p[2]).length();
            assert!((d - 2.0).abs() <= 0.1 + 1e-3, "distance {d}");
        }
        assert_winding(&mesh_of(&[arc], 0));
    }

    #[test]
    fn curved_wall_joins_a_straight_one() {
        // An arc ending where a straight wall starts: no gap, no overlap
        // compared with the same pieces drawn as separate straight walls.
        let arc = Wall {
            bulge: 1.0,
            segments: 8,
            ..wall(0.0, 0.0, 4.0, 0.0)
        };
        let line = arc.polyline();
        let straight = wall(4.0, 0.0, 4.0, 3.0);
        let mut pieces: Vec<Wall> = line
            .windows(2)
            .map(|w| wall(w[0].x, w[0].y, w[1].x, w[1].y))
            .collect();
        pieces.push(straight);
        assert_close(total_area(&[arc, straight]), total_area(&pieces));
    }

    #[test]
    fn invalid_curves_are_rejected() {
        let tight = Wall {
            thickness: 4.5,
            bulge: 2.0,
            ..wall(-2.0, 0.0, 2.0, 0.0)
        };
        assert!(!is_valid(&tight), "inner face would turn inside out");
        let nan = Wall {
            bulge: f32::NAN,
            ..wall(0.0, 0.0, 4.0, 0.0)
        };
        assert!(!is_valid(&nan));
        // Bulges beyond a half circle are limited.
        let over = Wall {
            bulge: 10.0,
            ..wall(-2.0, 0.0, 2.0, 0.0)
        };
        assert!((over.arc().unwrap().1 - 2.0).abs() < 1e-4);
    }

    #[test]
    fn rounded_corner_replaces_the_sharp_one() {
        let a = Wall {
            corner_radius: 1.0,
            ..wall(0.0, 0.0, 4.0, 0.0)
        };
        let b = wall(4.0, 0.0, 4.0, 4.0);
        let sharp = total_area(&[wall(0.0, 0.0, 4.0, 0.0), b]);
        let round = total_area(&[a, b]);
        // The rounded centre line is shorter by (2 − π/2)·r.
        let expected = sharp - (2.0 - std::f32::consts::FRAC_PI_2) * 1.0 * 0.2;
        assert!((round - expected).abs() < 0.01, "{round} vs {expected}");
        // The corner point itself is no longer inside the walls.
        let scene = scene(&[a, b]);
        for i in 0..2 {
            for p in &mesh(&scene, i).positions {
                assert!(Vec2::new(p[0], p[2]).distance(Vec2::new(4.1, -0.1)) > 0.2);
            }
        }
        // Three walls at a node stay sharp.
        let c = wall(4.0, 0.0, 8.0, 0.0);
        assert_close(
            total_area(&[a, b, c]),
            total_area(&[wall(0.0, 0.0, 4.0, 0.0), b, c]),
        );
    }

    #[test]
    fn bevel_keeps_dimensions_and_defaults_off() {
        let plain = wall(0.0, 0.0, 4.0, 0.0);
        assert!(
            plain.bevel.0.iter().all(|b| !b.enabled),
            "bevels are off by default"
        );
        let plain_mesh = mesh_of(&[plain], 0);
        for profile in [BevelProfile::Chamfer, BevelProfile::Round] {
            let bevelled = Wall {
                bevel: tops(Bevel {
                    enabled: true,
                    width: 0.05,
                    segments: 4,
                    profile,
                }),
                ..plain
            };
            let mesh = mesh_of(&[bevelled], 0);
            assert!(mesh.indices.len() > plain_mesh.indices.len());
            assert_eq!(bounds(&mesh), bounds(&plain_mesh), "same outer size");
            assert_winding(&mesh);
            // The top edge is cut: no vertex at the outer top corner line
            // except at the wall's ends (sides are exposed there too).
            let top: Vec<Vec3> = mesh
                .positions
                .iter()
                .map(|p| Vec3::from(*p))
                .filter(|p| (p.y - 3.0).abs() < 1e-5)
                .collect();
            assert!(top.iter().all(|p| p.z.abs() <= 0.05 + 1e-4));
        }
        // A bevel wider than the wall is limited instead of breaking it.
        let huge = Wall {
            bevel: tops(Bevel {
                enabled: true,
                width: 5.0,
                ..Default::default()
            }),
            ..plain
        };
        let mesh = mesh_of(&[huge], 0);
        assert_eq!(bounds(&mesh), bounds(&plain_mesh));
        assert_winding(&mesh);
    }

    #[test]
    fn bevelled_corner_has_no_seam_faces() {
        // Shared edges keep their position, so joined bevelled walls still
        // cover the same footprint as unbevelled ones.
        let bevel = tops(Bevel {
            enabled: true,
            ..Default::default()
        });
        let a = Wall {
            bevel,
            ..wall(0.0, 0.0, 4.0, 0.0)
        };
        let b = Wall {
            bevel,
            ..wall(4.0, 0.0, 4.0, 4.0)
        };
        assert_close(total_area(&[a, b]), 1.60);
        for i in 0..2 {
            assert_winding(&mesh_of(&[a, b], i));
        }
    }

    fn assert_ring(arc: &Wall, mesh: &MeshData) {
        let (centre, radius, _) = arc.arc().unwrap();
        for p in &mesh.positions {
            assert!(p.iter().all(|v| v.is_finite()));
            let d = Vec2::new(p[0], p[2]).distance(centre);
            // Pieces are chords: allow their sag.
            let n = arc.segments as f32;
            let sag = radius * (1.0 - (std::f32::consts::PI / n).cos());
            assert!(
                (d - radius).abs() <= arc.thickness * 0.5 + sag + 1e-3,
                "distance {d}"
            );
        }
        assert_winding(mesh);
    }

    #[test]
    fn shallow_and_tight_arcs_stay_valid() {
        let shallow = Wall {
            bulge: 0.02,
            segments: 24,
            ..wall(-2.0, 0.0, 2.0, 0.0)
        };
        assert!(shallow.is_curved());
        assert_ring(&shallow, &mesh_of(&[shallow], 0));
        // Radius 2, just above half the thickness.
        let tight = Wall {
            thickness: 3.9,
            bulge: 2.0,
            segments: 32,
            ..wall(-2.0, 0.0, 2.0, 0.0)
        };
        assert!(is_valid(&tight));
        // The same curve from two pieces would fold its inner face.
        assert!(!is_valid(&Wall {
            segments: 2,
            ..tight
        }));
        assert_ring(&tight, &mesh_of(&[tight], 0));
        assert!(total_area(&[tight]) > 0.0);
    }

    #[test]
    fn stem_on_an_arc_vertex_joins_cleanly() {
        let arc = Wall {
            bulge: 1.0,
            segments: 8,
            ..wall(0.0, 0.0, 4.0, 0.0)
        };
        let on = arc.point_at(0.5);
        let stem = wall(on.x, on.y, on.x, on.y + 3.0);
        let line = arc.polyline();
        let mut pieces: Vec<Wall> = line
            .windows(2)
            .map(|w| wall(w[0].x, w[0].y, w[1].x, w[1].y))
            .collect();
        pieces.push(stem);
        assert_close(total_area(&[arc, stem]), total_area(&pieces));
        assert_winding(&mesh_of(&[arc, stem], 0));
        assert_winding(&mesh_of(&[arc, stem], 1));
    }

    use super::super::EdgeBevels;

    /// The four top edges bevelled alike (the Details preset).
    fn tops(bevel: Bevel) -> EdgeBevels {
        edges(&EdgeBevels::tops(), bevel)
    }

    fn edges(list: &[WallEdge], bevel: Bevel) -> EdgeBevels {
        let mut all = EdgeBevels::default();
        for edge in list {
            all.set(*edge, bevel);
        }
        all
    }

    fn on(width: f32, profile: BevelProfile) -> Bevel {
        Bevel {
            enabled: true,
            width,
            segments: 16,
            profile,
        }
    }

    /// Sum of outward area vectors: zero for a closed surface.
    fn openness(meshes: &[MeshData]) -> f32 {
        let mut sum = Vec3::ZERO;
        for mesh in meshes {
            for tri in mesh.indices.chunks(3) {
                let p: [Vec3; 3] =
                    std::array::from_fn(|k| Vec3::from(mesh.positions[tri[k] as usize]));
                sum += (p[1] - p[0]).cross(p[2] - p[0]) * 0.5;
            }
        }
        sum.length()
    }

    /// Enclosed volume (divergence theorem), for closed meshes.
    fn volume(mesh: &MeshData) -> f32 {
        mesh.indices
            .chunks(3)
            .map(|tri| {
                let p: [Vec3; 3] =
                    std::array::from_fn(|k| Vec3::from(mesh.positions[tri[k] as usize]));
                p[0].dot(p[1].cross(p[2])) / 6.0
            })
            .sum()
    }

    fn all_meshes(walls: &[Wall]) -> Vec<MeshData> {
        let scene = scene(walls);
        (0..walls.len()).map(|i| mesh(&scene, i)).collect()
    }

    fn assert_solid(walls: &[Wall]) {
        let meshes = all_meshes(walls);
        for m in &meshes {
            assert!(m.positions.iter().flatten().all(|v| v.is_finite()));
            assert_winding(m);
        }
        let open = openness(&meshes);
        assert!(open < 1e-4, "surface has a hole or a stray face: {open}");
    }

    /// Count oriented edge uses after welding mesh vertices and splitting
    /// edges at neighbouring vertices, as at the cap of a T junction.
    pub(crate) fn assert_manifold(meshes: &[MeshData]) {
        let mut vertices: Vec<Vec3> = Vec::new();
        let mut edges = Vec::new();
        for mesh in meshes {
            let ids: Vec<_> = mesh
                .positions
                .iter()
                .map(|p| {
                    let p = Vec3::from(*p);
                    if let Some(i) = vertices.iter().position(|q| q.distance(p) < 1e-5) {
                        i
                    } else {
                        vertices.push(p);
                        vertices.len() - 1
                    }
                })
                .collect();
            for triangle in mesh.indices.chunks_exact(3) {
                let [a, b, c] = [0, 1, 2].map(|i| ids[triangle[i] as usize]);
                assert!(a != b && b != c && c != a, "degenerate triangle");
                edges.extend([(a, b), (b, c), (c, a)]);
            }
        }
        let mut uses = std::collections::HashMap::<_, (u32, i32)>::new();
        for (a, b) in edges {
            let origin = vertices[a];
            let direction = vertices[b] - origin;
            let mut splits = vec![(0.0, a), (1.0, b)];
            for (i, &p) in vertices.iter().enumerate() {
                let t = (p - origin).dot(direction) / direction.length_squared();
                if i != a
                    && i != b
                    && 0.0 < t
                    && t < 1.0
                    && (origin + direction * t).distance(p) < 1e-5
                {
                    splits.push((t, i));
                }
            }
            splits.sort_by(|a, b| a.0.total_cmp(&b.0));
            for segment in splits.windows(2) {
                let (a, b) = (segment[0].1, segment[1].1);
                let entry = uses.entry((a.min(b), a.max(b))).or_default();
                entry.0 += 1;
                entry.1 += if a < b { 1 } else { -1 };
            }
        }
        for ((a, b), count) in uses {
            assert_eq!(
                count,
                (2, 0),
                "non-manifold edge {:?} to {:?}",
                vertices[a],
                vertices[b]
            );
        }
    }

    #[test]
    fn interactive_l_edit_pairs_both_profiles_and_preserves_the_partition() {
        let mut a = wall(0., 0., 4., 0.);
        let b = wall(0., 0., 0., 4.);
        let layout = Layout::new(&scene(&[a, b]));
        let lines = crate::walls::WallEdgeLines {
            paired_ends: layout.paired_ends(0),
            ..default()
        };
        assert_eq!(lines.paired_ends, [true, false]);
        for (left, profile) in [(false, BevelProfile::Round), (true, BevelProfile::Chamfer)] {
            let edge = WallEdge::Junction { end: 0, left };
            let bevel = Bevel {
                segments: 7,
                ..on(0.07, profile)
            };
            a.bevel.set(edge, bevel);
            lines.pair_bevels(&mut a, &[edge]);
            assert_eq!(
                a.bevel.get(WallEdge::Junction {
                    end: 0,
                    left: !left
                }),
                bevel
            );
            let layout = Layout::new(&scene(&[a, b]));
            let widths = layout.junction_widths(0);
            assert_eq!(widths[0], widths[1]);
            assert!(widths[0].unwrap() >= 0.07);
            assert_manifold(&all_meshes(&[a, b]));
        }
    }

    #[test]
    fn blender_junction_offset_preserves_each_chord_thickness() {
        for (profile, n) in [
            (BevelProfile::Round, 6),
            (BevelProfile::Round, 5),
            (BevelProfile::Chamfer, 1),
        ] {
            let mut a = wall(0., 0., 4., 0.);
            let b = wall(0., 0., 0., 5.);
            for left in [false, true] {
                a.bevel.set(
                    WallEdge::Junction { end: 0, left },
                    Bevel {
                        segments: n,
                        ..on(3.39, profile)
                    },
                );
            }
            let layout = Layout::new(&scene(&[a, b]));
            assert_eq!(layout.junction_widths(0)[..2], [Some(3.39); 2]);
            let meshes = all_meshes(&[a, b]);
            assert_manifold(&meshes);
            assert_solid(&[a, b]);
            for m in &meshes {
                assert_winding(m);
            }
            let outer = corner_profile(
                Vec2::splat(-0.1),
                Vec2::X,
                Vec2::Y,
                a.bevel.get(WallEdge::Junction {
                    end: 0,
                    left: false,
                }),
            );
            for w in outer.points.windows(2) {
                let dir = (w[1] - w[0]).normalize();
                let normal = -perp(dir);
                let p = w[0].midpoint(w[1]);
                for offset in [0., a.thickness] {
                    assert!(layout.junctions().patches.values().any(|patch| {
                        patch.points.windows(2).any(|ab| {
                            segment_distance(ab[0], ab[1], p + normal * offset, p + normal * offset)
                                < 1e-5
                        })
                    }));
                }
            }
        }
    }

    #[test]
    fn junction_offset_stops_at_run_end_or_obstruction() {
        let mut a = wall(0., 0., 4., 0.);
        let b = wall(0., 0., 0., 5.);
        for left in [false, true] {
            a.bevel.set(
                WallEdge::Junction { end: 0, left },
                on(100., BevelProfile::Round),
            );
        }
        let layout = Layout::new(&scene(&[a, b]));
        let width = layout.junction_widths(0)[0].unwrap();
        assert!(width > 3.9 && width < 4.1);
        assert_manifold(&all_meshes(&[a, b]));
        let blocker = wall(0.6, 0.7, 1., 0.7);
        let layout = Layout::new(&scene(&[a, b, blocker]));
        let limited = layout.junction_widths(0)[0].unwrap();
        assert!(limited > 1. && limited < width);
        assert_manifold(&all_meshes(&[a, b, blocker]));
    }

    #[test]
    fn shared_l_edges_have_one_owner_and_exact_bevel_volumes() {
        let a = wall(0.0, 0.0, 4.0, 0.0);
        let b = wall(0.0, 0.0, 0.0, 4.0);
        let inside = WallEdge::Junction { end: 0, left: true };
        let outside = WallEdge::Junction {
            end: 0,
            left: false,
        };
        let scene = [(ObjectId(2), b), (ObjectId(1), a)];
        let layout = Layout::new(&scene);
        let lines = layout.edge_lines(1);
        for (edge, p) in [
            (inside, Vec3::new(0.1, 0.0, 0.1)),
            (outside, Vec3::new(-0.1, 0.0, -0.1)),
        ] {
            let (_, line) = lines.iter().find(|(e, _)| *e == edge).unwrap();
            assert!(line[0].distance(p) < 1e-6);
            assert_eq!(line[1].y, 3.0);
        }
        assert!(
            !layout
                .edge_lines(0)
                .iter()
                .any(|(edge, _)| matches!(edge, WallEdge::Junction { .. }))
        );

        let base: f32 = all_meshes(&[a, b]).iter().map(volume).sum();
        let width = 0.08;
        for (profile, segments) in [
            (BevelProfile::Chamfer, 1),
            (BevelProfile::Round, 3),
            (BevelProfile::Round, 8),
        ] {
            let fraction = match profile {
                BevelProfile::Chamfer => 0.5,
                BevelProfile::Round => {
                    let n = segments as f32;
                    1.0 - 0.5 * n * (std::f32::consts::FRAC_PI_2 / n).sin()
                }
            };
            for (edge, sign) in [(inside, 1.0), (outside, -1.0)] {
                let bevel = Bevel {
                    segments,
                    ..on(width, profile)
                };
                let edited = Wall {
                    bevel: edges(&[edge], bevel),
                    ..a
                };
                let walls = [edited, b];
                let meshes = all_meshes(&walls);
                assert_manifold(&meshes);
                assert_solid(&walls);
                let actual: f32 = meshes.iter().map(volume).sum();
                assert_close(actual, base + sign * fraction * width * width * a.height);
                let scene = [(ObjectId(1), edited), (ObjectId(2), b)];
                let layout = Layout::new(&scene);
                let (_, line) = layout
                    .edge_lines(0)
                    .into_iter()
                    .find(|(e, _)| *e == edge)
                    .unwrap();
                assert!(
                    line[0].distance(lines.iter().find(|(e, _)| *e == edge).unwrap().1[0]) > 0.01
                );
            }
        }
    }

    #[test]
    fn junction_bevels_join_with_different_profiles_heights_and_thicknesses() {
        let mut a = wall(4.0, 0.0, 0.0, 0.0);
        let b = Wall {
            thickness: 0.35,
            height: 2.5,
            elevation: 0.15,
            ..wall(0.0, 0.0, 0.0, 4.0)
        };
        a.bevel.set(
            WallEdge::Junction { end: 1, left: true },
            on(100.0, BevelProfile::Round),
        );
        a.bevel.set(
            WallEdge::Junction {
                end: 1,
                left: false,
            },
            on(0.05, BevelProfile::Chamfer),
        );
        a.bevel.set(
            WallEdge::Bottom(Face::Left),
            on(0.025, BevelProfile::Chamfer),
        );
        assert_manifold(&all_meshes(&[a, b]));
        assert_solid(&[a, b]);
        let scene = scene(&[a, b]);
        let layout = Layout::new(&scene);
        assert_eq!(layout.junction_widths(0)[2], Some(0.45 * a.thickness));
    }

    #[test]
    fn tee_stem_can_bevel_both_shared_interior_edges() {
        let host = wall(-2.0, 0.0, 2.0, 0.0);
        let mut stem = wall(0.0, 0.0, 0.0, 3.0);
        let base = total_area(&[host, stem]) * stem.height;
        let width = 0.05;
        for left in [true, false] {
            stem.bevel.set(
                WallEdge::Junction { end: 0, left },
                on(width, BevelProfile::Chamfer),
            );
        }
        let meshes = all_meshes(&[host, stem]);
        assert_manifold(&meshes);
        assert_solid(&[host, stem]);
        assert_close(
            meshes.iter().map(volume).sum(),
            base + width * width * stem.height,
        );
    }

    #[test]
    fn nearby_tee_bevels_stop_short_of_each_other() {
        let host = wall(-2.0, 0.0, 2.0, 0.0);
        let mut a = wall(0.0, 0.0, 0.0, 3.0);
        let mut b = wall(0.24, 0.0, 0.24, 3.0);
        let left = WallEdge::Junction { end: 0, left: true };
        let right = WallEdge::Junction {
            end: 0,
            left: false,
        };
        a.bevel.set(right, on(1.0, BevelProfile::Round));
        b.bevel.set(left, on(1.0, BevelProfile::Chamfer));
        let walls = [host, a, b];
        assert_manifold(&all_meshes(&walls));
        let scene = scene(&walls);
        let layout = Layout::new(&scene);
        assert_close(layout.junction_widths(1)[1].unwrap(), 0.45 * 0.04);
        assert_close(layout.junction_widths(2)[0].unwrap(), 0.45 * 0.04);
    }

    #[test]
    fn three_wall_node_keeps_one_shared_profile_per_sector() {
        let rays = [
            Vec2::X,
            Vec2::from_angle(2.0 * std::f32::consts::PI / 3.0),
            Vec2::from_angle(4.0 * std::f32::consts::PI / 3.0),
        ];
        let mut walls = rays.map(|direction| wall(0.0, 0.0, 4.0 * direction.x, 4.0 * direction.y));
        let plain = scene(&walls);
        let layout = Layout::new(&plain);
        let selected = (0..walls.len())
            .flat_map(|i| {
                layout
                    .edge_lines(i)
                    .into_iter()
                    .filter_map(move |(edge, _)| {
                        matches!(edge, WallEdge::Junction { .. }).then_some((i, edge))
                    })
            })
            .collect::<Vec<_>>();
        assert_eq!(selected.len(), 3);
        for (i, edge) in selected {
            walls[i].bevel.set(edge, on(0.06, BevelProfile::Round));
        }
        assert_manifold(&all_meshes(&walls));
    }

    #[test]
    fn shared_edge_survives_bending_and_keeps_standalone_settings_separate() {
        let mut a = wall(0.0, 0.0, 4.0, 0.0);
        let mut b = wall(0.0, 0.0, 0.0, 4.0);
        let joint = WallEdge::Junction {
            end: 0,
            left: false,
        };
        let free = WallEdge::Vertical {
            end: 0,
            left: false,
        };
        a.bevel.set(joint, on(0.06, BevelProfile::Round));
        a.bevel.set(free, on(0.02, BevelProfile::Chamfer));
        a.bulge = 0.65;
        a.segments = 16;
        let connected = scene(&[a, b]);
        let layout = Layout::new(&connected);
        assert!(layout.edge_lines(0).iter().any(|(edge, _)| *edge == joint));
        assert_manifold(&all_meshes(&[a, b]));
        b.start += Vec2::new(-1.0, 1.0);
        let separated = scene(&[a, b]);
        let lines = Layout::new(&separated).edge_lines(0);
        assert!(lines.iter().any(|(edge, _)| *edge == free));
        assert!(!lines.iter().any(|(edge, _)| *edge == joint));
        assert_close(a.bevel.get(joint).width, 0.06);
        assert_close(a.bevel.get(free).width, 0.02);
    }

    #[test]
    fn single_edges_cut_exactly() {
        let plain = wall(0.0, 0.0, 4.0, 0.0); // 4 × 0.2 × 3
        let base = 4.0 * 0.2 * 3.0;
        let w = 0.05;
        let quarter = 1.0 - std::f32::consts::FRAC_PI_4; // round: (1 − π/4)·w²
        let cases = [
            // Long top and bottom edges: the cross-section loses the corner.
            (
                WallEdge::Top(Face::Left),
                BevelProfile::Chamfer,
                0.5 * w * w * 4.0,
            ),
            (
                WallEdge::Top(Face::Right),
                BevelProfile::Round,
                quarter * w * w * 4.0,
            ),
            (
                WallEdge::Bottom(Face::Left),
                BevelProfile::Chamfer,
                0.5 * w * w * 4.0,
            ),
            // End cap top edge: along the thickness.
            (
                WallEdge::Top(Face::Start),
                BevelProfile::Round,
                quarter * w * w * 0.2,
            ),
            // Upright corners: along the height.
            (
                WallEdge::Vertical { end: 0, left: true },
                BevelProfile::Chamfer,
                0.5 * w * w * 3.0,
            ),
            (
                WallEdge::Vertical {
                    end: 1,
                    left: false,
                },
                BevelProfile::Round,
                quarter * w * w * 3.0,
            ),
        ];
        let plain_bounds = bounds(&mesh_of(&[plain], 0));
        for (edge, profile, removed) in cases {
            let bevelled = Wall {
                bevel: edges(&[edge], on(w, profile)),
                ..plain
            };
            let mesh = mesh_of(&[bevelled], 0);
            assert_solid(&[bevelled]);
            assert_eq!(bounds(&mesh), plain_bounds, "{edge:?}: same outer size");
            let v = volume(&mesh);
            assert!(
                (v - (base - removed)).abs() < 2e-5,
                "{edge:?} {profile:?}: volume {v}, expected {}",
                base - removed
            );
        }
    }

    #[test]
    fn many_edges_together_stay_closed() {
        let all: Vec<WallEdge> = (0..12)
            .map(|i| match i {
                0..4 => WallEdge::Top(Face::ALL[i]),
                4..8 => WallEdge::Bottom(Face::ALL[i - 4]),
                _ => WallEdge::Vertical {
                    end: ((i - 8) / 2) as u8,
                    left: (i - 8) % 2 == 0,
                },
            })
            .collect();
        for profile in [BevelProfile::Chamfer, BevelProfile::Round] {
            for width in [0.03, 0.08, 5.0] {
                let w = Wall {
                    bevel: edges(&all, on(width, profile)),
                    ..wall(0.0, 0.0, 4.0, 0.0)
                };
                assert_solid(&[w]);
                let v = volume(&mesh_of(&[w], 0));
                assert!(v > 0.0 && v < 2.4, "volume {v}");
                let (lo, hi) = bounds(&mesh_of(&[w], 0));
                let (plo, phi) = bounds(&mesh_of(&[wall(0.0, 0.0, 4.0, 0.0)], 0));
                assert!(
                    lo.distance(plo) < 1e-5 && hi.distance(phi) < 1e-5,
                    "same outer size"
                );
            }
        }
        // Mixed widths and profiles on one wall.
        let mut mixed = EdgeBevels::default();
        mixed.set(WallEdge::Top(Face::Left), on(0.06, BevelProfile::Round));
        mixed.set(WallEdge::Top(Face::Start), on(0.02, BevelProfile::Chamfer));
        mixed.set(
            WallEdge::Vertical { end: 0, left: true },
            on(0.05, BevelProfile::Round),
        );
        mixed.set(
            WallEdge::Bottom(Face::Right),
            on(0.04, BevelProfile::Chamfer),
        );
        assert_solid(&[Wall {
            bevel: mixed,
            ..wall(0.0, 0.0, 4.0, 0.0)
        }]);
    }

    #[test]
    fn bevels_at_junctions_leave_no_holes() {
        let round = on(0.05, BevelProfile::Round);
        let a = wall(0.0, 0.0, 4.0, 0.0);
        let b = wall(4.0, 0.0, 4.0, 4.0);
        // L corner: only one wall bevelled on the outside, both alike, and
        // both with different widths. a's outside is its right side.
        let outer_a = |bevel| Wall {
            bevel: edges(&[WallEdge::Top(Face::Right)], bevel),
            ..a
        };
        let outer_b = |bevel| Wall {
            bevel: edges(&[WallEdge::Top(Face::Right)], bevel),
            ..b
        };
        assert_solid(&[a, b]);
        assert_solid(&[outer_a(round), b]);
        assert_solid(&[outer_a(round), outer_b(round)]);
        assert_solid(&[outer_a(round), outer_b(on(0.09, BevelProfile::Chamfer))]);
        // Inside corner and both sides.
        let both = Wall {
            bevel: edges(
                &[WallEdge::Top(Face::Left), WallEdge::Top(Face::Right)],
                round,
            ),
            ..a
        };
        assert_solid(&[both, b]);

        // T: the host bevelled on the stem's side, and the stem bevelled.
        let host = wall(-2.0, 0.0, 2.0, 0.0);
        let stem = wall(0.0, 0.0, 0.0, 3.0); // on the host's left
        let host_left = Wall {
            bevel: edges(&[WallEdge::Top(Face::Left)], round),
            ..host
        };
        let stem_both = Wall {
            bevel: edges(
                &[WallEdge::Top(Face::Left), WallEdge::Top(Face::Right)],
                round,
            ),
            ..stem
        };
        assert_solid(&[host_left, stem]);
        assert_solid(&[host, stem_both]);
        assert_solid(&[host_left, stem_both]);
        // A crossing with a bevelled whole wall.
        let cross = wall(0.0, -2.0, 0.0, 2.0);
        assert_solid(&[host_left, cross]);
    }

    #[test]
    fn curved_walls_shade_smoothly() {
        let arc = Wall {
            bulge: 1.5,
            segments: 12,
            bevel: edges(
                &[WallEdge::Top(Face::Left), WallEdge::Top(Face::Right)],
                on(0.05, BevelProfile::Round),
            ),
            ..wall(-2.0, 0.0, 2.0, 0.0)
        };
        assert_solid(&[arc]);
        let (centre, ..) = arc.arc().unwrap();
        let mesh = mesh_of(&[arc], 0);
        // Upright faces: radial normals, equal for every copy of a vertex.
        let mut seen: Vec<(Vec3, Vec3)> = Vec::new();
        for (p, n) in mesh.positions.iter().zip(&mesh.normals) {
            let (p, n) = (Vec3::from(*p), Vec3::from(*n));
            if n.y.abs() > 1e-4 || p.y > 3.0 - 0.05 + 1e-4 {
                continue;
            }
            let radial = Vec2::new(p.x, p.z) - centre;
            let along = Vec2::new(n.x, n.z).dot(radial.normalize()).abs();
            // End caps keep their own flat normal.
            let on_cap = p.x.abs() > 2.0 - 0.2 - 1e-3 && p.z.abs() < 0.15;
            if !on_cap {
                assert!(along > 0.9999, "side normals are radial ({along})");
                for (q, m) in &seen {
                    if q.distance(p) < 1e-5 {
                        assert!(m.distance(n) < 1e-4, "shared vertices share a normal");
                    }
                }
                seen.push((p, n));
            }
        }
        // The top stays flat; round bevel normals run from side to up.
        for (p, n) in mesh.positions.iter().zip(&mesh.normals) {
            if (p[1] - 3.0).abs() < 1e-5 && n[1] > 0.0 {
                let n = Vec3::from(*n);
                assert!(n.y > 0.0 && (n.length() - 1.0).abs() < 1e-3);
            }
        }
        // A chamfer stays a hard edge: its normals are neither side nor up.
        let chamfered = Wall {
            bevel: edges(
                &[WallEdge::Top(Face::Left)],
                on(0.05, BevelProfile::Chamfer),
            ),
            ..arc
        };
        let mesh = mesh_of(&[chamfered], 0);
        let tilted = mesh
            .normals
            .iter()
            .filter(|n| n[1] > 0.1 && n[1] < 0.9)
            .count();
        assert!(tilted > 0);
        // Smooth along the curve: copies of a chamfer vertex share a normal.
        let chamfer: Vec<(Vec3, Vec3)> = mesh
            .positions
            .iter()
            .zip(&mesh.normals)
            .map(|(p, n)| (Vec3::from(*p), Vec3::from(*n)))
            .filter(|(_, n)| (n.y - std::f32::consts::FRAC_1_SQRT_2).abs() < 0.01)
            .collect();
        let mut shared = 0;
        for (k, (p, n)) in chamfer.iter().enumerate() {
            for (q, m) in &chamfer[k + 1..] {
                if p.distance(*q) < 1e-5 {
                    assert!(
                        n.distance(*m) < 1e-4,
                        "chamfer normals differ at a shared vertex"
                    );
                    shared += 1;
                }
            }
        }
        assert!(shared > 0);
        assert!(mesh.normals.iter().all(|n| {
            n[1] < 0.1 || n[1] > 0.9 || (n[1] - std::f32::consts::FRAC_1_SQRT_2).abs() < 0.01
        }));
        assert_solid(&[chamfered]);
    }

    #[test]
    fn curved_wall_corners_and_ends_bevel() {
        let arc = Wall {
            bulge: 1.0,
            segments: 8,
            ..wall(0.0, 0.0, 4.0, 0.0)
        };
        let ends = [
            WallEdge::Vertical { end: 0, left: true },
            WallEdge::Vertical {
                end: 1,
                left: false,
            },
            WallEdge::Top(Face::Start),
            WallEdge::Bottom(Face::End),
        ];
        for profile in [BevelProfile::Chamfer, BevelProfile::Round] {
            assert_solid(&[Wall {
                bevel: edges(&ends, on(0.06, profile)),
                ..arc
            }]);
        }
        // Next to a straight wall at its end.
        let straight = wall(4.0, 0.0, 4.0, 3.0);
        let bevelled = Wall {
            bevel: edges(
                &[WallEdge::Top(Face::Left), WallEdge::Top(Face::Right)],
                on(0.04, BevelProfile::Round),
            ),
            ..arc
        };
        assert_solid(&[bevelled, straight]);
    }

    #[test]
    fn edges_follow_wall_edits_and_junctions() {
        let edge = WallEdge::Top(Face::Left);
        let w = Wall {
            bevel: edges(
                &[edge, WallEdge::Vertical { end: 1, left: true }],
                on(0.05, BevelProfile::Round),
            ),
            ..wall(0.0, 0.0, 4.0, 0.0)
        };
        let lines = |walls: &[Wall], i: usize| Layout::new(&scene(walls)).edge_lines(i);
        assert_eq!(
            lines(&[w], 0).len(),
            4 * 2 + 4,
            "eight long or cap edges, four corners"
        );
        let thick = Wall {
            thickness: 0.5,
            ..w
        };
        assert!(lines(&[thick], 0).iter().any(|(e, _)| *e == edge));
        assert_solid(&[thick]);
        // Joined at the end: the end cap and its corners are hidden, the
        // bevel data stays and comes back when the walls part.
        let b = wall(4.0, 0.0, 4.0, 4.0);
        let joined = lines(&[w, b], 0);
        assert!(
            !joined
                .iter()
                .any(|(e, _)| matches!(e, WallEdge::Vertical { end: 1, .. }))
        );
        assert!(!joined.iter().any(|(e, _)| *e == WallEdge::Top(Face::End)));
        assert_solid(&[w, b]);
        // A T stem's corners against the host are not offered.
        let host = wall(-2.0, 0.0, 2.0, 0.0);
        let stem = wall(0.0, 0.0, 0.0, 3.0);
        let stem_lines = lines(&[host, stem], 1);
        assert!(
            !stem_lines
                .iter()
                .any(|(e, _)| matches!(e, WallEdge::Vertical { end: 0, .. }))
        );
    }

    #[test]
    fn unbevelled_walls_are_unchanged() {
        // Closed, and the same faces as before bevels existed.
        let a = wall(0.0, 0.0, 4.0, 0.0);
        let b = wall(4.0, 0.0, 4.0, 4.0);
        assert_solid(&[a]);
        assert_solid(&[a, b]);
        assert_eq!(mesh_of(&[a], 0).indices.len() / 3, 12);
        assert!((volume(&mesh_of(&[a], 0)) - 2.4).abs() < 1e-5);
    }

    fn total_mesh_area(m: &MeshData) -> f32 {
        m.indices
            .chunks(3)
            .map(|tri| {
                let p: [Vec3; 3] =
                    std::array::from_fn(|k| Vec3::from(m.positions[tri[k] as usize]));
                (p[1] - p[0]).cross(p[2] - p[0]).length() * 0.5
            })
            .sum()
    }

    #[test]
    fn stem_beside_a_bevelled_host_corner_is_closed() {
        let host = Wall {
            bevel: edges(
                &[WallEdge::Vertical { end: 0, left: true }],
                on(0.09, BevelProfile::Chamfer),
            ),
            ..wall(-2.0, 0.0, 2.0, 0.0)
        };
        // Stem on the host's left face, its side 0.05 m from the host's start.
        let stem = wall(-1.85, 0.0, -1.85, 3.0);
        assert_solid(&[host, stem]);
    }

    #[test]
    fn bevels_elsewhere_leave_neighbours_faces_alone() {
        // A bevel far from the junction switches its faces to subtraction;
        // the untouched neighbour must emit exactly what it did before (no
        // doubled or missing shared faces).
        let far = edges(
            &[WallEdge::Bottom(Face::Start)],
            on(0.05, BevelProfile::Round),
        );
        // (wall, neighbour, neighbour area no longer emitted). At a T the
        // host's face behind the stem's end is buried and only dropped by
        // subtraction: exactly the stem's end, 0.2 × 3.
        let cases: Vec<(Wall, Wall, f32)> = vec![
            (wall(0.0, 0.0, 4.0, 0.0), wall(4.0, 0.0, 4.0, 4.0), 0.0), // L at a's end
            (wall(0.0, 0.0, 0.0, 3.0), wall(-2.0, 0.0, 2.0, 0.0), 0.6), // T: a is the stem
            (wall(0.0, -2.0, 0.0, 2.0), wall(-2.0, 0.0, 2.0, 0.0), 0.0), // crossing
            (
                Wall {
                    bulge: 1.0,
                    segments: 8,
                    ..wall(0.0, 0.0, 4.0, 0.0)
                },
                wall(4.0, 0.0, 4.0, 3.0),
                0.0,
            ),
        ];
        for (a, b, dropped) in cases {
            let bevelled = Wall { bevel: far, ..a };
            let before = total_mesh_area(&mesh(&scene(&[a, b]), 1));
            let after = total_mesh_area(&mesh(&scene(&[bevelled, b]), 1));
            assert!(
                (before - dropped - after).abs() < 1e-4,
                "neighbour changed: {before} → {after}"
            );
            // The bevelled wall itself: only its far end changes.
            assert_solid(&[bevelled, b]);
        }
        // A 3-way node.
        let (a, b, c) = (
            wall(0.0, 0.0, 4.0, 0.0),
            wall(0.0, 0.0, 0.0, 4.0),
            wall(0.0, 0.0, -3.0, -3.0),
        );
        let bevelled = Wall {
            bevel: edges(
                &[WallEdge::Bottom(Face::End)],
                on(0.05, BevelProfile::Round),
            ),
            ..a
        };
        for i in 1..3 {
            let before = total_mesh_area(&mesh(&scene(&[a, b, c]), i));
            let after = total_mesh_area(&mesh(&scene(&[bevelled, b, c]), i));
            assert!((before - after).abs() < 1e-4);
        }
        assert_solid(&[bevelled, b, c]);
        // An arc's own joints: no face lies on a plane between its pieces.
        let arc = Wall {
            bulge: 1.0,
            segments: 8,
            bevel: far,
            ..wall(0.0, 0.0, 4.0, 0.0)
        };
        let plain_arc = Wall {
            bevel: EdgeBevels::default(),
            ..arc
        };
        let joints = &plain_arc.polyline()[1..8];
        let m = mesh_of(&[arc], 0);
        let (centre, ..) = arc.arc().unwrap();
        for tri in m.indices.chunks(3) {
            let p: [Vec2; 3] = std::array::from_fn(|k| {
                let v = m.positions[tri[k] as usize];
                Vec2::new(v[0], v[2])
            });
            for j in joints {
                let radial = (*j - centre).normalize();
                let on_plane = p
                    .iter()
                    .all(|q| (*q - centre).perp_dot(radial).abs() < 1e-4);
                assert!(!on_plane, "a face on an internal joint");
            }
        }
    }
}
