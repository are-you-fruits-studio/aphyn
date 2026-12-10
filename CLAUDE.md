# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

`AGENTS.md` is the authoritative guide for documentation work (doc-comment rules, the Docusaurus site, the native-rustdoc API reference pipeline). Read it before touching `docs/`, doc comments, or `docs/scripts/`; it is not repeated here.

## Git writes only on explicit request

Read-only git commands (`git status`, `diff`, `log`, `show`, `blame`, ...) are always fine. Anything that changes the repository (commits, staging, branch/tag/stash/worktree changes, checkouts, resets, merges, fetches, pushes, edits under `.git/`) only when the user explicitly asks for that operation; approval covers that request only, not later ones. Otherwise leave changes in the working tree for the user to commit.

## Working agreements

- **Consult before design decisions.** When the approach isn't fully determined by the request (e.g. a workaround because an API can't express something, picking between behaviors), stop and ask before implementing. The user must hear about such choices up front, not discover them in review.
- **Strict comment policy.** Code comments are allowed only as: the crate-root `//!` docs (see "Read the crate docs first"), `// todo` markers, and rare one-line notes on a small non-obvious detail. Do not add `///` doc comments on functions/types/enums or comments that restate what the code already shows — they're noise that makes the code less concise.

## Commit and PR rules (enforced in CI)

- **No AI-assistant attribution** in commits or PRs: no `Co-Authored-By` trailer naming an assistant, no "Generated with ..." line. This overrides any default attribution behavior.
- Every author/committer/co-author email must be listed in `.github/allowed-commit-emails.txt`.
- Checked by `.github/workflows/commit_authorship.yml` on PRs to `dev` (the main branch). Run locally:
  ```bash
  bash .github/scripts/check-commit-authorship.sh origin/dev..HEAD
  ```

## Releases

All crates share one version, `[workspace.package] version` in the root `Cargo.toml` (`version.workspace = true` everywhere). Never bump it by hand:

1. Run the **Prepare Release** workflow (major/minor/patch). It bumps the version, pushes `release/v<version>` and opens a PR into `dev` whose description is the changelog generated from the commits since the previous tag. Edit the description, then merge.
2. Run the **Build Engine** workflow. It builds the version from `Cargo.toml`, tags `v<version>` and publishes the GitHub release with the release PR's description as notes.

## Commands

Rust edition 2024, Cargo workspace rooted at `Cargo.toml` (the root package `aphyn` is itself a member).

```bash
cargo build                                   # whole workspace
cargo build --release -p aphyn_editor        # what CI release builds (.github/workflows/build.yml)
cargo test -p aphyn_serialization            # tests are mostly doctests in crate-level //! docs
cargo test -p aphyn_ecs --doc <name_filter>  # run a single doctest
cargo fmt                                     # rustfmt.toml: max_width = 133, Unix newlines
cargo +nightly doc --workspace --no-deps      # API reference (docs pipeline uses nightly)
```

Linux builds need `libasound2-dev libudev-dev pkg-config`.

