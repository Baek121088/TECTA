//! Wall face detail, edge bevels and the parts that sit on roofs.

use std::collections::HashMap;

use bevy::prelude::*;
use serde_json::{Value, json};

use super::params::WORLD;
use super::scene::{made, num, typed, v2, v3};
use super::{Access, Args, Command, Ctx, Error, Outcome, Param, Type};
use crate::history::Change;
use crate::scene::ObjectId;
use crate::surfaces::{self, MAX_PARTS, PartKind, RoofPart, Surface};
use crate::walls::detail::{CladdingKind, Coping, FaceDetail, Moulding, PierKind, Preset, Profile};
use crate::walls::fixtures::WallFixture;
use crate::walls::geometry::{self, Layout};
use crate::walls::openings::Opening;
use crate::walls::{Bevel, BevelProfile, EdgeBevels, Face, Wall, WallEdge, WallEdgeLines};
use crate::workspace::Faces;

/// The walls of `level` and their layout, as the mesh builder has it, so a
/// command can be checked before any mesh is made.
pub(super) fn layout(world: &mut World, level: u64) -> (Vec<(ObjectId, Wall)>, Layout) {
    let scene: Vec<(ObjectId, Wall)> = super::build::walls_of(world)
        .into_iter()
        .filter(|(_, w)| w.level == level)
        .collect();
    let mut fixtures: HashMap<ObjectId, Vec<(ObjectId, Opening)>> = HashMap::new();
    let mut query = world.query::<(&ObjectId, &WallFixture)>();
    for (id, fixture) in query.iter(world) {
        fixtures
            .entry(fixture.host)
            .or_default()
            .push((*id, fixture.as_opening()));
    }
    for list in fixtures.values_mut() {
        list.sort_by_key(|(id, _)| *id);
    }
    let layout = Layout::new_with_openings(&scene, &fixtures);
    (scene, layout)
}

fn index(names: &[&str], text: &str) -> usize {
    names.iter().position(|n| *n == text).unwrap_or(0)
}

// ---------------------------------------------------------------- detail

const PROFILES: [Profile; 6] = [
    Profile::Square,
    Profile::Chamfer,
    Profile::Ogee,
    Profile::Bead,
    Profile::Cove,
    Profile::Stepped,
];
const PROFILE_NAMES: [&str; 6] = ["square", "chamfer", "ogee", "bead", "cove", "stepped"];
const BASE_PROFILES: &[&str] = &["square", "chamfer", "ogee", "stepped"];
const RAIL_PROFILES: &[&str] = &["bead", "ogee", "square", "chamfer"];
const CROWN_PROFILES: &[&str] = &["cove", "ogee", "stepped", "square"];
const PRESETS: &[&str] = &[
    "plain",
    "skirting",
    "classic",
    "panelled",
    "gallery",
    "brick",
    "stone",
    "siding",
    "battens",
    "romanesque",
];
const PIERS: &[&str] = &["pilaster", "buttress"];
const CLADDING: &[&str] = &["none", "brick", "ashlar", "siding", "battens"];

