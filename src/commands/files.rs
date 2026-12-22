//! Project files, export and viewport capture. None of these are undoable:
//! whatever would discard unsaved work or replace a file has to say so.

use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use bevy::camera::{Exposure, RenderTarget};
use bevy::core_pipeline::tonemapping::Tonemapping;
use bevy::ecs::system::RunSystemOnce;
use bevy::image::ImageFormat;
use bevy::prelude::*;
use bevy::render::render_resource::{PipelineCache, TextureFormat};
use bevy::render::renderer::RenderDevice;
use bevy::render::view::ColorGrading;
use bevy::render::view::screenshot::{Screenshot, ScreenshotCaptured};
use bevy::render::{Render, RenderApp, RenderSystems};
use serde_json::{Value, json};

use super::params::WORLD;
use super::scene::typed;
use super::{Access, Args, Command, Ctx, Error, Outcome, Param, Type};
use crate::camera::ViewportCamera;
use crate::cameras::SceneCamera;
use crate::export::{Export, ExportFormat};
use crate::file_output::{PublishError, StagedOutput};
use crate::project::{self, FileRequest, Project};

// ------------------------------------------------------------- project

pub(super) fn project_json(world: &mut World) -> Value {
    let file = world
        .resource::<Project>()
        .file()
        .map(|p| p.display().to_string());
    let autosave = world
        .resource::<Project>()
        .file()
        .is_some_and(project::autosave_pending);
    json!({
        "path": file,
        "unsaved": project::unsaved(world),
        "newer_autosave": autosave,
    })
}

fn file_error(message: String) -> Error {
    Error::new("file_error", message)
}

fn run(ctx: &mut Ctx, request: FileRequest) -> Result<Outcome, Error> {
    let message = project::run_file(ctx.world, request).map_err(file_error)?;
    let mut out = project_json(ctx.world);
    out["message"] = message.into();
    Ok(out.into())
}

fn discard_check(ctx: &mut Ctx, args: &Args) -> Result<(), Error> {
    if !args.flag("discard_unsaved") && project::unsaved(ctx.world) {
        return Err(Error::new(
            "unsaved_changes",
            "The scene has unsaved changes: save first, or pass discard_unsaved: true",
        )
        .param("discard_unsaved"));
    }
    Ok(())
}

fn path_arg(args: &Args) -> Result<PathBuf, Error> {
    project::project_path(args.text("path").unwrap_or_default())
        .map_err(|e| file_error(e).param("path"))
}

fn new_project(ctx: &mut Ctx, args: &Args) -> Result<Outcome, Error> {
    discard_check(ctx, args)?;
    run(ctx, FileRequest::New)
}

fn open_project(ctx: &mut Ctx, args: &Args) -> Result<Outcome, Error> {
    let path = path_arg(args)?;
    discard_check(ctx, args)?;
    let request = match args.text("from") {
        Some("autosave") => FileRequest::Recover("autosave", path),
        Some("backup") => FileRequest::Recover("bak", path),
        _ => FileRequest::Open(path),
    };
    run(ctx, request)
}

fn save_project(ctx: &mut Ctx, args: &Args) -> Result<Outcome, Error> {
    let path = ctx
        .world
        .resource::<Project>()
        .file()
        .map(Path::to_owned)
        .ok_or_else(|| {
            Error::new(
                "no_file",
                "This project has no file yet: use project.save_as",
            )
        })?;
    save(ctx, args, path)
}

fn refuse_overwrite(path: &Path, args: &Args) -> Result<(), Error> {
    let exists = match std::fs::symlink_metadata(path) {
        Ok(_) => true,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => false,
        Err(err) => return Err(file_error(format!("{}: {err}", path.display())).param("path")),
    };
    if exists && !args.flag("overwrite") {
        return Err(file_exists(path));
    }
    Ok(())
}

fn file_exists(path: &Path) -> Error {
    Error::new(
        "file_exists",
        format!(
            "{} exists: pass overwrite: true to replace it",
            path.display()
        ),
    )
    .param("overwrite")
}

fn output_error(error: PublishError) -> Error {
    match error {
        PublishError::Collision(path) => file_exists(&path),
        PublishError::Io(error) => file_error(error.to_string()),
    }
}

fn save_as(ctx: &mut Ctx, args: &Args) -> Result<Outcome, Error> {
    save(ctx, args, path_arg(args)?)
}

