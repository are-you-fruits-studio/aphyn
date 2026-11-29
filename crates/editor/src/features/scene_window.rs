use std::time::{Duration, Instant};

use aphyn::*;

use crate::{
    SYSTEM_GROUP,
    features::{
        game_window::{GameResolutionResource, GameViewImageComponent},
        inspector_window::{
            data::{HierarchyWindowEntryComponent, InspectedEntityResource},
            systems::update_hierarchy_window_system,
        },
        scene_light::SceneLightResource,
        scroll::WHEEL_LINE_PIXELS,
        transform_gizmo::{TransformGizmoMeshResource, TransformGizmoResource, build_transform_gizmo_mesh},
        ui_interaction::{ButtonClickEvent, DOUBLE_CLICK_INTERVAL, HoverAreaComponent, check_ui_interaction_system},
        world_preload::{SimulatedWorldResource, preload_assets_into_simulated_world_system, tick_simulated_world_system},
    },
    theme::PAL,
};

const DEFAULT_MOVE_SPEED: f32 = 5.0;
const MIN_MOVE_SPEED: f32 = 0.1;
const MAX_MOVE_SPEED: f32 = 500.0;
const SPEED_STEP: f32 = 1.2;
const SPEED_OVERLAY_DURATION: Duration = Duration::from_secs(1);
const LOOK_SENSITIVITY: f32 = 0.004;
const PITCH_LIMIT: f32 = 89.0_f32.to_radians();
const FOCUS_DISTANCE_SCALE: f32 = 3.0;
const FOCUS_MIN_DISTANCE: f32 = 2.0;

pub fn register_feature(ctx: FeatureInitCtx) {
    let FeatureInitCtx {
        mut data, mut behavior, ..
    } = ctx;
    data.resources_mut().insert(SceneCameraResource::default());
    data.resources_mut().insert(SceneViewResource::default());
    data.resources_mut().insert(HierarchyDoubleClickResource::default());

    let mut update = behavior.get_mut(Schedule::Update);

    update
        .group(SYSTEM_GROUP)
        .insert_child_system(control_scene_camera_system)
        .insert_child_system(update_scene_speed_overlay_system)
        .insert_child_system(focus_scene_camera_on_entity_system)
        .insert_child_system(sync_simulated_window_system)
        .insert_child_system(render_scene_window_system);

    update
        .order_system(preload_assets_into_simulated_world_system)
        .before_system(sync_simulated_window_system)
        .before_system(tick_simulated_world_system);

    update
        .order_system(check_ui_interaction_system)
        .before_system(control_scene_camera_system)
        .before_system(render_scene_window_system);

    update
        .order_system(tick_simulated_world_system)
        .before_system(render_scene_window_system);

    update
        .order_system(control_scene_camera_system)
        .before_system(focus_scene_camera_on_entity_system)
        .before_system(render_scene_window_system);

    update
        .order_system(focus_scene_camera_on_entity_system)
        .before_system(update_hierarchy_window_system);

    update
        .order_system(control_scene_camera_system)
        .before_system(update_scene_speed_overlay_system);
}

#[derive(Component, Default, Debug)]
pub struct SceneViewImageComponent;

#[derive(Component, Debug)]
pub struct SceneSpeedOverlayComponent {
    pub text: EntityId,
}

#[derive(Resource)]
pub struct SceneCameraResource {
    pub position: Vec3<f32>,
    pub yaw: f32,
    pub pitch: f32,
    pub camera: Camera,
    pub is_controlling: bool,
    pub last_mouse_pos: Vec2<f32>,
    pub last_tick: Instant,
    pub move_speed: f32,
    pub speed_changed_at: Option<Instant>,
}

impl SceneCameraResource {
    pub fn scale_rotation(&self) -> Mat3x3<f32> {
        Mat3x3::rotation_y(self.yaw as f64) * Mat3x3::rotation_x(self.pitch as f64)
    }
}

impl Default for SceneCameraResource {
    fn default() -> Self {
        Self {
            position: Vec3::new(0.0, 0.0, -5.0),
            yaw: 0.0,
            pitch: 0.0,
            camera: Camera {
                near: 0.1,
                far: 1_000.0,
                projection: CameraProjection::Perspective {
                    fov: 90_f32.to_radians(),
                },
            },
            is_controlling: false,
            last_mouse_pos: Vec2::splat(0.0),
            last_tick: Instant::now(),
            move_speed: DEFAULT_MOVE_SPEED,
            speed_changed_at: None,
        }
    }
}

