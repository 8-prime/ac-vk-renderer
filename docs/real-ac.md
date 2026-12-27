# Notes for the follow-up: real AC

What milestones 1-5 have shown, and what they have not. The follow-up starts with the car itself
at the player car's position, in AC on a PC with a GPU.

## Shown, with our own test app on Proton 11's Wine, DXVK 3.2.1 and lavapipe

- The DLL hooks swapchain and context, drops scene draws and keeps the UI, pixel for pixel.
- Vulkan draws into textures that D3D11 allocated (D-012), with CPU waits.
- All KN5 files here load, and the Abarth 500 on Magione looks right by eye.
- Transforms from shared memory (`state.md`) arrive in the same frame.

## Shown in AC itself

December 2026: AC 1.16.4, CSP 0.2.11, Proton Experimental (11.0), RTX 4070 SUPER with driver
620.85.02, 2560x1440. `scripts/run-ac.sh` with the Abarth 500 on Magione, in the menu and driven by
the game's autopilot.

- **Loading.** The DLL lies beside `acs.exe` as `dinput8.dll`, from which the game imports one function.
  It installs its hooks with the first call of that function. CSP hooks `D3D11CreateDeviceAndSwapChain`
  and crashes if we call it without asking for all results, so our own device and swapchain are
  created one after the other.
- **Scene and UI.** With CSP, the default rules and `layers=ui`: CSP blends UI layers of the size of the screen
  over the backbuffer. The recorded frame is `crates/hook/traces/ac-csp.txt`. A DLL named `dinput8.dll` uses these
  rules by itself if CSP is loaded, and those of the next section if not.
- **Transforms.** The Lua app `AcvkState` writes them in `script.update`. `bodyTransform` and the
  wheels' `transform` are as `state.md` wants them, the field of view is in degrees, and
  `lightDirection` points away from the sun. It stops just above the horizon, or is that of the moon, so at night the app takes the
  sun's height from `ac.getSunAngle()`, which is its distance from the zenith with CSP. The lamps of the track are on then.
- **Real drivers.** The shared textures work on NVIDIA.
- **Performance.** 55 to 73 frames per second with CPU waits. The game's own picture (`--watch`) has
  about 375 on the same drive.
- **Loading in the background.** A race on Magione with 7 others, all of them other GT3 cars: ours takes over after 12 s
  if the light of track and cars is baked already. With the cars still to bake it takes 23 s, and 33 s with track and
  5 models. The game goes on meanwhile, at 170 to 280 frames per second once it has started. Its longest frame was 222 ms, in its
  first seconds, and 77 ms after that.
- **All cars.** Each had its own model and skin in the cockpit, from behind and from the track's cameras. This race ran at 50 to 82
  frames per second, and no frame took longer than 42 ms.
- **Focus.** Changed to another car and back while driving, in the cockpit and outside, with the right mirrors.
- **Closing** the game while light is baked: it ends normally.

## Loading, cars and focus

- **Loading** goes on in a thread (`crates/content/src/loader.rs`) from the first frame of the game's swapchain, so also
  during its loading screen. The game keeps its own picture. When the track and all cars of the session are there, and some
  pictures were drawn that nobody sees, ours takes over between two frames. The frames of both go through one Vulkan
  queue, which is why uploads come in parts of 16 MB.
- **If it fails**, the reason is in the log and the game's picture stays. A car that joins later is not drawn until its model
  is there. A car whose model cannot be read is left out, and the others are drawn.
- **A new swapchain, format or device** during the load starts it again. Another size only makes new pictures.
- **Closing** the game does not wait for the thread.
- **Cars** are those of the states. Their files are looked up in `content/cars` beside the track. Each model is read
  once. A second skin brings only its own textures. A car without its skin's directory is drawn with the textures of its model.
- **The focused car** gives the mirrors and the cube of reflections. Both start again when it changes. If it is not on the track,
  the closest car takes its part.
- `ACVK_LOAD=wait` stops the app until all is there. The tests need it to compare frames.
- `ACVK_HOOK_TIMES=1` logs the frame rate and the longest frame.

What a full grid costs, measured by the benchmark on Magione at 2560x1440, camera behind the car, RTX 4070 SUPER:

