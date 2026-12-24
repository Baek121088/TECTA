//! Walls, their openings, windows and doors, floors, ceilings and roofs.
//! Each handler takes the ranges of the panel that does the same thing and
//! the check the mesh builder uses, so it cannot store what the UI cannot.

use bevy::prelude::*;
use serde_json::{Value, json};

use super::params::{WORLD, round};
use super::scene::{all, made, num, typed, v2, v3};
use super::stage::level_arg;
use super::{Access, Args, Command, Ctx, Error, Outcome, Param, Type};
use crate::history::{Change, ObjectSnapshot};
use crate::ornament::joinery::{self, Design};
use crate::scene::{ObjectId, ObjectIds};
use crate::surfaces::form::{Covering, End};
use crate::surfaces::{self, Profile, Rooms, Shape, Surface, draw, profile::Finial};
use crate::walls::fixtures::{FixtureKind, HingeSide, WallFixture};
use crate::walls::openings::{self, Head, MAX_OPENINGS, Opening};
use crate::walls::railing::RailStyle;
use crate::walls::{Face, MAX_ARC_SEGMENTS, Wall, WallEdit, geometry};

pub(super) const RAILS: &[&str] = &["none", "balusters", "bars", "parapet"];

pub(super) fn rail(text: &str) -> RailStyle {
    match text {
        "none" => RailStyle::None,
        "bars" => RailStyle::Bars,
        "parapet" => RailStyle::Parapet,
        _ => RailStyle::Balusters,
    }
}

pub(super) fn rail_name(style: RailStyle) -> &'static str {
    match style {
        RailStyle::None => "none",
        RailStyle::Balusters => "balusters",
        RailStyle::Bars => "bars",
        RailStyle::Parapet => "parapet",
    }
}

const HEADS: &[&str] = &["flat", "round", "segmental", "pointed", "circle"];
const SIDES: &[&str] = &["left", "right"];
const SHAPES: &[&str] = &[
    "flat",
    "cathedral",
    "barrel",
    "tray",
    "auto",
    "shed",
    "gable",
    "hip",
    "mansard",
    "dome",
    "spire",
];
const ALL_SHAPES: [Shape; 11] = [
    Shape::Flat,
    Shape::Cathedral,
    Shape::Barrel,
    Shape::Tray,
    Shape::Auto,
    Shape::Shed,
    Shape::Gable,
    Shape::Hip,
    Shape::Mansard,
    Shape::Dome,
    Shape::Spire,
];
const FINIALS: &[&str] = &["none", "ball", "cross", "ball_cross"];

fn head_index(head: Head) -> usize {
    Head::ALL.iter().position(|h| *h == head).unwrap_or(0)
}

fn face(text: &str) -> Face {
    if text == "right" {
        Face::Right
    } else {
        Face::Left
    }
}

fn shape_name(shape: Shape) -> &'static str {
    ALL_SHAPES
        .iter()
        .position(|s| *s == shape)
        .map_or("flat", |i| SHAPES[i])
}

fn finial_name(finial: Finial) -> &'static str {
    Finial::ALL
        .iter()
        .position(|f| *f == finial)
        .map_or("none", |i| FINIALS[i])
}

pub(super) fn walls_of(world: &mut World) -> Vec<(ObjectId, Wall)> {
    let mut query = world.query::<(&ObjectId, &Wall)>();
    let mut walls: Vec<_> = query.iter(world).map(|(i, w)| (*i, *w)).collect();
    walls.sort_by_key(|(id, _)| *id);
    walls
}

fn surfaces_of(world: &mut World) -> Vec<(ObjectId, Surface)> {
    let mut query = world.query::<(&ObjectId, &Surface)>();
    let mut list: Vec<_> = query.iter(world).map(|(i, s)| (*i, s.clone())).collect();
    list.sort_by_key(|(id, _)| *id);
    list
}

// ---------------------------------------------------------------- JSON

pub(super) fn wall_json(w: &Wall) -> Value {
    let slots: Vec<Value> = w
        .openings
        .iter()
        .map(|(slot, o)| opening_json(slot, o))
        .collect();
    let mut out = json!({
        "start": v2(w.start),
        "end": v2(w.end),
        "length": num(w.length()),
        "height": num(w.height),
        "thickness": num(w.thickness),
        "elevation": num(w.elevation),
        "bulge": num(w.bulge),
        "segments": w.segments,
        "corner_radius": num(w.corner_radius),
        "openings": slots,
    });
    super::walls::wall_extras(w, &mut out);
    out
}

fn opening_json(slot: usize, o: &Opening) -> Value {
    json!({
        "slot": slot,
        "at": num(o.at),
        "width": num(o.width),
        "sill": num(o.sill),
        "height": num(o.height),
        "head": HEADS[head_index(o.head)],
        "rise": num(o.rise),
        "face": o.front.label(),
        "orders": o.orders,
        "step": num(o.step),
        "ring": num(o.ring),
        "ledge": o.ledge,
        "louvres": o.louvres,
        "blind": o.blind,
        "depth": num(o.depth),
        "count": o.count,
        "spacing": num(o.spacing),
        "balcony": o.balcony,
        "balcony_depth": num(o.balcony_depth),
        "balcony_rail": rail_name(o.balcony_rail),
    })
}

pub(super) fn fixture_json(f: &WallFixture) -> Value {
    json!({
        "wall": f.host.0,
        "at": num(f.at),
        "width": num(f.width),
        "height": num(f.height),
        "sill": num(f.sill),
        "depth": num(f.depth),
        "align": num(f.align),
        "face": f.front.label(),
        "frame_width": num(f.frame_width),
        "hinge": if f.hinge == HingeSide::Right { "right" } else { "left" },
        "swing": num(f.swing),
        "imported": f.imported,
        "anchor": v3(f.anchor),
        "design": f.design.map_or("plain", |d| d.key()),
        "settings": f.design.map(|d| super::ornaments::numbers_json(d.params(), &d.numbers())),
    })
}

