//! # aphyn_render
//!
//! The low-level rendering foundation of the engine. It wraps the GPU API of `aphyn_render_core`
//! in an ECS resource, and defines the mesh, texture, shader, material template and material assets,
//! the vertex and instance formats, and the light description that the rest of the rendering stack
//! draws with.
//! All GPU work goes through `aphyn_render_core`; this crate never names the graphics backend.
//!
//! # How to use
//!
//! The engine inserts a single [`RenderApiResource`] into the world when the window is created, so
//! application code never constructs one itself — it pulls the resource out of the world and asks
//! it to build GPU resources: meshes, textures, shaders and materials. Meshes, textures and shaders
//! carry optional serializable *asset metadata* describing how they were made.
//! Code that needs the GPU API directly (its own shaders, textures, and passes) gets it with
//! [`core`](RenderApiResource::core), which returns the `aphyn_render_core::RenderApiNew` the
//! resource draws with.
//!
//! #### Uploading a mesh to the GPU
//!
//! Turn a vertex list and a `u32` index list into a [`StandardMesh`] that lives in GPU memory. The
//! [`MeshBatchingMode`] passed to `create_mesh` picks where, and with it how `aphyn_render_features`
//! batches the mesh:
//!
//! - [`Cpu`](MeshBatchingMode::Cpu) (the default): the mesh owns a vertex and an index buffer
//!   ([`own_buffers`](StandardMesh::own_buffers)); batches are transformed on the CPU from its RAM copy.
//! - [`Gpu`](MeshBatchingMode::Gpu): the mesh lives in one of the [`MESH_ARENA_PAGES`] pages of the
//!   [`MeshArena`] the resource owns, each a shared vertex buffer and a shared index buffer.
//!   [`arena_location`](StandardMesh::arena_location) is its `(page, slot)`, whose [`MeshSlot`] (page,
//!   vertex and index ranges, indices relative to the first vertex) the arena resolves
//!   ([`mesh_arena`](RenderApiResource::mesh_arena)`().slot(page, id)`); the slot is freed when the mesh
//!   drops. A mesh goes into the first page with room for it; one that would push the buffers of every
//!   page past [`MAX_MESH_BUFFER_BYTES`] is logged and gets an empty slot. Batches are copied and
//!   transformed on the GPU.
//!
//! The world's [`MeshBatchingResource`] holds the global mode: the mesh loaders of `aphyn_asset_loading`
//! create meshes in it, and the material feature of `aphyn_render_features` converts every loaded mesh
//! with [`convert_mesh`](RenderApiResource::convert_mesh) when it changes. Every mesh keeps a RAM copy of
//! its vertices and indices ([`vertices`](StandardMesh::vertices), [`indices`](StandardMesh::indices)) in
//! both modes, so a conversion re-uploads it without reading the asset file. It also keeps the
//! local-space [`Aabb`](aphyn_math::Aabb) of its vertex positions ([`aabb`](StandardMesh::aabb), a zero box
//! at the origin for an empty mesh), which frustum culling uses. Most code reaches the resource through
//! the world it is running in:
//!
//! ```ignore
//! use aphyn_render::{MeshBatchingMode, RenderApiResource, StandardVertex};
//!
//! // `render_api` is the `&RenderApiResource` the engine inserted into the world.
//! let vertex = |position: [f32; 3], uv: [f32; 2]| StandardVertex {
//!     position,
//!     normal: [0.0, 0.0, 1.0],
//!     tangent: [1.0, 0.0, 0.0, 1.0],
//!     color: [1.0; 4],
//!     uv,
//! };
//! let vertices = [
//!     vertex([-0.5, -0.5, 0.0], [0.0, 1.0]),
//!     vertex([ 0.5, -0.5, 0.0], [1.0, 1.0]),
//!     vertex([ 0.0,  0.5, 0.0], [0.5, 0.0]),
//! ];
//! let indices = [0u32, 1, 2];
//!
//! // No asset metadata: the mesh was not loaded from an asset file.
//! let mut mesh = render_api.create_mesh(MeshBatchingMode::Cpu, &vertices, &indices, None);
//!
//! // Same handle and data, now in the GPU-batched mesh arena.
//! render_api.convert_mesh(&mut mesh, MeshBatchingMode::Gpu);
//!
//! // New positions for the same 3 vertices; `None` keeps the indices.
//! let moved = vertices.map(|v| StandardVertex { position: [v.position[0], v.position[1], 1.0], ..v });
//! assert!(render_api.update_mesh(&mut mesh, &moved, None));
//! ```
//!
//! [`update_mesh`](RenderApiResource::update_mesh) overwrites a mesh's data in place: all of its
//! vertices, and all of its indices when given. The counts cannot change, and every new index must be
//! below the vertex count; otherwise it returns `false` and leaves the mesh as it was. The new data is
//! written into the mesh's existing storage (its own buffers, or its arena slot, which keeps its page
//! and range), and the RAM copy, the AABB and a skin's [`joint_bounds`](StandardMeshSkin::joint_bounds)
//! are refreshed with it. The skin itself and the asset metadata are kept. GPU writes go after the
//! commands already recorded, so draws recorded before the update still see the old data.
//!
//! #### Skinned meshes
//!
//! [`create_skinned_mesh`](RenderApiResource::create_skinned_mesh) also takes a
//! [`StandardMeshSkinData`]: one [`StandardSkinVertex`] (4 joint indices and weights) per vertex, an
//! inverse bind matrix per joint (bind-pose mesh space to joint space) and the joint names. The mesh
//! keeps it as a [`StandardMeshSkin`] ([`skin`](StandardMesh::skin)). Weights are sanitized on the way
//! in ([`StandardSkinVertex::sanitized`]): weights of joints past the joint count are dropped, the rest
//! sum to 1, and a vertex left without weight follows joint 0. A skin whose vertex count differs from
//! the mesh's is logged and dropped. The skin also keeps, per joint, the mesh-space bounds of the
//! vertices that joint influences ([`joint_bounds`](StandardMeshSkin::joint_bounds)), so a renderer can
//! bound the deformed mesh from the joint matrices alone.
//!
//! Deforming is a compute pass: [`create_skinned_vertices`](RenderApiResource::create_skinned_vertices)
//! makes the per-instance output ([`SkinnedVertices`]), and [`skin_mesh`](RenderApiResource::skin_mesh)
//! writes `Σ weight · joint_matrices[joint]` applied to every vertex into
//! [`SkinnedVertices::vertices`], a `StandardVertex` buffer drawn with the mesh's index buffer and
//! `base_vertex` 0. `aphyn_render_features` does this for entities with a `SkinnedMeshComponent`.
//!
//! ```ignore
//! use aphyn_math::Mat4x3;
//! use aphyn_render::{MeshBatchingMode, StandardMeshSkinData, StandardSkinVertex};
//!
//! // `vertices` and `indices` as above, every vertex fully bound to joint 0
//! let skin = StandardMeshSkinData {
//!     vertices: vec![StandardSkinVertex { joints: [0; 4], weights: [1.0, 0.0, 0.0, 0.0] }; vertices.len()],
//!     inverse_bind_matrices: vec![Mat4x3::IDENTITY],
//!     joint_names: vec!["root".into()],
//! };
//! let mesh = render_api.create_skinned_mesh(MeshBatchingMode::Cpu, &vertices, &indices, skin, None);
//!
//! let skinned = render_api.create_skinned_vertices(&mesh).unwrap();
//! // per joint: the joint's world matrix times its inverse bind matrix
//! render_api.skin_mesh(&mesh, &[Mat4x3::offset(aphyn_math::Vec3::new(0.0, 1.0, 0.0))], &skinned);
//! ```
//!
//! #### Uploading a texture to the GPU
//!
//! Upload raw pixel bytes as a [`StandardTexture`]. The [`FilterMode`] selects how the texture is
//! sampled; the dimensions are `[width, height]` in pixels. The
//! [`StandardTextureAssetMetadata`] picks the [`StandardTextureFormat`] (linear, sRGB, HDR, or depth)
//! and whether mipmaps are generated:
//!
//! ```ignore
//! use aphyn_render::{FilterMode, RenderApiResource, StandardTextureAssetMetadata};
//!
//! // `rgba` holds `width * height * 4` bytes; sources with fewer channels are padded to RGBA.
//! let texture = render_api.create_texture(
//!     FilterMode::Linear,
//!     [width, height],
//!     &rgba,
//!     StandardTextureAssetMetadata { should_generate_mipmaps: true, ..Default::default() },
//! );
//! ```
//!
//! A [`StandardTexture`] is a core texture plus its own sampler; [`texture`](StandardTexture::texture)
//! and [`sampler`](StandardTexture::sampler) return them for binding in custom passes. [`Clone`] is
//! shallow: the clone names the same GPU texture and has the same [`id`](StandardTexture::id).
//! [`clear_color_target`] clears a color texture to a color, and
//! [`generate_mipmaps`](RenderApiResource::generate_mipmaps) refills mip levels `1..` of any color
//! core texture from its level 0 (e.g. after drawing into it), with a compute downsampler for
//! `Rgba16Float` and `Rgba8Unorm` and a raster fill for the other formats.
//!
//! [`StandardTextureArray`] and [`StandardCubemap`] are the layered forms: a 2D array of same-sized
//! layers ([`create_texture_array`](RenderApiResource::create_texture_array), one data slice per layer)
//! and a cube map of six square faces ([`create_cubemap`](RenderApiResource::create_cubemap), faces in
//! the order +X, -X, +Y, -Y, +Z, -Z, which are its layers 0..6). Their metadata
//! ([`StandardTextureArrayAssetMetadata`], [`StandardCubemapAssetMetadata`]) has the same `format` and
//! `should_generate_mipmaps` fields plus a [`StandardTextureFilter`] (`Nearest` by default), which the
//! asset loaders turn into the sampler's [`FilterMode`]. Mipmaps are generated per layer: each layer (or
//! face) downsamples only itself, so cube faces get no seam filtering.
//!
//! #### Shaders
//!
//! A [`Shader`] is the asset form of a core `GpuShader`: the shader plus its optional
//! [`ShaderAssetMetadata`] (the key of the `.wgsl` file and the `GpuShaderDesc` pipeline state).
//! [`create_shader`](RenderApiResource::create_shader) takes already composed WGSL. The source must
//! have `vs_main` / `fs_main` entry points; creation returns `None` (and prints the error) when the
//! WGSL is invalid or the fragment inputs don't match the vertex outputs:
//!
//! ```ignore
//! use aphyn_render::*;
//!
//! let code = WgslComposer::with_engine_libraries().compose("shaders/water.wgsl", source, &[]).unwrap();
//! let shader = render_api.create_shader("shaders/water.wgsl", &code, GpuShaderDesc::default(), None).unwrap();
//! ```
//!
//! A [`ComputeShader`] is the same for a core `GpuComputeShader`, with [`ComputeShaderAssetMetadata`]
//! holding only the `.wgsl` key. [`create_compute_shader`](RenderApiResource::create_compute_shader)
//! needs a `cs_main` compute entry point. There is no dispatch wrapper: pass
//! [`shader`](ComputeShader::shader) to core's `dispatch` through [`core`](RenderApiResource::core):
//!
//! ```ignore
//! use aphyn_render::*;
//!
//! let code = WgslComposer::with_engine_libraries().compose("shaders/particles.wgsl", source, &[]).unwrap();
//! let particles = render_api.create_compute_shader("shaders/particles.wgsl", &code, None).unwrap();
//!
//! render_api.core().dispatch(&GpuComputePass {
//!     label: Some("particles"),
//!     shader: particles.shader(),
//!     bind_groups: &[&[(0, GpuBinding::VertexBuffer(instances.buffer()))]],
//!     workgroups: [instances.len().div_ceil(particles.shader().workgroup_size()[0]), 1, 1],
//! });
//! ```
//!
//! #### Material templates
//!
//! A [`MaterialTemplate`] is an asset without code. Its `inputs` map an input name to a
//! [`MaterialInput`]: the default [`MaterialDataValue`] and, for textures, the
//! [`MaterialTextureFallback`] bound when the material's handle is empty or unresolved. [`MaterialInput::texture`],
//! [`MaterialInput::texture_array`] and [`MaterialInput::cubemap`] create a texture input of each kind with an empty handle. Its `passes`
//! are [`MaterialTemplatePass`]es: a [`Shader`] handle, an absolute `u64` order (the render pass
//! orders of `aphyn_render_features`), a [`MaterialPassTarget`] (`Main`, `Transparent`, `Shadow`: depth only, repeated per shadow map tile,
//! or `DepthNormals`: the view's depth plus the scene normals texture), and the
//! pass's mapping from inputs to the shader: a [`MaterialValueBinding`] puts an `F32` / `Vec4` / `Color` input
//! into the named member of the uniform (or read-only storage) buffer at `(group, binding)`, a
//! [`MaterialTextureBinding`] binds a texture input's texture and optionally its sampler. The binding must be
//! declared with the input's view dimension and a float sample type: `texture_2d<f32>` for `Texture`,
//! `texture_2d_array<f32>` for `TextureArray`, `texture_cube<f32>` for `Cubemap`; otherwise the pass is
//! printed and disabled. Group 0
//! belongs to the engine (camera, lights and shadows, see [`StandardGlobalBindings`]); material inputs use
//! groups 1 and up. `skip_frustum_culling` (default `false`) draws the template's meshes without
//! frustum culling, for geometry that is not in world space (the built-in UI templates set it).
//! `should_use_vertex_batching` (default `false`, set by every built-in template) makes
//! `aphyn_render_features` merge the template's meshes per material into vertex batches, copied and
//! transformed on the GPU and drawn with one call each, instead of instanced draws; batched draws pass an
//! identity instance matrix and world-space vertices. A material whose meshes to batch are all the same mesh
//! is still drawn instanced (local-space vertices, real instance matrices), so the passes must handle both:

