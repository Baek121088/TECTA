//! Bounded undo/redo history of scene edits.
//!
//! Every edit is recorded as a [`Transaction`] of [`Change`]s that name
//! objects by their stable [`ObjectId`], never by `Entity`, so deleting and
//! restoring an object keeps it addressable. A continuous drag (gizmo or
//! numeric field) is recorded once, when it ends. Ctrl+Z undoes; Ctrl+Y or
//! Ctrl+Shift+Z redoes. Delete removes the selection and Ctrl+D duplicates
//! it (Unreal-style), both undoable.

use std::collections::{HashMap, VecDeque};

use bevy::ecs::query::QueryData;
use bevy::ecs::system::SystemState;
use bevy::prelude::*;
use bevy_egui::input::EguiWantsInput;

use crate::gizmo::GizmoInteraction;
use crate::mass::panels::WallPanels;
use crate::scene::{ObjectId, ObjectIds};
use crate::selection::{Selected, SelectionCounter};
use crate::surfaces::Surface;
use crate::walls::Wall;

/// Oldest transactions are dropped beyond this many.
pub const MAX_TRANSACTIONS: usize = 100;

pub struct HistoryPlugin;

impl Plugin for HistoryPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<History>()
            .add_message::<HistoryRequest>()
            .add_message::<EditRequest>()
            .add_systems(
                Update,
                (shortcuts, apply_edit_requests, apply_history_requests)
                    .chain()
                    .after(crate::walls::WallEditSystems),
            );
    }
}

/// Everything needed to rebuild a deleted object exactly, under its own id.
#[derive(Clone, Debug, Default)]
pub struct ObjectSnapshot {
    pub id: ObjectId,
    pub name: Option<Name>,
    pub transform: Transform,
    pub mesh: Option<Handle<Mesh>>,
    pub material: Option<Handle<StandardMaterial>>,
    pub parent: Option<ObjectId>,
    /// Wall data; a wall's mesh is regenerated from it, never stored.
    pub wall: Option<Wall>,
    pub panels: Option<WallPanels>,
    pub surface: Option<Surface>,
    pub instance: Option<crate::library::Instance>,
    /// Mass data; its mesh is regenerated from it, never stored.
    pub mass: Option<crate::mass::Mass>,
    /// Wall-attached window or door data; meshes and wall cuts regenerate.
    pub fixture: Option<crate::walls::fixtures::WallFixture>,
    /// Parametric fence or railing path; meshes and instanced pieces regenerate.
    pub fence: Option<crate::paths::FencePath>,
    pub cloth: Option<Box<crate::cloth::Snapshot>>,
    /// Reusable PBR material slot assignments (per-face + UV transforms).
    pub materials: Option<crate::materials::MaterialSlots>,
    /// Explicit metric UV regeneration flag for imported assets.
    pub auto_uv: Option<crate::uv::AutoUv>,
    /// Interior placement alignment mode and offsets.
    pub placement: Option<crate::placement::Placement>,
    /// Marks a scene group container created via Group (`Ctrl+G`).
    pub group: bool,
    /// Placeable scene light parameters; Bevy light components and proxy mesh regenerate.
    pub light: Option<crate::lighting::SceneLight>,
    /// Placeable cinematic camera parameters; Camera3d, Projection and proxy mesh regenerate.
    pub camera: Option<crate::cameras::SceneCamera>,
    /// Editable smart array; its generated members regenerate and are never stored.
    pub smart_array: Option<Box<crate::modules::SmartArray>>,
}

#[derive(Clone, Debug)]
#[allow(clippy::large_enum_variant)]
pub enum Change {
    /// A smart array parameter edit (count, spacing, mirror plane or kind).
    SmartArray {
        id: ObjectId,
        before: crate::modules::SmartArray,
        after: crate::modules::SmartArray,
    },
    Cloth {
        id: ObjectId,
        before: crate::cloth::State,
        after: crate::cloth::State,
    },
    Levels {
        before: crate::levels::Levels,
        after: crate::levels::Levels,
    },
    Surface {
        id: ObjectId,
        before: Surface,
        after: Surface,
    },
    Fixture {
        id: ObjectId,
        before: crate::walls::fixtures::WallFixture,
        after: crate::walls::fixtures::WallFixture,
    },
    FencePath {
        id: ObjectId,
        before: crate::paths::FencePath,
        after: crate::paths::FencePath,
    },
    Materials {
        id: ObjectId,
        before: Option<crate::materials::MaterialSlots>,
        after: crate::materials::MaterialSlots,
    },
    AutoUv {
        id: ObjectId,
        before: crate::uv::AutoUv,
        after: crate::uv::AutoUv,
    },
    Placement {
        id: ObjectId,
        before: Option<crate::placement::Placement>,
        after: Option<crate::placement::Placement>,
    },
    Reparent {
        id: ObjectId,
        before_parent: Option<ObjectId>,
        before_transform: Transform,
        after_parent: Option<ObjectId>,
        after_transform: Transform,
    },
    /// A local transform edit (gizmo drag or Details field).
    Transform {
        id: ObjectId,
        before: Transform,
        after: Transform,
    },
    /// A wall parameter or endpoint edit.
    Wall {
        id: ObjectId,
        before: Wall,
        after: Wall,
    },
    WallPanels {
        id: ObjectId,
        before: WallPanels,
        after: WallPanels,
    },
    /// A mass face operation.
    Mass {
        id: ObjectId,
        before: crate::mass::Mass,
        after: crate::mass::Mass,
    },
    /// A placeable scene light parameter edit.
    Light {
        id: ObjectId,
        before: crate::lighting::SceneLight,
        after: crate::lighting::SceneLight,
    },
    /// A placeable cinematic camera parameter edit.
    Camera {
        id: ObjectId,
        before: crate::cameras::SceneCamera,
        after: crate::cameras::SceneCamera,
    },
    /// A material definition created (`before` is `None`), edited or
    /// deleted (`after` is `None`) in the material library.
    Material {
        before: Option<Box<crate::materials::PbrMaterial>>,
        after: Option<Box<crate::materials::PbrMaterial>>,
    },
    /// Objects created, parents before children.
    Create(Vec<ObjectSnapshot>),
    /// Objects deleted, parents before children.
    Delete(Vec<ObjectSnapshot>),
}

