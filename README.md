# ac-vk-renderer

A new renderer for Assetto Corsa (AC), written in Rust and Vulkan. It draws the 3D scene in place of the game,
in the running game, with the cars and tracks that are installed. Physics, force feedback, sound, AI, multiplayer
and the game's own menus and apps stay as they are.

It is a prerelease: it can be driven, and some things are [still missing](#what-is-still-missing).

## Side by side

Left is the game with the Custom Shaders Patch (CSP) 0.2.11 and its default weather, right is this renderer. Camera, time and
date are the same in both, and nothing was retouched. Taken in the running game in December 2026 at 2560x1440, and scaled down.

### Low sun: Nordschleife, Pflanzgarten, a winter afternoon

| Assetto Corsa with CSP | This renderer |
| --- | --- |
| ![Graffiti on the road at Pflanzgarten in low sun, Assetto Corsa](docs/images/pflanzgarten-ac.jpg) | ![Graffiti on the road at Pflanzgarten in low sun, this renderer](docs/images/pflanzgarten-acvk.jpg) |

The sun shines through the trees and lights the haze between them. The trees are models with leaves that let light
through, in place of the game's flat pictures.

### Forest: Nordschleife, a morning in June

| Assetto Corsa with CSP | This renderer |
| --- | --- |
| ![Forest road on the Nordschleife, Assetto Corsa](docs/images/forest-ac.jpg) | ![Forest road on the Nordschleife, this renderer](docs/images/forest-acvk.jpg) |

Light that is computed once per track tells how much of the sky each place sees, and what comes back from the ground. So it
is dark under the trees. The slopes have bushes and grass.

### Sunset: Monza, 15:45 in December

| Assetto Corsa with CSP | This renderer |
| --- | --- |
| ![Road through the trees of Monza towards the sun, Assetto Corsa](docs/images/low-sun-ac.jpg) | ![Road through the trees of Monza towards the sun, this renderer](docs/images/low-sun-acvk.jpg) |

### Noon: Porsche 911 GT3 R at Monza

| Assetto Corsa with CSP | This renderer |
| --- | --- |
| ![Porsche 911 GT3 R at Monza, Assetto Corsa](docs/images/car-ac.jpg) | ![Porsche 911 GT3 R at Monza, this renderer](docs/images/car-acvk.jpg) |

### Start of a race: Monza, a morning in June

| Assetto Corsa with CSP | This renderer |
| --- | --- |
| ![Ten cars on the grid of Monza, Assetto Corsa](docs/images/grid-ac.jpg) | ![Ten cars on the grid of Monza, this renderer](docs/images/grid-acvk.jpg) |

All cars of a race are shown, with their own models and skins. The people in the stands are missing in ours, and so are the clouds.

### Night: Monza, half past midnight

| Assetto Corsa with CSP | This renderer |
| --- | --- |
| ![Porsche with headlights at night, Assetto Corsa](docs/images/night-ac.jpg) | ![Porsche with headlights at night, this renderer](docs/images/night-acvk.jpg) |

Stars, moonlight, and headlights that light road and grass.

### Rain

| Overcast | After the rain |
| --- | --- |
| ![Porsche on a wet track under clouds](docs/images/rain-day.jpg) | ![Porsche on a wet track in evening light](docs/images/rain-evening.jpg) |

Both are ours, and rendered outside of the game: AC and this version of CSP have no rain to compare with, so nothing
in the game makes the track wet yet. The renderer has wet roads and cars, puddles, and reflections in them.

### The cockpit

| Assetto Corsa with CSP | This renderer |
| --- | --- |
| ![Cockpit of the Porsche 911 GT3 R, Assetto Corsa](docs/images/cockpit-ac.jpg) | ![Cockpit of the Porsche 911 GT3 R, this renderer](docs/images/cockpit-acvk.jpg) |

Ours still has no driver, and its mirror shows less. Text and numbers on displays are drawn when the game starts without CSP, as
Muretto does; this picture shows that. With CSP they are missing.

## What is still missing

- The driver, in all cars.
- With CSP: moving parts such as needles and displays, and clouds. Both work without CSP, which is how
  [Muretto](https://github.com/8-prime/Muretto) starts the game.
- The rubber on the road is fainter than in the game, and people in some stands are missing.
- The sky is too violet shortly after sunset.
- Rain in the game, seasons, and phases of the moon.
- Tyre smoke, sparks and skid marks were not looked at yet.

It needs more from the graphics card than the game does. With a GeForce RTX 4070 SUPER at 2560x1440, the sessions for
these pictures mostly ran at 50 to 110 frames per second, and those with the game's own picture at 200 to 370.

The first start on a track takes longer, as its light is computed then: about 80 seconds for Monza, and a little over three minutes for
the Nordschleife. The game goes on with its own picture meanwhile. The result is kept.
[Muretto](https://github.com/8-prime/Muretto) can also compute it before the first drive, for one track or for all. On graphics cards with less memory, the light of
long tracks ends closer to the road.

## Try it

[Muretto](https://github.com/8-prime/Muretto) installs it under Settings, Vulkan renderer, and switches between it and the game's own picture.
The files are on the [releases page](https://github.com/8-prime/ac-vk-renderer/releases). It was tried on Linux with Proton
and an NVIDIA card, see [docs/real-ac.md](docs/real-ac.md).

# For developers

## Goal

Replace AC's 3D rendering in-process, and keep its physics, FFB, input, audio, AI,
multiplayer and UI. AC is a 64-bit D3D11 Windows game, run here on Linux through Proton.

## Design

The hooks, the shared texture, the draw filter and the renderer below have been run with the test
app, and in AC 1.16.4 with CSP 0.2.11 and without CSP (see `docs/real-ac.md`). The rest is a plan. "Source-checked" means read in upstream source in December 2026, not run.

- An injected Windows x64 DLL hooks D3D11/DXGI inside `acs.exe`.
- AC's scene draws are dropped. Its UI draws and `Present` are kept.
- The renderer uses its own Vulkan device. Its image reaches D3D11 through a shared texture
  (`VK_KHR_external_memory_win32`) and is copied to the backbuffer before AC draws its UI.
  D3D11 must allocate the texture and Vulkan import it (D-012). The two GPU queues wait for each other with a
  shared fence. On lavapipe, which has none, the CPU waits.
- Fallback: DXVK's own device through `IDXGIVkInteropDevice`. This limits us to the Vulkan
  extensions and features that DXVK enabled. DXVK does not enable ray tracing.
- Car, wheel and camera transforms come from the constant buffers of the game's own draws. If the
  Custom Shaders Patch (CSP) is loaded, a Lua app passes them to the DLL instead, with
  `ac.writeMemoryMappedFile`. CSP is not needed.
- CSP loads as `dwrite.dll`, so our DLL must use another name. Avoid `d3d11.dll` and
  `dxgi.dll` too: DXVK provides those.
  The layout is in `docs/state.md`; `crates/hook/lua/AcvkState` is the script.
- The renderer core stays independent of the AC and D3D11 integration code.

### Known limits and open questions

- lavapipe supports shared memory but not opaque-FD semaphores, which Wine maps shared fences
  and keyed mutexes to. GPU sync between the two devices needs a real GPU to test. On
  lavapipe, use CPU waits.
- CSP changes AC's rendering itself, so scene and UI draws must be told apart with CSP active.
- The rules of the draw filter are configurable, as AC's frame differs with and without CSP. Draws in command lists of deferred contexts are not filtered.
- The `ac.StateCar` and `ac.StateSim` fields are not listed in the public SDK repo. Check them
  in `extension/internal/lua-sdk` of the installed CSP version.

### Third-party code

- [AcTools](https://github.com/gro-ove/actools), the KN5 reference, is under the Ms-PL.
  Source copied from it must stay under the Ms-PL, which is not GPL-compatible. Use it to
  understand the format and write our own loader.
- [CSP Lua SDK](https://github.com/ac-custom-shaders-patch/acc-lua-sdk) is under the MIT license.

## Building and testing

Needs Rust with the `x86_64-pc-windows-gnu` target, mingw-w64, `glslc`, Mesa's lavapipe,
the Vulkan validation layer, Xvfb and ImageMagick. No GPU, display or root is needed.

    scripts/setup-assets.sh  # CC0 textures of bark and leaves, see docs/assets.md
    scripts/setup-wine.sh    # pinned Wine, DXVK and prefix in ~/.local/share/ac-vk
    scripts/test-wine.sh     # end-to-end tests under Xvfb, Wine, DXVK and lavapipe
    cargo test --workspace   # everything that does not need Wine

    # Run the test app and save its last frame as out/demo/frame-0059.png
    scripts/run-app.sh --frames 60 --capture out/demo

    # The same with the hook DLL loaded; its log is out/hook.log
    scripts/run-app.sh --hook --frames 60 --capture out/demo

    # Show a triangle from the DLL's own Vulkan device in place of the app's scene, under its UI
    ACVK_HOOK_SHOW=triangle scripts/run-app.sh --hook --frames 60 --capture out/demo

    # The demo: Abarth 500 on Magione in place of the app's scene, under its UI. Needs the assets.
    # Look at out/demo/frame-*.png
    scripts/demo.sh

    # Three cars, of which the last joins later
    scripts/demo.sh --car abarth500/0_white_scorpion --car abarth500/pearl --car abarth500/white@50-120

    # Rain, night and lamps
    scripts/demo.sh --wet 1 --sun 0.3,-0.4,0.5 --lights car,track

    # The installed Assetto Corsa with our picture under its UI. Needs Steam and Muretto.
    # With --watch before the car, the game keeps its own picture. With --no-csp, CSP is not loaded
    scripts/run-ac.sh abarth500 0_white_scorpion magione
    scripts/run-ac.sh --no-csp abarth500 0_white_scorpion magione
    # A race. The options are those of `muretto drive race`
    ACVK_MODE=race scripts/run-ac.sh --no-csp abarth500 0_white_scorpion magione --opponents 6
    # A track with layouts
    scripts/run-ac.sh abarth500 0_white_scorpion ks_brands_hatch/indy

    # Render cars and tracks without Wine
    cargo run --release -p acvk-content --example render -- out/car.png \
        --car assets/ac/content/cars/abarth500 --skin 0_white_scorpion --eye -4,1.6,4.6

    # A layout of a track, without a car
    cargo run --release -p acvk-content --example render -- out/track.png \
        --track assets/ac/content/tracks/ks_brands_hatch --layout indy --eye 0,60,0 --target 100,0,100

    # The views that are compared before and after changes
    scripts/views.sh out/views

    # The same view by our renderer and by Blender's path tracer, side by side. See docs/renderer.md
    scripts/setup-blender.sh
    scripts/truth.sh out/truth/car --car assets/ac/content/cars/abarth500 --eye -4,1.6,4.6

    # The benchmark, for Windows and Linux. See docs/renderer.md
    scripts/build-bench.sh

    # The zips of a release, in out/release
    scripts/release.sh

A pushed tag `v*` makes GitHub build these zips and publish them as a prerelease
(`.github/workflows/release.yml`). The message of the tag, made with `git tag -a --cleanup=whitespace`, says there what is
new. `acvk-assettocorsa.zip` is the one that
[Muretto](https://github.com/8-prime/Muretto) installs, see [docs/real-ac.md](docs/real-ac.md).

`cargo test` and `test-wine.sh` cover the real car and track if the assets are there. Pictures of them are
compared with `out/reference/`, which the first run fills: look at those. References of our own
scenes are committed. `ACVK_BLESS=1` replaces references.

Environment variables for the hook DLL:

| Variable           | Meaning                                                         |
| ------------------ | --------------------------------------------------------------- |
| `ACVK_HOOK_SHOW`   | `scene`: replace the app's scene with its cars on a track, once they are loaded. `triangle`: with a test picture. Without it, the DLL only watches. |
| `ACVK_TRACK`       | Directory of the track for `scene`, in the `content/tracks` of AC. The cars are looked up in the `content/cars` beside it: which ones, the app says itself. |
| `ACVK_LAYOUT`      | Name of the track's layout, for tracks that have a `models_<layout>.ini`. Empty or unset without one. |
| `ACVK_LOAD`        | `wait`: the app stands still while we load, so that no frame is without our picture. For tests. By default it goes on with its own picture meanwhile. |
| `ACVK_ASSETS`      | Directory of the textures of `scripts/setup-assets.sh`, as a Windows path. Default: `assets` beside the program. |
| `ACVK_TRACKS`      | Directory with more rules for tracks and pictures of plants, see [docs/assets.md](docs/assets.md). Default: `tracks` beside `ACVK_ASSETS`. |
| `ACVK_REFLECTIONS` | `sky`: surfaces, also mirrors, reflect the sky alone, and not their surroundings. Optional. |
| `ACVK_TEMPORAL`    | `1`: temporal anti-aliasing on top of 4x MSAA. Optional.         |
| `ACVK_CACHE`       | Where baked light is kept. Default: `ac-vk` in the user's cache directory. |
| `ACVK_HOOK_FILTER` | Rules that tell scene and UI draws apart, e.g. `depth=bound,scene-size=50`. The settings are described at `Rules` in `crates/hook/src/filter.rs`. `off` puts our image over everything. Default: none of them. If AC loaded the DLL as `dinput8.dll`: `layers=ui` with CSP, and `ui-blend=required,depth=bound` without. |
| `ACVK_SOURCE`      | `memory`: the state comes from shared memory. `draws`: from the game's own draws. Default: `memory` with CSP and outside of AC. In AC without CSP, `engine`: what the game itself has in its memory, or `draws` if it is not version 1.16.4. With CSP, `engine` is only for tests, as the game's own picture is drawn too. |
| `ACVK_HOOK_TRACE`  | Frames to trace, e.g. `100` or `0-2`, or `+300` to count from the first transforms: logs their draw, clear and render target calls, and what the rules make of each draw, with its mesh and constants. `@FILE` traces the next frame each time that this file appears, and deletes it. Start here when an app's scene or UI is not recognised. |
| `ACVK_HOOK_TIMES`  | `1`: logs the frames per second and the longest frame, every 5 seconds. |
| `ACVK_HOOK_PICTURE` | A path: the next frame is written there as a BMP file whenever there is none. |
| `ACVK_HOOK_LOG`    | Path of the log file.                                           |

| Crate      | Purpose                                                              |
| ---------- | -------------------------------------------------------------------- |
| `renderer` | Platform-independent Vulkan renderer core: GPU-driven culling, shadows and shading. |
| `content`  | Reads KN5, DDS and INI files, and turns cars and tracks into models for the renderer. |
| `bench`    | Measures GPU times with a car on a track.                             |
| `state`    | The state of the game: all cars, their wheels and the camera, and the shared memory for it. |
| `hook`     | The injected DLL. Hooks the swapchain and the immediate context, drops the app's scene draws and puts its own Vulkan image under the UI. |
| `inject`   | Starts a program with the hook DLL loaded before its code runs.      |
| `test-app` | D3D11 app that stands in for the game: fake scene, fullscreen pass, fake UI. |
| `e2e`      | Tests that run the test app under Wine and check its frames.         |

More documentation:

- [docs/renderer.md](docs/renderer.md): how a frame is drawn, and the benchmark
- [docs/materials.md](docs/materials.md): how AC's shaders are mapped to ours, and what is left out
- [docs/assets.md](docs/assets.md): downloaded and generated assets, and rules for tracks
- [docs/state.md](docs/state.md): the layout of the shared memory
- [docs/real-ac.md](docs/real-ac.md): what to do next to run this in AC

## Assets

`scripts/setup-assets.sh` downloads CC0 textures. All else comes from AC.

Paths below `assets/ac/` mirror the AC install:

    assets/ac/content/cars/abarth500/
    assets/ac/content/tracks/magione/
    assets/ac/system/shaders/

These files are copyrighted. Never commit or upload them, and treat them as read-only. Git
ignores everything in `assets/ac/` except `.gitkeep`. Tests that need these files must skip
cleanly when they are absent.

## Milestones

1. Small D3D11 test app that draws a fake 3D scene, then a fake UI, then presents.
2. DLL that loads into it and hooks `Present`.
3. Vulkan triangle shown in its window through a shared texture.
4. Scene draws dropped, UI kept.
5. KN5 loader and Vulkan renderer; the real car and track shown through the DLL in the test app.
6. The same DLL tested in real AC on a PC, starting with a box at the player car's position.
