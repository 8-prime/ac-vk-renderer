//! What surfaces reflect: the sky, and the surroundings of some places in the world, the probes.
//!
//! Each is a cube of six pictures. Its levels show what mirrors of growing roughness would show. A
//! probe is captured by drawing the scene six times. That goes on in the background, a few sides per
//! frame, and starts again when the sun has moved.

use std::sync::{Arc, OnceLock};
use std::thread::JoinHandle;

use ash::vk;
use glam::{Vec2, Vec3, Vec4};

use crate::atmosphere::{SKY_SIZE, SkyLight};
use crate::buffer::Buffer;
use crate::cubes::{CubeMaker, FORMAT, SIDES, cube, side_camera};
use crate::device::Owned;
use crate::frame::{Instance, MAX_PROBES, PROBE_GRID, ProbeTable, moving_box};
use crate::lens::Lens;
use crate::live::LiveCube;
use crate::mirrors::{MAX_MIRRORS, Mirrors};
use crate::passes::{Passes, Use};
use crate::renderer::{Occlusion, Output, Settings};
use crate::scene::{Lamp, Lamps, Light, Sky, Texture, Wind};
use crate::storage::{Storage, descriptor_sets, set_layout};
use crate::upload::upload_textures;
use crate::view::{Layouts, Lighting, SceneView, ViewPipelines};
use crate::volume::{GpuVolume, LightVolume, Relit};
use crate::{Commands, Device, Image, ImageDesc, Result};

/// Width and height of a side of a cube.
const SIZE: u32 = 128;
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

    /// What the sky was computed for.
    known: Option<Light>,
    /// Another sky, which a thread is computing.
    coming: Option<Coming>,
    sky: SkyLight,
    sky_table: Image,
    sky_upload: Buffer,
    /// The GPU does not have the sky yet.
    sky_is_new: bool,
    sky_cube: Image,
    /// Lit whenever the sky is computed.
    volume: GpuVolume,

    maker: CubeMaker,
    probes: Vec<Probe>,
    table: ProbeTable,
    /// Draws the sides of probes. Made when the first probes are set.
    view: Option<SceneView>,
    /// For all views but the camera's.
    small_views: Option<ViewPipelines>,
    live: Option<LiveCube>,
    car_sides: u32,
    mirrors: Mirrors,
    pub wetness: f32,
    lamps: Lamps,
    lamp_changes: u32,
    sides_per_frame: u32,
    catch_up: usize,
    /// The probe that is being captured, and its next side.
    current: Option<(usize, u32)>,
    /// For this frame.
    jobs: Vec<(usize, u32)>,
}

/// How pictures for reflections are drawn. They are small and blurred.
pub(crate) const SMALL_VIEW: Settings = Settings {
    samples: 1,
    shadow_size: 1024,
    shadow_reach: 200.0,
    lamp_shadows: false,
    lod_error: 1.0,
    leaf_size: 3.0,
    plant_size: 1500.0,
    grass_reach: 40.0,
    occlusion_culling: false,
    occlusion: Occlusion::Off,
    probe_sides: 0,
    car_sides: 0,
    mirrors: 0,
    screen_reflections: false,
    glow: 0.0,
    temporal: false,
    output: Output::Scene,
};

struct Coming {
    light: Light,
    thread: JoinHandle<(SkyLight, Relit)>,
}

struct Probe {
    place: Vec3,
    cube: Image,
    /// What it was captured in.
    seen: Option<Conditions>,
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

/// What pictures of the surroundings depend on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Conditions {
    /// Without the exposure.
    pub light: Light,
    pub wetness: f32,
    /// Counts the changes of the track's lamps.
    pub lamps: u32,
}

impl Conditions {
    /// How different everything looks: how far apart the suns are, in degrees, or a similar number for the rest.
    pub fn difference(&self, other: &Self) -> f32 {
        let lamps = if self.lamps == other.lamps {
            0.0
        } else {
            180.0
        };
        moved(&self.light, &other.light) + (self.wetness - other.wetness).abs() * 60.0 + lamps
    }
}

/// How far apart two suns are, in degrees. Any other difference counts as a new day.
fn moved(a: &Light, b: &Light) -> f32 {
    if (a.sun, a.sky) != (b.sun, b.sky) {
        return 180.0;
    }
    a.sun_direction.angle_between(b.sun_direction).to_degrees()
}

