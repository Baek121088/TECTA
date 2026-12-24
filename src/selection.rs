//! Object selection: viewport ray picking, Shift/Ctrl multi-selection and
//! selection outlines.
//!
//! Only scene objects ([`ObjectId`]) can be selected; editor helpers such as
//! the grid are never hit. The viewport and the hierarchy panel both change
//! the selection through [`SelectRequest`], so they always agree.

use std::sync::Arc;

use bevy::asset::AssetEvent;
use bevy::input::ButtonState;
use bevy::mesh::{PrimitiveTopology, VertexAttributeValues};
use bevy::picking::mesh_picking::ray_cast::{MeshRayCast, MeshRayCastSettings};
use bevy::platform::collections::HashMap;
use bevy::prelude::*;
use bevy::window::{PrimaryWindow, WindowEvent};
use bevy_egui::input::EguiWantsInput;

use crate::camera::{ViewportCamera, ViewportRegion};
use crate::gizmo::{GizmoInteraction, GizmoSystems};
use crate::scene::ObjectId;
use crate::walls::{EditorTool, WallInputSystems};

/// A press that moves further than this before release is a drag, not a click.
const CLICK_TOLERANCE_PX: f32 = 4.0;
/// Edges between faces that meet at more than this angle are outlined.
const CREASE_ANGLE: f32 = 20.0;
const OUTLINE_COLOR: Color = Color::srgb(1.0, 1.0, 1.0);
const OUTLINE_WIDTH_PX: f32 = 2.0;

pub struct SelectionPlugin;

impl Plugin for SelectionPlugin {
    fn build(&self, app: &mut App) {
        app.add_message::<SelectRequest>()
            .init_resource::<Marquee>()
            .init_resource::<SelectionCounter>()
            .init_resource::<OutlineEdges>()
            .insert_gizmo_config(
                OutlineGizmos,
                GizmoConfig {
                    line: GizmoLineConfig {
                        width: OUTLINE_WIDTH_PX,
                        ..default()
                    },
                    // Pull lines slightly forward so they win over the faces
                    // they lie on, without showing through other objects.
                    depth_bias: -0.0005,
                    ..default()
                },
            )
            .add_systems(
                Update,
                (
                    // Esc cancels a gizmo drag before it can clear the selection;
                    // presses on gizmo handles never reach picking.
                    clear_on_escape
                        .before(GizmoSystems)
                        .before(WallInputSystems),
                    pick_in_viewport
                        .after(GizmoSystems)
                        .after(crate::walls::fixtures::slide)
                        .after(crate::ornament::place::slide),
                    apply_selection,
                )
                    .chain(),
            )
            .add_systems(PostUpdate, draw_outlines.after(TransformSystems::Propagate));
    }
}

/// Marks a selected scene object. The number orders the selection: the
/// highest is the primary object, which orients local-space gizmos.
#[derive(Component, Clone, Copy)]
pub struct Selected(pub u64);

/// Source of selection order stamps.
#[derive(Resource, Default)]
pub struct SelectionCounter(u64);

impl SelectionCounter {
    pub fn next(&mut self) -> Selected {
        self.0 += 1;
        Selected(self.0)
    }
}

/// Change the selection. `target: None` clears it unless `toggle` is set.
/// With `toggle`, the target is added or removed and the rest is kept.
#[derive(Message, Clone, Copy)]
pub struct SelectRequest {
    pub target: Option<Entity>,
    pub toggle: bool,
}

#[derive(Default)]
pub struct PointerButtons {
    pub press: Option<Vec2>,
    pub release: Option<Vec2>,
}

/// Winit can deliver the press, motion and release during one update.
/// Sample button positions in event order before consulting the live cursor.
pub fn pointer_buttons<'a>(
    window: Entity,
    position: &mut Option<Vec2>,
    events: impl IntoIterator<Item = &'a WindowEvent>,
) -> PointerButtons {
    let mut buttons = PointerButtons::default();
    for event in events {
        match event {
            WindowEvent::CursorMoved(event) if event.window == window => {
                *position = Some(event.position);
            }
            WindowEvent::CursorLeft(event) if event.window == window => *position = None,
            WindowEvent::MouseButtonInput(event)
                if event.window == window && event.button == MouseButton::Left =>
            {
                match event.state {
                    ButtonState::Pressed => buttons.press = *position,
                    ButtonState::Released => buttons.release = *position,
                }
            }
            _ => {}
        }
    }
    buttons
}