// todo: maybe replace with already existing ui_interaction double-click functionality?
#[derive(Resource, Default)]
pub struct HierarchyDoubleClickResource {
    pub last_click: Option<(EntityId, Instant)>,
}

#[derive(Default)]
pub struct SimulatedViewTarget {
    pub texture: Option<AssetHandle<StandardTexture>>,
    pub material: Option<AssetHandle<Material>>,
    pub size: [u32; 2],
    pub filter: FilterMode,
}

#[derive(Resource, Default)]
pub struct SceneViewResource(pub SimulatedViewTarget);

pub fn control_scene_camera_system(
    input: Res<InputResource>,
    mut camera_res: ResMut<SceneCameraResource>,
    image_q: WorldQuery<&HoverAreaComponent, WithFilter<SceneViewImageComponent>>,
) {
    let now = Instant::now();
    let dt = (now - camera_res.last_tick).as_secs_f32();
    camera_res.last_tick = now;

    let mouse_pos = Vec2::from_array(input.mouse.position.map(|v| v as f32));
    let mouse_delta = mouse_pos - camera_res.last_mouse_pos;
    camera_res.last_mouse_pos = mouse_pos;

    if input.mouse.is_just_pressed(MouseButton::Right) && image_q.iter().any(|hover_c| hover_c.is_hovered) {
        camera_res.is_controlling = true;
    }

    if !input.mouse.is_pressed(MouseButton::Right) {
        camera_res.is_controlling = false;
    }

    if !camera_res.is_controlling {
        return;
    }

    let wheel_notches = input.mouse.scroll_delta_lines[1] + input.mouse.scroll_delta_pixels[1] as f32 / WHEEL_LINE_PIXELS;
    if wheel_notches != 0.0 {
        camera_res.move_speed = (camera_res.move_speed * SPEED_STEP.powf(wheel_notches)).clamp(MIN_MOVE_SPEED, MAX_MOVE_SPEED);
        camera_res.speed_changed_at = Some(now);
    }

    camera_res.yaw += mouse_delta.x * LOOK_SENSITIVITY;
    camera_res.pitch = (camera_res.pitch + mouse_delta.y * LOOK_SENSITIVITY).clamp(-PITCH_LIMIT, PITCH_LIMIT);

    let axis = |positive: KeyCode, negative: KeyCode| {
        input.keyboard.is_pressed(positive) as i32 as f32 - input.keyboard.is_pressed(negative) as i32 as f32
    };

    let local_dir = Vec3::new(axis(KeyCode::KeyD, KeyCode::KeyA), 0.0, axis(KeyCode::KeyW, KeyCode::KeyS));
    let world_dir = camera_res.scale_rotation() * local_dir;

    let speed = camera_res.move_speed;
    camera_res.position += world_dir * (speed * dt);
}

fn update_scene_speed_overlay_system(mut world: WorldDataMut) {
    let Some(camera_res) = world.resources().get::<SceneCameraResource>() else {
        return;
    };
    let speed = camera_res.move_speed;
    let is_visible = camera_res
        .speed_changed_at
        .is_some_and(|t| t.elapsed() < SPEED_OVERLAY_DURATION);

    let overlays = world
        .entities()
        .query::<(&SceneSpeedOverlayComponent, EntityId)>()
        .iter()
        .map(|(overlay_c, ent)| (ent, overlay_c.text))
        .collect::<Vec<_>>();

    let text = match speed {
        s if s < 10.0 => format!("Speed: {s:.2}"),
        s if s < 100.0 => format!("Speed: {s:.1}"),
        s => format!("Speed: {s:.0}"),
    };

    let mut ec = world.entities_mut();
    for (ent_overlay, ent_text) in overlays {
        set_locally_disabled(ec.as_mut(), ent_overlay, !is_visible);
        if is_visible
            && let Some(text_c) = ec.get_component_mut::<TextComponent>(ent_text)
            && text_c.text.as_str() != text
        {
            text_c.text = text.as_str().into();
        }
    }
}

