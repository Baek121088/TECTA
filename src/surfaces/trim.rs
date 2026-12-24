//! Roof trim: fascia boards along the eaves, rake boards up the gable
//! edges, caps on ridges and hips, gutters and downspouts. Only the
//! switches are stored, in the roof's [`Profile`](super::profile::Profile);
//! the pieces are generated with the roof. Each is a small closed solid
//! sunk a little into the roof, so it never shares a face with it.
//! Ridge caps deliberately lap: over each other where hips meet, and over
//! the tips of the rake boards at a gable's apex.
use super::{MeshData, plan_to_world};
use bevy::prelude::*;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Trim {
    /// Fascia boards on the eaves and rake boards on the gable edges.
    pub fascia: bool,
    /// Caps along ridges and hips.
    pub ridge: bool,
    /// Gutters along the eaves, with downspouts to the ground.
    pub gutters: bool,
}
impl Trim {
    pub fn any(self) -> bool {
        self.fascia || self.ridge || self.gutters
    }
}

const BOARD: f32 = 0.025;
const SUNK: f32 = 0.01;
/// How far ridge caps run past their ends, so they lap instead of touching.
const LAP: f32 = 0.003;
pub(super) const CAP_WIDTH: f32 = 0.12;
const CAP_HEIGHT: f32 = 0.08;
const GUTTER_WIDTH: f32 = 0.12;
const GUTTER_DEPTH: f32 = 0.11;
const SPOUT: f32 = 0.035;

/// The roof edges trim follows, found while the roof is meshed.
#[derive(Default)]
pub(super) struct Edges {
    /// Eave segments (plan) with the outline edge they lie on.
    pub eaves: Vec<(Vec2, Vec2, usize)>,
    /// Sloped outline segments with their roof-top heights at each end.
    pub rakes: Vec<(Vec2, Vec2, usize, f32, f32)>,
    /// Ridge and hip segments: plan ends, the plan direction into each of
    /// the two faces, and roof-top heights along each face at an offset.
    pub ridges: Vec<Ridge>,
    /// Single-slope roofs have an exposed high edge instead of a crease.
    pub high_edges: Vec<(Vec2, Vec2, usize, f32, f32)>,
}

pub(super) struct Ridge {
    pub a: Vec2,
    pub b: Vec2,
    /// Heights of the roof top at `a` and `b`.
    pub top: (f32, f32),
    /// For each face: the plan direction into it from the ridge, and the
    /// roof-top height of that face's plane at `a` and `b` moved that way
    /// by [`CAP_WIDTH`].
    pub sides: [(Vec2, f32, f32); 2],
}

fn face(mesh: &mut MeshData, corners: &[Vec3], centre: Vec3) {
    let mid = corners.iter().copied().sum::<Vec3>() / corners.len() as f32;
    let mut n = (corners[1] - corners[0])
        .cross(corners[corners.len() - 1] - corners[0])
        .normalize_or_zero();
    if corners.len() == 4 {
        n = (corners[2] - corners[0])
            .cross(corners[3] - corners[1])
            .normalize_or_zero();
    }
    if n.dot(mid - centre) < 0. {
        n = -n;
    }
    let uv = |p: Vec3| crate::uv::project(p, n);
    for i in 1..corners.len() - 1 {
        mesh.triangle([corners[0], corners[i], corners[i + 1]], n, uv);
    }
}

/// A closed six-sided solid: `c[0..4]` one end, `c[4..8]` the other, both
/// ends listed in the same order around.
pub(super) fn hexahedron(mesh: &mut MeshData, c: [Vec3; 8]) {
    let centre = c.iter().copied().sum::<Vec3>() / 8.;
    for f in [
        [0, 1, 2, 3],
        [7, 6, 5, 4],
        [0, 4, 5, 1],
        [1, 5, 6, 2],
        [2, 6, 7, 3],
        [3, 7, 4, 0],
    ] {
        face(mesh, &f.map(|i| c[i]), centre);
    }
}

