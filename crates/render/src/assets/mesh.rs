use aphyn_ecs::Resource;
use aphyn_ffi::{FfiArc, FfiOption, FfiSpinLock, FfiString, FfiVec};
use aphyn_math::{Aabb, Vec3};
use aphyn_reflection::*;
use aphyn_render_core::{
    GpuIndexBuffer, GpuVertexBuffer, GpuVertexBufferLayout, GpuVertexBufferLayoutEntryTy, GpuVertexStepMode, RenderApi,
};
use aphyn_serialization::*;
use aphyn_utils::mem::{AllBitVariationsValid, AllBitsInit};

use crate::MeshArena;

#[repr(C)]
#[derive(Copy, Clone, Default, Debug, Serializable, Reflectable)]
pub struct StandardVertex {
    pub position: [f32; 3],
    pub normal: [f32; 3],
    pub tangent: [f32; 4],
    pub color: [f32; 4],
    pub uv: [f32; 2],
}

unsafe impl AllBitVariationsValid for StandardVertex {}
unsafe impl AllBitsInit for StandardVertex {}

impl StandardVertex {
    pub fn desc() -> GpuVertexBufferLayout {
        GpuVertexBufferLayout::new(
            GpuVertexStepMode::Vertex,
            [
                (0, GpuVertexBufferLayoutEntryTy::Float3),
                (1, GpuVertexBufferLayoutEntryTy::Float3),
                (2, GpuVertexBufferLayoutEntryTy::Float4),
                (3, GpuVertexBufferLayoutEntryTy::Float4),
                (4, GpuVertexBufferLayoutEntryTy::Float2),
            ],
        )
        .unwrap()
    }
}

#[repr(C)]
#[derive(Default, Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serializable, Reflectable)]
pub enum CoordinateSpaceType {
    #[default]
    LeftHandZForward,
    RightHandZBack,
    RightHandZUp,
}

#[repr(C)]
#[derive(Serializable, Reflectable, Clone, Debug, Default)]
pub struct StandardMeshAssetMetadata {
    pub raw_mesh: FfiString,
    pub coordinate_space: CoordinateSpaceType,
    pub has_clockwise_winding: bool,
    pub has_inverted_u: bool,
    pub has_inverted_v: bool,
    pub sub_mesh: FfiString,
}

#[repr(C)]
#[derive(Default, Copy, Clone, Debug, PartialEq, Eq, Serializable, Reflectable)]
pub enum MeshBatchingMode {
    #[default]
    Cpu,
    Gpu,
}

#[repr(C)]
#[derive(Resource, Default, Clone, Copy, Debug)]
pub struct MeshBatchingResource {
    pub mode: MeshBatchingMode,
}

#[repr(C, u8)]
enum MeshStorage {
    Own {
        vertex_buffer: GpuVertexBuffer,
        index_buffer: GpuIndexBuffer,
    },
    Arena {
        page: u32,
        slot: u32,
    },
}

#[repr(C)]
pub struct StandardMesh {
    arena: FfiArc<FfiSpinLock<MeshArena>>,
    storage: MeshStorage,
    vertices: FfiVec<StandardVertex>,
    indices: FfiVec<u32>,
    aabb: Aabb,
    meta: FfiOption<StandardMeshAssetMetadata>,
}

impl StandardMesh {
    pub(crate) fn new(
        core: &RenderApi,
        arena: &FfiArc<FfiSpinLock<MeshArena>>,
        mode: MeshBatchingMode,
        vertices: &[StandardVertex],
        indices: &[u32],
        meta: Option<StandardMeshAssetMetadata>,
    ) -> Self {
        let aabb = Aabb::from_points(vertices.iter().map(|vertex| Vec3::from_array(vertex.position))).unwrap_or_default();
        let label = meta
            .as_ref()
            .map(|meta| meta.raw_mesh.as_str())
            .filter(|label| !label.is_empty());
        let storage = create_storage(core, arena, mode, label, vertices, indices);

        Self {
            arena: arena.clone(),
            storage,
            vertices: vertices.to_vec().into(),
            indices: indices.to_vec().into(),
            aabb,
            meta: meta.into(),
        }
    }

    // rebuilds the GPU storage from the RAM copy; a no-op when the mesh already uses `mode`
    pub(crate) fn set_mode(&mut self, core: &RenderApi, mode: MeshBatchingMode) {
        if self.mode() == mode {
            return;
        }

        let label = self
            .meta
            .as_ref()
            .map(|meta| meta.raw_mesh.as_str())
            .filter(|label| !label.is_empty());
        let storage = create_storage(core, &self.arena, mode, label, &self.vertices, &self.indices);
        let old = std::mem::replace(&mut self.storage, storage);
        free_storage(&self.arena, old);
    }

    pub fn meta(&self) -> Option<&StandardMeshAssetMetadata> {
        self.meta.as_ref()
    }

    pub fn mode(&self) -> MeshBatchingMode {
        match self.storage {
            MeshStorage::Own { .. } => MeshBatchingMode::Cpu,
            MeshStorage::Arena { .. } => MeshBatchingMode::Gpu,
        }
    }

    pub fn own_buffers(&self) -> Option<(&GpuVertexBuffer, &GpuIndexBuffer)> {
        match &self.storage {
            MeshStorage::Own {
                vertex_buffer,
                index_buffer,
            } => Some((vertex_buffer, index_buffer)),
            MeshStorage::Arena { .. } => None,
        }
    }

    // `(page, slot)`
    pub fn arena_location(&self) -> Option<(u32, u32)> {
        match self.storage {
            MeshStorage::Own { .. } => None,
            MeshStorage::Arena { page, slot } => Some((page, slot)),
        }
    }

    pub fn vertices(&self) -> &[StandardVertex] {
        &self.vertices
    }

    pub fn indices(&self) -> &[u32] {
        &self.indices
    }

    pub fn vertex_count(&self) -> usize {
        self.vertices.len() as usize
    }

    pub fn indices_count(&self) -> usize {
        self.indices.len() as usize
    }

    pub fn aabb(&self) -> Aabb {
        self.aabb
    }
}

impl Drop for StandardMesh {
    fn drop(&mut self) {
        if let MeshStorage::Arena { page, slot } = self.storage {
            self.arena.lock().free(page, slot);
        }
    }
}

fn create_storage(
    core: &RenderApi,
    arena: &FfiArc<FfiSpinLock<MeshArena>>,
    mode: MeshBatchingMode,
    label: Option<&str>,
    vertices: &[StandardVertex],
    indices: &[u32],
) -> MeshStorage {
    match mode {
        MeshBatchingMode::Cpu => {
            let vertex_buffer = core.create_vertex_buffer(label, vertices.len(), StandardVertex::desc());
            crate::write_buffer_bytes(core, &vertex_buffer, 0, aphyn_utils::mem::as_bytes_slice(vertices));

            let index_buffer = core.create_index_buffer(label, indices.len());
            crate::write_buffer_bytes(core, &index_buffer, 0, aphyn_utils::mem::as_bytes_slice(indices));

            MeshStorage::Own {
                vertex_buffer,
                index_buffer,
            }
        }
        MeshBatchingMode::Gpu => {
            let (page, slot) = arena.lock().allocate(core, vertices, indices);
            MeshStorage::Arena { page, slot }
        }
    }
}

fn free_storage(arena: &FfiArc<FfiSpinLock<MeshArena>>, storage: MeshStorage) {
    if let MeshStorage::Arena { page, slot } = storage {
        arena.lock().free(page, slot);
    }
}
