use crate::{
    SYSTEM_GROUP,
    components::{HierarchyWindowContentComponent, HierarchyWindowEmptyAreaComponent},
    features::{
        foldout::{FoldoutKey, FoldoutResource},
        inspector_window::{
            data::{AssetEditedEvent, HierarchyWindowEntryComponent, InspectedEntityResource, OpenedEntitiesAssetResource},
            systems::{get_hierarchy_root_parent, update_hierarchy_entries_selection, update_hierarchy_window_system},
        },
        ui_interaction::{ButtonComponent, UiPressResource, check_ui_interaction_system},
        world_preload::SimulatedWorldResource,
    },
    theme::PAL,
    *,
};

const DRAG_THRESHOLD: f32 = 4.0;
const SIBLING_ZONE: f32 = 0.25;
const INDICATOR_HEIGHT: f32 = 2.0;

pub fn register_feature(ctx: FeatureInitCtx) {
    let FeatureInitCtx {
        mut data, mut behavior, ..
    } = ctx;
    data.resources_mut().insert(HierarchyDragResource::default());

    let mut update = behavior.get_mut(Schedule::Update);

    update
        .group(SYSTEM_GROUP)
        .insert_child_system(update_hierarchy_drag_system)
        .insert_child_system(show_hierarchy_drop_indicator_system);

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

#[derive(Resource, Default)]
pub struct HierarchyDragResource {
    candidate: Option<(EntityId, Vec2<f32>)>,
    is_dragging: bool,
    drop: Option<DropTarget>,
}

pub fn update_hierarchy_drag_system(
    input: Res<InputResource>,
    press_res: Res<UiPressResource>,
    entry_q: WorldQuery<(&HierarchyWindowEntryComponent, &ButtonComponent, &GlobalRectComponent)>,
    empty_area_q: WorldQuery<EntityId, WithFilter<HierarchyWindowEmptyAreaComponent>>,
    child_q: WorldQuery<&ChildComponent>,
    opened_asset: Res<OpenedEntitiesAssetResource>,
    mut foldout_res: ResMut<FoldoutResource>,
    mut inspected_entity: ResMut<InspectedEntityResource>,
    mut simulated_world: ResMut<SimulatedWorldResource>,
    mut asset_edited_evt: EvtMut<AssetEditedEvent>,
    mut drag: ResMut<HierarchyDragResource>,
) {
    let mouse = Vec2::from_array(input.mouse.position.map(|v| v as f32));

    if let Some((entry_c, _, _)) = entry_q.iter().find(|(_, b, _)| b.was_clicked_this_frame) {
        *drag = HierarchyDragResource {
            candidate: Some((entry_c.simulated_entity, mouse)),
            ..Default::default()
        };
    }

    return_if_not!(Some((dragged, press_pos)) = drag.candidate);

    if !input.mouse.is_pressed(MouseButton::Left) {
        let drop = drag.drop.filter(|_| drag.is_dragging);
        *drag = HierarchyDragResource::default();

        return_if_not!(Some(drop) = drop);
        return_if_not!(Some(simulated_world) = &mut simulated_world.0);
        return_if_not!(Some(root_parent) = get_hierarchy_root_parent(simulated_world, &opened_asset));

        let (_, mut sim_ent, _) = simulated_world.data.as_mut().into_tuple_mut();
        return_if!(!is_valid_drop(sim_ent.as_ref(), root_parent, dragged, drop));
        return_if!(!apply_drop(sim_ent.as_mut(), root_parent, dragged, drop));

        if let DropTarget::Entity(target, DropPosition::Into) = drop {
            foldout_res.expand(FoldoutKey::HierarchyEntity {
                asset_key: opened_asset.asset_key.clone(),
                entity_id: sim_ent.as_ref().encode_entity_as_id(target),
            });
        }

        inspected_entity.selected_entity = dragged;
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

    drag.drop = Some(drop).filter(|&drop| is_valid_drop(sim_ent, root_parent, dragged, drop));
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

fn is_valid_drop(sim_ent: EntitiesHolderRef, root_parent: EntityId, dragged: EntityId, drop: DropTarget) -> bool {
    if !sim_ent.contains_entity(dragged) || dragged == root_parent {
        return false;
    }

    match drop {
        DropTarget::EmptyArea => true,
        DropTarget::Entity(target, position) => {
            sim_ent.contains_entity(target)
                && !is_self_or_descendant(sim_ent, target, dragged)
                && (target != root_parent || position == DropPosition::Into)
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

// returns whether the hierarchy changed
fn apply_drop(mut sim_ent: EntitiesHolderMut, root_parent: EntityId, dragged: EntityId, drop: DropTarget) -> bool {
    let (new_parent, index) = match drop {
        DropTarget::Entity(target, DropPosition::Into) => (target, usize::MAX),
        DropTarget::Entity(target, position) => match parent_of(sim_ent.as_ref(), target) {
            Some(parent) => {
                let siblings = sim_ent
                    .get_component::<ParentComponent>(parent)
                    .map(|c| c.children())
                    .unwrap_or_default();
                let mut index = siblings.iter().position(|&e| e == target).unwrap_or(siblings.len());
                // the dragged entity is unlinked before insertion, shifting later siblings back by one
                if siblings.iter().position(|&e| e == dragged).is_some_and(|i| i < index) {
                    index -= 1;
                }
                (parent, if position == DropPosition::After { index + 1 } else { index })
            }
            None => (root_parent, usize::MAX),
        },
        DropTarget::EmptyArea => (root_parent, usize::MAX),
    };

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
