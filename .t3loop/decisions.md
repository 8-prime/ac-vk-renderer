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
Status: accepted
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
Status: accepted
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
