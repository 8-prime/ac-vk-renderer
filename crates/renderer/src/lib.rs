//! Renderer core. Knows nothing about D3D11, Windows or Assetto Corsa's process.

mod atmosphere;
mod buffer;
mod cascades;
mod commands;
mod cubes;
mod culling;
mod device;
mod environment;
mod frame;
mod image;
mod lamps;
mod lens;
mod live;
mod mirrors;
mod model;
mod passes;
mod pipeline;
mod renderer;
pub mod scene;
mod storage;
mod triangle;
mod upload;
mod view;
pub mod volume;

pub use ash;
pub use commands::Commands;
pub use culling::{Counts, Statistics};
pub use device::{Adapter, Device, DeviceOptions};
pub use frame::{Instance, Part, Show};
pub use glam;
pub use image::{Image, ImageDesc, Memory};
pub use model::Model;
pub use passes::Work;
pub use renderer::{Occlusion, Output, SceneRenderer, Settings};
pub use storage::MAX_LODS;
pub use triangle::Triangle;
pub use upload::{SharedTexture, Uploader};
pub use volume::LightVolume;

pub type Error = Box<dyn std::error::Error + Send + Sync>;
pub type Result<T> = std::result::Result<T, Error>;
