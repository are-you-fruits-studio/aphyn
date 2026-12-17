use std::sync::Arc;

use aphyn_asset_storage::{AssetHandle, AssetStorageResource};
use aphyn_ecs::Resource;
use aphyn_ffi::{FfiArc, FfiSpinLock, FfiSpinLockGuard};
use aphyn_math::Mat4x3;
use aphyn_render_core::{GpuShaderDesc, GpuTexture, RenderApi};
use winit::window::Window;

use crate::{
    ComputeShader, ComputeShaderAssetMetadata, FilterMode, GpuVertexBufferLayout, Material, MaterialData, MaterialGpuData,
    MaterialTemplate, MaterialTextureFallback, MeshArena, MeshBatchingMode, MipGenerator, Shader, ShaderAssetMetadata,
    SkinnedVertices, StandardCubemap, StandardCubemapAssetMetadata, StandardGenericLight, StandardGlobalBindings,
    StandardInstanceBuffer, StandardMesh, StandardMeshAssetMetadata, StandardMeshSkinData, StandardShadowView, StandardSsrUniform,
    StandardTexture, StandardTextureArray, StandardTextureArrayAssetMetadata, StandardTextureAssetMetadata, StandardTextureFormat,
    StandardUniformGlobal, StandardVertex, TypedStorageBuffer, TypedUniformBuffer, TypedUniformBufferLayout, TypedVertexBuffer,
    TypedVertexWriter,
};

#[derive(Resource)]
#[repr(C)]
pub struct RenderApiResource {
    core: RenderApi,
    mip_generator: MipGenerator,
    fallback_textures: FallbackTextures<StandardTexture>,
    fallback_texture_arrays: FallbackTextures<StandardTextureArray>,
    fallback_cubemaps: FallbackTextures<StandardCubemap>,
    mesh_arena: FfiArc<FfiSpinLock<MeshArena>>,
}

impl RenderApiResource {
    pub fn new(window: Arc<Window>) -> Self {
        let size = window.inner_size();
        let size = [size.width as usize, size.height as usize];

        let core = RenderApi::new(window, size).expect("failed to initialize the GPU");

        let mip_generator = MipGenerator::new(&core);

        let fallback_textures = FallbackTextures::new(|pixel, format| {
            StandardTexture::new(
                &core,
                &mip_generator,
                FilterMode::Linear,
                [2, 2],
                &pixel.repeat(4),
                StandardTextureAssetMetadata {
                    format,
                    ..Default::default()
                },
            )
        });
        let fallback_texture_arrays = FallbackTextures::new(|pixel, format| {
            StandardTextureArray::new(
                &core,
                &mip_generator,
                FilterMode::Linear,
                [2, 2],
                &[&pixel.repeat(4)],
                StandardTextureArrayAssetMetadata {
                    format,
                    ..Default::default()
                },
            )
        });
        let fallback_cubemaps = FallbackTextures::new(|pixel, format| {
            StandardCubemap::new(
                &core,
                &mip_generator,
                FilterMode::Linear,
                1,
                [&pixel; 6],
                StandardCubemapAssetMetadata {
                    format,
                    ..Default::default()
                },
            )
        });

        let mesh_arena = FfiArc::new(FfiSpinLock::new(MeshArena::new(&core)));

        Self {
            core,
            mesh_arena,
            mip_generator,
            fallback_textures,
            fallback_texture_arrays,
            fallback_cubemaps,
        }
    }

    pub fn core(&self) -> &RenderApi {
        &self.core
    }

    pub fn texture_white(&self) -> &StandardTexture {
        &self.fallback_textures.white
    }

    pub fn texture_black(&self) -> &StandardTexture {
        &self.fallback_textures.black
    }

    pub fn texture_normal_default(&self) -> &StandardTexture {
        &self.fallback_textures.flat_normal
    }

    pub fn fallback_texture(&self, fallback: MaterialTextureFallback) -> &StandardTexture {
        self.fallback_textures.get(fallback)
    }

    pub fn fallback_texture_array(&self, fallback: MaterialTextureFallback) -> &StandardTextureArray {
        self.fallback_texture_arrays.get(fallback)
    }

    pub fn fallback_cubemap(&self, fallback: MaterialTextureFallback) -> &StandardCubemap {
        self.fallback_cubemaps.get(fallback)
    }

    pub fn resize(&self, new_size: [u32; 2]) {
        self.core.resize_surface(new_size.map(|x| x as usize));
    }

    pub fn size(&self) -> [u32; 2] {
        self.core.surface_size().map(|x| x as u32)
    }

    pub fn create_texture(
        &self,
        filter_mode: FilterMode,
        dimensions: [u32; 2],
        data: &[u8],
        meta: StandardTextureAssetMetadata,
    ) -> StandardTexture {
        StandardTexture::new(&self.core, &self.mip_generator, filter_mode, dimensions, data, meta)
    }

