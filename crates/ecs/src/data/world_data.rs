use aphyn_ffi::FfiBox;

use crate::*;

// todo: access modifiers
// todo: unsafe modifiers

#[repr(C)]
pub struct WorldDataUnsafeFfi {
    pub res: ResourcesHolderUnsafeFfi,
    pub evt: EventsHolderUnsafeFfi,
    pub ent: EntitiesHolderUnsafeFfi,
    pub imm: ImmutableResourcesHolderUnsafeFfi,
    types: TypesRegistryAccessFfi,
}

impl WorldDataUnsafeFfi {
    pub fn new(types: TypesRegistryAccessFfi) -> Self {
        WorldDataBuilderUnsafeFfi::new(types).build()
    }

    pub fn types(&self) -> &TypesRegistryAccessFfi {
        &self.types
    }
}

#[repr(C)]
pub struct WorldDataBuilderUnsafeFfi {
    pub res: ResourcesHolderUnsafeFfi,
    pub evt: EventsHolderUnsafeFfi,
    pub ent: EntitiesHolderUnsafeFfi,
    pub imm: ImmutableResourcesHolderBuilderUnsafeFfi,
    types: TypesRegistryAccessFfi,
}

impl WorldDataBuilderUnsafeFfi {
    pub fn new(types: TypesRegistryAccessFfi) -> Self {
        Self {
            res: ResourcesHolderUnsafeFfi::new(types.clone()),
            evt: EventsHolderUnsafeFfi::new(types.clone()),
            ent: EntitiesHolderUnsafeFfi::new(types.clone()),
            imm: ImmutableResourcesHolderBuilderUnsafeFfi::new(types.clone()),
            types,
        }
    }

    pub fn types(&self) -> &TypesRegistryAccessFfi {
        &self.types
    }

    pub fn build(self) -> WorldDataUnsafeFfi {
        WorldDataUnsafeFfi {
            res: self.res,
            evt: self.evt,
            ent: self.ent,
            imm: self.imm.build(),
            types: self.types,
        }
    }
}

//

pub struct WorldDataBuilder {
    world: FfiBox<WorldDataBuilderUnsafeFfi>,
    types: TypesRegistryCache,
}

impl WorldDataBuilder {
    pub fn new(types: TypesRegistryCache) -> Self {
        Self {
            world: FfiBox::new(WorldDataBuilderUnsafeFfi::new(types.ffi().clone())),
            types,
        }
    }

    pub fn types(&self) -> &TypesRegistryCache {
        &self.types
    }

    pub fn resources<'r>(&'r self) -> ResourcesHolderRef<'r> {
        unsafe { ResourcesHolderRef::new(&raw const self.world.res, &self.types) }
    }
    pub fn resources_mut<'r>(&'r mut self) -> ResourcesHolderMut<'r> {
        unsafe { ResourcesHolderMut::new(&raw mut self.world.as_mut().res, &self.types) }
    }
    pub fn entities<'r>(&'r self) -> EntitiesHolderRef<'r> {
        unsafe { EntitiesHolderRef::new(&raw const self.world.ent, &self.types) }
    }
    pub fn entities_mut<'r>(&'r mut self) -> EntitiesHolderMut<'r> {
        unsafe { EntitiesHolderMut::new(&raw mut self.world.as_mut().ent, &self.types) }
    }
    pub fn events<'r>(&'r self) -> EventsHolderRef<'r> {
        unsafe { EventsHolderRef::new(&raw const self.world.evt, &self.types) }
    }
    pub fn events_mut<'r>(&'r mut self) -> EventsHolderMut<'r> {
        unsafe { EventsHolderMut::new(&raw mut self.world.as_mut().evt, &self.types) }
    }
    pub fn immutable_resources<'r>(&'r mut self) -> ImmutableResourcesHolderBuilder<'r> {
        unsafe { ImmutableResourcesHolderBuilder::new(&raw mut self.world.as_mut().imm, &self.types) }
    }

    pub fn as_mut<'r>(&'r mut self) -> WorldDataBuilderMut<'r> {
        WorldDataBuilderMut {
            world: self.world.as_raw(),
            types: &self.types,
        }
    }

    pub fn build(self) -> WorldData {
        WorldData {
            world: FfiBox::new(self.world.into_inner().build()),
            types: self.types,
        }
    }
}

