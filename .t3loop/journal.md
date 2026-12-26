# Journal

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

## Iteration 4 of the loop "Renderer improvements" (2026-12-26)
Worked on: T-072 to T-078, T-086
Outcome: continue
Notes: M9 is built on branch `m9-shadows-aa` (D-032, D-033, D-034). The user merged PR #9 after the fixes. They did not say whether
temporal anti-aliasing should be on by default, so it stays off (D-033): ask again with M10's views. T-071 and T-051 stay open until
the user can reach the PC: remind them at the end of M10. M10 goes on branch `m10-reflections-night`, which exists. Start with T-079.
- `docs/renderer.md` describes the light volume, the cache, contact shadows and temporal anti-aliasing.
- Baked light is in `~/.cache/ac-vk`. After a change in `bake/`, raise `VERSION` there or delete the files: old results
  hid my changes once.
- Flicker, from the `shimmer` example (4x MSAA, then temporal too): leaves 6.7 to 3.7, wires 0.69 to 0.39, grass 3.6 to 3.0,
  a fence close by 4.4 to 4.2. In fast motion, temporal makes grass and asphalt softer.
- The renderer lights the volume on the CPU whenever the sky is computed, so M10's thread for the sky must do that too.
- `Blocker` boxes stand for the car's shade on the ground. M10's mirrors and live cubes can use `SceneView` as it is: temporal is
  off for views other than the camera's.
- Pictures are in `out/m9/`, with `shimmer.mp4` and `drive.mp4`. M8's references are in `out/reference-m8/`.
- Never use `pkill -f` or `pgrep -f` with a pattern that is in the command itself: it finds its own shell.
- In the review the user found that the car had no shade on the road, and asked for a path traced picture (D-034). Tyre marks are blended
  and were not in the car's shade, so they glowed; grass was lit like a flat field. Both are fixed. Pictures are in `out/truth/`.
- The Wine test `the_ui_is_on_top_of_the_car_and_track` failed once before the app printed anything, and passed when run again.
- `out/reference/` is new again, the ones before are in `out/reference-m9a/`.

## Iteration 5 of the loop "Renderer improvements" (2026-12-26)
Worked on: T-079 to T-085
Outcome: continue
Notes: M10 is built on branch `m10-reflections-night` (D-035 to D-039). The user accepted the look, merged PR #10 and ran the benchmark
on the RTX 4070 Super. The target is confirmed but missed (D-040), so the user added M11. It goes on branch `m11-performance`, which
exists. Nothing of M11 is started. T-093 first makes later runs of the user shorter.
- The full report `acvk-bench.txt` did not arrive in this container. D-040 and M11's tasks have all numbers we got; ask for the
  file if times of other passes are needed.
- Another thread runs the DLL in real AC on the user's PC, not committed yet, on its own branch. It changes `crates/hook` (`context.rs`,
  `dll.rs`, `filter.rs`, `lib.rs`, `log.rs`, `swapchain.rs`, new `proxy.rs`), `README.md` and `docs/real-ac.md`. Avoid these files where possible.
- Known and not in M11: some bushes look greyish under lamps on a wet night. The cause is not found.
- `docs/renderer.md` describes the car's live cube, mirrors, water, lamps, night and glow, with their known gaps.
- `scene.frag` is now `surface.glsl`, included by `scene.frag` and `scene_water.frag`. `mirrors.rs`, `live.rs`, `lamps.rs`, `lens.rs` and `cubes.rs`
  are new in the renderer, `lamps.rs` in `content`.
- Two targets of one pass must have the same blend state and mask, as `independentBlend` is not a required feature.
- Light at night is too small for 16-bit floats. All of it has `SkyLight::boost`; new kinds of light must use it too.
- The box around the car comes from the transforms in its file. With turning wheels in it, shade and reflections trembled.
- `Settings` for tests that count exact pixels: `glow: 0.0`. For those that compare single frames: `car_sides: 0, mirrors: 0`.
- Pictures are in `out/m10/` (`before`, `after`, `demo`, `demo-night`, `night-drive.mp4`), M9's references in `out/reference-m9/`. The live reflections
  agree with the path tracer (`out/truth/m10-car/`). Wet roads and lamps were not compared, as the exporter does not know them.
- `scripts/test-wine.sh` takes 15 minutes now.
