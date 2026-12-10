use aphyn_animation::AnimationClip;
use aphyn_asset_storage::{AssetStorageResource, StructAssetsStorage};
use aphyn_audio::AudioClip;
use aphyn_ecs::{ImmutableResourcesHolderRef, ResourcesHolderRef, TypesRegistryCache};
use aphyn_prefab::{MultiPrefab, Prefab, Scene};
use aphyn_render::{
    ComputeShader, Material, MaterialTemplate, Shader, StandardCubemap, StandardMesh, StandardTexture, StandardTextureArray,
};
use aphyn_serialization::*;
use aphyn_serialization_ecs::SerializersResource;
use aphyn_ui::Font;

use crate::{AssetHandleCtx, AssetHandleCtxKey, EntityIdCtx, EntityIdCtxKey, StructAssetHandleCtx, StructAssetHandleCtxKey};

pub fn save_load_with_asset_serializers_from_world<R>(
    res: ResourcesHolderRef,
    imm: ImmutableResourcesHolderRef,
    entity_ids: EntityIdCtx,
    f: impl FnOnce(TransSerializerCtxState) -> R,
) -> Option<R> {
    Some(save_load_with_asset_serializers::<R>(
        imm.get::<SerializersResource>()?,
        res.types(),
        &*res.get::<AssetStorageResource<Prefab>>()?,
        &*res.get::<AssetStorageResource<MultiPrefab>>()?,
        &*res.get::<AssetStorageResource<Scene>>()?,
        &*res.get::<AssetStorageResource<StandardTexture>>()?,
        &*res.get::<AssetStorageResource<StandardTextureArray>>()?,
        &*res.get::<AssetStorageResource<StandardCubemap>>()?,
        &*res.get::<AssetStorageResource<Material>>()?,
        &*res.get::<AssetStorageResource<MaterialTemplate>>()?,
        &*res.get::<AssetStorageResource<StandardMesh>>()?,
        &*res.get::<AssetStorageResource<AudioClip>>()?,
        &*res.get::<AssetStorageResource<Shader>>()?,
        &*res.get::<AssetStorageResource<ComputeShader>>()?,
        res.get::<AssetStorageResource<Font>>(),
        res.get::<AssetStorageResource<AnimationClip>>(),
        &*res.get::<StructAssetsStorage>()?,
        entity_ids,
        f,
    ))
}

pub fn save_load_with_asset_serializers<R>(
    serializers: &TransSerializerRegistry,
    local_types: &TypesRegistryCache,
    prefabs: &AssetStorageResource<Prefab>,
    multi_prefabs: &AssetStorageResource<MultiPrefab>,
    scenes: &AssetStorageResource<Scene>,
    textures: &AssetStorageResource<StandardTexture>,
    texture_arrays: &AssetStorageResource<StandardTextureArray>,
    cubemaps: &AssetStorageResource<StandardCubemap>,
    materials: &AssetStorageResource<Material>,
    templates: &AssetStorageResource<MaterialTemplate>,
    meshes: &AssetStorageResource<StandardMesh>,
    audio_clips: &AssetStorageResource<AudioClip>,
    shaders: &AssetStorageResource<Shader>,
    compute_shaders: &AssetStorageResource<ComputeShader>,
    fonts: Option<&AssetStorageResource<Font>>,
    animation_clips: Option<&AssetStorageResource<AnimationClip>>,
    structs: &StructAssetsStorage,
    entity_ids: EntityIdCtx,
    f: impl FnOnce(TransSerializerCtxState) -> R,
) -> R {
    let entries = (
        AssetHandleCtx::Registered(prefabs),
        AssetHandleCtx::Registered(multi_prefabs),
        AssetHandleCtx::Registered(textures),
        AssetHandleCtx::Registered(materials),
        AssetHandleCtx::Registered(templates),
        AssetHandleCtx::Registered(meshes),
        AssetHandleCtx::Registered(audio_clips),
        AssetHandleCtx::Registered(shaders),
        AssetHandleCtx::Registered(compute_shaders),
        fonts.map(AssetHandleCtx::Registered),
        animation_clips.map(AssetHandleCtx::Registered),
    );

    let scene_entry = AssetHandleCtx::Registered(scenes);
    let texture_array_entry = AssetHandleCtx::Registered(texture_arrays);
    let cubemap_entry = AssetHandleCtx::Registered(cubemaps);

    let struct_entry = StructAssetHandleCtx::Registered(structs);

    let mut context = ContextData::new()
        .with::<StructAssetHandleCtxKey>(&struct_entry)
        .with::<EntityIdCtxKey>(&entity_ids)
        .with::<AssetHandleCtxKey<Prefab>>(&entries.0)
        .with::<AssetHandleCtxKey<MultiPrefab>>(&entries.1)
        .with::<AssetHandleCtxKey<StandardTexture>>(&entries.2)
        .with::<AssetHandleCtxKey<Material>>(&entries.3)
        .with::<AssetHandleCtxKey<MaterialTemplate>>(&entries.4)
        .with::<AssetHandleCtxKey<StandardMesh>>(&entries.5)
        .with::<AssetHandleCtxKey<AudioClip>>(&entries.6)
        .with::<AssetHandleCtxKey<Shader>>(&entries.7)
        .with::<AssetHandleCtxKey<ComputeShader>>(&entries.8)
        .with::<AssetHandleCtxKey<Scene>>(&scene_entry)
        .with::<AssetHandleCtxKey<StandardTextureArray>>(&texture_array_entry)
        .with::<AssetHandleCtxKey<StandardCubemap>>(&cubemap_entry);

    if let Some(fonts) = &entries.9 {
        context.insert::<AssetHandleCtxKey<Font>>(fonts);
    }
    if let Some(animation_clips) = &entries.10 {
        context.insert::<AssetHandleCtxKey<AnimationClip>>(animation_clips);
    }

    f(serializers.to_ctx_state(&context, local_types))
}
