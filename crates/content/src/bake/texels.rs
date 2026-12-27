//! Small versions of textures that the CPU can read.

use acvk_renderer::ash::vk::Format;
use acvk_renderer::scene::Texture;
use glam::{Vec2, Vec3, Vec4};

/// Not larger than this.
const SIZE: u32 = 64;

/// As linear colours.
pub struct Small {
    width: usize,
    height: usize,
    texels: Vec<Vec4>,
    /// The colour counts as much as it covers.
    pub mean: Vec4,
    /// Of all four channels, for textures whose alpha is something else.
    pub plain_mean: Vec4,
}

impl Small {
    /// `None` for formats that we cannot read.
    pub fn new(texture: &Texture) -> Option<Self> {
        let size = |level: usize| {
            let side = |size: u32| (size >> level).max(1);
            (side(texture.width), side(texture.height))
        };
        let last = texture.levels.len().checked_sub(1)?;
        let small = |level: &usize| size(*level).0.max(size(*level).1) <= SIZE;
        let level = (0..=last).find(small).unwrap_or(last);
        let (width, height) = size(level);
        let (width, height) = (width as usize, height as usize);
        let raw = read(texture.format, width, height, &texture.levels[level])?;
        // Some textures only have their full size, so there may be millions.
        let linear: [f32; 256] = std::array::from_fn(|x| {
            let x = x as f32 / 255.0;
            if !texture.color {
                x
            } else if x <= 0.04045 {
                x / 12.92
            } else {
                ((x + 0.055) / 1.055).powf(2.4)
            }
        });
        let texels = raw.into_iter().map(|[r, g, b, a]| {
            let [r, g, b] = [r, g, b].map(|x| linear[usize::from(x)]);
            Vec4::new(r, g, b, f32::from(a) / 255.0)
        });
        let texels: Vec<_> = texels.collect();
        Some(Self {
            width,
            height,
            mean: mean(&texels),
            plain_mean: texels.iter().sum::<Vec4>() / texels.len() as f32,
            texels,
        })
    }

    /// The mean colour, where bright texels count more. Large pictures of terrain have black parts that no mesh uses, and
    /// these do not count. The same as the mean for even textures.
    pub fn bright_mean(&self) -> Vec3 {
        let colors = self.texels.iter().map(|texel| texel.truncate());
        let (sum, weights) = colors.fold((Vec3::ZERO, 0.0), |(sum, weights), color| {
            let weight = color.element_sum();
            (sum + color * weight, weights + weight)
        });
        sum / weights.max(1e-6)
    }

    /// The texel at a place, with repetitions.
    pub fn at(&self, uv: Vec2) -> Vec4 {
        let part = uv - uv.floor();
        let x = (part.x * self.width as f32) as usize;
        let y = (part.y * self.height as f32) as usize;
        self.texels[y.min(self.height - 1) * self.width + x.min(self.width - 1)]
    }
}

fn mean(texels: &[Vec4]) -> Vec4 {
    let sum: Vec4 = texels
        .iter()
        .map(|t| (t.truncate() * t.w).extend(t.w))
        .sum();
    if sum.w <= 0.0 {
        let colors: Vec3 = texels.iter().map(|t| t.truncate()).sum();
        return (colors / texels.len() as f32).extend(0.0);
    }
    (sum.truncate() / sum.w).extend(sum.w / texels.len() as f32)
}

fn read(format: Format, width: usize, height: usize, data: &[u8]) -> Option<Vec<[u8; 4]>> {
    let swapped = match format {
        Format::R8G8B8A8_UNORM => false,
        Format::B8G8R8A8_UNORM => true,
        Format::BC1_RGBA_UNORM_BLOCK => {
            return blocks(width, height, data, 8, |block| color_block(block, true));
        }
        Format::BC2_UNORM_BLOCK => {
            return blocks(width, height, data, 16, |block| {
                let mut texels = color_block(&block[8..], false);
                for (i, texel) in texels.iter_mut().enumerate() {
                    texel[3] = (block[i / 2] >> (4 * (i % 2)) & 15) * 17;
                }
                texels
            });
        }
        Format::BC3_UNORM_BLOCK => {
            return blocks(width, height, data, 16, |block| {
                let mut texels = color_block(&block[8..], false);
                for (texel, alpha) in texels.iter_mut().zip(alpha_block(block)) {
                    texel[3] = alpha;
                }
                texels
            });
        }
        _ => return None,
    };
    let texels = data.as_chunks().0.iter().take(width * height);
    let texels: Vec<_> = texels
        .map(|&[r, g, b, a]| if swapped { [b, g, r, a] } else { [r, g, b, a] })
        .collect();
    (texels.len() == width * height).then_some(texels)
}

