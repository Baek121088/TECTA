//! Tracery: rose windows and pointed windows of several lights, as moulded
//! stone bars round panes of glass.

use bevy::prelude::*;
use std::f32::consts::{PI, TAU};

use super::shape::{arch, band, moulding, slab};
use super::{Kind, Piece, Value, part};
use crate::solid::{Solid, triangles};

/// Half the thickness of the glass.
const PANE_HALF: f32 = 0.01;

/// Whether a corner lies on a face of the panes, as they were cut before
/// [`stagger`].
pub(super) fn on_pane(p: Vec3) -> bool {
    (p.z.abs() - PANE_HALF).abs() < 1e-5
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TraceryKind {
    /// A round window of petals about a hub.
    Rose,
    /// A pointed or round-headed window of upright lights.
    Lights,
}

impl Value for TraceryKind {
    fn number(self) -> f32 {
        match self {
            Self::Rose => 0.0,
            Self::Lights => 1.0,
        }
    }
    fn of(number: f32) -> Self {
        if number < 0.5 {
            Self::Rose
        } else {
            Self::Lights
        }
    }
}

part! {
    /// The window stands in the plane z = 0 on the middle of its sill (the
    /// lowest point of a rose), as deep on one side as on the other.
    Tracery {
        kind: TraceryKind = TraceryKind::Lights, Kind::Choice(&["Rose", "Lights"]), 0.0..=1.0, "", "A round rose or a window of upright lights";
        width: f32 = 1.6, Kind::Metres, 0.3..=30.0, "W", "Width, or the diameter of a rose";
        height: f32 = 2.8, Kind::Metres, 0.4..=60.0, "H", "Height of a window of lights, from sill to point";
        head: f32 = 0.9, Kind::Ratio, 0.5..=1.5, "Head", "Height of the arched head over the width: 0.5 is round, more is sharper";
        lights: u32 = 2, Kind::Count, 1..=8, "Lights", "Upright lights side by side; an even number is grouped in pairs";
        petals: u32 = 12, Kind::Count, 3..=24, "Petals", "Petals round the hub of a rose";
        rings: u32 = 2, Kind::Count, 1..=3, "Rings", "Rings of petals; the outer ones have twice as many";
        hub: f32 = 0.18, Kind::Ratio, 0.05..=0.5, "Hub", "Size of the hub in the middle of a rose, against its radius";
        foils: u32 = 4, Kind::Count, 0..=8, "Foils", "Leaves in every small circle: 3 a trefoil, 4 a quatrefoil; below 3 none";
        frame: f32 = 0.12, Kind::Metres, 0.03..=2.0, "Frame", "Width of the surround";
        bar: f32 = 0.06, Kind::Metres, 0.02..=1.0, "Bar", "Width of the bars";
        depth: f32 = 0.22, Kind::Metres, 0.1..=3.0, "Depth", "Depth of the stone, front to back";
        glass: bool = true, Kind::Switch, 0.0..=1.0, "Glass", "Panes of glass; assign their material as Secondary";
        colour: u32 = 1, Kind::Choice(&["Plain", "Blue and red", "Gold and green"]), 0.0..=2.0, "", "Colours of the panes, over their material";
        detail: u32 = 8, Kind::Count, 2..=16, "Detail", "How finely curves are cut";
    }
}

/// Colours of neighbouring panes, linear.
const PALETTES: [&[[f32; 4]]; 3] = [
    &[[1.0, 1.0, 1.0, 1.0]],
    &[
        [0.02, 0.07, 0.42, 1.0],
        [0.42, 0.015, 0.03, 1.0],
        [0.03, 0.16, 0.5, 1.0],
        [0.2, 0.02, 0.24, 1.0],
        [0.02, 0.05, 0.3, 1.0],
    ],
    &[
        [0.62, 0.36, 0.05, 1.0],
        [0.05, 0.24, 0.09, 1.0],
        [0.7, 0.5, 0.16, 1.0],
        [0.03, 0.2, 0.22, 1.0],
        [0.45, 0.16, 0.03, 1.0],
    ],
];

/// Stone bars and panes as they are gathered.
struct Work<'a> {
    window: &'a Tracery,
    pieces: Vec<Piece>,
    /// Arches of lights so far.
    heads: u32,
}

