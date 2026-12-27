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

pub type Error = Box<dyn std::error::Error + Send + Sync>;
pub type Result<T> = std::result::Result<T, Error>;

/// How many threads work on something large. Not all that the processor has, as a game may run beside them.
fn threads() -> usize {
    std::thread::available_parallelism().map_or(1, |count| usize::from(count).div_ceil(2))
}
