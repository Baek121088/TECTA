//! What a click would make, shown before it: the real shape, translucent.
//! Every tool shows its preview here, so all of them look and behave alike.
//!
//! A tool calls [`Ghosts::show`] on each frame its preview should be there;
//! the frame it stops, the preview goes. Previews are only drawn: they have
//! no [`crate::scene::ObjectId`], so nothing can pick, save, export or undo
//! them.

use std::collections::HashMap;
use std::fmt::Debug;
use std::hash::{Hash, Hasher};

use bevy::asset::{AssetPath, embedded_asset, embedded_path};
use bevy::camera::visibility::VisibilitySystems;
use bevy::ecs::system::SystemParam;
use bevy::light::{NotShadowCaster, NotShadowReceiver};
use bevy::mesh::MeshVertexBufferLayoutRef;
use bevy::pbr::{MaterialPipeline, MaterialPipelineKey, MaterialPlugin};
use bevy::prelude::*;
use bevy::render::render_resource::{
    AsBindGroup, ColorWrites, RenderPipelineDescriptor, ShaderType, SpecializedMeshPipelineError,
};
use bevy::shader::ShaderRef;
use bevy_egui::egui::{Color32, vec2};
use bevy_egui::{EguiContexts, EguiPrimaryContextPass};

use crate::glass::GlassSurfaces;
use crate::look::Capture;

pub struct GhostPlugin;

/// Puts this frame's previews on stage; whatever shows one comes before.
#[derive(SystemSet, Clone, Debug, PartialEq, Eq, Hash)]
pub struct GhostStage;

impl Plugin for GhostPlugin {
    fn build(&self, app: &mut App) {
        embedded_asset!(app, "ghost.wesl");
        app.add_plugins(MaterialPlugin::<GhostMaterial>::default())
            .init_resource::<Ghosts>()
            .init_resource::<Stage>()
            .insert_gizmo_config(
                GhostGizmos,
                GizmoConfig {
                    line: GizmoLineConfig {
                        width: 1.6,
                        ..default()
                    },
                    depth_bias: -0.002,
                    ..default()
                },
            )
            .add_systems(
                PostUpdate,
                (stage, draw_edges)
                    .chain()
                    .in_set(GhostStage)
                    .after(TransformSystems::Propagate)
                    .before(VisibilitySystems::CalculateBounds),
            )
            .add_systems(
                EguiPrimaryContextPass,
                note.after(crate::workspace::WorkspacePass),
            );
    }
}

/// How the thing previewed fits where it is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Fit {
    /// It can go here.
    #[default]
    Ready,
    /// It can, and it meets something exactly.
    Snapped,
    /// It can, but runs into something.
    Overlaps,
    /// A click would not place it.
    Blocked,
}

impl Fit {
    pub const ALL: [Self; 4] = [Self::Ready, Self::Snapped, Self::Overlaps, Self::Blocked];

    /// Linear tint.
    fn tint(self) -> LinearRgba {
        match self {
            Self::Ready => Color::srgb(0.36, 0.64, 1.0),
            Self::Snapped => Color::srgb(0.36, 0.86, 0.52),
            Self::Overlaps => Color::srgb(1.0, 0.72, 0.26),
            Self::Blocked => Color::srgb(1.0, 0.34, 0.28),
        }
        .to_linear()
    }

    /// The same for text and icons over the viewport.
    pub fn ink(self) -> Color32 {
        match self {
            Self::Ready => Color32::from_rgb(150, 196, 255),
            Self::Snapped => Color32::from_rgb(140, 230, 168),
            Self::Overlaps => Color32::from_rgb(255, 200, 110),
            Self::Blocked => Color32::from_rgb(255, 130, 118),
        }
    }

    /// A sign beside the words, so the colours are never all there is.
    pub fn sign(self) -> &'static str {
        match self {
            Self::Ready => "+",
            Self::Snapped => "=",
            Self::Overlaps => "!",
            Self::Blocked => "×",
        }
    }
}

