//! Turns pictures of the surroundings into cubes that show what mirrors of growing roughness would show.

use std::ops::Range;
use std::sync::Arc;

use ash::vk;
use glam::Vec3;

use crate::buffer::bytes;
use crate::culling::{CONSTANT_STAGES, Constants};
use crate::device::Owned;
use crate::passes::{Passes, Use};
use crate::pipeline::compute_pipeline;
use crate::scene::Camera;
use crate::storage::descriptor_sets;
use crate::view::{Layouts, spirv};
use crate::{Device, Image, ImageDesc, Result};

pub(crate) const FORMAT: vk::Format = vk::Format::R16G16B16A16_SFLOAT;
/// Of increasing roughness. Matches `LAST_LEVEL` in light.glsl.
const LEVELS: u32 = 6;
pub(crate) const SIDES: u32 = 6;

/// Makes one cube at a time, of one size.
pub(crate) struct CubeMaker {
    device: Arc<Device>,
    layouts: Arc<Layouts>,
    /// The light, see environment.rs.
    set: vk::DescriptorSet,
    pipelines: Arc<Pipelines>,
    size: u32,
    /// The surroundings as they are, with halved levels to choose from.
    sharp: Image,
    /// `sharp` has the state that `filter` leaves it in.
    used: bool,
    /// The levels of a cube, before they are copied to their place.
    rough: Image,
    steps: Steps,
}

struct Pipelines {
    sky: Owned<vk::Pipeline>,
    copy: Owned<vk::Pipeline>,
    half: Owned<vk::Pipeline>,
    blur: Owned<vk::Pipeline>,
}

/// Descriptor sets with the images of one step, for each level and side.
struct Steps {
    _pool: Owned<vk::DescriptorPool>,
    /// Write the sides of `sharp`. The first level also reads the picture of a probe's side.
    sharp: Vec<[vk::DescriptorSet; SIDES as usize]>,
    rough: Vec<[vk::DescriptorSet; SIDES as usize]>,
}

fn new_cube(
    device: &Arc<Device>,
    size: u32,
    levels: u32,
    usage: vk::ImageUsageFlags,
) -> Result<Image> {
    let desc = ImageDesc {
        format: FORMAT,
        extent: vk::Extent2D {
            width: size,
            height: size,
        },
        levels,
        layers: SIDES,
        cube: true,
        usage: vk::ImageUsageFlags::SAMPLED | usage,
        ..Default::default()
    };
    Image::new(device, &desc)
}

/// The camera whose picture, mirrored, is a side of a cube.
pub(crate) fn side_camera(eye: Vec3, side: u32) -> Camera {
    let (forward, up) = [
        (Vec3::X, Vec3::Y),
        (-Vec3::X, Vec3::Y),
        (Vec3::Y, -Vec3::Z),
        (-Vec3::Y, Vec3::Z),
        (Vec3::Z, Vec3::Y),
        (-Vec3::Z, Vec3::Y),
    ][side as usize];
    Camera {
        eye,
        forward,
        up,
        fov: std::f32::consts::FRAC_PI_2,
        near: 0.1,
    }
}

/// An empty cube to filter into.
pub(crate) fn cube(device: &Arc<Device>, size: u32) -> Result<Image> {
    new_cube(device, size, LEVELS, vk::ImageUsageFlags::TRANSFER_DST)
}

impl CubeMaker {
    pub fn new(
        device: &Arc<Device>,
        layouts: &Arc<Layouts>,
        set: vk::DescriptorSet,
        size: u32,
    ) -> Result<Self> {
        let pipeline = |code: &[u8]| compute_pipeline(device, *layouts.pipeline, code, [false; 3]);
        let pipelines = Arc::new(Pipelines {
            sky: pipeline(spirv!("cube_sky.comp"))?,
            copy: pipeline(spirv!("cube_copy.comp"))?,
            half: pipeline(spirv!("cube_half.comp"))?,
            blur: pipeline(spirv!("cube_blur.comp"))?,
        });
        Self::with_pipelines(device, layouts, set, pipelines, size)
    }

    /// For cubes of another size.
    pub fn another(&self, size: u32) -> Result<Self> {
        let pipelines = self.pipelines.clone();
        Self::with_pipelines(&self.device, &self.layouts, self.set, pipelines, size)
    }

