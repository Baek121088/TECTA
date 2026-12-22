//! Shared upright edges at wall junctions. Each profile is built once
//! from the two exposed faces. At a miter, the existing partition splits
//! that profile so the two wall meshes share the exact same boundary.

use std::collections::HashMap;

use super::*;

const JOIN_EPS: f32 = CONNECT_TOLERANCE * 2.0;

type Vertex = (usize, usize, usize);

pub(super) struct Junctions {
    pub patches: HashMap<Vertex, CornerProfile>,
    pub edges: Vec<Vec<JunctionEdge>>,
    pub paired: Vec<[bool; 2]>,
    pub paths: HashMap<(usize, u8), Vec<Vec2>>,
}

pub(super) struct JunctionEdge {
    pub edge: WallEdge,
    pub line: [Vec3; 2],
    pub width: f32,
}

#[derive(Clone, Copy)]
struct Corner {
    vertex: Vertex,
    edge: WallEdge,
    end: u8,
    point: Vec2,
    /// Vectors from the sharp corner along its exposed side and shared cap.
    side: Vec2,
    cap: Vec2,
    cap_first: bool,
}

impl Corner {
    fn piece(self, layout: &Layout) -> &Piece {
        &layout.pieces[self.vertex.0]
    }

    fn patch(self, mut profile: CornerProfile) -> CornerProfile {
        if self.cap_first {
            profile.points.reverse();
        }
        profile
    }
}

impl Junctions {
    pub fn new(layout: &Layout) -> Self {
        let mut result = Self {
            patches: HashMap::new(),
            paths: HashMap::new(),
            paired: vec![[false; 2]; layout.bevels.len()],
            edges: (0..layout.bevels.len()).map(|_| Vec::new()).collect(),
        };
        let corners = covered_corners(layout);
        for (i, &a) in corners.iter().enumerate() {
            let owner = a.piece(layout);
            let mate = corners.iter().enumerate().find(|&(j, b)| {
                i != j
                    && owner.id != b.piece(layout).id
                    && a.point.distance(b.point) <= JOIN_EPS
                    && (a.cap - b.cap).length() <= JOIN_EPS
            });
            if let Some((_, &b)) = mate {
                if owner.id < b.piece(layout).id {
                    result.miter(layout, a, b, &corners);
                }
            } else if let Some((host, length)) = t_host(layout, a) {
                let length = clear_length(a.point, -a.cap.normalize(), length, &corners);
                result.tee(layout, a, host, length);
            }
        }
        result
    }

    fn miter(&mut self, layout: &Layout, a: Corner, b: Corner, corners: &[Corner]) {
        let wa = &a.piece(layout).wall;
        let wb = &b.piece(layout).wall;
        let (u, v) = (a.side.normalize(), b.side.normalize());
        let seam = a.cap.normalize();
        let signs = (u.perp_dot(seam), v.perp_dot(seam));
        let (alo, ahi) = range(wa);
        let (blo, bhi) = range(wb);
        let (lo, hi) = (alo.max(blo), ahi.min(bhi));
        if hi - lo <= 1e-5 || u.perp_dot(v).abs() < SAME_DIRECTION || signs.0 * signs.1 >= -1e-6 {
            return;
        }
        // A full miter spans both upright edges. Multi-way sectors end at
        // the node and do not have an opposite face to offset.
        let opposite = |c: Corner| {
            corners.iter().copied().find(|other| {
                other.vertex.0 == c.vertex.0
                    && other.end == c.end
                    && other.edge != c.edge
                    && other.point.distance(c.point + c.cap) <= JOIN_EPS
            })
        };
        if let (Some(inner_a), Some(inner_b)) = (opposite(a), opposite(b)) {
            let owner = a.piece(layout).owner;
            self.paired[owner][a.end as usize] = true;
            let bevel = layout.bevels[owner][a.edge.index()];
            if bevel.enabled && bevel == layout.bevels[owner][inner_a.edge.index()] {
                // Process the pair once, starting at the convex intersection.
                if a.cap.dot(u + v) > 0.0 {
                    self.section(
                        layout,
                        [[a, b], [inner_a, inner_b]],
                        corners,
                        [lo, hi],
                        bevel,
                    );
                }
                return;
            }
        }
        // Legacy independent cuts can only remove material up to the
        // partition. They are kept for unpaired and multi-way junctions.
        let limit = 0.45
            * wa.thickness
                .min(wb.thickness)
                .min(clear_length(a.point, u, a.side.length(), corners))
                .min(clear_length(b.point, v, b.side.length(), corners))
                .min(a.cap.length());
        let mut bevel = limited(layout, a, limit);
        let mut point = a.point;
        if bevel.enabled {
            let profile = corner_profile(a.point, u, v, bevel);
            if let Some((split, first, second)) = split_profile(&profile, a.point, seam) {
                point = split;
                self.patches.insert(a.vertex, a.patch(first));
                self.patches.insert(b.vertex, b.patch(second));
            } else {
                bevel.width = 0.0;
            }
        }
        self.add_edge(layout, a, [lo, hi], point, bevel.width);
    }

