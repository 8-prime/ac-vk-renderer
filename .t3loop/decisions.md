# Decisions

## D-001: End at the car inside the test app
Date: 2026-12-23
Status: accepted
Context: The brief had six milestones, with a box in real AC as the last. The user wants
milestones 1-5, and the real car instead of a box.
Decision: The loop ends when the real car and track are shown through the DLL in the test app.
Consequences: Real AC is a follow-up loop. Nothing here proves behaviour with AC or CSP.

## D-002: Rust
Date: 2026-12-23
Status: accepted
Context: Rust 1.99.1 with `x86_64-pc-windows-gnu` is installed; the core must also run on Linux.
Decision: One Cargo workspace for the DLL, test app and renderer core.
Consequences: Windows builds link with mingw-w64.

## D-003: One branch per milestone, merged by the user
Date: 2026-12-23
Status: accepted
Context: The repository has only `main` and no remote.
Decision: See `working-model.md`.
Consequences: The loop pauses for a review after every milestone.

## D-004: System packages come from the user
Date: 2026-12-23
Status: accepted
Context: The loop runs in a Debian 13 container as uid 1000, without root or sudo.
Decision: The user installs Mesa's Vulkan drivers, Vulkan and shader tools, mingw-w64, Xvfb and
Wine's libraries with apt. Wine and DXVK are unpacked in the user's home by our script.
Consequences: Packages vanish if the container is recreated without them in its image.

## D-005: Start on lavapipe, GPU not a blocker
Date: 2026-12-23
Status: accepted
Context: The host booted with `nomodeset`, and `/etc/modprobe.d/blacklist-hetzner.conf` blacklists
`i915`, so no driver is bound to the HD 530 (8086:1912). Mesa
25.0.7's lavapipe can share opaque-FD memory, but its semaphores support only sync FDs. Wine maps
shared fences and keyed mutexes to opaque-FD semaphores. (Read in source, not run.)
Decision: Use CPU waits on lavapipe. GPU sync is T-040, blocked until the user enables the GPU.
Consequences: The GPU needs a host change and `/dev/dri` passed into the container. Real AC should
not rely on GPU sync before T-040 passes.

## D-006: Textured and lit is the quality target
Date: 2026-12-23
Status: superseded by D-019
Context: No AC reference screenshots are available here.
Decision: The features listed in `goal.md`, with AC's shaders grouped into a few of our own.
Consequences: Images are judged by eye and by regression tests, not against AC.

## D-007: AcTools is a format reference only
Date: 2026-12-23
Status: accepted
Context: AcTools is under the Ms-PL; copied source must stay under it.
Decision: Write our own KN5 loader. Copy no AcTools code.
Consequences: The project's licence stays open.

## D-008: Run Wine with WINEARCH=wow64
Date: 2026-12-24
Status: accepted
Context: Kron4ek's `amd64` build starts its i386 loader when `WINEARCH` is unset or `win64`. That
fails here ("/lib/ld-linux.so.2: could not open"), as the container has no 32-bit libraries.
Decision: Set `WINEARCH=wow64` in `scripts/env.sh`.
Consequences: No i386 packages needed. All our programs are 64-bit.

## D-009: Test app captures after Present
Date: 2026-12-24
Status: accepted
Context: A `Present` hook changes the backbuffer after the app has finished drawing.
Decision: The swapchain has one buffer and `DXGI_SWAP_EFFECT_SEQUENTIAL`, so the backbuffer keeps
its content and is read back after `Present`. A test compares it with an X screenshot.
Consequences: Captures include what the hook draws. Flip-model swapchains are not covered.

## D-010: Milestones are reviewed as GitHub PRs
Date: 2026-12-24
Status: accepted
Context: After M1 the user asked for a GitHub repository, a remote and a PR.
Decision: Private repository `8-prime/ac-vk-renderer` as `origin`, one PR per milestone branch.
Consequences: Changes the "no remote" part of D-003. The user still does the merge. The rule
against uploading AC assets, or renders made from them, applies to pushes and PRs too.

