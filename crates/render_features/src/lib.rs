//! # aphyn_render_features
//!
//! The engine's rendering pipeline: render features, the per-view pass list, data-driven
//! materials, lights, gizmos and post-processing. A [`RenderFeatureRegistry`] owns the render
//! features of one world. Every [`render_view`](RenderFeatureRegistry::render_view) asks each
//! feature for its passes, sorts them by an absolute `u64` order, and runs them one after another
//! on the calling thread. Everything the engine draws is such a feature: [`GlobalsRenderFeature`]
//! (camera, lights, depth, scene normals and transparent targets), [`ClusteringRenderFeature`] (assigns lights to
//! view clusters), [`SsaoRenderFeature`] (screen-space ambient occlusion), [`SkyboxRenderFeature`] (sky and environment map), [`SsrRenderFeature`] (screen-space reflections), [`MaterialRenderFeature`] (every entity with a material), [`ExposureRenderFeature`], [`BloomRenderFeature`], [`ColorGradingRenderFeature`] and
//! [`GizmosRenderFeature`].
//!
//! # How to use
//!
//! [`add_render_features_module_to`] (called by `add_default_modules_to`) inserts the asset
//! storages (`Material`, `MaterialTemplate`, `Shader`, `ComputeShader`, `StandardMesh`, `StandardTexture`,
//! `StandardTextureArray`, `StandardCubemap`), the
//! settings resources, registers the engine features and a `Start` system in
//! [`SYSTEM_GROUP_RENDER`] that inserts the built-in shaders and material templates.
//!
//! #### Drawing an entity
//!
//! An entity is drawn when it has a [`MaterialComponent`] plus a [`MeshComponent`] (an instanced
//! `StandardMesh`), a [`BatchedMeshComponent`] (raw vertices and indices, e.g. produced by
//! `aphyn_ui`), or both. A `GlobalTransform` places it (identity when missing), and a
//! `GlobalDisabledComponent` hides it. Instanced meshes are frustum culled: the
//! mesh's AABB, moved by the `GlobalTransform`, must intersect the camera frustum to be drawn into the
//! view's passes, and a shadow map tile's light frustum to be drawn into that tile (so off-screen
//! casters keep their shadows). Batched meshes and templates with `skip_frustum_culling` (the
//! built-in UI ones) are never culled. `BatchedMeshComponent`s are transformed on the CPU and merged per
//! material into vertex batches of at most [`MAX_VERTEX_COUNT_PER_BATCH`] vertices, one draw call per
//! batch. When the material's template sets `should_use_vertex_batching` (all built-in templates do),
//! its `MeshComponent`s join those batches too: with `aphyn_render::MeshBatchingMode::Cpu` (the default
//! of `MeshBatchingResource`) transformed on the CPU from the mesh's RAM copy, with `Gpu` copied and
//! transformed on the GPU from the shared mesh arena of `aphyn_render`; a mesh over that cap (or one that
//! is not loaded) is drawn instanced instead. A mesh whose triangles times its entities of the material
//! reach [`MIN_INSTANCED_TRIANGLES`] stays out of the batch and is drawn with one instanced call too. A
//! material without `BatchedMeshComponent`s whose remaining batched meshes are all the same mesh (a
//! single one included) skips the batch and draws that mesh with one instanced call. Changing `MeshBatchingResource::mode` converts every loaded
//! mesh to the new mode on the next frame. Each frame also defragments at most
//! [`MAX_DEFRAG_VERTICES_PER_FRAME`] vertices of the mesh arena (at least one mesh). Nothing is drawn without a camera: the app
//! renders through the first [`CameraComponent`]. Lit materials are shaded by every
//! [`StandardLightComponent`] (up to `LIGHTS_COUNT_MAX`); point and spot lights sit at their
//! transform's position, spot and directional lights point along their local `-Y` axis. Point and spot
//! lights fall off with `1/d²`, eased smoothly to zero at their `range` (most of the easing happens in
//! the outer part of the range, so nothing is cut off at a cluster's edge). On top of
//! that every lit fragment receives ambient light from the view's environment map (see Skybox below):
//! diffuse along its normal and specular reflections blurred by its roughness. Without a skybox the
//! map is the single color of [`AmbientLightResource`] (linear, zero by default), so surfaces no light
//! reaches are not pitch black. A view can override that color with
//! `CurrentRenderingResource::ambient_light` (the editor's scene view does).
//!
//! #### Skinned meshes
//!
//! A mesh with a skin (`aphyn_render::StandardMeshSkin`, e.g. loaded from a `.glb` mesh asset with a
//! `sub_mesh`) follows a skeleton of ordinary entities when its entity also has a
//! [`SkinnedMeshComponent`]: `joints` lists one entity per joint of the skin, in the order of the
//! skin's `joint_names`. Each frame every vertex is moved to `Σ weight · joint.GlobalTransform ·
//! inverse_bind`, so whatever moves the joints' `LocalTransform`s (scripts, `aphyn_animation`, the
//! editor) moves the mesh in every pass, shadows and depth-normals included. The skinned vertices are in
//! world space: the mesh entity's own `GlobalTransform` does not move them, except for a joint that is
//! empty, dead or past the end of `joints`, whose vertices stay in bind pose at the entity's transform.
//! Without a [`SkinnedMeshComponent`], or with a mesh without a skin, the mesh draws undeformed. A skinned
//! mesh is culled by the bounds of each joint's influenced vertices moved by that joint's matrix.
//!
//! Instead of listing the joints, add a [`SkinnedMeshJointResolverComponent`] whose `skeleton_root`
//! holds the joints. Once the entity's mesh is loaded, [`resolve_skinned_mesh_joints`] (an `Update`
//! system in [`SYSTEM_GROUP_RENDER`]) searches `NameComponent`s depth-first from that root (root
//! included, first match wins), writes the result into the entity's [`SkinnedMeshComponent`] (adding it
//! when missing; unmatched names are printed and left empty) and removes the resolver. It runs in the
//! editor too, so a saved scene stores the resolved `joints`, which prefabs and scenes remap like any
//! entity reference.
//!
//! ```ignore
//! use aphyn::*;
//!
//! // `mesh` is the handle of a skinned mesh asset whose joints are named "hip" and "knee"
//! let hip = ec.create_entity();
//! ec.add_component(hip, NameComponent("hip".into())).ok().unwrap();
//! ec.add_component(hip, LocalTransform::IDENTITY).ok().unwrap();
//! let knee = ec.create_entity();
//! ec.add_component(knee, NameComponent("knee".into())).ok().unwrap();
//! ec.add_component(knee, LocalTransform::IDENTITY).ok().unwrap();
//! set_parent(ec.as_mut(), knee, hip);
//!
//! let body = ec.create_entity();
//! ec.add_component(body, MeshComponent { mesh }).ok().unwrap();
//! ec.add_component(body, MaterialComponent { material }).ok().unwrap();
//! ec.add_component(body, SkinnedMeshJointResolverComponent { skeleton_root: hip }).ok().unwrap();
//! // or, without the resolver: SkinnedMeshComponent { joints: vec![hip, knee].into() }
//! ```
//!
//! #### Skybox
//!
//! [`SkyboxResource::shader`] names a `Shader` asset that draws the sky (empty by default: no sky).
//! It fills every pixel that opaque and alpha-tested geometry left empty, before transparents are
//! drawn, and also renders an `octahedral_size`² (128 by default) octahedral environment map with a
//! full mip chain, which lit materials sample for their ambient light. Both are redrawn for every
//! view, so an animated sky lights the scene as it changes. The shader builds on
//! `aphyn/skybox.wgsl` (see `aphyn_render`): it returns a color for `skybox_direction(in.ndc)`. The
//! engine ships a gradient sky as [`BUILTIN_SHADER_SKYBOX_GRADIENT`]:
//!
//! ```ignore
//! use aphyn::*;
//!
//! fn use_gradient_sky(mut skybox: ResMut<SkyboxResource>, shaders: Res<AssetStorageResource<Shader>>) {
//!     skybox.shader = shaders.get_registered(BUILTIN_SHADER_SKYBOX_GRADIENT).unwrap().clone();
//! }
//! ```
//!
//! Order such a `Start` system after [`SYSTEM_GROUP_RENDER`]. While the shader is missing or not
//! loaded, the screen is left as is and the ambient color stands in for the environment map; with a
//! sky, the ambient color is ignored by the standard materials. A custom shader reads the map from
//! `environment` / `environment_sampler` (group 0 bindings 9 and 10 in `aphyn/frame_bindings.wgsl`).
//!
//! A sky shader gets its own parameters through [`SkyboxResource::bind_group`], bound as `@group(1)`
//! (group 0 is the engine's `skybox_data`). Its entries are `(binding, GpuBindingOwned)` pairs of GPU
//! objects the game creates and writes itself; a write shows up in the next frame. The group is bound
//! in both skybox passes (screen and environment map), which a shader tells apart by
//! `skybox_data.is_octahedral`. A binding the shader declares but the group lacks fails the skybox draws:
//!
//! ```ignore
//! use aphyn::*;
//!
//! // the shader declares `@group(1) @binding(0) var<uniform> tint: vec4<f32>;`
//! fn use_tinted_sky(mut skybox: ResMut<SkyboxResource>, render_api: Res<RenderApiResource>, shaders: Res<AssetStorageResource<Shader>>) {
//!     let core = render_api.core();
//!     let tint = core.create_uniform_storage_buffer(Some("sky tint"), size_of::<Vec4<f32>>());
//!     write_buffer_elements_with(core, &tint, 0, 1, |_| Vec4::new(1.0, 0.6, 0.4, 1.0));
//!
//!     skybox.shader = shaders.get_registered("my_game/shaders/tinted_sky").unwrap().clone();
//!     skybox.bind_group = vec![(0, GpuBindingOwned::Buffer(tint))].into();
//! }
//! ```
//!
//! To change the tint later, write the buffer again (keep a clone of it, or take it from `bind_group`).
//!
//! #### Clustered lighting
//!
//! Lit fragments don't loop over every light: the view frustum is split into `CLUSTER_DIMS`
//! (16x9 screen tiles times 24 depth slices, spaced exponentially between the camera's near and far),
//! every point and spot light is assigned to the clusters its range (and, for spots, its cone)
//! touches, and a fragment shades only its cluster's lights plus every directional light.
//! [`ClusteredLightingResource::max_light_cluster_pairs`] sizes the light index list all clusters
//! share. A cluster has no cap of its own; pairs past the shared capacity are dropped (those lights go
//! dark in those clusters), which is printed once:
//!
//! ```ignore
//! use aphyn::*;
//!
//! fn make_room_for_many_lights(mut clustering: ResMut<ClusteredLightingResource>) {
//!     clustering.max_light_cluster_pairs = 1 << 20;
//! }
//! ```
//!
//! #### Shadows
//!
//! A light casts shadows when its `shadows` field is `true`. Directional lights get cascaded shadow
//! maps fitted to the view's frustum up to [`ShadowSettingsResource::distance`], spot lights one
//! perspective map over their `fov` and `range`; point lights ignore the flag for now. Every map is
//! a tile of one depth atlas ([`ShadowAtlasResource`]): `atlas_size / tile_size` squared tiles, a
//! directional light takes `cascade_count` of them, a spot light one, and a light that does not fit
//! gets no shadow (printed once). The atlas uses the same reversed depth as the view, so its
//! comparison sampler is `GreaterEqual` and the bias is added to the fragment's depth. Bias, normal offset, cascade split distribution and the other
//! knobs are global, in [`ShadowSettingsResource`]. Only templates with a
//! [`MaterialPassTarget::Shadow`](aphyn_render::MaterialPassTarget) pass cast shadows: the built-in
//! opaque, non-UI ones do (without alpha cutout); transparent and UI ones don't. A custom template
//! opts in by adding [`shadow_caster_template_pass`]:
//!
//! ```ignore
//! use aphyn::*;
//!
//! let caster = shaders.get_registered(BUILTIN_SHADER_SHADOW_CASTER).unwrap().clone();
//! template.passes.push(shadow_caster_template_pass(caster));
//! ```
//!
//! #### Depth-normals prepass
//!
//! Opaque geometry is drawn twice: at [`RENDER_ORDER_DEPTH_PREPASS`] a
//! [`MaterialPassTarget::DepthNormals`](aphyn_render::MaterialPassTarget) pass fills the view's
//! [`DepthTextureResource`] and [`SceneNormalsTextureResource`] (an `Rg16Float` texture of
//! octahedral-encoded world-space vertex normals), then the opaque pass shades with the normal it reads
//! back from group 0 binding 7 (`scene_normals` in `aphyn/frame_bindings.wgsl`) and keeps testing
//! depth with `GreaterEqual`. The built-in opaque, non-UI templates have this pass (with
//! [`BUILTIN_SHADER_DEPTH_NORMALS`], which discards like the opaque pass below `alpha_threshold`);
//! transparent and UI ones don't, and transparent lit materials shade with their own interpolated
//! normals. Pixels no prepass covered hold a cleared normal. A custom template whose shader uses the
//! standard inputs opts in with [`depth_normals_template_pass`]:
//!
//! ```ignore
//! use aphyn::*;
//!
//! let prepass = shaders.get_registered(BUILTIN_SHADER_DEPTH_NORMALS).unwrap().clone();
//! template.passes.push(depth_normals_template_pass(prepass));
//! ```
//!
//! #### Ambient occlusion
//!
//! Screen-space ambient occlusion (SSAO) is off by default. When [`SsaoResource::is_enabled`] is set, every
//! view computes it from the depth-normals prepass and opaque lit materials multiply their ambient term
//! by it; direct light, emission, unlit, UI and transparent materials are unaffected. So it shows only
//! with a nonzero ambient color ([`AmbientLightResource`] or the view's override). `radius` is the
//! view-space size of the sampled hemisphere, `bias` the view-space depth a sample must be behind the
//! scene to count, `intensity` scales the darkening and `sample_count` (at most [`SSAO_SAMPLES_MAX`])
//! trades quality for speed:
//!
//! ```ignore
//! use aphyn::*;
//!
//! fn enable_ssao(mut ssao: ResMut<SsaoResource>, mut ambient: ResMut<AmbientLightResource>) {
//!     ambient.color = Vec3::splat(0.3);
//!     ssao.is_enabled = true;
//!     ssao.radius = 0.5;
//! }
//! ```
//!
//! A custom shader reads the result from `ambient_occlusion` (group 0 binding 8 in
//! `aphyn/frame_bindings.wgsl`), which holds a 1x1 white texture while SSAO is off.
//!
//! #### Screen-space reflections
//!
//! Screen-space reflections (SSR) are off by default. When [`SsrResource::is_enabled`] is set, lit
//! materials (opaque and transparent) trace their reflection ray against the view's depth and,
//! where it hits on screen, replace the environment map's specular reflection with the scene's color
//! there, blurred by roughness. The color is the view's image after opaques and the sky, before
//! transparents, so transparents never show up in reflections, but transparent lit surfaces (water)
//! do reflect. Opaques reflect the previous frame's image (reprojected), transparents the current
//! one. `max_distance` is the ray's view-space length, `max_steps` caps the march's iterations,
//! `thickness` how far behind the scene a ray still hits, `depth_bias` how far behind it a ray must
//! be to hit at all (so a ray doesn't hit the surface it starts on; raise it if surfaces reflect
//! themselves, at the cost of missing contact reflections), surfaces rougher than `max_roughness` keep
//! the environment reflection, and `edge_fade` fades reflections out near the screen's edges. The
//! standard templates' `reflections` input (1 by default) scales a material's SSR; set it to 0 for
//! materials that shouldn't reflect the scene, like smoke:
//!
//! ```ignore
//! use aphyn::*;
//!
//! fn enable_ssr(mut ssr: ResMut<SsrResource>) {
//!     ssr.is_enabled = true;
//!     ssr.max_roughness = 0.5;
//! }
//!
//! *smoke_material.data.get_f32_mut("reflections").unwrap() = 0.0;
//! ```
//!
//! Only what's on screen reflects: off-screen and occluded content, and rays toward the camera, fall
//! back to the environment map. A custom shader reflects through `ssr_trace` (`aphyn/ssr.wgsl`).
//!
//! `debug_flags` and `history_mip_levels_max` are temporary profiling switches: `debug_flags` takes
//! `SSR_DEBUG_*` bits (0, the default path, for normal use). Besides diagnostics (skipping work, fixed
//! fetches), they select optional speedups that trade quality: `SSR_DEBUG_HALF_DEPTH`
//! (half-resolution depth), `SSR_DEBUG_HALF_HISTORY` (half-resolution history),
//! and `SSR_DEBUG_HALF_TRACE` (opaques traced in a separate pass at the depth's resolution with vertex
//! normals; with `HALF_DEPTH` a quarter of the pixels).
//!
//! #### Reading scene depth
//!
//! Material passes whose shader doesn't write depth (`depth_write: false` in its `GpuShaderDesc`, like
//! the built-in transparent and blended UI variants) can read the view's [`DepthTextureResource`]
//! through `scene_depth` (group 0 binding 16 in `aphyn/frame_bindings.wgsl`): their depth
//! attachment is read-only, so the same texture can be sampled. Passes that draw after the opaques
//! see the depth of every opaque; passes before them only what the depth-normals prepass wrote. Depth-writing
//! shaders (the opaque variants, the depth-normals prepass) get a 1x1 texture holding 0, the far
//! value, instead. The built-in templates don't read it; a custom transparent shader can fade where it
//! meets opaque geometry:
//!
//! ```ignore
//! // in a shader including "aphyn/frame_bindings.wgsl", created with depth_write: false
//! let scene = scene_view_depth_load(vec2<u32>(in.position.xy));
//! let own = view_depth_from_depth(in.position.xy, in.position.z);
//! color.a *= saturate((scene - own) / 0.5);
//! ```
//!
//! #### Materials
//!
//! A `Material` (`aphyn_render`) references a `MaterialTemplate` asset and stores a value for every
//! input the template declares. Templates contain no code: they list inputs (with defaults) and
//! passes, each pass being a shader asset, an order, a [`MaterialPassTarget`](aphyn_render::MaterialPassTarget)
//! and the mapping from inputs to shader bindings. The engine ships seven templates built on the
//! standard shader, registered under [`BUILTIN_TEMPLATE_OPAQUE_UNLIT`], [`BUILTIN_TEMPLATE_OPAQUE_LIT`],
//! [`BUILTIN_TEMPLATE_TRANSPARENT_UNLIT`], [`BUILTIN_TEMPLATE_TRANSPARENT_LIT`],
//! [`BUILTIN_TEMPLATE_UI_OPAQUE_UNLIT`], [`BUILTIN_TEMPLATE_UI_TRANSPARENT_UNLIT`] and
//! [`BUILTIN_TEMPLATE_UI_BLENDED_UNLIT`]. The transparent variants add their color to what is below them;
//! the blended UI one composites over it by alpha ([`alpha_blended_shader_desc`]), which antialiased text
//! needs, and like the transparent ones doesn't write depth. Their inputs are
//! `color`, `emission_color` (`Color`, linear), `metallic`, `roughness`, `alpha_threshold`, `reflections` (`F32`) and
//! the textures `color_tex`, `roughness_tex`, `metallic_tex`, `normal_tex`, `emission_tex`. The UI
//! variants draw geometry given in window pixels:
//!
//! ```ignore
//! use aphyn::*;
//!
//! let templates = res.get::<AssetStorageResource<MaterialTemplate>>().unwrap();
//! let shaders = res.get::<AssetStorageResource<Shader>>().unwrap();
//! let template = templates.get_registered(BUILTIN_TEMPLATE_OPAQUE_LIT).unwrap().clone();
//!
//! let mut material = render_api.create_material(templates, shaders, template, MaterialData::new());
//! *material.data.get_f32_mut("roughness").unwrap() = 0.8;
//!
//! let material = res.get_mut::<AssetStorageResource<Material>>().unwrap().insert(material);
//! entities.add_component(entity, MaterialComponent { material }).ok().unwrap();
//! entities.add_component(entity, MeshComponent { mesh }).ok().unwrap();
//! ```
//!
//! Order systems that create materials from the built-ins after [`SYSTEM_GROUP_RENDER`] in `Start`.
//! Changing a value through a `*_mut` accessor is enough; the material feature uploads changed
//! values before drawing.
//!
//! #### Writing and registering a feature
//!
//! A [`RenderFeature`] implements [`add_passes`](RenderFeature::add_passes), which runs once per
//! rendered view with mutable world access, the world's immutable resources (`ImmutableResourcesHolderRef`,
//! readable next to the mutable world) and the view's `ThreadPoolAccess`, and adds passes
//! through a [`RenderPassWriter`]. A pass is a `Send + 'static` closure
//! `FnOnce(&mut Self, &mut RenderPassCtx)`. Each added pass runs once, in sorted order, and gets the
//! feature back as `&mut Self` plus a [`RenderPassCtx`] holding the render API, the world, its immutable
//! resources (`imm`) and the same `ThreadPoolAccess`. Passes run one after another on the calling thread; the pool is there
//! to split CPU work inside `add_passes` or a pass (e.g. `execute_work_stealing_parallel`). GPU
//! buffers and gathered lists live in the feature and are reused across frames; the closure only
//! captures small per-pass values.
//!
//! ```rust,no_run
//! use aphyn_ecs::*;
//! use aphyn_render_features::*;
//!
//! #[derive(Default)]
//! struct VignetteFeature;
//!
//! impl VignetteFeature {
//!     fn draw(&mut self, ctx: &mut RenderPassCtx) {
//!         let _api = ctx.render_api.core();
//!     }
//! }
//!
//! impl RenderFeature for VignetteFeature {
//!     fn add_passes(
//!         &mut self,
//!         _world: WorldDataMut,
//!         _imm: ImmutableResourcesHolderRef,
//!         _thread_pool: ThreadPoolAccess,
//!         passes: &mut RenderPassWriter<Self>,
//!     ) {
//!         passes.add(RENDER_ORDER_POST_PROCESSING, |this, ctx| this.draw(ctx));
//!     }
//! }
//!
//! let mut registry = RenderFeatureRegistry::default();
//! assert!(registry.add_feature("vignette", VignetteFeature));
//! assert!(!registry.add_feature("vignette", VignetteFeature)); // the name is taken
//! ```
//!
//! #### Orders
//!
//! Orders are absolute. The stages are [`RENDER_ORDER_PREPARE`], [`RENDER_ORDER_ENVIRONMENT`], [`RENDER_ORDER_DEPTH_PREPASS`],
//! [`RENDER_ORDER_REFLECTIONS_DEPTH`], [`RENDER_ORDER_AMBIENT_OCCLUSION`], [`RENDER_ORDER_SHADOW`], [`RENDER_ORDER_LIGHT_CULLING`], [`RENDER_ORDER_OPAQUE`], [`RENDER_ORDER_SKYBOX`],
//! [`RENDER_ORDER_REFLECTIONS_HISTORY`], [`RENDER_ORDER_TRANSPARENT`], [`RENDER_ORDER_TRANSPARENT_COMPOSITE`] and
//! [`RENDER_ORDER_POST_PROCESSING`], followed by the engine's [`RENDER_ORDER_EXPOSURE`],
//! [`RENDER_ORDER_BLOOM`], [`RENDER_ORDER_COLOR_GRADING`] and [`RENDER_ORDER_GIZMOS`]. Passes with
//! equal order run in no defined relative order.
//!
//! #### Rendering a view
//!
//! The owner of the world calls [`render_view`](RenderFeatureRegistry::render_view) with the world,
//! a [`CurrentRenderingResource`](aphyn_render::CurrentRenderingResource) describing the camera
//! and the color target, and the `ThreadPoolAccess` handed to the features (the one the world's
//! schedules run on, or `ThreadPoolAccess::single_threaded()`), any number of times per frame.
//! Passes read the camera and target from that resource, which exists only during the call.
//!
//! The last argument is an optional `ProfileRecorder` (`aphyn_profiling`). With `Some`, each feature's
//! `add_passes` records a `ProfileSpanKind::RenderCollect` span and each executed pass a
//! `ProfileSpanKind::RenderPass` span with the pass order as `tag`, both named after the feature's
//! registration name. These are CPU times of encoding and submitting, not GPU times. The `ThreadPoolAccess` handed
//! to `add_passes` and to every pass carries a `ProfileCtx` named after the feature, so pool work they start is
//! recorded as job spans.
//!
//! #### Post-processing and gizmos
//!
//! Exposure, bloom and color grading are off by default; enable them through [`ExposureResource`],
//! [`BloomResource`] and [`ColorGradingResource`]. [`GizmosResource`] collects lines per
//! `RenderSpace` for the current frame; push them every frame they should appear.
//!
//! # How to maintain
//!
//! #### `render_view` steps
//!
//! Insert the view as `CurrentRenderingResource`, clone the world's `RenderApiResource` (one boxed
//! `Arc` per call), `collect_passes` (clear the list, call every slot's `add_passes` in registration
//! order, unstable-sort by order), call every entry's closure, clear the closures, remove the
//! resource. Without a `RenderApiResource` nothing is collected or run. With a recorder, `add_passes`
//! and every closure call are wrapped in `ProfileRecorder::measure`; the feature name is looked up as
//! `names.get_by_idx(slot)`, which holds because names are inserted in slot order and never removed.
//!
//! #### Globals feature
//!
//! [`GlobalsRenderFeature`] works in `add_passes`: it inserts [`GlobalBindingsResource`] on first
//! use, uploads the lights of every `StandardLightComponent` plus `CurrentRenderingResource::light`
//! and the `StandardUniformGlobal` (world-to-clip of the view, window-to-clip for the target size
//! with the [`ScreenSpaceResource`] depth range, `CurrentRenderingResource::ambient_light` when set,
//! else the [`AmbientLightResource`] color, else zero), and replaces [`DepthTextureResource`],
//! [`SceneNormalsTextureResource`] and [`TransparentTargetResource`] when their size differs from the
//! target. Its pass at [`RENDER_ORDER_PREPARE`] clears all three in one `clear_textures` pass (depth, like the shadow atlas, to 0: depth is reversed, 1 is
//! near and 0 is far, so every engine shader tests with `GreaterEqual`). The uploads are queued writes that land at the next
//! submit, which is before any draw. Lights are uploaded directional first; the uniform's
//! `directional_lights_count` marks where the clustered (point and spot) lights start. The uniform
//! also carries the frame time from `aphyn_time::TimeResource` (default when absent): `time`, `delta_time`, `frame_number`,
//! and `time_sin`/`time_cos` computed in `f64` from `(t / 8, t / 4, t / 2, t)` so they stay smooth after `time` itself
//! loses `f32` precision. It also applies [`ClusteredLightingResource::max_light_cluster_pairs`] to the bindings before writing the
//! uniform, which carries the resulting index capacity.
//!
//! It also lays out the view's shadows (`shadows.rs`): it inserts [`ShadowAtlasResource`] on first
//! use (a 1x1 atlas until a shadow is needed, then `atlas_size`), assigns each shadowed light its
//! tiles while gathering lights (`shadow_start`/`shadow_count` of `StandardGenericLight`), uploads
//! the `StandardShadowView`s (world-to-clip, atlas uv rect, cascade far depth) and writes each
//! view's world-to-clip into its own small caster uniform buffer. Directional cascades split
//! `[camera.near, min(camera.far, distance)]` by blending uniform and logarithmic splits with
//! `split_lambda`, bound each slice's corners (unprojected through the view's clip-to-world) by a
//! sphere of rounded radius and snap its center to the tile's texel grid, so the map neither
//! resizes nor shimmers while the camera moves; the ortho box reaches `caster_distance` behind the
//! slice. Light bases come from `look_rotation` (a proper rotation, so back-face culling holds).
//! Shadows depend on the camera, so they are rebuilt per view. The `PREPARE` pass also clears the
//! atlas when any view uses it.
//!
//! #### Clustering feature
//!
//! [`ClusteringRenderFeature`] runs after the globals feature and adds one pass at
//! [`RENDER_ORDER_LIGHT_CULLING`]. It resets the dropped-pairs counter and dispatches three compute
//! shaders sharing `aphyn/cluster_compute.wgsl` (the cluster math itself is `aphyn/clusters.wgsl` in
//! the render crate):
//!
//! 1. `cluster_prefix_count.wgsl`, one thread per cluster: counts the lights touching it,
//! 2. `cluster_prefix_scan.wgsl`, a single workgroup of 256 threads: each thread sums a contiguous
//!    chunk of clusters, the chunk sums are scanned in shared memory, then each thread writes its
//!    chunk's offsets; counts that don't fit into the index list are clamped and counted as dropped,
//! 3. `cluster_prefix_fill.wgsl`, one thread per cluster: repeats the tests and writes the lights at
//!    the cluster's offset.
//!
//! Each dispatch submits on its own, so every pass sees the previous one's writes. The result is
//! `cluster_grid[cluster] = { index: offset into cluster_light_indices, count }`. A cluster's box is the
//! view-space AABB of its frustum chunk, unprojected through the uniform's clip-to-view; the first and
//! last slices reach the camera's own near and far, because fragments outside
//! `[cluster_near, cluster_far]` are clamped into them. A light is a view-space sphere (its range
//! scaled like the view), and a spot is additionally culled with a cone-vs-sphere test against the
//! box's bounding sphere. Every 120th frame, until it has printed once, the pass reads the dropped
//! pairs back (a blocking GPU wait).
//!
//! #### SSAO feature
//!
//! [`SsaoRenderFeature`] is registered before the material feature, because its `add_passes` sets
//! [`AmbientOcclusionTextureResource`], which every material draw binds at group 0 binding 8: a 1x1
//! texture cleared to white once when [`SsaoResource`] is off or missing (no pass is added), else the
//! feature's target-size `Rgba8Unorm` texture (only `.x` is used), recreated when the size changes. The
//! standard shader clamps its pixel to the texture's size, so both read correctly. The pass at
//! [`RENDER_ORDER_AMBIENT_OCCLUSION`] runs after the depth-normals prepass and draws three fullscreen
//! triangles sharing `aphyn/ssao.wgsl` and one `SsaoUniform` (camera matrices, target size, settings):
//!
//! 1. `shader_ssao.wgsl` rebuilds the view-space position from depth through `clip_to_view` (so both
//!    projections work; view space looks down `+z`) and the normal from the scene normals, rotates a
//!    fixed 64-sample hemisphere kernel (generated once on the CPU, denser near the center) by a
//!    per-pixel interleaved-gradient-noise angle, and counts the samples the scene's depth is in front of,
//!    faded by distance against `radius`. Pixels no prepass covered (depth 0) stay 1,
//! 2. `shader_ssao_blur.wgsl` blurs horizontally into the feature's temp texture (instance 0), then
//!    vertically back (instance 1), weighting 9 taps by view-depth difference so occlusion doesn't
//!    bleed across edges.
//!
//! #### Skybox feature
//!
//! [`SkyboxRenderFeature`] is registered before the material feature and, like SSAO, sets a resource
//! every material draw binds: [`EnvironmentTextureResource`] (texture plus a `Linear` sampler, whose
//! mipmap filter is linear too). When [`SkyboxResource::shader`] resolves in `AssetStorageResource<Shader>`
//! it is the feature's `Rgba16Float` octahedral texture (recreated when `octahedral_size` changes, full
//! mip chain), and two passes are added:
//!
//! 1. at [`RENDER_ORDER_ENVIRONMENT`] (right after `PREPARE`, before anything samples it) the shader
//!    draws mip 0 with `is_octahedral = 1` and no depth, then `RenderApiResource::generate_mipmaps`
//!    box-filters the chain (no GGX prefilter; small seams at the octahedral folds are accepted),
//! 2. at [`RENDER_ORDER_SKYBOX`] it draws into the view's target with [`DepthTextureResource`] loaded,
//!    `is_octahedral = 0` and the view's clip-to-world. `skybox_vertex` puts the triangle at depth 0,
//!    the cleared (reversed) far value, so the shader's own `GreaterEqual` test passes exactly where
//!    nothing was drawn; no special `GpuShaderDesc` is needed.
//!
//! Each pass has its own small `SkyboxUniform` buffer at group 0, and both bind
//! [`SkyboxResource::bind_group`] as group 1 (possibly empty: groups the shader doesn't declare are
//! ignored). The group is read from the resource when the pass runs, not cloned in `add_passes`. Otherwise (no resource, empty handle, not
//! loaded) the resource gets a 1x1 texture cleared every view to the view's ambient color (the same
//! rule as the globals feature) and no pass is added; a single level samples the same at any lod, so
//! the standard shader's IBL reduces to that flat color.
//!
//! #### SSR feature
//!
//! [`SsrRenderFeature`] is registered after the globals feature (it writes the
//! `StandardSsrUniform` of [`GlobalBindingsResource`]) and before the material feature, because its
//! `add_passes` sets [`SsrTexturesResource`], which every material draw binds at group 0 bindings 12
//! (depth), 13 (history), 14 (a `Linear` sampler) and 15 (trace); binding 11 is the uniform. When
//! [`SsrResource`] is off or missing it writes the default uniform (`is_enabled = 0`), binds 1x1
//! fallbacks, drops every history and adds no pass. Otherwise:
//!
//! - it keeps one history per view target, keyed by the target texture's `GpuResourceId`: a texture
//!   of the target's format and size (half with `SSR_DEBUG_HALF_HISTORY`) with a mip chain capped by
//!   `history_mip_levels_max`, plus the world-to-clip it was captured with. A history is recreated
//!   (and marked invalid) when its size, format or level count changes, and dropped after
//!   `HISTORY_UNUSED_CALLS_MAX` `add_passes` calls without its target,
//! - the uniform carries the settings, the history's world-to-clip as `world_to_clip_previous`,
//!   `has_history` and `debug_flags`,
//! - at [`RENDER_ORDER_REFLECTIONS_DEPTH`] (after the prepass) the compute shader
//!   `shader_ssr_depth_copy.wgsl` writes [`DepthTextureResource`] as linear view depth into level 0
//!   of the feature's `R32Float` texture (`3e38` where nothing was drawn; with `SSR_DEBUG_HALF_DEPTH`
//!   at half size, the nearest of each 2x2), and `shader_ssr_depth_downsample.wgsl` fills up to
//!   `HIZ_LEVELS_MAX` levels with the nearest depth of the texels each covers (an odd size's last row
//!   and column fold into the last texel). A storage texture, because `R32Float` can't be a blended
//!   render target and the original depth stays attached while the lit passes that sample its copy
//!   draw. With `SSR_DEBUG_HALF_TRACE` the same pass then dispatches `shader_ssr_trace.wgsl`, which
//!   traces every texel of the depth texture (position rebuilt from linear depth, vertex normal from
//!   the scene normals) and stores `ssr_trace_hit` in an `Rgba16Float` texture of the same size,
//! - at [`RENDER_ORDER_REFLECTIONS_HISTORY`] (after the skybox, before transparents) it copies the
//!   target into the history (or, at half size, draws `shader_ssr_history_downsample.wgsl`, one
//!   bilinear tap per texel), generates its mips and stores the view's world-to-clip. The uniform
//!   already uploaded still holds the previous matrix, which is what the opaque pass (run before the
//!   copy) needs; the `TRANSPARENT` variants instead reproject with the current `world_to_clip`, since
//!   they draw after the copy.
//!
//! `ssr_trace_hit` (`aphyn/ssr_march.wgsl` in `aphyn_render`) clips the ray at the near plane, projects
//! it to the depth texture's pixels and to the screen's edge, and walks the pyramid: at each cell it
//! compares the ray's farther view depth across the cell (pixel position and the view depth's
//! numerator and denominator are linear on screen) with the cell's nearest depth; a ray in front of
//! the whole cell skips it and climbs a level, otherwise it descends, and at level 0 a ray behind by
//! more than `depth_bias` and less than `thickness` hits (one farther behind steps past the texel).
//! `max_steps` caps the iterations, and the start is IGN-jittered by up to a pixel. The hit is
//! refined with 5 bisection steps, rejected on surfaces facing away from the ray (scene normals) and
//! reprojected into the history. Confidence fades with the screen edges (of both the hit and its
//! reprojection), the ray's length and rays facing the camera. `ssr_trace` (`aphyn/ssr.wgsl`) adds the
//! roughness fade toward `max_roughness` and the material's `reflections`, and samples the history at
//! lod `roughness * (levels - 1)`. With `SSR_DEBUG_HALF_TRACE` the opaque variants read the trace
//! texture instead of marching: its 4 nearest texels weighted bilinearly and by `1 / (1e-3 + |depth
//! difference|)` against the fragment's view depth, averaging uvs by confidence.
//!
//! #### Material feature
//!
//! [`MaterialRenderFeature::add_passes`]:
//!
//! 1. gathers one item per mesh component of every enabled entity whose material resolves
//!    (template handle, material, instanced mesh handle or a raw pointer to the
//!    `BatchedMeshComponent`, `local_to_world`, visibility) and sorts them by `(template, material, kind,
//!    mesh)`, kind being instanced, then batched: a GPU-batched (arena) or CPU-batched (own buffers) mesh,
//!    chosen by the mesh's storage when the template has `should_use_vertex_batching` and the mesh is loaded
//!    and fits `MAX_VERTEX_COUNT_PER_BATCH`, or a CPU-batched `BatchedMeshComponent`. Before gathering, a
//!    `MeshBatchingResource` mode other than the last applied one (`applied_mode`, none at first) converts
//!    every mesh of `AssetStorageResource<StandardMesh>` with `RenderApiResource::convert_mesh`. Visibility is `in_camera` plus a `shadow_mask` bit per
//!    `ShadowAtlasResource` view (at most `SHADOW_VIEWS_MAX` = 64, so a `u64`), tested with
//!    `aphyn_math::Frustum`s built from `CurrentRenderingResource::world_to_clip` and each view's
//!    `world_to_clip` (the globals feature is registered first, so the views are already laid out).
//!    Shadow bits are only set when the template has a `Shadow` pass. Items with nothing to test
//!    (batched, `skip_frustum_culling`, mesh or template not loaded) are visible everywhere; items
//!    visible nowhere are dropped. After the sort, `keep_heavy_runs_instanced` turns every batched
//!    `(material, mesh)` run whose `indices_count / 3` times its item count reaches
//!    `MIN_INSTANCED_TRIANGLES` into `ItemMesh::Instanced` items (counted over all gathered items, so one
//!    decision serves the camera and the shadow views) and re-sorts that material's items,
//!    An entity whose `MeshComponent` mesh has a skin and that has a [`SkinnedMeshComponent`] becomes a
//!    skinned item instead: `skinning_matrices` appends its joint matrices to `skin_matrices` and returns
//!    the union of the skin's `joint_bounds` moved by them (the culling bounds); a visible one gets a
//!    `SkinnedItem` (entity, mesh, matrix range) in `skins` and an `ItemMesh::Skinned` item with an
//!    identity `local_to_world`. Skinned items are kind 0 but never batched, and their skin index is part
//!    of the sort key, so each one becomes its own instanced run,
//! 2. calls `RenderApiResource::upload_material_changes` once per material (snapshot-driven), then
//!    `RenderApiResource::defragment_meshes`, which may move meshes inside the arena, then `skin_meshes`:
//!    every visible skinned item's entity gets (or reuses, when `SkinnedVertices::fits`) an
//!    `aphyn_render::SkinnedVertices` in `skinned_vertices` and `RenderApiResource::skin_mesh` dispatches
//!    the skinning into it. Entries of entities not gathered this frame (`skinned_entities` holds culled
//!    ones too, so those keep their buffers) are dropped. The dispatch runs once per `render_view`, so a
//!    world rendered by several views is skinned several times per frame,
//! 3. resolves every arena mesh's `MeshSlot` (after the defragmentation, so the ranges are final for
//!    the frame), then lays out the frame's geometry and uploads it afterwards with few native writes
//!    (the layout records `InstanceWrite`/`CpuBatchWrite` descriptors; all instances go in one write, CPU
//!    batch sources in one vertex and one index write per run of ranges that follow each other).
//!    `split_material_chunks` splits each material's items into instanced and batched ones; when the
//!    batched items left are all one mesh (no `BatchedMeshComponent`, a single item counts), they need no
//!    batch and join the instanced ones, which then end with a run of that mesh (its `MeshSlot` or own
//!    buffers drawn like any instanced mesh). The instance and batch buffers are sized from that split.
//!    Laid out are per `(material, mesh)` run of the instanced items the camera-visible instance matrices,
//!    then, when any item of the run casts, one compacted range per shadow view (kept in
//!    `shadow_ranges`), into one growing `StandardInstanceBuffer` sized for all ranges; per material one
//!    instance per batched item (read by the batch copy, not drawn), then the batched items laid out by
//!    `layout_vertex_batches` once for the camera-visible items and, when any item casts, once per shadow
//!    view (ranges kept in `batch_shadow_ranges`). Each source gets the next vertex and index range of the
//!    growing batch vertex and index buffers; a new batch (an index range in `vertex_batches`) starts
//!    whenever the next source would push the batch past `MAX_VERTEX_COUNT_PER_BATCH` vertices. A
//!    `BatchedMeshComponent` is CPU-transformed (vertex colors taken as linear, copied as is) and written
//!    there, its indices offset to the vertices' absolute position; a GPU-batched mesh adds an
//!    `aphyn_render::BatchRequest` (arena source ranges, destination ranges, `base_vertex` = destination
//!    vertex, its instance). The requests, sorted by destination because the cursor only grows, are
//!    uploaded to a growing storage buffer and executed by `MeshArena::copy_batches`. The batch buffers
//!    are capped at `MAX_MESH_BUFFER_BYTES`; sources past that are not drawn and printed once. All ranges
//!    of the frame coexist in the buffers, so passes may run in any order,
//! 4. builds one draw per (template pass, geometry run) whose material has GPU data for that pass;
//!    a material whose template does not resolve or whose GPU data was never built is skipped and
//!    printed once (tracked in `logged`),
//! 5. stable-sorts the draws by order and adds one pass closure per distinct order, plus the
//!    transparent composite at [`RENDER_ORDER_TRANSPARENT_COMPOSITE`] when any pass targets
//!    `Transparent`.
//!
//! A draw binds group 0 to the globals (uniform at 0, lights at 1, shadow views at 2, shadow atlas at
//! 3, its comparison sampler at 4, cluster grid at 5, cluster light indices at 6, scene normals at 7 except
//! for `DepthNormals` passes, which render into them, [`AmbientOcclusionTextureResource`] at 8, [`EnvironmentTextureResource`] at 9 (texture) and 10 (sampler), the SSR uniform at 11, [`SsrTexturesResource`] at 12 to 15, and at 16 [`DepthTextureResource`] when the pass's shader has `depth_write: false` (core then attaches it read-only), else the feature's lazily created 1x1 `Depth32Float` cleared to 0), the material's uniform buffers
//! at their mapped `(group, binding)`, and every texture input whose texture or sampler binding the shader uses (core
//! reflects only the bindings a shader uses and ignores passed entries its layout lacks) resolved on each draw from the storage of
//! the template input's kind (`AssetStorageResource<StandardTexture>`, `<StandardTextureArray>` or
//! `<StandardCubemap>`), bound whole (`layer: None`). A missing asset, or data of another kind than the
//! input, falls back to the input's `MaterialTextureFallback` texture, array or cubemap of `RenderApiResource`. It draws into the view's target
//! (`Main`), [`TransparentTargetResource`] (`Transparent`, composited with alpha blending by
//! `shader_transparent_final.wgsl`) or [`SceneNormalsTextureResource`] (`DepthNormals`), always with
//! [`DepthTextureResource`]. A `Shadow` pass instead
//! repeats the draw once per shadow view with no color target, the atlas as depth, the tile as
//! viewport, that view's instance range and only that view's caster uniform at group 0 binding 0.
//! Other passes draw the camera range; empty ranges issue no draw. The caster shader declares no
//! other group 0 binding, so the atlas is never sampled by the pass that renders into it. Instanced draws
//! use the mesh's own buffers, or for an arena mesh the shared vertex and index buffers of its page (both
//! pages' buffers are cloned once per pass closure, since a loader may grow them) with the mesh's index
//! range and its first vertex as `base_vertex`. A skinned run (`DrawGeometry::Instanced::skin` other
//! than `NO_SKIN`) swaps the vertex buffer for its entity's `SkinnedVertices` with `base_vertex` 0 and
//! keeps the mesh's index buffer and range; it is skipped when the entry is missing or no longer fits the
//! mesh. Vertex batches (one indexed
//! draw per batch of the view's range) pass a one-element identity instance buffer. The batched pointers are only dereferenced inside
//! `add_passes`, while no entity can change; the item vec is cleared before returning.
//!
//! #### Built-ins
//!
//! [`insert_builtin_render_assets`] composes `aphyn_render::STANDARD_SHADER_WGSL` with the defines
//! `LIT` / `TRANSPARENT` / `UI` per variant, creates the shaders with [`standard_shader_desc`] and
//! registers them as `aphyn/shaders/<variant>`, then registers [`standard_material_template`] for
//! each as `aphyn/templates/<variant>`. Before that it registers the depth-only
//! `aphyn_render::SHADOW_CASTER_SHADER_WGSL` as [`BUILTIN_SHADER_SHADOW_CASTER`] and the standard shader
//! composed with `DEPTH_NORMALS` as [`BUILTIN_SHADER_DEPTH_NORMALS`], and `aphyn_render::SKYBOX_GRADIENT_SHADER_WGSL`
//! as [`BUILTIN_SHADER_SKYBOX_GRADIENT`] with the fullscreen desc (each once), and the opaque,
//! non-UI templates get a pass with each, at [`RENDER_ORDER_SHADOW`] and [`RENDER_ORDER_DEPTH_PREPASS`].
//! Every built-in template sets `should_use_vertex_batching` (not yet measured against instancing).
//! The standard pass and [`depth_normals_template_pass`] share one input-to-binding mapping
//! (`standard_template_pass`), so the prepass sees the same material data. It needs the `RenderApiResource`, so it runs in `Start`; asset
//! loading must run after it so material files can reference the built-in keys. A variant whose
//! template key is already registered is skipped: registering it again would leave the handles that
//! loaded materials hold unregistered, so they would save with an empty template.
//! [`insert_builtin_render_assets_to`] does the same on a resources holder, for worlds that load
//! assets before their `Start` pass (the editor's edit-mode world).
//!
//! #### Post-processing and gizmos
//!
//! Each post-processing feature reads its settings resource in `add_passes`, adds no pass when the
//! effect is off, and creates its shaders, samplers and uniform buffers lazily in its pass,
//! recreating its intermediate textures when the target size changes. Exposure and color grading
//! draw into their own texture and copy it back onto the target; bloom gathers pixels above the
//! threshold, then per layer downscales, blurs both directions and adds the layer back.
//! [`prepare_gizmos`] (an `Update` system in [`SYSTEM_GROUP_RENDER`]) moves the user's lines into
//! [`GizmosFrameResource`] once per frame, so every view of the frame draws them;
//! [`GizmosRenderFeature`] draws them in chunks of [`GIZMO_LINES_PER_DRAW_MAX`]. Fullscreen draws
//! and gizmo chunks rewrite shared buffers between draws, which is correct only because core
//! submits every draw on its own.
//!
//! #### Slot erasure
//!
//! The registry is `#[repr(C)]` and holds only `aphyn_ffi` types, because a game library
//! registers features into a registry owned by the host. Each feature becomes a `RenderFeatureFfi`,
//! an `FfiDroppable` box holding a `SlotState { value, types }` plus a `&'static` vtable with an
//! `extern "C-unwind"` `add_passes`, monomorphized on the side that called `add_feature`. The
//! registry owns one `FfiFnOnceVec<RenderPassInput, ()>` of pass closures; a [`RenderPassEntry`] is
//! `(order, slot, index)`. `RenderPassWriter::add` wraps the user closure in one taking a by-value
//! `RenderPassInput`, monomorphized in the registering binary, that casts the state pointer back to
//! `SlotState<T>` and rebuilds the `WorldDataMut` from the slot's types cache; the immutable resources are
//! read from that world, so the vtable carries no extra pointer for them. A slot builds that
//! cache from the first world it sees, so a registry is paired with one world for its whole life.
//! `ThreadPoolAccess` is `#[repr(C)]` and crosses the vtable by value; `RenderPassInput` stores it
//! lifetime-extended to `'static`, which holds because every pass runs before `render_view` returns.
//!
//! #### Allocation-free pass list
//!
//! The entry list, the closure vec, the material feature's items, geometry, shadow frusta and ranges, matrix scratch and draws, the globals
//! feature's light lists and the atlas's shadow views are cleared, not dropped, so they keep their capacity. Known exceptions: the ECS queries of the
//! material and globals features allocate every frame (`// todo` at the queries), the material
//! feature allocates its bind group lists per draw (`// todo`), and `render_view`, the globals, SSAO and
//! the material features clone `RenderApiResource` once per view.
//!
//! #### Dynamic library drop order
//!
//! A slot's drop function and vtable, and its pass closures, live in the binary that registered
//! the feature. A registry holding slots from a game library must be dropped before that library
//! is unloaded.

