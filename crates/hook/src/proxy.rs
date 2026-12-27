//! Lets the DLL stand in for `dinput8.dll`, from which `acs.exe` imports a single function. Beside
//! the game under that name, it is loaded without `acvk-inject`. Wine needs `dinput8=n,b` for it.

use std::ffi::c_void;
use std::os::windows::ffi::OsStrExt;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

use windows::Win32::Foundation::E_FAIL;
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows::core::{GUID, HRESULT, PCWSTR, s};

use crate::{dll, log};

type Create = unsafe extern "system" fn(
    *mut c_void,
    u32,
    *const GUID,
    *mut *mut c_void,
    *mut c_void,
) -> HRESULT;

pub const NAME: &str = "dinput8.dll";

/// The hooks are still to be installed.
static WAITING: AtomicBool = AtomicBool::new(false);

/// Installs the hooks with the next call of the game. They also apply to objects that it has by then.
pub fn expect_call() {
    WAITING.store(true, Ordering::Release);
}

/// Passes the call on to the system's own DLL.
#[unsafe(no_mangle)]
unsafe extern "system" fn DirectInput8Create(
    instance: *mut c_void,
    version: u32,
    interface: *const GUID,
    out: *mut *mut c_void,
    outer: *mut c_void,
) -> HRESULT {
    if WAITING.swap(false, Ordering::AcqRel) {
        dll::install();
    }
    static CREATE: OnceLock<Option<Create>> = OnceLock::new();
    match CREATE.get_or_init(|| unsafe { find() }) {
        Some(create) => unsafe { create(instance, version, interface, out, outer) },
        None => E_FAIL,
    }
}

unsafe fn find() -> Option<Create> {
    // The full path, as the name alone would find us again.
    let mut path = std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\windows".into());
    path.push("\\system32\\dinput8.dll");
    let wide: Vec<u16> = path.encode_wide().chain([0]).collect();
    let function = unsafe { LoadLibraryW(PCWSTR(wide.as_ptr())) }
        .map(|module| unsafe { GetProcAddress(module, s!("DirectInput8Create")) });
    match function {
        Ok(Some(function)) if function as usize != DirectInput8Create as *const () as usize => {
            // `Create` is the documented type of this function.
            Some(unsafe {
                std::mem::transmute::<unsafe extern "system" fn() -> isize, Create>(function)
            })
        }
        other => {
            log!(
                "dinput8: {} has no function to pass calls on to: {other:?}",
                path.display()
            );
            None
        }
    }
}
