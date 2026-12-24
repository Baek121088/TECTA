//! Parametric face edits on a wall. Rebuild the same ordered quad cage from
//! the live junction trims, then replay distances and cut ratios. A curved
//! wall is edited straightened and bent after that. Only the recipe belongs
//! to history. The wall keeps its ID and centre line.

use super::{Mass, MassOp, bend::Bend, walls::WallPart};
use crate::walls::{
    Wall,
    geometry::{Layout, MeshData},
};
use bevy::prelude::*;

#[derive(Component, Clone, Debug, Default, PartialEq)]
pub struct WallPanels(pub Vec<PanelEdit>);

#[derive(Clone, Debug, PartialEq)]
pub enum PanelEdit {
    Inset(usize, f32),
    Push(usize, f32),
    Extrude(usize, f32),
    Cut(u32, u32, Vec<f32>),
    /// Faces drawn out as one, along the wall's ends that the second list
    /// tells.
    Together(Vec<usize>, Vec<usize>, f32),
}

impl PanelEdit {
    pub fn face(op: MassOp, face: usize, amount: f32) -> Option<Self> {
        match op {
            MassOp::Inset => Some(Self::Inset(face, amount)),
            MassOp::PushPull => Some(Self::Push(face, amount)),
            MassOp::Extrude => Some(Self::Extrude(face, amount)),
            _ => None,
        }
    }

    pub fn apply(&self, solid: &mut Mass) -> f32 {
        match self {
            Self::Inset(f, d) => solid.inset(*f, *d),
            Self::Push(f, d) => solid.push_pull(*f, *d),
            Self::Extrude(f, d) => solid.extrude(*f, *d),
            Self::Together(faces, ends, d) => solid.draw_together(faces, ends, *d),
            Self::Cut(a, b, cuts) => {
                // Reject the entire operation if the mass cutter would
                // silently drop a fraction and shift later face indices.
                if cuts.iter().all(|&t| t > 1e-3 && t < 1.0 - 1e-3) && solid.loop_cut(*a, *b, cuts)
                {
                    1.
                } else {
                    0.
                }
            }
        }
    }
}

/// Derived pick data. Covered caps participate in edge loops but never
/// contribute triangles, including after subdivision.
#[derive(Component)]
pub struct WallSurface {
    /// The cage: in the world, or of a curved wall straightened. Only
    /// [`Self::at`] and its like tell where that is.
    pub solid: Mass,
    bend: Option<Bend>,
    pub triangles: Vec<u32>,
    pub edges: Vec<(u32, u32)>,
    pub split: Vec<bool>,
    hidden: Vec<bool>,
    /// The face of the plain wall that each face is a part of.
    origin: Vec<u8>,
    seams: Vec<(u32, u32)>,
    /// How the faces of the solid are numbered.
    pub topology: u64,
}

impl WallSurface {
    /// Whether a face is a cap hidden inside a junction.
    pub(crate) fn covered(&self, face: usize) -> bool {
        self.hidden.get(face).is_none_or(|&h| h)
    }

    /// Where a vertex of the cage is.
    pub fn at(&self, v: u32) -> Vec3 {
        let p = self.solid.vertices[v as usize];
        self.bend.as_ref().map_or(p, |b| b.place(p))
    }

    /// The edge between two vertices, along the curve of the wall.
    pub fn line(&self, a: u32, b: u32) -> Vec<Vec3> {
        let [p, q] = [a, b].map(|v| self.solid.vertices[v as usize]);
        self.between(p, q)
    }

    fn between(&self, p: Vec3, q: Vec3) -> Vec<Vec3> {
        self.bend.as_ref().map_or(vec![p, q], |b| b.line(p, q))
    }

    /// The outline of a face.
    pub fn outline(&self, face: usize) -> Vec<Vec3> {
        let Some(ring) = self.solid.faces.get(face) else {
            return Vec::new();
        };
        (0..ring.len())
            .flat_map(|i| {
                let mut line = self.line(ring[i], ring[(i + 1) % ring.len()]);
                line.pop();
                line
            })
            .collect()
    }

