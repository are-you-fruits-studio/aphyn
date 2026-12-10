use crate::{
    features::{
        asset_serialization::get_asset_type,
        generic_dropdown::{GenericDropdownResource, select_generic_dropdown_system},
        inspector_window::{
            systems::{
                change_inspected_asset_system, save_inspected_asset_from_simulated_world_to_file_system,
                save_simulated_entities_to_asset_system,
            },
            utils::serialization::{enrich_serialized_with_asset_type, load_asset_to_world_res, save_asset_from_world_res},
        },
        project_window_rename::{ProjectEntryRenameResource, get_non_clashing_path, start_project_entry_rename_system},
        project_window_selection::{
            FileSelectedEvent, SelectedFileResource, apply_project_entry_context_menu_system, get_asset_key,
            get_potential_asset_key, update_project_entry_selection_system,
        },
        world_preload::SimulatedWorldResource,
    },
    *,
};

pub fn register_feature(ctx: FeatureInitCtx) {
    let FeatureInitCtx {
        mut data, mut behavior, ..
    } = ctx;
    data.resources_mut().insert(ProjectEntryCreateMenuResource::default());

    let mut update = behavior.get_mut(Schedule::Update);

    update
        .group(SYSTEM_GROUP)
        .insert_child_system(apply_project_entry_create_menu_system);

    update
        .order_system(select_generic_dropdown_system)
        .before_system(apply_project_entry_create_menu_system);

    update
        .order_system(apply_project_entry_context_menu_system)
        .before_system(apply_project_entry_create_menu_system);

    update
        .order_system(apply_project_entry_create_menu_system)
        .before_system(save_simulated_entities_to_asset_system);

    update
        .order_system(apply_project_entry_create_menu_system)
        .before_system(save_inspected_asset_from_simulated_world_to_file_system);

    update
        .order_system(apply_project_entry_create_menu_system)
        .before_system(change_inspected_asset_system);

    update
        .order_system(apply_project_entry_create_menu_system)
        .before_system(update_project_entry_selection_system);

    update
        .order_system(apply_project_entry_create_menu_system)
        .before_system(start_project_entry_rename_system);
}

#[derive(Clone, Copy)]
enum ProjectEntryCreateKind {
    Folder,
    Material,
    MaterialTemplate,
    Shader,
    ComputeShader,
    Prefab,
    MultiPrefab,
    Scene,
    Texture,
    TextureArray,
    Cubemap,
    Mesh,
    AudioClip,
    AnimationClip,
    StructAsset,
}

impl ProjectEntryCreateKind {
    const ALL: [Self; 15] = [
        Self::Folder,
        Self::Material,
        Self::MaterialTemplate,
        Self::Shader,
        Self::ComputeShader,
        Self::Prefab,
        Self::MultiPrefab,
        Self::Scene,
        Self::Texture,
        Self::TextureArray,
        Self::Cubemap,
        Self::Mesh,
        Self::AudioClip,
        Self::AnimationClip,
        Self::StructAsset,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::Folder => "Folder",
            Self::Material => "Material",
            Self::MaterialTemplate => "Material template",
            Self::Shader => "Shader",
            Self::ComputeShader => "Compute shader",
            Self::Prefab => "Prefab",
            Self::MultiPrefab => "Multi Prefab",
            Self::Scene => "Scene",
            Self::Texture => "Texture",
            Self::TextureArray => "Texture array",
            Self::Cubemap => "Cubemap",
            Self::Mesh => "Mesh",
            Self::AudioClip => "Audio clip",
            Self::AnimationClip => "Animation clip",
            Self::StructAsset => "Struct asset...",
        }
    }

    fn default_stem(self) -> &'static str {
        match self {
            Self::Folder => "New Folder",
            Self::Material => "New Material",
            Self::MaterialTemplate => "New Material Template",
            Self::Shader => "New Shader",
            Self::ComputeShader => "New Compute Shader",
            Self::Prefab => "New Prefab",
            Self::MultiPrefab => "New Multi Prefab",
            Self::Scene => "New Scene",
            Self::Texture => "New Texture",
            Self::TextureArray => "New Texture Array",
            Self::Cubemap => "New Cubemap",
            Self::Mesh => "New Mesh",
            Self::AudioClip => "New Audio Clip",
            Self::AnimationClip => "New Animation Clip",
            Self::StructAsset => "New Struct Asset",
        }
    }

    fn asset_type(self) -> Option<AssetType> {
        match self {
            Self::Folder | Self::StructAsset => None,
            Self::Material => Some(AssetType::Material),
            Self::MaterialTemplate => Some(AssetType::MaterialTemplate),
            Self::Shader => Some(AssetType::Shader),
            Self::ComputeShader => Some(AssetType::ComputeShader),
            Self::Prefab => Some(AssetType::Prefab),
            Self::MultiPrefab => Some(AssetType::MultiPrefab),
            Self::Scene => Some(AssetType::Scene),
            Self::Texture => Some(AssetType::Texture),
            Self::TextureArray => Some(AssetType::TextureArray),
            Self::Cubemap => Some(AssetType::Cubemap),
            Self::Mesh => Some(AssetType::Mesh),
            Self::AudioClip => Some(AssetType::AudioClip),
            Self::AnimationClip => Some(AssetType::AnimationClip),
        }
    }
}

