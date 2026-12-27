//! A small frame graph: passes run in the order in which they are recorded, and say what they use.
//! The barriers between them, the image layouts and the GPU times follow from that.

use std::collections::HashMap;
use std::sync::Arc;

use ash::vk;
use vk::{AccessFlags2 as Access, ImageLayout as Layout, PipelineStageFlags2 as Stage};

use crate::device::Owned;
use crate::{Device, Image, Result};

/// What a pass does with a resource. The scene's buffers count as one resource.
#[derive(Clone, Copy)]
pub(crate) enum Use<'a> {
    /// Copies to buffers.
    UploadBuffers,
    /// Reads and writes buffers in compute shaders.
    ComputeBuffers,
    /// Reads buffers in shaders and as indirect draws.
    DrawBuffers,
    /// Copies from buffers, and then reads the copies on the CPU.
    ReadBackBuffers,
    Color(&'a Image),
    /// Tests and writes.
    Depth(&'a Image),
    /// Tests only.
    DepthTest(&'a Image),
    /// Reads in compute shaders.
    Compute(&'a Image),
    /// Reads in fragment shaders.
    Fragment(&'a Image),
    /// Reads and writes in compute shaders.
    Storage(&'a Image),
    CopyFrom(&'a Image),
    CopyTo(&'a Image),
}

struct Usage {
    stages: Stage,
    access: Access,
    writes: bool,
    layout: Layout,
}

impl<'a> Use<'a> {
    fn image(self) -> Option<&'a Image> {
        match self {
            Self::UploadBuffers
            | Self::ComputeBuffers
            | Self::DrawBuffers
            | Self::ReadBackBuffers => None,
            Self::Color(image)
            | Self::Depth(image)
            | Self::DepthTest(image)
            | Self::Compute(image)
            | Self::Fragment(image)
            | Self::Storage(image)
            | Self::CopyFrom(image)
            | Self::CopyTo(image) => Some(image),
        }
    }

    fn access(self) -> Usage {
        let tests = Stage::EARLY_FRAGMENT_TESTS | Stage::LATE_FRAGMENT_TESTS;
        let (stages, access, writes, layout) = match self {
            Self::UploadBuffers => (
                Stage::ALL_TRANSFER,
                Access::TRANSFER_WRITE,
                true,
                Layout::UNDEFINED,
            ),
            Self::ComputeBuffers => (
                Stage::COMPUTE_SHADER,
                Access::SHADER_STORAGE_READ | Access::SHADER_STORAGE_WRITE,
                true,
                Layout::UNDEFINED,
            ),
            Self::DrawBuffers => (
                Stage::DRAW_INDIRECT | Stage::VERTEX_SHADER | Stage::FRAGMENT_SHADER,
                Access::INDIRECT_COMMAND_READ | Access::SHADER_STORAGE_READ,
                false,
                Layout::UNDEFINED,
            ),
            Self::ReadBackBuffers => (
                Stage::ALL_TRANSFER,
                Access::TRANSFER_READ,
                false,
                Layout::UNDEFINED,
            ),
            Self::Color(_) => (
                Stage::COLOR_ATTACHMENT_OUTPUT,
                Access::COLOR_ATTACHMENT_READ | Access::COLOR_ATTACHMENT_WRITE,
                true,
                Layout::COLOR_ATTACHMENT_OPTIMAL,
            ),
            Self::Depth(_) => (
                tests,
                Access::DEPTH_STENCIL_ATTACHMENT_READ | Access::DEPTH_STENCIL_ATTACHMENT_WRITE,
                true,
                Layout::DEPTH_ATTACHMENT_OPTIMAL,
            ),
            Self::DepthTest(_) => (
                tests,
                Access::DEPTH_STENCIL_ATTACHMENT_READ,
                false,
                Layout::DEPTH_READ_ONLY_OPTIMAL,
            ),
            Self::Compute(_) => (
                Stage::COMPUTE_SHADER,
                Access::SHADER_SAMPLED_READ,
                false,
                Layout::READ_ONLY_OPTIMAL,
            ),
            Self::Fragment(_) => (
                Stage::FRAGMENT_SHADER,
                Access::SHADER_SAMPLED_READ,
                false,
                Layout::READ_ONLY_OPTIMAL,
            ),
            Self::Storage(_) => (
                Stage::COMPUTE_SHADER,
                Access::SHADER_STORAGE_READ
                    | Access::SHADER_STORAGE_WRITE
                    | Access::SHADER_SAMPLED_READ,
                true,
                Layout::GENERAL,
            ),
            Self::CopyFrom(_) => (
                Stage::ALL_TRANSFER,
                Access::TRANSFER_READ,
                false,
                Layout::TRANSFER_SRC_OPTIMAL,
            ),
            Self::CopyTo(_) => (
                Stage::ALL_TRANSFER,
                Access::TRANSFER_WRITE,
                true,
                Layout::TRANSFER_DST_OPTIMAL,
            ),
        };
        // One layout for all reads of a depth image, so that it can be tested and read at once.
        let depth = self.image().is_some_and(Image::is_depth);
        Usage {
            stages,
            access,
            writes,
            layout: if depth && layout == Layout::READ_ONLY_OPTIMAL {
                Layout::DEPTH_READ_ONLY_OPTIMAL
            } else {
                layout
            },
        }
    }
}

/// What happened to a resource so far.
#[derive(Clone, Copy, Debug, PartialEq)]
struct State {
    layout: Layout,
    /// The last write, or the last change of the layout.
    write: (Stage, Access),
    /// Reads that already wait for that write.
    reads: (Stage, Access),
}

impl State {
    /// Earlier frames may have done anything, and their content is not needed.
    const UNKNOWN: Self = Self {
        layout: Layout::UNDEFINED,
        write: (Stage::ALL_COMMANDS, Access::MEMORY_WRITE),
        reads: (Stage::NONE, Access::NONE),
    };

    /// Goes to the state after the use. Returns the stages and writes to wait for, if any.
    fn advance(&mut self, new: &Usage) -> Option<(Stage, Access)> {
        let moves = self.layout != new.layout;
        if !new.writes
            && !moves
            && self.reads.0.contains(new.stages)
            && self.reads.1.contains(new.access)
        {
            return None;
        }
        let wait = if new.writes || moves {
            (self.write.0 | self.reads.0, self.write.1)
        } else {
            self.write
        };
        let used = (new.stages, new.access);
        if new.writes {
            self.write = used;
            self.reads = (Stage::NONE, Access::NONE);
        } else if moves {
            // Later reads in other stages must wait until the layout has changed.
            self.write = (new.stages, Access::NONE);
            self.reads = used;
        } else {
            self.reads = (self.reads.0 | used.0, self.reads.1 | used.1);
        }
        self.layout = new.layout;
        Some(wait)
    }
}

/// Records the passes of one frame.
pub(crate) struct Passes<'a> {
    device: &'a Device,
    pub commands: vk::CommandBuffer,
    images: HashMap<vk::Image, State>,
    buffers: State,
    timer: &'a Timer,
    names: Vec<&'static str>,
    /// Within `group`.
    grouped: bool,
}

impl<'a> Passes<'a> {
    pub fn new(device: &'a Device, commands: vk::CommandBuffer, timer: &'a Timer) -> Self {
        timer.begin(commands);
        Self {
            device,
            commands,
            images: HashMap::new(),
            buffers: State::UNKNOWN,
            timer,
            names: Vec::new(),
            grouped: false,
        }
    }

    /// The names of all passes, for [`Timer::finish`].
    pub fn names(self) -> Vec<&'static str> {
        // What comes after the last pass is not counted, but must end too.
        self.timer
            .stop_counting(self.commands, self.names.len() as u32 + 1);
        self.names
    }

    /// Without this, the first use of an image in a frame drops what was in it. The last pass of
    /// the earlier frame must have used the image in the same way as `last`.
    pub fn keep(&mut self, last: Use) {
        let image = last.image().expect("buffers are always kept");
        let state = State {
            layout: last.access().layout,
            ..State::UNKNOWN
        };
        self.images.insert(image.raw, state);
    }

    /// Runs a pass after everything that it depends on. Its GPU time is added to `name`.
    pub fn run(&mut self, name: &'static str, uses: &[Use], record: impl FnOnce()) {
        self.barrier(uses);
        record();
        self.end(name);
    }

    /// Takes the time of all passes that `record` runs as if they were one.
    pub fn group(
        &mut self,
        name: &'static str,
        record: impl FnOnce(&mut Self) -> Result<()>,
    ) -> Result<()> {
        let within = std::mem::replace(&mut self.grouped, true);
        let result = record(self);
        self.grouped = within;
        self.end(name);
        result
    }

    fn end(&mut self, name: &'static str) {
        if !self.grouped {
            self.names.push(name);
            let passes = self.names.len() as u32;
            self.timer.write(self.commands, passes);
            self.timer.count(self.commands, passes);
        }
    }

    /// Like `run`, for work between two passes that belongs to the next one.
    pub fn barrier(&mut self, uses: &[Use]) {
        let mut images = Vec::new();
        let mut buffers = Vec::new();
        for usage in uses {
            let new = usage.access();
            let Some(image) = usage.image() else {
                if let Some((stages, access)) = self.buffers.advance(&new) {
                    buffers.push(
                        vk::MemoryBarrier2::default()
                            .src_stage_mask(stages)
                            .src_access_mask(access)
                            .dst_stage_mask(new.stages)
                            .dst_access_mask(new.access),
                    );
                }
                continue;
            };
            let state = self.images.entry(image.raw).or_insert(State::UNKNOWN);
            let old_layout = state.layout;
            if let Some((stages, access)) = state.advance(&new) {
                images.push(
                    vk::ImageMemoryBarrier2::default()
                        .src_stage_mask(stages)
                        .src_access_mask(access)
                        .dst_stage_mask(new.stages)
                        .dst_access_mask(new.access)
                        .old_layout(old_layout)
                        .new_layout(new.layout)
                        .image(image.raw)
                        .subresource_range(image.range()),
                );
            }
        }
        if images.is_empty() && buffers.is_empty() {
            return;
        }
        let info = vk::DependencyInfo::default()
            .memory_barriers(&buffers)
            .image_memory_barriers(&images);
        unsafe { self.device.raw.cmd_pipeline_barrier2(self.commands, &info) };
    }
}

/// How often shaders ran.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Work {
    pub vertices: u64,
    pub fragments: u64,
    pub compute: u64,
}

/// Measures the GPU time of passes, and counts their work if the device was made for that.
pub(crate) struct Timer {
    device: Arc<Device>,
    pool: Owned<vk::QueryPool>,
    counters: Option<Owned<vk::QueryPool>>,
    /// Which part of the pool the last frame uses.
    frame: u32,
    /// The passes of the last frames, each at the place of its part of the pool.
    names: [Vec<&'static str>; Timer::FRAMES as usize],
}

impl Timer {
    /// So many submissions may overlap without mixing their times.
    const FRAMES: u32 = 4;
    const QUERIES: u32 = 64;

    pub fn new(device: &Arc<Device>) -> Result<Self> {
        let info = vk::QueryPoolCreateInfo::default()
            .query_type(vk::QueryType::TIMESTAMP)
            .query_count(Self::FRAMES * Self::QUERIES);
        let new = |info: &vk::QueryPoolCreateInfo| -> Result<_> {
            let pool = unsafe { device.raw.create_query_pool(info, None)? };
            Ok(Owned::new(device, pool, |device, pool| unsafe {
                device.destroy_query_pool(pool, None);
            }))
        };
        let counted = vk::QueryPipelineStatisticFlags::VERTEX_SHADER_INVOCATIONS
            | vk::QueryPipelineStatisticFlags::FRAGMENT_SHADER_INVOCATIONS
            | vk::QueryPipelineStatisticFlags::COMPUTE_SHADER_INVOCATIONS;
        let counters = info
            .query_type(vk::QueryType::PIPELINE_STATISTICS)
            .pipeline_statistics(counted);
        Ok(Self {
            device: device.clone(),
            pool: new(&info)?,
            counters: device.counts_work.then(|| new(&counters)).transpose()?,
            frame: 0,
            names: Default::default(),
        })
    }

    /// To be called before each frame.
    pub fn advance(&mut self) {
        self.frame = (self.frame + 1) % Self::FRAMES;
        self.names[self.frame as usize].clear();
    }

    /// To be called after each frame.
    pub fn finish(&mut self, names: Vec<&'static str>) {
        self.names[self.frame as usize] = names;
    }

    fn begin(&self, commands: vk::CommandBuffer) {
        if self.device.timestamp_period > 0.0 {
            let (raw, first) = (&self.device.raw, self.frame * Self::QUERIES);
            unsafe { raw.cmd_reset_query_pool(commands, *self.pool, first, Self::QUERIES) };
            self.write(commands, 0);
        }
        if let Some(counters) = &self.counters {
            let (raw, first) = (&self.device.raw, self.frame * Self::QUERIES);
            unsafe { raw.cmd_reset_query_pool(commands, **counters, first, Self::QUERIES) };
            self.count(commands, 0);
        }
    }

    /// Starts to count the work of the pass with this number. That of the one before ends.
    fn count(&self, commands: vk::CommandBuffer, pass: u32) {
        self.stop_counting(commands, pass);
        if let Some(counters) = self.counters.as_ref().filter(|_| pass < Self::QUERIES) {
            let query = self.frame * Self::QUERIES + pass;
            let none = vk::QueryControlFlags::empty();
            unsafe { (self.device.raw).cmd_begin_query(commands, **counters, query, none) };
        }
    }

    /// Ends the counting of the pass before this one.
    fn stop_counting(&self, commands: vk::CommandBuffer, pass: u32) {
        let pass = pass.checked_sub(1).filter(|pass| *pass < Self::QUERIES);
        if let Some((counters, pass)) = self.counters.as_ref().zip(pass) {
            let query = self.frame * Self::QUERIES + pass;
            unsafe { (self.device.raw).cmd_end_query(commands, **counters, query) };
        }
    }

    /// Like `read`, but how often shaders ran. Empty if the device was not made to count that.
    pub fn work(&self, age: u32) -> Result<Vec<(&'static str, Work)>> {
        if age >= Self::FRAMES {
            return Err("the frame is too old".into());
        }
        let frame = (self.frame + Self::FRAMES - age) % Self::FRAMES;
        let names = &self.names[frame as usize];
        let Some(counters) = self.counters.as_ref().filter(|_| !names.is_empty()) else {
            return Ok(Vec::new());
        };
        // In the order of the bits of the flags.
        let mut numbers = vec![[0_u64; 3]; names.len().min(Self::QUERIES as usize)];
        unsafe {
            self.device.raw.get_query_pool_results(
                **counters,
                frame * Self::QUERIES,
                &mut numbers,
                vk::QueryResultFlags::TYPE_64,
            )?;
        }
        let mut all: Vec<(&str, Work)> = Vec::new();
        for (name, [vertices, fragments, compute]) in names.iter().zip(numbers) {
            let i = all.iter().position(|(known, _)| known == name);
            let i = i.unwrap_or_else(|| {
                all.push((name, Work::default()));
                all.len() - 1
            });
            let sum = &mut all[i].1;
            sum.vertices += vertices;
            sum.fragments += fragments;
            sum.compute += compute;
        }
        Ok(all)
    }

    fn write(&self, commands: vk::CommandBuffer, query: u32) {
        if self.device.timestamp_period > 0.0 && query < Self::QUERIES {
            let (stage, query) = (Stage::ALL_COMMANDS, self.frame * Self::QUERIES + query);
            let raw = &self.device.raw;
            unsafe { raw.cmd_write_timestamp2(commands, stage, *self.pool, query) };
        }
    }

    /// Milliseconds for each name, in the order of the first pass with that name. For the last
    /// frame if `age` is 0, or for one before it. That frame must be done. Empty if the device
    /// cannot measure times.
    pub fn read(&self, age: u32) -> Result<Vec<(&'static str, f64)>> {
        if age >= Self::FRAMES {
            return Err("the frame is too old".into());
        }
        let frame = (self.frame + Self::FRAMES - age) % Self::FRAMES;
        let names = &self.names[frame as usize];
        let count = (names.len() + 1).min(Self::QUERIES as usize);
        if self.device.timestamp_period <= 0.0 || names.is_empty() {
            return Ok(Vec::new());
        }
        let mut stamps = vec![0_u64; count];
        unsafe {
            self.device.raw.get_query_pool_results(
                *self.pool,
                frame * Self::QUERIES,
                &mut stamps,
                vk::QueryResultFlags::TYPE_64,
            )?;
        }
        let mut times: Vec<(&str, f64)> = Vec::new();
        for (name, pair) in names.iter().zip(stamps.windows(2)) {
            let ticks = pair[1].saturating_sub(pair[0]) as f64;
            let time = ticks * f64::from(self.device.timestamp_period) / 1e6;
            match times.iter_mut().find(|(known, _)| known == name) {
                Some((_, sum)) => *sum += time,
                None => times.push((name, time)),
            }
        }
        Ok(times)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WRITE: Usage = Usage {
        stages: Stage::COMPUTE_SHADER,
        access: Access::SHADER_STORAGE_WRITE,
        writes: true,
        layout: Layout::GENERAL,
    };
    const FRAGMENT: Usage = Usage {
        stages: Stage::FRAGMENT_SHADER,
        access: Access::SHADER_SAMPLED_READ,
        writes: false,
        layout: Layout::READ_ONLY_OPTIMAL,
    };
    const COMPUTE: Usage = Usage {
        stages: Stage::COMPUTE_SHADER,
        ..FRAGMENT
    };

    #[test]
    fn reads_wait_once_for_a_write() {
        let mut state = State::UNKNOWN;
        assert_eq!(state.advance(&WRITE), Some(State::UNKNOWN.write));
        let (stages, access) = state.advance(&FRAGMENT).unwrap();
        assert_eq!(
            (stages, access),
            (Stage::COMPUTE_SHADER, Access::SHADER_STORAGE_WRITE)
        );
        assert_eq!(state.advance(&FRAGMENT), None);
        // Another stage must wait for the change of the layout, which the first read did.
        let (stages, _) = state.advance(&COMPUTE).unwrap();
        assert_eq!(stages, Stage::FRAGMENT_SHADER);
        assert_eq!(state.advance(&COMPUTE), None);
        assert_eq!(state.advance(&FRAGMENT), None);
    }

    #[test]
    fn writes_wait_for_all_reads_and_for_writes() {
        let mut state = State::UNKNOWN;
        state.advance(&WRITE);
        assert!(state.advance(&WRITE).is_some());
        state.advance(&FRAGMENT);
        state.advance(&COMPUTE);
        let (stages, _) = state.advance(&WRITE).unwrap();
        assert!(stages.contains(Stage::FRAGMENT_SHADER | Stage::COMPUTE_SHADER));
    }
}
