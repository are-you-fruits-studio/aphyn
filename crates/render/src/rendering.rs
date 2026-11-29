use aphyn_ecs::Resource;
use aphyn_math::{Mat3x3, Mat4x3, Mat4x4, Vec3};
use aphyn_reflection::*;
use aphyn_render_core::GpuTextureFormat;
use aphyn_serialization::*;

use crate::{StandardLight, StandardTexture};

pub const RENDER_TARGET_FORMAT: GpuTextureFormat = GpuTextureFormat::Rgba16Float;
pub const DEPTH_TEXTURE_FORMAT: GpuTextureFormat = GpuTextureFormat::Depth32Float;
pub const TRANSPARENT_TARGET_FORMAT: GpuTextureFormat = GpuTextureFormat::Rgba16Float;

#[repr(C)]
#[derive(Clone, Copy, Debug, Serializable, Reflectable)]
pub struct Camera {
    pub projection: CameraProjection,
    pub near: f32,
    pub far: f32,
}
impl Default for Camera {
    fn default() -> Self {
        Self {
            projection: CameraProjection::default(),
            near: 0.1,
            far: 1000.0,
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Serializable, Reflectable)]
pub enum CameraProjection {
    Perspective { fov: f32 },
    Orthographic { height: f32 },
}
impl Default for CameraProjection {
    fn default() -> Self {
        Self::Perspective {
            fov: 90_f32.to_radians(),
        }
    }
}

impl Camera {
    pub fn projection_matrix(&self, aspect: f32) -> Mat4x4<f32> {
        match self.projection {
            CameraProjection::Perspective { fov } => aphyn_math::perspective_proj_matrix(fov, self.near, self.far, aspect),
            CameraProjection::Orthographic { height } => aphyn_math::orthographic_proj_matrix(height, self.near, self.far, aspect),
        }
    }
}

// todo: support ffi
#[derive(Resource)]
pub struct CurrentRenderingResource {
    pub camera_position: Vec3<f32>,
    pub camera_scale_rotation: Mat3x3<f32>,
    pub camera: Camera,
    pub light: Option<StandardLight>,
    pub ambient_light: Option<Vec3<f32>>,
    pub target: StandardTexture,
}

impl CurrentRenderingResource {
    pub fn target_size(&self) -> [u32; 2] {
        self.target.size()
    }

    pub fn world_to_clip(&self) -> Mat4x4<f32> {
        self.view_to_clip() * self.world_to_view().into_4x4()
    }

    pub fn world_to_view(&self) -> Mat4x3<f32> {
        self.camera_scale_rotation
            .into_4x3_with_offset(self.camera_position)
            .inverse()
            .unwrap()
    }

    pub fn view_to_clip(&self) -> Mat4x4<f32> {
        let [width, height] = self.target_size();
        let aspect = width as f32 / height as f32;

        self.camera.projection_matrix(aspect)
    }
}
