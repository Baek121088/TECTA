//! Every editor action with its keyboard shortcut: one table that the keys,
//! the searchable list (F1) and the first steps for newcomers all read.
use std::collections::{HashMap, HashSet};

use bevy::prelude::*;
use bevy::window::PrimaryWindow;
use bevy_egui::input::EguiWantsInput;
use bevy_egui::{EguiContexts, egui};

use super::chrome;
use super::{DockTab, WorkspaceLayout};
use crate::gizmo::{GizmoInteraction, GizmoMode, GizmoSpace};
use crate::history::{self, Change, EditRequest, History, HistoryRequest, ObjectSnapshot};
use crate::levels::Levels;
use crate::mass::{MassDefaults, MassShape};
use crate::modules::ArrayMember;
use crate::project::FileCommand;
use crate::scene::{Ground, ObjectId, ObjectIds};
use crate::selection::{Selected, SelectionCounter};
use crate::snapping::Snapping;
use crate::views::{ViewMode, ViewRequest};
use crate::walls::{EdgeTool, EditorTool, Wall, WallDraw};

/// What a row of the table does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Action {
    Help,
    File(FileCommand),
    Undo,
    Redo,
    Edit(EditRequest),
    Copy,
    Cut,
    Paste,
    SelectAll,
    SelectSimilar,
    SelectInverse,
    SelectNone,
    Hide,
    HideOthers,
    ShowAll,
    Tool(EditorTool),
    Stair,
    Gizmo(GizmoMode),
    Space,
    SurfaceSnap,
    Nudge(IVec3),
    Focus,
    FocusAll,
    View(ViewMode),
    FloorsAbove,
    Inspector,
    Tab(Page),
    Panel(Panel),
    Script,
    Shadows,
    Grid,
    Cinematic,
    Capture,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Page {
    Details,
    Look,
    Output,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Panel {
    Levels,
    Building,
    Surfaces,
    Library,
    Materials,
    Placement,
    Modules,
}

/// A row of the table.
struct Entry {
    name: &'static str,
    keys: &'static str,
    /// `None` for what only the mouse or a held key does.
    action: Option<Action>,
    /// The keys are read by the tool itself, not by [`dispatch`].
    own: bool,
}

const fn does(name: &'static str, keys: &'static str, action: Action) -> Entry {
    Entry {
        name,
        keys,
        action: Some(action),
        own: false,
    }
}

/// As [`does`], for keys another system already reads.
const fn own(name: &'static str, keys: &'static str, action: Action) -> Entry {
    Entry {
        name,
        keys,
        action: Some(action),
        own: true,
    }
}

const fn note(name: &'static str, keys: &'static str) -> Entry {
    Entry {
        name,
        keys,
        action: None,
        own: true,
    }
}

/// Starts of names in [`TABLE`] with the words other programs use.
const OTHER_WORDS: &[(&str, &str)] = &[
    ("Block", "mass box solid extrude inset taper loop cut bevel"),
    ("Repeat", "array instances copies pattern"),
    ("Round", "bevel chamfer fillet"),
    ("Size", "scale resize"),
    ("Move", "translate position transform gizmo"),
    ("Rotate", "turn transform gizmo"),
    ("3D view", "perspective camera"),
    ("Saved groups", "modules assemblies components"),
    ("Edit points", "mesh vertex vertices polygon shape"),
];

/// What other programs call it, so a search for that finds it too.
fn other_words(name: &str) -> &'static str {
    OTHER_WORDS
        .iter()
        .find(|(start, _)| name.starts_with(start))
        .map_or("", |(_, words)| words)
}

