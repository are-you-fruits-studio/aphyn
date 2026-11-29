use std::{sync::Arc, time::Instant};

use aphyn_ecs::{
    ResourcesHolderMut, Schedule, ThreadPool, ThreadPoolAccess, WorldBehavior, WorldBehaviorBuilder, WorldData, WorldDataMut,
};
use aphyn_render::{CurrentRenderingResource, RenderApiResource};
use aphyn_render_features::CameraComponent;
use aphyn_render_features::RenderFeatureRegistry;
use aphyn_transform::GlobalTransform;
use gilrs::Gilrs;
use winit::{
    application::ApplicationHandler,
    event::{DeviceEvent, DeviceId, ElementState, MouseScrollDelta, WindowEvent},
    event_loop::ActiveEventLoop,
    keyboard::PhysicalKey,
    window::{Window, WindowId},
};

use aphyn_time::TimeResource;

use crate::{
    GamepadInputStorage, InputResource, KeyPressedEvent, TextInputEvent, WindowFocusChangedEvent,
    render_target::RenderTarget,
    run_frame_schedules,
    window_resources::{
        window_attributes_from_state, window_state_apply_changes, window_state_apply_cursor, window_state_refresh_from_window,
    },
};
use aphyn_window::{WindowResource, WindowState, letterbox};

enum EventLoopHandlerState {
    Created(
        WorldData,
        WorldBehaviorBuilder,
        WindowState,
        RenderFeatureRegistry,
        Option<ThreadPool>,
    ),
    Starting,
    Polling {
        data: WorldData,
        behavior: WorldBehavior,
        window: Arc<Window>,
        gamepad_host: Option<Gilrs>,
        render_target: RenderTarget,
        cursor_position: [f64; 2],
        render: RenderFeatureRegistry,
        last_frame: Instant,
        thread_pool: Option<ThreadPool>,
    },
}

impl EventLoopHandlerState {
    fn try_start_creating(
        &mut self,
    ) -> Option<(
        WorldData,
        WorldBehaviorBuilder,
        WindowState,
        RenderFeatureRegistry,
        Option<ThreadPool>,
    )> {
        let EventLoopHandlerState::Created { .. } = self else {
            return None;
        };

        let EventLoopHandlerState::Created(data, behavior, window_state, render, thread_pool) =
            std::mem::replace(self, EventLoopHandlerState::Starting)
        else {
            return None;
        };

        Some((data, behavior, window_state, render, thread_pool))
    }
}

pub struct EventLoopHandler(EventLoopHandlerState);

impl EventLoopHandler {
    pub fn new(
        data: WorldData,
        behavior: WorldBehaviorBuilder,
        window_state: WindowState,
        render: RenderFeatureRegistry,
        thread_pool: Option<ThreadPool>,
    ) -> Self {
        Self(EventLoopHandlerState::Created(
            data,
            behavior,
            window_state,
            render,
            thread_pool,
        ))
    }
}

impl ApplicationHandler for EventLoopHandler {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        let Some((mut data, behavior, mut window_state, render, thread_pool)) = self.0.try_start_creating() else {
            return;
        };

        let window_attr = window_attributes_from_state(&window_state, event_loop);

        let window = Arc::new(event_loop.create_window(window_attr).unwrap());

        window_state_apply_cursor(&mut window_state, &window);
        window_state_refresh_from_window(&mut window_state, &window);

        let state = RenderApiResource::new(Arc::clone(&window));
        state.core().set_vsync(window_state.is_vsync);

        let render_target = RenderTarget::new(
            &state,
            render_size(&window_state, state.size()),
            window_state.should_interpolate,
        );

        data.resources_mut().insert(state);
        data.resources_mut().insert(InputResource::default());
        data.resources_mut().insert(TimeResource::default());
        data.resources_mut().insert(WindowResource::new(window_state));
        let mut behavior = behavior.build();
        behavior.execute_iteration(
            Schedule::Start,
            data.as_mut(),
            ThreadPoolAccess::from(thread_pool.as_ref()),
            None,
        );
        core_system_update_window(data.as_mut(), &window);

        let gamepad_host = Gilrs::new();

        if let Err(err) = &gamepad_host {
            eprintln!("ayf: Failed to init Gilrs(gamepad). {}", err);
        }

