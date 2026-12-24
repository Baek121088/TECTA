//! Inspector, Look-tab, and top-bar switcher UI for placeable cinematic cameras.

use bevy::ecs::system::SystemParam;
use bevy::prelude::*;
use bevy_egui::egui::{self, Color32, RichText, Stroke, vec2};

use super::guides::CompositionGuides;
use super::{
    AlignCameraToViewRequest, CameraAspect, CameraPreview, EditorGuides, PreviewMode, SceneCamera,
    SensorPreset, SpawnCameraRequest, SwitchCameraRequest, validate_clip_planes,
};
use crate::history::{Change, History, Transaction};
use crate::look::Capture;
use crate::scene::ObjectId;
use crate::selection::Selected;
use crate::workspace::chrome::{ACCENT_FILL, ACCENT_RIM, MUTED, ON_ACCENT, TEXT, card, section};

type CameraRow = (
    Entity,
    &'static ObjectId,
    Option<&'static Name>,
    &'static mut SceneCamera,
    Option<&'static Selected>,
);

/// Bundled system parameters for workspace camera UI, keeping
/// `workspace::draw_workspace` cleanly within Bevy's parameter tuple limit.
#[derive(SystemParam)]
pub(crate) struct CameraUiParams<'w, 's> {
    pub preview: ResMut<'w, CameraPreview>,
    pub editor_guides: ResMut<'w, EditorGuides>,
    pub spawn_requests: MessageWriter<'w, SpawnCameraRequest>,
    pub switch_requests: MessageWriter<'w, SwitchCameraRequest>,
    pub align_requests: MessageWriter<'w, AlignCameraToViewRequest>,
    pub cameras: Query<'w, 's, CameraRow>,
    pub open_edit: Local<'s, Option<OpenCameraEdit>>,
}

/// Snapshot of selected camera parameters before a continuous drag/typing edit.
pub(crate) struct OpenCameraEdit {
    before: Vec<(ObjectId, SceneCamera)>,
}

fn pill_button(ui: &mut egui::Ui, label: &str, selected: bool, width: f32) -> egui::Response {
    let mut btn =
        egui::Button::new(RichText::new(label).color(if selected { ON_ACCENT } else { TEXT }))
            .selected(selected)
            .min_size(vec2(width, 25.0));
    if selected {
        btn = btn.fill(ACCENT_FILL).stroke(Stroke::new(1.0, ACCENT_RIM));
    }
    ui.add(btn)
}

/// Compact `+ Cam` button for the Outliner header.
pub(crate) fn add_camera_button(
    ui: &mut egui::Ui,
    spawn_requests: &mut MessageWriter<SpawnCameraRequest>,
) -> bool {
    if ui
        .button(RichText::new("+ Cam").size(13.0).color(TEXT))
        .on_hover_text("Add a camera where you are looking from")
        .clicked()
    {
        spawn_requests.write(SpawnCameraRequest);
        true
    } else {
        false
    }
}

/// Compact camera preview switcher shown in the top-center capsule when placed
/// cameras exist or a preview is active.
pub(crate) fn top_bar_switcher(
    ui: &mut egui::Ui,
    preview: &mut CameraPreview,
    switch_requests: &mut MessageWriter<SwitchCameraRequest>,
    cameras: &[(ObjectId, String)],
) {
    if cameras.is_empty() && preview.active.is_none() {
        return;
    }

    let current_label = preview
        .active
        .and_then(|id| cameras.iter().find(|(cid, _)| *cid == id))
        .map_or_else(|| "Editor".to_owned(), |(_, name)| name.clone());

    ui.menu_button(RichText::new(current_label).color(TEXT), |ui| {
        if ui
            .selectable_label(preview.active.is_none(), "Editor camera")
            .clicked()
        {
            switch_requests.write(SwitchCameraRequest(None));
            ui.close();
        }
        if !cameras.is_empty() {
            ui.separator();
            for (id, name) in cameras {
                let selected = preview.active == Some(*id);
                if ui.selectable_label(selected, name).clicked() {
                    switch_requests.write(SwitchCameraRequest(Some(*id)));
                    ui.close();
                }
            }
        }
        if preview.active.is_some() {
            ui.separator();
            for (mode, label) in [
                (PreviewMode::Viewport, "Full-size preview"),
                (PreviewMode::PictureInPicture, "Small picture"),
            ] {
                if ui.selectable_label(preview.mode == mode, label).clicked() {
                    preview.mode = mode;
                    ui.close();
                }
            }
        }
    })
    .response
    .on_hover_text("Switch between the placed cameras and your own view");

    if preview.active.is_some() {
        let pip = preview.mode == PreviewMode::PictureInPicture;
        if ui
            .add(
                egui::Button::new(RichText::new("PiP").size(13.0).color(if pip {
                    ON_ACCENT
                } else {
                    TEXT
                }))
                .selected(pip)
                .fill(if pip {
                    ACCENT_FILL
                } else {
                    Color32::from_white_alpha(18)
                }),
            )
            .on_hover_text("Show the camera in a small picture or in the whole view")
            .clicked()
        {
            preview.mode = if pip {
                PreviewMode::Viewport
            } else {
                PreviewMode::PictureInPicture
            };
        }
    }
}

