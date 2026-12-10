use std::{ffi::OsStr, path::Path};

use aphyn_asset_storage::AssetStorageResource;
use aphyn_ecs::{ResourcesHolderMut, ResourcesHolderRef};
use aphyn_gltf::{GltfPrimitive, GltfSkin};
use aphyn_math::{Mat4x3, Vec2, Vec3, Vec4};
use aphyn_render::{
    CoordinateSpaceType, MeshBatchingMode, MeshBatchingResource, RenderApiResource, StandardMesh, StandardMeshAssetMetadata,
    StandardMeshSkinData, StandardSkinVertex, StandardVertex,
};
use aphyn_serialization::*;

use crate::AssetLoader;

pub struct MeshHandleLoader<'a> {
    pub render_api: &'a RenderApiResource,
    pub mode: MeshBatchingMode,
    pub meshes: &'a mut AssetStorageResource<StandardMesh>,
}

impl<'a> MeshHandleLoader<'a> {
    pub fn from_world(res: ResourcesHolderMut<'a>) -> Option<Self> {
        Some(unsafe {
            Self {
                render_api: &*res.get_ptr::<RenderApiResource>()?,
                mode: batching_mode(res.get::<MeshBatchingResource>()),
                meshes: &mut *res.get_ptr::<AssetStorageResource<StandardMesh>>()?,
            }
        })
    }
}
impl<'a, S: Copy + SerializerCtxState<StandardMeshAssetMetadata>> AssetLoader<S> for MeshHandleLoader<'a> {
    type Asset = StandardMesh;
    type SelfWithAnotherLifetime<'r> = MeshHandleLoader<'r>;

    fn create_loader<'r>(res: ResourcesHolderMut<'r>) -> Option<Self::SelfWithAnotherLifetime<'r>> {
        Self::SelfWithAnotherLifetime::from_world(res)
    }

    fn get_related_asset_storage(&mut self) -> &mut AssetStorageResource<Self::Asset> {
        self.meshes
    }

    fn load_from_serialized(
        &mut self,
        mut ctx: SerializerCtx<S>,
        value: &SerializedValue,
        assets_dir_path: impl AsRef<Path>,
    ) -> Option<Self::Asset> {
        MeshLoader {
            render_api: self.render_api,
            mode: self.mode,
        }
        .load_from_deserialized(ctx.deserialize_default("", value), assets_dir_path)
    }
}

//

pub struct MeshLoader<'a> {
    pub render_api: &'a RenderApiResource,
    pub mode: MeshBatchingMode,
}

impl<'a> MeshLoader<'a> {
    pub fn from_world(res: ResourcesHolderRef<'a>) -> Option<Self> {
        Some(Self {
            render_api: res.get::<RenderApiResource>()?,
            mode: batching_mode(res.get::<MeshBatchingResource>()),
        })
    }

    pub fn load_from_serialized(&mut self, value: &SerializedValue, assets_dir_path: impl AsRef<Path>) -> Option<StandardMesh> {
        let mut err_handler = |err| println!("[{}:{}] {err}", file!(), line!());
        let mut ctx = SerializerCtx::new(PureSerializerCtxState, &mut err_handler);
        let value = ctx.deserialize_default::<StandardMeshAssetMetadata>("", value);

        self.load_from_deserialized(value, assets_dir_path)
    }
    pub fn load_from_deserialized(
        &mut self,
        value: StandardMeshAssetMetadata,
        assets_dir_path: impl AsRef<Path>,
    ) -> Option<StandardMesh> {
        if value.raw_mesh.as_str().is_empty() {
            return Some(self.render_api.create_mesh(self.mode, &[], &[], Some(value)));
        }

        let mut path = assets_dir_path.as_ref().to_path_buf();
        path.push(value.raw_mesh.as_str());

        let extension = path.extension().and_then(OsStr::to_str).map(str::to_ascii_lowercase);

        let (vertices, indices, skin) = match extension.as_deref() {
            Some("obj") => {
                let (vertices, indices) = load_obj_mesh(&path, &value)?;
                (vertices, indices, None)
            }
            Some("glb") => load_glb_mesh(&path, &value)?,
            _ => {
                println!(
                    "failed to load mesh {}: unsupported mesh format, expected .obj or .glb",
                    value.raw_mesh.as_str()
                );
                return None;
            }
        };

        let mesh = match skin {
            Some(skin) => self
                .render_api
                .create_skinned_mesh(self.mode, &vertices, &indices, skin, Some(value)),
            None => self.render_api.create_mesh(self.mode, &vertices, &indices, Some(value)),
        };

        Some(mesh)
    }
}