struct CapEnd {
    section: [Vec3; 3],
    toe: Option<Vec3>,
}

/// Close exposed hip feet with a short taper down to the eave. An
/// upright triangular end here would hang in the air above the corner.
fn wedge(mesh: &mut MeshData, start: CapEnd, end: CapEnd) {
    let (a, b) = (start.section, end.section);
    let centre = (a.iter().chain(&b).copied().sum::<Vec3>()) / 6.;
    for section in [start, end] {
        if let Some(toe) = section.toe {
            let ring = section.section;
            let mid = (ring.iter().copied().sum::<Vec3>() + toe) * 0.25;
            for i in 0..3 {
                face(mesh, &[ring[i], ring[(i + 1) % 3], toe], mid);
            }
        } else {
            face(mesh, &section.section, centre);
        }
    }
    for i in 0..3 {
        let j = (i + 1) % 3;
        face(mesh, &[a[i], a[j], b[j], b[i]], centre);
    }
}

/// A length of board or gutter along the outline: plan ends, the outline edge
/// it lies on and its (bottom, top) heights at each end.
#[derive(Clone, Copy)]
struct Length {
    a: Vec2,
    b: Vec2,
    k: usize,
    ya: (f32, f32),
    yb: (f32, f32),
}

/// Joins pieces of one outline edge that run on at the same slope.
fn merge(mut lengths: Vec<Length>) -> Vec<Length> {
    let slope = |l: &Length| (l.yb.1 - l.ya.1) / l.a.distance(l.b).max(1e-6);
    let mut i = 0;
    while i < lengths.len() {
        let l = lengths[i];
        let next = (0..lengths.len()).find(|&j| {
            let m = lengths[j];
            j != i && m.k == l.k && m.a.distance(l.b) < 1e-4 && (slope(&m) - slope(&l)).abs() < 1e-3
        });
        if let Some(j) = next {
            lengths[i].b = lengths[j].b;
            lengths[i].yb = lengths[j].yb;
            lengths.swap_remove(j);
            i = 0;
        } else {
            i += 1;
        }
    }
    lengths
}

// Where two lengths meet they share one section, mitred on the bisector of
// their edges, so there are no end faces inside and nothing overlaps. An
// open end runs `end_reach` past its point.
fn boards(
    mesh: &mut MeshData,
    out: &[Vec2],
    lengths: Vec<Length>,
    across: (f32, f32),
    end_reach: f32,
) {
    let lengths = merge(lengths);
    for l in &lengths {
        let d = (l.b - l.a).normalize_or_zero();
        let section = |p: Vec2, (lo, hi): (f32, f32), neighbour: Option<&Length>, sign: f32| {
            let (axis, centre) = match neighbour {
                Some(m) => (
                    (out[m.k] + out[l.k]) / (1. + out[m.k].dot(out[l.k])).max(0.05),
                    p,
                ),
                None => (out[l.k], p + d * sign * end_reach),
            };
            let (near, far) = (centre + axis * across.0, centre + axis * across.1);
            [
                plan_to_world(near, lo),
                plan_to_world(far, lo),
                plan_to_world(far, hi),
                plan_to_world(near, hi),
            ]
        };
        let before = lengths.iter().find(|m| m.b.distance(l.a) < 1e-4);
        let after = lengths.iter().find(|m| m.a.distance(l.b) < 1e-4);
        let start = section(l.a, l.ya, before, -1.);
        let end = section(l.b, l.yb, after, 1.);
        let centre = (start.iter().chain(&end).copied().sum::<Vec3>()) / 8.;
        if before.is_none() {
            face(mesh, &start, centre);
        }
        if after.is_none() {
            face(mesh, &end, centre);
        }
        for i in 0..4 {
            let j = (i + 1) % 4;
            face(mesh, &[start[i], end[i], end[j], start[j]], centre);
        }
    }
}

