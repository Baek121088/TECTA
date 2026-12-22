//! Balustrades along a path: posts, balusters or bars between a handrail
//! and a bottom rail, or a solid parapet with a coping. Shared by balconies,
//! fences and stairs. Every piece is a closed [`Solid`]; pieces touch face
//! to face and never run into each other: rails are mitred on the bisector
//! plane where their path turns and stop at the faces of the posts.

use bevy::prelude::*;

use crate::solid::{Solid, newell, volume};

/// What stands along an open edge.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RailStyle {
    None,
    /// Square balusters on a bottom rail, under a handrail.
    #[default]
    Balusters,
    /// Thin upright bars under a handrail.
    Bars,
    /// A solid low wall with a coping.
    Parapet,
}

impl RailStyle {
    pub const ALL: [Self; 4] = [Self::None, Self::Balusters, Self::Bars, Self::Parapet];

    pub fn label(self) -> &'static str {
        match self {
            Self::None => "No railing",
            Self::Balusters => "Balusters",
            Self::Bars => "Bars",
            Self::Parapet => "Parapet",
        }
    }
}

/// Height of a railing's top above what it stands on.
pub const RAIL_HEIGHT: f32 = 0.95;
/// Half width of the posts of a balustrade.
pub(crate) const POST_HALF: f32 = 0.045;

/// The plan normal to the left of `d`.
pub(crate) fn left(d: Vec2) -> Vec2 {
    Vec2::new(-d.y, d.x)
}

/// A post's square footprint in plan.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Square {
    pub centre: Vec2,
    pub axis: Vec2,
    pub half: f32,
}

impl Square {
    pub fn new(centre: Vec2, axis: Vec2, half: f32) -> Self {
        Self {
            centre,
            axis: axis.normalize_or(Vec2::X),
            half,
        }
    }
    pub fn corners(self) -> [Vec2; 4] {
        let (u, v) = (self.axis * self.half, left(self.axis) * self.half);
        let c = self.centre;
        [c - u - v, c + u - v, c + u + v, c - u + v]
    }
    /// How far a ray from `p` along `d` runs before it leaves the square;
    /// zero if it passes beside it.
    fn exit(self, p: Vec2, d: Vec2) -> f32 {
        let rel = p - self.centre;
        let mut out = f32::INFINITY;
        for k in [self.axis, left(self.axis)] {
            let (at, along) = (rel.dot(k), d.dot(k));
            if along.abs() > 1e-6 {
                out = out.min((self.half.copysign(along) - at) / along);
            } else if at.abs() > self.half - 1e-6 {
                return 0.0;
            }
        }
        out.max(0.0)
    }
}

/// An outline in plan (either winding) extruded from `y0` to `y1`.
pub(crate) fn extrude(outline: &[Vec2], y0: f32, y1: f32) -> Solid {
    let rings: Vec<Vec<Vec3>> = [y0, y1]
        .iter()
        .map(|&y| outline.iter().map(|p| Vec3::new(p.x, y, p.y)).collect())
        .collect();
    sweep(&rings, false)
}

/// A shaft of one square from `y0` to `y1` with a wider cap up to `y2`, as
/// one solid.
pub(crate) fn pier(shaft: Square, cap_half: f32, y0: f32, y1: f32, y2: f32) -> Solid {
    let cap = Square {
        half: cap_half,
        ..shaft
    };
    let at = |q: Square, y: f32| q.corners().map(|p| Vec3::new(p.x, y, p.y));
    let vertices: Vec<Vec3> = [at(shaft, y0), at(shaft, y1), at(cap, y1), at(cap, y2)].concat();
    let mut faces = vec![vec![0, 1, 2, 3], vec![15, 14, 13, 12]];
    for ring in [0u32, 4, 8] {
        for i in 0..4 {
            let j = (i + 1) % 4;
            faces.push(vec![ring + i, ring + 4 + i, ring + 4 + j, ring + j]);
        }
    }
    let mut solid = (vertices, faces);
    outward(&mut solid);
    solid
}