#[derive(Clone, Debug)]
pub struct Transaction {
    pub label: String,
    pub changes: Vec<Change>,
}

impl Transaction {
    pub fn new(label: impl Into<String>, changes: Vec<Change>) -> Self {
        Self {
            label: label.into(),
            changes,
        }
    }
}

#[derive(Resource, Default)]
pub struct History {
    undo: VecDeque<Transaction>,
    redo: Vec<Transaction>,
    /// While a script runs: every edit made meanwhile, by the script or by
    /// hand, in order. They become one step, or are all taken back.
    held: Option<Vec<Change>>,
}

impl History {
    /// Records an edit that has already been applied. Empty transactions are
    /// ignored; any new edit clears the redo stack.
    pub fn record(&mut self, transaction: Transaction) {
        if transaction.changes.is_empty() {
            return;
        }
        if let Some(held) = &mut self.held {
            held.extend(transaction.changes);
            return;
        }
        self.undo.push_back(transaction);
        if self.undo.len() > MAX_TRANSACTIONS {
            self.undo.pop_front();
        }
        self.redo.clear();
    }

    /// Starts keeping what is recorded instead of making steps of it.
    pub(crate) fn hold(&mut self) {
        self.held = Some(Vec::new());
    }

    /// Ends [`History::hold`] with what was recorded meanwhile.
    pub(crate) fn release(&mut self) -> Vec<Change> {
        self.held.take().unwrap_or_default()
    }

    /// Offers a reverted script run to Redo. It takes the place of the older
    /// redo steps, which were not recorded against its result.
    pub(crate) fn shelve(&mut self, transaction: Transaction) {
        if !transaction.changes.is_empty() {
            self.redo = vec![transaction];
        }
    }

    pub fn undo_label(&self) -> Option<&str> {
        self.undo.back().map(|t| t.label.as_str())
    }

    pub fn redo_label(&self) -> Option<&str> {
        self.redo.last().map(|t| t.label.as_str())
    }

    /// The labels of the steps undo would take, the next one first.
    pub(crate) fn undo_labels(&self) -> Vec<String> {
        self.undo.iter().rev().map(|t| t.label.clone()).collect()
    }

    /// The labels of the steps redo would take, the next one first.
    pub(crate) fn redo_labels(&self) -> Vec<String> {
        self.redo.iter().rev().map(|t| t.label.clone()).collect()
    }

    #[cfg(test)]
    fn counts(&self) -> (usize, usize) {
        (self.undo.len(), self.redo.len())
    }
}

#[derive(Message, Clone, Copy, PartialEq, Eq, Debug)]
pub enum HistoryRequest {
    Undo,
    Redo,
}

#[derive(Message, Clone, Copy, PartialEq, Eq, Debug)]
pub enum EditRequest {
    DeleteSelected,
    DuplicateSelected,
    GroupSelected,
    UngroupSelected,
}

fn shortcuts(
    keys: Res<ButtonInput<KeyCode>>,
    mouse: Res<ButtonInput<MouseButton>>,
    egui_input: Res<EguiWantsInput>,
    gizmo: Res<GizmoInteraction>,
    tool: Option<Res<crate::walls::EditorTool>>,
    mut history: MessageWriter<HistoryRequest>,
    mut edits: MessageWriter<EditRequest>,
) {
    // Text fields keep their own keys; no edits mid-drag or mid-flight.
    if egui_input.wants_any_keyboard_input()
        || gizmo.is_dragging()
        || mouse.any_pressed([MouseButton::Left, MouseButton::Right, MouseButton::Middle])
    {
        return;
    }
    let ctrl = keys.any_pressed([KeyCode::ControlLeft, KeyCode::ControlRight]);
    let shift = keys.any_pressed([KeyCode::ShiftLeft, KeyCode::ShiftRight]);
    if ctrl && keys.just_pressed(KeyCode::KeyZ) {
        history.write(if shift {
            HistoryRequest::Redo
        } else {
            HistoryRequest::Undo
        });
    }
    if ctrl && keys.just_pressed(KeyCode::KeyY) {
        history.write(HistoryRequest::Redo);
    }
    if ctrl && !shift && keys.just_pressed(KeyCode::KeyD) {
        edits.write(EditRequest::DuplicateSelected);
    }
    if ctrl && keys.just_pressed(KeyCode::KeyG) {
        edits.write(if shift {
            EditRequest::UngroupSelected
        } else {
            EditRequest::GroupSelected
        });
    }
    // The Opening, Roof part and Shape tools' Delete removes the picked
    // opening, part or faces, not the whole object.
    if !ctrl
        && keys.just_pressed(KeyCode::Delete)
        && tool.is_none_or(|t| {
            !matches!(
                *t,
                crate::walls::EditorTool::Opening
                    | crate::walls::EditorTool::RoofPart
                    | crate::walls::EditorTool::Shape
            )
        })
    {
        edits.write(EditRequest::DeleteSelected);
    }
}