        self.0 = EventLoopHandlerState::Polling {
            data,
            behavior,
            window,
            gamepad_host: gamepad_host.ok(),
            render_target,
            cursor_position: [0.0; 2],
            render,
            last_frame: Instant::now(),
            thread_pool,
        };
    }

    fn device_event(&mut self, _event_loop: &ActiveEventLoop, _device_id: DeviceId, event: DeviceEvent) {
        let EventLoopHandlerState::Polling { data, .. } = &mut self.0 else {
            return;
        };

        match event {
            DeviceEvent::MouseMotion { delta } => {
                let mut res = data.as_mut().into_resources_mut();
                let input = res.get_mut::<InputResource>().unwrap();

                input.mouse.motion_delta[0] += delta.0;
                input.mouse.motion_delta[1] += delta.1;
            }
            _ => (),
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, window_id: WindowId, event: WindowEvent) {
        let EventLoopHandlerState::Polling {
            data,
            behavior,
            window,
            gamepad_host,
            render_target,
            cursor_position,
            render,
            last_frame,
            thread_pool,
        } = &mut self.0
        else {
            return;
        };

        let (mut res, _ent, mut evt) = data.as_tuple_mut();

        let render_state = res.get_mut::<RenderApiResource>().unwrap();

        if window_id != window.id() {
            return;
        }

        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::CursorMoved { position, .. } => {
                *cursor_position = [position.x, position.y];
            }
            WindowEvent::MouseInput { state, button, .. } => {
                let input = res.get_mut::<InputResource>().unwrap();

                match state {
                    ElementState::Pressed => input.mouse.press(button),
                    ElementState::Released => input.mouse.release(button),
                }
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let input = res.get_mut::<InputResource>().unwrap();

                match delta {
                    MouseScrollDelta::LineDelta(x, y) => {
                        input.mouse.scroll_delta_lines[0] += x;
                        input.mouse.scroll_delta_lines[1] += y;
                    }
                    MouseScrollDelta::PixelDelta(physical_position) => {
                        input.mouse.scroll_delta_pixels[0] += physical_position.x;
                        input.mouse.scroll_delta_pixels[1] += physical_position.y;
                    }
                }
            }
            WindowEvent::KeyboardInput { event, .. } => {
                let key_code = match event.physical_key {
                    PhysicalKey::Code(key_code) => Some(key_code),
                    PhysicalKey::Unidentified(_) => None,
                };

                if event.state == ElementState::Pressed {
                    if let Some(text) = &event.text {
                        evt.get_mut().push(TextInputEvent(text.as_str().into()));
                    }

                    evt.get_mut().push(KeyPressedEvent {
                        key: key_code.into(),
                        text: event.text.as_ref().map(|t| t.as_str()).unwrap_or_default().into(),
                        is_repeat: event.repeat,
                    });
                }

                if event.repeat {
                    return;
                }

                let Some(key_code) = key_code else {
                    return;
                };

                let input = res.get_mut::<InputResource>().unwrap();

                match event.state {
                    ElementState::Pressed => input.keyboard.press(key_code),
                    ElementState::Released => input.keyboard.release(key_code),
                }
            }
            WindowEvent::Focused(is_focused) => {
                evt.get_mut().push(WindowFocusChangedEvent(is_focused));
            }
            WindowEvent::Resized(new_size) => {
                render_state.resize([new_size.width, new_size.height]);
            }
            WindowEvent::RedrawRequested => {
                core_system_gamepad(res, gamepad_host);
                core_system_read_window(data.as_mut(), window);
                core_system_map_cursor(data.as_mut(), *cursor_position);

                let now = Instant::now();
                let real_delta_time = now.duration_since(*last_frame).as_secs_f32();
                *last_frame = now;

                run_frame_schedules(
                    behavior,
                    data.as_mut(),
                    real_delta_time,
                    ThreadPoolAccess::from(thread_pool.as_ref()),
                    None,
                );

                core_system_render(data, render_target, render, ThreadPoolAccess::from(thread_pool.as_ref()));

                core_system_clear_events_and_input(data.as_mut());
                core_system_update_window(data.as_mut(), window);

                window.request_redraw();
            }
            WindowEvent::Destroyed => {
                // todo
            }
            _ => {}
        }
    }
}

//