impl Default for WorldDataBuilder {
    fn default() -> Self {
        Self::new(TypesRegistryCache::new(TypesRegistryAccessFfi::new()))
    }
}

unsafe impl Send for WorldDataBuilder {}
unsafe impl Sync for WorldDataBuilder {}

pub struct WorldDataBuilderMut<'w> {
    world: *mut WorldDataBuilderUnsafeFfi,
    types: &'w TypesRegistryCache,
}

impl<'w> WorldDataBuilderMut<'w> {
    pub unsafe fn new(world: *mut WorldDataBuilderUnsafeFfi, types: &'w TypesRegistryCache) -> Self {
        Self { world, types }
    }

    pub fn types(&self) -> &'w TypesRegistryCache {
        self.types
    }

    pub fn ffi(&self) -> *mut WorldDataBuilderUnsafeFfi {
        self.world
    }

    pub fn into_resources_mut(self) -> ResourcesHolderMut<'w> {
        unsafe { ResourcesHolderMut::new(&raw mut (*self.world).res, self.types) }
    }
    pub fn into_entities_mut(self) -> EntitiesHolderMut<'w> {
        unsafe { EntitiesHolderMut::new(&raw mut (*self.world).ent, self.types) }
    }
    pub fn into_events_mut(self) -> EventsHolderMut<'w> {
        unsafe { EventsHolderMut::new(&raw mut (*self.world).evt, self.types) }
    }
    pub fn into_immutable_resources(self) -> ImmutableResourcesHolderBuilder<'w> {
        unsafe { ImmutableResourcesHolderBuilder::new(&raw mut (*self.world).imm, self.types) }
    }
}

