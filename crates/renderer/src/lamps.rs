//! Lamps, and which of them reach which part of a view.

use std::sync::Arc;

use ash::vk;
use glam::{Mat4, Vec3, Vec4};

use crate::atmosphere::brightness;
use crate::buffer::{Buffer, Plain, bytes};
use crate::culling::CONSTANT_STAGES;
use crate::device::Owned;
use crate::frame::{MAX_CASCADES, View};
use crate::lens::Lens;
use crate::passes::{Passes, Use};
use crate::pipeline::compute_pipeline;
use crate::scene::{Beam, Lamp};
use crate::view::spirv;
use crate::{Device, Result};

/// Match `LAMP_CELLS` and `LAMP_WORDS` in scene.glsl.
const CELLS: [u32; 3] = [16, 9, 24];
const WORDS: u32 = 8;
/// The most that one picture can have. More are left out, the farthest first.
pub(crate) const MAX_LAMPS: usize = 32 * WORDS as usize;
/// Width and height of the part of a shadow map that a lamp uses, if it is larger. surface.glsl has the same.
pub(crate) const LAMP_MAP: u32 = 2048;
/// The size of a group in lamps.comp.
const GROUP: [u32; 3] = [8, 9, 8];

/// Matches `Lamp` in scene.glsl.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub(crate) struct GpuLamp {
    position: Vec4,
    direction: Vec4,
    color: Vec4,
    more: Vec4,
}

unsafe impl Plain for GpuLamp {}

impl GpuLamp {
    fn new(lamp: &Lamp, boost: f32) -> Self {
        let (bright, dark) = match lamp.beam {
            Beam::Cone { bright, dark } => (bright.cos(), dark.max(bright + 1e-3).cos()),
            Beam::Low => (0.0, 2.0),
        };
        let direction = lamp.direction.normalize_or(-Vec3::Y);
        Self {
            position: lamp.position.extend(lamp.reach.max(1e-2)),
            direction: direction.extend(dark),
            color: (lamp.color * boost).extend(bright),
            more: Vec4::new(f32::from(u8::from(lamp.indoors)), 0.0, 0.0, 0.0),
        }
    }
}

/// The lamps of one view. The first ones have the shadow maps that the sun does not need at night.
#[derive(Clone, Debug, Default)]
pub(crate) struct Chosen {
    pub lamps: Vec<GpuLamp>,
    /// Of the first lamps.
    pub shadows: Vec<View>,
}

impl Chosen {
    /// `shadow_size` is the size of the shadow maps, if they are free.
    /// `boost` is that of the sky.
    pub fn new(lamps: &[Lamp], boost: f32, lens: &Lens, shadow_size: Option<u32>) -> Self {
        let distance = |lamp: &Lamp| (lamp.position.distance(lens.eye) - lamp.reach).max(0.0);
        let mut lamps: Vec<_> = lamps.iter().collect();
        if lamps.len() > MAX_LAMPS {
            lamps.sort_by(|a, b| distance(a).total_cmp(&distance(b)));
            lamps.truncate(MAX_LAMPS);
        }
        let mut shadows = Vec::new();
        if let Some(size) = shadow_size {
            // Those that move belong to a car and count most. A bit ahead of the eye is what the picture shows.
            let ahead = lens.eye + lens.forward.with_y(0.0).normalize_or_zero() * 5.0;
            let order = |lamp: &Lamp| (!lamp.shadows, lamp.fixed, lamp.position.distance(ahead));
            lamps.sort_by(|a, b| order(a).partial_cmp(&order(b)).expect("no NaN"));
            let first = lamps.iter().take(MAX_CASCADES).filter(|lamp| lamp.shadows);
            let size = size.min(LAMP_MAP);
            shadows = first.map(|lamp| shadow_view(lamp, size)).collect();
        }
        Self {
            lamps: lamps
                .into_iter()
                .map(|lamp| GpuLamp::new(lamp, boost))
                .collect(),
            shadows,
        }
    }
}

/// The view from a lamp. 0 is near and 1 far, as in the sun's maps.
fn shadow_view(lamp: &Lamp, size: u32) -> View {
    // The lamp's own glass and housing are closer.
    const NEAR: f32 = 0.2;
    let half_angle = match lamp.beam {
        Beam::Cone { dark, .. } => dark.min(1.2),
        Beam::Low => 0.85,
    };
    let forward = lamp.direction.normalize_or(-Vec3::Y);
    let right = forward.cross(Vec3::Y);
    let right = if right.length() < 0.05 {
        Vec3::X
    } else {
        right.normalize()
    };
    let half = half_angle.tan();
    let row = |axis: Vec3| axis.extend(-axis.dot(lamp.position));
    let depth = row(forward);
    let far = lamp.reach.max(2.0 * NEAR);
    let scale = far / (far - NEAR);
    let matrix = Mat4::from_cols(
        row(right) / half,
        -row(right.cross(forward)) / half,
        depth * scale - Vec4::W * (NEAR * scale),
        depth,
    );
    View {
        matrix: matrix.transpose(),
        scale: size as f32 / (2.0 * half),
        perspective: 1,
        // At a distance of 1 m.
        texel: 2.0 * half / size as f32,
        reach: far,
    }
}

