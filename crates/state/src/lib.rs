//! Shared memory through which the game tells the renderer where things are.
//!
//! A named file mapping holds one [`State`]. The game's side writes it once per frame, before the
//! first draw. The layout has only 4-byte numbers in a fixed order, so that a CSP script could
//! fill it with `ac.writeMemoryMappedFile`. `docs/state.md` describes it.

use std::sync::atomic::{AtomicU32, Ordering, fence};

#[cfg(windows)]
mod mapping;
#[cfg(windows)]
pub use mapping::{Reader, Writer};

/// The name of the file mapping.
pub const NAME: &str = "Local\\acvk-state";
pub const VERSION: u32 = 2;

// The bits of `State::lights`.
pub const HEADLIGHTS: u32 = 1;
pub const BRAKE_LIGHTS: u32 = 2;
/// Lamps beside the track and in the garages.
pub const TRACK_LIGHTS: u32 = 4;

/// Transforms are 16 numbers: the x, y and z axes and the position, each followed by 0, 0, 0
/// and 1. The world is AC's: right-handed, in metres, with +y up.
pub type Transform = [f32; 16];

pub const IDENTITY: Transform = [
    1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1.,
];

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct State {
    /// [`VERSION`]. The memory is all zeros until the first write.
    pub version: u32,
    /// Odd while the rest is being written. Set by `store`.
    pub sequence: u32,
    /// The game's own frame number, for logs and tests.
    pub frame: u32,
    /// Seconds since any moment, for the wind. It must stop when the game does.
    pub time: f32,
    pub camera: Camera,
    pub car: Car,
    /// Towards the sun, of any length. All zeros for a sun of our choice. Below the horizon, it is night.
    pub sun: [f32; 3],
    /// From 0, a dry track, to 1, with puddles.
    pub wetness: f32,
    /// Which lamps are on: `HEADLIGHTS` and so on.
    pub lights: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Camera {
    pub eye: [f32; 3],
    pub forward: [f32; 3],
    pub up: [f32; 3],
    /// Vertical, in radians.
    pub fov: f32,
}

/// A car looks along its +z axis, and +x is its left.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Car {
    /// The car's model space in the world.
    pub body: Transform,
    /// Left front, right front, left rear, right rear. In the world, at the centre of the wheel,
    /// with steering and suspension but without rolling.
    pub wheels: [Transform; 4],
    /// How far each wheel has rolled, in radians. Forwards is positive.
    pub rolled: [f32; 4],
}

const WORDS: usize = size_of::<State>() / 4;

/// Writes a state. `words` must have only one writer.
///
/// # Panics
/// If `words` is too short.
pub fn store(words: &[AtomicU32], state: &State) {
    // `State` has only 4-byte fields that allow any bits.
    let values: [u32; WORDS] = unsafe { std::mem::transmute(*state) };
    let sequence = words[1].load(Ordering::Relaxed).wrapping_add(1) | 1;
    words[1].store(sequence, Ordering::Relaxed);
    fence(Ordering::Release);
    words[0].store(values[0], Ordering::Relaxed);
    for i in 2..WORDS {
        words[i].store(values[i], Ordering::Relaxed);
    }
    words[1].store(sequence.wrapping_add(1), Ordering::Release);
}

/// Reads a state. `None` if there is none yet, if it is from another version or has numbers that
/// are not finite, or if it changes all the time.
///
/// # Panics
/// If `words` is too short.
pub fn load(words: &[AtomicU32]) -> Option<State> {
    for _ in 0..1000 {
        let before = words[1].load(Ordering::Acquire);
        let mut values = [0; WORDS];
        for (value, word) in values.iter_mut().zip(words) {
            *value = word.load(Ordering::Relaxed);
        }
        fence(Ordering::Acquire);
        if before.is_multiple_of(2) && words[1].load(Ordering::Relaxed) == before {
            let finite = values[3..].iter().all(|v| f32::from_bits(*v).is_finite());
            // `State` has only 4-byte fields that allow any bits.
            let state: State = unsafe { std::mem::transmute(values) };
            return (state.version == VERSION && finite).then_some(state);
        }
        std::hint::spin_loop();
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state(value: f32) -> State {
        State {
            version: VERSION,
            sequence: 0,
            frame: value as u32,
            time: value,
            camera: Camera {
                eye: [value; 3],
                forward: [value; 3],
                up: [value; 3],
                fov: value,
            },
            car: Car {
                body: [value; 16],
                wheels: [[value; 16]; 4],
                rolled: [value; 4],
            },
            sun: [value; 3],
            wetness: value,
            lights: value as u32,
        }
    }

    fn memory() -> Vec<AtomicU32> {
        (0..WORDS).map(|_| AtomicU32::new(0)).collect()
    }

    #[test]
    fn layout_is_as_documented() {
        assert_eq!(size_of::<State>(), 412);
        assert_eq!(std::mem::offset_of!(State, sun), 392);
        assert_eq!(std::mem::offset_of!(State, wetness), 404);
        assert_eq!(std::mem::offset_of!(State, lights), 408);
        assert_eq!(std::mem::offset_of!(State, camera), 16);
        assert_eq!(std::mem::offset_of!(State, car), 56);
        let car = std::mem::offset_of!(State, car);
        assert_eq!(car + std::mem::offset_of!(Car, wheels), 120);
        assert_eq!(car + std::mem::offset_of!(Car, rolled), 376);
    }

    #[test]
    fn only_valid_states_are_read() {
        let memory = memory();
        assert_eq!(load(&memory), None);
        store(&memory, &state(3.));
        assert_eq!(
            load(&memory),
            Some(State {
                sequence: 2,
                ..state(3.)
            })
        );
        store(&memory, &state(f32::NAN));
        assert_eq!(load(&memory), None);
        let other = State {
            version: 99,
            ..state(1.)
        };
        store(&memory, &other);
        assert_eq!(load(&memory), None);
        store(&memory, &state(1.));
        memory[1].store(7, Ordering::Relaxed);
        assert_eq!(load(&memory), None, "a write that never ends");
    }

    #[test]
    fn a_state_is_never_torn() {
        let memory = memory();
        store(&memory, &state(0.));
        std::thread::scope(|scope| {
            let writer = scope.spawn(|| (1..20_000).for_each(|i| store(&memory, &state(i as f32))));
            while !writer.is_finished() {
                if let Some(read) = load(&memory) {
                    let expected = State {
                        sequence: read.sequence,
                        ..state(read.car.rolled[3])
                    };
                    assert_eq!(read, expected);
                }
            }
        });
    }
}
