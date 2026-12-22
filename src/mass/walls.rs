//! The Mass tool on walls. A wall stays a wall, so its rooms, floors, roofs,
//! junctions and curve keep working: push/pull edits its height, thickness
//! or length (connected walls follow), and extrude grows a new mass out of
//! one of its faces.

use std::collections::HashMap;

use bevy::prelude::*;

use super::Mass;
use super::ops::MIN_SIZE;
use crate::scene::ObjectId;
use crate::walls::geometry::{self, EdgeSide};
use crate::walls::{Face, Wall};

const MIN_HEIGHT: f32 = 0.05;
const MIN_THICKNESS: f32 = 0.02;
const MIN_LENGTH: f32 = 0.05;

/// A face of a wall, as the Mass tool sees it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WallPart {
    Top,
    Bottom,
    Left,
    Right,
    Start,
    End,
}

impl WallPart {
    fn face(self) -> Option<Face> {
        match self {
            Self::Left => Some(Face::Left),
            Self::Right => Some(Face::Right),
            Self::Start => Some(Face::Start),
            Self::End => Some(Face::End),
            Self::Top | Self::Bottom => None,
        }
    }

    /// What a push/pull of this part changes, and its current value.
    pub fn measure(self, wall: &Wall) -> Option<(&'static str, f32)> {
        match self {
            Self::Top => Some(("Height", wall.height)),
            Self::Left | Self::Right => Some(("Thickness", wall.thickness)),
            Self::Start | Self::End if !wall.is_curved() => Some(("Length", wall.length())),
            _ => None,
        }
    }
}

/// Tangent of the centre line at its start and at its end.
fn end_tangents(wall: &Wall) -> [Vec2; 2] {
    let line = wall.polyline();
    let n = line.len();
    [
        (line[1] - line[0]).normalize_or(Vec2::X),
        (line[n - 1] - line[n - 2]).normalize_or(Vec2::X),
    ]
}

fn segment_distance(p: Vec2, a: Vec2, b: Vec2) -> f32 {
    let ab = b - a;
    let t = ((p - a).dot(ab) / ab.length_squared().max(1e-9)).clamp(0.0, 1.0);
    p.distance(a + ab * t)
}

/// The part of `wall` hit at `point` with surface `normal`, and that part's
/// outward direction there.
pub fn classify(wall: &Wall, point: Vec3, normal: Vec3) -> (WallPart, Vec3) {
    let normal = normal.normalize_or_zero();
    if normal.y > 0.7 {
        return (WallPart::Top, Vec3::Y);
    }
    if normal.y < -0.7 {
        return (WallPart::Bottom, Vec3::NEG_Y);
    }
    let p = point.xz();
    let line = wall.polyline();
    let (a, b) = line
        .windows(2)
        .map(|w| (w[0], w[1]))
        .min_by(|x, y| segment_distance(p, x.0, x.1).total_cmp(&segment_distance(p, y.0, y.1)))
        .unwrap_or((wall.start, wall.end));
    let tangent = (b - a).normalize_or(Vec2::X);
    let n = Vec2::new(normal.x, normal.z).normalize_or_zero();
    let flat = |v: Vec2| Vec3::new(v.x, 0.0, v.y);
    if n.dot(tangent).abs() > 0.7 {
        let [first, last] = end_tangents(wall);
        if p.distance(wall.start) < p.distance(wall.end) {
            (WallPart::Start, flat(-first))
        } else {
            (WallPart::End, flat(last))
        }
    } else if n.dot(tangent.perp()) > 0.0 {
        (WallPart::Left, flat(tangent.perp()))
    } else {
        (WallPart::Right, flat(-tangent.perp()))
    }
}

