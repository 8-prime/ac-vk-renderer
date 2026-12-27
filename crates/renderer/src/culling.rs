//! Chooses on the GPU what each view draws. See the comments in cull.comp.
//!
//! A selection is what one view draws in one pass. The compute shaders write it as a list of
//! indirect draws, in the order of the objects, so that the same scene always gives the same picture.

use std::sync::Arc;

use ash::vk;

use crate::buffer::{Buffer, Plain, bytes};
use crate::device::Owned;
use crate::frame::{Addresses, BLOCK, BUCKETS, FrameData, MAX_CASCADES, Object, Objects};
use crate::passes::{Passes, Use};
use crate::pipeline::compute_pipeline;
use crate::{Device, Result};

/// The camera's objects, without those that were hidden in the last frame.
pub(crate) const FIRST: u32 = 0;
/// Shadow casters of the first cascade. The others follow.
pub(crate) const SHADOWS: u32 = 1;
/// What `FIRST` missed.
pub(crate) const SECOND: u32 = SHADOWS + MAX_CASCADES as u32;
/// Everything that the camera sees.
pub(crate) const VISIBLE: u32 = SECOND + 1;
const SELECTIONS: u32 = VISIBLE + 1;

/// Matches `Draw` in scene.glsl.
const DRAW_SIZE: u32 = size_of::<vk::DrawIndexedIndirectCommand>() as u32;
/// Matches `Block` in scene.glsl.
const BLOCK_SIZE: u64 = 20;
const TOTALS: u64 = SELECTIONS as u64 * BUCKETS as u64;
/// So many submissions may overlap without mixing their numbers.
pub(crate) const READ_BACKS: u32 = 4;

/// Matches `Constants` in scene.glsl.
#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct Constants {
    pub frame: vk::DeviceAddress,
    pub view: u32,
    pub unused: u32,
}

unsafe impl Plain for Constants {}

/// What one view drew, counted by the GPU.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counts {
    /// Meshes.
    pub draws: u32,
    pub triangles: u32,
    /// Meshes that are not in the view, or not at this distance, or cast no shadows.
    pub outside: u32,
    /// Meshes behind others.
    pub hidden: u32,
}

unsafe impl Plain for Counts {}

#[derive(Clone, Debug, Default)]
pub struct Statistics {
    pub camera: Counts,
    /// How many meshes were left out of the first pass because of the last frame's depth. Some of
    /// them may have been drawn in the second one.
    pub hidden_early: u32,
    /// One per cascade.
    pub shadows: Vec<Counts>,
}

pub(crate) struct Culling {
    device: Arc<Device>,
    pipelines: Arc<CullPipelines>,
    buffers: Buffers,
    first_block: [u32; BUCKETS + 1],
    read_back: Buffer,
    frame: u32,
}

pub(crate) struct CullPipelines {
    first: Owned<vk::Pipeline>,
    second: Owned<vk::Pipeline>,
    scan: Owned<vk::Pipeline>,
    emit: Owned<vk::Pipeline>,
}

impl CullPipelines {
    pub fn new(device: &Arc<Device>, layout: vk::PipelineLayout) -> Result<Self> {
        let pipeline =
            |code, second| compute_pipeline(device, layout, code, [second, false, false]);
        let cull = include_bytes!(concat!(env!("OUT_DIR"), "/cull.comp.spv"));
        let scan = include_bytes!(concat!(env!("OUT_DIR"), "/scan.comp.spv"));
        let emit = include_bytes!(concat!(env!("OUT_DIR"), "/emit.comp.spv"));
        Ok(Self {
            first: pipeline(cull, false)?,
            second: pipeline(cull, true)?,
            scan: pipeline(scan, false)?,
            emit: pipeline(emit, false)?,
        })
    }
}

/// Written again in every frame.
struct Buffers {
    frame: Buffer,
    totals: Buffer,
    objects: Buffer,
    transforms: Buffer,
    selected: Buffer,
    blocks: Buffer,
    draws: Buffer,
}

