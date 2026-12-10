use std::collections::HashMap;

use aphyn_asset_storage::AssetStorageResource;
use aphyn_ecs::{EntitiesHolderRef, EntityId, WorldDataMut};
use aphyn_ffi::{FfiOption, FfiString, FfiVec};
use aphyn_math::{Aabb, Mat4x3};
use aphyn_render::{StandardMesh, StandardMeshSkin};
use aphyn_transform::{GlobalTransform, NameComponent, ParentComponent};

use crate::{MeshComponent, SkinnedMeshComponent, SkinnedMeshJointResolverComponent};

pub fn resolve_skinned_mesh_joints(world: WorldDataMut) {
    let (res, mut entities, _) = world.into_tuple_mut();
    let Some(meshes) = res.get::<AssetStorageResource<StandardMesh>>() else {
        return;
    };

    let pending = entities
        .as_ref()
        .query::<(EntityId, &SkinnedMeshJointResolverComponent, Option<&MeshComponent>)>()
        .iter()
        .map(|(entity, resolver, mesh)| (entity, resolver.skeleton_root, mesh.map(|mesh| mesh.mesh.clone())))
        .collect::<Vec<_>>();

    for (entity, root, mesh) in pending {
        // waits until the entity has a loaded mesh
        let Some(mesh) = mesh.and_then(|mesh| meshes.get(&mesh)) else {
            continue;
        };

        match mesh.skin() {
            Some(skin) => {
                let joints = resolve_joints(entities.as_ref(), root, skin.joint_names(), entity);
                match entities.get_component_mut::<SkinnedMeshComponent>(entity) {
                    Some(skinned) => skinned.joints = joints,
                    None => {
                        let _ = entities.add_component(entity, SkinnedMeshComponent { joints });
                    }
                }
            }
            None => eprintln!("joints of entity {entity:?} not resolved: its mesh has no skin"),
        }

        entities.remove_component::<SkinnedMeshJointResolverComponent>(entity);
    }
}

// the first entity of each joint name, depth-first from `root` (included); unmatched joints stay empty
fn resolve_joints(entities: EntitiesHolderRef, root: EntityId, joint_names: &[FfiString], entity: EntityId) -> FfiVec<EntityId> {
    let mut by_name = HashMap::<&str, EntityId>::new();
    let mut stack = vec![root];

    while let Some(current) = stack.pop() {
        if !entities.contains_entity(current) {
            continue;
        }
        if let Some(name) = entities.get_component::<NameComponent>(current) {
            by_name.entry(&name.0).or_insert(current);
        }
        if let Some(parent) = entities.get_component::<ParentComponent>(current) {
            stack.extend(parent.children().iter().rev());
        }
    }

    joint_names
        .iter()
        .map(|name| {
            let joint = by_name.get(name.as_str()).copied();
            if joint.is_none() {
                eprintln!("joint \"{}\" of entity {entity:?} not found below {root:?}", name.as_str());
            }
            joint.unwrap_or(EntityId::EMPTY)
        })
        .collect()
}

// per joint `global · inverse bind` into `matrices`, returns the bounds of the skinned vertices;
// a missing joint keeps its vertices in bind pose at `fallback`
pub(crate) fn skinning_matrices(
    entities: EntitiesHolderRef,
    skin: &StandardMeshSkin,
    joints: &[EntityId],
    fallback: &Mat4x3<f32>,
    matrices: &mut FfiVec<Mat4x3<f32>>,
) -> Option<Aabb> {
    joint_matrices(
        entities,
        skin.inverse_bind_matrices(),
        skin.joint_bounds(),
        joints,
        fallback,
        matrices,
    )
}

