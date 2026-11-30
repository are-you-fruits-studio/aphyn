use crate::{
    features::{
        inspector_window::{FONT_SIZE, utils::entries::spawn_input_area_ent},
        project_settings_window::{ProjectSettingsEditorResource, ProjectSettingsField, ProjectSettingsFieldComponent},
    },
    prefabs::{ANIMATION_MARGIN, WindowComponent, spawn_label, spawn_row},
    *,
};

const LABEL_WIDTH: f32 = 120.0;
const FIELD_WIDTH: f32 = 320.0;

pub fn init_window_as_project_settings(mut world: WorldDataMut, ent_window: EntityId) {
    let (res, mut ent, _) = world.as_tuple_mut();
    let assets = res.get::<StandardAssetsResource>().unwrap();
    let settings = &res.get::<ProjectSettingsEditorResource>().unwrap().settings;

    let ent_scroll_content = ent.get_component::<WindowComponent>(ent_window).unwrap().content_container;
    let ent_scroll_view = ent.get_component::<ChildComponent>(ent_scroll_content).unwrap().parent();

    let ent_root = ent.create_entity();
    ent.set_components(
        ent_root,
        (
            GlobalRectComponent::default(),
            LocalRectComponent::default(),
            ParentComponent::default(),
        ),
    );
    set_parent(ent.as_mut(), ent_root, ent_scroll_view);

    let ent_row = spawn_row(ent.as_mut(), ent_root, ANIMATION_MARGIN);
    spawn_label(
        ent.as_mut(),
        assets,
        ent_row,
        "Bootstrap scene".into(),
        LABEL_WIDTH,
        FONT_SIZE,
    );

    let ent_container = ent.create_entity();
    ent.set_components(
        ent_container,
        (
            GlobalRectComponent::default(),
            LocalRectComponent {
                scale: Vec2::new(UiVal::px(FIELD_WIDTH).into(), UiVal::ph(1.0).into()),
                ..Default::default()
            },
            ParentComponent::default(),
        ),
    );
    set_parent(ent.as_mut(), ent_container, ent_row);

    let bootstrap_scene = settings.bootstrap_scene.as_ref().cloned().unwrap_or_default();
    let ent_field = spawn_input_area_ent(
        ent.as_mut(),
        ent_container,
        bootstrap_scene,
        assets.material_panel.clone(),
        assets.material_text.clone(),
        assets.font.clone(),
    );
    ent.add_component(
        ent_field,
        ProjectSettingsFieldComponent {
            field: ProjectSettingsField::BootstrapScene,
        },
    )
    .ok()
    .unwrap();
}
