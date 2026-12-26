# Rendering plan

Background for milestones 6 to 10. Decisions are in `.t3loop/decisions.md` (D-017 to D-022).
Milestones 6 to 10 are built, see [renderer.md](renderer.md). "Measured" means with the throwaway prototype on lavapipe and the CPU.

## Frame

1. Compute: update instances, wind and levels of detail; cull for every view.
2. Shadow cascades.
3. Depth and normal pre-pass, 4x MSAA.
4. From the pre-pass: depth pyramid, ambient occlusion, contact shadows, light clusters.
5. Forward pass, 4x MSAA, 16-bit float: sun with cascades, clustered lights, ambient light from sky and
   probes times sky visibility and occlusion, cubemap reflections. Then sky, then blended surfaces.
6. Resolve, screen-space reflections on wet road, haze, optional temporal anti-aliasing.
7. Exposure, bloom, tone mapping, 8-bit output for D3D11.

Mirrors and live cubemaps run steps 1, 2 and 5 at lower detail.

## What other games do

Second-hand, as no studio published a full description.

- ACC: Unreal Engine 4, deferred, screen-space reflections on a wet track. Reportedly no precomputed
  light, because of the full day cycle.
- Forza Horizon 5: Forward+ with MSAA, a grid of baked light probes, cubemaps, planar reflections,
  screen-space reflections on wet roads and water, mirrors as extra views. Source: PC Games Hardware.
- Forza Horizon 6: the same class of techniques on consoles, with ray-traced self-reflections on cars.
  Ray-traced global illumination and reflections are options on PC. Not confirmed: Forward+.
- Red Dead Redemption 2: deferred, four cascades, baked large-scale occlusion plus SSAO, live
  cubemaps, temporal anti-aliasing. Source: <https://imgeself.github.io/posts/2020-06-19-graphics-study-rdr2>.
- GTA 6: reportedly ray-traced global illumination and reflections at 30 fps. Not a model for us.

## Findings about Magione

- Making every mesh cast sun shadows changes only 1.7 to 2.7 % of the pixels. The flat look comes from
  missing occlusion of the sky, not from missing sun shadows.
- Ideal occlusion within 1.5 m, the best that a screen-space effect can do, covers 54 to 59 % of the
  missing sky occlusion. The rest needs baked sky visibility.
- Linear light, a realistic balance of sun and sky, and tone mapping changed the pictures most. Haze adds
  much depth.
- Trackside trees use `ksTree`: three cards on one vertical axis, 48 triangles, and one atlas. The
  prototype matched 4,990 of 5,052 cards and found 842 trees. Species follow from the atlas region:
  two broadleaf kinds, a poplar and a spruce.
- Distant hill forests use the material `Trees_ext`: 72,000 triangles of cards, 0.5 to 3.5 km away.
- Prototype trees: 260,000 triangles near, 55,000 from 90 m, 12,000 from 260 m, spruces about three times
  that. This counts both sides of each leaf. About 20 million triangles per view before culling.
- Guardrails are real profiles, 12 near meshes to 100 m and 12 far ones from 97 to 350 m. Bolts are
  painted on. They have a normal map, `txMaps` and a metal detail texture, which M5 mostly ignores.

## CC0 asset candidates

What is used is in [assets.md](assets.md). Trees are generated: the scans have millions of triangles, and none is a
species that fits.

Seen in December 2026. Check the licence page again at download (D-021).

- Poly Haven, <https://polyhaven.com/license>, all CC0. IDs with triangle counts:
  - Conifers: `fir_tree_01` (7.9 M), `pine_tree_01` (17.4 M), `fir_sapling_medium` (2.3 M)
  - Possible broadleaf: `tree_small_02` (4.7 M), `island_tree_01` to `03` (1.8 to 4.8 M),
    `jacaranda_tree` (0.3 M). Not looked at yet; the species may not suit Italy.
  - Undergrowth: `shrub_01` to `04`, `grass_medium_01`, `grass_medium_02`, `grass_bermuda_01`
  - Trackside: `modular_chainlink_fence`, `concrete_road_barrier`, `old_tyre`. No guardrail exists.
  - Textures: `asphalt_track`, `asphalt_pit_lane`, `bark_platanus`, `jolcham_oak_bark_01`, `bark_willow`
- ambientCG, <https://docs.ambientcg.com/license/>, all CC0: `LeafSet` atlases for generated leaves.
- "PRO Forest Bundle" from the film Alter 49: 17 trees at 100,000 and 600,000 polygons. A 2019 article says
  CC0; its download page did not show a licence. Do not use it before that is confirmed.

There is no confirmed CC0 oak, poplar or similar tree. Expect to generate broadleaf trees from CC0 bark and
leaf textures. Guardrails must be modelled by us; they are simple shapes.

## Views to compare

`scripts/views.sh <directory>` draws them all with the `render` example. The car, where given, stands at `--at` with `--heading`.

| Name     | Eye               | Target          | Fov | Sun             | Shows |
| -------- | ----------------- | --------------- | --- | --------------- | ----- |
| trackside | 45,8,60          | 100,10,75       | 45  | -0.3,0.6,0.7    | trees, hills |
| paddock  | 57,14,62          | 50,4,120        | 50  | 0.6,0.5,0.3     | track from above |
| car      | -26.2,6.5,-32.8   | -20,5.6,-28     | 45  | 0.5,0.55,-0.3   | car at -20,5,-28, heading 60 |
| wall     | 76,8,40           | 91,11,48        | 55  | -0.7,0.6,-0.3   | trees over the wall |
| rail     | 87.9,6.1,76.4     | 91.1,5.45,82.8  | 45  | -0.5,0.5,-0.3   | guardrail along the wall |
| evening-car | -18.5,6.3,-23.6 | -19.6,5.6,-27 | 45  | 0.3,0.09,0.5    | the same place, skin black_red |
| evening-trackside | 45,8,60 | 100,10,75       | 45  | 0.8,0.13,0.6    | trees against a low sun |
| inside   | -20.1,6.15,-28.35 | -19,5.9,-27.35  | 70  | -0.3,0.5,0.6    | driver's view, car as above |
| rail-end | 118,6.1,208.5     | 122.5,5.45,214.1 | 45 | -0.3,0.5,0.6    | end of a guardrail, grass |
| stand    | 138,7,238         | 153,6.5,262     | 60  | -0.3,0.5,0.6    | shade under a grandstand, fence |
| garage   | -24,6.2,-3        | -28,5.5,1.5     | 50  | -0.3,0.5,0.6    | car under the roof of the pits |
| wet      | -18.5,6.3,-23.6   | -19.6,5.6,-27   | 45  | 0.3,0.09,0.5    | puddles, `--wet 1`, skin black_red |
| mirrors  | -20.05,6.12,-28.41 | -19.74,6.2,-27.85 | 70 | -0.3,0.5,0.6 | the car's mirrors |
| night    | -26.2,6.5,-32.8   | -20,5.6,-28     | 45  | 0.3,-0.4,0.5    | all lamps |
| night-wet | -18.5,6.3,-23.6  | -19.6,5.6,-27   | 45  | 0.3,-0.4,0.5    | car and track lamps, `--wet 1` |
| headlights | -20.05,6.2,-28.41 | -13,5.8,-24.4 | 62  | 0.3,-0.4,0.5    | driver's view, only the car's lamps |

Pictures made with the prototype are in `out/flatness/`: `a` to `c` for the first three views,
`trees3d*` and `guardrail-*`. Their light was traced on the CPU, so they show a direction, not a result.
