use aphyn_any::{AnyPtr, AnyRef};
use aphyn_ffi::{FfiExtendedTypeInfo, FfiFnMutMut};

use crate::*;

pub trait ImmutableResource: 'static + Send + Sync {}

//

#[derive(Copy, Clone)]
pub struct ImmutableResourcesHolderRef<'r> {
    imm: *const ImmutableResourcesHolderUnsafeFfi,
    types: &'r TypesRegistryCache,
}

impl<'r> ImmutableResourcesHolderRef<'r> {
    pub unsafe fn new(imm: *const ImmutableResourcesHolderUnsafeFfi, types: &'r TypesRegistryCache) -> Self {
        Self { imm, types }
    }

    pub fn types(self) -> &'r TypesRegistryCache {
        self.types
    }

    pub fn get<T: ImmutableResource>(self) -> Option<&'r T> {
        let id = self.types.type_id_of::<T>();
        unsafe { (*self.imm).get(id.id()).map(|p| &*p.downcast_ptr(id).unwrap()) }
    }
    pub fn get_any(self, type_info: &'static FfiExtendedTypeInfo) -> Option<AnyRef<'r>> {
        unsafe {
            (*self.imm)
                .get(self.types.ffi().get_or_register(type_info))
                .map(|p| p.as_any_ref())
        }
    }
    pub fn get_all(self, mut handler: impl FnMut(AnyPtr)) {
        unsafe { (*self.imm).get_all(FfiFnMutMut::new(&mut handler)) }
    }
}

unsafe impl<'r> Send for ImmutableResourcesHolderRef<'r> {}
unsafe impl<'r> Sync for ImmutableResourcesHolderRef<'r> {}
