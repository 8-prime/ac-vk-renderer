//! What the renderer draws, as plain data. World space is right-handed with +y up.

use std::borrow::Cow;
use std::ops::Range;

use ash::vk;
use glam::{Mat4, Vec2, Vec3};

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Vertex {
    pub position: Vec3,
    pub normal: Vec3,
    /// The origin is the top left corner of a texture.
    pub uv: Vec2,
    /// Points along +u. Used with normal maps only.
    pub tangent: Vec3,
    pub sway: Sway,
}

/// How the wind moves a point. All zeros for things that stand still.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Sway {
    /// 255 for the tips of the outermost twigs, 0 for the foot of the trunk.
    pub amount: u8,
    /// Parts with the same value move together.
    pub phase: u8,
    /// How much of the light from around is blocked by the rest of the plant.
    pub shade: u8,
    pub unused: u8,
}

/// A leaf, or a small twig with needles. It is a flat shape with 6 corners, folded along its middle, and
/// seen from both sides.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Leaf {
    /// Where it is attached.
    pub position: Vec3,
    /// Which part of the texture it shows, see `Foliage::pictures`.
    pub picture: u32,
    /// Towards its tip. The length is that of the leaf.
    pub along: Vec3,
    pub sway: Sway,
    /// Of its upper side, at a right angle to `along` and of length 1.
    pub up: Vec3,
    /// How far its sides are lifted, as a part of its width.
    pub fold: f32,
}

/// Where a tuft of grass or a whole distant tree stands.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Seed {
    pub position: Vec3,
    /// Of grass blades, or the factor for the size of a tree's leaves and places.
    pub height: f32,
    /// Of the ground.
    pub normal: Vec3,
    /// For trees, in radians. For grass, how far the blades stand from the middle.
    pub turned: f32,
    /// The point of the ground's texture where the tuft stands. Grass has the ground's colour.
    pub uv: Vec2,
    /// The ground's material for grass, or the first of a tree's leaves in `ModelData::leaves`.
    pub source: u32,
    pub unused: u32,
}

/// Many small things of one kind, which are drawn without vertices. Far away, fewer of them are drawn and
/// those are larger, which changes smoothly with the distance.
#[derive(Clone, Debug)]
pub struct Foliage {
    pub node: usize,
    pub material: usize,
    pub kind: FoliageKind,
    /// Everything is within these corners, also in the wind.
    pub corners: (Vec3, Vec3),
    /// Length of a leaf, or width of a blade, in metres.
    pub size: f32,
    /// Width of a leaf as a part of its length.
    pub width: f32,
    /// The texture has so many pictures of leaves side by side, and one below the other.
    pub pictures: (u32, u32),
    /// Multiplies the colour of the texture.
    pub tint: Vec3,
    pub cast_shadows: bool,
    /// Not 0 if there are `Impostors` that take over when the plant gets small in the picture. The height of the plant of
    /// `Leaves`, or a factor for that of each of the `Trees`. Twice as much if the impostor has half the texels.
    pub stand_in: f32,
}

#[derive(Clone, Debug)]
pub enum FoliageKind {
    /// Each of these leaves of `ModelData::leaves` once. Any first part of them must look like the whole. The last
    /// ones should be those that are the hardest to see, inside of the crown.
    Leaves(Range<u32>),
    /// Whole trees at these places of `ModelData::seeds`, with so many leaves each. `Foliage::size` and the
    /// leaves are for a tree of 1 m.
    Trees { seeds: Range<u32>, leaves: u32 },
    /// Grass blades around these places.
    Grass { seeds: Range<u32>, blades: u32 },
    /// Whole plants at these places, as pictures of them that were taken from all sides, see `Impostor`. `Seed::source` is
    /// a material, which has the pictures as its diffuse and normal map, `Seed::uv` is `Impostor::size`, and
    /// `Seed::normal` is `stand_in`, how much other plants close around take of the light from the sides, and nothing.
    Impostors { seeds: Range<u32> },
}

