use aphyn::*;

use crate::{
    SYSTEM_GROUP,
    features::{
        generic_dropdown::GenericDropdownResource,
        input_field::{
            InputFieldComponent, InputFieldTextChangedEvent, apply_input_field_context_menu_system,
            update_selected_input_field_text_system,
        },
        scene_window::{SimulatedViewTarget, ViewCamera, is_enabled, render_simulated_view, view_size},
        ui_interaction::{ButtonComponent, HoverAreaComponent, check_ui_interaction_system},
        world_preload::{SimulatedWorldResource, tick_simulated_world_system},
    },
    theme::PAL,
};

pub const RESOLUTION_PRESETS: [[usize; 2]; 4] = [[1920, 1080], [1280, 720], [640, 360], [320, 180]];
pub const DEFAULT_CUSTOM_RESOLUTION: [usize; 2] = [640, 360];

pub fn register_feature(ctx: FeatureInitCtx) {
    let FeatureInitCtx {
        mut data, mut behavior, ..
    } = ctx;
    data.resources_mut().insert(GameViewResource::default());
    data.resources_mut().insert(GameViewFocusResource::default());
    data.resources_mut().insert(GameResolutionResource::default());

    let mut update = behavior.get_mut(Schedule::Update);

    update
        .group(SYSTEM_GROUP)
        .insert_child_system(click_game_resolution_buttons_system)
        .insert_child_system(apply_game_resolution_field_text_system)
        .insert_child_system(update_game_resolution_toolbar_system)
        .insert_child_system(forward_game_input_system)
        .insert_child_system(render_game_window_system);

    update
        .order_system(check_ui_interaction_system)
        .before_system(forward_game_input_system)
        .before_system(tick_simulated_world_system)
        .before_system(render_game_window_system);

    update
        .order_system(check_ui_interaction_system)
        .before_system(click_game_resolution_buttons_system)
        .before_system(update_game_resolution_toolbar_system)
        .before_system(render_game_window_system);

    update
        .order_system(update_selected_input_field_text_system)
        .before_system(apply_game_resolution_field_text_system);

    update
        .order_system(apply_input_field_context_menu_system)
        .before_system(apply_game_resolution_field_text_system);

    update
        .order_system(apply_game_resolution_field_text_system)
        .before_system(update_game_resolution_toolbar_system)
        .before_system(forward_game_input_system)
        .before_system(render_game_window_system);
}

#[derive(Component, Default, Debug)]
pub struct GameViewImageComponent;

#[derive(Component, Default, Debug)]
pub struct GameViewFrameComponent;

#[derive(Component, Default, Debug)]
pub struct GameResolutionButtonComponent;

#[derive(Component, Default, Debug)]
pub struct GameInterpolateButtonComponent;

#[derive(Component, Default, Debug)]
pub struct GameResolutionFieldsComponent;

#[derive(Component, Debug)]
pub struct GameResolutionFieldComponent {
    pub axis: usize,
}

#[derive(Resource, Default)]
pub struct GameViewResource(pub SimulatedViewTarget);

#[derive(Resource, Default)]
pub struct GameViewFocusResource {
    pub is_focused: bool,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, Default)]
pub enum GameResolutionMode {
    #[default]
    Native,
    Preset(usize),
    Custom,
}

#[derive(Resource)]
pub struct GameResolutionResource {
    pub mode: GameResolutionMode,
    pub custom_size: [usize; 2],
    pub should_interpolate: bool,
    dropdown_id: u64,
}

impl Default for GameResolutionResource {
    fn default() -> Self {
        Self {
            mode: GameResolutionMode::Native,
            custom_size: DEFAULT_CUSTOM_RESOLUTION,
            should_interpolate: false,
            dropdown_id: 0,
        }
    }
}

impl GameResolutionResource {
    pub fn resolution(&self) -> RenderResolution {
        match self.mode {
            GameResolutionMode::Native => RenderResolution::Native,
            GameResolutionMode::Preset(idx) => RenderResolution::Custom(RESOLUTION_PRESETS[idx]),
            GameResolutionMode::Custom => RenderResolution::Custom(self.custom_size),
        }
    }

    pub fn render_size(&self, view_rect_c: &GlobalRectComponent) -> [u32; 2] {
        self.resolution().resolve(view_size(view_rect_c))
    }

    fn label(&self) -> String {
        match self.mode {
            GameResolutionMode::Native => "Native".into(),
            GameResolutionMode::Preset(idx) => format!("{}x{}", RESOLUTION_PRESETS[idx][0], RESOLUTION_PRESETS[idx][1]),
            GameResolutionMode::Custom => "Custom".into(),
        }
    }

