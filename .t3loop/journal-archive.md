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
