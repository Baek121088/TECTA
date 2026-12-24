//! Lights, cameras, materials and levels.

use std::path::PathBuf;

use bevy::ecs::system::SystemState;
use bevy::prelude::*;
use serde_json::{Value, json};

use super::params::{WORLD, round};
use super::scene::{all, entity, made, num, typed, v2};
use super::{Access, Args, Command, Ctx, Error, Outcome, Param, Type};
use crate::cameras::{
    CameraAspect, MAX_FAR_CLIP, MAX_NEAR_CLIP, MIN_CLIP_SPAN, MIN_NEAR_CLIP, SceneCamera,
    SensorPreset,
};
use crate::history::{self, Change, ObjectSnapshot};
use crate::levels::{self, Level, Levels};
use crate::lighting::{ColorSource, IntensityUnit, LightKind, SceneLight};
use crate::materials::{
    AlphaSetting, MaterialId, MaterialLibrary, MaterialSlots, PbrMaterial, SlotAssignment,
    SurfaceSlot,
};
use crate::ornament::joinery::{STUFF, Stuff};
use crate::paint;
use crate::scene::{ObjectId, ObjectIds};
use crate::walls::fixtures::WallFixture;

// -------------------------------------------------------------- levels

pub(super) fn level(world: &World, id: u64, param: &str) -> Result<Level, Error> {
    let levels = world.resource::<Levels>();
    levels
        .rows
        .iter()
        .find(|r| r.id == id)
        .cloned()
        .ok_or_else(|| {
            let ids: Vec<u64> = levels.rows.iter().map(|r| r.id).collect();
            Error::new("not_found", format!("There is no level {id}"))
                .param(param)
                .allowed(json!(ids))
        })
}

/// The level named by `level`, or the active one.
pub(super) fn level_arg(world: &World, args: &Args) -> Result<Level, Error> {
    let id = args
        .id("level")
        .unwrap_or_else(|| world.resource::<Levels>().active);
    level(world, id, "level")
}

pub(super) fn levels_json(levels: &Levels) -> Value {
    let rows: Vec<Value> = levels
        .stack()
        .into_iter()
        .map(|r| {
            json!({
                "id": r.id,
                "label": levels.label(r.id),
                "name": r.name,
                "elevation": num(r.elevation),
                "height": num(r.height),
                "visible": r.visible,
                "active": r.id == levels.active,
            })
        })
        .collect();
    json!({
        "active": levels.active,
        "isolate": levels.isolate,
        "show_above": levels.show_above,
        "rows": rows,
    })
}

/// Makes `levels` the level list, carrying the change from `before` (whose
/// active level is the one being edited) into the level's contents, as the
/// level panel does. `active` is restored in both directions of the step.
fn settle(
    ctx: &mut Ctx,
    before: Levels,
    mut after: Levels,
    duplicate: bool,
    delete: bool,
    active: (u64, u64),
) {
    let mut state =
        SystemState::<(Commands, Query<history::SnapshotItem>, ResMut<ObjectIds>)>::new(ctx.world);
    let mut changes = {
        let Ok((mut commands, objects, mut ids)) = state.get_mut(ctx.world) else {
            return;
        };
        levels::settle(
            &mut commands,
            &objects,
            &mut ids,
            &before,
            &mut after,
            duplicate,
            delete,
        )
    };
    state.apply(ctx.world);
    after.active = active.1;
    if let Some(Change::Levels {
        before: from,
        after: to,
    }) = changes.first_mut()
    {
        from.active = active.0;
        to.active = active.1;
    }
    ctx.world.insert_resource(after);
    ctx.label("Building level");
    for change in changes {
        ctx.applied(change);
    }
}

fn levels_result(ctx: &Ctx) -> Outcome {
    levels_json(ctx.world.resource::<Levels>()).into()
}

fn set_active(ctx: &mut Ctx, args: &Args) -> Result<Outcome, Error> {
    let id = level(ctx.world, args.id("id").unwrap_or(0), "id")?.id;
    let before = ctx.world.resource::<Levels>().clone();
    let mut after = before.clone();
    after.active = id;
    if let Some(row) = after.rows.iter_mut().find(|r| r.id == id) {
        row.visible = true;
    }
    if after != before {
        ctx.label("Building level");
        ctx.apply(Change::Levels { before, after });
    }
    Ok(levels_result(ctx))
}

fn view_levels(ctx: &mut Ctx, args: &Args) -> Result<Outcome, Error> {
    let before = ctx.world.resource::<Levels>().clone();
    let mut after = before.clone();
    after.isolate = args.bool("isolate").unwrap_or(after.isolate);
    after.show_above = args.bool("show_above").unwrap_or(after.show_above);
    if after != before {
        ctx.label("Building level");
        ctx.apply(Change::Levels { before, after });
    }
    Ok(levels_result(ctx))
}

fn name_arg(args: &Args) -> Result<Option<String>, Error> {
    match args.text("name") {
        Some(name) if name.trim().is_empty() || name.len() > 200 => {
            Err(Error::new("out_of_range", "A name has 1 to 200 characters").param("name"))
        }
        name => Ok(name.map(str::to_owned)),
    }
}

fn set_row(row: &mut Level, args: &Args) -> Result<(), Error> {
    if let Some(name) = name_arg(args)? {
        row.name = name;
    }
    row.elevation = args.num("elevation").unwrap_or(row.elevation);
    row.height = args.num("height").unwrap_or(row.height);
    row.visible = args.bool("visible").unwrap_or(row.visible);
    Ok(())
}

