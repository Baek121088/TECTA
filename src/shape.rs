//! The Shape tool (D): pick points, edges or faces of a shape and move, turn
//! or size them with the gizmo, or merge, cut, round, fill and remove them.
//! What follows settings of its own, like a wall, is first replaced by an
//! editable copy (see [`crate::copies`]).

use std::collections::BTreeSet;

use bevy::math::Affine3A;
use bevy::picking::mesh_picking::ray_cast::{MeshRayCast, MeshRayCastSettings};
use bevy::prelude::*;
use bevy::window::{PrimaryWindow, WindowEvent};
use bevy_egui::input::EguiWantsInput;

use crate::camera::{ViewportCamera, ViewportRegion};
use crate::copies;
use crate::gizmo::{GizmoGuest, GizmoInteraction, GizmoSystems, Grab};
use crate::history::{self, Change, History, HistoryRequest, Transaction};
use crate::mass::round::Finish;
use crate::mass::shape::{Edge, edge};
use crate::mass::{Mass, MassMesh};
use crate::paint::{Wholes, flood, topology};
use crate::scene::{Ground, ObjectId};
use crate::selection::{Selected, SelectionCounter, clip_segment, toggle_held};
use crate::walls::EditorTool;

/// Pointer distance (logical pixels) at which a point or edge is meant.
const REACH_PX: f32 = 11.0;
const DRAG_PX: f32 = 4.0;
const DOUBLE_CLICK_S: f32 = 0.35;

pub struct ShapePlugin;

impl Plugin for ShapePlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<ShapeEdit>().add_systems(
            Update,
            (shape_tool, exchange)
                .chain()
                .after(GizmoSystems)
                .in_set(ShapeSystems),
        );
    }
}

#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct ShapeSystems;

/// What is picked: corners, edges or whole faces.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Part {
    Point,
    Edge,
    #[default]
    Face,
}

impl Part {
    pub const ALL: [Self; 3] = [Self::Point, Self::Edge, Self::Face];

    pub fn label(self) -> &'static str {
        match self {
            Self::Point => "Points",
            Self::Edge => "Edges",
            Self::Face => "Faces",
        }
    }

    pub fn hint(self) -> &'static str {
        match self {
            Self::Point => "Pick the corners of the shape",
            Self::Edge => "Pick the lines between corners; double-click takes the whole line round",
            Self::Face => "Pick faces; double-click takes all that carry on from one",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Picks {
    pub points: BTreeSet<u32>,
    pub edges: BTreeSet<Edge>,
    pub faces: BTreeSet<usize>,
}

impl Picks {
    pub fn is_empty(&self) -> bool {
        self.points.is_empty() && self.edges.is_empty() && self.faces.is_empty()
    }

    /// Every point they lie on.
    pub fn all_points(&self, mass: &Mass) -> BTreeSet<u32> {
        let mut out = mass.points_of(self.faces.iter().copied());
        out.extend(&self.points);
        out.extend(self.edges.iter().flat_map(|&(a, b)| [a, b]));
        out
    }

    /// The same place, picked as another kind.
    fn turned(&self, part: Part, mass: &Mass) -> Self {
        let points = self.all_points(mass);
        Self::within(part, mass, &points)
    }

    /// Everything of a kind whose points are all in `points`.
    fn within(part: Part, mass: &Mass, points: &BTreeSet<u32>) -> Self {
        let mut out = Self::default();
        match part {
            Part::Point => out.points.clone_from(points),
            Part::Edge => {
                out.edges = mass
                    .edge_list()
                    .into_iter()
                    .map(|(a, b)| edge(a, b))
                    .filter(|(a, b)| points.contains(a) && points.contains(b))
                    .collect();
            }
            Part::Face => {
                out.faces = (0..mass.faces.len())
                    .filter(|&f| mass.faces[f].iter().all(|v| points.contains(v)))
                    .collect();
            }
        }
        out
    }

    fn of(spot: Spot) -> Self {
        let mut out = Self::default();
        out.flip(spot);
        out
    }

    fn has(&self, spot: Spot) -> bool {
        match spot {
            Spot::Point(v) => self.points.contains(&v),
            Spot::Edge(e) => self.edges.contains(&e),
            Spot::Face(f) => self.faces.contains(&f),
        }
    }

    fn flip(&mut self, spot: Spot) {
        match spot {
            Spot::Point(v) => {
                if !self.points.remove(&v) {
                    self.points.insert(v);
                }
            }
            Spot::Edge(e) => {
                if !self.edges.remove(&e) {
                    self.edges.insert(e);
                }
            }
            Spot::Face(f) => {
                if !self.faces.remove(&f) {
                    self.faces.insert(f);
                }
            }
        }
    }

    fn add(&mut self, other: Self) {
        self.points.extend(other.points);
        self.edges.extend(other.edges);
        self.faces.extend(other.faces);
    }

    pub fn describe(&self) -> String {
        let count = |n: usize, one: &str| match n {
            1 => format!("1 {one}"),
            n => format!("{n} {one}s"),
        };
        if !self.points.is_empty() {
            count(self.points.len(), "point")
        } else if !self.edges.is_empty() {
            count(self.edges.len(), "edge")
        } else if !self.faces.is_empty() {
            count(self.faces.len(), "face")
        } else {
            "Nothing picked".into()
        }
    }
}

/// One point, edge or face.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Spot {
    Point(u32),
    Edge(Edge),
    Face(usize),
}