#[derive(Resource, Default)]
pub struct ProjectEntryCreateMenuResource {
    request_id: u64,
    struct_request_id: u64,
    struct_types: FfiVec<FfiString>,
    position: Vec2<f32>,
    dir: ProjectPath,
}

impl ProjectEntryCreateMenuResource {
    pub fn request(&mut self, generic_dropdown: &mut GenericDropdownResource, dir: ProjectPath, position: Vec2<f32>) {
        let labels = ProjectEntryCreateKind::ALL
            .iter()
            .map(|k| FfiString::from(k.label()))
            .collect();
        self.request_id = generic_dropdown.request(labels, position);
        self.struct_request_id = 0;
        self.position = position;
        self.dir = dir;
    }
}

pub fn apply_project_entry_create_menu_system(
    mut generic_dropdown_res: ResMut<GenericDropdownResource>,
    open_project: Res<OpenProjectResource>,
    mut create_menu_res: ResMut<ProjectEntryCreateMenuResource>,
    mut simulated_world: ResMut<SimulatedWorldResource>,
    mut selected_file: ResMut<SelectedFileResource>,
    mut select_evt: EvtMut<FileSelectedEvent>,
    mut rename_res: ResMut<ProjectEntryRenameResource>,
) {
    let path = if let Some(idx) = generic_dropdown_res.take_selected(&mut create_menu_res.struct_request_id) {
        return_if_not!(Some(struct_type) = create_menu_res.struct_types.get(idx).cloned());
        create_struct_asset(
            &create_menu_res.dir,
            struct_type.as_str(),
            &open_project,
            &mut simulated_world,
        )
    } else {
        return_if_not!(Some(idx) = generic_dropdown_res.take_selected(&mut create_menu_res.request_id));

        let kind = ProjectEntryCreateKind::ALL[idx as usize];

        match (kind, kind.asset_type()) {
            (ProjectEntryCreateKind::StructAsset, _) => {
                request_struct_types_dropdown(&mut create_menu_res, &mut generic_dropdown_res, &simulated_world);
                return;
            }
            (_, None) => create_folder(&create_menu_res.dir, kind.default_stem()),
            (_, Some(asset_type)) => create_asset(
                &create_menu_res.dir,
                kind.default_stem(),
                asset_type,
                "",
                &open_project,
                &mut simulated_world,
            ),
        }
    };
    return_if_not!(Some(path) = path);

    selected_file.potential_asset_key = get_potential_asset_key(&path, &open_project);
    selected_file.path = path.clone();
    select_evt.push(FileSelectedEvent);

    rename_res.request(path);
}

fn create_folder(dir: &ProjectPath, stem: &str) -> Option<ProjectPath> {
    let path = get_non_clashing_path(dir, stem, None);

    if let Err(err) = std::fs::create_dir(&path) {
        eprintln!("failed to create folder {:?}. {}", path, err);
        return None;
    }

    Some(path)
}

