use std::{marker::PhantomData, path::Path, sync::Mutex};

use aphyn_asset_storage::{StructAssetHandle, StructAssetsStorage, UntypedStructAssetHandle};
use aphyn_ecs::{AnyBox, AnyTypeId, ImmutableResource, ImmutableResourceBuilder, TypesRegistryCache, WorldDataBuilderMut};
use aphyn_ffi::{FfiIndexMap, FfiString, FfiVec};
use aphyn_reflection_ecs::ReflectionRegistryResourceBuilder;
use aphyn_serialization::*;
use aphyn_serialization_ecs::SerializersResourceBuilder;

use crate::try_read_serialized_from_file;

pub const STRUCT_ASSET_TYPE_FIELD: &str = "struct_type";
pub const STRUCT_ASSET_DATA_FIELD: &str = "data";

pub fn insert_struct_assets_to(mut data: WorldDataBuilderMut) {
    data.resources_mut().insert(StructAssetsStorage::new());

    let mut imm = data.immutable_resources();
    if imm.get::<StructAssetTypesResourceBuilder>().is_none() {
        imm.insert(StructAssetTypesResourceBuilder::default());
    }
}

pub fn register_struct_asset<T: 'static>(mut data: WorldDataBuilderMut, types: &TypesRegistryCache, name: &str) {
    let mut imm = data.immutable_resources();

    match imm.get_mut::<SerializersResourceBuilder>() {
        Some(serializers) => {
            _ = serializers.register(
                types,
                &format!("aphyn::StructAssetHandle<{name}>"),
                StructAssetHandleSerializer::<T>::new(),
            )
        }
        None => println!("failed to register struct asset {name}: the world has no SerializersResourceBuilder"),
    }

    if let Some(reflection) = imm.get_mut::<ReflectionRegistryResourceBuilder>() {
        reflection.register::<StructAssetHandle<T>>(types);
    }

    if imm.get::<StructAssetTypesResourceBuilder>().is_none() {
        imm.insert(StructAssetTypesResourceBuilder::default());
    }
    imm.get_mut::<StructAssetTypesResourceBuilder>()
        .unwrap()
        .register(name, types.type_id_of::<T>().any_type_id());
}

//

#[repr(C)]
#[derive(Clone, Debug)]
pub struct StructAssetType {
    pub name: FfiString,
    pub id: AnyTypeId,
}

#[repr(C)]
#[derive(Default, Clone)]
pub struct StructAssetTypesResource {
    types: FfiVec<StructAssetType>,
}

impl ImmutableResource for StructAssetTypesResource {}

impl StructAssetTypesResource {
    pub fn all(&self) -> &[StructAssetType] {
        self.types.as_slice()
    }

    pub fn by_name(&self, name: &str) -> Option<&StructAssetType> {
        self.types.iter().find(|t| t.name.as_str() == name)
    }

    pub fn by_id(&self, id: AnyTypeId) -> Option<&StructAssetType> {
        self.types.iter().find(|t| t.id == id)
    }
}

#[repr(C)]
#[derive(Default)]
pub struct StructAssetTypesResourceBuilder {
    types: FfiIndexMap<FfiString, AnyTypeId>,
}

impl StructAssetTypesResourceBuilder {
    pub fn register(&mut self, name: &str, id: AnyTypeId) -> &mut Self {
        self.types.insert(name.into(), id);
        self
    }
}

impl ImmutableResourceBuilder for StructAssetTypesResourceBuilder {
    type Output = StructAssetTypesResource;

    fn build(self) -> StructAssetTypesResource {
        StructAssetTypesResource {
            types: self
                .types
                .iter()
                .map(|(name, id)| StructAssetType {
                    name: name.clone(),
                    id: *id,
                })
                .collect(),
        }
    }
}

//

pub enum StructAssetHandleCtx<'a> {
    Registered(&'a StructAssetsStorage),
    RegisteredLocked(&'a Mutex<&'a mut StructAssetsStorage>),
    LoadTransitively {
        assets: &'a Mutex<&'a mut StructAssetsStorage>,
        assets_dir_path: &'a Path,
    },
}

