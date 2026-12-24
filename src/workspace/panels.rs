//! Dock panels for the cinematic look, output (capture and export) and the
//! Detail section of wall Details, plus the frame guides over the viewport.

use bevy::math::Vec2;
use bevy_egui::egui::{self, Color32, RichText, Stroke, vec2};

use super::chrome::{
    self, ACCENT_BRIGHT, ACCENT_FILL, ACCENT_RIM, MUTED, ON_ACCENT, Scale, TEXT, properties,
    section, slider,
};
use super::icons::Icon;
use crate::export::{Export, ExportFormat};
use crate::look::{Aspect, Capture, Look, LookPreset, Tone};
use crate::surfaces::Room;
use crate::walls::Wall;
use crate::walls::detail::{
    self, CladdingKind, Coping, FaceDetail, Moulding, PierKind, Preset, Profile,
};

/// Which faces a Detail edit writes to, by where they look: into a closed
/// room or not. Resolved for each wall, so the walls of a room agree
/// whichever way they were drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Faces {
    Inside,
    Outside,
    Both,
}

impl Faces {
    /// Which of the wall's two faces this targets.
    pub(crate) fn mask(self, wall: &Wall, rooms: &[Room]) -> [bool; 2] {
        let inside = [1.0, -1.0].map(|side| {
            let p = detail::face_probe(wall, side, 0.05);
            rooms
                .iter()
                .any(|r| r.level == wall.level && contains(&r.polygon, p))
        });
        match self {
            Self::Inside => inside,
            Self::Outside => inside.map(|i| !i),
            Self::Both => [true, true],
        }
    }
}

fn contains(polygon: &[Vec2], p: Vec2) -> bool {
    let mut inside = false;
    for (i, a) in polygon.iter().enumerate() {
        let b = polygon[(i + 1) % polygon.len()];
        if (a.y > p.y) != (b.y > p.y) && p.x < a.x + (b.x - a.x) * (p.y - a.y) / (b.y - a.y) {
            inside = !inside;
        }
    }
    inside
}

/// An edit from the Detail section, applied to every selected wall.
#[derive(Clone, Copy)]
pub(super) enum DetailEdit {
    /// A preset replaces the targeted faces.
    Preset(Faces, FaceDetail),
    /// The values that changed from the first face to the second; every
    /// other value keeps what each face already has.
    Fields(Faces, FaceDetail, FaceDetail),
    Coping(Coping),
}

impl DetailEdit {
    pub(super) fn apply(self, mut wall: Wall, rooms: &[Room]) -> Wall {
        let (faces, face) = match self {
            Self::Coping(coping) => {
                wall.detail.coping = coping;
                return wall;
            }
            Self::Preset(faces, face) | Self::Fields(faces, _, face) => (faces, face),
        };
        let mask = faces.mask(&wall, rooms);
        for (on, target) in mask
            .into_iter()
            .zip([&mut wall.detail.a, &mut wall.detail.b])
        {
            if !on {
                continue;
            }
            match self {
                Self::Fields(_, before, _) => merge(target, &before, &face),
                _ => *target = face,
            }
        }
        wall
    }
}

/// Copies into `target` the values that differ between `before` and `after`.
fn merge(target: &mut FaceDetail, before: &FaceDetail, after: &FaceDetail) {
    macro_rules! fields {
        ($($($f:ident).+),* $(,)?) => {
            $(if before.$($f).+ != after.$($f).+ {
                target.$($f).+ = after.$($f).+;
            })*
        };
    }
    fields!(
        baseboard.enabled,
        baseboard.profile,
        baseboard.height,
        baseboard.depth,
        chair_rail.enabled,
        chair_rail.profile,
        chair_rail.height,
        chair_rail.depth,
        chair_rail.at,
        crown.enabled,
        crown.profile,
        crown.height,
        crown.depth,
        piers.enabled,
        piers.kind,
        piers.spacing,
        piers.width,
        piers.depth,
        piers.ends,
        frieze.enabled,
        frieze.span,
        frieze.depth,
        panels.enabled,
        panels.width,
        panels.top,
        panels.frame,
        panels.relief,
        panels.raised,
        cladding.length,
        cladding.course,
        cladding.joint,
        cladding.relief,
        cladding.variation,
        cladding.seed,
    );
    for i in 0..before.courses.len() {
        let (b, a, t) = (
            &before.courses[i],
            &after.courses[i],
            &mut target.courses[i],
        );
        if b.enabled != a.enabled {
            t.enabled = a.enabled;
        }
        if b.profile != a.profile {
            t.profile = a.profile;
        }
        if b.height != a.height {
            t.height = a.height;
        }
        if b.depth != a.depth {
            t.depth = a.depth;
        }
        if b.at != a.at {
            t.at = a.at;
        }
    }
    // A new kind brings its own sizes.
    if before.cladding.kind != after.cladding.kind {
        target.cladding = after.cladding;
    }
}