/// How wide and deep a bar is, against the main ones.
#[derive(Clone, Copy)]
struct Order(f32, f32);
const MAIN: Order = Order(1.0, 0.82);
const SMALL: Order = Order(0.75, 0.66);
const LEAF: Order = Order(0.6, 0.5);

impl Work<'_> {
    fn half(&self, order: Order) -> (f32, f32) {
        (
            self.window.bar * 0.5 * order.0,
            self.window.depth * 0.5 * order.1,
        )
    }

    fn stone(&mut self, section: &[Vec2], closed: bool, curve: impl Fn(f32) -> Vec<Vec2>) {
        self.pieces
            .push(Piece::stone(band(section, curve, closed, |p, z| {
                Vec3::new(p.x, p.y, z)
            })));
    }

    fn line(&mut self, a: Vec2, b: Vec2, order: Order) {
        let (w, d) = self.half(order);
        let across = (b - a).normalize_or_zero().perp();
        if across != Vec2::ZERO {
            self.stone(&moulding(-w, w, d), false, |o| {
                vec![a + across * o, b + across * o]
            });
        }
    }

    /// Points round a circle of radius `r`.
    fn turns(&self, r: f32) -> usize {
        let per = self.window.detail.max(2) as f32;
        // Larger circles need more, the smallest at least a dozen.
        let n = ((r / self.window.width).sqrt() * per * 12.0).clamp(12.0, 128.0) as usize;
        // In fours, so that a circle is as wide and high as it should be.
        n.next_multiple_of(4)
    }

    /// Moves the last piece. Points alone move, after it is built, so that it
    /// is cut into the same faces.
    fn shift(&mut self, by: Vec2) {
        if let Some(piece) = self.pieces.last_mut() {
            piece.solid.0.iter_mut().for_each(|p| *p += by.extend(0.0));
        }
    }

    /// Moves the ends of the last piece, an upright about `middle`, apart.
    fn lengthen(&mut self, middle: f32, by: f32) {
        if let Some(piece) = self.pieces.last_mut() {
            let out = |p: &mut Vec3| p.y += by.copysign(p.y - middle);
            piece.solid.0.iter_mut().for_each(out);
        }
    }

    fn circle(&mut self, c: Vec2, r: f32, order: Order) {
        let (w, d) = self.half(order);
        let w = w.min(r * 0.45);
        let n = self.turns(r);
        self.stone(&moulding(-w, w, d), true, |o| ring(c, r + o, n));
    }

    /// Leaves inside a circle: arcs that touch it and meet in cusps.
    fn foils(&mut self, c: Vec2, r: f32, turn: f32) {
        let m = self.window.foils;
        let (w, d) = self.half(LEAF);
        let inner = r - self.half(SMALL).0;
        if m < 3 || inner < w * 5.0 {
            return;
        }
        let s = (PI / m as f32).sin();
        let lobe = inner * s / (1.0 + s);
        let n = (self.turns(lobe) * 2 / 3).max(8);
        // Leaves reach a hair into the circle's bar, or their faces would lie
        // in one plane with its.
        let grow = 1.0 + STEP / inner;
        let reach = PI * 0.5 + PI / m as f32;
        for i in 0..m {
            let axis = turn + TAU * i as f32 / m as f32;
            let centre = c + Vec2::from_angle(axis) * (inner - lobe);
            // The stone lies outside the leaf, so the cusps are sharp.
            self.stone(&moulding(0.0, w * 1.6, d), false, |o| {
                (0..=n)
                    .map(|k| {
                        let a = axis - reach + 2.0 * reach * k as f32 / n as f32;
                        centre + Vec2::from_angle(a) * (lobe + o)
                    })
                    .collect()
            });
            widen(&mut self.pieces, c, grow);
        }
    }

    /// A pane over an outline, coloured by its number.
    fn pane(&mut self, outline: &[Vec2], number: usize) {
        if !self.window.glass {
            return;
        }
        let palette = PALETTES[(self.window.colour as usize).min(PALETTES.len() - 1)];
        self.pieces.push(Piece {
            solid: slab(outline, -PANE_HALF, PANE_HALF, |p, z| {
                Vec3::new(p.x, p.y, z)
            }),
            second: Some(palette[number % palette.len()]),
        });
    }

    /// Fills what is left of a head with circles, largest first. `edges`
    /// are the centre lines of the bars round it.
    fn circles(&mut self, within: Rect, edges: &[Vec<Vec2>], most: usize) {
        let mut round: Vec<(Vec2, f32)> = Vec::new();
        let least = self.window.bar * 1.8;
        for _ in 0..most {
            let room = |p: Vec2| {
                let sides = edges.iter().map(|line| depth_in(p, line));
                let others = round.iter().map(|(c, r)| p.distance(*c) - r);
                sides.chain(others).fold(f32::INFINITY, f32::min)
            };
            let Some((c, r)) = largest(within, room).filter(|(_, r)| *r > least) else {
                return;
            };
            self.circle(c, r, SMALL);
            self.foils(c, r, PI * 0.5);
            round.push((c, r));
        }
    }
}

