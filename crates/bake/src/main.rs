//! Computes the light of a track, as the hook DLL does at the first start on it. The game then finds the file. Another
//! program can show how far it is, see docs/real-ac.md.

use std::io::{Read, Write};
use std::path::Path;
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::thread;

use acvk_content::Result;
use acvk_content::world::bake_light;
use acvk_renderer::{Device, DeviceOptions, LightVolume};

const HELP: &str = "\
Computes the light of a track ahead of the first drive on it. Nothing is computed twice.

    acvk-bake [--until-input-ends] TRACK [LAYOUT]

TRACK                its directory, in content/tracks of the game
LAYOUT               its name, for tracks that have several
--until-input-ends   stop as soon as the standard input is closed

The files are kept in $ACVK_CACHE, or in ac-vk in the user's directory for such files. The textures of trees must be
those of the game's hook: in assets beside this program, or in $ACVK_ASSETS.

Prints lines that begin with one of these words:

progress NUMBER      the part that is done, from 0 to 1. Not if the light is there already
note TEXT            for a log
ready                the light is there. The last line
none                 the track has no such light, as it has no line for the AI. The last line
error TEXT           the last line";

/// The standard input was closed.
static STOP: AtomicBool = AtomicBool::new(false);

fn main() -> ExitCode {
    let mut arguments: Vec<_> = std::env::args().skip(1).collect();
    let watched = arguments.first().is_some_and(|a| a == "--until-input-ends");
    if watched {
        arguments.remove(0);
        thread::spawn(|| {
            let mut buffer = [0; 64];
            while std::io::stdin().read(&mut buffer).is_ok_and(|n| n > 0) {}
            STOP.store(true, Ordering::Relaxed);
        });
    }
    let (track, layout) = match arguments.as_slice() {
        [track] if !track.starts_with("--") => (track, None),
        // Another program may pass on an empty name.
        [track, layout] => (track, Some(layout.as_str()).filter(|name| !name.is_empty())),
        _ => {
            say(HELP);
            return ExitCode::from(2);
        }
    };
    match bake(Path::new(track), layout) {
        Ok(there) => {
            say(if there { "ready" } else { "none" });
            ExitCode::SUCCESS
        }
        Err(error) => {
            say(&format!("error {error}").replace('\n', " "));
            ExitCode::FAILURE
        }
    }
}

/// If nobody listens any more, `STOP` ends the program, and not this.
fn say(line: &str) {
    let mut output = std::io::stdout().lock();
    let _ = writeln!(output, "{line}").and_then(|()| output.flush());
}

fn bake(track: &Path, layout: Option<&str>) -> Result<bool> {
    step_back();
    // The volume must be one that the game's renderer can use, so it depends on the graphics card.
    let device = Device::new(&DeviceOptions::default())?;
    let most = LightVolume::most_bricks(&device);
    drop(device);
    let shown = AtomicU32::new(0);
    let progress = |done: f32| {
        // Not at any other time, as that could leave half a file.
        if STOP.load(Ordering::Relaxed) {
            std::process::exit(3);
        }
        let permille = (done * 1000.0) as u32;
        if shown.fetch_max(permille, Ordering::Relaxed) < permille {
            say(&format!("progress {done:.3}"));
        }
    };
    let (there, notes) = bake_light(track, layout, most, &progress)?;
    notes.iter().for_each(|line| say(&format!("note {line}")));
    Ok(there)
}

/// Leaves some of the processor to everything else.
fn step_back() {
    let threads = thread::available_parallelism().map_or(1, usize::from);
    acvk_content::use_threads(threads.saturating_sub(2).max(threads.div_ceil(2)));
    #[cfg(windows)]
    {
        use windows::Win32::System::Threading::{
            BELOW_NORMAL_PRIORITY_CLASS, GetCurrentProcess, SetPriorityClass,
        };
        // It only works faster than it should without this.
        let _ = unsafe { SetPriorityClass(GetCurrentProcess(), BELOW_NORMAL_PRIORITY_CLASS) };
    }
}
