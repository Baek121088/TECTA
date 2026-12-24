//! Inspector UI for placeable scene lights and HDRI environment controls.

use bevy::ecs::system::SystemParam;
use bevy::prelude::*;
use bevy_egui::egui::{self, Color32, RichText, Stroke, vec2};

use super::hdri::HdriEnvironment;
use super::{
    ColorSource, IntensityUnit, LightKind, SceneLight, SpawnLightRequest, kelvin_to_srgb,
    lumens_to_candela,
};
use crate::history::{Change, History, Transaction};
use crate::scene::ObjectId;
use crate::selection::Selected;
use crate::workspace::chrome::{ACCENT_FILL, ACCENT_RIM, MUTED, ON_ACCENT, TEXT, card, section};

const WARN: Color32 = Color32::from_rgb(245, 190, 110);

/// Bundled system parameters for workspace lighting & HDRI UI, keeping
/// `workspace::draw_workspace` well within Bevy's parameter tuple limit.
#[derive(SystemParam)]
pub(crate) struct LightingUiParams<'w, 's> {
    pub spawn_requests: MessageWriter<'w, SpawnLightRequest>,
    pub hdri: ResMut<'w, HdriEnvironment>,
    pub lights: Query<
        'w,
        's,
        (
            &'static ObjectId,
            &'static mut SceneLight,
            Option<&'static Selected>,
        ),
    >,
    pub open_edit: Local<'s, Option<OpenLightEdit>>,
}

/// Snapshot of selected light parameters before a continuous drag/typing edit.
pub(crate) struct OpenLightEdit {
    before: Vec<(ObjectId, SceneLight)>,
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

/// Quick `+ Point / + Spot / + Area` buttons for the Look tab.
/// Returns `true` if a new light spawn was requested.
pub(crate) fn place_lights_section(
    ui: &mut egui::Ui,
    spawn_requests: &mut MessageWriter<SpawnLightRequest>,
    light_count: usize,
) -> bool {
    let mut spawned = false;
    section(ui, "Place lights");
    card(ui, |ui| {
        let spacing = ui.spacing().item_spacing.x;
        let width = ((ui.available_width() - spacing * 2.0) / 3.0).max(56.0);
        ui.horizontal(|ui| {
            for kind in LightKind::ALL {
                if pill_button(ui, &format!("+ {}", kind.short_label()), false, width)
                    .on_hover_text(kind.hint())
                    .clicked()
                {
                    spawn_requests.write(SpawnLightRequest(kind));
                    spawned = true;
                }
            }
        });
        ui.add_space(4.0);
        let summary = match light_count {
            0 => "No placed lights yet. Placed lights are selectable scene objects.".to_owned(),
            1 => "1 placed light in scene (select to edit in Details).".to_owned(),
            n => format!("{n} placed lights in scene (select to edit in Details)."),
        };
        ui.label(RichText::new(summary).size(12.5).color(MUTED));
    });
    spawned
}

/// Compact menu button in the Outliner header to add a light from any tab.
/// Returns `true` if a new light spawn was requested.
pub(crate) fn add_light_menu(
    ui: &mut egui::Ui,
    spawn_requests: &mut MessageWriter<SpawnLightRequest>,
) -> bool {
    let mut spawned = false;
    ui.menu_button(RichText::new("+ Light").size(13.0).color(TEXT), |ui| {
        for kind in LightKind::ALL {
            if ui.button(kind.label()).on_hover_text(kind.hint()).clicked() {
                spawn_requests.write(SpawnLightRequest(kind));
                spawned = true;
                ui.close();
            }
        }
    })
    .response
    .on_hover_text("Add a placeable Point, Spot, or Area light");
    spawned
}

/// HDRI environment sky & IBL controls for the Look tab.
pub(crate) fn hdri_section(ui: &mut egui::Ui, hdri: &mut HdriEnvironment) {
    section(ui, "Sky picture (HDRI)");
    card(ui, |ui| {
        crate::workspace::chrome::checkbox(ui, &mut hdri.enabled, "Use a sky picture (HDRI)")
            .on_hover_text("Light the scene with a sky picture instead of the built-in sky");
        ui.add_space(4.0);

        ui.add_enabled_ui(hdri.enabled, |ui| {
            ui.horizontal(|ui| {
                let text_w = (ui.available_width() - 102.0).max(80.0);
                let resp = ui.add(
                    egui::TextEdit::singleline(&mut hdri.path)
                        .margin(egui::Margin::symmetric(8, 5))
                        .desired_width(text_w)
                        .hint_text("Path to .png or .hdr…"),
                );
                if resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    hdri.reload_requested = true;
                }
                if ui
                    .button("Browse…")
                    .on_hover_text("Pick a 360° sky picture (PNG or HDR)")
                    .clicked()
                {
                    hdri.browse_requested = true;
                }
                if !hdri.path.is_empty()
                    && ui
                        .small_button("×")
                        .on_hover_text("Clear the file and use the built-in sky")
                        .clicked()
                {
                    hdri.clear_file();
                }
            });

            ui.add_space(4.0);
            egui::Grid::new("hdri_props")
                .num_columns(2)
                .spacing([8.0, 6.0])
                .min_col_width(94.0)
                .show(ui, |ui| {
                    ui.label(RichText::new("Rotation").color(MUTED));
                    ui.add(crate::workspace::chrome::slider(
                        &mut hdri.rotation_deg,
                        0.0..=360.0,
                        crate::workspace::chrome::Scale::Degrees,
                    ));
                    ui.end_row();

                    ui.label(RichText::new("Intensity").color(MUTED));
                    ui.add(
                        egui::DragValue::new(&mut hdri.intensity)
                            .speed(10.0)
                            .range(0.0..=50_000.0)
                            .suffix(" cd/m²")
                            .max_decimals(0),
                    )
                    .on_hover_text("How bright the sky picture is, in candela per square metre");
                    ui.end_row();

                    ui.label(RichText::new("Sky backdrop").color(MUTED));
                    crate::workspace::chrome::checkbox(ui, &mut hdri.sky_visible, "Visible");
                    ui.end_row();
                });

            ui.add_space(4.0);
            let status_color = if hdri.status.is_fallback() {
                WARN
            } else {
                MUTED
            };
            ui.label(
                RichText::new(hdri.status.summary())
                    .size(12.5)
                    .color(status_color),
            );
        });

        if !hdri.enabled {
            ui.label(
                RichText::new("Off: the sun and the built-in sky light the scene.")
                    .size(12.5)
                    .color(MUTED),
            );
        }
    });
}

