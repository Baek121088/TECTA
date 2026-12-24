//! The Array tool, smart arrays and reusable modules.

use std::collections::{HashMap, HashSet};

use bevy::camera::primitives::Aabb;
use bevy::prelude::*;
use serde_json::{Value, json};

use super::params::WORLD;
use super::scene::{brief, entity, made, num, typed, v2, v3, world_transform};
use super::stage::level_arg;
use super::{Access, Args, Command, Ctx, Error, Outcome, Param, Type};
use crate::array::{ArrayMode, ArraySettings, MAX_COPIES};
use crate::history::{Change, ObjectSnapshot};
use crate::modules::{
    AssemblyId, AssemblyLibrary, MirrorAxis, RepetitionKind, SmartArray, generate_array_instances,
    normalize_template,
};
use crate::scene::{ObjectId, ObjectIds};
use crate::walls::Wall;

const WALL_PIECE: &str = "Not found; module.list gives the saved modules";
const MODES: &[&str] = &["line", "ring", "wall"];
const KINDS: &[&str] = &["linear", "vertical", "mirrored"];
const AXES: &[&str] = &["x", "z"];

/// What `object.get` shows of an editable array.
pub(super) fn array_json(a: &SmartArray) -> Value {
    let kind = RepetitionKind::ALL
        .iter()
        .position(|k| *k == a.kind)
        .unwrap_or(0);
    json!({
        "kind": KINDS[kind],
        "count": a.count,
        "spacing": v3(a.spacing),
        "vertical_spacing": num(a.vertical_spacing),
        "mirror_axis": AXES[usize::from(a.mirror_axis == MirrorAxis::Z)],
        "mirror_offset": num(a.mirror_offset),
        "source_objects": a.source.len(),
    })
}

/// The world transform of each root.
fn worlds(ctx: &Ctx, roots: &[(ObjectId, Entity)]) -> HashMap<ObjectId, Transform> {
    roots
        .iter()
        .map(|(id, e)| (*id, world_transform(ctx.world, *e)))
        .collect()
}

/// The middle of the objects in plan, from what the Array tool outlines.
fn centre_of(ctx: &Ctx, roots: &[(ObjectId, Entity)]) -> Vec2 {
    let mut lines = Vec::new();
    for (_, e) in roots {
        let global = GlobalTransform::from(world_transform(ctx.world, *e));
        crate::array::outline(
            ctx.world.get::<Wall>(*e),
            ctx.world.get::<Aabb>(*e),
            &global,
            &mut lines,
        );
    }
    let (low, high) = lines.iter().flatten().fold(
        (Vec3::splat(f32::INFINITY), Vec3::splat(f32::NEG_INFINITY)),
        |(lo, hi), p| (lo.min(*p), hi.max(*p)),
    );
    ((low + high) * 0.5).xz()
}

fn repeatable(ctx: &mut Ctx, args: &Args) -> Result<Vec<(ObjectId, Entity)>, Error> {
    let roots = super::objects::roots(ctx, args)?;
    for (id, e) in &roots {
        if ctx.world.get::<SmartArray>(*e).is_some() {
            return Err(Error::new(
                "not_allowed",
                format!("Object {} is already an editable array", id.0),
            )
            .param("ids"));
        }
    }
    Ok(roots)
}