/// What the buttons of the bar do with what is picked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    Extrude,
    Cut,
    Merge,
    Round,
    Flatten,
    Fill,
    Remove,
}

impl Op {
    pub const ALL: [Self; 7] = [
        Self::Extrude,
        Self::Cut,
        Self::Merge,
        Self::Round,
        Self::Flatten,
        Self::Fill,
        Self::Remove,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Extrude => "Pull out",
            Self::Cut => "Cut",
            Self::Merge => "Merge",
            Self::Round => "Round",
            Self::Flatten => "Flatten",
            Self::Fill => "Fill",
            Self::Remove => "Remove",
        }
    }

    pub fn hint(self) -> &'static str {
        match self {
            Self::Extrude => {
                "Draw a new part out of the picked faces, by the distance set here. Or hold Shift and drag the arrow"
            }
            Self::Cut => {
                "One edge: cut all the way round through its middle. Several edges or points: cut the faces between them"
            }
            Self::Merge => "Bring everything picked together in one point",
            Self::Round => {
                "Round the picked edges by the width set here; a smoothness of 1 makes a flat cut"
            }
            Self::Flatten => "Lay the picked points in one plane",
            Self::Fill => "Close open holes: those at the picked points, or all",
            Self::Remove => {
                "Points and edges go and the faces round them join; faces leave a hole  (Delete)"
            }
        }
    }

    /// Whether it can do anything with a kind of pick.
    pub fn suits(self, picks: &Picks, part: Part) -> bool {
        match self {
            Self::Fill => true,
            Self::Extrude => !picks.faces.is_empty(),
            Self::Cut => part != Part::Face && !picks.is_empty(),
            _ => !picks.is_empty(),
        }
    }

    fn refusal(self) -> &'static str {
        match self {
            Self::Extrude => "Pick faces with an edge round them to pull out",
            Self::Cut => "Nothing to cut there: pick edges or points across one face",
            Self::Merge => "Merging these would leave nothing of the shape",
            Self::Round => "These edges are flat or open: nothing to round",
            Self::Flatten => "Pick at least four points that are not in one plane yet",
            Self::Fill => "There is no hole to close",
            Self::Remove => "The shape would fall apart without it",
        }
    }
}

/// How much an operation does.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Amounts {
    pub distance: f32,
    pub width: f32,
    pub segments: usize,
}

impl Default for Amounts {
    fn default() -> Self {
        Self {
            distance: 0.2,
            width: 0.05,
            segments: 1,
        }
    }
}

/// Does `op` to what is picked: the new shape and what is picked on it, or
/// why it cannot.
pub(crate) fn apply(
    op: Op,
    mass: &Mass,
    picks: &Picks,
    amounts: Amounts,
) -> Result<(Mass, Picks), &'static str> {
    let mut m = mass.clone();
    let points = picks.all_points(mass);
    let mut next = Picks::default();
    let fine = match op {
        Op::Extrude => {
            let n = picks.faces.iter().map(|&f| mass.normal(f)).sum::<Vec3>();
            next.faces.clone_from(&picks.faces);
            let fine = !picks.faces.is_empty() && m.draw_out(&picks.faces);
            if fine {
                let by = n.normalize_or_zero() * amounts.distance;
                let moved = m.points_of(picks.faces.iter().copied());
                m.transform(&moved, &Affine3A::from_translation(by));
            }
            fine
        }
        Op::Cut => {
            if let (Some(&(a, b)), 1) = (picks.edges.first(), picks.edges.len()) {
                let old = mass.vertices.len() as u32;
                let fine = m.loop_cut(a, b, &[0.5]);
                next.edges = m
                    .edge_list()
                    .into_iter()
                    .map(|(a, b)| edge(a, b))
                    .filter(|&(a, b)| a >= old && b >= old)
                    .collect();
                fine
            } else if picks.edges.is_empty() {
                next.edges = m.connect(&picks.points);
                !next.edges.is_empty()
            } else {
                next.edges = m.connect_edges(&picks.edges);
                !next.edges.is_empty()
            }
        }
        Op::Merge => {
            let middle = points
                .iter()
                .map(|&v| mass.vertices[v as usize])
                .sum::<Vec3>()
                / points.len().max(1) as f32;
            let fine = m.merge(&points);
            let near = |v: &u32| m.vertices[*v as usize].distance_squared(middle);
            next.points = (0..m.vertices.len() as u32)
                .min_by(|a, b| near(a).total_cmp(&near(b)))
                .into_iter()
                .collect();
            fine
        }
        Op::Round => {
            let edges = match (picks.edges.is_empty(), picks.faces.is_empty()) {
                (false, _) => picks.edges.clone(),
                // Round about faces; the edges that meet at points.
                (true, false) => mass
                    .hard_edges()
                    .into_iter()
                    .filter(|(a, b)| {
                        picks
                            .faces
                            .iter()
                            .any(|&f| mass.faces[f].contains(a) && mass.faces[f].contains(b))
                    })
                    .collect(),
                _ => mass
                    .hard_edges()
                    .into_iter()
                    .filter(|(a, b)| points.contains(a) || points.contains(b))
                    .collect(),
            };
            m.round_edges(&edges, amounts.width, amounts.segments) > 0.0
        }
        Op::Flatten => {
            next = picks.clone();
            m.flatten(&points)
        }
        Op::Fill => {
            next.faces = m.fill(&points);
            !next.faces.is_empty()
        }
        Op::Remove => {
            if !picks.faces.is_empty() {
                m.remove_faces(&picks.faces)
            } else if !picks.edges.is_empty() {
                m.remove_edges(&picks.edges)
            } else {
                m.remove_points(&picks.points)
            }
        }
    };
    if fine && m != *mass && m.sound() {
        Ok((m, next))
    } else {
        Err(op.refusal())
    }
}