/// How much shallower each level of [`stagger`] is, on either face.
const STEP: f32 = 0.0002;

/// A piece's front faces: their height over the window's plane, their
/// triangles and the box round those.
struct Front {
    z: f32,
    triangles: Vec<[Vec2; 3]>,
    bounds: Rect,
}

fn front(solid: &Solid) -> Front {
    let z = solid.0.iter().fold(0.0f32, |m, p| m.max(p.z));
    let mut out = Front {
        z,
        triangles: Vec::new(),
        bounds: Rect::EMPTY,
    };
    for face in &solid.1 {
        let p: Vec<Vec3> = face.iter().map(|&i| solid.0[i as usize]).collect();
        if p.iter().all(|p| p.z > z - 1e-5) {
            for t in triangles(&p).1 {
                let t = t.map(|i| p[i].truncate());
                for p in t {
                    out.bounds = out.bounds.union_point(p);
                }
                out.triangles.push(t);
            }
        }
    }
    out
}

/// Whether two triangles lie over each other by more than `least`; below 0,
/// triangles that only meet count too.
fn overlap(a: &[Vec2; 3], b: &[Vec2; 3], least: f32) -> bool {
    [a, b].iter().all(|t| {
        (0..3).all(|k| {
            let Some(axis) = (t[(k + 1) % 3] - t[k]).perp().try_normalize() else {
                return true;
            };
            let span = |t: &[Vec2; 3]| {
                let d = t.map(|p| p.dot(axis));
                (d[0].min(d[1]).min(d[2]), d[0].max(d[1]).max(d[2]))
            };
            let ((a0, a1), (b0, b1)) = (span(a), span(b));
            a1.min(b1) - a0.max(b0) > least
        })
    })
}

/// Bars run into each other, and panes meet along curves cut into different
/// chords. Those of one depth that lie over one another are made a little
/// shallower in turn, or their faces would flicker. Only points move, so a
/// saved mesh still matches its settings face for face.
fn stagger(pieces: &mut [Piece]) {
    let mut placed: Vec<(Front, usize)> = Vec::new();
    for piece in pieces {
        let new = front(&piece.solid);
        // Panes meeting edge to edge would share it between four triangles.
        let least = if piece.second.is_some() { -1e-4 } else { 5e-4 };
        let mut taken: Vec<usize> = Vec::new();
        for (old, level) in &placed {
            let apart = (old.z - new.z).abs() > 1e-5
                || taken.contains(level)
                || old.bounds.inflate(1e-4).intersect(new.bounds).is_empty();
            if !apart
                && new
                    .triangles
                    .iter()
                    .any(|a| old.triangles.iter().any(|b| overlap(a, b, least)))
            {
                taken.push(*level);
            }
        }
        let level = (0..).find(|l| !taken.contains(l)).unwrap_or(0);
        if level > 0 {
            let k = (new.z - level as f32 * STEP) / new.z;
            piece.solid.0.iter_mut().for_each(|p| p.z *= k);
        }
        placed.push((new, level));
    }
}

/// Widens the last piece about `c`.
fn widen(pieces: &mut [Piece], c: Vec2, by: f32) {
    if let Some(piece) = pieces.last_mut() {
        for p in &mut piece.solid.0 {
            *p = (c + (p.truncate() - c) * by).extend(p.z);
        }
    }
}

