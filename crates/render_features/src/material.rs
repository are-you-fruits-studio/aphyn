use std::cmp::Ordering;

use aphyn_asset_storage::{AssetHandle, AssetStorageResource};
use aphyn_ecs::{
    EntitiesHolderMut, EntityId, ImmutableResourcesHolderRef, OrFilter, ResourcesHolderMut, ThreadPoolAccess, WithFilter,
    WithoutFilter, WorldDataMut,
};
use aphyn_ffi::{FfiIndexMap, FfiIndexSet, FfiOption, FfiVec};
use aphyn_math::{Aabb, Frustum, Mat4x3, Vec3};
use aphyn_render::{
    BatchRequest, CurrentRenderingResource, MAX_MESH_BUFFER_BYTES, Material, MaterialDataValue, MaterialInput, MaterialPassTarget,
    MaterialTemplate, MeshBatchingMode, MeshBatchingResource, MeshSlot, RenderApiResource, SkinnedVertices, StandardCubemap,
    StandardInstanceBuffer, StandardMesh, StandardTexture, StandardTextureArray, StandardVertex, write_buffer_elements_with,
};
use aphyn_render_core::{
    GpuBinding, GpuBlendState, GpuColorWrites, GpuIndexBuffer, GpuPassOps, GpuRenderPass, GpuRenderPassDepth, GpuRenderPassTarget,
    GpuSampler, GpuShader, GpuShaderDesc, GpuTexture, GpuTextureDimension, GpuTextureFormat, GpuUniformStorageBuffer,
    GpuVertexBuffer,
};
use aphyn_transform::{GlobalDisabledComponent, GlobalTransform};
use aphyn_utils::mem::as_bytes_slice;

use crate::{
    AmbientOcclusionTextureResource, BatchedMeshComponent, DepthTextureResource, EnvironmentTextureResource, GlobalBindingsResource,
    MaterialComponent, MeshComponent, RENDER_ORDER_TRANSPARENT_COMPOSITE, RenderFeature, RenderPassCtx, RenderPassWriter,
    SceneNormalsTextureResource, ShadowAtlasResource, SkinnedMeshComponent, SsrTexturesResource, TransparentTargetResource,
    create_engine_shader, draw_fullscreen, fullscreen_shader_desc, skinning::skinning_matrices, texture_binding,
};

pub const MAX_VERTEX_COUNT_PER_BATCH: usize = 1 << 20;
pub const MAX_DEFRAG_VERTICES_PER_FRAME: u32 = 1 << 16;
pub const MIN_INSTANCED_TRIANGLES: usize = 500;

#[repr(C, u8)]
#[derive(Clone)]
enum ItemMesh {
    Instanced(AssetHandle<StandardMesh>),
    // a mesh in the arena, copied into the batch on the GPU
    GpuBatched(AssetHandle<StandardMesh>),
    // a mesh with its own buffers, transformed into the batch from its RAM copy
    CpuBatchedMesh(AssetHandle<StandardMesh>),
    CpuBatched(*const BatchedMeshComponent),
    // drawn alone from its skinned vertices, `skin` indexes `MaterialRenderFeature::skins`
    Skinned { mesh: AssetHandle<StandardMesh>, skin: u32 },
}

const NO_SKIN: u32 = u32::MAX;

impl ItemMesh {
    fn kind(&self) -> u8 {
        match self {
            ItemMesh::Instanced(_) | ItemMesh::Skinned { .. } => 0,
            ItemMesh::GpuBatched(_) | ItemMesh::CpuBatchedMesh(_) | ItemMesh::CpuBatched(_) => 1,
        }
    }

    fn mesh(&self) -> Option<&AssetHandle<StandardMesh>> {
        match self {
            ItemMesh::Instanced(mesh)
            | ItemMesh::GpuBatched(mesh)
            | ItemMesh::CpuBatchedMesh(mesh)
            | ItemMesh::Skinned { mesh, .. } => Some(mesh),
            ItemMesh::CpuBatched(_) => None,
        }
    }

    fn skin(&self) -> u32 {
        match self {
            ItemMesh::Skinned { skin, .. } => *skin,
            _ => NO_SKIN,
        }
    }

    // items with equal keys share one instanced draw
    fn instance_key(&self) -> (Option<&AssetHandle<StandardMesh>>, u32) {
        (self.mesh(), self.skin())
    }
}

#[repr(C)]
#[derive(Clone)]
struct SkinnedItem {
    entity: EntityId,
    mesh: AssetHandle<StandardMesh>,
    // the joint matrices in `MaterialRenderFeature::skin_matrices`
    matrices_start: u32,
    matrices_count: u32,
}

#[repr(C)]
#[derive(Clone)]
pub(crate) struct MaterialItem {
    template: AssetHandle<MaterialTemplate>,
    material: AssetHandle<Material>,
    mesh: ItemMesh,
    // the mesh's arena range, resolved after the frame's defragmentation
    slot: MeshSlot,
    local_to_world: Mat4x3<f32>,
    in_camera: bool,
    // bit `i` set: drawn into shadow view `i`
    shadow_mask: u64,
}

impl MaterialItem {
    fn batch_source<'a>(
        &'a self,
        meshes: Option<&'a AssetStorageResource<StandardMesh>>,
        item_index: u32,
        instance_index: u32,
    ) -> Option<BatchSource<'a>> {
        match &self.mesh {
            ItemMesh::Instanced(_) | ItemMesh::Skinned { .. } => None,
            ItemMesh::GpuBatched(_) => Some(BatchSource::Gpu {
                slot: self.slot,
                instance_index,
            }),
            ItemMesh::CpuBatchedMesh(mesh) => meshes.and_then(|meshes| meshes.get(mesh)).map(|mesh| BatchSource::Cpu {
                item_index,
                vertices: mesh.vertices(),
                indices: mesh.indices(),
                local_to_world: &self.local_to_world,
            }),
            ItemMesh::CpuBatched(batched) => {
                let batched = unsafe { &**batched };
                Some(BatchSource::Cpu {
                    item_index,
                    vertices: batched.vertices.as_slice(),
                    indices: batched.indices.as_slice(),
                    local_to_world: &self.local_to_world,
                })
            }
        }
    }

    fn views_count(&self) -> usize {
        self.in_camera as usize + self.shadow_mask.count_ones() as usize
    }

    fn cmp_sort_key(&self, other: &Self) -> Ordering {
        let mesh_key = |item: &Self| {
            (
                item.mesh.kind(),
                item.mesh.mesh().cloned().unwrap_or(AssetHandle::EMPTY),
                item.mesh.skin(),
            )
        };

        (&self.template, &self.material, mesh_key(self)).cmp(&(&other.template, &other.material, mesh_key(other)))
    }
}

#[derive(Clone, Copy)]
enum BatchSource<'a> {
    Gpu {
        slot: MeshSlot,
        instance_index: u32,
    },
    Cpu {
        // into `MaterialRenderFeature::items`
        item_index: u32,
        vertices: &'a [StandardVertex],
        indices: &'a [u32],
        local_to_world: &'a Mat4x3<f32>,
    },
}

impl BatchSource<'_> {
    fn counts(&self) -> (usize, usize) {
        match self {
            BatchSource::Gpu { slot, .. } => (slot.vertex_count as usize, slot.index_count as usize),
            BatchSource::Cpu { vertices, indices, .. } => (vertices.len(), indices.len()),
        }
    }
}

#[repr(C, u8)]
#[derive(Clone, Copy)]
enum InstanceFilter {
    Camera,
    ShadowView(u32),
    All,
}

impl InstanceFilter {
    fn matches(self, item: &MaterialItem) -> bool {
        match self {
            InstanceFilter::Camera => item.in_camera,
            InstanceFilter::ShadowView(view) => item.shadow_mask & (1 << view) != 0,
            InstanceFilter::All => true,
        }
    }
}

