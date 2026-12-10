use std::path::Path;

use aphyn_asset_storage::AssetStorageResource;
use aphyn_ecs::{ResourcesHolderMut, ResourcesHolderRef};
use aphyn_render::{
    FilterMode, RenderApiResource, StandardCubemap, StandardCubemapAssetMetadata, StandardTexture, StandardTextureArray,
    StandardTextureArrayAssetMetadata, StandardTextureAssetMetadata,
};

use aphyn_serialization::{PureSerializerCtxState, SerializedValue, SerializerCtx, SerializerCtxState};
use image::EncodableLayout;

use crate::AssetLoader;

pub struct TextureHandleLoader<'a> {
    pub render_api: &'a RenderApiResource,
    pub textures: &'a mut AssetStorageResource<StandardTexture>,
}

impl<'a> TextureHandleLoader<'a> {
    pub fn from_world(res: ResourcesHolderMut<'a>) -> Option<Self> {
        Some(unsafe {
            Self {
                render_api: &*res.get_ptr::<RenderApiResource>()?,
                textures: &mut *res.get_ptr::<AssetStorageResource<StandardTexture>>()?,
            }
        })
    }
}

impl<'a, S: Copy + SerializerCtxState<StandardTextureAssetMetadata>> AssetLoader<S> for TextureHandleLoader<'a> {
    type Asset = StandardTexture;
    type SelfWithAnotherLifetime<'r> = TextureHandleLoader<'r>;

    fn create_loader<'r>(res: ResourcesHolderMut<'r>) -> Option<Self::SelfWithAnotherLifetime<'r>> {
        Self::SelfWithAnotherLifetime::from_world(res)
    }

    fn get_related_asset_storage(&mut self) -> &mut AssetStorageResource<Self::Asset> {
        self.textures
    }

    fn load_from_serialized(
        &mut self,
        mut ctx: SerializerCtx<S>,
        value: &SerializedValue,
        assets_dir_path: impl AsRef<Path>,
    ) -> Option<Self::Asset> {
        TextureLoader {
            render_api: self.render_api,
        }
        .load_from_deserialized(ctx.deserialize_default("", value), assets_dir_path)
    }
}

//

pub struct TextureLoader<'a> {
    pub render_api: &'a RenderApiResource,
}

impl<'a> TextureLoader<'a> {
    pub fn from_world(res: ResourcesHolderRef<'a>) -> Option<Self> {
        Some(Self {
            render_api: res.get::<RenderApiResource>()?,
        })
    }

    pub fn load_from_serialized(&mut self, value: &SerializedValue, assets_dir_path: impl AsRef<Path>) -> Option<StandardTexture> {
        let mut err_handler = |err| println!("[{}:{}] {err}", file!(), line!());
        let mut ctx = SerializerCtx::new(PureSerializerCtxState, &mut err_handler);
        let deserialized = ctx.deserialize_default::<StandardTextureAssetMetadata>("", value);

        self.load_from_deserialized(deserialized, assets_dir_path)
    }

    pub fn load_from_deserialized(
        &mut self,
        deserialized: StandardTextureAssetMetadata,
        assets_dir_path: impl AsRef<Path>,
    ) -> Option<StandardTexture> {
        if deserialized.raw_texture.as_str().is_empty() {
            return Some(
                self.render_api
                    .create_texture(FilterMode::Nearest, [1, 1], &[255; 4], deserialized),
            );
        }

        let mut path = assets_dir_path.as_ref().to_path_buf();

        path.push(deserialized.raw_texture.as_str());

        let texture_bytes = std::fs::read(path).ok()?;

        self.load_from_bytes(&texture_bytes, deserialized)
    }

    pub fn load_from_bytes(&mut self, bytes: &[u8], meta: StandardTextureAssetMetadata) -> Option<StandardTexture> {
        let img = image::load_from_memory(bytes).ok()?.to_rgba8();

        let texture = self
            .render_api
            .create_texture(FilterMode::Nearest, img.dimensions().into(), &img.as_bytes(), meta);

        Some(texture)
    }
}

//

pub struct TextureArrayLoader<'a> {
    pub render_api: &'a RenderApiResource,
}

impl<'a> TextureArrayLoader<'a> {
    pub fn from_world(res: ResourcesHolderRef<'a>) -> Option<Self> {
        Some(Self {
            render_api: res.get::<RenderApiResource>()?,
        })
    }

    pub fn load_from_deserialized(
        &mut self,
        meta: StandardTextureArrayAssetMetadata,
        assets_dir_path: impl AsRef<Path>,
    ) -> Option<StandardTextureArray> {
        let filter_mode = meta.filter.into();
        let paths = meta.raw_textures.iter().map(|p| p.as_str()).collect::<Vec<_>>();

        if paths.iter().all(|p| p.is_empty()) {
            return Some(self.render_api.create_texture_array(filter_mode, [1, 1], &[&[255; 4]], meta));
        }
        if let Some(layer) = paths.iter().position(|p| p.is_empty()) {
            println!("[{}:{}] layer {layer} has no image, but other layers do", file!(), line!());
            return None;
        }

        let images = paths
            .iter()
            .map(|path| decode_rgba(assets_dir_path.as_ref(), path))
            .collect::<Option<Vec<_>>>()?;
        let sizes = images.iter().map(|img| img.dimensions()).collect::<Vec<_>>();

        if let Err(err) = check_layer_sizes(&paths, &sizes) {
            println!("[{}:{}] {err}", file!(), line!());
            return None;
        }

        let layers = images.iter().map(|img| img.as_bytes()).collect::<Vec<_>>();
        Some(
            self.render_api
                .create_texture_array(filter_mode, sizes[0].into(), &layers, meta),
        )
    }
}

