//! Edge tools for masses: bevel an edge (a flat chamfer, or rounded in
//! segments) and cut a loop across a ring of four-sided faces. Both keep the
//! solid closed, so every face stays pickable for push/pull and the rest.

use bevy::prelude::*;

use super::Mass;
use super::ops::MIN_SIZE;

/// The edges a loop cut crosses, each as (u, v) with every u on the same
/// side; the faces between them; and whether the ring closes.
pub struct Ring {
    pub edges: Vec<(u32, u32)>,
    pub faces: Vec<usize>,
    pub closed: bool,
}

impl Mass {
    /// The edge of `face` nearest `p` (local space), as two vertices in loop
    /// order, and how far along it `p` falls (0 at the first).
    pub fn nearest_edge(&self, face: usize, p: Vec3) -> Option<(u32, u32, f32)> {
        let loop_ = self.faces.get(face)?;
        (0..loop_.len())
            .map(|i| {
                let (a, b) = (loop_[i], loop_[(i + 1) % loop_.len()]);
                let (pa, pb) = (self.vertices[a as usize], self.vertices[b as usize]);
                let d = pb - pa;
                let t = ((p - pa).dot(d) / d.length_squared().max(1e-12)).clamp(0.0, 1.0);
                ((pa + d * t).distance(p), a, b, t)
            })
            .min_by(|x, y| x.0.total_cmp(&y.0))
            .map(|(_, a, b, t)| (a, b, t))
    }

    fn position(loop_: &[u32], v: u32) -> Option<usize> {
        loop_.iter().position(|&x| x == v)
    }

    fn next(loop_: &[u32], i: usize) -> u32 {
        loop_[(i + 1) % loop_.len()]
    }

    fn prev(loop_: &[u32], i: usize) -> u32 {
        loop_[(i + loop_.len() - 1) % loop_.len()]
    }