const ENABLED: Param = Param::optional("enabled", Type::Bool, "");
const MOULDING_HEIGHT: Param = Param::optional("height", Type::Num(0.01, 1.0), "");
const MOULDING_DEPTH: Param = Param::optional("depth", Type::Num(0.002, 0.4), "");
const AT: Param = Param::optional(
    "at",
    Type::Num(0.1, 1000.0),
    "Centre height above the wall's base",
);
const BASEBOARD_FIELDS: &[Param] = &[
    ENABLED,
    Param::optional("profile", Type::Choice(BASE_PROFILES), ""),
    MOULDING_HEIGHT,
    MOULDING_DEPTH,
];
const RAIL_FIELDS: &[Param] = &[
    ENABLED,
    Param::optional("profile", Type::Choice(RAIL_PROFILES), ""),
    MOULDING_HEIGHT,
    MOULDING_DEPTH,
    AT,
];
const CROWN_FIELDS: &[Param] = &[
    ENABLED,
    Param::optional("profile", Type::Choice(CROWN_PROFILES), ""),
    MOULDING_HEIGHT,
    MOULDING_DEPTH,
];
const COURSE_FIELDS: &[Param] = &[
    ENABLED,
    Param::optional("profile", Type::Choice(BASE_PROFILES), ""),
    MOULDING_HEIGHT,
    MOULDING_DEPTH,
    AT,
];
const PIER_FIELDS: &[Param] = &[
    ENABLED,
    Param::optional("kind", Type::Choice(PIERS), "A new kind brings its depth"),
    Param::optional("spacing", Type::Num(0.5, 20.0), "Bay width"),
    Param::optional("width", Type::Num(0.05, 3.0), ""),
    Param::optional("depth", Type::Num(0.01, 3.0), ""),
    Param::optional("ends", Type::Bool, "Also at both ends of the face"),
];
const FRIEZE_FIELDS: &[Param] = &[
    ENABLED,
    Param::optional("span", Type::Num(0.2, 3.0), "Arch span"),
    Param::optional("depth", Type::Num(0.01, 0.4), ""),
];
const PANEL_FIELDS: &[Param] = &[
    ENABLED,
    Param::optional("width", Type::Num(0.2, 3.0), ""),
    Param::optional(
        "top",
        Type::Num(0.2, 3.0),
        "Height when there is no chair rail",
    ),
    Param::optional("frame", Type::Num(0.01, 0.2), ""),
    Param::optional("relief", Type::Num(0.002, 0.08), ""),
    Param::optional("raised", Type::Bool, ""),
];
const CLADDING_FIELDS: &[Param] = &[
    Param::optional(
        "kind",
        Type::Choice(CLADDING),
        "A new kind brings its sizes",
    ),
    Param::optional(
        "length",
        Type::Num(0.05, 3.0),
        "Unit length; battens: spacing",
    ),
    Param::optional(
        "course",
        Type::Num(0.02, 1.0),
        "Course or board height; battens: batten width",
    ),
    Param::optional("joint", Type::Num(0.0, 0.05), ""),
    Param::optional("relief", Type::Num(0.001, 0.1), ""),
    Param::optional("variation", Type::Num(0.0, 1.0), ""),
    Param::optional("seed", Type::Int(0, 9999), ""),
];
const COPING_FIELDS: &[Param] = &[
    ENABLED,
    Param::optional("overhang", Type::Num(0.0, 0.3), ""),
    Param::optional("height", Type::Num(0.01, 0.5), ""),
    Param::optional("weathered", Type::Bool, "Sloped top"),
];
const FACE_FIELDS: [&str; 10] = [
    "baseboard",
    "chair_rail",
    "crown",
    "course_1",
    "course_2",
    "course_3",
    "piers",
    "frieze",
    "panels",
    "cladding",
];

fn profile_name(profile: Profile) -> &'static str {
    PROFILE_NAMES[PROFILES.iter().position(|p| *p == profile).unwrap_or(0)]
}

fn moulding_json(m: &Moulding) -> Value {
    json!({
        "enabled": m.enabled,
        "profile": profile_name(m.profile),
        "height": num(m.height),
        "depth": num(m.depth),
        "at": num(m.at),
    })
}

fn face_json(f: &FaceDetail) -> Value {
    let cladding = CladdingKind::ALL
        .iter()
        .position(|k| *k == f.cladding.kind)
        .unwrap_or(0);
    json!({
        "baseboard": moulding_json(&f.baseboard),
        "chair_rail": moulding_json(&f.chair_rail),
        "crown": moulding_json(&f.crown),
        "course_1": moulding_json(&f.courses[0]),
        "course_2": moulding_json(&f.courses[1]),
        "course_3": moulding_json(&f.courses[2]),
        "piers": {
            "enabled": f.piers.enabled,
            "kind": PIERS[usize::from(f.piers.kind == PierKind::Buttress)],
            "spacing": num(f.piers.spacing),
            "width": num(f.piers.width),
            "depth": num(f.piers.depth),
            "ends": f.piers.ends,
        },
        "frieze": {
            "enabled": f.frieze.enabled,
            "span": num(f.frieze.span),
            "depth": num(f.frieze.depth),
        },
        "panels": {
            "enabled": f.panels.enabled,
            "width": num(f.panels.width),
            "top": num(f.panels.top),
            "frame": num(f.panels.frame),
            "relief": num(f.panels.relief),
            "raised": f.panels.raised,
        },
        "cladding": {
            "kind": CLADDING[cladding],
            "length": num(f.cladding.length),
            "course": num(f.cladding.course),
            "joint": num(f.cladding.joint),
            "relief": num(f.cladding.relief),
            "variation": num(f.cladding.variation),
            "seed": f.cladding.seed,
        },
    })
}