/// The meshes an object is drawn with, its parts' among them.
#[derive(SystemParam)]
pub struct Drawn<'w, 's> {
    children: Query<'w, 's, &'static Children>,
    meshes: Query<'w, 's, (&'static Mesh3d, &'static GlobalTransform)>,
}

impl Drawn<'_, '_> {
    /// The meshes of `root` and all below it, where they are in the world.
    pub fn under(&self, root: Entity) -> Vec<(Handle<Mesh>, GlobalTransform)> {
        std::iter::once(root)
            .chain(self.children.iter_descendants(root))
            .filter_map(|e| self.meshes.get(e).ok())
            .map(|(mesh, at)| (mesh.0.clone(), *at))
            .collect()
    }
}

/// How visible a preview is when looked at straight on.
const OPACITY: f32 = 0.55;
/// Time a preview takes to fade into what a click made, in seconds.
const SETTLE: f32 = 0.22;
/// Shapes one tool shows at most, so a long array stays quick.
pub const MAX_SHAPES: usize = 400;
/// Edge lines drawn at most in a frame.
const MAX_EDGES: usize = 30_000;

/// A shape to show, in the world.
#[derive(Clone, Debug)]
pub enum Piece {
    /// A mesh something else owns: an asset's, an object's.
    Shared(Handle<Mesh>, Transform),
    /// The mesh made by the tool, one per place in its list.
    Made(Transform),
}

#[derive(Default)]
struct Show {
    shapes: Vec<Piece>,
    fit: Fit,
    wanted: bool,
    settle: bool,
    /// What the made mesh was made from.
    key: u64,
    fresh: Option<Mesh>,
    made: Option<Handle<Mesh>>,
}

/// A piece of a preview.
#[derive(Component)]
pub(crate) struct Preview;

#[derive(Resource, Default)]
pub struct Ghosts {
    tools: HashMap<&'static str, Show>,
    /// A line by the pointer, from tools without words of their own there.
    note: Option<(Fit, String)>,
}

/// Identifies what a mesh is made from by its debug text.
fn key_of(from: &impl Debug) -> u64 {
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    format!("{from:?}").hash(&mut hash);
    hash.finish()
}

impl Ghosts {
    /// Shows `shapes` this frame.
    pub fn show(&mut self, tool: &'static str, fit: Fit, shapes: Vec<Piece>) {
        let show = self.tools.entry(tool).or_default();
        show.shapes = shapes;
        show.shapes.truncate(MAX_SHAPES);
        show.fit = fit;
        show.wanted = true;
    }

    /// Shows one mesh this frame. It is made again only when `from` changes.
    pub fn show_made(
        &mut self,
        tool: &'static str,
        fit: Fit,
        from: &impl Debug,
        at: Transform,
        make: impl FnOnce() -> Mesh,
    ) {
        let key = key_of(from);
        let show = self.tools.entry(tool).or_default();
        if show.key != key || (show.made.is_none() && show.fresh.is_none()) {
            show.key = key;
            show.fresh = Some(make());
        }
        self.show(tool, fit, vec![Piece::Made(at)]);
    }

    /// The click was made: the preview fades into the thing itself.
    pub fn settle(&mut self, tool: &'static str) {
        if let Some(show) = self.tools.get_mut(tool) {
            show.settle = true;
        }
    }

    /// Words by the pointer this frame.
    pub fn say(&mut self, fit: Fit, words: impl Into<String>) {
        self.note = Some((fit, words.into()));
    }

    #[cfg(test)]
    pub fn shown(&self, tool: &str) -> Option<(Fit, usize)> {
        let show = self.tools.get(tool).filter(|s| s.wanted)?;
        Some((show.fit, show.shapes.len()))
    }

    /// Starts a new frame, as the stage does.
    #[cfg(test)]
    pub fn forget(&mut self) {
        self.tools.values_mut().for_each(|s| s.wanted = false);
        self.note = None;
    }
}

