//! Roof planes over any simple outline. The outline is moved inward edge by
//! edge until nothing is left; the ground each edge sweeps is its roof face,
//! and the paths of the corners are the ridges, hips and valleys.
//!
//! Distances are worked out in steps: move every loop to the next moment
//! something meets, then tidy what met by joining points closer than
//! a millimetre and dropping edges that lie back to back. Several things meeting
//! at once, the normal case over right-angled plans, need no special care.
use bevy::math::DVec2;
use std::collections::HashMap;

/// Points closer than this are one. Where that leaves a roof unsound, as a
/// crowd of points about this far apart can, the next is tried.
const WELDS: [f64; 5] = [1e-3, 4e-3, 2e-4, 1e-2, 2e-2];
/// Longest outline taken.
pub(super) const MAX_EDGES: usize = 192;

/// How an edge of the outline carries the roof.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Rise {
    /// Slopes up from the edge.
    Slope,
    /// Stands upright: a gable, up to the distance given, and slopes from
    /// there on.
    Upright(f64),
}

/// A point of the roof in plan, and how far the outline had moved in when
/// it was reached.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Point {
    pub at: DVec2,
    pub run: f64,
}

/// Part of the roof over one edge between two of the stops.
#[derive(Clone, Debug)]
pub(super) struct Region {
    /// The edge of the outline, or `None` for a flat top.
    pub edge: Option<usize>,
    /// How many stops lie below it.
    pub band: usize,
    /// A gable: it stands upright and has no ground of its own.
    pub upright: bool,
    /// Point indices, counter-clockwise in plan.
    pub ring: Vec<usize>,
}

#[derive(Clone, Debug, Default)]
pub(super) struct Skeleton {
    pub points: Vec<Point>,
    pub regions: Vec<Region>,
    /// The outline as given, for the plane of each edge.
    outline: Vec<DVec2>,
    rises: Vec<Rise>,
}

/// A corner of a loop, and the outline edge that leaves it.
#[derive(Clone, Copy)]
struct Corner {
    point: usize,
    edge: usize,
}

const STUCK: &str =
    "This outline cannot carry the roof. Make fewer edges gables, or try a flat roof.";