impl Buffers {
    /// For at least so many objects and transforms.
    fn new(device: &Arc<Device>, objects: usize, transforms: usize) -> Result<Self> {
        let objects = objects.next_power_of_two().max(4096) as u64;
        let transforms = transforms.next_power_of_two().max(4096) as u64;
        let new = |count: u64, size: usize, more| {
            let usage = vk::BufferUsageFlags::STORAGE_BUFFER
                | vk::BufferUsageFlags::SHADER_DEVICE_ADDRESS
                | more;
            Buffer::new(device, count * size as u64, usage)
        };
        let selections = u64::from(SELECTIONS);
        let none = vk::BufferUsageFlags::empty();
        let upload = vk::BufferUsageFlags::TRANSFER_DST;
        let indirect = vk::BufferUsageFlags::INDIRECT_BUFFER;
        Ok(Self {
            frame: new(1, size_of::<FrameData>(), upload)?,
            totals: new(
                TOTALS,
                size_of::<Counts>(),
                indirect | vk::BufferUsageFlags::TRANSFER_SRC,
            )?,
            objects: new(objects, size_of::<Object>(), upload)?,
            transforms: new(transforms, size_of::<[glam::Vec4; 3]>(), upload)?,
            selected: new(selections * objects, 4, none)?,
            blocks: new(
                selections * objects / BLOCK as u64,
                BLOCK_SIZE as usize,
                none,
            )?,
            draws: new(selections * objects, DRAW_SIZE as usize, indirect)?,
        })
    }
}

impl Culling {
    pub fn new(device: &Arc<Device>, pipelines: &Arc<CullPipelines>) -> Result<Self> {
        Ok(Self {
            device: device.clone(),
            pipelines: pipelines.clone(),
            buffers: Buffers::new(device, 0, 0)?,
            first_block: [0; BUCKETS + 1],
            read_back: Buffer::host(
                device,
                u64::from(READ_BACKS) * TOTALS * size_of::<Counts>() as u64,
                vk::BufferUsageFlags::TRANSFER_DST,
            )?,
            frame: 0,
        })
    }

    /// Makes room for the objects. Must come before `addresses`.
    pub fn prepare(&mut self, objects: &Objects) -> Result<()> {
        let (count, transforms) = (objects.objects.len(), objects.transforms.len());
        let size = |buffer: &Buffer, item: usize| buffer.size as usize / item;
        if count > size(&self.buffers.objects, size_of::<Object>())
            || transforms > size(&self.buffers.transforms, size_of::<[glam::Vec4; 3]>())
        {
            // Frames that are still running use the old buffers.
            self.device.wait_idle()?;
            self.buffers = Buffers::new(&self.device, count, transforms)?;
        }
        self.first_block = objects.first_block;
        self.frame = (self.frame + 1) % READ_BACKS;
        Ok(())
    }

    /// Those of the models' buffers are left out.
    pub fn addresses(&self) -> Addresses {
        Addresses {
            meshes: 0,
            materials: 0,
            leaves: 0,
            seeds: 0,
            objects: self.buffers.objects.address,
            transforms: self.buffers.transforms.address,
            selected: self.buffers.selected.address,
            blocks: self.buffers.blocks.address,
            totals: self.buffers.totals.address,
            draws: self.buffers.draws.address,
            columns: 0,
            lamps: 0,
            lamp_cells: 0,
            unused: 0,
        }
    }

    /// The data goes through the command buffer, so frames that are still running keep theirs.
    pub fn upload(&self, passes: &mut Passes, frame: &FrameData, objects: &Objects) {
        let commands = passes.commands;
        passes.run("upload", &[Use::UploadBuffers], || {
            let buffers = &self.buffers;
            self.update(commands, &buffers.frame, bytes(std::slice::from_ref(frame)));
            self.update(commands, &buffers.objects, bytes(&objects.objects));
            self.update(commands, &buffers.transforms, bytes(&objects.transforms));
        });
    }

    fn update(&self, commands: vk::CommandBuffer, buffer: &Buffer, data: &[u8]) {
        // The most that one command may have.
        const CHUNK: usize = 65536;
        let raw = &self.device.raw;
        for (i, chunk) in data.chunks(CHUNK).enumerate() {
            unsafe { raw.cmd_update_buffer(commands, buffer.raw, (i * CHUNK) as u64, chunk) };
        }
    }

    pub fn constants(&self, view: u32) -> Constants {
        Constants {
            frame: self.buffers.frame.address,
            view,
            unused: 0,
        }
    }

    /// Fills `FIRST` and the selections of the shadows.
    pub fn first(
        &self,
        passes: &mut Passes,
        layout: vk::PipelineLayout,
        pyramid: Use,
        cascades: u32,
    ) {
        self.select(
            passes,
            layout,
            pyramid,
            *self.pipelines.first,
            FIRST,
            1 + cascades,
        );
    }

    /// Fills `SECOND` and `VISIBLE`.
    pub fn second(&self, passes: &mut Passes, layout: vk::PipelineLayout, pyramid: Use) {
        self.select(passes, layout, pyramid, *self.pipelines.second, SECOND, 2);
    }

