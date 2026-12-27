//! Reads the state of the game from its own memory, and takes the place of its scene. That needs no draws of
//! the game, so it need not make any: working through its scene takes it most of a frame.

use std::ffi::c_void;
use std::panic::catch_unwind;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Instant;

use acvk_state::{
    BRAKE_LIGHTS, Camera, Car, HEADLIGHTS, Joint, Label, Look, MAX_CARS, Name, PRESENT, Pose,
    Skeleton, State, Surface, TRACK_LIGHTS, Weather,
};
use glam::{Mat4, Vec3};
use windows::Win32::Graphics::Direct3D11::{ID3D11DeviceContext, ID3D11Texture2D};
use windows::Win32::Graphics::Dxgi::IDXGISwapChain;
use windows::Win32::System::Diagnostics::Debug::FlushInstructionCache;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Memory::{
    PAGE_EXECUTE_READWRITE, PAGE_PROTECTION_FLAGS, VirtualProtect,
};
use windows::Win32::System::Threading::GetCurrentProcess;
use windows::core::Interface;

use crate::source::Source;
use crate::vtable::Original;
use crate::{daylight, game as files, log, overlay, swapchain, watcher, weather};
use layout::{
    address, brake_lights, camera, car, class, font, game, graphics, material, mesh, node, object,
    replays, screen, sim, sky, sun, text,
};

mod layout;

type Render = unsafe extern "system" fn(*mut c_void, f32);
type SetHeadlights = unsafe extern "system" fn(*mut c_void, bool);
type SetTargets = unsafe extern "system" fn(*mut c_void);

static RENDER: Original<Render> = Original::new();
/// Where the game's module starts. 0 if it is not one that we know.
static BASE: AtomicUsize = AtomicUsize::new(0);
static LOST: AtomicBool = AtomicBool::new(false);
static ENGINE: Mutex<Engine> = Mutex::new(Engine {
    skeletons: Vec::new(),
    latest: None,
    wanted_sun: None,
    dark: None,
    begun: None,
    server_sun: 0.0,
    shown_sun: None,
    weather: None,
});

struct Engine {
    /// Of the cars whose nodes were read last.
    skeletons: Vec<Known>,
    latest: Option<State>,
    /// The angle that the launcher asks for.
    wanted_sun: Option<f32>,
    /// Whether it was so dark in the last frame that cars need light.
    dark: Option<bool>,
    begun: Option<Instant>,
    /// What the server has told, and what we have put there.
    server_sun: f32,
    shown_sun: Option<f32>,
    weather: Option<Weather>,
}

/// The nodes of a car.
struct Known {
    root: Object,
    nodes: Vec<Object>,
    meshes: Vec<KnownMesh>,
    skeleton: Arc<Skeleton>,
}

/// The last two are the places of variables among those of its material.
#[derive(Clone, Copy)]
struct KnownMesh {
    object: Object,
    /// How much it shines.
    emissive: Option<usize>,
    /// How broken it is, for the pictures of cracks that are over all glass.
    broken: Option<usize>,
}

/// Nodes are only read of cars up to this far from the camera, in metres. Farther ones have simpler models.
const NEAR: f32 = 40.0;
const EMISSIVE: &str = "ksEmissive";
const BROKEN: &str = "glassDamage";
/// To get out of a tree that has a loop.
const MOST_NODES: usize = 20_000;

/// Something in the game's memory.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Object(usize);

impl Object {
    fn new(address: usize) -> Option<Self> {
        // What is no pointer is a small number.
        (address >= 0x1_0000).then_some(Self(address))
    }

    /// Only for types that may have any bits.
    fn get<T: Copy>(self, offset: usize) -> T {
        // The game's own thread calls us, so that nothing changes meanwhile.
        unsafe { ((self.0 + offset) as *const T).read_unaligned() }
    }

    /// Only for what the game's own thread uses, and nothing of ours has a reference to.
    fn set<T: Copy>(self, offset: usize, value: T) {
        unsafe { ((self.0 + offset) as *mut T).write_unaligned(value) }
    }

    fn object(self, offset: usize) -> Option<Self> {
        Self::new(self.get(offset))
    }

