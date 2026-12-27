# Milestones

## M1: D3D11 test app
Status: done
Exit criteria:
- One script sets up the user-level Wine and DXVK environment from pinned versions.
- The test app runs headless under Wine, DXVK and lavapipe, and draws a fake 3D scene, then a
  fake UI, then presents.
- An automated test saves a frame and checks scene and UI pixels.

## M2: Injected hook DLL
Status: done
Exit criteria:
- The DLL loads into the unmodified test app and logs hooked `Present` calls.
- The saved frame is identical with and without the DLL, and the app exits cleanly.

## M3: Vulkan image through a shared texture
Status: done
Exit criteria:
- A triangle drawn on the DLL's own Vulkan device appears in the test app's window.
- It arrives through a shared texture, not a CPU copy, and animates over 100 or more frames
  without stale or torn frames, using CPU waits.

## M4: Scene dropped, UI kept
Status: done
Exit criteria:
- The fake scene is gone, the Vulkan image is in its place, and the UI is drawn on top.
- UI pixels match a run without the DLL; tests cover the rule that separates scene from UI.

## M5: KN5 car and track in the test app
Status: done
Exit criteria:
- The loader parses all KN5 files in `assets/ac/`, and rejects malformed input without panics.
- Offscreen renders of the Abarth 500 and Magione are textured and lit as `goal.md` describes,
  with image comparison tests.
- The car on the track appears in the test app through the DLL, under the UI, with moving car
  and camera.

## M6: GPU-driven foundation
Status: done
Exit criteria:
- Culling and level of detail run in compute; draws are indirect; materials are bindless. Before
  any change of the look, pictures match M5's within the tests' tolerance.
- The scene is drawn into a 16-bit float target with 4x MSAA, after a depth and normal pre-pass.
- Cascaded shadows cover the whole visible track. The black hills are gone: a test fails with the
  old shadow box and passes now.
- A synthetic scene with 10 million or more triangles before culling renders correctly on lavapipe.
- A benchmark command prints GPU times per pass. The user has run it on the RTX 4070 Super.

## M7: Light, sky and materials
Status: done
Exit criteria:
- Light is linear and HDR, with exposure and tone mapping. Sun, sky, haze and ambient light come
  from one sky model and agree with each other at noon and at a low sun.
- Metal, paint, glass, rubber, asphalt and foliage are told apart. `txMaps` and `fresnel*` are used.
- Smooth surfaces reflect the sky and a cubemap of their surroundings; guardrails look like steel.
- Screen-space ambient occlusion darkens ambient light only, not sunlight.
- The user accepted the new pictures, which replace the references.

## M8: 3D trackside objects
Status: done
Exit criteria:
- All of Magione's 842 trackside trees are 3D models with leaves, wind and light through the leaves.
  None is a card or a picture of a tree, at any distance.
- Level of detail changes do not pop visibly in a drive-by video.
- Grass near the camera is made of blades. The grass cards are gone there.
- Guardrails have real bolts, overlaps and posts, and follow the original line.
- Every asset is listed in `docs/assets.md` with source, licence and checksum. All are CC0.
- On a track without rules, objects that are not recognised stay as they are.

## M9: Shadows, occlusion and anti-aliasing
Status: done
Exit criteria:
- Shadows are sharp at the contact and softer with distance, and small gaps under objects are dark.
- Sky visibility is baked per track, cached on disk, and used for ambient light and reflections.
  Under trees, stands and bridges it is visibly darker, for the car too.
- Bounced sunlight comes from baked probes and follows the time of day.
- Leaves, fences and power lines do not shimmer in a slow camera video. 4x MSAA alone stays usable.

## M10: Reflections, wet road and night
Status: done
Exit criteria:
- The car reflects its live surroundings. The mirrors show the scene.
- The road can be dry, damp or wet, with puddles and screen-space reflections.
- At night, headlights and track lights work, with 100 or more lights in view.
- The final views, a video and the final benchmark are accepted by the user.

## M11: Performance
Status: active
Exit criteria:
- The benchmark on the RTX 4070 Super meets the targets in `goal.md`.
- Before and after pictures of the standard views show no loss that the user has not accepted.
