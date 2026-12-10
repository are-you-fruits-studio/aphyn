use aphyn_ecs::{ImmutableResourcesHolderRef, ThreadPoolAccess, WorldDataMut};
use aphyn_math::{Mat4x4, Vec2};
use aphyn_render::{CurrentRenderingResource, FilterMode, RenderApiResource, StandardSsrUniform, write_buffer_elements_with};
use aphyn_render_core::{
    GpuBinding, GpuBlendState, GpuComputePass, GpuComputeShader, GpuPassOps, GpuResourceId, GpuSampler, GpuShader, GpuTexture,
    GpuTextureDimension, GpuTextureFormat, GpuUniformStorageBuffer, RenderApi,
};
use aphyn_utils::mem::AllBitsInit;

use crate::{
    DepthTextureResource, GlobalBindingsResource, RENDER_ORDER_REFLECTIONS_DEPTH, RENDER_ORDER_REFLECTIONS_HISTORY, RenderFeature,
    RenderPassCtx, RenderPassWriter, SSR_DEBUG_HALF_DEPTH, SSR_DEBUG_HALF_HISTORY, SSR_DEBUG_HALF_TRACE, SSR_DEBUG_SKIP_DEPTH_COPY,
    SSR_DEBUG_SKIP_HISTORY_COPY, SSR_DEBUG_SKIP_HISTORY_MIPS, SceneNormalsTextureResource, SsrResource, SsrTexturesResource,
    create_engine_shader, draw_fullscreen, fullscreen_shader_desc, render_wgsl_composer, texture_binding,
};

fn create_engine_compute_shader(core: &RenderApi, name: &str, source: &str) -> GpuComputeShader {
    let code = render_wgsl_composer().compose(name, source, &[]).unwrap();

    core.create_compute_shader(Some(name), &code).unwrap()
}

// `add_passes` calls a history may go unused before it is dropped
const HISTORY_UNUSED_CALLS_MAX: u64 = 64;
// linear view depth of pixels nothing was drawn to, matches `SSR_DEPTH_EMPTY` of the copy shader
const DEPTH_EMPTY: f32 = 3.0e38;
const HIZ_LEVELS_MAX: u32 = 8;

#[repr(C)]
#[derive(Copy, Clone)]
struct SsrDepthCopyUniform {
    clip_to_view: Mat4x4<f32>,
    source_size: Vec2<f32>,
    scale_shift: u32,
    _padding: u32,
}

unsafe impl AllBitsInit for SsrDepthCopyUniform {}

struct SsrHistory {
    target: GpuResourceId,
    color: GpuTexture,
    world_to_clip_previous: Mat4x4<f32>,
    is_valid: bool,
    last_used_call: u64,
}

struct SsrGpu {
    shader_depth_copy: GpuComputeShader,
    shader_history_downsample: GpuShader,
    shader_depth_downsample: GpuComputeShader,
    buffer_depth_copy: GpuUniformStorageBuffer,
    sampler: GpuSampler,
    texture_depth_off: GpuTexture,
    shader_trace: GpuComputeShader,
    texture_history_off: GpuTexture,
}