fn make(ctx: &mut Ctx, args: &Args) -> Result<Outcome, Error> {
    let roots = repeatable(ctx, args)?;
    let defaults = ArraySettings::default();
    let mode = match args.text("mode") {
        Some("ring") => ArrayMode::Ring,
        Some("wall") => ArrayMode::Wall,
        _ => ArrayMode::Line,
    };
    for (name, wanted) in [
        ("step", ArrayMode::Line),
        ("centre", ArrayMode::Ring),
        ("angle", ArrayMode::Ring),
        ("rise", ArrayMode::Ring),
        ("path", ArrayMode::Wall),
        ("spacing", ArrayMode::Wall),
        ("fill", ArrayMode::Wall),
    ] {
        if args.has(name) && mode != wanted {
            return Err(Error::new("not_allowed", "This mode does not take that").param(name));
        }
    }
    let count = args.int("count").map_or(defaults.count, |v| v as u32);
    let mut settings = ArraySettings {
        mode,
        count,
        step: args.triple("step").unwrap_or(defaults.step),
        centre: args.pair("centre"),
        angle: args.num("angle").unwrap_or(defaults.angle),
        rise: args.num("rise").unwrap_or(defaults.rise),
        path: args.id("path").map(ObjectId),
        spacing: args.num("spacing").unwrap_or(defaults.spacing),
        fill: args.bool("fill").unwrap_or(defaults.fill),
    };
    if args.bool("full_circle") == Some(true) {
        if mode != ArrayMode::Ring || args.has("angle") {
            return Err(
                Error::new("not_allowed", "full_circle sets a ring's angle").param("full_circle")
            );
        }
        settings.angle = 360.0 / (count + 1) as f32;
    }
    let path = match mode {
        ArrayMode::Wall => {
            let id = args.id("path").ok_or_else(|| {
                Error::new("missing_param", "Give the wall to follow").param("path")
            })?;
            let e = typed::<Wall>(ctx.world, id, "path", "a wall")?;
            Some(ctx.world.get::<Wall>(e).unwrap().polyline())
        }
        _ => None,
    };
    let centre = centre_of(ctx, &roots);
    let moves = crate::array::placements(&settings, centre, path.as_deref());
    if moves.is_empty() {
        return Err(Error::new(
            "invalid_geometry",
            match mode {
                ArrayMode::Line => "Set a step that moves the copies",
                ArrayMode::Ring => "Set a turn or a rise",
                ArrayMode::Wall => "No room along this wall: shorter spacing, or the other way",
            },
        )
        .param("mode"));
    }
    let snapshots = super::objects::snapshots(ctx, &roots);
    let places: HashMap<ObjectId, (Transform, Option<GlobalTransform>)> = roots
        .iter()
        .map(|(id, e)| {
            let parent = ctx
                .world
                .get::<ChildOf>(*e)
                .map(|c| GlobalTransform::from(world_transform(ctx.world, c.parent())));
            (*id, (world_transform(ctx.world, *e), parent))
        })
        .collect();
    let (copies, left_out) = {
        let mut ids = ctx.world.resource_mut::<ObjectIds>();
        crate::array::copies(&snapshots, &moves, &places, &mut || ids.next())
    };
    if copies.is_empty() {
        return Err(Error::new("invalid_geometry", "Nothing here can be repeated").param("ids"));
    }
    let ids: Vec<u64> = copies.iter().map(|c| c.id.0).collect();
    ctx.label(format!(
        "Array {} × {}",
        moves.len(),
        match roots.len() {
            1 => "object".to_owned(),
            n => format!("{n} objects"),
        }
    ));
    ctx.apply(Change::Create(copies));
    Ok(json!({ "copies": moves.len(), "ids": ids, "left_out": left_out }).into())
}

/// The settings of a smart array that `args` names, over `a`.
fn set_array(a: &mut SmartArray, args: &Args) -> Result<(), Error> {
    let vertical = a.kind == RepetitionKind::Vertical;
    let mirrored = a.kind == RepetitionKind::Mirrored;
    let linear = a.kind == RepetitionKind::Linear;
    for (name, applies) in [
        ("count", !mirrored),
        ("spacing", linear),
        ("vertical_spacing", vertical),
        ("mirror_axis", mirrored),
        ("mirror_offset", mirrored),
    ] {
        if args.has(name) && !applies {
            return Err(
                Error::new("not_allowed", "This kind of array does not take that").param(name),
            );
        }
    }
    a.count = args.int("count").map_or(a.count, |v| v as u32);
    a.spacing = args.triple("spacing").unwrap_or(a.spacing);
    a.vertical_spacing = args.num("vertical_spacing").unwrap_or(a.vertical_spacing);
    if let Some(axis) = args.text("mirror_axis") {
        a.mirror_axis = if axis == "z" {
            MirrorAxis::Z
        } else {
            MirrorAxis::X
        };
    }
    a.mirror_offset = args.num("mirror_offset").unwrap_or(a.mirror_offset);
    Ok(())
}

