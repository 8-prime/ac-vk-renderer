//! Hooks for `IDXGISwapChain::Present`, `Present1`, `GetBuffer` and `ResizeBuffers`.

use std::ffi::c_void;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

use windows::Win32::Foundation::HMODULE;
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, WINDOW_EX_STYLE, WS_POPUP,
};
use windows::core::{Error, GUID, HRESULT, IUnknown, Interface, Result, w};

use crate::times::{self, Part};
use crate::vtable::{Original, outermost};
use crate::{context, log, overlay, picture};

type Present = unsafe extern "system" fn(*mut c_void, u32, DXGI_PRESENT) -> HRESULT;
type Present1 = unsafe extern "system" fn(
    *mut c_void,
    u32,
    DXGI_PRESENT,
    *const DXGI_PRESENT_PARAMETERS,
) -> HRESULT;
type GetBuffer =
    unsafe extern "system" fn(*mut c_void, u32, *const GUID, *mut *mut c_void) -> HRESULT;
type ResizeBuffers =
    unsafe extern "system" fn(*mut c_void, u32, u32, u32, DXGI_FORMAT, u32) -> HRESULT;

static PRESENT: Original<Present> = Original::new();
static PRESENT1: Original<Present1> = Original::new();
static GET_BUFFER: Original<GetBuffer> = Original::new();
static RESIZE_BUFFERS: Original<ResizeBuffers> = Original::new();

static PRESENTS: AtomicU64 = AtomicU64::new(0);
/// The swapchain whose details are in the log. Zero after a resize.
static DESCRIBED: AtomicUsize = AtomicUsize::new(0);

/// Number of frames the app has presented.
pub fn presents() -> u64 {
    PRESENTS.load(Ordering::Relaxed)
}

/// Finds the functions through a swapchain of our own, and patches them for all swapchains.
pub fn install() -> Result<()> {
    unsafe {
        let window = CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            w!("STATIC"),
            None,
            WS_POPUP,
            0,
            0,
            16,
            16,
            None,
            None,
            None,
            None,
        )?;
        let desc = DXGI_SWAP_CHAIN_DESC {
            BufferDesc: DXGI_MODE_DESC {
                Width: 16,
                Height: 16,
                Format: DXGI_FORMAT_R8G8B8A8_UNORM,
                ..Default::default()
            },
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
            BufferCount: 1,
            OutputWindow: window,
            Windowed: true.into(),
            SwapEffect: DXGI_SWAP_EFFECT_DISCARD,
            Flags: 0,
        };
        let result = create(&desc).and_then(|(swapchain, device_context)| {
            context::patch(&device_context)?;
            patch(&swapchain)
        });
        let _ = DestroyWindow(window);
        result
    }
}

/// Not with `D3D11CreateDeviceAndSwapChain`: CSP hooks that function, takes what it creates for the
/// game's own, and crashes if a result is not asked for.
unsafe fn create(desc: &DXGI_SWAP_CHAIN_DESC) -> Result<(IDXGISwapChain, ID3D11DeviceContext)> {
    unsafe {
        let (mut device, mut level, mut context) = (None, Default::default(), None);
        D3D11CreateDevice(
            None,
            D3D_DRIVER_TYPE_HARDWARE,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_FLAG(0),
            None,
            D3D11_SDK_VERSION,
            Some(&mut device),
            Some(&mut level),
            Some(&mut context),
        )?;
        let device: ID3D11Device = device.ok_or_else(Error::empty)?;
        let factory: IDXGIFactory = device.cast::<IDXGIDevice>()?.GetAdapter()?.GetParent()?;
        let mut swapchain = None;
        factory
            .CreateSwapChain(&device, desc, &mut swapchain)
            .ok()?;
        Ok((
            swapchain.ok_or_else(Error::empty)?,
            context.ok_or_else(Error::empty)?,
        ))
    }
}

unsafe fn patch(swapchain: &IDXGISwapChain) -> Result<()> {
    let swapchain1: IDXGISwapChain1 = swapchain.cast()?;
    let (vtable, vtable1) = (swapchain.vtable(), swapchain1.vtable());
    unsafe {
        GET_BUFFER.patch(&vtable.GetBuffer, get_buffer)?;
        RESIZE_BUFFERS.patch(&vtable.ResizeBuffers, resize_buffers)?;
        PRESENT1.patch(&vtable1.Present1, present1)?;
        PRESENT.patch(&vtable.Present, present)
    }
}

unsafe extern "system" fn present(
    this: *mut c_void,
    interval: u32,
    flags: DXGI_PRESENT,
) -> HRESULT {
    let original = || unsafe { PRESENT.get()(this, interval, flags) };
    outermost(
        || {
            unsafe { on_present("Present", this, interval, flags) };
            let result = times::measure(Part::Present, original);
            after_present(flags);
            result
        },
        original,
    )
}

