use aphyn_math::Mat4x3;
use aphyn_render_core::{GpuUniformStorageBuffer, GpuVertexBuffer, RenderApi};

use crate::{StandardMesh, StandardVertex, write_buffer_elements_with};

// `mesh_skinning.wgsl`: one 16-byte header, then 3 rows of 16 bytes per joint
const SKINNING_HEADER_WORDS: usize = 1;
const SKINNING_JOINT_WORDS: usize = 3;

#[repr(C)]
pub struct SkinnedVertices {
    data: GpuUniformStorageBuffer,
    vertices: GpuVertexBuffer,
    vertex_count: u32,
    joint_count: u32,
}

impl SkinnedVertices {
    pub(crate) fn new(core: &RenderApi, mesh: &StandardMesh) -> Option<Self> {
        let skin = mesh.skin()?;
        let (vertex_count, joint_count) = (mesh.vertex_count(), skin.joint_count());

        let data_size = (SKINNING_HEADER_WORDS + joint_count * SKINNING_JOINT_WORDS) * size_of::<[u32; 4]>();
        Some(Self {
            data: core.create_uniform_storage_buffer(Some("skinning data"), data_size),
            vertices: core.create_vertex_buffer(Some("skinned vertices"), vertex_count, StandardVertex::desc()),
            vertex_count: vertex_count as u32,
            joint_count: joint_count as u32,
        })
    }

    // whether this was created for a mesh of `mesh`'s vertex and joint counts
    pub fn fits(&self, mesh: &StandardMesh) -> bool {
        mesh.skin()
            .is_some_and(|skin| self.vertex_count as usize == mesh.vertex_count() && self.joint_count as usize == skin.joint_count())
    }

    pub fn vertices(&self) -> &GpuVertexBuffer {
        &self.vertices
    }

    pub(crate) fn data(&self) -> &GpuUniformStorageBuffer {
        &self.data
    }

    pub(crate) fn vertex_count(&self) -> u32 {
        self.vertex_count
    }

    // missing joint matrices are identity
    pub(crate) fn write_data(&self, core: &RenderApi, src_vertex_start: u32, joint_matrices: &[Mat4x3<f32>]) -> bool {
        let header = [self.vertex_count, src_vertex_start, self.joint_count, 0];
        let count = SKINNING_HEADER_WORDS + self.joint_count as usize * SKINNING_JOINT_WORDS;

        write_buffer_elements_with(core, &self.data, 0, count, |i| {
            if i < SKINNING_HEADER_WORDS {
                return header;
            }

            let (joint, row) = (
                (i - SKINNING_HEADER_WORDS) / SKINNING_JOINT_WORDS,
                (i - SKINNING_HEADER_WORDS) % SKINNING_JOINT_WORDS,
            );
            let matrix = joint_matrices.get(joint).copied().unwrap_or(Mat4x3::IDENTITY);
            matrix.as_array().map(|column| column[row].to_bits())
        })
    }
}
