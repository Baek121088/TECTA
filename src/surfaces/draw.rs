//! Rectangle placement at wall-head height, with optional attachment to
//! an existing building. Both preview and commit use the Surface builder.
use super::{
    Profile, Room, Rooms, Shape, Surface,
    form::{self, Covering, Form},
    generate, inspector, trim,
};
use crate::{
    camera::{ViewportCamera, ViewportRegion},
    ghost::{Fit, GhostStage, Ghosts, Piece},
    history::{Change, History, HistoryRequest, ObjectSnapshot, Transaction},
    levels::{Level, Levels},
    scene::{ObjectId, ObjectIds},
    snapping::{self, Snapping},
    walls::{EditorTool, WallInputSystems, plan_hit, plan_to_world},
};
use bevy::{
    prelude::*,
    window::{PrimaryWindow, WindowEvent},
};
use bevy_egui::{egui, input::EguiWantsInput};

pub(crate) const SHAPES: [Shape; 8] = [
    Shape::Auto,
    Shape::Flat,
    Shape::Shed,
    Shape::Gable,
    Shape::Hip,
    Shape::Mansard,
    Shape::Dome,
    Shape::Spire,
];

pub(crate) fn roof_profile() -> Profile {
    Profile {
        shape: Shape::Auto,
        trim: trim::Trim {
            fascia: true,
            ridge: true,
            gutters: true,
        },
        pitch: 35.,
        overhang: 0.35,
        ..default()
    }
}

pub(crate) fn roof_form() -> Form {
    Form::new(Covering::Slate)
}

/// A mansard is steep where other roofs are not, so a change of shape takes
/// on a slope that suits it.
pub(crate) fn retune(profile: &mut Profile, before: Shape) {
    if profile.shape != before {
        if profile.shape == Shape::Mansard && profile.pitch < 55. {
            profile.pitch = 68.;
        } else if before == Shape::Mansard && profile.pitch > 55. {
            profile.pitch = 35.;
        }
    }
}

/// What a built-up roof is covered with and how it ends.
pub(super) fn form_fields(ui: &mut egui::Ui, form: &mut Form, shape: Shape) {
    if !form.layered {
        ui.add_space(6.);
        if ui
            .button("Rebuild with tiles and boards")
            .on_hover_text("Turns this plain solid into a built-up roof: covering, eaves, boards, caps, gutters and gable walls")
            .clicked()
        {
            form.layered = true;
            if form.covering == Covering::Smooth {
                form.covering = Covering::Slate;
            }
        }
        return;
    }
    inspector::heading(ui, "Covering");
    ui.horizontal_wrapped(|ui| {
        for covering in Covering::ALL {
            ui.selectable_value(&mut form.covering, covering, covering.label());
        }
    });
    if shape == Shape::Shed {
        return;
    }
    inspector::heading(ui, "Ends");
    ui.horizontal(|ui| {
        if shape == Shape::Gable {
            ui.weak("Gables");
        } else {
            let before = form.gabled;
            ui.selectable_value(&mut form.gabled, false, "Sloped");
            ui.selectable_value(&mut form.gabled, true, "Gables");
            if form.gabled != before {
                form.ends.clear();
            }
        }
        if !form.ends.is_empty() && ui.button("Reset changed ends").clicked() {
            form.ends.clear();
        }
    });
    ui.weak("Click a label at an end of the roof to change just that end.");
}