    fn flag(self, offset: usize) -> bool {
        self.get::<u8>(offset) != 0
    }

    /// Of a `std::vector` of pointers.
    fn objects(self, offset: usize) -> impl Iterator<Item = Self> {
        let (start, end): (usize, usize) = (self.get(offset), self.get(offset + 8));
        let count = end.saturating_sub(start) / size_of::<usize>();
        let count = if start == 0 { 0 } else { count.min(MOST_NODES) };
        (0..count).filter_map(move |i| Self(start).object(i * size_of::<usize>()))
    }

    /// Of a `std::wstring`.
    fn text(self, offset: usize) -> String {
        /// Longer ones are elsewhere.
        const INSIDE: usize = 8;
        let (length, capacity): (usize, usize) = (self.get(offset + 16), self.get(offset + 24));
        let start = if capacity < INSIDE {
            Some(Self(self.0 + offset))
        } else {
            self.object(offset)
        };
        let Some(start) = start.filter(|_| length <= capacity) else {
            return String::new();
        };
        let letters: Vec<u16> = (0..length.min(1024)).map(|i| start.get(i * 2)).collect();
        String::from_utf16_lossy(&letters)
    }

    /// Whether the table of virtual functions is that of a class.
    fn is(self, class: usize) -> bool {
        self.get::<usize>(0) == base() + class
    }

    /// Children of a `GameObject`.
    fn child(self, class: usize) -> Option<Self> {
        self.objects(object::CHILDREN).find(|child| child.is(class))
    }

    /// The game's matrices are for row vectors and stored by rows, which are the same numbers as ours.
    fn matrix(self, offset: usize) -> Mat4 {
        Mat4::from_cols_array(&self.get(offset))
    }

    /// Of a car. The game does this when it loads weather in which it is dark.
    fn set_headlights(self, on: bool) {
        let function = base() + address::SET_HEADLIGHTS;
        let function: SetHeadlights = unsafe { std::mem::transmute(function) };
        unsafe { function(self.0 as *mut c_void, on) };
    }

    /// From a node to the world.
    fn to_world(self) -> Mat4 {
        let above = std::iter::successors(self.object(node::PARENT), |n| n.object(node::PARENT));
        above.take(100).fold(self.matrix(node::MATRIX), |below, n| {
            n.matrix(node::MATRIX) * below
        })
    }
}

fn base() -> usize {
    BASE.load(Ordering::Relaxed)
}

pub fn is_active() -> bool {
    base() != 0 && !LOST.load(Ordering::Relaxed)
}

/// Whether the game is the version that we know. If so, its scene is ours from now on.
pub fn start() -> bool {
    match find() {
        Ok(module) => {
            BASE.store(module, Ordering::Relaxed);
            // The table belongs to the module, which stays loaded, and its entry was looked at.
            let entry = (module + class::SCREEN + class::RENDER) as *const Render;
            if let Err(error) = unsafe { RENDER.patch(entry, render) } {
                log!("engine: {error}");
                BASE.store(0, Ordering::Relaxed);
                return false;
            }
            let race = files::race();
            let mut engine = ENGINE.lock().unwrap_or_else(PoisonError::into_inner);
            engine.wanted_sun = race.and_then(|race| daylight::wanted(&race));
            for (address, old, new) in address::CLOCK {
                if let Err(error) = unsafe { change_code(module + address, old, new) } {
                    log!("engine: the game's clock has no night: {error}");
                }
            }
            log!("engine: the game is version 1.16.4, its state comes from its memory");
            true
        }
        Err(error) => {
            log!("engine: {error}");
            false
        }
    }
}

/// Replaces an instruction of the game.
///
/// # Safety
/// `address` must be in the game's code, where no other thread runs meanwhile.
unsafe fn change_code(address: usize, old: [u8; 2], new: [u8; 2]) -> Result<(), String> {
    let place = address as *mut [u8; 2];
    let there = unsafe { place.read_unaligned() };
    if there != old {
        return Err(format!("{there:x?} at {address:#x}"));
    }
    let start = place.cast::<c_void>().cast_const();
    let mut protection = PAGE_PROTECTION_FLAGS::default();
    let result = unsafe {
        VirtualProtect(start, new.len(), PAGE_EXECUTE_READWRITE, &mut protection).and_then(|()| {
            place.write_unaligned(new);
            VirtualProtect(start, new.len(), protection, &mut protection)?;
            FlushInstructionCache(GetCurrentProcess(), Some(start), new.len())
        })
    };
    result.map_err(|error| error.to_string())
}