## D-011: Load the DLL with a launcher, hook by patching vtables
Date: 2026-12-24
Status: accepted
Context: The test app must stay unmodified, and hooks must be in place before its first frame.
Decision: `acvk-inject` starts the app suspended, loads `acvk_hook.dll` with a remote
`LoadLibraryW` thread, waits for an event that says the hooks are installed, then resumes the app.
`DllMain` only starts a thread. That thread creates a throwaway device and swapchain, and patches
the vtable that DXVK's swapchains share. No hooking library is used.
Consequences: The DLL does not care how it is loaded, so a proxy DLL stays possible for real AC,
where another launcher starts `acs.exe`. With a proxy nothing holds the app back, so early frames
may be missed. How the hooks interact with CSP's own hooks is untested.

## D-012: D3D11 allocates the shared textures, Vulkan imports them
Date: 2026-12-24
Status: accepted
Context: `share_probe` tried both directions with both handle kinds on DXVK 3.2.1. Textures from
D3D11 work both ways with KMT and NT handles. DXVK cannot open memory that Vulkan exports: it
needs metadata about the texture that only DXVK's own exports have.
Decision: Create the textures with `SHARED | SHARED_NTHANDLE` and import them as `OPAQUE_WIN32`,
which is the type DXVK uses. The KMT kind also works, but DXVK logs warnings for it.
Consequences: Opaque memory needs equal image parameters on both sides, so `share.rs` copies how
DXVK creates its images: usage, view formats, dedicated allocation. Check this after a DXVK
update. lavapipe is forgiving here; only a real GPU can prove that tiling and compression match.

## D-013: Classify each draw by its pipeline state alone
Date: 2026-12-24
Status: accepted
Context: Scene and UI draws must be told apart, in the test app now and in AC with CSP later.
Decision: The rules in `filter.rs` look only at the state of the current draw: the depth test,
the target, blending, and whether the first pixel shader input is a render target of screen size.
They do not follow the scene's data through copies, resolves or compute passes. The state is read
back from the context at each draw, and `GetBuffer` is hooked to know the backbuffer in time for
the first frame.
Consequences: No history that can go wrong, and a rule can be tested with one line of a trace.
A UI that is composed in a screen-size texture first would be taken for scene. Reading the state
costs several calls per draw, whose price in a real AC frame is not measured.

## D-014: Base colour includes AC's tiled ground layers and paint texture
Date: 2026-12-24
Status: accepted
Context: `goal.md` lists detail materials as a non-goal. But the diffuse map of `ksMultilayer` only
tints four tiled textures, so grass and dirt came out white, and a car's paint colour is only in
`txDetail`. Diffuse colour is wrong without them.
Decision: Read these textures for the base colour only. Detail normal maps, `txMaps` and reflections
stay out.
Consequences: Eight textures per material. The mapping is in `docs/materials.md`.

## D-015: Light colours as stored
Date: 2026-12-24
Status: superseded by D-019
Context: Tone mapping is a non-goal, and the KN5 constants (`ksAmbient` and `ksDiffuse` around 0.4)
give plausible pictures when multiplied with the texture values as they are.
Decision: No sRGB formats and no conversion to linear light, in textures and targets.
Consequences: Light adds up as in older games. It matches the 8-bit backbuffer of the app, so no
conversion is needed there. HDR or physically based light would need to change this.

## D-016: Transforms through a fixed record in shared memory
Date: 2026-12-24
Status: accepted
Context: The test app must supply car, wheels and camera now, and a CSP script later.
Decision: One 392-byte record in the mapping `Local\acvk-state`, guarded by a sequence number and
written before the frame's first draw. The layout is in `docs/state.md`. Until there is a valid
record, the app keeps its own scene.
Consequences: One car. If a script writes another transform convention, change the script's side.

## D-017: Raster first, standard Vulkan 1.3
Date: 2026-12-25
Status: accepted
Context: The user does not want to rely on ray tracing or on modern NVIDIA GPUs for performance.
Decision: Everything is rasterised or baked. Beyond Vulkan 1.3's guaranteed features we require only
common optional ones: indirect draws with count, descriptor indexing, min/max samplers and BC
textures. Mesh shaders and ray queries may not be required.
Consequences: Bounced light and wide occlusion are baked per track. lavapipe can run everything.

