//! Helpers for the end-to-end tests. `scripts/test-wine.sh` provides the environment.

pub mod ui;

use std::env;
use std::fs::{self, File};
use std::io::BufReader;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

/// An 8-bit RGB image.
#[derive(Clone, PartialEq, Eq)]
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub rgb: Vec<u8>,
}

impl Image {
    pub fn load(path: &Path) -> Self {
        let file = File::open(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        let mut decoder = png::Decoder::new(BufReader::new(file));
        decoder.set_transformations(png::Transformations::normalize_to_color8());
        let mut reader = decoder.read_info().expect("PNG header");
        let mut data = vec![0; reader.output_buffer_size().expect("PNG size")];
        let info = reader.next_frame(&mut data).expect("PNG data");
        data.truncate(info.buffer_size());
        let rgb = match info.color_type {
            png::ColorType::Rgb => data,
            png::ColorType::Rgba => data
                .as_chunks::<4>()
                .0
                .iter()
                .flat_map(|p| [p[0], p[1], p[2]])
                .collect(),
            png::ColorType::Grayscale => data.iter().flat_map(|&v| [v; 3]).collect(),
            other => panic!("{}: unsupported colour type {other:?}", path.display()),
        };
        Self {
            width: info.width,
            height: info.height,
            rgb,
        }
    }

    pub fn pixel(&self, x: u32, y: u32) -> [u8; 3] {
        assert!(x < self.width && y < self.height);
        let start = (y * self.width + x) as usize * 3;
        [self.rgb[start], self.rgb[start + 1], self.rgb[start + 2]]
    }

    /// Number of pixels that differ. Images of different sizes differ everywhere.
    pub fn difference(&self, other: &Self) -> usize {
        if (self.width, self.height) != (other.width, other.height) {
            return self.rgb.len() / 3;
        }
        let (a, b) = (self.rgb.as_chunks::<3>().0, other.rgb.as_chunks::<3>().0);
        a.iter().zip(b).filter(|(a, b)| a != b).count()
    }

    /// Checks a pixel, allowing for rounding of one step per channel.
    #[track_caller]
    pub fn expect(&self, what: &str, (x, y): (u32, u32), color: [u8; 3]) {
        let actual = self.pixel(x, y);
        let close = actual.iter().zip(color).all(|(&a, b)| a.abs_diff(b) <= 1);
        assert!(
            close,
            "{what} at {x},{y}: expected {color:?}, got {actual:?}"
        );
    }

    /// Reads the binary frame counter that the app draws in the top right corner.
    pub fn frame_counter(&self) -> u32 {
        (0..16)
            .map(|bit| match self.pixel(self.width - 26 - bit * 12, 26) {
                [255, 255, 255] => 1 << bit,
                [0, 0, 0] => 0,
                other => panic!("no frame counter: bit {bit} is {other:?}"),
            })
            .sum()
    }
}

/// A run of the test app, with its own empty output directory.
pub struct App {
    child: Child,
    dir: PathBuf,
}

impl App {
    pub fn start(name: &str, args: &str) -> Self {
        Self::launch(name, args, None)
    }

    fn launch(name: &str, args: &str, hook: Option<&[(&str, &str)]>) -> Self {
        let variable = |name| env::var_os(name).expect("run this through scripts/test-wine.sh");
        let dir = Path::new(&variable("ACVK_OUT")).join(name);
        if dir.exists() {
            fs::remove_dir_all(&dir).expect("clear the output directory");
        }
        fs::create_dir_all(&dir).expect("create the output directory");
        let mut command = Command::new("wine");
        if let Some(settings) = hook {
            command
                .envs(settings.iter().copied())
                .arg(variable("ACVK_INJECT"))
                .arg(windows_path(Path::new(&variable("ACVK_HOOK"))))
                .env("ACVK_HOOK_LOG", windows_path(&dir.join("hook.log")));
        }
        // A path of this side, as the tests use the variable themselves.
        if let Some(cache) = env::var_os("ACVK_CACHE") {
            let cache = std::path::absolute(cache).expect("a path");
            command.env("ACVK_CACHE", windows_path(&cache));
        }
        let child = command
            .arg(variable("ACVK_APP"))
            .args(args.split_whitespace())
            .arg("--capture")
            .arg(windows_path(&dir))
            .stdin(Stdio::null())
            .stdout(File::create(dir.join("stdout.txt")).expect("create stdout.txt"))
            .stderr(File::create(dir.join("stderr.txt")).expect("create stderr.txt"))
            .spawn()
            .expect("start wine");
        Self { child, dir }
    }

