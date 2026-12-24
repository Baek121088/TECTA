//! Masses, townhouses, stairs and fences.

use bevy::prelude::*;
use serde_json::{Value, json};

use super::build::{RAILS, rail, rail_name};
use super::params::WORLD;
use super::scene::{entity, made, num, typed, v2, v3};
use super::stage::{level, level_arg};
use super::{Access, Args, Command, Ctx, Error, Outcome, Param, Type};
use crate::history::{Change, ObjectSnapshot};
use crate::mass::{Mass, design::House};
use crate::paths::{FencePath, MAX_SPACING, MIN_SPACING, PathLayout};
use crate::scene::{ObjectId, ObjectIds};
use crate::stairs::{self, Stair, StairKind, steps_for};
use crate::surfaces::{self, Surface};

pub(super) fn mass_json(m: &Mass, world: Transform) -> Value {
    let mut min = Vec3::splat(f32::INFINITY);
    let mut max = Vec3::splat(f32::NEG_INFINITY);
    for v in &m.vertices {
        let p = world.transform_point(*v);
        min = min.min(p);
        max = max.max(p);
    }
    let mut out = json!({
        "faces": m.faces.len(),
        "shape_id": format!("{:016x}", crate::ornament::fingerprint(m)),
    });
    if !m.vertices.is_empty() {
        out["bounds"] = json!({ "min": v3(min), "max": v3(max) });
    }
    if m.finish != default() {
        out["finish"] = json!({ "round": num(m.finish.round), "smooth": m.finish.smooth });
    }
    if let Some(of) = m.copy_of {
        out["copy_of"] = json!(of.0);
    }
    if let Some(part) = &m.ornament {
        out["ornament"] = super::ornaments::ornament_json(part);
    }
    if let Some(s) = m.stair {
        out["stair"] = json!({
            "kind": if s.kind == StairKind::Spiral { "spiral" } else { "straight" },
            "width": num(s.width),
            "height": num(s.height),
            "steps": s.steps,
            "tread": num(s.tread),
            "solid": s.solid,
            "rail": rail_name(s.rail),
            "left": s.left,
            "right": s.right,
            "clockwise": s.clockwise,
        });
    }
    if let Some(h) = m.design {
        out["townhouse"] = json!({
            "width": num(h.width),
            "depth": num(h.depth),
            "storey": num(h.storey),
            "floors": h.floors,
            "bays": h.bays,
            "glazing": num(h.glazing),
            "bay": num(h.bay),
            "rise": num(h.rise),
            "steps": h.steps,
            "dormers": h.dormers,
            "chimneys": h.chimneys,
            "rail": h.rail,
            "fence": h.fence,
            "trim": h.trim,
            "mirror": h.mirror,
        });
    }
    out
}

pub(super) fn fence_json(f: &FencePath) -> Value {
    let mut out = json!({
        "points": f.points.iter().map(|p| v2(*p)).collect::<Vec<_>>(),
        "closed": f.closed,
        "style": rail_name(f.style),
        "height": num(f.height),
        "spacing": num(f.spacing),
        "elevation": num(f.elevation),
    });
    let pieces = [
        ("post", &f.assets.post),
        ("panel", &f.assets.panel),
        ("corner", &f.assets.corner),
        ("end", &f.assets.end),
    ];
    for (name, path) in pieces {
        if let Some(path) = path {
            out["pieces"][name] = path.display().to_string().into();
        }
    }
    out
}

/// Creates a mass object named "{kind} {id}" standing at `transform`.
fn place(ctx: &mut Ctx, kind: &str, mass: Mass, transform: Transform) -> Result<Outcome, Error> {
    let id = ctx.world.resource_mut::<ObjectIds>().next();
    ctx.apply(Change::Create(vec![ObjectSnapshot {
        id,
        name: Some(Name::new(format!("{kind} {}", id.0))),
        transform,
        mass: Some(mass),
        ..default()
    }]));
    let e = entity(ctx.world, id.0, "id")?;
    Ok(made(ctx.world, e))
}

fn standing(at: Vec2, elevation: f32, rotation_deg: f32) -> Transform {
    Transform::from_xyz(at.x, elevation, at.y)
        .with_rotation(Quat::from_rotation_y(rotation_deg.to_radians()))
}

