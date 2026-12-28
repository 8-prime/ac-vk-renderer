//! What changes from frame to frame, in the layout that the shaders read.

use ash::vk;
use glam::{Mat4, Vec3, Vec4};

use crate::buffer::Plain;
use crate::mirrors::{GpuMirror, MAX_MIRRORS};
use crate::model::{Bounds, Model};
use crate::scene::Lenses;

/// Objects are culled in blocks of this size. Matches `BLOCK` in scene.glsl.
pub(crate) const BLOCK: usize = 64;
/// Opaque, alpha test, foliage, impostors, blend. Matches `BUCKETS` in scene.glsl.
pub(crate) const BUCKETS: usize = 5;
pub(crate) const FOLIAGE: usize = 2;
pub(crate) const IMPOSTOR: usize = 3;
pub(crate) const BLEND: usize = 4;
/// Matches `MAX_CASCADES` in scene.glsl.
pub(crate) const MAX_CASCADES: usize = 4;
/// Matches `MAX_BLOCKERS` in scene.glsl.
pub(crate) const MAX_BLOCKERS: usize = 4;
/// Matches `MAX_PROBES` in scene.glsl.
pub(crate) const MAX_PROBES: usize = 63;
/// Matches `PROBE_GRID` in scene.glsl.
pub(crate) const PROBE_GRID: usize = 32;

/// A model in the world.
#[derive(Clone, Copy)]
pub struct Instance<'a> {
    pub model: &'a Model,
    /// From the model to the world.
    pub root: Mat4,
    /// As from [`Model::transforms`].
    pub transforms: &'a [Mat4],
    /// Never moves, so that captured reflections may show it.
    pub fixed: bool,
    /// Which of its lamps are on.
    pub lenses: Lenses,
    pub show: Show<'a>,
}

/// Which meshes of a model are drawn.
#[derive(Clone, Copy, Debug, Default)]
pub enum Show<'a> {
    /// All but the hidden ones.
    #[default]
    Usual,
    /// Those that say so, one entry for each mesh.
    Each(&'a [Part]),
    /// The one with this place in the model, and its `Part::glow`.
    One(usize, Vec3),
    /// Keeps the place of one that comes back, as things only blur by how they moved if there are as many as before.
    None,
}

/// A mesh of a model.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Part {
    pub shown: bool,
    /// The light that a white part gives off. 1 is as bright as a white wall in the sun at noon, to a camera that has got
    /// used to the light that there is now. So it looks the same by day and by night.
    pub glow: Vec3,
    /// The surroundings light it at least somewhat, however deep it is inside of the car. For what a driver reads, whose
    /// eyes get used to the shade in there.
    pub inside: bool,
}

/// A box around a thing that moves, whose shade no baked light can know. Matches `Blocker` in scene.glsl.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Blocker {
    /// From the world to the box's middle, where the axes are those of the box. Rows without the last one.
    pub to_box: [Vec4; 3],
    /// w is 0 if there is no such thing.
    pub half_size: Vec4,
}

impl Blocker {
    fn new(instance: &Instance) -> Option<Self> {
        let (middle, half_size) = moving_box(instance)?;
        Some(Self {
            to_box: rows(&middle.inverse()),
            half_size: half_size.extend(1.0),
        })
    }
}

/// The box around a thing that moves: from its middle, with its own axes, to the world, and half of its size.
pub(crate) fn moving_box(instance: &Instance) -> Option<(Mat4, Vec3)> {
    let (middle, half_size) = instance.model.body_box()?;
    Some((instance.root * Mat4::from_translation(middle), half_size))
}

/// Matches `View` in scene.glsl.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct View {
    /// World to clip space.
    pub matrix: Mat4,
    /// Pixels for one metre, at a distance of one metre if it is a perspective view.
    pub scale: f32,
    pub perspective: u32,
    /// World size of a pixel. For shadows only.
    pub texel: f32,
    /// How many metres the depth goes from 0 to 1. For shadows only.
    pub reach: f32,
}

