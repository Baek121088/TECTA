//! The Array tool's bar over the viewport: how the selection repeats and
//! how many times. The cursor's readout follows it.

use bevy::prelude::*;
use bevy_egui::EguiContexts;
use bevy_egui::egui::{self, pos2, vec2};

use super::chrome::{ACCENT_BRIGHT, MUTED, readout_pill, show_glass_area};
use crate::array::{ArrayEdit, ArrayMode, MAX_COPIES};
use crate::camera::SafeViewport;
use crate::glass::{GlassKind, GlassSurfaces};
use crate::look::Capture;
use crate::walls::EditorTool;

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

pub(super) fn array_bar(
    mut contexts: EguiContexts,
    tool: Res<EditorTool>,
    mut edit: ResMut<ArrayEdit>,
    safe: Res<SafeViewport>,
    mut glass: ResMut<GlassSurfaces>,
    capture: Res<Capture>,
) -> Result {
    if *tool != EditorTool::Array || capture.hiding() {
        return Ok(());
    }
    let Some(viewport) = safe.0 else {
        return Ok(());
    };
    let ctx = contexts.ctx_mut()?;
    let busy = edit.busy();
    let (selected, copies) = (edit.selected, edit.copies);
    let note = edit.note.clone();
    let path_name = edit.path_name.clone();
    let before = edit.settings;
    let mut s = before;
    let mut apply = false;
    show_glass_area(
        ctx,
        &mut glass,
        "array_bar",
        pos2(viewport.center().x, viewport.top()),
        egui::Align2::CENTER_TOP,
        egui::Margin::symmetric(10, 6),
        GlassKind::Capsule,
        |ui| {
            ui.set_max_width((viewport.width() - 24.0).max(220.0));
            ui.add_enabled_ui(!busy, |ui| {
                ui.horizontal_wrapped(|ui| {
                            for (i, mode) in ArrayMode::ALL.into_iter().enumerate() {
                                if ui
                                    .selectable_label(s.mode == mode, mode.label())
                                    .on_hover_text(format!("{}  ({})", mode.hint(), i + 1))
                                    .clicked()
                                {
                                    s.mode = mode;
                                }
                            }
                            ui.separator();
                            let counted = s.mode != ArrayMode::Wall || !s.fill;
                            ui.add_enabled(
                                counted,
                                egui::DragValue::new(&mut s.count)
                                    .range(1..=MAX_COPIES)
                                    .speed(0.1)
                                    .prefix("× "),
                            )
                            .on_hover_text("Copies to make; the original is not counted");
                            match s.mode {
                                ArrayMode::Line => {
                                    for (value, prefix, hint) in [
                                        (&mut s.step.x, "X ", "Step along X"),
                                        (&mut s.step.y, "Y ", "Step up"),
                                        (&mut s.step.z, "Z ", "Step along Z"),
                                    ] {
                                        ui.add(metres(value, -500.0..=500.0, prefix))
                                            .on_hover_text(hint);
                                    }
                                }
                                ArrayMode::Ring => {
                                    ui.add(
                                        egui::DragValue::new(&mut s.angle)
                                            .range(-360.0..=360.0)
                                            .speed(0.5)
                                            .max_decimals(2)
                                            .prefix("Turn ")
                                            .suffix("°"),
                                    )
                                    .on_hover_text(
                                        "Turn from one copy to the next, counter-clockwise from above",
                                    );
                                    if ui
                                        .button("Full circle")
                                        .on_hover_text(
                                            "Space the original and its copies evenly all round",
                                        )
                                        .clicked()
                                    {
                                        s.angle = 360.0 / (s.count + 1) as f32;
                                    }
                                    ui.add(metres(&mut s.rise, -50.0..=50.0, "Rise "))
                                        .on_hover_text("Rise from one copy to the next, for a spiral");
                                    let centre = match s.centre {
                                        Some(c) => format!("Centre {:.2}, {:.2}", c.x, c.y),
                                        None => "Click to place the centre".to_owned(),
                                    };
                                    ui.label(egui::RichText::new(centre).color(MUTED));
                                }
                                ArrayMode::Wall => {
                                    ui.add(metres(&mut s.spacing, -100.0..=100.0, "Every "))
                                        .on_hover_text(
                                            "Distance between copies along the wall; negative runs toward its start",
                                        );
                                    ui.checkbox(&mut s.fill, "Fill")
                                        .on_hover_text("As many as fit before the wall ends");
                                    ui.label(
                                        egui::RichText::new(
                                            path_name.as_deref().unwrap_or("Click a wall"),
                                        )
                                        .color(MUTED),
                                    );
                                }
                            }
                            ui.separator();
                            let text = if selected == 0 {
                                "Select objects first".to_owned()
                            } else {
                                format!(
                                    "Make {copies} {}",
                                    if copies == 1 { "copy" } else { "copies" }
                                )
                            };
                            if ui
                                .add_enabled(selected > 0 && copies > 0, egui::Button::new(text))
                                .on_hover_text("Make the copies as one step to undo  (Enter)")
                                .clicked()
                            {
                                apply = true;
                            }
                            if let Some(note) = &note {
                                ui.label(egui::RichText::new(note).color(ACCENT_BRIGHT));
                            }
                        });
                    });
        },
    );
    if s != before {
        edit.settings = s;
        edit.note = None;
    }
    if apply {
        edit.apply = true;
    }

    if let Some(text) = edit.readout.clone()
        && let Some(pointer) = ctx.input(|i| i.pointer.latest_pos())
        && !ctx.is_pointer_over_egui()
    {
        readout_pill(
            ctx,
            &mut glass,
            "array_readout",
            pointer + vec2(18.0, 14.0),
            &text,
        );
    }
    Ok(())
}
