//! Where the cars and the camera are, and the shared memory through which the game may tell.
//!
//! A named file mapping holds one [`State`]. The game's side writes it once per frame, before the
//! first draw. The layout has only 4-byte numbers and names in a fixed order, so that a CSP script can
//! fill it with `ac.writeMemoryMappedFile`. `docs/state.md` describes it. A source in the renderer's
//! own process can make a [`State`] without it.

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering, fence};

#[cfg(windows)]
mod mapping;
#[cfg(windows)]
pub use mapping::{Reader, Writer};

/// The name of the file mapping.
pub const NAME: &str = "Local\\acvk-state";
pub const VERSION: u32 = 3;
/// More cars than this are not passed on.
pub const MAX_CARS: usize = 128;

/// A bit of `State::lights`: lamps beside the track and in the garages.
pub const TRACK_LIGHTS: u32 = 1;

// The bits of `Car::flags`.
/// The car is on the track. Without this, the rest of it means nothing.
pub const PRESENT: u32 = 1;
/// Also its tail lights.
pub const HEADLIGHTS: u32 = 2;
pub const BRAKE_LIGHTS: u32 = 4;

/// Transforms are 16 numbers: the x, y and z axes and the position, each followed by 0, 0, 0
/// and 1. The world is AC's: right-handed, in metres, with +y up.
pub type Transform = [f32; 16];

pub const IDENTITY: Transform = [
    1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1.,
];

#[derive(Clone, Debug, PartialEq)]
pub struct State {
    /// The game's own frame number, for logs and tests.
    pub frame: u32,
    /// Seconds since any moment, for the wind. It must stop when the game does. 0 if unknown.
    pub time: f32,
    pub camera: Camera,
    /// The place in `cars` of the one that the camera belongs to, if there is one. Any car may have it.
    pub focused: Option<usize>,
    /// Towards the sun, of any length. All zeros for a sun of our choice. Below the horizon, it is night.
    pub sun: [f32; 3],
    /// From 0, a dry track, to 1, with puddles.
    pub wetness: f32,
    /// If the source knows it. Not in the shared memory.
    pub weather: Option<Weather>,
    /// Which lamps of the track are on: `TRACK_LIGHTS`.
    pub lights: u32,
    /// A car keeps its place as long as it is there. Places without `PRESENT` are empty.
    pub cars: Vec<Car>,
    /// Of cars near the camera, if the source knows it. Not in the shared memory.
    pub poses: Vec<Pose>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Weather {
    /// How much of the sky they cover, from 0 to 1.
    pub clouds: f32,
    /// The part of the light that gets lost in each metre of air at the ground.
    pub haze: f32,
}

/// How a car's nodes stand: its steering wheel, needles, doors and wings.
#[derive(Clone, Debug, PartialEq)]
pub struct Pose {
    /// The car's place in `State::cars`.
    pub car: usize,
    /// From the space of the nodes without a parent to the world.
    pub root: Transform,
    pub skeleton: Arc<Skeleton>,
    /// To the parent, for each of the skeleton's joints.
    pub transforms: Vec<Transform>,
    /// Whether each joint is shown, with all below it.
    pub shown: Vec<bool>,
    /// For each of the skeleton's meshes.
    pub meshes: Vec<Surface>,
    /// What the displays say.
    pub labels: Vec<Label>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Surface {
    pub shown: bool,
    /// The game's `ksEmissive`: how much the colour of the surface shines, as with lamps and lit buttons.
    pub emissive: [f32; 3],
}

/// Text on a display. It is written along the -x axis of its joint, with +y up.
#[derive(Clone, Debug, PartialEq)]
pub struct Label {
    pub joint: usize,
    pub text: String,
    /// The name of a file in `content/fonts`, without what comes after the dot.
    pub font: String,
    pub color: [f32; 3],
    /// Of a pixel of the font's picture, in metres.
    pub size: f32,
    /// From one letter to the next, as a part of its width.
    pub spacing: f32,
    /// How far the text is moved along +x, as a part of its width.
    pub shift: f32,
    /// Letters start at the place where they should end. That is how the game's older displays have them.
    pub starts_late: bool,
    /// All letters get as much room as the widest one.
    pub monospace: bool,
}

/// The nodes that the game has for a car. It is the same one as long as they are.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Skeleton {
    /// Parents come before their children.
    pub joints: Vec<Joint>,
    /// They hang on the joints.
    pub meshes: Vec<Joint>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Joint {
    /// As in the car's KN5. In the game, one that moves may hang elsewhere, and those of the car's simpler models have the
    /// same names. They come after those of better ones.
    pub name: String,
    pub parent: Option<usize>,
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
    /// `PRESENT` and so on.
    pub flags: u32,
    /// The car's model space in the world.
    pub body: Transform,
    /// Left front, right front, left rear, right rear. In the world, at the centre of the wheel,
    /// with steering and suspension but without rolling. All zeros if unknown: then the wheel is where the
    /// model has it.
    pub wheels: [Transform; 4],
    /// How far each wheel has rolled, in radians. Forwards is positive.
    pub rolled: [f32; 4],
    pub look: Look,
}

/// Which model a car has.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Look {
    /// The name of its directory in `content/cars`.
    pub id: Name,
    /// The name of a directory in the car's `skins`. Empty for the textures in the model.
    pub skin: Name,
}

impl Car {
    pub const EMPTY: Self = Self {
        flags: 0,
        body: IDENTITY,
        wheels: [[0.0; 16]; 4],
        rolled: [0.0; 4],
        look: Look {
            id: Name::EMPTY,
            skin: Name::EMPTY,
        },
    };

