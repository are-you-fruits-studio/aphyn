use crate::{
    features::{
        input_field::InputFieldComponent,
        inspector_window::{
            FIELD_HEIGHT,
            data::{AddComponentInputComponent, InspectorWindowContentComponent},
            utils::entries::spawn_input_area_ent,
        },
    },
    prefabs::WindowComponent,
    theme::{self, PAL},
    *,
};

// todo: move
pub fn init_window_as_inspector(mut world: WorldDataMut, ent_window: EntityId) {
    let (res, mut ent, _evt) = world.as_tuple_mut();

    let assets_res = res.as_ref().get::<StandardAssetsResource>().unwrap();
    let font = assets_res.font.clone();
    let material_text = assets_res.material_text.clone();

    let ent_scroll_content = ent.get_component::<WindowComponent>(ent_window).unwrap().content_container;

    spawn_add_input(ent.as_mut(), assets_res, ent_scroll_content, "+ Add component…", false);

    let ent_scroll_content_asset_type = ent.create_entity();
    let ent_header_badge = ent.create_entity();

    ent.set_components(
        ent_scroll_content_asset_type,
        (
            GlobalRectComponent::default(),
            LocalRectComponent {
                scale: Vec2::new(UiVal::pd(1.0).into(), UiVal::px(theme::PANEL_HEADER_H).into()),
                ..Default::default()
            },
            BatchedMeshComponent::default(),
            MaterialComponent {
                material: material_text.clone(),
            },
            TextComponent {
                color: PAL.text_1,
                font: font.clone(),
                font_size: UiVal::px(theme::FONT),
                is_y_inverted: true,
                text: String::new().into(),
                horizontal_spacing: UiVal::px(0.0),
                vertical_align: VerticalAlign::Middle,
                horizontal_align: HorizontalAlign::Left,
            },
            ParentComponent::default(),
        ),
    );

    ent.set_components(
        ent_header_badge,
        (
            GlobalRectComponent::default(),
            LocalRectComponent {
                parent_padding_max: Vec2::new(UiVal::px(theme::PAD_X), UiVal::px(0.0)),
                ..Default::default()
            },
            BatchedMeshComponent::default(),
            MaterialComponent {
                material: assets_res.material_text_mono.clone(),
            },
            TextComponent {
                color: PAL.text_3,
                font: assets_res.font_mono.clone(),
                font_size: UiVal::px(theme::FONT_MONO),
                is_y_inverted: true,
                text: FfiString::new(),
                horizontal_spacing: UiVal::px(0.0),
                vertical_align: VerticalAlign::Middle,
                horizontal_align: HorizontalAlign::Right,
            },
        ),
    );
    set_parent(ent.as_mut(), ent_header_badge, ent_scroll_content_asset_type);

    set_parent(ent.as_mut(), ent_scroll_content_asset_type, ent_scroll_content);
    let ent_play_banner = spawn_play_banner(ent.as_mut(), assets_res, ent_scroll_content);
    let ent_scroll_content_asset_container = spawn_values_container(ent.as_mut(), ent_scroll_content);

    ent.set_component(
        ent_scroll_content,
        InspectorWindowContentComponent {
            asset_type_text: ent_scroll_content_asset_type,
            badge_text: ent_header_badge,
            play_banner: ent_play_banner,
            content_container: ent_scroll_content_asset_container,
        },
    );
}

