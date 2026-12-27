//! The log file: `$ACVK_HOOK_LOG`, or `acvk-hook.log` next to the DLL. Every line is written at
//! once, so the log is complete even if the app crashes.

use std::fs::File;
use std::io::Write;
use std::path::PathBuf;
use std::sync::{Mutex, PoisonError};

use windows::Win32::Foundation::{HMODULE, MAX_PATH};
use windows::Win32::System::LibraryLoader::GetModuleFileNameW;

static FILE: Mutex<Option<File>> = Mutex::new(None);

pub fn open(module: HMODULE) {
    let path =
        std::env::var_os("ACVK_HOOK_LOG").map_or_else(|| default_path(module), PathBuf::from);
    // Without a log there is nowhere to report the error.
    *FILE.lock().unwrap_or_else(PoisonError::into_inner) = File::create(path).ok();
}

/// The path of a module.
pub fn path(module: HMODULE) -> PathBuf {
    let mut buffer = [0; MAX_PATH as usize];
    let length = unsafe { GetModuleFileNameW(Some(module), &mut buffer) } as usize;
    PathBuf::from(String::from_utf16_lossy(&buffer[..length]))
}

fn default_path(module: HMODULE) -> PathBuf {
    path(module).with_file_name("acvk-hook.log")
}

pub fn file_name(module: HMODULE) -> String {
    let path = path(module);
    let name = path.file_name().unwrap_or_default();
    name.to_string_lossy().into_owned()
}

pub fn write(line: &str) {
    write_to(
        &mut FILE.lock().unwrap_or_else(PoisonError::into_inner),
        line,
    );
}

/// For process exit, where a killed thread may still hold the lock.
pub fn try_write(line: &str) {
    if let Ok(mut file) = FILE.try_lock() {
        write_to(&mut file, line);
    }
}

fn write_to(file: &mut Option<File>, line: &str) {
    if let Some(file) = file {
        let _ = file.write_all(format!("{line}\n").as_bytes());
    }
}

#[macro_export]
macro_rules! log {
    ($($argument:tt)*) => { $crate::log::write(&format!($($argument)*)) };
}