/// How the pictures of a plant are arranged in the textures of `FoliageKind::Impostors`. Each is as seen from infinitely
/// far away. impostor.glsl has the same numbers.
///
/// The first texture has the colour, and how much the plant covers. The second has the normal in the picture's own axes
/// (x to the right, y up), in blue how much the plant itself hides from the light, and in alpha how far each point is in front of
/// the plant's middle: 0 to 1 for -1 to 1 times the length of `size`. The third, a `shine_map`, has the part of the sunlight
/// that the plant itself lets through to each point, if the sun is straight above, and 20° above the horizon to +z, and a
/// third and two thirds of a turn from there.
pub struct Impostor;

impl Impostor {
    /// Pictures side by side, and one below the other.
    pub const GRID: u32 = 6;
    /// Pictures around the plant. The first one is taken from +z, the next ones from further towards +x.
    pub const AROUND: u32 = 12;
    /// How high the camera is for each turn, in degrees.
    pub const RISES: [f32; 3] = [4.0, 32.0, 62.0];
    /// The part of a picture at each edge that is left empty.
    pub const MARGIN: f32 = 1.0 / 32.0;
    /// Mip levels, so that no texel has parts of two pictures.
    pub const LEVELS: u32 = 6;

    /// From the middle of the plant to the camera, to the right and up in the picture.
    pub fn axes(picture: u32) -> [Vec3; 3] {
        let around = (picture % Self::AROUND) as f32 / Self::AROUND as f32 * std::f32::consts::TAU;
        let rise = Self::RISES[(picture / Self::AROUND) as usize].to_radians();
        let (sin, cos) = around.sin_cos();
        let to_eye = Vec3::new(sin * rise.cos(), rise.sin(), cos * rise.cos());
        let right = Vec3::new(cos, 0.0, -sin);
        [to_eye, right, to_eye.cross(right)]
    }

    /// Half of what a picture shows, without the margin. `size` is the plant's radius, and half of its height.
    pub fn extent(picture: u32, size: Vec2) -> Vec2 {
        let rise = Self::RISES[(picture / Self::AROUND) as usize].to_radians();
        Vec2::new(size.x, size.y * rise.cos() + size.x * rise.sin())
    }
}

impl FoliageKind {
    /// The number of leaves or blades.
    pub fn count(&self) -> usize {
        match self {
            Self::Leaves(leaves) => leaves.len(),
            Self::Trees { seeds, leaves } => seeds.len() * *leaves as usize,
            Self::Grass { seeds, blades } => seeds.len() * *blades as usize,
            Self::Impostors { seeds } => seeds.len(),
        }
    }
}

/// Moves plants.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Wind {
    /// In metres per second. Its y is ignored.
    pub velocity: Vec3,
    /// In seconds, from any start.
    pub time: f32,
}

/// Meshes that share their buffers, with their materials and a tree of nodes that moves them.
#[derive(Default)]
pub struct ModelData<'a> {
    pub vertices: Vec<Vertex>,
    /// Triangles, counter-clockwise from outside. Back faces are not drawn.
    pub indices: Vec<u32>,
    pub meshes: Vec<Mesh>,
    /// Parents come before their children.
    pub nodes: Vec<Node>,
    pub materials: Vec<Material>,
    pub textures: Vec<Texture<'a>>,
    pub foliage: Vec<Foliage>,
    pub leaves: Vec<Leaf>,
    pub seeds: Vec<Seed>,
    /// `Foliage::stand_in` for the meshes, as for a tree's trunk and branches.
    pub stand_in: f32,
}

impl ModelData<'_> {
    /// Of all meshes, without their simpler versions and without foliage.
    pub fn triangles(&self) -> usize {
        let counts = self.meshes.iter().map(|mesh| mesh.index_count as usize / 3);
        counts.sum()
    }
}

#[derive(Clone, Debug)]
pub struct Node {
    pub name: String,
    pub parent: Option<usize>,
    /// Relative to the parent.
    pub transform: Mat4,
}