pub(super) fn surface_json(s: &Surface) -> Value {
    let p = &s.profile;
    let mut out = json!({
        "source_walls": s.source.iter().map(|i| i.0).collect::<Vec<_>>(),
        "polygon": s.polygon.iter().map(|p| v2(*p)).collect::<Vec<_>>(),
        "thickness": num(s.thickness),
        "elevation": num(s.elevation),
        "shape": shape_name(p.shape),
        "pitch": num(p.pitch),
        "rise": num(p.rise),
        "by_height": p.by_height,
        "overhang": num(p.overhang),
        "extensions": p.extensions.map(round),
        "turn": num(p.turn),
        "bulge": num(p.bulge),
        "finial": finial_name(p.finial),
        "trim": { "fascia": p.trim.fascia, "ridge": p.trim.ridge, "gutters": p.trim.gutters },
        "holes": s.holes.len(),
        "parts": s.parts.iter().count(),
    });
    if s.roof {
        out["style"] = json!(if s.form.layered { "built" } else { "solid" });
        if s.form.layered {
            out["covering"] = json!(s.form.covering.key());
            out["gabled"] = json!(s.form.gabled);
            out["ends"] = s
                .form
                .ends
                .iter()
                .map(|(at, end)| json!({ "from_centre": v2(*at), "end": end.key() }))
                .collect();
        }
    }
    if s.parts.iter().next().is_some() {
        out["roof_parts"] = super::walls::roof_parts_json(s).into();
    }
    out
}

/// The closed rooms and building outlines, numbered within their level.
pub(super) fn rooms_json(world: &mut World) -> (Vec<Value>, Vec<Value>) {
    let rooms = surfaces::boundaries(&walls_of(world));
    let list = |group: &[surfaces::Room]| {
        group
            .iter()
            .map(|r| {
                let index = group
                    .iter()
                    .take_while(|other| other.source != r.source)
                    .filter(|other| other.level == r.level)
                    .count();
                json!({
                    "level": r.level,
                    "room": index,
                    "area": num(geometry::signed_area(&r.polygon).abs()),
                    "walls": r.source.iter().map(|i| i.0).collect::<Vec<_>>(),
                    "polygon": r.polygon.iter().map(|p| v2(*p)).collect::<Vec<_>>(),
                })
            })
            .collect()
    };
    (list(&rooms.0), list(&rooms.1))
}

// --------------------------------------------------------------- walls

macro_rules! wall_params {
    ($($first:expr),*) => {
        &[
            $($first,)*
            Param::optional("height", Type::Num(0.01, 1000.0), "Default: the level's height"),
            Param::optional("thickness", Type::Num(0.01, 1000.0), "Default 0.2"),
            Param::optional(
                "elevation",
                Type::Num(-1000.0, 1000.0),
                "Absolute height of the base. Default: the level's elevation",
            ),
            Param::optional(
                "bulge",
                Type::Num(-500.0, 500.0),
                "Arc sagitta, at most half the chord; positive bends left of start to end",
            ),
            Param::optional("segments", Type::Int(2, MAX_ARC_SEGMENTS as i64), "Pieces of an arc (24)"),
            Param::optional("corner_radius", Type::Num(0.0, 1000.0), "Rounded corner radius"),
        ]
    };
}

fn set_wall(mut wall: Wall, args: &Args) -> Wall {
    wall.start = args.pair("start").unwrap_or(wall.start);
    wall.end = args.pair("end").unwrap_or(wall.end);
    if let Some(length) = args.num("length") {
        wall = wall.with_length(length);
    }
    wall.height = args.num("height").unwrap_or(wall.height);
    wall.thickness = args.num("thickness").unwrap_or(wall.thickness);
    wall.elevation = args.num("elevation").unwrap_or(wall.elevation);
    wall.bulge = args.num("bulge").unwrap_or(wall.bulge);
    wall.segments = args.int("segments").map_or(wall.segments, |s| s as u32);
    wall.corner_radius = args.num("corner_radius").unwrap_or(wall.corner_radius);
    wall
}

fn check_wall(wall: &Wall) -> Result<(), Error> {
    let length = wall.length();
    if !(0.01..=1000.0).contains(&length) {
        return Err(Error::new(
            "out_of_range",
            format!("The wall would be {length:.3} m long"),
        )
        .param("end")
        .allowed(json!({ "min": 0.01, "max": 1000.0 })));
    }
    if wall.bulge.abs() > length * 0.5 + 1e-5 {
        return Err(Error::new(
            "out_of_range",
            "The bulge is larger than half the distance between the ends",
        )
        .param("bulge")
        .allowed(json!({ "min": round(-length * 0.5), "max": round(length * 0.5) })));
    }
    if !geometry::is_valid(wall) {
        return Err(Error::new(
            "invalid_geometry",
            "These values do not make a wall",
        ));
    }
    Ok(())
}

fn create_wall(ctx: &mut Ctx, args: &Args) -> Result<Outcome, Error> {
    let level = level_arg(ctx.world, args)?;
    let wall = set_wall(
        Wall {
            level: level.id,
            height: level.height,
            elevation: level.elevation,
            ..default()
        },
        args,
    );
    check_wall(&wall)?;
    let id = ctx.world.resource_mut::<ObjectIds>().next();
    ctx.label(if wall.is_curved() {
        "Draw curved wall"
    } else {
        "Draw wall"
    });
    ctx.apply(Change::Create(vec![ObjectSnapshot {
        id,
        name: Some(Name::new(format!("Wall {}", id.0))),
        wall: Some(wall),
        ..default()
    }]));
    let e = super::scene::entity(ctx.world, id.0, "id")?;
    Ok(made(ctx.world, e))
}