/// Rows of option buttons that wrap to the panel width.
fn choices<T: Copy + PartialEq>(
    ui: &mut egui::Ui,
    current: Option<T>,
    options: &[(T, &str, &str)],
    columns: usize,
) -> Option<T> {
    let mut picked = None;
    let spacing = ui.spacing().item_spacing.x;
    let width = (ui.available_width() - spacing * (columns as f32 - 1.0)) / columns as f32;
    for row in options.chunks(columns) {
        ui.horizontal(|ui| {
            for &(value, label, hint) in row {
                let on = current == Some(value);
                let mut button = egui::Button::new(RichText::new(label).color(if on {
                    ON_ACCENT
                } else {
                    TEXT
                }))
                .selected(on)
                .min_size(vec2(width, 26.0));
                if on {
                    button = button
                        .fill(ACCENT_FILL)
                        .stroke(Stroke::new(1.0, ACCENT_RIM));
                } else {
                    button = button
                        .fill(chrome::GLASS_CONTROL)
                        .stroke(Stroke::new(1.0, chrome::RULE));
                }
                let response = ui.add(button);
                let response = if hint.is_empty() {
                    response
                } else {
                    response.on_hover_text(hint)
                };
                if response.clicked() {
                    picked = Some(value);
                }
            }
        });
    }
    picked
}