/// Matches `Frame` in scene.glsl.
#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct FrameData {
    pub views: [View; 1 + MAX_CASCADES],
    pub pyramid_matrix: Mat4,
    pub motion_matrices: [Mat4; 2],
    pub eye: Vec4,
    pub forward: Vec4,
    pub right: Vec4,
    pub up: Vec4,
    pub sun_direction: Vec4,
    pub sun: Vec4,
    pub above: [Vec4; 9],
    pub land: [Vec4; 2],
    pub ground: Vec4,
    pub haze: Vec4,
    pub clouds: Vec4,
    pub wind: Vec4,
    pub wind_before: Vec4,
    pub transforms_before: [u32; 4],
    pub volume_corner: Vec4,
    pub volume_cells: [u32; 4],
    pub live: Vec4,
    pub to_car: [Vec4; 3],
    pub mirrors: [GpuMirror; MAX_MIRRORS],
    pub blockers: [Blocker; MAX_BLOCKERS],
    pub buffers: Addresses,
    pub first_block: [u32; BUCKETS + 1],
    pub has_pyramid: u32,
    pub cascades: u32,
    pub size: [u32; 2],
    pub has_occlusion: u32,
    pub leaf_size: f32,
    pub lod_error: f32,
    pub grass_reach: f32,
    pub exposure: f32,
    pub near: f32,
    pub temporal: u32,
    pub has_history: u32,
    pub turn: f32,
    pub mirror_count: u32,
    pub wetness: f32,
    pub lamp_count: u32,
    pub stars: f32,
    pub glow: f32,
    pub shadowed_lamps: u32,
    pub lenses: [f32; 8],
    /// So that the next ones start where they must.
    pub plant_size: f32,
    pub unused_too: [u32; 2],
    pub probes: ProbeTable,
}

/// The end of `Frame`: where reflections were captured, and which of these places are close.
#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct ProbeTable {
    pub places: [Vec4; MAX_PROBES],
    /// How open the places are and how bright, see `GpuVolume::at`.
    pub open: [Vec4; MAX_PROBES],
    pub light: [Vec4; MAX_PROBES],
    pub cells: [u32; PROBE_GRID * PROBE_GRID],
    /// The corner of the grid, 1 / the size of a cell, and 1 if there are any probes.
    pub grid: Vec4,
}

/// The buffers at the end of `Frame`.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub(crate) struct Addresses {
    pub meshes: vk::DeviceAddress,
    pub materials: vk::DeviceAddress,
    pub leaves: vk::DeviceAddress,
    pub seeds: vk::DeviceAddress,
    pub objects: vk::DeviceAddress,
    pub transforms: vk::DeviceAddress,
    pub selected: vk::DeviceAddress,
    pub blocks: vk::DeviceAddress,
    pub totals: vk::DeviceAddress,
    pub draws: vk::DeviceAddress,
    /// Of the light volume.
    pub columns: vk::DeviceAddress,
    /// See lamps.rs.
    pub lamps: vk::DeviceAddress,
    pub lamp_cells: vk::DeviceAddress,
    pub unused: vk::DeviceAddress,
}

// A size without padding, which also proves that there is none between the members. `size` must be at a multiple of 8 bytes,
// as the shaders' uvec2 is.
const _: () = assert!(std::mem::offset_of!(FrameData, size) % 8 == 0);
const _: () = assert!(
    size_of::<FrameData>()
        == size_of::<[View; 1 + MAX_CASCADES]>()
            + 3 * 64
            + 29 * 16
            + size_of::<[GpuMirror; MAX_MIRRORS]>()
            + size_of::<[Blocker; MAX_BLOCKERS]>()
            + 14 * 8
            + (BUCKETS + 1 + 30) * 4
            + size_of::<ProbeTable>()
);
unsafe impl Plain for FrameData {}

/// Matches `Object` in scene.glsl.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Object {
    pub transform: u32,
    pub mesh: u32,
    /// `HIDDEN`, the bits of `Lenses` above it, and `INSIDE`.
    pub flags: u32,
    /// `Part::glow`, see `packed`.
    pub glow: u32,
}

unsafe impl Plain for Object {}

impl Object {
    /// It is not seen, but throws shadows. Matches `HIDDEN` in scene.glsl.
    const HIDDEN: u32 = 1;
    /// `Part::inside`. Matches `INSIDE` in scene.glsl.
    const INSIDE: u32 = 64;
    /// Fills up a block.
    const NONE: Self = Self {
        transform: 0,
        mesh: u32::MAX,
        flags: 0,
        glow: 0,
    };
}

