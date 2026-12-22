//! Face operations on a [`Mass`]. Each keeps the solid closed and its faces
//! wound outward, and keeps the operated face's index on the new face, so
//! one face can be inset, then pushed, then tapered in a row.

use std::collections::HashMap;

use bevy::prelude::*;

use super::Mass;

/// Nothing gets thinner than this, in meters.
pub const MIN_SIZE: f32 = 0.01;

impl Mass {
    /// A prism over the plan polygon `footprint` (x, z), from 0 up to `height`.
    pub fn extruded(level: u64, footprint: &[Vec2], height: f32) -> Self {
        let mut ring = footprint.to_vec();
        // Seen from above, the top face runs clockwise in (x, z).
        if signed_area(&ring) > 0.0 {
            ring.reverse();
        }
        let n = ring.len() as u32;
        let mut vertices: Vec<Vec3> = ring.iter().map(|p| Vec3::new(p.x, 0.0, p.y)).collect();
        vertices.extend(ring.iter().map(|p| Vec3::new(p.x, height, p.y)));
        let mut faces = vec![(n..2 * n).collect::<Vec<u32>>(), (0..n).rev().collect()];
        for i in 0..n {
            let j = (i + 1) % n;
            faces.push(vec![i, j, n + j, n + i]);
        }
        Self {
            level,
            vertices,
            faces,
            design: None,
            stair: None,
            ornament: None,
        }
    }

    /// Prisms over several outlines, as one mass.
    pub fn shells(level: u64, footprints: &[Vec<Vec2>], height: f32) -> Self {
        let mut all = Self { level, ..default() };
        for footprint in footprints.iter().filter(|f| f.len() >= 3) {
            let shell = Self::extruded(level, footprint, height);
            let offset = all.vertices.len() as u32;
            all.vertices.extend(shell.vertices);
            all.faces.extend(
                shell
                    .faces
                    .into_iter()
                    .map(|f| f.into_iter().map(|v| v + offset).collect()),
            );
        }
        all
    }

    /// A box with its base centred on the origin.
    pub fn block(level: u64, size: Vec3) -> Self {
        let (x, z) = (size.x * 0.5, size.z * 0.5);
        Self::extruded(
            level,
            &[
                Vec2::new(-x, -z),
                Vec2::new(x, -z),
                Vec2::new(x, z),
                Vec2::new(-x, z),
            ],
            size.y,
        )
    }

    /// A regular prism of `sides` around the origin; the first corner lies
    /// in direction `angle` (radians, in plan).
    #[cfg(test)]
    pub fn prism(level: u64, sides: u32, radius: f32, angle: f32, height: f32) -> Self {
        let footprint: Vec<Vec2> = (0..sides.max(3))
            .map(|i| {
                let a = angle + std::f32::consts::TAU * i as f32 / sides.max(3) as f32;
                Vec2::from_angle(a) * radius
            })
            .collect();
        Self::extruded(level, &footprint, height)
    }

    fn points(&self, face: usize) -> Vec<Vec3> {
        self.faces[face]
            .iter()
            .map(|&i| self.vertices[i as usize])
            .collect()
    }

    /// Outward unit normal (Newell's method, so it holds for any polygon).
    pub fn normal(&self, face: usize) -> Vec3 {
        let Some(loop_) = self.faces.get(face) else {
            return Vec3::ZERO;
        };
        let mut n = Vec3::ZERO;
        // From a corner of its own: see `solid::newell`.
        let origin = loop_
            .first()
            .map_or(Vec3::ZERO, |&i| self.vertices[i as usize]);
        for (i, &a) in loop_.iter().enumerate() {
            let a = self.vertices[a as usize] - origin;
            let b = self.vertices[loop_[(i + 1) % loop_.len()] as usize] - origin;
            n += Vec3::new(
                (a.y - b.y) * (a.z + b.z),
                (a.z - b.z) * (a.x + b.x),
                (a.x - b.x) * (a.y + b.y),
            );
        }
        n.normalize_or_zero()
    }

    pub fn centroid(&self, face: usize) -> Vec3 {
        let points = self.points(face);
        points.iter().sum::<Vec3>() / points.len().max(1) as f32
    }