fn update_wall(ctx: &mut Ctx, args: &Args) -> Result<Outcome, Error> {
    let id = args.id("id").unwrap_or(0);
    let e = typed::<Wall>(ctx.world, id, "id", "a wall")?;
    let before = *ctx.world.get::<Wall>(e).unwrap();
    let wall = set_wall(before, args);
    check_wall(&wall)?;
    // The wall tool's own session, so connected walls follow their ends.
    let mut edit = WallEdit::default();
    edit.begin(walls_of(ctx.world));
    edit.set(ObjectId(id), wall);
    ctx.label("Edit wall");
    for change in edit.finish() {
        ctx.apply(change);
    }
    Ok(made(ctx.world, e))
}

// ------------------------------------------------------------ openings

macro_rules! opening_params {
    ($($first:expr),*) => {
        &[
            $($first,)*
            Param::optional("at", Type::Num(0.0, 1000.0), "Centre of the first, metres along the wall from its start"),
            Param::optional("width", Type::Num(0.1, 30.0), "A circle's diameter"),
            Param::optional("sill", Type::Num(0.0, 60.0), "Bottom above the wall's base"),
            Param::optional("height", Type::Num(0.2, 60.0), "Bottom to top of the head"),
            Param::optional("head", Type::Choice(HEADS), "Default round"),
            Param::optional(
                "rise",
                Type::Num(0.05, 1.5),
                "Head rise as a fraction of the width: segmental 0.05-0.5, pointed 0.5-1.5",
            ),
            Param::optional("face", Type::Choice(SIDES), "Side that gets orders, ring and ledge"),
            Param::optional("orders", Type::Int(0, 8), "Stepped reveals"),
            Param::optional("step", Type::Num(0.02, 1.0), "Width and depth of one order"),
            Param::optional("ring", Type::Num(0.0, 2.0), "Arch ring width, 0 for none"),
            Param::optional("ledge", Type::Bool, "Sill ledge"),
            Param::optional("louvres", Type::Bool, "Belfry slats"),
            Param::optional("blind", Type::Bool, "A niche instead of a hole"),
            Param::optional("depth", Type::Num(0.01, 5.0), "Niche depth"),
            Param::optional("count", Type::Int(1, 64), "Openings in the row"),
            Param::optional("spacing", Type::Num(0.1, 60.0), "Centre to centre in a row"),
            Param::optional("even", Type::Bool, "Space the row evenly along the wall (sets at and spacing)"),
            Param::optional("balcony", Type::Bool, "Balcony at the sill"),
            Param::optional("balcony_depth", Type::Num(0.2, 5.0), ""),
            Param::optional("balcony_rail", Type::Choice(RAILS), ""),
        ]
    };
}

fn set_opening(mut o: Opening, args: &Args) -> Result<Opening, Error> {
    let old_head = o.head;
    if let Some(text) = args.text("head") {
        let i = HEADS.iter().position(|h| *h == text).unwrap_or(0);
        o.head = Head::ALL[i];
    }
    if o.head != old_head {
        o.rise = o.head.default_rise();
    }
    if let Some(rise) = args.num("rise") {
        let (min, max) = o.head.rise_range();
        if !o.head.has_rise() || !(min - 1e-6..=max + 1e-6).contains(&rise) {
            return Err(Error::new(
                "out_of_range",
                format!(
                    "A {} head does not take rise {rise}",
                    HEADS[head_index(o.head)]
                ),
            )
            .param("rise")
            .allowed(json!({ "min": round(min), "max": round(max) })));
        }
        o.rise = rise;
    }
    o.at = args.num("at").unwrap_or(o.at);
    o.width = args.num("width").unwrap_or(o.width);
    o.sill = args.num("sill").unwrap_or(o.sill);
    o.height = args.num("height").unwrap_or(o.height);
    o.front = args.text("face").map_or(o.front, face);
    o.orders = args.int("orders").map_or(o.orders, |v| v as u32);
    o.step = args.num("step").unwrap_or(o.step);
    o.ring = args.num("ring").unwrap_or(o.ring);
    o.ledge = args.bool("ledge").unwrap_or(o.ledge);
    o.louvres = args.bool("louvres").unwrap_or(o.louvres);
    o.blind = args.bool("blind").unwrap_or(o.blind);
    o.depth = args.num("depth").unwrap_or(o.depth);
    o.count = args.int("count").map_or(o.count, |v| v as u32);
    o.spacing = args.num("spacing").unwrap_or(o.spacing);
    o.balcony = args.bool("balcony").unwrap_or(o.balcony);
    o.balcony_depth = args.num("balcony_depth").unwrap_or(o.balcony_depth);
    o.balcony_rail = args.text("balcony_rail").map_or(o.balcony_rail, rail);
    Ok(o)
}

