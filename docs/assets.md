# Assets of our own, and rules for tracks

## Downloaded assets

`scripts/setup-assets.sh` downloads these with pinned checksums into `~/.local/share/ac-vk/downloads/assets`, and
makes smaller textures of them in `~/.local/share/ac-vk/assets`. Nothing of it is in the repository. All are
CC0 1.0. The licence pages were read on 2026-12-26: <https://polyhaven.com/license> and
<https://docs.ambientcg.com/license/>.

| Asset | Used for | Author | Source |
| ----- | -------- | ------ | ------ |
| Bark Brown 02, colour and normals | bark of broadleaf trees | Rob Tuytel | <https://polyhaven.com/a/bark_brown_02> |
| Pine Bark, colour and normals | bark of spruces | Dimitrios Savva | <https://polyhaven.com/a/pine_bark> |
| LeafSet024, colour | leaves of broadleaf trees | Lennart Demes, ambientCG | <https://ambientcg.com/view?id=LeafSet024> |

All were downloaded on 2026-12-26 in the 1K size as PNG. SHA-256 of the files:

| File | SHA-256 |
| ---- | ------- |
| `bark_brown_02_diff_1k.png`   | `22144dbe0e9f1cfd44de3f3c8311c898fe672f087c1e81a18baab77476dc046f` |
| `bark_brown_02_nor_dx_1k.png` | `927eebec151c2316e8b6dbdb8f20afa8d28275d6beac2fcee02e8e031eb78a61` |
| `pine_bark_diff_1k.png`       | `8496fcea72b809f95d0091fb93da74ef5944033eec33ea0b58101a9bf755f042` |
| `pine_bark_nor_dx_1k.png`     | `2ebfb0253eb241dc3f5315f8c83ff1da140013131945710f144b581c00b90cb6` |
| `LeafSet024_1K-PNG.zip`       | `d5cc56cede89f9ed4f6c115b41cf04a724956a2de4190f7c54f5df36d757db74` |

The renderer looks for the textures in `$ACVK_ASSETS`, in `assets` beside the program, and then where the
script puts them. Without them, leaves and bark have plain colours, and all else is the same.

## Made by our own code

- **Trees** (`crates/content/src/plants/`): five kinds, named after their shape: `round`, `layered` and `slim`
  broadleaf trees, `poplar` and `spruce`. Trunk, branches, twigs and every leaf are geometry.
- **Grass**: tufts of blades. Their colour comes from the ground below them.
- **Masts with lamps** (`crates/content/src/lamps.rs`): beside the track, if its rules ask for them.
- **Guardrails** (`crates/content/src/rails.rs`): beams that overlap, bolts, spacers and posts.

`cargo run --release -p acvk-content --example plants` draws the trees alone.

## Rules for a track

A file in `crates/content/tracks/`, named after the track's directory, says what the track's pictures of trees
show and which meshes are guardrails. It is built into the program: add new ones to `TRACKS` in
`plants/cards.rs`. On a track without such a file, trees and rails stay as AC has them. Grass needs no
rules, as its shader, `ksGrass`, is only used for that.

    [TREES_0]                              ; TREES_1 and so on for more materials
    MATERIAL=Trees                         ; name of the material in the KN5 file
    FAR=1                                  ; only for forests at least 500 m from the track
    AREA_0=0.0, 0.0, 0.2, 0.5, slim        ; left, top, right, bottom in the texture, and the kind

    [RAILS_0]
    MATERIAL=guardrails
    NEAR=0, 100                            ; camera distances of the detailed meshes in the KN5 file
    FAR=97, 350                            ; and of the simple ones

    [MASTS_0]                              ; lamps on masts, only there while the track's lights are on
    SPACING=42                             ; metres from mast to mast along AC's line
    BESIDE=5, 16                           ; how far from the track's edge. The first free place counts.
    HEIGHT=12

Garages need no rules: there is a lamp below each roof close to a place in the pits (`AC_PIT_...`).

Only cards that cross on one axis are taken for a tree. Anything else of these materials stays.
