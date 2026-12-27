//! How much of the sky each place sees, and which surfaces it sees instead. Baked once for a track, and lit
//! again whenever the sun moves.
//!
//! The space around the track is divided into bricks. Each has a grid of points that know how much of the
//! sky is open to them, and a coarser one of points that know what 64 rays hit. Both keep a value and its
//! change with the direction: `x + yzw * normal`.

use std::sync::Arc;

use ash::vk;
use glam::{UVec3, Vec3, Vec4};

use crate::atmosphere::{SkyLight, brightness};
use crate::buffer::{Buffer, bytes};
use crate::passes::{Passes, Use};
use crate::{Commands, Device, Image, ImageDesc, Result};

/// Rays of each point, and directions of the sun that surfaces know about.
pub const RAYS: usize = 64;

/// See the module. World space is divided into bricks from `corner` on.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LightVolume {
    pub corner: Vec3,
    /// The number of bricks along each axis.
    pub cells: UVec3,
    /// For each cell, along x first, then y, then z: the number of its brick or `NONE`.
    pub bricks: Vec<u32>,
    /// For `OPEN_POINTS` of each brick: how much light of an even sky a surface gets. The first number is 255
    /// for 1, the others are 0 at 128 and 0.5 at 255.
    pub open: Vec<[u8; 4]>,
    /// For `LIGHT_POINTS` of each brick: which entry of `rays` it has. Neighbours share them.
    pub points: Vec<u32>,
    /// What the rays along `ray_directions` hit: a patch, `SKY` or `LAND`.
    pub rays: Vec<[u32; RAYS]>,
    /// For each entry of `rays`: from 0 to 1, how much it is taken to be on an open field. The bricks end where
    /// this is 1, so that nobody sees the border.
    pub faded: Vec<f32>,
    pub patches: Vec<Patch>,
}

/// A piece of the track's surface, a few metres wide.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Patch {
    pub normal: Vec3,
    /// The part of the light that it reflects.
    pub color: Vec3,
    /// A bit for each of the `sun_directions` from which the sun reaches it.
    pub sun: [u32; 2],
    /// The closest entry of `LightVolume::rays`, for light that is reflected twice.
    pub point: u32,
}

// Without padding.
const _: () = assert!(size_of::<Patch>() == 36);

/// A value and its change with the direction, for each colour.
type Light = [Vec3; 4];

impl LightVolume {
    /// In metres.
    pub const BRICK: Vec3 = Vec3::new(8.0, 4.0, 8.0);
    /// What fits into a texture, as all Vulkan devices can have 256 texels along each side.
    pub const MAX_BRICKS: usize = OPEN_ROW.pow(3);
    /// Points along each edge of a brick, with those at both ends.
    pub const OPEN_EDGE: usize = 5;
    pub const OPEN_POINTS: usize = Self::OPEN_EDGE.pow(3);
    pub const LIGHT_EDGE: usize = 3;
    pub const LIGHT_POINTS: usize = Self::LIGHT_EDGE.pow(3);
    pub const NONE: u32 = u32::MAX;
    pub const SKY: u32 = u32::MAX;
    /// Below the horizon, where nothing was hit.
    pub const LAND: u32 = u32::MAX - 1;

    pub fn brick_count(&self) -> usize {
        self.open.len() / Self::OPEN_POINTS
    }

