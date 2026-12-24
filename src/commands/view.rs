//! How the scene is shown (view, cameras, shading, building filters), the
//! cinematic look and environment, and scene checks. None of this is on the
//! undo stack, as in the editor.

use bevy::prelude::*;
use serde_json::{Value, json};

use super::scene::{entity, num, typed};
use super::{Access, Args, Command, Ctx, Error, Outcome, Param, Type};
use crate::camera::ViewportCamera;
use crate::cameras::{CameraPreview, EditorGuides, PreviewMode, SceneCamera, SwitchCameraRequest};
use crate::lighting::HdriEnvironment;
use crate::look::{Aspect, Look, LookPreset, Tone};
use crate::project::Project;
use crate::rendering::DisplaySettings;
use crate::scene::ObjectId;
use crate::views::{ViewMode, ViewRequest};

const VIEWS: &[&str] = &["perspective", "top", "front", "right"];
const PREVIEWS: &[&str] = &["viewport", "pip"];
const COLORS: &[&str] = &["random", "material"];
const BUILDING: &[&str] = &["full", "exterior", "partial"];
const PRESETS: &[&str] = &[
    "morning",
    "noon",
    "golden_hour",
    "overcast",
    "blue_hour",
    "interior",
];
const TONES: &[&str] = &["agx", "aces", "tony_mc_mapface", "filmic"];
const ASPECTS: &[&str] = &["viewport", "16:9", "2.39:1", "1:1", "4:5"];

fn at(names: &[&str], text: &str) -> usize {
    names.iter().position(|n| *n == text).unwrap_or(0)
}

fn look_json(world: &World) -> Value {
    let l = world.resource::<Look>();
    let h = world.resource::<HdriEnvironment>();
    let tone = Tone::ALL.iter().position(|t| *t == l.tone).unwrap_or(0);
    let aspect = Aspect::ALL.iter().position(|a| *a == l.aspect).unwrap_or(0);
    json!({
        "enabled": l.enabled,
        "time": num(l.time),
        "azimuth": num(l.azimuth),
        "sun": num(l.sun),
        "sun_disk": l.sun_disk,
        "exposure": num(l.exposure),
        "tonemapper": TONES[tone],
        "focal_length": num(l.focal_length),
        "depth_of_field": l.depth_of_field,
        "f_stop": num(l.f_stop),
        "focus": num(l.focus),
        "haze": num(l.haze),
        "light_shafts": l.light_shafts,
        "shaft_density": num(l.shaft_density),
        "bloom": num(l.bloom),
        "ambient_occlusion": l.ambient_occlusion,
        "contact_shadows": l.contact_shadows,
        "vignette": num(l.vignette),
        "fringing": num(l.aberration),
        "temperature": num(l.temperature),
        "tint": num(l.tint),
        "saturation": num(l.saturation),
        "contrast": num(l.contrast),
        "aspect": ASPECTS[aspect],
        "thirds": l.thirds,
        "hdri": {
            "enabled": h.enabled,
            "path": h.path,
            "rotation_deg": num(h.rotation_deg),
            "intensity": num(h.intensity),
            "sky_visible": h.sky_visible,
            "status": h.status.summary(),
        },
    })
}

fn look_get(ctx: &mut Ctx, _: &Args) -> Result<Outcome, Error> {
    Ok(look_json(ctx.world).into())
}