/// Cameras management + extra editor composition guides shown in the Look tab.
pub(crate) fn look_cameras_section(ui: &mut egui::Ui, params: &mut CameraUiParams) -> bool {
    let mut spawned = false;

    section(ui, "Composition guides");
    card(ui, |ui| {
        crate::workspace::chrome::checkbox(
            ui,
            &mut params.editor_guides.golden_ratio,
            "Golden ratio",
        );
        crate::workspace::chrome::checkbox(
            ui,
            &mut params.editor_guides.center,
            "Center crosshair",
        );
        crate::workspace::chrome::checkbox(
            ui,
            &mut params.editor_guides.safe_areas,
            "Safe areas (90% / 80%)",
        );
    });

    section(ui, "Cinematic cameras");
    card(ui, |ui| {
        let avail = ui.available_width();
        ui.horizontal(|ui| {
            if pill_button(ui, "+ Add camera", false, (avail * 0.55).max(100.0))
                .on_hover_text("Place a camera where you are looking from")
                .clicked()
            {
                params.spawn_requests.write(SpawnCameraRequest);
                spawned = true;
            }
            if params.preview.active.is_some()
                && pill_button(ui, "Editor view", false, (avail * 0.40).max(80.0))
                    .on_hover_text("Back to your own view")
                    .clicked()
            {
                params.switch_requests.write(SwitchCameraRequest(None));
            }
        });

        let mut list: Vec<(ObjectId, String)> = params
            .cameras
            .iter()
            .map(|(_, id, name, _, _)| {
                let label = name.map_or_else(|| format!("Camera {}", id.0), |n| n.to_string());
                (*id, label)
            })
            .collect();
        list.sort_by_key(|(id, _)| *id);

        if list.is_empty() {
            ui.add_space(4.0);
            ui.label(
                RichText::new("No placed cameras yet. Placed cameras export as glTF cameras.")
                    .size(12.5)
                    .color(MUTED),
            );
        } else {
            ui.add_space(5.0);
            if params.preview.active.is_some() {
                ui.horizontal(|ui| {
                    let half =
                        ((ui.available_width() - ui.spacing().item_spacing.x) * 0.5).max(70.0);
                    if pill_button(
                        ui,
                        "View",
                        params.preview.mode == PreviewMode::Viewport,
                        half,
                    )
                    .clicked()
                    {
                        params.preview.mode = PreviewMode::Viewport;
                    }
                    if pill_button(
                        ui,
                        "Small picture",
                        params.preview.mode == PreviewMode::PictureInPicture,
                        half,
                    )
                    .clicked()
                    {
                        params.preview.mode = PreviewMode::PictureInPicture;
                    }
                });
                ui.add_space(4.0);
            }
            for (id, label) in list {
                let is_active = params.preview.active == Some(id);
                ui.horizontal(|ui| {
                    let btn = pill_button(ui, &label, is_active, 118.0);
                    if btn.clicked() {
                        if is_active {
                            params.switch_requests.write(SwitchCameraRequest(None));
                        } else {
                            params.switch_requests.write(SwitchCameraRequest(Some(id)));
                        }
                    }
                    if ui
                        .small_button("Align")
                        .on_hover_text("Put this camera where you are looking from (can be undone)")
                        .clicked()
                    {
                        params.align_requests.write(AlignCameraToViewRequest(id));
                    }
                });
            }
        }
    });

    spawned
}

