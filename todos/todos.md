# 1st day

13. fix entity-to-id-and-back issue from github
12. make sure prefab root entity is the first one serialized
11. implement engine assets (like in Unity they have Assets folder and Packages folder in the Project window). Use "aphyn" virtual subfolder and prohibit using this name for user-made assets
10. allow using AnyTypeId, generic-type-id instead of the typename in systems and render features
9. show opened asset with different kind of selection
8. drag-drop files to move/assign them
7. convenient LayerMask inspector
6. turn Disableable (both local and global) bool into Disabled (both local and global) marker component 
5. (editor) scroll while RMB pressed changes camera movement speed
4. compact matrix visualization in inspector
3. when interacting with scene window, stop editing input fields
2. refactor/optimize/make-prettier lib compilation waiting
1. optimize hierarchy window (when there are too many entities)

# 2nd day

15. implement animator and state (infrastructure and window). Also, add events to animation, not only keyframes (events just write the data as the keyframes do, but they don't interpolate and don't hold (repeatedly update) the value).
14. support running the game at non-native resolutions
13. use reflection for prefab spawning instead of serialization
12. fbx import
11. refactor scenes
    - rename current Scene into MultiPrefab
    - create a separate scene that contains entities+components AND resources
    - scenes should exist for bootstrap only
    - scenes are not loadable assets - they are pre-built assets
    - scenes are opened and spawned (entities spawned, components assigned, resources inserted) after app-init and before ecs start schedule
    - resources are serializable
    - editor has a selected scene. Editor can run any scene that is selected (or empty scene otherwise).
10. instantiate prefabs in editor (probably need to support prefabs as part of other prefabs and overrides)
9. console window
8. make gpu batching universal (allows multiple big meshes) and not limited to the size of 2 pages of vertex arena. GPU batching works better on discrete gpu. Integrated gpu handles both cpu and gpu batching with similar performance
7. occlusion culling (visibility passes&buffers)
6. separate render world+thread that only shortly sync with the simulation world to pass data, so that rendering and simulation can happen at the same time
5. Materials that have configurations that change render pipeline configuration (e.g. culling)
4. implement visibility buffer and checks (occlusion culling)
3. optimize rendering
    - upload geometry
    - MaterialRenderFeature::gather
    - RenderFeatureRegistry::collect_passes
    - too many draw calls
        - optional vertex batching controlled with a checkbox (? mesh-based or material-based)
        - allow using storage buffer to combine different uniform buffers into a single draw call
        - combine same passes of different materials
        - allow combining textures into atlases to combine different materials into a single draw call
2. shader runtime define switching and recompilation (global and configurable material-scoped)
1. implement custom inspectors. Inspecting ideally can be used in multiple layers of simplicity/detail:
    - describe field names and their getters/setters
    - use simplified ui commands (like imgui) and change inspected data directly
    - describe a ui and change inspected data directly
    - What inspecting should ideally support:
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
    - Enums have different structure based on variants. Collections have different count based on length. 
    - Imgui is interesting here because it can easily react to changes in variant dropdown and update the contents accordingly.
    - Html-css-like ui will have to notice user input, delete old fields and spawn new ones. It's more conventional, but less convenient.
    - The whole editor is not obligated to use the inspecting thing - it can draw itself with ecs. Inspecting tool is only used in the inspector.
    - So imgui shouldn't have universal api, it should expose a list of currently supported tools (layout, slider, checkbox, etc.) to quickly draw the inspector

# Later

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