use aphyn_utils::index_version_collection::VersionIndex;

use crate::{GpuScissor, GpuViewport};

#[repr(C)]
#[derive(Default, Copy, Clone, Debug, Hash, PartialEq, Eq)]
pub enum GpuSyncBatchingMode {
    #[default]
    Passes,
    CommandBuffers,
    QueueUploads,
    None,
}

impl GpuSyncBatchingMode {
    pub(crate) fn has_shared_encoder(self) -> bool {
        matches!(self, Self::Passes | Self::CommandBuffers)
    }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) struct AttachmentKey {
    pub texture: VersionIndex,
    pub mip_level: usize,
    pub layer: usize,
}

#[derive(Copy, Clone, Debug)]
pub(crate) struct RenderPassKey {
    pub target: Option<AttachmentKey>,
    pub depth: Option<AttachmentKey>,
    pub is_loading: bool,
    pub is_depth_read_only: bool,
    pub is_depth_bound: bool,
}

impl RenderPassKey {
    fn can_join(&self, open: &Self) -> bool {
        let is_depth_access_compatible = match (self.is_depth_read_only, open.is_depth_read_only) {
            (true, false) => !self.is_depth_bound,
            (false, true) => false,
            (true, true) | (false, false) => true,
        };

        self.is_loading && self.target == open.target && self.depth == open.depth && is_depth_access_compatible
    }
}

pub(crate) struct RenderPassDraw<'a> {
    pub pipeline: &'a wgpu::RenderPipeline,
    pub bind_groups: &'a [wgpu::BindGroup],
    pub vertex_buffers: &'a [wgpu::Buffer],
    pub index_buffer: Option<&'a wgpu::Buffer>,
    pub viewport: Option<GpuViewport>,
    pub scissor: Option<GpuScissor>,
}

// the state already set in a pass, so that setting it again can be skipped
pub(crate) struct RenderPassState {
    full_viewport: Option<GpuViewport>,
    full_scissor: Option<GpuScissor>,
    pipeline: Option<wgpu::RenderPipeline>,
    bind_groups: Vec<wgpu::BindGroup>,
    vertex_buffers: Vec<wgpu::Buffer>,
    index_buffer: Option<wgpu::Buffer>,
    viewport: Option<GpuViewport>,
    scissor: Option<GpuScissor>,
}

impl RenderPassState {
    pub fn new(attachment_size: Option<[usize; 2]>) -> Self {
        let full_viewport = attachment_size.map(|[width, height]| GpuViewport {
            x: 0.0,
            y: 0.0,
            width: width as f32,
            height: height as f32,
            min_depth: 0.0,
            max_depth: 1.0,
        });
        let full_scissor = attachment_size.map(|[width, height]| GpuScissor {
            x: 0,
            y: 0,
            width,
            height,
        });

        Self {
            full_viewport,
            full_scissor,
            pipeline: None,
            bind_groups: Vec::new(),
            vertex_buffers: Vec::new(),
            index_buffer: None,
            viewport: full_viewport,
            scissor: full_scissor,
        }
    }

    pub fn apply(&mut self, pass: &mut wgpu::RenderPass, draw: &RenderPassDraw) {
        if replace_if_changed(&mut self.pipeline, draw.pipeline) {
            pass.set_pipeline(draw.pipeline);
        }
        for (i, bind_group) in draw.bind_groups.iter().enumerate() {
            if replace_slot_if_changed(&mut self.bind_groups, i, bind_group) {
                pass.set_bind_group(i as u32, bind_group, &[]);
            }
        }
        for (i, buffer) in draw.vertex_buffers.iter().enumerate() {
            if replace_slot_if_changed(&mut self.vertex_buffers, i, buffer) {
                pass.set_vertex_buffer(i as u32, buffer.slice(..));
            }
        }
        if let Some(buffer) = draw.index_buffer
            && replace_if_changed(&mut self.index_buffer, buffer)
        {
            pass.set_index_buffer(buffer.slice(..), wgpu::IndexFormat::Uint32);
        }
        if let Some(viewport) = draw.viewport.or(self.full_viewport)
            && replace_if_changed(&mut self.viewport, &viewport)
        {
            pass.set_viewport(
                viewport.x,
                viewport.y,
                viewport.width,
                viewport.height,
                viewport.min_depth,
                viewport.max_depth,
            );
        }
        if let Some(scissor) = draw.scissor.or(self.full_scissor)
            && replace_if_changed(&mut self.scissor, &scissor)
        {
            pass.set_scissor_rect(
                scissor.x as u32,
                scissor.y as u32,
                scissor.width as u32,
                scissor.height as u32,
            );
        }
    }
}

#[derive(Default)]
pub(crate) struct ComputePassState {
    pipeline: Option<wgpu::ComputePipeline>,
    bind_groups: Vec<wgpu::BindGroup>,
}

