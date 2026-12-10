use std::{path::Path, sync::Mutex};

use aphyn_animation::{AnimationClip, AnimationClipAssetMetadata};
use aphyn_asset_storage::{AssetStorageResource, StructAssetsStorage};
use aphyn_audio::{AudioClip, AudioStateResource};
use aphyn_ecs::{ImmutableResourcesHolderRef, ResourcesHolderMut, TypesRegistryCache};
use aphyn_prefab::{MultiPrefab, Prefab, Scene};
use aphyn_render::{
    ComputeShader, ComputeShaderAssetMetadata, Material, MaterialTemplate, MeshBatchingMode, MeshBatchingResource,
    RenderApiResource, Shader, ShaderAssetMetadata, StandardCubemap, StandardCubemapAssetMetadata, StandardMesh, StandardTexture,
    StandardTextureArray, StandardTextureArrayAssetMetadata, StandardTextureAssetMetadata,
};
use aphyn_serialization::*;
use aphyn_serialization_ecs::SerializersResource;
use aphyn_ui::{Font, FontAssetMetadata};

use crate::{
    AssetHandleCtx, AssetHandleCtxKey, AudioClipLoader, ComputeShaderLoader, CubemapLoader, EntityIdCtx, EntityIdCtxKey, FontLoader,
    MaterialLoader, MeshLoader, MultiPrefabLoader, PrefabLoader, SceneLoader, ShaderLoader, StructAssetHandleCtx,
    StructAssetHandleCtxKey, TextureArrayLoader, TextureLoader, asset_loader, deserialize_material,
};

pub fn load_asset_transitively_from_world<R>(
    res: ResourcesHolderMut,
    imm: ImmutableResourcesHolderRef,
    assets_dir_path: impl AsRef<Path>,
    entity_ids: EntityIdCtx,
    f: impl FnOnce(TransSerializerCtxState) -> R,
) -> Option<R> {
    let material_loader = MaterialLoader::from_world(&res);

    Some(unsafe {
        load_asset_transitively::<R>(
            &*res.get_ptr::<RenderApiResource>()?,
            material_loader,
            crate::mesh::batching_mode(res.get::<MeshBatchingResource>()),
            &mut *res.get_ptr::<AudioStateResource>()?,
            imm.get::<SerializersResource>()?,
            res.types(),
            &mut *res.get_ptr::<AssetStorageResource<Prefab>>()?,
            &mut *res.get_ptr::<AssetStorageResource<MultiPrefab>>()?,
            &mut *res.get_ptr::<AssetStorageResource<Scene>>()?,
            &mut *res.get_ptr::<AssetStorageResource<StandardTexture>>()?,
            &mut *res.get_ptr::<AssetStorageResource<StandardTextureArray>>()?,
            &mut *res.get_ptr::<AssetStorageResource<StandardCubemap>>()?,
            &mut *res.get_ptr::<AssetStorageResource<Material>>()?,
            &mut *res.get_ptr::<AssetStorageResource<StandardMesh>>()?,
            &mut *res.get_ptr::<AssetStorageResource<AudioClip>>()?,
            &mut *res.get_ptr::<AssetStorageResource<Shader>>()?,
            &mut *res.get_ptr::<AssetStorageResource<ComputeShader>>()?,
            &mut *res.get_ptr::<AssetStorageResource<MaterialTemplate>>()?,
            &mut *res.get_ptr::<AssetStorageResource<AnimationClip>>()?,
            &mut *res.get_ptr::<StructAssetsStorage>()?,
            // optional: worlds without the ui module have no fonts
            res.get_ptr::<AssetStorageResource<Font>>().map(|fonts| &mut *fonts),
            assets_dir_path,
            entity_ids,
            f,
        )
    })
}

