#include "aphyn/frame_bindings.wgsl"
#include "aphyn/standard_material_bindings.wgsl"
#include "aphyn/ssr_march.wgsl"

// the trace pass's result at this pixel: the trace texels weighted bilinearly and by how close their depth is to the pixel's
fn ssr_resolve_trace(position_world: vec3<f32>, pixel: vec2<f32>) -> vec3<f32> {
    let size = vec2<i32>(textureDimensions(ssr_trace_texture));
    let position = pixel * vec2<f32>(size) / global_data.target_size - 0.5;
    let base = vec2<i32>(floor(position));
    let fraction = position - floor(position);
    let depth = (global_data.matrix_world_to_view * vec4<f32>(position_world, 1.0)).z;

    var uv_sum = vec2<f32>(0.0);
    var confidence_sum = 0.0;
    var weight_sum = 0.0;

    for (var i = 0; i < 4; i++) {
        let offset = vec2<i32>(i & 1, i >> 1u);
        let texel = clamp(base + offset, vec2<i32>(0), size - 1);
        let bilinear = select(1.0 - fraction.x, fraction.x, offset.x == 1) * select(1.0 - fraction.y, fraction.y, offset.y == 1);
        let weight = bilinear / (1e-3 + abs(textureLoad(ssr_depth, texel, 0).x - depth));
        let trace = textureLoad(ssr_trace_texture, texel, 0).xyz;

        uv_sum += trace.xy * trace.z * weight;
        confidence_sum += trace.z * weight;
        weight_sum += weight;
    }

    if (confidence_sum <= 0.0) {
        return vec3<f32>(0.0);
    }

    return vec3<f32>(uv_sum / confidence_sum, confidence_sum / max(weight_sum, 1e-6));
}

// rgb: the reflected color, a: how much of it replaces the environment's specular radiance
fn ssr_trace(position_world: vec3<f32>, normal_world: vec3<f32>, view_dir: vec3<f32>, roughness: f32, pixel: vec2<f32>) -> vec4<f32> {
    if (ssr_data.is_enabled == 0u || material_data.reflections <= 0.0 || roughness >= ssr_data.max_roughness) {
        return vec4<f32>(0.0);
    }

#ifdef TRANSPARENT
    // transparents draw after the history was captured this frame
    let hit = ssr_trace_hit(position_world, normal_world, view_dir, pixel, global_data.matrix_world_to_clip);
#else
    if (ssr_data.has_history == 0u) {
        return vec4<f32>(0.0);
    }

    var hit: vec3<f32>;

    if (ssr_debug(SSR_DEBUG_HALF_TRACE)) {
        hit = ssr_resolve_trace(position_world, pixel);
    } else {
        hit = ssr_trace_hit(position_world, normal_world, view_dir, pixel, ssr_data.matrix_world_to_clip_previous);
    }
#endif

    if (hit.z <= 0.0) {
        return vec4<f32>(0.0);
    }

    let roughness_fade = 1.0 - smoothstep(ssr_data.max_roughness * 0.7, ssr_data.max_roughness, roughness);
    let max_lod = f32(textureNumLevels(ssr_history) - 1u);
    var color = vec3<f32>(1.0, 0.0, 1.0);

    if (!ssr_debug(SSR_DEBUG_NO_HISTORY_SAMPLE)) {
        color = textureSampleLevel(ssr_history, ssr_sampler, hit.xy, roughness * max_lod).xyz;
    }

    return vec4<f32>(color, saturate(hit.z * roughness_fade * material_data.reflections));
}