/// Scene objects as snapshots see them.
#[derive(QueryData)]
pub(crate) struct SnapshotItem {
    pub entity: Entity,
    pub id: &'static ObjectId,
    pub name: Option<&'static Name>,
    pub transform: &'static Transform,
    pub mesh: Option<&'static Mesh3d>,
    pub material: Option<&'static MeshMaterial3d<StandardMaterial>>,
    pub child_of: Option<&'static ChildOf>,
    pub children: Option<&'static Children>,
    pub wall: Option<&'static Wall>,
    pub surface: Option<&'static Surface>,
    pub instance: Option<&'static crate::library::Instance>,
    pub original: Option<&'static crate::rendering::OriginalMaterial>,
    pub restorable: Option<&'static crate::materials::RestorableMaterial>,
    pub mass: Option<&'static crate::mass::Mass>,
    pub panels: Option<&'static WallPanels>,
    pub fixture: Option<&'static crate::walls::fixtures::WallFixture>,
    pub fence: Option<&'static crate::paths::FencePath>,
    pub cloth: Option<&'static crate::cloth::Cloth>,
    pub materials: Option<&'static crate::materials::MaterialSlots>,
    pub auto_uv: Option<&'static crate::uv::AutoUv>,
    pub placement: Option<&'static crate::placement::Placement>,
    pub group: Has<crate::placement::Group>,
    pub light: Option<&'static crate::lighting::SceneLight>,
    pub camera: Option<&'static crate::cameras::SceneCamera>,
    pub smart_array: Option<&'static crate::modules::SmartArray>,
    pub array_member: Has<crate::modules::ArrayMember>,
}

/// Snapshots `entity` and its object descendants, parents first.
pub(crate) fn snapshot_tree(
    entity: Entity,
    objects: &Query<SnapshotItem>,
    out: &mut Vec<ObjectSnapshot>,
) {
    snapshot_tree_inner(entity, objects, out, true);
}

/// Like [`snapshot_tree`] but also captures generated smart-array members.
pub(crate) fn snapshot_tree_with_members(
    entity: Entity,
    objects: &Query<SnapshotItem>,
    out: &mut Vec<ObjectSnapshot>,
) {
    snapshot_tree_inner(entity, objects, out, false);
}

fn snapshot_tree_inner(
    entity: Entity,
    objects: &Query<SnapshotItem>,
    out: &mut Vec<ObjectSnapshot>,
    skip_members: bool,
) {
    let Ok(item) = objects.get(entity) else {
        return;
    };
    // Smart arrays regenerate their members from `source`; never store them.
    if skip_members && item.array_member {
        return;
    }
    let generated = item.wall.is_some()
        || item.surface.is_some()
        || item.mass.is_some()
        || item.fixture.is_some()
        || item.fence.is_some()
        || item.light.is_some()
        || item.camera.is_some();
    out.push(ObjectSnapshot {
        id: *item.id,
        name: item.name.cloned(),
        transform: *item.transform,
        // Parametric objects rebuild their own mesh; sharing one would couple copies.
        mesh: item
            .mesh
            .filter(|_| !generated && item.cloth.is_none())
            .map(|m| m.0.clone()),
        // What it is under the materials assigned to it, which come along.
        material: item
            .restorable
            .filter(|_| item.materials.is_some_and(|m| !m.is_empty()))
            .map(|m| &m.0)
            .or_else(|| item.original.map(|m| &m.0))
            .or_else(|| item.material.map(|m| &m.0))
            .filter(|_| !generated || item.mass.is_some())
            .cloned(),
        parent: item
            .child_of
            .and_then(|c| objects.get(c.parent()).ok())
            .map(|parent| *parent.id),
        wall: item.wall.copied(),
        panels: item.panels.cloned(),
        surface: item.surface.cloned(),
        instance: item.instance.copied(),
        mass: item.mass.cloned(),
        fixture: item.fixture.cloned(),
        fence: item.fence.cloned(),
        cloth: item.cloth.map(crate::cloth::Cloth::snapshot),
        materials: item.materials.cloned(),
        auto_uv: item.auto_uv.copied(),
        placement: item.placement.copied(),
        group: item.group,
        light: item.light.copied(),
        camera: item.camera.copied(),
        smart_array: item.smart_array.cloned().map(Box::new),
    });
    for child in item.children.into_iter().flatten() {
        snapshot_tree_inner(*child, objects, out, skip_members);
    }
}

/// Selected objects that have no selected ancestor.
pub(crate) fn selected_roots(
    selected: &Query<Entity, With<Selected>>,
    parents: &Query<&ChildOf>,
) -> Vec<Entity> {
    let mut roots: Vec<Entity> = selected
        .iter()
        .filter(|e| !parents.iter_ancestors(*e).any(|a| selected.contains(a)))
        .collect();
    roots.sort();
    roots
}

