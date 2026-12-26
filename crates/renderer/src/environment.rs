//! What surfaces reflect: the sky, and the surroundings of some places in the world, the probes.
//!
//! Each is a cube of six pictures. Its levels show what mirrors of growing roughness would show. A
//! probe is captured by drawing the scene six times. That goes on in the background, a few sides per
//! frame, and starts again when the sun has moved.

use std::sync::{Arc, OnceLock};

use ash::vk;
use glam::{Vec2, Vec3, Vec4};

use crate::atmosphere::{SKY_SIZE, SkyLight};
use crate::buffer::{Buffer, bytes};
use crate::culling::{CONSTANT_STAGES, Constants};
use crate::device::Owned;
use crate::frame::{Instance, MAX_PROBES, PROBE_GRID, ProbeTable};
use crate::model::upload_texture;
use crate::passes::{Passes, Use};
use crate::pipeline::compute_pipeline;
use crate::renderer::{Occlusion, Output, Settings};
use crate::scene::{Camera, Light, Sky, Texture, Wind};
use crate::storage::{Storage, descriptor_sets, set_layout};
use crate::view::{Layouts, Lighting, SceneView, spirv};
use crate::volume::{GpuVolume, LightVolume};
use crate::{Commands, Device, Image, ImageDesc, Result};

const FORMAT: vk::Format = vk::Format::R16G16B16A16_SFLOAT;
/// Width and height of a side of a cube.
const SIZE: u32 = 128;
/// Of increasing roughness. Matches `LAST_LEVEL` in light.glsl.
const LEVELS: u32 = 6;
const SIDES: u32 = 6;
/// Matches `FAR` in light.glsl.
const REACH: f32 = 120.0;
/// Width and height of the table of reflected parts.
const PART_SIZE: usize = 32;

pub(crate) struct Environment {
    device: Arc<Device>,
    storage: Arc<Storage>,
    layouts: Arc<Layouts>,
    smooth: Owned<vk::Sampler>,
    _pool: Owned<vk::DescriptorPool>,
    set: vk::DescriptorSet,
    _reflected_part: Image,
    pipelines: Pipelines,

    /// What the sky was computed for.
    known: Option<Light>,
    sky: SkyLight,
    sky_table: Image,
    sky_upload: Buffer,
    /// The GPU does not have the sky yet.
    sky_is_new: bool,
    sky_cube: Image,
    /// Lit whenever the sky is computed.
    volume: GpuVolume,

    /// The surroundings as they are, with halved levels to choose from.
    sharp: Image,
    /// `sharp` has the state that `record` leaves it in.
    used: bool,
    /// The levels of a cube, before they are copied to their place.
    rough: Image,
    steps: Steps,

    probes: Vec<Probe>,
    table: ProbeTable,
    /// Draws the sides of probes. Made when the first probes are set.
    view: Option<SceneView>,
    sides_per_frame: u32,
    catch_up: usize,
    /// The probe that is being captured, and its next side.
    current: Option<(usize, u32)>,
    /// For this frame.
    jobs: Vec<(usize, u32)>,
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

struct Probe {
    place: Vec3,
    cube: Image,
    /// The light that it was captured in.
    light: Option<Light>,
}

impl ProbeTable {
    const EMPTY: Self = Self {
        places: [Vec4::ZERO; MAX_PROBES],
        open: [Vec4::ZERO; MAX_PROBES],
        light: [Vec4::ZERO; MAX_PROBES],
        cells: [u32::MAX; PROBE_GRID * PROBE_GRID],
        grid: Vec4::ZERO,
    };

