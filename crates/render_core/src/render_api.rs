// todo: update to the latest wgpu
// todo: use Results instead of Option / bool
// todo: refactor - decompose into smaller files.

use std::{
    borrow::Borrow,
    collections::HashSet,
    ffi::c_void,
    hash::Hash,
    num::NonZeroU64,
    ops::Range,
    ptr::NonNull,
    sync::{
        Arc, Mutex, Weak,
        atomic::{AtomicUsize, Ordering, fence},
    },
};

use aphyn_ffi::{FfiArc, FfiDroppable, FfiFnMutMut, FfiOption, FfiSliceRef, FfiStaticRef, FfiStrSliceRef, FfiString, FfiVec};
use aphyn_reflection::*;
use aphyn_serialization::*;
use aphyn_utils::index_version_collection::VersionIndex;
use wgpu::{
    LoadOp,
    rwh::{HasDisplayHandle, HasWindowHandle},
};

use crate::{
    BufferResource, ComputeShaderResource, RenderApiCache, RenderApiResources, RenderApiState, SamplerResource, ShaderResource,
    TextureResource, TextureResourceViews,
    buffers::{
        FfiBufferRef, GpuBufferRef, GpuBufferWriter, GpuDispatchIndirectArgs, GpuDispatchIndirectBuffer, GpuDrawIndexedIndirectArgs,
        GpuDrawIndirectArgs, GpuIndexBuffer, GpuIndexedIndirectBuffer, GpuIndirectBuffer, GpuUniformStorageBuffer, GpuVertexBuffer,
        GpuVertexBufferLayout, GpuVertexBufferLayoutEntryTy,
    },
    compute_pipeline_name,
    pending_commands::{
        AttachmentKey, ComputePassState, GpuSyncBatchingMode, PendingCommands, RenderPassDraw, RenderPassKey, RenderPassState,
    },
};

#[repr(C)]
#[derive(Copy, Clone, Debug, Hash, PartialEq, Eq, PartialOrd, Ord)]
pub enum GpuTextureSampleKind {
    Float,
    Sint,
    Uint,
    Depth,
}

#[repr(C)]
#[derive(Copy, Clone, Debug, Hash, PartialEq, Eq, PartialOrd, Ord)]
pub enum GpuStorageTextureAccess {
    WriteOnly,
    ReadOnly,
    ReadWrite,
}

#[repr(C)]
#[derive(Copy, Clone, Debug, Hash, PartialEq, Eq, PartialOrd, Ord)]
pub enum GpuBindingTy {
    Texture {
        sample_kind: GpuTextureSampleKind,
        dimension: GpuTextureViewDimension,
    },
    StorageTexture {
        format: GpuTextureFormat,
        access: GpuStorageTextureAccess,
        dimension: GpuTextureViewDimension,
    },
    Sampler,
    ComparisonSampler,
    UniformBuffer,
    StorageBuffer {
        read_only: bool,
    },
}

impl GpuBindingTy {
    pub(crate) fn to_wgpu(self) -> wgpu::BindingType {
        match self {
            Self::Texture { sample_kind, dimension } => wgpu::BindingType::Texture {
                sample_type: match sample_kind {
                    GpuTextureSampleKind::Float => wgpu::TextureSampleType::Float { filterable: true },
                    GpuTextureSampleKind::Sint => wgpu::TextureSampleType::Sint,
                    GpuTextureSampleKind::Uint => wgpu::TextureSampleType::Uint,
                    GpuTextureSampleKind::Depth => wgpu::TextureSampleType::Depth,
                },
                view_dimension: dimension.to_wgpu(),
                multisampled: false,
            },
            Self::StorageTexture {
                format,
                access,
                dimension,
            } => wgpu::BindingType::StorageTexture {
                access: match access {
                    GpuStorageTextureAccess::WriteOnly => wgpu::StorageTextureAccess::WriteOnly,
                    GpuStorageTextureAccess::ReadOnly => wgpu::StorageTextureAccess::ReadOnly,
                    GpuStorageTextureAccess::ReadWrite => wgpu::StorageTextureAccess::ReadWrite,
                },
                format: format.to_wgpu(),
                view_dimension: dimension.to_wgpu(),
            },
            Self::Sampler => wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
            Self::ComparisonSampler => wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Comparison),
            Self::UniformBuffer => wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            Self::StorageBuffer { read_only } => wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Storage { read_only },
                has_dynamic_offset: false,
                min_binding_size: None,
            },
        }
    }

    // every binding is visible to compute too, so render and compute shaders share layouts and bind groups
    pub(crate) fn visibility(self) -> wgpu::ShaderStages {
        match self {
            // writable storage in the vertex stage needs `Features::VERTEX_WRITABLE_STORAGE`
            Self::StorageBuffer { read_only: false }
            | Self::StorageTexture {
                access: GpuStorageTextureAccess::WriteOnly | GpuStorageTextureAccess::ReadWrite,
                ..
            } => wgpu::ShaderStages::FRAGMENT | wgpu::ShaderStages::COMPUTE,
            _ => wgpu::ShaderStages::VERTEX_FRAGMENT | wgpu::ShaderStages::COMPUTE,
        }
    }

    fn accepts(self, binding: BindGroupBinding, resources: &RenderApiResources) -> bool {
        match (self, binding) {
            (
                Self::Texture { sample_kind, dimension },
                BindGroupBinding::Texture {
                    texture,
                    mip_level,
                    layer,
                },
            ) => match resources.textures.get(texture) {
                Some(texture) => {
                    let is_kind_matching = match texture.format() {
                        GpuTextureFormat::Depth32Float => sample_kind == GpuTextureSampleKind::Depth,
                        _ => sample_kind == GpuTextureSampleKind::Float,
                    };

                    is_kind_matching && texture.view_dimension(layer) == dimension && texture.view(mip_level, layer).is_some()
                }
                None => false,
            },
            (
                Self::StorageTexture { format, dimension, .. },
                BindGroupBinding::Texture {
                    texture,
                    mip_level,
                    layer,
                },
            ) => match resources.textures.get(texture) {
                // storage bindings need a single-mip view
                Some(texture) => {
                    texture.format() == format
                        && (mip_level.is_some() || texture.mip_level_count() == 1)
                        && texture.view_dimension(layer) == dimension
                        && texture.view(mip_level, layer).is_some()
                }
                None => false,
            },
            (Self::Sampler | Self::ComparisonSampler, BindGroupBinding::Sampler(sampler)) => match resources.samplers.get(sampler) {
                Some(sampler) => sampler.comparison() == (self == Self::ComparisonSampler),
                None => false,
            },
            (Self::UniformBuffer | Self::StorageBuffer { .. }, BindGroupBinding::Buffer(buffer)) => {
                match resources.buffers.get(buffer) {
                    // wgpu reports empty bindings at bind group creation, outside any error scope
                    Some(buffer) => {
                        let usage = match self {
                            Self::UniformBuffer => wgpu::BufferUsages::UNIFORM,
                            _ => wgpu::BufferUsages::STORAGE,
                        };

                        buffer.buffer.size() > 0 && buffer.buffer.usage().contains(usage)
                    }
                    None => false,
                }
            }
            _ => false,
        }
    }
}

pub(crate) type BindGroupLayoutKeyEntry = (usize, GpuBindingTy);

#[repr(C)]
#[derive(Copy, Clone, Debug, Hash, PartialEq, Eq, PartialOrd, Ord)]
pub enum GpuBufferMemberTy {
    Float,
    Float2,
    Float3,
    Float4,
    Int,
    Int2,
    Int3,
    Int4,
    UInt,
    UInt2,
    UInt3,
    UInt4,
    Float2x2,
    Float3x3,
    Float4x4,
    Other,
}

#[repr(C)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GpuBufferMember {
    pub name: FfiString,
    pub offset: usize,
    pub ty: GpuBufferMemberTy,
}

#[repr(C)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GpuBindGroupLayoutEntry {
    pub binding: usize,
    pub ty: GpuBindingTy,
    // buffer bindings only: the reflected size and the members of a struct-typed buffer
    pub size: usize,
    pub members: FfiVec<GpuBufferMember>,
}

impl GpuBindGroupLayoutEntry {
    pub fn member(&self, name: &str) -> Option<&GpuBufferMember> {
        self.members.iter().find(|member| member.name.as_str() == name)
    }
}

pub type GpuBindGroupLayouts = FfiVec<FfiVec<GpuBindGroupLayoutEntry>>;

pub(crate) fn layout_keys(layouts: &GpuBindGroupLayouts) -> Vec<Vec<BindGroupLayoutKeyEntry>> {
    layouts
        .iter()
        .map(|entries| entries.iter().map(|entry| (entry.binding, entry.ty)).collect())
        .collect()
}

#[derive(Debug, Hash, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct BindGroupLayoutEntries {
    entries: Vec<BindGroupLayoutKeyEntry>,
}

impl Borrow<[BindGroupLayoutKeyEntry]> for BindGroupLayoutEntries {
    fn borrow(&self) -> &[BindGroupLayoutKeyEntry] {
        &self.entries
    }
}

impl BindGroupLayoutEntries {
    pub fn new(entries: Vec<BindGroupLayoutKeyEntry>) -> Self {
        Self { entries }
    }

    pub fn entries(&self) -> &Vec<BindGroupLayoutKeyEntry> {
        &self.entries
    }
}

#[derive(Copy, Clone, Debug, Hash, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum BindGroupBinding {
    Texture {
        texture: VersionIndex,
        mip_level: Option<usize>,
        layer: Option<usize>,
    },
    Sampler(VersionIndex),
    Buffer(VersionIndex),
}

impl BindGroupBinding {
    pub(crate) fn refers_to(self, key: ResourceKey) -> bool {
        match (self, key) {
            (Self::Texture { texture: id, .. }, ResourceKey::Texture(key_id))
            | (Self::Sampler(id), ResourceKey::Sampler(key_id))
            | (Self::Buffer(id), ResourceKey::Buffer(key_id)) => id == key_id,
            _ => false,
        }
    }

    pub(crate) fn to_wgpu<'a>(self, resources: &'a RenderApiResources) -> Option<wgpu::BindingResource<'a>> {
        Some(match self {
            Self::Texture {
                texture,
                mip_level,
                layer,
            } => wgpu::BindingResource::TextureView(resources.textures.get(texture)?.view(mip_level, layer)?),
            Self::Sampler(sampler) => wgpu::BindingResource::Sampler(resources.samplers.get(sampler)?.sampler()),
            Self::Buffer(buffer) => resources.buffers.get(buffer)?.buffer.as_entire_binding(),
        })
    }
}

pub(crate) type BindGroupEntry = (usize, GpuBindingTy, BindGroupBinding);

#[derive(Debug, Hash, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct BindGroupEntries {
    pub(crate) entries: Vec<BindGroupEntry>,
}

impl Borrow<[BindGroupEntry]> for BindGroupEntries {
    fn borrow(&self) -> &[BindGroupEntry] {
        &self.entries
    }
}

pub(crate) type VertexAttributeEntry = (usize, GpuVertexBufferLayoutEntryTy);

#[derive(Clone, Debug, Hash, PartialEq, Eq)]
pub(crate) struct PipelineKey {
    pub(crate) shader: VersionIndex,
    pub(crate) target: Option<wgpu::TextureFormat>,
    pub(crate) depth: Option<GpuTextureFormat>,
    pub(crate) vertex_buffers: Vec<GpuVertexBufferLayout>,
}

struct RenderSurface {
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    size: [usize; 2],
    present_modes: Vec<wgpu::PresentMode>,
}

impl RenderSurface {
    fn configure(&self, device: &wgpu::Device) {
        self.surface.configure(device, &self.config);
    }
}

struct SurfaceDrawTarget<'a> {
    view: &'a wgpu::TextureView,
    format: wgpu::TextureFormat,
    size: [usize; 2],
    ops: GpuPassOps<[f32; 4]>,
}

#[repr(C)]
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum ResourceKey {
    Texture(VersionIndex),
    Sampler(VersionIndex),
    Buffer(VersionIndex),
    Shader(VersionIndex),
    ComputeShader(VersionIndex),
}

#[repr(C)]
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub struct GpuResourceId(pub(crate) ResourceKey);

pub(crate) struct ResourceGuard {
    state: Weak<Mutex<RenderApiState>>,
    key: ResourceKey,
}

impl Drop for ResourceGuard {
    fn drop(&mut self) {
        let Some(state) = self.state.upgrade() else {
            return;
        };

        // a poisoned lock means this drop may be unwinding, and panicking again would abort
        if let Ok(mut state) = state.lock() {
            state.release(self.key);
        }
    }
}

// todo: use Arc instead
#[repr(C)]
struct SharedResourceGuardHeader {
    strong: AtomicUsize,
    drop_fn: unsafe extern "C-unwind" fn(*mut SharedResourceGuardHeader),
    guard: ResourceGuard,
}

#[repr(C)]
pub(crate) struct SharedResourceGuard {
    header: NonNull<SharedResourceGuardHeader>,
}

unsafe impl Send for SharedResourceGuard {}
unsafe impl Sync for SharedResourceGuard {}

impl SharedResourceGuard {
    fn new(guard: ResourceGuard) -> Self {
        unsafe extern "C-unwind" fn drop_header(header: *mut SharedResourceGuardHeader) {
            unsafe { drop(Box::from_raw(header)) }
        }

        let header = Box::new(SharedResourceGuardHeader {
            strong: AtomicUsize::new(1),
            drop_fn: drop_header,
            guard,
        });

        Self {
            header: NonNull::from(Box::leak(header)),
        }
    }
}

impl Clone for SharedResourceGuard {
    fn clone(&self) -> Self {
        let old_count = unsafe { self.header.as_ref() }.strong.fetch_add(1, Ordering::Relaxed);

        // like `Arc`, abort before the count can overflow
        if old_count > isize::MAX as usize {
            std::process::abort();
        }

        Self { header: self.header }
    }
}

impl Drop for SharedResourceGuard {
    fn drop(&mut self) {
        let header = self.header.as_ptr();

        unsafe {
            if (*header).strong.fetch_sub(1, Ordering::Release) != 1 {
                return;
            }

            fence(Ordering::Acquire);

            ((*header).drop_fn)(header);
        }
    }
}

fn parse_shader(wgsl: &str) -> Option<naga::Module> {
    match naga::front::wgsl::parse_str(wgsl) {
        Ok(module) => Some(module),
        Err(error) => {
            println!("failed to parse shader: {}", error.emit_to_string(wgsl));
            None
        }
    }
}

fn reflect_vertex_attributes(module: &naga::Module) -> Option<Vec<VertexAttributeEntry>> {
    let Some(entry_point) = module
        .entry_points
        .iter()
        .find(|entry_point| entry_point.stage == naga::ShaderStage::Vertex && entry_point.name == "vs_main")
    else {
        println!("shader has no vs_main vertex entry point");
        return None;
    };

    let mut attributes = Vec::new();

    for argument in &entry_point.function.arguments {
        match (&argument.binding, &module.types[argument.ty].inner) {
            (Some(binding), _) => push_vertex_attribute(module, &mut attributes, binding, argument.ty)?,
            (None, naga::TypeInner::Struct { members, .. }) => {
                for member in members {
                    if let Some(binding) = &member.binding {
                        push_vertex_attribute(module, &mut attributes, binding, member.ty)?;
                    }
                }
            }
            (None, _) => {}
        }
    }

    attributes.sort();

    Some(attributes)
}

fn push_vertex_attribute(
    module: &naga::Module,
    attributes: &mut Vec<VertexAttributeEntry>,
    binding: &naga::Binding,
    ty: naga::Handle<naga::Type>,
) -> Option<()> {
    let naga::Binding::Location { location, .. } = binding else {
        return Some(());
    };

    let Some(ty) = vertex_attribute_ty(&module.types[ty].inner) else {
        println!("unsupported vertex attribute type @location({location})");
        return None;
    };

    attributes.push((*location as usize, ty));

    Some(())
}

fn vertex_attribute_ty(ty: &naga::TypeInner) -> Option<GpuVertexBufferLayoutEntryTy> {
    let (scalar, size) = match ty {
        naga::TypeInner::Scalar(scalar) => (*scalar, 1),
        naga::TypeInner::Vector { size, scalar } => (*scalar, *size as usize),
        _ => return None,
    };

    if scalar.width != 4 {
        return None;
    }

    Some(match (scalar.kind, size) {
        (naga::ScalarKind::Float, 1) => GpuVertexBufferLayoutEntryTy::Float,
        (naga::ScalarKind::Float, 2) => GpuVertexBufferLayoutEntryTy::Float2,
        (naga::ScalarKind::Float, 3) => GpuVertexBufferLayoutEntryTy::Float3,
        (naga::ScalarKind::Float, 4) => GpuVertexBufferLayoutEntryTy::Float4,
        (naga::ScalarKind::Uint, 1) => GpuVertexBufferLayoutEntryTy::UInt,
        (naga::ScalarKind::Uint, 2) => GpuVertexBufferLayoutEntryTy::UInt2,
        (naga::ScalarKind::Uint, 3) => GpuVertexBufferLayoutEntryTy::UInt3,
        (naga::ScalarKind::Uint, 4) => GpuVertexBufferLayoutEntryTy::UInt4,
        (naga::ScalarKind::Sint, 1) => GpuVertexBufferLayoutEntryTy::Int,
        (naga::ScalarKind::Sint, 2) => GpuVertexBufferLayoutEntryTy::Int2,
        (naga::ScalarKind::Sint, 3) => GpuVertexBufferLayoutEntryTy::Int3,
        (naga::ScalarKind::Sint, 4) => GpuVertexBufferLayoutEntryTy::Int4,
        _ => return None,
    })
}

fn check_stage_interface(module: &naga::Module) -> Option<()> {
    let find_entry_point = |stage, name| {
        module
            .entry_points
            .iter()
            .find(|entry_point| entry_point.stage == stage && entry_point.name == name)
    };

    let Some(vertex) = find_entry_point(naga::ShaderStage::Vertex, "vs_main") else {
        println!("shader has no vs_main vertex entry point");
        return None;
    };
    let Some(fragment) = find_entry_point(naga::ShaderStage::Fragment, "fs_main") else {
        println!("shader has no fs_main fragment entry point");
        return None;
    };

    let mut outputs = Vec::new();

    if let Some(result) = &vertex.function.result {
        push_stage_locations(module, &mut outputs, result.binding.as_ref(), result.ty);
    }

    let mut inputs = Vec::new();

    for argument in &fragment.function.arguments {
        push_stage_locations(module, &mut inputs, argument.binding.as_ref(), argument.ty);
    }

    for (location, ty) in inputs {
        match outputs.iter().find(|&&(output_location, _)| output_location == location) {
            None => {
                println!("fs_main reads @location({location}), which vs_main does not output");
                return None;
            }
            Some(&(_, output_ty)) if output_ty != ty => {
                println!("fs_main reads @location({location}) with a different type than vs_main outputs");
                return None;
            }
            Some(_) => {}
        }
    }

    Some(())
}

fn push_stage_locations<'a>(
    module: &'a naga::Module,
    locations: &mut Vec<(u32, &'a naga::TypeInner)>,
    binding: Option<&naga::Binding>,
    ty: naga::Handle<naga::Type>,
) {
    match (binding, &module.types[ty].inner) {
        (Some(naga::Binding::Location { location, .. }), inner) => locations.push((*location, inner)),
        (None, naga::TypeInner::Struct { members, .. }) => {
            for member in members {
                if let Some(naga::Binding::Location { location, .. }) = &member.binding {
                    locations.push((*location, &module.types[member.ty].inner));
                }
            }
        }
        _ => {}
    }
}

fn vertex_layouts_satisfy_attributes(attributes: &[VertexAttributeEntry], layouts: &[&GpuVertexBufferLayout]) -> bool {
    let entries = layouts.iter().flat_map(|layout| layout.entries()).collect::<Vec<_>>();

    let has_duplicates = entries
        .iter()
        .enumerate()
        .any(|(i, entry)| entries[..i].iter().any(|other| other.location == entry.location));

    !has_duplicates
        && attributes
            .iter()
            .all(|&(location, ty)| entries.iter().any(|entry| entry.location == location && entry.ty == ty))
}

fn used_globals(module: &naga::Module, entry_points: &[&str]) -> HashSet<naga::Handle<naga::GlobalVariable>> {
    fn collect_calls(block: &naga::Block, calls: &mut Vec<naga::Handle<naga::Function>>) {
        for statement in block.iter() {
            match statement {
                naga::Statement::Block(inner) => collect_calls(inner, calls),
                naga::Statement::If { accept, reject, .. } => {
                    collect_calls(accept, calls);
                    collect_calls(reject, calls);
                }
                naga::Statement::Switch { cases, .. } => cases.iter().for_each(|case| collect_calls(&case.body, calls)),
                naga::Statement::Loop { body, continuing, .. } => {
                    collect_calls(body, calls);
                    collect_calls(continuing, calls);
                }
                naga::Statement::Call { function, .. } => calls.push(*function),
                _ => {}
            }
        }
    }

    let mut used = HashSet::new();
    let mut visited = HashSet::new();
    let mut pending = Vec::new();

    let mut visit = |function: &naga::Function, pending: &mut Vec<naga::Handle<naga::Function>>| {
        for (_, expression) in function.expressions.iter() {
            if let naga::Expression::GlobalVariable(global) = expression {
                used.insert(*global);
            }
        }
        collect_calls(&function.body, pending);
    };

    for entry_point in module
        .entry_points
        .iter()
        .filter(|entry_point| entry_points.contains(&entry_point.name.as_str()))
    {
        visit(&entry_point.function, &mut pending);
    }

    while let Some(function) = pending.pop() {
        if visited.insert(function) {
            visit(&module.functions[function], &mut pending);
        }
    }

    used
}

fn reflect_bind_group_layouts(module: &naga::Module, entry_points: &[&str]) -> Option<GpuBindGroupLayouts> {
    let used = used_globals(module, entry_points);
    let mut groups = Vec::<Vec<GpuBindGroupLayoutEntry>>::new();

    for (handle, global) in module.global_variables.iter() {
        let Some(binding) = &global.binding else {
            continue;
        };

        if !used.contains(&handle) {
            continue;
        }

        let ty = match global.space {
            naga::AddressSpace::Uniform => GpuBindingTy::UniformBuffer,
            naga::AddressSpace::Storage { access } => GpuBindingTy::StorageBuffer {
                read_only: !access.contains(naga::StorageAccess::STORE),
            },
            naga::AddressSpace::Handle => match &module.types[global.ty].inner {
                naga::TypeInner::Sampler { comparison: false } => GpuBindingTy::Sampler,
                naga::TypeInner::Sampler { comparison: true } => GpuBindingTy::ComparisonSampler,
                naga::TypeInner::Image { dim, arrayed, class } => {
                    let dimension = match (dim, arrayed) {
                        (naga::ImageDimension::D2, false) => GpuTextureViewDimension::D2,
                        (naga::ImageDimension::D2, true) => GpuTextureViewDimension::D2Array,
                        (naga::ImageDimension::Cube, false) => GpuTextureViewDimension::Cube,
                        _ => return unsupported_binding(binding),
                    };

                    match class {
                        naga::ImageClass::Sampled { kind, multi: false } => GpuBindingTy::Texture {
                            sample_kind: match kind {
                                naga::ScalarKind::Float => GpuTextureSampleKind::Float,
                                naga::ScalarKind::Sint => GpuTextureSampleKind::Sint,
                                naga::ScalarKind::Uint => GpuTextureSampleKind::Uint,
                                _ => return unsupported_binding(binding),
                            },
                            dimension,
                        },
                        naga::ImageClass::Depth { multi: false } => GpuBindingTy::Texture {
                            sample_kind: GpuTextureSampleKind::Depth,
                            dimension,
                        },
                        naga::ImageClass::Storage { format, access } => match storage_texture_ty(*format, *access, dimension) {
                            Some(ty) => ty,
                            None => return unsupported_binding(binding),
                        },
                        _ => return unsupported_binding(binding),
                    }
                }
                _ => return unsupported_binding(binding),
            },
            _ => return unsupported_binding(binding),
        };

        let (size, members) = match ty {
            GpuBindingTy::UniformBuffer | GpuBindingTy::StorageBuffer { .. } => reflect_buffer_members(module, global.ty),
            _ => (0, FfiVec::new()),
        };

        let group = binding.group as usize;

        if groups.len() <= group {
            groups.resize_with(group + 1, Vec::new);
        }

        groups[group].push(GpuBindGroupLayoutEntry {
            binding: binding.binding as usize,
            ty,
            size,
            members,
        });
    }

    for entries in &mut groups {
        entries.sort_by_key(|entry| entry.binding);
    }

    Some(groups.into_iter().map(FfiVec::from).collect())
}

fn reflect_buffer_members(module: &naga::Module, ty: naga::Handle<naga::Type>) -> (usize, FfiVec<GpuBufferMember>) {
    let inner = &module.types[ty].inner;
    let size = inner.size(module.to_ctx()) as usize;

    let members = match inner {
        naga::TypeInner::Struct { members, .. } => members
            .iter()
            .filter_map(|member| {
                Some(GpuBufferMember {
                    name: member.name.as_deref()?.into(),
                    offset: member.offset as usize,
                    ty: buffer_member_ty(&module.types[member.ty].inner),
                })
            })
            .collect(),
        _ => FfiVec::new(),
    };

    (size, members)
}

fn buffer_member_ty(ty: &naga::TypeInner) -> GpuBufferMemberTy {
    use GpuBufferMemberTy as T;

    let scalar_ty = |scalar: naga::Scalar, size: usize| {
        if scalar.width != 4 {
            return T::Other;
        }

        match (scalar.kind, size) {
            (naga::ScalarKind::Float, 1) => T::Float,
            (naga::ScalarKind::Float, 2) => T::Float2,
            (naga::ScalarKind::Float, 3) => T::Float3,
            (naga::ScalarKind::Float, 4) => T::Float4,
            (naga::ScalarKind::Sint, 1) => T::Int,
            (naga::ScalarKind::Sint, 2) => T::Int2,
            (naga::ScalarKind::Sint, 3) => T::Int3,
            (naga::ScalarKind::Sint, 4) => T::Int4,
            (naga::ScalarKind::Uint, 1) => T::UInt,
            (naga::ScalarKind::Uint, 2) => T::UInt2,
            (naga::ScalarKind::Uint, 3) => T::UInt3,
            (naga::ScalarKind::Uint, 4) => T::UInt4,
            _ => T::Other,
        }
    };

    match ty {
        naga::TypeInner::Scalar(scalar) => scalar_ty(*scalar, 1),
        naga::TypeInner::Vector { size, scalar } => scalar_ty(*scalar, *size as usize),
        naga::TypeInner::Matrix { columns, rows, scalar } if scalar.width == 4 && columns == rows => match columns {
            naga::VectorSize::Bi => T::Float2x2,
            naga::VectorSize::Tri => T::Float3x3,
            naga::VectorSize::Quad => T::Float4x4,
        },
        _ => T::Other,
    }
}

fn storage_texture_ty(
    format: naga::StorageFormat,
    access: naga::StorageAccess,
    dimension: GpuTextureViewDimension,
) -> Option<GpuBindingTy> {
    if dimension == GpuTextureViewDimension::Cube {
        return None;
    }

    let format = match format {
        naga::StorageFormat::Rgba8Unorm => GpuTextureFormat::Rgba8Unorm,
        naga::StorageFormat::Rgba16Float => GpuTextureFormat::Rgba16Float,
        naga::StorageFormat::R32Float => GpuTextureFormat::R32Float,
        _ => return None,
    };

    let access = match (
        access.contains(naga::StorageAccess::LOAD),
        access.contains(naga::StorageAccess::STORE),
    ) {
        (true, true) => GpuStorageTextureAccess::ReadWrite,
        (true, false) => GpuStorageTextureAccess::ReadOnly,
        _ => GpuStorageTextureAccess::WriteOnly,
    };

    // read_write is only portable for r32 formats, and a failing layout would panic outside an error scope
    if access == GpuStorageTextureAccess::ReadWrite && format != GpuTextureFormat::R32Float {
        return None;
    }

    Some(GpuBindingTy::StorageTexture {
        format,
        access,
        dimension,
    })
}

fn reflect_workgroup_size(module: &naga::Module) -> Option<[usize; 3]> {
    let Some(entry_point) = module
        .entry_points
        .iter()
        .find(|entry_point| entry_point.stage == naga::ShaderStage::Compute && entry_point.name == "cs_main")
    else {
        println!("shader has no cs_main compute entry point");
        return None;
    };

    Some(entry_point.workgroup_size.map(|size| size as usize))
}

fn layer_origin(layer: usize) -> wgpu::Origin3d {
    wgpu::Origin3d {
        x: 0,
        y: 0,
        z: layer as u32,
    }
}

fn unsupported_binding<T>(binding: &naga::ResourceBinding) -> Option<T> {
    println!(
        "unsupported shader binding @group({}) @binding({})",
        binding.group, binding.binding
    );
    None
}

fn create_instance(display: Option<Box<dyn wgpu::wgt::WgpuHasDisplayHandle>>) -> wgpu::Instance {
    let mut desc = match display {
        Some(display) => wgpu::InstanceDescriptor::new_with_display_handle(display),
        None => wgpu::InstanceDescriptor::new_without_display_handle(),
    };
    desc.backends = wgpu::Backends::PRIMARY.with_env();
    desc.flags = wgpu::InstanceFlags::from_env_or_default();

    wgpu::Instance::new(desc)
}

// `WgpuHasDisplayHandle` needs `Debug`, which the window type is not required to implement
struct SharedWindow<W>(Arc<W>);

impl<W> Clone for SharedWindow<W> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl<W> std::fmt::Debug for SharedWindow<W> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SharedWindow")
    }
}

impl<W: HasWindowHandle> HasWindowHandle for SharedWindow<W> {
    fn window_handle(&self) -> Result<wgpu::rwh::WindowHandle<'_>, wgpu::rwh::HandleError> {
        self.0.window_handle()
    }
}

impl<W: HasDisplayHandle> HasDisplayHandle for SharedWindow<W> {
    fn display_handle(&self) -> Result<wgpu::rwh::DisplayHandle<'_>, wgpu::rwh::HandleError> {
        self.0.display_handle()
    }
}

fn request_adapter(instance: &wgpu::Instance, surface: Option<&wgpu::Surface>) -> Option<wgpu::Adapter> {
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::from_env().unwrap_or_else(|| wgpu::PowerPreference::HighPerformance),
        compatible_surface: surface,
        force_fallback_adapter: false,
        apply_limit_buckets: false,
    }));

    match adapter {
        Ok(adapter) => Some(adapter),
        Err(err) => {
            println!("failed to request adapter: {err}");
            None
        }
    }
}

const PREFERRED_MAX_STORAGE_TEXTURES_PER_SHADER_STAGE: u32 = 6;

fn supports_indirect_draws(adapter: &wgpu::Adapter) -> bool {
    adapter
        .get_downlevel_capabilities()
        .flags
        .contains(wgpu::DownlevelFlags::INDIRECT_EXECUTION)
}

fn is_debug_groups_env_set() -> bool {
    std::env::var("APHYN_RENDER_DEBUG_GROUPS").is_ok_and(|value| value == "1" || value == "true")
}

fn request_device(adapter: &wgpu::Adapter) -> Option<(wgpu::Device, wgpu::Queue)> {
    let mut required_limits = wgpu::Limits::default();

    if adapter.limits().max_storage_textures_per_shader_stage >= PREFERRED_MAX_STORAGE_TEXTURES_PER_SHADER_STAGE {
        required_limits.max_storage_textures_per_shader_stage = PREFERRED_MAX_STORAGE_TEXTURES_PER_SHADER_STAGE;
    }

    let device = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        // without it, sampling an `R32Float` texture fails validation
        // todo: request INDIRECT_FIRST_INSTANCE when the adapter has it, so indirect args may use first_instance
        required_features: adapter.features() & wgpu::Features::FLOAT32_FILTERABLE,
        required_limits,
        label: None,
        memory_hints: wgpu::MemoryHints::Performance,
        ..Default::default()
    }));

    match device {
        Ok(device) => Some(device),
        Err(err) => {
            println!("failed to request device: {err}");
            None
        }
    }
}

struct RenderApiInner {
    device: wgpu::Device,
    queue: wgpu::Queue,
    // lock order: surface, then state
    surface: Option<Mutex<RenderSurface>>,
    // held only for lookups and cache updates, never while encoding or waiting for the GPU
    state: Arc<Mutex<RenderApiState>>,
    // never locked while `state` is held
    commands: Mutex<PendingCommands>,
    supports_indirect_draws: bool,
    has_debug_groups: bool,
}

impl RenderApiInner {
    fn new(window: impl HasWindowHandle + HasDisplayHandle + Send + Sync + 'static, size: [usize; 2]) -> Option<Self> {
        let size = size.map(|x| x.max(1));

        let window = SharedWindow(Arc::new(window));
        let instance = create_instance(Some(Box::new(window.clone())));

        let surface = match instance.create_surface(window) {
            Ok(surface) => surface,
            Err(err) => {
                println!("failed to create surface: {err}");
                return None;
            }
        };

        let adapter = request_adapter(&instance, Some(&surface))?;
        {
            let adapter_info = adapter.get_info();
            println!(
                "GPU: {} - {:?} - {}",
                adapter_info.backend, adapter_info.device_type, adapter_info.name
            );
        }
        let (device, queue) = request_device(&adapter)?;
        let supports_indirect_draws = supports_indirect_draws(&adapter);

        let capabilities = surface.get_capabilities(&adapter);

        let format = capabilities
            .formats
            .iter()
            .copied()
            .find(|format| format.is_srgb())
            .or(capabilities.formats.first().copied())?;

        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format,
            color_space: wgpu::SurfaceColorSpace::Auto,
            width: size[0] as u32,
            height: size[1] as u32,
            // always supported; `set_vsync` picks another one
            present_mode: wgpu::PresentMode::Fifo,
            alpha_mode: *capabilities.alpha_modes.first()?,
            view_formats: vec![],
            desired_maximum_frame_latency: 2,
        };

        surface.configure(&device, &config);