/// The Look tab.
pub(super) fn look_panel(
    ui: &mut egui::Ui,
    look: &mut Look,
    display: &mut crate::rendering::DisplaySettings,
    capture: &mut Capture,
    perspective: bool,
) {
    let mut l = *look;
    let on = l.shown(Some(display));
    ui.horizontal(|ui| {
        let label = if on { "Cinematic on" } else { "Cinematic off" };
        if chrome::icon_button(ui, Icon::Film, Some(label), on)
            .on_hover_text("Real sky, sun and lens effects in the 3D view")
            .clicked()
        {
            l.show(!on, display);
        }
    });
    if on && !perspective {
        ui.label(
            RichText::new("Flat views are drafts. Switch to the 3D view to see the look.")
                .color(MUTED),
        );
    } else if !on {
        ui.label(RichText::new("Settings apply when Cinematic is on.").color(MUTED));
    }
    ui.add_space(4.0);

    section(ui, "Light");
    let presets: Vec<(LookPreset, &str, &str)> = LookPreset::ALL
        .iter()
        .map(|p| (*p, p.label(), ""))
        .collect();
    if let Some(p) = choices(ui, None, &presets, 3) {
        l.apply_preset(p);
        l.show(true, display);
    }
    ui.add_space(3.0);
    properties("look_light")
        .min_col_width(106.0)
        .show(ui, |ui| {
            ui.label("Time of day");
            ui.add(slider(&mut l.time, 5.0..=21.0, Scale::Clock));
            ui.end_row();
            ui.label("Sun direction");
            ui.add(slider(&mut l.azimuth, 0.0..=360.0, Scale::Degrees));
            ui.end_row();
            ui.label("Sun strength");
            ui.add(slider(&mut l.sun, 0.0..=1.5, Scale::Number));
            ui.end_row();
            ui.label("Sun disk");
            crate::workspace::chrome::checkbox(ui, &mut l.sun_disk, "");
            ui.end_row();
        });

    section(ui, "Camera");
    properties("look_camera")
        .min_col_width(106.0)
        .show(ui, |ui| {
            ui.label("Exposure");
            ui.add(slider(&mut l.exposure, 6.0..=17.0, Scale::Exposure))
                .on_hover_text("EV100. Higher is darker: 15 for sun, 12 overcast, 7 indoors");
            ui.end_row();
            ui.label("Colour style");
            egui::ComboBox::from_id_salt("look_tone")
                .selected_text(l.tone.label())
                .show_ui(ui, |ui| {
                    for tone in Tone::ALL {
                        ui.selectable_value(&mut l.tone, tone, tone.label());
                    }
                });
            ui.end_row();
            ui.label("Lens zoom");
            ui.add(slider(
                &mut l.focal_length,
                12.0..=200.0,
                Scale::FocalLength,
            ))
            .on_hover_text("Full-frame equivalent");
            ui.end_row();
            ui.label("Background blur");
            crate::workspace::chrome::checkbox(ui, &mut l.depth_of_field, "");
            ui.end_row();
        });
    ui.add_enabled_ui(l.depth_of_field, |ui| {
        properties("look_dof").min_col_width(106.0).show(ui, |ui| {
            ui.label("Lens opening");
            ui.add(slider(&mut l.f_stop, 0.95..=22.0, Scale::Aperture));
            ui.end_row();
            ui.label("Focus");
            ui.horizontal(|ui| {
                ui.add(
                    egui::DragValue::new(&mut l.focus)
                        .speed(0.05)
                        .range(0.1..=500.0)
                        .suffix(" m"),
                );
                if chrome::icon_button(ui, Icon::Focus, None, false)
                    .on_hover_text("Focus on the selection")
                    .clicked()
                {
                    capture.focus_requested = true;
                }
            });
            ui.end_row();
        });
    });

    section(ui, "Atmosphere");
    properties("look_air").min_col_width(106.0).show(ui, |ui| {
        ui.label("Haze");
        ui.add(slider(&mut l.haze, 0.0..=1.0, Scale::Number));
        ui.end_row();
        ui.label("Light shafts");
        crate::workspace::chrome::checkbox(ui, &mut l.light_shafts, "")
            .on_hover_text("Beams of light through openings; slow");
        ui.end_row();
        if l.light_shafts {
            ui.label("Density");
            ui.add(slider(&mut l.shaft_density, 0.0..=1.0, Scale::Number));
            ui.end_row();
        }
    });

    section(ui, "Effects");
    properties("look_effects")
        .min_col_width(106.0)
        .show(ui, |ui| {
            ui.label("Glow around lights");
            ui.add(slider(&mut l.bloom, 0.0..=0.5, Scale::Number));
            ui.end_row();
            ui.label("Corner shading");
            crate::workspace::chrome::checkbox(ui, &mut l.ambient_occlusion, "");
            ui.end_row();
            ui.label("Fine shadows");
            crate::workspace::chrome::checkbox(ui, &mut l.contact_shadows, "");
            ui.end_row();
            ui.label("Dark corners");
            ui.add(slider(&mut l.vignette, 0.0..=1.0, Scale::Number));
            ui.end_row();
            ui.label("Fringing");
            ui.add(slider(&mut l.aberration, 0.0..=0.05, Scale::Fine))
                .on_hover_text("Colour fringes");
            ui.end_row();
        });

    section(ui, "Colours");
    properties("look_grade")
        .min_col_width(106.0)
        .show(ui, |ui| {
            ui.label("Temperature");
            ui.add(slider(&mut l.temperature, -1.0..=1.0, Scale::Number));
            ui.end_row();
            ui.label("Tint");
            ui.add(slider(&mut l.tint, -1.0..=1.0, Scale::Number));
            ui.end_row();
            ui.label("Saturation");
            ui.add(slider(&mut l.saturation, 0.0..=2.0, Scale::Number));
            ui.end_row();
            ui.label("Contrast");
            ui.add(slider(&mut l.contrast, 0.5..=1.5, Scale::Number));
            ui.end_row();
        });

    section(ui, "Frame");
    let aspects: Vec<(Aspect, &str, &str)> =
        Aspect::ALL.iter().map(|a| (*a, a.label(), "")).collect();
    if let Some(a) = choices(ui, Some(l.aspect), &aspects, 3) {
        l.aspect = a;
    }
    crate::workspace::chrome::checkbox(ui, &mut l.thirds, "Rule of thirds");
    *look = l;
}

