//! Puts our own Vulkan image into the app's backbuffer.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use acvk_renderer::ash::vk;
use acvk_renderer::{Device, Image, Result, Triangle};
use windows::Win32::Graphics::Direct3D11::*;

use crate::log;
use crate::scene::{self, Coming, Scene};
use crate::share::{self, Format};
use crate::slots::Slots;
use crate::times::{self, Part};

/// Off after an error, so that the app goes on without us.
static ENABLED: AtomicBool = AtomicBool::new(false);
/// There is a picture to show. Until then, the app's own stays. Set and unset between two frames only, so that no frame
/// is half of each.
static READY: AtomicBool = AtomicBool::new(false);
static OVERLAY: Mutex<Option<Overlay>> = Mutex::new(None);

struct Overlay {
    d3d11: ID3D11Device,
    context: ID3D11DeviceContext,
    format: Format,
    // Dropped first, as it may still have commands that use the picture.
    target: Option<Target>,
    picture: Picture,
}

/// What depends on the size of the backbuffer.
struct Target {
    size: (u32, u32),
    slots: Slots,
}

enum Picture {
    Triangle(Arc<Device>, Triangle),
    /// `None` only while it is replaced.
    Coming(Option<Coming>),
    Scene(Box<Scene>),
}

/// Reads `$ACVK_HOOK_SHOW`: `triangle` shows the test picture, `scene` the cars on the track. By
/// default the DLL only watches.
pub fn configure() {
    match std::env::var("ACVK_HOOK_SHOW").as_deref() {
        Ok("triangle") => ENABLED.store(true, Ordering::Relaxed),
        Ok("scene") => match scene::configure() {
            Ok(()) => ENABLED.store(true, Ordering::Relaxed),
            Err(error) => log!("scene: {error}"),
        },
        Ok("") | Err(_) => {}
        Ok(other) => log!("ACVK_HOOK_SHOW: unknown value {other:?}"),
    }
}

/// Whether there is something to show in place of the app's scene.
pub fn enabled() -> bool {
    ENABLED.load(Ordering::Relaxed) && READY.load(Ordering::Relaxed)
}

/// Whether `advance` is to be called before the draws of a frame too.
pub fn is_awaited() -> bool {
    // The test picture takes no time, so it is there from the first frame.
    (scene::waits() || !scene::configured())
        && ENABLED.load(Ordering::Relaxed)
        && !READY.load(Ordering::Relaxed)
}

/// Starts what gives our picture, and finds out whether it is there. To be called between two frames.
pub fn advance(
    context: &ID3D11DeviceContext,
    size: (u32, u32),
    format: Result<Format>,
    frame: u32,
) {
    if ENABLED.load(Ordering::Relaxed) {
        with_overlay(frame, |overlay| {
            let format = format?;
            let current = overlay.as_ref();
            let known = current.is_some_and(|o| o.context == *context && o.format == format);
            if !known {
                if overlay.is_some() {
                    log!("overlay: the app has a new device or format");
                }
                READY.store(false, Ordering::Relaxed);
                *overlay = None;
            }
            let overlay = match overlay {
                Some(overlay) => overlay,
                None => overlay.insert(Overlay::new(context, format, size)?),
            };
            if !READY.load(Ordering::Relaxed) && overlay.advance()? {
                log!("overlay: our picture is there in frame {frame}");
                READY.store(true, Ordering::Relaxed);
            }
            Ok(())
        });
    }
}

/// Replaces the content of the backbuffer, without touching the state of the app's context.
/// `frame` counts from zero. Returns whether our picture is there.
pub fn draw(context: &ID3D11DeviceContext, backbuffer: &ID3D11Texture2D, frame: u32) -> bool {
    let mut drawn = false;
    if enabled() {
        with_overlay(frame, |overlay| {
            let format = format(backbuffer)?;
            let size = describe(backbuffer);
            let size = (size.Width, size.Height);
            match overlay {
                Some(overlay) if overlay.context == *context && overlay.format == format => {
                    times::measure(Part::Work, || overlay.draw(backbuffer, size, frame))?;
                    drawn = true;
                    Ok(())
                }
                // `advance` sees to it after this frame.
                _ => Ok(()),
            }
        });
    }
    drawn
}

/// To be called when a frame has been presented.
pub fn presented(frame: u32) {
    if enabled() {
        with_overlay(frame, |overlay| {
            let target = overlay.as_mut().and_then(|overlay| overlay.target.as_mut());
            if let Some(target) = target {
                times::measure(Part::Wait, || target.slots.keep_up())?;
            }
            if times::wanted()
                && let Some(Overlay {
                    picture: Picture::Scene(scene),
                    ..
                }) = overlay
                && let Some(passes) = scene.times()
            {
                times::add_passes(passes);
            }
            Ok(())
        });
    }
}

