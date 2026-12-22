//! Where new cloth goes for a selection: what the panel's buttons and the
//! commands both start from.

use bevy::camera::primitives::Aabb;
use bevy::prelude::*;

use super::{Settings, Shape, Support};
use crate::{
    scene::ObjectId,
    walls::{fixtures::WallFixture, openings::OpeningFrame},
};

/// The fabric a new cloth object wears.
pub(crate) fn fabric() -> StandardMaterial {
    StandardMaterial {
        base_color: Color::srgb(0.84, 0.78, 0.66),
        perceptual_roughness: 0.92,
        ..default()
    }
}

/// A curtain and a tablecloth, and where each starts.
pub(crate) struct Fit {
    pub curtain: Settings,
    /// Local to the selection the curtain hangs on, if any.
    pub mount: Transform,
    pub table: Settings,
    pub drop: Transform,
}

/// With nothing to fit to, cloth starts near the level origin.
pub(crate) fn free(ground: f32) -> Fit {
    Fit {
        curtain: Settings::new(true, ground),
        mount: Transform::from_xyz(0., ground + 2.2, 1.),
        table: Settings::new(false, ground),
        drop: Transform::from_xyz(2., ground + 1.2, 0.),
    }
}

/// Fitted to a rail, a window or a table top.
pub(crate) fn around(
    ground: f32,
    id: ObjectId,
    global: &GlobalTransform,
    bounds: &Aabb,
    window: Option<&WallFixture>,
) -> Fit {
    let mut fit = free(ground);
    let body = Support::new(global, bounds, Shape::Box);
    fit.table.support = Some(id);
    fit.table.size =
        (body.half.xz() * 2. + Vec2::splat(0.8)).clamp(Vec2::splat(0.2), Vec2::splat(20.));
    fit.drop =
        Transform::from_translation(body.center + body.rotation * Vec3::Y * (body.half.y + 0.08))
            .with_rotation(body.rotation);
    let center = Vec3::from(bounds.center);
    let half = Vec3::from(bounds.half_extents);
    fit.mount = Transform::from_translation(center - Vec3::Y * half.y);
    if half.z > half.x {
        fit.mount.rotation = Quat::from_rotation_y(std::f32::consts::FRAC_PI_2);
    }
    fit.curtain.size.x = 2. * half.x.max(half.z);
    if let Some(window) = window {
        fit.curtain.size = Vec2::new(window.width, window.height);
        fit.mount = Transform::from_xyz(0., window.height * 0.5, window.depth * 0.5 + 0.12);
        if window.imported {
            fit.mount.translation -= window.anchor;
        }
    }
    fit
}

/// Across each opening of a wall: the opening's number (from 0), where the
/// curtain hangs and its size.
pub(crate) fn openings(frame: &OpeningFrame) -> Vec<(usize, Transform, Vec2)> {
    frame
        .cuts
        .iter()
        .enumerate()
        .filter_map(|(i, cut)| {
            let outline = cut.orders.first()?;
            let lo = outline.iter().copied().fold(Vec2::INFINITY, Vec2::min);
            let hi = outline.iter().copied().fold(Vec2::NEG_INFINITY, Vec2::max);
            let at = (lo.x + hi.x) * 0.5;
            let top = frame.frame.at(cut.front, at, hi.y, -0.14)?;
            let n = frame.frame.normal(cut.front, at);
            let transform = Transform::from_translation(top)
                .with_rotation(Quat::from_rotation_y(n.x.atan2(n.z)));
            Some((i, transform, hi - lo))
        })
        .collect()
}
