//! # aphyn_project_settings
//!
//! Project-wide settings of a game: [`ProjectSettings`] (for now only the bootstrap scene asset key), where
//! they are stored, and how the app loads them on startup.
//!
//! # How to use
//!
//! The launcher (`aphyn_app_launcher`) loads the settings with [`load_project_settings`] and inserts them as
//! [`ProjectSettingsResource`] after the default modules and before the game's init, so the init and every system
//! can read them. The asset module (`aphyn_asset_loading`) spawns the bootstrap scene in `Start`, right after it
//! loads all assets. In the editor's play mode the key is replaced with the scene selected in the editor.
//!
//! ```ignore
//! use aphyn::*;
//!
//! fn setup(ctx: AppInitCtx) {
//!     let settings = ctx.data.resources().get::<ProjectSettingsResource>().unwrap();
//!     println!("bootstrap scene: {:?}", settings.0.bootstrap_scene.as_ref());
//! }
//! ```
//!
//! #### Where the settings come from
//!
//! The mode is chosen at compile time by the `APHYN_APP_RELEASE` env var and baked into [`IS_RELEASE`]
//! (`"1"` or `"true"` means release, anything else or unset means dev):
//!
//! | Mode | File ([`project_settings_path`]) |
//! |---|---|
//! | dev | `<project_dir>/project_settings.asset`, the project dir being `aphyn_file_storage::default_project_dir()` |
//! | release | `app_data.bin` next to the executable |
//!
//! The editor edits `project_settings.asset` in its Project Settings window. `aphyn_editor build` compiles the
//! game with `APHYN_APP_RELEASE=1` and packs the project file into `builds/app_data.bin`. A missing file gives
//! [`ProjectSettings::default`]; an unreadable or malformed one is reported on stderr and gives the defaults too.
//!
//! Both files hold the serialized [`ProjectSettings`] as JSON (pretty in `.asset`, compact in `.bin`):
//!
//! ```
//! use aphyn_project_settings::*;
//!
//! let settings = ProjectSettings {
//!     bootstrap_scene: aphyn_ffi::FfiOption::Some("scenes/main.asset".into()),
//! };
//! let json = serialize_project_settings(&settings);
//! assert_eq!(deserialize_project_settings(&json).unwrap(), settings);
//!
//! let missing = std::env::temp_dir().join("aphyn_missing_project_settings.asset");
//! assert_eq!(load_project_settings_file(&missing), ProjectSettings::default());
//! ```
//!
//! #### Overriding the bootstrap scene
//!
//! In dev builds, [`load_project_settings`] replaces the bootstrap scene key with the value of the
//! `APHYN_OVERRIDE_BOOTSTRAP_SCENE` env var ([`BOOTSTRAP_SCENE_OVERRIDE_ENV`]) when it is set, read at runtime, and
//! prints a line saying so. An empty value means no bootstrap scene. Release builds ignore the variable, and so
//! does the editor (it reads the project file with [`load_project_settings_file`]). [`override_bootstrap_scene`]
//! applies such a value:
//!
//! ```
//! use aphyn_project_settings::*;
//!
//! let mut settings = ProjectSettings::default();
//! override_bootstrap_scene(&mut settings, "scenes/test.asset");
//! assert_eq!(settings.bootstrap_scene, aphyn_ffi::FfiOption::Some("scenes/test.asset".into()));
//!
//! override_bootstrap_scene(&mut settings, "");
//! assert_eq!(settings.bootstrap_scene, aphyn_ffi::FfiOption::None);
//! ```
//!
//! # How to maintain
//!
//! - [`ProjectSettings`] is serialized with `PureSerializerCtxState`, so its fields must have static serializers;
//!   no registry is needed, which lets the launcher load it before the serializer registry is built.
//! - [`ProjectSettingsResource`] is inserted by the launcher binary and read by the game library, so it and
//!   [`ProjectSettings`] stay `#[repr(C)]` with FFI-safe fields.
//! - `option_env!` is evaluated when this crate compiles, and cargo tracks the env var: switching between dev
//!   and release builds recompiles this crate and its dependents (the launcher, the `aphyn` facade, the game).
//! - The env var override is applied only in [`load_project_settings`], so callers of [`load_project_settings_file`]
//!   (the editor, `aphyn_editor build` packing) never see it and cannot write it back into the project file.
//! - `app_data.bin` is compact JSON for now (see the `todo` in [`store_project_settings_file`]).

use std::path::{Path, PathBuf};

