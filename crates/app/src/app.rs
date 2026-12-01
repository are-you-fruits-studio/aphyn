use aphyn_ecs::{ThreadPool, TypesRegistryAccessFfi, TypesRegistryCache, WorldBehaviorBuilder, WorldDataBuilder};
use aphyn_reflection_ecs::ReflectionRegistryResourceBuilder;
use aphyn_render_features::RenderFeatureRegistry;
use aphyn_serialization_ecs::SerializersResourceBuilder;
use aphyn_window::WindowState;
use winit::event_loop::EventLoop;

use crate::{AppInitCtx, ThreadingMode, event_loop_handler::EventLoopHandler};

pub struct App {
    types: TypesRegistryCache,
    data: WorldDataBuilder,
    behavior: WorldBehaviorBuilder,
    window_state: WindowState,
    render: RenderFeatureRegistry,
    threading: ThreadingMode,
}

impl App {
    pub fn new() -> Self {
        let types = TypesRegistryCache::new(TypesRegistryAccessFfi::new());
        let mut data = WorldDataBuilder::new(types.clone());
        let behavior = WorldBehaviorBuilder::new(types.clone());

        let mut imm = data.immutable_resources();
        imm.insert(SerializersResourceBuilder::default());
        imm.insert(ReflectionRegistryResourceBuilder::default());

        Self {
            types,
            data,
            behavior,
            window_state: WindowState::default(),
            render: RenderFeatureRegistry::default(),
            threading: ThreadingMode::default(),
        }
    }

    pub fn data_mut(&mut self) -> &mut WorldDataBuilder {
        &mut self.data
    }

    pub fn behavior_mut(&mut self) -> &mut WorldBehaviorBuilder {
        &mut self.behavior
    }

    pub fn render_mut(&mut self) -> &mut RenderFeatureRegistry {
        &mut self.render
    }

    pub fn init_ctx_mut(&mut self) -> AppInitCtx<'_> {
        AppInitCtx {
            data: self.data.as_mut(),
            types: &self.types,
            behavior: self.behavior.as_mut(),
            window: &mut self.window_state,
            render: &mut self.render,
            threading: &mut self.threading,
        }
    }

    pub fn run(self) {
        let thread_pool = match self.threading {
            ThreadingMode::ThreadPool => Some(ThreadPool::default()),
            ThreadingMode::SingleThreaded => None,
        };

        let event_loop = EventLoop::new().unwrap();
        event_loop.set_control_flow(winit::event_loop::ControlFlow::Poll);
        event_loop
            .run_app(&mut EventLoopHandler::new(
                self.data.build(),
                self.behavior,
                self.window_state,
                self.render,
                thread_pool,
            ))
            .unwrap();
    }
}