## D-018: Clustered forward with 4x MSAA
Date: 2026-12-25
Status: accepted
Context: The user asked about deferred rendering and wants to copy ACC, Forza Horizon and GTA 6.
Forza Horizon 5 reportedly uses Forward+ with MSAA. GTA 6 reportedly relies on ray tracing (D-017).
A track has one main light by day, much glass and clear coat, and very fine geometry.
Decision: A depth and normal pre-pass, then clustered forward shading with 4x MSAA. The pre-pass
feeds ambient occlusion and screen-space reflections.
Consequences: No G-buffer. Overdraw in leaves is costly, so the pre-pass and culling matter. MSAA is
part of M6, as adding it later would touch every pass. Temporal anti-aliasing stays optional.

## D-019: Linear HDR light and physically based materials
Date: 2026-12-25
Status: accepted
Context: In tests on three views, linear light with a realistic balance of sun and sky and tone
mapping changed the picture most. The user approved replacing D-015 and its references.
Decision: sRGB textures, linear light in 16-bit float, tone mapping at the end, and a physically based
material model fed by AC's maps and constants. The output to D3D11 stays 8-bit.
Consequences: Supersedes D-006 and D-015. Extends D-014: `txMaps`, reflections and detail maps are now
in scope. All reference pictures change in M7.

## D-020: Real 3D geometry for trackside objects
Date: 2026-12-25
Status: accepted
Context: The user calls trees as sprites outdated, and does not want the old cards polished.
Decision: Trackside trees, near grass and guardrails are replaced by 3D models at the original places.
Trees have geometry for leaves or small twigs, never cards of whole trees or big branches.
Consequences: Millions of triangles per frame before culling, so M6 comes first. Impostors are only an
option for the distant hills, after asking the user.

## D-021: CC0 assets only, fetched by script
Date: 2026-12-25
Status: accepted
Context: The user allows downloading CC0 models and textures. Licences on model sites are mixed.
Decision: Use an asset only if its own page or its site's licence page says CC0, checked at download.
A script fetches them with pinned checksums into `~/.local/share/ac-vk/assets`. `docs/assets.md` lists
name, author, URL, licence, date and checksum. Files enter the repository only after the user saw them.
Consequences: Other licences, purchases and accounts need the user's permission. Poly Haven's API asks for a
user agent that names the software: use `ac-vk-renderer`, without personal data.

## D-022: The user measures performance
Date: 2026-12-25
Status: accepted
Context: This server has only lavapipe, which says nothing about speed. The user has an RTX 4070 Super.
Decision: A native benchmark prints GPU times per pass. The user runs it at the end of M6, M8 and M10.
Consequences: Pictures and correctness are proven here, speed is not. Never claim a frame rate that the
user did not measure. Other vendors' cards remain untested.

## D-023: Two rounds of occlusion culling, with draws in a fixed order
Date: 2026-12-25
Status: accepted
Context: Culling with the last frame's depth alone makes things pop up when the camera moves. AC's tracks
have surfaces in the same place, whose winner depends on the order of the draws.
Decision: Draw what was visible before, make a depth pyramid, then test everything again and draw the rest.
A prefix sum keeps the draws in the order of the objects.
Consequences: Pictures do not depend on earlier frames. Tests compare them with culling turned off.

## D-024: meshoptimizer for levels of detail
Date: 2026-12-25
Status: accepted
Context: Simplifying meshes well is hard, and M8 needs it for trees.
Decision: Use the `meshopt` crate (MIT or Apache-2.0), which contains the C++ library (MIT). Errors of normals
weigh 3 m per unit, as 0.1 m gave dents in the car's paint. A build script links libstdc++ statically,
as the hook DLL may only need DLLs that the game's machine has.
Consequences: Building needs a C++ compiler for each target.

## D-025: Buffers through device addresses
Date: 2026-12-25
Status: accepted
Context: Shared buffers grow when models are added.
Decision: Shaders get buffer addresses from the frame's data. Vulkan 1.3 guarantees the feature. Only images
use descriptors.
Consequences: No descriptor updates when a buffer is replaced, but validation cannot check these reads. Min/max
samplers from D-017 are not needed, so they are not required.

