//! The state of the game from its own draws, so that nothing else has to be installed.

use std::io::Read;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Instant;

use acvk_content::parts::{MeshSize, Parts};
use acvk_state::{Look, Name, State};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Shell::{FOLDERID_Documents, KF_FLAG_DEFAULT, SHGetKnownFolderPath};
use windows::core::{HSTRING, Interface};

use crate::source::Source;
use crate::telemetry::Telemetry;
use crate::watcher::{Draw, Watcher};
use crate::{constants, log, session};

static ACTIVE: AtomicBool = AtomicBool::new(false);
static GAME: Mutex<Option<Game>> = Mutex::new(None);

struct Game {
    /// Gives the watcher when the cars are read.
    loading: Receiver<Watcher>,
    watcher: Option<Watcher>,
    telemetry: Telemetry,
    /// That of the last draw on the screen which the watcher has got, see `constants::bound_camera`.
    camera: Option<(usize, u64)>,
    /// The frame that is done.
    finished: Option<u32>,
    latest: Option<State>,
}

/// Whether the Custom Shaders Patch is loaded: the `dwrite.dll` beside the game.
pub fn has_csp() -> bool {
    let path = std::env::current_exe().unwrap_or_default();
    let path = path.with_file_name("dwrite.dll");
    let Some(file) = std::fs::File::open(&path).ok().and_then(|mut file| {
        let mut start = Vec::new();
        file.by_ref().take(4096).read_to_end(&mut start).ok()?;
        signature(&start)
    }) else {
        return false;
    };
    // Wine may use this path for its own DLL, so the name is not enough.
    [HSTRING::from(path.as_path()), HSTRING::from("dwrite.dll")]
        .iter()
        .filter_map(|name| unsafe { GetModuleHandleW(name) }.ok())
        .any(|module| {
            // The headers of a loaded module are the start of its memory, which has at least a page.
            let start = unsafe { std::slice::from_raw_parts(module.0.cast::<u8>(), 4096) };
            signature(start) == Some(file)
        })
}

/// The time stamp and the size of a DLL, from its headers.
fn signature(start: &[u8]) -> Option<(u32, u32)> {
    let number = |at: usize| {
        let bytes = start.get(at..at + 4)?;
        Some(u32::from_le_bytes(bytes.try_into().ok()?))
    };
    let header = number(0x3c)? as usize;
    Some((number(header + 8)?, number(header + 80)?))
}

/// To be called before the hooks are installed, and before the game loads its cars.
pub fn start() {
    let looks = cars();
    for (i, look) in looks.iter().enumerate() {
        log!("game: car {i} is {:?} {:?}", look.id, look.skin);
    }
    let (sender, loading) = channel();
    std::thread::spawn(move || {
        let start = Instant::now();
        let watcher = Watcher::new(read_parts(looks));
        log!("game: read the cars in {} ms", start.elapsed().as_millis());
        // Fails only if the game is over.
        let _ = sender.send(watcher);
    });
    *GAME.lock().unwrap_or_else(PoisonError::into_inner) = Some(Game {
        loading,
        watcher: None,
        telemetry: Telemetry::default(),
        camera: None,
        finished: None,
        latest: None,
    });
    constants::watch();
    ACTIVE.store(true, Ordering::Relaxed);
}

pub fn is_active() -> bool {
    ACTIVE.load(Ordering::Relaxed)
}

/// The cars of the session. Without any, there is never a state, and the game keeps its own picture.
fn cars() -> Vec<Look> {
    race().map_or_else(Vec::new, |race| session::cars(&race))
}

/// The file that tells the game what to start.
pub fn race() -> Option<String> {
    let path = documents()?.join("Assetto Corsa\\cfg\\race.ini");
    let race = std::fs::read(&path);
    let race = race.map_err(|error| log!("game: {}: {error}", path.display()));
    Some(String::from_utf8_lossy(&race.ok()?).into_owned())
}

fn documents() -> Option<PathBuf> {
    let path = unsafe { SHGetKnownFolderPath(&FOLDERID_Documents, KF_FLAG_DEFAULT, None) };
    let path = path
        .map_err(|error| log!("game: no documents: {error}"))
        .ok()?;
    let text = unsafe { path.to_string() };
    unsafe { CoTaskMemFree(Some(path.as_ptr().cast())) };
    text.ok().map(PathBuf::from)
}