// the matching items of `items_start..items_end` fill the next instance range
#[repr(C)]
#[derive(Clone, Copy)]
struct InstanceWrite {
    items_start: u32,
    items_end: u32,
    filter: InstanceFilter,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct CpuBatchWrite {
    item_index: u32,
    start: BatchCursor,
    end: BatchCursor,
}

#[repr(C, u8)]
#[derive(Clone)]
enum DrawGeometry {
    Instanced {
        mesh: AssetHandle<StandardMesh>,
        // the arena range, unused for a mesh with its own buffers
        slot: MeshSlot,
        // into `MaterialRenderFeature::skins`, `NO_SKIN` for the mesh's own vertices
        skin: u32,
        instance_start: u32,
        instance_count: u32,
        // per shadow view `(instance_start, instance_count)` in `shadow_ranges`, empty when nothing casts
        shadow_ranges_start: u32,
        shadow_ranges_count: u32,
    },
    Batched {
        batches_start: u32,
        batches_count: u32,
        // per shadow view `(batches_start, batches_count)` in `batch_shadow_ranges`, empty when nothing casts
        shadow_ranges_start: u32,
        shadow_ranges_count: u32,
    },
}

#[repr(C)]
#[derive(Clone)]
struct MaterialDraw {
    order: u64,
    template: AssetHandle<MaterialTemplate>,
    material: AssetHandle<Material>,
    pass: u32,
    geometry: DrawGeometry,
}

#[repr(C)]
#[derive(Default)]
pub struct MaterialRenderFeature {
    items: FfiVec<MaterialItem>,
    geometry: FfiVec<(u32, u32, DrawGeometry)>,
    shadow_frusta: FfiVec<Frustum>,
    shadow_ranges: FfiVec<(u32, u32)>,
    instance_writes: FfiVec<InstanceWrite>,
    cpu_batch_writes: FfiVec<CpuBatchWrite>,
    draws: FfiVec<MaterialDraw>,
    logged: FfiIndexSet<AssetHandle<Material>>,
    instances: FfiOption<StandardInstanceBuffer>,
    identity_instance: FfiOption<StandardInstanceBuffer>,
    // `(index_start, index_count)` into `batch_indices`
    vertex_batches: FfiVec<(u32, u32)>,
    batch_shadow_ranges: FfiVec<(u32, u32)>,
    batch_vertices: FfiOption<GpuVertexBuffer>,
    batch_indices: FfiOption<GpuIndexBuffer>,
    batch_requests: FfiVec<BatchRequest>,
    batch_requests_buffer: FfiOption<GpuUniformStorageBuffer>,
    is_batch_overflow_logged: bool,
    applied_mode: FfiOption<MeshBatchingMode>,
    transparent_composite: FfiOption<GpuShader>,
    depth_fallback: FfiOption<GpuTexture>,
    // the frame's visible skinned items and their joint matrices
    skins: FfiVec<SkinnedItem>,
    skin_matrices: FfiVec<Mat4x3<f32>>,
    // every skinned entity of the frame, visible or not, so their vertices outlive a culled frame
    skinned_entities: FfiIndexSet<EntityId>,
    skinned_vertices: FfiIndexMap<EntityId, SkinnedVertices>,
}

// Safety. The batched mesh pointers in `items` are only dereferenced during `add_passes`, and the vec is cleared before reuse.
unsafe impl Send for MaterialRenderFeature {}
unsafe impl Sync for MaterialRenderFeature {}

impl MaterialRenderFeature {
    fn gather(&mut self, res: &ResourcesHolderMut, entities: &EntitiesHolderMut) {
        let Some(materials) = res.get::<AssetStorageResource<Material>>() else {
            return;
        };
        let templates = res.get::<AssetStorageResource<MaterialTemplate>>();
        let meshes = res.get::<AssetStorageResource<StandardMesh>>();

        let camera = res
            .get::<CurrentRenderingResource>()
            .map(|current| Frustum::from_world_to_clip(&current.world_to_clip()));

        self.shadow_frusta.clear();
        if let Some(atlas) = res.get::<ShadowAtlasResource>() {
            for view in atlas.views() {
                self.shadow_frusta.push(Frustum::from_world_to_clip(&view.world_to_clip));
            }
        }
        let all_shadow_views = match self.shadow_frusta.len() {
            64.. => u64::MAX,
            count => (1u64 << count) - 1,
        };

        // todo: reusable allocation-free ECS query
        let query = entities.query_filtered::<(
            EntityId,
            Option<&MeshComponent>,
            Option<&BatchedMeshComponent>,
            Option<&SkinnedMeshComponent>,
            &MaterialComponent,
            Option<&GlobalTransform>,
        ), (
            OrFilter<(WithFilter<MeshComponent>, WithFilter<BatchedMeshComponent>)>,
            WithoutFilter<GlobalDisabledComponent>,
        )>();

        for (entity, mesh, batched, skinned, material, transform) in query.iter() {
            let Some(asset) = materials.get(&material.material) else {
                continue;
            };

            let local_to_world = transform.map_or(Mat4x3::IDENTITY, |transform| {
                transform.scale_rotation.into_4x3_with_offset(transform.position)
            });
            let template = templates.and_then(|templates| templates.get(&asset.template));
            let is_culled = template.is_some_and(|template| !template.skip_frustum_culling);
            let is_vertex_batched = template.is_some_and(|template| template.should_use_vertex_batching);
            let shadow_views = match template.is_some_and(has_shadow_pass) {
                true => all_shadow_views,
                false => 0,
            };

            let mut push = |mesh, local_to_world, in_camera, shadow_mask| {
                self.items.push(MaterialItem {
                    template: asset.template.clone(),
                    material: material.material.clone(),
                    mesh,
                    slot: MeshSlot::default(),
                    local_to_world,
                    in_camera,
                    shadow_mask,
                })
            };

            let mesh_skin = mesh.and_then(|mesh| meshes.and_then(|meshes| meshes.get(&mesh.mesh)).and_then(StandardMesh::skin));
            if let (Some(mesh), Some(skin), Some(skinned)) = (mesh, mesh_skin, skinned) {
                self.skinned_entities.insert(entity);

                let matrices_start = self.skin_matrices.len() as u32;
                let bounds = skinning_matrices(
                    entities.as_ref(),
                    skin,
                    &skinned.joints,
                    &local_to_world,
                    &mut self.skin_matrices,
                )
                .filter(|_| is_culled);
                let (in_camera, shadow_mask) = visibility(bounds, camera.as_ref(), &self.shadow_frusta, shadow_views);

                if in_camera || shadow_mask != 0 {
                    let skin = self.skins.len() as u32;
                    self.skins.push(SkinnedItem {
                        entity,
                        mesh: mesh.mesh.clone(),
                        matrices_start,
                        matrices_count: self.skin_matrices.len() as u32 - matrices_start,
                    });
                    // the skinned vertices are in world space
                    push(
                        ItemMesh::Skinned {
                            mesh: mesh.mesh.clone(),
                            skin,
                        },
                        Mat4x3::IDENTITY,
                        in_camera,
                        shadow_mask,
                    );
                } else {
                    self.skin_matrices.truncate(matrices_start as u64);
                }
            } else if let Some(mesh) = mesh {
                let mesh_asset = meshes.and_then(|meshes| meshes.get(&mesh.mesh));
                let bounds = mesh_asset
                    .filter(|_| is_culled)
                    .map(|asset| asset.aabb().transformed(&local_to_world));

                let (in_camera, shadow_mask) = visibility(bounds, camera.as_ref(), &self.shadow_frusta, shadow_views);

                if in_camera || shadow_mask != 0 {
                    let fits = mesh_asset.is_some_and(|asset| asset.vertex_count() <= MAX_VERTEX_COUNT_PER_BATCH);
                    let item_mesh = match mesh_asset.map(StandardMesh::mode) {
                        Some(MeshBatchingMode::Gpu) if is_vertex_batched && fits => ItemMesh::GpuBatched(mesh.mesh.clone()),
                        Some(MeshBatchingMode::Cpu) if is_vertex_batched && fits => ItemMesh::CpuBatchedMesh(mesh.mesh.clone()),
                        _ => ItemMesh::Instanced(mesh.mesh.clone()),
                    };
                    push(item_mesh, local_to_world, in_camera, shadow_mask);
                }
            }
            if let Some(batched) = batched {
                push(ItemMesh::CpuBatched(batched), local_to_world, true, shadow_views);
            }
        }

        self.items.sort_unstable_by(MaterialItem::cmp_sort_key);
        keep_heavy_runs_instanced(&mut self.items, |mesh| {
            meshes
                .and_then(|meshes| meshes.get(mesh))
                .map_or(0, |mesh| mesh.indices_count() / 3)
        });
    }

    // converts every mesh when `MeshBatchingResource` names another mode than the meshes were last converted to
    fn apply_batching_mode(&mut self, res: &mut ResourcesHolderMut, render_api: &RenderApiResource) {
        let mode = res
            .get::<MeshBatchingResource>()
            .map(|resource| resource.mode)
            .unwrap_or_default();
        if self.applied_mode == FfiOption::Some(mode) {
            return;
        }

        if let Some(meshes) = res.get_mut::<AssetStorageResource<StandardMesh>>() {
            for mesh in meshes.get_all_mut() {
                render_api.convert_mesh(mesh, mode);
            }
        }
        self.applied_mode = FfiOption::Some(mode);
    }

    // runs after the defragmentation, which moves the arena meshes the skinning reads
    // todo: skin once per frame instead of once per rendered view
    fn skin_meshes(&mut self, render_api: &RenderApiResource, meshes: Option<&AssetStorageResource<StandardMesh>>) {
        let stale = self
            .skinned_vertices
            .keys()
            .filter(|entity| !self.skinned_entities.contains(*entity))
            .copied()
            .collect::<Vec<_>>();
        for entity in stale {
            self.skinned_vertices.remove_swap(&entity);
        }

        let Some(meshes) = meshes else {
            return;
        };

        for item in self.skins.iter() {
            let Some(mesh) = meshes.get(&item.mesh) else {
                continue;
            };

            if !self
                .skinned_vertices
                .get(&item.entity)
                .is_some_and(|skinned| skinned.fits(mesh))
            {
                match render_api.create_skinned_vertices(mesh) {
                    Some(skinned) => self.skinned_vertices.insert(item.entity, skinned),
                    None => continue,
                };
            }

            let start = item.matrices_start as usize;
            let matrices = &self.skin_matrices.as_slice()[start..start + item.matrices_count as usize];
            if let Some(skinned) = self.skinned_vertices.get(&item.entity) {
                render_api.skin_mesh(mesh, matrices, skinned);
            }
        }
    }

