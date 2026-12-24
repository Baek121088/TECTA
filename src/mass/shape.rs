//! Free editing of a mass by its points, edges and faces: merge, cut,
//! remove, extrude, fill and flatten. Every operation leaves faces that share
//! their points properly, or changes nothing.

use std::collections::{BTreeSet, HashMap, HashSet};

use bevy::prelude::*;

use super::Mass;

/// An edge as two points, the lower first.
pub type Edge = (u32, u32);

pub fn edge(a: u32, b: u32) -> Edge {
    (a.min(b), a.max(b))
}

/// The points of `a..b` round a ring, both ends included.
fn walk(ring: &[u32], from: usize, to: usize) -> Vec<u32> {
    let n = ring.len();
    let steps = (to + n - from) % n;
    (0..=steps).map(|k| ring[(from + k) % n]).collect()
}

fn pairs(ring: &[u32]) -> impl Iterator<Item = (u32, u32)> + '_ {
    ring.iter()
        .copied()
        .zip(ring.iter().copied().cycle().skip(1))
}

impl Mass {
    /// Whether every face is a proper ring and no two run along the same
    /// edge the same way.
    pub fn sound(&self) -> bool {
        let mut seen = HashSet::new();
        self.vertices.iter().all(|p| p.is_finite())
            && self.faces.iter().all(|ring| {
                let unique: HashSet<u32> = ring.iter().copied().collect();
                ring.len() >= 3
                    && unique.len() == ring.len()
                    && ring.iter().all(|&v| (v as usize) < self.vertices.len())
                    && pairs(ring).all(|e| seen.insert(e))
            })
    }

    /// The points of `faces`.
    pub fn points_of(&self, faces: impl IntoIterator<Item = usize>) -> BTreeSet<u32> {
        faces
            .into_iter()
            .filter_map(|f| self.faces.get(f))
            .flatten()
            .copied()
            .collect()
    }

    /// Moves `points` by a transform in the mass's own space.
    pub fn transform(&mut self, points: &BTreeSet<u32>, by: &bevy::math::Affine3A) {
        for &v in points {
            if let Some(p) = self.vertices.get_mut(v as usize) {
                *p = by.transform_point3(*p);
            }
        }
    }

    /// Drops repeated corners, faces that fell flat into a line, and pairs
    /// of faces that lie back to back.
    pub fn tidy(&mut self) {
        for ring in &mut self.faces {
            loop {
                let before = ring.len();
                ring.dedup();
                while ring.len() > 1 && ring.first() == ring.last() {
                    ring.pop();
                }
                // Out along an edge and straight back.
                let n = ring.len();
                if let Some(i) = (n >= 3)
                    .then(|| (0..n).find(|&i| ring[(i + n - 1) % n] == ring[(i + 1) % n]))
                    .flatten()
                {
                    ring.remove(i);
                }
                if ring.len() == before {
                    break;
                }
            }
        }
        let key = |ring: &[u32], back: bool| {
            let mut ring = ring.to_vec();
            if back {
                ring.reverse();
            }
            let first = (0..ring.len()).min_by_key(|&i| ring[i]).unwrap_or(0);
            ring.rotate_left(first);
            ring
        };
        let mut facing: HashMap<Vec<u32>, usize> = HashMap::new();
        let mut gone = HashSet::new();
        for (f, ring) in self.faces.iter().enumerate() {
            if ring.len() < 3 {
                gone.insert(f);
            } else if let Some(g) = facing.remove(&key(ring, true)) {
                gone.extend([f, g]);
            } else {
                facing.insert(key(ring, false), f);
            }
        }
        self.drop_faces(&gone);
    }

    fn drop_faces(&mut self, gone: &HashSet<usize>) {
        let mut f = 0;
        self.faces.retain(|_| {
            f += 1;
            !gone.contains(&(f - 1))
        });
        self.drop_unused();
    }

    /// Brings `points` together at their middle.
    pub fn merge(&mut self, points: &BTreeSet<u32>) -> bool {
        let Some(&into) = points.first().filter(|_| points.len() > 1) else {
            return false;
        };
        let mut after = self.clone();
        after.vertices[into as usize] = points
            .iter()
            .map(|&v| self.vertices[v as usize])
            .sum::<Vec3>()
            / points.len() as f32;
        for v in after.faces.iter_mut().flatten() {
            if points.contains(v) {
                *v = into;
            }
        }
        after.tidy();
        self.accept(after)
    }

