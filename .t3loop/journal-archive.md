# Journal archive

## Iteration 1 (2026-12-24)
Worked on: T-001, T-002, T-003, T-004, T-005
Outcome: continue
Notes: M1 is done on branch `m1-test-app`. DXVK 3.2.1 runs on lavapipe under Xvfb, so the plan's
base holds. How to run things: README, "Building and testing".
- For M3: DXVK enables `VK_KHR_external_memory_win32` on lavapipe, but reports external win32
  semaphores and keyed mutexes as 0. This confirms D-005 by a run.
- `DXVK_LOG_LEVEL=info` prints about 250 lines; always filter it.
- The app draws clockwise 2D triangles with a separate no-cull state. A black frame with a
  working clear means culled or dropped draws, not a DXVK fault.
- `--resize FRAME:WxH` exists for T-008. The top right frame counter helps T-012.
- `m1-test-app` is a PR on GitHub (D-010), waiting for the user's review and merge. Check that `main` has it before starting M2.

## Iteration 2 (2026-12-24)
Worked on: T-006, T-007, T-008
Outcome: continue
Notes: M2 is done on branch `m2-hook-dll` (D-011), as a PR waiting for the user's merge. Check that
`main` has it before starting M3.
- `App::run_hooked` in `acvk-e2e` runs the app with the DLL; `hook_log()` reads its log. Frames
  with and without the DLL are identical, also across resizes. A temporary clear in the hook made
  the comparison fail, so it does detect changes, and drawing from the hook works.
- `vtable::Original` patches any COM method; reuse it for the context hooks in T-013. The dummy
  device in `swapchain::install` is the place to get the context's vtable.
- Release every backbuffer reference before the hook returns, or `ResizeBuffers` fails. Objects
  kept for M3 that refer to the backbuffer must be dropped in the `resize_buffers` hook before it
  calls the original.
- The adapter LUID is in the hook log; T-009 can match it with Vulkan's `deviceLUID`.

## Iteration 3 (2026-12-24)
Worked on: T-009, T-010, T-011, T-012
Outcome: continue
Notes: M3 is done on branch `m3-shared-texture` (D-012), as a PR waiting for the user's merge. Check
that `main` has it before starting M4.
- `ACVK_HOOK_SHOW=triangle` replaces the whole backbuffer in `Present`, so it covers the UI. M4 must
  call `Slots::draw` before the first UI draw instead. It only uses `CopyResource` and an event
  query, so it does not change the app's pipeline state.
- Our image is drawn and waited for within the same frame: no added latency, but the app's thread
  waits for Vulkan. The waits are all in `CpuSync` (`slots.rs`), which T-040 can replace.
- D3D11 initialises a new texture on its own timeline. Without waiting for that, black areas appear
  after a resize. Removing either wait makes `overlay.rs` tests fail.
- lavapipe reports no LUID, so the device is matched by vendor and device ID.
- Validation in the app under Wine: set `VK_INSTANCE_LAYERS=VK_LAYER_KHRONOS_validation` and
  `VK_LAYER_SETTINGS_PATH` to a settings file with a `log_filename`. It was clean, for DXVK too.

## Iteration 4 (2026-12-24)
Worked on: T-013, T-014, T-015, T-016
Outcome: continue
Notes: M4 is done on branch `m4-draw-filter` (D-013), as a PR waiting for the user's merge. Check that
`main` has it before starting M5.
- `ACVK_HOOK_SHOW=triangle` now replaces only the scene. `ACVK_HOOK_FILTER=off` gives M3's
  behaviour, which the tests in `overlay.rs` use to see our image alone.
- `overlay::draw` is the one place that draws our image; for T-024 replace `Triangle` in its
  `Target`. It runs inside the app's first UI draw, with the filter's lock held.
- Hooked functions that are called from inside a hook go straight to the original (`outermost`).
- The app's `--direct`, `--no-ui` and `--late-scene` exist for the filter tests. The last one is the
  only proof that draws are dropped and not just covered; disabling the drop makes it fail.
- Not exercised: `DrawAuto`, MSAA resolves, command lists. The hand-written patterns in
  `filter.rs` are guesses about games, not recordings of AC.
- Open flake: `the_window_shows_the_triangle` failed once in a full run with "Invalid window handle
  (0x80070578)". Window creation failed in the hook's temporary window and in the app's own code,
  with no hook installed yet. Not reproduced in about 520 launches. Suspected, not shown: Wine's
  desktop closing between two tests. If it returns, try keeping one Wine window open in
  `test-wine.sh`. The full suite passed when run again.

## Iteration 5 (2026-12-24)
Worked on: T-017 to T-027
Outcome: continue
Notes: M5 is done on branch `m5-kn5-renderer` (D-014, D-015, D-016), as a PR waiting for the user's
merge. That merge is the last open point of the definition of done; then report `complete`.
- Demo: `scripts/demo.sh`. Follow-up notes for real AC: `docs/real-ac.md`.
- `crates/e2e/tests/scene.rs` compares the app's frames with a native render of the same state.
- lavapipe's anisotropic filter gives NaN (black) where the uv is constant. All material textures
  go through `sample_map` in `sample.glsl` for this reason.
- Pictures from assets are compared with `out/reference/`, which is local and made by the first
  run. After an intended change, look at the new pictures and use `ACVK_BLESS=1`.
- `kn5_info --details` and `render` (examples of `acvk-content`) are the tools to inspect models.
- The test flake noted in iteration 4 did not occur.

## Iteration 6 (2026-12-25)
Worked on: planning with the user, no tasks
Outcome: continue
Notes: M5 is merged and the first loop's goal is met. This is a new goal with milestones 6-10. No code
was changed. Start with T-041 on branch `m6-foundation`, and commit these files first.
- Read `docs/rendering-plan.md` for the frame design, measurements, asset candidates and views.
- Bug found in the current renderer, not fixed: hills beyond the shadow box are black (T-047).
- Pictures from planning are in `out/flatness/`, the code that made them in `out/prototype/`. Both are
  ignored by git and exist only on this server.
- Still open for the user: resolution, frame rate and VR. `goal.md` has provisional values.

## Iteration 1 of the loop "Renderer improvements" (2026-12-25)
Worked on: T-041 to T-051
Outcome: continue
Notes: M6 is built on branch `m6-foundation` (D-023, D-024, D-025). The user merged PR #6 without
sending benchmark numbers or confirming the target, so T-051 and M6's last criterion stay open. Remind
the user in the next summary. M7 goes on branch `m7-light-materials`, which exists. Start with T-052.
- `docs/renderer.md` describes the frame. Read it instead of the code first.
- At one sample and with the old shadow box, the six views differed from M5 in at most 7 pixels. Then
  cascades and 4x MSAA changed the look; the references in `out/reference/` are new, M5's are in
  `out/reference-m5/`. Pictures of each step are in `out/m6/`.
- `Device` with validation also checks synchronization now. Removing a barrier made it report hazards.
- The hook DLL must not need MinGW's DLLs; check with `x86_64-w64-mingw32-objdump -p` after adding C++.
- Shadows draw about 0.9 million triangles in 4 cascades, mostly grass cards. M8 removes those near the
  camera. If the user's numbers are bad, look at shadows first.
- Speed on a real GPU is unknown until the user reports.
- `acvk-bench --pictures 240` saves frames of a drive; `ffmpeg` makes a video of them. Slow: 2 s each.