    /// Whether all parts have the right size and refer to something that exists.
    pub fn check(&self) -> Result<()> {
        let bricks = self.brick_count();
        let cells = self.cells.to_array().map(u64::from);
        let cells = cells[0].checked_mul(cells[1]);
        let cells = cells.and_then(|c| c.checked_mul(u64::from(self.cells.z)));
        let points = self.rays.len();
        let valid = cells == Some(self.bricks.len() as u64)
            && self.open.len() == bricks * Self::OPEN_POINTS
            && self.points.len() == bricks * Self::LIGHT_POINTS
            && self.faded.len() == points
            && self.corner.is_finite()
            && self
                .bricks
                .iter()
                .all(|b| *b == Self::NONE || (*b as usize) < bricks)
            && self.points.iter().all(|p| (*p as usize) < points)
            && self.patches.iter().all(|p| (p.point as usize) < points)
            && self
                .rays
                .as_flattened()
                .iter()
                .all(|r| *r >= Self::LAND || (*r as usize) < self.patches.len());
        if valid {
            Ok(())
        } else {
            Err("the light volume refers to something that does not exist".into())
        }
    }

    /// The light at all points, for a sky and a sun. `sun` is the light on a surface that faces it.
    fn lit(&self, sky: &SkyLight, sun: Vec3) -> Vec<Light> {
        let weights = sun_weights(sky.to_sun);
        let [land, land_up] = sky.land();
        let open_field = [land, Vec3::ZERO, land_up, Vec3::ZERO];
        let threads = std::thread::available_parallelism().map_or(1, usize::from);
        let directions = ray_directions();
        let mut points = vec![[Vec3::ZERO; 4]; self.rays.len()];
        // The second time, the patches reflect what they got from others the first time.
        for _ in 0..2 {
            let mut patches = vec![Vec3::ZERO; self.patches.len()];
            let known = &points;
            parallel(&mut patches, threads, |i, light| {
                let patch = &self.patches[i];
                let facing = patch.normal.dot(sky.to_sun).max(0.0) / std::f32::consts::PI;
                let reaches: f32 = weights
                    .iter()
                    .filter(|(bit, _)| patch.sun[bit / 32] >> (bit % 32) & 1 != 0)
                    .map(|(_, weight)| weight)
                    .sum();
                let open = self.openness(patch.point as usize, patch.normal);
                *light = patch.color
                    * (sun * facing * reaches
                        + sky.light_from_above(patch.normal) * open
                        + towards(&known[patch.point as usize], patch.normal));
            });
            let mut next = vec![[Vec3::ZERO; 4]; self.rays.len()];
            parallel(&mut next, threads, |i, light| {
                let mut sum = [Vec3::ZERO; 4];
                for (hit, direction) in self.rays[i].iter().zip(&directions) {
                    let light = match *hit {
                        Self::SKY => continue,
                        Self::LAND => sky.ground,
                        patch => patches[patch as usize],
                    } / RAYS as f32;
                    sum[0] += light;
                    for axis in 0..3 {
                        sum[axis + 1] += light * 2.0 * direction[axis];
                    }
                }
                *light =
                    std::array::from_fn(|part| sum[part].lerp(open_field[part], self.faded[i]));
            });
            points = next;
        }
        points
    }

    /// The part of the sky's light that a surface at a point gets.
    fn openness(&self, point: usize, normal: Vec3) -> f32 {
        let mut open = Vec4::ZERO;
        for (hit, direction) in self.rays[point].iter().zip(ray_directions()) {
            if *hit == Self::SKY {
                open += (2.0 * direction).extend(1.0) / RAYS as f32;
            }
        }
        part_of_open(open.w + open.truncate().dot(normal), normal)
    }

    /// How open a place is, and the brightness of the light from things around, as `x + yzw * normal`.
    /// `None` outside of the bricks.
    fn at(&self, light: &[Light], place: Vec3) -> Option<[Vec4; 2]> {
        let (brick, part) = self.brick(place)?;
        let light = blend(part, Self::LIGHT_EDGE, |i| {
            let light = &light[self.points[brick * Self::LIGHT_POINTS + i] as usize];
            Vec4::from_array(light.map(brightness))
        });
        Some([self.open_in(brick, part), light])
    }

    /// The part of the sky's light that the ground would get at a place. `None` outside of the bricks.
    pub fn open_above(&self, place: Vec3) -> Option<f32> {
        let (brick, part) = self.brick(place)?;
        let open = self.open_in(brick, part);
        Some((open.x + open.z).clamp(0.0, 1.0))
    }

