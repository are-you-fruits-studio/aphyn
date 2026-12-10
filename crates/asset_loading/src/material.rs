use std::sync::Mutex;

use aphyn_asset_storage::{AssetHandle, AssetStorageResource};
use aphyn_ecs::ResourcesHolderMut;
use aphyn_render::{Material, MaterialData, MaterialTemplate, RenderApiResource, Shader};
use aphyn_serialization::*;

pub struct MaterialHandleLoader<'a> {
    pub materials: &'a mut AssetStorageResource<Material>,
}

impl<'a> MaterialHandleLoader<'a> {
    pub fn from_world(res: ResourcesHolderMut<'a>) -> Option<Self> {
        Some(unsafe {
            Self {
                materials: &mut *res.get_ptr::<AssetStorageResource<Material>>()?,
            }
        })
    }
}

//

#[derive(Clone, Copy, Default)]
pub struct MaterialLoader<'a> {
    pub render_api: Option<&'a RenderApiResource>,
}

impl<'a> MaterialLoader<'a> {
    pub fn from_world(res: &ResourcesHolderMut<'a>) -> Self {
        Self {
            render_api: res.get_ptr::<RenderApiResource>().map(|render_api| unsafe { &*render_api }),
        }
    }

    pub fn bind(
        &self,
        mut material: Material,
        templates: &AssetStorageResource<MaterialTemplate>,
        shaders: &AssetStorageResource<Shader>,
    ) -> Material {
        match self.render_api {
            Some(render_api) => render_api.rebuild_material_gpu(templates, shaders, &mut material),
            None => {
                if let Some(template) = templates.get(&material.template) {
                    material.data.reconcile(template);
                }
            }
        }

        material
    }

    pub fn reload(
        &self,
        mut material: Material,
        old: Option<&Material>,
        templates: &AssetStorageResource<MaterialTemplate>,
        shaders: &AssetStorageResource<Shader>,
    ) -> Material {
        if let Some(old) = old {
            material.data.carry_snapshots_from(&old.data);
        }

        self.bind(material, templates, shaders)
    }
}

pub fn deserialize_material<S: Copy + SerializerCtxState<AssetHandle<MaterialTemplate>> + SerializerCtxState<MaterialData>>(
    mut ctx: SerializerCtx<S>,
    serialized: &SerializedValue,
    templates: &Mutex<&mut AssetStorageResource<MaterialTemplate>>,
) -> Material {
    let mut material = Material::default();

    ctx.deserialize_map_fields("", serialized)
        .with_field("template", &mut material.template);

    // the template lock must not be held above: resolving the handle may load the template
    if let Some(template) = templates.lock().unwrap().get(&material.template) {
        material.data.reconcile(template);
    }

    ctx.deserialize_map_fields("", serialized)
        .with_field("data", &mut material.data);

    material
}

#[cfg(test)]
mod tests {
    use std::{path::Path, sync::Mutex};

    use aphyn_asset_storage::{AssetHandle, AssetStorageResource};
    use aphyn_audio::AudioClip;
    use aphyn_ffi::FfiString;
    use aphyn_math::Color;
    use aphyn_prefab::{MultiPrefab, Prefab, Scene};
    use aphyn_render::{
        ComputeShader, Material, MaterialData, MaterialDataEntry, MaterialDataValue, MaterialInput, MaterialTemplate,
        MaterialTextureFallback, Shader, StandardCubemap, StandardMesh, StandardTexture, StandardTextureArray,
    };
    use aphyn_serialization::*;

    use crate::{
        AssetHandleCtx, AssetHandleCtxKey, DirectAssetLoadCtx, DirectAssetLoadCtxKey, DirectDeserializedAsset,
        DirectSerializableAsset, EntityIdCtx, MaterialLoader, asset_loader, register_asset_loading_serializers, reload_material,
        save_load_with_asset_serializers,
    };

    const KEY: &str = "materials/red.asset";
    const TEMPLATE_KEY: &str = "templates/unlit.asset";

    fn global_serializers() -> TransSerializerRegistry {
        let types = aphyn_ecs::TypesRegistryCache::new(aphyn_ecs::TypesRegistryAccessFfi::new());
        let mut registry = TransSerializerRegistryBuilder::new();
        registry.register(&types, "aphyn::Material", StandardSerializer::<Material>::default());
        registry.register(&types, "aphyn::MaterialData", StandardSerializer::<MaterialData>::default());
        registry.register(
            &types,
            "aphyn::MaterialDataEntry",
            StandardSerializer::<MaterialDataEntry>::default(),
        );
        registry.register(
            &types,
            "aphyn::MaterialDataValue",
            StandardSerializer::<MaterialDataValue>::default(),
        );
        registry.register(&types, "aphyn::FfiString", StandardSerializer::<FfiString>::default());
        registry.register(&types, "f32", StandardSerializer::<f32>::default());
        registry.register(&types, "aphyn::Color", StandardSerializer::<Color>::default());
        register_asset_loading_serializers(&types, &mut registry);
        registry.build()
    }

