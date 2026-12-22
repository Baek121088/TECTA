// Composite a neutral, blurred backdrop behind the workspace.
import bevy_core_pipeline::fullscreen_vertex_shader::FullscreenVertexOutput;

const MAX_GLASS_PANELS: u32 = 24u;

struct GlassPanel {
    // Physical pixel bounds: (min_x, min_y, max_x, max_y).
    bounds: vec4<f32>,
    // x = corner_radius_px, y = kind (0 capsule, 1 sheet, 2 pill),
    // z = scale_factor (pixels per logical point), w = unused.
    params: vec4<f32>,
};

struct GlassUniform {
    // xy = physical resolution, zw = 1.0 / resolution.
    resolution: vec4<f32>,
    // x = panel_count, y = pixels_per_point, zw = unused.
    info: vec4<f32>,
    panels: array<GlassPanel, 24>,
};

@group(0) @binding(0) var src_texture: texture_2d<f32>;
@group(0) @binding(1) var blur_texture: texture_2d<f32>;
@group(0) @binding(2) var linear_sampler: sampler;
@group(0) @binding(3) var<uniform> glass: GlassUniform;

fn sd_rounded_box(p: vec2<f32>, half_size: vec2<f32>, radius: f32) -> f32 {
    let r = min(radius, min(half_size.x, half_size.y));
    let q = abs(p) - half_size + vec2<f32>(r);
    return min(max(q.x, q.y), 0.0) + length(max(q, vec2<f32>(0.0))) - r;
}

@fragment
fn fragment(in: FullscreenVertexOutput) -> @location(0) vec4<f32> {
    let px = in.uv * glass.resolution.xy;
    let count = min(u32(glass.info.x + 0.5), MAX_GLASS_PANELS);
    var color = textureSampleLevel(src_texture, linear_sampler, in.uv, 0.0).rgb;
    for (var i: u32 = 0u; i < count; i = i + 1u) {
        let panel = glass.panels[i];
        let lo = panel.bounds.xy;
        let hi = panel.bounds.zw;
        if any(px < lo - vec2<f32>(1.0)) || any(px > hi + vec2<f32>(1.0)) {
            continue;
        }
        let half_size = (hi - lo) * 0.5;
        let d = sd_rounded_box(px - lo - half_size, half_size, panel.params.x);
        let coverage = 1.0 - smoothstep(-0.75, 0.75, d);
        if coverage <= 0.0 {
            continue;
        }

        // Sample at the original position so straight viewport lines stay straight.
        // Bound contrast over bright scenes, especially under small inspector text.
        let blurred = textureSampleLevel(blur_texture, linear_sampler, in.uv, 0.0).rgb;
        let luma = max(dot(blurred, vec3<f32>(0.2126, 0.7152, 0.0722)), 0.0);
        let strength = select(0.20, 0.14, panel.params.y == 1.0);
        let tone = 0.016 + strength * luma / (1.0 + 4.0 * luma);
        let border = smoothstep(-panel.params.z - 0.75, -panel.params.z + 0.75, d);
        let surface = vec3<f32>(tone + 0.026 * border);
        color = mix(color, surface, coverage);
    }
    return vec4<f32>(color, 1.0);
}