    /// Two in-plane axes of `face`; with the normal they form a right-handed
    /// frame, so a counter-clockwise loop stays counter-clockwise in them.
    pub fn basis(&self, face: usize) -> (Vec3, Vec3) {
        let n = self.normal(face);
        let u = n.any_orthonormal_vector();
        (u, n.cross(u))
    }

    /// Each directed edge and the face that owns it.
    pub(super) fn edges(&self) -> HashMap<(u32, u32), usize> {
        let mut edges = HashMap::new();
        for (f, loop_) in self.faces.iter().enumerate() {
            for (i, &a) in loop_.iter().enumerate() {
                edges.insert((a, loop_[(i + 1) % loop_.len()]), f);
            }
        }
        edges
    }

    /// Faces across each edge of `face`, in loop order.
    fn neighbours(&self, face: usize) -> Vec<Option<usize>> {
        let edges = self.edges();
        let loop_ = &self.faces[face];
        (0..loop_.len())
            .map(|i| {
                edges
                    .get(&(loop_[(i + 1) % loop_.len()], loop_[i]))
                    .copied()
            })
            .collect()
    }

    /// Pushes or pulls `face` along its normal by `distance`.
    ///
    /// A face whose neighbours all run along the normal (a box top, a
    /// pulled cap) simply moves and its sides stretch. Any other face grows
    /// a new cap joined by side faces; pushed in, it becomes a recess.
    /// Returns the distance applied after limits.
    pub fn push_pull(&mut self, face: usize, distance: f32) -> f32 {
        let n = self.normal(face);
        if n == Vec3::ZERO || distance == 0.0 {
            return 0.0;
        }
        let loop_ = self.faces[face].clone();
        let origin = self.vertices[loop_[0] as usize];
        let offset = |p: Vec3| (p - origin).dot(n);
        let neighbours = self.neighbours(face);
        if !self.sliding(face, &neighbours) {
            return self.grow(face, self.inward_limit(face, distance));
        }
        // Stop short of the far ends of the side faces, both ways, so
        // they never fold over; and never through the far side.
        let far: Vec<f32> = neighbours
            .iter()
            .flatten()
            .flat_map(|&g| self.faces[g].iter())
            .filter(|v| !loop_.contains(v))
            .map(|&v| offset(self.vertices[v as usize]))
            .collect();
        let floor = far
            .iter()
            .copied()
            .filter(|o| *o < -1e-5)
            .fold(f32::NEG_INFINITY, f32::max);
        let ceiling = far
            .iter()
            .copied()
            .filter(|o| *o > 1e-5)
            .fold(f32::INFINITY, f32::min);
        let mut d = self.inward_limit(face, distance);
        if floor.is_finite() {
            d = d.max(floor + MIN_SIZE);
        }
        if ceiling.is_finite() {
            d = d.min(ceiling - MIN_SIZE);
        }
        for &v in &loop_ {
            self.vertices[v as usize] += n * d;
        }
        d
    }

    /// Extrudes `face`: always a new part, joined by side faces, even where
    /// push/pull would only move the face. Only a face with neighbours
    /// that could slide (a free face) refuses to go inward.
    pub fn extrude(&mut self, face: usize, distance: f32) -> f32 {
        if self.normal(face) == Vec3::ZERO || distance == 0.0 {
            return 0.0;
        }
        let neighbours = self.neighbours(face);
        let d = if self.sliding(face, &neighbours) {
            distance.max(0.0)
        } else {
            self.inward_limit(face, distance)
        };
        self.grow(face, d)
    }

    /// Whether every neighbour of `face` runs along its normal, so the face
    /// can move without bending them.
    fn sliding(&self, face: usize, neighbours: &[Option<usize>]) -> bool {
        let n = self.normal(face);
        neighbours
            .iter()
            .all(|g| g.is_some_and(|g| self.normal(g).dot(n).abs() < 1e-3))
    }