    pub fn create_texture_array(
        &self,
        filter_mode: FilterMode,
        dimensions: [u32; 2],
        layers: &[&[u8]],
        meta: StandardTextureArrayAssetMetadata,
    ) -> StandardTextureArray {
        StandardTextureArray::new(&self.core, &self.mip_generator, filter_mode, dimensions, layers, meta)
    }

    pub fn create_cubemap(
        &self,
        filter_mode: FilterMode,
        size: u32,
        faces: [&[u8]; 6],
        meta: StandardCubemapAssetMetadata,
    ) -> StandardCubemap {
        StandardCubemap::new(&self.core, &self.mip_generator, filter_mode, size, faces, meta)
    }

    pub fn generate_mipmaps(&self, texture: &GpuTexture) {
        crate::assets::generate_mipmaps(&self.core, &self.mip_generator, texture);
    }

    pub fn create_mesh(
        &self,
        mode: MeshBatchingMode,
        vertices: &[StandardVertex],
        indices: &[u32],
        meta: Option<StandardMeshAssetMetadata>,
    ) -> StandardMesh {
        StandardMesh::new(&self.core, &self.mesh_arena, mode, vertices, indices, None, meta)
    }

    // the skin is dropped (with a message) when its vertex count differs from `vertices`
    pub fn create_skinned_mesh(
        &self,
        mode: MeshBatchingMode,
        vertices: &[StandardVertex],
        indices: &[u32],
        skin: StandardMeshSkinData,
        meta: Option<StandardMeshAssetMetadata>,
    ) -> StandardMesh {
        StandardMesh::new(&self.core, &self.mesh_arena, mode, vertices, indices, Some(skin), meta)
    }

    // `None` for a mesh without a skin
    pub fn create_skinned_vertices(&self, mesh: &StandardMesh) -> Option<SkinnedVertices> {
        SkinnedVertices::new(&self.core, mesh)
    }

    // writes `Σ weight · joint_matrices[joint]` applied to `mesh`'s vertices into `skinned`; missing matrices are identity
    pub fn skin_mesh(&self, mesh: &StandardMesh, joint_matrices: &[Mat4x3<f32>], skinned: &SkinnedVertices) -> bool {
        let Some(skin) = mesh.skin().filter(|_| skinned.fits(mesh)) else {
            return false;
        };

        let arena = self.mesh_arena.lock();
        let (src_vertices, src_vertex_start) = match (mesh.own_buffers(), mesh.arena_location()) {
            (Some((vertices, _)), _) => (vertices, 0),
            (None, Some((page, slot))) => {
                let slot = arena.slot(page, slot);
                let Some(page) = arena
                    .pages()
                    .get(slot.page as usize)
                    .filter(|_| slot.vertex_count as usize == mesh.vertex_count())
                else {
                    return false;
                };
                (page.vertices(), slot.vertex_start)
            }
            (None, None) => return false,
        };

        skinned.write_data(&self.core, src_vertex_start, joint_matrices);
        arena.dispatch_skinning(&self.core, src_vertices, skin.buffer(), skinned)
    }

    // moves the mesh into the storage of `mode`, uploading its RAM copy; a no-op when it already uses `mode`
    pub fn convert_mesh(&self, mesh: &mut StandardMesh, mode: MeshBatchingMode) {
        mesh.set_mode(&self.core, mode);
    }

    pub fn update_mesh(&self, mesh: &mut StandardMesh, vertices: &[StandardVertex], indices: Option<&[u32]>) -> bool {
        mesh.update(&self.core, vertices, indices)
    }

