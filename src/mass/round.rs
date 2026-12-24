//! Rounding the hard edges of a mass. Each face draws back from them, strips
//! take the place of the edges and small patches that of the corners. The
//! same skin serves the look of a mass (its own faces stay as sharp as they
//! were, to be edited) and the edges someone rounds for good.

use std::collections::HashMap;

use bevy::prelude::*;

use super::Mass;
use super::shape::Edge;

/// Faces that turn less than this (about 32 degrees) are one curve.
pub(crate) const ALONG: f32 = 0.85;

/// How a mass is finished where it is drawn, without changing its faces.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Finish {
    /// Radius (m) its hard edges are rounded by; 0 leaves them sharp.
    pub round: f32,
    /// Whether faces that turn a little shade as one curve.
    pub smooth: bool,
}

/// One face of a rounded mass.
pub(crate) struct Patch {
    /// Points, with the direction each is shaded in.
    pub ring: Vec<(u32, Vec3)>,
    /// The face it belongs to: itself, or the one next to it.
    pub from: usize,
}

pub(crate) struct Skin {
    pub points: Vec<Vec3>,
    /// The faces of the mass come first, in their order.
    pub patches: Vec<Patch>,
    /// The radius that fitted; elsewhere it may be smaller.
    pub radius: f32,
}

impl Skin {
    fn point(&mut self, near: &mut Vec<u32>, p: Vec3) -> u32 {
        if let Some(&i) = near
            .iter()
            .find(|&&i| self.points[i as usize].distance_squared(p) < 1e-12)
        {
            return i;
        }
        let i = self.points.len() as u32;
        self.points.push(p);
        near.push(i);
        i
    }

    fn push(&mut self, ring: Vec<(u32, Vec3)>, from: usize) {
        let mut ring = ring;
        ring.dedup_by_key(|(i, _)| *i);
        while ring.len() > 1 && ring[0].0 == ring[ring.len() - 1].0 {
            ring.pop();
        }
        if ring.len() >= 3 {
            self.patches.push(Patch { ring, from });
        }
    }
}

/// One corner of a face, drawn back.
struct Corner {
    /// Per metre of radius.
    offset: Vec3,
    normal: Vec3,
    /// Whether the edge to the next corner, and that to the one before, are
    /// rounded.
    hard: [bool; 2],
    at: u32,
}

impl Mass {
    /// Whether an edge is a corner between two faces rather than part of a
    /// curve or a flat.
    fn is_hard(&self, normals: &[Vec3], owner: &HashMap<(u32, u32), usize>, e: Edge) -> bool {
        match (owner.get(&e), owner.get(&(e.1, e.0))) {
            (Some(&f), Some(&g)) => f != g && normals[f].dot(normals[g]) < ALONG,
            _ => false,
        }
    }