/// `wall` with `part` pushed out by `d` meters (in, when negative): a
/// taller wall, a thicker one whose other face stays put, or a longer one.
/// None where the part has no such edit (the bottom, a curved wall's end).
pub fn pushed(wall: &Wall, part: WallPart, d: f32) -> Option<Wall> {
    let mut w = *wall;
    match part {
        WallPart::Top => w.height = (wall.height + d).max(MIN_HEIGHT),
        WallPart::Bottom => return None,
        WallPart::Left | WallPart::Right => {
            let side = if part == WallPart::Left { 1.0 } else { -1.0 };
            let thickness = (wall.thickness + d).max(MIN_THICKNESS);
            // The centre line moves half the change toward the pushed face.
            let shift = (thickness - wall.thickness) * 0.5 * side;
            match wall.arc() {
                None => {
                    let left = (wall.end - wall.start).normalize_or(Vec2::X).perp();
                    w.start += left * shift;
                    w.end += left * shift;
                }
                Some((centre, radius, _)) => {
                    // Same centre and sweep, so it stays the same arc shape.
                    let r = radius + shift * wall.clamped_bulge().signum();
                    if r <= thickness * 0.5 + MIN_SIZE {
                        return None;
                    }
                    let k = r / radius;
                    w.start = centre + (wall.start - centre) * k;
                    w.end = centre + (wall.end - centre) * k;
                    w.bulge = wall.bulge * k;
                }
            }
            w.thickness = thickness;
        }
        WallPart::Start | WallPart::End => {
            if wall.is_curved() {
                return None;
            }
            let length = (wall.length() + d).max(MIN_LENGTH);
            let dir = (wall.end - wall.start).normalize_or(Vec2::X);
            if part == WallPart::End {
                w.end = wall.start + dir * length;
            } else {
                w.start = wall.end - dir * length;
            }
        }
    }
    geometry::is_valid(&w).then_some(w)
}

/// The centre line moved `by` to its left, corner by corner.
fn offset(line: &[Vec2], by: f32) -> Vec<Vec2> {
    let n = line.len();
    (0..n)
        .map(|i| {
            let prev = (i > 0).then(|| (line[i] - line[i - 1]).normalize_or_zero());
            let next = (i + 1 < n).then(|| (line[i + 1] - line[i]).normalize_or_zero());
            let along =
                (prev.unwrap_or(Vec2::ZERO) + next.unwrap_or(Vec2::ZERO)).normalize_or(Vec2::X);
            let side = next.or(prev).unwrap_or(Vec2::X).perp();
            let normal = along.perp();
            line[i] + normal * by / normal.dot(side).max(0.5)
        })
        .collect()
}

/// The outline of `part` in world space, for highlighting.
pub fn outline(wall: &Wall, part: WallPart) -> Vec<Vec3> {
    let line = wall.polyline();
    let half = wall.thickness * 0.5;
    let (low, high) = (wall.elevation, wall.elevation + wall.height);
    let at = |p: Vec2, y: f32| Vec3::new(p.x, y, p.y);
    match part {
        WallPart::Top | WallPart::Bottom => {
            let y = if part == WallPart::Top { high } else { low };
            offset(&line, half)
                .into_iter()
                .chain(offset(&line, -half).into_iter().rev())
                .map(|p| at(p, y))
                .collect()
        }
        WallPart::Left | WallPart::Right => {
            let side = offset(&line, if part == WallPart::Left { half } else { -half });
            side.iter()
                .map(|p| at(*p, low))
                .chain(side.iter().rev().map(|p| at(*p, high)))
                .collect()
        }
        WallPart::Start | WallPart::End => {
            let [first, last] = end_tangents(wall);
            let (p, t) = if part == WallPart::Start {
                (wall.start, first)
            } else {
                (wall.end, last)
            };
            let l = t.perp() * half;
            vec![
                at(p + l, low),
                at(p - l, low),
                at(p - l, high),
                at(p + l, high),
            ]
        }
    }
}

/// Where a new mass grows out of a wall face.
#[derive(Clone, Debug)]
pub enum Growth {
    /// Up from the wall's top, over its exact outline.
    Up { loops: Vec<Vec<Vec2>>, base: f32 },
    /// Out from a flat face along `normal` (plan), full height.
    Out {
        a: Vec2,
        b: Vec2,
        normal: Vec2,
        base: f32,
        height: f32,
    },
}

impl Growth {
    /// The new mass `d` meters out, with its place, and its outer face.
    pub fn mass(&self, level: u64, d: f32) -> Option<(Transform, Mass, usize)> {
        if d < MIN_SIZE {
            return None;
        }
        match self {
            Growth::Up { loops, base } => {
                let points: Vec<Vec2> = loops.iter().flatten().copied().collect();
                let centre = points.iter().sum::<Vec2>() / points.len().max(1) as f32;
                let local: Vec<Vec<Vec2>> = loops
                    .iter()
                    .map(|l| l.iter().map(|p| *p - centre).collect())
                    .collect();
                let mass = Mass::shells(level, &local, d);
                Some((Transform::from_xyz(centre.x, *base, centre.y), mass, 0))
            }
            Growth::Out {
                a,
                b,
                normal,
                base,
                height,
            } => {
                let footprint = [*a, *b, *b + *normal * d, *a + *normal * d];
                let centre = footprint.iter().sum::<Vec2>() / 4.0;
                let local: Vec<Vec2> = footprint.iter().map(|p| *p - centre).collect();
                let mass = Mass::extruded(level, &local, *height);
                let outward = Vec3::new(normal.x, 0.0, normal.y);
                let cap = (0..mass.faces.len())
                    .max_by(|x, y| {
                        mass.normal(*x)
                            .dot(outward)
                            .total_cmp(&mass.normal(*y).dot(outward))
                    })
                    .unwrap_or(0);
                Some((Transform::from_xyz(centre.x, *base, centre.y), mass, cap))
            }
        }
    }
}

