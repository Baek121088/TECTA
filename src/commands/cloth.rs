//! Curtains and tablecloths: making them, their solver settings, running
//! the simulation and baking the result.

use std::time::{Duration, Instant};

use bevy::camera::primitives::Aabb;
use bevy::prelude::*;
use serde_json::{Value, json};

use super::scene::{entity, made, num, typed, v3, world_transform};
use super::{Access, Args, Command, Ctx, Error, Outcome, Param, Type};
use crate::cloth::{Cloth, Pins, Settings, Shape, Snapshot, State, fit};
use crate::history::{Change, ObjectSnapshot};
use crate::scene::{Ground, ObjectId, ObjectIds};
use crate::walls::{fixtures::WallFixture, openings::OpeningFrame};

const KINDS: &[&str] = &["curtain", "tablecloth"];
const PINS: [Pins; 4] = [Pins::Top, Pins::Ends, Pins::Corners, Pins::None];
const PIN_NAMES: &[&str] = &["top", "ends", "corners", "none"];
const SHAPES: &[&str] = &["box", "sphere"];

/// What `object.get` shows of a live cloth.
pub(super) fn cloth_json(c: &Cloth) -> Value {
    let s = c.settings;
    let pins = PINS.iter().position(|p| *p == s.pins).unwrap_or(0);
    json!({
        "kind": KINDS[usize::from(!s.curtain)],
        "size": [num(s.size.x), num(s.size.y)],
        "cells": [s.cells.x, s.cells.y],
        "pins": PIN_NAMES[pins],
        "mass": num(s.mass),
        "gravity": num(s.gravity),
        "damping": num(s.damping),
        "stretch": num(s.stretch),
        "bend": num(s.bend),
        "wind": v3(s.wind),
        "wind_pressure": num(s.pressure),
        "ground": num(s.ground),
        "support": s.support.map(|i| i.0),
        "support_shape": SHAPES[usize::from(s.shape == Shape::Sphere)],
        "shape_id": format!("{:016x}", c.shape_id()),
        "running": c.running,
        "at_rest": c.at_rest(),
    })
}

fn set(s: &mut Settings, ctx: &mut Ctx, args: &Args) -> Result<(), Error> {
    if let Some([x, y]) = args.pair("size").map(|v| v.to_array()) {
        s.size = Vec2::new(x, y);
    }
    if let Some(cells) = args.pair("cells") {
        if cells.fract() != Vec2::ZERO {
            return Err(Error::new("invalid_value", "cells are whole numbers").param("cells"));
        }
        s.cells = cells.as_uvec2();
    }
    if let Some(pins) = args.text("pins") {
        s.pins = PINS[PIN_NAMES.iter().position(|p| *p == pins).unwrap_or(0)];
    }
    s.mass = args.num("mass").unwrap_or(s.mass);
    s.gravity = args.num("gravity").unwrap_or(s.gravity);
    s.damping = args.num("damping").unwrap_or(s.damping);
    s.stretch = args.num("stretch").unwrap_or(s.stretch);
    s.bend = args.num("bend").unwrap_or(s.bend);
    s.wind = args.triple("wind").unwrap_or(s.wind);
    s.pressure = args.num("wind_pressure").unwrap_or(s.pressure);
    s.ground = args.num("ground").unwrap_or(s.ground);
    if let Some(id) = args.id("support") {
        let e = entity(ctx.world, id, "support")?;
        if ctx.world.get::<Cloth>(e).is_some() || ctx.world.get::<Ground>(e).is_some() {
            return Err(
                Error::new("not_allowed", "Cloth and the ground are not supports").param("support"),
            );
        }
        s.support = Some(ObjectId(id));
    }
    if args.flag("no_support") {
        s.support = None;
    }
    if let Some(shape) = args.text("support_shape") {
        s.shape = if shape == "sphere" {
            Shape::Sphere
        } else {
            Shape::Box
        };
    }
    Ok(())
}