fn read_parts(looks: Vec<Look>) -> Vec<(Look, Option<Arc<Parts>>)> {
    let directory = std::env::current_exe().unwrap_or_default();
    let directory = directory.with_file_name("content").join("cars");
    let mut known: Vec<(Name, Option<Arc<Parts>>)> = Vec::new();
    let mut cars = Vec::new();
    for look in looks {
        let parts = match known.iter().find(|(id, _)| *id == look.id) {
            Some((_, parts)) => parts.clone(),
            None => {
                let id = look.id.as_str().unwrap_or_default();
                let mut lines = Vec::new();
                let read = || Parts::read(&directory.join(id), &mut lines);
                let parts = catch_unwind(AssertUnwindSafe(read));
                let parts = parts.unwrap_or_else(|_| Err("a panic".into()));
                lines.iter().for_each(|line| log!("game: {line}"));
                // It is not found in the draws then.
                let parts = parts.map_err(|error| log!("game: car {id:?}: left out: {error}"));
                let parts = parts.ok().map(Arc::new);
                known.push((look.id, parts.clone()));
                parts
            }
        };
        cars.push((look, parts));
    }
    cars
}

fn with<R>(action: impl FnOnce(&mut Game) -> R) -> Option<R> {
    let mut game = GAME.lock().unwrap_or_else(PoisonError::into_inner);
    game.as_mut().map(action)
}

/// To be called with each draw of the scene. `on_screen`: into a target of the size of the screen.
pub unsafe fn on_draw(context: &ID3D11DeviceContext, indices: u32, on_screen: bool) {
    with(|game| {
        if game.watcher.is_none() {
            game.watcher = game.loading.try_recv().ok();
        }
        let Some(watcher) = &mut game.watcher else {
            return;
        };
        let Some((buffer, bytes)) = (unsafe { vertices(context) }) else {
            return;
        };
        let mesh = MeshSize { indices, bytes };
        // Most draws are those of the track, all with one camera.
        if !watcher.knows(&mesh) {
            if !on_screen {
                return;
            }
            let camera = unsafe { constants::bound_camera(context) };
            let last = std::mem::replace(&mut game.camera, camera);
            if camera.is_some() && camera == last {
                return watcher.draw_other();
            }
        } else if on_screen {
            game.camera = unsafe { constants::bound_camera(context) };
        }
        watcher.draw(&Draw {
            on_screen,
            mesh,
            buffer,
            constants: unsafe { constants::bound(context) },
        });
    });
}

/// The address and the size of the vertex buffer.
pub unsafe fn vertices(context: &ID3D11DeviceContext) -> Option<(usize, u32)> {
    let mut buffer: Option<ID3D11Buffer> = None;
    unsafe { context.IAGetVertexBuffers(0, 1, Some(&mut buffer), None, None) };
    let buffer = buffer?;
    let mut desc = D3D11_BUFFER_DESC::default();
    unsafe { buffer.GetDesc(&mut desc) };
    Some((buffer.as_raw() as usize, desc.ByteWidth))
}

/// To be called when the scene of a frame is drawn. Only the first call for a frame counts.
pub fn finish(frame: u32) {
    with(|game| {
        if game.finished.replace(frame) == Some(frame) {
            return;
        }
        let Some(watcher) = &mut game.watcher else {
            return;
        };
        game.camera = None;
        let hints = game.telemetry.hints();
        let state = constants::with_vertex_buffers(|b| watcher.finish(frame, b, &hints));
        // The camera alone is not enough: there it is while the game still loads.
        let state = state.filter(|state| game.latest.is_some() || any_car(state));
        if let Some(state) = state {
            if game.latest.is_none() {
                log!("game: the first state is that of frame {frame}");
            }
            game.latest = Some(state);
        }
    });
}

fn any_car(state: &State) -> bool {
    state.cars.iter().any(|car| car.is_present())
}

/// The states that `finish` makes.
pub struct Draws;

impl Source for Draws {
    fn read(&mut self) -> Option<State> {
        with(|game| game.latest.clone())?
    }
}
