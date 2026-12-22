//! The asset library, placing and re-placing imported objects, their UVs and
//! the library pieces of fences.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use bevy::camera::primitives::Aabb;
use bevy::ecs::system::SystemState;
use bevy::prelude::*;
use serde_json::{Value, json};

use super::params::WORLD;
use super::scene::{entity, made, num, typed, v3};
use super::stage::level_arg;
use super::{Access, Args, Command, Ctx, Error, Outcome, Param, Type};
use crate::history::Change;
use crate::library::{AssetChange, AssetInfo, AssetState, Instance, Library};
use crate::paths::FencePath;
use crate::placement::{Placement, PlacementMode, compute_placement};
use crate::scene::{ObjectId, ObjectIds};
use crate::uv::AutoUv;
use crate::walls::fixtures::{FixtureKind, OpeningMeta, WallFixture};
use crate::walls::{Face, Wall};

const MODES: &[&str] = &["floor", "wall", "ceiling", "surface"];
const OPENINGS: &[&str] = &["window", "door", "none"];
const LOAD_LIMIT: Duration = Duration::from_secs(120);

fn mode_of(name: &str) -> PlacementMode {
    PlacementMode::ALL[MODES.iter().position(|m| *m == name).unwrap_or(0)]
}

/// What `object.get` shows of a placed object's placement.
pub(super) fn placement_json(p: &Placement) -> Value {
    let mode = PlacementMode::ALL
        .iter()
        .position(|m| *m == p.mode)
        .unwrap_or(0);
    json!({
        "mode": MODES[mode],
        "offset": num(p.surface_offset),
        "rotation_deg": num(p.rotation_deg),
        "keep_world_up": p.keep_world_up,
        "anchor": v3(p.anchor),
        "normal": v3(p.normal),
    })
}

fn asset_json(a: &AssetInfo) -> Value {
    let mut out = json!({
        "path": a.path.display().to_string(),
        "name": a.name,
        "category": a.category,
        "tags": a.tags,
        "metres_per_unit": a.scale,
        "z_up": a.z_up,
        "units_overridden": a.overridden,
    });
    if let Some(o) = a.opening {
        out["opening"] = json!({
            "kind": OPENINGS[usize::from(o.kind == FixtureKind::Door)],
            "width": num(o.width),
            "height": num(o.height),
            "sill": num(o.sill),
            "depth": num(o.depth),
            "anchor": v3(o.anchor),
        });
    }
    match &a.state {
        AssetState::Waiting => out["status"] = "not_loaded".into(),
        AssetState::Loading => out["status"] = "loading".into(),
        AssetState::Failed(message) => {
            out["status"] = "failed".into();
            out["error"] = message.as_str().into();
        }
        AssetState::Ready {
            meshes,
            warnings,
            bounds,
        } => {
            out["status"] = "ready".into();
            out["meshes"] = (*meshes).into();
            out["warnings"] = json!(warnings);
            out["bounds"] = json!({ "min": v3(bounds.0), "max": v3(bounds.1) });
        }
    }
    out
}

fn missing() -> Error {
    Error::new("not_found", "Not in the asset library; see asset.list").param("path")
}

/// The catalog entry `path` names.
fn entry(ctx: &Ctx, args: &Args) -> Result<AssetInfo, Error> {
    let path = Path::new(args.text("path").unwrap_or_default());
    ctx.world
        .resource::<Library>()
        .info(path)
        .ok_or_else(missing)
}

fn list(ctx: &mut Ctx, args: &Args) -> Result<Outcome, Error> {
    let search = args.text("search").unwrap_or_default().to_lowercase();
    let assets: Vec<Value> = ctx
        .world
        .resource::<Library>()
        .infos()
        .iter()
        .filter(|a| {
            let text = format!("{} {} {}", a.name, a.category, a.tags).to_lowercase();
            search.split_whitespace().all(|w| text.contains(w))
        })
        .map(asset_json)
        .collect();
    Ok(json!({ "assets": assets }).into())
}