#[derive(Clone, Debug)]
pub struct Mesh {
    pub node: usize,
    pub material: usize,
    pub first_index: u32,
    pub index_count: u32,
    /// Added to the mesh's indices.
    pub first_vertex: u32,
    pub cast_shadows: bool,
    /// The mesh is drawn at camera distances from the first to below the second.
    pub distances: (f32, f32),
    /// Not drawn unless `Show::Each` says so.
    pub hidden: bool,
    /// Simpler versions, from fine to coarse, that use the same vertices.
    pub lods: Vec<Lod>,
}

/// A simpler version of a mesh.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Lod {
    pub first_index: u32,
    pub index_count: u32,
    /// How far the surface is from the real one, in the mesh's units. Decides from where on the
    /// version is used.
    pub error: f32,
}

impl Lod {
    pub fn index_range(&self) -> Range<usize> {
        let first = self.first_index as usize;
        first..first.saturating_add(self.index_count as usize)
    }
}

impl Mesh {
    /// Of the mesh itself, without the simpler versions.
    pub fn index_range(&self) -> Range<usize> {
        self.all_lods()
            .next()
            .expect("the mesh itself")
            .index_range()
    }

    pub(crate) fn all_lods(&self) -> impl Iterator<Item = Lod> {
        let full = Lod {
            first_index: self.first_index,
            index_count: self.index_count,
            error: 0.0,
        };
        std::iter::once(full).chain(self.lods.iter().copied())
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Surface {
    #[default]
    Opaque,
    /// Pixels below `Material::alpha_ref` are dropped.
    AlphaTest,
    /// Drawn after everything else, from far to near.
    Blend,
}

/// Textures are indices into `ModelData::textures`. Colours are the parts of the light that a surface
/// reflects, from 0 to 1.
#[derive(Clone, Copy, Debug)]
pub struct Material {
    pub surface: Surface,
    pub alpha_ref: f32,
    /// White if there is none. For opaque surfaces without a detail map, alpha is the gloss: less of
    /// it makes the surface rougher.
    pub diffuse_map: Option<usize>,
    /// Tangent space, with green pointing down in the texture.
    pub normal_map: Option<usize>,
    /// Multiplies the diffuse map where that one's alpha is 0.
    pub detail_map: Option<usize>,
    pub detail_scale: f32,
    /// Finer bumps on top of the normal map, tiled by the uv.
    pub detail_normal_map: Option<usize>,
    pub detail_normal_scale: Vec2,
    /// Red and blue say how much the surface mirrors, and green is the gloss. Blue scales the coat.
    pub shine_map: Option<usize>,
    pub layers: Option<Layers>,
    /// Multiplies the colour of the textures.
    pub color: f32,
    /// 1 for metal, 0 for all else. Strongly coloured parts of a metal are taken to be painted.
    pub metallic: f32,
    /// Multiplies the colour where the surface is metal.
    pub metal_gain: f32,
    /// From 0, a mirror, to 1.
    pub roughness: f32,
    /// Multiplies the gloss in the alpha channel of the diffuse map and the layers. Files use very different ranges.
    pub gloss: f32,
    /// What a surface that is no metal mirrors when seen from the front. 0.04 for most things.
    pub reflectance: f32,
    /// How much clear lacquer there is over the surface.
    pub coat: f32,
    pub coat_roughness: f32,
    /// The part of the light that comes through from the other side, as with leaves.
    pub translucency: f32,
    /// Not 0 for a picture of many small leaves, which are lit as if they pointed in all directions.
    /// The size of the plant, which does not shade itself.
    pub leaves: f32,
    /// For the leaves and blades of `Foliage`.
    pub foliage: bool,
    /// Mirrors fully, even where it is clear. For blended surfaces.
    pub glass: bool,
    /// Shows a picture of its own of what is behind the car, as if the driver had adjusted it. Only on models that
    /// move, elsewhere it is a surface like any other.
    pub mirror: bool,
    /// How much water the surface soaks up, from 0 to 1. Rain changes nothing where it is 0.
    pub porosity: f32,
    /// Light that a white part gives off by itself. A white wall in the sun at noon has about 1.
    pub emissive: f32,
    /// Also gives off as much as `Lamps::lenses` says for this.
    pub lens: Option<Lens>,
}

/// Four tiled textures that multiply the diffuse map, each weighted by a channel of the mask.
#[derive(Clone, Copy, Debug)]
pub struct Layers {
    pub mask: usize,
    pub maps: [Option<usize>; 4],
    /// Repetitions per metre in `Projection::Top`, or per unit of the uv in `Projection::Uv`.
    pub scales: [Vec2; 4],
    pub projection: Projection,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Projection {
    /// From above, by the world's x and z.
    Top,
    Uv,
}

impl Material {
    /// All textures in the order of the shader's bindings.
    pub(crate) fn maps(&self) -> [Option<usize>; 10] {
        let (mask, [r, g, b, a]) = self
            .layers
            .map_or((None, [None; 4]), |l| (Some(l.mask), l.maps));
        let Self {
            diffuse_map,
            normal_map,
            detail_map,
            shine_map,
            detail_normal_map,
            ..
        } = *self;
        [
            diffuse_map,
            normal_map,
            detail_map,
            mask,
            r,
            g,
            b,
            a,
            shine_map,
            detail_normal_map,
        ]
    }
}

impl Material {
    /// White, matt and opaque.
    pub const WHITE: Self = Self {
        surface: Surface::Opaque,
        alpha_ref: 0.5,
        diffuse_map: None,
        normal_map: None,
        detail_map: None,
        detail_scale: 1.0,
        detail_normal_map: None,
        detail_normal_scale: Vec2::ONE,
        shine_map: None,
        layers: None,
        color: 1.0,
        metallic: 0.0,
        metal_gain: 1.0,
        roughness: 0.8,
        gloss: 1.0,
        reflectance: 0.04,
        coat: 0.0,
        coat_roughness: 0.1,
        translucency: 0.0,
        leaves: 0.0,
        foliage: false,
        glass: false,
        mirror: false,
        porosity: 0.0,
        emissive: 0.0,
        lens: None,
    };
}

impl Default for Material {
    fn default() -> Self {
        Self::WHITE
    }
}

#[derive(Clone, Debug)]
pub struct Texture<'a> {
    /// Never one of the sRGB formats.
    pub format: vk::Format,
    /// Red, green and blue are an sRGB colour, not numbers.
    pub color: bool,
    pub width: u32,
    pub height: u32,
    /// Mip levels, largest first, tightly packed.
    pub levels: Vec<Cow<'a, [u8]>>,
}

impl Texture<'_> {
    /// The size in bytes of an image, or `None` if the format is not supported.
    pub fn level_size(format: vk::Format, width: u32, height: u32) -> Option<usize> {
        let blocks = width.div_ceil(4) as usize * height.div_ceil(4) as usize;
        match format {
            vk::Format::R8G8B8A8_UNORM | vk::Format::B8G8R8A8_UNORM | vk::Format::R16G16_SFLOAT => {
                Some(width as usize * height as usize * 4)
            }
            vk::Format::BC1_RGBA_UNORM_BLOCK | vk::Format::BC4_UNORM_BLOCK => Some(blocks * 8),
            vk::Format::BC2_UNORM_BLOCK
            | vk::Format::BC3_UNORM_BLOCK
            | vk::Format::BC5_UNORM_BLOCK
            | vk::Format::BC7_UNORM_BLOCK => Some(blocks * 16),
            _ => None,
        }
    }

    /// The format in which shaders read the texture.
    pub(crate) fn view_format(&self) -> vk::Format {
        if !self.color {
            return self.format;
        }
        match self.format {
            vk::Format::R8G8B8A8_UNORM => vk::Format::R8G8B8A8_SRGB,
            vk::Format::B8G8R8A8_UNORM => vk::Format::B8G8R8A8_SRGB,
            vk::Format::BC1_RGBA_UNORM_BLOCK => vk::Format::BC1_RGBA_SRGB_BLOCK,
            vk::Format::BC2_UNORM_BLOCK => vk::Format::BC2_SRGB_BLOCK,
            vk::Format::BC3_UNORM_BLOCK => vk::Format::BC3_SRGB_BLOCK,
            vk::Format::BC7_UNORM_BLOCK => vk::Format::BC7_SRGB_BLOCK,
            // There is no such variant for one and two channels.
            other => other,
        }
    }
}

/// A perspective camera.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Camera {
    pub eye: Vec3,
    /// Need not have length 1.
    pub forward: Vec3,
    pub up: Vec3,
    /// Vertical, in radians.
    pub fov: f32,
    pub near: f32,
}