// the "+ Add …" input with its variants dropdown; `is_resource` makes it add resources instead of components
pub fn spawn_add_input(
    mut ent: EntitiesHolderMut,
    assets: &StandardAssetsResource,
    ent_parent: EntityId,
    placeholder: &str,
    is_resource: bool,
) -> EntityId {
    let ent_input = spawn_input_area_ent(
        ent.as_mut(),
        ent_parent,
        "".into(),
        assets.material_panel.clone(),
        assets.material_text.clone(),
        assets.font.clone(),
    );
    let ent_variants_container = ent.create_entity();
    let ent_placeholder = ent.create_entity();

    ent.set_components(
        ent_input,
        (AddComponentInputComponent {
            variants_container: ent_variants_container,
            placeholder: ent_placeholder,
            is_resource,
        },),
    );

    ent.set_components(
        ent_variants_container,
        (
            GlobalRectComponent::default(),
            LocalRectComponent {
                anchor: Vec2::new(0.0, 0.0),
                pivot: Vec2::new(0.0, 0.0),
                offset: Vec2::new(UiVal::px(0.0), FIELD_HEIGHT),
                scale: Vec2::new(Some(UiVal::pd(1.0)).into(), None.into()),
                z: -100.0,
                ..Default::default()
            },
            RectChildAlignComponent {
                anchor: Vec2::new(0.0, 0.0),
                direction: UiDirection::Vertical,
                min_gap: UiVal::px(0.0),
                spacing: UiSpacing::Chunk,
                ..Default::default()
            },
            ParentComponent::default(),
            BatchedMeshComponent::default(),
            MaterialComponent {
                material: assets.material_panel.clone(),
            },
            ImageComponent {
                color: PAL.surface_panel,
                ..Default::default()
            },
        ),
    );
    set_parent(ent.as_mut(), ent_variants_container, ent_input);

    let ent_text = ent.get_component::<InputFieldComponent>(ent_input).unwrap().text;
    let ent_background = ent.get_component::<ChildComponent>(ent_text).unwrap().parent();

    ent.set_components(
        ent_placeholder,
        (
            GlobalRectComponent::default(),
            LocalRectComponent {
                parent_padding_min: Vec2::new(UiVal::px(theme::PAD_X), UiVal::px(0.0)),
                ..Default::default()
            },
            BatchedMeshComponent::default(),
            MaterialComponent {
                material: assets.material_text.clone(),
            },
            TextComponent {
                color: PAL.text_3,
                font: assets.font.clone(),
                font_size: UiVal::px(theme::FONT),
                is_y_inverted: true,
                text: placeholder.into(),
                horizontal_spacing: UiVal::px(0.0),
                vertical_align: VerticalAlign::Middle,
                horizontal_align: HorizontalAlign::Left,
            },
        ),
    );
    set_parent(ent.as_mut(), ent_placeholder, ent_background);

    ent_input
}

// hidden (zero height) until play mode shows it
pub fn spawn_play_banner(mut ent: EntitiesHolderMut, assets: &StandardAssetsResource, ent_parent: EntityId) -> EntityId {
    let ent_banner = ent.create_entity();
    let ent_banner_text = ent.create_entity();

    ent.set_components(
        ent_banner,
        (
            GlobalRectComponent::default(),
            LocalDisabledComponent,
            LocalRectComponent {
                scale: Vec2::new(UiVal::pd(1.0).into(), UiVal::px(0.0).into()),
                ..Default::default()
            },
            BatchedMeshComponent::default(),
            MaterialComponent {
                material: assets.material_panel.clone(),
            },
            ImageComponent {
                color: PAL.warning_soft_on_panel,
                ..Default::default()
            },
        ),
    );
    ent.set_components(
        ent_banner_text,
        (
            GlobalRectComponent::default(),
            LocalRectComponent {
                parent_padding_min: Vec2::new(UiVal::px(theme::PAD_X), UiVal::px(0.0)),
                ..Default::default()
            },
            BatchedMeshComponent::default(),
            MaterialComponent {
                material: assets.material_text.clone(),
            },
            TextComponent {
                color: PAL.warning,
                font: assets.font.clone(),
                font_size: UiVal::px(theme::FONT),
                is_y_inverted: true,
                text: "Play mode: edits here are not saved".into(),
                horizontal_spacing: UiVal::px(0.0),
                vertical_align: VerticalAlign::Middle,
                horizontal_align: HorizontalAlign::Left,
            },
        ),
    );
    set_parent(ent.as_mut(), ent_banner_text, ent_banner);
    set_parent(ent.as_mut(), ent_banner, ent_parent);

    ent_banner
}

pub fn set_play_banner_shown(mut ent: EntitiesHolderMut, ent_banner: EntityId, is_shown: bool) {
    set_locally_disabled(ent.as_mut(), ent_banner, !is_shown);
    // disabled rects still take layout space
    if let Some(rect_c) = ent.get_component_mut::<LocalRectComponent>(ent_banner) {
        rect_c.scale.y = Some(UiVal::px(if is_shown { theme::CONTROL_H } else { 0.0 })).into();
    }
}

// the vertical list the inspected values (components, resources or an asset) are spawned into
pub fn spawn_values_container(mut ent: EntitiesHolderMut, ent_parent: EntityId) -> EntityId {
    let ent_container = ent.create_entity();

    ent.set_components(
        ent_container,
        (
            GlobalRectComponent::default(),
            LocalRectComponent {
                anchor: Vec2::new(0.0, 0.0),
                pivot: Vec2::new(0.0, 0.0),
                scale: Vec2::new(Some(UiVal::pd(1.0)).into(), None.into()),
                ..Default::default()
            },
            RectChildAlignComponent {
                anchor: Vec2::new(0.0, 0.0),
                direction: UiDirection::Vertical,
                min_gap: UiVal::px(0.0),
                spacing: UiSpacing::Chunk,
                ..Default::default()
            },
            ParentComponent::default(),
        ),
    );
    set_parent(ent.as_mut(), ent_container, ent_parent);

    ent_container
}
