use aphyn::*;

use crate::{
    features::{background_tasks::BackgroundTasksPopupComponent, scroll::ScrollHandleAreaComponent, ui_interaction::*},
    resources::StandardAssetsResource,
    theme::{self, PAL},
};

const POPUP_WIDTH: f32 = 320.0;
const POPUP_HEIGHT: f32 = 200.0;
const POPUP_MARGIN: f32 = 4.0;

pub fn spawn_background_tasks_popup(mut ent: EntitiesHolderMut, assets_res: &StandardAssetsResource, parent: EntityId) -> EntityId {
    let ent_root = ent.create_entity();
    let ent_scroll_handle_area = ent.create_entity();
    let ent_scroll_handle = ent.create_entity();
    let ent_scroll_view = ent.create_entity();
    let ent_scroll_content = ent.create_entity();

    let panel = |color| {
        (
            GlobalRectComponent::default(),
            BatchedMeshComponent::default(),
            MaterialComponent {
                material: assets_res.material_panel.clone(),
            },
            ImageComponent {
                color,
                ..Default::default()
            },
        )
    };

    ent.set_components(
        ent_root,
        (
            LocalRectComponent {
                anchor: Vec2::new(1.0, 1.0),
                pivot: Vec2::new(1.0, 1.0),
                offset: Vec2::new(UiVal::px(-POPUP_MARGIN), UiVal::px(-(theme::FOOTER_H + POPUP_MARGIN))),
                scale: Vec2::new(UiVal::px(POPUP_WIDTH).into(), UiVal::px(POPUP_HEIGHT).into()),
                z: -9_000.0,
                ..Default::default()
            },
            HoverAreaComponent::default(),
            BackgroundTasksPopupComponent {
                content: ent_scroll_content,
                version: None,
            },
        ),
    );
    ent.set_components(ent_root, panel(PAL.surface_overlay));

    ent.set_components(
        ent_scroll_handle_area,
        (
            LocalRectComponent {
                anchor: Vec2::new(1.0, 0.5),
                pivot: Vec2::new(1.0, 0.5),
                scale: Vec2::new(UiVal::px(theme::SCROLLBAR_W).into(), UiVal::pd(1.0).into()),
                ..Default::default()
            },
            ButtonComponent::default(),
            ScrollHandleAreaComponent {
                content: ent_scroll_content,
                handle: ent_scroll_handle,
            },
        ),
    );
    ent.set_components(ent_scroll_handle_area, panel(PAL.surface_overlay));

    ent.set_component(
        ent_scroll_handle,
        LocalRectComponent {
            anchor: Vec2::new(0.5, 0.5),
            pivot: Vec2::new(0.5, 0.5),
            scale: Vec2::new(UiVal::px(theme::SCROLLBAR_HANDLE_W).into(), UiVal::px(0.0).into()),
            ..Default::default()
        },
    );
    ent.set_components(ent_scroll_handle, panel(PAL.night_600));

    ent.set_components(
        ent_scroll_view,
        (
            LocalRectComponent {
                parent_padding_max: Vec2::new(UiVal::px(theme::SCROLLBAR_W), UiVal::px(0.0)),
                ..Default::default()
            },
            ChildrenRectMaskComponent,
        ),
    );
    ent.set_components(ent_scroll_view, panel(PAL.surface_overlay));

    ent.set_components(
        ent_scroll_content,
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
            },
            ParentComponent::default(),
        ),
    );

    set_parent(ent.as_mut(), ent_root, parent);
    set_parent(ent.as_mut(), ent_scroll_handle_area, ent_root);
    set_parent(ent.as_mut(), ent_scroll_handle, ent_scroll_handle_area);
    set_parent(ent.as_mut(), ent_scroll_view, ent_root);
    set_parent(ent.as_mut(), ent_scroll_content, ent_scroll_view);

    ent_root
}

pub fn spawn_background_task_row(
    mut ent: EntitiesHolderMut,
    assets_res: &StandardAssetsResource,
    ent_content: EntityId,
    text: FfiString,
) -> EntityId {
    let ent_row = ent.create_entity();
    let ent_text = ent.create_entity();

    ent.set_components(
        ent_row,
        (
            GlobalRectComponent::default(),
            LocalRectComponent {
                scale: Vec2::new(Some(UiVal::pd(1.0)).into(), Some(UiVal::px(theme::ROW_H)).into()),
                ..Default::default()
            },
            ParentComponent::default(),
        ),
    );

    ent.set_components(
        ent_text,
        (
            GlobalRectComponent::default(),
            LocalRectComponent {
                parent_padding_min: Vec2::new(UiVal::px(theme::PAD_X), UiVal::px(0.0)),
                parent_padding_max: Vec2::new(UiVal::px(theme::PAD_X), UiVal::px(0.0)),
                ..Default::default()
            },
            BatchedMeshComponent::default(),
            MaterialComponent {
                material: assets_res.material_text.clone(),
            },
            TextComponent {
                color: PAL.text_1,
                font: assets_res.font.clone(),
                font_size: UiVal::px(theme::FONT),
                horizontal_align: HorizontalAlign::Left,
                vertical_align: VerticalAlign::Middle,
                horizontal_spacing: UiVal::px(0.0),
                is_y_inverted: true,
                text,
            },
        ),
    );

    set_parent(ent.as_mut(), ent_row, ent_content);
    set_parent(ent.as_mut(), ent_text, ent_row);

    ent_row
}