/// The building the pointer is on: the topmost storey standing over most of
/// the one that is hit.
pub(super) fn building_at(rooms: &[Room], ray: Ray3d) -> Option<&Room> {
    let shells: Vec<(&Room, &Vec<Vec2>, f32)> = rooms
        .iter()
        .filter_map(|r| {
            let lid = r.lid.as_ref()?;
            Some((r, lid, super::geometry::signed_area(lid).abs()))
        })
        .collect();
    let enter = |room: &Room, lid: &[Vec2]| {
        let mut nearest = f32::INFINITY;
        let dir = ray.direction.as_vec3();
        for y in [room.top, room.base] {
            let t = (y - ray.origin.y) / dir.y;
            let p = ray.origin + dir * t;
            if t > 0. && t < nearest && super::holes::contains(lid, p.xz()) {
                nearest = t;
            }
        }
        for (a, b) in lid.iter().zip(lid.iter().cycle().skip(1)) {
            let (e, d) = (*b - *a, dir.xz());
            let det = d.perp_dot(e);
            if det.abs() < 1e-9 {
                continue;
            }
            let from = *a - ray.origin.xz();
            let (t, u) = (from.perp_dot(e) / det, from.perp_dot(d) / det);
            let y = ray.origin.y + dir.y * t;
            if t > 0. && t < nearest && (0. ..=1.).contains(&u) && y > room.base && y < room.top {
                nearest = t;
            }
        }
        nearest
    };
    let mut found = shells
        .iter()
        .map(|s| (enter(s.0, s.1), s))
        .filter(|(t, _)| t.is_finite())
        .min_by(|a, b| a.0.total_cmp(&b.0))?
        .1;
    for _ in 0..shells.len() {
        let above = shells
            .iter()
            .filter(|(room, lid, area)| {
                (room.base - found.0.top).abs() < 0.8
                    && room.top > found.0.top + 0.1
                    && *area > found.2 * 0.5
                    && super::dome::centroid(lid)
                        .is_some_and(|(c, _)| super::holes::contains(found.1, c))
            })
            .max_by(|a, b| a.2.total_cmp(&b.2));
        match above {
            Some(next) => found = next,
            None => break,
        }
    }
    Some(found.0)
}

pub(super) fn plugin(app: &mut App) {
    app.init_resource::<RoofDraw>()
        .add_systems(Update, draw.in_set(WallInputSystems))
        .add_systems(
            PostUpdate,
            show_ghost.after(super::rebuild).before(GhostStage),
        );
}

/// The roof a click would build. It is generated as a real one, kept out of
/// sight, and shown as a preview.
#[derive(Component)]
struct RoofGhost;

fn show_ghost(
    ghost: Query<(&Mesh3d, Option<&Children>), With<RoofGhost>>,
    parts: Query<&Mesh3d, Without<RoofGhost>>,
    mut ghosts: ResMut<Ghosts>,
) {
    for (mesh, children) in &ghost {
        let shapes = std::iter::once(mesh)
            .chain(
                children
                    .into_iter()
                    .flatten()
                    .filter_map(|c| parts.get(*c).ok()),
            )
            .map(|m| Piece::Shared(m.0.clone(), Transform::default()))
            .collect();
        ghosts.show("roof", Fit::Ready, shapes);
    }
}

#[derive(Resource)]
pub(crate) struct RoofDraw {
    profile: Profile,
    form: Form,
    thickness: f32,
    offset: f32,
    link: bool,
    on_top: bool,
    anchor: Option<(u64, Vec2)>,
    /// Where the pointer went down, until it has moved far enough to drag.
    press: Option<Vec2>,
    pub status: String,
}

impl Default for RoofDraw {
    fn default() -> Self {
        Self {
            profile: roof_profile(),
            form: roof_form(),
            thickness: 0.15,
            offset: 0.,
            link: true,
            on_top: false,
            anchor: None,
            press: None,
            status: "Roof".into(),
        }
    }
}