impl<'a> StructAssetHandleCtx<'a> {
    pub fn with_storage<R>(&self, f: impl FnOnce(&StructAssetsStorage) -> R) -> R {
        match self {
            Self::Registered(assets) => f(assets),
            Self::RegisteredLocked(assets) | Self::LoadTransitively { assets, .. } => f(&**assets.lock().unwrap()),
        }
    }
}

pub struct StructAssetHandleCtxKey;

impl ContextDataKey for StructAssetHandleCtxKey {
    type Value<'a> = StructAssetHandleCtx<'a>;
}

pub struct DirectStructAssetLoadCtx<'a> {
    pub assets: &'a Mutex<&'a mut StructAssetsStorage>,
    pub asset_key: &'a str,
}

pub struct DirectStructAssetLoadCtxKey;

impl ContextDataKey for DirectStructAssetLoadCtxKey {
    type Value<'a> = DirectStructAssetLoadCtx<'a>;
}

//

// `serialized` is the whole asset file: `{ "asset_type": "struct", "struct_type": .., "data": .. }`
pub fn load_struct_asset(mut ctx: SerializerCtx<TransSerializerCtxState>, serialized: &SerializedValue) -> Option<AnyBox> {
    let SerializedValue::Composite(SerializedComposite {
        values: SerializedCompositeValues::Map(map),
        ..
    }) = serialized
    else {
        ctx.report_err(invalid_input("struct asset should be a map"));
        return None;
    };

    let Some(SerializedValue::Primitive(SerializedPrimitive::String(struct_type))) = map.values.get(STRUCT_ASSET_TYPE_FIELD) else {
        ctx.report_err(invalid_input("struct asset has no struct_type string"));
        return None;
    };

    let empty = SerializedValue::Composite(SerializedComposite {
        values: SerializedCompositeValues::Map(SerializedMap::default()),
        is_rigid: false,
    });
    let data = map.values.get(STRUCT_ASSET_DATA_FIELD).unwrap_or(&empty);

    ctx.deserialize_default_any(struct_type.as_str(), "", data)
}

// the inverse of `load_struct_asset`, without the `asset_type` field
pub fn serialize_struct_asset(mut ctx: SerializerCtx<TransSerializerCtxState>, asset: &AnyBox) -> SerializedValue {
    let Some(name) = ctx
        .registry()
        .get_for(asset.type_id(), asset.type_info())
        .map(|e| FfiString::from(e.name()))
    else {
        ctx.report_err(SerializationError::MissingSerializer {
            type_name: asset.type_info().short().name().into(),
        });
        return SerializedValue::Null;
    };

    let data = ctx.serialize_any(asset.as_any_ref(), "");

    let mut values = FfiIndexMap::new();
    values.insert(
        FfiString::from(STRUCT_ASSET_TYPE_FIELD),
        SerializedValue::Primitive(SerializedPrimitive::String(name)),
    );
    values.insert(FfiString::from(STRUCT_ASSET_DATA_FIELD), data);

    SerializedValue::Composite(SerializedComposite {
        values: SerializedCompositeValues::Map(SerializedMap {
            values,
            enum_metadata: None.into(),
        }),
        is_rigid: false,
    })
}

fn invalid_input(message: &str) -> SerializationError {
    SerializationError::InvalidInput { message: message.into() }
}

fn missing_context_data<K: ContextDataKey>() -> SerializationError {
    SerializationError::MissingContextData {
        key: std::any::type_name::<K>().into(),
    }
}

fn read_key(ctx: &mut SerializerCtx<TransSerializerCtxState>, serialized: &SerializedValue) -> Option<FfiString> {
    let SerializedValue::Primitive(SerializedPrimitive::String(key)) = serialized else {
        ctx.report_err(invalid_input("StructAssetHandle can only be deserialized from string"));
        return None;
    };

    Some(key.clone())
}

fn get_or_unregister_if_missing(storage: &mut StructAssetsStorage, key: &str) -> Option<UntypedStructAssetHandle> {
    let handle = storage.get_registered(key)?;

    if storage.get_any(&handle).is_some() {
        return Some(handle);
    }

    storage.unregister(key);
    None
}

