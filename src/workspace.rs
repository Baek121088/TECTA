//! Workspace chrome, scene hierarchy and parameter inspector.
//!
//! All workspace controls float over the full-bleed 3D canvas as translucent
//! panels registered with
//! [`crate::glass::GlassSurfaces`].

mod actions;
mod array_bar;
pub(crate) mod chrome;
mod fence_bar;
mod floors;
mod glyphs;
mod icons;
mod mass_bar;
mod opening_bar;
mod ornament_bar;
mod panels;
pub(crate) use ornament_bar::lift as ornament_lift;
pub(crate) use panels::Faces;
mod roof_part_bar;
mod stair_bar;

use bevy::camera::ScalingMode;
use bevy::prelude::*;
use bevy::render::renderer::RenderAdapterInfo;
use bevy_egui::egui::{self, Color32, CornerRadius, RichText, Stroke, pos2, vec2};
use bevy_egui::{EguiContexts, EguiPrimaryContextPass};

use crate::camera::{SafeViewport, ViewportCamera};
use crate::gizmo::{GizmoMode, GizmoSpace};
use crate::glass::{GlassKind, GlassSurfaces};
use crate::history::{Change, History, HistoryRequest, Transaction};
use crate::navigation::FlyCamera;
use crate::scene::ObjectId;
use crate::selection::{SelectRequest, Selected};
use crate::snapping::{ROTATE_STEPS, SCALE_STEPS, Snapping, TRANSLATE_STEPS};
use crate::views::{ViewMode, ViewRequest};
use crate::walls::{
    BevelProfile, EdgeBevels, EdgeSelection, EdgeTool, EditorTool, MAX_ARC_SEGMENTS, Wall,
    WallDefaults, WallDraw, WallEdge, WallEdgeLines, WallEdit, WallShape, geometry,
};

use self::chrome::{
    ACCENT, ACCENT_BRIGHT, ACCENT_FILL, ACCENT_RIM, AXIS_COLORS, DOCK_PADDING, FIELD_FILL, MARGIN,
    MUTED, ON_ACCENT, RULE, TEXT, TOOL_SIZE, pane_heading, properties, section, show_glass_area,
};
use self::icons::Icon;

#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct WorkspacePass;

/// Bottom logical Y coordinate of the floating left tool dock, so the floor
/// lift capsule stacks cleanly right beneath it.
#[derive(Resource, Default, Clone, Copy)]
pub(super) struct LeftDockAnchor(pub f32);

pub struct WorkspacePlugin;

impl Plugin for WorkspacePlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<WorkspaceLayout>()
            .init_resource::<actions::Actions>()
            .add_systems(
                Update,
                (
                    actions::dispatch.before(crate::walls::WallInputSystems),
                    actions::run.run_if(actions::waiting),
                )
                    .chain(),
            );
        app.init_resource::<LeftDockAnchor>().add_systems(
            EguiPrimaryContextPass,
            (
                draw_workspace,
                floors::floor_lift,
                mass_bar::mass_bar,
                stair_bar::stair_bar,
                ornament_bar::ornament_bar,
                opening_bar::opening_bar,
                roof_part_bar::roof_part_bar,
                array_bar::array_bar,
                fence_bar::fence_bar,
                actions::list,
                crate::script::script_panel,
            )
                .chain()
                .in_set(WorkspacePass),
        );
    }
}

#[derive(Resource)]
pub(crate) struct WorkspaceLayout {
    styled: bool,
    hide_inspector: bool,
    hide_scene: bool,
    hide_details: bool,
    inspector_width: f32,
    resize_offset: Option<f32>,
    search: String,
    tab: DockTab,
}

impl Default for WorkspaceLayout {
    fn default() -> Self {
        Self {
            styled: false,
            hide_inspector: false,
            hide_scene: false,
            hide_details: false,
            inspector_width: 326.0,
            resize_offset: None,
            search: String::new(),
            tab: DockTab::Details,
        }
    }
}

/// Pages of the inspector sheet under the Outliner.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum DockTab {
    #[default]
    Details,
    Look,
    Output,
}

/// Scene object transforms for the Details panel. Walls are edited through
/// their parameters instead.
type SceneTransform<'a> = (&'a mut Transform, Option<&'a Selected>, &'a ObjectId);

type SceneTransformFilter = (
    Without<Wall>,
    Without<crate::walls::fixtures::WallFixture>,
    Without<crate::paths::FencePath>,
);

/// Walls for the Details panel.
type SceneWall<'a> = (
    &'a ObjectId,
    &'a Wall,
    Option<&'a Selected>,
    Option<&'a WallEdgeLines>,
);

/// Scene objects as the hierarchy panel shows them.
type HierarchyItem<'a> = (
    Entity,
    Option<&'a Name>,
    &'a ObjectId,
    Has<Selected>,
    Option<&'a Children>,
    Option<&'a ChildOf>,
    Has<Wall>,
    Option<&'a crate::surfaces::Surface>,
);