/// Camera property inspector shown in the Details tab when 1+ placed cameras are selected.
/// Returns whether a numeric field is actively being dragged or typed into.
pub(crate) fn camera_details_panel(
    ui: &mut egui::Ui,
    params: &mut CameraUiParams,
    capture: &mut Capture,
) -> bool {
    let selected_count = params
        .cameras
        .iter()
        .filter(|(_, _, _, _, s)| s.is_some())
        .count();
    let Some((primary_id, before_primary)) = params
        .cameras
        .iter()
        .filter_map(|(_, id, _, cam, sel)| Some((*id, *cam, sel?.0)))
        .max_by_key(|(_, _, order)| *order)
        .map(|(id, cam, _)| (id, cam))
    else {
        return false;
    };

    let mut edited = before_primary;
    let mut active = false;
    let mut changed = false;

    section(ui, "Camera");
    if selected_count > 1 {
        ui.label(
            RichText::new(format!("Editing {selected_count} cameras"))
                .size(12.5)
                .color(MUTED),
        );
    }

    card(ui, |ui| {
        // Preview & Align quick actions
        let is_previewed = params.preview.active == Some(primary_id);
        let spacing = ui.spacing().item_spacing.x;
        let half = ((ui.available_width() - spacing) * 0.5).max(76.0);
        ui.horizontal(|ui| {
            let look_label = if is_previewed {
                "Exit preview"
            } else {
                "Look through"
            };
            if pill_button(ui, look_label, is_previewed, half)
                .on_hover_text("Look through this camera without moving your own view")
                .clicked()
            {
                if is_previewed {
                    params.switch_requests.write(SwitchCameraRequest(None));
                } else {
                    params
                        .switch_requests
                        .write(SwitchCameraRequest(Some(primary_id)));
                }
            }
            if pill_button(ui, "Align to view", false, half)
                .on_hover_text("Put this camera where you are looking from (can be undone)")
                .clicked()
            {
                params
                    .align_requests
                    .write(AlignCameraToViewRequest(primary_id));
            }
        });
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            let pip_on = is_previewed && params.preview.mode == PreviewMode::PictureInPicture;
            if pill_button(ui, "Small preview", pip_on, half)
                .on_hover_text("Show this camera in a small picture while you move around")
                .clicked()
            {
                if pip_on {
                    params.switch_requests.write(SwitchCameraRequest(None));
                } else {
                    params.preview.mode = PreviewMode::PictureInPicture;
                    params
                        .switch_requests
                        .write(SwitchCameraRequest(Some(primary_id)));
                }
            }
            if ui
                .add_enabled(
                    !capture.hiding(),
                    egui::Button::new(RichText::new("Capture").color(TEXT))
                        .min_size(vec2(half, 25.0)),
                )
                .on_hover_text("Save a clean picture through this camera")
                .clicked()
            {
                if !is_previewed || params.preview.mode != PreviewMode::Viewport {
                    params.preview.mode = PreviewMode::Viewport;
                    params
                        .switch_requests
                        .write(SwitchCameraRequest(Some(primary_id)));
                }
                capture.requested = true;
            }
        });

        ui.add_space(7.0);
        egui::Grid::new("camera_lens_props")
            .num_columns(2)
            .spacing([8.0, 6.0])
            .min_col_width(96.0)
            .show(ui, |ui| {
                // Sensor preset
                ui.label(RichText::new("Sensor").color(MUTED));
                egui::ComboBox::from_id_salt("cam_sensor_preset")
                    .selected_text(edited.sensor_preset.label())
                    .show_ui(ui, |ui| {
                        for preset in SensorPreset::ALL {
                            if ui
                                .selectable_label(edited.sensor_preset == preset, preset.label())
                                .clicked()
                                && edited.sensor_preset != preset
                            {
                                edited.apply_sensor_preset(preset);
                                changed = true;
                            }
                        }
                    });
                ui.end_row();

                ui.label(RichText::new("Sensor W × H").color(MUTED));
                ui.horizontal(|ui| {
                    let rw = ui.add(
                        egui::DragValue::new(&mut edited.sensor_width_mm)
                            .speed(0.1)
                            .range(1.0..=200.0)
                            .suffix(" mm")
                            .max_decimals(2),
                    );
                    let rh = ui.add(
                        egui::DragValue::new(&mut edited.sensor_height_mm)
                            .speed(0.1)
                            .range(1.0..=200.0)
                            .suffix(" mm")
                            .max_decimals(2),
                    );
                    active |= rw.dragged() || rw.has_focus() || rh.dragged() || rh.has_focus();
                    if rw.changed() || rh.changed() {
                        edited.sensor_preset = SensorPreset::Custom;
                        changed = true;
                    }
                });
                ui.end_row();

                // Focal length <-> Vertical FOV (bidirectional)
                ui.label(RichText::new("Lens zoom").color(MUTED));
                let r = ui.add(
                    egui::DragValue::new(&mut edited.focal_length_mm)
                        .speed(0.5)
                        .range(4.0..=500.0)
                        .suffix(" mm")
                        .max_decimals(1),
                );
                active |= r.dragged() || r.has_focus();
                changed |= r.changed();
                ui.end_row();

                ui.label(RichText::new("View height").color(MUTED));
                let mut vfov = edited.vertical_fov_deg();
                let r = ui.add(
                    egui::DragValue::new(&mut vfov)
                        .speed(0.25)
                        .range(2.0..=150.0)
                        .suffix("°")
                        .max_decimals(1),
                );
                active |= r.dragged() || r.has_focus();
                if r.changed() {
                    edited.set_vertical_fov_deg(vfov);
                    changed = true;
                }
                ui.end_row();

                ui.label(RichText::new("View width").color(MUTED));
                ui.label(
                    RichText::new(format!("{:.1}°", edited.horizontal_fov_deg()))
                        .monospace()
                        .color(MUTED),
                );
                ui.end_row();

                // Aspect ratio
                ui.label(RichText::new("Aspect").color(MUTED));
                egui::ComboBox::from_id_salt("cam_aspect")
                    .selected_text(edited.aspect.label())
                    .show_ui(ui, |ui| {
                        for preset in CameraAspect::PRESETS {
                            if ui
                                .selectable_label(edited.aspect == preset, preset.label())
                                .clicked()
                            {
                                edited.aspect = preset;
                                changed = true;
                            }
                        }
                        let is_custom = matches!(edited.aspect, CameraAspect::Custom(_));
                        if ui.selectable_label(is_custom, "Custom").clicked() && !is_custom {
                            edited.aspect = CameraAspect::Custom(edited.export_aspect_ratio());
                            changed = true;
                        }
                    });
                ui.end_row();

                if let CameraAspect::Custom(ref mut ratio) = edited.aspect {
                    ui.label(RichText::new("Custom ratio").color(MUTED));
                    let r = ui.add(
                        egui::DragValue::new(ratio)
                            .speed(0.01)
                            .range(0.25..=4.0)
                            .max_decimals(3),
                    );
                    active |= r.dragged() || r.has_focus();
                    changed |= r.changed();
                    ui.end_row();
                }

                // Clipping planes (validated)
                ui.label(RichText::new("Hide nearer than").color(MUTED));
                let rn = ui.add(
                    egui::DragValue::new(&mut edited.near)
                        .speed(0.01)
                        .range(super::MIN_NEAR_CLIP..=super::MAX_NEAR_CLIP)
                        .suffix(" m")
                        .max_decimals(3),
                );
                active |= rn.dragged() || rn.has_focus();
                if rn.changed() {
                    let (n, f) = validate_clip_planes(edited.near, edited.far);
                    edited.near = n;
                    edited.far = f;
                    changed = true;
                }
                ui.end_row();

                ui.label(RichText::new("Hide beyond").color(MUTED));
                let rf = ui.add(
                    egui::DragValue::new(&mut edited.far)
                        .speed(5.0)
                        .range((edited.near + super::MIN_CLIP_SPAN)..=super::MAX_FAR_CLIP)
                        .suffix(" m")
                        .max_decimals(1),
                );
                active |= rf.dragged() || rf.has_focus();
                if rf.changed() {
                    let (n, f) = validate_clip_planes(edited.near, edited.far);
                    edited.near = n;
                    edited.far = f;
                    changed = true;
                }
                ui.end_row();

                // Depth of Field
                ui.label(RichText::new("Background blur").color(MUTED));
                if crate::workspace::chrome::checkbox(ui, &mut edited.depth_of_field, "").changed()
                {
                    changed = true;
                }
                ui.end_row();

                if edited.depth_of_field {
                    ui.label(RichText::new("Focus distance").color(MUTED));
                    let r = ui.add(
                        egui::DragValue::new(&mut edited.focus_distance)
                            .speed(0.05)
                            .range(0.1..=500.0)
                            .suffix(" m")
                            .max_decimals(2),
                    );
                    active |= r.dragged() || r.has_focus();
                    changed |= r.changed();
                    ui.end_row();

                    ui.label(RichText::new("Lens opening").color(MUTED));
                    let r = ui.add(
                        egui::DragValue::new(&mut edited.aperture_f_stops)
                            .speed(0.1)
                            .range(0.7..=32.0)
                            .prefix("f/")
                            .max_decimals(1),
                    );
                    active |= r.dragged() || r.has_focus();
                    changed |= r.changed();
                    ui.end_row();
                }
            });

        ui.add_space(6.0);
        ui.label(RichText::new("Composition guides").size(13.0).color(MUTED));
        let g = &mut edited.guides;
        changed |= crate::workspace::chrome::checkbox(ui, &mut g.rule_of_thirds, "Rule of thirds")
            .changed();
        changed |=
            crate::workspace::chrome::checkbox(ui, &mut g.golden_ratio, "Golden ratio").changed();
        changed |=
            crate::workspace::chrome::checkbox(ui, &mut g.center, "Center crosshair").changed();
        changed |=
            crate::workspace::chrome::checkbox(ui, &mut g.safe_areas, "Safe areas (90% / 80%)")
                .changed();
    });

    if changed && edited != before_primary {
        params.open_edit.get_or_insert_with(|| OpenCameraEdit {
            before: params
                .cameras
                .iter()
                .filter(|(_, _, _, _, s)| s.is_some())
                .map(|(_, id, _, cam, _)| (*id, *cam))
                .collect(),
        });
        for (_, _, _, mut cam, _) in params
            .cameras
            .iter_mut()
            .filter(|(_, _, _, _, s)| s.is_some())
        {
            apply_delta(&mut cam, &before_primary, &edited);
        }
    }

    active
}