/// The Output tab: clean captures and GLB export.
pub(super) fn output_panel(ui: &mut egui::Ui, capture: &mut Capture, export: &mut Export) {
    section(ui, "Capture");
    chrome::card(ui, |ui| {
        ui.label(
            RichText::new("Saves the view as a PNG in captures/, without grid or handles, cropped to the frame guide.")
                .color(MUTED),
        );
        ui.add_space(6.0);
        if ui
            .add_enabled(
                !capture.hiding(),
                egui::Button::new(RichText::new("Capture frame").color(ON_ACCENT))
                    .fill(ACCENT_FILL)
                    .stroke(Stroke::new(1.0, ACCENT_RIM))
                    .min_size(vec2(ui.available_width(), 32.0)),
            )
            .clicked()
        {
            capture.requested = true;
        }
        if let Some(status) = &capture.status {
            ui.add_space(4.0);
            ui.label(RichText::new(status).color(TEXT).small());
        }
    });
    ui.add_space(6.0);

    section(ui, "Export");
    chrome::card(ui, |ui| {
        ui.label(
            RichText::new(match export.format {
                ExportFormat::Glb => "One binary file: objects, materials with their pictures, cameras and lights. Opens in Unreal, Unity, Godot and Blender.",
                ExportFormat::Gltf => "A .gltf file with its data and PNG pictures next to it: objects, materials, cameras and lights.",
                ExportFormat::Obj => "OBJ with MTL materials and texture PNGs, in metres, Y up. Objects stay separate or merge into one.",
                ExportFormat::Usd => "USD text (.usda) with UsdPreviewSurface materials, texture PNGs, cameras and lights, in metres, Y up. Opens in Omniverse, Houdini, Maya and Blender.",
                ExportFormat::Fbx => "One FBX file with PNG pictures: objects, simple materials, cameras and lights. Opens in Maya, 3ds Max, Unreal, Unity and Blender.",
            })
            .color(MUTED),
        );
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            for format in ExportFormat::ALL {
                if ui
                    .selectable_value(&mut export.format, format, format.label())
                    .changed()
                {
                    // Keep the path's extension in step with the format.
                    let path = std::path::Path::new(export.path.trim());
                    if path.file_name().is_some() {
                        export.path = path
                            .with_extension(format.extension())
                            .to_string_lossy()
                            .into_owned();
                    }
                }
            }
        });
        ui.add_space(4.0);
        ui.add(
            egui::TextEdit::singleline(&mut export.path)
                .margin(egui::Margin::symmetric(8, 5))
                .desired_width(ui.available_width())
                .hint_text(match export.format {
                    ExportFormat::Glb => "exports/scene.glb",
                    ExportFormat::Gltf => "exports/scene.gltf",
                    ExportFormat::Obj => "exports/scene.obj",
                    ExportFormat::Usd => "exports/scene.usda",
                    ExportFormat::Fbx => "exports/scene.fbx",
                }),
        );
        ui.add_space(4.0);
        crate::workspace::chrome::checkbox(ui, &mut export.selected_only, "Selected objects only");
        crate::workspace::chrome::checkbox(ui, &mut export.include_ground, "Include ground plane");
        if export.format == ExportFormat::Obj {
            crate::workspace::chrome::checkbox(ui, &mut export.merged, "Merge into one object");
        } else {
            ui.add_enabled(
                !export.selected_only,
                crate::workspace::chrome::Check::new(
                    &mut export.include_cameras_lights,
                    "Include cameras and lights",
                ),
            );
        }
        ui.add_space(6.0);
        if ui
            .add(
                egui::Button::new(
                    RichText::new(format!("Export {}", export.format.label())).color(ON_ACCENT),
                )
                .fill(ACCENT_FILL)
                .stroke(Stroke::new(1.0, ACCENT_RIM))
                .min_size(vec2(ui.available_width(), 32.0)),
            )
            .clicked()
        {
            export.requested = true;
        }
        if let Some(status) = &export.status {
            ui.add_space(4.0);
            ui.label(RichText::new(status).color(TEXT).small());
        }
    });
    ui.add_space(6.0);
    validation_section(ui, export);
}

