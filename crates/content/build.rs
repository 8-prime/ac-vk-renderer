//! Links the C++ library that meshoptimizer needs into the hook DLL. The game does not have MinGW's
//! libstdc++-6.dll, and the linker prefers that one unless it finds only the static library.

use std::path::PathBuf;
use std::process::Command;
use std::{env, fs};

fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    let is = |name: &str, value: &str| env::var(name).is_ok_and(|v| v == value);
    if !is("CARGO_CFG_TARGET_OS", "windows") || !is("CARGO_CFG_TARGET_ENV", "gnu") {
        return;
    }
    // On Windows itself, the compiler has no prefix.
    let library = ["x86_64-w64-mingw32-g++", "g++"].iter().find_map(|gcc| {
        let output = Command::new(gcc)
            .arg("-print-file-name=libstdc++.a")
            .output()
            .ok()?;
        let path = PathBuf::from(String::from_utf8(output.stdout).ok()?.trim());
        path.is_absolute().then_some(path)
    });
    let library = library.expect("MinGW's g++ with libstdc++.a");
    let out = PathBuf::from(env::var_os("OUT_DIR").expect("OUT_DIR"));
    fs::copy(library, out.join("libstdc++.a")).expect("copy libstdc++.a");
    println!("cargo::rustc-link-search=native={}", out.display());
}