fn save(ctx: &mut Ctx, args: &Args, path: PathBuf) -> Result<Outcome, Error> {
    refuse_overwrite(&path, args)?;
    let overwrite = args.flag("overwrite");
    if !overwrite && project::autosave_pending(&path) {
        return Err(Error::new(
            "file_exists",
            format!(
                "A recovery autosave is pending for {}. Pass overwrite: true to save the primary file.",
                path.display()
            ),
        )
        .param("overwrite"));
    }
    run(ctx, FileRequest::Save(path, overwrite))
}

// -------------------------------------------------------------- export

const FORMATS: &[&str] = &["glb", "gltf", "obj", "usda", "fbx"];

fn export(ctx: &mut Ctx, args: &Args) -> Result<Outcome, Error> {
    let name = args.text("format").unwrap_or_default();
    let format = ExportFormat::ALL[FORMATS.iter().position(|f| *f == name).unwrap_or(0)];
    let mut path = PathBuf::from(args.text("path").unwrap_or_default().trim());
    if path.file_name().is_none() || path.is_dir() {
        return Err(file_error("Enter an export filename".into()).param("path"));
    }
    if !path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case(format.extension()))
    {
        path.set_extension(format.extension());
    }
    let path = std::path::absolute(path).map_err(|e| file_error(e.to_string()).param("path"))?;
    refuse_overwrite(&path, args)?;
    match format {
        ExportFormat::Gltf => refuse_overwrite(&path.with_extension("bin"), args)?,
        ExportFormat::Obj => refuse_overwrite(&path.with_extension("mtl"), args)?,
        _ => {}
    }
    let staged = StagedOutput::new(path.clone()).map_err(|err| file_error(err.to_string()))?;

    // The Output panel's settings are the user's: borrow and put back.
    let mut settings = ctx.world.resource_mut::<Export>();
    let kept = (
        std::mem::replace(&mut settings.path, staged.path().display().to_string()),
        settings.format,
        settings.merged,
        settings.selected_only,
        settings.include_ground,
        settings.include_cameras_lights,
        settings.optimize,
        settings.requested,
        settings.require_textures,
        settings.status.take(),
    );
    settings.format = format;
    settings.merged = args.flag("merged");
    settings.selected_only = args.flag("selected_only");
    settings.include_ground = args.flag("include_ground");
    settings.include_cameras_lights = args.bool("include_cameras_lights").unwrap_or(true);
    settings.optimize.weld = args.flag("weld");
    settings.optimize.drop_degenerate = args.flag("drop_degenerate");
    settings.optimize.merge_by_material = args.flag("merge_by_material");
    settings.requested = true;
    settings.require_textures = true;
    let ran = ctx.world.run_system_once(crate::export::run_export);

    let mut settings = ctx.world.resource_mut::<Export>();
    let status = settings.status.take();
    (
        settings.path,
        settings.format,
        settings.merged,
        settings.selected_only,
        settings.include_ground,
        settings.include_cameras_lights,
        settings.optimize,
        settings.requested,
        settings.require_textures,
        settings.status,
    ) = kept;
    ran.map_err(|e| file_error(e.to_string()))?;
    let status = status.ok_or_else(|| file_error("The export did not run".into()))?;
    if status.starts_with("Export failed") || status.starts_with("Nothing") {
        return Err(file_error(status));
    }
    let source = std::fs::canonicalize(staged.path()).unwrap_or_else(|_| staged.path().to_owned());
    let status = status.replace(&source.display().to_string(), &path.display().to_string());
    staged
        .publish(args.flag("overwrite"))
        .map_err(output_error)?;
    Ok(json!({ "path": path.display().to_string(), "message": status }).into())
}

// ------------------------------------------------------------- capture

/// Frames the new camera renders before its picture is taken.
const WARM_UP: u32 = 4;
/// Frames in a row with no pipeline compiling before the picture is taken.
const SETTLED: u32 = 3;
/// Frames after which the picture is taken although pipelines still compile.
const PATIENCE: u32 = 400;
/// Frames after which a capture is given up.
const GIVE_UP: u32 = 600;
const MIN_CAPTURE_DIMENSION: i64 = 64;
const MAX_CAPTURE_DIMENSION: i64 = 4096;