## D-026: One model of the atmosphere gives all light, computed on the CPU
Date: 2026-12-25
Status: accepted
Context: Sun, sky, ambient light and haze must agree at any time of day, and tests must be able to check them.
Decision: Our own implementation of Hillaire's method (2020) in `atmosphere.rs`. One number, the haze, sets
both the sky and how far one can see. Exposure follows from the sun's place, not from the picture. The tone curve is
Uchimura's, applied per sample before averaging.
Consequences: No clouds. A new sky takes tens of milliseconds, which only matters once the sun moves.

## D-027: Materials are guessed from shaders, names and constants
Date: 2026-12-25
Status: accepted
Context: AC's files have no roughness and do not say what is metal.
Decision: `materials.rs` in `content` sorts materials into kinds with short general rules in English and Italian.
The renderer only knows physical values. Leaves on cards are lit as if they pointed everywhere.
Consequences: Some materials of other mods will be guessed wrong and look like plastic, not broken.

## D-028: Reflections from cubes along AC's own line
Date: 2026-12-25
Status: accepted
Context: Reflections need the surroundings, and the track is too long for one place.
Decision: Up to 63 cubes of 128 pixels, captured in the background, blended by distance without
correcting for the place of the surface. Sky alone where there is no line. The sun's disc is left out of them.
Consequences: About 67 MB. Near things are out of place in a reflection, until M10 adds a live cube for the car.

## D-029: All trees come from our own generator
Date: 2026-12-26
Status: accepted
Context: T-062 planned to convert CC0 scans. They have 1.8 to 17 million triangles, and none is a species that
fits Magione's broadleaf trees.
Decision: `plants/` in `content` grows five kinds of trees from a few numbers each, with real leaves. Only bark and
leaf textures are downloaded (`docs/assets.md`). Several trees of a kind are shared by all places.
Consequences: No converter. A new species is a table of numbers. Trees are less detailed than scans close up.

## D-030: Leaves and grass are drawn without vertices, with a smooth level of detail
Date: 2026-12-26
Status: accepted
Context: Steps between levels of detail pop, and vertices for each leaf cost memory.
Decision: The vertex shader builds leaves and blades from lists in random order. A view draws the first part of
a list, by distance, and makes the rest larger. The last ones shrink to nothing before they are left out.
Consequences: Nothing pops, and no mesh shaders are needed. The cost follows from `Settings::leaf_size` and
`grass_reach`, which are the knobs for T-071.

## D-031: A file of rules per track
Date: 2026-12-26
Status: accepted
Context: Only a person can say what species a picture shows, and which steel parts are guardrails.
Decision: `crates/content/tracks/<track>.ini`, built into the program. Grass is found by its shader on any track.
Consequences: Without a file, trees and rails stay as AC has them.

## D-032: Baked light as bricks of points, with patches that are lit again
Date: 2026-12-26
Status: accepted
Context: Shade under trees, stands and roofs needs to know the sky from every place, for the car too, and bounced light
must follow the sun. Vertices and textures of tracks are too irregular to keep this.
Decision: Bricks of points near AC's line (`docs/renderer.md`). Our own ray caster in `content` bakes them on the CPU, without a
dependency. The renderer only gets data, and lights the patches again on the CPU when the sun moves.
Consequences: The first start with a track takes tens of seconds longer, later ones do not. About 50 MB on disk for Magione. Tracks
without AC's line have no baked light. Walls thinner than about 2 m may leak.

## D-033: Temporal anti-aliasing is a setting on top of MSAA
Date: 2026-12-26
Status: accepted
Context: `goal.md` forbids that an effect is the only anti-aliasing and depends on earlier frames.
Decision: `Settings::temporal`, off by default, with 4x MSAA in both cases. Blended surfaces that hide what is behind them write
their motion too, as fences did smear without that.
Consequences: Without it, leaves and thin wires still flicker a bit. The user can turn it on with `ACVK_TEMPORAL=1`.

## D-034: Blender's path tracer as the ground truth
Date: 2026-12-26
Status: accepted
Context: The user asked for an unbiased picture of the same scene, as a car looked out of place on the road. It showed two errors
that nobody had found by looking.
Decision: The user wants the tooling in the repository: `scripts/truth.sh`, `scripts/reference.py` and the `export` example. Blender is
downloaded to `out/tools/` and is not a dependency of the renderer.
Consequences: Constants that stand for something too fine to compute can be fitted, as that of grass. Test them on a view that was not
used for the fit. M10's reflections and lights should be checked with it too.

