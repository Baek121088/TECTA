//! The Roof part tool (U): dormers, cross gables, chimneys and skylights
//! on a roof. Click a roof to add the part chosen in the bar (1–4) and
//! keep the button down to slide it into place; click a part to pick it
//! and drag it. The bar edits the picked part live, or the next new one.
//! Delete removes the picked part, never the roof; Ctrl snaps nothing;
//! Esc drops the drag, then the pick, then leaves.

use bevy::picking::mesh_picking::ray_cast::{MeshRayCast, MeshRayCastSettings};
use bevy::prelude::*;
use bevy::window::PrimaryWindow;
use bevy_egui::input::EguiWantsInput;

use super::form::{self, Aim};
use super::parts::{self, Fitted, MAX_PARTS, PartKind, RoofPart, RoofParts};
use super::{Generated, Plan, Surface, SurfacePanel};
use crate::camera::{ViewportCamera, ViewportRegion};
use crate::ghost::{Fit, Ghosts};
use crate::history::{Change, History, HistoryRequest, Transaction};
use crate::scene::{Ground, ObjectId};
use crate::snapping::{self, Snapping};
use crate::walls::{EditorTool, WallInputSystems, build_mesh};

pub(super) fn plugin(app: &mut App) {
    app.init_resource::<PartEdit>()
        .insert_gizmo_config(
            PartGizmos,
            GizmoConfig {
                line: GizmoLineConfig {
                    width: 2.0,
                    ..default()
                },
                depth_bias: -0.01,
                ..default()
            },
        )
        .add_systems(Update, part_tool.in_set(WallInputSystems))
        .add_systems(PostUpdate, draw_outlines);
}

#[derive(Default, Reflect, GizmoConfigGroup)]
struct PartGizmos;

/// The name of this tool's preview.
const GHOST: &str = "roof part";

/// A part of a roof: the roof and its slot.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PartRef {
    pub entity: Entity,
    pub id: ObjectId,
    pub slot: usize,
}

/// What the bar asks of the tool.
#[derive(Clone, Copy, Debug)]
pub enum PartRequest {
    /// New values for the picked part (applied live), or for the next.
    Set(RoofPart),
    /// The values are final: record the edit.
    Commit,
    Delete,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mark {
    Hover,
    Picked,
    New,
}

#[derive(Resource)]
pub struct PartEdit {
    /// The next new part; follows the picked one.
    pub template: RoofPart,
    pub picked: Option<PartRef>,
    /// Text by the cursor.
    pub readout: Option<String>,
    /// The outcome of the bar's last request, shown in the bar.
    pub note: Option<String>,
    pub requests: Vec<PartRequest>,
    /// The picked roof as it was before the bar's live edit began.
    pending: Option<(Entity, ObjectId, Surface)>,
    drag: Option<Drag>,
    lines: Vec<([Vec3; 2], Mark)>,
}

impl Default for PartEdit {
    fn default() -> Self {
        Self {
            template: RoofPart::default(),
            picked: None,
            readout: None,
            note: None,
            requests: Vec::new(),
            pending: None,
            drag: None,
            lines: Vec::new(),
        }
    }
}

impl PartEdit {
    /// Whether a drag is in progress.
    pub fn busy(&self) -> bool {
        self.drag.is_some()
    }
}

struct Drag {
    target: PartRef,
    /// The roof before the gesture (before the part was added).
    before: Surface,
    start: RoofPart,
    /// Plan point under the cursor at the press.
    grab: Vec2,
    /// The roof face's plane at the press: the drag slides on it.
    plane: (Vec3, Vec3),
    label: &'static str,
    /// Which parts the mesh fitted at the press: a drag never pushes one
    /// off the roof or another one out.
    fits: [bool; MAX_PARTS],
}

type RoofItem<'a> = (Entity, &'a ObjectId, &'a mut Surface, Option<&'a Generated>);

/// The parts that fit on a roof with `parts` instead of its own.
fn fitted_with(generated: &Generated, parts: &RoofParts) -> Vec<Fitted> {
    Plan {
        parts: *parts,
        aim: Aim::Fits,
        ..generated.plan.clone()
    }
    .build_full()
    .map_or(Vec::new(), |made| made.fitted)
}

