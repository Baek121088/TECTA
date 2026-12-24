//! The Opening tool (O). Click a wall's face to cut an opening there; the
//! press keeps following the cursor, so a drag places it. Click an opening
//! to pick it and drag it along the wall or up and down. The bar over the
//! viewport sets the head, sizes, orders, ring, ledge, louvres and the row,
//! and its padlock keeps new openings at one height: it edits the picked opening live, or the next new one. 1–5 pick the
//! head; Delete removes the picked opening; Ctrl snaps nothing; Esc drops
//! the drag, then the pick, then leaves.

use bevy::picking::mesh_picking::ray_cast::{MeshRayCast, MeshRayCastSettings};
use bevy::prelude::*;
use bevy::window::PrimaryWindow;
use bevy_egui::input::EguiWantsInput;

use super::openings::{self, Cut, Head, MAX_OPENINGS, Opening, OpeningFrame, WallOpenings};
use super::{EditorTool, Wall, WallInputSystems};
use crate::camera::{ViewportCamera, ViewportRegion};
use crate::ghost::{Fit, Ghosts};
use crate::history::{Change, History, HistoryRequest, Transaction};
use crate::scene::{Ground, ObjectId};
use crate::snapping::{self, Snapping};

pub struct OpeningToolPlugin;

impl Plugin for OpeningToolPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<OpeningEdit>()
            .init_resource::<openings::HolePreview>()
            .init_resource::<openings::SillLock>()
            .insert_gizmo_config(
                OpeningGizmos,
                GizmoConfig {
                    line: GizmoLineConfig {
                        width: 2.0,
                        ..default()
                    },
                    depth_bias: -0.01,
                    ..default()
                },
            )
            .add_systems(Update, opening_tool.in_set(WallInputSystems))
            .add_systems(PostUpdate, draw_outlines);
    }
}

#[derive(Default, Reflect, GizmoConfigGroup)]
struct OpeningGizmos;

/// An opening row of a wall: the wall and its slot.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OpeningRef {
    pub entity: Entity,
    pub id: ObjectId,
    pub slot: usize,
}

/// What the bar asks of the tool.
#[derive(Clone, Copy, Debug)]
pub enum OpeningRequest {
    /// New values for the picked opening (applied live), or for the next.
    Set(Opening),
    /// The values are final: record the edit.
    Commit,
    Delete,
    /// Spread the picked row evenly along its wall.
    Even,
    /// Dress the other face.
    Flip,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mark {
    Hover,
    Picked,
    New,
    Blocked,
}

#[derive(Resource)]
pub struct OpeningEdit {
    /// The next new opening; follows the picked one.
    pub template: Opening,
    pub picked: Option<OpeningRef>,
    /// Text by the cursor.
    pub readout: Option<String>,
    /// The outcome of the bar's last request, shown in the bar.
    pub note: Option<String>,
    pub requests: Vec<OpeningRequest>,
    /// The picked wall as it was before the bar's live edit began.
    pending: Option<(Entity, ObjectId, Wall)>,
    drag: Option<Drag>,
    outlines: Vec<(Vec<Vec3>, Mark)>,
}

impl Default for OpeningEdit {
    fn default() -> Self {
        Self {
            template: Opening::default(),
            picked: None,
            readout: None,
            note: None,
            requests: Vec::new(),
            pending: None,
            drag: None,
            outlines: Vec::new(),
        }
    }
}

impl OpeningEdit {
    /// Whether a drag is in progress.
    pub fn busy(&self) -> bool {
        self.drag.is_some()
    }
}

struct Drag {
    target: OpeningRef,
    /// The wall before the gesture (before the opening was added).
    before: Wall,
    start: Opening,
    grab: (f32, f32),
    /// The face's plane at the press: the drag slides on it.
    plane: (Vec3, Vec3),
    label: &'static str,
    /// Openings of each slot the mesh cut at the press: a drag never lets
    /// one run off the wall or into another.
    fits: [usize; MAX_OPENINGS],
}

fn fits(cuts: &[Cut]) -> [usize; MAX_OPENINGS] {
    let mut counts = [0; MAX_OPENINGS];
    for cut in cuts {
        if cut.slot < MAX_OPENINGS {
            counts[cut.slot] += 1;
        }
    }
    counts
}

fn fits_in(frame: Option<&OpeningFrame>, openings: &WallOpenings) -> [usize; MAX_OPENINGS] {
    frame.map_or([0; MAX_OPENINGS], |f| {
        fits(&openings::resolve(&f.frame, openings))
    })
}

type WallItem<'a> = (Entity, &'a ObjectId, &'a mut Wall, Option<&'a OpeningFrame>);

