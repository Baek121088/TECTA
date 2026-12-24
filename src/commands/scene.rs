//! Reading the scene, the selection and the history.

use bevy::prelude::*;
use serde_json::{Map, Value, json};

use super::params::round;
use super::{Access, Args, Command, Ctx, Error, Outcome, Param, Type};
use crate::cameras::SceneCamera;
use crate::history::{History, HistoryRequest};
use crate::levels::Levels;
use crate::lighting::SceneLight;
use crate::mass::Mass;
use crate::materials::MaterialSlots;
use crate::paths::FencePath;
use crate::scene::{Ground, ObjectId};
use crate::selection::{Selected, SelectionCounter};
use crate::surfaces::Surface;
use crate::walls::Wall;
use crate::walls::fixtures::{FixtureKind, WallFixture};

pub(super) const KINDS: &[&str] = &[
    "wall",
    "floor",
    "ceiling",
    "roof",
    "mass",
    "stair",
    "townhouse",
    "fence",
    "window",
    "door",
    "light",
    "camera",
    "group",
    "array",
    "cloth",
    "asset",
    "ground",
    "object",
];

pub(super) fn id_param() -> &'static str {
    "id"
}

/// Scene objects by id, without the generated members of smart arrays.
pub(super) fn all(world: &mut World) -> Vec<(ObjectId, Entity)> {
    let mut query =
        world.query_filtered::<(&ObjectId, Entity), Without<crate::modules::ArrayMember>>();
    let mut list: Vec<_> = query.iter(world).map(|(id, e)| (*id, e)).collect();
    list.sort_unstable();
    list
}

pub(super) fn entity(world: &mut World, id: u64, param: &str) -> Result<Entity, Error> {
    all(world)
        .into_iter()
        .find(|(i, _)| i.0 == id)
        .map(|(_, e)| e)
        .ok_or_else(|| Error::new("not_found", format!("No object has id {id}")).param(param))
}

/// The entity of `id`, which has to carry `T` ("a wall").
pub(super) fn typed<T: Component>(
    world: &mut World,
    id: u64,
    param: &str,
    what: &str,
) -> Result<Entity, Error> {
    let e = entity(world, id, param)?;
    if world.get::<T>(e).is_none() {
        return Err(Error::new(
            "wrong_type",
            format!("Object {id} is a {}, not {what}", kind_of(world, e)),
        )
        .param(param));
    }
    Ok(e)
}

pub(super) fn kind_of(world: &World, e: Entity) -> &'static str {
    let at = world.entity(e);
    if at.contains::<Wall>() {
        "wall"
    } else if let Some(s) = at.get::<Surface>() {
        if s.roof {
            "roof"
        } else if s.ceiling {
            "ceiling"
        } else {
            "floor"
        }
    } else if let Some(m) = at.get::<Mass>() {
        if m.stair.is_some() {
            "stair"
        } else if m.design.is_some() {
            "townhouse"
        } else {
            "mass"
        }
    } else if at.contains::<FencePath>() {
        "fence"
    } else if let Some(f) = at.get::<WallFixture>() {
        match f.kind {
            FixtureKind::Window => "window",
            FixtureKind::Door => "door",
        }
    } else if at.contains::<SceneLight>() {
        "light"
    } else if at.contains::<SceneCamera>() {
        "camera"
    } else if at.contains::<crate::placement::Group>() {
        "group"
    } else if at.contains::<crate::modules::SmartArray>() {
        "array"
    } else if at.contains::<crate::cloth::Cloth>() {
        "cloth"
    } else if at.contains::<crate::library::Instance>() {
        "asset"
    } else if at.contains::<Ground>() {
        "ground"
    } else {
        "object"
    }
}

fn level_of(world: &World, e: Entity) -> Option<u64> {
    let at = world.entity(e);
    at.get::<Wall>()
        .map(|c| c.level)
        .or_else(|| at.get::<Surface>().map(|c| c.level))
        .or_else(|| at.get::<Mass>().map(|c| c.level))
        .or_else(|| at.get::<FencePath>().map(|c| c.level))
        .or_else(|| at.get::<WallFixture>().map(|c| c.level))
        .or_else(|| at.get::<crate::library::Instance>().map(|c| c.level))
}

