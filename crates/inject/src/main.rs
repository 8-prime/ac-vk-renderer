//! Starts a program with the hook DLL loaded into it before its first instruction runs.

#[cfg(windows)]
mod inject;

#[cfg(windows)]
fn main() {
    let mut args = std::env::args_os().skip(1);
    let (Some(dll), Some(program)) = (args.next(), args.next()) else {
        eprintln!("usage: acvk-inject <dll> <program> [arguments]");
        std::process::exit(2);
    };
    match inject::run(dll.as_ref(), &program, args) {
        Ok(code) => std::process::exit(code),
        Err(error) => {
            eprintln!("acvk-inject: {error}");
            std::process::exit(1);
        }
    }
}

#[cfg(not(windows))]
fn main() {
    eprintln!("acvk-inject is a Windows program. See scripts/run-app.sh.");
    std::process::exit(2);
}
