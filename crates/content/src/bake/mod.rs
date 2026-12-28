//! Finds out on the CPU how light gets around a track and into a car, once. The results are kept in files.

mod bvh;
pub(crate) mod cache;
mod car;
mod solid;
pub(crate) mod texels;
mod track;

pub use car::shade as shade_car;
pub use track::{NOT_KEPT, light_volume};

use glam::Vec3;

/// Changes when the result does, for the same models.
const VERSION: u32 = 1;

/// Tells inputs apart. After G. Fowler, L. Noll and K. Vo.
#[derive(Clone, Copy)]
pub struct Digest(pub(crate) u64);

impl Digest {
    pub(crate) fn new() -> Self {
        let mut digest = Self(0xcbf2_9ce4_8422_2325);
        digest.add(VERSION);
        digest
    }

    pub(crate) fn add(&mut self, value: u32) {
        self.0 = (self.0 ^ u64::from(value)).wrapping_mul(0x0100_0000_01b3);
        self.0 ^= self.0 >> 32;
    }

    pub(crate) fn add_vector(&mut self, value: Vec3) {
        for part in value.to_array() {
            self.add(part.to_bits());
        }
    }
}

/// Hears which part of the work is done, from 0 to 1. Any thread may call it, and not always in order.
pub type Progress<'a> = &'a (dyn Fn(f32) + Sync);

/// Splits the numbers from 0 to `count` into parts, and calls `work` for each part. The results are in order and
/// do not depend on the number of processors.
pub(crate) fn parallel<T: Send>(
    count: usize,
    part: usize,
    work: impl Fn(std::ops::Range<usize>) -> T + Sync,
) -> Vec<T> {
    parallel_with(count, part, &|_| (), work)
}

fn parallel_with<T: Send>(
    count: usize,
    part: usize,
    progress: Progress,
    work: impl Fn(std::ops::Range<usize>) -> T + Sync,
) -> Vec<T> {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let next = AtomicUsize::new(0);
    let done = AtomicUsize::new(0);
    let threads = crate::threads();
    let mut results: Vec<(usize, T)> = std::thread::scope(|scope| {
        let run = || {
            let mut results = Vec::new();
            loop {
                let number = next.fetch_add(1, Ordering::Relaxed);
                let start = number * part;
                if start >= count {
                    return results;
                }
                let end = (start + part).min(count);
                results.push((number, work(start..end)));
                let done = done.fetch_add(end - start, Ordering::Relaxed) + end - start;
                progress(done as f32 / count as f32);
            }
        };
        let threads: Vec<_> = (0..threads).map(|_| scope.spawn(run)).collect();
        let results = threads.into_iter().map(|t| t.join().expect("no panic"));
        results.flatten().collect()
    });
    results.sort_by_key(|(number, _)| *number);
    results.into_iter().map(|(_, result)| result).collect()
}
