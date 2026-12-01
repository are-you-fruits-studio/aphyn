use aphyn_any::{AnyBox, AnyPtr};
use aphyn_ffi::{FfiFnMutMut, FfiIndexMap};

use crate::*;

#[repr(C)]
pub struct ImmutableResourcesHolderUnsafeFfi {
    types: TypesRegistryAccessFfi,
    resources: FfiIndexMap<u64, AnyBox>,
}

impl ImmutableResourcesHolderUnsafeFfi {
    pub fn new(types: TypesRegistryAccessFfi) -> Self {
        Self {
            types,
            resources: FfiIndexMap::new(),
        }
    }

    pub(crate) fn insert(&mut self, id: u64, item: AnyBox) -> Option<AnyBox> {
        self.resources.insert(id, item)
    }

    pub fn get(&self, id: u64) -> Option<AnyPtr> {
        self.resources.get(&id).map(|a| a.as_any_ptr())
    }

    pub fn get_all(&self, mut handler: FfiFnMutMut<AnyPtr, ()>) {
        for resource in &self.resources {
            handler.execute(resource.1.as_any_ptr())
        }
    }
}

// Safety. Values are `ImmutableResource`s (`Send + Sync`) and are never mutated after the holder is built.
unsafe impl Send for ImmutableResourcesHolderUnsafeFfi {}
unsafe impl Sync for ImmutableResourcesHolderUnsafeFfi {}

//

#[repr(C)]
pub struct ImmutableResourceBuilderEntryFfi {
    builder: AnyBox,
    build: unsafe extern "C-unwind" fn(builder: AnyBox, types: *const TypesRegistryAccessFfi) -> AnyBox,
}

impl ImmutableResourceBuilderEntryFfi {
    pub(crate) fn new<B: ImmutableResourceBuilder>(builder: B, types: &TypesRegistryCache) -> Self {
        unsafe extern "C-unwind" fn ffi_build<B: ImmutableResourceBuilder>(
            builder: AnyBox,
            types: *const TypesRegistryAccessFfi,
        ) -> AnyBox {
            let types = TypesRegistryCache::new(unsafe { (*types).clone() });
            let builder = builder.downcast(types.type_id_of::<B>()).ok().unwrap();

            AnyBox::new(builder.build(), &types)
        }

        Self {
            builder: AnyBox::new(builder, types),
            build: ffi_build::<B>,
        }
    }

    pub(crate) fn builder(&self) -> &AnyBox {
        &self.builder
    }
    pub(crate) fn builder_mut(&mut self) -> &mut AnyBox {
        &mut self.builder
    }
    pub(crate) fn into_builder(self) -> AnyBox {
        self.builder
    }
}

#[repr(C)]
pub struct ImmutableResourcesHolderBuilderUnsafeFfi {
    types: TypesRegistryAccessFfi,
    builders: FfiIndexMap<u64, ImmutableResourceBuilderEntryFfi>,
}

impl ImmutableResourcesHolderBuilderUnsafeFfi {
    pub fn new(types: TypesRegistryAccessFfi) -> Self {
        Self {
            types,
            builders: FfiIndexMap::new(),
        }
    }

    pub(crate) fn insert(
        &mut self,
        output_id: u64,
        entry: ImmutableResourceBuilderEntryFfi,
    ) -> Option<ImmutableResourceBuilderEntryFfi> {
        self.builders.insert(output_id, entry)
    }

    pub(crate) fn remove(&mut self, output_id: u64) -> Option<ImmutableResourceBuilderEntryFfi> {
        self.builders.remove_swap(&output_id)
    }

    pub(crate) fn get(&self, output_id: u64) -> Option<&ImmutableResourceBuilderEntryFfi> {
        self.builders.get(&output_id)
    }

    pub(crate) fn get_mut(&mut self, output_id: u64) -> Option<&mut ImmutableResourceBuilderEntryFfi> {
        self.builders.get_mut(&output_id)
    }

    pub fn build(self) -> ImmutableResourcesHolderUnsafeFfi {
        let mut holder = ImmutableResourcesHolderUnsafeFfi::new(self.types.clone());

        for entry in self.builders.into_values() {
            let resource = unsafe { (entry.build)(entry.builder, &self.types) };
            holder.insert(self.types.get_or_register(resource.type_info()), resource);
        }

        holder
    }
}

// Safety. Builders are `ImmutableResourceBuilder`s, which are `Send + Sync`.
unsafe impl Send for ImmutableResourcesHolderBuilderUnsafeFfi {}
unsafe impl Sync for ImmutableResourcesHolderBuilderUnsafeFfi {}
