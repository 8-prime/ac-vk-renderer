//! Everything that belongs to one picture of the scene: its targets, shadow maps and passes.

use std::sync::Arc;

use ash::vk;
use glam::{Mat4, Vec2, Vec3, Vec4};

use crate::atmosphere::{HAZE_HEIGHT, SkyLight, brightness, haze_loss};
use crate::buffer::bytes;
use crate::cascades::{cascades, count as cascade_count};
use crate::culling::VISIBLE;
use crate::culling::{
    CONSTANT_STAGES, Constants, CullPipelines, Culling, FIRST, SECOND, SHADOWS, Statistics,
};
use crate::device::Owned;
use crate::frame::{BLEND, FrameData, Instance, MAX_CASCADES, Objects, ProbeTable, View};
use crate::lamps::{Chosen, LAMP_MAP, LampBuffers, lamp_pipeline, measured};
use crate::lens::Lens;
use crate::mirrors::GpuMirror;
use crate::passes::{Passes, Use};
use crate::pipeline::{Depth, PipelineDesc, compute_pipeline, pipeline, pipeline_layout};
use crate::renderer::{Occlusion, Output, Settings};
use crate::scene::{Lamps, Light, Sky, Vertex, Wind};
use crate::storage::{Storage, descriptor_sets, set_layout};
use crate::volume::VolumePlace;
use crate::{Device, Image, ImageDesc, Result};

pub(crate) const COLOR_FORMAT: vk::Format = vk::Format::R16G16B16A16_SFLOAT;
const NORMAL_FORMAT: vk::Format = vk::Format::A2B10G10R10_UNORM_PACK32;
const DEPTH_FORMAT: vk::Format = vk::Format::D32_SFLOAT;
/// How much is open, and whether nothing close is before the sun.
const OCCLUSION_FORMAT: vk::Format = vk::Format::R8G8B8A8_UNORM;
const MOTION_FORMAT: vk::Format = vk::Format::R16G16B16A16_SFLOAT;
const WATER_FORMAT: vk::Format = vk::Format::R8G8B8A8_UNORM;
/// The glow reaches about as many pixels as 2 to the power of this.
const GLOW_LEVELS: u32 = 7;
const ONE_PIXEL: vk::Extent2D = vk::Extent2D {
    width: 1,
    height: 1,
};
const PYRAMID_FORMAT: vk::Format = vk::Format::R32_SFLOAT;
/// Enough for pictures of 32768 pixels.
const MAX_PYRAMID_LEVELS: usize = 15;

macro_rules! spirv {
    ($name:literal) => {
        include_bytes!(concat!(env!("OUT_DIR"), "/", $name, ".spv"))
    };
}
pub(crate) use spirv;

/// What the shaders can reach. All of them use the same layout.
pub(crate) struct Layouts {
    /// Set 1: the images of one picture.
    target: Owned<vk::DescriptorSetLayout>,
    /// Set 2: an image to read and one to write in a compute shader.
    pub step: Owned<vk::DescriptorSetLayout>,
    /// Set 3: the light, see environment.rs.
    _environment: Owned<vk::DescriptorSetLayout>,
    pub pipeline: Owned<vk::PipelineLayout>,
}

impl Layouts {
    pub fn new(
        device: &Arc<Device>,
        storage: &Storage,
        environment: Owned<vk::DescriptorSetLayout>,
    ) -> Result<Self> {
        let (fragment, compute) = (
            vk::ShaderStageFlags::FRAGMENT,
            vk::ShaderStageFlags::COMPUTE,
        );
        let texture = vk::DescriptorType::SAMPLED_IMAGE;
        let image = vk::DescriptorType::STORAGE_IMAGE;
        let layout = |bindings: &[(vk::DescriptorType, vk::ShaderStageFlags)]| {
            let bindings: Vec<_> = (0..)
                .zip(bindings)
                .map(|(binding, (kind, stages))| {
                    vk::DescriptorSetLayoutBinding::default()
                        .binding(binding)
                        .descriptor_type(*kind)
                        .descriptor_count(1)
                        .stage_flags(*stages)
                })
                .collect();
            let info = vk::DescriptorSetLayoutCreateInfo::default().bindings(&bindings);
            set_layout(device, &info)
        };
        let target = layout(&[
            (vk::DescriptorType::COMBINED_IMAGE_SAMPLER, fragment),
            (texture, compute),
            (texture, fragment | compute),
            (texture, fragment | compute),
            (texture, fragment),
            (image, compute),
            (texture, compute),
            (texture, compute),
            (image, compute),
            (texture, fragment),
            (texture, compute),
            (texture, fragment | compute),
            (texture, compute),
            (texture, fragment),
            (texture, fragment),
            (texture, fragment | compute),
        ])?;
        let step = layout(&[(texture, fragment | compute), (image, compute)])?;
        let constants = [vk::PushConstantRange {
            stage_flags: CONSTANT_STAGES,
            offset: 0,
            size: size_of::<Constants>() as u32,
        }];
        let sets = [*storage.layout, *target, *step, *environment];
        Ok(Self {
            pipeline: pipeline_layout(device, &sets, &constants)?,
            target,
            step,
            _environment: environment,
        })
    }
}

/// What lights a picture.
pub(crate) struct Lighting<'a> {
    pub light: &'a Light,
    pub sky: &'a SkyLight,
    pub probes: &'a ProbeTable,
    pub lamps: &'a Lamps,
    /// Without those that move.
    pub fixed_lamps: bool,
    pub volume: VolumePlace,
    /// Reflections must not have the sun's disc, as its highlight is computed apart.
    pub sun_disc: bool,
    /// Things that move throw shadows, but are not seen.
    pub hide_moving: bool,
    /// Where the cube around the first moving thing was captured, and 1 if there is one.
    pub live: Vec4,
    /// The mirrors are those of the first moving thing, and the way from the world to its own space.
    pub wetness: f32,
    pub mirrors: &'a [GpuMirror],
    pub to_car: [Vec4; 3],
    /// Set 3.
    pub set: vk::DescriptorSet,
}

/// Draws the scene as linear light, for pictures of one size at a time.
pub(crate) struct SceneView {
    device: Arc<Device>,
    /// Shared with the models.
    storage: Arc<Storage>,
    layouts: Arc<Layouts>,
    settings: Settings,
    pub culling: Culling,
    lamp_pipeline: Arc<Owned<vk::Pipeline>>,
    lamp_buffers: LampBuffers,
    /// Those of the frame that was uploaded last.
    lamps: Chosen,
    pipelines: Arc<Pipelines>,
    shadow: Image,
    shadow_sampler: Owned<vk::Sampler>,
    targets: Targets,
    /// The camera's matrix of the last frame, whose depth is in the pyramid.
    pyramid_matrix: Option<Mat4>,
    /// That of the frame that was uploaded last.
    matrix: Mat4,
    before: Option<Before>,
    /// The same for the frame that was uploaded last.
    next: Option<Before>,
    /// Counts the frames, if they are blended.
    number: u32,
    /// The part of the targets that is drawn, from their first pixel.
    area: vk::Extent2D,
    /// How many shadow maps the frame has that was uploaded last.
    shadow_maps: u32,
    /// The sun's shadow maps of the last frame.
    kept: Option<KeptShadows>,
    /// One of them, if it is used again.
    idle: Option<usize>,
    /// The far one that was used again the last time.
    last_idle: usize,
}

struct KeptShadows {
    views: [View; MAX_CASCADES],
    sun: Vec3,
    eye: Vec3,
    objects: usize,
}

/// What blending needs to know of the last frame.
struct Before {
    /// Without the shift.
    matrix: Mat4,
    wind: Vec4,
    transforms: Vec<[Vec4; 3]>,
    /// Of the images in `Targets::blended`.
    image: usize,
}

/// Views with the same samples, temporal anti-aliasing, output and use of occlusion can share these.
#[derive(Clone)]
pub(crate) struct ViewPipelines {
    scene: Arc<Pipelines>,
    cull: Arc<CullPipelines>,
    /// Finds the lamps of each part of the view.
    lamps: Arc<Owned<vk::Pipeline>>,
}

impl ViewPipelines {
    /// `format` is that of the final pictures.
    pub fn new(
        device: &Arc<Device>,
        layouts: &Layouts,
        format: vk::Format,
        settings: &Settings,
    ) -> Result<Self> {
        if !matches!(settings.samples, 1 | 4) {
            return Err(format!("{} samples per pixel, not 1 or 4", settings.samples).into());
        }
        let layout = *layouts.pipeline;
        Ok(Self {
            scene: Arc::new(Pipelines::new(device, layout, format, settings)?),
            cull: Arc::new(CullPipelines::new(device, layout)?),
            lamps: Arc::new(lamp_pipeline(device, layout)?),
        })
    }
}