fn capture_dimensions(args: &Args, aspect: Option<f32>) -> Result<(u32, u32), Error> {
    let width = args.int("width").unwrap_or(1280);
    let height = args.int("height").map_or_else(
        || aspect.map_or(720.0, |a| (width as f32 / a).round()),
        |h| h as f32,
    );
    if !((MIN_CAPTURE_DIMENSION as f32)..=(MAX_CAPTURE_DIMENSION as f32)).contains(&height) {
        return Err(Error::new(
            "out_of_range",
            format!(
                "Capture height {height} is outside the supported range, supply a valid height"
            ),
        )
        .param("height")
        .allowed(json!({ "min": MIN_CAPTURE_DIMENSION, "max": MAX_CAPTURE_DIMENSION })));
    }
    Ok((width as u32, height as u32))
}

/// Render pipelines still compiling, as the render world last counted. The
/// capture camera needs its own, and draws only the background until then.
#[derive(Resource, Clone, Default)]
struct Compiling(Arc<AtomicUsize>);

pub(super) fn watch_pipelines(app: &mut App) {
    let compiling = Compiling::default();
    if let Some(render) = app.get_sub_app_mut(RenderApp) {
        render
            .insert_resource(compiling.clone())
            .add_systems(Render, count_pipelines.in_set(RenderSystems::Cleanup));
    }
    app.insert_resource(compiling);
}

fn count_pipelines(cache: Res<PipelineCache>, compiling: Res<Compiling>) {
    let waiting = cache.waiting_pipelines().count();
    compiling.0.store(waiting, Ordering::Relaxed);
}

struct Capture {
    camera: Entity,
    target: Handle<Image>,
    gizmos: Vec<std::any::TypeId>,
    grid: Vec<Entity>,
    taken: Arc<Mutex<Option<Image>>>,
    frames: u32,
    quiet: u32,
    requested: bool,
    path: Option<PathBuf>,
    overwrite: bool,
}

impl Capture {
    fn step(&mut self, world: &mut World) -> Option<Result<Value, Error>> {
        self.frames += 1;
        let idle = world
            .get_resource::<Compiling>()
            .is_none_or(|c| c.0.load(Ordering::Relaxed) == 0);
        self.quiet = if idle { self.quiet + 1 } else { 0 };
        let ready = self.frames >= WARM_UP && self.quiet >= SETTLED;
        if !self.requested && (ready || self.frames >= PATIENCE) {
            self.requested = true;
            let taken = self.taken.clone();
            world.spawn(Screenshot::image(self.target.clone())).observe(
                move |captured: On<ScreenshotCaptured>| {
                    if let Ok(mut slot) = taken.lock() {
                        *slot = Some(captured.image.clone());
                    }
                },
            );
        }
        let image = self.taken.lock().ok().and_then(|mut slot| slot.take());
        if image.is_none() && self.frames < GIVE_UP {
            return None;
        }
        self.clean_up(world);
        Some(match image {
            Some(image) => encode_capture(image, self.path.as_deref(), self.overwrite),
            None => Err(Error::new(
                "capture_failed",
                "The renderer returned no image",
            )),
        })
    }

    fn clean_up(&mut self, world: &mut World) {
        world.despawn(self.camera);
        if let Some(mut images) = world.get_resource_mut::<Assets<Image>>() {
            images.remove(&self.target);
        }
        if let Some(mut store) = world.get_resource_mut::<GizmoConfigStore>() {
            for (id, config, _) in store.iter_mut() {
                if self.gizmos.contains(id) {
                    config.enabled = true;
                }
            }
        }
        for e in self.grid.drain(..) {
            if let Some(mut visibility) = world.get_mut::<Visibility>(e) {
                *visibility = Visibility::Inherited;
            }
        }
    }
}

fn encode_capture(image: Image, path: Option<&Path>, overwrite: bool) -> Result<Value, Error> {
    let failed = |e: String| Error::new("capture_failed", e);
    let picture = image
        .try_into_dynamic()
        .map_err(|e| failed(e.to_string()))?
        .into_rgb8();
    let format = ImageFormat::Png
        .as_image_crate_format()
        .ok_or_else(|| failed("PNG encoding is not enabled".into()))?;
    let mut bytes = Vec::new();
    picture
        .write_to(&mut Cursor::new(&mut bytes), format)
        .map_err(|e| failed(e.to_string()))?;
    let mut out = json!({
        "width": picture.width(),
        "height": picture.height(),
        "image_png_base64": base64(&bytes),
    });
    if let Some(path) = path {
        let staged = StagedOutput::new(path.to_owned()).map_err(|e| failed(e.to_string()))?;
        std::fs::write(staged.path(), &bytes).map_err(|e| failed(e.to_string()))?;
        staged.publish(overwrite).map_err(output_error)?;
        out["path"] = path.display().to_string().into();
    }
    Ok(out)
}

