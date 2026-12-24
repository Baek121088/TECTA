//! The Mass tool's face and edge edits, on masses and on walls.

use bevy::prelude::*;
use serde_json::{Value, json};

use super::scene::{entity, made, num, typed, v3, world_transform};
use super::{Access, Args, Command, Ctx, Error, Outcome, Param, Type};
use crate::history::{Change, ObjectSnapshot};
use crate::mass::Mass;
use crate::mass::panels::{PanelEdit, WallPanels, WallSurface, trace};
use crate::mass::walls::{WallPart, growth, pushed};
use crate::scene::{ObjectId, ObjectIds};
use crate::walls::{Wall, WallEdit};

/// Smallest distance from a corner a cut may land, as the tool keeps it.
const MIN_SIZE: f32 = 0.01;
const SIDES: &[&str] = &["top", "bottom", "left", "right", "start", "end"];
const PARTS: [WallPart; 6] = [
    WallPart::Top,
    WallPart::Bottom,
    WallPart::Left,
    WallPart::Right,
    WallPart::Start,
    WallPart::End,
];

#[derive(Clone, Copy, PartialEq)]
enum Op {
    PushPull,
    Extrude,
    Inset,
    Taper,
}

impl Op {
    fn label(self) -> &'static str {
        match self {
            Self::PushPull => "Push/pull face",
            Self::Extrude => "Extrude face",
            Self::Inset => "Inset face",
            Self::Taper => "Taper face",
        }
    }

    fn panel(self, face: usize, amount: f32) -> PanelEdit {
        match self {
            Self::Inset => PanelEdit::Inset(face, amount),
            Self::Extrude => PanelEdit::Extrude(face, amount),
            _ => PanelEdit::Push(face, amount),
        }
    }
}

fn mass_of(ctx: &mut Ctx, id: u64) -> Result<(Entity, Mass), Error> {
    let e = typed::<Mass>(ctx.world, id, "id", "a mass")?;
    Ok((e, ctx.world.get::<Mass>(e).unwrap().clone()))
}

fn face_index(mass: &Mass, args: &Args) -> Result<usize, Error> {
    let face = args.int("face").ok_or_else(|| {
        Error::new("missing_param", "Give the face; mass.inspect lists them").param("face")
    })? as usize;
    if face >= mass.faces.len() {
        return Err(Error::new(
            "not_found",
            format!(
                "There is no face {face}; the faces are 0 to {}",
                mass.faces.len().saturating_sub(1)
            ),
        )
        .param("face"));
    }
    Ok(face)
}

fn record_mass(ctx: &mut Ctx, id: u64, before: Mass, mut after: Mass) {
    // A direct edit lets go of the stair, ornament or townhouse settings.
    after.free();
    ctx.apply(Change::Mass {
        id: ObjectId(id),
        before,
        after,
    });
}

fn edited(ctx: &mut Ctx, e: Entity, face: usize, applied: f32) -> Outcome {
    let mut out = super::scene::describe(ctx.world, e);
    out["face"] = face.into();
    out["applied"] = num(applied);
    out.into()
}

/// The walls of a level and the editable surface of each that has one.
pub(super) fn wall_surfaces(
    ctx: &mut Ctx,
    level: u64,
) -> Vec<(Entity, ObjectId, WallPanels, WallSurface)> {
    let (scene, layout) = super::walls::layout(ctx.world, level);
    let mut out = Vec::new();
    for (index, (id, wall)) in scene.iter().enumerate() {
        let Ok(e) = entity(ctx.world, id.0, "id") else {
            continue;
        };
        let panels = ctx.world.get::<WallPanels>(e).cloned().unwrap_or_default();
        let data = layout.mesh(index);
        if let Some((surface, _)) =
            WallSurface::generate(&layout, index, wall, &data, Some(&panels))
        {
            out.push((e, *id, panels, surface));
        }
    }
    out
}

