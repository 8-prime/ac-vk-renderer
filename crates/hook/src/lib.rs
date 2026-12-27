//! D3D11 integration DLL. It is loaded into the app's process and hooks its swapchain and context.
//!
//! Nothing here may take the app down: on any failure the DLL logs it and leaves the app alone.
//! Only `filter` is not specific to Windows.

#[cfg(windows)]
mod context;
#[cfg(windows)]
mod dll;
pub mod filter;
#[cfg(windows)]
mod log;
#[cfg(windows)]
mod overlay;
#[cfg(windows)]
mod proxy;
#[cfg(windows)]
mod scene;
#[cfg(windows)]
pub mod share;
#[cfg(windows)]
mod slots;
#[cfg(windows)]
mod source;
#[cfg(windows)]
mod swapchain;
#[cfg(windows)]
mod times;
#[cfg(windows)]
mod vtable;
