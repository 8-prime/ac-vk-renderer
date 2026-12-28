# How a frame is drawn

The code is in `crates/renderer`. The plan for the milestones to come is in
[rendering-plan.md](rendering-plan.md).

| Pass        | What it does                                                                          |
| ----------- | ------------------------------------------------------------------------------------- |
| upload      | Copies the list of objects, their transforms and the frame's values to the GPU         |
| upload      | Also the lamps, if there are any                                                      |
| reflections | Only if there is something to do: the sky, and some sides of the captured cubes        |
| car reflections | One side of the cube around the car, without the car itself                       |
| mirrors     | The picture of one of the car's mirrors that are in view                             |
| lamps       | Finds which lamps reach which cell of the view                                        |
| cull        | Chooses what the camera and each shadow cascade draw, and in which level of detail    |
| shadows     | Draws three of the sun's four shadow maps, or four of lamps                           |
| depth       | Draws depth and normals of what was visible in the last frame                         |
| pyramid     | Makes the depth pyramid: the farthest depth of 2x2, 4x4, ... pixels                   |
| cull        | Tests all objects with the pyramid                                                    |
| depth       | Draws what the first round missed                                                     |
| occlusion   | Copies one sample of the depth image, then finds how much of its surroundings each point sees within 1.5 m, and what stands close before the sun |
| scene       | Draws opaque surfaces, cut-outs, the sky, then blended ones, as linear light           |
| glow        | Makes smaller and smaller blurred pictures, and mixes them again                      |
| water       | Only on a wet track: follows reflected rays through the depth image, and adds what they hit |
| temporal    | Only with `Settings::temporal`: blends the picture with the earlier ones               |
| output      | Applies exposure and tone curve to each sample, averages them, and encodes as sRGB     |

- **Frame** (`renderer.rs`, `view.rs`): `SceneView` has everything for one picture of the scene, and draws it
  as linear light. The camera has one, and the captured cubes share a small one.
- **Light** (`atmosphere.rs`, `light.glsl`): the place of the sun, the haze and the clouds give the colours of sun,
  sky, ambient light and haze, by one model of air. It runs on the CPU when the sun has moved by 0.1
  degrees, in a thread, as that takes tens of milliseconds. After a jump of the sun, the frame waits for it.
- **Exposure** follows from the place of the sun and the track's lamps around the camera, not from the picture. So it needs no earlier
  frame. A car's own lamps do not count: turning on the headlights changes nothing where they do not shine. There is a least light
  that the camera makes up for (`DARKEST`), and moonlight is below it, so that a night stays dark.
  In a wood, the light volume says how much of sky and sun reaches the road around the camera, and the picture gets up to 1.8 stops
  brighter (`Shade` in `crates/content/src/world.rs`). Without a volume, the light is that of an open field, and it stays as it is.
- **Tone** (`tone.glsl`): before the curve, `graded` brightens what is in the sun by 1.42 and what is in the shade by 1.2, and
  makes colours 18 % stronger, but not those that are strong already. That is taste, not physics: the light before it is what is compared with Blender.
- **Reflections** (`environment.rs`): cubes of 128 pixels at up to 63 places, about 40 m apart along AC's own
  line. A point blends the closest three. They show the track, not cars. One side is captured per
  frame, nearest first, so all of Magione takes 366 frames. Until then, surfaces reflect the sky.
- **The car's own reflections** (`live.rs`): a cube in the middle of the first instance that is not `fixed`, which is the
  focused car. It is captured while the car drives, `Settings::car_sides` sides per frame. The car is not in it, but its shadow is. The shader corrects for
  the way from the cube's middle, so that the road is in the right place. Stars are left out of all cubes: on such coarse
  pictures they would be large spots.
- **Mirrors** (`mirrors.rs`): each has a picture that is drawn from the mirrored eye, through the glass as a window. The glass in
  AC's files does not point to where a driver looks, so it is adjusted: from the last eye that was in the car, it shows
  what is behind. Those outside are slightly bent, like real ones. `Settings::mirrors` are redrawn per frame, oldest first.
  When the first car becomes another one or jumps, its mirrors and its cube start again.
  A mirror that is small on the screen uses only a corner of its picture (`Mirrors::part`), which also has fewer leaves.
- **Small views** (`SMALL_VIEW` in `environment.rs`), for cubes and mirrors, have two shadow maps that reach 200 m, and no
  shadows of lamps.
