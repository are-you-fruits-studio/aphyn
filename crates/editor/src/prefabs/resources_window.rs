use crate::{
    features::resources_window::ResourcesWindowContentComponent,
    prefabs::{WindowComponent, spawn_add_input, spawn_play_banner, spawn_source_row, spawn_values_container},
    *,
};

pub fn init_window_as_resources(mut world: WorldDataMut, ent_window: EntityId) {
    let (res, mut ent, _evt) = world.as_tuple_mut();
    let assets = res.get::<StandardAssetsResource>().unwrap();

    let ent_scroll_content = ent.get_component::<WindowComponent>(ent_window).unwrap().content_container;

    spawn_add_input(ent.as_mut(), assets, ent_scroll_content, "+ Add resource…", true);
    let (ent_source_text, ent_badge_text) = spawn_source_row(ent.as_mut(), assets, ent_scroll_content);
    let ent_play_banner = spawn_play_banner(ent.as_mut(), assets, ent_scroll_content);
    let ent_content_container = spawn_values_container(ent.as_mut(), ent_scroll_content);

    ent.set_component(
        ent_scroll_content,
        ResourcesWindowContentComponent {
            source_text: ent_source_text,
            badge_text: ent_badge_text,
            play_banner: ent_play_banner,
            content_container: ent_content_container,
        },
    );
}
