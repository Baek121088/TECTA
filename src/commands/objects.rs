//! Edits that work on any scene object: delete, duplicate, group, transform.

use std::collections::HashMap;

use bevy::ecs::system::SystemState;
use bevy::prelude::*;
use serde_json::json;

use super::params::WORLD;
use super::scene::{brief, entity, kind_of, made, world_transform};
use super::{Access, Args, Command, Ctx, Error, Outcome, Param, Type};
use crate::history::{self, Change, ObjectSnapshot};
use crate::paths::FencePath;
use crate::scene::{ObjectId, ObjectIds};
use crate::walls::{Wall, WallEdit, geometry};

/// The named objects, without those inside another named one: a group
/// already takes its members with it.
pub(super) fn roots(ctx: &mut Ctx, args: &Args) -> Result<Vec<(ObjectId, Entity)>, Error> {
    let mut list: Vec<(ObjectId, Entity)> = Vec::new();
    for id in args.ids("ids") {
        let e = entity(ctx.world, id, "ids")?;
        if kind_of(ctx.world, e) == "ground" {
            return Err(
                Error::new("not_allowed", "The ground is part of every scene").param("ids"),
            );
        }
        if !list.iter().any(|(i, _)| i.0 == id) {
            list.push((ObjectId(id), e));
        }
    }
    let named: Vec<Entity> = list.iter().map(|(_, e)| *e).collect();
    list.retain(|(_, e)| {
        let mut current = *e;
        while let Some(parent) = ctx.world.get::<ChildOf>(current).map(ChildOf::parent) {
            if named.contains(&parent) {
                return false;
            }
            current = parent;
        }
        true
    });
    Ok(list)
}

/// Each root and its members, parents first.
pub(super) fn snapshots(ctx: &mut Ctx, roots: &[(ObjectId, Entity)]) -> Vec<ObjectSnapshot> {
    let mut state = SystemState::<Query<history::SnapshotItem>>::new(ctx.world);
    let mut out = Vec::new();
    if let Ok(objects) = state.get(ctx.world) {
        for (_, e) in roots {
            history::snapshot_tree(*e, &objects, &mut out);
        }
    }
    out
}

fn delete(ctx: &mut Ctx, args: &Args) -> Result<Outcome, Error> {
    let roots = roots(ctx, args)?;
    let gone = snapshots(ctx, &roots);
    let ids: Vec<u64> = gone.iter().map(|s| s.id.0).collect();
    let walls: Vec<u64> = gone
        .iter()
        .filter(|s| s.wall.is_some())
        .map(|s| s.id.0)
        .collect();
    let mut orphans = super::build::fixtures_of(ctx.world, &walls);
    orphans.retain(|id| !ids.contains(id));
    ctx.label(match gone.as_slice() {
        [one] => format!(
            "Delete {}",
            one.name
                .as_ref()
                .map_or_else(|| "object".into(), |n| n.to_string())
        ),
        many => format!("Delete {} objects", many.len()),
    });
    ctx.apply(Change::Delete(gone));
    let mut out = json!({ "deleted": ids });
    if !orphans.is_empty() {
        // As in the editor: they keep their data but have no wall to sit in.
        out["windows_and_doors_left_without_a_wall"] = json!(orphans);
    }
    Ok(out.into())
}

/// Moves a copy that is not under a copied parent by `offset` (world).
pub(super) fn shift(
    snapshot: &mut ObjectSnapshot,
    offset: Vec3,
    parent: Transform,
) -> Result<(), Error> {
    if offset == Vec3::ZERO {
        return Ok(());
    }
    let plan = Vec2::new(offset.x, offset.z);
    if let Some(wall) = &mut snapshot.wall {
        wall.start += plan;
        wall.end += plan;
        wall.elevation += offset.y;
    } else if let Some(fence) = &mut snapshot.fence {
        fence.points.iter_mut().for_each(|p| *p += plan);
        fence.elevation += offset.y;
    } else if let Some(surface) = &mut snapshot.surface {
        if !surface.source.is_empty() {
            return Err(Error::new(
                "not_allowed",
                "A floor, ceiling or roof that follows walls cannot be offset; duplicate the \
                 walls and create one there",
            )
            .param("offset"));
        }
        surface.polygon.iter_mut().for_each(|p| *p += plan);
        surface.holes.iter_mut().flatten().for_each(|p| *p += plan);
        surface.elevation += offset.y;
    } else if snapshot.fixture.is_some() {
        return Err(Error::new(
            "not_allowed",
            "A window or door sits in its wall; use fixture.create with another at",
        )
        .param("offset"));
    } else {
        snapshot.transform.translation += parent.rotation.inverse() * offset / parent.scale;
    }
    Ok(())
}

