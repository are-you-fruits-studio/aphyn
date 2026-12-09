//! # aphyn_asset_storage
//!
//! In-memory storage for engine assets (meshes, textures, materials, audio clips,
//! prefabs, fonts), addressed by lightweight handles instead of by ownership or
//! pointers.
//!
//! # How to use
//!
//! #### Storing an asset and keeping a handle to it
//!
//! Insert a value into an [`AssetStorageResource<T>`] to take ownership of it and
//! receive an [`AssetHandle<T>`]. The handle is small, [`Copy`]-cheap to clone, and
//! safe to store in components; the storage keeps the asset itself.
//!
//! ```
//! use aphyn_asset_storage::AssetStorageResource;
//!
//! let mut clips: AssetStorageResource<String> = AssetStorageResource::new();
//!
//! let handle = clips.insert("explosion.wav".to_string());
//! assert_eq!(clips.get(&handle).map(String::as_str), Some("explosion.wav"));
//!
//! // Removing returns the asset and invalidates the handle.
//! assert_eq!(clips.remove(&handle).as_deref(), Some("explosion.wav"));
//! assert!(clips.get(&handle).is_none());
//! ```
//!
//! #### Looking an asset up by a string key
//!
//! Register a handle under a string key (typically the asset's source path) so the
//! same asset can be found again without re-inserting it. The engine's asset loader
//! registers every asset it loads under its asset key, so this is also how loaded
//! assets are looked up.
//!
//! ```
//! use aphyn_asset_storage::AssetStorageResource;
//! use aphyn_ffi::FfiString;
//!
//! let mut clips: AssetStorageResource<String> = AssetStorageResource::new();
//!
//! let handle = clips.insert("explosion.wav".to_string());
//! clips.register(FfiString::from_string("sfx/explosion".to_string()), handle.clone());
//!
//! assert_eq!(clips.get_registered("sfx/explosion"), Some(&handle));
//! assert_eq!(clips.get_registered("sfx/missing"), None);
//! ```
//!
//! #### Reading assets from inside a system
//!
//! Each asset type lives as its own ECS resource, so a system pulls the storage in
//! with [`Res`](aphyn_ecs::Res) / [`ResMut`](aphyn_ecs::ResMut) and resolves the
//! handles held by its components.
//!
//! ```no_run
//! use aphyn_asset_storage::{AssetHandle, AssetStorageResource};
//! use aphyn_ecs::Res;
//!
//! struct AudioClip;
//!
//! fn play_system(clips: Res<AssetStorageResource<AudioClip>>, handle: AssetHandle<AudioClip>) {
//!     if let Some(_clip) = clips.get(&handle) {
//!         // use the resolved asset
//!     }
//! }
//! ```
//!
//! #### Struct assets
//!
//! Plain game data shared as one asset (enemy stats, level configs) lives in the single
//! [`StructAssetsStorage`] resource, whatever its type, and is referenced by a typed
//! [`StructAssetHandle<T>`]. Typed reads take `T`'s id in the world's types registry (in a system:
//! `res.types().type_id_of()`); a handle read as another type resolves to `None`.
//!
//! ```
//! use aphyn_asset_storage::StructAssetsStorage;
//! use aphyn_ecs::{TypesRegistryAccessFfi, TypesRegistryCache};
//!
//! #[derive(Default)]
//! struct EnemyStats {
//!     hp: f32,
//! }
//!
//! let types = TypesRegistryCache::new(TypesRegistryAccessFfi::new());
//! let mut structs = StructAssetsStorage::new();
//!
//! let handle = structs.insert(EnemyStats { hp: 10.0 }, &types);
//! structs.register("stats/goblin.asset".into(), handle);
//!
//! assert_eq!(structs.get(&handle, types.type_id_of()).map(|s| s.hp), Some(10.0));
//! assert!(structs.get(&handle.cast::<u32>(), types.type_id_of()).is_none());
//! assert_eq!(structs.get_registered("stats/goblin.asset"), Some(handle.untyped()));
//! ```
//!
//! Loading struct assets from files and registering their types is done by
//! `aphyn_asset_loading` (`register_struct_asset`).
//!
//! # How to maintain
//!
//! #### Handles and stale-handle safety
//!
//! An [`AssetHandle<T>`] is `#[repr(transparent)]` over a
//! [`VersionIndex`]: a slot
//! index plus a version counter. Assets are stored in a
//! [`VersionCollection<T>`](aphyn_utils::index_version_collection::VersionCollection),
//! which reuses freed slots and bumps the slot's version on
//! [`remove`](AssetStorageResource::remove). A handle to a slot that was removed
//! (and possibly re-filled) carries the old version, so
//! [`get`](AssetStorageResource::get) sees the version mismatch and returns `None`
//! rather than a different asset. This is what makes handles safe to keep around
//! after the asset they pointed to is gone.
//!
//! The `PhantomData<Arc<T>>` field carries no runtime cost and performs no reference
//! counting; it only marks the handle as logically referring to a `T`. All of
//! `AssetHandle`'s trait impls ([`Hash`], [`Eq`], [`Ord`], [`Clone`], [`Debug`]) are
//! written by hand against the inner `VersionIndex` so they hold for every `T`,
//! regardless of which traits `T` itself implements.
//!
//! #### Per-type storage layout
//!
//! [`AssetStorageResource<T>`] is `#[repr(C)]` and holds two structures: a
//! `VersionCollection<(T, FfiOption<FfiString>)>` of the assets, each paired with the
//! key it is registered under (if any), and an
//! [`FfiIndexMap`]`<FfiString, AssetHandle<T>>` mapping keys to handles. The two are
//! kept in sync both ways, so a key maps to at most one asset and an asset has at most
//! one key: [`register`](AssetStorageResource::register) stores the key on the asset
//! and, if the key already pointed at another asset, clears that asset's key (it
//! returns `false` when the handle does not resolve);
//! [`unregister`](AssetStorageResource::unregister) clears the asset's key but keeps
//! the asset; and [`remove`](AssetStorageResource::remove) also removes the asset's
//! key. [`insert_and_register`](AssetStorageResource::insert_and_register) does both
//! steps at once, and [`get_registration`](AssetStorageResource::get_registration) /
//! [`get_all`](AssetStorageResource::get_all) read the keys back, which is how assets
//! are saved by key. [`get_all_mut`](AssetStorageResource::get_all_mut) visits every asset mutably, e.g. to
//! rebuild all of them in place. The FFI types exist because storages cross the engine's FFI
//! boundary; the `Send`/`Sync` impls for `AssetStorageResource<T>` are written
//! manually and conditioned on `T`. [`AssetHandle::EMPTY`] (also the `Default`) is a
//! handle that never resolves.
//!
//! #### The type-erased container
//!
//! [`AssetsStorageResource`] is a container that holds one
//! `AssetStorageResource<T>` per asset type, keyed by [`TypeId`] inside a
//! `Box<dyn Any + Send + Sync>`, with [`get`](AssetsStorageResource::get) /
//! [`get_mut`](AssetsStorageResource::get_mut) /
//! [`get_or_create`](AssetsStorageResource::get_or_create) downcasting back to the
//! concrete type. In the current engine, subsystems instead insert each
//! `AssetStorageResource<T>` directly as its own ECS resource (see `aphyn_render_ecs`
//! and `aphyn_audio`), so the container is the alternative aggregate entry point
//! rather than the path the engine wires up by default.
//!
//! #### Struct asset storage
//!
//! [`StructAssetsStorage`] and [`StructAssetHandle<T>`] are deliberately separate from
//! `AssetStorageResource` / `AssetHandle`: one storage holds the values of every struct type as
//! [`AnyBox`](aphyn_ecs::AnyBox)es, so loading and saving need no per-type storage or context entry.
//! The storage keeps the same key/handle bookkeeping as `AssetStorageResource` (a key maps to at
//! most one asset and an asset has at most one key; re-registering an asset under a new key also
//! drops its old key). A handle's `T` is not checked when it is created
//! ([`cast`](StructAssetHandle::cast) is free); it is checked on every typed read, against the
//! value's registry id or, across registries, its type info. Erased access (`*_any`,
//! [`UntypedStructAssetHandle`]) is for loaders, serializers and the editor.

