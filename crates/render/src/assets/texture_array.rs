use std::fmt::Debug;

use aphyn_ffi::{FfiOption, FfiString, FfiVec};
use aphyn_reflection::*;
use aphyn_render_core::{GpuResourceId, GpuSampler, GpuTexture, GpuTextureDimension, RenderApi};
use aphyn_serialization::*;

use crate::{FilterMode, LayeredTextureDesc, MipGenerator, StandardTextureFilter, StandardTextureFormat};

#[repr(C)]
#[derive(Serializable, Reflectable, Clone, Default)]
pub struct StandardTextureArrayAssetMetadata {
    pub raw_textures: FfiVec<FfiString>,
    pub format: StandardTextureFormat,
    pub filter: StandardTextureFilter,
    pub should_generate_mipmaps: bool,
}

#[repr(C)]
#[derive(Clone)]
pub struct StandardTextureArray {
    texture: GpuTexture,
    sampler: GpuSampler,
    meta: FfiOption<StandardTextureArrayAssetMetadata>,
}

impl StandardTextureArray {
    pub(crate) fn new(
        core: &RenderApi,
        mip_generator: &MipGenerator,
        filter_mode: FilterMode,
        dimensions: [u32; 2],
        layers: &[&[u8]],
        meta: StandardTextureArrayAssetMetadata,
    ) -> Self {
        let label = meta.raw_textures.first().map_or("", FfiString::as_str);

        let (texture, sampler) = LayeredTextureDesc {
            label,
            dimensions,
            dimension: GpuTextureDimension::D2Array {
                layers: layers.len().max(1),
            },
            format: meta.format,
            filter_mode,
            should_generate_mipmaps: meta.should_generate_mipmaps,
        }
        .create(core, mip_generator, layers);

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

    pub fn meta(&self) -> Option<&StandardTextureArrayAssetMetadata> {
        self.meta.as_ref()
    }

    pub fn size(&self) -> [u32; 2] {
        self.texture.size().map(|x| x as u32)
    }

    pub fn layer_count(&self) -> usize {
        self.texture.layer_count()
    }

    pub fn id(&self) -> GpuResourceId {
        self.texture.id()
    }
}

impl Debug for StandardTextureArray {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StandardTextureArray").field("id", &self.id()).finish()
    }
}
