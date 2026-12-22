//! Half-resolution Gaussian backdrop blur for workspace panels.
//! Composite over the tonemapped camera before egui draws controls and text.

use bevy::asset::{embedded_asset, load_embedded_asset};
use bevy::core_pipeline::{
    FullscreenShader,
    schedule::{Core3d, Core3dSystems},
    upscaling::upscaling,
};
use bevy::prelude::*;
use bevy::render::{
    GpuResourceAppExt, Render, RenderApp, RenderStartup, RenderSystems,
    extract_component::{ExtractComponent, ExtractComponentPlugin},
    extract_resource::{ExtractResource, ExtractResourcePlugin},
    render_resource::{
        AddressMode, BindGroupEntries, BindGroupLayoutDescriptor, BindGroupLayoutEntries,
        CachedRenderPipelineId, ColorTargetState, ColorWrites, Extent3d, FilterMode, FragmentState,
        LoadOp, MipmapFilterMode, Operations, PipelineCache, RenderPassColorAttachment,
        RenderPassDescriptor, RenderPipelineDescriptor, Sampler, SamplerBindingType,
        SamplerDescriptor, ShaderStages, ShaderType, SpecializedRenderPipeline,
        SpecializedRenderPipelines, StoreOp, TextureDescriptor, TextureDimension, TextureFormat,
        TextureSampleType, TextureUsages, UniformBuffer,
        binding_types::{sampler, texture_2d, uniform_buffer},
    },
    renderer::{RenderContext, RenderDevice, RenderQueue, ViewQuery},
    texture::{CachedTexture, TextureCache},
    view::{ExtractedView, ViewTarget},
};
use bevy::shader::Shader;
use bevy_egui::egui;

pub const MAX_GLASS_PANELS: usize = 24;
const BLUR_FORMAT: TextureFormat = TextureFormat::Rgba16Float;

/// Visual weight of a Liquid Glass surface.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GlassKind {
    /// Floating toolbars, docks and contextual pills.
    Capsule,
    /// Large reading/editing sheets such as the Inspector or floating windows.
    Sheet,
    /// Compact HUD pills and floating numeric readouts.
    Pill,
}

impl GlassKind {
    fn as_f32(self) -> f32 {
        match self {
            Self::Capsule => 0.0,
            Self::Sheet => 1.0,
            Self::Pill => 2.0,
        }
    }
}

/// One floating Liquid Glass region in physical window pixels.
#[derive(Clone, Copy, Debug)]
pub struct GlassPanel {
    pub min: Vec2,
    pub max: Vec2,
    pub radius: f32,
    pub kind: GlassKind,
    pub scale_factor: f32,
}

/// Collected Liquid Glass panels for the current frame.
#[derive(Resource, Default, Clone, Debug, ExtractResource)]
#[extract_app(RenderApp)]
pub struct GlassSurfaces {
    pub panels: Vec<GlassPanel>,
    pub scale_factor: f32,
}

impl GlassSurfaces {
    pub fn clear(&mut self) {
        self.panels.clear();
    }

    /// Physical coordinates from the press event. Cursor readouts follow the
    /// pointer and must never block it.
    pub fn over_panel(&self, position: Vec2) -> bool {
        self.panels.iter().any(|panel| {
            panel.kind != GlassKind::Pill
                && position.cmpge(panel.min).all()
                && position.cmplt(panel.max).all()
        })
    }

    /// Registers a logical egui rectangle for Liquid Glass rendering.
    pub fn push_logical(&mut self, rect: egui::Rect, radius: f32, kind: GlassKind, ppp: f32) {
        if self.panels.len() >= MAX_GLASS_PANELS || !rect.is_positive() {
            return;
        }
        let ppp = ppp.max(1.0);
        self.scale_factor = ppp;
        self.panels.push(GlassPanel {
            min: Vec2::new(rect.min.x * ppp, rect.min.y * ppp),
            max: Vec2::new(rect.max.x * ppp, rect.max.y * ppp),
            radius: radius * ppp,
            kind,
            scale_factor: ppp,
        });
    }
}