#[allow(clippy::too_many_arguments)]
fn draw_workspace(
    mut contexts: EguiContexts,
    (
        mut safe_viewport,
        mut glass,
        mut left_anchor,
        window,
        mut events,
        mut pointer,
        mut lighting,
        mut cameras,
        mut project,
        mut scripts,
    ): (
        ResMut<SafeViewport>,
        ResMut<GlassSurfaces>,
        ResMut<LeftDockAnchor>,
        Single<(Entity, &Window), With<bevy::window::PrimaryWindow>>,
        MessageReader<bevy::window::WindowEvent>,
        Local<Option<Vec2>>,
        crate::lighting::ui::LightingUiParams,
        crate::cameras::ui::CameraUiParams,
        ResMut<crate::project::Project>,
        ResMut<crate::script::Scripts>,
    ),
    adapter: Option<Res<RenderAdapterInfo>>,
    camera: Single<(&FlyCamera, &Projection), With<ViewportCamera>>,
    view: Res<State<ViewMode>>,
    mut view_requests: MessageWriter<ViewRequest>,
    objects: Query<HierarchyItem>,
    mut select_requests: MessageWriter<SelectRequest>,
    mut scene: Query<SceneTransform, SceneTransformFilter>,
    mut gizmo_mode: ResMut<GizmoMode>,
    mut gizmo_space: ResMut<GizmoSpace>,
    mut snapping: ResMut<Snapping>,
    mut history: ResMut<History>,
    mut history_requests: MessageWriter<HistoryRequest>,
    (
        mut open_edit,
        (mut layout, mut actions),
        marquee,
        mut desk,
        mass_edit,
        mass_defaults,
        masses,
        mut surface_panel,
        mut roof_draw,
        mut level_panel,
        levels,
        mut building,
        mut library,
        mut display,
    ): (
        Local<Option<OpenEdit>>,
        (ResMut<WorkspaceLayout>, ResMut<actions::Actions>),
        Res<crate::selection::Marquee>,
        ResMut<crate::mass::design::Desk>,
        Res<crate::mass::MassEdit>,
        Res<crate::mass::MassDefaults>,
        Query<(&crate::mass::Mass, &GlobalTransform)>,
        ResMut<crate::surfaces::SurfacePanel>,
        ResMut<crate::surfaces::draw::RoofDraw>,
        ResMut<crate::levels::LevelPanel>,
        Res<crate::levels::Levels>,
        ResMut<crate::building::Building>,
        ResMut<crate::library::Library>,
        ResMut<crate::rendering::DisplaySettings>,
    ),
    (
        mut tool,
        mut wall_defaults,
        mut wall_edit,
        walls,
        draw,
        mut wall_edit_owned,
        edge_selection,
        edge_tool,
        mut look,
        mut capture,
        mut export,
        rooms,
        fence_draw,
        (mut material_lib, mut placement, mut modules_lib),
        mut cloth,
    ): (
        ResMut<EditorTool>,
        ResMut<WallDefaults>,
        ResMut<WallEdit>,
        Query<SceneWall>,
        Res<WallDraw>,
        Local<bool>,
        Res<EdgeSelection>,
        Res<EdgeTool>,
        ResMut<crate::look::Look>,
        ResMut<crate::look::Capture>,
        ResMut<crate::export::Export>,
        Res<crate::surfaces::Rooms>,
        Res<crate::paths::FenceDraw>,
        (
            ResMut<crate::materials::MaterialLibrary>,
            ResMut<crate::placement::PlacementSettings>,
            ResMut<crate::modules::AssemblyLibrary>,
        ),
        crate::cloth::Panel,
    ),
) -> Result {
    let (window_id, window) = *window;
    let buttons = crate::selection::pointer_buttons(window_id, &mut pointer, events.read());
    if buttons.press.is_some() || !window.focused {
        layout.resize_offset = None;
    }
    glass.clear();

    let (fly_camera, projection) = *camera;
    let view = *view.get();
    let ctx = contexts.ctx_mut()?;
    if !layout.styled {
        chrome::apply_theme(ctx);
        layout.styled = true;
    }

    let screen = ctx.viewport_rect();
    if capture.hiding() {
        surface_panel.dock = None;
        safe_viewport.set_if_neq(SafeViewport(Some(screen)));
        return Ok(());
    }

    let window_width = screen.width();
    let window_height = screen.height();
    let top_y = 12.0;

    // -----------------------------------------------------------------------
    // Background viewport overlays (selection marquee & cinematic frame guides)
    // -----------------------------------------------------------------------
    let bg_painter = ctx.layer_painter(egui::LayerId::new(
        egui::Order::Background,
        egui::Id::new("viewport_overlays"),
    ));
    if let Some(active_id) = cameras
        .preview
        .blocks_editor_camera()
        .then_some(cameras.preview.active)
        .flatten()
        && let Some((_, _, _, cam, _)) =
            cameras.cameras.iter().find(|(_, id, ..)| **id == active_id)
    {
        let geom =
            crate::cameras::guides::compute_guides(screen, cam.frame_aspect_ratio(), cam.guides);
        crate::cameras::guides::paint_composition_guides(&bg_painter, &geom, false);
    } else {
        if look.enabled && view == ViewMode::Perspective {
            panels::paint_guides(&bg_painter, screen, &look);
        }
        let extra = crate::cameras::CompositionGuides {
            rule_of_thirds: !look.enabled && look.thirds,
            golden_ratio: cameras.editor_guides.golden_ratio,
            center: cameras.editor_guides.center,
            safe_areas: cameras.editor_guides.safe_areas,
        };
        if extra.any() && view == ViewMode::Perspective {
            let ratio = look.enabled.then(|| look.aspect.ratio()).flatten();
            let geom = crate::cameras::guides::compute_guides(screen, ratio, extra);
            crate::cameras::guides::paint_composition_guides(&bg_painter, &geom, false);
        }
    }
    if let Some(pip_rect) = cameras.preview.pip_rect
        && let Some(active_id) = cameras.preview.active
        && let Some((_, _, name, cam, _)) =
            cameras.cameras.iter().find(|(_, id, ..)| **id == active_id)
    {
        let geom = crate::cameras::guides::compute_guides(pip_rect, None, cam.guides);
        crate::cameras::guides::paint_composition_guides(&bg_painter, &geom, true);
        let title = name.map_or_else(|| format!("Camera {}", active_id.0), |n| n.to_string());
        bg_painter.text(
            pos2(pip_rect.left() + 8.0, pip_rect.top() + 6.0),
            egui::Align2::LEFT_TOP,
            format!("{title} · {:.0} mm", cam.focal_length_mm),
            egui::FontId::proportional(11.0),
            Color32::WHITE,
        );
    }
    let gesture = if *tool == EditorTool::Edge {
        &edge_tool.marquee
    } else {
        &*marquee
    };
    if let Some(bounds) = gesture.bounds {
        let rect = egui::Rect::from_min_max(
            pos2(bounds.min.x, bounds.min.y),
            pos2(bounds.max.x, bounds.max.y),
        );
        bg_painter.rect_filled(rect, 4.0, ACCENT.gamma_multiply(0.14));
        bg_painter.rect_stroke(
            rect,
            4.0,
            Stroke::new(1.25, ACCENT_BRIGHT),
            egui::StrokeKind::Inside,
        );
    }

    // -----------------------------------------------------------------------
    // Top Floating Row (3 balanced spatial islands)
    // -----------------------------------------------------------------------
    let ultrawide = window_width >= 1800.0;
    let wide = window_width >= 1460.0;
    let medium = window_width >= 1120.0;

    // 1. Top-Left Capsule: Brand, Project Drawers & Undo/Redo
    let (top_left_rect, _) = show_glass_area(
        ctx,
        &mut glass,
        "header_left",
        pos2(MARGIN, top_y),
        egui::Align2::LEFT_TOP,
        egui::Margin::symmetric(10, 6),
        GlassKind::Capsule,
        |ui| {
            ui.horizontal_centered(|ui| {
                ui.spacing_mut().item_spacing.x = 3.0;
                ui.add_space(4.0);
                chrome::brand(ui, |ui| {
                    project.menu(ui);
                    if ui.button("Python script…").clicked() {
                        scripts.open = true;
                    }
                })
                .on_hover_text(format!(
                    "TECTA {} · Project menu",
                    env!("CARGO_PKG_VERSION")
                ));
                ui.add_space(4.0);
                chrome::divider(ui);

                if medium {
                    if chrome::icon_button_clipped(
                        ui,
                        Icon::Levels,
                        &levels.current().name,
                        level_panel.open,
                        if wide { 118.0 } else { 90.0 },
                    )
                    .on_hover_text("Building levels (Ctrl+L)")
                    .clicked()
                    {
                        level_panel.open = !level_panel.open;
                    }
                    if chrome::icon_button(
                        ui,
                        Icon::Building,
                        ultrawide.then_some("Building"),
                        building.open,
                    )
                    .on_hover_text("Building visibility filters (Ctrl+Shift+B)")
                    .clicked()
                    {
                        building.open = !building.open;
                    }
                    if chrome::icon_button(
                        ui,
                        Icon::Surface,
                        ultrawide.then_some("Surfaces"),
                        surface_panel.open,
                    )
                    .on_hover_text("Floors, ceilings and roofs (Ctrl+F)")
                    .clicked()
                    {
                        surface_panel.open = !surface_panel.open;
                        if surface_panel.open {
                            layout.hide_inspector = false;
                        }
                        if *tool == EditorTool::Roof {
                            *tool = EditorTool::Select;
                        }
                    }
                    if chrome::icon_button(
                        ui,
                        Icon::Assets,
                        ultrawide.then_some("Assets"),
                        library.open,
                    )
                    .on_hover_text("Asset library (Ctrl+Space)")
                    .clicked()
                    {
                        library.open = !library.open;
                    }
                    if chrome::icon_button(
                        ui,
                        Icon::Material,
                        ultrawide.then_some("Materials"),
                        material_lib.open,
                    )
                    .on_hover_text("PBR material library (Ctrl+M)")
                    .clicked()
                    {
                        material_lib.open = !material_lib.open;
                    }
                    if chrome::icon_button(
                        ui,
                        Icon::Focus,
                        ultrawide.then_some("Place"),
                        placement.open,
                    )
                    .on_hover_text("Interior placement modes, offsets & grouping (Ctrl+Shift+P)")
                    .clicked()
                    {
                        placement.open = !placement.open;
                    }
                    if chrome::icon_button(
                        ui,
                        Icon::Shuffle,
                        ultrawide.then_some("Modules"),
                        modules_lib.open,
                    )
                    .on_hover_text("Smart arrays, mirrors & reusable modules (Ctrl+Shift+M)")
                    .clicked()
                    {
                        modules_lib.open = !modules_lib.open;
                    }
                } else {
                    chrome::icon_menu(ui, Some(Icon::Levels), "Project", 0.0, |ui| {
                        ui.toggle_value(&mut level_panel.open, "Levels");
                        ui.toggle_value(&mut building.open, "Building");
                        if ui
                            .toggle_value(&mut surface_panel.open, "Surfaces")
                            .clicked()
                            && surface_panel.open
                        {
                            layout.hide_inspector = false;
                        }
                        ui.toggle_value(&mut library.open, "Assets");
                        ui.toggle_value(&mut material_lib.open, "Materials");
                        ui.toggle_value(&mut placement.open, "Placement");
                        ui.toggle_value(&mut modules_lib.open, "Modules");
                    });
                }

                chrome::divider(ui);
                for (label, icon, action, shortcut, request) in [
                    (
                        "Undo",
                        Icon::Undo,
                        history.undo_label(),
                        "Ctrl+Z",
                        HistoryRequest::Undo,
                    ),
                    (
                        "Redo",
                        Icon::Redo,
                        history.redo_label(),
                        "Ctrl+Y",
                        HistoryRequest::Redo,
                    ),
                ] {
                    let hint = action.map_or_else(
                        || format!("{label} ({shortcut})"),
                        |action| format!("{label} {action} ({shortcut})"),
                    );
                    if ui
                        .add_enabled_ui(action.is_some(), |ui| {
                            chrome::icon_button(ui, icon, None, false)
                        })
                        .inner
                        .on_hover_text(&hint)
                        .on_disabled_hover_text(hint)
                        .clicked()
                    {
                        history_requests.write(request);
                    }
                }
            });
        },
    );

    // 2. Top-Center Capsule: Viewpoint, Shading, Cinematic Look & Capture
    // Centred, but pushed right when the left capsule would reach under it
    // (its width is last frame's).
    let center_width = ctx
        .memory(|m| m.area_rect(egui::Id::new("header_center")))
        .map_or(0.0, |r| r.width());
    let center_x = (window_width * 0.5).max(top_left_rect.right() + MARGIN + center_width * 0.5);
    let (top_center_rect, _) = show_glass_area(
        ctx,
        &mut glass,
        "header_center",
        pos2(center_x, top_y),
        egui::Align2::CENTER_TOP,
        egui::Margin::symmetric(10, 6),
        GlassKind::Capsule,
        |ui| {
            ui.horizontal_centered(|ui| {
                ui.spacing_mut().item_spacing.x = 3.0;
                chrome::icon_menu(ui, Some(Icon::View), view.label(), 116.0, |ui| {
                    for mode in ViewMode::ALL {
                        ui.horizontal(|ui| {
                            if ui.selectable_label(mode == view, mode.label()).clicked() {
                                view_requests.write(ViewRequest(mode));
                                ui.close();
                            }
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    ui.label(
                                        RichText::new(mode.shortcut()).monospace().color(MUTED),
                                    );
                                },
                            );
                        });
                    }
                })
                .on_hover_text("Camera projection");

                let mut cam_list: Vec<(ObjectId, String)> = cameras
                    .cameras
                    .iter()
                    .map(|(_, id, name, _, _)| {
                        let label =
                            name.map_or_else(|| format!("Camera {}", id.0), |n| n.to_string());
                        (*id, label)
                    })
                    .collect();
                cam_list.sort_by_key(|(id, _)| *id);
                if !cam_list.is_empty() || cameras.preview.active.is_some() {
                    chrome::divider(ui);
                    crate::cameras::ui::top_bar_switcher(
                        ui,
                        &mut cameras.preview,
                        &mut cameras.switch_requests,
                        &cam_list,
                    );
                }

                chrome::divider(ui);
                let mut next = *display;
                if wide {
                    chrome::shading(ui, &mut next);
                } else {
                    chrome::icon_menu(ui, None, "Display", 0.0, |ui| {
                        ui.vertical(|ui| chrome::shading(ui, &mut next));
                    });
                }
                display.set_if_neq(next);

                chrome::divider(ui);
                let cinematic = look.enabled;
                if chrome::icon_button(ui, Icon::Film, wide.then_some("Cinematic"), cinematic)
                    .on_hover_text(if view == ViewMode::Perspective {
                        "Cinematic look: physical sky, sun, exposure and lens (Look tab)"
                    } else {
                        "Cinematic look (Perspective view only)"
                    })
                    .clicked()
                {
                    look.enabled = !cinematic;
                    if look.enabled {
                        layout.tab = DockTab::Look;
                        layout.hide_inspector = false;
                        surface_panel.open = false;
                    }
                }
                if ui
                    .add_enabled_ui(!capture.hiding(), |ui| {
                        chrome::icon_button(ui, Icon::Camera, None, false)
                    })
                    .inner
                    .on_hover_text("Capture clean viewport PNG to captures/ (F9)")
                    .clicked()
                {
                    capture.requested = true;
                }
            });
        },
    );

    // 3. Top-Right Capsule: Transform Gizmo, Space, Snapping & Inspector Toggle
    let (top_right_rect, _) = show_glass_area(
        ctx,
        &mut glass,
        "header_right",
        pos2(window_width - MARGIN, top_y),
        egui::Align2::RIGHT_TOP,
        egui::Margin::symmetric(10, 6),
        GlassKind::Capsule,
        |ui| {
            ui.horizontal_centered(|ui| {
                ui.spacing_mut().item_spacing.x = 3.0;
                if medium {
                    for mode in GizmoMode::ALL {
                        if chrome::icon_button(
                            ui,
                            Icon::of_gizmo(mode),
                            None,
                            *tool == EditorTool::Select && *gizmo_mode == mode,
                        )
                        .on_hover_text(format!("{} ({})", mode.label(), mode.shortcut()))
                        .clicked()
                        {
                            *tool = EditorTool::Select;
                            *gizmo_mode = mode;
                            surface_panel.open = false;
                        }
                    }
                    chrome::divider(ui);
                    let local = *gizmo_mode == GizmoMode::Scale;
                    let space = if local {
                        GizmoSpace::Local
                    } else {
                        *gizmo_space
                    };
                    let space_icon = match space {
                        GizmoSpace::World => Icon::World,
                        GizmoSpace::Local => Icon::Local,
                    };
                    if ui
                        .add_enabled_ui(!local, |ui| {
                            chrome::icon_button(
                                ui,
                                space_icon,
                                wide.then_some(space.label()),
                                false,
                            )
                        })
                        .inner
                        .on_hover_text("Transform coordinate space (X)")
                        .on_disabled_hover_text("Scale always uses local axes")
                        .clicked()
                    {
                        *gizmo_space = match space {
                            GizmoSpace::World => GizmoSpace::Local,
                            GizmoSpace::Local => GizmoSpace::World,
                        };
                    }
                    let snap_label = snapping
                        .translate_step()
                        .map_or_else(|| "Snap".to_owned(), |step| format!("{step} m"));
                    chrome::icon_menu(ui, Some(Icon::Snap), &snap_label, 84.0, |ui| {
                        snap_controls(ui, &mut snapping);
                    })
                    .on_hover_text("Grid & surface snapping");
                } else {
                    chrome::icon_menu(ui, Some(Icon::Move), "Transform", 0.0, |ui| {
                        transform_controls(ui, &mut gizmo_mode, &mut gizmo_space, *tool);
                        ui.separator();
                        snap_controls(ui, &mut snapping);
                    });
                }

                chrome::divider(ui);
                if chrome::icon_button(ui, Icon::Help, None, actions.help)
                    .on_hover_text("Everything TECTA can do, with its keys (F1)")
                    .clicked()
                {
                    actions.request(actions::Action::Help);
                }
                let inspector_shown = !layout.hide_inspector
                    && (!layout.hide_scene || !layout.hide_details || surface_panel.open);
                if chrome::icon_button(ui, Icon::Panels, None, inspector_shown)
                    .on_hover_text("Toggle Inspector sheet (F4)")
                    .clicked()
                {
                    layout.hide_inspector = !layout.hide_inspector;
                    if !layout.hide_inspector && layout.hide_scene && layout.hide_details {
                        layout.hide_scene = false;
                        layout.hide_details = false;
                    }
                }
                chrome::icon_menu(ui, None, "", 24.0, |ui| {
                    let mut show_scene = !layout.hide_scene;
                    let mut show_details = !layout.hide_details;
                    ui.checkbox(&mut show_scene, "Outliner");
                    ui.checkbox(&mut show_details, "Details");
                    ui.checkbox(&mut surface_panel.open, "Surfaces");
                    layout.hide_scene = !show_scene;
                    layout.hide_details = !show_details;
                    if show_scene || show_details || surface_panel.open {
                        layout.hide_inspector = false;
                    }
                })
                .on_hover_text("Configure visible inspector sections");
            });
        },
    );

    let top_bar_bottom = top_left_rect
        .bottom()
        .max(top_center_rect.bottom())
        .max(top_right_rect.bottom());
    let dock_top = top_bar_bottom + 12.0;

    // -----------------------------------------------------------------------
    // Left Floating Tool Dock
    // -----------------------------------------------------------------------
    let (tool_dock_rect, _) =
        show_glass_area(
            ctx,
            &mut glass,
            "tool_dock",
            pos2(MARGIN, dock_top),
            egui::Align2::LEFT_TOP,
            egui::Margin::same(DOCK_PADDING),
            GlassKind::Capsule,
            |ui| {
                ui.set_width(TOOL_SIZE);
                let max_dock_h = (window_height - dock_top - 210.0).max(200.0);
                egui::ScrollArea::vertical()
                .id_salt("tool_scroll")
                .max_height(max_dock_h)
                .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    for (mode, icon, name, hint) in [
                        (EditorTool::Select, Icon::Select, "Select", "Select objects (Q)"),
                        (
                            EditorTool::Wall,
                            Icon::Wall,
                            "Wall",
                            "Wall: draw straight or curved walls (L)",
                        ),
                        (EditorTool::Edge, Icon::Edge, "Edge", "Edge: edit edges (B)"),
                        (
                            EditorTool::Mass,
                            Icon::Mass,
                            "Mass",
                            "Mass: draw blocks; push/pull, inset and taper faces (M)",
                        ),
                        (
                            EditorTool::Opening,
                            Icon::Opening,
                            "Opening",
                            "Opening: windows, doors, niches and oculi in walls (O)",
                        ),
                        (
                            EditorTool::Roof,
                            Icon::Roof,
                            "Roof",
                            "Roof: click a building to put a roof on it, or drag one (G)",
                        ),
                        (
                            EditorTool::RoofPart,
                            Icon::Dormer,
                            "Roof part",
                            "Roof part: dormers, cross gables, chimneys and skylights on roofs (U)",
                        ),
                        (
                            EditorTool::Array,
                            Icon::Array,
                            "Array",
                            "Array: repeat the selection in a line, a ring or along a wall (T)",
                        ),
                        (
                            EditorTool::Fence,
                            Icon::Fence,
                            "Fence",
                            "Fence & railing path: click or drag control points with snapping (P)",
                        ),
                    ] {
                        if chrome::tool_button(ui, icon, name, *tool == mode)
                            .on_hover_text(hint)
                            .clicked()
                        {
                            *tool = mode;
                            if mode == EditorTool::Roof {
                                layout.tab = DockTab::Details;
                                layout.hide_inspector = false;
                            }
                            surface_panel.open = false;
                        }
                    }
                });
            },
        );
    left_anchor.0 = tool_dock_rect.bottom();

    // -----------------------------------------------------------------------
    // Right Floating Inspector Sheet (resizable)
    // -----------------------------------------------------------------------
    let mut transform_active = false;
    let mut light_active = false;
    let mut camera_active = false;
    let mut wall_active = false;
    surface_panel.dock = None;

    let show_inspector = !layout.hide_inspector
        && (!layout.hide_scene || !layout.hide_details || surface_panel.open);
    let max_inspector_w = (window_width * 0.38).clamp(284.0, 480.0);
    layout.inspector_width = layout.inspector_width.clamp(284.0, max_inspector_w);
    let inspector_h = (window_height - dock_top - MARGIN).max(160.0);

    let inspector_left = if show_inspector {
        let width = layout.inspector_width;
        let x = (window_width - MARGIN - width).max(tool_dock_rect.right() + 24.0);

        let (sheet_rect, _) = show_glass_area(
            ctx,
            &mut glass,
            chrome::INSPECTOR_ID,
            pos2(x, dock_top),
            egui::Align2::LEFT_TOP,
            egui::Margin::symmetric(13, 12),
            GlassKind::Sheet,
            |ui| {
                let inner_w = (width - 26.0).max(200.0);
                let inner_h = (inspector_h - 24.0).max(120.0);
                ui.set_min_size(vec2(inner_w, inner_h));
                ui.set_max_size(vec2(inner_w, inner_h));

                if !layout.hide_scene {
                    let count = objects.iter().count();
                    pane_heading(ui, "Outliner", |ui| {
                        chrome::badge(ui, &format!("{count}"));
                        if crate::cameras::ui::add_camera_button(ui, &mut cameras.spawn_requests) {
                            *tool = EditorTool::Select;
                            layout.tab = DockTab::Details;
                            layout.hide_details = false;
                            surface_panel.open = false;
                        }
                        if crate::lighting::ui::add_light_menu(ui, &mut lighting.spawn_requests) {
                            *tool = EditorTool::Select;
                            layout.tab = DockTab::Details;
                            layout.hide_details = false;
                            surface_panel.open = false;
                        }
                    });
                    // Recessed glass search pill.
                    egui::Frame::new()
                        .fill(FIELD_FILL)
                        .stroke(Stroke::new(
                            1.0,
                            Color32::from_rgba_unmultiplied(255, 255, 255, 24),
                        ))
                        .corner_radius(CornerRadius::same(chrome::CONTROL_RADIUS))
                        .inner_margin(egui::Margin::symmetric(8, 3))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 4.0;
                                chrome::glyph(ui, Icon::Search);
                                ui.add(
                                    egui::TextEdit::singleline(&mut layout.search)
                                        .frame(egui::Frame::NONE)
                                        .desired_width(ui.available_width())
                                        .hint_text("Find object…"),
                                );
                            });
                        });
                    ui.add_space(6.0);
                    let fraction = if surface_panel.open { 0.19 } else { 0.28 };
                    let list_h = if layout.hide_details && !surface_panel.open {
                        ui.available_height()
                    } else {
                        (inner_h * fraction).clamp(64.0, 260.0)
                    };
                    egui::ScrollArea::vertical()
                        .id_salt("scene_objects")
                        .auto_shrink([false, false])
                        .max_height(list_h)
                        .show(ui, |ui| {
                            ui.spacing_mut().item_spacing.y = 2.0;
                            let search = layout.search.trim().to_lowercase();
                            let mut roots: Vec<_> = objects
                                .iter()
                                .filter(|item| {
                                    if search.is_empty() {
                                        item.5
                                            .is_none_or(|parent| !objects.contains(parent.parent()))
                                    } else {
                                        item.1.is_some_and(|n| {
                                            n.as_str().to_lowercase().contains(&search)
                                        }) || item.2.0.to_string() == search
                                    }
                                })
                                .map(|item| (*item.2, item.0))
                                .collect();
                            roots.sort();
                            if roots.is_empty() {
                                ui.weak("No objects");
                            }
                            for (_, entity) in roots {
                                hierarchy_node(
                                    ui,
                                    entity,
                                    &objects,
                                    &mut select_requests,
                                    !search.is_empty(),
                                );
                            }
                        });
                    ui.add_space(6.0);
                    if !layout.hide_details || surface_panel.open {
                        chrome::rule(ui, RULE);
                        ui.add_space(8.0);
                    }
                }

                if surface_panel.open {
                    surface_panel.dock = Some(ui.available_rect_before_wrap());
                } else if !layout.hide_details {
                    chrome::tab_strip(
                        ui,
                        &mut layout.tab,
                        &[
                            (DockTab::Details, Icon::Sliders, "Details"),
                            (DockTab::Look, Icon::Sun, "Look"),
                            (DockTab::Output, Icon::Export, "Output"),
                        ],
                    );
                    match layout.tab {
                        DockTab::Look => {
                            egui::ScrollArea::vertical()
                                .id_salt("look_fields")
                                .auto_shrink([false, false])
                                .show(ui, |ui| {
                                    let mut edited = *look;
                                    panels::look_panel(
                                        ui,
                                        &mut edited,
                                        &mut capture,
                                        view == ViewMode::Perspective,
                                    );
                                    look.set_if_neq(edited);
                                    if crate::cameras::ui::look_cameras_section(ui, &mut cameras) {
                                        *tool = EditorTool::Select;
                                        layout.tab = DockTab::Details;
                                    }
                                    let light_count = lighting.lights.iter().count();
                                    if crate::lighting::ui::place_lights_section(
                                        ui,
                                        &mut lighting.spawn_requests,
                                        light_count,
                                    ) {
                                        *tool = EditorTool::Select;
                                        layout.tab = DockTab::Details;
                                    }
                                    crate::lighting::ui::hdri_section(ui, &mut lighting.hdri);
                                });
                        }
                        DockTab::Output => {
                            egui::ScrollArea::vertical()
                                .id_salt("output_fields")
                                .auto_shrink([false, false])
                                .show(ui, |ui| {
                                    panels::output_panel(ui, &mut capture, &mut export);
                                });
                        }
                        DockTab::Details => {
                            egui::ScrollArea::vertical()
                                .id_salt("inspector_fields")
                                .auto_shrink([false, false])
                                .show(ui, |ui| match *tool {
                                    EditorTool::Wall => {
                                        section(ui, "New wall");
                                        wall_defaults_panel(ui, &mut wall_defaults);
                                    }
                                    EditorTool::Edge if edge_selection.edges.is_empty() => {
                                        section(ui, "Edge selection");
                                        chrome::card(ui, |ui| {
                                            ui.label(
                                                RichText::new(
                                                    "Click an edge or drag a box around several edges. Shift toggles the selection.",
                                                )
                                                .color(MUTED),
                                            );
                                        });
                                    }
                                    EditorTool::Edge => {
                                        let groups = edge_selection.by_wall();
                                        wall_active = wall_details(
                                            ui,
                                            &walls,
                                            &mut wall_edit,
                                            &mut wall_edit_owned,
                                            &groups,
                                            &rooms.0,
                                        );
                                    }
                                    EditorTool::Array => {
                                        section(ui, "Array");
                                        chrome::card(ui, |ui| {
                                            ui.label(
                                                RichText::new(
                                                    "Select objects first, then configure Line, Ring or Along wall in the top bar. Drag to set the step, click to place a ring centre, or click a wall to follow. Press Enter to commit as one undo step.",
                                                )
                                                .color(MUTED),
                                            );
                                        });
                                    }
                                    EditorTool::Fence => {
                                        section(ui, "Fence & railing path");
                                        chrome::card(ui, |ui| {
                                            ui.label(
                                                RichText::new(
                                                    "Click or drag to place control points with snapping. Click the first point to close a loop, or press Enter / Right-click to finish. Select a path to drag points, click midpoints to insert, or right-click points to delete.",
                                                )
                                                .color(MUTED),
                                            );
                                        });
                                    }
                                    EditorTool::Roof => {
                                        section(ui, "New roof");
                                        roof_draw.fields(ui);
                                    }
                                    EditorTool::RoofPart => {
                                        section(ui, "Roof parts");
                                        chrome::card(ui, |ui| {
                                            ui.label(
                                                RichText::new(
                                                    "Click a roof to place the selected dormer, cross gable, chimney or skylight; drag to slide it into place. Click any part to edit or press Delete to remove.",
                                                )
                                                .color(MUTED),
                                            );
                                        });
                                    }
                                    EditorTool::Opening => {
                                        section(ui, "Openings");
                                        chrome::card(ui, |ui| {
                                            ui.label(
                                                RichText::new(
                                                    "Click a wall face to cut a window, door, arch or niche; drag to slide it. Click an existing opening to adjust its head, row, orders, arch ring, sill or balcony in the top bar.",
                                                )
                                                .color(MUTED),
                                            );
                                        });
                                    }
                                    EditorTool::Mass => {
                                        mass_bar::inspector(
                                            ui,
                                            &mass_edit,
                                            &masses,
                                            &mut desk,
                                            mass_defaults.inspect,
                                        );
                                    }
                                    EditorTool::Select => {
                                        let any_wall = walls
                                            .iter()
                                            .any(|(_, _, selected, _)| selected.is_some());
                                        let any_object = scene
                                            .iter()
                                            .any(|(_, selected, _)| selected.is_some());
                                        if let Some(s) = objects.iter().find_map(|o| {
                                            o.7.filter(|s| o.3 && s.level == levels.active)
                                        }) {
                                            let action = if s.roof {
                                                "Edit roof"
                                            } else if s.ceiling {
                                                "Edit ceiling"
                                            } else {
                                                "Edit floor"
                                            };
                                            let btn = egui::Button::new(
                                                RichText::new(action).color(ON_ACCENT),
                                            )
                                            .fill(ACCENT_FILL)
                                            .stroke(Stroke::new(1.0, ACCENT_RIM));
                                            if ui
                                                .add_sized([ui.available_width(), 32.0], btn)
                                                .clicked()
                                            {
                                                surface_panel.open = true;
                                            }
                                            ui.add_space(6.0);
                                        }
                                        if any_object {
                                            transform_active =
                                                details_panel(ui, &mut scene, &mut open_edit);
                                        }
                                        if lighting.lights.iter().any(|(_, _, s)| s.is_some()) {
                                            if any_object {
                                                ui.add_space(6.0);
                                            }
                                            light_active = crate::lighting::ui::light_details_panel(
                                                ui,
                                                &mut lighting.lights,
                                                &mut lighting.open_edit,
                                            );
                                        }
                                        if cameras
                                            .cameras
                                            .iter()
                                            .any(|(_, _, _, _, s)| s.is_some())
                                        {
                                            if any_object {
                                                ui.add_space(6.0);
                                            }
                                            camera_active = crate::cameras::ui::camera_details_panel(
                                                ui,
                                                &mut cameras,
                                                &mut capture,
                                            );
                                        }
                                        if any_wall {
                                            if any_object {
                                                ui.add_space(10.0);
                                            }
                                            wall_active = wall_details(
                                                ui,
                                                &walls,
                                                &mut wall_edit,
                                                &mut wall_edit_owned,
                                                &[],
                                                &rooms.0,
                                            );
                                        } else if !any_object {
                                            actions::guide(ui, &mut actions);
                                        }
                                        ui.collapsing("Architectural cloth", |ui| {
                                            cloth.show(ui, &mut history, levels.current().elevation);
                                        });
                                    }
                                });
                        }
                    }
                }
            },
        );

        // Sleek invisible edge resize grip along the left rim of the floating sheet.
        let grip_rect = egui::Rect::from_min_max(
            pos2(sheet_rect.left() - 4.0, sheet_rect.top() + 24.0),
            pos2(sheet_rect.left() + 4.0, sheet_rect.bottom() - 24.0),
        );
        egui::Area::new(egui::Id::new("inspector_resize_grip"))
            // Above the sheet: clicking in the inspector raises its layer, and
            // its fill would hide the grip and take the inner half of the grab.
            .order(egui::Order::Foreground)
            .movable(false)
            .fixed_pos(grip_rect.min)
            .show(ctx, |ui| {
                let (rect, resp) = ui.allocate_exact_size(grip_rect.size(), egui::Sense::drag());
                let resp = resp.on_hover_cursor(egui::CursorIcon::ResizeHorizontal);
                // As with viewport drags, use the original press even if the entire
                // resize happened between two frames. Preserve the grab offset.
                let scale = window.scale_factor() / ctx.pixels_per_point();
                if let Some(press) = buttons.press {
                    let p = pos2(press.x * scale, press.y * scale);
                    if grip_rect.contains(p) && ctx.layer_id_at(p) == Some(ui.layer_id()) {
                        layout.resize_offset = Some(p.x - sheet_rect.left());
                    }
                }
                if let Some(offset) = layout.resize_offset
                    && let Some(pos) = buttons.release.or(window.cursor_position())
                {
                    layout.inspector_width = (window_width - MARGIN - pos.x * scale + offset)
                        .clamp(284.0, max_inspector_w);
                }
                if buttons.release.is_some() {
                    layout.resize_offset = None;
                }
                if resp.hovered() || layout.resize_offset.is_some() {
                    let pill = egui::Rect::from_center_size(
                        pos2(sheet_rect.left() + 2.0, rect.center().y),
                        vec2(3.5, 44.0),
                    );
                    ui.painter().rect_filled(
                        pill,
                        2.0,
                        if layout.resize_offset.is_some() {
                            ACCENT_BRIGHT
                        } else {
                            Color32::from_white_alpha(130)
                        },
                    );
                }
            });

        sheet_rect.left()
    } else {
        window_width
    };

    // Compute the unobstructed central canvas rect for floating tool bars & status pill.
    let safe_left = tool_dock_rect.right() + MARGIN;
    let safe_right = (inspector_left - MARGIN).max(safe_left + 180.0);
    let safe_top = dock_top;
    let safe_bottom = (window_height - MARGIN - 36.0 - 8.0).max(safe_top + 120.0);
    let safe = egui::Rect::from_min_max(pos2(safe_left, safe_top), pos2(safe_right, safe_bottom));
    safe_viewport.set_if_neq(SafeViewport(Some(safe)));
    chrome::publish_safe_rect(ctx, safe);

    // -----------------------------------------------------------------------
    // Bottom Floating Status Pill
    // -----------------------------------------------------------------------
    let (readout, hint) = match *tool {
        EditorTool::Wall if !draw.available => (
            "Wall".to_owned(),
            "Switch to Perspective or Top to draw walls",
        ),
        EditorTool::Wall => (
            draw.readout().map_or_else(
                || "Wall".to_owned(),
                |(length, angle, radius)| {
                    let text = format!("{length:.3} m · {angle:.1}°");
                    radius.map_or(text.clone(), |r| format!("{text} · R {r:.3} m"))
                },
            ),
            "Click or drag endpoints · Esc ends run",
        ),
        EditorTool::Edge => (
            edge_tool.readout.map_or_else(
                || match edge_selection.edges.len() {
                    0 => edge_tool
                        .hovered
                        .map_or_else(|| "Edge".to_owned(), |(_, edge)| edge.label()),
                    1 => "1 edge".to_owned(),
                    count => format!("{count} edges"),
                },
                |width| format!("Width {width:.3} m"),
            ),
            if edge_tool.modal() {
                "Move or type offset · Wheel / S segments · P profile · Enter confirm"
            } else {
                "Shift+click toggle · Drag box select · Ctrl+B bevel"
            },
        ),
        EditorTool::Mass => (
            "Mass".to_owned(),
            "1 Push · 2 Extrude · 3 Inset · 4 Taper · 5 Bevel · 6 Loop cut · I Inspect",
        ),
        EditorTool::Array => (
            "Array".to_owned(),
            "1 Line · 2 Ring · 3 Along wall · Enter commit · Ctrl free",
        ),
        EditorTool::Fence if !fence_draw.available => (
            "Fence".to_owned(),
            "Switch to Perspective or Top to draw fence paths",
        ),
        EditorTool::Fence => (
            fence_draw.readout().map_or_else(
                || "Fence".to_owned(),
                |(pts, seg, total)| format!("{pts} pts · {seg:.2} m · Total {total:.2} m"),
            ),
            "Click or drag points · Shift angle · Ctrl free · Enter / RMB finish · Esc cancel",
        ),
        EditorTool::Roof => (
            roof_draw.status.clone(),
            "Click a building · Drag for a free roof · Shift square · Ctrl no snapping",
        ),
        EditorTool::RoofPart => (
            "Roof part".to_owned(),
            "Click roof to add · 1 Dormer · 2 Cross gable · 3 Chimney · 4 Skylight",
        ),
        EditorTool::Opening => (
            "Opening".to_owned(),
            "Click wall to cut · 1 Flat · 2 Round · 3 Segmental · 4 Pointed · 5 Oculus",
        ),
        EditorTool::Select => {
            let count = objects.iter().filter(|item| item.3).count();
            (
                if count == 0 {
                    "Select".to_owned()
                } else {
                    format!("{count} selected")
                },
                "Drag box select · Shift+click toggle · W/E/R transform · RMB fly",
            )
        }
    };

    let (view_readout, nav) = match projection {
        Projection::Orthographic(OrthographicProjection {
            scaling_mode: ScalingMode::FixedVertical { viewport_height },
            ..
        }) => (
            format!("{viewport_height:.2} m"),
            "RMB / MMB pan, wheel zoom",
        ),
        _ => (
            format!("{:.2} m/s", fly_camera.speed),
            "RMB look, WASD move",
        ),
    };

    let status_max_w = (safe.width() - 24.0).clamp(240.0, 820.0);
    show_glass_area(
        ctx,
        &mut glass,
        "status_pill",
        pos2(safe.center().x, window_height - MARGIN),
        egui::Align2::CENTER_BOTTOM,
        egui::Margin::symmetric(12, 5),
        GlassKind::Pill,
        |ui| {
            ui.set_max_width(status_max_w);
            ui.horizontal_centered(|ui| {
                ui.spacing_mut().item_spacing.x = 7.0;
                let (dot, _) = ui.allocate_exact_size(vec2(7.0, 7.0), egui::Sense::hover());
                ui.painter().circle_filled(dot.center(), 3.5, ACCENT_BRIGHT);
                ui.label(
                    RichText::new(readout)
                        .size(12.0)
                        .color(Color32::WHITE)
                        .strong(),
                );
                if status_max_w > 360.0 {
                    chrome::divider(ui);
                    ui.scope(|ui| {
                        ui.set_max_width((status_max_w - 220.0).max(90.0));
                        ui.add(
                            egui::Label::new(RichText::new(hint).size(11.5).color(MUTED))
                                .truncate(),
                        );
                    });
                }
                chrome::divider(ui);
                let resp = ui
                    .label(
                        RichText::new(view_readout)
                            .monospace()
                            .size(11.5)
                            .color(TEXT),
                    )
                    .on_hover_text(nav);
                if let Some(adapter) = &adapter {
                    resp.on_hover_text(format!("{} ({:?})", adapter.name, adapter.backend));
                }
            });
        },
    );

    if !transform_active {
        commit_edit(&mut open_edit, &scene, &mut history);
    }
    if !light_active {
        crate::lighting::ui::commit_light_edit(
            &mut lighting.open_edit,
            &lighting.lights,
            &mut history,
        );
    }
    if !camera_active {
        crate::cameras::ui::commit_camera_edit(&mut cameras, &mut history);
    }
    if !wall_active && *wall_edit_owned {
        let label = if *tool == EditorTool::Edge {
            "Bevel edges"
        } else {
            "Edit wall"
        };
        history.record(Transaction::new(label, wall_edit.finish()));
        *wall_edit_owned = false;
    }

    Ok(())
}