    /// The bits of `Patch::sun` for the ground below a place. `None` where that is not known.
    pub fn sun_below(&self, place: Vec3) -> Option<[u32; 2]> {
        let (brick, part) = self.brick(place)?;
        let edge = Self::LIGHT_EDGE;
        let at = (part * (edge - 1) as f32).round().as_uvec3();
        let at = (at.z as usize * edge + at.y as usize) * edge + at.x as usize;
        let rays = self.rays[self.points[brick * Self::LIGHT_POINTS + at] as usize];
        // The last directions are those that point down.
        let hits = rays.iter().rev().take(RAYS / 4);
        let mut patches = hits.filter_map(|hit| self.patches.get(*hit as usize));
        let ground = patches.find(|patch| patch.normal.y > 0.5)?;
        Some(ground.sun)
    }

    fn open_in(&self, brick: usize, part: Vec3) -> Vec4 {
        blend(part, Self::OPEN_EDGE, |i| {
            decode(self.open[brick * Self::OPEN_POINTS + i])
        })
    }

    /// Which brick a place is in, and where in it, from 0 to 1.
    fn brick(&self, place: Vec3) -> Option<(usize, Vec3)> {
        let at = (place - self.corner) / Self::BRICK;
        if at.min_element() < 0.0 || at.cmpge(self.cells.as_vec3()).any() {
            return None;
        }
        let cell = at.as_uvec3();
        let index = (cell.z * self.cells.y + cell.y) * self.cells.x + cell.x;
        let brick = self.bricks[index as usize];
        if brick == Self::NONE {
            return None;
        }
        Some((brick as usize, at.fract()))
    }
}

fn decode(open: [u8; 4]) -> Vec4 {
    let [value, x, y, z] = open.map(f32::from);
    Vec4::new(
        value / 255.0,
        (x - 128.0) / 254.0,
        (y - 128.0) / 254.0,
        (z - 128.0) / 254.0,
    )
}

/// The mean of the closest 8 of `edge`^3 points.
fn blend(part: Vec3, edge: usize, point: impl Fn(usize) -> Vec4) -> Vec4 {
    let at = part * (edge - 1) as f32;
    let first = at.floor().min(Vec3::splat((edge - 2) as f32));
    let share = at - first;
    let first = first.as_uvec3();
    let mut sum = Vec4::ZERO;
    for corner in 0..8 {
        let step = UVec3::new(corner & 1, corner >> 1 & 1, corner >> 2);
        let weight = (step.as_vec3() * share + (1.0 - step.as_vec3()) * (1.0 - share))
            .to_array()
            .iter()
            .product::<f32>();
        let [x, y, z] = (first + step).to_array().map(|x| x as usize);
        sum += point((z * edge + y) * edge + x) * weight;
    }
    sum
}

/// The light on a surface at a point.
fn towards(light: &Light, normal: Vec3) -> Vec3 {
    let sum = light[0] + light[1] * normal.x + light[2] * normal.y + light[3] * normal.z;
    sum.max(Vec3::ZERO)
}

/// Compares with what a surface would see on an open field. light.glsl does the same.
fn part_of_open(value: f32, normal: Vec3) -> f32 {
    (value / (0.5 + 0.5 * normal.y).max(0.02)).clamp(0.0, 1.0)
}

/// `count` directions between two heights, evenly spread.
fn spread(count: usize, low: f32, high: f32) -> impl Iterator<Item = Vec3> {
    (0..count).map(move |i| {
        let up = low + (high - low) * (i as f32 + 0.5) / count as f32;
        let level = (1.0 - up * up).sqrt();
        let (z, x) = (i as f32 * 2.399_963).sin_cos();
        Vec3::new(x * level, up, z * level)
    })
}