unsafe extern "system" fn present1(
    this: *mut c_void,
    interval: u32,
    flags: DXGI_PRESENT,
    parameters: *const DXGI_PRESENT_PARAMETERS,
) -> HRESULT {
    let original = || unsafe { PRESENT1.get()(this, interval, flags, parameters) };
    outermost(
        || {
            unsafe { on_present("Present1", this, interval, flags) };
            let result = times::measure(Part::Present, original);
            after_present(flags);
            result
        },
        original,
    )
}

/// The app needs the backbuffer before it can draw to it, so this is where we learn about it in
/// time for the first frame.
unsafe extern "system" fn get_buffer(
    this: *mut c_void,
    index: u32,
    interface: *const GUID,
    out: *mut *mut c_void,
) -> HRESULT {
    let original = || unsafe { GET_BUFFER.get()(this, index, interface, out) };
    outermost(
        || {
            let result = original();
            // D3D11 apps can only draw to buffer 0.
            if result.is_ok()
                && index == 0
                && let Some(buffer) = unsafe { IUnknown::from_raw_borrowed(&*out) }
                && let Ok(texture) = buffer.cast()
            {
                context::set_backbuffer(&texture);
            }
            result
        },
        original,
    )
}

unsafe extern "system" fn resize_buffers(
    this: *mut c_void,
    count: u32,
    width: u32,
    height: u32,
    format: DXGI_FORMAT,
    flags: u32,
) -> HRESULT {
    let result = unsafe { RESIZE_BUFFERS.get()(this, count, width, height, format, flags) };
    DESCRIBED.store(0, Ordering::Relaxed);
    context::forget_backbuffer();
    log!(
        "ResizeBuffers after {} presents: {width}x{height}, {count} buffers, format {}, \
         flags {flags:#x}: {result:?}",
        presents(),
        format.0,
    );
    result
}

unsafe fn on_present(function: &str, this: *mut c_void, interval: u32, flags: DXGI_PRESENT) {
    // A test call presents nothing.
    if flags.contains(DXGI_PRESENT_TEST) {
        return;
    }
    let number = PRESENTS.fetch_add(1, Ordering::Relaxed) + 1;
    // Every reference taken here is released again, or the app's `ResizeBuffers` would fail.
    let Some(swapchain) = (unsafe { IDXGISwapChain::from_raw_borrowed(&this) }) else {
        return;
    };
    if DESCRIBED.swap(this as usize, Ordering::Relaxed) != this as usize {
        log!(
            "{function} {number}: swapchain {this:p}, interval {interval}, flags {:#x}",
            flags.0
        );
        if let Err(error) = unsafe { describe(swapchain) } {
            log!("  no details: {error}");
        }
    }
    let result = unsafe { swapchain.GetBuffer(0) }.and_then(|backbuffer| {
        context::end_frame(&backbuffer, (number - 1) as u32)?;
        picture::keep(&backbuffer, number);
        Ok(())
    });
    if let Err(error) = result {
        log!("{function} {number}: {error}");
    }
}

fn after_present(flags: DXGI_PRESENT) {
    if !flags.contains(DXGI_PRESENT_TEST) {
        overlay::presented((presents() - 1) as u32);
    }
}

unsafe fn describe(swapchain: &IDXGISwapChain) -> Result<()> {
    unsafe {
        let device: ID3D11Device = swapchain.GetDevice()?;
        let adapter = device.cast::<IDXGIDevice>()?.GetAdapter()?.GetDesc()?;
        let name = String::from_utf16_lossy(&adapter.Description);
        log!(
            "  device: feature level {:#x}, flags {:#x}, adapter {}, luid {:08x}:{:08x}",
            device.GetFeatureLevel().0,
            device.GetCreationFlags(),
            name.trim_end_matches('\0'),
            adapter.AdapterLuid.HighPart,
            adapter.AdapterLuid.LowPart,
        );

        let desc = swapchain.GetDesc()?;
        log!(
            "  swapchain: {} buffers, swap effect {}, flags {:#x}, windowed {}",
            desc.BufferCount,
            desc.SwapEffect.0,
            desc.Flags,
            desc.Windowed.as_bool(),
        );

        let backbuffer: ID3D11Texture2D = swapchain.GetBuffer(0)?;
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        backbuffer.GetDesc(&mut desc);
        log!(
            "  backbuffer: {}x{}, format {}, {} samples, bind flags {:#x}",
            desc.Width,
            desc.Height,
            desc.Format.0,
            desc.SampleDesc.Count,
            desc.BindFlags,
        );
    }
    Ok(())
}