fn focus_scene_camera_on_entity_system(
    input: Res<InputResource>,
    click_evt: Evt<ButtonClickEvent>,
    entry_q: WorldQuery<&HierarchyWindowEntryComponent>,
    simulated_world: Res<SimulatedWorldResource>,
    mut double_click_res: ResMut<HierarchyDoubleClickResource>,
    mut camera_res: ResMut<SceneCameraResource>,
) {
    // hierarchy entries are respawned every frame, so double-clicks are tracked by the simulated entity
    let clicked_sim_ent = click_evt
        .iter()
        .find_map(|e| entry_q.get(e.entity))
        .map(|c| c.simulated_entity);

    let Some(sim_ent) = clicked_sim_ent else {
        if input.mouse.is_just_pressed(MouseButton::Left) {
            double_click_res.last_click = None;
        }
        return;
    };

    let now = Instant::now();
    let is_double_click = double_click_res
        .last_click
        .is_some_and(|(ent, time)| ent == sim_ent && now.duration_since(time) <= DOUBLE_CLICK_INTERVAL);

    double_click_res.last_click = if is_double_click { None } else { Some((sim_ent, now)) };

    return_if!(!is_double_click);
    return_if_not!(Some(simulated_world) = &simulated_world.0);
    return_if_not!(
        Some(transform) = simulated_world
            .data
            .as_ref()
            .entities()
            .get_component::<GlobalTransform>(sim_ent)
    );

    let scale = transform.scale_rotation.to_lossy_scale();
    let distance = (scale.x.max(scale.y).max(scale.z) * FOCUS_DISTANCE_SCALE).max(FOCUS_MIN_DISTANCE);
    let forward = (camera_res.scale_rotation() * Vec3::new(0.0, 0.0, 1.0)).normalized();

    camera_res.position = transform.position - forward * distance;
}

pub fn is_enabled(disabled_c: Option<&GlobalDisabledComponent>) -> bool {
    disabled_c.is_none()
}

fn sync_simulated_window_system(
    mut simulated_world: ResMut<SimulatedWorldResource>,
    resolution_res: Res<GameResolutionResource>,
    scene_image_q: WorldQuery<(&GlobalRectComponent, Option<&GlobalDisabledComponent>), WithFilter<SceneViewImageComponent>>,
    game_image_q: WorldQuery<(&GlobalRectComponent, Option<&GlobalDisabledComponent>), WithFilter<GameViewImageComponent>>,
) {
    let is_playing = simulated_world.is_playing();
    return_if_not!(Some(simulated_world) = &mut simulated_world.0);

    let game_view = game_image_q.iter().next().filter(|_| is_playing);
    let (resolution, should_interpolate) = match game_view {
        Some(_) => (resolution_res.resolution(), resolution_res.should_interpolate),
        None => (RenderResolution::Native, false),
    };
    let view = game_view.or_else(|| scene_image_q.iter().next());

    // a hidden view keeps the last size
    return_if_not!(Some((rect_c, disableable_c)) = view);
    return_if!(!is_enabled(disableable_c));

    let size = view_size(rect_c);
    let window_res = simulated_world
        .data
        .as_mut()
        .into_resources_mut()
        .into_get_mut::<WindowResource>()
        .unwrap();

    // window changes requested by the simulated game are dropped
    _ = WindowResource::take_changes(window_res);
    let state = WindowResource::state_mut(window_res);
    state.fullscreen = FullscreenState::Windowed;
    state.size = size;
    state.resolution = resolution;
    state.should_interpolate = should_interpolate;
}

pub fn view_size(rect_c: &GlobalRectComponent) -> [u32; 2] {
    rect_c.scale.map(|v| v.round().max(1.0) as u32).into_array()
}