    pub fn is_present(&self) -> bool {
        self.flags & PRESENT != 0
    }

    fn is_finite(&self) -> bool {
        let numbers = self.body.iter().chain(self.wheels.as_flattened());
        numbers.chain(&self.rolled).all(|number| number.is_finite())
    }
}

/// A name of up to 127 bytes of UTF-8, followed by zeros. Those are needed to compare names.
#[repr(C, align(4))]
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct Name([u8; 128]);

impl Name {
    pub const EMPTY: Self = Self([0; 128]);

    /// `None` if the text is too long, or has a zero.
    pub fn new(text: &str) -> Option<Self> {
        let mut name = Self::EMPTY;
        if text.len() >= name.0.len() || text.contains('\0') {
            return None;
        }
        name.0[..text.len()].copy_from_slice(text.as_bytes());
        Some(name)
    }

    /// Without what a longer name may have left after the zero.
    fn cleaned(mut self) -> Self {
        if let Some(end) = self.0.iter().position(|byte| *byte == 0) {
            self.0[end..].fill(0);
        }
        self
    }

    /// `None` if it is not UTF-8.
    pub fn as_str(&self) -> Option<&str> {
        let end = self.0.iter().position(|byte| *byte == 0);
        std::str::from_utf8(&self.0[..end.unwrap_or(self.0.len())]).ok()
    }
}

impl Default for Name {
    fn default() -> Self {
        Self::EMPTY
    }
}

impl std::fmt::Debug for Name {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:?}", self.as_str())
    }
}

/// The memory before the cars.
#[repr(C)]
#[derive(Clone, Copy)]
struct Header {
    /// [`VERSION`]. The memory is all zeros until the first write.
    version: u32,
    /// Odd while the rest is being written.
    sequence: u32,
    frame: u32,
    time: f32,
    camera: Camera,
    /// A place in the list of cars, or anything beyond its end.
    focused: u32,
    /// How many places the list has.
    cars: u32,
    sun: [f32; 3],
    wetness: f32,
    lights: u32,
}

const HEADER: usize = size_of::<Header>() / 4;
const CAR: usize = size_of::<Car>() / 4;
/// The size of the memory in words.
pub const WORDS: usize = HEADER + MAX_CARS * CAR;

impl Header {
    fn is_finite(&self) -> bool {
        let camera = &self.camera;
        let vectors = [camera.eye, camera.forward, camera.up, self.sun];
        let numbers = vectors.as_flattened().iter();
        numbers
            .chain([&camera.fov, &self.wetness, &self.time])
            .all(|number| number.is_finite())
    }
}