fn create_mass(ctx: &mut Ctx, args: &Args) -> Result<Outcome, Error> {
    let level = level_arg(ctx.world, args)?;
    let prism = args.text("shape") == Some("prism");
    let height = args.num("height").unwrap_or(level.height);
    let center = args.pair("center").unwrap_or_default();
    let rotation = args.num("rotation_deg").unwrap_or(0.0);
    let (kind, footprint, turned) = if prism {
        if args.has("size") {
            return Err(Error::new("not_allowed", "A prism takes radius, not size").param("size"));
        }
        let radius = args.num("radius").ok_or_else(|| {
            Error::new("missing_param", "A prism needs its radius").param("radius")
        })?;
        let sides = args.int("sides").unwrap_or(8) as u32;
        // As drawn with the tool: the first corner points along the angle.
        let angle = rotation.to_radians();
        let points: Vec<Vec2> = (0..sides)
            .map(|i| {
                Vec2::from_angle(angle + std::f32::consts::TAU * i as f32 / sides as f32) * radius
            })
            .collect();
        ("Prism", points, 0.0)
    } else {
        if args.has("radius") || args.has("sides") {
            let which = if args.has("radius") {
                "radius"
            } else {
                "sides"
            };
            return Err(Error::new("not_allowed", "Only a prism takes this").param(which));
        }
        let half = args
            .pair("size")
            .ok_or_else(|| Error::new("missing_param", "A block needs its size").param("size"))?
            * 0.5;
        let points = vec![
            Vec2::new(-half.x, -half.y),
            Vec2::new(half.x, -half.y),
            Vec2::new(half.x, half.y),
            Vec2::new(-half.x, half.y),
        ];
        ("Block", points, rotation)
    };
    ctx.label(format!("Draw {}", kind.to_lowercase()));
    place(
        ctx,
        kind,
        Mass::extruded(level.id, &footprint, height),
        standing(center, level.elevation, turned),
    )
}

// ----------------------------------------------------------- townhouse

macro_rules! house_params {
    ($($first:expr),*) => {
        &[
            $($first,)*
            Param::optional("width", Type::Num(4.5, 40.0), "Default 6.6"),
            Param::optional("depth", Type::Num(4.0, 30.0), "Default 7.6"),
            Param::optional("storey", Type::Num(2.5, 5.0), "Storey height"),
            Param::optional("floors", Type::Int(1, 8), ""),
            Param::optional("bays", Type::Int(2, 10), "At most one per 1.6 m of width"),
            Param::optional("glazing", Type::Num(0.3, 0.7), ""),
            Param::optional("bay", Type::Num(0.0, 1.6), "Bay window depth: 0, or 0.18 to 1.6"),
            Param::optional("rise", Type::Num(0.0, 4.0), "Roof rise"),
            Param::optional("steps", Type::Int(0, 10), "Entrance steps"),
            Param::optional("dormers", Type::Int(0, 5), "Needs a rise of 0.75 or more"),
            Param::optional("chimneys", Type::Bool, ""),
            Param::optional("rail", Type::Bool, "Handrail on the entrance steps"),
            Param::optional("fence", Type::Bool, "Fence in front"),
            Param::optional("trim", Type::Bool, ""),
            Param::optional("mirror", Type::Bool, ""),
        ]
    };
}

fn set_house(mut h: House, args: &Args) -> Result<House, Error> {
    h.width = args.num("width").unwrap_or(h.width);
    h.depth = args.num("depth").unwrap_or(h.depth);
    h.storey = args.num("storey").unwrap_or(h.storey);
    h.floors = args.int("floors").map_or(h.floors, |v| v as usize);
    h.glazing = args.num("glazing").unwrap_or(h.glazing);
    h.bay = args.num("bay").unwrap_or(h.bay);
    h.rise = args.num("rise").unwrap_or(h.rise);
    h.steps = args.int("steps").map_or(h.steps, |v| v as usize);
    h.chimneys = args.bool("chimneys").unwrap_or(h.chimneys);
    h.rail = args.bool("rail").unwrap_or(h.rail);
    h.fence = args.bool("fence").unwrap_or(h.fence);
    h.trim = args.bool("trim").unwrap_or(h.trim);
    h.mirror = args.bool("mirror").unwrap_or(h.mirror);
    if h.bay != 0.0 && h.bay < 0.18 {
        return Err(
            Error::new("out_of_range", "A bay is 0, or at least 0.18 m deep")
                .param("bay")
                .allowed(json!({ "values": [0], "min": 0.18, "max": 1.6 })),
        );
    }
    // The bay and dormer counts the panel offers for this width and roof.
    let max_bays = ((h.width / 1.6).floor() as usize).clamp(2, 10);
    match args.int("bays") {
        Some(bays) if bays as usize > max_bays => {
            return Err(Error::new(
                "out_of_range",
                format!(
                    "A front {:.2} m wide takes at most {max_bays} bays",
                    h.width
                ),
            )
            .param("bays")
            .allowed(json!({ "min": 2, "max": max_bays })));
        }
        Some(bays) => h.bays = bays as usize,
        None => h.bays = h.bays.min(max_bays),
    }
    let max_dormers = if h.rise >= 0.75 { max_bays.min(5) } else { 0 };
    match args.int("dormers") {
        Some(n) if n as usize > max_dormers => {
            return Err(Error::new(
                "out_of_range",
                format!("This roof takes at most {max_dormers} dormers"),
            )
            .param("dormers")
            .allowed(json!({ "min": 0, "max": max_dormers })));
        }
        Some(n) => h.dormers = n as usize,
        None => h.dormers = h.dormers.min(max_dormers),
    }
    Ok(h)
}

