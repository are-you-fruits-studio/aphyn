use aphyn_ecs::{
    TypesRegistryAccessFfi, TypesRegistryCache, WorldBehaviorBuilderFfi, WorldBehaviorBuilderMut, WorldDataBuilderMut,
    WorldDataBuilderUnsafeFfi,
};
use aphyn_render_features::RenderFeatureRegistry;
use aphyn_window::WindowState;

#[repr(C)]
pub struct AppInitCtxFfi {
    pub types_ref: *const TypesRegistryAccessFfi,
    pub data_mut: *mut WorldDataBuilderUnsafeFfi,
    pub behavior_mut: *mut WorldBehaviorBuilderFfi,
    pub window_mut: *mut WindowState,
    pub render_mut: *mut RenderFeatureRegistry,
    pub threading_mut: *mut ThreadingMode,
}

pub struct AppInitCtx<'a> {
    pub data: WorldDataBuilderMut<'a>,
    pub types: &'a TypesRegistryCache,
    pub behavior: WorldBehaviorBuilderMut<'a>,
    pub window: &'a mut WindowState,
    pub render: &'a mut RenderFeatureRegistry,
    pub threading: &'a mut ThreadingMode,
}

pub struct FeatureInitCtx<'a> {
    pub data: WorldDataBuilderMut<'a>,
    pub types: &'a TypesRegistryCache,
    pub behavior: WorldBehaviorBuilderMut<'a>,
    pub render: &'a mut RenderFeatureRegistry,
}

impl<'a> FeatureInitCtx<'a> {
    pub fn as_mut(&mut self) -> FeatureInitCtx<'_> {
        FeatureInitCtx {
            data: self.data.as_mut(),
            types: self.types,
            behavior: self.behavior.as_mut(),
            render: self.render,
        }
    }
}

impl<'a> AppInitCtx<'a> {
    pub fn feature_ctx(&mut self) -> FeatureInitCtx<'_> {
        FeatureInitCtx {
            data: self.data.as_mut(),
            types: self.types,
            behavior: self.behavior.as_mut(),
            render: self.render,
        }
    }

    pub unsafe fn into_ffi(self) -> AppInitCtxFfi {
        let AppInitCtx {
            data,
            types: _,
            behavior,
            window,
            render,
            threading,
        } = self;

        unsafe {
            let (behavior_ffi, types) = behavior.into_raw_parts();

            AppInitCtxFfi {
                types_ref: &raw const *types.ffi(),
                data_mut: data.ffi(),
                behavior_mut: &raw mut *behavior_ffi,
                window_mut: &raw mut *window,
                render_mut: &raw mut *render,
                threading_mut: &raw mut *threading,
            }
        }
    }
}

impl AppInitCtxFfi {
    pub fn init_app(self, f: fn(AppInitCtx)) {
        let behavior = unsafe { &mut *self.behavior_mut };
        let types_ref = unsafe { &*self.types_ref };
        let window = unsafe { &mut *self.window_mut };
        let render = unsafe { &mut *self.render_mut };
        let threading = unsafe { &mut *self.threading_mut };

        let types = TypesRegistryCache::new(types_ref.clone());

        {
            let data = unsafe { WorldDataBuilderMut::new(self.data_mut, &types) };
            let behavior = WorldBehaviorBuilderMut::new(behavior, &types);

            let ctx = AppInitCtx {
                data,
                types: &types,
                behavior,
                window,
                render,
                threading,
            };

            let _init_result: () = { f(ctx) };
        }
    }
}

#[repr(C)]
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub enum ThreadingMode {
    #[default]
    ThreadPool,
    SingleThreaded,
}