    /// Offset each chord, including the straight runs at its ends. The
    /// intersection of consecutive offset lines is their normal bisector
    /// scaled by sec(half turn). This keeps even a single chamfer at gauge.
    fn section(
        &mut self,
        layout: &Layout,
        pair: [[Corner; 2]; 2],
        corners: &[Corner],
        heights: [f32; 2],
        mut bevel: Bevel,
    ) {
        let [[a, b], [ia, ib]] = pair;
        let (u, v) = (a.side.normalize(), b.side.normalize());
        let unit = corner_profile(Vec2::ZERO, u, v, Bevel { width: 1., ..bevel });
        let n = unit.points.len() - 1;
        let sign = -u.perp_dot(v).signum();
        let mut normals = vec![perp(-u) * sign];
        normals.extend(
            unit.points
                .windows(2)
                .map(|w| perp((w[1] - w[0]).normalize()) * sign),
        );
        normals.push(perp(v) * sign);
        let [ta, tb] = [a, b].map(|c| c.piece(layout).wall.thickness);
        let shifts: Vec<_> = normals
            .windows(2)
            .enumerate()
            .map(|(i, w)| {
                let thickness = ta + (tb - ta) * i as f32 / n as f32;
                (w[0] + w[1]) * (thickness / (1. + w[0].dot(w[1])))
            })
            .collect();
        // Keep a positive inner chord when the requested radius is too
        // small to contain the wall. This is a lower bound, never a cap.
        let mut minimum = JOIN_EPS;
        for (w, d) in unit.points.windows(2).zip(shifts.windows(2)) {
            let chord = w[1] - w[0];
            minimum =
                minimum.max((JOIN_EPS - (d[1] - d[0]).dot(chord.normalize())) / chord.length());
        }
        let mut available = f32::INFINITY;
        for (c, shift) in [
            (a, 0.),
            (b, 0.),
            (ia, (shifts[0] - a.cap).dot(u)),
            (ib, (shifts[n] - b.cap).dot(v)),
        ] {
            let axis = c.side.normalize();
            let mut run = clear_length(c.point, axis, c.side.length(), corners);
            // Reserve the actual footprint of a bevel at the far end.
            let fp = &layout.base(c.vertex.0)[c.vertex.1];
            let j = if c.cap_first {
                (c.vertex.2 + 1) % fp.points.len()
            } else {
                (c.vertex.2 + fp.points.len() - 1) % fp.points.len()
            };
            if let Some(other) = self.patches.get(&(c.vertex.0, c.vertex.1, j)) {
                let p = if c.cap_first {
                    other.points[0]
                } else {
                    *other.points.last().unwrap()
                };
                run = run.min((p - c.point).dot(axis));
            } else if let Some(edge) =
                corner_edge(fp, (j + fp.points.len() - 1) % fp.points.len(), j)
            {
                let far = layout.bevels[c.piece(layout).owner][edge.index()];
                run = run.min(c.side.length() - far.width);
            }
            available = available.min(run - shift - JOIN_EPS);
        }
        // A third wall inside the turn can be reached before either run
        // ends. Test the swept region on the room side of the old miter.
        let obstacles: Vec<_> = layout
            .pieces
            .iter()
            .enumerate()
            .filter(|(k, p)| {
                let (lo, hi) = range(&p.wall);
                *k != a.vertex.0 && *k != b.vertex.0 && lo < heights[1] && hi > heights[0]
            })
            .flat_map(|(k, _)| layout.base(k))
            .collect();
        let blocked = |width: f32| {
            if obstacles.is_empty() {
                return false;
            }
            let inner: Vec<_> = unit
                .points
                .iter()
                .zip(&shifts)
                .map(|(p, d)| a.point + *p * width + *d)
                .collect();
            obstacles.iter().any(|fp| {
                fp.points
                    .iter()
                    .zip(fp.points.iter().cycle().skip(1))
                    .any(|(&p, &q)| {
                        inner.windows(2).any(|w| {
                            let orientation = (w[0] - ia.point).perp_dot(w[1] - ia.point).signum();
                            in_triangle(p, ia.point, w[0], w[1], orientation)
                                || segment_distance(w[0], w[1], p, q) < JOIN_EPS
                        })
                    })
            })
        };
        let requested = bevel.width.max(minimum).min(available);
        if available >= minimum && blocked(requested) {
            let mut low = minimum;
            available = requested;
            for _ in 0..22 {
                let mid = (low + available) * 0.5;
                if blocked(mid) {
                    available = mid;
                } else {
                    low = mid;
                }
            }
            available = if blocked(low) { 0. } else { low };
        }
        if available < minimum {
            for c in [a, ia] {
                self.add_edge(layout, c, heights, c.point, 0.);
            }
            return;
        }
        bevel.width = bevel.width.clamp(minimum, available);
        let outer = corner_profile(a.point, u, v, bevel);
        let inner = CornerProfile {
            points: outer
                .points
                .iter()
                .zip(shifts)
                .map(|(p, d)| *p + d)
                .collect(),
            centre: outer.centre,
        };
        // Floors and ceilings follow the middle of this same section.
        let centre: Vec<_> = outer
            .points
            .iter()
            .zip(&inner.points)
            .map(|(a, b)| a.midpoint(*b))
            .collect();
        for (c, reverse) in [(a, false), (b, true)] {
            let mut path = centre.clone();
            if reverse {
                path.reverse();
            }
            path.truncate(n / 2 + 1);
            if n % 2 != 0 {
                path.push(centre[n / 2].midpoint(centre[n / 2 + 1]));
            }
            if c.end == 0 {
                path.reverse();
            }
            self.paths.insert((c.vertex.0, c.end), path);
        }
        for ([first, second], profile) in pair.into_iter().zip([outer, inner]) {
            // Split by segment index so both meshes use identical seam
            // vertices, even for odd counts or unequal wall thicknesses.
            let mid = profile.points[n / 2].midpoint(profile.points[n.div_ceil(2)]);
            for (c, reverse) in [(first, false), (second, true)] {
                let mut points = profile.points.clone();
                if reverse {
                    points.reverse();
                }
                points.truncate(n / 2 + 1);
                if n % 2 != 0 {
                    points.push(mid);
                }
                self.patches.insert(
                    c.vertex,
                    c.patch(CornerProfile {
                        points,
                        centre: profile.centre,
                    }),
                );
            }
            self.add_edge(layout, first, heights, mid, bevel.width);
        }
    }

