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

/// Textures are indices into `ModelData::textures`.
#[derive(Clone, Copy, Debug)]
pub struct Material {
    pub surface: Surface,
    pub alpha_ref: f32,
    /// White if there is none. For opaque surfaces without a detail map, alpha scales `specular`.
    pub diffuse_map: Option<usize>,
    /// Tangent space, with green pointing down in the texture.
    pub normal_map: Option<usize>,
    /// Multiplies the diffuse map where that one's alpha is 0.
    pub detail_map: Option<usize>,
    pub detail_scale: f32,
    pub layers: Option<Layers>,
    pub ambient: f32,
    pub diffuse: f32,
    pub specular: f32,
    pub shininess: f32,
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
    pub(crate) fn maps(&self) -> [Option<usize>; 8] {
        let (mask, [r, g, b, a]) = self
            .layers
            .map_or((None, [None; 4]), |l| (Some(l.mask), l.maps));
        let Self {
            diffuse_map,
            normal_map,
            detail_map,
            ..
        } = *self;
        [diffuse_map, normal_map, detail_map, mask, r, g, b, a]
    }
}

impl Default for Material {
    fn default() -> Self {
        Self {
            surface: Surface::Opaque,
            alpha_ref: 0.5,
            diffuse_map: None,
            normal_map: None,
            detail_map: None,
            detail_scale: 1.0,
            layers: None,
            ambient: 0.4,
            diffuse: 0.6,
            specular: 0.0,
            shininess: 10.0,
            emissive: 0.0,
        }
    }
}

/// Colours are used as stored, without conversion to linear light.
#[derive(Clone, Debug)]
pub struct Texture<'a> {
    pub format: vk::Format,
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
            vk::Format::R8G8B8A8_UNORM | vk::Format::B8G8R8A8_UNORM => {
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

/// Light colours are factors for texture colours and may be above 1.
#[derive(Clone, Copy, Debug)]
pub struct Light {
    /// Towards the sun.
    pub sun_direction: Vec3,
    pub sun: Vec3,
    /// Ambient light on surfaces that face up and down.
    pub sky: Vec3,
    pub ground: Vec3,
    /// Colour where nothing is drawn.
    pub background: Vec3,
}

impl Default for Light {
    fn default() -> Self {
        Self {
            sun_direction: Vec3::new(0.4, 0.6, 0.3),
            sun: Vec3::new(1.5, 1.43, 1.3),
            sky: Vec3::new(0.95, 1.0, 1.1),
            ground: Vec3::new(0.6, 0.58, 0.55),
            background: Vec3::new(0.55, 0.7, 0.88),
        }
    }
}
