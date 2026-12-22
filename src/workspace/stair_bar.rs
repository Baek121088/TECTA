//! The stair row at the foot of the viewport, in the Mass tool: the picked
//! stair's settings (edited live, one undo step per change) or, while a
//! Stair or Spiral shape is chosen, those of the next one drawn.

use bevy::prelude::*;
use bevy_egui::EguiContexts;
use bevy_egui::egui::{self, pos2};

use super::chrome::{ACCENT_BRIGHT, MUTED, show_glass_area};
use crate::camera::SafeViewport;
use crate::glass::{GlassKind, GlassSurfaces};
use crate::look::Capture;
use crate::mass::{Mass, MassDefaults, MassEdit, MassShape, Target};
use crate::stairs::{Stair, StairEdit, StairKind, StairRequest, steps_for};
use crate::walls::EditorTool;
use crate::walls::railing::RailStyle;

fn done(r: &egui::Response) -> bool {
    r.drag_stopped() || r.lost_focus() || (r.changed() && !r.dragged() && !r.has_focus())
}

fn metres<'a>(
    value: &'a mut f32,
    range: std::ops::RangeInclusive<f32>,
    prefix: &str,
) -> egui::DragValue<'a> {
    egui::DragValue::new(value)
        .range(range)
        .speed(0.01)
        .max_decimals(3)
        .prefix(prefix)
        .suffix(" m")
}