fn create_townhouse(ctx: &mut Ctx, args: &Args) -> Result<Outcome, Error> {
    let level = level_arg(ctx.world, args)?;
    let house = set_house(House::default(), args)?;
    let at = args.pair("origin").unwrap_or_default();
    let rotation = args.num("rotation_deg").unwrap_or(0.0);
    ctx.label("Add townhouse");
    place(
        ctx,
        "Townhouse",
        house.build(level.id),
        standing(at, level.elevation, rotation),
    )
}

fn update_townhouse(ctx: &mut Ctx, args: &Args) -> Result<Outcome, Error> {
    let id = args.id("id").unwrap_or(0);
    let e = typed::<Mass>(ctx.world, id, "id", "a townhouse")?;
    let before = ctx.world.get::<Mass>(e).unwrap().clone();
    let house = before.design.ok_or_else(|| {
        Error::new("wrong_type", format!("Object {id} is not a townhouse")).param("id")
    })?;
    let after = set_house(house, args)?.build(before.level);
    ctx.label("Update townhouse");
    if after != before {
        ctx.apply(Change::Mass {
            id: ObjectId(id),
            before,
            after,
        });
    }
    Ok(made(ctx.world, e))
}

// --------------------------------------------------------------- stairs

macro_rules! stair_params {
    ($($first:expr),*) => {
        &[
            $($first,)*
            Param::optional("kind", Type::Choice(&["straight", "spiral"]), ""),
            Param::optional("width", Type::Num(0.3, 20.0), "Across a flight, or newel to edge"),
            Param::optional("height", Type::Num(0.1, 50.0), "Total rise"),
            Param::optional("steps", Type::Int(1, 200), "Default: a comfortable rise for the height"),
            Param::optional("tread", Type::Num(0.12, 0.8), "Going of one step"),
            Param::optional("solid", Type::Bool, "Filled to the floor"),
            Param::optional("rail", Type::Choice(RAILS), "Default none"),
            Param::optional("left", Type::Bool, "Railing on the left going up"),
            Param::optional("right", Type::Bool, "Railing on the right (a spiral's outer edge)"),
            Param::optional("clockwise", Type::Bool, "Spiral direction"),
        ]
    };
}

fn set_stair(mut s: Stair, args: &Args) -> Stair {
    if let Some(kind) = args.text("kind") {
        s.kind = if kind == "spiral" {
            StairKind::Spiral
        } else {
            StairKind::Straight
        };
    }
    s.width = args.num("width").unwrap_or(s.width);
    s.height = args.num("height").unwrap_or(s.height);
    s.steps = args.int("steps").map_or(s.steps, |v| v as u32);
    s.tread = args.num("tread").unwrap_or(s.tread);
    s.solid = args.bool("solid").unwrap_or(s.solid);
    s.rail = args.text("rail").map_or(s.rail, rail);
    s.left = args.bool("left").unwrap_or(s.left);
    s.right = args.bool("right").unwrap_or(s.right);
    s.clockwise = args.bool("clockwise").unwrap_or(s.clockwise);
    s
}

fn create_stair(ctx: &mut Ctx, args: &Args) -> Result<Outcome, Error> {
    let level = level_arg(ctx.world, args)?;
    let height = args.num("height").unwrap_or(level.height);
    let stair = set_stair(
        Stair {
            height,
            steps: steps_for(height),
            ..default()
        },
        args,
    );
    let foot = args.pair("foot").unwrap_or_default();
    let direction = args.num("direction_deg").unwrap_or(0.0);
    let kind = if stair.kind == StairKind::Spiral {
        "Spiral stair"
    } else {
        "Stair"
    };
    ctx.label(format!("Draw {}", kind.to_lowercase()));
    place(
        ctx,
        kind,
        stair.build(level.id),
        standing(foot, level.elevation, direction),
    )
}