    /// The mass with its hard edges rounded by `radius`, in `segments`
    /// strips each. With `only`, just those edges, and all by the same
    /// amount.
    pub(crate) fn skin(
        &self,
        radius: f32,
        segments: usize,
        smooth: bool,
        only: Option<&dyn Fn(u32, u32) -> bool>,
    ) -> Skin {
        let owner = self.edges();
        let normals: Vec<Vec3> = (0..self.faces.len()).map(|f| self.normal(f)).collect();
        let shade = smooth.then(|| self.smooth());
        let hard = |a: u32, b: u32| match only {
            Some(only) => {
                only(a, b)
                    && matches!((owner.get(&(a, b)), owner.get(&(b, a))),
                        (Some(&f), Some(&g)) if f != g && normals[f].dot(normals[g]) < 0.999)
            }
            None => self.is_hard(&normals, &owner, (a, b)),
        };

        // How far each corner of each face draws back, and how much of it
        // fits: never past the middle of an edge or of the face.
        let mut fits = vec![radius; self.vertices.len()];
        let mut corners: Vec<Vec<Corner>> = Vec::with_capacity(self.faces.len());
        for (f, ring) in self.faces.iter().enumerate() {
            let n = normals[f];
            let k = ring.len();
            let at: Vec<Vec3> = ring.iter().map(|&v| self.vertices[v as usize]).collect();
            let mut out = Vec::with_capacity(k);
            for i in 0..k {
                let (prev, next) = ((i + k - 1) % k, (i + 1) % k);
                let (to, back) = (at[next] - at[i], at[prev] - at[i]);
                let (d1, d2) = (to.normalize_or_zero(), back.normalize_or_zero());
                let edges = [hard(ring[i], ring[next]), hard(ring[prev], ring[i])];
                let [r1, r2] = edges.map(|h| if h { 1.0 } else { 0.0 });
                let sin = d1.cross(d2).dot(n);
                let limit = &mut fits[ring[i] as usize];
                let offset = if !edges[0] && !edges[1] {
                    Vec3::ZERO
                } else if sin.abs() < 0.03 {
                    n.cross(d1).normalize_or_zero() * (r1 + r2) * 0.5
                } else {
                    // A slide along an edge that would pass its middle.
                    *limit = limit
                        .min(0.45 * to.length() * sin.abs() / r2.max(1e-6))
                        .min(0.45 * back.length() * sin.abs() / r1.max(1e-6));
                    (d1 * r2 + d2 * r1) / sin
                };
                let length = offset.length();
                if length > 1e-6 {
                    let d = offset / length;
                    let across = n.cross(d);
                    for j in 0..k {
                        let l = (j + 1) % k;
                        if j == i || l == i {
                            continue;
                        }
                        // Where the way inward meets another edge.
                        let (p, q) = (at[j] - at[i], at[l] - at[i]);
                        let (a, b) = (p.dot(across), q.dot(across));
                        if (a > 0.0) == (b > 0.0) || (a - b).abs() < 1e-9 {
                            continue;
                        }
                        let t = p.lerp(q, a / (a - b)).dot(d);
                        if t > 1e-6 {
                            *limit = limit.min(0.45 * t / length);
                        }
                    }
                }
                out.push(Corner {
                    offset,
                    normal: shade.as_ref().map_or(n, |s| s[f][i]),
                    hard: edges,
                    at: 0,
                });
            }
            corners.push(out);
        }
        let mut least = radius;
        for (ring, corners) in self.faces.iter().zip(&corners) {
            for (&v, c) in ring.iter().zip(corners) {
                if c.hard[0] || c.hard[1] {
                    least = least.min(fits[v as usize]);
                }
            }
        }
        if only.is_some() {
            fits.fill(least);
        }

        let mut skin = Skin {
            points: Vec::new(),
            patches: Vec::new(),
            radius: least,
        };
        // Points already made round each point of the mass.
        let mut near = vec![Vec::new(); self.vertices.len()];
        for (ring, corners) in self.faces.iter().zip(&mut corners) {
            for (&v, c) in ring.iter().zip(corners) {
                let p = self.vertices[v as usize] + c.offset * fits[v as usize];
                c.at = skin.point(&mut near[v as usize], p);
            }
        }
        // The place of each point in the rings of its faces.
        let mut place: HashMap<(usize, u32), usize> = HashMap::new();
        for (f, ring) in self.faces.iter().enumerate() {
            place.extend(ring.iter().enumerate().map(|(i, &v)| ((f, v), i)));
        }
        let mut rays = vec![0; self.vertices.len()];
        for (&(a, b), _) in owner.iter().filter(|((a, b), _)| a < b) {
            if hard(a, b) {
                rays[a as usize] += 1;
                rays[b as usize] += 1;
            }
        }
        let mut valence = vec![0; self.vertices.len()];
        for &v in self.faces.iter().flatten() {
            valence[v as usize] += 1;
        }

        // The curve at `v` from face `f` across the edge to `w` to face `g`.
        let segments = segments.max(1);
        let mut arc = |skin: &mut Skin, v: u32, w: u32, f: usize, g: usize| {
            let (cf, cg) = (&corners[f][place[&(f, v)]], &corners[g][place[&(g, v)]]);
            let mut line = vec![(cf.at, cf.normal)];
            if hard(v, w) && cf.at != cg.at && segments > 1 {
                let (a, b) = (skin.points[cf.at as usize], skin.points[cg.at as usize]);
                let o = self.vertices[v as usize];
                // Where a single rounded edge ends, it ends in the face
                // there; elsewhere it turns about the edge itself.
                let peak = if rays[v as usize] == 1 {
                    o
                } else {
                    let d = (self.vertices[w as usize] - o).normalize_or_zero();
                    o + d * ((a + b) * 0.5 - o).dot(d)
                };
                for s in 1..segments {
                    let t = s as f32 / segments as f32;
                    let p = a * (1.0 - t) * (1.0 - t) + peak * 2.0 * t * (1.0 - t) + b * t * t;
                    let normal = cf.normal.lerp(cg.normal, t).normalize_or(cf.normal);
                    line.push((skin.point(&mut near[v as usize], p), normal));
                }
            }
            line.push((cg.at, cg.normal));
            line
        };

        // Corner patches first: some lie flat in a face and join it.
        let mut fans: Vec<(Vec<(u32, Vec3)>, u32, usize)> = Vec::new();
        let mut joined: HashMap<(usize, u32), Vec<(u32, Vec3)>> = HashMap::new();
        let mut seen: HashMap<(usize, u32), ()> = HashMap::new();
        for (f, ring) in self.faces.iter().enumerate() {
            for &v in ring {
                if rays[v as usize] == 0 || seen.contains_key(&(f, v)) {
                    continue;
                }
                // Back to where the fan of faces begins, if it is open.
                let before = |f: usize, v: u32| {
                    let ring = &self.faces[f];
                    ring[(place[&(f, v)] + ring.len() - 1) % ring.len()]
                };
                let after = |f: usize, v: u32| {
                    let ring = &self.faces[f];
                    ring[(place[&(f, v)] + 1) % ring.len()]
                };
                let mut start = f;
                while let Some(&g) = owner.get(&(after(start, v), v)) {
                    start = g;
                    if g == f {
                        break;
                    }
                }
                let mut patch: Vec<(u32, Vec3)> = Vec::new();
                let mut fan = Vec::new();
                let mut at = start;
                loop {
                    if seen.insert((at, v), ()).is_some() {
                        break;
                    }
                    fan.push(at);
                    let w = before(at, v);
                    let Some(&g) = owner.get(&(v, w)) else {
                        let c = &corners[at][place[&(at, v)]];
                        patch.push((c.at, c.normal));
                        break;
                    };
                    let line = arc(&mut skin, v, w, at, g);
                    patch.extend(&line[..line.len() - 1]);
                    at = g;
                    if at == start {
                        break;
                    }
                }
                let flat: Vec<usize> = fan
                    .iter()
                    .copied()
                    .filter(|&g| {
                        let c = &corners[g][place[&(g, v)]];
                        !c.hard[0] && !c.hard[1]
                    })
                    .collect();
                if let ([g], 3, 1) = (&flat[..], valence[v as usize], rays[v as usize]) {
                    // The end of one rounded edge, cut out of the face there.
                    let c = &corners[*g][place[&(*g, v)]];
                    let i = patch.iter().position(|(p, _)| *p == c.at).unwrap_or(0);
                    patch.rotate_left(i);
                    let line = patch.iter().skip(1).map(|(p, _)| (*p, c.normal)).collect();
                    joined.insert((*g, v), line);
                } else {
                    let from = fan.iter().copied().min().unwrap_or(f);
                    fans.push((patch, v, from));
                }
            }
        }

        // The faces, with the ends of what draws back along their edges.
        for (f, ring) in self.faces.iter().enumerate() {
            let k = ring.len();
            let mut out = Vec::with_capacity(k);
            for (i, &v) in ring.iter().enumerate() {
                let c = &corners[f][i];
                if let Some(line) = joined.get(&(f, v)) {
                    out.extend(line.iter().copied());
                    continue;
                }
                // Along a flat edge the other side may have drawn back
                // further: both then have the same points on it.
                let beside = |w: u32, forward: bool| {
                    let edge = if forward { (w, v) } else { (v, w) };
                    let g = *owner.get(&edge)?;
                    let i = *place.get(&(g, v))?;
                    if hard(v, w) || joined.contains_key(&(g, v)) {
                        return None;
                    }
                    let other = &corners[g][i];
                    let o = self.vertices[v as usize];
                    let [mine, its] =
                        [c.at, other.at].map(|p| skin.points[p as usize].distance_squared(o));
                    (its > mine + 1e-12).then_some((other.at, c.normal))
                };
                out.extend(beside(ring[(i + k - 1) % k], false));
                out.push((c.at, c.normal));
                out.extend(beside(ring[(i + 1) % k], true));
            }
            // Kept even when nothing is left, so the numbers hold.
            out.dedup_by_key(|(i, _)| *i);
            while out.len() > 1 && out[0].0 == out[out.len() - 1].0 {
                out.pop();
            }
            skin.patches.push(Patch { ring: out, from: f });
        }
        let mut hard_edges: Vec<(u32, u32)> = owner
            .keys()
            .copied()
            .filter(|&(a, b)| a < b && hard(a, b))
            .collect();
        hard_edges.sort_unstable();
        for (a, b) in hard_edges {
            let (f, g) = (owner[&(a, b)], owner[&(b, a)]);
            let from_a = arc(&mut skin, a, b, f, g);
            let from_b = arc(&mut skin, b, a, f, g);
            // One side may have no curve where its ends fell together.
            let n = from_a.len().max(from_b.len()) - 1;
            let pick = |line: &[(u32, Vec3)], s: usize| line[(s * (line.len() - 1) + n / 2) / n];
            for s in 0..n {
                let ring = vec![
                    pick(&from_b, s),
                    pick(&from_a, s),
                    pick(&from_a, s + 1),
                    pick(&from_b, s + 1),
                ];
                skin.push(ring, f.min(g));
            }
        }
        for (mut patch, v, from) in fans {
            patch.dedup_by_key(|(i, _)| *i);
            while patch.len() > 1 && patch[0].0 == patch[patch.len() - 1].0 {
                patch.pop();
            }
            if patch.len() < 3 {
                continue;
            }
            if segments == 1 || patch.len() == 3 {
                skin.push(patch, from);
                continue;
            }
            let mean = patch
                .iter()
                .map(|(i, _)| skin.points[*i as usize])
                .sum::<Vec3>()
                / patch.len() as f32;
            // Out toward the corner that was there, as a ball would be.
            let centre = mean.lerp(self.vertices[v as usize], 0.27);
            let normal = patch
                .iter()
                .map(|(_, n)| *n)
                .sum::<Vec3>()
                .normalize_or(Vec3::Y);
            let i = skin.points.len() as u32;
            skin.points.push(centre);
            for k in 0..patch.len() {
                let next = patch[(k + 1) % patch.len()];
                skin.push(vec![(i, normal), patch[k], next], from);
            }
        }
        skin
    }