fn register(ctx: &mut Ctx, args: &Args) -> Result<Outcome, Error> {
    let path = PathBuf::from(args.text("path").unwrap_or_default());
    let known = path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| crate::library::import::extensions().any(|k| e.eq_ignore_ascii_case(k)));
    if !path.is_absolute() || !known || !path.is_file() {
        return Err(Error::new(
            "invalid_value",
            "Give the full path of an existing .glb, .gltf, .obj, .fbx, .usd, .usda, .usdc \
             or .usdz file",
        )
        .param("path"));
    }
    let mut library = ctx.world.resource_mut::<Library>();
    let added = library.add(path.clone());
    let info = library.info(&path).ok_or_else(missing)?;
    let mut out = asset_json(&info);
    out["added"] = added.into();
    Ok(out.into())
}

fn update(ctx: &mut Ctx, args: &Args) -> Result<Outcome, Error> {
    let now = entry(ctx, args)?;
    let mut change = AssetChange {
        category: args.text("category").map(str::to_owned),
        tags: args.text("tags").map(str::to_owned),
        scale: args.num("metres_per_unit"),
        z_up: args.bool("z_up"),
        auto: args.flag("auto_units"),
        opening: None,
    };
    let sizes = ["width", "height", "sill", "depth", "anchor"];
    if args.has("opening") || sizes.iter().any(|s| args.has(s)) {
        let kind = args.text("opening");
        change.opening = Some(if kind == Some("none") {
            None
        } else {
            let mut o = match (now.opening, kind) {
                (Some(o), _) => o,
                (None, Some(_)) => OpeningMeta::default(),
                (None, None) => {
                    return Err(Error::new(
                        "not_allowed",
                        "Make it a window or door (opening) first",
                    )
                    .param("opening"));
                }
            };
            if let Some(kind) = kind {
                let kind = if kind == "door" {
                    FixtureKind::Door
                } else {
                    FixtureKind::Window
                };
                if o.kind != kind && kind == FixtureKind::Door {
                    o.sill = 0.0;
                }
                o.kind = kind;
            }
            o.width = args.num("width").unwrap_or(o.width);
            o.height = args.num("height").unwrap_or(o.height);
            o.sill = args.num("sill").unwrap_or(o.sill);
            o.depth = args.num("depth").unwrap_or(o.depth);
            o.anchor = args.triple("anchor").unwrap_or(o.anchor);
            Some(o)
        });
    }
    let mut library = ctx.world.resource_mut::<Library>();
    library.change(&now.path, change);
    let info = library.info(&now.path).ok_or_else(missing)?;
    Ok(asset_json(&info).into())
}

/// Loads an asset, waiting until it is ready or has failed.
fn load(ctx: &mut Ctx, args: &Args) -> Result<Outcome, Error> {
    let path = entry(ctx, args)?.path;
    if args.flag("reload") {
        ctx.world.resource_mut::<Library>().reload(&path);
    }
    let started = Instant::now();
    let wait = move |world: &mut World| {
        let mut library = world.resource_mut::<Library>();
        let Some(info) = library.info(&path) else {
            return Some(Err(missing()));
        };
        match &info.state {
            AssetState::Ready { .. } => Some(Ok(asset_json(&info))),
            AssetState::Failed(message) => {
                Some(Err(Error::new("load_failed", message.clone()).param("path")))
            }
            _ if started.elapsed() > LOAD_LIMIT => Some(Err(Error::new(
                "timeout",
                "Still loading; check asset.list later",
            ))),
            state => {
                if matches!(state, AssetState::Waiting) {
                    library.request_load(&path);
                }
                None
            }
        }
    };
    match wait(ctx.world) {
        Some(result) => result.map(Outcome::Done),
        None => Ok(Outcome::Wait(Box::new(wait))),
    }
}

fn unregister(ctx: &mut Ctx, args: &Args) -> Result<Outcome, Error> {
    let path = entry(ctx, args)?.path;
    if args.bool("confirm") != Some(true) {
        return Err(Error::new(
            "confirmation_required",
            "Removing a library entry cannot be undone; pass confirm: true",
        )
        .param("confirm"));
    }
    ctx.world.resource_mut::<Library>().forget(&path);
    Ok(json!({ "unregistered": path.display().to_string() }).into())
}