        Some(Self {
            device,
            queue,
            surface: Some(Mutex::new(RenderSurface {
                surface,
                config,
                size,
                present_modes: capabilities.present_modes,
            })),
            state: Default::default(),
            commands: Default::default(),
            supports_indirect_draws,
            has_debug_groups: is_debug_groups_env_set(),
        })
    }

    fn new_headless() -> Option<Self> {
        let adapter = request_adapter(&create_instance(None), None)?;
        let (device, queue) = request_device(&adapter)?;

        Some(Self {
            supports_indirect_draws: supports_indirect_draws(&adapter),
            device,
            queue,
            surface: None,
            state: Default::default(),
            commands: Default::default(),
            has_debug_groups: is_debug_groups_env_set(),
        })
    }

    fn sync_batching_mode(&self) -> GpuSyncBatchingMode {
        self.commands.lock().unwrap().mode
    }

    fn set_sync_batching_mode(&self, mode: GpuSyncBatchingMode) {
        let mut commands = self.commands.lock().unwrap();

        if commands.mode != mode {
            commands.submit(&self.device, &self.queue);
            commands.mode = mode;
        }
    }

    fn flush(&self) -> bool {
        self.commands.lock().unwrap().submit(&self.device, &self.queue)
    }

    fn record(&self, error_context: &str, encode: impl FnOnce(&mut wgpu::CommandEncoder)) -> bool {
        {
            let mut commands = self.commands.lock().unwrap();

            if commands.mode.has_shared_encoder() {
                // wgpu reports errors of a shared encoder only when it is finished, at the flush
                encode(commands.shared_encoder(&self.device));
                return true;
            }
        }

        let scope = self.device.push_error_scope(wgpu::ErrorFilter::Validation);

        let mut encoder = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("aphyn command encoder"),
        });
        encode(&mut encoder);
        let buffer = encoder.finish();

        if let Some(err) = pollster::block_on(scope.pop()) {
            println!("{error_context}: {err}");
            return false;
        }

        self.commands.lock().unwrap().push_buffer(&self.device, &self.queue, buffer)
    }

    // a pass without a key is never shared with other operations
    fn record_render_pass(
        &self,
        error_context: &str,
        key: Option<RenderPassKey>,
        attachment_size: Option<[usize; 2]>,
        desc: &wgpu::RenderPassDescriptor,
        encode: impl FnOnce(&mut wgpu::RenderPass, &mut RenderPassState),
    ) -> bool {
        if let Some(key) = key {
            let mut commands = self.commands.lock().unwrap();

            if commands.mode == GpuSyncBatchingMode::Passes {
                let (pass, state) = commands.shared_render_pass(&self.device, key, attachment_size, desc);

                if self.has_debug_groups {
                    pass.push_debug_group(desc.label.unwrap_or_default());
                }
                encode(pass, state);
                if self.has_debug_groups {
                    pass.pop_debug_group();
                }

                return true;
            }
        }

        self.record(error_context, |encoder| {
            encode(
                &mut encoder.begin_render_pass(desc),
                &mut RenderPassState::new(attachment_size),
            );
        })
    }

    fn record_compute_pass(
        &self,
        error_context: &str,
        label: &str,
        encode: impl FnOnce(&mut wgpu::ComputePass, &mut ComputePassState),
    ) -> bool {
        {
            let mut commands = self.commands.lock().unwrap();

            if commands.mode == GpuSyncBatchingMode::Passes {
                let (pass, state) = commands.shared_compute_pass(&self.device);

                if self.has_debug_groups {
                    pass.push_debug_group(label);
                }
                encode(pass, state);
                if self.has_debug_groups {
                    pass.pop_debug_group();
                }

                return true;
            }
        }

        self.record(error_context, |encoder| {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some(label),
                timestamp_writes: None,
            });
            encode(&mut pass, &mut ComputePassState::default());
        })
    }

    fn surface_size(&self) -> [usize; 2] {
        self.surface.as_ref().map_or([0, 0], |surface| surface.lock().unwrap().size)
    }

    fn limits(&self) -> GpuLimits {
        let limits = self.device.limits();

        GpuLimits {
            max_storage_textures_per_shader_stage: limits.max_storage_textures_per_shader_stage as usize,
            max_texture_array_layers: limits.max_texture_array_layers as usize,
            supports_indirect_draws: self.supports_indirect_draws,
        }
    }

    fn resize_surface(&self, size: [usize; 2]) {
        if size[0] == 0 || size[1] == 0 {
            return;
        }

        let Some(surface) = &self.surface else {
            return;
        };

        let mut surface = surface.lock().unwrap();

        surface.size = size;
        surface.config.width = size[0] as u32;
        surface.config.height = size[1] as u32;

        surface.configure(&self.device);
    }

    fn set_vsync(&self, is_vsync: bool) {
        let Some(surface) = &self.surface else {
            return;
        };

        let mut surface = surface.lock().unwrap();

        let present_mode = match is_vsync {
            true => wgpu::PresentMode::Fifo,
            false => [wgpu::PresentMode::Immediate, wgpu::PresentMode::Mailbox]
                .into_iter()
                .find(|mode| surface.present_modes.contains(mode))
                .unwrap_or(wgpu::PresentMode::Fifo),
        };

        if surface.config.present_mode == present_mode {
            return;
        }

        surface.config.present_mode = present_mode;
        surface.configure(&self.device);
    }

    fn create_guard(&self, key: ResourceKey) -> SharedResourceGuard {
        SharedResourceGuard::new(ResourceGuard {
            state: Arc::downgrade(&self.state),
            key,
        })
    }

    fn create_vertex_buffer(&self, label: Option<&str>, len: usize, layout: GpuVertexBufferLayout) -> GpuVertexBuffer {
        let id = self.create_buffer_resource(
            label,
            "aphyn vertex buffer",
            len * layout.total_size(),
            wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::STORAGE,
        );

        GpuVertexBuffer {
            id,
            layout,
            len,
            _guard: self.create_guard(ResourceKey::Buffer(id)),
        }
    }

    fn create_uniform_storage_buffer(&self, label: Option<&str>, size: usize) -> GpuUniformStorageBuffer {
        let alignment = wgpu::COPY_BUFFER_ALIGNMENT as usize;

        // a binding cannot be empty, so the GPU buffer gets at least one aligned word
        let id = self.create_buffer_resource(
            label,
            "aphyn uniform storage buffer",
            size.next_multiple_of(alignment).max(alignment),
            wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::STORAGE,
        );

        GpuUniformStorageBuffer {
            id,
            size,
            _guard: self.create_guard(ResourceKey::Buffer(id)),
        }
    }

    fn create_index_buffer(&self, label: Option<&str>, len: usize) -> GpuIndexBuffer {
        let id = self.create_buffer_resource(
            label,
            "aphyn index buffer",
            len * size_of::<u32>(),
            wgpu::BufferUsages::INDEX | wgpu::BufferUsages::STORAGE,
        );

        GpuIndexBuffer {
            id,
            len,
            _guard: self.create_guard(ResourceKey::Buffer(id)),
        }
    }

    fn create_indirect_buffer(&self, label: Option<&str>, len: usize) -> GpuIndirectBuffer {
        let id = self.create_buffer_resource(
            label,
            "aphyn indirect buffer",
            len * GpuDrawIndirectArgs::SIZE,
            wgpu::BufferUsages::INDIRECT | wgpu::BufferUsages::STORAGE,
        );

        GpuIndirectBuffer {
            id,
            len,
            _guard: self.create_guard(ResourceKey::Buffer(id)),
        }
    }

    fn create_indexed_indirect_buffer(&self, label: Option<&str>, len: usize) -> GpuIndexedIndirectBuffer {
        let id = self.create_buffer_resource(
            label,
            "aphyn indexed indirect buffer",
            len * GpuDrawIndexedIndirectArgs::SIZE,
            wgpu::BufferUsages::INDIRECT | wgpu::BufferUsages::STORAGE,
        );

        GpuIndexedIndirectBuffer {
            id,
            len,
            _guard: self.create_guard(ResourceKey::Buffer(id)),
        }
    }

    fn create_dispatch_indirect_buffer(&self, label: Option<&str>, len: usize) -> GpuDispatchIndirectBuffer {
        let id = self.create_buffer_resource(
            label,
            "aphyn dispatch indirect buffer",
            len * GpuDispatchIndirectArgs::SIZE,
            wgpu::BufferUsages::INDIRECT | wgpu::BufferUsages::STORAGE,
        );

        GpuDispatchIndirectBuffer {
            id,
            len,
            _guard: self.create_guard(ResourceKey::Buffer(id)),
        }
    }

    fn create_buffer_resource(
        &self,
        label: Option<&str>,
        default_label: &str,
        size: usize,
        usage: wgpu::BufferUsages,
    ) -> VersionIndex {
        let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some(label.unwrap_or(default_label)),
            size: size as u64,
            usage: usage | wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });

        self.state.lock().unwrap().resources.buffers.insert(BufferResource {
            buffer,
            label: label.map(str::to_owned),
        })
    }

    fn create_texture(
        &self,
        label: Option<&str>,
        mut size: [usize; 2],
        mut dimension: GpuTextureDimension,
        format: GpuTextureFormat,
        mip_level_count: usize,
    ) -> GpuTexture {
        size = size.map(|x| x.max(1));
        let mip_level_count = mip_level_count.max(1);

        // invalid sizes would panic inside wgpu, outside any error scope
        match &mut dimension {
            GpuTextureDimension::D2 => {}
            GpuTextureDimension::D2Array { layers } => {
                *layers = (*layers).clamp(1, self.device.limits().max_texture_array_layers as usize);
            }
            GpuTextureDimension::Cube => size = [size[0].max(size[1]); 2],
        }

        let layer_count = dimension.layer_count();
        let view_dimension = dimension.view_dimension().to_wgpu();
        let wgpu_format = format.to_wgpu();

        let texture = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some(label.unwrap_or("aphyn texture")),
            size: wgpu::Extent3d {
                width: size[0] as u32,
                height: size[1] as u32,
                depth_or_array_layers: layer_count as u32,
            },
            mip_level_count: mip_level_count as u32,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu_format,
            usage: format.usages(),
            view_formats: &[wgpu_format],
        });

        // todo: labels for texture views and encoders
        let create_view = |dimension, mip_level: Option<usize>, layer: Option<usize>| {
            texture.create_view(&wgpu::TextureViewDescriptor {
                dimension: Some(dimension),
                base_mip_level: mip_level.unwrap_or(0) as u32,
                mip_level_count: mip_level.map(|_| 1),
                base_array_layer: layer.unwrap_or(0) as u32,
                array_layer_count: Some(layer.map_or(layer_count, |_| 1) as u32),
                ..Default::default()
            })
        };

        let is_layered = dimension != GpuTextureDimension::D2;
        let layers = if is_layered { 0..layer_count } else { 0..0 };
        let views = TextureResourceViews {
            view: create_view(view_dimension, None, None),
            mip_views: (0..mip_level_count)
                .map(|mip_level| create_view(view_dimension, Some(mip_level), None))
                .collect(),
            layer_views: layers
                .clone()
                .map(|layer| create_view(wgpu::TextureViewDimension::D2, None, Some(layer)))
                .collect(),
            layer_mip_views: (0..mip_level_count)
                .flat_map(|mip_level| layers.clone().map(move |layer| (mip_level, layer)))
                .map(|(mip_level, layer)| create_view(wgpu::TextureViewDimension::D2, Some(mip_level), Some(layer)))
                .collect(),
        };

        let texture_resource = TextureResource::new(
            label.map(str::to_owned),
            texture,
            dimension,
            views,
            format,
            size,
            mip_level_count,
        );

        let id = self.state.lock().unwrap().resources.textures.insert(texture_resource);

        GpuTexture {
            id,
            format,
            size,
            dimension,
            mip_level_count,
            _guard: self.create_guard(ResourceKey::Texture(id)),
        }
    }

    fn create_sampler(&self, label: Option<&str>, filter: GpuFilterMode, compare: Option<GpuCompareFunction>) -> GpuSampler {
        let wgpu_filter = filter.to_wgpu();

        let sampler = self.device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some(label.unwrap_or("aphyn sampler")),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu_filter,
            min_filter: wgpu_filter,
            mipmap_filter: filter.to_wgpu_mipmap(),
            compare: compare.map(GpuCompareFunction::to_wgpu),
            ..Default::default()
        });

        let id = self.state.lock().unwrap().resources.samplers.insert(SamplerResource::new(
            label.map(str::to_owned),
            sampler,
            compare.is_some(),
        ));

        GpuSampler {
            id,
            _guard: self.create_guard(ResourceKey::Sampler(id)),
        }
    }

    fn create_shader(&self, label: Option<&str>, wgsl: &str, desc: GpuShaderDesc) -> Option<GpuShader> {
        let parsed_module = parse_shader(wgsl)?;
        let bind_group_layouts = FfiArc::new(reflect_bind_group_layouts(&parsed_module, &["vs_main", "fs_main"])?);
        let vertex_attributes = reflect_vertex_attributes(&parsed_module)?;
        check_stage_interface(&parsed_module)?;

        let scope = self.device.push_error_scope(wgpu::ErrorFilter::Validation);

        let module = self.device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some(label.unwrap_or("aphyn shader")),
            source: wgpu::ShaderSource::Wgsl(wgsl.into()),
        });

        if let Some(err) = pollster::block_on(scope.pop()) {
            println!("failed to create shader: {err}");
            return None;
        }

        let id = self.state.lock().unwrap().resources.shaders.insert(ShaderResource::new(
            label.map(str::to_owned),
            module,
            desc.clone(),
            bind_group_layouts.clone(),
            vertex_attributes,
        ));

        Some(GpuShader {
            id,
            desc,
            bind_group_layouts,
            _guard: self.create_guard(ResourceKey::Shader(id)),
        })
    }

    fn create_compute_shader(&self, label: Option<&str>, wgsl: &str) -> Option<GpuComputeShader> {
        let parsed_module = parse_shader(wgsl)?;
        let bind_group_layouts = FfiArc::new(reflect_bind_group_layouts(&parsed_module, &["cs_main"])?);
        let workgroup_size = reflect_workgroup_size(&parsed_module)?;
        let layout_keys = layout_keys(&bind_group_layouts);

        let scope = self.device.push_error_scope(wgpu::ErrorFilter::Validation);

        let pipeline_layout = self
            .state
            .lock()
            .unwrap()
            .cache
            .get_or_create_pipeline_layout(&self.device, &layout_keys);
        let module = self.device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some(label.unwrap_or("aphyn compute shader")),
            source: wgpu::ShaderSource::Wgsl(wgsl.into()),
        });
        let pipeline = self.device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some(&compute_pipeline_name(label)),
            layout: Some(&pipeline_layout),
            module: &module,
            entry_point: Some("cs_main"),
            compilation_options: Default::default(),
            cache: None,
        });

        if let Some(err) = pollster::block_on(scope.pop()) {
            println!("failed to create compute shader: {err}");
            return None;
        }

        let id = self
            .state
            .lock()
            .unwrap()
            .resources
            .compute_shaders
            .insert(ComputeShaderResource::new(pipeline, layout_keys));

        Some(GpuComputeShader {
            id,
            bind_group_layouts,
            workgroup_size,
            _guard: self.create_guard(ResourceKey::ComputeShader(id)),
        })
    }

    fn write_buffer_resource_with(
        &self,
        id: VersionIndex,
        buffer_size: usize,
        offset: usize,
        mut size: usize,
        writer: impl FnOnce(GpuBufferWriter),
    ) -> bool {
        let Some(buffer) = self
            .state
            .lock()
            .unwrap()
            .resources
            .buffers
            .get(id)
            .map(|resource| resource.buffer.clone())
        else {
            return false;
        };

        if offset >= buffer_size {
            return false;
        }

        size = size.min(buffer_size - offset);

        // wgpu panics on unaligned writes instead of reporting a validation error
        let alignment = wgpu::COPY_BUFFER_ALIGNMENT as usize;
        if offset % alignment != 0 || size % alignment != 0 {
            return false;
        }

        let Some(size) = NonZeroU64::new(size as u64) else {
            return false;
        };

        // queue writes land before the next submit, so the pending commands must go first to keep reading the old data
        self.flush();

        let Some(mut buffer_view) = self.queue.write_buffer_with(&buffer, offset as u64, size) else {
            return false;
        };

        let mut view = buffer_view.slice(..);
        let len = view.len();
        // the writer only writes through it, which is what `WriteOnly` permits
        writer(unsafe { GpuBufferWriter::from_raw(view.as_raw_element_ptr(), len) });

        true
    }

    fn write_texture(&self, texture: &GpuTexture, mip_level: usize, layer: usize, data: &[u8]) -> bool {
        let Some(texture) = self.state.lock().unwrap().resources.textures.get(texture.id).cloned() else {
            return false;
        };

        if texture.format() == GpuTextureFormat::Depth32Float {
            return false;
        }

        if mip_level >= texture.mip_level_count() || layer >= texture.dimension().layer_count() {
            return false;
        }

        let [width, height] = texture.size().map(|x| (x >> mip_level).max(1));
        let bytes_per_row = width * texture.format().bytes_per_pixel() as usize;

        if data.len() < bytes_per_row * height {
            return false;
        }

        self.flush();

        self.queue.write_texture(
            wgpu::TexelCopyTextureInfoBase {
                texture: &texture.texture(),
                mip_level: mip_level as u32,
                origin: layer_origin(layer),
                aspect: wgpu::TextureAspect::All,
            },
            data,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(bytes_per_row as u32),
                rows_per_image: None,
            },
            wgpu::Extent3d {
                depth_or_array_layers: 1,
                width: width as u32,
                height: height as u32,
            },
        );

        true
    }

    fn draw(&self, pass: FfiRenderPass, vertices: Range<usize>, instances: Range<usize>) -> bool {
        self.encode_pass(pass, None, None, None, |render_pass, _| {
            render_pass.draw(to_u32_range(vertices), to_u32_range(instances));
        })
    }

    fn clear_textures(&self, label: Option<&str>, colors: &[GpuClearColor], depth: Option<&GpuClearDepth>) -> bool {
        if colors.len() > MAX_CLEAR_COLORS || (colors.is_empty() && depth.is_none()) {
            return false;
        }

        let is_depth_valid = depth.is_none_or(|depth| depth.texture.format == GpuTextureFormat::Depth32Float);
        if !is_depth_valid
            || colors
                .iter()
                .any(|color| color.texture.format == GpuTextureFormat::Depth32Float)
        {
            return false;
        }

        let mip_size = |texture: &GpuTexture, mip_level: usize| texture.size.map(|x| (x >> mip_level).max(1));
        let mut sizes = colors
            .iter()
            .map(|color| mip_size(color.texture, color.mip_level))
            .chain(depth.map(|depth| mip_size(depth.texture, depth.mip_level)));
        let attachment_size = sizes.next();
        if sizes.any(|size| Some(size) != attachment_size) {
            return false;
        }

        let (color_views, depth_view) = {
            let state = self.state.lock().unwrap();

            let view = |texture: &GpuTexture, mip_level: usize, layer: usize| {
                state
                    .resources
                    .textures
                    .get(texture.id)
                    .and_then(|texture| texture.attachment_view(mip_level, layer))
                    .cloned()
            };

            let Some(color_views) = colors
                .iter()
                .map(|color| view(color.texture, color.mip_level, color.layer))
                .collect::<Option<Vec<_>>>()
            else {
                return false;
            };

            let depth_view = match depth {
                Some(depth) => match view(depth.texture, depth.mip_level, depth.layer) {
                    Some(view) => Some(view),
                    None => return false,
                },
                None => None,
            };

            (color_views, depth_view)
        };

        let color_attachments = colors
            .iter()
            .zip(&color_views)
            .map(|(color, view)| {
                Some(wgpu::RenderPassColorAttachment {
                    view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: GpuPassOps::Clear(color.color).to_wgpu(),
                        store: wgpu::StoreOp::Store,
                    },
                    depth_slice: None,
                })
            })
            .collect::<Vec<_>>();

        let depth_stencil_attachment = depth
            .zip(depth_view.as_ref())
            .map(|(depth, view)| wgpu::RenderPassDepthStencilAttachment {
                view,
                depth_ops: Some(wgpu::Operations {
                    load: GpuPassOps::Clear(depth.depth).to_wgpu(),
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            });

        // draws have at most one color target, so they can't join a clear of several
        let key = (colors.len() <= 1).then(|| RenderPassKey {
            target: colors.first().map(|color| AttachmentKey {
                texture: color.texture.id,
                mip_level: color.mip_level,
                layer: color.layer,
            }),
            depth: depth.map(|depth| AttachmentKey {
                texture: depth.texture.id,
                mip_level: depth.mip_level,
                layer: depth.layer,
            }),
            is_loading: false,
            is_depth_read_only: false,
            is_depth_bound: false,
        });

        self.record_render_pass(
            "failed to clear textures",
            key,
            attachment_size,
            &wgpu::RenderPassDescriptor {
                label: Some(label.unwrap_or("aphyn clear pass")),
                color_attachments: &color_attachments,
                depth_stencil_attachment,
                ..Default::default()
            },
            |_, _| {},
        )
    }

    fn copy_texture(&self, src: &GpuTexture, dst: &GpuTexture) -> bool {
        if src.id == dst.id {
            return false;
        }

        let (src, dst) = {
            let state = self.state.lock().unwrap();
            let textures = &state.resources.textures;
            (textures.get(src.id).cloned(), textures.get(dst.id).cloned())
        };
        let (Some(src), Some(dst)) = (src, dst) else {
            return false;
        };

        if src.format() == GpuTextureFormat::Depth32Float || dst.format() == GpuTextureFormat::Depth32Float {
            return false;
        }

        if !src.format().is_copy_compatible(dst.format()) || src.size() != dst.size() || src.dimension() != dst.dimension() {
            return false;
        }

        let [width, height] = src.size();

        self.record("failed to copy texture", |encoder| {
            encoder.copy_texture_to_texture(
                src.texture().as_image_copy(),
                dst.texture().as_image_copy(),
                wgpu::Extent3d {
                    width: width as u32,
                    height: height as u32,
                    depth_or_array_layers: src.dimension().layer_count() as u32,
                },
            );
        })
    }

    fn read_buffer(&self, id: VersionIndex, size: usize) -> Option<Vec<u8>> {
        let source = self.state.lock().unwrap().resources.buffers.get(id)?.buffer.clone();
        let size = (size as u64).min(source.size());

        let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("aphyn buffer readback buffer"),
            size,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });

        let is_recorded = self.record("failed to read buffer", |encoder| {
            encoder.copy_buffer_to_buffer(&source, 0, &buffer, 0, size);
        });
        if !self.flush() || !is_recorded {
            return None;
        }

        let (sender, receiver) = std::sync::mpsc::channel();
        let slice = buffer.slice(..);
        slice.map_async(wgpu::MapMode::Read, move |result| _ = sender.send(result));

        if let Err(err) = self.device.poll(wgpu::PollType::wait_indefinitely()) {
            println!("failed to read buffer: {err}");
            return None;
        }

        if let Err(err) = receiver.recv().ok()? {
            println!("failed to read buffer: {err}");
            return None;
        }

        let data = match slice.get_mapped_range() {
            Ok(view) => view.to_vec(),
            Err(err) => {
                println!("failed to read buffer: {err}");
                return None;
            }
        };
        buffer.unmap();

        Some(data)
    }

    fn read_texture(&self, texture: &GpuTexture, mip_level: usize, layer: usize) -> Option<Vec<u8>> {
        let texture = self.state.lock().unwrap().resources.textures.get(texture.id)?.clone();

        if texture.format() == GpuTextureFormat::Depth32Float
            || mip_level >= texture.mip_level_count()
            || layer >= texture.dimension().layer_count()
        {
            return None;
        }

        let [width, height] = texture.size().map(|x| (x >> mip_level).max(1));
        let row_size = width * texture.format().bytes_per_pixel() as usize;
        let padded_row_size = row_size.next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT as usize);

        let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("aphyn readback buffer"),
            size: (padded_row_size * height) as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });

        let is_recorded = self.record("failed to read texture", |encoder| {
            encoder.copy_texture_to_buffer(
                wgpu::TexelCopyTextureInfoBase {
                    texture: texture.texture(),
                    mip_level: mip_level as u32,
                    origin: layer_origin(layer),
                    aspect: wgpu::TextureAspect::All,
                },
                wgpu::TexelCopyBufferInfo {
                    buffer: &buffer,
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(padded_row_size as u32),
                        rows_per_image: Some(height as u32),
                    },
                },
                wgpu::Extent3d {
                    width: width as u32,
                    height: height as u32,
                    depth_or_array_layers: 1,
                },
            );
        });
        if !self.flush() || !is_recorded {
            return None;
        }

        let (sender, receiver) = std::sync::mpsc::channel();
        let slice = buffer.slice(..);
        slice.map_async(wgpu::MapMode::Read, move |result| _ = sender.send(result));

        if let Err(err) = self.device.poll(wgpu::PollType::wait_indefinitely()) {
            println!("failed to read texture: {err}");
            return None;
        }

        if let Err(err) = receiver.recv().ok()? {
            println!("failed to read texture: {err}");
            return None;
        }

        let mapped = match slice.get_mapped_range() {
            Ok(view) => view,
            Err(err) => {
                println!("failed to read texture: {err}");
                return None;
            }
        };
        let mut data = Vec::with_capacity(row_size * height);
        for row in mapped.chunks(padded_row_size) {
            data.extend_from_slice(&row[..row_size]);
        }
        drop(mapped);
        buffer.unmap();

        Some(data)
    }

    fn draw_to_surface(
        &self,
        pass: FfiRenderPass,
        ops: GpuPassOps<[f32; 4]>,
        vertices: Range<usize>,
        instances: Range<usize>,
    ) -> bool {
        // pending work is submitted even when nothing is presented, so it can't pile up while the window is minimized
        let skip_frame = || {
            self.flush();
            false
        };

        if pass.target.is_some() {
            return skip_frame();
        }

        let Some(surface) = &self.surface else {
            return skip_frame();
        };

        // held until present, so that a resize can't reconfigure the surface while a frame is acquired
        let surface = surface.lock().unwrap();

        let format = surface.config.format;

        let (frame, is_suboptimal) = match surface.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(frame) => (frame, false),
            wgpu::CurrentSurfaceTexture::Suboptimal(frame) => (frame, true),
            wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost => {
                surface.configure(&self.device);
                return skip_frame();
            }
            wgpu::CurrentSurfaceTexture::Timeout
            | wgpu::CurrentSurfaceTexture::Occluded
            | wgpu::CurrentSurfaceTexture::Validation => return skip_frame(),
        };

        let view = frame.texture.create_view(&Default::default());

        let surface_target = SurfaceDrawTarget {
            view: &view,
            format,
            size: [frame.texture.width() as usize, frame.texture.height() as usize],
            ops,
        };

        let is_recorded = self.encode_pass(pass, None, None, Some(surface_target), |render_pass, _| {
            render_pass.draw(to_u32_range(vertices), to_u32_range(instances));
        });
        let is_drawn = self.flush() && is_recorded;

        drop(view);
        if is_drawn {
            self.queue.present(frame);
        } else {
            drop(frame);
        }

        if is_suboptimal {
            surface.configure(&self.device);
        }

        is_drawn
    }

    fn draw_indexed(
        &self,
        pass: FfiRenderPass,
        index_buffer: &GpuIndexBuffer,
        indices: Range<usize>,
        base_vertex: i32,
        instances: Range<usize>,
    ) -> bool {
        self.encode_pass(pass, Some(index_buffer), None, None, |render_pass, _| {
            render_pass.draw_indexed(to_u32_range(indices), base_vertex, to_u32_range(instances));
        })
    }

    fn draw_indirect(&self, pass: FfiRenderPass, buffer: &GpuIndirectBuffer, commands: Range<usize>) -> bool {
        if !self.can_run_indirect(buffer.len, &commands) {
            return false;
        }

        let offset = (commands.start * GpuDrawIndirectArgs::SIZE) as u64;
        let count = commands.len() as u32;

        self.encode_pass(pass, None, Some(buffer.id), None, |render_pass, indirect_buffer| {
            let indirect_buffer = indirect_buffer.unwrap();
            match count {
                0 => {}
                1 => render_pass.draw_indirect(indirect_buffer, offset),
                _ => render_pass.multi_draw_indirect(indirect_buffer, offset, count),
            }
        })
    }

    fn draw_indexed_indirect(
        &self,
        pass: FfiRenderPass,
        index_buffer: &GpuIndexBuffer,
        buffer: &GpuIndexedIndirectBuffer,
        commands: Range<usize>,
    ) -> bool {
        if !self.can_run_indirect(buffer.len, &commands) {
            return false;
        }

        let offset = (commands.start * GpuDrawIndexedIndirectArgs::SIZE) as u64;
        let count = commands.len() as u32;

        self.encode_pass(
            pass,
            Some(index_buffer),
            Some(buffer.id),
            None,
            |render_pass, indirect_buffer| {
                let indirect_buffer = indirect_buffer.unwrap();
                match count {
                    0 => {}
                    1 => render_pass.draw_indexed_indirect(indirect_buffer, offset),
                    _ => render_pass.multi_draw_indexed_indirect(indirect_buffer, offset, count),
                }
            },
        )
    }

    fn can_run_indirect(&self, len: usize, commands: &Range<usize>) -> bool {
        self.supports_indirect_draws && len > 0 && commands.start <= commands.end && commands.end <= len
    }

    fn copy_buffer(&self, src: FfiBufferRef, src_offset: usize, dst: FfiBufferRef, dst_offset: usize, size: usize) -> bool {
        if src.id == dst.id || [src_offset, dst_offset, size].iter().any(|x| x % 4 != 0) {
            return false;
        }
        if src_offset.checked_add(size).is_none_or(|end| end > src.size)
            || dst_offset.checked_add(size).is_none_or(|end| end > dst.size)
        {
            return false;
        }
        if size == 0 {
            return true;
        }

        let (src, dst) = {
            let state = self.state.lock().unwrap();
            let buffers = &state.resources.buffers;
            (
                buffers.get(src.id).map(|resource| resource.buffer.clone()),
                buffers.get(dst.id).map(|resource| resource.buffer.clone()),
            )
        };
        let (Some(src), Some(dst)) = (src, dst) else {
            return false;
        };

        self.record("failed to copy buffer", |encoder| {
            encoder.copy_buffer_to_buffer(&src, src_offset as u64, &dst, dst_offset as u64, size as u64);
        })
    }

    fn dispatch(&self, pass: FfiComputePass, workgroups: [usize; 3]) -> bool {
        let [x, y, z] = workgroups.map(|count| count as u32);

        self.encode_compute_pass(pass, None, |compute_pass, _| compute_pass.dispatch_workgroups(x, y, z))
    }

    fn dispatch_indirect(&self, pass: FfiComputePass, buffer: &GpuDispatchIndirectBuffer, index: usize) -> bool {
        if !self.can_run_indirect(buffer.len, &(index..index.saturating_add(1))) {
            return false;
        }

        let offset = (index * GpuDispatchIndirectArgs::SIZE) as u64;

        self.encode_compute_pass(pass, Some(buffer.id), |compute_pass, indirect_buffer| {
            compute_pass.dispatch_workgroups_indirect(indirect_buffer.unwrap(), offset);
        })
    }

    fn encode_compute_pass(
        &self,
        pass: FfiComputePass,
        indirect_buffer: Option<VersionIndex>,
        dispatch: impl FnOnce(&mut wgpu::ComputePass, Option<&wgpu::Buffer>),
    ) -> bool {
        let device = &self.device;

        let FfiComputePass {
            label,
            shader: shader_handle,
            bind_group_entries,
            bind_group_count,
        } = pass;
        let bind_group_entries = bind_group_entries.into_slice();

        if indirect_buffer
            .is_some_and(|buffer| is_buffer_bound_writable(shader_handle.bind_group_layouts(), bind_group_entries, buffer))
        {
            return false;
        }

        let (pipeline, bind_groups, indirect_buffer) = {
            let mut state = self.state.lock().unwrap();
            let RenderApiState { cache, resources } = &mut *state;

            let Some(shader) = resources.compute_shaders.get(shader_handle.id) else {
                return false;
            };

            let Some(bind_groups) = Self::resolve_bind_groups(
                device,
                cache,
                resources,
                shader.layout_keys(),
                bind_group_entries,
                bind_group_count,
            ) else {
                return false;
            };

            if !Self::are_buffer_bindings_large_enough(resources, &shader_handle.bind_group_layouts, bind_group_entries) {
                return false;
            }

            let indirect_buffer = match indirect_buffer {
                None => None,
                Some(id) => match resources.buffers.get(id) {
                    Some(buffer_resource) => Some(buffer_resource.buffer.clone()),
                    None => return false,
                },
            };

            (shader.pipeline().clone(), bind_groups, indirect_buffer)
        };

        let label = label_from_ffi(label).unwrap_or("aphyn compute pass");

        self.record_compute_pass("failed to dispatch", label, |compute_pass, state| {
            state.apply(compute_pass, &pipeline, &bind_groups);
            dispatch(compute_pass, indirect_buffer.as_ref());
        })
    }

    fn resolve_bind_groups(
        device: &wgpu::Device,
        cache: &mut RenderApiCache,
        resources: &RenderApiResources,
        layout_keys: &[Vec<BindGroupLayoutKeyEntry>],
        bind_group_entries: &[FfiBindGroupEntry],
        bind_group_count: usize,
    ) -> Option<Vec<wgpu::BindGroup>> {
        if bind_group_count < layout_keys.len() {
            return None;
        }

        let has_duplicate_bindings = bind_group_entries.iter().enumerate().any(|(i, entry)| {
            bind_group_entries[..i]
                .iter()
                .any(|other| other.group == entry.group && other.binding == entry.binding)
        });

        if has_duplicate_bindings {
            return None;
        }

        layout_keys
            .iter()
            .enumerate()
            .map(|(group, layout)| {
                let entries = Self::resolve_bind_group_entries(resources, layout, group, bind_group_entries)?;
                cache.get_or_create_bind_group(device, resources, &entries)
            })
            .collect()
    }

    // wgpu checks this at the draw or dispatch, which for a batched encoder means at the flush
    fn are_buffer_bindings_large_enough(
        resources: &RenderApiResources,
        layouts: &GpuBindGroupLayouts,
        bind_group_entries: &[FfiBindGroupEntry],
    ) -> bool {
        layouts.iter().enumerate().all(|(group, layout)| {
            layout.iter().all(|layout_entry| {
                let entry = bind_group_entries
                    .iter()
                    .find(|entry| entry.group == group && entry.binding == layout_entry.binding);

                match entry.map(|entry| entry.resource.to_internal()) {
                    Some(BindGroupBinding::Buffer(id)) => resources
                        .buffers
                        .get(id)
                        .is_some_and(|resource| resource.buffer.size() as usize >= layout_entry.size),
                    _ => true,
                }
            })
        })
    }

    fn resolve_bind_group_entries(
        resources: &RenderApiResources,
        layout: &[BindGroupLayoutKeyEntry],
        group: usize,
        bindings: &[FfiBindGroupEntry],
    ) -> Option<Vec<BindGroupEntry>> {
        layout
            .iter()
            .map(|&(i, ty)| {
                let entry = bindings.iter().find(|entry| entry.group == group && entry.binding == i)?;
                let binding = entry.resource.to_internal();

                ty.accepts(binding, resources).then_some((i, ty, binding))
            })
            .collect()
    }

    fn encode_pass(
        &self,
        pass: FfiRenderPass,
        index_buffer: Option<&GpuIndexBuffer>,
        indirect_buffer: Option<VersionIndex>,
        surface_target: Option<SurfaceDrawTarget>,
        draw: impl FnOnce(&mut wgpu::RenderPass, Option<&wgpu::Buffer>),
    ) -> bool {
        let device = &self.device;

        let FfiRenderPass {
            label,
            shader: shader_handle,
            target: pass_target,
            depth: pass_depth,
            bind_group_entries,
            bind_group_count,
            vertex_buffers: pass_vertex_buffers,
            viewport,
            scissor,
        } = pass;
        let bind_group_entries = bind_group_entries.into_slice();
        let pass_vertex_buffers = pass_vertex_buffers.into_slice();

        // wgpu panics on slices of empty buffers
        if pass_vertex_buffers.iter().any(|buffer| buffer.size() == 0) || index_buffer.is_some_and(|buffer| buffer.size() == 0) {
            return false;
        }

        // a depth attachment the shader doesn't write and the pass doesn't clear is attached read-only, so it can also be bound
        let is_depth_read_only =
            !shader_handle.desc.depth_write && pass_depth.is_some_and(|depth| matches!(depth.ops, GpuPassOps::Load));

        // wgpu reports these only when the encoder is finished, which for a batched encoder would drop the whole batch
        let target_key = pass_target.map(|target| AttachmentKey {
            texture: target.view.id,
            mip_level: target.mip_level,
            layer: target.layer,
        });
        let depth_key = pass_depth.map(|depth| AttachmentKey {
            texture: depth.view.id,
            mip_level: depth.mip_level,
            layer: depth.layer,
        });
        let is_depth_bound = depth_key.is_some_and(|depth| is_attachment_bound(bind_group_entries, depth));
        if target_key.is_some_and(|target| is_attachment_bound(bind_group_entries, target))
            || (is_depth_bound && !is_depth_read_only)
        {
            return false;
        }

        if indirect_buffer
            .is_some_and(|buffer| is_buffer_bound_writable(shader_handle.bind_group_layouts(), bind_group_entries, buffer))
        {
            return false;
        }

        let attachment_size = match &surface_target {
            Some(surface) => Some(surface.size),
            None => pass_target
                .map(|target| (target.view, target.mip_level))
                .or(pass_depth.map(|depth| (depth.view, depth.mip_level)))
                .map(|(attachment, mip_level)| attachment.size.map(|x| (x >> mip_level).max(1))),
        };
        let is_scissor_outside = scissor.zip(attachment_size).is_some_and(|(scissor, [width, height])| {
            scissor.x.checked_add(scissor.width).is_none_or(|end| end > width)
                || scissor.y.checked_add(scissor.height).is_none_or(|end| end > height)
        });
        if is_scissor_outside {
            return false;
        }

        // merging draws that write storage resources would drop the barriers between them or fail the pass validation
        let can_share_pass = surface_target.is_none() && !has_writable_storage_bindings(shader_handle.bind_group_layouts());
        let key = can_share_pass.then(|| RenderPassKey {
            target: target_key,
            depth: depth_key,
            is_loading: pass_target.is_none_or(|target| matches!(target.ops, GpuPassOps::Load))
                && pass_depth.is_none_or(|depth| matches!(depth.ops, GpuPassOps::Load)),
            is_depth_read_only,
            is_depth_bound,
        });

        let (pipeline, bind_groups, target, depth, vertex_buffers, index_buffer, indirect_buffer) = {
            let mut state = self.state.lock().unwrap();
            let RenderApiState { cache, resources } = &mut *state;

            let Some(shader) = resources.shaders.get(shader_handle.id) else {
                return false;
            };

            let vertex_layouts = pass_vertex_buffers.iter().map(|buffer| buffer.layout()).collect::<Vec<_>>();

            if !vertex_layouts_satisfy_attributes(&shader.vertex_attributes(), &vertex_layouts) {
                return false;
            }

            let Some(bind_groups) = Self::resolve_bind_groups(
                device,
                cache,
                resources,
                shader.layout_keys(),
                bind_group_entries,
                bind_group_count,
            ) else {
                return false;
            };

            if !Self::are_buffer_bindings_large_enough(resources, &shader_handle.bind_group_layouts, bind_group_entries) {
                return false;
            }

            let target = match (surface_target, pass_target) {
                (Some(_), Some(_)) => return false,
                (Some(surface), None) => Some((surface.view.clone(), surface.format, surface.ops)),
                (None, None) => None,
                (None, Some(target)) => {
                    let Some(texture) = resources.textures.get(target.view.id) else {
                        return false;
                    };
                    let Some(view) = texture.attachment_view(target.mip_level, target.layer) else {
                        return false;
                    };

                    Some((view.clone(), texture.format().to_wgpu(), target.ops))
                }
            };
            let depth = match pass_depth {
                None => None,
                Some(depth) => {
                    let Some(texture) = resources.textures.get(depth.view.id) else {
                        return false;
                    };
                    let Some(view) = texture.attachment_view(depth.mip_level, depth.layer) else {
                        return false;
                    };

                    Some((view.clone(), texture.format(), depth.ops))
                }
            };

            let pipeline_key = PipelineKey {
                shader: shader_handle.id,
                target: target.as_ref().map(|&(_, format, _)| format),
                depth: depth.as_ref().map(|&(_, format, _)| format),
                // todo: avoid cloning the layouts into the key on every draw
                vertex_buffers: vertex_layouts.iter().map(|&layout| layout.clone()).collect(),
            };

            let Some(pipeline) = cache.get_or_create_pipeline(device, resources, pipeline_key) else {
                return false;
            };

            let Some(vertex_buffers) = pass_vertex_buffers
                .iter()
                .map(|buffer| resources.buffers.get(buffer.id).map(|resource| resource.buffer.clone()))
                .collect::<Option<Vec<_>>>()
            else {
                return false;
            };
            let index_buffer = match index_buffer {
                None => None,
                Some(buffer) => match resources.buffers.get(buffer.id) {
                    Some(buffer_resource) => Some(buffer_resource.buffer.clone()),
                    None => return false,
                },
            };
            let indirect_buffer = match indirect_buffer {
                None => None,
                Some(id) => match resources.buffers.get(id) {
                    Some(buffer_resource) => Some(buffer_resource.buffer.clone()),
                    None => return false,
                },
            };

            (
                pipeline,
                bind_groups,
                target,
                depth,
                vertex_buffers,
                index_buffer,
                indirect_buffer,
            )
        };

        let color_attachments = target
            .as_ref()
            .map(|&(ref view, _, ops)| wgpu::RenderPassColorAttachment {
                view,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: ops.to_wgpu(),
                    store: wgpu::StoreOp::Store,
                },
                depth_slice: None,
            })
            .into_iter()
            .map(Some)
            .collect::<Vec<_>>();
        let depth_stencil_attachment = depth
            .as_ref()
            .map(|&(ref view, _, ops)| wgpu::RenderPassDepthStencilAttachment {
                view,
                depth_ops: (!is_depth_read_only).then(|| wgpu::Operations {
                    load: ops.to_wgpu(),
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            });

        self.record_render_pass(
            "failed to draw",
            key,
            attachment_size,
            &wgpu::RenderPassDescriptor {
                label: Some(label_from_ffi(label).unwrap_or("aphyn render pass")),
                color_attachments: &color_attachments,
                depth_stencil_attachment,
                ..Default::default()
            },
            |render_pass, state| {
                state.apply(
                    render_pass,
                    &RenderPassDraw {
                        pipeline: &pipeline,
                        bind_groups: &bind_groups,
                        vertex_buffers: &vertex_buffers,
                        index_buffer: index_buffer.as_ref(),
                        viewport: viewport.copied(),
                        scissor: scissor.copied(),
                    },
                );
                draw(render_pass, indirect_buffer.as_ref());
            },
        )
    }
}

