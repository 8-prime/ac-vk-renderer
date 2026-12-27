//! Reads Assetto Corsa's files and turns them into scenes for the renderer.

pub mod ai_line;
pub mod bake;
pub mod cars;
pub mod dds;
pub mod ini;
pub mod kn5;
mod labels;
pub mod lamps;
pub mod loader;
pub mod lod;
mod materials;
pub mod models;
pub mod parts;
pub mod plants;
mod pose;
mod rails;
pub mod world;

use std::sync::atomic::{AtomicUsize, Ordering};

pub type Error = Box<dyn std::error::Error + Send + Sync>;
pub type Result<T> = std::result::Result<T, Error>;

/// What `use_threads` was told. 0: nothing.
static THREADS: AtomicUsize = AtomicUsize::new(0);

/// How many threads work on something large. Usually half of what the processor has, as a game may run beside them.
fn threads() -> usize {
    match THREADS.load(Ordering::Relaxed) {
        0 => std::thread::available_parallelism().map_or(1, |count| usize::from(count).div_ceil(2)),
        count => count,
    }
}

/// For programs that have no game beside them.
pub fn use_threads(count: usize) {
    THREADS.store(count, Ordering::Relaxed);
}
