use aphyn::*;

use crate::{
    SYSTEM_GROUP,
    features::{
        foldout::{FoldoutResource, FoldoutToggledEvent},
        input_field::{InputFieldSelectionChangedEvent, SelectedInputFieldResource},
        inspector_window::{
            data::OpenedEntitiesAssetResource,
            systems::{
                component_label, display_component_label, set_text_if_changed, update_add_component_input_visibility_system,
                update_inspector_window_system, update_prefab_components_ent,
            },
            utils::reflection::{InspectorValue, build_inspector_value},
        },
        world_preload::{SimulatedWorld, SimulatedWorldResource, SimulationMode},
    },
    prefabs::set_play_banner_shown,
    resources::StandardAssetsResource,
    theme::PAL,
};

pub fn register_feature(ctx: FeatureInitCtx) {
    let FeatureInitCtx {
        mut data, mut behavior, ..
    } = ctx;
    data.resources_mut().insert(ResourcesWindowResource::default());

    let mut update = behavior.get_mut(Schedule::Update);

    update.group(SYSTEM_GROUP).insert_child_system(update_resources_window_system);

    update
        .order_system(update_inspector_window_system)
        .before_system(update_resources_window_system);
    update
        .order_system(update_add_component_input_visibility_system)
        .before_system(update_resources_window_system);
}

#[derive(Component, Default, Debug)]
pub struct ResourcesWindowComponent;

#[derive(Component, Default, Copy, Clone)]
pub struct ResourcesWindowContentComponent {
    pub source_text: EntityId,
    pub badge_text: EntityId,
    pub play_banner: EntityId,
    pub content_container: EntityId,
}

#[derive(Resource, Default)]
pub struct ResourcesWindowResource {
    shown: Option<Vec<(AnyTypeId, FfiString, InspectorValue)>>,
}

fn update_resources_window_system(
    mut ent: EntitiesHolderMut,
    selected_input_field: Res<SelectedInputFieldResource>,
    simulated_world: Res<SimulatedWorldResource>,
    opened_asset: Res<OpenedEntitiesAssetResource>,
    assets: Res<StandardAssetsResource>,
    foldout_res: Res<FoldoutResource>,
    input_field_selection_changed_evt: Evt<InputFieldSelectionChangedEvent>,
    foldout_toggled_evt: Evt<FoldoutToggledEvent>,
    mut window_res: ResMut<ResourcesWindowResource>,
) {
    let is_playing = simulated_world.is_playing();

    let shown = simulated_world.0.as_ref().and_then(record_shown_resources);
    let is_changed = shown != window_res.shown;
    window_res.shown = shown;
    let shown = window_res.shown.as_deref().unwrap_or_default();

    let (source, badge, badge_color) = match (is_playing, &window_res.shown) {
        (true, _) => ("running game", "play", PAL.accent_fg),
        (false, Some(_)) => (opened_asset.asset_key.as_str(), "scene", PAL.text_3),
        (false, None) => ("no scene open", "", PAL.text_3),
    };

    let is_redraw_requested = is_changed || !input_field_selection_changed_evt.is_empty() || !foldout_toggled_evt.is_empty();

    let windows = ent
        .query::<&ResourcesWindowContentComponent>()
        .iter()
        .copied()
        .collect::<Vec<_>>();

    for window_c in windows {
        if let Some(text_c) = ent.get_component_mut::<TextComponent>(window_c.source_text) {
            set_text_if_changed(text_c, source);
        }
        if let Some(text_c) = ent.get_component_mut::<TextComponent>(window_c.badge_text) {
            set_text_if_changed(text_c, badge);
            text_c.color = badge_color;
        }
        set_play_banner_shown(ent.as_mut(), window_c.play_banner, is_playing);

        // a window opened after the last change has nothing drawn yet
        let drawn_count = ent
            .get_component::<ParentComponent>(window_c.content_container)
            .map_or(0, |p| p.children().len());
        continue_if!(!is_redraw_requested && drawn_count == shown.len());

        update_prefab_components_ent(
            ent.as_mut(),
            window_c.content_container,
            selected_input_field.selected,
            shown,
            &foldout_res,
            &assets,
            assets.material_panel.clone(),
            assets.material_text.clone(),
            assets.font.clone(),
        );
    }
}

// play mode lists every resource of the running world, edit mode the opened scene's reflected copies
fn record_shown_resources(world: &SimulatedWorld) -> Option<Vec<(AnyTypeId, FfiString, InspectorValue)>> {
    let res = world.data.as_ref().resources();
    let imm = world.data.immutable_resources();
    let ent = world.data.as_ref().entities();
    let registry = imm.get::<ReflectionRegistryResource>()?;
    let entity_ids = EntityIdCtx::new(EntityIdDecoder::Empty, EntityIdEncoder::World(ent));

    match world.mode {
        SimulationMode::Play => {
            let serializers = imm.get::<SerializersResource>();
            let mut infos = Vec::new();
            res.get_all(|resource| infos.push((resource.type_id(), resource.type_info())));

            let mut shown = save_load_with_asset_serializers_from_world(res, imm, entity_ids, |state| {
                infos
                    .into_iter()
                    .filter_map(|(id, info)| {
                        let value = res.get_any(info)?;
                        let label = component_label(serializers, id, info.short().name());
                        Some((id, label, build_inspector_value(registry, state, value)))
                    })
                    .collect::<Vec<_>>()
            })?;
            shown.sort_by(|a, b| display_component_label(&a.1).cmp(display_component_label(&b.1)));
            Some(shown)
        }
        SimulationMode::Edit => {
            let inspected = world.scene.inspected.as_ref()?;

            save_load_with_asset_serializers_from_world(res, imm, entity_ids, |state| {
                inspected
                    .resources
                    .iter()
                    .map(|(id, name, copy)| (*id, name.clone(), build_inspector_value(registry, state, copy.0.as_any_ref())))
                    .collect()
            })
        }
    }
}