## D-035: Mirrors are windows that we adjust
Date: 2026-12-26
Status: accepted
Context: True reflections in the Abarth's own mirror glass show the roof and a door, as AC maps a rear camera onto it.
Decision: Draw the scene through each mirror from the mirrored eye, as if the driver had adjusted the glass. The driver's eye is the last
camera that was inside of the car. Outer mirrors are bent by a radius of 1.4 m.
Consequences: Right for any camera, and no data per car is needed. A mirror costs a small view of the scene, one per frame by default.

## D-036: Wet roads mirror the picture after all else is drawn
Date: 2026-12-26
Status: accepted
Context: The scene is drawn forward with 4x MSAA, so reflections of the same frame are not there when the road is shaded.
Decision: The road takes the cubes' reflections and writes where its water is. A later pass follows rays through the depth image and adds the
difference. Puddles come from a noise in the world.
Consequences: No lag of a frame, and everything falls back to the cubes. Costs a second target while it is wet, nothing while it is dry.

## D-037: Lamps at night use the sun's shadow maps, and Magione gets masts
Date: 2026-12-26
Status: accepted
Context: 100 lamps are asked for, and Magione has none. The sun's four shadow maps are idle at night.
Decision: Lamps in clusters of the view with a bit for each lamp. The four closest get the maps. Masts beside the track come from the rules
of the track (`MASTS_0`), and are only there while the track's lights are on.
Consequences: Pictures by day are as before. At dusk, lamps have no shadows. Other tracks need rules for masts, but not for garages.

## D-038: The night is brighter than in truth
Date: 2026-12-26
Status: accepted
Context: A real moon would leave the picture black, and such light does not fit into 16-bit colours.
Decision: A full moon opposite of the sun, ten times too bright, and a camera that shows more at night. All light has a factor up to 1024.
Exposure follows from sun and lamps, still not from the picture.
Consequences: No setting for the moon. The phase and place of the real one would need the date.

## D-039: Version 2 of the shared memory
Date: 2026-12-26
Status: accepted
Context: The DLL must know sun, wetness and lamps of the game.
Decision: Three fields at the end of the record (`docs/state.md`), and version 2.
Consequences: A writer of version 1 is ignored.

## D-040: The performance target is confirmed, and missed so far
Date: 2026-12-26
Status: accepted
Context: The user ran the benchmark of M10 on the RTX 4070 Super: native Linux build, driver 620.85.02, 2560x1440, 1200 frames
per run. Total GPU time in ms:

| Run | Chase mean / 95 % | Cockpit mean / 95 % |
|---|---|---|
| normal | 12.8 / 15.4 | 10.4 / 12.0 |
| 1 sample per pixel | 10.0 / 13.3 | 8.3 / 10.2 |
| fast occlusion | 12.4 / 15.5 | 9.5 / 11.2 |
| temporal | 14.0 / 17.0 | 11.9 / 13.9 |
| half-size shadow maps | 11.9 / 14.4 | 10.0 / 11.7 |
| wet | 18.3 / 22.0 | 11.2 / 13.1 |
| wet night, all lamps | 23.7 / 33.1 | 12.4 / 16.6 |
| no mirrors or live reflections | 10.3 / 12.6 | 8.4 / 10.0 |

Decision: At 2560x1440 with 4x MSAA and default settings, in the chase and the cockpit view, the mean is at most 8.3 ms on a dry day,
and at most 11.1 ms when wet and on a wet night. The user does not accept the numbers above as final.
Consequences: M11 is added for performance. M6 and M10 are done all the same, as their benchmark has been run.

## D-041: Temporal anti-aliasing stays off by default
Date: 2026-12-26
Status: accepted
Context: Asked since M9 (D-033). In the run of D-040 it adds 1.2 ms in the chase view and 1.5 ms in the cockpit.
Decision: The user keeps it off by default.
Consequences: Look at it again once the target of D-040 is met.