/// Turns a consistently wound solid's faces to look outward.
pub(crate) fn outward(solid: &mut Solid) {
    if volume(solid) < 0.0 {
        for f in &mut solid.1 {
            f.reverse();
        }
    }
}

/// The solid through equal cross-section loops: a band between each pair of
/// neighbours and, unless `closed`, a cap at both ends. A quad that is not
/// flat is split into two triangular faces.
pub(crate) fn sweep(rings: &[Vec<Vec3>], closed: bool) -> Solid {
    let m = rings[0].len() as u32;
    let vertices: Vec<Vec3> = rings.concat();
    let mut faces: Vec<Vec<u32>> = Vec::new();
    let mut add = |face: Vec<u32>| {
        let p: Vec<Vec3> = face.iter().map(|&i| vertices[i as usize]).collect();
        let n = newell(&p).normalize_or_zero();
        if p.len() == 4 && p.iter().any(|&q| (q - p[0]).dot(n).abs() > 2e-6) {
            faces.push(vec![face[0], face[1], face[2]]);
            faces.push(vec![face[0], face[2], face[3]]);
        } else {
            faces.push(face);
        }
    };
    let count = rings.len() as u32;
    for r in 0..if closed { count } else { count - 1 } {
        let (a, b) = (r * m, (r + 1) % count * m);
        for i in 0..m {
            let j = (i + 1) % m;
            add(vec![a + i, a + j, b + j, b + i]);
        }
    }
    if !closed {
        add((0..m).rev().collect());
        add(((count - 1) * m..count * m).collect());
    }
    let mut solid = (vertices, faces);
    outward(&mut solid);
    solid
}

/// The offset of each path point that moves it one metre to the left of
/// both its segments: its cross-section lies in the bisector plane.
pub(crate) fn mitres(points: &[Vec2], closed: bool) -> Vec<Vec2> {
    let n = points.len();
    (0..n)
        .map(|i| {
            let before = (closed || i > 0)
                .then(|| (points[i] - points[(i + n - 1) % n]).normalize_or_zero());
            let after = (closed || i + 1 < n)
                .then(|| (points[(i + 1) % n] - points[i]).normalize_or_zero());
            let a = left(before.or(after).unwrap_or(Vec2::X));
            let b = left(after.or(before).unwrap_or(Vec2::X));
            (a + b) / (1.0 + a.dot(b)).max(0.05)
        })
        .collect()
}

/// Cross-section loops of `profile` (across, up) at each point of `path`.
pub(crate) fn rings(path: &[Vec3], offsets: &[Vec2], profile: &[Vec2]) -> Vec<Vec<Vec3>> {
    path.iter()
        .zip(offsets)
        .map(|(&p, &m)| {
            profile
                .iter()
                .map(|q| p + Vec3::new(m.x * q.x, q.y, m.y * q.x))
                .collect()
        })
        .collect()
}

/// A wall under a wider coping, as one cross-section.
pub(crate) fn coped(half: f32, cap_half: f32, lo: f32, cap: f32, hi: f32) -> [Vec2; 8] {
    [
        Vec2::new(-half, lo),
        Vec2::new(half, lo),
        Vec2::new(half, cap),
        Vec2::new(cap_half, cap),
        Vec2::new(cap_half, hi),
        Vec2::new(-cap_half, hi),
        Vec2::new(-cap_half, cap),
        Vec2::new(-half, cap),
    ]
}

/// The end of a rail: the post it stops at and, at a bend, the direction in
/// which the other rail leaves that post.
#[derive(Clone, Copy, Debug)]
pub(crate) struct End {
    pub post: Square,
    pub other: Option<Vec2>,
}

