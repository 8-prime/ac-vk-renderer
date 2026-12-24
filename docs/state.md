# Shared memory: where car and camera are

The game's side writes one record per frame, before its first draw. The hook DLL reads it when it
draws. The code is in `crates/state`; the test app is the first writer (`--drive`).

- File mapping `Local\acvk-state`, 392 bytes, little-endian, 4-byte numbers without padding.
- World: AC's own, right-handed, metres, +y up. A car looks along +z, and +x is its left.
- A transform is 16 floats: x axis, 0, y axis, 0, z axis, 0, position, 1.

| Offset | Type         | Field                                                                |
| -----: | ------------ | -------------------------------------------------------------------- |
|      0 | u32          | version, now 1. 0 means that nothing was written yet.                |
|      4 | u32          | sequence. Odd while a write is going on.                             |
|      8 | u32          | the game's frame number, for logs only                               |
|     12 | u32          | reserved, 0                                                          |
|     16 | 3 floats     | camera position                                                      |
|     28 | 3 floats     | camera forward, any length                                           |
|     40 | 3 floats     | camera up                                                            |
|     52 | float        | vertical field of view in radians                                    |
|     56 | transform    | car body: the model space of the car's KN5                           |
|    120 | 4 transforms | wheels LF, RF, LR, RR in the world: centre, steering and camber, without rolling |
|    376 | 4 floats     | how far each wheel has rolled, radians, forwards positive            |

To write: add 1 to the sequence so that it is odd, write everything else, add 1 again. A reader
takes a record only if the sequence was even and did not change meanwhile. It ignores records of
another version or with numbers that are not finite, and goes on with the last good one.

Until the first good record, the DLL leaves the app's own scene alone.