impl SsrGpu {
    fn new(core: &RenderApi) -> Self {
        let texture_depth_off = core.create_texture(
            Some("ssr depth off"),
            [1, 1],
            GpuTextureDimension::D2,
            GpuTextureFormat::R32Float,
            1,
        );
        core.clear_color_texture(Some("clear ssr depth off"), &texture_depth_off, 0, 0, [DEPTH_EMPTY; 4]);

        let texture_history_off = core.create_texture(
            Some("ssr history off"),
            [1, 1],
            GpuTextureDimension::D2,
            GpuTextureFormat::Rgba16Float,
            1,
        );
        core.clear_color_texture(Some("clear ssr history off"), &texture_history_off, 0, 0, [0.0; 4]);

        Self {
            shader_depth_copy: create_engine_compute_shader(
                core,
                "shader_ssr_depth_copy.wgsl",
                include_str!("./assets/shader_ssr_depth_copy.wgsl"),
            ),
            shader_history_downsample: create_engine_shader(
                core,
                "shader_ssr_history_downsample.wgsl",
                include_str!("./assets/shader_ssr_history_downsample.wgsl"),
                fullscreen_shader_desc(GpuBlendState::REPLACE),
            ),
            shader_depth_downsample: create_engine_compute_shader(
                core,
                "shader_ssr_depth_downsample.wgsl",
                include_str!("./assets/shader_ssr_depth_downsample.wgsl"),
            ),
            buffer_depth_copy: core.create_uniform_storage_buffer(Some("ssr depth copy"), size_of::<SsrDepthCopyUniform>()),
            sampler: core.create_sampler(Some("ssr history"), FilterMode::Linear),
            texture_depth_off,
            shader_trace: create_engine_compute_shader(
                core,
                "shader_ssr_trace.wgsl",
                include_str!("./assets/shader_ssr_trace.wgsl"),
            ),
            texture_history_off,
        }
    }
}

#[derive(Default)]
pub struct SsrRenderFeature {
    gpu: Option<SsrGpu>,
    texture_depth: Option<GpuTexture>,
    texture_trace: Option<GpuTexture>,
    histories: Vec<SsrHistory>,
    calls: u64,
}