#[allow(clippy::too_many_arguments)]
pub(super) fn stair_bar(
    mut contexts: EguiContexts,
    tool: Res<EditorTool>,
    mut defaults: ResMut<MassDefaults>,
    mass_edit: Res<MassEdit>,
    masses: Query<&Mass>,
    mut stairs: ResMut<StairEdit>,
    (safe, mut glass, capture, levels): (
        Res<SafeViewport>,
        ResMut<GlassSurfaces>,
        Res<Capture>,
        Res<crate::levels::Levels>,
    ),
) -> Result {
    if *tool != EditorTool::Mass || capture.hiding() {
        return Ok(());
    }
    let picked = match mass_edit.picked {
        Some(Target::Mass(face)) => masses
            .get(face.entity)
            .ok()
            .and_then(|m| m.stair.map(|s| (face.entity, s, m.level))),
        _ => None,
    };
    let drawing =
        matches!(defaults.shape, MassShape::Stair | MassShape::Spiral) && !defaults.inspect;
    if picked.is_none() && !drawing {
        return Ok(());
    }
    let Some(viewport) = safe.0 else {
        return Ok(());
    };
    let ctx = contexts.ctx_mut()?;
    let busy = mass_edit.busy();
    let note = stairs.note.clone();
    let before: Stair = picked.map_or(defaults.stair, |p| p.1);
    let mut s = before;
    if picked.is_none() {
        s.kind = if defaults.shape == MassShape::Spiral {
            StairKind::Spiral
        } else {
            StairKind::Straight
        };
    }
    let mut commit = false;
    let mut cut = false;
    show_glass_area(
        ctx,
        &mut glass,
        "stair_bar",
        pos2(viewport.center().x, viewport.bottom()),
        egui::Align2::CENTER_BOTTOM,
        egui::Margin::symmetric(10, 6),
        GlassKind::Capsule,
        |ui| {
            ui.set_max_width((viewport.width() - 24.0).max(220.0));
            ui.add_enabled_ui(!busy, |ui| {
                ui.horizontal_wrapped(|ui| {
                                                        ui.label(
                                egui::RichText::new(if picked.is_some() {
                                    "Stair"
                                } else {
                                    "New stair"
                                })
                                .color(MUTED),
                            );
                            if picked.is_some() {
                                for kind in StairKind::ALL {
                                    if ui.selectable_label(s.kind == kind, kind.label()).clicked()
                                        && s.kind != kind
                                    {
                                        s.kind = kind;
                                        commit = true;
                                    }
                                }
                            }
                            let r = ui
                                .add(metres(&mut s.width, 0.3..=20.0, "W "))
                                .on_hover_text(if s.kind == StairKind::Spiral {
                                    "From the newel post to the outer edge"
                                } else {
                                    "Width of the flight"
                                });
                            commit |= done(&r);
                            if let Some((_, _, level)) = picked {
                                let r = ui
                                    .add(metres(&mut s.height, 0.1..=50.0, "H "))
                                    .on_hover_text("Total rise, floor to floor");
                                commit |= done(&r);
                                let r = ui
                                    .add(
                                        egui::DragValue::new(&mut s.steps)
                                            .range(1..=200)
                                            .speed(0.1)
                                            .suffix(" steps"),
                                    )
                                    .on_hover_text("Steps; each rises H ÷ steps");
                                commit |= done(&r);
                                let storey = levels
                                    .rows
                                    .iter()
                                    .find(|l| l.id == level)
                                    .map(|l| l.height);
                                if let Some(storey) = storey
                                    && ui
                                        .button("Fit storey")
                                        .on_hover_text(
                                            "Rise exactly one storey, at a comfortable step",
                                        )
                                        .clicked()
                                {
                                    s.height = storey;
                                    s.steps = steps_for(storey);
                                    commit = true;
                                }
                            }
                            let r = ui
                                .add(metres(&mut s.tread, 0.12..=0.8, "Tread "))
                                .on_hover_text(if s.kind == StairKind::Spiral {
                                    "Going of each step along the walking line"
                                } else {
                                    "Going of each step"
                                });
                            commit |= done(&r);
                            if picked.is_some() {
                                let measure = match s.kind {
                                    StairKind::Straight => format!(
                                        "rise {:.3} · run {:.2} m",
                                        s.riser(),
                                        s.run()
                                    ),
                                    StairKind::Spiral => format!(
                                        "rise {:.3} · {:.2} turns",
                                        s.riser(),
                                        s.turns()
                                    ),
                                };
                                ui.label(egui::RichText::new(measure).color(MUTED));
                            }
                            ui.separator();
                            let r = ui.checkbox(&mut s.solid, "Solid").on_hover_text(
                                if s.kind == StairKind::Spiral {
                                    "Stacked stone steps; off: thin treads"
                                } else {
                                    "Filled to the floor; off: a sloped underside"
                                },
                            );
                            commit |= r.changed();
                            egui::ComboBox::from_id_salt("stair_rail")
                                .selected_text(s.rail.label())
                                .width(96.0)
                                .show_ui(ui, |ui| {
                                    for style in RailStyle::ALL {
                                        if ui.selectable_label(s.rail == style, style.label()).clicked()
                                            && s.rail != style
                                        {
                                            s.rail = style;
                                            commit = true;
                                        }
                                    }
                                });
                            if s.rail != RailStyle::None {
                                if s.kind == StairKind::Straight {
                                    commit |= ui.checkbox(&mut s.left, "Left").changed();
                                    commit |= ui.checkbox(&mut s.right, "Right").changed();
                                } else {
                                    commit |= ui
                                        .checkbox(&mut s.right, "Outer")
                                        .on_hover_text("Railing on the outer edge")
                                        .changed();
                                }
                            }
                            if s.kind == StairKind::Spiral {
                                commit |= ui
                                    .checkbox(&mut s.clockwise, "Clockwise")
                                    .on_hover_text("Turning clockwise going up, seen from above")
                                    .changed();
                            }
                            if picked.is_some() {
                                ui.separator();
                                cut = ui
                                    .button("Cut floor above")
                                    .on_hover_text(
                                        "Open the floor or flat ceiling this stair climbs through, where headroom runs out. The opening stays where it is cut: if the stair moves or goes, remove it in Surfaces (Remove on Apply) and cut again",
                                    )
                                    .clicked();
                                ui.label(
                                    egui::RichText::new(
                                        "Face edits make it a free mass; undo restores these",
                                    )
                                    .small()
                                    .color(MUTED),
                                );
                            }
                            if let Some(note) = &note {
                                ui.label(egui::RichText::new(note).color(ACCENT_BRIGHT));
                            }
                        });
                    });
        },
    );
    if let Some((entity, ..)) = picked {
        if s != before {
            stairs.requests.push(StairRequest::Set(entity, s));
            // The next stair drawn follows the last one edited.
            defaults.stair = Stair {
                rail: defaults.stair.rail,
                ..s
            };
        }
        if commit {
            stairs.requests.push(StairRequest::Commit);
        }
        if cut {
            stairs.requests.push(StairRequest::CutFloor(entity));
        }
    } else if s != defaults.stair {
        defaults.stair = s;
    }
    Ok(())
}
