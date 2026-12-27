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
use windows::core::{BOOL, Interface};

use crate::log;
use crate::share::{Format, HandleKind, SharedFence, SharedTexture};
use crate::times::{self, Part};

const COUNT: usize = 3;

pub struct Slots {
    slots: Vec<Slot>,
    next: usize,
    sync: Sync,
}

struct Slot {
    // Dropped first, which waits until Vulkan is done with the texture.
    commands: Commands,
    shared: SharedTexture,
    d3d11_done: Mark,
}

/// Tells when D3D11 is done with the slot.
enum Mark {
    Query(ID3D11Query),
    /// This value of the fence.
    Value(u64),
}

/// How the two devices wait for each other.
enum Sync {
    /// The app's thread waits for the GPU, which has nothing to do while the thread works. Works everywhere.
    Cpu,
    /// The GPU waits for itself.
    Gpu(Fences),
}

struct Fences {
    context: ID3D11DeviceContext4,
    /// Two, as a counter must only rise, while a slow device may still have to signal an old value.
    vulkan_done: SharedFence,
    d3d11_done: SharedFence,
    /// The last value of either.
    value: u64,
}

impl Fences {
    fn new(
        d3d11: &ID3D11Device,
        context: &ID3D11DeviceContext,
        vulkan: &Arc<Device>,
    ) -> Result<Self> {
        Ok(Self {
            context: context.cast()?,
            vulkan_done: SharedFence::new(d3d11, vulkan)?,
            d3d11_done: SharedFence::new(d3d11, vulkan)?,
            value: 0,
        })
    }

    /// Returns the value that tells when what D3D11 has got so far is done.
    fn d3d11_signal(&mut self) -> Result<u64> {
        self.value += 1;
        unsafe { self.context.Signal(&self.d3d11_done.fence, self.value)? };
        Ok(self.value)
    }
}

impl Slots {
    pub fn new(
        d3d11: &ID3D11Device,
        context: &ID3D11DeviceContext,
        vulkan: &Arc<Device>,
        format: &Format,
        size: (u32, u32),
    ) -> Result<Self> {
        let mut sync = if std::env::var("ACVK_HOOK_SYNC").is_ok_and(|value| value == "cpu") {
            Sync::Cpu
        } else {
            match Fences::new(d3d11, context, vulkan) {
                Ok(fences) => Sync::Gpu(fences),
                Err(error) => {
                    log!("overlay: no shared fences: {error}");
                    Sync::Cpu
                }
            }
        };
        let whose = match sync {
            Sync::Cpu => "the app's thread waits for the GPU",
            Sync::Gpu(_) => "the GPU waits for itself",
        };
        log!("overlay: {whose}");
        let slots = (0..COUNT).map(|_| {
            // Both kinds work, but DXVK logs warnings for `Kmt`.
            let shared = SharedTexture::new(d3d11, vulkan, format, size, HandleKind::Nt)?;
            // Covers D3D11's own initialisation of the texture.
            let d3d11_done = match &mut sync {
                Sync::Cpu => {
                    let query = event_query(d3d11)?;
                    unsafe { context.End(&query) };
                    Mark::Query(query)
                }
                Sync::Gpu(fences) => Mark::Value(fences.d3d11_signal()?),
            };
            Ok(Slot {
                commands: Commands::new(vulkan)?,
                shared,
                d3d11_done,
            })
        });
        Ok(Self {
            slots: slots.collect::<Result<_>>()?,
            next: 0,
            sync,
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
        let Slot {
            commands,
            shared,
            d3d11_done,
        } = slot;
        let record = |buffer| record(buffer, &shared.image);
        match (&mut self.sync, d3d11_done) {
            (Sync::Gpu(fences), Mark::Value(done)) => {
                let value = fences.value + 1;
                commands.submit_between(
                    &[at(&fences.d3d11_done, *done)],
                    &[at(&fences.vulkan_done, value)],
                    record,
                )?;
                unsafe {
                    fences.context.Wait(&fences.vulkan_done.fence, value)?;
                    context.CopyResource(target, &shared.texture);
                }
                *done = fences.d3d11_signal()?;
            }
            (_, Mark::Query(done)) => {
                times::measure(Part::Wait, || wait_for_query(context, done))?;
                commands.submit(record)?;
                times::measure(Part::Wait, || commands.wait())?;
                unsafe {
                    context.CopyResource(target, &shared.texture);
                    context.End(&*done);
                }
            }
            (Sync::Cpu, Mark::Value(_)) => unreachable!("made together"),
        }
        Ok(())
    }

    /// Waits until the GPU has drawn all pictures but the last one. To be called when the app has
    /// shown that: from then on, the app could only get further ahead of the GPU, and what the
    /// driver does would take longer to show.
    pub fn keep_up(&mut self) -> Result<()> {
        // `next` is the oldest one, and the last one is before it.
        let before_last = (self.next + COUNT - 2) % COUNT;
        self.slots[before_last].commands.wait()
    }
}

fn at(fence: &SharedFence, value: u64) -> vk::SemaphoreSubmitInfo<'static> {
    vk::SemaphoreSubmitInfo::default()
        .semaphore(fence.semaphore)
        .value(value)
        .stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS)
}

fn event_query(d3d11: &ID3D11Device) -> Result<ID3D11Query> {
    let desc = D3D11_QUERY_DESC {
        Query: D3D11_QUERY_EVENT,
        MiscFlags: 0,
    };
    let mut query = None;
    unsafe { d3d11.CreateQuery(&desc, Some(&mut query))? };
    query.ok_or_else(|| "CreateQuery returned nothing".into())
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
