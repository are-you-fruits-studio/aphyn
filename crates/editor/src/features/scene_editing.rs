use std::ffi::OsString;

use crate::{
    PROJECT_ASSETS_SUBPATH, SYSTEM_GROUP,
    features::{
        asset_serialization::get_asset_type,
        inspector_window::{
            data::{InspectedEntityResource, OpenedEntitiesAssetResource},
            systems::{open_entities_asset, open_entities_asset_system, update_hierarchy_window_system},
            utils::reflection::{EditorValue, entity_ids_of},
        },
        project_reload::ProjectReloadResource,
        world_preload::{SimulatedWorld, SimulatedWorldResource, preload_assets_into_simulated_world_system},
    },
    *,
};

pub fn register_feature(ctx: FeatureInitCtx) {
    let FeatureInitCtx {
        mut data, mut behavior, ..
    } = ctx;
    data.resources_mut().insert(SelectedSceneResource::default());

    let mut update = behavior.get_mut(Schedule::Update);

    update
        .group(SYSTEM_GROUP)
        .insert_child_system(open_bootstrap_scene_on_startup_system)
        .insert_child_system(track_selected_scene_system);

    update
        .order_system(preload_assets_into_simulated_world_system)
        .before_system(open_bootstrap_scene_on_startup_system)
        .before_system(update_hierarchy_window_system);
    update
        .order_system(open_bootstrap_scene_on_startup_system)
        .before_system(track_selected_scene_system);
    update
        .order_system(open_entities_asset_system)
        .before_system(track_selected_scene_system);
}

// the scene play mode spawns: the last opened one
#[derive(Resource, Default)]
pub struct SelectedSceneResource {
    pub asset_key: String,
    is_bootstrap_opened: bool,
}

// editor-side state of scenes in the edit world; it lives in the world so it is dropped before the world's library
#[derive(Default)]
pub struct SceneEditState {
    // resources the opened scene wrote into the edit world and what to restore when another asset opens
    replaced_resources: Vec<(AnyTypeId, ReplacedResource)>,
    pub inspected: Option<InspectedSceneResources>,
    // bumped whenever the inspected resources change, so the inspector knows to redraw
    pub revision: u64,
}

enum ReplacedResource {
    Added,
    Replaced(AnyBox),
    // existed but can't be cloned through reflection, so it keeps the scene's values
    Kept,
}

// reflected copies of the inspected scene's resources; the asset is rewritten from them after every edit
pub struct InspectedSceneResources {
    pub asset_key: String,
    pub is_opened: bool,
    pub resources: Vec<(AnyTypeId, FfiString, EditorValue)>,
}

fn track_selected_scene_system(opened_asset: Res<OpenedEntitiesAssetResource>, mut selected_scene: ResMut<SelectedSceneResource>) {
    if opened_asset.asset_type == Some(AssetType::Scene) && selected_scene.asset_key != opened_asset.asset_key {
        selected_scene.asset_key = opened_asset.asset_key.clone();
    }
}

fn open_bootstrap_scene_on_startup_system(
    open_project: Res<OpenProjectResource>,
    project_reload: Res<ProjectReloadResource>,
    mut simulated_world: ResMut<SimulatedWorldResource>,
    mut opened_asset: ResMut<OpenedEntitiesAssetResource>,
    mut inspected_entity: ResMut<InspectedEntityResource>,
    mut selected_scene: ResMut<SelectedSceneResource>,
) {
    return_if!(selected_scene.is_bootstrap_opened || !project_reload.is_initial_build_done());
    return_if!(simulated_world.is_playing());
    return_if_not!(Some(world) = &mut simulated_world.0);

    selected_scene.is_bootstrap_opened = true;
    return_if!(!opened_asset.asset_key.is_empty());

    let res = world.data.as_ref().resources();
    return_if_not!(
        Some(key) = res
            .get::<ProjectSettingsResource>()
            .and_then(|s| s.0.bootstrap_scene.as_ref().map(|k| k.to_string()))
    );

    if get_asset_type(res, &key) != Some(AssetType::Scene) {
        println!("bootstrap scene {key:?} is not a loaded scene");
        return;
    }

    let path = OsString::from(open_project.dir_path.to_string() + PROJECT_ASSETS_SUBPATH + &key);
    open_entities_asset(world, &mut opened_asset, &mut inspected_entity, &key, &path);
}

fn stored_scene<'r>(res: ResourcesHolderRef<'r>, key: &str) -> Option<&'r Scene> {
    let storage = res.get::<AssetStorageResource<Scene>>()?;
    storage.get(storage.get_registered(key)?)
}

fn stored_scene_mut<'r>(res: ResourcesHolderMut<'r>, key: &str) -> Option<&'r mut Scene> {
    let storage = res.into_get_mut::<AssetStorageResource<Scene>>()?;
    let handle = storage.get_registered(key)?.clone();
    storage.get_mut(&handle)
}