fn create(ctx: &mut Ctx, args: &Args) -> Result<Outcome, Error> {
    let curtain = args.text("kind") == Some("curtain");
    let ground = ctx
        .world
        .resource::<crate::levels::Levels>()
        .current()
        .elevation;
    let mut plan = fit::free(ground);
    let mut hang = None;
    let mut parent = None;
    if let Some(id) = args.id("target") {
        let e = entity(ctx.world, id, "target")?;
        if ctx.world.get::<Cloth>(e).is_some() || ctx.world.get::<Ground>(e).is_some() {
            return Err(Error::new("not_allowed", "Cloth can't be fitted to that").param("target"));
        }
        let id = ObjectId(id);
        let window = ctx.world.get::<WallFixture>(e).cloned();
        let bounds = ctx
            .world
            .get::<Aabb>(e)
            .copied()
            .or_else(|| window.as_ref().map(|_| Aabb::default()));
        let global = GlobalTransform::from(world_transform(ctx.world, e));
        let openings = ctx
            .world
            .get::<OpeningFrame>(e)
            .map(fit::openings)
            .unwrap_or_default();
        if let Some(number) = args.int("opening") {
            let (_, transform, size) = openings
                .iter()
                .find(|(i, ..)| *i as i64 + 1 == number)
                .ok_or_else(|| {
                    let have: Vec<usize> = openings.iter().map(|(i, ..)| i + 1).collect();
                    Error::new("not_found", "The wall has no such opening")
                        .param("opening")
                        .allowed(json!(have))
                })?;
            if !curtain {
                return Err(
                    Error::new("not_allowed", "An opening takes a curtain").param("opening")
                );
            }
            plan.curtain.size = *size;
            hang = Some(*transform);
            parent = Some(id);
        } else {
            let bounds = bounds.ok_or_else(|| {
                Error::new("not_ready", "That object has no size to fit to yet").param("target")
            })?;
            plan = fit::around(ground, id, &global, &bounds, window.as_ref());
            parent = Some(id);
        }
    } else if args.has("opening") {
        return Err(Error::new("missing_param", "Which wall?").param("target"));
    }
    let (mut settings, mut transform) = if curtain {
        (plan.curtain, hang.unwrap_or(plan.mount))
    } else {
        // A tablecloth falls on its support; it does not hang from it.
        parent = None;
        (plan.table, plan.drop)
    };
    set(&mut settings, ctx, args)?;
    settings.size = settings.size.clamp(Vec2::splat(0.2), Vec2::splat(20.));
    if let Some(position) = args.triple("position") {
        if parent.is_some() {
            return Err(Error::new(
                "not_allowed",
                "A fitted curtain hangs from its target; move it with object.transform",
            )
            .param("position"));
        }
        transform.translation = position;
    }
    let name = if curtain { "Curtain" } else { "Tablecloth" };
    let id = ctx.world.resource_mut::<ObjectIds>().next();
    let material = ctx
        .world
        .resource_mut::<Assets<StandardMaterial>>()
        .add(fit::fabric());
    ctx.label(format!("Create {name}"));
    ctx.apply(Change::Create(vec![ObjectSnapshot {
        id,
        name: Some(Name::new(name)),
        parent,
        transform,
        cloth: Some(Snapshot::new(settings)),
        material: Some(material),
        ..default()
    }]));
    let e = entity(ctx.world, id.0, "id")?;
    Ok(made(ctx.world, e))
}

fn cloth_of(ctx: &mut Ctx, args: &Args) -> Result<(u64, Entity), Error> {
    let id = args.id("id").unwrap_or(0);
    let e = typed::<Cloth>(ctx.world, id, "id", "a live cloth (a baked one is a mesh)")?;
    Ok((id, e))
}

fn change(ctx: &mut Ctx, id: u64, e: Entity, label: &str, after: State) {
    let before = State::Live(ctx.world.get::<Cloth>(e).unwrap().snapshot());
    ctx.label(label);
    ctx.apply(Change::Cloth {
        id: ObjectId(id),
        before,
        after,
    });
}

fn update(ctx: &mut Ctx, args: &Args) -> Result<Outcome, Error> {
    let (id, e) = cloth_of(ctx, args)?;
    let old = ctx.world.get::<Cloth>(e).unwrap().settings;
    let mut new = old;
    set(&mut new, ctx, args)?;
    if new != old {
        change(ctx, id, e, "Edit cloth", State::Live(Snapshot::new(new)));
    }
    Ok(made(ctx.world, e))
}

fn reset(ctx: &mut Ctx, args: &Args) -> Result<Outcome, Error> {
    let (id, e) = cloth_of(ctx, args)?;
    let settings = ctx.world.get::<Cloth>(e).unwrap().settings;
    change(
        ctx,
        id,
        e,
        "Reset cloth",
        State::Live(Snapshot::new(settings)),
    );
    Ok(made(ctx.world, e))
}