/// Marks the 3D camera whose output receives Liquid Glass compositing.
#[derive(Component, Clone, Copy, Default, ExtractComponent)]
#[extract_app(RenderApp)]
pub struct LiquidGlassTarget;

pub struct GlassPlugin;

impl Plugin for GlassPlugin {
    fn build(&self, app: &mut App) {
        embedded_asset!(app, "glass_blur.wesl");
        embedded_asset!(app, "glass.wesl");

        app.init_resource::<GlassSurfaces>().add_plugins((
            ExtractResourcePlugin::<GlassSurfaces>::default(),
            ExtractComponentPlugin::<LiquidGlassTarget>::default(),
        ));

        let Some(render_app) = app.get_sub_app_mut(RenderApp) else {
            return;
        };

        render_app
            .init_gpu_resource::<SpecializedRenderPipelines<GlassBlurPipeline>>()
            .init_gpu_resource::<SpecializedRenderPipelines<GlassCompositePipeline>>()
            .init_gpu_resource::<GlassUniformBuffers>()
            .add_systems(RenderStartup, init_glass_pipelines)
            .add_systems(
                Render,
                (
                    prepare_glass_pipelines.in_set(RenderSystems::Prepare),
                    prepare_glass_resources.in_set(RenderSystems::PrepareResources),
                ),
            )
            .add_systems(
                Core3d,
                render_liquid_glass
                    .after(Core3dSystems::PostProcess)
                    .before(upscaling),
            );
    }
}

#[derive(ShaderType, Clone, Copy, Default)]
struct BlurUniform {
    step_uv: Vec4,
}

#[derive(ShaderType, Clone, Copy, Default)]
struct GlassPanelGpu {
    bounds: Vec4,
    params: Vec4,
}

#[derive(ShaderType, Clone, Copy)]
struct GlassCompositeUniform {
    resolution: Vec4,
    info: Vec4,
    panels: [GlassPanelGpu; MAX_GLASS_PANELS],
}

impl Default for GlassCompositeUniform {
    fn default() -> Self {
        Self {
            resolution: Vec4::ZERO,
            info: Vec4::ZERO,
            panels: [GlassPanelGpu::default(); MAX_GLASS_PANELS],
        }
    }
}

#[derive(Resource, Default)]
struct GlassUniformBuffers {
    blur_h: UniformBuffer<BlurUniform>,
    blur_v: UniformBuffer<BlurUniform>,
    composite: UniformBuffer<GlassCompositeUniform>,
}

#[derive(Resource)]
struct GlassBlurPipeline {
    layout: BindGroupLayoutDescriptor,
    sampler: Sampler,
    fullscreen: FullscreenShader,
    shader: Handle<Shader>,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct GlassPipelineKey {
    target_format: TextureFormat,
}

impl SpecializedRenderPipeline for GlassBlurPipeline {
    type Key = GlassPipelineKey;

    fn specialize(&self, key: Self::Key) -> RenderPipelineDescriptor {
        RenderPipelineDescriptor {
            label: Some("liquid_glass_blur".into()),
            layout: vec![self.layout.clone()],
            vertex: self.fullscreen.to_vertex_state(),
            fragment: Some(FragmentState {
                shader: self.shader.clone(),
                targets: vec![Some(ColorTargetState {
                    format: key.target_format,
                    blend: None,
                    write_mask: ColorWrites::ALL,
                })],
                ..default()
            }),
            ..default()
        }
    }
}

#[derive(Resource)]
struct GlassCompositePipeline {
    layout: BindGroupLayoutDescriptor,
    sampler: Sampler,
    fullscreen: FullscreenShader,
    shader: Handle<Shader>,
}

impl SpecializedRenderPipeline for GlassCompositePipeline {
    type Key = GlassPipelineKey;