#[derive(Resource, Default)]
pub struct Marquee {
    start: Option<Vec2>,
    pub bounds: Option<Rect>,
    pub toggle: bool,
}

impl Marquee {
    pub fn begin(&mut self, start: Vec2, toggle: bool) {
        self.start = Some(start);
        self.toggle = toggle;
        self.bounds = None;
    }

    pub fn pending(&self) -> bool {
        self.start.is_some()
    }

    pub fn update(&mut self, cursor: Vec2) {
        if let Some(start) = self.start {
            self.bounds = (start.distance(cursor) > CLICK_TOLERANCE_PX)
                .then(|| Rect::from_corners(start, cursor));
        }
    }
}

/// Clip a screen segment to the marquee, including segments with both ends outside.
pub fn clip_segment(rect: Rect, a: Vec2, b: Vec2) -> Option<[Vec2; 2]> {
    let (mut lo, mut hi) = (0.0_f32, 1.0_f32);
    for axis in 0..2 {
        let delta = b[axis] - a[axis];
        if delta.abs() < 1e-6 {
            if a[axis] < rect.min[axis] || a[axis] > rect.max[axis] {
                return None;
            }
            continue;
        }
        let x = (rect.min[axis] - a[axis]) / delta;
        let y = (rect.max[axis] - a[axis]) / delta;
        lo = lo.max(x.min(y));
        hi = hi.min(x.max(y));
        if lo > hi {
            return None;
        }
    }
    Some([a.lerp(b, lo), a.lerp(b, hi)])
}

fn intersects_mesh(
    rect: Rect,
    mesh: &Mesh,
    transform: &GlobalTransform,
    camera: &Camera,
    view: &GlobalTransform,
) -> bool {
    let Ok(VertexAttributeValues::Float32x3(vertices)) =
        mesh.try_attribute(Mesh::ATTRIBUTE_POSITION)
    else {
        return false;
    };
    let projected: Vec<_> = vertices
        .iter()
        .map(|v| {
            camera
                .world_to_viewport(view, transform.transform_point(Vec3::from(*v)))
                .ok()
        })
        .collect();
    let indices: Vec<usize> = match mesh.try_indices_option() {
        Ok(Some(indices)) => indices.iter().collect(),
        Ok(None) => (0..vertices.len()).collect(),
        Err(_) => return false,
    };
    indices.chunks_exact(3).any(|tri| {
        let [Some(a), Some(b), Some(c)] = [0, 1, 2].map(|i| projected[tri[i]]) else {
            return false;
        };
        let sides = [(a, b), (b, c), (c, a)];
        if sides
            .iter()
            .any(|&(p, q)| clip_segment(rect, p, q).is_some())
        {
            return true;
        }
        let signs = sides.map(|(p, q)| (q - p).perp_dot(rect.center() - p));
        signs.iter().all(|s| *s > 0.) || signs.iter().all(|s| *s < 0.)
    })
}

#[derive(Default, Reflect, GizmoConfigGroup)]
struct OutlineGizmos;

pub fn toggle_held(keys: &ButtonInput<KeyCode>) -> bool {
    keys.any_pressed([
        KeyCode::ControlLeft,
        KeyCode::ControlRight,
        KeyCode::ShiftLeft,
        KeyCode::ShiftRight,
    ])
}