    /// `distance`, or less inward, so the face stays inside the solid.
    fn inward_limit(&self, face: usize, distance: f32) -> f32 {
        if distance >= 0.0 {
            return distance;
        }
        let n = self.normal(face);
        let origin = self.vertices[self.faces[face][0] as usize];
        // A compound mass may contain a shallow trim in front of a much
        // deeper body. Only the connected shell limits an inward move.
        let mut links = vec![Vec::new(); self.vertices.len()];
        for polygon in &self.faces {
            for (&a, &b) in polygon.iter().zip(polygon.iter().cycle().skip(1)) {
                links[a as usize].push(b);
            }
        }
        let mut seen = vec![false; self.vertices.len()];
        let mut stack = vec![self.faces[face][0]];
        let mut deepest = 0.0f32;
        while let Some(i) = stack.pop() {
            let k = i as usize;
            if seen[k] {
                continue;
            }
            seen[k] = true;
            deepest = deepest.min((self.vertices[k] - origin).dot(n));
            stack.extend(links[k].iter().copied());
        }
        distance.max(deepest + MIN_SIZE).min(0.0)
    }

    /// Replaces `face` with a copy moved `d` along its normal, joined to
    /// the old loop by side faces.
    fn grow(&mut self, face: usize, d: f32) -> f32 {
        if d == 0.0 {
            return 0.0;
        }
        let n = self.normal(face);
        let loop_ = self.faces[face].clone();
        let start = self.vertices.len() as u32;
        for &v in &loop_ {
            let p = self.vertices[v as usize] + n * d;
            self.vertices.push(p);
        }
        let k = loop_.len();
        let cap: Vec<u32> = (0..k as u32).map(|i| start + i).collect();
        for i in 0..k {
            let j = (i + 1) % k;
            self.faces.push(vec![loop_[i], loop_[j], cap[j], cap[i]]);
        }
        self.faces[face] = cap;
        d
    }

    /// The loop of `face` moved inward by `amount` (meters), corner by corner.
    fn inset_ring(&self, face: usize, amount: f32) -> Vec<Vec3> {
        let n = self.normal(face);
        let points = self.points(face);
        let k = points.len();
        (0..k)
            .map(|i| {
                let (prev, here, next) = (points[(i + k - 1) % k], points[i], points[(i + 1) % k]);
                let a = n.cross((here - prev).normalize_or_zero());
                let b = n.cross((next - here).normalize_or_zero());
                let denominator = 1.0 + a.dot(b);
                let mitre = if denominator > 1e-3 {
                    (a + b) / denominator
                } else {
                    a
                };
                here + mitre * amount
            })
            .collect()
    }

    /// Whether a ring keeps every edge of the face it came from.
    fn ring_holds(&self, face: usize, ring: &[Vec3]) -> bool {
        let points = self.points(face);
        let k = points.len();
        (0..k).all(|i| {
            let j = (i + 1) % k;
            let inner = ring[j] - ring[i];
            let outer = (points[j] - points[i]).normalize_or_zero();
            inner.dot(outer) > MIN_SIZE
        })
    }

    /// Measure the offset in world metres even after nonuniform scaling.
    pub fn inset_world(&mut self, face: usize, amount: f32, world: &GlobalTransform) -> f32 {
        let basis = world.affine().matrix3;
        if basis.determinant().abs() < 1e-9 || !amount.is_finite() {
            return 0.;
        }
        let Some(ring) = self.faces.get(face) else {
            return 0.;
        };
        let mut patch = Self {
            vertices: ring
                .iter()
                .map(|&i| Vec3::from(basis * self.vertices[i as usize]))
                .collect(),
            faces: vec![(0..ring.len() as u32).collect()],
            ..default()
        };
        let applied = patch.inset(0, amount);
        if applied == 0. {
            return 0.;
        }
        let inv = basis.inverse();
        let points = patch.faces[0]
            .iter()
            .map(|&i| Vec3::from(inv * patch.vertices[i as usize]))
            .collect();
        self.install_ring(face, points);
        applied
    }

