use std::sync::Arc;

use acvk_hook::share::{Format, HandleKind, SharedTexture, adapter, vulkan_device};
use acvk_renderer::ash::{khr, vk};
use acvk_renderer::{Commands, Device, Image, Memory, Result};
use windows::Win32::Foundation::{CloseHandle, HANDLE, HMODULE};
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_R8G8B8A8_UNORM;
use windows::core::Interface;

/// Not a multiple of any alignment, so that a different row pitch shows.
const SIZE: (u32, u32) = (333, 77);
const TO_D3D11: [u8; 4] = [10, 200, 30, 255];
const TO_VULKAN: [u8; 4] = [250, 20, 130, 255];

pub fn run() -> Result<()> {
    let (mut d3d11, mut context) = (None, None);
    unsafe {
        D3D11CreateDevice(
            None,
            D3D_DRIVER_TYPE_HARDWARE,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_FLAG(0),
            None,
            D3D11_SDK_VERSION,
            Some(&mut d3d11),
            None,
            Some(&mut context),
        )?;
    }
    let d3d11 = d3d11.ok_or("no D3D11 device")?;
    let context = context.ok_or("no D3D11 context")?;
    let vulkan = vulkan_device(adapter(&d3d11)?)?;
    for line in vulkan.description() {
        println!("vulkan: {line}");
    }
    let format = Format::copyable_to(DXGI_FORMAT_R8G8B8A8_UNORM).ok_or("no format")?;

    for kind in [HandleKind::Kmt, HandleKind::Nt] {
        let shared = SharedTexture::new(&d3d11, &vulkan, &format, SIZE, kind);
        report("D3D11", kind, shared, &d3d11, &context, &vulkan);
        let shared = vulkan_allocates(&d3d11, &vulkan, &format, kind);
        report("Vulkan", kind, shared, &d3d11, &context, &vulkan);
    }
    Ok(())
}

fn report(
    allocator: &str,
    kind: HandleKind,
    shared: Result<SharedTexture>,
    d3d11: &ID3D11Device,
    context: &ID3D11DeviceContext,
    vulkan: &Arc<Device>,
) {
    let result = shared.and_then(|shared| {
        // Reading back waits for everything before it, so each side is idle after its turn.
        fill_d3d11(d3d11, context, &shared.texture, TO_VULKAN)?;
        read_d3d11(d3d11, context, &shared.texture)?;
        expect("in Vulkan", &shared.image.read()?, TO_VULKAN)?;
        fill_vulkan(vulkan, &shared.image, TO_D3D11)?;
        let pixels = read_d3d11(d3d11, context, &shared.texture)?;
        expect("in D3D11", &pixels, TO_D3D11)
    });
    match result {
        Ok(()) => println!("{allocator} allocates, {kind:?} handle: works both ways"),
        Err(error) => println!("{allocator} allocates, {kind:?} handle: {error}"),
    }
}

fn vulkan_allocates(
    d3d11: &ID3D11Device,
    vulkan: &Arc<Device>,
    format: &Format,
    kind: HandleKind,
) -> Result<SharedTexture> {
    let memory = Memory::ExportWin32 {
        kind: kind.vulkan(),
    };
    let image = Image::new(vulkan, &format.image_desc(SIZE.0, SIZE.1, memory))?;
    let external = khr::external_memory_win32::Device::new(&vulkan.instance, &vulkan.raw);
    let info = vk::MemoryGetWin32HandleInfoKHR::default()
        .memory(image.memory)
        .handle_type(kind.vulkan());
    let handle = HANDLE(unsafe { external.get_memory_win32_handle(&info)? } as _);
    let texture = unsafe {
        match kind {
            HandleKind::Kmt => {
                let mut texture = None;
                d3d11
                    .OpenSharedResource(handle, &mut texture)
                    .and_then(|()| texture.ok_or_else(windows::core::Error::empty))
            }
            HandleKind::Nt => {
                let texture = d3d11.cast::<ID3D11Device1>()?.OpenSharedResource1(handle);
                CloseHandle(handle)?;
                texture
            }
        }
    };
    let texture = texture.map_err(|error| format!("D3D11 cannot open it: {error}"))?;
    Ok(SharedTexture { image, texture })
}

fn fill_d3d11(
    d3d11: &ID3D11Device,
    context: &ID3D11DeviceContext,
    texture: &ID3D11Texture2D,
    color: [u8; 4],
) -> Result<()> {
    let mut view = None;
    unsafe {
        d3d11.CreateRenderTargetView(texture, None, Some(&mut view))?;
        let view = view.ok_or("no render target view")?;
        context.ClearRenderTargetView(&view, &color.map(|c| f32::from(c) / 255.0));
    }
    Ok(())
}

fn fill_vulkan(vulkan: &Arc<Device>, image: &Image, color: [u8; 4]) -> Result<()> {
    let color = vk::ClearColorValue {
        float32: color.map(|c| f32::from(c) / 255.0),
    };
    let range = vk::ImageSubresourceRange::default()
        .aspect_mask(vk::ImageAspectFlags::COLOR)
        .level_count(1)
        .layer_count(1);
    let mut commands = Commands::new(vulkan)?;
    commands.submit(|commands| unsafe {
        let layout = vk::ImageLayout::GENERAL;
        vulkan
            .raw
            .cmd_clear_color_image(commands, image.raw, layout, &color, &[range]);
        Ok(())
    })?;
    commands.wait()
}

fn read_d3d11(
    d3d11: &ID3D11Device,
    context: &ID3D11DeviceContext,
    texture: &ID3D11Texture2D,
) -> Result<Vec<u8>> {
    let mut desc = D3D11_TEXTURE2D_DESC::default();
    let mut staging = None;
    let mut pixels = Vec::new();
    unsafe {
        texture.GetDesc(&mut desc);
        desc.Usage = D3D11_USAGE_STAGING;
        desc.BindFlags = 0;
        desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
        desc.MiscFlags = 0;
        d3d11.CreateTexture2D(&desc, None, Some(&mut staging))?;
        let staging: ID3D11Texture2D = staging.ok_or("no staging texture")?;
        context.CopyResource(&staging, texture);
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        context.Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))?;
        for y in 0..desc.Height {
            let row = mapped
                .pData
                .cast::<u8>()
                .add((y * mapped.RowPitch) as usize);
            pixels.extend_from_slice(std::slice::from_raw_parts(row, desc.Width as usize * 4));
        }
        context.Unmap(&staging, 0);
    }
    Ok(pixels)
}

fn expect(place: &str, pixels: &[u8], color: [u8; 4]) -> Result<()> {
    let pixels = pixels.as_chunks::<4>().0;
    match pixels.iter().position(|&pixel| pixel != color) {
        None if !pixels.is_empty() => Ok(()),
        Some(i) => Err(format!("pixel {i} {place} is {:?}, not {color:?}", pixels[i]).into()),
        None => Err(format!("no pixels {place}").into()),
    }
}
