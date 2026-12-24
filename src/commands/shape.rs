//! The Shape tool's edits: points, edges and faces of a mass, its finish,
//! and editable copies of what follows settings of its own.

use bevy::math::Affine3A;
use bevy::prelude::*;
use serde_json::json;

use super::params::WORLD;
use super::scene::{describe, entity, typed, world_transform};
use super::{Access, Args, Command, Ctx, Error, Outcome, Param, Type};
use crate::history::{Change, snapshot_tree};
use crate::mass::Mass;
use crate::mass::round::Finish;
use crate::mass::shape::edge;
use crate::scene::ObjectId;
use crate::shape::{Amounts, Op, Picks, apply};

const ID: Param = Param::required("id", Type::Id, "A mass");
const POINTS: Param = Param::optional("points", Type::Ids, "Vertices, from mass.inspect");
const EDGES: Param = Param::optional("edges", Type::Edges, "Each its two vertex numbers");
const FACES: Param = Param::optional("faces", Type::Ids, "Face numbers");

fn free(ctx: &mut Ctx, id: u64) -> Result<(Entity, Mass), Error> {
    let e = typed::<Mass>(ctx.world, id, "id", "a mass")?;
    let mass = ctx.world.get::<Mass>(e).unwrap().clone();
    if mass.generated() {
        return Err(Error::new(
            "not_allowed",
            "It follows settings of its own: use object.editable_copy first",
        )
        .param("id"));
    }
    Ok((e, mass))
}

fn picks(args: &Args, mass: &Mass) -> Result<Picks, Error> {
    let bad = |param: &str, what: String| Err(Error::new("not_found", what).param(param));
    let mut out = Picks::default();
    for v in args.ids("points") {
        if v as usize >= mass.vertices.len() {
            return bad("points", format!("There is no vertex {v}"));
        }
        out.points.insert(v as u32);
    }
    for f in args.ids("faces") {
        if f as usize >= mass.faces.len() {
            return bad("faces", format!("There is no face {f}"));
        }
        out.faces.insert(f as usize);
    }
    let owner = mass.edges();
    for (a, b) in args.edges("edges") {
        if !owner.contains_key(&(a, b)) && !owner.contains_key(&(b, a)) {
            return bad("edges", format!("There is no edge between {a} and {b}"));
        }
        out.edges.insert(edge(a, b));
    }
    Ok(out)
}

fn record(ctx: &mut Ctx, id: u64, before: Mass, after: Mass) {
    ctx.apply(Change::Mass {
        id: ObjectId(id),
        before,
        after,
    });
}

fn told(ctx: &mut Ctx, e: Entity, picks: &Picks) -> Outcome {
    let mut out = describe(ctx.world, e);
    out["picked"] = json!({
        "points": picks.points,
        "edges": picks.edges.iter().map(|(a, b)| [a, b]).collect::<Vec<_>>(),
        "faces": picks.faces,
    });
    out.into()
}

fn transform(ctx: &mut Ctx, args: &Args) -> Result<Outcome, Error> {
    let id = args.id("id").unwrap_or(0);
    let (e, before) = free(ctx, id)?;
    let picks = picks(args, &before)?;
    let points = picks.all_points(&before);
    if points.is_empty() {
        return Err(Error::new("missing", "Name points, edges or faces").param("points"));
    }
    let world = GlobalTransform::from(world_transform(ctx.world, e));
    let pivot = args.triple("pivot").unwrap_or_else(|| {
        points
            .iter()
            .map(|&v| world.transform_point(before.vertices[v as usize]))
            .sum::<Vec3>()
            / points.len() as f32
    });
    let turn = args.triple("rotate").unwrap_or_default() * std::f32::consts::PI / 180.0;
    let by = Affine3A::from_translation(pivot + args.triple("move").unwrap_or_default())
        * Affine3A::from_quat(Quat::from_euler(EulerRot::YXZ, turn.y, turn.x, turn.z))
        * Affine3A::from_scale(args.triple("scale").unwrap_or(Vec3::ONE))
        * Affine3A::from_translation(-pivot);
    let here = world.affine();
    let mut after = before.clone();
    after.transform(&points, &(here.inverse() * by * here));
    if after == before || !after.sound() {
        return Err(Error::new("no_change", "Nothing would move").param("move"));
    }
    ctx.label(format!("Move {}", picks.describe()));
    record(ctx, id, before, after);
    Ok(told(ctx, e, &picks))
}

const OPS: &[&str] = &[
    "extrude", "cut", "merge", "round", "flatten", "fill", "remove",
];

fn edit(ctx: &mut Ctx, args: &Args) -> Result<Outcome, Error> {
    let id = args.id("id").unwrap_or(0);
    let (e, before) = free(ctx, id)?;
    let picks = picks(args, &before)?;
    let name = args.text("op").unwrap_or_default();
    let i = OPS.iter().position(|o| *o == name).unwrap_or(0);
    let op = Op::ALL[i];
    let default = Amounts::default();
    let amounts = Amounts {
        distance: args.num("distance").unwrap_or(default.distance),
        width: args.num("width").unwrap_or(default.width),
        segments: args
            .int("segments")
            .map_or(default.segments, |n| n as usize),
    };
    let (after, next) = apply(op, &before, &picks, amounts)
        .map_err(|why| Error::new("invalid_geometry", why).param("op"))?;
    ctx.label(op.label());
    record(ctx, id, before, after);
    Ok(told(ctx, e, &next))
}