    /// Insets `face` by `amount`: a smaller copy inside it, joined by a
    /// ring of faces in the same plane. Returns the amount applied, which
    /// stops before the face would turn inside out.
    pub fn inset(&mut self, face: usize, amount: f32) -> f32 {
        if amount <= 0.0 || self.normal(face) == Vec3::ZERO {
            return 0.0;
        }
        let mut t = amount;
        if !self.ring_holds(face, &self.inset_ring(face, t)) {
            let (mut lo, mut hi) = (0.0, amount);
            for _ in 0..24 {
                let mid = (lo + hi) * 0.5;
                if self.ring_holds(face, &self.inset_ring(face, mid)) {
                    lo = mid;
                } else {
                    hi = mid;
                }
            }
            t = lo;
        }
        if t < 1e-4 {
            return 0.0;
        }
        let ring = self.inset_ring(face, t);
        self.install_ring(face, ring);
        t
    }
    fn install_ring(&mut self, face: usize, ring: Vec<Vec3>) {
        let loop_ = self.faces[face].clone();
        let start = self.vertices.len() as u32;
        self.vertices.extend(ring);
        let k = loop_.len();
        let inner: Vec<u32> = (0..k as u32).map(|i| start + i).collect();
        for i in 0..k {
            let j = (i + 1) % k;
            self.faces
                .push(vec![loop_[i], loop_[j], inner[j], inner[i]]);
        }
        self.faces[face] = inner;
    }

    /// Scales `face` about its centre by `factor`, in its own plane: a
    /// tapered tower, a hipped top or, near zero, a spire.
    pub fn taper(&mut self, face: usize, factor: f32) -> f32 {
        if self.normal(face) == Vec3::ZERO {
            return 1.0;
        }
        let factor = factor.clamp(0.02, 10.0);
        let centre = self.centroid(face);
        for v in self.faces[face].clone() {
            let p = &mut self.vertices[v as usize];
            *p = centre + (*p - centre) * factor;
        }
        factor
    }

    /// Split a rectangular face, inserting the same boundary vertices into
    /// adjacent polygons so picking, further extrusions and export stay closed.
    pub fn divide(&mut self, face: usize, cols: usize, rows: usize) -> Option<Vec<usize>> {
        if !(1..=32).contains(&cols) || !(1..=32).contains(&rows) || cols * rows == 1 {
            return None;
        }
        let mut ids: [u32; 4] = self.faces.get(face)?.as_slice().try_into().ok()?;
        let at = |i: u32| self.vertices[i as usize];
        if (at(ids[1]) - at(ids[0])).normalize_or_zero().y.abs()
            > (at(ids[3]) - at(ids[0])).normalize_or_zero().y.abs()
        {
            ids.rotate_left(1);
        }
        if at(ids[3]).y < at(ids[0]).y {
            ids.rotate_left(2);
        }
        let [a, b, c, d] = ids.map(at);
        let (u, v) = (b - a, d - a);
        if (c - b - v).length() > 1e-4
            || u.length() < MIN_SIZE * cols as f32
            || v.length() < MIN_SIZE * rows as f32
            || u.normalize().dot(v.normalize()).abs() > 1e-4
        {
            return None;
        }
        let mut grid = vec![vec![0; cols + 1]; rows + 1];
        for (j, row) in grid.iter_mut().enumerate() {
            for (i, cell) in row.iter_mut().enumerate() {
                *cell = if i == 0 && j == 0 {
                    ids[0]
                } else if i == cols && j == 0 {
                    ids[1]
                } else if i == cols && j == rows {
                    ids[2]
                } else if i == 0 && j == rows {
                    ids[3]
                } else {
                    self.vertices
                        .push(a + u * (i as f32 / cols as f32) + v * (j as f32 / rows as f32));
                    (self.vertices.len() - 1) as u32
                };
            }
        }
        let sides = [
            grid[0].clone(),
            grid.iter().map(|r| r[cols]).collect(),
            grid[rows].iter().rev().copied().collect(),
            grid.iter().rev().map(|r| r[0]).collect(),
        ];
        for side in sides {
            if side.len() == 2 {
                continue;
            }
            for ring in &mut self.faces {
                if let Some(k) = (0..ring.len()).find(|&k| {
                    ring[k] == side[side.len() - 1] && ring[(k + 1) % ring.len()] == side[0]
                }) {
                    ring.splice(k + 1..k + 1, side[1..side.len() - 1].iter().rev().copied());
                    break;
                }
            }
        }
        let mut result = vec![];
        for pair in grid.windows(2) {
            for i in 0..cols {
                let cell = vec![pair[0][i], pair[0][i + 1], pair[1][i + 1], pair[1][i]];
                if result.is_empty() {
                    self.faces[face] = cell;
                    result.push(face);
                } else {
                    result.push(self.faces.len());
                    self.faces.push(cell);
                }
            }
        }
        Some(result)
    }

