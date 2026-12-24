//! Flying buttresses: a half arch leaning on a wall under a sloping top,
//! and the pier that takes its thrust.

use bevy::prelude::*;
use std::f32::consts::{FRAC_PI_2, PI};

use super::kit::{Kit, SINK, v};
use super::shape::{arch, band, slab};
use super::spire::Spire;
use super::{Kind, Piece, part};
use crate::walls::railing::{mitres, sweep};

part! {
    /// The wall's face is the plane z = 0 at the origin; the flyer reaches
    /// along +Z to its pier.
    FlyingButtress {
        span: f32 = 2.4, Kind::Metres, 0.5..=40.0, "Span", "From the wall to the pier";
        spring: f32 = 2.4, Kind::Metres, 0.0..=80.0, "Spring", "Height where the arch leaves the pier";
        rise: f32 = 1.7, Kind::Metres, 0.3..=40.0, "Rise", "How much higher the arch meets the wall";
        pitch: f32 = 38.0, Kind::Degrees, 0.0..=70.0, "Pitch", "Slope of the top, down from the wall";
        thickness: f32 = 0.34, Kind::Metres, 0.1..=5.0, "Thick", "Thickness of the flyer";
        depth: f32 = 0.3, Kind::Metres, 0.1..=5.0, "Ring", "Height of stone over the arch at its thinnest";
        coping: f32 = 0.12, Kind::Metres, 0.0..=1.0, "Coping", "Height of the ridged coping; 0 for none";
        flyers: u32 = 1, Kind::Count, 1..=3, "Flyers", "Flyers one above the other";
        gap: f32 = 2.0, Kind::Metres, 0.0..=30.0, "Gap", "Height from one flyer to the next";
        pier_width: f32 = 0.6, Kind::Metres, 0.2..=10.0, "Pier W", "Width of the pier along the building";
        pier_depth: f32 = 0.95, Kind::Metres, 0.2..=15.0, "Pier D", "Depth of the pier away from the building, at its foot";
        setoffs: u32 = 2, Kind::Count, 0..=5, "Set-offs", "Sloped steps on the pier's outer side";
        above: f32 = 0.35, Kind::Metres, 0.0..=30.0, "Above", "Height of the pier above the top flyer";
        pinnacle: f32 = 1.7, Kind::Metres, 0.0..=30.0, "Pinnacle", "Height of the pinnacle on the pier; 0 for a gabled cap";
    }
}

impl FlyingButtress {
    /// The arch's underside as (z, y) from the wall to the pier.
    fn arch(&self) -> Vec<Vec2> {
        const N: usize = 20;
        (0..=N)
            .map(|i| {
                let (sin, cos) = (FRAC_PI_2 * i as f32 / N as f32).sin_cos();
                match i {
                    0 => Vec2::new(0.0, self.spring + self.rise),
                    N => Vec2::new(self.span, self.spring),
                    _ => Vec2::new(self.span * sin, self.spring + self.rise * cos),
                }
            })
            .collect()
    }

    fn slope(&self) -> f32 {
        self.pitch.to_radians().tan()
    }

    /// Height of the lowest flyer's sloping top where it meets the wall.
    pub fn head(&self) -> f32 {
        let slope = self.slope();
        self.arch()
            .into_iter()
            .map(|p| p.y + slope * p.x)
            .fold(f32::MIN, f32::max)
            + self.depth
    }

    /// The step from one flyer to the next: at least clear of the coping.
    fn step(&self) -> f32 {
        let (head, slope) = (self.head(), self.slope());
        let least = self
            .arch()
            .into_iter()
            .map(|p| head - slope * p.x - p.y)
            .fold(f32::MIN, f32::max);
        self.gap.max(least + self.coping + 0.1)
    }

    /// Height of the pier, without its cap or pinnacle.
    pub fn pier_height(&self) -> f32 {
        let last = (self.flyers.max(1) - 1) as f32 * self.step();
        self.head() - self.slope() * self.span + last + self.coping + self.above + 0.05
    }

    fn pier_wide(&self) -> f32 {
        self.pier_width.max(self.thickness + 0.1)
    }