fn finish(ctx: &mut Ctx, args: &Args) -> Result<Outcome, Error> {
    let id = args.id("id").unwrap_or(0);
    let (e, before) = free(ctx, id)?;
    let after = Mass {
        finish: Finish {
            round: args.num("round").unwrap_or(before.finish.round),
            smooth: args.bool("smooth").unwrap_or(before.finish.smooth),
        },
        ..before.clone()
    };
    if after != before {
        ctx.label("Finish edges");
        record(ctx, id, before, after);
    }
    Ok(describe(ctx.world, e).into())
}

fn editable_copy(ctx: &mut Ctx, args: &Args) -> Result<Outcome, Error> {
    let id = args.id("id").unwrap_or(0);
    entity(ctx.world, id, "id")?;
    let copy = crate::copies::plan(ctx.world, ObjectId(id))
        .map_err(|why| Error::new("not_allowed", why).param("id"))?;
    let new = copy.id.0;
    ctx.label("Make editable");
    ctx.apply(Change::Create(vec![copy]));
    let e = entity(ctx.world, new, "id")?;
    let mut out = describe(ctx.world, e);
    out["original"] = json!(id);
    Ok(out.into())
}

fn bring_back(ctx: &mut Ctx, args: &Args) -> Result<Outcome, Error> {
    let id = args.id("id").unwrap_or(0);
    let e = typed::<Mass>(ctx.world, id, "id", "a mass")?;
    let Some(of) = ctx.world.get::<Mass>(e).and_then(|m| m.copy_of) else {
        return Err(Error::new("not_allowed", "It is not an editable copy").param("id"));
    };
    let mut state =
        bevy::ecs::system::SystemState::<Query<crate::history::SnapshotItem>>::new(ctx.world);
    let mut gone = Vec::new();
    if let Ok(items) = state.get(ctx.world) {
        snapshot_tree(e, &items, &mut gone);
    }
    ctx.label("Bring the original back");
    ctx.apply(Change::Delete(gone));
    Ok(json!({ "id": of.0 }).into())
}

pub(super) const COMMANDS: &[Command] = &[
    Command {
        name: "mass.transform",
        description: "Move, turn or scale points, edges or faces of a mass, in world space.",
        params: &[
            ID,
            POINTS,
            EDGES,
            FACES,
            Param::optional("move", Type::Triple(-WORLD, WORLD), "Metres"),
            Param::optional(
                "rotate",
                Type::Triple(-360.0, 360.0),
                "Degrees about X, Y, Z",
            ),
            Param::optional(
                "scale",
                Type::Triple(0.001, 1000.0),
                "Factors along X, Y, Z",
            ),
            Param::optional(
                "pivot",
                Type::Triple(-WORLD, WORLD),
                "Default: the middle of the points",
            ),
        ],
        access: Access::Edit,
        run: transform,
    },
    Command {
        name: "mass.edit",
        description: "Edit points, edges or faces of a mass: extrude faces together, cut across \
            faces (one edge: all the way round), merge, round edges, flatten, fill holes, remove.",
        params: &[
            ID,
            Param::required("op", Type::Choice(OPS), ""),
            POINTS,
            EDGES,
            FACES,
            Param::optional(
                "distance",
                Type::Num(-500.0, 500.0),
                "Extrude: metres, default 0.2",
            ),
            Param::optional(
                "width",
                Type::Num(0.001, 50.0),
                "Round: metres, default 0.05",
            ),
            Param::optional(
                "segments",
                Type::Int(1, 12),
                "Round: 1 chamfers (default); more round",
            ),
        ],
        access: Access::Edit,
        run: edit,
    },
    Command {
        name: "mass.finish",
        description: "How a mass is drawn: every sharp edge rounded a little, slight turns shaded \
            as curves. Its faces stay as they are.",
        params: &[
            ID,
            Param::optional("round", Type::Num(0.0, 0.5), "Radius in metres; 0 is sharp"),
            Param::optional(
                "smooth",
                Type::Bool,
                "Shade faces that turn a little as one curve",
            ),
        ],
        access: Access::Edit,
        run: finish,
    },
    Command {
        name: "object.editable_copy",
        description: "Replace a wall, floor, roof, stair, ornament or placed model by a mass with \
            the same shape and materials, to edit freely. The original is kept out of sight.",
        params: &[Param::required("id", Type::Id, "")],
        access: Access::Edit,
        run: editable_copy,
    },
    Command {
        name: "object.bring_back",
        description: "Remove an editable copy and show what it was made from again.",
        params: &[Param::required("id", Type::Id, "The editable copy")],
        access: Access::Edit,
        run: bring_back,
    },
];