impl Skeleton {
    /// `outline` runs counter-clockwise. `stops` are the distances, in
    /// order, where the roof changes its slope; it ends flat at `top`.
    pub fn new(
        outline: &[DVec2],
        rises: &[Rise],
        stops: &[f64],
        top: Option<f64>,
    ) -> Result<Self, &'static str> {
        let mut last = STUCK;
        for weld in WELDS {
            match Self::build(outline, rises, stops, top, weld) {
                Ok(s) if s.sound() => return Ok(s),
                Ok(_) => {}
                Err(e) => last = e,
            }
        }
        Err(last)
    }

    /// The regions tile the outline and share their inner borders.
    fn sound(&self) -> bool {
        let n = self.outline.len();
        let origin = self.outline[0];
        let whole: f64 = (0..n)
            .map(|i| (self.outline[i] - origin).perp_dot(self.outline[(i + 1) % n] - origin))
            .sum();
        let parts: f64 = self
            .regions
            .iter()
            .map(|r| area(&self.points, &r.ring))
            .sum();
        let mut pairs = HashMap::new();
        for r in &self.regions {
            for i in 0..r.ring.len() {
                *pairs
                    .entry((r.ring[i], r.ring[(i + 1) % r.ring.len()]))
                    .or_insert(0) += 1;
            }
        }
        (whole - parts).abs() <= 2e-3 * whole.max(20.0)
            && self
                .regions
                .iter()
                .all(|r| r.upright || area(&self.points, &r.ring) > -1e-3)
            && pairs.iter().all(|(&(a, b), &count)| {
                let outer = self.points[a].run == 0.0 && self.points[b].run == 0.0;
                count == 1 && (outer || pairs.contains_key(&(b, a)))
            })
    }

    fn build(
        outline: &[DVec2],
        rises: &[Rise],
        stops: &[f64],
        top: Option<f64>,
        weld: f64,
    ) -> Result<Self, &'static str> {
        let n = outline.len();
        if !(3..=MAX_EDGES).contains(&n) || rises.len() != n {
            return Err("This outline has too many edges for this roof.");
        }
        let normals: Vec<DVec2> = (0..n)
            .map(|i| {
                (outline[(i + 1) % n] - outline[i])
                    .normalize_or_zero()
                    .perp()
            })
            .collect();
        if normals.iter().any(|v| *v == DVec2::ZERO || !v.is_finite()) {
            return Err(STUCK);
        }
        let mut out = Self {
            points: outline.iter().map(|&at| Point { at, run: 0.0 }).collect(),
            regions: Vec::new(),
            outline: outline.to_vec(),
            rises: rises.to_vec(),
        };
        // Where each region's border runs, as directed pairs of points. A
        // pair and its opposite lie inside the region and cancel.
        let mut borders: HashMap<(usize, usize, bool), Vec<(usize, usize)>> = HashMap::new();
        let mut loops = vec![
            (0..n)
                .map(|i| Corner { point: i, edge: i })
                .collect::<Vec<_>>(),
        ];
        let mut run = 0.0f64;
        let mut events: Vec<f64> = stops
            .iter()
            .copied()
            .chain(rises.iter().filter_map(|r| match r {
                Rise::Upright(until) if until.is_finite() => Some(*until),
                _ => None,
            }))
            .chain(top)
            .filter(|t| *t > 1e-9)
            .collect();
        events.sort_by(f64::total_cmp);
        for _ in 0..12 * n + 60 {
            if loops.is_empty() {
                break;
            }
            if top.is_some_and(|t| run >= t - 1e-9) {
                let band = stops.iter().filter(|s| **s <= run + 1e-9).count();
                for ring in loops.drain(..) {
                    out.regions.push(Region {
                        edge: None,
                        band,
                        upright: false,
                        ring: ring.iter().map(|c| c.point).collect(),
                    });
                }
                break;
            }
            let speed = |edge: usize| match rises[edge] {
                Rise::Upright(until) if run < until - 1e-9 => 0.0,
                _ => 1.0,
            };
            let moves: Vec<Vec<DVec2>> = loops
                .iter()
                .map(|ring| {
                    (0..ring.len())
                        .map(|i| {
                            let before = ring[(i + ring.len() - 1) % ring.len()].edge;
                            let after = ring[i].edge;
                            velocity(
                                (normals[before], speed(before)),
                                (normals[after], speed(after)),
                            )
                        })
                        .collect()
                })
                .collect();
            let mut step = events
                .iter()
                .find(|t| **t > run + 1e-9)
                .map_or(f64::INFINITY, |t| t - run);
            step = step.min(next_meeting(
                &out.points,
                &loops,
                &moves,
                &normals,
                &speed,
                weld,
            ));
            if !step.is_finite() {
                return Err(STUCK);
            }
            let band = stops.iter().filter(|s| **s <= run + 1e-9).count();
            let after = run + step;
            // Move, and join what met.
            let mut arrived: Vec<Vec<usize>> = Vec::with_capacity(loops.len());
            let first = out.points.len();
            for (ring, moves) in loops.iter().zip(&moves) {
                let mut row = Vec::with_capacity(ring.len());
                for (corner, v) in ring.iter().zip(moves) {
                    let at = out.points[corner.point].at + *v * step;
                    if !at.is_finite() {
                        return Err(STUCK);
                    }
                    let known = (first..out.points.len())
                        .find(|&i| out.points[i].at.distance_squared(at) < weld * weld);
                    row.push(known.unwrap_or_else(|| {
                        out.points.push(Point { at, run: after });
                        out.points.len() - 1
                    }));
                }
                arrived.push(row);
            }
            // Each moved edge as the points on it, those it ran into
            // included.
            let met = first..out.points.len();
            let mut edges: Vec<(usize, usize, usize)> = Vec::new();
            for (ring, row) in loops.iter().zip(&arrived) {
                for i in 0..ring.len() {
                    let j = (i + 1) % ring.len();
                    let edge = ring[i].edge;
                    let (a, b) = (row[i], row[j]);
                    let mut chain = vec![a];
                    if a != b {
                        let (p, q) = (out.points[a].at, out.points[b].at);
                        let along = q - p;
                        let length = along.length();
                        let mut on: Vec<(f64, usize)> = met
                            .clone()
                            .filter(|&k| k != a && k != b)
                            .filter_map(|k| {
                                let d = out.points[k].at - p;
                                let s = d.dot(along) / length;
                                let off = d.perp_dot(along) / length;
                                (off.abs() < weld && s > 0.0 && s < length).then_some((s, k))
                            })
                            .collect();
                        on.sort_by(|x, y| x.0.total_cmp(&y.0));
                        chain.extend(on.iter().map(|x| x.1));
                        chain.push(b);
                    }
                    let border = borders.entry((edge, band, speed(edge) == 0.0)).or_default();
                    let (c, d) = (ring[i].point, ring[j].point);
                    let mut add = |a: usize, b: usize| {
                        if a != b {
                            border.push((a, b));
                        }
                    };
                    add(c, d);
                    add(d, b);
                    for pair in chain.windows(2).rev() {
                        add(pair[1], pair[0]);
                    }
                    add(a, c);
                    edges.extend(chain.windows(2).map(|w| (w[0], w[1], edge)));
                }
            }
            loops = tidy(&out.points, edges, weld).ok_or(STUCK)?;
            run = after;
        }
        if !loops.is_empty() {
            return Err(STUCK);
        }
        let mut keys: Vec<_> = borders.keys().copied().collect();
        keys.sort_unstable();
        for key in keys {
            let rings = chain(borders.remove(&key).unwrap_or_default()).ok_or(STUCK)?;
            out.regions.extend(rings.into_iter().map(|ring| Region {
                edge: Some(key.0),
                band: key.1,
                upright: key.2,
                ring,
            }));
        }
        out.simplify(weld);
        Ok(out)
    }

    /// Farthest the outline moved.
    pub fn reach(&self) -> f64 {
        self.points.iter().fold(0.0, |m, p| m.max(p.run))
    }

    /// How far the outline has moved when `edge` passes `p`, with the
    /// distance per metre of plan as its gradient.
    pub fn run_at(&self, edge: usize, p: DVec2) -> (f64, DVec2) {
        let n = self.outline.len();
        let normal = (self.outline[(edge + 1) % n] - self.outline[edge])
            .normalize_or_zero()
            .perp();
        let late = match self.rises[edge] {
            Rise::Upright(until) if until.is_finite() => until,
            _ => 0.0,
        };
        (normal.dot(p - self.outline[edge]) + late, normal)
    }

    /// Takes out the points that only mark where something met elsewhere.
    fn simplify(&mut self, weld: f64) {
        let mut around: HashMap<usize, Vec<(usize, usize)>> = HashMap::new();
        for r in &self.regions {
            let n = r.ring.len();
            for i in 0..n {
                around
                    .entry(r.ring[i])
                    .or_default()
                    .push((r.ring[(i + n - 1) % n], r.ring[(i + 1) % n]));
            }
        }
        let mut order: Vec<_> = around.keys().copied().collect();
        order.sort_unstable();
        let mut gone = Vec::new();
        for k in order {
            if k < self.outline.len() {
                continue;
            }
            let sides = &around[&k];
            let (a, b) = sides[0];
            if a == b
                || !sides
                    .iter()
                    .all(|&(x, y)| (x, y) == (a, b) || (x, y) == (b, a))
            {
                continue;
            }
            let [p, q, r] = [a, k, b].map(|i| {
                let v = self.points[i];
                v.at.extend(v.run)
            });
            let line = (r - p).normalize_or_zero();
            let d = q - p;
            if (d - line * d.dot(line)).length() > weld * 0.5
                || d.dot(line) < 0.0
                || d.dot(line) > p.distance(r)
            {
                continue;
            }
            // Its neighbours now lie next to each other.
            for (end, other) in [(a, b), (b, a)] {
                if let Some(list) = around.get_mut(&end) {
                    for pair in list {
                        if pair.0 == k {
                            pair.0 = other;
                        }
                        if pair.1 == k {
                            pair.1 = other;
                        }
                    }
                }
            }
            around.remove(&k);
            gone.push(k);
        }
        for r in &mut self.regions {
            r.ring.retain(|k| !gone.contains(k));
        }
        self.regions.retain(|r| r.ring.len() >= 3);
    }
}

