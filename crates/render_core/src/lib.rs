//! # aphyn_render_core
//!
//! A work-in-progress, ECS-independent GPU API on top of wgpu. [`RenderApiNew`] owns the device,
//! the queue, the window surface, and every GPU resource, and hands out [`GpuVertexBuffer`], [`GpuUniformStorageBuffer`],
//! [`GpuIndexBuffer`], [`GpuIndirectBuffer`], [`GpuIndexedIndirectBuffer`], [`GpuDispatchIndirectBuffer`], [`GpuTexture`], [`GpuSampler`],
//! [`GpuShader`] and [`GpuComputeShader`] handles. It is the only crate that names wgpu: `aphyn_render`, `aphyn_render_features`
//! and `aphyn_app` do all their GPU work through it. The `aphyn` facade re-exports it.
//!
//! # How to use
//!
//! Create a [`RenderApiNew`] from a window and its size in pixels, create resources through it,
//! and describe each draw with a [`GpuRenderPass`]. The window is anything that provides raw window
//! and display handles, such as `Arc<winit::window::Window>`:
//!
//! ```ignore
//! let api = RenderApiNew::new(window, [1280, 720]).unwrap();
//!
//! let shader = api.create_shader(Some("fullscreen"), wgsl, GpuShaderDesc::default()).unwrap();
//! let target = api.create_texture(Some("target"), [256, 256], GpuTextureDimension::D2, GpuTextureFormat::Rgba8UnormSrgb, 1);
//!
//! api.draw(
//!     &GpuRenderPass {
//!         label: Some("fullscreen"),
//!         shader: &shader,
//!         target: Some(GpuRenderPassTarget {
//!             view: &target,
//!             mip_level: 0,
//!             layer: 0,
//!             ops: GpuPassOps::Clear([0.0, 0.0, 0.0, 1.0]),
//!         }),
//!         depth: None,
//!         bind_groups: &[],
//!         vertex_buffers: &[],
//!         viewport: None,
//!         scissor: None,
//!     },
//!     0..3,
//!     0..1,
//! );
//! ```
//!
//! Failed operations return `None` or `false`, and shader and validation errors are printed.
//!
//! #### Command submission
//!
//! GPU-only work is recorded and submitted later: draws, dispatches, clears and texture/buffer copies
//! only append to the pending commands. They are submitted in one `queue.submit` by
//! [`RenderApi::flush`], and before every call that has to be ordered with the CPU: the buffer and
//! texture writes, [`RenderApi::read_texture`], [`RenderApi::read_uniform_storage_buffer`], and
//! [`RenderApi::draw_to_surface`], which flushes before presenting and also when it presents nothing.
//! Writing a buffer between two draws therefore still lands between them. Creating or dropping
//! resources, resizing and vsync submit nothing.
//!
//! [`RenderApi::set_sync_batching_mode`] takes a [`GpuSyncBatchingMode`] that picks how much of the
//! pending work is merged. Each mode includes the ones below it, and all of them give the same image,
//! so a weaker one helps to debug a frame. Switching submits the pending commands first.
//!
//! - `Passes` (the default): everything is recorded into one shared command encoder, and consecutive
//!   draws, clears and dispatches also share a pass where possible (see below).
//! - `CommandBuffers`: one shared command encoder, but every operation has its own pass.
//! - `QueueUploads`: every operation is encoded into its own command buffer, and a flush uploads them
//!   in one `queue.submit`.
//! - `None`: like `QueueUploads`, but every operation is submitted right away, so nothing is ever pending.
//!
//! With a shared encoder, wgpu validates the passes only when it is finished, at the flush, so a draw or
//! dispatch then returns `false` only for what the API
//! checks before encoding (missing resources, mismatched bindings or vertex layouts, failed pipelines,
//! a buffer smaller than the binding the shader declares, a texture both bound and rendered into
//! (except a read-only depth attachment, see below), a
//! scissor outside the target). Any other error is printed
//! at the flush and drops everything pending. `QueueUploads` and `None` encode every operation inside an
//! error scope, so each returns `false` on its own validation error.
//!
//! In `Passes` mode the last pass stays open, and the next operation joins it or ends it; operations are
//! never reordered. Dispatches join an open compute pass. A draw joins an open render pass, also one
//! started by a clear, when it has the same target and depth attachments (texture, mip level and layer)
//! and only `Load` ops. To keep passes long, group draws by target and write buffers before the first
//! of them, because these end the open pass:
//!
//! - a flush, and so every buffer or texture write and read, and every texture or buffer copy;
//! - an operation of the other kind, other attachments, or a `Clear` op, which starts a new pass;
//! - a draw that samples its read-only depth attachment after draws that did not attach it read-only,
//!   and a depth-writing draw after such a read-only pass;
//! - a draw whose shader has a writable storage binding, a clear of several color textures, and
//!   [`RenderApi::draw_to_surface`]. These always get a pass of their own.
//!
//! Every `create_*` method takes an optional label first. It names the resource in validation errors
//! and graphics debuggers; `None` falls back to a generic name such as `aphyn texture`. Bind group
//! layouts, bind groups, pipeline layouts, and pipelines are named after what they are made of, for
//! example `bind group [0: 'albedo', 1: sampler, 2: 'tint']` or `render pipeline 'blur' -> Rgba8Unorm`,
//! where an unlabeled resource shows as its kind. Passes are labeled the same way: [`GpuRenderPass`] and
//! [`GpuComputePass`] have a `label` field, and the clear methods take a label first. It names the wgpu
//! pass; `None` falls back to `aphyn render pass`, `aphyn compute pass` or `aphyn clear pass`.
//! Passes that may be shared (`GpuSyncBatchingMode::Passes`) are named `aphyn batched render pass` and
//! `aphyn batched compute pass` instead. Run with the `APHYN_RENDER_DEBUG_GROUPS` env var set to `1` or
//! `true` to wrap every operation in them in a debug group with its own label, visible in graphics
//! debuggers such as RenderDoc. It is read when the API is created and is off by default, because it
//! adds two commands per operation.
//!
//! [`RenderApiNew::create_shader`] returns `None` unless every `@location` input of `fs_main` is a
//! `@location` output of `vs_main` with the same type. Extra outputs are allowed. Pipeline errors,
//! such as a fragment output that does not fit the target format, only show at the first draw.
//! [`GpuShaderDesc`]'s `depth_compare` defaults to `GreaterEqual`, matching the engine's reversed
//! depth (1 is near, 0 is far, depth textures clear to 0). [`GpuShader::desc`] returns the desc a
//! shader was created with.
//!
//! A pass whose shader has `depth_write: false` and whose [`GpuRenderPassDepth`] loads
//! (`GpuPassOps::Load`) attaches its depth texture read-only, so the same pass may also bind that
//! texture and sample it (`texture_depth_2d`). With a depth-writing shader or a `Clear` op, binding
//! the depth attachment fails like any other texture that is both bound and rendered into.
//!
//! Draws and clears work on one mip level of one layer at a time: [`GpuRenderPassTarget`] and
//! [`GpuRenderPassDepth`] name the `mip_level` and `layer` they render into (`layer: 0` for a plain 2D
//! texture). A [`GpuBinding::Texture`] samples either all mip levels (`mip_level: None`) or only one
//! (`Some(level)`), so a pass can render mip level `n` while sampling level `n - 1` of the same texture,
//! which is how mipmaps are filled. Sampling a level that the same pass renders into fails, as does any
//! mip level out of range. [`GpuTexture::mip_level_count`] returns the number of levels.
//!
//! #### Texture arrays and cube maps
//!
//! [`RenderApi::create_texture`] takes a [`GpuTextureDimension`]: `D2`, `D2Array { layers }`, or `Cube`
//! (6 square layers in the order +X, -X, +Y, -Y, +Z, -Z). Invalid sizes are clamped instead of failing:
//! the layer count to `1..=`[`GpuLimits::max_texture_array_layers`], and a cube to a square of its larger
//! side. [`GpuTexture::dimension`] and [`GpuTexture::layer_count`] return what was created (1 for `D2`).
//!
//! A [`GpuBinding::Texture`] also takes a `layer`. `None` binds the texture in its own dimension
//! (`texture_2d`, `texture_2d_array` or `texture_cube` in WGSL, `texture_depth_*` for depth); `Some(layer)`
//! binds that single layer as a 2D view, matching `texture_2d` (and `texture_storage_2d`). A binding fails
//! when its view dimension differs from the shader's: a whole array does not bind to `texture_2d`, and a
//! whole cube does not bind to `texture_2d_array`. A plain 2D texture accepts `layer: Some(0)` like `None`.
//! A pass may render into one layer while sampling another layer of the same texture.
//!
//! [`RenderApi::write_texture`] and [`RenderApi::read_texture`] take the mip level and the layer, and
//! return `false` / `None` for a layer out of range.
//!
//! ```ignore
//! let array = api.create_texture(Some("tiles"), [64, 64], GpuTextureDimension::D2Array { layers: 4 }, GpuTextureFormat::Rgba8UnormSrgb, 1);
//! for (layer, pixels) in tiles.iter().enumerate() {
//!     api.write_texture(&array, 0, layer, pixels);
//! }
//! let binding = GpuBinding::Texture { texture: &array, mip_level: None, layer: None }; // texture_2d_array<f32>
//! ```
//!
//! [`RenderApiNew::clear_textures`] clears up to [`MAX_CLEAR_COLORS`] color textures ([`GpuClearColor`])
//! and an optional depth texture ([`GpuClearDepth`]) in one render pass without a shader, one mip level
//! of one layer each. It returns `false` when nothing is given, a texture is of the other kind, a mip
//! level or layer is out of range, or the cleared levels differ in size. [`RenderApiNew::clear_color_texture`] and
//! [`RenderApiNew::clear_depth_texture`] are shorthands for a single texture.
//!
//! [`RenderApiNew::copy_texture`] copies mip level 0 of every layer of one texture over mip level 0 of another.
//! The sizes and dimensions must match and the formats must be equal up to sRGB, so `Rgba8Unorm` and `Rgba8UnormSrgb`
//! can be copied into each other. It returns `false` otherwise, for depth textures, and for a texture
//! copied onto itself.
//!
//! [`RenderApi::read_texture`] reads one mip level of one layer of a color texture back to the CPU, as tightly
//! packed rows in the texture's format (4 bytes per pixel for the 8-bit formats, `Rg16Float` and
//! `R32Float`, 8 for `Rgba16Float`).
//! It flushes the pending commands with its copy and blocks until the GPU has finished all submitted work, so use it for tools and
//! captures, not every frame. It returns `None` for depth textures and missing mip levels or layers.
//! [`RenderApi::read_uniform_storage_buffer`] does the same for a whole uniform/storage buffer, e.g. to
//! read counters a compute shader wrote.
//!
//! Handles are `Clone`, and clones share one GPU resource with the same id. The resource is released,
//! and the bind groups and pipelines made from it are evicted, when the last clone is dropped. Handles
//! may outlive the [`RenderApiNew`] that created them, and dropping them then does nothing.
//!
//! Every handle has an `id()` method returning a [`GpuResourceId`], such as [`GpuTexture::id`], to tell
//! whether two handles name the same resource. Ids are equal only for the same resource, are not reused
//! after it is released, and differ between kinds, so a texture and a sampler never share one. They are
//! unique only within one [`RenderApiNew`] and its clones; separately created APIs may produce equal ids.
//!
//! All [`RenderApiNew`] methods and buffer writes take shared references, and the API is
//! `Send + Sync`, so it can be used from several threads. All threads share the pending commands;
//! without a shared encoder (`QueueUploads` and `None`), draws and dispatches from different threads encode in parallel. The `writer` closure of a `write_*_buffer_with`
//! method runs without any lock held, so it may call back into the API.
//!
//! [`RenderApiNew::clone`] returns another handle to the same device and resources, so resources
//! created through one clone can be drawn through any other. The API and its handles can be passed to
//! a dynamically loaded library and used from there.
//!
//! [`RenderApiNew::draw_to_surface`] draws into the window and presents the frame, so it is one draw
//! per frame. Its pass must have no `target`, and the load operation is passed separately. It returns
//! `false` without presenting if the frame cannot be acquired or the draw fails. An outdated or lost
//! surface is reconfigured and the frame skipped; a suboptimal one is drawn, presented, then
//! reconfigured.
//! [`RenderApiNew::resize_surface`] ignores zero sizes, and [`RenderApiNew::surface_size`] returns the
//! last accepted size. The surface starts with vsync (`Fifo`); [`RenderApi::set_vsync`]`(false)`
//! switches to `Immediate`, else `Mailbox`, else stays on `Fifo` when the surface supports neither.
//!
//! [`GpuVertexBuffer`] holds vertices or instances, as set by its [`GpuVertexBufferLayout`], which
//! computes tightly packed
//! attribute offsets and rejects duplicate shader locations. [`GpuUniformStorageBuffer`] holds
//! untyped bytes for bind groups, and [`GpuIndexBuffer`] holds `u32` indices. The
//! `write_*_buffer_with` methods take byte offsets and sizes; the size is clamped to the end of the
//! buffer, and the write returns `false` if the offset or the clamped size is not a multiple of 4.
//! The `writer` gets a [`GpuBufferWriter`] over the written range instead of a byte slice, because it
//! points into mapped staging memory that is uninitialized and may be write-combined: it can only be
//! written ([`write_at`](GpuBufferWriter::write_at), [`copy_from_slice`](GpuBufferWriter::copy_from_slice),
//! [`fill`](GpuBufferWriter::fill)) and split ([`slice`](GpuBufferWriter::slice),
//! [`chunks_exact`](GpuBufferWriter::chunks_exact)), never read. Bytes it leaves unwritten are undefined.
//!
//! [`RenderApi::copy_buffer`] copies bytes between two buffers of any kind, named through
//! [`GpuBufferRef`] (`&GpuVertexBuffer`, `&GpuIndexBuffer` and `&GpuUniformStorageBuffer` convert into
//! it). It is recorded like a dispatch, and returns `false` when both are the same buffer,
//! when an offset or the size is not a multiple of 4, or when a range does not fit its buffer. Growing a
//! buffer is creating a larger one and copying the old content into it.
//!
//! [`RenderApi::draw_indexed`] takes a `base_vertex` that is added to every index before the vertex
//! fetch, so meshes packed into one shared vertex buffer can keep indices relative to their own
//! first vertex.
//!
//! #### Indirect draws
//!
//! A [`GpuIndirectBuffer`] holds [`GpuDrawIndirectArgs`] (16 bytes each) and a [`GpuIndexedIndirectBuffer`]
//! holds [`GpuDrawIndexedIndirectArgs`] (20 bytes each, with the `base_vertex` of the command); `len()` is the
//! number of commands. [`RenderApi::draw_indirect`] and [`RenderApi::draw_indexed_indirect`] run the command
//! at one index, [`RenderApi::multi_draw_indirect`] and [`RenderApi::multi_draw_indexed_indirect`] a range of
//! commands; the indexed ones also take the index buffer. They return `false` for an empty buffer and for an
//! index or range past its end; an empty range draws nothing but still runs the pass's load operations.
//! `first_instance` must be 0, because `INDIRECT_FIRST_INSTANCE` is not requested. Counts and offsets inside
//! the commands are not checked on the CPU; wgpu's indirect validation skips commands outside the bound
//! buffers. Adapters without indirect execution (GLES3, WebGL2) fail every indirect draw, which
//! [`GpuLimits::supports_indirect_draws`] reports up front.
//!
//! ```ignore
//! let commands = api.create_indirect_buffer(Some("commands"), 2);
//! api.write_indirect_buffer(&commands, 0, &[
//!     GpuDrawIndirectArgs { vertex_count: 3, instance_count: 1, first_vertex: 0, first_instance: 0 },
//!     GpuDrawIndirectArgs { vertex_count: 3, instance_count: 1, first_vertex: 3, first_instance: 0 },
//! ]);
//! api.multi_draw_indirect(&pass, &commands, 0..2);
//! ```
//!
//! [`RenderApi::write_indirect_buffer`] / [`RenderApi::write_indexed_indirect_buffer`] write commands starting
//! at a command index and return `false` when they don't fit; the `write_*_indirect_buffer_with` methods are
//! the byte writers of the other buffers. [`RenderApi::read_indirect_buffer`] /
//! [`RenderApi::read_indexed_indirect_buffer`] read all commands back, blocking like
//! [`RenderApi::read_uniform_storage_buffer`]. Indirect buffers convert into [`GpuBufferRef`] for
//! [`RenderApi::copy_buffer`], and [`GpuBinding::IndirectBuffer`] / [`GpuBinding::IndexedIndirectBuffer`] bind
//! them to storage buffer bindings (not uniform ones), so a compute shader can write the commands a later
//! draw runs. A draw fails if its indirect buffer is also bound to a writable storage binding of the same pass.
//!
//! Buffers may be empty, and writes to an empty buffer return `false`. A draw with an empty vertex
//! or index buffer returns `false`, even when its ranges are empty. An empty [`GpuUniformStorageBuffer`]
//! can be bound where the shader's binding fits into 4 bytes; a larger binding makes the draw fail.
//!
//! A draw fails unless the pass's vertex buffers supply every attribute the shader declares, with
//! the same type, and no two of them supply the same location. Attributes the shader does not read
//! are allowed.
//!
//! Bind groups are matched by position: `bind_groups[n]` binds `@group(n)`. A pass needs at least one
//! entry per group up to the shader's highest declared group, including groups the shader leaves empty.
//! Bindings and groups the shader does not declare are ignored, so one set of bindings can serve shaders
//! that use only part of it. A draw fails if a declared binding is missing or has the wrong type, or if
//! any group of the pass lists the same binding index twice.
//!
//! [`GpuBindingOwned`] has the same variants as [`GpuBinding`] but holds cloned handles, so bindings can be
//! stored, e.g. in a resource; [`GpuBindingOwned::as_binding`] borrows one for a pass.
//!
//! A shader's reflected bindings are readable without a GPU round trip, e.g. to find where a uniform
//! struct member lives before writing it:
//!
//! ```ignore
//! let entry = shader.bind_group_layout_entry(1, 0).unwrap(); // @group(1) @binding(0)
//! let color = entry.member("color").unwrap();
//! assert_eq!(color.ty, GpuBufferMemberTy::Float4);
//! api.write_uniform_storage_buffer_with(&buffer, color.offset, 16, |mut bytes| bytes.copy_from_slice(&rgba));
//! ```
//!
//! #### Compute shaders
//!
//! [`RenderApi::create_compute_shader`] returns a [`GpuComputeShader`], a separate type from
//! [`GpuShader`]. Its WGSL needs a `@compute fn cs_main`; creation returns `None` without it, on
//! invalid WGSL, and when the pipeline fails validation (compute pipelines are created right away, not
//! at first use). It reflects bind group layouts like a render shader, plus
//! [`workgroup_size`](GpuComputeShader::workgroup_size) from `@workgroup_size`. A [`GpuComputePass`]
//! names the shader, its bind groups (matched like a draw's), and the number of workgroups per axis:
//!
//! ```ignore
//! let shader = api.create_compute_shader(Some("particles"), wgsl).unwrap();
//! let [size_x, ..] = shader.workgroup_size();
//!
//! api.dispatch(&GpuComputePass {
//!     label: Some("particles"),
//!     shader: &shader,
//!     bind_groups: &[&[(0, GpuBinding::Buffer(&params)), (1, GpuBinding::VertexBuffer(&particles))]],
//!     workgroups: [particle_count.div_ceil(size_x), 1, 1],
//! });
//! ```
//!
//! Dispatches are recorded in order with draws, so later draws and dispatches see their writes.
//!
//! [`RenderApi::dispatch_indirect`] takes its workgroup counts from a [`GpuDispatchIndirectBuffer`] of
//! [`GpuDispatchIndirectArgs`] (`x`, `y`, `z`; 12 bytes each), so one compute shader can size the next dispatch.
//! Its [`GpuIndirectComputePass`] is a [`GpuComputePass`] without `workgroups`, and the command is picked by index.
//! The buffer is created, written, read back, copied and bound like the indirect draw buffers
//! ([`RenderApi::create_dispatch_indirect_buffer`], [`RenderApi::write_dispatch_indirect_buffer`],
//! [`RenderApi::read_dispatch_indirect_buffer`], [`GpuBinding::DispatchIndirectBuffer`]), and the dispatch fails on
//! the same conditions as an indirect draw (see Indirect draws). Counts above the device limit are not checked on
//! the CPU; wgpu's indirect validation skips that dispatch.
//!
//! ```ignore
//! let args = api.create_dispatch_indirect_buffer(Some("cull args"), 1);
//! api.dispatch(&GpuComputePass {
//!     label: Some("cull"),
//!     shader: &cull,
//!     bind_groups: &[&[(0, GpuBinding::DispatchIndirectBuffer(&args))]],
//!     workgroups: [1, 1, 1],
//! });
//! api.dispatch_indirect(&GpuIndirectComputePass { label: Some("shade"), shader: &shade, bind_groups: &[] }, &args, 0);
//! ```
//!
//! The device is requested with wgpu's default limits, except that it asks for 6 storage textures per
//! shader stage when the adapter supports that (the default is 4). [`RenderApi::limits`] returns the
//! granted [`GpuLimits`], so a caller can pick a shader variant that fits.
//!
//! #### Storage bindings
//!
//! `texture_storage_2d` and `texture_storage_2d_array` bindings reflect as [`GpuBindingTy::StorageTexture`]
//! with the format, a [`GpuStorageTextureAccess`] and the view dimension. Supported formats are `rgba8unorm`,
//! `rgba16float` and `r32float`; `read_write` only with `r32float`, the one format that supports it portably.
//! Any other storage texture fails shader creation. They are bound with [`GpuBinding::Texture`]; the texture's format
//! must equal the declared one, and the binding must select a single mip level (`Some(level)`, or
//! `None` for a texture with one level). A whole array (`layer: None`) binds to `texture_storage_2d_array`,
//! one layer of an array or cube to `texture_storage_2d`; a whole cube can't be a storage binding. Writable storage textures and buffers are visible to fragment
//! and compute shaders, read-only ones to every stage. `Rgba8UnormSrgb`, `Rg16Float` and `Depth32Float`
//! textures can't be storage textures.
//!
//! [`GpuBinding::VertexBuffer`] and [`GpuBinding::IndexBuffer`] bind a vertex or index buffer to a
//! storage buffer binding, so a compute shader can fill geometry or instances that a draw then reads.
//! They are rejected for uniform bindings and when empty. A storage `array<T>` must match the
//! buffer's layout: WGSL aligns `vec3` to 16 bytes, while vertex attributes are tightly packed.
//!
//! # How to maintain
//!
//! #### Dependencies
//!
//! This crate sits below `aphyn_render`, which re-exports [`GpuVertexBufferLayout`], its entry types
//! and [`GpuFilterMode`] (as `FilterMode`) from here. `aphyn_render_features` and `aphyn_app` depend on it
//! directly. It must not depend on `aphyn_render`. It depends on `aphyn_serialization`
//! (which is ECS-free) only so that [`GpuShaderDesc`] and its parts derive `Serializable`, because
//! shader assets store them. The `aphyn` facade glob-re-exports
//! it next to `aphyn_render`; no names clash, since `aphyn_render`'s buffer types are named `Typed*`
//! and the shared types are the same items. Keep new public names distinct from `aphyn_render`'s.
//!
//! #### FFI
//!
//! [`RenderApiNew`] is an `FfiDroppable` holding an `Arc<RenderApiInner>` plus a static vtable of
//! `extern "C-unwind"` functions, so all wgpu work runs in the binary that created the API. `RenderApiInner` holds the device, queue,
//! surface and state, and implements every operation. The public methods keep Rust signatures and
//! convert their arguments to private `#[repr(C)]` mirrors before calling the vtable: `FfiRenderPass`
//! for [`GpuRenderPass`], `FfiComputePass` for [`GpuComputePass`] and [`GpuIndirectComputePass`] (without the workgroups,
//! which `dispatch_fn` takes as a separate argument), `FfiRange` for ranges, `FfiArray` for arrays passed by value, `FfiOption`,
//! `FfiSliceRef` and `FfiStrSliceRef`. Bind groups cross as one flat slice of entries tagged with their
//! group, plus the group count, because nested `FfiSliceRef`s can't be read through a reference; this
//! costs one `Vec` per draw. `Option<&T>` fields are ABI-stable as they are. Buffer writers cross as an
//! `FfiFnMutMut` taking a `#[repr(C)]` [`GpuBufferWriter`] (pointer and length into the
//! `QueueWriteBufferView`'s `WriteOnly` range), whose `'static` lifetime is a lie the wrapper keeps safe by
//! only passing it on to the caller's `FnOnce(GpuBufferWriter)`. Its methods write with
//! `ptr::copy_nonoverlapping` / `ptr::write_bytes` and never read, which is what `WriteOnly` permits. `RenderApiNew::new` is generic over
//! the window, so it only runs in the creating binary. Handle accessors such as [`GpuTexture::size`]
//! read `#[repr(C)]` fields directly, and handles release through `SharedResourceGuard`. Every new
//! method needs a vtable entry and an `ffi_*` function in `RenderApiNew::from_inner`.
//!
//! #### Resources and caches
//!
//! Handles store a `VersionIndex` into the collections of `RenderApiResources`. [`GpuResourceId`]
//! wraps a `ResourceKey`, the kind of the resource plus its whole `VersionIndex`, so a slot reused
//! after a release gets a new version and a new id. All buffer kinds share one collection and map to
//! `ResourceKey::Buffer`. Bind group layouts, bind groups, pipeline layouts, and pipelines are created
//! on first use and cached by value in `RenderApiCache`. Pipelines are keyed by the shader, the target formats, and the vertex
//! buffer layouts of the pass, so one shader can be drawn with differently laid out buffers.
//! A failed pipeline is cached as `None`, so its error prints once and later draws with the same key
//! fail without retrying. It is evicted with its shader, like a successful one. A compute pipeline
//! depends on nothing but its shader, so `create_compute_shader` builds it eagerly and the
//! `ComputeShaderResource` owns it; releasing a compute shader evicts nothing from the caches.
//!
//! Bind group and pipeline creation run outside the error scope of a draw or dispatch, and wgpu's
//! default handler panics on errors there. Everything that could fail at that point is rejected
//! before: `GpuBindingTy::accepts` checks the resource kind, texture format, sample kind, buffer usage
//! and non-zero size, and reflection rejects storage textures whose layout could fail validation
//! (`read_write` on formats other than `R32Float`).
//!
//! `GpuBindingTy::visibility` adds `COMPUTE` to every layout entry, so render and compute shaders
//! with the same bindings share bind group layouts and bind groups. Vertex, index and all indirect buffers are
//! created with `STORAGE` usage, and `Rgba8Unorm`, `Rgba16Float` and `R32Float` textures with
//! `STORAGE_BINDING`. The device requests `FLOAT32_FILTERABLE` when the adapter has it, because
//! texture bindings are declared filterable; without it, sampling an `R32Float` texture fails at draw.
//!
//! Labels cross the FFI boundary as `FfiOption<FfiStrSliceRef>` and are copied into the resources,
//! so the cache can name what it creates. Those names are built from the cache keys on a cache miss
//! only, which is why shared layouts are named by their entries rather than by a shader. Pass labels
//! cross the same way, inside `FfiRenderPass` / `FfiComputePass` or as a clear's argument. The single-texture
//! clears are built on the wrapper side and cross as one `clear_textures` call. Texture
//! views and command encoders keep fixed labels; a batched encoder holds passes of many operations, and a
//! shared pass holds many operations, whose labels only show as debug groups (`has_debug_groups`).
//!
//! Each `TextureResource` has a view of all mip levels and one view per level, both in the texture's own
//! view dimension, and for arrays and cubes also one 2D view per layer and one per (mip level, layer), all
//! created with the texture (a 2D texture has no per-layer views; its layer 0 resolves to the plain ones).
//! The view lists are `Arc<[_]>` because resources are cloned out of the lock. wgpu's default view
//! dimension is wrong for a 1-layer array and a 6-layer array, so every view sets it explicitly. A cube is
//! a 6-layer `D2` wgpu texture; only its views differ. Render attachments and clears always use a
//! per-(level, layer) view (`TextureResource::attachment_view`), because wgpu only renders into single-mip,
//! single-layer views. Texture bind group entries store the selected mip level and layer, so binding
//! different levels or layers of one texture creates different bind groups, and releasing the texture
//! evicts all of them. `create_texture` clamps the dimension before calling wgpu, because texture creation
//! runs outside any error scope and an invalid size would panic.
//!
//! Each resource has one `ResourceGuard` with a `Weak` reference to the state. Its drop removes the
//! resource and evicts what keeps the wgpu object alive: the bind groups that use a texture, sampler,
//! or buffer, or the pipelines of a shader. Bind group layouts and pipeline layouts stay cached,
//! because they are keyed by value and reference no resources. wgpu keeps resources alive for work
//! already submitted, so releasing right after a draw is safe.
//!
//! Handles share the guard through a `SharedResourceGuard`, a `#[repr(C)]` pointer to a heap header
//! holding an `AtomicUsize` strong count, an `extern "C-unwind"` drop function, and the guard. Cloning
//! increments the count in place, so it works from any binary. The last drop calls the function
//! pointer, so `ResourceGuard::drop` always runs in the binary that created the API. The orderings
//! follow `Arc`: a relaxed increment, a release decrement, and an acquire fence before the drop.
//! A plain `Arc` is not used because its layout and drop code are not stable across binaries.
//!
//! #### Locking
//!
//! One `Mutex` guards `RenderApiResources` and `RenderApiCache`. It is held only to look resources up
//! and to resolve or create cached objects; operations clone the wgpu objects they need (pipelines,
//! bind groups, buffers, texture views; all reference-counted) out of it and release it before encoding,
//! submitting, writing, or waiting for the GPU. wgpu error scopes are per thread (`push_error_scope`
//! returns a guard that is popped on the same thread), so a scope may be open without the lock and two
//! threads never see each other's errors. Pipeline creation in `RenderApiCache::get_or_create_pipeline`
//! still runs under the lock, so two threads drawing with the same new key don't both build it and
//! the failed-pipeline entry is inserted once. `create_shader` compiles its module unlocked and locks
//! only to insert it; `create_compute_shader` locks to get the pipeline layout, then builds the pipeline
//! unlocked inside its scope.
//!
//! A second `Mutex` guards the surface and is held from acquire to present, so waiting for a frame does
//! not block other threads from creating resources, and a resize cannot reconfigure the surface while a
//! frame is acquired. Always lock the surface first, then the state. `ResourceGuard` locks the state on
//! drop, so no handle may be dropped while the state lock is held, since any drop may be the last
//! clone's. Cloning a handle takes no lock. Removing a resource only drops wgpu objects, and `writer`
//! closures run unlocked, so neither does this; the wgpu objects cloned out of the state are not
//! handles, and wgpu keeps them alive on its own.
//! A third `Mutex` guards `PendingCommands`. It is never locked while the state is held (`encode_pass`
//! releases the state before recording), and may be locked while the surface is held. Recording into
//! the shared encoder or an open pass happens under it, so batched draws from several threads serialize; unbatched ones encode unlocked and
//! lock only to append. Submitting runs under it, so commands reach the queue in the order they were
//! appended.
//! `read_texture` and `read_buffer` (behind `read_uniform_storage_buffer`) copy into a fresh `MAP_READ`
//! buffer (texture rows padded to `COPY_BYTES_PER_ROW_ALIGNMENT`) and poll the device without the lock,
//! so other threads are not blocked while one waits for the GPU.
//!
//! #### Surface
//!
//! `RenderApiNew::new` creates an instance on the primary backends (`WGPU_BACKEND` overrides them), an
//! adapter compatible with the surface, the device, and the queue. The window is moved into an `Arc`
//! wrapper (`SharedWindow`, which adds the `Debug` that `WgpuHasDisplayHandle` needs) and shared between
//! the instance, as its display handle, and the surface; wgpu requires the display handle for GLES on
//! Wayland and forbids passing a different one to `create_surface`. The surface uses
//! `SurfaceColorSpace::Auto`. It picks the first sRGB surface format if there is one, because the format
//! is only known at runtime and is often not a [`GpuTextureFormat`]; this is why `PipelineKey::target`
//! stores a `wgpu::TextureFormat`. [`RenderApi::new_headless`] builds the API without a surface (and returns
//! `None` without an adapter); tests use it, including GPU tests of the crates above.
//! The window bound uses `raw-window-handle` traits so that this crate does not depend on winit and
//! callers do not need wgpu.
//!
//! #### Shader reflection
//!
//! `create_shader` parses the WGSL with naga to derive the bind group layouts and the `@location`
//! attributes of `vs_main`, from its arguments and struct members. The layouts are public
//! [`GpuBindGroupLayoutEntry`] values (binding, [`GpuBindingTy`], and for buffers the reflected size
//! and the [`GpuBufferMember`]s of a struct type: name, byte offset, [`GpuBufferMemberTy`]; `Other`
//! for nested or non-32-bit members). They live in one `FfiArc` shared by the `ShaderResource` and
//! every clone of the [`GpuShader`], so [`GpuShader::bind_group_layouts`] reads them without locking;
//! the caches key bind group and pipeline layouts by the `(binding, ty)` projection only. Entry points must be
//! named `vs_main` and `fs_main`, and both must exist. Textures reflect with a [`GpuTextureViewDimension`]:
//! naga's non-arrayed 2D images as `D2`, arrayed 2D images as `D2Array`, non-arrayed cubes as `Cube`.
//! Cube arrays, 1D and 3D textures, multisampled textures and cube storage textures are rejected.
//! The `@location` inputs of `fs_main` are checked against the outputs of `vs_main` by location and
//! naga `TypeInner`; builtins and interpolation are not compared. `create_compute_shader` shares
//! `reflect_bind_group_layouts` and reads the workgroup size of `cs_main` instead of the stage
//! interface. Like wgpu's automatic layouts, reflection covers only the globals the entry points
//! (`vs_main` and `fs_main`, or `cs_main`) use: those named by an `Expression::GlobalVariable` in
//! the entry point or in any function it calls, directly or transitively (`used_globals`). Unused
//! globals take no binding slot and are not checked, so an unsupported binding type is rejected only
//! when it is used.
//!
//! #### Draws
//!
//! Copies encode through `RenderApiInner::record`, which appends to `PendingCommands` (the shared encoder,
//! or a finished command buffer, depending on the `GpuSyncBatchingMode`). Draws and clears go through
//! `record_render_pass` and dispatches through `record_compute_pass`, which use the open pass in `Passes`
//! mode and fall back to `record` with a pass of their own otherwise.
//! `PendingCommands::submit` submits them. Draws and dispatches resolve their bind groups through the
//! caches (`resolve_bind_groups`, shared by both) and a draw its pipeline too. `encode_pass` rejects empty vertex and index buffers before any wgpu
//! call, because wgpu panics on slices of empty buffers. It also rejects a texture that is both bound
//! and an attachment at the same level and a scissor outside the attachments, and draws and dispatches
//! reject a buffer smaller than the reflected binding size (`are_buffer_bindings_large_enough`), because in batched mode
//! these errors would only show at the flush and take the whole batch with them. Callers rewrite one
//! buffer between draws, such as the gizmo and post-processing buffers of `aphyn_render_features`.
//! Indirect draws pass the indirect buffer's id to `encode_pass`, which resolves it with the other buffers
//! and hands the `wgpu::Buffer` to the draw closure. Their range checks, the `INDIRECT_EXECUTION` downlevel
//! flag (read from the adapter at creation) and the indirect-vs-writable-storage usage conflict are all
//! checked before encoding for the same batching reason. A single-command call is a one-element range and
//! encodes `draw_indirect`, longer ranges `multi_draw_indirect`, which wgpu emulates where not native.
//! `dispatch` and `dispatch_indirect` share `encode_compute_pass` the same way, and both pass kinds reject an indirect
//! buffer bound writable in the same pass through `is_buffer_bound_writable` (`can_run_indirect` checks the ranges).
//! The args structs serialize field by field as little-endian `u32`/`i32`, matching wgpu's layouts.
//! A `Queue::write_buffer` lands before the next submit, so the writes, `write_texture` and the reads
//! flush first; without that, every draw recorded before the write would silently read its data.
//!
//! #### Shared passes
//!
//! `PendingCommands::open_pass` is a wgpu pass with its lifetime forgotten, which locks the shared encoder
//! until it is dropped. `shared_encoder` and `submit` drop it first, so always get the encoder through
//! them. `RenderPassKey::can_join` decides whether a draw joins. The attachments are compared by
//! `VersionIndex`, which is never reused, so a released texture can't match a new one. A draw that doesn't
//! write depth may join a pass with writable depth unless it binds that depth. Surface draws, shaders with
//! writable storage bindings and clears of several colors have no key and are never shared.
//!
//! wgpu tracks resource usage per render pass but per dispatch in a compute pass. Dispatches therefore
//! still get barriers between them, while two draws in one pass don't, and one of them writing a resource
//! that the other reads fails validation. That is why writable storage bindings rule out sharing; the
//! attachments need no extra check, since every draw is already checked against the same ones.
//!
//! `RenderPassState` and `ComputePassState` remember the pipeline, bind groups, buffers, viewport and
//! scissor set in the pass and skip setting them again. A draw without a viewport or scissor gets the full
//! attachment, so it doesn't inherit those of the previous draw. Any new per-draw state must be added there.
//!
//! #### Buffer sizes
//!
//! Vertex and index buffers are allocated with their exact size. A uniform or storage buffer is
//! allocated rounded up to `COPY_BUFFER_ALIGNMENT` and at least that, because a binding cannot be empty,
//! while its handle reports and writes stay within the requested size. `Queue::write_buffer_with`
//! panics on writes whose offset or size is not a multiple of 4, so `write_buffer_resource_with`
//! rejects them first.

mod buffers;
pub use buffers::*;

mod pending_commands;
pub use pending_commands::*;

mod render_api;
pub use render_api::*;

mod render_state;
pub use render_state::*;