/// How bright the track's lamps make things near a place, as a camera would measure it. Compares with the light of sun and
/// sky on the ground. It changes slowly from place to place. Those of cars do not count: whoever turns them on wants to see
/// more, and not to have everything else get darker.
pub(crate) fn measured(lamps: &[Lamp], place: Vec3) -> f32 {
    /// Metres over which it does not matter much where the lamps are.
    const BLUR: f32 = 18.0;
    /// Only a part of what the camera sees is in their light.
    const PART: f32 = 0.14;
    let sum = lamps
        .iter()
        .filter(|lamp| lamp.fixed)
        .map(|lamp| brightness(lamp.color) / (lamp.position.distance_squared(place) + BLUR * BLUR));
    PART * sum.sum::<f32>()
}

pub(crate) fn lamp_pipeline(
    device: &Arc<Device>,
    layout: vk::PipelineLayout,
) -> Result<Owned<vk::Pipeline>> {
    compute_pipeline(device, layout, spirv!("lamps.comp"), [false; 3])
}

/// The buffers of one view, written again in every frame.
pub(crate) struct LampBuffers {
    pub lamps: Buffer,
    pub cells: Buffer,
}

impl LampBuffers {
    pub fn new(device: &Arc<Device>) -> Result<Self> {
        let usage = vk::BufferUsageFlags::STORAGE_BUFFER
            | vk::BufferUsageFlags::SHADER_DEVICE_ADDRESS
            | vk::BufferUsageFlags::TRANSFER_DST;
        let words = CELLS.iter().product::<u32>() * WORDS;
        Ok(Self {
            lamps: Buffer::new(device, (MAX_LAMPS * size_of::<GpuLamp>()) as u64, usage)?,
            cells: Buffer::new(device, u64::from(words) * 4, usage)?,
        })
    }

    pub fn upload(&self, device: &Device, passes: &mut Passes, lamps: &[GpuLamp]) {
        if lamps.is_empty() {
            return;
        }
        let commands = passes.commands;
        passes.run("upload", &[Use::UploadBuffers], || unsafe {
            let raw = &device.raw;
            raw.cmd_update_buffer(commands, self.lamps.raw, 0, bytes(lamps));
        });
    }

    /// Finds which lamp reaches which cell. The frame's data must be bound.
    pub fn sort(
        &self,
        device: &Device,
        passes: &mut Passes,
        layout: vk::PipelineLayout,
        pipeline: vk::Pipeline,
        constants: &[u8],
    ) {
        let commands = passes.commands;
        passes.run("lamps", &[Use::ComputeBuffers], || unsafe {
            let raw = &device.raw;
            raw.cmd_bind_pipeline(commands, vk::PipelineBindPoint::COMPUTE, pipeline);
            raw.cmd_push_constants(commands, layout, CONSTANT_STAGES, 0, constants);
            let [x, y, z] = [0, 1, 2].map(|i| CELLS[i].div_ceil(GROUP[i]));
            raw.cmd_dispatch(commands, x, y, z);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::Camera;

    fn lamp(x: f32, shadows: bool, fixed: bool) -> Lamp {
        Lamp {
            position: Vec3::new(x, 10., 0.),
            direction: Vec3::new(0.3, -1., 0.2),
            color: Vec3::ONE,
            reach: 30.,
            beam: Beam::Cone {
                bright: 0.5,
                dark: 0.8,
            },
            shadows,
            fixed,
            indoors: false,
        }
    }

    #[test]
    fn close_lamps_get_the_shadow_maps() {
        let mut lamps: Vec<_> = (0..300)
            .map(|i| lamp(i as f32 * 20., i % 2 == 0, true))
            .collect();
        lamps.push(lamp(500., true, false));
        let camera = Camera::look_at(Vec3::new(400., 2., 5.), Vec3::new(410., 2., 5.), 0.8);
        let lens = Lens::of(&camera, 1.5);
        let chosen = Chosen::new(&lamps, 1., &lens, Some(1024));
        assert_eq!(chosen.lamps.len(), MAX_LAMPS);
        assert_eq!(chosen.shadows.len(), MAX_CASCADES);
        assert_eq!(chosen.lamps[0].position.x, 500., "that of the car");
        assert_eq!(chosen.lamps[1].position.x, 400.);
        assert!(chosen.lamps.iter().all(|lamp| lamp.position.x < 5900.));
        assert!(Chosen::new(&lamps, 1., &lens, None).shadows.is_empty());
    }

    #[test]
    fn a_lamp_sees_what_it_shines_on() {
        let lamp = lamp(3., true, true);
        let view = shadow_view(&lamp, 1024);
        let ahead = lamp.position + lamp.direction.normalize() * 12.;
        let at = view.matrix.project_point3(ahead);
        assert!(
            at.truncate().length() < 1e-4 && at.z > 0.9 && at.z < 1.0,
            "{at}"
        );
        let nearer = view
            .matrix
            .project_point3(lamp.position + lamp.direction.normalize());
        assert!(nearer.z < at.z && nearer.z > 0.);
    }
}