/// What a wall carries beyond its shape: face detail and bevels, when set.
pub(super) fn wall_extras(w: &Wall, out: &mut Value) {
    if w.detail != default() {
        let c = w.detail.coping;
        out["detail"] = json!({
            "a": face_json(&w.detail.a),
            "b": face_json(&w.detail.b),
            "coping": {
                "enabled": c.enabled,
                "overhang": num(c.overhang),
                "height": num(c.height),
                "weathered": c.weathered,
            },
        });
    }
    if w.bevel != EdgeBevels::default() {
        let bevels: Vec<Value> = EDGES
            .iter()
            .zip(w.bevel.0)
            .filter(|(_, b)| *b != Bevel::default())
            .map(|((name, _), b)| bevel_json(name, b))
            .collect();
        out["bevels"] = bevels.into();
    }
}

fn set_moulding(m: &mut Moulding, args: &Args) {
    m.enabled = args.bool("enabled").unwrap_or(m.enabled);
    if let Some(profile) = args.text("profile") {
        m.profile = PROFILES[index(&PROFILE_NAMES, profile)];
    }
    m.height = args.num("height").unwrap_or(m.height);
    m.depth = args.num("depth").unwrap_or(m.depth);
    m.at = args.num("at").unwrap_or(m.at);
}

/// Sets the given values on one face, as the Detail fields do.
fn set_face(face: &mut FaceDetail, args: &Args) {
    for (name, moulding) in [
        ("baseboard", &mut face.baseboard),
        ("chair_rail", &mut face.chair_rail),
        ("crown", &mut face.crown),
    ] {
        if let Some(fields) = args.sub(name) {
            set_moulding(moulding, &fields);
        }
    }
    for (name, moulding) in ["course_1", "course_2", "course_3"]
        .into_iter()
        .zip(&mut face.courses)
    {
        if let Some(fields) = args.sub(name) {
            set_moulding(moulding, &fields);
        }
    }
    if let Some(a) = args.sub("piers") {
        let p = &mut face.piers;
        p.enabled = a.bool("enabled").unwrap_or(p.enabled);
        if let Some(kind) = a.text("kind") {
            let kind = PierKind::ALL[index(PIERS, kind)];
            if kind != p.kind {
                p.kind = kind;
                p.depth = match kind {
                    PierKind::Pilaster => 0.12,
                    PierKind::Buttress => 0.45,
                };
            }
        }
        p.spacing = a.num("spacing").unwrap_or(p.spacing);
        p.width = a.num("width").unwrap_or(p.width);
        p.depth = a.num("depth").unwrap_or(p.depth);
        p.ends = a.bool("ends").unwrap_or(p.ends);
    }
    if let Some(a) = args.sub("frieze") {
        let f = &mut face.frieze;
        f.enabled = a.bool("enabled").unwrap_or(f.enabled);
        f.span = a.num("span").unwrap_or(f.span);
        f.depth = a.num("depth").unwrap_or(f.depth);
    }
    if let Some(a) = args.sub("panels") {
        let p = &mut face.panels;
        p.enabled = a.bool("enabled").unwrap_or(p.enabled);
        p.width = a.num("width").unwrap_or(p.width);
        p.top = a.num("top").unwrap_or(p.top);
        p.frame = a.num("frame").unwrap_or(p.frame);
        p.relief = a.num("relief").unwrap_or(p.relief);
        p.raised = a.bool("raised").unwrap_or(p.raised);
    }
    if let Some(a) = args.sub("cladding") {
        if let Some(kind) = a.text("kind") {
            let kind = CladdingKind::ALL[index(CLADDING, kind)];
            if kind != face.cladding.kind {
                face.cladding = kind.defaults();
            }
        }
        let c = &mut face.cladding;
        c.length = a.num("length").unwrap_or(c.length);
        c.course = a.num("course").unwrap_or(c.course);
        c.joint = a.num("joint").unwrap_or(c.joint);
        c.relief = a.num("relief").unwrap_or(c.relief);
        c.variation = a.num("variation").unwrap_or(c.variation);
        c.seed = a.int("seed").map_or(c.seed, |v| v as u32);
    }
}

