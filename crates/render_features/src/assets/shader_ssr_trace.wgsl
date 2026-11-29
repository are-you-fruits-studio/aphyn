// global_data, scene_normals, ssr_data and ssr_depth at their standard bindings
#include "aphyn/ssr_march.wgsl"

@group(0) @binding(15) var trace_output: texture_storage_2d<rgba16float, write>;

fn inverse_3x3(m: mat3x3<f32>) -> mat3x3<f32> {
    let row_0 = cross(m[1], m[2]);
    let row_1 = cross(m[2], m[0]);
    let row_2 = cross(m[0], m[1]);

    return transpose(mat3x3<f32>(row_0, row_1, row_2)) * (1.0 / dot(m[0], row_0));
}

// traces the opaque pixels' reflections at the depth texture's resolution, with the prepass's vertex normals
@compute @workgroup_size(8, 8, 1)
fn cs_main(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(trace_output);

    if (any(id.xy >= size)) {
        return;
    }

    let view_depth = textureLoad(ssr_depth, id.xy, 0).x;

    if (ssr_data.has_history == 0u || view_depth >= SSR_DEPTH_EMPTY) {
        textureStore(trace_output, id.xy, vec4<f32>(0.0));
        return;
    }

    // the ndc depth whose view depth is `view_depth`, then the view position there
    let uv = (vec2<f32>(id.xy) + 0.5) / vec2<f32>(size);
    let ndc = vec2<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0);
    let rows = transpose(global_data.matrix_clip_to_view);
    let b = dot(rows[2].xy, ndc) + rows[2].w;
    let e = dot(rows[3].xy, ndc) + rows[3].w;
    let ndc_depth = (view_depth * e - b) / (rows[2].z - view_depth * rows[3].z);
    let view = global_data.matrix_clip_to_view * vec4<f32>(ndc, ndc_depth, 1.0);

    let world_to_view = global_data.matrix_world_to_view;
    let rotation = mat3x3<f32>(world_to_view[0].xyz, world_to_view[1].xyz, world_to_view[2].xyz);
    let position_world = inverse_3x3(rotation) * (view.xyz / view.w - world_to_view[3].xyz);

    let full_size = vec2<u32>(global_data.target_size);
    let full_pixel = min(vec2<u32>(uv * global_data.target_size), full_size - 1u);
    let normal_world = octahedral_decode(textureLoad(scene_normals, full_pixel, 0).xy);
    let view_dir = normalize(global_data.camera_position_world - position_world);

    let hit = ssr_trace_hit(position_world, normal_world, view_dir, vec2<f32>(full_pixel), ssr_data.matrix_world_to_clip_previous);

    textureStore(trace_output, id.xy, vec4<f32>(hit, 0.0));
}