fn core_system_gamepad(mut res: ResourcesHolderMut, gamepad_host: &mut Option<Gilrs>) {
    let input = res.get_mut::<InputResource>().unwrap();

    if let Some(gamepad_host) = gamepad_host {
        fn get_or_create_gamepad(input: &mut InputResource, gamepad_id: usize) -> &mut GamepadInputStorage {
            input.gamepads.entry(gamepad_id).or_insert_with(|| GamepadInputStorage::new())
        }

        for (gamepad_id, _) in gamepad_host.gamepads() {
            get_or_create_gamepad(input, gamepad_id.into());
        }

        while let Some(gamepad_evt) = gamepad_host.next_event() {
            let gamepad_id: usize = gamepad_evt.id.into();

            match gamepad_evt.event {
                gilrs::EventType::Connected => _ = get_or_create_gamepad(input, gamepad_id),
                gilrs::EventType::Disconnected => _ = input.gamepads.remove_swap(&gamepad_id),
                gilrs::EventType::ButtonPressed(button, _) => get_or_create_gamepad(input, gamepad_id).press(button),
                gilrs::EventType::ButtonReleased(button, _) => get_or_create_gamepad(input, gamepad_id).release(button),
                gilrs::EventType::AxisChanged(axis, axis_value, _) => {
                    get_or_create_gamepad(input, gamepad_id).write_axis(axis, axis_value)
                }
                // todo: handle other gamepad events
                _ => (),
            }
        }
    }
}

fn core_system_render(
    data: &mut WorldData,
    render_target: &mut RenderTarget,
    render: &mut RenderFeatureRegistry,
    thread_pool: ThreadPoolAccess,
) {
    let render_api = data.resources().get::<RenderApiResource>().unwrap().clone();
    let window_state = data.resources().get::<WindowResource>().unwrap().state();
    let size = render_size(window_state, render_api.size());
    let should_interpolate = window_state.should_interpolate;

    if !render_target.is_matching(size, should_interpolate) {
        *render_target = RenderTarget::new(&render_api, size, should_interpolate);
    }

    let camera = data
        .entities()
        .query::<(&GlobalTransform, &CameraComponent)>()
        .iter()
        .next()
        .map(|(transform, camera)| (*transform, camera.0));

    if let Some((camera_transform, camera)) = camera {
        render.render_view(
            data,
            CurrentRenderingResource {
                camera_position: camera_transform.position,
                camera_scale_rotation: camera_transform.scale_rotation,
                camera,
                light: None,
                ambient_light: None,
                target: render_target.texture.clone(),
            },
            thread_pool,
            None,
        );
    }

    render_target.render_to_surface(&render_api);
}

fn render_size(window_state: &WindowState, surface_size: [u32; 2]) -> [u32; 2] {
    window_state.resolution.resolve(surface_size)
}

fn core_system_map_cursor(world: WorldDataMut, cursor_position: [f64; 2]) {
    let mut res = world.into_resources_mut();
    let surface_size = res.get::<RenderApiResource>().unwrap().size();
    let window_state = res.get::<WindowResource>().unwrap().state();
    let size = render_size(window_state, surface_size);
    let (offset, letterboxed_size) = letterbox(size, surface_size.map(|v| v as f32));

    let input = res.get_mut::<InputResource>().unwrap();
    input.mouse.position = std::array::from_fn(|i| {
        (cursor_position[i] - offset[i] as f64) * size[i] as f64 / (letterboxed_size[i] as f64).max(f64::EPSILON)
    });
}

fn core_system_clear_events_and_input(mut world: WorldDataMut) {
    world.events_mut().clear();

    let mut res = world.into_resources_mut();

    let input = res.get_mut::<InputResource>().unwrap();
    input.clear_frame();
}

fn core_system_read_window(world: WorldDataMut, window: &Window) {
    let window_res = world.into_resources_mut().into_get_mut::<WindowResource>().unwrap();

    let changes = WindowResource::take_changes(window_res);
    let state = WindowResource::state_mut(window_res);
    WindowState::apply_changes(state, changes);
    window_state_refresh_from_window(state, window);
}

fn core_system_update_window(world: WorldDataMut, window: &Window) {
    let res = world.into_resources_mut();
    let render_api = res.get::<RenderApiResource>().map(|render_api| render_api.core().clone());
    let window_res = res.into_get_mut::<WindowResource>().unwrap();

    let (state, changes) = WindowResource::state_and_changes_mut(window_res);
    window_state_apply_changes(state, changes, window);

    if let Some(is_vsync) = changes.is_vsync.as_ref().filter(|v| **v != state.is_vsync)
        && let Some(render_api) = render_api
    {
        render_api.set_vsync(*is_vsync);
    }
}
