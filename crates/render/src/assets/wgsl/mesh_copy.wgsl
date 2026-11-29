// a `StandardVertex` is 16 tightly packed 32-bit words
const MESH_VERTEX_WORDS: u32 = 16u;
const MESH_COPY_WORKGROUP_SIZE: u32 = 64u;
const MESH_COPY_NO_REQUEST: u32 = 0xffffffffu;

struct MeshCopyRequest {
    src_vertex: u32,
    dst_vertex: u32,
    vertex_count: u32,
    src_index: u32,
    dst_index: u32,
    index_count: u32,
    base_vertex: u32,
    // batch copies: the instance index (`MESH_COPY_NO_REQUEST` for none); defrag: source flags
    extra: u32,
    // batch copies: the mesh arena page of the sources
    src_page: u32,
}

struct MeshCopyParams {
    count: u32,
    vertex_base: u32,
    index_base: u32,
    mode: u32,
}

@group(0) @binding(0) var<uniform> params: MeshCopyParams;
@group(0) @binding(1) var<storage, read> requests: array<MeshCopyRequest>;

fn mesh_copy_invocation(workgroup_id: vec3u, workgroup_count: vec3u, local_index: u32) -> u32 {
    return (workgroup_id.y * workgroup_count.x + workgroup_id.x) * MESH_COPY_WORKGROUP_SIZE + local_index;
}

// requests are sorted by `dst_vertex` and by `dst_index`, with disjoint destination ranges
fn find_vertex_request(dst: u32) -> u32 {
    var low = 0u;
    var high = params.count;

    while low < high {
        let middle = (low + high) / 2u;
        let request = requests[middle];

        if dst < request.dst_vertex {
            high = middle;
        } else if dst >= request.dst_vertex + request.vertex_count {
            low = middle + 1u;
        } else {
            return middle;
        }
    }

    return MESH_COPY_NO_REQUEST;
}

fn find_index_request(dst: u32) -> u32 {
    var low = 0u;
    var high = params.count;

    while low < high {
        let middle = (low + high) / 2u;
        let request = requests[middle];

        if dst < request.dst_index {
            high = middle;
        } else if dst >= request.dst_index + request.index_count {
            low = middle + 1u;
        } else {
            return middle;
        }
    }

    return MESH_COPY_NO_REQUEST;
}