fn transform_controls(
    ui: &mut egui::Ui,
    mode: &mut GizmoMode,
    space: &mut GizmoSpace,
    tool: EditorTool,
) {
    ui.add_enabled_ui(tool == EditorTool::Select, |ui| {
        for choice in GizmoMode::ALL {
            if ui
                .add(
                    egui::Button::new(choice.label())
                        .selected(*mode == choice)
                        .frame_when_inactive(*mode == choice),
                )
                .on_hover_text(choice.shortcut())
                .clicked()
            {
                *mode = choice;
            }
        }
        let scaling = *mode == GizmoMode::Scale;
        let shown = if scaling { GizmoSpace::Local } else { *space };
        if ui
            .add_enabled(!scaling, egui::Button::new(shown.label()))
            .on_hover_text("Transform axes")
            .on_disabled_hover_text("Scale uses local axes")
            .clicked()
        {
            *space = match *space {
                GizmoSpace::World => GizmoSpace::Local,
                GizmoSpace::Local => GizmoSpace::World,
            };
        }
    });
}

/// One scene object row; children are nested under a collapsible header.
fn hierarchy_node(
    ui: &mut egui::Ui,
    entity: Entity,
    objects: &Query<HierarchyItem>,
    requests: &mut MessageWriter<SelectRequest>,
    flat: bool,
) {
    let Ok((_, name, id, selected, children, _, wall, surface)) = objects.get(entity) else {
        return;
    };
    let label = name.map_or_else(|| format!("Object {}", id.0), |name| name.to_string());
    let mut child_entities: Vec<_> = children
        .into_iter()
        .flatten()
        .filter_map(|child| objects.get(*child).ok().map(|item| (*item.2, item.0)))
        .collect();
    child_entities.sort();

    let mut row = |ui: &mut egui::Ui| {
        let response = chrome::object_row(ui, &label, selected, wall, surface);
        if response.clicked() {
            requests.write(SelectRequest {
                target: Some(entity),
                toggle: ui.input(|input| input.modifiers.ctrl || input.modifiers.shift),
            });
        }
    };
    if flat || child_entities.is_empty() {
        row(ui);
    } else {
        egui::collapsing_header::CollapsingState::load_with_default_open(
            ui.ctx(),
            ui.make_persistent_id(id.0),
            true,
        )
        .show_header(ui, row)
        .body(|ui| {
            for (_, child) in child_entities {
                hierarchy_node(ui, child, objects, requests, false);
            }
        });
    }
}