impl Camera {
    pub fn look_at(eye: Vec3, target: Vec3, fov: f32) -> Self {
        Self {
            eye,
            forward: target - eye,
            up: Vec3::Y,
            fov,
            near: 0.1,
        }
    }
}

/// A lamp. Its light is given as that on a surface at a distance of 1 m that faces it. The sun at noon has about 4,
/// so an illuminance of 1 lux is about 4e-5.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Lamp {
    pub position: Vec3,
    /// The middle of its light. Need not have length 1.
    pub direction: Vec3,
    pub color: Vec3,
    /// Its light ends at this distance, in metres.
    pub reach: f32,
    pub beam: Beam,
    /// Things throw shadows in its light, if it is one of the closest such lamps, and only at night.
    pub shadows: bool,
    /// Belongs to the track, so that captured reflections may show its light.
    pub fixed: bool,
    /// It shines below a roof. The light of others does not get there.
    pub indoors: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Beam {
    /// A cone: the angles from its middle, in radians, up to which it is fully bright and from which on it is dark.
    Cone { bright: f32, dark: f32 },
    /// The low beam of a car: wide, and dark above its middle.
    Low,
}

/// Parts of a model that shine when lamps are on, see `Material::lens`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Lens {
    Headlight,
    TailLight,
    BrakeLight,
    /// Of a lamp beside the track.
    Floodlight,
    /// Displays and buttons in a car.
    Dashboard,
}

