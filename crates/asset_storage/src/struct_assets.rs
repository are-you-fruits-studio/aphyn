use std::{
    fmt::Debug,
    hash::{Hash, Hasher},
    marker::PhantomData,
};

use aphyn_ecs::{AnyBox, AnyRef, AnyTypeId, RegistrySpecificTypeId, Resource, TypesRegistryCache};
use aphyn_ffi::{FfiIndexMap, FfiOption, FfiString};
use aphyn_utils::index_version_collection::{VersionCollection, VersionIndex};

#[derive(Resource)]
#[repr(C)]
pub struct StructAssetsStorage {
    assets: VersionCollection<(AnyBox, FfiOption<FfiString>)>,
    assets_by_key: FfiIndexMap<FfiString, UntypedStructAssetHandle>,
}

impl Default for StructAssetsStorage {
    fn default() -> Self {
        Self::new()
    }
}

impl StructAssetsStorage {
    pub fn new() -> Self {
        Self {
            assets: VersionCollection::new(),
            assets_by_key: FfiIndexMap::new(),
        }
    }

    pub fn insert<T: 'static>(&mut self, asset: T, types: &TypesRegistryCache) -> StructAssetHandle<T> {
        self.insert_any(AnyBox::new(asset, types)).cast()
    }

    pub fn get<T: 'static>(&self, handle: &StructAssetHandle<T>, id: RegistrySpecificTypeId<T>) -> Option<&T> {
        self.get_any(handle)?.downcast_ref(id)
    }

    pub fn get_mut<T: 'static>(&mut self, handle: &StructAssetHandle<T>, id: RegistrySpecificTypeId<T>) -> Option<&mut T> {
        self.get_any_mut(handle)?.downcast_mut(id)
    }

    pub fn insert_any(&mut self, asset: AnyBox) -> UntypedStructAssetHandle {
        StructAssetHandle::new(self.assets.insert((asset, None.into())))
    }

    pub fn insert_any_and_register(&mut self, asset: AnyBox, key: FfiString) -> UntypedStructAssetHandle {
        let handle = self.insert_any(asset);
        self.register(key, handle);
        handle
    }

    pub fn get_any<T>(&self, handle: &StructAssetHandle<T>) -> Option<&AnyBox> {
        self.assets.get(handle.index()).map(|a| &a.0)
    }

    pub fn get_any_mut<T>(&mut self, handle: &StructAssetHandle<T>) -> Option<&mut AnyBox> {
        self.assets.get_mut(handle.index()).map(|a| &mut a.0)
    }

    pub fn type_id_of<T>(&self, handle: &StructAssetHandle<T>) -> Option<AnyTypeId> {
        self.get_any(handle).map(AnyBox::type_id)
    }

    // returns the previous value, or gives the new one back when the handle doesn't resolve
    pub fn replace_any<T>(&mut self, handle: &StructAssetHandle<T>, asset: AnyBox) -> Result<AnyBox, AnyBox> {
        match self.get_any_mut(handle) {
            Some(stored) => Ok(std::mem::replace(stored, asset)),
            None => Err(asset),
        }
    }

    pub fn remove<T>(&mut self, handle: &StructAssetHandle<T>) -> Option<AnyBox> {
        let (asset, key) = self.assets.remove(handle.index())?;

        if let Some(key) = key.into_option() {
            self.assets_by_key.remove_swap(key.as_str());
        }

        Some(asset)
    }

    pub fn register<T>(&mut self, key: FfiString, handle: StructAssetHandle<T>) -> bool {
        let handle = handle.untyped();

        let Some(cell) = self.assets.get_mut(handle.index()) else {
            return false;
        };

        if cell.1.as_ref().map(|s| s.as_str()) == Some(key.as_str()) {
            return true;
        }

        if let Some(old_key) = std::mem::replace(&mut cell.1, FfiOption::Some(key.clone())).into_option() {
            self.assets_by_key.remove_swap(old_key.as_str());
        }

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

    pub fn get_registered(&self, key: &str) -> Option<UntypedStructAssetHandle> {
        self.assets_by_key.get(key).copied()
    }

    pub fn get_registration<T>(&self, handle: &StructAssetHandle<T>) -> Option<&str> {
        self.assets.get(handle.index()).and_then(|a| a.1.as_ref()).map(|a| a.as_str())
    }

    pub fn get_all(&self) -> impl Iterator<Item = (AnyRef<'_>, Option<&str>)> {
        self.assets
            .iter()
            .map(|(a, k)| (a.as_any_ref(), k.as_ref().map(|s| s.as_str())))
    }
}

//

#[repr(transparent)]
pub struct StructAssetHandle<T> {
    index: VersionIndex,
    _phantom: PhantomData<fn() -> T>,
}

pub type UntypedStructAssetHandle = StructAssetHandle<()>;

impl<T> StructAssetHandle<T> {
    pub const EMPTY: Self = Self {
        index: VersionIndex::EMPTY,
        _phantom: PhantomData,
    };

    pub fn new(index: VersionIndex) -> Self {
        Self {
            index,
            _phantom: PhantomData,
        }
    }

    pub fn index(&self) -> VersionIndex {
        self.index
    }

    pub fn cast<U>(self) -> StructAssetHandle<U> {
        StructAssetHandle::new(self.index)
    }

    pub fn untyped(self) -> UntypedStructAssetHandle {
        self.cast()
    }
}

impl<T: 'static> aphyn_reflection::Reflectable for StructAssetHandle<T> {
    fn reflector() -> aphyn_reflection::Reflector {
        aphyn_reflection::ValueReflectorBuilder::<Self>::new()
            .default_fn(Some(Self::default))
            .clone_fn(Some(Self::clone))
            .build()
    }
}

impl<T> Default for StructAssetHandle<T> {
    fn default() -> Self {
        Self::EMPTY
    }
}

impl<T> Debug for StructAssetHandle<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StructAssetHandle").field("index", &self.index).finish()
    }
}

impl<T> Hash for StructAssetHandle<T> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.index.hash(state);
    }
}

impl<T> PartialEq for StructAssetHandle<T> {
    fn eq(&self, other: &Self) -> bool {
        self.index == other.index
    }
}
impl<T> Eq for StructAssetHandle<T> {}

impl<T> PartialOrd for StructAssetHandle<T> {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}
impl<T> Ord for StructAssetHandle<T> {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.index.cmp(&other.index)
    }
}

impl<T> Clone for StructAssetHandle<T> {
    fn clone(&self) -> Self {
        *self
    }
}
impl<T> Copy for StructAssetHandle<T> {}

unsafe impl Send for StructAssetsStorage {}
unsafe impl Sync for StructAssetsStorage {}
