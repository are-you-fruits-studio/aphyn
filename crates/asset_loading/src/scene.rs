use std::collections::HashMap;

use aphyn_asset_storage::{AssetHandle, AssetStorageResource};
use aphyn_ecs::*;
use aphyn_prefab::{Scene, SerializedResources, deserialize_resource, find_resource_type_info};
use aphyn_project_settings::ProjectSettingsResource;
use aphyn_serialization::*;
use aphyn_serialization_ecs::SerializersResource;

use crate::{
    EntityIdCtx, EntityIdDecoder, EntityIdEncoder, deserialize_entities_no_deps, instantiate_serialized_entities,
    save_load_with_asset_serializers_from_world,
};

pub struct SceneLoader;
impl SceneLoader {
    pub fn load_from_serialized(
        &mut self,
        mut ctx: SerializerCtx<TransSerializerCtxState>,
        value: &SerializedValue,
    ) -> Option<Scene> {
        let mut ctx = ctx.as_mut().map_state(|_| PureSerializerCtxState);
        let entities = deserialize_entities_no_deps(ctx.as_mut(), value);

        let mut resources = SerializedResources::default();
        ctx.deserialize_map_fields("", value).with_field("resources", &mut resources);

        Some(Scene { entities, resources })
    }
}

pub fn serialize_scene_no_deps(mut ctx: SerializerCtx<PureSerializerCtxState>, scene: &Scene) -> SerializedValue {
    let entities = ctx.serialize(&scene.entities, "");
    let resources = ctx.serialize(&scene.resources, "");

    ctx.serialize_map("")
        .with_field("entities", &entities)
        .with_field("resources", &resources)
        .finish_as_map(true)
}

//

pub fn spawn_bootstrap_scene_system(mut world: WorldDataMut) {
    let (res, _, _) = world.as_tuple_mut();

    let Some(key) = res
        .get::<ProjectSettingsResource>()
        .and_then(|s| s.0.bootstrap_scene.as_ref().map(|k| k.to_string()))
    else {
        return;
    };

    let Some(scene) = res
        .get::<AssetStorageResource<Scene>>()
        .and_then(|s| s.get_registered(&key))
        .cloned()
    else {
        println!("bootstrap scene {key:?} is not loaded");
        return;
    };

    spawn_scene(world, scene);
}

fn spawn_scene(mut world: WorldDataMut, scene: AssetHandle<Scene>) {
    let imm = world.immutable_resources();
    let (res, ent, _) = world.as_tuple_mut();

    let Some(scene) = res
        .as_ref()
        .get::<AssetStorageResource<Scene>>()
        .and_then(|s| s.get(&scene))
        .cloned()
    else {
        return;
    };

    let id_to_ent = instantiate_serialized_entities(res.as_ref(), imm, ent, &scene.entities);
    deserialize_resources_into_world(res, imm, &scene.resources, &id_to_ent);
}

// resources are taken out first so the written ones stay apart from the asset storages the context borrows
pub fn deserialize_resources_into_world(
    mut res: ResourcesHolderMut,
    imm: ImmutableResourcesHolderRef,
    resources: &SerializedResources,
    id_to_ent: &HashMap<u64, EntityId>,
) {
    let Some(ids) = imm.get::<SerializersResource>().map(|serializers| {
        resources
            .0
            .iter()
            .map(|(name, value)| (name.clone(), value, serializers.type_id_of_name(name.as_str())))
            .collect::<Vec<_>>()
    }) else {
        return;
    };

    let mut taken = Vec::new();
    for (name, value, id) in ids {
        let Some(id) = id else {
            println!("failed to deserialize resource {name}: no serializer");
            continue;
        };

        let existing = find_resource_type_info(res.as_ref(), id).and_then(|info| res.remove_any(info));
        taken.push((name, value, id, existing));
    }

    let entity_ids = EntityIdCtx::new(EntityIdDecoder::Restricted(id_to_ent), EntityIdEncoder::Empty);

    let deserialized = save_load_with_asset_serializers_from_world(res.as_ref(), imm, entity_ids, |state| {
        let mut err_handler = |err| println!("[{}:{}] {err}", file!(), line!());
        let mut ctx = state.into_ctx(&mut err_handler);

        taken
            .into_iter()
            .map(|(name, value, id, existing)| (name, deserialize_resource(existing, id, ctx.as_mut(), "", value)))
            .collect::<Vec<_>>()
    });

    let Some(deserialized) = deserialized else {
        println!("failed to deserialize scene resources: asset storages are missing");
        return;
    };

    for (name, resource) in deserialized {
        match resource {
            Some(resource) => _ = res.insert_any(resource),
            None => println!("failed to deserialize resource {name}"),
        }
    }
}
