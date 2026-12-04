//! # aphyn_gltf
//!
//! Reads mesh geometry from binary glTF 2.0 (`.glb`) files into plain attribute arrays and
//! triangle-list indices. It wraps the [`gltf`] crate and is the building block the engine's mesh
//! asset loader uses to turn `.glb` payloads into renderable geometry. Materials, textures, skins
//! and animations are not read yet.
//!
//! # How to use
//!
//! #### Read every mesh of the default scene
//!
//! [`read_glb_primitives`] with no sub-mesh walks the default scene (the first scene when none is
//! marked default) and returns one [`GltfPrimitive`] per primitive of every mesh instance, with the
//! node transforms baked into the attributes. A mesh used by several nodes appears once per node.
//!
//! ```
//! # fn glb(json: &str, bin: &[u8]) -> Vec<u8> {
//! #     let mut json = json.as_bytes().to_vec();
//! #     json.resize(json.len().next_multiple_of(4), b' ');
//! #     let mut bin = bin.to_vec();
//! #     bin.resize(bin.len().next_multiple_of(4), 0);
//! #     let mut out = Vec::new();
//! #     out.extend(b"glTF");
//! #     out.extend(2u32.to_le_bytes());
//! #     out.extend(((28 + json.len() + bin.len()) as u32).to_le_bytes());
//! #     out.extend((json.len() as u32).to_le_bytes());
//! #     out.extend(b"JSON");
//! #     out.extend(json);
//! #     out.extend((bin.len() as u32).to_le_bytes());
//! #     out.extend(b"BIN\0");
//! #     out.extend(bin);
//! #     out
//! # }
//! # let positions: Vec<u8> = [0.0f32, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0].iter().flat_map(|f| f.to_le_bytes()).collect();
//! # let file = glb(r#"{
//! #     "asset": { "version": "2.0" },
//! #     "buffers": [{ "byteLength": 36 }],
//! #     "bufferViews": [{ "buffer": 0, "byteLength": 36 }],
//! #     "accessors": [{ "bufferView": 0, "componentType": 5126, "count": 3, "type": "VEC3", "min": [0, 0, 0], "max": [1, 1, 0] }],
//! #     "meshes": [{ "name": "triangle", "primitives": [{ "attributes": { "POSITION": 0 } }] }],
//! #     "nodes": [{ "mesh": 0, "translation": [0, 0, 5] }, { "mesh": 0 }],
//! #     "scenes": [{ "nodes": [0, 1] }],
//! #     "scene": 0
//! # }"#, &positions);
//! use aphyn_gltf::read_glb_primitives;
//!
//! // `file` holds a .glb with one triangle mesh placed by two nodes, the first moved to z = 5
//! let primitives = read_glb_primitives(&file, None).unwrap();
//!
//! assert_eq!(primitives.len(), 2);
//! assert_eq!(primitives[0].positions[1], [1.0, 0.0, 5.0]);
//! assert_eq!(primitives[1].positions[1], [1.0, 0.0, 0.0]);
//! assert_eq!(primitives[0].indices, [0, 1, 2]);
//! assert!(primitives[0].normals.is_none());
//! ```
//!
//! #### Read one mesh by name
//!
//! With `Some(name)` only the first mesh of that name is read, in its own local space (no node
//! transform). A missing name is a [`GltfError::MeshNotFound`].
//!
//! ```
//! # fn glb(json: &str, bin: &[u8]) -> Vec<u8> {
//! #     let mut json = json.as_bytes().to_vec();
//! #     json.resize(json.len().next_multiple_of(4), b' ');
//! #     let mut bin = bin.to_vec();
//! #     bin.resize(bin.len().next_multiple_of(4), 0);
//! #     let mut out = Vec::new();
//! #     out.extend(b"glTF");
//! #     out.extend(2u32.to_le_bytes());
//! #     out.extend(((28 + json.len() + bin.len()) as u32).to_le_bytes());
//! #     out.extend((json.len() as u32).to_le_bytes());
//! #     out.extend(b"JSON");
//! #     out.extend(json);
//! #     out.extend((bin.len() as u32).to_le_bytes());
//! #     out.extend(b"BIN\0");
//! #     out.extend(bin);
//! #     out
//! # }
//! # let positions: Vec<u8> = [0.0f32, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0].iter().flat_map(|f| f.to_le_bytes()).collect();
//! # let file = glb(r#"{
//! #     "asset": { "version": "2.0" },
//! #     "buffers": [{ "byteLength": 36 }],
//! #     "bufferViews": [{ "buffer": 0, "byteLength": 36 }],
//! #     "accessors": [{ "bufferView": 0, "componentType": 5126, "count": 3, "type": "VEC3", "min": [0, 0, 0], "max": [1, 1, 0] }],
//! #     "meshes": [{ "name": "triangle", "primitives": [{ "attributes": { "POSITION": 0 } }] }],
//! #     "nodes": [{ "mesh": 0, "translation": [0, 0, 5] }],
//! #     "scenes": [{ "nodes": [0] }]
//! # }"#, &positions);
//! use aphyn_gltf::{GltfError, read_glb_primitives};
//!
//! let primitives = read_glb_primitives(&file, Some("triangle")).unwrap();
//! assert_eq!(primitives[0].positions[1], [1.0, 0.0, 0.0]);
//!
//! assert!(matches!(read_glb_primitives(&file, Some("missing")), Err(GltfError::MeshNotFound(_))));
//! assert!(matches!(read_glb_primitives(b"{\"asset\":{}}", None), Err(GltfError::NotGlb)));
//! ```
//!
//! In a running engine you rarely call this yourself: the mesh asset loader in
//! `aphyn_asset_loading` reads a mesh asset's `.glb` payload through it, fills in missing
//! attributes, converts the axes and builds engine vertices.
//!
//! # How to maintain
//!
//! **Faithful data only.** The output keeps glTF's conventions: right-handed, +Y up, counter-clockwise
//! front faces, UV origin at the top left. Optional attributes (`NORMAL`, `TANGENT`, `TEXCOORD_0`,
//! `COLOR_0`) stay `None` when absent. Defaults, flat normals, tangent generation and axis conversion
//! are the caller's job, so they can differ per consumer.
//!
//! **GLB only.** Input without the `glTF` magic is rejected before parsing ([`GltfError::NotGlb`]),
//! and a buffer with a URI is [`GltfError::ExternalBuffer`]: only the embedded BIN chunk is resolved.
//! Parsing goes through `gltf::Gltf::from_slice`, which validates the document; with none of the
//! crate's extension features enabled, any `extensionsRequired` entry (Draco, meshopt, mesh
//! quantization, ...) fails that validation and surfaces as [`GltfError::Gltf`].
//!
//! **Primitives.** `TRIANGLES` indices pass through (a trailing partial triangle is dropped),
//! `TRIANGLE_STRIP` and `TRIANGLE_FAN` are converted to lists with the spec's winding, and point and
//! line modes are skipped. A primitive without indices gets `0..vertex_count`. Every optional
//! attribute must have as many elements as `POSITION` and every index must be in range, otherwise
//! the read fails, so callers can index the arrays without checks.
//!
//! **Transforms.** Scene nodes are walked depth-first, multiplying parent × local matrices
//! (`aphyn_math::Mat4x4` and glTF share the column-major layout). For a non-identity matrix positions
//! are transformed by it, normals by the inverse transpose of its upper 3x3, tangent directions by
//! the upper 3x3, and both are renormalized. A negative determinant (mirroring) negates the tangent
//! handedness `w` and swaps the winding of every triangle so faces keep pointing outward. A node
//! reached twice (a cycle in a malformed file) is [`GltfError::NodeCycle`] instead of endless
//! recursion.

