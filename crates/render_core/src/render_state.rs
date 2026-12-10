use std::{collections::HashMap, sync::Arc};

use aphyn_ffi::FfiArc;
use aphyn_utils::index_version_collection::VersionCollection;

use crate::{
    BindGroupBinding, BindGroupEntries, BindGroupEntry, BindGroupLayoutEntries, BindGroupLayoutKeyEntry, GpuBindGroupLayouts,
    GpuShaderDesc, GpuTextureDimension, GpuTextureFormat, GpuTextureViewDimension, PipelineKey, ResourceKey, VertexAttributeEntry,
};

#[derive(Default)]
pub(crate) struct RenderApiState {
    pub cache: RenderApiCache,
    pub resources: RenderApiResources,
}

impl RenderApiState {
    pub fn release(&mut self, key: ResourceKey) {
        let Self { cache, resources } = self;

        match key {
            ResourceKey::Texture(id) => {
                resources.textures.remove(id);
            }
            ResourceKey::Sampler(id) => {
                resources.samplers.remove(id);
            }
            ResourceKey::Buffer(id) => {
                resources.buffers.remove(id);
            }
            ResourceKey::Shader(id) => {
                resources.shaders.remove(id);
                cache.pipelines.retain(|key, _| key.shader != id);
                return;
            }
            ResourceKey::ComputeShader(id) => {
                resources.compute_shaders.remove(id);
                return;
            }
        }

        cache
            .bind_groups
            .retain(|entries, _| !entries.entries.iter().any(|&(_, _, entry)| entry.refers_to(key)));
    }
}

#[derive(Default)]
pub(crate) struct RenderApiResources {
    pub textures: VersionCollection<TextureResource>,
    pub buffers: VersionCollection<BufferResource>,
    pub samplers: VersionCollection<SamplerResource>,
    pub shaders: VersionCollection<ShaderResource>,
    pub compute_shaders: VersionCollection<ComputeShaderResource>,
}

#[derive(Default)]
pub(crate) struct RenderApiCache {
    bind_group_layouts: HashMap<BindGroupLayoutEntries, wgpu::BindGroupLayout>,
    bind_groups: HashMap<BindGroupEntries, wgpu::BindGroup>,
    pipeline_layouts: HashMap<Vec<BindGroupLayoutEntries>, wgpu::PipelineLayout>,
    pipelines: HashMap<PipelineKey, Option<wgpu::RenderPipeline>>,
}

impl RenderApiCache {
    pub fn bind_group_layouts(&self) -> &HashMap<BindGroupLayoutEntries, wgpu::BindGroupLayout> {
        &self.bind_group_layouts
    }
    pub fn bind_groups(&self) -> &HashMap<BindGroupEntries, wgpu::BindGroup> {
        &self.bind_groups
    }
    pub fn pipeline_layouts(&self) -> &HashMap<Vec<BindGroupLayoutEntries>, wgpu::PipelineLayout> {
        &self.pipeline_layouts
    }
    pub fn pipelines(&self) -> &HashMap<PipelineKey, Option<wgpu::RenderPipeline>> {
        &self.pipelines
    }

