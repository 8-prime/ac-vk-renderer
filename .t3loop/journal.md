# Journal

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

## Iteration 2 of the loop "Renderer improvements" (2026-12-25)
Worked on: T-052 to T-059
Outcome: continue
Notes: M7 is built on branch `m7-light-materials` (D-026, D-027, D-028). The user accepted the
look and merged PR #7. The benchmark (T-051) comes later, as the user is away from the PC: remind them at T-071.
M8 goes on branch `m8-trackside`, which exists. Start with T-060.
- `renderer.rs` is now thin: `view.rs` draws one picture, `environment.rs` has sky and probes.
- Pictures of all steps are in `out/m7/`, those before in `out/m6/msaa/`. `out/reference/` is new, M6's are in
  `out/reference-m6/`. `scripts/views.sh` has three more views: inside the car, and two at a low sun.
- Pitfall: the first captured cubes had the sun's disc in them. Everything looked washed out, not wrong.
- On lavapipe a frame that captures reflections takes seconds; the fence timeout is 60 s now.
- The grass cards stand out from the ground more than before. T-068 replaces them; not worth polishing.
- `Material::translucency` is meant for M8's real leaves, `leaves` only for AC's cards.
