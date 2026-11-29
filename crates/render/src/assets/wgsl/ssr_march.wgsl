// the SSR march
#include "aphyn/ssr_bindings.wgsl"

// todo: temporary profiling switches, mirror SSR_DEBUG_* in aphyn_render_features
const SSR_DEBUG_SKIP_TRACE: u32 = 1u;
const SSR_DEBUG_NO_REFINE: u32 = 2u;
const SSR_DEBUG_CHECKERBOARD: u32 = 4u;
const SSR_DEBUG_NO_HISTORY_SAMPLE: u32 = 8u;
const SSR_DEBUG_CONST_FETCH: u32 = 128u;
const SSR_DEBUG_NO_FETCH: u32 = 256u;
const SSR_DEBUG_HALF_TRACE: u32 = 2048u;

// linear view depth the copy pass writes where nothing was drawn
const SSR_DEPTH_EMPTY: f32 = 3.0e38;

fn ssr_debug(flag: u32) -> bool {
    return (ssr_data.debug_flags & flag) != 0u;
}

fn ssr_interleaved_gradient_noise(pixel: vec2<f32>) -> f32 {
    return fract(52.9829189 * fract(dot(pixel, vec2<f32>(0.06711056, 0.00583715))));
}

fn ssr_clip_to_uv(clip: vec4<f32>) -> vec2<f32> {
    let ndc = clip.xy / clip.w;

    return vec2<f32>(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5);
}

fn ssr_is_on_screen(uv: vec2<f32>) -> bool {
    return all(uv >= vec2<f32>(0.0)) && all(uv <= vec2<f32>(1.0));
}

fn ssr_texture_pixel(uv: vec2<f32>, size: vec2<u32>) -> vec2<u32> {
    return min(vec2<u32>(uv * vec2<f32>(size)), size - 1u);
}

// the scene's linear view depth
fn ssr_load_depth_pixel(pixel: vec2<u32>) -> f32 {
    if (ssr_debug(SSR_DEBUG_NO_FETCH)) {
        return SSR_DEPTH_EMPTY;
    }
    if (ssr_debug(SSR_DEBUG_CONST_FETCH)) {
        return textureLoad(ssr_depth, vec2<u32>(0u), 0).x;
    }

    return textureLoad(ssr_depth, pixel, 0).x;
}

struct SsrSample {
    uv: vec2<f32>,
    // the ray is farther than the scene by more than the depth bias; pixels nothing was drawn to never count
    is_behind: bool,
    is_within_thickness: bool,
}

fn ssr_sample_from_distance(uv: vec2<f32>, distance_behind: f32) -> SsrSample {
    var out: SsrSample;

    out.uv = uv;
    out.is_behind = distance_behind > ssr_data.depth_bias;
    out.is_within_thickness = abs(distance_behind) < ssr_data.thickness;

    return out;
}

struct SsrRay {
    clip_start: vec4<f32>,
    clip_end: vec4<f32>,
    // rows z and w of clip_to_view
    row_z: vec4<f32>,
    row_w: vec4<f32>,
}

// the ray projected to the depth texture's pixels; pixel position, ndc and so view depth's numerator and denominator
// are all linear in the fraction `u` of the screen-space segment
struct SsrScreenRay {
    pixel_start: vec2<f32>,
    pixel_delta: vec2<f32>,
    view_z_start: f32,
    view_z_delta: f32,
    view_w_start: f32,
    view_w_delta: f32,
    // the fraction where the segment leaves the screen
    u_max: f32,
}