fn place(ctx: &mut Ctx, args: &Args) -> Result<Outcome, Error> {
    let info = entry(ctx, args)?;
    let AssetState::Ready { bounds, .. } = info.state else {
        return Err(Error::new("not_ready", "Load it first with asset.load").param("path"));
    };
    let snapshots = if args.has("wall") {
        for name in [
            "point",
            "mode",
            "normal",
            "offset",
            "rotation_deg",
            "keep_world_up",
            "level",
        ] {
            if args.has(name) {
                return Err(Error::new(
                    "not_allowed",
                    "An asset set into a wall takes along and face",
                )
                .param(name));
            }
        }
        if info.opening.is_none() {
            return Err(Error::new(
                "not_allowed",
                "Only an asset marked as a window or door opening goes into a wall",
            )
            .param("wall"));
        }
        let id = args.id("wall").unwrap_or(0);
        let e = typed::<Wall>(ctx.world, id, "wall", "a wall")?;
        let wall = *ctx.world.get::<Wall>(e).unwrap();
        let along = args.num("along").ok_or_else(|| {
            Error::new("missing_param", "Give the distance along the wall").param("along")
        })?;
        let along = along.clamp(0.05, (wall.length() - 0.05).max(0.05));
        let front = if args.text("face") == Some("right") {
            Face::Right
        } else {
            Face::Left
        };
        ctx.label("Attach window / door");
        ctx.world.resource_scope(|world, library: Mut<Library>| {
            let mut ids = world.resource_mut::<ObjectIds>();
            library.attached(&info.path, &mut ids, ObjectId(id), wall.level, along, front)
        })
    } else {
        for name in ["along", "face"] {
            if args.has(name) {
                return Err(Error::new("not_allowed", "Only with wall").param(name));
            }
        }
        let point = args.triple("point").ok_or_else(|| {
            Error::new("missing_param", "Give the point on the surface").param("point")
        })?;
        let level = level_arg(ctx.world, args)?;
        let mode = mode_of(args.text("mode").unwrap_or("floor"));
        let normal = match args.triple("normal") {
            Some(n) if n.length() > 1e-3 => n.normalize(),
            Some(_) => {
                return Err(
                    Error::new("invalid_value", "The normal has no direction").param("normal")
                );
            }
            None => match mode {
                PlacementMode::Floor => Vec3::Y,
                PlacementMode::Ceiling => Vec3::NEG_Y,
                _ => {
                    return Err(Error::new(
                        "missing_param",
                        "Wall and surface placement need the surface's outward normal",
                    )
                    .param("normal"));
                }
            },
        };
        let offset = args.num("offset").unwrap_or(0.0);
        let rotation = args.num("rotation_deg").unwrap_or(0.0);
        let upright = args.flag("keep_world_up");
        let (aligned, normal) = compute_placement(
            mode, point, normal, offset, rotation, upright, bounds.0, bounds.1,
        );
        let placement = Placement {
            mode,
            surface_offset: offset,
            rotation_deg: rotation,
            keep_world_up: upright,
            anchor: point,
            normal,
            bounds_min: bounds.0,
            bounds_max: bounds.1,
        };
        ctx.label("Place asset");
        ctx.world.resource_scope(|world, library: Mut<Library>| {
            let mut ids = world.resource_mut::<ObjectIds>();
            library.placed(&info.path, &mut ids, aligned, placement, level.id)
        })
    };
    let snapshots = snapshots.ok_or_else(missing)?;
    let root = snapshots.first().map_or(0, |s| s.id.0);
    ctx.apply(Change::Create(snapshots));
    let e = entity(ctx.world, root, "path")?;
    Ok(made(ctx.world, e))
}

fn placement_of(ctx: &mut Ctx, id: u64, param: &str) -> Result<(Entity, Placement), Error> {
    let e = entity(ctx.world, id, param)?;
    let placement = ctx.world.get::<Placement>(e).copied().ok_or_else(|| {
        Error::new(
            "wrong_type",
            format!("Object {id} has no placement to adjust"),
        )
        .param(param)
    })?;
    Ok((e, placement))
}