    fn tee(&mut self, layout: &Layout, corner: Corner, host: usize, length: f32) {
        let stem = &corner.piece(layout).wall;
        let host = &layout.pieces[host].wall;
        let (u, v) = (corner.side.normalize(), -corner.cap.normalize());
        if u.perp_dot(v).abs() < SAME_DIRECTION {
            return;
        }
        let limit = 0.45
            * stem
                .thickness
                .min(host.thickness)
                .min(corner.side.length())
                .min(length);
        let bevel = limited(layout, corner, limit);
        let mut point = corner.point;
        if bevel.enabled {
            // The stem owns the entire fill. Its cap lengthens along the
            // host's face, which the existing face subtraction trims back.
            let profile = corner_profile(corner.point, u, v, bevel);
            let mid = (profile.points.len() - 1) / 2;
            point = if profile.points.len() % 2 == 0 {
                profile.points[mid].midpoint(profile.points[mid + 1])
            } else {
                profile.points[mid]
            };
            self.patches.insert(corner.vertex, corner.patch(profile));
        }
        let (lo, hi) = range(stem);
        self.add_edge(layout, corner, [lo, hi], point, bevel.width);
    }

    fn add_edge(
        &mut self,
        layout: &Layout,
        corner: Corner,
        heights: [f32; 2],
        point: Vec2,
        width: f32,
    ) {
        self.edges[corner.piece(layout).owner].push(JunctionEdge {
            edge: corner.edge,
            line: heights.map(|y| point.extend_y(y)),
            width,
        });
    }
}

fn listed_end(layout: &Layout, piece: &Piece, end: u8) -> bool {
    piece
        .wall
        .endpoint(end as usize)
        .distance(layout.ends[piece.owner][end as usize])
        <= CONNECT_TOLERANCE
}

