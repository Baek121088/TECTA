//! The Opening tool's bar over the viewport: the head, sizes, the row,
//! orders, ring, ledge, louvres and niche of the picked opening (edited
//! live) or of the next new one. The cursor's readout follows it.

use bevy::prelude::*;
use bevy_egui::EguiContexts;
use bevy_egui::egui::{self, pos2, vec2};

use super::chrome::{self, ACCENT_BRIGHT, MUTED, readout_pill, show_glass_area};
use super::icons::Icon;
use crate::camera::SafeViewport;
use crate::glass::{GlassKind, GlassSurfaces};
use crate::look::Capture;
use crate::walls::openings::{Head, Opening};
use crate::walls::{EditorTool, OpeningEdit, OpeningRequest};

/// Whether a field's edit is finished: a drag let go, typing left, or a
/// one-step change such as a click.
fn done(r: &egui::Response) -> bool {
    r.drag_stopped() || r.lost_focus() || (r.changed() && !r.dragged() && !r.has_focus())
}

fn head_icon(head: Head) -> Icon {
    match head {
        Head::Flat => Icon::HeadFlat,
        Head::Round => Icon::HeadRound,
        Head::Segmental => Icon::HeadSegmental,
        Head::Pointed => Icon::HeadPointed,
        Head::Circle => Icon::HeadCircle,
    }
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

pub(super) fn opening_bar(
    mut contexts: EguiContexts,
    tool: Res<EditorTool>,
    mut edit: ResMut<OpeningEdit>,
    safe: Res<SafeViewport>,
    mut glass: ResMut<GlassSurfaces>,
    capture: Res<Capture>,
) -> Result {
    if *tool != EditorTool::Opening || capture.hiding() {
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
    let mut o: Opening = before;
    let mut commit = false;
    let mut requests = Vec::new();
    show_glass_area(
        ctx,
        &mut glass,
        "opening_bar",
        pos2(viewport.center().x, viewport.top()),
        egui::Align2::CENTER_TOP,
        egui::Margin::symmetric(10, 6),
        GlassKind::Capsule,
        |ui| {
            ui.set_max_width((viewport.width() - 24.0).max(240.0));
            ui.add_enabled_ui(!busy, |ui| {
                ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing.x = 4.0;
                            ui.label(
                                egui::RichText::new(if picked { "Picked" } else { "New" })
                                    .color(MUTED),
                            );
                            for (key, head) in Head::ALL.into_iter().enumerate() {
                                let hint = match head {
                                    Head::Flat => "Flat head: doors, square windows",
                                    Head::Round => "Round arch: a semicircle",
                                    Head::Segmental => "Segmental arch: flatter than a semicircle",
                                    Head::Pointed => "Pointed (Gothic) arch",
                                    Head::Circle => "Oculus: a round window; the width is its diameter",
                                };
                                if chrome::icon_button(ui, head_icon(head), None, o.head == head)
                                    .on_hover_text(format!("{hint}  ({})", key + 1))
                                    .clicked()
                                    && o.head != head
                                {
                                    o.head = head;
                                    if head.has_rise() {
                                        o.rise = head.default_rise();
                                    }
                                    commit = true;
                                }
                            }
                            chrome::divider(ui);
                            let r = ui
                                .add(metres(&mut o.width, 0.1..=30.0, "W "))
                                .on_hover_text("Width (an oculus: its diameter)");
                            commit |= done(&r);
                            if o.head != Head::Circle {
                                let r = ui
                                    .add(metres(&mut o.height, 0.2..=60.0, "H "))
                                    .on_hover_text("Height from the bottom to the top of the head");
                                commit |= done(&r);
                            }
                            let r = ui
                                .add(metres(&mut o.sill, 0.0..=60.0, "Sill "))
                                .on_hover_text("Bottom above the wall's base; 0 makes a door");
                            commit |= done(&r);
                            if o.head.has_rise() {
                                let (lo, hi) = o.head.rise_range();
                                let mut percent = o.rise * 100.0;
                                let r = ui
                                    .add(
                                        egui::DragValue::new(&mut percent)
                                            .range(lo * 100.0..=hi * 100.0)
                                            .speed(0.5)
                                            .max_decimals(0)
                                            .prefix("Rise ")
                                            .suffix(" %"),
                                    )
                                    .on_hover_text("Height of the arch above its springing, as a share of the width");
                                o.rise = percent / 100.0;
                                commit |= done(&r);
                            }
                            chrome::divider(ui);
                            let r = ui
                                .add(
                                    egui::DragValue::new(&mut o.count)
                                        .range(1..=64)
                                        .speed(0.05)
                                        .prefix("× "),
                                )
                                .on_hover_text("Openings in the row");
                            commit |= done(&r);
                            if o.count > 1 {
                                let r = ui
                                    .add(metres(&mut o.spacing, 0.1..=60.0, "Every "))
                                    .on_hover_text("Centre to centre");
                                commit |= done(&r);
                                if ui
                                    .add_enabled(picked, egui::Button::new("Even"))
                                    .on_hover_text("Spread the row along the wall with equal piers")
                                    .clicked()
                                {
                                    requests.push(OpeningRequest::Even);
                                }
                            }
                            chrome::divider(ui);
                            let r = ui
                                .add(
                                    egui::DragValue::new(&mut o.orders)
                                        .range(0..=8)
                                        .speed(0.05)
                                        .prefix("Orders "),
                                )
                                .on_hover_text(
                                    "Stepped reveals on the front, as in a Romanesque portal: each one wider, higher and deeper",
                                );
                            commit |= done(&r);
                            if o.orders > 0 {
                                let r = ui
                                    .add(metres(&mut o.step, 0.02..=1.0, "Step "))
                                    .on_hover_text("How far each order steps out and in (a brick is about 0.11 m)");
                                commit |= done(&r);
                            }
                            let r = ui
                                .add(metres(&mut o.ring, 0.0..=2.0, "Ring "))
                                .on_hover_text("Width of a brick arch ring around the head, standing proud of the face; 0 for none");
                            commit |= done(&r);
                            if o.head != Head::Circle {
                                commit |= done(
                                    &ui.toggle_value(&mut o.ledge, "Sill ledge")
                                        .on_hover_text("A stone ledge projecting under the opening"),
                                );
                                commit |= done(
                                    &ui.toggle_value(&mut o.louvres, "Louvres")
                                        .on_hover_text("Slanted slats across the opening, as in a belfry"),
                                );
                                commit |= done(
                                    &ui.toggle_value(&mut o.balcony, "Balcony")
                                        .on_hover_text("A platform on corbels at the sill, on the dressed face, railed on its open sides. It replaces the sill ledge; set the sill to the floor inside. It needs about 0.3 m of clear wall on each side of the opening; one that no longer fits is hidden until there is room"),
                                );
                                if o.balcony {
                                    let r = ui
                                        .add(metres(&mut o.balcony_depth, 0.2..=5.0, "Out "))
                                        .on_hover_text("How far the balcony stands out from the wall");
                                    commit |= done(&r);
                                    egui::ComboBox::from_id_salt("balcony_rail")
                                        .selected_text(o.balcony_rail.label())
                                        .width(96.0)
                                        .show_ui(ui, |ui| {
                                            for style in crate::walls::railing::RailStyle::ALL {
                                                if ui
                                                    .selectable_label(o.balcony_rail == style, style.label())
                                                    .clicked()
                                                    && o.balcony_rail != style
                                                {
                                                    o.balcony_rail = style;
                                                    commit = true;
                                                }
                                            }
                                        });
                                }
                            }
                            commit |= done(
                                &ui.toggle_value(&mut o.blind, "Niche")
                                    .on_hover_text("A recess instead of a hole through the wall: blind arcades, statue niches"),
                            );
                            if o.blind {
                                let r = ui
                                    .add(metres(&mut o.depth, 0.01..=5.0, "Depth "))
                                    .on_hover_text("How deep the niche goes (a skin of wall stays behind)");
                                commit |= done(&r);
                            }
                            if picked {
                                chrome::divider(ui);
                                if ui
                                    .button("Flip")
                                    .on_hover_text("Dress the other face: orders, ring and ledge")
                                    .clicked()
                                {
                                    requests.push(OpeningRequest::Flip);
                                }
                                if ui
                                    .button("Delete")
                                    .on_hover_text("Remove the picked opening row  (Delete)")
                                    .clicked()
                                {
                                    requests.push(OpeningRequest::Delete);
                                }
                            }
                            if let Some(note) = &note {
                                ui.label(egui::RichText::new(note).color(ACCENT_BRIGHT));
                            }
                        });
                    });
        },
    );
    if o != before {
        edit.requests.push(OpeningRequest::Set(o));
    }
    if commit {
        edit.requests.push(OpeningRequest::Commit);
    }
    edit.requests.extend(requests);

    if let Some(text) = edit.readout.clone()
        && let Some(pointer) = ctx.input(|i| i.pointer.latest_pos())
        && !ctx.is_pointer_over_egui()
    {
        readout_pill(
            ctx,
            &mut glass,
            "opening_readout",
            pointer + vec2(18.0, 14.0),
            &text,
        );
    }
    Ok(())
}