/// The object's place in the world, from the data rather than the last
/// propagation, so it is right in the middle of a batch.
pub(super) fn world_transform(world: &World, e: Entity) -> Transform {
    let mut out = world.get::<Transform>(e).copied().unwrap_or_default();
    let mut current = e;
    while let Some(parent) = world.get::<ChildOf>(current).map(ChildOf::parent) {
        out = world
            .get::<Transform>(parent)
            .copied()
            .unwrap_or_default()
            .mul_transform(out);
        current = parent;
    }
    out
}

pub(super) fn v2(v: Vec2) -> Value {
    json!([round(v.x), round(v.y)])
}

pub(super) fn v3(v: Vec3) -> Value {
    json!([round(v.x), round(v.y), round(v.z)])
}

pub(super) fn num(v: f32) -> Value {
    json!(round(v))
}

fn transform_json(t: Transform) -> Value {
    let (x, y, z) = t.rotation.to_euler(EulerRot::XYZ);
    json!({
        "position": v3(t.translation),
        "rotation_deg": v3(Vec3::new(x, y, z) * 180.0 / std::f32::consts::PI),
        "scale": v3(t.scale),
    })
}

/// Id, name, type, level and position: what a list shows.
pub(super) fn brief(world: &World, e: Entity) -> Value {
    let id = world.get::<ObjectId>(e).map_or(0, |i| i.0);
    let mut out = json!({
        "id": id,
        "name": world.get::<Name>(e).map_or_else(|| format!("Object {id}"), |n| n.to_string()),
        "type": kind_of(world, e),
    });
    if let Some(level) = level_of(world, e) {
        out["level"] = level.into();
    }
    if let Some(parent) = world
        .get::<ChildOf>(e)
        .and_then(|c| world.get::<ObjectId>(c.parent()))
    {
        out["parent"] = parent.0.into();
    }
    if world.get::<Selected>(e).is_some() {
        out["selected"] = true.into();
    }
    out
}

/// Everything a command can read and write about one object.
pub(super) fn describe(world: &World, e: Entity) -> Value {
    let mut out = brief(world, e);
    if let Some(t) = world.get::<Transform>(e) {
        out["transform"] = transform_json(*t);
    }
    let fields = if let Some(w) = world.get::<Wall>(e) {
        super::build::wall_json(w)
    } else if let Some(s) = world.get::<Surface>(e) {
        super::build::surface_json(s)
    } else if let Some(m) = world.get::<Mass>(e) {
        super::solids::mass_json(m, world_transform(world, e))
    } else if let Some(f) = world.get::<FencePath>(e) {
        super::solids::fence_json(f)
    } else if let Some(f) = world.get::<WallFixture>(e) {
        super::build::fixture_json(f)
    } else if let Some(l) = world.get::<SceneLight>(e) {
        super::stage::light_json(l)
    } else if let Some(c) = world.get::<SceneCamera>(e) {
        super::stage::camera_json(c)
    } else {
        Value::Null
    };
    if let Value::Object(fields) = fields {
        for (key, value) in fields {
            out[key] = value;
        }
    }
    if let Some(placement) = world.get::<crate::placement::Placement>(e) {
        out["placement"] = super::assets::placement_json(placement);
    }
    if let Some(uv) = world.get::<crate::uv::AutoUv>(e).filter(|uv| uv.0) {
        out["auto_uv"] = uv.0.into();
    }
    if let Some(cloth) = world.get::<crate::cloth::Cloth>(e) {
        out["cloth"] = super::cloth::cloth_json(cloth);
    }
    if let Some(array) = world.get::<crate::modules::SmartArray>(e) {
        out["array"] = super::repeat::array_json(array);
    }
    if let Some(panels) = world
        .get::<crate::mass::panels::WallPanels>(e)
        .filter(|p| !p.0.is_empty())
    {
        out["panel_edits"] = panels.0.len().into();
    }
    if let Some(slots) = world.get::<MaterialSlots>(e).filter(|s| !s.is_empty()) {
        out["materials"] =
            super::stage::slots_json(slots, world.get::<crate::walls::Wall>(e).is_some());
    }
    out
}