impl RenderFeature for SsrRenderFeature {
    fn add_passes(
        &mut self,
        world: WorldDataMut,
        _imm: ImmutableResourcesHolderRef,
        _thread_pool: ThreadPoolAccess,
        passes: &mut RenderPassWriter<Self>,
    ) {
        let mut res = world.into_tuple_mut().0;

        let Some(render_api) = res.get::<RenderApiResource>().map(RenderApiResource::clone) else {
            return;
        };
        let Some(current) = res.get::<CurrentRenderingResource>() else {
            return;
        };
        let core = render_api.core();
        let settings = res.get::<SsrResource>().copied().filter(|settings| settings.is_enabled);
        let gpu = self.gpu.get_or_insert_with(|| SsrGpu::new(core));

        self.calls += 1;

        let (uniform, textures) = match settings {
            None => {
                self.histories.clear();
                self.texture_depth = None;
                self.texture_trace = None;

                let textures = SsrTexturesResource {
                    depth: gpu.texture_depth_off.clone(),
                    history: gpu.texture_history_off.clone(),
                    sampler: gpu.sampler.clone(),
                    trace: gpu.texture_history_off.clone(),
                };

                (StandardSsrUniform::default(), textures)
            }
            Some(settings) => {
                let target = current.target.texture();
                let size = target.size();
                let calls = self.calls;
                let flags = settings.debug_flags;
                let is_history_half = flags & SSR_DEBUG_HALF_HISTORY != 0;
                let history_size = size.map(|x| (x >> is_history_half as u32).max(1));
                let levels_max = settings.history_mip_levels_max;

                self.histories
                    .retain(|history| calls - history.last_used_call <= HISTORY_UNUSED_CALLS_MAX);

                let index = match self.histories.iter().position(|history| history.target == target.id()) {
                    Some(index) => index,
                    None => {
                        self.histories.push(SsrHistory {
                            target: target.id(),
                            color: create_history_texture(core, history_size, target.format(), levels_max),
                            world_to_clip_previous: Mat4x4::IDENTITY,
                            is_valid: false,
                            last_used_call: calls,
                        });
                        self.histories.len() - 1
                    }
                };

                let history = &mut self.histories[index];
                history.last_used_call = calls;

                let history_levels = mip_level_count(history_size, levels_max);

                if history.color.size() != history_size
                    || history.color.format() != target.format()
                    || history.color.mip_level_count() != history_levels
                {
                    history.color = create_history_texture(core, history_size, target.format(), levels_max);
                    history.is_valid = false;
                }

                let scale_shift = (flags & SSR_DEBUG_HALF_DEPTH != 0) as u32;
                let depth_size = size.map(|x| (x >> scale_shift).max(1));

                let depth_levels = mip_level_count(depth_size, HIZ_LEVELS_MAX);

                if self
                    .texture_depth
                    .as_ref()
                    .is_none_or(|texture| texture.size() != depth_size || texture.mip_level_count() != depth_levels)
                {
                    self.texture_depth = Some(core.create_texture(
                        Some("ssr depth"),
                        depth_size,
                        GpuTextureDimension::D2,
                        GpuTextureFormat::R32Float,
                        depth_levels,
                    ));
                }

                let is_half_trace = flags & SSR_DEBUG_HALF_TRACE != 0;
                let trace_texture = match is_half_trace {
                    true => {
                        if self.texture_trace.as_ref().is_none_or(|texture| texture.size() != depth_size) {
                            self.texture_trace = Some(core.create_texture(
                                Some("ssr trace"),
                                depth_size,
                                GpuTextureDimension::D2,
                                GpuTextureFormat::Rgba16Float,
                                1,
                            ));
                        }

                        self.texture_trace.clone().unwrap()
                    }
                    false => gpu.texture_history_off.clone(),
                };

                let uniform = StandardSsrUniform {
                    world_to_clip_previous: history.world_to_clip_previous,
                    max_distance: settings.max_distance,
                    max_steps: settings.max_steps,
                    thickness: settings.thickness,
                    max_roughness: settings.max_roughness,
                    intensity: settings.intensity,
                    edge_fade: settings.edge_fade,
                    is_enabled: 1,
                    has_history: history.is_valid as u32,
                    depth_bias: settings.depth_bias,
                    debug_flags: settings.debug_flags,
                    _padding: [0; 2],
                };
                let textures = SsrTexturesResource {
                    depth: self.texture_depth.clone().unwrap(),
                    history: history.color.clone(),
                    sampler: gpu.sampler.clone(),
                    trace: trace_texture,
                };

                let world_to_clip = current.world_to_clip();
                let copy_uniform = SsrDepthCopyUniform {
                    clip_to_view: current.view_to_clip().inverse().unwrap_or(Mat4x4::IDENTITY),
                    source_size: Vec2::new(size[0] as f32, size[1] as f32),
                    scale_shift,
                    _padding: 0,
                };

                if flags & SSR_DEBUG_SKIP_DEPTH_COPY == 0 {
                    passes.add(RENDER_ORDER_REFLECTIONS_DEPTH, move |this, ctx| {
                        this.copy_depth(copy_uniform, is_half_trace, ctx)
                    });
                }
                if flags & SSR_DEBUG_SKIP_HISTORY_COPY == 0 {
                    let should_generate_mipmaps = flags & SSR_DEBUG_SKIP_HISTORY_MIPS == 0;
                    passes.add(RENDER_ORDER_REFLECTIONS_HISTORY, move |this, ctx| {
                        this.capture_history(index, world_to_clip, should_generate_mipmaps, ctx)
                    });
                }

                (uniform, textures)
            }
        };

        if let Some(globals) = res.get::<GlobalBindingsResource>() {
            render_api.write_ssr_uniform(&globals.bindings, uniform);
        }

        if let Some(resource) = res.get_mut::<SsrTexturesResource>() {
            *resource = textures;
        } else {
            res.insert(textures);
        }
    }
}

fn mip_level_count([width, height]: [usize; 2], levels_max: u32) -> usize {
    (width.max(height).max(1).ilog2() as usize + 1).min(levels_max.max(1) as usize)
}

fn create_history_texture(core: &RenderApi, size: [usize; 2], format: GpuTextureFormat, levels_max: u32) -> GpuTexture {
    let levels = mip_level_count(size, levels_max);

    core.create_texture(Some("ssr history"), size, GpuTextureDimension::D2, format, levels)
}