    pub(super) fn footprint(&self) -> (Vec<Vec2>, f32) {
        let (t, w) = (self.thickness * 0.5, self.pier_wide() * 0.5);
        let end = self.span + self.pier_depth;
        let outline = [
            (-t, 0.0),
            (t, 0.0),
            (t, self.span),
            (w, self.span),
            (w, end),
            (-w, end),
            (-w, self.span),
            (-t, self.span),
        ]
        .map(|(x, z)| Vec2::new(x, z))
        .to_vec();
        (outline, self.pier_height() + self.pinnacle)
    }

    pub(super) fn dragged(self, d: Vec2) -> (Self, f32, f32) {
        // From the wall to the near side of the pier.
        let k = d.length() / self.span;
        let part = Self {
            span: d.length(),
            rise: self.rise * k,
            ..self
        };
        (part, 0.0, d.x.atan2(d.y))
    }

    pub(super) fn pieces(&self) -> Vec<Piece> {
        let mut out = Vec::new();
        let across = |p: Vec2, x: f32| Vec3::new(x, p.y, p.x);
        let (head, slope, step) = (self.head(), self.slope(), self.step());
        let t = self.thickness * 0.5;
        for i in 0..self.flyers.max(1) {
            let up = Vec2::Y * (i as f32 * step);
            let mut web: Vec<Vec2> = self.arch().into_iter().map(|p| p + up).collect();
            let low = Vec2::new(self.span, head - slope * self.span) + up;
            let high = Vec2::new(0.0, head) + up;
            web.extend([low, high]);
            out.push(Piece::stone(slab(&web, -t, t, across)));
            if self.coping > 1e-3 {
                // Its sides slope up to a roll along the ridge.
                let (w, c) = (t + (self.coping * 0.5).min(0.12), self.coping);
                let r = (c * 0.2).min(w * 0.4);
                let mut ridge = vec![v(-w, 0.0), v(w, 0.0), v(w, c * 0.3)];
                ridge.extend((0..=6).map(|i| {
                    let (sin, cos) = (PI * (i as f32 / 6.0 * 1.2 - 0.1)).sin_cos();
                    v(r * cos, c - r + r * sin)
                }));
                ridge.push(v(-w, c * 0.3));
                out.push(Piece::stone(slab(&ridge, 0.0, 1.0, |p, s| {
                    let at = high.lerp(low, s);
                    Vec3::new(p.x, at.y + p.y, at.x)
                })));
            }
        }
        // A roll and a fillet along the arch on both faces.
        let ring = (self.depth * 0.32)
            .min(self.span * 0.08)
            .min(self.rise * 0.12);
        if ring > 0.02 {
            let outward = mitres(&self.arch(), false);
            for i in 0..self.flyers.max(1) {
                let up = Vec2::Y * (i as f32 * step);
                let line = |o: f32| -> Vec<Vec2> {
                    self.arch()
                        .iter()
                        .zip(&outward)
                        .enumerate()
                        // The feet stay in the wall and in the pier.
                        .map(|(k, (&p, &m))| {
                            let q = p + up + m * o;
                            match k {
                                0 => v(0.0006, q.y),
                                _ => v(q.x, q.y.max(0.0006)),
                            }
                        })
                        .collect()
                };
                for (x, s) in [(-t, -1.0f32), (t, 1.0)] {
                    let section = [
                        v(ring * 0.18, -0.01),
                        v(ring, -0.01),
                        v(ring, ring * 0.16),
                        v(ring * 0.76, ring * 0.22),
                        v(ring * 0.68, ring * 0.4),
                        v(ring * 0.48, ring * 0.5),
                        v(ring * 0.28, ring * 0.4),
                        v(ring * 0.18, ring * 0.2),
                    ];
                    out.push(Piece::stone(band(&section, line, false, |p, o| {
                        across(p, x + s * o)
                    })));
                }
            }
        }
        // The pier's side: upright toward the building, stepped outside.
        let top = self.pier_height();
        let steps = self.setoffs.min(5);
        let near = self.span;
        let cap = self.pier_depth * (1.0 - 0.13 * steps as f32);
        let mut side = vec![Vec2::new(near, 0.0), Vec2::new(near + self.pier_depth, 0.0)];
        let at = |k: u32| {
            near + self.pier_depth - (self.pier_depth - cap) * k as f32 / steps.max(1) as f32
        };
        let level = |i: u32| top * (0.35 + 0.5 * i as f32 / steps.max(1) as f32);
        for i in 0..steps {
            let y = level(i);
            let fall = ((at(i) - at(i + 1)) * 1.6).min(top * 0.4 / steps as f32);
            side.extend([Vec2::new(at(i), y), Vec2::new(at(i + 1), y + fall)]);
        }
        side.extend([Vec2::new(near + cap, top), Vec2::new(near, top)]);
        let wide = self.pier_wide();
        out.push(Piece::stone(slab(&side, -wide * 0.5, wide * 0.5, across)));
        let mut kit = Kit::default();
        // A plinth, and a course that throws the water off under each step.
        let small = wide.min(cap);
        let proud = (small * 0.09).min(0.12);
        let foot = (top * 0.09).min(small * 0.55);
        let first = if steps > 0 { level(0) } else { top };
        let from = kit.len();
        kit.belt(
            &[
                v(-SINK, 0.001),
                v(proud, 0.001),
                v(proud, foot * 0.62),
                v(proud * 0.8, foot * 0.7),
                v(proud * 0.35, foot * 0.8),
                v(proud * 0.3, foot * 0.96),
                v(-SINK, foot),
            ],
            v(wide, self.pier_depth) * 0.5,
        );
        kit.shift(from, Vec3::Z * (near + self.pier_depth * 0.5));
        for i in 0..steps {
            let deep = at(i) - near;
            let (y, h) = (level(i), proud * 1.5);
            let from = kit.len();
            kit.belt(
                &[
                    v(-SINK, y - h),
                    v(proud * 0.12, y - h),
                    v(proud * 0.3, y - h * 0.62),
                    v(proud * 0.75, y - h * 0.42),
                    v(proud, y - h * 0.4),
                    v(proud, y - h * 0.18),
                    v(-SINK, y + h * 0.12),
                ],
                v(wide, deep) * 0.5,
            );
            kit.shift(from, Vec3::Z * (near + deep * 0.5));
        }
        // A pointed blind arch on its outer face.
        let (low, high) = (foot + small * 0.18, first - proud * 1.5 - small * 0.14);
        let a = wide * 0.27;
        let bar = (wide * 0.07).min(0.12);
        let rise = a * 1.5;
        if high - low > rise + a * 1.5 {
            let line = |o: f32| -> Vec<Vec2> {
                let mut line = vec![v(-a - o, low)];
                line.extend(
                    arch(a, rise, o, 10)
                        .into_iter()
                        .map(|p| p + Vec2::Y * (high - rise - bar)),
                );
                line.push(v(a + o, low));
                line
            };
            let section = [
                v(0.0, -SINK),
                v(bar, -SINK),
                v(bar, bar * 0.4),
                v(bar * 0.62, bar * 0.62),
                v(bar * 0.3, bar * 0.62),
                v(0.0, bar * 0.2),
            ];
            let from = kit.len();
            kit.round(&section, line, false);
            kit.shift(from, Vec3::Z * (near + self.pier_depth));
        }
        out.extend(kit.done(0.0));
        let middle = Vec2::new(0.0, near + cap * 0.5);
        let least = wide.min(cap);
        if self.pinnacle > 1e-3 {
            // A cap that sheds water round the pinnacle's foot.
            let (width, brim) = (least * 0.86, least * 0.08);
            let foot = Vec2::splat(width * 1.02);
            let edge = Vec2::new(wide, cap) + brim;
            out.push(cap_piece(middle, edge, foot, top, brim * 2.0));
            // Its foot stands in the cap.
            out.extend(Spire::pinnacle(width, self.pinnacle).pieces_at(middle, top + brim * 0.5));
        } else {
            let edge = Vec2::new(wide, cap) + (least * 0.16).min(0.3);
            let ridge = Vec2::new(wide * 0.04, edge.y);
            out.push(cap_piece(middle, edge, ridge, top, wide * 0.7));
        }
        out
    }
}

/// A block of plan size `edge` at height `y` whose upper part slopes in to
/// `top`.
fn cap_piece(centre: Vec2, edge: Vec2, top: Vec2, y: f32, tall: f32) -> Piece {
    let ring = |size: Vec2, y: f32| {
        [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)]
            .map(|(a, b)| {
                let q = centre + Vec2::new(a, b) * size * 0.5;
                Vec3::new(q.x, y, q.y)
            })
            .to_vec()
    };
    Piece::stone(sweep(
        &[
            ring(edge, y),
            ring(edge, y + tall * 0.3),
            ring(top, y + tall),
        ],
        false,
    ))
}