/// Puts `opening` into `slot` (a free one when `None`) of the wall, refusing
/// what the mesh builder would leave out.
fn put_opening(ctx: &mut Ctx, args: &Args, slot: Option<usize>) -> Result<(Entity, usize), Error> {
    let id = args.id("wall").unwrap_or(0);
    let e = typed::<Wall>(ctx.world, id, "wall", "a wall")?;
    let before = *ctx.world.get::<Wall>(e).unwrap();
    let existing = match slot {
        Some(slot) => Some(
            before
                .openings
                .iter()
                .find(|(s, _)| *s == slot)
                .map(|(_, o)| *o)
                .ok_or_else(|| no_slot(slot, &before))?,
        ),
        None => None,
    };
    let mut start = existing.unwrap_or_default();
    start.enabled = true;
    if existing.is_none() {
        start.at = before.path_length() * 0.5;
    }
    let mut opening = set_opening(start, args)?;

    let walls: Vec<_> = walls_of(ctx.world)
        .into_iter()
        .filter(|(_, w)| w.level == before.level)
        .collect();
    let index = walls
        .iter()
        .position(|(i, _)| i.0 == id)
        .ok_or_else(|| Error::new("not_found", "The wall is gone"))?;
    let layout = geometry::Layout::new(&walls);
    let frame = layout.frame(index);
    if args.flag("even") {
        let (at, spacing) = openings::even(frame, &opening).ok_or_else(|| {
            Error::new("does_not_fit", "The row does not fit evenly on this wall").param("count")
        })?;
        (opening.at, opening.spacing) = (at, spacing);
    }

    let mut wall = before;
    let slot = match slot {
        Some(slot) => {
            wall.openings.0[slot] = opening;
            slot
        }
        None => wall.openings.add(opening).ok_or_else(|| {
            Error::new(
                "limit_reached",
                format!("A wall holds at most {MAX_OPENINGS} openings or rows"),
            )
            .param("wall")
        })?,
    };
    let count = |w: &Wall| {
        let mut n = [0usize; MAX_OPENINGS];
        for cut in openings::resolve(frame, &w.openings) {
            if cut.fixture.is_none() {
                n[cut.slot] += 1;
            }
        }
        n
    };
    let (had, has) = (count(&before), count(&wall));
    if has[slot] < opening.count.max(1) as usize {
        return Err(Error::new(
            "does_not_fit",
            format!(
                "Only {} of {} openings fit: check at, width, sill, height and spacing against \
                 the wall ({:.2} m long, {:.2} m high) and its other openings",
                has[slot],
                opening.count.max(1),
                before.path_length(),
                before.height,
            ),
        )
        .param("at"));
    }
    if (0..MAX_OPENINGS).any(|s| s != slot && has[s] < had[s]) {
        return Err(Error::new(
            "does_not_fit",
            "This would push another opening of the wall out",
        )
        .param("at"));
    }
    if wall != before {
        ctx.apply(Change::Wall {
            id: ObjectId(id),
            before,
            after: wall,
        });
    }
    Ok((e, slot))
}

fn no_slot(slot: usize, wall: &Wall) -> Error {
    let used: Vec<usize> = wall.openings.iter().map(|(s, _)| s).collect();
    Error::new("not_found", format!("The wall has no opening {slot}"))
        .param("slot")
        .allowed(json!(used))
}

fn opening_result(ctx: &Ctx, e: Entity, slot: usize) -> Outcome {
    let wall = ctx.world.get::<Wall>(e).unwrap();
    let id = ctx.world.get::<ObjectId>(e).map_or(0, |i| i.0);
    let mut out = wall
        .openings
        .iter()
        .find(|(s, _)| *s == slot)
        .map_or_else(|| json!({ "slot": slot }), |(s, o)| opening_json(s, o));
    out["id"] = id.into();
    out["wall"] = id.into();
    out.into()
}

fn create_opening(ctx: &mut Ctx, args: &Args) -> Result<Outcome, Error> {
    let (e, slot) = put_opening(ctx, args, None)?;
    ctx.label("Add opening");
    Ok(opening_result(ctx, e, slot))
}

fn update_opening(ctx: &mut Ctx, args: &Args) -> Result<Outcome, Error> {
    let slot = args.int("slot").unwrap_or(0) as usize;
    let (e, slot) = put_opening(ctx, args, Some(slot))?;
    ctx.label("Edit opening");
    Ok(opening_result(ctx, e, slot))
}

fn delete_opening(ctx: &mut Ctx, args: &Args) -> Result<Outcome, Error> {
    let id = args.id("wall").unwrap_or(0);
    let e = typed::<Wall>(ctx.world, id, "wall", "a wall")?;
    let before = *ctx.world.get::<Wall>(e).unwrap();
    let slot = args.int("slot").unwrap_or(0) as usize;
    if !before.openings.iter().any(|(s, _)| s == slot) {
        return Err(no_slot(slot, &before));
    }
    let mut after = before;
    after.openings.remove(slot);
    ctx.label("Delete opening");
    ctx.apply(Change::Wall {
        id: ObjectId(id),
        before,
        after,
    });
    Ok(json!({ "wall": id, "deleted_slot": slot }).into())
}

// ------------------------------------------------------------ fixtures

/// `plain`, then every [`Design`] by its key.
const DESIGNS: &[&str] = &["plain", "casement", "tracery", "rose"];

/// Puts a design in, or changes the settings of the one there.
fn set_design(f: &mut WallFixture, args: &Args) -> Result<(), Error> {
    match args.text("design") {
        Some("plain") => f.design = None,
        Some(key) if f.design.is_none_or(|d| d.key() != key) => {
            f.design = Design::named(key);
        }
        _ => {}
    }
    if f.design.is_some() && (f.kind == FixtureKind::Door || f.imported) {
        return Err(Error::new("not_allowed", "That design is for a window").param("design"));
    }
    let Some(settings) = args.object("settings") else {
        return Ok(());
    };
    let Some(design) = &mut f.design else {
        return Err(Error::new("not_allowed", "A plain one has no settings").param("settings"));
    };
    let mut numbers = design.numbers();
    super::ornaments::read_settings(design.params(), &mut numbers, settings)?;
    *design = design.with(&numbers);
    Ok(())
}