    fn templates() -> AssetStorageResource<MaterialTemplate> {
        let mut template = MaterialTemplate::default();
        template
            .inputs
            .insert("color".into(), MaterialInput::new(MaterialDataValue::Color(Color::WHITE)));
        template
            .inputs
            .insert("color_tex".into(), MaterialInput::texture(MaterialTextureFallback::White));
        template
            .inputs
            .insert("layers".into(), MaterialInput::texture_array(MaterialTextureFallback::Black));
        template
            .inputs
            .insert("sky".into(), MaterialInput::cubemap(MaterialTextureFallback::White));
        template
            .inputs
            .insert("speed".into(), MaterialInput::new(MaterialDataValue::F32(0.3)));

        let mut templates = AssetStorageResource::new();
        templates.insert_and_register(template, TEMPLATE_KEY.into());
        templates
    }

    fn red_material(templates: &AssetStorageResource<MaterialTemplate>) -> Material {
        let mut data = MaterialData::new();
        data.insert("color", MaterialDataValue::Color(Color::RED));
        data.insert("color_tex", MaterialDataValue::Texture(AssetHandle::EMPTY));
        data.insert("layers", MaterialDataValue::TextureArray(AssetHandle::EMPTY));
        data.insert("sky", MaterialDataValue::Cubemap(AssetHandle::EMPTY));
        Material::new(templates.get_registered(TEMPLATE_KEY).unwrap().clone(), data)
    }

    fn save_material(
        global: &TransSerializerRegistry,
        materials: &AssetStorageResource<Material>,
        templates: &AssetStorageResource<MaterialTemplate>,
        textures: &AssetStorageResource<StandardTexture>,
    ) -> SerializedValue {
        let local = aphyn_ecs::TypesRegistryCache::new(global.types().unwrap().clone());
        save_load_with_asset_serializers(
            global,
            &local,
            &AssetStorageResource::<Prefab>::new(),
            &AssetStorageResource::<MultiPrefab>::new(),
            &AssetStorageResource::<Scene>::new(),
            textures,
            &AssetStorageResource::<StandardTextureArray>::new(),
            &AssetStorageResource::<StandardCubemap>::new(),
            materials,
            templates,
            &AssetStorageResource::<StandardMesh>::new(),
            &AssetStorageResource::<AudioClip>::new(),
            &AssetStorageResource::<Shader>::new(),
            &AssetStorageResource::<ComputeShader>::new(),
            None,
            None,
            &aphyn_asset_storage::StructAssetsStorage::new(),
            EntityIdCtx::default(),
            |state| {
                let mut errors = Vec::new();
                let mut err_handler = |err| errors.push(format!("{err}"));
                let mut ctx = state.into_ctx(&mut err_handler);
                let saved = ctx.serialize(&DirectSerializableAsset::<Material>::Key(KEY.into()), "");
                drop(ctx);
                assert!(errors.is_empty(), "{errors:?}");
                saved
            },
        )
    }

    fn direct_load_material(
        global: &TransSerializerRegistry,
        saved: &SerializedValue,
        materials: &mut AssetStorageResource<Material>,
        templates: &mut AssetStorageResource<MaterialTemplate>,
    ) -> Vec<String> {
        let mut textures = AssetStorageResource::<StandardTexture>::new();
        let mut texture_arrays = AssetStorageResource::<StandardTextureArray>::new();
        let mut cubemaps = AssetStorageResource::<StandardCubemap>::new();
        let mut shaders = AssetStorageResource::<Shader>::new();

        let materials = Mutex::new(&mut *materials);
        let textures = Mutex::new(&mut textures);
        let texture_arrays = Mutex::new(&mut texture_arrays);
        let cubemaps = Mutex::new(&mut cubemaps);
        let templates = Mutex::new(&mut *templates);
        let shaders = Mutex::new(&mut shaders);

        let loader = asset_loader(|ctx, value, _assets_dir_path| {
            reload_material(ctx, value, &materials, &templates, &shaders, &MaterialLoader::default(), KEY)
        });

        let textures_entry = AssetHandleCtx::RegisteredLocked(&textures);
        let texture_arrays_entry = AssetHandleCtx::RegisteredLocked(&texture_arrays);
        let cubemaps_entry = AssetHandleCtx::RegisteredLocked(&cubemaps);
        let templates_entry = AssetHandleCtx::RegisteredLocked(&templates);
        let materials_entry = DirectAssetLoadCtx {
            assets: &materials,
            assets_dir_path: Path::new(""),
            asset_key: KEY,
            loader: &loader,
        };

        let context = ContextData::new()
            .with::<AssetHandleCtxKey<StandardTexture>>(&textures_entry)
            .with::<AssetHandleCtxKey<StandardTextureArray>>(&texture_arrays_entry)
            .with::<AssetHandleCtxKey<StandardCubemap>>(&cubemaps_entry)
            .with::<AssetHandleCtxKey<MaterialTemplate>>(&templates_entry)
            .with::<DirectAssetLoadCtxKey<Material>>(&materials_entry);

        let mut errors = Vec::new();
        let mut err_handler = |err| errors.push(format!("{err}"));
        let local = aphyn_ecs::TypesRegistryCache::new(global.types().unwrap().clone());
        let mut ctx = global.to_ctx_state(&context, &local).into_ctx(&mut err_handler);
        _ = ctx.deserialize_default::<DirectDeserializedAsset<Material>>("", saved);
        drop(ctx);

        errors
    }