    fn with_pipelines(
        device: &Arc<Device>,
        layouts: &Arc<Layouts>,
        set: vk::DescriptorSet,
        pipelines: Arc<Pipelines>,
        size: u32,
    ) -> Result<Self> {
        let storage = vk::ImageUsageFlags::STORAGE;
        let copied = storage | vk::ImageUsageFlags::TRANSFER_SRC;
        let sharp = new_cube(device, size, size.ilog2() + 1, storage)?;
        let rough = new_cube(device, size, LEVELS, copied)?;
        Ok(Self {
            steps: Steps::new(device, layouts, &sharp, &rough)?,
            device: device.clone(),
            layouts: layouts.clone(),
            set,
            pipelines,
            size,
            sharp,
            used: false,
            rough,
        })
    }

    /// To be called once in each frame that uses this, before all else. Sides from earlier frames are kept.
    pub fn start(&mut self, passes: &mut Passes) {
        if self.used {
            passes.keep(Use::Storage(&self.sharp));
        }
        self.used = true;
    }

    /// Sets where `copy_side` takes its pictures from. The GPU must not use this.
    pub fn set_picture(&self, picture: &Image) {
        for set in &self.steps.sharp[0] {
            let layout = vk::ImageLayout::READ_ONLY_OPTIMAL;
            write_source(&self.device, *set, picture.view, layout);
        }
    }

    /// Fills all sides with the sky. `frame` is the address of the frame's data.
    pub fn draw_sky(&self, passes: &mut Passes, frame: vk::DeviceAddress) {
        passes.barrier(&[Use::ComputeBuffers, Use::Storage(&self.sharp)]);
        for (side, step) in (0..).zip(&self.steps.sharp[0]) {
            let pipeline = &self.pipelines.sky;
            self.dispatch(passes, pipeline, *step, self.size, (frame, side, 0.0));
        }
    }

    /// Fills one side with the picture of its `side_camera`.
    pub fn copy_side(&self, passes: &mut Passes, picture: &Image, side: u32) {
        passes.barrier(&[Use::Compute(picture), Use::Storage(&self.sharp)]);
        let step = self.steps.sharp[0][side as usize];
        let pipeline = &self.pipelines.copy;
        self.dispatch(passes, pipeline, step, self.size, (0, side, 0.0));
    }

    /// Makes all levels of some sides of a cube. After the last side comes the first one again.
    pub fn filter(&self, passes: &mut Passes, target: &Image, sides: Range<u32>) {
        let sides = || sides.clone().map(|side| side % SIDES);
        let sharp = Use::Storage(&self.sharp);
        for (level, steps) in (0..).zip(&self.steps.sharp).skip(1) {
            passes.barrier(&[sharp]);
            for side in sides() {
                let (step, pipeline) = (steps[side as usize], &self.pipelines.half);
                self.dispatch(passes, pipeline, step, self.size >> level, (0, side, 0.0));
            }
        }
        passes.barrier(&[Use::Compute(&self.sharp), Use::Storage(&self.rough)]);
        for (level, steps) in (0..).zip(&self.steps.rough) {
            let roughness = level as f32 / (LEVELS - 1) as f32;
            for side in sides() {
                let (step, pipeline) = (steps[side as usize], &self.pipelines.blur);
                self.dispatch(
                    passes,
                    pipeline,
                    step,
                    self.size >> level,
                    (0, side, roughness),
                );
            }
        }
        passes.barrier(&[Use::CopyFrom(&self.rough), Use::CopyTo(target)]);
        let parts = sides().flat_map(|side| (0..LEVELS).map(move |level| (side, level)));
        let regions = parts.map(|(side, level)| {
            let layers = vk::ImageSubresourceLayers {
                aspect_mask: vk::ImageAspectFlags::COLOR,
                mip_level: level,
                base_array_layer: side,
                layer_count: 1,
            };
            vk::ImageCopy::default()
                .src_subresource(layers)
                .dst_subresource(layers)
                .extent(vk::Extent3D {
                    width: self.size >> level,
                    height: self.size >> level,
                    depth: 1,
                })
        });
        let regions: Vec<_> = regions.collect();
        unsafe {
            self.device.raw.cmd_copy_image(
                passes.commands,
                self.rough.raw,
                vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
                target.raw,
                vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                &regions,
            );
        }
        // The next one starts with writes to `sharp`, maybe in the next frame.
        passes.barrier(&[Use::Fragment(target), sharp]);
    }

