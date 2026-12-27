//! Entry point: installs the hooks when the DLL is loaded.

use std::ffi::c_void;
use std::ptr;

use windows::Win32::Foundation::{CloseHandle, HMODULE};
use windows::Win32::System::LibraryLoader::{
    GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_PIN, GetModuleHandleExW,
};
use windows::Win32::System::SystemServices::{DLL_PROCESS_ATTACH, DLL_PROCESS_DETACH};
use windows::Win32::System::Threading::{
    CreateThread, EVENT_MODIFY_STATE, OpenEventW, SetEvent, THREAD_CREATION_FLAGS,
};
use windows::core::{BOOL, HSTRING, PCWSTR, Result};

use crate::{context, log, overlay, proxy, swapchain};

/// Runs under the loader lock, so it only starts a thread. That thread cannot run before the
/// lock is released.
#[unsafe(no_mangle)]
extern "system" fn DllMain(module: HMODULE, reason: u32, _reserved: *mut c_void) -> BOOL {
    match reason {
        DLL_PROCESS_ATTACH => {
            let thread = unsafe {
                CreateThread(
                    None,
                    0,
                    Some(start),
                    Some(module.0),
                    THREAD_CREATION_FLAGS(0),
                    None,
                )
            };
            match thread {
                Ok(thread) => {
                    let _ = unsafe { CloseHandle(thread) };
                }
                Err(_) => return false.into(),
            }
        }
        // The DLL is pinned, so this is the end of the process. Other threads are gone by now.
        DLL_PROCESS_DETACH => log::try_write(&format!("exit: {} presents", swapchain::presents())),
        _ => {}
    }
    true.into()
}

unsafe extern "system" fn start(module: *mut c_void) -> u32 {
    let module = HMODULE(module);
    log::open(module);
    log!("acvk-hook {} loaded", env!("CARGO_PKG_VERSION"));
    log_panics();
    // The game itself loads us under this name.
    let in_ac = log::file_name(module).eq_ignore_ascii_case(proxy::NAME);
    overlay::configure();
    context::configure(in_ac);
    if let Err(error) = pin() {
        log!("hooks: failed: {error}");
    } else if in_ac {
        // The game and CSP are only starting, and CSP is about to hook D3D11 as well.
        log!("hooks: waiting for the game's first call");
        proxy::expect_call();
    } else {
        install();
    }
    // Also after a failure: the app should run, with or without hooks.
    signal_ready();
    0
}

/// The app has no console that would show them.
fn log_panics() {
    std::panic::set_hook(Box::new(|panic| log!("{panic}")));
}

pub fn install() {
    match swapchain::install() {
        Ok(()) => log!("hooks: installed"),
        Err(error) => log!("hooks: failed: {error}"),
    }
}

/// Unloading the DLL would leave hooks that point nowhere.
fn pin() -> Result<()> {
    let mut module = HMODULE::default();
    let address = PCWSTR(ptr::from_ref(&PINNED).cast());
    static PINNED: u16 = 0;
    unsafe {
        GetModuleHandleExW(
            GET_MODULE_HANDLE_EX_FLAG_PIN | GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS,
            address,
            &mut module,
        )
    }
}

/// Tells `acvk-inject` that the app may start. The event exists only if it loaded us.
fn signal_ready() {
    let name = HSTRING::from(format!("acvk-hook-ready-{}", std::process::id()));
    unsafe {
        if let Ok(event) = OpenEventW(EVENT_MODIFY_STATE, false, &name) {
            if let Err(error) = SetEvent(event) {
                log!("ready event: {error}");
            }
            let _ = CloseHandle(event);
        }
    }
}