/// What the tool has in front of it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Subject {
    #[default]
    Nothing,
    /// A shape that can be edited, and whether it stands for another object.
    Free {
        copy: bool,
    },
    /// It follows settings of its own and needs a copy first.
    Settled(&'static str),
    No(&'static str),
}

/// Edges with the faces on their sides, and the faces round each point.
#[derive(Default)]
pub(crate) struct Net {
    of: u64,
    pub edges: Vec<(Edge, [Option<usize>; 2])>,
    pub around: Vec<Vec<usize>>,
}

impl Net {
    fn new(mass: &Mass, of: u64) -> Self {
        let owner = mass.edges();
        let mut around = vec![Vec::new(); mass.vertices.len()];
        for (f, ring) in mass.faces.iter().enumerate() {
            for &v in ring {
                around[v as usize].push(f);
            }
        }
        let mut edges: Vec<_> = owner
            .iter()
            .filter(|((a, b), _)| a < b || !owner.contains_key(&(*b, *a)))
            .map(|(&(a, b), &f)| (edge(a, b), [Some(f), owner.get(&(b, a)).copied()]))
            .collect();
        edges.sort_unstable();
        Self { of, edges, around }
    }
}

struct Pressed {
    at: Vec2,
    spot: Option<Spot>,
    /// It was picked before this press.
    before: bool,
    toggle: bool,
    dragging: bool,
}

struct Moving {
    before: Mass,
    /// The shape the drag moves points of: with new sides when drawn out.
    from: Mass,
    points: BTreeSet<u32>,
    drawn_out: bool,
}

#[derive(Resource, Default)]
pub struct ShapeEdit {
    pub part: Part,
    pub picks: Picks,
    pub(crate) hover: Option<Spot>,
    pub(crate) entity: Option<Entity>,
    pub subject: Subject,
    pub(crate) net: Net,
    pub request: Option<Op>,
    pub amounts: Amounts,
    /// New finish from the bar, and whether that ends the edit.
    pub finish: Option<(Finish, bool)>,
    finishing: Option<Mass>,
    /// Asks for an editable copy, or for the original back.
    pub exchange: Option<Exchange>,
    pub note: String,
    pub(crate) box_pick: Option<Rect>,
    pressed: Option<Pressed>,
    moving: Option<Moving>,
    last_click: Option<(f32, Spot)>,
    drawing_out: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Exchange {
    Copy,
    TurnBack,
}

impl ShapeEdit {
    /// Picks another kind from now on; what was picked carries over.
    pub(crate) fn choose(&mut self, part: Part, mass: &Mass) {
        if self.part != part {
            let next = self.picks.turned(part, mass);
            self.pick(next);
            self.part = part;
        }
    }

    fn pick(&mut self, picks: Picks) {
        self.picks = picks;
        self.last_click = None;
    }
}

/// What Ctrl+A, Ctrl+I and Ctrl+Q pick while a shape is edited.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Choice {
    All,
    Others,
    Nothing,
}

pub(crate) fn pick(world: &mut World, choice: Choice) {
    let edit = world.resource::<ShapeEdit>();
    if edit.moving.is_some() || !matches!(edit.subject, Subject::Free { .. }) {
        return;
    }
    let Some(mass) = edit.entity.and_then(|e| world.get::<Mass>(e)) else {
        return;
    };
    let mut next = Picks::default();
    if choice != Choice::Nothing {
        let had = &edit.picks;
        let open = |picked: bool| choice == Choice::All || !picked;
        match edit.part {
            Part::Point => {
                let used: BTreeSet<u32> = mass.faces.iter().flatten().copied().collect();
                next.points = used
                    .into_iter()
                    .filter(|v| open(had.points.contains(v)))
                    .collect();
            }
            Part::Edge => {
                next.edges = mass
                    .edges()
                    .keys()
                    .map(|&(a, b)| edge(a, b))
                    .filter(|e| open(had.edges.contains(e)))
                    .collect();
            }
            Part::Face => {
                next.faces = (0..mass.faces.len())
                    .filter(|f| open(had.faces.contains(f)))
                    .collect();
            }
        }
    }
    world.resource_mut::<ShapeEdit>().pick(next);
}

/// Which faces look toward the camera.
pub(crate) fn facing(
    mass: &Mass,
    world: &GlobalTransform,
    camera: &Camera,
    view: &GlobalTransform,
) -> Vec<bool> {
    let flat = camera.clip_from_view().w_axis.w == 1.0;
    let affine = world.affine();
    let turned = affine.matrix3.determinant() < 0.0;
    (0..mass.faces.len())
        .map(|f| {
            let ring = &mass.faces[f];
            let at = |i: usize| world.transform_point(mass.vertices[ring[i] as usize]);
            let mut n = Vec3::ZERO;
            for i in 1..ring.len() - 1 {
                n += (at(i) - at(0)).cross(at(i + 1) - at(0));
            }
            let look = if flat {
                *view.forward()
            } else {
                at(0) - view.translation()
            };
            (n.dot(look) < 0.0) != turned
        })
        .collect()
}

type Object<'a> = (
    Entity,
    &'a ObjectId,
    Option<&'a Mass>,
    &'a GlobalTransform,
    &'a Selected,
);

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn shape_tool(
    mut commands: Commands,
    time: Res<Time>,
    mouse: Res<ButtonInput<MouseButton>>,
    keys: Res<ButtonInput<KeyCode>>,
    egui_input: Res<EguiWantsInput>,
    region: Res<ViewportRegion>,
    mut tool: ResMut<EditorTool>,
    mut edit: ResMut<ShapeEdit>,
    (mut guest, gizmo, glass, mut counter): (
        ResMut<GizmoGuest>,
        Res<GizmoInteraction>,
        Res<crate::glass::GlassSurfaces>,
        ResMut<SelectionCounter>,
    ),
    (mut history, mut history_requests): (ResMut<History>, MessageReader<HistoryRequest>),
    (window, mut events, mut position): (
        Single<(Entity, &Window), With<PrimaryWindow>>,
        MessageReader<WindowEvent>,
        Local<Option<Vec2>>,
    ),
    camera: Single<(&Camera, &GlobalTransform), With<ViewportCamera>>,
    mut ray_cast: MeshRayCast,
    (selected, ids, wholes, meshes, parents): (
        Query<Object>,
        Query<(), (With<ObjectId>, Without<Ground>)>,
        Wholes,
        Query<&MassMesh>,
        Query<&ChildOf>,
    ),
) {
    let edit = &mut *edit;
    let (window_id, window) = *window;
    let buttons = crate::selection::pointer_buttons(window_id, &mut position, events.read());
    let undone = history_requests.read().count() > 0;
    let typing = egui_input.wants_any_keyboard_input();
    let keep = |commands: &mut Commands, entity: Entity, mass: Mass| {
        if let Ok(mut e) = commands.get_entity(entity) {
            e.try_insert(mass);
        }
    };
    if *tool != EditorTool::Shape {
        if let (Some(m), Some(e)) = (edit.moving.take(), edit.entity) {
            keep(&mut commands, e, m.before);
        }
        if let (Some(before), Some(e)) = (edit.finishing.take(), edit.entity) {
            keep(&mut commands, e, before);
        }
        if edit.entity.is_some() || edit.subject != Subject::Nothing {
            *edit = ShapeEdit {
                part: edit.part,
                amounts: edit.amounts,
                exchange: edit.exchange,
                ..default()
            };
        }
        if guest.place.is_some() {
            *guest = default();
        }
        return;
    }
    // The newest pick is what is edited.
    let object = selected.iter().max_by_key(|o| o.4.0);
    let entity = object.map(|o| o.0);
    if entity != edit.entity {
        edit.entity = entity;
        edit.pick(default());
        edit.moving = None;
        edit.finishing = None;
        edit.net = default();
        edit.note.clear();
    }
    let shape = object.and_then(|(e, id, mass, world, _)| {
        mass.filter(|m| !m.generated()).map(|m| (e, *id, m, world))
    });
    if let Some((_, _, mass, _)) = shape {
        edit.subject = Subject::Free {
            copy: mass.copy_of.is_some(),
        };
        let of = topology(&mass.faces);
        if edit.net.of != of || edit.net.around.len() != mass.vertices.len() {
            // Changed under the picks: by undo, or another tool.
            if edit.moving.is_none() && edit.net.of != 0 {
                edit.pick(default());
            }
            edit.net = Net::new(mass, of);
        }
    } else {
        if entity.is_none() {
            edit.subject = Subject::Nothing;
        }
        edit.pick(default());
        edit.moving = None;
    }

    let done = guest.done.take();
    let moved = guest.moved.take();
    if let Some((e, id, mass, world)) = shape {
        // The gizmo has hold of the picks.
        if let Some(moved) = moved {
            if edit.moving.is_none() {
                let mut from = mass.clone();
                let out = edit.drawing_out
                    && !edit.picks.faces.is_empty()
                    && from.draw_out(&edit.picks.faces);
                edit.moving = Some(Moving {
                    before: mass.clone(),
                    points: edit.picks.all_points(&from),
                    from,
                    drawn_out: out,
                });
            }
            if let Some(m) = &edit.moving {
                let still = moved.abs_diff_eq(Affine3A::IDENTITY, 1e-6);
                let mut next = if still {
                    m.before.clone()
                } else {
                    m.from.clone()
                };
                if !still {
                    let here = world.affine();
                    next.transform(&m.points, &(here.inverse() * moved * here));
                }
                if next != *mass && next.vertices.iter().all(|p| p.is_finite()) {
                    keep(&mut commands, e, next);
                }
            }
        }
        if (done.is_some() || undone)
            && let Some(m) = edit.moving.take()
        {
            if done == Some(true) && !undone {
                if *mass != m.before {
                    let label = if m.drawn_out {
                        "Pull out faces".to_owned()
                    } else {
                        format!("Move {}", edit.picks.describe())
                    };
                    history.record(Transaction::new(
                        label,
                        vec![Change::Mass {
                            id,
                            before: m.before,
                            after: mass.clone(),
                        }],
                    ));
                }
            } else {
                keep(&mut commands, e, m.before);
            }
        }
    }
    let busy = edit.moving.is_some();
    if undone {
        edit.pressed = None;
        edit.finishing = None;
    }

    if keys.just_pressed(KeyCode::Escape) && !typing && !busy && done.is_none() {
        if edit.pressed.take().is_some() {
            edit.box_pick = None;
        } else if !edit.picks.is_empty() {
            edit.pick(default());
        } else {
            *tool = EditorTool::Select;
            guest.place = None;
            return;
        }
    }
    if !typing && !busy {
        for (key, part) in [KeyCode::Digit1, KeyCode::Digit2, KeyCode::Digit3]
            .into_iter()
            .zip(Part::ALL)
        {
            if keys.just_pressed(key) {
                match shape {
                    Some((_, _, mass, _)) => edit.choose(part, mass),
                    None => edit.part = part,
                }
            }
        }
        if keys.just_pressed(KeyCode::Delete) && !edit.picks.is_empty() {
            edit.request = Some(Op::Remove);
        }
        if keys.just_pressed(KeyCode::Enter) && matches!(edit.subject, Subject::Settled(_)) {
            edit.exchange = Some(Exchange::Copy);
        }
    }

    // Buttons of the bar.
    if let Some((e, id, mass, _)) = shape
        && !busy
    {
        if let Some(op) = edit.request.take() {
            match apply(op, mass, &edit.picks, edit.amounts) {
                Ok((after, picks)) => {
                    history.record(Transaction::new(
                        op.label(),
                        vec![Change::Mass {
                            id,
                            before: mass.clone(),
                            after: after.clone(),
                        }],
                    ));
                    // Picked by the numbers of the new shape.
                    edit.net = Net::new(&after, topology(&after.faces));
                    let kind = if !picks.points.is_empty() {
                        Part::Point
                    } else if !picks.edges.is_empty() {
                        Part::Edge
                    } else if !picks.faces.is_empty() {
                        Part::Face
                    } else {
                        edit.part
                    };
                    edit.part = kind;
                    edit.pick(picks);
                    edit.note.clear();
                    keep(&mut commands, e, after);
                    return;
                }
                Err(why) => edit.note = why.into(),
            }
        }
        if let Some((finish, end)) = edit.finish.take() {
            let before = edit.finishing.take().unwrap_or_else(|| mass.clone());
            let after = Mass {
                finish,
                ..mass.clone()
            };
            if end {
                if after != before {
                    history.record(Transaction::new(
                        "Finish edges",
                        vec![Change::Mass {
                            id,
                            before,
                            after: after.clone(),
                        }],
                    ));
                }
            } else {
                edit.finishing = Some(before);
            }
            if after != *mass {
                keep(&mut commands, e, after);
            }
        }
    } else {
        edit.request = None;
        edit.finish = None;
    }

    // The pointer.
    let (camera, view) = *camera;
    let shift = keys.any_pressed([KeyCode::ShiftLeft, KeyCode::ShiftRight]);
    if mouse.just_pressed(MouseButton::Left) {
        edit.drawing_out = shift;
    }
    let over = |c: Vec2| {
        let c = c * window.scale_factor();
        region.0.is_some_and(|r| r.as_rect().contains(c)) && !glass.over_panel(c)
    };
    let cursor = window.cursor_position();
    let free = !busy
        && !gizmo.wants_pointer()
        && !egui_input.wants_any_pointer_input()
        && !mouse.any_pressed([MouseButton::Right, MouseButton::Middle]);
    edit.hover = None;
    let at = buttons.press.or(cursor).filter(|c| free && over(*c));
    let mut other = None;
    let mut touched = None;
    if let Some(c) = at
        && edit.pressed.is_none()
        && let Ok(ray) = camera.viewport_to_world(view, c)
    {
        let is_object = |e: Entity| {
            let mut e = e;
            loop {
                if ids.contains(e) {
                    return true;
                }
                match parents.get(e) {
                    Ok(p) => e = p.parent(),
                    Err(_) => return false,
                }
            }
        };
        let settings = MeshRayCastSettings::default()
            .with_filter(&is_object)
            .always_early_exit();
        let hit = ray_cast
            .cast_ray(ray, &settings)
            .first()
            .map(|(e, hit)| (wholes.hit(*e, hit), hit.distance));
        touched = hit.as_ref().map(|(_, d)| ray.get_point(*d));
        if let Some((e, _, mass, world)) = shape {
            edit.hover = match edit.part {
                Part::Face => hit
                    .filter(|((o, _), _)| *o == e)
                    .and_then(|((_, t), _)| meshes.get(e).ok()?.face_of(t?).map(Spot::Face)),
                part => near(&edit.net, part, mass, world, camera, view, c),
            };
        }
        if edit.hover.is_none()
            && let Some(((mut o, _), _)) = hit
        {
            while !ids.contains(o) {
                let Ok(p) = parents.get(o) else {
                    break;
                };
                o = p.parent();
            }
            other = (Some(o) != entity).then_some(o);
        }
    }
    if buttons.press.is_some() && at.is_some() && !busy {
        let toggle = toggle_held(&keys);
        let round = keys.any_pressed([KeyCode::AltLeft, KeyCode::AltRight]);
        if (toggle || round) && other.is_some() && !edit.picks.is_empty() {
            // What is picked stays: a click just beside it is no farewell.
            edit.note = "Only parts of one shape can be picked together. To push faces of \
                several walls at once, Shift+click them with the Block tool (M)"
                .into();
            return;
        }
        if let Some(next) = other {
            for o in &selected {
                commands.entity(o.0).remove::<Selected>();
            }
            commands.entity(next).insert(counter.next());
            return;
        }
        let spot = edit.hover;
        let before = spot.is_some_and(|s| edit.picks.has(s));
        let now = time.elapsed_secs();
        let twice = spot.is_some_and(|s| {
            edit.last_click
                .is_some_and(|(t, last)| last == s && now - t < DOUBLE_CLICK_S)
        });
        if let (Some(s), true, Some((_, _, mass, world))) = (spot, round, shape) {
            // All in a row with it.
            let more = in_a_row(s, touched, mass, &edit.net, camera, view, world);
            if !toggle {
                edit.picks = default();
            }
            edit.picks.add(more);
            edit.last_click = None;
            edit.note.clear();
        } else if let (Some(s), true, Some((_, _, mass, _))) = (spot, twice, shape) {
            let more = carried_on(s, mass, &edit.net, camera, view, shape.unwrap().3);
            edit.picks.add(more);
            edit.last_click = None;
        } else {
            edit.note.clear();
            if let Some(s) = spot {
                if toggle {
                    edit.picks.flip(s);
                } else if !before {
                    edit.picks = Picks::of(s);
                }
                edit.last_click = Some((now, s));
            }
            edit.pressed = at.map(|at| Pressed {
                at,
                spot,
                before,
                toggle,
                dragging: false,
            });
        }
    }
    if let Some(p) = &mut edit.pressed {
        let now = buttons.release.or(cursor).unwrap_or(p.at);
        p.dragging |= now.distance(p.at) > DRAG_PX;
        let dragging = p.dragging;
        if let (Some(spot), true, false) = (p.spot, dragging, p.toggle) {
            // Take hold of it: faces go along their direction.
            guest.grab = Some((
                p.at,
                if matches!(spot, Spot::Face(_)) {
                    Grab::Along
                } else {
                    Grab::Free
                },
            ));
            edit.pressed = None;
        } else {
            edit.box_pick = (dragging && p.spot.is_none()).then(|| Rect::from_corners(p.at, now));
            if buttons.release.is_some() || !mouse.pressed(MouseButton::Left) {
                let (spot, before, toggle) = (p.spot, p.before, p.toggle);
                edit.pressed = None;
                if let Some(rect) = edit.box_pick.take() {
                    if !toggle {
                        edit.picks = default();
                    }
                    if let Some((_, _, mass, world)) = shape {
                        let found = inside(&edit.net, edit.part, mass, world, camera, view, rect);
                        edit.picks.add(found);
                    }
                } else if spot.is_none() && !toggle {
                    edit.picks = default();
                } else if let Some(s) = spot.filter(|_| before && !toggle) {
                    // A plain click on one of several leaves just that one.
                    edit.picks = Picks::of(s);
                }
            }
        }
    }

    // Where the gizmo stands.
    let place = shape.and_then(|(_, _, mass, world)| {
        let points = edit.picks.all_points(mass);
        if points.is_empty() {
            return None;
        }
        let (min, max) = points
            .iter()
            .filter_map(|&v| mass.vertices.get(v as usize))
            .map(|p| world.transform_point(*p))
            .fold((Vec3::MAX, Vec3::MIN), |(a, b), p| (a.min(p), b.max(p)));
        let faces: Vec<usize> = if edit.picks.faces.is_empty() {
            let (mut set, net) = (BTreeSet::new(), &edit.net);
            for e in &edit.picks.edges {
                if let Ok(i) = net.edges.binary_search_by(|x| x.0.cmp(e)) {
                    set.extend(net.edges[i].1.into_iter().flatten());
                }
            }
            set.into_iter().collect()
        } else {
            edit.picks.faces.iter().copied().collect()
        };
        let turn = world.compute_transform().rotation;
        let n = faces.iter().map(|&f| mass.normal(f)).sum::<Vec3>();
        let own = if n.length() > 1e-3 {
            let n = (turn * n).normalize();
            let x = Vec3::Y.cross(n);
            if x.length() > 1e-3 {
                let x = x.normalize();
                Quat::from_mat3(&Mat3::from_cols(x, n, x.cross(n)))
            } else {
                Quat::from_rotation_arc(Vec3::Y, n)
            }
        } else {
            turn
        };
        Some(((min + max) * 0.5, own))
    });
    if guest.place != place {
        guest.place = place;
    }
    if place.is_none() {
        guest.grab = None;
    }
}