    fn filter(&self) -> FilterMode {
        match self.should_interpolate {
            true => FilterMode::Linear,
            false => FilterMode::Nearest,
        }
    }
}

// the letterboxed frame inside the view rect, in window pixels
fn frame_rect(resolution_res: &GameResolutionResource, view_rect_c: &GlobalRectComponent) -> (Vec2<f32>, Vec2<f32>) {
    let (offset, size) = letterbox(resolution_res.render_size(view_rect_c), view_rect_c.scale.into_array());
    let view_min = view_rect_c.center - view_rect_c.scale * 0.5;
    (view_min + Vec2::from_array(offset), Vec2::from_array(size))
}

fn click_game_resolution_buttons_system(
    input: Res<InputResource>,
    resolution_button_q: WorldQuery<&ButtonComponent, WithFilter<GameResolutionButtonComponent>>,
    interpolate_button_q: WorldQuery<&ButtonComponent, WithFilter<GameInterpolateButtonComponent>>,
    mut generic_dropdown_res: ResMut<GenericDropdownResource>,
    mut resolution_res: ResMut<GameResolutionResource>,
) {
    let res = &mut *resolution_res;

    if let Some(idx) = generic_dropdown_res.take_selected(&mut res.dropdown_id) {
        let idx = idx as usize;
        res.mode = match idx {
            0 => GameResolutionMode::Native,
            idx if idx <= RESOLUTION_PRESETS.len() => GameResolutionMode::Preset(idx - 1),
            _ => GameResolutionMode::Custom,
        };
    }

    if resolution_button_q.iter().any(|button_c| button_c.was_clicked_this_frame) {
        let variants = std::iter::once("Native".to_string())
            .chain(RESOLUTION_PRESETS.iter().map(|[w, h]| format!("{w}x{h}")))
            .chain(std::iter::once("Custom".to_string()))
            .map(|v| FfiString::from(v.as_str()))
            .collect();
        let position = Vec2::from_array(input.mouse.position.map(|v| v as f32));
        res.dropdown_id = generic_dropdown_res.request(variants, position);
    }

    if interpolate_button_q.iter().any(|button_c| button_c.was_clicked_this_frame) {
        res.should_interpolate = !res.should_interpolate;
    }
}

fn apply_game_resolution_field_text_system(
    text_changed_evt: Evt<InputFieldTextChangedEvent>,
    field_q: WorldQuery<(&InputFieldComponent, &GameResolutionFieldComponent)>,
    text_q: WorldQuery<&TextComponent>,
    mut resolution_res: ResMut<GameResolutionResource>,
) {
    for evt in text_changed_evt.iter() {
        continue_if_not!(Some((input_field_c, field_c)) = field_q.get(evt.input_field));
        continue_if_not!(Some(text_c) = text_q.get(input_field_c.text));
        continue_if_not!(Ok(value) = text_c.text.as_str().trim().parse::<usize>());
        continue_if!(value == 0);

        resolution_res.custom_size[field_c.axis] = value;
    }
}

fn update_game_resolution_toolbar_system(mut ent: EntitiesHolderMut, resolution_res: Res<GameResolutionResource>) {
    let label = resolution_res.label();

    let resolution_buttons = ent
        .query_filtered::<EntityId, WithFilter<GameResolutionButtonComponent>>()
        .iter()
        .collect::<Vec<_>>();
    for ent_button in resolution_buttons {
        let ent_text = ent
            .get_component::<ParentComponent>(ent_button)
            .and_then(|p| p.children().first().copied());
        if let Some(text_c) = ent_text.and_then(|e| ent.get_component_mut::<TextComponent>(e))
            && text_c.text.as_str() != label
        {
            text_c.text = label.as_str().into();
        }
    }

    for image_c in ent
        .query_filtered_mut::<&mut ImageComponent, WithFilter<GameInterpolateButtonComponent>>()
        .iter_mut()
    {
        image_c.color = match resolution_res.should_interpolate {
            true => PAL.accent,
            false => PAL.surface_raised,
        };
    }

    let fields = ent
        .query_filtered::<EntityId, WithFilter<GameResolutionFieldsComponent>>()
        .iter()
        .collect::<Vec<_>>();
    for ent_fields in fields {
        set_locally_disabled(ent.as_mut(), ent_fields, resolution_res.mode != GameResolutionMode::Custom);
    }

    let frames = ent
        .query_filtered::<(EntityId, &ChildComponent), WithFilter<GameViewFrameComponent>>()
        .iter()
        .map(|(ent_frame, child_c)| (ent_frame, child_c.parent()))
        .collect::<Vec<_>>();
    for (ent_frame, ent_image) in frames {
        continue_if_not!(Some(image_rect_c) = ent.get_component::<GlobalRectComponent>(ent_image));
        let (offset, size) = letterbox(resolution_res.render_size(image_rect_c), image_rect_c.scale.into_array());

        continue_if_not!(Some(rect_c) = ent.get_component_mut::<LocalRectComponent>(ent_frame));
        rect_c.offset = Vec2::new(UiVal::px(offset[0]), UiVal::px(offset[1]));
        rect_c.scale = Vec2::new(UiVal::px(size[0]).into(), UiVal::px(size[1]).into());
    }
}