    fn upload_material_changes(res: &mut ResourcesHolderMut, items: &[MaterialItem], render_api: &RenderApiResource) {
        let Some(materials) = res.get_mut::<AssetStorageResource<Material>>() else {
            return;
        };

        for chunk in items.chunk_by(|a, b| a.material == b.material) {
            if let Some(material) = materials.get_mut(&chunk[0].material) {
                render_api.upload_material_changes(material);
            }
        }
    }

    fn upload_geometry(&mut self, render_api: &RenderApiResource, meshes: Option<&AssetStorageResource<StandardMesh>>) {
        let core = render_api.core();
        self.geometry.clear();

        self.shadow_ranges.clear();
        self.vertex_batches.clear();
        self.batch_shadow_ranges.clear();
        self.batch_requests.clear();
        self.instance_writes.clear();
        self.cpu_batch_writes.clear();
        let views_count = self.shadow_frusta.len() as u32;

        {
            let arena = render_api.mesh_arena();
            for item in self.items.iter_mut() {
                item.slot = item
                    .mesh
                    .mesh()
                    .and_then(|mesh| meshes.and_then(|meshes| meshes.get(mesh)))
                    .and_then(StandardMesh::arena_location)
                    .map(|(page, slot)| arena.slot(page, slot))
                    .unwrap_or_default();
            }
        }

        // instanced items get one instance per view, batched ones one instance read by the batch copy
        let instance_count = split_material_chunks(&self.items)
            .map(|(instanced, batched)| instanced.iter().map(|item| item.views_count() as u32).sum::<u32>() + batched.len() as u32)
            .sum::<u32>();
        let batched_items = split_material_chunks(&self.items).flat_map(|(_, batched)| batched);
        let (batch_vertex_count, batch_index_count) = batched_items.fold((0, 0), |(vertex_count, index_count), item| {
            match item.batch_source(meshes, 0, 0) {
                Some(source) => {
                    let (vertices, indices) = source.counts();
                    (
                        vertex_count + vertices * item.views_count(),
                        index_count + indices * item.views_count(),
                    )
                }
                None => (vertex_count, index_count),
            }
        });

        let instance_capacity = self.instances.as_ref().map_or(0, StandardInstanceBuffer::len);
        if instance_capacity < instance_count {
            self.instances = FfiOption::Some(render_api.create_instance_buffer(instance_count.max(instance_capacity * 2).max(64)));
        }

        let max_batch_vertices = MAX_MESH_BUFFER_BYTES / size_of::<StandardVertex>();
        let max_batch_indices = MAX_MESH_BUFFER_BYTES / size_of::<u32>();

        let batch_vertex_capacity = self.batch_vertices.as_ref().map_or(0, GpuVertexBuffer::len);
        if batch_vertex_capacity < batch_vertex_count.min(max_batch_vertices) {
            let len = batch_vertex_count
                .max(batch_vertex_capacity * 2)
                .max(1024)
                .min(max_batch_vertices);
            self.batch_vertices =
                FfiOption::Some(core.create_vertex_buffer(Some("vertex batches vertices"), len, StandardVertex::desc()));
        }

        let batch_index_capacity = self.batch_indices.as_ref().map_or(0, GpuIndexBuffer::len);
        if batch_index_capacity < batch_index_count.min(max_batch_indices) {
            let len = batch_index_count
                .max(batch_index_capacity * 2)
                .max(1024)
                .min(max_batch_indices);
            self.batch_indices = FfiOption::Some(core.create_index_buffer(Some("vertex batches indices"), len));
        }

        if self.identity_instance.is_none() {
            let identity = render_api.create_instance_buffer(1);
            render_api.write_instances(&identity, 0, &[Mat4x3::IDENTITY]);
            self.identity_instance = FfiOption::Some(identity);
        }

        let capacity = BatchCursor {
            vertex: self.batch_vertices.as_ref().map_or(0, GpuVertexBuffer::len),
            index: self.batch_indices.as_ref().map_or(0, GpuIndexBuffer::len),
        };

        let mut instance_start = 0;
        let mut batch_cursor = BatchCursor::default();
        let mut is_overflowing = false;
        let mut index = 0;

        for (instanced, batched) in split_material_chunks(&self.items) {
            for instances in instanced.chunk_by(|a, b| a.mesh.instance_key() == b.mesh.instance_key()) {
                let camera_start = instance_start;
                let camera_count = push_instance_write(&mut self.instance_writes, instances, index, InstanceFilter::Camera);
                instance_start += camera_count;

                let shadow_ranges_start = self.shadow_ranges.len() as u32;
                let casts = instances.iter().any(|item| item.shadow_mask != 0);
                let shadow_ranges_count = if casts { views_count } else { 0 };

                for view in 0..shadow_ranges_count {
                    let count = push_instance_write(&mut self.instance_writes, instances, index, InstanceFilter::ShadowView(view));
                    self.shadow_ranges.push((instance_start, count));
                    instance_start += count;
                }

                self.geometry.push((
                    index as u32,
                    (index + instances.len()) as u32,
                    DrawGeometry::Instanced {
                        mesh: instances[0].mesh.mesh().unwrap().clone(),
                        slot: instances[0].slot,
                        skin: instances[0].mesh.skin(),
                        instance_start: camera_start,
                        instance_count: camera_count,
                        shadow_ranges_start,
                        shadow_ranges_count,
                    },
                ));

                index += instances.len();
            }

            if !batched.is_empty() {
                let batch_instance_start = instance_start;
                instance_start += push_instance_write(&mut self.instance_writes, batched, index, InstanceFilter::All);

                let (requests, cpu_writes) = (&mut self.batch_requests, &mut self.cpu_batch_writes);
                let mut write = |source: BatchSource, cursor: BatchCursor| match source {
                    BatchSource::Gpu { slot, instance_index } => requests.push(BatchRequest {
                        src_vertex: slot.vertex_start,
                        dst_vertex: cursor.vertex as u32,
                        vertex_count: slot.vertex_count,
                        src_index: slot.index_start,
                        dst_index: cursor.index as u32,
                        index_count: slot.index_count,
                        base_vertex: cursor.vertex as u32,
                        instance_index,
                        src_page: slot.page,
                    }),
                    BatchSource::Cpu {
                        item_index,
                        vertices,
                        indices,
                        ..
                    } => cpu_writes.push(CpuBatchWrite {
                        item_index,
                        start: cursor,
                        end: BatchCursor {
                            vertex: cursor.vertex + vertices.len(),
                            index: cursor.index + indices.len(),
                        },
                    }),
                };

                let (batches_start, batches_count) = layout_vertex_batches(
                    &mut self.vertex_batches,
                    &mut batch_cursor,
                    capacity,
                    &mut is_overflowing,
                    batch_sources(batched, meshes, index as u32, batch_instance_start, |item| item.in_camera),
                    &mut write,
                );

                let shadow_ranges_start = self.batch_shadow_ranges.len() as u32;
                let casts = batched.iter().any(|item| item.shadow_mask != 0);
                let shadow_ranges_count = if casts { views_count } else { 0 };

                for view in 0..shadow_ranges_count {
                    let range = layout_vertex_batches(
                        &mut self.vertex_batches,
                        &mut batch_cursor,
                        capacity,
                        &mut is_overflowing,
                        batch_sources(batched, meshes, index as u32, batch_instance_start, move |item| {
                            item.shadow_mask & (1 << view) != 0
                        }),
                        &mut write,
                    );
                    self.batch_shadow_ranges.push(range);
                }

                self.geometry.push((
                    index as u32,
                    (index + batched.len()) as u32,
                    DrawGeometry::Batched {
                        batches_start,
                        batches_count,
                        shadow_ranges_start,
                        shadow_ranges_count,
                    },
                ));

                index += batched.len();
            }
        }

        if is_overflowing && !self.is_batch_overflow_logged {
            self.is_batch_overflow_logged = true;
            eprintln!("vertex batches exceed {MAX_MESH_BUFFER_BYTES} bytes per buffer: the meshes that do not fit are not drawn");
        }

        self.upload_instances(render_api, instance_start);
        self.upload_cpu_batches(render_api, meshes);
        self.copy_batches(render_api, batch_cursor);
    }

    // one write for all instance ranges of the frame
    fn upload_instances(&self, render_api: &RenderApiResource, count: u32) {
        let FfiOption::Some(buffer) = &self.instances else {
            return;
        };

        let items = self.items.as_slice();
        let mut matrices = self.instance_writes.iter().flat_map(|write| {
            items[write.items_start as usize..write.items_end as usize]
                .iter()
                .filter(move |item| write.filter.matches(item))
                .map(|item| item.local_to_world)
        });
        render_api.write_instances_with(buffer, 0, count, |_| matrices.next().unwrap_or(Mat4x3::IDENTITY));
    }