fn is_attachment_bound(bind_group_entries: &[FfiBindGroupEntry], attachment: AttachmentKey) -> bool {
    bind_group_entries.iter().any(|entry| match entry.resource {
        FfiBinding::Texture {
            texture,
            mip_level,
            layer,
        } => {
            texture.id == attachment.texture
                && mip_level.into_option().is_none_or(|level| level == attachment.mip_level)
                && layer.into_option().is_none_or(|layer| layer == attachment.layer)
        }
        _ => false,
    })
}

fn has_writable_storage_bindings(layouts: &[FfiVec<GpuBindGroupLayoutEntry>]) -> bool {
    layouts.iter().flat_map(|layout| layout.iter()).any(|entry| match entry.ty {
        GpuBindingTy::StorageBuffer { read_only } => !read_only,
        GpuBindingTy::StorageTexture { access, .. } => access != GpuStorageTextureAccess::ReadOnly,
        _ => false,
    })
}

// the indirect usage conflicts with a writable storage binding of the same buffer
fn is_buffer_bound_writable(
    layouts: &[FfiVec<GpuBindGroupLayoutEntry>],
    bind_group_entries: &[FfiBindGroupEntry],
    buffer: VersionIndex,
) -> bool {
    bind_group_entries.iter().any(|entry| {
        entry.resource.to_internal() == BindGroupBinding::Buffer(buffer)
            && layouts
                .get(entry.group)
                .and_then(|layout| layout.iter().find(|layout_entry| layout_entry.binding == entry.binding))
                .is_some_and(|layout_entry| layout_entry.ty == GpuBindingTy::StorageBuffer { read_only: false })
    })
}

fn to_u32_range(range: Range<usize>) -> Range<u32> {
    range.start as u32..range.end as u32
}

#[repr(C)]
#[derive(Copy, Clone)]
struct FfiArray<T, const N: usize>([T; N]);

#[repr(C)]
#[derive(Copy, Clone)]
struct FfiRange {
    start: usize,
    end: usize,
}

impl FfiRange {
    fn from_range(range: Range<usize>) -> Self {
        Self {
            start: range.start,
            end: range.end,
        }
    }

    fn into_range(self) -> Range<usize> {
        self.start..self.end
    }
}

#[repr(C)]
struct FfiRenderPass<'a> {
    label: FfiOption<FfiStrSliceRef<'a>>,
    shader: &'a GpuShader,
    target: Option<&'a GpuRenderPassTarget<'a>>,
    depth: Option<&'a GpuRenderPassDepth<'a>>,
    // flat, because nested `FfiSliceRef`s can't be read through a shared reference
    bind_group_entries: FfiSliceRef<'a, FfiBindGroupEntry<'a>>,
    bind_group_count: usize,
    vertex_buffers: FfiSliceRef<'a, &'a GpuVertexBuffer>,
    viewport: Option<&'a GpuViewport>,
    scissor: Option<&'a GpuScissor>,
}

#[repr(C)]
struct FfiComputePass<'a> {
    label: FfiOption<FfiStrSliceRef<'a>>,
    shader: &'a GpuComputeShader,
    bind_group_entries: FfiSliceRef<'a, FfiBindGroupEntry<'a>>,
    bind_group_count: usize,
}

#[repr(C)]
struct FfiBindGroupEntry<'a> {
    group: usize,
    binding: usize,
    resource: FfiBinding<'a>,
}

fn with_ffi_compute_pass<'a, R>(
    label: Option<&'a str>,
    shader: &'a GpuComputeShader,
    bind_groups: &'a [&'a [(usize, GpuBinding<'a>)]],
    f: impl FnOnce(FfiComputePass) -> R,
) -> R {
    let bind_group_entries = flatten_bind_groups(bind_groups);

    f(FfiComputePass {
        label: label_to_ffi(label),
        shader,
        bind_group_entries: FfiSliceRef::from_slice(&bind_group_entries),
        bind_group_count: bind_groups.len(),
    })
}

fn flatten_bind_groups<'a>(bind_groups: &[&[(usize, GpuBinding<'a>)]]) -> Vec<FfiBindGroupEntry<'a>> {
    bind_groups
        .iter()
        .enumerate()
        .flat_map(|(group, bindings)| {
            bindings.iter().map(move |&(binding, resource)| FfiBindGroupEntry {
                group,
                binding,
                resource: resource.to_ffi(),
            })
        })
        .collect()
}