mod builtins;
mod clustering;
mod components;
mod feature;
mod gizmos;
mod globals;
mod material;
mod orders;
mod pass_list;
mod post_processing;
mod registry;
mod resources;
mod shadows;
mod skinning;
mod skybox;
mod ssao;
mod ssr;
mod utils;

pub use builtins::*;
pub use clustering::ClusteringRenderFeature;
pub use components::*;
pub use feature::*;
pub use gizmos::*;
pub use globals::*;
pub use material::*;
pub use orders::*;
pub use pass_list::*;
pub use post_processing::*;
pub use registry::*;
pub use resources::*;
pub use shadows::ShadowAtlasResource;
pub use skinning::resolve_skinned_mesh_joints;
pub use skybox::SkyboxRenderFeature;
pub use ssao::SsaoRenderFeature;
pub use ssr::SsrRenderFeature;
pub use utils::*;

use aphyn_asset_storage::AssetStorageResource;
use aphyn_ecs::{Schedule, WorldBehaviorBuilderMut, WorldDataBuilderMut};
use aphyn_render::{
    ComputeShader, Material, MaterialTemplate, MeshBatchingResource, Shader, StandardCubemap, StandardMesh, StandardTexture,
    StandardTextureArray,
};

pub const SYSTEM_GROUP_RENDER: &str = "aphyn_render";

