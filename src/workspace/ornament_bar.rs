//! The Ornament panel: the settings of the selected ornament, with the
//! Select tool or picked with the Mass tool. Edits are live, one undo step
//! per change. The fields come from the part's own table of settings.

use bevy::prelude::*;
use bevy_egui::EguiContexts;
use bevy_egui::egui;

use super::chrome::MUTED;
use super::docks;
use crate::glass::GlassSurfaces;
use crate::levels::Levels;
use crate::look::Capture;
use crate::mass::{Mass, MassEdit, Target};
use crate::ornament::{Kind, Ornament, OrnamentEdit, OrnamentKind, OrnamentRequest, Param};
use crate::selection::Selected;
use crate::walls::EditorTool;

/// Settings that do nothing for this kind of window are left out.
fn shown(part: &Ornament, key: &str) -> bool {
    use crate::ornament::TraceryKind::{Lights, Rose};
    let Ornament::Window(w) = part else {
        return true;
    };
    match key {
        "height" | "head" | "lights" => w.kind == Lights,
        "petals" | "rings" | "hub" => w.kind == Rose,
        "colour" => w.glass,
        _ => true,
    }
}

/// The control of one setting; whether its value is final (not still being
/// dragged).
fn control(ui: &mut egui::Ui, param: &Param, value: &mut f32, prefix: &str) -> bool {
    let range = param.min..=param.max;
    let drag = match param.kind {
        Kind::Switch => {
            let mut on = *value >= 0.5;
            let r = crate::workspace::chrome::checkbox(ui, &mut on, prefix.trim())
                .on_hover_text(param.hint);
            *value = f32::from(u8::from(on));
            return r.changed();
        }
        Kind::Choice(names) => {
            let mut chosen = *value as usize;
            egui::ComboBox::from_id_salt(param.key)
                .selected_text(names.get(chosen).copied().unwrap_or_default())
                .width(92.0)
                .show_ui(ui, |ui| {
                    for (i, name) in names.iter().enumerate() {
                        ui.selectable_value(&mut chosen, i, *name);
                    }
                })
                .response
                .on_hover_text(param.hint);
            let changed = chosen as f32 != *value;
            *value = chosen as f32;
            return changed;
        }
        Kind::Metres => egui::DragValue::new(value)
            .speed(0.02)
            .max_decimals(3)
            .suffix(" m"),
        Kind::Degrees => egui::DragValue::new(value)
            .speed(0.2)
            .max_decimals(1)
            .suffix("°"),
        Kind::Ratio => egui::DragValue::new(value).speed(0.005).max_decimals(3),
        Kind::Count => egui::DragValue::new(value).speed(0.1).max_decimals(0),
    };
    let drag = drag.range(range).prefix(prefix);
    // Under its name in a row of its own, or as one of many in the bar.
    let r = if prefix.is_empty() {
        ui.add_sized(super::chrome::field(ui), drag)
    } else {
        ui.add(drag)
    }
    .on_hover_text(param.hint);
    settled(&r)
}

/// Whether a number that was dragged or typed is final.
fn settled(r: &egui::Response) -> bool {
    r.drag_stopped() || r.lost_focus() || (r.changed() && !r.dragged() && !r.has_focus())
}

/// One setting with its name in front of its value.
pub(crate) fn field(ui: &mut egui::Ui, param: &Param, value: &mut f32) -> bool {
    control(ui, param, value, &format!("{} ", param.label))
}