- **Wet road** (`make_wet` in `surface.glsl`): `SceneRenderer::set_wetness` from 0 to 1. Surfaces with a `porosity` get darker, then a film
  of water covers them, and from 0.5 on there are puddles in low places. These are invented by a noise, as the files have no
  dents. Below roofs it stays dry, which the light volume knows. The film has the reflections of the cubes. `reflections.comp`
  then replaces them where the picture itself shows what is mirrored, sky included. Where the road is rough, it follows
  rays for one of 2x2 pixels, and `add_reflections.frag` spreads them. Smooth puddles have a ray for each pixel.
- **Lamps** (`lamps.rs`, `lamps.comp`): up to 256, in 16 x 9 x 24 cells with a bit for each lamp. At night the sun's four shadow maps
  belong to the closest lamps, those of the car first, of which each uses 2048 x 2048 texels. Others shine through things, but not below roofs or into the car.
- **Night** (`atmosphere.rs`): below the horizon, the sun is replaced by a full moon on the other side, ten times as bright as in
  truth. All light is then multiplied by up to 1024 (`SkyLight::boost`), as 16-bit colours have no room for such small numbers.
- **Glow**: 4 % of the light (`Settings::glow`) spreads around bright things.
- **Light volume** (`volume.rs`, baked by `crates/content/src/bake/`): bricks of 8 x 4 x 8 m fill the space up to
  80 m from AC's line. Each column of them has no gaps, so columns are all that is looked up. Points every 2 x 1 x 2 m know how much of the sky they see. Those every 4 x 2 x 4 m know what
  64 rays hit: the sky, or a patch of the track, which knows its colour and from which directions the sun
  reaches it. When the sun moves, the CPU lights the patches and then the points, twice, so that light bounces twice.
  Outside of the bricks everything is on an open field, and the last metres fade into that.
- **Reflections and the volume**: a captured cube is darkened by how much less light arrives at the surface than
  at the cube's place. So things under a roof do not mirror a bright sky.
- **Cars** have a shade for each vertex, baked by the same rays. Wheels do not know the body, as they turn. Moving
  things take light from the ground around them as if they were boxes (`past_blockers` in `scene.frag`). Blended marks on
  the road need this too, or they glow in the car's shade.
- **Cache**: baking Magione takes about 40 s here, and loading it from the file half a second. The files (50 MB for Magione)
  are in `$ACVK_CACHE`, `%LOCALAPPDATA%\ac-vk` or `~/.cache/ac-vk`. They are made again when the models change.
  Raise `VERSION` in `bake/mod.rs` when the code changes the result.
- **Occlusion** darkens the light from the sky and reflections, never the sun. `Settings::occlusion` has the quality.
- **Storage** (`storage.rs`): all models share one buffer each for vertices, indices, meshes and
  materials, and one array of textures. Shaders reach the buffers through addresses in `Frame`.
- **Loading while drawing** (`upload.rs`): `SceneRenderer::uploader` gives a handle for another thread. It copies in
  parts of at most 16 MB, so that frames get their turn on the queue in between. Buffers that have grown stay
  until no frame uses them, and nothing waits for the GPU to be idle.
- **Several cars** (`crates/content/src/cars.rs`): cars with the same model share its geometry, and skins share all textures
  that they do not replace. Each instance says which of its kinds of lamps are lit (`Lenses`). AC's own LODs A to D
  take turns by the size on the screen (`REACHES`), and each of them has the detail levels that we make of every mesh.
- **Culling** (`culling.rs`, `cull.comp`, `scan.comp`, `emit.comp`): the draws keep the order of the
  objects. Without that, surfaces in the same place would flicker. `Statistics` has the counts.
- **Passes** (`passes.rs`): a pass says what it uses, and the barriers follow from that. All buffers
  count as one resource. Each pass is timed.
- **Shadows** (`cascades.rs`): four maps around spheres in the view, the first for 10 m, the last for
  everything. They move in whole texels. Of the two farthest, one is drawn in each frame, unless camera or sun have jumped. A point uses the finest map that has it. Edges get softer with the distance
  to what throws the shadow, as the sun is a disc. Close to things, where the maps are too coarse, the pass
  for occlusion follows the way to the sun through the depth image.
- **Levels of detail** (`crates/content/src/lod.rs`): the simplest version that is off by less than half a
  pixel, or half a texel of a shadow map. Only opaque meshes get them.
