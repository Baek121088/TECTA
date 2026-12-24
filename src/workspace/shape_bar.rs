//! The Shape tool's options above the tools, and its marks on the shape: the
//! points and edges that can be picked, what is picked and what a click
//! would take.

use bevy::prelude::*;
use bevy_egui::EguiContexts;
use bevy_egui::egui::{self, Color32, Pos2, Stroke, pos2};

use super::chrome;
use super::docks;
use super::icons::Icon;
use crate::camera::ViewportCamera;
use crate::glass::GlassSurfaces;
use crate::look::Capture;
use crate::mass::Mass;
use crate::shape::{Exchange, Op, Part, ShapeEdit, Spot, Subject, facing};
use crate::walls::EditorTool;

const PICKED: Color32 = Color32::from_rgb(255, 176, 46);
const HOVER: Color32 = Color32::WHITE;
/// Beyond this only what is picked is marked.
const MOST_MARKS: usize = 6000;

fn done(r: &egui::Response) -> bool {
    r.drag_stopped() || r.lost_focus() || (r.changed() && !r.dragged() && !r.has_focus())
}

pub(super) fn shape_bar(
    mut contexts: EguiContexts,
    tool: Res<EditorTool>,
    mut edit: ResMut<ShapeEdit>,
    mut glass: ResMut<GlassSurfaces>,
    capture: Res<Capture>,
    shapes: Query<(&Mass, &GlobalTransform)>,
    camera: Single<(&Camera, &GlobalTransform), With<ViewportCamera>>,
) -> Result {
    if *tool != EditorTool::Shape || capture.hiding() {
        return Ok(());
    }
    let ctx = contexts.ctx_mut()?;
    let edit = &mut *edit;
    let shape = edit
        .entity
        .and_then(|e| shapes.get(e).ok())
        .filter(|_| matches!(edit.subject, Subject::Free { .. }));
    if let Some((mass, world)) = shape {
        let (camera, view) = *camera;
        marks(ctx, edit, mass, world, camera, view);
    }
    docks::bar(ctx, &mut glass, "shape_bar", |ui| {
        ui.vertical(|ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    match edit.subject {
                        Subject::Nothing => {
                            ui.label("Click the shape you want to edit");
                        }
                        Subject::No(why) => {
                            ui.label(why);
                        }
                        Subject::Settled(kind) => {
                            ui.label(format!("This {kind} follows its settings."));
                            if ui
                                .button("Make an editable copy")
                                .on_hover_text(
                                    "A copy made of plain points, edges and faces takes its place. The original is kept and can be brought back at any time  (Enter)",
                                )
                                .clicked()
                            {
                                edit.exchange = Some(Exchange::Copy);
                            }
                        }
                        Subject::Free { copy } => {
                            if let Some((mass, _)) = shape {
                                fields(ui, edit, mass, copy);
                            }
                        }
                    }
                });
                if !edit.note.is_empty() {
                    ui.label(egui::RichText::new(&edit.note).color(PICKED));
                }
            });
    });
    Ok(())
}

fn fields(ui: &mut egui::Ui, edit: &mut ShapeEdit, mass: &Mass, copy: bool) {
    for (key, (part, icon)) in Part::ALL
        .into_iter()
        .zip([Icon::Vertices, Icon::Edge, Icon::Object])
        .enumerate()
    {
        if chrome::icon_button(ui, icon, Some(part.label()), edit.part == part)
            .on_hover_text(format!("{}  ({})", part.hint(), key + 1))
            .clicked()
        {
            edit.choose(part, mass);
        }
    }
    chrome::divider(ui);
    for op in Op::ALL {
        let ready = op.suits(&edit.picks, edit.part);
        if ui
            .add_enabled(ready, egui::Button::new(op.label()))
            .on_hover_text(op.hint())
            .on_disabled_hover_text(op.hint())
            .clicked()
        {
            edit.request = Some(op);
        }
        // Amounts beside what they are for.
        if op == Op::Extrude && edit.part == Part::Face {
            ui.add(
                egui::DragValue::new(&mut edit.amounts.distance)
                    .range(-100.0..=100.0)
                    .speed(0.01)
                    .max_decimals(3)
                    .suffix(" m"),
            )
            .on_hover_text("How far Pull out goes; less than 0 pushes in");
        }
        if op == Op::Round && !edit.picks.is_empty() {
            ui.add(
                egui::DragValue::new(&mut edit.amounts.width)
                    .range(0.001..=10.0)
                    .speed(0.002)
                    .max_decimals(3)
                    .suffix(" m"),
            )
            .on_hover_text("Width of the rounding");
            ui.add(
                egui::DragValue::new(&mut edit.amounts.segments)
                    .range(1..=12)
                    .speed(0.05)
                    .prefix("× "),
            )
            .on_hover_text("Smoothness: 1 is a flat cut");
        }
    }
    chrome::divider(ui);
    let mut finish = mass.finish;
    // In centimetres: these are small.
    let mut round = finish.round * 100.0;
    let r = ui
        .add(
            egui::DragValue::new(&mut round)
                .range(0.0..=20.0)
                .speed(0.02)
                .max_decimals(2)
                .prefix("Soft edges ")
                .suffix(" cm"),
        )
        .on_hover_text(
            "Rounds every sharp edge of the shape a little, as real edges are. It stays easy to edit and can be changed at any time",
        );
    if r.changed() || done(&r) {
        finish.round = round / 100.0;
        edit.finish = Some((finish, done(&r)));
    }
    if ui
        .toggle_value(&mut finish.smooth, "Smooth")
        .on_hover_text("Shade faces that turn only a little as one curve")
        .changed()
    {
        edit.finish = Some((finish, true));
    }
    if copy {
        chrome::divider(ui);
        if ui
            .button("Bring original back")
            .on_hover_text(
                "Removes this editable copy; what it was made from returns. Can be undone",
            )
            .clicked()
        {
            edit.exchange = Some(Exchange::TurnBack);
        }
    }
}