/// Twice the area a ring encloses in plan, positive counter-clockwise.
pub(super) fn area(points: &[Point], ring: &[usize]) -> f64 {
    let origin = points[ring[0]].at;
    (0..ring.len())
        .map(|i| {
            let a = points[ring[i]].at - origin;
            let b = points[ring[(i + 1) % ring.len()]].at - origin;
            a.perp_dot(b)
        })
        .sum()
}

/// How the corner between two moving lines moves.
fn velocity((n, s): (DVec2, f64), (m, t): (DVec2, f64)) -> DVec2 {
    let det = n.perp_dot(m);
    if det.abs() < 1e-4 {
        // One line runs on from the other.
        return (n * s + m * t) * 0.5;
    }
    DVec2::new(s * m.y - t * n.y, t * n.x - s * m.x) / det
}

/// Time until an edge is gone or a corner runs into another edge.
fn next_meeting(
    points: &[Point],
    loops: &[Vec<Corner>],
    moves: &[Vec<DVec2>],
    normals: &[DVec2],
    speed: &impl Fn(usize) -> f64,
    weld: f64,
) -> f64 {
    let mut soonest = f64::INFINITY;
    for (ring, v) in loops.iter().zip(moves) {
        for i in 0..ring.len() {
            let j = (i + 1) % ring.len();
            let along = points[ring[j].point].at - points[ring[i].point].at;
            let length = along.length();
            let rate = (v[j] - v[i]).dot(along) / length;
            if rate < -1e-9 {
                soonest = soonest.min(length / -rate);
            }
        }
    }
    for (a, (ring, v)) in loops.iter().zip(moves).enumerate() {
        for i in 0..ring.len() {
            let before = ring[(i + ring.len() - 1) % ring.len()];
            // Only a corner that points inward can meet an edge first.
            if normals[before.edge].perp_dot(normals[ring[i].edge]) > 1e-9 {
                continue;
            }
            let p = points[ring[i].point].at;
            for (b, (other, w)) in loops.iter().zip(moves).enumerate() {
                for j in 0..other.len() {
                    let k = (j + 1) % other.len();
                    if a == b && (i == j || i == k)
                        || other[j].point == ring[i].point
                        || other[k].point == ring[i].point
                    {
                        continue;
                    }
                    let normal = normals[other[j].edge];
                    let from = points[other[j].point].at;
                    let gap = normal.dot(p - from);
                    let rate = normal.dot(v[i]) - speed(other[j].edge);
                    if gap < -weld || rate > -1e-9 {
                        continue;
                    }
                    let t = gap.max(0.0) / -rate;
                    if t >= soonest {
                        continue;
                    }
                    let hit = p + v[i] * t;
                    let (s, e) = (from + w[j] * t, points[other[k].point].at + w[k] * t);
                    let along = (e - s).normalize_or_zero();
                    let at = (hit - s).dot(along);
                    if at > -weld && at < s.distance(e) + weld {
                        soonest = t;
                    }
                }
            }
        }
    }
    soonest
}