- **Plants** (`foliage.glsl`, `foliage.vert`): a leaf or blade of grass has no vertices of its own. The shader
  makes them from a list of leaves, or of seeds for tufts and distant trees. The lists are in random order
  with inner leaves last, so far away only the first part is drawn, and each leaf is larger. A leaf shrinks
  to nothing before it is left out, so nothing pops. `Settings::leaf_size` is the size in pixels from which
  all are drawn, `Settings::grass_reach` the distance at which grass ends. Leaves let sunlight through.
- **Plants are cheaper to shade** than other things (`PLANT` in `surface.glsl`), as most of the scene pass's time went into
  their many small triangles: fewer looks into the shadow maps, and in place of the cubes, the light that arrives from that
  direction. They are too rough to tell. With cubes, leaves were greyish at night.
- **Plants far away are pictures of themselves** (`impostor.glsl`, `Impostor` in `scene.rs`): when a track loads, each kind of tree
  and bush is drawn on the CPU from 36 sides (`crates/content/src/plants/impostor.rs`), without light. Three textures have its colour
  and how much it covers; normals, depth and how deep inside the crown a point is; and how much of the sun reaches each point from four
  directions. The last one matters the most: two thirds of the leaves that one sees are in the shade of others. So
  they are lit like all else, and throw shadows. They are kept in files beside the baked light, about 560 MB for the Nordschleife.
  Trees have 512 texels to each side. Each texel has the normal of one leaf: the mean of many would face the eye, like none of them.
- **From leaves to pictures**: it depends on the height of the plant in the picture. Below `Settings::plant_size` (900 pixels) the
  picture appears, its dense parts first, and below 740 the leaves vanish one by one. Both show the same tree, turned the same way.
  Mirrors and reflections change over much closer. A picture hides a part of its own plant from the sun, so in the shadow maps it has
  the plant's depth, not that of a flat card. Shadows end 2 km away, as maps that reach further are too coarse for near trees.
- **Rear lamps** are always red (`RED` in `scene.glsl`), with the brightness of the picture on their glass. On many cars it is white, as the
  game's own lamp has the colour.
- **Forests** (`Forest` in `crates/content/src/world.rs`): all plants are always there as pictures. Models of trees are only drawn up to
  235 m from the camera, which is where the last leaves vanish. The Nordschleife has 30,000 trees and 52,000 bushes.
- **Colours of plants** (`natural` in `scene.glsl`): AC multiplies several green pictures, which leaves almost no blue. The weakest of red,
  green and blue is at least 30 % of the strongest on ground and plants. Before, grass glowed like neon in headlights.
- **How large the light volume may be** depends on the graphics card (`LightVolume::most_bricks`): the sides of its 3D textures,
  its largest buffer, and a sixteenth of its memory. All cards may have 132,651 bricks. The Nordschleife has 225,532, which
  takes textures of 305 texels and 260 MB, so a card with 4 GB is enough. If a track needs more than the card may have, the volume
  ends 60 m or 45 m from the line. If that is still too much, there is none, and everything is lit as on an open field.
  Never more than 300,000 bricks, as they take a gigabyte of the computer's memory.
- **Baking a forest**: each kind of tree is kept once, and rays visit the places where it stands (`Solid` in `bake/solid.rs`).
  With a copy of each tree, the Nordschleife took 12 GB of memory, and now 4 GB while it loads. It takes about three minutes,
  once, and a file of 640 MB.
- **Grass** is not lit like a flat field, as its blades shade each other: `light_on_grass` in `scene.frag` is a formula for
  fields of leaves, with its scale taken from path traced pictures.
- **Temporal anti-aliasing** (`temporal.glsl`) is off by default. The camera is shifted within a pixel in each frame, and the
  depth pass also writes how things move, with wind and wheels. `ACVK_TEMPORAL=1` turns it on in the DLL.
- **Wind** (`SceneRenderer::set_wind`) bends whole trees, then branches, then leaves. `Sway` says how much.
- **Cut-outs** use alpha to coverage. The scene pass then draws where the depth is the same.
- Depth is reversed: 1 is near, 0 is infinitely far.

`Settings` has the number of samples, the size of the shadow maps, the error of levels of detail, the quality of
occlusion, the detail of plants, mirrors, reflections on water, glow, temporal anti-aliasing, and how many sides of cubes are captured per frame.

## Tests of plants