/// A line of the boundary, with how far `p` lies on its inner side: arches
/// run left to right, so the inside of the head is below the outer one and
/// above the rest, which are given right to left.
fn depth_in(p: Vec2, line: &[Vec2]) -> f32 {
    let mut best = (f32::INFINITY, 0.0);
    for w in line.windows(2) {
        let d = w[1] - w[0];
        let t = ((p - w[0]).dot(d) / d.length_squared().max(1e-12)).clamp(0.0, 1.0);
        let off = p - w[0] - d * t;
        if off.length() < best.0 {
            best = (off.length(), d.perp_dot(p - w[0]));
        }
    }
    best.0.copysign(-best.1)
}

/// The point with the most room round it, by a grid and then ever closer
/// steps. Of equals, the first from the middle outward.
fn largest(within: Rect, room: impl Fn(Vec2) -> f32) -> Option<(Vec2, f32)> {
    const N: i32 = 24;
    let (c, half) = (within.center(), within.half_size());
    let mut best = (c, f32::NEG_INFINITY);
    for j in -N..=N {
        for i in 0..=2 * N {
            // 0, -1, 1, -2, 2 ...
            let i = if i % 2 == 0 { i / 2 } else { -(i + 1) / 2 };
            let p = c + Vec2::new(i as f32, j as f32) / N as f32 * half;
            let r = room(p);
            if r > best.1 + 1e-4 {
                best = (p, r);
            }
        }
    }
    let mut step = half / N as f32;
    for _ in 0..40 {
        let from = best.0;
        for d in [Vec2::X, Vec2::NEG_X, Vec2::Y, Vec2::NEG_Y] {
            let p = from + d * step;
            let r = room(p);
            if r > best.1 {
                best = (p, r);
            }
        }
        if best.0 == from {
            step *= 0.5;
        }
    }
    (best.1 > 0.0).then_some(best)
}

fn ring(c: Vec2, r: f32, n: usize) -> Vec<Vec2> {
    (0..n)
        .map(|i| c + Vec2::from_angle(PI * 0.5 + TAU * i as f32 / n as f32) * r)
        .collect()
}

impl Tracery {
    /// The window that fills an opening of this size with a pointed head;
    /// `head` is its rise over its width, as wall openings give it.
    #[cfg(test)]
    pub fn lights(width: f32, height: f32, head: f32, lights: u32) -> Self {
        Self {
            kind: TraceryKind::Lights,
            width,
            height,
            head,
            lights,
            frame: 0.25,
            bar: 0.12,
            depth: 0.3,
            ..default()
        }
    }

    #[cfg(test)]
    pub fn rose(diameter: f32, petals: u32) -> Self {
        Self {
            kind: TraceryKind::Rose,
            width: diameter,
            petals,
            frame: 0.25,
            bar: 0.12,
            depth: 0.3,
            ..default()
        }
    }

    pub fn total(&self) -> f32 {
        match self.kind {
            TraceryKind::Rose => self.width,
            TraceryKind::Lights => self.height,
        }
    }

    pub(super) fn footprint(&self) -> (Vec<Vec2>, f32) {
        let (x, z) = (self.width * 0.5, self.depth * 0.5);
        let outline = [(-x, -z), (x, -z), (x, z), (-x, z)].map(|(x, z)| Vec2::new(x, z));
        (outline.to_vec(), self.total())
    }

    pub(super) fn dragged(self, d: Vec2) -> (Self, f32, f32) {
        // Along its width, keeping its proportions.
        let k = d.length() / self.width;
        let part = Self {
            width: d.length(),
            height: self.height * k,
            frame: self.frame * k,
            bar: self.bar * k,
            depth: self.depth * k,
            ..self
        };
        (part, 0.5, (-d.y).atan2(d.x))
    }

    fn surround(&self) -> f32 {
        self.frame.min(self.width * 0.2)
    }

    pub(super) fn pieces(&self) -> Vec<Piece> {
        let window = Self {
            // Bars that would close the lights are thinned.
            bar: self
                .bar
                .min(self.width * 0.25 / self.lights.max(1) as f32)
                .min(self.width * 0.06),
            ..*self
        };
        let mut work = Work {
            window: &window,
            pieces: Vec::new(),
            heads: 0,
        };
        match self.kind {
            TraceryKind::Rose => window.rose_into(&mut work),
            TraceryKind::Lights => window.lights_into(&mut work),
        }
        stagger(&mut work.pieces[1..]);
        // Glass last: see `Ornament::second_from`.
        let (mut pieces, glass): (Vec<_>, Vec<_>) =
            work.pieces.into_iter().partition(|p| p.second.is_none());
        pieces.extend(glass);
        pieces
    }