fn duplicate(ctx: &mut Ctx, args: &Args) -> Result<Outcome, Error> {
    let roots = roots(ctx, args)?;
    let offset = args.triple("offset").unwrap_or_default();
    let originals = snapshots(ctx, &roots);
    let mut parents = HashMap::new();
    for (id, e) in &roots {
        if let Some(parent) = ctx.world.get::<ChildOf>(*e).map(ChildOf::parent) {
            parents.insert(*id, world_transform(ctx.world, parent));
        }
    }
    let mut remap = HashMap::new();
    let mut copies = Vec::with_capacity(originals.len());
    for original in originals {
        let id = ctx.world.resource_mut::<ObjectIds>().next();
        remap.insert(original.id, id);
        let root = roots.iter().any(|(r, _)| *r == original.id);
        let mut copy = ObjectSnapshot {
            id,
            name: original
                .name
                .as_ref()
                .map(|n| Name::new(format!("{n} copy"))),
            parent: original.parent.map(|p| remap.get(&p).copied().unwrap_or(p)),
            ..original.clone()
        };
        if root {
            shift(
                &mut copy,
                offset,
                parents.get(&original.id).copied().unwrap_or_default(),
            )?;
        }
        copies.push(copy);
    }
    crate::copies::rebind(&mut copies, &remap);
    let ids: Vec<u64> = copies.iter().map(|c| c.id.0).collect();
    let tops: Vec<u64> = roots.iter().map(|(r, _)| remap[r].0).collect();
    ctx.label(match copies.as_slice() {
        [one] => format!(
            "Duplicate {}",
            one.name
                .as_ref()
                .map_or_else(|| "object".into(), |n| n.to_string())
        ),
        many => format!("Duplicate {} objects", many.len()),
    });
    ctx.apply(Change::Create(copies));
    Ok(json!({ "id": tops[0], "ids": tops, "created": ids }).into())
}

fn group(ctx: &mut Ctx, args: &Args) -> Result<Outcome, Error> {
    let members = roots(ctx, args)?;
    for (id, e) in &members {
        let kind = kind_of(ctx.world, *e);
        if matches!(
            kind,
            "wall" | "floor" | "ceiling" | "roof" | "window" | "door" | "fence"
        ) {
            return Err(Error::new(
                "not_allowed",
                format!("Object {} is a {kind}, which cannot be grouped", id.0),
            )
            .param("ids"));
        }
    }
    if members.len() < 2 {
        return Err(Error::new("out_of_range", "A group needs two objects").param("ids"));
    }
    let worlds: Vec<Transform> = members
        .iter()
        .map(|(_, e)| world_transform(ctx.world, *e))
        .collect();
    let pivot = worlds.iter().map(|w| w.translation).sum::<Vec3>() / members.len() as f32;
    let group_id = ctx.world.resource_mut::<ObjectIds>().next();
    let place = Transform::from_translation(pivot);
    ctx.label("Group");
    ctx.apply(Change::Create(vec![ObjectSnapshot {
        id: group_id,
        name: Some(Name::new(format!("Group {}", group_id.0))),
        transform: place,
        group: true,
        ..default()
    }]));
    let group_global = GlobalTransform::from(place);
    for ((id, e), world) in members.iter().zip(worlds) {
        let before_parent = ctx
            .world
            .get::<ChildOf>(*e)
            .and_then(|c| ctx.world.get::<ObjectId>(c.parent()))
            .copied();
        let before_transform = *ctx.world.get::<Transform>(*e).unwrap();
        ctx.apply(Change::Reparent {
            id: *id,
            before_parent,
            before_transform,
            after_parent: Some(group_id),
            after_transform: GlobalTransform::from(world).reparented_to(&group_global),
        });
    }
    let e = entity(ctx.world, group_id.0, "id")?;
    Ok(made(ctx.world, e))
}

