use crate::{
    SYSTEM_GROUP,
    components::ProjectWindowEntryComponent,
    features::{
        asset_serialization::get_asset_type,
        hierarchy_drag::HierarchyDropTarget,
        inspector_window::data::{HierarchyWindowEntryComponent, OpenProjectResource},
        project_window_selection::get_asset_key,
        ui_interaction::{ButtonComponent, check_ui_interaction_system},
        world_preload::SimulatedWorldResource,
    },
    theme::{self, PAL},
    *,
};

const DRAG_THRESHOLD: f32 = 4.0;
const GHOST_OFFSET: Vec2<f32> = Vec2::new(14.0, 6.0);
const GHOST_ALPHA: f32 = 0.85;

pub fn register_feature(ctx: FeatureInitCtx) {
    let FeatureInitCtx {
        mut data, mut behavior, ..
    } = ctx;
    data.resources_mut().insert(DragResource::default());

    let mut update = behavior.get_mut(Schedule::Update);

    update
        .group(SYSTEM_GROUP)
        .insert_child_system(update_drag_system)
        .insert_child_system(update_drag_ghost_system);

    update
        .order_system(check_ui_interaction_system)
        .before_system(update_drag_system)
        .before_system(update_drag_ghost_system);
}

#[derive(Clone, Debug)]
pub enum DragSource {
    Entity(EntityId),
    // `spawnable` is set for prefab assets, which can be dropped into the hierarchy
    ProjectEntry {
        path: ProjectPath,
        spawnable: Option<(String, AssetType)>,
    },
}

#[derive(Clone, PartialEq, Debug)]
pub enum DropTarget {
    Hierarchy(HierarchyDropTarget),
    ProjectDir(ProjectPath),
}

// target systems recompute `drop` every frame while dragging; `released` holds the drop for the frame the mouse is released
#[derive(Resource, Default)]
pub struct DragResource {
    candidate: Option<(DragSource, Vec2<f32>)>,
    label: String,
    is_dragging: bool,
    pub drop: Option<DropTarget>,
    pub released: Option<(DragSource, DropTarget)>,
    ghost: Option<EntityId>,
}

impl DragResource {
    pub fn dragged(&self) -> Option<&DragSource> {
        self.candidate.as_ref().filter(|_| self.is_dragging).map(|(source, _)| source)
    }
}

pub fn update_drag_system(
    input: Res<InputResource>,
    entry_q: WorldQuery<(&HierarchyWindowEntryComponent, &ButtonComponent)>,
    project_entry_q: WorldQuery<(&ProjectWindowEntryComponent, &ButtonComponent)>,
    open_project: Res<OpenProjectResource>,
    simulated_world: Res<SimulatedWorldResource>,
    mut drag: ResMut<DragResource>,
) {
    drag.released = None;

    let mouse = Vec2::from_array(input.mouse.position.map(|v| v as f32));

    if let Some((entry_c, _)) = entry_q.iter().find(|(_, b)| b.was_clicked_this_frame) {
        drag.candidate = Some((DragSource::Entity(entry_c.simulated_entity), mouse));
        drag.label = simulated_world
            .0
            .as_ref()
            .map(|w| entity_label(w.data.as_ref().entities(), entry_c.simulated_entity))
            .unwrap_or_default();
        drag.is_dragging = false;
        drag.drop = None;
    } else if let Some((entry_c, _)) = project_entry_q.iter().find(|(_, b)| b.was_clicked_this_frame) {
        let spawnable = get_asset_key(&entry_c.path, &open_project).and_then(|asset_key| {
            let asset_type = get_asset_type(simulated_world.0.as_ref()?.data.as_ref().resources(), &asset_key)?;
            matches!(asset_type, AssetType::Prefab | AssetType::MultiPrefab).then_some((asset_key, asset_type))
        });

        let source = DragSource::ProjectEntry {
            path: entry_c.path.clone(),
            spawnable,
        };
        drag.candidate = Some((source, mouse));
        drag.label = entry_c.path.file_name().unwrap_or_default().to_string();
        drag.is_dragging = false;
        drag.drop = None;
    }

    return_if_not!(Some((source, press_pos)) = drag.candidate.clone());

    if !input.mouse.is_pressed(MouseButton::Left) {
        let drop = drag.drop.take().filter(|_| drag.is_dragging);
        drag.candidate = None;
        drag.is_dragging = false;
        drag.released = drop.map(|drop| (source, drop));
        return;
    }

    drag.drop = None;

    if !drag.is_dragging {
        let delta = mouse - press_pos;
        drag.is_dragging = delta.x * delta.x + delta.y * delta.y > DRAG_THRESHOLD * DRAG_THRESHOLD;
    }
}

fn entity_label(sim_ent: EntitiesHolderRef, entity: EntityId) -> String {
    sim_ent
        .get_component::<NameComponent>(entity)
        .map(|n| n.0.as_str().to_string())
        .unwrap_or_else(|| format!("Entity {}", sim_ent.encode_entity_as_id(entity)))
}

pub fn update_drag_ghost_system(
    input: Res<InputResource>,
    assets: Res<StandardAssetsResource>,
    fonts: Res<AssetStorageResource<Font>>,
    mut drag: ResMut<DragResource>,
    mut ent: EntitiesHolderMut,
) {
    if drag.dragged().is_none() {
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
