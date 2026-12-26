# Journal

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

## Iteration 3 of the loop "Renderer improvements" (2026-12-26)
Worked on: T-060 to T-069
Outcome: continue
Notes: M8 is built on branch `m8-trackside` (D-029, D-030, D-031). The user accepted the look and merged PR #8.
T-070 is deferred. T-071 and T-051 stay open, as the user still cannot reach the PC: remind them at the end of M9.
M9 goes on branch `m9-shadows-aa`, which exists. Start with T-072.
- `docs/assets.md` has the assets and the rules for tracks, `docs/renderer.md` how plants are drawn.
- Magione: 902 trees (the prototype found 842), 36,254 far trees, 480,129 tufts of grass.
- Rail test: rays from AC's crests hit our face within 2 cm in 96 % of cases. The rest is at 109 ends and corners,
  where ours are painted or bent. Some ends look untidy where two rails meet.
- Pictures are in `out/m8/`, `out/m8/drive.mp4` is the drive. `out/reference/car-on-track.png` is new; M7's are in
  `out/reference-m7/`.
- Two models in one renderer get different blades, as the random numbers depend on the place in the seed buffer.
- `scripts/test-wine.sh` takes 11 minutes now, 7 of them in `scene.rs`: the debug DLL loads Magione slowly there.
- Loading Magione takes about 12 s in a release build. M9's cache on disk could hold the trees and rails too.