impl SsrRenderFeature {
    fn copy_depth(&mut self, uniform: SsrDepthCopyUniform, is_half_trace: bool, ctx: &mut RenderPassCtx) {
        let core = ctx.render_api.core();
        let (Some(gpu), Some(texture_depth), Some(depth)) = (
            self.gpu.as_ref(),
            self.texture_depth.as_ref(),
            ctx.world.resources().get::<DepthTextureResource>(),
        ) else {
            return;
        };

        write_buffer_elements_with(core, &gpu.buffer_depth_copy, 0, 1, |_| uniform);

        let [width, height] = texture_depth.size();

        core.dispatch(&GpuComputePass {
            label: Some("ssr depth copy"),
            shader: &gpu.shader_depth_copy,
            bind_groups: &[&[
                (0, texture_binding(depth.texture.texture())),
                (1, GpuBinding::Buffer(&gpu.buffer_depth_copy)),
                (
                    2,
                    GpuBinding::Texture {
                        texture: texture_depth,
                        mip_level: Some(0),
                        layer: None,
                    },
                ),
            ]],
            workgroups: [width.div_ceil(8), height.div_ceil(8), 1],
        });

        for level in 1..texture_depth.mip_level_count() {
            let [width, height] = texture_depth.size().map(|x| (x >> level).max(1));

            core.dispatch(&GpuComputePass {
                label: Some("ssr depth downsample"),
                shader: &gpu.shader_depth_downsample,
                bind_groups: &[&[
                    (
                        0,
                        GpuBinding::Texture {
                            texture: texture_depth,
                            mip_level: Some(level - 1),
                            layer: None,
                        },
                    ),
                    (
                        1,
                        GpuBinding::Texture {
                            texture: texture_depth,
                            mip_level: Some(level),
                            layer: None,
                        },
                    ),
                ]],
                workgroups: [width.div_ceil(8), height.div_ceil(8), 1],
            });
        }

        let resources = ctx.world.resources();
        let (true, Some(trace), Some(globals), Some(normals)) = (
            is_half_trace,
            self.texture_trace.as_ref(),
            resources.get::<GlobalBindingsResource>(),
            resources.get::<SceneNormalsTextureResource>(),
        ) else {
            return;
        };

        core.dispatch(&GpuComputePass {
            label: Some("ssr trace"),
            shader: &gpu.shader_trace,
            bind_groups: &[&[
                (0, GpuBinding::Buffer(globals.bindings.uniform_buffer())),
                (7, texture_binding(normals.texture.texture())),
                (11, GpuBinding::Buffer(globals.bindings.ssr_buffer())),
                (12, texture_binding(texture_depth)),
                (
                    15,
                    GpuBinding::Texture {
                        texture: trace,
                        mip_level: Some(0),
                        layer: None,
                    },
                ),
            ]],
            workgroups: [width.div_ceil(8), height.div_ceil(8), 1],
        });
    }

    fn capture_history(&mut self, index: usize, world_to_clip: Mat4x4<f32>, should_generate_mipmaps: bool, ctx: &mut RenderPassCtx) {
        let (Some(gpu), Some(history), Some(current)) = (
            self.gpu.as_ref(),
            self.histories.get_mut(index),
            ctx.world.resources().get::<CurrentRenderingResource>(),
        ) else {
            return;
        };
        let core = ctx.render_api.core();
        let target = current.target.texture();

        let is_captured = match history.color.size() == target.size() {
            true => core.copy_texture(target, &history.color),
            false => draw_fullscreen(
                core,
                "ssr history downsample",
                &gpu.shader_history_downsample,
                &history.color,
                GpuPassOps::Load,
                &[(0, texture_binding(target)), (1, GpuBinding::Sampler(&gpu.sampler))],
                None,
                0..1,
            ),
        };

        if !is_captured {
            return;
        }

        if should_generate_mipmaps {
            ctx.render_api.generate_mipmaps(&history.color);
        }
        history.world_to_clip_previous = world_to_clip;
        history.is_valid = true;
    }
}
