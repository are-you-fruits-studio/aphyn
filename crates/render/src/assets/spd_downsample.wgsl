@group(0) @binding(0) var src: texture_2d<f32>;

#ifdef SPD_RGBA8
@group(0) @binding(1) var dst_1: texture_storage_2d<rgba8unorm, write>;
@group(0) @binding(2) var dst_2: texture_storage_2d<rgba8unorm, write>;
@group(0) @binding(3) var dst_3: texture_storage_2d<rgba8unorm, write>;
@group(0) @binding(4) var dst_4: texture_storage_2d<rgba8unorm, write>;
#ifdef SPD_MIPS_6
@group(0) @binding(5) var dst_5: texture_storage_2d<rgba8unorm, write>;
@group(0) @binding(6) var dst_6: texture_storage_2d<rgba8unorm, write>;
#endif
#else
@group(0) @binding(1) var dst_1: texture_storage_2d<rgba16float, write>;
@group(0) @binding(2) var dst_2: texture_storage_2d<rgba16float, write>;
@group(0) @binding(3) var dst_3: texture_storage_2d<rgba16float, write>;
@group(0) @binding(4) var dst_4: texture_storage_2d<rgba16float, write>;
#ifdef SPD_MIPS_6
@group(0) @binding(5) var dst_5: texture_storage_2d<rgba16float, write>;
@group(0) @binding(6) var dst_6: texture_storage_2d<rgba16float, write>;
#endif
#endif

// the first levels are reduced in registers, the rest in shared memory
#ifdef SPD_MIPS_6
const SPD_MIPS: u32 = 6u;
const SPD_REGISTER_LEVELS: u32 = 3u;
#else
const SPD_MIPS: u32 = 4u;
const SPD_REGISTER_LEVELS: u32 = 1u;
#endif

const SPD_TILE: u32 = 1u << SPD_MIPS;
const SPD_SIDE: u32 = SPD_TILE >> SPD_REGISTER_LEVELS;
// 8x8; Nsight hangs on this shader with a 4 KB shared array (256 threads), 1 KB works
const SPD_THREADS: u32 = SPD_SIDE * SPD_SIDE;

var<workgroup> spd_shared: array<vec4<f32>, SPD_THREADS>;

struct SpdTexel {
    coord: vec2<u32>,
    value: vec4<f32>,
    is_active: bool,
}

fn spd_level_size(level: u32) -> vec2<u32> {
    return max(textureDimensions(src) >> vec2<u32>(level), vec2<u32>(1u));
}

fn spd_store_1(texel: SpdTexel) {
    if (texel.is_active && all(texel.coord < textureDimensions(dst_1))) {
        textureStore(dst_1, texel.coord, texel.value);
    }
}

fn spd_store_2(texel: SpdTexel) {
    if (texel.is_active && all(texel.coord < textureDimensions(dst_2))) {
        textureStore(dst_2, texel.coord, texel.value);
    }
}

fn spd_store_3(texel: SpdTexel) {
    if (texel.is_active && all(texel.coord < textureDimensions(dst_3))) {
        textureStore(dst_3, texel.coord, texel.value);
    }
}

fn spd_store_4(texel: SpdTexel) {
    if (texel.is_active && all(texel.coord < textureDimensions(dst_4))) {
        textureStore(dst_4, texel.coord, texel.value);
    }
}

#ifdef SPD_MIPS_6
fn spd_store_5(texel: SpdTexel) {
    if (texel.is_active && all(texel.coord < textureDimensions(dst_5))) {
        textureStore(dst_5, texel.coord, texel.value);
    }
}

fn spd_store_6(texel: SpdTexel) {
    if (texel.is_active && all(texel.coord < textureDimensions(dst_6))) {
        textureStore(dst_6, texel.coord, texel.value);
    }
}
#endif

fn spd_load_src(coord: vec2<u32>) -> vec4<f32> {
    return textureLoad(src, min(coord, spd_level_size(0u) - 1u), 0);
}

fn spd_reduce_src(coord: vec2<u32>) -> SpdTexel {
    let parent = coord * 2u;
    let value = 0.25 * (spd_load_src(parent) + spd_load_src(parent + vec2<u32>(1u, 0u)) + spd_load_src(parent + vec2<u32>(0u, 1u))
        + spd_load_src(parent + vec2<u32>(1u, 1u)));
    return SpdTexel(coord, value, true);
}

// offset to the second parent along each axis; it is 0 where the parent level is 1 texel wide along that axis
fn spd_quad_offset(parent: vec2<u32>, parent_size: vec2<u32>) -> vec2<u32> {
    return select(vec2<u32>(1u), vec2<u32>(0u), parent + 1u >= parent_size);
}