/// Whether `slot` fits and no part that fitted before is pushed out.
fn keeps(before: &[bool; MAX_PARTS], after: &[bool; MAX_PARTS], slot: usize) -> bool {
    after[slot] && (0..MAX_PARTS).all(|s| s == slot || !before[s] || after[s])
}

/// Records the bar's live edit, if any.
fn commit(edit: &mut PartEdit, roofs: &Query<RoofItem>, history: &mut History, label: &str) {
    if let Some((entity, id, before)) = edit.pending.take()
        && let Ok((_, _, roof, _)) = roofs.get(entity)
        && *roof != before
    {
        history.record(Transaction::new(
            label,
            vec![Change::Surface {
                id,
                before,
                after: roof.clone(),
            }],
        ));
    }
}

fn describe(p: &RoofPart) -> String {
    match p.kind {
        PartKind::Dormer => format!(
            "Dormer {:.2} m wide  ·  wall {:.2} m  ·  {:.0}°",
            p.width, p.height, p.pitch
        ),
        PartKind::CrossGable => format!("Cross gable {:.2} m wide  ·  {:.0}°", p.width, p.pitch),
        PartKind::Chimney => format!(
            "Chimney {:.2} × {:.2} m  ·  {:.2} m over the roof",
            p.width, p.depth, p.height
        ),
        PartKind::Skylight => format!("Skylight {:.2} × {:.2} m", p.width, p.depth),
    }
}

