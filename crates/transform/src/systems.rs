use std::collections::HashMap;

use aphyn_ecs::{EntityId, OrFilter, QueryFilter, Res, ThreadPoolAccess, WithFilter, WithoutFilter, WorldDataMut, WorldQuery};
use aphyn_math::Vec2;
use aphyn_window::WindowResource;

use crate::{
    GlobalDisabledComponent, GlobalRectComponent, LocalDisabledComponent, LocalRectComponent, RectChildAlignComponent,
    StaticComponent, TransformSettingsResource, UiDirection, UiSpacing, UiVal, utils,
};

fn static_skipper<'a>(
    settings: &Option<Res<TransformSettingsResource>>,
    static_q: &'a WorldQuery<&StaticComponent>,
) -> impl Fn(EntityId) -> bool + 'a {
    let skips_static = TransformSettingsResource::skips_static(settings.as_deref());
    move |ent| skips_static && static_q.get(ent).is_some()
}

use super::{ChildComponent, GlobalTransform, LocalTransform, ParentComponent};

pub fn adjust_component_sets(world: WorldDataMut) {
    // todo: do the same with rects?
    let mut buffer = Vec::new();

    let mut entities_components = world.into_entities_mut();

    // local without global

    buffer.extend(
        entities_components
            .as_ref()
            .query_filtered::<EntityId, (WithFilter<LocalTransform>, WithoutFilter<GlobalTransform>)>()
            .iter(),
    );
    for e in buffer.drain(..) {
        entities_components.add_component(e, GlobalTransform::IDENTITY).ok().unwrap();
    }

    buffer.extend(
        entities_components
            .as_ref()
            .query_filtered::<EntityId, (WithFilter<LocalRectComponent>, WithoutFilter<GlobalRectComponent>)>()
            .iter(),
    );
    for e in buffer.drain(..) {
        entities_components
            .add_component(e, GlobalRectComponent::default())
            .ok()
            .unwrap();
    }

    //

    // todo: remove?

    // buffer.extend(entities_components.query_filtered::<Entity, (
    //     WithoutFilter<GlobalTransform>,
    //     WithoutFilter<LocalTransform>,
    //     WithFilter<ParentComponent>,
    // )>().iter());
    // for e in buffer.drain(..) {
    //     entities_components.remove_component::<ParentComponent>(e).unwrap();
    // }

    buffer.extend(
        entities_components
            .as_ref()
            .query_filtered::<EntityId, (
                OrFilter<(WithFilter<GlobalTransform>, WithFilter<GlobalRectComponent>)>,
                WithoutFilter<ParentComponent>,
            )>()
            .iter(),
    );
    for e in buffer.drain(..) {
        entities_components.add_component(e, ParentComponent::default()).ok().unwrap();
    }

    //

    // buffer.extend(entities_components.query_filtered::<Entity, (
    //     WithoutFilter<LocalTransform>,
    //     WithoutFilter<LocalRectComponent>,
    //     WithFilter<ChildComponent>,
    // )>().iter());
    // for e in buffer.drain(..) {
    //     entities_components.remove_component::<ChildComponent>(e).unwrap();
    // }

    // buffer.extend(entities_components.query_filtered::<Entity, (
    //     WithFilter<LocalTransform>,
    //     WithoutFilter<ChildComponent>,
    // )>().iter());
    // for e in buffer.drain(..) {
    //     entities_components.add_component(e, ChildComponent { parent: Entity::EMPTY }).ok().unwrap();
    // }
}

pub fn update_parents_remove_invalid_children(
    mut parents: WorldQuery<(EntityId, &mut ParentComponent)>,
    children: WorldQuery<&ChildComponent>,
    thread_pool: ThreadPoolAccess,
) {
    parents.par_for_each_mut(thread_pool, |(parent_entity, parent)| {
        let parent_children = ParentComponent::children_mut(parent);
        let mut invalid_count = 0;

        for i in 0..parent_children.len() {
            let child = parent_children[i];

            let is_child_valid = child != parent_entity && children.get(child).is_some_and(|c| c.parent() == parent_entity);

            if !is_child_valid {
                invalid_count += 1;
                continue;
            }

            if invalid_count != 0 {
                parent_children[i - invalid_count] = child;
            }
        }

        parent_children.truncate(parent_children.len() - invalid_count);
    });
}

