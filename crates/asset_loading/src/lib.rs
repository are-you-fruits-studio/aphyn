//! # aphyn_asset_loading
//!
//! Loads engine assets — textures, texture arrays, cube maps, materials, meshes, audio clips, fonts, prefabs, multi-prefabs, and scenes — from
//! asset files on disk into the world's asset storages, registered under a key so the rest of
//! the engine can reference them by name, instantiates or records prefabs and multi-prefabs, and spawns the
//! bootstrap scene.
//!
//! # How to use
//!
//! Every asset is identified by a **key**: the `/`-separated path, relative to the `assets/`
//! directory, of a small JSON *asset file* with the `.asset` extension. The file declares an
//! `asset_type` (`"texture"`, `"texture_array"`, `"cubemap"`, `"material"`, `"material_template"`, `"shader"`, `"compute_shader"`,
//! `"mesh"`, `"audio_clip"`, `"animation_clip"`, `"prefab"`, `"multi_prefab"`, `"scene"`, `"font"`, or `"struct"`) and the asset's settings, and usually points
//! at a raw payload (image, `.wgsl`, `.obj`/`.glb`, `.wav`, `.ttf`/`.otf`) by a further `assets/`-relative path; an empty
//! payload path loads a placeholder asset (except for shaders). The module is part of the engine's
//! default modules (`add_default_modules_to`), which also registers the texture, texture-array, cube-map, material,
//! template, shader, mesh, and audio-clip storages it fills.
//!
//! A shader's `.wgsl` file is a payload, not an asset: only its `.asset` file is loaded. The WGSL
//! may use `#include` and `#ifdef`-style directives (see `WgslComposer` in `aphyn_render`); an
//! include path is either an engine part (`aphyn/standard_bindings.wgsl`, ...) or an
//! `assets/`-relative file. The built-in shaders and material templates of `aphyn_render_features`
//! are registered under `aphyn/shaders/...` and `aphyn/templates/...` before assets load, so asset
//! files can reference those keys.
//!
//! #### Using a loaded asset
//!
//! During the [`Start`](aphyn_ecs::Schedule::Start) pass the module loads every `.asset` file
//! under `assets/`. Order your setup system after [`SYSTEM_GROUP_ASSETS`], then look the asset
//! up by key in its storage:
//!
//! ```ignore
//! use aphyn::*;
//!
//! fn main() {
//!     let mut app = App::new();
//!     let mut ctx = app.init_ctx_mut();
//!     add_default_modules_to(ctx.feature_ctx());
//!
//!     let mut behavior = app.behavior_mut().as_mut();
//!     let mut start = behavior.get_mut(Schedule::Start);
//!     start.insert_system(setup_scene);
//!     start.order_group(SYSTEM_GROUP_ASSETS).before_system(setup_scene);
//!
//!     app.run();
//! }
//!
//! fn setup_scene(mut world: WorldDataMut) {
//!     let (res, mut ent, _evt) = world.as_tuple_mut();
//!
//!     let meshes = res.get::<AssetStorageResource<StandardMesh>>().unwrap();
//!     let cube_mesh = meshes.get_registered("meshes/cube.asset").unwrap().clone();
//!     // store `cube_mesh` on a component ...
//! }
//! ```
//!
//! #### Writing an asset file
//!
//! The fields besides `asset_type` are the serialized form of the matching asset type
//! (`StandardTextureAssetMetadata`, `StandardTextureArrayAssetMetadata`, `StandardCubemapAssetMetadata`, `ShaderAssetMetadata`, `ComputeShaderAssetMetadata`, `MaterialTemplate`,
//! `Material`, `StandardMeshAssetMetadata`, `AudioClipAssetMetadata`); fields left out keep their defaults.
//! An asset handle inside an asset file is written as the referenced asset's key and is loaded
//! along with it. A shader file names its `.wgsl` payload and the `GpuShaderDesc` pipeline state, a
//! compute shader file only its `.wgsl` payload (`{ "asset_type": "compute_shader", "wgsl": ".." }`). A
//! material template lists its inputs (default value and texture fallback) and passes (shader key,
//! order, target, and the input-to-binding mappings). A material file is a `Material` as is: a
//! `template` key and a `data` map from input name to a tagged value (`F32`, `Vec4`, `Color` in linear space,
//! or a `Texture`, `TextureArray` or `Cubemap` key):
//!
//! ```text
//! // assets/shaders/water.asset
//! {
//!     "asset_type": "shader",
//!     "wgsl": "shaders/water.wgsl",
//!     "desc": { "cull_mode": { "$enum_variant": "None" }, "depth_write": true }
//! }
//!
//! // assets/templates/water.asset
//! {
//!     "asset_type": "material_template",
//!     "inputs": {
//!         "color": { "default": { "$enum_variant": "Color", "0": { "r": 0.1, "g": 0.3, "b": 0.8, "a": 1.0 } } },
//!         "foam": { "default": { "$enum_variant": "Texture", "0": "" }, "texture_fallback": { "$enum_variant": "White" } }
//!     },
//!     "passes": [{
//!         "shader": "shaders/water.asset",
//!         "order": 5000000,
//!         "target": { "$enum_variant": "Main" },
//!         "values": [{ "input": "color", "group": 1, "binding": 0, "member": "color" }],
//!         "textures": [{
//!             "input": "foam", "group": 1, "texture_binding": 1,
//!             "sampler_binding": { "$enum_variant": "Some", "0": 2 }
//!         }]
//!     }]
//! }
//!
//! // assets/materials/lake.asset
//! {
//!     "asset_type": "material",
//!     "template": "templates/water.asset",
//!     "data": {
//!         "color": { "$enum_variant": "Color", "0": { "r": 0.0, "g": 0.2, "b": 0.6, "a": 1.0 } },
//!         "foam": { "$enum_variant": "Texture", "0": "textures/foam.asset" }
//!     }
//! }
//! ```
//!
//! A texture array lists one image per layer, a cube map names its six faces; both take a `filter`
//! (`Nearest` by default):
//!
//! ```text
//! // assets/textures/terrain_layers.asset
//! {
//!     "asset_type": "texture_array",
//!     "raw_textures": ["textures/grass.png", "textures/rock.png", "textures/snow.png"],
//!     "filter": { "$enum_variant": "Linear" },
//!     "should_generate_mipmaps": true
//! }
//!
//! // assets/textures/sky.asset
//! {
//!     "asset_type": "cubemap",
//!     "positive_x": "sky/px.png", "negative_x": "sky/nx.png",
//!     "positive_y": "sky/py.png", "negative_y": "sky/ny.png",
//!     "positive_z": "sky/pz.png", "negative_z": "sky/nz.png"
//! }
//! ```
//!
//! #### Instantiating a prefab
//!
//! [`instantiate_prefab`] spawns a loaded prefab's entities and components into the world and
//! returns the root entity:
//!
//! ```ignore
//! use aphyn::*;
//!
//! fn spawn_enemy(mut world: WorldDataMut) {
//!     let (res, mut ent, _evt) = world.as_tuple_mut();
//!
//!     let prefab = res.get::<AssetStorageResource<Prefab>>().unwrap()
//!         .get_registered("prefabs/enemy.asset").unwrap().clone();
//!
//!     let root = instantiate_prefab(res.as_ref(), ent.as_mut(), prefab).unwrap();
//! }
//! ```
//!
//! #### Recording an entity hierarchy into a prefab
//!
//! [`record_into_prefab`] captures an entity and all of its descendants (through
//! `ParentComponent`) as a [`Prefab`]:
//!
//! ```ignore
//! use aphyn::*;
//!
//! let prefab = record_into_prefab(res.as_ref(), ent.as_ref(), root).unwrap();
//! ```
//!
//! #### Multi-prefabs
//!
//! A multi-prefab asset file has the same shape as a prefab one, with `"asset_type": "multi_prefab"`. A
//! [`MultiPrefab`] has no root: [`instantiate_multi_prefab`] spawns all its entities and returns nothing, and
//! [`record_into_multi_prefab`] captures every entity in the world:
//!
//! ```ignore
//! use aphyn::*;
//!
//! let multi_prefab = res.get::<AssetStorageResource<MultiPrefab>>().unwrap()
//!     .get_registered("multi_prefabs/level_1.asset").unwrap().clone();
//!
//! instantiate_multi_prefab(res.as_ref(), ent.as_mut(), multi_prefab);
//!
//! let recorded = record_into_multi_prefab(res.as_ref(), ent.as_ref()).unwrap();
//! ```
//!
//! #### Scenes
//!
//! A scene asset file is a multi-prefab file with `"asset_type": "scene"` and a `resources` map from a
//! resource's serialized name to its payload:
//!
//! ```json
//! {
//!   "asset_type": "scene",
//!   "entities": { "1": { "aphyn::NameComponent": { "0": "Main Camera" } } },
//!   "resources": { "my_game::Score": { "value": 0 } }
//! }
//! ```
//!
//! A game does not spawn scenes itself. At startup the engine spawns the bootstrap scene: the
//! key in `ProjectSettingsResource` (`aphyn_project_settings`). [`spawn_bootstrap_scene_system`] runs in
//! `Start` right after [`load_all_assets_system`], inside [`SYSTEM_GROUP_ASSETS`], so a setup system
//! ordered after that group sees the scene's entities and resources. With no key set, or a key that
//! isn't a loaded scene, nothing is spawned. Every resource type in a scene needs a registered serializer.
//!
//! #### Applying serialized resources
//!
//! [`deserialize_resources_into_world`] applies a [`SerializedResources`](aphyn_prefab::SerializedResources)
//! map to the world. A resource the world already has is deserialized in place, so fields missing from
//! the payload keep their values. A missing one is created from its serializer's default. Entity
//! references are resolved through the given local-id-to-entity map. The editor uses it to apply a
//! scene's resources to its edit world.
//!
//! #### Struct assets
//!
//! A struct asset shares one value of a game type `T` (like a Unity ScriptableObject). Register the
//! type once during init, next to its own serializer and reflector, with [`register_struct_asset`]
//! (it registers the `StructAssetHandle<T>` serializer and reflector and lists the type for the
//! editor's create menu):
//!
//! ```ignore
//! use aphyn::*;
//!
//! #[derive(Clone, Default, Serializable, Reflectable)]
//! struct EnemyStats {
//!     hp: f32,
//!     texture: AssetHandle<StandardTexture>,
//! }
//!
//! fn setup(ctx: AppInitCtx) {
//!     let AppInitCtx { mut data, types, .. } = ctx;
//!     let mut imm = data.immutable_resources();
//!     imm.get_mut::<SerializersResourceBuilder>().unwrap()
//!         .register(types, "my_game::EnemyStats", StandardSerializer::<EnemyStats>::default());
//!     imm.get_mut::<ReflectionRegistryResourceBuilder>().unwrap().register::<EnemyStats>(types);
//!
//!     register_struct_asset::<EnemyStats>(data.as_mut(), types, "my_game::EnemyStats");
//! }
//! ```
//!
//! The file names the type by that serialized name and nests the value under `data`:
//!
//! ```text
//! // assets/stats/goblin.asset
//! { "asset_type": "struct", "struct_type": "my_game::EnemyStats", "data": { "hp": 10.0, "texture": "textures/goblin.asset" } }
//! ```
//!
//! A field of type `StructAssetHandle<EnemyStats>` (in a component, prefab, scene resource, material
//! or another struct asset) is written as the struct asset's key and resolved like an
//! `AssetHandle`. Read the value from the `StructAssetsStorage` resource:
//!
//! ```ignore
//! let structs = res.get::<StructAssetsStorage>().unwrap();
//! let stats = structs.get(&enemy.stats, res.types().type_id_of()).unwrap();
//! ```
//!
//! # How to maintain
//!
//! #### Startup loading
//!
//! [`add_asset_module_to`] inserts the `AssetStorageResource<Prefab>`,
//! `AssetStorageResource<MultiPrefab>`, `AssetStorageResource<Scene>`, `StructAssetsStorage` (with the
//! [`StructAssetTypesResourceBuilder`], through [`insert_struct_assets_to`]) and [`AssetsDirResource`], and registers
//! [`load_all_assets_system`] followed by [`spawn_bootstrap_scene_system`] in the `Start` schedule under
//! [`SYSTEM_GROUP_ASSETS`]. It calls
//! [`load_all_assets`] with the directory from [`AssetsDirResource`] (default:
//! [`default_assets_dir`]; the editor points it at the opened project's `assets/`), which
//! walks it recursively and, for every `.asset` file, reads the JSON, validates `asset_type`
//! ([`AssetType`]), builds the key from the path, and deserializes that key *as an
//! `AssetHandle<T>`* of the matching type; other files (`.wgsl` payloads, images, ...) are skipped. Failures are printed and the file is skipped.
//!
//! [`default_assets_dir`] is `aphyn_file_storage::default_project_dir()` joined with `assets`:
//! `<dir>/assets` for the first non-empty runtime env var of `APHYN_PROJECT_DIR` (user override)
//! and `CARGO_MANIFEST_DIR` (Cargo sets it for `cargo run`, from any working directory), otherwise
//! `<exe dir>/assets`. A relative `APHYN_PROJECT_DIR` resolves against the working directory. Caveat: without the
//! override, `cargo run` of a dynamically launched game's `scripts` package resolves to
//! `<project>/scripts/assets`, not `<project>/assets`.
//!
//! #### Loading is driven by the serializers
//!
//! There is one serializer registry, the world's immutable `SerializersResource`, built with the world data at app start; the
//! `*_from_world` helpers take it as a separate `ImmutableResourcesHolderRef` next to the resources they mutate. Asset
//! files name types only by the serialized names given at registration (component ids in prefabs and
//! multi-prefabs, track component and value types in animation clips), never by `std::any::type_name`.
//! [`register_asset_loading_serializers`] (called by `aphyn_modules::register_common_transserializers`)
//! registers into its builder during app init, per asset type, an [`AssetHandleSerializer`], a [`DirectAssetLoadSerializer`]
//! and (except fonts) a [`DirectAssetSaveSerializer`], plus one [`EntityIdSerializer`]. These are
//! `'static`; what differs per operation is the `ContextData` the context carries:
//!
//! - [`AssetHandleCtx`] (key [`AssetHandleCtxKey<T>`]) decides how an `AssetHandle<T>` resolves.
//!   `Registered` / `RegisteredLocked` only look a key up in the storage (missing key: error,
//!   empty handle); `LoadTransitively` also loads it. Serializing writes the registered key (an
//!   unregistered non-empty handle is an error). A missing entry reports `MissingContextData`.
//!   The enum carries a `// todo` to allow custom entries later.
//! - [`EntityIdCtx`] (key [`EntityIdCtxKey`]) maps `EntityId`s to stored ids and back
//!   ([`EntityIdEncoder`] / [`EntityIdDecoder`]); without an entry ids encode as `0` and decode
//!   to the empty entity.
//! - [`DirectAssetLoadCtx`] (key [`DirectAssetLoadCtxKey<T>`]) is what a
//!   [`DirectDeserializedAsset`] deserializes through: the loader, storage and key to load under.
//! - [`DirectSerializableAsset`] saves through the `AssetHandleCtx` entry's storage and a static
//!   per-type extractor (the asset's metadata, or a prefab's / multi-prefab's entities); deserializing it
//!   reports an error.
//!
//! The builders below create these entries (and the [`std::sync::Mutex`]es around the storages
//! that several entries and loaders borrow at once), take the caller's [`EntityIdCtx`], and hand
//! the callback a ready `TransSerializerCtxState`. The deserialization above runs through
//! [`load_asset_transitively`], whose `LoadTransitively` entries turn a key into a handle: an
//! empty key yields an empty handle; a key that is registered and still resolves returns the
//! cached handle; a registered key whose asset was removed is unregistered; otherwise it reads
//! `assets/<key>`, converts the JSON to a `SerializedValue`, runs the type's loader, and stores the
//! result with `insert_and_register`. Because the loaders deserialize the asset file's metadata
//! through the same context, any `AssetHandle` field inside it (a material's template and
//! textures, a template's shaders) is loaded transitively, and loading the same key again returns
//! the same handle.
//!
//! [`save_load_with_asset_serializers`] builds the context for saving (`Registered` entries; the
//! font storage is optional). [`load_asset_single`] loads one asset's content under a given key
//! (`DirectAssetLoadCtx` entries) while resolving other handles only from what is already
//! registered (`RegisteredLocked`). The font storage is optional in every builder (a world without
//! the UI module has none, and its fonts then stay unresolved). Every builder takes the multi-prefab storage next to the prefab one,
//! so the `*_from_world` variants return `None` when either storage is missing; the loading ones
//! fetch the resources out of [`aphyn_ecs::ResourcesHolderMut`] through raw pointers.
//! The loading variants need `AssetStorageResource<Material>` in the world, which this module
//! does not insert: `aphyn_render_features::add_render_features_module_to` does (called by
//! `add_default_modules_to`). Without it `load_asset_transitively_from_world` and
//! `load_asset_single_from_world` return `None`, so startup loading loads nothing.
//!
//! When [`load_asset_single`] loads a key that is already registered, the new asset replaces the
//! stored one under the same handle (the editor inspector applies edits this way). For a
//! `Material` the loader ([`MaterialLoader::reload`]) first calls `MaterialData::carry_snapshots_from`
//! with the stored data, so entries that existed keep advancing their snapshot, then binds it anew
//! (below). Reloading a template or a shader does not rebuild the materials that use it
//! (`// todo` in `aphyn_render`); those pick the change up when they are reloaded themselves.
//!
//! #### Struct asset serialization
//!
//! Struct assets live type-erased in one `StructAssetsStorage`, so every builder above adds a single
//! non-generic entry for them, whatever the game's types: [`StructAssetHandleCtx`] (key
//! [`StructAssetHandleCtxKey`]; `Registered` for saving and instantiating, `RegisteredLocked` for single loads,
//! `LoadTransitively` for transitive loads) and, in [`load_asset_single`], a [`DirectStructAssetLoadCtx`].
//! The struct entry and the `AssetHandleCtx` entries sit in the same context, so a struct asset's
//! `AssetHandle` fields and any asset's `StructAssetHandle` fields load and save through each other.
//!
//! [`load_struct_asset`] reads `struct_type` and deserializes `data` (an empty map when missing) with
//! `deserialize_default_any` by that name; [`serialize_struct_asset`] writes the name the serializer
//! registry has for the value's type. Neither holds the storage lock while (de)serializing the value,
//! because the value may reference other struct assets. [`resolve_struct_asset_key`] applies the
//! `AssetHandle` key rules (empty key, cached registered key, unregister a stale key, load on demand)
//! and is also how [`load_all_assets`] loads `"struct"` files. [`StructAssetHandleSerializer<T>`] wraps
//! it and rejects a value that is not a `T` (error, empty handle). The erased save/load serializers are
//! [`DirectSerializableStructAsset`] / [`DirectDeserializedStructAsset`], registered by
//! [`register_asset_loading_serializers`]; a single load replaces the value under an existing key.
//!
//! [`register_struct_asset`] runs in the game's binary (monomorphized for `T`), registers into the
//! serializer and reflection builders it finds, and adds `{ name, id }` to the
//! [`StructAssetTypesResourceBuilder`], inserting it when missing; the editor lists the built
//! [`StructAssetTypesResource`] in its create menu.
//!
//! #### Loaders
//!
//! - **Texture** — [`TextureLoader`] decodes `raw_texture` with the `image` crate into RGBA8
//!   and creates it through `RenderApiResource::create_texture` with `FilterMode::Nearest`,
//!   passing the metadata along.
//! - **Texture array** — [`TextureArrayLoader`] decodes every path of `raw_textures` (one layer each,
//!   in list order) and creates the array through `RenderApiResource::create_texture_array` with the
//!   metadata's `filter`. All layers must have the size of layer 0.
//! - **Cube map** — [`CubemapLoader`] decodes the six face paths (`positive_x`, `negative_x`,
//!   `positive_y`, `negative_y`, `positive_z`, `negative_z`, which become layers 0..6 in that order) and
//!   creates it through `RenderApiResource::create_cubemap` with the metadata's `filter`. Faces must be
//!   square and of one size.
//!
//!   Both print an error naming the image and return `None` when a file can't be read or decoded,
//!   when sizes don't match, or when only some layers or faces have a path. An empty list, or six
//!   empty faces, loads a 1x1 white placeholder.
//! - **Material template** — deserialized as is; its shader handles are loaded transitively.
//! - **Material** — [`deserialize_material`] reads the template handle first (loading the template
//!   transitively), seeds the data with one entry per template input in the input's kind
//!   (`MaterialData::reconcile`), then reads the data into those entries: the serialized data carries
//!   no kinds, so with an unresolved template every entry is reported and dropped. Texture handles are
//!   loaded transitively, so the template and its shaders exist before [`MaterialLoader`] binds the
//!   material. Binding locks the template and shader storages and, when the
//!   loader has a `RenderApiResource` ([`MaterialLoader::from_world`]), calls
//!   `RenderApiResource::rebuild_material_gpu` (reconcile the data with the template, build the GPU
//!   data). Without a render API it only reconciles the data; such a material, or one whose template
//!   does not resolve, has no GPU data and is skipped (and logged once) by the material render feature.
//! - **Mesh** — [`MeshLoader`] picks the parser by the `raw_mesh` extension (case-insensitive; any other
//!   extension fails the load). It creates the mesh in the world's `MeshBatchingResource` mode
//!   (`MeshBatchingMode::Cpu` when the resource is missing). Indices are `u32`.
//!   - `.obj` is parsed with `aphyn_wavefront`. Faces are flattened into a non-indexed vertex list (a
//!     face missing a position, normal, or UV fails the load), each face gets a tangent with
//!     handedness, and the vertices are fixed up per `coordinate_space` (`RightHandZBack` negates Z,
//!     `RightHandZUp` swaps Y and Z). `has_clockwise_winding` swaps triangle order only for the
//!     right-handed spaces, and `has_inverted_u` / `has_inverted_v` flip the UVs. `sub_mesh` is ignored.
//!   - `.glb` is read with `aphyn_gltf`: an empty `sub_mesh` merges every mesh instance of the default
//!     scene with node transforms baked in, otherwise only the mesh of that name, in its local space.
//!     Primitives stay indexed and are concatenated. Missing UVs become `[0, 0]` and missing
//!     `COLOR_0` white; a primitive without normals gets flat normals (its triangles stop sharing
//!     vertices) and its tangents are ignored. glTF's axes are fixed, so `coordinate_space`, the
//!     winding and the UV flags are ignored: X is mirrored (positions, normals, tangent directions and
//!     handedness), which keeps the model's front facing +Z. The triangle order is kept: like an `.obj`
//!     in `RightHandZBack` without `has_clockwise_winding`, mirrored counter-clockwise faces are front faces
//!     for the engine's `Ccw` pipelines. Without `TANGENT`,
//!     the per-face tangents of the `.obj` path are summed per vertex and orthogonalized against the
//!     normal; triangles with degenerate UVs are skipped and a vertex left without one gets an
//!     arbitrary tangent perpendicular to its normal. Read or parse errors are printed.
//!     With a `sub_mesh` that a skinned node of the file uses, the mesh is created with a skin
//!     (`RenderApiResource::create_skinned_mesh`): `JOINTS_0`/`WEIGHTS_0` per vertex (following the
//!     flat-normal de-indexing; a primitive without `JOINTS_0` binds to joint 0), the skin's joint node
//!     names, and its inverse bind matrices mirrored like the vertices (`S·M·S`, `S` negating X). A skin
//!     that fails to read is printed and the mesh loads unskinned. An empty `sub_mesh` never reads a
//!     skin, because baked node transforms would leave bind space.
//! - **Audio clip** — [`AudioClipLoader`] reads the `raw_audio` `.wav` with `hound`. Integer
//!   samples are normalized to `f32`, the buffer is forced to stereo, and it is resampled to
//!   the engine's sample rate when the file's rate differs.
//! - **Animation clip** — `AnimationClip::from_meta` (in `aphyn_animation`) deserializes every key value into its
//!   track's `value_type`; the clip has no payload file. It is saved through `AnimationClip::to_meta`.
//! - **Shader** — [`ShaderLoader`] deserializes a `ShaderAssetMetadata`, reads its `wgsl` source, starts a composer with the engine
//!   libraries, and registers every other include path (found with `wgsl_include_paths`,
//!   recursively through the registered files) by reading `assets/<path>`; an unreadable file is
//!   skipped so composing reports it as an unknown include. It composes without defines and
//!   creates the shader through `RenderApiResource::create_shader` with the metadata's `desc`, which
//!   fails (returns `None`) on invalid WGSL. A shader whose bindings don't match a template's
//!   mapping still loads; the material build disables that pass and prints why.
//! - **Compute shader** — [`ComputeShaderLoader`] reads and composes its `wgsl` the same way (one
//!   shared function) and creates it through `RenderApiResource::create_compute_shader`, which fails
//!   without a `cs_main` entry point.
//! - **Font** — [`FontLoader`] reads the `raw_font` TTF/OTF of a `FontAssetMetadata` (`aphyn_ui`) and
//!   rasterizes it with `aphyn_ui::load_font` at `size` pixels (and `weight` on a variable font's
//!   "wght" axis when above 0) into a glyph atlas for ASCII, Latin-1, Cyrillic and common
//!   punctuation plus `extra_characters`. The atlas goes into the texture storage unregistered, so
//!   a text material gets it from the loaded `Font::texture` in code (`color_tex` of a material on
//!   `BUILTIN_TEMPLATE_UI_BLENDED_UNLIT`). An empty or unreadable `raw_font`, or glyphs that need an atlas
//!   above `aphyn_ui::FONT_ATLAS_MAX_SIZE` on a side, fail the load. Fonts are not saved: there is no
//!   `DirectAssetSaveSerializer` for them. Reloading a font with [`load_asset_single`] replaces the `Font`
//!   under its handle with a new atlas texture: materials made from the old `Font::texture` keep sampling
//!   the old atlas and must be rebuilt, and the old texture stays in the storage.
//!
//! ```text
//! // assets/fonts/onest.asset
//! { "asset_type": "font", "raw_font": "fonts/Onest.ttf", "size": 12.0, "weight": 400.0, "extra_characters": "" }
//! ```
//!
//! An empty payload path (`raw_texture`, `raw_mesh`, or `raw_audio` set to `""`) loads a
//! placeholder instead of failing: a 1x1 white texture, a mesh without vertices and indices, or
//! an audio clip without samples, which finishes as soon as it is played. A non-empty path that is missing or can't be decoded still fails the load. The
//! renderer skips meshes without indices, so the empty mesh draws nothing.
//! - **Prefab** — [`PrefabLoader`] deserializes the file (an `entities` list of `entity_id` +
//!   `components`) with a pure context, then deserializes every component through the loading
//!   context so the assets it references get loaded.
//! - **MultiPrefab** — [`MultiPrefabLoader`] does the same for multi-prefab files.
//! - **Scene** — [`SceneLoader`] reads the `entities` and `resources` maps with a pure context and
//!   keeps both payloads as they are; [`serialize_scene_no_deps`] writes them back.
//!
//! The `*HandleLoader` types and the [`AssetLoader`] trait wrap these loaders with a
//! cache-or-load-from-key path ([`AssetLoader::get_or_load_from_key`]) that is not used by the
//! startup loading.
//!
//! #### Prefab and multi-prefab instantiation and recording
//!
//! The shared machinery lives in `serialized_entities.rs`; `prefab.rs` and `multi_prefab.rs` only add
//! the root handling. [`instantiate_serialized_entities`] creates one entity per local id, then
//! deserializes every component through a context whose [`EntityIdCtx`] maps stored ids to the
//! new entities (`0` is the empty entity) and whose `AssetHandleCtx::Registered` entry per asset
//! type resolves an asset key to the handle already registered under it in the world's
//! `AssetStorageResource` (textures, texture arrays, cube maps, materials, meshes, audio clips, shaders, compute shaders, fonts,
//! prefabs, multi-prefabs) and a `StructAssetHandleCtx::Registered` entry does the same for struct
//! assets. It loads nothing: a key that isn't registered, or a missing storage (no entry), reports an error and leaves
//! the handle empty. [`instantiate_prefab`] returns the
//! entity of the first id (the root); [`instantiate_multi_prefab`] returns nothing.
//! [`record_serialized_entities`] serializes the given entities with entity references mapped
//! to their ids. [`record_into_prefab`] feeds it the hierarchy walked breadth-first through
//! `ParentComponent`; [`record_into_multi_prefab`] feeds it every entity in the world, sorted by index.
//! Both use the id `index + 1`. [`override_entity_components`] removes all components of an
//! entity and deserializes the given ones onto it. [`deserialize_entity_component_at_path`]
//! writes one component at a path with the same id mapping, adding the component when the
//! entity doesn't have it yet.
//!
//! #### Scene spawning
//!
//! Scenes are meant for bootstrapping only, so the function that spawns one (`spawn_scene` in
//! `scene.rs`) stays private; [`spawn_bootstrap_scene_system`] is its only caller. It spawns the
//! entities with [`instantiate_serialized_entities`], then hands the returned id map to
//! [`deserialize_resources_into_world`]. That function works in two phases: it first removes the
//! existing resources it will write from the world, then deserializes them (in place) and the missing
//! ones (from default) inside a [`save_load_with_asset_serializers_from_world`] context, and finally
//! inserts them all back. Taking them out first keeps the written resources apart from the asset
//! storages that the context borrows from the same holder. A resource with no serializer, or one that
//! fails to deserialize, is reported and skipped; a world without the asset storages applies nothing.
//!
//! The crate root keeps `todo` notes on the asset formats still to be supported (`.fbx` and
//! image import details), and the `_*_FILE_EXAMPLE` constants are older format
//! sketches that do not match the current metadata fields.

