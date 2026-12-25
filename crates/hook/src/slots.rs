//! Shared textures that are used in turn, and the waits between the two devices.
//!
//! A slot goes through these steps, each of which only starts when the one before is done:
//! Vulkan draws, D3D11 copies, Vulkan draws again. With several slots, Vulkan can draw the next
//! frame while D3D11 still copies the last one.

use std::sync::Arc;
use std::time::{Duration, Instant};

use acvk_renderer::ash::vk;
use acvk_renderer::{Commands, Device, Result};
use windows::Win32::Graphics::Direct3D11::*;
use windows::core::BOOL;

use crate::share::{Format, HandleKind, SharedTexture};

const COUNT: usize = 3;

pub struct Slots {
    slots: Vec<Slot>,
    next: usize,
}

struct Slot {
    shared: SharedTexture,
    sync: CpuSync,
}

impl Slots {
    pub fn new(
        d3d11: &ID3D11Device,
        context: &ID3D11DeviceContext,
        vulkan: &Arc<Device>,
        format: &Format,
        size: (u32, u32),
    ) -> Result<Self> {
        let slots = (0..COUNT).map(|_| {
            // Both kinds work, but DXVK logs warnings for `Kmt`.
            let shared = SharedTexture::new(d3d11, vulkan, format, size, HandleKind::Nt)?;
            let sync = CpuSync::new(d3d11, vulkan)?;
            // Covers D3D11's own initialisation of the texture.
            sync.d3d11_submitted(context);
            Ok(Slot { shared, sync })
        });
        Ok(Self {
            slots: slots.collect::<Result<_>>()?,
            next: 0,
        })
    }

    /// Draws with Vulkan into the next slot, then copies it to `target` with D3D11.
    pub fn draw(
        &mut self,
        context: &ID3D11DeviceContext,
        target: &ID3D11Texture2D,
        record: impl FnOnce(vk::CommandBuffer, &acvk_renderer::Image) -> Result<()>,
    ) -> Result<()> {
        let slot = &mut self.slots[self.next];
        self.next = (self.next + 1) % COUNT;
        let image = &slot.shared.image;
        slot.sync
            .vulkan_submit(context, |commands| record(commands, image))?;
        slot.sync.d3d11_acquire()?;
        unsafe { context.CopyResource(target, &slot.shared.texture) };
        slot.sync.d3d11_submitted(context);
        Ok(())
    }
}

/// Hands one slot back and forth by waiting on the CPU. A version with shared semaphores can
/// replace this type and keep its methods.
struct CpuSync {
    commands: Commands,
    d3d11_done: ID3D11Query,
}

impl CpuSync {
    fn new(d3d11: &ID3D11Device, vulkan: &Arc<Device>) -> Result<Self> {
        let desc = D3D11_QUERY_DESC {
            Query: D3D11_QUERY_EVENT,
            MiscFlags: 0,
        };
        let mut query = None;
        unsafe { d3d11.CreateQuery(&desc, Some(&mut query))? };
        Ok(Self {
            commands: Commands::new(vulkan)?,
            d3d11_done: query.ok_or("CreateQuery returned nothing")?,
        })
    }

    /// Submits Vulkan work on the slot, after D3D11 is done with it.
    fn vulkan_submit(
        &mut self,
        context: &ID3D11DeviceContext,
        record: impl FnOnce(vk::CommandBuffer) -> Result<()>,
    ) -> Result<()> {
        wait_for_query(context, &self.d3d11_done)?;
        self.commands.submit(record)
    }

    /// To be called before D3D11 work on the slot.
    fn d3d11_acquire(&mut self) -> Result<()> {
        self.commands.wait()
    }

    /// To be called after D3D11 work on the slot.
    fn d3d11_submitted(&self, context: &ID3D11DeviceContext) {
        unsafe { context.End(&self.d3d11_done) };
    }
}

fn wait_for_query(context: &ID3D11DeviceContext, query: &ID3D11Query) -> Result<()> {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        // While the GPU is busy, GetData succeeds with S_FALSE and leaves the value alone.
        let mut done = BOOL(0);
        unsafe {
            context.GetData(
                query,
                Some((&raw mut done).cast()),
                size_of::<BOOL>() as u32,
                0,
            )?;
        }
        if done.as_bool() {
            return Ok(());
        }
        if Instant::now() > deadline {
            return Err("timeout while waiting for D3D11".into());
        }
        std::thread::yield_now();
    }
}