/// The point or edge under the pointer, of those that face it.
fn near(
    net: &Net,
    part: Part,
    mass: &Mass,
    world: &GlobalTransform,
    camera: &Camera,
    view: &GlobalTransform,
    cursor: Vec2,
) -> Option<Spot> {
    let front = facing(mass, world, camera, view);
    let on_screen: Vec<Option<Vec2>> = mass
        .vertices
        .iter()
        .map(|p| {
            camera
                .world_to_viewport(view, world.transform_point(*p))
                .ok()
        })
        .collect();
    if part == Part::Point {
        return (0..mass.vertices.len())
            .filter(|&v| {
                net.around
                    .get(v)
                    .is_some_and(|f| f.iter().any(|&f| front[f]))
            })
            .filter_map(|v| Some((on_screen[v]?.distance(cursor), v)))
            .filter(|(d, _)| *d < REACH_PX)
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(_, v)| Spot::Point(v as u32));
    }
    net.edges
        .iter()
        .filter(|(_, sides)| sides.iter().flatten().any(|&f| front[f]))
        .filter_map(|(e, _)| {
            let (a, b) = (on_screen[e.0 as usize]?, on_screen[e.1 as usize]?);
            let d = b - a;
            let t = ((cursor - a).dot(d) / d.length_squared().max(1e-6)).clamp(0.0, 1.0);
            Some(((a + d * t).distance(cursor), *e))
        })
        .filter(|(d, _)| *d < REACH_PX)
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, e)| Spot::Edge(e))
}

