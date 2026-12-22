//! Floor and flat ceiling slabs with openings through them (stairwells).
//!
//! The plan is cut into vertical strips at every vertex and wherever two
//! outlines cross, so an opening may touch or cross the slab's edge or
//! another opening. In each strip the pieces between two outline edges are
//! kept where they lie in the slab and in no opening. Points where strips
//! meet are shared on both sides, and the side walls are split to match, so
//! the slab stays closed.

use std::collections::HashSet;

use bevy::prelude::*;

use crate::walls::geometry::MeshData;

const EPS: f32 = 1e-6;

/// Even-odd point in polygon.
pub(crate) fn contains(polygon: &[Vec2], p: Vec2) -> bool {
    let mut inside = false;
    for (a, b) in polygon.iter().zip(polygon.iter().cycle().skip(1)) {
        if (a.y > p.y) != (b.y > p.y) && p.x < a.x + (p.y - a.y) / (b.y - a.y) * (b.x - a.x) {
            inside = !inside;
        }
    }
    inside
}

#[derive(Clone, Copy)]
struct Edge {
    a: Vec2,
    b: Vec2,
}

impl Edge {
    /// Height (plan y) of the edge's line at `x`; exact at its ends.
    fn at(&self, x: f32) -> f32 {
        if x == self.a.x {
            self.a.y
        } else if x == self.b.x {
            self.b.y
        } else {
            self.a.y + (x - self.a.x) / (self.b.x - self.a.x) * (self.b.y - self.a.y)
        }
    }

    fn spans(&self, x: f32) -> bool {
        x > self.a.x.min(self.b.x) && x < self.a.x.max(self.b.x)
    }

    /// Where the two edges cross inside both, not at an end.
    fn crossing(&self, other: &Edge) -> Option<f32> {
        let (u, v) = (self.b - self.a, other.b - other.a);
        let denom = u.perp_dot(v);
        if denom.abs() < 1e-12 {
            return None;
        }
        let w = other.a - self.a;
        let s = w.perp_dot(v) / denom;
        let t = w.perp_dot(u) / denom;
        (s > 1e-6 && s < 1.0 - 1e-6 && t > 1e-6 && t < 1.0 - 1e-6).then(|| self.a.x + u.x * s)
    }
}