#[allow(clippy::too_many_arguments)]
fn pick_in_viewport(
    mouse: Res<ButtonInput<MouseButton>>,
    keys: Res<ButtonInput<KeyCode>>,
    egui_input: Res<EguiWantsInput>,
    gizmo: Res<GizmoInteraction>,
    (tool, sliding): (
        Res<EditorTool>,
        (
            Option<Res<crate::walls::fixtures::Sliding>>,
            Option<Res<crate::ornament::place::Sliding>>,
        ),
    ),
    region: Res<ViewportRegion>,
    glass: Res<crate::glass::GlassSurfaces>,
    mut pending: ResMut<Marquee>,
    (window, mut events, mut position): (
        Single<(Entity, &Window), With<PrimaryWindow>>,
        MessageReader<WindowEvent>,
        Local<Option<Vec2>>,
    ),
    (mut commands, mut counter, meshes, candidates): (
        Commands,
        ResMut<SelectionCounter>,
        Res<Assets<Mesh>>,
        Query<
            (
                Entity,
                &ObjectId,
                &Mesh3d,
                &GlobalTransform,
                Has<Selected>,
                &ViewVisibility,
                Option<&crate::materials::SplitSource>,
            ),
            Without<crate::scene::Ground>,
        >,
    ),
    camera: Single<(&Camera, &GlobalTransform), With<ViewportCamera>>,
    objects: Query<(), With<ObjectId>>,
    selected: Query<Entity, With<Selected>>,
    mut ray_cast: MeshRayCast,
    mut requests: MessageWriter<SelectRequest>,
    (details, parents, groups): (
        Query<
            &ChildOf,
            Or<(
                With<crate::walls::WallDetailMesh>,
                // The glass and the wings of a window are the window.
                With<crate::walls::fixtures::FixturePartMesh>,
                With<crate::paths::PathPieceMesh>,
                With<crate::materials::MaterialFaceMesh>,
            )>,
        >,
        Query<&ChildOf>,
        Query<(), With<crate::placement::Group>>,
    ),
) {
    let (id, window) = *window;
    let buttons = pointer_buttons(id, &mut position, events.read());
    if *tool != EditorTool::Select
        || keys.just_pressed(KeyCode::Escape)
        || mouse.any_pressed([MouseButton::Right, MouseButton::Middle])
    {
        *pending = default();
        return;
    }
    if mouse.just_pressed(MouseButton::Left) {
        *pending = default();
        if let Some(start) = buttons.press.or(window.cursor_position())
            && region
                .0
                .is_some_and(|rect| rect.as_rect().contains(start * window.scale_factor()))
            // A move and click can arrive together before egui updates hover.
            && !glass.over_panel(start * window.scale_factor())
            && !egui_input.wants_any_pointer_input()
            && !gizmo.wants_pointer()
            // A selected window or ornament that is being dragged.
            && !sliding.0.is_some_and(|s| s.active())
            && !sliding.1.is_some_and(|s| s.active())
        {
            pending.begin(start, toggle_held(&keys));
        }
    }
    if !pending.pending() {
        return;
    }
    let Some(cursor) = buttons.release.or(window.cursor_position()) else {
        if !mouse.pressed(MouseButton::Left) {
            *pending = default();
        }
        return;
    };
    pending.update(cursor);
    if mouse.pressed(MouseButton::Left) {
        return;
    }
    let gesture = std::mem::take(&mut *pending);
    let (camera, camera_transform) = *camera;
    if let Some(rect) = gesture.bounds {
        let mut hits: Vec<_> = candidates
            .iter()
            .filter(|(_, _, handle, transform, _, visible, split)| {
                let handle = split.map_or(&handle.0, |s| &s.original);
                visible.get()
                    && meshes.get(handle).is_some_and(|mesh| {
                        intersects_mesh(rect, mesh, transform, camera, camera_transform)
                    })
            })
            .map(|(entity, id, _, _, selected, ..)| (*id, entity, selected))
            .collect();
        hits.sort_by_key(|hit| hit.0);
        if !gesture.toggle {
            for entity in &selected {
                commands.entity(entity).remove::<Selected>();
            }
        }
        for (_, entity, was_selected) in hits {
            if gesture.toggle && was_selected {
                commands.entity(entity).remove::<Selected>();
            } else {
                commands.entity(entity).insert(counter.next());
            }
        }
        return;
    }
    let Ok(ray) = camera.viewport_to_world(camera_transform, cursor) else {
        return;
    };
    // A wall's generated detail picks the wall it belongs to.
    let is_object = |entity: Entity| objects.contains(entity) || details.contains(entity);
    let settings = MeshRayCastSettings::default()
        .with_filter(&is_object)
        .always_early_exit();
    let alt = keys.any_pressed([KeyCode::AltLeft, KeyCode::AltRight]);
    let target = ray_cast
        .cast_ray(ray, &settings)
        .first()
        .map(|(entity, _)| {
            let mut picked = details.get(*entity).map_or(*entity, ChildOf::parent);
            if !alt {
                for ancestor in parents.iter_ancestors(picked) {
                    if groups.contains(ancestor) {
                        picked = ancestor;
                    }
                }
            }
            picked
        });
    requests.write(SelectRequest {
        target,
        toggle: gesture.toggle,
    });
}