/// Every mesh of every instance.
pub(crate) struct Objects {
    /// One bucket after the other. Each starts with a new block.
    pub objects: Vec<Object>,
    /// The rows of the matrices, without the last one.
    pub transforms: Vec<[Vec4; 3]>,
    /// Where each bucket starts, and the number of all blocks.
    pub first_block: [u32; BUCKETS + 1],
    /// Everything is within these corners.
    pub corners: (Vec3, Vec3),
    /// Of the first thing that moves, and of others that are close.
    pub blockers: [Blocker; MAX_BLOCKERS],
}

impl Objects {
    /// In the order of the instances and their meshes, but blended surfaces from far to near.
    /// With `hide_moving`, things that move only throw shadows.
    pub fn collect(instances: &[Instance], eye: Vec3, hide_moving: bool) -> Self {
        let mut buckets: [Vec<Object>; BUCKETS] = Default::default();
        let mut blended = Vec::new();
        let mut transforms = Vec::new();
        let mut corners = (Vec3::MAX, Vec3::MIN);
        for instance in instances {
            let first = transforms.len();
            let to_world = instance.model.to_world(&instance.root, instance.transforms);
            transforms.extend(to_world.iter().map(rows));
            let is_hidden = hide_moving && !instance.fixed;
            let flags = (instance.lenses.0 * 2) | if is_hidden { Object::HIDDEN } else { 0 };
            for (i, (mesh, item)) in instance.model.meshes().enumerate() {
                let part = |glow| Part {
                    shown: true,
                    glow,
                    inside: false,
                };
                let part = match instance.show {
                    Show::Usual if !item.hidden => part(Vec3::ZERO),
                    Show::Each(parts) if parts.get(i).is_some_and(|part| part.shown) => parts[i],
                    Show::One(one, glow) if one == i => part(glow),
                    _ => continue,
                };
                let object = Object {
                    transform: (first + item.node) as u32,
                    mesh,
                    flags: flags | if part.inside { Object::INSIDE } else { 0 },
                    glow: packed(part.glow),
                };
                let Bounds { center, half_size } = item.bounds.transformed(&to_world[item.node]);
                corners.0 = corners.0.min(center - half_size);
                corners.1 = corners.1.max(center + half_size);
                match item.bucket {
                    BLEND => blended.push((center.distance_squared(eye), object)),
                    bucket => buckets[bucket].push(object),
                }
            }
        }
        blended.sort_by(|a, b| b.0.total_cmp(&a.0));
        buckets[BLEND] = blended.into_iter().map(|(_, object)| object).collect();

        let mut objects = Vec::new();
        let mut first_block = [0; BUCKETS + 1];
        for (i, bucket) in buckets.iter().enumerate() {
            objects.extend_from_slice(bucket);
            objects.resize(objects.len().next_multiple_of(BLOCK), Object::NONE);
            first_block[i + 1] = (objects.len() / BLOCK) as u32;
        }
        if corners.0.x > corners.1.x {
            corners = (eye, eye);
        }
        // The first one also has the live reflections and the mirrors. Of the others, the closest matter most.
        let mut moving: Vec<_> = instances.iter().filter(|i| !i.fixed).collect();
        if let Some((_, others)) = moving.split_first_mut() {
            let distance =
                |instance: &Instance| instance.root.w_axis.truncate().distance_squared(eye);
            others.sort_by(|a, b| distance(a).total_cmp(&distance(b)));
        }
        let mut blockers = [Blocker::default(); MAX_BLOCKERS];
        let moving = moving.into_iter().filter_map(Blocker::new);
        for (entry, blocker) in blockers.iter_mut().zip(moving) {
            *entry = blocker;
        }
        Self {
            objects,
            transforms,
            first_block,
            corners,
            blockers,
        }
    }
}

/// Three numbers with 9 bits each and the exponent that they share. `unpacked` in scene.glsl reads them.
fn packed(color: Vec3) -> u32 {
    const MOST: f32 = 65408.0;
    let color = color.max(Vec3::ZERO).min(Vec3::splat(MOST));
    let largest = color.max_element();
    if largest.is_nan() || largest < 1e-4 {
        return 0;
    }
    let exponent = (largest.log2().floor() as i32).max(-16) + 1;
    let scale = 2_f32.powi(9 - exponent);
    let [r, g, b] = (color * scale)
        .to_array()
        .map(|part| (part + 0.5).min(511.0) as u32);
    r | g << 9 | b << 18 | ((exponent + 15) as u32) << 27
}

pub(crate) fn rows(matrix: &Mat4) -> [Vec4; 3] {
    [matrix.row(0), matrix.row(1), matrix.row(2)]
}
