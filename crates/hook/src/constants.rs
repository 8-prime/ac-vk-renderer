//! Keeps a copy of what the app writes into its small constant buffers, as the GPU's own could only be
//! read back late and slowly. Also notes in which order the app makes its vertex buffers.

use std::ffi::c_void;
use std::ptr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, PoisonError};

use windows::Win32::Graphics::Direct3D11::*;
use windows::core::{HRESULT, Interface, Result};

use crate::quick::QuickMap;
use crate::vtable::Original;
use crate::watcher::{Block, Buffers, Constants};

struct Buffer {
    content: Box<Block>,
    /// Another one after each write.
    version: u64,
    size: usize,
    /// Where D3D11 wants the content, while the app writes it.
    mapped: Option<usize>,
}

static ACTIVE: AtomicBool = AtomicBool::new(false);
/// By the buffer's address. A later buffer with the same address overwrites the entry, as constants
/// have to be written before they are of use.
static BUFFERS: Mutex<Option<QuickMap<usize, Buffer>>> = Mutex::new(None);
static VERTEX_BUFFERS: Mutex<Option<Buffers>> = Mutex::new(None);

type Map = unsafe extern "system" fn(
    *mut c_void,
    *mut c_void,
    u32,
    D3D11_MAP,
    u32,
    *mut D3D11_MAPPED_SUBRESOURCE,
) -> HRESULT;
type Unmap = unsafe extern "system" fn(*mut c_void, *mut c_void, u32);
type Update = unsafe extern "system" fn(
    *mut c_void,
    *mut c_void,
    u32,
    *const D3D11_BOX,
    *const c_void,
    u32,
    u32,
);

type Create = unsafe extern "system" fn(
    *mut c_void,
    *const D3D11_BUFFER_DESC,
    *const D3D11_SUBRESOURCE_DATA,
    *mut *mut c_void,
) -> HRESULT;

static CREATE: Original<Create> = Original::new();
static MAP: Original<Map> = Original::new();
static UNMAP: Original<Unmap> = Original::new();
static UPDATE: Original<Update> = Original::new();

/// To be called before the hooks are installed. Without it, `patch` does nothing.
pub fn watch() {
    ACTIVE.store(true, Ordering::Relaxed);
}

pub unsafe fn patch(context: &ID3D11DeviceContext) -> Result<()> {
    if !ACTIVE.load(Ordering::Relaxed) {
        return Ok(());
    }
    let device = unsafe { context.GetDevice()? };
    let vtable = context.vtable();
    unsafe {
        CREATE.patch(&device.vtable().CreateBuffer, create)?;
        // `Unmap` first: without it, what the app writes would get lost.
        UNMAP.patch(&vtable.Unmap, unmap)?;
        MAP.patch(&vtable.Map, map)?;
        UPDATE.patch(&vtable.UpdateSubresource, update)
    }
}

/// What the app gave its shaders for the next draw.
pub unsafe fn bound(context: &ID3D11DeviceContext) -> Constants {
    let mut vertex: [Option<ID3D11Buffer>; 3] = Default::default();
    let mut pixel: [Option<ID3D11Buffer>; 1] = Default::default();
    unsafe {
        context.VSGetConstantBuffers(0, Some(&mut vertex));
        context.PSGetConstantBuffers(4, Some(&mut pixel));
    }
    with(|buffers| {
        let content = |buffer: &Option<ID3D11Buffer>| {
            let address = buffer.as_ref()?.as_raw() as usize;
            Some(*buffers.get(&address)?.content)
        };
        Constants {
            camera: content(&vertex[0]),
            object: content(&vertex[1]),
            lighting: content(&vertex[2]),
            material: content(&pixel[0]),
        }
    })
}

/// The camera for the next draw, as the address of its buffer and the number of writes to that.
pub unsafe fn bound_camera(context: &ID3D11DeviceContext) -> Option<(usize, u64)> {
    let mut buffer: [Option<ID3D11Buffer>; 1] = Default::default();
    unsafe { context.VSGetConstantBuffers(0, Some(&mut buffer)) };
    let address = buffer[0].as_ref()?.as_raw() as usize;
    with(|buffers| Some((address, buffers.get(&address)?.version)))
}

pub fn with_vertex_buffers<R>(action: impl FnOnce(&mut Buffers) -> R) -> R {
    let mut buffers = VERTEX_BUFFERS
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    action(buffers.get_or_insert_default())
}

