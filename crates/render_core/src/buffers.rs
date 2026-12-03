use std::{
    hash::{Hash, Hasher},
    marker::PhantomData,
    ops::{Bound, RangeBounds},
    ptr::NonNull,
};

use aphyn_ffi::FfiVec;
use aphyn_utils::index_version_collection::VersionIndex;
use wgpu::{VertexAttribute, VertexFormat, VertexStepMode};

use crate::render_api::{GpuResourceId, ResourceKey, SharedResourceGuard};

#[repr(C)]
#[derive(Clone)]
pub struct GpuVertexBuffer {
    pub(crate) id: VersionIndex,
    pub(crate) layout: GpuVertexBufferLayout,
    pub(crate) len: usize,
    pub(crate) _guard: SharedResourceGuard,
}

impl GpuVertexBuffer {
    pub fn id(&self) -> GpuResourceId {
        GpuResourceId(ResourceKey::Buffer(self.id))
    }

    pub fn layout(&self) -> &GpuVertexBufferLayout {
        &self.layout
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn size(&self) -> usize {
        self.len * self.layout.total_size
    }
}

#[derive(Clone, Copy)]
pub enum GpuBufferRef<'a> {
    Vertex(&'a GpuVertexBuffer),
    Index(&'a GpuIndexBuffer),
    UniformStorage(&'a GpuUniformStorageBuffer),
    Indirect(&'a GpuIndirectBuffer),
    IndexedIndirect(&'a GpuIndexedIndirectBuffer),
    DispatchIndirect(&'a GpuDispatchIndirectBuffer),
}

impl GpuBufferRef<'_> {
    pub fn size(&self) -> usize {
        match self {
            Self::Vertex(buffer) => buffer.size(),
            Self::Index(buffer) => buffer.size(),
            Self::UniformStorage(buffer) => buffer.size(),
            Self::Indirect(buffer) => buffer.size(),
            Self::IndexedIndirect(buffer) => buffer.size(),
            Self::DispatchIndirect(buffer) => buffer.size(),
        }
    }

    pub(crate) fn to_ffi(self) -> FfiBufferRef {
        let id = match self {
            Self::Vertex(buffer) => buffer.id,
            Self::Index(buffer) => buffer.id,
            Self::UniformStorage(buffer) => buffer.id,
            Self::Indirect(buffer) => buffer.id,
            Self::IndexedIndirect(buffer) => buffer.id,
            Self::DispatchIndirect(buffer) => buffer.id,
        };

        FfiBufferRef { id, size: self.size() }
    }
}

impl<'a> From<&'a GpuIndirectBuffer> for GpuBufferRef<'a> {
    fn from(buffer: &'a GpuIndirectBuffer) -> Self {
        Self::Indirect(buffer)
    }
}

impl<'a> From<&'a GpuIndexedIndirectBuffer> for GpuBufferRef<'a> {
    fn from(buffer: &'a GpuIndexedIndirectBuffer) -> Self {
        Self::IndexedIndirect(buffer)
    }
}

impl<'a> From<&'a GpuDispatchIndirectBuffer> for GpuBufferRef<'a> {
    fn from(buffer: &'a GpuDispatchIndirectBuffer) -> Self {
        Self::DispatchIndirect(buffer)
    }
}

impl<'a> From<&'a GpuVertexBuffer> for GpuBufferRef<'a> {
    fn from(buffer: &'a GpuVertexBuffer) -> Self {
        Self::Vertex(buffer)
    }
}

impl<'a> From<&'a GpuIndexBuffer> for GpuBufferRef<'a> {
    fn from(buffer: &'a GpuIndexBuffer) -> Self {
        Self::Index(buffer)
    }
}