fn no_surface() -> Error {
    Error::new(
        "not_allowed",
        "Choose a wall with unbroken faces: no opening, bevel or trimmed face",
    )
    .param("id")
}

/// One typed operation on a wall panel, after any it already has.
fn panel_op(ctx: &mut Ctx, id: u64, op: Op, face: usize, amount: f32) -> Result<Outcome, Error> {
    let e = typed::<Wall>(ctx.world, id, "id", "a wall")?;
    let level = ctx.world.get::<Wall>(e).unwrap().level;
    let surfaces = wall_surfaces(ctx, level);
    let (_, _, panels, surface) = surfaces
        .into_iter()
        .find(|(_, i, ..)| i.0 == id)
        .ok_or_else(no_surface)?;
    if face >= surface.solid.faces.len() || surface.covered(face) {
        return Err(
            Error::new("not_found", "No such visible wall panel; see mass.inspect").param("face"),
        );
    }
    if op != Op::Inset && !surface.split[face] {
        return Err(Error::new(
            "not_allowed",
            "Only an inset or cut panel pushes or extrudes on its own; use side for the whole face",
        )
        .param("face"));
    }
    let action = op.panel(face, amount);
    let applied = action.apply(&mut surface.solid.clone());
    if applied == 0.0 {
        return Err(nothing("amount"));
    }
    let mut after = panels.clone();
    after.0.push(action);
    let (scene, layout) = super::walls::layout(ctx.world, level);
    let index = scene.iter().position(|(i, _)| i.0 == id).unwrap_or(0);
    let wall = scene[index].1;
    if WallSurface::generate(&layout, index, &wall, &layout.mesh(index), Some(&after)).is_none() {
        return Err(nothing("amount"));
    }
    ctx.apply(Change::WallPanels {
        id: ObjectId(id),
        before: panels,
        after,
    });
    Ok(edited(ctx, e, face, applied))
}

fn nothing(param: &str) -> Error {
    Error::new(
        "invalid_geometry",
        "That would change nothing: the face or edge has no room for it",
    )
    .param(param)
}

/// Push/pull or extrude of a whole wall face.
fn wall_side(ctx: &mut Ctx, id: u64, op: Op, args: &Args, amount: f32) -> Result<Outcome, Error> {
    let e = typed::<Wall>(ctx.world, id, "id", "a wall")?;
    let wall = *ctx.world.get::<Wall>(e).unwrap();
    let side = args.text("side").ok_or_else(|| {
        Error::new(
            "missing_param",
            "For a wall give side (the whole face) or face (a panel)",
        )
        .param("side")
    })?;
    let part = PARTS[SIDES.iter().position(|s| *s == side).unwrap_or(0)];
    let scene: Vec<(ObjectId, Wall)> = super::build::walls_of(ctx.world)
        .into_iter()
        .filter(|(_, w)| w.level == wall.level)
        .collect();
    if op == Op::PushPull {
        let after = pushed(&wall, part, amount).ok_or_else(|| {
            Error::new(
                "not_allowed",
                "The bottom and a curved wall's ends don't push or pull",
            )
            .param("side")
        })?;
        if after == wall {
            return Err(nothing("distance"));
        }
        // The wall tool's own session, so connected walls follow.
        let mut edit = WallEdit::default();
        edit.begin(scene);
        edit.set(ObjectId(id), after);
        ctx.label("Push/pull wall");
        for change in edit.finish() {
            ctx.apply(change);
        }
        return Ok(made(ctx.world, e));
    }
    let index = scene.iter().position(|(i, _)| i.0 == id).unwrap_or(0);
    let (transform, mass, cap) = growth(&scene, index, part)
        .ok_or_else(|| {
            Error::new(
                "not_allowed",
                "Extrude from the top or a side; a curved side can't extrude",
            )
            .param("side")
        })?
        .mass(wall.level, amount)
        .ok_or_else(|| nothing("distance"))?;
    let new = ctx.world.resource_mut::<ObjectIds>().next();
    ctx.label("Grow from wall");
    ctx.apply(Change::Create(vec![ObjectSnapshot {
        id: new,
        name: Some(Name::new(format!("Part {}", new.0))),
        transform,
        mass: Some(mass),
        ..default()
    }]));
    let part = entity(ctx.world, new.0, "id")?;
    Ok(edited(ctx, part, cap, amount))
}