    fn rose_into(&self, work: &mut Work) {
        let radius = self.width * 0.5;
        let c = Vec2::new(0.0, radius);
        let frame = self.surround();
        let turns = work.turns(radius);
        work.stone(&moulding(-frame, 0.0, self.depth * 0.5), true, |o| {
            ring(c, radius + o, turns)
        });
        // Bars run to the middle of the surround.
        let outer = radius - frame * 0.6;
        let hub = (outer * self.hub).max(self.bar * 2.0).min(outer * 0.6);
        let rings = self.rings.clamp(1, 3);
        let edge = |k: u32| hub + (outer - hub) * k as f32 / rings as f32;
        let count = |k: u32| {
            let n = self.petals.max(3);
            if k > 0 && n * 2 <= 48 { n * 2 } else { n }
        };
        work.circle(c, hub, MAIN);
        work.foils(c, hub, PI * 0.5);
        // Steps of a millimetre round a tiny hub would leave slivers.
        let mut round = turns;
        if TAU * hub < turns as f32 * 0.0015 {
            round = ((TAU * hub / 0.002) as usize).max(12);
        }
        work.pane(&ring(c, hub, round), 1);
        for k in 0..rings {
            let (from, to) = (edge(k), edge(k + 1));
            let n = count(k);
            if k + 1 < rings {
                work.circle(c, to, MAIN);
            }
            let alpha = PI / n as f32;
            // Petal heads just touch the next ring; the rise keeps them
            // pointed.
            let (sin, cos) = alpha.sin_cos();
            let spring = (to / (cos + 1.15 * sin)).max(from + (to - from) * 0.25);
            let (chord, h) = (spring * cos, spring * sin);
            let rise = to - chord;
            let points = work.turns(h).div_ceil(3).max(4);
            // A little past the springing, into the foot of the arch.
            let foot = spring + self.bar * 0.5;
            for i in 0..n {
                let axis = PI * 0.5 + TAU * i as f32 / n as f32;
                let out = Vec2::from_angle(axis);
                let side = -out.perp();
                let spoke = Vec2::from_angle(axis + alpha);
                // Spokes of two rings in one line lie over each other: the
                // outer ones are a hair narrower.
                let thin = k as f32 * 2.0 * STEP / self.bar;
                work.line(
                    c + spoke * from,
                    c + spoke * foot,
                    Order(MAIN.0 - thin, MAIN.1),
                );
                let (w, d) = work.half(SMALL);
                let line = |o: f32| -> Vec<Vec2> {
                    arch(h, rise, o, points)
                        .into_iter()
                        .map(|p| c + side * p.x + out * (chord + p.y))
                        .collect()
                };
                // Neighbouring heads end on one spoke: each a little to one
                // side of the other, or their ends would flicker.
                let last_of_odd = i + 1 == n && n % 2 == 1;
                let inward = if last_of_odd { 2 } else { i % 2 } as f32 * STEP;
                work.stone(&moulding(-w, w, d), false, line);
                work.shift(-out * inward);
                // The room between two heads and the ring.
                let along = |p: Vec2| -> f32 {
                    let ahead: Vec<Vec2> = line(0.0).into_iter().rev().collect();
                    depth_in(p, &ahead).min(to - p.distance(c))
                };
                let room = (0..=32)
                    .map(|j| {
                        let p = c + spoke * (spring + (to - spring) * j as f32 / 32.0);
                        (p, along(p))
                    })
                    .max_by(|a, b| a.1.total_cmp(&b.1));
                if let Some((p, r)) = room
                    && r > self.bar * 1.3
                {
                    work.circle(p, r, SMALL);
                    work.foils(p, r, axis + alpha);
                }
                // A pane from spoke to spoke.
                let arcs = (turns / n as usize).max(2);
                let arc = |r: f32| -> Vec<Vec2> {
                    (0..=arcs)
                        .map(|j| {
                            let a = axis - alpha + 2.0 * alpha * j as f32 / arcs as f32;
                            c + Vec2::from_angle(a) * r
                        })
                        .collect()
                };
                let mut outline = arc(from);
                outline.extend(arc(to).into_iter().rev());
                work.pane(&outline, i as usize % 2 + 2 * k as usize);
            }
        }
    }

