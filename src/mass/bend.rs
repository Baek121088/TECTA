//! A curved wall straightened: its faces are cut and pushed as those of a
//! straight one, along +X with the wall's left on +Z, and bent after that.
//! So the edits stay when the curve changes.

use bevy::asset::RenderAssetUsages;
use bevy::mesh::{Indices, PrimitiveTopology, VertexAttributeValues};
use bevy::prelude::*;

use crate::walls::geometry::Footprint;

/// One straight piece of the bent wall. Pairs are the right and left side.
#[derive(Clone, Debug)]
struct Span {
    /// Where its two ends lie along the straightened wall.
    from: [f32; 2],
    to: [f32; 2],
    start: [Vec2; 2],
    end: [Vec2; 2],
}

#[derive(Clone, Debug)]
pub(crate) struct Bend {
    spans: Vec<Span>,
    /// Direction of the wall at the ends of the spans.
    along: Vec<Vec2>,
    /// What a metre to the left is there, so that pieces stay parallel.
    aside: Vec<Vec2>,
    half: f32,
}

const RIGHT: usize = 0;
const LEFT: usize = 1;

impl Bend {
    /// From the pieces of a wall in order, each a quad from its start-right
    /// corner over the left side to its end-right corner.
    pub fn new(pieces: &[Footprint], thickness: f32) -> Option<Self> {
        let half = thickness * 0.5;
        if half <= 0.0 || pieces.is_empty() {
            return None;
        }
        let mut spans: Vec<Span> = Vec::with_capacity(pieces.len());
        let mut dirs = Vec::with_capacity(pieces.len());
        let mut x = 0.0;
        for piece in pieces {
            let [a, b, c, d] = piece.points[..] else {
                return None;
            };
            let (start, end) = ([a, b], [d, c]);
            // Along the side: both sides of a piece are parallel.
            let dir = (c - b).try_normalize()?;
            if (d - a).dot(dir) <= 0.0 {
                return None;
            }
            if let Some(last) = spans.last()
                && (0..2).any(|s| last.end[s].distance(start[s]) > 1e-3)
            {
                return None;
            }
            // The middle of a piece is where its two sides are in step.
            let middle = |p: [Vec2; 2]| (p[0] + p[1]) * 0.5;
            let length = middle(end).distance(middle(start));
            spans.push(Span {
                from: [x; 2],
                to: [x + length; 2],
                start,
                end,
            });
            dirs.push(dir);
            x += length;
        }
        // Mitred ends lean: their corners are not in step.
        let n = spans.len() - 1;
        let lean = |p: [Vec2; 2], dir: Vec2| (p[LEFT] - p[RIGHT]).dot(dir) * 0.5;
        let first = lean(spans[0].start, dirs[0]);
        spans[0].from = [-first, first];
        let last = lean(spans[n].end, dirs[n]);
        spans[n].to = [x - last, x + last];
        if spans.iter().any(|s| (0..2).any(|i| s.to[i] <= s.from[i])) {
            return None;
        }
        let (along, aside) = (0..=dirs.len())
            .map(|k| {
                let before = dirs[k.max(1) - 1];
                let after = dirs[k.min(dirs.len() - 1)];
                let mitre = (before + after) / (1.0 + before.dot(after)).max(0.1);
                ((before + after).normalize_or(after), mitre.perp())
            })
            .unzip();
        Some(Self {
            spans,
            along,
            aside,
            half,
        })
    }

    /// The straightened footprint, in the order of the pieces' corners.
    pub fn footprint(&self) -> [Vec2; 4] {
        let (a, b) = (&self.spans[0], &self.spans[self.spans.len() - 1]);
        [
            Vec2::new(a.from[RIGHT], -self.half),
            Vec2::new(a.from[LEFT], self.half),
            Vec2::new(b.to[LEFT], self.half),
            Vec2::new(b.to[RIGHT], -self.half),
        ]
    }