use std::fmt;

use aphyn_math::{Mat3x3, Mat4x4, Vec3};
use gltf::{buffer::Source, mesh::Mode};

#[derive(Debug, Default, Clone, PartialEq)]
pub struct GltfPrimitive {
    pub positions: Vec<[f32; 3]>,
    pub normals: Option<Vec<[f32; 3]>>,
    pub tangents: Option<Vec<[f32; 4]>>,
    pub uvs: Option<Vec<[f32; 2]>>,
    pub colors: Option<Vec<[f32; 4]>>,
    pub indices: Vec<u32>,
}

#[derive(Debug)]
pub enum GltfError {
    NotGlb,
    Gltf(gltf::Error),
    ExternalBuffer(String),
    NoScene,
    NodeCycle(usize),
    MeshNotFound(String),
    MissingPositions { mesh: String },
    AttributeCountMismatch { mesh: String },
    IndexOutOfRange { mesh: String },
}

impl fmt::Display for GltfError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            GltfError::NotGlb => write!(f, "not a binary glTF (.glb) file"),
            GltfError::Gltf(err) => write!(f, "{err}"),
            GltfError::ExternalBuffer(uri) => write!(f, "external buffer \"{uri}\" is not supported, only the embedded BIN chunk"),
            GltfError::NoScene => write!(f, "the file has no scene"),
            GltfError::NodeCycle(node) => write!(f, "node {node} is reached twice in the scene hierarchy"),
            GltfError::MeshNotFound(name) => write!(f, "no mesh named \"{name}\""),
            GltfError::MissingPositions { mesh } => write!(f, "a primitive of mesh \"{mesh}\" has no positions"),
            GltfError::AttributeCountMismatch { mesh } => {
                write!(f, "a primitive of mesh \"{mesh}\" has attributes of different lengths")
            }
            GltfError::IndexOutOfRange { mesh } => write!(f, "a primitive of mesh \"{mesh}\" has an index out of range"),
        }
    }
}

