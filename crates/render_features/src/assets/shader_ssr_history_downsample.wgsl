#include "aphyn/fullscreen.wgsl"

@group(0) @binding(0) var source: texture_2d<f32>;
@group(0) @binding(1) var source_sampler: sampler;

@vertex
fn vs_main(@builtin(vertex_index) vertex_index: u32) -> @builtin(position) vec4<f32> {
    return vec4f(fullscreen_triangle_position(vertex_index), 0.0, 1.0);
}

// a bilinear sample at the center of each 2x2 source block is their average
@fragment
fn fs_main(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
    let uv = position.xy * 2.0 / vec2<f32>(textureDimensions(source));

    return textureSampleLevel(source, source_sampler, uv, 0.0);
}