    pub fn mesh_arena(&self) -> FfiSpinLockGuard<'_, MeshArena> {
        self.mesh_arena.lock()
    }

    // returns whether anything was moved
    pub fn defragment_meshes(&self, budget_vertices: u32) -> bool {
        self.mesh_arena.lock().defragment(&self.core, budget_vertices)
    }

    pub fn create_shader(
        &self,
        label: &str,
        composed_wgsl: &str,
        desc: GpuShaderDesc,
        meta: Option<ShaderAssetMetadata>,
    ) -> Option<Shader> {
        Shader::new(&self.core, label, composed_wgsl, desc, meta)
    }

    pub fn create_compute_shader(
        &self,
        label: &str,
        composed_wgsl: &str,
        meta: Option<ComputeShaderAssetMetadata>,
    ) -> Option<ComputeShader> {
        ComputeShader::new(&self.core, label, composed_wgsl, meta)
    }

    pub fn create_material(
        &self,
        templates: &AssetStorageResource<MaterialTemplate>,
        shaders: &AssetStorageResource<Shader>,
        template: AssetHandle<MaterialTemplate>,
        data: MaterialData,
    ) -> Material {
        let mut material = Material::new(template, data);
        self.rebuild_material_gpu(templates, shaders, &mut material);

        material
    }

    // todo: rebuild the materials of a template or shader when that asset is reloaded
    pub fn rebuild_material_gpu(
        &self,
        templates: &AssetStorageResource<MaterialTemplate>,
        shaders: &AssetStorageResource<Shader>,
        material: &mut Material,
    ) {
        let Some(template) = templates.get(&material.template) else {
            material.gpu = MaterialGpuData::default();
            return;
        };

        material.data.reconcile(template);
        material.gpu = MaterialGpuData::build(&self.core, template, shaders, &material.data);
    }

    pub fn upload_material_changes(&self, material: &mut Material) {
        let Material { data, gpu, .. } = material;
        gpu.upload_changes(&self.core, data);
    }

    pub fn create_instance_buffer(&self, len: u32) -> StandardInstanceBuffer {
        StandardInstanceBuffer::new(&self.core, len)
    }

    pub fn write_instances(&self, buffer: &StandardInstanceBuffer, start: u32, matrices: &[Mat4x3<f32>]) {
        buffer.write(&self.core, start, matrices);
    }

    pub fn write_instances_with(&self, buffer: &StandardInstanceBuffer, start: u32, count: u32, f: impl FnMut(u32) -> Mat4x3<f32>) {
        buffer.write_with(&self.core, start, count, f);
    }

    pub fn create_global_bindings(&self) -> StandardGlobalBindings {
        StandardGlobalBindings::new(&self.core)
    }

    pub fn write_global_uniform(&self, bindings: &StandardGlobalBindings, uniform: StandardUniformGlobal) {
        bindings.write_uniform(&self.core, uniform);
    }

    pub fn write_ssr_uniform(&self, bindings: &StandardGlobalBindings, uniform: StandardSsrUniform) {
        bindings.write_ssr_uniform(&self.core, uniform);
    }

    pub fn write_lights_with(&self, bindings: &StandardGlobalBindings, count: u32, mut f: impl FnMut(u32) -> StandardGenericLight) {
        bindings.write_lights_with(&self.core, count, |i| f(i as u32));
    }

    pub fn write_shadow_views(&self, bindings: &StandardGlobalBindings, views: &[StandardShadowView]) {
        bindings.write_shadow_views(&self.core, views);
    }

    pub fn set_cluster_pairs_capacity(&self, bindings: &mut StandardGlobalBindings, pairs_capacity: usize) {
        bindings.set_cluster_pairs_capacity(&self.core, pairs_capacity);
    }

    pub fn reset_cluster_dropped_pairs(&self, bindings: &StandardGlobalBindings) {
        bindings.reset_cluster_dropped_pairs(&self.core);
    }

    // blocks until the GPU finished the submitted work
    pub fn read_cluster_dropped_pairs(&self, bindings: &StandardGlobalBindings) -> Option<u32> {
        bindings.read_cluster_dropped_pairs(&self.core)
    }

    pub fn create_uniform_buffer(&self, layout: TypedUniformBufferLayout) -> TypedUniformBuffer {
        TypedUniformBuffer::new(&self.core, layout)
    }

    pub fn write_uniform_buffer_if_dirty(&self, buffer: &mut TypedUniformBuffer) {
        buffer.write_if_dirty(&self.core);
    }

    pub fn create_storage_buffer(&self, len: usize, layout: TypedUniformBufferLayout) -> TypedStorageBuffer {
        TypedStorageBuffer::new(&self.core, len, layout)
    }

    pub fn write_storage_buffer_if_dirty(&self, buffer: &mut TypedStorageBuffer) {
        buffer.write_if_dirty(&self.core);
    }

    pub fn create_vertex_buffer(&self, len: usize, layout: GpuVertexBufferLayout) -> TypedVertexBuffer {
        TypedVertexBuffer::new(&self.core, len, layout)
    }

    pub fn write_vertices_with(
        &self,
        buffer: &TypedVertexBuffer,
        start: usize,
        count: usize,
        f: impl FnMut(&mut TypedVertexWriter),
    ) {
        buffer.write_with(&self.core, start, count, f);
    }

    pub fn clone(&self) -> Self {
        Self {
            core: self.core.clone(),
            mip_generator: self.mip_generator.clone(),
            fallback_textures: self.fallback_textures.clone(),
            fallback_texture_arrays: self.fallback_texture_arrays.clone(),
            fallback_cubemaps: self.fallback_cubemaps.clone(),
            mesh_arena: self.mesh_arena.clone(),
        }
    }
}

#[repr(C)]
#[derive(Clone)]
struct FallbackTextures<T> {
    white: T,
    black: T,
    flat_normal: T,
}

impl<T> FallbackTextures<T> {
    fn new(create: impl Fn([u8; 4], StandardTextureFormat) -> T) -> Self {
        Self {
            white: create([255; 4], StandardTextureFormat::default()),
            black: create([0, 0, 0, 255], StandardTextureFormat::default()),
            flat_normal: create([128, 128, 255, 255], StandardTextureFormat::Rgba8Unorm),
        }
    }

    fn get(&self, fallback: MaterialTextureFallback) -> &T {
        match fallback {
            MaterialTextureFallback::White => &self.white,
            MaterialTextureFallback::Black => &self.black,
            MaterialTextureFallback::FlatNormal => &self.flat_normal,
        }
    }
}