    fn accept(&mut self, after: Self) -> bool {
        let fine = after != *self && !after.faces.is_empty() && after.sound();
        if fine {
            *self = after;
        }
        fine
    }

    /// The outline of a patch of faces, when it is one plain ring.
    fn outline(&self, patch: &BTreeSet<usize>) -> Option<Vec<u32>> {
        let own: HashSet<(u32, u32)> = patch.iter().flat_map(|&f| pairs(&self.faces[f])).collect();
        let mut next = HashMap::new();
        // In the order of the faces, so the same patch gives the same ring.
        let mut start = None;
        for (a, b) in patch.iter().flat_map(|&f| pairs(&self.faces[f])) {
            if !own.contains(&(b, a)) {
                if next.insert(a, b).is_some() {
                    return None;
                }
                start.get_or_insert(a);
            }
        }
        let start = start?;
        let mut ring = vec![start];
        let mut at = start;
        loop {
            at = *next.get(&at)?;
            if at == start {
                break;
            }
            ring.push(at);
            if ring.len() > next.len() {
                return None;
            }
        }
        (ring.len() == next.len() && ring.len() >= 3).then_some(ring)
    }

    /// Makes one face of a patch, in the place of its first.
    fn join(&mut self, patch: &BTreeSet<usize>) -> bool {
        let Some((&first, ring)) = patch.first().zip(self.outline(patch)) else {
            return false;
        };
        self.faces[first] = ring;
        for &f in patch.iter().skip(1) {
            // Emptied for now, so the other faces keep their numbers.
            self.faces[f].clear();
        }
        true
    }

    /// Takes out points in the middle of a straight edge.
    fn straighten(&mut self, points: impl IntoIterator<Item = u32>) {
        for v in points {
            let around: Vec<usize> = (0..self.faces.len())
                .filter(|&f| self.faces[f].contains(&v))
                .collect();
            let straight = around.len() <= 2
                && around.iter().all(|&f| {
                    let ring = &self.faces[f];
                    let i = ring.iter().position(|&x| x == v).unwrap();
                    let n = ring.len();
                    let at = |k: usize| self.vertices[ring[k % n] as usize];
                    let (a, b) = (at(i) - at(i + n - 1), at(i + 1) - at(i));
                    n > 3 && a.normalize_or_zero().dot(b.normalize_or_zero()) > 0.99999
                });
            if straight {
                for f in around {
                    self.faces[f].retain(|&x| x != v);
                }
            }
        }
    }

    /// Takes edges away: the faces either side become one.
    pub fn remove_edges(&mut self, edges: &BTreeSet<Edge>) -> bool {
        let mut after = self.clone();
        for &(a, b) in edges {
            let owner = after.edges();
            if let (Some(&f), Some(&g)) = (owner.get(&(a, b)), owner.get(&(b, a)))
                && f != g
            {
                after.join(&BTreeSet::from([f, g]));
            }
        }
        after.straighten(
            edges
                .iter()
                .flat_map(|&(a, b)| [a, b])
                .collect::<BTreeSet<_>>(),
        );
        after.tidy();
        self.accept(after)
    }

    /// Takes points away: the faces round each become one.
    pub fn remove_points(&mut self, points: &BTreeSet<u32>) -> bool {
        let mut after = self.clone();
        for &v in points {
            let around: BTreeSet<usize> = (0..after.faces.len())
                .filter(|&f| after.faces[f].contains(&v))
                .collect();
            if around.len() <= 2 {
                for f in around {
                    after.faces[f].retain(|&x| x != v);
                }
            } else {
                after.join(&around);
            }
        }
        after.tidy();
        self.accept(after)
    }

    /// Takes faces away and leaves the hole.
    pub fn remove_faces(&mut self, faces: &BTreeSet<usize>) -> bool {
        let mut after = self.clone();
        after.drop_faces(&faces.iter().copied().collect());
        self.accept(after)
    }