pub const RENDER_FEATURE_GLOBALS: &str = "globals";
pub const RENDER_FEATURE_CLUSTERING: &str = "clustering";
pub const RENDER_FEATURE_SSAO: &str = "ssao";
pub const RENDER_FEATURE_SKYBOX: &str = "skybox";
pub const RENDER_FEATURE_SSR: &str = "ssr";
pub const RENDER_FEATURE_MATERIAL: &str = "material";
pub const RENDER_FEATURE_EXPOSURE: &str = "exposure";
pub const RENDER_FEATURE_BLOOM: &str = "bloom";
pub const RENDER_FEATURE_COLOR_GRADING: &str = "color_grading";
pub const RENDER_FEATURE_GIZMOS: &str = "gizmos";

// todo: bundle registration params
pub fn add_render_features_module_to(
    mut data: WorldDataBuilderMut,
    mut behavior: WorldBehaviorBuilderMut,
    render: &mut RenderFeatureRegistry,
) {
    let mut resources = data.resources_mut();
    resources.insert(AssetStorageResource::<Material>::new());
    resources.insert(AssetStorageResource::<MaterialTemplate>::new());
    resources.insert(AssetStorageResource::<Shader>::new());
    resources.insert(AssetStorageResource::<ComputeShader>::new());
    resources.insert(AssetStorageResource::<StandardMesh>::new());
    resources.insert(MeshBatchingResource::default());
    resources.insert(AssetStorageResource::<StandardTexture>::new());
    resources.insert(AssetStorageResource::<StandardTextureArray>::new());
    resources.insert(AssetStorageResource::<StandardCubemap>::new());
    resources.insert(GizmosResource::default());
    resources.insert(GizmosFrameResource::default());
    resources.insert(ScreenSpaceResource::default());
    resources.insert(AmbientLightResource::default());
    resources.insert(ShadowSettingsResource::default());
    resources.insert(ExposureResource::default());
    resources.insert(BloomResource::default());
    resources.insert(ColorGradingResource::default());
    resources.insert(ClusteredLightingResource::default());
    resources.insert(SsaoResource::default());
    resources.insert(SkyboxResource::default());
    resources.insert(SsrResource::default());

    behavior
        .get_mut(Schedule::Start)
        .group(SYSTEM_GROUP_RENDER)
        .insert_child_system(insert_builtin_render_assets);
    behavior
        .get_mut(Schedule::Update)
        .group(SYSTEM_GROUP_RENDER)
        .insert_child_system(prepare_gizmos);
    behavior
        .get_mut(Schedule::Update)
        .group(SYSTEM_GROUP_RENDER)
        .insert_child_system(resolve_skinned_mesh_joints);

    render.add_feature(RENDER_FEATURE_GLOBALS, GlobalsRenderFeature::default());
    render.add_feature(RENDER_FEATURE_CLUSTERING, ClusteringRenderFeature::default());
    render.add_feature(RENDER_FEATURE_SSAO, SsaoRenderFeature::default());
    render.add_feature(RENDER_FEATURE_SKYBOX, SkyboxRenderFeature::default());
    render.add_feature(RENDER_FEATURE_SSR, SsrRenderFeature::default());
    render.add_feature(RENDER_FEATURE_MATERIAL, MaterialRenderFeature::default());
    render.add_feature(RENDER_FEATURE_EXPOSURE, ExposureRenderFeature::default());
    render.add_feature(RENDER_FEATURE_BLOOM, BloomRenderFeature::default());
    render.add_feature(RENDER_FEATURE_COLOR_GRADING, ColorGradingRenderFeature::default());
    render.add_feature(RENDER_FEATURE_GIZMOS, GizmosRenderFeature::default());
}