    /// Rounds `edges` for good: `width` across each face, in `segments`
    /// strips (one is a chamfer). Returns the width that fitted, 0 when
    /// nothing changed.
    pub fn round_edges(
        &mut self,
        edges: &std::collections::BTreeSet<Edge>,
        width: f32,
        segments: usize,
    ) -> f32 {
        if width < 1e-4 {
            return 0.0;
        }
        let only = |a: u32, b: u32| edges.contains(&super::shape::edge(a, b));
        let skin = self.skin(width, segments.clamp(1, 12), false, Some(&only));
        if skin.radius < 1e-4 || skin.patches.len() == self.faces.len() {
            return 0.0;
        }
        let mut after = Self {
            vertices: skin.points,
            faces: skin
                .patches
                .iter()
                .map(|p| p.ring.iter().map(|(i, _)| *i).collect())
                .collect(),
            ..self.clone()
        };
        after.tidy();
        if !after.sound() || after.holes().len() > self.holes().len() {
            return 0.0;
        }
        *self = after;
        skin.radius
    }

    /// The edges that are corners between faces.
    pub fn hard_edges(&self) -> std::collections::BTreeSet<Edge> {
        let owner = self.edges();
        let normals: Vec<Vec3> = (0..self.faces.len()).map(|f| self.normal(f)).collect();
        owner
            .keys()
            .copied()
            .filter(|&(a, b)| a < b && self.is_hard(&normals, &owner, (a, b)))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mass::shape::edge;
    use std::collections::BTreeSet;

    fn mass(skin: &Skin) -> Mass {
        let mut m = Mass {
            vertices: skin.points.clone(),
            faces: skin
                .patches
                .iter()
                .map(|p| p.ring.iter().map(|(i, _)| *i).collect())
                .collect(),
            ..default()
        };
        m.tidy();
        m
    }

    fn volume(m: &Mass) -> f32 {
        (0..m.faces.len())
            .map(|f| {
                let p: Vec<Vec3> = m.faces[f].iter().map(|&i| m.vertices[i as usize]).collect();
                (1..p.len() - 1)
                    .map(|i| p[0].dot(p[i].cross(p[i + 1])) / 6.0)
                    .sum::<f32>()
            })
            .sum()
    }

    /// An L in plan: it has an inner corner too.
    fn ell() -> Mass {
        let plan = [
            (0.0, 0.0),
            (3.0, 0.0),
            (3.0, 1.0),
            (1.0, 1.0),
            (1.0, 3.0),
            (0.0, 3.0),
        ];
        Mass::extruded(0, &plan.map(|(x, y)| Vec2::new(x, y)), 1.0)
    }

    #[test]
    fn rounded_shapes_stay_closed_and_nearly_as_large() {
        let mut cut = Mass::block(0, Vec3::new(2.0, 1.0, 2.0));
        let top = cut.faces[0].clone();
        cut.connect_edges(&BTreeSet::from([
            edge(top[0], top[1]),
            edge(top[2], top[3]),
        ]));
        let mut recess = Mass::block(0, Vec3::splat(2.0));
        recess.inset(0, 0.5);
        recess.push_pull(0, -0.5);
        for (name, m) in [
            ("block", Mass::block(0, Vec3::new(2.0, 1.0, 2.0))),
            ("ell", ell()),
            ("cut", cut),
            ("recess", recess),
            ("tower", Mass::prism(0, 6, 1.0, 0.0, 3.0)),
            ("drum", Mass::prism(0, 32, 1.0, 0.0, 3.0)),
            ("stair", crate::stairs::Stair::default().build(0)),
        ] {
            for segments in [1, 2, 4] {
                let skin = m.skin(0.03, segments, false, None);
                let out = mass(&skin);
                assert!(out.sound(), "{name} {segments}");
                assert_eq!(out.holes().len(), 0, "{name} {segments}");
                let (before, after) = (volume(&m), volume(&out));
                assert!(
                    (after - before).abs() < 0.02 * before && after != before,
                    "{name} {segments}: {before} {after}"
                );
            }
        }
    }

    #[test]
    fn faces_keep_their_number_and_shading() {
        let m = Mass::block(0, Vec3::new(2.0, 1.0, 2.0));
        let skin = m.skin(0.1, 3, false, None);
        for f in 0..m.faces.len() {
            assert_eq!(skin.patches[f].from, f);
            assert!(skin.patches[f].ring.iter().all(|(_, n)| *n == m.normal(f)));
        }
        // 6 faces, 12 edges of 3 strips, 8 corners of 9 triangles.
        assert_eq!(skin.patches.len(), 6 + 36 + 72);
        // No sharp fold is left: next to each other, shading agrees.
        let mut at: HashMap<u32, Vec3> = HashMap::new();
        for (i, n) in skin.patches.iter().flat_map(|p| &p.ring) {
            assert!(at.entry(*i).or_insert(*n).dot(*n) > 0.999);
        }
    }

    #[test]
    fn curves_and_flats_are_not_rounded() {
        let drum = Mass::prism(0, 32, 1.0, 0.0, 3.0);
        assert_eq!(drum.hard_edges().len(), 64);
        // A thin slab is not turned inside out.
        let slab = Mass::block(0, Vec3::new(2.0, 0.02, 2.0));
        let skin = slab.skin(0.1, 2, false, None);
        assert!(skin.radius < 0.01);
        assert!(volume(&mass(&skin)) > 0.9 * volume(&slab));
    }

    #[test]
    fn one_edge_rounds_like_the_edge_tool() {
        let m = Mass::block(0, Vec3::new(2.0, 1.0, 2.0));
        let top = m.faces[0].clone();
        let one = BTreeSet::from([edge(top[0], top[1])]);
        for segments in [1, 4] {
            let (mut a, mut b) = (m.clone(), m.clone());
            assert!((a.round_edges(&one, 0.2, segments) - 0.2).abs() < 1e-5);
            assert!(b.bevel(top[0], top[1], 0.2, segments as u32) > 0.19);
            assert!(a.sound() && a.holes().is_empty());
            assert_eq!(
                (a.vertices.len(), a.faces.len()),
                (b.vertices.len(), b.faces.len())
            );
            assert!((volume(&a) - volume(&b)).abs() < 1e-4);
        }
    }

    #[test]
    fn a_ring_of_edges_rounds_together() {
        let mut m = Mass::block(0, Vec3::new(2.0, 1.0, 2.0));
        let top = m.faces[0].clone();
        let ring: BTreeSet<Edge> = (0..4).map(|i| edge(top[i], top[(i + 1) % 4])).collect();
        assert!(m.round_edges(&ring, 0.1, 1) > 0.09);
        assert!(m.sound() && m.holes().is_empty());
        // The top, the bottom, four sides, and a chamfer along each.
        assert_eq!(m.faces.len(), 10);
        // Too wide: it takes what fits.
        let fitted = m.round_edges(&m.hard_edges(), 5.0, 2);
        assert!(m.sound() && fitted < 0.5, "{fitted}");
    }
}