pub fn resolve_struct_asset_key(ctx: &mut SerializerCtx<TransSerializerCtxState>, key: &str) -> Option<UntypedStructAssetHandle> {
    let Some(entry) = ctx.context_data::<StructAssetHandleCtxKey>() else {
        ctx.report_err(missing_context_data::<StructAssetHandleCtxKey>());
        return None;
    };

    let handle = match entry {
        StructAssetHandleCtx::Registered(assets) => assets.get_registered(key),
        StructAssetHandleCtx::RegisteredLocked(assets) => assets.lock().unwrap().get_registered(key),
        StructAssetHandleCtx::LoadTransitively { assets, assets_dir_path } => {
            let cached = get_or_unregister_if_missing(&mut assets.lock().unwrap(), key);
            if cached.is_some() {
                return cached;
            }

            let Some(serialized) = try_read_serialized_from_file(assets_dir_path, key) else {
                ctx.report_err(invalid_input(&format!(
                    "StructAssetHandle failed to be deserialized from key {key}"
                )));
                return None;
            };

            // the lock is not held here: the struct may reference other struct assets
            let asset = load_struct_asset(ctx.as_mut(), &serialized)?;

            Some(assets.lock().unwrap().insert_any_and_register(asset, key.into()))
        }
    };

    if handle.is_none() {
        ctx.report_err(invalid_input(&format!("StructAssetHandle with a key \"{key}\" not found")));
    }

    handle
}

//

pub struct StructAssetHandleSerializer<T>(PhantomData<fn(T) -> T>);

impl<T> StructAssetHandleSerializer<T> {
    pub const fn new() -> Self {
        Self(PhantomData)
    }
}

impl<'x, T: 'static> Serializer<TransSerializerCtxState<'x>> for StructAssetHandleSerializer<T> {
    type Deserialized = StructAssetHandle<T>;

    fn serializable_default(&self) -> Self::Deserialized {
        Default::default()
    }

    fn serialize(
        &self,
        value: &Self::Deserialized,
        mut ctx: SerializerCtx<TransSerializerCtxState<'x>>,
        path: &str,
    ) -> SerializedValue {
        if !normalize_serialization_path(path).is_empty() {
            return SerializedValue::Null;
        }

        let Some(entry) = ctx.context_data::<StructAssetHandleCtxKey>() else {
            ctx.report_err(missing_context_data::<StructAssetHandleCtxKey>());
            return SerializedValue::Null;
        };

        let key = entry.with_storage(|assets| assets.get_registration(value).map(FfiString::from));

        if value != &StructAssetHandle::EMPTY && key.is_none() {
            ctx.report_err(invalid_input("StructAssetHandle is not registered"));
        }

        SerializedValue::Primitive(SerializedPrimitive::String(key.unwrap_or_default()))
    }

    fn deserialize(
        &self,
        value: &mut Self::Deserialized,
        mut ctx: SerializerCtx<TransSerializerCtxState<'x>>,
        path: &str,
        serialized: &SerializedValue,
    ) {
        if !normalize_serialization_path(path).is_empty() {
            return;
        }

        *value = Default::default();

        let Some(key) = read_key(&mut ctx, serialized) else {
            return;
        };

        if key.as_str().trim().is_empty() {
            return;
        }

        let Some(handle) = resolve_struct_asset_key(&mut ctx, &key) else {
            return;
        };

        let id = ctx.local_types().type_id_of::<T>();
        let entry = ctx.context_data::<StructAssetHandleCtxKey>().unwrap();
        let is_t = entry.with_storage(|assets| assets.get_any(&handle).is_some_and(|asset| asset.is(id)));

        if !is_t {
            ctx.report_err(invalid_input(&format!(
                "struct asset \"{key}\" is not a {}",
                std::any::type_name::<T>()
            )));
            return;
        }

        *value = handle.cast();
    }
}

//

#[repr(C)]
pub enum DirectSerializableStructAsset {
    Handle(UntypedStructAssetHandle),
    Key(FfiString),
}

pub struct DirectStructAssetSaveSerializer;

impl<'x> Serializer<TransSerializerCtxState<'x>> for DirectStructAssetSaveSerializer {
    type Deserialized = DirectSerializableStructAsset;

    fn serializable_default(&self) -> Self::Deserialized {
        DirectSerializableStructAsset::Key(Default::default())
    }