fn forward_game_input_system(
    input: Res<InputResource>,
    resolution_res: Res<GameResolutionResource>,
    mut focus_res: ResMut<GameViewFocusResource>,
    mut simulated_world: ResMut<SimulatedWorldResource>,
    image_q: WorldQuery<
        (&GlobalRectComponent, &HoverAreaComponent, Option<&GlobalDisabledComponent>),
        WithFilter<GameViewImageComponent>,
    >,
) {
    let image = image_q
        .iter()
        .find(|(_, _, d)| is_enabled(*d))
        .map(|(rect_c, hover_c, _)| (rect_c, hover_c));

    let is_any_just_pressed = [MouseButton::Left, MouseButton::Right, MouseButton::Middle]
        .into_iter()
        .any(|b| input.mouse.is_just_pressed(b));

    if is_any_just_pressed {
        focus_res.is_focused = image.is_some_and(|(_, hover_c)| hover_c.is_hovered);
    }

    if !simulated_world.is_playing() || image.is_none() {
        focus_res.is_focused = false;
    }

    return_if_not!(Some(simulated_world) = &mut simulated_world.0);
    return_if_not!(
        Some(sim_input) = simulated_world
            .data
            .as_mut()
            .into_resources_mut()
            .into_get_mut::<InputResource>()
    );

    *sim_input = match image.filter(|_| focus_res.is_focused) {
        Some((rect_c, _)) => {
            let render_size = resolution_res.render_size(rect_c);
            let (min, size) = frame_rect(&resolution_res, rect_c);
            let mut game_input = input.clone();
            game_input.mouse.position = std::array::from_fn(|i| {
                (game_input.mouse.position[i] - min[i] as f64) * render_size[i] as f64 / (size[i] as f64).max(f64::EPSILON)
            });
            game_input
        }
        None => InputResource::default(),
    };
}

pub fn render_game_window_system(
    render_api: Res<RenderApiResource>,
    resolution_res: Res<GameResolutionResource>,
    mut view_res: ResMut<GameViewResource>,
    mut simulated_world: ResMut<SimulatedWorldResource>,
    mut textures: ResMut<AssetStorageResource<StandardTexture>>,
    templates: Res<AssetStorageResource<MaterialTemplate>>,
    shaders: Res<AssetStorageResource<Shader>>,
    mut materials: ResMut<AssetStorageResource<Material>>,
    image_q: WorldQuery<
        (&GlobalRectComponent, &ParentComponent, Option<&GlobalDisabledComponent>),
        WithFilter<GameViewImageComponent>,
    >,
    mut frame_q: WorldQuery<&mut MaterialComponent, WithFilter<GameViewFrameComponent>>,
) {
    return_if_not!(Some((simulated_world, thread_pool)) = simulated_world.world_and_thread_pool());
    return_if_not!(Some((rect_c, parent_c, _)) = image_q.iter().find(|(_, _, d)| is_enabled(*d)));
    return_if_not!(
        Some(&ent_frame) = parent_c
            .children()
            .iter()
            .find(|ent_child| frame_q.get(**ent_child).is_some())
    );
    return_if_not!(Some(material_c) = frame_q.get_mut(ent_frame));

    let camera = simulated_world
        .data
        .as_ref()
        .entities()
        .query::<(&GlobalTransform, &CameraComponent)>()
        .iter()
        .next()
        .map(|(transform, camera_c)| ViewCamera {
            position: transform.position,
            scale_rotation: transform.scale_rotation,
            camera: camera_c.0,
            light: None,
            ambient_light: None,
            clear_color: None,
        });

    render_simulated_view(
        &render_api,
        &mut view_res.0,
        &mut textures,
        &mut materials,
        &templates,
        &shaders,
        resolution_res.render_size(rect_c),
        resolution_res.filter(),
        material_c,
        &mut simulated_world.data,
        &mut simulated_world.render,
        camera,
        thread_pool,
        simulated_world.profiler.as_ref(),
    );
}