struct Pipelines {
    /// Opaque, alpha test, foliage and impostors, as for the next two.
    depth: [Owned<vk::Pipeline>; 4],
    shadow: [Owned<vk::Pipeline>; 4],
    solid: [Owned<vk::Pipeline>; 4],
    /// The same, but these also say where water is.
    solid_wet: Option<[Owned<vk::Pipeline>; 4]>,
    /// Finds what rough and smooth water mirrors, and adds it.
    reflections: Option<[Owned<vk::Pipeline>; 3]>,
    glow: Option<GlowPipelines>,
    sky: Owned<vk::Pipeline>,
    blend: [Owned<vk::Pipeline>; 1],
    /// Finds the occlusion, and smooths it.
    occlusion: Option<[Owned<vk::Pipeline>; 2]>,
    single_depth: Option<Owned<vk::Pipeline>>,
    pyramid: Owned<vk::Pipeline>,
    pyramid_from_depth: Owned<vk::Pipeline>,
    output: Owned<vk::Pipeline>,
    /// Blends with the earlier frames, and shows the result.
    temporal: Option<[Owned<vk::Pipeline>; 2]>,
    /// How blended surfaces move.
    motion: [Owned<vk::Pipeline>; 1],
}

struct GlowPipelines {
    /// From the picture, and from the last level.
    down: [Owned<vk::Pipeline>; 2],
    up: Owned<vk::Pipeline>,
}

/// Images of the size of the picture, and the descriptor sets for them.
struct Targets {
    extent: vk::Extent2D,
    /// Linear.
    light: Image,
    /// The average of its samples, if there are several and something needs it.
    average: Option<Image>,
    /// Where water is, and what it mirrors. Of one pixel if nobody asks for that, like the next one.
    water: Multisampled,
    reflections: Image,
    /// The same for one of 2x2 pixels, where the road is rough.
    rough_reflections: Image,
    /// To write the last two.
    reflect: [vk::DescriptorSet; 2],
    /// Blurred pictures of half the size and less.
    glow: Image,
    /// For each level but the last: what it is made from on the way down and up, and itself.
    glow_down: Vec<vk::DescriptorSet>,
    glow_up: Vec<vk::DescriptorSet>,
    normals: Multisampled,
    depth: Image,
    /// One of its samples, if there are several and something needs it, and the set to make it.
    single_depth: Option<(Image, vk::DescriptorSet)>,
    /// How things move, and the last two blended pictures.
    temporal: Option<(Image, [Image; 2])>,
    /// For each of the blended pictures: the other one, and itself to write.
    blend: Vec<vk::DescriptorSet>,
    /// Before and after smoothing. Of one pixel if there is no occlusion.
    occlusion: [Image; 2],
    pyramid: Image,
    _pool: Owned<vk::DescriptorPool>,
    /// What the shaders read, see `target_layout`.
    set: vk::DescriptorSet,
    /// For each level of the pyramid: what it is made from, and the level.
    levels: Vec<vk::DescriptorSet>,
}

/// Normals, and their average over the samples if there are several.
struct Multisampled {
    image: Image,
    resolved: Option<Image>,
}

impl Multisampled {
    fn new(
        device: &Arc<Device>,
        format: vk::Format,
        extent: vk::Extent2D,
        samples: u32,
    ) -> Result<Self> {
        let new = |samples| {
            let desc = ImageDesc {
                format,
                extent,
                samples,
                // Shaders read the light of single samples too.
                usage: vk::ImageUsageFlags::COLOR_ATTACHMENT | vk::ImageUsageFlags::SAMPLED,
                ..Default::default()
            };
            Image::new(device, &desc)
        };
        let single = new(1)?;
        Ok(if samples > 1 {
            Self {
                image: new(samples)?,
                resolved: Some(single),
            }
        } else {
            Self {
                image: single,
                resolved: None,
            }
        })
    }

    /// With one sample per pixel.
    fn single(&self) -> &Image {
        self.resolved.as_ref().unwrap_or(&self.image)
    }

    fn uses(&self) -> [Use<'_>; 2] {
        [Use::Color(&self.image), Use::Color(self.single())]
    }

    fn attachment(&self, clear: Option<Vec4>, resolve: bool) -> vk::RenderingAttachmentInfo<'_> {
        let info = vk::RenderingAttachmentInfo::default()
            .image_view(self.image.view)
            .image_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL)
            .store_op(vk::AttachmentStoreOp::STORE);
        let info = match clear {
            Some(clear) => info
                .load_op(vk::AttachmentLoadOp::CLEAR)
                .clear_value(vk::ClearValue {
                    color: vk::ClearColorValue {
                        float32: clear.to_array(),
                    },
                }),
            None => info.load_op(vk::AttachmentLoadOp::LOAD),
        };
        match &self.resolved {
            Some(resolved) if resolve => info
                .resolve_mode(vk::ResolveModeFlags::AVERAGE)
                .resolve_image_view(resolved.view)
                .resolve_image_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL),
            _ => info,
        }
    }
}

/// For drawing depth. Without a clear value, the content stays.
fn depth_target(view: vk::ImageView, clear: Option<f32>) -> vk::RenderingAttachmentInfo<'static> {
    let load = if clear.is_some() {
        vk::AttachmentLoadOp::CLEAR
    } else {
        vk::AttachmentLoadOp::LOAD
    };
    vk::RenderingAttachmentInfo::default()
        .image_view(view)
        .image_layout(vk::ImageLayout::DEPTH_ATTACHMENT_OPTIMAL)
        .load_op(load)
        .store_op(vk::AttachmentStoreOp::STORE)
        .clear_value(vk::ClearValue {
            depth_stencil: vk::ClearDepthStencilValue {
                depth: clear.unwrap_or_default(),
                stencil: 0,
            },
        })
}

/// For testing depth without a change.
fn tested(view: vk::ImageView) -> vk::RenderingAttachmentInfo<'static> {
    depth_target(view, None)
        .image_layout(vk::ImageLayout::DEPTH_READ_ONLY_OPTIMAL)
        .store_op(vk::AttachmentStoreOp::NONE)
}

impl SceneView {
    pub fn new(
        device: &Arc<Device>,
        storage: &Arc<Storage>,
        layouts: &Arc<Layouts>,
        pipelines: &ViewPipelines,
        extent: vk::Extent2D,
        settings: Settings,
    ) -> Result<Self> {
        // Outside the map everything is in the sun.
        let info = vk::SamplerCreateInfo::default()
            .mag_filter(vk::Filter::LINEAR)
            .min_filter(vk::Filter::LINEAR)
            .address_mode_u(vk::SamplerAddressMode::CLAMP_TO_BORDER)
            .address_mode_v(vk::SamplerAddressMode::CLAMP_TO_BORDER)
            .border_color(vk::BorderColor::FLOAT_OPAQUE_WHITE)
            .compare_enable(true)
            .compare_op(vk::CompareOp::LESS_OR_EQUAL);
        let sampler = unsafe { device.raw.create_sampler(&info, None)? };
        let shadow_sampler = Owned::new(device, sampler, |device, sampler| unsafe {
            device.destroy_sampler(sampler, None);
        });
        let desc = ImageDesc {
            format: DEPTH_FORMAT,
            extent: vk::Extent2D {
                width: settings.shadow_size,
                height: settings.shadow_size,
            },
            layers: MAX_CASCADES as u32,
            usage: vk::ImageUsageFlags::DEPTH_STENCIL_ATTACHMENT | vk::ImageUsageFlags::SAMPLED,
            ..Default::default()
        };
        let shadow = Image::new(device, &desc)?;

        let targets = Targets::new(
            device,
            extent,
            &settings,
            layouts,
            (&shadow, *shadow_sampler),
        )?;
        Ok(Self {
            device: device.clone(),
            culling: Culling::new(device, &pipelines.cull)?,
            lamp_pipeline: pipelines.lamps.clone(),
            lamp_buffers: LampBuffers::new(device)?,
            lamps: Chosen::default(),
            pipelines: pipelines.scene.clone(),
            storage: storage.clone(),
            layouts: layouts.clone(),
            settings,
            shadow,
            shadow_sampler,
            targets,
            pyramid_matrix: None,
            matrix: Mat4::IDENTITY,
            before: None,
            next: None,
            number: 0,
            area: extent,
            shadow_maps: 0,
            kept: None,
            idle: None,
            last_idle: 0,
        })
    }

    pub fn extent(&self) -> vk::Extent2D {
        self.targets.extent
    }

    /// The picture, if there is one sample per pixel.
    pub fn light(&self) -> &Image {
        &self.targets.light
    }