macro_rules! fixture_params {
    ($($first:expr),*) => {
        &[
            $($first,)*
            Param::optional("at", Type::Num(0.0, 1000.0), "Centre, metres along the wall (default its middle)"),
            Param::optional("width", Type::Num(0.2, 20.0), ""),
            Param::optional("height", Type::Num(0.2, 20.0), ""),
            Param::optional("sill", Type::Num(0.0, 20.0), "Windows only; doors stand on the base"),
            Param::optional("depth", Type::Num(0.0, 2.0), "Frame depth; 0 is the wall's thickness"),
            Param::optional("align", Type::Num(-1.0, 1.0), "Offset towards the front face"),
            Param::optional("face", Type::Choice(SIDES), "Front side"),
            Param::optional("frame_width", Type::Num(0.02, 0.3), ""),
            Param::optional("hinge", Type::Choice(SIDES), ""),
            Param::optional("swing", Type::Num(-135.0, 135.0), "Degrees open; positive outwards"),
            Param::optional("design", Type::Choice(DESIGNS), "A crafted window or door, or plain"),
            Param::optional("settings", Type::Settings, "Of the design, as object.get lists them"),
            Param::optional("anchor", Type::Triple(-5.0, 5.0), "Imported assets only"),
        ]
    };
}

fn set_fixture(mut f: WallFixture, args: &Args) -> Result<WallFixture, Error> {
    let was = Vec2::new(f.width, f.height);
    f.at = args.num("at").unwrap_or(f.at);
    f.width = args.num("width").unwrap_or(f.width);
    f.height = args.num("height").unwrap_or(f.height);
    if let Some(sill) = args.num("sill") {
        if f.kind == FixtureKind::Door && sill != 0.0 {
            return Err(Error::new("out_of_range", "A door has no sill")
                .param("sill")
                .allowed(json!([0])));
        }
        f.sill = sill;
    }
    f.depth = args.num("depth").unwrap_or(f.depth);
    f.align = args.num("align").unwrap_or(f.align);
    f.front = args.text("face").map_or(f.front, face);
    f.frame_width = args.num("frame_width").unwrap_or(f.frame_width);
    if let Some(hinge) = args.text("hinge") {
        f.hinge = if hinge == "right" {
            HingeSide::Right
        } else {
            HingeSide::Left
        };
    }
    f.swing = args.num("swing").unwrap_or(f.swing);
    if let Some(anchor) = args.triple("anchor") {
        if !f.imported {
            return Err(
                Error::new("not_allowed", "Only an imported asset has an anchor").param("anchor"),
            );
        }
        f.anchor = anchor;
    }
    set_design(&mut f, args)?;
    f.fit(was);
    Ok(f)
}

fn check_fixture(f: &WallFixture, wall: &Wall) -> Result<(), Error> {
    let length = wall.path_length();
    let half = f.width * 0.5;
    if f.at - half < -1e-4 || f.at + half > length + 1e-4 {
        return Err(Error::new(
            "does_not_fit",
            format!("It would run past the end of the wall ({length:.2} m long)"),
        )
        .param("at")
        .allowed(json!({ "min": round(half), "max": round(length - half) })));
    }
    if f.sill + f.height > wall.height + 1e-4 {
        return Err(Error::new(
            "does_not_fit",
            format!(
                "Sill plus height passes the wall's height {:.2} m",
                wall.height
            ),
        )
        .param("height")
        .allowed(json!({ "max": round(wall.height - f.sill) })));
    }
    Ok(())
}

fn create_fixture(ctx: &mut Ctx, args: &Args) -> Result<Outcome, Error> {
    let host = args.id("wall").unwrap_or(0);
    let e = typed::<Wall>(ctx.world, host, "wall", "a wall")?;
    let wall = *ctx.world.get::<Wall>(e).unwrap();
    let at = wall.path_length() * 0.5;
    let start = if args.text("kind") == Some("door") {
        WallFixture::door(ObjectId(host), wall.level, at)
    } else {
        match args.text("design").and_then(Design::named) {
            Some(d) => WallFixture::designed(ObjectId(host), wall.level, at, Face::Left, d),
            None => WallFixture::window(ObjectId(host), wall.level, at),
        }
    };
    let fixture = set_fixture(start, args)?;
    check_fixture(&fixture, &wall)?;
    let id = ctx.world.resource_mut::<ObjectIds>().next();
    let kind = fixture.kind.label();
    ctx.label(format!("Add {kind}"));
    let materials = fixture.design.map(|design| {
        let (slots, added) = ctx
            .world
            .resource_mut::<crate::materials::MaterialLibrary>()
            .noting(|lib| joinery::materials(&design, lib));
        added.into_iter().for_each(|c| ctx.applied(c));
        slots
    });
    ctx.apply(Change::Create(vec![ObjectSnapshot {
        id,
        name: Some(Name::new(format!("{kind} {}", id.0))),
        transform: fixture.pivot_transform(wall.thickness),
        materials,
        fixture: Some(fixture),
        ..default()
    }]));
    let e = super::scene::entity(ctx.world, id.0, "id")?;
    Ok(made(ctx.world, e))
}

fn update_fixture(ctx: &mut Ctx, args: &Args) -> Result<Outcome, Error> {
    let id = args.id("id").unwrap_or(0);
    let e = typed::<WallFixture>(ctx.world, id, "id", "a window or door")?;
    let before = ctx.world.get::<WallFixture>(e).unwrap().clone();
    let after = set_fixture(before.clone(), args)?;
    let host = typed::<Wall>(ctx.world, after.host.0, "id", "a wall")?;
    check_fixture(&after, ctx.world.get::<Wall>(host).unwrap())?;
    ctx.label("Edit window / door");
    if after != before {
        ctx.apply(Change::Fixture {
            id: ObjectId(id),
            before,
            after,
        });
    }
    Ok(made(ctx.world, e))
}

// ------------------------------------------------------------ surfaces

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Floor,
    Ceiling,
    Roof,
}