/// Evenly in all directions.
pub fn ray_directions() -> [Vec3; RAYS] {
    let mut directions = spread(RAYS, 1.0, -1.0);
    std::array::from_fn(|_| directions.next().expect("enough"))
}

/// Evenly over the sky.
pub fn sun_directions() -> [Vec3; RAYS] {
    let mut directions = spread(RAYS, 1.0, 0.0);
    std::array::from_fn(|_| directions.next().expect("enough"))
}

/// The known directions close to that of the sun, with weights that add up to 1.
pub fn sun_weights(to_sun: Vec3) -> Vec<(usize, f32)> {
    /// Cosine of the angle from which on directions do not count: about twice their distance.
    const FAR: f32 = 0.93;
    let near = sun_directions().map(|d| (d.dot(to_sun) - FAR).max(0.0));
    let sum: f32 = near.iter().sum();
    let used = near.into_iter().enumerate().filter(|(_, w)| *w > 0.0);
    used.map(|(i, weight)| (i, weight / sum)).collect()
}

/// Calls `fill` for each entry with its number.
fn parallel<T: Send>(data: &mut [T], threads: usize, fill: impl Fn(usize, &mut T) + Sync) {
    let size = data.len().div_ceil(threads).max(1);
    std::thread::scope(|scope| {
        for (number, chunk) in data.chunks_mut(size).enumerate() {
            let fill = &fill;
            scope.spawn(move || {
                for (i, entry) in (number * size..).zip(chunk) {
                    fill(i, entry);
                }
            });
        }
    });
}

/// With a sign, unlike the one for light.
fn half_float(value: f32) -> u16 {
    let sign = if value < 0.0 { 0x8000 } else { 0 };
    let value = value.abs().min(65504.0);
    if value < 6.2e-5 {
        return sign;
    }
    sign | ((value.to_bits() + 0x1000 - (112 << 23)) >> 13).min(0x7bff) as u16
}

/// Bricks side by side in a 3D texture. Its size stays below what every GPU can do.
struct Atlas {
    /// Points along an edge of a brick.
    edge: usize,
    /// In texels.
    size: UVec3,
}

/// Bricks in a row and rows in a layer. Match those in light.glsl.
const OPEN_ROW: usize = 51;
const LIGHT_ROW: usize = 85;

impl Atlas {
    fn new(edge: usize, row: usize, bricks: usize) -> Self {
        let layers = bricks.div_ceil(row * row).max(1);
        let rows = if layers > 1 {
            row
        } else {
            bricks.div_ceil(row).max(1)
        };
        let size = UVec3::new(row as u32, rows as u32, layers as u32) * edge as u32;
        Self { edge, size }
    }

    fn image(&self, device: &Arc<Device>, format: vk::Format) -> Result<Image> {
        let desc = ImageDesc {
            format,
            extent: vk::Extent2D {
                width: self.size.x,
                height: self.size.y,
            },
            depth: self.size.z,
            usage: vk::ImageUsageFlags::SAMPLED | vk::ImageUsageFlags::TRANSFER_DST,
            ..Default::default()
        };
        Image::new(device, &desc)
    }

    fn texels(&self) -> usize {
        self.size.as_u64vec3().element_product() as usize
    }

    /// The place of a brick's point in the texture's data.
    fn index(&self, row: usize, brick: usize, point: usize) -> usize {
        let edge = self.edge;
        let brick = [brick % row, brick / row % row, brick / (row * row)];
        let point = [point % edge, point / edge % edge, point / (edge * edge)];
        let [x, y, z]: [usize; 3] = std::array::from_fn(|i| brick[i] * edge + point[i]);
        (z * self.size.y as usize + y) * self.size.x as usize + x
    }
}

/// A volume in GPU memory. Without one, everything is on an open field.
pub(crate) struct GpuVolume {
    device: Arc<Device>,
    volume: Arc<LightVolume>,
    light: Vec<Light>,
    open: Image,
    /// For red, green and blue.
    pub colors: [Image; 3],
    bricks: Buffer,
    /// With the frames since then. Several may be on their way to the GPU.
    uploads: Vec<(u32, Buffer)>,
}