    fn serialize(
        &self,
        value: &Self::Deserialized,
        mut ctx: SerializerCtx<TransSerializerCtxState<'x>>,
        _path: &str,
    ) -> SerializedValue {
        let Some(entry) = ctx.context_data::<StructAssetHandleCtxKey>() else {
            ctx.report_err(missing_context_data::<StructAssetHandleCtxKey>());
            return SerializedValue::Null;
        };

        let asset = entry.with_storage(|assets| {
            let handle = match value {
                DirectSerializableStructAsset::Handle(handle) => Some(*handle),
                DirectSerializableStructAsset::Key(key) => assets.get_registered(key.as_str()),
            };
            handle.and_then(|h| assets.get_any(&h)).map(|a| a as *const AnyBox)
        });

        let Some(asset) = asset else {
            ctx.report_err(invalid_input(
                "failed to serialize struct asset, the handle or key doesn't resolve",
            ));
            return SerializedValue::Null;
        };

        // not under the storage lock: the struct may reference other struct assets; nothing removes it meanwhile
        serialize_struct_asset(ctx, unsafe { &*asset })
    }

    fn deserialize(
        &self,
        _value: &mut Self::Deserialized,
        mut ctx: SerializerCtx<TransSerializerCtxState<'x>>,
        _path: &str,
        _serialized: &SerializedValue,
    ) {
        ctx.report_err(invalid_input("DirectSerializableStructAsset is for saving only"));
    }
}

//

#[derive(Default)]
pub struct DirectDeserializedStructAsset {
    pub handle: UntypedStructAssetHandle,
    pub key: FfiString,
}

pub struct DirectStructAssetLoadSerializer;

impl<'x> Serializer<TransSerializerCtxState<'x>> for DirectStructAssetLoadSerializer {
    type Deserialized = DirectDeserializedStructAsset;

    fn serializable_default(&self) -> Self::Deserialized {
        Default::default()
    }

    fn serialize(
        &self,
        value: &Self::Deserialized,
        mut ctx: SerializerCtx<TransSerializerCtxState<'x>>,
        _path: &str,
    ) -> SerializedValue {
        let Some(entry) = ctx.context_data::<DirectStructAssetLoadCtxKey>() else {
            ctx.report_err(missing_context_data::<DirectStructAssetLoadCtxKey>());
            return SerializedValue::Null;
        };

        let key = entry
            .assets
            .lock()
            .unwrap()
            .get_registration(&value.handle)
            .map(FfiString::from);

        if key.is_none() {
            ctx.report_err(invalid_input("StructAssetHandle is not registered"));
        }

        SerializedValue::Primitive(SerializedPrimitive::String(key.unwrap_or_default()))
    }

    fn deserialize(
        &self,
        value: &mut Self::Deserialized,
        mut ctx: SerializerCtx<TransSerializerCtxState<'x>>,
        _path: &str,
        serialized: &SerializedValue,
    ) {
        *value = Default::default();

        let Some(entry) = ctx.context_data::<DirectStructAssetLoadCtxKey>() else {
            ctx.report_err(missing_context_data::<DirectStructAssetLoadCtxKey>());
            return;
        };

        let Some(asset) = load_struct_asset(ctx.as_mut(), serialized) else {
            return;
        };

        let key: FfiString = entry.asset_key.into();
        let mut assets = entry.assets.lock().unwrap();
        let handle = match assets.get_registered(&key) {
            Some(handle) if assets.get_any(&handle).is_some() => {
                _ = assets.replace_any(&handle, asset);
                handle
            }
            _ => assets.insert_any_and_register(asset, key.clone()),
        };

        *value = DirectDeserializedStructAsset { handle, key };
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use aphyn_asset_storage::{StructAssetHandle, StructAssetsStorage};
    use aphyn_ecs::{TypesRegistryAccessFfi, TypesRegistryCache};
    use aphyn_serialization::*;

    use crate::{
        DirectDeserializedStructAsset, DirectSerializableStructAsset, DirectStructAssetLoadCtx, DirectStructAssetLoadCtxKey,
        StructAssetHandleCtx, StructAssetHandleCtxKey, StructAssetHandleSerializer, register_asset_loading_serializers,
    };

    #[derive(Clone, Default, Serializable)]
    struct Stats {
        hp: f32,
        next: StructAssetHandle<Stats>,
    }

    #[derive(Clone, Default, Serializable)]
    struct Other {
        stats: StructAssetHandle<Other>,
    }

    fn registry(types: &TypesRegistryCache) -> TransSerializerRegistry {
        let mut registry = TransSerializerRegistryBuilder::new();
        register_asset_loading_serializers(types, &mut registry);
        registry.register(types, "f32", StandardSerializer::<f32>::default());
        registry.register(types, "test::Stats", StandardSerializer::<Stats>::default());
        registry.register(types, "test::Other", StandardSerializer::<Other>::default());
        registry.register(
            types,
            "aphyn::StructAssetHandle<test::Stats>",
            StructAssetHandleSerializer::<Stats>::new(),
        );
        registry.register(
            types,
            "aphyn::StructAssetHandle<test::Other>",
            StructAssetHandleSerializer::<Other>::new(),
        );
        registry.build()
    }

    fn with_ctx<'a, R>(
        registry: &'a TransSerializerRegistry,
        types: &'a TypesRegistryCache,
        context: &'a ContextData<'a>,
        f: impl FnOnce(&mut SerializerCtx<'_, TransSerializerCtxState<'a>>) -> R,
    ) -> (R, Vec<String>) {
        let mut errors = Vec::new();
        let mut err_handler = |err| errors.push(format!("{err}"));
        let mut ctx = registry.to_ctx_state(context, types).into_ctx(&mut err_handler);
        let result = f(&mut ctx);
        drop(ctx);
        (result, errors)
    }