/// Find corners of actual wall ends. Generated chord joins and the
/// smoothed seam of the separate corner-radius tool have no sharp edge.
fn covered_corners(layout: &Layout) -> Vec<Corner> {
    let mut corners = Vec::new();
    for (k, piece) in layout.pieces.iter().enumerate() {
        let connected = |end| {
            listed_end(layout, piece, end)
                && layout.pieces.iter().any(|other| {
                    other.id != piece.id
                        && project(
                            other.wall.start,
                            other.wall.end,
                            piece.wall.endpoint(end as usize),
                        )
                        .1 <= CONNECT_TOLERANCE
                })
        };
        if !(piece.first && connected(0) || piece.last && connected(1)) {
            continue;
        }
        for (foot, fp) in layout.base(k).iter().enumerate() {
            let n = fp.points.len();
            for (i, &point) in fp.points.iter().enumerate() {
                let prev = (i + n - 1) % n;
                let Some((end, left, cap, side)) = end_corner(fp, prev, i) else {
                    continue;
                };
                if fp.cover[cap].is_empty()
                    || !fp.cover[side].is_empty()
                    || !listed_end(layout, piece, end)
                {
                    continue;
                }
                let from_corner =
                    |edge| fp.points[if edge == prev { prev } else { (i + 1) % n }] - point;
                let (cap_direction, side_direction) = (from_corner(cap), from_corner(side));
                if cap_direction.length() > JOIN_EPS && side_direction.length() > JOIN_EPS {
                    corners.push(Corner {
                        vertex: (k, foot, i),
                        edge: WallEdge::Junction { end, left },
                        end,
                        point,
                        side: side_direction,
                        cap: cap_direction,
                        cap_first: cap == prev,
                    });
                }
            }
        }
    }
    corners
}

/// Locate a host face that continues past the stem's cap on this side.
fn t_host(layout: &Layout, corner: Corner) -> Option<(usize, f32)> {
    let stem = corner.piece(layout);
    let node = stem.wall.endpoint(corner.end as usize);
    let outward = -corner.cap.normalize();
    for (k, host) in layout.pieces.iter().enumerate() {
        let (along, distance) = project(host.wall.start, host.wall.end, node);
        if host.id == stem.id
            || distance > CONNECT_TOLERANCE
            || along <= CONNECT_TOLERANCE
            || host.wall.length() - along <= CONNECT_TOLERANCE
            || !covers(&host.wall, &stem.wall)
        {
            continue;
        }
        for fp in layout.base(k) {
            for (i, side) in fp.sides.iter().enumerate() {
                if !matches!(side, EdgeSide::Face(Face::Left | Face::Right)) {
                    continue;
                }
                let (a, b) = (fp.points[i], fp.points[(i + 1) % fp.points.len()]);
                let offset = |p: Vec2| (p - corner.point).perp_dot(outward).abs();
                if offset(a).max(offset(b)) > JOIN_EPS {
                    continue;
                }
                let (p, q) = (
                    (a - corner.point).dot(outward),
                    (b - corner.point).dot(outward),
                );
                if p.min(q) <= -corner.cap.length() + JOIN_EPS && p.max(q) > JOIN_EPS {
                    return Some((k, p.max(q)));
                }
            }
        }
    }
    None
}

fn limited(layout: &Layout, corner: Corner, limit: f32) -> Bevel {
    let mut bevel = layout.bevels[corner.piece(layout).owner][corner.edge.index()];
    bevel.width = bevel.width.min(limit);
    if bevel.width <= 1e-5 {
        bevel.enabled = false;
        bevel.width = 0.0;
    }
    bevel
}

/// Stop a profile short of the next junction on the same face. The two
/// bevels can each occupy less than half the shared run.
fn clear_length(point: Vec2, axis: Vec2, length: f32, corners: &[Corner]) -> f32 {
    corners
        .iter()
        .filter_map(|corner| {
            let offset = corner.point - point;
            let along = offset.dot(axis);
            (along > JOIN_EPS && offset.perp_dot(axis).abs() <= JOIN_EPS).then_some(along)
        })
        .fold(length, f32::min)
}

/// Both halves run from a tangent point towards exactly the same split
/// point on the miter, including when it falls inside a round segment.
fn split_profile(
    profile: &CornerProfile,
    origin: Vec2,
    seam: Vec2,
) -> Option<(Vec2, CornerProfile, CornerProfile)> {
    let signed = |p: Vec2| (p - origin).perp_dot(seam);
    for (i, pair) in profile.points.windows(2).enumerate() {
        let (a, b) = (signed(pair[0]), signed(pair[1]));
        if a * b > 0.0 || (a - b).abs() <= 1e-8 {
            continue;
        }
        let point = pair[0].lerp(pair[1], a / (a - b));
        let mut first = profile.points[..=i].to_vec();
        let mut second: Vec<_> = profile.points[i + 1..].iter().rev().copied().collect();
        let complete = |points: &mut Vec<Vec2>| {
            if points.last()?.distance(point) <= 1e-6 {
                *points.last_mut()? = point;
            } else {
                points.push(point);
            }
            (points.len() >= 2).then_some(CornerProfile {
                points: std::mem::take(points),
                centre: profile.centre,
            })
        };
        return Some((point, complete(&mut first)?, complete(&mut second)?));
    }
    None
}