    pub fn get_or_create_bind_group_layout(
        &mut self,
        device: &wgpu::Device,
        bindings: &[BindGroupLayoutKeyEntry],
    ) -> wgpu::BindGroupLayout {
        if let Some(layout) = self.bind_group_layouts.get(bindings) {
            return layout.clone();
        }

        // todo: reuse a single buffer
        let wgpu_bindings = bindings
            .iter()
            .copied()
            .map(|(i, ty)| wgpu::BindGroupLayoutEntry {
                count: None,
                visibility: ty.visibility(),
                binding: i as u32,
                ty: ty.to_wgpu(),
            })
            .collect::<Vec<_>>();

        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some(&bind_group_layout_name(bindings)),
            entries: &wgpu_bindings,
        });

        let owned_bindings = bindings.to_vec();
        self.bind_group_layouts
            .insert(BindGroupLayoutEntries::new(owned_bindings), layout.clone());

        layout
    }

    pub fn get_or_create_bind_group(
        &mut self,
        device: &wgpu::Device,
        resources: &RenderApiResources,
        bindings: &[BindGroupEntry],
    ) -> Option<wgpu::BindGroup> {
        if let Some(bind_group) = self.bind_groups.get(bindings) {
            return Some(bind_group.clone());
        }

        let binding_types = bindings.iter().map(|&(i, ty, _)| (i, ty)).collect::<Vec<_>>();
        let bind_group_layout = self.get_or_create_bind_group_layout(device, &binding_types);

        // todo: reuse a single buffer
        let wgpu_bindings = bindings
            .iter()
            .map(|&(i, _, binding)| {
                Some(wgpu::BindGroupEntry {
                    binding: i as u32,
                    resource: binding.to_wgpu(resources)?,
                })
            })
            .collect::<Option<Vec<_>>>()?;

        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some(&bind_group_name(resources, bindings)),
            entries: &wgpu_bindings,
            layout: &bind_group_layout,
        });

        let owned_bindings = bindings.to_vec();
        self.bind_groups
            .insert(BindGroupEntries { entries: owned_bindings }, bind_group.clone());

        Some(bind_group)
    }

    pub fn get_or_create_pipeline_layout(
        &mut self,
        device: &wgpu::Device,
        groups: &[Vec<BindGroupLayoutKeyEntry>],
    ) -> wgpu::PipelineLayout {
        let key = groups
            .iter()
            .map(|entries| BindGroupLayoutEntries::new(entries.clone()))
            .collect::<Vec<_>>();

        if let Some(layout) = self.pipeline_layouts.get(&key) {
            return layout.clone();
        }

        let bind_group_layouts = groups
            .iter()
            .map(|entries| self.get_or_create_bind_group_layout(device, entries))
            .collect::<Vec<_>>();
        let bind_group_layout_refs = bind_group_layouts.iter().map(Some).collect::<Vec<_>>();

        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some(&pipeline_layout_name(groups)),
            bind_group_layouts: &bind_group_layout_refs,
            immediate_size: 0,
        });

        self.pipeline_layouts.insert(key, layout.clone());

        layout
    }

    pub fn get_or_create_pipeline(
        &mut self,
        device: &wgpu::Device,
        resources: &RenderApiResources,
        key: PipelineKey,
    ) -> Option<wgpu::RenderPipeline> {
        if let Some(pipeline) = self.pipelines.get(&key) {
            return pipeline.clone();
        }

        let shader = resources.shaders.get(key.shader)?;
        let desc = &shader.desc;

        let layout = self.get_or_create_pipeline_layout(device, &shader.layout_keys);

        let vertex_attributes = key
            .vertex_buffers
            .iter()
            .map(|layout| layout.to_wgpu_attributes())
            .collect::<Vec<_>>();
        let vertex_buffers = key
            .vertex_buffers
            .iter()
            .zip(&vertex_attributes)
            .map(|(layout, attributes)| Some(layout.desc(attributes)))
            .collect::<Vec<_>>();

        let color_targets = key
            .target
            .map(|format| wgpu::ColorTargetState {
                format,
                blend: desc.blend.to_wgpu(),
                write_mask: desc.write_mask.to_wgpu(),
            })
            .into_iter()
            .map(Some)
            .collect::<Vec<_>>();

        let depth_stencil = key.depth.map(|format| wgpu::DepthStencilState {
            format: format.to_wgpu(),
            depth_write_enabled: Some(desc.depth_write),
            depth_compare: Some(desc.depth_compare.to_wgpu()),
            stencil: Default::default(),
            bias: Default::default(),
        });

        let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);

        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some(&pipeline_name(shader.label(), &key)),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &shader.module,
                entry_point: Some("vs_main"),
                buffers: &vertex_buffers,
                compilation_options: Default::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader.module,
                entry_point: Some("fs_main"),
                targets: &color_targets,
                compilation_options: Default::default(),
            }),
            primitive: wgpu::PrimitiveState {
                topology: desc.topology.to_wgpu(),
                strip_index_format: None,
                front_face: desc.front_face.to_wgpu(),
                cull_mode: desc.cull_mode.to_wgpu(),
                polygon_mode: wgpu::PolygonMode::Fill,
                unclipped_depth: false,
                conservative: false,
            },
            depth_stencil,
            multisample: wgpu::MultisampleState {
                count: 1,
                mask: !0,
                alpha_to_coverage_enabled: false,
            },
            multiview_mask: None,
            cache: None,
        });

        if let Some(err) = pollster::block_on(scope.pop()) {
            println!("failed to create render pipeline: {err}");
            self.pipelines.insert(key, None);
            return None;
        }

        self.pipelines.insert(key, Some(pipeline.clone()));

        Some(pipeline)
    }
}