mod struct_assets;

pub use struct_assets::*;

use std::{
    any::{Any, TypeId}, collections::HashMap, fmt::Debug, hash::{Hash, Hasher}, marker::PhantomData, sync::Arc
};

use aphyn_ecs::Resource;
use aphyn_ffi::{FfiIndexMap, FfiOption, FfiString};
use aphyn_utils::index_version_collection::{VersionCollection, VersionIndex};

// todo: ffi
#[derive(Resource)]
pub struct AssetsStorageResource {
    storages: HashMap<TypeId, Box<dyn Any + Send + Sync>>,
}

impl AssetsStorageResource {
    pub fn new() -> Self {
        Self {
            storages: HashMap::new(),
        }
    }

    pub fn get<T: Send + Sync>(&self) -> Option<&AssetStorageResource<T>> {
        Some(self.storages.get(&TypeId::of::<T>())?.downcast_ref().unwrap())
    }

    pub fn get_mut<T: Send + Sync>(&mut self) -> Option<&mut AssetStorageResource<T>> {
        Some(self.storages.get_mut(&TypeId::of::<T>())?.downcast_mut().unwrap())
    }

    pub fn get_or_create<T: Send + Sync>(&mut self) -> &mut AssetStorageResource<T> {
        self.storages
            .entry(TypeId::of::<T>())
            .or_insert_with(|| Box::new(AssetStorageResource::<T>::new()))
            .downcast_mut()
            .unwrap()
    }
}