#[derive(Clone, Copy)]
enum TransformField {
    Location(usize),
    Rotation(usize),
    Scale(usize),
}

/// Numeric transform of the primary selected object. An edited component is
/// written to every selected object; the others keep their own values.
fn details_panel(
    ui: &mut egui::Ui,
    scene: &mut Query<SceneTransform, SceneTransformFilter>,
    open_edit: &mut Option<OpenEdit>,
) -> bool {
    let count = scene.iter().filter(|(_, s, _)| s.is_some()).count();
    let Some((primary, _, _)) = scene
        .iter()
        .filter_map(|(t, s, id)| Some((t, s?, id)))
        .max_by_key(|(_, order, _)| order.0)
    else {
        return false;
    };
    let current = *primary;
    section(ui, "Transform");
    if count > 1 {
        ui.weak(format!("Editing {count} objects"));
    }

    let mut location = current.translation.to_array();
    let (x, y, z) = current.rotation.to_euler(EulerRot::XYZ);
    let mut rotation = [x, y, z].map(f32::to_degrees);
    let mut scale = current.scale.to_array();

    let mut edit = None;
    let mut active = false;
    chrome::card(ui, |ui| {
        egui::Grid::new("details")
            .num_columns(4)
            .spacing([5.0, 7.0])
            .show(ui, |ui| {
                ui.label("");
                for (i, axis) in ["X", "Y", "Z"].iter().enumerate() {
                    ui.label(
                        RichText::new(*axis)
                            .size(11.0)
                            .strong()
                            .color(AXIS_COLORS[i]),
                    );
                }
                ui.end_row();
                let row = vector_row(ui, "Position", &mut location, 0.01, " m", None, &mut active);
                if let Some(i) = row {
                    edit = Some(TransformField::Location(i));
                }
                let row = vector_row(ui, "Rotation", &mut rotation, 0.5, "°", None, &mut active);
                if let Some(i) = row {
                    edit = Some(TransformField::Rotation(i));
                }
                let row = vector_row(ui, "Scale", &mut scale, 0.01, "", Some(0.001), &mut active);
                if let Some(i) = row {
                    edit = Some(TransformField::Scale(i));
                }
            });
    });

    let Some(field) = edit else {
        return active;
    };
    // The first change of a drag or typed entry opens one transaction.
    open_edit.get_or_insert_with(|| OpenEdit {
        before: scene
            .iter()
            .filter(|(_, s, _)| s.is_some())
            .map(|(t, _, id)| (*id, *t))
            .collect(),
    });
    for (mut transform, _, _) in scene.iter_mut().filter(|(_, s, _)| s.is_some()) {
        match field {
            TransformField::Location(i) => transform.translation[i] = location[i],
            TransformField::Rotation(i) => {
                // Rebuild from the object's own Euler triple with one component
                // replaced, in the same order the panel displays.
                let (x, y, z) = transform.rotation.to_euler(EulerRot::XYZ);
                let mut angles = [x, y, z];
                angles[i] = rotation[i].to_radians();
                transform.rotation =
                    Quat::from_euler(EulerRot::XYZ, angles[0], angles[1], angles[2]);
            }
            TransformField::Scale(i) => transform.scale[i] = scale[i],
        }
    }
    active
}