fn add_array(
    ctx: &mut Ctx,
    name: impl FnOnce(u64) -> String,
    translation: Vec3,
    array: SmartArray,
) -> Result<Outcome, Error> {
    let id = ctx.world.resource_mut::<ObjectIds>().next();
    ctx.apply(Change::Create(vec![ObjectSnapshot {
        id,
        name: Some(Name::new(name(id.0))),
        transform: Transform::from_translation(translation),
        smart_array: Some(Box::new(array)),
        ..default()
    }]));
    let e = entity(ctx.world, id.0, "id")?;
    Ok(made(ctx.world, e))
}

fn create(ctx: &mut Ctx, args: &Args) -> Result<Outcome, Error> {
    let roots = repeatable(ctx, args)?;
    let kind = RepetitionKind::ALL[KINDS
        .iter()
        .position(|k| Some(*k) == args.text("kind"))
        .unwrap_or(0)];
    let snapshots = super::objects::snapshots(ctx, &roots);
    let (anchor, source) = normalize_template(&snapshots, &worlds(ctx, &roots));
    let level = ctx
        .world
        .resource::<crate::levels::Levels>()
        .current()
        .height;
    let mut array = SmartArray {
        kind,
        vertical_spacing: level.max(0.5),
        source,
        ..default()
    };
    set_array(&mut array, args)?;
    ctx.label(format!("Create {} array", kind.label()));
    ctx.apply(Change::Delete(snapshots));
    add_array(
        ctx,
        |id| format!("{} array {id}", kind.label()),
        anchor,
        array,
    )
}

fn update(ctx: &mut Ctx, args: &Args) -> Result<Outcome, Error> {
    let id = args.id("id").unwrap_or(0);
    let e = typed::<SmartArray>(ctx.world, id, "id", "an editable array")?;
    let before = ctx.world.get::<SmartArray>(e).unwrap().clone();
    let mut after = before.clone();
    set_array(&mut after, args)?;
    ctx.label("Edit repeat");
    if after != before {
        ctx.apply(Change::SmartArray {
            id: ObjectId(id),
            before,
            after,
        });
    }
    Ok(made(ctx.world, e))
}

fn dissolve(ctx: &mut Ctx, args: &Args) -> Result<Outcome, Error> {
    let id = args.id("id").unwrap_or(0);
    let e = typed::<SmartArray>(ctx.world, id, "id", "an editable array")?;
    let array = ctx.world.get::<SmartArray>(e).unwrap().clone();
    let world = world_transform(ctx.world, e);
    // Made from the array's own data, so it does not matter whether the
    // viewport has caught up with the last change to it.
    let mut members = {
        let mut ids = ctx.world.resource_mut::<ObjectIds>();
        generate_array_instances(&array, world.translation, &mut || ids.next())
    };
    let made: HashSet<ObjectId> = members.iter().map(|m| m.id).collect();
    for member in &mut members {
        if member.parent.is_some_and(|p| made.contains(&p)) {
            continue;
        }
        member.parent = None;
        if member.wall.is_none() && member.surface.is_none() && member.fence.is_none() {
            member.transform = world.mul_transform(member.transform);
        }
    }
    let ids: Vec<u64> = members.iter().map(|m| m.id.0).collect();
    let gone = super::objects::snapshots(ctx, &[(ObjectId(id), e)]);
    ctx.label("Separate the copies");
    ctx.apply(Change::Delete(gone));
    ctx.apply(Change::Create(members));
    Ok(json!({ "ids": ids }).into())
}

fn modules(ctx: &mut Ctx) -> Vec<Value> {
    ctx.world
        .resource::<AssemblyLibrary>()
        .list()
        .iter()
        .map(|a| json!({ "module": a.id.0, "name": a.name, "objects": a.members.len() }))
        .collect()
}