fn ssr_screen_ray(ray: SsrRay) -> SsrScreenRay {
    var out: SsrScreenRay;

    let size = vec2<f32>(textureDimensions(ssr_depth));
    let ndc_start = vec4<f32>(ray.clip_start.xyz / ray.clip_start.w, 1.0);
    let ndc_end = vec4<f32>(ray.clip_end.xyz / ray.clip_end.w, 1.0);
    let pixel_start = vec2<f32>(ndc_start.x * 0.5 + 0.5, 0.5 - ndc_start.y * 0.5) * size;
    let pixel_end = vec2<f32>(ndc_end.x * 0.5 + 0.5, 0.5 - ndc_end.y * 0.5) * size;
    let delta = pixel_end - pixel_start;

    let bound = select(vec2<f32>(0.5), size - 0.5, delta > vec2<f32>(0.0));
    let u_axis = select(vec2<f32>(1.0), (bound - pixel_start) / delta, abs(delta) > vec2<f32>(1e-6));

    out.pixel_start = pixel_start;
    out.pixel_delta = delta;
    out.view_z_start = dot(ray.row_z, ndc_start);
    out.view_z_delta = dot(ray.row_z, ndc_end) - out.view_z_start;
    out.view_w_start = dot(ray.row_w, ndc_start);
    out.view_w_delta = dot(ray.row_w, ndc_end) - out.view_w_start;
    out.u_max = saturate(min(u_axis.x, u_axis.y));

    return out;
}

fn ssr_screen_view_depth(ray: SsrScreenRay, u: f32) -> f32 {
    return (ray.view_z_start + ray.view_z_delta * u) / (ray.view_w_start + ray.view_w_delta * u);
}

fn ssr_screen_distance_behind(ray: SsrScreenRay, u: f32) -> f32 {
    let pixel = ray.pixel_start + ray.pixel_delta * u;

    return ssr_screen_view_depth(ray, u) - ssr_load_depth_pixel(vec2<u32>(max(pixel, vec2<f32>(0.0))));
}

fn ssr_screen_sample(ray: SsrScreenRay, u: f32) -> SsrSample {
    let uv = (ray.pixel_start + ray.pixel_delta * u) / vec2<f32>(textureDimensions(ssr_depth));

    return ssr_sample_from_distance(uv, ssr_screen_distance_behind(ray, u));
}

// the ray's parameter at a fraction `u` of its screen-space segment (perspective-correct)
fn ssr_ray_t(u: f32, w_start: f32, w_end: f32) -> f32 {
    return u * w_start / max((1.0 - u) * w_end + u * w_start, 1e-6);
}

struct SsrMarch {
    u_hit: f32,
    hit: SsrSample,
}

// hierarchical depth (mips hold the nearest depth of the texels they cover): climbs a level while the ray stays in
// front of a whole cell, descends where it may not; `max_steps` caps the iterations
fn ssr_march_hiz(ray: SsrRay, jitter: f32) -> SsrMarch {
    var out: SsrMarch;
    out.u_hit = -1.0;

    let screen = ssr_screen_ray(ray);
    let delta_length = length(screen.pixel_delta);

    if (delta_length * screen.u_max < 1.0) {
        return out;
    }

    let u_per_pixel = 1.0 / delta_length;
    let level_max = min(i32(textureNumLevels(ssr_depth)) - 1, 7);
    let size = vec2<i32>(textureDimensions(ssr_depth));
    let toward = screen.pixel_delta > vec2<f32>(0.0);
    let is_moving = abs(screen.pixel_delta) > vec2<f32>(1e-6);

    var level = 0;
    var u = (1.0 + jitter) * u_per_pixel;
    var u_front = 0.0;

    for (var i = 0u; i < ssr_data.max_steps && u < screen.u_max; i++) {
        let pixel = screen.pixel_start + screen.pixel_delta * u;
        let cell_size = f32(1 << u32(level));
        let cell = floor(pixel / cell_size);
        let boundary = (cell + select(vec2<f32>(0.0), vec2<f32>(1.0), toward)) * cell_size;
        let u_axis = select(vec2<f32>(1e30), (boundary - pixel) / screen.pixel_delta, is_moving);
        let u_exit = min(u + min(u_axis.x, u_axis.y) + 0.02 * u_per_pixel, screen.u_max);

        let level_size = max(size >> vec2<u32>(u32(level)), vec2<i32>(1));
        let scene = textureLoad(ssr_depth, clamp(vec2<i32>(cell), vec2<i32>(0), level_size - 1), level).x;
        let ray_far = max(ssr_screen_view_depth(screen, u), ssr_screen_view_depth(screen, u_exit));

        if (ray_far - scene <= ssr_data.depth_bias) {
            u_front = u_exit;
            u = u_exit;
            level = min(level + 1, level_max);
        } else if (level > 0) {
            level -= 1;
        } else {
            if (ray_far - scene < ssr_data.thickness) {
                out.u_hit = u_exit;
                break;
            }

            u = u_exit;
        }
    }

    if (out.u_hit < 0.0) {
        return out;
    }

    let refine_steps = select(5, 0, ssr_debug(SSR_DEBUG_NO_REFINE));

    for (var i = 0; i < refine_steps; i++) {
        let u_mid = (u_front + out.u_hit) * 0.5;

        if (ssr_screen_distance_behind(screen, u_mid) > ssr_data.depth_bias) {
            out.u_hit = u_mid;
        } else {
            u_front = u_mid;
        }
    }

    out.hit = ssr_screen_sample(screen, out.u_hit);

    return out;
}