/// A Details edit in progress: transforms before its first change.
pub struct OpenEdit {
    before: Vec<(ObjectId, Transform)>,
}

/// Records the open Details edit, once its field is no longer dragged or
/// focused, as one undoable transaction.
fn commit_edit(
    open_edit: &mut Option<OpenEdit>,
    scene: &Query<SceneTransform, SceneTransformFilter>,
    history: &mut History,
) {
    let Some(edit) = open_edit.take() else {
        return;
    };
    let changes = edit
        .before
        .into_iter()
        .filter_map(|(id, before)| {
            let (after, _, _) = scene.iter().find(|(_, _, i)| **i == id)?;
            (*after != before).then_some(Change::Transform {
                id,
                before,
                after: *after,
            })
        })
        .collect();
    history.record(Transaction::new("Edit transform", changes));
}

/// Label and three color-coded X/Y/Z fields; returns the index of the edited one.
fn vector_row(
    ui: &mut egui::Ui,
    label: &str,
    values: &mut [f32; 3],
    speed: f64,
    suffix: &str,
    min: Option<f32>,
    active: &mut bool,
) -> Option<usize> {
    ui.label(RichText::new(label).color(MUTED));
    let mut edited = None;
    for (i, value) in values.iter_mut().enumerate() {
        let mut field = egui::DragValue::new(value)
            .speed(speed)
            .suffix(suffix)
            .max_decimals(3);
        if let Some(min) = min {
            field = field.range(min..=f32::MAX);
        }
        let response = ui
            .add_sized([62.0, 26.0], field)
            .on_hover_text(["X", "Y", "Z"][i]);
        // Subtle Apple axis color indicator pill along the field's left rim.
        let bar = egui::Rect::from_min_size(
            response.rect.left_top() + vec2(3.0, 5.0),
            vec2(2.5, response.rect.height() - 10.0),
        );
        ui.painter().rect_filled(bar, 1.5, AXIS_COLORS[i]);
        *active |= response.dragged() || response.has_focus();
        if response.changed() {
            edited = Some(i);
        }
    }
    ui.end_row();
    edited
}