fn apply_delta(target: &mut SceneCamera, before: &SceneCamera, after: &SceneCamera) {
    if before.sensor_preset != after.sensor_preset {
        target.sensor_preset = after.sensor_preset;
    }
    if before.sensor_width_mm != after.sensor_width_mm {
        target.sensor_width_mm = after.sensor_width_mm;
    }
    if before.sensor_height_mm != after.sensor_height_mm {
        target.sensor_height_mm = after.sensor_height_mm;
    }
    if before.focal_length_mm != after.focal_length_mm {
        target.focal_length_mm = after.focal_length_mm;
    }
    if before.aspect != after.aspect {
        target.aspect = after.aspect;
    }
    if before.near != after.near || before.far != after.far {
        let (n, f) = validate_clip_planes(after.near, after.far);
        target.near = n;
        target.far = f;
    }
    if before.depth_of_field != after.depth_of_field {
        target.depth_of_field = after.depth_of_field;
    }
    if before.focus_distance != after.focus_distance {
        target.focus_distance = after.focus_distance;
    }
    if before.aperture_f_stops != after.aperture_f_stops {
        target.aperture_f_stops = after.aperture_f_stops;
    }
    if before.guides != after.guides {
        merge_guides(&mut target.guides, before.guides, after.guides);
    }
}

fn merge_guides(
    target: &mut CompositionGuides,
    before: CompositionGuides,
    after: CompositionGuides,
) {
    if before.rule_of_thirds != after.rule_of_thirds {
        target.rule_of_thirds = after.rule_of_thirds;
    }
    if before.golden_ratio != after.golden_ratio {
        target.golden_ratio = after.golden_ratio;
    }
    if before.center != after.center {
        target.center = after.center;
    }
    if before.safe_areas != after.safe_areas {
        target.safe_areas = after.safe_areas;
    }
}

/// Commits an open camera inspector edit as one undoable History transaction
/// once no camera numeric field is dragged or focused.
pub(crate) fn commit_camera_edit(params: &mut CameraUiParams, history: &mut History) {
    let Some(edit) = params.open_edit.take() else {
        return;
    };
    let changes: Vec<Change> = edit
        .before
        .into_iter()
        .filter_map(|(id, before)| {
            let (_, _, _, after, _) = params.cameras.iter().find(|(_, i, _, _, _)| **i == id)?;
            (*after != before).then_some(Change::Camera {
                id,
                before,
                after: *after,
            })
        })
        .collect();
    history.record(Transaction::new("Edit camera", changes));
}
