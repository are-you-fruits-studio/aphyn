// one level of the hierarchical depth: the nearest (smallest) linear view depth of the texels each texel covers
@group(0) @binding(0) var source: texture_2d<f32>;
@group(0) @binding(1) var destination: texture_storage_2d<r32float, write>;

@compute @workgroup_size(8, 8, 1)
fn cs_main(@builtin(global_invocation_id) id: vec3<u32>) {
    let destination_size = textureDimensions(destination);

    if (any(id.xy >= destination_size)) {
        return;
    }

    let source_size = textureDimensions(source);
    let base = id.xy * 2u;
    // an odd source's last row or column folds into the last destination texel
    let extent = select(vec2<u32>(2u), vec2<u32>(3u), (id.xy == destination_size - 1u) & ((source_size & vec2<u32>(1u)) == vec2<u32>(1u)));

    var depth = 3.0e38;

    for (var y = 0u; y < extent.y; y++) {
        for (var x = 0u; x < extent.x; x++) {
            depth = min(depth, textureLoad(source, min(base + vec2<u32>(x, y), source_size - 1u), 0).x);
        }
    }

    textureStore(destination, id.xy, vec4<f32>(depth, 0.0, 0.0, 0.0));
}