    /// Where along the straightened wall its pieces meet.
    fn joints(&self) -> impl Iterator<Item = f32> + '_ {
        self.spans[1..].iter().map(|s| s.from[0])
    }

    fn span(&self, x: f32) -> usize {
        self.spans[1..].partition_point(|s| s.from[0] <= x)
    }

    /// How far across (0 right, 1 left) and along its span a point is. What
    /// stands out from a side is where that side is.
    fn within(&self, k: usize, p: Vec2) -> (f32, f32) {
        let s = &self.spans[k];
        let w = ((p.y + self.half) / (2.0 * self.half)).clamp(0.0, 1.0);
        let (from, to) = (s.from[0].lerp(s.from[1], w), s.to[0].lerp(s.to[1], w));
        (w, (p.x - from) / (to - from).max(1e-6))
    }

    /// A point of the straightened wall on the real one.
    pub fn place(&self, p: Vec3) -> Vec3 {
        self.place_on(self.span(p.x), p)
    }

    fn place_on(&self, k: usize, p: Vec3) -> Vec3 {
        let (w, t) = self.within(k, p.xz());
        let s = &self.spans[k];
        let side = s.start[0]
            .lerp(s.start[1], w)
            .lerp(s.end[0].lerp(s.end[1], w), t);
        let out = p.z - p.z.clamp(-self.half, self.half);
        let q = side + self.aside[k].lerp(self.aside[k + 1], t.clamp(0.0, 1.0)) * out;
        Vec3::new(q.x, p.y, q.y)
    }

    /// The direction of the wall at a point of the straightened one.
    fn direction(&self, k: usize, p: Vec2) -> Vec2 {
        let (_, t) = self.within(k, p);
        self.along[k]
            .lerp(self.along[k + 1], t.clamp(0.0, 1.0))
            .normalize_or(self.along[k])
    }

    fn turn_on(&self, k: usize, at: Vec3, n: Vec3) -> Vec3 {
        let dir = self.direction(k, at.xz());
        let q = dir * n.x + Vec2::new(-dir.y, dir.x) * n.z;
        Vec3::new(q.x, n.y, q.y)
    }

    /// A direction at a point of the straightened wall on the real one.
    pub fn turn(&self, at: Vec3, n: Vec3) -> Vec3 {
        self.turn_on(self.span(at.x), at, n)
    }

    /// The point of the straightened wall that lands on `p`.
    pub fn flat(&self, p: Vec3) -> Vec3 {
        let q = p.xz();
        let mut aside = false;
        let mut best: Option<(f32, Vec3)> = None;
        for s in &self.spans {
            // Newton's steps on the quad, from its middle.
            let (mut t, mut w) = (0.5f32, 0.5f32);
            for _ in 0..8 {
                let a = s.start[0].lerp(s.start[1], w);
                let b = s.end[0].lerp(s.end[1], w);
                let miss = q - a.lerp(b, t);
                let dt = b - a;
                let dw = (s.start[1] - s.start[0]).lerp(s.end[1] - s.end[0], t);
                let det = dt.perp_dot(dw);
                if det.abs() < 1e-9 {
                    break;
                }
                t += miss.perp_dot(dw) / det;
                w += dt.perp_dot(miss) / det;
            }
            if !t.is_finite() || !w.is_finite() {
                continue;
            }
            if !(-0.001..=1.001).contains(&w) {
                aside = true;
            }
            let outside = (-t).max(t - 1.0).max(0.0) + (-w).max(w - 1.0).max(0.0) * 0.1;
            if best.is_none_or(|(o, _)| outside < o) {
                let from = s.from[0].lerp(s.from[1], w);
                let to = s.to[0].lerp(s.to[1], w);
                best = Some((
                    outside,
                    Vec3::new(from.lerp(to, t), p.y, (w * 2.0 - 1.0) * self.half),
                ));
            }
        }
        if aside && best.is_none_or(|(_, b)| b.z.abs() > self.half * 1.002) {
            return self.flat_aside(p);
        }
        best.map_or(p, |b| b.1)
    }

    /// As `flat`, for a point that stands out from the sides.
    fn flat_aside(&self, p: Vec3) -> Vec3 {
        let mut best = (f32::MAX, p);
        for (k, s) in self.spans.iter().enumerate() {
            for side in [-1.0, 1.0] {
                let i = usize::from(side > 0.0);
                let (from, to) = (s.from[i], s.to[i]);
                let mut at = Vec3::new((from + to) * 0.5, p.y, side * self.half * 2.0);
                for _ in 0..8 {
                    let e = 1e-3;
                    let here = self.place_on(k, at).xz();
                    let dx = (self.place_on(k, at + Vec3::X * e).xz() - here) / e;
                    let dz = (self.place_on(k, at + Vec3::Z * e).xz() - here) / e;
                    let (miss, det) = (p.xz() - here, dx.perp_dot(dz));
                    if det.abs() < 1e-6 {
                        break;
                    }
                    at.x += miss.perp_dot(dz) / det;
                    at.z += dx.perp_dot(miss) / det;
                }
                let miss = self.place_on(k, at).distance(p);
                let outside = (from - at.x).max(at.x - to).max(0.0);
                // The nearer side counts where both could be.
                let score = miss * 100.0 + outside * 10.0 + at.z.abs() * 1e-3;
                if at.is_finite() && score < best.0 {
                    best = (score, at);
                }
            }
        }
        best.1
    }

    /// A straight line of the straightened wall on the real one.
    pub fn line(&self, a: Vec3, b: Vec3) -> Vec<Vec3> {
        let mut at: Vec<f32> = self
            .joints()
            .map(|x| (x - a.x) / (b.x - a.x))
            .filter(|t| t.is_finite() && *t > 1e-4 && *t < 1.0 - 1e-4)
            .collect();
        at.sort_by(f32::total_cmp);
        std::iter::once(0.0)
            .chain(at)
            .chain([1.0])
            .map(|t| self.place(a.lerp(b, t)))
            .collect()
    }

    /// Bends a mesh of the straightened wall; `faces` tells the face of each
    /// triangle and is returned for the new ones.
    pub fn mesh(&self, mesh: &Mesh, faces: &[u32]) -> Option<(Mesh, Vec<u32>)> {
        #[derive(Clone, Copy)]
        struct Corner {
            p: Vec3,
            n: Vec3,
            uv: Vec2,
        }
        let read = |a| match mesh.attribute(a) {
            Some(VertexAttributeValues::Float32x3(v)) => Some(v),
            _ => None,
        };
        let positions = read(Mesh::ATTRIBUTE_POSITION)?;
        let normals = read(Mesh::ATTRIBUTE_NORMAL)?;
        let Some(VertexAttributeValues::Float32x2(uvs)) = mesh.attribute(Mesh::ATTRIBUTE_UV_0)
        else {
            return None;
        };
        let indices: Vec<usize> = mesh.indices()?.iter().collect();
        let joints: Vec<f32> = self.joints().collect();
        let mut out: (Vec<[f32; 3]>, Vec<[f32; 3]>, Vec<[f32; 2]>) = default();
        let (mut triangles, mut from) = (Vec::new(), Vec::new());
        for (tri, &face) in indices.as_chunks::<3>().0.iter().zip(faces) {
            let mut rest: Vec<Corner> = tri
                .iter()
                .map(|&i| Corner {
                    p: positions[i].into(),
                    n: normals[i].into(),
                    uv: uvs[i].into(),
                })
                .collect();
            let low = rest.iter().map(|c| c.p.x).fold(f32::MAX, f32::min);
            let high = rest.iter().map(|c| c.p.x).fold(f32::MIN, f32::max);
            let first = joints.partition_point(|&x| x <= low + 1e-5);
            for k in first..=joints.len() {
                // What lies on this span; the rest goes on to the next.
                let end = joints.get(k).copied().filter(|&x| x < high - 1e-5);
                let (mut here, mut beyond) = (Vec::new(), Vec::new());
                match end {
                    None => here = std::mem::take(&mut rest),
                    Some(x) => {
                        for (i, a) in rest.iter().enumerate() {
                            let b = &rest[(i + 1) % rest.len()];
                            let (da, db) = (a.p.x - x, b.p.x - x);
                            if da <= 0.0 {
                                here.push(*a);
                            }
                            if da >= 0.0 {
                                beyond.push(*a);
                            }
                            if da * db < 0.0 {
                                let t = da / (da - db);
                                let mut c = Corner {
                                    p: a.p.lerp(b.p, t),
                                    n: a.n.lerp(b.n, t),
                                    uv: a.uv.lerp(b.uv, t),
                                };
                                c.p.x = x;
                                here.push(c);
                                beyond.push(c);
                            }
                        }
                        rest = beyond;
                    }
                }
                let base = out.0.len() as u32;
                for c in &here {
                    out.0.push(self.place_on(k, c.p).to_array());
                    let n = self.turn_on(k, c.p, c.n).normalize_or(c.n);
                    out.1.push(n.to_array());
                    out.2.push(c.uv.to_array());
                }
                for i in 2..here.len() as u32 {
                    triangles.extend([base, base + i - 1, base + i]);
                    from.push(face);
                }
                if end.is_none() || rest.len() < 3 {
                    break;
                }
            }
        }
        let mesh = Mesh::new(
            PrimitiveTopology::TriangleList,
            RenderAssetUsages::default(),
        )
        .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, out.0)
        .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, out.1)
        .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, out.2)
        .with_inserted_indices(Indices::U32(triangles));
        Some((mesh, from))
    }
}