impl ComputePassState {
    pub fn apply(&mut self, pass: &mut wgpu::ComputePass, pipeline: &wgpu::ComputePipeline, bind_groups: &[wgpu::BindGroup]) {
        if replace_if_changed(&mut self.pipeline, pipeline) {
            pass.set_pipeline(pipeline);
        }
        for (i, bind_group) in bind_groups.iter().enumerate() {
            if replace_slot_if_changed(&mut self.bind_groups, i, bind_group) {
                pass.set_bind_group(i as u32, bind_group, &[]);
            }
        }
    }
}

fn replace_if_changed<T: Clone + PartialEq>(current: &mut Option<T>, new: &T) -> bool {
    if current.as_ref() == Some(new) {
        return false;
    }

    *current = Some(new.clone());
    true
}

fn replace_slot_if_changed<T: Clone + PartialEq>(slots: &mut Vec<T>, i: usize, new: &T) -> bool {
    match slots.get_mut(i) {
        Some(current) if current == new => return false,
        Some(current) => *current = new.clone(),
        None => slots.push(new.clone()),
    }

    true
}

struct OpenRenderPass {
    pass: wgpu::RenderPass<'static>,
    key: RenderPassKey,
    state: RenderPassState,
}

struct OpenComputePass {
    pass: wgpu::ComputePass<'static>,
    state: ComputePassState,
}

enum OpenPass {
    Render(OpenRenderPass),
    Compute(OpenComputePass),
}

#[derive(Default)]
pub(crate) struct PendingCommands {
    pub mode: GpuSyncBatchingMode,
    // recorded into `encoder`, which is locked until the pass is dropped
    open_pass: Option<OpenPass>,
    encoder: Option<wgpu::CommandEncoder>,
    buffers: Vec<wgpu::CommandBuffer>,
    #[cfg(test)]
    pub begun_passes: usize,
}

impl PendingCommands {
    pub fn is_empty(&self) -> bool {
        self.encoder.is_none() && self.buffers.is_empty()
    }

    pub fn shared_encoder(&mut self, device: &wgpu::Device) -> &mut wgpu::CommandEncoder {
        self.open_pass = None;

        self.encoder.get_or_insert_with(|| {
            device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("aphyn batched command encoder"),
            })
        })
    }

    pub fn shared_render_pass(
        &mut self,
        device: &wgpu::Device,
        key: RenderPassKey,
        attachment_size: Option<[usize; 2]>,
        desc: &wgpu::RenderPassDescriptor,
    ) -> (&mut wgpu::RenderPass<'static>, &mut RenderPassState) {
        let open = match self.open_pass.take() {
            Some(OpenPass::Render(open)) if key.can_join(&open.key) => open,
            previous => {
                drop(previous);

                #[cfg(test)]
                {
                    self.begun_passes += 1;
                }

                OpenRenderPass {
                    pass: self
                        .shared_encoder(device)
                        .begin_render_pass(&wgpu::RenderPassDescriptor {
                            label: Some("aphyn batched render pass"),
                            ..desc.clone()
                        })
                        .forget_lifetime(),
                    key,
                    state: RenderPassState::new(attachment_size),
                }
            }
        };

        match self.open_pass.insert(OpenPass::Render(open)) {
            OpenPass::Render(open) => (&mut open.pass, &mut open.state),
            OpenPass::Compute(_) => unreachable!(),
        }
    }

    pub fn shared_compute_pass(&mut self, device: &wgpu::Device) -> (&mut wgpu::ComputePass<'static>, &mut ComputePassState) {
        let open = match self.open_pass.take() {
            Some(OpenPass::Compute(open)) => open,
            previous => {
                drop(previous);

                #[cfg(test)]
                {
                    self.begun_passes += 1;
                }

                OpenComputePass {
                    pass: self
                        .shared_encoder(device)
                        .begin_compute_pass(&wgpu::ComputePassDescriptor {
                            label: Some("aphyn batched compute pass"),
                            timestamp_writes: None,
                        })
                        .forget_lifetime(),
                    state: ComputePassState::default(),
                }
            }
        };

        match self.open_pass.insert(OpenPass::Compute(open)) {
            OpenPass::Compute(open) => (&mut open.pass, &mut open.state),
            OpenPass::Render(_) => unreachable!(),
        }
    }

    pub fn push_buffer(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, buffer: wgpu::CommandBuffer) -> bool {
        self.buffers.push(buffer);

        self.mode != GpuSyncBatchingMode::None || self.submit(device, queue)
    }

    // submits under the lock, so commands recorded by several threads reach the queue in recording order
    pub fn submit(&mut self, device: &wgpu::Device, queue: &wgpu::Queue) -> bool {
        if self.is_empty() {
            return true;
        }

        let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);

        self.open_pass = None;
        let batched = self.encoder.take().map(wgpu::CommandEncoder::finish);
        queue.submit(self.buffers.drain(..).chain(batched));

        if let Some(err) = pollster::block_on(scope.pop()) {
            println!("failed to submit commands: {err}");
            return false;
        }

        true
    }
}