    /// A point of the wall on the cage.
    pub fn flat(&self, p: Vec3) -> Vec3 {
        self.bend.as_ref().map_or(p, |b| b.flat(p))
    }

    /// The direction a face looks at a point of it.
    pub fn outward(&self, face: usize, at: Vec3) -> Vec3 {
        let n = self.solid.normal(face);
        self.bend
            .as_ref()
            .map_or(n, |b| b.turn(b.flat(at), n).normalize_or(n))
    }

    /// The cage with its vertices where they are.
    pub fn shown(&self) -> Mass {
        let mut mass = self.solid.clone();
        if let Some(bend) = &self.bend {
            for p in &mut mass.vertices {
                *p = bend.place(*p);
            }
        }
        mass
    }

    /// The faces that are parts of the wall's two ends.
    pub fn end_faces(&self) -> Vec<usize> {
        (0..self.origin.len())
            .filter(|&f| matches!(self.part(f), WallPart::Start | WallPart::End))
            .collect()
    }

    /// The part of the wall a face belongs to.
    pub fn part(&self, face: usize) -> WallPart {
        match self.origin.get(face) {
            Some(1) => WallPart::Top,
            Some(2) => WallPart::Start,
            Some(3) => WallPart::Left,
            Some(4) => WallPart::End,
            Some(5) => WallPart::Right,
            _ => WallPart::Bottom,
        }
    }

    pub fn generate(
        layout: &Layout,
        index: usize,
        wall: &Wall,
        data: &MeshData,
        recipe: Option<&WallPanels>,
    ) -> Option<(Self, Option<Mesh>)> {
        if !layout.cuts(index).is_empty() || wall.bevel.0.iter().any(|b| b.enabled) {
            return None;
        }
        // Layout orders corners start-right, start-left, end-left, end-right.
        let pieces = layout.footprints(index);
        let (footprint, bend) = match pieces.as_slice() {
            [piece] if piece.points.len() == 4 => (piece.points.clone(), None),
            [_, _, ..] => {
                let bend = Bend::new(&pieces, wall.thickness)?;
                (bend.footprint().to_vec(), Some(bend))
            }
            _ => return None,
        };
        let mut solid = Mass::extruded(wall.level, &footprint, wall.height);
        for p in &mut solid.vertices {
            p.y += wall.elevation;
        }
        // Match only complete planes of the original wall. A partial cap,
        // a trimmed T face or another cut must retain the original mesh.
        let mut triangles = Vec::new();
        let mut counts = [0; 6];
        if let Some(bend) = &bend {
            (triangles, counts) = whole_faces(bend, &solid, data)?;
        }
        let straight = if bend.is_none() {
            &data.indices[..]
        } else {
            &[]
        };
        for tri in straight.as_chunks::<3>().0 {
            let f = solid.faces.iter().position(|face| {
                tri.iter().all(|&i| {
                    let p = Vec3::from(data.positions[i as usize]);
                    face.iter()
                        .any(|&v| solid.vertices[v as usize].distance_squared(p) < 1e-8)
                })
            })?;
            counts[f] += 1;
            triangles.push(f as u32);
        }
        if counts.iter().any(|&n| n != 0 && n != 2) || [0, 1, 3, 5].iter().any(|&f| counts[f] != 2)
        {
            return None;
        }
        let mut surface = Self {
            solid,
            bend,
            triangles,
            edges: vec![],
            split: vec![false; 6],
            origin: (0..6).collect(),
            hidden: counts.map(|n| n == 0).to_vec(),
            seams: vec![],
            topology: 0,
        };
        let hidden = &mut surface.hidden;
        let ops = recipe.map_or(&[][..], |r| r.0.as_slice());
        for op in ops {
            // Preserve the parent face of each new strip in loop_cut order.
            let parents = match op {
                PanelEdit::Cut(a, b, cuts) => {
                    let ring = surface.solid.edge_ring(*a, *b)?;
                    for &f in &ring.faces {
                        surface.split[f] = true;
                    }
                    ring.faces
                        .into_iter()
                        .flat_map(|f| std::iter::repeat_n(f, cuts.len()))
                        .collect::<Vec<_>>()
                }
                PanelEdit::Inset(f, _) | PanelEdit::Push(f, _) | PanelEdit::Extrude(f, _) => {
                    if *hidden.get(*f)? {
                        return None;
                    }
                    surface.split[*f] = true;
                    vec![*f; surface.solid.faces[*f].len()]
                }
                PanelEdit::Together(faces, ..) => {
                    for &f in faces {
                        if *hidden.get(f)? {
                            return None;
                        }
                        surface.split[f] = true;
                    }
                    Vec::new()
                }
            };
            if op.apply(&mut surface.solid) == 0. {
                return None;
            }
            let added = surface.solid.faces.len() - hidden.len();
            // The sides of what was drawn out are new.
            let parents = match op {
                PanelEdit::Together(faces, ..) => vec![*faces.first()?; added],
                _ => parents,
            };
            if added != 0 && added != parents.len() {
                return None;
            }
            for parent in parents.into_iter().take(added) {
                hidden.push(hidden[parent]);
                surface.split.push(true);
                surface.origin.push(surface.origin[parent]);
            }
        }
        // Only edges between a hidden junction cap and a visible face
        // are seams. A subdivision inside a covered cap is not a seam.
        if hidden.contains(&true) {
            let edges = surface.solid.edges();
            for (&(a, b), &face) in &edges {
                if hidden[face] && edges.get(&(b, a)).is_some_and(|&f| !hidden[f]) {
                    surface.seams.push((a, b));
                }
            }
        }
        surface.topology = crate::paint::topology(&surface.solid.faces);
        if ops.is_empty() {
            return Some((surface, None));
        }
        let mut visible = surface.solid.clone();
        for (face, covered) in visible.faces.iter_mut().zip(hidden.iter().copied()) {
            if covered {
                face.clear();
            }
        }
        let (mut mesh, parts) = super::build(&visible);
        surface.edges = parts.edges;
        surface.triangles = parts.faces;
        if let Some(bend) = &surface.bend {
            (mesh, surface.triangles) = bend.mesh(&mesh, &surface.triangles)?;
        }
        Some((surface, Some(mesh)))
    }
}

