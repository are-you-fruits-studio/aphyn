use crate::{prefabs, theme::PAL, *};

pub fn register_feature(ctx: FeatureInitCtx) {
    let FeatureInitCtx {
        mut data, mut behavior, ..
    } = ctx;
    data.resources_mut().insert(BackgroundTasksResource::default());

    let mut update = behavior.get_mut(Schedule::Update);

    update
        .group(SYSTEM_GROUP)
        .insert_child_system(update_background_tasks_popup_system)
        .insert_child_system(update_background_tasks_button_system);

    update
        .order_system(check_ui_interaction_system)
        .before_system(update_background_tasks_popup_system)
        .before_system(update_background_tasks_button_system);
}

pub const NO_BACKGROUND_TASKS_TEXT: &str = "No background tasks";

#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub struct BackgroundTaskId(u64);

#[derive(Resource, Default)]
pub struct BackgroundTasksResource {
    last_id: u64,
    tasks: Vec<(BackgroundTaskId, FfiString)>,
    version: u64,
    is_popup_open: bool,
}

impl BackgroundTasksResource {
    pub fn start(&mut self, name: impl Into<FfiString>) -> BackgroundTaskId {
        self.last_id += 1;
        let id = BackgroundTaskId(self.last_id);
        self.tasks.push((id, name.into()));
        self.version += 1;
        id
    }

    pub fn finish(&mut self, id: BackgroundTaskId) {
        self.tasks.retain(|(task_id, _)| *task_id != id);
        self.version += 1;
    }

    pub fn iter(&self) -> impl Iterator<Item = &str> {
        self.tasks.iter().map(|(_, name)| name.as_str())
    }
}

#[derive(Component, Default, Debug)]
pub struct BackgroundTasksButtonComponent;

#[derive(Component, Debug)]
pub struct BackgroundTasksPopupComponent {
    pub content: EntityId,
    pub version: Option<u64>,
}

fn update_background_tasks_popup_system(mut world: WorldDataMut) {
    let (mut res, mut ent, _evt) = world.as_tuple_mut();

    let clicked_button = ent
        .query_filtered::<(EntityId, &ButtonComponent), WithFilter<BackgroundTasksButtonComponent>>()
        .iter()
        .find(|(_, button_c)| button_c.was_clicked_this_frame)
        .map(|(ent_button, _)| ent_button);

    let tasks_res = res.get_mut::<BackgroundTasksResource>().unwrap();

    if let Some(ent_button) = clicked_button {
        tasks_res.is_popup_open = !tasks_res.is_popup_open;

        let popups = ent
            .query_filtered::<EntityId, WithFilter<BackgroundTasksPopupComponent>>()
            .iter()
            .collect::<Vec<_>>();

        for ent_popup in popups {
            destroy_entity_and_children(ent.as_mut(), ent_popup);
        }

        if tasks_res.is_popup_open {
            let ent_root = editor_root_of(ent.as_ref(), ent_button);
            let assets_res = res.get::<StandardAssetsResource>().unwrap();
            prefabs::spawn_background_tasks_popup(ent.as_mut(), assets_res, ent_root);
        }
    }

    let tasks_res = res.get::<BackgroundTasksResource>().unwrap();
    let assets_res = res.get::<StandardAssetsResource>().unwrap();

    let outdated = ent
        .query::<(EntityId, &BackgroundTasksPopupComponent)>()
        .iter()
        .filter(|(_, popup_c)| popup_c.version != Some(tasks_res.version))
        .map(|(ent_popup, popup_c)| (ent_popup, popup_c.content))
        .collect::<Vec<_>>();

    for (ent_popup, ent_content) in outdated {
        let rows = ent
            .get_component::<ParentComponent>(ent_content)
            .map(|p| p.children().to_vec())
            .unwrap_or_default();

        for ent_row in rows {
            destroy_entity_and_children(ent.as_mut(), ent_row);
        }

        let names = match tasks_res.tasks.is_empty() {
            true => vec![NO_BACKGROUND_TASKS_TEXT],
            false => tasks_res.iter().collect(),
        };

        for name in names {
            prefabs::spawn_background_task_row(ent.as_mut(), assets_res, ent_content, name.into());
        }

        if let Some(popup_c) = ent.get_component_mut::<BackgroundTasksPopupComponent>(ent_popup) {
            popup_c.version = Some(tasks_res.version);
        }
    }
}

fn editor_root_of(ent: EntitiesHolderRef, mut ent_current: EntityId) -> EntityId {
    while let Some(child_c) = ent.get_component::<ChildComponent>(ent_current) {
        ent_current = child_c.parent();
    }

    ent_current
}

fn update_background_tasks_button_system(mut ent: EntitiesHolderMut, tasks_res: Res<BackgroundTasksResource>) {
    let text = tasks_res.iter().next().unwrap_or(NO_BACKGROUND_TASKS_TEXT);
    let text_color = match tasks_res.tasks.is_empty() {
        true => PAL.text_3,
        false => PAL.text_1,
    };

    let buttons = ent
        .query_filtered::<EntityId, WithFilter<BackgroundTasksButtonComponent>>()
        .iter()
        .collect::<Vec<_>>();

    for ent_button in buttons {
        let children = ent
            .get_component::<ParentComponent>(ent_button)
            .map(|p| p.children().to_vec())
            .unwrap_or_default();

        for ent_text in children {
            continue_if_not!(Some(text_c) = ent.get_component_mut::<TextComponent>(ent_text));

            if text_c.text.as_str() != text {
                text_c.text.clear();
                text_c.text.push_str(text);
            }
            text_c.color = text_color;
        }
    }
}