pub struct CubemapLoader<'a> {
    pub render_api: &'a RenderApiResource,
}

impl<'a> CubemapLoader<'a> {
    pub fn from_world(res: ResourcesHolderRef<'a>) -> Option<Self> {
        Some(Self {
            render_api: res.get::<RenderApiResource>()?,
        })
    }

    pub fn load_from_deserialized(
        &mut self,
        meta: StandardCubemapAssetMetadata,
        assets_dir_path: impl AsRef<Path>,
    ) -> Option<StandardCubemap> {
        let filter_mode = meta.filter.into();
        let paths = meta.faces().map(|p| p.as_str().to_owned());

        if paths.iter().all(|p| p.is_empty()) {
            return Some(self.render_api.create_cubemap(filter_mode, 1, [&[255; 4]; 6], meta));
        }
        if let Some(face) = paths.iter().position(|p| p.is_empty()) {
            let name = StandardCubemapAssetMetadata::FACE_NAMES[face];
            println!("[{}:{}] face {name} has no image, but other faces do", file!(), line!());
            return None;
        }

        let mut images = Vec::with_capacity(paths.len());
        for path in &paths {
            images.push(decode_rgba(assets_dir_path.as_ref(), path)?);
        }
        let sizes = images.iter().map(|img| img.dimensions()).collect::<Vec<_>>();

        let size = match check_cubemap_faces(&paths.each_ref().map(|p| p.as_str()), &sizes) {
            Ok(size) => size,
            Err(err) => {
                println!("[{}:{}] {err}", file!(), line!());
                return None;
            }
        };

        let faces = std::array::from_fn(|i| images[i].as_bytes());
        Some(self.render_api.create_cubemap(filter_mode, size, faces, meta))
    }
}

fn decode_rgba(assets_dir_path: &Path, rel_path: &str) -> Option<image::RgbaImage> {
    let path = assets_dir_path.join(rel_path);

    let bytes = match std::fs::read(&path) {
        Ok(bytes) => bytes,
        Err(err) => {
            println!("[{}:{}] failed to read '{}': {err}", file!(), line!(), path.display());
            return None;
        }
    };

    match image::load_from_memory(&bytes) {
        Ok(img) => Some(img.to_rgba8()),
        Err(err) => {
            println!("[{}:{}] failed to decode '{}': {err}", file!(), line!(), path.display());
            None
        }
    }
}

fn check_layer_sizes(paths: &[&str], sizes: &[(u32, u32)]) -> Result<(), String> {
    let (first_path, first_size) = (paths[0], sizes[0]);

    for (layer, (path, size)) in paths.iter().zip(sizes).enumerate().skip(1) {
        if *size != first_size {
            return Err(format!(
                "layer {layer} '{path}' is {}x{}, but layer 0 '{first_path}' is {}x{}",
                size.0, size.1, first_size.0, first_size.1
            ));
        }
    }

    Ok(())
}

fn check_cubemap_faces(paths: &[&str; 6], sizes: &[(u32, u32)]) -> Result<u32, String> {
    let names = StandardCubemapAssetMetadata::FACE_NAMES;
    let (width, height) = sizes[0];

    for (face, ((name, path), size)) in names.iter().zip(paths).zip(sizes).enumerate() {
        if size.0 != size.1 {
            return Err(format!(
                "face {name} '{path}' is {}x{}, but cube faces must be square",
                size.0, size.1
            ));
        }
        if face > 0 && *size != (width, height) {
            return Err(format!(
                "face {name} '{path}' is {}x{}, but face {} '{}' is {width}x{height}",
                size.0, size.1, names[0], paths[0]
            ));
        }
    }

    Ok(width)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layer_sizes_must_match_the_first_layer() {
        assert_eq!(check_layer_sizes(&["a.png"], &[(4, 2)]), Ok(()));
        assert_eq!(check_layer_sizes(&["a.png", "b.png"], &[(4, 2), (4, 2)]), Ok(()));
        assert_eq!(
            check_layer_sizes(&["a.png", "b.png", "c.png"], &[(4, 2), (4, 2), (2, 4)]),
            Err("layer 2 'c.png' is 2x4, but layer 0 'a.png' is 4x2".to_owned()),
        );
    }

    #[test]
    fn cubemap_faces_must_be_square_and_equal() {
        let paths = ["px", "nx", "py", "ny", "pz", "nz"];

        assert_eq!(check_cubemap_faces(&paths, &[(8, 8); 6]), Ok(8));

        let mut sizes = [(8, 8); 6];
        sizes[3] = (4, 4);
        assert_eq!(
            check_cubemap_faces(&paths, &sizes),
            Err("face negative_y 'ny' is 4x4, but face positive_x 'px' is 8x8".to_owned()),
        );

        sizes[3] = (8, 4);
        assert_eq!(
            check_cubemap_faces(&paths, &sizes),
            Err("face negative_y 'ny' is 8x4, but cube faces must be square".to_owned()),
        );
    }
}