fn joint_matrices(
    entities: EntitiesHolderRef,
    inverse_bind_matrices: &[Mat4x3<f32>],
    joint_bounds: &[FfiOption<Aabb>],
    joints: &[EntityId],
    fallback: &Mat4x3<f32>,
    matrices: &mut FfiVec<Mat4x3<f32>>,
) -> Option<Aabb> {
    let mut bounds = None::<Aabb>;

    for (i, inverse_bind) in inverse_bind_matrices.iter().enumerate() {
        let global = joints
            .get(i)
            .and_then(|joint| entities.get_component::<GlobalTransform>(*joint))
            .map(|global| global.scale_rotation.into_4x3_with_offset(global.position));
        let matrix = match global {
            Some(global) => global.combine(inverse_bind),
            None => *fallback,
        };
        matrices.push(matrix);

        if let Some(joint_bounds) = joint_bounds.get(i).and_then(FfiOption::as_ref) {
            let joint_bounds = joint_bounds.transformed(&matrix);
            bounds = Some(bounds.map_or(joint_bounds, |bounds| bounds.union(&joint_bounds)));
        }
    }

    bounds
}

#[cfg(test)]
mod tests {
    use aphyn_ecs::*;
    use aphyn_ffi::{FfiOption, FfiSmallString};
    use aphyn_math::{Aabb, Mat3x3, Mat4x3, Vec3};
    use aphyn_transform::{GlobalTransform, NameComponent, ParentComponent};

    use super::*;

    #[test]
    fn joints_resolve_by_name_depth_first() {
        let mut world = WorldData::default();
        let mut data = world.as_mut();
        let mut entities = data.entities_mut();

        let mut named = |name: &str| {
            let entity = entities.create_entity();
            entities
                .add_component(entity, NameComponent(FfiSmallString::from(name)))
                .ok()
                .unwrap();
            entity
        };
        let (root, arm, hand, other_hand) = (named("root"), named("arm"), named("hand"), named("hand"));

        entities
            .add_component(root, ParentComponent::new_unchecked(vec![arm, other_hand].into()))
            .ok()
            .unwrap();
        entities
            .add_component(arm, ParentComponent::new_unchecked(vec![hand].into()))
            .ok()
            .unwrap();

        let names = ["hand", "root", "missing"].map(FfiString::from);
        let joints = resolve_joints(entities.as_ref(), root, &names, root);
        assert_eq!(joints.as_slice(), [hand, root, EntityId::EMPTY]);

        let joints = resolve_joints(entities.as_ref(), arm, &names, root);
        assert_eq!(joints.as_slice(), [hand, EntityId::EMPTY, EntityId::EMPTY]);
    }

    #[test]
    fn joint_matrices_follow_joints_and_bound_their_vertices() {
        let mut world = WorldData::default();
        let mut data = world.as_mut();
        let mut entities = data.entities_mut();

        let joint = entities.create_entity();
        entities
            .add_component(
                joint,
                GlobalTransform {
                    position: Vec3::new(0.0, 2.0, 0.0),
                    scale_rotation: Mat3x3::IDENTITY,
                },
            )
            .ok()
            .unwrap();

        let fallback = Mat4x3::offset(Vec3::new(5.0, 0.0, 0.0));
        let x_range = |min: f32, max: f32| Aabb::new(Vec3::new(min, 0.0, 0.0), Vec3::new(max, 0.0, 0.0));

        let mut matrices = FfiVec::new();
        let bounds = joint_matrices(
            entities.as_ref(),
            &[Mat4x3::offset(Vec3::new(-1.0, 0.0, 0.0)), Mat4x3::IDENTITY],
            &[FfiOption::Some(x_range(1.0, 2.0)), FfiOption::Some(x_range(0.0, 0.0))],
            &[joint, EntityId::EMPTY],
            &fallback,
            &mut matrices,
        );

        assert_eq!(matrices.as_slice(), [Mat4x3::offset(Vec3::new(-1.0, 2.0, 0.0)), fallback]);
        assert_eq!(bounds, Some(Aabb::new(Vec3::new(0.0, 0.0, 0.0), Vec3::new(5.0, 2.0, 0.0))));
    }
}