fn move_to(ctx: &mut Ctx, id: u64, e: Entity, after: Placement) {
    let before = ctx.world.get::<Transform>(e).copied().unwrap_or_default();
    let old = ctx.world.get::<Placement>(e).copied();
    let aligned = after.aligned_transform(before.scale);
    if aligned != before || old != Some(after) {
        ctx.apply(Change::Transform {
            id: ObjectId(id),
            before,
            after: aligned,
        });
        ctx.apply(Change::Placement {
            id: ObjectId(id),
            before: old,
            after: Some(after),
        });
    }
}

fn set_placement(p: &mut Placement, args: &Args) {
    if let Some(mode) = args.text("mode") {
        p.mode = mode_of(mode);
    }
    p.surface_offset = args.num("offset").unwrap_or(p.surface_offset);
    p.rotation_deg = args.num("rotation_deg").unwrap_or(p.rotation_deg);
    p.keep_world_up = args.bool("keep_world_up").unwrap_or(p.keep_world_up);
}

fn update_placement(ctx: &mut Ctx, args: &Args) -> Result<Outcome, Error> {
    ctx.label("Adjust placement");
    let mut objects = Vec::new();
    for id in args.ids("ids") {
        let (e, mut placement) = placement_of(ctx, id, "ids")?;
        set_placement(&mut placement, args);
        move_to(ctx, id, e, placement);
        objects.push(e);
    }
    let objects: Vec<Value> = objects
        .into_iter()
        .map(|e| super::scene::describe(ctx.world, e))
        .collect();
    Ok(json!({ "objects": objects }).into())
}

/// The box of an object and what is inside it, in its own space.
fn local_bounds(world: &mut World, e: Entity) -> (Vec3, Vec3) {
    let global = GlobalTransform::from(super::scene::world_transform(world, e));
    let mut state = SystemState::<(Query<&Children>, Query<(&Aabb, &GlobalTransform)>)>::new(world);
    let (children, bounds) = state.get(world).expect("plain queries");
    crate::placement::subtree_local_bounds(e, global, &children, &bounds)
}

fn place_object(ctx: &mut Ctx, args: &Args) -> Result<Outcome, Error> {
    let id = args.id("id").unwrap_or(0);
    let e = entity(ctx.world, id, "id")?;
    let fixed = ctx.world.get::<Wall>(e).is_some()
        || ctx.world.get::<crate::surfaces::Surface>(e).is_some()
        || ctx.world.get::<WallFixture>(e).is_some()
        || ctx.world.get::<FencePath>(e).is_some()
        || super::scene::kind_of(ctx.world, e) == "ground";
    if fixed {
        return Err(Error::new(
            "not_allowed",
            "Walls, surfaces, fixtures, fences and the ground are not placed this way",
        )
        .param("id"));
    }
    let point = args.triple("point").unwrap_or_default();
    let mut placement = match ctx.world.get::<Placement>(e).copied() {
        Some(p) => p,
        None => {
            let (bounds_min, bounds_max) = local_bounds(ctx.world, e);
            Placement {
                mode: PlacementMode::Floor,
                surface_offset: 0.0,
                rotation_deg: 0.0,
                keep_world_up: false,
                anchor: point,
                normal: Vec3::Y,
                bounds_min,
                bounds_max,
            }
        }
    };
    set_placement(&mut placement, args);
    let normal = match args.triple("normal") {
        Some(n) if n.length() > 1e-3 => n.normalize(),
        Some(_) => {
            return Err(Error::new("invalid_value", "The normal has no direction").param("normal"));
        }
        None => match placement.mode {
            PlacementMode::Floor => Vec3::Y,
            PlacementMode::Ceiling => Vec3::NEG_Y,
            _ => {
                return Err(Error::new(
                    "missing_param",
                    "Wall and surface placement need the surface's outward normal",
                )
                .param("normal"));
            }
        },
    };
    let (_, normal) = compute_placement(
        placement.mode,
        point,
        normal,
        placement.surface_offset,
        placement.rotation_deg,
        placement.keep_world_up,
        placement.bounds_min,
        placement.bounds_max,
    );
    placement.anchor = point;
    placement.normal = normal;
    ctx.label("Place object");
    move_to(ctx, id, e, placement);
    Ok(made(ctx.world, e))
}