/// Export optimization switches and the geometry issue list.
fn validation_section(ui: &mut egui::Ui, export: &mut Export) {
    use crate::validation::mesh::Severity;
    section(ui, "Optimize export");
    chrome::card(ui, |ui| {
        ui.label(
            RichText::new("Applied to the exported copy only; the scene is not changed.")
                .color(MUTED),
        );
        crate::workspace::chrome::checkbox(ui, &mut export.optimize.weld, "Join doubled points");
        crate::workspace::chrome::checkbox(
            ui,
            &mut export.optimize.drop_degenerate,
            "Drop empty triangles",
        );
        crate::workspace::chrome::checkbox(
            ui,
            &mut export.optimize.merge_by_material,
            "Merge parts that share a material (copies stay)",
        );
    });
    ui.add_space(6.0);
    section(ui, "Problems");
    chrome::card(ui, |ui| {
        if ui
            .add(
                egui::Button::new(RichText::new("Check for problems").color(ON_ACCENT))
                    .fill(ACCENT_FILL)
                    .stroke(Stroke::new(1.0, ACCENT_RIM))
                    .min_size(vec2(ui.available_width(), 28.0)),
            )
            .clicked()
        {
            export.validation.requested = true;
        }
        if let Some(status) = &export.validation.status {
            ui.add_space(4.0);
            ui.label(RichText::new(status).color(TEXT).small());
        }
        let mut select = None;
        for (n, issue) in export.validation.issues.iter().enumerate() {
            let color = match issue.severity {
                Severity::Error => Color32::from_rgb(235, 105, 105),
                Severity::Warning => Color32::from_rgb(235, 190, 90),
                Severity::Info => MUTED,
            };
            let title = match &issue.part {
                Some(part) => format!("{} / {part}", issue.object_name),
                None => issue.object_name.clone(),
            };
            ui.push_id(n, |ui| {
                ui.add_space(3.0);
                let response = ui
                    .add(
                        egui::Label::new(
                            RichText::new(format!("{}  {title}", issue.severity.label()))
                                .color(color)
                                .small()
                                .strong(),
                        )
                        .sense(egui::Sense::click()),
                    )
                    .on_hover_text("Select this object");
                ui.label(RichText::new(&issue.message).color(TEXT).small());
                if response.clicked() {
                    select = Some(issue.object);
                }
            });
        }
        if select.is_some() {
            export.validation.select = select;
        }
    });
}

/// Darkens the viewport outside the frame guide and draws the guides.
pub(super) fn paint_guides(painter: &egui::Painter, viewport: egui::Rect, look: &Look) {
    let frame = crate::look::guide_rect(viewport, look.aspect);
    let shade = Color32::from_black_alpha(150);
    if look.aspect != Aspect::Free {
        for r in [
            egui::Rect::from_min_max(viewport.min, egui::pos2(viewport.max.x, frame.min.y)),
            egui::Rect::from_min_max(egui::pos2(viewport.min.x, frame.max.y), viewport.max),
            egui::Rect::from_min_max(
                egui::pos2(viewport.min.x, frame.min.y),
                egui::pos2(frame.min.x, frame.max.y),
            ),
            egui::Rect::from_min_max(
                egui::pos2(frame.max.x, frame.min.y),
                egui::pos2(viewport.max.x, frame.max.y),
            ),
        ] {
            if r.is_positive() {
                painter.rect_filled(r, 0.0, shade);
            }
        }
        painter.rect_stroke(
            frame,
            0.0,
            Stroke::new(1.0, ACCENT_BRIGHT.gamma_multiply(0.55)),
            egui::StrokeKind::Inside,
        );
    }
    if look.thirds {
        let stroke = Stroke::new(1.0, Color32::from_white_alpha(70));
        for i in 1..3 {
            let t = i as f32 / 3.0;
            let x = frame.min.x + frame.width() * t;
            let y = frame.min.y + frame.height() * t;
            painter.vline(x, frame.y_range(), stroke);
            painter.hline(frame.x_range(), y, stroke);
        }
    }
}