impl Kind {
    fn label(self) -> &'static str {
        match self {
            Self::Floor => "Floor",
            Self::Ceiling => "Ceiling",
            Self::Roof => "Roof",
        }
    }

    fn flags(self) -> (bool, bool) {
        match self {
            Self::Floor => (false, false),
            Self::Ceiling => (true, false),
            // A roof is a kind of ceiling in the data.
            Self::Roof => (true, true),
        }
    }

    fn what(self) -> &'static str {
        match self {
            Self::Floor => "a floor",
            Self::Ceiling => "a ceiling",
            Self::Roof => "a roof",
        }
    }

    fn shapes(self) -> Vec<Shape> {
        match self {
            Self::Floor => vec![Shape::Flat],
            Self::Ceiling => vec![Shape::Flat, Shape::Cathedral, Shape::Barrel, Shape::Tray],
            Self::Roof => draw::SHAPES.to_vec(),
        }
    }
}

macro_rules! surface_params {
    ($($first:expr),*) => {
        &[
            $($first,)*
            Param::optional("room", Type::Int(0, 4095), "Number of a closed room (floor, ceiling) or building outline (roof) on the level, from scene.summary. Default 0"),
            Param::optional("polygon", Type::Points(3), "Or a free outline, [x, z] points"),
            Param::optional("thickness", Type::Num(0.01, 10.0), "Default 0.15"),
            Param::optional("offset", Type::Num(-10000.0, 10000.0), "Elevation offset from the room or level"),
            Param::optional("height", Type::Num(-10000.0, 10000.0), "Ceiling only: height above the level"),
            Param::optional("shape", Type::Choice(SHAPES), "Ceiling: flat, cathedral, barrel, tray. Roof: auto, flat, shed, gable, hip, mansard, dome, spire"),
            Param::optional("pitch", Type::Num(1.0, 80.0), "Roof slope in degrees"),
            Param::optional("rise", Type::Num(0.01, 100.0), "Height of the shape; on a roof, used instead of pitch"),
            Param::optional("overhang", Type::Num(0.0, 10.0), "Roof only"),
            Param::optional("turn", Type::Num(-180.0, 180.0), "Ridge axis adjustment in degrees"),
            Param::optional("bulge", Type::Num(0.0, 0.6), "Onion bulge of a dome"),
            Param::optional("finial", Type::Choice(FINIALS), "Dome or spire"),
            Param::optional("fascia", Type::Bool, "Roof fascia and rake boards"),
            Param::optional("ridge", Type::Bool, "Roof ridge and hip caps"),
            Param::optional("gutters", Type::Bool, "Roof gutters and downspouts"),
            Param::optional("style", Type::Choice(&["built", "solid"]), "Roof only: built (deck, boards, covering and gable walls, the default) or one plain solid"),
            Param::optional("covering", Type::Choice(&["slate", "clay", "shingle", "seam", "smooth"]), "Built roof: what lies on it"),
            Param::optional("gabled", Type::Bool, "Built roof: gables at the ends of the building on any shape; with mansard this is a barn roof"),
            Param::optional("end_at", Type::Pair(-WORLD, WORLD), "Built roof: plan point [x, z] on the edge that end applies to"),
            Param::optional("end", Type::Choice(&["gable", "clipped", "hip"]), "Built roof: how it ends over the edge at end_at"),
            Param::optional("extensions", Type::Extensions, "Ceiling edge extensions -X, +X, -Z, +Z"),
            Param::optional("drop_holes", Type::Bool, "Floor or ceiling: remove its stair openings"),
        ]
    };
}

