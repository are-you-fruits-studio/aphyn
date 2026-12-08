//! # aphyn_serialization
//!
//! A format-agnostic serialization framework: it converts Rust values to and from an
//! in-memory value tree that a concrete format (currently JSON) can be projected onto. The
//! serializer for a nested value is chosen either statically or at runtime from a registry.
//! The engine uses it to persist and load components, prefabs, assets, and other world data.
//!
//! # How to use
//!
//! The unit of data is [`SerializedValue`], an in-memory tree of nulls, primitives, and
//! composites. A type becomes serializable by implementing [`Serializable`] (usually through
//! the [`derive macro`](derive@Serializable)). Serialization runs through a [`SerializerCtx`],
//! which carries a *state* that decides how nested values are handled, and an error callback.
//! Two states ship with the crate: [`PureSerializerCtxState`] dispatches statically to each
//! type's own [`Serializable`] impl, and [`TransSerializerCtxState`] looks the serializer up at
//! runtime in a [`TransSerializerRegistry`] and carries a [`ContextData`] with per-operation data
//! for those serializers. Serializers are registered in a [`TransSerializerRegistryBuilder`],
//! which [`build`](TransSerializerRegistryBuilder::build)s the read-only registry. Inside the
//! engine the world data builder's immutable resources hold the builder (the default-modules setup
//! fills it with the common types), and building the world data builds it into the immutable
//! `SerializersResource` (crate `aphyn_serialization_ecs`, which keeps this crate independent of the ECS).
//!
//! #### Round-trip a value without a registry
//!
//! Derive [`Serializable`] (the type must also implement [`Default`]) and drive it with a
//! [`PureSerializerCtxState`] context. Deserialization writes into an existing value;
//! [`deserialize_default`](SerializerCtx::deserialize_default) starts from `T::default()`:
//!
//! ```
//! use aphyn_serialization::*;
//!
//! #[derive(Serializable, Default, PartialEq, Debug)]
//! struct Player {
//!     name: String,
//!     score: u32,
//! }
//!
//! let mut on_err = |err: SerializationError| panic!("{err}");
//! let mut ctx = SerializerCtx::new(PureSerializerCtxState, &mut on_err);
//!
//! let player = Player { name: String::from("Ada"), score: 42 };
//!
//! let serialized = ctx.serialize(&player, "");
//! let restored: Player = ctx.deserialize_default("", &serialized);
//!
//! assert_eq!(restored, player);
//! ```
//!
//! #### Round-trip a value through a registry
//!
//! Register a [`StandardSerializer`] for the type and for every type it contains, build the
//! registry, then call its [`serialize`](TransSerializerRegistry::serialize) /
//! [`deserialize`](TransSerializerRegistry::deserialize). Errors are passed to the callback
//! instead of being returned:
//!
//! ```
//! use aphyn_serialization::*;
//!
//! #[derive(Serializable, Default, PartialEq, Debug)]
//! struct Player {
//!     name: String,
//!     score: u32,
//! }
//!
//! let types = aphyn_any::TypesRegistryCache::new(aphyn_any::TypesRegistryAccessFfi::new());
//! let mut builder = TransSerializerRegistryBuilder::new();
//! // every type that appears in the data must have a serializer registered
//! builder.register(&types, "String", StandardSerializer::<String>::default());
//! builder.register(&types, "u32", StandardSerializer::<u32>::default());
//! builder.register(&types, "my_game::Player", StandardSerializer::<Player>::default());
//! let registry = builder.build();
//!
//! let player = Player { name: String::from("Ada"), score: 42 };
//!
//! let mut errors = Vec::new();
//! let mut on_err = |err| errors.push(err);
//!
//! let serialized = registry.serialize(&types, &player, "", &mut on_err);
//! let mut restored = Player::default();
//! registry.deserialize(&types, &mut restored, "", &serialized, &mut on_err);
//!
//! assert!(errors.is_empty());
//! assert_eq!(restored, player);
//! ```
//!
//! #### Pass per-operation data to a registered serializer
//!
//! A registry holds only `'static` serializers. Data that differs per operation (borrowed
//! storages, id mappings, loaders) goes into a [`ContextData`] under a [`ContextDataKey`], and
//! the serializer reads it with [`context_data`](SerializerCtx::context_data):
//!
//! ```
//! use aphyn_serialization::*;
//!
//! struct Meters(f32);
//!
//! struct Scale;
//! impl ContextDataKey for Scale {
//!     type Value<'a> = f32;
//! }
//!
//! struct MetersSerializer;
//! impl<'x> Serializer<TransSerializerCtxState<'x>> for MetersSerializer {
//!     type Deserialized = Meters;
//!
//!     fn serializable_default(&self) -> Meters {
//!         Meters(0.0)
//!     }
//!
//!     fn serialize(&self, value: &Meters, ctx: SerializerCtx<TransSerializerCtxState<'x>>, _path: &str) -> SerializedValue {
//!         let scale = ctx.context_data::<Scale>().copied().unwrap_or(1.0);
//!         SerializedPrimitive::Float((value.0 * scale) as f64).into()
//!     }
//!
//!     fn deserialize(&self, value: &mut Meters, ctx: SerializerCtx<TransSerializerCtxState<'x>>, _path: &str, serialized: &SerializedValue) {
//!         let scale = ctx.context_data::<Scale>().copied().unwrap_or(1.0);
//!         if let SerializedValue::Primitive(SerializedPrimitive::Float(v)) = serialized {
//!             value.0 = *v as f32 / scale;
//!         }
//!     }
//! }
//!
//! let types = aphyn_any::TypesRegistryCache::new(aphyn_any::TypesRegistryAccessFfi::new());
//! let mut builder = TransSerializerRegistryBuilder::new();
//! builder.register(&types, "my_game::Meters", MetersSerializer);
//! let registry = builder.build();
//!
//! let scale = 100.0;
//! let context = ContextData::new().with::<Scale>(&scale);
//!
//! let mut on_err = |err: SerializationError| panic!("{err}");
//! let mut ctx = registry.to_ctx(&context, &types, &mut on_err);
//!
//! let serialized = ctx.serialize(&Meters(1.5), "");
//! assert!(matches!(serialized, SerializedValue::Primitive(SerializedPrimitive::Float(v)) if v == 150.0));
//! ```
//!
//! #### Read or write a single field by path
//!
//! Every call takes a `/`-separated path. An empty path addresses the whole value; a non-empty
//! path addresses one nested field or list element, so only that part is produced or
//! overwritten:
//!
//! ```
//! use aphyn_serialization::*;
//!
//! #[derive(Serializable, Default)]
//! struct Player {
//!     name: String,
//!     score: u32,
//! }
//!
//! let mut on_err = |err: SerializationError| panic!("{err}");
//! let mut ctx = SerializerCtx::new(PureSerializerCtxState, &mut on_err);
//!
//! let mut player = Player { name: String::from("Ada"), score: 42 };
//!
//! let score = ctx.serialize(&player, "score");
//! assert!(matches!(score, SerializedValue::Primitive(SerializedPrimitive::Int(42))));
//!
//! ctx.deserialize(&mut player, "score", &SerializedPrimitive::Int(7).into());
//! assert_eq!(player.score, 7);
//! assert_eq!(player.name, "Ada");
//! ```
//!
//! #### Maps with non-string keys
//!
//! `FfiIndexMap`, `HashMap` and `BTreeMap` accept any serializable key. A key serialized to a
//! string stays as is; any other key becomes the compact JSON text of its serialized value:
//!
//! ```
//! use std::collections::{BTreeMap, HashMap};
//! use aphyn_ffi::FfiIndexMap;
//! use aphyn_serialization::*;
//!
//! #[derive(Serializable, Default, PartialEq, Eq, Hash, Debug)]
//! struct Cell(i32, i32);
//!
//! let mut on_err = |err: SerializationError| panic!("{err}");
//! let mut ctx = SerializerCtx::new(PureSerializerCtxState, &mut on_err);
//!
//! let ids: BTreeMap<u32, String> = [(1, "a".into()), (20, "b".into())].into_iter().collect();
//! let serialized = ctx.serialize(&ids, "");
//! assert_eq!(serialized.to_json().to_string(), r#"{"1":"a","20":"b"}"#);
//! assert_eq!(ctx.deserialize_default::<BTreeMap<u32, String>>("", &serialized), ids);
//!
//! let cells: HashMap<Cell, u8> = [(Cell(1, 2), 7)].into_iter().collect();
//! let serialized = ctx.serialize(&cells, "");
//! assert_eq!(serialized.to_json().to_string(), r#"{"{\"0\":1,\"1\":2}":7}"#);
//! assert_eq!(ctx.deserialize_default::<HashMap<Cell, u8>>("", &serialized), cells);
//!
//! let cell = ctx.serialize(&cells, r#"{"0":1,"1":2}"#);
//! assert!(matches!(cell, SerializedValue::Primitive(SerializedPrimitive::Int(7))));
//!
//! let names: FfiIndexMap<String, u8> = [("true".into(), 1), ("\"quoted\"".into(), 2)].into_iter().collect();
//! let serialized = ctx.serialize(&names, "");
//! let restored: FfiIndexMap<String, u8> = ctx.deserialize_default("", &serialized);
//! assert_eq!(restored.get("true"), Some(&1));
//! assert_eq!(restored.get("\"quoted\""), Some(&2));
//! ```
//!
//! #### Project to and from JSON
//!
//! [`SerializedValue::to_json`] renders the value tree as a [`serde_json::Value`], and
//! [`SerializedValue::from_json`] reads one back:
//!
//! ```
//! use aphyn_serialization::*;
//!
//! let value = SerializedValue::Primitive(SerializedPrimitive::Int(42));
//!
//! let json = value.to_json();
//! assert_eq!(json.to_string(), "42");
//!
//! let restored = SerializedValue::from_json(&json);
//! assert_eq!(restored.to_json().to_string(), "42");
//! ```
//!
//! #### Implement `Serializable` by hand
//!
//! When the derive does not fit, implement [`Serializable`] for every state that can handle the
//! field types. Build a map with [`SerializerCtx::serialize_map`] and read it back with
//! [`SerializerCtx::deserialize_map`]; both honour the path, so the impl supports field access
//! for free:
//!
//! ```
//! use aphyn_serialization::*;
//!
//! #[derive(Default, PartialEq, Debug)]
//! struct Point { x: f32, y: f32 }
//!
//! impl<S: SerializerCtxState<f32>> Serializable<S> for Point {
//!     fn serialize(&self, mut ctx: SerializerCtx<S>, path: &str) -> SerializedValue {
//!         ctx.serialize_map(path)
//!             .with_field("x", &self.x)
//!             .with_field("y", &self.y)
//!             .finish_as_map(true)
//!     }
//!
//!     fn deserialize(&mut self, mut ctx: SerializerCtx<S>, path: &str, serialized: &SerializedValue) {
//!         ctx.deserialize_map(self, path, serialized)
//!             .with_field("x", &mut self.x)
//!             .with_field("y", &mut self.y);
//!     }
//! }
//!
//! let mut on_err = |err: SerializationError| panic!("{err}");
//! let mut ctx = SerializerCtx::new(PureSerializerCtxState, &mut on_err);
//!
//! let point = Point { x: 1.0, y: 2.0 };
//! let serialized = ctx.serialize(&point, "");
//! let restored: Point = ctx.deserialize_default("", &serialized);
//!
//! assert_eq!(restored, point);
//! ```
//!
//! # How to maintain
//!
//! #### The value tree
//!
//! [`SerializedValue`] is the format-independent intermediate representation everything
//! passes through. It is `Null`, a [`SerializedPrimitive`] (`Bool`, `Int` widened to `i128`,
//! `Float` widened to `f64`, or `String`), or a [`SerializedComposite`]. A composite holds
//! either an ordered [`SerializedMap`] (an `FfiIndexMap`, so field order is preserved) or a
//! `List`, plus an `is_rigid` flag marking values that came from a fixed shape — a struct,
//! tuple, array, or enum variant — as opposed to a dynamic collection. A map may also carry
//! [`SerializedEnumMetadata`] recording the active variant and the full variant list. All of
//! these types are `#[repr(C)]` and built from `aphyn_ffi` containers.
//! [`similar`](SerializedValue::similar) compares two trees while ignoring `is_rigid` and the
//! variant list (the editor uses it to detect changed components), and
//! [`get_by_path`](SerializedValue::get_by_path) /
//! [`get_or_insert_by_path`](SerializedValue::get_or_insert_by_path) walk a tree by path.
//! `SerializedValue` is itself [`Serializable`], which is how prefabs carry component payloads
//! verbatim.
//!
//! #### Paths
//!
//! Paths are `/`-separated (leading and trailing slashes are trimmed by
//! [`normalize_serialization_path`]); [`decompose_serialization_path`] splits off the first
//! segment. Every [`Serializable`] impl must honour the path: with an empty path it handles the
//! whole value; otherwise it forwards the remainder to the addressed field or element only, and
//! primitives return `Null` / ignore the input. The map and list builders implement this by
//! switching between a *root* state (collect all fields) and a *field* state (serialize or
//! deserialize only the matching one). [`deserialize_map`](SerializerCtx::deserialize_map) and
//! [`deserialize_list`](SerializerCtx::deserialize_list) reset the target to its default only
//! for an empty path, so a field missing from the input keeps its default, while a path write
//! leaves the rest of the value untouched.
//!
//! #### Context states
//!
//! [`Serializable<S>`] is generic over the context state `S`, and the state decides how a
//! nested `T` is handled through [`SerializerCtxState<T>`]. [`PureSerializerCtxState`]
//! implements it for every `T: Serializable<PureSerializerCtxState>` by calling `T`'s impl
//! directly. [`TransSerializerCtxState`] is a single registry plus a [`ContextData`]; it
//! implements it for every `T: 'static` by looking up a serializer for `T` in that registry
//! (there is no chain of registries). [`SerializerCtx::map_state`] swaps the state, which the
//! prefab loader uses to drop from a registry-backed context to a pure one.
//!
//! #### Context data
//!
//! [`ContextData`] is how a `'static` serializer gets per-operation, borrowed data: for example
//! `aphyn_asset_loading` registers one `AssetHandle<T>` serializer per asset type, and the
//! context entry for it decides whether a key is only looked up or loaded from disk. An entry is
//! inserted as `&'a K::Value<'a>` under a `'static` marker type `K: ContextDataKey` and read
//! back with [`ContextData::get`] or [`SerializerCtx::context_data`]. It is stored as an erased
//! pointer in an `FfiIndexMap` keyed by `type_name::<K>()` (the same caveat as for the registry
//! below applies). The key is a separate `'static` type with a generic associated `Value<'a>`
//! because `type_name` drops lifetimes, so keying by the value type itself would let a caller
//! read an entry back with a longer lifetime than it was stored with; for the same reason
//! `ContextData<'a>` is invariant in `'a`, and so is [`TransSerializerCtxState`]. A serializer
//! decides itself what a missing entry means; `SerializationError::MissingContextData` exists for
//! reporting it.
//!
//! #### Serializers and the registry
//!
//! [`Serializer<S>`] is what a registry stores: an object that (de)serializes a `Deserialized`
//! type and can create a default instance of it
//! ([`serializable_default`](Serializer::serializable_default)). [`StandardSerializer<T>`]
//! bridges a [`Serializable`] type to it, which is why callers register
//! `StandardSerializer::<T>::default()` rather than the type itself; custom serializers (asset
//! handles, entity ids) implement [`Serializer`] directly.
//!
//! [`TransSerializerRegistry`] stores one [`TransSerializerEntry`] per registered type: its
//! serialized name and a [`TransSerializerFfi`] (the serializer boxed in an `FfiDroppable` plus a
//! static `extern "C-unwind"` vtable, so the registry stays FFI-safe). Entries live in one `FfiVec`
//! with two indexes: a dense vec from the type's `AnyTypeId` id to the entry, and an `FfiIndexMap`
//! from the serialized name to the entry. Serialized data names types only by these names, never by
//! `std::any::type_name`; engine types use an `aphyn::` prefix (see `aphyn_modules`).
//! [`TransSerializerRegistryBuilder::register`] takes the world's types cache, the name and the
//! serializer, resolves the type's id right away, and panics when a type gets a second name, a name
//! gets a second type, or the cache belongs to another types registry than earlier registrations;
//! registering a type again with its name replaces the serializer. [`build`](TransSerializerRegistryBuilder::build)
//! moves the table into an `FfiArc`, so the built registry is immutable and cheap to clone, and keeps
//! a handle of the types registry, so the boxes it creates carry the right id and keep it alive. It
//! holds only `'static` serializers; borrowed data reaches them through [`ContextData`].
//!
//! #### Typed lookups and the local types cache
//!
//! A typed lookup (`ctx.serialize::<T>()`, which every derived `Serializable` makes per field)
//! needs `T`'s id, i.e. a `TypeId -> id` lookup in a `TypesRegistryCache`. `TypeId`s are only
//! meaningful inside one binary, so [`TransSerializerCtxState`] carries a `local_types` cache that
//! always belongs to the binary running the code that holds the state: the caller passes its own to
//! [`to_ctx`](TransSerializerRegistry::to_ctx) / [`to_ctx_state`](TransSerializerRegistry::to_ctx_state),
//! and every `TransSerializerFfi` keeps a clone of the cache of the binary that registered it, which
//! its serialize/deserialize trampolines swap into the state before running the serializer. A
//! serializer from a scripts library therefore resolves its nested types through the library's own
//! cache. Breaking this invariant (handing a state to code of another binary without the swap) makes
//! typed lookups use foreign `TypeId`s. The typed reference then casts the erased pointers back to
//! `T`, guarded by the id.
//!
//! #### Type-erased entry points
//!
//! On a [`TransSerializerCtxState`] context, [`serialize_any`](SerializerCtx::serialize_any) and
//! [`deserialize_any`](SerializerCtx::deserialize_any) take an `aphyn_any` `AnyRef` / `AnyMut`
//! and find the serializer by the value's id. A value of another world (another registry tag) is
//! first resolved to this registry's id through the types registry (`own_type_id`), so values moved
//! between worlds keep working. [`deserialize_default_any`](SerializerCtx::deserialize_default_any)
//! (by serialized name) and [`deserialize_default_any_by_id`](SerializerCtx::deserialize_default_any_by_id)
//! create the value from the serializer's default and return it as an `AnyBox`.
//! [`name_of`](TransSerializerRegistry::name_of) / [`type_id_of_name`](TransSerializerRegistry::type_id_of_name)
//! convert between ids and names. `aphyn_prefab` and animation clips use these to (de)serialize
//! values they only know by name. `ContextData` keys are still `type_name::<K>()`: they name
//! per-operation data slots, not serialized types.
//!
//! #### Errors are reported, not returned; deserialization is lenient
//!
//! A [`SerializerCtx`] carries an `FfiFnMutMut` error callback, and every problem is passed to
//! it as a [`SerializationError`] while (de)serialization carries on. Deserialization is
//! deliberately coercive: reading an int from a string, a bool from a number, a `Vec` from a
//! rigid composite, and so on each yields a best-effort value while reporting an `InvalidInput`
//! error. A missing registered serializer reports `MissingSerializer` (a missing context entry,
//! when a serializer needs one, `MissingContextData`); serialization then yields
//! `Null` and deserialization leaves the target unchanged.
//!
//! #### Enum decoding
//!
//! [`SerializerCtx::deserialize_enum`] builds an [`EnumDeserializerCtx`]; each
//! [`with_variant`](EnumDeserializerCtx::with_variant) supplies a constructor for that variant
//! with defaulted fields. At the root path, `finish` picks the variant named in the enum
//! metadata; if none matches it reports an error and falls back to the first variant. It then
//! replaces the target with the constructed variant and deserializes its fields. At a non-empty
//! path the current variant is kept and the path is forwarded into its fields. An enum with no
//! variants panics.
//!
//! #### The JSON projection is lossy
//!
//! [`SerializedValue::to_json`] clamps `Int` into the `[i64::MIN, u64::MAX]` range and maps
//! non-representable (e.g. non-finite) `Float`s to `Null`. Enum metadata is written under the
//! reserved key `$enum_variant`; a real field literally named `$enum_variant` is skipped with
//! a warning on `stderr`. [`SerializedValue::from_json`] cannot recover the `is_rigid` flag
//! (always reconstructed as `false`) nor the enum variant list (left empty), so a
//! JSON round-trip is not structure-preserving for those fields.
//!
//! #### Built-in impls and gaps
//!
//! The crate implements [`Serializable`] for integers, floats, `bool`, `char`, `String`,
//! `FfiString`, `FfiSmallString`, `&'static str` (serialize only; deserializing reports an
//! error), `()`, `Vec`, `FfiVec`, `Option`, `FfiOption` (as enums with `None` / `Some`),
//! fixed-size arrays, `FfiIndexMap`, `HashMap`, `BTreeMap`, and the `aphyn_math` vectors and
//! quaternion (as maps keyed `x`/`y`/`z`/`w`), and `Color` (a rigid map keyed `r`/`g`/`b`/`a`; it also
//! reads `x`/`y`/`z`/`w`, the keys colors had as `Vec4`). `u128` values above `i128::MAX` are clamped.
//!
//! Maps serialize as non-rigid maps whose field names encode the keys. The key is serialized
//! through the same context; a string result is used verbatim (unless it is itself a JSON string
//! literal, which is JSON-encoded), anything else as its compact JSON text. Decoding first parses
//! the field name as JSON and deserializes the key from that, silently; if that fails or reports
//! errors, it deserializes the key from the raw string, reporting errors normally. This keeps
//! string- and integer-keyed data in its natural form (`"42"`, `"name"`). Caveats: on a
//! registry-backed context the key type needs a registered serializer too; a key whose field
//! name contains `/` cannot be addressed by path; `HashMap` field order is unspecified. The `Mat<C, R, T>` impl is a
//! `todo!()` and panics if called. The numerous `// todo: ffi` markers flag where the FFI
//! surface is still being built out, alongside the crate root's `todo` list.
//!
//! #### Code generation
//!
//! The [`Serializable`](derive@Serializable) derive (in `aphyn_serialization_macros`,
//! re-exported here) emits impls by building Rust *source text* and parsing it. The impl is
//! generic over a context state bounded by `SerializerCtxState` for every field type, and
//! requires `Self: 'static + Default`. Named structs become rigid maps keyed by field name;
//! tuple structs become rigid maps keyed by the field index as a string (`"0"`, `"1"`, …);
//! enums become rigid maps tagged with the variant name and full variant list. Unions are
//! rejected with a panic.

mod serialization_transitive;
mod serialization_pure;
mod serialization_registry;
mod serialization_impls;
mod serialization_model;
mod serialization_utils;
mod serialization_core;
mod serialization_ctx;
mod serialization_context_data;

pub use aphyn_serialization_macros::*;
pub use serialization_transitive::*;
pub use serialization_pure::*;
pub use serialization_registry::*;
pub use serialization_model::*;
pub use serialization_utils::*;
pub use serialization_core::*;
pub use serialization_ctx::*;
pub use serialization_context_data::*;

// todo:
// + impls for standard types
// + macros
// - editor
// - ffi
// + names tuple/struct -> list/map
// - ecs resource (and other public APIs)
// - refactor?