const TABLE: &[(&str, &[Entry])] = {
    use Action as A;
    &[
        (
            "Draw",
            &[
                does("Select", "Q", A::Tool(EditorTool::Select)),
                does("Wall", "L", A::Tool(EditorTool::Wall)),
                does("Roof", "G", A::Tool(EditorTool::Roof)),
                own(
                    "Opening: windows and doors",
                    "O",
                    A::Tool(EditorTool::Opening),
                ),
                own(
                    "Roof part: dormers, chimneys",
                    "U",
                    A::Tool(EditorTool::RoofPart),
                ),
                own("Block: solid shapes", "M", A::Tool(EditorTool::Mass)),
                does("Stair", "S", A::Stair),
                own("Fence and railing", "P", A::Tool(EditorTool::Fence)),
                does("Paint materials on faces", "C", A::Tool(EditorTool::Paint)),
                does(
                    "Edit points, edges and faces",
                    "D",
                    A::Tool(EditorTool::Shape),
                ),
                own("Rounded edges", "B", A::Tool(EditorTool::Edge)),
                own("Repeat", "T", A::Tool(EditorTool::Array)),
                note("Choose the kind in the current tool", "1 – 6"),
                note("End or cancel", "Esc"),
            ],
        ),
        (
            "Change",
            &[
                own("Move", "W", A::Gizmo(GizmoMode::Translate)),
                own("Rotate", "E", A::Gizmo(GizmoMode::Rotate)),
                own("Size", "R", A::Gizmo(GizmoMode::Scale)),
                does("The world's directions or the object's own", "X", A::Space),
                does("Snap to surfaces", "V", A::SurfaceSnap),
                note("Smaller or larger snap step", "[  ]"),
                note("Move without snapping", "Hold Ctrl"),
                does("Nudge left", "Left", A::Nudge(IVec3::new(-1, 0, 0))),
                does("Nudge right", "Right", A::Nudge(IVec3::new(1, 0, 0))),
                does("Nudge away", "Up", A::Nudge(IVec3::new(0, 0, -1))),
                does("Nudge closer", "Down", A::Nudge(IVec3::new(0, 0, 1))),
                does(
                    "Raise, or make walls taller",
                    "Ctrl+Up",
                    A::Nudge(IVec3::new(0, 1, 0)),
                ),
                does(
                    "Lower, or make walls shorter",
                    "Ctrl+Down",
                    A::Nudge(IVec3::new(0, -1, 0)),
                ),
            ],
        ),
        (
            "Edit",
            &[
                own("Undo", "Ctrl+Z", A::Undo),
                own("Redo", "Ctrl+Y", A::Redo),
                does("Copy", "Ctrl+C", A::Copy),
                does("Cut", "Ctrl+X", A::Cut),
                does("Paste, also onto another floor", "Ctrl+V", A::Paste),
                own(
                    "Duplicate",
                    "Ctrl+D",
                    A::Edit(EditRequest::DuplicateSelected),
                ),
                note("Duplicate and place with the mouse", "Ctrl+Shift+D"),
                own("Delete", "Delete", A::Edit(EditRequest::DeleteSelected)),
                own("Group", "Ctrl+G", A::Edit(EditRequest::GroupSelected)),
                own(
                    "Ungroup",
                    "Ctrl+Shift+G",
                    A::Edit(EditRequest::UngroupSelected),
                ),
            ],
        ),
        (
            "Select and show",
            &[
                does("Select all", "Ctrl+A", A::SelectAll),
                does("Select similar", "Ctrl+Shift+A", A::SelectSimilar),
                does("Invert selection", "Ctrl+I", A::SelectInverse),
                does("Select nothing", "Ctrl+Q", A::SelectNone),
                note("Add to or remove from the selection", "Shift+Click"),
                does("Hide selection", "H", A::Hide),
                does("Hide everything else", "Shift+H", A::HideOthers),
                does("Show all", "Ctrl+H", A::ShowAll),
            ],
        ),
        (
            "View",
            &[
                note("Look around, fly with W A S D", "Right mouse"),
                own("Frame selection", "F", A::Focus),
                does("Frame everything", "Home", A::FocusAll),
                own("3D view", "Alt+G", A::View(ViewMode::Perspective)),
                own("Top", "Alt+J", A::View(ViewMode::Top)),
                own("Front", "Alt+H", A::View(ViewMode::Front)),
                own("Right", "Alt+K", A::View(ViewMode::Right)),
                note("Floor up, floor down", "Page Up / Page Down"),
                does("Show or hide floors above", "Shift+V", A::FloorsAbove),
                does("Light and shadow, or flat", "Shift+S", A::Shadows),
                does("Construction grid", "Shift+G", A::Grid),
                does("Cinematic look", "F10", A::Cinematic),
                does("Capture picture", "F9", A::Capture),
            ],
        ),
        (
            "Panels",
            &[
                does("Actions and shortcuts", "F1", A::Help),
                does("Asset library", "Ctrl+Space", A::Panel(Panel::Library)),
                does("Materials", "Ctrl+M", A::Panel(Panel::Materials)),
                does("Building levels", "Ctrl+L", A::Panel(Panel::Levels)),
                does(
                    "Floors, ceilings and roofs",
                    "Ctrl+F",
                    A::Panel(Panel::Surfaces),
                ),
                does("Building view", "Ctrl+Shift+B", A::Panel(Panel::Building)),
                does("Placement", "Ctrl+Shift+P", A::Panel(Panel::Placement)),
                does("Saved groups", "Ctrl+Shift+M", A::Panel(Panel::Modules)),
                does("Inspector", "F4", A::Inspector),
                does("Details", "F6", A::Tab(Page::Details)),
                does("Look", "F7", A::Tab(Page::Look)),
                does("Output: export and checks", "F8", A::Tab(Page::Output)),
                does("Python script", "F5", A::Script),
            ],
        ),
        (
            "Project",
            &[
                own("New", "Ctrl+N", A::File(FileCommand::New)),
                own("Open", "Ctrl+O", A::File(FileCommand::Open)),
                own("Save", "Ctrl+S", A::File(FileCommand::Save)),
                own("Save as", "Ctrl+Shift+S", A::File(FileCommand::SaveAs)),
            ],
        ),
    ]
};