fn clear_on_escape(
    pending: Res<Marquee>,
    keys: Res<ButtonInput<KeyCode>>,
    egui_input: Res<EguiWantsInput>,
    gizmo: Res<GizmoInteraction>,
    tool: Res<EditorTool>,
    mut requests: MessageWriter<SelectRequest>,
) {
    // In the wall tool, Esc ends the chain or leaves the tool instead.
    if keys.just_pressed(KeyCode::Escape)
        && *tool == EditorTool::Select
        && !egui_input.wants_any_keyboard_input()
        && !pending.pending()
        && !gizmo.is_dragging()
    {
        requests.write(SelectRequest {
            target: None,
            toggle: false,
        });
    }
}

fn apply_selection(
    mut commands: Commands,
    mut requests: MessageReader<SelectRequest>,
    mut counter: ResMut<SelectionCounter>,
    selected: Query<Entity, With<Selected>>,
    objects: Query<Has<Selected>, With<ObjectId>>,
) {
    for request in requests.read() {
        match (request.target, request.toggle) {
            (Some(target), true) => {
                if let Ok(is_selected) = objects.get(target) {
                    if is_selected {
                        commands.entity(target).remove::<Selected>();
                    } else {
                        commands.entity(target).insert(counter.next());
                    }
                }
            }
            (target, false) => {
                for entity in &selected {
                    if Some(entity) != target {
                        commands.entity(entity).remove::<Selected>();
                    }
                }
                if let Some(target) = target.filter(|t| objects.contains(*t)) {
                    commands.entity(target).insert(counter.next());
                }
            }
            (None, true) => {}
        }
    }
}

/// Outline edges of each mesh in local space, computed on first use.
#[derive(Resource, Default)]
pub(crate) struct OutlineEdges(HashMap<AssetId<Mesh>, Arc<[[Vec3; 2]]>>);

impl OutlineEdges {
    /// The edges of `mesh`, worked out the first time they are asked for.
    pub(crate) fn of(
        &mut self,
        mesh: &Handle<Mesh>,
        meshes: &Assets<Mesh>,
    ) -> Option<Arc<[[Vec3; 2]]>> {
        if let Some(edges) = self.0.get(&mesh.id()) {
            return Some(edges.clone());
        }
        let edges: Arc<[[Vec3; 2]]> = outline_edges(meshes.get(mesh)?).into();
        self.0.insert(mesh.id(), edges.clone());
        Some(edges)
    }
}

