//! Workspace chrome, scene hierarchy and parameter inspector.
//!
//! All workspace controls float over the full-bleed 3D canvas as translucent
//! panels registered with
//! [`crate::glass::GlassSurfaces`].

mod actions;
mod array_bar;
pub(crate) mod chrome;
pub(crate) mod docks;
mod fence_bar;
mod floors;
mod glyphs;
mod icons;
mod mass_bar;
mod opening_bar;
pub(crate) mod ornament_bar;
mod paint_bar;
mod panels;
pub(crate) use panels::Faces;
mod roof_part_bar;
mod shape_bar;
mod stair_bar;

use bevy::camera::ScalingMode;
use bevy::prelude::*;
use bevy::render::renderer::RenderAdapterInfo;
use bevy_egui::egui::{self, Color32, RichText, Stroke, pos2, vec2};
use bevy_egui::{EguiContexts, EguiPrimaryContextPass};

use crate::camera::{SafeViewport, ViewportCamera};
use crate::gizmo::{GizmoMode, GizmoSpace};
use crate::glass::GlassSurfaces;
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
    ACCENT, ACCENT_BRIGHT, ACCENT_FILL, ACCENT_RIM, AXIS_COLORS, MUTED, ON_ACCENT, pane_heading,
    properties, section,
};
use self::docks::{INSET, Line};
use self::icons::Icon;

#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct WorkspacePass;

/// The part of the window the docks leave free, in logical points.
#[derive(Resource, Clone, Copy, PartialEq)]
pub(super) struct Canvas(pub egui::Rect);

impl Default for Canvas {
    fn default() -> Self {
        Self(egui::Rect::ZERO)
    }
}

/// Panels that share the drawer on the left; one is open at a time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Drawer {
    Levels,
    Visibility,
    Surfaces,
    Assets,
    Materials,
    Modules,
    Placement,
}

