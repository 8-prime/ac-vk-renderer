//! DDS textures. Block-compressed data is passed on as it is, other formats become RGBA8.

use std::borrow::Cow;

use acvk_renderer::ash::vk::{self, Format};
use acvk_renderer::scene::Texture;

use crate::Result;

const HEADER: usize = 128;
const DX10_HEADER: usize = 20;
const MAX_SIZE: u32 = 16384;

const PIXEL_FOURCC: u32 = 0x4;
const PIXEL_RGB: u32 = 0x40;
const PIXEL_LUMINANCE: u32 = 0x20000;
const PIXEL_ALPHA_ONLY: u32 = 0x2;
const PIXEL_ALPHA: u32 = 0x1;

enum Layout {
    Native(Format),
    Masks(Masks),
}

/// Where the channels are in a pixel.
struct Masks {
    bytes: usize,
    /// Red, green, blue, alpha. 0 if there is none: black, or opaque.
    channels: [u32; 4],
}

/// Reads the first image of a file with all its mip levels, as a colour. Cube maps give their first
/// side.
pub fn parse(data: &[u8]) -> Result<Texture<'_>> {
    if data.len() < HEADER || !data.starts_with(b"DDS ") {
        return Err("not a DDS file".into());
    }
    let field = |at: usize| u32::from_le_bytes(data[at..at + 4].try_into().expect("4 bytes"));
    let (height, width) = (field(12), field(16));
    if !(1..=MAX_SIZE).contains(&width) || !(1..=MAX_SIZE).contains(&height) {
        return Err(format!("DDS with a size of {width}x{height}").into());
    }
    let flags = field(80);
    let mut start = HEADER;
    let layout = if flags & PIXEL_FOURCC != 0 {
        Layout::Native(match &data[84..88] {
            b"DXT1" => Format::BC1_RGBA_UNORM_BLOCK,
            b"DXT2" | b"DXT3" => Format::BC2_UNORM_BLOCK,
            b"DXT4" | b"DXT5" => Format::BC3_UNORM_BLOCK,
            b"ATI1" | b"BC4U" => Format::BC4_UNORM_BLOCK,
            b"ATI2" | b"BC5U" => Format::BC5_UNORM_BLOCK,
            b"DX10" if data.len() >= HEADER + DX10_HEADER => {
                start += DX10_HEADER;
                dxgi_format(field(HEADER))?
            }
            other => {
                let name = String::from_utf8_lossy(other);
                return Err(format!("DDS format {name:?} is not supported").into());
            }
        })
    } else {
        let bits = field(88);
        if !matches!(bits, 8 | 16 | 24 | 32) {
            return Err(format!("DDS with {bits} bits per pixel").into());
        }
        let mut channels = [field(92), field(96), field(100), field(104)];
        if flags & PIXEL_LUMINANCE != 0 {
            channels[1] = channels[0];
            channels[2] = channels[0];
        } else if flags & (PIXEL_RGB | PIXEL_ALPHA_ONLY) == 0 {
            return Err(format!("DDS with pixel flags {flags:#x}").into());
        }
        if flags & (PIXEL_ALPHA | PIXEL_ALPHA_ONLY) == 0 {
            channels[3] = 0;
        }
        Layout::Masks(Masks {
            bytes: bits as usize / 8,
            channels,
        })
    };

    // Some files have fewer levels than they say, or than a full chain has. Use what is there.
    let most = width.max(height).ilog2() + 1;
    let mut rest = &data[start..];
    let mut levels = Vec::new();
    for level in 0..field(28).clamp(1, most) {
        let (width, height) = ((width >> level).max(1), (height >> level).max(1));
        let size = match &layout {
            Layout::Native(format) => {
                Texture::level_size(*format, width, height).ok_or("unexpected format")?
            }
            Layout::Masks(masks) => width as usize * height as usize * masks.bytes,
        };
        let Some((bytes, after)) = rest.split_at_checked(size) else {
            break;
        };
        rest = after;
        levels.push(match &layout {
            Layout::Native(_) => Cow::Borrowed(bytes),
            Layout::Masks(masks) => Cow::Owned(masks.to_rgba(bytes)),
        });
    }
    if levels.is_empty() {
        return Err("the DDS file is too short".into());
    }
    let format = match layout {
        Layout::Native(format) => format,
        Layout::Masks(_) => Format::R8G8B8A8_UNORM,
    };
    Ok(Texture {
        format,
        color: true,
        width,
        height,
        levels,
    })
}

