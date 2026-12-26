//! What all models share: large buffers for vertices, indices, meshes and materials, and one array
//! with all textures. So one draw call can draw many meshes of many models.

use std::borrow::Cow;
use std::ops::Range;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use ash::vk;
use glam::{Vec2, Vec3};

use crate::buffer::{Buffer, Plain, bytes};
use crate::device::Owned;
use crate::scene::{Leaf, Seed, Texture, Vertex};
use crate::{Commands, Device, Image, Result};

/// Levels of detail of a mesh.
pub const MAX_LODS: usize = 8;
/// Much more than a track with a car uses. Costs a few bytes per texture.
const MAX_TEXTURES: u32 = 16384;
/// The texture that takes the place of missing ones.
pub(crate) const WHITE: u32 = 0;

/// Matches `Lod` in scene.glsl.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub(crate) struct GpuLod {
    pub first_index: u32,
    pub index_count: u32,
    pub error: f32,
}

/// Matches `Mesh` in scene.glsl.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub(crate) struct GpuMesh {
    pub center: Vec3,
    pub first_vertex: u32,
    pub half_size: Vec3,
    pub material: u32,
    pub distances: Vec2,
    pub lod_count: u32,
    pub casts_shadows: u32,
    /// The rest is for foliage. All zeros else.
    pub kind: u32,
    pub first: u32,
    pub seeds: u32,
    pub items: u32,
    pub tint: Vec3,
    pub size: f32,
    pub pictures: Vec2,
    pub width: f32,
    pub unused: f32,
    pub lods: [GpuLod; MAX_LODS],
}

/// Matches `Material` in scene.glsl.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub(crate) struct GpuMaterial {
    pub albedo: f32,
    pub metallic: f32,
    pub metal_gain: f32,
    pub roughness: f32,
    pub reflectance: f32,
    pub coat: f32,
    pub coat_roughness: f32,
    pub translucency: f32,
    pub leaves: f32,
    pub emissive: f32,
    pub alpha_ref: f32,
    pub detail_scale: f32,
    pub flags: u32,
    pub porosity: f32,
    pub layer_scales: [Vec2; 4],
    pub detail_normal_scale: Vec2,
    pub maps: [u32; 10],
}

// All members are 4-byte numbers.
unsafe impl Plain for GpuMesh {}
unsafe impl Plain for GpuMaterial {}
unsafe impl Plain for Vertex {}
unsafe impl Plain for Leaf {}
unsafe impl Plain for Seed {}

pub(crate) struct Storage {
    device: Arc<Device>,
    sampler: Owned<vk::Sampler>,
    pub layout: Owned<vk::DescriptorSetLayout>,
    _pool: Owned<vk::DescriptorPool>,
    /// The array of all textures.
    pub set: vk::DescriptorSet,
    white: Option<Image>,
    arrays: Mutex<Arrays>,
}

pub(crate) struct Arrays {
    pub vertices: Array<Vertex>,
    pub indices: Array<u32>,
    pub meshes: Array<GpuMesh>,
    pub materials: Array<GpuMaterial>,
    pub leaves: Array<Leaf>,
    pub seeds: Array<Seed>,
    /// Where the indices of `Pattern::ALL` start, once there is foliage.
    patterns: Option<u32>,
    textures: Ranges,
}

/// The parts that belong to one model.
#[derive(Default)]
pub(crate) struct Parts {
    pub vertices: Range<u32>,
    pub indices: Range<u32>,
    pub meshes: Range<u32>,
    pub materials: Range<u32>,
    pub leaves: Range<u32>,
    pub seeds: Range<u32>,
    pub textures: Range<u32>,
}