    // one vertex and one index write per run of CPU sources that follow each other in the batch buffers
    fn upload_cpu_batches(&self, render_api: &RenderApiResource, meshes: Option<&AssetStorageResource<StandardMesh>>) {
        let (FfiOption::Some(vertex_buffer), FfiOption::Some(index_buffer)) = (&self.batch_vertices, &self.batch_indices) else {
            return;
        };
        let core = render_api.core();

        let items = self.items.as_slice();
        let cpu_source = |write: &CpuBatchWrite| match items[write.item_index as usize].batch_source(meshes, write.item_index, 0) {
            Some(BatchSource::Cpu {
                vertices,
                indices,
                local_to_world,
                ..
            }) => Some((vertices, indices, local_to_world, write.start)),
            _ => None,
        };

        for run in contiguous_cpu_runs(self.cpu_batch_writes.as_slice()) {
            let (start, end) = (run[0].start, run[run.len() - 1].end);

            let mut vertices = run
                .iter()
                .filter_map(cpu_source)
                .flat_map(|(vertices, _, local_to_world, _)| {
                    vertices.iter().map(move |vertex| transform_vertex(*vertex, local_to_world))
                });
            write_buffer_elements_with(core, vertex_buffer, start.vertex, end.vertex - start.vertex, |_| {
                vertices.next().unwrap_or_default()
            });

            let mut indices = run
                .iter()
                .filter_map(cpu_source)
                .flat_map(|(_, indices, _, at)| indices.iter().map(move |index| index + at.vertex as u32));
            write_buffer_elements_with(core, index_buffer, start.index, end.index - start.index, |_| {
                indices.next().unwrap_or_default()
            });
        }
    }

    fn copy_batches(&mut self, render_api: &RenderApiResource, batch_cursor: BatchCursor) {
        let core = render_api.core();
        let count = self.batch_requests.len() as usize;

        let (FfiOption::Some(instances), FfiOption::Some(batch_vertices), FfiOption::Some(batch_indices)) =
            (&self.instances, &self.batch_vertices, &self.batch_indices)
        else {
            return;
        };
        if count == 0 {
            return;
        }

        let capacity = self.batch_requests_buffer.as_ref().map_or(0, GpuUniformStorageBuffer::size) / size_of::<BatchRequest>();
        if capacity < count {
            let len = count.max(capacity * 2).max(64);
            self.batch_requests_buffer =
                FfiOption::Some(core.create_uniform_storage_buffer(Some("batch requests"), len * size_of::<BatchRequest>()));
        }
        let FfiOption::Some(requests_buffer) = &self.batch_requests_buffer else {
            return;
        };

        let bytes = as_bytes_slice(self.batch_requests.as_slice());
        core.write_uniform_storage_buffer_with(requests_buffer, 0, bytes.len(), |mut view| view.copy_from_slice(bytes));

        render_api.mesh_arena().copy_batches(
            core,
            requests_buffer,
            count as u32,
            instances.buffer(),
            batch_vertices,
            batch_indices,
            batch_cursor.vertex.max(batch_cursor.index) as u32,
        );
    }

    fn collect_draws(&mut self, res: &ResourcesHolderMut, has_render_api: bool) -> bool {
        self.draws.clear();

        let (Some(materials), Some(templates)) = (
            res.get::<AssetStorageResource<Material>>(),
            res.get::<AssetStorageResource<MaterialTemplate>>(),
        ) else {
            return false;
        };

        let mut has_transparent = false;
        let mut geometry_index = 0;
        let mut item_index = 0;

        for chunk in self.items.chunk_by(|a, b| a.material == b.material) {
            let chunk_end = (item_index + chunk.len()) as u32;
            item_index += chunk.len();

            let geometry_start = geometry_index;
            while geometry_index < self.geometry.len() as usize && self.geometry[geometry_index as u64].1 <= chunk_end {
                geometry_index += 1;
            }
            let geometry = &self.geometry.as_slice()[geometry_start..geometry_index];

            let handle = &chunk[0].material;
            let material = materials.get(handle).unwrap();
            let template = templates.get(&material.template);

            let Some(template) = template.filter(|_| material.gpu().is_built()) else {
                if self.logged.insert(handle.clone()) {
                    match template {
                        None => eprintln!("material {handle:?} skipped: its template is not loaded"),
                        Some(_) if has_render_api => eprintln!("material {handle:?} skipped: its GPU data was never built"),
                        Some(_) => {}
                    }
                }
                continue;
            };

            for (pass_index, pass) in template.passes.iter().enumerate() {
                if material.gpu().pass(pass_index).is_none() {
                    continue;
                }

                has_transparent |= pass.target == MaterialPassTarget::Transparent;

                for (_, _, geometry) in geometry {
                    self.draws.push(MaterialDraw {
                        order: pass.order,
                        template: material.template.clone(),
                        material: handle.clone(),
                        pass: pass_index as u32,
                        geometry: geometry.clone(),
                    });
                }
            }
        }

        self.draws.sort_by_key(|draw| draw.order);

        has_transparent
    }

