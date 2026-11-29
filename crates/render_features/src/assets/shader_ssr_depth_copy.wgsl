struct SsrDepthCopyUniform {
    clip_to_view: mat4x4<f32>,
    source_size: vec2<f32>,
    // 0: full resolution, 1: half (the nearest of each 2x2 block)
    scale_shift: u32,
    _padding: u32,
}

@group(0) @binding(0) var depth_texture: texture_depth_2d;
@group(0) @binding(1) var<uniform> copy_data: SsrDepthCopyUniform;
@group(0) @binding(2) var linear_depth: texture_storage_2d<r32float, write>;

// pixels nothing was drawn to: so far away that no ray is ever behind them
const SSR_DEPTH_EMPTY: f32 = 3.0e38;

@compute @workgroup_size(8, 8, 1)
fn cs_main(@builtin(global_invocation_id) id: vec3<u32>) {
    if (any(id.xy >= textureDimensions(linear_depth))) {
        return;
    }

    let source_max = vec2<i32>(copy_data.source_size) - 1;
    let base = vec2<i32>(id.xy) << vec2<u32>(copy_data.scale_shift);
    var depth = textureLoad(depth_texture, min(base, source_max), 0);

    if (copy_data.scale_shift != 0u) {
        // reversed depth: the largest value is the nearest
        depth = max(depth, textureLoad(depth_texture, min(base + vec2<i32>(1, 0), source_max), 0));
        depth = max(depth, textureLoad(depth_texture, min(base + vec2<i32>(0, 1), source_max), 0));
        depth = max(depth, textureLoad(depth_texture, min(base + vec2<i32>(1, 1), source_max), 0));
    }

    var view_depth = SSR_DEPTH_EMPTY;

    if (depth > 0.0) {
        let uv = ((vec2<f32>(id.xy) + 0.5) * f32(1u << copy_data.scale_shift)) / copy_data.source_size;
        let view = copy_data.clip_to_view * vec4<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, depth, 1.0);
        view_depth = view.z / view.w;
    }

    textureStore(linear_depth, id.xy, vec4<f32>(view_depth, 0.0, 0.0, 0.0));
}
