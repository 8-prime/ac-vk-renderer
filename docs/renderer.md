# How a frame is drawn

The code is in `crates/renderer`. The plan for the milestones to come is in
[rendering-plan.md](rendering-plan.md).

| Pass    | What it does                                                                          |
| ------- | ------------------------------------------------------------------------------------- |
| upload  | Copies the list of objects, their transforms and the frame's values to the GPU         |
| cull    | Chooses what the camera and each shadow cascade draw, and in which level of detail    |
| shadows | Draws four shadow maps                                                                |
| depth   | Draws depth and normals of what was visible in the last frame                         |
| pyramid | Makes the depth pyramid: the farthest depth of 2x2, 4x4, ... pixels                   |
| cull    | Tests all objects with the pyramid                                                    |
| depth   | Draws what the first round missed                                                     |
| scene   | Draws opaque surfaces, cut-outs, then blended ones, and averages the samples           |
| output  | Copies the 16-bit float picture to the 8-bit target                                   |

- **Storage** (`storage.rs`): all models share one buffer each for vertices, indices, meshes and
  materials, and one array of textures. Shaders reach the buffers through addresses in `Frame`.
- **Culling** (`culling.rs`, `cull.comp`, `scan.comp`, `emit.comp`): the draws keep the order of the
  objects. Without that, surfaces in the same place would flicker. `Statistics` has the counts.
- **Passes** (`passes.rs`): a pass says what it uses, and the barriers follow from that. All buffers
  count as one resource. Each pass is timed.
- **Shadows** (`cascades.rs`): four maps around spheres in the view, the first for 10 m, the last for
  everything. They move in whole texels. A point uses the finest map that has it.
- **Levels of detail** (`crates/content/src/lod.rs`): the simplest version that is off by less than half a
  pixel, or half a texel of a shadow map. Only opaque meshes get them.
- **Cut-outs** use alpha to coverage. The scene pass then draws where the depth is the same.
- Depth is reversed: 1 is near, 0 is infinitely far.

`Settings` has the number of samples, the size of the shadow maps and the error of levels of detail.

## lavapipe

Two faults of the software driver shape the code. Both are commented where they matter:

- Push constants must be set again after a pipeline without a fragment shader.
- Its anisotropic filter gives NaN where the uv is constant.

## Benchmark

`scripts/build-bench.sh` makes `out/bench/acvk-bench.exe` and a Linux program. They need AC's files, but
not AC running. `acvk-bench.exe --help` lists the options. It drives the Abarth 500 along AC's own line on
Magione, with a camera behind the car and one inside, and writes `acvk-bench.txt` and two pictures.

Only times from a real GPU count. Those of lavapipe say nothing about speed.