## D-042: Count the work of shaders where time cannot be measured
Date: 2026-12-27
Status: accepted
Context: Only the user can measure times (D-022), and lavapipe's say nothing. But where the work is does not depend on the device.
Decision: `acvk-bench --work yes` counts how often vertex, fragment and compute shaders run in each pass, with Vulkan's pipeline statistics.
Consequences: It explained the peaks of D-040: mirrors at night had 25 million vertices per frame in the chase view, now 1.2 million.
It is a guide, not a proof. The target still needs a run of the user.

## D-043: Cheaper frames, with small losses that hardly show
Date: 2026-12-27
Status: accepted
Context: The target of D-040 was missed by up to 12 ms.
Decision: Fast occlusion is the default. Plants mirror the light that arrives, not the cubes. Rough wet roads follow a quarter of the rays.
Mirrors that are small on the screen get small pictures. Small views have two shadow maps up to 200 m, and none of lamps.
Of the two farthest shadow maps, one is drawn per frame. Leaves stay at 5 pixels; the benchmark has a run with 6.5 (`leaves`).
Consequences: Trees under lamps are darker and no longer greyish, which was a known fault. The user must accept the pictures in `out/m11/`.

## D-044: Prereleases on GitHub
Date: 2026-12-27
Status: accepted
Context: The user wants other tools to fetch and test what was built. The hook DLL reports no frame rates or GPU times.
Decision: `scripts/release.sh --publish` makes prereleases `v0.1.0-pre.N` with the benchmark, hook DLL, injector, test app and CC0
textures for Windows. It runs here, not in GitHub Actions.
Consequences: Speed is still measured with `acvk-bench`. The zip has none of AC's files.

## D-045: The performance target is met
Date: 2026-12-27
Status: accepted
Context: The user ran the benchmark of M11 twice on the RTX 4070 Super. Mean GPU ms per frame:

| Run | M10 | M11 | M11 repeat | Target |
| --- | --- | --- | --- | --- |
| dry, chase | 12.8 | 6.7 | 6.5 | 8.3 |
| dry, cockpit | 10.4 | 5.5 | 5.4 | 8.3 |
| wet, chase | 18.3 | 8.0 | 7.6 | 11.1 |
| wet, cockpit | 11.2 | 5.7 | 6.0 | 11.1 |
| wet night, chase | 23.7 | 8.2 | 8.4 | 11.1 |
| wet night, cockpit | 12.4 | 6.3 | 6.5 | 11.1 |

Decision: The target of D-040 is met in all runs. No more tuning in M11; `leaf_size` stays at 5.
Consequences: The user sent means only, so peaks (95 % and worst) after M11 are not known here.

## D-046: A grade before the tone curve, and roads by the classes of the CIE
Date: 2026-12-27
Status: accepted
Context: The user found the look natural but dull, graffiti too dark, and the road's texture gone in the glare of a low sun.
Decision: `graded` in `tone.glsl` brightens sunlit things more than shaded ones and makes colours 18 % stronger. That is taste. The
light before it stays physical, and is what is compared with Blender. The gloss of asphalt is scaled to the same mean on all
tracks, so that its glare is that of class R3. Paint on roads is brightened to 55 %. Kerbs and concrete are matt, by name.
Consequences: Baked light is made again once per track, as colours of the ground have changed. Pictures are in `out/tone-and-roads/`.

## D-047: The graphics card decides how large the light volume is
Date: 2026-12-27
Status: accepted
Context: The Nordschleife had no baked light, as its bricks did not fit into textures of 256 texels, the least that Vulkan allows. The
user wants it, but the renderer must go on working on weaker cards.
Decision: Textures are as large as the bricks need. Before baking, the renderer asks the card what it can do. If that is too little,
the volume gets narrower in two steps, and then goes away. The size of the card's memory counts, not what is free: otherwise a
volume might not fit the next time and would be baked again. Trees are kept once each while baking.
Consequences: All tracks bake once more, as the files have a new format. A height map as a cheap substitute is put off.