    fn draw_order(&mut self, order: u64, ctx: &mut RenderPassCtx) {
        let render_api = ctx.render_api;
        let core = render_api.core();
        let resources = ctx.world.resources();

        let (
            Some(current),
            Some(depth),
            Some(transparent),
            Some(globals),
            Some(materials),
            Some(templates),
            Some(meshes),
            Some(textures),
            Some(texture_arrays),
            Some(cubemaps),
            Some(atlas),
            Some(normals),
            Some(ambient_occlusion),
            Some(environment),
            Some(ssr),
        ) = (
            resources.get::<CurrentRenderingResource>(),
            resources.get::<DepthTextureResource>(),
            resources.get::<TransparentTargetResource>(),
            resources.get::<GlobalBindingsResource>(),
            resources.get::<AssetStorageResource<Material>>(),
            resources.get::<AssetStorageResource<MaterialTemplate>>(),
            resources.get::<AssetStorageResource<StandardMesh>>(),
            resources.get::<AssetStorageResource<StandardTexture>>(),
            resources.get::<AssetStorageResource<StandardTextureArray>>(),
            resources.get::<AssetStorageResource<StandardCubemap>>(),
            resources.get::<ShadowAtlasResource>(),
            resources.get::<SceneNormalsTextureResource>(),
            resources.get::<AmbientOcclusionTextureResource>(),
            resources.get::<EnvironmentTextureResource>(),
            resources.get::<SsrTexturesResource>(),
        )
        else {
            return;
        };

        if self.depth_fallback.is_none() {
            let fallback = core.create_texture(
                Some("scene depth fallback"),
                [1, 1],
                GpuTextureDimension::D2,
                GpuTextureFormat::Depth32Float,
                1,
            );
            core.clear_depth_texture(Some("clear scene depth fallback"), &fallback, 0, 0, 0.0);
            self.depth_fallback = FfiOption::Some(fallback);
        }
        let FfiOption::Some(depth_fallback) = &self.depth_fallback else {
            return;
        };

        let mesh_buffers = {
            let arena = render_api.mesh_arena();
            arena
                .pages()
                .each_ref()
                .map(|page| (page.vertices().clone(), page.indices().clone()))
        };

        let start = self.draws.partition_point(|draw| draw.order < order);
        let end = start + self.draws.as_slice()[start..].partition_point(|draw| draw.order == order);

        for draw in &self.draws.as_slice()[start..end] {
            let (Some(material), Some(template)) = (materials.get(&draw.material), templates.get(&draw.template)) else {
                continue;
            };
            let (Some(template_pass), Some(gpu_pass)) =
                (template.passes.get(draw.pass as u64), material.gpu().pass(draw.pass as usize))
            else {
                continue;
            };

            let shader = gpu_pass.shader();
            let is_shadow = template_pass.target == MaterialPassTarget::Shadow;
            let target = match template_pass.target {
                MaterialPassTarget::Main => Some(current.target.texture()),
                MaterialPassTarget::Transparent => Some(transparent.texture.texture()),
                MaterialPassTarget::Shadow => None,
                MaterialPassTarget::DepthNormals => Some(normals.texture.texture()),
            };
            let is_depth_normals = template_pass.target == MaterialPassTarget::DepthNormals;
            let label = match template_pass.target {
                MaterialPassTarget::Main => "material main",
                MaterialPassTarget::Transparent => "material transparent",
                MaterialPassTarget::Shadow => "material shadow",
                MaterialPassTarget::DepthNormals => "material depth normals",
            };
            let depth_view = match is_shadow {
                true => atlas.texture(),
                false => depth.texture.texture(),
            };
            let view_count = match is_shadow {
                true => atlas.views().len(),
                false => 1,
            };

            for view_index in 0..view_count {
                // todo: avoid allocating the bind groups per draw
                let mut groups = vec![Vec::new(); shader.bind_group_layouts().len().max(1)];

                if is_shadow {
                    groups[0].push((0, GpuBinding::Buffer(atlas.caster_uniform(view_index))));
                } else {
                    groups[0].push((0, GpuBinding::Buffer(globals.bindings.uniform_buffer())));
                    groups[0].push((1, GpuBinding::Buffer(globals.bindings.lights_buffer())));
                    groups[0].push((2, GpuBinding::Buffer(globals.bindings.shadow_views_buffer())));
                    groups[0].push((3, texture_binding(atlas.texture())));
                    groups[0].push((4, GpuBinding::Sampler(atlas.sampler())));
                    groups[0].push((5, GpuBinding::Buffer(globals.bindings.cluster_grid_buffer())));
                    groups[0].push((6, GpuBinding::Buffer(globals.bindings.cluster_indices_buffer())));

                    // the depth-normals pass renders into the scene normals
                    if !is_depth_normals {
                        groups[0].push((7, texture_binding(normals.texture.texture())));
                    }

                    groups[0].push((8, texture_binding(&ambient_occlusion.texture)));
                    groups[0].push((9, texture_binding(&environment.texture)));
                    groups[0].push((10, GpuBinding::Sampler(&environment.sampler)));
                    groups[0].push((11, GpuBinding::Buffer(globals.bindings.ssr_buffer())));
                    groups[0].push((12, texture_binding(&ssr.depth)));
                    groups[0].push((13, texture_binding(&ssr.history)));
                    groups[0].push((14, GpuBinding::Sampler(&ssr.sampler)));
                    groups[0].push((15, texture_binding(&ssr.trace)));

                    // only a pass that doesn't write depth gets a read-only attachment it can also sample
                    let scene_depth = match shader.desc().depth_write {
                        true => depth_fallback,
                        false => depth.texture.texture(),
                    };
                    groups[0].push((16, texture_binding(scene_depth)));
                }

                for uniform in gpu_pass.uniforms() {
                    if let Some(group) = groups.get_mut(uniform.group()) {
                        group.push((uniform.binding(), GpuBinding::Buffer(uniform.buffer())));
                    }
                }

                for texture in template_pass.textures.iter() {
                    let is_bound = |binding| shader.bind_group_layout_entry(texture.group, binding).is_some();
                    let is_used = is_bound(texture.texture_binding)
                        || texture.sampler_binding.as_ref().is_some_and(|&binding| is_bound(binding));
                    let Some(group) = groups.get_mut(texture.group).filter(|_| is_used) else {
                        continue;
                    };

                    let (resolved_texture, resolved_sampler) = resolve_material_texture(
                        render_api,
                        (textures, texture_arrays, cubemaps),
                        template.input(texture.input.as_str()),
                        material.data.entry(texture.input.as_str()).map(|entry| entry.get()),
                    );

                    group.push((texture.texture_binding, texture_binding(resolved_texture)));
                    if let FfiOption::Some(sampler_binding) = texture.sampler_binding {
                        group.push((sampler_binding, GpuBinding::Sampler(resolved_sampler)));
                    }
                }

                let group_refs = groups.iter().map(Vec::as_slice).collect::<Vec<_>>();

                let pass = |vertex_buffers| GpuRenderPass {
                    label: Some(label),
                    shader,
                    target: target.map(|view| GpuRenderPassTarget {
                        view,
                        mip_level: 0,
                        layer: 0,
                        ops: GpuPassOps::Load,
                    }),
                    depth: Some(GpuRenderPassDepth {
                        view: depth_view,
                        mip_level: 0,
                        layer: 0,
                        ops: GpuPassOps::Load,
                    }),
                    bind_groups: &group_refs,
                    vertex_buffers,
                    viewport: is_shadow.then(|| atlas.viewport(view_index)),
                    scissor: None,
                };

                match &draw.geometry {
                    DrawGeometry::Instanced {
                        mesh,
                        slot,
                        skin,
                        instance_start,
                        instance_count,
                        shadow_ranges_start,
                        shadow_ranges_count,
                    } => {
                        let (Some(mesh), FfiOption::Some(instances)) = (meshes.get(mesh), &self.instances) else {
                            continue;
                        };

                        let (instance_start, instance_count) = match is_shadow {
                            false => (*instance_start, *instance_count),
                            true if (view_index as u32) < *shadow_ranges_count => {
                                self.shadow_ranges[(*shadow_ranges_start + view_index as u32) as u64]
                            }
                            true => (0, 0),
                        };

                        if mesh.indices_count() == 0 || instance_count == 0 {
                            continue;
                        }

                        let [instance_start, instance_count] = instances.clamp_range(instance_start, instance_count);

                        let (mut vertex_buffer, index_buffer, indices, mut base_vertex) = match mesh.own_buffers() {
                            Some((vertex_buffer, index_buffer)) => (vertex_buffer, index_buffer, 0..mesh.indices_count(), 0),
                            None => {
                                let Some((vertex_buffer, index_buffer)) = mesh_buffers.get(slot.page as usize) else {
                                    continue;
                                };
                                let indices = slot.index_start as usize..slot.index_end() as usize;
                                (vertex_buffer, index_buffer, indices, slot.vertex_start as i32)
                            }
                        };

                        if *skin != NO_SKIN {
                            let skinned = self
                                .skins
                                .get(*skin as u64)
                                .and_then(|item| self.skinned_vertices.get(&item.entity))
                                .filter(|skinned| skinned.fits(mesh));
                            let Some(skinned) = skinned else {
                                continue;
                            };
                            vertex_buffer = skinned.vertices();
                            base_vertex = 0;
                        }

                        core.draw_indexed(
                            &pass(&[vertex_buffer, instances.buffer()]),
                            index_buffer,
                            indices,
                            base_vertex,
                            instance_start as usize..(instance_start + instance_count) as usize,
                        );
                    }
                    DrawGeometry::Batched {
                        batches_start,
                        batches_count,
                        shadow_ranges_start,
                        shadow_ranges_count,
                    } => {
                        let (FfiOption::Some(vertices), FfiOption::Some(indices), FfiOption::Some(identity)) =
                            (&self.batch_vertices, &self.batch_indices, &self.identity_instance)
                        else {
                            continue;
                        };

                        let (batches_start, batches_count) = match is_shadow {
                            false => (*batches_start, *batches_count),
                            true if (view_index as u32) < *shadow_ranges_count => {
                                self.batch_shadow_ranges[(*shadow_ranges_start + view_index as u32) as u64]
                            }
                            true => (0, 0),
                        };

                        let vertex_buffers = [vertices, identity.buffer()];
                        let pass = pass(&vertex_buffers);
                        let batches =
                            &self.vertex_batches.as_slice()[batches_start as usize..(batches_start + batches_count) as usize];
                        for &(index_start, index_count) in batches {
                            if index_count == 0 {
                                continue;
                            }

                            core.draw_indexed(
                                &pass,
                                indices,
                                index_start as usize..(index_start + index_count) as usize,
                                0,
                                0..1,
                            );
                        }
                    }
                }
            }
        }
    }

    fn composite_transparent(&mut self, ctx: &mut RenderPassCtx) {
        let core = ctx.render_api.core();
        let resources = ctx.world.resources();

        let (Some(current), Some(transparent)) = (
            resources.get::<CurrentRenderingResource>(),
            resources.get::<TransparentTargetResource>(),
        ) else {
            return;
        };

        if self.transparent_composite.is_none() {
            self.transparent_composite = FfiOption::Some(create_engine_shader(
                core,
                "shader_transparent_final.wgsl",
                include_str!("./assets/shader_transparent_final.wgsl"),
                GpuShaderDesc {
                    write_mask: GpuColorWrites::Color,
                    ..fullscreen_shader_desc(GpuBlendState::ALPHA_BLENDING)
                },
            ));
        }

        let FfiOption::Some(shader) = &self.transparent_composite else {
            return;
        };

        draw_fullscreen(
            core,
            "transparent composite",
            shader,
            current.target.texture(),
            GpuPassOps::Load,
            &[
                (0, texture_binding(transparent.texture.texture())),
                (1, GpuBinding::Sampler(transparent.texture.sampler())),
            ],
            None,
            0..1,
        );
    }

    #[cfg(test)]
    pub(crate) fn items(&self) -> &[MaterialItem] {
        &self.items
    }

    #[cfg(test)]
    pub(crate) fn logged(&self) -> &FfiIndexSet<AssetHandle<Material>> {
        &self.logged
    }
}

// (in camera, shadow view mask); unbounded items are visible everywhere
fn visibility(bounds: Option<Aabb>, camera: Option<&Frustum>, shadow_frusta: &[Frustum], shadow_views: u64) -> (bool, u64) {
    let Some(bounds) = bounds else {
        return (true, shadow_views);
    };

    let in_camera = camera.is_none_or(|camera| camera.intersects_aabb(&bounds));
    let shadow_mask = match shadow_views {
        0 => 0,
        _ => shadow_frusta
            .iter()
            .enumerate()
            .filter(|(_, frustum)| frustum.intersects_aabb(&bounds))
            .fold(0u64, |mask, (view, _)| mask | 1 << view),
    };

    (in_camera, shadow_mask & shadow_views)
}

// the template input decides the binding's dimension; data of another kind or a missing asset falls back to that kind's fallback
fn resolve_material_texture<'a>(
    render_api: &'a RenderApiResource,
    (textures, texture_arrays, cubemaps): (
        &'a AssetStorageResource<StandardTexture>,
        &'a AssetStorageResource<StandardTextureArray>,
        &'a AssetStorageResource<StandardCubemap>,
    ),
    input: Option<&MaterialInput>,
    value: Option<&MaterialDataValue>,
) -> (&'a GpuTexture, &'a GpuSampler) {
    let fallback = input.map(|input| input.texture_fallback).unwrap_or_default();

    match (input.map(|input| &input.default), value) {
        (Some(MaterialDataValue::TextureArray(_)), value) => {
            let resolved = match value {
                Some(MaterialDataValue::TextureArray(handle)) => texture_arrays.get(handle),
                _ => None,
            }
            .unwrap_or_else(|| render_api.fallback_texture_array(fallback));

            (resolved.texture(), resolved.sampler())
        }
        (Some(MaterialDataValue::Cubemap(_)), value) => {
            let resolved = match value {
                Some(MaterialDataValue::Cubemap(handle)) => cubemaps.get(handle),
                _ => None,
            }
            .unwrap_or_else(|| render_api.fallback_cubemap(fallback));

            (resolved.texture(), resolved.sampler())
        }
        (_, value) => {
            let resolved = match value {
                Some(MaterialDataValue::Texture(handle)) => textures.get(handle),
                _ => None,
            }
            .unwrap_or_else(|| render_api.fallback_texture(fallback));

            (resolved.texture(), resolved.sampler())
        }
    }
}