fn update_level(ctx: &mut Ctx, args: &Args) -> Result<Outcome, Error> {
    let id = level(ctx.world, args.id("id").unwrap_or(0), "id")?.id;
    let mut before = ctx.world.resource::<Levels>().clone();
    let active = before.active;
    before.active = id;
    let mut after = before.clone();
    set_row(after.rows.iter_mut().find(|r| r.id == id).unwrap(), args)?;
    if args.bool("move_above") == Some(true) {
        after.lift_above(&before, id);
    }
    if after != before {
        settle(ctx, before, after, false, false, (active, active));
    }
    Ok(levels_result(ctx))
}

fn create_level(ctx: &mut Ctx, args: &Args) -> Result<Outcome, Error> {
    let mut before = ctx.world.resource::<Levels>().clone();
    let active = before.active;
    let copy = match args.id("copy_of") {
        Some(id) => Some(level(ctx.world, id, "copy_of")?),
        None => None,
    };
    if let Some(copy) = &copy {
        before.active = copy.id;
    }
    let old = before.current().clone();
    let id = ctx.world.resource_mut::<ObjectIds>().next().0;
    let mut row = Level {
        id,
        name: if copy.is_some() {
            format!("{} copy", old.name)
        } else {
            format!("Level {}", before.rows.len() + 1)
        },
        elevation: before
            .rows
            .iter()
            .map(|r| r.elevation + r.height)
            .fold(f32::NEG_INFINITY, f32::max),
        height: old.height,
        visible: true,
    };
    set_row(&mut row, args)?;
    let mut after = before.clone();
    after.rows.push(row);
    after.active = id;
    settle(ctx, before, after, copy.is_some(), false, (active, id));
    let mut out = levels_json(ctx.world.resource::<Levels>());
    out["id"] = id.into();
    Ok(out.into())
}

fn delete_level(ctx: &mut Ctx, args: &Args) -> Result<Outcome, Error> {
    let id = level(ctx.world, args.id("id").unwrap_or(0), "id")?.id;
    let mut before = ctx.world.resource::<Levels>().clone();
    if before.rows.len() < 2 {
        return Err(Error::new("not_allowed", "The last level cannot be deleted").param("id"));
    }
    let active = before.active;
    before.active = id;
    let mut after = before.clone();
    after.rows.retain(|r| r.id != id);
    let next = if active == id {
        after.rows[0].id
    } else {
        active
    };
    after.active = next;
    settle(ctx, before, after, false, true, (active, next));
    Ok(levels_result(ctx))
}

// -------------------------------------------------------------- lights

const LIGHT_KINDS: &[&str] = &["point", "spot", "area"];
const UNITS: &[&str] = &["lumens", "candela", "watts_led", "watts_incandescent"];

pub(super) fn light_json(l: &SceneLight) -> Value {
    let unit = IntensityUnit::ALL
        .iter()
        .position(|u| *u == l.unit)
        .unwrap_or(0);
    json!({
        "kind": l.kind.short_label().to_lowercase(),
        "enabled": l.enabled,
        "temperature": if l.color_source == ColorSource::Temperature {
            num(l.temperature_k)
        } else {
            Value::Null
        },
        "color": if l.color_source == ColorSource::Custom {
            json!(l.color_srgb.map(round))
        } else {
            Value::Null
        },
        "unit": UNITS[unit],
        "intensity": num(l.unit.display_from_lumens(l.intensity_lumens)),
        "lumens": num(l.intensity_lumens),
        "range": num(l.range),
        "radius": num(l.radius),
        "inner_angle": num(l.inner_angle_deg),
        "outer_angle": num(l.outer_angle_deg),
        "width": num(l.width),
        "height": num(l.height),
        "shadows": l.shadows,
    })
}

macro_rules! light_params {
    ($($first:expr),*) => {
        &[
            $($first,)*
            Param::optional("position", Type::Triple(-WORLD, WORLD), "[x, y, z]"),
            Param::optional("look_at", Type::Triple(-WORLD, WORLD), "Point a spot or area light faces"),
            Param::optional("enabled", Type::Bool, ""),
            Param::optional("temperature", Type::Num(1000.0, 20000.0), "Kelvin"),
            Param::optional("color", Type::Triple(0.0, 1.0), "Custom sRGB, instead of temperature"),
            Param::optional("unit", Type::Choice(UNITS), "Unit of intensity (default lumens)"),
            Param::optional("intensity", Type::Num(0.0, 10_000_000.0), "In unit"),
            Param::optional("range", Type::Num(0.1, 200.0), ""),
            Param::optional("radius", Type::Num(0.0, 2.0), "Source size"),
            Param::optional("inner_angle", Type::Num(0.0, 89.0), "Spot, degrees"),
            Param::optional("outer_angle", Type::Num(1.0, 89.0), "Spot, degrees"),
            Param::optional("width", Type::Num(0.05, 20.0), "Area"),
            Param::optional("height", Type::Num(0.05, 20.0), "Area"),
            Param::optional("shadows", Type::Bool, ""),
        ]
    };
}