fn ungroup(ctx: &mut Ctx, args: &Args) -> Result<Outcome, Error> {
    let mut freed = Vec::new();
    ctx.label("Ungroup");
    for id in args.ids("ids") {
        let e = entity(ctx.world, id, "ids")?;
        if ctx.world.get::<crate::placement::Group>(e).is_none() {
            return Err(
                Error::new("wrong_type", format!("Object {id} is not a group")).param("ids"),
            );
        }
        let parent = ctx.world.get::<ChildOf>(e).map(ChildOf::parent);
        let parent_id = parent.and_then(|p| ctx.world.get::<ObjectId>(p).copied());
        let parent_global = parent.map(|p| GlobalTransform::from(world_transform(ctx.world, p)));
        let node = ObjectSnapshot {
            id: ObjectId(id),
            name: ctx.world.get::<Name>(e).cloned(),
            transform: *ctx.world.get::<Transform>(e).unwrap(),
            parent: parent_id,
            placement: ctx.world.get::<crate::placement::Placement>(e).copied(),
            group: true,
            ..default()
        };
        let children: Vec<Entity> = ctx
            .world
            .get::<Children>(e)
            .map(|c| c.iter().collect())
            .unwrap_or_default();
        for child in children {
            let Some(child_id) = ctx.world.get::<ObjectId>(child).copied() else {
                continue;
            };
            let world = world_transform(ctx.world, child);
            let after_transform =
                parent_global.map_or(world, |p| GlobalTransform::from(world).reparented_to(&p));
            freed.push(child_id.0);
            let before_transform = *ctx.world.get::<Transform>(child).unwrap();
            ctx.apply(Change::Reparent {
                id: child_id,
                before_parent: Some(ObjectId(id)),
                before_transform,
                after_parent: parent_id,
                after_transform,
            });
        }
        ctx.apply(Change::Delete(vec![node]));
    }
    Ok(json!({ "ids": freed }).into())
}

/// Where the object is in plan, for turning several together.
fn centre(world: &World, e: Entity) -> Vec3 {
    if let Some(w) = world.get::<Wall>(e) {
        let m = (w.start + w.end) * 0.5;
        Vec3::new(m.x, w.elevation, m.y)
    } else if let Some(f) = world.get::<FencePath>(e) {
        let m = f.points.iter().copied().sum::<Vec2>() / f.points.len().max(1) as f32;
        Vec3::new(m.x, f.elevation, m.y)
    } else {
        world_transform(world, e).translation
    }
}

