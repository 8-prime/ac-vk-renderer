//! Keeps what the app shows in a file, for tests: with `$ACVK_HOOK_PICTURE` set to a path, the next frame is written there
//! as a BMP file whenever there is none.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;

use crate::log;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

/// Looking for the file takes time.
const FRAMES: u64 = 16;

static PATH: OnceLock<Option<PathBuf>> = OnceLock::new();

/// To be called before the backbuffer is shown.
pub fn keep(backbuffer: &ID3D11Texture2D, frame: u64) {
    let path = PATH.get_or_init(|| std::env::var_os("ACVK_HOOK_PICTURE").map(PathBuf::from));
    if let Some(path) = path
        && frame.is_multiple_of(FRAMES)
        && !path.exists()
        && let Err(error) = write(backbuffer, path)
    {
        log!("picture: {error}");
    }
}

fn write(backbuffer: &ID3D11Texture2D, path: &Path) -> Result<()> {
    let mut desc = D3D11_TEXTURE2D_DESC::default();
    unsafe { backbuffer.GetDesc(&mut desc) };
    let red_first = match desc.Format {
        DXGI_FORMAT_R8G8B8A8_UNORM | DXGI_FORMAT_R8G8B8A8_UNORM_SRGB => true,
        DXGI_FORMAT_B8G8R8A8_UNORM | DXGI_FORMAT_B8G8R8A8_UNORM_SRGB => false,
        other => return Err(format!("format {} is not supported", other.0).into()),
    };
    if desc.SampleDesc.Count != 1 {
        return Err("several samples are not supported".into());
    }
    let (width, height) = (desc.Width as usize, desc.Height as usize);
    let size = width * height * 4;
    // With its top row first.
    let mut file = b"BM".to_vec();
    file.extend((54 + size as u32).to_le_bytes());
    for number in [0, 54, 40, desc.Width, (-(desc.Height as i32)) as u32] {
        file.extend(u32::to_le_bytes(number));
    }
    file.extend([1, 0, 32, 0]);
    file.extend([0; 24]);
    unsafe {
        let device = backbuffer.GetDevice()?;
        let context = device.GetImmediateContext()?;
        let desc = D3D11_TEXTURE2D_DESC {
            Usage: D3D11_USAGE_STAGING,
            BindFlags: 0,
            CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
            MiscFlags: 0,
            ..desc
        };
        let mut copy = None;
        device.CreateTexture2D(&desc, None, Some(&mut copy))?;
        let copy = copy.ok_or("no texture")?;
        context.CopyResource(&copy, backbuffer);
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        context.Map(&copy, 0, D3D11_MAP_READ, 0, Some(&mut mapped))?;
        for y in 0..height {
            let row = mapped.pData.byte_add(y * mapped.RowPitch as usize);
            let row = std::slice::from_raw_parts(row.cast::<[u8; 4]>(), width);
            file.extend(row.iter().flat_map(|[a, b, c, _]| match red_first {
                true => [*c, *b, *a, 255],
                false => [*a, *b, *c, 255],
            }));
        }
        context.Unmap(&copy, 0);
    }
    // Nobody is to find half of it.
    let part = path.with_extension("part");
    std::fs::write(&part, file)?;
    std::fs::rename(&part, path)?;
    Ok(())
}
