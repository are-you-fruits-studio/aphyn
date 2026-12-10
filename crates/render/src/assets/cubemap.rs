use std::fmt::Debug;

use aphyn_ffi::{FfiOption, FfiString};
use aphyn_reflection::*;
use aphyn_render_core::{GpuResourceId, GpuSampler, GpuTexture, GpuTextureDimension, RenderApi};
use aphyn_serialization::*;

use crate::{FilterMode, LayeredTextureDesc, MipGenerator, StandardTextureFilter, StandardTextureFormat};

#[repr(C)]
#[derive(Serializable, Reflectable, Clone, Default)]
pub struct StandardCubemapAssetMetadata {
    pub positive_x: FfiString,
    pub negative_x: FfiString,
    pub positive_y: FfiString,
    pub negative_y: FfiString,
    pub positive_z: FfiString,
    pub negative_z: FfiString,
    pub format: StandardTextureFormat,
    pub filter: StandardTextureFilter,
    pub should_generate_mipmaps: bool,
}

impl StandardCubemapAssetMetadata {
    pub const FACE_NAMES: [&str; 6] = [
        "positive_x",
        "negative_x",
        "positive_y",
        "negative_y",
        "positive_z",
        "negative_z",
    ];

    pub fn faces(&self) -> [&FfiString; 6] {
        [
            &self.positive_x,
            &self.negative_x,
            &self.positive_y,
            &self.negative_y,
            &self.positive_z,
            &self.negative_z,
        ]
    }
}

#[repr(C)]
#[derive(Clone)]
pub struct StandardCubemap {
    texture: GpuTexture,
    sampler: GpuSampler,
    meta: FfiOption<StandardCubemapAssetMetadata>,
}

impl StandardCubemap {
    pub(crate) fn new(
        core: &RenderApi,
        mip_generator: &MipGenerator,
        filter_mode: FilterMode,
        size: u32,
        faces: [&[u8]; 6],
        meta: StandardCubemapAssetMetadata,
    ) -> Self {
        let (texture, sampler) = LayeredTextureDesc {
            label: &meta.positive_x,
            dimensions: [size; 2],
            dimension: GpuTextureDimension::Cube,
            format: meta.format,
            filter_mode,
            should_generate_mipmaps: meta.should_generate_mipmaps,
        }
        .create(core, mip_generator, &faces);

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

    pub fn meta(&self) -> Option<&StandardCubemapAssetMetadata> {
        self.meta.as_ref()
    }

    pub fn size(&self) -> u32 {
        self.texture.size()[0] as u32
    }

    pub fn id(&self) -> GpuResourceId {
        self.texture.id()
    }
}

impl Debug for StandardCubemap {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StandardCubemap").field("id", &self.id()).finish()
    }
}
