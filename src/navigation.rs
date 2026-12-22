//! Unreal-style viewport navigation.
//!
//! Perspective: hold RMB inside the viewport to fly: mouse to look, WASD to
//! move, Q/E down/up in world space, wheel to change flight speed. The cursor
//! is hidden and grabbed while flying and returned to where it was on release.
//! Without RMB the wheel moves toward what is under the cursor, MMB drag
//! slides the view and Shift+MMB drag turns around the selection.
//!
//! Orthographic: RMB or MMB drag pans, wheel zooms toward the cursor.
//!
//! Any view: F frames the selection, Home the whole scene.

use bevy::camera::ScalingMode;
use bevy::camera::primitives::Aabb;
use bevy::input::mouse::{AccumulatedMouseMotion, AccumulatedMouseScroll, MouseScrollUnit};
use bevy::prelude::*;
use bevy::window::{CursorGrabMode, CursorOptions, PrimaryWindow, WindowFocused};
use bevy_egui::input::EguiWantsInput;

use crate::camera::{ViewportCamera, ViewportRegion};
use crate::selection::Selected;
use crate::views::ViewMode;

/// Radians of rotation per pixel of raw mouse motion.
const LOOK_SENSITIVITY: f32 = 0.0025;
/// Pitch stops just short of straight up/down to keep the view stable.
const PITCH_LIMIT: f32 = 89f32.to_radians();
/// Flight speed range in meters per second, and the factor per wheel notch.
const SPEED_MIN: f32 = 0.25;
const SPEED_MAX: f32 = 64.0;
const SPEED_STEP: f32 = 1.25;
/// Pixel-based wheels (touchpads) report this many pixels per notch.
const PIXELS_PER_NOTCH: f32 = 100.0;
/// Orthographic view height range in meters, and the zoom factor per notch.
const ORTHO_HEIGHT_MIN: f32 = 0.05;
const ORTHO_HEIGHT_MAX: f32 = 2000.0;
const ZOOM_STEP: f32 = 1.2;
/// Framing leaves this much room around the selection.
const FRAME_MARGIN: f32 = 1.2;
/// Smallest size framing zooms to, in meters.
const FRAME_MIN_SIZE: f32 = 0.1;

pub struct NavigationPlugin;

impl Plugin for NavigationPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Flight>()
            .init_resource::<Pan>()
            .add_message::<FrameRequest>()
            .add_systems(
                Update,
                (
                    clear_input_on_focus_loss,
                    fly.run_if(in_state(ViewMode::Perspective))
                        .run_if(editor_camera_interactive),
                    slide_and_dolly
                        .run_if(in_state(ViewMode::Perspective))
                        .run_if(|edge: Res<crate::walls::EdgeTool>| !edge.modal())
                        .run_if(editor_camera_interactive),
                    pan_and_zoom
                        .run_if(not(in_state(ViewMode::Perspective)))
                        .run_if(|edge: Res<crate::walls::EdgeTool>| !edge.modal())
                        .run_if(editor_camera_interactive),
                    frame_selection.run_if(editor_camera_interactive),
                )
                    .chain(),
            );
    }
}

/// Editor navigation stays paused while a placed camera fills the viewport,
/// keeping both the editor camera and placed cameras independent.
fn editor_camera_interactive(preview: Option<Res<crate::cameras::CameraPreview>>) -> bool {
    !preview.is_some_and(|p| p.blocks_editor_camera())
}

/// Fly-camera state for the viewport camera. Orientation is kept as
/// yaw/pitch so look input never accumulates roll.
#[derive(Component)]
pub struct FlyCamera {
    /// Flight speed in meters per second.
    pub speed: f32,
    yaw: f32,
    pitch: f32,
}

impl FlyCamera {
    pub fn new(transform: &Transform, speed: f32) -> Self {
        let (yaw, pitch, _) = transform.rotation.to_euler(EulerRot::YXZ);
        Self {
            speed: speed.clamp(SPEED_MIN, SPEED_MAX),
            yaw,
            pitch: pitch.clamp(-PITCH_LIMIT, PITCH_LIMIT),
        }
    }
}

