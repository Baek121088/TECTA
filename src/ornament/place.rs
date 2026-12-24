//! Where ornaments go. One held over the scene, from the asset library or
//! once it is placed, finds what it belongs on by itself: a cornice a wall,
//! a chimney a roof, a vault the ceiling. It meets the wall's top, the
//! middle of windows and others of its kind, and Ctrl lets it go anywhere.

use std::collections::HashSet;
use std::f32::consts::FRAC_PI_2;

use bevy::ecs::system::SystemParam;
use bevy::picking::mesh_picking::ray_cast::{MeshRayCast, MeshRayCastSettings};
use bevy::prelude::*;
use bevy_egui::input::EguiWantsInput;

use super::{Ornament, OrnamentKind};
use crate::camera::{ViewportCamera, ViewportRegion};
use crate::ghost::{Fit, Ghosts};
use crate::history::{self, Change, History, ObjectSnapshot, Transaction};
use crate::levels::Levels;
use crate::mass::Mass;
use crate::materials::{MaterialLibrary, MaterialSlots, SlotAssignment};
use crate::scene::{Ground, ObjectId, ObjectIds};
use crate::selection::{Selected, SelectionCounter};
use crate::snapping::{self, Snapping};
use crate::walls::fixtures::WallFixture;
use crate::walls::openings::OpeningFrame;
use crate::walls::{EditorTool, Face, Wall};

/// What a kind belongs on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Stand {
    /// A wall, at any height.
    Wall,
    /// The foot of a wall, on the floor.
    Foot,
    /// A roof, a floor or the top of a wall.
    Top,
    /// Under a storey's ceiling.
    Ceiling,
}

impl OrnamentKind {
    pub(crate) fn stand(self) -> Stand {
        match self {
            Self::Window
            | Self::Balcony
            | Self::FrenchWindow
            | Self::Cornice
            | Self::Console
            | Self::Garland
            | Self::Awning
            | Self::SignBand
            | Self::Clock => Stand::Wall,
            Self::Buttress | Self::ShopArch => Stand::Foot,
            Self::Spire | Self::Dome | Self::Dormer | Self::Chimney => Stand::Top,
            Self::Vault => Stand::Ceiling,
        }
    }

    /// Where it goes, in words.
    pub(crate) fn place(self) -> &'static str {
        match self.stand() {
            Stand::Wall => "a wall",
            Stand::Foot => "the foot of a wall",
            Stand::Top => "a roof, a floor or the top of a wall",
            Stand::Ceiling => "a room, under its ceiling",
        }
    }

    /// Height over the floor of one made by a script that gives none.
    pub(crate) fn lift(self) -> f32 {
        match self {
            Self::Window => 0.8,
            Self::Balcony => 3.0,
            Self::Cornice | Self::SignBand | Self::Awning => 2.4,
            Self::Console | Self::Garland => 2.0,
            Self::Clock => 3.5,
            _ => 0.0,
        }
    }
}

/// What a new one is made of: its main material and its second.
pub(crate) fn materials(kind: OrnamentKind, lib: &mut MaterialLibrary) -> MaterialSlots {
    let (first, second) = match kind {
        OrnamentKind::Dome => ("Slate", Some("Lead")),
        OrnamentKind::Awning => ("Oxblood", Some("Cream")),
        OrnamentKind::Balcony => ("Sawn Limestone", Some("Wrought Iron")),
        OrnamentKind::FrenchWindow | OrnamentKind::Dormer | OrnamentKind::ShopArch => {
            ("Sawn Limestone", Some("Dark Glass"))
        }
        // The rest colour their second parts themselves.
        _ => ("Sawn Limestone", None),
    };
    let mut slot = |name: &str| {
        lib.built_in(name)
            .map(|m| SlotAssignment::new(m.id, m.default_scale))
    };
    MaterialSlots {
        primary: slot(first),
        secondary: second.and_then(slot),
        ..default()
    }
}

/// The scene surface the pointer is over.
struct Under<'a> {
    point: Vec3,
    normal: Vec3,
    wall: Option<(&'a OpeningFrame, &'a Wall, Face, f32)>,
}