    /// `ready` says which probes can be used.
    fn new(probes: &[(Vec3, bool)]) -> Self {
        let mut table = Self::EMPTY;
        for (entry, (place, _)) in table.places.iter_mut().zip(probes) {
            *entry = place.extend(0.0);
        }
        let ready = || (0_u32..).zip(probes).filter(|(_, (_, ready))| *ready);
        let flat = |place: Vec3| Vec2::new(place.x, place.z);
        let (low, high) = ready().fold((Vec2::MAX, Vec2::MIN), |(low, high), (_, (place, _))| {
            (low.min(flat(*place)), high.max(flat(*place)))
        });
        if low.x > high.x {
            return table;
        }
        let corner = low - REACH;
        let cell = (high - low + 2.0 * REACH).max_element() / PROBE_GRID as f32;
        for (i, entry) in table.cells.iter_mut().enumerate() {
            let at = Vec2::new((i % PROBE_GRID) as f32, (i / PROBE_GRID) as f32) + 0.5;
            let middle = corner + at * cell;
            let mut closest: Vec<_> = ready()
                .map(|(index, (place, _))| (flat(*place).distance_squared(middle), index))
                .collect();
            closest.sort_by(|a, b| a.0.total_cmp(&b.0));
            closest.resize(closest.len().max(4), (0.0, 255));
            *entry = (0..4).fold(0, |sum, i| sum | closest[i].1 << (8 * i));
        }
        table.grid = Vec4::new(corner.x, corner.y, 1.0 / cell, 1.0);
        table
    }
}

/// How far apart two suns are, in degrees. Any other difference counts as a new day.
fn moved(a: &Light, b: &Light) -> f32 {
    if (a.sun, a.sky) != (b.sun, b.sky) {
        return 180.0;
    }
    a.sun_direction.angle_between(b.sun_direction).to_degrees()
}

/// Bytes of 16-bit floats.
fn half_floats(values: impl IntoIterator<Item = f32>) -> Vec<u8> {
    let convert = |value: f32| {
        // Numbers below the smallest normal one become 0, and those above the largest that one.
        let value = value.clamp(0.0, 65504.0);
        if value < 6.2e-5 {
            return 0_u16;
        }
        // Rounded by half a step, which may carry into the exponent as it should.
        ((value.to_bits() + 0x1000 - (112 << 23)) >> 13).min(0x7bff) as u16
    };
    let bytes = values.into_iter().map(|v| convert(v).to_ne_bytes());
    bytes.flatten().collect()
}

/// How much of an even light a surface mirrors, for the cosine of the view's angle and the roughness.
/// The sum of the small mirrors that the GGX distribution consists of. The first number belongs to the
/// surface's own reflectance, and the second one is what every surface has at flat angles.
fn reflected_part(nv: f32, roughness: f32) -> Vec2 {
    const COUNT: u32 = 128;
    let nv = nv.max(1e-3);
    let to_eye = Vec3::new((1.0 - nv * nv).max(0.0).sqrt(), 0.0, nv);
    let a = (roughness * roughness).max(1e-3);
    let a2 = a * a;
    let mut sum = Vec2::ZERO;
    for i in 0..COUNT {
        let x = (i as f32 + 0.5) / COUNT as f32;
        let angle = i.reverse_bits() as f32 / 2_f32.powi(32) * std::f32::consts::TAU;
        let cosine = ((1.0 - x) / (1.0 + (a2 - 1.0) * x)).sqrt();
        let sine = (1.0 - cosine * cosine).max(0.0).sqrt();
        let halfway = Vec3::new(sine * angle.cos(), sine * angle.sin(), cosine);
        let vh = to_eye.dot(halfway).max(0.0);
        let nl = 2.0 * vh * cosine - nv;
        if nl <= 0.0 {
            continue;
        }
        let seen = 0.5
            / (nl * (nv * nv * (1.0 - a2) + a2).sqrt() + nv * (nl * nl * (1.0 - a2) + a2).sqrt());
        let weight = 4.0 * seen * nl * vh / cosine;
        let grazing = (1.0 - vh).powi(5);
        sum += Vec2::new(1.0 - grazing, grazing) * weight;
    }
    sum / COUNT as f32
}

/// The table of `reflected_part`.
fn reflected_parts() -> &'static [u8] {
    static TABLE: OnceLock<Vec<u8>> = OnceLock::new();
    TABLE.get_or_init(|| {
        let place = |i: usize| i as f32 / (PART_SIZE - 1) as f32;
        let entries = (0..PART_SIZE * PART_SIZE)
            .map(|i| reflected_part(place(i % PART_SIZE), place(i / PART_SIZE)));
        half_floats(entries.flat_map(|part| part.to_array()))
    })
}