// - Calculate GlobalTransform from LocalTransform and child-parent relation with tree-ordering from a root parent to all the child leaves.
pub fn calculate_global_transform(
    hierarchy_q: WorldQuery<
        (EntityId, Option<&ChildComponent>, Option<&ParentComponent>),
        (WithFilter<GlobalTransform>, WithoutFilter<StaticComponent>),
    >,
    all_hierarchy_q: WorldQuery<(EntityId, Option<&ChildComponent>, Option<&ParentComponent>), WithFilter<GlobalTransform>>,
    local_transform_q: WorldQuery<&LocalTransform>,
    mut global_transform_q: WorldQuery<&mut GlobalTransform>,
    settings: Option<Res<TransformSettingsResource>>,
) {
    if TransformSettingsResource::skips_static(settings.as_deref()) {
        calculate_global_transform_in(&hierarchy_q, &local_transform_q, &mut global_transform_q);
    } else {
        calculate_global_transform_in(&all_hierarchy_q, &local_transform_q, &mut global_transform_q);
    }
}

fn calculate_global_transform_in<F: QueryFilter>(
    hierarchy_q: &WorldQuery<(EntityId, Option<&ChildComponent>, Option<&ParentComponent>), F>,
    local_transform_q: &WorldQuery<&LocalTransform>,
    global_transform_q: &mut WorldQuery<&mut GlobalTransform>,
) {
    utils::hierarchy_iter_depth_first_parent_to_child(hierarchy_q, None, |parent, children, _: Option<&()>| {
        // a walk root may be the child of a static entity filtered out of the walk
        let parent = if parent == EntityId::EMPTY {
            children
                .first()
                .and_then(|&root| hierarchy_q.get(root))
                .and_then(|(_, child_c, _)| child_c)
                .map_or(EntityId::EMPTY, |child_c| child_c.parent())
        } else {
            parent
        };
        let parent_global_transform = match global_transform_q.get(parent) {
            None => GlobalTransform::IDENTITY,
            Some(&parent_global_transform) => parent_global_transform,
        };

        for &ent in children {
            let Some(&local_transform) = local_transform_q.get(ent) else {
                continue;
            };
            let Some(global_transform) = global_transform_q.get_mut(ent) else {
                continue;
            };

            *global_transform = parent_global_transform.calculate_child(&local_transform);
        }

        None
    });
}

// - Calculate GlobalRectComponent from LocalRectComponent and child-parent relation with tree-ordering from all the child leaves to a root parent.
pub fn calculate_global_rect_scale_hierarchy_independent(
    window: Res<WindowResource>,
    mut rect_q: WorldQuery<(EntityId, &LocalRectComponent, &mut GlobalRectComponent)>,
    settings: Option<Res<TransformSettingsResource>>,
    static_q: WorldQuery<&StaticComponent>,
) {
    let is_skipped = static_skipper(&settings, &static_q);

    let window_size: [u32; 2] = window.state().render_size();
    let window_size = Vec2::from_array(window_size.map(|v| v as f32));

    for (ent, local_rect, global_rect) in rect_q.iter_mut() {
        if is_skipped(ent) {
            continue;
        }

        let scale = Vec2::from_fn(|i| {
            local_rect.scale[i]
                .into_option()
                .map(|v| v.into_px_without_parent(window_size).map(|v| v[i]))
                .flatten()
                .unwrap_or(0.0)
        });

        global_rect.scale = scale;
    }
}