    /// Gives a patch of faces sides of its own, so moving it draws out a new
    /// part. The faces keep their numbers and stay where they are.
    pub fn draw_out(&mut self, faces: &BTreeSet<usize>) -> bool {
        let own: HashSet<(u32, u32)> = faces
            .iter()
            .filter_map(|&f| self.faces.get(f))
            .flat_map(|r| pairs(r))
            .collect();
        let rim: Vec<(u32, u32)> = faces
            .iter()
            .filter_map(|&f| self.faces.get(f))
            .flat_map(|r| pairs(r))
            .filter(|&(a, b)| !own.contains(&(b, a)))
            .collect();
        if rim.is_empty() {
            return false;
        }
        let mut after = self.clone();
        let mut twin = HashMap::new();
        for v in rim.iter().flat_map(|&(a, b)| [a, b]) {
            twin.entry(v).or_insert_with(|| {
                after.vertices.push(self.vertices[v as usize]);
                (after.vertices.len() - 1) as u32
            });
        }
        for &f in faces {
            for v in &mut after.faces[f] {
                *v = twin.get(v).copied().unwrap_or(*v);
            }
        }
        for (a, b) in rim {
            after.faces.push(vec![a, b, twin[&b], twin[&a]]);
        }
        self.accept(after)
    }

    /// Draws faces out by `distance`, each along its own direction. Faces
    /// that meet stay together, and those that meet one of the `ends` move
    /// along it. Returns the distance applied.
    pub fn draw_together(&mut self, faces: &[usize], ends: &[usize], distance: f32) -> f32 {
        let set: BTreeSet<usize> = faces
            .iter()
            .copied()
            .filter(|&f| f < self.faces.len() && self.normal(f) != Vec3::ZERO)
            .collect();
        let d = set
            .iter()
            .map(|&f| self.inward_limit(f, distance))
            .fold(distance, |a, b| if b.abs() < a.abs() { b } else { a });
        if set.is_empty() || d.abs() < 1e-6 {
            return 0.0;
        }
        // Every point goes where its faces, moved, still meet.
        let mut planes: HashMap<u32, Vec<(Vec3, f32)>> = HashMap::new();
        for (faces, by) in [
            (set.iter().copied().collect::<Vec<_>>(), d),
            (ends.to_vec(), 0.0),
        ] {
            for f in faces.into_iter().filter(|&f| f < self.faces.len()) {
                let n = self.normal(f);
                for &v in &self.faces[f] {
                    planes.entry(v).or_default().push((n, by));
                }
            }
        }
        let step = |v: u32| {
            let mut own: Vec<Vec3> = Vec::new();
            let mut out = Vec3::ZERO;
            for &(n, by) in planes.get(&v).into_iter().flatten() {
                let rest = own.iter().fold(n, |r, &u| r - u * r.dot(u));
                // Nearly parallel faces would send the point far away.
                if rest.length() > 0.2 {
                    let u = rest.normalize();
                    out += u * ((by - out.dot(n)) / u.dot(n));
                    own.push(u);
                }
            }
            out
        };
        let points = self.points_of(set.iter().copied());
        let moves: HashMap<u32, Vec3> = points.iter().map(|&v| (v, step(v))).collect();
        let old = self.faces.clone();
        let mut after = self.clone();
        // Without a rim the whole shell moves.
        after.draw_out(&set);
        let mut done = BTreeSet::new();
        for &f in &set {
            for (&was, &now) in old[f].iter().zip(&after.faces[f]) {
                if done.insert(now) {
                    after.vertices[now as usize] += moves[&was];
                }
            }
        }
        if self.accept(after) { d } else { 0.0 }
    }

    /// A new point on an edge, at `t` of the way from `a` to `b`.
    pub fn split_edge(&mut self, a: u32, b: u32, t: f32) -> Option<u32> {
        let new = self.vertices.len() as u32;
        let mut on = false;
        for ring in &mut self.faces {
            let n = ring.len();
            if let Some(i) = (0..n).find(|&i| edge(ring[i], ring[(i + 1) % n]) == edge(a, b)) {
                ring.insert(i + 1, new);
                on = true;
            }
        }
        on.then(|| {
            let p = self.vertices[a as usize].lerp(self.vertices[b as usize], t);
            self.vertices.push(p);
            new
        })
    }

