# Tasks

## M1: D3D11 test app
- [x] T-001 Verify the installed tools and create the Cargo workspace
  - The user installs the apt packages (D-004). If any are missing, ask; do not work around it.
  - Crates: platform-independent renderer core, D3D11 integration DLL, test app.
- [x] T-002 Write the setup script for a pinned Wine, DXVK and prefix
  - Start with Kron4ek's `wine-proton-11.0-3-amd64` and DXVK 3.2.1. It needs no Steam runtime.
  - Smoke test: DXVK creates a D3D11 device on lavapipe under Xvfb. The whole plan rests on it.
- [x] T-003 Create the test app with a window, swapchain and clean exit after N frames
- [x] T-004 Draw the fake scene and the fake UI
  - Imitate a game: scene with depth into an offscreen target, a fullscreen pass to the
    backbuffer, then alpha-blended UI without depth. Use fixed, deterministic content.
- [x] T-005 Add frame capture and `scripts/test-wine.sh` with pixel checks

## M2: Injected hook DLL
- [x] T-006 Build the DLL and load it into the unmodified test app
  - Not named `dwrite.dll`, `d3d11.dll` or `dxgi.dll`. Record the loading method in decisions.
- [x] T-007 Hook `Present` and log device, swapchain and backbuffer details
  - Include `Present1` and `ResizeBuffers`. Never do heavy work in `DllMain`.
- [x] T-008 Test that the frame is unchanged with the DLL, including resize and exit

## M3: Vulkan image through a shared texture
- [x] T-009 Create the DLL's own Vulkan device on the same adapter and log its capabilities
- [x] T-010 Share one texture between both devices and check a solid colour arrives
  - Test both directions of creation (D3D11 or Vulkan allocates) and record what works.
- [x] T-011 Draw an animated triangle and copy it to the backbuffer in `Present`
- [x] T-012 Add buffered slots with CPU waits and a 100-frame test
  - Vulkan done: fence wait. D3D11 done reading: event query. Encode the frame number in the
    image to detect stale frames. Keep sync behind an interface so T-040 can replace it.

## M4: Scene dropped, UI kept
- [x] T-013 Hook the context's draw, clear and render-target calls and log a frame trace
  - Cover indexed, instanced and indirect draws.
- [x] T-014 Classify scene, post-processing and UI draws, with unit tests on recorded traces
  - Keep the rule configurable: real AC with CSP will differ from the test app.
- [x] T-015 Drop scene draws and insert the Vulkan image before the first UI draw
- [x] T-016 Test that UI pixels match the original and no scene pixels remain

## M5: KN5 car and track in the test app
- [x] T-017 Write the KN5 loader: textures, materials, node tree, meshes
  - Our files are version 6, `collider.kn5` is 5. AcTools is a format reference only; do not copy code (D-007).
- [x] T-018 Test the loader on all asset files and on truncated or corrupt input
- [x] T-019 Build the offscreen native Vulkan renderer with image comparison tests
  - Use a synthetic scene here; its reference image can be committed.
- [x] T-020 Render the Abarth 500 geometry with the node hierarchy and correct handedness
- [x] T-021 Load DDS textures and render diffuse materials for car and track
  - Check which formats the assets use. Render Magione through `models.ini`.
- [x] T-022 Add sun and ambient light, normal maps, alpha test and blending
  - Group AC's shader names into a few of our own; document the mapping in `docs/`.
- [x] T-023 Add one shadow map and accept the final offscreen views
- [ ] T-024 Render the car on the track through the DLL in the test app
- [ ] T-025 Drive car, wheel and camera transforms from the test app over shared memory
  - Use a layout that a CSP script could fill later with `ac.writeMemoryMappedFile`.
- [ ] T-026 Add the end-to-end test and the documented demo command
- [ ] T-027 Update the README and write the notes for the real-AC follow-up loop
- [!] T-040 Verify shared fence or keyed mutex sync on the HD 530 (blocked: host GPU not enabled, see D-005; does not block completion)