    #[test]
    fn material_saves_and_loads_back_reconciled() {
        let templates = templates();
        let mut materials = AssetStorageResource::<Material>::new();
        materials.insert_and_register(red_material(&templates), KEY.into());
        let textures = AssetStorageResource::<StandardTexture>::new();

        let global = global_serializers();
        let saved = save_material(&global, &materials, &templates, &textures);

        let json = saved.to_json();
        assert_eq!(json["template"], TEMPLATE_KEY);
        assert_eq!(
            json["data"]["color"],
            serde_json::json!({ "r": 1.0, "g": 0.0, "b": 0.0, "a": 1.0 })
        );
        assert_eq!(json["data"]["color_tex"], serde_json::json!(""));
        assert_eq!(json["data"]["layers"], serde_json::json!(""));
        assert_eq!(json["data"]["sky"], serde_json::json!(""));

        let mut templates = templates;
        let handle = load_material(&global, &saved, &mut materials, &mut templates, false);

        let loaded = materials.get(&handle).unwrap();
        assert_eq!(&loaded.template, templates.get_registered(TEMPLATE_KEY).unwrap());
        assert_eq!(loaded.data.get_color("color"), Some(&Color::RED));
        assert_eq!(loaded.data.get_texture("color_tex"), Some(&AssetHandle::EMPTY));
        assert_eq!(loaded.data.get_texture_array("layers"), Some(&AssetHandle::EMPTY));
        assert_eq!(loaded.data.get_cubemap("sky"), Some(&AssetHandle::EMPTY));
        assert_eq!(loaded.data.get_f32("speed"), Some(&0.3));
        assert!(!loaded.gpu().is_built());
    }

    #[test]
    fn unresolved_template_drops_data_with_errors() {
        let templates = templates();
        let mut materials = AssetStorageResource::<Material>::new();
        materials.insert_and_register(red_material(&templates), KEY.into());
        let textures = AssetStorageResource::<StandardTexture>::new();

        let global = global_serializers();
        let saved = save_material(&global, &materials, &templates, &textures);

        let mut no_templates = AssetStorageResource::<MaterialTemplate>::new();
        let handle = load_material(&global, &saved, &mut materials, &mut no_templates, true);

        assert!(materials.get(&handle).unwrap().data.is_empty());
    }

    fn load_material(
        global: &TransSerializerRegistry,
        saved: &SerializedValue,
        materials: &mut AssetStorageResource<Material>,
        templates: &mut AssetStorageResource<MaterialTemplate>,
        expect_errors: bool,
    ) -> AssetHandle<Material> {
        let errors = direct_load_material(global, saved, materials, templates);

        assert_eq!(!errors.is_empty(), expect_errors, "{errors:?}");
        materials.get_registered(KEY).unwrap().clone()
    }

    #[test]
    fn reloading_under_the_same_key_carries_snapshots() {
        let mut templates = templates();
        let mut materials = AssetStorageResource::<Material>::new();
        let textures = AssetStorageResource::<StandardTexture>::new();

        let mut material = red_material(&templates);
        material.data.reconcile(templates.get(&material.template).unwrap());
        let handle = materials.insert_and_register(material, KEY.into());

        let global = global_serializers();
        let saved = save_material(&global, &materials, &templates, &textures);

        let errors = direct_load_material(&global, &saved, &mut materials, &mut templates);
        assert!(errors.is_empty(), "{errors:?}");

        assert_eq!(materials.get_registered(KEY), Some(&handle));
        let reloaded = &materials.get(&handle).unwrap().data;
        assert_eq!(reloaded.get_color("color"), Some(&Color::RED));
        assert_eq!(reloaded.entry("color").unwrap().snapshot(), 2);
        assert_eq!(reloaded.entry("speed").unwrap().snapshot(), 2);
    }
}
