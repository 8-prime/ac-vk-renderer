//! Compiles the GLSL shaders to SPIR-V with `glslc`.

use std::path::PathBuf;
use std::process::Command;
use std::{env, fs};

fn main() {
    println!("cargo::rerun-if-changed=shaders");
    let out = PathBuf::from(env::var_os("OUT_DIR").expect("OUT_DIR"));
    for entry in fs::read_dir("shaders").expect("read shaders") {
        let source = entry.expect("read shaders").path();
        if source.extension().is_some_and(|e| e == "glsl") {
            // Included by others.
            continue;
        }
        let name = source.file_name().expect("file name").to_string_lossy();
        let status = Command::new("glslc")
            .args(["--target-env=vulkan1.3", "-Werror", "-O", "-o"])
            .arg(out.join(format!("{name}.spv")))
            .arg(&source)
            .status()
            .expect("run glslc");
        assert!(status.success(), "glslc failed for {}", source.display());
    }
}
