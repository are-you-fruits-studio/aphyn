use aphyn_ecs::Resource;
use aphyn_ffi::{FfiArc, FfiOption, FfiSpinLock, FfiString, FfiVec};
use aphyn_math::{Aabb, Mat4x3, Vec3};
use aphyn_reflection::*;
use aphyn_render_core::{
    GpuIndexBuffer, GpuUniformStorageBuffer, GpuVertexBuffer, GpuVertexBufferLayout, GpuVertexBufferLayoutEntryTy,
    GpuVertexStepMode, RenderApi,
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
#[derive(Copy, Clone, Default, Debug, PartialEq)]
pub struct StandardSkinVertex {
    pub joints: [u32; 4],
    pub weights: [f32; 4],
}

unsafe impl AllBitVariationsValid for StandardSkinVertex {}
unsafe impl AllBitsInit for StandardSkinVertex {}

impl StandardSkinVertex {
    // weights of out-of-range joints are dropped and the rest sum to 1; no weight left binds the vertex to joint 0
    pub fn sanitized(self, joint_count: usize) -> Self {
        let mut weights = self.weights;
        for (weight, joint) in weights.iter_mut().zip(self.joints) {
            if joint as usize >= joint_count || !weight.is_finite() || *weight < 0.0 {
                *weight = 0.0;
            }
        }

        let sum = weights.iter().sum::<f32>();
        if sum <= 0.0 {
            return Self {
                joints: [0; 4],
                weights: [1.0, 0.0, 0.0, 0.0],
            };
        }

        Self {
            joints: self
                .joints
                .map(|joint| if (joint as usize) < joint_count { joint } else { 0 }),
            weights: weights.map(|weight| weight / sum),
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct StandardMeshSkinData {
    pub vertices: Vec<StandardSkinVertex>,
    pub inverse_bind_matrices: Vec<Mat4x3<f32>>,
    pub joint_names: Vec<FfiString>,
}

#[repr(C)]
pub struct StandardMeshSkin {
    vertices: FfiVec<StandardSkinVertex>,
    inverse_bind_matrices: FfiVec<Mat4x3<f32>>,
    joint_names: FfiVec<FfiString>,
    joint_bounds: FfiVec<FfiOption<Aabb>>,
    buffer: GpuUniformStorageBuffer,
}

impl StandardMeshSkin {
    fn new(core: &RenderApi, label: Option<&str>, vertices: &[StandardVertex], skin: StandardMeshSkinData) -> Option<Self> {
        let joint_count = skin.joint_names.len().max(skin.inverse_bind_matrices.len());

        if vertices.is_empty() || joint_count == 0 {
            return None;
        }
        if skin.vertices.len() != vertices.len() {
            eprintln!(
                "skin of mesh {label:?} dropped: {} skin vertices for {} vertices",
                skin.vertices.len(),
                vertices.len()
            );
            return None;
        }

        let skin_vertices = skin
            .vertices
            .iter()
            .map(|vertex| vertex.sanitized(joint_count))
            .collect::<Vec<_>>();

        let mut inverse_bind_matrices = skin.inverse_bind_matrices;
        inverse_bind_matrices.resize(joint_count, Mat4x3::IDENTITY);
        let mut joint_names = skin.joint_names;
        joint_names.resize(joint_count, FfiString::default());

        let buffer = core.create_uniform_storage_buffer(label, skin_vertices.len() * size_of::<StandardSkinVertex>());
        crate::write_buffer_bytes(core, &buffer, 0, aphyn_utils::mem::as_bytes_slice(&skin_vertices));

        Some(Self {
            joint_bounds: joint_bounds(vertices, &skin_vertices, joint_count).into(),
            vertices: skin_vertices.into(),
            inverse_bind_matrices: inverse_bind_matrices.into(),
            joint_names: joint_names.into(),
            buffer,
        })
    }

    pub fn joint_count(&self) -> usize {
        self.inverse_bind_matrices.len() as usize
    }

    pub fn vertices(&self) -> &[StandardSkinVertex] {
        &self.vertices
    }

    pub fn inverse_bind_matrices(&self) -> &[Mat4x3<f32>] {
        &self.inverse_bind_matrices
    }

    pub fn joint_names(&self) -> &[FfiString] {
        &self.joint_names
    }

    // per joint, the mesh-space bounds of the vertices it influences; `None` for a joint without vertices
    pub fn joint_bounds(&self) -> &[FfiOption<Aabb>] {
        &self.joint_bounds
    }

    pub(crate) fn buffer(&self) -> &GpuUniformStorageBuffer {
        &self.buffer
    }
}

fn joint_bounds(vertices: &[StandardVertex], skin_vertices: &[StandardSkinVertex], joint_count: usize) -> Vec<FfiOption<Aabb>> {
    let mut bounds = vec![FfiOption::<Aabb>::None; joint_count];

    for (vertex, skin) in vertices.iter().zip(skin_vertices) {
        let point = Vec3::from_array(vertex.position);
        let point = Aabb::new(point, point);

        for (joint, weight) in skin.joints.into_iter().zip(skin.weights) {
            if weight > 0.0 {
                let joint_bounds = &mut bounds[joint as usize];
                *joint_bounds = FfiOption::Some(match joint_bounds.as_ref() {
                    Some(existing) => existing.union(&point),
                    None => point,
                });
            }
        }
    }

    bounds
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
    skin: FfiOption<StandardMeshSkin>,
    meta: FfiOption<StandardMeshAssetMetadata>,
}

impl StandardMesh {
    pub(crate) fn new(
        core: &RenderApi,
        arena: &FfiArc<FfiSpinLock<MeshArena>>,
        mode: MeshBatchingMode,
        vertices: &[StandardVertex],
        indices: &[u32],
        skin: Option<StandardMeshSkinData>,
        meta: Option<StandardMeshAssetMetadata>,
    ) -> Self {
        let aabb = vertices_aabb(vertices);
        let label = meta
            .as_ref()
            .map(|meta| meta.raw_mesh.as_str())
            .filter(|label| !label.is_empty());
        let storage = create_storage(core, arena, mode, label, vertices, indices);
        let skin = skin.and_then(|skin| StandardMeshSkin::new(core, label, vertices, skin));

        Self {
            arena: arena.clone(),
            storage,
            vertices: vertices.to_vec().into(),
            indices: indices.to_vec().into(),
            aabb,
            skin: skin.into(),
            meta: meta.into(),
        }
    }

    pub fn skin(&self) -> Option<&StandardMeshSkin> {
        self.skin.as_ref()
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

    // rejects (and keeps the mesh as is) a changed vertex or index count and an index out of the vertex range
    pub(crate) fn update(&mut self, core: &RenderApi, vertices: &[StandardVertex], indices: Option<&[u32]>) -> bool {
        if vertices.len() != self.vertices.len() as usize {
            return false;
        }
        if let Some(indices) = indices {
            let vertex_count = vertices.len();
            if indices.len() != self.indices.len() as usize || indices.iter().any(|&index| index as usize >= vertex_count) {
                return false;
            }
        }

        match &self.storage {
            MeshStorage::Own {
                vertex_buffer,
                index_buffer,
            } => {
                crate::write_buffer_bytes(core, vertex_buffer, 0, aphyn_utils::mem::as_bytes_slice(vertices));
                if let Some(indices) = indices {
                    crate::write_buffer_bytes(core, index_buffer, 0, aphyn_utils::mem::as_bytes_slice(indices));
                }
            }
            &MeshStorage::Arena { page, slot } => self.arena.lock().write(core, page, slot, vertices, indices),
        }

        self.vertices.as_mut_slice().copy_from_slice(vertices);
        if let Some(indices) = indices {
            self.indices.as_mut_slice().copy_from_slice(indices);
        }
        self.aabb = vertices_aabb(vertices);
        if let Some(skin) = self.skin.as_mut() {
            skin.joint_bounds = joint_bounds(vertices, &skin.vertices, skin.joint_count()).into();
        }

        true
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

fn vertices_aabb(vertices: &[StandardVertex]) -> Aabb {
    Aabb::from_points(vertices.iter().map(|vertex| Vec3::from_array(vertex.position))).unwrap_or_default()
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

#[cfg(test)]
mod tests {
    use aphyn_ffi::FfiOption;
    use aphyn_math::{Aabb, Vec3};

    use super::*;

    #[test]
    fn skin_vertex_is_sanitized() {
        let vertex = StandardSkinVertex {
            joints: [0, 1, 7, 2],
            weights: [1.0, 2.0, 5.0, 1.0],
        };
        let sanitized = vertex.sanitized(3);
        assert_eq!(sanitized.joints, [0, 1, 0, 2]);
        assert_eq!(sanitized.weights, [0.25, 0.5, 0.0, 0.25]);

        let unweighted = StandardSkinVertex {
            joints: [2, 2, 2, 2],
            weights: [0.0; 4],
        };
        assert_eq!(unweighted.sanitized(3).joints, [0; 4]);
        assert_eq!(unweighted.sanitized(3).weights, [1.0, 0.0, 0.0, 0.0]);
    }

    #[test]
    fn joint_bounds_cover_influenced_vertices() {
        let vertex = |x: f32| StandardVertex {
            position: [x, 0.0, 0.0],
            ..Default::default()
        };
        let skin = |joints: [u32; 4], weights: [f32; 4]| StandardSkinVertex { joints, weights };

        let bounds = joint_bounds(
            &[vertex(0.0), vertex(1.0), vertex(2.0)],
            &[
                skin([0, 0, 0, 0], [1.0, 0.0, 0.0, 0.0]),
                skin([0, 1, 0, 0], [0.5, 0.5, 0.0, 0.0]),
                skin([1, 0, 0, 0], [1.0, 0.0, 0.0, 0.0]),
            ],
            3,
        );

        let x_range = |min: f32, max: f32| FfiOption::Some(Aabb::new(Vec3::new(min, 0.0, 0.0), Vec3::new(max, 0.0, 0.0)));
        assert_eq!(bounds, [x_range(0.0, 1.0), x_range(1.0, 2.0), FfiOption::None]);
    }

    fn vertex_at(x: f32) -> StandardVertex {
        StandardVertex {
            position: [x, 0.0, 0.0],
            ..Default::default()
        }
    }

    fn assert_data(mesh: &StandardMesh, xs: [f32; 3], indices: [u32; 3]) {
        let positions = mesh.vertices().iter().map(|vertex| vertex.position[0]).collect::<Vec<_>>();
        assert_eq!(positions, xs);
        assert_eq!(mesh.indices(), indices);
        let (min, max) = (
            xs.into_iter().fold(f32::MAX, f32::min),
            xs.into_iter().fold(f32::MIN, f32::max),
        );
        assert_eq!(mesh.aabb(), Aabb::new(Vec3::new(min, 0.0, 0.0), Vec3::new(max, 0.0, 0.0)));
    }

    #[test]
    fn update_overwrites_data_in_place_and_rejects_mismatches() {
        let Some(core) = RenderApi::new_headless() else {
            return;
        };
        let arena = FfiArc::new(FfiSpinLock::new(MeshArena::new(&core)));

        for mode in [MeshBatchingMode::Cpu, MeshBatchingMode::Gpu] {
            let mut mesh = StandardMesh::new(&core, &arena, mode, &[0.0, 1.0, 2.0].map(vertex_at), &[0, 1, 2], None, None);
            let location = mesh.arena_location();

            assert!(mesh.update(&core, &[3.0, 5.0, 4.0].map(vertex_at), None));
            assert_data(&mesh, [3.0, 5.0, 4.0], [0, 1, 2]);

            assert!(mesh.update(&core, &[-1.0, 0.0, 1.0].map(vertex_at), Some(&[2, 1, 0])));
            assert_data(&mesh, [-1.0, 0.0, 1.0], [2, 1, 0]);
            assert_eq!(mesh.arena_location(), location, "the storage is kept");
            assert_eq!(mesh.mode(), mode);

            assert!(!mesh.update(&core, &[7.0, 8.0].map(vertex_at), None), "vertex count changed");
            assert!(
                !mesh.update(&core, &[7.0, 8.0, 9.0].map(vertex_at), Some(&[0, 1])),
                "index count changed"
            );
            assert!(
                !mesh.update(&core, &[7.0, 8.0, 9.0].map(vertex_at), Some(&[0, 1, 3])),
                "index out of range"
            );
            assert_data(&mesh, [-1.0, 0.0, 1.0], [2, 1, 0]);
        }
    }

    #[test]
    fn update_refreshes_joint_bounds() {
        let Some(core) = RenderApi::new_headless() else {
            return;
        };
        let arena = FfiArc::new(FfiSpinLock::new(MeshArena::new(&core)));
        let skin = |joint: u32| StandardSkinVertex {
            joints: [joint, 0, 0, 0],
            weights: [1.0, 0.0, 0.0, 0.0],
        };
        let skin = StandardMeshSkinData {
            vertices: vec![skin(0), skin(0), skin(1)],
            inverse_bind_matrices: vec![Mat4x3::IDENTITY; 2],
            joint_names: Vec::new(),
        };
        let mut mesh = StandardMesh::new(
            &core,
            &arena,
            MeshBatchingMode::Cpu,
            &[0.0, 1.0, 2.0].map(vertex_at),
            &[0, 1, 2],
            Some(skin),
            None,
        );

        assert!(mesh.update(&core, &[4.0, 6.0, 9.0].map(vertex_at), None));
        let x_range = |min: f32, max: f32| FfiOption::Some(Aabb::new(Vec3::new(min, 0.0, 0.0), Vec3::new(max, 0.0, 0.0)));
        assert_eq!(mesh.skin().unwrap().joint_bounds(), [x_range(4.0, 6.0), x_range(9.0, 9.0)]);
    }
}