    /// Whether the straight line between two corners of a face stays inside
    /// it.
    fn crosses(&self, face: usize, i: usize, j: usize) -> bool {
        let ring = &self.faces[face];
        let n = ring.len();
        if (i + 1) % n == j || (j + 1) % n == i || i == j {
            return false;
        }
        let (u, v) = self.basis(face);
        let flat: Vec<Vec2> = ring
            .iter()
            .map(|&k| {
                let p = self.vertices[k as usize];
                Vec2::new(p.dot(u), p.dot(v))
            })
            .collect();
        let (a, b) = (flat[i], flat[j]);
        let side = |p: Vec2, q: Vec2, r: Vec2| (q - p).perp_dot(r - p);
        let clear = (0..n).all(|k| {
            let l = (k + 1) % n;
            if [i, j].contains(&k) || [i, j].contains(&l) {
                return true;
            }
            let (c, d) = (flat[k], flat[l]);
            side(a, b, c) * side(a, b, d) > 0.0 || side(c, d, a) * side(c, d, b) > 0.0
        });
        let m = (a + b) * 0.5;
        let mut inside = false;
        for k in 0..n {
            let (c, d) = (flat[k], flat[(k + 1) % n]);
            if (c.y > m.y) != (d.y > m.y) && m.x < (d.x - c.x) * (m.y - c.y) / (d.y - c.y) + c.x {
                inside = !inside;
            }
        }
        clear && inside
    }

    /// Cuts every face between those of its corners that are in `points`.
    /// Returns the edges the cuts made.
    pub fn connect(&mut self, points: &BTreeSet<u32>) -> BTreeSet<Edge> {
        let mut made = BTreeSet::new();
        let mut f = 0;
        while f < self.faces.len() {
            let ring = &self.faces[f];
            let n = ring.len();
            let at: Vec<usize> = (0..n).filter(|&i| points.contains(&ring[i])).collect();
            let cut = (at.len() >= 2)
                .then(|| {
                    (0..at.len())
                        .map(|k| (at[k], at[(k + 1) % at.len()]))
                        .find(|&(i, j)| self.crosses(f, i, j))
                })
                .flatten();
            let Some((i, j)) = cut else {
                f += 1;
                continue;
            };
            let ring = self.faces[f].clone();
            made.insert(edge(ring[i], ring[j]));
            self.faces[f] = walk(&ring, i, j);
            self.faces.push(walk(&ring, j, i));
        }
        made
    }

    /// Cuts across the faces between `edges`, from middle to middle.
    pub fn connect_edges(&mut self, edges: &BTreeSet<Edge>) -> BTreeSet<Edge> {
        let mut after = self.clone();
        let middles: BTreeSet<u32> = edges
            .iter()
            .filter_map(|&(a, b)| after.split_edge(a, b, 0.5))
            .collect();
        let made = after.connect(&middles);
        if made.is_empty() || !self.accept(after) {
            return BTreeSet::new();
        }
        made
    }

    /// The rims of the holes, each running the way a face that closes it
    /// would.
    pub fn holes(&self) -> Vec<Vec<u32>> {
        let owner = self.edges();
        let mut next: HashMap<u32, Vec<u32>> = HashMap::new();
        let mut starts = Vec::new();
        for (a, b) in self.faces.iter().flat_map(|r| pairs(r)) {
            if !owner.contains_key(&(b, a)) {
                next.entry(b).or_default().push(a);
                starts.push(b);
            }
        }
        let mut out = Vec::new();
        for start in starts {
            let mut ring = Vec::new();
            let mut at = start;
            while let Some(to) = next.get_mut(&at).and_then(Vec::pop) {
                ring.push(at);
                at = to;
                if at == start {
                    break;
                }
            }
            if at == start && ring.len() >= 3 {
                out.push(ring);
            }
        }
        out
    }

    /// Closes the holes `points` lie on, or all of them where there are
    /// none. Returns the new faces.
    pub fn fill(&mut self, points: &BTreeSet<u32>) -> BTreeSet<usize> {
        let mut after = self.clone();
        let mut made = BTreeSet::new();
        for hole in self.holes() {
            if points.is_empty() || hole.iter().any(|v| points.contains(v)) {
                made.insert(after.faces.len());
                after.faces.push(hole);
            }
        }
        if self.accept(after) {
            made
        } else {
            BTreeSet::new()
        }
    }

