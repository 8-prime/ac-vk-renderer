//! Reads Assetto Corsa's files and turns them into scenes for the renderer.

pub mod ai_line;
pub mod bake;
pub mod dds;
pub mod ini;
pub mod kn5;
pub mod lamps;
pub mod lod;
mod materials;
pub mod models;
pub mod parts;
pub mod plants;
mod rails;
pub mod world;

pub type Error = Box<dyn std::error::Error + Send + Sync>;
pub type Result<T> = std::result::Result<T, Error>;