| Cars                             | GPU, mean | 95 %    |
| -------------------------------- | --------: | ------: |
| 1 Porsche 911 GT3 R              |    6.4 ms |  7.3 ms |
| 24 Porsche 911 GT3 R             |   10.8 ms | 13.9 ms |
| 24 Abarth 500                    |    6.9 ms |  8.4 ms |
| 24 of 12 models, 2 skins of each |    7.3 ms |  8.2 ms |

Loading 12 models with 2 skins each took 38 s the first time, when their light is baked.
Our device takes about 2.5 GB of video memory with one car, and 3.0 GB with this last grid.

## The game's own memory

`crates/hook/src/engine.rs` is where the state comes from in AC 1.16.4, for 64 bits, without CSP. The game's makers ship
`acs.pdb` beside `acs.exe`, with all types and functions, and that is the last version there will be. The DLL compares
the identifier that both files have. With any other `acs.exe` it goes on as "Without CSP" describes.

- **The scene.** `SimScreen::render` draws the scene and nothing else. The DLL takes its place in the table of virtual
  functions, reads the state and draws ours. The game then makes no draws of the scene, which took it most of a frame.
- **Nodes.** Of cars up to 40 m away, and of the one with the camera, all nodes and meshes are read: where they are, which
  are visible, and how much they shine. So steering wheel, needles, shift lights, displays and doors move, and the
  right one of the two cockpits is shown. Text on displays has the game's own fonts (`crates/content/src/labels.rs`). See `Pose` in
  `crates/state/src/lib.rs`. It is not in the shared memory.
- **Online.** All cars are in the game's list with their models and skins, also those that join later. Tried with the
  game's own server on the same machine and small programs as the other drivers: a car that joins during the session, one that leaves,
  brake lights and headlights.
- **Day and night** (`daylight.rs`). The game's sun stops at 8:00 and at 18:00. Ours is the same one between them, and goes on
  around the world: it sets at about 18:40 and rises at 7:20 all year. The launcher writes the time into
  `__CM_UNCLAMPED_SUN_ANGLE` in `race.ini`, as other launchers do for CSP. Four jumps in the game's code are changed in memory, so
  that its clock knows all 24 hours, and shows them. Replays were not tried. When it gets dark, the lamps of
  the track go on, and the headlights of all cars that no other person drives. A driver can still switch them.
- **On a server** the time is what it tells. If that is one of the ends of the game's day, and the launcher has written a time
  at night, that one counts, and goes on at normal speed.
- **Weather** (`weather.rs`). The number, size and colour of the game's clouds, the strength of its sun and the distance of its fog
  become one number for clouds and one for haze. The game's own seven weathers differ as they should, and a server
  may change the weather at any time. Weathers made for CSP were not tried.

What it costs, on Magione at 2560x1440 with the PC from above: 153 to 166 frames per second in the cockpit, also at night
and on a server with three cars. A frame takes the game's thread 6 ms, with 1.1 to 1.4 ms of our work, and the GPU 5.0 to 6.0 ms.

## Without CSP

The renderer does not need the Custom Shaders Patch. The DLL looks whether the game has loaded the `dwrite.dll` beside
it, which is CSP. If not, the DLL makes the state itself. Tried in December 2026 with the versions above, in
hotlaps and in a race against six cars.

### Where the state comes from

| Source | What it has | Verdict |
| ------ | ----------- | ------- |
| The game's draws | Camera, light and time of the very frame, and each car's body, wheels and lamps. The constant buffers have the layout that the files in `system/shaders/win` describe, and it is the same in all of them. | Chosen. No addresses in the game's code, and no waiting: the state is that of the frame under our picture. |
| Shared memory `acpmf_physics`, `acpmf_graphics` | Position and brake of the player's car. No camera and no other car. | Only a help: which car is the player's, and its brake while nobody sees the lamp. |
| `cfg/race.ini` in the user's documents | Car and skin of everyone in an offline session. Online, only the player's. | Chosen for the names, which no draw has. |
| `acs.pdb` | It fits the program, and has the types and the names of its functions. | Used now, see above. Each address and offset holds for this one build, which is the last. |
| The game's Python apps | The other cars' positions, but not their wheels, nor the camera. | Not used. The user would have to install and turn on an app. |

