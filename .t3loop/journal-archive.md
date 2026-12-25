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
