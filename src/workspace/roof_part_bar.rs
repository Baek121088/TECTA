//! The Roof part tool's bar over the viewport: the kind and sizes of the
//! picked part (edited live) or of the next new one. The cursor's readout
//! follows it.

use bevy::prelude::*;
use bevy_egui::EguiContexts;
use bevy_egui::egui::{self, pos2, vec2};

use super::chrome::{ACCENT_BRIGHT, MUTED, readout_pill, show_glass_area};
use crate::camera::SafeViewport;
use crate::glass::{GlassKind, GlassSurfaces};
use crate::look::Capture;
use crate::surfaces::{PartEdit, PartKind, PartRequest, RoofPart};
use crate::walls::EditorTool;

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

pub(super) fn roof_part_bar(
    mut contexts: EguiContexts,
    tool: Res<EditorTool>,
    mut edit: ResMut<PartEdit>,
    safe: Res<SafeViewport>,
    mut glass: ResMut<GlassSurfaces>,
    capture: Res<Capture>,
) -> Result {
    if *tool != EditorTool::RoofPart || capture.hiding() {
        return Ok(());
    }
    let Some(viewport) = safe.0 else {
        return Ok(());
    };
    let ctx = contexts.ctx_mut()?;
    let picked = edit.picked.is_some();
    let note = edit.note.clone();
    let busy = edit.busy();
    let before = edit.template;
    let mut p: RoofPart = before;
    let mut commit = false;
    let mut requests = Vec::new();
    show_glass_area(
        ctx,
        &mut glass,
        "roof_part_bar",
        pos2(viewport.center().x, viewport.top()),
        egui::Align2::CENTER_TOP,
        egui::Margin::symmetric(10, 6),
        GlassKind::Capsule,
        |ui| {
            ui.set_max_width((viewport.width() - 24.0).max(220.0));
            ui.add_enabled_ui(!busy, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        egui::RichText::new(if picked { "Picked" } else { "New" }).color(MUTED),
                    );
                    for (i, kind) in PartKind::ALL.into_iter().enumerate() {
                        let r = ui
                            .selectable_label(p.kind == kind, kind.label())
                            .on_hover_text(format!("{}  ({})", kind.label(), i + 1));
                        if r.clicked() && p.kind != kind {
                            p = RoofPart {
                                at: p.at,
                                ..RoofPart::preset(kind)
                            };
                            commit = true;
                        }
                    }
                    ui.separator();
                    let mut field = |r: egui::Response| commit |= done(&r);
                    let r = ui
                        .add(metres(&mut p.width, 0.2..=20.0, "W "))
                        .on_hover_text("Width across the slope");
                    field(r);
                    match p.kind {
                        PartKind::Dormer => {
                            let r = ui
                                .add(metres(&mut p.height, 0.2..=5.0, "Wall "))
                                .on_hover_text("Height of the front wall");
                            field(r);
                        }
                        PartKind::Chimney => {
                            let r = ui
                                .add(metres(&mut p.depth, 0.2..=5.0, "D "))
                                .on_hover_text("Depth down the slope");
                            field(r);
                            let r = ui
                                .add(metres(&mut p.height, 0.05..=10.0, "Over "))
                                .on_hover_text(
                                    "How far it rises over the roof's highest point under it",
                                );
                            field(r);
                        }
                        PartKind::Skylight => {
                            let r = ui
                                .add(metres(&mut p.depth, 0.2..=10.0, "L "))
                                .on_hover_text("Length down the slope");
                            field(r);
                        }
                        PartKind::CrossGable => {}
                    }
                    if p.kind.gabled() {
                        let r = ui
                            .add(
                                egui::DragValue::new(&mut p.pitch)
                                    .range(5.0..=70.0)
                                    .speed(0.5)
                                    .max_decimals(1)
                                    .prefix("Pitch ")
                                    .suffix("°"),
                            )
                            .on_hover_text("Pitch of its own roof");
                        field(r);
                    }
                    if picked {
                        ui.separator();
                        if ui
                            .button("Delete")
                            .on_hover_text("Remove the picked part  (Delete)")
                            .clicked()
                        {
                            requests.push(PartRequest::Delete);
                        }
                    }
                    if let Some(note) = &note {
                        ui.label(egui::RichText::new(note).color(ACCENT_BRIGHT));
                    }
                });
            });
        },
    );
    if p != before {
        edit.requests.push(PartRequest::Set(p));
    }
    if commit {
        edit.requests.push(PartRequest::Commit);
    }
    edit.requests.extend(requests);

    if let Some(text) = edit.readout.clone()
        && let Some(pointer) = ctx.input(|i| i.pointer.latest_pos())
        && !ctx.is_pointer_over_egui()
    {
        readout_pill(
            ctx,
            &mut glass,
            "roof_part_readout",
            pointer + vec2(18.0, 14.0),
            &text,
        );
    }
    Ok(())
}
