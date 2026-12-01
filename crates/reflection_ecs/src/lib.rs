//! # aphyn_reflection_ecs
//!
//! The bridge between `aphyn_reflection` and the ECS: [`ReflectionRegistryResource`], the world's
//! reflection registry, kept as an immutable resource (`aphyn_ecs::ImmutableResource`), and
//! [`ReflectionRegistryResourceBuilder`], the builder it is built from. It lives in its own
//! crate so that `aphyn_reflection` stays independent of the ECS.
//!
//! # How to use
//!
//! Building the world data builds the resource from the [`ReflectionRegistryResourceBuilder`] in its
//! immutable resources (`aphyn_modules::add_default_modules_to` fills that builder with the engine's
//! reflectors). Systems read it through `ImmRes`, other code through the world's
//! `immutable_resources()`, and clone out the reflectors or fields they keep:
//!
//! ```ignore
//! use aphyn::*;
//!
//! fn find_position_field(res: &ReflectionRegistryResource, types: &TypesRegistryCache) -> Option<FfiArc<ReflectField>> {
//!     let transform = res.get_of::<LocalTransform>(types)?.as_struct()?;
//!     transform.field("position").cloned()
//! }
//! ```
//!
//! #### Registering your own types
//!
//! Game setup code registers its reflectors in the builder (the editor's inspector shows only
//! components it finds in the registry):
//!
//! ```ignore
//! use aphyn::*;
//!
//! #[derive(Component, Default, Clone, Reflectable)]
//! struct Health(u32);
//!
//! fn setup(mut ctx: AppInitCtx) {
//!     let mut imm = ctx.data.immutable_resources();
//!     imm.get_mut::<ReflectionRegistryResourceBuilder>().unwrap().register::<Health>(ctx.types);
//! }
//! ```
//!
//! # How to maintain
//!
//! [`ReflectionRegistryResource`] is a `#[repr(C)]` newtype over a `ReflectionRegistry` that derefs
//! to it. The registry is immutable once built, so the resource has no `DerefMut`, and nothing
//! extends it after init. [`ReflectionRegistryResourceBuilder`] is a newtype over
//! `ReflectionRegistryBuilder` (deref and deref-mut to it) only because the orphan rule forbids
//! implementing `ImmutableResourceBuilder` for the foreign builder here.

use std::ops::{Deref, DerefMut};

use aphyn_ecs::{ImmutableResource, ImmutableResourceBuilder};
use aphyn_reflection::{ReflectionRegistry, ReflectionRegistryBuilder};

#[repr(C)]
#[derive(Default, Clone, Debug)]
pub struct ReflectionRegistryResource(pub ReflectionRegistry);

impl ImmutableResource for ReflectionRegistryResource {}

impl Deref for ReflectionRegistryResource {
    type Target = ReflectionRegistry;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

#[repr(C)]
#[derive(Default)]
pub struct ReflectionRegistryResourceBuilder(pub ReflectionRegistryBuilder);

impl ImmutableResourceBuilder for ReflectionRegistryResourceBuilder {
    type Output = ReflectionRegistryResource;

    fn build(self) -> ReflectionRegistryResource {
        ReflectionRegistryResource(self.0.build())
    }
}

impl Deref for ReflectionRegistryResourceBuilder {
    type Target = ReflectionRegistryBuilder;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl DerefMut for ReflectionRegistryResourceBuilder {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}