fn bake(ctx: &mut Ctx, args: &Args) -> Result<Outcome, Error> {
    let (id, e) = cloth_of(ctx, args)?;
    let mesh = match ctx.world.get::<Mesh3d>(e) {
        Some(mesh) => mesh.0.clone(),
        None => {
            let mesh = ctx.world.get::<Cloth>(e).unwrap().mesh();
            ctx.world.resource_mut::<Assets<Mesh>>().add(mesh)
        }
    };
    change(ctx, id, e, "Bake cloth", State::Baked(mesh));
    Ok(made(ctx.world, e))
}

fn simulate(ctx: &mut Ctx, args: &Args) -> Result<Outcome, Error> {
    let (_, e) = cloth_of(ctx, args)?;
    let run = args.bool("run").unwrap_or(true);
    let wait = args.num("wait_seconds");
    if wait.is_some() && !run {
        return Err(Error::new("not_allowed", "Only a running cloth settles").param("wait_seconds"));
    }
    let mut cloth = ctx.world.get_mut::<Cloth>(e).unwrap();
    if run {
        cloth.start();
    } else {
        cloth.running = false;
    }
    let Some(wait) = wait else {
        return Ok(made(ctx.world, e));
    };
    let started = Instant::now();
    let limit = Duration::from_secs_f32(wait);
    Ok(Outcome::Wait(Box::new(move |world| {
        let Some(cloth) = world.get::<Cloth>(e) else {
            return Some(Err(Error::new("not_found", "The cloth is gone").param("id")));
        };
        (cloth.at_rest() || !cloth.running || started.elapsed() >= limit)
            .then(|| Ok(super::scene::describe(world, e)))
    })))
}

macro_rules! cloth_params {
    ($($first:expr),*) => {
        &[
            $($first,)*
            Param::optional("size", Type::Pair(0.2, 20.0), "Width and drop or depth"),
            Param::optional("cells", Type::Pair(4.0, 48.0), "Grid cells"),
            Param::optional("pins", Type::Choice(PIN_NAMES), "Top row, top ends, corners or free"),
            Param::optional("mass", Type::Num(0.02, 5.0), "kg/m²"),
            Param::optional("gravity", Type::Num(0.0, 30.0), "m/s²"),
            Param::optional("damping", Type::Num(0.0, 20.0), "per second"),
            Param::optional("stretch", Type::Num(0.05, 1.0), ""),
            Param::optional("bend", Type::Num(0.0, 1.0), ""),
            Param::optional("wind", Type::Triple(-1.0, 1.0), "World direction"),
            Param::optional("wind_pressure", Type::Num(0.0, 30.0), "N/m²"),
            Param::optional("ground", Type::Num(-1000.0, 1000.0), "Metres"),
            Param::optional("support", Type::Id, "Object the cloth lies on"),
            Param::optional("no_support", Type::Bool, "Ground only"),
            Param::optional("support_shape", Type::Choice(SHAPES), "Box or slab, or sphere"),
        ]
    };
}

pub(super) const COMMANDS: &[Command] = &[
    Command {
        name: "cloth.create",
        description: "Add a curtain or tablecloth, fitted to a target as the panel's buttons do: \
            a curtain to a rail, window or wall opening, a tablecloth over a table top.",
        params: cloth_params!(
            Param::required("kind", Type::Choice(KINDS), ""),
            Param::optional("target", Type::Id, "Object to fit to"),
            Param::optional("opening", Type::Int(1, 1000), "Wall target: opening number"),
            Param::optional(
                "position",
                Type::Triple(-100000.0, 100000.0),
                "Without a parent"
            )
        ),
        access: Access::Edit,
        run: create,
    },
    Command {
        name: "cloth.update",
        description: "Change a cloth's settings; it is rebuilt flat and paused (Apply and reset).",
        params: cloth_params!(Param::required("id", Type::Id, "Cloth")),
        access: Access::Edit,
        run: update,
    },
    Command {
        name: "cloth.simulate",
        description: "Start or pause the simulation. Not on the undo stack. With wait_seconds it \
            returns when the cloth is at rest or the time is up.",
        params: &[
            Param::required("id", Type::Id, "Cloth"),
            Param::optional("run", Type::Bool, "Default true"),
            Param::optional("wait_seconds", Type::Num(0.1, 60.0), ""),
        ],
        access: Access::Session,
        run: simulate,
    },
    Command {
        name: "cloth.reset",
        description: "Put a cloth back to its flat starting shape.",
        params: &[Param::required("id", Type::Id, "Cloth")],
        access: Access::Edit,
        run: reset,
    },
    Command {
        name: "cloth.bake",
        description: "Freeze the cloth's shape as a mesh (undo to edit it as cloth again).",
        params: &[Param::required("id", Type::Id, "Cloth")],
        access: Access::Edit,
        run: bake,
    },
];
