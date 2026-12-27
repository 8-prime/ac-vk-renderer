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
  `lightDirection` points away from the sun.
- **Real drivers.** The shared textures work on NVIDIA.
- **Performance.** 55 to 73 frames per second with CPU waits. The game's own picture (`--watch`) has
  about 375 on the same drive.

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
| `acs.pdb` | It fits the program, and has the types and the names of its functions. | Not used. Each address and offset would hold for this one build. |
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
DLL. `ACVK_SOURCE=draws` tries the DLL's own source beside CSP, which was not tested. If that works, the app can go.

## The package for Muretto

`scripts/release.sh` also makes `acvk-assettocorsa.zip`, which is laid out like the game's directory:

    acvk/acvk_hook.dll
    acvk/package.json    {"interface": 1, "version": "v0.1.0-pre.2", "commit": "...", "needs_csp": false}
    acvk/assets/         the textures of scripts/setup-assets.sh
    apps/lua/AcvkState/  writes the shared memory, with CSP only

Muretto unpacks it there. If the user chooses this renderer, it copies the DLL to `dinput8.dll` beside `acs.exe`,
with `dinput8=n,b` in `WINEDLLOVERRIDES` under Proton, and sets `ACVK_HOOK_SHOW=scene`, `ACVK_TRACK`,
`ACVK_LAYOUT`, `ACVK_ASSETS`, `ACVK_CACHE` and `ACVK_HOOK_LOG`. It also sets `ACVK_CAR` and `ACVK_SKIN`, which
nothing reads any more: the state says which cars there are. It tells our DLL from
those of other mods by the text `acvk-hook` in it. `interface` is the number of this agreement: raise it if an
older Muretto could not start a newer package. `needs_csp` says whether the game must be started with CSP. A package
without it needs CSP.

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

The baked light of the longest tracks does not fit into its textures (Trento-Bondone, and the Nordschleife). They
are drawn without it, as on an open field.

## Open, in the order in which they matter

1. **Moving parts.** The steering wheel, the needles and the digital displays of the dashboard stand
   still, and there is no driver. `state.md` has no fields for them. Without CSP, the game's draws have the places of
   all of them (`STEER_HR`, `ARROW_*`), and `parts.rs` could name them like the wheels.
2. **Telling scene from UI.** Replays, the showroom and AC with its post-processing off were not tried, and pause
   only without CSP. AC's own offscreen work (mirrors, bloom) still runs and costs time.
3. **Latency.** With CSP, not checked: if `script.update` runs before the camera of the same frame is final. If
   not, our image is one frame late against the UI.
4. **Night.** `lightDirection` is that of the moon at night, and lamps of the track are never on.
5. **Sync.** Now the app's thread waits for our whole frame. `CpuSync` in `slots.rs` is the one
   place to replace with a shared fence or keyed mutex (T-040).
6. **Cars that appear late.** The scene has the cars that were on the track while it was loaded. Those that are seen
   for the first time later are loaded then, and missing until that is done.
7. **Which track.** It comes from `ACVK_TRACK`. AC knows it. Driver and crew animations are not handled.
8. **Backbuffer.** Only 8-bit formats with one sample. HDR or a CSP post-processing chain would
   need colour handling, see D-015.
9. **Performance** in AC is about a sixth of the game's own. Where the time goes was not measured.
   There is no batching or multithreading, and the shadow map draws all casters of its box.

`materials.md` lists what the pictures lack against AC.
