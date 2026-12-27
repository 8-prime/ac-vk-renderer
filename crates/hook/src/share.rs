//! Textures that live in both the app's D3D11 device and our own Vulkan device.
//!
//! D3D11 allocates and Vulkan imports. The other direction does not work with DXVK: it needs a
//! description of the texture that only DXVK's own exports carry. `examples/share_probe.rs`
//! checks both.

use std::sync::Arc;

use acvk_renderer::ash::{khr, vk};
use acvk_renderer::{Adapter, Device, DeviceOptions, Image, ImageDesc, Memory, Result};
use windows::Win32::Foundation::{CloseHandle, GENERIC_ALL, HANDLE};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::{IDXGIDevice, IDXGIResource, IDXGIResource1};
use windows::core::Interface;

/// The two kinds of handle that D3D11 has for shared textures.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HandleKind {
    /// A global number, valid as long as the texture lives.
    Kmt,
    /// A kernel handle that must be closed.
    Nt,
}

impl HandleKind {
    /// The type that DXVK gives the memory. It is not one of the `D3D11_TEXTURE` types.
    pub fn vulkan(self) -> vk::ExternalMemoryHandleTypeFlags {
        match self {
            Self::Kmt => vk::ExternalMemoryHandleTypeFlags::OPAQUE_WIN32_KMT,
            Self::Nt => vk::ExternalMemoryHandleTypeFlags::OPAQUE_WIN32,
        }
    }

    fn misc_flags(self) -> u32 {
        let flags = match self {
            Self::Kmt => D3D11_RESOURCE_MISC_SHARED,
            Self::Nt => D3D11_RESOURCE_MISC_SHARED | D3D11_RESOURCE_MISC_SHARED_NTHANDLE,
        };
        flags.0 as u32
    }
}

/// A format that both sides can share, in the three ways that they name it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Format {
    pub dxgi: DXGI_FORMAT,
    pub vulkan: vk::Format,
    /// What DXVK lists as view formats.
    views: [vk::Format; 2],
}

impl Format {
    /// The format to share for copies to or from a texture of format `dxgi`.
    pub fn copyable_to(dxgi: DXGI_FORMAT) -> Option<Self> {
        match dxgi {
            DXGI_FORMAT_R8G8B8A8_UNORM | DXGI_FORMAT_R8G8B8A8_UNORM_SRGB => Some(Self {
                dxgi: DXGI_FORMAT_R8G8B8A8_UNORM,
                vulkan: vk::Format::R8G8B8A8_UNORM,
                views: [vk::Format::R8G8B8A8_UNORM, vk::Format::R8G8B8A8_SRGB],
            }),
            DXGI_FORMAT_B8G8R8A8_UNORM | DXGI_FORMAT_B8G8R8A8_UNORM_SRGB => Some(Self {
                dxgi: DXGI_FORMAT_B8G8R8A8_UNORM,
                vulkan: vk::Format::B8G8R8A8_UNORM,
                views: [vk::Format::B8G8R8A8_UNORM, vk::Format::B8G8R8A8_SRGB],
            }),
            _ => None,
        }
    }

    /// Describes the image exactly as DXVK creates it for `texture_desc`. Opaque memory may
    /// only be shared between images with equal parameters.
    pub fn image_desc(&self, width: u32, height: u32, memory: Memory) -> ImageDesc<'_> {
        ImageDesc {
            format: self.vulkan,
            extent: vk::Extent2D { width, height },
            usage: vk::ImageUsageFlags::TRANSFER_SRC
                | vk::ImageUsageFlags::TRANSFER_DST
                | vk::ImageUsageFlags::SAMPLED
                | vk::ImageUsageFlags::COLOR_ATTACHMENT,
            view_formats: &self.views,
            memory,
            ..Default::default()
        }
    }

    pub fn texture_desc(&self, width: u32, height: u32, kind: HandleKind) -> D3D11_TEXTURE2D_DESC {
        D3D11_TEXTURE2D_DESC {
            Width: width,
            Height: height,
            MipLevels: 1,
            ArraySize: 1,
            Format: self.dxgi,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: (D3D11_BIND_SHADER_RESOURCE.0 | D3D11_BIND_RENDER_TARGET.0) as u32,
            CPUAccessFlags: 0,
            MiscFlags: kind.misc_flags(),
        }
    }
}

pub struct SharedTexture {
    pub image: Image,
    pub texture: ID3D11Texture2D,
}