fn transform(ctx: &mut Ctx, args: &Args) -> Result<Outcome, Error> {
    let targets = roots(ctx, args)?;
    let absolute = ["position", "rotation_deg", "scale"]
        .into_iter()
        .find(|p| args.has(p));
    let translate = args.triple("translate").unwrap_or_default();
    let angle = args.num("rotate_y_deg").unwrap_or(0.0);
    if let Some(name) = absolute {
        if args.has("translate") || args.has("rotate_y_deg") {
            return Err(Error::new(
                "invalid_param",
                "Give absolute values or translate and rotate_y_deg, not both",
            )
            .param(name));
        }
        if args.has("position") && targets.len() > 1 {
            return Err(
                Error::new("invalid_param", "One position places one object").param("position"),
            );
        }
    }
    for (id, e) in &targets {
        let kind = kind_of(ctx.world, *e);
        let fixed = match kind {
            "floor" | "ceiling" | "roof" => Some("edit it with its update command"),
            "window" | "door" => Some("move it along its wall with fixture.update"),
            "wall" | "fence" if absolute.is_some() => {
                Some("use translate, rotate_y_deg or its update command")
            }
            _ => None,
        };
        if let Some(fixed) = fixed {
            return Err(Error::new(
                "not_allowed",
                format!("Object {} is a {kind}: {fixed}", id.0),
            )
            .param("ids"));
        }
    }
    let pivot = targets
        .iter()
        .map(|(_, e)| centre(ctx.world, *e))
        .sum::<Vec3>()
        / targets.len().max(1) as f32;
    let turn = Quat::from_rotation_y(angle.to_radians());
    let moved = |p: Vec3| pivot + turn * (p - pivot) + translate;
    let plan = |p: Vec2| {
        let q = moved(Vec3::new(p.x, pivot.y, p.y));
        Vec2::new(q.x, q.z)
    };

    ctx.label("Position and size");
    let mut walls = WallEdit::default();
    walls.begin(super::build::walls_of(ctx.world));
    for (id, e) in &targets {
        if let Some(wall) = ctx.world.get::<Wall>(*e) {
            let mut after = *wall;
            after.start = plan(wall.start);
            after.end = plan(wall.end);
            after.elevation = wall.elevation + translate.y;
            if !geometry::is_valid(&after) {
                return Err(
                    Error::new("invalid_geometry", "A wall would become invalid")
                        .param("translate"),
                );
            }
            walls.set(*id, after);
        } else if let Some(fence) = ctx.world.get::<FencePath>(*e) {
            let before = fence.clone();
            let mut after = before.clone();
            after.points.iter_mut().for_each(|p| *p = plan(*p));
            after.elevation += translate.y;
            if after != before {
                ctx.apply(Change::FencePath {
                    id: *id,
                    before,
                    after,
                });
            }
        } else {
            let before = *ctx.world.get::<Transform>(*e).unwrap();
            let after = if absolute.is_some() {
                let mut after = before;
                after.translation = args.triple("position").unwrap_or(after.translation);
                if let Some(r) = args.triple("rotation_deg") {
                    after.rotation = Quat::from_euler(
                        EulerRot::XYZ,
                        r.x.to_radians(),
                        r.y.to_radians(),
                        r.z.to_radians(),
                    );
                }
                after.scale = args.triple("scale").unwrap_or(after.scale);
                after
            } else {
                let mut world = world_transform(ctx.world, *e);
                world.translation = moved(world.translation);
                world.rotation = turn * world.rotation;
                match ctx.world.get::<ChildOf>(*e).map(ChildOf::parent) {
                    Some(p) => GlobalTransform::from(world)
                        .reparented_to(&GlobalTransform::from(world_transform(ctx.world, p))),
                    None => world,
                }
            };
            if after != before {
                ctx.apply(Change::Transform {
                    id: *id,
                    before,
                    after,
                });
            }
        }
    }
    for change in walls.finish() {
        ctx.apply(change);
    }
    let out: Vec<_> = targets.iter().map(|(_, e)| brief(ctx.world, *e)).collect();
    Ok(json!({ "objects": out }).into())
}

pub(super) const COMMANDS: &[Command] = &[
    Command {
        name: "object.delete",
        description: "Delete objects (a group with its members).",
        params: &[Param::required("ids", Type::Ids, "Objects")],
        access: Access::Edit,
        run: delete,
    },
    Command {
        name: "object.duplicate",
        description: "Copy objects. The result's ids are the copies.",
        params: &[
            Param::required("ids", Type::Ids, "Objects"),
            Param::optional(
                "offset",
                Type::Triple(-WORLD, WORLD),
                "[x, y, z] for the copies",
            ),
        ],
        access: Access::Edit,
        run: duplicate,
    },
    Command {
        name: "object.group",
        description: "Group two or more free objects (not walls, surfaces, windows or fences).",
        params: &[Param::required("ids", Type::Ids, "Objects")],
        access: Access::Edit,
        run: group,
    },
    Command {
        name: "object.ungroup",
        description: "Dissolve groups.",
        params: &[Param::required("ids", Type::Ids, "Groups")],
        access: Access::Edit,
        run: ungroup,
    },
    Command {
        name: "object.transform",
        description: "Move, turn or scale objects. Either absolute position, rotation_deg and \
            scale (relative to the group it is in), or translate and rotate_y_deg about the \
            common centre; walls and fences take only the latter.",
        params: &[
            Param::required("ids", Type::Ids, "Objects"),
            Param::optional("position", Type::Triple(-WORLD, WORLD), "One object only"),
            Param::optional("rotation_deg", Type::Triple(-360.0, 360.0), "X, Y, Z"),
            Param::optional("scale", Type::Triple(0.001, 1000.0), ""),
            Param::optional("translate", Type::Triple(-WORLD, WORLD), "[x, y, z] to add"),
            Param::optional("rotate_y_deg", Type::Num(-360.0, 360.0), "Turn about Y"),
        ],
        access: Access::Edit,
        run: transform,
    },
];