    /// Edges as vertex pairs, each once.
    pub fn edge_list(&self) -> Vec<(u32, u32)> {
        let mut out: Vec<(u32, u32)> = self
            .faces
            .iter()
            .flat_map(|loop_| {
                (0..loop_.len()).map(move |i| {
                    let (a, b) = (loop_[i], loop_[(i + 1) % loop_.len()]);
                    (a.min(b), a.max(b))
                })
            })
            .collect();
        out.sort_unstable();
        out.dedup();
        out
    }
}

fn signed_area(points: &[Vec2]) -> f32 {
    let mut area = 0.0;
    for (i, a) in points.iter().enumerate() {
        area += a.perp_dot(points[(i + 1) % points.len()]);
    }
    area * 0.5
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every edge has exactly one opposite edge: the solid is closed and
    /// consistently wound.
    fn closed(mass: &Mass) -> bool {
        let edges = mass.edges();
        let count: usize = mass.faces.iter().map(Vec::len).sum();
        edges.len() == count && edges.keys().all(|(a, b)| edges.contains_key(&(*b, *a)))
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

    fn top(mass: &Mass) -> usize {
        (0..mass.faces.len())
            .find(|&f| mass.normal(f).y > 0.99)
            .unwrap()
    }

    #[test]
    fn block_is_closed_and_faces_outward() {
        let mass = Mass::block(0, Vec3::new(2.0, 3.0, 4.0));
        assert!(closed(&mass));
        assert!((volume(&mass) - 24.0).abs() < 1e-4);
        assert_eq!(mass.faces.len(), 6);
    }

    #[test]
    fn pulling_a_top_moves_it() {
        let mut mass = Mass::block(0, Vec3::ONE);
        let top = top(&mass);
        assert_eq!(mass.push_pull(top, 2.0), 2.0);
        assert_eq!(mass.faces.len(), 6);
        assert!((volume(&mass) - 3.0).abs() < 1e-4);
        // Pushed down, it stops short of the bottom.
        let applied = mass.push_pull(top, -10.0);
        assert!((applied + 3.0 - MIN_SIZE).abs() < 1e-4);
        assert!(closed(&mass));
    }

    #[test]
    fn inset_then_push_makes_a_recess_and_a_bay() {
        let mut mass = Mass::block(0, Vec3::new(4.0, 4.0, 4.0));
        let side = (0..mass.faces.len())
            .find(|&f| mass.normal(f).x > 0.99)
            .unwrap();
        assert_eq!(mass.inset(side, 0.5), 0.5);
        assert!(closed(&mass));
        assert_eq!(mass.faces.len(), 10);
        assert!((volume(&mass) - 64.0).abs() < 1e-3);
        mass.push_pull(side, -0.25);
        assert!(closed(&mass));
        assert!((volume(&mass) - (64.0 - 9.0 * 0.25)).abs() < 1e-3);
        // The recess floor slides: never back past the wall face, never
        // through the back of the block.
        let mut out = mass.clone();
        assert!((out.push_pull(side, 1.0) - (0.25 - MIN_SIZE)).abs() < 1e-4);
        let mut deep = mass.clone();
        deep.push_pull(side, -10.0);
        assert!(closed(&deep));
        assert!(volume(&deep) > 0.0);
        let cap = deep.centroid(side);
        assert!(cap.x > -2.0 && cap.x < 2.0);
        // Inset then pulled out: a bay.
        let mut bay = Mass::block(0, Vec3::new(4.0, 4.0, 4.0));
        bay.inset(side, 0.5);
        bay.push_pull(side, 1.0);
        assert!(closed(&bay));
        assert!((volume(&bay) - (64.0 + 9.0)).abs() < 1e-3);
    }

    #[test]
    fn extrude_grows_a_new_part_even_from_a_free_face() {
        let mut mass = Mass::block(0, Vec3::new(2.0, 2.0, 2.0));
        let top = top(&mass);
        assert_eq!(mass.extrude(top, 3.0), 3.0);
        assert_eq!(mass.faces.len(), 10);
        assert!(closed(&mass));
        assert!((volume(&mass) - 20.0).abs() < 1e-3);
        // The new cap is free: tapering it makes a spire on the tower.
        mass.taper(top, 0.02);
        assert!(closed(&mass));
        // A free face refuses to extrude inward.
        let mut flat = Mass::block(0, Vec3::ONE);
        assert_eq!(flat.extrude(top, -0.5), 0.0);
    }

    #[test]
    fn recess_cannot_cross_an_independent_thin_shell() {
        let mut m = Mass::shells(
            0,
            &[
                vec![
                    Vec2::ZERO,
                    Vec2::new(2., 0.),
                    Vec2::new(2., 0.12),
                    Vec2::new(0., 0.12),
                ],
                vec![
                    Vec2::new(0., -4.),
                    Vec2::new(2., -4.),
                    Vec2::new(2., -1.),
                    Vec2::new(0., -1.),
                ],
            ],
            2.,
        );
        let face = (0..6).find(|&i| m.normal(i) == Vec3::Z).unwrap();
        m.inset(face, 0.12);
        assert!((m.push_pull(face, -1.) + 0.11).abs() < 0.00001);
        assert!(closed(&m));
    }
    #[test]
    fn inset_measures_world_metres_on_scaled_faces() {
        let mut m = Mass::block(0, Vec3::splat(2.));
        let transform = GlobalTransform::from(Transform::from_scale(Vec3::new(3., 2., 1.)));
        assert_eq!(m.inset_world(0, 0.25, &transform), 0.25);
        for p in m.points(0) {
            let v = transform.transform_point(p);
            assert!((v.x.abs() - 2.75).abs() < 1e-5 && (v.z.abs() - 0.75).abs() < 1e-5);
        }
        assert!(closed(&m));
    }
    #[test]
    fn divided_panels_have_matching_edges_after_recesses() {
        let mut m = Mass::block(0, Vec3::new(6., 6., 3.));
        let f = (0..6).find(|&f| m.normal(f) == Vec3::Z).unwrap();
        let cells = m.divide(f, 3, 2).unwrap();
        assert_eq!(cells.len(), 6);
        for cell in cells {
            m.inset(cell, 0.4);
            m.push_pull(cell, -0.18);
        }
        assert!(closed(&m));
        assert!((volume(&m) - (108. - 6. * 1.2 * 2.2 * 0.18)).abs() < 0.001);
    }
    #[test]
    fn inset_stops_before_turning_inside_out() {
        let mut mass = Mass::block(0, Vec3::new(2.0, 1.0, 2.0));
        let top = top(&mass);
        let applied = mass.inset(top, 5.0);
        assert!(applied < 1.0 && applied > 0.9);
        assert!(closed(&mass));
    }

    #[test]
    fn prism_and_taper() {
        let mut mass = Mass::prism(0, 8, 2.0, 0.0, 3.0);
        assert!(closed(&mass));
        assert_eq!(mass.faces.len(), 10);
        // A side of an octagon is not free to slide: pulling grows a bay.
        let side = (0..mass.faces.len())
            .find(|&f| mass.normal(f).y.abs() < 0.1)
            .unwrap();
        mass.push_pull(side, 0.5);
        assert_eq!(mass.faces.len(), 14);
        assert!(closed(&mass));
        let top = top(&mass);
        let full = volume(&mass);
        mass.taper(top, 0.5);
        assert!(closed(&mass));
        assert!(volume(&mass) > 0.0 && volume(&mass) < full);
    }
}