impl SharedTexture {
    /// D3D11 initialises the texture on its own timeline. Wait for that before Vulkan uses it.
    pub fn new(
        d3d11: &ID3D11Device,
        vulkan: &Arc<Device>,
        format: &Format,
        (width, height): (u32, u32),
        kind: HandleKind,
    ) -> Result<Self> {
        let mut texture = None;
        let desc = format.texture_desc(width, height, kind);
        unsafe { d3d11.CreateTexture2D(&desc, None, Some(&mut texture))? };
        let texture = texture.ok_or("CreateTexture2D returned nothing")?;

        let handle = match kind {
            HandleKind::Kmt => unsafe { texture.cast::<IDXGIResource>()?.GetSharedHandle()? },
            HandleKind::Nt => unsafe {
                let resource: IDXGIResource1 = texture.cast()?;
                resource.CreateSharedHandle(None, GENERIC_ALL.0, None)?
            },
        };
        if handle.is_invalid() {
            return Err("D3D11 gave no shared handle".into());
        }
        let memory = Memory::ImportWin32 {
            kind: kind.vulkan(),
            handle: handle.0 as vk::HANDLE,
        };
        let image = Image::new(vulkan, &format.image_desc(width, height, memory));
        if kind == HandleKind::Nt {
            // The import does not take over the handle.
            unsafe { CloseHandle(HANDLE(handle.0))? };
        }
        Ok(Self {
            image: image?,
            texture,
        })
    }
}

/// A counter that the GPU raises and waits for in both devices.
pub struct SharedFence {
    device: Arc<Device>,
    pub semaphore: vk::Semaphore,
    pub fence: ID3D11Fence,
}

impl SharedFence {
    pub fn new(d3d11: &ID3D11Device, vulkan: &Arc<Device>) -> Result<Self> {
        if !vulkan.has(khr::external_semaphore_win32::NAME) {
            return Err("Vulkan cannot import semaphores".into());
        }
        let mut fence: Option<ID3D11Fence> = None;
        let d3d11: ID3D11Device5 = d3d11.cast()?;
        unsafe { d3d11.CreateFence(0, D3D11_FENCE_FLAG_SHARED, &mut fence)? };
        let fence = fence.ok_or("CreateFence returned nothing")?;
        let handle = unsafe { fence.CreateSharedHandle(None, GENERIC_ALL.0, None)? };
        if handle.is_invalid() {
            return Err("D3D11 gave no shared handle for a fence".into());
        }
        let semaphore = import_fence(vulkan, handle);
        // The import does not take over the handle.
        unsafe { CloseHandle(handle)? };
        Ok(Self {
            device: vulkan.clone(),
            semaphore: semaphore?,
            fence,
        })
    }
}

impl Drop for SharedFence {
    fn drop(&mut self) {
        unsafe { self.device.raw.destroy_semaphore(self.semaphore, None) };
    }
}

fn import_fence(vulkan: &Device, handle: HANDLE) -> Result<vk::Semaphore> {
    let loader = khr::external_semaphore_win32::Device::new(&vulkan.instance, &vulkan.raw);
    let mut errors = Vec::new();
    // The first is what D3D11 has. DXVK has given the second as well.
    for kind in [
        vk::ExternalSemaphoreHandleTypeFlags::D3D12_FENCE,
        vk::ExternalSemaphoreHandleTypeFlags::OPAQUE_WIN32,
    ] {
        let mut timeline =
            vk::SemaphoreTypeCreateInfo::default().semaphore_type(vk::SemaphoreType::TIMELINE);
        let info = vk::SemaphoreCreateInfo::default().push_next(&mut timeline);
        let semaphore = unsafe { vulkan.raw.create_semaphore(&info, None)? };
        let import = vk::ImportSemaphoreWin32HandleInfoKHR::default()
            .semaphore(semaphore)
            .handle_type(kind)
            .handle(handle.0 as vk::HANDLE);
        match unsafe { loader.import_semaphore_win32_handle(&import) } {
            Ok(()) => return Ok(semaphore),
            Err(error) => {
                errors.push(format!("{kind:?}: {error}"));
                unsafe { vulkan.raw.destroy_semaphore(semaphore, None) };
            }
        }
    }
    Err(format!(
        "Vulkan did not import a fence of D3D11: {}",
        errors.join(", ")
    )
    .into())
}

/// The adapter that a D3D11 device uses.
pub fn adapter(d3d11: &ID3D11Device) -> Result<Adapter> {
    let desc = unsafe { d3d11.cast::<IDXGIDevice>()?.GetAdapter()?.GetDesc()? };
    let mut luid = [0; 8];
    luid[..4].copy_from_slice(&desc.AdapterLuid.LowPart.to_le_bytes());
    luid[4..].copy_from_slice(&desc.AdapterLuid.HighPart.to_le_bytes());
    Ok(Adapter {
        luid,
        vendor: desc.VendorId,
        device: desc.DeviceId,
    })
}

/// Creates a Vulkan device of our own.
pub fn vulkan_device(adapter: Adapter) -> Result<Arc<Device>> {
    Device::new(&DeviceOptions {
        adapter: Some(adapter),
        extensions: &[khr::external_memory_win32::NAME],
        optional: &[khr::external_semaphore_win32::NAME],
        validation: false,
        count_work: false,
    })
}
