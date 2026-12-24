# From AC's shaders to ours

`crates/content/src/models.rs` turns each KN5 material into one of three surfaces, which all share
one lighting model (`crates/renderer/shaders/scene.frag`). Only the names and constants in the KN5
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

## Light

    colour * (ksAmbient * ambient + ksDiffuse * sun * shadow + ksEmissive)
        + ksSpecular * gloss * sun * shadow * cos^ksSpecularEXP

- Colours are used as they are stored, without conversion to linear light, as the constants in the
  files look right that way. There is no tone mapping.
- `gloss` is the alpha of the base colour on opaque surfaces, except where paint uses it.
- `txNormal` is a tangent-space normal map with green pointing down in the texture. It is ignored
  for `*_damage*` shaders, where it holds the dents of a damaged car.
- One shadow map of 4096x4096 covers a box around a given centre.

## Left out

- Reflections: `fresnel*`, `txCube`. Chrome and glass look duller than in AC.
- `txMaps` (gloss and reflection), `sunSpecular`, detail normal maps, `txVariation` of the grass.
- Damage, dirt, tyre and brake disc blur, glow. The `RIM_BLUR_*` nodes are inactive in the files.
- Skinning. The two skinned meshes, the gear lever's boot, stay in their bind pose.
- Movement of flags, trees and grass.
- `depthMode`: blended surfaces never write depth, others always do.

## Known differences

- Meshes disappear at the distances in the KN5 file (`lod_in`, `lod_out`). From high above, parts
  of Magione's ground are missing beyond 300 to 500 m. AC's own rule was not checked.
- The order of the angles of `ROTATION` in `models.ini` is a guess. It is 0 for Magione.