/// Snap increments remain available together in the toolbar menu.
fn snap_controls(ui: &mut egui::Ui, snap: &mut Snapping) {
    step_menu(ui, "Move", &mut snap.translate, &TRANSLATE_STEPS, |m| {
        format!("{m} m")
    })
    .on_hover_text("[ / ] change the move step. Hold Ctrl to bypass snapping.");
    step_menu(ui, "Rotate", &mut snap.rotate, &ROTATE_STEPS, |d| {
        format!("{d}°")
    });
    step_menu(ui, "Scale", &mut snap.scale, &SCALE_STEPS, |f| {
        format!("{f}")
    });
    ui.separator();
    ui.checkbox(&mut snap.surface, "Snap to surfaces")
        .on_hover_text("Moving drops the selection onto the surface under the cursor");
}

fn step_menu(
    ui: &mut egui::Ui,
    label: &str,
    value: &mut Option<usize>,
    steps: &[f32],
    format: impl Fn(f32) -> String,
) -> egui::Response {
    let text = value.map_or_else(|| "Off".to_owned(), |i| format(steps[i]));
    ui.menu_button(format!("{label} ({text})"), |ui| {
        if ui.selectable_value(value, None, "Off").clicked() {
            ui.close();
        }
        for (i, step) in steps.iter().enumerate() {
            if ui.selectable_value(value, Some(i), format(*step)).clicked() {
                ui.close();
            }
        }
    })
    .response
}

