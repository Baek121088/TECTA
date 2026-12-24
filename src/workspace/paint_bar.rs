//! The Paint tool's options above the tools: the material on the brush, how far
//! a click reaches, the eraser, and the pattern of what was painted last.

use bevy::prelude::*;
use bevy_egui::EguiContexts;
use bevy_egui::egui::{self, vec2};

use super::chrome::{self, MUTED};
use super::docks;
use crate::glass::GlassSurfaces;
use crate::look::Capture;
use crate::materials::MaterialLibrary;
use crate::paint::pattern::Tidy;
use crate::paint::{Brush, Reach};
use crate::walls::EditorTool;

/// Whether a field's edit is finished.
fn done(r: &egui::Response) -> bool {
    r.drag_stopped() || r.lost_focus() || (r.changed() && !r.dragged() && !r.has_focus())
}

pub(super) fn paint_bar(
    mut contexts: EguiContexts,
    tool: Res<EditorTool>,
    mut brush: ResMut<Brush>,
    mut lib: ResMut<MaterialLibrary>,
    mut glass: ResMut<GlassSurfaces>,
    capture: Res<Capture>,
) -> Result {
    if *tool != EditorTool::Paint || capture.hiding() {
        return Ok(());
    }
    let ctx = contexts.ctx_mut()?;
    let held = brush.material.and_then(|id| lib.get(id));
    let name = held.map_or("Pick a material".to_owned(), |m| m.name.clone());
    let colour = held.map(|m| m.base_color.map(|c| (c * 255.0).round() as u8));
    let (mut reach, mut erase) = (brush.reach, brush.erase);
    let mut open = lib.open;
    let mut pattern = brush.pattern.clone();
    let (mut changed, mut commit) = (false, false);
    let mut arranging = brush.arranging;
    let mut tidy = None;
    docks::bar(ctx, &mut glass, "paint_bar", |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            for (on, label, hint) in [
                (false, "Paint", "Put the material on faces"),
                (
                    true,
                    "Move pattern",
                    "Slide, size and turn the pattern on a face with the mouse  (V)",
                ),
            ] {
                if ui
                    .selectable_label(arranging == on, label)
                    .on_hover_text(hint)
                    .clicked()
                {
                    arranging = on;
                }
            }
            chrome::divider(ui);
            if arranging {
                for (own, label, hint) in [
                    (
                        Tidy::Fit,
                        "Fit to face",
                        "One repeat over the whole face, as for a picture",
                    ),
                    (
                        Tidy::Whole,
                        "No cut tiles",
                        "Whole repeats only, starting in the corner",
                    ),
                    (Tidy::Turn, "Turn 90°", "A quarter turn"),
                    (Tidy::Reset, "Reset", "Back to how the material comes"),
                ] {
                    if ui
                        .add_enabled(pattern.is_some(), egui::Button::new(label))
                        .on_hover_text(hint)
                        .on_disabled_hover_text("Click a painted face first")
                        .clicked()
                    {
                        tidy = Some(own);
                    }
                }
            } else if let Some([r, g, b]) = colour {
                let (rect, _) = ui.allocate_exact_size(vec2(14.0, 14.0), egui::Sense::hover());
                ui.painter()
                    .circle_filled(rect.center(), 6.5, egui::Color32::from_rgb(r, g, b));
            }
            if !arranging
                && ui
                    .button(name)
                    .on_hover_text("Choose another material")
                    .clicked()
            {
                open = !open;
            }
            chrome::divider(ui);
            for (key, r) in Reach::ALL.into_iter().enumerate() {
                if ui
                    .selectable_label(reach == r, r.label())
                    .on_hover_text(format!("{}  ({})", r.hint(), key + 1))
                    .clicked()
                {
                    reach = r;
                }
            }
            if !arranging {
                chrome::divider(ui);
                ui.toggle_value(&mut erase, "Remove")
                    .on_hover_text("Take paint off again: back to the object's own material  (N)");
            }
            if let Some(p) = &mut pattern {
                chrome::divider(ui);
                ui.label(egui::RichText::new("Pattern").color(MUTED));
                let mut size = p.real_world_scale.x;
                let r = ui
                    .add(
                        egui::DragValue::new(&mut size)
                            .range(0.05..=50.0)
                            .speed(0.01)
                            .max_decimals(2)
                            .prefix("Size ")
                            .suffix(" m"),
                    )
                    .on_hover_text("How large the pattern is on what was painted last");
                if r.changed() {
                    // Keep its proportions.
                    p.real_world_scale *= size / p.real_world_scale.x.max(1e-4);
                }
                changed |= r.changed();
                commit |= done(&r);
                let r = ui
                    .add(
                        egui::DragValue::new(&mut p.rotation_deg)
                            .range(-360.0..=360.0)
                            .speed(1.0)
                            .max_decimals(1)
                            .prefix("Turn ")
                            .suffix("°"),
                    )
                    .on_hover_text(
                        "The direction of the pattern (R turns it by 90° under the pointer)",
                    );
                changed |= r.changed();
                commit |= done(&r);
            }
        });
    });
    if lib.open != open {
        lib.open = open;
    }
    if brush.arranging != arranging {
        brush.arranging = arranging;
    }
    if tidy.is_some() {
        brush.tidy = tidy;
    }
    if brush.reach != reach {
        brush.reach = reach;
    }
    if brush.erase != erase {
        brush.erase = erase;
    }
    if let Some(p) = pattern.filter(|_| changed || commit) {
        brush.request = Some((p, commit));
    }
    Ok(())
}
