use crate::*;

#[repr(C)]
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct InspectedAsset {
    pub asset_type: AssetType,
    pub asset_key: FfiString,
}

impl InspectedAsset {
    pub(crate) fn to_serialized(&self, mut ctx: SerializerCtx<TransSerializerCtxState>) -> SerializedValue {
        match self.asset_type {
            AssetType::Texture => ctx.serialize(&DirectSerializableAsset::<StandardTexture>::Key(self.asset_key.clone()), ""),
            AssetType::TextureArray => ctx.serialize(
                &DirectSerializableAsset::<StandardTextureArray>::Key(self.asset_key.clone()),
                "",
            ),
            AssetType::Cubemap => ctx.serialize(&DirectSerializableAsset::<StandardCubemap>::Key(self.asset_key.clone()), ""),
            AssetType::Material => ctx.serialize(&DirectSerializableAsset::<Material>::Key(self.asset_key.clone()), ""),
            AssetType::Mesh => ctx.serialize(&DirectSerializableAsset::<StandardMesh>::Key(self.asset_key.clone()), ""),
            AssetType::AudioClip => ctx.serialize(&DirectSerializableAsset::<AudioClip>::Key(self.asset_key.clone()), ""),
            AssetType::Font => ctx.serialize(&DirectSerializableAsset::<Font>::Key(self.asset_key.clone()), ""),
            AssetType::Prefab => ctx.serialize(&DirectSerializableAsset::<Prefab>::Key(self.asset_key.clone()), ""),
            AssetType::MultiPrefab => ctx.serialize(&DirectSerializableAsset::<MultiPrefab>::Key(self.asset_key.clone()), ""),
            AssetType::Scene => ctx.serialize(&DirectSerializableAsset::<Scene>::Key(self.asset_key.clone()), ""),
            AssetType::Shader => ctx.serialize(&DirectSerializableAsset::<Shader>::Key(self.asset_key.clone()), ""),
            AssetType::ComputeShader => ctx.serialize(&DirectSerializableAsset::<ComputeShader>::Key(self.asset_key.clone()), ""),
            AssetType::MaterialTemplate => {
                ctx.serialize(&DirectSerializableAsset::<MaterialTemplate>::Key(self.asset_key.clone()), "")
            }
            AssetType::AnimationClip => ctx.serialize(&DirectSerializableAsset::<AnimationClip>::Key(self.asset_key.clone()), ""),
            AssetType::Struct => ctx.serialize(&DirectSerializableStructAsset::Key(self.asset_key.clone()), ""),
        }
    }

    // todo
    // pub(crate) fn from_serialized(ctx: SerializerCtx, serialized: &SerializedValue) -> Option<Self> {
    //     let SerializedValue::Composite(serialized_composite) = serialized else {
    //         return None;
    //     };

    //     let SerializedCompositeValues::Map(serialized_values) = &serialized_composite.values else {
    //         return None;
    //     };

    //     let mut asset_type = None;
    //     let mut reserialized_map = SerializedMap::default();
    //     reserialized_map.enum_metadata = serialized_values.enum_metadata.clone();

    //     for (key, serialized_value) in &serialized_values.values {
    //         if key.as_str() == "asset_type" {
    //             if let SerializedValue::Primitive(SerializedPrimitive::String(serialized_value)) = &serialized_value {
    //                 asset_type = Some(serialized_value.clone());
    //             }

    //             continue;
    //         }

    //         reserialized_map.values.insert(key.clone(), serialized_value.clone());
    //     }

    //     let Some(asset_type) = asset_type else {
    //         return None;
    //     };

    //     let serialized_asset = SerializedValue::Composite(SerializedComposite {
    //         is_rigid: serialized_composite.is_rigid,
    //         values: SerializedCompositeValues::Map(reserialized_map)
    //     });

    //     match asset_type.as_str() {
    //         "material" => SerializedMaterial::deserialize(ctx, &serialized_asset).map(Self::Material),
    //         "texture" => SerializedTexture::deserialize(ctx, &serialized_asset).map(Self::Texture),
    //         "audio_clip" => SerializedAudioClip::deserialize(ctx, &serialized_asset).map(Self::AudioClip),
    //         "mesh" => SerializedMesh::deserialize(ctx, &serialized_asset).map(Self::Mesh),
    //         _ => None,
    //     }
    // }
}

pub fn get_asset_type(res: ResourcesHolderRef, key: &str) -> Option<AssetType> {
    if let Some(storage) = res.get::<AssetStorageResource<StandardTexture>>()
        && storage.get_registered(key).is_some()
    {
        return Some(AssetType::Texture);
    }
    if let Some(storage) = res.get::<AssetStorageResource<StandardTextureArray>>()
        && storage.get_registered(key).is_some()
    {
        return Some(AssetType::TextureArray);
    }
    if let Some(storage) = res.get::<AssetStorageResource<StandardCubemap>>()
        && storage.get_registered(key).is_some()
    {
        return Some(AssetType::Cubemap);
    }
    if let Some(storage) = res.get::<AssetStorageResource<Material>>()
        && storage.get_registered(key).is_some()
    {
        return Some(AssetType::Material);
    }
    if let Some(storage) = res.get::<AssetStorageResource<MaterialTemplate>>()
        && storage.get_registered(key).is_some()
    {
        return Some(AssetType::MaterialTemplate);
    }
    if let Some(storage) = res.get::<AssetStorageResource<Shader>>()
        && storage.get_registered(key).is_some()
    {
        return Some(AssetType::Shader);
    }
    if let Some(storage) = res.get::<AssetStorageResource<ComputeShader>>()
        && storage.get_registered(key).is_some()
    {
        return Some(AssetType::ComputeShader);
    }
    if let Some(storage) = res.get::<AssetStorageResource<StandardMesh>>()
        && storage.get_registered(key).is_some()
    {
        return Some(AssetType::Mesh);
    }
    if let Some(storage) = res.get::<AssetStorageResource<Font>>()
        && storage.get_registered(key).is_some()
    {
        return Some(AssetType::Font);
    }
    if let Some(storage) = res.get::<AssetStorageResource<AudioClip>>()
        && storage.get_registered(key).is_some()
    {
        return Some(AssetType::AudioClip);
    }
    if let Some(storage) = res.get::<AssetStorageResource<Prefab>>()
        && storage.get_registered(key).is_some()
    {
        return Some(AssetType::Prefab);
    }
    if let Some(storage) = res.get::<AssetStorageResource<AnimationClip>>()
        && storage.get_registered(key).is_some()
    {
        return Some(AssetType::AnimationClip);
    }
    if let Some(storage) = res.get::<AssetStorageResource<MultiPrefab>>()
        && storage.get_registered(key).is_some()
    {
        return Some(AssetType::MultiPrefab);
    }
    if let Some(storage) = res.get::<AssetStorageResource<Scene>>()
        && storage.get_registered(key).is_some()
    {
        return Some(AssetType::Scene);
    }

    if let Some(storage) = res.get::<StructAssetsStorage>()
        && storage.get_registered(key).is_some()
    {
        return Some(AssetType::Struct);
    }

    None
}
