# The state: where the cars and the camera are

Each frame, before its first draw, the renderer needs one record of the game's state. The code is in
`crates/state`. Two kinds of sources can give it:

- another part of the game writes it to shared memory, as described here. The CSP Lua app
  `crates/hook/lua/AcvkState` does, and the test app (`--drive`).
- a source inside the DLL makes an `acvk_state::State` directly. It implements `Source` in
  `crates/hook/src/source.rs`, the one place that knows where states come from. Without CSP, it is made from the game's
  own memory (`crates/hook/src/engine.rs`), or from its draws (`crates/hook/src/watcher.rs`), see [real-ac.md](real-ac.md).
  Only such a state can have poses: where all parts of a car are, down to the needles.

Nothing in the record is particular to CSP. What a source may not know is marked as optional.

- File mapping `Local\acvk-state`, 76372 bytes, little-endian, 4-byte numbers without padding.
- World: AC's own, right-handed, metres, +y up. A car looks along +z, and +x is its left.
- A transform is 16 floats: x axis, 0, y axis, 0, z axis, 0, position, 1.
- A name is UTF-8 with a zero after it, in 128 bytes. What comes after the zero does not matter.

| Offset | Type         | Field                                                                |
| -----: | ------------ | -------------------------------------------------------------------- |
|      0 | u32          | version, now 3. 0 means that nothing was written yet.                |
|      4 | u32          | sequence. Odd while a write is going on.                             |
|      8 | u32          | the game's frame number, for logs only. Optional: 0.                 |
|     12 | float        | seconds of the game's time, which moves the plants. Optional: 0.     |
|     16 | 3 floats     | camera position                                                      |
|     28 | 3 floats     | camera forward, any length                                           |
|     40 | 3 floats     | camera up                                                            |
|     52 | float        | vertical field of view in radians                                    |
|     56 | u32          | the place of the focused car in the list. Optional: any number beyond the list. |
|     60 | u32          | how many places the list of cars has, up to 128                      |
|     64 | 3 floats     | towards the sun, any length. Below the horizon it is night. Optional: all zeros give a sun of our choice. |
|     76 | float        | how wet the track is, from 0 to 1. At 0.5 it is damp, above that there are puddles. Optional: 0. |
|     80 | u32          | lamps that are on: 1 those of the track. Optional: 0.                |
|     84 | 128 cars     | 596 bytes each                                                       |

A car, with offsets from its start:

| Offset | Type         | Field                                                                |
| -----: | ------------ | -------------------------------------------------------------------- |
|      0 | u32          | flags: 1 it is on the track, 2 headlights and tail lights are on, 4 brake lights are on. The lights are optional. |
|      4 | transform    | body: the model space of the car's KN5                               |
|     68 | 4 transforms | wheels LF, RF, LR, RR in the world: centre, steering and camber, without rolling. Optional: a wheel of zeros is where the model has it. |
|    324 | 4 floats     | how far each wheel has rolled, radians, forwards positive. Optional: 0. |
|    340 | name         | the car: its directory in `content/cars`                             |
|    468 | name         | its skin: a directory in the car's `skins`. Optional: empty for the textures in the model. |

- **Places.** A car keeps its place in the list while it is in the session. If it leaves or sits disconnected,
  its flag 1 goes away, and nothing else of it is read. Another car may take the place later.
- **The focused car** is the one that the camera belongs to: its mirrors and reflections are the good ones. It may
  be any car, change at any time and be absent. Then the car closest to the camera takes its part.
- **To write:** add 1 to the sequence so that it is odd, write everything else, add 1 again. A reader
  takes a record only if the sequence was even and did not change meanwhile. It ignores records of
  another version or with a camera, sun or wetness that is not finite, and goes on with the last good one. A single
  car with such numbers is left out.

Until the first good record, the DLL leaves the app's own scene alone.
