use std::fmt::Debug;

use aphyn_ffi::{FfiOption, FfiString};
use aphyn_reflection::*;
use aphyn_render_core::{
    GpuBinding, GpuComputePass, GpuComputeShader, GpuCullMode, GpuPassOps, GpuRenderPass, GpuRenderPassTarget, GpuResourceId,
    GpuSampler, GpuShader, GpuShaderDesc, GpuTexture, GpuTextureFormat, RenderApi,
};
use aphyn_serialization::*;

pub use aphyn_render_core::GpuFilterMode as FilterMode;

#[repr(C)]
#[derive(Default, Copy, Clone, Debug, PartialEq, Eq, Serializable, Reflectable)]
pub enum StandardTextureFormat {
    Rgba8Unorm,
    #[default]
    Rgba8UnormSrgb,
    Rgba16Float,
    Rg16Float,
    Depth32Float,
}

impl StandardTextureFormat {
    fn bytes_per_pixel(self) -> usize {
        match self {
            Self::Rgba8Unorm | Self::Rgba8UnormSrgb | Self::Rg16Float | Self::Depth32Float => 4,
            Self::Rgba16Float => 8,
        }
    }
}

impl From<StandardTextureFormat> for GpuTextureFormat {
    fn from(value: StandardTextureFormat) -> Self {
        match value {
            StandardTextureFormat::Rgba8Unorm => GpuTextureFormat::Rgba8Unorm,
            StandardTextureFormat::Rgba8UnormSrgb => GpuTextureFormat::Rgba8UnormSrgb,
            StandardTextureFormat::Rgba16Float => GpuTextureFormat::Rgba16Float,
            StandardTextureFormat::Rg16Float => GpuTextureFormat::Rg16Float,
            StandardTextureFormat::Depth32Float => GpuTextureFormat::Depth32Float,
        }
    }
}

#[repr(C)]
#[derive(Serializable, Reflectable, Clone)]
pub struct StandardTextureAssetMetadata {
    pub raw_texture: FfiString,
    pub format: StandardTextureFormat,
    pub should_generate_mipmaps: bool,
}

impl Default for StandardTextureAssetMetadata {
    fn default() -> Self {
        Self {
            raw_texture: FfiString::new(),
            format: StandardTextureFormat::default(),
            should_generate_mipmaps: false,
        }
    }
}

#[repr(C)]
#[derive(Clone)]
pub struct StandardTexture {
    texture: GpuTexture,
    sampler: GpuSampler,
    meta: FfiOption<StandardTextureAssetMetadata>,
}

impl StandardTexture {
    pub(crate) fn new(
        core: &RenderApi,
        mip_generator: &MipGenerator,
        filter_mode: FilterMode,
        dimensions: [u32; 2],
        data: &[u8],
        meta: StandardTextureAssetMetadata,
    ) -> Self {
        let dimensions = dimensions.map(|x| x.max(1) as usize);

        let is_depth = meta.format == StandardTextureFormat::Depth32Float;
        let data = if is_depth { &[] } else { data };

        let format_bytes_per_pixel = meta.format.bytes_per_pixel();
        let px_count = dimensions[0] * dimensions[1];
        let bytes_per_pixel = data.len() / px_count;

        let mut data = data;
        let mut data_vec = Vec::new();

        let is_8_bit = matches!(
            meta.format,
            StandardTextureFormat::Rgba8Unorm | StandardTextureFormat::Rgba8UnormSrgb
        );

        if !data.is_empty() && is_8_bit && format_bytes_per_pixel == 4 && bytes_per_pixel < 4 {
            for i in 0..px_count {
                let mut px = [0, 0, 0, 255];

                for j in 0..bytes_per_pixel {
                    px[j] = data[bytes_per_pixel * i + j];
                }

                data_vec.extend_from_slice(&px);
            }

            data = data_vec.as_slice();
        }

        let mip_level_count = match meta.should_generate_mipmaps && !is_depth {
            false => 1,
            true => dimensions[0].max(dimensions[1]).ilog2() as usize + 1,
        };

        let label = Some(meta.raw_texture.as_str()).filter(|label| !label.is_empty());
        let texture = core.create_texture(label, dimensions, meta.format.into(), mip_level_count);

        if !data.is_empty() {
            core.write_texture(&texture, 0, data);
        }

        let sampler = core.create_sampler(label, filter_mode);

        generate_mipmaps(core, mip_generator, &texture);

        Self {
            texture,
            sampler,
            meta: meta.into(),
        }
    }

    pub fn texture(&self) -> &GpuTexture {
        &self.texture
    }

    pub fn sampler(&self) -> &GpuSampler {
        &self.sampler
    }

    pub fn meta(&self) -> Option<&StandardTextureAssetMetadata> {
        self.meta.as_ref()
    }

    pub fn size(&self) -> [u32; 2] {
        self.texture.size().map(|x| x as u32)
    }

    pub fn id(&self) -> GpuResourceId {
        self.texture.id()
    }
}

const SPD_DUMMY_MIPS: usize = 5;