fn face_op(ctx: &mut Ctx, args: &Args, op: Op, param: &str) -> Result<Outcome, Error> {
    let id = args.id("id").unwrap_or(0);
    let amount = args.num(param).unwrap_or(0.0);
    let e = entity(ctx.world, id, "id")?;
    ctx.label(op.label());
    if ctx.world.get::<Wall>(e).is_some() {
        if op == Op::Taper {
            return Err(Error::new("wrong_type", "Taper needs a mass face").param("id"));
        }
        return match (args.int("face"), args.text("side")) {
            (Some(face), None) => panel_op(ctx, id, op, face as usize, amount),
            (Some(_), Some(_)) => {
                Err(Error::new("not_allowed", "Give face or side, not both").param("side"))
            }
            _ if op == Op::Inset => Err(Error::new(
                "missing_param",
                "An inset needs a wall panel face; see mass.inspect",
            )
            .param("face")),
            _ => wall_side(ctx, id, op, args, amount),
        };
    }
    let (e, before) = mass_of(ctx, id)?;
    if args.has("side") {
        return Err(Error::new("not_allowed", "side is for walls; give a mass face").param("side"));
    }
    let face = face_index(&before, args)?;
    let world = GlobalTransform::from(world_transform(ctx.world, e));
    let mut after = before.clone();
    // Distances are world metres, whatever the object's scale.
    let applied = match op {
        Op::Inset => after.inset_world(face, amount, &world),
        Op::Taper => after.taper(face, amount),
        Op::PushPull | Op::Extrude => {
            let scale = world
                .affine()
                .transform_vector3(before.normal(face))
                .length()
                .max(1e-4);
            let local = if op == Op::PushPull {
                after.push_pull(face, amount / scale)
            } else {
                after.extrude(face, amount / scale)
            };
            local * scale
        }
    };
    if after == before || applied == 0.0 {
        return Err(nothing(param));
    }
    record_mass(ctx, id, before, after);
    Ok(edited(ctx, e, face, applied))
}

fn push_pull(ctx: &mut Ctx, args: &Args) -> Result<Outcome, Error> {
    face_op(ctx, args, Op::PushPull, "distance")
}

fn extrude(ctx: &mut Ctx, args: &Args) -> Result<Outcome, Error> {
    face_op(ctx, args, Op::Extrude, "distance")
}

fn inset(ctx: &mut Ctx, args: &Args) -> Result<Outcome, Error> {
    face_op(ctx, args, Op::Inset, "amount")
}

fn taper(ctx: &mut Ctx, args: &Args) -> Result<Outcome, Error> {
    face_op(ctx, args, Op::Taper, "factor")
}

fn pick_edge(mass: &Mass, args: &Args) -> Result<(u32, u32), Error> {
    let (a, b) = args.edge("edge").unwrap_or((0, 0));
    if !mass.edge_list().contains(&(a.min(b), a.max(b))) {
        return Err(Error::new(
            "not_found",
            "Those two vertices share no edge; mass.inspect lists the edges",
        )
        .param("edge"));
    }
    Ok((a, b))
}

/// Metres per local metre of a mass (its mean scale), as the tool has it.
fn mean_scale(ctx: &Ctx, e: Entity) -> f32 {
    let s = world_transform(ctx.world, e).scale.abs();
    ((s.x + s.y + s.z) / 3.0).max(1e-4)
}