// xy: where the reflected point is in the history, z: confidence without the roughness and material terms (0: no hit)
fn ssr_trace_hit(position_world: vec3<f32>, normal_world: vec3<f32>, view_dir: vec3<f32>, pixel: vec2<f32>, history_world_to_clip: mat4x4<f32>) -> vec3<f32> {
    let direction = reflect(-view_dir, normal_world);
    let facing_fade = 1.0 - smoothstep(0.0, 0.5, dot(direction, view_dir));

    if (facing_fade <= 0.0 || ssr_debug(SSR_DEBUG_SKIP_TRACE)) {
        return vec3<f32>(0.0);
    }

    if (ssr_debug(SSR_DEBUG_CHECKERBOARD) && (((u32(pixel.x) >> 3u) + (u32(pixel.y) >> 3u)) & 1u) == 1u) {
        return vec3<f32>(0.0);
    }

    let start = position_world;
    var end = start + direction * ssr_data.max_distance;
    let clip_start = global_data.matrix_world_to_clip * vec4<f32>(start, 1.0);
    var clip_end = global_data.matrix_world_to_clip * vec4<f32>(end, 1.0);

    // reversed depth: points in front of the near plane have z > w
    let near_start = clip_start.w - clip_start.z;
    let near_end = clip_end.w - clip_end.z;

    if (near_end < 0.0) {
        end = mix(start, end, near_start / (near_start - near_end) * 0.99);
        clip_end = global_data.matrix_world_to_clip * vec4<f32>(end, 1.0);
    }

    let clip_to_view_t = transpose(global_data.matrix_clip_to_view);
    let ray = SsrRay(clip_start, clip_end, clip_to_view_t[2], clip_to_view_t[3]);
    let jitter = ssr_interleaved_gradient_noise(pixel);

    let march = ssr_march_hiz(ray, jitter);

    if (march.u_hit < 0.0 || !march.hit.is_within_thickness) {
        return vec3<f32>(0.0);
    }

    let hit = march.hit;
    let t_hit = ssr_ray_t(march.u_hit, clip_start.w, clip_end.w);

    // the ray hit the back of a surface
    let hit_normal = octahedral_decode(textureLoad(scene_normals, ssr_texture_pixel(hit.uv, textureDimensions(scene_normals)), 0).xy);

    if (dot(hit_normal, direction) > 0.0) {
        return vec3<f32>(0.0);
    }

    let history_clip = history_world_to_clip * vec4<f32>(mix(start, end, t_hit), 1.0);

    if (history_clip.w <= 0.0) {
        return vec3<f32>(0.0);
    }

    let history_uv = ssr_clip_to_uv(history_clip);

    if (!ssr_is_on_screen(history_uv)) {
        return vec3<f32>(0.0);
    }

    let edge = min(min(hit.uv, 1.0 - hit.uv), min(history_uv, 1.0 - history_uv));
    let edge_fade = saturate(min(edge.x, edge.y) / max(ssr_data.edge_fade, 1e-4));
    let distance_fade = 1.0 - smoothstep(0.8, 1.0, t_hit * length(end - start) / max(ssr_data.max_distance, 1e-4));

    return vec3<f32>(history_uv, saturate(edge_fade * distance_fade * facing_fade * ssr_data.intensity));
}
