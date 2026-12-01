use std::path::Path;

use aphyn_asset_storage::{AssetHandle, AssetStorageResource};
use aphyn_ecs::*;
use aphyn_prefab::MultiPrefab;
use aphyn_serialization::*;

use crate::{AssetLoader, deserialize_entities_no_deps, instantiate_serialized_entities, record_serialized_entities};

pub struct MultiPrefabHandleLoader<'a> {
    pub multi_prefabs: &'a mut AssetStorageResource<MultiPrefab>,
}

impl<'a> MultiPrefabHandleLoader<'a> {
    pub fn from_world(res: ResourcesHolderMut<'a>) -> Option<Self> {
        Some(Self {
            multi_prefabs: res.into_get_mut::<AssetStorageResource<MultiPrefab>>()?,
        })
    }
}
impl<'a, 's> AssetLoader<TransSerializerCtxState<'s>> for MultiPrefabHandleLoader<'a> {
    type Asset = MultiPrefab;
    type SelfWithAnotherLifetime<'r> = MultiPrefabHandleLoader<'r>;

    fn create_loader<'r>(res: ResourcesHolderMut<'r>) -> Option<Self::SelfWithAnotherLifetime<'r>> {
        Self::SelfWithAnotherLifetime::from_world(res)
    }

    fn get_related_asset_storage(&mut self) -> &mut AssetStorageResource<Self::Asset> {
        self.multi_prefabs
    }

    fn load_from_serialized(
        &mut self,
        ctx: SerializerCtx<TransSerializerCtxState>,
        value: &SerializedValue,
        _assets_dir_path: impl AsRef<Path>,
    ) -> Option<Self::Asset> {
        MultiPrefabLoader.load_from_serialized(ctx, value)
    }
}

//

pub struct MultiPrefabLoader;
impl MultiPrefabLoader {
    pub fn load_from_serialized(
        &mut self,
        mut ctx: SerializerCtx<TransSerializerCtxState>,
        value: &SerializedValue,
    ) -> Option<MultiPrefab> {
        let multi_prefab_entities = deserialize_entities_no_deps(ctx.as_mut().map_state(|_| PureSerializerCtxState), value);

        Some(MultiPrefab {
            entities: multi_prefab_entities,
        })
    }
}

//

// todo: accept an optional parameter to store the spawned entities in
pub fn instantiate_multi_prefab(
    res: ResourcesHolderRef,
    imm: ImmutableResourcesHolderRef,
    ent: EntitiesHolderMut,
    multi_prefab: AssetHandle<MultiPrefab>,
) {
    let Some(multi_prefab) = res
        .get::<AssetStorageResource<MultiPrefab>>()
        .and_then(|s| s.get(&multi_prefab))
    else {
        return;
    };

    instantiate_serialized_entities(res, imm, ent, &multi_prefab.entities);
}

pub fn record_into_multi_prefab(
    res: ResourcesHolderRef,
    imm: ImmutableResourcesHolderRef,
    ent: EntitiesHolderRef,
) -> Option<MultiPrefab> {
    let mut entities_ordered = ent.query::<EntityId>().iter().collect::<Vec<_>>();

    entities_ordered.sort_by_key(|e| e.version_index().index + 1);

    Some(MultiPrefab {
        entities: record_serialized_entities(res, imm, ent, &entities_ordered, true)?,
    })
}