fn bevel(ctx: &mut Ctx, args: &Args) -> Result<Outcome, Error> {
    let id = args.id("id").unwrap_or(0);
    let (e, before) = mass_of(ctx, id)?;
    let (a, b) = pick_edge(&before, args)?;
    let scale = mean_scale(ctx, e);
    let width = args.num("width").unwrap_or(0.0);
    let segments = args.int("segments").unwrap_or(1) as u32;
    let mut after = before.clone();
    let applied = after.bevel(a, b, width / scale, segments) * scale;
    if applied == 0.0 || after == before {
        return Err(nothing("edge"));
    }
    ctx.label("Round edge");
    record_mass(ctx, id, before, after);
    let mut out = super::scene::describe(ctx.world, e);
    out["applied"] = num(applied);
    Ok(out.into())
}

/// Where the cuts cross an edge, as fractions from its first end.
fn cut_fractions(args: &Args, length: f32) -> Result<Vec<f32>, Error> {
    let cuts = args.int("cuts").unwrap_or(1) as u32;
    if cuts > 1 {
        if args.has("at") {
            return Err(Error::new("not_allowed", "Only a single cut takes at").param("at"));
        }
        return Ok((1..=cuts).map(|k| k as f32 / (cuts + 1) as f32).collect());
    }
    let margin = (MIN_SIZE * 2.0 / length.max(1e-6)).min(0.5);
    Ok(vec![
        args.num("at").unwrap_or(0.5).clamp(margin, 1.0 - margin),
    ])
}

fn edge_length(mass: &Mass, a: u32, b: u32) -> f32 {
    mass.vertices[a as usize].distance(mass.vertices[b as usize])
}

fn loop_cut(ctx: &mut Ctx, args: &Args) -> Result<Outcome, Error> {
    let id = args.id("id").unwrap_or(0);
    let e = entity(ctx.world, id, "id")?;
    ctx.label("Cut across");
    let failed = || {
        Error::new(
            "invalid_geometry",
            "No cut there: it needs a ring of four-sided faces, away from the corners",
        )
        .param("edge")
    };
    if let Some(wall) = ctx.world.get::<Wall>(e).copied() {
        let surfaces = wall_surfaces(ctx, wall.level);
        let (_, _, _, surface) = surfaces
            .iter()
            .find(|(_, i, ..)| i.0 == id)
            .ok_or_else(no_surface)?;
        let (a, b) = pick_edge(&surface.solid, args)?;
        let cuts = cut_fractions(args, edge_length(&surface.solid, a, b))?;
        let candidates: Vec<(Entity, &WallSurface)> =
            surfaces.iter().map(|(e, _, _, s)| (*e, s)).collect();
        let plan = trace(e, a, b, &cuts, &candidates).ok_or_else(failed)?;
        // The whole strip has to take the cut before any wall changes.
        let mut changes = Vec::new();
        let mut walls = Vec::new();
        for (target, a, b) in plan.targets {
            let (_, wall_id, panels, surface) = surfaces
                .iter()
                .find(|(e, ..)| *e == target)
                .ok_or_else(failed)?;
            let action = PanelEdit::Cut(a, b, cuts.clone());
            if action.apply(&mut surface.solid.clone()) == 0.0 {
                return Err(failed());
            }
            let mut after = panels.clone();
            after.0.push(action);
            walls.push(wall_id.0);
            changes.push(Change::WallPanels {
                id: *wall_id,
                before: panels.clone(),
                after,
            });
        }
        for change in changes {
            ctx.apply(change);
        }
        return Ok(json!({ "id": id, "walls_cut": walls }).into());
    }
    let (e, before) = mass_of(ctx, id)?;
    let (a, b) = pick_edge(&before, args)?;
    let cuts = cut_fractions(args, edge_length(&before, a, b) * mean_scale(ctx, e))?;
    let mut after = before.clone();
    if !after.loop_cut(a, b, &cuts) || after == before {
        return Err(failed());
    }
    record_mass(ctx, id, before, after);
    Ok(made(ctx.world, e))
}

