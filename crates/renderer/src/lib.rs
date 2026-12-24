//! Renderer core. Knows nothing about D3D11, Windows or Assetto Corsa's process.

mod buffer;
mod commands;
mod device;
mod image;
mod model;
mod pipeline;
mod renderer;
pub mod scene;
mod triangle;

pub use ash;
pub use commands::Commands;
pub use device::{Adapter, Device, DeviceOptions};
pub use glam;
pub use image::{Image, ImageDesc, Memory};
pub use model::Model;
pub use renderer::{Instance, SceneRenderer};
pub use triangle::Triangle;

pub type Error = Box<dyn std::error::Error + Send + Sync>;
pub type Result<T> = std::result::Result<T, Error>;
