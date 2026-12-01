use std::path::Path;

use crate::{
    SYSTEM_GROUP,
    components::{HierarchyWindowContentComponent, HierarchyWindowEmptyAreaComponent, ProjectWindowEntryComponent},
    features::{
        asset_serialization::get_asset_type,
        foldout::{FoldoutKey, FoldoutResource},
        inspector_window::{
            data::{
                AssetEditedEvent, HierarchyWindowEntryComponent, InspectedEntityResource, OpenProjectResource,
                OpenedEntitiesAssetResource,
            },
            systems::{get_hierarchy_root_parent, update_hierarchy_entries_selection, update_hierarchy_window_system},
        },
        project_window_selection::{SelectedFileResource, get_asset_key},
        ui_interaction::{ButtonComponent, UiPressResource, check_ui_interaction_system},
        world_preload::SimulatedWorldResource,
    },
    theme::{self, PAL},
    *,
};

const DRAG_THRESHOLD: f32 = 4.0;
const SIBLING_ZONE: f32 = 0.25;
const INDICATOR_HEIGHT: f32 = 2.0;
const GHOST_OFFSET: Vec2<f32> = Vec2::new(14.0, 6.0);
const GHOST_ALPHA: f32 = 0.85;

pub fn register_feature(ctx: FeatureInitCtx) {
    let FeatureInitCtx {
        mut data, mut behavior, ..
    } = ctx;
    data.resources_mut().insert(HierarchyDragResource::default());

    let mut update = behavior.get_mut(Schedule::Update);

    update
        .group(SYSTEM_GROUP)
        .insert_child_system(update_hierarchy_drag_system)
        .insert_child_system(show_hierarchy_drop_indicator_system)
        .insert_child_system(update_drag_ghost_system);

    update
        .order_system(check_ui_interaction_system)
        .before_system(update_hierarchy_drag_system);
    update
        .order_system(update_hierarchy_drag_system)
        .before_system(update_hierarchy_window_system);
    update
        .order_system(update_hierarchy_window_system)
        .before_system(show_hierarchy_drop_indicator_system);
    update
        .order_system(update_hierarchy_entries_selection)
        .before_system(show_hierarchy_drop_indicator_system);
    update
        .order_system(update_hierarchy_drag_system)
        .before_system(update_drag_ghost_system);
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum DropPosition {
    Before,
    After,
    Into,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum DropTarget {
    Entity(EntityId, DropPosition),
    EmptyArea,
}

#[derive(Clone, Debug)]
enum DragSource {
    Entity(EntityId),
    Asset { asset_key: String, asset_type: AssetType },
}

#[derive(Resource, Default)]
pub struct HierarchyDragResource {
    candidate: Option<(DragSource, Vec2<f32>)>,
    label: String,
    is_dragging: bool,
    drop: Option<DropTarget>,
    ghost: Option<EntityId>,
}

pub fn update_hierarchy_drag_system(
    input: Res<InputResource>,
    press_res: Res<UiPressResource>,
    entry_q: WorldQuery<(&HierarchyWindowEntryComponent, &ButtonComponent, &GlobalRectComponent)>,
    project_entry_q: WorldQuery<(&ProjectWindowEntryComponent, &ButtonComponent)>,
    empty_area_q: WorldQuery<EntityId, WithFilter<HierarchyWindowEmptyAreaComponent>>,
    child_q: WorldQuery<&ChildComponent>,
    opened_asset: Res<OpenedEntitiesAssetResource>,
    open_project: Res<OpenProjectResource>,
    mut foldout_res: ResMut<FoldoutResource>,
    mut inspected_entity: ResMut<InspectedEntityResource>,
    mut selected_file: ResMut<SelectedFileResource>,
    mut simulated_world: ResMut<SimulatedWorldResource>,
    mut asset_edited_evt: EvtMut<AssetEditedEvent>,
    mut drag: ResMut<HierarchyDragResource>,
) {
    let mouse = Vec2::from_array(input.mouse.position.map(|v| v as f32));

    if let Some((entry_c, _, _)) = entry_q.iter().find(|(_, b, _)| b.was_clicked_this_frame) {
        drag.candidate = Some((DragSource::Entity(entry_c.simulated_entity), mouse));
        drag.label = simulated_world
            .0
            .as_ref()
            .map(|w| entity_label(w.data.as_ref().entities(), entry_c.simulated_entity))
            .unwrap_or_default();
        drag.is_dragging = false;
        drag.drop = None;
    } else if let Some((entry_c, _)) = project_entry_q.iter().find(|(_, b)| b.was_clicked_this_frame) {
        let asset = get_asset_key(&entry_c.path, &open_project).and_then(|asset_key| {
            let asset_type = get_asset_type(simulated_world.0.as_ref()?.data.as_ref().resources(), &asset_key)?;
            matches!(asset_type, AssetType::Prefab | AssetType::MultiPrefab).then_some((asset_key, asset_type))
        });

        drag.candidate = asset.map(|(asset_key, asset_type)| (DragSource::Asset { asset_key, asset_type }, mouse));
        drag.label = Path::new(&entry_c.path)
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        drag.is_dragging = false;
        drag.drop = None;
    }

    return_if_not!(Some((source, press_pos)) = drag.candidate.clone());

    if !input.mouse.is_pressed(MouseButton::Left) {
        let drop = drag.drop.filter(|_| drag.is_dragging);
        drag.candidate = None;
        drag.is_dragging = false;
        drag.drop = None;

        return_if_not!(Some(drop) = drop);
        return_if_not!(Some(simulated_world) = &mut simulated_world.0);
        return_if_not!(Some(root_parent) = get_hierarchy_root_parent(simulated_world, &opened_asset));

        let sim_data = simulated_world.data.as_mut();
        let sim_imm = sim_data.immutable_resources();
        let (sim_res, mut sim_ent, _) = sim_data.into_tuple_mut();
        return_if!(!is_valid_drop(sim_ent.as_ref(), root_parent, &source, drop));

        let selected = match &source {
            DragSource::Entity(dragged) => {
                return_if!(!apply_move_drop(sim_ent.as_mut(), root_parent, *dragged, drop));
                *dragged
            }
            DragSource::Asset { asset_key, asset_type } => {
                return_if_not!(
                    Some(spawned) = apply_spawn_drop(
                        sim_res.as_ref(),
                        sim_imm,
                        sim_ent.as_mut(),
                        root_parent,
                        asset_key,
                        *asset_type,
                        drop
                    )
                );
                *selected_file = SelectedFileResource::default();
                spawned
            }
        };

        if let DropTarget::Entity(target, DropPosition::Into) = drop {
            foldout_res.expand(FoldoutKey::HierarchyEntity {
                asset_key: opened_asset.asset_key.clone(),
                entity_id: sim_ent.as_ref().encode_entity_as_id(target),
            });
        }

        inspected_entity.selected_entity = selected;
        inspected_entity.pending_reselect = None;
        asset_edited_evt.push(AssetEditedEvent::OpenedEntitiesAsset);
        return;
    }

    if !drag.is_dragging {
        let delta = mouse - press_pos;
        return_if!(delta.x * delta.x + delta.y * delta.y <= DRAG_THRESHOLD * DRAG_THRESHOLD);
        drag.is_dragging = true;
    }

    drag.drop = None;

    return_if_not!(Some(simulated_world) = &simulated_world.0);
    return_if_not!(Some(root_parent) = get_hierarchy_root_parent(simulated_world, &opened_asset));
    return_if_not!(Some(drop) = hovered_drop_target(&press_res, &entry_q, &empty_area_q, &child_q, mouse));

    let sim_ent = simulated_world.data.as_ref().entities();
    let drop = match drop {
        // root entities have no stored order, so a sibling drop next to a root only makes the entity a root
        DropTarget::Entity(target, DropPosition::Before | DropPosition::After)
            if target != root_parent && parent_of(sim_ent, target).is_none() =>
        {
            DropTarget::EmptyArea
        }
        drop => drop,
    };

    drag.drop = Some(drop).filter(|&drop| is_valid_drop(sim_ent, root_parent, &source, drop));
}

fn entity_label(sim_ent: EntitiesHolderRef, entity: EntityId) -> String {
    sim_ent
        .get_component::<NameComponent>(entity)
        .map(|n| n.0.as_str().to_string())
        .unwrap_or_else(|| format!("Entity {}", sim_ent.encode_entity_as_id(entity)))
}

fn hovered_drop_target(
    press_res: &UiPressResource,
    entry_q: &WorldQuery<(&HierarchyWindowEntryComponent, &ButtonComponent, &GlobalRectComponent)>,
    empty_area_q: &WorldQuery<EntityId, WithFilter<HierarchyWindowEmptyAreaComponent>>,
    child_q: &WorldQuery<&ChildComponent>,
    mouse: Vec2<f32>,
) -> Option<DropTarget> {
    let mut ent = press_res.hovered_this_frame?;

    loop {
        if let Some((entry_c, _, rect)) = entry_q.get(ent) {
            let top = rect.center.y - rect.scale.y * 0.5;
            let t = (mouse.y - top) / rect.scale.y.max(f32::EPSILON);

            let position = match t {
                t if t < SIBLING_ZONE => DropPosition::Before,
                t if t > 1.0 - SIBLING_ZONE => DropPosition::After,
                _ => DropPosition::Into,
            };
            return Some(DropTarget::Entity(entry_c.simulated_entity, position));
        }

        if empty_area_q.get(ent).is_some() {
            return Some(DropTarget::EmptyArea);
        }

        ent = child_q.get(ent)?.parent();
    }
}

fn parent_of(sim_ent: EntitiesHolderRef, entity: EntityId) -> Option<EntityId> {
    sim_ent
        .get_component::<ChildComponent>(entity)
        .map(|c| c.parent())
        .filter(|&p| sim_ent.contains_entity(p))
}

fn is_self_or_descendant(sim_ent: EntitiesHolderRef, entity: EntityId, ancestor: EntityId) -> bool {
    let mut current = entity;
    // bounded so a corrupted (cyclic) hierarchy cannot hang
    for _ in 0..=sim_ent.entities_count() {
        if current == ancestor {
            return true;
        }
        let Some(parent) = parent_of(sim_ent, current) else {
            return false;
        };
        current = parent;
    }
    false
}

fn is_valid_drop(sim_ent: EntitiesHolderRef, root_parent: EntityId, source: &DragSource, drop: DropTarget) -> bool {
    if let DragSource::Entity(dragged) = *source {
        if !sim_ent.contains_entity(dragged) || dragged == root_parent {
            return false;
        }
        if let DropTarget::Entity(target, _) = drop
            && is_self_or_descendant(sim_ent, target, dragged)
        {
            return false;
        }
    }

    match drop {
        DropTarget::EmptyArea => true,
        DropTarget::Entity(target, position) => {
            sim_ent.contains_entity(target) && (target != root_parent || position == DropPosition::Into)
        }
    }
}

fn location(sim_ent: EntitiesHolderRef, entity: EntityId) -> (Option<EntityId>, Option<usize>) {
    let parent = parent_of(sim_ent, entity);
    let index = parent
        .and_then(|p| sim_ent.get_component::<ParentComponent>(p))
        .and_then(|c| c.children().iter().position(|&e| e == entity));
    (parent, index)
}

// `moving` is unlinked before insertion, which shifts its later siblings back by one
fn resolve_drop_location(
    sim_ent: EntitiesHolderRef,
    root_parent: EntityId,
    drop: DropTarget,
    moving: Option<EntityId>,
) -> (EntityId, usize) {
    match drop {
        DropTarget::Entity(target, DropPosition::Into) => (target, usize::MAX),
        DropTarget::Entity(target, position) => match parent_of(sim_ent, target) {
            Some(parent) => {
                let siblings = sim_ent
                    .get_component::<ParentComponent>(parent)
                    .map(|c| c.children())
                    .unwrap_or_default();
                let mut index = siblings.iter().position(|&e| e == target).unwrap_or(siblings.len());
                if moving.is_some_and(|m| siblings.iter().position(|&e| e == m).is_some_and(|i| i < index)) {
                    index -= 1;
                }
                (parent, if position == DropPosition::After { index + 1 } else { index })
            }
            None => (root_parent, usize::MAX),
        },
        DropTarget::EmptyArea => (root_parent, usize::MAX),
    }
}

// returns whether the hierarchy changed
fn apply_move_drop(mut sim_ent: EntitiesHolderMut, root_parent: EntityId, dragged: EntityId, drop: DropTarget) -> bool {
    let (new_parent, index) = resolve_drop_location(sim_ent.as_ref(), root_parent, drop, Some(dragged));

    let before = location(sim_ent.as_ref(), dragged);
    let old_global = sim_ent.get_component::<GlobalTransform>(dragged).copied();

    let is_reparented = if new_parent == EntityId::EMPTY {
        remove_parent(sim_ent.as_mut(), dragged);
        true
    } else {
        set_parent_at(sim_ent.as_mut(), dragged, new_parent, index)
    };

    if !is_reparented || location(sim_ent.as_ref(), dragged) == before {
        return false;
    }

    if let Some(old_global) = old_global
        && sim_ent.get_component::<LocalTransform>(dragged).is_some()
    {
        let parent_global = match new_parent {
            EntityId::EMPTY => GlobalTransform::IDENTITY,
            parent => sim_ent
                .get_component::<GlobalTransform>(parent)
                .copied()
                .unwrap_or(GlobalTransform::IDENTITY),
        };

        if let Some(local) = local_keeping_world_pose(&parent_global, &old_global) {
            *sim_ent.get_component_mut::<LocalTransform>(dragged).unwrap() = local;
        }
    }

    recalculate_global_transform(sim_ent.as_mut(), dragged);

    true
}

// returns the first spawned root
fn apply_spawn_drop(
    sim_res: ResourcesHolderRef,
    sim_imm: ImmutableResourcesHolderRef,
    mut sim_ent: EntitiesHolderMut,
    root_parent: EntityId,
    asset_key: &str,
    asset_type: AssetType,
    drop: DropTarget,
) -> Option<EntityId> {
    let entities = match asset_type {
        AssetType::Prefab => {
            let storage = sim_res.get::<AssetStorageResource<Prefab>>()?;
            &storage.get(storage.get_registered(asset_key)?)?.entities
        }
        AssetType::MultiPrefab => {
            let storage = sim_res.get::<AssetStorageResource<MultiPrefab>>()?;
            &storage.get(storage.get_registered(asset_key)?)?.entities
        }
        _ => return None,
    };

    let id_to_ent = instantiate_serialized_entities(sim_res, sim_imm, sim_ent.as_mut(), entities);
    let roots = entities
        .0
        .keys()
        .filter_map(|id| id_to_ent.get(id).copied())
        .filter(|&e| parent_of(sim_ent.as_ref(), e).is_none())
        .collect::<Vec<_>>();

    let (new_parent, index) = resolve_drop_location(sim_ent.as_ref(), root_parent, drop, None);

    for (i, &root) in roots.iter().enumerate() {
        if new_parent == EntityId::EMPTY {
            remove_parent(sim_ent.as_mut(), root);
        } else {
            set_parent_at(sim_ent.as_mut(), root, new_parent, index.saturating_add(i));
        }
        recalculate_global_transform(sim_ent.as_mut(), root);
    }

    roots.first().copied()
}

fn local_keeping_world_pose(parent: &GlobalTransform, global: &GlobalTransform) -> Option<LocalTransform> {
    let parent_inverse = parent.scale_rotation.inverse()?;
    let (scale, rotation) = (parent_inverse * global.scale_rotation).to_lossy_scale_rotation();

    Some(LocalTransform {
        position: parent_inverse * (global.position - parent.position),
        rotation: rotation.normalized(),
        scale,
    })
}

pub fn show_hierarchy_drop_indicator_system(
    drag: Res<HierarchyDragResource>,
    assets: Res<StandardAssetsResource>,
    mut ent: EntitiesHolderMut,
) {
    return_if!(!drag.is_dragging);
    return_if_not!(Some(drop) = drag.drop);

    match drop {
        DropTarget::Entity(target, position) => {
            let rows = ent
                .query::<(EntityId, &HierarchyWindowEntryComponent)>()
                .iter()
                .filter(|(_, entry_c)| entry_c.simulated_entity == target)
                .map(|(row, _)| row)
                .collect::<Vec<_>>();

            for row in rows {
                match position {
                    DropPosition::Into => {
                        if let Some(image_c) = ent.get_component_mut::<ImageComponent>(row) {
                            image_c.color = PAL.accent;
                        }
                    }
                    DropPosition::Before => spawn_indicator_line(ent.as_mut(), &assets, row, 0.0),
                    DropPosition::After => spawn_indicator_line(ent.as_mut(), &assets, row, 1.0),
                }
            }
        }
        DropTarget::EmptyArea => {
            let containers = ent
                .query::<&HierarchyWindowContentComponent>()
                .iter()
                .map(|c| c.entries_container)
                .collect::<Vec<_>>();

            for container in containers {
                continue_if_not!(
                    Some(&last_entry) = ent
                        .get_component::<ParentComponent>(container)
                        .and_then(|c| c.children().last())
                );
                continue_if_not!(
                    Some(&row) = ent
                        .get_component::<ParentComponent>(last_entry)
                        .and_then(|c| c.children().first())
                );
                spawn_indicator_line(ent.as_mut(), &assets, row, 1.0);
            }
        }
    }
}

fn spawn_indicator_line(mut ent: EntitiesHolderMut, assets: &StandardAssetsResource, row: EntityId, y: f32) {
    let ent_line = ent.create_entity();

    ent.set_components(
        ent_line,
        (
            GlobalRectComponent::default(),
            LocalRectComponent {
                anchor: Vec2::new(0.5, y),
                pivot: Vec2::new(0.5, y),
                scale: Vec2::new(Some(UiVal::pw(1.0)).into(), Some(UiVal::px(INDICATOR_HEIGHT)).into()),
                ..Default::default()
            },
            BatchedMeshComponent::default(),
            MaterialComponent {
                material: assets.material_panel.clone(),
            },
            ImageComponent {
                color: PAL.accent,
                ..Default::default()
            },
        ),
    );
    set_parent(ent.as_mut(), ent_line, row);
}

pub fn update_drag_ghost_system(
    input: Res<InputResource>,
    assets: Res<StandardAssetsResource>,
    fonts: Res<AssetStorageResource<Font>>,
    mut drag: ResMut<HierarchyDragResource>,
    mut ent: EntitiesHolderMut,
) {
    if !drag.is_dragging || drag.candidate.is_none() {
        if let Some(ghost) = drag.ghost.take() {
            destroy_entity_and_children(ent.as_mut(), ghost);
        }
        return;
    }

    let offset = Vec2::from_array(input.mouse.position.map(|v| v as f32)) + GHOST_OFFSET;

    if let Some(ghost) = drag.ghost.filter(|&g| ent.contains_entity(g)) {
        if let Some(rect_c) = ent.get_component_mut::<LocalRectComponent>(ghost) {
            rect_c.offset = offset.map(UiVal::px);
        }
        return;
    }

    let text_width = fonts
        .get(&assets.font)
        .map_or(0.0, |font| font.measure(drag.label.as_str(), theme::FONT, 0.0));
    let width = text_width + 2.0 * theme::PAD_X;

    let ent_ghost = ent.create_entity();
    let ent_text = ent.create_entity();

    ent.set_components(
        ent_ghost,
        (
            GlobalRectComponent::default(),
            LocalRectComponent {
                anchor: Vec2::new(0.0, 0.0),
                pivot: Vec2::new(0.0, 0.0),
                offset: offset.map(UiVal::px),
                scale: Vec2::new(Some(UiVal::px(width)).into(), Some(UiVal::px(theme::CONTROL_H)).into()),
                z: -9_500.0,
                ..Default::default()
            },
            ParentComponent::default(),
            BatchedMeshComponent::default(),
            MaterialComponent {
                material: assets.material_panel.clone(),
            },
            ImageComponent {
                color: Vec4::new(
                    PAL.surface_overlay.x,
                    PAL.surface_overlay.y,
                    PAL.surface_overlay.z,
                    GHOST_ALPHA,
                ),
                is_y_inverted: true,
                ..Default::default()
            },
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
                material: assets.material_text.clone(),
            },
            TextComponent {
                color: PAL.text_1,
                font_size: UiVal::px(theme::FONT),
                horizontal_align: HorizontalAlign::Left,
                vertical_align: VerticalAlign::Middle,
                horizontal_spacing: UiVal::px(0.0),
                is_y_inverted: true,
                text: drag.label.as_str().into(),
                font: assets.font.clone(),
            },
        ),
    );

    set_parent(ent.as_mut(), ent_text, ent_ghost);
    drag.ghost = Some(ent_ghost);
}