fn set_light(mut l: SceneLight, args: &Args) -> Result<SceneLight, Error> {
    l.enabled = args.bool("enabled").unwrap_or(l.enabled);
    if args.has("temperature") && args.has("color") {
        return Err(Error::new("invalid_param", "Give temperature or color").param("color"));
    }
    if let Some(k) = args.num("temperature") {
        l.temperature_k = k;
        l.color_source = ColorSource::Temperature;
    }
    if let Some(c) = args.triple("color") {
        l.color_srgb = c.to_array();
        l.color_source = ColorSource::Custom;
    }
    if let Some(unit) = args.text("unit") {
        l.unit = IntensityUnit::ALL[UNITS.iter().position(|u| *u == unit).unwrap_or(0)];
    }
    if let Some(v) = args.num("intensity") {
        l.intensity_lumens = l.unit.to_lumens(v);
    }
    l.range = args.num("range").unwrap_or(l.range);
    l.radius = args.num("radius").unwrap_or(l.radius);
    l.outer_angle_deg = args.num("outer_angle").unwrap_or(l.outer_angle_deg);
    l.inner_angle_deg = args.num("inner_angle").unwrap_or(l.inner_angle_deg);
    if l.inner_angle_deg > l.outer_angle_deg {
        if args.has("inner_angle") {
            return Err(
                Error::new("out_of_range", "The inner angle is inside the outer one")
                    .param("inner_angle")
                    .allowed(json!({ "min": 0, "max": round(l.outer_angle_deg) })),
            );
        }
        l.inner_angle_deg = l.outer_angle_deg;
    }
    l.width = args.num("width").unwrap_or(l.width);
    l.height = args.num("height").unwrap_or(l.height);
    l.shadows = args.bool("shadows").unwrap_or(l.shadows);
    Ok(l)
}

/// `from` moved to `position` and turned to `look_at`, when given.
fn aim(from: Transform, args: &Args) -> Result<Transform, Error> {
    let mut to = from;
    to.translation = args.triple("position").unwrap_or(to.translation);
    if let Some(target) = args.triple("look_at") {
        let way = target - to.translation;
        if way.length() < 1e-3 {
            return Err(
                Error::new("invalid_geometry", "look_at is the position itself").param("look_at"),
            );
        }
        let up = if way.normalize().y.abs() > 0.999 {
            Vec3::Z
        } else {
            Vec3::Y
        };
        to.look_at(target, up);
    }
    Ok(to)
}

fn create_light(ctx: &mut Ctx, args: &Args) -> Result<Outcome, Error> {
    let kind = LightKind::ALL[LIGHT_KINDS
        .iter()
        .position(|k| Some(*k) == args.text("kind"))
        .unwrap_or(0)];
    let light = set_light(SceneLight::of_kind(kind), args)?;
    let floor = ctx.world.resource::<Levels>().current().elevation;
    let mut transform = Transform::from_xyz(0.0, floor + 2.6, 0.0);
    if kind != LightKind::Point {
        transform.look_to(Vec3::NEG_Y, Vec3::Z);
    }
    let transform = aim(transform, args)?;
    let mut query = ctx.world.query::<&SceneLight>();
    let count = query.iter(ctx.world).count() + 1;
    let name = format!("{} {count}", kind.label());
    let id = ctx.world.resource_mut::<ObjectIds>().next();
    ctx.label(format!("Add {name}"));
    ctx.apply(Change::Create(vec![ObjectSnapshot {
        id,
        name: Some(Name::new(name)),
        transform,
        light: Some(light),
        ..default()
    }]));
    let e = entity(ctx.world, id.0, "id")?;
    Ok(made(ctx.world, e))
}

fn moved(ctx: &mut Ctx, e: Entity, id: ObjectId, args: &Args) -> Result<(), Error> {
    let before = *ctx.world.get::<Transform>(e).unwrap();
    let after = aim(before, args)?;
    if after != before {
        ctx.apply(Change::Transform { id, before, after });
    }
    Ok(())
}

fn update_light(ctx: &mut Ctx, args: &Args) -> Result<Outcome, Error> {
    let id = args.id("id").unwrap_or(0);
    let e = typed::<SceneLight>(ctx.world, id, "id", "a light")?;
    let before = *ctx.world.get::<SceneLight>(e).unwrap();
    let after = set_light(before, args)?;
    ctx.label("Edit light");
    moved(ctx, e, ObjectId(id), args)?;
    if after != before {
        ctx.apply(Change::Light {
            id: ObjectId(id),
            before,
            after,
        });
    }
    Ok(made(ctx.world, e))
}

// ------------------------------------------------------------- cameras

const SENSORS: &[&str] = &[
    "full_frame",
    "super35",
    "aps_c",
    "micro_four_thirds",
    "medium_format",
    "custom",
];
const ASPECTS: &[&str] = &[
    "viewport", "16:9", "2.39:1", "1.85:1", "4:3", "1:1", "4:5", "sensor",
];

pub(super) fn camera_json(c: &SceneCamera) -> Value {
    let sensor = SensorPreset::ALL
        .iter()
        .position(|p| *p == c.sensor_preset)
        .unwrap_or(0);
    let aspect = match CameraAspect::PRESETS.iter().position(|a| *a == c.aspect) {
        Some(i) => json!(ASPECTS[i]),
        None => json!(c.frame_aspect_ratio().map(round)),
    };
    json!({
        "sensor": SENSORS[sensor],
        "sensor_width": num(c.sensor_width_mm),
        "sensor_height": num(c.sensor_height_mm),
        "focal_length": num(c.focal_length_mm),
        "vfov": num(c.vertical_fov_deg()),
        "aspect": aspect,
        "near": num(c.near),
        "far": num(c.far),
        "depth_of_field": c.depth_of_field,
        "focus_distance": num(c.focus_distance),
        "aperture": num(c.aperture_f_stops),
        "guides": {
            "thirds": c.guides.rule_of_thirds,
            "golden_ratio": c.guides.golden_ratio,
            "center": c.guides.center,
            "safe_areas": c.guides.safe_areas,
        },
    })
}

