# Tasks

## M1: D3D11 test app
- [x] T-001 Verify the installed tools and create the Cargo workspace
- [x] T-002 Write the setup script for a pinned Wine, DXVK and prefix
- [x] T-003 Create the test app with a window, swapchain and clean exit after N frames
- [x] T-004 Draw the fake scene and the fake UI
- [x] T-005 Add frame capture and `scripts/test-wine.sh` with pixel checks

## M2: Injected hook DLL
- [x] T-006 Build the DLL and load it into the unmodified test app
- [x] T-007 Hook `Present` and log device, swapchain and backbuffer details
- [x] T-008 Test that the frame is unchanged with the DLL, including resize and exit

## M3: Vulkan image through a shared texture
- [x] T-009 Create the DLL's own Vulkan device on the same adapter and log its capabilities
- [x] T-010 Share one texture between both devices and check a solid colour arrives
- [x] T-011 Draw an animated triangle and copy it to the backbuffer in `Present`
- [x] T-012 Add buffered slots with CPU waits and a 100-frame test

## M4: Scene dropped, UI kept
- [x] T-013 Hook the context's draw, clear and render-target calls and log a frame trace
- [x] T-014 Classify scene, post-processing and UI draws, with unit tests on recorded traces
- [x] T-015 Drop scene draws and insert the Vulkan image before the first UI draw
- [x] T-016 Test that UI pixels match the original and no scene pixels remain

## M5: KN5 car and track in the test app
- [x] T-017 Write the KN5 loader: textures, materials, node tree, meshes
- [x] T-018 Test the loader on all asset files and on truncated or corrupt input
- [x] T-019 Build the offscreen native Vulkan renderer with image comparison tests
- [x] T-020 Render the Abarth 500 geometry with the node hierarchy and correct handedness
- [x] T-021 Load DDS textures and render diffuse materials for car and track
- [x] T-022 Add sun and ambient light, normal maps, alpha test and blending
- [x] T-023 Add one shadow map and accept the final offscreen views
- [x] T-024 Render the car on the track through the DLL in the test app
- [x] T-025 Drive car, wheel and camera transforms from the test app over shared memory
- [x] T-026 Add the end-to-end test and the documented demo command
- [x] T-027 Update the README and write the notes for the real-AC follow-up loop
- [!] T-040 Verify shared fence or keyed mutex sync on the HD 530 (blocked: host GPU not enabled, see D-005; does not block completion)

## M6: GPU-driven foundation
- [x] T-041 Raise the required device features to those in D-017 and fail with a clear message
  - Checked with `vulkaninfo`: lavapipe 25.0.7 has them all.
- [x] T-042 Add a render graph or equal helper for passes, targets and barriers
  - `renderer.rs` has 735 lines and two passes; about ten passes follow. Keep it small.
- [x] T-043 Put vertices, indices, transforms and materials in shared buffers with bindless textures
- [x] T-044 Cull and select levels of detail in compute, and draw with indirect count
  - Several views per frame (camera, cascades, later mirrors and cubemap faces) from one path.
  - Frustum first, then occlusion with last frame's depth. Prove both with counters in a test.
- [x] T-045 Draw into a 16-bit float target with 4x MSAA, resolve, and copy to the 8-bit output
  - The look stays as in D-015 here. Compare with M5's references at one sample, then turn MSAA on.
- [x] T-046 Add the depth and normal pre-pass, with alpha to coverage for cut-out materials
- [x] T-047 Replace the shadow box with cascades that do not swim when the camera moves
  - Bug to cover with a test: beyond the box's far end, depth is over 1 and compares as shadowed.
    Distant hills turn black. Casters towards the sun outside a cascade must still count.
- [x] T-048 Simplify meshes into levels of detail
  - Prefer a crate with a permissive licence, such as meshoptimizer bindings.
- [x] T-049 Test a synthetic scene with 10 million triangles through all passes
- [x] T-050 Add the benchmark: fixed camera paths, GPU timestamps per pass, a short text report
  - Native Linux and Windows, no AC needed at run time beyond its files. One documented command.
- [x] T-051 Ask the user for a run on the RTX 4070 Super, and to confirm the performance target
  - Asked in iteration 1 of this loop. `scripts/build-bench.sh` makes `out/bench/acvk-bench.exe`.

## M7: Light, sky and materials
- [x] T-052 Read colour textures as sRGB, light in linear, and add exposure and tone mapping
  - Supersedes D-015. The KN5 constants were made for the old way; find a mapping and document it.
- [x] T-053 Add a sky model that gives sky colour, sun colour and ambient light for a sun position
- [x] T-054 Add haze that uses the sky's colours and grows with distance and lower height
- [x] T-055 Add the physically based material model and map AC's shaders to it
  - Metal, paint with clear coat, glass, rubber, asphalt, foliage. Start with `guardrails` and the car.
  - AC has no roughness or metal maps: derive them from `txMaps`, `ksSpecularEXP` and `fresnel*`,
    with rules by name for the rest. Update `docs/materials.md`.
- [x] T-056 Add prefiltered cubemaps for sky and surroundings, placed along the track
- [x] T-057 Add screen-space ambient occlusion from the pre-pass, with a quality setting
- [x] T-058 Add tests for energy: a white object in even light, and a grey card in sun and shade
- [x] T-059 Tune the views at noon and low sun, show the user, and replace the references