use aphyn_ecs::Resource;
use aphyn_ffi::{FfiOption, FfiString};
use aphyn_serialization::*;

pub const PROJECT_SETTINGS_FILE_NAME: &str = "project_settings.asset";
pub const APP_DATA_FILE_NAME: &str = "app_data.bin";
pub const BOOTSTRAP_SCENE_OVERRIDE_ENV: &str = "APHYN_OVERRIDE_BOOTSTRAP_SCENE";

pub const IS_RELEASE: bool = is_release_value(option_env!("APHYN_APP_RELEASE"));

const fn is_release_value(value: Option<&str>) -> bool {
    match value {
        Some(value) => matches!(value.as_bytes(), b"1" | b"true"),
        None => false,
    }
}

#[repr(C)]
#[derive(Serializable, Clone, Debug, PartialEq)]
pub struct ProjectSettings {
    pub bootstrap_scene: FfiOption<FfiString>,
}

impl Default for ProjectSettings {
    fn default() -> Self {
        Self {
            bootstrap_scene: FfiOption::None,
        }
    }
}

#[repr(C)]
#[derive(Resource, Clone, Debug, Default)]
pub struct ProjectSettingsResource(pub ProjectSettings);

pub fn project_settings_path() -> PathBuf {
    if IS_RELEASE {
        aphyn_file_storage::app_path().join(APP_DATA_FILE_NAME)
    } else {
        aphyn_file_storage::default_project_dir().join(PROJECT_SETTINGS_FILE_NAME)
    }
}

pub fn load_project_settings() -> ProjectSettings {
    let mut settings = load_project_settings_file(project_settings_path());

    if !IS_RELEASE {
        match std::env::var(BOOTSTRAP_SCENE_OVERRIDE_ENV) {
            Ok(value) => {
                override_bootstrap_scene(&mut settings, &value);
                println!("bootstrap scene overridden by {BOOTSTRAP_SCENE_OVERRIDE_ENV}: {value:?}");
            }
            Err(std::env::VarError::NotPresent) => {}
            Err(err) => eprintln!("ignoring {BOOTSTRAP_SCENE_OVERRIDE_ENV}. {err}"),
        }
    }

    settings
}

pub fn override_bootstrap_scene(settings: &mut ProjectSettings, value: &str) {
    settings.bootstrap_scene = match value.is_empty() {
        true => FfiOption::None,
        false => FfiOption::Some(value.into()),
    };
}

pub fn serialize_project_settings(settings: &ProjectSettings) -> serde_json::Value {
    let mut on_err = |err: SerializationError| eprintln!("failed to serialize project settings. {err}");
    let mut ctx = SerializerCtx::new(PureSerializerCtxState, &mut on_err);

    ctx.serialize(settings, "").to_json()
}

pub fn deserialize_project_settings(json: &serde_json::Value) -> Result<ProjectSettings, String> {
    let mut errors = Vec::new();
    let mut on_err = |err: SerializationError| errors.push(err.to_string());
    let mut ctx = SerializerCtx::new(PureSerializerCtxState, &mut on_err);

    let settings: ProjectSettings = ctx.deserialize_default("", &SerializedValue::from_json(json));

    match errors.is_empty() {
        true => Ok(settings),
        false => Err(errors.join("; ")),
    }
}

pub fn load_project_settings_file(path: impl AsRef<Path>) -> ProjectSettings {
    let path = path.as_ref();

    let json_str = match std::fs::read_to_string(path) {
        Ok(json_str) => json_str,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return ProjectSettings::default(),
        Err(err) => {
            eprintln!("failed to read project settings {:?}. {}", path, err);
            return ProjectSettings::default();
        }
    };

    let result = serde_json::from_str(&json_str)
        .map_err(|err| err.to_string())
        .and_then(|json| deserialize_project_settings(&json));

    result.unwrap_or_else(|err| {
        eprintln!("failed to load project settings {:?}. {}", path, err);
        ProjectSettings::default()
    })
}

pub fn store_project_settings_file(path: impl AsRef<Path>, settings: &ProjectSettings, pretty: bool) -> std::io::Result<()> {
    let path = path.as_ref();
    let json = serialize_project_settings(settings);

    // todo: use a real binary encoding for app_data.bin instead of compact json
    let json_str = match pretty {
        true => serde_json::to_string_pretty(&json),
        false => serde_json::to_string(&json),
    }
    .map_err(std::io::Error::other)?;

    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }

    std::fs::write(path, json_str)
}