/// The result of creating or editing one object.
pub(super) fn made(world: &World, e: Entity) -> Outcome {
    describe(world, e).into()
}

pub(super) const COMMANDS: &[Command] = &[
    Command {
        name: "scene.summary",
        description: "The levels, object counts, closed rooms and building outlines (what floor, \
            ceiling and roof commands call \"room\"), the selection, the project file and the \
            next undo step. Start here. Units are metres, Y is up, plan points are [x, z].",
        params: &[],
        access: Access::Read,
        run: summary,
    },
    Command {
        name: "object.list",
        description: "Scene objects, filtered. Returns id, name, type and level of each.",
        params: &[
            Param::optional("type", Type::Choice(KINDS), "Only this type"),
            Param::optional("level", Type::Id, "Only objects on this level"),
            Param::optional("name", Type::Text, "Only names containing this"),
            Param::optional("ids", Type::Ids, "Only these ids"),
            Param::optional("selected", Type::Bool, "Only selected, or only unselected"),
            Param::optional("limit", Type::Int(1, 1000), "At most this many (200)"),
            Param::optional("offset", Type::Int(0, 1_000_000), "Skip this many first"),
        ],
        access: Access::Read,
        run: list,
    },
    Command {
        name: "object.get",
        description: "All parameters of one object (a wall includes its openings).",
        params: &[Param::required("id", Type::Id, "Object id")],
        access: Access::Read,
        run: get,
    },
    Command {
        name: "selection.get",
        description: "The selected objects.",
        params: &[],
        access: Access::Read,
        run: |ctx, _| Ok(selected(ctx.world).into()),
    },
    Command {
        name: "selection.set",
        description: "Select objects, as clicking does. Not part of the undo history.",
        params: &[
            Param::required("ids", Type::Ids, "Objects"),
            Param::optional(
                "mode",
                Type::Choice(&["replace", "add", "remove"]),
                "Default replace",
            ),
        ],
        access: Access::Session,
        run: set_selection,
    },
    Command {
        name: "selection.clear",
        description: "Deselect everything.",
        params: &[],
        access: Access::Session,
        run: |ctx, _| {
            clear_selection(ctx.world);
            Ok(selected(ctx.world).into())
        },
    },
    Command {
        name: "history.list",
        description: "The labels of the steps that undo and redo would take, next one first.",
        params: &[],
        access: Access::Read,
        run: |ctx, _| Ok(history_json(ctx.world.resource::<History>()).into()),
    },
    Command {
        name: "history.undo",
        description: "Undo steps, as Ctrl+Z does (the user's own steps too).",
        params: &[Param::optional("count", Type::Int(1, 100), "Steps (1)")],
        access: Access::Session,
        run: |ctx, args| step_history(ctx, args, HistoryRequest::Undo),
    },
    Command {
        name: "history.redo",
        description: "Redo undone steps.",
        params: &[Param::optional("count", Type::Int(1, 100), "Steps (1)")],
        access: Access::Session,
        run: |ctx, args| step_history(ctx, args, HistoryRequest::Redo),
    },
];

fn summary(ctx: &mut Ctx, _: &Args) -> Result<Outcome, Error> {
    let world = &mut *ctx.world;
    let mut counts: Map<String, Value> = Map::new();
    for (_, e) in all(world) {
        let n = counts.entry(kind_of(world, e)).or_insert(0.into());
        *n = (n.as_u64().unwrap_or(0) + 1).into();
    }
    let levels = super::stage::levels_json(world.resource::<Levels>());
    let (rooms, outlines) = super::build::rooms_json(world);
    let project = super::files::project_json(world);
    let mut out = json!({
        "levels": levels,
        "objects": counts,
        "rooms": rooms,
        "outlines": outlines,
        "selection": selected(world)["ids"],
        "project": project,
    });
    let history = world.resource::<History>();
    out["undo"] = history.undo_label().into();
    out["redo"] = history.redo_label().into();
    Ok(out.into())
}