## M8: 3D trackside objects
- [x] T-060 Write the fetch script and `docs/assets.md` for CC0 assets (D-021)
- [x] T-061 Choose tree models for the species and show the user pictures, licences and sizes
  - Outcome: all species are generated (D-029). Only bark and leaf textures are downloaded.
  - Candidates and gaps: `docs/rendering-plan.md`. Broadleaf trees are the open problem.
- [x] T-062 Write the converter from downloaded models to our format, with levels of detail
  - Not needed, see D-029.
  - The originals have up to 17 million triangles.
- [x] T-063 Build the broadleaf species that no model covers with our own generator
  - Prototype in `out/prototype/src/tree.rs`. Its faults: round crowns, large and yellow leaves.
- [x] T-064 Move the tree extraction from the prototype into `content`, with tests
  - Finds position, height, width and species of 842 trees in Magione. Other tracks: rules file.
- [x] T-065 Draw the trees with wind, light through leaves and shadows from every cascade
- [x] T-066 Hide the changes between levels of detail, and check with a drive-by video
- [x] T-067 Replace the cards of the distant hill forests
  - Done in 3D: 36,254 trees made of large leaves. No impostors.
  - Simple 3D trees first. Lit impostors only if 3D costs too much; show the user before using them.
- [x] T-068 Draw grass blades near the camera and blend them into the ground further away
- [x] T-069 Replace guardrails with a modelled segment along the original line
  - The rails are the `guardrails` material, in 12 near and 12 far meshes, plus other steel parts.
    Collisions belong to AC: keep the face of the rail within 2 cm of the original.
- [ ] T-070 Apply the same to fences and tyre walls if T-069 worked well
  - Deferred, not part of M8's criteria. T-069 worked, but took its own code for each part. Do it after M9 if
    the user misses it; fences shimmer, which T-077 looks at anyway.
- [x] T-071 Ask the user for a benchmark run with trees and grass, and tune to the target
  - Measured, see D-040. The target is missed; the tuning moved to M11.

## M9: Shadows, occlusion and anti-aliasing
- [x] T-072 Soften shadows with distance from the caster, and add contact shadows
- [x] T-073 Bake sky visibility per track on the CPU, cached on disk with a key of its inputs
  - The prototype's ray caster in `out/prototype/src/main.rs` shows the effect.
- [x] T-074 Bake probes for bounced light that can be relit for any sun position
- [x] T-075 Use both in ambient light and reflections, for track, trees and the moving car
- [x] T-076 Add optional temporal anti-aliasing on top of MSAA, with motion vectors for wind and wheels
- [x] T-077 Measure shimmer in a slow camera video, before and after
- [x] T-086 Compare with a path tracer, and fix the light on the road beside the car and on grass
  - Asked for by the user in the review of T-078.
- [x] T-078 Show the user the views and a video

## M10: Reflections, wet road and night
- [x] T-079 Render a live cubemap around the car, a few faces per frame, and reflect it in paint and glass
  - `SceneView` and the sides of probes in `environment.rs` do most of this already.
- [x] T-080 Render the mirrors
- [x] T-081 Add damp and wet roads with puddles, and screen-space reflections that fall back to cubemaps
- [x] T-082 Cull lights in clusters, and add headlights, tail lights and track lights
  - Test with 100 lights. AC's track files may not say where lights are; if so, use the rules file.
- [x] T-083 Add night sky and exposure for dark scenes
  - Also bloom, and the sky's computation in a thread, as a moving sun costs tens of milliseconds per step.
- [x] T-084 Check the whole look through the DLL in the test app, and update README and docs
- [x] T-085 Ask the user for the final benchmark run and to accept the final views
  - Asked in iteration 5, with the PR of milestone 10. The same run answers T-051 and T-071.
  - Views accepted and PR #10 merged. The numbers are not accepted as final (D-040), see M11.

## M11: Performance
Times are means on the RTX 4070 Super (D-040). Do not estimate GPU speed from lavapipe. If it is unclear which
change helps, give the user variants to run. Turning off mirrors and live reflections is not enough: the
chase view would still take 10.3 ms.
- [x] T-087 Make the scene pass cheaper (6.1 ms chase, 4.0 cockpit; the largest cost)
- [x] T-088 Make ambient occlusion cheaper (1.9 ms; the fast setting takes 0.8)
  - Show the user both before changing the default.
- [x] T-089 Make the car's live reflections and the mirrors cheaper (1.5 + 0.8 ms)
- [x] T-090 Make the water pass cheaper in the chase view (5.0 ms, against 0.6 in the cockpit)
- [x] T-091 Remove the mirror peaks at night in the chase view (mean 3.1 ms, 95 % 10.1, worst 19.6)
- [x] T-092 Make shadows at night cheaper (mean 1.1 ms, 95 % 3.2)
- [x] T-093 Let the benchmark run only chosen settings, and correct its help: a full run takes about 5 minutes, not one
- [x] T-096 Publish Windows builds as prereleases on GitHub
  - Asked for by the user in the review of T-095.
- [x] T-094 Find the cause of white flecks on the car's paint and glass in the dark
  - Seen by the user in real AC with the sun below the horizon, brake lights on and track lamps off.
    Their picture: `out/m11/flecks-real-ac.png`. They were stars, drawn as large spots into the car's coarse cube.
- [x] T-095 Ask the user for a new benchmark run
  - Measured, the target is met (D-045). The user merged PR #11, after being asked to do so if the pictures are fine.
  - Asked in iteration 6, with the PR. If the target is missed, the runs `leaves`, `samples` and `views` show what helps.