/// What a part may line up with, and how it is held.
struct Held<'a> {
    /// Heights of others of its kind.
    kin: &'a [f32],
    /// The floor below the pointer, and the storey's height.
    storey: (f32, f32),
    /// Snapping, unless it is off or bypassed.
    step: Option<f32>,
    /// From the pointer to the part's origin: along the wall and up, or in
    /// plan. `None` holds it by its middle.
    grab: Option<Vec2>,
    /// The turn of one that keeps it.
    keep: Option<Quat>,
    /// Where the camera is, in plan from the pointer, and quarter turns.
    facing: (Vec2, i32),
}

/// Where a part goes.
struct Seat {
    at: Transform,
    /// The part, bent to a round wall.
    part: Ornament,
    /// It meets something.
    met: bool,
}

/// How near something is met, in metres.
const NEAR: f32 = 0.12;

fn nearest(want: f32, of: impl IntoIterator<Item = f32>) -> Option<f32> {
    of.into_iter()
        .filter(|v| (v - want).abs() < NEAR)
        .min_by(|a, b| (a - want).abs().total_cmp(&(b - want).abs()))
}

fn facing(out: Vec2) -> Quat {
    Quat::from_rotation_y(out.x.atan2(out.y))
}

/// Lowest and highest point of a part over its origin.
fn reach(part: Ornament) -> (f32, f32) {
    part.build(0)
        .vertices
        .iter()
        .fold((f32::MAX, f32::MIN), |(lo, hi), p| {
            (lo.min(p.y), hi.max(p.y))
        })
}

