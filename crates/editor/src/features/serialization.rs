use aphyn::*;

pub fn register_feature(mut ctx: FeatureInitCtx) {
    let mut imm = ctx.data.immutable_resources();
    register_self_and_related_common_transserializers::<CoordinateSpaceType>(
        ctx.types,
        "aphyn::CoordinateSpaceType",
        imm.get_mut::<SerializersResourceBuilder>().unwrap(),
    );
    // todo
}