/// Whether a flight is in progress, and where to put the cursor back.
#[derive(Resource, Default)]
struct Flight {
    active: bool,
    cursor_return: Option<Vec2>,
}

/// Losing focus can swallow button releases; drop held buttons so nothing
/// stays stuck when the window comes back.
fn clear_input_on_focus_loss(
    mut focus: MessageReader<WindowFocused>,
    mut mouse: ResMut<ButtonInput<MouseButton>>,
    mut keys: ResMut<ButtonInput<KeyCode>>,
) {
    if focus.read().any(|event| !event.focused) {
        mouse.release_all();
        keys.release_all();
    }
}

#[allow(clippy::too_many_arguments)]
fn fly(
    time: Res<Time>,
    mouse: Res<ButtonInput<MouseButton>>,
    keys: Res<ButtonInput<KeyCode>>,
    motion: Res<AccumulatedMouseMotion>,
    scroll: Res<AccumulatedMouseScroll>,
    egui_input: Res<EguiWantsInput>,
    region: Res<ViewportRegion>,
    mut flight: ResMut<Flight>,
    window: Single<(&mut Window, &mut CursorOptions), With<PrimaryWindow>>,
    camera: Single<(&mut Transform, &mut FlyCamera), With<ViewportCamera>>,
) {
    let (mut window, mut cursor) = window.into_inner();
    let (mut transform, mut fly_camera) = camera.into_inner();

    if !flight.active {
        // A left-button drag (gizmo, click) keeps the mouse; don't fly.
        if mouse.just_pressed(MouseButton::Right)
            && !mouse.pressed(MouseButton::Left)
            && window.focused
            && region.contains_cursor(&window)
            && !egui_input.wants_any_pointer_input()
        {
            flight.active = true;
            flight.cursor_return = window.cursor_position();
            cursor.visible = false;
            // Bevy falls back to confinement where locking is unsupported;
            // look input uses raw motion, so either mode works.
            cursor.grab_mode = CursorGrabMode::Locked;
        }
        // Motion from the press frame predates the flight; ignore it.
        return;
    }

    if !mouse.pressed(MouseButton::Right) || !window.focused {
        flight.active = false;
        cursor.visible = true;
        cursor.grab_mode = CursorGrabMode::None;
        if let Some(pos) = flight.cursor_return.take() {
            window.set_cursor_position(Some(pos));
        }
        return;
    }

    // Look. Raw motion is already per-frame, so no delta-time scaling.
    fly_camera.yaw -= motion.delta.x * LOOK_SENSITIVITY;
    fly_camera.pitch =
        (fly_camera.pitch - motion.delta.y * LOOK_SENSITIVITY).clamp(-PITCH_LIMIT, PITCH_LIMIT);
    transform.rotation = Quat::from_euler(EulerRot::YXZ, fly_camera.yaw, fly_camera.pitch, 0.0);

    // Speed.
    let notches = wheel_notches(&scroll);
    if notches != 0.0 {
        fly_camera.speed =
            (fly_camera.speed * SPEED_STEP.powf(notches)).clamp(SPEED_MIN, SPEED_MAX);
    }

    // Move: WASD along the view, Q/E along world up.
    let axis = |positive: KeyCode, negative: KeyCode| {
        keys.pressed(positive) as i8 as f32 - keys.pressed(negative) as i8 as f32
    };
    let direction = transform.forward() * axis(KeyCode::KeyW, KeyCode::KeyS)
        + transform.right() * axis(KeyCode::KeyD, KeyCode::KeyA)
        + Vec3::Y * axis(KeyCode::KeyE, KeyCode::KeyQ);
    transform.translation += direction.normalize_or_zero() * fly_camera.speed * time.delta_secs();
}

/// Share of the distance to what is under the cursor covered per notch.
const DOLLY_STEP: f32 = 0.14;