fn with<R>(action: impl FnOnce(&mut QuickMap<usize, Buffer>) -> R) -> R {
    let mut buffers = BUFFERS.lock().unwrap_or_else(PoisonError::into_inner);
    action(buffers.get_or_insert_default())
}

/// The size of a constant buffer that is small enough.
unsafe fn small(resource: *mut c_void) -> Option<usize> {
    let resource = unsafe { ID3D11Resource::from_raw_borrowed(&resource) }?;
    if unsafe { resource.GetType() } != D3D11_RESOURCE_DIMENSION_BUFFER {
        return None;
    }
    // Every resource with this dimension is a buffer.
    let buffer = unsafe { ID3D11Buffer::from_raw_borrowed(&*ptr::from_ref(resource).cast()) }?;
    let mut desc = D3D11_BUFFER_DESC::default();
    unsafe { buffer.GetDesc(&mut desc) };
    let size = desc.ByteWidth as usize;
    let constants = desc.BindFlags & D3D11_BIND_CONSTANT_BUFFER.0 as u32 != 0;
    (constants && size <= size_of::<Block>()).then_some(size)
}

fn entry(buffers: &mut QuickMap<usize, Buffer>, resource: *mut c_void, size: usize) -> &mut Buffer {
    let buffer = buffers.entry(resource as usize).or_insert_with(|| Buffer {
        content: Box::new(Block::ZERO),
        version: 0,
        size,
        mapped: None,
    });
    buffer.size = size;
    buffer.version += 1;
    buffer
}

unsafe extern "system" fn create(
    this: *mut c_void,
    desc: *const D3D11_BUFFER_DESC,
    data: *const D3D11_SUBRESOURCE_DATA,
    out: *mut *mut c_void,
) -> HRESULT {
    let result = unsafe { CREATE.get()(this, desc, data, out) };
    if result.is_ok()
        && let Some(desc) = unsafe { desc.as_ref() }
        && desc.BindFlags & D3D11_BIND_VERTEX_BUFFER.0 as u32 != 0
        && let Some(buffer) = unsafe { out.as_ref() }
    {
        with_vertex_buffers(|buffers| buffers.made(*buffer as usize, desc.ByteWidth));
    }
    result
}

unsafe extern "system" fn map(
    this: *mut c_void,
    resource: *mut c_void,
    subresource: u32,
    kind: D3D11_MAP,
    flags: u32,
    out: *mut D3D11_MAPPED_SUBRESOURCE,
) -> HRESULT {
    let result = unsafe { MAP.get()(this, resource, subresource, kind, flags, out) };
    // The app gets our memory, as reading from the GPU's would be slow.
    if result.is_ok()
        && kind == D3D11_MAP_WRITE_DISCARD
        && let Some(out) = unsafe { out.as_mut() }
        && let Some(size) = unsafe { small(resource) }
    {
        with(|buffers| {
            let buffer = entry(buffers, resource, size);
            buffer.mapped = Some(out.pData as usize);
            out.pData = ptr::from_mut(&mut *buffer.content).cast();
        });
    }
    result
}

unsafe extern "system" fn unmap(this: *mut c_void, resource: *mut c_void, subresource: u32) {
    with(|buffers| {
        if let Some(buffer) = buffers.get_mut(&(resource as usize))
            && let Some(target) = buffer.mapped.take()
        {
            // D3D11 gave us this memory for `size` bytes, and it is still mapped.
            unsafe {
                ptr::copy_nonoverlapping(
                    ptr::from_ref(&*buffer.content).cast::<u8>(),
                    target as *mut u8,
                    buffer.size,
                );
            }
        }
    });
    unsafe { UNMAP.get()(this, resource, subresource) }
}

unsafe extern "system" fn update(
    this: *mut c_void,
    resource: *mut c_void,
    subresource: u32,
    range: *const D3D11_BOX,
    data: *const c_void,
    row: u32,
    depth: u32,
) {
    // Constant buffers can only be updated as a whole.
    if range.is_null()
        && !data.is_null()
        && let Some(size) = unsafe { small(resource) }
    {
        with(|buffers| {
            let target = &mut *entry(buffers, resource, size).content;
            // The app has to pass as many bytes as the buffer has.
            unsafe {
                ptr::copy_nonoverlapping(data.cast::<u8>(), ptr::from_mut(target).cast(), size);
            }
        });
    }
    unsafe { UPDATE.get()(this, resource, subresource, range, data, row, depth) }
}