fn face_grid(ctx: &mut Ctx, args: &Args) -> Result<Outcome, Error> {
    let id = args.id("id").unwrap_or(0);
    let (e, before) = mass_of(ctx, id)?;
    let face = face_index(&before, args)?;
    let cols = args.int("cols").unwrap_or(3) as usize;
    let rows = args.int("rows").unwrap_or(2) as usize;
    let recess = args.text("mode") == Some("recess");
    for name in ["ratio", "depth"] {
        if args.has(name) && !recess {
            return Err(Error::new("not_allowed", "Only a recess takes this").param(name));
        }
    }
    let mut after = before.clone();
    after.free();
    let done = if recess {
        // The panel bar's own defaults.
        let ratio = args.num("ratio").unwrap_or(0.55);
        let depth = args.num("depth").unwrap_or(0.18);
        after.panels(face, cols, rows, ratio, depth)
    } else {
        after.divide(face, cols, rows).is_some()
    };
    if !done {
        return Err(Error::new(
            "invalid_geometry",
            "Choose a larger rectangular face with more than one cell to divide; recesses need a \
             vertical face",
        )
        .param("face"));
    }
    ctx.label(if recess {
        "Recess panels"
    } else {
        "Divide face"
    });
    record_mass(ctx, id, before, after);
    Ok(made(ctx.world, e))
}

fn inspect(ctx: &mut Ctx, args: &Args) -> Result<Outcome, Error> {
    let id = args.id("id").unwrap_or(0);
    let e = entity(ctx.world, id, "id")?;
    let (mass, transform, panels) = if let Some(wall) = ctx.world.get::<Wall>(e).copied() {
        let surfaces = wall_surfaces(ctx, wall.level);
        let (.., surface) = surfaces
            .into_iter()
            .find(|(_, i, ..)| i.0 == id)
            .ok_or_else(no_surface)?;
        let flags: Vec<(bool, bool)> = (0..surface.solid.faces.len())
            .map(|f| (surface.covered(f), surface.split[f]))
            .collect();
        (surface.shown(), Transform::IDENTITY, Some(flags))
    } else {
        let (e, mass) = mass_of(ctx, id)?;
        (mass, world_transform(ctx.world, e), None)
    };
    let world = transform.compute_affine();
    let normals = world.matrix3.inverse().transpose();
    let offset = args.int("offset").unwrap_or(0) as usize;
    let limit = args.int("limit").unwrap_or(100) as usize;
    let wanted: Vec<usize> = if args.has("face") {
        vec![face_index(&mass, args)?]
    } else {
        (0..mass.faces.len()).skip(offset).take(limit).collect()
    };
    let mut edges = Vec::new();
    let faces: Vec<Value> = wanted
        .into_iter()
        .map(|f| {
            let ring = &mass.faces[f];
            for (i, &a) in ring.iter().enumerate() {
                let b = ring[(i + 1) % ring.len()];
                let edge = (a.min(b), a.max(b));
                if !edges.contains(&edge) {
                    edges.push(edge);
                }
            }
            let mut out = json!({
                "face": f,
                "normal": v3((normals * mass.normal(f)).normalize_or_zero()),
                "centroid": v3(world.transform_point3(mass.centroid(f))),
                "vertices": ring,
            });
            if let Some(flags) = &panels {
                out["covered"] = flags[f].0.into();
                out["panel"] = flags[f].1.into();
            }
            out
        })
        .collect();
    let edges: Vec<Value> = edges
        .into_iter()
        .map(|(a, b)| {
            let at = |i: u32| world.transform_point3(mass.vertices[i as usize]);
            json!({ "edge": [a, b], "from": v3(at(a)), "to": v3(at(b)) })
        })
        .collect();
    Ok(json!({
        "id": id,
        "face_count": mass.faces.len(),
        "faces": faces,
        "edges": edges,
    })
    .into())
}