    /// Bevels the edge between `a` and `b` by `width` (local meters, measured
    /// across each face from the edge), in `segments` flat strips: one is a
    /// chamfer, more round it off. Returns the width applied, after limits;
    /// 0 when the edge cannot be bevelled (a flat or open edge).
    pub fn bevel(&mut self, a: u32, b: u32, width: f32, segments: u32) -> f32 {
        let edges = self.edges();
        // Name the ends so the first face runs a → b.
        let (a, b) = if edges.contains_key(&(a, b)) {
            (a, b)
        } else {
            (b, a)
        };
        let (Some(&f1), Some(&f2)) = (edges.get(&(a, b)), edges.get(&(b, a))) else {
            return 0.0;
        };
        if f1 == f2 || self.normal(f1).dot(self.normal(f2)) > 0.999 {
            return 0.0;
        }
        let (l1, l2) = (&self.faces[f1], &self.faces[f2]);
        let (Some(ia), Some(ib)) = (Self::position(l1, a), Self::position(l1, b)) else {
            return 0.0;
        };
        let (Some(ja), Some(jb)) = (Self::position(l2, a), Self::position(l2, b)) else {
            return 0.0;
        };
        // Where each new corner slides: along the other edge of each face at
        // each end.
        let p = Self::prev(l1, ia);
        let r = Self::next(l1, ib);
        let q = Self::next(l2, ja);
        let s = Self::prev(l2, jb);
        // The faces at the ends, across those edges.
        let (Some(&g1), Some(&g2), Some(&h1), Some(&h2)) = (
            edges.get(&(a, p)),
            edges.get(&(q, a)),
            edges.get(&(r, b)),
            edges.get(&(b, s)),
        ) else {
            return 0.0;
        };
        if [g1, g2, h1, h2].iter().any(|g| *g == f1 || *g == f2) {
            return 0.0;
        }
        let at = |v: u32| self.vertices[v as usize];
        let e = (at(b) - at(a)).normalize_or_zero();
        let slides = [(a, p), (a, q), (b, r), (b, s)].map(|(x, y)| {
            let d = at(y) - at(x);
            let length = d.length();
            let d = d / length.max(1e-9);
            (d, length, d.cross(e).length())
        });
        if slides
            .iter()
            .any(|&(_, length, sin)| sin < 0.05 || length < 2.0 * MIN_SIZE)
        {
            return 0.0;
        }
        let most = slides
            .iter()
            .map(|&(_, length, sin)| (length - MIN_SIZE) * sin * 0.98)
            .fold(f32::INFINITY, f32::min);
        let w = width.min(most);
        if w < MIN_SIZE {
            return 0.0;
        }
        let segments = segments.clamp(1, 12) as usize;
        let corner = |x: u32, (d1, _, s1): (Vec3, f32, f32), (d2, _, s2): (Vec3, f32, f32)| {
            let (o, c1, c2) = (at(x), at(x) + d1 * (w / s1), at(x) + d2 * (w / s2));
            (0..=segments)
                .map(|k| {
                    let t = k as f32 / segments as f32;
                    c1 * (1.0 - t) * (1.0 - t) + o * 2.0 * t * (1.0 - t) + c2 * t * t
                })
                .collect::<Vec<_>>()
        };
        let arc_a = corner(a, slides[0], slides[1]);
        let arc_b = corner(b, slides[2], slides[3]);
        let add = |points: Vec<Vec3>, vertices: &mut Vec<Vec3>| -> Vec<u32> {
            points
                .into_iter()
                .map(|p| {
                    vertices.push(p);
                    (vertices.len() - 1) as u32
                })
                .collect()
        };
        let big_a = add(arc_a, &mut self.vertices);
        let big_b = add(arc_b, &mut self.vertices);
        let replace = |loop_: &mut Vec<u32>, old: u32, new: &[u32]| {
            if let Some(i) = loop_.iter().position(|&x| x == old) {
                loop_.splice(i..=i, new.iter().copied());
            }
        };
        replace(&mut self.faces[f1], a, &big_a[..1]);
        replace(&mut self.faces[f1], b, &big_b[..1]);
        replace(&mut self.faces[f2], a, &big_a[segments..]);
        replace(&mut self.faces[f2], b, &big_b[segments..]);
        // The end faces take the new corners; where more faces meet at a
        // corner, a small face fills it.
        let reversed: Vec<u32> = big_a.iter().rev().copied().collect();
        if g1 == g2 {
            replace(&mut self.faces[g1], a, &reversed);
        } else {
            replace(&mut self.faces[g1], a, &[a, big_a[0]]);
            replace(&mut self.faces[g2], a, &[big_a[segments], a]);
            let mut fill = vec![a];
            fill.extend(&reversed);
            self.faces.push(fill);
        }
        if h1 == h2 {
            replace(&mut self.faces[h1], b, &big_b);
        } else {
            replace(&mut self.faces[h1], b, &[big_b[0], b]);
            replace(&mut self.faces[h2], b, &[b, big_b[segments]]);
            let mut fill = vec![b];
            fill.extend(&big_b);
            self.faces.push(fill);
        }
        for k in 0..segments {
            self.faces
                .push(vec![big_a[k], big_a[k + 1], big_b[k + 1], big_b[k]]);
        }
        self.drop_unused();
        w
    }

    /// Removes vertices no face uses (the corners a bevel cut off), so
    /// bounds and framing see only the solid.
    pub(super) fn drop_unused(&mut self) {
        let mut map = vec![u32::MAX; self.vertices.len()];
        for &v in self.faces.iter().flatten() {
            map[v as usize] = 0;
        }
        let mut kept = Vec::with_capacity(self.vertices.len());
        for (i, slot) in map.iter_mut().enumerate() {
            if *slot == 0 {
                *slot = kept.len() as u32;
                kept.push(self.vertices[i]);
            }
        }
        if kept.len() == self.vertices.len() {
            return;
        }
        self.vertices = kept;
        for v in self.faces.iter_mut().flatten() {
            *v = map[*v as usize];
        }
    }

