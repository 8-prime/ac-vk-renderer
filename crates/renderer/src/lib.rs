//! Renderer core. Knows nothing about D3D11, Windows or Assetto Corsa's process.

mod commands;
mod device;
mod image;
mod triangle;

pub use ash;
pub use commands::Commands;
pub use device::{Adapter, Device, DeviceOptions};
pub use image::{Image, ImageDesc, Memory};
pub use triangle::Triangle;

pub type Error = Box<dyn std::error::Error + Send + Sync>;
pub type Result<T> = std::result::Result<T, Error>;
