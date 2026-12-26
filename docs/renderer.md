# How a frame is drawn

The code is in `crates/renderer`. The plan for the milestones to come is in
[rendering-plan.md](rendering-plan.md).

| Pass        | What it does                                                                          |
| ----------- | ------------------------------------------------------------------------------------- |
| upload      | Copies the list of objects, their transforms and the frame's values to the GPU         |
| reflections | Only if there is something to do: the sky, and some sides of the captured cubes        |
| cull        | Chooses what the camera and each shadow cascade draw, and in which level of detail    |
| shadows     | Draws four shadow maps                                                                |
| depth       | Draws depth and normals of what was visible in the last frame                         |
| pyramid     | Makes the depth pyramid: the farthest depth of 2x2, 4x4, ... pixels                   |
| cull        | Tests all objects with the pyramid                                                    |
| depth       | Draws what the first round missed                                                     |
| occlusion   | Finds how much of its surroundings each point sees within 1.5 m, and smooths that      |
| scene       | Draws opaque surfaces, cut-outs, the sky, then blended ones, as linear light           |
| output      | Applies exposure and tone curve to each sample, averages them, and encodes as sRGB     |

- **Frame** (`renderer.rs`, `view.rs`): `SceneView` has everything for one picture of the scene, and draws it
  as linear light. The camera has one, and the captured cubes share a small one.
- **Light** (`atmosphere.rs`, `light.glsl`): the place of the sun and the amount of haze give the colours of sun,
  sky, ambient light and haze, by one model of air. It runs on the CPU when the sun has moved by 0.1
  degrees, which takes tens of milliseconds. A moving sun would need that in a thread.
- **Exposure** follows from the place of the sun, not from the picture. So it needs no earlier frame.
- **Reflections** (`environment.rs`): cubes of 128 pixels at up to 63 places, about 40 m apart along AC's own
  line. A point blends the closest three. They show the track, not cars. One side is captured per
  frame, nearest first, so all of Magione takes 366 frames. Until then, surfaces reflect the sky.
- **Occlusion** darkens the light from the sky and reflections, never the sun. `Settings::occlusion` has the quality.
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
- **Plants** (`foliage.glsl`, `foliage.vert`): a leaf or blade of grass has no vertices of its own. The shader
  makes them from a list of leaves, or of seeds for tufts and distant trees. The lists are in random order
  with inner leaves last, so far away only the first part is drawn, and each leaf is larger. A leaf shrinks
  to nothing before it is left out, so nothing pops. `Settings::leaf_size` is the size in pixels from which
  all are drawn, `Settings::grass_reach` the distance at which grass ends. Leaves let sunlight through.
- **Wind** (`SceneRenderer::set_wind`) bends whole trees, then branches, then leaves. `Sway` says how much.
- **Cut-outs** use alpha to coverage. The scene pass then draws where the depth is the same.
- Depth is reversed: 1 is near, 0 is infinitely far.

`Settings` has the number of samples, the size of the shadow maps, the error of levels of detail, the quality of
occlusion, the detail of plants, and how many sides of cubes are captured per frame.

## Tests of plants

`crates/renderer/tests/foliage.rs` checks that far plants cover the same area with fewer leaves, that small steps
of the camera change little, and that wind moves the tips but not the feet.
`crates/content/src/models.rs` checks the trees and rails of Magione.

## Tests of light

`crates/renderer/tests/light.rs` checks what must be true, without references: white things vanish in even
light, whatever they are made of; a grey card reflects its share; occlusion does not touch the sun;
captured reflections are on the right side; far things take the colour of the sky.

## Known gaps

- Nothing blocks the sky beyond 1.5 m, so shade under stands, trees and in the car is too bright. M9 bakes this.
- A reflection is seen from the closest places, not from the surface, so near things are out of place in it.
- The sky has no clouds, and there is no bloom around bright spots.

## lavapipe

Two faults of the software driver shape the code. Both are commented where they matter:

- Push constants must be set again after a pipeline without a fragment shader.
- Its anisotropic filter gives NaN where the uv is constant.

## Benchmark

`scripts/build-bench.sh` makes `out/bench/acvk-bench.exe` and a Linux program. They need AC's files and the
`assets` directory beside them, but
not AC running. `acvk-bench.exe --help` lists the options. It drives the Abarth 500 along AC's own line on
Magione, with a camera behind the car and one inside, and writes `acvk-bench.txt` and two pictures. Reflections are
captured before, and their time is reported apart.

Only times from a real GPU count. Those of lavapipe say nothing about speed.