/// Light property inspector shown in the Details tab when 1+ lights are selected.
/// Returns whether a numeric field is actively being dragged or typed into.
pub(crate) fn light_details_panel(
    ui: &mut egui::Ui,
    lights: &mut Query<(&ObjectId, &mut SceneLight, Option<&Selected>)>,
    open_edit: &mut Option<OpenLightEdit>,
) -> bool {
    let selected_count = lights.iter().filter(|(_, _, s)| s.is_some()).count();
    let Some((_, primary_ref, _)) = lights
        .iter()
        .filter_map(|(id, light, sel)| Some((id, light, sel?)))
        .max_by_key(|(_, _, order)| order.0)
    else {
        return false;
    };
    let before_primary = *primary_ref;
    let mut edited = before_primary;

    section(ui, "Light");
    if selected_count > 1 {
        ui.label(
            RichText::new(format!("Editing {selected_count} lights"))
                .size(12.5)
                .color(MUTED),
        );
    }

    let mut active = false;
    let mut changed = false;

    card(ui, |ui| {
        // Kind switcher
        let spacing = ui.spacing().item_spacing.x;
        let width = ((ui.available_width() - spacing * 2.0) / 3.0).max(54.0);
        ui.horizontal(|ui| {
            for kind in LightKind::ALL {
                if pill_button(ui, kind.short_label(), edited.kind == kind, width).clicked()
                    && edited.kind != kind
                {
                    edited.kind = kind;
                    changed = true;
                }
            }
        });
        ui.add_space(6.0);

        if crate::workspace::chrome::checkbox(ui, &mut edited.enabled, "Enabled").changed() {
            changed = true;
        }
        if crate::workspace::chrome::checkbox(ui, &mut edited.shadows, "Cast shadows")
            .on_hover_text("This light casts shadows")
            .changed()
        {
            changed = true;
        }
        ui.add_space(6.0);

        // Color source: Kelvin temperature vs custom sRGB color
        let half_w = ((ui.available_width() - spacing) * 0.5).max(60.0);
        ui.horizontal(|ui| {
            if pill_button(
                ui,
                "Kelvin",
                edited.color_source == ColorSource::Temperature,
                half_w,
            )
            .clicked()
            {
                edited.color_source = ColorSource::Temperature;
                changed = true;
            }
            if pill_button(
                ui,
                "Color",
                edited.color_source == ColorSource::Custom,
                half_w,
            )
            .clicked()
            {
                // Seed custom color from the current Kelvin swatch when switching.
                if edited.color_source == ColorSource::Temperature {
                    edited.color_srgb = kelvin_to_srgb(edited.temperature_k);
                }
                edited.color_source = ColorSource::Custom;
                changed = true;
            }
        });
        ui.add_space(5.0);

        egui::Grid::new("light_props")
            .num_columns(2)
            .spacing([8.0, 6.0])
            .min_col_width(92.0)
            .show(ui, |ui| {
                match edited.color_source {
                    ColorSource::Temperature => {
                        ui.label(RichText::new("Temperature").color(MUTED));
                        ui.horizontal(|ui| {
                            let [r, g, b] = kelvin_to_srgb(edited.temperature_k);
                            let swatch = Color32::from_rgb(
                                (r * 255.0).round() as u8,
                                (g * 255.0).round() as u8,
                                (b * 255.0).round() as u8,
                            );
                            let (rect, _) =
                                ui.allocate_exact_size(vec2(16.0, 16.0), egui::Sense::hover());
                            ui.painter().rect_filled(rect, 3.0, swatch);
                            let r = ui.add(
                                egui::DragValue::new(&mut edited.temperature_k)
                                    .speed(25.0)
                                    .range(1000.0..=20_000.0)
                                    .suffix(" K")
                                    .max_decimals(0),
                            );
                            active |= r.dragged() || r.has_focus();
                            changed |= r.changed();
                        });
                        ui.end_row();

                        ui.label(RichText::new("Presets").color(MUTED));
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing.x = 3.0;
                            for (label, k) in [
                                ("2700", 2700.0),
                                ("3200", 3200.0),
                                ("4000", 4000.0),
                                ("5500", 5500.0),
                                ("6500", 6500.0),
                            ] {
                                if ui.small_button(label).clicked() {
                                    edited.temperature_k = k;
                                    changed = true;
                                }
                            }
                        });
                        ui.end_row();
                    }
                    ColorSource::Custom => {
                        ui.label(RichText::new("Color").color(MUTED));
                        let r = ui.color_edit_button_rgb(&mut edited.color_srgb);
                        active |= r.dragged() || r.has_focus();
                        changed |= r.changed();
                        ui.end_row();
                    }
                }

                // Physical intensity + unit selector
                ui.label(RichText::new("Intensity").color(MUTED));
                ui.horizontal(|ui| {
                    let mut display_val = edited.unit.display_from_lumens(edited.intensity_lumens);
                    let speed = match edited.unit {
                        IntensityUnit::Lumens => 50.0,
                        IntensityUnit::Candela => 5.0,
                        IntensityUnit::WattsLed | IntensityUnit::WattsIncandescent => 1.0,
                    };
                    let r = ui.add(
                        egui::DragValue::new(&mut display_val)
                            .speed(speed)
                            .range(0.0..=10_000_000.0)
                            .suffix(edited.unit.suffix())
                            .max_decimals(1),
                    );
                    active |= r.dragged() || r.has_focus();
                    if r.changed() {
                        edited.intensity_lumens = edited.unit.to_lumens(display_val).max(0.0);
                        changed = true;
                    }
                });
                ui.end_row();

                ui.label(RichText::new("Unit").color(MUTED));
                egui::ComboBox::from_id_salt("light_intensity_unit")
                    .selected_text(edited.unit.label())
                    .show_ui(ui, |ui| {
                        for unit in IntensityUnit::ALL {
                            if ui
                                .selectable_value(&mut edited.unit, unit, unit.label())
                                .changed()
                            {
                                changed = true;
                            }
                        }
                    });
                ui.end_row();

                ui.label(RichText::new("Range").color(MUTED));
                let r = ui.add(
                    egui::DragValue::new(&mut edited.range)
                        .speed(0.1)
                        .range(0.1..=200.0)
                        .suffix(" m")
                        .max_decimals(2),
                );
                active |= r.dragged() || r.has_focus();
                changed |= r.changed();
                ui.end_row();

                match edited.kind {
                    LightKind::Point => {
                        ui.label(RichText::new("Bulb size").color(MUTED));
                        let r = ui.add(
                            egui::DragValue::new(&mut edited.radius)
                                .speed(0.005)
                                .range(0.0..=2.0)
                                .suffix(" m")
                                .max_decimals(3),
                        );
                        active |= r.dragged() || r.has_focus();
                        changed |= r.changed();
                        ui.end_row();
                    }
                    LightKind::Spot => {
                        ui.label(RichText::new("Bright centre").color(MUTED));
                        let max_inner = edited.outer_angle_deg.clamp(1.0, 89.0);
                        let r = ui.add(
                            egui::DragValue::new(&mut edited.inner_angle_deg)
                                .speed(0.5)
                                .range(0.0..=max_inner)
                                .suffix("°")
                                .max_decimals(1),
                        );
                        active |= r.dragged() || r.has_focus();
                        changed |= r.changed();
                        ui.end_row();

                        ui.label(RichText::new("Beam edge").color(MUTED));
                        let r = ui.add(
                            egui::DragValue::new(&mut edited.outer_angle_deg)
                                .speed(0.5)
                                .range(1.0..=89.0)
                                .suffix("°")
                                .max_decimals(1),
                        );
                        active |= r.dragged() || r.has_focus();
                        if r.changed() {
                            edited.inner_angle_deg =
                                edited.inner_angle_deg.min(edited.outer_angle_deg);
                            changed = true;
                        }
                        ui.end_row();

                        ui.label(RichText::new("Bulb size").color(MUTED));
                        let r = ui.add(
                            egui::DragValue::new(&mut edited.radius)
                                .speed(0.005)
                                .range(0.0..=2.0)
                                .suffix(" m")
                                .max_decimals(3),
                        );
                        active |= r.dragged() || r.has_focus();
                        changed |= r.changed();
                        ui.end_row();
                    }
                    LightKind::Area => {
                        ui.label(RichText::new("Width").color(MUTED));
                        let r = ui.add(
                            egui::DragValue::new(&mut edited.width)
                                .speed(0.02)
                                .range(0.05..=20.0)
                                .suffix(" m")
                                .max_decimals(2),
                        );
                        active |= r.dragged() || r.has_focus();
                        changed |= r.changed();
                        ui.end_row();

                        ui.label(RichText::new("Height").color(MUTED));
                        let r = ui.add(
                            egui::DragValue::new(&mut edited.height)
                                .speed(0.02)
                                .range(0.05..=20.0)
                                .suffix(" m")
                                .max_decimals(2),
                        );
                        active |= r.dragged() || r.has_focus();
                        changed |= r.changed();
                        ui.end_row();
                    }
                }
            });

        ui.add_space(4.0);
        let cd = lumens_to_candela(edited.intensity_lumens);
        ui.label(
            RichText::new(format!(
                "{:.0} lm · {:.0} cd (glTF punctual)",
                edited.intensity_lumens, cd
            ))
            .size(12.5)
            .color(MUTED),
        );
        if edited.kind == LightKind::Area {
            ui.label(
                RichText::new("A glowing panel that lights a wide area in front of it.")
                    .size(12.5)
                    .color(MUTED),
            );
        }
    });

    if changed && edited != before_primary {
        open_edit.get_or_insert_with(|| OpenLightEdit {
            before: lights
                .iter()
                .filter(|(_, _, s)| s.is_some())
                .map(|(id, light, _)| (*id, *light))
                .collect(),
        });
        for (_, mut light, _) in lights.iter_mut().filter(|(_, _, s)| s.is_some()) {
            apply_delta(&mut light, &before_primary, &edited);
        }
    }

    active
}