// - Calculate GlobalRectComponent from LocalRectComponent and child-parent relation with tree-ordering from all the child leaves to a root parent.
pub fn calculate_global_rect_scale_children_based(
    window: Res<WindowResource>,
    hierarchy_q: WorldQuery<(EntityId, Option<&ChildComponent>, Option<&ParentComponent>), WithFilter<GlobalRectComponent>>,
    local_rect_q: WorldQuery<(&LocalRectComponent, Option<&RectChildAlignComponent>)>,
    mut global_rect_q: WorldQuery<&mut GlobalRectComponent>,
    settings: Option<Res<TransformSettingsResource>>,
    static_q: WorldQuery<&StaticComponent>,
) {
    let is_skipped = static_skipper(&settings, &static_q);

    let window_size = Vec2::from_array(window.state().render_size().map(|v| v as f32));

    utils::hierarchy_iter_depth_first_child_to_parent(&hierarchy_q, |parent, children| {
        if is_skipped(parent) {
            return;
        }
        let Some((&local_rect, align_c)) = local_rect_q.get(parent) else {
            return;
        };
        let Some(&parent_global_rect) = global_rect_q.get(parent) else {
            return;
        };

        let mut child_based_scale = if local_rect.scale.as_array().iter().all(|v| v.is_some()) {
            Vec2::splat(0.0)
        } else {
            let mut max = Vec2::splat(0.0);
            let mut sum = Vec2::splat(0.0);
            let mut count = 0;

            for &child in children {
                let Some(child_transform) = global_rect_q.get(child) else {
                    continue;
                };

                count += 1;
                max = max.zip_copied(child_transform.scale, f32::max);
                sum += child_transform.scale;
            }

            let uival_into_px = |v: UiVal| -> Vec2<f32> { v.into_px(parent_global_rect.scale, window_size) };

            if let Some(align_c) = align_c {
                let gaps_count = count.max(1) - 1;
                let total_gap = match align_c.spacing {
                    UiSpacing::Chunk => uival_into_px(align_c.min_gap) * gaps_count as f32,
                    UiSpacing::SpaceBetween => uival_into_px(align_c.min_gap) * gaps_count as f32,
                    UiSpacing::SpaceAround => uival_into_px(align_c.min_gap) * (gaps_count + 1) as f32,
                    UiSpacing::SpaceEvenly => uival_into_px(align_c.min_gap) * (gaps_count + 2) as f32,
                };
                sum += total_gap;
            }

            match align_c.map(|a| a.direction) {
                None => max,
                Some(UiDirection::Horizontal) => Vec2::new(sum.x, max.y),
                Some(UiDirection::Vertical) => Vec2::new(max.x, sum.y),
            }
        };

        let Some(global_rect) = global_rect_q.get_mut(parent) else {
            return;
        };

        for (i, s) in local_rect.scale.as_array().iter().enumerate() {
            if s.is_some() {
                child_based_scale[i] = global_rect.scale[i];
            }
        }

        global_rect.scale = child_based_scale;
    });
}

// - Calculate GlobalRectComponent from LocalRectComponent and child-parent relation with tree-ordering from a root parent to all the child leaves.
pub fn calculate_global_rect_scale_parent_based(
    window: Res<WindowResource>,
    hierarchy_q: WorldQuery<(EntityId, Option<&ChildComponent>, Option<&ParentComponent>), WithFilter<GlobalRectComponent>>,
    local_rect_q: WorldQuery<&LocalRectComponent>,
    mut global_rect_q: WorldQuery<&mut GlobalRectComponent>,
    settings: Option<Res<TransformSettingsResource>>,
    static_q: WorldQuery<&StaticComponent>,
) {
    let is_skipped = static_skipper(&settings, &static_q);

    let window_size: [u32; 2] = window.state().render_size();
    let window_size = Vec2::from_array(window_size.map(|v| v as f32));

    utils::hierarchy_iter_depth_first_parent_to_child(&hierarchy_q, None, |parent, children, _: Option<&()>| {
        if children.is_empty() {
            return None;
        }

        for &ent in children {
            if is_skipped(ent) {
                continue;
            }
            let parent_global_rect = global_rect_q.get(parent).copied().unwrap_or(GlobalRectComponent {
                center: window_size * 0.5,
                scale: window_size,
                z: 0.0,
            });

            let Some(local_rect) = local_rect_q.get(ent) else {
                continue;
            };
            let Some(global_rect) = global_rect_q.get_mut(ent) else {
                continue;
            };

            let parent_min = parent_global_rect.center - parent_global_rect.scale * 0.5;
            let parent_max = parent_global_rect.center + parent_global_rect.scale * 0.5;

            let ui_val_to_px = |v: UiVal| -> Vec2<f32> { v.into_px(parent_global_rect.scale, window_size) };

            let parent_min = parent_min + Vec2::from_fn(|i| ui_val_to_px(local_rect.parent_padding_min[i])[i]);
            let parent_max = parent_max - Vec2::from_fn(|i| ui_val_to_px(local_rect.parent_padding_max[i])[i]);

            let padded_parent_scale = parent_max - parent_min;

            let ui_val_to_px = |v: UiVal| -> Vec2<f32> { v.into_px(padded_parent_scale, window_size) };

            let final_scale = Vec2::from_fn(|i| {
                local_rect.scale[i]
                    .into_option()
                    .map(|v| ui_val_to_px(v)[i])
                    .unwrap_or(global_rect.scale[i])
            });

            let anchored_pos = parent_min.lerp_separately(parent_max, local_rect.anchor);
            let offset_pos = anchored_pos + Vec2::from_fn(|i| ui_val_to_px(local_rect.offset[i])[i]);
            let pivoted_center = offset_pos + final_scale * (Vec2::splat(0.5) - local_rect.pivot);

            global_rect.scale = final_scale;
            global_rect.z = parent_global_rect.z + local_rect.z;
            global_rect.center = pivoted_center;
        }

        None
    });
}