fn entries() -> impl Iterator<Item = &'static Entry> {
    TABLE.iter().flat_map(|(_, rows)| rows.iter())
}

/// The shortcut shown for `action`.
pub(crate) fn keys_of(action: Action) -> &'static str {
    entries()
        .find(|e| e.action == Some(action))
        .map_or("", |e| e.keys)
}

/// The keys of an entry: Ctrl, Shift and the key itself.
fn binding(keys: &str) -> Option<(bool, bool, KeyCode)> {
    let (mut ctrl, mut shift, mut code) = (false, false, None);
    for part in keys.split('+') {
        match part {
            "Ctrl" => ctrl = true,
            "Shift" => shift = true,
            key => code = Some(key_code(key)?),
        }
    }
    Some((ctrl, shift, code?))
}

fn key_code(name: &str) -> Option<KeyCode> {
    use KeyCode::*;
    Some(match name {
        "A" => KeyA,
        "B" => KeyB,
        "C" => KeyC,
        "D" => KeyD,
        "F" => KeyF,
        "G" => KeyG,
        "H" => KeyH,
        "I" => KeyI,
        "L" => KeyL,
        "M" => KeyM,
        "P" => KeyP,
        "Q" => KeyQ,
        "S" => KeyS,
        "V" => KeyV,
        "X" => KeyX,
        "F1" => F1,
        "F4" => F4,
        "F5" => F5,
        "F6" => F6,
        "F7" => F7,
        "F8" => F8,
        "F9" => F9,
        "F10" => F10,
        "Home" => Home,
        "Space" => Space,
        "Left" => ArrowLeft,
        "Right" => ArrowRight,
        "Up" => ArrowUp,
        "Down" => ArrowDown,
        _ => return None,
    })
}

/// Actions waiting to run, the copied objects and the open list.
#[derive(Resource, Default)]
pub(crate) struct Actions {
    queue: Vec<Action>,
    pub(crate) help: bool,
    /// The search field takes the keyboard when the list opens.
    focus: bool,
    search: String,
    copied: Vec<ObjectSnapshot>,
    copied_level: u64,
    /// Pastes since the copy; each lands a step further from the original.
    pastes: u32,
}