#[repr(C)]
#[derive(Copy, Clone)]
enum FfiBinding<'a> {
    Texture {
        texture: &'a GpuTexture,
        mip_level: FfiOption<usize>,
        layer: FfiOption<usize>,
    },
    Sampler(&'a GpuSampler),
    Buffer(&'a GpuUniformStorageBuffer),
    VertexBuffer(&'a GpuVertexBuffer),
    IndexBuffer(&'a GpuIndexBuffer),
    IndirectBuffer(&'a GpuIndirectBuffer),
    IndexedIndirectBuffer(&'a GpuIndexedIndirectBuffer),
    DispatchIndirectBuffer(&'a GpuDispatchIndirectBuffer),
}

impl FfiBinding<'_> {
    fn to_internal(self) -> BindGroupBinding {
        match self {
            Self::Texture {
                texture,
                mip_level,
                layer,
            } => BindGroupBinding::Texture {
                texture: texture.id,
                mip_level: mip_level.into_option(),
                layer: layer.into_option(),
            },
            Self::Sampler(sampler) => BindGroupBinding::Sampler(sampler.id),
            Self::Buffer(buffer) => BindGroupBinding::Buffer(buffer.id),
            Self::VertexBuffer(buffer) => BindGroupBinding::Buffer(buffer.id),
            Self::IndexBuffer(buffer) => BindGroupBinding::Buffer(buffer.id),
            Self::IndirectBuffer(buffer) => BindGroupBinding::Buffer(buffer.id),
            Self::IndexedIndirectBuffer(buffer) => BindGroupBinding::Buffer(buffer.id),
            Self::DispatchIndirectBuffer(buffer) => BindGroupBinding::Buffer(buffer.id),
        }
    }
}

#[repr(C)]
struct RenderApiVTable {
    surface_size_fn: unsafe extern "C-unwind" fn(this: *const c_void) -> FfiArray<usize, 2>,
    limits_fn: unsafe extern "C-unwind" fn(this: *const c_void) -> GpuLimits,
    resize_surface_fn: unsafe extern "C-unwind" fn(this: *const c_void, size: FfiArray<usize, 2>),
    set_vsync_fn: unsafe extern "C-unwind" fn(this: *const c_void, is_vsync: bool),
    create_vertex_buffer_fn: unsafe extern "C-unwind" fn(
        this: *const c_void,
        label: FfiOption<FfiStrSliceRef<'_>>,
        len: usize,
        layout: GpuVertexBufferLayout,
    ) -> GpuVertexBuffer,
    create_uniform_storage_buffer_fn: unsafe extern "C-unwind" fn(
        this: *const c_void,
        label: FfiOption<FfiStrSliceRef<'_>>,
        size: usize,
    ) -> GpuUniformStorageBuffer,
    create_index_buffer_fn:
        unsafe extern "C-unwind" fn(this: *const c_void, label: FfiOption<FfiStrSliceRef<'_>>, len: usize) -> GpuIndexBuffer,
    create_indirect_buffer_fn:
        unsafe extern "C-unwind" fn(this: *const c_void, label: FfiOption<FfiStrSliceRef<'_>>, len: usize) -> GpuIndirectBuffer,
    create_indexed_indirect_buffer_fn: unsafe extern "C-unwind" fn(
        this: *const c_void,
        label: FfiOption<FfiStrSliceRef<'_>>,
        len: usize,
    ) -> GpuIndexedIndirectBuffer,
    create_texture_fn: unsafe extern "C-unwind" fn(
        this: *const c_void,
        label: FfiOption<FfiStrSliceRef<'_>>,
        size: FfiArray<usize, 2>,
        dimension: GpuTextureDimension,
        format: GpuTextureFormat,
        mip_level_count: usize,
    ) -> GpuTexture,
    create_sampler_fn: unsafe extern "C-unwind" fn(
        this: *const c_void,
        label: FfiOption<FfiStrSliceRef<'_>>,
        filter: GpuFilterMode,
        compare: FfiOption<GpuCompareFunction>,
    ) -> GpuSampler,
    create_shader_fn: unsafe extern "C-unwind" fn(
        this: *const c_void,
        label: FfiOption<FfiStrSliceRef<'_>>,
        wgsl: FfiStrSliceRef<'_>,
        desc: GpuShaderDesc,
    ) -> FfiOption<GpuShader>,
    create_compute_shader_fn: unsafe extern "C-unwind" fn(
        this: *const c_void,
        label: FfiOption<FfiStrSliceRef<'_>>,
        wgsl: FfiStrSliceRef<'_>,
    ) -> FfiOption<GpuComputeShader>,
    write_buffer_with_fn: unsafe extern "C-unwind" fn(
        this: *const c_void,
        id: VersionIndex,
        buffer_size: usize,
        offset: usize,
        size: usize,
        writer: FfiFnMutMut<'_, GpuBufferWriter<'static>, ()>,
    ) -> bool,
    write_texture_fn: unsafe extern "C-unwind" fn(
        this: *const c_void,
        texture: &GpuTexture,
        mip_level: usize,
        layer: usize,
        data: FfiSliceRef<'_, u8>,
    ) -> bool,
    draw_fn:
        unsafe extern "C-unwind" fn(this: *const c_void, pass: FfiRenderPass<'_>, vertices: FfiRange, instances: FfiRange) -> bool,
    draw_indexed_fn: unsafe extern "C-unwind" fn(
        this: *const c_void,
        pass: FfiRenderPass<'_>,
        index_buffer: &GpuIndexBuffer,
        indices: FfiRange,
        base_vertex: i32,
        instances: FfiRange,
    ) -> bool,
    draw_indirect_fn: unsafe extern "C-unwind" fn(
        this: *const c_void,
        pass: FfiRenderPass<'_>,
        buffer: &GpuIndirectBuffer,
        commands: FfiRange,
    ) -> bool,
    draw_indexed_indirect_fn: unsafe extern "C-unwind" fn(
        this: *const c_void,
        pass: FfiRenderPass<'_>,
        index_buffer: &GpuIndexBuffer,
        buffer: &GpuIndexedIndirectBuffer,
        commands: FfiRange,
    ) -> bool,
    copy_buffer_fn: unsafe extern "C-unwind" fn(
        this: *const c_void,
        src: FfiBufferRef,
        src_offset: usize,
        dst: FfiBufferRef,
        dst_offset: usize,
        size: usize,
    ) -> bool,
    draw_to_surface_fn: unsafe extern "C-unwind" fn(
        this: *const c_void,
        pass: FfiRenderPass<'_>,
        ops: GpuPassOps<[f32; 4]>,
        vertices: FfiRange,
        instances: FfiRange,
    ) -> bool,
    dispatch_fn: unsafe extern "C-unwind" fn(this: *const c_void, pass: FfiComputePass<'_>, workgroups: FfiArray<usize, 3>) -> bool,
    dispatch_indirect_fn: unsafe extern "C-unwind" fn(
        this: *const c_void,
        pass: FfiComputePass<'_>,
        buffer: &GpuDispatchIndirectBuffer,
        index: usize,
    ) -> bool,
    create_dispatch_indirect_buffer_fn: unsafe extern "C-unwind" fn(
        this: *const c_void,
        label: FfiOption<FfiStrSliceRef<'_>>,
        len: usize,
    ) -> GpuDispatchIndirectBuffer,
    clear_textures_fn: unsafe extern "C-unwind" fn(
        this: *const c_void,
        label: FfiOption<FfiStrSliceRef<'_>>,
        colors: FfiSliceRef<'_, GpuClearColor<'_>>,
        depth: Option<&GpuClearDepth<'_>>,
    ) -> bool,
    copy_texture_fn: unsafe extern "C-unwind" fn(this: *const c_void, src: &GpuTexture, dst: &GpuTexture) -> bool,
    read_texture_fn: unsafe extern "C-unwind" fn(
        this: *const c_void,
        texture: &GpuTexture,
        mip_level: usize,
        layer: usize,
    ) -> FfiOption<FfiVec<u8>>,
    read_buffer_fn: unsafe extern "C-unwind" fn(this: *const c_void, id: VersionIndex, size: usize) -> FfiOption<FfiVec<u8>>,
    flush_fn: unsafe extern "C-unwind" fn(this: *const c_void),
    sync_batching_mode_fn: unsafe extern "C-unwind" fn(this: *const c_void) -> GpuSyncBatchingMode,
    set_sync_batching_mode_fn: unsafe extern "C-unwind" fn(this: *const c_void, mode: GpuSyncBatchingMode),
    clone_fn: unsafe extern "C-unwind" fn(this: *const c_void) -> FfiDroppable,
}

fn label_to_ffi(label: Option<&str>) -> FfiOption<FfiStrSliceRef<'_>> {
    label.map(FfiStrSliceRef::from_slice).into()
}

fn label_from_ffi(label: FfiOption<FfiStrSliceRef<'_>>) -> Option<&str> {
    label.into_option().map(FfiStrSliceRef::into_slice)
}

unsafe fn inner_ref<'a>(this: *const c_void) -> &'a RenderApiInner {
    unsafe { &*(this as *const Arc<RenderApiInner>) }
}

// todo: rename
#[repr(C)]
pub struct RenderApi {
    data: FfiDroppable,
    vtable: FfiStaticRef<RenderApiVTable>,
}

// the data is an `Arc<RenderApiInner>`, which is `Send + Sync`
unsafe impl Send for RenderApi {}
unsafe impl Sync for RenderApi {}

impl RenderApi {
    pub fn new(window: impl HasWindowHandle + HasDisplayHandle + Send + Sync + 'static, size: [usize; 2]) -> Option<Self> {
        RenderApiInner::new(window, size).map(Self::from_inner)
    }

    pub fn new_headless() -> Option<Self> {
        RenderApiInner::new_headless().map(Self::from_inner)
    }

    #[cfg(test)]
    fn inner(&self) -> &RenderApiInner {
        unsafe { inner_ref(self.data.get()) }
    }

    fn from_inner(inner: RenderApiInner) -> Self {
        unsafe extern "C-unwind" fn ffi_surface_size(this: *const c_void) -> FfiArray<usize, 2> {
            FfiArray(unsafe { inner_ref(this) }.surface_size())
        }
        unsafe extern "C-unwind" fn ffi_limits(this: *const c_void) -> GpuLimits {
            unsafe { inner_ref(this) }.limits()
        }
        unsafe extern "C-unwind" fn ffi_resize_surface(this: *const c_void, size: FfiArray<usize, 2>) {
            unsafe { inner_ref(this) }.resize_surface(size.0)
        }
        unsafe extern "C-unwind" fn ffi_set_vsync(this: *const c_void, is_vsync: bool) {
            unsafe { inner_ref(this) }.set_vsync(is_vsync)
        }
        unsafe extern "C-unwind" fn ffi_create_vertex_buffer(
            this: *const c_void,
            label: FfiOption<FfiStrSliceRef<'_>>,
            len: usize,
            layout: GpuVertexBufferLayout,
        ) -> GpuVertexBuffer {
            unsafe { inner_ref(this) }.create_vertex_buffer(label_from_ffi(label), len, layout)
        }
        unsafe extern "C-unwind" fn ffi_create_uniform_storage_buffer(
            this: *const c_void,
            label: FfiOption<FfiStrSliceRef<'_>>,
            size: usize,
        ) -> GpuUniformStorageBuffer {
            unsafe { inner_ref(this) }.create_uniform_storage_buffer(label_from_ffi(label), size)
        }
        unsafe extern "C-unwind" fn ffi_create_index_buffer(
            this: *const c_void,
            label: FfiOption<FfiStrSliceRef<'_>>,
            len: usize,
        ) -> GpuIndexBuffer {
            unsafe { inner_ref(this) }.create_index_buffer(label_from_ffi(label), len)
        }
        unsafe extern "C-unwind" fn ffi_create_indirect_buffer(
            this: *const c_void,
            label: FfiOption<FfiStrSliceRef<'_>>,
            len: usize,
        ) -> GpuIndirectBuffer {
            unsafe { inner_ref(this) }.create_indirect_buffer(label_from_ffi(label), len)
        }
        unsafe extern "C-unwind" fn ffi_create_indexed_indirect_buffer(
            this: *const c_void,
            label: FfiOption<FfiStrSliceRef<'_>>,
            len: usize,
        ) -> GpuIndexedIndirectBuffer {
            unsafe { inner_ref(this) }.create_indexed_indirect_buffer(label_from_ffi(label), len)
        }
        unsafe extern "C-unwind" fn ffi_create_texture(
            this: *const c_void,
            label: FfiOption<FfiStrSliceRef<'_>>,
            size: FfiArray<usize, 2>,
            dimension: GpuTextureDimension,
            format: GpuTextureFormat,
            mip_level_count: usize,
        ) -> GpuTexture {
            unsafe { inner_ref(this) }.create_texture(label_from_ffi(label), size.0, dimension, format, mip_level_count)
        }
        unsafe extern "C-unwind" fn ffi_create_sampler(
            this: *const c_void,
            label: FfiOption<FfiStrSliceRef<'_>>,
            filter: GpuFilterMode,
            compare: FfiOption<GpuCompareFunction>,
        ) -> GpuSampler {
            unsafe { inner_ref(this) }.create_sampler(label_from_ffi(label), filter, compare.into_option())
        }
        unsafe extern "C-unwind" fn ffi_create_shader(
            this: *const c_void,
            label: FfiOption<FfiStrSliceRef<'_>>,
            wgsl: FfiStrSliceRef<'_>,
            desc: GpuShaderDesc,
        ) -> FfiOption<GpuShader> {
            unsafe { inner_ref(this) }
                .create_shader(label_from_ffi(label), wgsl.into_slice(), desc)
                .into()
        }
        unsafe extern "C-unwind" fn ffi_create_compute_shader(
            this: *const c_void,
            label: FfiOption<FfiStrSliceRef<'_>>,
            wgsl: FfiStrSliceRef<'_>,
        ) -> FfiOption<GpuComputeShader> {
            unsafe { inner_ref(this) }
                .create_compute_shader(label_from_ffi(label), wgsl.into_slice())
                .into()
        }
        unsafe extern "C-unwind" fn ffi_write_buffer_with(
            this: *const c_void,
            id: VersionIndex,
            buffer_size: usize,
            offset: usize,
            size: usize,
            mut writer: FfiFnMutMut<'_, GpuBufferWriter<'static>, ()>,
        ) -> bool {
            unsafe { inner_ref(this) }.write_buffer_resource_with(id, buffer_size, offset, size, |bytes| {
                // not actually 'static: the caller side only hands it to an `FnOnce(GpuBufferWriter)`, which can't keep it
                let bytes = unsafe { std::mem::transmute::<GpuBufferWriter<'_>, GpuBufferWriter<'static>>(bytes) };
                writer.execute(bytes)
            })
        }
        unsafe extern "C-unwind" fn ffi_write_texture(
            this: *const c_void,
            texture: &GpuTexture,
            mip_level: usize,
            layer: usize,
            data: FfiSliceRef<'_, u8>,
        ) -> bool {
            unsafe { inner_ref(this) }.write_texture(texture, mip_level, layer, data.into_slice())
        }
        unsafe extern "C-unwind" fn ffi_draw(
            this: *const c_void,
            pass: FfiRenderPass<'_>,
            vertices: FfiRange,
            instances: FfiRange,
        ) -> bool {
            unsafe { inner_ref(this) }.draw(pass, vertices.into_range(), instances.into_range())
        }
        unsafe extern "C-unwind" fn ffi_draw_indexed(
            this: *const c_void,
            pass: FfiRenderPass<'_>,
            index_buffer: &GpuIndexBuffer,
            indices: FfiRange,
            base_vertex: i32,
            instances: FfiRange,
        ) -> bool {
            unsafe { inner_ref(this) }.draw_indexed(pass, index_buffer, indices.into_range(), base_vertex, instances.into_range())
        }
        unsafe extern "C-unwind" fn ffi_draw_indirect(
            this: *const c_void,
            pass: FfiRenderPass<'_>,
            buffer: &GpuIndirectBuffer,
            commands: FfiRange,
        ) -> bool {
            unsafe { inner_ref(this) }.draw_indirect(pass, buffer, commands.into_range())
        }
        unsafe extern "C-unwind" fn ffi_draw_indexed_indirect(
            this: *const c_void,
            pass: FfiRenderPass<'_>,
            index_buffer: &GpuIndexBuffer,
            buffer: &GpuIndexedIndirectBuffer,
            commands: FfiRange,
        ) -> bool {
            unsafe { inner_ref(this) }.draw_indexed_indirect(pass, index_buffer, buffer, commands.into_range())
        }
        unsafe extern "C-unwind" fn ffi_copy_buffer(
            this: *const c_void,
            src: FfiBufferRef,
            src_offset: usize,
            dst: FfiBufferRef,
            dst_offset: usize,
            size: usize,
        ) -> bool {
            unsafe { inner_ref(this) }.copy_buffer(src, src_offset, dst, dst_offset, size)
        }
        unsafe extern "C-unwind" fn ffi_draw_to_surface(
            this: *const c_void,
            pass: FfiRenderPass<'_>,
            ops: GpuPassOps<[f32; 4]>,
            vertices: FfiRange,
            instances: FfiRange,
        ) -> bool {
            unsafe { inner_ref(this) }.draw_to_surface(pass, ops, vertices.into_range(), instances.into_range())
        }
        unsafe extern "C-unwind" fn ffi_dispatch(
            this: *const c_void,
            pass: FfiComputePass<'_>,
            workgroups: FfiArray<usize, 3>,
        ) -> bool {
            unsafe { inner_ref(this) }.dispatch(pass, workgroups.0)
        }
        unsafe extern "C-unwind" fn ffi_dispatch_indirect(
            this: *const c_void,
            pass: FfiComputePass<'_>,
            buffer: &GpuDispatchIndirectBuffer,
            index: usize,
        ) -> bool {
            unsafe { inner_ref(this) }.dispatch_indirect(pass, buffer, index)
        }
        unsafe extern "C-unwind" fn ffi_create_dispatch_indirect_buffer(
            this: *const c_void,
            label: FfiOption<FfiStrSliceRef<'_>>,
            len: usize,
        ) -> GpuDispatchIndirectBuffer {
            unsafe { inner_ref(this) }.create_dispatch_indirect_buffer(label_from_ffi(label), len)
        }
        unsafe extern "C-unwind" fn ffi_clear_textures(
            this: *const c_void,
            label: FfiOption<FfiStrSliceRef<'_>>,
            colors: FfiSliceRef<'_, GpuClearColor<'_>>,
            depth: Option<&GpuClearDepth<'_>>,
        ) -> bool {
            unsafe { inner_ref(this) }.clear_textures(label_from_ffi(label), colors.into_slice(), depth)
        }
        unsafe extern "C-unwind" fn ffi_copy_texture(this: *const c_void, src: &GpuTexture, dst: &GpuTexture) -> bool {
            unsafe { inner_ref(this) }.copy_texture(src, dst)
        }
        unsafe extern "C-unwind" fn ffi_read_texture(
            this: *const c_void,
            texture: &GpuTexture,
            mip_level: usize,
            layer: usize,
        ) -> FfiOption<FfiVec<u8>> {
            unsafe { inner_ref(this) }
                .read_texture(texture, mip_level, layer)
                .map(FfiVec::from)
                .into()
        }
        unsafe extern "C-unwind" fn ffi_read_buffer(this: *const c_void, id: VersionIndex, size: usize) -> FfiOption<FfiVec<u8>> {
            unsafe { inner_ref(this) }.read_buffer(id, size).map(FfiVec::from).into()
        }
        unsafe extern "C-unwind" fn ffi_flush(this: *const c_void) {
            unsafe { inner_ref(this) }.flush();
        }
        unsafe extern "C-unwind" fn ffi_sync_batching_mode(this: *const c_void) -> GpuSyncBatchingMode {
            unsafe { inner_ref(this) }.sync_batching_mode()
        }
        unsafe extern "C-unwind" fn ffi_set_sync_batching_mode(this: *const c_void, mode: GpuSyncBatchingMode) {
            unsafe { inner_ref(this) }.set_sync_batching_mode(mode)
        }
        unsafe extern "C-unwind" fn ffi_clone(this: *const c_void) -> FfiDroppable {
            FfiDroppable::new(Arc::clone(unsafe { &*(this as *const Arc<RenderApiInner>) }))
        }

        Self {
            data: FfiDroppable::new(Arc::new(inner)),
            vtable: FfiStaticRef::new(&RenderApiVTable {
                surface_size_fn: ffi_surface_size,
                limits_fn: ffi_limits,
                resize_surface_fn: ffi_resize_surface,
                set_vsync_fn: ffi_set_vsync,
                create_vertex_buffer_fn: ffi_create_vertex_buffer,
                create_uniform_storage_buffer_fn: ffi_create_uniform_storage_buffer,
                create_index_buffer_fn: ffi_create_index_buffer,
                create_indirect_buffer_fn: ffi_create_indirect_buffer,
                create_indexed_indirect_buffer_fn: ffi_create_indexed_indirect_buffer,
                create_texture_fn: ffi_create_texture,
                create_sampler_fn: ffi_create_sampler,
                create_shader_fn: ffi_create_shader,
                create_compute_shader_fn: ffi_create_compute_shader,
                write_buffer_with_fn: ffi_write_buffer_with,
                write_texture_fn: ffi_write_texture,
                draw_fn: ffi_draw,
                draw_indexed_fn: ffi_draw_indexed,
                draw_indirect_fn: ffi_draw_indirect,
                draw_indexed_indirect_fn: ffi_draw_indexed_indirect,
                copy_buffer_fn: ffi_copy_buffer,
                draw_to_surface_fn: ffi_draw_to_surface,
                dispatch_fn: ffi_dispatch,
                dispatch_indirect_fn: ffi_dispatch_indirect,
                create_dispatch_indirect_buffer_fn: ffi_create_dispatch_indirect_buffer,
                clear_textures_fn: ffi_clear_textures,
                copy_texture_fn: ffi_copy_texture,
                read_texture_fn: ffi_read_texture,
                read_buffer_fn: ffi_read_buffer,
                flush_fn: ffi_flush,
                sync_batching_mode_fn: ffi_sync_batching_mode,
                set_sync_batching_mode_fn: ffi_set_sync_batching_mode,
                clone_fn: ffi_clone,
            }),
        }
    }

    pub fn clone(&self) -> Self {
        Self {
            data: unsafe { (self.vtable.clone_fn)(self.data.get()) },
            vtable: self.vtable,
        }
    }

    pub fn surface_size(&self) -> [usize; 2] {
        unsafe { (self.vtable.surface_size_fn)(self.data.get()) }.0
    }

    pub fn limits(&self) -> GpuLimits {
        unsafe { (self.vtable.limits_fn)(self.data.get()) }
    }

    pub fn resize_surface(&self, size: [usize; 2]) {
        unsafe { (self.vtable.resize_surface_fn)(self.data.get(), FfiArray(size)) }
    }

    pub fn set_vsync(&self, is_vsync: bool) {
        unsafe { (self.vtable.set_vsync_fn)(self.data.get(), is_vsync) }
    }

    pub fn flush(&self) {
        unsafe { (self.vtable.flush_fn)(self.data.get()) }
    }

    pub fn sync_batching_mode(&self) -> GpuSyncBatchingMode {
        unsafe { (self.vtable.sync_batching_mode_fn)(self.data.get()) }
    }

    pub fn set_sync_batching_mode(&self, mode: GpuSyncBatchingMode) {
        unsafe { (self.vtable.set_sync_batching_mode_fn)(self.data.get(), mode) }
    }

    pub fn create_vertex_buffer(&self, label: Option<&str>, len: usize, layout: GpuVertexBufferLayout) -> GpuVertexBuffer {
        unsafe { (self.vtable.create_vertex_buffer_fn)(self.data.get(), label_to_ffi(label), len, layout) }
    }

    pub fn create_uniform_storage_buffer(&self, label: Option<&str>, size: usize) -> GpuUniformStorageBuffer {
        unsafe { (self.vtable.create_uniform_storage_buffer_fn)(self.data.get(), label_to_ffi(label), size) }
    }

    pub fn create_index_buffer(&self, label: Option<&str>, len: usize) -> GpuIndexBuffer {
        unsafe { (self.vtable.create_index_buffer_fn)(self.data.get(), label_to_ffi(label), len) }
    }

    pub fn create_indirect_buffer(&self, label: Option<&str>, len: usize) -> GpuIndirectBuffer {
        unsafe { (self.vtable.create_indirect_buffer_fn)(self.data.get(), label_to_ffi(label), len) }
    }

    pub fn create_indexed_indirect_buffer(&self, label: Option<&str>, len: usize) -> GpuIndexedIndirectBuffer {
        unsafe { (self.vtable.create_indexed_indirect_buffer_fn)(self.data.get(), label_to_ffi(label), len) }
    }

    pub fn create_texture(
        &self,
        label: Option<&str>,
        size: [usize; 2],
        dimension: GpuTextureDimension,
        format: GpuTextureFormat,
        mip_level_count: usize,
    ) -> GpuTexture {
        unsafe {
            (self.vtable.create_texture_fn)(
                self.data.get(),
                label_to_ffi(label),
                FfiArray(size),
                dimension,
                format,
                mip_level_count,
            )
        }
    }

    pub fn create_sampler(&self, label: Option<&str>, filter: GpuFilterMode) -> GpuSampler {
        unsafe { (self.vtable.create_sampler_fn)(self.data.get(), label_to_ffi(label), filter, FfiOption::None) }
    }

    pub fn create_comparison_sampler(&self, label: Option<&str>, filter: GpuFilterMode, compare: GpuCompareFunction) -> GpuSampler {
        unsafe { (self.vtable.create_sampler_fn)(self.data.get(), label_to_ffi(label), filter, FfiOption::Some(compare)) }
    }

    pub fn create_shader(&self, label: Option<&str>, wgsl: &str, desc: GpuShaderDesc) -> Option<GpuShader> {
        unsafe { (self.vtable.create_shader_fn)(self.data.get(), label_to_ffi(label), FfiStrSliceRef::from_slice(wgsl), desc) }
            .into_option()
    }

    pub fn create_compute_shader(&self, label: Option<&str>, wgsl: &str) -> Option<GpuComputeShader> {
        unsafe { (self.vtable.create_compute_shader_fn)(self.data.get(), label_to_ffi(label), FfiStrSliceRef::from_slice(wgsl)) }
            .into_option()
    }

    pub fn write_vertex_buffer_with(
        &self,
        buffer: &GpuVertexBuffer,
        offset: usize,
        size: usize,
        writer: impl FnOnce(GpuBufferWriter),
    ) -> bool {
        self.write_buffer_with(buffer.id, buffer.size(), offset, size, writer)
    }

    pub fn write_uniform_storage_buffer_with(
        &self,
        buffer: &GpuUniformStorageBuffer,
        offset: usize,
        size: usize,
        writer: impl FnOnce(GpuBufferWriter),
    ) -> bool {
        self.write_buffer_with(buffer.id, buffer.size, offset, size, writer)
    }

    pub fn write_index_buffer_with(
        &self,
        buffer: &GpuIndexBuffer,
        offset: usize,
        size: usize,
        writer: impl FnOnce(GpuBufferWriter),
    ) -> bool {
        self.write_buffer_with(buffer.id, buffer.size(), offset, size, writer)
    }

    pub fn write_indirect_buffer_with(
        &self,
        buffer: &GpuIndirectBuffer,
        offset: usize,
        size: usize,
        writer: impl FnOnce(GpuBufferWriter),
    ) -> bool {
        self.write_buffer_with(buffer.id, buffer.size(), offset, size, writer)
    }

    pub fn write_indexed_indirect_buffer_with(
        &self,
        buffer: &GpuIndexedIndirectBuffer,
        offset: usize,
        size: usize,
        writer: impl FnOnce(GpuBufferWriter),
    ) -> bool {
        self.write_buffer_with(buffer.id, buffer.size(), offset, size, writer)
    }

    pub fn write_indirect_buffer(&self, buffer: &GpuIndirectBuffer, first: usize, args: &[GpuDrawIndirectArgs]) -> bool {
        if first.checked_add(args.len()).is_none_or(|end| end > buffer.len) {
            return false;
        }

        let size = GpuDrawIndirectArgs::SIZE;
        self.write_indirect_buffer_with(buffer, first * size, args.len() * size, |mut writer| {
            for (i, args) in args.iter().enumerate() {
                args.write_to(&mut writer, i * size);
            }
        })
    }

    pub fn write_indexed_indirect_buffer(
        &self,
        buffer: &GpuIndexedIndirectBuffer,
        first: usize,
        args: &[GpuDrawIndexedIndirectArgs],
    ) -> bool {
        if first.checked_add(args.len()).is_none_or(|end| end > buffer.len) {
            return false;
        }

        let size = GpuDrawIndexedIndirectArgs::SIZE;
        self.write_indexed_indirect_buffer_with(buffer, first * size, args.len() * size, |mut writer| {
            for (i, args) in args.iter().enumerate() {
                args.write_to(&mut writer, i * size);
            }
        })
    }

    fn write_buffer_with(
        &self,
        id: VersionIndex,
        buffer_size: usize,
        offset: usize,
        size: usize,
        writer: impl FnOnce(GpuBufferWriter),
    ) -> bool {
        let mut writer = Some(writer);
        let mut writer = |bytes: GpuBufferWriter<'static>| {
            if let Some(writer) = writer.take() {
                writer(bytes);
            }
        };

        unsafe { (self.vtable.write_buffer_with_fn)(self.data.get(), id, buffer_size, offset, size, FfiFnMutMut::new(&mut writer)) }
    }

    pub fn write_texture(&self, texture: &GpuTexture, mip_level: usize, layer: usize, data: &[u8]) -> bool {
        unsafe { (self.vtable.write_texture_fn)(self.data.get(), texture, mip_level, layer, FfiSliceRef::from_slice(data)) }
    }

    pub fn draw(&self, pass: &GpuRenderPass, vertices: Range<usize>, instances: Range<usize>) -> bool {
        pass.with_ffi(|pass| unsafe {
            (self.vtable.draw_fn)(
                self.data.get(),
                pass,
                FfiRange::from_range(vertices),
                FfiRange::from_range(instances),
            )
        })
    }

    pub fn draw_indexed(
        &self,
        pass: &GpuRenderPass,
        index_buffer: &GpuIndexBuffer,
        indices: Range<usize>,
        base_vertex: i32,
        instances: Range<usize>,
    ) -> bool {
        pass.with_ffi(|pass| unsafe {
            (self.vtable.draw_indexed_fn)(
                self.data.get(),
                pass,
                index_buffer,
                FfiRange::from_range(indices),
                base_vertex,
                FfiRange::from_range(instances),
            )
        })
    }

    pub fn draw_indirect(&self, pass: &GpuRenderPass, buffer: &GpuIndirectBuffer, index: usize) -> bool {
        self.multi_draw_indirect(pass, buffer, index..index.saturating_add(1))
    }

    pub fn multi_draw_indirect(&self, pass: &GpuRenderPass, buffer: &GpuIndirectBuffer, commands: Range<usize>) -> bool {
        pass.with_ffi(|pass| unsafe {
            (self.vtable.draw_indirect_fn)(self.data.get(), pass, buffer, FfiRange::from_range(commands))
        })
    }

    pub fn draw_indexed_indirect(
        &self,
        pass: &GpuRenderPass,
        index_buffer: &GpuIndexBuffer,
        buffer: &GpuIndexedIndirectBuffer,
        index: usize,
    ) -> bool {
        self.multi_draw_indexed_indirect(pass, index_buffer, buffer, index..index.saturating_add(1))
    }

    pub fn multi_draw_indexed_indirect(
        &self,
        pass: &GpuRenderPass,
        index_buffer: &GpuIndexBuffer,
        buffer: &GpuIndexedIndirectBuffer,
        commands: Range<usize>,
    ) -> bool {
        pass.with_ffi(|pass| unsafe {
            (self.vtable.draw_indexed_indirect_fn)(self.data.get(), pass, index_buffer, buffer, FfiRange::from_range(commands))
        })
    }

    // byte offsets and size
    pub fn copy_buffer<'a, 'b>(
        &self,
        src: impl Into<GpuBufferRef<'a>>,
        src_offset: usize,
        dst: impl Into<GpuBufferRef<'b>>,
        dst_offset: usize,
        size: usize,
    ) -> bool {
        let (src, dst) = (src.into().to_ffi(), dst.into().to_ffi());
        unsafe { (self.vtable.copy_buffer_fn)(self.data.get(), src, src_offset, dst, dst_offset, size) }
    }

    // todo: allow several draws per frame
    pub fn draw_to_surface(
        &self,
        pass: &GpuRenderPass,
        ops: GpuPassOps<[f32; 4]>,
        vertices: Range<usize>,
        instances: Range<usize>,
    ) -> bool {
        pass.with_ffi(|pass| unsafe {
            (self.vtable.draw_to_surface_fn)(
                self.data.get(),
                pass,
                ops,
                FfiRange::from_range(vertices),
                FfiRange::from_range(instances),
            )
        })
    }

    pub fn dispatch(&self, pass: &GpuComputePass) -> bool {
        with_ffi_compute_pass(pass.label, pass.shader, pass.bind_groups, |ffi_pass| unsafe {
            (self.vtable.dispatch_fn)(self.data.get(), ffi_pass, FfiArray(pass.workgroups))
        })
    }

    pub fn dispatch_indirect(&self, pass: &GpuIndirectComputePass, buffer: &GpuDispatchIndirectBuffer, index: usize) -> bool {
        with_ffi_compute_pass(pass.label, pass.shader, pass.bind_groups, |ffi_pass| unsafe {
            (self.vtable.dispatch_indirect_fn)(self.data.get(), ffi_pass, buffer, index)
        })
    }

    pub fn create_dispatch_indirect_buffer(&self, label: Option<&str>, len: usize) -> GpuDispatchIndirectBuffer {
        unsafe { (self.vtable.create_dispatch_indirect_buffer_fn)(self.data.get(), label_to_ffi(label), len) }
    }

    pub fn write_dispatch_indirect_buffer_with(
        &self,
        buffer: &GpuDispatchIndirectBuffer,
        offset: usize,
        size: usize,
        writer: impl FnOnce(GpuBufferWriter),
    ) -> bool {
        self.write_buffer_with(buffer.id, buffer.size(), offset, size, writer)
    }

    pub fn write_dispatch_indirect_buffer(
        &self,
        buffer: &GpuDispatchIndirectBuffer,
        first: usize,
        args: &[GpuDispatchIndirectArgs],
    ) -> bool {
        if first.checked_add(args.len()).is_none_or(|end| end > buffer.len) {
            return false;
        }

        let size = GpuDispatchIndirectArgs::SIZE;
        self.write_dispatch_indirect_buffer_with(buffer, first * size, args.len() * size, |mut writer| {
            for (i, args) in args.iter().enumerate() {
                args.write_to(&mut writer, i * size);
            }
        })
    }

    // blocks until the GPU has finished all submitted work
    pub fn read_dispatch_indirect_buffer(&self, buffer: &GpuDispatchIndirectBuffer) -> Option<Vec<GpuDispatchIndirectArgs>> {
        let bytes = unsafe { (self.vtable.read_buffer_fn)(self.data.get(), buffer.id, buffer.size()) }.into_option()?;
        Some(
            bytes
                .chunks_exact(GpuDispatchIndirectArgs::SIZE)
                .map(GpuDispatchIndirectArgs::from_bytes)
                .collect(),
        )
    }

    pub fn clear_textures(&self, label: Option<&str>, colors: &[GpuClearColor], depth: Option<&GpuClearDepth>) -> bool {
        unsafe { (self.vtable.clear_textures_fn)(self.data.get(), label_to_ffi(label), FfiSliceRef::from_slice(colors), depth) }
    }

    pub fn clear_color_texture(
        &self,
        label: Option<&str>,
        texture: &GpuTexture,
        mip_level: usize,
        layer: usize,
        color: [f32; 4],
    ) -> bool {
        self.clear_textures(
            label,
            &[GpuClearColor {
                texture,
                mip_level,
                layer,
                color,
            }],
            None,
        )
    }

    pub fn clear_depth_texture(
        &self,
        label: Option<&str>,
        texture: &GpuTexture,
        mip_level: usize,
        layer: usize,
        depth: f32,
    ) -> bool {
        self.clear_textures(
            label,
            &[],
            Some(&GpuClearDepth {
                texture,
                mip_level,
                layer,
                depth,
            }),
        )
    }

    pub fn copy_texture(&self, src: &GpuTexture, dst: &GpuTexture) -> bool {
        unsafe { (self.vtable.copy_texture_fn)(self.data.get(), src, dst) }
    }

    // blocks until the GPU has finished all submitted work
    pub fn read_uniform_storage_buffer(&self, buffer: &GpuUniformStorageBuffer) -> Option<FfiVec<u8>> {
        unsafe { (self.vtable.read_buffer_fn)(self.data.get(), buffer.id, buffer.size) }.into_option()
    }

    // blocks until the GPU has finished all submitted work
    pub fn read_indirect_buffer(&self, buffer: &GpuIndirectBuffer) -> Option<Vec<GpuDrawIndirectArgs>> {
        let bytes = unsafe { (self.vtable.read_buffer_fn)(self.data.get(), buffer.id, buffer.size()) }.into_option()?;
        Some(
            bytes
                .chunks_exact(GpuDrawIndirectArgs::SIZE)
                .map(GpuDrawIndirectArgs::from_bytes)
                .collect(),
        )
    }

    // blocks until the GPU has finished all submitted work
    pub fn read_indexed_indirect_buffer(&self, buffer: &GpuIndexedIndirectBuffer) -> Option<Vec<GpuDrawIndexedIndirectArgs>> {
        let bytes = unsafe { (self.vtable.read_buffer_fn)(self.data.get(), buffer.id, buffer.size()) }.into_option()?;
        Some(
            bytes
                .chunks_exact(GpuDrawIndexedIndirectArgs::SIZE)
                .map(GpuDrawIndexedIndirectArgs::from_bytes)
                .collect(),
        )
    }

    pub fn read_texture(&self, texture: &GpuTexture, mip_level: usize, layer: usize) -> Option<FfiVec<u8>> {
        unsafe { (self.vtable.read_texture_fn)(self.data.get(), texture, mip_level, layer) }.into_option()
    }
}

#[repr(C)]
#[derive(Clone)]
pub struct GpuShader {
    id: VersionIndex,
    desc: GpuShaderDesc,
    bind_group_layouts: FfiArc<GpuBindGroupLayouts>,
    _guard: SharedResourceGuard,
}

impl GpuShader {
    pub fn id(&self) -> GpuResourceId {
        GpuResourceId(ResourceKey::Shader(self.id))
    }

    pub fn desc(&self) -> &GpuShaderDesc {
        &self.desc
    }

    pub fn bind_group_layouts(&self) -> &[FfiVec<GpuBindGroupLayoutEntry>] {
        &self.bind_group_layouts
    }

    pub fn bind_group_layout_entry(&self, group: usize, binding: usize) -> Option<&GpuBindGroupLayoutEntry> {
        self.bind_group_layouts()
            .get(group)?
            .iter()
            .find(|entry| entry.binding == binding)
    }
}

#[repr(C)]
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct GpuLimits {
    pub max_storage_textures_per_shader_stage: usize,
    pub max_texture_array_layers: usize,
    pub supports_indirect_draws: bool,
}

#[repr(C)]
#[derive(Clone)]
pub struct GpuComputeShader {
    id: VersionIndex,
    bind_group_layouts: FfiArc<GpuBindGroupLayouts>,
    workgroup_size: [usize; 3],
    _guard: SharedResourceGuard,
}

impl GpuComputeShader {
    pub fn id(&self) -> GpuResourceId {
        GpuResourceId(ResourceKey::ComputeShader(self.id))
    }

    pub fn bind_group_layouts(&self) -> &[FfiVec<GpuBindGroupLayoutEntry>] {
        &self.bind_group_layouts
    }

    pub fn bind_group_layout_entry(&self, group: usize, binding: usize) -> Option<&GpuBindGroupLayoutEntry> {
        self.bind_group_layouts()
            .get(group)?
            .iter()
            .find(|entry| entry.binding == binding)
    }

    pub fn workgroup_size(&self) -> [usize; 3] {
        self.workgroup_size
    }
}

#[repr(C)]
pub struct GpuComputePass<'a> {
    pub label: Option<&'a str>,
    pub shader: &'a GpuComputeShader,
    pub bind_groups: &'a [&'a [(usize, GpuBinding<'a>)]],
    pub workgroups: [usize; 3],
}

#[repr(C)]
pub struct GpuIndirectComputePass<'a> {
    pub label: Option<&'a str>,
    pub shader: &'a GpuComputeShader,
    pub bind_groups: &'a [&'a [(usize, GpuBinding<'a>)]],
}

#[repr(C)]
#[derive(Clone, Debug, PartialEq, Serializable, Reflectable)]
pub struct GpuShaderDesc {
    pub topology: GpuPrimitiveTopology,
    pub front_face: GpuFrontFace,
    pub cull_mode: GpuCullMode,
    pub blend: GpuBlendState,
    pub write_mask: GpuColorWrites,
    pub depth_write: bool,
    pub depth_compare: GpuCompareFunction,
}

impl Default for GpuShaderDesc {
    fn default() -> Self {
        Self {
            topology: Default::default(),
            front_face: Default::default(),
            cull_mode: Default::default(),
            blend: Default::default(),
            write_mask: Default::default(),
            depth_write: true,
            depth_compare: Default::default(),
        }
    }
}

#[repr(C)]
#[derive(Default, Copy, Clone, Debug, Hash, PartialEq, Eq, PartialOrd, Ord, Serializable, Reflectable)]
pub enum GpuPrimitiveTopology {
    PointList,
    LineList,
    LineStrip,
    #[default]
    TriangleList,
    TriangleStrip,
}

impl GpuPrimitiveTopology {
    pub(crate) fn to_wgpu(self) -> wgpu::PrimitiveTopology {
        match self {
            Self::PointList => wgpu::PrimitiveTopology::PointList,
            Self::LineList => wgpu::PrimitiveTopology::LineList,
            Self::LineStrip => wgpu::PrimitiveTopology::LineStrip,
            Self::TriangleList => wgpu::PrimitiveTopology::TriangleList,
            Self::TriangleStrip => wgpu::PrimitiveTopology::TriangleStrip,
        }
    }
}

#[repr(C)]
#[derive(Default, Copy, Clone, Debug, Hash, PartialEq, Eq, PartialOrd, Ord, Serializable, Reflectable)]
pub enum GpuFrontFace {
    #[default]
    Ccw,
    Cw,
}

impl GpuFrontFace {
    pub(crate) fn to_wgpu(self) -> wgpu::FrontFace {
        match self {
            Self::Ccw => wgpu::FrontFace::Ccw,
            Self::Cw => wgpu::FrontFace::Cw,
        }
    }
}

#[repr(C)]
#[derive(Default, Copy, Clone, Debug, Hash, PartialEq, Eq, PartialOrd, Ord, Serializable, Reflectable)]
pub enum GpuCullMode {
    None,
    Front,
    #[default]
    Back,
}

impl GpuCullMode {
    pub(crate) fn to_wgpu(self) -> Option<wgpu::Face> {
        match self {
            Self::None => None,
            Self::Front => Some(wgpu::Face::Front),
            Self::Back => Some(wgpu::Face::Back),
        }
    }
}

#[repr(C)]
#[derive(Copy, Clone, Debug, Hash, PartialEq, Eq, PartialOrd, Ord, Serializable, Reflectable)]
pub struct GpuBlendState {
    pub color: GpuBlendComponent,
    pub alpha: GpuBlendComponent,
}

impl GpuBlendState {
    pub const REPLACE: Self = Self {
        color: GpuBlendComponent::REPLACE,
        alpha: GpuBlendComponent::REPLACE,
    };

    pub const ALPHA_BLENDING: Self = Self {
        color: GpuBlendComponent {
            src_factor: GpuBlendFactor::SrcAlpha,
            dst_factor: GpuBlendFactor::OneMinusSrcAlpha,
            operation: GpuBlendOperation::Add,
        },
        alpha: GpuBlendComponent::OVER,
    };

    pub const PREMULTIPLIED_ALPHA_BLENDING: Self = Self {
        color: GpuBlendComponent::OVER,
        alpha: GpuBlendComponent::OVER,
    };

    pub(crate) fn to_wgpu(self) -> Option<wgpu::BlendState> {
        Some(wgpu::BlendState {
            color: self.color.to_wgpu(),
            alpha: self.alpha.to_wgpu(),
        })
    }
}

impl Default for GpuBlendState {
    fn default() -> Self {
        Self::REPLACE
    }
}

#[repr(C)]
#[derive(Copy, Clone, Debug, Hash, PartialEq, Eq, PartialOrd, Ord, Serializable, Reflectable)]
pub struct GpuBlendComponent {
    pub src_factor: GpuBlendFactor,
    pub dst_factor: GpuBlendFactor,
    pub operation: GpuBlendOperation,
}

impl Default for GpuBlendComponent {
    fn default() -> Self {
        Self::REPLACE
    }
}

impl GpuBlendComponent {
    pub const REPLACE: Self = Self {
        src_factor: GpuBlendFactor::One,
        dst_factor: GpuBlendFactor::Zero,
        operation: GpuBlendOperation::Add,
    };

    pub const OVER: Self = Self {
        src_factor: GpuBlendFactor::One,
        dst_factor: GpuBlendFactor::OneMinusSrcAlpha,
        operation: GpuBlendOperation::Add,
    };

    fn to_wgpu(self) -> wgpu::BlendComponent {
        wgpu::BlendComponent {
            src_factor: self.src_factor.to_wgpu(),
            dst_factor: self.dst_factor.to_wgpu(),
            operation: self.operation.to_wgpu(),
        }
    }
}

// todo: constant factors (needs a way to set the blend constant) and dual-source `Src1*` factors
#[repr(C)]
#[derive(Default, Copy, Clone, Debug, Hash, PartialEq, Eq, PartialOrd, Ord, Serializable, Reflectable)]
pub enum GpuBlendFactor {
    Zero,
    #[default]
    One,
    Src,
    OneMinusSrc,
    SrcAlpha,
    OneMinusSrcAlpha,
    Dst,
    OneMinusDst,
    DstAlpha,
    OneMinusDstAlpha,
    SrcAlphaSaturated,
}

impl GpuBlendFactor {
    fn to_wgpu(self) -> wgpu::BlendFactor {
        match self {
            Self::Zero => wgpu::BlendFactor::Zero,
            Self::One => wgpu::BlendFactor::One,
            Self::Src => wgpu::BlendFactor::Src,
            Self::OneMinusSrc => wgpu::BlendFactor::OneMinusSrc,
            Self::SrcAlpha => wgpu::BlendFactor::SrcAlpha,
            Self::OneMinusSrcAlpha => wgpu::BlendFactor::OneMinusSrcAlpha,
            Self::Dst => wgpu::BlendFactor::Dst,
            Self::OneMinusDst => wgpu::BlendFactor::OneMinusDst,
            Self::DstAlpha => wgpu::BlendFactor::DstAlpha,
            Self::OneMinusDstAlpha => wgpu::BlendFactor::OneMinusDstAlpha,
            Self::SrcAlphaSaturated => wgpu::BlendFactor::SrcAlphaSaturated,
        }
    }
}

#[repr(C)]
#[derive(Default, Copy, Clone, Debug, Hash, PartialEq, Eq, PartialOrd, Ord, Serializable, Reflectable)]
pub enum GpuBlendOperation {
    #[default]
    Add,
    Subtract,
    ReverseSubtract,
    Min,
    Max,
}

impl GpuBlendOperation {
    fn to_wgpu(self) -> wgpu::BlendOperation {
        match self {
            Self::Add => wgpu::BlendOperation::Add,
            Self::Subtract => wgpu::BlendOperation::Subtract,
            Self::ReverseSubtract => wgpu::BlendOperation::ReverseSubtract,
            Self::Min => wgpu::BlendOperation::Min,
            Self::Max => wgpu::BlendOperation::Max,
        }
    }
}

// todo: per-channel write masks
#[repr(C)]
#[derive(Default, Copy, Clone, Debug, Hash, PartialEq, Eq, PartialOrd, Ord, Serializable, Reflectable)]
pub enum GpuColorWrites {
    #[default]
    All,
    Color,
}

impl GpuColorWrites {
    pub(crate) fn to_wgpu(self) -> wgpu::ColorWrites {
        match self {
            Self::All => wgpu::ColorWrites::ALL,
            Self::Color => wgpu::ColorWrites::COLOR,
        }
    }
}

#[repr(C)]
#[derive(Default, Copy, Clone, Debug, Hash, PartialEq, Eq, PartialOrd, Ord, Serializable, Reflectable)]
pub enum GpuCompareFunction {
    Never,
    Less,
    Equal,
    LessEqual,
    Greater,
    NotEqual,
    #[default]
    GreaterEqual,
    Always,
}

impl GpuCompareFunction {
    pub(crate) fn to_wgpu(self) -> wgpu::CompareFunction {
        match self {
            Self::Never => wgpu::CompareFunction::Never,
            Self::Less => wgpu::CompareFunction::Less,
            Self::Equal => wgpu::CompareFunction::Equal,
            Self::LessEqual => wgpu::CompareFunction::LessEqual,
            Self::Greater => wgpu::CompareFunction::Greater,
            Self::NotEqual => wgpu::CompareFunction::NotEqual,
            Self::GreaterEqual => wgpu::CompareFunction::GreaterEqual,
            Self::Always => wgpu::CompareFunction::Always,
        }
    }
}

#[repr(C)]
pub struct GpuRenderPass<'a> {
    pub label: Option<&'a str>,
    pub shader: &'a GpuShader,
    pub target: Option<GpuRenderPassTarget<'a>>,
    pub depth: Option<GpuRenderPassDepth<'a>>,
    pub bind_groups: &'a [&'a [(usize, GpuBinding<'a>)]],
    pub vertex_buffers: &'a [&'a GpuVertexBuffer],
    pub viewport: Option<GpuViewport>,
    pub scissor: Option<GpuScissor>,
}

#[repr(C)]
#[derive(Copy, Clone)]
pub enum GpuBinding<'a> {
    // `None` binds all mip levels; a layer binds that single layer as a D2 view, `None` the texture in its own dimension
    Texture {
        texture: &'a GpuTexture,
        mip_level: Option<usize>,
        layer: Option<usize>,
    },
    Sampler(&'a GpuSampler),
    Buffer(&'a GpuUniformStorageBuffer),
    // storage buffer bindings only
    VertexBuffer(&'a GpuVertexBuffer),
    IndexBuffer(&'a GpuIndexBuffer),
    IndirectBuffer(&'a GpuIndirectBuffer),
    IndexedIndirectBuffer(&'a GpuIndexedIndirectBuffer),
    DispatchIndirectBuffer(&'a GpuDispatchIndirectBuffer),
}

impl<'a> GpuBinding<'a> {
    fn to_ffi(self) -> FfiBinding<'a> {
        match self {
            Self::Texture {
                texture,
                mip_level,
                layer,
            } => FfiBinding::Texture {
                texture,
                mip_level: mip_level.into(),
                layer: layer.into(),
            },
            Self::Sampler(sampler) => FfiBinding::Sampler(sampler),
            Self::Buffer(buffer) => FfiBinding::Buffer(buffer),
            Self::VertexBuffer(buffer) => FfiBinding::VertexBuffer(buffer),
            Self::IndexBuffer(buffer) => FfiBinding::IndexBuffer(buffer),
            Self::IndirectBuffer(buffer) => FfiBinding::IndirectBuffer(buffer),
            Self::IndexedIndirectBuffer(buffer) => FfiBinding::IndexedIndirectBuffer(buffer),
            Self::DispatchIndirectBuffer(buffer) => FfiBinding::DispatchIndirectBuffer(buffer),
        }
    }
}

#[repr(C)]
#[derive(Clone)]
pub enum GpuBindingOwned {
    // see `GpuBinding::Texture`
    Texture {
        texture: GpuTexture,
        mip_level: Option<usize>,
        layer: Option<usize>,
    },
    Sampler(GpuSampler),
    Buffer(GpuUniformStorageBuffer),
    // storage buffer bindings only
    VertexBuffer(GpuVertexBuffer),
    IndexBuffer(GpuIndexBuffer),
    IndirectBuffer(GpuIndirectBuffer),
    IndexedIndirectBuffer(GpuIndexedIndirectBuffer),
    DispatchIndirectBuffer(GpuDispatchIndirectBuffer),
}

impl GpuBindingOwned {
    pub fn as_binding(&self) -> GpuBinding<'_> {
        match self {
            Self::Texture {
                texture,
                mip_level,
                layer,
            } => GpuBinding::Texture {
                texture,
                mip_level: *mip_level,
                layer: *layer,
            },
            Self::Sampler(sampler) => GpuBinding::Sampler(sampler),
            Self::Buffer(buffer) => GpuBinding::Buffer(buffer),
            Self::VertexBuffer(buffer) => GpuBinding::VertexBuffer(buffer),
            Self::IndexBuffer(buffer) => GpuBinding::IndexBuffer(buffer),
            Self::IndirectBuffer(buffer) => GpuBinding::IndirectBuffer(buffer),
            Self::IndexedIndirectBuffer(buffer) => GpuBinding::IndexedIndirectBuffer(buffer),
            Self::DispatchIndirectBuffer(buffer) => GpuBinding::DispatchIndirectBuffer(buffer),
        }
    }
}

impl GpuRenderPass<'_> {
    fn with_ffi<R>(&self, f: impl FnOnce(FfiRenderPass) -> R) -> R {
        let bind_group_entries = flatten_bind_groups(self.bind_groups);

        f(FfiRenderPass {
            label: label_to_ffi(self.label),
            shader: self.shader,
            target: self.target.as_ref(),
            depth: self.depth.as_ref(),
            bind_group_entries: FfiSliceRef::from_slice(&bind_group_entries),
            bind_group_count: self.bind_groups.len(),
            vertex_buffers: FfiSliceRef::from_slice(self.vertex_buffers),
            viewport: self.viewport.as_ref(),
            scissor: self.scissor.as_ref(),
        })
    }
}

#[repr(C)]
#[derive(Default, Copy, Clone, Debug, PartialEq)]
pub struct GpuViewport {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub min_depth: f32,
    pub max_depth: f32,
}

#[repr(C)]
#[derive(Default, Copy, Clone, Debug, Hash, PartialEq, Eq)]
pub struct GpuScissor {
    pub x: usize,
    pub y: usize,
    pub width: usize,
    pub height: usize,
}

#[repr(C)]
#[derive(Default, Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum GpuPassOps<T> {
    Clear(T),
    #[default]
    Load,
}

impl GpuPassOps<[f32; 4]> {
    fn to_wgpu(self) -> LoadOp<wgpu::Color> {
        match self {
            Self::Clear(color) => {
                let [r, g, b, a] = color.map(|f| f as f64);

                LoadOp::Clear(wgpu::Color { r, g, b, a })
            }
            Self::Load => LoadOp::Load,
        }
    }
}
impl GpuPassOps<f32> {
    fn to_wgpu(self) -> LoadOp<f32> {
        match self {
            Self::Clear(color) => LoadOp::Clear(color),
            Self::Load => LoadOp::Load,
        }
    }
}

#[repr(C)]
pub struct GpuRenderPassTarget<'a> {
    pub view: &'a GpuTexture,
    pub mip_level: usize,
    pub layer: usize,
    pub ops: GpuPassOps<[f32; 4]>,
}
#[repr(C)]
pub struct GpuRenderPassDepth<'a> {
    pub view: &'a GpuTexture,
    pub mip_level: usize,
    pub layer: usize,
    pub ops: GpuPassOps<f32>,
}

pub const MAX_CLEAR_COLORS: usize = 8;

#[repr(C)]
pub struct GpuClearColor<'a> {
    pub texture: &'a GpuTexture,
    pub mip_level: usize,
    pub layer: usize,
    pub color: [f32; 4],
}
#[repr(C)]
pub struct GpuClearDepth<'a> {
    pub texture: &'a GpuTexture,
    pub mip_level: usize,
    pub layer: usize,
    pub depth: f32,
}

#[repr(C)]
#[derive(Clone)]
pub struct GpuTexture {
    id: VersionIndex,
    format: GpuTextureFormat,
    size: [usize; 2],
    dimension: GpuTextureDimension,
    mip_level_count: usize,
    _guard: SharedResourceGuard,
}

impl GpuTexture {
    pub fn id(&self) -> GpuResourceId {
        GpuResourceId(ResourceKey::Texture(self.id))
    }

    pub fn format(&self) -> GpuTextureFormat {
        self.format
    }

    pub fn size(&self) -> [usize; 2] {
        self.size
    }

    pub fn dimension(&self) -> GpuTextureDimension {
        self.dimension
    }

    pub fn layer_count(&self) -> usize {
        self.dimension.layer_count()
    }

    pub fn mip_level_count(&self) -> usize {
        self.mip_level_count
    }
}

#[repr(C)]
#[derive(Default, Copy, Clone, Debug, Hash, PartialEq, Eq, PartialOrd, Ord)]
pub enum GpuTextureDimension {
    #[default]
    D2,
    D2Array {
        layers: usize,
    },
    Cube,
}

impl GpuTextureDimension {
    pub const CUBE_FACE_COUNT: usize = 6;

    pub fn layer_count(self) -> usize {
        match self {
            Self::D2 => 1,
            Self::D2Array { layers } => layers,
            Self::Cube => Self::CUBE_FACE_COUNT,
        }
    }

    pub fn view_dimension(self) -> GpuTextureViewDimension {
        match self {
            Self::D2 => GpuTextureViewDimension::D2,
            Self::D2Array { .. } => GpuTextureViewDimension::D2Array,
            Self::Cube => GpuTextureViewDimension::Cube,
        }
    }
}

#[repr(C)]
#[derive(Default, Copy, Clone, Debug, Hash, PartialEq, Eq, PartialOrd, Ord)]
pub enum GpuTextureViewDimension {
    #[default]
    D2,
    D2Array,
    Cube,
}

impl GpuTextureViewDimension {
    pub(crate) fn to_wgpu(self) -> wgpu::TextureViewDimension {
        match self {
            Self::D2 => wgpu::TextureViewDimension::D2,
            Self::D2Array => wgpu::TextureViewDimension::D2Array,
            Self::Cube => wgpu::TextureViewDimension::Cube,
        }
    }
}

#[repr(C)]
#[derive(Default, Copy, Clone, Debug, Hash, PartialEq, Eq, PartialOrd, Ord)]
pub enum GpuTextureFormat {
    Rgba8Unorm,
    #[default]
    Rgba8UnormSrgb,
    Rgba16Float,
    Rg16Float,
    R32Float,
    Depth32Float,
}

impl GpuTextureFormat {
    pub(crate) fn to_wgpu(self) -> wgpu::TextureFormat {
        match self {
            Self::Rgba8Unorm => wgpu::TextureFormat::Rgba8Unorm,
            Self::Rgba8UnormSrgb => wgpu::TextureFormat::Rgba8UnormSrgb,
            Self::Rgba16Float => wgpu::TextureFormat::Rgba16Float,
            Self::Rg16Float => wgpu::TextureFormat::Rg16Float,
            Self::R32Float => wgpu::TextureFormat::R32Float,
            Self::Depth32Float => wgpu::TextureFormat::Depth32Float,
        }
    }
    fn bytes_per_pixel(self) -> u32 {
        match self {
            Self::Rgba8Unorm | Self::Rgba8UnormSrgb | Self::Rg16Float | Self::R32Float | Self::Depth32Float => 4,
            Self::Rgba16Float => 8,
        }
    }
    fn is_copy_compatible(self, other: Self) -> bool {
        self.to_wgpu().remove_srgb_suffix() == other.to_wgpu().remove_srgb_suffix()
    }
    // depth formats can't be copy destinations, and sRGB and Rg16Float formats can't be storage textures
    fn usages(self) -> wgpu::TextureUsages {
        let color = wgpu::TextureUsages::COPY_SRC
            | wgpu::TextureUsages::COPY_DST
            | wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::RENDER_ATTACHMENT;

        match self {
            Self::Rgba8UnormSrgb | Self::Rg16Float => color,
            Self::Rgba8Unorm | Self::Rgba16Float | Self::R32Float => color | wgpu::TextureUsages::STORAGE_BINDING,
            Self::Depth32Float => {
                wgpu::TextureUsages::COPY_SRC | wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::RENDER_ATTACHMENT
            }
        }
    }
}

#[repr(C)]
#[derive(Clone)]
pub struct GpuSampler {
    id: VersionIndex,
    _guard: SharedResourceGuard,
}

impl GpuSampler {
    pub fn id(&self) -> GpuResourceId {
        GpuResourceId(ResourceKey::Sampler(self.id))
    }
}

#[repr(C)]
#[derive(Default, Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum GpuFilterMode {
    #[default]
    Nearest,
    Linear,
}

impl GpuFilterMode {
    fn to_wgpu(self) -> wgpu::FilterMode {
        match self {
            Self::Nearest => wgpu::FilterMode::Nearest,
            Self::Linear => wgpu::FilterMode::Linear,
        }
    }

    fn to_wgpu_mipmap(self) -> wgpu::MipmapFilterMode {
        match self {
            Self::Nearest => wgpu::MipmapFilterMode::Nearest,
            Self::Linear => wgpu::MipmapFilterMode::Linear,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{bind_group_layout_name, bind_group_name, buffers::GpuVertexStepMode, pipeline_layout_name, pipeline_name};

    const FULLSCREEN_WGSL: &str = r#"
        @vertex
        fn vs_main(@builtin(vertex_index) index: u32) -> @builtin(position) vec4f {
            let uv = vec2f(f32((index << 1) & 2), f32(index & 2));
            return vec4f(uv * 2.0 - 1.0, 0.0, 1.0);
        }

        @fragment
        fn fs_main() -> @location(0) vec4f {
            return vec4f(1.0);
        }
    "#;

    fn pass_without_target(shader: &GpuShader) -> GpuRenderPass<'_> {
        GpuRenderPass {
            label: None,
            shader,
            target: None,
            depth: None,
            bind_groups: &[],
            vertex_buffers: &[],
            viewport: None,
            scissor: None,
        }
    }

    #[test]
    fn draws_into_a_texture_without_a_surface() {
        let Some(api) = RenderApi::new_headless() else {
            return;
        };

        let shader = api.create_shader(None, FULLSCREEN_WGSL, GpuShaderDesc::default()).unwrap();
        let target = api.create_texture(None, [4, 4], GpuTextureDimension::D2, GpuTextureFormat::Rgba8Unorm, 1);

        let pass = GpuRenderPass {
            label: None,
            target: Some(GpuRenderPassTarget {
                view: &target,
                mip_level: 0,
                layer: 0,
                ops: GpuPassOps::Clear([0.0; 4]),
            }),
            ..pass_without_target(&shader)
        };

        assert!(api.draw(&pass, 0..3, 0..1));
    }

    const COLOR_FORMATS: [GpuTextureFormat; 4] = [
        GpuTextureFormat::Rgba8Unorm,
        GpuTextureFormat::Rgba8UnormSrgb,
        GpuTextureFormat::Rgba16Float,
        GpuTextureFormat::Rg16Float,
    ];

    #[test]
    fn creates_and_draws_into_textures_of_all_formats() {
        let Some(api) = RenderApi::new_headless() else {
            return;
        };

        let shader = api.create_shader(None, FULLSCREEN_WGSL, GpuShaderDesc::default()).unwrap();
        let depth = api.create_texture(None, [4, 4], GpuTextureDimension::D2, GpuTextureFormat::Depth32Float, 1);

        for format in COLOR_FORMATS {
            let _with_mips = api.create_texture(None, [4, 4], GpuTextureDimension::D2, format, 3);
            let target = api.create_texture(None, [4, 4], GpuTextureDimension::D2, format, 1);

            let pass = GpuRenderPass {
                label: None,
                target: Some(GpuRenderPassTarget {
                    view: &target,
                    mip_level: 0,
                    layer: 0,
                    ops: GpuPassOps::Clear([0.0; 4]),
                }),
                depth: Some(GpuRenderPassDepth {
                    view: &depth,
                    mip_level: 0,
                    layer: 0,
                    ops: GpuPassOps::Clear(1.0),
                }),
                ..pass_without_target(&shader)
            };

            assert!(api.draw(&pass, 0..3, 0..1));
        }
    }

    #[test]
    fn draws_with_engine_blend_states_and_write_masks() {
        let Some(api) = RenderApi::new_headless() else {
            return;
        };

        let additive = GpuBlendComponent {
            src_factor: GpuBlendFactor::One,
            dst_factor: GpuBlendFactor::One,
            operation: GpuBlendOperation::Add,
        };
        let descs = [
            (GpuBlendState::REPLACE, GpuColorWrites::All),
            (GpuBlendState::ALPHA_BLENDING, GpuColorWrites::All),
            (GpuBlendState::PREMULTIPLIED_ALPHA_BLENDING, GpuColorWrites::All),
            (
                GpuBlendState {
                    color: GpuBlendComponent {
                        src_factor: GpuBlendFactor::SrcAlpha,
                        ..additive
                    },
                    alpha: additive,
                },
                GpuColorWrites::All,
            ),
            (
                GpuBlendState {
                    color: additive,
                    alpha: additive,
                },
                GpuColorWrites::All,
            ),
            (GpuBlendState::ALPHA_BLENDING, GpuColorWrites::Color),
        ];

        let target = api.create_texture(None, [4, 4], GpuTextureDimension::D2, GpuTextureFormat::Rgba16Float, 1);

        for (blend, write_mask) in descs {
            let desc = GpuShaderDesc {
                blend,
                write_mask,
                ..Default::default()
            };
            let shader = api.create_shader(None, FULLSCREEN_WGSL, desc).unwrap();

            let pass = GpuRenderPass {
                label: None,
                target: Some(GpuRenderPassTarget {
                    view: &target,
                    mip_level: 0,
                    layer: 0,
                    ops: GpuPassOps::Clear([0.0; 4]),
                }),
                ..pass_without_target(&shader)
            };

            assert!(api.draw(&pass, 0..3, 0..1), "{blend:?} {write_mask:?}");
        }
    }

    fn read_texture_rgba8(api: &RenderApi, texture: &GpuTexture, mip_level: usize) -> Vec<u8> {
        api.read_texture(texture, mip_level, 0).unwrap().to_vec()
    }

    #[test]
    fn read_texture_rejects_depth_and_missing_mips() {
        let Some(api) = RenderApi::new_headless() else {
            return;
        };

        let depth = api.create_texture(None, [4, 4], GpuTextureDimension::D2, GpuTextureFormat::Depth32Float, 1);
        let color = api.create_texture(None, [4, 4], GpuTextureDimension::D2, GpuTextureFormat::Rgba16Float, 1);

        assert!(api.read_texture(&depth, 0, 0).is_none());
        assert!(api.read_texture(&color, 1, 0).is_none());
        assert_eq!(api.read_texture(&color, 0, 0).map(|data| data.len()), Some(4 * 4 * 8));
    }

    #[test]
    fn reads_back_uniform_storage_buffers() {
        let Some(api) = RenderApi::new_headless() else {
            return;
        };

        let buffer = api.create_uniform_storage_buffer(None, 16);
        assert!(api.write_uniform_storage_buffer_with(&buffer, 4, 8, |mut bytes| bytes.copy_from_slice(&[1, 2, 3, 4, 5, 6, 7, 8])));

        let data = api.read_uniform_storage_buffer(&buffer).unwrap();
        assert_eq!(data.to_vec(), [0, 0, 0, 0, 1, 2, 3, 4, 5, 6, 7, 8, 0, 0, 0, 0]);
    }

    #[test]
    fn copies_between_buffers() {
        let Some(api) = RenderApi::new_headless() else {
            return;
        };

        let indices = api.create_index_buffer(None, 4);
        assert!(api.write_index_buffer_with(&indices, 0, 16, |mut bytes| bytes.copy_from_slice(&[1u8; 16])));
        let buffer = api.create_uniform_storage_buffer(None, 16);

        assert!(api.copy_buffer(&indices, 4, &buffer, 8, 8));
        assert_eq!(
            api.read_uniform_storage_buffer(&buffer).unwrap().to_vec(),
            [[0; 8], [1; 8]].concat()
        );

        assert!(!api.copy_buffer(&buffer, 0, &buffer, 8, 4), "same buffer");
        assert!(!api.copy_buffer(&indices, 2, &buffer, 0, 4), "unaligned");
        assert!(!api.copy_buffer(&indices, 8, &buffer, 0, 12), "source out of range");
        assert!(!api.copy_buffer(&indices, 0, &buffer, 12, 8), "destination out of range");
        assert!(api.copy_buffer(&indices, 0, &buffer, 0, 0));
    }

    #[test]
    fn clears_color_textures_but_not_with_depth() {
        let Some(api) = RenderApi::new_headless() else {
            return;
        };

        for format in COLOR_FORMATS {
            for mip_level_count in [1, 3] {
                let texture = api.create_texture(None, [4, 4], GpuTextureDimension::D2, format, mip_level_count);

                assert!(
                    api.clear_color_texture(None, &texture, 0, 0, [0.0, 0.5, 1.0, 1.0]),
                    "{format:?} {mip_level_count}"
                );
                assert!(
                    !api.clear_depth_texture(None, &texture, 0, 0, 1.0),
                    "{format:?} {mip_level_count}"
                );
            }
        }
    }

    #[test]
    fn clears_depth_textures_but_not_with_color() {
        let Some(api) = RenderApi::new_headless() else {
            return;
        };

        let texture = api.create_texture(None, [4, 4], GpuTextureDimension::D2, GpuTextureFormat::Depth32Float, 1);

        assert!(api.clear_depth_texture(None, &texture, 0, 0, 1.0));
        assert!(!api.clear_color_texture(None, &texture, 0, 0, [0.0; 4]));
    }

    #[test]
    fn clear_sets_the_pixels() {
        let Some(api) = RenderApi::new_headless() else {
            return;
        };

        let texture = api.create_texture(None, [4, 4], GpuTextureDimension::D2, GpuTextureFormat::Rgba8Unorm, 1);

        assert!(api.clear_color_texture(None, &texture, 0, 0, [1.0, 0.0, 1.0, 0.0]));

        let pixels = read_texture_rgba8(&api, &texture, 0);

        assert_eq!(pixels, [255, 0, 255, 0].repeat(16));
    }

    #[test]
    fn clears_several_textures_in_one_pass() {
        let Some(api) = RenderApi::new_headless() else {
            return;
        };

        let a = api.create_texture(None, [4, 4], GpuTextureDimension::D2, GpuTextureFormat::Rgba8Unorm, 1);
        let b = api.create_texture(None, [4, 4], GpuTextureDimension::D2, GpuTextureFormat::Rgba8Unorm, 1);
        let depth = api.create_texture(None, [4, 4], GpuTextureDimension::D2, GpuTextureFormat::Depth32Float, 1);

        assert!(api.clear_textures(
            None,
            &[
                GpuClearColor {
                    texture: &a,
                    mip_level: 0,
                    layer: 0,
                    color: [1.0, 0.0, 1.0, 0.0],
                },
                GpuClearColor {
                    texture: &b,
                    mip_level: 0,
                    layer: 0,
                    color: [0.0, 1.0, 0.0, 1.0],
                },
            ],
            Some(&GpuClearDepth {
                texture: &depth,
                mip_level: 0,
                layer: 0,
                depth: 0.0,
            }),
        ));

        assert_eq!(read_texture_rgba8(&api, &a, 0), [255, 0, 255, 0].repeat(16));
        assert_eq!(read_texture_rgba8(&api, &b, 0), [0, 255, 0, 255].repeat(16));
    }

    #[test]
    fn rejects_invalid_combined_clears() {
        let Some(api) = RenderApi::new_headless() else {
            return;
        };

        let color = api.create_texture(None, [4, 4], GpuTextureDimension::D2, GpuTextureFormat::Rgba8Unorm, 2);
        let small = api.create_texture(None, [2, 2], GpuTextureDimension::D2, GpuTextureFormat::Rgba8Unorm, 1);
        let depth = api.create_texture(None, [4, 4], GpuTextureDimension::D2, GpuTextureFormat::Depth32Float, 1);
        let clear_color = |texture, mip_level| GpuClearColor {
            texture,
            mip_level,
            layer: 0,
            color: [0.0; 4],
        };
        let clear_depth = |texture| GpuClearDepth {
            texture,
            mip_level: 0,
            layer: 0,
            depth: 0.0,
        };

        assert!(!api.clear_textures(None, &[], None));
        assert!(!api.clear_textures(None, &[clear_color(&color, 0), clear_color(&small, 0)], None));
        assert!(!api.clear_textures(None, &[clear_color(&depth, 0)], None));
        assert!(!api.clear_textures(None, &[], Some(&clear_depth(&color))));
        assert!(!api.clear_textures(None, &[clear_color(&color, 2)], None));
        assert!(api.clear_textures(None, &[clear_color(&color, 1), clear_color(&small, 0)], None));
        assert!(!api.clear_textures(None, &[clear_color(&color, 1)], Some(&clear_depth(&depth))));
    }

    #[test]
    fn clears_a_single_mip_level() {
        let Some(api) = RenderApi::new_headless() else {
            return;
        };

        let texture = api.create_texture(None, [4, 4], GpuTextureDimension::D2, GpuTextureFormat::Rgba8Unorm, 3);

        assert_eq!(texture.mip_level_count(), 3);
        assert!(api.clear_color_texture(None, &texture, 0, 0, [1.0, 0.0, 0.0, 1.0]));
        assert!(api.clear_color_texture(None, &texture, 1, 0, [0.0, 1.0, 0.0, 1.0]));
        assert!(api.clear_color_texture(None, &texture, 2, 0, [0.0, 0.0, 1.0, 1.0]));

        assert_eq!(read_texture_rgba8(&api, &texture, 0), [255, 0, 0, 255].repeat(16));
        assert_eq!(read_texture_rgba8(&api, &texture, 1), [0, 255, 0, 255].repeat(4));
        assert_eq!(read_texture_rgba8(&api, &texture, 2), [0, 0, 255, 255]);
    }

    #[test]
    fn draws_into_a_single_mip_level() {
        let Some(api) = RenderApi::new_headless() else {
            return;
        };

        let shader = api.create_shader(None, FULLSCREEN_WGSL, GpuShaderDesc::default()).unwrap();
        let texture = api.create_texture(None, [4, 4], GpuTextureDimension::D2, GpuTextureFormat::Rgba8Unorm, 3);

        for mip_level in 0..3 {
            for clear_level in 0..3 {
                assert!(api.clear_color_texture(None, &texture, clear_level, 0, [0.0; 4]));
            }

            let pass = GpuRenderPass {
                label: None,
                target: Some(GpuRenderPassTarget {
                    view: &texture,
                    mip_level,
                    layer: 0,
                    ops: GpuPassOps::Load,
                }),
                ..pass_without_target(&shader)
            };

            assert!(api.draw(&pass, 0..3, 0..1), "{mip_level}");

            for read_level in 0..3 {
                let pixel = match read_level == mip_level {
                    true => [255; 4],
                    false => [0; 4],
                };
                let pixel_count = 16 >> (2 * read_level);

                assert_eq!(
                    read_texture_rgba8(&api, &texture, read_level),
                    pixel.repeat(pixel_count),
                    "{mip_level} {read_level}"
                );
            }
        }
    }

    const SAMPLE_MIP_WGSL: &str = r#"
        @group(0) @binding(0) var tex: texture_2d<f32>;
        @group(0) @binding(1) var samp: sampler;

        @vertex
        fn vs_main(@builtin(vertex_index) index: u32) -> @builtin(position) vec4f {
            let uv = vec2f(f32((index << 1) & 2), f32(index & 2));
            return vec4f(uv * 2.0 - 1.0, 0.0, 1.0);
        }

        @fragment
        fn fs_main() -> @location(0) vec4f {
            return textureSampleLevel(tex, samp, vec2f(0.5), 0.0);
        }
    "#;

    fn draw_sampling_mip(
        api: &RenderApi,
        shader: &GpuShader,
        target: &GpuTexture,
        target_mip_level: usize,
        texture: &GpuTexture,
        mip_level: Option<usize>,
        sampler: &GpuSampler,
    ) -> bool {
        let bindings = [
            (
                0,
                GpuBinding::Texture {
                    texture,
                    mip_level,
                    layer: None,
                },
            ),
            (1, GpuBinding::Sampler(sampler)),
        ];
        let bind_groups: [&[(usize, GpuBinding)]; 1] = [&bindings];

        let pass = GpuRenderPass {
            label: None,
            target: Some(GpuRenderPassTarget {
                view: target,
                mip_level: target_mip_level,
                layer: 0,
                ops: GpuPassOps::Load,
            }),
            bind_groups: &bind_groups,
            ..pass_without_target(shader)
        };

        api.draw(&pass, 0..3, 0..1)
    }

    const GROUP_1_ONLY_WGSL: &str = r#"
        @group(1) @binding(2) var tex: texture_2d<f32>;
        @group(1) @binding(3) var samp: sampler;

        @vertex
        fn vs_main(@builtin(vertex_index) index: u32) -> @builtin(position) vec4f {
            let uv = vec2f(f32((index << 1) & 2), f32(index & 2));
            return vec4f(uv * 2.0 - 1.0, 0.0, 1.0);
        }

        @fragment
        fn fs_main() -> @location(0) vec4f {
            return textureSampleLevel(tex, samp, vec2f(0.5), 0.0);
        }
    "#;

    fn draw_with_bind_groups(
        api: &RenderApi,
        shader: &GpuShader,
        target: &GpuTexture,
        bind_groups: &[&[(usize, GpuBinding)]],
    ) -> bool {
        let pass = GpuRenderPass {
            label: None,
            target: Some(GpuRenderPassTarget {
                view: target,
                mip_level: 0,
                layer: 0,
                ops: GpuPassOps::Load,
            }),
            bind_groups,
            ..pass_without_target(shader)
        };

        api.draw(&pass, 0..3, 0..1)
    }

    #[test]
    fn ignores_bindings_and_groups_the_shader_does_not_declare() {
        let Some(api) = RenderApi::new_headless() else {
            return;
        };

        let target = api.create_texture(None, [4, 4], GpuTextureDimension::D2, GpuTextureFormat::Rgba8Unorm, 1);
        let texture = api.create_texture(None, [4, 4], GpuTextureDimension::D2, GpuTextureFormat::Rgba8Unorm, 1);
        let sampler = api.create_sampler(None, GpuFilterMode::Linear);
        let buffer = api.create_uniform_storage_buffer(None, 16);

        let tex = GpuBinding::Texture {
            texture: &texture,
            mip_level: None,
            layer: None,
        };
        let samp = GpuBinding::Sampler(&sampler);
        let buf = GpuBinding::Buffer(&buffer);

        let sample_mip = api.create_shader(None, SAMPLE_MIP_WGSL, GpuShaderDesc::default()).unwrap();
        let fullscreen = api.create_shader(None, FULLSCREEN_WGSL, GpuShaderDesc::default()).unwrap();
        let group_1_only = api.create_shader(None, GROUP_1_ONLY_WGSL, GpuShaderDesc::default()).unwrap();

        assert!(draw_with_bind_groups(
            &api,
            &sample_mip,
            &target,
            &[&[(0, tex), (1, samp), (5, buf)]]
        ));
        assert!(draw_with_bind_groups(
            &api,
            &sample_mip,
            &target,
            &[&[(0, tex), (1, samp)], &[(0, buf)]]
        ));
        assert!(draw_with_bind_groups(&api, &fullscreen, &target, &[&[(0, tex)], &[(0, buf)]]));
        assert!(draw_with_bind_groups(
            &api,
            &group_1_only,
            &target,
            &[&[], &[(2, tex), (3, samp)]]
        ));
        assert!(draw_with_bind_groups(
            &api,
            &group_1_only,
            &target,
            &[&[(0, buf)], &[(3, samp), (2, tex), (4, buf)]]
        ));
    }

    #[test]
    fn fails_when_declared_bindings_are_missing_mistyped_or_duplicated() {
        let Some(api) = RenderApi::new_headless() else {
            return;
        };

        let target = api.create_texture(None, [4, 4], GpuTextureDimension::D2, GpuTextureFormat::Rgba8Unorm, 1);
        let texture = api.create_texture(None, [4, 4], GpuTextureDimension::D2, GpuTextureFormat::Rgba8Unorm, 1);
        let sampler = api.create_sampler(None, GpuFilterMode::Linear);
        let buffer = api.create_uniform_storage_buffer(None, 16);

        let tex = GpuBinding::Texture {
            texture: &texture,
            mip_level: None,
            layer: None,
        };
        let samp = GpuBinding::Sampler(&sampler);
        let buf = GpuBinding::Buffer(&buffer);

        let sample_mip = api.create_shader(None, SAMPLE_MIP_WGSL, GpuShaderDesc::default()).unwrap();
        let fullscreen = api.create_shader(None, FULLSCREEN_WGSL, GpuShaderDesc::default()).unwrap();
        let group_1_only = api.create_shader(None, GROUP_1_ONLY_WGSL, GpuShaderDesc::default()).unwrap();

        assert!(!draw_with_bind_groups(&api, &sample_mip, &target, &[]));
        assert!(!draw_with_bind_groups(&api, &sample_mip, &target, &[&[(0, tex)]]));
        assert!(!draw_with_bind_groups(&api, &sample_mip, &target, &[&[(0, samp), (1, samp)]]));
        assert!(!draw_with_bind_groups(&api, &sample_mip, &target, &[&[(0, tex), (1, buf)]]));
        assert!(!draw_with_bind_groups(
            &api,
            &sample_mip,
            &target,
            &[&[(0, tex), (1, samp), (0, tex)]]
        ));
        assert!(!draw_with_bind_groups(
            &api,
            &sample_mip,
            &target,
            &[&[(0, tex), (1, samp), (5, buf), (5, buf)]]
        ));
        assert!(!draw_with_bind_groups(
            &api,
            &sample_mip,
            &target,
            &[&[(0, tex), (1, samp)], &[(0, buf), (0, buf)]]
        ));
        assert!(!draw_with_bind_groups(&api, &fullscreen, &target, &[&[(0, buf), (0, buf)]]));
        assert!(!draw_with_bind_groups(
            &api,
            &group_1_only,
            &target,
            &[&[(2, tex), (3, samp)]]
        ));
        assert!(!draw_with_bind_groups(
            &api,
            &group_1_only,
            &target,
            &[&[(2, tex), (3, samp)], &[(2, tex)]]
        ));
    }

    #[test]
    fn draws_a_mip_level_from_the_previous_one() {
        let Some(api) = RenderApi::new_headless() else {
            return;
        };

        let shader = api.create_shader(None, SAMPLE_MIP_WGSL, GpuShaderDesc::default()).unwrap();
        let sampler = api.create_sampler(None, GpuFilterMode::Linear);
        let texture = api.create_texture(None, [4, 4], GpuTextureDimension::D2, GpuTextureFormat::Rgba8Unorm, 3);

        assert!(api.clear_color_texture(None, &texture, 0, 0, [1.0, 0.0, 1.0, 0.0]));

        for mip_level in 1..3 {
            assert!(draw_sampling_mip(
                &api,
                &shader,
                &texture,
                mip_level,
                &texture,
                Some(mip_level - 1),
                &sampler
            ));
        }

        assert_eq!(read_texture_rgba8(&api, &texture, 1), [255, 0, 255, 0].repeat(4));
        assert_eq!(read_texture_rgba8(&api, &texture, 2), [255, 0, 255, 0]);

        assert!(!draw_sampling_mip(&api, &shader, &texture, 1, &texture, None, &sampler));
        assert!(!draw_sampling_mip(&api, &shader, &texture, 1, &texture, Some(1), &sampler));
    }

    #[test]
    fn draws_into_a_depth_mip_level() {
        let Some(api) = RenderApi::new_headless() else {
            return;
        };

        let shader = api.create_shader(None, FULLSCREEN_WGSL, GpuShaderDesc::default()).unwrap();
        let target = api.create_texture(None, [4, 4], GpuTextureDimension::D2, GpuTextureFormat::Rgba8Unorm, 2);
        let depth = api.create_texture(None, [4, 4], GpuTextureDimension::D2, GpuTextureFormat::Depth32Float, 2);

        assert!(api.clear_depth_texture(None, &depth, 1, 0, 1.0));

        let pass = GpuRenderPass {
            label: None,
            target: Some(GpuRenderPassTarget {
                view: &target,
                mip_level: 1,
                layer: 0,
                ops: GpuPassOps::Clear([0.0; 4]),
            }),
            depth: Some(GpuRenderPassDepth {
                view: &depth,
                mip_level: 1,
                layer: 0,
                ops: GpuPassOps::Load,
            }),
            ..pass_without_target(&shader)
        };

        assert!(api.draw(&pass, 0..3, 0..1));
    }

    const SAMPLE_DEPTH_WGSL: &str = r#"
        @group(0) @binding(0) var depth_texture: texture_depth_2d;

        @vertex
        fn vs_main(@builtin(vertex_index) index: u32) -> @builtin(position) vec4f {
            let uv = vec2f(f32((index << 1) & 2), f32(index & 2));
            return vec4f(uv * 2.0 - 1.0, 0.0, 1.0);
        }

        @fragment
        fn fs_main(@builtin(position) position: vec4f) -> @location(0) vec4f {
            return vec4f(textureLoad(depth_texture, vec2<u32>(position.xy), 0));
        }
    "#;

    fn draw_sampling_own_depth(
        api: &RenderApi,
        shader: &GpuShader,
        target: &GpuTexture,
        depth: &GpuTexture,
        ops: GpuPassOps<f32>,
    ) -> bool {
        let entries = [(
            0,
            GpuBinding::Texture {
                texture: depth,
                mip_level: None,
                layer: None,
            },
        )];
        let groups = [entries.as_slice()];

        api.draw(
            &GpuRenderPass {
                label: None,
                target: Some(GpuRenderPassTarget {
                    view: target,
                    mip_level: 0,
                    layer: 0,
                    ops: GpuPassOps::Clear([0.0; 4]),
                }),
                depth: Some(GpuRenderPassDepth {
                    view: depth,
                    mip_level: 0,
                    layer: 0,
                    ops,
                }),
                bind_groups: &groups,
                ..pass_without_target(shader)
            },
            0..3,
            0..1,
        )
    }

    #[test]
    fn samples_its_depth_attachment_when_the_shader_does_not_write_depth() {
        let Some(api) = RenderApi::new_headless() else {
            return;
        };
        api.set_sync_batching_mode(GpuSyncBatchingMode::QueueUploads);

        let writing = GpuShaderDesc {
            depth_compare: GpuCompareFunction::Always,
            ..Default::default()
        };
        let read_only = GpuShaderDesc {
            depth_write: false,
            ..writing.clone()
        };
        let shader = api.create_shader(None, SAMPLE_DEPTH_WGSL, read_only).unwrap();
        let writing = api.create_shader(None, SAMPLE_DEPTH_WGSL, writing).unwrap();
        let target = api.create_texture(None, [4, 4], GpuTextureDimension::D2, GpuTextureFormat::Rgba8Unorm, 1);
        let depth = api.create_texture(None, [4, 4], GpuTextureDimension::D2, GpuTextureFormat::Depth32Float, 1);

        assert!(api.clear_depth_texture(None, &depth, 0, 0, 1.0));

        assert!(draw_sampling_own_depth(&api, &shader, &target, &depth, GpuPassOps::Load));
        assert_eq!(read_texture_rgba8(&api, &target, 0), [255; 4].repeat(16));

        assert!(!draw_sampling_own_depth(&api, &writing, &target, &depth, GpuPassOps::Load));
        assert!(!draw_sampling_own_depth(
            &api,
            &shader,
            &target,
            &depth,
            GpuPassOps::Clear(0.0)
        ));
    }

    #[test]
    fn rejects_out_of_range_mip_levels() {
        let Some(api) = RenderApi::new_headless() else {
            return;
        };

        let shader = api.create_shader(None, SAMPLE_MIP_WGSL, GpuShaderDesc::default()).unwrap();
        let sampler = api.create_sampler(None, GpuFilterMode::Linear);
        let target = api.create_texture(None, [4, 4], GpuTextureDimension::D2, GpuTextureFormat::Rgba8Unorm, 3);
        let texture = api.create_texture(None, [4, 4], GpuTextureDimension::D2, GpuTextureFormat::Rgba8Unorm, 3);
        let depth = api.create_texture(None, [4, 4], GpuTextureDimension::D2, GpuTextureFormat::Depth32Float, 1);

        assert!(draw_sampling_mip(&api, &shader, &target, 2, &texture, Some(2), &sampler));
        assert!(!draw_sampling_mip(&api, &shader, &target, 3, &texture, Some(2), &sampler));
        assert!(!draw_sampling_mip(&api, &shader, &target, 2, &texture, Some(3), &sampler));

        assert!(!api.clear_color_texture(None, &texture, 3, 0, [0.0; 4]));
        assert!(!api.clear_depth_texture(None, &depth, 1, 0, 1.0));

        let fullscreen = api.create_shader(None, FULLSCREEN_WGSL, GpuShaderDesc::default()).unwrap();
        let pass = GpuRenderPass {
            label: None,
            depth: Some(GpuRenderPassDepth {
                view: &depth,
                mip_level: 1,
                layer: 0,
                ops: GpuPassOps::Clear(1.0),
            }),
            ..pass_without_target(&fullscreen)
        };

        assert!(!api.draw(&pass, 0..3, 0..1));
    }

    #[test]
    fn dropping_a_texture_evicts_bind_groups_of_all_its_mip_levels() {
        let Some(api) = RenderApi::new_headless() else {
            return;
        };

        let shader = api.create_shader(None, SAMPLE_MIP_WGSL, GpuShaderDesc::default()).unwrap();
        let sampler = api.create_sampler(None, GpuFilterMode::Linear);
        let target = api.create_texture(None, [4, 4], GpuTextureDimension::D2, GpuTextureFormat::Rgba8Unorm, 1);
        let texture = api.create_texture(None, [4, 4], GpuTextureDimension::D2, GpuTextureFormat::Rgba8Unorm, 2);

        let bind_group_count = |api: &RenderApi| api.inner().state.lock().unwrap().cache.bind_groups().len();

        for mip_level in [None, Some(0), Some(1)] {
            assert!(draw_sampling_mip(&api, &shader, &target, 0, &texture, mip_level, &sampler));
        }
        assert_eq!(bind_group_count(&api), 3);

        drop(texture);
        assert_eq!(bind_group_count(&api), 0);
    }

    #[test]
    fn writes_color_textures_but_not_depth() {
        let Some(api) = RenderApi::new_headless() else {
            return;
        };

        for format in COLOR_FORMATS {
            let texture = api.create_texture(None, [4, 4], GpuTextureDimension::D2, format, 1);
            let data = vec![0; 4 * 4 * format.bytes_per_pixel() as usize];

            assert!(api.write_texture(&texture, 0, 0, &data));
        }

        let depth = api.create_texture(None, [4, 4], GpuTextureDimension::D2, GpuTextureFormat::Depth32Float, 1);

        assert!(!api.write_texture(&depth, 0, 0, &[0; 4 * 4 * 4]));
    }

    #[test]
    fn copy_sets_the_pixels() {
        let Some(api) = RenderApi::new_headless() else {
            return;
        };

        let src = api.create_texture(None, [4, 4], GpuTextureDimension::D2, GpuTextureFormat::Rgba8Unorm, 1);
        let dst = api.create_texture(None, [4, 4], GpuTextureDimension::D2, GpuTextureFormat::Rgba8Unorm, 1);

        assert!(api.clear_color_texture(None, &src, 0, 0, [1.0, 0.0, 1.0, 0.0]));
        assert!(api.clear_color_texture(None, &dst, 0, 0, [0.0, 1.0, 0.0, 1.0]));
        assert!(api.copy_texture(&src, &dst));

        let pixels = read_texture_rgba8(&api, &dst, 0);

        assert_eq!(pixels, [255, 0, 255, 0].repeat(16));
    }

    #[test]
    fn copies_between_srgb_and_linear() {
        let Some(api) = RenderApi::new_headless() else {
            return;
        };

        let linear = api.create_texture(None, [4, 4], GpuTextureDimension::D2, GpuTextureFormat::Rgba8Unorm, 1);
        let srgb = api.create_texture(None, [4, 4], GpuTextureDimension::D2, GpuTextureFormat::Rgba8UnormSrgb, 1);

        assert!(api.copy_texture(&linear, &srgb));
        assert!(api.copy_texture(&srgb, &linear));
    }

    #[test]
    fn copies_between_textures_with_different_mip_counts() {
        let Some(api) = RenderApi::new_headless() else {
            return;
        };

        let single = api.create_texture(None, [4, 4], GpuTextureDimension::D2, GpuTextureFormat::Rgba8Unorm, 1);
        let with_mips = api.create_texture(None, [4, 4], GpuTextureDimension::D2, GpuTextureFormat::Rgba8Unorm, 3);

        assert!(api.copy_texture(&single, &with_mips));
        assert!(api.copy_texture(&with_mips, &single));
    }

    #[test]
    fn copy_rejects_mismatches() {
        let Some(api) = RenderApi::new_headless() else {
            return;
        };

        let texture = api.create_texture(None, [4, 4], GpuTextureDimension::D2, GpuTextureFormat::Rgba8Unorm, 1);
        let other_size = api.create_texture(None, [8, 8], GpuTextureDimension::D2, GpuTextureFormat::Rgba8Unorm, 1);
        let other_format = api.create_texture(None, [4, 4], GpuTextureDimension::D2, GpuTextureFormat::Rgba16Float, 1);
        let depth = api.create_texture(None, [4, 4], GpuTextureDimension::D2, GpuTextureFormat::Depth32Float, 1);
        let other_depth = api.create_texture(None, [4, 4], GpuTextureDimension::D2, GpuTextureFormat::Depth32Float, 1);

        assert!(!api.copy_texture(&texture, &other_size));
        assert!(!api.copy_texture(&texture, &other_format));
        assert!(!api.copy_texture(&depth, &other_depth));
        assert!(!api.copy_texture(&texture, &texture));
    }

    #[test]
    fn surface_operations_without_a_surface_do_nothing() {
        let Some(api) = RenderApi::new_headless() else {
            return;
        };

        let shader = api.create_shader(None, FULLSCREEN_WGSL, GpuShaderDesc::default()).unwrap();

        api.resize_surface([4, 4]);

        assert_eq!(api.surface_size(), [0, 0]);
        assert!(!api.draw_to_surface(&pass_without_target(&shader), GpuPassOps::Load, 0..3, 0..1));
    }

    #[test]
    fn api_is_shareable_between_threads() {
        fn assert_send_sync<T: Send + Sync>() {}

        assert_send_sync::<RenderApi>();
    }

    #[test]
    fn draws_and_writes_from_several_threads() {
        let Some(api) = RenderApi::new_headless() else {
            return;
        };

        for mode in SYNC_BATCHING_MODES {
            api.set_sync_batching_mode(mode);

            std::thread::scope(|scope| {
                for _ in 0..4 {
                    scope.spawn(|| {
                        let shader = api.create_shader(None, FULLSCREEN_WGSL, GpuShaderDesc::default()).unwrap();
                        let target = api.create_texture(None, [4, 4], GpuTextureDimension::D2, GpuTextureFormat::Rgba8Unorm, 1);
                        let buffer = api.create_uniform_storage_buffer(None, 16);

                        let pass = GpuRenderPass {
                            label: None,
                            target: Some(GpuRenderPassTarget {
                                view: &target,
                                mip_level: 0,
                                layer: 0,
                                ops: GpuPassOps::Clear([0.0; 4]),
                            }),
                            ..pass_without_target(&shader)
                        };

                        for _ in 0..16 {
                            assert!(api.write_uniform_storage_buffer_with(&buffer, 0, 16, |mut bytes| bytes.fill(1)));
                            assert!(api.draw(&pass, 0..3, 0..1));
                        }
                    });
                }
            });

            api.flush();
        }
    }

    const SYNC_BATCHING_MODES: [GpuSyncBatchingMode; 4] = [
        GpuSyncBatchingMode::Passes,
        GpuSyncBatchingMode::CommandBuffers,
        GpuSyncBatchingMode::QueueUploads,
        GpuSyncBatchingMode::None,
    ];

    fn has_pending_commands(api: &RenderApi) -> bool {
        !api.inner().commands.lock().unwrap().is_empty()
    }

    #[test]
    fn batches_passes_by_default() {
        let Some(api) = RenderApi::new_headless() else {
            return;
        };

        assert_eq!(api.sync_batching_mode(), GpuSyncBatchingMode::Passes);
    }

    #[test]
    fn keeps_commands_pending_until_a_flush() {
        let Some(api) = RenderApi::new_headless() else {
            return;
        };

        let shader = api.create_shader(None, FULLSCREEN_WGSL, GpuShaderDesc::default()).unwrap();
        let target = api.create_texture(None, [4, 4], GpuTextureDimension::D2, GpuTextureFormat::Rgba8Unorm, 1);
        let other = api.create_texture(None, [4, 4], GpuTextureDimension::D2, GpuTextureFormat::Rgba8Unorm, 1);
        let buffer = api.create_uniform_storage_buffer(None, 16);
        let other_buffer = api.create_uniform_storage_buffer(None, 16);
        let pass = GpuRenderPass {
            label: None,
            target: Some(GpuRenderPassTarget {
                view: &target,
                mip_level: 0,
                layer: 0,
                ops: GpuPassOps::Clear([0.0; 4]),
            }),
            ..pass_without_target(&shader)
        };

        for mode in SYNC_BATCHING_MODES {
            api.set_sync_batching_mode(mode);

            let pending_after: [&dyn Fn() -> bool; 5] = [
                &|| api.draw(&pass, 0..3, 0..1),
                &|| api.clear_color_texture(None, &target, 0, 0, [0.0; 4]),
                &|| api.copy_texture(&target, &other),
                &|| api.copy_buffer(&buffer, 0, &other_buffer, 0, 16),
                &|| api.draw_to_surface(&pass_without_target(&shader), GpuPassOps::Load, 0..3, 0..1) || true,
            ];

            for (i, op) in pending_after.iter().enumerate() {
                assert!(!has_pending_commands(&api));
                assert!(op());

                // the last op flushes even without a surface
                let is_pending = i < 4 && mode != GpuSyncBatchingMode::None;
                assert_eq!(has_pending_commands(&api), is_pending, "{mode:?} {i}");
                api.flush();
            }

            let flushing: [&dyn Fn() -> bool; 4] = [
                &|| api.write_uniform_storage_buffer_with(&buffer, 0, 16, |mut bytes| bytes.fill(1)),
                &|| api.write_texture(&target, 0, 0, &[0; 4 * 4 * 4]),
                &|| api.read_texture(&target, 0, 0).is_some(),
                &|| api.read_uniform_storage_buffer(&buffer).is_some(),
            ];

            for op in flushing {
                assert!(api.draw(&pass, 0..3, 0..1));
                assert!(op());
                assert!(!has_pending_commands(&api));
            }

            // nothing pending: a no-op
            api.flush();
        }
    }

    #[test]
    fn switching_batching_flushes() {
        let Some(api) = RenderApi::new_headless() else {
            return;
        };

        let target = api.create_texture(None, [4, 4], GpuTextureDimension::D2, GpuTextureFormat::Rgba8Unorm, 1);

        assert!(api.clear_color_texture(None, &target, 0, 0, [0.0; 4]));
        api.set_sync_batching_mode(GpuSyncBatchingMode::Passes);
        assert!(has_pending_commands(&api));

        api.set_sync_batching_mode(GpuSyncBatchingMode::QueueUploads);
        assert!(!has_pending_commands(&api));
        assert_eq!(api.sync_batching_mode(), GpuSyncBatchingMode::QueueUploads);

        assert!(api.clear_color_texture(None, &target, 0, 0, [0.0; 4]));
        api.set_sync_batching_mode(GpuSyncBatchingMode::Passes);
        assert!(!has_pending_commands(&api));
        assert_eq!(api.sync_batching_mode(), GpuSyncBatchingMode::Passes);
    }

    fn load_pass<'a>(shader: &'a GpuShader, target: &'a GpuTexture) -> GpuRenderPass<'a> {
        GpuRenderPass {
            target: Some(GpuRenderPassTarget {
                view: target,
                mip_level: 0,
                layer: 0,
                ops: GpuPassOps::Load,
            }),
            ..pass_without_target(shader)
        }
    }

    fn begun_passes(api: &RenderApi) -> usize {
        std::mem::take(&mut api.inner().commands.lock().unwrap().begun_passes)
    }

    #[test]
    fn merges_consecutive_render_passes_with_the_same_attachments() {
        let Some(api) = RenderApi::new_headless() else {
            return;
        };

        let shader = api.create_shader(None, FULLSCREEN_WGSL, GpuShaderDesc::default()).unwrap();
        let target = api.create_texture(None, [4, 4], GpuTextureDimension::D2, GpuTextureFormat::Rgba8Unorm, 2);
        let other = api.create_texture(None, [4, 4], GpuTextureDimension::D2, GpuTextureFormat::Rgba8Unorm, 2);
        let draw = |pass: &GpuRenderPass| assert!(api.draw(pass, 0..3, 0..1));

        assert!(api.clear_color_texture(None, &target, 0, 0, [0.0; 4]));
        draw(&load_pass(&shader, &target));
        draw(&load_pass(&shader, &target));
        assert_eq!(begun_passes(&api), 1, "clear and draws");

        draw(&load_pass(&shader, &other));
        draw(&load_pass(&shader, &target));
        assert_eq!(begun_passes(&api), 2, "other target");

        let mut other_mip = load_pass(&shader, &target);
        other_mip.target.as_mut().unwrap().mip_level = 1;
        draw(&other_mip);
        assert_eq!(begun_passes(&api), 1, "other mip level");

        assert!(api.clear_color_texture(None, &target, 1, 0, [0.0; 4]));
        assert_eq!(begun_passes(&api), 1, "clear");

        draw(&load_pass(&shader, &target));
        assert!(api.copy_texture(&target, &other));
        draw(&load_pass(&shader, &target));
        assert_eq!(begun_passes(&api), 2, "copy in between");

        assert!(api.inner().flush());
        draw(&load_pass(&shader, &target));
        assert_eq!(begun_passes(&api), 1, "flush in between");

        assert!(api.inner().flush());
        assert!(!has_pending_commands(&api));
    }

    #[test]
    fn merged_draws_do_not_leak_state() {
        let Some(api) = RenderApi::new_headless() else {
            return;
        };

        let shader = api.create_shader(None, UNIFORM_COLOR_WGSL, GpuShaderDesc::default()).unwrap();
        let white = api.create_shader(None, FULLSCREEN_WGSL, GpuShaderDesc::default()).unwrap();
        let target = api.create_texture(None, [4, 1], GpuTextureDimension::D2, GpuTextureFormat::Rgba8Unorm, 1);
        let [red, blue] = [[1.0f32, 0.0, 0.0, 1.0], [0.0, 0.0, 1.0, 1.0]].map(|rgba| {
            let buffer = api.create_uniform_storage_buffer(None, 16);
            let bytes = rgba.iter().flat_map(|x| x.to_ne_bytes()).collect::<Vec<_>>();
            assert!(api.write_uniform_storage_buffer_with(&buffer, 0, 16, |mut writer| writer.copy_from_slice(&bytes)));
            buffer
        });
        let red: &[&[_]] = &[&[(0, GpuBinding::Buffer(&red))]];
        let blue: &[&[_]] = &[&[(0, GpuBinding::Buffer(&blue))]];
        let column = |x| GpuScissor {
            x,
            y: 0,
            width: 1,
            height: 1,
        };

        for mode in SYNC_BATCHING_MODES {
            api.set_sync_batching_mode(mode);

            assert!(api.clear_color_texture(None, &target, 0, 0, [0.0; 4]));
            let passes = [
                GpuRenderPass {
                    scissor: Some(column(0)),
                    ..load_pass(&white, &target)
                },
                GpuRenderPass {
                    bind_groups: red,
                    ..load_pass(&shader, &target)
                },
                GpuRenderPass {
                    bind_groups: blue,
                    scissor: Some(column(1)),
                    ..load_pass(&shader, &target)
                },
                GpuRenderPass {
                    viewport: Some(GpuViewport {
                        x: 2.0,
                        y: 0.0,
                        width: 1.0,
                        height: 1.0,
                        min_depth: 0.0,
                        max_depth: 1.0,
                    }),
                    ..load_pass(&white, &target)
                },
                GpuRenderPass {
                    bind_groups: blue,
                    scissor: Some(column(3)),
                    ..load_pass(&shader, &target)
                },
            ];
            for pass in &passes {
                assert!(api.draw(pass, 0..3, 0..1));
            }
            assert_eq!(begun_passes(&api), (mode == GpuSyncBatchingMode::Passes) as usize, "{mode:?}");

            assert_eq!(
                read_texture_rgba8(&api, &target, 0),
                [[255, 0, 0, 255], [0, 0, 255, 255], [255; 4], [0, 0, 255, 255]].concat(),
                "{mode:?}"
            );
        }
    }

    #[test]
    fn merges_read_only_depth_draws_unless_they_sample_the_depth() {
        let Some(api) = RenderApi::new_headless() else {
            return;
        };

        let desc = |depth_write| GpuShaderDesc {
            depth_compare: GpuCompareFunction::Always,
            depth_write,
            ..Default::default()
        };
        let writing = api.create_shader(None, FULLSCREEN_WGSL, desc(true)).unwrap();
        let read_only = api.create_shader(None, FULLSCREEN_WGSL, desc(false)).unwrap();
        let sampling = api.create_shader(None, SAMPLE_DEPTH_WGSL, desc(false)).unwrap();
        let target = api.create_texture(None, [4, 4], GpuTextureDimension::D2, GpuTextureFormat::Rgba8Unorm, 1);
        let depth = api.create_texture(None, [4, 4], GpuTextureDimension::D2, GpuTextureFormat::Depth32Float, 1);
        let depth_binding = GpuBinding::Texture {
            texture: &depth,
            mip_level: None,
            layer: None,
        };
        let depth_groups: &[&[_]] = &[&[(0, depth_binding)]];
        let no_groups: &[&[_]] = &[];

        let draw = |shader, bind_groups| {
            let pass = GpuRenderPass {
                depth: Some(GpuRenderPassDepth {
                    view: &depth,
                    mip_level: 0,
                    layer: 0,
                    ops: GpuPassOps::Load,
                }),
                bind_groups,
                ..load_pass(shader, &target)
            };
            assert!(api.draw(&pass, 0..3, 0..1));
            begun_passes(&api)
        };

        assert_eq!(draw(&writing, no_groups), 1);
        assert_eq!(draw(&read_only, no_groups), 0);
        assert_eq!(draw(&sampling, depth_groups), 1);
        assert_eq!(draw(&read_only, no_groups), 0);
        assert_eq!(draw(&sampling, depth_groups), 0);
        assert_eq!(draw(&writing, no_groups), 1);

        assert!(api.inner().flush());
    }

    const COUNT_FRAGMENTS_WGSL: &str = r#"
        @group(0) @binding(0) var<storage, read_write> counter: atomic<u32>;

        @vertex
        fn vs_main(@builtin(vertex_index) index: u32) -> @builtin(position) vec4f {
            let uv = vec2f(f32((index << 1) & 2), f32(index & 2));
            return vec4f(uv * 2.0 - 1.0, 0.0, 1.0);
        }

        @fragment
        fn fs_main() -> @location(0) vec4f {
            atomicAdd(&counter, 1);
            return vec4f(1.0);
        }
    "#;

    #[test]
    fn draws_writing_storage_do_not_share_a_pass() {
        let Some(api) = RenderApi::new_headless() else {
            return;
        };

        let counting = api
            .create_shader(None, COUNT_FRAGMENTS_WGSL, GpuShaderDesc::default())
            .unwrap();
        let reading = api.create_shader(None, UNIFORM_COLOR_WGSL, GpuShaderDesc::default()).unwrap();
        let target = api.create_texture(None, [4, 4], GpuTextureDimension::D2, GpuTextureFormat::Rgba8Unorm, 1);
        let counter = api.create_uniform_storage_buffer(None, 16);
        let bind_groups: &[&[_]] = &[&[(0, GpuBinding::Buffer(&counter))]];

        for mode in SYNC_BATCHING_MODES {
            api.set_sync_batching_mode(mode);
            assert!(api.write_uniform_storage_buffer_with(&counter, 0, 16, |mut bytes| bytes.fill(0)));

            for shader in [&reading, &counting, &counting, &reading] {
                let pass = GpuRenderPass {
                    bind_groups,
                    ..load_pass(shader, &target)
                };
                assert!(api.draw(&pass, 0..3, 0..1));
            }

            let data = api.read_uniform_storage_buffer(&counter).unwrap();
            assert_eq!(data.to_vec()[..4], 32u32.to_le_bytes(), "{mode:?}");
        }
    }

    const DOUBLE_WGSL: &str = r#"
        @group(0) @binding(0) var<storage, read> src: array<u32>;
        @group(0) @binding(1) var<storage, read_write> dst: array<u32>;

        @compute @workgroup_size(1)
        fn cs_main() {
            dst[0] = src[0] * 2;
        }
    "#;

    #[test]
    fn merged_dispatches_see_each_others_writes() {
        let Some(api) = RenderApi::new_headless() else {
            return;
        };

        let shader = api.create_compute_shader(None, DOUBLE_WGSL).unwrap();
        let [a, b] = [(); 2].map(|_| api.create_uniform_storage_buffer(None, 4));

        for mode in SYNC_BATCHING_MODES {
            api.set_sync_batching_mode(mode);
            assert!(api.write_uniform_storage_buffer_with(&a, 0, 4, |mut bytes| bytes.copy_from_slice(&1u32.to_le_bytes())));

            for i in 0..10 {
                let (src, dst) = if i % 2 == 0 { (&a, &b) } else { (&b, &a) };
                assert!(api.dispatch(&GpuComputePass {
                    label: None,
                    shader: &shader,
                    bind_groups: &[&[(0, GpuBinding::Buffer(src)), (1, GpuBinding::Buffer(dst))]],
                    workgroups: [1, 1, 1],
                }));
            }
            assert_eq!(begun_passes(&api), (mode == GpuSyncBatchingMode::Passes) as usize, "{mode:?}");

            let data = api.read_uniform_storage_buffer(&a).unwrap();
            assert_eq!(data.to_vec()[..4], 1024u32.to_le_bytes(), "{mode:?}");
        }
    }

    #[test]
    fn records_debug_groups() {
        let Some(mut inner) = RenderApiInner::new_headless() else {
            return;
        };
        inner.has_debug_groups = true;
        let api = RenderApi::from_inner(inner);

        let shader = api.create_shader(None, FULLSCREEN_WGSL, GpuShaderDesc::default()).unwrap();
        let target = api.create_texture(None, [4, 4], GpuTextureDimension::D2, GpuTextureFormat::Rgba8Unorm, 1);

        assert!(api.clear_color_texture(Some("clear"), &target, 0, 0, [0.0; 4]));
        assert!(api.draw(&load_pass(&shader, &target), 0..3, 0..1));
        assert_eq!(begun_passes(&api), 1);
        assert!(api.inner().flush());
        assert_eq!(read_texture_rgba8(&api, &target, 0), [255; 4].repeat(16));
    }

    const UNIFORM_COLOR_WGSL: &str = r#"
        @group(0) @binding(0) var<uniform> color: vec4f;

        @vertex
        fn vs_main(@builtin(vertex_index) index: u32) -> @builtin(position) vec4f {
            let uv = vec2f(f32((index << 1) & 2), f32(index & 2));
            return vec4f(uv * 2.0 - 1.0, 0.0, 1.0);
        }

        @fragment
        fn fs_main() -> @location(0) vec4f {
            return color;
        }
    "#;

    #[test]
    fn a_write_between_draws_lands_between_them() {
        let Some(api) = RenderApi::new_headless() else {
            return;
        };

        let shader = api.create_shader(None, UNIFORM_COLOR_WGSL, GpuShaderDesc::default()).unwrap();
        let color = api.create_uniform_storage_buffer(None, 16);
        let first = api.create_texture(None, [4, 4], GpuTextureDimension::D2, GpuTextureFormat::Rgba8Unorm, 1);
        let second = api.create_texture(None, [4, 4], GpuTextureDimension::D2, GpuTextureFormat::Rgba8Unorm, 1);

        let write_color = |rgba: [f32; 4]| {
            let bytes = rgba.iter().flat_map(|x| x.to_ne_bytes()).collect::<Vec<_>>();
            assert!(api.write_uniform_storage_buffer_with(&color, 0, 16, |mut writer| writer.copy_from_slice(&bytes)));
        };
        let draw_into = |target: &GpuTexture| {
            let bind_groups: &[&[_]] = &[&[(0, GpuBinding::Buffer(&color))]];
            let pass = GpuRenderPass {
                label: None,
                target: Some(GpuRenderPassTarget {
                    view: target,
                    mip_level: 0,
                    layer: 0,
                    ops: GpuPassOps::Clear([0.0; 4]),
                }),
                bind_groups,
                ..pass_without_target(&shader)
            };
            assert!(api.draw(&pass, 0..3, 0..1));
        };

        for mode in SYNC_BATCHING_MODES {
            api.set_sync_batching_mode(mode);

            write_color([1.0, 0.0, 0.0, 1.0]);
            draw_into(&first);
            write_color([0.0, 0.0, 1.0, 1.0]);
            draw_into(&second);

            assert_eq!(read_texture_rgba8(&api, &first, 0), [255, 0, 0, 255].repeat(16), "{mode:?}");
            assert_eq!(read_texture_rgba8(&api, &second, 0), [0, 0, 255, 255].repeat(16), "{mode:?}");
        }
    }

    #[test]
    fn rejects_scissors_outside_the_target() {
        let Some(api) = RenderApi::new_headless() else {
            return;
        };

        let shader = api.create_shader(None, FULLSCREEN_WGSL, GpuShaderDesc::default()).unwrap();
        let target = api.create_texture(None, [4, 4], GpuTextureDimension::D2, GpuTextureFormat::Rgba8Unorm, 2);
        let draw = |mip_level, scissor: GpuScissor| {
            api.draw(
                &GpuRenderPass {
                    label: None,
                    target: Some(GpuRenderPassTarget {
                        view: &target,
                        mip_level,
                        layer: 0,
                        ops: GpuPassOps::Clear([0.0; 4]),
                    }),
                    scissor: Some(scissor),
                    ..pass_without_target(&shader)
                },
                0..3,
                0..1,
            )
        };
        let scissor = |x, y, width, height| GpuScissor { x, y, width, height };

        assert!(draw(0, scissor(0, 0, 4, 4)));
        assert!(draw(1, scissor(1, 1, 1, 1)));
        assert!(!draw(0, scissor(1, 0, 4, 4)));
        assert!(!draw(1, scissor(0, 0, 2, 3)));
        assert!(!draw(0, scissor(usize::MAX, 0, 1, 1)));

        // nothing invalid reached the batch
        api.flush();
        assert!(!has_pending_commands(&api));
    }

    #[test]
    fn writer_can_call_back_into_the_api() {
        let Some(api) = RenderApi::new_headless() else {
            return;
        };

        let buffer = api.create_uniform_storage_buffer(None, 16);

        let is_written = api.write_uniform_storage_buffer_with(&buffer, 0, 16, |mut bytes| {
            let other = api.create_uniform_storage_buffer(None, 16);

            assert!(api.write_uniform_storage_buffer_with(&other, 0, 16, |mut other_bytes| other_bytes.fill(2)));

            bytes.fill(1);
        });

        assert!(is_written);
    }

    const BINDINGS_WGSL: &str = r#"
        @group(0) @binding(0) var tex: texture_2d<f32>;
        @group(0) @binding(1) var samp: sampler;
        @group(0) @binding(2) var<uniform> color: vec4f;

        @vertex
        fn vs_main(@builtin(vertex_index) index: u32) -> @builtin(position) vec4f {
            let uv = vec2f(f32((index << 1) & 2), f32(index & 2));
            return vec4f(uv * 2.0 - 1.0, 0.0, 1.0);
        }

        @fragment
        fn fs_main() -> @location(0) vec4f {
            return textureSample(tex, samp, vec2f(0.0)) * color;
        }
    "#;

    fn draw_with_bindings(
        api: &RenderApi,
        shader: &GpuShader,
        target: &GpuTexture,
        texture: &GpuTexture,
        sampler: &GpuSampler,
        buffer: &GpuUniformStorageBuffer,
    ) -> bool {
        let bindings = [
            (
                0,
                GpuBinding::Texture {
                    texture,
                    mip_level: None,
                    layer: None,
                },
            ),
            (1, GpuBinding::Sampler(sampler)),
            (2, GpuBinding::Buffer(buffer)),
        ];
        let bind_groups: [&[(usize, GpuBinding)]; 1] = [&bindings];

        let pass = GpuRenderPass {
            label: None,
            target: Some(GpuRenderPassTarget {
                view: target,
                mip_level: 0,
                layer: 0,
                ops: GpuPassOps::Clear([0.0; 4]),
            }),
            bind_groups: &bind_groups,
            ..pass_without_target(shader)
        };

        api.draw(&pass, 0..3, 0..1)
    }

    #[test]
    fn names_cached_objects_after_their_entries_and_labels() {
        let Some(api) = RenderApi::new_headless() else {
            return;
        };

        let shader = api
            .create_shader(Some("tinted"), BINDINGS_WGSL, GpuShaderDesc::default())
            .unwrap();
        let target = api.create_texture(
            Some("target"),
            [4, 4],
            GpuTextureDimension::D2,
            GpuTextureFormat::Rgba8Unorm,
            1,
        );
        let texture = api.create_texture(
            Some("albedo"),
            [4, 4],
            GpuTextureDimension::D2,
            GpuTextureFormat::Rgba8Unorm,
            1,
        );
        let sampler = api.create_sampler(None, GpuFilterMode::Linear);
        let buffer = api.create_uniform_storage_buffer(Some("tint"), 16);

        assert!(draw_with_bindings(&api, &shader, &target, &texture, &sampler, &buffer));

        let state = api.inner().state.lock().unwrap();
        let RenderApiState { cache, resources } = &*state;

        let (bind_group_key, _) = cache.bind_groups().iter().next().unwrap();
        assert_eq!(
            bind_group_name(resources, &bind_group_key.entries),
            "bind group [0: 'albedo', 1: sampler, 2: 'tint']"
        );

        let (layout_key, _) = cache.bind_group_layouts().iter().next().unwrap();
        assert_eq!(
            bind_group_layout_name(layout_key.entries()),
            "bind group layout [0: Texture { sample_kind: Float, dimension: D2 }, 1: Sampler, 2: UniformBuffer]"
        );

        let (pipeline_layout_key, _) = cache.pipeline_layouts().iter().next().unwrap();
        let groups = pipeline_layout_key
            .iter()
            .map(|entries| entries.entries().clone())
            .collect::<Vec<_>>();
        assert_eq!(
            pipeline_layout_name(&groups),
            "pipeline layout [[0: Texture { sample_kind: Float, dimension: D2 }, 1: Sampler, 2: UniformBuffer]]"
        );

        let (pipeline_key, _) = cache.pipelines().iter().next().unwrap();
        assert_eq!(
            pipeline_name(resources.shaders.get(pipeline_key.shader).unwrap().label(), pipeline_key),
            "render pipeline 'tinted' -> Rgba8Unorm"
        );
    }

    #[test]
    fn names_pipelines_with_depth_and_vertex_buffers() {
        let layout = GpuVertexBufferLayout::new(
            GpuVertexStepMode::Instance,
            [
                (0, GpuVertexBufferLayoutEntryTy::Float3),
                (1, GpuVertexBufferLayoutEntryTy::UInt),
            ],
        )
        .unwrap();
        let key = PipelineKey {
            shader: Default::default(),
            target: None,
            depth: Some(GpuTextureFormat::Depth32Float),
            vertex_buffers: vec![layout],
        };

        assert_eq!(
            pipeline_name(None, &key),
            "render pipeline shader, depth Depth32Float, vb [[0: Float3, 1: UInt] Instance]"
        );
    }

    const VERTEX_INPUT_WGSL: &str = r#"
        @vertex
        fn vs_main(@location(0) position: vec2f) -> @builtin(position) vec4f {
            return vec4f(position, 0.0, 1.0);
        }

        @fragment
        fn fs_main() -> @location(0) vec4f {
            return vec4f(1.0);
        }
    "#;

    fn vertex_input_layout() -> GpuVertexBufferLayout {
        GpuVertexBufferLayout::new(GpuVertexStepMode::Vertex, [(0, GpuVertexBufferLayoutEntryTy::Float2)]).unwrap()
    }

    #[test]
    fn creates_empty_buffers() {
        let Some(api) = RenderApi::new_headless() else {
            return;
        };

        let vertices = api.create_vertex_buffer(None, 0, vertex_input_layout());
        let uniforms = api.create_uniform_storage_buffer(None, 0);
        let indices = api.create_index_buffer(None, 0);

        assert_eq!([vertices.size(), uniforms.size(), indices.size()], [0, 0, 0]);
        assert_eq!(api.inner().state.lock().unwrap().resources.buffers.len(), 3);

        assert!(!api.write_vertex_buffer_with(&vertices, 0, 8, |_| unreachable!()));
        assert!(!api.write_uniform_storage_buffer_with(&uniforms, 0, 4, |_| unreachable!()));
        assert!(!api.write_index_buffer_with(&indices, 0, 2, |_| unreachable!()));
    }

    #[test]
    fn uniform_storage_buffer_writes_stay_within_the_requested_size() {
        let Some(api) = RenderApi::new_headless() else {
            return;
        };

        let buffer = api.create_uniform_storage_buffer(None, 6);

        assert_eq!(buffer.size(), 6);
        assert!(!api.write_uniform_storage_buffer_with(&buffer, 6, 2, |_| unreachable!()));
        assert!(api.write_uniform_storage_buffer_with(&buffer, 0, 4, |bytes| assert_eq!(bytes.len(), 4)));
    }

    #[test]
    fn unaligned_writes_fail() {
        let Some(api) = RenderApi::new_headless() else {
            return;
        };

        let uniforms = api.create_uniform_storage_buffer(None, 6);
        let indices = api.create_index_buffer(None, 3);

        assert!(!api.write_uniform_storage_buffer_with(&uniforms, 4, 2, |_| unreachable!()));
        assert!(!api.write_uniform_storage_buffer_with(&uniforms, 0, 6, |_| unreachable!()));
        assert!(!api.write_uniform_storage_buffer_with(&uniforms, 2, 2, |_| unreachable!()));
        assert!(!api.write_index_buffer_with(&indices, 0, 6, |_| unreachable!()));
        assert!(api.write_index_buffer_with(&indices, 0, 4, |bytes| assert_eq!(bytes.len(), 4)));
    }

    #[test]
    fn draw_with_an_empty_vertex_buffer_fails() {
        let Some(api) = RenderApi::new_headless() else {
            return;
        };

        let shader = api.create_shader(None, VERTEX_INPUT_WGSL, GpuShaderDesc::default()).unwrap();
        let target = api.create_texture(None, [4, 4], GpuTextureDimension::D2, GpuTextureFormat::Rgba8Unorm, 1);
        let empty = api.create_vertex_buffer(None, 0, vertex_input_layout());
        let filled = api.create_vertex_buffer(None, 3, vertex_input_layout());

        let draw = |vertex_buffers: &[&GpuVertexBuffer], vertices| {
            let pass = GpuRenderPass {
                label: None,
                target: Some(GpuRenderPassTarget {
                    view: &target,
                    mip_level: 0,
                    layer: 0,
                    ops: GpuPassOps::Clear([0.0; 4]),
                }),
                vertex_buffers,
                ..pass_without_target(&shader)
            };

            api.draw(&pass, vertices, 0..1)
        };

        assert!(draw(&[&filled], 0..3));
        assert!(!draw(&[&empty], 0..0));
        assert!(!draw(&[&empty], 0..3));
    }

    #[test]
    fn draw_indexed_with_an_empty_index_buffer_fails() {
        let Some(api) = RenderApi::new_headless() else {
            return;
        };

        let shader = api.create_shader(None, VERTEX_INPUT_WGSL, GpuShaderDesc::default()).unwrap();
        let target = api.create_texture(None, [4, 4], GpuTextureDimension::D2, GpuTextureFormat::Rgba8Unorm, 1);
        let vertices = api.create_vertex_buffer(None, 3, vertex_input_layout());
        let empty = api.create_index_buffer(None, 0);
        let filled = api.create_index_buffer(None, 3);

        let vertex_buffers = [&vertices];
        let pass = GpuRenderPass {
            label: None,
            target: Some(GpuRenderPassTarget {
                view: &target,
                mip_level: 0,
                layer: 0,
                ops: GpuPassOps::Clear([0.0; 4]),
            }),
            vertex_buffers: &vertex_buffers,
            ..pass_without_target(&shader)
        };

        assert!(api.draw_indexed(&pass, &filled, 0..3, 0, 0..1));
        assert!(!api.draw_indexed(&pass, &empty, 0..0, 0, 0..1));
        assert!(!api.draw_indexed(&pass, &empty, 0..3, 0, 0..1));
    }

    // vertices 6 * c .. 6 * c + 6 cover column c of a 4x1 target
    const COLUMNS_WGSL: &str = r#"
        @vertex
        fn vs_main(@builtin(vertex_index) index: u32) -> @builtin(position) vec4f {
            var corners = array(vec2f(0.0, 0.0), vec2f(1.0, 0.0), vec2f(0.0, 1.0), vec2f(0.0, 1.0), vec2f(1.0, 0.0), vec2f(1.0, 1.0));
            let corner = corners[index % 6u];
            let x = (f32(index / 6u) + corner.x) / 4.0;
            return vec4f(x * 2.0 - 1.0, corner.y * 2.0 - 1.0, 0.0, 1.0);
        }

        @fragment
        fn fs_main() -> @location(0) vec4f {
            return vec4f(1.0);
        }
    "#;

    fn indirect_api() -> Option<RenderApi> {
        RenderApi::new_headless().filter(|api| api.limits().supports_indirect_draws)
    }

    fn column_args(column: u32) -> GpuDrawIndirectArgs {
        GpuDrawIndirectArgs {
            vertex_count: 6,
            instance_count: 1,
            first_vertex: column * 6,
            first_instance: 0,
        }
    }

    fn lit_columns(api: &RenderApi, target: &GpuTexture) -> Vec<bool> {
        read_texture_rgba8(api, target, 0)
            .chunks_exact(4)
            .map(|pixel| pixel[0] == 255)
            .collect()
    }

    fn columns_pass<'a>(shader: &'a GpuShader, target: &'a GpuTexture) -> GpuRenderPass<'a> {
        GpuRenderPass {
            label: None,
            target: Some(GpuRenderPassTarget {
                view: target,
                mip_level: 0,
                layer: 0,
                ops: GpuPassOps::Clear([0.0; 4]),
            }),
            ..pass_without_target(shader)
        }
    }

    #[test]
    fn indirect_buffers_write_and_read_back() {
        let Some(api) = RenderApi::new_headless() else {
            return;
        };

        let buffer = api.create_indirect_buffer(None, 3);
        assert_eq!(buffer.size(), 48);
        assert!(api.write_indirect_buffer(&buffer, 1, &[column_args(1), column_args(2)]));
        assert!(!api.write_indirect_buffer(&buffer, 2, &[column_args(1), column_args(2)]));
        assert_eq!(
            api.read_indirect_buffer(&buffer).unwrap()[1..],
            [column_args(1), column_args(2)]
        );

        let copy = api.create_indirect_buffer(None, 3);
        assert!(api.copy_buffer(&buffer, 0, &copy, 0, buffer.size()));
        assert_eq!(
            api.read_indirect_buffer(&copy).unwrap()[1..],
            [column_args(1), column_args(2)]
        );

        let indexed = api.create_indexed_indirect_buffer(None, 2);
        let args = GpuDrawIndexedIndirectArgs {
            index_count: 3,
            instance_count: 2,
            first_index: 4,
            base_vertex: -5,
            first_instance: 0,
        };
        assert_eq!(indexed.size(), 40);
        assert!(api.write_indexed_indirect_buffer(&indexed, 1, &[args]));
        assert!(!api.write_indexed_indirect_buffer(&indexed, 2, &[args]));
        assert_eq!(api.read_indexed_indirect_buffer(&indexed).unwrap()[1], args);
    }

    #[test]
    fn draws_indirect_and_multi_indirect() {
        let Some(api) = indirect_api() else {
            return;
        };

        let shader = api.create_shader(None, COLUMNS_WGSL, GpuShaderDesc::default()).unwrap();
        let target = api.create_texture(None, [4, 1], GpuTextureDimension::D2, GpuTextureFormat::Rgba8Unorm, 1);
        let buffer = api.create_indirect_buffer(None, 3);
        assert!(api.write_indirect_buffer(&buffer, 0, &[column_args(1), column_args(0), column_args(3)]));
        let pass = columns_pass(&shader, &target);

        assert!(api.draw_indirect(&pass, &buffer, 0));
        assert_eq!(lit_columns(&api, &target), [false, true, false, false]);

        assert!(api.multi_draw_indirect(&pass, &buffer, 1..3));
        assert_eq!(lit_columns(&api, &target), [true, false, false, true]);

        assert!(api.multi_draw_indirect(&pass, &buffer, 2..2));
        assert_eq!(lit_columns(&api, &target), [false; 4]);
    }

    #[test]
    fn draws_indexed_indirect_and_multi_indexed_indirect() {
        let Some(api) = indirect_api() else {
            return;
        };

        let shader = api.create_shader(None, COLUMNS_WGSL, GpuShaderDesc::default()).unwrap();
        let target = api.create_texture(None, [4, 1], GpuTextureDimension::D2, GpuTextureFormat::Rgba8Unorm, 1);
        let indices = api.create_index_buffer(None, 12);
        let index_bytes = (0..12_u32).flat_map(|i| (i % 6).to_le_bytes()).collect::<Vec<_>>();
        assert!(api.write_index_buffer_with(&indices, 0, 48, |mut writer| writer.copy_from_slice(&index_bytes)));

        let args = |first_index, base_vertex| GpuDrawIndexedIndirectArgs {
            index_count: 6,
            instance_count: 1,
            first_index,
            base_vertex,
            first_instance: 0,
        };
        let buffer = api.create_indexed_indirect_buffer(None, 2);
        assert!(api.write_indexed_indirect_buffer(&buffer, 0, &[args(6, 12), args(0, 6)]));
        let pass = columns_pass(&shader, &target);

        assert!(api.draw_indexed_indirect(&pass, &indices, &buffer, 0));
        assert_eq!(lit_columns(&api, &target), [false, false, true, false]);

        assert!(api.multi_draw_indexed_indirect(&pass, &indices, &buffer, 0..2));
        assert_eq!(lit_columns(&api, &target), [false, true, true, false]);
    }

    #[test]
    fn draws_indirect_args_written_by_a_compute_shader() {
        let Some(api) = indirect_api() else {
            return;
        };

        let compute = api
            .create_compute_shader(
                None,
                r#"
                    struct Args { vertex_count: u32, instance_count: u32, first_vertex: u32, first_instance: u32 }
                    @group(0) @binding(0) var<storage, read_write> args: array<Args>;

                    @compute @workgroup_size(1)
                    fn cs_main() {
                        args[0] = Args(6u, 1u, 18u, 0u);
                    }
                "#,
            )
            .unwrap();
        let shader = api.create_shader(None, COLUMNS_WGSL, GpuShaderDesc::default()).unwrap();
        let target = api.create_texture(None, [4, 1], GpuTextureDimension::D2, GpuTextureFormat::Rgba8Unorm, 1);
        let buffer = api.create_indirect_buffer(None, 1);

        assert!(api.dispatch(&GpuComputePass {
            label: None,
            shader: &compute,
            bind_groups: &[&[(0, GpuBinding::IndirectBuffer(&buffer))]],
            workgroups: [1, 1, 1],
        }));
        assert!(api.draw_indirect(&columns_pass(&shader, &target), &buffer, 0));
        assert_eq!(lit_columns(&api, &target), [false, false, false, true]);
    }

    #[test]
    fn invalid_indirect_draws_fail() {
        let Some(api) = indirect_api() else {
            return;
        };

        let shader = api.create_shader(None, COLUMNS_WGSL, GpuShaderDesc::default()).unwrap();
        let target = api.create_texture(None, [4, 1], GpuTextureDimension::D2, GpuTextureFormat::Rgba8Unorm, 1);
        let empty = api.create_indirect_buffer(None, 0);
        let buffer = api.create_indirect_buffer(None, 2);
        let indices = api.create_index_buffer(None, 6);
        let indexed = api.create_indexed_indirect_buffer(None, 1);
        let pass = columns_pass(&shader, &target);

        assert!(!api.draw_indirect(&pass, &empty, 0));
        assert!(!api.multi_draw_indirect(&pass, &empty, 0..0));
        assert!(!api.draw_indirect(&pass, &buffer, 2));
        assert!(!api.multi_draw_indirect(&pass, &buffer, 1..3));
        assert!(!api.draw_indexed_indirect(&pass, &indices, &indexed, 1));
        assert!(api.multi_draw_indirect(&pass, &buffer, 0..2));

        let uniform_shader = api
            .create_shader(
                None,
                &COLUMNS_WGSL
                    .replace("@vertex", "@group(0) @binding(0) var<uniform> u: vec4u;\n@vertex")
                    .replace("vec4f(1.0);", "vec4f(f32(u.x));"),
                GpuShaderDesc::default(),
            )
            .unwrap();
        let uniform_pass = GpuRenderPass {
            bind_groups: &[&[(0, GpuBinding::IndirectBuffer(&buffer))]],
            ..columns_pass(&uniform_shader, &target)
        };
        assert!(!api.draw(&uniform_pass, 0..6, 0..1));

        let writable_shader = api
            .create_shader(
                None,
                &COLUMNS_WGSL
                    .replace(
                        "@vertex",
                        "@group(0) @binding(0) var<storage, read_write> s: array<u32>;\n@vertex",
                    )
                    .replace("vec4f(1.0);", "vec4f(1.0 + f32(arrayLength(&s)) * 0.0);"),
                GpuShaderDesc::default(),
            )
            .unwrap();
        let writable_pass = GpuRenderPass {
            bind_groups: &[&[(0, GpuBinding::IndirectBuffer(&buffer))]],
            ..columns_pass(&writable_shader, &target)
        };
        let other = api.create_indirect_buffer(None, 1);
        assert!(api.draw(&writable_pass, 0..6, 0..1));
        assert!(!api.draw_indirect(&writable_pass, &buffer, 0));
        assert!(api.draw_indirect(&writable_pass, &other, 0));
        assert_eq!(lit_columns(&api, &target), [false; 4]);
    }

    const COUNTER_WGSL: &str = r#"
        @group(0) @binding(0) var<storage, read_write> count: atomic<u32>;

        @compute @workgroup_size(1)
        fn cs_main() {
            atomicAdd(&count, 1u);
        }
    "#;

    fn take_count(api: &RenderApi, counter: &GpuUniformStorageBuffer) -> u32 {
        let count = u32::from_le_bytes(
            api.read_uniform_storage_buffer(counter).unwrap().to_vec()[..4]
                .try_into()
                .unwrap(),
        );
        assert!(api.write_uniform_storage_buffer_with(counter, 0, 4, |mut writer| writer.fill(0)));
        count
    }

    fn dispatch_args(x: u32, y: u32, z: u32) -> GpuDispatchIndirectArgs {
        GpuDispatchIndirectArgs { x, y, z }
    }

    #[test]
    fn dispatch_indirect_buffers_write_and_read_back() {
        let Some(api) = RenderApi::new_headless() else {
            return;
        };

        let buffer = api.create_dispatch_indirect_buffer(None, 3);
        assert_eq!(buffer.size(), 36);
        assert!(api.write_dispatch_indirect_buffer(&buffer, 1, &[dispatch_args(1, 2, 3), dispatch_args(4, 5, 6)]));
        assert!(!api.write_dispatch_indirect_buffer(&buffer, 3, &[dispatch_args(1, 1, 1)]));
        assert_eq!(
            api.read_dispatch_indirect_buffer(&buffer).unwrap(),
            [dispatch_args(0, 0, 0), dispatch_args(1, 2, 3), dispatch_args(4, 5, 6)]
        );

        let copy = api.create_dispatch_indirect_buffer(None, 3);
        assert!(api.copy_buffer(&buffer, 0, &copy, 0, buffer.size()));
        assert_eq!(api.read_dispatch_indirect_buffer(&copy).unwrap()[2], dispatch_args(4, 5, 6));
    }

    #[test]
    fn dispatches_indirect() {
        let Some(api) = indirect_api() else {
            return;
        };

        let shader = api.create_compute_shader(None, COUNTER_WGSL).unwrap();
        let counter = api.create_uniform_storage_buffer(None, 4);
        let buffer = api.create_dispatch_indirect_buffer(None, 3);
        assert!(api.write_dispatch_indirect_buffer(&buffer, 0, &[dispatch_args(3, 2, 1), dispatch_args(2, 2, 2)]));

        let bind_groups: &[&[(usize, GpuBinding)]] = &[&[(0, GpuBinding::Buffer(&counter))]];
        let pass = GpuIndirectComputePass {
            label: None,
            shader: &shader,
            bind_groups,
        };

        assert!(api.dispatch_indirect(&pass, &buffer, 0));
        assert_eq!(take_count(&api, &counter), 6);
        assert!(api.dispatch_indirect(&pass, &buffer, 1));
        assert_eq!(take_count(&api, &counter), 8);
        assert!(api.dispatch_indirect(&pass, &buffer, 2));
        assert_eq!(take_count(&api, &counter), 0);
    }

    #[test]
    fn dispatches_indirect_args_written_by_a_compute_shader() {
        let Some(api) = indirect_api() else {
            return;
        };

        let writer = api
            .create_compute_shader(
                None,
                r#"
                    @group(0) @binding(0) var<storage, read_write> args: array<u32>;

                    @compute @workgroup_size(1)
                    fn cs_main() {
                        args[0] = 5u;
                        args[1] = 1u;
                        args[2] = 1u;
                    }
                "#,
            )
            .unwrap();
        let counter_shader = api.create_compute_shader(None, COUNTER_WGSL).unwrap();
        let counter = api.create_uniform_storage_buffer(None, 4);
        let buffer = api.create_dispatch_indirect_buffer(None, 1);

        assert!(api.dispatch(&GpuComputePass {
            label: None,
            shader: &writer,
            bind_groups: &[&[(0, GpuBinding::DispatchIndirectBuffer(&buffer))]],
            workgroups: [1, 1, 1],
        }));
        assert!(api.dispatch_indirect(
            &GpuIndirectComputePass {
                label: None,
                shader: &counter_shader,
                bind_groups: &[&[(0, GpuBinding::Buffer(&counter))]],
            },
            &buffer,
            0
        ));
        assert_eq!(take_count(&api, &counter), 5);
    }

    #[test]
    fn invalid_indirect_dispatches_fail() {
        let Some(api) = indirect_api() else {
            return;
        };

        let shader = api.create_compute_shader(None, COUNTER_WGSL).unwrap();
        let counter = api.create_uniform_storage_buffer(None, 4);
        let empty = api.create_dispatch_indirect_buffer(None, 0);
        let buffer = api.create_dispatch_indirect_buffer(None, 1);
        assert!(api.write_dispatch_indirect_buffer(&buffer, 0, &[dispatch_args(1, 1, 1)]));

        let counter_groups: &[&[(usize, GpuBinding)]] = &[&[(0, GpuBinding::Buffer(&counter))]];
        let pass = GpuIndirectComputePass {
            label: None,
            shader: &shader,
            bind_groups: counter_groups,
        };
        assert!(!api.dispatch_indirect(&pass, &empty, 0));
        assert!(!api.dispatch_indirect(&pass, &buffer, 1));

        let self_bound: &[&[(usize, GpuBinding)]] = &[&[(0, GpuBinding::DispatchIndirectBuffer(&buffer))]];
        let self_bound_pass = GpuIndirectComputePass {
            label: None,
            shader: &shader,
            bind_groups: self_bound,
        };
        assert!(!api.dispatch_indirect(&self_bound_pass, &buffer, 0));

        assert!(api.dispatch_indirect(&pass, &buffer, 0));
        assert_eq!(take_count(&api, &counter), 1);
    }

    #[test]
    fn empty_uniform_storage_buffers_can_be_bound_where_they_fit() {
        let Some(api) = RenderApi::new_headless() else {
            return;
        };

        let fitting_wgsl = r#"
            @group(0) @binding(0) var<uniform> scale: f32;
            @group(0) @binding(1) var<storage, read> values: array<f32>;

            @vertex
            fn vs_main(@builtin(vertex_index) index: u32) -> @builtin(position) vec4f {
                let uv = vec2f(f32((index << 1) & 2), f32(index & 2));
                return vec4f(uv * 2.0 - 1.0, 0.0, 1.0);
            }

            @fragment
            fn fs_main() -> @location(0) vec4f {
                return vec4f(scale * values[0]);
            }
        "#;

        let fitting_shader = api.create_shader(None, fitting_wgsl, GpuShaderDesc::default()).unwrap();
        let larger_shader = api.create_shader(None, BINDINGS_WGSL, GpuShaderDesc::default()).unwrap();
        let target = api.create_texture(None, [4, 4], GpuTextureDimension::D2, GpuTextureFormat::Rgba8Unorm, 1);
        let texture = api.create_texture(None, [4, 4], GpuTextureDimension::D2, GpuTextureFormat::Rgba8Unorm, 1);
        let sampler = api.create_sampler(None, GpuFilterMode::Linear);
        let uniform = api.create_uniform_storage_buffer(None, 0);
        let storage = api.create_uniform_storage_buffer(None, 0);

        let bindings = [(0, GpuBinding::Buffer(&uniform)), (1, GpuBinding::Buffer(&storage))];
        let bind_groups: [&[(usize, GpuBinding)]; 1] = [&bindings];
        let pass = GpuRenderPass {
            label: None,
            target: Some(GpuRenderPassTarget {
                view: &target,
                mip_level: 0,
                layer: 0,
                ops: GpuPassOps::Clear([0.0; 4]),
            }),
            bind_groups: &bind_groups,
            ..pass_without_target(&fitting_shader)
        };

        assert!(api.draw(&pass, 0..3, 0..1));
        assert!(!draw_with_bindings(
            &api,
            &larger_shader,
            &target,
            &texture,
            &sampler,
            &uniform
        ));
    }

    #[test]
    fn dropping_handles_releases_resources() {
        let Some(api) = RenderApi::new_headless() else {
            return;
        };

        let layout = GpuVertexBufferLayout::new(GpuVertexStepMode::Vertex, [(0, GpuVertexBufferLayoutEntryTy::Float)]).unwrap();

        let texture = api.create_texture(None, [4, 4], GpuTextureDimension::D2, GpuTextureFormat::Rgba8Unorm, 1);
        let sampler = api.create_sampler(None, GpuFilterMode::Linear);
        let shader = api.create_shader(None, FULLSCREEN_WGSL, GpuShaderDesc::default()).unwrap();
        let vertices = api.create_vertex_buffer(None, 4, layout);
        let uniforms = api.create_uniform_storage_buffer(None, 16);
        let indices = api.create_index_buffer(None, 4);

        let counts = |api: &RenderApi| {
            let state = api.inner().state.lock().unwrap();

            [
                state.resources.textures.len(),
                state.resources.samplers.len(),
                state.resources.shaders.len(),
                state.resources.buffers.len(),
            ]
        };

        assert_eq!(counts(&api), [1, 1, 1, 3]);

        drop(texture);
        assert_eq!(counts(&api), [0, 1, 1, 3]);
        drop(sampler);
        assert_eq!(counts(&api), [0, 0, 1, 3]);
        drop(shader);
        assert_eq!(counts(&api), [0, 0, 0, 3]);
        drop(vertices);
        assert_eq!(counts(&api), [0, 0, 0, 2]);
        drop(uniforms);
        assert_eq!(counts(&api), [0, 0, 0, 1]);
        drop(indices);
        assert_eq!(counts(&api), [0, 0, 0, 0]);
    }

    #[test]
    fn dropping_a_bound_resource_evicts_only_its_bind_groups() {
        let Some(api) = RenderApi::new_headless() else {
            return;
        };

        let shader = api.create_shader(None, BINDINGS_WGSL, GpuShaderDesc::default()).unwrap();
        let target = api.create_texture(None, [4, 4], GpuTextureDimension::D2, GpuTextureFormat::Rgba8Unorm, 1);
        let texture = api.create_texture(None, [4, 4], GpuTextureDimension::D2, GpuTextureFormat::Rgba8Unorm, 1);
        let other_texture = api.create_texture(None, [4, 4], GpuTextureDimension::D2, GpuTextureFormat::Rgba8Unorm, 1);
        let sampler = api.create_sampler(None, GpuFilterMode::Linear);
        let other_sampler = api.create_sampler(None, GpuFilterMode::Linear);
        let buffer = api.create_uniform_storage_buffer(None, 16);
        let other_buffer = api.create_uniform_storage_buffer(None, 16);

        let bind_group_count = |api: &RenderApi| api.inner().state.lock().unwrap().cache.bind_groups().len();

        assert!(draw_with_bindings(&api, &shader, &target, &texture, &sampler, &buffer));
        assert!(draw_with_bindings(&api, &shader, &target, &other_texture, &sampler, &buffer));
        assert_eq!(bind_group_count(&api), 2);

        drop(texture);
        assert_eq!(bind_group_count(&api), 1);

        assert!(draw_with_bindings(
            &api,
            &shader,
            &target,
            &other_texture,
            &other_sampler,
            &buffer
        ));
        assert_eq!(bind_group_count(&api), 2);

        drop(sampler);
        assert_eq!(bind_group_count(&api), 1);

        assert!(draw_with_bindings(
            &api,
            &shader,
            &target,
            &other_texture,
            &other_sampler,
            &other_buffer
        ));
        assert_eq!(bind_group_count(&api), 2);

        drop(buffer);
        assert_eq!(bind_group_count(&api), 1);
    }

    #[test]
    fn dropping_a_shader_evicts_only_its_pipelines() {
        let Some(api) = RenderApi::new_headless() else {
            return;
        };

        let shader = api.create_shader(None, FULLSCREEN_WGSL, GpuShaderDesc::default()).unwrap();
        let other_shader = api.create_shader(None, FULLSCREEN_WGSL, GpuShaderDesc::default()).unwrap();
        let target = api.create_texture(None, [4, 4], GpuTextureDimension::D2, GpuTextureFormat::Rgba8Unorm, 1);

        for shader in [&shader, &other_shader] {
            let pass = GpuRenderPass {
                label: None,
                target: Some(GpuRenderPassTarget {
                    view: &target,
                    mip_level: 0,
                    layer: 0,
                    ops: GpuPassOps::Clear([0.0; 4]),
                }),
                ..pass_without_target(shader)
            };

            assert!(api.draw(&pass, 0..3, 0..1));
        }

        let pipeline_count = |api: &RenderApi| api.inner().state.lock().unwrap().cache.pipelines().len();

        assert_eq!(pipeline_count(&api), 2);

        drop(shader);

        assert_eq!(pipeline_count(&api), 1);
    }

    #[test]
    fn handles_can_outlive_the_api() {
        let Some(api) = RenderApi::new_headless() else {
            return;
        };

        let texture = api.create_texture(None, [4, 4], GpuTextureDimension::D2, GpuTextureFormat::Rgba8Unorm, 1);
        let buffer = api.create_uniform_storage_buffer(None, 16);

        drop(api);
        drop(texture);
        drop(buffer);
    }

    #[test]
    fn clones_share_resources() {
        let Some(api) = RenderApi::new_headless() else {
            return;
        };

        let clone = api.clone();

        let shader = api.create_shader(None, FULLSCREEN_WGSL, GpuShaderDesc::default()).unwrap();
        let target = clone.create_texture(None, [4, 4], GpuTextureDimension::D2, GpuTextureFormat::Rgba8Unorm, 1);

        let pass = GpuRenderPass {
            label: None,
            target: Some(GpuRenderPassTarget {
                view: &target,
                mip_level: 0,
                layer: 0,
                ops: GpuPassOps::Clear([0.0; 4]),
            }),
            ..pass_without_target(&shader)
        };

        assert!(clone.draw(&pass, 0..3, 0..1));

        drop(api);

        assert!(clone.draw(&pass, 0..3, 0..1));
        assert_eq!(clone.inner().state.lock().unwrap().resources.textures.len(), 1);
    }

    #[test]
    fn handles_outlive_all_clones() {
        let Some(api) = RenderApi::new_headless() else {
            return;
        };

        let clone = api.clone();
        let texture = clone.create_texture(None, [4, 4], GpuTextureDimension::D2, GpuTextureFormat::Rgba8Unorm, 1);

        drop(api);
        drop(clone);
        drop(texture);
    }

    #[test]
    fn handle_clones_have_the_same_id() {
        let Some(api) = RenderApi::new_headless() else {
            return;
        };

        let layout = GpuVertexBufferLayout::new(GpuVertexStepMode::Vertex, [(0, GpuVertexBufferLayoutEntryTy::Float)]).unwrap();

        let texture = api.create_texture(None, [4, 4], GpuTextureDimension::D2, GpuTextureFormat::Rgba8Unorm, 1);
        let sampler = api.create_sampler(None, GpuFilterMode::Linear);
        let shader = api.create_shader(None, FULLSCREEN_WGSL, GpuShaderDesc::default()).unwrap();
        let vertices = api.create_vertex_buffer(None, 4, layout);
        let uniforms = api.create_uniform_storage_buffer(None, 16);
        let indices = api.create_index_buffer(None, 4);

        assert_eq!(texture.clone().id(), texture.id());
        assert_eq!(sampler.clone().id(), sampler.id());
        assert_eq!(shader.clone().id(), shader.id());
        assert_eq!(vertices.clone().id(), vertices.id());
        assert_eq!(uniforms.clone().id(), uniforms.id());
        assert_eq!(indices.clone().id(), indices.id());
    }

    #[test]
    fn handle_clones_stay_usable_after_the_original_is_dropped() {
        let Some(api) = RenderApi::new_headless() else {
            return;
        };

        let shader = api.create_shader(None, BINDINGS_WGSL, GpuShaderDesc::default()).unwrap();
        let target = api.create_texture(None, [4, 4], GpuTextureDimension::D2, GpuTextureFormat::Rgba8Unorm, 1);
        let texture = api.create_texture(None, [4, 4], GpuTextureDimension::D2, GpuTextureFormat::Rgba8Unorm, 1);
        let sampler = api.create_sampler(None, GpuFilterMode::Linear);
        let buffer = api.create_uniform_storage_buffer(None, 16);

        let shader_clone = shader.clone();
        let target_clone = target.clone();
        let texture_clone = texture.clone();
        let sampler_clone = sampler.clone();
        let buffer_clone = buffer.clone();

        drop(shader);
        drop(target);
        drop(texture);
        drop(sampler);
        drop(buffer);

        assert!(api.write_uniform_storage_buffer_with(&buffer_clone, 0, 16, |mut bytes| bytes.fill(1)));
        assert!(draw_with_bindings(
            &api,
            &shader_clone,
            &target_clone,
            &texture_clone,
            &sampler_clone,
            &buffer_clone
        ));

        let state = api.inner().state.lock().unwrap();

        assert_eq!(state.resources.textures.len(), 2);
        assert_eq!(state.resources.samplers.len(), 1);
        assert_eq!(state.resources.shaders.len(), 1);
        assert_eq!(state.resources.buffers.len(), 1);
    }

    #[test]
    fn caches_are_evicted_only_after_the_last_clone_drops() {
        let Some(api) = RenderApi::new_headless() else {
            return;
        };

        let shader = api.create_shader(None, BINDINGS_WGSL, GpuShaderDesc::default()).unwrap();
        let target = api.create_texture(None, [4, 4], GpuTextureDimension::D2, GpuTextureFormat::Rgba8Unorm, 1);
        let texture = api.create_texture(None, [4, 4], GpuTextureDimension::D2, GpuTextureFormat::Rgba8Unorm, 1);
        let sampler = api.create_sampler(None, GpuFilterMode::Linear);
        let buffer = api.create_uniform_storage_buffer(None, 16);

        assert!(draw_with_bindings(&api, &shader, &target, &texture, &sampler, &buffer));

        let counts = |api: &RenderApi| {
            let state = api.inner().state.lock().unwrap();

            [state.cache.bind_groups().len(), state.cache.pipelines().len()]
        };

        assert_eq!(counts(&api), [1, 1]);

        let texture_clone = texture.clone();
        let shader_clone = shader.clone();

        drop(texture);
        drop(shader);
        assert_eq!(counts(&api), [1, 1]);

        drop(texture_clone);
        assert_eq!(counts(&api), [0, 1]);

        drop(shader_clone);
        assert_eq!(counts(&api), [0, 0]);
    }

    #[test]
    fn handle_clones_can_outlive_the_api() {
        let Some(api) = RenderApi::new_headless() else {
            return;
        };

        let api_clone = api.clone();
        let texture = api.create_texture(None, [4, 4], GpuTextureDimension::D2, GpuTextureFormat::Rgba8Unorm, 1);
        let buffer = api.create_uniform_storage_buffer(None, 16);
        let texture_clone = texture.clone();
        let buffer_clone = buffer.clone();

        drop(api);
        drop(api_clone);
        drop(texture);
        drop(buffer);
        drop(texture_clone);
        drop(buffer_clone);
    }

    #[test]
    fn handle_clones_dropped_from_several_threads_release_once() {
        let Some(api) = RenderApi::new_headless() else {
            return;
        };

        let texture = api.create_texture(None, [4, 4], GpuTextureDimension::D2, GpuTextureFormat::Rgba8Unorm, 1);

        std::thread::scope(|scope| {
            for _ in 0..4 {
                let texture = texture.clone();

                scope.spawn(move || {
                    for _ in 0..64 {
                        drop(texture.clone());
                    }
                });
            }
        });

        assert_eq!(api.inner().state.lock().unwrap().resources.textures.len(), 1);

        drop(texture);

        assert_eq!(api.inner().state.lock().unwrap().resources.textures.len(), 0);
    }

    #[test]
    fn same_binding_index_in_different_groups_is_allowed() {
        let Some(api) = RenderApi::new_headless() else {
            return;
        };

        let target = api.create_texture(None, [4, 4], GpuTextureDimension::D2, GpuTextureFormat::Rgba8Unorm, 1);
        let texture = api.create_texture(None, [4, 4], GpuTextureDimension::D2, GpuTextureFormat::Rgba8Unorm, 1);
        let sampler = api.create_sampler(None, GpuFilterMode::Linear);

        let tex = GpuBinding::Texture {
            texture: &texture,
            mip_level: None,
            layer: None,
        };
        let samp = GpuBinding::Sampler(&sampler);

        let group_1_only = api.create_shader(None, GROUP_1_ONLY_WGSL, GpuShaderDesc::default()).unwrap();

        assert!(draw_with_bind_groups(
            &api,
            &group_1_only,
            &target,
            &[&[(2, samp), (3, tex)], &[(2, tex), (3, samp)]]
        ));
        assert!(!draw_with_bind_groups(
            &api,
            &group_1_only,
            &target,
            &[&[(2, tex), (3, samp)], &[(3, tex), (2, samp)]]
        ));
    }

    #[test]
    fn writer_can_drop_a_handle() {
        let Some(api) = RenderApi::new_headless() else {
            return;
        };

        let buffer = api.create_uniform_storage_buffer(None, 16);
        let other = api.create_uniform_storage_buffer(None, 16);

        assert!(api.write_uniform_storage_buffer_with(&buffer, 0, 16, |mut bytes| {
            drop(other);
            bytes.fill(1);
        }));
        assert_eq!(api.inner().state.lock().unwrap().resources.buffers.len(), 1);
    }

    #[test]
    fn new_resource_in_a_reused_slot_gets_a_new_bind_group() {
        let Some(api) = RenderApi::new_headless() else {
            return;
        };

        let shader = api.create_shader(None, BINDINGS_WGSL, GpuShaderDesc::default()).unwrap();
        let target = api.create_texture(None, [4, 4], GpuTextureDimension::D2, GpuTextureFormat::Rgba8Unorm, 1);
        let sampler = api.create_sampler(None, GpuFilterMode::Linear);
        let buffer = api.create_uniform_storage_buffer(None, 16);

        let texture = api.create_texture(None, [4, 4], GpuTextureDimension::D2, GpuTextureFormat::Rgba8Unorm, 1);
        let old_id = texture.id;

        assert!(draw_with_bindings(&api, &shader, &target, &texture, &sampler, &buffer));

        drop(texture);

        let texture = api.create_texture(None, [4, 4], GpuTextureDimension::D2, GpuTextureFormat::Rgba8Unorm, 1);

        assert_eq!(texture.id.index, old_id.index);
        assert_ne!(texture.id.version, old_id.version);
        assert!(draw_with_bindings(&api, &shader, &target, &texture, &sampler, &buffer));
        assert_eq!(api.inner().state.lock().unwrap().cache.bind_groups().len(), 1);
    }

    #[test]
    fn handles_are_shareable_between_threads() {
        fn assert_send_sync<T: Send + Sync>() {}

        assert_send_sync::<GpuTexture>();
        assert_send_sync::<GpuSampler>();
        assert_send_sync::<GpuShader>();
        assert_send_sync::<GpuVertexBuffer>();
        assert_send_sync::<GpuUniformStorageBuffer>();
        assert_send_sync::<GpuIndexBuffer>();
    }

    #[test]
    fn drops_handles_while_other_threads_draw() {
        let Some(api) = RenderApi::new_headless() else {
            return;
        };

        std::thread::scope(|scope| {
            for _ in 0..4 {
                scope.spawn(|| {
                    let shader = api.create_shader(None, BINDINGS_WGSL, GpuShaderDesc::default()).unwrap();
                    let target = api.create_texture(None, [4, 4], GpuTextureDimension::D2, GpuTextureFormat::Rgba8Unorm, 1);
                    let sampler = api.create_sampler(None, GpuFilterMode::Linear);
                    let buffer = api.create_uniform_storage_buffer(None, 16);

                    for _ in 0..16 {
                        let texture = api.create_texture(None, [4, 4], GpuTextureDimension::D2, GpuTextureFormat::Rgba8Unorm, 1);

                        assert!(draw_with_bindings(&api, &shader, &target, &texture, &sampler, &buffer));
                    }
                });
            }
        });

        let state = api.inner().state.lock().unwrap();

        assert_eq!(state.resources.textures.len(), 0);
        assert_eq!(state.cache.bind_groups().len(), 0);
    }

    #[test]
    fn reflects_bind_group_layouts() {
        let wgsl = r#"
            @group(0) @binding(1) var tex: texture_2d<f32>;
            @group(0) @binding(0) var samp: sampler;
            @group(0) @binding(2) var shadow: texture_depth_2d;
            @group(0) @binding(3) var shadow_samp: sampler_comparison;
            @group(2) @binding(0) var<uniform> globals: vec4f;
            @group(2) @binding(1) var<storage, read> items: array<vec4f>;
            @group(2) @binding(2) var<storage, read_write> output: array<vec4f>;

            @vertex
            fn vs_main() -> @builtin(position) vec4f {
                return globals + items[0];
            }

            @fragment
            fn fs_main() -> @location(0) vec4f {
                output[0] = vec4f(1.0);
                return textureSample(tex, samp, vec2f(0.0)) * textureSampleCompare(shadow, shadow_samp, vec2f(0.0), 0.5);
            }
        "#;

        let layouts = reflect_bind_group_layouts(&parse_shader(wgsl).unwrap(), &["vs_main", "fs_main"]).unwrap();

        assert_eq!(
            layout_keys(&layouts),
            vec![
                vec![
                    (0, GpuBindingTy::Sampler),
                    (
                        1,
                        GpuBindingTy::Texture {
                            sample_kind: GpuTextureSampleKind::Float,
                            dimension: GpuTextureViewDimension::D2,
                        }
                    ),
                    (
                        2,
                        GpuBindingTy::Texture {
                            sample_kind: GpuTextureSampleKind::Depth,
                            dimension: GpuTextureViewDimension::D2,
                        }
                    ),
                    (3, GpuBindingTy::ComparisonSampler),
                ],
                vec![],
                vec![
                    (0, GpuBindingTy::UniformBuffer),
                    (1, GpuBindingTy::StorageBuffer { read_only: true }),
                    (2, GpuBindingTy::StorageBuffer { read_only: false }),
                ],
            ]
        );
    }

    #[test]
    fn reflects_uniform_struct_members() {
        let wgsl = r#"
            struct Material {
                speed: f32,
                color: vec4<f32>,
                transform: mat4x4<f32>,
                count: u32,
            }

            @group(1) @binding(2) var<uniform> material: Material;

            @vertex
            fn vs_main() -> @builtin(position) vec4f {
                return material.color * material.speed;
            }

            @fragment
            fn fs_main() -> @location(0) vec4f {
                return material.transform[0] * f32(material.count);
            }
        "#;

        let layouts = reflect_bind_group_layouts(&parse_shader(wgsl).unwrap(), &["vs_main", "fs_main"]).unwrap();
        let entry = &layouts[1][0];

        assert_eq!(entry.binding, 2);
        assert_eq!(entry.size, 112);

        let members = entry
            .members
            .iter()
            .map(|member| (member.name.as_str(), member.offset, member.ty))
            .collect::<Vec<_>>();

        assert_eq!(
            members,
            [
                ("speed", 0, GpuBufferMemberTy::Float),
                ("color", 16, GpuBufferMemberTy::Float4),
                ("transform", 32, GpuBufferMemberTy::Float4x4),
                ("count", 96, GpuBufferMemberTy::UInt),
            ]
        );
        assert_eq!(entry.member("count").map(|member| member.offset), Some(96));
        assert!(entry.member("missing").is_none());
    }

    #[test]
    fn reflects_only_globals_the_entry_points_reach() {
        let wgsl = r#"
            @group(0) @binding(0) var<uniform> direct: vec4f;
            @group(0) @binding(1) var<uniform> unused: vec4f;
            @group(0) @binding(2) var<storage, read_write> by_void_call: array<vec4f>;
            @group(1) @binding(0) var<uniform> by_nested_call: vec4f;
            @group(1) @binding(1) var unsupported_but_unused: texture_3d<f32>;
            @group(2) @binding(0) var<uniform> other_entry_point: vec4f;

            fn nested() -> vec4f {
                return by_nested_call;
            }

            fn with_result() -> vec4f {
                return nested();
            }

            fn store() {
                by_void_call[0] = vec4f(1.0);
            }

            @vertex
            fn vs_main() -> @builtin(position) vec4f {
                return direct;
            }

            @fragment
            fn fs_main() -> @location(0) vec4f {
                if (direct.x > 0.0) {
                    store();
                }
                return with_result();
            }

            @compute @workgroup_size(1)
            fn cs_main() {
                _ = other_entry_point;
            }
        "#;

        let layouts = reflect_bind_group_layouts(&parse_shader(wgsl).unwrap(), &["vs_main", "fs_main"]).unwrap();

        assert_eq!(
            layout_keys(&layouts),
            vec![
                vec![
                    (0, GpuBindingTy::UniformBuffer),
                    (2, GpuBindingTy::StorageBuffer { read_only: false }),
                ],
                vec![(0, GpuBindingTy::UniformBuffer)],
            ]
        );
    }

    #[test]
    fn reflects_storage_textures() {
        let wgsl = r#"
            @group(0) @binding(0) var a: texture_storage_2d<rgba8unorm, write>;
            @group(0) @binding(1) var b: texture_storage_2d<rgba16float, read>;
            @group(0) @binding(2) var c: texture_storage_2d<r32float, read_write>;

            @compute @workgroup_size(1)
            fn cs_main() {
                textureStore(a, vec2u(0), textureLoad(b, vec2u(0)) + textureLoad(c, vec2u(0)));
            }
        "#;

        let layouts = reflect_bind_group_layouts(&parse_shader(wgsl).unwrap(), &["cs_main"]).unwrap();
        let tys = layouts[0].iter().map(|entry| entry.ty).collect::<Vec<_>>();

        assert_eq!(
            tys,
            [
                GpuBindingTy::StorageTexture {
                    format: GpuTextureFormat::Rgba8Unorm,
                    access: GpuStorageTextureAccess::WriteOnly,
                    dimension: GpuTextureViewDimension::D2,
                },
                GpuBindingTy::StorageTexture {
                    format: GpuTextureFormat::Rgba16Float,
                    access: GpuStorageTextureAccess::ReadOnly,
                    dimension: GpuTextureViewDimension::D2,
                },
                GpuBindingTy::StorageTexture {
                    format: GpuTextureFormat::R32Float,
                    access: GpuStorageTextureAccess::ReadWrite,
                    dimension: GpuTextureViewDimension::D2,
                },
            ]
        );
    }

    #[test]
    fn rejects_unsupported_storage_textures() {
        let rejected = [
            "texture_storage_2d<rgba32float, write>",
            "texture_storage_2d<rgba8unorm, read_write>",
            "texture_storage_2d<rgba16float, read_write>",
        ];

        for ty in rejected {
            let wgsl = format!(
                r#"
                @group(0) @binding(0) var img: {ty};

                @compute @workgroup_size(1)
                fn cs_main() {{
                    _ = textureDimensions(img);
                }}
            "#
            );

            assert_eq!(
                reflect_bind_group_layouts(&parse_shader(&wgsl).unwrap(), &["cs_main"]),
                None,
                "{ty}"
            );
        }
    }

    #[test]
    fn reflects_array_and_cube_textures() {
        let wgsl = r#"
            @group(0) @binding(0) var a: texture_2d_array<f32>;
            @group(0) @binding(1) var b: texture_cube<f32>;
            @group(0) @binding(2) var c: texture_depth_2d_array;
            @group(0) @binding(3) var d: texture_depth_cube;
            @group(0) @binding(4) var e: texture_storage_2d_array<rgba8unorm, write>;
            @group(0) @binding(5) var f: texture_2d_array<u32>;

            @compute @workgroup_size(1)
            fn cs_main() {
                _ = textureDimensions(a);
                _ = textureDimensions(b);
                _ = textureDimensions(c);
                _ = textureDimensions(d);
                _ = textureDimensions(e);
                _ = textureDimensions(f);
            }
        "#;

        let layouts = reflect_bind_group_layouts(&parse_shader(wgsl).unwrap(), &["cs_main"]).unwrap();
        let tys = layouts[0].iter().map(|entry| entry.ty).collect::<Vec<_>>();
        let texture = |sample_kind, dimension| GpuBindingTy::Texture { sample_kind, dimension };

        assert_eq!(
            tys,
            [
                texture(GpuTextureSampleKind::Float, GpuTextureViewDimension::D2Array),
                texture(GpuTextureSampleKind::Float, GpuTextureViewDimension::Cube),
                texture(GpuTextureSampleKind::Depth, GpuTextureViewDimension::D2Array),
                texture(GpuTextureSampleKind::Depth, GpuTextureViewDimension::Cube),
                GpuBindingTy::StorageTexture {
                    format: GpuTextureFormat::Rgba8Unorm,
                    access: GpuStorageTextureAccess::WriteOnly,
                    dimension: GpuTextureViewDimension::D2Array,
                },
                texture(GpuTextureSampleKind::Uint, GpuTextureViewDimension::D2Array),
            ]
        );
    }

    #[test]
    fn rejects_cube_array_1d_and_3d_textures() {
        let rejected = [
            "texture_cube_array<f32>",
            "texture_depth_cube_array",
            "texture_1d<f32>",
            "texture_3d<f32>",
            "texture_storage_3d<rgba8unorm, write>",
        ];

        for ty in rejected {
            let wgsl = format!(
                r#"
                @group(0) @binding(0) var img: {ty};

                @compute @workgroup_size(1)
                fn cs_main() {{
                    _ = textureDimensions(img);
                }}
            "#
            );

            assert_eq!(
                reflect_bind_group_layouts(&parse_shader(&wgsl).unwrap(), &["cs_main"]),
                None,
                "{ty}"
            );
        }
    }

    #[test]
    fn reflects_vertex_attributes_from_arguments_and_structs() {
        let wgsl = r#"
            struct Instance {
                @location(3) color: vec4f,
                @location(1) id: u32,
                @builtin(instance_index) instance: u32,
            }

            @vertex
            fn vs_main(@location(2) position: vec3f, @builtin(vertex_index) vertex: u32, instance: Instance) -> @builtin(position) vec4f {
                return vec4f(position, 1.0);
            }
        "#;

        assert_eq!(
            reflect_vertex_attributes(&parse_shader(wgsl).unwrap()),
            Some(vec![
                (1, GpuVertexBufferLayoutEntryTy::UInt),
                (2, GpuVertexBufferLayoutEntryTy::Float3),
                (3, GpuVertexBufferLayoutEntryTy::Float4),
            ])
        );
    }

    #[test]
    fn rejects_shaders_without_a_vertex_entry_point() {
        let wgsl = r#"
            @fragment
            fn fs_main() -> @location(0) vec4f {
                return vec4f(1.0);
            }
        "#;

        assert_eq!(reflect_vertex_attributes(&parse_shader(wgsl).unwrap()), None);
    }

    #[test]
    fn checks_vertex_layouts_against_attributes() {
        let layout = |entries: &[(usize, GpuVertexBufferLayoutEntryTy)]| {
            GpuVertexBufferLayout::new(GpuVertexStepMode::Vertex, entries.iter().copied()).unwrap()
        };

        let attributes = [
            (0, GpuVertexBufferLayoutEntryTy::Float3),
            (1, GpuVertexBufferLayoutEntryTy::UInt),
        ];

        let vertices = layout(&[
            (0, GpuVertexBufferLayoutEntryTy::Float3),
            (5, GpuVertexBufferLayoutEntryTy::Float2),
        ]);
        let instances = layout(&[(1, GpuVertexBufferLayoutEntryTy::UInt)]);
        let wrong_type = layout(&[(1, GpuVertexBufferLayoutEntryTy::Int)]);
        let duplicate = layout(&[
            (0, GpuVertexBufferLayoutEntryTy::Float3),
            (1, GpuVertexBufferLayoutEntryTy::UInt),
        ]);

        assert!(vertex_layouts_satisfy_attributes(&attributes, &[&vertices, &instances]));
        assert!(!vertex_layouts_satisfy_attributes(&attributes, &[&vertices]));
        assert!(!vertex_layouts_satisfy_attributes(&attributes, &[&vertices, &wrong_type]));
        assert!(!vertex_layouts_satisfy_attributes(&attributes, &[&vertices, &duplicate]));
    }

    #[test]
    fn rejects_fragment_inputs_the_vertex_stage_does_not_output() {
        let wgsl = r#"
            @vertex
            fn vs_main(@builtin(vertex_index) index: u32) -> @builtin(position) vec4f {
                return vec4f(0.0);
            }

            @fragment
            fn fs_main(@location(0) color: vec4f) -> @location(0) vec4f {
                return color;
            }
        "#;

        assert_eq!(check_stage_interface(&parse_shader(wgsl).unwrap()), None);

        let Some(api) = RenderApi::new_headless() else {
            return;
        };

        assert!(api.create_shader(None, wgsl, GpuShaderDesc::default()).is_none());
    }

    #[test]
    fn accepts_matching_stage_interfaces_through_structs() {
        let wgsl = r#"
            struct VertexOutput {
                @builtin(position) position: vec4f,
                @location(0) color: vec4f,
                @location(1) uv: vec2f,
                @location(2) @interpolate(flat) id: u32,
                @location(3) unused: vec3f,
            }

            struct FragmentInput {
                @builtin(position) position: vec4f,
                @location(1) uv: vec2f,
                @location(2) @interpolate(flat) id: u32,
            }

            @vertex
            fn vs_main(@builtin(vertex_index) index: u32) -> VertexOutput {
                return VertexOutput(vec4f(0.0), vec4f(1.0), vec2f(0.0), index, vec3f(0.0));
            }

            @fragment
            fn fs_main(input: FragmentInput, @location(0) color: vec4f) -> @location(0) vec4f {
                return color * input.uv.x * f32(input.id);
            }
        "#;

        assert_eq!(check_stage_interface(&parse_shader(wgsl).unwrap()), Some(()));

        let Some(api) = RenderApi::new_headless() else {
            return;
        };

        assert!(api.create_shader(None, wgsl, GpuShaderDesc::default()).is_some());
    }

    #[test]
    fn rejects_stage_interface_type_mismatches() {
        let wgsl = r#"
            struct VertexOutput {
                @builtin(position) position: vec4f,
                @location(0) color: vec3f,
            }

            @vertex
            fn vs_main() -> VertexOutput {
                return VertexOutput(vec4f(0.0), vec3f(1.0));
            }

            @fragment
            fn fs_main(@location(0) color: vec4f) -> @location(0) vec4f {
                return color;
            }
        "#;

        assert_eq!(check_stage_interface(&parse_shader(wgsl).unwrap()), None);

        let Some(api) = RenderApi::new_headless() else {
            return;
        };

        assert!(api.create_shader(None, wgsl, GpuShaderDesc::default()).is_none());
    }

    #[test]
    fn rejects_shaders_without_a_fragment_entry_point() {
        let wgsl = r#"
            @vertex
            fn vs_main() -> @builtin(position) vec4f {
                return vec4f(0.0);
            }
        "#;

        assert_eq!(check_stage_interface(&parse_shader(wgsl).unwrap()), None);
    }

    #[test]
    fn failed_pipelines_are_created_once_and_evicted_with_the_shader() {
        let Some(api) = RenderApi::new_headless() else {
            return;
        };

        let wgsl = r#"
            @vertex
            fn vs_main(@builtin(vertex_index) index: u32) -> @builtin(position) vec4f {
                return vec4f(0.0);
            }

            @fragment
            fn fs_main() -> @location(0) vec4u {
                return vec4u(1);
            }
        "#;

        let shader = api.create_shader(None, wgsl, GpuShaderDesc::default()).unwrap();
        let target = api.create_texture(None, [4, 4], GpuTextureDimension::D2, GpuTextureFormat::Rgba8Unorm, 1);

        let pass = GpuRenderPass {
            label: None,
            target: Some(GpuRenderPassTarget {
                view: &target,
                mip_level: 0,
                layer: 0,
                ops: GpuPassOps::Clear([0.0; 4]),
            }),
            ..pass_without_target(&shader)
        };

        assert!(!api.draw(&pass, 0..3, 0..1));
        assert!(!api.draw(&pass, 0..3, 0..1));

        {
            let state = api.inner().state.lock().unwrap();

            assert_eq!(state.cache.pipelines().len(), 1);
            assert!(state.cache.pipelines().values().all(Option::is_none));
        }

        drop(shader);

        assert_eq!(api.inner().state.lock().unwrap().cache.pipelines().len(), 0);
    }

    #[test]
    fn resource_id_is_stable_for_the_same_handle() {
        let Some(api) = RenderApi::new_headless() else {
            return;
        };

        let texture = api.create_texture(None, [4, 4], GpuTextureDimension::D2, GpuTextureFormat::Rgba8Unorm, 1);

        assert_eq!(texture.id(), texture.id());
    }

    #[test]
    fn live_textures_have_different_resource_ids() {
        let Some(api) = RenderApi::new_headless() else {
            return;
        };

        let first = api.create_texture(None, [4, 4], GpuTextureDimension::D2, GpuTextureFormat::Rgba8Unorm, 1);
        let second = api.create_texture(None, [4, 4], GpuTextureDimension::D2, GpuTextureFormat::Rgba8Unorm, 1);

        assert_ne!(first.id(), second.id());
    }

    #[test]
    fn resource_id_is_not_reused_after_release() {
        let Some(api) = RenderApi::new_headless() else {
            return;
        };

        let dropped = api.create_texture(None, [4, 4], GpuTextureDimension::D2, GpuTextureFormat::Rgba8Unorm, 1);
        let dropped_index = dropped.id;
        let dropped_id = dropped.id();
        drop(dropped);

        let reused = api.create_texture(None, [4, 4], GpuTextureDimension::D2, GpuTextureFormat::Rgba8Unorm, 1);

        assert_eq!(reused.id.index, dropped_index.index);
        assert_ne!(reused.id(), dropped_id);
    }

    #[test]
    fn resource_ids_differ_between_kinds() {
        let Some(api) = RenderApi::new_headless() else {
            return;
        };

        let texture = api.create_texture(None, [4, 4], GpuTextureDimension::D2, GpuTextureFormat::Rgba8Unorm, 1);
        let sampler = api.create_sampler(None, GpuFilterMode::Nearest);
        let shader = api.create_shader(None, FULLSCREEN_WGSL, GpuShaderDesc::default()).unwrap();
        let buffer = api.create_uniform_storage_buffer(None, 4);
        let compute = api.create_compute_shader(None, FILL_WGSL).unwrap();

        assert_eq!(texture.id, sampler.id);
        assert_eq!(texture.id, shader.id);
        assert_eq!(texture.id, buffer.id);
        assert_eq!(texture.id, compute.id);

        let ids = [texture.id(), sampler.id(), shader.id(), buffer.id(), compute.id()];

        for (i, a) in ids.iter().enumerate() {
            for b in &ids[i + 1..] {
                assert_ne!(a, b);
            }
        }
    }

    #[test]
    fn resource_ids_are_shared_between_api_clones() {
        let Some(api) = RenderApi::new_headless() else {
            return;
        };
        let clone = api.clone();

        let original = api.create_texture(None, [4, 4], GpuTextureDimension::D2, GpuTextureFormat::Rgba8Unorm, 1);
        let through_clone = clone.create_texture(None, [4, 4], GpuTextureDimension::D2, GpuTextureFormat::Rgba8Unorm, 1);

        assert_ne!(original.id(), through_clone.id());
        assert_eq!(through_clone.id.index, original.id.index + 1);
    }

    const FILL_WGSL: &str = r#"
        @group(0) @binding(0) var img: texture_storage_2d<rgba8unorm, write>;

        @compute @workgroup_size(4, 4)
        fn cs_main(@builtin(global_invocation_id) id: vec3u) {
            textureStore(img, id.xy, vec4f(1.0, 0.0, 1.0, 1.0));
        }
    "#;

    fn fill_pass<'a>(shader: &'a GpuComputeShader, bindings: &'a [&'a [(usize, GpuBinding<'a>)]]) -> GpuComputePass<'a> {
        GpuComputePass {
            label: None,
            shader,
            bind_groups: bindings,
            workgroups: [1, 1, 1],
        }
    }

    #[test]
    fn reports_the_requested_storage_texture_limit() {
        let Some(api) = RenderApi::new_headless() else {
            return;
        };

        let limits = api.limits();
        let device_limits = api.inner().device.limits();

        assert_eq!(
            limits.max_storage_textures_per_shader_stage,
            device_limits.max_storage_textures_per_shader_stage as usize
        );
        assert!(matches!(limits.max_storage_textures_per_shader_stage, 4 | 6));
    }

    #[test]
    fn creates_compute_shaders_and_reflects_them() {
        let Some(api) = RenderApi::new_headless() else {
            return;
        };

        let wgsl = r#"
            struct Particle {
                position: vec2f,
                speed: f32,
            }

            @group(0) @binding(0) var<uniform> delta_time: f32;
            @group(1) @binding(2) var<storage, read_write> particles: array<Particle>;

            @compute @workgroup_size(64, 2, 1)
            fn cs_main(@builtin(global_invocation_id) id: vec3u) {
                particles[id.x].position.y -= particles[id.x].speed * delta_time;
            }
        "#;

        let shader = api.create_compute_shader(Some("particles"), wgsl).unwrap();

        assert_eq!(shader.workgroup_size(), [64, 2, 1]);
        assert_eq!(shader.bind_group_layouts().len(), 2);
        assert_eq!(shader.bind_group_layout_entry(0, 0).unwrap().ty, GpuBindingTy::UniformBuffer);
        assert_eq!(
            shader.bind_group_layout_entry(1, 2).unwrap().ty,
            GpuBindingTy::StorageBuffer { read_only: false }
        );
        assert!(shader.bind_group_layout_entry(1, 0).is_none());
    }

    #[test]
    fn compute_and_render_shaders_need_their_own_entry_points() {
        let Some(api) = RenderApi::new_headless() else {
            return;
        };

        let misnamed = r#"
            @compute @workgroup_size(1)
            fn main() {}
        "#;

        assert!(api.create_compute_shader(None, misnamed).is_none());
        assert!(api.create_compute_shader(None, FULLSCREEN_WGSL).is_none());
        assert!(api.create_shader(None, FILL_WGSL, GpuShaderDesc::default()).is_none());
        assert!(api.create_compute_shader(None, "not wgsl").is_none());
    }

    #[test]
    fn dispatch_writes_storage_textures() {
        let Some(api) = RenderApi::new_headless() else {
            return;
        };

        let shader = api.create_compute_shader(None, FILL_WGSL).unwrap();
        let texture = api.create_texture(None, [4, 4], GpuTextureDimension::D2, GpuTextureFormat::Rgba8Unorm, 1);
        let bindings: &[&[_]] = &[&[(
            0,
            GpuBinding::Texture {
                texture: &texture,
                mip_level: None,
                layer: None,
            },
        )]];

        assert!(api.dispatch(&fill_pass(&shader, bindings)));
        assert_eq!(read_texture_rgba8(&api, &texture, 0), [255, 0, 255, 255].repeat(16));
    }

    #[test]
    fn dispatch_reads_and_writes_r32_float_storage_textures() {
        let Some(api) = RenderApi::new_headless() else {
            return;
        };

        let wgsl = r#"
            @group(0) @binding(0) var img: texture_storage_2d<r32float, read_write>;

            @compute @workgroup_size(2, 2)
            fn cs_main(@builtin(global_invocation_id) id: vec3u) {
                textureStore(img, id.xy, textureLoad(img, id.xy) * 2.0);
            }
        "#;

        let shader = api.create_compute_shader(None, wgsl).unwrap();
        let texture = api.create_texture(None, [2, 2], GpuTextureDimension::D2, GpuTextureFormat::R32Float, 1);
        let values = [1.0_f32, 2.0, 3.0, 4.0];

        assert!(api.write_texture(&texture, 0, 0, &values.map(f32::to_le_bytes).concat()));

        let bindings: &[&[_]] = &[&[(
            0,
            GpuBinding::Texture {
                texture: &texture,
                mip_level: Some(0),
                layer: None,
            },
        )]];

        assert!(api.dispatch(&fill_pass(&shader, bindings)));

        let read = api.read_texture(&texture, 0, 0).unwrap();
        let read = read
            .chunks(4)
            .map(|bytes| f32::from_le_bytes(bytes.try_into().unwrap()))
            .collect::<Vec<_>>();
        assert_eq!(read, [2.0, 4.0, 6.0, 8.0]);
    }

    #[test]
    fn dispatch_writes_a_single_mip_level() {
        let Some(api) = RenderApi::new_headless() else {
            return;
        };

        let shader = api.create_compute_shader(None, FILL_WGSL).unwrap();
        let texture = api.create_texture(None, [8, 8], GpuTextureDimension::D2, GpuTextureFormat::Rgba8Unorm, 2);
        let bind = |mip_level| {
            let bindings: &[&[_]] = &[&[(
                0,
                GpuBinding::Texture {
                    texture: &texture,
                    mip_level,
                    layer: None,
                },
            )]];

            api.dispatch(&fill_pass(&shader, bindings))
        };

        // storage bindings need a single-mip view
        assert!(!bind(None));
        assert!(!bind(Some(2)));
        assert!(bind(Some(1)));

        assert_eq!(read_texture_rgba8(&api, &texture, 1), [255, 0, 255, 255].repeat(16));
        assert_eq!(read_texture_rgba8(&api, &texture, 0), [0; 4].repeat(64));
    }

    #[test]
    fn fragment_shaders_write_storage_textures() {
        let Some(api) = RenderApi::new_headless() else {
            return;
        };

        let wgsl = r#"
            @group(0) @binding(0) var img: texture_storage_2d<rgba8unorm, write>;

            @vertex
            fn vs_main(@builtin(vertex_index) index: u32) -> @builtin(position) vec4f {
                let uv = vec2f(f32((index << 1) & 2), f32(index & 2));
                return vec4f(uv * 2.0 - 1.0, 0.0, 1.0);
            }

            @fragment
            fn fs_main(@builtin(position) position: vec4f) -> @location(0) vec4f {
                textureStore(img, vec2u(position.xy), vec4f(0.0, 1.0, 0.0, 1.0));
                return vec4f(1.0);
            }
        "#;

        let shader = api.create_shader(None, wgsl, GpuShaderDesc::default()).unwrap();
        let target = api.create_texture(None, [4, 4], GpuTextureDimension::D2, GpuTextureFormat::Rgba8Unorm, 1);
        let storage = api.create_texture(None, [4, 4], GpuTextureDimension::D2, GpuTextureFormat::Rgba8Unorm, 1);

        let pass = GpuRenderPass {
            label: None,
            target: Some(GpuRenderPassTarget {
                view: &target,
                mip_level: 0,
                layer: 0,
                ops: GpuPassOps::Clear([0.0; 4]),
            }),
            bind_groups: &[&[(
                0,
                GpuBinding::Texture {
                    texture: &storage,
                    mip_level: None,
                    layer: None,
                },
            )]],
            ..pass_without_target(&shader)
        };

        assert!(api.draw(&pass, 0..3, 0..1));
        assert_eq!(read_texture_rgba8(&api, &storage, 0), [0, 255, 0, 255].repeat(16));
    }

    #[test]
    fn compute_writes_vertex_and_index_buffers_that_draws_use() {
        let Some(api) = RenderApi::new_headless() else {
            return;
        };

        let compute_wgsl = r#"
            @group(0) @binding(0) var<storage, read_write> colors: array<vec2f>;
            @group(0) @binding(1) var<storage, read_write> indices: array<u32>;

            @compute @workgroup_size(3)
            fn cs_main(@builtin(global_invocation_id) id: vec3u) {
                indices[id.x] = id.x;
                if id.x == 0 {
                    colors[0] = vec2f(1.0, 1.0);
                }
            }
        "#;
        let draw_wgsl = r#"
            struct VertexOutput {
                @builtin(position) position: vec4f,
                @location(0) color: vec2f,
            }

            @vertex
            fn vs_main(@builtin(vertex_index) index: u32, @location(0) color: vec2f) -> VertexOutput {
                let uv = vec2f(f32((index << 1) & 2), f32(index & 2));
                return VertexOutput(vec4f(uv * 2.0 - 1.0, 0.0, 1.0), color);
            }

            @fragment
            fn fs_main(input: VertexOutput) -> @location(0) vec4f {
                return vec4f(input.color, 0.0, 1.0);
            }
        "#;

        let compute = api.create_compute_shader(None, compute_wgsl).unwrap();
        let shader = api.create_shader(None, draw_wgsl, GpuShaderDesc::default()).unwrap();

        let layout = GpuVertexBufferLayout::new(GpuVertexStepMode::Instance, [(0, GpuVertexBufferLayoutEntryTy::Float2)]).unwrap();
        let colors = api.create_vertex_buffer(None, 1, layout);
        let indices = api.create_index_buffer(None, 3);
        let target = api.create_texture(None, [4, 4], GpuTextureDimension::D2, GpuTextureFormat::Rgba8Unorm, 1);

        let bindings: &[&[_]] = &[&[(0, GpuBinding::VertexBuffer(&colors)), (1, GpuBinding::IndexBuffer(&indices))]];
        assert!(api.dispatch(&fill_pass(&compute, bindings)));

        let pass = GpuRenderPass {
            label: None,
            target: Some(GpuRenderPassTarget {
                view: &target,
                mip_level: 0,
                layer: 0,
                ops: GpuPassOps::Clear([0.0; 4]),
            }),
            vertex_buffers: &[&colors],
            ..pass_without_target(&shader)
        };

        assert!(api.draw_indexed(&pass, &indices, 0..3, 0, 0..1));
        assert_eq!(read_texture_rgba8(&api, &target, 0), [255, 255, 0, 255].repeat(16));
    }

    #[test]
    fn dispatch_fails_on_mismatched_bindings() {
        let Some(api) = RenderApi::new_headless() else {
            return;
        };

        let wgsl = r#"
            @group(0) @binding(0) var<uniform> scale: f32;
            @group(0) @binding(1) var<storage, read_write> values: array<f32>;

            @compute @workgroup_size(1)
            fn cs_main() {
                values[0] *= scale;
            }
        "#;

        let shader = api.create_compute_shader(None, wgsl).unwrap();
        let fill = api.create_compute_shader(None, FILL_WGSL).unwrap();

        let layout = GpuVertexBufferLayout::new(GpuVertexStepMode::Vertex, [(0, GpuVertexBufferLayoutEntryTy::Float)]).unwrap();
        let uniform = api.create_uniform_storage_buffer(None, 4);
        let storage = api.create_uniform_storage_buffer(None, 4);
        let vertices = api.create_vertex_buffer(None, 4, layout.clone());
        let empty_vertices = api.create_vertex_buffer(None, 0, layout);
        let half_float = api.create_texture(None, [4, 4], GpuTextureDimension::D2, GpuTextureFormat::Rgba16Float, 1);

        fn dispatch(api: &RenderApi, shader: &GpuComputeShader, bindings: &[&[(usize, GpuBinding)]]) -> bool {
            api.dispatch(&fill_pass(shader, bindings))
        }

        assert!(dispatch(
            &api,
            &shader,
            &[&[(0, GpuBinding::Buffer(&uniform)), (1, GpuBinding::VertexBuffer(&vertices))]]
        ));
        assert!(dispatch(
            &api,
            &shader,
            &[&[(0, GpuBinding::Buffer(&uniform)), (1, GpuBinding::Buffer(&storage))]]
        ));

        // vertex buffers can't be uniforms
        assert!(!dispatch(
            &api,
            &shader,
            &[&[(0, GpuBinding::VertexBuffer(&vertices)), (1, GpuBinding::Buffer(&storage))]]
        ));
        assert!(!dispatch(
            &api,
            &shader,
            &[&[
                (0, GpuBinding::Buffer(&uniform)),
                (1, GpuBinding::VertexBuffer(&empty_vertices))
            ]]
        ));
        assert!(!dispatch(&api, &shader, &[&[(0, GpuBinding::Buffer(&uniform))]]));
        assert!(!dispatch(&api, &shader, &[]));

        let wrong_format: &[&[_]] = &[&[(
            0,
            GpuBinding::Texture {
                texture: &half_float,
                mip_level: None,
                layer: None,
            },
        )]];
        assert!(!dispatch(&api, &fill, wrong_format));
    }

    #[test]
    fn dropping_a_compute_shader_releases_it() {
        let Some(api) = RenderApi::new_headless() else {
            return;
        };

        let shader = api.create_compute_shader(None, FILL_WGSL).unwrap();
        let clone = shader.clone();
        let count = |api: &RenderApi| api.inner().state.lock().unwrap().resources.compute_shaders.len();

        assert_eq!(count(&api), 1);
        drop(shader);
        assert_eq!(count(&api), 1);
        drop(clone);
        assert_eq!(count(&api), 0);
    }

    #[test]
    fn render_and_compute_shaders_share_bind_groups() {
        let Some(api) = RenderApi::new_headless() else {
            return;
        };

        let render_wgsl = r#"
            @group(0) @binding(0) var img: texture_storage_2d<rgba8unorm, write>;

            @vertex
            fn vs_main() -> @builtin(position) vec4f {
                return vec4f(0.0, 0.0, 0.0, 1.0);
            }

            @fragment
            fn fs_main() -> @location(0) vec4f {
                textureStore(img, vec2u(0), vec4f(1.0));
                return vec4f(1.0);
            }
        "#;

        let compute = api.create_compute_shader(None, FILL_WGSL).unwrap();
        let render = api.create_shader(None, render_wgsl, GpuShaderDesc::default()).unwrap();
        let storage = api.create_texture(None, [4, 4], GpuTextureDimension::D2, GpuTextureFormat::Rgba8Unorm, 1);
        let target = api.create_texture(None, [4, 4], GpuTextureDimension::D2, GpuTextureFormat::Rgba8Unorm, 1);
        let bindings: &[&[_]] = &[&[(
            0,
            GpuBinding::Texture {
                texture: &storage,
                mip_level: None,
                layer: None,
            },
        )]];

        assert!(api.dispatch(&fill_pass(&compute, bindings)));

        let pass = GpuRenderPass {
            label: None,
            target: Some(GpuRenderPassTarget {
                view: &target,
                mip_level: 0,
                layer: 0,
                ops: GpuPassOps::Load,
            }),
            bind_groups: bindings,
            ..pass_without_target(&render)
        };
        assert!(api.draw(&pass, 0..3, 0..1));

        let state = api.inner().state.lock().unwrap();
        assert_eq!(state.cache.bind_groups().len(), 1);
        assert_eq!(state.cache.bind_group_layouts().len(), 1);
    }

    fn layer_color(layer: usize) -> [u8; 4] {
        [layer as u8 * 40, 255 - layer as u8 * 40, 7, 255]
    }

    fn create_layered_texture(api: &RenderApi, dimension: GpuTextureDimension, mip_level_count: usize) -> GpuTexture {
        let texture = api.create_texture(None, [2, 2], dimension, GpuTextureFormat::Rgba8Unorm, mip_level_count);

        for layer in 0..texture.layer_count() {
            assert!(api.write_texture(&texture, 0, layer, &layer_color(layer).repeat(4)));
        }

        texture
    }

    const SAMPLE_ARRAY_LAYER_1_WGSL: &str = r#"
        @group(0) @binding(0) var tex: texture_2d_array<f32>;
        @group(0) @binding(1) var samp: sampler;

        @vertex
        fn vs_main(@builtin(vertex_index) index: u32) -> @builtin(position) vec4f {
            let uv = vec2f(f32((index << 1) & 2), f32(index & 2));
            return vec4f(uv * 2.0 - 1.0, 0.0, 1.0);
        }

        @fragment
        fn fs_main() -> @location(0) vec4f {
            return textureSampleLevel(tex, samp, vec2f(0.5), 1, 0.0);
        }
    "#;

    const SAMPLE_CUBE_NEGATIVE_Y_WGSL: &str = r#"
        @group(0) @binding(0) var tex: texture_cube<f32>;
        @group(0) @binding(1) var samp: sampler;

        @vertex
        fn vs_main(@builtin(vertex_index) index: u32) -> @builtin(position) vec4f {
            let uv = vec2f(f32((index << 1) & 2), f32(index & 2));
            return vec4f(uv * 2.0 - 1.0, 0.0, 1.0);
        }

        @fragment
        fn fs_main() -> @location(0) vec4f {
            return textureSampleLevel(tex, samp, vec3f(0.0, -1.0, 0.0), 0.0);
        }
    "#;

    #[test]
    fn creates_array_and_cube_textures() {
        let Some(api) = RenderApi::new_headless() else {
            return;
        };

        let max_layers = api.limits().max_texture_array_layers;
        assert!(max_layers >= 6);

        let array = api.create_texture(
            None,
            [4, 2],
            GpuTextureDimension::D2Array { layers: 3 },
            GpuTextureFormat::Rgba8Unorm,
            2,
        );
        assert_eq!(array.dimension(), GpuTextureDimension::D2Array { layers: 3 });
        assert_eq!(array.layer_count(), 3);
        assert_eq!(array.size(), [4, 2]);

        let cube = api.create_texture(None, [4, 2], GpuTextureDimension::Cube, GpuTextureFormat::Rgba16Float, 1);
        assert_eq!(cube.layer_count(), 6);
        assert_eq!(cube.size(), [4, 4]);

        let empty = api.create_texture(
            None,
            [2, 2],
            GpuTextureDimension::D2Array { layers: 0 },
            GpuTextureFormat::Rgba8Unorm,
            1,
        );
        assert_eq!(empty.dimension(), GpuTextureDimension::D2Array { layers: 1 });

        let huge = api.create_texture(
            None,
            [1, 1],
            GpuTextureDimension::D2Array { layers: max_layers + 1 },
            GpuTextureFormat::Rgba8Unorm,
            1,
        );
        assert_eq!(huge.layer_count(), max_layers);

        assert_eq!(
            api.create_texture(None, [2, 2], GpuTextureDimension::D2, GpuTextureFormat::Rgba8Unorm, 1)
                .layer_count(),
            1
        );
    }

    #[test]
    fn writes_and_reads_back_each_layer() {
        let Some(api) = RenderApi::new_headless() else {
            return;
        };

        let array = create_layered_texture(&api, GpuTextureDimension::D2Array { layers: 3 }, 1);

        for layer in 0..3 {
            assert_eq!(
                api.read_texture(&array, 0, layer).unwrap().to_vec(),
                layer_color(layer).repeat(4)
            );
        }

        assert!(!api.write_texture(&array, 0, 3, &[0; 16]));
        assert!(api.read_texture(&array, 0, 3).is_none());

        let texture = api.create_texture(None, [2, 2], GpuTextureDimension::D2, GpuTextureFormat::Rgba8Unorm, 1);
        assert!(!api.write_texture(&texture, 0, 1, &[0; 16]));
        assert!(api.read_texture(&texture, 0, 1).is_none());
    }

    #[test]
    fn clears_one_layer_only() {
        let Some(api) = RenderApi::new_headless() else {
            return;
        };

        let array = create_layered_texture(&api, GpuTextureDimension::D2Array { layers: 3 }, 2);

        assert!(api.clear_color_texture(None, &array, 0, 1, [1.0, 0.0, 1.0, 1.0]));
        assert!(api.clear_color_texture(None, &array, 1, 2, [0.0, 0.0, 1.0, 1.0]));
        assert!(!api.clear_color_texture(None, &array, 0, 3, [0.0; 4]));

        assert_eq!(api.read_texture(&array, 0, 0).unwrap().to_vec(), layer_color(0).repeat(4));
        assert_eq!(api.read_texture(&array, 0, 1).unwrap().to_vec(), [255, 0, 255, 255].repeat(4));
        assert_eq!(api.read_texture(&array, 0, 2).unwrap().to_vec(), layer_color(2).repeat(4));
        assert_eq!(api.read_texture(&array, 1, 2).unwrap().to_vec(), [0, 0, 255, 255]);
    }

    #[test]
    fn binds_textures_by_view_dimension() {
        let Some(api) = RenderApi::new_headless() else {
            return;
        };

        let sample_2d = api.create_shader(None, SAMPLE_MIP_WGSL, GpuShaderDesc::default()).unwrap();
        let sample_array = api
            .create_shader(None, SAMPLE_ARRAY_LAYER_1_WGSL, GpuShaderDesc::default())
            .unwrap();
        let sample_cube = api
            .create_shader(None, SAMPLE_CUBE_NEGATIVE_Y_WGSL, GpuShaderDesc::default())
            .unwrap();
        let sampler = api.create_sampler(None, GpuFilterMode::Nearest);
        let target = api.create_texture(None, [4, 4], GpuTextureDimension::D2, GpuTextureFormat::Rgba8Unorm, 1);

        let texture = api.create_texture(None, [2, 2], GpuTextureDimension::D2, GpuTextureFormat::Rgba8Unorm, 1);
        let array = create_layered_texture(&api, GpuTextureDimension::D2Array { layers: 3 }, 1);
        let cube = create_layered_texture(&api, GpuTextureDimension::Cube, 1);

        let draw = |shader: &GpuShader, texture: &GpuTexture, layer: Option<usize>| {
            let bindings = [
                (
                    0,
                    GpuBinding::Texture {
                        texture,
                        mip_level: None,
                        layer,
                    },
                ),
                (1, GpuBinding::Sampler(&sampler)),
            ];

            draw_with_bind_groups(&api, shader, &target, &[&bindings])
        };
        let target_pixels = || api.read_texture(&target, 0, 0).unwrap().to_vec();

        assert!(draw(&sample_array, &array, None));
        assert_eq!(target_pixels(), layer_color(1).repeat(16));

        assert!(draw(&sample_2d, &array, Some(2)));
        assert_eq!(target_pixels(), layer_color(2).repeat(16));

        assert!(draw(&sample_cube, &cube, None));
        assert_eq!(target_pixels(), layer_color(3).repeat(16));

        assert!(draw(&sample_2d, &cube, Some(5)));
        assert_eq!(target_pixels(), layer_color(5).repeat(16));

        assert!(draw(&sample_2d, &texture, Some(0)));

        assert!(!draw(&sample_2d, &array, None));
        assert!(!draw(&sample_array, &array, Some(1)));
        assert!(!draw(&sample_array, &texture, None));
        assert!(!draw(&sample_array, &cube, None));
        assert!(!draw(&sample_cube, &array, None));
        assert!(!draw(&sample_2d, &array, Some(3)));
        assert!(!draw(&sample_2d, &texture, Some(1)));
    }

    #[test]
    fn renders_into_a_layer_while_sampling_another() {
        let Some(api) = RenderApi::new_headless() else {
            return;
        };

        let sample_2d = api.create_shader(None, SAMPLE_MIP_WGSL, GpuShaderDesc::default()).unwrap();
        let sampler = api.create_sampler(None, GpuFilterMode::Nearest);
        let array = create_layered_texture(&api, GpuTextureDimension::D2Array { layers: 2 }, 1);

        let draw = |layer: Option<usize>| {
            let bindings = [
                (
                    0,
                    GpuBinding::Texture {
                        texture: &array,
                        mip_level: None,
                        layer,
                    },
                ),
                (1, GpuBinding::Sampler(&sampler)),
            ];
            let bind_groups: [&[(usize, GpuBinding)]; 1] = [&bindings];

            let pass = GpuRenderPass {
                label: None,
                target: Some(GpuRenderPassTarget {
                    view: &array,
                    mip_level: 0,
                    layer: 0,
                    ops: GpuPassOps::Load,
                }),
                bind_groups: &bind_groups,
                ..pass_without_target(&sample_2d)
            };

            api.draw(&pass, 0..3, 0..1)
        };

        assert!(!draw(Some(0)));
        assert!(draw(Some(1)));

        assert_eq!(api.read_texture(&array, 0, 0).unwrap().to_vec(), layer_color(1).repeat(4));
        assert_eq!(api.read_texture(&array, 0, 1).unwrap().to_vec(), layer_color(1).repeat(4));
    }

    #[test]
    fn draws_into_a_cube_face() {
        let Some(api) = RenderApi::new_headless() else {
            return;
        };

        let shader = api.create_shader(None, FULLSCREEN_WGSL, GpuShaderDesc::default()).unwrap();
        let cube = create_layered_texture(&api, GpuTextureDimension::Cube, 1);

        let draw = |layer| {
            let pass = GpuRenderPass {
                label: None,
                target: Some(GpuRenderPassTarget {
                    view: &cube,
                    mip_level: 0,
                    layer,
                    ops: GpuPassOps::Load,
                }),
                ..pass_without_target(&shader)
            };

            api.draw(&pass, 0..3, 0..1)
        };

        assert!(draw(4));
        assert!(!draw(6));

        for layer in 0..6 {
            let expected = match layer {
                4 => [255; 4],
                _ => layer_color(layer),
            };

            assert_eq!(
                api.read_texture(&cube, 0, layer).unwrap().to_vec(),
                expected.repeat(4),
                "{layer}"
            );
        }
    }

    #[test]
    fn storage_writes_a_whole_array_and_a_single_layer() {
        let Some(api) = RenderApi::new_headless() else {
            return;
        };

        let wgsl = r#"
            @group(0) @binding(0) var img: texture_storage_2d_array<rgba8unorm, write>;

            @compute @workgroup_size(4, 4, 1)
            fn cs_main(@builtin(global_invocation_id) id: vec3u) {
                textureStore(img, id.xy, id.z, vec4f(f32(id.z) * 0.2, 0.0, 1.0, 1.0));
            }
        "#;
        let fill_array = api.create_compute_shader(None, wgsl).unwrap();
        let fill_2d = api.create_compute_shader(None, FILL_WGSL).unwrap();

        let array = api.create_texture(
            None,
            [4, 4],
            GpuTextureDimension::D2Array { layers: 3 },
            GpuTextureFormat::Rgba8Unorm,
            1,
        );
        let dispatch = |shader: &GpuComputeShader, layer: Option<usize>, workgroups: [usize; 3]| {
            let bindings: &[&[_]] = &[&[(
                0,
                GpuBinding::Texture {
                    texture: &array,
                    mip_level: None,
                    layer,
                },
            )]];

            api.dispatch(&GpuComputePass {
                workgroups,
                ..fill_pass(shader, bindings)
            })
        };

        assert!(dispatch(&fill_array, None, [1, 1, 3]));
        for layer in 0..3 {
            let red = layer as u8 * 51;
            assert_eq!(
                api.read_texture(&array, 0, layer).unwrap().to_vec(),
                [red, 0, 255, 255].repeat(16),
                "{layer}"
            );
        }

        assert!(dispatch(&fill_2d, Some(1), [1, 1, 1]));
        assert_eq!(
            api.read_texture(&array, 0, 1).unwrap().to_vec(),
            [255, 0, 255, 255].repeat(16)
        );
        assert_eq!(
            api.read_texture(&array, 0, 2).unwrap().to_vec(),
            [102, 0, 255, 255].repeat(16)
        );

        assert!(!dispatch(&fill_2d, None, [1, 1, 1]));
        assert!(!dispatch(&fill_array, Some(0), [1, 1, 1]));
    }

    #[test]
    fn copies_all_layers_and_rejects_dimension_mismatches() {
        let Some(api) = RenderApi::new_headless() else {
            return;
        };

        let src = create_layered_texture(&api, GpuTextureDimension::D2Array { layers: 3 }, 1);
        let dst = api.create_texture(
            None,
            [2, 2],
            GpuTextureDimension::D2Array { layers: 3 },
            GpuTextureFormat::Rgba8Unorm,
            1,
        );

        assert!(api.copy_texture(&src, &dst));
        for layer in 0..3 {
            assert_eq!(
                api.read_texture(&dst, 0, layer).unwrap().to_vec(),
                layer_color(layer).repeat(4)
            );
        }

        let fewer_layers = api.create_texture(
            None,
            [2, 2],
            GpuTextureDimension::D2Array { layers: 2 },
            GpuTextureFormat::Rgba8Unorm,
            1,
        );
        let texture = api.create_texture(None, [2, 2], GpuTextureDimension::D2, GpuTextureFormat::Rgba8Unorm, 1);
        let cube = api.create_texture(None, [2, 2], GpuTextureDimension::Cube, GpuTextureFormat::Rgba8Unorm, 1);

        assert!(!api.copy_texture(&src, &fewer_layers));
        assert!(!api.copy_texture(&src, &texture));
        assert!(!api.copy_texture(&texture, &src));
        assert!(!api.copy_texture(&cube, &src));
    }

    #[test]
    fn clears_and_samples_depth_arrays_and_cubes() {
        let Some(api) = RenderApi::new_headless() else {
            return;
        };

        let wgsl = r#"
            @group(0) @binding(0) var shadow_array: texture_depth_2d_array;
            @group(0) @binding(1) var shadow_cube: texture_depth_cube;
            @group(0) @binding(2) var shadow_sampler: sampler_comparison;

            @vertex
            fn vs_main(@builtin(vertex_index) index: u32) -> @builtin(position) vec4f {
                let uv = vec2f(f32((index << 1) & 2), f32(index & 2));
                return vec4f(uv * 2.0 - 1.0, 0.0, 1.0);
            }

            @fragment
            fn fs_main() -> @location(0) vec4f {
                let a = textureSampleCompareLevel(shadow_array, shadow_sampler, vec2f(0.5), 1, 0.5);
                let b = textureSampleCompareLevel(shadow_cube, shadow_sampler, vec3f(1.0, 0.0, 0.0), 0.5);
                return vec4f(a, b, 0.0, 1.0);
            }
        "#;
        let shader = api.create_shader(None, wgsl, GpuShaderDesc::default()).unwrap();
        let sampler = api.create_comparison_sampler(None, GpuFilterMode::Nearest, GpuCompareFunction::Less);
        let target = api.create_texture(None, [4, 4], GpuTextureDimension::D2, GpuTextureFormat::Rgba8Unorm, 1);

        let depth_array = api.create_texture(
            None,
            [4, 4],
            GpuTextureDimension::D2Array { layers: 2 },
            GpuTextureFormat::Depth32Float,
            1,
        );
        let depth_cube = api.create_texture(None, [4, 4], GpuTextureDimension::Cube, GpuTextureFormat::Depth32Float, 1);

        assert!(api.clear_depth_texture(None, &depth_array, 0, 0, 0.0));
        assert!(api.clear_depth_texture(None, &depth_array, 0, 1, 1.0));
        assert!(!api.clear_depth_texture(None, &depth_array, 0, 2, 1.0));
        assert!(api.clear_depth_texture(None, &depth_cube, 0, 0, 0.0));

        let texture = |texture| GpuBinding::Texture {
            texture,
            mip_level: None,
            layer: None,
        };
        let bindings = [
            (0, texture(&depth_array)),
            (1, texture(&depth_cube)),
            (2, GpuBinding::Sampler(&sampler)),
        ];

        assert!(draw_with_bind_groups(&api, &shader, &target, &[&bindings]));
        assert_eq!(api.read_texture(&target, 0, 0).unwrap().to_vec(), [255, 0, 0, 255].repeat(16));

        let swapped = [
            (0, texture(&depth_cube)),
            (1, texture(&depth_array)),
            (2, GpuBinding::Sampler(&sampler)),
        ];
        assert!(!draw_with_bind_groups(&api, &shader, &target, &[&swapped]));
    }

    #[test]
    fn dropping_a_layered_texture_evicts_bind_groups_of_its_layers() {
        let Some(api) = RenderApi::new_headless() else {
            return;
        };

        let shader = api.create_shader(None, SAMPLE_MIP_WGSL, GpuShaderDesc::default()).unwrap();
        let sampler = api.create_sampler(None, GpuFilterMode::Linear);
        let target = api.create_texture(None, [4, 4], GpuTextureDimension::D2, GpuTextureFormat::Rgba8Unorm, 1);
        let array = api.create_texture(
            None,
            [4, 4],
            GpuTextureDimension::D2Array { layers: 2 },
            GpuTextureFormat::Rgba8Unorm,
            2,
        );

        let bind_group_count = |api: &RenderApi| api.inner().state.lock().unwrap().cache.bind_groups().len();

        for (mip_level, layer) in [(None, 0), (None, 1), (Some(1), 1)] {
            let bindings = [
                (
                    0,
                    GpuBinding::Texture {
                        texture: &array,
                        mip_level,
                        layer: Some(layer),
                    },
                ),
                (1, GpuBinding::Sampler(&sampler)),
            ];

            assert!(draw_with_bind_groups(&api, &shader, &target, &[&bindings]));
        }
        assert_eq!(bind_group_count(&api), 3);

        drop(array);
        assert_eq!(bind_group_count(&api), 0);
    }
}