fn find() -> Result<usize, String> {
    let module = unsafe { GetModuleHandleW(None) }.map_err(|error| error.to_string())?;
    let module = module.0 as usize;
    let build = unsafe { build(module) }.ok_or("the game does not say which version it is")?;
    if build != layout::BUILD {
        return Err("an unknown version of the game".into());
    }
    let expected = module + address::SCREEN_RENDER;
    let entry = unsafe { ((module + class::SCREEN + class::RENDER) as *const usize).read() };
    if entry != expected {
        return Err("something else has changed the game's scene".into());
    }
    Ok(module)
}

/// What the linker wrote into the module.
///
/// # Safety
/// `module` must be the start of a loaded module.
unsafe fn build(module: usize) -> Option<([u8; 16], u32)> {
    const DEBUG_DIRECTORY: usize = 6;
    const CODEVIEW: u32 = 2;
    let module = Object(module);
    let headers = module.get::<u32>(0x3c) as usize;
    // For 64 bits.
    let directory = headers + 24 + 112 + DEBUG_DIRECTORY * 8;
    let (entries, size): (u32, u32) = (module.get(directory), module.get(directory + 4));
    let mut entries = (0..size as usize / 28).map(|i| entries as usize + i * 28);
    let entry = entries.find(|entry| module.get::<u32>(entry + 12) == CODEVIEW)?;
    let data = module.get::<u32>(entry + 20) as usize;
    (module.get::<[u8; 4]>(data) == *b"RSDS").then(|| (module.get(data + 4), module.get(data + 20)))
}

/// Stands in for `SimScreen::render`, which only draws the scene. The user interface comes after it.
unsafe extern "system" fn render(this: *mut c_void, time: f32) {
    if crate::game::has_csp() {
        // Only with $ACVK_SOURCE=engine: scripts of CSP run while the scene is drawn.
        unsafe { RENDER.get()(this, time) };
    }
    // A panic must not get into the game's own code.
    let ours = catch_unwind(|| {
        let shown = is_active() && Object::new(this as usize).is_some_and(show);
        if !shown {
            return false;
        }
        let graphics = Object(this as usize).object(object::GAME);
        let graphics = graphics.and_then(|game| game.object(game::GRAPHICS));
        if let Some(graphics) = graphics {
            // As the game's own function leaves it.
            unsafe {
                let set =
                    std::mem::transmute::<usize, SetTargets>(base() + address::SET_SCREEN_TARGETS);
                set(graphics.0 as *mut c_void);
            }
        }
        true
    });
    match ours {
        Ok(true) => {}
        Ok(false) => unsafe { RENDER.get()(this, time) },
        Err(_) => {
            log!("engine: off after a panic");
            LOST.store(true, Ordering::Relaxed);
        }
    }
}

/// Reads the state and draws our picture. `false` if there is none.
fn show(screen: Object) -> bool {
    let frame = swapchain::presents() as u32;
    let Some(sim) = screen.object(screen::SIM) else {
        return false;
    };
    {
        let mut engine = ENGINE.lock().unwrap_or_else(PoisonError::into_inner);
        let state = engine.read(sim, frame);
        if state.is_some() {
            engine.latest = state;
        }
    }
    let globals = Object(base());
    let (Some(swapchain), Some(context)) = (
        globals.object(address::SWAPCHAIN),
        globals.object(address::CONTEXT),
    ) else {
        return false;
    };
    let (swapchain, context) = (swapchain.0 as *mut c_void, context.0 as *mut c_void);
    let (Some(swapchain), Some(context)) = (unsafe {
        (
            IDXGISwapChain::from_raw_borrowed(&swapchain),
            ID3D11DeviceContext::from_raw_borrowed(&context),
        )
    }) else {
        return false;
    };
    let backbuffer = unsafe { swapchain.GetBuffer::<ID3D11Texture2D>(0) };
    backbuffer.is_ok_and(|backbuffer| overlay::draw(context, &backbuffer, frame))
}

