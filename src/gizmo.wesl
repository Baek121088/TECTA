// Apple Spatial / Liquid-Glass 3D Transform Gizmo shader.
//
// Draws sculpted anodized/frosted 3D handles always on top of the scene via
// reverse-Z depth remapping while preserving true self-occlusion between
// handles, front-hemisphere focus for rotation rings and Fresnel glass rims.

import bevy_pbr::render::forward_io::VertexOutput;
import bevy_pbr::render::mesh_view_bindings::view;

struct GizmoUniform {
    base_color: vec4<f32>,
    // xyz = gizmo pivot in world space, w = gizmo world radius.
    pivot: vec4<f32>,
    // x = state (-1 dimmed, 0 idle, 1 hovered, 2 active),
    // y = style (0 solid satin, 1 crystal orb, 2 glass plane, 3 rotate ring),
    // z = base opacity,
    // w = depth priority offset in [0.0, 0.0004].
    params: vec4<f32>,
};

@group(constants::MATERIAL_BIND_GROUP) @binding(0) var<uniform> material: GizmoUniform;

struct GizmoOutput {
    @location(0) color: vec4<f32>,
    @builtin(frag_depth) depth: f32,
};

@fragment
fn fragment(in: VertexOutput) -> GizmoOutput {
    let orthographic = view.clip_from_view[3][3] == 1.0;
    let cam_right = normalize(view.world_from_view[0].xyz);
    let cam_up = normalize(view.world_from_view[1].xyz);
    let cam_back = normalize(view.world_from_view[2].xyz);
    let view_dir = select(
        normalize(view.world_position - in.world_position.xyz),
        cam_back,
        orthographic,
    );

    var n = normalize(in.world_normal);
    if dot(n, view_dir) < 0.0 {
        n = -n;
    }

    let state = material.params.x;
    let style = i32(material.params.y + 0.5);
    let base_alpha = material.params.z;
    let depth_offset = material.params.w;

    // Camera-anchored studio key + rim lighting so handles always read cleanly.
    let key_dir = normalize(-cam_right * 0.42 + cam_up * 0.74 + view_dir * 0.52);
    let fill_dir = normalize(cam_right * 0.60 - cam_up * 0.35 + view_dir * 0.70);
    let half_vec = normalize(key_dir + view_dir);

    let ndotv = clamp(dot(n, view_dir), 0.0, 1.0);
    let fresnel = pow(1.0 - ndotv, 2.5);
    let wrap_diffuse = 0.56 + 0.44 * max(dot(n, key_dir), 0.0) + 0.14 * max(dot(n, fill_dir), 0.0);
    let spec = pow(max(dot(n, half_vec), 0.0), select(34.0, 68.0, style == 1));

    var base = material.base_color.rgb;
    var alpha = base_alpha;
    var rgb = base;

    if style == 0 {
        // Machined satin shaft / cone / beveled cube with crisp Fresnel rim.
        rgb = base * wrap_diffuse + vec3<f32>(1.0) * (spec * 0.42) + mix(base, vec3<f32>(1.0), 0.65) * (fresnel * 0.34);
    } else if style == 1 {
        // Frosted Liquid-Crystal orb (center handle or subtle trackball backdrop).
        let crystal = mix(base * 0.55, vec3<f32>(0.98, 0.98, 0.98), 0.45 + 0.55 * fresnel);
        rgb = crystal * (0.72 + 0.28 * wrap_diffuse) + vec3<f32>(1.0) * (spec * 0.85 + fresnel * 0.45);
        alpha = clamp(base_alpha + fresnel * (1.0 - base_alpha) * 0.72, 0.0, 0.96);
    } else if style == 2 {
        // Translucent frosted glass plane tab.
        let glass = mix(base, vec3<f32>(0.98, 0.98, 0.98), 0.24 + 0.42 * fresnel);
        rgb = glass * (0.85 + 0.15 * wrap_diffuse) + vec3<f32>(1.0) * (spec * 0.35 + fresnel * 0.28);
        alpha = clamp(base_alpha + fresnel * 0.18, 0.0, 0.88);
    } else {
        // Sculpted 3D rotation torus ring with front-hemisphere clarity.
        let radial = normalize(in.world_position.xyz - material.pivot.xyz);
        let hemi = dot(radial, view_dir);
        let front = smoothstep(-0.18, 0.14, hemi);
        rgb = base * (0.62 + 0.48 * wrap_diffuse)
            + vec3<f32>(1.0) * (spec * 0.48)
            + mix(base, vec3<f32>(1.0), 0.70) * (fresnel * 0.38);
        alpha = base_alpha * mix(0.14, 1.0, front);
    }

    // Hover / active / dimmed state modulation.
    if state > 1.5 {
        // Dragging: luminous crystalline highlight while keeping axis hue clear.
        rgb = mix(rgb * 1.24, vec3<f32>(1.0, 1.0, 1.0), 0.24 + fresnel * 0.22);
        alpha = clamp(alpha * 1.25, 0.0, 1.0);
    } else if state > 0.5 {
        // Hovered: bright tactile lift.
        rgb = mix(rgb * 1.18, vec3<f32>(1.0), 0.16 + fresnel * 0.18);
        alpha = clamp(alpha * 1.18, 0.0, 1.0);
    } else if state < -0.5 {
        // Dimmed while another handle is actively dragged.
        let luma = dot(rgb, vec3<f32>(0.2126, 0.7152, 0.0722));
        rgb = mix(rgb, vec3<f32>(luma), 0.45) * 0.72;
        alpha *= 0.24;
    }

    var out: GizmoOutput;
    out.color = vec4<f32>(rgb, alpha);
    // Reverse-Z depth remapping: always wins over 3D scene while preserving
    // true self-occlusion among the gizmo's own handles.
    out.depth = 0.9980 + clamp(in.position.z, 0.0, 1.0) * 0.0014 + depth_offset;
    return out;
}
