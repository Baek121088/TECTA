//! State outside the history log that a rejected command must preserve.

use std::collections::HashMap;

use bevy::ecs::{change_detection::Tick, system::SystemState};
use bevy::prelude::*;

use crate::history::{self, ObjectSnapshot, SnapshotItem};
use crate::materials::{MaterialId, MaterialLibrary, RestorableMaterial};
use crate::modules::{ArrayMember, SmartArray};
use crate::scene::{ObjectId, ObjectIds};
use crate::selection::Selected;
use crate::uv::OriginalUvMesh;

pub(super) struct Checkpoint {
    ids: ObjectIds,
    materials: (u64, Option<MaterialId>),
    scene: Option<Scene>,
}

struct Scene {
    selection: Vec<(ObjectId, Selected)>,
    children: Vec<(ObjectId, Vec<ObjectId>)>,
    assets: Vec<AssetState>,
    arrays: Vec<(ObjectId, Tick, Tick)>,
    generated: Vec<(ObjectId, ObjectSnapshot)>,
}

struct AssetState {
    id: ObjectId,
    uv_source: Option<Handle<Mesh>>,
    material: Option<RestorableMaterial>,
}

impl Checkpoint {
    pub(super) fn capture(world: &mut World, batch: bool) -> Self {
        Self {
            ids: *world.resource::<ObjectIds>(),
            materials: world
                .resource::<MaterialLibrary>()
                .allocation_and_selection(),
            scene: batch.then(|| Scene::capture(world)),
        }
    }

    /// What a script run must put back besides undoing its edits. Unlike a
    /// batch, a run spans frames: generated array members regenerate from the
    /// restored arrays, as after undo, so they are not kept here.
    pub(super) fn capture_run(world: &mut World) -> Self {
        let mut checkpoint = Self::capture(world, true);
        if let Some(scene) = &mut checkpoint.scene {
            scene.arrays.clear();
            scene.generated.clear();
        }
        checkpoint
    }

    /// Restores a run's checkpoint. The object and material ids it took stay
    /// taken: Redo can bring those objects back.
    pub(super) fn restore_run(self, world: &mut World) {
        if let Some(scene) = self.scene {
            scene.restore(world);
        }
        let mut library = world.resource_mut::<MaterialLibrary>();
        let (next, _) = library.allocation_and_selection();
        library.restore_allocation_and_selection((next, self.materials.1));
    }

    pub(super) fn restore(self, world: &mut World) {
        world.insert_resource(self.ids);
        world
            .resource_mut::<MaterialLibrary>()
            .restore_allocation_and_selection(self.materials);
        if let Some(scene) = self.scene {
            scene.restore(world);
        }
    }
}

impl Scene {
    fn capture(world: &mut World) -> Self {
        let selection = world
            .query::<(&ObjectId, &Selected)>()
            .iter(world)
            .map(|(id, selected)| (*id, *selected))
            .collect();
        let children = world
            .query::<(&ObjectId, &Children)>()
            .iter(world)
            .map(|(id, children)| {
                (
                    *id,
                    children
                        .iter()
                        .filter_map(|e| world.get::<ObjectId>(e).copied())
                        .collect(),
                )
            })
            .collect();
        let assets = world
            .query_filtered::<(
                &ObjectId,
                Option<&OriginalUvMesh>,
                Option<&RestorableMaterial>,
            ), Or<(With<OriginalUvMesh>, With<RestorableMaterial>)>>()
            .iter(world)
            .map(|(id, mesh, material)| AssetState {
                id: *id,
                uv_source: mesh.map(|mesh| mesh.0.clone()),
                material: material.cloned(),
            })
            .collect();
        let arrays = world
            .query::<(&ObjectId, Ref<SmartArray>, Ref<Transform>)>()
            .iter(world)
            .map(|(id, array, transform)| (*id, array.last_changed(), transform.last_changed()))
            .collect();
        let roots: Vec<_> = world
            .query::<(Entity, &ArrayMember, Option<&ChildOf>)>()
            .iter(world)
            .filter_map(|(e, member, parent)| {
                if parent
                    .and_then(|p| world.get::<ArrayMember>(p.parent()))
                    .is_some_and(|p| p.owner == member.owner)
                {
                    return None;
                }
                world.get::<ObjectId>(member.owner).map(|id| (e, *id))
            })
            .collect();
        let mut generated = Vec::new();
        let mut query = SystemState::<Query<SnapshotItem>>::new(world);
        if let Ok(objects) = query.get(world) {
            for (root, owner) in roots {
                let mut snapshots = Vec::new();
                history::snapshot_tree_with_members(root, &objects, &mut snapshots);
                generated.extend(snapshots.into_iter().map(|snapshot| (owner, snapshot)));
            }
        }
        Self {
            selection,
            children,
            assets,
            arrays,
            generated,
        }
    }

    fn restore(self, world: &mut World) {
        let mut ids: HashMap<_, _> = world
            .query::<(&ObjectId, Entity)>()
            .iter(world)
            .map(|(id, e)| (*id, e))
            .collect();
        // A restored array must retain its generated members and allocator state.
        // Reset its change ticks so the regular sync system sees the original state.
        for (id, array, transform) in self.arrays {
            if let Some(&e) = ids.get(&id) {
                if let Some(mut value) = world.get_mut::<SmartArray>(e) {
                    value.set_last_changed(array);
                }
                if let Some(mut value) = world.get_mut::<Transform>(e) {
                    value.set_last_changed(transform);
                }
            }
        }
        let mut spawned = HashMap::new();
        let mut commands = world.commands();
        for (owner, snapshot) in self.generated {
            if let Some(&owner) = ids.get(&owner) {
                let entity = ids.get(&snapshot.id).copied().unwrap_or_else(|| {
                    history::spawn_snapshot(&mut commands, &snapshot, &mut spawned, &ids)
                });
                commands.entity(entity).insert(ArrayMember { owner });
            }
        }
        world.flush();
        ids.extend(spawned);

        for AssetState {
            id,
            uv_source,
            material,
        } in self.assets
        {
            if let Some(&e) = ids.get(&id) {
                if let Some(mesh) = uv_source
                    && world.get::<OriginalUvMesh>(e).is_none()
                {
                    world.entity_mut(e).insert(OriginalUvMesh(mesh));
                }
                if let Some(material) = material
                    && world.get::<RestorableMaterial>(e).is_none()
                {
                    world.entity_mut(e).insert(material);
                }
            }
        }
        for (id, select) in self.selection {
            if let Some(&e) = ids.get(&id)
                && world.get::<Selected>(e).is_none()
            {
                world.entity_mut(e).insert(select);
            }
        }
        // Reattaching a deleted child appends it at the end of its parent's
        // list. Restore the original document traversal order by stable ID.
        for (id, children) in self.children {
            let order: HashMap<_, _> = children
                .iter()
                .filter_map(|id| ids.get(id))
                .enumerate()
                .map(|(index, &child)| (child, index))
                .collect();
            if let Some(&e) = ids.get(&id)
                && let Some(mut children) = world.get_mut::<Children>(e)
            {
                children.sort_by_key(|child| order.get(child).copied().unwrap_or(usize::MAX));
            }
        }
    }
}