impl RoofDraw {
    pub fn fields(&mut self, ui: &mut egui::Ui) {
        ui.label("Click a building to put a roof on it.");
        ui.weak("Or drag from corner to corner where there are no walls.");
        ui.horizontal(|ui| {
            ui.label("Drag on");
            ui.selectable_value(&mut self.on_top, false, "Floor");
            ui.selectable_value(&mut self.on_top, true, "Wall tops");
        });
        let before = self.profile.shape;
        inspector::profiles(ui, &SHAPES, &mut self.profile.shape);
        retune(&mut self.profile, before);
        if form::builds(self.profile.shape) {
            form_fields(ui, &mut self.form, self.profile.shape);
        }
        let p = &mut self.profile;
        inspector::heading(ui, "Dimensions");
        egui::Grid::new("draw_roof_fields")
            .num_columns(2)
            .min_col_width(118.)
            .show(ui, |ui| {
                let mut field = |label: &str, value: &mut f32, lo: f32, hi: f32, suffix: &str| {
                    ui.label(label);
                    ui.add(
                        egui::DragValue::new(value)
                            .range(lo..=hi)
                            .speed(if suffix == "°" { 0.5 } else { 0.01 })
                            .suffix(suffix),
                    );
                    ui.end_row();
                };
                field("Extra height", &mut self.offset, -100., 100., " m");
                field("Overhang", &mut p.overhang, 0., 10., " m");
                field("Thickness", &mut self.thickness, 0.01, 10., " m");
                if p.shape.is_dome() {
                    field("Rise", &mut p.rise, 0.01, 100., " m");
                } else if p.shape != Shape::Flat {
                    field("Pitch", &mut p.pitch, 1., 85., "°");
                }
                if p.shape == Shape::Shed {
                    field("Rotation", &mut p.turn, -180., 180., "°");
                }
            });
        crate::workspace::chrome::checkbox(ui, &mut self.link,"Fit to matching wall outline").on_hover_text("Drag across opposite corners of a closed building to follow its walls and ceiling. Hold Ctrl to draw freely.");
        if !p.shape.is_dome() {
            inspector::heading(ui, "Trim");
            crate::workspace::chrome::checkbox(ui, &mut p.trim.fascia, "Fascia and rake boards");
            if p.shape != Shape::Flat {
                crate::workspace::chrome::checkbox(ui, &mut p.trim.ridge, "Ridge and hip caps");
            }
            crate::workspace::chrome::checkbox(ui, &mut p.trim.gutters, "Gutters");
        }
    }

    /// The roof over a building.
    fn over(&self, room: &Room) -> Surface {
        let mut profile = self.profile;
        // A dome or spire nobody has sized yet stands as high as suits it.
        if profile.shape.is_dome()
            && profile.rise == Profile::default().rise
            && let Some(rise) = room
                .lid
                .as_deref()
                .and_then(|p| super::dome::natural_rise(profile.shape, p))
        {
            profile.rise = rise;
        }
        Surface {
            level: room.level,
            source: room.source.clone(),
            polygon: vec![],
            ceiling: true,
            roof: true,
            profile,
            thickness: self.thickness,
            elevation: self.offset,
            parts: default(),
            form: self.form.clone(),
            holes: vec![],
        }
    }

    pub(super) fn surface(
        &self,
        level: &Level,
        rooms: &Rooms,
        a: Vec2,
        b: Vec2,
        free: bool,
    ) -> Option<Surface> {
        let (lo, hi) = (a.min(b), a.max(b));
        if (hi - lo).min_element() < 0.1 {
            return None;
        }
        let mut s = Surface {
            level: level.id,
            source: vec![],
            polygon: vec![lo, Vec2::new(hi.x, lo.y), hi, Vec2::new(lo.x, hi.y)],
            ceiling: true,
            roof: true,
            profile: self.profile,
            thickness: self.thickness,
            elevation: level.elevation + level.height + self.offset,
            parts: default(),
            form: self.form.clone(),
            holes: vec![],
        };
        if self.link && !free {
            let linked = rooms
                .1
                .iter()
                .filter(|r| r.level == level.id)
                .filter_map(|r| {
                    let points = r.lid.as_ref()?;
                    let min = points.iter().copied().reduce(Vec2::min)?;
                    let max = points.iter().copied().reduce(Vec2::max)?;
                    let error = lo.distance(min).max(hi.distance(max));
                    (error <= 0.20).then_some((error, r))
                })
                .min_by(|x, y| x.0.total_cmp(&y.0));
            if let Some((_, room)) = linked {
                s.source.clone_from(&room.source);
                s.polygon.clear();
                s.elevation = self.offset;
            }
        }
        Some(s)
    }
}