/// The cap of a rail `half` wide leaving `vertex` along `d`, as points from
/// its right side to its left: on the post's faces, and no further into a
/// sharp bend than the bisector. `None` if nothing is left of it within
/// `reach`.
fn cap(vertex: Vec2, d: Vec2, half: f32, end: End, reach: f32) -> Option<Vec<Vec2>> {
    let n = left(d);
    let post = |o: f32| end.post.exit(vertex + n * o, d);
    let mitre = |o: f32| match end.other {
        Some(e) if d.dot(e) < 0.9999 => (o * n.dot(e) / (1.0 - d.dot(e))).max(0.0),
        _ => 0.0,
    };
    let mut stops = vec![-half, half];
    for q in end.post.corners() {
        let o = (q - vertex).dot(n);
        if o.abs() < half - 1e-4 {
            stops.push(o);
        }
    }
    stops.sort_by(f32::total_cmp);
    stops.dedup_by(|a, b| (*a - *b).abs() < 1e-4);
    let mut across = Vec::new();
    for w in stops.windows(2) {
        across.push(w[0]);
        let (a, b) = (post(w[0]) - mitre(w[0]), post(w[1]) - mitre(w[1]));
        if a * b < 0.0 {
            across.push(w[0] + (w[1] - w[0]) * a / (a - b));
        }
    }
    across.push(half);
    let mut points: Vec<Vec2> = across
        .into_iter()
        .map(|o| {
            let t = post(o).max(mitre(o));
            (t < reach).then(|| vertex + n * o + d * t)
        })
        .collect::<Option<_>>()?;
    let mut i = 1;
    while i + 1 < points.len() {
        let (a, b) = (points[i] - points[i - 1], points[i + 1] - points[i]);
        if a.perp_dot(b).abs() <= 1e-5 * a.length().max(b.length()) {
            points.remove(i);
        } else {
            i += 1;
        }
    }
    Some(points)
}

/// How far into the bay along `d` the end of a rail `half` wide reaches.
pub(crate) fn reach(vertex: Vec2, d: Vec2, half: f32, end: End) -> f32 {
    cap(vertex, d, half, end, f32::INFINITY)
        .into_iter()
        .flatten()
        .map(|p| (p - vertex).dot(d))
        .fold(0.0, f32::max)
}

/// The plan outline of a flat rail along `points` between two posts.
pub(crate) fn strip(points: &[Vec2], half: f32, start: End, end: End) -> Option<Vec<Vec2>> {
    let n = points.len();
    let first = (points[1] - points[0]).normalize_or_zero();
    let last = (points[n - 2] - points[n - 1]).normalize_or_zero();
    let reach = |i: usize| points[i].distance(points[i + 1]) * if n == 2 { 0.5 } else { 1.0 };
    let mut outline = cap(points[0], first, half, start, reach(0))?;
    // `last` points back along the path, so its left is the path's right.
    let finish = cap(points[n - 1], last, half, end, reach(n - 2))?;
    let offsets = mitres(points, false);
    outline.extend((1..n - 1).map(|i| points[i] + offsets[i] * half));
    outline.extend(finish);
    outline.extend((1..n - 1).rev().map(|i| points[i] - offsets[i] * half));
    Some(outline)
}

