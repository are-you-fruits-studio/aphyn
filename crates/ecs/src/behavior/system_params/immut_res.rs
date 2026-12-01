use std::ops::Deref;

use crate::*;

pub struct ImmRes<'e, R: ImmutableResource> {
    res: &'e R,
}

impl<'e, R: ImmutableResource> Deref for ImmRes<'e, R> {
    type Target = R;

    fn deref(&self) -> &Self::Target {
        self.res
    }
}

unsafe impl<'e, R: ImmutableResource> SystemParam for ImmRes<'e, R> {
    type Item<'b> = ImmRes<'b, R>;

    fn fill_data_usage(usage: &mut DataUsageBuilder, types: &TypesRegistryCache) {
        usage.world().immutable_resources().add_type(DataUsageEntry {
            type_id: types.get_or_register::<R>(),
            details: DataUsageDetails {
                is_mut: false,
                is_required: true,
            },
        });
    }

    unsafe fn new<'a>(input: &'a SystemInput<'a>) -> Result<Self::Item<'a>, &'static str> {
        Ok(ImmRes {
            res: input
                .world_data
                .immutable_resources()
                .get::<R>()
                .ok_or("Immutable resource missing.")?,
        })
    }
}

unsafe impl<'e, R: ImmutableResource> SystemParam for Option<ImmRes<'e, R>> {
    type Item<'b> = Option<ImmRes<'b, R>>;

    fn fill_data_usage(usage: &mut DataUsageBuilder, types: &TypesRegistryCache) {
        usage.world().immutable_resources().add_type(DataUsageEntry {
            type_id: types.get_or_register::<R>(),
            details: DataUsageDetails {
                is_mut: false,
                is_required: false,
            },
        });
    }

    unsafe fn new<'a>(input: &'a SystemInput<'a>) -> Result<Self::Item<'a>, &'static str> {
        Ok(input.world_data.immutable_resources().get::<R>().map(|res| ImmRes { res }))
    }
}

unsafe impl<'b> SystemParam for ImmutableResourcesHolderRef<'b> {
    type Item<'e> = ImmutableResourcesHolderRef<'e>;

    fn fill_data_usage(_usage: &mut DataUsageBuilder, _types: &TypesRegistryCache) {}

    unsafe fn new<'a>(input: &'a SystemInput<'a>) -> Result<Self::Item<'a>, &'static str> {
        Ok(input.world_data.immutable_resources())
    }
}
