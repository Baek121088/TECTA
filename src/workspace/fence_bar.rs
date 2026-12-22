//! Floating bar for the Fence & Railing Path tool (Phase 17) and inspector
//! panel for editing a selected [`FencePath`]'s style, modular spacing,
//! registered library piece assets, and control points with undo/redo.

use std::path::PathBuf;

use bevy::prelude::*;
use bevy_egui::EguiContexts;
use bevy_egui::egui::{self, pos2};

use super::chrome::{MUTED, glass_window_frame, show_glass_area};
use crate::camera::SafeViewport;
use crate::glass::{GlassKind, GlassSurfaces};
use crate::history::{Change, History, Transaction};
use crate::library::Library;
use crate::look::Capture;
use crate::paths::{FenceDefaults, FenceDraw, FencePath, MAX_SPACING, MIN_SPACING, PathLayout};
use crate::scene::ObjectId;
use crate::selection::Selected;
use crate::walls::EditorTool;
use crate::walls::railing::RailStyle;

#[derive(Default)]
pub(super) struct OpenFenceEdit {
    active: Option<(ObjectId, FencePath)>,
}

fn asset_picker(
    ui: &mut egui::Ui,
    id: &str,
    label: &str,
    slot: &mut Option<PathBuf>,
    catalog: &[(PathBuf, String, bool)],
) -> bool {
    let mut changed = false;
    let current = match slot {
        None => "Procedural".to_owned(),
        Some(path) => catalog
            .iter()
            .find(|(p, _, _)| p == path)
            .map(|(_, name, ready)| {
                if *ready {
                    name.clone()
                } else {
                    format!("{name} (loading)")
                }
            })
            .unwrap_or_else(|| {
                path.file_stem()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned()
            }),
    };
    ui.horizontal(|ui| {
        ui.label(label);
        egui::ComboBox::from_id_salt(id)
            .selected_text(current)
            .width(150.0)
            .show_ui(ui, |ui| {
                if ui.selectable_label(slot.is_none(), "Procedural").clicked() && slot.is_some() {
                    *slot = None;
                    changed = true;
                }
                for (path, name, ready) in catalog {
                    let text = if *ready {
                        name.clone()
                    } else {
                        format!("{name} (loading)")
                    };
                    let selected = slot.as_ref() == Some(path);
                    if ui.selectable_label(selected, text).clicked() && !selected {
                        *slot = Some(path.clone());
                        changed = true;
                    }
                }
            });
    });
    changed
}