fn set_coping(coping: &mut Coping, args: &Args) {
    coping.enabled = args.bool("enabled").unwrap_or(coping.enabled);
    coping.overhang = args.num("overhang").unwrap_or(coping.overhang);
    coping.height = args.num("height").unwrap_or(coping.height);
    coping.weathered = args.bool("weathered").unwrap_or(coping.weathered);
}

fn set_detail(ctx: &mut Ctx, args: &Args) -> Result<Outcome, Error> {
    let faces = match args.text("faces") {
        Some("inside") => Faces::Inside,
        Some("outside") => Faces::Outside,
        _ => Faces::Both,
    };
    let preset = args
        .text("preset")
        .map(|p| Preset::ALL[index(PRESETS, p)].apply());
    let on_faces = preset.is_some() || FACE_FIELDS.iter().any(|f| args.has(f));
    if !on_faces && !args.has("coping") {
        return Err(
            Error::new("missing_param", "Give a preset, face fields or coping").param("preset"),
        );
    }
    let rooms = surfaces::boundaries(&super::build::walls_of(ctx.world)).0;
    let mut walls = Vec::new();
    let mut reached = false;
    ctx.label("Wall detail");
    for id in args.ids("ids") {
        let e = typed::<Wall>(ctx.world, id, "ids", "a wall")?;
        let before = *ctx.world.get::<Wall>(e).unwrap();
        let mut after = before;
        let mask = faces.mask(&before, &rooms);
        reached |= mask != [false, false];
        for (on, face) in mask
            .into_iter()
            .zip([&mut after.detail.a, &mut after.detail.b])
        {
            if on {
                if let Some(preset) = preset {
                    *face = preset;
                }
                set_face(face, args);
            }
        }
        if let Some(coping) = args.sub("coping") {
            set_coping(&mut after.detail.coping, &coping);
        }
        if after != before {
            ctx.apply(Change::Wall {
                id: ObjectId(id),
                before,
                after,
            });
        }
        walls.push(e);
    }
    if on_faces && !reached {
        return Err(Error::new(
            "not_allowed",
            "None of these walls has such a face: a wall faces inside where it closes a room",
        )
        .param("faces"));
    }
    let walls: Vec<Value> = walls
        .into_iter()
        .map(|e| super::scene::describe(ctx.world, e))
        .collect();
    Ok(json!({ "walls": walls }).into())
}

// ---------------------------------------------------------------- bevels

const fn upright(end: u8, left: bool) -> WallEdge {
    WallEdge::Vertical { end, left }
}

const fn joint(end: u8, left: bool) -> WallEdge {
    WallEdge::Junction { end, left }
}