fn cube(device: &Arc<Device>, levels: u32, usage: vk::ImageUsageFlags) -> Result<Image> {
    let desc = ImageDesc {
        format: FORMAT,
        extent: vk::Extent2D {
            width: SIZE,
            height: SIZE,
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
fn side_camera(eye: Vec3, side: u32) -> Camera {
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

impl Environment {
    pub fn new(device: &Arc<Device>, storage: &Arc<Storage>, sides_per_frame: u32) -> Result<Self> {
        let raw = &device.raw;
        let info = vk::SamplerCreateInfo::default()
            .mag_filter(vk::Filter::LINEAR)
            .min_filter(vk::Filter::LINEAR)
            .mipmap_mode(vk::SamplerMipmapMode::LINEAR)
            .address_mode_u(vk::SamplerAddressMode::CLAMP_TO_EDGE)
            .address_mode_v(vk::SamplerAddressMode::CLAMP_TO_EDGE)
            .address_mode_w(vk::SamplerAddressMode::CLAMP_TO_EDGE)
            .max_lod(vk::LOD_CLAMP_NONE);
        let smooth = unsafe { raw.create_sampler(&info, None)? };
        let smooth = Owned::new(device, smooth, |device, sampler| unsafe {
            device.destroy_sampler(sampler, None);
        });

        let (fragment, compute) = (
            vk::ShaderStageFlags::FRAGMENT,
            vk::ShaderStageFlags::COMPUTE,
        );
        let combined = vk::DescriptorType::COMBINED_IMAGE_SAMPLER;
        let cubes = 1 + MAX_PROBES as u32;
        let bindings = [
            (combined, 1, fragment | compute),
            (combined, 1, fragment | compute),
            (combined, cubes, fragment | compute),
            (vk::DescriptorType::SAMPLER, 1, compute),
            (combined, 4, fragment),
        ];
        let layout_bindings: Vec<_> = (0..)
            .zip(bindings)
            .map(|(binding, (kind, count, stages))| {
                vk::DescriptorSetLayoutBinding::default()
                    .binding(binding)
                    .descriptor_type(kind)
                    .descriptor_count(count)
                    .stage_flags(stages)
            })
            .collect();
        // Only those probes that exist. The other flag is for the higher limits that it allows.
        let none = vk::DescriptorBindingFlags::empty();
        let some = vk::DescriptorBindingFlags::PARTIALLY_BOUND
            | vk::DescriptorBindingFlags::UPDATE_AFTER_BIND;
        let flags = [none, none, some, none, none];
        let mut flags =
            vk::DescriptorSetLayoutBindingFlagsCreateInfo::default().binding_flags(&flags);
        let info = vk::DescriptorSetLayoutCreateInfo::default()
            .flags(vk::DescriptorSetLayoutCreateFlags::UPDATE_AFTER_BIND_POOL)
            .bindings(&layout_bindings)
            .push_next(&mut flags);
        let layout = set_layout(device, &info)?;
        let size = |ty, descriptor_count| vk::DescriptorPoolSize {
            ty,
            descriptor_count,
        };
        let sizes = [
            size(combined, 6 + cubes),
            size(vk::DescriptorType::SAMPLER, 1),
        ];
        let info = vk::DescriptorPoolCreateInfo::default()
            .flags(vk::DescriptorPoolCreateFlags::UPDATE_AFTER_BIND)
            .max_sets(1)
            .pool_sizes(&sizes);
        let (pool, sets) = descriptor_sets(device, &info, &[*layout])?;
        let layouts = Arc::new(Layouts::new(device, storage, layout)?);

        let parts = Texture {
            format: vk::Format::R16G16_SFLOAT,
            color: false,
            width: PART_SIZE as u32,
            height: PART_SIZE as u32,
            levels: vec![reflected_parts().into()],
        };
        let reflected_part = upload_texture(device, &mut Commands::new(device)?, &parts)?;
        let desc = ImageDesc {
            format: FORMAT,
            extent: vk::Extent2D {
                width: SKY_SIZE[0] as u32,
                height: SKY_SIZE[1] as u32,
            },
            usage: vk::ImageUsageFlags::SAMPLED | vk::ImageUsageFlags::TRANSFER_DST,
            ..Default::default()
        };
        let sky_table = Image::new(device, &desc)?;
        let sky_upload = Buffer::new(
            device,
            (SKY_SIZE[0] * SKY_SIZE[1] * 8) as u64,
            vk::BufferUsageFlags::TRANSFER_DST | vk::BufferUsageFlags::TRANSFER_SRC,
        )?;
        let storage_image = vk::ImageUsageFlags::STORAGE;
        let sharp = cube(device, SIZE.ilog2() + 1, storage_image)?;
        let rough = cube(
            device,
            LEVELS,
            storage_image | vk::ImageUsageFlags::TRANSFER_SRC,
        )?;
        let sky_cube = cube(device, LEVELS, vk::ImageUsageFlags::TRANSFER_DST)?;
        let pipeline = |code: &[u8]| compute_pipeline(device, *layouts.pipeline, code, [false; 3]);
        let environment = Self {
            pipelines: Pipelines {
                sky: pipeline(spirv!("cube_sky.comp"))?,
                copy: pipeline(spirv!("cube_copy.comp"))?,
                half: pipeline(spirv!("cube_half.comp"))?,
                blur: pipeline(spirv!("cube_blur.comp"))?,
            },
            steps: Steps::new(device, &layouts, &sharp, &rough)?,
            device: device.clone(),
            storage: storage.clone(),
            layouts,
            smooth,
            _pool: pool,
            set: sets[0],
            _reflected_part: reflected_part,
            known: None,
            sky: SkyLight::even(Vec3::Y, Vec3::ZERO),
            sky_table,
            sky_upload,
            sky_is_new: false,
            sky_cube,
            volume: GpuVolume::new(device, LightVolume::default())?,
            sharp,
            used: false,
            rough,
            probes: Vec::new(),
            table: ProbeTable::EMPTY,
            view: None,
            sides_per_frame,
            catch_up: 0,
            current: None,
            jobs: Vec::new(),
        };
        environment.write(0, 0, environment.sky_table.view);
        environment.write(1, 0, environment._reflected_part.view);
        environment.write(2, 0, environment.sky_cube.view);
        environment.write_volume();
        let samplers = [vk::DescriptorImageInfo::default().sampler(*environment.smooth)];
        let write = vk::WriteDescriptorSet::default()
            .dst_set(environment.set)
            .dst_binding(3)
            .descriptor_type(vk::DescriptorType::SAMPLER)
            .image_info(&samplers);
        unsafe { raw.update_descriptor_sets(&[write], &[]) };
        Ok(environment)
    }

    fn write_volume(&self) {
        for (i, view) in (0..).zip(self.volume.views()) {
            self.write(4, i, view);
        }
    }

    /// The GPU must be idle.
    pub fn set_volume(&mut self, volume: LightVolume) -> Result<()> {
        self.volume = GpuVolume::new(&self.device, volume)?;
        self.write_volume();
        // Light it, and capture all reflections again.
        self.known = None;
        for probe in &mut self.probes {
            probe.light = None;
        }
        self.current = None;
        self.table = ProbeTable::EMPTY;
        Ok(())
    }

    pub fn layouts(&self) -> &Arc<Layouts> {
        &self.layouts
    }

    fn write(&self, binding: u32, element: u32, view: vk::ImageView) {
        let images = [vk::DescriptorImageInfo::default()
            .sampler(*self.smooth)
            .image_view(view)
            .image_layout(vk::ImageLayout::READ_ONLY_OPTIMAL)];
        let write = vk::WriteDescriptorSet::default()
            .dst_set(self.set)
            .dst_binding(binding)
            .dst_array_element(element)
            .descriptor_type(vk::DescriptorType::COMBINED_IMAGE_SAMPLER)
            .image_info(&images);
        unsafe { self.device.raw.update_descriptor_sets(&[write], &[]) };
    }

    /// The GPU must be idle.
    pub fn set_probes(&mut self, places: &[Vec3]) -> Result<()> {
        if places.len() > MAX_PROBES {
            return Err(format!("{} probes, more than {MAX_PROBES}", places.len()).into());
        }
        if self.view.is_none() && !places.is_empty() {
            let settings = Settings {
                samples: 1,
                shadow_size: 1024,
                lod_error: 1.0,
                leaf_size: 3.0,
                grass_reach: 40.0,
                occlusion_culling: false,
                occlusion: Occlusion::Off,
                probe_sides: 0,
                temporal: false,
                output: Output::Scene,
            };
            let extent = vk::Extent2D {
                width: SIZE,
                height: SIZE,
            };
            let (device, storage) = (&self.device, &self.storage);
            // Its output is never used, so any format will do.
            let format = vk::Format::R8G8B8A8_UNORM;
            let view = SceneView::new(device, storage, &self.layouts, format, extent, settings)?;
            self.steps.set_picture(device, view.light());
            self.view = Some(view);
        }
        self.probes.clear();
        self.current = None;
        self.table = ProbeTable::EMPTY;
        for (i, place) in (1..).zip(places) {
            let cube = cube(&self.device, LEVELS, vk::ImageUsageFlags::TRANSFER_DST)?;
            self.write(2, i, cube.view);
            self.probes.push(Probe {
                place: *place,
                cube,
                light: None,
            });
        }
        Ok(())
    }

    pub fn catch_up(&mut self, probes: usize) {
        self.catch_up = probes;
    }

    pub fn missing_probes(&self) -> usize {
        self.probes.iter().filter(|p| p.light.is_none()).count()
    }

    /// Decides what `record` does in this frame. Must come before `lighting`.
    pub fn prepare(&mut self, light: &Light, eye: Vec3) -> Result<()> {
        /// The sky is computed again when the sun has moved so far, in degrees.
        const SKY_STEP: f32 = 0.1;
        let light = Light {
            sun_direction: light.sun_direction.normalize_or(Vec3::Y),
            // It does not change the light.
            exposure: 0.0,
            ..*light
        };
        if self
            .known
            .is_none_or(|known| moved(&known, &light) > SKY_STEP)
        {
            self.sky = match light.sky {
                Sky::Clear { haze } => SkyLight::clear(light.sun_direction, haze),
                Sky::Even(even) => SkyLight::even(light.sun_direction, even),
            };
            self.known = Some(light);
            self.sky_is_new = true;
            // The sky needs the images in which a probe was half done.
            self.current = None;
        }
        self.sky.to_sun = light.sun_direction;
        self.volume.advance();
        if self.sky_is_new {
            self.volume.relight(&self.sky, self.sky.sun * light.sun)?;
        }
        self.choose_jobs(&light, eye);
        Ok(())
    }

    fn choose_jobs(&mut self, light: &Light, eye: Vec3) {
        /// A probe is captured again when the sun has moved so far, in degrees.
        const OLD: f32 = 1.0;
        /// And from here on it is not used until then.
        const WRONG: f32 = 10.0;
        let mut changed = false;
        for probe in &mut self.probes {
            if probe
                .light
                .is_some_and(|known| moved(&known, light) > WRONG)
            {
                probe.light = None;
                changed = true;
            }
        }
        self.jobs.clear();
        let catch_up = std::mem::take(&mut self.catch_up) as u32 * SIDES;
        for _ in 0..catch_up.max(self.sides_per_frame) {
            let next = self.current.take().or_else(|| {
                let old = self.probes.iter().enumerate().filter(|(_, probe)| {
                    probe.light.is_none_or(|known| moved(&known, light) > OLD)
                });
                let order = |probe: &Probe| (probe.light.is_some(), probe.place.distance(eye));
                let first =
                    old.min_by(|(_, a), (_, b)| order(a).partial_cmp(&order(b)).expect("no NaN"));
                first.map(|(i, _)| (i, 0))
            });
            let Some((probe, side)) = next else {
                break;
            };
            self.jobs.push((probe, side));
            if side + 1 < SIDES {
                self.current = Some((probe, side + 1));
            } else {
                self.probes[probe].light = Some(*light);
                changed = true;
            }
        }
        if changed {
            let places: Vec<_> = self
                .probes
                .iter()
                .map(|probe| (probe.place, probe.light.is_some()))
                .collect();
            self.table = ProbeTable::new(&places);
        }
        if changed || self.sky_is_new {
            for (i, probe) in self.probes.iter().enumerate() {
                let open_field = [Vec4::new(0.5, 0.0, 0.5, 0.0), self.sky.open_field()];
                let [open, light] = self.volume.at(probe.place).unwrap_or(open_field);
                (self.table.open[i], self.table.light[i]) = (open, light);
            }
        }
    }

    pub fn lighting<'a>(&'a self, light: &'a Light) -> Lighting<'a> {
        Lighting {
            light,
            sky: &self.sky,
            probes: &self.table,
            volume: self.volume.place(),
            sun_disc: true,
            set: self.set,
        }
    }

    /// Does what `prepare` has chosen. `frame` is the address of the frame's data.
    pub fn record(
        &mut self,
        passes: &mut Passes,
        frame: vk::DeviceAddress,
        light: &Light,
        instances: &[Instance],
    ) -> Result<()> {
        if !self.sky_is_new && self.jobs.is_empty() {
            return Ok(());
        }
        let sharp = Use::Storage(&self.sharp);
        if self.used {
            passes.keep(sharp);
        }
        let mut view = self.view.take();
        let result = passes.group("reflections", |passes| {
            if self.sky_is_new {
                self.volume.upload(passes);
                self.upload_sky(passes);
                passes.barrier(&[
                    Use::ComputeBuffers,
                    Use::Compute(&self.sky_table),
                    Use::Storage(&self.sharp),
                ]);
                for side in 0..SIDES {
                    let step = self.steps.sharp[0][side as usize];
                    self.dispatch(passes, &self.pipelines.sky, step, SIZE, (frame, side, 0.0));
                }
                self.filter(passes, &self.sky_cube);
                passes.barrier(&[Use::Fragment(&self.sky_table)]);
            }
            let fixed: Vec<_> = instances.iter().copied().filter(|i| i.fixed).collect();
            // Reflections in reflections show the sky alone.
            let lighting = Lighting {
                probes: &ProbeTable::EMPTY,
                sun_disc: false,
                ..self.lighting(light)
            };
            let Some(view) = &mut view else {
                return Ok(());
            };
            for &(probe, side) in &self.jobs {
                let probe = &self.probes[probe];
                let camera = side_camera(probe.place, side);
                view.upload(passes, &camera, &lighting, &Wind::default(), &fixed)?;
                view.draw(passes, &lighting);
                passes.barrier(&[Use::Compute(view.light()), sharp]);
                let step = self.steps.sharp[0][side as usize];
                self.dispatch(passes, &self.pipelines.copy, step, SIZE, (0, side, 0.0));
                if side + 1 == SIDES {
                    self.filter(passes, &probe.cube);
                }
            }
            Ok(())
        });
        self.view = view;
        self.sky_is_new = false;
        self.used = true;
        result
    }

    fn upload_sky(&self, passes: &mut Passes) {
        let (raw, commands) = (&self.device.raw, passes.commands);
        let table = self.sky.table.iter();
        let table = half_floats(table.flat_map(|light| light.extend(1.0).to_array()));
        let buffer = self.sky_upload.raw;
        passes.barrier(&[Use::UploadBuffers]);
        unsafe { raw.cmd_update_buffer(commands, buffer, 0, &table) };
        passes.barrier(&[Use::ReadBackBuffers, Use::CopyTo(&self.sky_table)]);
        let region = vk::BufferImageCopy::default()
            .image_subresource(vk::ImageSubresourceLayers {
                aspect_mask: vk::ImageAspectFlags::COLOR,
                layer_count: 1,
                ..Default::default()
            })
            .image_extent(self.sky_table.extent.into());
        let layout = vk::ImageLayout::TRANSFER_DST_OPTIMAL;
        unsafe {
            raw.cmd_copy_buffer_to_image(commands, buffer, self.sky_table.raw, layout, &[region]);
        }
    }

    /// Makes all levels of a cube from the first level of `sharp`.
    fn filter(&self, passes: &mut Passes, target: &Image) {
        let sharp = Use::Storage(&self.sharp);
        for (level, steps) in (0..).zip(&self.steps.sharp).skip(1) {
            passes.barrier(&[sharp]);
            for (side, step) in (0..).zip(steps) {
                let pipeline = &self.pipelines.half;
                self.dispatch(passes, pipeline, *step, SIZE >> level, (0, side, 0.0));
            }
        }
        passes.barrier(&[Use::Compute(&self.sharp), Use::Storage(&self.rough)]);
        for (level, steps) in (0..).zip(&self.steps.rough) {
            let roughness = level as f32 / (LEVELS - 1) as f32;
            for (side, step) in (0..).zip(steps) {
                let pipeline = &self.pipelines.blur;
                self.dispatch(passes, pipeline, *step, SIZE >> level, (0, side, roughness));
            }
        }
        passes.barrier(&[Use::CopyFrom(&self.rough), Use::CopyTo(target)]);
        let regions: [_; LEVELS as usize] = std::array::from_fn(|level| {
            let layers = vk::ImageSubresourceLayers {
                aspect_mask: vk::ImageAspectFlags::COLOR,
                mip_level: level as u32,
                base_array_layer: 0,
                layer_count: SIDES,
            };
            vk::ImageCopy::default()
                .src_subresource(layers)
                .dst_subresource(layers)
                .extent(vk::Extent3D {
                    width: SIZE >> level,
                    height: SIZE >> level,
                    depth: 1,
                })
        });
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

    /// Sets where the pictures of probes come from.
    fn set_picture(&self, device: &Device, picture: &Image) {
        for set in &self.sharp[0] {
            let layout = vk::ImageLayout::READ_ONLY_OPTIMAL;
            write_source(device, *set, picture.view, layout);
        }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn half_floats_are_right() {
        let bytes = half_floats([0.0, 1.0, 0.5, 65504.0, 1e9, 0.333, 1e-9]);
        let numbers: Vec<u16> = bytes
            .as_chunks()
            .0
            .iter()
            .map(|b| u16::from_ne_bytes(*b))
            .collect();
        assert_eq!(numbers, [0, 0x3c00, 0x3800, 0x7bff, 0x7bff, 0x3554, 0]);
    }

    #[test]
    fn smooth_surfaces_mirror_everything_or_what_fresnel_says() {
        for nv in [0.2, 0.6, 1.0_f32] {
            let part = reflected_part(nv, 0.0);
            assert!((part.x + part.y - 1.0).abs() < 0.01, "{part}");
            assert!((part.y - (1.0 - nv).powi(5)).abs() < 0.01, "{part}");
            // Part of the light bounces more than once between the bumps.
            let rough = reflected_part(nv, 1.0).element_sum();
            assert!((0.3..0.8).contains(&rough), "{rough}");
        }
    }

    #[test]
    fn the_grid_has_the_closest_probes_that_are_ready() {
        let places: Vec<_> = (0..20)
            .map(|i| (Vec3::new(i as f32 * 40.0, 1.0, 0.0), i != 7))
            .collect();
        let table = ProbeTable::new(&places);
        let cell = |x: f32, z: f32| {
            let at = (Vec2::new(x, z) - Vec2::new(table.grid.x, table.grid.y)) * table.grid.z;
            table.cells[at.y as usize * PROBE_GRID + at.x as usize].to_le_bytes()
        };
        assert_eq!(cell(200.0, 0.0)[0], 5);
        let mut near = cell(280.0, 5.0);
        near.sort();
        assert_eq!(near, [5, 6, 8, 9]);
        assert_eq!(ProbeTable::new(&places[7..8]).grid.w, 0.0);
        let single = ProbeTable::new(&places[..1]);
        assert_eq!(single.cells[0].to_le_bytes(), [0, 255, 255, 255]);
    }
}