fn stair_of(ctx: &mut Ctx, args: &Args) -> Result<(u64, Entity, Mass, Stair), Error> {
    let id = args.id("id").unwrap_or(0);
    let e = typed::<Mass>(ctx.world, id, "id", "a stair")?;
    let mass = ctx.world.get::<Mass>(e).unwrap().clone();
    let stair = mass.stair.ok_or_else(|| {
        Error::new("wrong_type", format!("Object {id} is not a stair")).param("id")
    })?;
    Ok((id, e, mass, stair))
}

fn update_stair(ctx: &mut Ctx, args: &Args) -> Result<Outcome, Error> {
    let (id, e, before, mut stair) = stair_of(ctx, args)?;
    if args.flag("fit_storey") {
        stair.height = level(ctx.world, before.level, "id")?.height;
        stair.steps = steps_for(stair.height);
    }
    let after = set_stair(stair, args).build(before.level);
    ctx.label("Edit stair");
    if after != before {
        ctx.apply(Change::Mass {
            id: ObjectId(id),
            before,
            after,
        });
    }
    Ok(made(ctx.world, e))
}

fn cut_floor(ctx: &mut Ctx, args: &Args) -> Result<Outcome, Error> {
    let (_, e, _, stair) = stair_of(ctx, args)?;
    let transform = *ctx.world.get::<Transform>(e).unwrap();
    let rooms = surfaces::boundaries(&super::build::walls_of(ctx.world));
    let mut query = ctx.world.query::<(&ObjectId, &Surface)>();
    let mut list: Vec<(ObjectId, Surface)> = query
        .iter(ctx.world)
        .map(|(i, s)| (*i, s.clone()))
        .collect();
    list.sort_by_key(|(id, _)| *id);
    let slabs: Vec<stairs::Slab> = list
        .iter()
        .filter_map(|(id, s)| {
            let (outline, bottom, top) = surfaces::slab_of(s, &rooms, list.iter().map(|(_, s)| s))?;
            Some((*id, outline, bottom, top))
        })
        .collect();
    let (hole, through) = stairs::opening_over(&stair, &transform, &slabs);
    if through.is_empty() {
        return Err(Error::new(
            "nothing_to_do",
            "No floor or flat ceiling over this stair to open",
        )
        .param("id"));
    }
    let mut opened = Vec::new();
    ctx.label("Cut floor for stair");
    for (id, before) in list {
        if !through.contains(&id) || stairs::knows_hole(&before, &hole) {
            continue;
        }
        let mut after = before.clone();
        after.holes.push(hole.clone());
        opened.push(id.0);
        ctx.apply(Change::Surface { id, before, after });
    }
    Ok(json!({ "opened": opened, "hole": hole.iter().map(|p| v2(*p)).collect::<Vec<_>>() }).into())
}

// --------------------------------------------------------------- fences

macro_rules! fence_params {
    ($($first:expr),*) => {
        &[
            $($first,)*
            Param::optional("closed", Type::Bool, "Join the last point to the first (3+ points)"),
            Param::optional("style", Type::Choice(RAILS), "Default balusters"),
            Param::optional("height", Type::Num(0.2, 6.0), ""),
            Param::optional("spacing", Type::Num(MIN_SPACING, MAX_SPACING), "Post spacing"),
            Param::optional("elevation", Type::Num(-100.0, 200.0), "Default: the level's elevation"),
        ]
    };
}

fn set_fence(mut f: FencePath, args: &Args) -> Result<FencePath, Error> {
    f.points = args.points("points").unwrap_or(f.points);
    f.closed = args.bool("closed").unwrap_or(f.closed);
    f.style = args.text("style").map_or(f.style, rail);
    f.height = args.num("height").unwrap_or(f.height);
    f.spacing = args.num("spacing").unwrap_or(f.spacing);
    f.elevation = args.num("elevation").unwrap_or(f.elevation);
    if f.points.iter().any(|p| p.abs().max_element() > WORLD) {
        return Err(Error::new("out_of_range", "A point is too far away").param("points"));
    }
    if f.closed && f.points.len() < 3 {
        return Err(Error::new("invalid_geometry", "A loop needs three points").param("closed"));
    }
    if PathLayout::compute(&f).segments.is_empty() {
        return Err(
            Error::new("invalid_geometry", "The points are all in one place").param("points"),
        );
    }
    Ok(f)
}