/// Every edge a wall can have, in the order the data keeps them.
const EDGES: [(&str, WallEdge); WallEdge::COUNT] = [
    ("top_left", WallEdge::Top(Face::Left)),
    ("top_right", WallEdge::Top(Face::Right)),
    ("top_start", WallEdge::Top(Face::Start)),
    ("top_end", WallEdge::Top(Face::End)),
    ("bottom_left", WallEdge::Bottom(Face::Left)),
    ("bottom_right", WallEdge::Bottom(Face::Right)),
    ("bottom_start", WallEdge::Bottom(Face::Start)),
    ("bottom_end", WallEdge::Bottom(Face::End)),
    ("start_left_corner", upright(0, true)),
    ("start_right_corner", upright(0, false)),
    ("end_left_corner", upright(1, true)),
    ("end_right_corner", upright(1, false)),
    ("start_left_junction", joint(0, true)),
    ("start_right_junction", joint(0, false)),
    ("end_left_junction", joint(1, true)),
    ("end_right_junction", joint(1, false)),
];
const EDGE_NAMES: &[&str] = &[
    "top_left",
    "top_right",
    "top_start",
    "top_end",
    "bottom_left",
    "bottom_right",
    "bottom_start",
    "bottom_end",
    "start_left_corner",
    "start_right_corner",
    "end_left_corner",
    "end_right_corner",
    "start_left_junction",
    "start_right_junction",
    "end_left_junction",
    "end_right_junction",
];
const BEVEL_PROFILES: &[&str] = &["chamfer", "round"];

fn edge_name(edge: WallEdge) -> &'static str {
    EDGES[edge.index()].0
}

fn bevel_json(name: &str, b: Bevel) -> Value {
    json!({
        "edge": name,
        "enabled": b.enabled,
        "width": num(b.width),
        "segments": b.segments,
        "profile": BEVEL_PROFILES[usize::from(b.profile == BevelProfile::Round)],
    })
}

/// The edges a wall shows now, and what width each junction has room for.
fn edges_of(world: &mut World, id: u64, wall: &Wall) -> WallEdgeLines {
    let (scene, layout) = layout(world, wall.level);
    let index = scene.iter().position(|(i, _)| i.0 == id).unwrap_or(0);
    WallEdgeLines {
        hidden: false,
        lines: layout.edge_lines(index),
        junction_widths: layout.junction_widths(index),
        paired_ends: layout.paired_ends(index),
    }
}

fn wall_edges(ctx: &mut Ctx, args: &Args) -> Result<Outcome, Error> {
    let id = args.id("id").unwrap_or(0);
    let e = typed::<Wall>(ctx.world, id, "id", "a wall")?;
    let wall = *ctx.world.get::<Wall>(e).unwrap();
    let lines = edges_of(ctx.world, id, &wall);
    let effective = geometry::effective_bevels(&wall);
    let mut seen = Vec::new();
    let mut edges = Vec::new();
    for (edge, [a, b]) in &lines.lines {
        if seen.contains(edge) {
            continue;
        }
        seen.push(*edge);
        let set = wall.bevel.get(*edge);
        let mut out = bevel_json(edge_name(*edge), set);
        let used = match edge {
            WallEdge::Junction { .. } => {
                lines.junction_widths[edge.index() - (WallEdge::COUNT - 4)]
            }
            _ => None,
        };
        out["effective_width"] = num(if set.enabled {
            used.unwrap_or(effective[edge.index()].width)
        } else {
            0.0
        });
        out["from"] = v3(*a);
        out["to"] = v3(*b);
        edges.push(out);
    }
    Ok(json!({ "id": id, "edges": edges }).into())
}