fn list(ctx: &mut Ctx, _: &Args) -> Result<Outcome, Error> {
    Ok(json!({ "modules": modules(ctx) }).into())
}

fn module_of(ctx: &Ctx, args: &Args) -> Result<AssemblyId, Error> {
    let id = AssemblyId(args.id("module").unwrap_or(0));
    let library = ctx.world.resource::<AssemblyLibrary>();
    if library.get(id).is_none() {
        let have: Vec<u64> = library.list().iter().map(|a| a.id.0).collect();
        return Err(Error::new("not_found", WALL_PIECE)
            .param("module")
            .allowed(json!(have)));
    }
    Ok(id)
}

fn save(ctx: &mut Ctx, args: &Args) -> Result<Outcome, Error> {
    let roots = super::objects::roots(ctx, args)?;
    let snapshots = super::objects::snapshots(ctx, &roots);
    let worlds = worlds(ctx, &roots);
    let name = args.text("name").unwrap_or_default().to_owned();
    let id = ctx
        .world
        .resource_mut::<AssemblyLibrary>()
        .save_from_snapshots(name, &snapshots, &worlds)
        .ok_or_else(|| Error::new("invalid_value", "Nothing to save").param("ids"))?;
    let name = ctx
        .world
        .resource::<AssemblyLibrary>()
        .get(id)
        .map(|a| a.name.clone());
    Ok(json!({ "module": id.0, "name": name }).into())
}

fn place(ctx: &mut Ctx, args: &Args) -> Result<Outcome, Error> {
    let id = module_of(ctx, args)?;
    let level = level_arg(ctx.world, args)?;
    let at = args.pair("at").unwrap_or_default();
    let at = Vec3::new(at.x, level.elevation, at.y);
    let assembly = ctx
        .world
        .resource::<AssemblyLibrary>()
        .get(id)
        .cloned()
        .ok_or_else(|| Error::new("not_found", WALL_PIECE).param("module"))?;
    if args.bool("as_array") == Some(true) {
        let array = SmartArray {
            vertical_spacing: level.height.max(0.5),
            source: assembly.members,
            ..default()
        };
        ctx.label(format!("Place {} array", assembly.name));
        return add_array(ctx, |_| format!("{} array", assembly.name), at, array);
    }
    let snapshots = ctx
        .world
        .resource_scope(|world, library: Mut<AssemblyLibrary>| {
            let mut ids = world.resource_mut::<ObjectIds>();
            library.instantiate(id, at, level.id, &mut || ids.next())
        });
    let snapshots = snapshots.unwrap_or_default();
    let new: HashSet<ObjectId> = snapshots.iter().map(|s| s.id).collect();
    let roots: Vec<u64> = snapshots
        .iter()
        .filter(|s| s.parent.is_none_or(|p| !new.contains(&p)))
        .map(|s| s.id.0)
        .collect();
    ctx.label(format!("Place module {}", assembly.name));
    ctx.apply(Change::Create(snapshots));
    let mut objects = Vec::new();
    for id in roots {
        let e = entity(ctx.world, id, "module")?;
        objects.push(brief(ctx.world, e));
    }
    Ok(json!({ "at": v2(at.xz()), "objects": objects }).into())
}

fn delete(ctx: &mut Ctx, args: &Args) -> Result<Outcome, Error> {
    let id = module_of(ctx, args)?;
    if args.bool("confirm") != Some(true) {
        return Err(Error::new(
            "confirmation_required",
            "Deleting a saved module cannot be undone; pass confirm: true",
        )
        .param("confirm"));
    }
    ctx.world.resource_mut::<AssemblyLibrary>().remove(id);
    Ok(json!({ "modules": modules(ctx) }).into())
}