fn create_fence(ctx: &mut Ctx, args: &Args) -> Result<Outcome, Error> {
    let level = level_arg(ctx.world, args)?;
    let fence = set_fence(
        FencePath {
            level: level.id,
            elevation: level.elevation,
            ..default()
        },
        args,
    )?;
    let id = ctx.world.resource_mut::<ObjectIds>().next();
    ctx.label("Draw fence path");
    ctx.apply(Change::Create(vec![ObjectSnapshot {
        id,
        name: Some(Name::new(format!("Fence {}", id.0))),
        fence: Some(fence),
        ..default()
    }]));
    let e = entity(ctx.world, id.0, "id")?;
    Ok(made(ctx.world, e))
}

fn update_fence(ctx: &mut Ctx, args: &Args) -> Result<Outcome, Error> {
    let id = args.id("id").unwrap_or(0);
    let e = typed::<FencePath>(ctx.world, id, "id", "a fence")?;
    let before = ctx.world.get::<FencePath>(e).unwrap().clone();
    let after = set_fence(before.clone(), args)?;
    ctx.label("Edit fence path");
    if after != before {
        ctx.apply(Change::FencePath {
            id: ObjectId(id),
            before,
            after,
        });
    }
    Ok(made(ctx.world, e))
}

pub(super) const COMMANDS: &[Command] = &[
    Command {
        name: "mass.create",
        description: "Add a solid block or prism. Move or turn it later with object.transform.",
        params: &[
            Param::required("shape", Type::Choice(&["block", "prism"]), ""),
            Param::optional(
                "center",
                Type::Pair(-WORLD, WORLD),
                "[x, z] of the base's centre",
            ),
            Param::optional(
                "size",
                Type::Pair(0.05, 1000.0),
                "Block: [width x, depth z]",
            ),
            Param::optional("radius", Type::Num(0.05, 500.0), "Prism"),
            Param::optional("sides", Type::Int(3, 64), "Prism, default 8"),
            Param::optional("rotation_deg", Type::Num(-360.0, 360.0), "Turn about Y"),
            Param::optional(
                "height",
                Type::Num(0.05, 500.0),
                "Default: the level's height",
            ),
            Param::optional("level", Type::Id, "Default: the active level"),
        ],
        access: Access::Edit,
        run: create_mass,
    },
    Command {
        name: "townhouse.create",
        description: "Add a parametric townhouse. Its front faces +Z before rotation.",
        params: house_params!(
            Param::optional("origin", Type::Pair(-WORLD, WORLD), "[x, z] of its centre"),
            Param::optional("rotation_deg", Type::Num(-360.0, 360.0), "Turn about Y"),
            Param::optional("level", Type::Id, "Default: the active level")
        ),
        access: Access::Edit,
        run: create_townhouse,
    },
    Command {
        name: "townhouse.update",
        description: "Change a townhouse's parameters (rebuilds it).",
        params: house_params!(Param::required("id", Type::Id, "Townhouse")),
        access: Access::Edit,
        run: update_townhouse,
    },
    Command {
        name: "stair.create",
        description: "Add a straight flight (climbing towards direction_deg, 0 is +Z) or a \
            spiral stair.",
        params: stair_params!(
            Param::optional(
                "foot",
                Type::Pair(-WORLD, WORLD),
                "[x, z] of the foot, or spiral centre"
            ),
            Param::optional("direction_deg", Type::Num(-360.0, 360.0), "Turn about Y"),
            Param::optional("level", Type::Id, "Default: the active level")
        ),
        access: Access::Edit,
        run: create_stair,
    },
    Command {
        name: "stair.update",
        description: "Change a stair's parameters (rebuilds it).",
        params: stair_params!(
            Param::required("id", Type::Id, "Stair"),
            Param::optional(
                "fit_storey",
                Type::Bool,
                "Set height and steps to the level's height"
            )
        ),
        access: Access::Edit,
        run: update_stair,
    },
    Command {
        name: "stair.cut_floor",
        description: "Open the floors and flat ceilings the stair climbs through.",
        params: &[Param::required("id", Type::Id, "Stair")],
        access: Access::Edit,
        run: cut_floor,
    },
    Command {
        name: "fence.create",
        description: "Add a fence or railing along a path of [x, z] points.",
        params: fence_params!(
            Param::required("points", Type::Points(2), ""),
            Param::optional("level", Type::Id, "Default: the active level")
        ),
        access: Access::Edit,
        run: create_fence,
    },
    Command {
        name: "fence.update",
        description: "Change a fence.",
        params: fence_params!(
            Param::required("id", Type::Id, "Fence"),
            Param::optional("points", Type::Points(2), "Replaces the path")
        ),
        access: Access::Edit,
        run: update_fence,
    },
];