fn load_obj_mesh(path: &Path, value: &StandardMeshAssetMetadata) -> Option<(Vec<StandardVertex>, Vec<u32>)> {
    let mesh_data = match std::fs::read_to_string(path) {
        Ok(data) => data,
        Err(_err) => return None,
    };

    let obj = aphyn_wavefront::parse_obj(&mesh_data)?;

    let mut vertices = Vec::new();

    for face in obj.faces {
        let face = face.map(|vertex| {
            Some(StandardVertex {
                position: obj.positions.get(vertex.v).copied()?,
                color: [1.0; 4],
                normal: vertex.vn.map(|n| obj.normals.get(n).copied()).flatten()?,
                // calculated after the coordinate space and uv adjustments below
                tangent: [0.0; 4],
                uv: vertex.vt.map(|n| obj.texcoords.get(n).copied()).flatten()?,
            })
        });
        if face.iter().any(|f| f.is_none()) {
            return None;
        }
        vertices.extend(face.map(|o| o.unwrap()));
    }

    if value.coordinate_space == CoordinateSpaceType::RightHandZBack {
        for vertex in &mut vertices {
            vertex.position[2] *= -1.0;
            vertex.normal[2] *= -1.0;
        }
    } else if value.coordinate_space == CoordinateSpaceType::RightHandZUp {
        for vertex in &mut vertices {
            (vertex.position[1], vertex.position[2]) = (vertex.position[2], vertex.position[1]);
            (vertex.normal[1], vertex.normal[2]) = (vertex.normal[2], vertex.normal[1]);
        }
    }

    let mut indices = (0..vertices.len()).map(|i| i as u32).collect::<Vec<_>>();

    if value.has_clockwise_winding {
        if value.coordinate_space == CoordinateSpaceType::RightHandZBack
            || value.coordinate_space == CoordinateSpaceType::RightHandZUp
        {
            for i in 0..(indices.len() / 3) {
                let offset = i * 3;
                (indices[offset + 1], indices[offset + 2]) = (indices[offset + 2], indices[offset + 1])
            }
        }
    }

    if value.has_inverted_u {
        for vertex in &mut vertices {
            vertex.uv[0] = 1.0 - vertex.uv[0];
        }
    }
    if value.has_inverted_v {
        for vertex in &mut vertices {
            vertex.uv[1] = 1.0 - vertex.uv[1];
        }
    }

    for face in vertices.chunks_exact_mut(3) {
        let (tangent, bitangent) = calculate_tangent_bitangent(
            [0, 1, 2].map(|i| Vec3::from_array(face[i].position)),
            [0, 1, 2].map(|i| Vec2::from_array(face[i].uv)),
        );

        for vertex in face {
            vertex.tangent =
                calculate_tangent_handedness_by_orthogonalizing(Vec3::from_array(vertex.normal), tangent, bitangent).into_array();
        }
    }

    Some((vertices, indices))
}