macro_rules! camera_params {
    ($($first:expr),*) => {
        &[
            $($first,)*
            Param::optional("position", Type::Triple(-WORLD, WORLD), "[x, y, z]"),
            Param::optional("look_at", Type::Triple(-WORLD, WORLD), "Point to face"),
            Param::optional("sensor", Type::Choice(SENSORS), ""),
            Param::optional("sensor_width", Type::Num(1.0, 200.0), "mm, makes the sensor custom"),
            Param::optional("sensor_height", Type::Num(1.0, 200.0), "mm, makes the sensor custom"),
            Param::optional("focal_length", Type::Num(4.0, 500.0), "mm"),
            Param::optional("vfov", Type::Num(2.0, 150.0), "Vertical field of view, instead of focal_length"),
            Param::optional("aspect", Type::Choice(ASPECTS), ""),
            Param::optional("aspect_ratio", Type::Num(0.25, 4.0), "Width / height, instead of aspect"),
            Param::optional("near", Type::Num(MIN_NEAR_CLIP, MAX_NEAR_CLIP), ""),
            Param::optional("far", Type::Num(MIN_NEAR_CLIP, MAX_FAR_CLIP), ""),
            Param::optional("depth_of_field", Type::Bool, ""),
            Param::optional("focus_distance", Type::Num(0.1, 500.0), ""),
            Param::optional("aperture", Type::Num(0.7, 32.0), "f-stops"),
            Param::optional("thirds", Type::Bool, "Guide"),
            Param::optional("golden_ratio", Type::Bool, "Guide"),
            Param::optional("center", Type::Bool, "Guide"),
            Param::optional("safe_areas", Type::Bool, "Guide"),
        ]
    };
}

fn set_camera(mut c: SceneCamera, args: &Args) -> Result<SceneCamera, Error> {
    if let Some(sensor) = args.text("sensor") {
        c.apply_sensor_preset(
            SensorPreset::ALL[SENSORS.iter().position(|s| *s == sensor).unwrap_or(0)],
        );
    }
    if args.has("sensor_width") || args.has("sensor_height") {
        c.sensor_preset = SensorPreset::Custom;
        c.sensor_width_mm = args.num("sensor_width").unwrap_or(c.sensor_width_mm);
        c.sensor_height_mm = args.num("sensor_height").unwrap_or(c.sensor_height_mm);
    }
    if args.has("focal_length") && args.has("vfov") {
        return Err(Error::new("invalid_param", "Give focal_length or vfov").param("vfov"));
    }
    c.focal_length_mm = args.num("focal_length").unwrap_or(c.focal_length_mm);
    if let Some(vfov) = args.num("vfov") {
        c.set_vertical_fov_deg(vfov);
    }
    if args.has("aspect") && args.has("aspect_ratio") {
        return Err(Error::new("invalid_param", "Give aspect or aspect_ratio").param("aspect"));
    }
    if let Some(aspect) = args.text("aspect") {
        c.aspect = CameraAspect::PRESETS[ASPECTS.iter().position(|a| *a == aspect).unwrap_or(0)];
    }
    if let Some(ratio) = args.num("aspect_ratio") {
        c.aspect = CameraAspect::Custom(ratio);
    }
    c.near = args.num("near").unwrap_or(c.near);
    c.far = args.num("far").unwrap_or(c.far);
    if c.far < c.near + MIN_CLIP_SPAN {
        return Err(Error::new("out_of_range", "far has to be beyond near")
            .param(if args.has("far") { "far" } else { "near" })
            .allowed(json!({ "far_minus_near_min": round(MIN_CLIP_SPAN) })));
    }
    c.depth_of_field = args.bool("depth_of_field").unwrap_or(c.depth_of_field);
    c.focus_distance = args.num("focus_distance").unwrap_or(c.focus_distance);
    c.aperture_f_stops = args.num("aperture").unwrap_or(c.aperture_f_stops);
    c.guides.rule_of_thirds = args.bool("thirds").unwrap_or(c.guides.rule_of_thirds);
    c.guides.golden_ratio = args.bool("golden_ratio").unwrap_or(c.guides.golden_ratio);
    c.guides.center = args.bool("center").unwrap_or(c.guides.center);
    c.guides.safe_areas = args.bool("safe_areas").unwrap_or(c.guides.safe_areas);
    Ok(c)
}

/// The viewport camera's place when the editor starts.
pub(super) fn default_view() -> Transform {
    Transform::from_xyz(4.5, 3.5, 6.0).looking_at(Vec3::new(0.0, 0.4, 0.0), Vec3::Y)
}

fn create_camera(ctx: &mut Ctx, args: &Args) -> Result<Outcome, Error> {
    let camera = set_camera(SceneCamera::default(), args)?;
    let transform = aim(default_view(), args)?;
    let mut query = ctx.world.query::<&SceneCamera>();
    let name = format!("Camera {}", query.iter(ctx.world).count() + 1);
    let id = ctx.world.resource_mut::<ObjectIds>().next();
    ctx.label(format!("Add {name}"));
    ctx.apply(Change::Create(vec![ObjectSnapshot {
        id,
        name: Some(Name::new(name)),
        transform,
        camera: Some(camera),
        ..default()
    }]));
    let e = entity(ctx.world, id.0, "id")?;
    Ok(made(ctx.world, e))
}