fn set_uv(ctx: &mut Ctx, args: &Args) -> Result<Outcome, Error> {
    let auto = args.bool("auto").unwrap_or(false);
    ctx.label(if auto {
        "Regenerate UVs"
    } else {
        "Restore imported UVs"
    });
    let mut objects = Vec::new();
    for id in args.ids("ids") {
        let e = typed::<Instance>(ctx.world, id, "ids", "an imported asset")?;
        let before = ctx.world.get::<AutoUv>(e).copied().unwrap_or_default();
        let after = AutoUv(auto);
        if before != after {
            ctx.apply(Change::AutoUv {
                id: ObjectId(id),
                before,
                after,
            });
        }
        objects.push(id);
    }
    Ok(json!({ "ids": objects, "auto": auto }).into())
}

fn set_pieces(ctx: &mut Ctx, args: &Args) -> Result<Outcome, Error> {
    let id = args.id("id").unwrap_or(0);
    let e = typed::<FencePath>(ctx.world, id, "id", "a fence or railing")?;
    let before = ctx.world.get::<FencePath>(e).unwrap().clone();
    let mut after = before.clone();
    let slots = [
        ("post", &mut after.assets.post),
        ("panel", &mut after.assets.panel),
        ("corner", &mut after.assets.corner),
        ("end", &mut after.assets.end),
    ];
    let mut wanted = Vec::new();
    for (name, slot) in slots {
        let Some(text) = args.text(name) else {
            continue;
        };
        *slot = if text.is_empty() {
            None
        } else {
            let path = PathBuf::from(text);
            if ctx.world.resource::<Library>().info(&path).is_none() {
                return Err(missing().param(name));
            }
            wanted.push(path.clone());
            Some(path)
        };
    }
    if !["post", "panel", "corner", "end"]
        .iter()
        .any(|n| args.has(n))
    {
        return Err(Error::new("missing_param", "Give a piece to set or clear").param("post"));
    }
    ctx.label("Edit fence pieces");
    if after != before {
        ctx.apply(Change::FencePath {
            id: ObjectId(id),
            before,
            after,
        });
        let mut library = ctx.world.resource_mut::<Library>();
        for path in wanted {
            library.request_load(&path);
        }
    }
    Ok(made(ctx.world, e))
}

const PATH: Param = Param::required("path", Type::Text, "Asset file, as asset.list gives it");
const MODE: Param = Param::optional("mode", Type::Choice(MODES), "Placement mode");
const OFFSET: Param = Param::optional(
    "offset",
    Type::Num(-5.0, 5.0),
    "Metres out from the surface",
);
const ROTATION: Param = Param::optional(
    "rotation_deg",
    Type::Num(-360.0, 360.0),
    "About the surface normal",
);
const UPRIGHT: Param = Param::optional("keep_world_up", Type::Bool, "Surface mode: stay upright");
const NORMAL: Param = Param::optional(
    "normal",
    Type::Triple(-1.0, 1.0),
    "Outward surface normal; floor and ceiling have their own",
);