mod audio_clip;
mod font;
mod material;
mod mesh;
mod multi_prefab;
mod prefab;
mod scene;
mod serialized_entities;
mod serializers;
mod shader;
mod struct_asset;
mod texture;

use std::{
    ffi::OsStr,
    path::{Path, PathBuf},
};

use aphyn_animation::AnimationClip;
use aphyn_asset_storage::{AssetHandle, AssetStorageResource};
use aphyn_audio::AudioClip;
use aphyn_prefab::{MultiPrefab, Prefab, Scene};
use aphyn_render::{
    ComputeShader, Material, MaterialTemplate, Shader, StandardCubemap, StandardMesh, StandardTexture, StandardTextureArray,
};
use aphyn_serialization::{SerializedPrimitive, SerializedValue, SerializerCtx};
pub use audio_clip::*;
pub use font::*;
pub use material::*;
pub use mesh::*;
pub use multi_prefab::*;
pub use prefab::*;
pub use scene::*;
pub use serialized_entities::*;
pub use serializers::*;
pub use shader::*;
pub use struct_asset::*;
pub use texture::*;

use aphyn_ecs::{ImmutableResourcesHolderRef, Resource, ResourcesHolderMut, Schedule, WorldBehaviorBuilderMut, WorldDataBuilderMut};
use aphyn_ffi::FfiString;
use aphyn_render_features::RenderFeatureRegistry;