/// A slab over `outer` from `y` up to `y + h`, with `holes` cut through.
pub(crate) fn slab_with_holes(outer: &[Vec2], holes: &[Vec<Vec2>], y: f32, h: f32) -> MeshData {
    let holes: Vec<&[Vec2]> = holes
        .iter()
        .filter(|h| h.len() >= 3)
        .map(|h| h.as_slice())
        .collect();
    let inside = |p: Vec2| contains(outer, p) && !holes.iter().any(|h| contains(h, p));
    let mut edges: Vec<(Edge, usize)> = Vec::new();
    for (i, ring) in std::iter::once(outer)
        .chain(holes.iter().copied())
        .enumerate()
    {
        for k in 0..ring.len() {
            let e = Edge {
                a: ring[k],
                b: ring[(k + 1) % ring.len()],
            };
            if e.a.distance(e.b) > EPS {
                edges.push((e, i));
            }
        }
    }
    // Strip boundaries: every vertex, and every crossing of two outlines.
    let mut xs: Vec<f32> = edges.iter().map(|(e, _)| e.a.x).collect();
    for i in 0..edges.len() {
        for j in i + 1..edges.len() {
            if edges[i].1 != edges[j].1
                && let Some(x) = edges[i].0.crossing(&edges[j].0)
            {
                xs.push(x);
            }
        }
    }
    xs.sort_by(f32::total_cmp);
    xs.dedup_by(|a, b| (*a - *b).abs() < EPS);

    // The kept pieces: (strip, lower edge, upper edge).
    let mut pieces = Vec::new();
    for k in 0..xs.len().saturating_sub(1) {
        let (xa, xb) = (xs[k], xs[k + 1]);
        if xb - xa < EPS {
            continue;
        }
        let xm = 0.5 * (xa + xb);
        let mut crossings: Vec<(f32, usize)> = edges
            .iter()
            .enumerate()
            .filter(|(_, (e, _))| e.spans(xm))
            .map(|(i, (e, _))| (e.at(xm), i))
            .collect();
        crossings.sort_by(|a, b| a.0.total_cmp(&b.0));
        for w in crossings.windows(2) {
            if w[1].0 - w[0].0 > EPS && inside(Vec2::new(xm, 0.5 * (w[0].0 + w[1].0))) {
                pieces.push((k, w[0].1, w[1].1));
            }
        }
    }
    // Every corner on each strip boundary, from the pieces on both sides.
    let mut seams: Vec<Vec<f32>> = vec![Vec::new(); xs.len()];
    for &(k, lo, hi) in &pieces {
        for j in [k, k + 1] {
            seams[j].push(edges[lo].0.at(xs[j]));
            seams[j].push(edges[hi].0.at(xs[j]));
        }
    }
    for seam in &mut seams {
        seam.sort_by(f32::total_cmp);
        seam.dedup_by(|a, b| (*a - *b).abs() < EPS);
    }

    let mut data = MeshData::default();
    let to3 = |p: Vec2, height: f32| Vec3::new(p.x, height, p.y);
    let uv = |p: Vec3| p.xz();
    for &(k, lo, hi) in &pieces {
        let (xa, xb) = (xs[k], xs[k + 1]);
        let (lo, hi) = (edges[lo].0, edges[hi].0);
        let between = |seam: &Vec<f32>, from: f32, to: f32| -> Vec<f32> {
            seam.iter()
                .copied()
                .filter(|&s| s > from + EPS && s < to - EPS)
                .collect()
        };
        let mut ring = vec![Vec2::new(xa, lo.at(xa)), Vec2::new(xb, lo.at(xb))];
        ring.extend(
            between(&seams[k + 1], lo.at(xb), hi.at(xb))
                .into_iter()
                .map(|s| Vec2::new(xb, s)),
        );
        ring.push(Vec2::new(xb, hi.at(xb)));
        ring.push(Vec2::new(xa, hi.at(xa)));
        ring.extend(
            between(&seams[k], lo.at(xa), hi.at(xa))
                .into_iter()
                .rev()
                .map(|s| Vec2::new(xa, s)),
        );
        ring.dedup_by(|a, b| a.distance(*b) < EPS);
        if ring.len() > 1 && ring[0].distance(ring[ring.len() - 1]) < EPS {
            ring.pop();
        }
        if ring.len() < 3 {
            continue;
        }
        // Convex, with points along its sides: a fan from the middle.
        let c = ring.iter().copied().sum::<Vec2>() / ring.len() as f32;
        for i in 0..ring.len() {
            let (p, q) = (ring[i], ring[(i + 1) % ring.len()]);
            if (p - c).perp_dot(q - c).abs() < 1e-12 {
                continue;
            }
            for (height, n) in [(y, Vec3::NEG_Y), (y + h, Vec3::Y)] {
                data.triangle([p, q, c].map(|v| to3(v, height)), n, uv);
            }
        }
    }

    // Side walls wherever the slab ends, split where the top's pieces meet.
    let mut seen = HashSet::new();
    let key = |p: Vec2| ((p.x * 1e4).round() as i64, (p.y * 1e4).round() as i64);
    for (e, _) in &edges {
        let mut points = vec![e.a];
        if (e.a.x - e.b.x).abs() < EPS {
            if let Some(j) = xs.iter().position(|&x| (x - e.a.x).abs() < 2.0 * EPS) {
                let (lo, hi) = (e.a.y.min(e.b.y), e.a.y.max(e.b.y));
                let mut ys: Vec<f32> = seams[j]
                    .iter()
                    .copied()
                    .filter(|&s| s > lo + EPS && s < hi - EPS)
                    .collect();
                if e.b.y < e.a.y {
                    ys.reverse();
                }
                points.extend(ys.into_iter().map(|s| Vec2::new(e.a.x, s)));
            }
        } else {
            let (lo, hi) = (e.a.x.min(e.b.x), e.a.x.max(e.b.x));
            let mut cuts: Vec<f32> = xs
                .iter()
                .copied()
                .filter(|&x| x > lo + EPS && x < hi - EPS)
                .collect();
            if e.b.x < e.a.x {
                cuts.reverse();
            }
            points.extend(cuts.into_iter().map(|x| Vec2::new(x, e.at(x))));
        }
        points.push(e.b);
        for w in points.windows(2) {
            let (p, q) = (w[0], w[1]);
            let d = q - p;
            if d.length() < EPS {
                continue;
            }
            let m = (p + q) * 0.5;
            let n = d.perp().normalize() * 1e-4;
            let (left, right) = (inside(m + n), inside(m - n));
            if left == right {
                continue;
            }
            let pair = {
                let (a, b) = (key(p), key(q));
                if a < b { (a, b) } else { (b, a) }
            };
            if !seen.insert(pair) {
                continue;
            }
            let out = if left { -n } else { n };
            let normal = Vec3::new(out.x, 0.0, out.y).normalize();
            let side = |v: Vec3| crate::uv::project(v, normal);
            let quad = [to3(p, y), to3(q, y), to3(q, y + h), to3(p, y + h)];
            data.triangle([quad[0], quad[1], quad[2]], normal, side);
            data.triangle([quad[0], quad[2], quad[3]], normal, side);
        }
    }
    data
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::walls::geometry::tests::assert_manifold;

    fn rect(x0: f32, y0: f32, x1: f32, y1: f32) -> Vec<Vec2> {
        vec![
            Vec2::new(x0, y0),
            Vec2::new(x1, y0),
            Vec2::new(x1, y1),
            Vec2::new(x0, y1),
        ]
    }

    /// Area of the faces looking up.
    fn top_area(data: &MeshData) -> f32 {
        data.indices
            .chunks(3)
            .filter(|t| data.normals[t[0] as usize][1] > 0.5)
            .map(|t| {
                let p = [t[0], t[1], t[2]].map(|i| Vec3::from(data.positions[i as usize]));
                (p[1] - p[0]).cross(p[2] - p[0]).length() * 0.5
            })
            .sum()
    }

    #[test]
    fn openings_inside_touching_and_crossing_the_edge_close_the_slab() {
        let outer = rect(0., 0., 6., 4.);
        for (hole, kept) in [
            // Inside.
            (rect(2., 1., 3., 2.), 23.0),
            // Against the edge (a stair along a wall).
            (rect(0., 1., 1., 2.), 23.0),
            // Running past the edge.
            (rect(-1., 1., 1., 2.), 23.0),
        ] {
            let data = slab_with_holes(&outer, &[hole.clone()], 0.0, 0.2);
            assert!((top_area(&data) - kept).abs() < 1e-3, "{hole:?}");
            assert_manifold(&[data]);
        }
    }

    #[test]
    fn overlapping_openings_cut_their_union() {
        let outer = rect(0., 0., 6., 4.);
        // A clockwise one too: the outline's direction does not matter.
        let mut b = rect(2.5, 1.5, 3.5, 2.5);
        b.reverse();
        let data = slab_with_holes(&outer, &[rect(2., 1., 3., 2.), b], 0.0, 0.2);
        assert!((top_area(&data) - 22.25).abs() < 1e-3);
        assert_manifold(&[data]);
    }

    #[test]
    fn a_slanted_outline_with_an_opening_keeps_its_area() {
        let outer = vec![
            Vec2::new(0., 0.),
            Vec2::new(5., -1.),
            Vec2::new(7., 3.),
            Vec2::new(1., 4.),
        ];
        let area = 0.5
            * outer
                .iter()
                .zip(outer.iter().cycle().skip(1))
                .map(|(a, b)| a.perp_dot(*b))
                .sum::<f32>();
        let data = slab_with_holes(&outer, &[rect(2., 1., 3.5, 2.)], -0.2, 0.2);
        assert!((top_area(&data) - (area - 1.5)).abs() < 1e-3);
        assert_manifold(&[data]);
    }
}