/// Builds the surface a command asks for, from `old` when editing one.
fn surface_from(
    ctx: &mut Ctx,
    args: &Args,
    kind: Kind,
    old: Option<&Surface>,
) -> Result<(Surface, Rooms), Error> {
    let level = match old {
        Some(s) => super::stage::level(ctx.world, s.level, "level")?,
        None => level_arg(ctx.world, args)?,
    };
    let (ceiling, roof) = kind.flags();
    let rooms = surfaces::boundaries(&walls_of(ctx.world));
    let group = if roof { &rooms.1 } else { &rooms.0 };
    let local: Vec<_> = group.iter().filter(|r| r.level == level.id).collect();

    if args.has("room") && args.has("polygon") {
        return Err(Error::new("invalid_param", "Give room or polygon, not both").param("polygon"));
    }
    let (source, polygon) = if let Some(points) = args.points("polygon") {
        let points = surfaces::clean(points).ok_or_else(|| {
            Error::new(
                "invalid_geometry",
                "The outline needs three or more points and edges that do not cross",
            )
            .param("polygon")
        })?;
        (Vec::new(), points)
    } else if let Some(s) = old.filter(|_| !args.has("room")) {
        (s.source.clone(), s.polygon.clone())
    } else {
        let index = args.int("room").unwrap_or(0) as usize;
        let room = local.get(index).ok_or_else(|| {
            Error::new(
                "not_found",
                format!(
                    "Level {} has {} closed outlines; close a wall loop or give a polygon",
                    level.id,
                    local.len()
                ),
            )
            .param("room")
            .allowed(json!({ "min": 0, "max": local.len().saturating_sub(1) }))
        })?;
        (room.source.clone(), Vec::new())
    };

    let mut profile = old.map_or_else(
        || {
            if roof {
                draw::roof_profile()
            } else {
                Profile::default()
            }
        },
        |s| s.profile,
    );
    if let Some(text) = args.text("shape") {
        let shape = ALL_SHAPES[SHAPES.iter().position(|s| *s == text).unwrap_or(0)];
        let allowed = kind.shapes();
        if !allowed.contains(&shape) {
            let names: Vec<&str> = allowed.into_iter().map(shape_name).collect();
            return Err(
                Error::new("out_of_range", format!("{} cannot be {text}", kind.what()))
                    .param("shape")
                    .allowed(json!(names)),
            );
        }
        let changed = shape != profile.shape;
        let before = profile.shape;
        profile.shape = shape;
        draw::retune(&mut profile, before);
        // A new dome or spire stands tall, as in the panel.
        if changed && shape.is_dome() && !args.has("rise") {
            let outline = if source.is_empty() {
                Some(polygon.clone())
            } else {
                local
                    .iter()
                    .find(|r| r.source == source)
                    .and_then(|r| r.lid.clone())
            };
            if let Some(rise) = outline.and_then(|p| surfaces::dome::natural_rise(shape, &p)) {
                profile.rise = rise;
            }
        }
    }
    profile.pitch = args.num("pitch").unwrap_or(profile.pitch);
    if let Some(rise) = args.num("rise") {
        profile.rise = rise;
        profile.by_height = true;
    } else if args.has("pitch") {
        profile.by_height = false;
    }
    profile.overhang = args.num("overhang").unwrap_or(profile.overhang);
    profile.turn = args.num("turn").unwrap_or(profile.turn);
    profile.bulge = args.num("bulge").unwrap_or(profile.bulge);
    if let Some(text) = args.text("finial") {
        profile.finial = Finial::ALL[FINIALS.iter().position(|f| *f == text).unwrap_or(0)];
    }
    profile.trim.fascia = args.bool("fascia").unwrap_or(profile.trim.fascia);
    profile.trim.ridge = args.bool("ridge").unwrap_or(profile.trim.ridge);
    profile.trim.gutters = args.bool("gutters").unwrap_or(profile.trim.gutters);
    if args.has("extensions") {
        let values = args.array("extensions");
        profile.extensions = std::array::from_fn(|i| values[i].as_f64().unwrap_or(0.0) as f32);
    }

    for (given, only) in [
        ("overhang", Kind::Roof),
        ("fascia", Kind::Roof),
        ("ridge", Kind::Roof),
        ("gutters", Kind::Roof),
        ("style", Kind::Roof),
        ("covering", Kind::Roof),
        ("gabled", Kind::Roof),
        ("end", Kind::Roof),
        ("height", Kind::Ceiling),
        ("extensions", Kind::Ceiling),
    ] {
        if args.has(given) && kind != only {
            return Err(
                Error::new("not_allowed", format!("Only {} takes {given}", only.what()))
                    .param(given),
            );
        }
    }

    // The elevation the panel would store: an offset from the room's floor
    // or wall head, or an absolute height for a free outline.
    let manual = source.is_empty();
    let base = if manual {
        level.elevation + if ceiling { level.height } else { 0.0 }
    } else {
        0.0
    };
    let mut elevation = old.map_or(base, |s| {
        let was_manual = s.source.is_empty();
        let was_base = if was_manual {
            level.elevation + if ceiling { level.height } else { 0.0 }
        } else {
            0.0
        };
        base + (s.elevation - was_base)
    });
    if let Some(offset) = args.num("offset") {
        elevation = base + offset;
    }
    if let Some(height) = args.num("height") {
        let datum = local
            .iter()
            .find(|r| !manual && r.source == source)
            .map_or(level.height, |r| r.top - level.elevation);
        elevation = base + height - datum;
    }

    let drop = args.flag("drop_holes");
    if drop && roof {
        return Err(Error::new("not_allowed", "A roof has no stair openings").param("drop_holes"));
    }
    let mut form = old.filter(|_| roof).map_or_else(
        || if roof { draw::roof_form() } else { default() },
        |s| s.form.clone(),
    );
    match args.text("style") {
        Some("solid") => form.layered = false,
        Some(_) => form.layered = true,
        None => {}
    }
    if let Some(covering) = args.text("covering").and_then(Covering::from_key) {
        form.covering = covering;
    }
    form.gabled = args.bool("gabled").unwrap_or(form.gabled);
    if args.has("end") != args.has("end_at") {
        return Err(Error::new("missing_param", "Give end and end_at together").param("end"));
    }
    let end = args
        .text("end")
        .and_then(End::from_key)
        .zip(args.pair("end_at"));
    let surface = Surface {
        level: level.id,
        source,
        polygon,
        ceiling,
        roof,
        profile,
        thickness: args
            .num("thickness")
            .unwrap_or_else(|| old.map_or(0.15, |s| s.thickness)),
        elevation,
        parts: old.filter(|_| roof).map_or_else(default, |s| s.parts),
        form,
        holes: old
            .filter(|_| !roof && !drop)
            .map_or_else(Vec::new, |s| s.holes.clone()),
    };
    let mut surface = surface;
    if let Some((end, at)) = end {
        let others = surfaces_of(ctx.world);
        let (_, centre) = surfaces::fit_parts(&surface, &rooms, others.iter().map(|(_, s)| s))
            .map_err(|reason| Error::new("invalid_geometry", reason))?;
        surface.form.set_end(at - centre, end);
    }
    Ok((surface, rooms))
}

fn check_surface(
    ctx: &mut Ctx,
    surface: &Surface,
    rooms: &Rooms,
    kind: Kind,
    own: Option<ObjectId>,
) -> Result<(), Error> {
    let others = surfaces_of(ctx.world);
    if let Some((id, _)) = others.iter().find(|(id, s)| {
        !surface.source.is_empty()
            && Some(*id) != own
            && s.source == surface.source
            && s.ceiling == surface.ceiling
            && s.roof == surface.roof
    }) {
        return Err(Error::new(
            "already_exists",
            format!("That outline already has {}: object {}", kind.what(), id.0),
        )
        .param("room"));
    }
    surfaces::generate(surface, rooms, others.iter().map(|(_, s)| s))
        .map(drop)
        .map_err(|reason| Error::new("invalid_geometry", reason))
}

fn create_surface(ctx: &mut Ctx, args: &Args, kind: Kind) -> Result<Outcome, Error> {
    let (surface, rooms) = surface_from(ctx, args, kind, None)?;
    check_surface(ctx, &surface, &rooms, kind, None)?;
    let id = ctx.world.resource_mut::<ObjectIds>().next();
    let label = kind.label();
    ctx.label(format!("Add {label}"));
    ctx.apply(Change::Create(vec![ObjectSnapshot {
        id,
        name: Some(Name::new(format!("{label} {}", id.0))),
        surface: Some(surface),
        ..default()
    }]));
    let e = super::scene::entity(ctx.world, id.0, "id")?;
    Ok(made(ctx.world, e))
}