#[allow(clippy::too_many_arguments)]
pub(super) fn fence_bar(
    mut contexts: EguiContexts,
    tool: Res<EditorTool>,
    mut defaults: ResMut<FenceDefaults>,
    mut draw: ResMut<FenceDraw>,
    mut library: ResMut<Library>,
    mut history: ResMut<History>,
    safe: Res<SafeViewport>,
    mut glass: ResMut<GlassSurfaces>,
    capture: Res<Capture>,
    mut open_edit: Local<OpenFenceEdit>,
    mut fences: Query<(&ObjectId, &mut FencePath, Option<&Selected>)>,
) -> Result {
    if capture.hiding() {
        return Ok(());
    }
    let Some(viewport) = safe.0 else {
        return Ok(());
    };
    let ctx = contexts.ctx_mut()?;
    let catalog = library.catalog_entries();

    // 1. Top capsule bar when the Fence/Railing Path tool is active.
    if *tool == EditorTool::Fence {
        show_glass_area(
            ctx,
            &mut glass,
            "fence_bar",
            pos2(viewport.center().x, viewport.top()),
            egui::Align2::CENTER_TOP,
            egui::Margin::symmetric(10, 6),
            GlassKind::Capsule,
            |ui| {
                ui.set_max_width((viewport.width() - 24.0).max(240.0));
                ui.horizontal_wrapped(|ui| {
                    for style in RailStyle::ALL {
                        let label = if style == RailStyle::None {
                            "Posts only"
                        } else {
                            style.label()
                        };
                        if ui
                            .selectable_label(defaults.style == style, label)
                            .clicked()
                        {
                            defaults.style = style;
                        }
                    }
                    ui.separator();
                    ui.add(
                        egui::DragValue::new(&mut defaults.height)
                            .range(0.2..=6.0)
                            .speed(0.01)
                            .max_decimals(2)
                            .prefix("H ")
                            .suffix(" m"),
                    )
                    .on_hover_text("Fence / railing height");
                    ui.add(
                        egui::DragValue::new(&mut defaults.spacing)
                            .range(MIN_SPACING..=MAX_SPACING)
                            .speed(0.02)
                            .max_decimals(2)
                            .prefix("Spacing ")
                            .suffix(" m"),
                    )
                    .on_hover_text("Target modular post / panel spacing");
                    ui.checkbox(&mut defaults.closed, "Closed")
                        .on_hover_text("Close the loop when finishing with 3+ points");
                    ui.separator();
                    ui.menu_button("Pieces", |ui| {
                        ui.label("Library assets (leave Procedural for built-in railing)");
                        if asset_picker(ui, "def_post", "Post", &mut defaults.assets.post, &catalog)
                            && let Some(p) = &defaults.assets.post
                        {
                            library.request_load(p);
                        }
                        if asset_picker(
                            ui,
                            "def_panel",
                            "Panel",
                            &mut defaults.assets.panel,
                            &catalog,
                        ) && let Some(p) = &defaults.assets.panel
                        {
                            library.request_load(p);
                        }
                        if asset_picker(
                            ui,
                            "def_corner",
                            "Corner",
                            &mut defaults.assets.corner,
                            &catalog,
                        ) && let Some(p) = &defaults.assets.corner
                        {
                            library.request_load(p);
                        }
                        if asset_picker(ui, "def_end", "End", &mut defaults.assets.end, &catalog)
                            && let Some(p) = &defaults.assets.end
                        {
                            library.request_load(p);
                        }
                    });
                    if draw.drawing() {
                        ui.separator();
                        ui.label(
                            egui::RichText::new(format!("{} pts", draw.points.len())).color(MUTED),
                        );
                        if ui
                            .add_enabled(draw.points.len() >= 2, egui::Button::new("Finish"))
                            .on_hover_text("Commit path (Enter or Right-click)")
                            .clicked()
                        {
                            draw.commit_requested = true;
                        }
                        if ui
                            .button("Cancel")
                            .on_hover_text("Discard draft (Esc)")
                            .clicked()
                        {
                            draw.cancel_requested = true;
                        }
                    }
                });
            },
        );
    }

    // 2. Selected FencePath inspector (parameters, library assets, control points).
    let selected_id = fences
        .iter()
        .filter_map(|(id, _, sel)| sel.map(|s| (s.0, *id)))
        .max_by_key(|(order, _)| *order)
        .map(|(_, id)| id);

    // Commit any open drag edit if selection changed.
    if let Some((active_id, before)) = &open_edit.active
        && selected_id != Some(*active_id)
    {
        let before = before.clone();
        let active_id = *active_id;
        open_edit.active = None;
        if let Some((_, fence, _)) = fences.iter().find(|(id, _, _)| **id == active_id)
            && *fence != before
        {
            history.record(Transaction::new(
                "Edit fence path",
                vec![Change::FencePath {
                    id: active_id,
                    before,
                    after: fence.clone(),
                }],
            ));
        }
    }

    let Some(target_id) = selected_id else {
        return Ok(());
    };
    let Some((_, mut fence, _)) = fences.iter_mut().find(|(id, _, _)| **id == target_id) else {
        return Ok(());
    };

    let before_frame = fence.clone();
    let mut continuous_active = false;
    let mut discrete_edit: Option<(&'static str, FencePath)> = None;

    let frame = crate::workspace::chrome::safe_window(ctx, "Fence & railing", 306.0, false)
        .frame(glass_window_frame())
        .default_width(276.0)
        .resizable(false)
        .show(ctx, |ui| {
            let layout = PathLayout::compute(&fence);
            let mode = if layout.closed { "closed" } else { "open" };
            ui.label(
                egui::RichText::new(format!(
                    "{} pts ({mode}) · {:.2} m · {} pieces",
                    fence.points.len(),
                    layout.total_length,
                    layout.placements.len()
                ))
                .color(MUTED),
            );
            ui.separator();

            // Style
            ui.horizontal_wrapped(|ui| {
                for style in RailStyle::ALL {
                    let label = if style == RailStyle::None {
                        "Posts only"
                    } else {
                        style.label()
                    };
                    if ui.selectable_label(fence.style == style, label).clicked()
                        && fence.style != style
                    {
                        let mut next = fence.clone();
                        next.style = style;
                        discrete_edit = Some(("Change fence style", next));
                    }
                }
            });

            // Dimensions (continuous drag)
            egui::Grid::new("fence_dims")
                .num_columns(2)
                .spacing([8.0, 4.0])
                .show(ui, |ui| {
                    ui.label("Height");
                    let r = ui.add(
                        egui::DragValue::new(&mut fence.height)
                            .range(0.2..=6.0)
                            .speed(0.01)
                            .max_decimals(2)
                            .suffix(" m"),
                    );
                    continuous_active |= r.dragged() || r.has_focus();
                    ui.end_row();

                    ui.label("Spacing");
                    let r = ui.add(
                        egui::DragValue::new(&mut fence.spacing)
                            .range(MIN_SPACING..=MAX_SPACING)
                            .speed(0.02)
                            .max_decimals(2)
                            .suffix(" m"),
                    );
                    continuous_active |= r.dragged() || r.has_focus();
                    ui.end_row();

                    ui.label("Elevation");
                    let r = ui.add(
                        egui::DragValue::new(&mut fence.elevation)
                            .range(-100.0..=200.0)
                            .speed(0.02)
                            .max_decimals(2)
                            .suffix(" m"),
                    );
                    continuous_active |= r.dragged() || r.has_focus();
                    ui.end_row();
                });

            let mut closed = fence.closed;
            if ui
                .add_enabled(
                    fence.points.len() >= 3,
                    egui::Checkbox::new(&mut closed, "Closed loop"),
                )
                .changed()
            {
                let mut next = fence.clone();
                next.closed = closed;
                discrete_edit = Some(("Toggle fence loop", next));
            }

            ui.separator();
            ui.strong("Modular pieces");
            let mut next_assets = fence.assets.clone();
            let mut assets_changed = false;
            assets_changed |= asset_picker(ui, "sel_post", "Post", &mut next_assets.post, &catalog);
            assets_changed |=
                asset_picker(ui, "sel_panel", "Panel", &mut next_assets.panel, &catalog);
            assets_changed |= asset_picker(
                ui,
                "sel_corner",
                "Corner",
                &mut next_assets.corner,
                &catalog,
            );
            assets_changed |= asset_picker(ui, "sel_end", "End", &mut next_assets.end, &catalog);
            if assets_changed {
                for p in next_assets.iter() {
                    library.request_load(p);
                }
                let mut next = fence.clone();
                next.assets = next_assets;
                discrete_edit = Some(("Assign fence asset", next));
            }

            ui.separator();
            ui.strong("Control points");
            ui.weak("Drag points in viewport, click midpoints to insert, right-click to delete.");
            let seg_count = fence.raw_segment_count();
            let can_delete = fence.points.len() > 2;
            egui::ScrollArea::vertical()
                .id_salt("fence_points_scroll")
                .max_height(150.0)
                .show(ui, |ui| {
                    for i in 0..fence.points.len() {
                        ui.horizontal(|ui| {
                            ui.label(format!("{i}"));
                            let rx = ui.add(
                                egui::DragValue::new(&mut fence.points[i].x)
                                    .speed(0.02)
                                    .max_decimals(2)
                                    .prefix("X "),
                            );
                            let rz = ui.add(
                                egui::DragValue::new(&mut fence.points[i].y)
                                    .speed(0.02)
                                    .max_decimals(2)
                                    .prefix("Z "),
                            );
                            continuous_active |=
                                rx.dragged() || rx.has_focus() || rz.dragged() || rz.has_focus();
                            if i < seg_count
                                && ui
                                    .small_button("+")
                                    .on_hover_text("Insert point on next segment")
                                    .clicked()
                            {
                                let mut next = fence.clone();
                                if next.insert_on_segment(i, 0.5).is_some() {
                                    discrete_edit = Some(("Insert fence point", next));
                                }
                            }
                            if ui
                                .add_enabled(can_delete, egui::Button::new("×").small())
                                .on_hover_text("Remove point")
                                .clicked()
                            {
                                let mut next = fence.clone();
                                if next.remove_point(i).is_some() {
                                    discrete_edit = Some(("Delete fence point", next));
                                }
                            }
                        });
                    }
                });
        });

    if let Some(frame) = frame {
        glass.push_logical(
            frame.response.rect,
            f32::from(super::chrome::PANEL_RADIUS),
            GlassKind::Sheet,
            ctx.pixels_per_point(),
        );
    }

    // Apply discrete edit immediately with its own undo step.
    if let Some((label, next)) = discrete_edit {
        let before = open_edit.active.take().map_or(before_frame, |(_, b)| b);
        *fence = next.clone();
        if before != next {
            history.record(Transaction::new(
                label,
                vec![Change::FencePath {
                    id: target_id,
                    before,
                    after: next,
                }],
            ));
        }
        return Ok(());
    }

    // Coalesce continuous numeric drags into one undo step when released.
    if continuous_active {
        if open_edit.active.is_none() {
            open_edit.active = Some((target_id, before_frame));
        }
    } else if let Some((active_id, before)) = open_edit.active.take() {
        if active_id == target_id && *fence != before {
            history.record(Transaction::new(
                "Edit fence path",
                vec![Change::FencePath {
                    id: target_id,
                    before,
                    after: fence.clone(),
                }],
            ));
        }
    } else if *fence != before_frame {
        history.record(Transaction::new(
            "Edit fence path",
            vec![Change::FencePath {
                id: target_id,
                before: before_frame,
                after: fence.clone(),
            }],
        ));
    }

    Ok(())
}
