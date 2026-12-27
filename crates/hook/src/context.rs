//! Hooks for the draw, clear and render target calls of the immediate context. They log a trace
//! of the frame, drop the app's scene and put our image under its UI.
//!
//! Deferred contexts have another vtable and are not hooked: draws in command lists are kept.

use std::ffi::c_void;
use std::ops::RangeInclusive;
use std::sync::{Mutex, PoisonError};

use windows::Win32::Graphics::Direct3D11::*;
use windows::core::{BOOL, Interface, Result};

use crate::filter::{Depth, Draw, Pass, Rules, Surface};
use crate::share::Format;
use crate::vtable::{Original, outermost};
use crate::{log, overlay, source, swapchain, times};

static STATE: Mutex<Option<State>> = Mutex::new(None);

struct Trace {
    frames: RangeInclusive<u32>,
    /// Count from the app's first transforms, as nobody knows how many frames a loading screen has.
    from_state: bool,
    first: Option<u32>,
}

struct State {
    rules: Rules,
    /// Frames to log, counted from zero.
    trace: Option<Trace>,
    /// The last frame with a heading in the log.
    heading: Option<u32>,
    app: Option<App>,
    /// Our image is on the backbuffer.
    inserted: bool,
}

/// What we know of the app's swapchain. Holding references would make its `ResizeBuffers` fail,
/// so the addresses are only for comparison.
#[derive(Clone, Copy)]
struct App {
    context: usize,
    backbuffer: usize,
    size: (u32, u32),
    /// `None` if we cannot draw there.
    format: Option<Format>,
}

/// Reads `$ACVK_HOOK_FILTER`, see `Rules`, whose default is another one `in_ac`, and `$ACVK_HOOK_TRACE`: the frames to trace, as `N`
/// or `FIRST-LAST`. With a `+` in front, they count from the app's first transforms.
pub fn configure(in_ac: bool) {
    let variable = |name| std::env::var(name).unwrap_or_default();
    let default = if in_ac {
        Rules::for_ac()
    } else {
        Rules::default()
    };
    let rules = match std::env::var("ACVK_HOOK_FILTER") {
        Err(_) => default,
        Ok(text) => text.parse().unwrap_or_else(|error| {
            log!("ACVK_HOOK_FILTER: {error}; using the defaults");
            default
        }),
    };
    log!("filter: {rules:?}");
    let trace = variable("ACVK_HOOK_TRACE");
    let frames = parse_frames(&trace);
    if frames.is_none() && !trace.is_empty() {
        log!("ACVK_HOOK_TRACE: bad frames {trace:?}");
    }
    *STATE.lock().unwrap_or_else(PoisonError::into_inner) = Some(State {
        rules,
        trace: frames,
        heading: None,
        app: None,
        inserted: false,
    });
}

fn parse_frames(text: &str) -> Option<Trace> {
    let (from_state, text) = match text.strip_prefix('+') {
        Some(text) => (true, text),
        None => (false, text),
    };
    let (first, last) = text.split_once('-').unwrap_or((text, text));
    Some(Trace {
        frames: first.parse().ok()?..=last.parse().ok()?,
        from_state,
        first: None,
    })
}

fn with_state<R>(action: impl FnOnce(&mut State) -> R) -> Option<R> {
    let mut state = STATE.lock().unwrap_or_else(PoisonError::into_inner);
    state.as_mut().map(action)
}

pub fn set_backbuffer(backbuffer: &ID3D11Texture2D) {
    let app = unsafe {
        backbuffer
            .GetDevice()
            .and_then(|device| device.GetImmediateContext())
            .map(|context| App {
                context: context.as_raw() as usize,
                backbuffer: backbuffer.as_raw() as usize,
                size: size(backbuffer),
                format: overlay::format(backbuffer).ok(),
            })
    };
    match app {
        Ok(app) => {
            with_state(|state| state.app = Some(app));
        }
        Err(error) => log!("backbuffer: {error}"),
    }
}

pub fn forget_backbuffer() {
    with_state(|state| state.app = None);
}