fn update_camera(ctx: &mut Ctx, args: &Args) -> Result<Outcome, Error> {
    let id = args.id("id").unwrap_or(0);
    let e = typed::<SceneCamera>(ctx.world, id, "id", "a camera")?;
    let before = *ctx.world.get::<SceneCamera>(e).unwrap();
    let after = set_camera(before, args)?;
    ctx.label("Edit camera");
    moved(ctx, e, ObjectId(id), args)?;
    if after != before {
        ctx.apply(Change::Camera {
            id: ObjectId(id),
            before,
            after,
        });
    }
    Ok(made(ctx.world, e))
}

// ----------------------------------------------------------- materials

const SLOTS: &[&str] = &["primary", "secondary"];
const ALPHA: &[&str] = &["opaque", "mask", "blend"];
const MAPS: [&str; 6] = [
    "base_color_map",
    "normal_map",
    "roughness_map",
    "metallic_map",
    "ao_map",
    "emissive_map",
];

fn material_json(m: &PbrMaterial) -> Value {
    let alpha = AlphaSetting::ALL
        .iter()
        .position(|a| *a == m.alpha_mode)
        .unwrap_or(0);
    let mut out = json!({
        "id": m.id.0,
        "name": m.name,
        "base_color": m.base_color.map(round),
        "roughness": num(m.roughness),
        "metallic": num(m.metallic),
        "opacity": num(m.opacity),
        "alpha_mode": ALPHA[alpha],
        "alpha_cutoff": num(m.alpha_cutoff),
        "emissive": m.emissive.map(round),
        "emissive_strength": num(m.emissive_strength),
        "default_scale": v2(m.default_scale),
    });
    let maps = [
        &m.base_color_map,
        &m.normal_map,
        &m.roughness_map,
        &m.metallic_map,
        &m.ao_map,
        &m.emissive_map,
    ];
    for (key, map) in MAPS.iter().zip(maps) {
        if let Some(path) = map {
            out[*key] = path.display().to_string().into();
        }
    }
    out
}

pub(super) fn slots_json(slots: &MaterialSlots, wall: bool) -> Value {
    let assigned = |a: &SlotAssignment| {
        json!({
            "material": a.material.0,
            "tiling": v2(a.tiling),
            "rotation_deg": num(a.rotation_deg),
            "offset": v2(a.offset),
            "real_world_scale": v2(a.real_world_scale),
        })
    };
    let mut out = json!({});
    for (name, slot) in SLOTS
        .iter()
        .zip([SurfaceSlot::Primary, SurfaceSlot::Secondary])
    {
        if let Some(a) = slots.get(slot) {
            out[*name] = assigned(a);
        }
    }
    if !slots.faces.of.is_empty() {
        out["faces"] = slots
            .faces
            .of
            .iter()
            .map(|(face, a)| {
                let mut row = assigned(a);
                match face.checked_sub(paint::START) {
                    Some(part) if wall && *face < paint::PANEL => {
                        row["part"] = json!(paint::PARTS.get(part as usize));
                    }
                    _ if wall => row["face"] = json!(face.saturating_sub(paint::PANEL)),
                    _ => row["face"] = json!(face),
                }
                row
            })
            .collect();
    }
    out
}

fn definition(world: &World, id: u64, param: &str) -> Result<PbrMaterial, Error> {
    world
        .resource::<MaterialLibrary>()
        .get(MaterialId(id))
        .cloned()
        .ok_or_else(|| Error::new("not_found", format!("There is no material {id}")).param(param))
}

/// The objects a material command works on, with their ids.
fn paintable(ctx: &mut Ctx, args: &Args) -> Result<Vec<(ObjectId, Entity)>, Error> {
    args.ids("ids")
        .into_iter()
        .map(|id| {
            let e = entity(ctx.world, id, "ids")?;
            let kind = super::scene::kind_of(ctx.world, e);
            if matches!(kind, "light" | "camera" | "group") {
                return Err(Error::new(
                    "not_allowed",
                    format!("Object {id} is a {kind}, which takes no material"),
                )
                .param("ids"));
            }
            Ok((ObjectId(id), e))
        })
        .collect()
}

fn slot_arg(args: &Args) -> SurfaceSlot {
    if args.text("slot") == Some("secondary") {
        SurfaceSlot::Secondary
    } else {
        SurfaceSlot::Primary
    }
}

/// The single face or part of a wall the arguments name on an object, and
/// what numbers its faces.
fn face_arg(
    ctx: &mut Ctx,
    args: &Args,
    id: ObjectId,
    e: Entity,
) -> Result<Option<(u32, u64)>, Error> {
    let wall = ctx.world.get::<crate::walls::Wall>(e).copied();
    if let Some(part) = args.text("part") {
        let crafted = ctx
            .world
            .get::<WallFixture>(e)
            .is_some_and(|f| f.design.is_some());
        let stuff = [Stuff::Stone, Stuff::Metal, Stuff::Cloth]
            .into_iter()
            .find(|s| s.label().eq_ignore_ascii_case(part));
        if let (true, Some(stuff)) = (crafted, stuff) {
            return Ok(Some((stuff as u32, STUFF)));
        }
        let place = paint::PARTS.iter().position(|p| *p == part);
        let (Some(i), true) = (place, wall.is_some()) else {
            return Err(
                Error::new("not_allowed", format!("Object {} has no {part}", id.0)).param("part"),
            );
        };
        let base = ctx
            .world
            .get::<MaterialSlots>(e)
            .map_or(0, |s| s.faces.base);
        return Ok(Some((paint::START + i as u32, base)));
    }
    let Some(face) = args.int("face") else {
        return Ok(None);
    };
    let bad = |text: String| Err(Error::new("not_found", text).param("face"));
    if let Some(mass) = ctx.world.get::<crate::mass::Mass>(e) {
        if face as usize >= mass.faces.len() {
            return bad(format!("Object {} has no face {face}", id.0));
        }
        return Ok(Some((face as u32, paint::topology(&mass.faces))));
    }
    if let Some(wall) = wall {
        let surfaces = super::faces::wall_surfaces(ctx, wall.level);
        let (.., surface) = surfaces
            .iter()
            .find(|(w, ..)| *w == e)
            .ok_or_else(|| Error::new("not_allowed", "That wall has no faces of its own"))?;
        if surface.split.get(face as usize) != Some(&true) {
            return bad(format!(
                "Face {face} of wall {} is no panel: cut the wall into panels first, or use part or slot",
                id.0
            ));
        }
        return Ok(Some((paint::PANEL + face as u32, surface.topology)));
    }
    Err(Error::new(
        "not_allowed",
        format!("Object {} has no faces that take their own material", id.0),
    )
    .param("face"))
}