/// Settings used for newly drawn walls.
fn wall_defaults_panel(ui: &mut egui::Ui, defaults: &mut WallDefaults) {
    chrome::card(ui, |ui| {
        properties("wall_defaults").show(ui, |ui| {
            ui.label("Shape");
            ui.horizontal(|ui| {
                for (shape, label) in [(WallShape::Straight, "Straight"), (WallShape::Arc, "Arc")] {
                    if ui
                        .add(egui::Button::new(label).selected(defaults.shape == shape))
                        .clicked()
                    {
                        defaults.shape = shape;
                    }
                }
            });
            ui.end_row();
            for (label, value, min) in [
                ("Height", &mut defaults.height, 0.01),
                ("Thickness", &mut defaults.thickness, 0.01),
                ("Elevation", &mut defaults.elevation, -1000.0),
                ("Corner radius", &mut defaults.corner_radius, 0.0),
            ] {
                ui.label(label);
                ui.add_sized(chrome::FIELD, metres(value, min));
                ui.end_row();
            }
            ui.label("Arc segments");
            ui.add_enabled_ui(defaults.shape == WallShape::Arc, |ui| {
                ui.add_sized(
                    chrome::FIELD,
                    egui::DragValue::new(&mut defaults.segments).range(2..=MAX_ARC_SEGMENTS),
                );
            });
            ui.end_row();
        });
    });
    if defaults.shape == WallShape::Arc {
        ui.add_space(4.0);
        ui.weak("Place both ends, then move the pointer to bend the wall and click to finish.");
    }
}

fn metres(value: &mut f32, min: f32) -> egui::DragValue<'_> {
    egui::DragValue::new(value)
        .speed(0.01)
        .suffix(" m")
        .max_decimals(3)
        .range(min..=1000.0)
}

/// One edit from the wall Details fields, applied to every selected wall.
#[derive(Clone, Copy)]
enum WallOp {
    Length(f32),
    Height(f32),
    Thickness(f32),
    Elevation(f32),
    Bulge(f32),
    Segments(u32),
    CornerRadius(f32),
}

impl WallOp {
    fn apply(self, wall: Wall) -> Wall {
        match self {
            Self::Length(v) => wall.with_length(v),
            Self::Height(v) => Wall { height: v, ..wall },
            Self::Thickness(v) => Wall {
                thickness: v,
                ..wall
            },
            Self::Elevation(v) => Wall {
                elevation: v,
                ..wall
            },
            Self::Bulge(v) => {
                let limit = wall.length() * 0.5;
                Wall {
                    bulge: v.clamp(-limit, limit),
                    ..wall
                }
            }
            Self::Segments(v) => Wall {
                segments: v,
                ..wall
            },
            Self::CornerRadius(v) => Wall {
                corner_radius: v.max(0.0),
                ..wall
            },
        }
    }
}

/// One edit from the bevel fields, applied to every targeted edge.
#[derive(Clone, Copy)]
enum BevelOp {
    Enabled(bool),
    Width(f32),
    Segments(u32),
    Profile(BevelProfile),
}

impl BevelOp {
    fn apply(self, mut wall: Wall, edges: &[WallEdge]) -> Wall {
        for edge in edges {
            let mut b = wall.bevel.get(*edge);
            match self {
                Self::Enabled(v) => b.enabled = v,
                Self::Width(v) => {
                    b.width = v.max(0.0);
                    b.enabled |= v > 0.0;
                }
                Self::Segments(v) => b.segments = v,
                Self::Profile(v) => b.profile = v,
            }
            wall.bevel.set(*edge, b);
        }
        wall
    }
}

/// Parameters of the selected walls (values of the primary one): size,
/// curve, rounded corners and the top-edge bevel preset; or, in Edge mode
/// with edges selected, the bevel of those edges. An edited value applies
/// to every selected wall or edge; connected walls follow and junctions
/// rebuild live. Returns whether a field is being dragged or typed in.
fn wall_details(
    ui: &mut egui::Ui,
    walls: &Query<SceneWall>,
    edit: &mut WallEdit,
    owned: &mut bool,
    edge_groups: &[(ObjectId, Vec<WallEdge>)],
    rooms: &[crate::surfaces::Room],
) -> bool {
    let mut active = false;
    let mut pending: Vec<(ObjectId, Wall)> = Vec::new();
    if !edge_groups.is_empty() {
        let targets: Vec<(ObjectId, Wall, Vec<WallEdge>)> = edge_groups
            .iter()
            .filter_map(|(id, edges)| {
                let wall = walls.iter().find(|(i, ..)| *i == id)?.1;
                Some((*id, *wall, edges.clone()))
            })
            .collect();
        let count: usize = targets.iter().map(|(.., e)| e.len()).sum();
        if count == 0 {
            return false;
        }
        let selection = if count == 1 {
            targets
                .iter()
                .find_map(|(.., edges)| edges.first())
                .map_or_else(String::new, |edge| edge.label())
        } else {
            format!("{count} selected edges")
        };
        let paired = targets.iter().any(|(id, _, edges)| {
            let Some((_, _, _, Some(lines))) = walls.iter().find(|(i, ..)| *i == id) else {
                return false;
            };
            edges.iter().any(|edge| match edge {
                WallEdge::Junction { end, .. } => lines.paired_ends[*end as usize],
                _ => false,
            })
        });
        let junction_width = |id: ObjectId, edge: WallEdge| {
            if !matches!(edge, WallEdge::Junction { .. }) {
                return None;
            }
            let lines = walls.iter().find(|(i, ..)| **i == id)?.3?;
            lines.junction_widths[edge.index() - (WallEdge::COUNT - 4)]
        };
        let (op, busy) = bevel_section(ui, "Edge bevel", &selection, &targets, junction_width);
        if paired {
            ui.weak("Edits apply to both sides of the corner.");
        }
        active |= busy;
        if let Some(op) = op {
            pending = targets
                .iter()
                .map(|(id, wall, edges)| {
                    let mut updated = op.apply(*wall, edges);
                    if let Some((_, _, _, Some(lines))) = walls.iter().find(|(i, ..)| *i == id) {
                        lines.pair_bevels(&mut updated, edges);
                    }
                    (*id, updated)
                })
                .collect();
        }
        return finish_details(walls, edit, owned, pending, active);
    }
    let pending_wall = wall_fields(ui, walls, &mut active, rooms);
    if let Some(changes) = pending_wall {
        pending = changes;
    }
    finish_details(walls, edit, owned, pending, active)
}