    fn lights_into(&self, work: &mut Work) {
        let half = self.width * 0.5;
        // A low window has a thinner surround, or it would fold over itself.
        let frame = self.surround().min(self.height * 0.25);
        let rise = (self.head * self.width).min(self.height - frame * 2.0);
        let spring = self.height - rise;
        let points = (self.detail as usize * 2).max(6);
        let outline = |o: f32| -> Vec<Vec2> {
            let mut line = vec![Vec2::new(-half - o, -o)];
            line.extend(
                arch(half, rise, o, points)
                    .into_iter()
                    .map(|p| Vec2::new(p.x, p.y + spring)),
            );
            line.push(Vec2::new(half + o, -o));
            line
        };
        work.stone(&moulding(-frame, 0.0, self.depth * 0.5), true, outline);
        // Everything inside runs to the middle of the surround.
        let edge = frame * 0.6;
        let sill = edge;
        let (h, f) = (half - edge, rise - edge);
        self.group(work, 0.0, h, spring, f, self.lights.max(1), 0);
        let n = self.lights.max(1);
        let wide = 2.0 * h / n as f32;
        for i in 1..n {
            let x = -h + wide * i as f32;
            // Its ends clear of the panes', which would flicker with them.
            work.line(Vec2::new(x, sill), Vec2::new(x, spring), MAIN);
            work.lengthen((sill + spring) * 0.5, STEP);
        }
        // Panes: blocks up every light, and the head as one.
        let rows = ((spring - sill) / wide.max(0.4)).round().clamp(1.0, 24.0) as usize;
        for i in 0..n as usize {
            let x = -h + wide * i as f32;
            for j in 0..rows {
                let y = |j: usize| sill + (spring - sill) * j as f32 / rows as f32;
                let block = [
                    Vec2::new(x, y(j)),
                    Vec2::new(x + wide, y(j)),
                    Vec2::new(x + wide, y(j + 1)),
                    Vec2::new(x, y(j + 1)),
                ];
                work.pane(&block, i + j * 2);
            }
        }
        let head: Vec<Vec2> = arch(half, rise, -edge, points)
            .into_iter()
            .map(|p| Vec2::new(p.x, p.y + spring))
            .collect();
        work.pane(&head, 0);
    }

    /// The head of a group of `n` lights about `x`: an arch over each half
    /// (or each light), circles in the room between, and so on inside.
    #[allow(clippy::too_many_arguments)]
    fn group(&self, work: &mut Work, x: f32, h: f32, spring: f32, rise: f32, n: u32, level: u32) {
        if n < 2 {
            return;
        }
        let parts = if n.is_multiple_of(2) && n > 2 { 2 } else { n };
        let inner = h / parts as f32;
        let part_rise = rise * inner / h;
        let order = if level == 0 { MAIN } else { SMALL };
        let points = (work.turns(inner) / 3).max(6);
        let place = |x: f32| move |p: Vec2| Vec2::new(p.x + x, p.y + spring);
        let mut edges: Vec<Vec<Vec2>> =
            vec![arch(h, rise, 0.0, 16).into_iter().map(place(x)).collect()];
        for i in 0..parts {
            let middle = x - h + inner * (2 * i + 1) as f32;
            let (w, d) = work.half(order);
            // Arches that stand on one point are set at heights of their own,
            // so that their feet do not flicker inside the upright there.
            work.heads += 1;
            let drop = work.heads as f32 * STEP;
            work.stone(&moulding(-w, w, d), false, |o| {
                arch(inner, part_rise, o, points)
                    .into_iter()
                    .map(place(middle))
                    .collect()
            });
            work.shift(Vec2::NEG_Y * drop);
            edges.push(
                arch(inner, part_rise, 0.0, 16)
                    .into_iter()
                    .rev()
                    .map(place(middle))
                    .collect(),
            );
            self.group(work, middle, inner, spring, part_rise, n / parts, level + 1);
        }
        let within = Rect::from_corners(Vec2::new(x - h, spring), Vec2::new(x + h, spring + rise));
        // The main circle, and smaller ones beside it.
        let most = if level == 0 {
            2 * parts as usize - 1
        } else {
            1
        };
        work.circles(within, &edges, most);
    }
}