impl<'a> From<&'a GpuUniformStorageBuffer> for GpuBufferRef<'a> {
    fn from(buffer: &'a GpuUniformStorageBuffer) -> Self {
        Self::UniformStorage(buffer)
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct FfiBufferRef {
    pub(crate) id: VersionIndex,
    pub(crate) size: usize,
}

#[repr(C)]
#[derive(Clone)]
pub struct GpuUniformStorageBuffer {
    pub(crate) id: VersionIndex,
    pub(crate) size: usize,
    pub(crate) _guard: SharedResourceGuard,
}

impl GpuUniformStorageBuffer {
    pub fn id(&self) -> GpuResourceId {
        GpuResourceId(ResourceKey::Buffer(self.id))
    }

    pub fn size(&self) -> usize {
        self.size
    }
}

#[repr(C)]
#[derive(Clone)]
pub struct GpuIndexBuffer {
    pub(crate) id: VersionIndex,
    pub(crate) len: usize,
    pub(crate) _guard: SharedResourceGuard,
}

impl GpuIndexBuffer {
    pub fn id(&self) -> GpuResourceId {
        GpuResourceId(ResourceKey::Buffer(self.id))
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn size(&self) -> usize {
        self.len * size_of::<u32>()
    }
}

// first_instance must be 0: `Features::INDIRECT_FIRST_INSTANCE` is not requested
#[repr(C)]
#[derive(Debug, Copy, Clone, Default, PartialEq, Eq, Hash)]
pub struct GpuDrawIndirectArgs {
    pub vertex_count: u32,
    pub instance_count: u32,
    pub first_vertex: u32,
    pub first_instance: u32,
}

impl GpuDrawIndirectArgs {
    pub const SIZE: usize = 16;

    pub(crate) fn write_to(&self, writer: &mut GpuBufferWriter, offset: usize) {
        let fields = [self.vertex_count, self.instance_count, self.first_vertex, self.first_instance];
        for (i, field) in fields.iter().enumerate() {
            writer.write_at(offset + i * 4, &field.to_le_bytes());
        }
    }

    pub(crate) fn from_bytes(bytes: &[u8]) -> Self {
        let field = |i: usize| u32::from_le_bytes(bytes[i * 4..i * 4 + 4].try_into().unwrap());

        Self {
            vertex_count: field(0),
            instance_count: field(1),
            first_vertex: field(2),
            first_instance: field(3),
        }
    }
}

// first_instance must be 0: `Features::INDIRECT_FIRST_INSTANCE` is not requested
#[repr(C)]
#[derive(Debug, Copy, Clone, Default, PartialEq, Eq, Hash)]
pub struct GpuDrawIndexedIndirectArgs {
    pub index_count: u32,
    pub instance_count: u32,
    pub first_index: u32,
    pub base_vertex: i32,
    pub first_instance: u32,
}

impl GpuDrawIndexedIndirectArgs {
    pub const SIZE: usize = 20;

    pub(crate) fn write_to(&self, writer: &mut GpuBufferWriter, offset: usize) {
        let fields = [
            self.index_count.to_le_bytes(),
            self.instance_count.to_le_bytes(),
            self.first_index.to_le_bytes(),
            self.base_vertex.to_le_bytes(),
            self.first_instance.to_le_bytes(),
        ];
        for (i, field) in fields.iter().enumerate() {
            writer.write_at(offset + i * 4, field);
        }
    }

    pub(crate) fn from_bytes(bytes: &[u8]) -> Self {
        let field = |i: usize| -> [u8; 4] { bytes[i * 4..i * 4 + 4].try_into().unwrap() };

        Self {
            index_count: u32::from_le_bytes(field(0)),
            instance_count: u32::from_le_bytes(field(1)),
            first_index: u32::from_le_bytes(field(2)),
            base_vertex: i32::from_le_bytes(field(3)),
            first_instance: u32::from_le_bytes(field(4)),
        }
    }
}

#[repr(C)]
#[derive(Clone)]
pub struct GpuIndirectBuffer {
    pub(crate) id: VersionIndex,
    pub(crate) len: usize,
    pub(crate) _guard: SharedResourceGuard,
}

impl GpuIndirectBuffer {
    pub fn id(&self) -> GpuResourceId {
        GpuResourceId(ResourceKey::Buffer(self.id))
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn size(&self) -> usize {
        self.len * GpuDrawIndirectArgs::SIZE
    }
}

#[repr(C)]
#[derive(Clone)]
pub struct GpuIndexedIndirectBuffer {
    pub(crate) id: VersionIndex,
    pub(crate) len: usize,
    pub(crate) _guard: SharedResourceGuard,
}

impl GpuIndexedIndirectBuffer {
    pub fn id(&self) -> GpuResourceId {
        GpuResourceId(ResourceKey::Buffer(self.id))
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn size(&self) -> usize {
        self.len * GpuDrawIndexedIndirectArgs::SIZE
    }
}

#[repr(C)]
#[derive(Debug, Copy, Clone, Default, PartialEq, Eq, Hash)]
pub struct GpuDispatchIndirectArgs {
    pub x: u32,
    pub y: u32,
    pub z: u32,
}

impl GpuDispatchIndirectArgs {
    pub const SIZE: usize = 12;

    pub(crate) fn write_to(&self, writer: &mut GpuBufferWriter, offset: usize) {
        for (i, field) in [self.x, self.y, self.z].iter().enumerate() {
            writer.write_at(offset + i * 4, &field.to_le_bytes());
        }
    }

    pub(crate) fn from_bytes(bytes: &[u8]) -> Self {
        let field = |i: usize| u32::from_le_bytes(bytes[i * 4..i * 4 + 4].try_into().unwrap());

        Self {
            x: field(0),
            y: field(1),
            z: field(2),
        }
    }
}

#[repr(C)]
#[derive(Clone)]
pub struct GpuDispatchIndirectBuffer {
    pub(crate) id: VersionIndex,
    pub(crate) len: usize,
    pub(crate) _guard: SharedResourceGuard,
}

impl GpuDispatchIndirectBuffer {
    pub fn id(&self) -> GpuResourceId {
        GpuResourceId(ResourceKey::Buffer(self.id))
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn size(&self) -> usize {
        self.len * GpuDispatchIndirectArgs::SIZE
    }
}

#[repr(C)]
#[derive(Debug, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum GpuVertexBufferLayoutEntryTy {
    Float,
    Float2,
    Float3,
    Float4,
    UInt,
    UInt2,
    UInt3,
    UInt4,
    Int,
    Int2,
    Int3,
    Int4,
}

impl GpuVertexBufferLayoutEntryTy {
    pub fn gpu_size(&self) -> usize {
        self.wgpu_format().size() as usize
    }

    pub fn gpu_align(&self) -> usize {
        4
    }

    pub(crate) fn wgpu_format(&self) -> VertexFormat {
        // todo: more variants
        match self {
            GpuVertexBufferLayoutEntryTy::Float => VertexFormat::Float32,
            GpuVertexBufferLayoutEntryTy::Float2 => VertexFormat::Float32x2,
            GpuVertexBufferLayoutEntryTy::Float3 => VertexFormat::Float32x3,
            GpuVertexBufferLayoutEntryTy::Float4 => VertexFormat::Float32x4,
            GpuVertexBufferLayoutEntryTy::UInt => VertexFormat::Uint32,
            GpuVertexBufferLayoutEntryTy::UInt2 => VertexFormat::Uint32x2,
            GpuVertexBufferLayoutEntryTy::UInt3 => VertexFormat::Uint32x3,
            GpuVertexBufferLayoutEntryTy::UInt4 => VertexFormat::Uint32x4,
            GpuVertexBufferLayoutEntryTy::Int => VertexFormat::Sint32,
            GpuVertexBufferLayoutEntryTy::Int2 => VertexFormat::Sint32x2,
            GpuVertexBufferLayoutEntryTy::Int3 => VertexFormat::Sint32x3,
            GpuVertexBufferLayoutEntryTy::Int4 => VertexFormat::Sint32x4,
        }
    }
}

#[repr(C)]
#[derive(Debug, Copy, Clone, PartialEq, Eq, Hash)]
pub enum GpuVertexStepMode {
    Vertex,
    Instance,
}

#[repr(C)]
#[derive(Debug, Copy, Clone, PartialEq, Eq, Hash)]
pub struct GpuVertexBufferLayoutEntry {
    pub offset: usize,
    pub location: usize,
    pub ty: GpuVertexBufferLayoutEntryTy,
}

#[repr(C)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GpuVertexBufferLayout {
    entries: FfiVec<GpuVertexBufferLayoutEntry>,
    step_mode: GpuVertexStepMode,
    total_size: usize,
    total_align: usize,
}

impl Hash for GpuVertexBufferLayout {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.entries().hash(state);
        self.step_mode.hash(state);
        self.total_size.hash(state);
        self.total_align.hash(state);
    }
}

impl GpuVertexBufferLayout {
    pub fn new(
        step_mode: GpuVertexStepMode,
        layout: impl IntoIterator<Item = (usize, GpuVertexBufferLayoutEntryTy)>,
    ) -> Option<Self> {
        let mut offset = 0_usize;
        let mut max_align = 1;
        let mut entries = FfiVec::<GpuVertexBufferLayoutEntry>::new();

        for (entry_location, entry_ty) in layout {
            if entries.iter().any(|e| e.location == entry_location) {
                return None;
            }

            let align = entry_ty.gpu_align();
            offset = offset.next_multiple_of(align);
            max_align = max_align.max(align);

            entries.push(GpuVertexBufferLayoutEntry {
                offset,
                ty: entry_ty,
                location: entry_location,
            });

            offset += entry_ty.gpu_size();
        }

        Some(Self {
            entries,
            step_mode,
            total_size: offset.next_multiple_of(max_align),
            total_align: max_align,
        })
    }

    pub fn entries(&self) -> &[GpuVertexBufferLayoutEntry] {
        &self.entries
    }

    pub fn step_mode(&self) -> GpuVertexStepMode {
        self.step_mode
    }

    pub fn total_size(&self) -> usize {
        self.total_size
    }

    pub fn total_align(&self) -> usize {
        self.total_align
    }

    pub(crate) fn to_wgpu_attributes(&self) -> Vec<VertexAttribute> {
        self.entries
            .iter()
            .map(|e| VertexAttribute {
                format: e.ty.wgpu_format(),
                offset: e.offset as u64,
                shader_location: e.location as u32,
            })
            .collect()
    }

    pub(crate) fn desc<'a>(&self, attributes: &'a [VertexAttribute]) -> wgpu::VertexBufferLayout<'a> {
        wgpu::VertexBufferLayout {
            array_stride: self.total_size as u64,
            step_mode: match self.step_mode {
                GpuVertexStepMode::Vertex => VertexStepMode::Vertex,
                GpuVertexStepMode::Instance => VertexStepMode::Instance,
            },
            attributes,
        }
    }
}