/// The pieces of a balustrade along `path`, the rim of a level platform it
/// stands on.
pub(crate) fn balustrade(path: &[Vec3], style: RailStyle, height: f32) -> Vec<Solid> {
    let mut out = Vec::new();
    if style == RailStyle::None || path.len() < 2 {
        return out;
    }
    let y = path[0].y;
    let mut points: Vec<Vec2> = Vec::with_capacity(path.len());
    for p in path {
        let p = Vec2::new(p.x, p.z);
        if points.last().is_none_or(|q| q.distance(p) > 0.02) {
            points.push(p);
        }
    }
    if points.len() < 2 {
        return out;
    }
    let n = points.len();
    if style == RailStyle::Parapet {
        let closed = n > 3 && points[0].distance(points[n - 1]) <= 0.02;
        points.truncate(if closed { n - 1 } else { n });
        let line: Vec<Vec3> = points.iter().map(|p| Vec3::new(p.x, y, p.y)).collect();
        let profile = coped(0.06, 0.085, 0.0, height - 0.06, height);
        let section = rings(&line, &mitres(&points, closed), &profile);
        out.push(sweep(&section, closed));
        return out;
    }
    let (rail_half, rail_depth) = match style {
        RailStyle::Bars => (0.022, 0.04),
        _ => (0.035, 0.055),
    };
    let direction = |i: usize| (points[i + 1] - points[i]).normalize_or(Vec2::X);
    // Posts at the ends and where the path turns; the runs between them.
    let turns: Vec<usize> = (0..n)
        .filter(|&i| i == 0 || i == n - 1 || direction(i - 1).dot(direction(i)) < 0.85)
        .collect();
    let square = |i: usize| {
        let along = if i == 0 {
            direction(0)
        } else if i == n - 1 {
            direction(n - 2)
        } else {
            direction(i - 1) + direction(i)
        };
        Square::new(points[i], along, POST_HALF)
    };
    for &i in &turns {
        out.push(extrude(&square(i).corners(), y, y + height + 0.03));
    }
    let foot = if style == RailStyle::Balusters {
        0.08
    } else {
        0.0
    };
    let (spacing, half) = match style {
        RailStyle::Bars => (0.11, 0.009),
        _ => (0.13, 0.022),
    };
    for w in turns.windows(2) {
        let (a, b) = (w[0], w[1]);
        let run = &points[a..=b];
        let start = End {
            post: square(a),
            other: (a > 0).then(|| -direction(a - 1)),
        };
        let end = End {
            post: square(b),
            other: (b + 1 < n).then(|| direction(b)),
        };
        if let Some(rail) = strip(run, rail_half, start, end) {
            out.push(extrude(&rail, y + height - rail_depth, y + height));
        }
        if style == RailStyle::Balusters
            && let Some(rail) = strip(run, 0.03, start, end)
        {
            out.push(extrude(&rail, y + 0.03, y + 0.08));
        }
        let near_a = reach(points[a], direction(a), rail_half, start) + half;
        let near_b = reach(points[b], -direction(b - 1), rail_half, end) + half;
        // Balusters evenly along the run, however its segments fall.
        let lengths: Vec<f32> = run.windows(2).map(|s| s[0].distance(s[1])).collect();
        let total: f32 = lengths.iter().sum();
        let count = (total / spacing).round().max(1.0) as usize;
        let (mut segment, mut passed) = (0, 0.0);
        for k in 1..count {
            let s = total * k as f32 / count as f32;
            while segment + 1 < lengths.len() && s > passed + lengths[segment] {
                passed += lengths[segment];
                segment += 1;
            }
            // Clear of the posts it stands between.
            if s < near_a || total - s < near_b {
                continue;
            }
            let along = (run[segment + 1] - run[segment]).normalize_or(Vec2::X);
            let at = run[segment] + along * (s - passed);
            out.push(extrude(
                &Square::new(at, along, half).corners(),
                y + foot,
                y + height - rail_depth,
            ));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::solid::check::{Report, of_solid};

    #[test]
    fn balustrades_are_closed_and_clear_of_themselves() {
        let at = |x: f32, z: f32| Vec3::new(x, 1.0, z);
        let paths: [(&str, Vec<Vec3>); 4] = [
            (
                "balcony",
                vec![at(0., 0.), at(0., 1.), at(2., 1.), at(2., 0.)],
            ),
            ("acute", vec![at(0., 0.), at(3., 0.), at(0.4, 1.0)]),
            ("obtuse", vec![at(0., 0.), at(2., 0.), at(3.4, 1.4)]),
            (
                "curved",
                (0..=12)
                    .map(|i| {
                        let a = i as f32 * 0.12;
                        at(2. * a.cos(), 2. * a.sin())
                    })
                    .collect(),
            ),
        ];
        let mut report = Report::default();
        for style in RailStyle::ALL {
            for (name, path) in &paths {
                let pieces = balustrade(path, style, RAIL_HEIGHT);
                assert_eq!(pieces.is_empty(), style == RailStyle::None);
                if !pieces.is_empty() {
                    let parts: Vec<_> = pieces.iter().map(of_solid).collect();
                    report.add(format!("{name} {style:?}"), &parts, true);
                }
            }
        }
        report.finish();
    }
}