/// Called right before the backbuffer is presented.
pub fn end_frame(backbuffer: &ID3D11Texture2D, frame: u32) -> Result<()> {
    set_backbuffer(backbuffer);
    times::end_frame();
    with_state(|state| {
        if let Some(trace) = &mut state.trace
            && trace.from_state
            && trace.first.is_none()
            && source::current().is_some()
        {
            trace.first = Some(frame + 1);
            log!(
                "trace: the app's transforms start before frame {}",
                frame + 1
            );
        }
    });
    // Without a UI draw, nothing has put our image in yet.
    let inserted = with_state(|state| std::mem::replace(&mut state.inserted, false));
    let context = unsafe { backbuffer.GetDevice()?.GetImmediateContext()? };
    if overlay::enabled() && inserted != Some(true) {
        overlay::draw(&context, backbuffer, frame);
    }
    overlay::advance(
        &context,
        size(backbuffer),
        overlay::format(backbuffer),
        frame,
    );
    Ok(())
}

impl State {
    /// The app's swapchain, if `context` draws for it.
    fn app(&self, context: *mut c_void) -> Option<App> {
        self.app.filter(|app| app.context == context as usize)
    }

    fn traces(&self, frame: u32) -> bool {
        self.trace.as_ref().is_some_and(|trace| {
            let first = if trace.from_state {
                trace.first
            } else {
                Some(0)
            };
            first.is_some_and(|first| frame >= first && trace.frames.contains(&(frame - first)))
        })
    }

    fn log(&mut self, frame: u32, line: &str) {
        if self.heading != Some(frame) {
            self.heading = Some(frame);
            let (width, height) = self.app.map_or((0, 0), |app| app.size);
            log!("trace: frame {frame}, backbuffer {width}x{height}");
        }
        log!("trace: {line}");
    }
}

fn current_frame() -> u32 {
    swapchain::presents() as u32
}

/// Handles a draw, and says whether it should reach D3D11.
fn on_draw(this: *mut c_void, call: impl FnOnce() -> String) -> bool {
    let frame = current_frame();
    let keep = with_state(|state| {
        if overlay::is_awaited()
            && let Some(app) = state.app(this)
            && let Some(format) = app.format
            && let Some(context) = unsafe { ID3D11DeviceContext::from_raw_borrowed(&this) }
        {
            overlay::advance(context, app.size, Ok(format), frame);
        }
        let filters = state.rules.enabled && overlay::enabled();
        let traces = state.traces(frame);
        if !filters && !traces {
            return true;
        }
        let (Some(app), Some(context)) = (state.app(this), unsafe {
            ID3D11DeviceContext::from_raw_borrowed(&this)
        }) else {
            return true;
        };
        let (draw, target) = unsafe { read_state(context, &app, state.rules.post_slots) };
        let pass = state.rules.classify(&draw, app.size);
        if traces {
            state.log(frame, &format!("{} {draw} -> {pass:?}", call()));
        }
        if !filters {
            return true;
        }
        if pass == Pass::Ui
            && !state.inserted
            && let Some(backbuffer) = target
        {
            overlay::draw(context, &backbuffer, frame);
            state.inserted = true;
        }
        !state.rules.drops(pass)
    });
    keep.unwrap_or(true)
}

/// Reads the state for `Rules`, and returns it with the texture that is drawn to.
unsafe fn read_state(
    context: &ID3D11DeviceContext,
    app: &App,
    slots: usize,
) -> (Draw, Option<ID3D11Texture2D>) {
    unsafe {
        let mut targets: [Option<ID3D11RenderTargetView>; 8] = Default::default();
        let mut depth_view = None;
        context.OMGetRenderTargets(Some(&mut targets), Some(&mut depth_view));
        let view = targets.iter().flatten().next();
        let texture = view.and_then(|view| texture(view));

        let mut sources = vec![None; slots];
        if slots > 0 {
            context.PSGetShaderResources(0, Some(&mut sources));
        }
        let source = sources
            .iter()
            .flatten()
            .filter_map(|view: &ID3D11ShaderResourceView| texture_if_writable(view))
            .map(|texture| size(&texture))
            .max_by_key(|&(width, height)| u64::from(width) * u64::from(height))
            .map(|(width, height)| Surface::Texture(width, height));

        let mut blend = None;
        context.OMGetBlendState(Some(&mut blend), None, None);
        let draw = Draw {
            target: view.zip(texture.as_ref()).map(|(view, texture)| {
                if texture.as_raw() as usize == app.backbuffer {
                    Surface::Backbuffer
                } else {
                    let (width, height) = size(texture);
                    let mip = mip(view);
                    Surface::Texture((width >> mip).max(1), (height >> mip).max(1))
                }
            }),
            depth: match depth_view {
                None => Depth::None,
                Some(_) if uses_depth(context) => Depth::Used,
                Some(_) => Depth::Bound,
            },
            blend: blend.is_some_and(|state: ID3D11BlendState| {
                let mut desc = D3D11_BLEND_DESC::default();
                state.GetDesc(&mut desc);
                desc.RenderTarget[0].BlendEnable.as_bool()
            }),
            source,
        };
        (draw, texture)
    }
}

