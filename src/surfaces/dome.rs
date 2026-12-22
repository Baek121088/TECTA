//! Domes, onion domes and spires. The roof is lofted from its outline to
//! one apex over the outline's centroid, so eight walls give an octagonal
//! dome and a ring of curved walls a round one, on the walls as a drum.
//! Like the other roofs it is a solid: a flat underside, an eave band as
//! thick as the roof, then the shell. A finial can crown the apex.
use super::profile::{Finial, Profile, Shape};
use super::{MeshData, plan_to_world};
use bevy::prelude::*;
use std::f32::consts::{FRAC_PI_2, PI, TAU};

/// The widest swelling of an onion dome, as a fraction of the outline.
pub const MAX_BULGE: f32 = 0.6;
const DOME_RINGS: usize = 16;
const ONION_RINGS: usize = 24;
/// Outline corners turning less than this shade smoothly across the seam.
const SMOOTH_TURN_DEGREES: f32 = 25.0;

/// The profile at `t` in 0..=1: radius as a fraction of the outline's
/// (1 at the eave, 0 at the apex) and height as a fraction of the rise.
/// Height rises strictly and the radius stays above zero below the apex.
fn curve(shape: Shape, bulge: f32, t: f32) -> Vec2 {
    if shape == Shape::Spire {
        return Vec2::new(1.0 - t, t);
    }
    if t >= 1.0 {
        return Vec2::new(0.0, 1.0);
    }
    let (s, c) = (t * FRAC_PI_2).sin_cos();
    // No bulge is a hemisphere. An onion swells above the eave and draws
    // in to a concave point.
    let b = bulge.clamp(0.0, MAX_BULGE);
    Vec2::new(c * (1.0 + 3.0 * b * s) * c.powf(3.0 * b), s)
}

fn tangent(shape: Shape, bulge: f32, t: f32) -> Vec2 {
    let d = 1e-3;
    curve(shape, bulge, (t + d).min(1.0)) - curve(shape, bulge, (t - d).max(0.0))
}

pub(super) fn centroid(points: &[Vec2]) -> Option<(Vec2, f32)> {
    let mut area = 0.0;
    let mut sum = Vec2::ZERO;
    for (&a, &b) in points.iter().zip(points.iter().cycle().skip(1)) {
        let cross = a.perp_dot(b);
        area += cross;
        sum += (a + b) * cross;
    }
    (area.abs() > 1e-8).then(|| (sum / (3.0 * area), area.signum()))
}

/// The height that suits a footprint: a hemisphere for a dome, three times
/// the radius for a spire.
pub(crate) fn natural_rise(shape: Shape, points: &[Vec2]) -> Option<f32> {
    let (centre, _) = centroid(points)?;
    let radius = points
        .iter()
        .zip(points.iter().cycle().skip(1))
        .map(|(&a, &b)| ((a + b) * 0.5).distance(centre))
        .sum::<f32>()
        / points.len() as f32;
    let rise = if shape == Shape::Spire {
        radius * 3.0
    } else {
        radius
    };
    (rise.is_finite() && rise > 0.0).then_some((rise * 100.0).round() / 100.0)
}