/// Reads blocks of 4x4 texels.
fn blocks(
    width: usize,
    height: usize,
    data: &[u8],
    size: usize,
    read: impl Fn(&[u8]) -> [[u8; 4]; 16],
) -> Option<Vec<[u8; 4]>> {
    let across = width.div_ceil(4);
    if data.len() < across * height.div_ceil(4) * size {
        return None;
    }
    let mut texels = vec![[0; 4]; width * height];
    for (i, block) in data.chunks_exact(size).enumerate() {
        for (j, texel) in read(block).into_iter().enumerate() {
            let (x, y) = (i % across * 4 + j % 4, i / across * 4 + j / 4);
            if x < width && y < height {
                texels[y * width + x] = texel;
            }
        }
    }
    Some(texels)
}

fn color_block(block: &[u8], may_be_clear: bool) -> [[u8; 4]; 16] {
    let ends = [0, 2].map(|at| u16::from_le_bytes([block[at], block[at + 1]]));
    let [a, b] = ends.map(|end| {
        let part = |shift: u32, bits: u32| {
            let most = (1 << bits) - 1;
            (u32::from(end >> shift) & most) * 255 / most
        };
        [part(11, 5), part(5, 6), part(0, 5)]
    });
    let mix = |x: u32, y: u32| {
        let [r, g, b] = [0, 1, 2].map(|i| ((a[i] * x + b[i] * y) / (x + y)) as u8);
        [r, g, b, 255]
    };
    let colors = if ends[0] > ends[1] || !may_be_clear {
        [mix(1, 0), mix(0, 1), mix(2, 1), mix(1, 2)]
    } else {
        [mix(1, 0), mix(0, 1), mix(1, 1), [0; 4]]
    };
    std::array::from_fn(|i| colors[usize::from(block[4 + i / 4] >> (2 * (i % 4)) & 3)])
}

fn alpha_block(block: &[u8]) -> [u8; 16] {
    let (a, b) = (u32::from(block[0]), u32::from(block[1]));
    let bits = block[2..8]
        .iter()
        .rev()
        .fold(0_u64, |bits, byte| bits << 8 | u64::from(*byte));
    std::array::from_fn(|i| {
        let value = match (bits >> (3 * i) & 7) as u32 {
            0 => a,
            1 => b,
            code if a > b => ((8 - code) * a + (code - 1) * b) / 7,
            6 => 0,
            7 => 255,
            code => ((6 - code) * a + (code - 1) * b) / 5,
        };
        value as u8
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_are_read() {
        // Red and blue. The rows are red, blue, a third blue and two thirds blue.
        let mut block = vec![0x00, 0xf8, 0x1f, 0x00, 0x00, 0x55, 0xaa, 0xff];
        let texels = read(Format::BC1_RGBA_UNORM_BLOCK, 4, 4, &block).unwrap();
        let rows: Vec<_> = texels.chunks(4).map(|row| row[2]).collect();
        let expected = [
            [255, 0, 0, 255],
            [0, 0, 255, 255],
            [170, 0, 85, 255],
            [85, 0, 170, 255],
        ];
        assert_eq!(rows, expected);
        // With alpha from 255 to 0: the first texel has the code 1, the others 0.
        let mut with_alpha = vec![255, 0, 1, 0, 0, 0, 0, 0];
        with_alpha.append(&mut block);
        let texels = read(Format::BC3_UNORM_BLOCK, 3, 2, &with_alpha).unwrap();
        assert_eq!(texels.len(), 6);
        assert_eq!((texels[0][3], texels[1][3], texels[3][2]), (0, 255, 255));
        assert!(read(Format::BC3_UNORM_BLOCK, 8, 8, &with_alpha).is_none());
    }

    #[test]
    fn colours_are_linear_and_clear_parts_do_not_count() {
        let texture = Texture {
            format: Format::R8G8B8A8_UNORM,
            color: true,
            width: 2,
            height: 1,
            levels: vec![vec![188, 188, 188, 255, 0, 0, 0, 0].into()],
        };
        let small = Small::new(&texture).unwrap();
        assert!((small.at(Vec2::new(-1.8, 7.0)).x - 0.5).abs() < 0.01);
        let mean = small.mean;
        assert!((mean.x - 0.5).abs() < 0.01 && mean.w == 0.5);
        // Here it is the black that does not count.
        assert!((small.plain_mean.x - 0.25).abs() < 0.01);
        assert!((small.bright_mean().x - 0.5).abs() < 0.01);
    }
}