impl Storage {
    pub fn new(device: &Arc<Device>) -> Result<Arc<Self>> {
        let raw = &device.raw;
        let anisotropy = device.max_anisotropy.min(8.0);
        let info = vk::SamplerCreateInfo::default()
            .mag_filter(vk::Filter::LINEAR)
            .min_filter(vk::Filter::LINEAR)
            .mipmap_mode(vk::SamplerMipmapMode::LINEAR)
            .max_lod(vk::LOD_CLAMP_NONE)
            .anisotropy_enable(anisotropy >= 1.0)
            .max_anisotropy(anisotropy.max(1.0));
        let sampler = unsafe { raw.create_sampler(&info, None)? };
        let sampler = Owned::new(device, sampler, |device, sampler| unsafe {
            device.destroy_sampler(sampler, None);
        });

        let kind = vk::DescriptorType::COMBINED_IMAGE_SAMPLER;
        let bindings = [vk::DescriptorSetLayoutBinding::default()
            .binding(0)
            .descriptor_type(kind)
            .descriptor_count(MAX_TEXTURES)
            .stage_flags(vk::ShaderStageFlags::FRAGMENT | vk::ShaderStageFlags::VERTEX)];
        // New models may add textures while a frame with others is drawn.
        let flags = [vk::DescriptorBindingFlags::PARTIALLY_BOUND
            | vk::DescriptorBindingFlags::UPDATE_AFTER_BIND
            | vk::DescriptorBindingFlags::UPDATE_UNUSED_WHILE_PENDING];
        let mut flags =
            vk::DescriptorSetLayoutBindingFlagsCreateInfo::default().binding_flags(&flags);
        let info = vk::DescriptorSetLayoutCreateInfo::default()
            .flags(vk::DescriptorSetLayoutCreateFlags::UPDATE_AFTER_BIND_POOL)
            .bindings(&bindings)
            .push_next(&mut flags);
        let layout = set_layout(device, &info)?;
        let sizes = [vk::DescriptorPoolSize {
            ty: kind,
            descriptor_count: MAX_TEXTURES,
        }];
        let info = vk::DescriptorPoolCreateInfo::default()
            .flags(vk::DescriptorPoolCreateFlags::UPDATE_AFTER_BIND)
            .max_sets(1)
            .pool_sizes(&sizes);
        let (pool, sets) = descriptor_sets(device, &info, &[*layout])?;

        let storage = vk::BufferUsageFlags::STORAGE_BUFFER;
        let mut storage = Self {
            device: device.clone(),
            sampler,
            layout,
            _pool: pool,
            set: sets[0],
            white: None,
            arrays: Mutex::new(Arrays {
                vertices: Array::new(device, vk::BufferUsageFlags::VERTEX_BUFFER, 1 << 16)?,
                indices: Array::new(device, vk::BufferUsageFlags::INDEX_BUFFER, 1 << 18)?,
                meshes: Array::new(device, storage, 1 << 10)?,
                materials: Array::new(device, storage, 1 << 8)?,
                leaves: Array::new(device, storage, 1 << 8)?,
                seeds: Array::new(device, storage, 1 << 8)?,
                patterns: None,
                textures: Ranges::new(MAX_TEXTURES),
            }),
        };
        let white = Texture {
            format: vk::Format::R8G8B8A8_UNORM,
            color: false,
            width: 1,
            height: 1,
            levels: vec![Cow::Borrowed(&[255; 4])],
        };
        let mut commands = Commands::new(device)?;
        let white = crate::model::upload_texture(device, &mut commands, &white)?;
        let place = storage.arrays().textures.take(1);
        debug_assert_eq!(place, Some(WHITE..WHITE + 1));
        storage.write_textures(WHITE, std::slice::from_ref(&white));
        storage.white = Some(white);
        Ok(Arc::new(storage))
    }

    /// The buffers may be replaced by larger ones, but only while this is not locked.
    pub fn arrays(&self) -> MutexGuard<'_, Arrays> {
        self.arrays.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Takes a place for each texture. The images must live as long as the place is taken.
    pub fn add_textures(&self, images: &[Image]) -> Result<Range<u32>> {
        let place = self.arrays().textures.take(images.len() as u32);
        let place = place.ok_or("too many textures")?;
        self.write_textures(place.start, images);
        Ok(place)
    }

    fn write_textures(&self, first: u32, images: &[Image]) {
        let images: Vec<_> = images
            .iter()
            .map(|image| {
                vk::DescriptorImageInfo::default()
                    .sampler(*self.sampler)
                    .image_view(image.view)
                    .image_layout(vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL)
            })
            .collect();
        if images.is_empty() {
            return;
        }
        let write = vk::WriteDescriptorSet::default()
            .dst_set(self.set)
            .dst_array_element(first)
            .descriptor_type(vk::DescriptorType::COMBINED_IMAGE_SAMPLER)
            .image_info(&images);
        // A set must not be written by two threads at once.
        let _arrays = self.arrays();
        unsafe { self.device.raw.update_descriptor_sets(&[write], &[]) };
    }

    pub fn free(&self, parts: &Parts) {
        let mut arrays = self.arrays();
        arrays.vertices.ranges.free(parts.vertices.clone());
        arrays.indices.ranges.free(parts.indices.clone());
        arrays.meshes.ranges.free(parts.meshes.clone());
        arrays.materials.ranges.free(parts.materials.clone());
        arrays.leaves.ranges.free(parts.leaves.clone());
        arrays.seeds.ranges.free(parts.seeds.clone());
        arrays.textures.free(parts.textures.clone());
    }
}