    fn select(
        &self,
        passes: &mut Passes,
        layout: vk::PipelineLayout,
        pyramid: Use,
        cull: vk::Pipeline,
        first: u32,
        count: u32,
    ) {
        let blocks = self.first_block[BUCKETS];
        let (raw, commands) = (&self.device.raw, passes.commands);
        let point = vk::PipelineBindPoint::COMPUTE;
        let constants = self.constants(first);
        // One shader run fills both selections of the second time.
        let rows = if first == SECOND { 1 } else { count };
        for (pipeline, x, y) in [
            (cull, blocks, rows),
            (*self.pipelines.scan, BUCKETS as u32, count),
            (*self.pipelines.emit, blocks, count),
        ] {
            passes.run("cull", &[Use::ComputeBuffers, pyramid], || unsafe {
                raw.cmd_bind_pipeline(commands, point, pipeline);
                let stages = CONSTANT_STAGES;
                raw.cmd_push_constants(commands, layout, stages, 0, bytes(&[constants]));
                raw.cmd_dispatch(commands, x, y, 1);
            });
        }
    }

    /// Draws one bucket of a selection. The pipeline and the models' buffers must be bound.
    pub fn draw(&self, commands: vk::CommandBuffer, selection: u32, surface: usize) {
        let [first, end] = [self.first_block[surface], self.first_block[surface + 1]];
        if first == end {
            return;
        }
        let row = selection * self.first_block[BUCKETS];
        let offset = u64::from(row + first) * BLOCK as u64 * u64::from(DRAW_SIZE);
        let total = u64::from(selection) * BUCKETS as u64 + surface as u64;
        unsafe {
            self.device.raw.cmd_draw_indexed_indirect_count(
                commands,
                self.buffers.draws.raw,
                offset,
                self.buffers.totals.raw,
                total * size_of::<Counts>() as u64,
                (end - first) * BLOCK as u32,
                DRAW_SIZE,
            );
        }
    }

    /// Copies the counts for `statistics`.
    pub fn read_back(&self, passes: &mut Passes) {
        let (raw, commands) = (&self.device.raw, passes.commands);
        passes.barrier(&[Use::ReadBackBuffers]);
        let size = TOTALS * size_of::<Counts>() as u64;
        let region = vk::BufferCopy {
            dst_offset: u64::from(self.frame) * size,
            size,
            ..Default::default()
        };
        let barrier = [vk::MemoryBarrier2::default()
            .src_stage_mask(vk::PipelineStageFlags2::ALL_TRANSFER)
            .src_access_mask(vk::AccessFlags2::TRANSFER_WRITE)
            .dst_stage_mask(vk::PipelineStageFlags2::HOST)
            .dst_access_mask(vk::AccessFlags2::HOST_READ)];
        let barrier = vk::DependencyInfo::default().memory_barriers(&barrier);
        unsafe {
            let (from, to) = (self.buffers.totals.raw, self.read_back.raw);
            raw.cmd_copy_buffer(commands, from, to, &[region]);
            raw.cmd_pipeline_barrier2(commands, &barrier);
        }
    }

    /// Of the last frame if `age` is 0, or of one before it. That frame must be done.
    pub fn statistics(&self, age: u32, cascades: u32) -> Result<Statistics> {
        if age >= READ_BACKS {
            return Err("the frame is too old".into());
        }
        let frame = (self.frame + READ_BACKS - age) % READ_BACKS;
        let data = self.read_back.read()?;
        let numbers: Vec<u32> = data
            .as_chunks()
            .0
            .iter()
            .map(|b| u32::from_ne_bytes(*b))
            .collect();
        let row = frame as usize * TOTALS as usize;
        let counts = |selection: u32| {
            let first = (row + selection as usize * BUCKETS) * 4;
            let mut sum = Counts::default();
            for total in numbers[first..first + BUCKETS * 4].chunks(4) {
                sum.draws += total[0];
                sum.triangles += total[1];
                sum.outside += total[2];
                sum.hidden += total[3];
            }
            sum
        };
        Ok(Statistics {
            camera: counts(VISIBLE),
            hidden_early: counts(FIRST).hidden,
            shadows: (0..cascades).map(|i| counts(SHADOWS + i)).collect(),
        })
    }
}

pub(crate) const CONSTANT_STAGES: vk::ShaderStageFlags = vk::ShaderStageFlags::from_raw(
    vk::ShaderStageFlags::VERTEX.as_raw()
        | vk::ShaderStageFlags::FRAGMENT.as_raw()
        | vk::ShaderStageFlags::COMPUTE.as_raw(),
);