/// Writes a state. `words` must have only one writer.
///
/// # Panics
/// If `words` is shorter than `WORDS`.
pub fn store(words: &[AtomicU32], state: &State) {
    let cars = &state.cars[..state.cars.len().min(MAX_CARS)];
    let sequence = words[1].load(Ordering::Relaxed).wrapping_add(1) | 1;
    let header = Header {
        version: VERSION,
        sequence,
        frame: state.frame,
        time: state.time,
        camera: state.camera,
        focused: state.focused.map_or(u32::MAX, |focused| focused as u32),
        cars: cars.len() as u32,
        sun: state.sun,
        wetness: state.wetness,
        lights: state.lights,
    };
    words[1].store(sequence, Ordering::Relaxed);
    fence(Ordering::Release);
    let write = |at: usize, values: &[u32]| {
        for (word, value) in words[at..][..values.len()].iter().zip(values) {
            word.store(*value, Ordering::Relaxed);
        }
    };
    // Both have only 4-byte fields that allow any bits.
    let header: [u32; HEADER] = unsafe { std::mem::transmute(header) };
    write(0, &header);
    for (i, car) in cars.iter().enumerate() {
        let car: [u32; CAR] = unsafe { std::mem::transmute(*car) };
        write(HEADER + i * CAR, &car);
    }
    words[1].store(sequence.wrapping_add(1), Ordering::Release);
}

/// Reads a state. `None` if there is none yet, if it is from another version or its camera has numbers that
/// are not finite, or if it changes all the time. A car with such numbers is left out.
///
/// # Panics
/// If `words` is shorter than `WORDS`.
pub fn load(words: &[AtomicU32]) -> Option<State> {
    let mut cars = Vec::new();
    for _ in 0..1000 {
        let before = words[1].load(Ordering::Acquire);
        let mut header = [0; HEADER];
        let read = |at: usize, values: &mut [u32]| {
            for (value, word) in values.iter_mut().zip(&words[at..]) {
                *value = word.load(Ordering::Relaxed);
            }
        };
        read(0, &mut header);
        // Both have only 4-byte fields and names that allow any bits.
        let header: Header = unsafe { std::mem::transmute(header) };
        cars.clear();
        if header.version == VERSION {
            for i in 0..(header.cars as usize).min(MAX_CARS) {
                let mut car = [0; CAR];
                read(HEADER + i * CAR, &mut car);
                cars.push(unsafe { std::mem::transmute::<[u32; CAR], Car>(car) });
            }
        }
        fence(Ordering::Acquire);
        if before.is_multiple_of(2) && words[1].load(Ordering::Relaxed) == before {
            if header.version != VERSION || !header.is_finite() {
                return None;
            }
            for car in &mut cars {
                if car.is_finite() {
                    car.look.id = car.look.id.cleaned();
                    car.look.skin = car.look.skin.cleaned();
                } else {
                    *car = Car::EMPTY;
                }
            }
            let focused = header.focused as usize;
            return Some(State {
                frame: header.frame,
                time: header.time,
                camera: header.camera,
                focused: (focused < cars.len()).then_some(focused),
                sun: header.sun,
                wetness: header.wetness,
                weather: None,
                lights: header.lights,
                cars,
                poses: Vec::new(),
            });
        }
        std::hint::spin_loop();
    }
    None
}

#[cfg(test)]
mod tests {
    use std::mem::offset_of;

    use super::*;

    fn state(value: f32) -> State {
        let car = Car {
            flags: PRESENT,
            body: [value; 16],
            wheels: [[value; 16]; 4],
            rolled: [value; 4],
            look: Look {
                id: Name::new(&format!("car {value}")).unwrap(),
                skin: Name::new("a skin").unwrap(),
            },
        };
        State {
            frame: value as u32,
            time: value,
            camera: Camera {
                eye: [value; 3],
                forward: [value; 3],
                up: [value; 3],
                fov: value,
            },
            focused: Some(1),
            sun: [value; 3],
            wetness: value,
            weather: None,
            lights: value as u32,
            // Not always the same number of them.
            cars: vec![car; 2 + value as usize % 3],
            poses: Vec::new(),
        }
    }

