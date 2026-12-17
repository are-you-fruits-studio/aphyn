#include "aphyn/frame_bindings.wgsl"
#include "aphyn/standard_material_bindings.wgsl"

struct VertexOutput {
    @builtin(position) position_clip: vec4<f32>,
    @location(0) color: vec4<f32>,
    @location(1) uv: vec2<f32>,
};

@vertex
fn vs_main(vertex: VertexAttributes, instance_raw: InstanceRawAttributes) -> VertexOutput {
    let instance = map_instance_data(instance_raw);
    var out: VertexOutput;

    let position_world = vec4<f32>(instance.local_to_world * vec4<f32>(vertex.position, 1.0), 1.0);

    out.position_clip = global_data.matrix_window_to_clip * position_world;
    out.color = vertex.color * material_data.color;
    out.uv = vertex.uv;

    return out;
}

fn srgb_to_linear3(c: vec3<f32>) -> vec3<f32> {
    let low = c / 12.92;
    let high = pow((c + 0.055) / 1.055, vec3<f32>(2.4));
    return select(high, low, c <= vec3<f32>(0.04045));
}

// fully saturated, full value sRGB color of a hue in 0..1
fn hue_srgb(hue: f32) -> vec3<f32> {
    let k = (vec3<f32>(5.0, 3.0, 1.0) + fract(hue) * 6.0) % 6.0;
    return 1.0 - clamp(min(k, 4.0 - k), vec3<f32>(0.0), vec3<f32>(1.0));
}

// uv.y is 0 at the top edge of the picker images
@fragment
fn fs_main(in: VertexOutput) -> @location(0) vec4<f32> {
#ifdef PICKER_SV
    // the hue comes in the red channel; saturation grows to the right, value to the top
    let srgb = mix(vec3<f32>(1.0), hue_srgb(in.color.x), in.uv.x) * (1.0 - in.uv.y);
    return vec4<f32>(srgb_to_linear3(srgb), 1.0);
#endif
#ifdef PICKER_HUE
    // hue 0 at the top
    return vec4<f32>(srgb_to_linear3(hue_srgb(in.uv.y)), 1.0);
#endif
#ifdef PICKER_ALPHA
    // the linear color comes in rgb; alpha grows to the right, over a checkerboard
    let cell = vec2<i32>(floor(in.position_clip.xy / 4.0));
    let is_light = ((cell.x + cell.y) & 1) == 0;
    let checker = srgb_to_linear3(vec3<f32>(select(0.55, 0.8, is_light)));
    return vec4<f32>(mix(checker, in.color.xyz, in.uv.x), 1.0);
#endif
}