#[repr(C)]
pub struct GpuBufferWriter<'a> {
    ptr: NonNull<u8>,
    len: usize,
    _phantom: PhantomData<&'a mut [u8]>,
}

unsafe impl Send for GpuBufferWriter<'_> {}

impl<'a> GpuBufferWriter<'a> {
    // safety: `ptr` must be valid for writes of `len` bytes for `'a` and not accessed elsewhere meanwhile
    pub(crate) unsafe fn from_raw(ptr: NonNull<u8>, len: usize) -> Self {
        Self {
            ptr,
            len,
            _phantom: PhantomData,
        }
    }

    pub fn from_mut(bytes: &'a mut [u8]) -> Self {
        let len = bytes.len();
        unsafe { Self::from_raw(NonNull::from(bytes).cast(), len) }
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub fn copy_from_slice(&mut self, src: &[u8]) {
        assert_eq!(src.len(), self.len, "source slice length does not match the writer length");

        self.write_at(0, src);
    }

    pub fn write_at(&mut self, offset: usize, src: &[u8]) {
        assert!(
            offset.checked_add(src.len()).is_some_and(|end| end <= self.len),
            "write of {} bytes at {offset} is out of bounds of {} bytes",
            src.len(),
            self.len
        );

        unsafe { std::ptr::copy_nonoverlapping(src.as_ptr(), self.ptr.as_ptr().add(offset), src.len()) };
    }

    pub fn fill(&mut self, value: u8) {
        unsafe { std::ptr::write_bytes(self.ptr.as_ptr(), value, self.len) };
    }

    pub fn slice(&mut self, range: impl RangeBounds<usize>) -> GpuBufferWriter<'_> {
        let start = match range.start_bound() {
            Bound::Included(&start) => start,
            Bound::Excluded(&start) => start.checked_add(1).expect("range start overflows"),
            Bound::Unbounded => 0,
        };
        let end = match range.end_bound() {
            Bound::Included(&end) => end.checked_add(1).expect("range end overflows"),
            Bound::Excluded(&end) => end,
            Bound::Unbounded => self.len,
        };
        assert!(
            start <= end && end <= self.len,
            "range {start}..{end} is out of bounds of {} bytes",
            self.len
        );

        unsafe { GpuBufferWriter::from_raw(self.ptr.add(start), end - start) }
    }

    pub fn chunks_exact(&mut self, chunk_size: usize) -> impl Iterator<Item = GpuBufferWriter<'_>> {
        assert!(chunk_size != 0, "chunk size must be non-zero");

        let ptr = self.ptr;
        // chunks are disjoint, so they may live at the same time
        (0..self.len / chunk_size).map(move |i| unsafe { GpuBufferWriter::from_raw(ptr.add(i * chunk_size), chunk_size) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vertex_layout_is_tightly_packed_and_rejects_duplicate_locations() {
        let layout = GpuVertexBufferLayout::new(
            GpuVertexStepMode::Instance,
            [
                (0, GpuVertexBufferLayoutEntryTy::Float3),
                (1, GpuVertexBufferLayoutEntryTy::UInt),
            ],
        )
        .unwrap();

        assert_eq!(layout.entries()[1].offset, 12);
        assert_eq!(layout.total_size(), 16);
        assert!(GpuVertexBufferLayout::new(GpuVertexStepMode::Vertex, [(0, GpuVertexBufferLayoutEntryTy::Float); 2]).is_none());
    }
}