pub fn render_scene_window_system(
    render_api: Res<RenderApiResource>,
    camera_res: Res<SceneCameraResource>,
    light_res: Res<SceneLightResource>,
    mut view_res: ResMut<SceneViewResource>,
    mut simulated_world: ResMut<SimulatedWorldResource>,
    mut textures: ResMut<AssetStorageResource<StandardTexture>>,
    templates: Res<AssetStorageResource<MaterialTemplate>>,
    shaders: Res<AssetStorageResource<Shader>>,
    mut materials: ResMut<AssetStorageResource<Material>>,
    mut image_q: WorldQuery<
        (&GlobalRectComponent, &mut MaterialComponent, Option<&GlobalDisabledComponent>),
        WithFilter<SceneViewImageComponent>,
    >,
    gizmo_res: Res<TransformGizmoResource>,
    inspected_entity: Res<InspectedEntityResource>,
) {
    return_if_not!(Some((simulated_world, thread_pool)) = simulated_world.world_and_thread_pool());
    return_if_not!(Some((rect_c, material_c, _)) = image_q.iter_mut().find(|(_, _, d)| is_enabled(*d)));

    let gizmo_mesh = build_transform_gizmo_mesh(
        &gizmo_res,
        inspected_entity.selected_entity,
        &camera_res,
        simulated_world.data.as_ref(),
        view_size(rect_c),
    );

    if let Some(gizmo_mesh) = gizmo_mesh {
        simulated_world.data.resources_mut().insert(gizmo_mesh);
    }

    let camera = ViewCamera {
        position: camera_res.position,
        scale_rotation: camera_res.scale_rotation(),
        camera: camera_res.camera,
        light: Some(light_res.default_light()),
        ambient_light: light_res.ambient_light(),
        clear_color: Some(PAL.bg_viewport),
    };

    render_simulated_view(
        &render_api,
        &mut view_res.0,
        &mut textures,
        &mut materials,
        &templates,
        &shaders,
        view_size(rect_c),
        FilterMode::Nearest,
        material_c,
        &mut simulated_world.data,
        &mut simulated_world.render,
        Some(camera),
        thread_pool,
        None,
    );

    simulated_world.data.resources_mut().remove::<TransformGizmoMeshResource>();
}

pub struct ViewCamera {
    pub position: Vec3<f32>,
    pub scale_rotation: Mat3x3<f32>,
    pub camera: Camera,
    pub light: Option<StandardLight>,
    pub ambient_light: Option<Vec3<f32>>,
    pub clear_color: Option<Vec4<f32>>,
}

pub fn render_simulated_view(
    render_api: &RenderApiResource,
    view: &mut SimulatedViewTarget,
    textures: &mut AssetStorageResource<StandardTexture>,
    materials: &mut AssetStorageResource<Material>,
    templates: &AssetStorageResource<MaterialTemplate>,
    shaders: &AssetStorageResource<Shader>,
    size: [u32; 2],
    filter: FilterMode,
    material_c: &mut MaterialComponent,
    data: &mut WorldData,
    render: &mut RenderFeatureRegistry,
    camera: Option<ViewCamera>,
    thread_pool: ThreadPoolAccess,
    profiler: Option<&ProfileRecorder>,
) {
    if view.texture.is_none() || view.size != size || view.filter != filter {
        let texture = render_api.create_texture(
            filter,
            size,
            &[],
            StandardTextureAssetMetadata {
                format: StandardTextureFormat::Rgba16Float,
                ..Default::default()
            },
        );

        match (&view.texture, &view.material) {
            (Some(texture_handle), Some(_)) => {
                *textures.get_mut(texture_handle).unwrap() = texture;
            }
            _ => {
                let texture_handle = textures.insert(texture);

                let mut data = MaterialData::new();
                data.insert("color_tex", MaterialDataValue::Texture(texture_handle.clone()));

                let template = templates
                    .get_registered(BUILTIN_TEMPLATE_UI_OPAQUE_UNLIT)
                    .cloned()
                    .unwrap_or_default();
                let material = render_api.create_material(templates, shaders, template, data);

                view.texture = Some(texture_handle);
                view.material = Some(materials.insert(material));
            }
        }

        view.size = size;
        view.filter = filter;
    }

    let (Some(texture_handle), Some(material_handle)) = (&view.texture, &view.material) else {
        return;
    };

    material_c.material = material_handle.clone();

    return_if_not!(Some(camera) = camera);

    let target = textures.get(texture_handle).unwrap().clone();

    if let Some(color) = camera.clear_color {
        clear_color_target(render_api, Some("clear simulated view"), &target, color.into_array());
    }

    render.render_view(
        data,
        CurrentRenderingResource {
            camera_position: camera.position,
            camera_scale_rotation: camera.scale_rotation,
            camera: camera.camera,
            light: camera.light,
            ambient_light: camera.ambient_light,
            target,
        },
        thread_pool,
        profiler,
    );
}