fn has_shadow_pass(template: &MaterialTemplate) -> bool {
    template.passes.iter().any(|pass| pass.target == MaterialPassTarget::Shadow)
}

// records the `filter`-matching `items` (the first at `items_start`) as the next instance range, returns its length
fn push_instance_write(
    writes: &mut FfiVec<InstanceWrite>,
    items: &[MaterialItem],
    items_start: usize,
    filter: InstanceFilter,
) -> u32 {
    let count = items.iter().filter(|item| filter.matches(item)).count() as u32;
    if count > 0 {
        writes.push(InstanceWrite {
            items_start: items_start as u32,
            items_end: (items_start + items.len()) as u32,
            filter,
        });
    }

    count
}

// a sorted material's batched mesh run of at least `MIN_INSTANCED_TRIANGLES` (triangles × items) is drawn instanced instead
fn keep_heavy_runs_instanced(items: &mut [MaterialItem], triangles_count: impl Fn(&AssetHandle<StandardMesh>) -> usize) {
    for chunk in items.chunk_by_mut(|a, b| a.material == b.material) {
        let batched_start = chunk.partition_point(|item| item.mesh.kind() < 1);
        let mut is_changed = false;

        for run in chunk[batched_start..].chunk_by_mut(|a, b| a.mesh.mesh() == b.mesh.mesh()) {
            let Some(triangles) = run[0].mesh.mesh().map(&triangles_count) else {
                continue;
            };
            if triangles * run.len() < MIN_INSTANCED_TRIANGLES {
                continue;
            }

            for item in run.iter_mut() {
                if let ItemMesh::GpuBatched(mesh) | ItemMesh::CpuBatchedMesh(mesh) = &item.mesh {
                    item.mesh = ItemMesh::Instanced(mesh.clone());
                }
            }
            is_changed = true;
        }

        if is_changed {
            chunk.sort_unstable_by(MaterialItem::cmp_sort_key);
        }
    }
}

// per material `(instanced, batched)` items; batched items that all share one mesh need no batch and join the instanced ones
fn split_material_chunks(items: &[MaterialItem]) -> impl Iterator<Item = (&[MaterialItem], &[MaterialItem])> {
    items.chunk_by(|a, b| a.material == b.material).map(|chunk| {
        let batched_start = chunk.partition_point(|item| item.mesh.kind() < 1);
        match is_single_mesh(&chunk[batched_start..]) {
            true => (chunk, &chunk[chunk.len()..]),
            false => chunk.split_at(batched_start),
        }
    })
}

fn is_single_mesh(items: &[MaterialItem]) -> bool {
    let mesh = items.first().and_then(|item| item.mesh.mesh());
    mesh.is_some() && items.iter().all(|item| item.mesh.mesh() == mesh)
}

fn contiguous_cpu_runs(writes: &[CpuBatchWrite]) -> impl Iterator<Item = &[CpuBatchWrite]> {
    writes.chunk_by(|a, b| a.end == b.start)
}

fn transform_vertex(mut vertex: StandardVertex, local_to_world: &Mat4x3<f32>) -> StandardVertex {
    vertex.position = local_to_world.transform_point(Vec3::from_array(vertex.position)).into_array();
    vertex.normal = local_to_world.transform_dir(Vec3::from_array(vertex.normal)).into_array();
    let [tx, ty, tz, handedness] = vertex.tangent;
    let [tx, ty, tz] = local_to_world.transform_dir(Vec3::new(tx, ty, tz)).into_array();
    vertex.tangent = [tx, ty, tz, handedness];

    vertex
}

#[repr(C)]
#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
struct BatchCursor {
    vertex: usize,
    index: usize,
}

// `items_start` is the index of `items[0]`, `instance_start` its instance; every batched item has one
fn batch_sources<'a>(
    items: &'a [MaterialItem],
    meshes: Option<&'a AssetStorageResource<StandardMesh>>,
    items_start: u32,
    instance_start: u32,
    is_visible: impl Fn(&MaterialItem) -> bool + 'a,
) -> impl Iterator<Item = BatchSource<'a>> + 'a {
    items
        .iter()
        .enumerate()
        .filter(move |(_, item)| is_visible(item))
        .filter_map(move |(i, item)| item.batch_source(meshes, items_start + i as u32, instance_start + i as u32))
}

// packs the sources into `batches` of at most `MAX_VERTEX_COUNT_PER_BATCH` vertices, returns `(batches_start, batches_count)`;
// sources past `capacity` are skipped and set `is_overflowing`
fn layout_vertex_batches<'a>(
    batches: &mut FfiVec<(u32, u32)>,
    cursor: &mut BatchCursor,
    capacity: BatchCursor,
    is_overflowing: &mut bool,
    sources: impl Iterator<Item = BatchSource<'a>>,
    write: &mut impl FnMut(BatchSource<'a>, BatchCursor),
) -> (u32, u32) {
    let batches_start = batches.len() as u32;
    let mut batch_vertex_count = 0;

    for source in sources {
        let (vertex_count, index_count) = source.counts();
        if cursor.vertex + vertex_count > capacity.vertex || cursor.index + index_count > capacity.index {
            *is_overflowing = true;
            continue;
        }

        let is_first = batches.len() as u32 == batches_start;
        if is_first || batch_vertex_count + vertex_count > MAX_VERTEX_COUNT_PER_BATCH {
            batches.push((cursor.index as u32, 0));
            batch_vertex_count = 0;
        }

        write(source, *cursor);

        let last = batches.len() - 1;
        batches[last].1 += index_count as u32;
        batch_vertex_count += vertex_count;
        cursor.vertex += vertex_count;
        cursor.index += index_count;
    }

    (batches_start, batches.len() as u32 - batches_start)
}

