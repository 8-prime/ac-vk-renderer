//! Reads Assetto Corsa's files and turns them into scenes for the renderer.

pub mod kn5;

pub type Error = Box<dyn std::error::Error + Send + Sync>;
pub type Result<T> = std::result::Result<T, Error>;
