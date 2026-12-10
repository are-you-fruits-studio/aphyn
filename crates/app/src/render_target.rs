use aphyn_render::{
    FilterMode, RenderApiResource, StandardTexture, StandardTextureAssetMetadata, StandardTextureFormat, WgslComposer,
};
use aphyn_render_core::{
    GpuBinding, GpuBlendState, GpuCullMode, GpuPassOps, GpuPrimitiveTopology, GpuRenderPass, GpuSampler, GpuShader, GpuShaderDesc,
    GpuViewport,
};

pub(crate) struct RenderTarget {
    pub texture: StandardTexture,
    should_interpolate: bool,
    sampler: GpuSampler,
    shader: GpuShader,
}

impl RenderTarget {
    pub fn new(render_api: &RenderApiResource, size: [u32; 2], should_interpolate: bool) -> Self {
        let core = render_api.core();

        let texture = render_api.create_texture(
            FilterMode::Nearest,
            size,
            &[],
            StandardTextureAssetMetadata {
                format: StandardTextureFormat::Rgba16Float,
                ..Default::default()
            },
        );

        let filter = match should_interpolate {
            true => FilterMode::Linear,
            false => FilterMode::Nearest,
        };
        let sampler = core.create_sampler(Some("Render Surface Sampler"), filter);

        let code = WgslComposer::with_engine_libraries()
            .compose("copy_texture.wgsl", include_str!("./assets/copy_texture.wgsl"), &[])
            .unwrap();

        let shader = core
            .create_shader(
                Some("copy_texture.wgsl"),
                &code,
                GpuShaderDesc {
                    topology: GpuPrimitiveTopology::TriangleList,
                    cull_mode: GpuCullMode::Back,
                    blend: GpuBlendState::REPLACE,
                    ..Default::default()
                },
            )
            .unwrap();

        Self {
            texture,
            should_interpolate,
            sampler,
            shader,
        }
    }

    pub fn is_matching(&self, size: [u32; 2], should_interpolate: bool) -> bool {
        self.texture.size() == size && self.should_interpolate == should_interpolate
    }

    pub fn render_to_surface(&self, render_api: &RenderApiResource) {
        let surface_size = render_api.size().map(|v| v as f32);
        let ([x, y], [width, height]) = aphyn_window::letterbox(self.texture.size(), surface_size);

        render_api.core().draw_to_surface(
            &GpuRenderPass {
                label: Some("surface blit"),
                shader: &self.shader,
                target: None,
                depth: None,
                bind_groups: &[&[
                    (
                        0,
                        GpuBinding::Texture {
                            texture: self.texture.texture(),
                            mip_level: None,
                            layer: None,
                        },
                    ),
                    (1, GpuBinding::Sampler(&self.sampler)),
                ]],
                vertex_buffers: &[],
                viewport: Some(GpuViewport {
                    x,
                    y,
                    width,
                    height,
                    min_depth: 0.0,
                    max_depth: 1.0,
                }),
                scissor: None,
            },
            GpuPassOps::Clear([0.0, 0.0, 0.0, 1.0]),
            0..3,
            0..1,
        );
    }
}