/// Everything of a kind that a box on screen takes in, the far side too.
fn inside(
    net: &Net,
    part: Part,
    mass: &Mass,
    world: &GlobalTransform,
    camera: &Camera,
    view: &GlobalTransform,
    rect: Rect,
) -> Picks {
    let at = |p: Vec3| {
        camera
            .world_to_viewport(view, world.transform_point(p))
            .ok()
    };
    let point = |v: u32| at(mass.vertices[v as usize]);
    let mut out = Picks::default();
    match part {
        Part::Point => {
            out.points = (0..mass.vertices.len() as u32)
                .filter(|&v| point(v).is_some_and(|p| rect.contains(p)))
                .collect();
        }
        Part::Edge => {
            out.edges = net
                .edges
                .iter()
                .map(|(e, _)| *e)
                .filter(|&(a, b)| {
                    point(a)
                        .zip(point(b))
                        .is_some_and(|(a, b)| clip_segment(rect, a, b).is_some())
                })
                .collect();
        }
        Part::Face => {
            out.faces = (0..mass.faces.len())
                .filter(|&f| at(mass.centroid(f)).is_some_and(|p| rect.contains(p)))
                .collect();
        }
    }
    out
}

/// What a click with Alt takes: the faces in a row across the edge nearest
/// to the pointer, or the edges or points in a line.
fn in_a_row(
    spot: Spot,
    at: Option<Vec3>,
    mass: &Mass,
    net: &Net,
    camera: &Camera,
    view: &GlobalTransform,
    world: &GlobalTransform,
) -> Picks {
    if let (Spot::Face(f), Some(at)) = (spot, at) {
        let local = world.affine().inverse().transform_point3(at);
        if let Some((a, b, _)) = mass.nearest_edge(f, local)
            && let Some(ring) = mass.edge_ring(a, b)
        {
            let mut out = Picks::default();
            out.faces.extend(ring.faces);
            out.faces.insert(f);
            return out;
        }
    }
    carried_on(spot, mass, net, camera, view, world)
}