/// Records the bar's live edit, if any.
fn commit(edit: &mut OpeningEdit, walls: &Query<WallItem>, history: &mut History, label: &str) {
    if let Some((entity, id, before)) = edit.pending.take()
        && let Ok((_, _, wall, _)) = walls.get(entity)
        && *wall != before
    {
        history.record(Transaction::new(
            label,
            vec![Change::Wall {
                id,
                before,
                after: *wall,
            }],
        ));
    }
}

/// A one-shot edit of the picked opening, recorded at once.
fn edit_picked(
    edit: &mut OpeningEdit,
    walls: &mut Query<WallItem>,
    history: &mut History,
    label: &str,
    change: impl FnOnce(&mut Wall, usize, Option<&OpeningFrame>),
) {
    commit(edit, walls, history, "Edit opening");
    let Some(picked) = edit.picked else {
        return;
    };
    let Ok((_, id, mut wall, frame)) = walls.get_mut(picked.entity) else {
        return;
    };
    let before = *wall;
    let mut after = before;
    change(&mut after, picked.slot, frame);
    if after != before {
        *wall = after;
        history.record(Transaction::new(
            label,
            vec![Change::Wall {
                id: *id,
                before,
                after,
            }],
        ));
    }
}

fn describe(o: &Opening) -> String {
    let size = if o.head == Head::Circle {
        format!("Ø {:.2} m", o.width)
    } else {
        format!("{:.2} × {:.2} m", o.width, o.height)
    };
    let row = if o.count > 1 {
        format!("  ·  row of {}", o.count)
    } else {
        String::new()
    };
    format!("{} {size}  ·  sill {:.2} m{row}", o.head.label(), o.sill)
}

