# From AC's shaders to ours

`crates/content/src/models.rs` turns each KN5 material into one of three surfaces, which all share
one physically based lighting model (`crates/renderer/shaders/scene.frag`). `materials.rs` next to it guesses
what a surface is made of. Only the names and constants in the KN5
files and what the textures look like were used, not AC's shader code.

## Surfaces

| Surface    | When                                              | Examples                            |
| ---------- | ------------------------------------------------- | ----------------------------------- |
| Blend      | blend mode 1                                      | `ksWindscreen`, `ksPerPixelAlpha`, glass with `ksPerPixelReflection` |
| Alpha test | the alpha test flag, or blend mode 2 (coverage)   | `ksPerPixelAT`, `ksTree`, `ksGrass` |
| Opaque     | all others                                        | `ksPerPixel`, `ksTyres`, `ksFlags`  |

`ksAlphaRef` is the limit of the alpha test. 0 is taken as 0.5.

## Colour

| Shaders                         | Base colour                                                       |
| ------------------------------- | ----------------------------------------------------------------- |
| all                             | `txDiffuse`                                                       |
| any with `useDetail` = 1        | times `txDetail` where the alpha of `txDiffuse` is 0: the car's paint |
| `ksMultilayer`, `_fresnel_nm`   | times four tiled textures, weighted by `txMask`, projected from above with `multR` to `multA` repetitions per metre, times `magicMult` |
| `ksMultilayer_objsp`            | the same, but tiled by the uv with the two-part values of `multR` to `multA` |

Without the layers, grass would be white: the diffuse map only tints them.

## Colour in linear light

Textures with colours are read as sRGB, and `txNormal`, `txMask`, `txMaps` and `txNormalDetail` as numbers.
AC's constants were tuned for light that is added up without that conversion, so they are only taken
relative to each other:

    colour = 0.7 * texture * (magicMult * (ksAmbient + ksDiffuse) / 0.8) ^ 2.2

Each track was made to look right in AC's light, by eye. So the asphalt of the Nordschleife would reflect 0.8 % of the light,
and that of Magione 5.5 %. Real asphalt has 5 to 15 %. Materials on the ground, whose layers are projected from above, are
therefore brightened if their textures would reflect less than 5 % on average (`lift` in `materials.rs`). Those that were
darker than others stay a bit darker. Bright texels count more in that average, as large pictures of terrain have black
parts that no mesh uses.

0.4 for both constants is what most materials have. 0.7 is there because textures are brighter than real
things: with it, Magione's asphalt reflects about 12 % of the light, as real asphalt does.

## What a surface is made of

AC's files do not say this. The shader decides first, then parts of the material's name in English and
Italian (`NAMES` in `materials.rs`), then the constants.

| Kind    | When                                                     | Look                                    |
| ------- | -------------------------------------------------------- | --------------------------------------- |
| Paint   | shaders with `_damage_dirt`                              | clear lacquer over the colour           |
| Glass   | `ksPerPixelReflection`, `ksBrokenGlass`, if blended      | mirrors fully, however clear it is      |
| Steel   | `guardrail`, `armco`                                     | rough metal, weathered                  |
| Metal   | `ksBrakeDisc`, `metallo`, `scarico`, `exhaust`, `disco`  | metal                                   |
| Alloy   | `cerchi`, `rim_`                                         | half metallic, thin lacquer             |
| Chrome, mirror | `cromat`, `chrome`, `specchi`, `mirror`           | smooth metal                            |
| Rubber  | `ksTyres`, `gomma`, `tyre`                               | rough, dark reflections                 |
| Marking | `whiteline`, `yellowline`, `graffiti`, `scritt`, and `line` if blended | paint on the road, see below |
| Concrete | `curb`, `kerb`, `concrete`, `karussell`                 | rough, hardly shines at flat angles     |
| Asphalt | `ksMultilayer_fresnel_nm`, `asphalt`                     | rough, shines at flat angles            |
| Ground  | other `ksMultilayer*`, and `_fresnel_nm` if it has the colour of grass or soil | matt              |
| Foliage | what is left of `ksTree`, `ksGrass`, cut-outs with `tree` or `grass`     | lit as leaves that point everywhere     |
| Cloth   | `ksFlags`, `tessuto`, `cintura`, `tappeto`               | matt, and flags let light through       |
| Other   | everything else                                          | plastic; metallic if `fresnelC` >= 0.15 |

- Roughness: `(2 / (ksSpecularEXP + 2)) ^ 0.25`, but at least 0.85 where neither `ksSpecular` nor
  `fresnelMaxLevel` show it. `sunSpecularEXP` gives that of the lacquer.
- `txMaps`: red and blue say how much is reflected, green is the gloss, and blue scales the lacquer. Without
  it, opaque surfaces have their gloss in the alpha of `txDiffuse`, except where paint uses it. Less
  gloss is rougher, as if it scaled the exponent.
- **Roads:** the gloss of asphalt is its texture's alpha times that of the layers, and only its differences are used: the
  mean is scaled to 0.5 (`Material::gloss`). The numbers of AC are so small on some tracks that all of the road would be as
  rough as can be, and against a low sun its grain vanished in one even glare. A roughness of about 0.8 at the mean gives the
  glare of usual worn asphalt, class R3 of the CIE: the ratio of light sent back at a flat angle and straight up is 1.1 there.
  Matt concrete is R1 (0.25), at a roughness of about 1.
- **Paint on roads:** AC's constants make graffiti and lines reflect only 14 to 50 % of the light. They are brightened so that
  the paint reflects about 55 %, and what was darker than others stays a bit darker (`lift_paint` in `materials.rs`).
- Strongly coloured parts of metal are taken to be painted, such as the orange ends of guardrails.
- `txNormal` is a tangent-space normal map with green pointing down in the texture. It is ignored
  for `*_damage*` shaders, where it holds the dents of a damaged car. `txNormalDetail` and `txDetailNM`
  add finer bumps.
- Shaders that end in `_UVMult` repeat `txNormal` `normalMult` times. Read once across the mesh, it gave the graffiti of the
  Nordschleife large blue patches.
- Trees, grass and guardrails are replaced by models where [assets.md](assets.md) says so.
- Shadows, sky and reflections are described in [renderer.md](renderer.md).

## Left out

- `txCube`, `fresnelEXP` and `isAdditive`: reflections follow from physics instead.
- `sunSpecular`, `txVariation` of the grass.
- Damage, dirt, tyre and brake disc blur. The rims of fast wheels (`RIM_BLUR_*`) are shown where the game's nodes are read,
  see [real-ac.md](real-ac.md), and so are parts that glow.
- Skinning. The two skinned meshes, the gear lever's boot, stay in their bind pose.
- Movement of flags.
- `depthMode`: blended surfaces never write depth, others always do.

## Known differences

- Meshes disappear at the distances in the KN5 file (`lod_in`, `lod_out`). From high above, parts
  of Magione's ground are missing beyond 300 to 500 m. AC's own rule was not checked.
- The order of the angles of `ROTATION` in `models.ini` is a guess. It is 0 for Magione.

## Lamps, mirrors and water

- A car's meshes whose names contain `LIGHT` and `FRONT`, `REAR`, `POSITION`, `BRAKE` or `DASH` shine when these lamps are on
  (`crates/content/src/lamps.rs`). AC has the real list in `data.acd`, which we do not read.
- Mirrors are the materials named `specchio` or `mirror`. Up to four of them per car get a picture of what is behind.
- How much water a surface soaks up is guessed from its kind. Cars soak up none, and there are no drops on them.
