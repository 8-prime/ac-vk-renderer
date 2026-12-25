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