impl std::error::Error for GltfError {}

pub fn read_glb_primitives(glb: &[u8], sub_mesh: Option<&str>) -> Result<Vec<GltfPrimitive>, GltfError> {
    // todo: maybe support .gltf (JSON with base64 or external buffers)
    if !glb.starts_with(b"glTF") {
        return Err(GltfError::NotGlb);
    }

    let gltf = gltf::Gltf::from_slice(glb).map_err(GltfError::Gltf)?;

    if let Some(uri) = gltf.buffers().find_map(|buffer| match buffer.source() {
        Source::Uri(uri) => Some(uri.to_string()),
        Source::Bin => None,
    }) {
        return Err(GltfError::ExternalBuffer(uri));
    }

    let blob = gltf.blob.as_deref();
    let mut primitives = Vec::new();

    match sub_mesh {
        Some(name) => {
            let mesh = gltf
                .meshes()
                .find(|mesh| mesh.name() == Some(name))
                .ok_or_else(|| GltfError::MeshNotFound(name.to_string()))?;

            read_mesh(&mesh, blob, &Mat4x4::IDENTITY, &mut primitives)?;
        }
        None => {
            let scene = gltf
                .default_scene()
                .or_else(|| gltf.scenes().next())
                .ok_or(GltfError::NoScene)?;
            let mut visited = vec![false; gltf.nodes().len()];

            for node in scene.nodes() {
                read_node(&node, blob, &Mat4x4::IDENTITY, &mut visited, &mut primitives)?;
            }
        }
    }

    Ok(primitives)
}

fn read_node(
    node: &gltf::Node,
    blob: Option<&[u8]>,
    parent: &Mat4x4<f32>,
    visited: &mut [bool],
    primitives: &mut Vec<GltfPrimitive>,
) -> Result<(), GltfError> {
    if std::mem::replace(&mut visited[node.index()], true) {
        return Err(GltfError::NodeCycle(node.index()));
    }

    let matrix = *parent * Mat4x4::from_array(node.transform().matrix());

    if let Some(mesh) = node.mesh() {
        read_mesh(&mesh, blob, &matrix, primitives)?;
    }

    for child in node.children() {
        read_node(&child, blob, &matrix, visited, primitives)?;
    }

    Ok(())
}