unsafe fn uses_depth(context: &ID3D11DeviceContext) -> bool {
    let mut state = None;
    unsafe { context.OMGetDepthStencilState(Some(&mut state), None) };
    // The default state tests and writes.
    state.is_none_or(|state: ID3D11DepthStencilState| {
        let mut desc = D3D11_DEPTH_STENCIL_DESC::default();
        unsafe { state.GetDesc(&mut desc) };
        desc.DepthEnable.as_bool()
            && (desc.DepthFunc != D3D11_COMPARISON_ALWAYS
                || desc.DepthWriteMask != D3D11_DEPTH_WRITE_MASK_ZERO)
    })
}

/// The 2D texture behind a view, if it is one.
fn texture(view: &ID3D11View) -> Option<ID3D11Texture2D> {
    unsafe { view.GetResource() }.ok()?.cast().ok()
}

fn texture_if_writable(view: &ID3D11View) -> Option<ID3D11Texture2D> {
    let writable = D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_UNORDERED_ACCESS.0;
    texture(view).filter(|texture| describe(texture).BindFlags & writable as u32 != 0)
}

fn mip(view: &ID3D11RenderTargetView) -> u32 {
    unsafe {
        let mut desc = D3D11_RENDER_TARGET_VIEW_DESC::default();
        view.GetDesc(&mut desc);
        if desc.ViewDimension == D3D11_RTV_DIMENSION_TEXTURE2D {
            desc.Anonymous.Texture2D.MipSlice
        } else {
            0
        }
    }
}

fn describe(texture: &ID3D11Texture2D) -> D3D11_TEXTURE2D_DESC {
    let mut desc = D3D11_TEXTURE2D_DESC::default();
    unsafe { texture.GetDesc(&mut desc) };
    desc
}

fn size(texture: &ID3D11Texture2D) -> (u32, u32) {
    let desc = describe(texture);
    (desc.Width, desc.Height)
}

/// Defines the hook and the original for a function of the context without a return value.
/// `$handle` gets the arguments and says whether to call the original.
macro_rules! hooks {
    ($($original:ident, $hook:ident, $name:ident($($argument:ident: $type:ty),*), $handle:expr;)*) => {
        $(
            static $original: Original<unsafe extern "system" fn(*mut c_void, $($type),*)> =
                Original::new();

            unsafe extern "system" fn $hook(this: *mut c_void, $($argument: $type),*) {
                let original = || unsafe { $original.get()(this, $($argument),*) };
                outermost(
                    || {
                        if $handle(this, $($argument),*) {
                            original();
                        }
                    },
                    original,
                );
            }
        )*

        /// Patches all immediate contexts through one of our own.
        pub unsafe fn patch(context: &ID3D11DeviceContext) -> Result<()> {
            let vtable = context.vtable();
            unsafe {
                $($original.patch(&vtable.$name, $hook)?;)*
            }
            Ok(())
        }
    };
}