/// Drops edges lying back to back, and walks the rest into loops that
/// touch but never cross.
fn tidy(
    points: &[Point],
    edges: Vec<(usize, usize, usize)>,
    weld: f64,
) -> Option<Vec<Vec<Corner>>> {
    let mut count: HashMap<(usize, usize), Vec<usize>> = HashMap::new();
    for (a, b, edge) in edges {
        if let Some(back) = count.get_mut(&(b, a))
            && back.pop().is_some()
        {
            continue;
        }
        count.entry((a, b)).or_default().push(edge);
    }
    let mut leaving: HashMap<usize, Vec<(usize, usize)>> = HashMap::new();
    let mut keys: Vec<_> = count.into_iter().filter(|(_, e)| !e.is_empty()).collect();
    keys.sort_unstable();
    for ((a, b), edges) in keys {
        for edge in edges {
            leaving.entry(a).or_default().push((b, edge));
        }
    }
    let mut loops = Vec::new();
    let mut starts: Vec<_> = leaving.keys().copied().collect();
    starts.sort_unstable();
    for start in starts {
        while let Some((mut to, edge)) = leaving.get_mut(&start).and_then(Vec::pop) {
            let mut ring = vec![Corner { point: start, edge }];
            let mut from = start;
            while to != start {
                let options = leaving.get_mut(&to).filter(|o| !o.is_empty())?;
                let back = points[from].at - points[to].at;
                // The first way out going clockwise from where we came in
                // keeps the ground on the left in one piece.
                let turn = |p: usize| {
                    let d = points[p].at - points[to].at;
                    let angle = d.perp_dot(back).atan2(d.dot(back));
                    if angle <= 1e-12 {
                        angle + std::f64::consts::TAU
                    } else {
                        angle
                    }
                };
                let best = (0..options.len())
                    .min_by(|&x, &y| turn(options[x].0).total_cmp(&turn(options[y].0)))?;
                let (next, edge) = options.swap_remove(best);
                ring.push(Corner { point: to, edge });
                from = to;
                to = next;
                if ring.len() > 8192 {
                    return None;
                }
            }
            let rows: Vec<usize> = ring.iter().map(|c| c.point).collect();
            if ring.len() >= 3 && area(points, &rows) > weld * weld {
                loops.push(ring);
            }
        }
    }
    Some(loops)
}

