//! D3D11 integration DLL. It is loaded into the app's process and hooks its swapchain and context.
//!
//! Nothing here may take the app down: on any failure the DLL logs it and leaves the app alone.
//! Only `daylight`, `filter`, `quick`, `session`, `watcher` and `weather` are not specific to Windows.

#[cfg(windows)]
mod constants;
#[cfg(windows)]
mod context;
#[cfg(any(windows, test))]
mod daylight;
#[cfg(windows)]
mod dll;
#[cfg(windows)]
mod engine;
pub mod filter;
#[cfg(windows)]
mod game;
#[cfg(windows)]
mod log;
#[cfg(windows)]
mod overlay;
#[cfg(windows)]
mod picture;
#[cfg(windows)]
mod proxy;
mod quick;
#[cfg(windows)]
mod scene;
pub mod session;
#[cfg(windows)]
pub mod share;
#[cfg(windows)]
mod slots;
#[cfg(windows)]
mod source;
#[cfg(windows)]
mod swapchain;
#[cfg(windows)]
mod telemetry;
#[cfg(windows)]
mod times;
#[cfg(windows)]
mod vtable;
pub mod watcher;
#[cfg(any(windows, test))]
mod weather;
