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