#[repr(C)]
#[derive(Clone)]
struct SpdVariant {
    shader: GpuComputeShader,
    // the unused outputs of a pass shorter than `spd_mips` bind distinct mips of it
    dummy: GpuTexture,
}

impl SpdVariant {
    fn new(core: &RenderApi, spd_mips: usize, format: GpuTextureFormat) -> Self {
        let (label, format_def) = match format {
            GpuTextureFormat::Rgba8Unorm => ("spd_downsample.wgsl rgba8unorm", Some("SPD_RGBA8")),
            _ => ("spd_downsample.wgsl rgba16float", None),
        };
        let defs: Vec<&str> = format_def
            .into_iter()
            .chain((spd_mips == 6).then_some("SPD_MIPS_6"))
            .collect();

        let code = crate::WgslComposer::with_engine_libraries()
            .compose("spd_downsample.wgsl", include_str!("./spd_downsample.wgsl"), &defs)
            .unwrap();
        let shader = core.create_compute_shader(Some(label), &code).unwrap();

        let dummy_size = 1 << (SPD_DUMMY_MIPS - 1);
        let dummy = core.create_texture(Some("spd dummy"), [dummy_size; 2], format, SPD_DUMMY_MIPS);

        Self { shader, dummy }
    }
}

#[repr(C)]
#[derive(Clone)]
pub(crate) struct MipGenerator {
    mip_fill_shader: GpuShader,
    mip_fill_sampler: GpuSampler,
    spd_mips: usize,
    spd_rgba16: SpdVariant,
    spd_rgba8: SpdVariant,
}

impl MipGenerator {
    pub(crate) fn new(core: &RenderApi) -> Self {
        let mip_fill_code = crate::WgslComposer::with_engine_libraries()
            .compose("mip_fill_shader.wgsl", include_str!("./mip_fill_shader.wgsl"), &[])
            .unwrap();
        let mip_fill_shader = core
            .create_shader(
                Some("mip_fill_shader.wgsl"),
                &mip_fill_code,
                GpuShaderDesc {
                    cull_mode: GpuCullMode::None,
                    ..Default::default()
                },
            )
            .unwrap();
        let mip_fill_sampler = core.create_sampler(Some("mip fill"), FilterMode::Linear);

        let spd_mips = match core.limits().max_storage_textures_per_shader_stage >= 6 {
            true => 6,
            false => 4,
        };

        Self {
            mip_fill_shader,
            mip_fill_sampler,
            spd_mips,
            spd_rgba16: SpdVariant::new(core, spd_mips, GpuTextureFormat::Rgba16Float),
            spd_rgba8: SpdVariant::new(core, spd_mips, GpuTextureFormat::Rgba8Unorm),
        }
    }
}

pub(crate) fn generate_mipmaps(core: &RenderApi, generator: &MipGenerator, texture: &GpuTexture) {
    let spd = match texture.format() {
        GpuTextureFormat::Rgba16Float => &generator.spd_rgba16,
        GpuTextureFormat::Rgba8Unorm => &generator.spd_rgba8,
        _ => return generate_mipmaps_raster(core, &generator.mip_fill_shader, &generator.mip_fill_sampler, texture),
    };

    let spd_mips = generator.spd_mips;
    let tile = 1 << spd_mips;
    let level_count = texture.mip_level_count();

    for base in (0..level_count.saturating_sub(1)).step_by(spd_mips) {
        let [width, height] = texture.size().map(|x| (x >> base).max(1));

        let mut bindings = vec![(
            0,
            GpuBinding::Texture {
                texture,
                mip_level: Some(base),
            },
        )];

        for slot in 1..=spd_mips {
            let binding = match base + slot < level_count {
                true => GpuBinding::Texture {
                    texture,
                    mip_level: Some(base + slot),
                },
                false => GpuBinding::Texture {
                    texture: &spd.dummy,
                    mip_level: Some(slot - 2),
                },
            };
            bindings.push((slot, binding));
        }

        core.dispatch(&GpuComputePass {
            label: Some("spd downsample"),
            shader: &spd.shader,
            bind_groups: &[&bindings],
            workgroups: [width.div_ceil(tile), height.div_ceil(tile), 1],
        });
    }
}

fn generate_mipmaps_raster(core: &RenderApi, mip_fill_shader: &GpuShader, mip_fill_sampler: &GpuSampler, texture: &GpuTexture) {
    for mip_level in 1..texture.mip_level_count() {
        core.draw(
            &GpuRenderPass {
                label: Some("mip fill"),
                shader: mip_fill_shader,
                target: Some(GpuRenderPassTarget {
                    view: texture,
                    mip_level,
                    ops: GpuPassOps::Load,
                }),
                depth: None,
                bind_groups: &[&[
                    (
                        0,
                        GpuBinding::Texture {
                            texture,
                            mip_level: Some(mip_level - 1),
                        },
                    ),
                    (1, GpuBinding::Sampler(mip_fill_sampler)),
                ]],
                vertex_buffers: &[],
                viewport: None,
                scissor: None,
            },
            0..3,
            (mip_level - 1)..mip_level,
        );
    }
}

impl Debug for StandardTexture {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StandardTexture").field("id", &self.id()).finish()
    }
}