hooks! {
    DRAW, draw, Draw(count: u32, first: u32),
        |this, count, first| on_draw(this, || format!("Draw({count}, {first})"));
    DRAW_INDEXED, draw_indexed, DrawIndexed(count: u32, first: u32, base: i32),
        |this, count, first, base| {
            on_draw(this, || format!("DrawIndexed({count}, {first}, {base})"))
        };
    DRAW_INSTANCED, draw_instanced,
        DrawInstanced(count: u32, instances: u32, first: u32, first_instance: u32),
        |this, count, instances, first, first_instance| {
            on_draw(this, || {
                format!("DrawInstanced({count}, {instances}, {first}, {first_instance})")
            })
        };
    DRAW_INDEXED_INSTANCED, draw_indexed_instanced,
        DrawIndexedInstanced(
            count: u32, instances: u32, first: u32, base: i32, first_instance: u32
        ),
        |this, count, instances, first, base, first_instance| {
            on_draw(this, || {
                format!(
                    "DrawIndexedInstanced({count}, {instances}, {first}, {base}, {first_instance})"
                )
            })
        };
    DRAW_AUTO, draw_auto, DrawAuto(), |this| on_draw(this, || "DrawAuto()".into());
    DRAW_INSTANCED_INDIRECT, draw_instanced_indirect,
        DrawInstancedIndirect(arguments: *mut c_void, offset: u32),
        |this, _, offset| on_draw(this, || format!("DrawInstancedIndirect({offset})"));
    DRAW_INDEXED_INSTANCED_INDIRECT, draw_indexed_instanced_indirect,
        DrawIndexedInstancedIndirect(arguments: *mut c_void, offset: u32),
        |this, _, offset| on_draw(this, || format!("DrawIndexedInstancedIndirect({offset})"));
    CLEAR_TARGET, clear_target,
        ClearRenderTargetView(view: *mut c_void, color: *const f32),
        |this, view, _| on_clear_target(this, view);
    CLEAR_DEPTH, clear_depth,
        ClearDepthStencilView(view: *mut c_void, flags: u32, depth: f32, stencil: u8),
        |this, _, flags, depth, stencil| {
            on_other(this, || format!("ClearDepthStencilView({flags:#x}, {depth}, {stencil})"))
        };
    SET_TARGETS, set_targets,
        OMSetRenderTargets(count: u32, views: *const *mut c_void, depth: *mut c_void),
        |this, count, _, depth: *mut c_void| {
            on_other(this, || {
                format!("OMSetRenderTargets({count}, depth {})", !depth.is_null())
            })
        };
    SET_TARGETS_AND_UAVS, set_targets_and_uavs,
        OMSetRenderTargetsAndUnorderedAccessViews(
            count: u32, views: *const *mut c_void, depth: *mut c_void, first_uav: u32,
            uav_count: u32, uavs: *const *mut c_void, initial_counts: *const u32
        ),
        |this, count, _, depth: *mut c_void, _, uav_count, _, _| {
            on_other(this, || {
                format!(
                    "OMSetRenderTargetsAndUnorderedAccessViews({count}, depth {}, {uav_count})",
                    !depth.is_null()
                )
            })
        };
    EXECUTE_COMMAND_LIST, execute_command_list,
        ExecuteCommandList(list: *mut c_void, restore: BOOL),
        |this, _, _| on_other(this, || "ExecuteCommandList: not filtered".into());
}

/// Only for the trace.
fn on_other(this: *mut c_void, call: impl FnOnce() -> String) -> bool {
    let frame = current_frame();
    with_state(|state| {
        if state.traces(frame) && state.app(this).is_some() {
            state.log(frame, &call());
        }
    });
    true
}

fn on_clear_target(this: *mut c_void, view: *mut c_void) -> bool {
    let frame = current_frame();
    with_state(|state| {
        let Some(app) = state.app(this) else {
            return;
        };
        if !state.traces(frame) && !state.inserted {
            return;
        }
        let texture =
            unsafe { ID3D11RenderTargetView::from_raw_borrowed(&view) }.and_then(|v| texture(v));
        let is_backbuffer = texture
            .as_ref()
            .is_some_and(|texture| texture.as_raw() as usize == app.backbuffer);
        if is_backbuffer {
            // This wipes our image too, so the next UI draw must bring it back.
            state.inserted = false;
        }
        if state.traces(frame) {
            let target = match texture {
                _ if is_backbuffer => "backbuffer".into(),
                Some(texture) => {
                    let (width, height) = size(&texture);
                    format!("{width}x{height}")
                }
                None => "unknown".into(),
            };
            state.log(frame, &format!("ClearRenderTargetView({target})"));
        }
    });
    true
}