/// Builds the roof over an outline whose centre sees every side (convex,
/// or a ring of curved walls with slight kinks at the seams). `across` is
/// the plan direction a cross's arms span.
pub(super) fn build(
    profile: &Profile,
    shape: Shape,
    points: &[Vec2],
    base: f32,
    thickness: f32,
    across: Vec2,
) -> Result<MeshData, &'static str> {
    let n = points.len();
    let (centre, sign) = centroid(points).ok_or("The outline has no area.")?;
    let rise = profile.rise;
    if !rise.is_finite() || rise <= 0.0 {
        return Err("Give the roof a height.");
    }
    let bulge = if shape == Shape::Dome {
        profile.bulge
    } else {
        0.0
    };
    let rings = match shape {
        Shape::Spire => 1,
        _ if bulge > 0.0 => ONION_RINGS,
        _ => DOME_RINGS,
    };
    let eave = base + thickness;
    // Each edge: its plan direction, outward normal and distance from the
    // centre (the gore's radius).
    let mut edges = Vec::with_capacity(n);
    for i in 0..n {
        let d = (points[(i + 1) % n] - points[i])
            .try_normalize()
            .ok_or("The outline has a zero-length edge.")?;
        let out = -d.perp() * sign;
        let reach = (points[i] - centre).dot(out);
        if reach < 1e-3 {
            return Err(
                "A dome or spire needs an outline whose centre sees every side. Use Gable, Shed or Flat here.",
            );
        }
        edges.push((d, out, reach));
    }
    let profile_at: Vec<(Vec2, Vec2)> = (0..=rings)
        .map(|k| {
            let t = k as f32 / rings as f32;
            (curve(shape, bulge, t), tangent(shape, bulge, t))
        })
        .collect();
    // Ring points, shared by both gores at a seam. The eave ring is the
    // outline itself and the apex one point, so the shell closes exactly.
    let apex = plan_to_world(centre, eave + rise);
    let ring = |i: usize, k: usize| -> Vec3 {
        if k == 0 {
            plan_to_world(points[i], eave)
        } else if k == rings {
            apex
        } else {
            let (c, _) = profile_at[k];
            plan_to_world(centre + (points[i] - centre) * c.x, eave + rise * c.y)
        }
    };
    // Gore normals at each ring, from the section through the gore.
    let normal: Vec<Vec<Vec3>> = edges
        .iter()
        .map(|&(_, out, reach)| {
            profile_at
                .iter()
                .map(|&(_, d)| {
                    (plan_to_world(out * (rise * d.y), 0.0) + Vec3::Y * (-d.x * reach))
                        .normalize_or(Vec3::Y)
                })
                .collect()
        })
        .collect();
    let smooth: Vec<bool> = (0..n)
        .map(|i| {
            let before = edges[(i + n - 1) % n].0;
            before.dot(edges[i].0) > SMOOTH_TURN_DEGREES.to_radians().cos()
        })
        .collect();
    let mut mesh = MeshData::default();
    for i in 0..n {
        let j = (i + 1) % n;
        let (_, out, _) = edges[i];
        let left = |k: usize| {
            if smooth[i] && k < rings {
                (normal[(i + n - 1) % n][k] + normal[i][k]).normalize_or(normal[i][k])
            } else {
                normal[i][k]
            }
        };
        let right = |k: usize| {
            if smooth[j] && k < rings {
                (normal[i][k] + normal[j][k]).normalize_or(normal[i][k])
            } else {
                normal[i][k]
            }
        };
        for k in 0..rings {
            let quad = [ring(i, k), ring(j, k), ring(j, k + 1), ring(i, k + 1)];
            let face_n = crate::uv::quad_normal(quad, normal[i][k]);
            mesh.smooth_quad(quad, [left(k), right(k), right(k + 1), left(k + 1)], |p| {
                crate::uv::project(p, face_n)
            });
        }
        // Eave band and underside.
        let wall = plan_to_world(out, 0.0);
        let wall_uv = |p: Vec3| crate::uv::project(p, wall);
        let [p, q, r, s] = [
            plan_to_world(points[i], base),
            plan_to_world(points[j], base),
            plan_to_world(points[j], eave),
            plan_to_world(points[i], eave),
        ];
        mesh.triangle([p, q, r], wall, wall_uv);
        mesh.triangle([p, r, s], wall, wall_uv);
        mesh.triangle(
            [plan_to_world(centre, base), p, q],
            Vec3::NEG_Y,
            |v: Vec3| crate::uv::project(v, Vec3::NEG_Y),
        );
    }
    if profile.finial != Finial::None {
        let radius = edges.iter().map(|e| e.2).sum::<f32>() / n as f32;
        let u = (radius * 0.15).clamp(0.05, 1.5);
        // Sink the stem until the shell is wide enough to hide its foot:
        // the mesh is straight between rings, so this is exact for it.
        let narrowest = edges.iter().map(|e| e.2).fold(f32::INFINITY, f32::min);
        let wide = 0.18 * u;
        let mut sink = rise;
        for k in (0..rings).rev() {
            let (upper, lower) = (profile_at[k + 1].0, profile_at[k].0);
            let (r0, r1) = (upper.x * narrowest, lower.x * narrowest);
            if r1 >= wide {
                let f = ((wide - r0) / (r1 - r0).max(1e-6)).clamp(0.0, 1.0);
                sink = rise * (1.0 - (upper.y + (lower.y - upper.y) * f));
                break;
            }
        }
        let sink = (sink + 0.05 * u).max(0.25 * u).min(rise + thickness * 0.5);
        finial(&mut mesh, profile.finial, apex, u, sink, across);
    }
    if mesh.positions.iter().flatten().any(|v| !v.is_finite()) {
        return Err("Invalid dome profile.");
    }
    Ok(mesh)
}