    /// Brings `points` onto the plane that fits them best.
    pub fn flatten(&mut self, points: &BTreeSet<u32>) -> bool {
        if points.len() < 4 {
            return false;
        }
        let at: Vec<Vec3> = points.iter().map(|&v| self.vertices[v as usize]).collect();
        let centre = at.iter().sum::<Vec3>() / at.len() as f32;
        // Across the directions the points spread in the most.
        let far = |f: &dyn Fn(Vec3) -> f32| {
            at.iter()
                .map(|p| *p - centre)
                .max_by(|a, b| f(*a).total_cmp(&f(*b)))
                .unwrap_or_default()
        };
        let u = far(&|d| d.length_squared()).normalize_or_zero();
        let v = far(&|d| d.reject_from(u.normalize_or(Vec3::X)).length_squared())
            .reject_from(u.normalize_or(Vec3::X));
        let whole: Vec<usize> = (0..self.faces.len())
            .filter(|&f| self.faces[f].iter().all(|v| points.contains(v)))
            .collect();
        let n = whole.iter().map(|&f| self.normal(f)).sum::<Vec3>();
        let n = n.normalize_or(u.cross(v).normalize_or_zero());
        if n == Vec3::ZERO {
            return false;
        }
        let mut after = self.clone();
        for &v in points {
            let p = &mut after.vertices[v as usize];
            *p -= n * (*p - centre).dot(n);
        }
        self.accept(after)
    }

    /// The edges that carry on from one, both ways, through points where
    /// four meet.
    pub fn edge_loop(&self, a: u32, b: u32) -> BTreeSet<Edge> {
        let owner = self.edges();
        let mut around: HashMap<u32, BTreeSet<u32>> = HashMap::new();
        for (a, b) in self.faces.iter().flat_map(|r| pairs(r)) {
            around.entry(a).or_default().insert(b);
            around.entry(b).or_default().insert(a);
        }
        let sides = |a: u32, b: u32| {
            [owner.get(&(a, b)), owner.get(&(b, a))].map(|f| f.map_or(usize::MAX, |f| *f))
        };
        let mut out = BTreeSet::from([edge(a, b)]);
        for (mut from, mut at) in [(a, b), (b, a)] {
            loop {
                let Some(ends) = around.get(&at).filter(|e| e.len() == 4) else {
                    break;
                };
                let here = sides(from, at);
                let on: Vec<u32> = ends
                    .iter()
                    .copied()
                    .filter(|&c| c != from && sides(at, c).iter().all(|f| !here.contains(f)))
                    .collect();
                let [to] = on[..] else {
                    break;
                };
                if !out.insert(edge(at, to)) {
                    break;
                }
                (from, at) = (at, to);
            }
        }
        out
    }
}

/// How a mesh becomes a mass: its faces, and the group each comes from.
pub(crate) struct Traced {
    pub mass: Mass,
    pub groups: Vec<u32>,
}

