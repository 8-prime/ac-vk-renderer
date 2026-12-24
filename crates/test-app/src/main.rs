#[cfg(windows)]
mod app;
#[cfg(windows)]
mod gpu;
#[cfg(windows)]
mod window;

#[cfg(windows)]
fn main() -> std::process::ExitCode {
    use acvk_test_app::options::{Options, USAGE};

    let options = match Options::parse(std::env::args().skip(1)) {
        Ok(options) => options,
        Err(message) => {
            eprintln!("{message}\n{USAGE}");
            return 2.into();
        }
    };
    match app::run(&options) {
        Ok(()) => {
            println!("exit: clean");
            0.into()
        }
        Err(error) => {
            eprintln!("error: {error}");
            1.into()
        }
    }
}

#[cfg(not(windows))]
fn main() {
    eprintln!("The test app is a Windows program. See scripts/run-app.sh.");
    std::process::exit(2);
}
