//! Snapping settings for gizmo edits: eight translation increments (or off),
//! independent rotation and scale steps, and surface snapping. Holding Ctrl
//! during a drag bypasses all snapping.

use bevy::prelude::*;
use bevy_egui::input::EguiWantsInput;

/// Translation increments in meters, finest first.
pub const TRANSLATE_STEPS: [f32; 8] = [0.001, 0.005, 0.01, 0.05, 0.1, 0.25, 0.5, 1.0];
/// Rotation increments in degrees.
pub const ROTATE_STEPS: [f32; 7] = [1.0, 5.0, 10.0, 15.0, 30.0, 45.0, 90.0];
/// Scale factor increments.
pub const SCALE_STEPS: [f32; 6] = [0.01, 0.05, 0.1, 0.25, 0.5, 1.0];

pub struct SnappingPlugin;

impl Plugin for SnappingPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Snapping>()
            .add_systems(Update, step_shortcuts);
    }
}

/// Each field is an index into its step table; `None` means off.
#[derive(Resource, Clone, Copy, PartialEq, Debug)]
pub struct Snapping {
    pub translate: Option<usize>,
    pub rotate: Option<usize>,
    pub scale: Option<usize>,
    /// Translation drags drop the selection onto the surface under the cursor.
    pub surface: bool,
}

impl Default for Snapping {
    fn default() -> Self {
        Self {
            translate: Some(4), // 0.1 m
            rotate: Some(2),    // 10°
            scale: None,
            surface: false,
        }
    }
}

impl Snapping {
    pub fn translate_step(&self) -> Option<f32> {
        self.translate.map(|i| TRANSLATE_STEPS[i])
    }

    pub fn rotate_step(&self) -> Option<f32> {
        self.rotate.map(|i| ROTATE_STEPS[i].to_radians())
    }

    pub fn scale_step(&self) -> Option<f32> {
        self.scale.map(|i| SCALE_STEPS[i])
    }
}

/// Rounds `value` to the nearest multiple of `step`.
pub fn snap(value: f32, step: f32) -> f32 {
    (value / step).round() * step
}

pub fn bypass_held(keys: &ButtonInput<KeyCode>) -> bool {
    keys.any_pressed([KeyCode::ControlLeft, KeyCode::ControlRight])
}

/// `[` and `]` step the translation increment down and up, through off.
fn step_shortcuts(
    keys: Res<ButtonInput<KeyCode>>,
    egui_input: Res<EguiWantsInput>,
    mut snapping: ResMut<Snapping>,
) {
    if egui_input.wants_any_keyboard_input() {
        return;
    }
    let last = TRANSLATE_STEPS.len() - 1;
    if keys.just_pressed(KeyCode::BracketLeft) {
        snapping.translate = match snapping.translate {
            Some(0) | None => None,
            Some(i) => Some(i - 1),
        };
    }
    if keys.just_pressed(KeyCode::BracketRight) {
        snapping.translate = Some(snapping.translate.map_or(0, |i| (i + 1).min(last)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snaps_to_nearest_multiple() {
        assert!((snap(0.37, 0.25) - 0.25).abs() < 1e-6);
        assert!((snap(0.38, 0.25) - 0.5).abs() < 1e-6);
        assert!((snap(-1.26, 0.5) + 1.5).abs() < 1e-6);
        assert!((snap(0.0124, 0.005) - 0.01).abs() < 1e-6);
    }

    #[test]
    fn eight_translation_levels() {
        assert_eq!(TRANSLATE_STEPS.len(), 8);
        assert!(TRANSLATE_STEPS.windows(2).all(|w| w[0] < w[1]));
    }
}