#[repr(C)]
pub struct AssetStorageResource<T: 'static> {
    assets: VersionCollection<(T, FfiOption<FfiString>)>,
    assets_by_key: FfiIndexMap<FfiString, AssetHandle<T>>,
}

// todo: support generics in Resource impl macro
impl<T: 'static + Send + Sync> Resource for AssetStorageResource<T> {}

impl<T: 'static> AssetStorageResource<T> {
    pub fn new() -> Self {
        Self {
            assets: VersionCollection::new(),
            assets_by_key: FfiIndexMap::new(),
        }
    }

    pub fn insert(&mut self, asset: T) -> AssetHandle<T> {
        AssetHandle::<T>::new(self.assets.insert((asset, None.into())))
    }

    pub fn insert_and_register(&mut self, asset: T, key: FfiString) -> AssetHandle<T> {
        let handle = self.insert(asset);
        self.register(key, handle.clone());
        handle
    }

    pub fn remove(&mut self, handle: &AssetHandle<T>) -> Option<T> {
        let Some((asset, key)) = self.assets.remove(handle.index()) else {
            return None;
        };

        if let Some(key) = key.into_option() {
            self.assets_by_key.remove_swap(key.as_str());
        }

        Some(asset)
    }

    pub fn get(&self, handle: &AssetHandle<T>) -> Option<&T> {
        self.assets.get(handle.index()).map(|a| &a.0)
    }

    pub fn get_mut(&mut self, handle: &AssetHandle<T>) -> Option<&mut T> {
        self.assets.get_mut(handle.index()).map(|a| &mut a.0)
    }

    pub fn register(&mut self, key: FfiString, handle: AssetHandle<T>) -> bool {
        let Some(cell) = self.assets.get_mut(handle.index()) else {
            return false;
        };

        if cell.1.as_ref().map(|s| s.as_str()) == Some(key.as_str()) {
            return true;
        }

        cell.1 = FfiOption::Some(key.clone());

        if let Some(removed_handle) = self.assets_by_key.insert(key, handle) {
            self.assets.get_mut(removed_handle.index()).unwrap().1 = None.into();
        };

        true
    }

    pub fn unregister(&mut self, key: &str) -> bool {
        let Some(removed_handle) = self.assets_by_key.remove_swap(key) else {
            return false;
        };

        self.assets.get_mut(removed_handle.index()).unwrap().1 = None.into();
        true
    }

    pub fn get_registered(&self, key: &str) -> Option<&AssetHandle<T>> {
        self.assets_by_key.get(key)
    }

    pub fn get_registration(&self, handle: &AssetHandle<T>) -> Option<&str> {
        self.assets.get(handle.index()).map(|a| a.1.as_ref()).flatten().map(|a| a.as_str())
    }

    pub fn get_all(&self) -> impl Iterator<Item = (&T, Option<&str>)> {
        self.assets.iter().map(|(i, r)| (i, r.as_ref().map(|s| s.as_str())))
    }

    pub fn get_all_mut(&mut self) -> impl Iterator<Item = &mut T> {
        self.assets.iter_mut().map(|(asset, _)| asset)
    }
}

unsafe impl<T: Send> Send for AssetStorageResource<T> {}
unsafe impl<T: Sync> Sync for AssetStorageResource<T> {}

//

#[repr(transparent)]
pub struct AssetHandle<T> {
    index: VersionIndex,
    _phantom: PhantomData<Arc<T>>,
}

impl<T> AssetHandle<T> {
    pub const EMPTY: Self = Self { index: VersionIndex::EMPTY, _phantom: PhantomData };
}

impl<T: 'static> aphyn_reflection::Reflectable for AssetHandle<T> {
    fn reflector() -> aphyn_reflection::Reflector {
        aphyn_reflection::ValueReflectorBuilder::<Self>::new()
            .default_fn(Some(Self::default))
            .clone_fn(Some(Self::clone))
            .build()
    }
}

impl<T> Default for AssetHandle<T> {
    fn default() -> Self {
        Self::EMPTY
    }
}

impl<T> Debug for AssetHandle<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AssetHandle").field("index", &self.index).finish()
    }
}

impl<T> Hash for AssetHandle<T> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.index.hash(state);
    }
}

impl<T> PartialEq for AssetHandle<T> {
    fn eq(&self, other: &Self) -> bool {
        self.index == other.index
    }
}
impl<T> Eq for AssetHandle<T> {}

impl<T> PartialOrd for AssetHandle<T> {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        self.index.partial_cmp(&other.index)
    }
}
impl<T> Ord for AssetHandle<T> {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.index.cmp(&other.index)
    }
}

impl<T> Clone for AssetHandle<T> {
    fn clone(&self) -> Self {
        Self {
            index: self.index,
            _phantom: Default::default(),
        }
    }
}

impl<T> AssetHandle<T> {
    pub fn new(index: VersionIndex) -> Self {
        Self {
            index,
            _phantom: Default::default(),
        }
    }

    pub fn index(&self) -> VersionIndex {
        self.index
    }
}
