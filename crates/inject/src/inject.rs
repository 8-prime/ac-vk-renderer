use std::error::Error;
use std::ffi::{OsStr, OsString};
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::{Child, Command};

use windows::Win32::Foundation::{HANDLE, WAIT_OBJECT_0};
use windows::Win32::System::Diagnostics::Debug::WriteProcessMemory;
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, TH32CS_SNAPTHREAD, THREADENTRY32, Thread32First, Thread32Next,
};
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows::Win32::System::Memory::{MEM_COMMIT, MEM_RESERVE, PAGE_READWRITE, VirtualAllocEx};
use windows::Win32::System::Threading::{
    CREATE_SUSPENDED, CreateEventW, CreateRemoteThread, GetExitCodeThread, OpenThread,
    ResumeThread, THREAD_SUSPEND_RESUME, WaitForMultipleObjects,
};
use windows::core::{HSTRING, s, w};

type Result<T> = std::result::Result<T, Box<dyn Error>>;

const TIMEOUT_MS: u32 = 60_000;

/// Runs the program to its end and returns its exit code.
pub fn run(dll: &Path, program: &OsStr, args: impl Iterator<Item = OsString>) -> Result<i32> {
    let dll = std::path::absolute(dll)?;
    if !dll.is_file() {
        return Err(format!("no such file: {}", dll.display()).into());
    }
    let mut child = Command::new(program)
        .args(args)
        .creation_flags(CREATE_SUSPENDED.0)
        .spawn()
        .map_err(|error| format!("{}: {error}", program.display()))?;
    if let Err(error) = load(&child, &dll).and_then(|()| resume(child.id())) {
        let _ = child.kill();
        return Err(error);
    }
    Ok(child.wait()?.code().unwrap_or(1))
}

/// Loads the DLL and waits until its hooks are in place.
fn load(child: &Child, dll: &Path) -> Result<()> {
    let process = HANDLE(child.as_raw_handle());
    // The DLL signals this event; see `signal_ready` in the hook crate.
    let name = HSTRING::from(format!("acvk-hook-ready-{}", child.id()));
    let path: Vec<u16> = dll.as_os_str().encode_wide().chain([0]).collect();
    unsafe {
        let ready = CreateEventW(None, true, false, &name)?;
        let _ready = OwnedHandle::from_raw_handle(ready.0);

        // The few bytes for the path are left allocated in the program.
        let size = size_of_val(&path[..]);
        let remote_path = VirtualAllocEx(
            process,
            None,
            size,
            MEM_RESERVE | MEM_COMMIT,
            PAGE_READWRITE,
        );
        if remote_path.is_null() {
            return Err(windows::core::Error::from_thread().into());
        }
        WriteProcessMemory(process, remote_path, path.as_ptr().cast(), size, None)?;

        // System DLLs have the same address in every process.
        let load_library =
            GetProcAddress(GetModuleHandleW(w!("kernel32.dll"))?, s!("LoadLibraryW"))
                .ok_or_else(windows::core::Error::from_thread)?;
        let thread = CreateRemoteThread(
            process,
            None,
            0,
            Some(std::mem::transmute::<
                unsafe extern "system" fn() -> isize,
                unsafe extern "system" fn(*mut std::ffi::c_void) -> u32,
            >(load_library)),
            Some(remote_path),
            0,
            None,
        )?;
        let _thread = OwnedHandle::from_raw_handle(thread.0);
        wait(thread, process, "loading the DLL")?;
        // The low half of the module handle: zero means that it did not load.
        let mut module = 0;
        GetExitCodeThread(thread, &mut module)?;
        if module == 0 {
            return Err(format!("the program could not load {}", dll.display()).into());
        }
        wait(ready, process, "installing the hooks")
    }
}

fn wait(object: HANDLE, process: HANDLE, what: &str) -> Result<()> {
    let result = unsafe { WaitForMultipleObjects(&[object, process], false, TIMEOUT_MS) };
    if result == WAIT_OBJECT_0 {
        Ok(())
    } else if result.0 == WAIT_OBJECT_0.0 + 1 {
        Err(format!("the program ended while {what}").into())
    } else {
        Err(format!("timeout or error while {what}: {:#x}", result.0).into())
    }
}

/// Resumes every thread of the process. `std` does not give access to the main thread, and
/// threads that are not suspended are not affected.
fn resume(process: u32) -> Result<()> {
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0)?;
        let _snapshot = OwnedHandle::from_raw_handle(snapshot.0);
        let mut entry = THREADENTRY32 {
            dwSize: size_of::<THREADENTRY32>() as u32,
            ..Default::default()
        };
        let mut resumed = 0;
        let mut more = Thread32First(snapshot, &mut entry);
        while more.is_ok() {
            // Opening fails for threads that have ended since the snapshot.
            if entry.th32OwnerProcessID == process
                && let Ok(thread) = OpenThread(THREAD_SUSPEND_RESUME, false, entry.th32ThreadID)
            {
                let _thread = OwnedHandle::from_raw_handle(thread.0);
                if ResumeThread(thread) == 1 {
                    resumed += 1;
                }
            }
            more = Thread32Next(snapshot, &mut entry);
        }
        if resumed == 0 {
            return Err("found no suspended thread to resume".into());
        }
    }
    Ok(())
}
