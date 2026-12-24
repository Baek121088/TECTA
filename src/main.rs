//! TECTA — standalone architectural 3D editor.
//!
//! Viewport foundation: Unreal-style navigation, construction grid and
//! perspective/orthographic views.

// No console window beside the editor. `--mcp` talks through pipes, which
// work all the same.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app_icon;
mod array;
mod building;
mod camera;
mod cameras;
mod cloth;
mod commands;
mod connection;
mod copies;
mod dialog;
mod export;
mod file_output;
mod ghost;
mod gizmo;
mod glass;
mod grid;
mod history;
mod levels;
mod library;
mod lighting;
mod look;
mod mass;
mod materials;
mod modules;
mod navigation;
mod ornament;
mod paint;
mod paths;
mod placement;
mod preview;
mod project;
mod rendering;
mod scene;
mod script;
mod selection;
mod shape;
mod snapping;
mod solid;
mod stairs;
mod surfaces;
mod textures;
mod update;
mod uv;
mod validation;
mod views;
mod walls;
mod workspace;

use bevy::input::mouse::AccumulatedMouseScroll;
use bevy::prelude::*;
use bevy::window::WindowResolution;
use bevy::winit::{UpdateMode, WinitSettings};
use bevy_egui::EguiPlugin;
use std::time::Duration;

fn main() {
    // An AI client's end of the connection: stdio only, no window.
    if std::env::args().any(|a| a == "--mcp") {
        connection::mcp::run();
        return;
    }
    let launch = project::launch_path(std::env::args_os().skip(1));
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        if let Some(home) = project::installed_home(dir) {
            let _ = std::env::set_current_dir(home);
        } else if launch.is_some() {
            // Explorer starts the app in the project's folder. Relative
            // folders stay beside the program, as when it is started by itself.
            let _ = std::env::set_current_dir(dir);
        }
    }
    let mut app = App::new();
    app.add_plugins(DefaultPlugins.set(WindowPlugin {
        primary_window: Some(Window {
            title: format!("TECTA {}", env!("CARGO_PKG_VERSION")),
            resolution: WindowResolution::new(1600, 900),
            ..default()
        }),
        ..default()
    }))
    // An editor need not draw at the monitor's refresh rate (240 Hz on
    // some displays, which kept about three cores busy on an idle scene).
    // Input still updates at once; otherwise draw at 60 Hz, or 20 Hz in
    // the background. Simulations advance by elapsed time either way.
    .insert_resource(WinitSettings {
        focused_mode: at_rest(),
        unfocused_mode: UpdateMode::reactive_low_power(Duration::from_secs_f64(1.0 / 20.0)),
    })
    .add_systems(Last, pace)
    .add_plugins(EguiPlugin::default())
    .add_plugins(app_icon::AppIconPlugin)
    .add_plugins(project::ProjectPlugin)
    .add_plugins((
        rendering::RenderingPlugin,
        glass::GlassPlugin,
        scene::ScenePlugin,
        camera::CameraPlugin,
        views::ViewsPlugin,
        navigation::NavigationPlugin,
        grid::GridPlugin,
        selection::SelectionPlugin,
        gizmo::GizmoPlugin,
        snapping::SnappingPlugin,
        history::HistoryPlugin,
        walls::WallsPlugin,
    ))
    .add_plugins((
        surfaces::SurfacesPlugin,
        levels::LevelsPlugin,
        building::BuildingPlugin,
        library::LibraryPlugin,
        uv::UvPlugin,
        materials::MaterialsPlugin,
        (paint::PaintPlugin, shape::ShapePlugin),
        look::LookPlugin,
        lighting::LightingPlugin,
        cameras::CamerasPlugin,
        mass::MassPlugin,
        export::ExportPlugin,
    ))
    // Bevy takes at most 16 plugins per tuple.
    .add_plugins((
        array::ArrayPlugin,
        paths::PathsPlugin,
        placement::PlacementPlugin,
        workspace::WorkspacePlugin,
    ))
    .add_plugins((
        stairs::StairsPlugin,
        ornament::OrnamentPlugin,
        cloth::ClothPlugin,
        ghost::GhostPlugin,
        modules::ModulesPlugin,
        validation::ValidationPlugin,
        commands::CommandsPlugin,
        connection::ConnectionPlugin,
        script::ScriptPlugin,
        update::UpdatePlugin,
    ));
    if let Some(path) = launch {
        project::open_at_start(&mut app, path);
    }
    app.run();
    update::start_next();
}

/// How often the picture is drawn while nothing is being moved.
fn at_rest() -> UpdateMode {
    UpdateMode::reactive(Duration::from_secs_f64(1.0 / 60.0))
}

/// Draws as often as the monitor shows a picture while the view is turned or
/// something is dragged, and for a moment after.
fn pace(
    buttons: Res<ButtonInput<MouseButton>>,
    scroll: Res<AccumulatedMouseScroll>,
    time: Res<Time<Real>>,
    mut until: Local<f32>,
    mut settings: ResMut<WinitSettings>,
) {
    let now = time.elapsed_secs();
    if buttons.get_pressed().next().is_some() || scroll.delta != Vec2::ZERO {
        *until = now + 0.4;
    }
    let mode = if now < *until {
        UpdateMode::Continuous
    } else {
        at_rest()
    };
    if settings.focused_mode != mode {
        settings.focused_mode = mode;
    }
}