type RoofPointer<'w, 's> = (
    Single<'w, 's, (Entity, &'static Window), With<PrimaryWindow>>,
    MessageReader<'w, 's, WindowEvent>,
    Local<'s, Option<Vec2>>,
);
type RoofGhosts<'w, 's> =
    Query<'w, 's, (Entity, &'static mut Surface), (With<RoofGhost>, Without<ObjectId>)>;

/// The storeys above the active one may be hidden: goes to the roof's.
fn show(levels: &mut Levels, id: u64) {
    if levels.active != id
        && let Some(row) = levels.rows.iter_mut().find(|r| r.id == id)
    {
        row.visible = true;
        levels.active = id;
    }
}

#[allow(clippy::too_many_arguments)]
fn draw(
    mut commands: Commands,
    mut tool: ResMut<EditorTool>,
    mut state: ResMut<RoofDraw>,
    (mut levels, rooms, snapping): (ResMut<Levels>, Res<Rooms>, Res<Snapping>),
    (mut ids, mut history, mut requests): (
        ResMut<ObjectIds>,
        ResMut<History>,
        MessageReader<HistoryRequest>,
    ),
    (mouse, keys, input): (
        Res<ButtonInput<MouseButton>>,
        Res<ButtonInput<KeyCode>>,
        Res<EguiWantsInput>,
    ),
    (window, mut events, mut position): RoofPointer,
    camera: Single<(&Camera, &GlobalTransform), With<ViewportCamera>>,
    region: Res<ViewportRegion>,
    (existing, mut select): (
        Query<(Entity, &Surface), With<ObjectId>>,
        MessageWriter<crate::selection::SelectRequest>,
    ),
    mut ghosts: RoofGhosts,
    (mut guides, mut previews): (Gizmos, ResMut<Ghosts>),
) {
    let (id, win) = *window;
    let buttons = crate::selection::pointer_buttons(id, &mut position, events.read());
    let undo = requests.read().count() > 0;
    let active = *tool == EditorTool::Roof;
    if !active && state.anchor.is_none() && ghosts.is_empty() {
        return;
    }
    let level = levels.current();
    let escape = keys.just_pressed(KeyCode::Escape) && !input.wants_any_keyboard_input();
    let reset = !active
        || escape
        || undo
        || !win.focused
        || state.anchor.is_some_and(|(id, _)| id != level.id)
        || mouse.any_pressed([MouseButton::Right, MouseButton::Middle]);
    let mut draft = None;
    let mut commit = None;
    let mut turn_to = None;
    if reset {
        if active && escape && state.anchor.is_none() {
            *tool = EditorTool::Select;
        }
        state.anchor = None;
        state.press = None;
        state.status = "Roof".into();
    } else {
        let free = snapping::bypass_held(&keys);
        let y = level.elevation + level.height + state.offset;
        let plane = if state.on_top { y } else { level.elevation };
        let snap_corners = state.link && !free;
        let (cam, transform) = *camera;
        let hit = |cursor: Vec2| {
            if !region.0?.as_rect().contains(cursor * win.scale_factor())
                || input.wants_any_pointer_input()
            {
                return None;
            }
            if snap_corners {
                let mut closest = 12.0_f32;
                let mut snap = None;
                for room in rooms.1.iter().filter(|room| room.level == level.id) {
                    for &p in room.lid.iter().flatten() {
                        for height in [room.top, room.base] {
                            if let Ok(projected) =
                                cam.world_to_viewport(transform, plan_to_world(p, height))
                            {
                                let distance = cursor.distance(projected);
                                if distance < closest {
                                    closest = distance;
                                    snap = Some(p);
                                }
                            }
                        }
                    }
                }
                if snap.is_some() {
                    return snap;
                }
            }
            let raw = plan_hit(cam.viewport_to_world(transform, cursor).ok()?, plane)?;
            if free {
                return Some(raw);
            }
            if let Some(step) = snapping.translate_step() {
                Some(Vec2::new(
                    snapping::snap(raw.x, step),
                    snapping::snap(raw.y, step),
                ))
            } else {
                Some(raw)
            }
        };
        let pointer = buttons.release.or(win.cursor_position());
        let cursor = pointer.and_then(hit);
        if mouse.just_pressed(MouseButton::Left) {
            state.press = buttons.press.or(win.cursor_position());
        }
        // Until the press has moved it is a click on a building.
        if let (Some(from), Some(to)) = (state.press, pointer)
            && from.distance(to) > 6.
        {
            state.press = None;
            if let Some(start) = hit(from) {
                state.anchor = Some((level.id, start));
                state.status = "Roof".into();
            }
        }
        if state.anchor.is_none() {
            let target = pointer
                .filter(|p| {
                    region
                        .0
                        .is_some_and(|r| r.as_rect().contains(*p * win.scale_factor()))
                        && !input.wants_any_pointer_input()
                        && !free
                })
                .and_then(|p| cam.viewport_to_world(transform, p).ok())
                .and_then(|ray| building_at(&rooms.1, ray));
            let roofed = target.and_then(|room| {
                existing
                    .iter()
                    .find(|(_, r)| r.roof && r.level == room.level && r.source == room.source)
            });
            if let Some(room) = target {
                if roofed.is_some() {
                    state.status = "Click to edit this roof".into();
                } else {
                    state.status = "Click to put a roof on this building".into();
                    draft = Some(state.over(room));
                }
            } else {
                state.status = "Roof".into();
            }
            if !mouse.pressed(MouseButton::Left) && state.press.take().is_some() {
                if let Some((entity, roof)) = roofed {
                    turn_to = Some(roof.level);
                    select.write(crate::selection::SelectRequest {
                        target: Some(entity),
                        toggle: false,
                    });
                    *tool = EditorTool::Select;
                    draft = None;
                } else if let Some(s) = draft.take() {
                    commit = Some(s);
                }
            }
        }
        if let Some(mut end) = cursor {
            if let Some((_, start)) = state.anchor {
                if keys.any_pressed([KeyCode::ShiftLeft, KeyCode::ShiftRight]) {
                    let delta = end - start;
                    let size = delta.abs().max_element();
                    end = start + Vec2::new(size.copysign(delta.x), size.copysign(delta.y));
                }
                let size = (end - start).abs();
                let corners = [
                    start,
                    Vec2::new(start.x, end.y),
                    end,
                    Vec2::new(end.x, start.y),
                ];
                for (a, b) in corners.iter().zip(corners.iter().cycle().skip(1)) {
                    guides.line(
                        plan_to_world(*a, plane),
                        plan_to_world(*b, plane),
                        Color::WHITE,
                    );
                    if plane != y {
                        guides.line(
                            plan_to_world(*a, plane),
                            plan_to_world(*a, y),
                            Color::srgba(1., 1., 1., 0.4),
                        );
                    }
                }
                draft = state.surface(level, &rooms, start, end, free);
                state.status = format!("{:.2} × {:.2} m", size.x, size.y);
                if draft.as_ref().is_some_and(|s| !s.source.is_empty()) {
                    state.status.push_str(" · Linked");
                }
            }
            let p = plan_to_world(end, plane);
            for axis in [Vec3::X, Vec3::Z] {
                guides.line(p - axis * 0.12, p + axis * 0.12, Color::WHITE);
            }
        }
        if !mouse.pressed(MouseButton::Left) && state.anchor.take().is_some() {
            commit = draft.take();
            if commit.is_none() {
                state.status = "Drag a larger rectangle in the view".into();
            }
        }
    }
    if let Some(level) = turn_to {
        show(&mut levels, level);
    }
    if let Some(s) = commit {
        if !s.source.is_empty()
            && existing
                .iter()
                .any(|(_, r)| r.roof && r.level == s.level && r.source == s.source)
        {
            state.status = "This building already has a roof".into();
        } else if let Err(error) = generate(&s, &rooms, existing.iter().map(|(_, s)| s)) {
            state.status = error.into();
        } else {
            show(&mut levels, s.level);
            previews.settle("roof");
            let id = ids.next();
            let name = Name::new(format!("Roof {}", id.0));
            let entity = commands
                .spawn((id, name.clone(), s.clone(), Transform::default()))
                .id();
            history.record(Transaction::new(
                "Draw roof",
                vec![Change::Create(vec![ObjectSnapshot {
                    id,
                    name: Some(name),
                    surface: Some(s),
                    ..default()
                }])],
            ));
            // Its handles come with the selection.
            select.write(crate::selection::SelectRequest {
                target: Some(entity),
                toggle: false,
            });
            *tool = EditorTool::Select;
        }
    }
    match (ghosts.iter_mut().next(), draft) {
        (Some((entity, _)), None) => {
            commands.entity(entity).despawn();
        }
        (Some((_, mut s)), Some(next)) => {
            s.set_if_neq(next);
        }
        (None, Some(next)) => {
            commands.spawn((RoofGhost, next, Transform::default(), Visibility::Hidden));
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::camera::{CameraProjection, ComputedCameraValues, RenderTargetInfo};
    use bevy::input::{ButtonState, mouse::MouseButtonInput};

    /// Hovering shows the roof, a click keeps it, and a second click on the
    /// same building picks that roof instead of adding another.
    #[test]
    fn a_click_roofs_a_building_once() {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .init_resource::<ButtonInput<MouseButton>>()
            .init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<Ghosts>()
            .init_resource::<EguiWantsInput>()
            .init_resource::<Levels>()
            .init_resource::<Snapping>()
            .init_resource::<ObjectIds>()
            .init_resource::<History>()
            .init_resource::<RoofDraw>()
            .insert_resource(EditorTool::Roof)
            .insert_resource(ViewportRegion(Some(URect::new(0, 0, 800, 600))))
            .add_message::<HistoryRequest>()
            .add_message::<crate::selection::SelectRequest>()
            .add_message::<WindowEvent>()
            .add_plugins(AssetPlugin::default())
            .init_asset::<Mesh>()
            .init_asset::<bevy::mesh::skinning::SkinnedMeshInverseBindposes>()
            .add_plugins(bevy::gizmos::GizmoPlugin)
            .add_systems(Update, draw);
        let level = app.world().resource::<Levels>().active;
        let lid = vec![
            Vec2::ZERO,
            Vec2::new(8., 0.),
            Vec2::new(8., 6.),
            Vec2::new(0., 6.),
        ];
        app.insert_resource(Rooms(
            vec![],
            vec![Room {
                shell: vec![],
                perimeter: vec![],
                lid: Some(lid.clone()),
                level,
                source: vec![ObjectId(1)],
                polygon: lid,
                base: 0.,
                top: 3.,
            }],
        ));
        let mut window = Window {
            resolution: (800, 600).into(),
            focused: true,
            ..default()
        };
        window.set_cursor_position(Some(Vec2::new(400., 300.)));
        let window = app.world_mut().spawn((window, PrimaryWindow)).id();
        let view = Transform::from_xyz(4., 8., 20.).looking_at(Vec3::new(4., 1.5, 6.), Vec3::Y);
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
        let count = |app: &mut App| {
            let w = app.world_mut();
            let ghosts = w.query::<&RoofGhost>().iter(w).count();
            let roofs = w.query::<(&Surface, &ObjectId)>().iter(w).count();
            (ghosts, roofs)
        };
        app.update();
        assert_eq!(count(&mut app), (1, 0));
        let click = |app: &mut App| {
            for state in [ButtonState::Pressed, ButtonState::Released] {
                let w = app.world_mut();
                let mut mouse = w.resource_mut::<ButtonInput<MouseButton>>();
                mouse.clear();
                match state {
                    ButtonState::Pressed => mouse.press(MouseButton::Left),
                    ButtonState::Released => mouse.release(MouseButton::Left),
                }
                w.write_message(WindowEvent::MouseButtonInput(MouseButtonInput {
                    button: MouseButton::Left,
                    state,
                    window,
                }));
                app.update();
            }
        };
        click(&mut app);
        app.update();
        assert_eq!(count(&mut app), (0, 1));
        assert!(*app.world().resource::<EditorTool>() == EditorTool::Select);
        app.insert_resource(EditorTool::Roof);
        app.update();
        assert_eq!(count(&mut app), (0, 1));
        click(&mut app);
        assert_eq!(count(&mut app), (0, 1));
        assert!(*app.world().resource::<EditorTool>() == EditorTool::Select);
    }
}