/// What a double click takes: all that carries on from the spot.
fn carried_on(
    spot: Spot,
    mass: &Mass,
    net: &Net,
    camera: &Camera,
    view: &GlobalTransform,
    world: &GlobalTransform,
) -> Picks {
    let mut out = Picks::default();
    match spot {
        Spot::Face(f) => out.faces.extend(flood(mass, f)),
        Spot::Edge((a, b)) => {
            out.edges = mass.edge_loop(a, b);
            if out.edges.len() < 2
                && let Ok(i) = net.edges.binary_search_by(|x| x.0.cmp(&(a, b)))
            {
                // Round the face beside it that shows the most.
                let front = facing(mass, world, camera, view);
                let sides = net.edges[i].1;
                let f = sides
                    .iter()
                    .flatten()
                    .copied()
                    .filter(|&f| front[f])
                    .max_by(|&f, &g| mass.normal(f).y.total_cmp(&mass.normal(g).y));
                if let Some(f) = f {
                    let ring = &mass.faces[f];
                    out.edges = (0..ring.len())
                        .map(|i| edge(ring[i], ring[(i + 1) % ring.len()]))
                        .collect();
                }
            }
        }
        Spot::Point(v) => {
            // Its whole part of the shape.
            let mut next = vec![v];
            while let Some(v) = next.pop() {
                if out.points.insert(v) {
                    for &f in &net.around[v as usize] {
                        next.extend(&mass.faces[f]);
                    }
                }
            }
        }
    }
    out
}