#[allow(clippy::too_many_arguments)]
fn apply_edit_requests(
    mut requests: MessageReader<EditRequest>,
    mut commands: Commands,
    mut history: ResMut<History>,
    mut ids: ResMut<ObjectIds>,
    mut counter: ResMut<SelectionCounter>,
    selected: Query<Entity, With<Selected>>,
    parents: Query<&ChildOf>,
    globals: Query<&GlobalTransform>,
    objects: Query<SnapshotItem>,
    ids_query: Query<(Entity, &ObjectId)>,
) {
    for request in requests.read() {
        let existing = index(&ids_query);
        let roots = selected_roots(&selected, &parents);
        match request {
            EditRequest::GroupSelected => {
                // Only group movable scene objects (not walls, surfaces, fixtures, fence paths).
                let members: Vec<_> = roots
                    .iter()
                    .copied()
                    .filter_map(|e| {
                        let item = objects.get(e).ok()?;
                        if item.wall.is_some()
                            || item.surface.is_some()
                            || item.fixture.is_some()
                            || item.fence.is_some()
                        {
                            return None;
                        }
                        let world = globals
                            .get(e)
                            .map_or(*item.transform, GlobalTransform::compute_transform);
                        let before_parent = item
                            .child_of
                            .and_then(|c| objects.get(c.parent()).ok())
                            .map(|p| *p.id);
                        Some((e, *item.id, *item.transform, world, before_parent))
                    })
                    .collect();
                if members.len() < 2 {
                    continue;
                }
                let pivot = members
                    .iter()
                    .map(|(_, _, _, w, _)| w.translation)
                    .sum::<Vec3>()
                    / members.len() as f32;
                let group_id = ids.next();
                let group_xform = Transform::from_translation(pivot);
                let group_snap = ObjectSnapshot {
                    id: group_id,
                    name: Some(Name::new(format!("Group {}", group_id.0))),
                    transform: group_xform,
                    group: true,
                    ..default()
                };
                let mut spawned = HashMap::new();
                let group_entity =
                    spawn_snapshot(&mut commands, &group_snap, &mut spawned, &existing);
                let group_global = GlobalTransform::from(group_xform);

                let mut changes = vec![Change::Create(vec![group_snap])];
                for (entity, id, before_transform, world, before_parent) in members {
                    let after_transform = GlobalTransform::from(world).reparented_to(&group_global);
                    commands
                        .entity(entity)
                        .insert((ChildOf(group_entity), after_transform))
                        .remove::<Selected>();
                    changes.push(Change::Reparent {
                        id,
                        before_parent,
                        before_transform,
                        after_parent: Some(group_id),
                        after_transform,
                    });
                }
                for e in &selected {
                    commands.entity(e).remove::<Selected>();
                }
                commands.entity(group_entity).insert(counter.next());
                history.record(Transaction::new("Group", changes));
                continue;
            }
            EditRequest::UngroupSelected => {
                let groups: Vec<Entity> = roots
                    .iter()
                    .copied()
                    .filter(|&e| objects.get(e).is_ok_and(|item| item.group))
                    .collect();
                if groups.is_empty() {
                    continue;
                }
                let mut changes = Vec::new();
                let mut newly_selected = Vec::new();
                for group_entity in groups {
                    let Ok(group_item) = objects.get(group_entity) else {
                        continue;
                    };
                    let group_id = *group_item.id;
                    let target_parent_ent = group_item.child_of.map(ChildOf::parent);
                    let target_parent_id = target_parent_ent
                        .and_then(|p| objects.get(p).ok())
                        .map(|p| *p.id);
                    let target_parent_global =
                        target_parent_ent.and_then(|p| globals.get(p).ok().copied());

                    let mut group_snap = Vec::new();
                    // Snapshot only the group node itself (not its children, which stay alive!).
                    group_snap.push(ObjectSnapshot {
                        id: group_id,
                        name: group_item.name.cloned(),
                        transform: *group_item.transform,
                        parent: target_parent_id,
                        placement: group_item.placement.copied(),
                        group: true,
                        ..default()
                    });

                    for child in group_item.children.into_iter().flatten() {
                        let Ok(c_item) = objects.get(*child) else {
                            continue;
                        };
                        let world = globals
                            .get(*child)
                            .map_or(*c_item.transform, GlobalTransform::compute_transform);
                        let after_transform = match target_parent_global {
                            Some(pg) => GlobalTransform::from(world).reparented_to(&pg),
                            None => world,
                        };
                        if let Some(p_ent) = target_parent_ent {
                            commands
                                .entity(*child)
                                .insert((ChildOf(p_ent), after_transform));
                        } else {
                            commands
                                .entity(*child)
                                .remove::<ChildOf>()
                                .insert(after_transform);
                        }
                        newly_selected.push(*child);
                        changes.push(Change::Reparent {
                            id: *c_item.id,
                            before_parent: Some(group_id),
                            before_transform: *c_item.transform,
                            after_parent: target_parent_id,
                            after_transform,
                        });
                    }
                    commands.entity(group_entity).despawn();
                    changes.push(Change::Delete(group_snap));
                }
                for e in &selected {
                    commands.entity(e).remove::<Selected>();
                }
                for e in newly_selected {
                    commands.entity(e).insert(counter.next());
                }
                if !changes.is_empty() {
                    history.record(Transaction::new("Ungroup", changes));
                }
                continue;
            }
            EditRequest::DeleteSelected | EditRequest::DuplicateSelected => {}
        }
        let mut snapshots = Vec::new();
        for root in roots {
            snapshot_tree(root, &objects, &mut snapshots);
        }
        if snapshots.is_empty() {
            continue;
        }
        match request {
            EditRequest::DeleteSelected => {
                for snapshot in snapshots.iter().rev() {
                    if let Some(entity) = existing.get(&snapshot.id) {
                        commands.entity(*entity).despawn();
                    }
                }
                let label = format!("Delete {}", describe(&snapshots));
                history.record(Transaction::new(label, vec![Change::Delete(snapshots)]));
            }
            EditRequest::DuplicateSelected => {
                // Copies get new ids; parents inside the copy are remapped.
                let mut remap = HashMap::new();
                let mut copies: Vec<ObjectSnapshot> = snapshots
                    .iter()
                    .map(|original| {
                        let id = ids.next();
                        remap.insert(original.id, id);
                        ObjectSnapshot {
                            id,
                            name: original
                                .name
                                .as_ref()
                                .map(|n| Name::new(format!("{n} copy"))),
                            parent: original.parent.map(|p| remap.get(&p).copied().unwrap_or(p)),
                            ..original.clone()
                        }
                    })
                    .collect();
                crate::copies::rebind(&mut copies, &remap);
                for entity in &selected {
                    commands.entity(entity).remove::<Selected>();
                }
                let mut spawned = HashMap::new();
                for copy in &copies {
                    let entity = spawn_snapshot(&mut commands, copy, &mut spawned, &existing);
                    if copy.parent.is_none_or(|p| !remap.values().any(|v| *v == p)) {
                        commands.entity(entity).insert(counter.next());
                    }
                }
                let label = format!("Duplicate {}", describe(&copies));
                history.record(Transaction::new(label, vec![Change::Create(copies)]));
            }
            EditRequest::GroupSelected | EditRequest::UngroupSelected => {}
        }
    }
}