## D-048: A program of its own computes light ahead of the first drive
Date: 2026-12-27
Status: accepted
Context: The first start on a track takes minutes with the game's own picture. Files with finished light cannot be offered for download:
they are made from the geometry and colours of tracks that belong to others, and must match the user's files anyway.
Decision: `acvk-bake.exe` in the package for Muretto does what the DLL does, with the same code, and prints how far it is. It is a
Windows program also under Proton, as files from Linux differ in the last digits. Muretto asks it before the first drive, and for any
or all tracks when the user wants it. The DLL still computes light itself if there is no file.
Consequences: `"bake": true` in `package.json`. The program always loads the track to see whether its file still fits, which takes
seconds, so Muretto keeps a note for which version of the renderer and of the track it did.

## D-049: The eye adapts to the cabin
Date: 2026-12-27
Status: accepted
Context: The cabin was nearly black by day. A path tracer shows it even darker, so no light is missing. Pictures of the game are bright
there because its light does not differ as much between inside and outside as real light does.
Decision: Someone in a car sees both, as the eye adapts to each while it looks there. `adapted_to_cabin` in `surface.glsl` brightens
what is dark in the car that the camera is in, up to 5 times, and leaves patches of sun alone. It fades out towards night, when the
eye has adapted to the dark already. Banners and stickers on windows are foil, which light falls through, and cover what is behind
them where they are over 80 % opaque: in AC a sixth comes through, but there nothing is brighter than white.
Consequences: This is taste, like the grade of D-046, and must be off in comparisons with a path tracer from inside a car.

## D-050: Headlights do not change the exposure
Date: 2026-12-28
Status: accepted
Context: The user found it jarring that turning on the headlights changes the brightness of the whole scene, and that night is not night.
The sky was 8 times brighter without them.
Decision: Only lamps that stand on the track count for the exposure. The camera makes up for less darkness than before, so that a night is
about as dark without headlights as with them. Headlights are a bit stronger and reach further, but send less light down right before the bumper.
Consequences: Without any lights, one sees little more than outlines at night, as in reality. `DARKEST` in `atmosphere.rs` is the number to change.

## D-051: Far plants are pictures that are lit
Date: 2026-12-28
Status: accepted
Context: The user finds the draw distance of plants jarring, and wants to get closer to the Chlorophyll Engine. Far trees had few leaves of 5 pixels
each, which looked like paper, turned into another tree at 270 m, and had no shadows. That engine draws far forests as aggregates made of voxels.
Decision: Pictures of each plant from 36 sides, with normals, depth and how much sun reaches each point. They are lit by the same
shader as everything else. Real voxels would need far more memory or another way to draw, and we stay with what all cards can do (D-017).
Consequences: GPU times are 1 to 19 % lower than before on the Nordschleife and up to 17 % lower on Magione, whose wet night in the chase view stays the
same (means of three alternating runs). The first load of the Nordschleife takes about 10 seconds more, later ones less than one.
They are in a model of their own, so the baked light of tracks stays valid. Grass now reaches 250 m, which cost nothing that could be measured.

## D-052: Plants have natural colours
Date: 2026-12-28
Status: accepted
Context: Grass in headlights was a toxic green. Its strongest channel was 57 times its weakest one, and in the user's reference video it is 5 to 8.
Decision: `natural` in `scene.glsl` limits that for ground and plants, and the grade does not make strong colours stronger. The brightness stays the same.
Consequences: Also by day, grass is a bit less green. The general look of D-046 stays.

## D-053: Pictures of plants look like their models, and come closer
Date: 2026-12-28
Status: accepted
Context: The user still saw trees change on the Nordschleife with D-051, and wants higher frame rates. The pictures were up to 1.7 times too
bright, blurred and shaped like balls, and a third of the GPU's time went into the leaves of trees that are not that close.
Decision: Pictures of trees have twice the texels to each side, the normals of single leaves, and a depth of their own in the shadow maps, where they
fade in. They now take over at 900 pixels instead of 330 (`Settings::plant_size`). Shadow maps have 2048 texels to each side instead of
4096, which one cannot tell apart, and end 2 km away. Mirrors and reflections use pictures of plants from almost everywhere.
Consequences: On the Nordschleife by day, GPU times are 22 % lower in the chase view and 25 % in the cockpit, and slow frames (the 95th percentile) 29 % and
34 %. On Magione it is about 11 % by day. The pictures take 560 MB on the Nordschleife instead of 260, and about 20 seconds when it is loaded for the first time.