impl Drawer {
    const BUILDING: [(Self, &'static str); 3] = [
        (Self::Levels, "Levels"),
        (Self::Visibility, "Visibility"),
        (Self::Surfaces, "Surfaces"),
    ];
    const LIBRARY: [(Self, &'static str); 4] = [
        (Self::Assets, "Assets"),
        (Self::Materials, "Materials"),
        (Self::Modules, "Saved groups"),
        (Self::Placement, "Placement"),
    ];

    fn all() -> impl Iterator<Item = Self> {
        Self::BUILDING
            .into_iter()
            .chain(Self::LIBRARY)
            .map(|(drawer, _)| drawer)
    }

    fn of_building(self) -> bool {
        Self::BUILDING.iter().any(|(drawer, _)| *drawer == self)
    }

    /// The one to show, given which panels are `open` and the one shown
    /// `last`: a panel opened since then takes the place of the others.
    fn pick(open: impl Fn(Self) -> bool, last: Option<Self>) -> Option<Self> {
        Self::all()
            .find(|&d| open(d) && Some(d) != last)
            .or(last.filter(|&d| open(d)))
    }
}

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
        app.init_resource::<Canvas>().add_systems(
            EguiPrimaryContextPass,
            (
                draw_workspace,
                floors::floor_lift,
                mass_bar::mass_bar,
                stair_bar::stair_bar,
                ornament_bar::ornament_bar,
                opening_bar::opening_bar,
                paint_bar::paint_bar,
                shape_bar::shape_bar,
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
    /// The drawer leaves no room for it.
    crowded: bool,
    /// Someone asked to see it: the drawer makes room if it has to.
    summoned: bool,
    hide_scene: bool,
    hide_details: bool,
    inspector_width: f32,
    resize_offset: Option<f32>,
    search: String,
    tab: DockTab,
    drawer: Option<Drawer>,
    /// The pages the Building and Library buttons open.
    building_page: Drawer,
    library_page: Drawer,
}

impl WorkspaceLayout {
    pub(super) fn show_inspector(&mut self) {
        self.hide_inspector = false;
        self.summoned = true;
    }

    pub(super) fn toggle_inspector(&mut self) {
        let nothing = self.hide_scene && self.hide_details;
        if self.hide_inspector || nothing || self.crowded {
            if nothing {
                self.hide_scene = false;
                self.hide_details = false;
            }
            self.show_inspector();
        } else {
            self.hide_inspector = true;
        }
    }
}

impl Default for WorkspaceLayout {
    fn default() -> Self {
        Self {
            styled: false,
            hide_inspector: false,
            crowded: false,
            summoned: false,
            hide_scene: false,
            hide_details: false,
            inspector_width: docks::INSPECTOR,
            resize_offset: None,
            search: String::new(),
            tab: DockTab::Details,
            drawer: None,
            building_page: Drawer::Levels,
            library_page: Drawer::Assets,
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

/// The tools of the dock, in groups: pick, build, repeat and finish.
const TOOLS: [&[(EditorTool, Icon, &str, &str)]; 3] = [
    &[
        (
            EditorTool::Select,
            Icon::Select,
            "Select",
            "Select objects (Q)",
        ),
        (
            EditorTool::Shape,
            Icon::Vertices,
            "Points",
            "Edit shape: move the points, edges and faces of a shape; walls and roofs through an editable copy (D)",
        ),
        (EditorTool::Edge, Icon::Edge, "Edge", "Edge: edit edges (B)"),
    ],
    &[
        (
            EditorTool::Wall,
            Icon::Wall,
            "Wall",
            "Wall: draw straight or curved walls (L)",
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
            EditorTool::Mass,
            Icon::Mass,
            "Block",
            "Block: draw blocks; push, pull, frame and narrow their faces (M)",
        ),
        (
            EditorTool::Fence,
            Icon::Fence,
            "Fence",
            "Fence & railing path: click or drag points with snapping (P)",
        ),
    ],
    &[
        (
            EditorTool::Array,
            Icon::Array,
            "Repeat",
            "Repeat: copy the selection in a line, a ring or along a wall (T)",
        ),
        (
            EditorTool::Paint,
            Icon::Material,
            "Paint",
            "Paint: put materials on faces, one by one or all that belong together (C)",
        ),
    ],
];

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

/// What tells the Outliner the floor an object belongs to.
type Place<'a> = (
    Option<&'a Wall>,
    Option<&'a crate::surfaces::Surface>,
    Option<&'a crate::mass::Mass>,
    Option<&'a crate::walls::fixtures::WallFixture>,
    Option<&'a crate::paths::FencePath>,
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
        mut canvas,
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
        ResMut<Canvas>,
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
    (objects, places): (Query<HierarchyItem>, Query<Place>),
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
        (mass_edit, shape_edit, brush),
        mass_defaults,
        masses,
        mut surface_panel,
        mut roof_draw,
        mut level_panel,
        levels,
        mut building,
        mut library,
        (mut display, mut grid),
    ): (
        Local<Option<OpenEdit>>,
        (ResMut<WorkspaceLayout>, ResMut<actions::Actions>),
        Res<crate::selection::Marquee>,
        ResMut<crate::mass::design::Desk>,
        (
            Res<crate::mass::MassEdit>,
            Res<crate::shape::ShapeEdit>,
            Res<crate::paint::Brush>,
        ),
        Res<crate::mass::MassDefaults>,
        Query<(&crate::mass::Mass, &GlobalTransform)>,
        ResMut<crate::surfaces::SurfacePanel>,
        ResMut<crate::surfaces::draw::RoofDraw>,
        ResMut<crate::levels::LevelPanel>,
        Res<crate::levels::Levels>,
        ResMut<crate::building::Building>,
        ResMut<crate::library::Library>,
        (
            ResMut<crate::rendering::DisplaySettings>,
            ResMut<crate::grid::GridView>,
        ),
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
        let shown = look.shown(Some(&display));
        if shown && view == ViewMode::Perspective {
            panels::paint_guides(&bg_painter, screen, &look);
        }
        let extra = crate::cameras::CompositionGuides {
            rule_of_thirds: !shown && look.thirds,
            golden_ratio: cameras.editor_guides.golden_ratio,
            center: cameras.editor_guides.center,
            safe_areas: cameras.editor_guides.safe_areas,
        };
        if extra.any() && view == ViewMode::Perspective {
            let ratio = shown.then(|| look.aspect.ratio()).flatten();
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
            egui::FontId::proportional(12.5),
            Color32::WHITE,
        );
        // Pointing at the inset must not reach what lies behind it. A window
        // in front of it keeps the pointer.
        let inset = egui::LayerId::new(egui::Order::Middle, egui::Id::new("camera_inset"));
        if let Some(at) = ctx.pointer_latest_pos()
            && pip_rect.contains(at)
            && ctx
                .layer_id_at(at)
                .is_none_or(|l| l == inset || l.order == egui::Order::Background)
        {
            egui::Area::new(inset.id)
                .order(inset.order)
                .fixed_pos(pip_rect.min)
                .show(&ctx, |ui| {
                    ui.allocate_exact_size(pip_rect.size(), egui::Sense::click_and_drag());
                });
        }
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
    // Header
    // -----------------------------------------------------------------------
    let is_open = |drawer| match drawer {
        Drawer::Levels => level_panel.open,
        Drawer::Visibility => building.open,
        Drawer::Surfaces => surface_panel.open,
        Drawer::Assets => library.open,
        Drawer::Materials => material_lib.open,
        Drawer::Modules => modules_lib.open,
        Drawer::Placement => placement.open,
    };
    let were_open: Vec<(Drawer, bool)> = Drawer::all().map(|d| (d, is_open(d))).collect();
    let mut drawer = Drawer::pick(is_open, layout.drawer);

    let medium = window_width >= 1120.0;
    let header = docks::arrange(screen, None, false).header;
    docks::sheet(ctx, &mut glass, "header", header, Line::Bottom, |ui| {
        let inside = header.shrink2(vec2(10.0, 0.0));
        let left = docks::group(ui, "left", inside, 0.0, |ui| {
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
            chrome::divider(ui);
            for (name, icon, hint, building_side) in [
                (
                    "Building",
                    Icon::Building,
                    "Levels (Ctrl+L), visibility (Ctrl+Shift+B), floors, ceilings and roofs (Ctrl+F)",
                    true,
                ),
                (
                    "Library",
                    Icon::Assets,
                    "Assets (Ctrl+Space), materials (Ctrl+M), saved groups (Ctrl+Shift+M), placement (Ctrl+Shift+P)",
                    false,
                ),
            ] {
                let on = drawer.is_some_and(|d| d.of_building() == building_side);
                if chrome::icon_button(ui, icon, Some(name), on)
                    .on_hover_text(hint)
                    .clicked()
                {
                    let page = if building_side {
                        layout.building_page
                    } else {
                        layout.library_page
                    };
                    drawer = (!on).then_some(page);
                }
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

        // Words beside the icons while they fit.
        let names = cameras
            .cameras
            .iter()
            .map(|(_, _, name, _, _)| name.map_or(9, |n| n.len()))
            .max()
            .map_or(0.0, |n| 70.0 + 8.0 * n as f32);
        let roomy = window_width >= 1440.0 + names;
        let right = docks::group(ui, "right", inside, 1.0, |ui| {
            if medium {
                let modes = GizmoMode::ALL.map(|mode| {
                    let hint = format!("{} ({})", mode.label(), mode.shortcut());
                    (mode, hint)
                });
                let options: Vec<_> = modes
                    .iter()
                    .map(|(mode, hint)| {
                        (
                            *mode,
                            Some(Icon::of_gizmo(*mode)),
                            mode.label(),
                            hint.as_str(),
                        )
                    })
                    .collect();
                let current = (*tool == EditorTool::Select).then_some(*gizmo_mode);
                if let Some(mode) = chrome::segments(ui, current, &options) {
                    *tool = EditorTool::Select;
                    *gizmo_mode = mode;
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
                        chrome::icon_button(ui, space_icon, roomy.then_some(space.label()), false)
                    })
                    .inner
                    .on_hover_text("Directions: the world's or the object's own (X)")
                    .on_disabled_hover_text("Size always follows the object's own directions")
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
                chrome::icon_menu(ui, Some(Icon::Move), "Position and size", 0.0, |ui| {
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
                && (!layout.hide_scene || !layout.hide_details)
                && !layout.crowded;
            let toggle = chrome::icon_button(ui, Icon::Panels, None, inspector_shown)
                .on_hover_text("Inspector (F4). Right-click: choose its parts");
            if toggle.clicked() {
                layout.toggle_inspector();
            }
            toggle.context_menu(|ui| {
                let mut show_scene = !layout.hide_scene;
                let mut show_details = !layout.hide_details;
                let mut changed = chrome::checkbox(ui, &mut show_scene, "Object list").changed();
                changed |= chrome::checkbox(ui, &mut show_details, "Details").changed();
                if changed {
                    layout.hide_scene = !show_scene;
                    layout.hide_details = !show_details;
                    layout.hide_inspector = !show_scene && !show_details;
                }
            });
        });

        // In the middle of the window, or of what the others leave.
        let free = egui::Rect::from_x_y_ranges(
            (left.right() + 12.0)..=(right.left() - 12.0).max(left.right() + 12.0),
            header.y_range(),
        );
        let reach = (header.center().x - free.left()).min(free.right() - header.center().x);
        let wanted = ui
            .data(|data| data.get_temp::<f32>(egui::Id::new("header centre width")))
            .unwrap_or(0.0);
        let place = if wanted * 0.5 <= reach {
            egui::Rect::from_center_size(header.center(), vec2(2.0 * reach, header.height()))
        } else {
            free
        };
        let middle = docks::group(ui, "centre", place, 0.5, |ui| {
            chrome::icon_menu(ui, Some(Icon::View), view.label(), 116.0, |ui| {
                for mode in ViewMode::ALL {
                    ui.horizontal(|ui| {
                        if ui.selectable_label(mode == view, mode.label()).clicked() {
                            view_requests.write(ViewRequest(mode));
                            ui.close();
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.label(RichText::new(mode.shortcut()).monospace().color(MUTED));
                        });
                    });
                }
            })
            .on_hover_text("Camera projection");

            let mut cam_list: Vec<(ObjectId, String)> = cameras
                .cameras
                .iter()
                .map(|(_, id, name, _, _)| {
                    let label = name.map_or_else(|| format!("Camera {}", id.0), |n| n.to_string());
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
            let mut lines = *grid;
            if roomy {
                chrome::shading(ui, &mut next, &mut lines);
            } else {
                chrome::icon_menu(ui, None, "Display", 0.0, |ui| {
                    ui.vertical(|ui| chrome::shading(ui, &mut next, &mut lines));
                });
            }
            display.set_if_neq(next);
            grid.set_if_neq(lines);

            chrome::divider(ui);
            let cinematic = look.shown(Some(&display));
            if chrome::icon_button(ui, Icon::Film, roomy.then_some("Cinematic"), cinematic)
                .on_hover_text(if view == ViewMode::Perspective {
                    "Cinematic look: real sky, sun, exposure and lens (Look tab)"
                } else {
                    "Cinematic look (3D view only)"
                })
                .clicked()
            {
                let mut next = *display;
                look.show(!cinematic, &mut next);
                display.set_if_neq(next);
                if look.enabled {
                    layout.tab = DockTab::Look;
                    layout.hide_inspector = false;
                }
            }
            if ui
                .add_enabled_ui(!capture.hiding(), |ui| {
                    chrome::icon_button(ui, Icon::Camera, None, false)
                })
                .inner
                .on_hover_text("Save a clean picture of the view to captures/ (F9)")
                .clicked()
            {
                capture.requested = true;
            }
        });
        ui.data_mut(|data| {
            data.insert_temp(egui::Id::new("header centre width"), middle.width());
        });
    });

    // -----------------------------------------------------------------------
    // The drawer, the inspector and the tools share the rest of the window
    // -----------------------------------------------------------------------
    if drawer == Some(Drawer::Surfaces) && layout.drawer != drawer && *tool == EditorTool::Roof {
        *tool = EditorTool::Select;
    }
    let show_inspector = !layout.hide_inspector && (!layout.hide_scene || !layout.hide_details);
    let max_inspector_w = (window_width * 0.38).clamp(300.0, 480.0);
    layout.inspector_width = layout.inspector_width.clamp(300.0, max_inspector_w);
    let wanted = show_inspector.then_some(layout.inspector_width);
    let mut dock = docks::arrange(screen, wanted, drawer.is_some());
    if layout.summoned {
        layout.summoned = false;
        if show_inspector && dock.inspector.is_none() {
            drawer = None;
            dock = docks::arrange(screen, wanted, false);
        }
    }
    let crowded = show_inspector && dock.inspector.is_none();
    if layout.crowded != crowded {
        layout.crowded = crowded;
    }
    canvas.set_if_neq(Canvas(dock.canvas));

    surface_panel.dock = None;
    let mut lent = None;
    if let (Some(rect), Some(open)) = (dock.drawer, drawer) {
        docks::sheet(ctx, &mut glass, docks::DRAWER_ID, rect, Line::Right, |ui| {
            let (title, pages): (_, &[_]) = if open.of_building() {
                ("Building", &Drawer::BUILDING)
            } else {
                ("Library", &Drawer::LIBRARY)
            };
            let head = rect.with_max_y(rect.top() + 48.0);
            let mut top =
                ui.new_child(egui::UiBuilder::new().max_rect(head.shrink2(vec2(14.0, 7.0))));
            pane_heading(&mut top, title, |ui| {
                if chrome::icon_button(ui, Icon::Close, None, false)
                    .on_hover_text("Close")
                    .clicked()
                {
                    drawer = None;
                }
            });
            let tabs = egui::Rect::from_min_size(head.left_bottom(), vec2(rect.width(), 41.0));
            if let Some(page) = chrome::tab_strip(ui, tabs, Some(open), pages) {
                drawer = Some(page);
            }
            ui.painter()
                .hline(rect.x_range(), tabs.bottom() + 0.5, (1.0, chrome::RULE));
            lent = Some(egui::Rect::from_min_max(
                tabs.left_bottom() + vec2(14.0, 12.0),
                rect.max - vec2(10.0, 8.0),
            ));
        });
        // A page picked just now takes over in the next frame.
        lent = lent.filter(|_| drawer == Some(open));
        if open == Drawer::Surfaces {
            surface_panel.dock = lent;
        }
    }
    docks::lend_drawer(ctx, lent);
    for (page, was_open) in were_open {
        let open = drawer == Some(page);
        if open == was_open {
            continue;
        }
        *match page {
            Drawer::Levels => &mut level_panel.open,
            Drawer::Visibility => &mut building.open,
            Drawer::Surfaces => &mut surface_panel.open,
            Drawer::Assets => &mut library.open,
            Drawer::Materials => &mut material_lib.open,
            Drawer::Modules => &mut modules_lib.open,
            Drawer::Placement => &mut placement.open,
        } = open;
    }
    if layout.drawer != drawer {
        layout.drawer = drawer;
        match drawer {
            Some(page) if page.of_building() => layout.building_page = page,
            Some(page) => layout.library_page = page,
            None => {}
        }
    }

    // -----------------------------------------------------------------------
    // Tools
    // -----------------------------------------------------------------------
    docks::sheet(ctx, &mut glass, "tool_dock", dock.tools, Line::Top, |ui| {
        const DIVIDER: f32 = 21.0;
        let count: usize = TOOLS.iter().map(|group| group.len()).sum();
        let room = dock.tools.width() - 16.0 - DIVIDER * (TOOLS.len() - 1) as f32;
        let width = (room / count as f32 - 2.0).clamp(30.0, 74.0).floor();
        let named = width >= 62.0;
        docks::group(ui, "tools", dock.tools.shrink2(vec2(8.0, 0.0)), 0.5, |ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            for (i, group) in TOOLS.iter().enumerate() {
                if i > 0 {
                    let (r, _) =
                        ui.allocate_exact_size(vec2(DIVIDER - 2.0, 44.0), egui::Sense::hover());
                    ui.painter()
                        .vline(r.center().x, r.y_range(), (1.0, chrome::RULE));
                }
                for &(mode, icon, name, hint) in *group {
                    let size = vec2(width, 66.0);
                    if chrome::tool_button(ui, size, icon, name, named, *tool == mode)
                        .on_hover_text(hint)
                        .clicked()
                    {
                        *tool = mode;
                        if mode == EditorTool::Roof {
                            layout.tab = DockTab::Details;
                            layout.show_inspector();
                        }
                        surface_panel.open = false;
                    }
                }
            }
        });
    });

    // -----------------------------------------------------------------------
    // Inspector (resizable)
    // -----------------------------------------------------------------------
    let mut transform_active = false;
    let mut light_active = false;
    let mut camera_active = false;
    let mut wall_active = false;
    let mut slots = (docks::Details::Hidden, Vec::new());

    if let Some(sheet_rect) = dock.inspector {
        docks::sheet(
            ctx,
            &mut glass,
            docks::INSPECTOR_ID,
            sheet_rect,
            Line::Left,
            |ui| {
                let mut body = sheet_rect.with_min_x(sheet_rect.left() + 1.0);
                if !layout.hide_scene {
                    let head = body.with_max_y(body.top() + 48.0);
                    let mut top = ui
                        .new_child(egui::UiBuilder::new().max_rect(head.shrink2(vec2(13.0, 7.0))));
                    pane_heading(&mut top, "Object list", |ui| {
                        if crate::cameras::ui::add_camera_button(ui, &mut cameras.spawn_requests)
                            | crate::lighting::ui::add_light_menu(ui, &mut lighting.spawn_requests)
                        {
                            *tool = EditorTool::Select;
                            layout.tab = DockTab::Details;
                            layout.hide_details = false;
                        }
                    });
                    let field = egui::Rect::from_min_size(
                        head.left_bottom() + vec2(13.0, 0.0),
                        vec2(body.width() - 27.0, 30.0),
                    );
                    ui.put(
                        field,
                        egui::TextEdit::singleline(&mut layout.search)
                            .margin(egui::Margin::symmetric(9, 6))
                            .hint_text("Find object"),
                    );
                    body.min.y = field.bottom() + 8.0;
                    let list_h = if layout.hide_details {
                        body.height()
                    } else {
                        // Whole rows.
                        let rows = (sheet_rect.height() * 0.3 / chrome::TREE_ROW).floor();
                        chrome::TREE_ROW * rows.clamp(3.0, 14.0)
                    };
                    let list = body.with_max_y((body.top() + list_h).min(body.bottom()));
                    let mut rows = ui.new_child(egui::UiBuilder::new().max_rect(list));
                    rows.set_clip_rect(list);
                    outliner(
                        &mut rows,
                        &objects,
                        &places,
                        &levels,
                        layout.search.trim(),
                        &mut select_requests,
                    );
                    body.min.y = list.bottom() + 8.0;
                }

                if !layout.hide_details {
                    let tabs = egui::Rect::from_min_size(body.min, vec2(body.width(), 41.0));
                    if let Some(tab) = chrome::tab_strip(
                        ui,
                        tabs,
                        Some(layout.tab),
                        &[
                            (DockTab::Details, "Details"),
                            (DockTab::Look, "Look"),
                            (DockTab::Output, "Output"),
                        ],
                    ) {
                        layout.tab = tab;
                    }
                    let page = egui::Rect::from_min_max(
                        tabs.left_bottom() + vec2(13.0, 0.0),
                        body.max - vec2(10.0, 0.0),
                    );
                    let mut page_ui = ui.new_child(egui::UiBuilder::new().max_rect(page));
                    page_ui.set_clip_rect(page.with_min_x(body.left()).with_max_x(body.right()));
                    let ui = &mut page_ui;
                    slots.0 = docks::Details::Away;
                    let mut wishes = Vec::new();
                    if layout.tab == DockTab::Details {
                        slots.0 = docks::Details::Open;
                        if *tool == EditorTool::Select {
                            object_heading(ui, &objects, &places, &levels);
                        }
                        // Settings of what is selected that other systems draw.
                        wishes = docks::wishes(ctx);
                        // Another tool on a wall is not about its windows.
                        if *tool != EditorTool::Select {
                            wishes.retain(|(title, _)| *title != "Windows & doors");
                        }
                        let alone = !scene.iter().any(|(_, selected, _)| selected.is_some())
                            && !walls.iter().any(|(_, _, selected, _)| selected.is_some());
                        for &(title, height) in &wishes {
                            let most = ui.available_height() * if alone { 0.92 } else { 0.55 };
                            let size = vec2(ui.available_width(), height.min(most));
                            let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
                            slots.1.push((title, rect));
                        }
                    }
                    match layout.tab {
                        DockTab::Look => {
                            egui::ScrollArea::vertical()
                                .id_salt("look_fields")
                                .auto_shrink([false, false])
                                .show(ui, |ui| {
                                    let mut edited = *look;
                                    let mut next = *display;
                                    panels::look_panel(
                                        ui,
                                        &mut edited,
                                        &mut next,
                                        &mut capture,
                                        view == ViewMode::Perspective,
                                    );
                                    look.set_if_neq(edited);
                                    display.set_if_neq(next);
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
                                        section(ui, "Repeat");
                                        chrome::card(ui, |ui| {
                                            ui.label(
                                                RichText::new(
                                                    "Select objects first, then choose Line, Ring or Along wall in the bar above the tools. Drag to set the step, click to place a ring centre, or click a wall to follow. Press Enter to make the copies.",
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
                                                    "Click or drag to place points with snapping. Click the first point to close a loop, or press Enter / Right-click to finish. Select a path to drag points, click midpoints to insert, or right-click points to delete.",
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
                                                    "Click a wall face to cut a window, door, arch or niche; drag to slide it. Click an existing opening to adjust its head, row, orders, arch ring, sill or balcony in the bar above the tools.",
                                                )
                                                .color(MUTED),
                                            );
                                        });
                                    }
                                    EditorTool::Paint => {
                                        section(ui, "Paint");
                                        chrome::card(ui, |ui| {
                                            ui.label(
                                                RichText::new(if brush.arranging {
                                                    "Click a face that has a material. Drag inside the frame to slide the pattern, a corner to size it, the round handle to turn it. The buttons in the bar above the tools lay it out for you."
                                                } else {
                                                    "Pick a material, then click a face to cover it; hold and drag to paint several. Choose Connected to cover a building's whole outside at once. Alt+click picks up a material, R turns its pattern."
                                                })
                                                .color(MUTED),
                                            );
                                        });
                                    }
                                    EditorTool::Shape => {
                                        section(ui, "Points");
                                        chrome::card(ui, |ui| {
                                            ui.label(
                                                RichText::new(
                                                    "Click a point, edge or face and drag it, or use the handles (W move, E turn, R size). Shift+click picks more, a box takes all it covers. Hold Shift while dragging the handles to pull a new part out of a face.",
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
                                        } else if !any_object && wishes.is_empty() {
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

        // An invisible grip along the left edge resizes it.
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
                    layout.inspector_width =
                        (window_width - pos.x * scale + offset).clamp(300.0, max_inspector_w);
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
    }
    docks::grant(ctx, slots.0, slots.1);

    // What floats on the canvas stays clear of the docks, the option bars of
    // the tool and the floors.
    let bars = docks::begin_bars(ctx, dock.canvas);
    let safe_min = dock.canvas.min + vec2(2.0 * INSET + floors::WIDTH, INSET);
    let safe = egui::Rect::from_min_max(
        safe_min,
        pos2(
            (dock.canvas.right() - INSET).max(safe_min.x + 160.0),
            (dock.canvas.bottom() - bars - INSET).max(safe_min.y + 120.0),
        ),
    );
    safe_viewport.set_if_neq(SafeViewport(Some(safe)));
    chrome::publish_safe_rect(ctx, safe);

    // -----------------------------------------------------------------------
    // Footer: what is going on, the keys that matter now, and the camera
    // -----------------------------------------------------------------------
    let (readout, hints): (String, &[(&str, &str)]) = match *tool {
        EditorTool::Wall if !draw.available => (
            "Wall".to_owned(),
            &[("", "Switch to the 3D view or Top to draw walls")][..],
        ),
        EditorTool::Wall => (
            draw.readout().map_or_else(
                || "Wall".to_owned(),
                |(length, angle, radius)| {
                    let text = format!("{length:.3} m · {angle:.1}°");
                    radius.map_or(text.clone(), |r| format!("{text} · R {r:.3} m"))
                },
            ),
            &[
                ("Click", "Next corner"),
                ("Drag", "Curve or slide"),
                ("Esc", "End the run"),
            ][..],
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
                &[
                    ("Move", "Set or type the width"),
                    ("Wheel", "Smoothness"),
                    ("P", "Edge shape"),
                    ("Enter", "Confirm"),
                ][..]
            } else {
                &[
                    ("Shift", "Add"),
                    ("Alt", "All in line"),
                    ("Drag", "Box select"),
                    ("Ctrl+B", "Round edge"),
                ][..]
            },
        ),
        EditorTool::Mass => (
            match mass_edit.faces().count() {
                0 => "Block".to_owned(),
                1 => "1 face".to_owned(),
                n => format!("{n} faces"),
            },
            &[
                ("Shift", "Add a face"),
                ("Alt", "All in a row"),
                ("1", "Push"),
                ("2", "Grow"),
                ("3", "Inner frame"),
                ("4", "Narrow"),
                ("5", "Round edge"),
                ("6", "Cut across"),
            ][..],
        ),
        EditorTool::Array => (
            "Repeat".to_owned(),
            &[
                ("1", "Line"),
                ("2", "Ring"),
                ("3", "Along wall"),
                ("Enter", "Make the copies"),
                ("Ctrl", "No snap"),
            ][..],
        ),
        EditorTool::Fence if !fence_draw.available => (
            "Fence".to_owned(),
            &[("", "Switch to the 3D view or Top to draw fences")][..],
        ),
        EditorTool::Fence => (
            fence_draw.readout().map_or_else(
                || "Fence".to_owned(),
                |(pts, seg, total)| format!("{pts} pts · {seg:.2} m · Total {total:.2} m"),
            ),
            &[
                ("Click", "Next post"),
                ("Shift", "Keep the angle"),
                ("Ctrl", "No snap"),
                ("Enter", "Finish"),
                ("Esc", "Cancel"),
            ][..],
        ),
        EditorTool::Roof => (
            roof_draw.status.clone(),
            &[
                ("Click", "Roof a building"),
                ("Drag", "Free roof"),
                ("Shift", "Square"),
                ("Ctrl", "No snap"),
            ][..],
        ),
        EditorTool::RoofPart => (
            "Roof part".to_owned(),
            &[
                ("Click", "Place on a roof"),
                ("1", "Dormer"),
                ("2", "Cross gable"),
                ("3", "Chimney"),
                ("4", "Skylight"),
            ][..],
        ),
        EditorTool::Opening => (
            "Opening".to_owned(),
            &[
                ("Click", "Place on a wall"),
                ("1–5", "Head shape"),
                ("Esc", "Finish"),
            ][..],
        ),
        EditorTool::Paint if brush.arranging => (
            "Move pattern".to_owned(),
            &[
                ("Click", "Pick a painted face"),
                ("Drag", "Slide, size or turn"),
                ("Ctrl", "No snap"),
                ("V", "Back to paint"),
            ][..],
        ),
        EditorTool::Paint => (
            "Paint".to_owned(),
            &[
                ("Click", "Cover a face"),
                ("1", "Face"),
                ("2", "Connected"),
                ("3", "Object"),
                ("N", "Remove"),
                ("Alt", "Pick up"),
                ("R", "Turn"),
                ("V", "Move pattern"),
            ][..],
        ),
        EditorTool::Shape => (
            if shape_edit.picks.is_empty() {
                "Points".to_owned()
            } else {
                shape_edit.picks.describe()
            },
            &[
                ("1", "Points"),
                ("2", "Edges"),
                ("3", "Faces"),
                ("Shift", "Add"),
                ("Alt", "All in a row"),
                ("Shift+drag", "Pull out"),
                ("Delete", "Remove"),
            ][..],
        ),
        EditorTool::Select => {
            let count = objects.iter().filter(|item| item.3).count();
            (
                if count == 0 {
                    "Select".to_owned()
                } else {
                    format!("{count} selected")
                },
                &[
                    ("Drag", "Box select"),
                    ("Shift", "Add"),
                    ("W E R", "Position and size"),
                    ("Right mouse", "Fly"),
                ][..],
            )
        }
    };

    let (view_readout, nav) = match projection {
        Projection::Orthographic(OrthographicProjection {
            scaling_mode: ScalingMode::FixedVertical { viewport_height },
            ..
        }) => (
            format!("View {viewport_height:.2} m"),
            "Right or middle mouse pans, the wheel zooms",
        ),
        _ => (
            format!("Fly {:.2} m/s", fly_camera.speed),
            "Right mouse looks around, W A S D moves, the wheel sets the speed",
        ),
    };

    docks::sheet(ctx, &mut glass, "footer", dock.footer, Line::Top, |ui| {
        let inside = dock.footer.shrink2(vec2(14.0, 0.0));
        let right = docks::group(ui, "camera", inside, 1.0, |ui| {
            let label = RichText::new(view_readout).size(13.0).color(chrome::LABEL);
            ui.label(label).on_hover_ui(|ui| {
                ui.label(nav);
                if let Some(adapter) = &adapter {
                    ui.weak(format!("{} ({:?})", adapter.name, adapter.backend));
                }
            });
        });
        let free = inside.with_max_x((right.left() - 20.0).max(inside.left()));
        docks::group(ui, "keys", free, 0.0, |ui| {
            ui.spacing_mut().item_spacing.x = 20.0;
            ui.label(
                RichText::new(readout)
                    .size(13.0)
                    .color(Color32::WHITE)
                    .strong(),
            );
            for (key, what) in hints {
                // Whole hints only: the last ones go first.
                if !docks::key_hint(ui, key, what) {
                    break;
                }
            }
        });
    });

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
            "Round edges"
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
            .on_hover_text("Directions")
            .on_disabled_hover_text("Size follows the object's own directions")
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
/// The name and floor of what is selected, over its settings.
fn object_heading(
    ui: &mut egui::Ui,
    objects: &Query<HierarchyItem>,
    places: &Query<Place>,
    levels: &crate::levels::Levels,
) {
    let mut chosen = objects.iter().filter(|item| item.3);
    let Some(first) = chosen.next() else {
        return;
    };
    let more = chosen.count();
    let (name, note) = if more > 0 {
        (format!("{} objects", more + 1), String::new())
    } else {
        let level = level_of(places, first.0)
            .and_then(|id| levels.rows.iter().find(|row| row.id == id))
            .map_or_else(String::new, |row| row.name.clone());
        (object_name(first.1, first.2), level)
    };
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 42.0), egui::Sense::hover());
    let note = ui
        .painter()
        .layout_no_wrap(note, egui::FontId::proportional(13.0), MUTED);
    let mut job = egui::text::LayoutJob::simple_singleline(
        name,
        egui::FontId::proportional(16.0),
        Color32::WHITE,
    );
    job.wrap = egui::text::TextWrapping::truncate_at_width(
        (rect.width() - note.size().x - 16.0).max(60.0),
    );
    let name = ui.painter().layout_job(job);
    let y = rect.center().y;
    let at = pos2(rect.left(), y - name.size().y * 0.5);
    ui.painter().galley(at, name, Color32::WHITE);
    let at = pos2(rect.right() - 4.0 - note.size().x, y - note.size().y * 0.5);
    ui.painter().galley(at, note, MUTED);
}

fn object_name(name: Option<&Name>, id: &ObjectId) -> String {
    name.map_or_else(|| format!("Object {}", id.0), |name| name.to_string())
}

fn level_of(places: &Query<Place>, entity: Entity) -> Option<u64> {
    let (wall, surface, mass, fixture, fence) = places.get(entity).ok()?;
    wall.map(|w| w.level)
        .or(surface.map(|s| s.level))
        .or(mass.map(|m| m.level))
        .or(fixture.map(|f| f.level))
        .or(fence.map(|f| f.level))
}

/// A line of the Outliner.
#[derive(Clone, Copy, PartialEq)]
enum Row {
    /// Index in the stack of floors; past its end, what stands on none.
    Floor(usize),
    Object(Entity),
}

/// The scene by floor, windows and doors under their wall. Only the rows in
/// sight are laid out.
fn outliner(
    ui: &mut egui::Ui,
    objects: &Query<HierarchyItem>,
    places: &Query<Place>,
    levels: &crate::levels::Levels,
    search: &str,
    requests: &mut MessageWriter<SelectRequest>,
) {
    let folds = egui::Id::new("outliner_folds");
    let mut folded = ui.data(|data| {
        data.get_temp::<std::sync::Arc<std::collections::HashSet<(bool, u64)>>>(folds)
            .unwrap_or_default()
    });
    let stack = levels.stack();
    let mut rows: Vec<(usize, Row, Option<bool>)> = Vec::new();
    let mut items: Vec<(ObjectId, Entity)> = objects.iter().map(|item| (*item.2, item.0)).collect();
    items.sort();
    let key = |row: Row, id: u64| (matches!(row, Row::Floor(_)), id);
    let floor_id = |i: usize| stack.get(i).map_or(u64::MAX, |row| row.id);
    if search.is_empty() {
        let known: std::collections::HashMap<ObjectId, Entity> = items.iter().copied().collect();
        let mut held: std::collections::HashMap<Entity, Vec<(ObjectId, Entity)>> =
            Default::default();
        let mut floors: Vec<Vec<(ObjectId, Entity)>> = vec![Vec::new(); stack.len() + 1];
        for &(id, entity) in &items {
            let parent = objects
                .get(entity)
                .ok()
                .and_then(|item| item.5.map(|parent| parent.parent()))
                .filter(|parent| objects.contains(*parent));
            let host = places
                .get(entity)
                .ok()
                .and_then(|place| known.get(&place.3?.host).copied());
            if let Some(holder) = parent.or(host) {
                held.entry(holder).or_default().push((id, entity));
                continue;
            }
            let floor = level_of(places, entity)
                .and_then(|level| stack.iter().position(|row| row.id == level))
                .unwrap_or(stack.len());
            floors[floor].push((id, entity));
        }
        fn add(
            at: (ObjectId, Entity),
            depth: usize,
            held: &std::collections::HashMap<Entity, Vec<(ObjectId, Entity)>>,
            folded: &std::collections::HashSet<(bool, u64)>,
            rows: &mut Vec<(usize, Row, Option<bool>)>,
        ) {
            let inside = held.get(&at.1);
            let open = inside.map(|_| !folded.contains(&(false, at.0.0)));
            rows.push((depth, Row::Object(at.1), open));
            if open == Some(true) {
                for &next in inside.into_iter().flatten() {
                    add(next, depth + 1, held, folded, rows);
                }
            }
        }
        for (i, floor) in floors.iter().enumerate() {
            if floor.is_empty() && i == stack.len() {
                continue;
            }
            let open = !folded.contains(&key(Row::Floor(i), floor_id(i)));
            rows.push((0, Row::Floor(i), (!floor.is_empty()).then_some(open)));
            if open {
                for &item in floor {
                    add(item, 1, &held, &folded, &mut rows);
                }
            }
        }
    } else {
        let search = search.to_lowercase();
        for &(id, entity) in &items {
            let named = objects.get(entity).is_ok_and(|item| {
                item.1
                    .is_some_and(|name| name.as_str().to_lowercase().contains(&search))
            });
            if named || id.0.to_string() == search {
                rows.push((0, Row::Object(entity), None));
            }
        }
        if rows.is_empty() {
            ui.horizontal(|ui| {
                ui.add_space(14.0);
                ui.weak("No objects");
            });
        }
    }

    ui.spacing_mut().item_spacing.y = 0.0;
    let mut toggled = None;
    let mut area = egui::ScrollArea::vertical()
        .id_salt("scene_objects")
        .auto_shrink([false, false]);
    // What was picked in the scene comes into sight.
    let seen = egui::Id::new("outliner_seen");
    let chosen = objects.iter().find(|item| item.3).map(|item| item.0);
    let (last, offset) = ui
        .data(|data| data.get_temp::<(Option<Entity>, f32)>(seen))
        .unwrap_or_default();
    if chosen != last
        && let Some(at) = rows
            .iter()
            .position(|(_, row, _)| chosen.is_some_and(|e| *row == Row::Object(e)))
    {
        let top = at as f32 * chrome::TREE_ROW;
        let height = ui.available_height();
        if top < offset || top + chrome::TREE_ROW > offset + height {
            area = area.vertical_scroll_offset((top - height * 0.4).max(0.0));
        }
    }
    let shown = area.show_rows(ui, chrome::TREE_ROW, rows.len(), |ui, shown| {
        for &(depth, row, open) in &rows[shown] {
            match row {
                Row::Floor(i) => {
                    let (name, icon) = stack
                        .get(i)
                        .map_or(("Scene", Icon::World), |row| (&row.name, Icon::Building));
                    let (response, arrow) = chrome::tree_row(ui, depth, open, icon, name, false);
                    if arrow || response.clicked() {
                        toggled = Some(key(row, floor_id(i)));
                    }
                }
                Row::Object(entity) => {
                    let Ok(item) = objects.get(entity) else {
                        continue;
                    };
                    let icon = object_icon(places.get(entity).ok(), item.6, item.7);
                    let name = object_name(item.1, item.2);
                    let (response, arrow) = chrome::tree_row(ui, depth, open, icon, &name, item.3);
                    if arrow {
                        toggled = Some(key(row, item.2.0));
                    } else if response.clicked() {
                        requests.write(SelectRequest {
                            target: Some(entity),
                            toggle: ui.input(|input| input.modifiers.ctrl || input.modifiers.shift),
                        });
                    }
                }
            }
        }
    });
    let now = (chosen, shown.state.offset.y);
    ui.data_mut(|data| data.insert_temp(seen, now));
    if let Some(key) = toggled {
        let set = std::sync::Arc::make_mut(&mut folded);
        if !set.remove(&key) {
            set.insert(key);
        }
        ui.data_mut(|data| data.insert_temp(folds, folded));
    }
}

fn object_icon(
    place: Option<Place>,
    wall: bool,
    surface: Option<&crate::surfaces::Surface>,
) -> Icon {
    match (place, surface) {
        (_, Some(s)) if s.roof => Icon::Roof,
        (_, Some(s)) if s.ceiling => Icon::Ceiling,
        (_, Some(_)) => Icon::Floor,
        _ if wall => Icon::WallObject,
        (Some((_, _, Some(_), ..)), _) => Icon::Mass,
        (Some((.., Some(_), _)), _) => Icon::Opening,
        (Some((.., Some(_))), _) => Icon::Fence,
        _ => Icon::Object,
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
    section(ui, "Position and size");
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
                            .size(12.5)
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
                let row = vector_row(ui, "Size", &mut scale, 0.01, "", Some(0.001), &mut active);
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
    history.record(Transaction::new("Move, turn or resize", changes));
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
    .on_hover_text("[ / ] change the move step. Hold Ctrl to turn snapping off.");
    step_menu(ui, "Rotate", &mut snap.rotate, &ROTATE_STEPS, |d| {
        format!("{d}°")
    });
    step_menu(ui, "Size", &mut snap.scale, &SCALE_STEPS, |f| {
        format!("{f}")
    });
    ui.separator();
    crate::workspace::chrome::checkbox(ui, &mut snap.surface, "Snap to surfaces")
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
                ("Height from ground", &mut defaults.elevation, -1000.0),
                ("Corner radius", &mut defaults.corner_radius, 0.0),
            ] {
                ui.label(label);
                ui.add_sized(chrome::field(ui), metres(value, min));
                ui.end_row();
            }
            ui.label("Curve smoothness");
            ui.add_enabled_ui(defaults.shape == WallShape::Arc, |ui| {
                ui.add_sized(
                    chrome::field(ui),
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
        let (op, busy) = bevel_section(ui, "Rounded edge", &selection, &targets, junction_width);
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
        ui.label(RichText::new(selection).size(13.0).color(MUTED));
        ui.add_space(3.0);
        if ui
            .add(crate::workspace::chrome::Check::new(&mut enabled, "Enabled").mixed(mixed_enabled))
            .changed()
        {
            op = Some(BevelOp::Enabled(enabled));
        }
        let controls_enabled = enabled || mixed_enabled;
        ui.add_enabled_ui(controls_enabled, |ui| {
            properties("bevel_details").show(ui, |ui| {
                ui.label("Width");
                let r = ui
                    .add_sized(
                        chrome::field(ui),
                        metres(&mut primary.width, 0.0).speed(0.001),
                    )
                    .on_hover_text("How far the rounding cuts into each face");
                active |= r.dragged() || r.has_focus();
                if r.changed() {
                    op = Some(BevelOp::Width(primary.width));
                }
                ui.end_row();
                ui.label("Smoothness");
                let r = ui.add_sized(
                    chrome::field(ui),
                    egui::DragValue::new(&mut primary.segments).range(1..=16),
                );
                active |= r.dragged() || r.has_focus();
                if r.changed() {
                    op = Some(BevelOp::Segments(primary.segments));
                }
                ui.end_row();
            });
            ui.add_space(6.0);
            ui.label(RichText::new("Edge shape").color(MUTED));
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
            ui.weak("Width and smoothness show the first edge. Edits apply to the selection.");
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
                .on_hover_text("The width that fits here");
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
                .add_sized(chrome::field(ui), metres(&mut length, 0.01))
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
                (
                    "Height from ground",
                    &mut w.elevation,
                    -1000.0,
                    WallOp::Elevation,
                ),
            ] {
                ui.label(label);
                let r = ui.add_sized(chrome::field(ui), metres(value, min));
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
                    chrome::field(ui),
                    metres(&mut w.bulge, -limit).range(-limit..=limit),
                )
                .on_hover_text("Distance from the midpoint to the straight path");
            track(r, WallOp::Bulge(w.bulge), &mut op);
            ui.end_row();
            ui.label("Curve smoothness");
            let r = ui
                .add_sized(
                    chrome::field(ui),
                    egui::DragValue::new(&mut w.segments).range(2..=MAX_ARC_SEGMENTS),
                )
                .on_hover_text("Straight pieces per curve");
            track(r, WallOp::Segments(w.segments), &mut op);
            ui.end_row();
            ui.label("Corner radius");
            let r = ui
                .add_sized(chrome::field(ui), metres(&mut w.corner_radius, 0.0))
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
        "Rounded top edge",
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