fn draw_outlines(
    mut gizmos: Gizmos<OutlineGizmos>,
    mut cache: ResMut<OutlineEdges>,
    mut mesh_events: MessageReader<AssetEvent<Mesh>>,
    meshes: Res<Assets<Mesh>>,
    tool: Res<EditorTool>,
    selected: Query<
        (
            &Mesh3d,
            &GlobalTransform,
            Option<&crate::materials::SplitSource>,
            Option<&crate::mass::Mass>,
            Option<(
                &crate::walls::fixtures::WallFixture,
                &bevy::camera::primitives::Aabb,
            )>,
        ),
        With<Selected>,
    >,
) {
    for event in mesh_events.read() {
        if let AssetEvent::Modified { id } | AssetEvent::Removed { id } = event {
            cache.0.remove(id);
        }
    }
    // The Shape tool draws the edges itself.
    if *tool == EditorTool::Shape {
        return;
    }
    for (mesh, transform, split, mass, fixture) in &selected {
        // Fine joinery would drown in its own edges: a box round it will do.
        if let Some((_, bounds)) = fixture.filter(|(f, _)| f.design.is_some()) {
            let (c, h) = (Vec3::from(bounds.center), Vec3::from(bounds.half_extents));
            let own = Transform::from_translation(c).with_scale(h * 2.0);
            gizmos.cube(*transform * own, OUTLINE_COLOR);
            continue;
        }
        // Rounded edges are drawn as the one edge they were.
        if let Some(mass) = mass.filter(|m| m.finish.round > 0.0) {
            for (a, b) in mass.hard_edges() {
                let [a, b] = [a, b].map(|i| transform.transform_point(mass.vertices[i as usize]));
                gizmos.line(a, b, OUTLINE_COLOR);
            }
            continue;
        }
        let whole = split.map_or(&mesh.0, |s| &s.original);
        let Some(edges) = cache.of(whole, &meshes) else {
            continue;
        };
        for [a, b] in edges.iter() {
            gizmos.line(
                transform.transform_point(*a),
                transform.transform_point(*b),
                OUTLINE_COLOR,
            );
        }
    }
}

/// Boundary edges and creases of a triangle mesh: the lines that describe
/// its shape (12 edges for a box, the border for a plane), without the
/// diagonals of flat faces.
fn outline_edges(mesh: &Mesh) -> Vec<[Vec3; 2]> {
    if mesh.primitive_topology() != PrimitiveTopology::TriangleList {
        return Vec::new();
    }
    let Ok(VertexAttributeValues::Float32x3(positions)) =
        mesh.try_attribute(Mesh::ATTRIBUTE_POSITION)
    else {
        return Vec::new();
    };
    let indices: Vec<usize> = match mesh.try_indices_option() {
        Ok(Some(indices)) => indices.iter().collect(),
        Ok(None) => (0..positions.len()).collect(),
        Err(_) => return Vec::new(),
    };

    // Weld vertices that share a position (faces have their own copies).
    let mut welded: HashMap<[i64; 3], usize> = HashMap::default();
    let mut points: Vec<Vec3> = Vec::new();
    let vertex_point: Vec<usize> = positions
        .iter()
        .map(|p| {
            let key = p.map(|c| (c * 1e4).round() as i64);
            *welded.entry(key).or_insert_with(|| {
                points.push(Vec3::from(*p));
                points.len() - 1
            })
        })
        .collect();

    // Normals of the faces that meet at each edge.
    let mut edge_normals: HashMap<(usize, usize), Vec<Vec3>> = HashMap::default();
    for tri in indices.chunks_exact(3) {
        let [a, b, c] = [tri[0], tri[1], tri[2]].map(|i| vertex_point[i]);
        let normal = (points[b] - points[a])
            .cross(points[c] - points[a])
            .normalize_or_zero();
        if normal == Vec3::ZERO {
            continue;
        }
        for (u, v) in [(a, b), (b, c), (c, a)] {
            edge_normals
                .entry((u.min(v), u.max(v)))
                .or_default()
                .push(normal);
        }
    }

    let crease = CREASE_ANGLE.to_radians().cos();
    edge_normals
        .into_iter()
        .filter(|(_, normals)| {
            normals.len() == 1 || normals.iter().any(|n| n.dot(normals[0]) < crease)
        })
        .map(|((u, v), _)| [points[u], points[v]])
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reverse_marquee_toggles_and_clips_crossing_edges() {
        let mut keys = ButtonInput::default();
        keys.press(KeyCode::ShiftRight);
        let mut gesture = Marquee::default();
        gesture.begin(Vec2::splat(30.), toggle_held(&keys));
        gesture.update(Vec2::splat(29.));
        assert!(gesture.bounds.is_none());
        gesture.update(Vec2::splat(10.));
        assert!(gesture.toggle);
        let rect = gesture.bounds.unwrap();
        assert_eq!(
            clip_segment(rect, Vec2::new(0., 20.), Vec2::new(40., 20.)),
            Some([Vec2::new(10., 20.), Vec2::new(30., 20.)])
        );
        assert!(clip_segment(rect, Vec2::ZERO, Vec2::new(40., 0.)).is_none());
    }
}