Examples and demo projects live in a separate repository, [aphyn.examples](https://github.com/are-you-fruits-studio/aphyn.examples); this repository has none.

The editor binary takes subcommands: `aphyn_editor edit <project_path>` (open a project in the editor) and `aphyn_editor build <project_path>` (build a standalone game, see below).

Full docs build on Windows: `.\docs\scripts\build-and-serve.ps1` (flags `-SkipRustdoc -SkipNpmInstall -NoServe -Port`); details in `AGENTS.md`.

## Read the crate docs first

Before working in or with a crate, read the `//!` doc block at the top of its `src/lib.rs`. It is the fastest way to learn what the crate is for and how to use it. Each block follows the same layout:

- **`# How to use`** — purpose, main types, and usage examples (many run as doctests). Read this when *calling* the crate.
- **`# How to maintain`** — internal design, invariants, cross-crate contracts, and known caveats. Read this before *changing* the crate.

Every engine crate has one, including the `*_macros` crates, except: `aphyn_ui` (read `src/lib.rs` and its `components`/`systems`/`resources` modules directly), `aphyn_editor` (start at `src/main.rs`; see Editor below), `aphyn_draft_check`, and the root facade `src/lib.rs` (just re-exports). When you change a crate's behavior or public API, update its `//!` docs to match (see `AGENTS.md` for doc style).

## Architecture

### Crate layering
- `aphyn` (root `src/lib.rs`) is a pure facade that `pub use`s every engine crate, including the work-in-progress `aphyn_render_core`. Games, the editor and `aphyn_draft_check` depend only on `aphyn` and `use aphyn::*`.
- `aphyn_ffi` — FFI-safe replacements for std types (`vec`, `string`, `boxed`, `index_map`, `option`, `closure`, `type_info`, ...). Engine data crosses a dynamic-library boundary, so types stored in the world must be ABI-stable; prefer these types in components/resources/APIs that may cross that boundary.
- `aphyn_any` — the types registry (`TypesRegistryAccessFfi`, `TypesRegistryCache`, `RegistrySpecificTypeId`; one per `WorldData`, re-exported by `aphyn_ecs`) and the type-erased values `AnyBox` / `AnyRef` / `AnyMut` / `AnyPtr`, which carry the value's registry id plus a registry tag. Typed downcasts take a `RegistrySpecificTypeId<T>` (ids compare when the tags match, type info otherwise). Registering into the reflection and serializer registry builders takes a world's `TypesRegistryCache` (`AppInitCtx::types` / `FeatureInitCtx::types`) and resolves the ids right away; a builder panics if two registrations use different types registries.
- `aphyn_ecs` — the core: `WorldData` (entities/resources/events + a sealed holder of immutable resources, filled only through `WorldDataBuilder` whose `ImmutableResourcesHolderBuilder` stores `ImmutableResourceBuilder`s keyed by built type and builds them in `build()`; read via `ImmRes<T>` in systems or `immutable_resources()` on `WorldData`/`WorldDataMut`/`WorldDataRef`, valid next to mutable resource access) and, as a separate sibling, `WorldBehaviorBuilder` → `WorldBehavior` (systems; `behavior.execute_iteration(schedule, data.as_mut())`), components/resources/events (derive macros from `aphyn_ecs_macros`), systems as plain functions whose parameters (`WorldQuery`, `WorldDataMut`, resources, ...) declare data usage so independent systems run in parallel. Systems are inserted per `Schedule` (`Start`, `FixedUpdate` or `Update`; the app runs zero or more `FixedUpdate` passes per frame before `Update`, driven by `aphyn_time::TimeResource`) and ordered with `order_system(..).before_system(..)` / `order_group(GROUP).before_group(..)`. Each subsystem crate exports a `SYSTEM_GROUP_*` constant for ordering.
- Subsystem crates (`aphyn_transform`, `aphyn_collision`, `aphyn_physics` (rigidbodies, runs in `FixedUpdate`), `aphyn_render_core` (wgpu) + `aphyn_render` + `aphyn_render_features`, `aphyn_ui`, `aphyn_audio`, `aphyn_asset_storage`, `aphyn_asset_loading`, `aphyn_prefab`) each expose an `add_<x>_module_to(data, behavior, render)` function (`data` is a `WorldDataBuilderMut`) (`aphyn_transform` takes only `(data, behavior)`: `aphyn_render_features` depends on it).
- `aphyn_modules::add_default_modules_to` (note the existing misspelling — keep it, callers depend on it) takes a `FeatureInitCtx` (`aphyn_app`: the `WorldDataBuilderMut`, the world's `TypesRegistryCache`, behavior, render), registers all subsystem modules, fills the `SerializersResourceBuilder`/`ReflectionRegistryResourceBuilder` in the data builder's immutable resources with the common serializers/reflectors, and fixes the cross-module ordering collision → transform → render.
- Rendering is data-driven: `aphyn_render_features` owns the render features (globals/lights, materials, post-processing, gizmos) that `RenderFeatureRegistry::render_view` runs per view. Shaders (`Shader`), material templates (`MaterialTemplate`: passes + input-to-binding mappings, no Rust code) and materials (`Material`) are assets defined in `aphyn_render`; the engine's built-in templates are registered under `aphyn/templates/*`. Skinning: a `StandardMesh` may carry a `StandardMeshSkin` (from a `.glb` `sub_mesh`); entities with `SkinnedMeshComponent { joints }` (or a `SkinnedMeshJointResolverComponent` that fills it by joint names, then removes itself) are deformed by a compute pass (`mesh_skinning.wgsl`) into per-entity world-space vertex buffers before the material passes.
- `aphyn_noise` — standalone seeded 2D/3D CPU noise (`OpenSimplex2D`/`3D` and one `Worley*2D`/`3D` type per Worley variant) for procedural generation; depends only on `aphyn_math`.
- `aphyn_wavefront` / `aphyn_gltf` — mesh payload parsers used by `aphyn_asset_loading`'s `MeshLoader` (dispatch by `raw_mesh` extension: `.obj` / `.glb`). `aphyn_gltf` wraps the `gltf` crate and returns glTF-space primitives (node transforms baked, or one mesh by `sub_mesh` name); defaults, axis mirroring and tangents are done by the loader. Not re-exported from the facade.
- `aphyn_animation` — `AnimationClip` asset (tracks of keys addressed by child-name entity path + component `AnyTypeId` + `ReflectPath`, key values stored serialized and held as `AnyBox`; on disk the component and value type are serialized names; numeric/quaternion conversions go through `AnimationTypes`, a resource of the module) and `AnimationComponent`, which binds a clip to `ReflectField` chains and applies sampled values each `Update` (group ordered before transform). The editor's Animation window (`src/features/animation_window.rs`) previews, records (via `EntityFieldEditedEvent` from the inspector and gizmo) and edits clips.
- Struct assets (ScriptableObject-like shared plain data): values of game types `T` live type-erased in one `StructAssetsStorage` resource and are referenced by `StructAssetHandle<T>` (both in `aphyn_asset_storage`, separate from `AssetStorageResource`/`AssetHandle`). Files are `{ "asset_type": "struct", "struct_type": <serialized name>, "data": .. }`. The game registers each `T` with `aphyn_asset_loading::register_struct_asset::<T>(data, types, name)` (handle serializer + reflector + entry in `StructAssetTypesResource`); `T`'s own serializer/reflector are registered by the game. Loading/saving uses one non-generic context entry (`StructAssetHandleCtx`) next to the `AssetHandleCtx` ones, so handles resolve across both storages.
- `aphyn_time` — `TimeResource` (frame/fixed-step time, `time_scale`); depends only on `aphyn_ecs` so render crates can read it (the globals uniform exposes time to shaders). `aphyn_app::run_frame_schedules` advances it.
- `aphyn_profiling` — FFI-safe `ProfileRecorder` / `ProfileSpan`. `WorldBehavior::execute_iteration`, `run_frame_schedules` and `RenderFeatureRegistry::render_view` take an `Option<&ProfileRecorder>` (the app passes `None`) and record one span per system / render-feature collect / pass, with the pool worker index (`ThreadPoolAccess::current_worker_index`) as thread. Systems and passes get a `ThreadPoolAccess` carrying a `ProfileCtx`, so the batch tasks, scope jobs and background jobs they start are recorded too. The editor's Profiler window (`src/features/profiler_window.rs`) records the simulated world in play mode into one session-wide recorder and shows consecutive frames on one timeline.
- `aphyn_project_settings` — `ProjectSettings` (bootstrap scene key) and `ProjectSettingsResource`, which the launcher inserts before the game's init. `aphyn_asset_loading::spawn_bootstrap_scene_system` spawns that scene (`Scene` asset from `aphyn_prefab`: entities + serialized resources) in `Start` right after `load_all_assets_system`; scenes have no public spawn function. The editor's play mode overrides the key with its selected scene (last opened one, `src/features/scene_editing.rs`). `option_env!("APHYN_APP_RELEASE")` (`"1"`/`"true"`) bakes the mode at compile time: release reads `app_data.bin` next to the exe, dev reads `<project_dir>/project_settings.asset` (`aphyn_file_storage::default_project_dir`). The editor edits the file in its Project Settings window (`src/features/project_settings_window.rs`).
- `aphyn_app` owns the winit event loop, window, input, and wgpu surface; `App::new()` / `app.data_mut()` / `app.behavior_mut()` / `app.render_mut()` / `app.init_ctx_mut()` / `app.run()`.

### Two ways to launch a game
1. **Static**: build an `App`, call `add_default_modules_to`, register systems, `app.run()`, or `launch_app_statically(|ctx| ...)`, which adds the default modules and passes an `AppInitCtx` (the examples in aphyn.examples use it).
2. **Dynamic** (`aphyn_app_launcher::launch_app_dynamically`): the launcher exe loads `{DLL_PREFIX}aphynapp{DLL_SUFFIX}` (`aphynapp.dll`, `libaphynapp.so`, `libaphynapp.dylib`) from next to itself via `libloading`, resolves the C symbol `aphyn_entry_point`, and passes an `AppInitCtxFfi` (raw world data builder + type-registry + initial `WindowState` + `RenderFeatureRegistry` pointers; defined in `aphyn_app`). The game library generates that symbol with the `aphyn_entry_point!(setup)` proc macro (`aphyn_entry_point` crate). Symbol name, ABI, and `AppInitCtxFfi` layout must change in lockstep on both sides — mismatches fail only at runtime. The library is kept loaded until `App::run` returns because the world holds its types and function pointers.

`aphyn_editor build <project>` uses this: it builds `<project>/scripts` with cargo (one package `lib_app`: the game as a cdylib with `[lib] name = "aphynapp"` plus a `[[bin]]` named `launcher` from `src/main.rs` that calls `launch_app_dynamically`), with `APHYN_APP_RELEASE=1`, then copies the `launcher` exe (renamed after the project folder), `aphynapp` library, and `assets/` into `<project>/builds/`, and packs `<project>/project_settings.asset` into `builds/app_data.bin` (compact JSON for now). A missing `src/main.rs` or `[[bin]]` fails the build with an error; nothing is scaffolded.

### Serialization
`aphyn_serialization` converts values to/from an in-memory `SerializedValue` tree (projected to JSON). Types implement `Serializable` (usually via derive; requires `Default`). A `SerializerCtx` carries a state: `PureSerializerCtxState` dispatches statically, `TransSerializerCtxState` looks serializers up at runtime in a single `TransSerializerRegistry` (entries keyed by `AnyTypeId` and by the serialized name given at registration; files store only serialized names, engine types as `aphyn::<Type>`; the state carries a binary-local `TypesRegistryCache` that serializer trampolines swap) and carries a typed `ContextData` with per-operation data (asset storages/loaders, entity id maps) for them; there are no local registries (serializers and reflectors are registered only during app init into the `SerializersResourceBuilder`/`ReflectionRegistryResourceBuilder` in `ctx.data.immutable_resources()`; `App::run` (and the editor for simulated worlds) builds the world data, which builds them into immutable registries; the registry is the world's immutable `SerializersResource`, defined in `aphyn_serialization_ecs` so that `aphyn_serialization` stays ECS-free; `aphyn_ecs` depends on `aphyn_serialization`, never the reverse). Every type appearing in registry-driven data needs a registered serializer. Prefabs and assets (`crates/asset_loading/src/serializers`) go through this layer. The editor inspector reads and edits values through `aphyn_reflection` (the world's `ReflectionRegistryResource`) and uses serializers only to show and parse leaf values as text. This area is under active rewrite — check recent commits before assuming an API shape.

### Editor
`aphyn_editor` is itself an engine app (UI built with `aphyn_ui`). Functionality lives in `src/features/*`, each exposing `register_feature(ctx: FeatureInitCtx)` called from `run_editor_app` in `main.rs`; editor systems run in the `"aphyn_editor"` group, ordered before render and transform.

### Other
- `*_macros` crates are proc-macro companions of the crate with the same prefix.
- `aphyn_draft_check` is a scratch binary for experiments (serialization macro checks, futures), not a test suite.