fn describe(snapshots: &[ObjectSnapshot]) -> String {
    match snapshots {
        [one] => one
            .name
            .as_ref()
            .map_or_else(|| "object".into(), |n| n.to_string()),
        many => format!("{} objects", many.len()),
    }
}

/// Scene objects by stable id.
fn index(ids: &Query<(Entity, &ObjectId)>) -> HashMap<ObjectId, Entity> {
    ids.iter().map(|(entity, id)| (*id, entity)).collect()
}

pub(crate) fn spawn_snapshot(
    commands: &mut Commands,
    snapshot: &ObjectSnapshot,
    spawned: &mut HashMap<ObjectId, Entity>,
    existing: &HashMap<ObjectId, Entity>,
) -> Entity {
    let mut entity = commands.spawn((snapshot.id, snapshot.transform, Visibility::Inherited));
    if let Some(i) = snapshot.instance {
        entity.insert(i);
    }
    if let Some(name) = &snapshot.name {
        entity.insert(name.clone());
    }
    if let Some(s) = &snapshot.surface {
        entity.insert(s.clone());
    }
    if let Some(panels) = &snapshot.panels {
        entity.insert(panels.clone());
    }
    if let Some(wall) = snapshot.wall {
        entity.insert(wall);
    }
    if let Some(mass) = &snapshot.mass {
        entity.insert(mass.clone());
    }
    if let Some(fixture) = &snapshot.fixture {
        entity.insert(fixture.clone());
    }
    if let Some(fence) = &snapshot.fence {
        entity.insert(fence.clone());
    }
    if let Some(cloth) = &snapshot.cloth {
        entity.insert(cloth.restore());
    }
    if let Some(materials) = &snapshot.materials {
        entity.insert(materials.clone());
    }
    if let Some(auto_uv) = snapshot.auto_uv {
        entity.insert(auto_uv);
    }
    if let Some(placement) = snapshot.placement {
        entity.insert(placement);
    }
    if snapshot.group {
        entity.insert(crate::placement::Group);
    }
    if let Some(light) = snapshot.light {
        entity.insert(light);
    }
    if let Some(camera) = snapshot.camera {
        entity.insert(camera);
    }
    if let Some(array) = &snapshot.smart_array {
        entity.insert((**array).clone());
    }
    if let Some(mesh) = &snapshot.mesh {
        entity.insert(Mesh3d(mesh.clone()));
    }
    if let Some(material) = &snapshot.material {
        entity.insert(MeshMaterial3d(material.clone()));
    }
    let parent = snapshot
        .parent
        .and_then(|p| spawned.get(&p).or_else(|| existing.get(&p)).copied());
    if let Some(parent) = parent {
        entity.insert(ChildOf(parent));
    }
    let entity = entity.id();
    spawned.insert(snapshot.id, entity);
    entity
}

pub(crate) fn apply_history_requests(
    world: &mut World,
    requests: &mut SystemState<MessageReader<HistoryRequest>>,
) {
    let Ok(mut reader) = requests.get_mut(world) else {
        return;
    };
    let requests: Vec<HistoryRequest> = reader.read().copied().collect();
    // Undo would take a step from under the edits being held: such requests
    // are dropped, not left for later.
    if world.resource::<History>().held.is_some() {
        return;
    }
    let mut material_changed = false;
    for request in requests {
        let mut history = world.resource_mut::<History>();
        let (transaction, forward) = match request {
            HistoryRequest::Undo => (history.undo.pop_back(), false),
            HistoryRequest::Redo => (history.redo.pop(), true),
        };
        let Some(transaction) = transaction else {
            continue;
        };
        apply_changes(world, &transaction.changes, forward);
        material_changed |= has_material_change(&transaction.changes);
        let mut history = world.resource_mut::<History>();
        if forward {
            history.undo.push_back(transaction);
        } else {
            history.redo.push(transaction);
        }
    }
    if material_changed
        && let Some(mut library) = world.get_resource_mut::<crate::materials::MaterialLibrary>()
    {
        library.save();
    }
}

pub(crate) fn has_material_change(changes: &[Change]) -> bool {
    changes
        .iter()
        .any(|change| matches!(change, Change::Material { .. }))
}

