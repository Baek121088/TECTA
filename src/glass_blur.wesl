// Separable 15-tap Gaussian blur pass for the Liquid Glass backdrop.

import bevy_core_pipeline::fullscreen_vertex_shader::FullscreenVertexOutput;

struct BlurParams {
    // xy = blur step in UV units along the active axis, zw = unused.
    step_uv: vec4<f32>,
};

@group(0) @binding(0) var src_texture: texture_2d<f32>;
@group(0) @binding(1) var src_sampler: sampler;
@group(0) @binding(2) var<uniform> params: BlurParams;

// Normalized 15-tap Gaussian weights (monotonically decaying, sum = 1.0).
const WEIGHTS: array<f32, 8> = array<f32, 8>(
    0.1230,
    0.1170,
    0.1015,
    0.0805,
    0.0585,
    0.0388,
    0.0235,
    0.0187,
);

@fragment
fn fragment(in: FullscreenVertexOutput) -> @location(0) vec4<f32> {
    let dir = params.step_uv.xy;
    var accum = textureSample(src_texture, src_sampler, in.uv).rgb * WEIGHTS[0];
    for (var i: i32 = 1; i < 8; i = i + 1) {
        let offset = dir * f32(i);
        let a = textureSample(src_texture, src_sampler, clamp(in.uv + offset, vec2(0.001), vec2(0.999))).rgb;
        let b = textureSample(src_texture, src_sampler, clamp(in.uv - offset, vec2(0.001), vec2(0.999))).rgb;
        accum += (a + b) * WEIGHTS[i];
    }
    return vec4<f32>(accum, 1.0);
}
