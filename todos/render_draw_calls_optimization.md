# Draw calls optimization

Draw call optimization lies in combining render passes.

Render passes can differ by (and thus are separated because):
- Render pass details
- Vertex/Index buffers
- Shaders (and their precompilation directives)
- Uniform/Storage buffers
- Texture bindings

x There's nothing much possible to do with Render pass details
x Combining shaders is a huge and too complex task for now
- Instance buffers are not configurable, so they can be adjusted as needed
v Texture bindings can be combined using Texture atlases
v Uniform buffers can be combined using Storage buffers and index
v Storage buffers can be combined using Storage buffers and index+offset
v Vertex buffers can be combined using Cpu/Gpu vertex batching

## Idea 1

Material template defines a list of passes with each having:
- shader
- 

## Idea of uniform buffers combining

There's a precompilation directive that defines whether uniform buffers are combined into storage buffers.
When it's false, the shader uses a uniform buffer for its per-material values.
When it's true, the shader uses a storage buffer and index for its per-material values.

Every shader has:
- bind group 0 is reserved for global engine inputs:
    - Time, view matrices, lights count, etc.
- bind group 1 is reserved for engine per-material inputs:
    - material uniform buffer OR material storage buffer (material index is per-instance or per-vertex data)
- bind group 2 is custom data:
    - (other) uniform buffers, (other) storage buffers, textures, samplers

??? Where to put material index? Can be added as u8 to both StandardVertex and StandardInstance. Then how to know whether to use vertex or index?

## Idea of storage buffers combining

Same as uniform buffers, but material_data storage buffer also stores other storage buffer offset and size.
Shaders should use it to read storage buffers in these bounds.

When combining buffers, cpu just puts everything into a single buffer, calculates offsets and writes them to a material_data storage buffer

## Idea of texture buffers combining

Texture Atlas assets can be defined. In this case, when loading textures are combined into a single texture atlas.

Atlasses have alignment (like 128 pixels). This all textures in this atlas are stored with 128x128 (example) alignment.
This is for mip maps generation - mip levels are generated down to this alignment, so that textures are not blurred between each other on last mip levels.

When assigning to a shader, the atlas is bound as a texture and "sprites" are bound using a storage buffer.
This way the shader can sample the texture using diffent sprite uv (offset+scale).

The same applies for color, roughness, metallic, ao.

??? samplers may leak pixels because of interpolation. This ca be fixed by introducing gaps between sprites.

## Idea of vertex buffers combining

Simple cpu vertex batching.

When rendering instanced geometry (and it is always instanced (when not batched ui) for materials), don't write and draw-with temp instance buffer, write and deaw-with a temp vertex buffer with all the vertex*instance entries inside them.

## Idea of gpu-based batching

Both CPU and GPU batching exist, chosen by `aphyn_render::MeshBatchingResource` (CPU by default; changing it converts every mesh).

Implemented (replaced the CPU vertex batching of `StandardMesh`es): `aphyn_render::MeshArena` and the material feature of `aphyn_render_features`. Differences from the idea below: `BatchRequest` also carries `instance_index` (the copy shader transforms to world space), defrag moves contiguous runs so each pass needs at most 2 requests, and `BatchedMeshComponent`s are always written into the batch buffers by the CPU.

All StandardMeshes are stored in a single GpuVertexBuffer and a single GpuIndexBuffer. They all store their offset and size into shared Gpu index buffer and gpu vertex buffer.
StandardMeshes can be loaded - they just append to the shared buffers.
StandardMeshes can be unloaded. When a StandardMesh is destroyed, the "freed" regions are remembered into a cpu buffer.
Before rendering, a compute shader is scheduled for some of the meshes (not all - we can distribute the work among frames). The compute shader copies the copy regions that overlap into a separate temp buffer on pass 1. On pass 2 the shader copies everything from a temp buffer to it's final place as well as it copies the shifted elements to their final place. The triangles rate is limited by a rust constant.

Each frame the cpu iterates through materials and stores their instances into a FrameInstanceBuffer. The instances of the same material are located closer to each other (it's already done in gathering render passes from render features and sorting them).
(Everything below is executed after gathering and sorting passes registered by RenderFeatures).
Each frame a cpu forms a list of virtual "draw calls". It decides what instances are batched together and what are not. It forms 2 lists: Vec<BatchRequest> each being BatchRequest { src_mesh_vertex_buffer_offset: u32, dst_batch_vertex_buffer_offset: u32, vertex_copy_size: u32, src_mesh_index_buffer_offset: u32, dst_batch_index_buffer_offset: u32, index_copy_size: u32, base_vertex_index: u32 } and a Vec<VirtualDrawCall> with each being either VirtualDrawCall::Instanced { mesh_buffer_offset: u32, mesh_buffer_size: u32, instance_buffer_offset: u32, instance_buffer_size: u32 } or VirtualDrawCall::Batched { batch_buffer_index_offset: u32, batch_buffer_index_count: u32 }.

BatchRequest storage buffer also has a uniform buffer that stores the amount of storage buffer entries.

Cpu BatchedMeshComponent can also participate there - the cpu just executes "its own BatchRequest entries" and appeands to the VirtualDrawCall entries.

BatchRequest entries are passed to gpu using a storage buffer. The entries are ordered by dst_batch_buffer_offset. To find its BatchRequest storage buffer entry, the shader uses binary search: it starts in the middle entry, checks whether shader index is in BatchRequest bounds - if in bounds, execute copying, otherwise - execute the next step of the binary search. A single shader invocation copies both: a single vertex and a single index (but still checks whether it is not out-of bounds, so sometimes the shader invocation results in only copying a vertex and skipping the index copying or vice versa).

The gpu is then dispatched:
- A 2-pass compute shader "defragments" a part of the shared mesh buffer (both index buffer and vertex buffer).
- A single compute shader pass that executes the BatchRequest commands and copies data from the mesh buffer into the batch buffer.
    - Every shader invocation copies a single vertex and a single index from src_mesh_buffer to a single vertex and a single index of dst_batch_buffer.
- a single draw call for every batch
- a single draw call for every instanced draw