//! Ceiling heights are measured from the storey datum to the low soffit.
use super::*;
use crate::{
    camera::{SafeViewport, ViewportCamera},
    glass::{GlassKind, GlassSurfaces},
    look::Capture,
    selection::Selected,
    snapping::{self, Snapping},
};
use bevy::window::PrimaryWindow;

pub(super) struct Drag {
    id: ObjectId,
    before: Surface,
    start: f32,
    y: f32,
    pixels_per_metre: f32,
    draft_offset: Option<f32>,
}
fn adjusted(start: f32, delta: f32, scale: f32, step: Option<f32>) -> f32 {
    let raw = start - delta / scale;
    step.map_or(raw, |step| snapping::snap(raw, step))
        .clamp(-10000., 10000.)
}

#[allow(clippy::too_many_arguments)]
pub(super) fn overlay(
    mut contexts: EguiContexts,
    camera: Single<(&Camera, &GlobalTransform), With<ViewportCamera>>,
    window: Single<&Window, With<PrimaryWindow>>,
    safe: Res<SafeViewport>,
    capture: Res<Capture>,
    mut glass: ResMut<GlassSurfaces>,
    levels: Res<crate::levels::Levels>,
    snap: Res<Snapping>,
    tool: Res<crate::walls::EditorTool>,
    mut history: ResMut<History>,
    mut panel: ResMut<SurfacePanel>,
    mut drag: Local<Option<Drag>>,
    mut objects: Query<(
        &ObjectId,
        &mut Surface,
        &Generated,
        &GlobalTransform,
        &InheritedVisibility,
        Option<&Selected>,
    )>,
) -> Result {
    if capture.hiding() || (*tool != crate::walls::EditorTool::Select && drag.is_none()) {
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
    let selected = objects
        .iter()
        .filter_map(|(id, s, _, _, vis, sel)| {
            (s.ceiling && !s.roof && vis.get() && s.level == levels.active).then_some((sel?.0, *id))
        })
        .max_by_key(|x| x.0)
        .map(|x| x.1);
    if let Some(d) = drag.as_ref() {
        let Some((_, mut s, _, _, _, _)) = objects.iter_mut().find(|(id, ..)| **id == d.id) else {
            *drag = None;
            return Ok(());
        };
        if escape || selected != Some(d.id) || !window.focused {
            if let Some(offset) = d.draft_offset {
                panel.elevation = offset;
            } else {
                s.set_if_neq(d.before.clone());
            }
            *drag = None;
            return Ok(());
        }
        if let Some(p) = pointer {
            let height = adjusted(
                d.start,
                p.y - d.y,
                d.pixels_per_metre,
                if ctrl { None } else { snap.translate_step() },
            );
            let value = d.before.elevation + (height - d.start);
            if let Some(offset) = d.draft_offset {
                panel.elevation = offset + (height - d.start);
            } else if s.elevation != value {
                s.elevation = value;
            }
        }
        if !down {
            let d = drag.take().unwrap();
            if d.draft_offset.is_none() && *s != d.before {
                history.record(Transaction::new(
                    "Adjust ceiling height".to_owned(),
                    vec![Change::Surface {
                        id: d.id,
                        before: d.before,
                        after: s.clone(),
                    }],
                ));
            }
        }
    }
    let Some(selected) = selected else {
        return Ok(());
    };
    let Some((id, s, cache, world, _, _)) = objects.iter().find(|(id, ..)| **id == selected) else {
        return Ok(());
    };
    let Some(viewport) = safe.0 else {
        return Ok(());
    };
    let ppp = ctx.pixels_per_point();
    if viewport.width() < 140. || viewport.height() < 64. {
        return Ok(());
    }
    let (camera, view) = *camera;
    let project = |y| {
        let p = camera
            .world_to_viewport(view, world.transform_point(plan_to_world(cache.anchor, y)))
            .ok()?
            * window.scale_factor()
            / ppp;
        Some(egui::pos2(p.x, p.y))
    };
    let editing = panel.open && panel.mode == 1 && panel.editing == Some(*id);
    let y = if editing {
        cache.plan.y
    } else {
        cache.plan.y + (s.elevation - cache.elevation)
    };
    let Some(anchor) = project(y) else {
        return Ok(());
    };
    let datum = levels.current().elevation;
    let height = y - datum;
    let badge = viewport
        .shrink2(egui::vec2(64., 18.))
        .clamp(anchor + egui::vec2(68., -26.));
    let ink = egui::Color32::from_rgb(245, 245, 245);
    let accent = egui::Color32::from_rgb(255, 255, 255);
    let painter = ctx
        .layer_painter(egui::LayerId::new(
            egui::Order::Background,
            egui::Id::new("ceiling datum"),
        ))
        .with_clip_rect(viewport);
    if let Some(base) = project(datum) {
        painter.line_segment([base, anchor], (1.5, ink.gamma_multiply(0.75)));
        painter.line_segment(
            [base - egui::vec2(6., 0.), base + egui::vec2(6., 0.)],
            (1.5, ink.gamma_multiply(0.75)),
        );
    }
    painter.line_segment([anchor, badge], (1.5, accent));
    painter.circle_filled(anchor, 4., accent);
    let area = egui::Area::new(egui::Id::new(("ceiling height", id.0)))
        .order(egui::Order::Middle)
        .movable(false)
        .fixed_pos(badge)
        .pivot(egui::Align2::CENTER_CENTER)
        .show(ctx, |ui| {
            ui.add(
                egui::Button::new(
                    egui::RichText::new(format!("↕  {height:.3} m"))
                        .monospace()
                        .color(ink),
                )
                .min_size(egui::vec2(114., 28.))
                .fill(crate::workspace::chrome::PANEL_FILL)
                .stroke(egui::Stroke::NONE)
                .sense(egui::Sense::click_and_drag()),
            )
            .on_hover_cursor(egui::CursorIcon::ResizeVertical)
            .on_hover_text(
                "Height above level · Drag up/down · Ctrl for free movement · Click to edit",
            )
        });
    glass.push_logical(
        area.response.rect,
        f32::from(crate::workspace::chrome::CONTROL_RADIUS),
        GlassKind::Pill,
        ppp,
    );
    let response = area.inner;
    if response.clicked() {
        panel.open = true;
        if panel.mode != 1 {
            panel.editing = None;
        }
    }
    if response.drag_started_by(egui::PointerButton::Primary)
        && drag.is_none()
        && !(editing && panel.paused)
        && let Some(origin) = ctx.input(|i| i.pointer.press_origin())
    {
        let pixels_per_metre = project(y + 0.1)
            .map_or(100., |q| (q.y - anchor.y).abs() * 10.)
            .max(40.);
        *drag = Some(Drag {
            id: *id,
            before: s.clone(),
            start: height,
            y: origin.y,
            pixels_per_metre,
            draft_offset: editing.then_some(panel.elevation),
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn vertical_drag_uses_level_height_and_snap() {
        assert!((adjusted(2.93, -26., 100., Some(0.1)) - 3.2).abs() < 1e-5);
        assert!((adjusted(2.93, 26., 100., None) - 2.67).abs() < 1e-5);
    }
}