/// What a setting is called in a row of its own.
fn name(param: &Param) -> &'static str {
    match (param.label, param.key) {
        ("W", "width") => "Width",
        ("H", "height") => "Height",
        ("D", "depth") => "Depth",
        ("", "colour") => "Colours",
        ("", "kind") => "Kind",
        ("", "pediment") => "Pediment",
        ("", "style") => "Style",
        ("", _) => "Type",
        (label, _) => label,
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn ornament_bar(
    mut contexts: EguiContexts,
    tool: Res<EditorTool>,
    mass_edit: Res<MassEdit>,
    masses: Query<(Entity, &Mass, &Transform, Option<&ChildOf>)>,
    selected: Query<(Entity, &Selected)>,
    levels: Res<Levels>,
    mut edit: ResMut<OrnamentEdit>,
    mut glass: ResMut<GlassSurfaces>,
    capture: Res<Capture>,
) -> Result {
    if capture.hiding() {
        return Ok(());
    }
    let entity = match *tool {
        EditorTool::Mass => match mass_edit.picked {
            Some(Target::Mass(face)) => Some(face.entity),
            _ => None,
        },
        EditorTool::Select => selected.iter().max_by_key(|(_, s)| s.0).map(|(e, _)| e),
        _ => None,
    };
    let Some((entity, mass, at, parent)) = entity.and_then(|e| masses.get(e).ok()) else {
        return Ok(());
    };
    let Some(before) = mass.ornament else {
        return Ok(());
    };
    let ctx = contexts.ctx_mut()?;
    let busy = mass_edit.busy();
    let floor = levels
        .rows
        .iter()
        .find(|l| l.id == mass.level)
        .map_or(0.0, |l| l.elevation);
    let (mut part, mut place) = (before, *at);
    let mut commit = false;
    docks::settings(ctx, &mut glass, "Ornament", 280.0, |ui| {
        ui.add_enabled_ui(!busy, |ui| {
            ui.horizontal(|ui| {
                ui.strong(part.kind().label());
                if part != part.kind().part()
                    && ui
                        .small_button("Reset")
                        .on_hover_text("The settings it came with")
                        .clicked()
                {
                    let radius = numbers_of(&part, "radius");
                    part = part.kind().part();
                    if let Some(radius) = radius {
                        part.set("radius", radius);
                    }
                    commit = true;
                }
            });
            super::chrome::properties("ornament_fields").show(ui, |ui| {
                // What hangs on something else moves with it.
                if parent.is_none() {
                    let mut up = place.translation.y - floor;
                    ui.label("From floor");
                    let r = ui
                        .add_sized(
                            super::chrome::field(ui),
                            egui::DragValue::new(&mut up)
                                .range(-100.0..=500.0)
                                .speed(0.02)
                                .max_decimals(3)
                                .suffix(" m"),
                        )
                        .on_hover_text("Height of its foot over the floor it belongs to");
                    commit |= settled(&r);
                    if r.changed() {
                        place.translation.y = up + floor;
                    }
                    ui.end_row();
                }
                let mut size = place.scale.x * 100.0;
                ui.label("Size");
                let r = ui
                    .add_sized(
                        super::chrome::field(ui),
                        egui::DragValue::new(&mut size)
                            .range(5.0..=1000.0)
                            .speed(0.5)
                            .max_decimals(1)
                            .suffix(" %"),
                    )
                    .on_hover_text("All of it larger or smaller");
                commit |= settled(&r);
                if r.changed() {
                    place.scale *= size * 0.01 / place.scale.x.max(1e-4);
                }
                ui.end_row();
                let mut numbers = part.numbers();
                for (param, value) in part.kind().params().iter().zip(&mut numbers) {
                    // The wall it is on gives its curve.
                    if !shown(&part, param.key) || param.key == "radius" {
                        continue;
                    }
                    ui.label(name(param)).on_hover_text(param.hint);
                    commit |= control(ui, param, value, "");
                    ui.end_row();
                }
                part = Ornament::from_numbers(part.kind(), &numbers);
            });
            let hint = if *tool == EditorTool::Mass {
                "Editing a face makes it a plain shape; undo restores these."
            } else {
                "Drag it to move it. Ctrl moves freely."
            };
            ui.label(egui::RichText::new(hint).small().color(MUTED));
        });
    });
    if part != before {
        edit.requests.push(OrnamentRequest::Set(entity, part));
    }
    if place != *at {
        edit.requests.push(OrnamentRequest::Place(entity, place));
    }
    if commit {
        edit.requests.push(OrnamentRequest::Commit);
    }
    Ok(())
}

fn numbers_of(part: &Ornament, key: &str) -> Option<f32> {
    let kind: OrnamentKind = part.kind();
    let i = kind.params().iter().position(|p| p.key == key)?;
    part.numbers().get(i).copied()
}