impl Engine {
    /// `None` while the game loads.
    fn read(&mut self, sim: Object, frame: u32) -> Option<State> {
        let view = sim.object(sim::CAMERA)?;
        let matrix = view.matrix(camera::MATRIX);
        let eye = matrix.w_axis.truncate();
        let fov = view.get::<f32>(camera::FOV).to_radians();
        if !matrix.is_finite() || !(0.001..3.1).contains(&fov) {
            return None;
        }
        let avatars: Vec<_> = sim.objects(sim::CARS).take(MAX_CARS).collect();
        let cars: Vec<Car> = avatars.iter().map(|car| read_car(*car)).collect();
        if !cars.iter().any(|car| car.is_present()) {
            return None;
        }
        let focused = sim.get::<u32>(sim::FOCUSED) as usize;
        let focused = (focused < cars.len()).then_some(focused);

        let last = std::mem::take(&mut self.skeletons);
        let mut poses = Vec::new();
        for (i, (avatar, car)) in avatars.iter().zip(&cars).enumerate() {
            let distance = Vec3::from_slice(&car.body[12..15]).distance(eye);
            if !car.is_present() || (distance > NEAR && focused != Some(i)) {
                continue;
            }
            let Some(root) = avatar.object(car::ROOT) else {
                continue;
            };
            let known = last.iter().find(|known| known.root == root);
            let known = read_nodes(root, known);
            poses.push(known.pose(i));
            self.skeletons.push(known);
        }
        let graphics = sim
            .object(object::GAME)
            .and_then(|game| game.object(game::GRAPHICS));
        let clock = sim.child(class::SUN);
        // There is none on a server, where the game cannot be stopped.
        let time = match clock {
            Some(clock) => clock.get(sun::PASSED),
            None => self.seconds(),
        };
        let towards = graphics.map_or(Vec3::ZERO, |graphics| {
            daylight::sun(
                self.sun_angle(sim, graphics, clock),
                graphics.get(graphics::SUN_PITCH),
                graphics.get(graphics::SUN_HEADING),
            )
        });
        let weather = graphics.map(|graphics| read_weather(sim, graphics));
        if self.weather != weather {
            log!("engine: {weather:?}");
            self.weather = weather;
        }
        let dark = towards != Vec3::ZERO && daylight::is_dark(towards);
        if self.dark.replace(dark).unwrap_or(false) != dark {
            // After that, each driver may switch them. Cars that others drive on a server are left as they are.
            for car in &avatars {
                car.set_headlights(dark);
            }
        }
        Some(State {
            frame,
            time,
            camera: Camera {
                eye: eye.into(),
                forward: (-matrix.z_axis.truncate()).into(),
                up: matrix.y_axis.truncate().into(),
                fov,
            },
            focused,
            sun: towards.into(),
            wetness: 0.0,
            weather,
            lights: if dark { TRACK_LIGHTS } else { 0 },
            cars,
            poses,
        })
    }
}

fn read_weather(sim: Object, graphics: Object) -> Weather {
    let sky = sim.object(sim::SKY);
    weather::weather(weather::Game {
        sun: Vec3::from(graphics.get::<[f32; 3]>(graphics::SUN)).max_element(),
        fog: graphics.get(graphics::FOG),
        clouds: sky.map_or(0, |sky| sky.get(sky::CLOUDS)),
        cloud_size: sky.map_or([0.0; 2], |sky| sky.get(sky::CLOUD_SIZE)),
        cloud_color: graphics.get(graphics::CLOUD_COLOR),
    })
}

