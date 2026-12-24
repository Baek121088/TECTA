//! Parts that sit on a roof: dormers, cross gables, chimneys and
//! skylights, the roof-on-roof pieces. They are stored on the roof's
//! [`Surface`](super::Surface) as positions and sizes. When the roof is
//! meshed each is fitted to the face under it; one that does not fit (off
//! the roof, across a ridge) is skipped, and its data is kept.
use super::trim::hexahedron;
use super::{MeshData, plan_to_world};
use bevy::prelude::*;

pub const MAX_PARTS: usize = 8;
/// How deep parts reach into the roof, so they never share its faces.
const SINK: f32 = 0.05;
const CAP_OVER: f32 = 0.05;
const CAP_HEIGHT: f32 = 0.08;
const SKYLIGHT_RISE: f32 = 0.05;
/// Flatter faces than this take no dormer.
const MIN_SLOPE: f32 = 0.05;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PartKind {
    #[default]
    Dormer,
    CrossGable,
    Chimney,
    Skylight,
}
impl PartKind {
    pub const ALL: [Self; 4] = [
        Self::Dormer,
        Self::CrossGable,
        Self::Chimney,
        Self::Skylight,
    ];
    pub fn label(self) -> &'static str {
        match self {
            Self::Dormer => "Dormer",
            Self::CrossGable => "Cross gable",
            Self::Chimney => "Chimney",
            Self::Skylight => "Skylight",
        }
    }
    /// A gabled part: it needs a sloping face and has a pitch.
    pub fn gabled(self) -> bool {
        matches!(self, Self::Dormer | Self::CrossGable)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RoofPart {
    pub enabled: bool,
    pub kind: PartKind,
    /// Plan position from the centre of the roof's outline (before any
    /// overhang): the middle of a dormer's front, the middle of the rest.
    pub at: Vec2,
    /// Across the slope.
    pub width: f32,
    /// A dormer's front wall; how far a chimney rises over the roof.
    pub height: f32,
    /// A chimney's or skylight's size down the slope.
    pub depth: f32,
    /// Pitch of a dormer's or cross gable's own roof, degrees.
    pub pitch: f32,
}
impl Default for RoofPart {
    fn default() -> Self {
        Self::preset(PartKind::Dormer)
    }
}
impl RoofPart {
    /// Sizes that suit a kind, as a new part starts.
    pub fn preset(kind: PartKind) -> Self {
        let (width, height, depth, pitch) = match kind {
            PartKind::Dormer => (1.4, 1.0, 1.0, 40.),
            PartKind::CrossGable => (3.0, 0.0, 1.0, 35.),
            PartKind::Chimney => (0.7, 0.9, 0.7, 0.),
            PartKind::Skylight => (0.9, 0.0, 1.2, 0.),
        };
        Self {
            enabled: false,
            kind,
            at: Vec2::ZERO,
            width,
            height,
            depth,
            pitch,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RoofParts(pub [RoofPart; MAX_PARTS]);
impl RoofParts {
    pub fn iter(&self) -> impl Iterator<Item = (usize, &RoofPart)> {
        self.0.iter().enumerate().filter(|(_, p)| p.enabled)
    }
    /// Puts a part in the first free slot.
    pub fn add(&mut self, part: RoofPart) -> Option<usize> {
        let slot = self.0.iter().position(|p| !p.enabled)?;
        self.0[slot] = RoofPart {
            enabled: true,
            ..part
        };
        Some(slot)
    }
    pub fn remove(&mut self, slot: usize) {
        self.0[slot] = RoofPart::default();
    }
}

/// The roof face under a plan point: which face, the height of the roof
/// top there, and the plan gradient of that height.
#[derive(Clone, Copy, Debug)]
pub(super) struct Face {
    pub index: usize,
    pub top: f32,
    pub gradient: Vec2,
}

/// The roof the parts are fitted to.
pub(super) struct Host<'a> {
    /// The outline as meshed (after overhang).
    pub outline: &'a [Vec2],
    /// Where part positions are measured from.
    pub centre: Vec2,
    /// The eave's top height.
    pub eave: f32,
    pub face: &'a dyn Fn(Vec2) -> Face,
}

/// A part as the mesh has it: its plan footprint for picking, and the
/// lines that outline it.
#[derive(Clone, Debug, PartialEq)]
pub struct Fitted {
    pub slot: usize,
    pub footprint: Vec<Vec2>,
    pub lines: Vec<[Vec3; 2]>,
    /// The roof face's normal under the part.
    pub normal: Vec3,
}
impl Fitted {
    /// Whether plan point `p` is on the part, its sides included.
    pub fn contains(&self, p: Vec2) -> bool {
        inside(&self.footprint, p)
            || self
                .footprint
                .iter()
                .zip(self.footprint.iter().cycle().skip(1))
                .any(|(&a, &b)| {
                    let d = b - a;
                    let t = ((p - a).dot(d) / d.length_squared().max(1e-9)).clamp(0., 1.);
                    p.distance(a + d * t) < 0.03
                })
    }
}

/// Whether two convex outlines overlap (more than touching).
fn overlap(a: &[Vec2], b: &[Vec2]) -> bool {
    let separated = |p: &[Vec2], q: &[Vec2]| {
        p.iter().zip(p.iter().cycle().skip(1)).any(|(&s, &e)| {
            let axis = (e - s).perp();
            let range = |r: &[Vec2]| {
                r.iter()
                    .map(|v| v.dot(axis))
                    .fold((f32::INFINITY, f32::NEG_INFINITY), |(lo, hi), v| {
                        (lo.min(v), hi.max(v))
                    })
            };
            let ((a0, a1), (b0, b1)) = (range(p), range(q));
            let slack = axis.length() * 1e-3;
            a1 <= b0 + slack || b1 <= a0 + slack
        })
    };
    !separated(a, b) && !separated(b, a)
}

pub(super) fn inside(polygon: &[Vec2], p: Vec2) -> bool {
    let mut odd = false;
    for (&a, &b) in polygon.iter().zip(polygon.iter().cycle().skip(1)) {
        if (a.y > p.y) != (b.y > p.y) && p.x < a.x + (p.y - a.y) / (b.y - a.y) * (b.x - a.x) {
            odd = !odd;
        }
    }
    odd
}

fn centroid(polygon: &[Vec3]) -> Vec3 {
    polygon.iter().copied().sum::<Vec3>() / polygon.len() as f32
}

/// A closed prism between two convex polygons listed in the same order.
fn prism(mesh: &mut MeshData, front: &[Vec3], back: &[Vec3]) {
    let centre = (centroid(front) + centroid(back)) * 0.5;
    let mut face = |corners: &[Vec3]| {
        let mid = centroid(corners);
        let mut n = Vec3::ZERO;
        for i in 1..corners.len() - 1 {
            n += (corners[i] - corners[0]).cross(corners[i + 1] - corners[0]);
        }
        let mut n = n.normalize_or_zero();
        if n.dot(mid - centre) < 0. {
            n = -n;
        }
        let uv = |p: Vec3| crate::uv::project(p, n);
        for i in 1..corners.len() - 1 {
            mesh.triangle([corners[0], corners[i], corners[i + 1]], n, uv);
        }
    };
    face(front);
    face(back);
    let k = front.len();
    for i in 0..k {
        let j = (i + 1) % k;
        face(&[front[i], front[j], back[j], back[i]]);
    }
}

fn loop_lines(points: &[Vec3]) -> Vec<[Vec3; 2]> {
    points
        .iter()
        .zip(points.iter().cycle().skip(1))
        .map(|(&a, &b)| [a, b])
        .collect()
}

/// The frame of a face at `p`: downhill and across, or the plan axes on a
/// flat face.
fn frame(face: &Face) -> (Vec2, Vec2) {
    let down = (-face.gradient).try_normalize().unwrap_or(Vec2::Y);
    (down, down.perp())
}

/// Fits one part; `None` if it does not fit.
fn fit(host: &Host, slot: usize, part: &RoofPart, mesh: &mut MeshData) -> Option<Fitted> {
    let mut at = host.centre + part.at;
    if !inside(host.outline, at) || part.width <= 0.01 {
        return None;
    }
    let face = (host.face)(at);
    let (down, across) = frame(&face);
    let normal = Vec3::new(-face.gradient.x, 1., -face.gradient.y).normalize();
    let half = part.width * 0.5;
    // Every corner must stay on the roof, and gabled parts and skylights
    // on the same face (tested a hair inside the footprint).
    let same_face = |corners: &[Vec2; 4]| {
        let middle = corners.iter().copied().sum::<Vec2>() / 4.;
        corners.iter().all(|&p| {
            let nudged = p + (middle - p) * 1e-3;
            inside(host.outline, nudged) && (host.face)(nudged).index == face.index
        })
    };
    match part.kind {
        PartKind::Dormer | PartKind::CrossGable => {
            let slope = face.gradient.length();
            if slope < MIN_SLOPE || !(1.0..=75.0).contains(&part.pitch) {
                return None;
            }
            let mut front = face.top;
            let mut wall = part.height.max(0.);
            if part.kind == PartKind::CrossGable {
                // Down the slope to the eave, so its eaves meet the roof's.
                at += down * ((face.top - host.eave) / slope);
                front = host.eave;
                wall = 0.;
            }
            let eave = front + wall;
            let ridge = eave + half * part.pitch.to_radians().tan();
            // Back up the slope until the ridge has run into the roof.
            let reach = (ridge - front) / slope;
            let corners = [
                at - across * half,
                at + across * half,
                at + across * half - down * reach,
                at - across * half - down * reach,
            ];
            if !same_face(&corners) {
                return None;
            }
            let section = |p: Vec2| {
                [
                    plan_to_world(p - across * half, front - SINK),
                    plan_to_world(p + across * half, front - SINK),
                    plan_to_world(p + across * half, eave),
                    plan_to_world(p, ridge),
                    plan_to_world(p - across * half, eave),
                ]
            };
            let back = at - down * (reach + SINK);
            let face_front = section(at);
            prism(mesh, &face_front, &section(back));
            // The outline: the front, then eaves and ridge back to the roof.
            let eave_back = wall / slope;
            let mut lines = loop_lines(&[
                plan_to_world(at - across * half, front),
                plan_to_world(at + across * half, front),
                face_front[2],
                face_front[3],
                face_front[4],
            ]);
            for (side, y, run) in [
                (-half, eave, eave_back),
                (half, eave, eave_back),
                (0., ridge, reach),
            ] {
                let p = at + across * side;
                lines.push([plan_to_world(p, y), plan_to_world(p - down * run, y)]);
            }
            Some(Fitted {
                slot,
                footprint: corners.to_vec(),
                lines,
                normal,
            })
        }
        PartKind::Chimney | PartKind::Skylight => {
            let length = part.depth.max(0.01) * 0.5;
            let corners = [
                at - across * half + down * length,
                at + across * half + down * length,
                at + across * half - down * length,
                at - across * half - down * length,
            ];
            if part.kind == PartKind::Skylight {
                if !same_face(&corners) {
                    return None;
                }
                // On the face's plane, raised a little.
                let y = |p: Vec2| face.top + face.gradient.dot(p - at);
                let end = |a: Vec2, b: Vec2| {
                    [
                        plan_to_world(a, y(a) - SINK),
                        plan_to_world(b, y(b) - SINK),
                        plan_to_world(b, y(b) + SKYLIGHT_RISE),
                        plan_to_world(a, y(a) + SKYLIGHT_RISE),
                    ]
                };
                let [a0, a1, a2, a3] = end(corners[0], corners[1]);
                let [b0, b1, b2, b3] = end(corners[3], corners[2]);
                hexahedron(mesh, [a0, a1, a2, a3, b0, b1, b2, b3]);
                let top = corners.map(|c| plan_to_world(c, y(c) + SKYLIGHT_RISE));
                return Some(Fitted {
                    slot,
                    footprint: corners.to_vec(),
                    lines: loop_lines(&top),
                    normal,
                });
            }
            if !corners.iter().all(|&c| inside(host.outline, c)) {
                return None;
            }
            // From under the lowest corner to over the highest point.
            let mut samples = corners.to_vec();
            samples.push(at);
            for i in 0..4 {
                samples.push((corners[i] + corners[(i + 1) % 4]) * 0.5);
            }
            let tops: Vec<f32> = samples.iter().map(|&p| (host.face)(p).top).collect();
            let low = tops.iter().copied().fold(f32::INFINITY, f32::min) - SINK;
            let high =
                tops.iter().copied().fold(f32::NEG_INFINITY, f32::max) + part.height.max(0.05);
            let block = |grow: f32, lo: f32, hi: f32| {
                let ring = [
                    corners[0] + (-across + down) * grow,
                    corners[1] + (across + down) * grow,
                    corners[2] + (across - down) * grow,
                    corners[3] + (-across - down) * grow,
                ];
                (
                    ring.map(|p| plan_to_world(p, lo)),
                    ring.map(|p| plan_to_world(p, hi)),
                )
            };
            // Two rings in the same order close as a box.
            let (lo, hi) = block(0., low, high);
            hexahedron(
                mesh,
                [lo[0], lo[1], lo[2], lo[3], hi[0], hi[1], hi[2], hi[3]],
            );
            let (lo, hi) = block(CAP_OVER, high, high + CAP_HEIGHT);
            hexahedron(
                mesh,
                [lo[0], lo[1], lo[2], lo[3], hi[0], hi[1], hi[2], hi[3]],
            );
            Some(Fitted {
                slot,
                footprint: hi.iter().map(|v| v.xz()).collect(),
                lines: loop_lines(&hi),
                normal,
            })
        }
    }
}

/// Adds every part that fits to the roof mesh. A part that would overlap
/// one before it is skipped too.
pub(super) fn add(mesh: &mut MeshData, host: &Host, parts: &RoofParts) -> Vec<Fitted> {
    let mut fitted: Vec<Fitted> = Vec::new();
    for (slot, part) in parts.iter() {
        let mut trial = MeshData::default();
        if let Some(f) = fit(host, slot, part, &mut trial)
            && !fitted.iter().any(|g| overlap(&g.footprint, &f.footprint))
        {
            append(mesh, trial);
            fitted.push(f);
        }
    }
    fitted
}

fn append(mesh: &mut MeshData, part: MeshData) {
    let base = mesh.positions.len() as u32;
    mesh.positions.extend(part.positions);
    mesh.normals.extend(part.normals);
    mesh.uvs.extend(part.uvs);
    mesh.indices
        .extend(part.indices.into_iter().map(|i| i + base));
}

/// Which parts fit, by slot.
pub(super) fn fits(fitted: &[Fitted]) -> [bool; MAX_PARTS] {
    let mut out = [false; MAX_PARTS];
    for f in fitted {
        out[f.slot] = true;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::super::profile::{Profile, Shape};
    use super::*;
    use crate::walls::geometry;

    const RECT: [Vec2; 4] = [
        Vec2::ZERO,
        Vec2::new(8., 0.),
        Vec2::new(8., 6.),
        Vec2::new(0., 6.),
    ];

    fn part(kind: PartKind, at: Vec2) -> RoofPart {
        RoofPart {
            enabled: true,
            at,
            ..RoofPart::preset(kind)
        }
    }

    fn roof(shape: Shape, list: &[RoofPart]) -> (MeshData, Vec<Fitted>) {
        let mut parts = RoofParts::default();
        for p in list {
            parts.add(*p);
        }
        let profile = Profile {
            shape,
            pitch: 45.,
            ..default()
        };
        profile
            .build_full(&RECT, 3., 0.15, true, None, &parts)
            .unwrap()
    }

    /// The centre of the outline is (4, 3); the ridge runs along x at 3.
    fn every_kind() -> [RoofPart; 4] {
        [
            part(PartKind::Dormer, Vec2::new(0., -2.2)),
            part(PartKind::CrossGable, Vec2::new(2.5, -1.5)),
            part(PartKind::Chimney, Vec2::new(2., 1.)),
            part(PartKind::Skylight, Vec2::new(-2., -1.5)),
        ]
    }

    #[test]
    fn every_part_fits_and_closes() {
        let (bare, _) = roof(Shape::Gable, &[]);
        let (_, fitted) = roof(Shape::Gable, &every_kind());
        assert_eq!(fitted.len(), 4);
        for p in every_kind() {
            let (mesh, fitted) = roof(Shape::Gable, &[p]);
            assert_eq!(fitted.len(), 1, "{:?}", p.kind);
            // A cross gable slides down to the eave.
            let probe = if p.kind == PartKind::CrossGable {
                Vec2::new(6.5, 0.3)
            } else {
                RECT_CENTRE + p.at + Vec2::new(0., 0.05)
            };
            assert!(fitted[0].contains(probe), "{:?}", p.kind);
            let (start, first) = (bare.positions.len(), bare.indices.len());
            assert_eq!(mesh.positions[..start], bare.positions[..]);
            let added = MeshData {
                positions: mesh.positions[start..].to_vec(),
                normals: mesh.normals[start..].to_vec(),
                uvs: mesh.uvs[start..].to_vec(),
                indices: mesh.indices[first..]
                    .iter()
                    .map(|i| i - start as u32)
                    .collect(),
                ..default()
            };
            geometry::tests::assert_manifold(&[added]);
        }
    }

    const RECT_CENTRE: Vec2 = Vec2::new(4., 3.);

    #[test]
    fn parts_do_not_overlap() {
        let a = part(PartKind::Chimney, Vec2::new(2., 1.));
        let b = part(PartKind::Chimney, Vec2::new(2.3, 1.2));
        let (_, fitted) = roof(Shape::Gable, &[a, b]);
        assert_eq!(fitted.len(), 1);
        let c = part(PartKind::Chimney, Vec2::new(-2., 1.));
        let (_, fitted) = roof(Shape::Gable, &[a, c]);
        assert_eq!(fitted.len(), 2);
    }

    #[test]
    fn parts_that_do_not_fit_are_skipped() {
        let (bare, _) = roof(Shape::Gable, &[]);
        // Its ridge would run over the roof's own ridge.
        let high = part(PartKind::Dormer, Vec2::new(0., -1.));
        // Off the roof.
        let away = part(PartKind::Chimney, Vec2::new(10., 0.));
        for p in [high, away] {
            let (mesh, fitted) = roof(Shape::Gable, &[p]);
            assert!(fitted.is_empty(), "{:?}", p.kind);
            assert_eq!(mesh.positions.len(), bare.positions.len());
        }
        // A flat roof takes a chimney and a skylight but no dormer.
        let (_, fitted) = roof(Shape::Flat, &every_kind());
        let kinds: Vec<_> = fitted.iter().map(|f| f.slot).collect();
        assert_eq!(kinds, vec![2, 3]);
    }
}
