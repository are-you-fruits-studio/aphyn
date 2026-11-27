#include "aphyn/mesh_copy.wgsl"

// a `StandardInstance` is a 4x3 column matrix, 12 tightly packed floats
const INSTANCE_WORDS: u32 = 12u;

// one vertex and index buffer per mesh arena page (`MESH_ARENA_PAGES`)
@group(0) @binding(2) var<storage, read> mesh_vertices_0: array<u32>;
@group(0) @binding(3) var<storage, read> mesh_indices_0: array<u32>;
@group(0) @binding(4) var<storage, read> mesh_vertices_1: array<u32>;
@group(0) @binding(5) var<storage, read> mesh_indices_1: array<u32>;
@group(0) @binding(6) var<storage, read> instances: array<f32>;
@group(0) @binding(7) var<storage, read_write> batch_vertices: array<u32>;
@group(0) @binding(8) var<storage, read_write> batch_indices: array<u32>;

fn read_mesh_vertex_word(page: u32, word: u32) -> u32 {
    if page == 0u {
        return mesh_vertices_0[word];
    }
    return mesh_vertices_1[word];
}

fn read_mesh_index(page: u32, index: u32) -> u32 {
    if page == 0u {
        return mesh_indices_0[index];
    }
    return mesh_indices_1[index];
}

fn read_vec3(page: u32, words: u32) -> vec3f {
    return vec3f(
        bitcast<f32>(read_mesh_vertex_word(page, words)),
        bitcast<f32>(read_mesh_vertex_word(page, words + 1u)),
        bitcast<f32>(read_mesh_vertex_word(page, words + 2u)),
    );
}

fn write_vec3(words: u32, value: vec3f) {
    batch_vertices[words] = bitcast<u32>(value.x);
    batch_vertices[words + 1u] = bitcast<u32>(value.y);
    batch_vertices[words + 2u] = bitcast<u32>(value.z);
}

fn instance_column(instance: u32, column: u32) -> vec3f {
    let words = instance * INSTANCE_WORDS + column * 3u;
    return vec3f(instances[words], instances[words + 1u], instances[words + 2u]);
}

@compute @workgroup_size(64)
fn cs_main(
    @builtin(workgroup_id) workgroup_id: vec3u,
    @builtin(num_workgroups) workgroup_count: vec3u,
    @builtin(local_invocation_index) local_index: u32,
) {
    let invocation = mesh_copy_invocation(workgroup_id, workgroup_count, local_index);

    let dst_vertex = params.vertex_base + invocation;
    let vertex_request = find_vertex_request(dst_vertex);
    if vertex_request != MESH_COPY_NO_REQUEST {
        let request = requests[vertex_request];
        let page = request.src_page;
        let src = (request.src_vertex + dst_vertex - request.dst_vertex) * MESH_VERTEX_WORDS;
        let dst = dst_vertex * MESH_VERTEX_WORDS;

        for (var word = 0u; word < MESH_VERTEX_WORDS; word++) {
            batch_vertices[dst + word] = read_mesh_vertex_word(page, src + word);
        }

        if request.extra != MESH_COPY_NO_REQUEST {
            let c0 = instance_column(request.extra, 0u);
            let c1 = instance_column(request.extra, 1u);
            let c2 = instance_column(request.extra, 2u);
            let c3 = instance_column(request.extra, 3u);

            // position 0..3, normal 3..6, tangent 6..10 (w is the handedness)
            let position = read_vec3(page, src);
            let normal = read_vec3(page, src + 3u);
            let tangent = read_vec3(page, src + 6u);

            write_vec3(dst, c0 * position.x + c1 * position.y + c2 * position.z + c3);
            write_vec3(dst + 3u, c0 * normal.x + c1 * normal.y + c2 * normal.z);
            write_vec3(dst + 6u, c0 * tangent.x + c1 * tangent.y + c2 * tangent.z);
        }
    }

    let dst_index = params.index_base + invocation;
    let index_request = find_index_request(dst_index);
    if index_request != MESH_COPY_NO_REQUEST {
        let request = requests[index_request];
        let src = request.src_index + dst_index - request.dst_index;
        batch_indices[dst_index] = read_mesh_index(request.src_page, src) + request.base_vertex;
    }
}