pub(super) const COMMANDS: &[Command] = &[
    Command {
        name: "asset.list",
        description: "The asset library (shared by all projects).",
        params: &[Param::optional(
            "search",
            Type::Text,
            "Words in name, category or tags",
        )],
        access: Access::Read,
        run: list,
    },
    Command {
        name: "asset.register",
        description: "Add a GLB, glTF, OBJ, FBX or USD file to the library. Not on the undo stack.",
        params: &[Param::required("path", Type::Text, "Full path of the file")],
        access: Access::Session,
        run: register,
    },
    Command {
        name: "asset.update",
        description: "Change a library entry's properties. Not on the undo stack.",
        params: &[
            PATH,
            Param::optional("category", Type::Text, ""),
            Param::optional("tags", Type::Text, ""),
            Param::optional("metres_per_unit", Type::Num(0.000001, 1000.0), ""),
            Param::optional("z_up", Type::Bool, ""),
            Param::optional(
                "auto_units",
                Type::Bool,
                "Go back to the file's own units and axis",
            ),
            Param::optional(
                "opening",
                Type::Choice(OPENINGS),
                "Treat it as a window or door set into walls",
            ),
            Param::optional("width", Type::Num(0.2, 20.0), "Opening width"),
            Param::optional("height", Type::Num(0.2, 20.0), "Opening height"),
            Param::optional("sill", Type::Num(0.0, 20.0), ""),
            Param::optional("depth", Type::Num(0.0, 2.0), "0 matches the wall"),
            Param::optional("anchor", Type::Triple(-5.0, 5.0), "Along, up, outward"),
        ],
        access: Access::Session,
        run: update,
    },
    Command {
        name: "asset.load",
        description: "Load a library entry and wait until it can be placed.",
        params: &[
            PATH,
            Param::optional("reload", Type::Bool, "Read the file again"),
        ],
        access: Access::Session,
        run: load,
    },
    Command {
        name: "asset.unregister",
        description: "Remove a library entry; the file and placed copies stay. Cannot be undone.",
        params: &[PATH, Param::optional("confirm", Type::Bool, "Must be true")],
        access: Access::Session,
        run: unregister,
    },
    Command {
        name: "asset.place",
        description: "Place a loaded asset on a surface point (point, mode, normal), or set a \
            window or door asset into a wall (wall, along, face).",
        params: &[
            PATH,
            Param::optional(
                "point",
                Type::Triple(-WORLD, WORLD),
                "World point [x, y, z]",
            ),
            MODE,
            NORMAL,
            OFFSET,
            ROTATION,
            UPRIGHT,
            Param::optional("level", Type::Id, "Default: the active level"),
            Param::optional("wall", Type::Id, "Wall for a window or door asset"),
            Param::optional(
                "along",
                Type::Num(0.0, WORLD),
                "Metres from the wall's start",
            ),
            Param::optional(
                "face",
                Type::Choice(&["left", "right"]),
                "Default left (exterior)",
            ),
        ],
        access: Access::Edit,
        run: place,
    },
    Command {
        name: "placement.update",
        description: "Change the mode, offset or rotation of placed objects.",
        params: &[
            Param::required("ids", Type::Ids, "Placed objects"),
            MODE,
            OFFSET,
            ROTATION,
            UPRIGHT,
        ],
        access: Access::Edit,
        run: update_placement,
    },
    Command {
        name: "placement.place",
        description: "Move an object onto a surface point in a placement mode (to duplicate in \
            a mode, object.duplicate first).",
        params: &[
            Param::required("id", Type::Id, "Object"),
            Param::required(
                "point",
                Type::Triple(-WORLD, WORLD),
                "World point [x, y, z]",
            ),
            NORMAL,
            MODE,
            OFFSET,
            ROTATION,
            UPRIGHT,
        ],
        access: Access::Edit,
        run: place_object,
    },
    Command {
        name: "asset.set_uv",
        description: "Regenerate an imported asset's UVs, or restore the imported ones.",
        params: &[
            Param::required("ids", Type::Ids, "Imported assets"),
            Param::required("auto", Type::Bool, "True regenerates"),
        ],
        access: Access::Edit,
        run: set_uv,
    },
    Command {
        name: "fence.set_pieces",
        description: "Use library assets as the modular pieces of a fence or railing. An empty \
            string clears a piece.",
        params: &[
            Param::required("id", Type::Id, "Fence or railing"),
            Param::optional("post", Type::Text, "Asset path"),
            Param::optional("panel", Type::Text, "Asset path"),
            Param::optional("corner", Type::Text, "Asset path"),
            Param::optional("end", Type::Text, "Asset path"),
        ],
        access: Access::Edit,
        run: set_pieces,
    },
];