    #[test]
    fn struct_asset_saves_and_loads_back_with_its_references() {
        let types = TypesRegistryCache::new(TypesRegistryAccessFfi::new());
        let registry = registry(&types);

        let mut storage = StructAssetsStorage::new();
        let b = storage.insert(
            Stats {
                hp: 2.0,
                next: StructAssetHandle::EMPTY,
            },
            &types,
        );
        storage.register("stats/b.asset".into(), b);
        let a = storage.insert(Stats { hp: 1.0, next: b }, &types);
        storage.register("stats/a.asset".into(), a);

        let entry = StructAssetHandleCtx::Registered(&storage);
        let context = ContextData::new().with::<StructAssetHandleCtxKey>(&entry);
        let (saved, errors) = with_ctx(&registry, &types, &context, |ctx| {
            ctx.serialize(&DirectSerializableStructAsset::Key("stats/a.asset".into()), "")
        });
        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(
            saved.to_json(),
            serde_json::json!({ "struct_type": "test::Stats", "data": { "hp": 1.0, "next": "stats/b.asset" } })
        );

        storage.remove(&a);
        let (loaded, errors) = {
            let storage = Mutex::new(&mut storage);
            let handle_entry = StructAssetHandleCtx::RegisteredLocked(&storage);
            let direct_entry = DirectStructAssetLoadCtx {
                assets: &storage,
                asset_key: "stats/a.asset",
            };
            let context = ContextData::new()
                .with::<StructAssetHandleCtxKey>(&handle_entry)
                .with::<DirectStructAssetLoadCtxKey>(&direct_entry);
            with_ctx(&registry, &types, &context, |ctx| {
                ctx.deserialize_default::<DirectDeserializedStructAsset>("", &saved)
            })
        };
        assert!(errors.is_empty(), "{errors:?}");

        assert_eq!(storage.get_registered("stats/a.asset"), Some(loaded.handle));
        let loaded = storage.get(&loaded.handle.cast::<Stats>(), types.type_id_of()).unwrap();
        assert_eq!(loaded.hp, 1.0);
        assert_eq!(loaded.next, b);
    }

    #[test]
    fn struct_asset_handle_of_another_type_does_not_resolve() {
        let types = TypesRegistryCache::new(TypesRegistryAccessFfi::new());
        let registry = registry(&types);

        let mut storage = StructAssetsStorage::new();
        let stats = storage.insert(Stats::default(), &types);
        storage.register("stats/a.asset".into(), stats);

        let entry = StructAssetHandleCtx::Registered(&storage);
        let context = ContextData::new().with::<StructAssetHandleCtxKey>(&entry);
        let serialized = SerializedValue::from_json(&serde_json::json!({ "stats": "stats/a.asset" }));
        let (other, errors) = with_ctx(&registry, &types, &context, |ctx| {
            ctx.deserialize_default::<Other>("", &serialized)
        });

        assert_eq!(other.stats, StructAssetHandle::EMPTY);
        assert_eq!(errors.len(), 1, "{errors:?}");
    }
}