    /// For images of another size from now on. Waits until the GPU is idle.
    pub fn resize(&mut self, extent: vk::Extent2D) -> Result<()> {
        if self.targets.extent != extent {
            self.device.wait_idle()?;
            self.targets = Targets::new(
                &self.device,
                extent,
                &self.settings,
                &self.layouts,
                (&self.shadow, *self.shadow_sampler),
            )?;
            self.pyramid_matrix = None;
            self.before = None;
            self.area = extent;
        }
        Ok(())
    }

    /// Draws smaller pictures from now on, without new images. Only for views that need nothing of earlier frames.
    pub fn set_area(&mut self, area: vk::Extent2D) {
        self.area = area;
    }

    /// What the last frame drew. It must be done.
    pub fn statistics(&self, age: u32) -> Result<Statistics> {
        self.culling.statistics(age, self.shadow_maps)
    }

    /// Sends what is new in this frame to the GPU. Returns where the shaders find it.
    pub fn upload(
        &mut self,
        passes: &mut Passes,
        lens: &Lens,
        lighting: &Lighting,
        wind: &Wind,
        instances: &[Instance],
    ) -> Result<vk::DeviceAddress> {
        let mut objects = Objects::collect(instances, lens.eye, lighting.hide_moving);
        if self.settings.temporal {
            self.number = self.number.wrapping_add(1);
            self.add_last_transforms(&mut objects);
        }
        self.culling.prepare(&objects)?;
        // At night, the sun's maps are free.
        let sun = brightness(lighting.sky.sun) * lighting.light.sun / lighting.sky.boost;
        let is_night = sun < 2e-3;
        let free = (is_night && self.settings.lamp_shadows).then_some(self.settings.shadow_size);
        let lamps = &lighting.lamps.lamps;
        let boost = lighting.sky.boost;
        self.lamps = if lighting.fixed_lamps {
            let fixed: Vec<_> = lamps.iter().copied().filter(|lamp| lamp.fixed).collect();
            Chosen::new(&fixed, boost, lens, free)
        } else {
            Chosen::new(lamps, boost, lens, free)
        };
        self.shadow_maps = match self.lamps.shadows.len() {
            // The moon's are too faint to see beside lamps.
            0 if is_night && !self.lamps.lamps.is_empty() && !self.settings.lamp_shadows => 0,
            0 => cascade_count(self.settings.shadow_reach) as u32,
            lamps => lamps as u32,
        };
        let shadows = self.shadows(lens, lighting.sky.to_sun, &objects);
        let frame = self.frame_data(lens, lighting, wind, &objects, &shadows);
        self.matrix = frame.views[0].matrix;
        self.culling.upload(passes, &frame, &objects);
        self.lamp_buffers
            .upload(&self.device, passes, &self.lamps.lamps);
        if self.settings.temporal {
            let mut transforms = objects.transforms;
            transforms.truncate(transforms.len() / 2);
            self.next = Some(Before {
                matrix: frame.motion_matrices[0],
                wind: frame.wind,
                transforms,
                image: 0,
            });
        }
        Ok(self.culling.constants(0).frame)
    }

    /// The views of all shadow maps. Of the two farthest ones of the sun, one is drawn in each frame, as nobody sees that
    /// the shadows there are a frame old.
    fn shadows(&mut self, lens: &Lens, sun: Vec3, objects: &Objects) -> [View; MAX_CASCADES] {
        /// Only maps with larger texels may be old, in metres.
        const COARSE: f32 = 0.1;
        /// How far the camera may have moved, in metres, and the cosine of how far the sun may.
        const SAME: (f32, f32) = (3.0, 0.99999);
        let Settings {
            shadow_size: size,
            shadow_reach: reach,
            ..
        } = self.settings;
        let mut views = cascades(lens, sun, objects.corners, size, reach);
        self.idle = None;
        if !self.lamps.shadows.is_empty() || self.shadow_maps < MAX_CASCADES as u32 {
            self.kept = None;
            for (view, shadow) in views.iter_mut().zip(&self.lamps.shadows) {
                *view = *shadow;
            }
            return views;
        }
        let count = objects.objects.len();
        let kept = self.kept.as_ref().filter(|kept| {
            kept.objects == count
                && kept.eye.distance(lens.eye) < SAME.0
                && kept.sun.dot(sun) > SAME.1
        });
        let next = if self.last_idle == 2 { 3 } else { 2 };
        if let Some(kept) = kept.filter(|_| views[next].texel > COARSE) {
            views[next] = kept.views[next];
            self.idle = Some(next);
            self.last_idle = next;
        }
        self.kept = Some(KeptShadows {
            views,
            sun,
            eye: lens.eye,
            objects: count,
        });
        if let Some(idle) = self.idle {
            views[idle].perspective = 2;
        }
        views
    }

    /// Puts the transforms of the last frame behind those of this one.
    fn add_last_transforms(&self, objects: &mut Objects) {
        let now = &mut objects.transforms;
        let last = self.before.as_ref().map(|before| &before.transforms);
        // If models came or went, nobody knows which ones belong together.
        let last = last.filter(|last| last.len() == now.len()).cloned();
        let last = last.unwrap_or_else(|| now.clone());
        now.extend(last);
    }

    /// How far the picture is shifted in this frame, in pixels, so that the blended ones have more samples.
    fn shift(&self) -> Vec2 {
        if !self.settings.temporal {
            return Vec2::ZERO;
        }
        // The numbers of J. Halton for the bases 2 and 3.
        let number = |base: u32| {
            let (mut rest, mut part, mut sum) = (self.number % 16 + 1, 1.0, 0.0);
            while rest > 0 {
                part /= base as f32;
                sum += (rest % base) as f32 * part;
                rest /= base;
            }
            sum
        };
        Vec2::new(number(2), number(3)) - 0.5
    }