fn load_glb_mesh(
    path: &Path,
    value: &StandardMeshAssetMetadata,
) -> Option<(Vec<StandardVertex>, Vec<u32>, Option<StandardMeshSkinData>)> {
    let raw_mesh = value.raw_mesh.as_str();

    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(err) => {
            println!("failed to load mesh {raw_mesh}: {err}");
            return None;
        }
    };

    let sub_mesh = value.sub_mesh.as_str();

    let primitives = match aphyn_gltf::read_glb_primitives(&bytes, (!sub_mesh.is_empty()).then_some(sub_mesh)) {
        Ok(primitives) => primitives,
        Err(err) => {
            println!("failed to load mesh {raw_mesh}: {err}");
            return None;
        }
    };

    // only a mesh read by name stays in bind space, so only then can it be skinned
    let skin = match sub_mesh.is_empty() {
        true => None,
        false => match aphyn_gltf::read_glb_skin(&bytes, sub_mesh) {
            Ok(skin) => skin,
            Err(err) => {
                println!("failed to load the skin of mesh {raw_mesh}: {err}");
                None
            }
        },
    };

    let mut vertices = Vec::new();
    let mut skin_vertices = Vec::new();
    let mut indices = Vec::new();

    for primitive in primitives {
        let (mut primitive_vertices, primitive_skin_vertices, primitive_indices, has_tangents) = glb_primitive_vertices(primitive);
        skin_vertices.extend(primitive_skin_vertices);

        // mirroring X keeps glTF's +Z front; it also turns glTF's CCW front faces into the engine's, so the winding stays
        for vertex in &mut primitive_vertices {
            vertex.position[0] *= -1.0;
            vertex.normal[0] *= -1.0;
            vertex.tangent[0] *= -1.0;
            vertex.tangent[3] *= -1.0;
        }

        if !has_tangents {
            generate_vertex_tangents(&mut primitive_vertices, &primitive_indices);
        }

        let offset = vertices.len() as u32;
        indices.extend(primitive_indices.into_iter().map(|index| index + offset));
        vertices.extend(primitive_vertices);
    }

    let skin = skin.map(|skin| glb_skin_data(skin, skin_vertices));

    Some((vertices, indices, skin))
}

fn glb_skin_data(skin: GltfSkin, vertices: Vec<StandardSkinVertex>) -> StandardMeshSkinData {
    let GltfSkin {
        joint_names,
        inverse_bind_matrices,
    } = skin;

    StandardMeshSkinData {
        vertices,
        inverse_bind_matrices: inverse_bind_matrices.into_iter().map(mirror_x_affine).collect(),
        joint_names: joint_names.into_iter().map(Into::into).collect(),
    }
}

// `S · m · S` with `S` mirroring X, the conversion the vertices get; `m` is a column-major glTF matrix
fn mirror_x_affine(m: [[f32; 4]; 4]) -> Mat4x3<f32> {
    let sign = |i: usize| if i == 0 { -1.0 } else { 1.0 };
    Mat4x3::from_array(std::array::from_fn(|column| {
        std::array::from_fn(|row| m[column][row] * sign(column) * sign(row))
    }))
}

// a vertex without joints gets zero weights, which the mesh binds to joint 0
fn glb_primitive_vertices(primitive: GltfPrimitive) -> (Vec<StandardVertex>, Vec<StandardSkinVertex>, Vec<u32>, bool) {
    let GltfPrimitive {
        positions,
        normals,
        tangents,
        uvs,
        colors,
        joints,
        weights,
        indices,
    } = primitive;

    let skin_vertex = |i: usize| StandardSkinVertex {
        joints: joints.as_ref().map_or([0; 4], |joints| joints[i].map(u32::from)),
        weights: match &joints {
            Some(_) => weights.as_ref().map_or([0.0; 4], |weights| weights[i]),
            None => [0.0; 4],
        },
    };

    // tangents are only meaningful next to the normals they were authored for
    let tangents = tangents.filter(|_| normals.is_some());
    let has_tangents = tangents.is_some();

    let vertex = |i: usize| StandardVertex {
        position: positions[i],
        normal: normals.as_ref().map_or([0.0; 3], |normals| normals[i]),
        tangent: tangents.as_ref().map_or([0.0; 4], |tangents| tangents[i]),
        color: colors.as_ref().map_or([1.0; 4], |colors| colors[i]),
        uv: uvs.as_ref().map_or([0.0; 2], |uvs| uvs[i]),
    };

    if normals.is_some() {
        let skin_vertices = (0..positions.len()).map(skin_vertex).collect();
        return (
            (0..positions.len()).map(vertex).collect(),
            skin_vertices,
            indices,
            has_tangents,
        );
    }

    // the glTF spec requires flat normals when they are missing, so every triangle gets its own vertices
    let mut vertices = Vec::with_capacity(indices.len());
    let skin_vertices = indices.iter().map(|&index| skin_vertex(index as usize)).collect();

    for triangle in indices.chunks_exact(3) {
        let [a, b, c] = [0, 1, 2].map(|i| Vec3::from_array(positions[triangle[i] as usize]));
        let normal = (b - a).cross(c - a);
        let normal = if normal.length_sq() > 0.0 {
            normal.normalized()
        } else {
            Vec3::Y
        };

        for &index in triangle {
            vertices.push(StandardVertex {
                normal: normal.into_array(),
                ..vertex(index as usize)
            });
        }
    }

    let indices = (0..vertices.len() as u32).collect();

    (vertices, skin_vertices, indices, false)
}