/// Intersect a cap's two flanges with the actual perimeter at a hip foot.
/// Offsetting a cross-section at a corner without this cut leaves both
/// wings hanging outside (and below) the eaves. Advance along the slope
/// so each flange remains on its roof plane.
fn cap_end(r: &Ridge, first: bool, outline: &[Vec2], out: &[Vec2]) -> CapEnd {
    let (origin, far, height) = if first {
        (r.a, r.b, r.top.0)
    } else {
        (r.b, r.a, r.top.1)
    };
    let length = origin.distance(far).max(1e-6);
    let axis = (far - origin) / length;
    let mut inset = 0f32;
    let mut boundary = false;
    for (k, &p) in outline.iter().enumerate() {
        let q = outline[(k + 1) % outline.len()];
        let along = (q - p).normalize_or_zero();
        let s = (origin - p).dot(along);
        let into = -axis.dot(out[k]);
        if into < 1e-5
            || (origin - p).dot(out[k]).abs() > 1e-4
            || s < -1e-4
            || s > p.distance(q) + 1e-4
        {
            continue;
        }
        boundary = true;
        for (side, ..) in r.sides {
            inset = inset.max(CAP_WIDTH * side.dot(out[k]) / into);
        }
    }
    // A short hip cannot accommodate two full mitres. Shrink the section
    // uniformly rather than letting one flange cross the opposite end.
    let taper = inset > 1e-4;
    let run = if taper { inset + BOARD } else { 0. };
    let scale = (length * 0.45 / run.max(1e-6)).min(1.);
    let shift = match (boundary, taper) {
        (true, true) => run * scale,
        // At a gable the cap ends on the outline, inside the rake board.
        (true, false) => 0.,
        (false, _) => -LAP,
    };
    let slope = if first {
        r.top.1 - r.top.0
    } else {
        r.top.0 - r.top.1
    };
    let wing = |i: usize| {
        let (dir, ya, yb) = r.sides[i];
        let y = if first { ya } else { yb };
        plan_to_world(
            origin + axis * shift + dir * (CAP_WIDTH * scale),
            height + (y - height - SUNK) * scale + slope * shift / length,
        )
    };
    CapEnd {
        section: [
            wing(0),
            plan_to_world(
                origin + axis * shift,
                height + CAP_HEIGHT * scale + slope * shift / length,
            ),
            wing(1),
        ],
        toe: taper.then(|| plan_to_world(origin, height)),
    }
}