/// sRGB variants are treated as plain ones, as the use of a texture decides what it is, not the file.
fn dxgi_format(format: u32) -> Result<vk::Format> {
    Ok(match format {
        28 | 29 => Format::R8G8B8A8_UNORM,
        71 | 72 => Format::BC1_RGBA_UNORM_BLOCK,
        74 | 75 => Format::BC2_UNORM_BLOCK,
        77 | 78 => Format::BC3_UNORM_BLOCK,
        80 => Format::BC4_UNORM_BLOCK,
        83 => Format::BC5_UNORM_BLOCK,
        87 | 91 => Format::B8G8R8A8_UNORM,
        98 | 99 => Format::BC7_UNORM_BLOCK,
        _ => return Err(format!("DDS with DXGI format {format} is not supported").into()),
    })
}

impl Masks {
    fn to_rgba(&self, bytes: &[u8]) -> Vec<u8> {
        let channels = self.channels.map(|mask| (mask, mask.trailing_zeros()));
        let mut rgba = Vec::with_capacity(bytes.len() / self.bytes * 4);
        for pixel in bytes.chunks_exact(self.bytes) {
            let mut value = [0; 4];
            value[..self.bytes].copy_from_slice(pixel);
            let value = u32::from_le_bytes(value);
            for (i, (mask, shift)) in channels.into_iter().enumerate() {
                rgba.push(if mask == 0 {
                    if i == 3 { 255 } else { 0 }
                } else {
                    let (value, most) = ((value & mask) >> shift, mask >> shift);
                    (u64::from(value) * 255 / u64::from(most)) as u8
                });
            }
        }
        rgba
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(
        size: (u32, u32),
        levels: u32,
        flags: u32,
        fourcc: &[u8; 4],
        masks: [u32; 5],
    ) -> Vec<u8> {
        let mut data = b"DDS ".to_vec();
        data.resize(HEADER, 0);
        let mut set =
            |at: usize, value: u32| data[at..at + 4].copy_from_slice(&value.to_le_bytes());
        set(12, size.1);
        set(16, size.0);
        set(28, levels);
        set(80, flags);
        for (i, mask) in masks.into_iter().enumerate() {
            set(88 + i * 4, mask);
        }
        data[84..88].copy_from_slice(fourcc);
        data
    }

    #[test]
    fn keeps_compressed_levels() {
        let mut data = file((8, 4), 4, PIXEL_FOURCC, b"DXT5", [0; 5]);
        data.extend([1; 32]);
        data.extend([2; 16]);
        data.extend([3; 16]);
        // The last level is missing.
        data.extend([4; 15]);
        let texture = parse(&data).unwrap();
        assert_eq!(texture.format, Format::BC3_UNORM_BLOCK);
        assert_eq!((texture.width, texture.height), (8, 4));
        let sizes: Vec<_> = texture.levels.iter().map(|l| (l.len(), l[0])).collect();
        assert_eq!(sizes, [(32, 1), (16, 2), (16, 3)]);
    }

    #[test]
    fn converts_plain_pixels() {
        // 24 bits, blue first, as most normal maps are.
        let mut data = file(
            (1, 1),
            0,
            PIXEL_RGB,
            &[0; 4],
            [24, 0xff0000, 0xff00, 0xff, 0],
        );
        data.extend([1, 2, 3]);
        assert_eq!(*parse(&data).unwrap().levels[0], [3, 2, 1, 255]);
        // 16 bits, 4 for each channel.
        let masks = [16, 0xf00, 0xf0, 0xf, 0xf000];
        let mut data = file((1, 1), 1, PIXEL_RGB | PIXEL_ALPHA, &[0; 4], masks);
        data.extend(0x8f0fu16.to_le_bytes());
        assert_eq!(*parse(&data).unwrap().levels[0], [255, 0, 255, 136]);
        let mut data = file((1, 1), 1, PIXEL_LUMINANCE, &[0; 4], [8, 0xff, 0, 0, 0]);
        data.push(77);
        assert_eq!(*parse(&data).unwrap().levels[0], [77, 77, 77, 255]);
    }

    #[test]
    fn broken_files_are_errors() {
        let mut data = file((8, 8), 1, PIXEL_FOURCC, b"DXT1", [0; 5]);
        data.extend([0; 31]);
        for length in 0..data.len() {
            assert!(parse(&data[..length]).is_err(), "{length} bytes");
        }
        data.push(0);
        assert!(parse(&data).is_ok());
        for (at, value) in [(12, 0), (12, u32::MAX), (84, 0x3158_5444)] {
            let mut data = data.clone();
            data[at..at + 4].copy_from_slice(&value.to_le_bytes());
            assert!(parse(&data).is_err());
        }
        // No panic for any value of any field.
        for at in 0..HEADER {
            for value in [0, 1, 0x20, 0x40, 0x7f, 0xff] {
                let mut data = data.clone();
                data[at] = value;
                let _ = parse(&data);
            }
        }
    }
}