/// One moulding: on/off, profile and size. Returns whether a field is busy.
fn moulding_rows(
    ui: &mut egui::Ui,
    id: &str,
    name: &str,
    m: &mut Moulding,
    profiles: &[Profile],
    chair: bool,
) -> bool {
    let mut busy = false;
    crate::workspace::chrome::checkbox(ui, &mut m.enabled, name);
    if !m.enabled {
        return false;
    }
    ui.indent(id, |ui| {
        properties("moulding").show(ui, |ui| {
            ui.label("Edge shape");
            egui::ComboBox::from_id_salt((id, "profile"))
                .selected_text(m.profile.label())
                .show_ui(ui, |ui| {
                    for p in profiles {
                        ui.selectable_value(&mut m.profile, *p, p.label());
                    }
                });
            ui.end_row();
            for (label, value, range) in [
                ("Height", &mut m.height, 0.01..=1.0),
                ("Depth", &mut m.depth, 0.002..=0.4),
            ] {
                ui.label(label);
                let r = ui.add_sized(
                    chrome::field(ui),
                    super::metres(value, *range.start()).range(range),
                );
                busy |= r.dragged() || r.has_focus();
                ui.end_row();
            }
            if chair {
                ui.label("At");
                let r = ui
                    .add_sized(chrome::field(ui), super::metres(&mut m.at, 0.1))
                    .on_hover_text("Centre height above the wall's base");
                busy |= r.dragged() || r.has_focus();
                ui.end_row();
            }
        });
    });
    busy
}