    /// From the four-sided `face` and its edge (u, v): the opposite edge,
    /// with its u end first (the one joined to u).
    fn across(&self, face: usize, (u, v): (u32, u32)) -> Option<(u32, u32)> {
        let l = &self.faces[face];
        if l.len() != 4 {
            return None;
        }
        let i = Self::position(l, u)?;
        if Self::next(l, i) == v {
            Some((l[(i + 3) % 4], l[(i + 2) % 4]))
        } else if Self::prev(l, i) == v {
            Some((l[(i + 1) % 4], l[(i + 2) % 4]))
        } else {
            None
        }
    }

    /// The ring of edges a loop cut through the edge (a, b) crosses: from
    /// face to face across four-sided faces, until it closes or meets a face
    /// with more or fewer sides (which only gains a corner).
    pub fn edge_ring(&self, a: u32, b: u32) -> Option<Ring> {
        let edges = self.edges();
        let face_across = |(u, v): (u32, u32), not: usize| {
            [(u, v), (v, u)]
                .iter()
                .filter_map(|e| edges.get(e).copied())
                .find(|&f| f != not)
        };
        // From the face the edge was picked on, or the four-sided one
        // across it (a prism's side, from its cap).
        let start = [(a, b), (b, a)]
            .iter()
            .filter_map(|e| edges.get(e).copied())
            .find(|&f| self.faces[f].len() == 4)?;
        let mut ring = Ring {
            edges: vec![(a, b)],
            faces: vec![],
            closed: false,
        };
        // Forward from the start face.
        let mut face = start;
        let mut edge = (a, b);
        loop {
            let Some(next) = self.across(face, edge) else {
                break;
            };
            ring.faces.push(face);
            let Some(beyond) = face_across(next, face) else {
                ring.edges.push(next);
                break;
            };
            if beyond == start {
                ring.closed = true;
                break;
            }
            ring.edges.push(next);
            if ring.faces.contains(&beyond) {
                return None;
            }
            if self.faces[beyond].len() != 4 {
                break;
            }
            face = beyond;
            edge = next;
        }
        if ring.closed {
            return Some(ring);
        }
        // Back from the start, across its first edge.
        let mut edge = (a, b);
        let mut from = start;
        while let Some(face) = face_across(edge, from) {
            if self.faces[face].len() != 4 {
                break;
            }
            if ring.faces.contains(&face) {
                return None;
            }
            let Some(next) = self.across(face, edge) else {
                break;
            };
            ring.faces.insert(0, face);
            ring.edges.insert(0, next);
            edge = next;
            from = face;
        }
        Some(ring)
    }