// todo: specify supported file formats.

// todo: asset types:
// - mesh (import details of the existing: .fbx)
// - texture (import details of the existing: .bmp, .png, .jpg)

pub const SYSTEM_GROUP_ASSETS: &'static str = "aphyn_assets";

#[derive(Resource)]
pub struct AssetsDirResource(pub FfiString);

impl Default for AssetsDirResource {
    fn default() -> Self {
        Self(default_assets_dir().to_string_lossy().as_ref().into())
    }
}

pub fn default_assets_dir() -> PathBuf {
    aphyn_file_storage::default_project_dir().join("assets")
}

// todo: bundle registration params
pub fn add_asset_module_to(mut data: WorldDataBuilderMut, mut behavior: WorldBehaviorBuilderMut, _render: &mut RenderFeatureRegistry) {
    data.resources_mut().insert(AssetsDirResource::default());
    data.resources_mut().insert(AssetStorageResource::<Prefab>::new());
    data.resources_mut().insert(AssetStorageResource::<MultiPrefab>::new());
    data.resources_mut().insert(AssetStorageResource::<Scene>::new());
    insert_struct_assets_to(data.as_mut());

    let mut start = behavior.get_mut(Schedule::Start);

    start
        .group(SYSTEM_GROUP_ASSETS)
        .insert_child_system(load_all_assets_system)
        .insert_child_system(spawn_bootstrap_scene_system);
    start
        .order_system(load_all_assets_system)
        .before_system(spawn_bootstrap_scene_system);
}

