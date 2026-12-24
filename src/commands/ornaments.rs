//! Ornaments: parts with settings of their own, as the asset library has
//! them. Everything here goes by the parts' own tables, so a new kind
//! or setting needs no change.

use bevy::prelude::*;
use serde_json::{Map, Value, json};

use super::params::WORLD;
use super::scene::{entity, made, num, typed};
use super::stage::level_arg;
use super::{Access, Args, Command, Ctx, Error, Outcome, Param, Type};
use crate::history::{Change, ObjectSnapshot};
use crate::mass::Mass;
use crate::ornament::{Kind, Ornament, OrnamentKind};
use crate::scene::{ObjectId, ObjectIds};

fn kind_of(name: &str) -> Result<OrnamentKind, Error> {
    OrnamentKind::ALL
        .into_iter()
        .find(|k| k.key().eq_ignore_ascii_case(name))
        .ok_or_else(|| {
            let keys: Vec<String> = OrnamentKind::ALL
                .iter()
                .map(|k| k.key().to_lowercase())
                .collect();
            Error::new("invalid_value", format!("There is no ornament kind {name}"))
                .param("kind")
                .allowed(json!(keys))
        })
}

fn setting_json(kind: Kind, value: f32) -> Value {
    match kind {
        Kind::Switch => (value >= 0.5).into(),
        Kind::Choice(names) => names.get(value as usize).copied().into(),
        Kind::Count => (value.round() as i64).into(),
        _ => num(value),
    }
}

fn settings_json(part: &Ornament) -> Value {
    numbers_json(part.kind().params(), &part.numbers())
}

pub(super) fn numbers_json(params: &[crate::ornament::Param], numbers: &[f32]) -> Value {
    let settings: Map<String, Value> = params
        .iter()
        .zip(numbers)
        .map(|(p, v)| (p.key.to_owned(), setting_json(p.kind, *v)))
        .collect();
    settings.into()
}

/// What `object.get` shows of an ornament.
pub(super) fn ornament_json(part: &Ornament) -> Value {
    let mut out = json!({
        "kind": part.kind().key().to_lowercase(),
        "settings": settings_json(part),
    });
    if let Some(name) = part.second() {
        out["second_material"] = name.into();
    }
    out
}

fn set_settings(part: &mut Ornament, args: &Args) -> Result<(), Error> {
    let Some(settings) = args.object("settings") else {
        return Ok(());
    };
    let mut numbers = part.numbers();
    read_settings(part.kind().params(), &mut numbers, settings)?;
    *part = Ornament::from_numbers(part.kind(), &numbers);
    Ok(())
}

/// Puts named settings among the `numbers` of a part.
pub(super) fn read_settings(
    params: &[crate::ornament::Param],
    numbers: &mut [f32],
    settings: &Map<String, Value>,
) -> Result<(), Error> {
    for (key, value) in settings {
        let name = format!("settings.{key}");
        let Some(i) = params.iter().position(|p| p.key == key) else {
            let keys: Vec<&str> = params.iter().map(|p| p.key).collect();
            return Err(Error::new("unknown_param", format!("No setting {key}"))
                .param(name)
                .allowed(json!(keys)));
        };
        let p = &params[i];
        let bad = |wanted: String| {
            Error::new("invalid_value", format!("{key} must be {wanted}")).param(name.clone())
        };
        let number = match p.kind {
            Kind::Switch => f32::from(u8::from(
                value.as_bool().ok_or_else(|| bad("a boolean".into()))?,
            )),
            Kind::Choice(names) => value
                .as_str()
                .and_then(|v| names.iter().position(|n| n.eq_ignore_ascii_case(v)))
                .ok_or_else(|| bad(format!("one of {}", names.join(", "))))?
                as f32,
            _ => {
                let range = || bad(format!("a number from {} to {}", p.min, p.max));
                let v = value.as_f64().ok_or_else(range)? as f32;
                if !(p.min..=p.max).contains(&v) || (p.kind == Kind::Count && v.fract() != 0.0) {
                    return Err(range());
                }
                v
            }
        };
        numbers[i] = number;
    }
    Ok(())
}