#[allow(clippy::too_many_arguments)]
fn opening_tool(
    mouse: Res<ButtonInput<MouseButton>>,
    keys: Res<ButtonInput<KeyCode>>,
    egui_input: Res<EguiWantsInput>,
    region: Res<ViewportRegion>,
    mut tool: ResMut<EditorTool>,
    mut edit: ResMut<OpeningEdit>,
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
    objects: Query<(), (With<ObjectId>, Without<Ground>)>,
    (face_meshes, seen): (
        Query<&ChildOf, With<crate::materials::MaterialFaceMesh>>,
        Query<&ViewVisibility>,
    ),
    mut walls: Query<WallItem>,
    (mut holes, mut ghosts, lock): (
        ResMut<openings::HolePreview>,
        ResMut<Ghosts>,
        Res<openings::SillLock>,
    ),
) {
    let (window_id, window) = *window;
    let buttons = crate::selection::pointer_buttons(window_id, &mut position, events.read());
    let typing = egui_input.wants_any_keyboard_input();
    let ctrl = keys.any_pressed([KeyCode::ControlLeft, KeyCode::ControlRight]);
    if keys.just_pressed(KeyCode::KeyO) && !typing && !ctrl {
        *tool = if *tool == EditorTool::Opening {
            EditorTool::Select
        } else {
            EditorTool::Opening
        };
    }
    let active = *tool == EditorTool::Opening;
    // Undo/redo (already applied) drops any gesture; a tool change puts a
    // drag back and records a live edit.
    if history_requests.read().count() > 0 {
        edit.drag = None;
        edit.pending = None;
    }
    if tool.is_changed() || !active {
        if let Some(drag) = edit.drag.take()
            && let Ok((_, _, mut wall, _)) = walls.get_mut(drag.target.entity)
        {
            *wall = drag.before;
        }
        commit(&mut edit, &walls, &mut history, "Edit opening");
    }
    edit.readout = None;
    edit.outlines.clear();
    if !active {
        edit.picked = None;
        edit.requests.clear();
        return;
    }
    if let Some(picked) = edit.picked
        && !walls
            .get(picked.entity)
            .is_ok_and(|(_, _, w, _)| w.openings.0[picked.slot].enabled)
    {
        edit.picked = None;
        edit.pending = None;
    }

    // The bar.
    for request in std::mem::take(&mut edit.requests) {
        if !matches!(request, OpeningRequest::Set(_) | OpeningRequest::Commit) {
            edit.note = None;
        }
        match request {
            OpeningRequest::Set(values) => {
                edit.template = Opening {
                    enabled: false,
                    ..values
                };
                if let Some(picked) = edit.picked
                    && let Ok((entity, id, mut wall, frame)) = walls.get_mut(picked.entity)
                {
                    let slot = picked.slot;
                    let next = Opening {
                        enabled: true,
                        ..values
                    };
                    let mut candidate = wall.openings;
                    candidate.0[slot] = next;
                    // An edit that would push the row off the wall, or
                    // another row out of it, stops at the last that fits.
                    let (before, after) =
                        (fits_in(frame, &wall.openings), fits_in(frame, &candidate));
                    let fitting = frame.is_none()
                        || (after[slot] > 0
                            && (0..MAX_OPENINGS).all(|s| s == slot || after[s] >= before[s]));
                    if !fitting {
                        edit.note = Some("No room for that on this wall".into());
                    } else if wall.openings.0[slot] != next {
                        edit.note = None;
                        if edit.pending.is_none() {
                            edit.pending = Some((entity, *id, *wall));
                        }
                        wall.openings.0[slot] = next;
                    }
                }
            }
            OpeningRequest::Commit => commit(&mut edit, &walls, &mut history, "Edit opening"),
            OpeningRequest::Delete => {
                edit_picked(
                    &mut edit,
                    &mut walls,
                    &mut history,
                    "Delete opening",
                    |w, slot, _| w.openings.remove(slot),
                );
                edit.picked = None;
            }
            OpeningRequest::Flip => {
                edit_picked(
                    &mut edit,
                    &mut walls,
                    &mut history,
                    "Flip opening",
                    |w, slot, _| {
                        let o = &mut w.openings.0[slot];
                        o.front = openings::opposite(o.front);
                    },
                );
            }
            OpeningRequest::Even => {
                let mut fitted = true;
                edit_picked(
                    &mut edit,
                    &mut walls,
                    &mut history,
                    "Space openings evenly",
                    |w, slot, frame| {
                        let o = &mut w.openings.0[slot];
                        match frame.and_then(|f| openings::even(&f.frame, o)) {
                            Some((at, spacing)) => {
                                o.at = at;
                                o.spacing = spacing;
                            }
                            None => fitted = false,
                        }
                    },
                );
                if !fitted {
                    edit.note = Some("No room for the row: fewer or narrower".into());
                }
            }
        }
    }
    if let Some(picked) = edit.picked
        && let Ok((.., wall, _)) = walls.get(picked.entity)
    {
        edit.template = Opening {
            enabled: false,
            ..wall.openings.0[picked.slot]
        };
    }

    if !typing && edit.drag.is_none() {
        let heads = [
            (KeyCode::Digit1, Head::Flat),
            (KeyCode::Digit2, Head::Round),
            (KeyCode::Digit3, Head::Segmental),
            (KeyCode::Digit4, Head::Pointed),
            (KeyCode::Digit5, Head::Circle),
        ];
        for (key, head) in heads {
            if keys.just_pressed(key) {
                // Through the bar's path, so a head that no longer fits
                // (a wide window made round) is refused the same way.
                let mut next = edit.template;
                next.head = head;
                if head.has_rise() {
                    next.rise = head.default_rise();
                }
                edit.requests.push(OpeningRequest::Set(next));
                edit.requests.push(OpeningRequest::Commit);
            }
        }
        if keys.just_pressed(KeyCode::Delete) && edit.picked.is_some() {
            edit_picked(
                &mut edit,
                &mut walls,
                &mut history,
                "Delete opening",
                |w, slot, _| w.openings.remove(slot),
            );
            edit.picked = None;
        }
    }
    if keys.just_pressed(KeyCode::Escape) && !typing {
        if let Some(drag) = edit.drag.take() {
            if let Ok((_, _, mut wall, _)) = walls.get_mut(drag.target.entity) {
                *wall = drag.before;
            }
            if drag.label == "Add opening" {
                edit.picked = None;
            }
        } else if edit.picked.take().is_none() {
            *tool = EditorTool::Select;
        } else {
            commit(&mut edit, &walls, &mut history, "Edit opening");
        }
        return;
    }

    let (camera, camera_transform) = *camera;
    let cursor = buttons.press.or(window.cursor_position());
    let ray = cursor.and_then(|c| camera.viewport_to_world(camera_transform, c).ok());
    let grid = snapping
        .translate_step()
        .filter(|_| !snapping::bypass_held(&keys));
    let snap = |v: f32| grid.map_or(v, |step| snapping::snap(v, step));

    // A drag slides the opening on the face it was picked on.
    if let Some(drag) = edit.drag.take() {
        let released = buttons.release.is_some() || !mouse.pressed(MouseButton::Left);
        let Ok((_, _, mut wall, frame)) = walls.get_mut(drag.target.entity) else {
            return;
        };
        let hit = ray.and_then(|ray| {
            let d = ray.intersect_plane(drag.plane.0, InfinitePlane3d::new(drag.plane.1))?;
            frame?.locate(ray.get_point(d))
        });
        if let (Some((_, t, y)), Some(frame)) = (hit, frame) {
            let slot = drag.target.slot;
            let mut next = drag.start;
            next.at = snap(drag.start.at + t - drag.grab.0);
            if lock.0.is_none() {
                let want = drag.start.sill + y - drag.grab.1;
                next.sill = frame.sill(want, next.tall(), grid, Some(slot));
            }
            let mut candidate = wall.openings;
            candidate.0[slot] = next;
            let cuts = openings::resolve(&frame.frame, &candidate);
            let now = fits(&cuts);
            if (0..MAX_OPENINGS).all(|s| now[s] >= drag.fits[s]) {
                // Keep the sill the mesh uses, so the data says what is seen.
                if let Some(cut) = cuts.iter().find(|c| c.slot == slot) {
                    next.sill = (cut.bottom - frame.frame.lo).max(0.0);
                }
                if wall.openings.0[slot] != next {
                    wall.openings.0[slot] = next;
                }
            }
            let shown = wall.openings.0[slot];
            edit.readout = Some(format!(
                "{:.2} m along  ·  sill {:.2} m",
                shown.at, shown.sill
            ));
        }
        if released {
            if *wall != drag.before {
                history.record(Transaction::new(
                    drag.label,
                    vec![Change::Wall {
                        id: drag.target.id,
                        before: drag.before,
                        after: *wall,
                    }],
                ));
            }
            edit.picked = Some(drag.target);
        } else {
            edit.drag = Some(drag);
        }
        outline_picked(&mut edit, &walls);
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
        // The nearest object; only a wall takes an opening.
        let is_object = |entity| objects.contains(entity) || face_meshes.contains(entity);
        let settings = MeshRayCastSettings::default()
            .with_filter(&is_object)
            .always_early_exit();
        let mut reach = f32::INFINITY;
        if let Some((entity, hit)) = ray_cast.cast_ray(ray, &settings).first() {
            let owner = face_meshes.get(*entity).map_or(*entity, ChildOf::parent);
            reach = hit.distance;
            if walls.contains(owner) {
                over = Some((owner, hit.point, hit.normal));
            }
        }
        // Through an opening the pointer is on that opening, not on what
        // stands behind it.
        for (entity, .., frame) in &walls {
            if let Some((point, normal, distance)) = frame.and_then(|f| f.entry(ray))
                && distance < reach
                && seen.get(entity).is_ok_and(|v| v.get())
            {
                reach = distance;
                over = Some((entity, point, normal));
            }
        }
        // Over the hole the preview cut there is no wall to hit.
        let frame = |e| walls.get(e).ok()?.3.cloned();
        if let Some((wall, point, distance)) = holes.hit(ray, frame)
            && distance < reach
            && let Some(hole) = &holes.shown
        {
            over = Some((wall, point, hole.plane.1));
        }
    }
    let template = edit.template;
    let mut hovered = None;
    if let Some((entity, point, normal)) = over
        && let Ok((_, id, wall, Some(frame))) = walls.get(entity)
        && let Some((face, t, y)) = frame.locate(point)
    {
        let plane = (point, frame.frame.normal(face, t));
        if let Some(cut) = frame.cut_at(t, y) {
            let target = OpeningRef {
                entity,
                id: *id,
                slot: cut.slot,
            };
            let opening = wall.openings.0[cut.slot];
            edit.readout = Some(describe(&opening));
            for c in frame.cuts.iter().filter(|c| c.slot == cut.slot) {
                let mark = if edit.picked == Some(target) {
                    Mark::Picked
                } else {
                    Mark::Hover
                };
                edit.outlines
                    .push((openings::world_outline(&frame.frame, c), mark));
            }
            hovered = Some((target, opening, (t, y), plane, false));
        } else if normal.y.abs() < 0.7 {
            let mut opening = Opening {
                enabled: true,
                front: face,
                ..template
            };
            let row = (opening.count.max(1) - 1) as f32 * opening.spacing;
            opening.at = snap(t - row * 0.5);
            opening.sill = frame.sill_at(y, opening.tall(), grid, *lock);
            let free = wall.openings.0.iter().any(|o| !o.enabled);
            let fitted = if free {
                openings::try_fit(frame, &wall.openings, &opening)
            } else {
                Err(openings::NoRoom::Full)
            };
            let cuts = match &fitted {
                Ok(cuts) => {
                    for c in cuts {
                        edit.outlines
                            .push((openings::world_outline(&frame.frame, c), Mark::New));
                    }
                    let panes: Vec<_> = cuts
                        .iter()
                        .map(|c| openings::pane(&frame.frame, c))
                        .collect();
                    ghosts.show_made("opening", Fit::Ready, &panes, default(), || {
                        openings::sheets(&panes)
                    });
                    holes.want = Some(openings::Hole {
                        wall: entity,
                        opening,
                        plane,
                    });
                    cuts.len()
                }
                Err(_) => {
                    let outline = openings::loose_outline(&frame.frame, &opening, plane, (t, y));
                    let sheet = [outline];
                    ghosts.show_made("opening", Fit::Blocked, &sheet, default(), || {
                        openings::sheets(&sheet)
                    });
                    let [outline] = sheet;
                    edit.outlines.push((outline, Mark::Blocked));
                    0
                }
            };
            edit.readout = Some(match fitted {
                Err(why) => format!("{}  {}", Fit::Blocked.sign(), why.label()),
                Ok(_) if (cuts as u32) < opening.count.max(1) => format!(
                    "Click: add {cuts} of the {} (the rest run off the wall)",
                    opening.count
                ),
                Ok(_) => format!("Click: add  ·  {}", describe(&opening)),
            });
            if cuts > 0 {
                let target = OpeningRef {
                    entity,
                    id: *id,
                    slot: usize::MAX,
                };
                hovered = Some((target, opening, (t, y), plane, true));
            }
        }
    }
    if edit.drag.is_none() && !edit.outlines.iter().any(|(_, m)| *m == Mark::Picked) {
        outline_picked(&mut edit, &walls);
    }

    if pressed {
        match hovered {
            Some((target, opening, grab, plane, false)) => {
                commit(&mut edit, &walls, &mut history, "Edit opening");
                if let Ok((.., wall, frame)) = walls.get(target.entity) {
                    edit.picked = Some(target);
                    edit.note = None;
                    edit.drag = Some(Drag {
                        target,
                        before: *wall,
                        start: opening,
                        grab,
                        plane,
                        label: "Move opening",
                        fits: fits_in(frame, &wall.openings),
                    });
                }
            }
            Some((target, opening, grab, plane, true)) => {
                commit(&mut edit, &walls, &mut history, "Edit opening");
                if let Ok((_, _, mut wall, frame)) = walls.get_mut(target.entity) {
                    let before = *wall;
                    let mut added = wall.openings;
                    if let Some(slot) = added.add(opening) {
                        wall.openings = added;
                        let target = OpeningRef { slot, ..target };
                        edit.picked = Some(target);
                        edit.note = None;
                        edit.drag = Some(Drag {
                            target,
                            before,
                            start: wall.openings.0[slot],
                            grab,
                            plane,
                            label: "Add opening",
                            fits: fits_in(frame, &added),
                        });
                    }
                }
            }
            None => {
                if over.is_none() {
                    commit(&mut edit, &walls, &mut history, "Edit opening");
                    edit.picked = None;
                }
            }
        }
    }
}

