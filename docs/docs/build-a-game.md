---
title: Build a game
description: Ship a game as a launcher, a game library and its assets with aphyn build.
---

import AphynDependency from '@site/src/components/AphynDependency';

# Build a game

A shipped game is a folder with three parts: a small **launcher** executable, your game compiled as a dynamic library named **`aphynapp`**, and the **`assets/`** it loads. `aphyn build` produces that folder from a project.

## Project layout

```text
my_game/
├── assets/            # optional; copied into the build
├── scripts/           # your game: one Cargo package with two targets
│   ├── Cargo.toml
│   └── src/
│       ├── lib.rs     # the game library (cdylib)
│       └── main.rs    # the launcher binary
├── project_settings.asset  # optional; edited in the editor's Project Settings window
└── builds/            # created by `aphyn build`
```

## The game crate

`scripts/Cargo.toml` builds your game as a `cdylib` named `aphynapp` and a binary named `launcher`. `aphyn build` and the launcher look for these names: without `name = "aphynapp"` under `[lib]`, Cargo names the library after the package and the launcher does not find it.

<AphynDependency
  title="scripts/Cargo.toml"
  manifestHead={`[package]
name = "lib_app"
version = "0.1.0"
edition = "2024"

[lib]
name = "aphynapp"
crate-type = ["cdylib"]

[[bin]]
name = "launcher"
path = "src/main.rs"

`}
/>

Use the same tag as the `aphyn` binary you build with: the launcher and the library exchange engine data directly, so both must come from one engine version.

`scripts/src/lib.rs` exports a setup function with `aphyn_entry_point!`. It receives the same `AppInitCtx` as a static app, with the default modules already registered:

```rust
use aphyn::*;

#[derive(Component)]
struct Spinner {
    speed: f32,
}

fn spawn(mut entities: EntitiesHolderMut) {
    let e = entities.create_entity();
    entities.add_component(e, Spinner { speed: 1.0 }).ok().unwrap();
}

fn spin(time: Res<TimeResource>, mut q: WorldQuery<&mut Spinner>) {
    for spinner in q.iter_mut() {
        spinner.speed += time.delta_time;
    }
}

fn setup(mut ctx: AppInitCtx) {
    ctx.window.title = "My game".into();

    let mut behavior = ctx.behavior.as_mut();
    behavior.get_mut(Schedule::Start).insert_system(spawn);
    behavior.get_mut(Schedule::Update).insert_system(spin);
}

aphyn::aphyn_entry_point!(setup);
```

A game library holds exactly one `aphyn_entry_point!`: it defines the single symbol the launcher looks up.

`scripts/src/main.rs` starts the host and loads the library. Add your own startup code around the call if you need it:

```rust
fn main() {
    aphyn::launch_app_dynamically();
}
```

## Build it

Download the `aphyn` binary from [GitHub Releases](https://github.com/are-you-fruits-studio/aphyn/releases) and run:

```bash
aphyn build path/to/my_game
```

or run it from a checkout of the engine:

```bash
cargo run --release -p aphyn_editor -- build path/to/my_game
```

`aphyn build` runs `cargo build --release` on `scripts/` with the `APHYN_APP_RELEASE=1` env var, then fills `builds/`:

| File | From |
|---|---|
| `my_game` (`my_game.exe` on Windows) | the `launcher` binary, renamed after the project folder |
| `aphynapp.dll` / `libaphynapp.so` | the game library |
| `assets/` | the project's `assets/`, if present |
| `app_data.bin` | the project's `project_settings.asset` (defaults if missing) |

Run the executable from `builds/`. At run time the game loads its assets from the `assets/` folder next to the executable.

## Project settings

`project_settings.asset` holds project-wide settings; for now only the bootstrap scene asset key. Edit it in the editor's Project Settings window (Windows menu). Before your `setup` runs, the launcher loads the settings into `ProjectSettingsResource`.

The bootstrap scene is a scene asset (`"asset_type": "scene"`): entities with their components, plus resources. The engine spawns it once, in the `Start` pass, right after all assets are loaded. Systems ordered after `SYSTEM_GROUP_ASSETS` see its entities and resources. With no key set, or a key that isn't a loaded scene, nothing is spawned. Scenes are for startup only; the engine offers no call to spawn one later. Resource types stored in a scene need a registered serializer, just like components.

In the editor, create a scene from the Project window's create menu and open it with a double-click. Select the scene file to edit its resources in the inspector ("+ Add resource…"; right-click a resource header to remove it). The editor opens the bootstrap scene on start. Play runs the last opened scene, or spawns nothing if no scene was opened.

`APHYN_APP_RELEASE` is read at compile time (`option_env!`) and baked into the executable:

| Mode | When | Settings read from |
|---|---|---|
| release | built with `APHYN_APP_RELEASE` set to `1` or `true` (what `aphyn build` does) | `app_data.bin` next to the executable |
| dev | any other build, such as `cargo run` | `project_settings.asset` in the project dir (`APHYN_PROJECT_DIR`, otherwise `CARGO_MANIFEST_DIR`, otherwise the executable's folder) |

A missing file means default settings. A file that cannot be read or parsed is reported on stderr, and the defaults are used. In the editor, the simulated world gets the project's `project_settings.asset`, with the bootstrap key replaced by the selected scene in play mode.

To start a dev build with another scene without editing the file, set `APHYN_OVERRIDE_BOOTSTRAP_SCENE` to its asset key before running the game (`$env:APHYN_OVERRIDE_BOOTSTRAP_SCENE = "scenes/test.asset"`). The variable is read at runtime; the game prints a line when it applies, and an empty value means no bootstrap scene. Release builds and the editor ignore it.

### Requirements and errors

- `cargo` must be in your `PATH`.
- On Windows, keep the project path short (MSVC's 260-character path limit) and free of spaces.
- The build stops with an error if `scripts/src/main.rs` or the `[[bin]]` section named `launcher` is missing. Nothing is scaffolded for you.
- Older projects had a separate `launcher/` folder. It is no longer used; delete it.

## How the launcher finds your game

`launch_app_dynamically` creates the app, registers the default modules, inserts `ProjectSettingsResource`, then loads `aphynapp` (`aphynapp.dll`, `libaphynapp.so`, `libaphynapp.dylib`) from the folder of the running executable and calls the `aphyn_entry_point` symbol with the app's `AppInitCtx`. Your `setup` registers its components, systems and resources on that world, and the launcher runs the frame loop. The library stays loaded until the window closes, because the world holds its types and function pointers.

Because data crosses the library boundary as raw engine structures, a launcher and a library built from different engine versions fail at run time, not at compile time. See [Architecture](./concepts/architecture.md#two-ways-to-launch) for the static alternative.