fn bevel_edges(ctx: &mut Ctx, args: &Args) -> Result<Outcome, Error> {
    let id = args.id("id").unwrap_or(0);
    let e = typed::<Wall>(ctx.world, id, "id", "a wall")?;
    let before = *ctx.world.get::<Wall>(e).unwrap();
    if !["width", "segments", "profile", "enabled"]
        .iter()
        .any(|p| args.has(p))
    {
        return Err(
            Error::new("missing_param", "Give width, segments, profile or enabled").param("width"),
        );
    }
    let lines = edges_of(ctx.world, id, &before);
    let has = |edge: WallEdge| lines.lines.iter().any(|(have, _)| *have == edge);
    let edges: Vec<WallEdge> = if args.has("edges") {
        let edges: Vec<WallEdge> = args
            .texts("edges")
            .into_iter()
            .map(|name| EDGES[index(EDGE_NAMES, name)].1)
            .collect();
        if let Some(missing) = edges.iter().find(|edge| !has(**edge)) {
            let have: Vec<&str> = EDGES
                .iter()
                .filter(|(_, edge)| has(*edge))
                .map(|(name, _)| *name)
                .collect();
            return Err(Error::new(
                "not_found",
                format!("This wall has no edge {}", edge_name(*missing)),
            )
            .param("edges")
            .allowed(json!(have)));
        }
        edges
    } else {
        // The Details "Top edge bevel" preset.
        EdgeBevels::tops().to_vec()
    };
    let mut after = before;
    for &edge in &edges {
        let mut b = after.bevel.get(edge);
        if let Some(width) = args.num("width") {
            b.width = width;
            b.enabled = width > 1e-5;
        }
        b.enabled = args.bool("enabled").unwrap_or(b.enabled);
        b.segments = args.int("segments").map_or(b.segments, |v| v as u32);
        if let Some(profile) = args.text("profile") {
            b.profile = if profile == "round" {
                BevelProfile::Round
            } else {
                BevelProfile::Chamfer
            };
        }
        after.bevel.set(edge, b);
    }
    lines.pair_bevels(&mut after, &edges);
    ctx.label("Bevel edges");
    if after != before {
        ctx.apply(Change::Wall {
            id: ObjectId(id),
            before,
            after,
        });
    }
    Ok(made(ctx.world, e))
}

// ------------------------------------------------------------ roof parts

const PART_KINDS: &[&str] = &["dormer", "cross_gable", "chimney", "skylight"];

fn part_json(slot: usize, p: &RoofPart) -> Value {
    json!({
        "slot": slot,
        "kind": PART_KINDS[PartKind::ALL.iter().position(|k| *k == p.kind).unwrap_or(0)],
        "offset": v2(p.at),
        "width": num(p.width),
        "height": num(p.height),
        "depth": num(p.depth),
        "pitch": num(p.pitch),
    })
}

pub(super) fn roof_parts_json(s: &Surface) -> Vec<Value> {
    s.parts.iter().map(|(slot, p)| part_json(slot, p)).collect()
}

fn roof(ctx: &mut Ctx, id: u64) -> Result<(Entity, Surface), Error> {
    let e = typed::<Surface>(ctx.world, id, "roof", "a roof")?;
    let surface = ctx.world.get::<Surface>(e).unwrap().clone();
    if !surface.roof {
        return Err(Error::new("wrong_type", format!("Object {id} is not a roof")).param("roof"));
    }
    Ok((e, surface))
}

/// Which parts fit on `surface`, and where their positions count from.
fn fit(ctx: &mut Ctx, surface: &Surface) -> Result<([bool; MAX_PARTS], Vec2), Error> {
    let rooms = surfaces::boundaries(&super::build::walls_of(ctx.world));
    let mut query = ctx.world.query::<&Surface>();
    let others: Vec<Surface> = query.iter(ctx.world).cloned().collect();
    surfaces::fit_parts(surface, &rooms, others.iter())
        .map_err(|reason| Error::new("invalid_geometry", reason).param("roof"))
}

fn no_part(slot: usize, roof: &Surface) -> Error {
    let used: Vec<usize> = roof.parts.iter().map(|(s, _)| s).collect();
    Error::new("not_found", format!("The roof has no part {slot}"))
        .param("slot")
        .allowed(json!(used))
}