/// The face of the straightened cage each triangle of a curved wall is on,
/// and two for every face that is there as a whole. None when a junction
/// has taken a part of one.
fn whole_faces(bend: &Bend, solid: &Mass, data: &MeshData) -> Option<(Vec<u32>, [i32; 6])> {
    let planes: Vec<(Vec3, Vec3)> = (0..6)
        .map(|f| (solid.normal(f), solid.vertices[solid.faces[f][0] as usize]))
        .collect();
    let area = |p: [Vec3; 3]| (p[1] - p[0]).cross(p[2] - p[0]).length() * 0.5;
    let mut covered = [0.0f32; 6];
    let mut triangles = Vec::with_capacity(data.indices.len() / 3);
    let points: Vec<Vec3> = data
        .positions
        .iter()
        .map(|p| bend.flat(Vec3::from(*p)))
        .collect();
    for tri in data.indices.as_chunks::<3>().0 {
        let p = tri.map(|i| points[i as usize]);
        let f = planes
            .iter()
            .position(|(n, o)| p.iter().all(|p| (*p - *o).dot(*n).abs() < 2e-3))?;
        covered[f] += area(p);
        triangles.push(f as u32);
    }
    let mut counts = [0; 6];
    for (f, count) in counts.iter_mut().enumerate() {
        let ring = &solid.faces[f];
        let p = |i: usize| solid.vertices[ring[i] as usize];
        let whole = area([p(0), p(1), p(2)]) + area([p(0), p(2), p(3)]);
        let part = covered[f] / whole.max(1e-6);
        *count = if part < 1e-3 {
            0
        } else if (part - 1.0).abs() < 0.01 {
            2
        } else {
            1
        };
    }
    Some((triangles, counts))
}

/// One directed edge per wall. Preserve endpoint order across the mitre so
/// an off-centre cut keeps the same height even on a reversed wall.
pub(crate) struct WallLoop {
    pub targets: Vec<(Entity, u32, u32)>,
    pub lines: Vec<[Vec3; 2]>,
}

