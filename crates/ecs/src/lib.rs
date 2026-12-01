//! # aphyn_ecs
//!
//! The entity-component-system core of aphyn. It stores game state as entities,
//! components, resources, and events, and runs game logic as systems that read and write that
//! state.
//!
//! # How to use
//!
//! Data types opt into the ECS with the re-exported derive macros — `Component` for data attached
//! to entities, `Resource` for world-global state, and `Event` for transient messages; per-system
//! state needs no derive. Systems are plain functions whose parameters declare what they
//! touch; the world infers each system's data usage from those parameters and runs independent
//! systems in parallel.
//!
//! #### Building a world and running its systems
//!
//! A world is two sibling parts: [`WorldData`] holds the entities, resources, and events, and
//! [`WorldBehaviorBuilder`] collects the systems per schedule. Seed the data, register systems,
//! [`build`](WorldBehaviorBuilder::build) the [`WorldBehavior`], and drive it one schedule pass at a
//! time with [`execute_iteration`](WorldBehavior::execute_iteration), passing the data it runs on
//! and a [`ThreadPoolAccess`]: one taken from a [`ThreadPool`] runs independent systems in parallel,
//! [`ThreadPoolAccess::single_threaded`] runs the whole pass on the calling thread.
//! Both parts must come from one type registry, so create the builder from the data's
//! [`types`](WorldData::types).
//!
//! ```rust,no_run
//! use aphyn_ecs::*;
//!
//! #[derive(Component)]
//! struct Position { x: f32, y: f32 }
//!
//! #[derive(Component)]
//! struct Velocity { x: f32, y: f32 }
//!
//! fn integrate(mut q: WorldQuery<(&mut Position, &Velocity)>) {
//!     for (pos, vel) in q.iter_mut() {
//!         pos.x += vel.x;
//!         pos.y += vel.y;
//!     }
//! }
//!
//! let mut data = WorldData::default();
//! let mut behavior = WorldBehaviorBuilder::new(data.types().clone());
//!
//! behavior
//!     .as_mut()
//!     .get_mut(Schedule::Update)
//!     .insert_system(integrate);
//!
//! {
//!     let mut entities = data.entities_mut();
//!
//!     let e = entities.create_entity();
//!     entities.add_component(e, Position { x: 0.0, y: 0.0 }).ok().unwrap();
//!     entities.add_component(e, Velocity { x: 1.0, y: 0.0 }).ok().unwrap();
//! }
//!
//! let pool = ThreadPool::default();
//! let mut behavior = behavior.build();
//! behavior.execute_iteration(Schedule::Update, data.as_mut(), pool.access(), None);
//! behavior.execute_iteration(Schedule::Update, data.as_mut(), ThreadPoolAccess::single_threaded(), None);
//! ```
//!
//! #### Profiling a schedule pass
//!
//! The last argument of `execute_iteration` is an optional [`ProfileRecorder`] (from `aphyn_profiling`).
//! With `Some`, every system run in the pass records a [`ProfileSpan`] of kind [`ProfileSpanKind::System`]
//! named after the system's type name, with the pool worker index it ran on as `thread` and the
//! [`Schedule`] index as `tag`. The app passes `None`; the editor passes a recorder in play mode while
//! its Profiler window records. Each system also receives a `ThreadPoolAccess` carrying a `ProfileCtx` named after
//! it, so the batch tasks, scope jobs and background jobs it starts are recorded as job spans (see `aphyn_utils`).
//! The scheduler runs the systems themselves through an access without that context, so they are not also
//! recorded as batch tasks.
//!
//! ```
//! use aphyn_ecs::*;
//!
//! fn empty_system() {}
//!
//! let mut data = WorldData::default();
//! let mut behavior = WorldBehaviorBuilder::new(data.types().clone());
//! behavior.as_mut().get_mut(Schedule::Update).insert_system(empty_system);
//! let mut behavior = behavior.build();
//!
//! let recorder = ProfileRecorder::new();
//! behavior.execute_iteration(Schedule::Update, data.as_mut(), ThreadPoolAccess::single_threaded(), Some(&recorder));
//!
//! let spans = recorder.take_spans();
//! assert_eq!(spans.len(), 1);
//! assert!(spans[0].name.as_str().ends_with("empty_system"));
//! assert_eq!(spans[0].kind, ProfileSpanKind::System);
//! assert_eq!(spans[0].tag, Schedule::Update.index() as u64);
//! ```
//!
//! #### Parallel work inside a system
//!
//! A [`ThreadPoolAccess`] parameter gives a system the pool its schedule runs on (or a
//! single-threaded stand-in when the schedule runs without one); it declares no data usage. Use it
//! to iterate a query in parallel with [`par_for_each`](WorldQuery::par_for_each) /
//! [`par_for_each_mut`](WorldQuery::par_for_each_mut), to process a slice with
//! [`execute_work_stealing_parallel`](ThreadPoolAccess::execute_work_stealing_parallel), or to offload
//! work that spans frames with [`push_job_handled`](ThreadPoolAccess::push_job_handled), keeping the
//! returned [`JobHandle`] in a resource. These calls block until done and may be nested.
//!
//! ```rust,no_run
//! use aphyn_ecs::*;
//!
//! #[derive(Component)]
//! struct Position { x: f32, y: f32 }
//!
//! #[derive(Component)]
//! struct Velocity { x: f32, y: f32 }
//!
//! fn integrate_parallel(mut q: WorldQuery<(&mut Position, &Velocity)>, thread_pool: ThreadPoolAccess) {
//!     q.par_for_each_mut(thread_pool, |(pos, vel)| {
//!         pos.x += vel.x;
//!         pos.y += vel.y;
//!     });
//! }
//! ```
//!
//! #### Querying entities and their components
//!
//! A [`WorldQuery`] parameter iterates every entity that carries the requested components.
//! Reference items (`&C`, `&mut C`) are required; an `Option<&C>` is fetched when present. A second
//! type argument filters archetypes without binding their data — [`WithFilter`], [`WithoutFilter`],
//! and [`OrFilter`].
//!
//! ```rust,no_run
//! use aphyn_ecs::*;
//!
//! #[derive(Component)]
//! struct Enemy;
//! #[derive(Component)]
//! struct Health(u32);
//! #[derive(Component)]
//! struct Frozen;
//!
//! // Sum the health of every enemy that is not frozen.
//! fn total_active_enemy_health(q: WorldQuery<&Health, (WithFilter<Enemy>, WithoutFilter<Frozen>)>) {
//!     let total: u32 = q.iter().map(|h| h.0).sum();
//!     let _ = total;
//! }
//! ```
//!
//! #### Sharing state through resources
//!
//! A [`Resource`](trait@Resource) is a single world-global value. Read it with [`Res`] and mutate it
//! with [`ResMut`]; wrap either in `Option` to tolerate a missing resource. Insert the initial value
//! through the world data.
//!
//! ```rust,no_run
//! use aphyn_ecs::*;
//!
//! #[derive(Resource, Default)]
//! struct Score(u32);
//!
//! fn add_point(mut score: ResMut<Score>) {
//!     score.0 += 1;
//! }
//!
//! fn announce(score: Res<Score>) {
//!     println!("score is {}", score.0);
//! }
//!
//! let mut data = WorldData::default();
//! data.resources_mut().insert(Score(0));
//!
//! let mut behavior = WorldBehaviorBuilder::new(data.types().clone());
//! behavior.as_mut().get_mut(Schedule::Update).insert_system(add_point);
//! behavior.as_mut().get_mut(Schedule::Update).insert_system(announce);
//! ```
//!
//! #### Immutable resources and building the world data
//!
//! An [`ImmutableResource`](trait@ImmutableResource) is world-global data that never changes once the
//! world is built (the serializer and reflection registries). It lives in a separate holder of the
//! world, so it can be read for the world's whole lifetime next to mutable access to everything else.
//! It is filled only while building: a [`WorldDataBuilder`] gives the resource, entity and event
//! holders as they are plus an [`ImmutableResourcesHolderBuilder`] that stores one
//! [`ImmutableResourceBuilder`] per built type (`insert_value` stores an already-built value).
//! [`build`](WorldDataBuilder::build) builds every builder and seals the holder. Systems read an
//! immutable resource with [`ImmRes`] (or `Option<ImmRes<_>>`), which never conflicts with any
//! other access; other code reads the [`ImmutableResourcesHolderRef`] from `immutable_resources()` of
//! [`WorldData`], [`WorldDataMut`] or [`WorldDataRef`], which stays valid while the resources are
//! borrowed mutably. `WorldData::new` / `default` build a world without immutable resources.
//!
//! ```
//! use aphyn_ecs::*;
//!
//! #[derive(ImmutableResource)]
//! struct Names(Vec<&'static str>);
//!
//! #[derive(Default)]
//! struct NamesBuilder(Vec<&'static str>);
//!
//! impl ImmutableResourceBuilder for NamesBuilder {
//!     type Output = Names;
//!
//!     fn build(self) -> Names {
//!         Names(self.0)
//!     }
//! }
//!
//! #[derive(Resource, Default)]
//! struct Greeted(usize);
//!
//! fn greet(names: ImmRes<Names>, mut res: ResourcesHolderMut) {
//!     res.get_mut::<Greeted>().unwrap().0 += names.0.len();
//! }
//!
//! let mut builder = WorldDataBuilder::default();
//! builder.resources_mut().insert(Greeted::default());
//! builder.immutable_resources().insert(NamesBuilder::default());
//! builder.immutable_resources().get_mut::<NamesBuilder>().unwrap().0.push("aphyn");
//! let mut data = builder.build();
//!
//! let mut world = data.as_mut();
//! let imm = world.immutable_resources();
//! let mut res = world.resources_mut();
//! res.get_mut::<Greeted>().unwrap().0 += imm.get::<Names>().unwrap().0.len();
//!
//! let mut behavior = WorldBehaviorBuilder::new(data.types().clone());
//! behavior.as_mut().get_mut(Schedule::Update).insert_system(greet);
//! let mut behavior = behavior.build();
//! behavior.execute_iteration(Schedule::Update, data.as_mut(), ThreadPoolAccess::single_threaded(), None);
//!
//! assert_eq!(data.resources().get::<Greeted>().unwrap().0, 2);
//! ```
//!
//! #### Reading and writing events
//!
//! An [`Event`](trait@Event) is a transient message. Append events with [`EvtMut`] and read the
//! current frame's events with [`Evt`]. The event buffers are cleared between schedule passes by the
//! engine driving the world.
//!
//! ```rust,no_run
//! use aphyn_ecs::*;
//!
//! #[derive(Event)]
//! struct Damage { amount: u32 }
//!
//! fn deal_damage(mut writer: EvtMut<Damage>) {
//!     writer.push(Damage { amount: 10 });
//! }
//!
//! fn apply_damage(reader: Evt<Damage>) {
//!     for damage in reader.iter() {
//!         let _ = damage.amount;
//!     }
//! }
//! ```
//!
//! #### Keeping per-system state with `Local`
//!
//! A [`Local`] parameter holds state private to one system. Any `'static + Default` type works —
//! no derive is needed; the value is created from `Default` the first time the system runs. A
//! system may take each `Local` type only once.
//!
//! ```rust,no_run
//! use aphyn_ecs::*;
//!
//! #[derive(Default)]
//! struct Ticks(u64);
//!
//! fn count_ticks(mut ticks: Local<Ticks>) {
//!     ticks.0 += 1;
//! }
//! ```
//!
//! #### Making structural changes with whole-world access
//!
//! Creating or destroying entities and adding or removing components is a structural change that
//! cannot run alongside systems touching the same data. A system can take a whole part of the
//! world instead of individual types: [`EntitiesHolderMut`], [`ResourcesHolderMut`], and
//! [`EventsHolderMut`] claim all entities, resources, or events mutably, and [`WorldDataMut`]
//! claims all three. The `*Ref` counterparts ([`EntitiesHolderRef`], [`WorldDataRef`], …) claim
//! them read-only. Such a system never runs concurrently with a system using the same part.
//!
//! ```rust,no_run
//! use aphyn_ecs::*;
//!
//! #[derive(Component)]
//! struct Spawned;
//!
//! fn spawn_one(mut entities: EntitiesHolderMut) {
//!     let e = entities.create_entity();
//!     entities.add_component(e, Spawned).ok().unwrap();
//! }
//!
//! fn spawn_with_resources(mut world: WorldDataMut) {
//!     let (_res, mut entities, _evt) = world.as_tuple_mut();
//!     entities.create_entity();
//! }
//! ```
//!
//! Code that knows a component only by its `AnyTypeId` (the inspector, animation, prefabs) reads it
//! untyped with `get_component_any` / `get_component_any_mut` (and removes it with
//! `remove_component_any`), which return an `aphyn_any` `AnyRef` /
//! `AnyMut` tagged with the world's types registry, or `None` when the id belongs to another
//! types registry or the entity lacks the component. The world, resource and entity views expose that registry through `types()`.
//!
//! Serialized entity references are plain `u64` ids. `encode_entity_as_id` maps a live entity to its
//! slot index + 1 (0 for a missing or destroyed entity), and `decode_entity_from_id` reverses it,
//! returning [`EntityId::EMPTY`] for 0 or an id whose slot holds no entity.
//!
//! ```
//! use aphyn_ecs::*;
//!
//! let mut data = WorldData::default();
//! let mut entities = data.entities_mut();
//!
//! let all = [entities.create_entity(), entities.create_entity(), entities.create_entity()];
//! for e in all {
//!     let id = entities.encode_entity_as_id(e);
//!     assert_ne!(id, 0);
//!     assert_eq!(entities.decode_entity_from_id(id), e);
//! }
//! assert_eq!(entities.decode_entity_from_id(0), EntityId::EMPTY);
//!
//! let id = entities.encode_entity_as_id(all[1]);
//! entities.destroy_entity(all[1]);
//! assert_eq!(entities.encode_entity_as_id(all[1]), 0);
//! assert_eq!(entities.decode_entity_from_id(id), EntityId::EMPTY);
//! ```
//!
//! #### Ordering systems and grouping them
//!
//! By default systems in a pass run in any order that respects their data dependencies. Pin a
//! relative order explicitly with [`order_system`](SystemsHolderBuilderMut::order_system) /
//! `before_system`, and bundle several systems under a named handle with
//! [`group`](SystemsHolderBuilderMut::group) so they can be ordered together. Each
//! `before_system` / `before_group` call orders the *previous* entry before the new one, so a call
//! sequence builds a chain, not a fan-out from the first system: to put several systems after the
//! same one, start a separate `order_system` per edge. Chains from different call sites are merged
//! into one graph, and conflicting ones panic with a circular-dependency error when the schedule is
//! built. [`SystemsHolderBuilderMut::clear`] drops every system, ordering edge, and group registered
//! so far in that schedule, and [`WorldBehaviorBuilderMut::clear`] does the same for every schedule
//! (the editor uses it to strip a game library's systems from its simulated world).
//!
//! ```rust,no_run
//! use aphyn_ecs::*;
//!
//! fn read_input() {}
//! fn step_physics() {}
//! fn draw() {}
//!
//! let data = WorldData::default();
//! let mut builder = WorldBehaviorBuilder::new(data.types().clone());
//! let mut behavior = builder.as_mut();
//! let mut update = behavior.get_mut(Schedule::Update);
//!
//! update.insert_system(read_input);
//! update.insert_system(step_physics);
//! update.insert_system(draw);
//!
//! // read_input runs before step_physics, which runs before draw.
//! let _ = update
//!     .order_system(read_input)
//!     .before_system(step_physics)
//!     .before_system(draw);
//! ```
//!
//! # How to maintain
//!
//! #### Two layers: FFI core and safe wrappers
//!
//! Every container exists in two forms. A `#[repr(C)]` `*UnsafeFfi` type owns the raw storage and
//! exposes only pointer-based, `unsafe` operations; a borrow-checked wrapper (`*Mut` / `*Ref`) pairs
//! that storage with a [`TypesRegistryCache`] and presents the safe, generic API the rest of the
//! crate uses. [`WorldDataUnsafeFfi`] bundles the three stores — resources, events, and entities —
//! plus the sealed [`ImmutableResourcesHolderUnsafeFfi`]; [`WorldDataBuilderUnsafeFfi`] has the same
//! stores and an [`ImmutableResourcesHolderBuilderUnsafeFfi`] instead, and `build` moves the stores
//! over. The immutable holder has no mutating API after that, which is what makes handing out
//! [`ImmutableResourcesHolderRef`]s with the full world lifetime (also from [`WorldDataMut`]) sound.
//! Builder entries are keyed by the built type's id and carry an `extern "C-unwind"` build function
//! monomorphized in the binary that inserted them, so builders from a game library build on the host.
//! Init contexts (`aphyn_app`) and the game-library entry point pass the builder, not the built world.
//! [`WorldBehaviorBuilderFfi`] / [`WorldBehaviorFfi`] hold the per-schedule systems as a separate
//! sibling. Nothing owns both: a schedule runs by handing the data pointer to
//! [`WorldBehavior::execute_iteration`], the same way `aphyn_render_features` hands it to render
//! features. The two must share one [`TypesRegistryAccessFfi`] (ids are per registry), which is why
//! [`WorldBehaviorBuilder::new`] takes the cache from [`WorldData::types`]; nothing checks this at
//! run time. The stable `#[repr(C)]` layout is what lets
//! these structures cross the FFI boundary, which is why type identity is carried as a runtime `u64`
//! rather than a Rust generic. Schedule builders are driven through `SystemsHolderBuilderFfiVTable`
//! (insert, order, group, clear, build); changing that vtable changes its layout, so game libraries
//! must be rebuilt against the same engine version as the host. A built schedule runs through
//! `SystemsHolderFfi::execute_iteration_fn`, which takes the data pointer, the `ThreadPoolAccess`, an
//! `FfiOption<&ProfileRecorder>` and the profile tag (the schedule index). Without a recorder a system
//! runs exactly as before; with one it is wrapped in `ProfileRecorder::measure`.
//!
//! #### Runtime type identity
//!
//! The types registry ([`TypesRegistryAccessFfi`], [`TypesRegistryCache`],
//! [`RegistrySpecificTypeId`]) lives in `aphyn_any` and is re-exported here; its crate docs
//! describe the ids, tags and caches. Each [`WorldData`] owns one registry. Components,
//! resources, events, and system resources are all registered lazily through `get_or_register` the
//! first time they are used. Untyped storage (resources kept as `AnyBox` values in
//! [`ResourcesHolderUnsafeFfi`], `EventsHolderNative`, archetype memory) allocates and drops values
//! purely from the stored type info. Typed resource access checks the stored box against the
//! type's cached id (one integer compare); untyped component access tags the returned refs with
//! the component's stored id.
//!
//! Code across the boundary that receives only a raw `*mut WorldDataUnsafeFfi` (a render feature
//! from a game library, see `aphyn_render_features`) reads the world's registry through
//! [`WorldDataUnsafeFfi::types`], builds its own [`TypesRegistryCache`] from a clone of it, and
//! pairs both with the unsafe [`WorldDataMut::new`]. A cache is only valid for the registry it was
//! built from.
//!
//! #### Archetype storage
//!
//! Entities are grouped into archetypes — one contiguous store per distinct set of component types —
//! so a query scans only the archetypes that match. Adding or removing a component moves an entity to
//! a different archetype. Within an archetype, removal is a swap-remove: the last entity is copied
//! into the freed slot, so the archetype-level `destroy_entity` / `add_component` / `remove_component`
//! operations return the entity that was moved, and [`EntitiesHolderUnsafeFfi`] uses that returned
//! entity to fix up its location metadata. Batched `set_components` computes the destination archetype
//! once, drops replaced components in place, and moves the entity at most once. Component access goes through cached per-type ids
//! ([`RegistrySpecificTypeId`]) so iteration avoids repeated registry lookups.
//!
//! #### Data usage drives parallel scheduling
//!
//! Each [`SystemParam`] reports what it touches into a [`DataUsageBuilder`], separately for the
//! three world parts (resources, entities, events): a per-type read or write
//! ([`Res`]/[`ResMut`], [`Evt`]/[`EvtMut`], the components in a [`WorldQuery`], the `EntityId`
//! read of [`EntitiesInfo`]), a private system resource ([`Local`]), or a whole part at once
//! (`add_global`, used by the holder parameters such as [`ResourcesHolderMut`] and by
//! [`WorldDataMut`] / [`WorldDataRef`] for all three parts). Each part builds into a
//! [`WorldPartDataUsage`] that is either `ByType` or `Global { is_mut }`. [`ImmRes`] records a read
//! in a fourth, by-type-only `immutable_resources` part that is never compared for conflicts (an
//! [`ImmutableResourcesHolderRef`] parameter records nothing), since nothing writes it while systems run. The resulting
//! [`DataUsage`] is analyzed when a schedule is built: `create_ordering_graph` walks the parts
//! one by one and adds an edge between two systems whenever their accesses conflict
//! (write-after-read, read-after-write, write-after-write, or any access against a
//! global-mutable claim on the same part), and any explicit ordering is layered on top. At run time `SystemsHolderNative` walks the
//! resulting [`OrderGraph`] through [`ThreadPoolAccess::execute_graph`] (an `OrderGraphIterator`
//! wrapped as a [`GraphIter`]: `next(Some(done))` ends `done`, `next` starts the next ready system),
//! starting each system once its predecessors finish, so non-conflicting systems execute
//! concurrently; with a single-threaded access they run one by one in a valid order. The holder
//! owns no pool: the access is passed per pass and handed to every system through
//! [`SystemCtxFfi`]`::thread_pool`, a `#[repr(C)]` field that is part of the engine/game-library
//! ABI. The access is only valid for the duration of the system call. A conflicting or
//! invalid usage within one system (for example two mutable claims on the same type, or a
//! global-mutable claim mixed with any other access to that part) makes
//! [`DataUsageBuilder::build`] return `None`, and the system panics while being registered.
//!
//! #### System parameters and their safety contract
//!
//! A free function becomes a system through the blanket `SystemWithMarker` implementation, which is
//! generated for functions of up to fifteen [`SystemParam`] arguments. Both [`SystemParam`] and
//! [`SystemWithMarker`] are `unsafe` traits: their implementations are produced automatically and are
//! sound only because the scheduler honors the declared [`DataUsage`]. `SystemParam::new` hands out
//! references into the live world from raw pointers and performs no access synchronization itself, so
//! constructing a parameter outside the scheduler — where the order graph has not guaranteed
//! exclusive or shared access — is undefined behavior. If a required resource or event is absent the
//! system panics rather than silently skipping work.
//!
//! #### Schedules
//!
//! [`Schedule`] is a fixed set of passes ([`Start`](Schedule::Start),
//! [`FixedUpdate`](Schedule::FixedUpdate), [`Update`](Schedule::Update)). The world holds one
//! independent system set per schedule, and the driving application chooses when each pass runs.
//! `aphyn_app` and the editor's simulated world run `Start` once, then per frame zero or more
//! `FixedUpdate` passes (one per elapsed fixed time step) followed by exactly one `Update` pass.
//! Rendering is not a schedule: it runs through the render features of `aphyn_render_features`.

mod behavior;
mod data;
mod data_usage;


pub use behavior::*;
pub use data::*;
pub use data_usage::*;
pub use aphyn_any::*;

pub use aphyn_ecs_macros::*;
pub use aphyn_utils::thread_pool::{GraphIter, JobHandle, TaskId, ThreadPool, ThreadPoolAccess};
pub use aphyn_profiling::{OwnedProfileCtx, ProfileCtx, ProfileRecorder, ProfileSpan, ProfileSpanKind};

// todo: fix mods use in the whole crate