const IDS: Param = Param::required("ids", Type::Ids, "Objects");
const MODULE: Param = Param::required("module", Type::Id, "From module.list");
const COUNT: Param = Param::optional("count", Type::Int(1, MAX_COPIES as i64), "");
const SPACING: Param = Param::optional(
    "spacing",
    Type::Triple(-200.0, 200.0),
    "Linear: step [x, y, z]",
);
const VERTICAL: Param = Param::optional(
    "vertical_spacing",
    Type::Num(-50.0, 50.0),
    "Vertical: floor to floor",
);
const AXIS: Param = Param::optional("mirror_axis", Type::Choice(AXES), "Mirrored");
const OFFSET: Param = Param::optional(
    "mirror_offset",
    Type::Num(-200.0, 200.0),
    "Mirrored: plane, from the array's origin",
);

pub(super) const COMMANDS: &[Command] = &[
    Command {
        name: "array.make",
        description: "The Array tool: independent copies along a line, around a centre or along \
            a wall. count is copies besides the originals.",
        params: &[
            IDS,
            Param::required("mode", Type::Choice(MODES), ""),
            Param::optional("count", Type::Int(1, MAX_COPIES as i64), "Default 3"),
            Param::optional("step", Type::Triple(-500.0, 500.0), "Line: [x, y, z]"),
            Param::optional(
                "centre",
                Type::Pair(-WORLD, WORLD),
                "Ring: plan point, default the objects' middle",
            ),
            Param::optional("angle", Type::Num(-360.0, 360.0), "Ring: degrees per copy"),
            Param::optional("rise", Type::Num(-50.0, 50.0), "Ring: height per copy"),
            Param::optional(
                "full_circle",
                Type::Bool,
                "Ring: share the circle among originals and copies",
            ),
            Param::optional("path", Type::Id, "Wall mode: the wall to follow"),
            Param::optional(
                "spacing",
                Type::Num(-100.0, 100.0),
                "Wall mode: metres apart",
            ),
            Param::optional(
                "fill",
                Type::Bool,
                "Wall mode: as many as fit, default true",
            ),
        ],
        access: Access::Edit,
        run: make,
    },
    Command {
        name: "array.create",
        description: "Turn objects into one editable array (linear, vertical or mirrored) that \
            array.update can change.",
        params: &[
            IDS,
            Param::required("kind", Type::Choice(KINDS), ""),
            COUNT,
            SPACING,
            VERTICAL,
            AXIS,
            OFFSET,
        ],
        access: Access::Edit,
        run: create,
    },
    Command {
        name: "array.update",
        description: "Change an editable array.",
        params: &[
            Param::required("id", Type::Id, "Editable array"),
            COUNT,
            SPACING,
            VERTICAL,
            AXIS,
            OFFSET,
        ],
        access: Access::Edit,
        run: update,
    },
    Command {
        name: "array.dissolve",
        description: "Make an editable array real: independent objects (with new ids).",
        params: &[Param::required("id", Type::Id, "Editable array")],
        access: Access::Edit,
        run: dissolve,
    },
    Command {
        name: "module.list",
        description: "The saved modules of this project.",
        params: &[],
        access: Access::Read,
        run: list,
    },
    Command {
        name: "module.save",
        description: "Save objects as a reusable module. Not on the undo stack, as in the editor.",
        params: &[IDS, Param::optional("name", Type::Text, "")],
        access: Access::Session,
        run: save,
    },
    Command {
        name: "module.place",
        description: "Place a saved module, as objects or as an editable linear array.",
        params: &[
            MODULE,
            Param::optional(
                "at",
                Type::Pair(-WORLD, WORLD),
                "Plan point, default [0, 0]",
            ),
            Param::optional("level", Type::Id, "Default: the active level"),
            Param::optional("as_array", Type::Bool, ""),
        ],
        access: Access::Edit,
        run: place,
    },
    Command {
        name: "module.delete",
        description: "Forget a saved module (placed copies stay). Cannot be undone.",
        params: &[
            MODULE,
            Param::optional("confirm", Type::Bool, "Must be true"),
        ],
        access: Access::Session,
        run: delete,
    },
];
