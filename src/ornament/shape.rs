//! Curves and closed solids the parts are made of.

use bevy::prelude::*;
use std::f32::consts::FRAC_PI_2;

use crate::solid::Solid;
use crate::walls::railing::{outward, sweep};

/// How far the arch of half span `a` and rise `f` has come in from its
/// springing at the fraction `s` of its height. An arch higher than half
/// its span is pointed, struck from two centres on the springing line; a
/// lower one is half an ellipse.
pub(super) fn arch_in(a: f32, f: f32, s: f32) -> f32 {
    if f >= a {
        let r = (a * a + f * f) / (2.0 * a);
        r - (r * r - (s * f).powi(2)).max(0.0).sqrt()
    } else {
        a * (1.0 - (1.0 - s * s).max(0.0).sqrt())
    }
}

/// The arch from (-a, 0) over (0, f) to (a, 0), `out` metres outside itself,
/// in `2 n + 1` points. Offsets keep the centres, so curves of one arch at
/// several offsets run parallel and meet in one plane at the crown.
pub(super) fn arch(a: f32, f: f32, out: f32, n: usize) -> Vec<Vec2> {
    let half = |i: usize| -> Vec2 {
        let t = i as f32 / n as f32;
        if f >= a {
            let r = (a * a + f * f) / (2.0 * a);
            // From the centre (r - a, 0) of the left arc.
            let top = ((r - a) / (r + out)).clamp(-1.0, 1.0).acos();
            let (sin, cos) = (top * t).sin_cos();
            let x = if i == n { 0.0 } else { r - a - (r + out) * cos };
            Vec2::new(x, (r + out) * sin)
        } else {
            let (sin, cos) = (FRAC_PI_2 * t).sin_cos();
            let x = if i == n { 0.0 } else { -(a + out) * cos };
            Vec2::new(x, (f + out) * sin)
        }
    };
    let mut points: Vec<Vec2> = (0..=n).map(half).collect();
    points.extend((0..n).rev().map(|i| {
        let p = half(i);
        Vec2::new(-p.x, p.y)
    }));
    points
}

/// The solid along a curve: `curve(out)` gives the curve at an offset, with
/// the same number of points for each, and `section` its cross-section as
/// (out, side) corners. `place` puts a curve point and side into space.
pub(super) fn band(
    section: &[Vec2],
    curve: impl Fn(f32) -> Vec<Vec2>,
    closed: bool,
    place: impl Fn(Vec2, f32) -> Vec3,
) -> Solid {
    let lines: Vec<Vec<Vec3>> = section
        .iter()
        .map(|q| curve(q.x).into_iter().map(|p| place(p, q.y)).collect())
        .collect();
    let rings: Vec<Vec<Vec3>> = (0..lines[0].len())
        .map(|i| lines.iter().map(|line| line[i]).collect())
        .collect();
    sweep(&rings, closed)
}

/// A moulded bar's cross-section between two offsets: splayed edges on both
/// faces, `half` deep on either side.
pub(super) fn moulding(from: f32, to: f32, half: f32) -> [Vec2; 8] {
    let (cut, back) = ((to - from) * 0.28, half * 0.55);
    [
        Vec2::new(from, -back),
        Vec2::new(from + cut, -half),
        Vec2::new(to - cut, -half),
        Vec2::new(to, -back),
        Vec2::new(to, back),
        Vec2::new(to - cut, half),
        Vec2::new(from + cut, half),
        Vec2::new(from, back),
    ]
}

/// An outline between two distances along a third axis.
pub(super) fn slab(
    outline: &[Vec2],
    from: f32,
    to: f32,
    place: impl Fn(Vec2, f32) -> Vec3,
) -> Solid {
    let rings: Vec<Vec<Vec3>> = [from, to]
        .iter()
        .map(|&t| outline.iter().map(|&p| place(p, t)).collect())
        .collect();
    let m = outline.len() as u32;
    let mut faces: Vec<Vec<u32>> = vec![(0..m).rev().collect(), (m..2 * m).collect()];
    faces.extend((0..m).map(|i| {
        let j = (i + 1) % m;
        vec![i, j, m + j, m + i]
    }));
    let mut solid = (rings.concat(), faces);
    outward(&mut solid);
    solid
}

/// A regular polygon turned on +Y: its corners at `radius`, one flat facing
/// +Z, through the heights of `profile` (radius, height).
pub(super) fn turned(sides: usize, profile: &[Vec2], centre: Vec2) -> Solid {
    let rings: Vec<Vec<Vec3>> = profile
        .iter()
        .map(|p| {
            (0..sides)
                .map(|i| {
                    let q = centre + corner(sides, i) * p.x;
                    Vec3::new(q.x, p.y, q.y)
                })
                .collect()
        })
        .collect();
    sweep(&rings, false)
}

/// Direction (x, z) of a polygon's corner.
pub(super) fn corner(sides: usize, i: usize) -> Vec2 {
    let step = std::f32::consts::TAU / sides as f32;
    Vec2::from_angle(FRAC_PI_2 + step * (i as f32 + 0.5))
}
