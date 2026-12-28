//! Plants as real geometry, in place of the pictures of plants that AC's tracks have.

mod assets;
pub(crate) mod cards;
pub(crate) mod forest;
pub(crate) mod grass;
mod grow;
pub(crate) mod impostor;
mod mesh;
mod species;

pub use assets::Pictures;
pub(crate) use assets::with_smaller_levels;
pub use cards::texture_hash;
pub use mesh::tree;
pub use species::Species;

/// Random numbers that are the same in every run.
pub(crate) struct Random(u32);

impl Random {
    pub fn new(seed: u32) -> Self {
        let mut random = Self(seed.wrapping_mul(747_796_405) ^ 0x9e37_79b9 | 1);
        for _ in 0..8 {
            random.next();
        }
        random
    }

    /// From 0 to below 1.
    pub fn next(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        (self.0 >> 8) as f32 / 16_777_216.0
    }

    pub fn between(&mut self, low: f32, high: f32) -> f32 {
        low + (high - low) * self.next()
    }

    /// A point in a ball of radius 1.
    pub fn in_ball(&mut self) -> glam::Vec3 {
        loop {
            let mut one = || self.between(-1.0, 1.0);
            let point = glam::Vec3::new(one(), one(), one());
            if point.length_squared() < 1.0 {
                return point;
            }
        }
    }
}