/// Says what is in front of the tool, and swaps objects for their editable
/// copies and back.
fn exchange(world: &mut World) {
    let shape = *world.resource::<EditorTool>() == EditorTool::Shape;
    let wish = world.resource_mut::<ShapeEdit>().exchange.take();
    if !shape && wish.is_none() {
        return;
    }
    let object = world
        .query::<(Entity, &ObjectId, &Selected)>()
        .iter(world)
        .max_by_key(|(_, _, s)| s.0)
        .map(|(e, id, _)| (e, *id));
    let Some((entity, id)) = object else {
        return;
    };
    match wish {
        Some(Exchange::Copy) => match copies::plan(world, id) {
            Ok(copy) => {
                let new = copy.id;
                let label = format!("Make {} editable", kind_name(world, entity));
                record(world, label, vec![Change::Create(vec![copy])]);
                select(world, new);
                world.insert_resource(EditorTool::Shape);
            }
            Err(why) => world.resource_mut::<ShapeEdit>().note = why,
        },
        Some(Exchange::TurnBack) => {
            let of = world.get::<Mass>(entity).and_then(|m| m.copy_of);
            let mut state =
                bevy::ecs::system::SystemState::<Query<history::SnapshotItem>>::new(world);
            let mut gone = Vec::new();
            if let Ok(items) = state.get(world) {
                history::snapshot_tree(entity, &items, &mut gone);
            }
            if let Some(of) = of
                && !gone.is_empty()
            {
                record(world, "Bring the original back", vec![Change::Delete(gone)]);
                select(world, of);
            }
        }
        None => {}
    }
    if !shape {
        return;
    }
    let editable = world.get::<Mass>(entity).is_some_and(|m| !m.generated());
    if !editable && world.get_entity(entity).is_ok() {
        let subject = match copies::kind(world, entity) {
            Ok(kind) => Subject::Settled(kind),
            Err(why) => Subject::No(why),
        };
        let mut edit = world.resource_mut::<ShapeEdit>();
        if edit.subject != subject {
            edit.subject = subject;
        }
    }
}