    fn specialize(&self, key: Self::Key) -> RenderPipelineDescriptor {
        RenderPipelineDescriptor {
            label: Some("liquid_glass_composite".into()),
            layout: vec![self.layout.clone()],
            vertex: self.fullscreen.to_vertex_state(),
            fragment: Some(FragmentState {
                shader: self.shader.clone(),
                targets: vec![Some(ColorTargetState {
                    format: key.target_format,
                    blend: None,
                    write_mask: ColorWrites::ALL,
                })],
                ..default()
            }),
            ..default()
        }
    }
}

#[derive(Component)]
struct ViewGlassPipelines {
    blur: CachedRenderPipelineId,
    composite: CachedRenderPipelineId,
}

#[derive(Component)]
struct ViewGlassTextures {
    half_a: CachedTexture,
    half_b: CachedTexture,
}

fn init_glass_pipelines(
    mut commands: Commands,
    render_device: Res<RenderDevice>,
    fullscreen: Res<FullscreenShader>,
    asset_server: Res<AssetServer>,
) {
    let sampler_desc = SamplerDescriptor {
        label: Some("liquid_glass_sampler"),
        address_mode_u: AddressMode::ClampToEdge,
        address_mode_v: AddressMode::ClampToEdge,
        address_mode_w: AddressMode::ClampToEdge,
        mag_filter: FilterMode::Linear,
        min_filter: FilterMode::Linear,
        mipmap_filter: MipmapFilterMode::Linear,
        ..default()
    };

    let blur_layout = BindGroupLayoutDescriptor::new(
        "liquid_glass_blur_layout",
        &BindGroupLayoutEntries::sequential(
            ShaderStages::FRAGMENT,
            (
                texture_2d(TextureSampleType::Float { filterable: true }),
                sampler(SamplerBindingType::Filtering),
                uniform_buffer::<BlurUniform>(false),
            ),
        ),
    );

    let composite_layout = BindGroupLayoutDescriptor::new(
        "liquid_glass_composite_layout",
        &BindGroupLayoutEntries::sequential(
            ShaderStages::FRAGMENT,
            (
                texture_2d(TextureSampleType::Float { filterable: true }),
                texture_2d(TextureSampleType::Float { filterable: true }),
                sampler(SamplerBindingType::Filtering),
                uniform_buffer::<GlassCompositeUniform>(false),
            ),
        ),
    );

    commands.insert_resource(GlassBlurPipeline {
        layout: blur_layout,
        sampler: render_device.create_sampler(&sampler_desc),
        fullscreen: fullscreen.clone(),
        shader: load_embedded_asset!(asset_server.as_ref(), "glass_blur.wesl"),
    });

    commands.insert_resource(GlassCompositePipeline {
        layout: composite_layout,
        sampler: render_device.create_sampler(&sampler_desc),
        fullscreen: fullscreen.clone(),
        shader: load_embedded_asset!(asset_server.as_ref(), "glass.wesl"),
    });
}

fn prepare_glass_pipelines(
    mut commands: Commands,
    pipeline_cache: Res<PipelineCache>,
    mut blur_pipelines: ResMut<SpecializedRenderPipelines<GlassBlurPipeline>>,
    mut composite_pipelines: ResMut<SpecializedRenderPipelines<GlassCompositePipeline>>,
    blur_pipeline: Res<GlassBlurPipeline>,
    composite_pipeline: Res<GlassCompositePipeline>,
    views: Query<(Entity, &ExtractedView), With<LiquidGlassTarget>>,
) {
    for (entity, view) in &views {
        let blur = blur_pipelines.specialize(
            &pipeline_cache,
            &blur_pipeline,
            GlassPipelineKey {
                target_format: BLUR_FORMAT,
            },
        );
        let composite = composite_pipelines.specialize(
            &pipeline_cache,
            &composite_pipeline,
            GlassPipelineKey {
                target_format: view.target_format,
            },
        );
        commands
            .entity(entity)
            .insert(ViewGlassPipelines { blur, composite });
    }
}

#[allow(clippy::too_many_arguments)]
fn prepare_glass_resources(
    mut commands: Commands,
    surfaces: Res<GlassSurfaces>,
    render_device: Res<RenderDevice>,
    render_queue: Res<RenderQueue>,
    mut texture_cache: ResMut<TextureCache>,
    mut uniforms: ResMut<GlassUniformBuffers>,
    views: Query<(Entity, &ExtractedView), With<LiquidGlassTarget>>,
) {
    if surfaces.panels.is_empty() {
        return;
    }

    for (entity, view) in &views {
        let full_w = view.viewport.z.max(1);
        let full_h = view.viewport.w.max(1);
        let half_w = (full_w / 2).max(1);
        let half_h = (full_h / 2).max(1);

        let desc = TextureDescriptor {
            label: Some("liquid_glass_half_blur"),
            size: Extent3d {
                width: half_w,
                height: half_h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: TextureDimension::D2,
            format: BLUR_FORMAT,
            usage: TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        };
        let half_a = texture_cache.get(&render_device, desc.clone());
        let half_b = texture_cache.get(&render_device, desc);
        commands
            .entity(entity)
            .insert(ViewGlassTextures { half_a, half_b });

        let ppp = surfaces.scale_factor.max(1.0);
        // Step scaled by display DPI so frost blur stays velvety across 1x–2x screens.
        let blur_step = 2.0 * ppp;
        uniforms.blur_h.set(BlurUniform {
            step_uv: Vec4::new(blur_step / full_w as f32, 0.0, 0.0, 0.0),
        });
        uniforms.blur_v.set(BlurUniform {
            step_uv: Vec4::new(0.0, blur_step / full_h as f32, 0.0, 0.0),
        });

        let mut composite = GlassCompositeUniform {
            resolution: Vec4::new(
                full_w as f32,
                full_h as f32,
                1.0 / full_w as f32,
                1.0 / full_h as f32,
            ),
            info: Vec4::new(surfaces.panels.len() as f32, ppp, 0.0, 0.0),
            panels: [GlassPanelGpu::default(); MAX_GLASS_PANELS],
        };
        for (slot, panel) in composite.panels.iter_mut().zip(&surfaces.panels) {
            *slot = GlassPanelGpu {
                bounds: Vec4::new(panel.min.x, panel.min.y, panel.max.x, panel.max.y),
                params: Vec4::new(panel.radius, panel.kind.as_f32(), panel.scale_factor, 0.0),
            };
        }
        uniforms.composite.set(composite);

        uniforms.blur_h.write_buffer(&render_device, &render_queue);
        uniforms.blur_v.write_buffer(&render_device, &render_queue);
        uniforms
            .composite
            .write_buffer(&render_device, &render_queue);
    }
}

#[allow(clippy::too_many_arguments)]
fn render_liquid_glass(
    view: ViewQuery<
        (&ViewTarget, &ViewGlassPipelines, &ViewGlassTextures),
        With<LiquidGlassTarget>,
    >,
    surfaces: Res<GlassSurfaces>,
    pipeline_cache: Res<PipelineCache>,
    blur_pipeline_res: Res<GlassBlurPipeline>,
    composite_pipeline_res: Res<GlassCompositePipeline>,
    uniforms: Res<GlassUniformBuffers>,
    mut ctx: RenderContext,
) {
    if surfaces.panels.is_empty() {
        return;
    }

    let (view_target, pipelines, textures) = view.into_inner();
    let (Some(blur_pipeline), Some(composite_pipeline)) = (
        pipeline_cache.get_render_pipeline(pipelines.blur),
        pipeline_cache.get_render_pipeline(pipelines.composite),
    ) else {
        return;
    };
    let (Some(blur_h_binding), Some(blur_v_binding), Some(composite_binding)) = (
        uniforms.blur_h.binding(),
        uniforms.blur_v.binding(),
        uniforms.composite.binding(),
    ) else {
        return;
    };

    let post_process = view_target.post_process_write();
    let blur_layout = pipeline_cache.get_bind_group_layout(&blur_pipeline_res.layout);
    let composite_layout = pipeline_cache.get_bind_group_layout(&composite_pipeline_res.layout);

    // Pass 1: horizontal Gaussian blur (full-res source -> half_a).
    let bg_h = ctx.render_device().create_bind_group(
        Some("liquid_glass_blur_h_bg"),
        &blur_layout,
        &BindGroupEntries::sequential((
            post_process.source,
            &blur_pipeline_res.sampler,
            blur_h_binding,
        )),
    );
    {
        let mut pass = ctx.begin_tracked_render_pass(RenderPassDescriptor {
            label: Some("liquid_glass_blur_h"),
            color_attachments: &[Some(RenderPassColorAttachment {
                view: &textures.half_a.default_view,
                depth_slice: None,
                resolve_target: None,
                ops: Operations {
                    load: LoadOp::Clear(default()),
                    store: StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_render_pipeline(blur_pipeline);
        pass.set_bind_group(0, &bg_h, &[]);
        pass.draw(0..3, 0..1);
    }

    // Pass 2: vertical Gaussian blur (half_a -> half_b).
    let bg_v = ctx.render_device().create_bind_group(
        Some("liquid_glass_blur_v_bg"),
        &blur_layout,
        &BindGroupEntries::sequential((
            &textures.half_a.default_view,
            &blur_pipeline_res.sampler,
            blur_v_binding,
        )),
    );
    {
        let mut pass = ctx.begin_tracked_render_pass(RenderPassDescriptor {
            label: Some("liquid_glass_blur_v"),
            color_attachments: &[Some(RenderPassColorAttachment {
                view: &textures.half_b.default_view,
                depth_slice: None,
                resolve_target: None,
                ops: Operations {
                    load: LoadOp::Clear(default()),
                    store: StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_render_pipeline(blur_pipeline);
        pass.set_bind_group(0, &bg_v, &[]);
        pass.draw(0..3, 0..1);
    }

    // Pass 3: full-res Liquid Glass composite (source + half_b -> destination).
    let bg_comp = ctx.render_device().create_bind_group(
        Some("liquid_glass_composite_bg"),
        &composite_layout,
        &BindGroupEntries::sequential((
            post_process.source,
            &textures.half_b.default_view,
            &composite_pipeline_res.sampler,
            composite_binding,
        )),
    );
    {
        let mut pass = ctx.begin_tracked_render_pass(RenderPassDescriptor {
            label: Some("liquid_glass_composite"),
            color_attachments: &[Some(RenderPassColorAttachment {
                view: post_process.destination,
                depth_slice: None,
                resolve_target: None,
                ops: Operations::default(),
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_render_pipeline(composite_pipeline);
        pass.set_bind_group(0, &bg_comp, &[]);
        pass.draw(0..3, 0..1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn panel_hits_use_physical_pixels_and_ignore_readouts() {
        let mut glass = GlassSurfaces::default();
        let rect = egui::Rect::from_min_max(egui::pos2(14., 70.), egui::pos2(64., 400.));
        glass.push_logical(rect, 12., GlassKind::Pill, 2.);
        assert!(!glass.over_panel(Vec2::new(60., 160.)));
        glass.push_logical(rect, 12., GlassKind::Capsule, 2.);
        assert!(glass.over_panel(Vec2::new(60., 160.)));
        assert!(!glass.over_panel(Vec2::new(30., 80.)));
        assert!(!glass.over_panel(Vec2::new(128., 160.)));
        glass.clear();
        assert!(!glass.over_panel(Vec2::new(60., 160.)));
    }
}