impl GpuVolume {
    /// Waits until everything is on the GPU, apart from the light.
    pub fn new(device: &Arc<Device>, volume: LightVolume) -> Result<Self> {
        volume.check()?;
        let count = volume.brick_count();
        let atlas = Atlas::new(LightVolume::OPEN_EDGE, OPEN_ROW, count);
        if count > LightVolume::MAX_BRICKS {
            return Err(format!("a light volume with {count} bricks is too large").into());
        }
        let mut texels = vec![[0_u8; 4]; atlas.texels()];
        for (i, open) in volume.open.iter().enumerate() {
            let points = LightVolume::OPEN_POINTS;
            texels[atlas.index(OPEN_ROW, i / points, i % points)] = *open;
        }
        let open = atlas.image(device, vk::Format::R8G8B8A8_UNORM)?;
        let light = Atlas::new(LightVolume::LIGHT_EDGE, LIGHT_ROW, count);
        let color = || light.image(device, vk::Format::R16G16B16A16_SFLOAT);
        let colors = [color()?, color()?, color()?];

        // Never empty, as buffers must not be.
        let mut bricks = volume.bricks.clone();
        bricks.push(LightVolume::NONE);
        let buffer = Buffer::new(
            device,
            size_of_val(&*bricks) as u64,
            vk::BufferUsageFlags::STORAGE_BUFFER
                | vk::BufferUsageFlags::SHADER_DEVICE_ADDRESS
                | vk::BufferUsageFlags::TRANSFER_DST,
        )?;
        let (bricks, texels) = (
            Buffer::staging(device, bytes(&bricks))?,
            Buffer::staging(device, texels.as_flattened())?,
        );
        let mut commands = Commands::new(device)?;
        let copied = vk::BufferCopy::default().size(buffer.size);
        commands.submit(|commands| {
            unsafe {
                let raw = &device.raw;
                raw.cmd_copy_buffer(commands, bricks.raw, buffer.raw, &[copied]);
            }
            let start = vk::ImageMemoryBarrier2::default()
                .dst_stage_mask(vk::PipelineStageFlags2::ALL_TRANSFER)
                .dst_access_mask(vk::AccessFlags2::TRANSFER_WRITE)
                .new_layout(vk::ImageLayout::TRANSFER_DST_OPTIMAL);
            open.barrier(commands, start);
            copy(device, commands, texels.raw, 0, &open);
            let end = vk::ImageMemoryBarrier2::default()
                .src_stage_mask(vk::PipelineStageFlags2::ALL_TRANSFER)
                .src_access_mask(vk::AccessFlags2::TRANSFER_WRITE)
                .dst_stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS)
                .dst_access_mask(vk::AccessFlags2::SHADER_SAMPLED_READ)
                .old_layout(vk::ImageLayout::TRANSFER_DST_OPTIMAL)
                .new_layout(vk::ImageLayout::READ_ONLY_OPTIMAL);
            open.barrier(commands, end);
            Ok(())
        })?;
        commands.wait()?;
        Ok(Self {
            device: device.clone(),
            volume: Arc::new(volume),
            light: Vec::new(),
            open,
            colors,
            bricks: buffer,
            uploads: Vec::new(),
        })
    }

    /// The images for the shaders: how open places are, and the light in three colours.
    pub fn views(&self) -> [vk::ImageView; 4] {
        let [r, g, b] = &self.colors;
        [&self.open, r, g, b].map(|image| image.view)
    }

    pub fn place(&self) -> VolumePlace {
        let exists = u32::from(!self.volume.bricks.is_empty());
        VolumePlace {
            corner: self.volume.corner.extend(0.0),
            cells: self.volume.cells.extend(exists).to_array(),
            bricks: self.bricks.address,
        }
    }

    /// As `LightVolume::at`, for the light of the last `relight`.
    pub fn at(&self, place: Vec3) -> Option<[Vec4; 2]> {
        self.volume.at(&self.light, place)
    }

    /// What `Relit::new` needs, maybe in another thread.
    pub fn volume(&self) -> Arc<LightVolume> {
        self.volume.clone()
    }

    /// Takes over new light for the same volume. `upload` sends it to the GPU.
    pub fn set_light(&mut self, relit: Relit) -> Result<()> {
        self.light = relit.light;
        self.uploads
            .push((0, Buffer::staging(&self.device, &relit.texels)?));
        Ok(())
    }

    /// Must be called for each frame, so that old uploads are dropped at some time.
    pub fn advance(&mut self) {
        /// More than there can be on their way to the GPU.
        const FRAMES: u32 = 8;
        for (age, _) in &mut self.uploads {
            *age += 1;
        }
        self.uploads.retain(|(age, _)| *age < FRAMES);
    }

    /// Sends the light of the last `relight` to the GPU.
    pub fn upload(&self, passes: &mut Passes) {
        let Some((_, buffer)) = self.uploads.last() else {
            return;
        };
        let [r, g, b] = &self.colors;
        passes.barrier(&[Use::CopyTo(r), Use::CopyTo(g), Use::CopyTo(b)]);
        let size = buffer.size / 3;
        for (i, image) in (0..).zip(&self.colors) {
            copy(&self.device, passes.commands, buffer.raw, i * size, image);
        }
        passes.barrier(&[Use::Fragment(r), Use::Fragment(g), Use::Fragment(b)]);
    }
}