fn create_asset(
    dir: &ProjectPath,
    stem: &str,
    asset_type: AssetType,
    struct_type: &str,
    open_project: &OpenProjectResource,
    simulated_world: &mut SimulatedWorldResource,
) -> Option<ProjectPath> {
    let path = get_non_clashing_path(dir, stem, Some("asset"));

    let Some(key) = get_asset_key(&path, open_project) else {
        eprintln!("failed to create asset {:?}. path is outside of the assets directory", path);
        return None;
    };

    let Some(simulated_world) = &mut simulated_world.0 else {
        eprintln!("failed to create asset {:?}. simulated world is not loaded", path);
        return None;
    };

    let data = simulated_world.data.as_mut();
    let imm = data.immutable_resources();
    let mut res = data.into_resources_mut();

    let serialized = match asset_type {
        AssetType::Texture => serialize_default_metadata::<StandardTextureAssetMetadata>(res.as_ref(), imm, asset_type),
        AssetType::TextureArray => serialize_default_metadata::<StandardTextureArrayAssetMetadata>(res.as_ref(), imm, asset_type),
        AssetType::Cubemap => serialize_default_metadata::<StandardCubemapAssetMetadata>(res.as_ref(), imm, asset_type),
        AssetType::Material => {
            let template = res
                .get::<AssetStorageResource<MaterialTemplate>>()
                .and_then(|templates| templates.get_registered(BUILTIN_TEMPLATE_OPAQUE_LIT).cloned())
                .unwrap_or_default();
            serialize_metadata(res.as_ref(), imm, asset_type, &Material::new(template, MaterialData::new()))
        }
        AssetType::Shader => serialize_default_metadata::<ShaderAssetMetadata>(res.as_ref(), imm, asset_type),
        AssetType::ComputeShader => serialize_default_metadata::<ComputeShaderAssetMetadata>(res.as_ref(), imm, asset_type),
        AssetType::MaterialTemplate => serialize_default_metadata::<MaterialTemplate>(res.as_ref(), imm, asset_type),
        AssetType::Mesh => serialize_default_metadata::<StandardMeshAssetMetadata>(res.as_ref(), imm, asset_type),
        AssetType::AudioClip => serialize_default_metadata::<AudioClipAssetMetadata>(res.as_ref(), imm, asset_type),
        AssetType::AnimationClip => serialize_default_metadata::<AnimationClipAssetMetadata>(res.as_ref(), imm, asset_type),
        AssetType::Prefab => {
            let name = path.as_path().file_stem().and_then(|s| s.to_str()).unwrap_or(stem);
            create_named_root_prefab(res.as_ref(), imm, name).and_then(|prefab| {
                register_asset(res.as_mut(), &key, prefab);
                save_asset_from_world_res(res.as_ref(), imm, &key)
            })
        }
        AssetType::MultiPrefab => {
            register_asset(res.as_mut(), &key, MultiPrefab::empty());
            save_asset_from_world_res(res.as_ref(), imm, &key)
        }
        AssetType::Scene => {
            register_asset(res.as_mut(), &key, Scene::empty());
            save_asset_from_world_res(res.as_ref(), imm, &key)
        }
        AssetType::Struct => serialize_default_struct(res.as_ref(), imm, struct_type),
        AssetType::Font => None,
    };

    let Some(serialized) = serialized else {
        eprintln!("failed to create asset {:?}. serialization failed", path);
        return None;
    };

    let json_str = serde_json::to_string_pretty(&serialized.to_json()).unwrap();

    if let Err(err) = std::fs::write(&path, json_str.into_bytes()) {
        eprintln!("failed to create asset {:?}. {}", path, err);
        return None;
    }

    if matches!(
        asset_type,
        AssetType::Texture
            | AssetType::TextureArray
            | AssetType::Cubemap
            | AssetType::Material
            | AssetType::Mesh
            | AssetType::AudioClip
            | AssetType::Shader
            | AssetType::ComputeShader
            | AssetType::MaterialTemplate
            | AssetType::AnimationClip
            | AssetType::Struct
    ) {
        let assets_dir_path = open_project.dir_path.as_str().to_string() + PROJECT_ASSETS_SUBPATH;
        load_asset_to_world_res(res.as_mut(), imm, &key, &serialized, asset_type, &assets_dir_path);
    }

    if get_asset_type(res.as_ref(), &key) != Some(asset_type) {
        eprintln!("failed to load created asset {:?}", path);
    }

    Some(path)
}