/// A box with flat faces, its first axis along plan direction `along`.
fn cuboid(mesh: &mut MeshData, centre: Vec3, half: Vec3, along: Vec2) {
    let axes = [
        plan_to_world(along, 0.0),
        Vec3::Y,
        plan_to_world(along.perp(), 0.0),
    ];
    let scaled = [axes[0] * half.x, axes[1] * half.y, axes[2] * half.z];
    for i in 0..3 {
        for side in [-1.0, 1.0] {
            let (a, b) = (scaled[(i + 1) % 3], scaled[(i + 2) % 3]);
            let c = centre + scaled[i] * side;
            let q = [c - a - b, c + a - b, c + a + b, c - a + b];
            let n = axes[i] * side;
            let uv = |p: Vec3| crate::uv::project(p, n);
            mesh.triangle([q[0], q[1], q[2]], n, uv);
            mesh.triangle([q[0], q[2], q[3]], n, uv);
        }
    }
}

fn ball(mesh: &mut MeshData, centre: Vec3, radius: f32) {
    const BANDS: usize = 8;
    const SEGMENTS: usize = 12;
    let point = |band: usize, segment: usize| {
        let (st, ct) = (PI * band as f32 / BANDS as f32).sin_cos();
        let (sp, cp) = (TAU * (segment % SEGMENTS) as f32 / SEGMENTS as f32).sin_cos();
        let st = if band == 0 || band == BANDS { 0.0 } else { st };
        Vec3::new(st * cp, ct, st * sp)
    };
    for band in 0..BANDS {
        for segment in 0..SEGMENTS {
            let n = [
                point(band, segment),
                point(band, segment + 1),
                point(band + 1, segment + 1),
                point(band + 1, segment),
            ];
            let q = n.map(|v| centre + v * radius);
            let face_n =
                crate::uv::quad_normal(q, (n[0] + n[1] + n[2] + n[3]).normalize_or(Vec3::Y));
            mesh.smooth_quad(q, n, |p| crate::uv::project(p, face_n));
        }
    }
}