fn list(ctx: &mut Ctx, args: &Args) -> Result<Outcome, Error> {
    let world = &mut *ctx.world;
    let name = args.text("name").map(str::to_lowercase);
    let ids = args.has("ids").then(|| args.ids("ids"));
    let found: Vec<Value> = all(world)
        .into_iter()
        .filter(|(id, _)| ids.as_ref().is_none_or(|ids| ids.contains(&id.0)))
        .filter(|(_, e)| args.text("type").is_none_or(|t| kind_of(world, *e) == t))
        .filter(|(_, e)| {
            args.id("level")
                .is_none_or(|l| level_of(world, *e) == Some(l))
        })
        .filter(|(_, e)| {
            args.bool("selected")
                .is_none_or(|s| world.get::<Selected>(*e).is_some() == s)
        })
        .map(|(_, e)| brief(world, e))
        .filter(|b| {
            name.as_ref().is_none_or(|n| {
                b["name"]
                    .as_str()
                    .is_some_and(|have| have.to_lowercase().contains(n))
            })
        })
        .collect();
    let total = found.len();
    let offset = args.int("offset").unwrap_or(0) as usize;
    let limit = args.int("limit").unwrap_or(200) as usize;
    let page: Vec<Value> = found.into_iter().skip(offset).take(limit).collect();
    Ok(json!({ "total": total, "objects": page }).into())
}

fn get(ctx: &mut Ctx, args: &Args) -> Result<Outcome, Error> {
    let e = entity(ctx.world, args.id("id").unwrap_or(0), id_param())?;
    Ok(made(ctx.world, e))
}

fn selected(world: &mut World) -> Value {
    let ids: Vec<u64> = all(world)
        .into_iter()
        .filter(|(_, e)| world.get::<Selected>(*e).is_some())
        .map(|(id, _)| id.0)
        .collect();
    json!({ "ids": ids })
}

fn clear_selection(world: &mut World) {
    let mut query = world.query_filtered::<Entity, With<Selected>>();
    let chosen: Vec<Entity> = query.iter(world).collect();
    for e in chosen {
        world.entity_mut(e).remove::<Selected>();
    }
}

fn set_selection(ctx: &mut Ctx, args: &Args) -> Result<Outcome, Error> {
    let entities = args
        .ids("ids")
        .into_iter()
        .map(|id| entity(ctx.world, id, "ids"))
        .collect::<Result<Vec<_>, _>>()?;
    let mode = args.text("mode").unwrap_or("replace");
    if mode == "replace" {
        clear_selection(ctx.world);
    }
    for e in entities {
        if mode == "remove" {
            ctx.world.entity_mut(e).remove::<Selected>();
        } else if ctx.world.get::<Selected>(e).is_none() {
            let order = ctx.world.resource_mut::<SelectionCounter>().next();
            ctx.world.entity_mut(e).insert(order);
        }
    }
    Ok(selected(ctx.world).into())
}

fn history_json(history: &History) -> Value {
    json!({ "undo": history.undo_labels(), "redo": history.redo_labels() })
}

/// Queues the history requests the shortcuts would send, so tools drop
/// their half-done gestures too; they are applied later this frame.
fn step_history(ctx: &mut Ctx, args: &Args, request: HistoryRequest) -> Result<Outcome, Error> {
    let count = args.int("count").unwrap_or(1) as usize;
    let history = ctx.world.resource::<History>();
    let labels = match request {
        HistoryRequest::Undo => history.undo_labels(),
        HistoryRequest::Redo => history.redo_labels(),
    };
    if labels.is_empty() {
        return Err(Error::new("nothing_to_do", "The history has no such step"));
    }
    let taken: Vec<String> = labels.into_iter().take(count).collect();
    for _ in &taken {
        ctx.world.write_message(request);
    }
    Ok(json!({ "steps": taken }).into())
}