pub fn load_all_assets_system(res: ResourcesHolderMut, imm: ImmutableResourcesHolderRef) {
    let assets_dir_path = res
        .as_ref()
        .get::<AssetsDirResource>()
        .map(|d| PathBuf::from(d.0.as_str()))
        .unwrap_or_else(default_assets_dir);

    load_all_assets(res, imm, assets_dir_path);
}

#[repr(C)]
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum AssetType {
    Texture,
    TextureArray,
    Cubemap,
    Material,
    Mesh,
    Font,
    AudioClip,
    Prefab,
    MultiPrefab,
    Scene,
    Shader,
    ComputeShader,
    MaterialTemplate,
    AnimationClip,
    Struct,
}

impl AssetType {
    pub const fn serialized_str(&self) -> &'static str {
        match self {
            AssetType::Texture => "texture",
            AssetType::TextureArray => "texture_array",
            AssetType::Cubemap => "cubemap",
            AssetType::Material => "material",
            AssetType::Mesh => "mesh",
            AssetType::Font => "font",
            AssetType::AudioClip => "audio_clip",
            AssetType::Prefab => "prefab",
            AssetType::MultiPrefab => "multi_prefab",
            AssetType::Scene => "scene",
            AssetType::Shader => "shader",
            AssetType::ComputeShader => "compute_shader",
            AssetType::MaterialTemplate => "material_template",
            AssetType::AnimationClip => "animation_clip",
            AssetType::Struct => "struct",
        }
    }

    pub fn from_serialized_str(serialized_str: &str) -> Option<Self> {
        match serialized_str {
            "texture" => Some(AssetType::Texture),
            "texture_array" => Some(AssetType::TextureArray),
            "cubemap" => Some(AssetType::Cubemap),
            "material" => Some(AssetType::Material),
            "mesh" => Some(AssetType::Mesh),
            "font" => Some(AssetType::Font),
            "audio_clip" => Some(AssetType::AudioClip),
            "prefab" => Some(AssetType::Prefab),
            "multi_prefab" => Some(AssetType::MultiPrefab),
            "scene" => Some(AssetType::Scene),
            "shader" => Some(AssetType::Shader),
            "compute_shader" => Some(AssetType::ComputeShader),
            "material_template" => Some(AssetType::MaterialTemplate),
            "animation_clip" => Some(AssetType::AnimationClip),
            "struct" => Some(AssetType::Struct),
            _ => None,
        }
    }
}