fn marks(
    ctx: &egui::Context,
    edit: &ShapeEdit,
    mass: &Mass,
    world: &GlobalTransform,
    camera: &Camera,
    view: &GlobalTransform,
) {
    // The marks lag behind for a frame when the faces change.
    let net = &edit.net;
    if net.around.len() != mass.vertices.len() {
        return;
    }
    let painter = ctx.layer_painter(egui::LayerId::new(
        egui::Order::Background,
        egui::Id::new("shape_marks"),
    ));
    let at: Vec<Option<Pos2>> = mass
        .vertices
        .iter()
        .map(|p| {
            let p = camera
                .world_to_viewport(view, world.transform_point(*p))
                .ok()?;
            Some(pos2(p.x, p.y))
        })
        .collect();
    let front = facing(mass, world, camera, view);
    let line = |(a, b): (u32, u32), stroke: Stroke| {
        if let (Some(a), Some(b)) = (at[a as usize], at[b as usize]) {
            painter.line_segment([a, b], stroke);
        }
    };
    let fill = |f: usize, color: Color32| {
        let Some(ring) = mass.faces.get(f) else {
            return;
        };
        let points: Vec<Vec3> = ring.iter().map(|&v| mass.vertices[v as usize]).collect();
        let Some(flat) = ring
            .iter()
            .map(|&v| at[v as usize])
            .collect::<Option<Vec<Pos2>>>()
        else {
            return;
        };
        let mut mesh = egui::Mesh::default();
        for p in flat {
            mesh.colored_vertex(p, color);
        }
        for [a, b, c] in crate::solid::triangles(&points).1 {
            mesh.add_triangle(a as u32, b as u32, c as u32);
        }
        painter.add(mesh);
    };
    let ring = |f: usize| {
        let ring = mass.faces.get(f).map_or(&[][..], |r| r);
        (0..ring.len()).map(|i| (ring[i], ring[(i + 1) % ring.len()]))
    };

    let few = net.edges.len() <= MOST_MARKS;
    if few {
        let strong = if edit.part == Part::Edge { 150 } else { 84 };
        for (e, sides) in &net.edges {
            if sides.iter().flatten().any(|&f| front[f]) {
                line(*e, Stroke::new(2.4, Color32::from_black_alpha(70)));
                line(*e, Stroke::new(1.1, Color32::from_white_alpha(strong)));
            }
        }
    }
    for &f in &edit.picks.faces {
        let seen = front.get(f) == Some(&true);
        fill(f, PICKED.gamma_multiply(if seen { 0.28 } else { 0.10 }));
        for e in ring(f) {
            line(
                e,
                Stroke::new(1.8, PICKED.gamma_multiply(if seen { 1.0 } else { 0.4 })),
            );
        }
    }
    for &e in &edit.picks.edges {
        line(e, Stroke::new(3.0, PICKED));
    }
    if edit.part == Part::Point {
        for (v, p) in at.iter().enumerate() {
            let Some(p) = p else {
                continue;
            };
            let picked = edit.picks.points.contains(&(v as u32));
            if picked {
                painter.circle(
                    *p,
                    4.6,
                    PICKED,
                    Stroke::new(1.2, Color32::from_black_alpha(150)),
                );
            } else if few && net.around[v].iter().any(|&f| front[f]) {
                painter.circle(
                    *p,
                    3.0,
                    Color32::from_white_alpha(225),
                    Stroke::new(1.2, Color32::from_black_alpha(140)),
                );
            }
        }
    }
    match edit.hover {
        Some(Spot::Point(v)) => {
            if let Some(Some(p)) = at.get(v as usize) {
                painter.circle_stroke(*p, 7.5, Stroke::new(1.8, HOVER));
            }
        }
        Some(Spot::Edge(e)) => line(e, Stroke::new(2.6, HOVER)),
        Some(Spot::Face(f)) => {
            fill(f, HOVER.gamma_multiply(0.10));
            for e in ring(f) {
                line(e, Stroke::new(1.8, HOVER));
            }
        }
        None => {}
    }
    if let Some(r) = edit.box_pick {
        let r = egui::Rect::from_min_max(pos2(r.min.x, r.min.y), pos2(r.max.x, r.max.y));
        painter.rect(
            r,
            2.0,
            Color32::from_white_alpha(16),
            Stroke::new(1.0, Color32::from_white_alpha(170)),
            egui::StrokeKind::Middle,
        );
    }
}