fn resource_id_of_name(res: ResourcesHolderRef, name: &str) -> Option<AnyTypeId> {
    res.get::<SerializersResource>()?.type_id_of_name(name)
}

fn resource_name_of_id(res: ResourcesHolderRef, id: AnyTypeId) -> Option<FfiString> {
    res.get::<SerializersResource>()?.name_of(id).map(FfiString::from)
}

fn track_replaced_resource(world: &mut SimulatedWorld, id: AnyTypeId) {
    return_if!(world.scene.replaced_resources.iter().any(|(tracked, _)| *tracked == id));

    let res = world.data.as_ref().resources();
    let previous = match find_resource_type_info(res, id).and_then(|info| res.get_any(info)) {
        None => ReplacedResource::Added,
        Some(value) => match res.get::<ReflectionRegistryResource>().and_then(|r| reflect_clone(r, value)) {
            Some(value) => ReplacedResource::Replaced(value),
            None => ReplacedResource::Kept,
        },
    };

    world.scene.replaced_resources.push((id, previous));
}

fn restore_replaced_resource(world: &mut SimulatedWorld, id: AnyTypeId) {
    return_if_not!(Some(idx) = world.scene.replaced_resources.iter().position(|(tracked, _)| *tracked == id));

    let (_, previous) = world.scene.replaced_resources.remove(idx);
    let mut data = world.data.as_mut();
    let mut res = data.resources_mut();

    match previous {
        ReplacedResource::Replaced(previous) => _ = res.insert_any(previous),
        ReplacedResource::Added => {
            if let Some(info) = find_resource_type_info(res.as_ref(), id) {
                res.remove_any(info);
            }
        }
        ReplacedResource::Kept => {}
    }
}

pub fn restore_edit_world_resources(world: &mut SimulatedWorld) {
    let ids = world.scene.replaced_resources.iter().map(|(id, _)| *id).collect::<Vec<_>>();
    for id in ids {
        restore_replaced_resource(world, id);
    }
}

// the stored resources are re-recorded so their entity references match the ids the entities are recorded with
pub fn open_scene_in_edit_world(world: &mut SimulatedWorld, key: &str) {
    return_if_not!(Some(scene) = stored_scene(world.data.as_ref().resources(), key).cloned());

    let id_to_ent = {
        let (res, ent, _) = world.data.as_mut().into_tuple_mut();
        instantiate_serialized_entities(res.as_ref(), ent, &scene.entities)
    };

    for name in scene.resources.0.keys() {
        if let Some(id) = resource_id_of_name(world.data.as_ref().resources(), name.as_str()) {
            track_replaced_resource(world, id);
        }
    }

    deserialize_resources_into_world(world.data.as_mut().resources_mut(), &scene.resources, &id_to_ent);

    let names = scene.resources.0.keys().cloned().collect::<Vec<_>>();
    let recorded = record_world_resources(world, &names);
    // entries the world couldn't apply (e.g. types of a scripts lib that failed to load) are kept as they are
    if let Some(stored) = stored_scene_mut(world.data.as_mut().resources_mut(), key) {
        for (name, value) in recorded.0 {
            stored.resources.0.insert(name, value);
        }
    }

    world.scene.inspected = None;
}

fn record_world_resources(world: &SimulatedWorld, names: &[FfiString]) -> SerializedResources {
    let res = world.data.as_ref().resources();
    let ent = world.data.as_ref().entities();
    let entity_ids = EntityIdCtx::new(EntityIdDecoder::Empty, EntityIdEncoder::World(ent));

    save_load_with_asset_serializers_from_world(res, entity_ids, |state| {
        let mut err_handler = |err| println!("[{}:{}] {err}", file!(), line!());
        let mut ctx = state.into_ctx(&mut err_handler);
        let mut recorded = SerializedResources::default();

        for name in names {
            let value = resource_id_of_name(res, name.as_str())
                .and_then(|id| find_resource_type_info(res, id))
                .and_then(|info| res.get_any(info))
                .and_then(|value| serialize_resource(value, ctx.as_mut()));

            if let Some((name, value)) = value {
                recorded.0.insert(name, value);
            }
        }

        recorded
    })
    .unwrap_or_default()
}

fn with_scene_entity_ids<R>(world: &SimulatedWorld, is_opened: bool, f: impl FnOnce(TransSerializerCtxState) -> R) -> Option<R> {
    let res = world.data.as_ref().resources();
    let ent = world.data.as_ref().entities();

    // todo: entity references of a scene that isn't opened can't be resolved, so editing its resources drops them
    let (decoder, encoder) = match is_opened {
        true => (EntityIdDecoder::World(ent), EntityIdEncoder::World(ent)),
        false => (EntityIdDecoder::Empty, EntityIdEncoder::Empty),
    };

    save_load_with_asset_serializers_from_world(res, EntityIdCtx::new(decoder, encoder), f)
}