fn with_overlay(frame: u32, action: impl FnOnce(&mut Option<Overlay>) -> Result<()>) {
    let mut overlay = OVERLAY.lock().unwrap_or_else(PoisonError::into_inner);
    // A panic, for example over a broken file of a mod, must not get into the app's own code.
    let action = AssertUnwindSafe(|| action(&mut overlay));
    let result = catch_unwind(action).unwrap_or_else(|_| Err("a panic".into()));
    if let Err(error) = result {
        log!("overlay: off after an error in frame {frame}: {error}");
        ENABLED.store(false, Ordering::Relaxed);
        *overlay = None;
    }
}

/// What our picture must have to be copied into the backbuffer.
pub fn format(backbuffer: &ID3D11Texture2D) -> Result<Format> {
    let desc = describe(backbuffer);
    Format::copyable_to(desc.Format)
        .filter(|_| desc.SampleDesc.Count == 1)
        .ok_or_else(|| {
            let samples = desc.SampleDesc.Count;
            format!("backbuffer format {} with {samples} samples", desc.Format.0).into()
        })
}

fn describe(texture: &ID3D11Texture2D) -> D3D11_TEXTURE2D_DESC {
    let mut desc = D3D11_TEXTURE2D_DESC::default();
    unsafe { texture.GetDesc(&mut desc) };
    desc
}

fn extent((width, height): (u32, u32)) -> vk::Extent2D {
    vk::Extent2D { width, height }
}

impl Overlay {
    fn new(context: &ID3D11DeviceContext, format: Format, size: (u32, u32)) -> Result<Self> {
        let d3d11 = unsafe { context.GetDevice()? };
        let adapter = share::adapter(&d3d11)?;
        let picture = if scene::configured() {
            let coming = Coming::start(adapter, format.vulkan, extent(size))?;
            Picture::Coming(Some(coming))
        } else {
            let vulkan = share::vulkan_device(adapter)?;
            for line in vulkan.description() {
                log!("vulkan: {line}");
            }
            let triangle = Triangle::new(&vulkan, format.vulkan)?;
            Picture::Triangle(vulkan, triangle)
        };
        Ok(Self {
            context: context.clone(),
            d3d11,
            format,
            target: None,
            picture,
        })
    }

    /// Whether there is a picture to draw.
    fn advance(&mut self) -> Result<bool> {
        if let Picture::Coming(coming) = &mut self.picture {
            let now = coming.take().ok_or("the loader is gone")?;
            match now.poll(scene::waits())? {
                Ok(scene) => self.picture = Picture::Scene(Box::new(scene)),
                Err(later) => *coming = Some(later),
            }
        }
        Ok(!matches!(self.picture, Picture::Coming(_)))
    }

    fn draw(&mut self, backbuffer: &ID3D11Texture2D, size: (u32, u32), frame: u32) -> Result<()> {
        if self.target.as_ref().is_some_and(|t| t.size != size) {
            self.target = None;
        }
        let vulkan = match &self.picture {
            Picture::Triangle(vulkan, _) => vulkan,
            Picture::Scene(scene) => scene.device(),
            Picture::Coming(_) => return Ok(()),
        };
        let target = match &mut self.target {
            Some(target) => target,
            None => {
                let target = Target {
                    size,
                    slots: Slots::new(&self.d3d11, &self.context, vulkan, &self.format, size)?,
                };
                log!("overlay: ready at {}x{}", size.0, size.1);
                self.target.insert(target)
            }
        };
        self.picture.prepare(extent(size))?;
        let picture = &mut self.picture;
        let record = |commands, image: &Image| picture.record(commands, image, frame);
        target.slots.draw(&self.context, backbuffer, record)
    }
}

impl Picture {
    /// To be called before `record` in each frame.
    fn prepare(&mut self, extent: vk::Extent2D) -> Result<()> {
        match self {
            Self::Scene(scene) => scene.prepare(extent),
            _ => Ok(()),
        }
    }

    fn record(&mut self, commands: vk::CommandBuffer, image: &Image, frame: u32) -> Result<()> {
        match self {
            Self::Triangle(_, triangle) => triangle.record(commands, image, frame, true),
            Self::Scene(scene) => scene.record(commands, image),
            Self::Coming(_) => Err("there is no picture yet".into()),
        }
    }
}