    /// Runs the app to its end and checks that it exited cleanly on the expected driver.
    pub fn run(name: &str, args: &str) -> Self {
        let mut app = Self::start(name, args);
        app.finish();
        app
    }

    /// Like `run`, with the hook DLL loaded into the app.
    pub fn run_hooked(name: &str, args: &str) -> Self {
        Self::run_hooked_with(name, args, &[])
    }

    /// Like `run_hooked`, with environment variables for the DLL.
    pub fn run_hooked_with(name: &str, args: &str, settings: &[(&str, &str)]) -> Self {
        let mut app = Self::start_hooked_with(name, args, settings);
        app.finish();
        app
    }

    pub fn start_hooked_with(name: &str, args: &str, settings: &[(&str, &str)]) -> Self {
        Self::launch(name, args, Some(settings))
    }

    pub fn finish(&mut self) {
        let status = self.child.wait().expect("wait for wine");
        let output = self.output();
        let errors = fs::read_to_string(self.dir.join("stderr.txt")).unwrap_or_default();
        assert!(status.success(), "{status}\n{output}\n{errors}");
        assert!(output.contains("exit: clean"), "{output}\n{errors}");
        assert!(output.contains("dxvk: yes"), "not DXVK:\n{output}");
        let driver = env::var("ACVK_EXPECT_ADAPTER").unwrap_or("llvmpipe".into());
        let adapter = output.lines().find_map(|l| l.strip_prefix("adapter: "));
        let adapter = adapter.expect("the app prints its adapter");
        assert!(adapter.contains(&driver), "wrong driver: {adapter}");
        println!("ran on DXVK, {adapter}");
    }

    /// Ends an app that would go on. Killing Wine's loader alone leaves the app behind it, whose state others would see.
    pub fn stop(mut self) {
        let end = Command::new("wine")
            .args(["taskkill", "/F", "/IM", "acvk-test-app.exe"])
            .stdout(Stdio::null())
            .status();
        assert!(end.expect("run wine").success(), "taskkill failed");
        self.child.wait().expect("wait for wine");
    }

    pub fn is_running(&mut self) -> bool {
        self.child.try_wait().expect("query wine").is_none()
    }

    pub fn output(&self) -> String {
        fs::read_to_string(self.dir.join("stdout.txt")).expect("read stdout.txt")
    }

    pub fn hook_log(&self) -> String {
        fs::read_to_string(self.dir.join("hook.log")).expect("read hook.log")
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn frame(&self, frame: u32) -> Image {
        Image::load(&self.dir.join(format!("frame-{frame:04}.png")))
    }
}

impl Drop for App {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Wine maps drive Z: to the root directory.
pub fn windows_path(path: &Path) -> String {
    format!("Z:{}", path.display())
}

/// Takes a picture of the top left corner of the X screen.
pub fn screenshot(path: &Path, width: u32, height: u32) -> Image {
    let status = Command::new("import")
        .args(["-window", "root", "-crop", &format!("{width}x{height}+0+0")])
        .args(["+repage", "-depth", "8"])
        .arg(path)
        .status()
        .expect("start import");
    assert!(status.success(), "import: {status}");
    Image::load(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn difference_counts_pixels() {
        let image = |rgb: &[u8]| Image {
            width: 2,
            height: 1,
            rgb: rgb.to_vec(),
        };
        let a = image(&[1, 2, 3, 4, 5, 6]);
        assert_eq!(a.difference(&a), 0);
        assert_eq!(a.difference(&image(&[1, 2, 3, 0, 0, 6])), 1);
        assert_eq!(a.pixel(1, 0), [4, 5, 6]);
    }
}
