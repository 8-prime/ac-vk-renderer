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
    pub grid: Grid,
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

/// What a device can do with the textures of a volume.
#[derive(Clone, Copy, Debug)]
struct Limits {
    /// The longest side of a 3D texture, in texels.
    side: u32,
    /// For one texture or one buffer.
    bytes: u64,
    /// The memory of the graphics card.
    memory: u64,
}

impl Limits {
    fn of(device: &Device) -> Self {
        let (instance, physical) = (&device.instance, device.physical);
        let mut general = vk::PhysicalDeviceVulkan11Properties::default();
        let mut newer = vk::PhysicalDeviceVulkan13Properties::default();
        let mut properties = vk::PhysicalDeviceProperties2::default()
            .push_next(&mut general)
            .push_next(&mut newer);
        unsafe { instance.get_physical_device_properties2(physical, &mut properties) };
        let mut limits = Self {
            side: properties.properties.limits.max_image_dimension3_d,
            bytes: general
                .max_memory_allocation_size
                .min(newer.max_buffer_size),
            memory: 0,
        };
        // Some formats can do less than others.
        for format in [OPEN_FORMAT, LIGHT_FORMAT] {
            let of_format = unsafe {
                instance.get_physical_device_image_format_properties(
                    physical,
                    format,
                    vk::ImageType::TYPE_3D,
                    vk::ImageTiling::OPTIMAL,
                    USAGE,
                    vk::ImageCreateFlags::empty(),
                )
            };
            // All devices can do this much.
            let most = of_format.map_or((256, 1 << 31), |most| {
                let size = most.max_extent;
                (
                    size.width.min(size.height).min(size.depth),
                    most.max_resource_size,
                )
            });
            limits.side = limits.side.min(most.0);
            limits.bytes = limits.bytes.min(most.1);
        }
        let memory = unsafe { instance.get_physical_device_memory_properties(physical) };
        let own = memory.memory_heaps_as_slice().iter();
        let own = own.filter(|heap| heap.flags.contains(vk::MemoryHeapFlags::DEVICE_LOCAL));
        limits.memory = own.map(|heap| heap.size).max().unwrap_or(0);
        limits
    }

    /// See `LightVolume::most_bricks`.
    fn bricks(self) -> usize {
        /// The part of the graphics card's memory that a volume may take. Not of what is free, as light that was baked
        /// for one size must fit the next time too.
        const PART: u64 = 16;
        /// So many are fine whatever the memory is: 150 MB.
        const ALWAYS: u64 = 51 * 51 * 51;
        /// They take 1 GB of the computer's memory, and minutes to bake.
        const MOST: u64 = 300_000;
        let cube = |edge: usize| u64::from(self.side / edge as u32).pow(3);
        let points = (LightVolume::OPEN_POINTS, LightVolume::LIGHT_POINTS);
        let (open, color) = (points.0 as u64 * 4, points.1 as u64 * 8);
        // The light of all three colours is sent in one buffer. A bit is left over in the last layer of a texture.
        let one_piece = self.bytes / open.max(3 * color) * 9 / 10;
        let memory = (self.memory / PART / (open + 3 * color)).max(ALWAYS);
        cube(LightVolume::OPEN_EDGE)
            .min(cube(LightVolume::LIGHT_EDGE))
            .min(one_piece)
            .min(memory)
            .min(MOST) as usize
    }
}

/// Which cells have bricks. Those above each other have no gaps between them, so a track of 20 km needs only
/// some hundred thousand columns.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Grid {
    /// The number of cells along each axis.
    pub cells: UVec3,
    /// Along x first, then z.
    pub columns: Vec<Column>,
}

/// The bricks above each other in a grid.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Column {
    /// The number of the lowest one.
    pub first: u32,
    /// Its cell along y.
    pub low: u16,
    pub count: u16,
}

impl Grid {
    /// `cells` are those with bricks, along y first, then x, then z. The bricks are numbered in this order.
    pub fn new(size: UVec3, cells: impl IntoIterator<Item = UVec3>) -> Self {
        let mut columns = vec![Column::default(); (size.x * size.z) as usize];
        for (number, cell) in (0..).zip(cells) {
            let column = &mut columns[(cell.z * size.x + cell.x) as usize];
            if column.count == 0 {
                (column.first, column.low) = (number, cell.y as u16);
            }
            column.count += 1;
            debug_assert_eq!(column.first + u32::from(column.count) - 1, number);
            debug_assert_eq!(u32::from(column.low + column.count) - 1, cell.y);
        }
        Self {
            cells: size,
            columns,
        }
    }

    /// The number of the brick in a cell. light.glsl does the same.
    pub fn brick(&self, cell: UVec3) -> Option<usize> {
        if cell.cmpge(self.cells).any() {
            return None;
        }
        let column = self.columns[(cell.z * self.cells.x + cell.x) as usize];
        let up = cell.y.checked_sub(u32::from(column.low))?;
        (up < u32::from(column.count)).then_some((column.first + up) as usize)
    }