impl Actions {
    pub(crate) fn request(&mut self, action: Action) {
        self.queue.push(action);
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn dispatch(
    keys: Res<ButtonInput<KeyCode>>,
    mouse: Res<ButtonInput<MouseButton>>,
    egui_input: Res<EguiWantsInput>,
    gizmo: Res<GizmoInteraction>,
    window: Single<&Window, With<PrimaryWindow>>,
    tool: Res<EditorTool>,
    (draw, edge, mass, scripts): (
        Res<WallDraw>,
        Res<EdgeTool>,
        Res<crate::mass::MassEdit>,
        Res<crate::script::Scripts>,
    ),
    mut actions: ResMut<Actions>,
) {
    if !window.focused
        || egui_input.wants_any_keyboard_input()
        || gizmo.is_dragging()
        || edge.modal()
        || mass.busy()
        || keys.any_pressed([KeyCode::AltLeft, KeyCode::AltRight])
        || mouse.any_pressed([MouseButton::Left, MouseButton::Right, MouseButton::Middle])
    {
        return;
    }
    let ctrl = keys.any_pressed([KeyCode::ControlLeft, KeyCode::ControlRight]);
    let shift = keys.any_pressed([KeyCode::ShiftLeft, KeyCode::ShiftRight]);
    for entry in entries().filter(|e| !e.own) {
        let (Some(action), Some((with_ctrl, with_shift, code))) =
            (entry.action, binding(entry.keys))
        else {
            continue;
        };
        if ctrl != with_ctrl || shift != with_shift || !keys.just_pressed(code) {
            continue;
        }
        // A wall being drawn ends with Esc, not by losing its tool.
        if draw.drawing() && action != Action::Help {
            continue;
        }
        // The open script editor runs its script with F5.
        if action == Action::Script && scripts.open {
            continue;
        }
        // The arrows move what is selected, in the Select tool.
        if matches!(action, Action::Nudge(_)) && *tool != EditorTool::Select {
            continue;
        }
        actions.request(action);
    }
}

/// Runs the requested actions with the whole world at hand.
pub(super) fn run(world: &mut World) {
    let queue = std::mem::take(&mut world.resource_mut::<Actions>().queue);
    for action in queue {
        perform(world, action);
    }
}

pub(super) fn waiting(actions: Res<Actions>) -> bool {
    !actions.queue.is_empty()
}

fn perform(world: &mut World, action: Action) {
    // While a shape is edited these mean its points, edges or faces.
    if *world.resource::<EditorTool>() == EditorTool::Shape {
        use crate::shape::Choice;
        let choice = match action {
            Action::SelectAll => Some(Choice::All),
            Action::SelectInverse => Some(Choice::Others),
            Action::SelectNone => Some(Choice::Nothing),
            _ => None,
        };
        if let Some(choice) = choice {
            crate::shape::pick(world, choice);
            return;
        }
    }
    match action {
        Action::Help => {
            let mut actions = world.resource_mut::<Actions>();
            actions.help = !actions.help;
            actions.focus = actions.help;
        }
        Action::File(command) => world
            .resource_mut::<crate::project::Project>()
            .shortcut(command),
        Action::Undo => {
            world.write_message(HistoryRequest::Undo);
        }
        Action::Redo => {
            world.write_message(HistoryRequest::Redo);
        }
        Action::Edit(request) => {
            world.write_message(request);
        }
        Action::Copy => {
            copy(world);
        }
        Action::Cut => {
            if copy(world) {
                world.write_message(EditRequest::DeleteSelected);
            }
        }
        Action::Paste => paste(world),
        Action::SelectAll => {
            let all = selectable(world);
            select(world, &all);
        }
        Action::SelectInverse => {
            let chosen = selected(world);
            let rest: Vec<_> = selectable(world)
                .into_iter()
                .filter(|e| !chosen.contains(e))
                .collect();
            select(world, &rest);
        }
        Action::SelectNone => select(world, &[]),
        Action::SelectSimilar => {
            let kinds: Vec<_> = selected(world).iter().map(|e| kind(world, *e)).collect();
            let same: Vec<_> = selectable(world)
                .into_iter()
                .filter(|e| kinds.contains(&kind(world, *e)))
                .collect();
            if !kinds.is_empty() {
                select(world, &same);
            }
        }
        Action::Hide | Action::HideOthers => {
            let chosen = selected(world);
            if chosen.is_empty() {
                return;
            }
            let hide: Vec<ObjectId> = if action == Action::Hide {
                chosen
            } else {
                selectable(world)
                    .into_iter()
                    .filter(|e| !chosen.contains(e))
                    .collect()
            }
            .iter()
            .filter_map(|e| world.get::<ObjectId>(*e).copied())
            .collect();
            world.resource_mut::<crate::building::Building>().hide(hide);
        }
        Action::ShowAll => world.resource_mut::<crate::building::Building>().show_all(),
        Action::Tool(tool) => choose(world, tool),
        Action::Stair => {
            choose(world, EditorTool::Mass);
            let mut defaults = world.resource_mut::<MassDefaults>();
            defaults.inspect = false;
            defaults.shape = MassShape::Stair;
        }
        Action::Gizmo(mode) => {
            choose(world, EditorTool::Select);
            world.insert_resource(mode);
        }
        Action::Space => {
            let mut space = world.resource_mut::<GizmoSpace>();
            *space = match *space {
                GizmoSpace::World => GizmoSpace::Local,
                GizmoSpace::Local => GizmoSpace::World,
            };
        }
        Action::SurfaceSnap => {
            let mut snapping = world.resource_mut::<Snapping>();
            snapping.surface = !snapping.surface;
        }
        Action::Nudge(by) => nudge(world, by),
        Action::Focus | Action::FocusAll => {
            world.write_message(crate::navigation::FrameRequest {
                all: action == Action::FocusAll,
            });
        }
        Action::View(mode) => {
            world.write_message(ViewRequest(mode));
        }
        Action::FloorsAbove => {
            let mut levels = world.resource_mut::<Levels>();
            levels.show_above = !levels.show_above;
        }
        Action::Inspector => {
            let mut layout = world.resource_mut::<WorkspaceLayout>();
            layout.toggle_inspector();
        }
        Action::Tab(page) => {
            let mut layout = world.resource_mut::<WorkspaceLayout>();
            layout.tab = match page {
                Page::Details => DockTab::Details,
                Page::Look => DockTab::Look,
                Page::Output => DockTab::Output,
            };
            layout.show_inspector();
            layout.hide_details = false;
            world.resource_mut::<crate::surfaces::SurfacePanel>().open = false;
        }
        Action::Panel(panel) => toggle(world, panel),
        Action::Script => {
            let mut scripts = world.resource_mut::<crate::script::Scripts>();
            scripts.open = !scripts.open;
        }
        Action::Shadows => {
            let mut display = world.resource_mut::<crate::rendering::DisplaySettings>();
            display.shadows = !display.shadows;
        }
        Action::Grid => {
            let mut grid = world.resource_mut::<crate::grid::GridView>();
            grid.shown = !grid.shown;
        }
        Action::Cinematic => {
            let mut display = *world.resource::<crate::rendering::DisplaySettings>();
            let mut look = world.resource_mut::<crate::look::Look>();
            let on = !look.shown(Some(&display));
            look.show(on, &mut display);
            world
                .resource_mut::<crate::rendering::DisplaySettings>()
                .set_if_neq(display);
        }
        Action::Capture => world.resource_mut::<crate::look::Capture>().requested = true,
    }
}

/// Picks a tool as its button in the dock does. Its own key puts it away.
fn choose(world: &mut World, tool: EditorTool) {
    let current = *world.resource::<EditorTool>();
    let next = if current == tool && tool != EditorTool::Mass {
        EditorTool::Select
    } else {
        tool
    };
    world.insert_resource(next);
    world.resource_mut::<crate::surfaces::SurfacePanel>().open = false;
    if next == EditorTool::Roof {
        let mut layout = world.resource_mut::<WorkspaceLayout>();
        layout.tab = DockTab::Details;
        layout.show_inspector();
    }
}

fn toggle(world: &mut World, panel: Panel) {
    let flip = |open: &mut bool| *open = !*open;
    match panel {
        Panel::Levels => flip(&mut world.resource_mut::<crate::levels::LevelPanel>().open),
        Panel::Building => flip(&mut world.resource_mut::<crate::building::Building>().open),
        Panel::Surfaces => {
            flip(&mut world.resource_mut::<crate::surfaces::SurfacePanel>().open);
            if world.resource::<crate::surfaces::SurfacePanel>().open {
                if *world.resource::<EditorTool>() == EditorTool::Roof {
                    world.insert_resource(EditorTool::Select);
                }
            }
        }
        Panel::Library => flip(&mut world.resource_mut::<crate::library::Library>().open),
        Panel::Materials => {
            flip(
                &mut world
                    .resource_mut::<crate::materials::MaterialLibrary>()
                    .open,
            );
        }
        Panel::Placement => flip(
            &mut world
                .resource_mut::<crate::placement::PlacementSettings>()
                .open,
        ),
        Panel::Modules => flip(&mut world.resource_mut::<crate::modules::AssemblyLibrary>().open),
    }
}

// ---------------------------------------------------------------- selection

fn selected(world: &mut World) -> Vec<Entity> {
    let mut query = world.query_filtered::<(Entity, &Selected), With<ObjectId>>();
    let mut found: Vec<_> = query.iter(world).map(|(e, s)| (s.0, e)).collect();
    found.sort_unstable();
    found.into_iter().map(|(_, e)| e).collect()
}

/// The visible objects a click could select: not the ground, not what is
/// inside a group.
fn selectable(world: &mut World) -> Vec<Entity> {
    let mut query = world.query_filtered::<(Entity, &ObjectId, Option<&ChildOf>, &InheritedVisibility), (
        Without<Ground>,
        Without<ArrayMember>,
    )>();
    let mut found: Vec<_> = query
        .iter(world)
        .filter(|(_, _, parent, visible)| {
            visible.get() && parent.is_none_or(|p| world.get::<ObjectId>(p.parent()).is_none())
        })
        .map(|(e, id, ..)| (*id, e))
        .collect();
    found.sort_unstable();
    found.into_iter().map(|(_, e)| e).collect()
}

fn select(world: &mut World, entities: &[Entity]) {
    for entity in selected(world) {
        world.entity_mut(entity).remove::<Selected>();
    }
    for entity in entities {
        let mark = world.resource_mut::<SelectionCounter>().next();
        world.entity_mut(*entity).insert(mark);
    }
}

/// What "similar" compares.
#[derive(PartialEq)]
enum Kind {
    Wall,
    Surface(bool, bool),
    Ornament,
    Mass,
    Fixture,
    Fence,
    Light,
    Camera,
    /// Placed models, by their mesh.
    Model(Option<AssetId<Mesh>>),
}

fn kind(world: &World, entity: Entity) -> Kind {
    let e = world.entity(entity);
    if e.contains::<Wall>() {
        Kind::Wall
    } else if let Some(s) = e.get::<crate::surfaces::Surface>() {
        Kind::Surface(s.ceiling, s.roof)
    } else if let Some(m) = e.get::<crate::mass::Mass>() {
        if m.ornament.is_some() {
            Kind::Ornament
        } else {
            Kind::Mass
        }
    } else if e.contains::<crate::walls::fixtures::WallFixture>() {
        Kind::Fixture
    } else if e.contains::<crate::paths::FencePath>() {
        Kind::Fence
    } else if e.contains::<crate::lighting::SceneLight>() {
        Kind::Light
    } else if e.contains::<crate::cameras::SceneCamera>() {
        Kind::Camera
    } else {
        Kind::Model(first_mesh(world, entity))
    }
}

fn first_mesh(world: &World, entity: Entity) -> Option<AssetId<Mesh>> {
    if let Some(mesh) = world.get::<Mesh3d>(entity) {
        return Some(mesh.0.id());
    }
    world
        .get::<Children>(entity)?
        .iter()
        .find_map(|child| first_mesh(world, child))
}

// ---------------------------------------------------------------- clipboard

/// The selected objects with everything under them, topmost first.
fn snapshots(world: &mut World) -> Vec<ObjectSnapshot> {
    let chosen = selected(world);
    let roots: Vec<_> = chosen
        .iter()
        .copied()
        .filter(|e| {
            let mut up = world.get::<ChildOf>(*e).map(ChildOf::parent);
            while let Some(parent) = up {
                if chosen.contains(&parent) {
                    return false;
                }
                up = world.get::<ChildOf>(parent).map(ChildOf::parent);
            }
            true
        })
        .collect();
    let mut query = world.query::<history::SnapshotItem>();
    let query = query.query(world);
    let mut out = Vec::new();
    for root in roots {
        history::snapshot_tree(root, &query, &mut out);
    }
    out
}

fn copy(world: &mut World) -> bool {
    let copied = snapshots(world);
    if copied.is_empty() {
        return false;
    }
    let level = world.resource::<Levels>().active;
    let mut actions = world.resource_mut::<Actions>();
    actions.copied = copied;
    actions.copied_level = level;
    actions.pastes = 0;
    true
}

/// Puts copies in the scene: beside the original on the same floor, right
/// above it on another.
fn paste(world: &mut World) {
    let actions = world.resource_mut::<Actions>();
    if actions.copied.is_empty() {
        return;
    }
    let copied = actions.copied.clone();
    let from = actions.copied_level;
    let levels = world.resource::<Levels>();
    let to = levels.active;
    let floor = |id| {
        levels
            .rows
            .iter()
            .find(|r| r.id == id)
            .map_or(levels.current().elevation, |r| r.elevation)
    };
    let offset = if to == from {
        let mut actions = world.resource_mut::<Actions>();
        actions.pastes += 1;
        Vec3::new(1.0, 0.0, 1.0) * actions.pastes as f32
    } else {
        Vec3::Y * (floor(to) - floor(from))
    };
    let remap: HashMap<ObjectId, ObjectId> = copied
        .iter()
        .map(|s| (s.id, world.resource_mut::<ObjectIds>().next()))
        .collect();
    let mut copies = Vec::new();
    let mut tops = Vec::new();
    for mut s in copied {
        // What sits on or follows walls comes along with them only.
        if s.fixture
            .as_ref()
            .is_some_and(|f| !remap.contains_key(&f.host))
            || s.surface
                .as_ref()
                .is_some_and(|s| s.source.iter().any(|w| !remap.contains_key(w)))
        {
            continue;
        }
        s.id = remap[&s.id];
        let inside = s.parent.and_then(|p| remap.get(&p)).copied();
        if inside.is_none() {
            // The parent may be gone, or on another floor.
            s.parent = None;
            tops.push(s.id);
            crate::commands::shift_copy(&mut s, offset);
        } else {
            s.parent = inside;
        }
        if let Some(f) = &mut s.fixture {
            f.host = remap[&f.host];
        }
        if let Some(surface) = &mut s.surface {
            for wall in &mut surface.source {
                *wall = remap[wall];
            }
            surface.source.sort();
        }
        if to != from {
            set_level(&mut s, to);
        }
        copies.push(s);
    }
    crate::copies::rebind(&mut copies, &remap);
    if copies.is_empty() {
        return;
    }
    let label = match copies.len() {
        1 => "Paste".to_owned(),
        n => format!("Paste {n} objects"),
    };
    record(world, label, vec![Change::Create(copies)]);
    let found = by_id(world, &tops);
    select(world, &found);
}

fn set_level(s: &mut ObjectSnapshot, level: u64) {
    if let Some(w) = &mut s.wall {
        w.level = level;
    }
    if let Some(v) = &mut s.surface {
        v.level = level;
    }
    if let Some(m) = &mut s.mass {
        m.level = level;
    }
    if let Some(f) = &mut s.fixture {
        f.level = level;
    }
    if let Some(p) = &mut s.fence {
        p.level = level;
    }
    if let Some(i) = &mut s.instance {
        i.level = level;
    }
}

fn by_id(world: &mut World, ids: &[ObjectId]) -> Vec<Entity> {
    let ids: HashSet<_> = ids.iter().copied().collect();
    let mut query = world.query::<(Entity, &ObjectId)>();
    query
        .iter(world)
        .filter(|(_, id)| ids.contains(id))
        .map(|(e, _)| e)
        .collect()
}

fn record(world: &mut World, label: impl Into<String>, changes: Vec<Change>) {
    if changes.is_empty() {
        return;
    }
    history::apply_changes(world, &changes, true);
    world
        .resource_mut::<History>()
        .record(history::Transaction::new(label, changes));
}

// ---------------------------------------------------------------- nudging

/// Moves the selection one snap step the way the arrow points on screen.
/// Up and down make walls taller or shorter and move everything else.
fn nudge(world: &mut World, by: IVec3) {
    let step = world
        .resource::<Snapping>()
        .translate_step()
        .unwrap_or(0.01);
    let mut camera =
        world.query_filtered::<&GlobalTransform, With<crate::camera::ViewportCamera>>();
    let Ok(view) = camera.single(world) else {
        return;
    };
    let offset = along_view(view.right().as_vec3(), by) * step;
    let before = snapshots(world);
    let roots: HashSet<ObjectId> = {
        let inside: HashSet<_> = before.iter().map(|s| s.id).collect();
        before
            .iter()
            .filter(|s| s.parent.is_none_or(|p| !inside.contains(&p)))
            .map(|s| s.id)
            .collect()
    };
    let mut changes = Vec::new();
    let mut moved = Vec::new();
    for s in before.iter().filter(|s| roots.contains(&s.id)) {
        let id = s.id;
        if let Some(wall) = s.wall {
            let mut after = wall;
            after.height = (wall.height + offset.y).max(0.05);
            after.start += offset.xz();
            after.end += offset.xz();
            moved.push((id, wall, after));
        } else if let Some(fence) = &s.fence {
            let mut after = fence.clone();
            after.points.iter_mut().for_each(|p| *p += offset.xz());
            after.elevation += offset.y;
            changes.push(Change::FencePath {
                id,
                before: fence.clone(),
                after,
            });
        } else if let Some(surface) = &s.surface {
            let mut after = surface.clone();
            after.elevation += offset.y;
            if surface.source.is_empty() {
                for p in after
                    .polygon
                    .iter_mut()
                    .chain(after.holes.iter_mut().flatten())
                {
                    *p += offset.xz();
                }
            }
            if after != *surface {
                changes.push(Change::Surface {
                    id,
                    before: surface.clone(),
                    after,
                });
            }
        } else if s.fixture.is_none() {
            let parent = s.parent.and_then(|p| by_id(world, &[p]).first().copied());
            let turn = parent
                .and_then(|p| world.get::<GlobalTransform>(p))
                .map_or(Transform::IDENTITY, GlobalTransform::compute_transform);
            let mut after = s.transform;
            after.translation += turn.rotation.inverse() * offset / turn.scale;
            changes.push(Change::Transform {
                id,
                before: s.transform,
                after,
            });
        }
    }
    if !moved.is_empty() {
        // Walls joined to the moved ones stay joined.
        let mut query = world.query::<(&ObjectId, &Wall)>();
        for (id, wall) in query.iter(world) {
            let after = match moved.iter().find(|(m, ..)| m == id) {
                Some((.., after)) => *after,
                None => {
                    let level: Vec<(Wall, Wall)> = moved
                        .iter()
                        .filter(|(_, w, _)| w.level == wall.level)
                        .map(|(_, b, a)| (*b, *a))
                        .collect();
                    crate::walls::follow(*wall, &level)
                }
            };
            if after != *wall && crate::walls::geometry::is_valid(&after) {
                changes.push(Change::Wall {
                    id: *id,
                    before: *wall,
                    after,
                });
            }
        }
    }
    record(world, "Nudge", changes);
}

/// The world direction of an arrow key: along the axis nearest to the way
/// it points on screen.
fn along_view(right: Vec3, by: IVec3) -> Vec3 {
    let right = if right.x.abs() >= right.z.abs() {
        Vec3::X * right.x.signum()
    } else {
        Vec3::Z * right.z.signum()
    };
    let closer = right.cross(Vec3::Y);
    right * by.x as f32 + Vec3::Y * by.y as f32 + closer * by.z as f32
}

// ---------------------------------------------------------------- the list

/// The searchable list of every action with its keys. A click runs it.
pub(super) fn list(
    mut contexts: EguiContexts,
    mut actions: ResMut<Actions>,
    capture: Res<crate::look::Capture>,
    mut glass: ResMut<crate::glass::GlassSurfaces>,
) -> Result {
    if !actions.help || capture.hiding() {
        return Ok(());
    }
    const TITLE: &str = "Actions and shortcuts";
    let ctx = contexts.ctx_mut()?;
    let mut open = !chrome::take_evicted(ctx, TITLE);
    let actions = &mut *actions;
    let mut chosen = None;
    let frame = chrome::safe_window(ctx, TITLE, 440.0, true)
        .frame(chrome::glass_window_frame())
        .open(&mut open)
        .default_width(410.0)
        .show(ctx, |ui| {
            let field = ui.add(
                egui::TextEdit::singleline(&mut actions.search)
                    .margin(egui::Margin::symmetric(8, 5))
                    .hint_text("What do you want to do?")
                    .desired_width(f32::INFINITY),
            );
            if std::mem::take(&mut actions.focus) {
                field.request_focus();
            }
            let enter = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            let search = actions.search.trim().to_lowercase();
            let fits = |group: &str, e: &Entry| {
                search.split_whitespace().all(|word| {
                    [e.name, e.keys, group, other_words(e.name)]
                        .iter()
                        .any(|text| text.to_lowercase().contains(word))
                })
            };
            egui::ScrollArea::vertical()
                .max_height((ui.ctx().viewport_rect().height() - 240.0).clamp(200.0, 620.0))
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 1.0;
                    for (group, rows) in TABLE {
                        let mut heading = false;
                        for entry in rows.iter().filter(|e| fits(group, e)) {
                            if !std::mem::replace(&mut heading, true) {
                                chrome::section(ui, group);
                            }
                            if enter && chosen.is_none() {
                                chosen = entry.action;
                            }
                            if chrome::key_row(ui, entry.name, entry.keys, entry.action.is_some()) {
                                chosen = entry.action;
                            }
                        }
                    }
                });
        });
    if let Some(frame) = frame {
        glass.push_logical(
            frame.response.rect,
            f32::from(chrome::PANEL_RADIUS),
            crate::glass::GlassKind::Sheet,
            ctx.pixels_per_point(),
        );
    }
    actions.help = open && !ctx.input(|i| i.key_pressed(egui::Key::Escape));
    if let Some(action) = chosen {
        actions.search.clear();
        actions.help = false;
        if action != Action::Help {
            actions.request(action);
        }
    }
    Ok(())
}

