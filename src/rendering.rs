//! Global render settings: background, ambient light and shadow quality.

use bevy::light::DirectionalLightShadowMap;
use bevy::prelude::*;

/// Deep cool-slate studio viewport background.
pub const BACKGROUND: Color = Color::srgb(0.08, 0.08, 0.08);

pub struct RenderingPlugin;

impl Plugin for RenderingPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<DisplaySettings>()
            .add_systems(
                PostUpdate,
                (
                    apply_shadows,
                    apply_colors
                        .after(crate::surfaces::rebuild)
                        .after(crate::walls::rebuild_walls),
                ),
            )
            .insert_resource(ClearColor(BACKGROUND))
            .insert_resource(GlobalAmbientLight {
                color: Color::srgb(0.96, 0.96, 0.96),
                brightness: 175.0,
                ..default()
            })
            // Higher-resolution shadow map keeps the filtered (soft) edges clean.
            .insert_resource(DirectionalLightShadowMap { size: 4096 });
    }
}

use crate::scene::{Ground, ObjectId};

#[derive(Resource, Clone, Copy, PartialEq, Eq)]
pub struct DisplaySettings {
    pub shadows: bool,
    pub random: bool,
    pub seed: u32,
}
impl Default for DisplaySettings {
    fn default() -> Self {
        Self {
            shadows: true,
            random: false,
            seed: 0,
        }
    }
}

// Snapshot the real handle, never the temporary viewport colour.
#[derive(Component)]
pub(crate) struct OriginalMaterial(pub Handle<StandardMaterial>);

fn apply_shadows(settings: Res<DisplaySettings>, mut lights: Query<&mut DirectionalLight>) {
    for mut light in &mut lights {
        if (settings.is_changed() || light.is_added())
            && light.shadow_maps_enabled != settings.shadows
        {
            light.shadow_maps_enabled = settings.shadows;
        }
    }
}

// Keep a bounded palette for batching. Consecutive IDs advance around the
// colour wheel by approximately the golden angle, even across rebuilds.
fn swatch(id: ObjectId, seed: u32) -> usize {
    (id.0.wrapping_mul(79).wrapping_add(u64::from(seed) * 37) % 128) as usize
}
fn apply_colors(
    mut commands: Commands,
    settings: Res<DisplaySettings>,
    mut palette: Local<Vec<Handle<StandardMaterial>>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut objects: Query<
        (
            Entity,
            &ObjectId,
            &mut MeshMaterial3d<StandardMaterial>,
            Option<&OriginalMaterial>,
        ),
        Without<Ground>,
    >,
) {
    if !settings.random && !settings.is_changed() {
        return;
    }
    if settings.random && palette.is_empty() {
        for i in 0..128 {
            palette.push(materials.add(StandardMaterial {
                base_color: Color::hsl(
                    i as f32 * 360. / 128.,
                    0.40 + (i % 3) as f32 * 0.07,
                    0.62 + (i % 5) as f32 * 0.035,
                ),
                perceptual_roughness: 0.87,
                reflectance: 0.25,
                ..default()
            }));
        }
    }
    for (entity, id, mut material, original) in &mut objects {
        if !settings.random {
            if let Some(saved) = original {
                if palette.contains(&material.0) {
                    material.0 = saved.0.clone();
                }
                commands.entity(entity).remove::<OriginalMaterial>();
            }
            continue;
        }
        if !settings.is_changed() && !material.is_changed() && original.is_some() {
            continue;
        }
        let color = &palette[swatch(*id, settings.seed)];
        if material.0 == *color {
            continue;
        }
        if original.is_none() || !palette.contains(&material.0) {
            commands
                .entity(entity)
                .insert(OriginalMaterial(material.0.clone()));
        }
        material.0 = color.clone();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn viewport_overrides_survive_rebuild_and_restore_sources() {
        let mut app = App::new();
        app.init_resource::<Assets<StandardMaterial>>()
            .init_resource::<DisplaySettings>()
            .add_systems(Update, (apply_shadows, apply_colors));
        let source = app
            .world_mut()
            .resource_mut::<Assets<StandardMaterial>>()
            .add(StandardMaterial::default());
        let [a, b, ground] = [1, 2, 3].map(|i| {
            app.world_mut()
                .spawn((ObjectId(i), MeshMaterial3d(source.clone())))
                .id()
        });
        app.world_mut().entity_mut(ground).insert(Ground);
        let sun = app.world_mut().spawn(DirectionalLight::default()).id();
        let read = |app: &App, e| {
            app.world()
                .get::<MeshMaterial3d<StandardMaterial>>(e)
                .unwrap()
                .0
                .clone()
        };
        app.update();
        assert!(
            app.world()
                .get::<DirectionalLight>(sun)
                .unwrap()
                .shadow_maps_enabled
        );
        app.insert_resource(DisplaySettings {
            random: true,
            shadows: false,
            seed: 0,
        });
        app.update();
        assert!(
            !app.world()
                .get::<DirectionalLight>(sun)
                .unwrap()
                .shadow_maps_enabled
        );
        let color = read(&app, a);
        assert_ne!(color, read(&app, b));
        assert_eq!(read(&app, ground), source);
        assert_eq!(app.world().get::<OriginalMaterial>(a).unwrap().0, source);
        app.world_mut()
            .entity_mut(a)
            .insert(MeshMaterial3d(source.clone()));
        app.update();
        assert_eq!(read(&app, a), color);
        app.world_mut().resource_mut::<DisplaySettings>().seed = 1;
        app.update();
        assert_ne!(read(&app, a), color);
        app.insert_resource(DisplaySettings::default());
        app.update();
        assert_eq!(read(&app, a), source);
        assert_eq!(read(&app, b), source);
        assert!(app.world().get::<OriginalMaterial>(a).is_none());
        assert!(
            app.world()
                .get::<DirectionalLight>(sun)
                .unwrap()
                .shadow_maps_enabled
        );
    }
}