`crates/renderer/tests/foliage.rs` checks that far plants cover the same area with fewer leaves, that small steps
of the camera change little, that pictures take over without a sudden change, and that wind moves the tips but not the feet.
`crates/content/src/plants/impostor.rs` checks the pictures themselves.
`cargo run --release -p acvk-content --example stills` draws many views of a track in one go, with the exposure of the game. To compare
pictures of plants with real leaves, give it a small and a large `--plant-size`.
`crates/content/src/models.rs` checks the trees and rails of Magione.

## Tests of light

`crates/renderer/tests/light.rs` checks what must be true, without references: white things vanish in even
light, whatever they are made of; a grey card reflects its share; occlusion does not touch the sun;
captured reflections are on the right side; far things take the colour of the sky.

## Tests of shade and flicker

`crates/renderer/tests/water.rs` and `lamps.rs` check wet roads, lamps, their shadows and the night.
`crates/renderer/tests/shade.rs` checks the width of soft shadows, contact shadows, and that baked light follows the
sun. `crates/renderer/tests/temporal.rs` checks that thin things do not flicker and moving ones leave no trail.
`cargo run --release -p acvk-content --example shimmer` measures how much leaves, a fence, wires and grass of Magione
flicker, compared with 64 samples per pixel.

## Comparing with a path tracer

`scripts/setup-blender.sh` gets Blender, and `scripts/truth.sh <directory> <options of the render example>` renders the same view
with ours and with Cycles, and puts both side by side. The `export` example writes the scene: meshes, leaves, grass,
materials, and our sun and sky. `scripts/reference.py` turns them into a Blender scene. `truth.exr` has diffuse and glossy
light apart, which shows what part is wrong. Good to know:

- `DEVICE=GPU` renders on the graphics card, which is much faster. It crashed on one view of Magione, where the processor is needed.
- It does not test the sky, the haze and the tone curve, which are ours in both.
- Glass and dust on the inside of windows are not the same: ours have one side only.
- Our shading of far leaves is made to look like many leaves, theirs is what single large leaves give.
- The scene needs 1.5 GB on disk and 10 GB of memory while it runs. It is made from AC's files, so keep all of it in `out/`.

## Known gaps

- The light volume is coarse: light may leak by a metre or two through thin walls.
- With 4x MSAA alone, wires thinner than a pixel have gaps.
- A reflection is seen from the closest places, not from the surface, so near things are out of place in it.
- In the shade of a car with a high sun, the road is still brighter than in a path tracer (6 % and 2 % of the lit road).
- Under a high sun, grass seen against the light is up to 1.6 times too bright on the screen.
- Far trees sway as a whole, and their leaves do not flutter.
- From high above, as in a helicopter, crowns are only right up to 62 degrees.
- Clouds are a flat layer: they throw no moving shadows on the ground, but dim the sun for all of the track.
- By day and at dusk, lamps throw no shadows. At night, only four do.
- Lamps give no bounced light but a small constant part.
- What the water mirrors is seen through glass in front of it as if the glass was not there.
- The car does not mirror itself, as in the side of a door mirror.

## lavapipe

Two faults of the software driver shape the code. Both are commented where they matter:

- Push constants must be set again after a pipeline without a fragment shader.
- Its anisotropic filter gives NaN where the uv is constant.

## Benchmark

`scripts/build-bench.sh` makes `out/bench/acvk-bench.exe` and a Linux program. They need AC's files and the
`assets` directory beside them, but
not AC running. `acvk-bench.exe --help` lists the options, also for
other tracks and their layouts. It drives the Abarth 500 along AC's own line on
Magione, with a camera behind the car and one inside, and writes `acvk-bench.txt` and two pictures. Reflections are
captured before, and their time is reported apart. `--runs normal,wet,night` measures what the target is about; without it,
some other settings are measured too. `--cars 24 --car a,b,c` puts more cars around the first one. `--pictures 240 --night yes --wet 1` saves such frames.

`--work yes` counts how often vertex, fragment and compute shaders run in each pass. That is about the same on all devices,
so it shows on lavapipe where the work is, though not how long it takes. A resolve counts as fragments there.
`SceneRenderer::work_of` has the numbers.

Only times from a real GPU count. Those of lavapipe say nothing about speed.

`scripts/release.sh --publish` puts the Windows programs, the hook DLL and the `assets` directory on GitHub as a prerelease,
`acvk-windows-x64.zip`. GitHub's "latest release" leaves prereleases out, so tools have to list the releases.