pub(super) fn base64(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = (0..3).fold(0u32, |n, i| {
            (n << 8) | u32::from(chunk.get(i).copied().unwrap_or(0))
        });
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(TABLE[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

fn capture(ctx: &mut Ctx, args: &Args) -> Result<Outcome, Error> {
    let path = match args.text("path") {
        Some(text) => {
            let mut path = PathBuf::from(text.trim());
            if path.file_name().is_none() || path.is_dir() {
                return Err(file_error("Enter a filename".into()).param("path"));
            }
            if !path
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("png"))
            {
                path.set_extension("png");
            }
            let path =
                std::path::absolute(path).map_err(|e| file_error(e.to_string()).param("path"))?;
            refuse_overwrite(&path, args)?;
            Some(path)
        }
        None => None,
    };

    let mut transform = super::stage::default_view();
    let mut projection = Projection::Perspective(PerspectiveProjection {
        fov: 45f32.to_radians(),
        ..default()
    });
    let mut aspect = None;
    let mut editor = ctx
        .world
        .query_filtered::<&Transform, With<ViewportCamera>>();
    if let Some(view) = editor.iter(ctx.world).next() {
        transform = *view;
    }
    if let Some(id) = args.id("camera") {
        let e = typed::<SceneCamera>(ctx.world, id, "camera", "a camera")?;
        let camera = *ctx.world.get::<SceneCamera>(e).unwrap();
        transform = super::scene::world_transform(ctx.world, e);
        projection = Projection::Perspective(camera.to_perspective_projection());
        aspect = camera.frame_aspect_ratio();
    }
    if let Some(position) = args.triple("position") {
        transform.translation = position;
    }
    if let Some(target) = args.triple("target") {
        let way = target - transform.translation;
        if way.length() < 1e-3 {
            return Err(
                Error::new("invalid_geometry", "The target is the position itself").param("target"),
            );
        }
        let up = if way.normalize().y.abs() > 0.999 {
            Vec3::NEG_Z
        } else {
            Vec3::Y
        };
        transform.look_at(target, up);
    }
    let (width, height) = capture_dimensions(args, aspect)?;

    if !ctx.world.contains_resource::<RenderDevice>() {
        return Err(Error::new("capture_failed", "There is no renderer"));
    }

    // What the viewport camera renders with, so the picture matches it.
    let mut look = ctx.world.query_filtered::<(
        Option<&Exposure>,
        Option<&Tonemapping>,
        Option<&ColorGrading>,
        Option<&EnvironmentMapLight>,
    ), With<ViewportCamera>>();
    let (exposure, tonemapping, grading, environment) = look
        .iter(ctx.world)
        .next()
        .map(|(a, b, c, d)| (a.copied(), b.copied(), c.cloned(), d.cloned()))
        .unwrap_or_default();

    let target = ctx
        .world
        .resource_mut::<Assets<Image>>()
        .add(Image::new_target_texture(
            width,
            height,
            TextureFormat::Rgba8UnormSrgb,
            None,
        ));
    let mut camera = ctx.world.spawn((
        Name::new("Capture Camera"),
        Camera3d::default(),
        Camera {
            order: -1,
            ..default()
        },
        RenderTarget::Image(target.clone().into()),
        projection,
        transform,
    ));
    if let Some(exposure) = exposure {
        camera.insert(exposure);
    }
    if let Some(tonemapping) = tonemapping {
        camera.insert(tonemapping);
    }
    if let Some(grading) = grading {
        camera.insert(grading);
    }
    if let Some(environment) = environment {
        camera.insert(environment);
    }
    let camera = camera.id();

    // No editor helpers in the picture.
    let mut gizmos = Vec::new();
    if let Some(mut store) = ctx.world.get_resource_mut::<GizmoConfigStore>() {
        for (id, config, _) in store.iter_mut() {
            if config.enabled {
                config.enabled = false;
                gizmos.push(*id);
            }
        }
    }
    let mut lines = ctx.world.query_filtered::<(Entity, &mut Visibility), With<
        MeshMaterial3d<crate::grid::GridMaterial>,
    >>();
    let grid: Vec<Entity> = lines
        .iter_mut(ctx.world)
        .filter(|(_, v)| **v != Visibility::Hidden)
        .map(|(e, mut v)| {
            *v = Visibility::Hidden;
            e
        })
        .collect();

    let mut job = Capture {
        camera,
        target,
        gizmos,
        grid,
        taken: default(),
        frames: 0,
        quiet: 0,
        requested: false,
        path,
        overwrite: args.flag("overwrite"),
    };
    Ok(Outcome::Wait(Box::new(move |world| job.step(world))))
}

pub(super) const COMMANDS: &[Command] = &[
    Command {
        name: "project.status",
        description: "The project file in use and whether the scene has unsaved changes.",
        params: &[],
        access: Access::Read,
        run: |ctx, _| Ok(project_json(ctx.world).into()),
    },
    Command {
        name: "project.new",
        description: "Start an empty, untitled project. Not undoable.",
        params: &[Param::optional(
            "discard_unsaved",
            Type::Bool,
            "Required true to drop unsaved changes",
        )],
        access: Access::Session,
        run: new_project,
    },
    Command {
        name: "project.open",
        description: "Open a .tecta project. Not undoable.",
        params: &[
            Param::required("path", Type::Text, "Project file"),
            Param::optional(
                "from",
                Type::Choice(&["file", "backup", "autosave"]),
                "Its backup or autosave instead of the file",
            ),
            Param::optional(
                "discard_unsaved",
                Type::Bool,
                "Required true to drop unsaved changes",
            ),
        ],
        access: Access::Session,
        run: open_project,
    },
    Command {
        name: "project.save",
        description: "Save to the project's file.",
        params: &[Param::optional(
            "overwrite",
            Type::Bool,
            "Required true to replace a project file or save when a recovery autosave is pending",
        )],
        access: Access::Session,
        run: save_project,
    },
    Command {
        name: "project.save_as",
        description: "Save under a new path, which becomes the project's file.",
        params: &[
            Param::required(
                "path",
                Type::Text,
                ".tecta file; relative to TECTA's folder",
            ),
            Param::optional(
                "overwrite",
                Type::Bool,
                "Required true to replace a project file or save when a recovery autosave is pending",
            ),
        ],
        access: Access::Session,
        run: save_as,
    },
    Command {
        name: "export.run",
        description: "Export the model to GLB, glTF, OBJ, USD or FBX.",
        params: &[
            Param::required("format", Type::Choice(FORMATS), ""),
            Param::required("path", Type::Text, "Output file"),
            Param::optional("overwrite", Type::Bool, "Required true to replace a file"),
            Param::optional("selected_only", Type::Bool, ""),
            Param::optional("include_ground", Type::Bool, ""),
            Param::optional("merged", Type::Bool, "OBJ: one object"),
            Param::optional("include_cameras_lights", Type::Bool, "Default true"),
            Param::optional("weld", Type::Bool, ""),
            Param::optional("drop_degenerate", Type::Bool, ""),
            Param::optional("merge_by_material", Type::Bool, ""),
        ],
        access: Access::Session,
        run: export,
    },
    Command {
        name: "view.capture",
        description: "Render the scene to a PNG and return it. The view is the editor's unless \
            a camera id, or position and target, are given. Draft rendering, without the \
            editor's helpers; it does not move the user's view.",
        params: &[
            Param::optional("position", Type::Triple(-WORLD, WORLD), "Camera [x, y, z]"),
            Param::optional("target", Type::Triple(-WORLD, WORLD), "Point to look at"),
            Param::optional("camera", Type::Id, "A scene camera"),
            Param::optional(
                "width",
                Type::Int(MIN_CAPTURE_DIMENSION, MAX_CAPTURE_DIMENSION),
                "Default 1280",
            ),
            Param::optional(
                "height",
                Type::Int(MIN_CAPTURE_DIMENSION, MAX_CAPTURE_DIMENSION),
                "Follows the camera aspect ratio when available, otherwise 720",
            ),
            Param::optional("path", Type::Text, "Also write the PNG here"),
            Param::optional("overwrite", Type::Bool, "Required true to replace a file"),
        ],
        access: Access::Session,
        run: capture,
    },
];

#[cfg(test)]
mod tests {
    use std::io::Write;

    use bevy::asset::RenderAssetUsages;
    use bevy::image::{CompressedImageFormats, ImageSampler, ImageType};
    use bevy::render::render_resource::{Extent3d, TextureDimension};

    use super::*;

    #[test]
    fn capture_waits_for_compiling_pipelines_but_not_forever() {
        fn job(world: &mut World) -> Capture {
            Capture {
                camera: world.spawn_empty().id(),
                target: Handle::default(),
                gizmos: Vec::new(),
                grid: Vec::new(),
                taken: default(),
                frames: 0,
                quiet: 0,
                requested: false,
                path: None,
                overwrite: false,
            }
        }
        fn shots(world: &mut World) -> usize {
            world.query::<&Screenshot>().iter(world).count()
        }
        let mut world = World::new();
        let compiling = Compiling::default();
        world.insert_resource(compiling.clone());

        compiling.0.store(2, Ordering::Relaxed);
        let mut capture = job(&mut world);
        for _ in 0..20 {
            assert!(capture.step(&mut world).is_none());
        }
        assert_eq!(shots(&mut world), 0, "still compiling");
        compiling.0.store(0, Ordering::Relaxed);
        for _ in 0..SETTLED - 1 {
            assert!(capture.step(&mut world).is_none());
        }
        assert_eq!(shots(&mut world), 0, "not settled yet");
        assert!(capture.step(&mut world).is_none());
        assert!(capture.step(&mut world).is_none());
        assert_eq!(shots(&mut world), 1, "one screenshot once settled");

        compiling.0.store(1, Ordering::Relaxed);
        let mut capture = job(&mut world);
        for _ in 0..PATIENCE {
            assert!(capture.step(&mut world).is_none());
        }
        assert_eq!(shots(&mut world), 2, "a stuck pipeline cannot hang it");
    }

    #[test]
    fn capture_encodes_in_memory_and_only_replaces_an_explicitly_confirmed_path() {
        let former_temp =
            std::env::temp_dir().join(format!("tecta-capture-{}-0.png", std::process::id()));
        let sentinel = b"unrelated file";
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&former_temp)
            .unwrap()
            .write_all(sentinel)
            .unwrap();
        let image = Image::new(
            Extent3d {
                width: 2,
                height: 1,
                depth_or_array_layers: 1,
            },
            TextureDimension::D2,
            vec![200, 100, 50, 255, 10, 20, 30, 128],
            TextureFormat::Rgba8UnormSrgb,
            RenderAssetUsages::default(),
        );
        let response = encode_capture(image.clone(), None, false).unwrap();
        assert_eq!(response["width"], 2);
        assert_eq!(response["height"], 1);
        assert!(response.get("path").is_none());
        assert_eq!(std::fs::read(&former_temp).unwrap(), sentinel);

        let error = encode_capture(image.clone(), Some(&former_temp), false).unwrap_err();
        assert_eq!(
            (error.code, error.param.as_deref()),
            ("file_exists", Some("overwrite"))
        );
        assert_eq!(std::fs::read(&former_temp).unwrap(), sentinel);

        let response_on_disk = encode_capture(image, Some(&former_temp), true).unwrap();
        let bytes = std::fs::read(&former_temp).unwrap();
        std::fs::remove_file(&former_temp).unwrap();
        assert_eq!(response_on_disk["path"], former_temp.display().to_string());
        assert_eq!(response["image_png_base64"], base64(&bytes));
        assert_eq!(
            response_on_disk["image_png_base64"],
            response["image_png_base64"]
        );
        assert_eq!(bytes[25], 2, "PNG IHDR must use RGB without alpha");
        let decoded = Image::from_buffer(
            &bytes,
            ImageType::Extension("png"),
            CompressedImageFormats::NONE,
            true,
            ImageSampler::Default,
            RenderAssetUsages::default(),
        )
        .unwrap()
        .try_into_dynamic()
        .unwrap()
        .into_rgb8();
        assert_eq!(decoded.dimensions(), (2, 1));
        assert_eq!(decoded.as_raw(), &[200, 100, 50, 10, 20, 30]);
    }
}