fn put_part(ctx: &mut Ctx, args: &Args, slot: Option<usize>) -> Result<Outcome, Error> {
    let id = args.id("roof").unwrap_or(0);
    let (e, before) = roof(ctx, id)?;
    let (fitted, centre) = fit(ctx, &before)?;
    let kind = args
        .text("kind")
        .map(|k| PartKind::ALL[index(PART_KINDS, k)]);
    let old = match slot {
        Some(slot) => Some(
            before
                .parts
                .iter()
                .find(|(s, _)| *s == slot)
                .map(|(_, p)| *p)
                .ok_or_else(|| no_part(slot, &before))?,
        ),
        None => None,
    };
    let mut part = match (old, kind) {
        // A new kind brings its own sizes, as in the bar.
        (Some(old), Some(kind)) if kind != old.kind => RoofPart {
            enabled: true,
            at: old.at,
            ..RoofPart::preset(kind)
        },
        (Some(old), _) => old,
        (None, kind) => RoofPart::preset(kind.unwrap_or_default()),
    };
    for name in ["height", "depth"] {
        let takes = matches!(
            (part.kind, name),
            (PartKind::Dormer | PartKind::Chimney, "height")
                | (PartKind::Chimney | PartKind::Skylight, "depth")
        );
        if args.has(name) && !takes {
            return Err(
                Error::new("not_allowed", format!("This kind of part has no {name}")).param(name),
            );
        }
    }
    if args.has("pitch") && !part.kind.gabled() {
        return Err(Error::new("not_allowed", "Only a gabled part has a pitch").param("pitch"));
    }
    if let Some(at) = args.pair("at") {
        part.at = at - centre;
    }
    part.width = args.num("width").unwrap_or(part.width);
    part.height = args.num("height").unwrap_or(part.height);
    part.depth = args.num("depth").unwrap_or(part.depth);
    part.pitch = args.num("pitch").unwrap_or(part.pitch);
    let mut after = before.clone();
    let slot = match slot {
        Some(slot) => {
            after.parts.0[slot] = part;
            slot
        }
        None => after.parts.add(part).ok_or_else(|| {
            Error::new(
                "limit_reached",
                format!("A roof holds at most {MAX_PARTS} parts"),
            )
            .param("roof")
        })?,
    };
    if after != before {
        // As the tool: the part has to fit, and no other may be pushed out.
        let (now, _) = fit(ctx, &after)?;
        if !now[slot] || (0..MAX_PARTS).any(|s| s != slot && fitted[s] && !now[s]) {
            return Err(Error::new(
                "does_not_fit",
                "No room there: keep the part on the roof and clear of the others; dormers and \
                 cross gables need a sloping face with room up to its ridge",
            )
            .param("at"));
        }
        ctx.apply(Change::Surface {
            id: ObjectId(id),
            before,
            after,
        });
    }
    let surface = ctx.world.get::<Surface>(e).unwrap();
    let mut out = part_json(slot, &surface.parts.0[slot]);
    out["at"] = v2(centre + surface.parts.0[slot].at);
    out["id"] = id.into();
    out["roof"] = id.into();
    Ok(out.into())
}

fn create_part(ctx: &mut Ctx, args: &Args) -> Result<Outcome, Error> {
    ctx.label("Add roof part");
    put_part(ctx, args, None)
}

fn update_part(ctx: &mut Ctx, args: &Args) -> Result<Outcome, Error> {
    ctx.label("Edit roof part");
    put_part(ctx, args, Some(args.int("slot").unwrap_or(0) as usize))
}

fn delete_part(ctx: &mut Ctx, args: &Args) -> Result<Outcome, Error> {
    let id = args.id("roof").unwrap_or(0);
    let (_, before) = roof(ctx, id)?;
    let slot = args.int("slot").unwrap_or(0) as usize;
    if !before.parts.iter().any(|(s, _)| s == slot) {
        return Err(no_part(slot, &before));
    }
    let mut after = before.clone();
    after.parts.remove(slot);
    ctx.label("Delete roof part");
    ctx.apply(Change::Surface {
        id: ObjectId(id),
        before,
        after,
    });
    Ok(json!({ "roof": id, "deleted_slot": slot }).into())
}

macro_rules! part_params {
    ($($first:expr),*) => {
        &[
            $($first,)*
            Param::optional("kind", Type::Choice(PART_KINDS), "Default dormer; a new kind brings its own sizes"),
            Param::optional("width", Type::Num(0.2, 20.0), "Across the slope"),
            Param::optional("height", Type::Num(0.05, 10.0), "Dormer: front wall; chimney: rise over the roof"),
            Param::optional("depth", Type::Num(0.2, 10.0), "Chimney or skylight, down the slope"),
            Param::optional("pitch", Type::Num(5.0, 70.0), "Dormer or cross gable roof, degrees"),
        ]
    };
}