fn look_set(ctx: &mut Ctx, args: &Args) -> Result<Outcome, Error> {
    let mut look = *ctx.world.resource::<Look>();
    if let Some(preset) = args.text("preset") {
        look.apply_preset(LookPreset::ALL[at(PRESETS, preset)]);
        // As the preset buttons do.
        look.enabled = true;
    }
    if let Some(id) = args.id("focus_on") {
        if args.has("focus") {
            return Err(
                Error::new("not_allowed", "Give focus or focus_on, not both").param("focus"),
            );
        }
        let e = entity(ctx.world, id, "focus_on")?;
        let target = ctx
            .world
            .get::<bevy::camera::primitives::Aabb>(e)
            .map_or(Vec3::ZERO, |a| a.center.into());
        let point = GlobalTransform::from(super::scene::world_transform(ctx.world, e))
            .transform_point(target);
        let mut cameras = ctx
            .world
            .query_filtered::<&GlobalTransform, With<ViewportCamera>>();
        let eye = cameras
            .iter(ctx.world)
            .next()
            .ok_or_else(|| Error::new("not_ready", "There is no viewport camera"))?
            .translation();
        look.focus = point.distance(eye).max(0.1);
        look.depth_of_field = true;
    }
    macro_rules! set {
        ($get:ident: $($name:literal => $field:ident),+) => {
            $(if let Some(v) = args.$get($name) {
                look.$field = v;
            })+
        };
    }
    set!(bool: "enabled" => enabled, "sun_disk" => sun_disk, "depth_of_field" => depth_of_field,
        "light_shafts" => light_shafts, "ambient_occlusion" => ambient_occlusion,
        "contact_shadows" => contact_shadows, "thirds" => thirds);
    set!(num: "time" => time, "azimuth" => azimuth, "sun" => sun, "exposure" => exposure,
        "focal_length" => focal_length, "f_stop" => f_stop, "focus" => focus, "haze" => haze,
        "shaft_density" => shaft_density, "bloom" => bloom, "vignette" => vignette,
        "fringing" => aberration, "temperature" => temperature, "tint" => tint,
        "saturation" => saturation, "contrast" => contrast);
    if let Some(tone) = args.text("tonemapper") {
        look.tone = Tone::ALL[at(TONES, tone)];
    }
    if let Some(aspect) = args.text("aspect") {
        look.aspect = Aspect::ALL[at(ASPECTS, aspect)];
    }
    if args.has("preset") || args.bool("enabled") == Some(true) {
        let mut display = *ctx.world.resource::<DisplaySettings>();
        look.show(look.enabled, &mut display);
        ctx.world
            .resource_mut::<DisplaySettings>()
            .set_if_neq(display);
    }
    *ctx.world.resource_mut::<Look>() = look;
    Ok(look_json(ctx.world).into())
}

fn set_hdri(ctx: &mut Ctx, args: &Args) -> Result<Outcome, Error> {
    if args.flag("clear") && args.has("path") {
        return Err(Error::new("not_allowed", "Give path or clear, not both").param("clear"));
    }
    if let Some(path) = args.text("path")
        && !std::path::Path::new(path).is_file()
    {
        return Err(Error::new("not_found", "There is no such file").param("path"));
    }
    let mut hdri = ctx.world.resource_mut::<HdriEnvironment>();
    if args.flag("clear") {
        hdri.clear_file();
    }
    if let Some(path) = args.text("path") {
        hdri.load_file(path);
    }
    if let Some(v) = args.bool("enabled") {
        hdri.enabled = v;
    }
    if let Some(v) = args.num("rotation_deg") {
        hdri.rotation_deg = v;
    }
    if let Some(v) = args.num("intensity") {
        hdri.intensity = v;
    }
    if let Some(v) = args.bool("sky_visible") {
        hdri.sky_visible = v;
    }
    if args.flag("reload") {
        hdri.reload_requested = true;
    }
    Ok(look_json(ctx.world)["hdri"].clone().into())
}

fn view_json(ctx: &mut Ctx) -> Value {
    let world = &mut *ctx.world;
    let mode = world
        .get_resource::<State<ViewMode>>()
        .map_or(ViewMode::Perspective, |s| *s.get());
    let mut out = json!({
        "mode": VIEWS[ViewMode::ALL.iter().position(|m| *m == mode).unwrap_or(0)],
    });
    if let Some(preview) = world.get_resource::<CameraPreview>() {
        out["camera"] = json!({
            "id": preview.active.map(|id| id.0),
            "preview": PREVIEWS[usize::from(preview.mode == PreviewMode::PictureInPicture)],
        });
    }
    let display = world.resource::<DisplaySettings>();
    out["shading"] = json!({
        "colors": COLORS[usize::from(!display.random)],
        "shadows": display.shadows,
    });
    let guides = world.resource::<EditorGuides>();
    out["guides"] = json!({
        "golden_ratio": guides.golden_ratio,
        "center": guides.center,
        "safe_areas": guides.safe_areas,
    });
    out["building"] = world.resource::<crate::building::Building>().summary();
    out
}