/// The Detail section of wall Details: presets and parameters for one or
/// both faces, and the coping. Returns the edit and whether a field is busy.
pub(super) fn detail_section(
    ui: &mut egui::Ui,
    wall: &Wall,
    rooms: &[Room],
) -> (Option<DetailEdit>, bool) {
    let mut edit = None;
    let mut busy = false;
    section(ui, "Detail");
    let id = egui::Id::new("wall_detail_faces");
    let mut faces = ui.data(|d| d.get_temp::<Faces>(id)).unwrap_or(Faces::Both);
    if let Some(f) = choices(
        ui,
        Some(faces),
        &[
            (
                Faces::Inside,
                "Inside",
                "Faces that look into a closed room",
            ),
            (
                Faces::Outside,
                "Outside",
                "Faces that look outdoors; a wall that closes no room has two",
            ),
            (Faces::Both, "Both", "Both faces of every selected wall"),
        ],
        3,
    ) {
        faces = f;
        ui.data_mut(|d| d.insert_temp(id, faces));
    }
    // Values shown are this wall's first targeted face.
    let mask = faces.mask(wall, rooms);
    let shown = if mask[0] {
        Some(wall.detail.a)
    } else if mask[1] {
        Some(wall.detail.b)
    } else {
        None
    };
    let note = match (faces, mask) {
        (Faces::Inside, [false, false]) => Some(
            "This wall does not face into a closed room. Edits apply to the other selected walls that do.",
        ),
        (Faces::Outside, [false, false]) => Some(
            "Both faces of this wall are inside rooms. Edits apply to the other selected walls that face outdoors.",
        ),
        (Faces::Inside, [true, true]) => Some("A wall between two rooms: both faces are inside."),
        (Faces::Both, _) if wall.detail.a != wall.detail.b => {
            Some("The faces differ; values shown are one face, and only what you change is copied.")
        }
        _ => None,
    };
    if let Some(note) = note {
        ui.label(RichText::new(note).color(MUTED).small());
    }
    let shown = shown.unwrap_or_default();
    let mut face = shown;
    ui.add_space(4.0);
    let presets: Vec<(Preset, &str, &str)> = Preset::ALL
        .iter()
        .map(|p| (*p, p.label(), p.hint()))
        .collect();
    let current = Preset::ALL.into_iter().find(|p| p.apply() == shown);
    if let Some(p) = choices(ui, current, &presets, 3) {
        edit = Some(DetailEdit::Preset(faces, p.apply()));
    }
    ui.add_space(6.0);

    let base = [
        Profile::Square,
        Profile::Chamfer,
        Profile::Ogee,
        Profile::Stepped,
    ];
    let rail = [
        Profile::Bead,
        Profile::Ogee,
        Profile::Square,
        Profile::Chamfer,
    ];
    let crown = [
        Profile::Cove,
        Profile::Ogee,
        Profile::Stepped,
        Profile::Square,
    ];
    busy |= moulding_rows(
        ui,
        "baseboard",
        "Baseboard",
        &mut face.baseboard,
        &base,
        false,
    );
    busy |= moulding_rows(
        ui,
        "chair_rail",
        "Chair rail",
        &mut face.chair_rail,
        &rail,
        true,
    );
    busy |= moulding_rows(ui, "crown", "Crown", &mut face.crown, &crown, false);
    let course = [
        Profile::Square,
        Profile::Chamfer,
        Profile::Ogee,
        Profile::Stepped,
    ];
    for (i, m) in face.courses.iter_mut().enumerate() {
        // The next course is offered once the one before is on.
        if i > 0 && !m.enabled && !shown.courses[i - 1].enabled {
            break;
        }
        busy |= moulding_rows(
            ui,
            ["course_1", "course_2", "course_3"][i],
            ["String course", "Second course", "Third course"][i],
            m,
            &course,
            true,
        );
    }

    crate::workspace::chrome::checkbox(ui, &mut face.piers.enabled, "Pilasters and buttresses")
        .on_hover_text("Upright strips at bay spacing along the face, kept clear of openings");
    if face.piers.enabled {
        ui.indent("piers", |ui| {
            properties("piers").show(ui, |ui| {
                let p = &mut face.piers;
                ui.label("Kind");
                egui::ComboBox::from_id_salt("pier_kind")
                    .selected_text(p.kind.label())
                    .show_ui(ui, |ui| {
                        for kind in PierKind::ALL {
                            if ui.selectable_label(p.kind == kind, kind.label()).clicked()
                                && p.kind != kind
                            {
                                p.kind = kind;
                                p.depth = match kind {
                                    PierKind::Pilaster => 0.12,
                                    PierKind::Buttress => 0.45,
                                };
                            }
                        }
                    });
                ui.end_row();
                for (label, value, min, max) in [
                    ("Bay", &mut p.spacing, 0.5, 20.0),
                    ("Width", &mut p.width, 0.05, 3.0),
                    ("Depth", &mut p.depth, 0.01, 3.0),
                ] {
                    ui.label(label);
                    let r = ui.add_sized(
                        chrome::field(ui),
                        super::metres(value, min).range(min..=max),
                    );
                    busy |= r.dragged() || r.has_focus();
                    ui.end_row();
                }
                ui.label("At the ends");
                crate::workspace::chrome::checkbox(ui, &mut p.ends, "");
                ui.end_row();
            });
        });
    }
    crate::workspace::chrome::checkbox(ui, &mut face.frieze.enabled, "Arched corbel band")
        .on_hover_text("Small round arches on corbels under the top of the face, under a fillet");
    if face.frieze.enabled {
        ui.indent("frieze", |ui| {
            properties("frieze").show(ui, |ui| {
                let f = &mut face.frieze;
                for (label, value, min, max) in [
                    ("Arch span", &mut f.span, 0.2, 3.0),
                    ("Depth", &mut f.depth, 0.01, 0.4),
                ] {
                    ui.label(label);
                    let r = ui.add_sized(
                        chrome::field(ui),
                        super::metres(value, min).range(min..=max),
                    );
                    busy |= r.dragged() || r.has_focus();
                    ui.end_row();
                }
            });
        });
    }

    crate::workspace::chrome::checkbox(ui, &mut face.panels.enabled, "Panelling")
        .on_hover_text("Frame panels between the baseboard and the chair rail");
    if face.panels.enabled {
        ui.indent("panels", |ui| {
            properties("panels").show(ui, |ui| {
                let p = &mut face.panels;
                for (label, value, min, max) in [
                    ("Panel width", &mut p.width, 0.2, 3.0),
                    ("Top", &mut p.top, 0.2, 3.0),
                    ("Frame", &mut p.frame, 0.01, 0.2),
                    ("Relief", &mut p.relief, 0.002, 0.08),
                ] {
                    ui.label(label);
                    let r = ui.add_sized(
                        chrome::field(ui),
                        super::metres(value, min).range(min..=max),
                    );
                    busy |= r.dragged() || r.has_focus();
                    ui.end_row();
                }
                ui.label("Raised field");
                crate::workspace::chrome::checkbox(ui, &mut p.raised, "");
                ui.end_row();
            });
        });
    }

    ui.horizontal(|ui| {
        ui.label("Cladding");
        egui::ComboBox::from_id_salt("cladding_kind")
            .selected_text(face.cladding.kind.label())
            .width(150.0)
            .show_ui(ui, |ui| {
                for kind in CladdingKind::ALL {
                    if ui
                        .selectable_label(face.cladding.kind == kind, kind.label())
                        .clicked()
                        && face.cladding.kind != kind
                    {
                        face.cladding = kind.defaults();
                    }
                }
            });
    });
    if face.cladding.kind != CladdingKind::None {
        ui.indent("cladding", |ui| {
            properties("cladding").show(ui, |ui| {
                let c = &mut face.cladding;
                let battens = c.kind == CladdingKind::Battens;
                let siding = c.kind == CladdingKind::Siding;
                let mut rows: Vec<(&str, &mut f32, f32, f32)> = Vec::new();
                if !siding {
                    rows.push((
                        if battens { "Spacing" } else { "Unit length" },
                        &mut c.length,
                        0.05,
                        3.0,
                    ));
                }
                rows.push((
                    if battens {
                        "Batten width"
                    } else if siding {
                        "Board height"
                    } else {
                        "Course height"
                    },
                    &mut c.course,
                    0.02,
                    1.0,
                ));
                if !battens && !siding {
                    rows.push(("Joint", &mut c.joint, 0.0, 0.05));
                }
                rows.push(("Relief", &mut c.relief, 0.001, 0.1));
                for (label, value, min, max) in rows {
                    ui.label(label);
                    let r = ui.add_sized(
                        chrome::field(ui),
                        super::metres(value, min).range(min..=max),
                    );
                    busy |= r.dragged() || r.has_focus();
                    ui.end_row();
                }
                ui.label("Variation");
                let r = ui.add(slider(&mut c.variation, 0.0..=1.0, Scale::Number));
                busy |= r.dragged();
                ui.end_row();
                ui.label("Seed");
                let r = ui.add_sized(
                    chrome::field(ui),
                    egui::DragValue::new(&mut c.seed).range(0..=9999),
                );
                busy |= r.dragged() || r.has_focus();
                ui.end_row();
            });
        });
    }
    if face != shown {
        edit = Some(DetailEdit::Fields(faces, shown, face));
    }

    ui.add_space(4.0);
    let mut coping = wall.detail.coping;
    crate::workspace::chrome::checkbox(ui, &mut coping.enabled, "Coping")
        .on_hover_text("A cap over the top of the wall");
    if coping.enabled {
        ui.indent("coping", |ui| {
            properties("coping").show(ui, |ui| {
                for (label, value, min, max) in [
                    ("Overhang", &mut coping.overhang, 0.0, 0.3),
                    ("Height", &mut coping.height, 0.01, 0.5),
                ] {
                    ui.label(label);
                    let r = ui.add_sized(
                        chrome::field(ui),
                        super::metres(value, min).range(min..=max),
                    );
                    busy |= r.dragged() || r.has_focus();
                    ui.end_row();
                }
                ui.label("Weathered");
                crate::workspace::chrome::checkbox(ui, &mut coping.weathered, "");
                ui.end_row();
            });
        });
    }
    if coping != wall.detail.coping {
        edit = Some(DetailEdit::Coping(coping));
    }
    (edit, busy)
}