fn set_slots(
    ctx: &mut Ctx,
    id: ObjectId,
    e: Entity,
    slot: SurfaceSlot,
    next: Option<SlotAssignment>,
    cover: bool,
) {
    let before = ctx.world.get::<MaterialSlots>(e).cloned();
    let mut after = before.clone().unwrap_or_default();
    if cover {
        after.cover(slot, next);
    } else {
        after.set(slot, next);
    }
    store_slots(ctx, id, before, after);
}

fn store_slots(ctx: &mut Ctx, id: ObjectId, before: Option<MaterialSlots>, after: MaterialSlots) {
    if before
        .as_ref()
        .map_or(!after.is_empty(), |slots| *slots != after)
    {
        ctx.apply(Change::Materials { id, before, after });
    }
}

fn paint_face(
    ctx: &mut Ctx,
    id: ObjectId,
    e: Entity,
    face: u32,
    base: u64,
    next: Option<SlotAssignment>,
) {
    let before = ctx.world.get::<MaterialSlots>(e).cloned();
    let mut after = before.clone().unwrap_or_default();
    after.paint(paint::Target::Face(face), next, base, false);
    store_slots(ctx, id, before, after);
}

fn assign(ctx: &mut Ctx, args: &Args) -> Result<Outcome, Error> {
    let targets = paintable(ctx, args)?;
    let slot = slot_arg(args);
    let uv_only = !args.has("material");
    let def = match args.id("material") {
        Some(id) => Some(definition(ctx.world, id, "material")?),
        None => None,
    };
    for (id, e) in &targets {
        let face = face_arg(ctx, args, *id, *e)?;
        let current = ctx
            .world
            .get::<MaterialSlots>(*e)
            .and_then(|s| match face {
                Some((face, base)) if s.faces.base == base => s.faces.get(face),
                Some(_) => None,
                None => s.get(slot),
            })
            .cloned();
        let mut next = match (&def, current) {
            (Some(def), Some(current)) => SlotAssignment {
                material: def.id,
                ..current
            },
            (Some(def), None) => SlotAssignment::new(def.id, def.default_scale),
            (None, Some(current)) => current,
            (None, None) => {
                return Err(Error::new(
                    "missing_param",
                    format!("Object {} has no material in that slot yet", id.0),
                )
                .param("material"));
            }
        };
        next.tiling = args.pair("tiling").unwrap_or(next.tiling);
        next.rotation_deg = args.num("rotation_deg").unwrap_or(next.rotation_deg);
        next.offset = args.pair("offset").unwrap_or(next.offset);
        next.real_world_scale = args.pair("scale").unwrap_or(next.real_world_scale);
        if let Some((face, base)) = face {
            paint_face(ctx, *id, *e, face, base, Some(next));
        } else {
            set_slots(ctx, *id, *e, slot, Some(next), !uv_only);
        }
    }
    ctx.label(match &def {
        Some(def) if !uv_only => format!("Assign {}", def.name),
        _ => "Edit material UV".into(),
    });
    let ids: Vec<u64> = targets.iter().map(|(i, _)| i.0).collect();
    Ok(json!({ "ids": ids }).into())
}

fn clear(ctx: &mut Ctx, args: &Args) -> Result<Outcome, Error> {
    let targets = paintable(ctx, args)?;
    let slots: &[SurfaceSlot] = match args.text("slot") {
        Some("primary") => &[SurfaceSlot::Primary],
        Some("secondary") => &[SurfaceSlot::Secondary],
        _ => &[SurfaceSlot::Primary, SurfaceSlot::Secondary],
    };
    for (id, e) in &targets {
        if let Some((face, base)) = face_arg(ctx, args, *id, *e)? {
            paint_face(ctx, *id, *e, face, base, None);
            continue;
        }
        for slot in slots {
            set_slots(ctx, *id, *e, *slot, None, true);
        }
    }
    ctx.label("Clear material");
    let ids: Vec<u64> = targets.iter().map(|(i, _)| i.0).collect();
    Ok(json!({ "ids": ids }).into())
}