fn seat(mut part: Ornament, size: (f32, f32), under: &Under, held: &Held) -> Option<Seat> {
    let kind = part.kind();
    let stand = kind.stand();
    let snap = |v: f32| held.step.map_or(v, |s| snapping::snap(v, s));
    let n = under.normal;
    let mut met = false;
    match stand {
        Stand::Wall | Stand::Foot => {
            // The point of the wall's face, its direction out and a line
            // along it.
            let grab = held
                .grab
                .unwrap_or(Vec2::new(0.0, -(size.0 + size.1) * 0.5));
            let (plan, out) = if let Some((frame, wall, face, t)) = under.wall {
                let mut t = t + grab.x;
                if held.step.is_some() {
                    let (a, b) = frame.frame.free;
                    let middles = frame.cuts.iter().filter_map(|c| {
                        let (lo, hi) = across(&c.outline)?;
                        Some((lo + hi) * 0.5)
                    });
                    match nearest(t, middles.chain([(a + b) * 0.5])) {
                        Some(at) => (t, met) = (at, true),
                        None => t = snap(t),
                    }
                }
                // It ends where the wall does, if it is short enough.
                let long = wall.length();
                let half = part.footprint().0.iter().fold(0.0f32, |m, p| m.max(p.x));
                let end = if held.step.is_some() && half * 2.0 <= long {
                    half
                } else {
                    0.02
                };
                let t = t.clamp(end, (long - end).max(end));
                let out = frame.frame.normal(face, t);
                // Tracery fills a hole, halfway into the wall.
                let plan = if kind == OrnamentKind::Window {
                    frame.frame.at(face, t, 0.0, wall.thickness * 0.5)?.xz()
                } else {
                    frame.frame.point(face, t)?
                };
                // A round wall bends what can bend, outside.
                let round = wall
                    .arc()
                    .map(|(centre, ..)| plan - centre)
                    .filter(|r| r.dot(Vec2::new(out.x, out.z)) > 0.0)
                    .map_or(0.0, |r| r.length().min(100.0));
                part.set("radius", round);
                (plan, Vec2::new(out.x, out.z))
            } else {
                let flat = Vec2::new(n.x, n.z).normalize_or_zero();
                if n.y.abs() > 0.45 || flat == Vec2::ZERO {
                    // On open ground a foot stands where it is held.
                    if stand == Stand::Wall || n.y < 0.45 {
                        return None;
                    }
                    let p = Vec2::new(snap(under.point.x), snap(under.point.z));
                    return Some(Seat {
                        at: Transform::from_xyz(p.x, under.point.y, p.y)
                            .with_rotation(held.keep.unwrap_or_else(|| quarter(held.facing))),
                        part,
                        met,
                    });
                }
                let along = Vec2::new(flat.y, -flat.x);
                let p = Vec2::new(under.point.x, under.point.z);
                let at = snap(p.dot(along) + grab.x);
                part.set("radius", 0.0);
                (flat * p.dot(flat) + along * at, flat)
            };
            let (floor, _) = held.storey;
            let y = if stand == Stand::Foot {
                under.wall.map_or(floor, |(f, ..)| f.frame.lo)
            } else {
                let want = under.point.y + grab.y;
                let mut levels = vec![floor];
                levels.extend(held.kin);
                if let Some((frame, wall, ..)) = under.wall {
                    // Its top meets the wall's, its foot a window's head or
                    // sill.
                    levels.push(frame.frame.lo + wall.height - size.1);
                    for c in &frame.cuts {
                        let top = c.outline.iter().fold(c.bottom, |m, p| m.max(p.y));
                        levels.extend([top - size.0.min(0.0), c.bottom]);
                    }
                }
                match nearest(want, levels).filter(|_| held.step.is_some()) {
                    Some(y) => {
                        met = true;
                        y
                    }
                    None => floor + snap(want - floor),
                }
            };
            Some(Seat {
                at: Transform::from_xyz(plan.x, y, plan.y).with_rotation(facing(out)),
                part,
                met,
            })
        }
        Stand::Top => {
            let grab = held.grab.unwrap_or_default();
            // A wall carries it on its top.
            if let Some((frame, wall, face, t)) = under.wall {
                let t = snap(t).clamp(0.02, (wall.length() - 0.02).max(0.02));
                let top = frame.frame.lo + wall.height;
                let at = frame.frame.at(face, t, top, wall.thickness * 0.5)?;
                let out = frame.frame.normal(face, t);
                return Some(Seat {
                    at: Transform::from_translation(at)
                        .with_rotation(held.keep.unwrap_or(facing(Vec2::new(out.x, out.z)))),
                    part,
                    met: true,
                });
            }
            if n.y < 0.2 {
                return None;
            }
            let down = Vec2::new(n.x, n.z) / n.y;
            let slope = down.length();
            let mut p = Vec2::new(under.point.x, under.point.z) + grab;
            let height =
                |p: Vec2| under.point.y - (p - Vec2::new(under.point.x, under.point.z)).dot(down);
            if slope < 0.02 {
                p = Vec2::new(snap(p.x), snap(p.y));
                return Some(Seat {
                    at: Transform::from_xyz(p.x, height(p), p.y)
                        .with_rotation(held.keep.unwrap_or_else(|| quarter(held.facing))),
                    part,
                    met,
                });
            }
            let turn = held.keep.unwrap_or_else(|| {
                facing(down) * Quat::from_rotation_y(FRAC_PI_2 * held.facing.1 as f32)
            });
            // A dormer's front foot is on the tiles; the others go down as
            // far as their lowest corner needs.
            let sink = if kind == OrnamentKind::Dormer {
                0.05
            } else {
                let (outline, _) = part.footprint();
                let low = outline.iter().fold(0.0f32, |m, q| {
                    let q = turn * Vec3::new(q.x, 0.0, q.y);
                    m.max(Vec2::new(q.x, q.z).dot(down))
                });
                low + 0.03
            };
            // Level with others of its kind along the roof.
            if held.step.is_some()
                && let Some(y) = nearest(height(p) - sink, held.kin.iter().copied())
            {
                p += down * ((height(p) - sink - y) / (slope * slope));
                met = true;
            }
            Some(Seat {
                at: Transform::from_xyz(p.x, height(p) - sink, p.y).with_rotation(turn),
                part,
                met,
            })
        }
        Stand::Ceiling => {
            let (floor, tall) = held.storey;
            let p = Vec2::new(under.point.x, under.point.z) + held.grab.unwrap_or_default();
            let p = Vec2::new(snap(p.x), snap(p.y));
            let y = (floor + tall - size.1).max(floor);
            Some(Seat {
                at: Transform::from_xyz(p.x, y, p.y).with_rotation(
                    held.keep
                        .unwrap_or_else(|| quarter((Vec2::Y, held.facing.1))),
                ),
                part,
                met: true,
            })
        }
    }
}