// `texel_00` is at `coord * 2` of a level of `parent_size`; returns the child at `coord`
fn spd_combine_quad(coord: vec2<u32>, parent_size: vec2<u32>, texel_00: SpdTexel, texel_10: SpdTexel, texel_01: SpdTexel, texel_11: SpdTexel) -> SpdTexel {
    let offset = spd_quad_offset(coord * 2u, parent_size) == vec2<u32>(1u);
    let right = select(texel_00.value, texel_10.value, offset.x);
    let bottom = select(texel_00.value, texel_01.value, offset.y);
    let diagonal = select(bottom, select(right, texel_11.value, offset.y), offset.x);
    return SpdTexel(coord, 0.25 * (texel_00.value + right + bottom + diagonal), true);
}

#ifdef SPD_MIPS_6
fn spd_reduce_level_2(coord: vec2<u32>) -> SpdTexel {
    let base = coord * 2u;
    let texel_00 = spd_reduce_src(base);
    let texel_10 = spd_reduce_src(base + vec2<u32>(1u, 0u));
    let texel_01 = spd_reduce_src(base + vec2<u32>(0u, 1u));
    let texel_11 = spd_reduce_src(base + vec2<u32>(1u, 1u));
    spd_store_1(texel_00);
    spd_store_1(texel_10);
    spd_store_1(texel_01);
    spd_store_1(texel_11);
    return spd_combine_quad(coord, spd_level_size(1u), texel_00, texel_10, texel_01, texel_11);
}
#endif

fn spd_shared_index(coord: vec2<u32>) -> u32 {
    return coord.y * SPD_SIDE + coord.x;
}

// reduces the level below `level` held in shared memory and replaces it with `level`; must be called by every thread
fn spd_shared_step(workgroup: vec2<u32>, thread: u32, level: u32) -> SpdTexel {
    let side = SPD_SIDE >> (level - SPD_REGISTER_LEVELS);
    let is_active = thread < side * side;
    let child = vec2<u32>(thread % side, thread / side);

    var value = vec4<f32>(0.0);

    if (is_active) {
        let parent = child * 2u;
        let offset = spd_quad_offset(workgroup * (side * 2u) + parent, spd_level_size(level - 1u));
        value = 0.25 * (spd_shared[spd_shared_index(parent)] + spd_shared[spd_shared_index(parent + vec2<u32>(offset.x, 0u))]
            + spd_shared[spd_shared_index(parent + vec2<u32>(0u, offset.y))] + spd_shared[spd_shared_index(parent + offset)]);
    }

    workgroupBarrier();

    if (is_active) {
        spd_shared[spd_shared_index(child)] = value;
    }

    workgroupBarrier();

    return SpdTexel(workgroup * side + child, value, is_active);
}

@compute @workgroup_size(SPD_THREADS)
fn cs_main(@builtin(workgroup_id) workgroup_id: vec3<u32>, @builtin(local_invocation_index) thread: u32) {
    let workgroup = workgroup_id.xy;
    let local = vec2<u32>(thread % SPD_SIDE, thread / SPD_SIDE);

#ifdef SPD_MIPS_6
    let coord_3 = workgroup * SPD_SIDE + local;
    let base_2 = coord_3 * 2u;

    let texel_00 = spd_reduce_level_2(base_2);
    let texel_10 = spd_reduce_level_2(base_2 + vec2<u32>(1u, 0u));
    let texel_01 = spd_reduce_level_2(base_2 + vec2<u32>(0u, 1u));
    let texel_11 = spd_reduce_level_2(base_2 + vec2<u32>(1u, 1u));
    spd_store_2(texel_00);
    spd_store_2(texel_10);
    spd_store_2(texel_01);
    spd_store_2(texel_11);

    let texel_3 = spd_combine_quad(coord_3, spd_level_size(2u), texel_00, texel_10, texel_01, texel_11);
    spd_store_3(texel_3);
    spd_shared[thread] = texel_3.value;

    workgroupBarrier();

    spd_store_4(spd_shared_step(workgroup, thread, 4u));
    spd_store_5(spd_shared_step(workgroup, thread, 5u));
    spd_store_6(spd_shared_step(workgroup, thread, 6u));
#else
    let texel_1 = spd_reduce_src(workgroup * SPD_SIDE + local);
    spd_store_1(texel_1);
    spd_shared[thread] = texel_1.value;

    workgroupBarrier();

    spd_store_2(spd_shared_step(workgroup, thread, 2u));
    spd_store_3(spd_shared_step(workgroup, thread, 3u));
    spd_store_4(spd_shared_step(workgroup, thread, 4u));
#endif
}