    fn check(&self, bricks: usize) -> bool {
        let count = u64::from(self.cells.x) * u64::from(self.cells.z);
        let inside = |column: &Column| {
            let end = u64::from(column.first) + u64::from(column.count);
            column.count == 0
                || end <= bricks as u64
                    && u32::from(column.low) + u32::from(column.count) <= self.cells.y
        };
        count == self.columns.len() as u64 && self.columns.iter().all(inside)
    }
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
    /// Points along each edge of a brick, with those at both ends.
    pub const OPEN_EDGE: usize = 5;
    pub const OPEN_POINTS: usize = Self::OPEN_EDGE.pow(3);
    pub const LIGHT_EDGE: usize = 3;
    pub const LIGHT_POINTS: usize = Self::LIGHT_EDGE.pow(3);
    pub const NONE: u32 = u32::MAX;
    pub const SKY: u32 = u32::MAX;
    /// Below the horizon, where nothing was hit.
    pub const LAND: u32 = u32::MAX - 1;

    /// How many bricks a volume for a device may have: what its textures can hold without taking too much of its
    /// memory. Always the same for the same device.
    pub fn most_bricks(device: &Device) -> usize {
        Limits::of(device).bricks()
    }

    pub fn brick_count(&self) -> usize {
        self.open.len() / Self::OPEN_POINTS
    }