type ApplyParams<'w, 's> = (
    Commands<'w, 's>,
    Query<'w, 's, (Entity, &'static ObjectId)>,
    Query<'w, 's, &'static mut Transform, With<ObjectId>>,
    Query<'w, 's, &'static mut Wall>,
);

/// Applies `changes` to the scene, forward (redo and new edits) or back
/// (undo), one at a time: each one sees what the ones before it did.
pub(crate) fn apply_changes(world: &mut World, changes: &[Change], forward: bool) {
    for i in 0..changes.len() {
        let change = &changes[if forward { i } else { changes.len() - 1 - i }];
        // Material definitions live in the library resource, not on objects.
        if let Change::Material { before, after } = change {
            let (from, to) = if forward {
                (before, after)
            } else {
                (after, before)
            };
            if let Some(mut library) = world.get_resource_mut::<crate::materials::MaterialLibrary>()
            {
                library.set_definition(from.as_deref(), to.as_deref());
            }
            continue;
        }
        let mut state = SystemState::<ApplyParams>::new(world);
        let Ok((mut commands, ids, mut transforms, mut walls)) = state.get_mut(world) else {
            continue;
        };
        let existing = index(&ids);
        let mut spawned = HashMap::new();
        let mut apply = |change: &Change| {
            let (create, snapshots) = match (change, forward) {
                // Handled above.
                (Change::Material { .. }, _) => return,
                (Change::Cloth { id, before, after }, _) => {
                    if let Some(&entity) = existing.get(id) {
                        let state = if forward { after } else { before };
                        state.apply(&mut commands, entity);
                    }
                    return;
                }
                (Change::Transform { id, before, after }, _) => {
                    let target = if forward { after } else { before };
                    if let Some(mut transform) =
                        existing.get(id).and_then(|e| transforms.get_mut(*e).ok())
                    {
                        *transform = *target;
                    }
                    return;
                }
                (Change::Levels { before, after }, _) => {
                    commands.insert_resource(if forward {
                        after.clone()
                    } else {
                        before.clone()
                    });
                    return;
                }
                (Change::Surface { id, before, after }, _) => {
                    if let Some(&entity) = existing.get(id) {
                        commands.entity(entity).insert(if forward {
                            after.clone()
                        } else {
                            before.clone()
                        });
                    }
                    return;
                }
                (Change::Fixture { id, before, after }, _) => {
                    if let Some(&entity) = existing.get(id) {
                        commands.entity(entity).insert(if forward {
                            after.clone()
                        } else {
                            before.clone()
                        });
                    }
                    return;
                }
                (Change::FencePath { id, before, after }, _) => {
                    if let Some(&entity) = existing.get(id) {
                        commands.entity(entity).insert(if forward {
                            after.clone()
                        } else {
                            before.clone()
                        });
                    }
                    return;
                }
                (Change::Materials { id, before, after }, _) => {
                    if let Some(&entity) = existing.get(id) {
                        if let Some(slots) = if forward {
                            Some(after)
                        } else {
                            before.as_ref()
                        } {
                            commands.entity(entity).insert(slots.clone());
                        } else {
                            commands
                                .entity(entity)
                                .remove::<crate::materials::MaterialSlots>();
                        }
                    }
                    return;
                }
                (Change::AutoUv { id, before, after }, _) => {
                    if let Some(&entity) = existing.get(id) {
                        commands
                            .entity(entity)
                            .insert(if forward { *after } else { *before });
                    }
                    return;
                }
                (Change::Placement { id, before, after }, _) => {
                    if let Some(entity) = spawned.get(id).or_else(|| existing.get(id)).copied() {
                        let target = if forward { after } else { before };
                        if let Some(p) = target {
                            commands.entity(entity).insert(*p);
                        } else {
                            commands
                                .entity(entity)
                                .remove::<crate::placement::Placement>();
                        }
                    }
                    return;
                }
                (
                    Change::Reparent {
                        id,
                        before_parent,
                        before_transform,
                        after_parent,
                        after_transform,
                    },
                    _,
                ) => {
                    if let Some(entity) = spawned.get(id).or_else(|| existing.get(id)).copied() {
                        let (target_parent, target_transform) = if forward {
                            (after_parent, after_transform)
                        } else {
                            (before_parent, before_transform)
                        };
                        if let Some(parent_ent) = target_parent
                            .and_then(|p| spawned.get(&p).or_else(|| existing.get(&p)).copied())
                        {
                            commands
                                .entity(entity)
                                .insert((ChildOf(parent_ent), *target_transform));
                        } else {
                            commands
                                .entity(entity)
                                .remove::<ChildOf>()
                                .insert(*target_transform);
                        }
                    }
                    return;
                }
                (Change::Mass { id, before, after }, _) => {
                    if let Some(&entity) = existing.get(id) {
                        commands.entity(entity).insert(if forward {
                            after.clone()
                        } else {
                            before.clone()
                        });
                    }
                    return;
                }
                (Change::SmartArray { id, before, after }, _) => {
                    if let Some(&entity) = existing.get(id) {
                        commands.entity(entity).insert(if forward {
                            after.clone()
                        } else {
                            before.clone()
                        });
                    }
                    return;
                }
                (Change::Light { id, before, after }, _) => {
                    if let Some(&entity) = existing.get(id) {
                        commands
                            .entity(entity)
                            .insert(if forward { *after } else { *before });
                    }
                    return;
                }
                (Change::Camera { id, before, after }, _) => {
                    if let Some(&entity) = existing.get(id) {
                        commands
                            .entity(entity)
                            .insert(if forward { *after } else { *before });
                    }
                    return;
                }
                (Change::WallPanels { id, before, after }, _) => {
                    if let Some(&entity) = existing.get(id) {
                        commands.entity(entity).insert(if forward {
                            after.clone()
                        } else {
                            before.clone()
                        });
                    }
                    return;
                }
                (Change::Wall { id, before, after }, _) => {
                    let target = if forward { after } else { before };
                    if let Some(mut wall) = existing.get(id).and_then(|e| walls.get_mut(*e).ok()) {
                        *wall = *target;
                    }
                    return;
                }
                (Change::Create(s), true) | (Change::Delete(s), false) => (true, s),
                (Change::Create(s), false) | (Change::Delete(s), true) => (false, s),
            };
            if create {
                for snapshot in snapshots {
                    spawn_snapshot(&mut commands, snapshot, &mut spawned, &existing);
                }
            } else {
                // Children first: Bevy also despawns any children still attached.
                for snapshot in snapshots.iter().rev() {
                    if let Some(entity) = existing.get(&snapshot.id) {
                        commands.entity(*entity).despawn();
                    }
                }
            }
        };
        apply(change);
        state.apply(world);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wall_panel_edits_survive_history_and_duplication() {
        use crate::mass::panels::PanelEdit;
        let mut app = app();
        let (e, id) = spawn(&mut app, "Wall", Transform::default());
        let after = WallPanels(vec![PanelEdit::Inset(3, 0.25)]);
        app.world_mut()
            .entity_mut(e)
            .insert((Wall::default(), after.clone()));
        app.world_mut()
            .resource_mut::<History>()
            .record(Transaction::new(
                "Inner frame",
                vec![Change::WallPanels {
                    id,
                    before: WallPanels::default(),
                    after: after.clone(),
                }],
            ));
        for (request, expected) in [
            (HistoryRequest::Undo, WallPanels::default()),
            (HistoryRequest::Redo, after.clone()),
        ] {
            app.world_mut().write_message(request);
            app.update();
            assert_eq!(app.world().get::<WallPanels>(e), Some(&expected));
            assert_eq!(app.world().get::<Wall>(e), Some(&Wall::default()));
        }
        app.world_mut().entity_mut(e).insert(Selected(1));
        app.world_mut()
            .write_message(EditRequest::DuplicateSelected);
        app.update();
        let world = app.world_mut();
        let panels = world
            .query_filtered::<&WallPanels, With<Wall>>()
            .iter(world)
            .collect::<Vec<_>>();
        assert_eq!(panels, vec![&after, &after]);
    }

    #[test]
    fn level_switch_round_trip() {
        let mut app = app();
        let before = crate::levels::Levels::default();
        let mut after = before.clone();
        after.rows.push(crate::levels::Level {
            id: 8,
            elevation: 3.,
            ..before.current().clone()
        });
        after.active = 8;
        app.insert_resource(after.clone());
        app.world_mut()
            .resource_mut::<History>()
            .record(Transaction::new(
                "Switch",
                vec![Change::Levels { before, after }],
            ));
        for (action, id) in [(HistoryRequest::Undo, 0), (HistoryRequest::Redo, 8)] {
            app.world_mut().write_message(action);
            app.update();
            assert_eq!(app.world().resource::<crate::levels::Levels>().active, id);
        }
    }
    fn app() -> App {
        let mut app = App::new();
        app.init_resource::<History>()
            .init_resource::<ObjectIds>()
            .init_resource::<SelectionCounter>()
            .add_message::<HistoryRequest>()
            .add_message::<EditRequest>()
            .add_systems(
                Update,
                (apply_edit_requests, apply_history_requests).chain(),
            );
        app
    }

    fn spawn(app: &mut App, name: &str, transform: Transform) -> (Entity, ObjectId) {
        let id = app.world_mut().resource_mut::<ObjectIds>().next();
        let entity = app
            .world_mut()
            .spawn((Name::new(name.to_owned()), id, transform))
            .id();
        (entity, id)
    }

    fn by_id(app: &mut App, id: ObjectId) -> Option<(Entity, Transform, Option<String>)> {
        let world = app.world_mut();
        let mut query = world.query::<(Entity, &ObjectId, &Transform, Option<&Name>)>();
        query
            .iter(world)
            .find(|item| *item.1 == id)
            .map(|(e, _, t, n)| (e, *t, n.map(|n| n.to_string())))
    }

    fn object_count(app: &mut App) -> usize {
        let world = app.world_mut();
        world.query::<&ObjectId>().iter(world).count()
    }

    fn request(app: &mut App, request: HistoryRequest) {
        app.world_mut().write_message(request);
        app.update();
    }

    fn edit(app: &mut App, request: EditRequest) {
        app.world_mut().write_message(request);
        app.update();
    }

    #[test]
    fn transform_round_trip() {
        let mut app = app();
        let start = Transform::from_xyz(0.0, 0.5, 0.0);
        let end = Transform::from_xyz(2.0, 0.5, -1.0).with_scale(Vec3::splat(2.0));
        let (entity, id) = spawn(&mut app, "Cube", start);
        *app.world_mut().get_mut::<Transform>(entity).unwrap() = end;
        app.world_mut()
            .resource_mut::<History>()
            .record(Transaction::new(
                "Move",
                vec![Change::Transform {
                    id,
                    before: start,
                    after: end,
                }],
            ));

        request(&mut app, HistoryRequest::Undo);
        assert_eq!(by_id(&mut app, id).unwrap().1, start);
        request(&mut app, HistoryRequest::Redo);
        assert_eq!(by_id(&mut app, id).unwrap().1, end);
        request(&mut app, HistoryRequest::Undo);
        assert_eq!(by_id(&mut app, id).unwrap().1, start);
        // Nothing left to undo: a further undo changes nothing.
        request(&mut app, HistoryRequest::Undo);
        assert_eq!(by_id(&mut app, id).unwrap().1, start);
    }

    #[test]
    fn delete_round_trip_keeps_id_and_hierarchy() {
        let mut app = app();
        let (parent, parent_id) = spawn(&mut app, "Parent", Transform::from_xyz(1.0, 0.0, 0.0));
        let (child, child_id) = spawn(&mut app, "Child", Transform::from_xyz(0.0, 2.0, 0.0));
        app.world_mut().entity_mut(child).insert(ChildOf(parent));
        app.world_mut().entity_mut(parent).insert(Selected(1));

        edit(&mut app, EditRequest::DeleteSelected);
        assert_eq!(object_count(&mut app), 0);

        request(&mut app, HistoryRequest::Undo);
        let (new_parent, t, name) = by_id(&mut app, parent_id).unwrap();
        assert_eq!(t, Transform::from_xyz(1.0, 0.0, 0.0));
        assert_eq!(name.as_deref(), Some("Parent"));
        let (new_child, _, _) = by_id(&mut app, child_id).unwrap();
        assert_eq!(
            app.world().get::<ChildOf>(new_child).map(|c| c.parent()),
            Some(new_parent)
        );

        request(&mut app, HistoryRequest::Redo);
        assert_eq!(object_count(&mut app), 0);
        request(&mut app, HistoryRequest::Undo);
        assert_eq!(object_count(&mut app), 2);
    }

    #[test]
    fn duplicate_round_trip() {
        let mut app = app();
        let (cube, cube_id) = spawn(&mut app, "Cube", Transform::from_xyz(0.0, 0.5, 0.0));
        app.world_mut().entity_mut(cube).insert(Selected(1));

        edit(&mut app, EditRequest::DuplicateSelected);
        assert_eq!(object_count(&mut app), 2);
        let copy_id = ObjectId(cube_id.0 + 1);
        let (copy, t, name) = by_id(&mut app, copy_id).unwrap();
        assert_eq!(t, Transform::from_xyz(0.0, 0.5, 0.0));
        assert_eq!(name.as_deref(), Some("Cube copy"));
        // The copy is now the selection.
        assert!(app.world().get::<Selected>(copy).is_some());
        assert!(app.world().get::<Selected>(cube).is_none());

        request(&mut app, HistoryRequest::Undo);
        assert_eq!(object_count(&mut app), 1);
        assert!(by_id(&mut app, copy_id).is_none());
        request(&mut app, HistoryRequest::Redo);
        assert!(by_id(&mut app, copy_id).is_some());
    }

    #[test]
    fn wall_edit_and_delete_round_trip() {
        let mut app = app();
        let before = Wall {
            start: Vec2::ZERO,
            end: Vec2::new(4.0, 0.0),
            height: 3.0,
            thickness: 0.2,
            elevation: 0.0,
            ..Wall::default()
        };
        let after = Wall {
            end: Vec2::new(6.0, 1.0),
            height: 2.5,
            ..before
        };
        let (entity, id) = spawn(&mut app, "Wall 1", Transform::default());
        app.world_mut()
            .entity_mut(entity)
            .insert((after, Selected(1)));
        app.world_mut()
            .resource_mut::<History>()
            .record(Transaction::new(
                "Move wall end",
                vec![Change::Wall { id, before, after }],
            ));
        request(&mut app, HistoryRequest::Undo);
        assert_eq!(app.world().get::<Wall>(entity), Some(&before));
        request(&mut app, HistoryRequest::Redo);
        assert_eq!(app.world().get::<Wall>(entity), Some(&after));

        // Deleting a wall restores its data, not a stale mesh.
        edit(&mut app, EditRequest::DeleteSelected);
        assert_eq!(object_count(&mut app), 0);
        request(&mut app, HistoryRequest::Undo);
        let (restored, ..) = by_id(&mut app, id).unwrap();
        assert_eq!(app.world().get::<Wall>(restored), Some(&after));
        assert!(app.world().get::<Mesh3d>(restored).is_none());
    }

    #[test]
    fn shared_junction_bevel_history_keeps_both_wall_objects() {
        use crate::walls::{Bevel, BevelProfile, WallEdge, WallEdit, geometry};

        let mut app = app();
        let (a_entity, a_id) = spawn(&mut app, "Wall A", Transform::IDENTITY);
        let (b_entity, b_id) = spawn(&mut app, "Wall B", Transform::IDENTITY);
        let a = Wall {
            end: Vec2::X * 4.0,
            ..Wall::default()
        };
        let b = Wall {
            end: Vec2::Y * 4.0,
            ..Wall::default()
        };
        let edge = WallEdge::Junction { end: 0, left: true };
        let mut changed = a;
        changed.bevel.set(
            edge,
            Bevel {
                enabled: true,
                width: 0.07,
                segments: 7,
                profile: BevelProfile::Round,
            },
        );
        let mut edit = WallEdit::default();
        edit.begin([(a_id, a), (b_id, b)]);
        edit.set(a_id, changed);
        let changes = edit.finish();
        assert_eq!(changes.len(), 1);
        app.world_mut().entity_mut(a_entity).insert(changed);
        app.world_mut().entity_mut(b_entity).insert(b);
        app.world_mut()
            .resource_mut::<History>()
            .record(Transaction::new("Round edges", changes));

        for (request_kind, expected) in [(HistoryRequest::Undo, a), (HistoryRequest::Redo, changed)]
        {
            request(&mut app, request_kind);
            assert_eq!(app.world().get::<Wall>(a_entity), Some(&expected));
            assert_eq!(app.world().get::<Wall>(b_entity), Some(&b));
            assert_eq!(object_count(&mut app), 2);
            let scene = [(a_id, expected), (b_id, b)];
            let layout = geometry::Layout::new(&scene);
            assert_eq!(
                layout.junction_widths(0)[0],
                Some(if expected == a { 0.0 } else { 0.07 })
            );
        }
    }

    #[test]
    fn bounded_and_new_edit_clears_redo() {
        let mut history = History::default();
        let change = || Change::Transform {
            id: ObjectId(1),
            before: Transform::IDENTITY,
            after: Transform::from_xyz(1.0, 0.0, 0.0),
        };
        for i in 0..MAX_TRANSACTIONS + 5 {
            history.record(Transaction::new(format!("Move {i}"), vec![change()]));
        }
        assert_eq!(history.counts(), (MAX_TRANSACTIONS, 0));
        assert_eq!(history.undo.front().unwrap().label, "Move 5");

        let undone = history.undo.pop_back().unwrap();
        history.redo.push(undone);
        history.record(Transaction::new("Empty", vec![]));
        assert_eq!(history.counts().1, 1, "empty transactions are ignored");
        history.record(Transaction::new("Move", vec![change()]));
        assert_eq!(history.counts().1, 0);
    }
}