impl Drop for Environment {
    fn drop(&mut self) {
        // Its code may be unloaded with the program's other parts.
        self.wait_for_sky();
    }
}

fn compute_sky(light: &Light, volume: &LightVolume, threads: usize) -> (SkyLight, Relit) {
    let sky = match light.sky {
        Sky::Real { haze, clouds } => SkyLight::new(light.sun_direction, haze, clouds),
        Sky::Even(even) => SkyLight::even(light.sun_direction, even),
    };
    let relit = Relit::new(volume, &sky, sky.sun * light.sun, threads);
    (sky, relit)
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

impl Environment {
    pub fn new(device: &Arc<Device>, storage: &Arc<Storage>, settings: &Settings) -> Result<Self> {
        let Settings {
            probe_sides: sides_per_frame,
            car_sides,
            mirrors,
            ..
        } = *settings;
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
            (vk::DescriptorType::SAMPLER, 1, fragment | compute),
            (combined, 4, fragment | compute),
            (combined, 1, fragment),
            (combined, MAX_MIRRORS as u32, fragment),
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
        let flags = [none, none, some, none, none, some, some];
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
            size(combined, 7 + cubes + MAX_MIRRORS as u32),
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
        let mut commands = Commands::new(device)?;
        let mut reflected_part = upload_textures(device, &mut commands, &[parts])?;
        let reflected_part = reflected_part.pop().ok_or("no texture")?;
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
        let sky_cube = cube(device, SIZE)?;
        let environment = Self {
            maker: CubeMaker::new(device, &layouts, sets[0], SIZE)?,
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
            probes: Vec::new(),
            table: ProbeTable::EMPTY,
            view: None,
            small_views: None,
            live: None,
            car_sides,
            mirrors: Mirrors::new(mirrors),
            wetness: 0.0,
            lamps: Lamps::default(),
            lamp_changes: 0,
            coming: None,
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
        // It may be for the old volume.
        self.wait_for_sky();
        self.write_volume();
        // Light it, and capture all reflections again.
        self.known = None;
        for probe in &mut self.probes {
            probe.seen = None;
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
            let extent = vk::Extent2D {
                width: SIZE,
                height: SIZE,
            };
            let view = self.small_view(extent, SMALL_VIEW)?;
            self.maker.set_picture(view.light());
            self.view = Some(view);
        }
        self.probes.clear();
        self.current = None;
        self.table = ProbeTable::EMPTY;
        for (i, place) in (1..).zip(places) {
            let cube = cube(&self.device, SIZE)?;
            self.write(2, i, cube.view);
            self.probes.push(Probe {
                place: *place,
                cube,
                seen: None,
            });
        }
        Ok(())
    }

    /// A view whose picture is not shown but used by shaders. `settings` are `SMALL_VIEW` with other sizes.
    fn small_view(&mut self, extent: vk::Extent2D, settings: Settings) -> Result<SceneView> {
        let (device, storage, layouts) = (&self.device, &self.storage, &self.layouts);
        let pipelines = match &self.small_views {
            Some(pipelines) => pipelines,
            // Its output is never used, so any format will do.
            None => self.small_views.insert(ViewPipelines::new(
                device,
                layouts,
                vk::Format::R8G8B8A8_UNORM,
                &SMALL_VIEW,
            )?),
        };
        SceneView::new(device, storage, layouts, pipelines, extent, settings)
    }

    pub fn catch_up(&mut self, probes: usize) {
        self.catch_up = probes;
    }

    pub fn missing_probes(&self) -> usize {
        self.probes.iter().filter(|p| p.seen.is_none()).count()
    }

    /// Decides what `record` does in this frame. Must come before `lighting`.
    pub fn prepare(
        &mut self,
        light: &Light,
        lens: &Lens,
        height: u32,
        instances: &[Instance],
    ) -> Result<()> {
        /// The sky is computed again when the sun has moved so far, in degrees.
        const SKY_STEP: f32 = 0.1;
        /// And from here on, the old one is not good enough to wait for the new one.
        const SKY_JUMP: f32 = 1.5;
        /// If the sun got so far before the last sky was finished, time passes quickly.
        const SKY_LATE: f32 = 0.3;
        let light = Light {
            sun_direction: light.sun_direction.normalize_or(Vec3::Y),
            // It does not change the light.
            exposure: 0.0,
            ..*light
        };
        self.volume.advance();
        // How far the sun is from where the sky was computed for.
        let off = self.known.map_or(f32::MAX, |known| moved(&known, &light));
        let threads = std::thread::available_parallelism().map_or(1, usize::from);
        if off > SKY_JUMP {
            self.wait_for_sky();
            let (sky, relit) = compute_sky(&light, &self.volume.volume(), threads);
            self.take_sky(light, sky, relit)?;
        } else if let Some(coming) = self.coming.take_if(|coming| coming.thread.is_finished()) {
            let done = coming.thread.join();
            let (sky, relit) = done.map_err(|_| "the thread for the sky has failed")?;
            self.take_sky(coming.light, sky, relit)?;
        } else if off > SKY_STEP && self.coming.is_none() {
            let volume = self.volume.volume();
            // For the longest tracks this takes seconds on one processor. The game needs them more.
            let threads = if off > SKY_LATE {
                threads
            } else {
                threads.div_ceil(4)
            };
            self.coming = Some(Coming {
                light,
                thread: std::thread::spawn(move || compute_sky(&light, &volume, threads)),
            });
        }
        // The sky changes slowly, but shadows would jump.
        let to_sun = light.sun_direction;
        self.sky.to_sun = if self.sky.is_moon { -to_sun } else { to_sun };
        let now = Conditions {
            light,
            wetness: self.wetness,
            lamps: self.lamp_changes,
        };
        self.choose_jobs(&now, lens.eye);
        self.prepare_live(&now, instances)?;
        self.prepare_mirrors(lens, height, instances)
    }

    fn prepare_mirrors(&mut self, lens: &Lens, height: u32, instances: &[Instance]) -> Result<()> {
        let car = instances.iter().find(|instance| !instance.fixed);
        self.mirrors.prepare(lens, height, car);
        for i in self.mirrors.without_picture() {
            if !self.mirrors.has_view() {
                let view = self.small_view(Mirrors::SIZE, Mirrors::SETTINGS)?;
                self.mirrors.set_view(view);
            }
            let picture = self.mirrors.add_picture(&self.device, i)?;
            self.write(6, i as u32, picture);
        }
        Ok(())
    }

    /// Finds out which sides of the cube around the first thing that moves are drawn.
    fn prepare_live(&mut self, now: &Conditions, instances: &[Instance]) -> Result<()> {
        let mut moving = instances.iter().filter(|instance| !instance.fixed);
        let place = moving.find_map(moving_box);
        let place = place.filter(|_| self.car_sides > 0);
        if place.is_some() && self.live.is_none() {
            // The GPU may use the descriptor set, but not this part of it.
            let extent = vk::Extent2D {
                width: LiveCube::SIZE,
                height: LiveCube::SIZE,
            };
            let settings = Settings {
                grass_reach: 30.0,
                ..SMALL_VIEW
            };
            let view = self.small_view(extent, settings)?;
            let maker = self.maker.another(LiveCube::SIZE)?;
            maker.set_picture(view.light());
            let cube = cube(&self.device, LiveCube::SIZE)?;
            self.write(5, 0, cube.view);
            self.live = Some(LiveCube {
                maker,
                view,
                cube,
                known: None,
                next: 0,
                jobs: 0..0,
            });
        }
        if let Some(live) = &mut self.live {
            live.prepare(
                place.map(|(middle, _)| middle.w_axis.truncate()),
                now,
                self.car_sides,
            );
        }
        Ok(())
    }

    /// Drops what the thread computes.
    fn wait_for_sky(&mut self) {
        if let Some(coming) = self.coming.take() {
            drop(coming.thread.join());
        }
    }

    fn take_sky(&mut self, light: Light, sky: SkyLight, relit: Relit) -> Result<()> {
        self.sky = sky;
        self.known = Some(light);
        self.sky_is_new = true;
        self.volume.set_light(relit)?;
        // The sky needs the images in which a probe was half done.
        self.current = None;
        Ok(())
    }

    /// From the next frame on.
    pub fn set_lamps(&mut self, lamps: Lamps) {
        let fixed = |lamps: &Lamps| -> Vec<Lamp> {
            let fixed = lamps.lamps.iter().filter(|lamp| lamp.fixed);
            fixed.copied().collect()
        };
        if fixed(&self.lamps) != fixed(&lamps) {
            self.lamp_changes += 1;
        }
        self.lamps = lamps;
    }

    fn choose_jobs(&mut self, now: &Conditions, eye: Vec3) {
        /// A probe is captured again when the sun has moved so far, in degrees.
        const OLD: f32 = 1.0;
        /// And from here on it is not used until then.
        const WRONG: f32 = 10.0;
        let mut changed = false;
        for probe in &mut self.probes {
            if probe.seen.is_some_and(|seen| seen.difference(now) > WRONG) {
                probe.seen = None;
                changed = true;
            }
        }
        self.jobs.clear();
        let catch_up = std::mem::take(&mut self.catch_up) as u32 * SIDES;
        for _ in 0..catch_up.max(self.sides_per_frame) {
            let next = self.current.take().or_else(|| {
                let old =
                    self.probes.iter().enumerate().filter(|(_, probe)| {
                        probe.seen.is_none_or(|seen| seen.difference(now) > OLD)
                    });
                let order = |probe: &Probe| (probe.seen.is_some(), probe.place.distance(eye));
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
                self.probes[probe].seen = Some(*now);
                changed = true;
            }
        }
        if changed {
            let places: Vec<_> = self
                .probes
                .iter()
                .map(|probe| (probe.place, probe.seen.is_some()))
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
            hide_moving: false,
            live: self.live.as_ref().map_or(Vec4::ZERO, LiveCube::place),
            lamps: &self.lamps,
            fixed_lamps: false,
            wetness: self.wetness,
            mirrors: self.mirrors.pictures(),
            to_car: self.mirrors.to_car(),
            set: self.set,
        }
    }

    /// Does what `prepare` has chosen. `frame` is the address of the frame's data.
    pub fn record(
        &mut self,
        passes: &mut Passes,
        frame: vk::DeviceAddress,
        light: &Light,
        wind: &Wind,
        instances: &[Instance],
    ) -> Result<()> {
        self.record_fixed(passes, frame, light, instances)?;
        if let Some(mut live) = self.live.take() {
            let result = live.record(passes, &self.lighting(light), wind, instances);
            self.live = Some(live);
            result?;
        }
        let mut mirrors = std::mem::take(&mut self.mirrors);
        let result = mirrors.record(passes, &self.lighting(light), wind, instances);
        self.mirrors = mirrors;
        result
    }

    /// The sky and the probes.
    fn record_fixed(
        &mut self,
        passes: &mut Passes,
        frame: vk::DeviceAddress,
        light: &Light,
        instances: &[Instance],
    ) -> Result<()> {
        if !self.sky_is_new && self.jobs.is_empty() {
            return Ok(());
        }
        self.maker.start(passes);
        let mut view = self.view.take();
        let result = passes.group("reflections", |passes| {
            if self.sky_is_new {
                self.volume.upload(passes);
                self.upload_sky(passes);
                passes.barrier(&[Use::Compute(&self.sky_table)]);
                self.maker.draw_sky(passes, frame);
                self.maker.filter(passes, &self.sky_cube, 0..SIDES);
                passes.barrier(&[Use::Fragment(&self.sky_table)]);
            }
            let fixed: Vec<_> = instances.iter().copied().filter(|i| i.fixed).collect();
            // Reflections in reflections show the sky alone.
            let lighting = Lighting {
                probes: &ProbeTable::EMPTY,
                fixed_lamps: true,
                live: Vec4::ZERO,
                sun_disc: false,
                ..self.lighting(light)
            };
            let Some(view) = &mut view else {
                return Ok(());
            };
            for &(probe, side) in &self.jobs {
                let probe = &self.probes[probe];
                let camera = Lens::of(&side_camera(probe.place, side), 1.0);
                view.upload(passes, &camera, &lighting, &Wind::default(), &fixed)?;
                view.draw(passes, &lighting);
                self.maker.copy_side(passes, view.light(), side);
                if side + 1 == SIDES {
                    self.maker.filter(passes, &probe.cube, 0..SIDES);
                }
            }
            Ok(())
        });
        self.view = view;
        self.sky_is_new = false;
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