/// The least and greatest place along the wall of an outline.
fn across(outline: &[Vec2]) -> Option<(f32, f32)> {
    (!outline.is_empty()).then(|| {
        outline.iter().fold((f32::MAX, f32::MIN), |(lo, hi), p| {
            (lo.min(p.x), hi.max(p.x))
        })
    })
}

/// Its front to the camera, to the nearest quarter, and then turned.
fn quarter((to, turns): (Vec2, i32)) -> Quat {
    let angle = (to.x.atan2(to.y) / FRAC_PI_2).round() * FRAC_PI_2;
    Quat::from_rotation_y(angle + FRAC_PI_2 * turns as f32)
}

/// What is under a pointer.
#[derive(SystemParam)]
pub(crate) struct Scene<'w, 's> {
    ray_cast: MeshRayCast<'w, 's>,
    objects: Query<'w, 's, (), Or<(With<ObjectId>, With<Ground>)>>,
    parents: Query<'w, 's, &'static ChildOf>,
    drawn: Query<'w, 's, &'static InheritedVisibility>,
    walls: Query<'w, 's, (&'static ObjectId, &'static Wall, &'static OpeningFrame)>,
    fixtures: Query<'w, 's, &'static WallFixture>,
    levels: Res<'w, Levels>,
    snapping: Res<'w, Snapping>,
    keys: Res<'w, ButtonInput<KeyCode>>,
}

/// The ornaments in the scene: which they are, and how high those of one
/// kind stand.
#[derive(Default)]
struct Kin {
    all: HashSet<Entity>,
    heights: Vec<f32>,
}

impl Kin {
    fn of<'a>(
        kind: OrnamentKind,
        but: Option<Entity>,
        masses: impl Iterator<Item = (Entity, &'a Mass, f32)>,
    ) -> Self {
        let mut out = Self::default();
        for (entity, mass, y) in masses {
            let Some(part) = mass.ornament else { continue };
            out.all.insert(entity);
            if part.kind() == kind && Some(entity) != but {
                out.heights.push(y);
            }
        }
        out
    }
}

impl Scene<'_, '_> {
    /// Whose mesh `e` is.
    fn owner(&self, e: Entity) -> Option<Entity> {
        std::iter::once(e)
            .chain(self.parents.iter_ancestors(e))
            .find(|e| self.objects.contains(*e))
    }

    fn step(&self) -> Option<f32> {
        self.snapping
            .translate_step()
            .filter(|_| !snapping::bypass_held(&self.keys))
    }

