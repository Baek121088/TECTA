//! The ornament row at the foot of the viewport, in the Mass tool: the picked
//! part's settings (edited live, one undo step per change) or, while the
//! Ornament shape is chosen, the kind and settings of the next one drawn. The
//! fields come from the part's own table of settings.

use bevy::prelude::*;
use bevy_egui::EguiContexts;
use bevy_egui::egui::{self, pos2};

use super::chrome::{MUTED, show_glass_area};
use crate::camera::SafeViewport;
use crate::glass::{GlassKind, GlassSurfaces};
use crate::look::Capture;
use crate::mass::{Mass, MassDefaults, MassEdit, MassShape, Target};
use crate::ornament::{Kind, Ornament, OrnamentEdit, OrnamentKind, OrnamentRequest, Param};
use crate::walls::EditorTool;

/// Height over the floor at which a new part of this kind is useful.
pub(crate) fn lift(kind: OrnamentKind) -> f32 {
    match kind {
        OrnamentKind::Vault => 4.0,
        OrnamentKind::Window => 1.0,
        OrnamentKind::Spire | OrnamentKind::Buttress => 0.0,
        OrnamentKind::Balcony => 3.5,
        OrnamentKind::FrenchWindow => 3.5,
        OrnamentKind::Dormer => 10.0,
        OrnamentKind::Dome => 10.0,
        OrnamentKind::Cornice => 3.0,
        OrnamentKind::Console => 2.5,
        OrnamentKind::Garland => 2.5,
        OrnamentKind::ShopArch => 0.0,
        OrnamentKind::Awning => 2.5,
        OrnamentKind::SignBand => 3.0,
        OrnamentKind::Chimney => 10.0,
        OrnamentKind::Clock => 8.0,
    }
}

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

/// One field; whether its value is final (not still being dragged).
fn field(ui: &mut egui::Ui, param: &Param, value: &mut f32) -> bool {
    let range = param.min..=param.max;
    let prefix = format!("{} ", param.label);
    let drag = match param.kind {
        Kind::Switch => {
            let mut on = *value >= 0.5;
            let r = ui.checkbox(&mut on, param.label).on_hover_text(param.hint);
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
    let r = ui
        .add(drag.range(range).prefix(prefix))
        .on_hover_text(param.hint);
    r.drag_stopped() || r.lost_focus() || (r.changed() && !r.dragged() && !r.has_focus())
}

#[allow(clippy::too_many_arguments)]
pub(super) fn ornament_bar(
    mut contexts: EguiContexts,
    tool: Res<EditorTool>,
    mut defaults: ResMut<MassDefaults>,
    mass_edit: Res<MassEdit>,
    masses: Query<&Mass>,
    mut edit: ResMut<OrnamentEdit>,
    safe: Res<SafeViewport>,
    mut glass: ResMut<GlassSurfaces>,
    capture: Res<Capture>,
) -> Result {
    if *tool != EditorTool::Mass || capture.hiding() {
        return Ok(());
    }
    let mass = match mass_edit.picked {
        Some(Target::Mass(face)) => masses.get(face.entity).ok().map(|m| (face.entity, m)),
        _ => None,
    };
    let picked = mass.and_then(|(e, m)| m.ornament.map(|g| (e, g)));
    let drawing = defaults.shape == MassShape::Ornament
        && !defaults.inspect
        // A picked stair shows its own bar in this place.
        && mass.is_none_or(|(_, m)| m.stair.is_none());
    if picked.is_none() && !drawing {
        return Ok(());
    }
    let Some(viewport) = safe.0 else {
        return Ok(());
    };
    let ctx = contexts.ctx_mut()?;
    let busy = mass_edit.busy();
    let before = picked.map_or(defaults.ornament, |p| p.1);
    let mut part = before;
    let mut new_lift = defaults.lift;
    let mut commit = false;
    show_glass_area(
        ctx,
        &mut glass,
        "ornament_bar",
        pos2(viewport.center().x, viewport.bottom()),
        egui::Align2::CENTER_BOTTOM,
        egui::Margin::symmetric(10, 6),
        GlassKind::Capsule,
        |ui| {
            ui.set_max_width((viewport.width() - 24.0).max(220.0));
            ui.add_enabled_ui(!busy, |ui| {
                ui.horizontal_wrapped(|ui| {
                    if picked.is_some() {
                        ui.label(egui::RichText::new(part.kind().label()).color(MUTED));
                    } else {
                        for kind in OrnamentKind::ALL {
                            if ui
                                .selectable_label(part.kind() == kind, kind.label())
                                .clicked()
                                && part.kind() != kind
                            {
                                part = kind.part();
                                new_lift = lift(kind);
                            }
                        }
                        ui.separator();
                        ui.add(
                            egui::DragValue::new(&mut new_lift)
                                .range(-100.0..=200.0)
                                .speed(0.02)
                                .max_decimals(3)
                                .prefix("From floor ")
                                .suffix(" m"),
                        )
                        .on_hover_text(
                            "Height over the floor of the part's origin: a sill, a foot or a vault's springing",
                        );
                    }
                    let mut numbers = part.numbers();
                    for (param, value) in part.kind().params().iter().zip(&mut numbers) {
                        if shown(&part, param.key) {
                            commit |= field(ui, param, value);
                        }
                    }
                    part = Ornament::from_numbers(part.kind(), &numbers);
                    if picked.is_some() {
                        ui.label(
                            egui::RichText::new("Face edits make it a free mass; undo restores these")
                                .small()
                                .color(MUTED),
                        );
                    }
                });
            });
        },
    );
    if let Some((entity, _)) = picked {
        if part != before {
            edit.requests.push(OrnamentRequest::Set(entity, part));
        }
        if commit {
            edit.requests.push(OrnamentRequest::Commit);
        }
    } else if part != before || new_lift != defaults.lift {
        defaults.ornament = part;
        defaults.lift = new_lift;
    }
    Ok(())
}
