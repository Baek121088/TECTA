//! Handles on the selected roof: its height at the top, its overhang at the
//! eaves and, at each end, what that end is.
use super::*;
use crate::{
    camera::{SafeViewport, ViewportCamera},
    glass::GlassSurfaces,
    look::Capture,
    selection::Selected,
    snapping::Snapping,
    walls::EditorTool,
    workspace::chrome,
};
use bevy::window::PrimaryWindow;

/// More ends than this would only cover the roof.
const MAX_ENDS: usize = 24;

#[derive(Clone, Copy, PartialEq)]
enum Grip {
    Height,
    Overhang,
}

pub(super) struct Drag {
    id: ObjectId,
    grip: Grip,
    before: Surface,
    /// Height or overhang when it was taken.
    start: f32,
    from: egui::Pos2,
    /// How the handle moves on screen for one metre.
    metre: egui::Vec2,
}

/// The roof with its top `height` over its walls instead of `start`.
fn raised(before: &Surface, start: f32, height: f32) -> Profile {
    let mut profile = before.profile;
    let height = height.clamp(0.05, 60.);
    if profile.by_height || profile.shape == Shape::Mansard {
        profile.by_height = true;
        profile.rise = height;
    } else {
        let slope = profile.pitch.to_radians().tan() * height / start.max(0.01);
        profile.pitch = slope.atan().to_degrees().clamp(1., 80.);
    }
    profile
}

/// The next end after a click.
fn next(end: form::End) -> form::End {
    let at = form::End::ALL.iter().position(|e| *e == end).unwrap_or(0);
    form::End::ALL[(at + 1) % form::End::ALL.len()]
}

