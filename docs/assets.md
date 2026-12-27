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

- **Trees** (`crates/content/src/plants/`): ten kinds, named after their shape. Broadleaf trees are `round`, `layered`,
  `slim`, `tall` and `poplar`. Conifers are `spruce`, the narrower `fir`, `bare`, which has lost its lower branches,
  `pine` and `umbrella`. Trunk, branches, twigs and every leaf are geometry.
- **Undergrowth**: `bush`, `shrub` and `fern`, which are leaves without branches.
- **Grass**: tufts of blades. Their colour comes from the ground below them. Where a track has few tufts, more grow between them.
- **Masts with lamps** (`crates/content/src/lamps.rs`): beside the track, if its rules ask for them.
- **Guardrails** (`crates/content/src/rails.rs`): beams that overlap, bolts, spacers and posts.

`cargo run --release -p acvk-content --example plants` draws the trees alone.

## Which picture shows which plant

AC's plants are cards with pictures. `crates/content/tracks/pictures.ini` knows the pictures by a hash of the texture, and
says what is where in them. So it works for all tracks that use one of them, and for mods, whatever they call their
materials:

    [PICTURE_3]
    NAME=pines2.dds: Red Bull Ring         ; only for people
    HASH=2f0c415a5db97243                  ; of the texture, or of several that show the same
    AREA_0=0.0, 0.0, 0.5, 1.0, fir         ; left, top, right, bottom, and the kind, or `grass`
    AREA_1=0.5, 0.0, 0.75, 1.0, bare

Pieces whose middle is in none of the areas stay as they are. Known are the pictures of trees and bushes of the
Nordschleife, Nürburgring, Spa, Red Bull Ring, Highlands, Monza, Monza 1966, Mugello, Vallelunga, Barcelona, Brands Hatch,
Imola, both Silverstones, Laguna Seca, Zandvoort, Trento, Magione and the drag strip. Rows of trees far away, which have one
picture for many trees, are mostly not replaced.

To add one, `cargo run --release -p acvk-content --example kn5_info -- <file.kn5> --details` prints the hashes of textures.
Entries can be tried without a new build: files in `$ACVK_TRACKS`, or in `tracks` beside the directory of the assets
(`acvk/tracks` in the game), come before those that are built in. That is `pictures.ini`, or one for a track as below.

Materials with the shader `ksGrass` need no entry if they are grass. That is what the height of most of their cards
says, as some tracks also use it for bushes, hedges and forests.

Cards that cross or end on one vertical axis are one tree. Its trunk is where they stand on the ground, as some lean.

## Rules for a track

A file in `crates/content/tracks/`, named after the track's directory, says which meshes are guardrails, where lamps stand,
and, by the names of materials, what pictures of trees show. That comes before `pictures.ini`. It is built into the
program: add new ones to `TRACKS` in `plants/cards.rs`. Only Magione has one so far. Without it, rails stay as AC has them.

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

`cargo test -p acvk-content` has no test for new rules. Look at pictures of the track, and compare them with the game.