#[derive(Clone)]
pub(crate) struct TextureResource {
    label: Option<String>,
    texture: wgpu::Texture,
    dimension: GpuTextureDimension,
    view: wgpu::TextureView,
    mip_views: Arc<[wgpu::TextureView]>,
    // single-layer D2 views of layered textures, empty for D2 textures; `layer_mip_views` is indexed `mip * layers + layer`
    layer_views: Arc<[wgpu::TextureView]>,
    layer_mip_views: Arc<[wgpu::TextureView]>,
    format: GpuTextureFormat,
    size: [usize; 2],
    mip_level_count: usize,
}

pub(crate) struct TextureResourceViews {
    pub view: wgpu::TextureView,
    pub mip_views: Vec<wgpu::TextureView>,
    pub layer_views: Vec<wgpu::TextureView>,
    pub layer_mip_views: Vec<wgpu::TextureView>,
}

impl TextureResource {
    pub fn new(
        label: Option<String>,
        texture: wgpu::Texture,
        dimension: GpuTextureDimension,
        views: TextureResourceViews,
        format: GpuTextureFormat,
        size: [usize; 2],
        mip_level_count: usize,
    ) -> Self {
        Self {
            label,
            texture,
            dimension,
            view: views.view,
            mip_views: views.mip_views.into(),
            layer_views: views.layer_views.into(),
            layer_mip_views: views.layer_mip_views.into(),
            format,
            size,
            mip_level_count,
        }
    }

    pub fn view(&self, mip_level: Option<usize>, layer: Option<usize>) -> Option<&wgpu::TextureView> {
        let layer = match (self.dimension, layer) {
            (GpuTextureDimension::D2, Some(0)) | (_, None) => None,
            (GpuTextureDimension::D2, Some(_)) => return None,
            (_, Some(layer)) if layer < self.dimension.layer_count() => Some(layer),
            _ => return None,
        };

        match (mip_level, layer) {
            (None, None) => Some(&self.view),
            (Some(mip_level), None) => self.mip_views.get(mip_level),
            (None, Some(layer)) => self.layer_views.get(layer),
            (Some(mip_level), Some(layer)) if mip_level < self.mip_level_count => {
                self.layer_mip_views.get(mip_level * self.dimension.layer_count() + layer)
            }
            _ => None,
        }
    }

    pub fn view_dimension(&self, layer: Option<usize>) -> GpuTextureViewDimension {
        match layer {
            Some(_) => GpuTextureViewDimension::D2,
            None => self.dimension.view_dimension(),
        }
    }

    pub fn attachment_view(&self, mip_level: usize, layer: usize) -> Option<&wgpu::TextureView> {
        self.view(Some(mip_level), Some(layer))
    }

    pub fn label(&self) -> Option<&str> {
        self.label.as_deref()
    }
    pub fn texture(&self) -> &wgpu::Texture {
        &self.texture
    }
    pub fn dimension(&self) -> GpuTextureDimension {
        self.dimension
    }
    pub fn format(&self) -> GpuTextureFormat {
        self.format
    }
    pub fn size(&self) -> [usize; 2] {
        self.size
    }
    pub fn mip_level_count(&self) -> usize {
        self.mip_level_count
    }
}

pub(crate) struct SamplerResource {
    label: Option<String>,
    sampler: wgpu::Sampler,
    comparison: bool,
}

impl SamplerResource {
    pub fn new(label: Option<String>, sampler: wgpu::Sampler, comparison: bool) -> Self {
        Self {
            label,
            sampler,
            comparison,
        }
    }
    pub fn label(&self) -> Option<&str> {
        self.label.as_deref()
    }
    pub fn sampler(&self) -> &wgpu::Sampler {
        &self.sampler
    }
    pub fn comparison(&self) -> bool {
        self.comparison
    }
}

pub(crate) struct ShaderResource {
    label: Option<String>,
    module: wgpu::ShaderModule,
    desc: GpuShaderDesc,
    bind_group_layouts: FfiArc<GpuBindGroupLayouts>,
    layout_keys: Vec<Vec<BindGroupLayoutKeyEntry>>,
    vertex_attributes: Vec<VertexAttributeEntry>,
}

impl ShaderResource {
    pub fn new(
        label: Option<String>,
        module: wgpu::ShaderModule,
        desc: GpuShaderDesc,
        bind_group_layouts: FfiArc<GpuBindGroupLayouts>,
        vertex_attributes: Vec<VertexAttributeEntry>,
    ) -> Self {
        Self {
            label,
            module,
            desc,
            layout_keys: crate::render_api::layout_keys(&bind_group_layouts),
            bind_group_layouts,
            vertex_attributes,
        }
    }