#[allow(clippy::too_many_arguments)]
pub(super) fn overlay(
    mut contexts: EguiContexts,
    camera: Single<(&Camera, &GlobalTransform), With<ViewportCamera>>,
    window: Single<&Window, With<PrimaryWindow>>,
    safe: Res<SafeViewport>,
    capture: Res<Capture>,
    mut glass: ResMut<GlassSurfaces>,
    snap: Res<Snapping>,
    tool: Res<EditorTool>,
    mut history: ResMut<History>,
    mut held: ResMut<RoofDrag>,
    mut drag: Local<Option<Drag>>,
    mut roofs: Query<(
        &ObjectId,
        &mut Surface,
        &Generated,
        &InheritedVisibility,
        &Selected,
    )>,
) -> Result {
    if capture.hiding() || (*tool != EditorTool::Select && drag.is_none()) {
        return Ok(());
    }
    let ctx = contexts.ctx_mut()?;
    let (down, escape, pointer, ctrl) = ctx.input(|i| {
        (
            i.pointer.primary_down(),
            i.key_pressed(egui::Key::Escape),
            i.pointer.interact_pos(),
            i.modifiers.ctrl,
        )
    });
    let selected = roofs
        .iter()
        .filter(|(_, s, g, visible, _)| s.roof && g.handles.is_some() && visible.get())
        .max_by_key(|(.., order)| order.0)
        .map(|(id, ..)| *id);
    if let Some(d) = drag.as_ref() {
        let roof = roofs.iter_mut().find(|(id, ..)| **id == d.id);
        let Some((_, mut s, ..)) = roof.filter(|_| selected == Some(d.id)) else {
            *drag = None;
            held.0 = None;
            return Ok(());
        };
        if escape || !window.focused {
            s.set_if_neq(d.before.clone());
            *drag = None;
            held.0 = None;
            return Ok(());
        }
        if let Some(p) = pointer.filter(|p| *p != d.from) {
            let raw = d.start + (p - d.from).dot(d.metre) / d.metre.length_sq();
            let step = snap.translate_step().filter(|_| !ctrl);
            let value = step.map_or(raw, |step| crate::snapping::snap(raw, step.min(0.1)));
            let mut profile = match d.grip {
                Grip::Height => raised(&d.before, d.start, value),
                Grip::Overhang => Profile {
                    overhang: value.clamp(0., 3.),
                    ..d.before.profile
                },
            };
            // What else changed meanwhile stays.
            profile.trim = s.profile.trim;
            if s.profile != profile {
                s.profile = profile;
            }
        }
        if !down {
            let d = drag.take().unwrap();
            held.0 = None;
            if *s != d.before {
                history.record(Transaction::new(
                    match d.grip {
                        Grip::Height => "Change roof height",
                        Grip::Overhang => "Change roof overhang",
                    },
                    vec![Change::Surface {
                        id: d.id,
                        before: d.before,
                        after: s.clone(),
                    }],
                ));
            }
        }
    }
    let Some((id, mut s, cache, ..)) = roofs.iter_mut().find(|(id, ..)| Some(**id) == selected)
    else {
        return Ok(());
    };
    let (Some(handles), Some(viewport)) = (&cache.handles, safe.0) else {
        return Ok(());
    };
    if viewport.width() < 200. || viewport.height() < 90. {
        return Ok(());
    }
    let ppp = ctx.pixels_per_point();
    let (camera, view) = *camera;
    let project = |p: Vec3| {
        let p = camera.world_to_viewport(view, p).ok()? * window.scale_factor() / ppp;
        Some(egui::pos2(p.x, p.y))
    };
    let within = viewport.shrink2(egui::vec2(50., 18.));
    let ink = egui::Color32::from_white_alpha(200);
    let painter = ctx
        .layer_painter(egui::LayerId::new(
            egui::Order::Background,
            egui::Id::new("roof handles"),
        ))
        .with_clip_rect(viewport);
    let mut grips = Vec::new();
    let height = handles.peak.y - cache.plan.y;
    let foot = Vec3::new(handles.peak.x, cache.plan.y, handles.peak.z);
    if let (Some(base), Some(top)) = (project(foot), project(handles.peak)) {
        painter.line_segment([base, top], (1.5, ink));
        painter.circle_filled(top, 4., ink);
        let slope = if s.profile.by_height {
            String::new()
        } else {
            format!("  ·  {:.0}°", s.profile.pitch)
        };
        let metre = project(handles.peak + Vec3::Y * 0.1)
            .map_or(100., |q| (q.y - top.y).abs() * 10.)
            .max(30.);
        grips.push((
            Grip::Height,
            top - egui::vec2(0., 30.),
            format!("↕  {height:.2} m{slope}"),
            height,
            egui::vec2(0., -metre),
            egui::CursorIcon::ResizeVertical,
            "Roof height · Drag up or down · Ctrl for free movement",
        ));
    }
    // The eave facing the view.
    let eye = view.translation();
    let eave = handles
        .eaves
        .iter()
        .copied()
        .min_by(|a, b| a.distance(eye).total_cmp(&b.distance(eye)));
    let out = |eave: Vec3| {
        let points = &cache.plan.points;
        let eave = eave.xz();
        // Away from the wall the eave runs along.
        let near = points
            .iter()
            .zip(points.iter().cycle().skip(1))
            .min_by(|a, b| {
                let far =
                    |(a, b): &(&Vec2, &Vec2)| geometry::segment_distance(eave, eave, **a, **b);
                far(a).total_cmp(&far(b))
            });
        near.map_or(Vec2::X, |(a, b)| {
            let n = (*b - *a).normalize_or_zero().perp();
            let sign = if geometry::signed_area(points) > 0. {
                -1.
            } else {
                1.
            };
            n * sign
        })
    };
    if let Some((eave, at)) = eave.and_then(|e| Some((e, project(e)?))) {
        let out = out(eave);
        let along = project(eave + Vec3::new(out.x, 0., out.y) * 0.1)
            .map_or(egui::Vec2::ZERO, |q| (q - at) * 10.);
        // Seen end on, down is out; far away it still moves at a hand's pace.
        let metre = if along.length() < 4. {
            egui::vec2(0., 60.)
        } else {
            along.normalized() * along.length().max(40.)
        };
        painter.circle_filled(at, 4., ink);
        grips.push((
            Grip::Overhang,
            at + egui::vec2(0., 34.),
            format!("↔  {:.2} m", s.profile.overhang),
            s.profile.overhang,
            metre,
            egui::CursorIcon::Move,
            "Overhang · Drag away from the wall for more · Ctrl for free movement",
        ));
    }
    let taken = drag.is_some();
    for (grip, at, text, start, metre, cursor, hint) in grips {
        let response = chrome::handle_badge(
            ctx,
            &mut glass,
            ("roof grip", grip == Grip::Height),
            within.clamp(at),
            &text,
            cursor,
            hint,
        );
        if response.drag_started_by(egui::PointerButton::Primary)
            && drag.is_none()
            && let Some(from) = ctx.input(|i| i.pointer.press_origin())
        {
            held.0 = Some(*id);
            *drag = Some(Drag {
                id: *id,
                grip,
                before: s.clone(),
                start,
                from,
                metre,
            });
        }
    }
    if taken || s.profile.shape == Shape::Shed || handles.ends.len() > MAX_ENDS {
        return Ok(());
    }
    let mut change = None;
    for (i, spot) in handles.ends.iter().enumerate() {
        let Some(at) = project(spot.at).filter(|p| within.contains(*p)) else {
            continue;
        };
        painter.circle_filled(at, 3., ink);
        let response = chrome::handle_badge(
            ctx,
            &mut glass,
            ("roof end", i),
            at,
            spot.end.label(),
            egui::CursorIcon::PointingHand,
            "This end of the roof · Click for gable, clipped gable or hip",
        );
        if response.clicked() {
            change = Some((spot.key, next(spot.end)));
        }
    }
    if let Some((at, end)) = change {
        let before = s.clone();
        s.form.set_end(at, end);
        history.record(Transaction::new(
            format!("Change roof end to {}", end.label().to_lowercase()),
            vec![Change::Surface {
                id: *id,
                before,
                after: s.clone(),
            }],
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn height_changes_the_pitch_or_the_rise() {
        let mut roof = Surface {
            level: 1,
            source: vec![],
            polygon: vec![],
            ceiling: true,
            roof: true,
            profile: Profile {
                shape: Shape::Hip,
                pitch: 45.,
                ..default()
            },
            thickness: 0.15,
            elevation: 3.,
            parts: default(),
            form: default(),
            holes: vec![],
        };
        // Half as high: half the slope.
        let low = raised(&roof, 4., 2.);
        assert!((low.pitch.to_radians().tan() - 0.5).abs() < 1e-4);
        assert!(!low.by_height);
        roof.profile.shape = Shape::Mansard;
        let high = raised(&roof, 3., 3.5);
        assert!(high.by_height && high.rise == 3.5);
    }

    #[test]
    fn a_click_goes_through_every_end() {
        let start = form::End::Gable;
        let second = next(start);
        assert_ne!(second, next(second));
        assert_eq!(next(next(second)), start);
    }
}