/// The triangles between the corners that foliage.vert makes up, repeated for each leaf or blade.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Pattern {
    Leaf,
    SimpleLeaf,
    Blade,
    SimpleBlade,
}

impl Pattern {
    /// The most leaves or blades that one mesh may have.
    pub const ITEMS: u32 = 1 << 16;
    const ALL: [Self; 4] = [Self::Leaf, Self::SimpleLeaf, Self::Blade, Self::SimpleBlade];

    /// The corners of each item, and the triangles between them.
    fn shape(self) -> (u32, &'static [u32]) {
        match self {
            Self::Leaf => (6, &[0, 2, 4, 0, 4, 5, 0, 5, 3, 0, 3, 1]),
            Self::SimpleLeaf => (6, &[0, 2, 5, 0, 5, 1]),
            Self::Blade => (7, &[0, 1, 2, 2, 1, 3, 2, 3, 4, 4, 3, 5, 4, 5, 6]),
            Self::SimpleBlade => (7, &[0, 1, 6]),
        }
    }

    pub fn indices_per_item(self) -> u32 {
        self.shape().1.len() as u32
    }
}

impl Arrays {
    /// The place of the pattern's first index.
    pub fn pattern(
        &mut self,
        device: &Arc<Device>,
        commands: &mut Commands,
        pattern: Pattern,
    ) -> Result<u32> {
        let first = match self.patterns {
            Some(first) => first,
            None => {
                let all = Pattern::ALL.iter().flat_map(|pattern| {
                    let (corners, shape) = pattern.shape();
                    (0..Pattern::ITEMS)
                        .flat_map(move |item| shape.iter().map(move |i| item * corners + i))
                });
                let all: Vec<u32> = all.collect();
                let place = self.indices.add(device, commands, &all)?;
                *self.patterns.insert(place.start)
            }
        };
        let before = Pattern::ALL.iter().take_while(|other| **other != pattern);
        let before: u32 = before.map(|other| other.indices_per_item()).sum();
        Ok(first + before * Pattern::ITEMS)
    }
}

/// A growing buffer of `T`.
pub(crate) struct Array<T> {
    pub buffer: Buffer,
    usage: vk::BufferUsageFlags,
    ranges: Ranges,
    items: std::marker::PhantomData<T>,
}

impl<T: Plain> Array<T> {
    fn new(device: &Arc<Device>, usage: vk::BufferUsageFlags, capacity: u32) -> Result<Self> {
        let usage = usage
            | vk::BufferUsageFlags::SHADER_DEVICE_ADDRESS
            | vk::BufferUsageFlags::TRANSFER_SRC
            | vk::BufferUsageFlags::TRANSFER_DST;
        Ok(Self {
            buffer: Buffer::new(device, Self::size(capacity), usage)?,
            usage,
            ranges: Ranges::new(capacity),
            items: std::marker::PhantomData,
        })
    }

    fn size(count: u32) -> u64 {
        u64::from(count) * size_of::<T>() as u64
    }

    /// Copies the items to a free place, and waits until that is done.
    pub fn add(
        &mut self,
        device: &Arc<Device>,
        commands: &mut Commands,
        items: &[T],
    ) -> Result<Range<u32>> {
        let count = u32::try_from(items.len())?;
        if count == 0 {
            return Ok(0..0);
        }
        let place = match self.ranges.take(count) {
            Some(place) => place,
            None => {
                self.grow(device, commands, count)?;
                self.ranges.take(count).ok_or("no space after growing")?
            }
        };
        let staging = Buffer::staging(device, bytes(items))?;
        copy(
            device,
            commands,
            &staging,
            &self.buffer,
            Self::size(place.start),
        )?;
        Ok(place)
    }

    fn grow(&mut self, device: &Arc<Device>, commands: &mut Commands, count: u32) -> Result<()> {
        let old = self.ranges.capacity;
        let needed = old.checked_add(count).ok_or("too much geometry")?;
        let capacity = needed.checked_next_power_of_two().unwrap_or(needed);
        let buffer = Buffer::new(device, Self::size(capacity), self.usage)?;
        // Frames that are still running use the old buffer.
        device.wait_idle()?;
        copy(device, commands, &self.buffer, &buffer, 0)?;
        self.buffer = buffer;
        self.ranges.grow(capacity);
        Ok(())
    }
}