fn kind_name(world: &World, entity: Entity) -> &'static str {
    copies::kind(world, entity).unwrap_or("object")
}

fn record(world: &mut World, label: impl Into<String>, changes: Vec<Change>) {
    history::apply_changes(world, &changes, true);
    world
        .resource_mut::<History>()
        .record(Transaction::new(label, changes));
}

fn select(world: &mut World, id: ObjectId) {
    let mut query = world.query::<(Entity, &ObjectId, Has<Selected>)>();
    let found: Vec<_> = query.iter(world).map(|(e, i, s)| (e, *i, s)).collect();
    for (e, i, selected) in found {
        if i == id {
            // It may still be hidden for its copy.
            let mark = world.resource_mut::<SelectionCounter>().next();
            world.entity_mut(e).insert((mark, Visibility::Inherited));
        } else if selected {
            world.entity_mut(e).remove::<Selected>();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block() -> Mass {
        Mass::block(0, Vec3::new(2.0, 1.0, 2.0))
    }

    #[test]
    fn picks_carry_over_between_kinds() {
        let m = block();
        let face = Picks::of(Spot::Face(0));
        let points = face.turned(Part::Point, &m);
        assert_eq!(points.points.len(), 4);
        let edges = points.turned(Part::Edge, &m);
        assert_eq!(edges.edges.len(), 4);
        assert_eq!(edges.turned(Part::Face, &m), face);
        // One edge is no face.
        let one = Picks::of(Spot::Edge(*edges.edges.first().unwrap()));
        assert!(one.turned(Part::Face, &m).is_empty());
        assert_eq!(one.describe(), "1 edge");
        assert_eq!(points.describe(), "4 points");
    }

    #[test]
    fn every_operation_leaves_a_sound_shape_or_says_why() {
        let m = block();
        let amounts = Amounts::default();
        let face = Picks::of(Spot::Face(0));
        let edge = {
            let e = face.turned(Part::Edge, &m);
            Picks::of(Spot::Edge(*e.edges.first().unwrap()))
        };
        let points = face.turned(Part::Point, &m);
        for picks in [&face, &edge, &points, &Picks::default()] {
            for op in Op::ALL {
                match apply(op, &m, picks, amounts) {
                    Ok((after, next)) => {
                        assert!(after.sound() && after != m, "{op:?}");
                        let last = after.vertices.len() as u32;
                        assert!(next.all_points(&after).iter().all(|v| *v < last));
                    }
                    Err(why) => assert!(!why.is_empty()),
                }
            }
        }
        // Drawn out, the face is still the picked one, further up.
        let (after, next) = apply(Op::Extrude, &m, &face, amounts).unwrap();
        assert_eq!(next, face);
        assert!((after.centroid(0).y - 1.2).abs() < 1e-5);
        // One edge cuts all round.
        let (after, next) = apply(Op::Cut, &m, &edge, amounts).unwrap();
        assert_eq!((after.faces.len(), next.edges.len()), (10, 4));
        // The top drawn together is a pyramid, with its tip picked.
        let (after, next) = apply(Op::Merge, &m, &face, amounts).unwrap();
        let tip = *next.points.first().unwrap();
        assert!((after.vertices[tip as usize] - Vec3::Y).length() < 1e-5);
        assert!(apply(Op::Fill, &m, &face, amounts).is_err());
        let (open, _) = apply(Op::Remove, &m, &face, amounts).unwrap();
        assert!(apply(Op::Fill, &open, &Picks::default(), amounts).is_ok());
    }
}