    /// Draws what was uploaded.
    pub fn draw(&mut self, passes: &mut Passes, lighting: &Lighting) {
        let device = self.device.clone();
        let (raw, commands) = (&device.raw, passes.commands);
        let (culling, layout, targets) = (&self.culling, *self.layouts.pipeline, &self.targets);
        self.bind(commands, lighting.set);
        let wet = self.pipelines.solid_wet.as_ref();
        let wet = wet.filter(|_| lighting.wetness > 0.0);

        if !self.lamps.lamps.is_empty() {
            let constants = [culling.constants(0)];
            let pipeline = **self.lamp_pipeline;
            self.lamp_buffers
                .sort(&device, passes, layout, pipeline, bytes(&constants));
        }

        let pyramid = Use::Compute(&targets.pyramid);
        if self.pyramid_matrix.is_some() {
            passes.keep(pyramid);
        }
        culling.first(passes, layout, pyramid, self.shadow_maps);

        let shadow = &self.shadow;
        let mut extent = shadow.extent;
        if !self.lamps.shadows.is_empty() {
            extent.width = extent.width.min(LAMP_MAP);
            extent.height = extent.height.min(LAMP_MAP);
        }
        let maps = &shadow.parts[..self.shadow_maps as usize];
        let shadow_uses = [Use::DrawBuffers, Use::Depth(shadow)];
        let shadow_uses = if maps.is_empty() {
            &[][..]
        } else {
            &shadow_uses
        };
        if self.idle.is_some() {
            passes.keep(Use::Fragment(shadow));
        }
        passes.run("shadows", shadow_uses, || {
            for (i, view) in maps.iter().enumerate() {
                if self.idle == Some(i) {
                    continue;
                }
                self.begin(commands, &[], depth_target(*view, Some(1.0)), extent);
                let (view, selection) = (1 + i as u32, SHADOWS + i as u32);
                self.draw_buckets(commands, view, selection, 0, &self.pipelines.shadow);
                unsafe { raw.cmd_end_rendering(commands) };
            }
        });

        let [normals, resolved] = targets.normals.uses();
        let uses = [
            Use::DrawBuffers,
            Use::Depth(&targets.depth),
            normals,
            resolved,
        ];
        let mut uses = uses.to_vec();
        uses.extend(
            targets
                .temporal
                .iter()
                .map(|(motion, _)| Use::Color(motion)),
        );
        let depth_pass = |selection, clear: bool| {
            let normals = targets.normals.attachment(clear.then_some(Vec4::W), !clear);
            let depth = depth_target(targets.depth.view, clear.then_some(0.0));
            let motion = targets.temporal.as_ref().map(|(motion, _)| {
                vk::RenderingAttachmentInfo::default()
                    .image_view(motion.view)
                    .image_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL)
                    .load_op(if clear {
                        vk::AttachmentLoadOp::CLEAR
                    } else {
                        vk::AttachmentLoadOp::LOAD
                    })
                    .store_op(vk::AttachmentStoreOp::STORE)
            });
            let colors: Vec<_> = std::iter::once(normals).chain(motion).collect();
            self.begin(commands, &colors, depth, self.area);
            self.draw_buckets(commands, 0, selection, 0, &self.pipelines.depth);
            unsafe { raw.cmd_end_rendering(commands) };
        };
        passes.run("depth", &uses, || depth_pass(FIRST, true));
        self.pyramid(passes);
        // The pyramid's shaders use other push constants.
        culling.second(passes, layout, pyramid);
        passes.run("depth", &uses, || depth_pass(SECOND, false));
        if let Some((motion, _)) = &targets.temporal {
            let uses = [
                Use::DrawBuffers,
                Use::DepthTest(&targets.depth),
                Use::Color(motion),
            ];
            passes.run("depth", &uses, || {
                let motion = vk::RenderingAttachmentInfo::default()
                    .image_view(motion.view)
                    .image_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL)
                    .load_op(vk::AttachmentLoadOp::LOAD)
                    .store_op(vk::AttachmentStoreOp::STORE);
                self.begin(commands, &[motion], tested(targets.depth.view), self.area);
                self.draw_buckets(commands, 0, VISIBLE, BLEND, &self.pipelines.motion);
                unsafe { raw.cmd_end_rendering(commands) };
            });
        }
        self.single_depth(passes, wet.is_some());
        self.occlusion(passes);

        // The shader names the occlusion even where it does not read it.
        let mut uses = vec![
            Use::DrawBuffers,
            Use::Fragment(shadow),
            Use::DepthTest(&targets.depth),
            Use::Color(&targets.light),
            Use::Fragment(&targets.occlusion[1]),
        ];
        uses.extend(targets.average.iter().map(Use::Color));
        if wet.is_some() {
            uses.extend(targets.water.uses());
        }
        passes.run("scene", &uses, || {
            // The sky covers whatever stays empty.
            let light = vk::RenderingAttachmentInfo::default()
                .image_view(targets.light.view)
                .image_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL)
                .load_op(vk::AttachmentLoadOp::DONT_CARE)
                .store_op(vk::AttachmentStoreOp::STORE);
            let depth = tested(targets.depth.view);
            let water = wet.map(|_| targets.water.attachment(Some(Vec4::ZERO), true));
            let colors: Vec<_> = std::iter::once(light).chain(water).collect();
            self.begin(commands, &colors, depth, self.area);
            let solid = wet.unwrap_or(&self.pipelines.solid);
            self.draw_buckets(commands, 0, VISIBLE, 0, solid);
            unsafe { raw.cmd_end_rendering(commands) };

            let mut light = light.load_op(vk::AttachmentLoadOp::LOAD);
            if let Some(average) = &targets.average {
                light = light
                    .resolve_mode(vk::ResolveModeFlags::AVERAGE)
                    .resolve_image_view(average.view)
                    .resolve_image_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL);
            }
            self.begin(commands, &[light], depth, self.area);
            self.push_constants(commands, 0, *self.pipelines.sky);
            unsafe { raw.cmd_draw(commands, 3, 1, 0, 0) };
            self.draw_buckets(commands, 0, VISIBLE, BLEND, &self.pipelines.blend);
            unsafe { raw.cmd_end_rendering(commands) };
        });
        if let Some(pipelines) = &self.pipelines.glow
            && (wet.is_some() || self.settings.glow > 0.0)
        {
            self.halve(passes, pipelines);
            if let Some(pipelines) = self
                .pipelines
                .reflections
                .as_ref()
                .filter(|_| wet.is_some())
            {
                self.reflect(passes, pipelines);
            }
            self.spread(passes, pipelines);
        }
        if self.settings.occlusion_culling {
            self.pyramid_matrix = Some(self.matrix);
        }
        self.blend(passes);
    }

    /// One step of the glow, into a level.
    fn glow_step(
        &self,
        commands: vk::CommandBuffer,
        pipeline: &Owned<vk::Pipeline>,
        set: vk::DescriptorSet,
        level: usize,
    ) {
        let raw = &self.device.raw;
        let (point, layout) = (vk::PipelineBindPoint::COMPUTE, *self.layouts.pipeline);
        let vk::Extent2D { width, height } = self.targets.glow.extent;
        let [x, y] = [width, height].map(|size| (size >> level).max(1).div_ceil(8));
        unsafe {
            raw.cmd_bind_pipeline(commands, point, **pipeline);
            raw.cmd_bind_descriptor_sets(commands, point, layout, 2, &[set], &[]);
            let constants = [self.culling.constants(0)];
            raw.cmd_push_constants(commands, layout, CONSTANT_STAGES, 0, bytes(&constants));
            raw.cmd_dispatch(commands, x, y, 1);
        }
    }

    /// Makes smaller and smaller versions of the picture.
    fn halve(&self, passes: &mut Passes, pipelines: &GlowPipelines) {
        let commands = passes.commands;
        let targets = &self.targets;
        let light = targets.average.as_ref().unwrap_or(&targets.light);
        let uses = [
            Use::ComputeBuffers,
            Use::Compute(light),
            Use::Storage(&targets.glow),
        ];
        for (level, set) in targets.glow_down.iter().enumerate() {
            let pipeline = &pipelines.down[level.min(1)];
            passes.run("glow", &uses, || {
                self.glow_step(commands, pipeline, *set, level)
            });
        }
    }

    /// Mixes them, from the smallest to the largest.
    fn spread(&self, passes: &mut Passes, pipelines: &GlowPipelines) {
        let commands = passes.commands;
        let targets = &self.targets;
        let uses = [Use::ComputeBuffers, Use::Storage(&targets.glow)];
        for (level, set) in targets.glow_up.iter().enumerate().rev() {
            passes.run("glow", &uses, || {
                self.glow_step(commands, &pipelines.up, *set, level)
            });
        }
    }

    /// Adds what the water on the road mirrors.
    fn reflect(&self, passes: &mut Passes, pipelines: &[Owned<vk::Pipeline>; 3]) {
        let (raw, commands) = (&self.device.raw, passes.commands);
        let targets = &self.targets;
        let light = targets.average.as_ref().unwrap_or(&targets.light);
        for (pipeline, set, image) in [
            (
                &pipelines[0],
                targets.reflect[0],
                &targets.rough_reflections,
            ),
            (&pipelines[1], targets.reflect[1], &targets.reflections),
        ] {
            let uses = [
                Use::ComputeBuffers,
                Use::Compute(targets.flat_depth()),
                Use::Compute(targets.water.single()),
                Use::Compute(light),
                Use::Compute(&targets.glow),
                Use::Storage(image),
            ];
            let vk::Extent2D { width, height } = image.extent;
            passes.run("water", &uses, || unsafe {
                let point = vk::PipelineBindPoint::COMPUTE;
                raw.cmd_bind_pipeline(commands, point, **pipeline);
                let constants = [self.culling.constants(0)];
                let (layout, stages) = (*self.layouts.pipeline, CONSTANT_STAGES);
                raw.cmd_bind_descriptor_sets(commands, point, layout, 2, &[set], &[]);
                raw.cmd_push_constants(commands, layout, stages, 0, bytes(&constants));
                raw.cmd_dispatch(commands, width.div_ceil(8), height.div_ceil(8), 1);
            });
        }
        let uses = [
            Use::DrawBuffers,
            Use::Fragment(targets.water.single()),
            Use::Fragment(&targets.reflections),
            Use::Fragment(&targets.rough_reflections),
            Use::Color(&targets.light),
        ];
        passes.run("water", &uses, || {
            let light = [vk::RenderingAttachmentInfo::default()
                .image_view(targets.light.view)
                .image_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL)
                .load_op(vk::AttachmentLoadOp::LOAD)
                .store_op(vk::AttachmentStoreOp::STORE)];
            self.begin(
                commands,
                &light,
                vk::RenderingAttachmentInfo::default(),
                targets.extent,
            );
            self.push_constants(commands, 0, *pipelines[2]);
            unsafe {
                raw.cmd_draw(commands, 3, 1, 0, 0);
                raw.cmd_end_rendering(commands);
            }
        });
    }

    /// Blends the picture with the last one, into the image that is not that.
    fn blend(&mut self, passes: &mut Passes) {
        let Some((pipelines, (motion, blended))) = self
            .pipelines
            .temporal
            .as_ref()
            .zip(self.targets.temporal.as_ref())
        else {
            return;
        };
        let commands = passes.commands;
        let last = self.before.as_ref().map(|before| before.image);
        let image = last.map_or(0, |last| 1 - last);
        let old = Use::Compute(&blended[1 - image]);
        if last.is_some() {
            passes.keep(Use::Fragment(&blended[1 - image]));
        }
        let uses = [
            Use::ComputeBuffers,
            Use::Compute(&self.targets.light),
            Use::Compute(motion),
            old,
            Use::Compute(&self.targets.glow),
            Use::Storage(&blended[image]),
        ];
        let vk::Extent2D { width, height } = self.targets.extent;
        passes.run("temporal", &uses, || unsafe {
            let raw = &self.device.raw;
            let point = vk::PipelineBindPoint::COMPUTE;
            raw.cmd_bind_pipeline(commands, point, *pipelines[0]);
            self.bind_blend(commands, point, image);
            let constants = [self.culling.constants(0)];
            let (layout, stages) = (*self.layouts.pipeline, CONSTANT_STAGES);
            raw.cmd_push_constants(commands, layout, stages, 0, bytes(&constants));
            raw.cmd_dispatch(commands, width.div_ceil(8), height.div_ceil(8), 1);
        });
        if let Some(next) = &mut self.next {
            next.image = image;
        }
        self.before = self.next.take();
    }

    fn bind_blend(&self, commands: vk::CommandBuffer, point: vk::PipelineBindPoint, image: usize) {
        let sets = [self.targets.blend[image]];
        let layout = *self.layouts.pipeline;
        unsafe {
            let raw = &self.device.raw;
            raw.cmd_bind_descriptor_sets(commands, point, layout, 2, &sets, &[]);
        }
    }

    /// Copies the picture to one of the same size and format, if there is one sample per pixel.
    pub fn copy_light(&self, passes: &mut Passes, to: &Image) {
        let light = &self.targets.light;
        passes.barrier(&[Use::CopyFrom(light), Use::CopyTo(to)]);
        let layers = vk::ImageSubresourceLayers {
            aspect_mask: vk::ImageAspectFlags::COLOR,
            layer_count: 1,
            ..Default::default()
        };
        let region = vk::ImageCopy::default()
            .src_subresource(layers)
            .dst_subresource(layers)
            .extent(self.area.into());
        unsafe {
            self.device.raw.cmd_copy_image(
                passes.commands,
                light.raw,
                vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
                to.raw,
                vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                &[region],
            );
        }
    }

    /// Copies one sample of the depth image, for occlusion and reflections on water.
    fn single_depth(&self, passes: &mut Passes, wet: bool) {
        let (targets, commands) = (&self.targets, passes.commands);
        let copy = targets
            .single_depth
            .as_ref()
            .zip(self.pipelines.single_depth.as_ref());
        let Some(((image, set), pipeline)) = copy else {
            return;
        };
        if !wet && self.pipelines.occlusion.is_none() {
            return;
        }
        let uses = [Use::Compute(&targets.depth), Use::Storage(image)];
        let vk::Extent2D { width, height } = targets.extent;
        passes.run("occlusion", &uses, || unsafe {
            let raw = &self.device.raw;
            let (point, layout) = (vk::PipelineBindPoint::COMPUTE, *self.layouts.pipeline);
            raw.cmd_bind_pipeline(commands, point, **pipeline);
            raw.cmd_bind_descriptor_sets(commands, point, layout, 2, &[*set], &[]);
            raw.cmd_dispatch(commands, width.div_ceil(8), height.div_ceil(8), 1);
        });
    }

    /// Finds how much of its surroundings each point sees, from the depth image.
    fn occlusion(&self, passes: &mut Passes) {
        let Some(pipelines) = &self.pipelines.occlusion else {
            return;
        };
        let commands = passes.commands;
        let targets = &self.targets;
        let [rough, smooth] = &targets.occlusion;
        let depth = Use::Compute(targets.flat_depth());
        let normals = Use::Compute(targets.normals.single());
        let vk::Extent2D { width, height } = targets.extent;
        for (pipeline, uses) in [
            (&pipelines[0], [depth, normals, Use::Storage(rough)]),
            (
                &pipelines[1],
                [depth, Use::Compute(rough), Use::Storage(smooth)],
            ),
        ] {
            passes.run("occlusion", &uses, || unsafe {
                let raw = &self.device.raw;
                raw.cmd_bind_pipeline(commands, vk::PipelineBindPoint::COMPUTE, **pipeline);
                let constants = [self.culling.constants(0)];
                let (layout, stages) = (*self.layouts.pipeline, CONSTANT_STAGES);
                raw.cmd_push_constants(commands, layout, stages, 0, bytes(&constants));
                raw.cmd_dispatch(commands, width.div_ceil(8), height.div_ceil(8), 1);
            });
        }
    }

    fn frame_data(
        &self,
        lens: &Lens,
        lighting: &Lighting,
        wind: &Wind,
        objects: &Objects,
        shadows: &[View; MAX_CASCADES],
    ) -> FrameData {
        let Lighting { light, sky, .. } = *lighting;
        let extent = self.area;
        let half = lens.half();
        let sun = sky.to_sun;
        // In clip space, where the picture is 2 wide.
        let shift = self.shift() * 2.0 / Vec2::new(extent.width as f32, extent.height as f32);
        let motion_matrix = lens.matrix();
        let before = self.before.as_ref();
        let wind = wind.velocity.with_y(0.0).extend(wind.time);
        let mut views = [View::default(); 1 + MAX_CASCADES];
        views[0] = View {
            matrix: Mat4::from_translation(shift.extend(0.0)) * motion_matrix,
            scale: extent.height as f32 / (2.0 * half.y),
            perspective: 1,
            ..Default::default()
        };
        views[1..].copy_from_slice(shadows);
        let shadowed_lamps = self.lamps.shadows.len() as u32;
        let mut lenses = [0.0; 8];
        for (to, from) in lenses.iter_mut().zip(lighting.lamps.lenses) {
            *to = from * sky.boost;
        }
        lenses[lighting.lamps.lenses.len()] = sky.boost;
        let mut buffers = self.culling.addresses();
        buffers.lamps = self.lamp_buffers.lamps.address;
        buffers.lamp_cells = self.lamp_buffers.cells.address;
        let models = self.storage.buffers();
        buffers.meshes = models.meshes.address;
        buffers.materials = models.materials.address;
        buffers.leaves = models.leaves.address;
        buffers.seeds = models.seeds.address;
        buffers.columns = lighting.volume.columns;
        FrameData {
            views,
            pyramid_matrix: self.pyramid_matrix.unwrap_or_default(),
            motion_matrices: [
                motion_matrix,
                before.map_or(motion_matrix, |before| before.matrix),
            ],
            eye: lens.eye.extend(1.0),
            sun_direction: sun.extend(f32::from(u8::from(lighting.sun_disc))),
            forward: lens.middle().extend(0.0),
            right: (lens.right * half.x).extend(0.0),
            up: (lens.up * half.y).extend(0.0),
            sun: (sky.sun * light.sun).extend(sky.cabin()),
            above: sky.above.map(|part| part.extend(0.0)),
            land: sky.land().map(|part| part.extend(0.0)),
            ground: sky.ground.extend(0.0),
            haze: match light.sky {
                Sky::Real { haze, .. } => haze_loss(haze).extend(1e-3 / HAZE_HEIGHT),
                Sky::Even(_) => Vec4::ZERO,
            },
            wind,
            wind_before: before.map_or(wind, |before| before.wind),
            transforms_before: [(objects.transforms.len() / 2) as u32, 0, 0, 0],
            volume_corner: lighting.volume.corner,
            volume_cells: lighting.volume.cells,
            live: lighting.live,
            to_car: lighting.to_car,
            mirrors: std::array::from_fn(|i| lighting.mirrors.get(i).copied().unwrap_or_default()),
            mirror_count: lighting.mirrors.len() as u32,
            wetness: lighting.wetness,
            glow: self.settings.glow,
            lamp_count: self.lamps.lamps.len() as u32,
            // Cubes are so coarse that they would turn stars into large spots.
            clouds: sky.clouds,
            stars: if lighting.sun_disc { sky.stars } else { 0.0 },
            blockers: objects.blockers,
            buffers,
            first_block: objects.first_block,
            size: [extent.width, extent.height],
            has_pyramid: self.pyramid_matrix.is_some().into(),
            cascades: if shadowed_lamps > 0 {
                0
            } else {
                self.shadow_maps
            },
            shadowed_lamps,
            lenses,
            plant_size: self.settings.plant_size,
            unused_too: [0; 2],
            lod_error: self.settings.lod_error,
            leaf_size: self.settings.leaf_size,
            grass_reach: self.settings.grass_reach,
            temporal: self.settings.temporal.into(),
            has_history: before.is_some().into(),
            turn: (self.number % 1024) as f32 * 0.618_034 % 1.0,
            exposure: sky.exposure(measured(&lighting.lamps.lamps, lens.eye))
                * 2_f32.powf(light.exposure),
            near: lens.near,
            has_occlusion: self.pipelines.occlusion.is_some().into(),
            probes: *lighting.probes,
        }
    }

    /// Binds what stays the same for the whole frame.
    fn bind(&self, commands: vk::CommandBuffer, light: vk::DescriptorSet) {
        let raw = &self.device.raw;
        let sets = [self.storage.set, self.targets.set];
        let models = self.storage.buffers();
        unsafe {
            for point in [
                vk::PipelineBindPoint::GRAPHICS,
                vk::PipelineBindPoint::COMPUTE,
            ] {
                let layout = *self.layouts.pipeline;
                raw.cmd_bind_descriptor_sets(commands, point, layout, 0, &sets, &[]);
                raw.cmd_bind_descriptor_sets(commands, point, layout, 3, &[light], &[]);
            }
            raw.cmd_bind_vertex_buffers(commands, 0, &[models.vertices.raw], &[0]);
            let indices = models.indices.raw;
            raw.cmd_bind_index_buffer(commands, indices, 0, vk::IndexType::UINT32);
        }
    }

    /// Starts a pass over whole images.
    fn begin(
        &self,
        commands: vk::CommandBuffer,
        colors: &[vk::RenderingAttachmentInfo],
        depth: vk::RenderingAttachmentInfo,
        extent: vk::Extent2D,
    ) {
        let raw = &self.device.raw;
        let area = vk::Rect2D {
            extent,
            ..Default::default()
        };
        let info = vk::RenderingInfo::default()
            .render_area(area)
            .layer_count(1)
            .color_attachments(colors)
            .depth_attachment(&depth);
        let viewport = vk::Viewport {
            width: extent.width as f32,
            height: extent.height as f32,
            max_depth: 1.0,
            ..Default::default()
        };
        unsafe {
            raw.cmd_begin_rendering(commands, &info);
            raw.cmd_set_viewport(commands, 0, &[viewport]);
            raw.cmd_set_scissor(commands, 0, &[area]);
        }
    }

    /// Draws buckets of a selection, from `first` on, with one pipeline for each.
    fn draw_buckets(
        &self,
        commands: vk::CommandBuffer,
        view: u32,
        selection: u32,
        first: usize,
        pipelines: &[Owned<vk::Pipeline>],
    ) {
        for (bucket, pipeline) in (first..).zip(pipelines) {
            self.push_constants(commands, view, **pipeline);
            self.culling.draw(commands, selection, bucket);
        }
    }

    /// Also binds the pipeline. Once for all would be enough for the constants, but lavapipe loses
    /// them for the fragment shader if the pipeline before has none.
    fn push_constants(&self, commands: vk::CommandBuffer, view: u32, pipeline: vk::Pipeline) {
        let raw = &self.device.raw;
        let constants = [self.culling.constants(view)];
        let (layout, stages) = (*self.layouts.pipeline, CONSTANT_STAGES);
        unsafe {
            raw.cmd_bind_pipeline(commands, vk::PipelineBindPoint::GRAPHICS, pipeline);
            raw.cmd_push_constants(commands, layout, stages, 0, bytes(&constants));
        }
    }

    /// Makes the pyramid from the depth image.
    fn pyramid(&self, passes: &mut Passes) {
        let (raw, commands) = (&self.device.raw, passes.commands);
        let targets = &self.targets;
        let point = vk::PipelineBindPoint::COMPUTE;
        let layout = *self.layouts.pipeline;
        let mut source = targets.extent;
        let mut size = targets.pyramid.extent;
        for (i, set) in targets.levels.iter().enumerate() {
            let pipeline = if i == 0 {
                *self.pipelines.pyramid_from_depth
            } else {
                *self.pipelines.pyramid
            };
            let uses = [Use::Compute(&targets.depth), Use::Storage(&targets.pyramid)];
            passes.run("pyramid", &uses, || unsafe {
                raw.cmd_bind_pipeline(commands, point, pipeline);
                raw.cmd_bind_descriptor_sets(commands, point, layout, 2, &[*set], &[]);
                let constants = [source.width, source.height];
                let stages = CONSTANT_STAGES;
                raw.cmd_push_constants(commands, layout, stages, 0, bytes(&constants));
                raw.cmd_dispatch(commands, size.width.div_ceil(8), size.height.div_ceil(8), 1);
            });
            source = size;
            size.width = (size.width / 2).max(1);
            size.height = (size.height / 2).max(1);
        }
    }

    /// Turns the light into the picture that people see. It ends in the `GENERAL` layout.
    pub fn output(&self, passes: &mut Passes, image: &Image, shared: bool) {
        let commands = passes.commands;
        if self.settings.output == Output::Scene
            && let Some(before) = &self.before
            && let Some((_, blended)) = &self.targets.temporal
        {
            let uses = [Use::Fragment(&blended[before.image])];
            passes.run("output", &uses, || {
                // The set of the other picture reads this one.
                self.bind_blend(commands, vk::PipelineBindPoint::GRAPHICS, 1 - before.image);
                self.draw_output(commands, image);
                image.end_rendering(commands, shared);
            });
            return;
        }
        let uses = [
            Use::DrawBuffers,
            Use::Fragment(&self.targets.light),
            Use::Fragment(&self.targets.glow),
            Use::Fragment(self.targets.normals.single()),
        ];
        passes.run("output", &uses, || {
            self.draw_output(commands, image);
            image.end_rendering(commands, shared);
        });
    }

    fn draw_output(&self, commands: vk::CommandBuffer, image: &Image) {
        let raw = &self.device.raw;
        image.begin_rendering(commands);
        // The pipeline does not write alpha, so it stays at 1.
        let colors = [vk::RenderingAttachmentInfo::default()
            .image_view(image.view)
            .image_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL)
            .load_op(vk::AttachmentLoadOp::CLEAR)
            .store_op(vk::AttachmentStoreOp::STORE)
            .clear_value(vk::ClearValue {
                color: vk::ClearColorValue {
                    float32: [0.0, 0.0, 0.0, 1.0],
                },
            })];
        let area = vk::Rect2D {
            extent: image.extent,
            ..Default::default()
        };
        let info = vk::RenderingInfo::default()
            .render_area(area)
            .layer_count(1)
            .color_attachments(&colors);
        unsafe {
            raw.cmd_begin_rendering(commands, &info);
            // Viewport and scissor are still those of the scene, which has the same size.
            let pipeline = match &self.pipelines.temporal {
                Some([_, output]) if self.settings.output == Output::Scene => output,
                _ => &self.pipelines.output,
            };
            self.push_constants(commands, 0, **pipeline);
            raw.cmd_draw(commands, 3, 1, 0, 0);
            raw.cmd_end_rendering(commands);
        }
    }
}