    /// Runs one step over a side with `size` rows. The values are for cube.glsl.
    fn dispatch(
        &self,
        passes: &Passes,
        pipeline: &Owned<vk::Pipeline>,
        step: vk::DescriptorSet,
        size: u32,
        (frame, side, roughness): (vk::DeviceAddress, u32, f32),
    ) {
        let (raw, commands) = (&self.device.raw, passes.commands);
        let (point, layout) = (vk::PipelineBindPoint::COMPUTE, *self.layouts.pipeline);
        let constants = [Constants {
            frame,
            view: side,
            unused: roughness.to_bits(),
        }];
        unsafe {
            raw.cmd_bind_pipeline(commands, point, **pipeline);
            let sets = [step, self.set];
            raw.cmd_bind_descriptor_sets(commands, point, layout, 2, &sets, &[]);
            raw.cmd_push_constants(commands, layout, CONSTANT_STAGES, 0, bytes(&constants));
            raw.cmd_dispatch(commands, size.div_ceil(8), size.div_ceil(8), 1);
        }
    }
}

impl Steps {
    fn new(device: &Arc<Device>, layouts: &Layouts, sharp: &Image, rough: &Image) -> Result<Self> {
        let sides = SIDES as usize;
        let count = (sharp.parts.len() + rough.parts.len()) as u32;
        let size = |ty| vk::DescriptorPoolSize {
            ty,
            descriptor_count: count,
        };
        let sizes = [
            size(vk::DescriptorType::SAMPLED_IMAGE),
            size(vk::DescriptorType::STORAGE_IMAGE),
        ];
        let info = vk::DescriptorPoolCreateInfo::default()
            .max_sets(count)
            .pool_sizes(&sizes);
        let (pool, sets) = descriptor_sets(device, &info, &vec![*layouts.step; count as usize])?;
        let (sharp_sets, rough_sets) = sets.split_at(sharp.parts.len());
        let general = vk::ImageLayout::GENERAL;
        // The views of an image go through all levels of a side, then through the next side.
        let part = |image: &Image, level: usize, side: usize| {
            image.parts[side * (image.parts.len() / sides) + level]
        };
        let group = |sets: &[vk::DescriptorSet]| -> Vec<[vk::DescriptorSet; SIDES as usize]> {
            sets.as_chunks().0.to_vec()
        };
        let steps = Self {
            _pool: pool,
            sharp: group(sharp_sets),
            rough: group(rough_sets),
        };
        for (level, sets) in steps.sharp.iter().enumerate() {
            for (side, set) in sets.iter().enumerate() {
                write_target(device, *set, part(sharp, level, side));
                if level > 0 {
                    write_source(device, *set, part(sharp, level - 1, side), general);
                }
            }
        }
        for (level, sets) in steps.rough.iter().enumerate() {
            for (side, set) in sets.iter().enumerate() {
                write_target(device, *set, part(rough, level, side));
                let layout = vk::ImageLayout::READ_ONLY_OPTIMAL;
                write_source(device, *set, sharp.view, layout);
            }
        }
        Ok(steps)
    }
}

fn write_target(device: &Device, set: vk::DescriptorSet, view: vk::ImageView) {
    let kind = vk::DescriptorType::STORAGE_IMAGE;
    write_step(device, set, 1, kind, (view, vk::ImageLayout::GENERAL));
}

fn write_source(
    device: &Device,
    set: vk::DescriptorSet,
    view: vk::ImageView,
    layout: vk::ImageLayout,
) {
    let kind = vk::DescriptorType::SAMPLED_IMAGE;
    write_step(device, set, 0, kind, (view, layout));
}

fn write_step(
    device: &Device,
    set: vk::DescriptorSet,
    binding: u32,
    kind: vk::DescriptorType,
    (view, layout): (vk::ImageView, vk::ImageLayout),
) {
    let images = [vk::DescriptorImageInfo::default()
        .image_view(view)
        .image_layout(layout)];
    let write = vk::WriteDescriptorSet::default()
        .dst_set(set)
        .dst_binding(binding)
        .descriptor_type(kind)
        .image_info(&images);
    unsafe { device.raw.update_descriptor_sets(&[write], &[]) };
}