pub trait AssetLoader<S: Copy> {
    type Asset: 'static + Send + Sync;
    type SelfWithAnotherLifetime<'r>: 'r + AssetLoader<S, Asset = Self::Asset>;

    fn create_loader<'r>(res: ResourcesHolderMut<'r>) -> Option<Self::SelfWithAnotherLifetime<'r>>;

    fn load_from_serialized(
        &mut self,
        ctx: SerializerCtx<S>,
        value: &SerializedValue,
        assets_dir_path: impl AsRef<Path>,
    ) -> Option<Self::Asset>;
    fn get_related_asset_storage(&mut self) -> &mut AssetStorageResource<Self::Asset>;

    fn get_or_load_from_key(
        &mut self,
        ctx: SerializerCtx<S>,
        key: &str,
        assets_dir_path: impl AsRef<Path>,
    ) -> Option<AssetHandle<Self::Asset>> {
        let storage = self.get_related_asset_storage();

        if let Some(stored_asset) = storage.get_registered(key) {
            if storage.get(stored_asset).is_some() {
                return Some(stored_asset.clone());
            }

            storage.unregister(key);
        }

        let mut path = assets_dir_path.as_ref().to_path_buf();
        path.push(key);

        let raw_asset = match std::fs::read_to_string(path) {
            Ok(data) => data,
            Err(_err) => return None,
        };

        let raw_asset = SerializedValue::from_json(&serde_json::from_str::<serde_json::Value>(&raw_asset).ok()?);
        let Some(texture) = self.load_from_serialized(ctx, &raw_asset, &assets_dir_path) else {
            return None;
        };

        let storage = self.get_related_asset_storage();
        let asset_handle = storage.insert(texture);

        storage.register(key.into(), asset_handle.clone());

        Some(asset_handle)
    }
}

