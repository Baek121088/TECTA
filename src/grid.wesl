// Adaptive construction grid.
//
// Line spacing is chosen per pixel from screen-space derivatives, so cells
// never get denser than MIN_CELL_PX regardless of distance or zoom. Spacing
// steps by powers of ten (1 cm, 10 cm, 1 m, 10 m, ...); each level fades into
// the next instead of popping. All units are meters.

import bevy_pbr::render::forward_io::VertexOutput;
import bevy_pbr::render::mesh_view_bindings::view;

const BASE_SPACING: f32 = 0.01;
const MIN_CELL_PX: f32 = 20.0;

const MINOR_WIDTH_PX: f32 = 1.0;
const MAJOR_WIDTH_PX: f32 = 1.5;
const AXIS_WIDTH_PX: f32 = 2.0;

const MINOR_COLOR: vec4<f32> = vec4(0.75, 0.75, 0.75, 0.11);
const MAJOR_COLOR: vec4<f32> = vec4(0.84, 0.84, 0.84, 0.30);
const X_AXIS_COLOR: vec3<f32> = vec3(0.96, 0.96, 0.96);
const Y_AXIS_COLOR: vec3<f32> = vec3(0.80, 0.80, 0.80);
const Z_AXIS_COLOR: vec3<f32> = vec3(0.64, 0.64, 0.64);

struct GridOutput {
    @location(0) color: vec4<f32>,
    @builtin(frag_depth) depth: f32,
};

// Coverage of lines spaced `spacing` apart, `width_px` pixels wide, per axis.
fn line_coverage(coord: vec2<f32>, spacing: f32, px: vec2<f32>, width_px: f32) -> vec2<f32> {
    let dist = abs(fract(coord / spacing + 0.5) - 0.5) * spacing / px;
    return saturate(vec2(width_px * 0.5 + 0.5) - dist);
}

fn max2(v: vec2<f32>) -> f32 {
    return max(v.x, v.y);
}

@fragment
fn fragment(in: VertexOutput) -> GridOutput {
    let world = in.world_position.xyz;
    let n = abs(normalize(in.world_normal));

    // Plane coordinates and the axis colors of the lines along each of them.
    // `u_color` is the line running along u (where v = 0), and vice versa.
    var coord: vec2<f32>;
    var u_color: vec3<f32>;
    var v_color: vec3<f32>;
    if n.y >= n.x && n.y >= n.z {
        coord = world.xz;
        u_color = X_AXIS_COLOR;
        v_color = Z_AXIS_COLOR;
    } else if n.z >= n.x {
        coord = world.xy;
        u_color = X_AXIS_COLOR;
        v_color = Y_AXIS_COLOR;
    } else {
        coord = world.zy;
        u_color = Z_AXIS_COLOR;
        v_color = Y_AXIS_COLOR;
    }

    // Meters per pixel along each plane axis.
    let px = max(fwidth(coord), vec2(1e-6));

    // Level of detail: minor spacing is the smallest power-of-ten step whose
    // cells are at least MIN_CELL_PX wide; `blend` crossfades to the next.
    let lod = max(log2(max2(px) * MIN_CELL_PX / BASE_SPACING) / log2(10.0), 0.0);
    let blend = fract(lod);
    let minor_spacing = BASE_SPACING * pow(10.0, floor(lod));
    let major_spacing = minor_spacing * 10.0;
    let next_spacing = major_spacing * 10.0;

    let minor = max2(line_coverage(coord, minor_spacing, px, MINOR_WIDTH_PX)) * (1.0 - blend);
    // Major lines of this level become the minor lines of the next one.
    let major = max2(line_coverage(coord, major_spacing, px, mix(MAJOR_WIDTH_PX, MINOR_WIDTH_PX, blend)));
    let next = max2(line_coverage(coord, next_spacing, px, MAJOR_WIDTH_PX));
    let axis = saturate(vec2(AXIS_WIDTH_PX * 0.5 + 0.5) - abs(coord.yx) / px.yx);

    let major_color = mix(MAJOR_COLOR, MINOR_COLOR, blend);
    var color = MINOR_COLOR * minor;
    color = mix(color, major_color, major * major_color.a);
    color = mix(color, MAJOR_COLOR, next * MAJOR_COLOR.a);
    color = vec4(color.rgb / max(color.a, 1e-4), color.a);

    // Axis lines are drawn on top of everything else.
    let axis_alpha = max2(axis);
    if axis_alpha > 0.0 {
        let axis_color = select(v_color, u_color, axis.x >= axis.y);
        color = vec4(mix(color.rgb, axis_color, axis_alpha), max(color.a, axis_alpha * 0.9));
    }

    // Fade with distance and at grazing angles in perspective views.
    // Orthographic views look straight at the grid and need no fading.
    let orthographic = view.clip_from_view[3][3] == 1.0;
    var fade = 1.0;
    if !orthographic {
        let to_camera = view.world_position - world;
        let height = abs(dot(to_camera, n));
        let fade_end = clamp(height * 25.0, 15.0, 1500.0);
        let distance_fade = 1.0 - smoothstep(fade_end * 0.25, fade_end, length(to_camera));
        let angle_fade = smoothstep(0.02, 0.2, height / max(length(to_camera), 1e-4));
        fade = distance_fade * angle_fade;
    }

    // Quieter in the cinematic look, which shades in high range.
    var strength = 0.15;
    @if(TONEMAP_IN_SHADER) {
        strength = 1.0;
    }

    var out: GridOutput;
    out.color = vec4(color.rgb, color.a * fade * strength);
    // Pull the grid slightly toward the camera (reverse-Z: larger is nearer)
    // so it never z-fights coplanar surfaces such as the ground.
    if orthographic {
        out.depth = in.position.z + 2e-6;
    } else {
        out.depth = in.position.z * 1.0002;
    }
    return out;
}