/// Turns the view by `turn` radians (around up, then to the side) around
/// `pivot`, keeping its distance.
fn orbit(transform: &mut Transform, camera: &mut FlyCamera, pivot: Vec3, turn: Vec2) {
    let local = transform.rotation.inverse() * (transform.translation - pivot);
    camera.yaw -= turn.x;
    camera.pitch = (camera.pitch - turn.y).clamp(-PITCH_LIMIT, PITCH_LIMIT);
    transform.rotation = Quat::from_euler(EulerRot::YXZ, camera.yaw, camera.pitch, 0.0);
    transform.translation = pivot + transform.rotation * local;
}

/// The wheel and the middle button in perspective, when not flying.
#[allow(clippy::too_many_arguments)]
fn slide_and_dolly(
    mouse: Res<ButtonInput<MouseButton>>,
    keys: Res<ButtonInput<KeyCode>>,
    motion: Res<AccumulatedMouseMotion>,
    scroll: Res<AccumulatedMouseScroll>,
    egui_input: Res<EguiWantsInput>,
    region: Res<ViewportRegion>,
    flight: Res<Flight>,
    levels: Res<crate::levels::Levels>,
    // The point the drag keeps under the cursor or turns around.
    mut drag: Local<Option<(Vec3, bool)>>,
    window: Single<&Window, With<PrimaryWindow>>,
    camera: Single<
        (&Camera, &GlobalTransform, &mut Transform, &mut FlyCamera),
        With<ViewportCamera>,
    >,
    selected: Query<(&GlobalTransform, &Aabb), With<Selected>>,
) {
    let (camera, view, mut transform, mut fly_camera) = camera.into_inner();
    if flight.active || !window.focused || !mouse.pressed(MouseButton::Middle) {
        *drag = None;
    }
    let usable = !flight.active
        && window.focused
        && region.contains_cursor(&window)
        && !egui_input.wants_any_pointer_input();
    // Where a ray meets the floor being worked on, or a point some way off.
    let ground = |ray: Ray3d| {
        let drop = levels.current().elevation - ray.origin.y;
        let along = drop / ray.direction.y;
        let along = if along.is_finite() && along > 0.5 {
            along.min(80.0)
        } else {
            20.0
        };
        ray.get_point(along)
    };
    if let Some((point, turning)) = *drag {
        if turning {
            let turn = motion.delta * LOOK_SENSITIVITY * 1.6;
            orbit(&mut transform, &mut fly_camera, point, turn);
        } else if let Projected::Scale(scale) = metres_per_pixel(camera, view, point) {
            let (right, up) = (transform.right(), transform.up());
            transform.translation += (up * motion.delta.y - right * motion.delta.x) * scale;
        }
        return;
    }
    if !usable {
        return;
    }
    if mouse.just_pressed(MouseButton::Middle) && !mouse.pressed(MouseButton::Left) {
        let turning = keys.any_pressed([KeyCode::ShiftLeft, KeyCode::ShiftRight]);
        let middle = Ray3d::new(transform.translation, transform.forward());
        let under = window
            .cursor_position()
            .and_then(|p| camera.viewport_to_world(view, p).ok());
        let point = if turning {
            let (sum, count) = selected
                .iter()
                .fold((Vec3::ZERO, 0.0), |(sum, n), (t, aabb)| {
                    (sum + t.transform_point(aabb.center.into()), n + 1.0)
                });
            if count > 0.0 {
                sum / count
            } else {
                ground(middle)
            }
        } else {
            ground(under.unwrap_or(middle))
        };
        *drag = Some((point, turning));
        return;
    }
    let notches = wheel_notches(&scroll);
    if notches != 0.0
        && let Some(ray) = window
            .cursor_position()
            .and_then(|p| camera.viewport_to_world(view, p).ok())
    {
        let distance = ground(ray).distance(transform.translation).max(1.0);
        let share = 1.0 - (1.0 - DOLLY_STEP).powf(notches);
        transform.translation += *ray.direction * (distance * share.max(-0.6));
    }
}

enum Projected {
    Scale(f32),
    Behind,
}