/// Outlines of the picked row.
fn outline_picked(edit: &mut OpeningEdit, walls: &Query<WallItem>) {
    let Some(picked) = edit.picked else {
        return;
    };
    let Ok((.., Some(frame))) = walls.get(picked.entity) else {
        return;
    };
    for c in frame.cuts.iter().filter(|c| c.slot == picked.slot) {
        edit.outlines
            .push((openings::world_outline(&frame.frame, c), Mark::Picked));
    }
}

fn draw_outlines(edit: Res<OpeningEdit>, tool: Res<EditorTool>, mut gizmos: Gizmos<OpeningGizmos>) {
    if *tool != EditorTool::Opening {
        return;
    }
    for (points, mark) in &edit.outlines {
        if points.len() < 2 {
            continue;
        }
        let color = match mark {
            Mark::Picked => Color::srgb(1.0, 0.62, 0.2),
            Mark::Hover => Color::srgb(1.0, 0.85, 0.35),
            Mark::New => Color::srgb(0.62, 0.8, 1.0),
            Mark::Blocked => Color::srgb(1.0, 0.45, 0.38),
        };
        gizmos.linestrip(points.iter().copied().chain(points.first().copied()), color);
    }
}

#[cfg(test)]
mod tests {
    use super::super::{WallAssets, WallEdit, WallLines, WallRebuilds, rebuild_walls};
    use super::*;
    use bevy::camera::{
        CameraProjection, ComputedCameraValues, RenderTargetInfo, primitives::MeshAabb as _,
        visibility::ViewVisibility,
    };

