# Prioritized

12. increase scene camera far plane
11. resources viewer window?
10. build window
9. implement animator and state (infrastructure and window). Also, add events to animation, not only keyframes (events just write the data as the keyframes do, but they don't interpolate and don't hold (repeatedly update) the value).
8. use reflection for prefab spawning instead of serialization
7. fbx import
6. implement engine assets (like in Unity they have Assets folder and Packages folder in the Project window). Use "aphyn" virtual subfolder and prohibit using this name for user-made assets
5. drag-drop files to move/assign them (and implement asset picker)
4. optimize hierarchy window (when there are too many entities)
3. console window
2. Materials that have configurations that change render pipeline configuration (e.g. culling)
1. shader runtime define switching and recompilation (global and configurable material-scoped)

# Later

- implement custom simple reflection-based inspector
    - convenient LayerMask inspector
    - labels
    - (draggable) input fields
    - checkbox
    - buttons
    - horizontal/vertical layout
    - scrollview
    - dropdown
    - slider
    - color picker
    - collections?
    - curve?
- consider deffered rendering to optimize draw-calls overload (on igpu)
- implement visibility buffer and checks (occlusion culling)
- optimize draw calls
    - optional vertex batching controlled with a checkbox (? mesh-based or material-based)
    - allow using storage buffer to combine different uniform buffers into a single draw call
    - combine same passes of different materials
    - allow combining textures into atlases to combine different materials into a single draw call
- make gpu batching universal (allows multiple big meshes) and not limited to the size of 2 pages of vertex arena. GPU batching works better on discrete gpu. Integrated gpu handles both cpu and gpu batching with similar performance
- separate render world+thread that only shortly sync with the simulation world to pass data, so that rendering and simulation can happen at the same time
- sub-prefab and prefab variants
- assets packing when building
- allow using AnyTypeId, generic-type-id instead of the typename in systems and render features
- render UI after transparents (needs canvas and rendering all objects without depth buffer - back-to-front with depth being more important than saving draw calls, so batches are teared if there's a different-material object in the middle)
- undo in editor
- make ssr thickness depth-dependent
- SSGI
- verify fonts and their import
- allow configuring systems and RenderFeatures that are run in a scene
- allow temporarily "maximizing" editor windows
- loading screen
- SSGI
- subsurface scattering
- cubemaps support
- stencil buffer?
- describe project structure and architecture better for claude
- improve editor playmode performance:
    - optimize update_hierarchy_window_system
- implement FXAA (Fast Approximate Anti-Aliasing)
- view the game with the highlited mesh triangles' edges
- allow spawning entities directly into the right archetype (optimization)
- use pure serializer if no transserializer available
- maybe add scroll with automatic visibility to dynamic dropdown
- other "todo"s throughout the project
- support saving assets (and project files changes: create/rename/delete) in play mode
- dynamic shadowmap allocations inside shadowmap atlas
- point light shadows (cube faces in the shadow atlas)
- store archetype indices in a query in a sorted way (they are already sorted - we just need to wrap it so they are 100% sorted). Also, when looking for index in this array, use binary search, not linear search. Probably checking indices is redundant also - need to check.
- implement custom inspectors with multiple layers:
    - automatic reflection-based
    - imgui-like
    - html-css-like