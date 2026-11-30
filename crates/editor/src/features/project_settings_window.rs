use std::path::PathBuf;

use aphyn::*;

use crate::{
    SYSTEM_GROUP,
    features::{
        input_field::{
            InputFieldComponent, InputFieldTextChangedEvent, apply_input_field_context_menu_system,
            update_selected_input_field_text_system,
        },
        inspector_window::data::OpenProjectResource,
    },
};

pub fn register_feature(ctx: FeatureInitCtx) {
    let FeatureInitCtx {
        mut data, mut behavior, ..
    } = ctx;
    data.resources_mut().insert(ProjectSettingsEditorResource::default());

    {
        let mut start = behavior.get_mut(Schedule::Start);

        start.insert_system(load_project_settings_system);

        // a window restored from the saved layout shows the loaded settings
        start
            .order_system(load_project_settings_system)
            .before_system(crate::features::windows_layout::restore_windows_layout_system);
    }

    {
        let mut update = behavior.get_mut(Schedule::Update);

        update
            .group(SYSTEM_GROUP)
            .insert_child_system(apply_project_settings_field_text_system);

        update
            .order_system(update_selected_input_field_text_system)
            .before_system(apply_project_settings_field_text_system);

        update
            .order_system(apply_input_field_context_menu_system)
            .before_system(apply_project_settings_field_text_system);
    }
}

#[derive(Component, Default, Debug)]
pub struct ProjectSettingsWindowComponent;

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum ProjectSettingsField {
    BootstrapScene,
}

#[derive(Component, Debug)]
pub struct ProjectSettingsFieldComponent {
    pub field: ProjectSettingsField,
}

#[derive(Resource, Default)]
pub struct ProjectSettingsEditorResource {
    pub settings: ProjectSettings,
    path: Option<PathBuf>,
}

impl ProjectSettingsEditorResource {
    fn store(&self) {
        let Some(path) = &self.path else {
            return;
        };

        if let Err(err) = store_project_settings_file(path, &self.settings, true) {
            eprintln!("failed to write project settings to {:?}. {}", path, err);
        }
    }
}

fn load_project_settings_system(open_project: Res<OpenProjectResource>, mut settings_res: ResMut<ProjectSettingsEditorResource>) {
    let path = PathBuf::from(&open_project.dir_path).join(PROJECT_SETTINGS_FILE_NAME);

    settings_res.settings = load_project_settings_file(&path);
    settings_res.path = Some(path);
}

fn apply_project_settings_field_text_system(
    text_changed_evt: Evt<InputFieldTextChangedEvent>,
    field_q: WorldQuery<(&InputFieldComponent, &ProjectSettingsFieldComponent)>,
    text_q: WorldQuery<&TextComponent>,
    mut settings_res: ResMut<ProjectSettingsEditorResource>,
) {
    let mut is_changed = false;

    for evt in text_changed_evt.iter() {
        continue_if_not!(Some((input_field_c, field_c)) = field_q.get(evt.input_field));
        continue_if_not!(Some(text_c) = text_q.get(input_field_c.text));

        let text = text_c.text.as_str().trim();

        match field_c.field {
            ProjectSettingsField::BootstrapScene => {
                let value = match text.is_empty() {
                    true => FfiOption::None,
                    false => FfiOption::Some(FfiString::from(text)),
                };

                if settings_res.settings.bootstrap_scene != value {
                    settings_res.settings.bootstrap_scene = value;
                    is_changed = true;
                }
            }
        }
    }

    if is_changed {
        settings_res.store();
    }
}