pub(crate) fn trace(
    start: Entity,
    a: u32,
    b: u32,
    cuts: &[f32],
    surfaces: &[(Entity, &WallSurface)],
) -> Option<WallLoop> {
    let mut plan = WallLoop {
        targets: vec![],
        lines: vec![],
    };
    let mut queue = vec![(start, a, b)];
    let mut visited = std::collections::HashSet::new();
    while let Some((entity, a, b)) = queue.pop() {
        if !visited.insert(entity) {
            continue;
        }
        let (_, s) = surfaces.iter().find(|(id, _)| *id == entity)?;
        let m = &s.solid;
        let ring = m.edge_ring(a, b)?;
        plan.targets.push((entity, a, b));
        let point =
            |(u, v): (u32, u32), t: f32| m.vertices[u as usize].lerp(m.vertices[v as usize], t);
        let mut draw = |p: Vec3, q: Vec3| {
            plan.lines
                .extend(s.between(p, q).windows(2).map(|w| [w[0], w[1]]));
        };
        for (k, &f) in ring.faces.iter().enumerate() {
            if s.hidden[f] {
                continue;
            }
            let next = (k + 1) % ring.edges.len();
            for &t in cuts {
                draw(point(ring.edges[k], t), point(ring.edges[next], t));
            }
        }
        for &(u, v) in &ring.edges {
            if !s.seams.contains(&(u, v)) && !s.seams.contains(&(v, u)) {
                continue;
            }
            let (p, q) = (s.at(u), s.at(v));
            let mut neighbour = None;
            for &(id, other) in surfaces {
                if id == entity || other.solid.level != m.level {
                    continue;
                }
                for &(x, y) in &other.seams {
                    let (r, t) = (other.at(x), other.at(y));
                    let close = |a: Vec3, b: Vec3| a.distance_squared(b) < 1e-8;
                    let edge = if close(p, r) && close(q, t) {
                        (id, x, y)
                    } else if close(p, t) && close(q, r) {
                        (id, y, x)
                    } else {
                        continue;
                    };
                    // Do not choose an arbitrary branch at a non-manifold seam.
                    if neighbour.replace(edge).is_some() {
                        return None;
                    }
                }
            }
            if let Some(edge) = neighbour {
                queue.push(edge);
            }
        }
    }
    Some(plan)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::ObjectId;

    fn wall() -> Wall {
        Wall {
            end: Vec2::X * 6.,
            elevation: 2.,
            ..default()
        }
    }

    fn generate(w: Wall, ops: Vec<PanelEdit>) -> WallSurface {
        let layout = Layout::new(&[(ObjectId(1), w)]);
        let (surface, mesh) = WallSurface::generate(
            &layout,
            0,
            &w,
            &layout.mesh(0),
            Some(&WallPanels(ops.clone())),
        )
        .unwrap();
        assert_eq!(mesh.is_some(), !ops.is_empty());
        let edges = surface.solid.edges();
        assert!(edges.keys().all(|(a, b)| edges.contains_key(&(*b, *a))));
        assert_eq!(
            edges.len(),
            surface.solid.faces.iter().map(Vec::len).sum::<usize>()
        );
        for f in 0..surface.solid.faces.len() {
            assert!(surface.triangles.contains(&(f as u32)));
        }
        surface
    }

    #[test]
    fn ordinary_wall_inset_then_recess_and_resize() {
        let w = wall();
        let base = generate(w, vec![]);
        assert_eq!(base.triangles.len(), 12);
        assert_eq!(base.solid.normal(3), Vec3::Z);
        let ops = vec![PanelEdit::Inset(3, 0.25), PanelEdit::Push(3, -0.08)];
        let panel = generate(w, ops.clone());
        assert_eq!(panel.solid.faces.len(), 14);
        assert!((panel.solid.centroid(3) - Vec3::new(3., 3.5, 0.02)).length() < 1e-5);
        let w = Wall {
            start: Vec2::new(1., 1.),
            end: Vec2::new(1., 9.),
            height: 4.,
            ..w
        };
        let changed = generate(w, ops);
        assert!((changed.solid.centroid(3) - Vec3::new(0.98, 4., 5.)).length() < 1e-5);
        for &i in &changed.solid.faces[3] {
            let p = changed.solid.vertices[i as usize];
            assert!(((p.z - 5.).abs() - 3.75).abs() < 1e-4);
            assert!(((p.y - 4.).abs() - 1.75).abs() < 1e-4);
        }
    }

    #[test]
    fn wall_loop_crosses_all_four_faces_and_panels_stay_editable() {
        let w = wall();
        let cut = PanelEdit::Cut(1, 2, vec![0.25, 0.75]);
        let surface = generate(w, vec![cut.clone()]);
        assert_eq!(surface.solid.faces.len(), 14);
        assert_eq!(surface.split.iter().filter(|&&s| s).count(), 12);
        assert!(!surface.split[2] && !surface.split[4]);
        let m = &surface.solid;
        let f = (0..m.faces.len())
            .find(|&f| m.normal(f).z > 0.99 && (m.centroid(f).x - 3.).abs() < 0.01)
            .unwrap();
        let panel = generate(
            w,
            vec![cut, PanelEdit::Inset(f, 0.2), PanelEdit::Extrude(f, 0.4)],
        );
        assert!((panel.solid.centroid(f).z - 0.5).abs() < 1e-5);
        assert_eq!(panel.solid.faces.len(), 22);
        let horizontal = generate(w, vec![PanelEdit::Cut(1, 5, vec![0.5])]);
        assert_eq!(horizontal.solid.faces.len(), 10);
        assert!(!horizontal.split[0] && !horizontal.split[1]);
    }

    #[test]
    fn joined_wall_does_not_restore_internal_faces() {
        let w = wall();
        let other = Wall {
            start: w.end,
            end: w.end + Vec2::Y * 4.,
            ..w
        };
        let layout = Layout::new(&[(ObjectId(1), w), (ObjectId(2), other)]);
        let edits = WallPanels(vec![PanelEdit::Cut(1, 5, vec![0.5])]);
        let (s, _) = WallSurface::generate(&layout, 0, &w, &layout.mesh(0), Some(&edits)).unwrap();
        assert_eq!(s.triangles.len(), 16);
        assert!(!s.triangles.contains(&4));
        assert_eq!(generate(w, edits.0).triangles.len(), 20);
    }

    #[test]
    fn quad_loop_crosses_reversed_walls_once_and_stops_at_free_ends() {
        let points = [Vec2::ZERO, Vec2::X * 6., Vec2::new(6., 4.), Vec2::Y * 4.];
        let mut walls = Vec::new();
        for i in 0..4 {
            let (mut start, mut end) = (points[i], points[(i + 1) % 4]);
            if i % 2 == 1 {
                std::mem::swap(&mut start, &mut end);
            }
            walls.push((
                ObjectId(i as u64),
                Wall {
                    start,
                    end,
                    ..wall()
                },
            ));
        }
        walls.push((
            ObjectId(5),
            Wall {
                start: Vec2::splat(9.),
                end: Vec2::splat(12.),
                ..wall()
            },
        ));
        let layout = Layout::new(&walls);
        let mut world = World::new();
        let items: Vec<_> = walls
            .iter()
            .enumerate()
            .map(|(k, (_, w))| {
                let (surface, _) =
                    WallSurface::generate(&layout, k, w, &layout.mesh(k), None).unwrap();
                (world.spawn_empty().id(), surface)
            })
            .collect();
        let refs: Vec<_> = items.iter().map(|(e, s)| (*e, s)).collect();
        let plan = trace(items[0].0, 1, 5, &[0.25], &refs).unwrap();
        assert_eq!(plan.targets.len(), 4);
        assert_eq!(plan.lines.len(), 8);
        for p in plan.lines.iter().flatten() {
            assert!((p.y - 2.75).abs() < 1e-5);
        }
        let mut pieces = Vec::new();
        for (entity, a, b) in plan.targets {
            let k = items.iter().position(|(id, _)| *id == entity).unwrap();
            let edits = WallPanels(vec![PanelEdit::Cut(a, b, vec![0.25])]);
            let (s, _) =
                WallSurface::generate(&layout, k, &walls[k].1, &layout.mesh(k), Some(&edits))
                    .unwrap();
            pieces.push((entity, s));
        }
        let refs: Vec<_> = pieces.iter().map(|(e, s)| (*e, s)).collect();
        let s = &pieces[0].1;
        let &(a, b) = s
            .seams
            .iter()
            .find(|&&(a, b)| {
                (s.solid.vertices[a as usize].y - s.solid.vertices[b as usize].y).abs() > 0.1
            })
            .unwrap();
        let next = trace(pieces[0].0, a, b, &[0.33, 0.66], &refs).unwrap();
        assert_eq!(next.targets.len(), 4);
        assert_eq!(next.lines.len(), 16);
        // A transverse cut does not cross the ends of the wall.
        assert_eq!(
            trace(
                items[0].0,
                1,
                2,
                &[0.5],
                &items.iter().map(|(e, s)| (*e, s)).collect::<Vec<_>>()
            )
            .unwrap()
            .targets
            .len(),
            1
        );
    }

    #[test]
    fn a_curved_wall_is_cut_like_a_straight_one() {
        for bulge in [0.6, -0.6, 2.9] {
            let w = Wall { bulge, ..wall() };
            let base = generate(w, vec![]);
            assert_eq!(base.solid.faces.len(), 6);
            let layout = Layout::new(&[(ObjectId(1), w)]);
            let plain = layout.mesh(0);
            let at = |p: &[f32; 3]| Vec3::from(*p);
            // Every point of the wall comes back from the cage.
            for p in &plain.positions {
                let there = base.bend.as_ref().unwrap().place(base.flat(at(p)));
                assert!(there.distance(at(p)) < 1e-3, "{p:?} is not {there}");
            }
            // Along the wall at half its height, and across it.
            for (cut, faces) in [
                (PanelEdit::Cut(1, 5, vec![0.5]), 10),
                (PanelEdit::Cut(1, 2, vec![0.3]), 10),
            ] {
                let edits = WallPanels(vec![cut]);
                let (s, mesh) =
                    WallSurface::generate(&layout, 0, &w, &plain, Some(&edits)).unwrap();
                assert_eq!(s.solid.faces.len(), faces);
                let mesh = mesh.unwrap();
                let points = mesh
                    .attribute(Mesh::ATTRIBUTE_POSITION)
                    .and_then(|a| a.as_float3())
                    .unwrap();
                assert_eq!(s.triangles.len() * 3, mesh.indices().unwrap().len());
                let area = |points: &[[f32; 3]], index: &[usize]| -> f32 {
                    index
                        .as_chunks::<3>()
                        .0
                        .iter()
                        .map(|t| {
                            let [a, b, c] = t.map(|i| at(&points[i]));
                            (b - a).cross(c - a).length() * 0.5
                        })
                        .sum()
                };
                let new = area(points, &mesh.indices().unwrap().iter().collect::<Vec<_>>());
                let index: Vec<usize> = plain.indices.iter().map(|&i| i as usize).collect();
                let old = area(&plain.positions, &index);
                assert!((new - old).abs() < old * 1e-3, "{new} for {old}");
            }
            // The cut follows a change of the curve.
            let edits = WallPanels(vec![PanelEdit::Cut(1, 5, vec![0.5])]);
            for bulge in [0.0, 0.2, -1.4] {
                let w = Wall { bulge, ..wall() };
                let layout = Layout::new(&[(ObjectId(1), w)]);
                let (s, _) =
                    WallSurface::generate(&layout, 0, &w, &layout.mesh(0), Some(&edits)).unwrap();
                assert_eq!(s.solid.faces.len(), 10);
            }
        }
    }

    #[test]
    fn what_is_pushed_far_out_of_a_curved_wall_stays_beside_it() {
        // Joined to a straight wall, so the mitre leans over the first
        // pieces of the curve a metre out.
        let a = wall();
        let b = Wall {
            start: a.end,
            end: a.end + Vec2::new(4., 0.),
            bulge: 0.6,
            thickness: 0.3,
            ..a
        };
        let layout = Layout::new(&[
            (
                ObjectId(1),
                Wall {
                    thickness: 0.3,
                    ..a
                },
            ),
            (ObjectId(2), b),
        ]);
        for (face, d) in [(3, 1.0), (5, 1.0), (3, 0.2)] {
            let edits = WallPanels(vec![
                PanelEdit::Cut(1, 5, vec![0.5]),
                PanelEdit::Push(face, d),
            ]);
            let (s, mesh) =
                WallSurface::generate(&layout, 1, &b, &layout.mesh(1), Some(&edits)).unwrap();
            let line = b.polyline();
            for p in mesh
                .unwrap()
                .attribute(Mesh::ATTRIBUTE_POSITION)
                .and_then(|a| a.as_float3())
                .unwrap()
            {
                let p = Vec3::from(*p);
                let off = line
                    .windows(2)
                    .map(|l| {
                        let t = ((p.xz() - l[0]).dot(l[1] - l[0]) / l[0].distance_squared(l[1]))
                            .clamp(0.0, 1.0);
                        l[0].lerp(l[1], t).distance(p.xz())
                    })
                    .fold(f32::MAX, f32::min);
                assert!(off < 0.15 + d * 1.2, "{p} is {off} away");
                // The pointer finds the same place on the cage.
                let bend = s.bend.as_ref().unwrap();
                let back = bend.place(bend.flat(p));
                assert!(back.distance(p) < 2e-3, "{p} is not {back}");
            }
        }
    }

    #[test]
    fn a_band_round_a_corner_stays_closed_there() {
        // A straight wall that goes on in a curved one.
        let a = wall();
        let b = Wall {
            start: a.end,
            end: a.end + Vec2::new(2., 5.),
            bulge: 0.8,
            ..a
        };
        let walls = [(ObjectId(1), a), (ObjectId(2), b)];
        let layout = Layout::new(&walls);
        let mut corners = Vec::new();
        for (k, w) in [a, b].iter().enumerate() {
            let cut = PanelEdit::Cut(1, 5, vec![0.4, 0.6]);
            let (s, _) = WallSurface::generate(
                &layout,
                k,
                w,
                &layout.mesh(k),
                Some(&WallPanels(vec![cut.clone()])),
            )
            .unwrap();
            // The middle strip of the left side.
            let f = (0..s.solid.faces.len())
                .find(|&f| s.solid.normal(f).z > 0.9 && (s.solid.centroid(f).y - 3.5).abs() < 0.01)
                .unwrap();
            let out = PanelEdit::Together(vec![f], s.end_faces(), 0.04);
            let (s, mesh) = WallSurface::generate(
                &layout,
                k,
                w,
                &layout.mesh(k),
                Some(&WallPanels(vec![cut, out])),
            )
            .unwrap();
            assert!(mesh.is_some());
            let end = if k == 0 { f32::max } else { f32::min };
            let x = s.solid.faces[f]
                .iter()
                .map(|&v| s.solid.vertices[v as usize].x)
                .reduce(end)
                .unwrap();
            corners.push(
                s.solid.faces[f]
                    .iter()
                    .filter(|&&v| (s.solid.vertices[v as usize].x - x).abs() < 1e-3)
                    .map(|&v| s.at(v))
                    .max_by(|p, q| p.y.total_cmp(&q.y))
                    .unwrap(),
            );
        }
        assert!(
            corners[0].distance(corners[1]) < 2e-3,
            "the band is open at the corner: {corners:?}"
        );
    }

    #[test]
    fn unsupported_layout_keeps_original_geometry() {
        let mut w = wall();
        w.bevel.0[0].enabled = true;
        w.bevel.0[0].width = 0.02;
        let layout = Layout::new(&[(ObjectId(1), w)]);
        let edits = WallPanels(vec![PanelEdit::Inset(3, 0.2)]);
        assert!(WallSurface::generate(&layout, 0, &w, &layout.mesh(0), Some(&edits)).is_none());
        assert_eq!(generate(wall(), edits.0).solid.faces.len(), 10);
    }
}
