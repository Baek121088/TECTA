//! The Mass tool's bar over the viewport: the shape and height of new
//! blocks, what dragging a face does, and a typed amount for the picked
//! face. The drag's measure follows the cursor.

use bevy::prelude::*;
use bevy_egui::EguiContexts;
use bevy_egui::egui::{self, pos2, vec2};

use super::chrome::{self, readout_pill, show_glass_area};
use super::icons::Icon;
use crate::camera::SafeViewport;
use crate::glass::{GlassKind, GlassSurfaces};
use crate::look::Capture;
use crate::mass::{MassDefaults, MassEdit, MassOp, MassShape};
use crate::walls::EditorTool;

pub(super) fn mass_bar(
    mut contexts: EguiContexts,
    tool: Res<EditorTool>,
    mut defaults: ResMut<MassDefaults>,
    mut edit: ResMut<MassEdit>,
    safe: Res<SafeViewport>,
    mut glass: ResMut<GlassSurfaces>,
    capture: Res<Capture>,
) -> Result {
    if *tool != EditorTool::Mass || capture.hiding() {
        return Ok(());
    }
    let Some(viewport) = safe.0 else {
        return Ok(());
    };
    let ctx = contexts.ctx_mut()?;
    let mut values = *defaults;

    let busy = edit.busy();
    let mut request = None;
    show_glass_area(
        ctx,
        &mut glass,
        "mass_bar",
        pos2(viewport.center().x, viewport.top()),
        egui::Align2::CENTER_TOP,
        egui::Margin::symmetric(10, 6),
        GlassKind::Capsule,
        |ui| {
            ui.add_enabled_ui(!busy, |ui| {
                ui.set_max_width((viewport.width() - 24.0).max(220.0));
                ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing.x = 4.0;
                            ui.toggle_value(&mut values.inspect,"Inspect").on_hover_text("Measure without editing (I)");
                            chrome::divider(ui);
                            for (shape, icon, name, hint) in [
                                (
                                    MassShape::Block,
                                    Icon::Object,
                                    "Block",
                                    "Drag corner to corner on the floor. Shift keeps it square",
                                ),
                                (
                                    MassShape::Prism,
                                    Icon::Prism,
                                    "Prism",
                                    "Drag from the centre: the first corner follows the cursor",
                                ),
                                (
                                    MassShape::Stair,
                                    Icon::Stair,
                                    "Stair",
                                    "Drag from the foot toward the top: the steps fit the storey and the drag sets the tread. Click for one facing +Z. Ctrl turns freely",
                                ),
                                (
                                    MassShape::Spiral,
                                    Icon::Spiral,
                                    "Spiral",
                                    "Drag from the centre to the outer edge: a spiral stair rising one storey, for towers",
                                ),
                                (
                                    MassShape::Ornament,
                                    Icon::Ornament,
                                    "Ornament",
                                    "Vaults, windows, buttresses, spires and more: choose one in the bar under the viewport, then drag on the floor",
                                ),
                            ] {
                                if chrome::icon_button(ui, icon, Some(name), !values.inspect && values.shape == shape)
                                    .on_hover_text(hint)
                                    .clicked()
                                {
                                    values.inspect=false;
                                    values.shape = shape;
                                }
                            }
                            if values.shape == MassShape::Prism {
                                ui.add(
                                    egui::DragValue::new(&mut values.sides)
                                        .range(3..=64)
                                        .speed(0.1)
                                        .suffix(" sides"),
                                )
                                .on_hover_text("Corners of a new prism; many make it round");
                            }
                            if matches!(values.shape, MassShape::Block | MassShape::Prism) {
                                ui.add(
                                    egui::DragValue::new(&mut values.height)
                                        .range(0.05..=500.0)
                                        .speed(0.05)
                                        .max_decimals(3)
                                        .prefix("H ")
                                        .suffix(" m"),
                                )
                                .on_hover_text("Height of new blocks");
                            }
                            chrome::divider(ui);
                            for (op, icon, hint) in [
                                (
                                    MassOp::PushPull,
                                    Icon::PushPull,
                                    "Drag a face along its normal. A free face moves; any other grows a new part, or a recess when pushed in  (1)",
                                ),
                                (
                                    MassOp::Extrude,
                                    Icon::Extrude,
                                    "Drag a face to grow a new part from it, joined by new sides: a tower stage, a buttress, a bay  (2)",
                                ),
                                (
                                    MassOp::Inset,
                                    Icon::Inset,
                                    "Drag a wall or mass face to inset, or click and enter a width. Ctrl bypasses snapping (3)",
                                ),
                                (
                                    MassOp::Taper,
                                    Icon::Taper,
                                    "Drag toward or away from the face centre to scale it: tapers, hips and spires  (4)",
                                ),
                                (
                                    MassOp::Bevel,
                                    Icon::Bevel,
                                    "Point near an edge and drag to chamfer it, or round it with more segments: four corners of a square tower make an octagon  (5)",
                                ),
                                (
                                    MassOp::LoopCut,
                                    Icon::LoopCut,
                                    "Hover near a wall or mass edge and click to cut. Set the count first for evenly spaced cuts (6 or Ctrl+R)",
                                ),
                            ] {
                                if chrome::icon_button(ui, icon, Some(op.label()), !values.inspect && values.op == op)
                                    .on_hover_text(hint)
                                    .clicked()
                                {
                                    values.inspect=false;
                                    values.op = op;
                                }
                            }
                            chrome::divider(ui);
                            let field = match values.op {
                                MassOp::PushPull | MassOp::Extrude => egui::DragValue::new(&mut values.distance)
                                    .range(-500.0..=500.0)
                                    .speed(0.02)
                                    .max_decimals(3)
                                    .suffix(" m"),
                                MassOp::Inset => egui::DragValue::new(&mut values.inset)
                                    .range(0.0..=100.0)
                                    .speed(0.01)
                                    .max_decimals(3)
                                    .suffix(" m"),
                                MassOp::Taper => egui::DragValue::new(&mut values.factor)
                                    .range(0.02..=10.0)
                                    .speed(0.01)
                                    .max_decimals(2)
                                    .suffix(" ×"),
                                MassOp::Bevel => egui::DragValue::new(&mut values.bevel)
                                    .range(0.01..=50.0)
                                    .speed(0.01)
                                    .max_decimals(3)
                                    .suffix(" m"),
                                MassOp::LoopCut => egui::DragValue::new(&mut values.cuts)
                                    .range(1..=32)
                                    .speed(0.05)
                                    .prefix("Cuts "),
                            };
                            let edges = values.op.on_edges();
                            ui.add(field).on_hover_text(match values.op {
                                MassOp::Bevel => "Bevel width, across each face from the edge",
                                MassOp::LoopCut => "Cuts at once: one follows the cursor, more share the edge evenly",
                                _ => "Amount to apply to the picked face",
                            });
                            if values.op == MassOp::Bevel {
                                ui.add(
                                    egui::DragValue::new(&mut values.segments)
                                        .range(1..=12)
                                        .speed(0.05)
                                        .suffix(" seg"),
                                )
                                .on_hover_text("Strips across the bevel: 1 is a flat chamfer, more round it");
                            }
                            let ready = match edit.picked {
                                Some(Target::Wall(face)) => match values.op {
                                    MassOp::Inset => face.panel.is_some(),
                                    MassOp::PushPull | MassOp::Extrude => true,
                                    _ => false,
                                },
                                Some(Target::Mass(f)) if edges => edit.picked_edge.as_ref().is_some_and(|e|e.face==f),
                                other => other.is_some(),
                            };
                            if ui
                                .add_enabled(ready && !values.inspect, egui::Button::new("Apply"))
                                .on_hover_text(if edges {
                                    "Apply to the edge last clicked"
                                } else {
                                    "Apply the amount to the picked face"
                                })
                                .on_disabled_hover_text(if values.op==MassOp::LoopCut {
                                    "Click the preview in the viewport to cut"
                                } else if edges {
                                    "Click an edge of a mass first"
                                } else {
                                    "Click a face first"
                                })
                                .clicked()
                            {
                                request = Some(values.op);
                            }
                        });
                    });
        },
    );
    defaults.set_if_neq(values);
    if request.is_some() {
        edit.request = request;
    }

    // The drag's measure, beside the cursor.
    if let Some(text) = edit.readout.clone()
        && let Some(pointer) = ctx.input(|i| i.pointer.latest_pos())
    {
        readout_pill(
            ctx,
            &mut glass,
            "mass_readout",
            pointer + vec2(18.0, 14.0),
            &text,
        );
    }
    Ok(())
}