fn set_material(mut m: PbrMaterial, args: &Args) -> Result<PbrMaterial, Error> {
    if let Some(name) = name_arg(args)? {
        m.name = name;
    }
    if let Some(c) = args.triple("base_color") {
        m.base_color = c.to_array();
    }
    if let Some(c) = args.triple("emissive") {
        m.emissive = c.to_array();
    }
    m.roughness = args.num("roughness").unwrap_or(m.roughness);
    m.metallic = args.num("metallic").unwrap_or(m.metallic);
    m.opacity = args.num("opacity").unwrap_or(m.opacity);
    if let Some(mode) = args.text("alpha_mode") {
        m.alpha_mode = AlphaSetting::ALL[ALPHA.iter().position(|a| *a == mode).unwrap_or(0)];
    }
    m.alpha_cutoff = args.num("alpha_cutoff").unwrap_or(m.alpha_cutoff);
    m.emissive_strength = args.num("emissive_strength").unwrap_or(m.emissive_strength);
    m.default_scale = args.pair("default_scale").unwrap_or(m.default_scale);
    let maps = [
        &mut m.base_color_map,
        &mut m.normal_map,
        &mut m.roughness_map,
        &mut m.metallic_map,
        &mut m.ao_map,
        &mut m.emissive_map,
    ];
    for (key, map) in MAPS.iter().zip(maps) {
        match args.text(key) {
            Some("") => *map = None,
            Some(path) => {
                let path = PathBuf::from(path);
                if !path.is_file() && crate::textures::find(&path).is_none() {
                    return Err(
                        Error::new("not_found", format!("No file at {}", path.display()))
                            .param(*key),
                    );
                }
                *map = Some(path);
            }
            None => {}
        }
    }
    Ok(m)
}

macro_rules! material_params {
    ($($first:expr),*) => {
        &[
            $($first,)*
            Param::optional("name", Type::Text, ""),
            Param::optional("base_color", Type::Triple(0.0, 1.0), "sRGB"),
            Param::optional("roughness", Type::Num(0.0, 1.0), ""),
            Param::optional("metallic", Type::Num(0.0, 1.0), ""),
            Param::optional("opacity", Type::Num(0.0, 1.0), ""),
            Param::optional("alpha_mode", Type::Choice(ALPHA), ""),
            Param::optional("alpha_cutoff", Type::Num(0.0, 1.0), ""),
            Param::optional("emissive", Type::Triple(0.0, 1.0), "Linear RGB"),
            Param::optional("emissive_strength", Type::Num(0.0, 20.0), ""),
            Param::optional("default_scale", Type::Pair(0.05, 50.0), "Metres per texture repeat"),
            Param::optional("base_color_map", Type::Text, "Image path; empty clears"),
            Param::optional("normal_map", Type::Text, "Image path; empty clears"),
            Param::optional("roughness_map", Type::Text, "Image path; empty clears"),
            Param::optional("metallic_map", Type::Text, "Image path; empty clears"),
            Param::optional("ao_map", Type::Text, "Image path; empty clears"),
            Param::optional("emissive_map", Type::Text, "Image path; empty clears"),
        ]
    };
}

fn create_material(ctx: &mut Ctx, args: &Args) -> Result<Outcome, Error> {
    let source = match args.id("copy_of") {
        Some(id) => Some(definition(ctx.world, id, "copy_of")?),
        None => None,
    };
    let start = source
        .clone()
        .unwrap_or_else(|| PbrMaterial::new(MaterialId(0), "New material"));
    let edited = set_material(start, args)?;
    let mut library = ctx.world.resource_mut::<MaterialLibrary>();
    let id = match &source {
        Some(s) => library.duplicate(s.id),
        None => Some(library.create("New material")),
    }
    .ok_or_else(|| Error::new("not_found", "That material is gone").param("copy_of"))?;
    let name = if args.has("name") || source.is_none() {
        edited.name.clone()
    } else {
        format!("{} copy", edited.name)
    };
    library.update(id, |m| {
        *m = PbrMaterial { id, name, ..edited };
    });
    let def = library.get(id).cloned().unwrap();
    ctx.label(if source.is_some() {
        "Duplicate material"
    } else {
        "New material"
    });
    let out = material_json(&def);
    ctx.applied(Change::Material {
        before: None,
        after: Some(Box::new(def)),
    });
    Ok(out.into())
}

fn update_material(ctx: &mut Ctx, args: &Args) -> Result<Outcome, Error> {
    let before = definition(ctx.world, args.id("id").unwrap_or(0), "id")?;
    let after = set_material(before.clone(), args)?;
    let out = material_json(&after);
    ctx.label("Edit material");
    if after != before {
        ctx.apply(Change::Material {
            before: Some(Box::new(before)),
            after: Some(Box::new(after)),
        });
    }
    Ok(out.into())
}

fn delete_material(ctx: &mut Ctx, args: &Args) -> Result<Outcome, Error> {
    let before = definition(ctx.world, args.id("id").unwrap_or(0), "id")?;
    let id = before.id;
    let users: Vec<u64> = all(ctx.world)
        .into_iter()
        .filter(|(_, e)| {
            ctx.world
                .get::<MaterialSlots>(*e)
                .is_some_and(|s| s.all().any(|a| a.material == id))
        })
        .map(|(i, _)| i.0)
        .collect();
    ctx.label("Delete material");
    ctx.apply(Change::Material {
        before: Some(Box::new(before)),
        after: None,
    });
    Ok(json!({ "deleted": id.0, "was_assigned_to": users }).into())
}