/// Makes faces of a triangle mesh: corners in the same place become one
/// point, and triangles that lie flat side by side, of the same group, one
/// face.
pub(crate) fn trace(positions: &[Vec3], triangles: &[([u32; 3], u32)]) -> Traced {
    let mut mass = Mass::default();
    let mut groups = Vec::new();
    let mut welded: HashMap<[i64; 3], u32> = HashMap::new();
    let mut used: HashSet<(u32, u32)> = HashSet::new();
    for (corners, group) in triangles {
        let mut ring: Vec<u32> = corners
            .iter()
            .map(|&i| {
                let p = positions[i as usize];
                let key = p.to_array().map(|c| (f64::from(c) * 5e3).round() as i64);
                *welded.entry(key).or_insert_with(|| {
                    mass.vertices.push(p);
                    (mass.vertices.len() - 1) as u32
                })
            })
            .collect();
        let [a, b, c] = [0, 1, 2].map(|i| mass.vertices[ring[i] as usize]);
        let distinct = ring[0] != ring[1] && ring[1] != ring[2] && ring[0] != ring[2];
        if !distinct || (b - a).cross(c - a).length() < 1e-9 {
            continue;
        }
        // Where solids touch along an edge, each keeps corners of its own.
        if pairs(&ring).any(|e| used.contains(&e)) {
            for v in &mut ring {
                mass.vertices.push(mass.vertices[*v as usize]);
                *v = (mass.vertices.len() - 1) as u32;
            }
        }
        used.extend(pairs(&ring));
        mass.faces.push(ring);
        groups.push(*group);
    }
    heal(&mut mass);

    // Longest edges first: those are the diagonals of what were rectangles.
    let normals: Vec<Vec3> = (0..mass.faces.len()).map(|f| mass.normal(f)).collect();
    let owner = mass.edges();
    let mut inner: Vec<(f32, usize, usize)> = owner
        .iter()
        .filter(|((a, b), _)| a < b)
        .filter_map(|(&(a, b), &f)| {
            let g = *owner.get(&(b, a))?;
            let flat = normals[f].dot(normals[g]) > 0.99995 && groups[f] == groups[g];
            let length = mass.vertices[a as usize].distance_squared(mass.vertices[b as usize]);
            (f != g && flat).then_some((length, f.min(g), f.max(g)))
        })
        .collect();
    inner.sort_by(|x, y| y.0.total_cmp(&x.0).then((x.1, x.2).cmp(&(y.1, y.2))));
    let mut into: Vec<usize> = (0..mass.faces.len()).collect();
    fn root(into: &mut [usize], mut f: usize) -> usize {
        while into[f] != f {
            into[f] = into[into[f]];
            f = into[f];
        }
        f
    }
    for (_, f, g) in inner {
        let (f, g) = (root(&mut into, f), root(&mut into, g));
        if f == g {
            continue;
        }
        let (f, g) = (f.min(g), f.max(g));
        // Off one plane by a little at each step still adds up.
        let on = mass.vertices[mass.faces[f][0] as usize];
        let plain = mass.faces[g]
            .iter()
            .all(|&v| (mass.vertices[v as usize] - on).dot(normals[f]).abs() < 1e-3);
        if plain && mass.join(&BTreeSet::from([f, g])) {
            into[g] = f;
        }
    }
    let all: Vec<u32> = (0..mass.vertices.len() as u32).collect();
    let mut faces_at = vec![0u32; mass.vertices.len()];
    for &v in mass.faces.iter().flatten() {
        faces_at[v as usize] += 1;
    }
    mass.straighten(all.into_iter().filter(|&v| faces_at[v as usize] == 2));
    let mut kept = Vec::new();
    let mut f = 0;
    mass.faces.retain(|ring| {
        f += 1;
        if ring.len() >= 3 {
            kept.push(groups[f - 1]);
        }
        ring.len() >= 3
    });
    mass.drop_unused();
    Traced { mass, groups: kept }
}