pub fn calculate_global_rect_pos(
    window: Res<WindowResource>,
    hierarchy_q: WorldQuery<(EntityId, Option<&ChildComponent>, Option<&ParentComponent>), WithFilter<GlobalRectComponent>>,
    local_rect_q: WorldQuery<&LocalRectComponent>,
    align_q: WorldQuery<&RectChildAlignComponent>,
    mut global_rect_q: WorldQuery<&mut GlobalRectComponent>,
    settings: Option<Res<TransformSettingsResource>>,
    static_q: WorldQuery<&StaticComponent>,
) {
    let is_skipped = static_skipper(&settings, &static_q);

    let window_size = Vec2::from_array(window.state().render_size().map(|v| v as f32));

    utils::hierarchy_iter_depth_first_parent_to_child(&hierarchy_q, None, |parent, children, _: Option<&()>| {
        if children.is_empty() {
            return None;
        }

        let align_data = 'switch: {
            let Some(align_c) = align_q.get(parent) else {
                break 'switch None;
            };

            let Some(&parent_global_c) = global_rect_q.get(parent) else {
                break 'switch None;
            };

            Some((align_c, parent_global_c))
        };

        match align_data {
            None => {
                for &ent in children {
                    if is_skipped(ent) {
                        continue;
                    }
                    let parent_global_rect = global_rect_q.get(parent).copied().unwrap_or(GlobalRectComponent {
                        center: window_size * 0.5,
                        scale: window_size,
                        z: 0.0,
                    });

                    let Some(local_rect) = local_rect_q.get(ent) else {
                        continue;
                    };
                    let Some(global_rect) = global_rect_q.get_mut(ent) else {
                        continue;
                    };

                    let parent_min = parent_global_rect.center - parent_global_rect.scale * 0.5;
                    let parent_max = parent_global_rect.center + parent_global_rect.scale * 0.5;

                    let ui_val_to_px = |v: UiVal| -> Vec2<f32> { v.into_px(parent_global_rect.scale, window_size) };

                    let parent_min = parent_min + Vec2::from_fn(|i| ui_val_to_px(local_rect.parent_padding_min[i])[i]);
                    let parent_max = parent_max - Vec2::from_fn(|i| ui_val_to_px(local_rect.parent_padding_max[i])[i]);

                    let padded_parent_scale = parent_max - parent_min;

                    let ui_val_to_px = |v: UiVal| -> Vec2<f32> { v.into_px(padded_parent_scale, window_size) };

                    let anchored_pos = parent_min.lerp_separately(parent_max, local_rect.anchor);
                    let offset_pos = anchored_pos + Vec2::from_fn(|i| ui_val_to_px(local_rect.offset[i])[i]);
                    let pivoted_center = offset_pos + global_rect.scale * (Vec2::splat(0.5) - local_rect.pivot);

                    global_rect.z = parent_global_rect.z + local_rect.z;
                    global_rect.center = pivoted_center;
                }
            }
            Some((align_c, parent_global_c)) => {
                let dir_axis = align_c.direction.to_axis_idx();
                let dir_perp_axis = 1 - dir_axis;

                let mut children_count = 0;
                let mut children_scale = Vec2::<f32>::splat(0.0);

                for &child in children {
                    let Some(child_global_c) = global_rect_q.get_mut(child) else {
                        continue;
                    };

                    children_count += 1;
                    children_scale[dir_axis] += child_global_c.scale[dir_axis];
                    children_scale[dir_perp_axis] = children_scale[dir_perp_axis].max(child_global_c.scale[dir_perp_axis]);
                }

                let gaps_count = children_count - 1;

                let uival_into_px = |v: UiVal| -> Vec2<f32> { v.into_px(parent_global_c.scale, window_size) };

                let children_scale_with_gaps;
                let gap;
                let pre_gap;

                match align_c.spacing {
                    UiSpacing::Chunk => {
                        let mut final_scale = children_scale;
                        final_scale[dir_axis] += uival_into_px(align_c.min_gap)[dir_axis] * gaps_count as f32;

                        children_scale_with_gaps = final_scale;
                        gap = uival_into_px(align_c.min_gap)[dir_axis];
                        pre_gap = 0.0;
                    }
                    UiSpacing::SpaceBetween => {
                        let mut final_scale = children_scale;
                        final_scale[dir_axis] += uival_into_px(align_c.min_gap)[dir_axis] * gaps_count as f32;
                        final_scale[dir_axis] = final_scale[dir_axis].max(parent_global_c.scale[dir_axis]);

                        children_scale_with_gaps = final_scale;
                        gap = (final_scale[dir_axis] - children_scale[dir_axis]) / gaps_count as f32;
                        pre_gap = 0.0;
                    }
                    UiSpacing::SpaceAround => {
                        let mut final_scale = children_scale;
                        final_scale[dir_axis] += uival_into_px(align_c.min_gap)[dir_axis] * (gaps_count + 1) as f32;
                        final_scale[dir_axis] = final_scale[dir_axis].max(parent_global_c.scale[dir_axis]);

                        children_scale_with_gaps = final_scale;
                        gap = (final_scale[dir_axis] - children_scale[dir_axis]) / (gaps_count + 1) as f32;
                        pre_gap = gap * 0.5;
                    }
                    UiSpacing::SpaceEvenly => {
                        let mut final_scale = children_scale;
                        final_scale[dir_axis] += uival_into_px(align_c.min_gap)[dir_axis] * (gaps_count + 2) as f32;
                        final_scale[dir_axis] = final_scale[dir_axis].max(parent_global_c.scale[dir_axis]);

                        children_scale_with_gaps = final_scale;
                        gap = (final_scale[dir_axis] - children_scale[dir_axis]) / (gaps_count + 2) as f32;
                        pre_gap = gap;
                    }
                }

                let children_center_dir = parent_global_c.center[dir_axis]
                    + (children_scale_with_gaps[dir_axis] - parent_global_c.scale[dir_axis]) * (0.5 - align_c.anchor[dir_axis]);
                let children_start_dir = children_center_dir - children_scale_with_gaps[dir_axis] * 0.5;

                let mut child_start_dir = children_start_dir + pre_gap;

                for &child in children {
                    let is_child_skipped = is_skipped(child);
                    let Some(child_global_c) = global_rect_q.get_mut(child) else {
                        continue;
                    };

                    if is_child_skipped {
                        child_start_dir += child_global_c.scale[dir_axis] + gap;
                        continue;
                    }

                    let child_center_perp_dir = parent_global_c.center[dir_perp_axis]
                        + (child_global_c.scale[dir_perp_axis] - parent_global_c.scale[dir_perp_axis])
                            * (0.5 - align_c.anchor[dir_perp_axis]);

                    child_global_c.center[dir_axis] = child_start_dir + child_global_c.scale[dir_axis] * 0.5;
                    child_global_c.center[dir_perp_axis] = child_center_perp_dir;

                    let local_z = local_rect_q.get(child).map(|l| l.z).unwrap_or(0.0);
                    child_global_c.z = parent_global_c.z + local_z;

                    child_start_dir += child_global_c.scale[dir_axis] + gap;
                }
            }
        }

        None
    });
}