fn serialize_default_metadata<T: 'static + Default>(
    res: ResourcesHolderRef,
    imm: ImmutableResourcesHolderRef,
    asset_type: AssetType,
) -> Option<SerializedValue> {
    serialize_metadata(res, imm, asset_type, &T::default())
}

fn serialize_metadata<T: 'static>(
    res: ResourcesHolderRef,
    imm: ImmutableResourcesHolderRef,
    asset_type: AssetType,
    value: &T,
) -> Option<SerializedValue> {
    let mut serialized = serialize_with_world_serializers(res, imm, value)?;
    enrich_serialized_with_asset_type(&mut serialized, asset_type);
    Some(serialized)
}

fn create_named_root_prefab(res: ResourcesHolderRef, imm: ImmutableResourcesHolderRef, name: &str) -> Option<Prefab> {
    let component_name = FfiString::from(FfiExtendedTypeInfo::of::<NameComponent>().short().name());
    let component = serialize_with_world_serializers(res, imm, &NameComponent(name.into()))?;

    let components = SerializedEntityComponents([(component_name, component)].into_iter().collect());

    Some(Prefab {
        entities: SerializedEntities([(1, components)].into_iter().collect()),
    })
}

fn serialize_with_world_serializers<T: 'static>(
    res: ResourcesHolderRef,
    imm: ImmutableResourcesHolderRef,
    value: &T,
) -> Option<SerializedValue> {
    let mut err_handler = |err| eprintln!("[{}:{}] {err}", file!(), line!());

    save_load_with_asset_serializers_from_world(res, imm, EntityIdCtx::default(), |serializer_ctx_state| {
        let mut serializer_ctx = serializer_ctx_state.into_ctx(&mut err_handler);

        serializer_ctx.serialize(value, "")
    })
}

fn register_asset<T: 'static + Send + Sync>(res: ResourcesHolderMut, key: &str, asset: T) {
    return_if_not!(Some(storage) = res.into_get_mut::<AssetStorageResource<T>>());
    storage.insert_and_register(asset, key.into());
}

fn request_struct_types_dropdown(
    create_menu_res: &mut ProjectEntryCreateMenuResource,
    generic_dropdown_res: &mut GenericDropdownResource,
    simulated_world: &SimulatedWorldResource,
) {
    let struct_types = simulated_world
        .0
        .as_ref()
        .and_then(|w| w.data.immutable_resources().get::<StructAssetTypesResource>())
        .map(|types| types.all().iter().map(|t| t.name.clone()).collect::<FfiVec<_>>())
        .unwrap_or_default();

    if struct_types.is_empty() {
        eprintln!("failed to create struct asset. no struct asset types are registered");
        return;
    }

    create_menu_res.struct_request_id = generic_dropdown_res.request(struct_types.clone(), create_menu_res.position);
    create_menu_res.struct_types = struct_types;
}

fn create_struct_asset(
    dir: &ProjectPath,
    struct_type: &str,
    open_project: &OpenProjectResource,
    simulated_world: &mut SimulatedWorldResource,
) -> Option<ProjectPath> {
    let short_name = struct_type.rsplit("::").next().unwrap_or(struct_type);
    let stem = format!("New {short_name}");

    create_asset(dir, &stem, AssetType::Struct, struct_type, open_project, simulated_world)
}

fn serialize_default_struct(
    res: ResourcesHolderRef,
    imm: ImmutableResourcesHolderRef,
    struct_type: &str,
) -> Option<SerializedValue> {
    let serializers = imm.get::<SerializersResource>()?;
    let Some(entry) = serializers.get_by_name(struct_type) else {
        eprintln!("failed to create struct asset. no serializer is registered as {struct_type}");
        return None;
    };
    let value = unsafe { entry.serializer().serializable_default_any(serializers.types()) };

    let mut err_handler = |err| eprintln!("[{}:{}] {err}", file!(), line!());

    let mut serialized = save_load_with_asset_serializers_from_world(res, imm, EntityIdCtx::default(), |serializer_ctx_state| {
        serialize_struct_asset(serializer_ctx_state.into_ctx(&mut err_handler), &value)
    })?;
    enrich_serialized_with_asset_type(&mut serialized, AssetType::Struct);
    Some(serialized)
}