`crates/hook/src/watcher.rs` turns draws into a state, and `docs/state.md` describes that:

- **Camera.** The one with a perspective that most draws of the size of the screen use. The mirror and the shadow maps
  have their own, and the shadow maps are drawn with the camera of the frame before.
- **Cars.** `acvk_content::parts` reads the size and the place of each mesh in a car's KN5 files. A draw of a mesh of that size
  says where the car would be, and the car is where most of its meshes agree, to 2 mm. The shadow maps
  count too, so cars outside the view are found while they cast shadows.
- **Wheels.** The meshes on `SUSP_*` have steering and camber, those on `WHEEL_*` also roll.
- **Lamps.** `ksEmissive` of the meshes that the game lights up.
- **Which car is which.** Each car has its own vertex buffers, also if there are two of a kind, and the game loads the
  cars in their order. So the DLL counts the buffers of each size as they are made. It must be there before that:
  without CSP it installs its hooks as soon as it is loaded.

### Scene and UI

The game draws the end of its post-processing to the backbuffer without blending. Its texture is not in the
first slot, so the default rules take it for UI. All of the UI is blended and has no depth buffer. So the rules are `ui-blend=required,depth=bound`. The
recorded frames are `ac-menu.txt`, `ac-cockpit.txt` and `ac-chase.txt` in `crates/hook/traces`. The tests also find
the cars in them, if the models are there. In the traces, transforms and materials are only kept for meshes that may be a car's.

### Shown

- The menu, pit, cockpit, chase and trackside cameras, pause and a lap by the autopilot, with our picture under the
  game's UI. About 77 frames per second behind the car.
- In the same place in the pits, the state from the draws and that from CSP's Lua app agree: camera, body and wheels
  to 5 mm. Only the sun differs, as CSP computes that of the date, and AC has its own.
- All seven cars of a race, on the grid and while driving, with models, skins and brake lights: compared by eye with
  the game's own picture. Our picture of such a race was only made outside of the game, from the recorded frames:
  all seven are where the game has them.

### What CSP gives and AC does not

- Rain and wet tracks, night, the moon, and lamps on tracks. AC itself only has the sun, from morning to evening.
- The names of the cars of an online session. Until something else tells them, only the player's car is known there. A
  launcher that has asked the server could.
- Cars that are not drawn at all, not even in a shadow map, are not on the track for us. Nobody sees them, but
  their lights and reflections are missing.
- Headlights are read like the brake lights, but no car with headlights on was recorded: the key did nothing in the
  tried sessions.

### Starting without CSP

`scripts/run-ac.sh --no-csp` leaves CSP's files alone. Under Proton, a launcher must not put
`dwrite=n,b` into `WINEDLLOVERRIDES`, or must add `*dwrite=b`, which goes first. Windows itself loads the
`dwrite.dll` beside the game whenever it is there, so CSP's has to be moved away.

### The Lua app

It stays for those who start the game with CSP, and costs nothing without it. Do not add to it: what is new belongs into the
DLL. `ACVK_SOURCE=engine` tries the DLL's own source beside CSP: it shows what Muretto's users see, while scripts of CSP move the
camera. For these, the game still draws its own scene first, which costs time.

## The package for Muretto

`scripts/release.sh` also makes `acvk-assettocorsa.zip`, which is laid out like the game's directory:

    acvk/acvk_hook.dll
    acvk/package.json    {"interface": 1, "version": "v0.1.0-pre.2", "commit": "...", "needs_csp": false,
                          "online": true, "night": true, "bake": true}
    acvk/acvk-bake.exe   computes the light of a track ahead of the first drive on it
    acvk/assets/         the textures of scripts/setup-assets.sh
    apps/lua/AcvkState/  writes the shared memory, with CSP only