    /// Cuts across the ring through (a, b) at each fraction of `at` (from
    /// the ring's u side, as `edge_ring` gives it). Returns whether it cut.
    pub fn loop_cut(&mut self, a: u32, b: u32, at: &[f32]) -> bool {
        let Some(ring) = self.edge_ring(a, b) else {
            return false;
        };
        let mut at: Vec<f32> = at
            .iter()
            .copied()
            .filter(|t| *t > 1e-3 && *t < 1.0 - 1e-3)
            .collect();
        at.sort_by(f32::total_cmp);
        at.dedup_by(|x, y| (*x - *y).abs() < 1e-3);
        let short = ring.edges.iter().any(|&(u, v)| {
            let length = self.vertices[u as usize].distance(self.vertices[v as usize]);
            let mut last = 0.0;
            at.iter().chain([1.0].iter()).any(|t| {
                let gap = (t - last) * length;
                last = *t;
                gap < MIN_SIZE
            })
        });
        if at.is_empty() || short {
            return false;
        }
        let edges = self.edges();
        // Each ring edge, from u to v with the new corners between.
        let rails: Vec<Vec<u32>> = ring
            .edges
            .iter()
            .map(|&(u, v)| {
                let (pu, pv) = (self.vertices[u as usize], self.vertices[v as usize]);
                let mut rail = vec![u];
                for t in &at {
                    self.vertices.push(pu.lerp(pv, *t));
                    rail.push((self.vertices.len() - 1) as u32);
                }
                rail.push(v);
                rail
            })
            .collect();
        let n = ring.edges.len();
        let mut added = Vec::new();
        for (k, &face) in ring.faces.iter().enumerate() {
            let (p, r) = (&rails[k], &rails[(k + 1) % n]);
            let l = &self.faces[face];
            let i = Self::position(l, p[0]).unwrap_or(0);
            // As the face runs: u to v along the first edge, or back.
            let forward = Self::next(l, i) == *p.last().unwrap();
            let strips: Vec<Vec<u32>> = (0..p.len() - 1)
                .map(|j| {
                    if forward {
                        vec![p[j], p[j + 1], r[j + 1], r[j]]
                    } else {
                        vec![p[j + 1], p[j], r[j], r[j + 1]]
                    }
                })
                .collect();
            self.faces[face] = strips[0].clone();
            added.extend(strips.into_iter().skip(1));
        }
        self.faces.extend(added);
        if !ring.closed {
            // The faces at either end gain the new corners on their edge.
            let ends = [
                (rails[0].clone(), ring.faces[0]),
                (rails[n - 1].clone(), *ring.faces.last().unwrap()),
            ];
            for (rail, inside) in ends {
                let (u, v) = (rail[0], *rail.last().unwrap());
                let Some(&end) = [(u, v), (v, u)]
                    .iter()
                    .filter_map(|e| edges.get(e))
                    .find(|&&f| f != inside)
                else {
                    continue;
                };
                let l = &mut self.faces[end];
                let Some(i) = Self::position(l, u) else {
                    continue;
                };
                let middle = &rail[1..rail.len() - 1];
                if Self::next(l, i) == v {
                    l.splice(i + 1..i + 1, middle.iter().copied());
                } else {
                    let j = (i + l.len() - 1) % l.len();
                    l.splice(j + 1..j + 1, middle.iter().rev().copied());
                }
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Closed and consistently wound, with every vertex in use.
    fn closed(mass: &Mass) -> bool {
        let edges = mass.edges();
        let count: usize = mass.faces.iter().map(Vec::len).sum();
        let mut used = vec![false; mass.vertices.len()];
        for &v in mass.faces.iter().flatten() {
            used[v as usize] = true;
        }
        used.iter().all(|u| *u)
            && edges.len() == count
            && edges.keys().all(|(a, b)| edges.contains_key(&(*b, *a)))
    }

    fn volume(mass: &Mass) -> f32 {
        let mut v = 0.0;
        for loop_ in &mass.faces {
            let a = mass.vertices[loop_[0] as usize];
            for i in 1..loop_.len() - 1 {
                let b = mass.vertices[loop_[i] as usize];
                let c = mass.vertices[loop_[i + 1] as usize];
                v += a.dot(b.cross(c)) / 6.0;
            }
        }
        v
    }

    /// A vertical edge of a unit cube's side.
    fn upright(mass: &Mass) -> (u32, u32) {
        mass.edge_list()
            .into_iter()
            .find(|&(a, b)| {
                (mass.vertices[a as usize] - mass.vertices[b as usize])
                    .normalize()
                    .y
                    .abs()
                    > 0.99
            })
            .unwrap()
    }

    #[test]
    fn a_chamfer_and_a_round_bevel_keep_a_block_closed() {
        for segments in [1, 4] {
            let mut mass = Mass::block(0, Vec3::new(2.0, 3.0, 2.0));
            let (a, b) = upright(&mass);
            let applied = mass.bevel(a, b, 0.5, segments);
            assert!((applied - 0.5).abs() < 1e-5);
            assert!(closed(&mass));
            assert_eq!(mass.faces.len(), 6 + segments as usize);
            // A chamfer takes a right triangle off the corner's plan.
            if segments == 1 {
                assert!((volume(&mass) - (12.0 - 0.125 * 3.0)).abs() < 1e-4);
            }
            assert!(volume(&mass) < 12.0 && volume(&mass) > 11.0);
        }
    }

    #[test]
    fn four_chamfers_make_an_octagonal_tower_and_limits_hold() {
        let mut mass = Mass::block(0, Vec3::new(2.0, 6.0, 2.0));
        // Bevels renumber vertices: find each square corner afresh.
        let corner = |mass: &Mass| {
            let edges = mass.edges();
            mass.edge_list().into_iter().find(|&(a, b)| {
                let d = mass.vertices[a as usize] - mass.vertices[b as usize];
                let (f, g) = (edges[&(a, b)], edges[&(b, a)]);
                d.normalize().y.abs() > 0.99 && mass.normal(f).dot(mass.normal(g)).abs() < 0.01
            })
        };
        for _ in 0..4 {
            let (a, b) = corner(&mass).unwrap();
            assert!((mass.bevel(a, b, 0.55, 1) - 0.55).abs() < 1e-5);
            assert!(closed(&mass));
        }
        assert!(corner(&mass).is_none());
        let top = (0..mass.faces.len())
            .find(|&f| mass.normal(f).y > 0.99)
            .unwrap();
        assert_eq!(mass.faces[top].len(), 8);
        // Asked for too much: held to what the faces allow.
        let mut mass = Mass::block(0, Vec3::new(2.0, 6.0, 2.0));
        let (a, b) = upright(&mass);
        let applied = mass.bevel(a, b, 5.0, 1);
        assert!(applied > 1.5 && applied < 2.0);
        assert!(closed(&mass));
    }

    #[test]
    fn a_bevel_where_more_faces_meet_fills_the_corner() {
        let mut mass = Mass::block(0, Vec3::new(2.0, 2.0, 2.0));
        let top = (0..mass.faces.len())
            .find(|&f| mass.normal(f).y > 0.99)
            .unwrap();
        mass.extrude(top, 1.0);
        assert!(closed(&mass));
        // A vertical edge of the lower part ends where the new part's sides
        // meet the old top's ring: more than three faces there.
        let (a, b) = upright(&mass);
        assert!(mass.bevel(a, b, 0.2, 2) > 0.0);
        assert!(closed(&mass));
    }

    #[test]
    fn loop_cuts_ring_a_block_and_stop_at_a_prism_cap() {
        let mut mass = Mass::block(0, Vec3::new(2.0, 4.0, 2.0));
        let v0 = mass.volume_hint();
        let (a, b) = upright(&mass);
        assert!(mass.edge_ring(a, b).unwrap().closed);
        assert!(mass.loop_cut(a, b, &[0.25, 0.5, 0.75]));
        assert!(closed(&mass));
        assert_eq!(mass.faces.len(), 6 + 4 * 3);
        assert!((mass.volume_hint() - v0).abs() < 1e-4);

        let mut prism = Mass::prism(0, 6, 1.0, 0.0, 3.0);
        let side = (0..prism.faces.len())
            .find(|&f| prism.normal(f).y.abs() < 0.01)
            .unwrap();
        let l = prism.faces[side].clone();
        // A horizontal edge of a side: the cut runs up the side, between
        // the caps, which gain a corner each.
        let (a, b) = (0..4)
            .map(|i| (l[i], l[(i + 1) % 4]))
            .find(|&(a, b)| {
                (prism.vertices[a as usize].y - prism.vertices[b as usize].y).abs() < 1e-5
            })
            .unwrap();
        let ring = prism.edge_ring(a, b).unwrap();
        assert!(!ring.closed && ring.edges.len() == 2);
        assert!(prism.loop_cut(a, b, &[0.5]));
        assert!(closed(&prism));
        // Around the sides, it closes.
        let (a, b) = (0..4)
            .map(|i| (l[i], l[(i + 1) % 4]))
            .find(|&(a, b)| {
                (prism.vertices[a as usize].y - prism.vertices[b as usize].y).abs() > 1.0
            })
            .unwrap();
        assert!(prism.edge_ring(a, b).unwrap().closed);
        assert!(prism.loop_cut(a, b, &[0.3]));
        assert!(closed(&prism));
        // Picked on a cap: the cut runs down the side across that edge.
        let mut prism = Mass::prism(0, 5, 1.0, 0.0, 3.0);
        let cap = (0..prism.faces.len())
            .find(|&f| prism.normal(f).y > 0.99)
            .unwrap();
        let (a, b) = (prism.faces[cap][0], prism.faces[cap][1]);
        assert!(prism.loop_cut(a, b, &[0.5]));
        assert!(closed(&prism));
    }

    impl Mass {
        fn volume_hint(&self) -> f32 {
            volume(self)
        }
    }
}