const FACE: Param = Param::optional(
    "face",
    Type::Int(0, 100_000),
    "One face of a mass, or panel of a wall, by its number in mass.faces",
);
/// [`paint::PARTS`] of a wall, then what a crafted window is made of besides
/// its frame and glass.
const PART_NAMES: &[&str] = &[
    "start", "end", "top", "bottom", "reveals", "stone", "metal", "cloth",
];
const PART: Param = Param::optional(
    "part",
    Type::Choice(PART_NAMES),
    "One part: start to reveals of a wall; stone, metal or cloth of a window with a design",
);

pub(super) const COMMANDS: &[Command] = &[
    Command {
        name: "level.list",
        description: "The levels, lowest first.",
        params: &[],
        access: Access::Read,
        run: |ctx, _| Ok(levels_result(ctx)),
    },
    Command {
        name: "level.set_active",
        description: "Work on a level: new objects go there by default.",
        params: &[Param::required("id", Type::Id, "Level")],
        access: Access::Edit,
        run: set_active,
    },
    Command {
        name: "level.update",
        description: "Rename, move, resize or show a level; its contents follow.",
        params: &[
            Param::required("id", Type::Id, "Level"),
            Param::optional("name", Type::Text, ""),
            Param::optional("elevation", Type::Num(-10000.0, 10000.0), ""),
            Param::optional("height", Type::Num(0.05, 10000.0), ""),
            Param::optional("visible", Type::Bool, ""),
            Param::optional(
                "move_above",
                Type::Bool,
                "Also move the levels standing on it, with their contents. Default false",
            ),
        ],
        access: Access::Edit,
        run: update_level,
    },
    Command {
        name: "level.view",
        description: "Show only the active level, or also the levels above it.",
        params: &[
            Param::optional("isolate", Type::Bool, ""),
            Param::optional("show_above", Type::Bool, ""),
        ],
        access: Access::Edit,
        run: view_levels,
    },
    Command {
        name: "level.create",
        description: "Add a level on top and make it active. copy_of also copies that level's \
            contents onto it.",
        params: &[
            Param::optional("copy_of", Type::Id, "Level to copy"),
            Param::optional("name", Type::Text, ""),
            Param::optional(
                "elevation",
                Type::Num(-10000.0, 10000.0),
                "Default: on the highest",
            ),
            Param::optional("height", Type::Num(0.05, 10000.0), ""),
        ],
        access: Access::Edit,
        run: create_level,
    },
    Command {
        name: "level.delete",
        description: "Remove a level and everything on it.",
        params: &[Param::required("id", Type::Id, "Level")],
        access: Access::Edit,
        run: delete_level,
    },
    Command {
        name: "light.create",
        description: "Add a light. Spot and area lights face down unless look_at is given.",
        params: light_params!(Param::required("kind", Type::Choice(LIGHT_KINDS), "")),
        access: Access::Edit,
        run: create_light,
    },
    Command {
        name: "light.update",
        description: "Change a light.",
        params: light_params!(Param::required("id", Type::Id, "Light")),
        access: Access::Edit,
        run: update_light,
    },
    Command {
        name: "camera.create",
        description: "Add a scene camera.",
        params: camera_params!(),
        access: Access::Edit,
        run: create_camera,
    },
    Command {
        name: "camera.update",
        description: "Change a scene camera.",
        params: camera_params!(Param::required("id", Type::Id, "Camera")),
        access: Access::Edit,
        run: update_camera,
    },
    Command {
        name: "material.list",
        description: "The material library (shared by all projects).",
        params: &[],
        access: Access::Read,
        run: |ctx, _| {
            let list: Vec<Value> = ctx
                .world
                .resource::<MaterialLibrary>()
                .list()
                .iter()
                .map(material_json)
                .collect();
            Ok(json!({ "materials": list }).into())
        },
    },
    Command {
        name: "material.assign",
        description: "Put a material on objects, and set its mapping. Slot primary is a wall's \
            exterior (left face), a surface's top, a window's frame or a whole object; secondary \
            is the interior, the bottom or the glass. With face or part, covers only that; \
            without either, single faces painted before are covered too. Without material, changes the mapping of \
            what is there.",
        params: &[
            Param::required("ids", Type::Ids, "Objects"),
            Param::optional("material", Type::Id, "Material id from material.list"),
            Param::optional("slot", Type::Choice(SLOTS), "Default primary"),
            FACE,
            PART,
            Param::optional("tiling", Type::Pair(0.05, 100.0), ""),
            Param::optional("rotation_deg", Type::Num(-360.0, 360.0), ""),
            Param::optional("offset", Type::Pair(-100.0, 100.0), ""),
            Param::optional("scale", Type::Pair(0.05, 50.0), "Metres per texture repeat"),
        ],
        access: Access::Edit,
        run: assign,
    },
    Command {
        name: "material.clear",
        description: "Remove materials from objects.",
        params: &[
            Param::required("ids", Type::Ids, "Objects"),
            Param::optional("slot", Type::Choice(SLOTS), "Default both, and all faces"),
            FACE,
            PART,
        ],
        access: Access::Edit,
        run: clear,
    },
    Command {
        name: "material.create",
        description: "Add a material to the library, new or copied.",
        params: material_params!(Param::optional("copy_of", Type::Id, "Material to copy")),
        access: Access::Edit,
        run: create_material,
    },
    Command {
        name: "material.update",
        description: "Change a material definition; every object using it follows.",
        params: material_params!(Param::required("id", Type::Id, "Material")),
        access: Access::Edit,
        run: update_material,
    },
    Command {
        name: "material.delete",
        description: "Remove a material from the library.",
        params: &[Param::required("id", Type::Id, "Material")],
        access: Access::Edit,
        run: delete_material,
    },
];
