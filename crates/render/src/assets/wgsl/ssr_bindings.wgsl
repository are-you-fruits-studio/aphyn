// the group 0 bindings the SSR march reads, at their standard binding numbers
#include "aphyn/standard_types.wgsl"

@group(0) @binding(0) var<uniform> global_data: GlobalData;
#ifndef DEPTH_NORMALS
@group(0) @binding(7) var scene_normals: texture_2d<f32>;
#endif
@group(0) @binding(11) var<uniform> ssr_data: SsrData;
@group(0) @binding(12) var ssr_depth: texture_2d<f32>;