fn create(ctx: &mut Ctx, args: &Args) -> Result<Outcome, Error> {
    let kind = kind_of(args.text("kind").unwrap_or_default())?;
    let level = level_arg(ctx.world, args)?;
    let at = args.pair("at").unwrap_or_default();
    let mut part = kind.part();
    let (mut foot, mut turn) = (at, 0.0);
    if let Some(to) = args.pair("to") {
        // As a drag with the tool: it sets size and direction.
        let (from, angle, drawn) = part.drawn(at, to, false);
        (foot, turn, part) = (from, angle, drawn);
    }
    if let Some(degrees) = args.num("rotation_deg") {
        turn = degrees.to_radians();
    }
    set_settings(&mut part, args)?;
    let mass = part.build(level.id);
    let lift = args.num("lift").unwrap_or_else(|| kind.lift());
    let (materials, added) = ctx
        .world
        .resource_mut::<crate::materials::MaterialLibrary>()
        .noting(|lib| crate::ornament::place::materials(kind, lib));
    added.into_iter().for_each(|c| ctx.applied(c));
    let id = ctx.world.resource_mut::<ObjectIds>().next();
    ctx.label(format!("Draw {}", kind.label().to_lowercase()));
    ctx.apply(Change::Create(vec![ObjectSnapshot {
        id,
        name: Some(Name::new(format!("{} {}", kind.label(), id.0))),
        transform: Transform::from_xyz(foot.x, level.elevation + lift, foot.y)
            .with_rotation(Quat::from_rotation_y(turn)),
        mass: Some(mass),
        materials: Some(materials),
        ..default()
    }]));
    let e = entity(ctx.world, id.0, "id")?;
    Ok(made(ctx.world, e))
}

fn update(ctx: &mut Ctx, args: &Args) -> Result<Outcome, Error> {
    let id = args.id("id").unwrap_or(0);
    let e = typed::<Mass>(ctx.world, id, "id", "a mass")?;
    let before = ctx.world.get::<Mass>(e).unwrap().clone();
    let mut part = before.ornament.ok_or_else(|| {
        Error::new(
            "wrong_type",
            format!("Object {id} has no ornament settings (a face edit lets go of them)"),
        )
        .param("id")
    })?;
    if !args.has("settings") {
        return Err(Error::new("missing_param", "Give settings").param("settings"));
    }
    set_settings(&mut part, args)?;
    ctx.label("Edit ornament");
    if before.ornament != Some(part) {
        let after = part.build(before.level);
        ctx.apply(Change::Mass {
            id: ObjectId(id),
            before,
            after,
        });
    }
    Ok(made(ctx.world, e))
}

fn kinds(_: &mut Ctx, _: &Args) -> Result<Outcome, Error> {
    let kinds: Vec<Value> = OrnamentKind::ALL
        .into_iter()
        .map(|kind| {
            let part = kind.part();
            let settings: Vec<Value> = kind
                .params()
                .iter()
                .zip(part.numbers())
                .map(|(p, default)| {
                    let mut out = json!({
                        "key": p.key,
                        "label": p.label,
                        "hint": p.hint,
                        "default": setting_json(p.kind, default),
                    });
                    match p.kind {
                        Kind::Switch => out["type"] = "boolean".into(),
                        Kind::Choice(names) => {
                            out["type"] = "choice".into();
                            out["choices"] = json!(names);
                        }
                        _ => {
                            out["type"] = match p.kind {
                                Kind::Metres => "metres",
                                Kind::Degrees => "degrees",
                                Kind::Count => "integer",
                                _ => "number",
                            }
                            .into();
                            out["min"] = num(p.min);
                            out["max"] = num(p.max);
                        }
                    }
                    out
                })
                .collect();
            json!({
                "kind": kind.key().to_lowercase(),
                "label": kind.label(),
                "lift": num(kind.lift()),
                "settings": settings,
            })
        })
        .collect();
    Ok(json!({ "kinds": kinds }).into())
}

pub(super) const COMMANDS: &[Command] = &[
    Command {
        name: "ornament.kinds",
        description: "The ornament kinds and each one's settings with ranges and defaults.",
        params: &[],
        access: Access::Read,
        run: kinds,
    },
    Command {
        name: "ornament.create",
        description: "Place an ornament (see ornament.kinds). Its second \
            material, where it has one, is material.assign slot secondary.",
        params: &[
            Param::required("kind", Type::Text, "From ornament.kinds"),
            Param::required(
                "at",
                Type::Pair(-WORLD, WORLD),
                "Plan point [x, z] of its origin",
            ),
            Param::optional(
                "to",
                Type::Pair(-WORLD, WORLD),
                "Drag end: sizes and turns it as drawing from at to here does",
            ),
            Param::optional("rotation_deg", Type::Num(-360.0, 360.0), "About +Y"),
            Param::optional(
                "lift",
                Type::Num(-100.0, 200.0),
                "Height above the level; the default suits the kind",
            ),
            Param::optional("level", Type::Id, "Default: the active level"),
            Param::optional(
                "settings",
                Type::Settings,
                "By key; the rest keep their defaults",
            ),
        ],
        access: Access::Edit,
        run: create,
    },
    Command {
        name: "ornament.update",
        description: "Change an ornament's settings; the solid is rebuilt. Move or turn it with \
            object.transform.",
        params: &[
            Param::required("id", Type::Id, "Ornament"),
            Param::required("settings", Type::Settings, "By key; the rest are kept"),
        ],
        access: Access::Edit,
        run: update,
    },
];