/// Gives open edges the points of others that lie on them, so faces that
/// meet part of the way share their corners.
fn heal(mass: &mut Mass) {
    for _ in 0..4 {
        let owner = mass.edges();
        let open: Vec<(u32, u32, usize)> = owner
            .iter()
            .filter(|((a, b), _)| !owner.contains_key(&(*b, *a)))
            .map(|(&(a, b), &f)| (a, b, f))
            .collect();
        if open.is_empty() || open.len() > 6000 {
            return;
        }
        let ends: BTreeSet<u32> = open.iter().flat_map(|&(a, b, _)| [a, b]).collect();
        let mut inserts: Vec<(usize, u32, Vec<u32>)> = Vec::new();
        for (a, b, f) in open {
            let (p, q) = (mass.vertices[a as usize], mass.vertices[b as usize]);
            let d = q - p;
            let length = d.length();
            let mut on: Vec<(f32, u32)> = ends
                .iter()
                .filter(|&&v| v != a && v != b)
                .filter_map(|&v| {
                    let r = mass.vertices[v as usize] - p;
                    let t = r.dot(d) / (length * length);
                    let inside = t * length > 2e-4 && (1.0 - t) * length > 2e-4;
                    (inside && (r - d * t).length() < 2e-4 && !mass.faces[f].contains(&v))
                        .then_some((t, v))
                })
                .collect();
            if !on.is_empty() {
                on.sort_by(|x, y| x.0.total_cmp(&y.0));
                on.dedup_by(|x, y| (x.0 - y.0).abs() * length < 2e-4);
                inserts.push((f, a, on.into_iter().map(|(_, v)| v).collect()));
            }
        }
        if inserts.is_empty() {
            return;
        }
        inserts.sort();
        let mut changed = false;
        for (f, a, on) in inserts {
            let mut ring = mass.faces[f].clone();
            if let Some(i) = ring.iter().position(|&v| v == a)
                && on.iter().all(|v| !ring.contains(v))
            {
                ring.splice(i + 1..i + 1, on);
                mass.faces[f] = ring;
                changed = true;
            }
        }
        if !changed {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block() -> Mass {
        Mass::block(0, Vec3::new(2.0, 1.0, 2.0))
    }

    fn closed(m: &Mass) -> bool {
        m.sound() && m.holes().is_empty()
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

    #[test]
    fn merging_an_edge_of_a_block_makes_a_closed_wedge() {
        let mut m = block();
        // The two top points of one side.
        let top: BTreeSet<u32> = m.faces[0][..2].iter().copied().collect();
        assert!(m.merge(&top));
        assert!(closed(&m), "{m:?}");
        assert_eq!((m.vertices.len(), m.faces.len()), (7, 6));
        // All the top together: a pyramid.
        let mut m = block();
        let top = m.points_of([0]);
        assert!(m.merge(&top) && closed(&m));
        assert_eq!((m.vertices.len(), m.faces.len()), (5, 5));
        assert!((volume(&m) - 4.0 / 3.0).abs() < 1e-4);
    }

    #[test]
    fn a_shape_never_falls_into_nothing() {
        let mut m = block();
        let before = m.clone();
        let all = m.points_of(0..6);
        assert!(!m.merge(&all));
        assert!(!m.remove_faces(&(0..6).collect()));
        assert_eq!(m, before);
    }

    #[test]
    fn faces_drawn_out_together_keep_one_side_between_them() {
        let mut m = block();
        // Top and one side: they share an edge, which gets no wall.
        let side = 2;
        assert!(m.draw_out(&BTreeSet::from([0, side])));
        assert_eq!(m.faces.len(), 6 + 6);
        assert!(closed(&m));
        let points = m.points_of([0]);
        m.transform(&points, &bevy::math::Affine3A::from_translation(Vec3::Y));
        assert!(closed(&m) && volume(&m) > 4.5, "{}", volume(&m));
        // The whole skin has no rim to draw out from.
        assert!(!block().draw_out(&(0..6).collect()));
    }

    #[test]
    fn cuts_cross_faces_and_come_away_again() {
        let mut m = block();
        // Middles of the two opposite edges of the top.
        let top = m.faces[0].clone();
        let made = m.connect_edges(&BTreeSet::from([
            edge(top[0], top[1]),
            edge(top[2], top[3]),
        ]));
        assert_eq!(made.len(), 1);
        assert!(closed(&m));
        assert_eq!((m.vertices.len(), m.faces.len()), (10, 7));
        assert!((volume(&m) - 4.0).abs() < 1e-4);
        // Raised, the cut is the ridge of a roof.
        let ridge: BTreeSet<u32> = made.iter().flat_map(|&(a, b)| [a, b]).collect();
        let mut roof = m.clone();
        roof.transform(&ridge, &bevy::math::Affine3A::from_translation(Vec3::Y));
        assert!((volume(&roof) - 6.0).abs() < 1e-4);
        // Taken away, the block is as it was.
        assert!(m.remove_edges(&made));
        assert!(closed(&m));
        assert_eq!((m.vertices.len(), m.faces.len()), (8, 6));
        // Corner to corner.
        let mut m = block();
        let made = m.connect(&BTreeSet::from([top[0], top[2]]));
        assert_eq!(made.len(), 1);
        assert!(closed(&m) && m.faces.len() == 7);
        // Neighbours have nothing between them to cut.
        assert!(m.connect(&BTreeSet::from([top[0], top[1]])).is_empty());
    }

    #[test]
    fn a_corner_taken_away_leaves_a_closed_shape() {
        let mut m = block();
        let corner = m.faces[0][0];
        assert!(m.remove_points(&BTreeSet::from([corner])));
        assert!(closed(&m), "{m:?}");
        assert_eq!((m.vertices.len(), m.faces.len()), (7, 4));
    }

    #[test]
    fn a_hole_can_be_filled() {
        let mut m = block();
        assert!(m.remove_faces(&BTreeSet::from([0])));
        assert_eq!(m.holes().len(), 1);
        let new = m.fill(&BTreeSet::new());
        assert_eq!(new, BTreeSet::from([5]));
        assert!(closed(&m) && (volume(&m) - 4.0).abs() < 1e-4);
        assert!(m.fill(&BTreeSet::new()).is_empty());
    }

    #[test]
    fn flattening_levels_a_warped_face() {
        let mut m = block();
        let v = m.faces[0][0];
        m.vertices[v as usize].y += 0.4;
        let points = m.points_of([0]);
        assert!(m.flatten(&points));
        let n = m.normal(0);
        let on = m.vertices[v as usize];
        for &p in &points {
            assert!((m.vertices[p as usize] - on).dot(n).abs() < 1e-4);
        }
    }

    #[test]
    fn a_loop_runs_round_a_block_cut_across() {
        let mut m = block();
        let side = m.faces[2].clone();
        // Cut across the uprights: a ring of four edges round the middle.
        assert!(m.loop_cut(side[1], side[2], &[0.5]));
        let middle: Vec<Edge> = m
            .edges()
            .keys()
            .map(|&(a, b)| edge(a, b))
            .filter(|&(a, b)| {
                [a, b]
                    .iter()
                    .all(|&v| (m.vertices[v as usize].y - 0.5).abs() < 1e-4)
            })
            .collect();
        let (a, b) = middle[0];
        assert_eq!(m.edge_loop(a, b).len(), 4);
        // At a corner of the block three edges meet: nothing carries on.
        assert_eq!(m.edge_loop(side[0], side[1]).len(), 1);
    }

    /// Triangles of a mass, as a mesh would have them.
    fn triangles(m: &Mass) -> (Vec<Vec3>, Vec<([u32; 3], u32)>) {
        let (mesh, _) = super::super::build(m);
        let at: Vec<Vec3> = mesh
            .attribute(Mesh::ATTRIBUTE_POSITION)
            .and_then(|a| a.as_float3())
            .unwrap()
            .iter()
            .map(|p| Vec3::from(*p))
            .collect();
        let i: Vec<u32> = mesh.indices().unwrap().iter().map(|i| i as u32).collect();
        let t = i.chunks(3).map(|t| ([t[0], t[1], t[2]], 0)).collect();
        (at, t)
    }

    #[test]
    fn a_mesh_becomes_faces_again() {
        for m in [
            block(),
            Mass::prism(0, 12, 1.0, 0.0, 3.0),
            crate::stairs::Stair::default().build(0),
        ] {
            let (at, t) = triangles(&m);
            let traced = trace(&at, &t).mass;
            assert!(traced.sound());
            assert!((volume(&traced) - volume(&m)).abs() < 1e-3 * volume(&m).abs());
            assert!(
                traced.faces.len() <= m.faces.len(),
                "{}",
                traced.faces.len()
            );
        }
        let (at, t) = triangles(&block());
        let traced = trace(&at, &t).mass;
        assert!(closed(&traced));
        assert_eq!((traced.vertices.len(), traced.faces.len()), (8, 6));
    }

    #[test]
    fn a_wall_with_a_window_becomes_a_closed_shape() {
        use crate::scene::ObjectId;
        use crate::walls::Wall;
        use crate::walls::geometry::Layout;
        let mut wall = Wall {
            end: Vec2::new(4.0, 0.0),
            ..default()
        };
        let traced = |wall: Wall| {
            let data = Layout::new(&[(ObjectId(1), wall)]).mesh(0);
            let at: Vec<Vec3> = data.positions.iter().map(|p| Vec3::from(*p)).collect();
            let t: Vec<_> = data
                .indices
                .chunks(3)
                .map(|t| ([t[0], t[1], t[2]], 0))
                .collect();
            trace(&at, &t).mass
        };
        let plain = traced(wall);
        assert!(closed(&plain), "{:?}", plain.holes());
        assert_eq!(plain.faces.len(), 6);
        wall.openings.add(crate::walls::openings::Opening {
            at: 2.0,
            head: crate::walls::openings::Head::Flat,
            ..default()
        });
        let holed = traced(wall);
        assert!(closed(&holed), "{:?}", holed.holes());
        let solid = volume(&plain) - 0.9 * 1.8 * 0.2;
        assert!((volume(&holed) - solid).abs() < 1e-3);
        // The two sides in a few pieces each, not in triangles.
        assert!(holed.faces.len() <= 20, "{}", holed.faces.len());
    }
}