impl Targets {
    /// The depth image with one sample per pixel. If there are several, `SceneView::single_depth` makes it.
    fn flat_depth(&self) -> &Image {
        let single = self.single_depth.as_ref().map(|(image, _)| image);
        single.unwrap_or(&self.depth)
    }

    fn new(
        device: &Arc<Device>,
        extent: vk::Extent2D,
        settings: &Settings,
        layouts: &Layouts,
        (shadow, shadow_sampler): (&Image, vk::Sampler),
    ) -> Result<Self> {
        let samples = settings.samples;
        let desc = ImageDesc {
            format: COLOR_FORMAT,
            extent,
            samples,
            usage: vk::ImageUsageFlags::COLOR_ATTACHMENT
                | vk::ImageUsageFlags::SAMPLED
                | if samples == 1 {
                    vk::ImageUsageFlags::TRANSFER_SRC
                } else {
                    vk::ImageUsageFlags::empty()
                },
            ..Default::default()
        };
        let light = Image::new(device, &desc)?;
        // What nobody asks for has one pixel, as shaders name it all the same.
        let only_if = |used: bool| if used { extent } else { ONE_PIXEL };
        let has_glow = settings.glow > 0.0 || settings.screen_reflections;
        let average = (samples > 1 && has_glow)
            .then(|| Image::new(device, &ImageDesc { samples: 1, ..desc }));
        let average = average.transpose()?;
        let water_extent = only_if(settings.screen_reflections);
        let water = Multisampled::new(device, WATER_FORMAT, water_extent, samples)?;
        let half = vk::Extent2D {
            width: (only_if(has_glow).width / 2).max(1),
            height: (only_if(has_glow).height / 2).max(1),
        };
        let desc = ImageDesc {
            format: COLOR_FORMAT,
            extent: half,
            levels: GLOW_LEVELS.min(half.width.min(half.height).ilog2() + 1),
            usage: vk::ImageUsageFlags::STORAGE | vk::ImageUsageFlags::SAMPLED,
            ..Default::default()
        };
        let glow = Image::new(device, &desc)?;
        let desc = ImageDesc {
            extent: water_extent,
            levels: 1,
            ..desc
        };
        let reflections = Image::new(device, &desc)?;
        let desc = ImageDesc {
            extent: vk::Extent2D {
                width: water_extent.width.div_ceil(2),
                height: water_extent.height.div_ceil(2),
            },
            ..desc
        };
        let rough_reflections = Image::new(device, &desc)?;
        let normals = Multisampled::new(device, NORMAL_FORMAT, extent, samples)?;
        let desc = ImageDesc {
            format: DEPTH_FORMAT,
            extent,
            samples,
            usage: vk::ImageUsageFlags::DEPTH_STENCIL_ATTACHMENT | vk::ImageUsageFlags::SAMPLED,
            ..Default::default()
        };
        let depth = Image::new(device, &desc)?;
        let needs_depth = settings.occlusion != Occlusion::Off || settings.screen_reflections;
        let single_desc = ImageDesc {
            format: PYRAMID_FORMAT,
            samples: 1,
            usage: vk::ImageUsageFlags::STORAGE | vk::ImageUsageFlags::SAMPLED,
            ..desc
        };
        let single_depth = (samples > 1 && needs_depth).then(|| Image::new(device, &single_desc));
        let single_depth = single_depth.transpose()?;
        let temporal = if settings.temporal {
            let motion = ImageDesc {
                format: MOTION_FORMAT,
                usage: vk::ImageUsageFlags::COLOR_ATTACHMENT | vk::ImageUsageFlags::SAMPLED,
                ..desc
            };
            let blended = ImageDesc {
                format: COLOR_FORMAT,
                samples: 1,
                usage: vk::ImageUsageFlags::STORAGE | vk::ImageUsageFlags::SAMPLED,
                ..desc
            };
            let new = |desc| Image::new(device, desc);
            Some((new(&motion)?, [new(&blended)?, new(&blended)?]))
        } else {
            None
        };
        let desc = ImageDesc {
            format: OCCLUSION_FORMAT,
            extent: only_if(settings.occlusion != Occlusion::Off),
            usage: vk::ImageUsageFlags::STORAGE | vk::ImageUsageFlags::SAMPLED,
            ..Default::default()
        };
        let occlusion = [Image::new(device, &desc)?, Image::new(device, &desc)?];
        // Powers of two, so that a texel always covers exactly 2x2 texels of the level below.
        let half = |size: u32| size.div_ceil(2).next_power_of_two();
        let size = vk::Extent2D {
            width: half(extent.width),
            height: half(extent.height),
        };
        let desc = ImageDesc {
            format: PYRAMID_FORMAT,
            extent: size,
            levels: size.width.max(size.height).ilog2() + 1,
            usage: vk::ImageUsageFlags::STORAGE | vk::ImageUsageFlags::SAMPLED,
            ..Default::default()
        };
        let pyramid = Image::new(device, &desc)?;
        let views = |image: &Image| {
            if image.parts.is_empty() {
                vec![image.view]
            } else {
                image.parts.clone()
            }
        };
        let (level_views, glow_views) = (views(&pyramid), views(&glow));

        let pool_size = |ty, descriptor_count| vk::DescriptorPoolSize {
            ty,
            descriptor_count,
        };
        let count = MAX_PYRAMID_LEVELS as u32 + 2 * GLOW_LEVELS;
        let sizes = [
            pool_size(vk::DescriptorType::COMBINED_IMAGE_SAMPLER, 1),
            pool_size(vk::DescriptorType::SAMPLED_IMAGE, 13 + 5 + count),
            pool_size(vk::DescriptorType::STORAGE_IMAGE, 2 + 5 + count),
        ];
        let info = vk::DescriptorPoolCreateInfo::default()
            .max_sets(1 + 5 + count)
            .pool_sizes(&sizes);
        let target = *layouts.target;
        let blended = if settings.temporal { 2 } else { 0 };
        let glow_steps = 2 * glow_views.len() - 1;
        let mut layouts = vec![*layouts.step; 4 + level_views.len() + blended + glow_steps];
        layouts[0] = target;
        let (pool, sets) = descriptor_sets(device, &info, &layouts)?;
        let (single_set, reflect) = (sets[1], [sets[2], sets[3]]);
        let (blend, levels) = sets[4..].split_at(blended);
        let (glow_sets, levels) = levels.split_at(glow_steps);
        let (glow_down, glow_up) = glow_sets.split_at(glow_views.len());
        let (set, blend, levels) = (sets[0], blend.to_vec(), levels.to_vec());

        let write = |set, binding, kind, view, layout| {
            let images = [vk::DescriptorImageInfo::default()
                .sampler(shadow_sampler)
                .image_view(view)
                .image_layout(layout)];
            let write = vk::WriteDescriptorSet::default()
                .dst_set(set)
                .dst_binding(binding)
                .descriptor_type(kind)
                .image_info(&images);
            unsafe { device.raw.update_descriptor_sets(&[write], &[]) };
        };
        let read = vk::ImageLayout::READ_ONLY_OPTIMAL;
        let read_depth = vk::ImageLayout::DEPTH_READ_ONLY_OPTIMAL;
        let general = vk::ImageLayout::GENERAL;
        let combined = vk::DescriptorType::COMBINED_IMAGE_SAMPLER;
        let texture = vk::DescriptorType::SAMPLED_IMAGE;
        write(set, 0, combined, shadow.view, read_depth);
        write(set, 1, texture, pyramid.view, read);
        let storage = vk::DescriptorType::STORAGE_IMAGE;
        write(set, 2, texture, light.view, read);
        write(set, 3, texture, normals.single().view, read);
        write(set, 4, texture, occlusion[1].view, read);
        write(set, 5, storage, occlusion[0].view, general);
        write(set, 6, texture, occlusion[0].view, read);
        match &single_depth {
            Some(single) => {
                write(set, 7, texture, single.view, read);
                write(single_set, 0, texture, depth.view, read_depth);
                write(single_set, 1, storage, single.view, general);
            }
            None => write(set, 7, texture, depth.view, read_depth),
        }
        write(set, 8, storage, occlusion[1].view, general);
        write(set, 9, texture, shadow.view, read_depth);
        let single = average.as_ref().unwrap_or(&light);
        write(set, 11, texture, water.single().view, read);
        write(set, 12, texture, single.view, read);
        write(set, 13, texture, rough_reflections.view, read);
        write(reflect[0], 1, storage, rough_reflections.view, general);
        write(reflect[1], 1, storage, reflections.view, general);
        write(set, 14, texture, reflections.view, read);
        write(set, 15, texture, glow.view, read);
        for (i, set) in glow_down.iter().enumerate() {
            let (view, layout) = match i {
                0 => (single.view, read),
                _ => (glow_views[i - 1], general),
            };
            write(*set, 0, texture, view, layout);
            write(*set, 1, storage, glow_views[i], general);
        }
        for (i, set) in glow_up.iter().enumerate() {
            write(*set, 0, texture, glow_views[i + 1], general);
            write(*set, 1, storage, glow_views[i], general);
        }
        if let Some((motion, blended)) = &temporal {
            write(set, 10, texture, motion.view, read);
            for (i, set) in blend.iter().enumerate() {
                write(*set, 0, texture, blended[1 - i].view, read);
                write(*set, 1, storage, blended[i].view, general);
            }
        }
        for (i, set) in levels.iter().enumerate() {
            let (view, layout) = match i {
                0 => (depth.view, read_depth),
                _ => (level_views[i - 1], general),
            };
            write(*set, 0, texture, view, layout);
            write(*set, 1, storage, level_views[i], general);
        }
        Ok(Self {
            extent,
            light,
            average,
            water,
            reflections,
            rough_reflections,
            reflect,
            glow,
            glow_down: glow_down.to_vec(),
            glow_up: glow_up.to_vec(),
            normals,
            depth,
            single_depth: single_depth.map(|image| (image, single_set)),
            temporal,
            blend,
            occlusion,
            pyramid,
            _pool: pool,
            set,
            levels,
        })
    }
}