/// How far a point at the depth of `point` moves per pixel.
fn metres_per_pixel(camera: &Camera, view: &GlobalTransform, point: Vec3) -> Projected {
    let (Ok(a), Ok(b)) = (
        camera.world_to_viewport(view, point),
        camera.world_to_viewport(view, point + view.right().as_vec3()),
    ) else {
        return Projected::Behind;
    };
    let pixels = a.distance(b);
    if pixels > 1e-3 {
        Projected::Scale((1.0 / pixels).min(1.0))
    } else {
        Projected::Behind
    }
}

/// Asks to fit the selection, or the whole scene, in the view.
#[derive(Message, Clone, Copy)]
pub(crate) struct FrameRequest {
    pub all: bool,
}

pub(crate) fn wheel_notches(scroll: &AccumulatedMouseScroll) -> f32 {
    match scroll.unit {
        MouseScrollUnit::Line => scroll.delta.y,
        MouseScrollUnit::Pixel => scroll.delta.y / PIXELS_PER_NOTCH,
    }
}

/// Cursor position of the previous frame while an orthographic pan drag is
/// in progress.
#[derive(Resource, Default)]
struct Pan(Option<Vec2>);

fn pan_and_zoom(
    mouse: Res<ButtonInput<MouseButton>>,
    scroll: Res<AccumulatedMouseScroll>,
    egui_input: Res<EguiWantsInput>,
    region: Res<ViewportRegion>,
    mut pan: ResMut<Pan>,
    window: Single<&Window, With<PrimaryWindow>>,
    camera: Single<(&mut Transform, &mut Projection), With<ViewportCamera>>,
) {
    let (mut transform, mut projection) = camera.into_inner();
    let Projection::Orthographic(ortho) = &mut *projection else {
        return;
    };
    let ScalingMode::FixedVertical { viewport_height } = &mut ortho.scaling_mode else {
        return;
    };
    let Some(rect) = region.0 else {
        pan.0 = None;
        return;
    };
    let meters_per_px = *viewport_height / rect.height().max(1) as f32;
    let (right, up) = (transform.right(), transform.up());
    let cursor = window.physical_cursor_position();
    let buttons = [MouseButton::Right, MouseButton::Middle];
    let usable =
        window.focused && region.contains_cursor(&window) && !egui_input.wants_any_pointer_input();

    // Pan: the point under the cursor stays under the cursor.
    match pan.0 {
        None if mouse.any_just_pressed(buttons) && usable && !mouse.pressed(MouseButton::Left) => {
            pan.0 = cursor
        }
        Some(_) if !mouse.any_pressed(buttons) || !window.focused => pan.0 = None,
        Some(last) => {
            if let Some(now) = cursor {
                let delta = (now - last) * meters_per_px;
                transform.translation += up * delta.y - right * delta.x;
                pan.0 = Some(now);
            }
        }
        None => {}
    }

    // Zoom toward the cursor.
    let notches = wheel_notches(&scroll);
    if notches != 0.0
        && usable
        && let Some(cursor) = cursor
    {
        let height =
            (*viewport_height * ZOOM_STEP.powf(-notches)).clamp(ORTHO_HEIGHT_MIN, ORTHO_HEIGHT_MAX);
        let offset = (cursor - rect.as_rect().center()) * meters_per_px;
        let under_cursor = right * offset.x - up * offset.y;
        transform.translation += under_cursor * (1.0 - height / *viewport_height);
        *viewport_height = height;
    }
}

