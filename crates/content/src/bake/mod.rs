//! Finds out on the CPU how light gets around a track and into a car, once. The results are kept in files.

mod bvh;
mod cache;
mod car;
mod solid;
mod texels;
mod track;

pub use car::shade as shade_car;
pub use track::light_volume;

use glam::Vec3;

/// Changes when the result does, for the same models.
const VERSION: u32 = 1;

/// Tells inputs apart. After G. Fowler, L. Noll and K. Vo.
pub struct Digest(u64);

impl Digest {
    fn new() -> Self {
        let mut digest = Self(0xcbf2_9ce4_8422_2325);
        digest.add(VERSION);
        digest
    }

    fn add(&mut self, value: u32) {
        self.0 = (self.0 ^ u64::from(value)).wrapping_mul(0x0100_0000_01b3);
        self.0 ^= self.0 >> 32;
    }

    fn add_vector(&mut self, value: Vec3) {
        for part in value.to_array() {
            self.add(part.to_bits());
        }
    }
}

/// Splits the numbers from 0 to `count` into parts, and calls `work` for each part. The results are in order and
/// do not depend on the number of processors.
fn parallel<T: Send>(
    count: usize,
    part: usize,
    work: impl Fn(std::ops::Range<usize>) -> T + Sync,
) -> Vec<T> {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let next = AtomicUsize::new(0);
    let threads = std::thread::available_parallelism().map_or(1, usize::from);
    let mut results: Vec<(usize, T)> = std::thread::scope(|scope| {
        let run = || {
            let mut results = Vec::new();
            loop {
                let number = next.fetch_add(1, Ordering::Relaxed);
                let start = number * part;
                if start >= count {
                    return results;
                }
                results.push((number, work(start..(start + part).min(count))));
            }
        };
        let threads: Vec<_> = (0..threads).map(|_| scope.spawn(run)).collect();
        let results = threads.into_iter().map(|t| t.join().expect("no panic"));
        results.flatten().collect()
    });
    results.sort_by_key(|(number, _)| *number);
    results.into_iter().map(|(_, result)| result).collect()
}