/// How a new mass grows out of `part` of wall `index`, or None where it
/// cannot: the bottom, a curved side (not flat), an end joined to a wall.
pub fn growth(walls: &[(ObjectId, Wall)], index: usize, part: WallPart) -> Option<Growth> {
    let wall = walls.get(index)?.1;
    let footprints = geometry::Layout::new(walls).footprints(index);
    let pieces: Vec<Vec<Vec2>> = footprints.iter().map(|f| f.points.clone()).collect();
    match part {
        WallPart::Bottom => None,
        WallPart::Top => {
            let loops = merge(&pieces).unwrap_or(pieces);
            (!loops.is_empty()).then_some(Growth::Up {
                loops,
                base: wall.elevation + wall.height,
            })
        }
        WallPart::Left | WallPart::Right if wall.is_curved() => None,
        _ => {
            let face = part.face()?;
            let [first, last] = end_tangents(&wall);
            let normal = match part {
                WallPart::Left => (wall.end - wall.start).normalize_or(Vec2::X).perp(),
                WallPart::Right => -(wall.end - wall.start).normalize_or(Vec2::X).perp(),
                WallPart::Start => -first,
                _ => last,
            };
            // The longest footprint edge on that face, with its junction trims.
            let mut best: Option<(Vec2, Vec2)> = None;
            for piece in &footprints {
                let n = piece.points.len();
                for i in 0..n {
                    if piece.sides.get(i) != Some(&EdgeSide::Face(face)) {
                        continue;
                    }
                    let (a, b) = (piece.points[i], piece.points[(i + 1) % n]);
                    if best.is_none_or(|(x, y)| a.distance(b) > x.distance(y)) {
                        best = Some((a, b));
                    }
                }
            }
            let (a, b) = best.filter(|(a, b)| a.distance(*b) > MIN_SIZE)?;
            Some(Growth::Out {
                a,
                b,
                normal,
                base: wall.elevation,
                height: wall.height,
            })
        }
    }
}

fn signed_area(points: &[Vec2]) -> f32 {
    let n = points.len();
    (0..n)
        .map(|i| points[i].perp_dot(points[(i + 1) % n]))
        .sum::<f32>()
        * 0.5
}

/// One outline from footprint pieces that share edges, as a wall's
/// pieces do; None if they don't make simple outlines.
fn merge(pieces: &[Vec<Vec2>]) -> Option<Vec<Vec<Vec2>>> {
    type Key = (i64, i64);
    let key = |p: Vec2| -> Key { ((p.x * 1e4).round() as i64, (p.y * 1e4).round() as i64) };
    let mut edges: Vec<(Vec2, Vec2)> = Vec::new();
    for piece in pieces {
        let mut ring = piece.clone();
        if signed_area(&ring) < 0.0 {
            ring.reverse();
        }
        let n = ring.len();
        for i in 0..n {
            let (a, b) = (ring[i], ring[(i + 1) % n]);
            if key(a) != key(b) {
                edges.push((a, b));
            }
        }
    }
    let present: std::collections::HashSet<(Key, Key)> =
        edges.iter().map(|(a, b)| (key(*a), key(*b))).collect();
    // Shared edges run both ways: drop them.
    let outer: Vec<(Vec2, Vec2)> = edges
        .into_iter()
        .filter(|(a, b)| !present.contains(&(key(*b), key(*a))))
        .collect();
    let mut next: HashMap<Key, usize> = HashMap::new();
    for (i, (a, _)) in outer.iter().enumerate() {
        if next.insert(key(*a), i).is_some() {
            return None;
        }
    }
    let mut used = vec![false; outer.len()];
    let mut loops = Vec::new();
    for first in 0..outer.len() {
        if used[first] {
            continue;
        }
        let mut ring = Vec::new();
        let mut at = first;
        loop {
            if used[at] {
                return None;
            }
            used[at] = true;
            ring.push(outer[at].0);
            let &following = next.get(&key(outer[at].1))?;
            if following == first {
                break;
            }
            at = following;
        }
        let ring = simplify(ring);
        if ring.len() < 3 || signed_area(&ring) <= 0.0 {
            return None;
        }
        loops.push(ring);
    }
    Some(loops)
}

