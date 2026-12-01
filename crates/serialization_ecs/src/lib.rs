//! # aphyn_serialization_ecs
//!
//! The bridge between `aphyn_serialization` and the ECS: [`SerializersResource`], the world's
//! shared runtime serializer registry, kept as an immutable resource (`aphyn_ecs::ImmutableResource`),
//! and [`SerializersResourceBuilder`], the builder it is built from. It lives in its own crate so that
//! `aphyn_serialization` stays independent of the ECS (`aphyn_ecs` depends on it, not the other
//! way around).
//!
//! # How to use
//!
//! Serializers are registered during app init in the [`SerializersResourceBuilder`] the app inserts into
//! the world data builder's immutable resources; `aphyn_modules::add_default_modules_to` pre-fills it with
//! the engine's common serializers. Register your own types there before the app runs:
//!
//! ```ignore
//! use aphyn::*;
//!
//! fn setup(mut ctx: AppInitCtx) {
//!     let mut imm = ctx.data.immutable_resources();
//!     let serializers = imm.get_mut::<SerializersResourceBuilder>().unwrap();
//!     serializers.register(ctx.types, "my_game::Health", StandardSerializer::<Health>::default());
//! }
//! ```
//!
//! Building the world data builds the registry into [`SerializersResource`], which systems read
//! through `ImmRes` and other code through the world's `immutable_resources()`:
//!
//! ```ignore
//! use aphyn::*;
//!
//! fn save_health(res: ImmRes<SerializersResource>, types: &TypesRegistryCache, health: &Health) -> SerializedValue {
//!     res.serialize(types, health, "", &mut |err| println!("{err}"))
//! }
//! ```
//!
//! # How to maintain
//!
//! [`SerializersResource`] is a `#[repr(C)]` newtype over a `TransSerializerRegistry` that derefs
//! to it, so every registry method is callable on the resource directly. The registry is
//! immutable once built, so there is no `DerefMut`. [`SerializersResourceBuilder`] is a newtype over
//! `TransSerializerRegistryBuilder` (deref and deref-mut to it) only because the orphan rule forbids
//! implementing `ImmutableResourceBuilder` for the foreign builder here. Neither holds logic of its own;
//! consumers (`aphyn_asset_loading`, `aphyn_prefab` users, the editor) fetch the resource from the world's
//! immutable resources and pair it with a per-operation `ContextData` to build a context.

use std::ops::{Deref, DerefMut};

use aphyn_ecs::{ImmutableResource, ImmutableResourceBuilder};
use aphyn_serialization::{TransSerializerRegistry, TransSerializerRegistryBuilder};

#[repr(C)]
#[derive(Default, Clone)]
pub struct SerializersResource(pub TransSerializerRegistry);

impl ImmutableResource for SerializersResource {}

impl Deref for SerializersResource {
    type Target = TransSerializerRegistry;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

#[repr(C)]
#[derive(Default)]
pub struct SerializersResourceBuilder(pub TransSerializerRegistryBuilder);

impl ImmutableResourceBuilder for SerializersResourceBuilder {
    type Output = SerializersResource;

    fn build(self) -> SerializersResource {
        SerializersResource(self.0.build())
    }
}

impl Deref for SerializersResourceBuilder {
    type Target = TransSerializerRegistryBuilder;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl DerefMut for SerializersResourceBuilder {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}
