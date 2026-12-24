// The translucent preview of what a click would make.
//
// The whole shape is one even layer (its depth is laid down first), lit just
// enough to read its form, with a bright rim where it turns away.

import bevy_pbr::render::forward_io::VertexOutput;
import bevy_pbr::render::mesh_view_bindings::view;

struct GhostUniform {
    // rgb = tint, a = opacity facing the viewer.
    color: vec4<f32>,
};

@group(constants::MATERIAL_BIND_GROUP) @binding(0) var<uniform> material: GhostUniform;

@fragment
fn fragment(in: VertexOutput) -> @location(0) vec4<f32> {
    let orthographic = view.clip_from_view[3][3] == 1.0;
    let back = normalize(view.world_from_view[2].xyz);
    let to_eye = select(normalize(view.world_position - in.world_position.xyz), back, orthographic);
    var n = normalize(in.world_normal);
    if dot(n, to_eye) < 0.0 {
        n = -n;
    }
    let light = 0.62 + 0.38 * clamp(dot(n, normalize(vec3<f32>(0.35, 0.85, 0.4))), 0.0, 1.0);
    let rim = pow(1.0 - clamp(dot(n, to_eye), 0.0, 1.0), 3.0);
    let rgb = material.color.rgb * light + vec3<f32>(0.35) * rim;
    let alpha = clamp(material.color.a + 0.25 * rim * step(0.001, material.color.a), 0.0, 1.0);
    return vec4<f32>(rgb, alpha);
}