/// Drops corners that lie on a straight line.
fn simplify(ring: Vec<Vec2>) -> Vec<Vec2> {
    let n = ring.len();
    (0..n)
        .filter(|&i| {
            let (prev, here, next) = (ring[(i + n - 1) % n], ring[i], ring[(i + 1) % n]);
            (here - prev).perp_dot(next - here).abs()
                > 1e-6 * (here - prev).length().max(1e-6) * (next - here).length().max(1e-6)
        })
        .map(|i| ring[i])
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn straight() -> Wall {
        Wall {
            start: Vec2::ZERO,
            end: Vec2::new(4.0, 0.0),
            ..Wall::default()
        }
    }

    #[test]
    fn top_raises_and_clamps() {
        let wall = straight();
        assert_eq!(pushed(&wall, WallPart::Top, 1.0).unwrap().height, 4.0);
        assert_eq!(
            pushed(&wall, WallPart::Top, -10.0).unwrap().height,
            MIN_HEIGHT
        );
        assert!(pushed(&wall, WallPart::Bottom, 1.0).is_none());
    }

    #[test]
    fn thickening_keeps_the_other_face() {
        let wall = straight();
        let right = crate::walls::detail::face_probe(&wall, -1.0, 0.0);
        let thick = pushed(&wall, WallPart::Left, 0.3).unwrap();
        assert!((thick.thickness - 0.5).abs() < 1e-5);
        let moved = crate::walls::detail::face_probe(&thick, -1.0, 0.0);
        assert!(right.distance(moved) < 1e-4);
    }

    #[test]
    fn thickening_an_arc_keeps_its_centre() {
        let wall = Wall {
            bulge: 1.0,
            ..straight()
        };
        let (centre, radius, sweep) = wall.arc().unwrap();
        let thick = pushed(&wall, WallPart::Right, 0.2).unwrap();
        let (c2, r2, s2) = thick.arc().unwrap();
        assert!(centre.distance(c2) < 1e-3);
        assert!((sweep - s2).abs() < 1e-3);
        assert!((r2 - radius).abs() > 0.05);
    }

    #[test]
    fn end_moves_along_the_wall() {
        let wall = straight();
        let long = pushed(&wall, WallPart::End, 1.0).unwrap();
        assert_eq!(long.start, wall.start);
        assert!((long.end - Vec2::new(5.0, 0.0)).length() < 1e-5);
    }

    #[test]
    fn pieces_merge_into_one_outline() {
        let a = vec![
            Vec2::new(0.0, 0.0),
            Vec2::new(1.0, 0.0),
            Vec2::new(1.0, 1.0),
            Vec2::new(0.0, 1.0),
        ];
        let b: Vec<Vec2> = a.iter().map(|p| *p + Vec2::X).rev().collect();
        let loops = merge(&[a, b]).unwrap();
        assert_eq!(loops.len(), 1);
        assert_eq!(loops[0].len(), 4);
        assert!((signed_area(&loops[0]) - 2.0).abs() < 1e-4);
    }

    #[test]
    fn a_wall_grows_up_and_out() {
        let walls = [(ObjectId(1), straight())];
        let Some(Growth::Up { loops, base }) = growth(&walls, 0, WallPart::Top) else {
            panic!("top grows up");
        };
        assert_eq!(base, 3.0);
        assert!(!loops.is_empty());
        // The wall runs along +x, so its left face looks along +z.
        let half = walls[0].1.thickness * 0.5;
        let out = growth(&walls, 0, WallPart::Left).unwrap();
        let (place, mass, cap) = out.mass(0, 0.5).unwrap();
        assert!(mass.normal(cap).z > 0.99);
        assert!(place.translation.z > half);
        let out = growth(&walls, 0, WallPart::Right).unwrap();
        let (place, mass, cap) = out.mass(0, 0.5).unwrap();
        assert!(mass.normal(cap).z < -0.99);
        assert!(place.translation.z < -half);
        assert!(growth(&walls, 0, WallPart::Bottom).is_none());
    }
}
