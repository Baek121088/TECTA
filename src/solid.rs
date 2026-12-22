//! Closed solids as vertex and face lists: what the stair, railing and fence
//! generators build, so each part can be checked and meshed the same way.
//! Every face is planar and counter-clockwise seen from outside.

use bevy::prelude::*;

use crate::walls::geometry::{MeshData, triangulate};

/// (vertices, faces).
pub(crate) type Solid = (Vec<Vec3>, Vec<Vec<u32>>);

/// Newell's normal of a face loop, twice its area long.
pub(crate) fn newell(points: &[Vec3]) -> Vec3 {
    let mut n = Vec3::ZERO;
    // From a corner of its own: far from the origin a small face would lose
    // its normal to rounding.
    let origin = points.first().copied().unwrap_or_default();
    for (i, &a) in points.iter().enumerate() {
        let (a, b) = (a - origin, points[(i + 1) % points.len()] - origin);
        n += Vec3::new(
            (a.y - b.y) * (a.z + b.z),
            (a.z - b.z) * (a.x + b.x),
            (a.x - b.x) * (a.y + b.y),
        );
    }
    n
}

/// Six times the signed volume; positive when the faces look outward.
pub(crate) fn volume(solid: &Solid) -> f32 {
    let (vertices, faces) = solid;
    let origin = vertices.first().copied().unwrap_or_default();
    faces
        .iter()
        .map(|f| {
            let p: Vec<Vec3> = f.iter().map(|&i| vertices[i as usize] - origin).collect();
            p.iter().sum::<Vec3>().dot(newell(&p)) / p.len().max(1) as f32
        })
        .sum()
}

/// The triangles of a face, ear-clipped in its own plane.
pub(crate) fn triangles(points: &[Vec3]) -> (Vec3, Vec<[usize; 3]>) {
    let n = newell(points).normalize_or_zero();
    if n == Vec3::ZERO {
        return (n, Vec::new());
    }
    let u = n.any_orthonormal_vector();
    let v = n.cross(u);
    let origin = points[0];
    let flat: Vec<Vec2> = points
        .iter()
        .map(|&p| Vec2::new((p - origin).dot(u), (p - origin).dot(v)))
        .collect();
    (n, triangulate(&flat))
}

/// Appends a solid to a flat-shaded mesh with metric UVs.
pub(crate) fn push(mesh: &mut MeshData, solid: &Solid) {
    let (vertices, faces) = solid;
    for face in faces {
        let p: Vec<Vec3> = face.iter().map(|&i| vertices[i as usize]).collect();
        let (n, tris) = triangles(&p);
        for t in tris {
            mesh.triangle(t.map(|i| p[i]), n, |v| crate::uv::project(v, n));
        }
    }
}

#[cfg(test)]
pub(crate) mod check {
    //! Strict checks on triangle soups: unlike `assert_manifold`, T-junctions
    //! are not forgiven.
    use super::*;
    use std::collections::HashMap;

    pub type Tri = [Vec3; 3];

    pub fn of_solid(solid: &Solid) -> Vec<Tri> {
        let mut out = Vec::new();
        for face in &solid.1 {
            let p: Vec<Vec3> = face.iter().map(|&i| solid.0[i as usize]).collect();
            out.extend(triangles(&p).1.into_iter().map(|t| t.map(|i| p[i])));
        }
        out
    }

    pub fn of_mesh(mesh: &MeshData) -> Vec<Tri> {
        mesh.indices
            .as_chunks::<3>()
            .0
            .iter()
            .map(|t| [t[0], t[1], t[2]].map(|i| Vec3::from_array(mesh.positions[i as usize])))
            .collect()
    }

    fn weld(tris: &[Tri]) -> Vec<[usize; 3]> {
        const CELL: f32 = 1e-3;
        let mut near: HashMap<IVec3, Vec<(usize, Vec3)>> = HashMap::new();
        let mut count = 0;
        let mut weld = |p: Vec3| {
            // The cells within reach: one, unless `p` is at a cell's edge.
            let lo = ((p - 2e-5) / CELL).floor().as_ivec3();
            let hi = ((p + 2e-5) / CELL).floor().as_ivec3();
            for x in lo.x..=hi.x {
                for y in lo.y..=hi.y {
                    for z in lo.z..=hi.z {
                        let found = near
                            .get(&IVec3::new(x, y, z))
                            .and_then(|points| points.iter().find(|(_, q)| q.distance(p) < 2e-5));
                        if let Some((i, _)) = found {
                            return *i;
                        }
                    }
                }
            }
            let cell = (p / CELL).floor().as_ivec3();
            near.entry(cell).or_default().push((count, p));
            count += 1;
            count - 1
        };
        tris.iter().map(|t| t.map(&mut weld)).collect()
    }

    /// Splits a soup into edge-connected parts.
    pub fn parts(tris: &[Tri]) -> Vec<Vec<Tri>> {
        let ids = weld(tris);
        let mut root: Vec<usize> = (0..tris.len() * 3).collect();
        fn find(root: &mut [usize], mut i: usize) -> usize {
            while root[i] != i {
                root[i] = root[root[i]];
                i = root[i];
            }
            i
        }
        for t in &ids {
            for k in 1..3 {
                let (a, b) = (find(&mut root, t[0]), find(&mut root, t[k]));
                root[a] = b;
            }
        }
        let mut groups: HashMap<usize, Vec<Tri>> = HashMap::new();
        for (t, id) in tris.iter().zip(&ids) {
            groups.entry(find(&mut root, id[0])).or_default().push(*t);
        }
        groups.into_values().collect()
    }

