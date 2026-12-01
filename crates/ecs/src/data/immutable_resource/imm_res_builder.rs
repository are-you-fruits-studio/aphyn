use crate::*;

pub trait ImmutableResourceBuilder: 'static + Send + Sync {
    type Output: ImmutableResource;

    fn build(self) -> Self::Output;
}

pub struct PrebuiltImmutableResource<T: ImmutableResource>(pub T);

impl<T: ImmutableResource> ImmutableResourceBuilder for PrebuiltImmutableResource<T> {
    type Output = T;

    fn build(self) -> T {
        self.0
    }
}

//

pub struct ImmutableResourcesHolderBuilder<'r> {
    imm: *mut ImmutableResourcesHolderBuilderUnsafeFfi,
    types: &'r TypesRegistryCache,
}

impl<'r> ImmutableResourcesHolderBuilder<'r> {
    pub unsafe fn new(imm: *mut ImmutableResourcesHolderBuilderUnsafeFfi, types: &'r TypesRegistryCache) -> Self {
        Self { imm, types }
    }

    pub fn types(&self) -> &'r TypesRegistryCache {
        self.types
    }

    pub fn insert<B: ImmutableResourceBuilder>(&mut self, builder: B) -> Option<AnyBox> {
        let output_id = self.types.get_or_register::<B::Output>();
        let entry = ImmutableResourceBuilderEntryFfi::new(builder, self.types);
        unsafe {
            (*self.imm)
                .insert(output_id, entry)
                .map(ImmutableResourceBuilderEntryFfi::into_builder)
        }
    }
    pub fn insert_value<T: ImmutableResource>(&mut self, value: T) -> Option<AnyBox> {
        self.insert(PrebuiltImmutableResource(value))
    }

    pub fn remove<B: ImmutableResourceBuilder>(&mut self) -> Option<B> {
        let output_id = self.types.get_or_register::<B::Output>();
        let id = self.types.type_id_of::<B>();
        let imm = unsafe { &mut *self.imm };

        if !imm.get(output_id)?.builder().is(id) {
            return None;
        }
        imm.remove(output_id)?.into_builder().downcast(id).ok()
    }

    pub fn into_get<B: ImmutableResourceBuilder>(self) -> Option<&'r B> {
        let output_id = self.types.get_or_register::<B::Output>();
        unsafe {
            (*self.imm)
                .get(output_id)?
                .builder()
                .downcast_ref(self.types.type_id_of::<B>())
        }
    }
    pub fn into_get_mut<B: ImmutableResourceBuilder>(self) -> Option<&'r mut B> {
        let output_id = self.types.get_or_register::<B::Output>();
        unsafe {
            (*self.imm)
                .get_mut(output_id)?
                .builder_mut()
                .downcast_mut(self.types.type_id_of::<B>())
        }
    }
}

impl<'r: 'p, 'p> ImmutableResourcesHolderBuilder<'r> {
    pub fn get<B: ImmutableResourceBuilder>(&'p self) -> Option<&'p B> {
        ImmutableResourcesHolderBuilder {
            imm: self.imm,
            types: self.types,
        }
        .into_get()
    }
    pub fn get_mut<B: ImmutableResourceBuilder>(&'p mut self) -> Option<&'p mut B> {
        self.as_mut().into_get_mut()
    }
    pub fn as_mut(&'p mut self) -> ImmutableResourcesHolderBuilder<'p> {
        ImmutableResourcesHolderBuilder {
            imm: self.imm,
            types: self.types,
        }
    }
}

unsafe impl<'r> Send for ImmutableResourcesHolderBuilder<'r> {}
unsafe impl<'r> Sync for ImmutableResourcesHolderBuilder<'r> {}