//!
//! ```
//! use aphyn_asset_storage::AssetHandle;
//! use aphyn_math::Color;
//! use aphyn_render::*;
//!
//! let mut template = MaterialTemplate::default();
//! template.inputs.insert("color".into(), MaterialInput::new(MaterialDataValue::Color(Color::WHITE)));
//! template.passes.push(MaterialTemplatePass {
//!     shader: AssetHandle::EMPTY, // the `Shader` asset of this pass
//!     order: 5_000_000,
//!     target: MaterialPassTarget::Main,
//!     values: vec![MaterialValueBinding { input: "color".into(), group: 1, binding: 0, member: "color".into() }].into(),
//!     ..Default::default()
//! });
//! ```
//!
//! #### Materials
//!
//! A [`Material`] references its template and holds a [`MaterialData`]: a map from input name to
//! [`MaterialDataValue`] (`F32`, `Vec4`, `Color`, or an [`AssetHandle`](aphyn_asset_storage::AssetHandle) of a
//! `Texture`, `TextureArray` or `Cubemap`),
//! plus the material's GPU data. [`create_material`](RenderApiResource::create_material) reconciles the
//! data with the template (one value per input, in the template's order: unknown entries are dropped,
//! missing ones and ones of another kind get the default) and builds the GPU data: one uniform buffer
//! per mapped `(group, binding)` of every pass, sized from the shader's reflected layout. A pass whose
//! mapping does not match its shader (unknown input or member, wrong type, a material binding left
//! unmapped) is printed and disabled. Core reflects only the bindings the shader's entry points use,
//! so a mapping to a binding the shader doesn't use is treated as if it didn't exist: it is skipped,
//! not checked, and nothing is bound for it. That lets one template serve shader variants that use
//! fewer of its inputs (the unlit standard variants sample only `color_tex`), and a binding the
//! shader includes but doesn't use needs no mapping. `Vec4` and `Color` values are uploaded as is (a `vec4<f32>`), so colors are linear.
//!
//! Read and write values with the typed accessors (`get_f32`, `get_vec4`, `get_color`, `get_texture`, `get_texture_array`,
//! `get_cubemap` and their `*_mut` forms); they return `None` when the name is missing or holds another kind of value. Every
//! `*_mut` accessor bumps the entry's [`snapshot`](MaterialDataEntry::snapshot), and
//! [`upload_material_changes`](RenderApiResource::upload_material_changes) rewrites exactly the
//! members whose snapshot changed since the last upload:
//!
//! ```
//! use aphyn_render::{MaterialData, MaterialDataValue};
//!
//! let mut data = MaterialData::new();
//! data.insert("wave_speed", MaterialDataValue::F32(1.0));
//! *data.get_f32_mut("wave_speed").unwrap() = 2.0;
//!
//! assert_eq!(data.get_f32("wave_speed"), Some(&2.0));
//! assert_eq!(data.entry("wave_speed").unwrap().snapshot(), 2);
//! ```
//!
//! #### Drawing instances of a mesh
//!
//! A [`StandardInstanceBuffer`] is a fixed-length GPU array of affine `local_to_world` [`Mat4x3`](aphyn_math::Mat4x3) matrices. Fill it with
//! [`write_instances`](RenderApiResource::write_instances) from a slice, or with
//! [`write_instances_with`](RenderApiResource::write_instances_with), which asks a callback for each
//! element and writes it straight into the upload staging memory; both clamp the written range to
//! the buffer's length. Its [`buffer`](StandardInstanceBuffer::buffer) is bound as the second vertex
//! stream of a draw:
//!
//! ```ignore
//! use aphyn::*;
//!
//! let instances = render_api.create_instance_buffer(1024);
//! let shifted = Mat4x3::<f32>::offset(Vec3::new(2.0, 0.0, 0.0));
//! render_api.write_instances(&instances, 0, &[Mat4x3::IDENTITY, shifted]);
//! ```
//!
//! #### Runtime-layout GPU buffers
//!
//! When the data layout is only known at runtime (custom shaders), describe it with a list of
//! types instead of a Rust struct. A [`TypedUniformBuffer`] holds one struct, a [`TypedStorageBuffer`]
//! a fixed-length array of them; both use a [`TypedUniformBufferLayout`] (WGSL alignment rules),
//! keep a CPU copy, and upload it only when something changed. Values are set by entry index;
//! `set` returns `false` when the index is out of range or the type doesn't match. Matrices are
//! column-major `[[f32; R]; C]`, like WGSL's `matCxR`:
//!
//! ```ignore
//! use aphyn_render::*;
//!
//! let layout = TypedUniformBufferLayout::new([GpuRuntimeTy::Float4x4, GpuRuntimeTy::Float]);
//! let mut uniform = render_api.create_uniform_buffer(layout.clone());
//! uniform.set(1, 0.5_f32);
//! render_api.write_uniform_buffer_if_dirty(&mut uniform);
//!
//! let mut storage = render_api.create_storage_buffer(64, layout);
//! storage.set(3, 1, 2.0_f32);
//! render_api.write_storage_buffer_if_dirty(&mut storage);
//! ```
//!
//! A [`TypedVertexBuffer`] has no CPU copy: [`write_vertices_with`](RenderApiResource::write_vertices_with)
//! hands a [`TypedVertexWriter`] per element (clamped to the buffer length) that writes attributes by
//! shader location straight into the upload staging memory; unset attributes are zero. Its
//! [`GpuVertexBufferLayout`] carries the step mode, so the same type serves as an instance buffer:
//!
//! ```ignore
//! use aphyn_render::*;
//!
//! let layout = GpuVertexBufferLayout::new(
//!     GpuVertexStepMode::Instance,
//!     [(5, GpuVertexBufferLayoutEntryTy::Float3), (6, GpuVertexBufferLayoutEntryTy::UInt)],
//! )
//! .unwrap(); // `None` on a duplicate location
//!
//! let instances = render_api.create_vertex_buffer(1024, layout);
//! render_api.write_vertices_with(&instances, 0, 2, |w| {
//!     w.set(5, [w.index() as f32, 0.0, 0.0]);
//!     w.set(6, 7_u32);
//! });
//! ```
//!
//! Each typed buffer returns its core buffer from `buffer()`, for binding in a pass.
//! [`write_buffer_elements_with`] fills a range of any core buffer element by element from a callback.
//!
//! #### Describing the standard vertex and instance formats
//!
//! Custom passes that draw standard geometry declare the buffer layouts it is fed through.
//! [`StandardVertex::desc`] describes the per-vertex stream (position, normal, tangent, color, uv
//! at shader locations 0–4) and [`StandardInstance::desc`] the per-instance stream (a
//! `local_to_world` `mat4x3`, one `vec3` column per location 5–8):
//!
//! ```
//! use aphyn_render::{GpuVertexBufferLayoutEntryTy as Ty, GpuVertexStepMode, StandardInstance, StandardVertex};
//!
//! let vertex_layout = StandardVertex::desc();
//! let instance_layout = StandardInstance::desc();
//!
//! assert_eq!(vertex_layout.step_mode(), GpuVertexStepMode::Vertex);
//! assert_eq!(vertex_layout.total_size(), size_of::<StandardVertex>());
//! assert_eq!(
//!     vertex_layout.entries().iter().map(|e| (e.location, e.ty)).collect::<Vec<_>>(),
//!     [(0, Ty::Float3), (1, Ty::Float3), (2, Ty::Float4), (3, Ty::Float4), (4, Ty::Float2)],
//! );
//!
//! assert_eq!(instance_layout.step_mode(), GpuVertexStepMode::Instance);
//! assert_eq!(
//!     instance_layout.entries().iter().map(|e| (e.location, e.ty)).collect::<Vec<_>>(),
//!     [(5, Ty::Float3), (6, Ty::Float3), (7, Ty::Float3), (8, Ty::Float3)],
//! );
//! ```
//!
//! #### Reading the camera being rendered
//!
//! Render passes (see `aphyn_render_features`) read the camera and the color target they draw into
//! from [`CurrentRenderingResource`]. It exists only while a view is rendered:
//!
//! ```ignore
//! use aphyn::*;
//!
//! fn draw_something(ctx: &mut RenderPassCtx) {
//!     let current_rendering = ctx.world.resources().get::<CurrentRenderingResource>().unwrap();
//!     let world_to_clip = current_rendering.world_to_clip();
//!     let [width, height] = current_rendering.target_size();
//!     let target: &StandardTexture = &current_rendering.target;
//!     let _ = (world_to_clip, width, height, target);
//! }
//! ```
//!
//! #### Writing a shader with engine includes
//!
//! Shaders include the engine's WGSL structs and functions instead of copying them. A
//! [`WgslComposer`] holds named WGSL *libraries*;
//! [`with_engine_libraries`](WgslComposer::with_engine_libraries) registers the engine ones:
//!
//! - `aphyn/standard_types.wgsl`: `GlobalData`, `MaterialData`, `GenericLight`, `ShadowView`, `VertexAttributes`,
//!   `InstanceRawAttributes`, `InstanceAttributes`, `map_instance_data`, `octahedral_encode` /
//!   `octahedral_decode` (a unit vector to and from `[-1, 1]²`, the scene normals encoding) and
//!   `octahedral_environment_uv` (the uv of a direction in an octahedral environment map). `GlobalData` carries
//!   both `matrix_world_to_clip` (the camera) and `matrix_window_to_clip` (window pixels); a custom
//!   shader multiplies by whichever fits the space its geometry is in.
//! - `aphyn/frame_bindings.wgsl`: the engine's per-view bindings, group 0 (`global_data`, `lights`,
//!   `shadow_views`, `shadow_atlas`, `shadow_sampler`, `cluster_grid`, `cluster_light_indices`,
//!   `scene_normals`, `ambient_occlusion`, `environment`, the SSR inputs and `scene_depth`). Only the
//!   bindings a shader's entry points use count toward its layout and the binding limits, so
//!   including it costs nothing for the bindings left unused. `scene_normals` (group 0 binding 7)
//!   holds the octahedral-encoded world normals the depth-normals prepass wrote; read it with
//!   `textureLoad` at the fragment's pixel. It is left out when the `DEPTH_NORMALS` define is set,
//!   because a prepass renders into it. `ambient_occlusion` (group 0 binding 8) holds the view's
//!   screen-space ambient occlusion in `.x` (1 = unoccluded); it is a 1x1 white texture when ambient
//!   occlusion is off, so clamp the pixel to `textureDimensions` before `textureLoad`. The opaque lit
//!   standard variant multiplies its ambient term by it. `environment` and `environment_sampler`
//!   (group 0 bindings 9 and 10) are the view's mipmapped octahedral environment map (look it up with
//!   `octahedral_environment_uv` and `textureSampleLevel`); the lit standard variants take their
//!   ambient light from it: diffuse from a low mip along the normal, specular along the reflection at
//!   `roughness * (levels - 1)`, weighted by `environment_brdf_approx`. `ssr_history`, `ssr_sampler`
//!   and `ssr_trace_texture` (group 0 bindings 13 to 15) are screen-space reflection inputs
//!   `aphyn/ssr.wgsl` reads. `scene_depth` (group 0 binding 16, `texture_depth_2d`) is the view's
//!   depth in the engine's reversed form (1 near, 0 far or nothing drawn). Only shaders created with
//!   `depth_write: false` (the transparent and blended variants, for example) see the real depth,
//!   since their pass attaches it read-only; depth-writing shaders get a 1x1 texture holding 0. Read
//!   it with `scene_depth_load(pixel)` (clamps the pixel, so the fallback reads correctly), convert a
//!   raw depth at a pixel to linear view depth with `view_depth_from_depth(pixel, depth)` (through
//!   `matrix_clip_to_view`; pass `in.position.xy` and `in.position.z` for the fragment's own), or
//!   do both with `scene_view_depth_load(pixel)`. Includes `ssr_bindings` (and so `standard_types`).
//! - `aphyn/standard_material_bindings.wgsl`: the standard material bindings, group 1
//!   (`material_data` at binding 0, then the `color`, `roughness`, `metallic`, `normal` and
//!   `emission` texture/sampler pairs at bindings 1 to 10), which the built-in standard templates map.
//!   Includes only `standard_types`, so a material shader includes it next to `frame_bindings`, and a
//!   shader without the standard material data leaves it out.
//! - `aphyn/ssr_bindings.wgsl`: the group 0 bindings the SSR march reads, at their standard numbers:
//!   `global_data` (0), `scene_normals` (7, left out with `DEPTH_NORMALS`), `ssr_data` (11) and
//!   `ssr_depth` (12, an `R32Float` texture of linear view depth whose mips hold the nearest depth of
//!   the texels they cover; `3e38` where nothing was drawn). Shared by `frame_bindings` and compute
//!   shaders that trace. Includes `standard_types`.
//! - `aphyn/ssr_march.wgsl`: `ssr_trace_hit(position_world, normal_world, view_dir, pixel,
//!   history_world_to_clip)` marches a reflected ray against `ssr_depth` and returns the history uv of
//!   the hit (`.xy`) and its confidence without the roughness and material terms (`.z`, 0 on a miss).
//!   Includes `ssr_bindings`.
//! - `aphyn/pbr.wgsl`: `PI`, `FragmentLight`, `light_generic_to_fragment` (point and spot lights fall
//!   off as `1/d²` times `light_range_window`, `saturate(1 - (d/range)^4)^2`, which eases to 0 at
//!   `range`), `cook_torrance_brdf` and its terms, `environment_brdf_approx` (analytic split-sum
//!   weight of environment specular) and `create_matrix_tbn`. Includes `standard_types`.
//! - `aphyn/clusters.wgsl`: the light-cluster math: `cluster_index_world(global_data, frag_coord,
//!   position_world)` gives a fragment's cluster, whose `cluster_grid` cell lists its point and spot
//!   lights in `cluster_light_indices`; `cluster_aabb`, `cluster_light` and `cluster_light_intersects`
//!   are what the culling passes test with. Includes `standard_types`. A custom lit shader shades like
//!   the standard one: the first `directional_lights_count` lights plus its cluster's lights.
//! - `aphyn/shadows.wgsl`: `light_shadow(light, position_world, normal_world)`, the 0..1 shadow
//!   factor of a light (1 without shadows). Includes `frame_bindings`.
//! - `aphyn/ssr.wgsl`: `ssr_trace(position_world, normal_world, view_dir, roughness, pixel)`, the
//!   screen-space reflection of a lit fragment: `.xyz` is the reflected color, `.w` how much of it
//!   replaces the environment map's specular radiance (0 when [`StandardSsrUniform`] is off, the
//!   material's `reflections` is 0, or the ray hit nothing). The lit standard variants mix their
//!   radiance with it. It reads `material_data` and `scene_normals`, so it can't be used with
//!   `DEPTH_NORMALS`. Includes `frame_bindings`, `standard_material_bindings` and `ssr_march`.
//! - `aphyn/fullscreen.wgsl`: `fullscreen_triangle_position(vertex_index)` and `fullscreen_uv(position)`
//!   for drawing a fullscreen triangle with 3 vertices and no vertex buffer.
//! - `aphyn/skybox.wgsl`: what a skybox shader (`SkyboxResource` of `aphyn_render_features`) builds
//!   on: the `skybox_data` uniform at group 0 binding 0 (the only engine binding; group 1 is free for
//!   the sky's own parameters, bound from `SkyboxResource::bind_group`), `SkyboxVertex`,
//!   `skybox_vertex(vertex_index)` (a fullscreen triangle on the far plane) and
//!   `skybox_direction(ndc)`, the world direction a pixel looks along, both on screen and in the
//!   octahedral environment map. [`SKYBOX_GRADIENT_SHADER_WGSL`] is a complete example:
//!
//! ```wgsl
//! #include "aphyn/skybox.wgsl"
//!
//! @vertex
//! fn vs_main(@builtin(vertex_index) vertex_index: u32) -> SkyboxVertex {
//!     return skybox_vertex(vertex_index);
//! }
//!
//! @fragment
//! fn fs_main(in: SkyboxVertex) -> @location(0) vec4<f32> {
//!     return vec4<f32>(skybox_direction(in.ndc) * 0.5 + 0.5, 1.0);
//! }
//! ```
//!
//! [`compose`](WgslComposer::compose) resolves `#include "<path>"` and the conditional blocks
//! `#ifdef` / `#ifndef` / `#else` / `#endif` against the defines passed in, and returns plain WGSL:
//!
//! ```
//! use aphyn_render::WgslComposer;
//!
//! let source = r#"
//! #include "aphyn/fullscreen.wgsl"
//!
//! @vertex
//! fn vs_main(@builtin(vertex_index) vertex_index: u32) -> @builtin(position) vec4f {
//!     return vec4f(fullscreen_triangle_position(vertex_index), 0.0, 1.0);
//! }
//!
//! @fragment
//! fn fs_main() -> @location(0) vec4f {
//! #ifdef RED
//!     return vec4f(1.0, 0.0, 0.0, 1.0);
//! #else
//!     return vec4f(1.0);
//! #endif
//! }
//! "#;
//!
//! let composer = WgslComposer::with_engine_libraries();
//! let red = composer.compose("my_shader.wgsl", source, &["RED"]).unwrap();
//!
//! assert!(red.contains("fn fullscreen_triangle_position"));
//! assert!(red.contains("vec4f(1.0, 0.0, 0.0, 1.0)"));
//! assert!(!red.contains("vec4f(1.0);"));
//! ```
//!
//! Register your own libraries with
//! [`add_library`](WgslComposer::add_library); every library is pasted at most once per
//! composition, however many files include it:
//!
//! ```
//! use aphyn_render::WgslComposer;
//!
//! let mut composer = WgslComposer::new();
//! composer.add_library("game/noise.wgsl", "fn noise(p: vec2f) -> f32 { return fract(sin(dot(p, vec2f(12.9898, 78.233))) * 43758.5453); }");
//! composer.add_library("game/clouds.wgsl", "#include \"game/noise.wgsl\"");
//!
//! let code = composer.compose("sky.wgsl", "#include \"game/noise.wgsl\"\n#include \"game/clouds.wgsl\"", &[]).unwrap();
//! assert_eq!(code.matches("fn noise").count(), 1);
//! ```
//!
//! Errors carry the file and line of the directive that failed:
//!
//! ```
//! use aphyn_render::{WgslComposeErrorKind, WgslComposer};
//!
//! let error = WgslComposer::new().compose("sky.wgsl", "\n#include \"game/missing.wgsl\"", &[]).unwrap_err();
//! assert_eq!(error.kind, WgslComposeErrorKind::UnknownInclude("game/missing.wgsl".into()));
//! assert_eq!(error.to_string(), "sky.wgsl:2: unknown include \"game/missing.wgsl\"");
//! ```
//!
//! # How to maintain
//!
//! #### Camera and current rendering
//!
//! [`Camera`] holds the plain projection parameters: a [`CameraProjection`] (`Perspective { fov }`
//! with `fov` in radians, or `Orthographic { height }` with the full view height in world units,
//! width following the aspect), plus `near` and `far`. [`Camera::projection_matrix`] picks the
//! matching `aphyn_math` builder (reversed Z: `near` maps to depth 1, `far` to 0); route every projection through it rather than reading the
//! variant fields directly. The ECS component that wraps it is `aphyn_render_features::CameraComponent`.
//! [`CurrentRenderingResource`] is inserted by `RenderFeatureRegistry::render_view`
//! (`aphyn_render_features`) for the duration of one view and removed right after. It
//! stores the camera transform as plain math (`camera_position`, `camera_scale_rotation`) because
//! `aphyn_transform` depends on this crate, so `GlobalTransform` cannot be named here. `target` is a
//! shallow [`Clone`] of the color target [`StandardTexture`] (the app's own target, or the editor's
//! view texture from storage). Its optional
//! `light` is a world-space [`StandardLight`] that the globals feature adds on top of the world's own
//! lights for this rendering only (the editor's Scene window uses it so unlit prefabs still show up
//! shaded); `aphyn_app` passes `None`. Its optional `ambient_light` replaces the world's
//! `AmbientLightResource` color for this rendering only (the Scene window's ambient override);
//! `aphyn_app` passes `None`.
//! [`world_to_clip`](CurrentRenderingResource::world_to_clip) is
//! [`view_to_clip`](CurrentRenderingResource::view_to_clip) (the projection, using the target's
//! aspect) times [`world_to_view`](CurrentRenderingResource::world_to_view) (the inverse of the
//! camera transform). The target is created by
//! `aphyn_app` in [`RENDER_TARGET_FORMAT`], which the render features also use, so both sides must
//! keep agreeing on it. It is not `#[repr(C)]` yet (`todo: support ffi`).
//!
//! #### The resource and FFI
//!
//! [`RenderApiResource`] is the `#[repr(C)]` ECS resource that lives in the world. It is a plain
//! struct of the core API (`aphyn_render_core::RenderApiNew`) plus the engine's own GPU data: the
//! mip fill shader and its `Linear` sampler, the shared [`MeshArena`], and the fallback textures: white, black, and a
//! linear flat normal, each as a 2×2 texture, a 2×2 one-layer array and a 1×1-per-face cube map
//! ([`fallback_texture`](RenderApiResource::fallback_texture), [`fallback_texture_array`](RenderApiResource::fallback_texture_array)
//! and [`fallback_cubemap`](RenderApiResource::fallback_cubemap) map a [`MaterialTextureFallback`] to them). It has no vtable of its own: its methods are
//! plain Rust that runs in whichever binary calls it, including a dynamically loaded game library,
//! and reaches the GPU only through core, whose vtable keeps all backend work in the binary that created
//! it. That is why everything this crate stores must be `#[repr(C)]` and FFI-safe: core handles
//! and `aphyn_ffi` types (`FfiVec`, `FfiOption`, `FfiString`), never std containers of non-FFI types.
//! Core handles are cheap reference-counted clones, so [`clone`](RenderApiResource::clone) clones
//! every field and shares the device and resources; a resource is released when its last clone
//! drops.
//!
//! [`new`](RenderApiResource::new) creates the core API from the window and its current size, then
//! the mip fill shader and the fallback textures; it panics if any of them fails.
//! [`resize`](RenderApiResource::resize) and [`size`](RenderApiResource::size) map to core's
//! `resize_surface` (which ignores zero sizes) and `surface_size`, converting between this crate's
//! `[u32; 2]` and core's `[usize; 2]`.
//!
//! #### Mesh arena
//!
//! [`MeshArena`] owns [`MESH_ARENA_PAGES`] (2) [`MeshArenaPage`]s, the temp buffers for
//! defragmentation (shared, since one page defragments at a time), and the params uniform and defrag
//! request buffer of the copy shaders. A page is a shared mesh vertex buffer, a shared index buffer and
//! the CPU bookkeeping in [`MeshArenaLayout`]: slots indexed by id (dead ids are reused), and the live
//! non-empty slots in buffer order. Slot ids are per page, so a mesh is named by `(page, id)`; the
//! layout knows nothing of pages and [`MeshArena::slot`] stamps the page into the [`MeshSlot`]. Vertex
//! and index ranges are kept in the same slot order, so a freed mesh leaves a
//! gap in both buffers at the same position. Two pages is what fits wgpu's default 8 storage buffers per
//! shader stage in the batch copy (see below); `MESH_ARENA_PAGES` and the bindings of
//! `mesh_batch_copy.wgsl` must change together. The resource holds it as
//! `FfiArc<FfiSpinLock<MeshArena>>` and every [`StandardMesh`] holds a clone of that `FfiArc`, so the
//! arena outlives the resource while meshes exist and can be reached from a mesh's `Drop` (and from a
//! conversion), which locks it to free the slot. Only meshes in [`MeshBatchingMode::Gpu`] occupy the
//! arena; in CPU mode it stays empty and defragmentation finds nothing to do. Never drop or convert a
//! mesh while holding the lock (the spin lock is not reentrant).
//!
//! Allocation appends at the tail of the first page whose buffers stay within [`MAX_MESH_BUFFER_BYTES`]
//! with the mesh (page 0 until it is full); freed ranges are reclaimed only by defragmentation. That
//! keeps the ranges recorded for draws of the current frame valid while loaders create meshes. When
//! the tail passes a buffer's capacity the buffer grows (×2, at most [`MAX_MESH_BUFFER_BYTES`],
//! wgpu's default storage binding limit, since the copy shaders bind the whole buffer) by creating a
//! new one and `copy_buffer`ing the used prefix; the new data is then written with a queue write,
//! which lands before the next submit.
//!
//! [`MeshArena::defragment`] (through [`RenderApiResource::defragment_meshes`]) works on one page per
//! call, round-robin from `next_defrag_page`: a page without a gap is skipped so the next one gets the
//! call, which keeps the cost per call at the budget. On that page it runs
//! [`MeshArenaLayout::plan_defrag`]: from `gap_hint` it finds the earliest gap, takes the contiguous
//! run of slots after it up to the vertex budget (at least one slot, so it always converges) and
//! slides it left by the gap size, updating the slot offsets. With run length `L` and shift `s`, the
//! sources `[a, a+L-s)` overlap the destinations, so pass 1 copies them into the temp buffers and
//! pass 2 copies them from temp to their place together with the safe sources `[a+L-s, a+L)`, read
//! straight from the mesh buffers (pass 2 never writes those). `mesh_defrag.wgsl` does both passes
//! (`MeshCopyParams::mode`) with the mesh and temp buffers bound read-write, because one dispatch can't
//! bind a buffer twice.
//!
//! [`MeshArena::copy_batches`] dispatches `mesh_batch_copy.wgsl` over the caller's [`BatchRequest`]s
//! (`aphyn_render_features` builds them). It binds both pages' buffers (requests, 2 × vertices and
//! indices, instances, batch vertices and indices: 8 storage buffers) and reads each request's sources
//! from its `src_page`; WGSL can't pick a binding by index, so the shader branches on the page.
//! Each invocation copies at most one vertex and one index:
//! `aphyn/mesh_copy.wgsl` binary searches the requests separately by `dst_vertex` and by `dst_index`, so
//! both must be sorted and their ranges disjoint; destinations no request covers are skipped (the
//! CPU writes those). A request with an `instance_index` other than [`MESH_COPY_NO_INSTANCE`]
//! transforms position, normal and tangent by that `StandardInstance` (read as storage) like the CPU
//! batching of `BatchedMeshComponent`, and every index gets `base_vertex` added. Dispatches are 2D
//! (`x` capped at 65535 workgroups of 64). Each copy writes its params uniform and submits, so the
//! defrag passes and batch copy of a frame run in order and before later draws.
//!
//! #### Mesh skinning
//!
//! The arena also owns `mesh_skinning.wgsl`, dispatched by [`RenderApiResource::skin_mesh`] with one
//! invocation per vertex (same 2D workgroup layout). It binds four storage buffers: the
//! [`SkinnedVertices`]' own data buffer (a 16-byte header `vertex_count, src_vertex_start, joint_count`,
//! then 3 rows of 16 bytes per joint matrix), the source vertices (the mesh's own vertex buffer, or its
//! arena page with `src_vertex_start` = the slot's first vertex, resolved at dispatch so a defrag that ran
//! earlier in the frame is respected), the skin's vertex buffer (the [`StandardMeshSkin`] uploads its
//! [`StandardSkinVertex`]es into a storage buffer of its own, outside the arena) and the output. Every
//! [`SkinnedVertices`] has its own data buffer because buffer writes go through the queue: a shared one
//! would hold only the last write when the frame is submitted. The shader copies the 16 vertex words,
//! then overwrites position (blended matrix), normal (cofactor of the blended 3x3 times the sign of its
//! determinant, which handles non-uniform scale), tangent direction (blended 3x3) and tangent
//! handedness (flipped by a mirroring matrix). Joint indices are clamped to the joint count.
//! [`SkinnedVertices::fits`] compares the vertex and joint counts it was created for; `skin_mesh`
//! refuses a mismatch and an arena slot whose vertex count no longer matches the mesh.
//!
//! #### GPU assets and buffers
//!
//! The asset types hold core handles directly in `#[repr(C)]` fields and expose them through
//! accessors: [`StandardTexture`] its texture and sampler, [`StandardMesh`] its storage (a private
//! `MeshStorage`: its own vertex and index buffer, or an arena page and slot id), the RAM copy of its
//! vertices and indices, the AABB computed in `new` (not serialized; `update` recomputes it, with
//! the skin's joint bounds, right after overwriting the RAM copy) and its optional skin, [`StandardInstanceBuffer`] its vertex buffer, [`StandardGlobalBindings`]
//! its uniform and lights buffers, [`Shader`] its `GpuShader`, and [`ComputeShader`] its
//! `GpuComputeShader`. Meshes, textures and both shader kinds keep their optional asset metadata so the
//! asset can be saved back.
//!
//! Core rejects buffer writes whose offset or size is not a multiple of 4 bytes, so every write here
//! must be. All engine structs and `u32` indices are.
//! [`write_buffer_elements_with`] works on every core buffer kind through [`GpuWritableBuffer`]. It
//! byte-copies each element into core's staging slice, which has no alignment guarantee for the
//! element type, and produces elements in index order, so a callback may consume an iterator; the
//! callback gets the index relative to `start`.
//!
//! `StandardTexture::new` clamps the dimensions to at least 1 and creates the texture in the
//! metadata's [`StandardTextureFormat`], which converts into core's `GpuTextureFormat`
//! (`Rgba16Float` matches [`RENDER_TARGET_FORMAT`] so a texture can be drawn into, `Rg16Float` is the
//! scene normals target, and `Depth32Float` matches [`DEPTH_TEXTURE_FORMAT`]; a depth texture ignores
//! the data and mipmaps). For the 8-bit formats it derives bytes-per-pixel from the data length over the pixel count and
//! pads any source with fewer than four channels out to RGBA with opaque alpha; `Rgba16Float` data
//! must already be 8 bytes per pixel. Empty data skips the upload and leaves the texture zeroed,
//! which is how render targets are created. Its sampler uses the caller's [`FilterMode`], which is
//! core's `GpuFilterMode`. With `should_generate_mipmaps` it allocates the full mip chain and fills it
//! with `assets::texture::generate_mipmaps`, which
//! [`generate_mipmaps`](RenderApiResource::generate_mipmaps) exposes for any core texture. Both keep
//! alpha, and `MipGenerator` (owned by [`RenderApiResource`]) holds their shaders:
//!
//! - `Rgba16Float` and `Rgba8Unorm` go through `spd_downsample.wgsl`, an AMD-SPD-style compute
//!   downsampler. One dispatch reads level `b` with `textureLoad` and writes levels `b + 1 ..= b + N`
//!   as storage textures. Each workgroup of 64 threads reduces a `2^N` texel tile: its first levels in
//!   registers, the rest in an 8x8 workgroup shared array with a barrier per level. `N` is 6 (64x64 tiles,
//!   levels 1-3 in registers) when core's `limits()` grants 6 storage textures per stage, and 4 otherwise
//!   (16x16 tiles, level 1 in registers). Keep the shared array at 1 KB: under Nsight Graphics (DX12 and
//!   Vulkan) a 256-thread variant with a 4 KB array hung the GPU, while it ran fine without Nsight;
//!   the defines `SPD_MIPS_6` and `SPD_RGBA8` select the variant. The filter is a 2x2 box. For odd sizes the
//!   last row or column is dropped, as in AMD SPD, and a parent read is clamped only where that level is
//!   1 texel wide. Outputs past the last level of a shorter final pass bind distinct mips of a per-format
//!   dummy texture. There is no cross-workgroup atomic: WGSL has no globally coherent memory, so every
//!   `N` levels take one dispatch.
//! - Every other format draws a fullscreen triangle with `mip_fill_shader.wgsl` into each level `n` while
//!   sampling level `n - 1` (instance `n - 1`), with the `Linear` mip fill sampler and no culling.
//!
//! Both paths run once per layer of an array or cube map, binding single-(mip, layer) 2D views
//! (`layer: Some(l)`), so the shaders never see the array. `assets/texture.rs` holds the shared
//! `LayeredTextureDesc` that `StandardTexture`, `StandardTextureArray` and `StandardCubemap` create
//! their texture and sampler with (one data slice per layer, written at mip 0 of that layer).
//!
//! The world-to-clip and window-to-clip matrices live in [`StandardUniformGlobal`] (written by the
//! globals feature of `aphyn_render_features` once per view), and a shader decides which one to use.
//! [`RenderSpace`] is only used by the gizmos. [`StandardLight`] is the serializable light
//! description; it converts into the GPU-side [`StandardGenericLight`], whose `light_type` is `0`
//! point, `1` spot, `2` directional. [`StandardGlobalBindings`] holds the [`StandardUniformGlobal`]
//! buffer and a storage buffer of [`LIGHTS_COUNT_MAX`] [`StandardGenericLight`]s; `write_lights_with`
//! only uploads the first `count`, and the shader reads `lights_count` from the uniform. The uniform
//! also carries the view's ambient color (the standard shader no longer reads it: it gets ambient
//! light from the environment map, which falls back to that color), the camera forward (for picking a
//! cascade by view depth), the global shadow bias and normal offset, and the frame time (`time`, `delta_time`,
//! `frame_number`, and `time_sin`/`time_cos` holding the sine and cosine of `(time / 8, time / 4, time / 2, time)`,
//! for shader animation); every `vec3` is followed by
//! a scalar so the Rust layout matches WGSL's 16-byte `vec3` alignment, and the explicit `_padding`
//! fields round the structs up the same way. A third buffer holds up to [`SHADOW_VIEWS_MAX`]
//! [`StandardShadowView`]s; a light uses the `shadow_count` views from `shadow_start` (cascades in
//! increasing `split_far`). The shadow atlas itself is owned by `aphyn_render_features`.
//!
//! The remaining buffers serve clustered lighting ([`CLUSTER_DIMS`], [`CLUSTERS_COUNT`] clusters):
//! the grid of [`StandardClusterCell`]s (one per cluster), the light index list (the pairs capacity,
//! [`CLUSTER_PAIRS_CAPACITY_DEFAULT`] at first) and one atomic counter of dropped light-cluster pairs.
//! `set_cluster_pairs_capacity` re-creates the index list when the capacity changes, so bind groups
//! must be resolved from the bindings each frame. The uniform carries what the cluster math needs:
//! world-to-view, clip-to-view, the cluster dims, the target size, the slicing depth range,
//! `directional_lights_count` (lights are uploaded directional first) and the index capacity. The
//! cluster passes themselves live in `aphyn_render_features`.
//!
//! The bindings also own a small [`StandardSsrUniform`] buffer (`ssr_data` in WGSL), written per view
//! by the SSR feature of `aphyn_render_features` through
//! [`write_ssr_uniform`](RenderApiResource::write_ssr_uniform); its default (written at creation) has
//! `is_enabled = 0`, so shaders skip reflections until a feature turns them on. Its `debug_flags` are
//! temporary profiling switches (`SSR_DEBUG_*` of `aphyn_render_features`, mirrored as WGSL constants in
//! `aphyn/ssr_march.wgsl`); 0 is the default path.
//! [`StandardUniformGlobal`], [`StandardSsrUniform`], [`StandardGenericLight`], [`StandardShadowView`], [`StandardClusterCell`], and [`StandardVertex`] are `#[repr(C)]` and
//! marked [`AllBitsInit`](aphyn_utils::mem::AllBitsInit) /
//! [`AllBitVariationsValid`](aphyn_utils::mem::AllBitVariationsValid) so they can be uploaded as raw
//! bytes.
//!
//! `Shader::new` passes the composed WGSL and the desc to core's `create_shader`. Core checks the
//! WGSL and the fragment inputs at creation, but builds pipelines lazily, so a shader whose bindings
//! or vertex inputs don't match what a draw passes fails at its first draw (printed once).
//! `ComputeShader::new` passes the composed WGSL to core's `create_compute_shader`, which builds the
//! pipeline right away.
//!
//! [`StandardInstanceBuffer`] is array-like: its length is fixed at creation (zero-initialized) and
//! every write is clamped to it. `buffers.rs` holds [`TypedUniformBuffer`], [`TypedStorageBuffer`],
//! and [`TypedVertexBuffer`] over core buffers. [`TypedUniformBufferLayout`] places each
//! [`GpuRuntimeTy`] at the next offset aligned to its WGSL alignment (`vec3` is 12 bytes aligned to
//! 16, matrix columns are padded to their vector alignment) and rounds the total size up to the
//! largest alignment, which is also the storage array stride; WGSL has no integer matrices, so there
//! are none here. `set` only touches the CPU cache (a plain `FfiVec<u8>`), and `write_*_if_dirty`
//! uploads it when something changed. Vertex attributes are 4-byte aligned and tightly packed; the
//! vertex layout types are defined in `aphyn_render_core` and re-exported here. The vertex writer
//! runs inside core's `write_vertex_buffer_with` callback and borrows one zeroed element of the
//! staging slice at a time. Core allows empty buffers (a draw with one fails, and writes to one do
//! nothing), so zero lengths and empty layouts stay valid.
//!
//! #### Material data
//!
//! `MaterialData` is `#[repr(transparent)]` over `FfiIndexMap<FfiString, MaterialDataEntry>`, the entry
//! is `#[repr(C)]` and the value `#[repr(C, u8)]`, so all of them cross the dylib boundary. The entry
//! snapshot starts at `1` and is advanced by `next_snapshot` (wrapping, never `0`) on every mutable
//! access and on every deserialization into the entry. Inspector edits and reloads do not deserialize
//! in place: `aphyn_asset_loading` loads a fresh `Material` and replaces the stored one under the same handle, first calling
//! [`carry_snapshots_from`](MaterialData::carry_snapshots_from) with the old data so every name that
//! existed before continues from `next_snapshot(old)`. That is what makes the edit visible to the
//! GPU data comparing snapshots. [`reconcile`](MaterialData::reconcile) rebuilds the map in the
//! template's input order, moving each kept entry (and its snapshot) over.
//!
//! `MaterialGpuData` is `#[repr(C)]`: an `is_built` flag and one `FfiOption<MaterialPassGpu>` per
//! template pass (`None` for a disabled pass). A [`MaterialPassGpu`] holds a clone of the pass's
//! `GpuShader` (so the buffers always match the layout they were built from), its
//! [`MaterialUniform`]s (`group`, `binding`, core buffer, CPU cache of the reflected size rounded up to
//! 4 bytes, dirty flag) and one value slot per mapped input (input name, uniform index, member offset,
//! last uploaded snapshot, `0` = never). `build` validates each pass against the shader's
//! `bind_group_layouts()` (core reflection: binding type, buffer size, struct members with offset and
//! type), allocates the uniforms, and uploads every value once. A value mapped to a binding the layout
//! lacks gets no uniform and no slot, and a texture is checked only for the texture and sampler
//! bindings the layout has (the material feature binds a texture only when one of them is there);
//! the layout holds only used bindings, so a typo in a binding number also goes unreported.
//! `upload_changes` writes a value's
//! little-endian bytes into the cache when its entry's snapshot differs from the slot's, then writes
//! every dirty cache whole. Texture inputs need no GPU data: draws resolve them on every draw.
//! `Material`'s `Clone` keeps the template and data but leaves the GPU data empty (it cannot be
//! cloned), so a clone is not drawn until `rebuild_material_gpu` runs.
//!
//! `Material` implements `Serializable` by hand to serialize only `template` and `data` (the derive
//! has no skip attribute), with the same shape the derive would produce. Inputs and their kinds are
//! fixed by the template, so the material data carries neither: `MaterialDataEntry` serializes as its
//! inner value only (a number, an `x`/`y`/`z`/`w` or `r`/`g`/`b`/`a` map, or a texture key; no variant, no snapshot), and
//! `MaterialData` as a rigid map. Its reflector is a rigid map too (no insert/remove, so the editor
//! inspector offers no add/remove buttons), and the inspector shows each `MaterialDataEntry` as its
//! payload only, without a variant dropdown (the editor special-cases the type); the template's
//! `MaterialInput::default` keeps its dropdown. Deserialization never creates, removes or retypes entries: each existing entry reads its
//! value in its current kind, and names without an entry are reported and skipped. A bare
//! deserialization of a `Material` therefore drops its data; `aphyn_asset_loading` resolves the
//! template first and seeds the data with [`reconcile`](MaterialData::reconcile). Serialization is
//! generic over the context state, so the template and texture handles go through the asset handle
//! serializers of `aphyn_asset_loading`. `MaterialDataValue` derives `Serializable` (as an enum) for
//! `MaterialInput::default`; its `default()` is `F32(0.0)` only because the derive needs a `Default`.
//! `MaterialTemplate` and its parts derive `Serializable`.
//!
//! #### Helpers and unfinished parts
//!
//! [`clear_color_target`] clears mip level 0 of a color texture through core, with an optional pass label. `render_graph.rs` is an unfinished render-graph sketch whose methods are
//! `todo!()`; it is compiled but not exported. The `aphyn` facade re-exports
//! `aphyn_render_core` next to this crate.
//!
//! #### WGSL composer
//!
//! [`WgslComposer`] (`wgsl.rs`) is a line-based preprocessor. A directive is a line whose first
//! non-whitespace character is `#`; WGSL has no `#` token, so directives never clash with
//! shader code. Each directive line becomes an empty line in the output. `#include` looks the
//! quoted path up only in the registered libraries (there is no file-system lookup; callers
//! that load files, like the shader asset loader in `aphyn_asset_loading`, collect the paths with
//! [`wgsl_include_paths`], check [`has_library`](WgslComposer::has_library), and register the
//! files first) and is
//! **include-once**: a set of already-pasted paths is kept for the whole
//! [`compose`](WgslComposer::compose) call, because WGSL rejects redefinitions. A path is marked
//! before its library is expanded, and module-scope WGSL declarations do not depend on order,
//! so include cycles terminate and still produce valid code. Conditional blocks nest, test only
//! the defines passed from Rust (there is no `#define`), and skip every directive inside an
//! inactive block, including `#include`. A malformed directive is an error even in an inactive
//! block. Errors carry the file and line of the directive ([`WgslComposeError`]). WGSL
//! compilation errors from core still refer to lines of the composed output.
//!
//! The engine libraries live in `src/assets/wgsl/` and are embedded with `include_str!`. The
//! structs in `standard_types.wgsl` and the bindings in `frame_bindings.wgsl` and
//! `standard_material_bindings.wgsl` must stay in
//! sync with [`StandardUniformGlobal`], [`StandardSsrUniform`] (`SsrData`), [`StandardGenericLight`], [`StandardShadowView`], [`StandardVertex::desc`],
//! [`StandardInstance::desc`], the group 0 bindings (0 to 16) the material feature of `aphyn_render_features`
//! passes, and that crate's built-in standard templates. `shader_standard.wgsl` sits next to them
//! but is not a library ([`STANDARD_SHADER_WGSL`]); it includes `aphyn/frame_bindings.wgsl`,
//! `aphyn/standard_material_bindings.wgsl`,
//! `aphyn/pbr.wgsl`, `aphyn/shadows.wgsl` and `aphyn/clusters.wgsl`, plus `aphyn/ssr.wgsl` in the `LIT` variants. Its defines are `LIT`,
//! `TRANSPARENT`, `UI`, and `DEPTH_NORMALS`, which replaces everything else with the depth-normals prepass:
//! the same alpha cutout as the opaque variants, writing the octahedral-encoded interpolated vertex
//! normal. The opaque lit variant reads that normal back from `scene_normals` (for the TBN and the
//! shadow normal offset) instead of interpolating one; the transparent lit variant still interpolates
//! its own. `shader_shadow_caster.wgsl` ([`SHADOW_CASTER_SHADER_WGSL`]) is
//! the depth-only caster: its own `ShadowCasterData` uniform at group 0 binding 0, `standard_types`
//! for the vertex layout, an empty `fs_main`.
//! `skybox.wgsl` places its uniform at group 0 binding 0 like `frame_bindings`, so no shader can
//! include both; `octahedral_environment_uv` therefore lives in `standard_types`, and must stay the
//! inverse of the octahedral branch of `skybox_direction` (`fullscreen_uv` of the encoded direction).
//! `shader_skybox_gradient.wgsl` ([`SKYBOX_GRADIENT_SHADER_WGSL`]) is the built-in gradient sky.
//! `mip_fill_shader.wgsl` uses `aphyn/fullscreen.wgsl`. `aphyn/mesh_copy.wgsl` holds the request and
//! params structs, their group 0 bindings 0 and 1, and the binary searches shared by the compute
//! shaders `mesh_defrag.wgsl` and `mesh_batch_copy.wgsl`; its `MeshCopyRequest` must match
//! [`BatchRequest`], and `MESH_VERTEX_WORDS` / `INSTANCE_WORDS` the sizes of [`StandardVertex`] and
//! [`StandardInstance`]. The `engine_shaders_are_valid` unit test
//! composes every library, `mip_fill_shader.wgsl`, the four `spd_downsample.wgsl` variants, `shader_shadow_caster.wgsl`, `shader_skybox_gradient.wgsl`, both mesh copy shaders, `mesh_skinning.wgsl`, and the seven `shader_standard.wgsl` define sets,
//! and `custom_shader_with_user_library_is_valid` composes a custom standard shader with a user
//! library; both validate with `naga`, so no GPU is needed. The composer uses std types because it
//! runs at shader creation and is not stored in the world.

mod assets;
pub use assets::*;

mod render_api;
pub use render_api::*;

mod utils;
pub use utils::*;

mod rendering;
pub use rendering::*;

mod wgsl;
pub use wgsl::*;

mod render_graph;

mod buffers;
pub use buffers::*;

mod mesh_arena;
pub use mesh_arena::*;

mod skinning;
pub use skinning::*;

// todo
// pub use render_graph::*;
