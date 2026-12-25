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
}

impl ModelData<'_> {
    /// Of all meshes, without their simpler versions.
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
    /// Mirrors fully, even where it is clear. For blended surfaces.
    pub glass: bool,
    /// Light that a white part gives off by itself. A white wall in the sun at noon has about 1.
    pub emissive: f32,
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
        reflectance: 0.04,
        coat: 0.0,
        coat_roughness: 0.1,
        translucency: 0.0,
        leaves: 0.0,
        glass: false,
        emissive: 0.0,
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

/// Where light comes from. All of it follows from the place of the sun.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Light {
    /// Towards the sun.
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
    /// No clouds. The haze is the part of the light that gets lost in each metre of air at the ground.
    Clear { haze: f32 },
    /// The same light from everywhere, and no haze. For tests.
    Even(Vec3),
}

impl Sky {
    /// A summer's day on which one can see for 25 km.
    pub const SUMMER: Self = Self::Clear { haze: 1.5e-4 };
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
