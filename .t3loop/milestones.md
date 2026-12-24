# Milestones

## M1: D3D11 test app
Status: planned
Exit criteria:
- One script sets up the user-level Wine and DXVK environment from pinned versions.
- The test app runs headless under Wine, DXVK and lavapipe, and draws a fake 3D scene, then a
  fake UI, then presents.
- An automated test saves a frame and checks scene and UI pixels.

## M2: Injected hook DLL
Status: planned
Exit criteria:
- The DLL loads into the unmodified test app and logs hooked `Present` calls.
- The saved frame is identical with and without the DLL, and the app exits cleanly.

## M3: Vulkan image through a shared texture
Status: planned
Exit criteria:
- A triangle drawn on the DLL's own Vulkan device appears in the test app's window.
- It arrives through a shared texture, not a CPU copy, and animates over 100 or more frames
  without stale or torn frames, using CPU waits.

## M4: Scene dropped, UI kept
Status: planned
Exit criteria:
- The fake scene is gone, the Vulkan image is in its place, and the UI is drawn on top.
- UI pixels match a run without the DLL; tests cover the rule that separates scene from UI.

## M5: KN5 car and track in the test app
Status: planned
Exit criteria:
- The loader parses all KN5 files in `assets/ac/`, and rejects malformed input without panics.
- Offscreen renders of the Abarth 500 and Magione are textured and lit as `goal.md` describes,
  with image comparison tests.
- The car on the track appears in the test app through the DLL, under the UI, with moving car
  and camera.