#[derive(ShaderType, Clone, Copy, Debug)]
struct GhostUniform {
    color: LinearRgba,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct GhostKey {
    /// Lays down the depth of the nearest surface and no colour, so only
    /// that surface shows.
    depth_only: bool,
}

#[derive(Asset, TypePath, AsBindGroup, Clone)]
#[bind_group_data(GhostKey)]
struct GhostMaterial {
    #[uniform(0)]
    uniform: GhostUniform,
    depth_only: bool,
}

impl From<&GhostMaterial> for GhostKey {
    fn from(m: &GhostMaterial) -> Self {
        Self {
            depth_only: m.depth_only,
        }
    }
}

impl Material for GhostMaterial {
    fn fragment_shader() -> ShaderRef {
        ShaderRef::Path(
            AssetPath::from_path_buf(embedded_path!("ghost.wesl")).with_source("embedded"),
        )
    }

    fn alpha_mode(&self) -> AlphaMode {
        AlphaMode::Blend
    }

    fn depth_bias(&self) -> f32 {
        // Over the glass and grid behind it, the depth layer first.
        if self.depth_only { 1.0e4 } else { 2.0e4 }
    }

    fn enable_prepass() -> bool {
        false
    }

    fn enable_shadows() -> bool {
        false
    }

    fn specialize(
        _: &MaterialPipeline,
        descriptor: &mut RenderPipelineDescriptor,
        _: &MeshVertexBufferLayoutRef,
        key: MaterialPipelineKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        descriptor.primitive.cull_mode = None;
        if key.bind_group_data.depth_only {
            if let Some(depth) = &mut descriptor.depth_stencil {
                depth.depth_write_enabled = Some(true);
            }
            for target in descriptor
                .fragment
                .iter_mut()
                .flat_map(|f| f.targets.iter_mut().flatten())
            {
                target.write_mask = ColorWrites::empty();
            }
        }
        Ok(())
    }
}

#[derive(Default, Reflect, GizmoConfigGroup)]
struct GhostGizmos;

/// A shape on stage: its depth layer and its colour.
struct Actor {
    entities: [Entity; 2],
    mesh: Handle<Mesh>,
    at: Transform,
    fit: Fit,
}

/// A preview fading out.
struct Leaving {
    actors: Vec<Actor>,
    material: Handle<GhostMaterial>,
    left: f32,
}

#[derive(Resource, Default)]
struct Stage {
    actors: HashMap<&'static str, Vec<Actor>>,
    leaving: Vec<Leaving>,
    paints: Option<[Handle<GhostMaterial>; 4]>,
    depth: Option<Handle<GhostMaterial>>,
}

fn paint(tint: LinearRgba, opacity: f32) -> GhostMaterial {
    GhostMaterial {
        uniform: GhostUniform {
            color: tint.with_alpha(opacity),
        },
        depth_only: false,
    }
}

#[allow(clippy::too_many_arguments)]
fn stage(
    mut commands: Commands,
    mut ghosts: ResMut<Ghosts>,
    mut stage: ResMut<Stage>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<GhostMaterial>>,
    capture: Option<Res<Capture>>,
    time: Res<Time>,
) {
    let stage = &mut *stage;
    // Nothing changes while there is nothing to show.
    if ghosts.tools.values().all(|s| !s.wanted)
        && stage.actors.is_empty()
        && stage.leaving.is_empty()
    {
        return;
    }
    let paints = stage
        .paints
        .get_or_insert_with(|| Fit::ALL.map(|fit| materials.add(paint(fit.tint(), OPACITY))))
        .clone();
    let depth = stage
        .depth
        .get_or_insert_with(|| {
            materials.add(GhostMaterial {
                uniform: GhostUniform {
                    color: LinearRgba::NONE,
                },
                depth_only: true,
            })
        })
        .clone();
    let hiding = capture.is_some_and(|c| c.hiding());
    for (tool, show) in &mut ghosts.tools {
        if let Some(mesh) = show.fresh.take() {
            show.made = Some(meshes.add(mesh));
        }
        let wanted = std::mem::take(&mut show.wanted) && !hiding;
        let settle = std::mem::take(&mut show.settle);
        if settle && let Some(actors) = stage.actors.remove(tool) {
            let tint = actors.first().map_or(Fit::Ready, |a| a.fit).tint();
            let material = materials.add(paint(tint, OPACITY));
            for actor in &actors {
                commands
                    .entity(actor.entities[1])
                    .try_insert(MeshMaterial3d(material.clone()));
            }
            stage.leaving.push(Leaving {
                actors,
                material,
                left: SETTLE,
            });
        }
        if !wanted {
            for actor in stage.actors.remove(tool).into_iter().flatten() {
                for e in actor.entities {
                    commands.entity(e).try_despawn();
                }
            }
            continue;
        }
        let actors = stage.actors.entry(tool).or_default();
        let mut shapes = Vec::with_capacity(show.shapes.len());
        for shape in &show.shapes {
            match shape {
                Piece::Shared(mesh, at) => shapes.push((mesh.clone(), *at)),
                Piece::Made(at) => shapes.extend(show.made.clone().map(|m| (m, *at))),
            }
        }
        for actor in actors.drain(shapes.len().min(actors.len())..) {
            for e in actor.entities {
                commands.entity(e).try_despawn();
            }
        }
        let colour = &paints[Fit::ALL.iter().position(|f| *f == show.fit).unwrap_or(0)];
        for (i, (mesh, at)) in shapes.into_iter().enumerate() {
            if let Some(actor) = actors.get_mut(i) {
                for e in actor.entities {
                    if actor.mesh != mesh {
                        commands
                            .entity(e)
                            .remove::<bevy::camera::primitives::Aabb>()
                            .try_insert(Mesh3d(mesh.clone()));
                    }
                    if actor.at != at {
                        commands
                            .entity(e)
                            .try_insert((at, GlobalTransform::from(at)));
                    }
                }
                if actor.fit != show.fit {
                    commands
                        .entity(actor.entities[1])
                        .try_insert(MeshMaterial3d(colour.clone()));
                }
                (actor.mesh, actor.at, actor.fit) = (mesh, at, show.fit);
            } else {
                let entities = [&depth, colour].map(|material| {
                    commands
                        .spawn((
                            Name::new("Preview"),
                            Preview,
                            Mesh3d(mesh.clone()),
                            MeshMaterial3d(material.clone()),
                            at,
                            GlobalTransform::from(at),
                            NotShadowCaster,
                            NotShadowReceiver,
                        ))
                        .id()
                });
                actors.push(Actor {
                    entities,
                    mesh,
                    at,
                    fit: show.fit,
                });
            }
        }
    }
    let step = time.delta_secs();
    stage.leaving.retain_mut(|leaving| {
        leaving.left -= step;
        let share = (leaving.left / SETTLE).clamp(0.0, 1.0);
        if share <= 0.0 || hiding {
            for actor in &leaving.actors {
                for e in actor.entities {
                    commands.entity(e).try_despawn();
                }
            }
            materials.remove(&leaving.material);
            return false;
        }
        if let Some(mut m) = materials.get_mut(&leaving.material) {
            m.uniform.color.alpha = OPACITY * share * share;
        }
        true
    });
    if !stage.leaving.is_empty() {
        // The editor only draws when something happens: keep it going.
        commands.queue(|world: &mut World| {
            if let Some(mut redraw) =
                world.get_resource_mut::<Messages<bevy::window::RequestRedraw>>()
            {
                redraw.write(bevy::window::RequestRedraw);
            }
        });
    }
}

/// The crisp outline of every shape on stage.
fn draw_edges(
    stage: Res<Stage>,
    meshes: Res<Assets<Mesh>>,
    mut edges: ResMut<crate::selection::OutlineEdges>,
    mut gizmos: Gizmos<GhostGizmos>,
) {
    let mut left = MAX_EDGES;
    for actor in stage.actors.values().flatten() {
        let Some(lines) = edges.of(&actor.mesh, &meshes) else {
            continue;
        };
        if lines.len() > left {
            continue;
        }
        left -= lines.len();
        let color = actor.fit.tint().mix(&LinearRgba::WHITE, 0.55);
        for [a, b] in lines.iter() {
            gizmos.line(
                actor.at.transform_point(*a),
                actor.at.transform_point(*b),
                color,
            );
        }
    }
}

/// The line by the pointer.
fn note(
    mut ctx: EguiContexts,
    mut ghosts: ResMut<Ghosts>,
    mut glass: ResMut<GlassSurfaces>,
    capture: Res<Capture>,
) -> Result {
    if ghosts.note.is_none() {
        return Ok(());
    }
    let Some((fit, words)) = ghosts.note.take().filter(|_| !capture.hiding()) else {
        return Ok(());
    };
    let ctx = ctx.ctx_mut()?;
    if let Some(pointer) = ctx.input(|i| i.pointer.latest_pos()) {
        crate::workspace::chrome::sign_pill(
            ctx,
            &mut glass,
            "ghost_note",
            pointer + vec2(18.0, 14.0),
            fit,
            &words,
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app() -> App {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .init_resource::<Assets<Mesh>>()
            .init_resource::<Assets<GhostMaterial>>()
            .init_resource::<Ghosts>()
            .init_resource::<Stage>()
            .add_systems(PostUpdate, stage);
        app
    }

    fn cube() -> Mesh {
        Cuboid::default().into()
    }

    fn count(app: &mut App) -> usize {
        app.world_mut()
            .query::<&MeshMaterial3d<GhostMaterial>>()
            .iter(app.world())
            .count()
    }

    #[test]
    fn a_preview_lasts_as_long_as_it_is_asked_for() {
        let mut app = app();
        let show = |app: &mut App, size: f32, x: f32| {
            app.world_mut().resource_mut::<Ghosts>().show_made(
                "wall",
                Fit::Ready,
                &size,
                Transform::from_xyz(x, 0., 0.),
                cube,
            );
            app.update();
        };
        show(&mut app, 1.0, 0.0);
        // Its depth layer and its colour.
        assert_eq!(count(&mut app), 2);
        let first: Vec<_> = app
            .world_mut()
            .query::<(Entity, &Mesh3d)>()
            .iter(app.world())
            .map(|(e, m)| (e, m.id()))
            .collect();
        // Moving keeps the mesh and the entities.
        show(&mut app, 1.0, 2.0);
        for (e, mesh) in &first {
            assert_eq!(app.world().get::<Mesh3d>(*e).unwrap().id(), *mesh);
            assert_eq!(app.world().get::<Transform>(*e).unwrap().translation.x, 2.);
        }
        // Another size is another mesh.
        show(&mut app, 2.0, 2.0);
        assert!(
            first
                .iter()
                .all(|(e, mesh)| { app.world().get::<Mesh3d>(*e).unwrap().id() != *mesh })
        );
        app.update();
        assert_eq!(count(&mut app), 0);
    }

    #[test]
    fn placing_lets_the_preview_fade() {
        let mut app = app();
        let mut ghosts = app.world_mut().resource_mut::<Ghosts>();
        ghosts.show_made("wall", Fit::Snapped, &1, Transform::default(), cube);
        app.update();
        app.world_mut().resource_mut::<Ghosts>().settle("wall");
        app.update();
        assert_eq!(count(&mut app), 2);
        for _ in 0..200 {
            std::thread::sleep(std::time::Duration::from_millis(5));
            app.update();
            if count(&mut app) == 0 {
                return;
            }
        }
        panic!("the preview stayed");
    }

    #[test]
    fn a_long_array_is_cut_short() {
        let mut ghosts = Ghosts::default();
        let shape = Piece::Shared(default(), Transform::default());
        ghosts.show("array", Fit::Ready, vec![shape; 5000]);
        assert_eq!(ghosts.shown("array"), Some((Fit::Ready, MAX_SHAPES)));
    }
}