fn view_get(ctx: &mut Ctx, _: &Args) -> Result<Outcome, Error> {
    Ok(view_json(ctx).into())
}

fn no_window() -> Error {
    Error::new("not_ready", "There is no viewport")
}

fn set_mode(ctx: &mut Ctx, args: &Args) -> Result<Outcome, Error> {
    let mode = ViewMode::ALL[at(VIEWS, args.text("mode").unwrap_or_default())];
    ctx.world
        .write_message(ViewRequest(mode))
        .ok_or_else(no_window)?;
    Ok(json!({ "mode": VIEWS[at(VIEWS, args.text("mode").unwrap_or_default())] }).into())
}

fn set_camera(ctx: &mut Ctx, args: &Args) -> Result<Outcome, Error> {
    if args.has("id") && args.flag("editor") {
        return Err(Error::new("not_allowed", "Give id or editor, not both").param("editor"));
    }
    if !args.has("id") && !args.has("editor") && !args.has("preview") {
        return Err(Error::new("missing_param", "Give id, editor or preview").param("id"));
    }
    let id = args.id("id");
    if let Some(id) = id {
        typed::<SceneCamera>(ctx.world, id, "id", "a camera")?;
    }
    if let Some(preview) = args.text("preview") {
        let active = ctx
            .world
            .get_resource::<CameraPreview>()
            .ok_or_else(no_window)?
            .active;
        if id.is_none() && (active.is_none() || args.flag("editor")) {
            return Err(Error::new("not_allowed", "Preview needs a placed camera").param("preview"));
        }
        ctx.world.resource_mut::<CameraPreview>().mode = if preview == "pip" {
            PreviewMode::PictureInPicture
        } else {
            PreviewMode::Viewport
        };
    }
    if id.is_some() || args.flag("editor") {
        ctx.world
            .write_message(SwitchCameraRequest(id.map(ObjectId)))
            .ok_or_else(no_window)?;
    }
    Ok(json!({ "id": id, "editor": args.flag("editor") }).into())
}

fn set_display(ctx: &mut Ctx, args: &Args) -> Result<Outcome, Error> {
    let mut display = *ctx.world.resource::<DisplaySettings>();
    if let Some(colors) = args.text("colors") {
        display.random = colors == "random";
    }
    if args.flag("shuffle") {
        if !display.random {
            return Err(
                Error::new("not_allowed", "Shuffle reassigns the random colours").param("shuffle"),
            );
        }
        display.seed = display.seed.wrapping_add(1);
    }
    display.shadows = args.bool("shadows").unwrap_or(display.shadows);
    if *ctx.world.resource::<DisplaySettings>() != display {
        *ctx.world.resource_mut::<DisplaySettings>() = display;
    }
    if let Some(shown) = args.bool("grid") {
        ctx.world
            .resource_mut::<crate::grid::GridView>()
            .set_if_neq(crate::grid::GridView { shown });
    }
    let mut guides = ctx.world.resource_mut::<EditorGuides>();
    if let Some(v) = args.bool("golden_ratio") {
        guides.golden_ratio = v;
    }
    if let Some(v) = args.bool("center") {
        guides.center = v;
    }
    if let Some(v) = args.bool("safe_areas") {
        guides.safe_areas = v;
    }
    Ok(view_json(ctx).into())
}