    /// Pointing at a wall cuts it for the eye only: the wall's data stays,
    /// the hole does not flicker while the pointer is over it, and it closes
    /// when the pointer leaves.
    #[test]
    fn pointing_shows_the_hole_without_cutting_the_wall() {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .init_resource::<ButtonInput<MouseButton>>()
            .init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<EguiWantsInput>()
            .init_resource::<Ghosts>()
            .init_resource::<Snapping>()
            .init_resource::<History>()
            .init_resource::<OpeningEdit>()
            .init_resource::<openings::HolePreview>()
            .init_resource::<openings::SillLock>()
            .init_resource::<WallLines>()
            .init_resource::<WallRebuilds>()
            .init_resource::<WallEdit>()
            .init_resource::<Assets<Mesh>>()
            .init_resource::<Assets<StandardMaterial>>()
            .init_resource::<Assets<bevy::mesh::skinning::SkinnedMeshInverseBindposes>>()
            .insert_resource(WallAssets {
                pane: default(),
                material: default(),
                detail: default(),
            })
            .insert_resource(EditorTool::Opening)
            .insert_resource(ViewportRegion(Some(URect::new(0, 0, 800, 600))))
            .add_message::<HistoryRequest>()
            .add_message::<bevy::window::WindowEvent>()
            .add_systems(Update, opening_tool)
            .add_systems(PostUpdate, rebuild_walls);
        let mut window = Window {
            resolution: (800, 600).into(),
            ..default()
        };
        window.set_cursor_position(Some(Vec2::new(400., 300.)));
        app.world_mut().spawn((window, PrimaryWindow));
        let view = Transform::from_xyz(4., 1.6, 8.).looking_at(Vec3::new(4., 1.6, 0.), Vec3::Y);
        app.world_mut().spawn((
            Camera {
                computed: ComputedCameraValues {
                    clip_from_view: PerspectiveProjection {
                        aspect_ratio: 4. / 3.,
                        ..default()
                    }
                    .get_clip_from_view(),
                    target_info: Some(RenderTargetInfo {
                        physical_size: UVec2::new(800, 600),
                        scale_factor: 1.,
                    }),
                    ..default()
                },
                ..default()
            },
            GlobalTransform::from(view),
            ViewportCamera,
        ));
        let wall = Wall {
            level: 0,
            start: Vec2::ZERO,
            end: Vec2::X * 8.,
            thickness: 0.25,
            height: 3.,
            elevation: 0.,
            ..default()
        };
        let entity = app
            .world_mut()
            .spawn((ObjectId(1), wall, Transform::default()))
            .id();
        let step = |app: &mut App| {
            app.world_mut().resource_mut::<Ghosts>().forget();
            app.update();
            let w = app.world_mut();
            let mesh = w.get::<Mesh3d>(entity).unwrap().0.clone();
            let bounds = w.resource::<Assets<Mesh>>().get(&mesh).unwrap();
            let bounds = bounds.get_aabb().unwrap();
            w.entity_mut(entity).insert((
                bounds,
                InheritedVisibility::VISIBLE,
                ViewVisibility::VISIBLE,
            ));
        };
        let holes = |app: &App| {
            let frame = app.world().get::<OpeningFrame>(entity).unwrap();
            frame.cuts.len()
        };
        let data = |app: &App| *app.world().get::<Wall>(entity).unwrap();
        step(&mut app);
        assert_eq!(holes(&app), 0);
        for _ in 0..4 {
            step(&mut app);
            assert_eq!(
                holes(&app),
                1,
                "{:?}",
                app.world().resource::<OpeningEdit>().readout
            );
            let ghosts = app.world().resource::<Ghosts>();
            assert_eq!(ghosts.shown("opening"), Some((Fit::Ready, 1)));
            assert_eq!(data(&app), wall);
        }
        // Too tall for the wall: told why, and no hole.
        app.world_mut()
            .resource_mut::<OpeningEdit>()
            .template
            .height = 9.;
        for _ in 0..3 {
            step(&mut app);
        }
        assert_eq!(holes(&app), 0);
        let ghosts = app.world().resource::<Ghosts>();
        assert_eq!(ghosts.shown("opening"), Some((Fit::Blocked, 1)));
        let words = app.world().resource::<OpeningEdit>().readout.clone();
        assert!(words.unwrap().contains("Taller than this wall"));
        app.world_mut()
            .resource_mut::<OpeningEdit>()
            .template
            .height = 1.4;
        step(&mut app);
        assert_eq!(holes(&app), 1);
        // Away from the wall it closes again.
        app.world_mut()
            .query::<&mut Window>()
            .single_mut(app.world_mut())
            .unwrap()
            .set_cursor_position(Some(Vec2::new(5., 5.)));
        step(&mut app);
        step(&mut app);
        assert_eq!(holes(&app), 0);
        assert_eq!(data(&app), wall);
    }
}