    /// Finds the place under `ray` for a part. Ornaments are looked through.
    fn seek(
        &mut self,
        ray: Ray3d,
        part: Ornament,
        size: (f32, f32),
        kin: &Kin,
        grab: Option<Vec2>,
        keep: Option<Quat>,
        turns: i32,
    ) -> Option<(Seat, Vec3)> {
        let step = self.step();
        let level = self.levels.current();
        let (level, height) = (level.elevation, level.height);
        let hit = {
            let Self {
                ray_cast,
                objects,
                parents,
                drawn,
                ..
            } = self;
            let real = |e: Entity| {
                drawn.get(e).is_ok_and(|v| v.get())
                    && std::iter::once(e)
                        .chain(parents.iter_ancestors(e))
                        .find(|e| objects.contains(*e))
                        .is_some_and(|o| !kin.all.contains(&o))
            };
            let settings = MeshRayCastSettings::default()
                .with_filter(&real)
                .always_early_exit();
            ray_cast
                .cast_ray(ray, &settings)
                .first()
                .map(|(e, hit)| (*e, hit.point, hit.normal))
        };
        let (point, normal, wall) = match hit {
            Some((e, point, normal)) => {
                let owner = self.owner(e)?;
                // A window stands for the wall it is in.
                let host = self.fixtures.get(owner).ok().map(|f| f.host);
                let wall = match host {
                    Some(host) => self.walls.iter().find(|(id, ..)| **id == host),
                    None => self.walls.get(owner).ok(),
                };
                let wall = wall.and_then(|(_, wall, frame)| {
                    let (face, t, _) = frame.locate(point)?;
                    Some((frame, wall, face, t))
                });
                let normal = if normal.dot(*ray.direction) > 0.0 {
                    -normal
                } else {
                    normal
                };
                (point, normal, wall)
            }
            // The floor goes on where nothing is drawn.
            None => {
                let d = ray.intersect_plane(Vec3::Y * level, InfinitePlane3d::new(Vec3::Y))?;
                (ray.get_point(d), Vec3::Y, None)
            }
        };
        // The storey that was hit, or the one being worked on.
        let storey = self
            .levels
            .rows
            .iter()
            .filter(|l| l.elevation <= point.y + 0.05)
            .max_by(|a, b| a.elevation.total_cmp(&b.elevation))
            .map_or((level, height), |l| (l.elevation, l.height));
        let to = ray.origin - point;
        let held = Held {
            kin: &kin.heights,
            storey,
            step,
            grab,
            keep,
            facing: (Vec2::new(to.x, to.z), turns),
        };
        let under = Under {
            point,
            normal,
            wall,
        };
        Some((seat(part, size, &under, &held)?, point))
    }
}

/// An ornament held over the viewport, from the asset library. It says each
/// frame where the pointer is; [`carry`] shows it there and puts it down.
/// The second tells the rest that one is held.
#[derive(Resource, Default)]
pub(crate) struct Carried(pub Option<Carry>, pub bool);

#[derive(Clone, Copy)]
pub(crate) struct Carry {
    pub kind: OrnamentKind,
    pub pointer: Vec2,
    /// The button was let go here.
    pub dropped: bool,
}

fn words(part: &Ornament, seat: &Seat, floor: f32) -> String {
    let up = seat.at.translation.y - floor;
    if up.abs() < 0.005 {
        format!("{}  ·  on the floor", part.kind().label())
    } else {
        format!("{}  ·  {up:.2} m from the floor", part.kind().label())
    }
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub(crate) fn carry(
    mut carried: ResMut<Carried>,
    mut held: Local<Option<(OrnamentKind, (f32, f32), i32)>>,
    mut scene: Scene,
    camera: Single<(&Camera, &GlobalTransform), With<ViewportCamera>>,
    masses: Query<(Entity, &Mass, &GlobalTransform)>,
    mut ghosts: ResMut<Ghosts>,
    mut ids: ResMut<ObjectIds>,
    mut commands: Commands,
    mut history: ResMut<History>,
    mut counter: ResMut<SelectionCounter>,
    selected: Query<Entity, With<Selected>>,
    mut materials_of: ResMut<MaterialLibrary>,
) {
    let now = carried.0.take();
    carried.1 = now.is_some();
    let Some(now) = now else {
        *held = None;
        return;
    };
    let kind = now.kind;
    let (_, size, turns) = held.get_or_insert_with(|| (kind, reach(kind.part()), 0));
    if scene.keys.just_pressed(KeyCode::KeyR) {
        *turns += 1;
    }
    let (camera, view) = *camera;
    let kin = Kin::of(
        kind,
        None,
        masses.iter().map(|(e, m, t)| (e, m, t.translation().y)),
    );
    let found = camera
        .viewport_to_world(view, now.pointer)
        .ok()
        .and_then(|ray| scene.seek(ray, kind.part(), *size, &kin, None, None, *turns));
    let Some((seat, point)) = found else {
        ghosts.say(
            Fit::Blocked,
            format!("{} goes on {}", kind.label(), kind.place()),
        );
        return;
    };
    let part = seat.part;
    let floor = scene
        .levels
        .rows
        .iter()
        .map(|l| l.elevation)
        .filter(|y| *y <= point.y + 0.05)
        .fold(f32::MIN, f32::max);
    let floor = if floor > f32::MIN { floor } else { 0.0 };
    if !now.dropped {
        let fit = if seat.met { Fit::Snapped } else { Fit::Ready };
        ghosts.show_made("placement", fit, &part, seat.at, || {
            crate::mass::build(&part.build(0)).0
        });
        let mut words = words(&part, &seat, floor);
        if matches!(kind.stand(), Stand::Top | Stand::Ceiling) {
            words.push_str("  ·  R turns it");
        }
        ghosts.say(fit, words);
        return;
    }
    ghosts.settle("placement");
    let (slots, mut changes) = materials_of.noting(|lib| materials(kind, lib));
    let id = ids.next();
    let new = ObjectSnapshot {
        id,
        name: Some(Name::new(format!("{} {}", kind.label(), id.0))),
        transform: seat.at,
        mass: Some(part.build(scene.levels.current().id)),
        materials: Some(slots),
        ..default()
    };
    for e in &selected {
        commands.entity(e).remove::<Selected>();
    }
    let e = history::spawn_snapshot(&mut commands, &new, &mut default(), &default());
    commands.entity(e).insert(counter.next());
    changes.push(Change::Create(vec![new]));
    history.record(Transaction::new(
        format!("Add {}", kind.label().to_lowercase()),
        changes,
    ));
}

/// A placed ornament that the pointer moves over the building.
#[derive(Resource, Default)]
pub(crate) struct Sliding(Option<Slide>);

struct Slide {
    entity: Entity,
    id: ObjectId,
    before: (Transform, Mass),
    press: Vec2,
    moved: bool,
    grab: Vec2,
    size: (f32, f32),
}

impl Sliding {
    pub fn active(&self) -> bool {
        self.0.is_some()
    }
}

/// Drags the selected ornament over walls, roofs and floors with the Select
/// tool. Ctrl moves freely.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub(crate) fn slide(
    mouse: Res<ButtonInput<MouseButton>>,
    egui_input: Res<EguiWantsInput>,
    gizmo: Res<crate::gizmo::GizmoInteraction>,
    tool: Res<EditorTool>,
    region: Res<ViewportRegion>,
    (window, mut events, mut position): (
        Single<(Entity, &Window), With<bevy::window::PrimaryWindow>>,
        MessageReader<bevy::window::WindowEvent>,
        Local<Option<Vec2>>,
    ),
    camera: Single<(&Camera, &GlobalTransform), With<ViewportCamera>>,
    mut sliding: ResMut<Sliding>,
    mut history: ResMut<History>,
    mut ghosts: ResMut<Ghosts>,
    mut scene: Scene,
    mut masses: Query<(Entity, &ObjectId, &mut Mass, &mut Transform, Has<Selected>)>,
) {
    let (window_id, window) = *window;
    let buttons = crate::selection::pointer_buttons(window_id, &mut position, events.read());
    let (camera, view) = *camera;
    if let Some(mut held) = sliding.0.take() {
        let Some(kind) = held.before.1.ornament.map(|p| p.kind()) else {
            return;
        };
        let kin = Kin::of(
            kind,
            Some(held.entity),
            masses.iter().map(|(e, _, m, t, _)| (e, m, t.translation.y)),
        );
        let Ok((_, _, mut mass, mut transform, _)) = masses.get_mut(held.entity) else {
            return;
        };
        if *tool != EditorTool::Select
            || scene.keys.just_pressed(KeyCode::Escape)
            || !window.focused
        {
            transform.set_if_neq(held.before.0);
            mass.set_if_neq(held.before.1);
            return;
        }
        let released = buttons.release.is_some() || !mouse.pressed(MouseButton::Left);
        let pointer = buttons.release.or(window.cursor_position());
        held.moved |= pointer.is_some_and(|p| p.distance(held.press) > 4.0);
        if held.moved
            && let Some(part) = held.before.1.ornament
            && let Some(ray) = pointer.and_then(|p| camera.viewport_to_world(view, p).ok())
        {
            let keep = held.before.0.rotation;
            match scene.seek(ray, part, held.size, &kin, Some(held.grab), Some(keep), 0) {
                Some((seat, _)) => {
                    let fit = if seat.met { Fit::Snapped } else { Fit::Ready };
                    let y = seat.at.translation.y;
                    ghosts.say(fit, format!("{y:.2} m up"));
                    transform.set_if_neq(seat.at.with_scale(held.before.0.scale));
                    if mass.ornament != Some(seat.part) {
                        *mass = seat.part.build(mass.level);
                    }
                }
                None => ghosts.say(
                    Fit::Blocked,
                    format!("{} goes on {}", kind.label(), kind.place()),
                ),
            }
        }
        if !released {
            sliding.0 = Some(held);
            return;
        }
        let mut changes = Vec::new();
        if *transform != held.before.0 {
            changes.push(Change::Transform {
                id: held.id,
                before: held.before.0,
                after: *transform,
            });
        }
        if *mass != held.before.1 {
            changes.push(Change::Mass {
                id: held.id,
                before: held.before.1,
                after: mass.clone(),
            });
        }
        history.record(Transaction::new(
            format!("Move {}", kind.label().to_lowercase()),
            changes,
        ));
        return;
    }
    let Some(press) = buttons.press.filter(|p| {
        *tool == EditorTool::Select
            && mouse.pressed(MouseButton::Left)
            && !crate::selection::toggle_held(&scene.keys)
            && !egui_input.wants_any_pointer_input()
            && !gizmo.wants_pointer()
            && !mouse.any_pressed([MouseButton::Right, MouseButton::Middle])
            && region
                .0
                .is_some_and(|r| r.as_rect().contains(*p * window.scale_factor()))
    }) else {
        return;
    };
    let Ok(ray) = camera.viewport_to_world(view, press) else {
        return;
    };
    // The ornament itself, then what is behind it.
    let visible = |e: Entity| scene.drawn.get(e).is_ok_and(|v| v.get());
    let settings = MeshRayCastSettings::default()
        .with_filter(&visible)
        .always_early_exit();
    let Some(hit) = scene.ray_cast.cast_ray(ray, &settings).first().map(|h| h.0) else {
        return;
    };
    let Some(entity) = scene.owner(hit) else {
        return;
    };
    // Members of a group move with it.
    if scene.parents.contains(entity) {
        return;
    }
    let Ok((_, id, mass, transform, true)) = masses.get(entity) else {
        return;
    };
    let Some(part) = mass.ornament else { return };
    let before = (*transform, mass.clone());
    let (id, size) = (*id, reach(part));
    let kin = Kin::of(
        part.kind(),
        Some(entity),
        masses.iter().map(|(e, _, m, t, _)| (e, m, t.translation.y)),
    );
    // Held where it was taken: the way from there to its origin stays.
    let origin = before.0.translation;
    let Some((seat, point)) = scene.seek(
        ray,
        part,
        size,
        &kin,
        Some(Vec2::ZERO),
        Some(before.0.rotation),
        0,
    ) else {
        return;
    };
    let grab = match part.kind().stand() {
        Stand::Wall | Stand::Foot => {
            let along = seat.at.rotation * Vec3::X;
            let along = Vec2::new(along.x, along.z);
            let way = Vec2::new(origin.x - point.x, origin.z - point.z);
            // Positions along a wall may run either way.
            let sign = scene.runs(point, along);
            Vec2::new(way.dot(along) * sign, origin.y - point.y)
        }
        _ => Vec2::new(origin.x - point.x, origin.z - point.z),
    };
    sliding.0 = Some(Slide {
        entity,
        id,
        before,
        press,
        moved: false,
        grab,
        size,
    });
}

impl Scene<'_, '_> {
    /// 1 if places along the wall nearest `point` run along `along`, or -1.
    fn runs(&self, point: Vec3, along: Vec2) -> f32 {
        let near = self
            .walls
            .iter()
            .filter_map(|(_, _, frame)| {
                let (face, t, d) = frame.frame.locate(Vec2::new(point.x, point.z))?;
                let tangent = frame.frame.tangent(face, t)?;
                (d < 0.05).then_some((d, tangent))
            })
            .min_by(|a, b| a.0.total_cmp(&b.0));
        match near {
            Some((_, tangent)) if tangent.dot(along) < 0.0 => -1.0,
            _ => 1.0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HELD: Held = Held {
        kin: &[],
        storey: (3.0, 2.8),
        step: Some(0.1),
        grab: None,
        keep: None,
        facing: (Vec2::new(0.4, 3.0), 0),
    };

    fn on(point: Vec3, normal: Vec3) -> Under<'static> {
        Under {
            point,
            normal,
            wall: None,
        }
    }

    fn put(kind: OrnamentKind, under: &Under, held: &Held) -> Option<Transform> {
        let part = kind.part();
        seat(part, reach(part), under, held).map(|s| s.at)
    }

    #[test]
    fn every_kind_says_where_it_goes() {
        let wall = on(Vec3::new(2.0, 4.0, 0.0), Vec3::Z);
        let floor = on(Vec3::new(2.0, 3.0, 1.0), Vec3::Y);
        for kind in OrnamentKind::ALL {
            let (on_wall, on_floor) = (put(kind, &wall, &HELD), put(kind, &floor, &HELD));
            match kind.stand() {
                Stand::Wall => assert!(on_wall.is_some() && on_floor.is_none(), "{kind:?}"),
                Stand::Foot => {
                    let at = on_wall.unwrap().translation;
                    assert!(at.y == 3.0 && on_floor.is_some(), "{kind:?}: {at}");
                }
                Stand::Top => assert!(on_wall.is_none() && on_floor.is_some(), "{kind:?}"),
                Stand::Ceiling => {
                    // Its crown meets the ceiling, or it stands on the floor.
                    let (_, top) = reach(kind.part());
                    let y = on_floor.unwrap().translation.y;
                    assert!((y - (3.0f32 + 2.8 - top).max(3.0)).abs() < 1e-4, "{y}");
                }
            }
        }
    }

    #[test]
    fn on_a_wall_it_faces_out_and_its_middle_follows_the_pointer() {
        let part = OrnamentKind::Clock.part();
        let (low, high) = reach(part);
        let under = on(Vec3::new(2.04, 5.0, -1.0), Vec3::NEG_X);
        let at = put(OrnamentKind::Clock, &under, &HELD).unwrap();
        assert!((at.rotation * Vec3::Z).distance(Vec3::NEG_X) < 1e-4);
        assert!((at.translation.x - 2.04).abs() < 1e-4, "{at:?}");
        let middle = at.translation.y + (low + high) * 0.5;
        assert!((middle - 5.0).abs() < 0.051, "{middle}");
        // Level with another one near.
        let kin = [at.translation.y + 0.07];
        let held = Held { kin: &kin, ..HELD };
        let next = put(OrnamentKind::Clock, &under, &held).unwrap();
        assert_eq!(next.translation.y, kin[0]);
    }

    #[test]
    fn on_a_roof_it_goes_down_to_the_tiles() {
        // A roof falling toward +Z at 45 degrees.
        let normal = Vec3::new(0.0, 1.0, 1.0).normalize();
        let under = on(Vec3::new(1.0, 7.0, 2.0), normal);
        let part = OrnamentKind::Chimney.part();
        let at = put(OrnamentKind::Chimney, &under, &HELD).unwrap();
        assert!((at.rotation * Vec3::Z).distance(Vec3::Z) < 1e-4);
        for q in part.footprint().0 {
            let p = at.transform_point(Vec3::new(q.x, 0.0, q.y));
            let tiles = 7.0 - (p.z - 2.0);
            assert!(p.y < tiles, "{p} stands over the tiles at {tiles}");
        }
        // Turned by hand a quarter, it keeps its place.
        let turned = Held {
            facing: (HELD.facing.0, 1),
            ..HELD
        };
        let side = put(OrnamentKind::Chimney, &under, &turned).unwrap();
        assert!((side.rotation * Vec3::Z).distance(Vec3::X) < 1e-4);
    }
}
