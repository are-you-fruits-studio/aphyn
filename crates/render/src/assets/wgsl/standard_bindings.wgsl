#include "aphyn/ssr_bindings.wgsl"

@group(0) @binding(1) var<storage, read> lights: array<GenericLight>;
@group(0) @binding(2) var<storage, read> shadow_views: array<ShadowView>;
@group(0) @binding(3) var shadow_atlas: texture_depth_2d;
@group(0) @binding(4) var shadow_sampler: sampler_comparison;
@group(0) @binding(5) var<storage, read> cluster_grid: array<ClusterCell>;
@group(0) @binding(6) var<storage, read> cluster_light_indices: array<u32>;
@group(0) @binding(8) var ambient_occlusion: texture_2d<f32>;
@group(0) @binding(9) var environment: texture_2d<f32>;
@group(0) @binding(10) var environment_sampler: sampler;
@group(0) @binding(13) var ssr_history: texture_2d<f32>;
@group(0) @binding(14) var ssr_sampler: sampler;
@group(0) @binding(15) var ssr_trace_texture: texture_2d<f32>;
@group(0) @binding(16) var scene_depth: texture_depth_2d;

// reversed depth: 1 near, 0 far or nothing drawn
fn scene_depth_load(pixel: vec2<u32>) -> f32 {
    return textureLoad(scene_depth, min(pixel, textureDimensions(scene_depth) - 1u), 0);
}

fn view_depth_from_depth(pixel: vec2<f32>, depth: f32) -> f32 {
    let uv = pixel / global_data.target_size;
    let view = global_data.matrix_clip_to_view * vec4<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, depth, 1.0);

    return view.z / view.w;
}

fn scene_view_depth_load(pixel: vec2<u32>) -> f32 {
    return view_depth_from_depth(vec2<f32>(pixel) + 0.5, scene_depth_load(pixel));
}

@group(1) @binding(0) var<uniform> material_data: MaterialData;
@group(1) @binding(1) var color_texture: texture_2d<f32>;
@group(1) @binding(2) var color_sampler: sampler;
@group(1) @binding(3) var roughness_texture: texture_2d<f32>;
@group(1) @binding(4) var roughness_sampler: sampler;
@group(1) @binding(5) var metallic_texture: texture_2d<f32>;
@group(1) @binding(6) var metallic_sampler: sampler;
@group(1) @binding(7) var normal_texture: texture_2d<f32>;
@group(1) @binding(8) var normal_sampler: sampler;
@group(1) @binding(9) var emission_texture: texture_2d<f32>;
@group(1) @binding(10) var emission_sampler: sampler;