impl<'w: 'r, 'r> WorldDataBuilderMut<'w> {
    pub fn resources(&'r self) -> ResourcesHolderRef<'r> {
        unsafe { ResourcesHolderRef::new(&raw const (*self.world).res, self.types) }
    }
    pub fn resources_mut(&'r mut self) -> ResourcesHolderMut<'r> {
        unsafe { ResourcesHolderMut::new(&raw mut (*self.world).res, self.types) }
    }
    pub fn entities(&'r self) -> EntitiesHolderRef<'r> {
        unsafe { EntitiesHolderRef::new(&raw const (*self.world).ent, self.types) }
    }
    pub fn entities_mut(&'r mut self) -> EntitiesHolderMut<'r> {
        unsafe { EntitiesHolderMut::new(&raw mut (*self.world).ent, self.types) }
    }
    pub fn events(&'r self) -> EventsHolderRef<'r> {
        unsafe { EventsHolderRef::new(&raw const (*self.world).evt, self.types) }
    }
    pub fn events_mut(&'r mut self) -> EventsHolderMut<'r> {
        unsafe { EventsHolderMut::new(&raw mut (*self.world).evt, self.types) }
    }
    pub fn immutable_resources(&'r mut self) -> ImmutableResourcesHolderBuilder<'r> {
        unsafe { ImmutableResourcesHolderBuilder::new(&raw mut (*self.world).imm, self.types) }
    }

    pub fn as_tuple_mut(&'r mut self) -> (ResourcesHolderMut<'r>, EntitiesHolderMut<'r>, EventsHolderMut<'r>) {
        unsafe {
            (
                ResourcesHolderMut::new(&raw mut (*self.world).res, self.types),
                EntitiesHolderMut::new(&raw mut (*self.world).ent, self.types),
                EventsHolderMut::new(&raw mut (*self.world).evt, self.types),
            )
        }
    }

    pub fn as_mut(&'r mut self) -> WorldDataBuilderMut<'r> {
        WorldDataBuilderMut {
            world: self.world,
            types: self.types,
        }
    }
}

unsafe impl<'w> Send for WorldDataBuilderMut<'w> {}
unsafe impl<'w> Sync for WorldDataBuilderMut<'w> {}

//

pub struct WorldData {
    world: FfiBox<WorldDataUnsafeFfi>,
    types: TypesRegistryCache,
}

impl WorldData {
    pub fn new(types: TypesRegistryCache) -> Self {
        WorldDataBuilder::new(types).build()
    }

    pub fn types(&self) -> &TypesRegistryCache {
        &self.types
    }

    pub fn resources<'r>(&'r self) -> ResourcesHolderRef<'r> {
        unsafe { ResourcesHolderRef::new(&raw const self.world.res, &self.types) }
    }
    pub fn resources_mut<'r>(&'r mut self) -> ResourcesHolderMut<'r> {
        unsafe { ResourcesHolderMut::new(&raw mut self.world.res, &self.types) }
    }
    pub fn entities<'r>(&'r self) -> EntitiesHolderRef<'r> {
        unsafe { EntitiesHolderRef::new(&raw const self.world.ent, &self.types) }
    }
    pub fn entities_mut<'r>(&'r mut self) -> EntitiesHolderMut<'r> {
        unsafe { EntitiesHolderMut::new(&raw mut self.world.ent, &self.types) }
    }
    pub fn events<'r>(&'r self) -> EventsHolderRef<'r> {
        unsafe { EventsHolderRef::new(&raw const self.world.evt, &self.types) }
    }
    pub fn events_mut<'r>(&'r mut self) -> EventsHolderMut<'r> {
        unsafe { EventsHolderMut::new(&raw mut self.world.evt, &self.types) }
    }
    pub fn immutable_resources<'r>(&'r self) -> ImmutableResourcesHolderRef<'r> {
        unsafe { ImmutableResourcesHolderRef::new(&raw const self.world.imm, &self.types) }
    }

    // todo
    // pub unsafe fn ffi(&self) -> *mut WorldDataUnsafeFfi {
    //     self.world
    // }

    pub fn as_tuple_mut<'r>(&'r mut self) -> (ResourcesHolderMut<'r>, EntitiesHolderMut<'r>, EventsHolderMut<'r>) {
        unsafe {
            let res = &raw mut self.world.res;
            let world = &mut *self.world;
            (
                ResourcesHolderMut::new(res, &self.types),
                EntitiesHolderMut::new(&mut world.ent, &self.types),
                EventsHolderMut::new(&mut world.evt, &self.types),
            )
        }
    }

    pub fn as_mut<'r>(&'r mut self) -> WorldDataMut<'r> {
        WorldDataMut {
            world: self.world.as_raw(),
            types: &self.types,
        }
    }

    pub fn as_ref<'r>(&'r self) -> WorldDataRef<'r> {
        WorldDataRef {
            world: self.world.as_raw(),
            types: &self.types,
        }
    }
}

impl Default for WorldData {
    fn default() -> Self {
        Self::new(TypesRegistryCache::new(TypesRegistryAccessFfi::new()))
    }
}

unsafe impl<'w> Send for WorldData {}
unsafe impl<'w> Sync for WorldData {}

//

pub struct WorldDataMut<'w> {
    world: *mut WorldDataUnsafeFfi,
    types: &'w TypesRegistryCache,
}

impl<'w> WorldDataMut<'w> {
    pub unsafe fn new(world: *mut WorldDataUnsafeFfi, types: &'w TypesRegistryCache) -> Self {
        Self { world, types }
    }