/// Which kinds of `Lens` of a model shine.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Lenses(pub(crate) u32);

impl Lenses {
    pub const NONE: Self = Self(0);
    pub const ALL: Self = Self(0b11111);

    pub fn with(self, lens: Lens) -> Self {
        Self(self.0 | 1 << lens as u32)
    }
}

/// All lamps, and how much each kind of `Lens` shines where it is on, in the order of the enum.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Lamps {
    pub lamps: Vec<Lamp>,
    pub lenses: [f32; 5],
}

/// Where light comes from. All of it follows from the place of the sun.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Light {
    /// Towards the sun. When it is below the horizon, a full moon stands on the opposite side.
    pub sun_direction: Vec3,
    /// A factor for the direct light of the sun. Neither the sky nor the exposure change
    /// with it.
    pub sun: f32,
    pub sky: Sky,
    /// Makes the picture brighter, in steps that double the light. At 0, it is
    /// about right for a track by day.
    pub exposure: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Sky {
    /// The haze is the part of the light that gets lost in each metre of air at the ground, and the clouds that of the
    /// sky which they cover.
    Real { haze: f32, clouds: f32 },
    /// The same light from everywhere, and no haze. For tests.
    Even(Vec3),
}

impl Sky {
    /// A summer's day on which one can see for 25 km.
    pub const SUMMER: Self = Self::Real {
        haze: 1.5e-4,
        clouds: 0.0,
    };
}

impl Default for Light {
    fn default() -> Self {
        Self {
            sun_direction: Vec3::new(0.4, 0.6, 0.3),
            sun: 1.0,
            sky: Sky::SUMMER,
            exposure: 0.0,
        }
    }
}