pub fn refresh_inspected_scene_resources(world: &mut SimulatedWorld, key: &str, opened_key: &str) {
    let is_opened = key == opened_key;

    if world
        .scene
        .inspected
        .as_ref()
        .is_some_and(|i| i.asset_key == key && i.is_opened == is_opened)
    {
        return;
    }

    let res = world.data.as_ref().resources();

    if get_asset_type(res, key) != Some(AssetType::Scene) {
        if world.scene.inspected.take().is_some() {
            world.scene.revision += 1;
        }
        return;
    }

    let resources = stored_scene(res, key)
        .map(|scene| scene.resources.clone())
        .unwrap_or_default();

    let copies = with_scene_entity_ids(world, is_opened, |state| {
        let mut err_handler = |err| println!("[{}:{}] {err}", file!(), line!());
        let mut ctx = state.into_ctx(&mut err_handler);

        resources
            .0
            .iter()
            .filter_map(|(name, value)| {
                let Some(id) = resource_id_of_name(res, name.as_str()) else {
                    println!("scene resource {name} has no serializer");
                    return None;
                };
                let copy = deserialize_resource(None, id, ctx.as_mut(), "", value)?;
                Some((id, name.clone(), EditorValue(copy)))
            })
            .collect::<Vec<_>>()
    })
    .unwrap_or_default();

    world.scene.inspected = Some(InspectedSceneResources {
        asset_key: key.to_string(),
        is_opened,
        resources: copies,
    });
    world.scene.revision += 1;
}

pub fn write_inspected_scene_resource(world: &mut SimulatedWorld, id: AnyTypeId) -> bool {
    let Some(inspected) = &world.scene.inspected else {
        return false;
    };
    let Some((_, _, copy)) = inspected.resources.iter().find(|(r, ..)| *r == id) else {
        return false;
    };

    let key = inspected.asset_key.clone();
    let is_opened = inspected.is_opened;

    let serialized = with_scene_entity_ids(world, is_opened, |state| {
        let mut err_handler = |err| println!("[{}:{}] {err}", file!(), line!());
        serialize_resource(copy.0.as_any_ref(), state.into_ctx(&mut err_handler))
    })
    .flatten();
    let Some((name, value)) = serialized else {
        return false;
    };

    {
        let mut data = world.data.as_mut();
        let Some(stored) = stored_scene_mut(data.resources_mut(), &key) else {
            return false;
        };
        stored.resources.0.insert(name.clone(), value.clone());
    }

    if is_opened {
        apply_resource_to_edit_world(world, id, name, value);
    }

    world.scene.revision += 1;
    true
}

fn apply_resource_to_edit_world(world: &mut SimulatedWorld, id: AnyTypeId, name: FfiString, value: SerializedValue) {
    track_replaced_resource(world, id);

    let (id_to_ent, _) = entity_ids_of(world.data.as_ref().entities());
    let single = SerializedResources([(name, value)].into_iter().collect());

    deserialize_resources_into_world(world.data.as_mut().resources_mut(), &single, &id_to_ent);
}

pub fn add_inspected_scene_resource(world: &mut SimulatedWorld, id: AnyTypeId) -> bool {
    let Some(inspected) = &world.scene.inspected else {
        return false;
    };
    if inspected.resources.iter().any(|(r, ..)| *r == id) {
        return false;
    }

    let res = world.data.as_ref().resources();
    let Some(name) = resource_name_of_id(res, id) else {
        return false;
    };
    let Some(registry) = res.get::<ReflectionRegistryResource>() else {
        return false;
    };
    let Some(value) = reflect_default(registry, id) else {
        return false;
    };

    world
        .scene
        .inspected
        .as_mut()
        .unwrap()
        .resources
        .push((id, name, EditorValue(value)));

    write_inspected_scene_resource(world, id)
}

pub fn remove_inspected_scene_resource(world: &mut SimulatedWorld, id: AnyTypeId) -> bool {
    let Some(inspected) = &mut world.scene.inspected else {
        return false;
    };
    let Some(idx) = inspected.resources.iter().position(|(r, ..)| *r == id) else {
        return false;
    };

    let (_, name, _) = inspected.resources.remove(idx);
    let key = inspected.asset_key.clone();
    let is_opened = inspected.is_opened;

    if let Some(stored) = stored_scene_mut(world.data.as_mut().resources_mut(), &key) {
        stored.resources.0.remove_shift(&name);
    }

    if is_opened {
        restore_replaced_resource(world, id);
    }

    world.scene.revision += 1;
    true
}