pub fn load_all_assets(mut res: ResourcesHolderMut, imm: ImmutableResourcesHolderRef, assets_dir_path: impl AsRef<Path>) {
    load_asset_transitively_from_world(
        res.as_mut(),
        imm,
        assets_dir_path.as_ref(),
        EntityIdCtx::default(),
        |serializer_ctx_state| {
            let mut err_handler = |err| println!("[{}:{}] {err}", file!(), line!());
            let mut serializer_ctx = serializer_ctx_state.into_ctx(&mut err_handler);

            traverse_files_in_dir_deep(&assets_dir_path, &mut |file_path| {
                if file_path.extension() != Some(OsStr::new("asset")) {
                    return;
                }

                if file_path.to_str().is_none() {
                    println!("failed to load asset at path {file_path:?}, path is not utf-8 friendly");
                    return;
                };

                let asset_key = file_path
                    .components()
                    .skip(assets_dir_path.as_ref().components().count())
                    .map(|c| c.as_os_str().to_str().unwrap())
                    .collect::<Vec<_>>()
                    .join("/");

                let asset_json = match std::fs::read_to_string(&file_path) {
                    Ok(data) => data,
                    Err(err) => {
                        println!("failed to load asset at path {file_path:?}, file read error: {err}");
                        return;
                    }
                };

                let asset_json = match serde_json::from_str::<serde_json::Value>(&asset_json) {
                    Ok(data) => data,
                    Err(err) => {
                        println!("failed to load asset at path {file_path:?}, invalid json: {err}");
                        return;
                    }
                };

                let serde_json::Value::Object(asset_json_obj) = &asset_json else {
                    println!("failed to load asset at path {file_path:?}, asset should be a json object");
                    return;
                };

                let Some(serde_json::Value::String(asset_type)) = asset_json_obj.get("asset_type") else {
                    println!("failed to load asset at path {file_path:?}, asset_type is missing");
                    return;
                };

                let Some(asset_type) = AssetType::from_serialized_str(&asset_type) else {
                    println!("failed to load asset at path {file_path:?}, unsupported asset_type: {asset_type}");
                    return;
                };

                let serialized_value = SerializedPrimitive::String(asset_key.as_str().into()).into();

                match asset_type {
                    AssetType::Texture => {
                        _ = serializer_ctx.deserialize_default::<AssetHandle<StandardTexture>>("", &serialized_value)
                    }
                    AssetType::TextureArray => {
                        _ = serializer_ctx.deserialize_default::<AssetHandle<StandardTextureArray>>("", &serialized_value)
                    }
                    AssetType::Cubemap => {
                        _ = serializer_ctx.deserialize_default::<AssetHandle<StandardCubemap>>("", &serialized_value)
                    }
                    AssetType::Material => _ = serializer_ctx.deserialize_default::<AssetHandle<Material>>("", &serialized_value),
                    AssetType::Mesh => _ = serializer_ctx.deserialize_default::<AssetHandle<StandardMesh>>("", &serialized_value),
                    AssetType::AudioClip => _ = serializer_ctx.deserialize_default::<AssetHandle<AudioClip>>("", &serialized_value),
                    AssetType::Font => _ = serializer_ctx.deserialize_default::<AssetHandle<aphyn_ui::Font>>("", &serialized_value),
                    AssetType::Prefab => _ = serializer_ctx.deserialize_default::<AssetHandle<Prefab>>("", &serialized_value),
                    AssetType::MultiPrefab => _ = serializer_ctx.deserialize_default::<AssetHandle<MultiPrefab>>("", &serialized_value),
                    AssetType::Scene => _ = serializer_ctx.deserialize_default::<AssetHandle<Scene>>("", &serialized_value),
                    AssetType::Shader => _ = serializer_ctx.deserialize_default::<AssetHandle<Shader>>("", &serialized_value),
                    AssetType::ComputeShader => {
                        _ = serializer_ctx.deserialize_default::<AssetHandle<ComputeShader>>("", &serialized_value)
                    }
                    AssetType::MaterialTemplate => {
                        _ = serializer_ctx.deserialize_default::<AssetHandle<MaterialTemplate>>("", &serialized_value)
                    }
                    AssetType::AnimationClip => {
                        _ = serializer_ctx.deserialize_default::<AssetHandle<AnimationClip>>("", &serialized_value)
                    }
                    AssetType::Struct => _ = resolve_struct_asset_key(&mut serializer_ctx, &asset_key),
                };
            });
        },
    )
    .unwrap();
}