impl Engine {
    /// Corrects the clock of the game too, which it shows, and keeps for replays.
    fn sun_angle(&mut self, sim: Object, graphics: Object, clock: Option<Object>) -> f32 {
        let angle: f32 = graphics.get(graphics::SUN_ANGLE);
        let replays = sim.object(sim::REPLAYS);
        if replays.is_some_and(|replays| replays.flag(replays::SHOWN)) {
            return angle;
        }
        let Some(clock) = clock else {
            // On a server. It only tells the time now and then, and may know of no night.
            if self.shown_sun != Some(angle) {
                self.server_sun = angle;
            }
            let moved = daylight::moved(self.seconds());
            let wanted = self.wanted_sun.map(|angle| daylight::today(angle + moved));
            let angle = daylight::meant(self.server_sun, wanted);
            graphics.set(graphics::SUN_ANGLE, angle);
            self.shown_sun = Some(angle);
            return angle;
        };
        let moved = daylight::moved(clock.get::<f32>(sun::PASSED) * clock.get::<f32>(sun::SPEED));
        let given = clock.get::<f32>(sun::START);
        let start = daylight::meant(given, self.wanted_sun);
        let start = daylight::today(start + moved) - moved;
        if start != given {
            clock.set(sun::START, start);
        }
        start + moved
    }

    /// Since the first call.
    fn seconds(&mut self) -> f32 {
        self.begun
            .get_or_insert_with(Instant::now)
            .elapsed()
            .as_secs_f32()
    }
}

fn read_car(avatar: Object) -> Car {
    let name = |offset| Name::new(&avatar.text(offset)).unwrap_or_default();
    let look = Look {
        id: name(car::NAME),
        skin: name(car::SKIN),
    };
    let root = avatar.object(car::ROOT);
    let body = avatar.object(car::BODY).map(Object::to_world);
    let connected = root.is_some_and(|root| root.flag(node::ACTIVE));
    let Some(body) = body.filter(|body| connected && body.is_finite()) else {
        return Car { look, ..Car::EMPTY };
    };
    let mut wheels = [[0.0; 16]; 4];
    let mut rolled = [0.0; 4];
    for i in 0..4 {
        let hub = avatar.matrix(car::HUBS + i * 64);
        let tyre = avatar.matrix(car::TYRES + i * 64);
        if watcher::is_rigid(&hub) && watcher::is_rigid(&tyre) {
            // The hub's own place is not the centre of the wheel in every car.
            let hub = Mat4::from_cols(hub.x_axis, hub.y_axis, hub.z_axis, tyre.w_axis);
            wheels[i] = hub.to_cols_array();
            rolled[i] = watcher::roll(&tyre, Some(hub)).1;
        }
    }
    let lights = avatar.child(class::BRAKE_LIGHTS);
    let headlights = lights.is_some_and(|lights| lights.flag(brake_lights::HEADLIGHTS_ON));
    let brakes = avatar.get::<f32>(car::BRAKE) > 0.01;
    Car {
        flags: PRESENT
            | if headlights { HEADLIGHTS } else { 0 }
            | if brakes { BRAKE_LIGHTS } else { 0 },
        body: body.to_cols_array(),
        wheels,
        rolled,
        look,
    }
}

/// Reads all nodes below `root`, parents before their children. `known` is what the same car had in the last frame.
fn read_nodes(root: Object, known: Option<&Known>) -> Known {
    let expected = known.map_or((256, 256), |known| (known.nodes.len(), known.meshes.len()));
    let mut nodes = Vec::with_capacity(expected.0);
    let mut parents = Vec::with_capacity(expected.0);
    let mut meshes = Vec::with_capacity(expected.1);
    let children = |object: Object, place: Option<usize>, open: &mut Vec<_>| {
        let first = open.len();
        open.extend(object.objects(node::CHILDREN).map(|child| (child, place)));
        // The last one is taken first.
        open[first..].reverse();
    };
    let mut open = Vec::new();
    children(root, None, &mut open);
    while let Some((object, parent)) = open.pop() {
        if nodes.len() + meshes.len() >= MOST_NODES {
            break;
        }
        if object.is(class::MESH) || object.is(class::SKINNED_MESH) {
            meshes.push((object, parent));
            continue;
        }
        let place = nodes.len();
        nodes.push(object);
        parents.push(parent);
        children(object, Some(place), &mut open);
    }
    let same = known.filter(|known| {
        let objects = known.meshes.iter().map(|mesh| &mesh.object);
        known.nodes == nodes && objects.eq(meshes.iter().map(|(object, _)| object))
    });
    if let Some(known) = same {
        return Known {
            root,
            nodes,
            meshes: known.meshes.clone(),
            skeleton: known.skeleton.clone(),
        };
    }
    let joint = |object: Object, parent: Option<usize>| Joint {
        name: object.text(node::NAME),
        parent,
    };
    let joints = nodes.iter().zip(&parents);
    let skeleton = Skeleton {
        joints: joints
            .map(|(object, parent)| joint(*object, *parent))
            .collect(),
        meshes: meshes
            .iter()
            .map(|(object, parent)| joint(*object, *parent))
            .collect(),
    };
    let meshes = meshes.into_iter().map(|(object, _)| {
        let find = |name: &str| {
            let material = object.object(mesh::MATERIAL)?;
            let mut variables = material.objects(material::VARIABLES);
            variables.position(|variable| variable.text(material::VARIABLE_NAME) == name)
        };
        KnownMesh {
            object,
            emissive: find(EMISSIVE),
            broken: find(BROKEN),
        }
    });
    Known {
        root,
        nodes,
        meshes: meshes.collect(),
        skeleton: Arc::new(skeleton),
    }
}