/// The rings a set of directed pairs runs around, inner pairs cancelled.
fn chain(pairs: Vec<(usize, usize)>) -> Option<Vec<Vec<usize>>> {
    let mut left: HashMap<(usize, usize), i32> = HashMap::new();
    for (a, b) in pairs {
        if let Some(n) = left.get_mut(&(b, a)).filter(|n| **n > 0) {
            *n -= 1;
        } else {
            *left.entry((a, b)).or_default() += 1;
        }
    }
    let mut next: HashMap<usize, Vec<usize>> = HashMap::new();
    let mut keys: Vec<_> = left.into_iter().filter(|(_, n)| *n > 0).collect();
    keys.sort_unstable();
    for ((a, b), n) in keys {
        for _ in 0..n {
            next.entry(a).or_default().push(b);
        }
    }
    let mut rings = Vec::new();
    let mut starts: Vec<_> = next.keys().copied().collect();
    starts.sort_unstable();
    for start in starts {
        while let Some(first) = next.get_mut(&start).and_then(Vec::pop) {
            let mut ring = vec![start];
            let mut at = first;
            while at != start {
                // Pinched to a point: that part is a ring of its own.
                if let Some(i) = ring.iter().position(|&p| p == at) {
                    let cut: Vec<_> = ring.drain(i..).collect();
                    if cut.len() >= 3 {
                        rings.push(cut);
                    }
                }
                ring.push(at);
                at = next.get_mut(&at).and_then(Vec::pop)?;
            }
            if ring.len() >= 3 {
                rings.push(ring);
            }
        }
    }
    Some(rings)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    fn rect(w: f64, d: f64) -> Vec<DVec2> {
        poly(&[(0., 0.), (w, 0.), (w, d), (0., d)])
    }
    fn poly(p: &[(f64, f64)]) -> Vec<DVec2> {
        p.iter().map(|&(x, y)| DVec2::new(x, y)).collect()
    }

    pub(crate) fn outlines() -> Vec<(&'static str, Vec<DVec2>)> {
        vec![
            ("square", rect(5., 5.)),
            ("rectangle", rect(9., 5.)),
            (
                "even L",
                poly(&[(0., 0.), (8., 0.), (8., 4.), (4., 4.), (4., 8.), (0., 8.)]),
            ),
            (
                "uneven L",
                poly(&[(0., 0.), (9., 0.), (9., 3.), (5., 3.), (5., 8.), (0., 8.)]),
            ),
            (
                "T",
                poly(&[
                    (0., 0.),
                    (10., 0.),
                    (10., 4.),
                    (7., 4.),
                    (7., 9.),
                    (3., 9.),
                    (3., 4.),
                    (0., 4.),
                ]),
            ),
            (
                "U",
                poly(&[
                    (0., 0.),
                    (11., 0.),
                    (11., 8.),
                    (7., 8.),
                    (7., 4.),
                    (4., 4.),
                    (4., 8.),
                    (0., 8.),
                ]),
            ),
            (
                "plus",
                poly(&[
                    (3., 0.),
                    (6., 0.),
                    (6., 3.),
                    (9., 3.),
                    (9., 6.),
                    (6., 6.),
                    (6., 9.),
                    (3., 9.),
                    (3., 6.),
                    (0., 6.),
                    (0., 3.),
                    (3., 3.),
                ]),
            ),
            (
                "H",
                poly(&[
                    (0., 0.),
                    (3., 0.),
                    (3., 3.),
                    (7., 3.),
                    (7., 0.),
                    (10., 0.),
                    (10., 9.),
                    (7., 9.),
                    (7., 6.),
                    (3., 6.),
                    (3., 9.),
                    (0., 9.),
                ]),
            ),
            (
                "stepped",
                poly(&[
                    (0., 0.),
                    (12., 0.),
                    (12., 5.),
                    (9., 5.),
                    (9., 6.5),
                    (5., 6.5),
                    (5., 8.),
                    (0., 8.),
                ]),
            ),
            (
                "round",
                (0..32)
                    .map(|i| DVec2::from_angle(f64::from(i) * std::f64::consts::TAU / 32.) * 4.)
                    .collect(),
            ),
            (
                "slanted",
                poly(&[(0., 0.), (9., 1.), (11., 6.), (6., 5.), (4., 9.), (-1., 7.)]),
            ),
        ]
    }

    /// A repeatable stream of numbers from 0 to 1.
    pub(crate) struct Dice(pub u64);
    impl Dice {
        pub fn roll(&mut self) -> f64 {
            self.0 = self
                .0
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (self.0 >> 33) as f64 / (1u64 << 31) as f64
        }
    }

    /// Checks what every roof has to keep: the regions tile the outline and
    /// share their inner borders.
    fn sound(name: &str, outline: &[DVec2], s: &Skeleton) -> Result<(), String> {
        let whole: f64 = (0..outline.len())
            .map(|i| outline[i].perp_dot(outline[(i + 1) % outline.len()]))
            .sum();
        let parts: f64 = s
            .regions
            .iter()
            .map(|r| area(&s.points, &r.ring))
            .sum::<f64>();
        if (whole - parts).abs() > 2e-3 * whole.max(20.0) {
            return Err(format!("{name}: covers {parts} of {whole}"));
        }
        let mut pairs: HashMap<(usize, usize), i32> = HashMap::new();
        for r in &s.regions {
            if !r.upright && area(&s.points, &r.ring) < -1e-3 {
                return Err(format!("{name}: a face is inside out"));
            }
            for i in 0..r.ring.len() {
                *pairs
                    .entry((r.ring[i], r.ring[(i + 1) % r.ring.len()]))
                    .or_default() += 1;
            }
        }
        for (&(a, b), &n) in &pairs {
            if n != 1 {
                return Err(format!("{name}: a border is used {n} times"));
            }
            let outer = s.points[a].run == 0.0 && s.points[b].run == 0.0;
            if !outer && !pairs.contains_key(&(b, a)) {
                return Err(format!("{name}: an open border"));
            }
        }
        for r in s.regions.iter().filter(|r| !r.upright) {
            let Some(edge) = r.edge else { continue };
            for &k in &r.ring {
                let p = s.points[k];
                let off = s.run_at(edge, p.at).0 - p.run;
                if off.abs() > 0.02 {
                    return Err(format!("{name}: a face is bent by {off}"));
                }
            }
        }
        Ok(())
    }

    fn placed(
        outline: &[DVec2],
        angle: f64,
        shift: DVec2,
        dice: &mut Dice,
        shake: f64,
    ) -> Vec<DVec2> {
        outline
            .iter()
            .map(|p| {
                let q = DVec2::from_angle(angle).rotate(*p) + shift;
                // Plans arrive in single precision.
                (q + DVec2::new(dice.roll() - 0.5, dice.roll() - 0.5) * shake)
                    .as_vec2()
                    .as_dvec2()
            })
            .collect()
    }

    #[test]
    fn hips_cover_every_outline() {
        let mut dice = Dice(7);
        let mut bad = Vec::new();
        for (name, outline) in outlines() {
            for angle in [0.0, 0.4, 1.9, 3.3] {
                for shift in [DVec2::ZERO, DVec2::new(812.3, -455.1)] {
                    for shake in [0.0, 1e-4, 1e-3, 1e-2] {
                        for stops in [&[][..], &[0.3, 0.9][..]] {
                            for top in [None, Some(1.1)] {
                                let p = placed(&outline, angle, shift, &mut dice, shake);
                                let case =
                                    format!("{name} {angle} {shift} {shake} {stops:?} {top:?}");
                                let made =
                                    Skeleton::new(&p, &vec![Rise::Slope; p.len()], stops, top);
                                match made {
                                    Ok(s) => bad.extend(sound(&case, &p, &s).err()),
                                    Err(e) => bad.push(format!("{case}: {e}")),
                                }
                            }
                        }
                    }
                }
            }
        }
        assert!(
            bad.is_empty(),
            "{} bad\n{}",
            bad.len(),
            bad[..bad.len().min(12)].join("\n")
        );
    }

    /// Right-angled outlines grown from blocks on a grid.
    pub(crate) fn random_plan(dice: &mut Dice) -> Vec<DVec2> {
        const N: usize = 7;
        loop {
            let mut on = [[false; N]; N];
            for _ in 0..2 + (dice.roll() * 3.) as usize {
                let (x, y) = ((dice.roll() * 5.) as usize, (dice.roll() * 5.) as usize);
                let (w, h) = (
                    2 + (dice.roll() * 4.) as usize,
                    2 + (dice.roll() * 4.) as usize,
                );
                for row in on.iter_mut().take((y + h).min(N)).skip(y) {
                    for cell in row.iter_mut().take((x + w).min(N)).skip(x) {
                        *cell = true;
                    }
                }
            }
            let at = |x: i32, y: i32| {
                (0..N as i32).contains(&x)
                    && (0..N as i32).contains(&y)
                    && on[y as usize][x as usize]
            };
            let mut next = HashMap::new();
            let mut twice = false;
            let mut add = |a: (i32, i32), b: (i32, i32)| twice |= next.insert(a, b).is_some();
            for y in 0..N as i32 {
                for x in 0..N as i32 {
                    if !at(x, y) {
                        continue;
                    }
                    if !at(x, y - 1) {
                        add((x, y), (x + 1, y));
                    }
                    if !at(x + 1, y) {
                        add((x + 1, y), (x + 1, y + 1));
                    }
                    if !at(x, y + 1) {
                        add((x + 1, y + 1), (x, y + 1));
                    }
                    if !at(x - 1, y) {
                        add((x, y + 1), (x, y));
                    }
                }
            }
            if twice {
                continue;
            }
            let start = *next.keys().min().unwrap();
            let (mut p, mut ring) = (start, vec![]);
            loop {
                ring.push(p);
                p = next[&p];
                if p == start {
                    break;
                }
            }
            // One outline, without holes.
            if ring.len() != next.len() {
                continue;
            }
            let k = ring.len();
            // Uneven bays, but some of them alike.
            let bays: Vec<f64> = (0..=N)
                .scan(0.0, |x, _| {
                    let now = *x;
                    *x += [1.0, 1.0, 1.5, 0.8][(dice.roll() * 4.) as usize];
                    Some(now)
                })
                .collect();
            return (0..k)
                .filter(|&i| {
                    let (a, b, c) = (ring[(i + k - 1) % k], ring[i], ring[(i + 1) % k]);
                    (b.0 - a.0) * (c.1 - b.1) != (b.1 - a.1) * (c.0 - b.0)
                })
                .map(|i| DVec2::new(bays[ring[i].0 as usize], bays[ring[i].1 as usize]))
                .collect();
        }
    }

    #[test]
    fn hips_cover_random_plans() {
        let mut dice = Dice(42);
        let mut bad = Vec::new();
        for i in 0..1500 {
            let plan = random_plan(&mut dice);
            let angle = if i % 3 == 0 { dice.roll() * 6. } else { 0.0 };
            let shake = [0.0, 1e-3, 2e-2][i % 3];
            let p = placed(&plan, angle, DVec2::new(31.7, -12.9), &mut dice, shake);
            match Skeleton::new(&p, &vec![Rise::Slope; p.len()], &[0.35], None) {
                Ok(s) => bad.extend(sound(&format!("plan {i}"), &p, &s).err()),
                Err(e) => bad.push(format!("plan {i}: {e} {plan:?}")),
            }
        }
        assert!(
            bad.is_empty(),
            "{} bad\n{}",
            bad.len(),
            bad[..bad.len().min(12)].join("\n")
        );
    }

    #[test]
    fn gables_stand_on_the_ends() {
        let p = rect(9., 5.);
        let g = Rise::Upright(f64::INFINITY);
        let s = Skeleton::new(&p, &[Rise::Slope, g, Rise::Slope, g], &[], None).unwrap();
        sound("gable", &p, &s).unwrap();
        let faces: Vec<_> = s.regions.iter().filter(|r| !r.upright).collect();
        assert_eq!(faces.len(), 2);
        assert!(faces.iter().all(|r| r.ring.len() == 4), "{faces:?}");
        assert!((s.reach() - 2.5).abs() < 1e-6);
        // One eave only is a lean-to.
        let s = Skeleton::new(&p, &[Rise::Slope, g, g, g], &[], None).unwrap();
        sound("lean-to", &p, &s).unwrap();
        assert!((s.reach() - 5.).abs() < 1e-6);
        // Upright halfway, then sloping: a clipped gable.
        let half = Rise::Upright(1.5);
        let s = Skeleton::new(&p, &[Rise::Slope, half, Rise::Slope, half], &[], None).unwrap();
        sound("clipped gable", &p, &s).unwrap();
        assert_eq!(s.regions.iter().filter(|r| !r.upright).count(), 4);
        // Nothing can close a roof without eaves.
        assert!(Skeleton::new(&p, &[g; 4], &[], None).is_err());
    }
}
