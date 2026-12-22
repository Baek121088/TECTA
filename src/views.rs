//! Viewport view modes: perspective and the top/front/right orthographic views.
//!
//! Each mode remembers its own camera placement and zoom, so switching away
//! and back returns to exactly the same view.

use bevy::camera::ScalingMode;
use bevy::input::keyboard::KeyCode;
use bevy::prelude::*;
use bevy::state::state::StateTransitionEvent;
use bevy_egui::input::EguiWantsInput;

use crate::camera::ViewportCamera;

/// Distance from the construction plane to an orthographic camera. Shadow
/// cascades start at the camera, so it sits close to the scene; the depth
/// range extends behind it so taller content is still drawn.
const ORTHO_DISTANCE: f32 = 20.0;
const ORTHO_DEPTH: f32 = 2000.0;
/// Visible height of a freshly opened orthographic view, in meters.
const ORTHO_DEFAULT_HEIGHT: f32 = 12.0;

pub struct ViewsPlugin;

impl Plugin for ViewsPlugin {
    fn build(&self, app: &mut App) {
        app.init_state::<ViewMode>()
            .init_resource::<SavedViews>()
            .add_message::<ViewRequest>()
            .add_systems(
                Update,
                (view_shortcuts, apply_view_request, switch_view).chain(),
            );
    }
}

#[derive(States, Default, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ViewMode {
    #[default]
    Perspective,
    Top,
    Front,
    Right,
}

impl ViewMode {
    pub const ALL: [ViewMode; 4] = [Self::Perspective, Self::Top, Self::Front, Self::Right];

    pub fn label(self) -> &'static str {
        match self {
            Self::Perspective => "Perspective",
            Self::Top => "Top",
            Self::Front => "Front",
            Self::Right => "Right",
        }
    }

    /// Unreal-style viewport shortcuts (with Alt).
    pub fn shortcut(self) -> &'static str {
        match self {
            Self::Perspective => "Alt+G",
            Self::Top => "Alt+J",
            Self::Front => "Alt+H",
            Self::Right => "Alt+K",
        }
    }

    fn key(self) -> KeyCode {
        match self {
            Self::Perspective => KeyCode::KeyG,
            Self::Top => KeyCode::KeyJ,
            Self::Front => KeyCode::KeyH,
            Self::Right => KeyCode::KeyK,
        }
    }

    /// Camera axes for an orthographic view: (screen up, direction from the
    /// plane toward the camera). Top looks down with -Z up; Front looks
    /// along -Z; Right looks along -X.
    fn ortho_basis(self) -> Option<(Vec3, Vec3)> {
        match self {
            Self::Perspective => None,
            Self::Top => Some((Vec3::NEG_Z, Vec3::Y)),
            Self::Front => Some((Vec3::Y, Vec3::Z)),
            Self::Right => Some((Vec3::Y, Vec3::X)),
        }
    }
}

/// Ask to switch the viewport to another view. Ignored while a mouse drag
/// is navigating the current view.
#[derive(Message, Clone, Copy)]
pub struct ViewRequest(pub ViewMode);

/// Last camera placement of each view, indexed by `ViewMode as usize`.
#[derive(Resource, Default)]
struct SavedViews([Option<(Transform, Projection)>; 4]);

fn view_shortcuts(
    keys: Res<ButtonInput<KeyCode>>,
    egui_input: Res<EguiWantsInput>,
    mut requests: MessageWriter<ViewRequest>,
) {
    if !keys.any_pressed([KeyCode::AltLeft, KeyCode::AltRight])
        || egui_input.wants_any_keyboard_input()
    {
        return;
    }
    for mode in ViewMode::ALL {
        if keys.just_pressed(mode.key()) {
            requests.write(ViewRequest(mode));
        }
    }
}

fn apply_view_request(
    mut requests: MessageReader<ViewRequest>,
    mouse: Res<ButtonInput<MouseButton>>,
    current: Res<State<ViewMode>>,
    mut next: ResMut<NextState<ViewMode>>,
) {
    // Not while a mouse drag (navigation or gizmo) is in progress.
    let navigating =
        mouse.any_pressed([MouseButton::Left, MouseButton::Right, MouseButton::Middle]);
    if let Some(ViewRequest(mode)) = requests.read().last().copied()
        && !navigating
        && mode != *current.get()
    {
        next.set(mode);
    }
}

fn switch_view(
    mut transitions: MessageReader<StateTransitionEvent<ViewMode>>,
    mut saved: ResMut<SavedViews>,
    camera: Single<(&mut Transform, &mut Projection), With<ViewportCamera>>,
) {
    let (mut transform, mut projection) = camera.into_inner();
    for transition in transitions.read() {
        let (Some(exited), Some(entered)) = (transition.exited, transition.entered) else {
            continue;
        };
        if exited == entered {
            continue;
        }
        saved.0[exited as usize] = Some((*transform, projection.clone()));
        let (view, view_projection) = saved.0[entered as usize]
            .clone()
            .or_else(|| default_ortho_view(entered))
            .expect("the perspective view is saved before it is first left");
        *transform = view;
        *projection = view_projection;
    }
}

/// Orthographic view centered on the origin.
fn default_ortho_view(mode: ViewMode) -> Option<(Transform, Projection)> {
    let (up, back) = mode.ortho_basis()?;
    let transform = Transform::from_translation(back * ORTHO_DISTANCE).looking_to(-back, up);
    let projection = Projection::Orthographic(OrthographicProjection {
        near: -ORTHO_DEPTH,
        far: ORTHO_DEPTH,
        scaling_mode: ScalingMode::FixedVertical {
            viewport_height: ORTHO_DEFAULT_HEIGHT,
        },
        ..OrthographicProjection::default_3d()
    });
    Some((transform, projection))
}