impl RenderFeature for MaterialRenderFeature {
    fn add_passes(
        &mut self,
        world: WorldDataMut,
        _imm: ImmutableResourcesHolderRef,
        _thread_pool: ThreadPoolAccess,
        passes: &mut RenderPassWriter<Self>,
    ) {
        self.items.clear();
        self.skins.clear();
        self.skin_matrices.clear();
        self.skinned_entities.clear();

        let (mut res, entities, _) = world.into_tuple_mut();
        let render_api = res.get::<RenderApiResource>().map(RenderApiResource::clone);

        if let Some(render_api) = &render_api {
            self.apply_batching_mode(&mut res, render_api);
        }
        self.gather(&res, &entities);

        if let Some(render_api) = &render_api {
            Self::upload_material_changes(&mut res, &self.items, render_api);
            render_api.defragment_meshes(MAX_DEFRAG_VERTICES_PER_FRAME);
            self.skin_meshes(render_api, res.get::<AssetStorageResource<StandardMesh>>());
            self.upload_geometry(render_api, res.get::<AssetStorageResource<StandardMesh>>());
        } else {
            self.geometry.clear();
        }

        let has_transparent = self.collect_draws(&res, render_api.is_some());

        self.items.clear();

        if render_api.is_none() {
            return;
        }

        for i in 0..self.draws.len() as usize {
            let order = self.draws[i as u64].order;

            if i == 0 || self.draws[(i - 1) as u64].order != order {
                passes.add(order, move |this, ctx| this.draw_order(order, ctx));
            }
        }

        if has_transparent {
            passes.add(RENDER_ORDER_TRANSPARENT_COMPOSITE, |this, ctx| {
                this.composite_transparent(ctx)
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use aphyn_asset_storage::{AssetHandle, AssetStorageResource};
    use aphyn_ecs::*;
    use aphyn_math::Mat4x4;
    use aphyn_render::{Material, MaterialData, MaterialTemplate};
    use aphyn_transform::GlobalTransform;
    use aphyn_utils::index_version_collection::VersionIndex;

    use super::*;
    use crate::*;

    fn handle<T>(index: u64) -> AssetHandle<T> {
        AssetHandle::new(VersionIndex { index, version: 1 })
    }

    fn spawn(world: &mut WorldData, material: AssetHandle<Material>, instanced: bool, batched: bool) {
        let mut data = world.as_mut();
        let mut entities = data.entities_mut();
        let e = entities.create_entity();
        if instanced {
            entities.add_component(e, MeshComponent { mesh: handle(1) }).ok().unwrap();
        }
        if batched {
            entities.add_component(e, BatchedMeshComponent::default()).ok().unwrap();
        }
        entities.add_component(e, MaterialComponent { material }).ok().unwrap();
        entities.add_component(e, GlobalTransform::IDENTITY).ok().unwrap();
    }

    fn feature(render: &RenderFeatureRegistry) -> &MaterialRenderFeature {
        render.feature::<MaterialRenderFeature>(RENDER_FEATURE_MATERIAL)
    }

    fn item(template: u64, material: u64, mesh: Option<u64>, batched: &BatchedMeshComponent) -> MaterialItem {
        MaterialItem {
            template: handle(template),
            material: handle(material),
            mesh: match mesh {
                Some(mesh) => ItemMesh::Instanced(handle(mesh)),
                None => ItemMesh::CpuBatched(batched),
            },
            slot: MeshSlot::default(),
            local_to_world: Mat4x3::IDENTITY,
            in_camera: true,
            shadow_mask: 0,
        }
    }

    #[test]
    fn items_sort_by_template_material_kind_mesh() {
        let b = &BatchedMeshComponent::default();
        let mut items = [
            item(1, 5, None, b),
            item(1, 5, Some(11), b),
            item(0, 6, Some(10), b),
            item(1, 4, Some(10), b),
            item(1, 5, Some(10), b),
            item(0, 6, None, b),
        ];

        items.sort_unstable_by(MaterialItem::cmp_sort_key);

        let keys: Vec<_> = items
            .iter()
            .map(|item| {
                (
                    item.template.index().index,
                    item.material.index().index,
                    item.mesh.mesh().map(|mesh| mesh.index().index),
                )
            })
            .collect();
        assert_eq!(
            keys,
            [
                (0, 6, Some(10)),
                (0, 6, None),
                (1, 4, Some(10)),
                (1, 5, Some(10)),
                (1, 5, Some(11)),
                (1, 5, None),
            ]
        );
    }

    #[test]
    fn materials_without_template_or_gpu_are_logged_once() {
        let mut templates = AssetStorageResource::<MaterialTemplate>::new();
        let template = templates.insert(MaterialTemplate::default());

        let mut materials = AssetStorageResource::<Material>::new();
        let unbuilt = materials.insert(Material::new(template, MaterialData::new()));
        let orphan = materials.insert(Material::new(handle(42), MaterialData::new()));

        let mut world = WorldData::default();
        {
            let mut data = world.as_mut();
            let mut resources = data.resources_mut();
            resources.insert(templates);
            resources.insert(materials);
        }
        spawn(&mut world, handle(77), true, false);
        spawn(&mut world, unbuilt.clone(), true, true);
        spawn(&mut world, orphan.clone(), false, true);
        spawn(&mut world, orphan.clone(), true, false);

        let mut render = RenderFeatureRegistry::default();
        assert!(render.add_feature(RENDER_FEATURE_MATERIAL, MaterialRenderFeature::default()));

        for _ in 0..2 {
            render.collect_passes(&mut world, ThreadPoolAccess::single_threaded(), None);
            assert!(render.pass_entries().is_empty());
            assert!(feature(&render).items().is_empty());
        }

        let logged = feature(&render).logged();
        assert_eq!(logged.len(), 2);
        assert!(logged.contains(&unbuilt));
        assert!(logged.contains(&orphan));
    }

    #[test]
    fn visibility_culls_per_frustum() {
        use aphyn_math::{Aabb, Frustum, Vec3, orthographic_proj_matrix, perspective_proj_matrix};

        let camera = Frustum::from_world_to_clip(&perspective_proj_matrix(1.5, 0.1, 100.0, 1.0));
        // a light box around the origin, reaching behind the camera
        let light = Frustum::from_world_to_clip(
            &(orthographic_proj_matrix(20.0, 0.0, 40.0, 1.0) * Mat4x4::offset(Vec3::new(0.0, 0.0, 20.0))),
        );
        let far_light = Frustum::from_world_to_clip(
            &(orthographic_proj_matrix(2.0, 0.0, 2.0, 1.0) * Mat4x4::offset(Vec3::new(500.0, 0.0, 0.0))),
        );
        let shadows = [light, far_light];
        let cube = |z: f32| Some(Aabb::new(Vec3::new(-0.5, -0.5, z - 0.5), Vec3::new(0.5, 0.5, z + 0.5)));

        assert_eq!(visibility(cube(5.0), Some(&camera), &shadows, 0b11), (true, 0b01));
        assert_eq!(
            visibility(cube(-5.0), Some(&camera), &shadows, 0b11),
            (false, 0b01),
            "off-screen caster"
        );
        assert_eq!(visibility(cube(-50.0), Some(&camera), &shadows, 0b11), (false, 0));
        assert_eq!(
            visibility(cube(-5.0), Some(&camera), &shadows, 0),
            (false, 0),
            "no shadow pass"
        );
        assert_eq!(
            visibility(cube(-5.0), None, &shadows, 0b11),
            (true, 0b01),
            "no camera, no camera culling"
        );
        assert_eq!(visibility(None, Some(&camera), &shadows, 0b11), (true, 0b11), "unbounded");
    }

    #[test]
    fn unloaded_meshes_are_not_culled() {
        let mut templates = AssetStorageResource::<MaterialTemplate>::new();
        let template = templates.insert(MaterialTemplate::default());
        let mut materials = AssetStorageResource::<Material>::new();
        let material = materials.insert(Material::new(template, MaterialData::new()));

        let mut world = WorldData::default();
        {
            let mut data = world.as_mut();
            let mut resources = data.resources_mut();
            resources.insert(templates);
            resources.insert(materials);
        }
        spawn(&mut world, material, true, true);

        let mut feature = MaterialRenderFeature::default();
        let (res, entities, _) = world.as_mut().into_tuple_mut();
        feature.gather(&res, &entities);

        assert_eq!(feature.items().len(), 2);
        assert!(feature.items().iter().all(|item| item.in_camera));
    }

    #[test]
    fn skinned_items_get_their_own_instanced_runs() {
        let b = &BatchedMeshComponent::default();
        let skinned = |skin: u32| MaterialItem {
            mesh: ItemMesh::Skinned { mesh: handle(10), skin },
            ..item(0, 5, Some(10), b)
        };
        let mut items = [skinned(1), item(0, 5, Some(10), b), skinned(0), item(0, 5, Some(10), b)];

        items.sort_unstable_by(MaterialItem::cmp_sort_key);

        let (instanced, batched) = split_material_chunks(&items).next().unwrap();
        assert!(batched.is_empty());
        let runs: Vec<_> = instanced
            .chunk_by(|a, b| a.mesh.instance_key() == b.mesh.instance_key())
            .map(|run| (run.len(), run[0].mesh.skin()))
            .collect();
        assert_eq!(runs, [(1, 0), (1, 1), (2, NO_SKIN)]);
    }

    #[test]
    fn items_sort_vertex_batched_last() {
        let b = &BatchedMeshComponent::default();
        let mut items = [
            item(0, 1, None, b),
            item(0, 1, Some(3), b),
            item(0, 1, Some(2), b),
            item(0, 1, Some(4), b),
        ];
        items[0].mesh = ItemMesh::CpuBatched(b);
        items[2].mesh = ItemMesh::GpuBatched(handle(2));
        items[3].mesh = ItemMesh::CpuBatchedMesh(handle(4));

        items.sort_unstable_by(MaterialItem::cmp_sort_key);

        let kinds: Vec<_> = items.iter().map(|item| item.mesh.kind()).collect();
        assert_eq!(kinds, [0, 1, 1, 1]);
    }

    const UNLIMITED: BatchCursor = BatchCursor {
        vertex: usize::MAX / 2,
        index: usize::MAX / 2,
    };

    fn gpu_source(vertex_count: u32, index_count: u32) -> BatchSource<'static> {
        BatchSource::Gpu {
            slot: MeshSlot {
                page: 0,
                vertex_start: 0,
                vertex_count,
                index_start: 0,
                index_count,
            },
            instance_index: 0,
        }
    }

    #[test]
    fn vertex_batches_are_capped() {
        let vertex_count = MAX_VERTEX_COUNT_PER_BATCH as u32 / 2;
        let sources = || std::iter::repeat_n(gpu_source(vertex_count, 3), 5);

        let mut batches = FfiVec::new();
        let mut cursor = BatchCursor::default();
        let mut is_overflowing = false;
        let mut written = Vec::new();
        let range = layout_vertex_batches(
            &mut batches,
            &mut cursor,
            UNLIMITED,
            &mut is_overflowing,
            sources(),
            &mut |_, at: BatchCursor| written.push((at.vertex, at.index)),
        );

        assert_eq!(range, (0, 3));
        assert_eq!(batches.as_slice(), [(0, 6), (6, 6), (12, 3)]);
        assert_eq!(written[1], (MAX_VERTEX_COUNT_PER_BATCH / 2, 3));
        assert_eq!((cursor.vertex, cursor.index), (MAX_VERTEX_COUNT_PER_BATCH / 2 * 5, 15));
        assert!(!is_overflowing);

        let range = layout_vertex_batches(
            &mut batches,
            &mut cursor,
            UNLIMITED,
            &mut is_overflowing,
            std::iter::empty(),
            &mut |_, _| {},
        );
        assert_eq!(range, (3, 0));
    }

    #[test]
    fn cpu_runs_split_where_a_range_is_left_to_the_gpu_copy() {
        let write = |item_index, start: (usize, usize), end: (usize, usize)| CpuBatchWrite {
            item_index,
            start: BatchCursor {
                vertex: start.0,
                index: start.1,
            },
            end: BatchCursor {
                vertex: end.0,
                index: end.1,
            },
        };
        let writes = [
            write(0, (0, 0), (4, 6)),
            write(1, (4, 6), (8, 12)),
            write(3, (10, 15), (14, 21)),
        ];

        let runs: Vec<Vec<u32>> = contiguous_cpu_runs(&writes)
            .map(|run| run.iter().map(|write| write.item_index).collect())
            .collect();

        assert_eq!(runs, [vec![0, 1], vec![3]]);
    }

    #[test]
    fn instance_writes_count_the_matching_items() {
        let b = &BatchedMeshComponent::default();
        let mut items = [item(0, 1, Some(2), b), item(0, 1, Some(2), b), item(0, 1, Some(2), b)];
        items[0].shadow_mask = 0b10;
        items[1].in_camera = false;

        let mut writes = FfiVec::new();
        assert_eq!(push_instance_write(&mut writes, &items, 5, InstanceFilter::Camera), 2);
        assert_eq!(push_instance_write(&mut writes, &items, 5, InstanceFilter::ShadowView(0)), 0);
        assert_eq!(push_instance_write(&mut writes, &items, 5, InstanceFilter::ShadowView(1)), 1);
        assert_eq!(writes.len(), 2, "empty ranges are not recorded");
        let first = writes.as_slice()[0];
        assert_eq!((first.items_start, first.items_end), (5, 8));
    }

    #[test]
    fn vertex_batches_skip_sources_past_the_capacity() {
        let vertices = [StandardVertex::default(); 4];
        let indices = [0u32, 1, 2, 2, 3, 0];
        let matrix = Mat4x3::IDENTITY;
        let cpu = BatchSource::Cpu {
            item_index: 0,
            vertices: &vertices,
            indices: &indices,
            local_to_world: &matrix,
        };
        let sources = [gpu_source(4, 6), cpu, gpu_source(1, 3)];

        let mut batches = FfiVec::new();
        let mut cursor = BatchCursor::default();
        let mut is_overflowing = false;
        let mut written = Vec::new();
        let capacity = BatchCursor { vertex: 6, index: 100 };
        layout_vertex_batches(
            &mut batches,
            &mut cursor,
            capacity,
            &mut is_overflowing,
            sources.into_iter(),
            &mut |source, at| written.push((matches!(source, BatchSource::Gpu { .. }), at)),
        );

        assert!(is_overflowing);
        assert_eq!(
            written,
            [
                (true, BatchCursor { vertex: 0, index: 0 }),
                (true, BatchCursor { vertex: 4, index: 6 })
            ],
            "the CPU source does not fit, the next one does"
        );
        assert_eq!(batches.as_slice(), [(0, 9)]);
    }

    #[test]
    fn batch_sources_give_every_batched_item_its_instance() {
        let b = &BatchedMeshComponent::default();
        let mut items = [item(0, 1, None, b), item(0, 1, None, b), item(0, 1, None, b)];
        items[0].mesh = ItemMesh::GpuBatched(handle(2));
        items[1].in_camera = false;
        items[2].mesh = ItemMesh::GpuBatched(handle(3));

        let instances: Vec<_> = batch_sources(&items, None, 0, 10, |item| item.in_camera)
            .map(|source| match source {
                BatchSource::Gpu { instance_index, .. } => Some(instance_index),
                BatchSource::Cpu { .. } => None,
            })
            .collect();

        assert_eq!(instances, [Some(10), Some(12)]);
    }

    #[test]
    fn batching_templates_gather_vertex_batched_items() {
        let mut templates = AssetStorageResource::<MaterialTemplate>::new();
        let template = templates.insert(MaterialTemplate {
            should_use_vertex_batching: true,
            ..Default::default()
        });
        let mut materials = AssetStorageResource::<Material>::new();
        let material = materials.insert(Material::new(template, MaterialData::new()));

        let mut world = WorldData::default();
        {
            let mut data = world.as_mut();
            let mut resources = data.resources_mut();
            resources.insert(templates);
            resources.insert(materials);
        }
        spawn(&mut world, material, true, true);

        let mut feature = MaterialRenderFeature::default();
        let (res, entities, _) = world.as_mut().into_tuple_mut();
        feature.gather(&res, &entities);

        // the unloaded mesh can't be batched, so it stays instanced
        let kinds: Vec<_> = feature.items().iter().map(|item| item.mesh.kind()).collect();
        assert_eq!(kinds, [0, 1]);
        assert!(matches!(feature.items()[1].mesh, ItemMesh::CpuBatched(_)));
    }

    fn split_lens(items: &[MaterialItem]) -> Vec<(usize, usize)> {
        split_material_chunks(items)
            .map(|(instanced, batched)| (instanced.len(), batched.len()))
            .collect()
    }

    #[test]
    fn batched_items_of_one_mesh_are_instanced() {
        let b = &BatchedMeshComponent::default();
        let mut items = [
            item(0, 1, Some(5), b),
            item(0, 1, Some(2), b),
            item(0, 1, Some(2), b),
            item(0, 3, Some(2), b),
        ];
        items[1].mesh = ItemMesh::GpuBatched(handle(2));
        items[2].mesh = ItemMesh::GpuBatched(handle(2));
        items[3].mesh = ItemMesh::CpuBatchedMesh(handle(2));

        assert_eq!(split_lens(&items), [(3, 0), (1, 0)], "a single item counts too");
        let runs: Vec<_> = items[..3]
            .chunk_by(|a, b| a.mesh.mesh() == b.mesh.mesh())
            .map(<[_]>::len)
            .collect();
        assert_eq!(runs, [1, 2]);
    }

    #[test]
    fn batched_items_of_several_meshes_stay_batched() {
        let b = &BatchedMeshComponent::default();
        let mut items = [item(0, 1, Some(5), b), item(0, 1, Some(2), b), item(0, 1, Some(3), b)];
        items[1].mesh = ItemMesh::GpuBatched(handle(2));
        items[2].mesh = ItemMesh::CpuBatchedMesh(handle(3));

        assert_eq!(split_lens(&items), [(1, 2)]);
    }

    #[test]
    fn batched_mesh_components_keep_the_material_batched() {
        let b = &BatchedMeshComponent::default();
        let mut items = [item(0, 1, Some(2), b), item(0, 1, None, b), item(0, 4, None, b)];
        items[0].mesh = ItemMesh::GpuBatched(handle(2));
        items.sort_unstable_by(MaterialItem::cmp_sort_key);

        assert_eq!(split_lens(&items), [(0, 2), (0, 1)]);
    }

    fn gpu_batched(material: u64, mesh: u64) -> MaterialItem {
        MaterialItem {
            mesh: ItemMesh::GpuBatched(handle(mesh)),
            ..item(0, material, Some(mesh), &BatchedMeshComponent::default())
        }
    }

    // mesh `n` has `n` triangles
    fn keep_heavy(items: &mut [MaterialItem]) {
        items.sort_unstable_by(MaterialItem::cmp_sort_key);
        keep_heavy_runs_instanced(items, |mesh| mesh.index().index as usize);
    }

    #[test]
    fn heavy_batched_runs_stay_instanced() {
        let mut items = [
            gpu_batched(1, 100),
            gpu_batched(1, 2),
            gpu_batched(1, 100),
            gpu_batched(1, 3),
            gpu_batched(1, 100),
            gpu_batched(1, 100),
            gpu_batched(1, 100),
        ];
        keep_heavy(&mut items);

        assert_eq!(split_lens(&items), [(5, 2)]);
        assert!(items[..5].iter().all(|item| matches!(item.mesh, ItemMesh::Instanced(_))));
        assert!(items[5..].iter().all(|item| matches!(item.mesh, ItemMesh::GpuBatched(_))));
    }

    #[test]
    fn heavy_runs_start_at_the_threshold() {
        let threshold = MIN_INSTANCED_TRIANGLES as u64;
        let mut items = [gpu_batched(1, threshold), gpu_batched(1, threshold - 1), gpu_batched(1, 2)];
        keep_heavy(&mut items);

        let instanced: Vec<_> = items
            .iter()
            .filter(|item| item.mesh.kind() == 0)
            .map(|item| item.mesh.mesh().unwrap().index().index)
            .collect();
        assert_eq!(instanced, [threshold]);
        assert_eq!(split_lens(&items), [(1, 2)]);
    }

    #[test]
    fn a_single_light_run_left_is_instanced() {
        let mut items = [gpu_batched(1, 2), gpu_batched(1, 500), gpu_batched(1, 2)];
        keep_heavy(&mut items);

        assert_eq!(split_lens(&items), [(3, 0)]);
        let runs: Vec<_> = items
            .chunk_by(|a, b| a.mesh.mesh() == b.mesh.mesh())
            .map(<[_]>::len)
            .collect();
        assert_eq!(
            runs,
            [1, 2],
            "the promoted run comes first, the leftover run joins the instanced ones"
        );
    }

    #[test]
    fn batched_mesh_components_are_never_instanced() {
        let b = &BatchedMeshComponent::default();
        let mut items = [item(0, 1, None, b), gpu_batched(1, 500), gpu_batched(1, 2)];
        items.sort_unstable_by(MaterialItem::cmp_sort_key);
        keep_heavy_runs_instanced(&mut items, |_| MIN_INSTANCED_TRIANGLES);

        assert_eq!(split_lens(&items), [(2, 1)]);
        assert!(matches!(items[2].mesh, ItemMesh::CpuBatched(_)));
    }

    #[test]
    fn feature_is_send_sync() {
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<MaterialRenderFeature>();
    }
}