    pub fn types(&self) -> &'w TypesRegistryCache {
        self.types
    }

    pub fn into_resources(self) -> ResourcesHolderRef<'w> {
        unsafe { ResourcesHolderRef::new(&raw mut (*self.world).res, self.types) }
    }
    pub fn into_resources_mut(self) -> ResourcesHolderMut<'w> {
        unsafe { ResourcesHolderMut::new(&raw mut (*self.world).res, self.types) }
    }
    pub fn into_entities(self) -> EntitiesHolderRef<'w> {
        unsafe { EntitiesHolderRef::new(&raw mut (*self.world).ent, self.types) }
    }
    pub fn into_entities_mut(self) -> EntitiesHolderMut<'w> {
        unsafe { EntitiesHolderMut::new(&raw mut (*self.world).ent, self.types) }
    }
    pub fn into_events(self) -> EventsHolderRef<'w> {
        unsafe { EventsHolderRef::new(&raw mut (*self.world).evt, self.types) }
    }
    pub fn into_events_mut(self) -> EventsHolderMut<'w> {
        unsafe { EventsHolderMut::new(&raw mut (*self.world).evt, self.types) }
    }
    pub fn immutable_resources(&self) -> ImmutableResourcesHolderRef<'w> {
        unsafe { ImmutableResourcesHolderRef::new(&raw const (*self.world).imm, self.types) }
    }

    pub fn ffi(&self) -> *mut WorldDataUnsafeFfi {
        self.world
    }

    pub fn into_tuple_mut(self) -> (ResourcesHolderMut<'w>, EntitiesHolderMut<'w>, EventsHolderMut<'w>) {
        unsafe {
            (
                ResourcesHolderMut::new(&raw mut (*self.world).res, self.types),
                EntitiesHolderMut::new(&raw mut (*self.world).ent, self.types),
                EventsHolderMut::new(&raw mut (*self.world).evt, self.types),
            )
        }
    }
}

impl<'w: 'r, 'r> WorldDataMut<'w> {
    pub fn resources(&'r self) -> ResourcesHolderRef<'r> {
        self.as_ref().resources()
    }
    pub fn resources_mut(&'r mut self) -> ResourcesHolderMut<'r> {
        self.as_mut().into_resources_mut()
    }
    pub fn entities(&'r self) -> EntitiesHolderRef<'r> {
        self.as_ref().entities()
    }
    pub fn entities_mut(&'r mut self) -> EntitiesHolderMut<'r> {
        self.as_mut().into_entities_mut()
    }
    pub fn events(&'r self) -> EventsHolderRef<'r> {
        self.as_ref().events()
    }
    pub fn events_mut(&'r mut self) -> EventsHolderMut<'r> {
        self.as_mut().into_events_mut()
    }

    pub fn as_tuple_mut(&'r mut self) -> (ResourcesHolderMut<'r>, EntitiesHolderMut<'r>, EventsHolderMut<'r>) {
        self.as_mut().into_tuple_mut()
    }

    pub fn as_mut(&'r mut self) -> WorldDataMut<'r> {
        WorldDataMut {
            world: self.world,
            types: self.types,
        }
    }

    pub fn as_ref(&'r self) -> WorldDataRef<'r> {
        WorldDataRef {
            world: self.world,
            types: self.types,
        }
    }
}

unsafe impl<'w> Send for WorldDataMut<'w> {}
unsafe impl<'w> Sync for WorldDataMut<'w> {}

//

#[derive(Copy, Clone)]
pub struct WorldDataRef<'w> {
    world: *mut WorldDataUnsafeFfi,
    types: &'w TypesRegistryCache,
}

impl<'w> WorldDataRef<'w> {
    pub unsafe fn new(world: *mut WorldDataUnsafeFfi, types: &'w TypesRegistryCache) -> Self {
        Self { world, types }
    }

    pub fn types(self) -> &'w TypesRegistryCache {
        self.types
    }

    pub fn resources(self) -> ResourcesHolderRef<'w> {
        unsafe { ResourcesHolderRef::new(&raw mut (*self.world).res, self.types) }
    }
    pub fn entities(self) -> EntitiesHolderRef<'w> {
        unsafe { EntitiesHolderRef::new(&raw mut (*self.world).ent, self.types) }
    }
    pub fn events(self) -> EventsHolderRef<'w> {
        unsafe { EventsHolderRef::new(&raw mut (*self.world).evt, self.types) }
    }
    pub fn immutable_resources(self) -> ImmutableResourcesHolderRef<'w> {
        unsafe { ImmutableResourcesHolderRef::new(&raw const (*self.world).imm, self.types) }
    }

    pub unsafe fn ffi(&self) -> *mut WorldDataUnsafeFfi {
        self.world
    }

    pub unsafe fn into_mut(self) -> WorldDataMut<'w> {
        WorldDataMut {
            world: self.world,
            types: self.types,
        }
    }
}