pub fn calculate_global_disabled(world: WorldDataMut) {
    // todo: optimize

    let (res, mut ec, _) = world.into_tuple_mut();
    let skips_static = TransformSettingsResource::skips_static(res.as_ref().get::<TransformSettingsResource>());

    let mut to_add = Vec::new();
    let mut to_remove = Vec::new();

    {
        let is_skipped = |ent| skips_static && ec.get_component::<StaticComponent>(ent).is_some();
        let is_globally_disabled = |ent| ec.get_component::<GlobalDisabledComponent>(ent).is_some();

        let hierarchy_q = ec.query_filtered::<(EntityId, Option<&ChildComponent>, Option<&ParentComponent>), OrFilter<(
            WithFilter<ParentComponent>,
            WithFilter<ChildComponent>,
            WithFilter<LocalDisabledComponent>,
        )>>();

        let mut disabled = HashMap::<EntityId, bool>::new();
        utils::hierarchy_iter_depth_first_parent_to_child(&hierarchy_q, None, |parent, children, _: Option<&()>| {
            let is_parent_disabled = disabled.get(&parent).copied().unwrap_or(false);

            for &ent in children {
                let is_disabled = if is_skipped(ent) {
                    is_globally_disabled(ent)
                } else {
                    let is_disabled = is_parent_disabled || ec.get_component::<LocalDisabledComponent>(ent).is_some();
                    match (is_disabled, is_globally_disabled(ent)) {
                        (true, false) => to_add.push(ent),
                        (false, true) => to_remove.push(ent),
                        _ => {}
                    }
                    is_disabled
                };
                disabled.insert(ent, is_disabled);
            }

            None
        });

        // stale markers outside the hierarchy walk
        to_remove.extend(
            ec.query_filtered::<EntityId, WithFilter<GlobalDisabledComponent>>()
                .iter()
                .filter(|&ent| !disabled.contains_key(&ent) && !is_skipped(ent)),
        );
    }

    for ent in to_add {
        let _ = ec.add_component(ent, GlobalDisabledComponent);
    }
    for ent in to_remove {
        ec.remove_component::<GlobalDisabledComponent>(ent);
    }
}
