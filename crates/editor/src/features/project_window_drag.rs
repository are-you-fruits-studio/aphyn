use crate::{
    SYSTEM_GROUP,
    components::{ProjectWindowEmptyAreaComponent, ProjectWindowEntryComponent},
    features::{
        editor_drag::{DragResource, DragSource, DropTarget, update_drag_system},
        foldout::{FoldoutKey, FoldoutResource},
        inspector_window::{
            data::{InspectedAssetResource, InspectedEntityResource, OpenedEntitiesAssetResource},
            systems::save_simulated_entities_to_asset_system,
        },
        project_window_entries::update_project_window_content_system,
        project_window_rename::{get_non_clashing_path, split_entry_name},
        project_window_selection::{
            SelectedFileResource, apply_project_path_change, get_asset_key, get_assets_dir_path, get_paste_dir,
            update_project_entry_selection_system,
        },
        ui_interaction::UiPressResource,
        world_preload::SimulatedWorldResource,
    },
    theme::PAL,
    *,
};

pub fn register_feature(ctx: FeatureInitCtx) {
    let FeatureInitCtx { mut behavior, .. } = ctx;

    let mut update = behavior.get_mut(Schedule::Update);

    update
        .group(SYSTEM_GROUP)
        .insert_child_system(update_project_window_drag_system)
        .insert_child_system(show_project_drop_indicator_system);

    update
        .order_system(update_drag_system)
        .before_system(update_project_window_drag_system);
    update
        .order_system(update_project_window_drag_system)
        .before_system(save_simulated_entities_to_asset_system);
    update
        .order_system(update_project_window_content_system)
        .before_system(show_project_drop_indicator_system);
    update
        .order_system(update_project_entry_selection_system)
        .before_system(show_project_drop_indicator_system);
}

pub fn update_project_window_drag_system(
    press_res: Res<UiPressResource>,
    entry_q: WorldQuery<&ProjectWindowEntryComponent>,
    empty_area_q: WorldQuery<EntityId, WithFilter<ProjectWindowEmptyAreaComponent>>,
    child_q: WorldQuery<&ChildComponent>,
    open_project: Res<OpenProjectResource>,
    mut project_window_q: WorldQuery<&mut ProjectWindowComponent>,
    mut foldout_res: ResMut<FoldoutResource>,
    mut selected_file: ResMut<SelectedFileResource>,
    mut inspected_asset: ResMut<InspectedAssetResource>,
    mut opened_asset: ResMut<OpenedEntitiesAssetResource>,
    mut inspected_entity: ResMut<InspectedEntityResource>,
    mut simulated_world: ResMut<SimulatedWorldResource>,
    mut drag: ResMut<DragResource>,
) {
    if let Some((DragSource::ProjectEntry { path, .. }, DropTarget::ProjectDir(dest_dir))) = drag.released.clone() {
        let source = path;
        return_if!(!is_valid_drop(&source, &dest_dir, &open_project, &simulated_world));
        return_if_not!(Some(new_path) = move_project_entry(&source, &dest_dir));

        // todo: references to the moved asset key(s) inside other .asset files and loaded assets are not rewritten and will break
        apply_project_path_change(
            &source,
            Some(&new_path),
            &open_project,
            &mut foldout_res,
            &mut selected_file,
            &mut inspected_asset,
            &mut opened_asset,
            &mut inspected_entity,
            &mut simulated_world,
        );

        if let Some(dest_key) = get_asset_key(&dest_dir, &open_project).filter(|key| !key.is_empty()) {
            foldout_res.expand(FoldoutKey::ProjectEntry { path: dest_key });
        }

        for project_win_c in project_window_q.iter_mut() {
            project_win_c.is_init = false;
        }
        return;
    }

    return_if_not!(Some(DragSource::ProjectEntry { path: source, .. }) = drag.dragged());

    return_if_not!(Some(dest_dir) = hovered_dest_dir(&press_res, &entry_q, &empty_area_q, &child_q, &open_project));

    if is_valid_drop(source, &dest_dir, &open_project, &simulated_world) {
        drag.drop = Some(DropTarget::ProjectDir(dest_dir));
    }
}

fn hovered_dest_dir(
    press_res: &UiPressResource,
    entry_q: &WorldQuery<&ProjectWindowEntryComponent>,
    empty_area_q: &WorldQuery<EntityId, WithFilter<ProjectWindowEmptyAreaComponent>>,
    child_q: &WorldQuery<&ChildComponent>,
    open_project: &OpenProjectResource,
) -> Option<ProjectPath> {
    let mut ent = press_res.hovered_this_frame?;

    loop {
        if let Some(entry_c) = entry_q.get(ent) {
            return get_paste_dir(&entry_c.path);
        }

        if empty_area_q.get(ent).is_some() {
            return Some(get_assets_dir_path(open_project));
        }

        ent = child_q.get(ent)?.parent();
    }
}

fn is_valid_drop(
    source: &ProjectPath,
    dest_dir: &ProjectPath,
    open_project: &OpenProjectResource,
    simulated_world: &SimulatedWorldResource,
) -> bool {
    // todo: support file changes in play mode
    !simulated_world.is_playing()
        && get_asset_key(source, open_project).is_some_and(|key| !key.is_empty())
        && source.as_path().exists()
        && !dest_dir.starts_with(source)
        && source.parent().is_some_and(|dir| dir != *dest_dir)
}

fn move_project_entry(source: &ProjectPath, dest_dir: &ProjectPath) -> Option<ProjectPath> {
    let (stem, extension) = split_entry_name(source.as_path());
    let dest = get_non_clashing_path(dest_dir, &stem, extension.as_deref());

    if let Err(err) = std::fs::rename(source, &dest) {
        eprintln!("failed to move {:?} to {:?}. {}", source, dest, err);
        return None;
    }

    Some(dest)
}

pub fn show_project_drop_indicator_system(
    drag: Res<DragResource>,
    mut entry_q: WorldQuery<(&ProjectWindowEntryComponent, &mut ImageComponent)>,
) {
    return_if!(drag.dragged().is_none());
    return_if_not!(Some(DropTarget::ProjectDir(dest_dir)) = &drag.drop);

    for (entry_c, image_c) in entry_q.iter_mut() {
        if entry_c.path == *dest_dir {
            image_c.color = PAL.accent;
        }
    }
}