    pub fn label(&self) -> Option<&str> {
        self.label.as_deref()
    }
    pub fn module(&self) -> &wgpu::ShaderModule {
        &self.module
    }
    pub fn desc(&self) -> &GpuShaderDesc {
        &self.desc
    }
    pub fn bind_group_layouts(&self) -> &FfiArc<GpuBindGroupLayouts> {
        &self.bind_group_layouts
    }
    pub fn layout_keys(&self) -> &Vec<Vec<BindGroupLayoutKeyEntry>> {
        &self.layout_keys
    }
    pub fn vertex_attributes(&self) -> &Vec<VertexAttributeEntry> {
        &self.vertex_attributes
    }
}

pub(crate) struct ComputeShaderResource {
    pipeline: wgpu::ComputePipeline,
    layout_keys: Vec<Vec<BindGroupLayoutKeyEntry>>,
}

impl ComputeShaderResource {
    pub fn new(pipeline: wgpu::ComputePipeline, layout_keys: Vec<Vec<BindGroupLayoutKeyEntry>>) -> Self {
        Self { pipeline, layout_keys }
    }

    pub fn pipeline(&self) -> &wgpu::ComputePipeline {
        &self.pipeline
    }
    pub fn layout_keys(&self) -> &Vec<Vec<BindGroupLayoutKeyEntry>> {
        &self.layout_keys
    }
}

pub(crate) struct BufferResource {
    pub(crate) buffer: wgpu::Buffer,
    pub(crate) label: Option<String>,
}

fn layout_entries_name(entries: &[BindGroupLayoutKeyEntry]) -> String {
    let entries = entries.iter().map(|(i, ty)| format!("{i}: {ty:?}")).collect::<Vec<_>>();

    format!("[{}]", entries.join(", "))
}

fn quoted_label(label: Option<&str>, kind: &str) -> String {
    match label {
        Some(label) => format!("'{label}'"),
        None => kind.to_owned(),
    }
}

pub(crate) fn bind_group_layout_name(entries: &[BindGroupLayoutKeyEntry]) -> String {
    format!("bind group layout {}", layout_entries_name(entries))
}

pub(crate) fn pipeline_layout_name(groups: &[Vec<BindGroupLayoutKeyEntry>]) -> String {
    let groups = groups.iter().map(|entries| layout_entries_name(entries)).collect::<Vec<_>>();

    format!("pipeline layout [{}]", groups.join(", "))
}

pub(crate) fn bind_group_name(resources: &RenderApiResources, entries: &[BindGroupEntry]) -> String {
    let entries = entries
        .iter()
        .map(|&(i, _, binding)| {
            let resource = match binding {
                BindGroupBinding::Texture {
                    texture,
                    mip_level,
                    layer,
                } => {
                    let mut label = quoted_label(resources.textures.get(texture).and_then(TextureResource::label), "texture");

                    if let Some(mip_level) = mip_level {
                        label += &format!(" mip {mip_level}");
                    }
                    if let Some(layer) = layer {
                        label += &format!(" layer {layer}");
                    }

                    label
                }
                BindGroupBinding::Sampler(id) => {
                    quoted_label(resources.samplers.get(id).and_then(SamplerResource::label), "sampler")
                }
                BindGroupBinding::Buffer(id) => {
                    quoted_label(resources.buffers.get(id).and_then(|buffer| buffer.label.as_deref()), "buffer")
                }
            };

            format!("{i}: {resource}")
        })
        .collect::<Vec<_>>();

    format!("bind group [{}]", entries.join(", "))
}

pub(crate) fn compute_pipeline_name(shader_label: Option<&str>) -> String {
    format!("compute pipeline {}", quoted_label(shader_label, "shader"))
}

pub(crate) fn pipeline_name(shader_label: Option<&str>, key: &PipelineKey) -> String {
    let mut name = format!("render pipeline {}", quoted_label(shader_label, "shader"));

    if let Some(target) = key.target {
        name += &format!(" -> {target:?}");
    }
    if let Some(depth) = key.depth {
        name += &format!(", depth {depth:?}");
    }

    let vertex_buffers = key
        .vertex_buffers
        .iter()
        .map(|layout| {
            let entries = layout
                .entries()
                .iter()
                .map(|entry| format!("{}: {:?}", entry.location, entry.ty))
                .collect::<Vec<_>>();

            format!("[{}] {:?}", entries.join(", "), layout.step_mode())
        })
        .collect::<Vec<_>>();

    if !vertex_buffers.is_empty() {
        name += &format!(", vb [{}]", vertex_buffers.join(", "));
    }

    name
}