/// Opens or continues the Details edit session with `pending` targets.
fn finish_details(
    walls: &Query<SceneWall>,
    edit: &mut WallEdit,
    owned: &mut bool,
    pending: Vec<(ObjectId, Wall)>,
    active: bool,
) -> bool {
    if pending.is_empty() {
        return active;
    }
    if !edit.is_open() {
        edit.begin(walls.iter().map(|(id, wall, ..)| (*id, *wall)));
        *owned = true;
    }
    if !*owned {
        return active; // A viewport drag owns the edit.
    }
    for (id, wall) in pending {
        edit.set(id, wall);
    }
    active
}

/// Edit the selection as a group while showing mixed enable and profile states.
fn bevel_section(
    ui: &mut egui::Ui,
    title: &str,
    selection: &str,
    targets: &[(ObjectId, Wall, Vec<WallEdge>)],
    junction_width: impl Fn(ObjectId, WallEdge) -> Option<f32>,
) -> (Option<BevelOp>, bool) {
    let Some((wall, edge)) = targets
        .iter()
        .find_map(|(_, wall, edges)| edges.first().map(|edge| (wall, *edge)))
    else {
        return (None, false);
    };
    let mut primary = wall.bevel.get(edge);
    let bevels = || {
        targets
            .iter()
            .flat_map(|(_, wall, edges)| edges.iter().map(|edge| wall.bevel.get(*edge)))
    };
    let mixed_enabled = bevels().any(|b| b.enabled != primary.enabled);
    let mixed_profile = bevels().any(|b| b.profile != primary.profile);
    let mixed_values = bevels().any(|b| b.width != primary.width || b.segments != primary.segments);
    let mut enabled = primary.enabled && !mixed_enabled;
    let mut op = None;
    let mut active = false;

    section(ui, title);
    chrome::card(ui, |ui| {
        ui.label(RichText::new(selection).size(11.5).color(MUTED));
        ui.add_space(3.0);
        if ui
            .add(egui::Checkbox::new(&mut enabled, "Enabled").indeterminate(mixed_enabled))
            .changed()
        {
            op = Some(BevelOp::Enabled(enabled));
        }
        let controls_enabled = enabled || mixed_enabled;
        ui.add_enabled_ui(controls_enabled, |ui| {
            properties("bevel_details").show(ui, |ui| {
                ui.label("Width");
                let r = ui
                    .add_sized(chrome::FIELD, metres(&mut primary.width, 0.0).speed(0.001))
                    .on_hover_text("Distance the bevel cuts into each face");
                active |= r.dragged() || r.has_focus();
                if r.changed() {
                    op = Some(BevelOp::Width(primary.width));
                }
                ui.end_row();
                ui.label("Segments");
                let r = ui.add_sized(
                    chrome::FIELD,
                    egui::DragValue::new(&mut primary.segments).range(1..=16),
                );
                active |= r.dragged() || r.has_focus();
                if r.changed() {
                    op = Some(BevelOp::Segments(primary.segments));
                }
                ui.end_row();
            });
            ui.add_space(6.0);
            ui.label(RichText::new("Profile").color(MUTED));
            ui.horizontal(|ui| {
                let width = (ui.available_width() - ui.spacing().item_spacing.x) * 0.5;
                for profile in [BevelProfile::Chamfer, BevelProfile::Round] {
                    if chrome::profile_choice(
                        ui,
                        width,
                        profile.label(),
                        profile == BevelProfile::Round,
                        !mixed_profile && primary.profile == profile,
                    )
                    .clicked()
                    {
                        op = Some(BevelOp::Profile(profile));
                    }
                }
            });
        });
        if mixed_values && controls_enabled {
            ui.weak("Width and segments show the first edge. Edits apply to the selection.");
        }
        let limit = targets
            .iter()
            .flat_map(|(id, wall, edges)| {
                let effective = geometry::effective_bevels(wall);
                let junction_width = &junction_width;
                edges.iter().filter_map(move |edge| {
                    let b = wall.bevel.get(*edge);
                    let used = junction_width(*id, *edge).unwrap_or(effective[edge.index()].width);
                    (b.enabled && (used - b.width).abs() > 1e-4).then_some(used)
                })
            })
            .reduce(f32::min);
        if let Some(limit) = limit {
            ui.label(RichText::new(format!("Limited to {limit:.3} m")).color(ACCENT_BRIGHT))
                .on_hover_text("Effective width after fitting the bevel to the available geometry");
        }
    });
    (op, active)
}

/// Size, curve and corner fields of the selected walls, then the top-edge
/// bevel preset. Returns the new data of the selected walls if edited.
fn wall_fields(
    ui: &mut egui::Ui,
    walls: &Query<SceneWall>,
    active_out: &mut bool,
    rooms: &[crate::surfaces::Room],
) -> Option<Vec<(ObjectId, Wall)>> {
    let selected: Vec<(ObjectId, Wall, u64)> = walls
        .iter()
        .filter_map(|(id, wall, s, _)| Some((*id, *wall, s?.0)))
        .collect();
    let &(_, primary, _) = selected.iter().max_by_key(|(.., order)| *order)?;
    section(ui, "Wall dimensions");
    if selected.len() > 1 {
        ui.weak(format!("Editing {} walls", selected.len()));
    }

    let mut op = None;
    let mut active = false;
    let mut track = |response: egui::Response, value: WallOp, op: &mut Option<WallOp>| {
        active |= response.dragged() || response.has_focus();
        if response.changed() {
            *op = Some(value);
        }
    };
    let mut w = primary;
    chrome::card(ui, |ui| {
        properties("wall_details").show(ui, |ui| {
            let mut length = w.length();
            ui.label("Length");
            let r = ui
                .add_sized(chrome::FIELD, metres(&mut length, 0.01))
                .on_hover_text("Distance between the ends");
            track(r, WallOp::Length(length), &mut op);
            ui.end_row();
            for (label, value, min, make) in [
                (
                    "Height",
                    &mut w.height,
                    0.01,
                    WallOp::Height as fn(f32) -> WallOp,
                ),
                ("Thickness", &mut w.thickness, 0.01, WallOp::Thickness),
                ("Elevation", &mut w.elevation, -1000.0, WallOp::Elevation),
            ] {
                ui.label(label);
                let r = ui.add_sized(chrome::FIELD, metres(value, min));
                track(r, make(*value), &mut op);
                ui.end_row();
            }
        });
    });

    section(ui, "Wall shape");
    chrome::card(ui, |ui| {
        properties("wall_shape").show(ui, |ui| {
            ui.label("Bend");
            let limit = w.length() * 0.5;
            let r = ui
                .add_sized(
                    chrome::FIELD,
                    metres(&mut w.bulge, -limit).range(-limit..=limit),
                )
                .on_hover_text("Distance from the midpoint to the straight path");
            track(r, WallOp::Bulge(w.bulge), &mut op);
            ui.end_row();
            ui.label("Arc segments");
            let r = ui
                .add_sized(
                    chrome::FIELD,
                    egui::DragValue::new(&mut w.segments).range(2..=MAX_ARC_SEGMENTS),
                )
                .on_hover_text("Straight pieces per curve");
            track(r, WallOp::Segments(w.segments), &mut op);
            ui.end_row();
            ui.label("Corner radius");
            let r = ui
                .add_sized(chrome::FIELD, metres(&mut w.corner_radius, 0.0))
                .on_hover_text("Rounds the joint between two straight walls");
            track(r, WallOp::CornerRadius(w.corner_radius), &mut op);
            ui.end_row();
        });
        if let Some((_, radius, sweep)) = w.arc() {
            ui.weak(format!(
                "R {radius:.3} m · {:.1}° · {:.3} m path",
                sweep.abs().to_degrees(),
                w.path_length()
            ));
        }
    });

    *active_out |= active;
    let (detail_edit, detail_busy) = panels::detail_section(ui, &primary, rooms);
    *active_out |= detail_busy;

    // The top-edge preset: all four top edges of each selected wall.
    let tops = EdgeBevels::tops();
    let targets: Vec<(ObjectId, Wall, Vec<WallEdge>)> = selected
        .iter()
        .map(|(id, wall, _)| (*id, *wall, tops.to_vec()))
        .collect();
    let primary_index = selected
        .iter()
        .enumerate()
        .max_by_key(|(_, (_, _, order))| *order)?
        .0;
    let mut targets = targets;
    targets.swap(0, primary_index);
    let (bevel_op, busy) = bevel_section(
        ui,
        "Top edge bevel",
        "All four top edges",
        &targets,
        |_, _| None,
    );
    *active_out |= busy;
    if let Some(bevel_op) = bevel_op {
        return Some(
            targets
                .iter()
                .map(|(id, wall, edges)| (*id, bevel_op.apply(*wall, edges)))
                .collect(),
        );
    }
    if let Some(edit) = detail_edit {
        return Some(
            selected
                .iter()
                .map(|(id, wall, _)| (*id, edit.apply(*wall, rooms)))
                .collect(),
        );
    }
    let op = op?;
    Some(
        selected
            .iter()
            .map(|(id, wall, _)| (*id, op.apply(*wall)))
            .collect(),
    )
}