impl Known {
    /// How the nodes stand now.
    fn pose(&self, car: usize) -> Pose {
        let nodes = self.nodes.iter();
        let labels = nodes
            .clone()
            .enumerate()
            .filter(|(_, object)| object.is(class::TEXT));
        Pose {
            car,
            root: self.root.to_world().to_cols_array(),
            skeleton: self.skeleton.clone(),
            transforms: nodes
                .clone()
                .map(|object| object.get(node::MATRIX))
                .collect(),
            shown: nodes.map(|object| object.flag(node::ACTIVE)).collect(),
            meshes: self.meshes.iter().map(read_surface).collect(),
            labels: labels
                .filter_map(|(joint, object)| read_label(joint, *object))
                .collect(),
        }
    }
}

fn read_surface(known: &KnownMesh) -> Surface {
    let mesh = known.object;
    let variable = |place: Option<usize>, name: &str| {
        // Its material may be another one by now.
        let mut variables = mesh.object(mesh::MATERIAL)?.objects(material::VARIABLES);
        let variable = variables.nth(place?)?;
        let length = variable.get::<usize>(material::VARIABLE_NAME + 16);
        (length == name.len()).then_some(variable)
    };
    let emissive = variable(known.emissive, EMISSIVE);
    let emissive = emissive.map_or([0.0; 3], |v| v.get::<[f32; 3]>(material::VARIABLE_VECTOR));
    let broken = variable(known.broken, BROKEN);
    let whole = broken.is_some_and(|v| v.get::<f32>(material::VARIABLE_NUMBER) <= 0.0);
    Surface {
        shown: mesh.flag(node::ACTIVE) && mesh.flag(mesh::VISIBLE) && !whole,
        emissive: if emissive.iter().all(|part| part.is_finite()) {
            emissive
        } else {
            [0.0; 3]
        },
    }
}

/// `None` if there is nothing to see.
fn read_label(joint: usize, node: Object) -> Option<Label> {
    let font = node.object(text::FONT)?;
    let label = node.text(text::TEXT);
    let color = node.get::<[f32; 3]>(text::COLOR);
    let old = node.get::<u16>(text::VERSION) == 1;
    let file = font.text(font::FILE);
    let file = file.rsplit(['/', '\\']).next().unwrap_or_default();
    let label = Label {
        joint,
        text: label,
        font: file.rsplit_once('.').map_or(file, |(name, _)| name).into(),
        color,
        size: node.get(text::SCALE),
        spacing: if old { font.get(font::SPACING) } else { 1.0 },
        shift: match node.get::<u32>(text::ALIGN) {
            0 => 0.0,
            1 => 1.0,
            _ => 0.5,
        },
        starts_late: old,
        monospace: font.flag(font::MONOSPACE),
    };
    let numbers = [label.size, label.spacing];
    let usable = numbers
        .iter()
        .chain(&color)
        .all(|number| number.is_finite())
        && label.text.len() <= 160;
    (usable && !label.text.trim().is_empty()).then_some(label)
}

/// The states that `show` reads.
pub struct Memory;

impl Source for Memory {
    fn read(&mut self) -> Option<State> {
        let engine = ENGINE.lock().unwrap_or_else(PoisonError::into_inner);
        engine.latest.clone()
    }
}