impl Pipelines {
    fn new(
        device: &Arc<Device>,
        layout: vk::PipelineLayout,
        format: vk::Format,
        settings: &Settings,
    ) -> Result<Self> {
        let bindings = [vk::VertexInputBindingDescription {
            binding: 0,
            stride: size_of::<Vertex>() as u32,
            input_rate: vk::VertexInputRate::VERTEX,
        }];
        let attribute = |location, format, offset: usize| vk::VertexInputAttributeDescription {
            location,
            binding: 0,
            format,
            offset: offset as u32,
        };
        let (vec2, vec3) = (vk::Format::R32G32_SFLOAT, vk::Format::R32G32B32_SFLOAT);
        let sway = vk::Format::R8G8B8A8_UNORM;
        let attributes = [
            attribute(0, vec3, std::mem::offset_of!(Vertex, position)),
            attribute(1, vec3, std::mem::offset_of!(Vertex, normal)),
            attribute(2, vec2, std::mem::offset_of!(Vertex, uv)),
            attribute(3, vec3, std::mem::offset_of!(Vertex, tangent)),
            attribute(4, sway, std::mem::offset_of!(Vertex, sway)),
        ];
        let multisampled = settings.samples > 1;

        // Reversed: 1 is near, 0 is infinitely far.
        let depth_state = Depth {
            format: DEPTH_FORMAT,
            compare: vk::CompareOp::GREATER,
            write: true,
            bias: (0.0, 0.0),
        };
        let depth = PipelineDesc {
            layout,
            vertex: spirv!("scene.vert"),
            fragment: Some(if settings.temporal {
                spirv!("depth_motion.frag")
            } else {
                spirv!("depth.frag")
            }),
            bindings: &bindings,
            attributes: &attributes,
            cull_back: true,
            color: Some(NORMAL_FORMAT),
            more_color: settings.temporal.then_some(MOTION_FORMAT),
            depth: Some(depth_state),
            samples: settings.samples,
            ..Default::default()
        };
        let depth_alpha_test = PipelineDesc {
            constants: [true, multisampled, false, false],
            alpha_to_coverage: multisampled,
            ..depth
        };

        let test = |compare| {
            Some(Depth {
                compare,
                write: false,
                ..depth_state
            })
        };
        let opaque = PipelineDesc {
            fragment: Some(spirv!("scene.frag")),
            constants: [false, multisampled, true, false],
            color: Some(COLOR_FORMAT),
            more_color: None,
            depth: test(vk::CompareOp::GREATER_OR_EQUAL),
            ..depth
        };
        let alpha_test = PipelineDesc {
            constants: [true, multisampled, true, false],
            // Where the pre-pass left a hole, the depth is that of something else.
            depth: test(vk::CompareOp::EQUAL),
            ..opaque
        };
        // Behind everything: a triangle at depth 0.
        let sky = PipelineDesc {
            layout,
            vertex: spirv!("output.vert"),
            fragment: Some(spirv!("sky.frag")),
            color: Some(COLOR_FORMAT),
            depth: test(vk::CompareOp::EQUAL),
            samples: settings.samples,
            ..Default::default()
        };
        let blend = PipelineDesc {
            constants: [false, multisampled, false, false],
            alpha_blend: true,
            ..opaque
        };

        let shadow = PipelineDesc {
            fragment: None,
            // Thin parts are not closed, so both sides count.
            cull_back: false,
            color: None,
            more_color: None,
            depth: Some(Depth {
                format: DEPTH_FORMAT,
                compare: vk::CompareOp::LESS,
                write: true,
                bias: (1.0, 1.5),
            }),
            samples: 1,
            ..depth
        };
        let shadow_alpha_test = PipelineDesc {
            fragment: Some(spirv!("shadow.frag")),
            ..shadow
        };

        let output = PipelineDesc {
            layout,
            vertex: spirv!("output.vert"),
            fragment: Some(if multisampled {
                spirv!("output_ms.frag")
            } else {
                spirv!("output.frag")
            }),
            constants: [settings.output == Output::Normals, false, false, false],
            color: Some(format),
            ..Default::default()
        };
        let motion = PipelineDesc {
            fragment: Some(spirv!("motion.frag")),
            color: Some(MOTION_FORMAT),
            alpha_blend: false,
            ..blend
        };
        let output_temporal = PipelineDesc {
            fragment: Some(spirv!("output_temporal.frag")),
            ..output
        };
        let from_depth: &[u8] = if multisampled {
            spirv!("pyramid_ms.comp")
        } else {
            spirv!("pyramid.comp")
        };
        // Its vertex shader makes the vertices, and both sides are seen.
        let foliage = |desc| PipelineDesc {
            vertex: spirv!("foliage.vert"),
            bindings: &[],
            attributes: &[],
            cull_back: false,
            ..desc
        };
        let (depth_foliage, shadow_foliage) = (foliage(depth), foliage(shadow));
        // Pictures of whole plants, which have holes.
        let impostor = |fragment, desc| PipelineDesc {
            vertex: spirv!("impostor.vert"),
            fragment: Some(fragment),
            bindings: &[],
            attributes: &[],
            cull_back: false,
            ..desc
        };
        let depth_impostor = impostor(
            if settings.temporal {
                spirv!("depth_motion_impostor.frag")
            } else {
                spirv!("depth_impostor.frag")
            },
            depth_alpha_test,
        );
        let shadow_impostor = impostor(spirv!("shadow_impostor.frag"), shadow_alpha_test);
        let wet = |desc| PipelineDesc {
            fragment: Some(spirv!("scene_water.frag")),
            more_color: Some(WATER_FORMAT),
            ..desc
        };
        let foliage = PipelineDesc {
            constants: [false, multisampled, true, true],
            ..foliage(opaque)
        };
        let (opaque_wet, alpha_test_wet, foliage_wet) =
            (wet(opaque), wet(alpha_test), wet(foliage));
        let plant = PipelineDesc {
            constants: [true, multisampled, true, true],
            ..alpha_test
        };
        let impostors = impostor(spirv!("scene_impostor.frag"), plant);
        let impostors_wet = impostor(spirv!("scene_water_impostor.frag"), wet(plant));
        let add_reflections = PipelineDesc {
            layout,
            vertex: spirv!("output.vert"),
            fragment: Some(spirv!("add_reflections.frag")),
            color: Some(COLOR_FORMAT),
            alpha_blend: true,
            samples: settings.samples,
            ..Default::default()
        };
        let pipeline = |desc| pipeline(device, desc);
        let compute = |code: &[u8]| compute_pipeline(device, layout, code, [false; 3]);
        Ok(Self {
            depth: [
                pipeline(&depth)?,
                pipeline(&depth_alpha_test)?,
                pipeline(&depth_foliage)?,
                pipeline(&depth_impostor)?,
            ],
            shadow: [
                pipeline(&shadow)?,
                pipeline(&shadow_alpha_test)?,
                pipeline(&shadow_foliage)?,
                pipeline(&shadow_impostor)?,
            ],
            solid: [
                pipeline(&opaque)?,
                pipeline(&alpha_test)?,
                pipeline(&foliage)?,
                pipeline(&impostors)?,
            ],
            solid_wet: if settings.screen_reflections {
                Some([
                    pipeline(&opaque_wet)?,
                    pipeline(&alpha_test_wet)?,
                    pipeline(&foliage_wet)?,
                    pipeline(&impostors_wet)?,
                ])
            } else {
                None
            },
            reflections: if settings.screen_reflections {
                let find = |rough| {
                    let code = spirv!("reflections.comp");
                    compute_pipeline(device, layout, code, [rough, false, false])
                };
                Some([find(true)?, find(false)?, pipeline(&add_reflections)?])
            } else {
                None
            },
            glow: if settings.screen_reflections || settings.glow > 0.0 {
                let down = |first| {
                    let code = spirv!("glow_down.comp");
                    compute_pipeline(device, layout, code, [first, false, false])
                };
                Some(GlowPipelines {
                    down: [down(true)?, down(false)?],
                    up: compute(spirv!("glow_up.comp"))?,
                })
            } else {
                None
            },
            sky: pipeline(&sky)?,
            blend: [pipeline(&blend)?],
            occlusion: match settings.occlusion {
                Occlusion::Off => None,
                quality => {
                    let fine = [quality == Occlusion::Fine, false, false];
                    Some([
                        compute_pipeline(device, layout, spirv!("occlusion.comp"), fine)?,
                        compute(spirv!("occlusion_blur.comp"))?,
                    ])
                }
            },
            single_depth: multisampled
                .then(|| compute(spirv!("single_depth.comp")))
                .transpose()?,
            pyramid: compute(spirv!("pyramid.comp"))?,
            pyramid_from_depth: compute(from_depth)?,
            temporal: if settings.temporal {
                Some([
                    compute(if multisampled {
                        spirv!("temporal_ms.comp")
                    } else {
                        spirv!("temporal.comp")
                    })?,
                    pipeline(&output_temporal)?,
                ])
            } else {
                None
            },
            motion: [pipeline(&motion)?],
            output: pipeline(&output)?,
        })
    }
}