use crate::mass::{
    Mass, Target,
    design::{Action, Desk},
};

fn measure(ui: &mut egui::Ui, label: &str, v: &mut f32, min: f32, max: f32) {
    ui.label(label);
    ui.add(
        egui::DragValue::new(v)
            .speed(0.02)
            .range(min..=max)
            .suffix(" m")
            .max_decimals(3),
    );
    ui.end_row();
}
fn count(ui: &mut egui::Ui, label: &str, v: &mut usize, min: usize, max: usize) {
    ui.label(label);
    ui.add(egui::DragValue::new(v).speed(0.1).range(min..=max));
    ui.end_row();
}
pub(super) fn inspector(
    ui: &mut egui::Ui,
    edit: &MassEdit,
    masses: &Query<(&Mass, &GlobalTransform)>,
    desk: &mut Desk,
    inspect: bool,
) {
    let picked = match edit.picked {
        Some(Target::Mass(f)) => masses
            .get(f.entity)
            .ok()
            .filter(|(m, _)| f.face < m.faces.len())
            .map(|(m, t)| (f, m, t)),
        _ => None,
    };
    let loaded = picked.and_then(|(f, m, _)| m.design.map(|h| (f.entity, h)));
    if loaded != desk.loaded {
        if let Some((_, h)) = loaded {
            desk.house = h;
        }
        desk.loaded = loaded;
    }
    if let Some((face, m, world)) = picked {
        let vertices: Vec<_> = m.faces[face.face]
            .iter()
            .map(|&i| world.transform_point(m.vertices[i as usize]))
            .collect();
        let a = vertices[0];
        let normal = vertices
            .windows(2)
            .map(|v| (v[0] - a).cross(v[1] - a))
            .sum::<Vec3>();
        let area = normal.length() * 0.5;
        let u = (vertices[1] - a).normalize_or_zero();
        let v = normal.normalize_or_zero().cross(u);
        let extent = |ax: Vec3| {
            let mut min = f32::INFINITY;
            let mut max = f32::NEG_INFINITY;
            for p in &vertices {
                min = min.min(p.dot(ax));
                max = max.max(p.dot(ax));
            }
            max - min
        };
        ui.horizontal(|ui| {
            ui.strong(format!("Face {}", face.face + 1));
            if ui.small_button("Frame mass").clicked() {
                desk.action = Some(Action::Frame);
            }
        });
        ui.monospace(format!(
            "{:.3} × {:.3} m     {:.3} m²",
            extent(u),
            extent(v),
            area
        ));
        ui.weak(format!(
            "{} edges    /    centre Y {:.3} m",
            vertices.len(),
            world.transform_point(m.centroid(face.face)).y
        ));
        if loaded.is_some() {
            ui.weak(
                "Direct face edits convert this design to a free mass. Undo restores the controls.",
            );
        }
        if m.ornament.is_some() {
            ui.weak(
                "An ornament: change it in the bar under the viewport. Direct face edits convert it to a free mass. Undo restores the controls.",
            );
        }
        if m.stair.is_some() {
            ui.weak(
                "A stair: change it in the bar under the viewport. Direct face edits convert this stair to a free mass. Undo restores the controls.",
            );
        }
    } else if matches!(edit.picked, Some(Target::Wall(_))) {
        ui.label("Wall face");
        if matches!(edit.picked, Some(Target::Wall(f)) if f.panel.is_some()) {
            ui.weak(
                "Inset (3) or Loop cut (Ctrl+R) to create panels. Push/Pull (1) edits a panel.",
            );
        } else {
            ui.weak("Inset and Loop cut need a straight wall without openings, bevels or partial joints.");
        }
    } else {
        ui.label("Drag on the floor to draw a block, prism, stair or ornament. Click a face to inspect it.");
    }
    if !desk.note.is_empty() {
        ui.strong(&desk.note);
    }
    if inspect {
        ui.weak("Inspection only. Press I to resume modelling.");
        return;
    }
    ui.add_enabled_ui(!edit.busy(), |ui| {
        if picked.is_some() {
            egui::CollapsingHeader::new("Face grid")
                .default_open(loaded.is_none())
                .show(ui, |ui| {
                    egui::Grid::new("face_grid").num_columns(2).show(ui, |ui| {
                        count(ui, "Columns", &mut desk.cols, 1, 16);
                        count(ui, "Rows", &mut desk.rows, 1, 16);
                        ui.label("Opening width");
                        ui.add(chrome::slider(
                            &mut desk.ratio,
                            0.2..=0.88,
                            chrome::Scale::Number,
                        ));
                        ui.end_row();
                        measure(ui, "Recess depth", &mut desk.depth, 0.01, 2.);
                    });
                    ui.horizontal_wrapped(|ui| {
                        if ui.button("Divide").clicked() {
                            desk.action = Some(Action::Divide);
                        }
                        if ui.button("Recess array").clicked() {
                            desk.action = Some(Action::Panels);
                        }
                    });
                });
        }
        ui.separator();
        ui.horizontal(|ui| {
            ui.strong("Townhouse");
            if ui.small_button("Reset").clicked() {
                desk.house = default();
            }
        });
        ui.horizontal(|ui| {
            if loaded.is_some() && ui.button("Update").clicked() {
                desk.action = Some(Action::Update);
            }
            if ui
                .button("Create + frame")
                .on_hover_text("Place a new mass at X, Z on the active level")
                .clicked()
            {
                desk.action = Some(Action::Create);
            }
        });
        let h = &mut desk.house;
        egui::Grid::new("townhouse")
            .num_columns(2)
            .min_col_width(108.)
            .show(ui, |ui| {
                measure(ui, "New origin X", &mut desk.origin.x, -1000., 1000.);
                measure(ui, "New origin Z", &mut desk.origin.y, -1000., 1000.);
                measure(ui, "Width", &mut h.width, 4.5, 40.);
                measure(ui, "Depth", &mut h.depth, 4., 30.);
                count(ui, "Storeys", &mut h.floors, 1, 8);
                measure(ui, "Floor height", &mut h.storey, 2.5, 5.);
                let max = (h.width / 1.6).floor() as usize;
                h.bays = h.bays.min(max);
                count(ui, "Window bays", &mut h.bays, 2, max.min(10));
                ui.label("Window ratio");
                ui.add(chrome::slider(
                    &mut h.glazing,
                    0.30..=0.70,
                    chrome::Scale::Number,
                ));
                ui.end_row();
                let mut bay = h.bay > 0.;
                if ui.checkbox(&mut bay, "Bay window").changed() {
                    h.bay = if bay { 0.86 } else { 0. };
                }
                if bay {
                    ui.add(
                        egui::DragValue::new(&mut h.bay)
                            .range(0.18..=1.6)
                            .speed(0.01)
                            .suffix(" m"),
                    );
                }
                ui.end_row();
                measure(ui, "Roof rise", &mut h.rise, 0., 4.);
                h.dormers = h.dormers.min(max);
                if h.rise >= 0.75 {
                    count(ui, "Dormers", &mut h.dormers, 0, max.min(5));
                }
                count(ui, "Steps", &mut h.steps, 0, 10);
            });
        ui.horizontal_wrapped(|ui| {
            ui.checkbox(&mut h.trim, "Cornice & trim");
            ui.checkbox(&mut h.rail, "Railings");
            ui.checkbox(&mut h.fence, "Front fence");
            ui.checkbox(&mut h.chimneys, "Chimneys");
            ui.checkbox(&mut h.mirror, "Mirror");
        });
    });
}