    /// Open, shared-by-three, mis-wound and degenerate faults of one solid.
    pub fn closed_faults(tris: &[Tri]) -> Vec<String> {
        let mut out = Vec::new();
        if tris.is_empty() {
            return vec!["empty".into()];
        }
        let ids = weld(tris);
        let mut seen = std::collections::HashSet::new();
        let mut edges: HashMap<(usize, usize), (u32, i32)> = HashMap::new();
        let mut volume = 0.0f64;
        let origin = tris[0][0];
        for (t, p) in ids.iter().zip(tris) {
            if (p[1] - p[0]).cross(p[2] - p[0]).length() < 1e-7 {
                out.push(format!("degenerate triangle {p:?}"));
            }
            let mut key = *t;
            key.sort_unstable();
            if !seen.insert(key) {
                out.push(format!("duplicate triangle {p:?}"));
            }
            for k in 0..3 {
                let (a, b) = (t[k], t[(k + 1) % 3]);
                let e = edges.entry((a.min(b), a.max(b))).or_default();
                e.0 += 1;
                e.1 += if a < b { 1 } else { -1 };
            }
            let q = p.map(|v| v - origin);
            volume += f64::from(q[0].dot(q[1].cross(q[2]))) / 6.0;
        }
        let bad = edges.values().filter(|e| **e != (2, 0)).count();
        if bad > 0 {
            out.push(format!("{bad} edges not shared by two opposite triangles"));
        }
        if volume <= 0.0 {
            out.push(format!("signed volume {volume}"));
        }
        out
    }

    fn inside(p: Vec3, tris: &[Tri]) -> bool {
        // Solid angle subtended: ±4π inside a closed surface, 0 outside.
        let mut total = 0.0f64;
        for t in tris {
            let [a, b, c] = t.map(|v| (v - p).as_dvec3());
            let (la, lb, lc) = (a.length(), b.length(), c.length());
            let num = a.dot(b.cross(c));
            let den = la * lb * lc + a.dot(b) * lc + b.dot(c) * la + c.dot(a) * lb;
            total += 2.0 * num.atan2(den);
        }
        total.abs() > 2.0 * std::f64::consts::PI
    }

    /// Points spread over a triangle, clear of its edges.
    fn samples(t: &Tri) -> impl Iterator<Item = Vec3> + '_ {
        const W: [[f32; 3]; 7] = [
            [0.333, 0.333, 0.334],
            [0.8, 0.1, 0.1],
            [0.1, 0.8, 0.1],
            [0.1, 0.1, 0.8],
            [0.46, 0.46, 0.08],
            [0.08, 0.46, 0.46],
            [0.46, 0.08, 0.46],
        ];
        W.iter().map(|w| t[0] * w[0] + t[1] * w[1] + t[2] * w[2])
    }

    fn bounds(t: &[Tri]) -> (Vec3, Vec3) {
        t.iter()
            .flatten()
            .fold((Vec3::MAX, Vec3::MIN), |(lo, hi), &p| {
                (lo.min(p), hi.max(p))
            })
    }

    /// Where two solids overlap in volume by more than 2 mm, or have faces
    /// looking the same way in one plane (z-fighting).
    pub fn overlap_faults(solids: &[Vec<Tri>]) -> Vec<String> {
        const DEPTH: f32 = 0.002;
        let boxes: Vec<_> = solids.iter().map(|s| bounds(s)).collect();
        let mut out = Vec::new();
        for i in 0..solids.len() {
            for j in 0..solids.len() {
                let (a, b) = (boxes[i], boxes[j]);
                if i == j || a.0.cmpgt(b.1).any() || b.0.cmpgt(a.1).any() {
                    continue;
                }
                let mut found = None;
                'search: for t in &solids[i] {
                    let n = (t[1] - t[0]).cross(t[2] - t[0]).normalize_or_zero();
                    for p in samples(t) {
                        let q = p - n * DEPTH;
                        if q.cmpge(b.0).all() && q.cmple(b.1).all() && inside(q, &solids[j]) {
                            // Deep enough on every side, not just skimming.
                            found = Some(format!("solid {i} inside solid {j} at {q}"));
                            break 'search;
                        }
                        if i < j && coplanar_over(p, n, &solids[j]) {
                            found = Some(format!("solids {i} and {j} z-fight at {p}"));
                            break 'search;
                        }
                    }
                }
                out.extend(found);
            }
        }
        out
    }

    fn coplanar_over(p: Vec3, n: Vec3, tris: &[Tri]) -> bool {
        tris.iter().any(|t| {
            let m = (t[1] - t[0]).cross(t[2] - t[0]).normalize_or_zero();
            if m.dot(n) < 0.9999 || (p - t[0]).dot(m).abs() > 1e-4 {
                return false;
            }
            (0..3).all(|k| {
                let e = t[(k + 1) % 3] - t[k];
                m.cross(e).normalize_or_zero().dot(p - t[k]) > 5e-4
            })
        })
    }

    /// The same, collecting over many cases before failing.
    #[derive(Default)]
    pub struct Report(Vec<String>, usize);
    impl Report {
        pub fn add(&mut self, label: String, solids: &[Vec<Tri>], overlaps: bool) {
            self.1 += 1;
            let mut faults = Vec::new();
            for s in solids {
                faults.extend(closed_faults(s));
            }
            if overlaps {
                faults.extend(overlap_faults(solids));
            }
            if let Some(first) = faults.first() {
                let first: String = first.chars().take(150).collect();
                self.0
                    .push(format!("{label}: {} faults, e.g. {first}", faults.len()));
            }
        }
        #[track_caller]
        pub fn finish(self) {
            assert!(
                self.0.is_empty(),
                "{} of {} cases broken:\n{}",
                self.0.len(),
                self.1,
                self.0.join("\n")
            );
        }
    }
}
