// a `StandardVertex` is 16 tightly packed 32-bit words: position 0..3, normal 3..6, tangent 6..10 (w is the handedness)
const MESH_VERTEX_WORDS: u32 = 16u;
const SKINNING_WORKGROUP_SIZE: u32 = 64u;

struct SkinningHeader {
    vertex_count: u32,
    src_vertex_start: u32,
    joint_count: u32,
    padding: u32,
}

// the rows of an affine joint matrix
struct JointRows {
    r0: vec4f,
    r1: vec4f,
    r2: vec4f,
}

struct SkinningData {
    header: SkinningHeader,
    joints: array<JointRows>,
}

struct SkinVertex {
    joints: vec4u,
    weights: vec4f,
}

@group(0) @binding(0) var<storage, read> skinning: SkinningData;
@group(0) @binding(1) var<storage, read> src_vertices: array<u32>;
@group(0) @binding(2) var<storage, read> skin_vertices: array<SkinVertex>;
@group(0) @binding(3) var<storage, read_write> dst_vertices: array<u32>;

fn read_vec3(words: u32) -> vec3f {
    return vec3f(
        bitcast<f32>(src_vertices[words]),
        bitcast<f32>(src_vertices[words + 1u]),
        bitcast<f32>(src_vertices[words + 2u]),
    );
}

fn write_vec3(words: u32, value: vec3f) {
    dst_vertices[words] = bitcast<u32>(value.x);
    dst_vertices[words + 1u] = bitcast<u32>(value.y);
    dst_vertices[words + 2u] = bitcast<u32>(value.z);
}

fn normalized_or(value: vec3f, fallback: vec3f) -> vec3f {
    let length_sq = dot(value, value);
    if length_sq > 0.0 {
        return value * inverseSqrt(length_sq);
    }
    return fallback;
}

@compute @workgroup_size(64)
fn cs_main(
    @builtin(workgroup_id) workgroup_id: vec3u,
    @builtin(num_workgroups) workgroup_count: vec3u,
    @builtin(local_invocation_index) local_index: u32,
) {
    let vertex = (workgroup_id.y * workgroup_count.x + workgroup_id.x) * SKINNING_WORKGROUP_SIZE + local_index;
    let header = skinning.header;
    if vertex >= header.vertex_count || header.joint_count == 0u {
        return;
    }

    let skin = skin_vertices[vertex];
    var r0 = vec4f(0.0);
    var r1 = vec4f(0.0);
    var r2 = vec4f(0.0);
    for (var i = 0u; i < 4u; i++) {
        let joint = skinning.joints[min(skin.joints[i], header.joint_count - 1u)];
        let weight = skin.weights[i];
        r0 += joint.r0 * weight;
        r1 += joint.r1 * weight;
        r2 += joint.r2 * weight;
    }

    let src = (header.src_vertex_start + vertex) * MESH_VERTEX_WORDS;
    let dst = vertex * MESH_VERTEX_WORDS;
    for (var word = 0u; word < MESH_VERTEX_WORDS; word++) {
        dst_vertices[dst + word] = src_vertices[src + word];
    }

    let position = vec4f(read_vec3(src), 1.0);
    let normal = read_vec3(src + 3u);
    let tangent = read_vec3(src + 6u);
    let handedness = bitcast<f32>(src_vertices[src + 9u]);

    let c0 = vec3f(r0.x, r1.x, r2.x);
    let c1 = vec3f(r0.y, r1.y, r2.y);
    let c2 = vec3f(r0.z, r1.z, r2.z);
    let linear = mat3x3f(c0, c1, c2);

    // the cofactor matrix is the inverse transpose times the determinant, so it also handles non-uniform scale
    let determinant = dot(c0, cross(c1, c2));
    let side = select(1.0, -1.0, determinant < 0.0);
    let normal_matrix = mat3x3f(cross(c1, c2), cross(c2, c0), cross(c0, c1)) * side;

    write_vec3(dst, vec3f(dot(r0, position), dot(r1, position), dot(r2, position)));
    write_vec3(dst + 3u, normalized_or(normal_matrix * normal, normal));
    write_vec3(dst + 6u, normalized_or(linear * tangent, tangent));
    dst_vertices[dst + 9u] = bitcast<u32>(handedness * side);
}