/// Seats the finial on the apex, in units `u` sized from the dome's
/// radius, with its stem sunk `sink` into the shell.
fn finial(mesh: &mut MeshData, kind: Finial, apex: Vec3, u: f32, sink: f32, across: Vec2) {
    let up = |y: f32| apex + Vec3::Y * y;
    let (stem_lo, stem_hi) = (-sink, 0.55 * u);
    cuboid(
        mesh,
        up((stem_lo + stem_hi) * 0.5),
        Vec3::new(0.12 * u, (stem_hi - stem_lo) * 0.5, 0.12 * u),
        across,
    );
    let mut top = stem_hi;
    if matches!(kind, Finial::Ball | Finial::BallCross) {
        let r = 0.32 * u;
        ball(mesh, up(stem_hi - 0.02 * u + r), r);
        top = stem_hi - 0.02 * u + 2.0 * r;
    }
    if matches!(kind, Finial::Cross | Finial::BallCross) {
        let foot = top - 0.1 * u;
        let height = 2.0 * u;
        cuboid(
            mesh,
            up(foot + height * 0.5),
            Vec3::new(0.08 * u, height * 0.5, 0.08 * u),
            across,
        );
        cuboid(
            mesh,
            up(foot + height * 0.68),
            Vec3::new(0.6 * u, 0.08 * u, 0.065 * u),
            across,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::walls::geometry;

    fn ngon(sides: usize, radius: f32) -> Vec<Vec2> {
        (0..sides)
            .map(|i| Vec2::from_angle(TAU * i as f32 / sides as f32) * radius)
            .collect()
    }

    fn top(mesh: &MeshData) -> f32 {
        mesh.positions
            .iter()
            .map(|p| p[1])
            .fold(f32::NEG_INFINITY, f32::max)
    }

    #[test]
    fn domes_and_spires_close_over_their_outlines() {
        let rect = vec![
            Vec2::new(0., 0.),
            Vec2::new(6., 0.),
            Vec2::new(6., 4.),
            Vec2::new(0., 4.),
        ];
        let cases = [
            (Shape::Dome, 0.0, ngon(4, 3.0), 0.0),
            (Shape::Dome, 0.0, ngon(8, 3.0), 0.3),
            (Shape::Dome, 0.4, ngon(8, 3.0), 0.0),
            (Shape::Dome, 0.0, ngon(48, 3.0), 0.0),
            (Shape::Dome, 0.6, rect.clone(), 0.2),
            (Shape::Spire, 0.0, ngon(8, 2.0), 0.0),
            (Shape::Spire, 0.0, rect.clone(), 0.3),
        ];
        for (shape, bulge, points, overhang) in cases {
            let p = Profile {
                shape,
                rise: 3.0,
                bulge,
                overhang,
                ..default()
            };
            let mesh = p.build(&points, 3.0, 0.2, true).unwrap();
            assert!((top(&mesh) - 6.2).abs() < 1e-4, "{shape:?} {bulge}");
            assert!(mesh.normals.iter().flatten().all(|v| v.is_finite()));
            geometry::tests::assert_manifold(&[mesh]);
        }
    }

    #[test]
    fn every_finial_is_closed_and_crowns_the_apex() {
        for finial in Finial::ALL {
            for shape in [Shape::Dome, Shape::Spire] {
                let p = Profile {
                    shape,
                    rise: 2.0,
                    finial,
                    ..default()
                };
                let mesh = p.build(&ngon(8, 2.0), 0.0, 0.2, true).unwrap();
                assert_eq!(top(&mesh) > 2.2 + 1e-3, finial != Finial::None);
                geometry::tests::assert_manifold(&[mesh]);
            }
        }
    }

    #[test]
    fn hidden_sides_and_ceilings_are_refused() {
        // The centre of a U lies outside its inner bottom side.
        let u = [
            (0., 0.),
            (6., 0.),
            (6., 4.),
            (4., 4.),
            (4., 1.),
            (2., 1.),
            (2., 4.),
            (0., 4.),
        ]
        .map(Vec2::from);
        // A circle with slight seam kinks, as curved walls leave, is kept.
        let kinked: Vec<Vec2> = ngon(48, 3.0)
            .into_iter()
            .enumerate()
            .map(|(i, p)| if i % 6 == 0 { p * 0.99 } else { p })
            .collect();
        for shape in [Shape::Dome, Shape::Spire] {
            let p = Profile {
                shape,
                rise: 2.0,
                ..default()
            };
            assert!(p.build(&u, 0.0, 0.2, true).is_err());
            assert!(p.build(&ngon(8, 2.0), 0.0, 0.2, false).is_err());
            let mesh = p.build(&kinked, 0.0, 0.2, true).unwrap();
            geometry::tests::assert_manifold(&[mesh]);
        }
    }

    #[test]
    fn a_dome_is_as_tall_as_it_is_wide_by_default() {
        let rise = natural_rise(Shape::Dome, &ngon(48, 3.0)).unwrap();
        assert!((rise - 3.0).abs() < 0.02);
        let spire = natural_rise(Shape::Spire, &ngon(8, 2.0)).unwrap();
        assert!(spire > 5.0);
    }
}