fn read_mesh(
    mesh: &gltf::Mesh,
    blob: Option<&[u8]>,
    matrix: &Mat4x4<f32>,
    primitives: &mut Vec<GltfPrimitive>,
) -> Result<(), GltfError> {
    let mesh_name = || {
        mesh.name()
            .map(str::to_string)
            .unwrap_or_else(|| format!("#{}", mesh.index()))
    };

    for primitive in mesh.primitives() {
        let mode = primitive.mode();

        if !matches!(mode, Mode::Triangles | Mode::TriangleStrip | Mode::TriangleFan) {
            continue;
        }

        let reader = primitive.reader(|buffer| match buffer.source() {
            Source::Bin => blob,
            Source::Uri(_) => None,
        });

        let positions = reader
            .read_positions()
            .ok_or_else(|| GltfError::MissingPositions { mesh: mesh_name() })?
            .collect::<Vec<_>>();
        let count = positions.len();

        let normals = reader.read_normals().map(|iter| iter.collect::<Vec<_>>());
        let tangents = reader.read_tangents().map(|iter| iter.collect::<Vec<_>>());
        let uvs = reader.read_tex_coords(0).map(|iter| iter.into_f32().collect::<Vec<_>>());
        let colors = reader.read_colors(0).map(|iter| iter.into_rgba_f32().collect::<Vec<_>>());

        let lengths = [
            normals.as_ref().map(Vec::len),
            tangents.as_ref().map(Vec::len),
            uvs.as_ref().map(Vec::len),
            colors.as_ref().map(Vec::len),
        ];

        if lengths.into_iter().flatten().any(|len| len != count) {
            return Err(GltfError::AttributeCountMismatch { mesh: mesh_name() });
        }

        let indices = match reader.read_indices() {
            Some(indices) => indices.into_u32().collect::<Vec<_>>(),
            None => (0..count as u32).collect(),
        };

        if indices.iter().any(|&index| index as usize >= count) {
            return Err(GltfError::IndexOutOfRange { mesh: mesh_name() });
        }

        let mut primitive = GltfPrimitive {
            positions,
            normals,
            tangents,
            uvs,
            colors,
            indices: to_triangle_list(mode, &indices),
        };

        if *matrix != Mat4x4::IDENTITY {
            transform_primitive(&mut primitive, matrix);
        }

        primitives.push(primitive);
    }

    Ok(())
}

fn to_triangle_list(mode: Mode, indices: &[u32]) -> Vec<u32> {
    let triangle_count = indices.len().saturating_sub(2);

    match mode {
        Mode::TriangleStrip => (0..triangle_count)
            .flat_map(|i| [indices[i], indices[i + 1 + i % 2], indices[i + 2 - i % 2]])
            .collect(),
        Mode::TriangleFan => (0..triangle_count)
            .flat_map(|i| [indices[i + 1], indices[i + 2], indices[0]])
            .collect(),
        _ => indices[..indices.len() - indices.len() % 3].to_vec(),
    }
}

fn transform_primitive(primitive: &mut GltfPrimitive, matrix: &Mat4x4<f32>) {
    let m = matrix.as_array();
    let linear = Mat3x3::from_array([
        [m[0][0], m[0][1], m[0][2]],
        [m[1][0], m[1][1], m[1][2]],
        [m[2][0], m[2][1], m[2][2]],
    ]);
    let offset = Vec3::new(m[3][0], m[3][1], m[3][2]);
    let normal_matrix = linear.inverse().map(|inverse| inverse.transposed()).unwrap_or(linear);
    let is_mirrored = linear.determinant() < 0.0;

    for position in &mut primitive.positions {
        *position = (linear * Vec3::from_array(*position) + offset).into_array();
    }

    for normal in primitive.normals.iter_mut().flatten() {
        *normal = normalized_or(normal_matrix * Vec3::from_array(*normal), *normal);
    }

    for tangent in primitive.tangents.iter_mut().flatten() {
        let [x, y, z, w] = *tangent;
        let [x, y, z] = normalized_or(linear * Vec3::new(x, y, z), [x, y, z]);
        *tangent = [x, y, z, if is_mirrored { -w } else { w }];
    }

    if is_mirrored {
        for triangle in primitive.indices.chunks_exact_mut(3) {
            triangle.swap(1, 2);
        }
    }
}

fn normalized_or(v: Vec3<f32>, fallback: [f32; 3]) -> [f32; 3] {
    if v.length_sq() > 0.0 {
        v.normalized().into_array()
    } else {
        fallback
    }
}