const ID: Param = Param::required("id", Type::Id, "Mass or wall");
const FACE: Param = Param::optional(
    "face",
    Type::Int(0, 1_000_000),
    "Face of a mass, or panel of a wall, from mass.inspect",
);
const SIDE: Param = Param::optional("side", Type::Choice(SIDES), "Walls: the whole face");
const EDGE: Param = Param::required(
    "edge",
    Type::Edge,
    "Its two vertex numbers, from mass.inspect",
);

pub(super) const COMMANDS: &[Command] = &[
    Command {
        name: "mass.inspect",
        description: "Faces and edges of a mass, or of an editable wall's panels, with the numbers \
            the face and edge commands take. Numbers change after an edit: read again. Vertices \
            and positions are world metres.",
        params: &[
            ID,
            FACE,
            Param::optional("offset", Type::Int(0, 1_000_000), "First face to list"),
            Param::optional("limit", Type::Int(1, 500), "Faces to list, default 100"),
        ],
        access: Access::Read,
        run: inspect,
    },
    Command {
        name: "mass.push_pull",
        description: "Push (negative) or pull a face. On a wall, side changes height, thickness or \
            length and connected walls follow; face moves one panel. Returns the face and the \
            distance applied, which stops short of folding the shape.",
        params: &[
            ID,
            FACE,
            SIDE,
            Param::required("distance", Type::Num(-500.0, 500.0), "Metres"),
        ],
        access: Access::Edit,
        run: push_pull,
    },
    Command {
        name: "mass.extrude",
        description: "Extrude a face as a new part of the shape. On a wall, side grows a new mass \
            object from it (returned); face extrudes one panel.",
        params: &[
            ID,
            FACE,
            SIDE,
            Param::required("distance", Type::Num(-500.0, 500.0), "Metres"),
        ],
        access: Access::Edit,
        run: extrude,
    },
    Command {
        name: "mass.inset",
        description: "Inset a face of a mass, or a wall panel face.",
        params: &[
            ID,
            FACE,
            Param::required("amount", Type::Num(0.001, 100.0), "Metres"),
        ],
        access: Access::Edit,
        run: inset,
    },
    Command {
        name: "mass.taper",
        description: "Scale a mass face about its centre, in its own plane.",
        params: &[
            ID,
            FACE,
            Param::required("factor", Type::Num(0.02, 10.0), ""),
        ],
        access: Access::Edit,
        run: taper,
    },
    Command {
        name: "mass.bevel",
        description: "Chamfer or round one edge of a mass.",
        params: &[
            ID,
            EDGE,
            Param::required("width", Type::Num(0.01, 50.0), "Metres"),
            Param::optional(
                "segments",
                Type::Int(1, 12),
                "1 chamfers (default); more round",
            ),
        ],
        access: Access::Edit,
        run: bevel,
    },
    Command {
        name: "mass.loop_cut",
        description: "Cut across the ring of four-sided faces through an edge. On a straight wall \
            the cut carries on around connected walls.",
        params: &[
            ID,
            EDGE,
            Param::optional("cuts", Type::Int(1, 32), "Evenly spaced, default 1"),
            Param::optional(
                "at",
                Type::Num(0.0, 1.0),
                "Single cut: fraction along the edge from its first vertex, default 0.5",
            ),
        ],
        access: Access::Edit,
        run: loop_cut,
    },
    Command {
        name: "mass.face_grid",
        description: "Divide a rectangular mass face into a grid, or recess a panel into each cell \
            of a vertical one.",
        params: &[
            ID,
            FACE,
            Param::required("mode", Type::Choice(&["divide", "recess"]), ""),
            Param::optional("cols", Type::Int(1, 16), "Default 3"),
            Param::optional("rows", Type::Int(1, 16), "Default 2"),
            Param::optional(
                "ratio",
                Type::Num(0.2, 0.88),
                "Recess: panel width per cell, default 0.55",
            ),
            Param::optional(
                "depth",
                Type::Num(0.01, 2.0),
                "Recess: metres, default 0.18",
            ),
        ],
        access: Access::Edit,
        run: face_grid,
    },
];