/// F: fit the selection in the view, keeping the viewing direction.
#[allow(clippy::type_complexity)]
fn frame_selection(
    keys: Res<ButtonInput<KeyCode>>,
    mouse: Res<ButtonInput<MouseButton>>,
    egui_input: Res<EguiWantsInput>,
    region: Res<ViewportRegion>,
    mut requests: MessageReader<FrameRequest>,
    selected: Query<(&GlobalTransform, &Aabb), With<Selected>>,
    everything: Query<
        (&GlobalTransform, &Aabb, &InheritedVisibility),
        (With<crate::scene::ObjectId>, Without<crate::scene::Ground>),
    >,
    camera: Single<(&mut Transform, &mut Projection), With<ViewportCamera>>,
) {
    let ctrl = keys.any_pressed([KeyCode::ControlLeft, KeyCode::ControlRight]);
    let pressed = keys.just_pressed(KeyCode::KeyF)
        && !ctrl
        && !egui_input.wants_any_keyboard_input()
        && !mouse.any_pressed([MouseButton::Left, MouseButton::Right, MouseButton::Middle]);
    let request = requests.read().last().copied();
    if !pressed && request.is_none() {
        return;
    }
    let bounds: Vec<(&GlobalTransform, &Aabb)> = if request.is_some_and(|r| r.all) {
        everything
            .iter()
            .filter(|(.., visible)| visible.get())
            .map(|(t, aabb, _)| (t, aabb))
            .collect()
    } else {
        selected.iter().collect()
    };
    // World-space corners of the bounds of every object to fit.
    let corners: Vec<Vec3> = bounds
        .into_iter()
        .flat_map(|(transform, aabb)| {
            let (center, half) = (Vec3::from(aabb.center), Vec3::from(aabb.half_extents));
            (0..8).map(move |i| {
                let sign = Vec3::new(
                    if i & 1 == 0 { -1.0 } else { 1.0 },
                    if i & 2 == 0 { -1.0 } else { 1.0 },
                    if i & 4 == 0 { -1.0 } else { 1.0 },
                );
                transform.transform_point(center + half * sign)
            })
        })
        .collect();
    if corners.is_empty() {
        return;
    }
    let min = corners.iter().fold(Vec3::MAX, |a, b| a.min(*b));
    let max = corners.iter().fold(Vec3::MIN, |a, b| a.max(*b));
    let center = (min + max) * 0.5;

    let (mut transform, mut projection) = camera.into_inner();
    match &mut *projection {
        Projection::Perspective(perspective) => {
            let radius = ((max - min).length() * 0.5).max(FRAME_MIN_SIZE);
            let half_vertical = perspective.fov * 0.5;
            let half_horizontal = (half_vertical.tan() * perspective.aspect_ratio).atan();
            let distance = FRAME_MARGIN * radius / half_vertical.min(half_horizontal).sin();
            transform.translation = center - transform.forward() * distance;
        }
        Projection::Orthographic(ortho) => {
            let ScalingMode::FixedVertical { viewport_height } = &mut ortho.scaling_mode else {
                return;
            };
            let (right, up) = (transform.right(), transform.up());
            let width = corners
                .iter()
                .map(|c| c.dot(*right))
                .fold(f32::MIN, f32::max)
                - corners
                    .iter()
                    .map(|c| c.dot(*right))
                    .fold(f32::MAX, f32::min);
            let height = corners.iter().map(|c| c.dot(*up)).fold(f32::MIN, f32::max)
                - corners.iter().map(|c| c.dot(*up)).fold(f32::MAX, f32::min);
            let aspect = region
                .0
                .map(|rect| rect.width() as f32 / rect.height().max(1) as f32)
                .unwrap_or(1.0);
            *viewport_height = (FRAME_MARGIN * height.max(width / aspect)).max(FRAME_MIN_SIZE);
            // Slide within the view plane; the distance to the plane is kept.
            let offset = center - transform.translation;
            transform.translation += right * offset.dot(*right) + up * offset.dot(*up);
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn orbiting_keeps_the_distance_and_the_pivot_in_view() {
        let pivot = Vec3::new(2.0, 1.0, -3.0);
        let mut transform = Transform::from_xyz(8.0, 6.0, 9.0).looking_at(pivot, Vec3::Y);
        let mut camera = FlyCamera::new(&transform, 5.0);
        let before = transform.translation.distance(pivot);
        orbit(&mut transform, &mut camera, pivot, Vec2::new(0.7, 0.2));
        assert!((transform.translation.distance(pivot) - before).abs() < 1e-3);
        let toward = (pivot - transform.translation).normalize();
        assert!(toward.dot(*transform.forward()) > 0.9999);
    }
}