fn traverse_files_in_dir_deep(dir_path: impl AsRef<Path>, f: &mut impl FnMut(PathBuf)) {
    let Ok(dir) = std::fs::read_dir(&dir_path) else {
        return;
    };

    for entry in dir {
        let Ok(entry) = entry else {
            continue;
        };

        let Ok(file_type) = entry.file_type() else {
            continue;
        };

        if file_type.is_file() {
            f(entry.path());
        } else if file_type.is_dir() {
            traverse_files_in_dir_deep(entry.path(), f);
        }
    }
}

//

const _MATERIAL_FILE_EXAMPLE: &str = r##"
{
    "asset_type": "material",
    "material_type": "lit",
    "color": "#ffa641ff",
    "color_texture": "path/to/texture.asset",
    "metallic": 0.95,
    "roughness": 0.1
}
"##;

const _TEXTURE_FILE_EXAMPLE: &str = r#"
{
    "asset_type": "texture",
    "raw_texture": "path/to/raw_texture.png",
    "format": "srgb"
}
"#;

const _MESH_FILE_EXAMPLE: &str = r#"
{
    "asset_type": "mesh",
    "raw_mesh": "path/to/raw_mesh.obj",
    "recalculate_normals": false,
    "force_shade_flat": false
}
"#;

const _FONT_FILE_EXAMPLE: &str = r##"
{
    "asset_type": "font",
    "raw_font": "path/to/font.ttf",
    "size": 12.0,
    "weight": 400.0,
    "extra_characters": ""
}
"##;

const _AUDIO_CLIP_FILE_EXAMPLE: &str = r##"
{
    "asset_type": "audio",
    "raw_audio": "path/to/audio.asset"
}
"##;

#[cfg(test)]
mod tests {
    use super::AssetType;

    #[test]
    fn asset_types_round_trip_through_their_serialized_strings() {
        let all = [
            AssetType::Texture,
            AssetType::TextureArray,
            AssetType::Cubemap,
            AssetType::Material,
            AssetType::Mesh,
            AssetType::Font,
            AssetType::AudioClip,
            AssetType::Prefab,
            AssetType::MultiPrefab,
            AssetType::Scene,
            AssetType::Shader,
            AssetType::ComputeShader,
            AssetType::MaterialTemplate,
            AssetType::AnimationClip,
            AssetType::Struct,
        ];

        for ty in all {
            assert_eq!(AssetType::from_serialized_str(ty.serialized_str()), Some(ty));
        }
        assert_eq!(AssetType::from_serialized_str("texture_array"), Some(AssetType::TextureArray));
        assert_eq!(AssetType::from_serialized_str("cubemap"), Some(AssetType::Cubemap));
        assert_eq!(AssetType::from_serialized_str("cube_map"), None);
    }
}