pub fn load_asset_transitively<R>(
    render_api: &RenderApiResource,
    material_loader: MaterialLoader,
    mesh_mode: MeshBatchingMode,
    audio_state: &mut AudioStateResource,
    serializers: &TransSerializerRegistry,
    local_types: &TypesRegistryCache,
    prefabs: &mut AssetStorageResource<Prefab>,
    multi_prefabs: &mut AssetStorageResource<MultiPrefab>,
    scenes: &mut AssetStorageResource<Scene>,
    textures: &mut AssetStorageResource<StandardTexture>,
    texture_arrays: &mut AssetStorageResource<StandardTextureArray>,
    cubemaps: &mut AssetStorageResource<StandardCubemap>,
    materials: &mut AssetStorageResource<Material>,
    meshes: &mut AssetStorageResource<StandardMesh>,
    audio_clips: &mut AssetStorageResource<AudioClip>,
    shaders: &mut AssetStorageResource<Shader>,
    compute_shaders: &mut AssetStorageResource<ComputeShader>,
    templates: &mut AssetStorageResource<MaterialTemplate>,
    animation_clips: &mut AssetStorageResource<AnimationClip>,
    structs: &mut StructAssetsStorage,
    fonts: Option<&mut AssetStorageResource<Font>>,
    assets_dir_path: impl AsRef<Path>,
    entity_ids: EntityIdCtx,
    f: impl FnOnce(TransSerializerCtxState) -> R,
) -> R {
    let assets_dir_path = assets_dir_path.as_ref();

    let audio_state = Mutex::new(audio_state);
    let prefabs = Mutex::new(&mut *prefabs);
    let multi_prefabs = Mutex::new(&mut *multi_prefabs);
    let scenes = Mutex::new(&mut *scenes);
    let textures = Mutex::new(&mut *textures);
    let texture_arrays = Mutex::new(&mut *texture_arrays);
    let cubemaps = Mutex::new(&mut *cubemaps);
    let materials = Mutex::new(&mut *materials);
    let meshes = Mutex::new(&mut *meshes);
    let audio_clips = Mutex::new(&mut *audio_clips);
    let shaders = Mutex::new(&mut *shaders);
    let compute_shaders = Mutex::new(&mut *compute_shaders);
    let templates = Mutex::new(&mut *templates);
    let animation_clips = Mutex::new(&mut *animation_clips);
    let structs = Mutex::new(&mut *structs);
    let fonts = fonts.map(Mutex::new);

    let texture_loader = asset_loader(|mut ctx, value, assets_dir_path| {
        // todo: use real path?
        TextureLoader { render_api }.load_from_deserialized(
            ctx.deserialize_default::<StandardTextureAssetMetadata>("", value),
            assets_dir_path,
        )
    });
    let texture_array_loader = asset_loader(|mut ctx, value, assets_dir_path| {
        TextureArrayLoader { render_api }.load_from_deserialized(
            ctx.deserialize_default::<StandardTextureArrayAssetMetadata>("", value),
            assets_dir_path,
        )
    });
    let cubemap_loader = asset_loader(|mut ctx, value, assets_dir_path| {
        CubemapLoader { render_api }.load_from_deserialized(
            ctx.deserialize_default::<StandardCubemapAssetMetadata>("", value),
            assets_dir_path,
        )
    });
    let material_loader = asset_loader(|ctx, value, _assets_dir_path| {
        // todo: use real path?
        let material = deserialize_material(ctx, value, &templates);
        Some(material_loader.bind(material, &templates.lock().unwrap(), &shaders.lock().unwrap()))
    });
    let mesh_loader = asset_loader(|mut ctx, value, assets_dir_path| {
        // todo: use real path?
        MeshLoader {
            render_api,
            mode: mesh_mode,
        }
        .load_from_deserialized(ctx.deserialize_default("", value), assets_dir_path)
    });
    let audio_clip_loader = asset_loader(|mut ctx, value, assets_dir_path| {
        // todo: use real path?
        AudioClipLoader {
            audio_state: &mut *audio_state.lock().unwrap(),
        }
        .load_from_deserialized(ctx.deserialize_default("", value), assets_dir_path)
    });
    let shader_loader = asset_loader(|mut ctx, value, assets_dir_path| {
        ShaderLoader { render_api }
            .load_from_deserialized(ctx.deserialize_default::<ShaderAssetMetadata>("", value), assets_dir_path)
    });
    let compute_shader_loader = asset_loader(|mut ctx, value, assets_dir_path| {
        ComputeShaderLoader { render_api }.load_from_deserialized(
            ctx.deserialize_default::<ComputeShaderAssetMetadata>("", value),
            assets_dir_path,
        )
    });
    let template_loader =
        asset_loader(|mut ctx, value, _assets_dir_path| Some(ctx.deserialize_default::<MaterialTemplate>("", value)));
    let animation_clip_loader = asset_loader(|mut ctx, value, _assets_dir_path| {
        let meta = ctx.deserialize_default::<AnimationClipAssetMetadata>("", value);
        Some(AnimationClip::from_meta(&mut ctx, &meta))
    });
    let font_loader = asset_loader(|mut ctx, value, assets_dir_path| {
        FontLoader { render_api }.load_from_deserialized(
            ctx.deserialize_default::<FontAssetMetadata>("", value),
            &mut textures.lock().unwrap(),
            assets_dir_path,
        )
    });
    let prefab_loader = asset_loader(|ctx, value, _assets_dir_path| PrefabLoader.load_from_serialized(ctx, value));
    let multi_prefab_loader = asset_loader(|ctx, value, _assets_dir_path| MultiPrefabLoader.load_from_serialized(ctx, value));
    let scene_loader = asset_loader(|ctx, value, _assets_dir_path| SceneLoader.load_from_serialized(ctx, value));

    let entries = (
        AssetHandleCtx::LoadTransitively {
            assets: &textures,
            assets_dir_path,
            loader: &texture_loader,
        },
        AssetHandleCtx::LoadTransitively {
            assets: &materials,
            assets_dir_path,
            loader: &material_loader,
        },
        AssetHandleCtx::LoadTransitively {
            assets: &meshes,
            assets_dir_path,
            loader: &mesh_loader,
        },
        AssetHandleCtx::LoadTransitively {
            assets: &audio_clips,
            assets_dir_path,
            loader: &audio_clip_loader,
        },
        AssetHandleCtx::LoadTransitively {
            assets: &shaders,
            assets_dir_path,
            loader: &shader_loader,
        },
        AssetHandleCtx::LoadTransitively {
            assets: &compute_shaders,
            assets_dir_path,
            loader: &compute_shader_loader,
        },
        AssetHandleCtx::LoadTransitively {
            assets: &templates,
            assets_dir_path,
            loader: &template_loader,
        },
        AssetHandleCtx::LoadTransitively {
            assets: &prefabs,
            assets_dir_path,
            loader: &prefab_loader,
        },
        AssetHandleCtx::LoadTransitively {
            assets: &multi_prefabs,
            assets_dir_path,
            loader: &multi_prefab_loader,
        },
        AssetHandleCtx::LoadTransitively {
            assets: &animation_clips,
            assets_dir_path,
            loader: &animation_clip_loader,
        },
    );

    let scene_entry = AssetHandleCtx::LoadTransitively {
        assets: &scenes,
        assets_dir_path,
        loader: &scene_loader,
    };
    let texture_array_entry = AssetHandleCtx::LoadTransitively {
        assets: &texture_arrays,
        assets_dir_path,
        loader: &texture_array_loader,
    };
    let cubemap_entry = AssetHandleCtx::LoadTransitively {
        assets: &cubemaps,
        assets_dir_path,
        loader: &cubemap_loader,
    };

    let struct_entry = StructAssetHandleCtx::LoadTransitively {
        assets: &structs,
        assets_dir_path,
    };

    let context = ContextData::new()
        .with::<StructAssetHandleCtxKey>(&struct_entry)
        .with::<EntityIdCtxKey>(&entity_ids)
        .with::<AssetHandleCtxKey<StandardTexture>>(&entries.0)
        .with::<AssetHandleCtxKey<Material>>(&entries.1)
        .with::<AssetHandleCtxKey<StandardMesh>>(&entries.2)
        .with::<AssetHandleCtxKey<AudioClip>>(&entries.3)
        .with::<AssetHandleCtxKey<Shader>>(&entries.4)
        .with::<AssetHandleCtxKey<ComputeShader>>(&entries.5)
        .with::<AssetHandleCtxKey<MaterialTemplate>>(&entries.6)
        .with::<AssetHandleCtxKey<Prefab>>(&entries.7)
        .with::<AssetHandleCtxKey<MultiPrefab>>(&entries.8)
        .with::<AssetHandleCtxKey<AnimationClip>>(&entries.9)
        .with::<AssetHandleCtxKey<Scene>>(&scene_entry)
        .with::<AssetHandleCtxKey<StandardTextureArray>>(&texture_array_entry)
        .with::<AssetHandleCtxKey<StandardCubemap>>(&cubemap_entry);

    let font_entry = fonts.as_ref().map(|fonts| AssetHandleCtx::LoadTransitively {
        assets: fonts,
        assets_dir_path,
        loader: &font_loader,
    });
    let mut context = context;
    if let Some(font_entry) = &font_entry {
        context.insert::<AssetHandleCtxKey<Font>>(font_entry);
    }

    f(serializers.to_ctx_state(&context, local_types))
}