    fn memory() -> Vec<AtomicU32> {
        (0..WORDS).map(|_| AtomicU32::new(0)).collect()
    }

    #[test]
    fn layout_is_as_documented() {
        assert_eq!(offset_of!(Header, camera), 16);
        assert_eq!(offset_of!(Header, focused), 56);
        assert_eq!(offset_of!(Header, cars), 60);
        assert_eq!(offset_of!(Header, sun), 64);
        assert_eq!(offset_of!(Header, wetness), 76);
        assert_eq!(offset_of!(Header, lights), 80);
        assert_eq!(size_of::<Header>(), 84);
        assert_eq!(offset_of!(Car, body), 4);
        assert_eq!(offset_of!(Car, wheels), 68);
        assert_eq!(offset_of!(Car, rolled), 324);
        assert_eq!(offset_of!(Car, look), 340);
        assert_eq!(offset_of!(Look, skin), 128);
        assert_eq!(size_of::<Car>(), 596);
        assert_eq!(WORDS * 4, 76_372);
    }

    #[test]
    fn only_valid_states_are_read() {
        let memory = memory();
        assert_eq!(load(&memory), None);
        store(&memory, &state(3.));
        assert_eq!(load(&memory), Some(state(3.)));
        let mut broken = state(1.);
        broken.camera.fov = f32::NAN;
        store(&memory, &broken);
        assert_eq!(load(&memory), None);
        store(&memory, &state(1.));
        memory[0].store(2, Ordering::Relaxed);
        assert_eq!(load(&memory), None, "another version");
        store(&memory, &state(1.));
        memory[1].store(7, Ordering::Relaxed);
        assert_eq!(load(&memory), None, "a write that never ends");
    }

    #[test]
    fn one_broken_car_does_not_hide_the_others() {
        let memory = memory();
        let mut written = state(1.);
        written.cars[0].wheels[2][5] = f32::INFINITY;
        store(&memory, &written);
        written.cars[0] = Car::EMPTY;
        assert_eq!(load(&memory), Some(written));
    }

    #[test]
    fn the_number_of_cars_and_the_focus_are_checked() {
        let memory = memory();
        let mut many = state(1.);
        many.cars = vec![many.cars[0]; MAX_CARS + 5];
        many.focused = Some(MAX_CARS + 1);
        store(&memory, &many);
        let read = load(&memory).unwrap();
        assert_eq!((read.cars.len(), read.focused), (MAX_CARS, None));
        // As a broken writer might leave it.
        memory[offset_of!(Header, cars) / 4].store(u32::MAX, Ordering::Relaxed);
        assert_eq!(load(&memory).unwrap().cars.len(), MAX_CARS);
    }

    #[test]
    fn names_are_short_and_end_with_a_zero() {
        assert_eq!(Name::new("ks_ä").unwrap().as_str(), Some("ks_ä"));
        assert_eq!(Name::EMPTY.as_str(), Some(""));
        assert!(Name::new(&"x".repeat(127)).is_some());
        assert_eq!(Name::new(&"x".repeat(128)), None);
        assert_eq!(Name([0xff; 128]).as_str(), None);
        // As after a longer name in the same place.
        let mut written = state(1.);
        written.cars[0].look.id.0[100] = b'x';
        let memory = memory();
        store(&memory, &written);
        assert_eq!(load(&memory), Some(state(1.)));
    }

    #[test]
    fn a_state_is_never_torn() {
        let memory = memory();
        store(&memory, &state(0.));
        std::thread::scope(|scope| {
            let writer = scope.spawn(|| (1..20_000).for_each(|i| store(&memory, &state(i as f32))));
            while !writer.is_finished() {
                if let Some(read) = load(&memory) {
                    let last = read.cars.last().unwrap().rolled[3];
                    assert_eq!(read, state(last));
                }
            }
        });
    }
}
