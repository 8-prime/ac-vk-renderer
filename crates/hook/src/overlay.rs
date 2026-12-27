//! Puts our own Vulkan image into the app's backbuffer.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use acvk_renderer::ash::vk;
use acvk_renderer::{Device, Image, Result, Triangle};
use windows::Win32::Graphics::Direct3D11::*;

use crate::log;
use crate::scene::{self, Scene};
use crate::share::{self, Format};
use crate::slots::Slots;

/// Off after an error, so that the app goes on without us.
static ENABLED: AtomicBool = AtomicBool::new(false);
static OVERLAY: Mutex<Option<Overlay>> = Mutex::new(None);

struct Overlay {
    d3d11: ID3D11Device,
    context: ID3D11DeviceContext,
    vulkan: Arc<Device>,
    // Dropped first, as it may still have commands that use the picture.
    target: Option<Target>,
    picture: Option<(Format, Picture)>,
}

/// What depends on the size and format of the backbuffer.
struct Target {
    size: (u32, u32),
    format: Format,
    slots: Slots,
}

enum Picture {
    Triangle(Triangle),
    Scene(Box<Scene>),
}

/// Reads `$ACVK_HOOK_SHOW`: `triangle` shows the test picture, `scene` a car on a track. By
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
    ENABLED.load(Ordering::Relaxed) && scene::ready()
}

/// Replaces the content of the backbuffer, without touching the state of the app's context.
/// `frame` counts from zero.
pub fn draw(context: &ID3D11DeviceContext, backbuffer: &ID3D11Texture2D, frame: u32) {
    if !enabled() {
        return;
    }
    let mut overlay = OVERLAY.lock().unwrap_or_else(PoisonError::into_inner);
    // A panic, for example over a broken file of a mod, must not get into the app's own code.
    let draw = AssertUnwindSafe(|| try_draw(&mut overlay, context, backbuffer, frame));
    let result = catch_unwind(draw).unwrap_or_else(|_| Err("a panic".into()));
    if let Err(error) = result {
        log!("overlay: off after an error in frame {frame}: {error}");
        ENABLED.store(false, Ordering::Relaxed);
        *overlay = None;
    }
}

fn try_draw(
    overlay: &mut Option<Overlay>,
    context: &ID3D11DeviceContext,
    backbuffer: &ID3D11Texture2D,
    frame: u32,
) -> Result<()> {
    if overlay.as_ref().is_some_and(|o| o.context != *context) {
        log!("overlay: the app has a new device");
        *overlay = None;
    }
    let overlay = match overlay {
        Some(overlay) => overlay,
        None => overlay.insert(Overlay::new(context)?),
    };
    overlay.draw(backbuffer, frame)
}

impl Overlay {
    fn new(context: &ID3D11DeviceContext) -> Result<Self> {
        let d3d11 = unsafe { context.GetDevice()? };
        let vulkan = share::vulkan_device(&d3d11)?;
        for line in vulkan.description() {
            log!("vulkan: {line}");
        }
        Ok(Self {
            context: context.clone(),
            d3d11,
            vulkan,
            target: None,
            picture: None,
        })
    }

    fn draw(&mut self, backbuffer: &ID3D11Texture2D, frame: u32) -> Result<()> {
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        unsafe { backbuffer.GetDesc(&mut desc) };
        let size = (desc.Width, desc.Height);
        let format = Format::copyable_to(desc.Format)
            .filter(|_| desc.SampleDesc.Count == 1)
            .ok_or_else(|| {
                let samples = desc.SampleDesc.Count;
                format!("backbuffer format {} with {samples} samples", desc.Format.0)
            })?;

        if self
            .target
            .as_ref()
            .is_some_and(|t| (t.size, t.format) != (size, format))
        {
            self.target = None;
        }
        let target = match &mut self.target {
            Some(target) => target,
            None => {
                let target = Target {
                    size,
                    format,
                    slots: Slots::new(&self.d3d11, &self.context, &self.vulkan, &format, size)?,
                };
                log!("overlay: ready at {}x{}", size.0, size.1);
                self.target.insert(target)
            }
        };
        let extent = vk::Extent2D {
            width: size.0,
            height: size.1,
        };
        if self.picture.as_ref().is_some_and(|(f, _)| *f != format) {
            self.picture = None;
        }
        let picture = match &mut self.picture {
            Some((_, picture)) => picture,
            None => {
                let picture = Picture::new(&self.vulkan, format.vulkan, extent)?;
                &mut self.picture.insert((format, picture)).1
            }
        };
        picture.prepare(extent)?;
        let record = |commands, image: &Image| picture.record(commands, image, frame);
        target.slots.draw(&self.context, backbuffer, record)
    }
}

impl Picture {
    fn new(vulkan: &Arc<Device>, format: vk::Format, extent: vk::Extent2D) -> Result<Self> {
        Ok(if scene::configured() {
            Self::Scene(Box::new(Scene::new(vulkan, format, extent)?))
        } else {
            Self::Triangle(Triangle::new(vulkan, format)?)
        })
    }

    /// To be called before `record` in each frame.
    fn prepare(&mut self, extent: vk::Extent2D) -> Result<()> {
        match self {
            Self::Triangle(_) => Ok(()),
            Self::Scene(scene) => scene.prepare(extent),
        }
    }

    fn record(&mut self, commands: vk::CommandBuffer, image: &Image, frame: u32) -> Result<()> {
        match self {
            Self::Triangle(triangle) => triangle.record(commands, image, frame, true),
            Self::Scene(scene) => scene.record(commands, image),
        }
    }
}