pub(super) const COMMANDS: &[Command] = &[
    Command {
        name: "wall.set_detail",
        description: "Set the detail of wall faces (skirting, chair rail, crown, string courses, \
            piers, frieze, panelling, cladding) and the coping. A preset replaces the targeted \
            faces; fields then change single values and keep the rest.",
        params: &[
            Param::required("ids", Type::Ids, "Walls"),
            Param::optional(
                "faces",
                Type::Choice(&["inside", "outside", "both"]),
                "Faces that look into a closed room, outdoors, or both (default)",
            ),
            Param::optional("preset", Type::Choice(PRESETS), ""),
            Param::optional("baseboard", Type::Fields(BASEBOARD_FIELDS), ""),
            Param::optional("chair_rail", Type::Fields(RAIL_FIELDS), ""),
            Param::optional("crown", Type::Fields(CROWN_FIELDS), ""),
            Param::optional("course_1", Type::Fields(COURSE_FIELDS), "String course"),
            Param::optional(
                "course_2",
                Type::Fields(COURSE_FIELDS),
                "Second string course",
            ),
            Param::optional(
                "course_3",
                Type::Fields(COURSE_FIELDS),
                "Third string course",
            ),
            Param::optional(
                "piers",
                Type::Fields(PIER_FIELDS),
                "Pilasters and buttresses",
            ),
            Param::optional("frieze", Type::Fields(FRIEZE_FIELDS), "Arched corbel band"),
            Param::optional("panels", Type::Fields(PANEL_FIELDS), "Panelling"),
            Param::optional("cladding", Type::Fields(CLADDING_FIELDS), ""),
            Param::optional(
                "coping",
                Type::Fields(COPING_FIELDS),
                "Cap over the wall (both faces)",
            ),
        ],
        access: Access::Edit,
        run: set_detail,
    },
    Command {
        name: "wall.edges",
        description: "The edges of a wall that can be bevelled now, with their settings and \
            world end points.",
        params: &[Param::required("id", Type::Id, "Wall")],
        access: Access::Read,
        run: wall_edges,
    },
    Command {
        name: "wall.bevel_edges",
        description: "Chamfer or round edges of a wall (the four top edges unless edges are \
            named; see wall.edges). Junction edges shared by two walls pair up as in the editor. \
            A width of 0 turns the bevel off.",
        params: &[
            Param::required("id", Type::Id, "Wall"),
            Param::optional("edges", Type::Choices(EDGE_NAMES), ""),
            Param::optional("width", Type::Num(0.0, 1000.0), ""),
            Param::optional("segments", Type::Int(1, 16), ""),
            Param::optional("profile", Type::Choice(BEVEL_PROFILES), ""),
            Param::optional("enabled", Type::Bool, ""),
        ],
        access: Access::Edit,
        run: bevel_edges,
    },
    Command {
        name: "roof_part.create",
        description: "Put a dormer, cross gable, chimney or skylight on a roof.",
        params: part_params!(
            Param::required("roof", Type::Id, "Roof"),
            Param::required(
                "at",
                Type::Pair(-WORLD, WORLD),
                "Plan point [x, z]: the middle of a dormer's front, else the middle"
            )
        ),
        access: Access::Edit,
        run: create_part,
    },
    Command {
        name: "roof_part.update",
        description: "Change or move one part of a roof.",
        params: part_params!(
            Param::required("roof", Type::Id, "Roof"),
            Param::required("slot", Type::Int(0, 7), "From object.get (roof_parts)"),
            Param::optional("at", Type::Pair(-WORLD, WORLD), "Plan point [x, z]")
        ),
        access: Access::Edit,
        run: update_part,
    },
    Command {
        name: "roof_part.delete",
        description: "Remove one part of a roof.",
        params: &[
            Param::required("roof", Type::Id, "Roof"),
            Param::required("slot", Type::Int(0, 7), "Slot"),
        ],
        access: Access::Edit,
        run: delete_part,
    },
];