/// Copies all of `from`, and waits until that is done.
fn copy(
    device: &Device,
    commands: &mut Commands,
    from: &Buffer,
    to: &Buffer,
    offset: u64,
) -> Result<()> {
    commands.submit(|commands| {
        let region = vk::BufferCopy {
            dst_offset: offset,
            size: from.size,
            ..Default::default()
        };
        let barrier = [vk::MemoryBarrier2::default()
            .src_stage_mask(vk::PipelineStageFlags2::COPY)
            .src_access_mask(vk::AccessFlags2::TRANSFER_WRITE)
            .dst_stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS)
            .dst_access_mask(vk::AccessFlags2::MEMORY_READ)];
        let barrier = vk::DependencyInfo::default().memory_barriers(&barrier);
        unsafe {
            device
                .raw
                .cmd_copy_buffer(commands, from.raw, to.raw, &[region]);
            device.raw.cmd_pipeline_barrier2(commands, &barrier);
        }
        Ok(())
    })?;
    commands.wait()
}

/// Which parts of an array are free.
struct Ranges {
    capacity: u32,
    /// Sorted, never empty, never touching.
    free: Vec<Range<u32>>,
}

impl Ranges {
    fn new(capacity: u32) -> Self {
        Self {
            capacity,
            free: std::iter::once(0..capacity).collect(),
        }
    }

    fn take(&mut self, count: u32) -> Option<Range<u32>> {
        if count == 0 {
            return Some(0..0);
        }
        let at = self
            .free
            .iter()
            .position(|free| free.len() >= count as usize)?;
        let free = &mut self.free[at];
        let taken = free.start..free.start + count;
        free.start = taken.end;
        if free.start == free.end {
            self.free.remove(at);
        }
        Some(taken)
    }

    fn free(&mut self, range: Range<u32>) {
        if range.is_empty() {
            return;
        }
        let mut at = self.free.partition_point(|free| free.start < range.start);
        self.free.insert(at, range);
        if at > 0 && self.free[at - 1].end == self.free[at].start {
            self.free[at - 1].end = self.free[at].end;
            self.free.remove(at);
            at -= 1;
        }
        if at + 1 < self.free.len() && self.free[at].end == self.free[at + 1].start {
            self.free[at].end = self.free[at + 1].end;
            self.free.remove(at + 1);
        }
    }

    fn grow(&mut self, capacity: u32) {
        let old = std::mem::replace(&mut self.capacity, capacity);
        self.free(old..capacity);
    }
}

pub(crate) fn set_layout(
    device: &Arc<Device>,
    info: &vk::DescriptorSetLayoutCreateInfo,
) -> Result<Owned<vk::DescriptorSetLayout>> {
    let layout = unsafe { device.raw.create_descriptor_set_layout(info, None)? };
    Ok(Owned::new(device, layout, |device, layout| unsafe {
        device.destroy_descriptor_set_layout(layout, None);
    }))
}

/// A pool and one set for each layout.
pub(crate) fn descriptor_sets(
    device: &Arc<Device>,
    info: &vk::DescriptorPoolCreateInfo,
    layouts: &[vk::DescriptorSetLayout],
) -> Result<(Owned<vk::DescriptorPool>, Vec<vk::DescriptorSet>)> {
    let pool = unsafe { device.raw.create_descriptor_pool(info, None)? };
    let pool = Owned::new(device, pool, |device, pool| unsafe {
        device.destroy_descriptor_pool(pool, None);
    });
    let info = vk::DescriptorSetAllocateInfo::default()
        .descriptor_pool(*pool)
        .set_layouts(layouts);
    let sets = unsafe { device.raw.allocate_descriptor_sets(&info)? };
    Ok((pool, sets))
}

#[cfg(test)]
#[allow(clippy::single_range_in_vec_init, reason = "lists of ranges are meant")]
mod tests {
    use super::*;

    #[test]
    fn ranges_are_reused_and_merged() {
        let mut ranges = Ranges::new(10);
        let (a, b, c) = (ranges.take(3), ranges.take(3), ranges.take(4));
        assert_eq!((&a, &b, &c), (&Some(0..3), &Some(3..6), &Some(6..10)));
        assert_eq!(ranges.take(1), None);
        ranges.free(0..3);
        ranges.free(6..10);
        assert_eq!(ranges.take(5), None);
        ranges.free(3..6);
        assert_eq!(ranges.free, [0..10]);
        assert_eq!(ranges.take(8), Some(0..8));
        ranges.grow(20);
        assert_eq!(ranges.free, [8..20]);
        assert_eq!(ranges.take(0), Some(0..0));
    }
}
