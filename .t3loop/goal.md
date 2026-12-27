# Goal

## Objective
Make our renderer's picture of a real AC car and track look like a 2026 game, clearly ahead of AC
and CSP. Models for the pipeline: Forza Horizon without ray tracing, and Red Dead Redemption 2 for
occlusion. All work is done with native offscreen renders and the test app, not in AC. Findings
and frame design: `docs/rendering-plan.md`.

The first loop (milestones 1-5, done and merged) proved the injection chain.

## Scope
- Milestones 6-11: GPU-driven foundation, light and materials, 3D trackside objects, shadows and
  anti-aliasing, reflections, wet road and night, performance.
- The Abarth 500 on Magione, the only content here. Code must not be specific to Magione:
  what depends on a track goes in rules or a small per-track file.
- Real 3D models in place of AC's dated objects: trees and grass first, then guardrails.
- The existing chain (DLL, draw filter, shared memory, demo) keeps working after every milestone.

## Performance target
Confirmed by the user (D-040), for the RTX 4070 Super at 2560x1440 with 4x MSAA and default settings, in
both the chase and the cockpit view. Mean GPU time per frame:
- Dry day: at most 8.3 ms (120 fps).
- Wet, and wet night with all lamps: at most 11.1 ms (90 fps).

Measured by the user (D-022). Costly effects have quality settings, so weaker and non-NVIDIA cards can
run it.

## Non-goals
- Running in real AC. That is a later loop, see `docs/real-ac.md`.
- Ray tracing, mesh shaders, or anything else that needs a certain vendor or a recent GPU (D-017).
- Vendor upscalers and frame generation, HDR displays.
- VR. The user has not said if they play in VR. Do not build it, but do not block it either: no
  effect may be the only anti-aliasing and depend on earlier frames.
- New car models, more than one car, driver and crew animation, rain drops and spray.

## Definition of done
- Milestones 6-11 are done, and the user has merged each branch into `main`.
- `scripts/demo.sh` shows the new renderer through the DLL, under an unchanged UI.
- The views in `docs/rendering-plan.md` have before and after pictures that the user accepted.
- The user has run the benchmark on the RTX 4070 Super. It meets the target, or the user accepted
  the numbers.
- All checks in `working-model.md` pass, and tests skip cleanly without `assets/ac/` and without
  the downloaded CC0 assets.