/// Adds the trim. `outline` is the roof's outline (after overhang) with
/// `out` its outward edge normals; `eave` the height of the eave top,
/// `base` the underside; `drop` how far the ground lies below the
/// underside, if known.
pub(super) fn dress(
    mesh: &mut MeshData,
    trim: Trim,
    outline: &[Vec2],
    out: &[Vec2],
    (base, eave): (f32, f32),
    edges: &Edges,
    drop: Option<f32>,
) {
    let n = outline.len();
    let direction = |k: usize| (outline[(k + 1) % n] - outline[k]).normalize_or_zero();
    let reach = if trim.fascia { BOARD } else { 0. };
    let eaves = |lo: f32, hi: f32| {
        edges.eaves.iter().map(move |&(a, b, k)| Length {
            a,
            b,
            k,
            ya: (lo, hi),
            yb: (lo, hi),
        })
    };
    if trim.fascia {
        // Eave boards and rake boards are one frame around the roof, as deep
        // as each other, so they mitre where they meet.
        let (lo, hi) = (base - 0.03, eave + 0.02);
        let board = |top: f32| (top + 0.02 - (hi - lo), top + 0.02);
        let rakes = edges.rakes.iter().map(|&(a, b, k, ta, tb)| Length {
            a,
            b,
            k,
            ya: board(ta),
            yb: board(tb),
        });
        boards(
            mesh,
            out,
            eaves(lo, hi).chain(rakes).collect(),
            (-SUNK, BOARD),
            BOARD,
        );
    }
    if trim.ridge {
        // How far in from the outline the rake boards' inner faces lie.
        let flush = if trim.fascia { SUNK } else { 0. };
        for r in &edges.ridges {
            wedge(
                mesh,
                cap_end(r, true, outline, out),
                cap_end(r, false, outline, out),
            );
        }
        for &(a, b, k, top, fall) in &edges.high_edges {
            let along = (b - a).normalize_or_zero();
            let ends = [(a, along), (b, -along)].map(|(p, inward)| {
                let corner = outline.iter().any(|q| q.distance(p) < 1e-4);
                p + inward * if corner { flush } else { 0. }
            });
            let section = |p: Vec2| {
                let p = p - out[k] * flush;
                let inner = p - out[k] * (CAP_WIDTH - flush);
                [
                    plan_to_world(p, top - SUNK),
                    plan_to_world(inner, top - fall - SUNK),
                    plan_to_world(inner, top - fall + 0.035),
                    plan_to_world(p, top + 0.035),
                ]
            };
            let [a0, a1, a2, a3] = section(ends[0]);
            let [b0, b1, b2, b3] = section(ends[1]);
            hexahedron(mesh, [a0, a1, a2, a3, b0, b1, b2, b3]);
        }
    }
    if trim.gutters {
        let (lo, hi) = (eave - 0.01 - GUTTER_DEPTH, eave - 0.01);
        // Fixed to the fascia, bedded in by a millimetre.
        boards(
            mesh,
            out,
            eaves(lo, hi).collect(),
            (reach - 0.001, reach + GUTTER_WIDTH),
            reach,
        );
        let mut eave_edge = vec![false; n];
        for &(_, _, k) in &edges.eaves {
            eave_edge[k] = true;
        }
        // A downspout where each run of eaves turns or ends.
        if let Some(drop) = drop.filter(|d| *d > 0.3) {
            let centre = reach + GUTTER_WIDTH * 0.5;
            for k in 0..n {
                let before = (k + n - 1) % n;
                let at = match (eave_edge[before], eave_edge[k]) {
                    (true, true) if direction(before).dot(direction(k)) > 0.999 => continue,
                    (true, true) => {
                        outline[k]
                            + (out[before] + out[k])
                                * (centre / (1. + out[before].dot(out[k])).max(0.05))
                    }
                    (true, false) => outline[k] + out[before] * centre,
                    (false, true) => outline[k] + out[k] * centre,
                    (false, false) => continue,
                };
                let square = |y: f32| {
                    [
                        plan_to_world(at + Vec2::new(-SPOUT, -SPOUT), y),
                        plan_to_world(at + Vec2::new(SPOUT, -SPOUT), y),
                        plan_to_world(at + Vec2::new(SPOUT, SPOUT), y),
                        plan_to_world(at + Vec2::new(-SPOUT, SPOUT), y),
                    ]
                };
                let [a0, a1, a2, a3] = square(base - drop);
                // A millimetre up into the gutter it drains.
                let [b0, b1, b2, b3] = square(lo + 0.001);
                hexahedron(mesh, [a0, a1, a2, a3, b0, b1, b2, b3]);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::profile::{Profile, Shape};
    use super::*;
    use crate::walls::geometry;

    /// The trim alone: everything the trimmed roof adds to the bare one.
    fn added(shape: Shape, trim: Trim, drop: Option<f32>) -> MeshData {
        let rect = [Vec2::ZERO, Vec2::X * 6., Vec2::new(6., 4.), Vec2::Y * 4.];
        let bare = Profile {
            shape,
            pitch: 35.,
            ..default()
        };
        let roof = bare.build(&rect, 3., 0.15, true).unwrap();
        let full = Profile { trim, ..bare }
            .build_with(&rect, 3., 0.15, true, drop)
            .unwrap();
        let (start, first) = (roof.positions.len(), roof.indices.len());
        assert_eq!(full.positions[..start], roof.positions[..], "{shape:?}");
        MeshData {
            positions: full.positions[start..].to_vec(),
            normals: full.normals[start..].to_vec(),
            uvs: full.uvs[start..].to_vec(),
            indices: full.indices[first..]
                .iter()
                .map(|i| i - start as u32)
                .collect(),
            ..default()
        }
    }

    const FASCIA: Trim = Trim {
        fascia: true,
        ridge: false,
        gutters: false,
    };
    const RIDGE: Trim = Trim {
        fascia: false,
        ridge: true,
        gutters: false,
    };
    const GUTTERS: Trim = Trim {
        fascia: false,
        ridge: false,
        gutters: true,
    };

    #[test]
    fn every_trim_piece_is_closed_and_leaves_the_roof_alone() {
        for shape in [
            Shape::Gable,
            Shape::Hip,
            Shape::Mansard,
            Shape::Shed,
            Shape::Flat,
        ] {
            for trim in [FASCIA, RIDGE, GUTTERS] {
                if shape == Shape::Flat && trim.ridge {
                    continue;
                }
                let mesh = added(shape, trim, Some(3.));
                assert!(!mesh.indices.is_empty(), "{shape:?} {trim:?}");
                geometry::tests::assert_manifold(&[mesh]);
            }
        }
    }

    #[test]
    fn a_gable_ridge_cap_ends_inside_the_rake_boards() {
        let caps = added(Shape::Gable, RIDGE, None);
        let boards = added(Shape::Gable, FASCIA, None);
        let both = added(
            Shape::Gable,
            Trim {
                fascia: true,
                ..RIDGE
            },
            None,
        );
        let reach = |m: &MeshData| {
            m.positions
                .iter()
                .fold(f32::NEG_INFINITY, |a, p| a.max(p[0]))
        };
        let cap = &both.positions[boards.positions.len()..];
        let cap_reach = cap.iter().fold(f32::NEG_INFINITY, |a, p| a.max(p[0]));
        assert!(!caps.indices.is_empty());
        // Well inside the boards' thickness: near their outer face a sliver
        // of board top flickers, past it the cap's wings stick out as prongs.
        assert!(
            (reach(&boards) - BOARD - SUNK + 0.002..reach(&boards) - 0.01).contains(&cap_reach),
            "cap ends at {cap_reach}, boards at {}",
            reach(&boards)
        );
    }

    #[test]
    fn hip_feet_are_clipped_to_both_eaves() {
        for shape in [Shape::Hip, Shape::Mansard] {
            let mesh = added(shape, RIDGE, None);
            for [x, y, z] in mesh.positions {
                assert!(
                    (-1e-5..=6.00001).contains(&x) && (-1e-5..=4.00001).contains(&z),
                    "{shape:?} outside at {x}, {z}"
                );
                assert!(y >= 3.15 - SUNK - 1e-5, "{shape:?} below eave at {y}");
                if x.min(6. - x).max(z.min(4. - z)) < 1e-5 {
                    assert!(
                        (y - 3.15).abs() < 1e-5,
                        "cap must finish flush at the corner"
                    );
                }
            }
        }
    }

    #[test]
    fn ridges_hips_eaves_and_downspouts_are_found() {
        let triangles = |shape, trim, drop| added(shape, trim, drop).indices.len() / 3;
        // A wedge is 8 triangles, a board or box 12.
        assert_eq!(triangles(Shape::Gable, RIDGE, None), 8);
        // Each hip has three closing triangles at the foot instead of one.
        assert_eq!(triangles(Shape::Hip, RIDGE, None), 8 + 4 * 10);
        // Two eaves and four rake segments mitred into one frame.
        assert_eq!(triangles(Shape::Gable, FASCIA, None), 6 * 8);
        // Four continuous mitred sections, without internal end faces.
        assert_eq!(triangles(Shape::Hip, FASCIA, None), 4 * 8);
        // Gutters, then a downspout at each end of each run of eaves.
        assert_eq!(triangles(Shape::Gable, GUTTERS, None), 2 * 12);
        assert_eq!(triangles(Shape::Gable, GUTTERS, Some(3.)), 6 * 12);
        assert_eq!(triangles(Shape::Hip, GUTTERS, Some(3.)), 4 * 8 + 4 * 12);
    }
}