fn update_surface(ctx: &mut Ctx, args: &Args, kind: Kind) -> Result<Outcome, Error> {
    let id = args.id("id").unwrap_or(0);
    let e = typed::<Surface>(ctx.world, id, "id", kind.what())?;
    let before = ctx.world.get::<Surface>(e).unwrap().clone();
    if (before.ceiling, before.roof) != kind.flags() {
        return Err(
            Error::new("wrong_type", format!("Object {id} is not {}", kind.what())).param("id"),
        );
    }
    let (after, rooms) = surface_from(ctx, args, kind, Some(&before))?;
    check_surface(ctx, &after, &rooms, kind, Some(ObjectId(id)))?;
    ctx.label(format!("Edit {}", kind.label()));
    if after != before {
        ctx.apply(Change::Surface {
            id: ObjectId(id),
            before,
            after,
        });
    }
    Ok(made(ctx.world, e))
}

/// Whether any object of the scene hangs off a wall, for deletion.
pub(super) fn fixtures_of(world: &mut World, walls: &[u64]) -> Vec<u64> {
    all(world)
        .into_iter()
        .filter(|(_, e)| {
            world
                .get::<WallFixture>(*e)
                .is_some_and(|f| walls.contains(&f.host.0))
        })
        .map(|(id, _)| id.0)
        .collect()
}

pub(super) const COMMANDS: &[Command] = &[
    Command {
        name: "wall.create",
        description: "Draw a wall between two plan points [x, z]. Walls whose ends coincide \
            join, and a closed loop makes a room.",
        params: wall_params!(
            Param::required("start", Type::Pair(-WORLD, WORLD), "[x, z]"),
            Param::required("end", Type::Pair(-WORLD, WORLD), "[x, z]"),
            Param::optional("level", Type::Id, "Default: the active level")
        ),
        access: Access::Edit,
        run: create_wall,
    },
    Command {
        name: "wall.update",
        description: "Change a wall. Walls joined to a moved end follow it.",
        params: wall_params!(
            Param::required("id", Type::Id, "Wall"),
            Param::optional("start", Type::Pair(-WORLD, WORLD), "[x, z]"),
            Param::optional("end", Type::Pair(-WORLD, WORLD), "[x, z]"),
            Param::optional(
                "length",
                Type::Num(0.01, 1000.0),
                "Keeps the start and direction"
            )
        ),
        access: Access::Edit,
        run: update_wall,
    },
    Command {
        name: "opening.create",
        description: "Cut an arched or square opening (or a row) through a wall. Openings belong \
            to the wall and are addressed by wall id and slot. For a framed window or door use \
            fixture.create.",
        params: opening_params!(Param::required("wall", Type::Id, "Wall")),
        access: Access::Edit,
        run: create_opening,
    },
    Command {
        name: "opening.update",
        description: "Change one opening of a wall.",
        params: opening_params!(
            Param::required("wall", Type::Id, "Wall"),
            Param::required("slot", Type::Int(0, 7), "Slot, from object.get")
        ),
        access: Access::Edit,
        run: update_opening,
    },
    Command {
        name: "opening.delete",
        description: "Remove one opening of a wall.",
        params: &[
            Param::required("wall", Type::Id, "Wall"),
            Param::required("slot", Type::Int(0, 7), "Slot"),
        ],
        access: Access::Edit,
        run: delete_opening,
    },
    Command {
        name: "fixture.create",
        description: "Add a framed window or door to a wall.",
        params: fixture_params!(
            Param::required("wall", Type::Id, "Host wall"),
            Param::required("kind", Type::Choice(&["window", "door"]), "")
        ),
        access: Access::Edit,
        run: create_fixture,
    },
    Command {
        name: "fixture.update",
        description: "Change a window or door.",
        params: fixture_params!(Param::required("id", Type::Id, "Window or door")),
        access: Access::Edit,
        run: update_fixture,
    },
    Command {
        name: "floor.create",
        description: "Add a floor slab to a closed room or a free outline.",
        params: surface_params!(Param::optional(
            "level",
            Type::Id,
            "Default: the active level"
        )),
        access: Access::Edit,
        run: |ctx, args| create_surface(ctx, args, Kind::Floor),
    },
    Command {
        name: "floor.update",
        description: "Change a floor.",
        params: surface_params!(Param::required("id", Type::Id, "Floor")),
        access: Access::Edit,
        run: |ctx, args| update_surface(ctx, args, Kind::Floor),
    },
    Command {
        name: "ceiling.create",
        description: "Add a ceiling to a closed room or a free outline.",
        params: surface_params!(Param::optional(
            "level",
            Type::Id,
            "Default: the active level"
        )),
        access: Access::Edit,
        run: |ctx, args| create_surface(ctx, args, Kind::Ceiling),
    },
    Command {
        name: "ceiling.update",
        description: "Change a ceiling.",
        params: surface_params!(Param::required("id", Type::Id, "Ceiling")),
        access: Access::Edit,
        run: |ctx, args| update_surface(ctx, args, Kind::Ceiling),
    },
    Command {
        name: "roof.create",
        description: "Add a roof over a building outline or a free outline.",
        params: surface_params!(Param::optional(
            "level",
            Type::Id,
            "Default: the active level"
        )),
        access: Access::Edit,
        run: |ctx, args| create_surface(ctx, args, Kind::Roof),
    },
    Command {
        name: "roof.update",
        description: "Change a roof.",
        params: surface_params!(Param::required("id", Type::Id, "Roof")),
        access: Access::Edit,
        run: |ctx, args| update_surface(ctx, args, Kind::Roof),
    },
];