// todo: generate MikkTSpace tangents (mikktspace crate)
fn generate_vertex_tangents(vertices: &mut [StandardVertex], indices: &[u32]) {
    let mut accumulated = vec![(Vec3::splat(0.0f32), Vec3::splat(0.0f32)); vertices.len()];

    for triangle in indices.chunks_exact(3) {
        let triangle = [0, 1, 2].map(|i| triangle[i] as usize);
        let (tangent, bitangent) = calculate_tangent_bitangent(
            triangle.map(|i| Vec3::from_array(vertices[i].position)),
            triangle.map(|i| Vec2::from_array(vertices[i].uv)),
        );

        if !is_finite(tangent) || !is_finite(bitangent) {
            continue;
        }

        for i in triangle {
            accumulated[i].0 += tangent;
            accumulated[i].1 += bitangent;
        }
    }

    for (vertex, (tangent, bitangent)) in vertices.iter_mut().zip(accumulated) {
        let normal = Vec3::from_array(vertex.normal);
        let generated = (tangent.length_sq() > 0.0)
            .then(|| calculate_tangent_handedness_by_orthogonalizing(normal, tangent, bitangent))
            .filter(|tangent| tangent.into_array().iter().all(|c| c.is_finite()));

        vertex.tangent = generated.unwrap_or_else(|| perpendicular(normal).xyzn(1.0)).into_array();
    }
}

fn perpendicular(normal: Vec3<f32>) -> Vec3<f32> {
    let axis = if normal.x.abs() < 0.9 { Vec3::X } else { Vec3::Y };
    let perpendicular = normal.cross(axis);

    if perpendicular.length_sq() > 0.0 {
        perpendicular.normalized()
    } else {
        Vec3::X
    }
}

fn is_finite(v: Vec3<f32>) -> bool {
    v.into_array().iter().all(|c| c.is_finite())
}

pub fn calculate_tangent_handedness_by_orthogonalizing(normal: Vec3<f32>, tangent: Vec3<f32>, bitangent: Vec3<f32>) -> Vec4<f32> {
    let tangent = tangent.normalized();

    let tangent = (tangent - normal * normal.dot(tangent)).normalized();

    let handedness = if normal.cross(tangent).dot(bitangent) < 0.0 {
        -1.0
    } else {
        1.0
    };

    tangent.xyzn(handedness)
}

pub fn calculate_tangent_bitangent(pos: [Vec3<f32>; 3], uv: [Vec2<f32>; 3]) -> (Vec3<f32>, Vec3<f32>) {
    let edge1 = pos[1] - pos[0];
    let edge2 = pos[2] - pos[0];

    let duv1 = uv[1] - uv[0];
    let duv2 = uv[2] - uv[0];

    let r = 1.0 / (duv1.x * duv2.y - duv1.y * duv2.x);

    let tangent = (edge1 * duv2.y - edge2 * duv1.y) * r;

    let bitangent = (edge2 * duv1.x - edge1 * duv2.x) * r;

    (tangent.normalized(), bitangent.normalized())
}

pub(crate) fn batching_mode(resource: Option<&MeshBatchingResource>) -> MeshBatchingMode {
    resource.map(|resource| resource.mode).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use aphyn_math::Vec3;

    use super::*;

    #[test]
    fn mirrored_inverse_bind_matrix_matches_mirrored_vertices() {
        // column-major: rotation of 90 degrees around Y, then an offset of (1, 2, 3)
        let gltf = [
            [0.0, 0.0, -1.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [1.0, 0.0, 0.0, 0.0],
            [1.0, 2.0, 3.0, 1.0],
        ];
        let mirror = |v: Vec3<f32>| Vec3::new(-v.x, v.y, v.z);
        let point = Vec3::new(0.5, -1.0, 2.0);

        let original = Mat4x3::from_array(gltf.map(|column| [column[0], column[1], column[2]])).transform_point(point);
        let mirrored = mirror_x_affine(gltf).transform_point(mirror(point));

        assert_eq!(mirrored, mirror(original));
    }
}
