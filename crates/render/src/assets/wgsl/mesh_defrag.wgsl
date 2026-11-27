#include "aphyn/mesh_copy.wgsl"

// `params.mode`: 0 copies mesh -> temp, 1 copies temp (by the flags) or mesh -> mesh
const DEFRAG_VERTEX_FROM_TEMP: u32 = 1u;
const DEFRAG_INDEX_FROM_TEMP: u32 = 2u;

@group(0) @binding(2) var<storage, read_write> mesh_vertices: array<u32>;
@group(0) @binding(3) var<storage, read_write> mesh_indices: array<u32>;
@group(0) @binding(4) var<storage, read_write> temp_vertices: array<u32>;
@group(0) @binding(5) var<storage, read_write> temp_indices: array<u32>;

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
        let src = (request.src_vertex + dst_vertex - request.dst_vertex) * MESH_VERTEX_WORDS;
        let dst = dst_vertex * MESH_VERTEX_WORDS;

        for (var word = 0u; word < MESH_VERTEX_WORDS; word++) {
            if params.mode == 0u {
                temp_vertices[dst + word] = mesh_vertices[src + word];
            } else if (request.extra & DEFRAG_VERTEX_FROM_TEMP) != 0u {
                mesh_vertices[dst + word] = temp_vertices[src + word];
            } else {
                mesh_vertices[dst + word] = mesh_vertices[src + word];
            }
        }
    }

    let dst_index = params.index_base + invocation;
    let index_request = find_index_request(dst_index);
    if index_request != MESH_COPY_NO_REQUEST {
        let request = requests[index_request];
        let src = request.src_index + dst_index - request.dst_index;

        if params.mode == 0u {
            temp_indices[dst_index] = mesh_indices[src];
        } else if (request.extra & DEFRAG_INDEX_FROM_TEMP) != 0u {
            mesh_indices[dst_index] = temp_indices[src];
        } else {
            mesh_indices[dst_index] = mesh_indices[src];
        }
    }
}