/// Copies only the fields that changed from `before` to `after` onto `target`,
/// preserving distinct values across multi-selected lights.
fn apply_delta(target: &mut SceneLight, before: &SceneLight, after: &SceneLight) {
    if before.kind != after.kind {
        target.kind = after.kind;
    }
    if before.enabled != after.enabled {
        target.enabled = after.enabled;
    }
    if before.color_source != after.color_source {
        target.color_source = after.color_source;
    }
    if before.temperature_k != after.temperature_k {
        target.temperature_k = after.temperature_k;
    }
    if before.color_srgb != after.color_srgb {
        target.color_srgb = after.color_srgb;
    }
    if before.intensity_lumens != after.intensity_lumens {
        target.intensity_lumens = after.intensity_lumens;
    }
    if before.unit != after.unit {
        target.unit = after.unit;
    }
    if before.range != after.range {
        target.range = after.range;
    }
    if before.radius != after.radius {
        target.radius = after.radius;
    }
    if before.inner_angle_deg != after.inner_angle_deg {
        target.inner_angle_deg = after.inner_angle_deg.min(target.outer_angle_deg);
    }
    if before.outer_angle_deg != after.outer_angle_deg {
        target.outer_angle_deg = after.outer_angle_deg;
        target.inner_angle_deg = target.inner_angle_deg.min(target.outer_angle_deg);
    }
    if before.width != after.width {
        target.width = after.width;
    }
    if before.height != after.height {
        target.height = after.height;
    }
    if before.shadows != after.shadows {
        target.shadows = after.shadows;
    }
}

/// Commits an open light inspector edit as one undoable History transaction
/// once no light numeric field is dragged or focused.
pub(crate) fn commit_light_edit(
    open_edit: &mut Option<OpenLightEdit>,
    lights: &Query<(&ObjectId, &mut SceneLight, Option<&Selected>)>,
    history: &mut History,
) {
    let Some(edit) = open_edit.take() else {
        return;
    };
    let changes: Vec<Change> = edit
        .before
        .into_iter()
        .filter_map(|(id, before)| {
            let (_, after, _) = lights.iter().find(|(i, _, _)| **i == id)?;
            (*after != before).then_some(Change::Light {
                id,
                before,
                after: *after,
            })
        })
        .collect();
    history.record(Transaction::new("Edit light", changes));
}