Muretto unpacks it there. If the user chooses this renderer, it copies the DLL to `dinput8.dll` beside `acs.exe`,
with `dinput8=n,b` in `WINEDLLOVERRIDES` under Proton, and sets `ACVK_HOOK_SHOW=scene`, `ACVK_TRACK`,
`ACVK_LAYOUT`, `ACVK_ASSETS`, `ACVK_CACHE` and `ACVK_HOOK_LOG`. It also sets `ACVK_CAR` and `ACVK_SKIN`, which
nothing reads any more: the state says which cars there are. It tells our DLL from
those of other mods by the text `acvk-hook` in it. `interface` is the number of this agreement: raise it if an
older Muretto could not start a newer package. `needs_csp` says whether the game must be started with CSP. A package
without it needs CSP. `online` says that it sees the other drivers on a server, and `night` that sessions may start at
any time of the day. Without them, Muretto lets the game draw online, and offers the hours from 8:00 to 18:00.
`bake` says that there is `acvk-bake.exe`.

### Light ahead of the first drive

`acvk-bake.exe --until-input-ends TRACK LAYOUT` makes the file that the DLL would make at the first start on the track.
`TRACK` is the track's directory as Windows sees it, and `LAYOUT` may be empty. `ACVK_CACHE` and `ACVK_ASSETS` must be
the same as for the game. It prints lines:

    progress 0.123       the part that is done, not if the file is there already
    note TEXT            for a log
    ready                the last line: the file is there and fits
    none                 the last line: the renderer has no such light for this track
    error TEXT           the last line

- It needs the graphics card for a moment, as the size of the volume depends on it.
- Under Proton it must run in the game's prefix, with `runinprefix`: `run` loses the output. A program for Linux would
  compute numbers that differ in the last digits, and the DLL would not take its file.
- It leaves two threads to others and runs with a low priority. It ends as soon as its input is closed, also if the
  launcher crashed, and leaves no half file.

If something fails, also a panic while the scene is loaded or drawn, the DLL writes the reason to its log and
leaves the game its own picture. A car that cannot be loaded, as with a broken mod, is only left out. The log has
`left out` with its name and the reason.

A protected mod may have data after the last node of its KN5, which ends in `ENC_v1__`. The model before it can be read,
but its surfaces are scrambled on purpose. We draw that, so that the car can be seen on the track, and leave the
protected data alone. Of the 892 KN5 files of cars in an install with many mods, one was like that. Whether the game
draws the same without CSP was not checked.

Do not link it with the mingw-w64 of Ubuntu 24.04 (binutils 2.41.90): it writes 32-bit base relocations for the
offsets of thread-local variables, and the game crashes at our first hook, as with v0.1.0-pre.2.
`scripts/check-relocations.py` finds them, and `scripts/release.sh` runs it.

## Track layouts

A track with layouts has a `models_<layout>.ini` for each instead of `models.ini`. The game requires it. The other
files of a layout, such as `ai/fast_lane.ai`, are in a directory with its name. A track with neither file is the
one model named after it. In `ROTATION`, the first angle is the heading.

The first start on a track bakes its light, meanwhile AC shows its own picture. That takes about a minute for Monza and three
to four for the Nordschleife. On graphics cards with little memory, the light of the longest tracks ends closer to the road, see
[renderer.md](renderer.md).

## Open, in the order in which they matter

1. **The driver.** There is none, in no car, as nothing here moves a skin with bones. Displays that `digital_panels.ini`
   describes are missing (`DisplayNode` in the game). Cars farther away than 40 m only have moving wheels.
2. **Telling scene from UI.** Replays, the showroom and AC with its post-processing off were not tried, and pause
   only without CSP. AC's own offscreen work (mirrors, bloom) still runs and costs time.
3. **Latency.** With CSP, not checked: if `script.update` runs before the camera of the same frame is final. If
   not, our image is one frame late against the UI.
4. **Wind.** The game's wind is not read: there is always a light breeze.
5. **Seasons.** Day and night are the same all year, and the moon is always full.
6. **Cars that appear late.** Those that are seen for the first time after the load are loaded then, and missing until
   that is done.
7. **The track** comes from `ACVK_TRACK` and `ACVK_LAYOUT`. AC knows it.
8. **Backbuffer.** Only 8-bit formats with one sample. HDR or a CSP post-processing chain would
   need colour handling, see D-015.
9. **Performance.** The GPU is what limits it. `docs/renderer.md` says where its time goes.

`materials.md` lists what the pictures lack against AC.