fn set_building(ctx: &mut Ctx, args: &Args) -> Result<Outcome, Error> {
    use crate::building::{Building, Show};
    let mut room = None;
    if args.has("room") {
        let level = super::stage::level_arg(ctx.world, args)?.id;
        let index = args.int("room").unwrap_or(0) as usize;
        let rooms = crate::surfaces::boundaries(&super::build::walls_of(ctx.world));
        let found = rooms.0.iter().filter(|r| r.level == level).nth(index);
        let source = found.map(|r| r.source.clone()).ok_or_else(|| {
            Error::new(
                "not_found",
                "No such closed room on this level; see scene.summary",
            )
            .param("room")
        })?;
        room = Some(source);
    }
    let level = match (args.has("room"), args.id("level")) {
        (false, Some(_)) => Some(super::stage::level_arg(ctx.world, args)?.id),
        _ => None,
    };
    if args.has("show") && room.is_none() && level.is_none() {
        return Err(Error::new("not_allowed", "show goes with level or room").param("show"));
    }
    let mut hide = Vec::new();
    for id in args.ids("hide") {
        entity(ctx.world, id, "hide")?;
        hide.push(ObjectId(id));
    }
    let show = Show {
        mode: args.text("mode").map(|m| at(BUILDING, m)),
        hide_walls: args.bool("hide_walls"),
        hide_ceilings: args.bool("hide_ceilings"),
        level: level.map(|l| (l, args.bool("show").unwrap_or(true))),
        room: room.map(|r| (r, args.bool("show").unwrap_or(true))),
        hide,
        clear: args.flag("clear_hidden"),
    };
    ctx.world.resource_mut::<Building>().show(show);
    Ok(ctx.world.resource::<Building>().summary().into())
}

fn validate(ctx: &mut Ctx, _: &Args) -> Result<Outcome, Error> {
    ctx.world
        .resource_mut::<crate::export::Export>()
        .validation
        .requested = true;
    ctx.world
        .run_system_cached(crate::validation::run_validation)
        .map_err(|e| Error::new("internal", e.to_string()))?;
    let issues = ctx
        .world
        .resource::<crate::export::Export>()
        .validation
        .issues
        .clone();
    let issues: Vec<Value> = issues
        .iter()
        .map(|i| {
            json!({
                "id": ctx.world.get::<ObjectId>(i.object).map(|id| id.0),
                "object": i.object_name,
                "part": i.part,
                "severity": format!("{:?}", i.severity).to_lowercase(),
                "message": i.message,
            })
        })
        .collect();
    let status = ctx
        .world
        .resource::<crate::export::Export>()
        .validation
        .status
        .clone();
    Ok(json!({ "summary": status, "issues": issues }).into())
}

fn missing_assets(ctx: &mut Ctx, _: &Args) -> Result<Outcome, Error> {
    Ok(json!({ "missing": ctx.world.resource::<Project>().missing() }).into())
}

const PERCENT: Type = Type::Num(0.0, 1.0);
const fn flag(name: &'static str, help: &'static str) -> Param {
    Param::optional(name, Type::Bool, help)
}