/// The light of a volume for one sky.
pub(crate) struct Relit {
    light: Vec<Light>,
    /// For the images of the three colours, one after the other.
    texels: Vec<u8>,
}

impl Relit {
    /// `sun` is the light on a surface that faces it. Takes some milliseconds.
    pub fn new(volume: &LightVolume, sky: &SkyLight, sun: Vec3) -> Self {
        let all = volume.lit(sky, sun);
        let count = volume.brick_count();
        let atlas = Atlas::new(LightVolume::LIGHT_EDGE, LIGHT_ROW, count);
        let texels = atlas.texels();
        let mut data = vec![[0_u16; 4]; 3 * texels];
        for (i, point) in volume.points.iter().enumerate() {
            let points = LightVolume::LIGHT_POINTS;
            let at = atlas.index(LIGHT_ROW, i / points, i % points);
            let light = &all[*point as usize];
            for color in 0..3 {
                data[color * texels + at] = light.map(|part| half_float(part[color]));
            }
        }
        let texels = data.as_flattened().iter();
        Self {
            light: all,
            texels: texels.flat_map(|x| x.to_ne_bytes()).collect(),
        }
    }
}

/// Where the shaders find a volume.
#[derive(Clone, Copy)]
pub(crate) struct VolumePlace {
    pub corner: Vec4,
    /// The last number is 0 if there is none.
    pub cells: [u32; 4],
    pub bricks: vk::DeviceAddress,
}

fn copy(device: &Device, commands: vk::CommandBuffer, from: vk::Buffer, offset: u64, to: &Image) {
    let region = vk::BufferImageCopy::default()
        .buffer_offset(offset)
        .image_subresource(vk::ImageSubresourceLayers {
            aspect_mask: vk::ImageAspectFlags::COLOR,
            layer_count: 1,
            ..Default::default()
        })
        .image_extent(vk::Extent3D {
            width: to.extent.width,
            height: to.extent.height,
            depth: to.depth,
        });
    let layout = vk::ImageLayout::TRANSFER_DST_OPTIMAL;
    unsafe {
        device
            .raw
            .cmd_copy_buffer_to_image(commands, from, to.raw, layout, &[region]);
    }
}