/// The first steps of a building, for an empty inspector.
pub(super) fn guide(ui: &mut egui::Ui, actions: &mut Actions) {
    chrome::section(ui, "Make a building");
    chrome::card(ui, |ui| {
        for (name, action) in [
            ("1  Draw walls", Action::Tool(EditorTool::Wall)),
            (
                "2  Cut windows and doors",
                Action::Tool(EditorTool::Opening),
            ),
            ("3  Put a roof on", Action::Tool(EditorTool::Roof)),
            ("4  Paint on materials", Action::Tool(EditorTool::Paint)),
            ("5  Add furniture", Action::Panel(Panel::Library)),
            ("6  Set the light", Action::Tab(Page::Look)),
        ] {
            if chrome::key_row(ui, name, keys_of(action), true) {
                actions.request(action);
            }
        }
    });
    chrome::section(ui, "Look around");
    chrome::card(ui, |ui| {
        for (name, keys) in [
            ("Turn, and fly with W A S D", "Right mouse"),
            ("Slide the view", "Middle mouse"),
            ("Come closer", "Wheel"),
            ("Select several", "Shift+Click"),
        ] {
            chrome::key_row(ui, name, keys, false);
        }
        if chrome::key_row(ui, "Everything else", "F1", true) {
            actions.request(Action::Help);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_of_other_programs_lead_to_an_action() {
        for (start, words) in OTHER_WORDS {
            let named = |e: &&Entry| e.name.starts_with(start) && e.action.is_some();
            let entry = entries().find(named);
            assert_eq!(entry.map(|e| other_words(e.name)), Some(*words), "{start}");
        }
    }

    #[test]
    fn every_shortcut_is_readable_and_used_once() {
        let mut seen = HashSet::new();
        for entry in entries().filter(|e| e.action.is_some()) {
            assert!(seen.insert(entry.keys), "{} is used twice", entry.keys);
            if !entry.own {
                assert!(binding(entry.keys).is_some(), "{}", entry.keys);
            }
        }
    }

    #[test]
    fn arrows_follow_the_view() {
        let away = IVec3::new(0, 0, -1);
        // Looking along -Z, then along +X.
        assert_eq!(along_view(Vec3::X, away), Vec3::NEG_Z);
        assert_eq!(along_view(Vec3::Z, away), Vec3::X);
        assert_eq!(along_view(Vec3::Z, IVec3::X), Vec3::Z);
    }
}