pub(super) const COMMANDS: &[Command] = &[
    Command {
        name: "look.get",
        description: "The cinematic look and HDRI environment settings.",
        params: &[],
        access: Access::Read,
        run: look_get,
    },
    Command {
        name: "look.set",
        description: "Change the cinematic look (the Look tab). A preset sets light and grade \
            and turns the look on; other values then apply over it. Not on the undo stack.",
        params: &[
            Param::optional("preset", Type::Choice(PRESETS), ""),
            flag("enabled", "Cinematic on"),
            Param::optional("time", Type::Num(5.0, 21.0), "Hour of the day"),
            Param::optional("azimuth", Type::Num(0.0, 360.0), "Sun direction, degrees"),
            Param::optional("sun", Type::Num(0.0, 1.5), "Sun strength"),
            flag("sun_disk", ""),
            Param::optional("exposure", Type::Num(6.0, 17.0), "EV100; higher is darker"),
            Param::optional("tonemapper", Type::Choice(TONES), ""),
            Param::optional("focal_length", Type::Num(12.0, 200.0), "mm, full frame"),
            flag("depth_of_field", ""),
            Param::optional("f_stop", Type::Num(0.95, 22.0), "Aperture"),
            Param::optional("focus", Type::Num(0.1, 500.0), "Metres"),
            Param::optional("focus_on", Type::Id, "Focus on this object"),
            Param::optional("haze", PERCENT, ""),
            flag("light_shafts", ""),
            Param::optional("shaft_density", PERCENT, ""),
            Param::optional("bloom", Type::Num(0.0, 0.5), ""),
            flag("ambient_occlusion", ""),
            flag("contact_shadows", ""),
            Param::optional("vignette", PERCENT, ""),
            Param::optional("fringing", Type::Num(0.0, 0.05), "Chromatic aberration"),
            Param::optional("temperature", Type::Num(-1.0, 1.0), ""),
            Param::optional("tint", Type::Num(-1.0, 1.0), ""),
            Param::optional("saturation", Type::Num(0.0, 2.0), ""),
            Param::optional("contrast", Type::Num(0.5, 1.5), ""),
            Param::optional("aspect", Type::Choice(ASPECTS), "Frame guide"),
            flag("thirds", "Rule of thirds"),
        ],
        access: Access::Session,
        run: look_set,
    },
    Command {
        name: "environment.set_hdri",
        description: "The HDRI environment: file, rotation, intensity and sky backdrop. Not on \
            the undo stack.",
        params: &[
            flag("enabled", ""),
            Param::optional("path", Type::Text, ".hdr, .pic or .png file"),
            flag("clear", "Back to the built-in sky"),
            Param::optional("rotation_deg", Type::Num(0.0, 360.0), ""),
            Param::optional("intensity", Type::Num(0.0, 50000.0), "cd/m²"),
            flag("sky_visible", ""),
            flag("reload", ""),
        ],
        access: Access::Session,
        run: set_hdri,
    },
    Command {
        name: "view.get",
        description: "The view mode, camera preview, shading, guides and building filters.",
        params: &[],
        access: Access::Read,
        run: view_get,
    },
    Command {
        name: "view.set_mode",
        description: "Switch the viewport projection; it changes on the next frame.",
        params: &[Param::required("mode", Type::Choice(VIEWS), "")],
        access: Access::Session,
        run: set_mode,
    },
    Command {
        name: "view.set_camera",
        description: "Look through a placed camera (or back to the editor camera), full or \
            picture-in-picture.",
        params: &[
            Param::optional("id", Type::Id, "Placed camera"),
            flag("editor", "Return to the editor camera"),
            Param::optional("preview", Type::Choice(PREVIEWS), ""),
        ],
        access: Access::Session,
        run: set_camera,
    },
    Command {
        name: "view.set_display",
        description: "Viewport shading and composition guides.",
        params: &[
            Param::optional(
                "colors",
                Type::Choice(COLORS),
                "Random colours or materials",
            ),
            flag("shuffle", "Reassign the random colours"),
            flag("shadows", "Light and shadow; off draws everything flat"),
            flag("grid", "Construction grid"),
            flag("golden_ratio", ""),
            flag("center", "Center crosshair"),
            flag("safe_areas", ""),
        ],
        access: Access::Session,
        run: set_display,
    },
    Command {
        name: "building.set_view",
        description: "Building view filters: how much to show, and temporary hiding. Does not \
            change the scene.",
        params: &[
            Param::optional(
                "mode",
                Type::Choice(BUILDING),
                "Full, exterior only, or partial",
            ),
            Param::optional(
                "level",
                Type::Id,
                "Partial: a level's interiors, or the room's level",
            ),
            Param::optional(
                "room",
                Type::Int(0, 4095),
                "Partial: a closed room (scene.summary)",
            ),
            flag("show", "For level or room, default true"),
            flag("hide_walls", ""),
            flag("hide_ceilings", ""),
            Param::optional("hide", Type::Ids, "Also hide these objects"),
            flag("clear_hidden", "Clear temporary hiding first"),
        ],
        access: Access::Session,
        run: set_building,
    },
    Command {
        name: "scene.validate",
        description: "Check the generated meshes and materials, as the Output panel does.",
        params: &[],
        access: Access::Read,
        run: validate,
    },
    Command {
        name: "project.missing_assets",
        description: "Files the open project refers to that were not found.",
        params: &[],
        access: Access::Read,
        run: missing_assets,
    },
];