    /// Whether all parts have the right size and refer to something that exists.
    pub fn check(&self) -> Result<()> {
        let bricks = self.brick_count();
        let points = self.rays.len();
        let valid = self.grid.check(bricks)
            && self.open.len() == bricks * Self::OPEN_POINTS
            && self.points.len() == bricks * Self::LIGHT_POINTS
            && self.faded.len() == points
            && self.corner.is_finite()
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
    fn lit(&self, sky: &SkyLight, sun: Vec3, threads: usize) -> Vec<Light> {
        let weights = sun_weights(sky.to_sun);
        let [land, land_up] = sky.land();
        let open_field = [land, Vec3::ZERO, land_up, Vec3::ZERO];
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
        if at.min_element() < 0.0 {
            return None;
        }
        Some((self.grid.brick(at.as_uvec3())?, at.fract()))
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

const OPEN_FORMAT: vk::Format = vk::Format::R8G8B8A8_UNORM;
const LIGHT_FORMAT: vk::Format = vk::Format::R16G16B16A16_SFLOAT;
const USAGE: vk::ImageUsageFlags = vk::ImageUsageFlags::from_raw(
    vk::ImageUsageFlags::SAMPLED.as_raw() | vk::ImageUsageFlags::TRANSFER_DST.as_raw(),
);

/// Bricks side by side in a 3D texture.
struct Atlas {
    /// Points along an edge of a brick.
    edge: usize,
    /// Bricks in a row and rows in a layer. light.glsl takes it from the width of the texture.
    row: usize,
    /// In texels.
    size: UVec3,
}

impl Atlas {
    fn new(edge: usize, bricks: usize) -> Self {
        // As close to a cube as possible, so that no side is longer than it must be.
        let row = (1..).find(|row: &usize| row.pow(3) >= bricks);
        let row = row.expect("numbers do not end");
        let layers = bricks.div_ceil(row * row).max(1);
        let rows = if layers > 1 {
            row
        } else {
            bricks.div_ceil(row).max(1)
        };
        let size = UVec3::new(row as u32, rows as u32, layers as u32) * edge as u32;
        Self { edge, row, size }
    }

    /// Fails if it is more than the device can do, see `Limits`.
    fn image(&self, device: &Arc<Device>, format: vk::Format) -> Result<Image> {
        let desc = ImageDesc {
            format,
            extent: vk::Extent2D {
                width: self.size.x,
                height: self.size.y,
            },
            depth: self.size.z,
            usage: USAGE,
            ..Default::default()
        };
        Image::new(device, &desc)
    }

    fn texels(&self) -> usize {
        self.size.as_u64vec3().element_product() as usize
    }

    /// The place of a brick's point in the texture's data.
    fn index(&self, brick: usize, point: usize) -> usize {
        let (edge, row) = (self.edge, self.row);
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
    columns: Buffer,
    /// With the frames since then. Several may be on their way to the GPU.
    uploads: Vec<(u32, Buffer)>,
}

impl GpuVolume {
    /// Waits until everything is on the GPU, apart from the light.
    pub fn new(device: &Arc<Device>, volume: LightVolume) -> Result<Self> {
        volume.check()?;
        let count = volume.brick_count();
        let most = LightVolume::most_bricks(device);
        if count > most {
            return Err(
                format!("a light volume with {count} bricks, but {most} is the most").into(),
            );
        }
        let atlas = Atlas::new(LightVolume::OPEN_EDGE, count);
        let mut texels = vec![[0_u8; 4]; atlas.texels()];
        for (i, open) in volume.open.iter().enumerate() {
            let points = LightVolume::OPEN_POINTS;
            texels[atlas.index(i / points, i % points)] = *open;
        }
        let open = atlas.image(device, OPEN_FORMAT)?;
        let light = Atlas::new(LightVolume::LIGHT_EDGE, count);
        let color = || light.image(device, LIGHT_FORMAT);
        let colors = [color()?, color()?, color()?];

        // Never empty, as buffers must not be.
        let columns = volume.grid.columns.iter();
        let mut columns: Vec<_> = columns
            .map(|c| [c.first, u32::from(c.low) | u32::from(c.count) << 16])
            .collect();
        columns.push([0; 2]);
        let buffer = Buffer::new(
            device,
            size_of_val(&*columns) as u64,
            vk::BufferUsageFlags::STORAGE_BUFFER
                | vk::BufferUsageFlags::SHADER_DEVICE_ADDRESS
                | vk::BufferUsageFlags::TRANSFER_DST,
        )?;
        let (columns, texels) = (
            Buffer::staging(device, bytes(columns.as_flattened()))?,
            Buffer::staging(device, texels.as_flattened())?,
        );
        let mut commands = Commands::new(device)?;
        let copied = vk::BufferCopy::default().size(buffer.size);
        commands.submit(|commands| {
            unsafe {
                let raw = &device.raw;
                raw.cmd_copy_buffer(commands, columns.raw, buffer.raw, &[copied]);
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
            columns: buffer,
            uploads: Vec::new(),
        })
    }

    /// The images for the shaders: how open places are, and the light in three colours.
    pub fn views(&self) -> [vk::ImageView; 4] {
        let [r, g, b] = &self.colors;
        [&self.open, r, g, b].map(|image| image.view)
    }

    pub fn place(&self) -> VolumePlace {
        let exists = u32::from(!self.volume.grid.columns.is_empty());
        VolumePlace {
            corner: self.volume.corner.extend(0.0),
            cells: self.volume.grid.cells.extend(exists).to_array(),
            columns: self.columns.address,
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
    /// `sun` is the light on a surface that faces it. Takes up to half a second with 20 threads.
    pub fn new(volume: &LightVolume, sky: &SkyLight, sun: Vec3, threads: usize) -> Self {
        let all = volume.lit(sky, sun, threads);
        let count = volume.brick_count();
        let atlas = Atlas::new(LightVolume::LIGHT_EDGE, count);
        let texels = atlas.texels();
        let mut data = vec![[0_u16; 4]; 3 * texels];
        for (i, point) in volume.points.iter().enumerate() {
            let points = LightVolume::LIGHT_POINTS;
            let at = atlas.index(i / points, i % points);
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
    pub columns: vk::DeviceAddress,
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

#[cfg(test)]
mod tests {
    use super::*;

    const GB: u64 = 1 << 30;

    #[test]
    fn the_device_decides_how_large_a_volume_may_be() {
        let bricks = |side, bytes, memory| {
            let limits = Limits {
                side,
                bytes,
                memory,
            };
            let bricks = limits.bricks();
            // Whatever the answer is, it must fit.
            for edge in [LightVolume::OPEN_EDGE, LightVolume::LIGHT_EDGE] {
                let size = Atlas::new(edge, bricks).size;
                assert!(size.max_element() <= side, "{limits:?} {size}");
            }
            bricks
        };
        // The least that Vulkan allows: as much as Monza needs, and not the Nordschleife.
        assert_eq!(bricks(256, GB, GB), 132_651);
        // Small textures or little memory limit each other, whatever else there is.
        assert_eq!(bricks(256, 4 * GB, 24 * GB), 132_651);
        assert_eq!(bricks(16384, 4 * GB, 2 * GB), 132_651);
        // 4 GB are enough for the 228,518 bricks of the Nordschleife.
        assert!((228_518..240_000).contains(&bricks(2048, 2 * GB, 4 * GB)));
        assert_eq!(bricks(16384, 4 * GB, 12 * GB), 300_000);
        assert!(bricks(2048, GB / 16, 12 * GB) < 100_000);
    }

    #[test]
    fn bricks_have_their_own_places_in_a_texture() {
        for count in [1, 7, 8, 9, 130] {
            let atlas = Atlas::new(3, count);
            let mut used = vec![false; atlas.texels()];
            for (brick, point) in (0..count).flat_map(|b| (0..27).map(move |p| (b, p))) {
                let texel = &mut used[atlas.index(brick, point)];
                assert!(!*texel, "{count}: {brick} {point}");
                *texel = true;
            }
            assert_eq!(atlas.size.x as usize, atlas.row * 3);
        }
    }

    #[test]
    fn a_grid_knows_its_bricks() {
        let cells = [(0, 1, 0), (0, 2, 0), (2, 0, 0), (1, 3, 1), (1, 4, 1)];
        let cells = cells.map(|(x, y, z)| UVec3::new(x, y, z));
        let size = UVec3::new(3, 5, 2);
        let grid = Grid::new(size, cells);
        for i in 0..size.element_product() {
            let cell = UVec3::new(i % 3, i / 3 % 5, i / 15);
            assert_eq!(grid.brick(cell), cells.iter().position(|c| *c == cell));
        }
        assert_eq!(grid.brick(UVec3::new(3, 0, 0)), None);
        assert!(grid.check(5) && !grid.check(4));
    }
}
