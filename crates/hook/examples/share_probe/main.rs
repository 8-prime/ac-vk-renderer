//! Reports which ways of sharing a texture between D3D11 and Vulkan work on this system. Each
//! check fills a texture on one side and reads it back on the other.

#[cfg(windows)]
mod probe;

#[cfg(windows)]
fn main() {
    if let Err(error) = probe::run() {
        eprintln!("error: {error}");
        std::process::exit(1);
    }
}

#[cfg(not(windows))]
fn main() {
    eprintln!("This is a Windows program. scripts/test-wine.sh runs it.");
    std::process::exit(2);
}