#[allow(clippy::too_many_arguments)]
fn part_tool(
    mouse: Res<ButtonInput<MouseButton>>,
    keys: Res<ButtonInput<KeyCode>>,
    egui_input: Res<EguiWantsInput>,
    region: Res<ViewportRegion>,
    mut tool: ResMut<EditorTool>,
    (mut edit, mut panel): (ResMut<PartEdit>, ResMut<SurfacePanel>),
    snapping: Res<Snapping>,
    mut history: ResMut<History>,
    mut history_requests: MessageReader<HistoryRequest>,
    (window, mut events, mut position): (
        Single<(Entity, &Window), With<PrimaryWindow>>,
        MessageReader<bevy::window::WindowEvent>,
        Local<Option<Vec2>>,
    ),
    camera: Single<(&Camera, &GlobalTransform), With<ViewportCamera>>,
    mut ray_cast: MeshRayCast,
    mut ghosts: ResMut<Ghosts>,
    (objects, wholes): (
        Query<(), (With<ObjectId>, Without<Ground>)>,
        crate::paint::Wholes,
    ),
    mut roofs: Query<RoofItem>,
) {
    let (window_id, window) = *window;
    let buttons = crate::selection::pointer_buttons(window_id, &mut position, events.read());
    let typing = egui_input.wants_any_keyboard_input();
    let ctrl = keys.any_pressed([KeyCode::ControlLeft, KeyCode::ControlRight]);
    if keys.just_pressed(KeyCode::KeyU) && !typing && !ctrl {
        *tool = if *tool == EditorTool::RoofPart {
            EditorTool::Select
        } else {
            EditorTool::RoofPart
        };
    }
    let active = *tool == EditorTool::RoofPart;
    // Undo/redo (already applied) drops any gesture; a tool change puts a
    // drag back and records a live edit.
    if history_requests.read().count() > 0 {
        edit.drag = None;
        edit.pending = None;
    }
    if tool.is_changed() || !active {
        if let Some(drag) = edit.drag.take()
            && let Ok((_, _, mut roof, _)) = roofs.get_mut(drag.target.entity)
        {
            *roof = drag.before;
        }
        commit(&mut edit, &roofs, &mut history, "Edit roof part");
    }
    edit.readout = None;
    edit.lines.clear();
    if !active {
        edit.picked = None;
        edit.requests.clear();
        return;
    }
    // The Surfaces panel's preview would hide the tool's edits.
    if tool.is_changed() && panel.open {
        panel.open = false;
    }
    if let Some(picked) = edit.picked
        && !roofs
            .get(picked.entity)
            .is_ok_and(|(_, _, s, _)| s.parts.0[picked.slot].enabled)
    {
        edit.picked = None;
        edit.pending = None;
    }

    // The bar.
    for request in std::mem::take(&mut edit.requests) {
        match request {
            PartRequest::Set(values) => {
                edit.template = RoofPart {
                    enabled: false,
                    ..values
                };
                if let Some(picked) = edit.picked
                    && let Ok((entity, id, mut roof, generated)) = roofs.get_mut(picked.entity)
                {
                    let slot = picked.slot;
                    let next = RoofPart {
                        enabled: true,
                        at: roof.parts.0[slot].at,
                        ..values
                    };
                    let mut candidate = roof.parts;
                    candidate.0[slot] = next;
                    let fitting = generated.is_none_or(|g| {
                        let before = parts::fits(&g.fitted);
                        keeps(&before, &parts::fits(&fitted_with(g, &candidate)), slot)
                    });
                    if !fitting {
                        edit.note = Some("No room for that here".into());
                    } else if roof.parts.0[slot] != next {
                        edit.note = None;
                        if edit.pending.is_none() {
                            edit.pending = Some((entity, *id, roof.clone()));
                        }
                        roof.parts.0[slot] = next;
                    }
                }
            }
            PartRequest::Commit => commit(&mut edit, &roofs, &mut history, "Edit roof part"),
            PartRequest::Delete => {
                commit(&mut edit, &roofs, &mut history, "Edit roof part");
                if let Some(picked) = edit.picked.take()
                    && let Ok((_, id, mut roof, _)) = roofs.get_mut(picked.entity)
                {
                    let before = roof.clone();
                    roof.parts.remove(picked.slot);
                    history.record(Transaction::new(
                        "Delete roof part",
                        vec![Change::Surface {
                            id: *id,
                            before,
                            after: roof.clone(),
                        }],
                    ));
                }
                edit.note = None;
            }
        }
    }
    if let Some(picked) = edit.picked
        && let Ok((.., roof, _)) = roofs.get(picked.entity)
    {
        edit.template = RoofPart {
            enabled: false,
            ..roof.parts.0[picked.slot]
        };
    }

    if !typing && edit.drag.is_none() {
        let kinds = [
            (KeyCode::Digit1, PartKind::Dormer),
            (KeyCode::Digit2, PartKind::CrossGable),
            (KeyCode::Digit3, PartKind::Chimney),
            (KeyCode::Digit4, PartKind::Skylight),
        ];
        for (key, kind) in kinds {
            if keys.just_pressed(key) && edit.template.kind != kind {
                // Through the bar's path, so the picked part is fit-checked.
                edit.requests.push(PartRequest::Set(RoofPart::preset(kind)));
                edit.requests.push(PartRequest::Commit);
            }
        }
        if keys.just_pressed(KeyCode::Delete) && edit.picked.is_some() {
            edit.requests.push(PartRequest::Delete);
        }
    }
    if keys.just_pressed(KeyCode::Escape) && !typing {
        if let Some(drag) = edit.drag.take() {
            if let Ok((_, _, mut roof, _)) = roofs.get_mut(drag.target.entity) {
                *roof = drag.before;
            }
            if drag.label == "Add roof part" {
                edit.picked = None;
            }
        } else if edit.picked.take().is_none() {
            *tool = EditorTool::Select;
        } else {
            commit(&mut edit, &roofs, &mut history, "Edit roof part");
        }
        return;
    }

    let (camera, camera_transform) = *camera;
    let cursor = buttons.press.or(window.cursor_position());
    let ray = cursor.and_then(|c| camera.viewport_to_world(camera_transform, c).ok());
    let grid = snapping
        .translate_step()
        .filter(|_| !snapping::bypass_held(&keys));
    let snap = |p: Vec2| {
        grid.map_or(p, |step| {
            Vec2::new(snapping::snap(p.x, step), snapping::snap(p.y, step))
        })
    };

    // A drag slides the part on the face it was picked on.
    if let Some(drag) = edit.drag.take() {
        let released = buttons.release.is_some() || !mouse.pressed(MouseButton::Left);
        let Ok((_, _, mut roof, generated)) = roofs.get_mut(drag.target.entity) else {
            return;
        };
        let hit = ray.and_then(|ray| {
            let d = ray.intersect_plane(drag.plane.0, InfinitePlane3d::new(drag.plane.1))?;
            Some(ray.get_point(d).xz())
        });
        if let (Some(p), Some(generated)) = (hit, generated) {
            let slot = drag.target.slot;
            let centre = generated.centre;
            let next = RoofPart {
                at: snap(centre + drag.start.at + p - drag.grab) - centre,
                ..drag.start
            };
            let mut candidate = roof.parts;
            candidate.0[slot] = next;
            let now = parts::fits(&fitted_with(generated, &candidate));
            if keeps(&drag.fits, &now, slot) && roof.parts.0[slot] != next {
                roof.parts.0[slot] = next;
            }
            edit.readout = Some(describe(&roof.parts.0[slot]));
        }
        if released {
            if *roof != drag.before {
                history.record(Transaction::new(
                    drag.label,
                    vec![Change::Surface {
                        id: drag.target.id,
                        before: drag.before.clone(),
                        after: roof.clone(),
                    }],
                ));
            }
            edit.picked = Some(drag.target);
        } else {
            edit.drag = Some(drag);
        }
        outline_picked(&mut edit, &roofs);
        return;
    }

    let navigating = mouse.any_pressed([MouseButton::Right, MouseButton::Middle]);
    let usable = cursor.is_some_and(|c| {
        region
            .0
            .is_some_and(|r| r.as_rect().contains(c * window.scale_factor()))
    }) && !egui_input.wants_any_pointer_input();
    let pressed = buttons.press.is_some() && usable && !navigating;

    let mut over = None;
    if let Some(ray) = ray.filter(|_| usable && !navigating) {
        // The nearest object; only a roof takes parts.
        let is_object = |entity| objects.contains(wholes.of(entity));
        let settings = MeshRayCastSettings::default()
            .with_filter(&is_object)
            .always_early_exit();
        if let Some((entity, hit)) = ray_cast.cast_ray(ray, &settings).first()
            && roofs
                .get(wholes.of(*entity))
                .is_ok_and(|(_, _, s, g)| s.roof && g.is_some())
        {
            over = Some((wholes.of(*entity), hit.point, hit.normal));
        }
    }
    let mut hovered = None;
    if let Some((entity, point, normal)) = over
        && let Ok((_, id, roof, Some(generated))) = roofs.get(entity)
    {
        let p = point.xz();
        if let Some(fitted) = generated.fitted.iter().find(|f| f.contains(p)) {
            let target = PartRef {
                entity,
                id: *id,
                slot: fitted.slot,
            };
            let part = roof.parts.0[fitted.slot];
            edit.readout = Some(describe(&part));
            let mark = if edit.picked == Some(target) {
                Mark::Picked
            } else {
                Mark::Hover
            };
            edit.lines.extend(fitted.lines.iter().map(|l| (*l, mark)));
            hovered = Some((target, part, p, (point, fitted.normal), false));
        } else {
            let part = RoofPart {
                enabled: true,
                at: snap(p) - generated.centre,
                ..edit.template
            };
            let mut candidate = roof.parts;
            match candidate.add(part) {
                None => {
                    edit.readout =
                        Some("This roof has all its parts: pick one to change it".into());
                }
                Some(slot) => {
                    let fitted = fitted_with(generated, &candidate);
                    let before = parts::fits(&generated.fitted);
                    match fitted.iter().find(|f| f.slot == slot) {
                        Some(f) if keeps(&before, &parts::fits(&fitted), slot) => {
                            edit.lines.extend(f.lines.iter().map(|l| (*l, Mark::New)));
                            let fit = if grid.is_some() {
                                Fit::Snapped
                            } else {
                                Fit::Ready
                            };
                            let plan = Plan {
                                parts: candidate,
                                ..generated.plan.clone()
                            };
                            ghosts.show_made(
                                GHOST,
                                fit,
                                &(id, part, plan.y, plan.profile.pitch),
                                Transform::IDENTITY,
                                || build_mesh(plan.piece(slot).unwrap_or_default()),
                            );
                            edit.readout = Some(format!("Click: add  ·  {}", describe(&part)));
                            let target = PartRef {
                                entity,
                                id: *id,
                                slot: usize::MAX,
                            };
                            hovered = Some((target, part, p, (point, normal), true));
                        }
                        _ => {
                            // Still there, in the colour of what cannot be.
                            let gradient = -normal.xz() / normal.y.max(0.05);
                            let (plan, centre) = (&generated.plan, generated.centre);
                            if let Some(mesh) = (normal.y > 0.05)
                                .then(|| {
                                    form::loose(
                                        &part,
                                        plan.form.covering,
                                        centre,
                                        plan.y,
                                        point,
                                        gradient,
                                    )
                                })
                                .flatten()
                            {
                                ghosts.show_made(
                                    GHOST,
                                    Fit::Blocked,
                                    &("loose", id, part, point),
                                    Transform::IDENTITY,
                                    || build_mesh(mesh),
                                );
                            }
                            edit.readout = Some(
                                match part.kind {
                                    PartKind::Dormer | PartKind::CrossGable => {
                                        "No room here: a sloping face with room up to its ridge"
                                    }
                                    _ => "No room here: keep it on the roof",
                                }
                                .into(),
                            );
                        }
                    }
                }
            }
        }
    }
    if !edit.lines.iter().any(|(_, m)| *m == Mark::Picked) {
        outline_picked(&mut edit, &roofs);
    }

    if pressed {
        match hovered {
            Some((target, part, grab, plane, false)) => {
                commit(&mut edit, &roofs, &mut history, "Edit roof part");
                if let Ok((.., roof, Some(generated))) = roofs.get(target.entity) {
                    edit.picked = Some(target);
                    edit.note = None;
                    edit.drag = Some(Drag {
                        target,
                        before: roof.clone(),
                        start: part,
                        grab,
                        plane,
                        label: "Move roof part",
                        fits: parts::fits(&generated.fitted),
                    });
                }
            }
            Some((target, part, grab, plane, true)) => {
                commit(&mut edit, &roofs, &mut history, "Edit roof part");
                if let Ok((_, _, mut roof, generated)) = roofs.get_mut(target.entity) {
                    let before = roof.clone();
                    let mut added = roof.parts;
                    if let Some(slot) = added.add(part) {
                        let fits = generated
                            .map_or([false; MAX_PARTS], |g| parts::fits(&fitted_with(g, &added)));
                        roof.parts = added;
                        let target = PartRef { slot, ..target };
                        edit.picked = Some(target);
                        edit.note = None;
                        ghosts.settle(GHOST);
                        edit.drag = Some(Drag {
                            target,
                            before,
                            start: roof.parts.0[slot],
                            grab,
                            plane,
                            label: "Add roof part",
                            fits,
                        });
                    }
                }
            }
            None => {
                if over.is_none() {
                    commit(&mut edit, &roofs, &mut history, "Edit roof part");
                    edit.picked = None;
                }
            }
        }
    }
}

/// Outlines of the picked part.
fn outline_picked(edit: &mut PartEdit, roofs: &Query<RoofItem>) {
    let Some(picked) = edit.picked else {
        return;
    };
    let Ok((.., Some(generated))) = roofs.get(picked.entity) else {
        return;
    };
    for f in generated.fitted.iter().filter(|f| f.slot == picked.slot) {
        edit.lines
            .extend(f.lines.iter().map(|l| (*l, Mark::Picked)));
    }
}

fn draw_outlines(edit: Res<PartEdit>, tool: Res<EditorTool>, mut gizmos: Gizmos<PartGizmos>) {
    if *tool != EditorTool::RoofPart {
        return;
    }
    for ([a, b], mark) in &edit.lines {
        let color = match mark {
            Mark::Picked => Color::srgb(1.0, 0.62, 0.2),
            Mark::Hover => Color::srgb(1.0, 0.85, 0.35),
            Mark::New => Color::srgba(1.0, 1.0, 1.0, 0.85),
        };
        gizmos.line(*a, *b, color);
    }
}
