//! KN5, Assetto Corsa's model format: embedded textures, materials and one tree of nodes.
//!
//! All numbers are little-endian. Strings and lists start with a 32-bit length. The file is
//! untrusted: every length is checked against the data that is left, and every reference between
//! parts is checked, so users of a [`Kn5`] can index without checks of their own.

use std::fmt;

use glam::{Mat4, Vec2, Vec3};

const MAGIC: &[u8] = b"sc6969";
/// Far more than real files use, and shallow enough for the stack.
const MAX_DEPTH: usize = 128;

#[derive(Debug)]
pub struct Kn5<'a> {
    pub version: u32,
    pub textures: Vec<Texture<'a>>,
    pub materials: Vec<Material>,
    pub root: Node,
}

/// An image file, mostly DDS.
pub struct Texture<'a> {
    pub name: String,
    pub data: &'a [u8],
}

#[derive(Clone, Debug)]
pub struct Material {
    pub name: String,
    pub shader: String,
    pub blend: Blend,
    pub alpha_test: bool,
    /// 0: test and write, 1: test only, 2: neither.
    pub depth_mode: u32,
    pub properties: Vec<Property>,
    pub samplers: Vec<Sampler>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Blend {
    Opaque,
    Alpha,
    /// MSAA alpha to coverage.
    Coverage,
}

/// A shader constant. Its shader decides which of the values counts.
#[derive(Clone, Debug)]
pub struct Property {
    pub name: String,
    pub scalar: f32,
    pub vec2: [f32; 2],
    pub vec3: [f32; 3],
    pub vec4: [f32; 4],
}

/// A texture that a shader reads. `texture` is a name, and may be missing from the file.
#[derive(Clone, Debug)]
pub struct Sampler {
    pub name: String,
    pub slot: u32,
    pub texture: String,
}

#[derive(Debug)]
pub struct Node {
    pub name: String,
    pub active: bool,
    pub kind: Kind,
    pub children: Vec<Node>,
}

#[derive(Debug)]
pub enum Kind {
    /// Moves its children. Meshes have no transform of their own.
    Transform(Mat4),
    Mesh(Mesh),
}

#[derive(Debug)]
pub struct Mesh {
    pub cast_shadows: bool,
    pub visible: bool,
    pub transparent: bool,
    pub renderable: bool,
    pub vertices: Vec<Vertex>,
    /// Triangles. Every index is below the number of vertices.
    pub indices: Vec<u16>,
    /// Below the number of materials.
    pub material: usize,
    pub layer: u32,
    /// Camera distances between which the mesh is shown. 0 as `lod_out` means no limit.
    pub lod_in: f32,
    pub lod_out: f32,
    /// Empty unless the mesh is skinned. The vertices are then in the bind pose.
    pub bones: Vec<Bone>,
}

#[derive(Debug)]
pub struct Bone {
    pub node: String,
    pub inverse_bind: Mat4,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Vertex {
    pub position: Vec3,
    pub normal: Vec3,
    pub uv: Vec2,
    pub tangent: Vec3,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Error {
    /// Byte in the file.
    pub offset: usize,
    pub message: String,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "invalid KN5 at byte {}: {}", self.offset, self.message)
    }
}

impl std::error::Error for Error {}

type Result<T> = std::result::Result<T, Error>;

impl<'a> Kn5<'a> {
    pub fn parse(data: &'a [u8]) -> Result<Self> {
        let mut reader = Reader { data, at: 0 };
        if reader.bytes(MAGIC.len())? != MAGIC {
            return Err(reader.error("not a KN5 file"));
        }
        let version = reader.u32()?;
        if !(5..=6).contains(&version) {
            return Err(reader.error(format!("version {version} is not supported")));
        }
        if version >= 6 {
            // Unknown. 0 in most files.
            reader.u32()?;
        }
        let mut textures = Vec::new();
        for _ in 0..reader.count(4)? {
            if reader.u32()? != 0 {
                let name = reader.string()?;
                let length = reader.count(1)?;
                let data = reader.bytes(length)?;
                textures.push(Texture { name, data });
            }
        }
        let materials = reader.list(22, Reader::material)?;
        let root = reader.node(materials.len(), 0)?;
        if reader.at != data.len() {
            let rest = data.len() - reader.at;
            return Err(reader.error(format!("{rest} bytes after the last node")));
        }
        Ok(Self {
            version,
            textures,
            materials,
            root,
        })
    }
}

impl fmt::Debug for Texture<'_> {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "{} ({} bytes)", self.name, self.data.len())
    }
}

impl Material {
    pub fn property(&self, name: &str) -> Option<&Property> {
        self.properties.iter().find(|p| p.name == name)
    }

    /// The name of the texture that the shader reads as `name`.
    pub fn texture(&self, name: &str) -> Option<&str> {
        let sampler = self.samplers.iter().find(|s| s.name == name)?;
        Some(&sampler.texture)
    }
}

impl Node {
    /// Visits this node and all below it, parents first.
    pub fn visit<'n>(&'n self, visitor: &mut impl FnMut(&'n Node)) {
        visitor(self);
        for child in &self.children {
            child.visit(visitor);
        }
    }

    pub fn find(&self, name: &str) -> Option<&Node> {
        if self.name == name {
            return Some(self);
        }
        self.children.iter().find_map(|child| child.find(name))
    }
}

struct Reader<'a> {
    data: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn error(&self, message: impl Into<String>) -> Error {
        Error {
            offset: self.at,
            message: message.into(),
        }
    }

    fn bytes(&mut self, length: usize) -> Result<&'a [u8]> {
        let rest = &self.data[self.at..];
        let bytes = rest
            .get(..length)
            .ok_or_else(|| self.error(format!("needs {length} bytes, {} left", rest.len())))?;
        self.at += length;
        Ok(bytes)
    }

    fn array<const N: usize>(&mut self) -> Result<[u8; N]> {
        Ok(self.bytes(N)?.try_into().expect("N bytes"))
    }

    fn u32(&mut self) -> Result<u32> {
        self.array().map(u32::from_le_bytes)
    }

    fn floats<const N: usize>(&mut self) -> Result<[f32; N]> {
        let mut floats = [0.0; N];
        for float in &mut floats {
            *float = f32::from_le_bytes(self.array()?);
        }
        Ok(floats)
    }

    fn bool(&mut self) -> Result<bool> {
        match self.array()? {
            [0] => Ok(false),
            [1] => Ok(true),
            [other] => Err(self.error(format!("{other} is not a boolean"))),
        }
    }

    /// The length of a list whose items take at least `item` bytes each. Checked here, so that a
    /// corrupt length cannot cause a huge allocation.
    fn count(&mut self, item: usize) -> Result<usize> {
        let count = self.u32()? as usize;
        let left = self.data.len() - self.at;
        if count > left / item {
            return Err(self.error(format!("{count} items do not fit in {left} bytes")));
        }
        Ok(count)
    }

    fn list<T>(&mut self, item: usize, read: impl Fn(&mut Self) -> Result<T>) -> Result<Vec<T>> {
        let count = self.count(item)?;
        (0..count).map(|_| read(self)).collect()
    }

    fn string(&mut self) -> Result<String> {
        let length = self.count(1)?;
        Ok(String::from_utf8_lossy(self.bytes(length)?).into_owned())
    }

    fn matrix(&mut self) -> Result<Mat4> {
        // Stored as rows for row vectors, which is the same as columns for column vectors.
        let matrix = Mat4::from_cols_array(&self.floats()?);
        if !matrix.is_finite() {
            return Err(self.error("the matrix is not finite"));
        }
        Ok(matrix)
    }

    fn material(&mut self) -> Result<Material> {
        Ok(Material {
            name: self.string()?,
            shader: self.string()?,
            blend: match self.array()? {
                [0] => Blend::Opaque,
                [1] => Blend::Alpha,
                [2] => Blend::Coverage,
                [other] => return Err(self.error(format!("unknown blend mode {other}"))),
            },
            alpha_test: self.bool()?,
            depth_mode: self.u32()?,
            properties: self.list(44, |r| {
                Ok(Property {
                    name: r.string()?,
                    scalar: r.floats::<1>()?[0],
                    vec2: r.floats()?,
                    vec3: r.floats()?,
                    vec4: r.floats()?,
                })
            })?,
            samplers: self.list(12, |r| {
                Ok(Sampler {
                    name: r.string()?,
                    slot: r.u32()?,
                    texture: r.string()?,
                })
            })?,
        })
    }

    fn node(&mut self, materials: usize, depth: usize) -> Result<Node> {
        if depth > MAX_DEPTH {
            return Err(self.error("the nodes are nested too deeply"));
        }
        let class = self.u32()?;
        let name = self.string()?;
        let children = self.count(13)?;
        let active = self.bool()?;
        let kind = match class {
            1 => Kind::Transform(self.matrix()?),
            2 => Kind::Mesh(self.mesh(materials, false)?),
            3 => Kind::Mesh(self.mesh(materials, true)?),
            _ => return Err(self.error(format!("unknown node class {class}"))),
        };
        Ok(Node {
            name,
            active,
            kind,
            children: (0..children)
                .map(|_| self.node(materials, depth + 1))
                .collect::<Result<_>>()?,
        })
    }

    fn mesh(&mut self, materials: usize, skinned: bool) -> Result<Mesh> {
        let cast_shadows = self.bool()?;
        let visible = self.bool()?;
        let transparent = self.bool()?;
        let bones = if skinned {
            self.list(68, |r| {
                Ok(Bone {
                    node: r.string()?,
                    inverse_bind: r.matrix()?,
                })
            })?
        } else {
            Vec::new()
        };
        // Skinned vertices also have four weights and four bone numbers, all floats.
        let size = if skinned { 76 } else { 44 };
        let vertices = self.list(size, |r| {
            let [px, py, pz, nx, ny, nz, u, v, tx, ty, tz] = r.floats()?;
            if skinned {
                r.floats::<8>()?;
            }
            Ok(Vertex {
                position: Vec3::new(px, py, pz),
                normal: Vec3::new(nx, ny, nz),
                uv: Vec2::new(u, v),
                tangent: Vec3::new(tx, ty, tz),
            })
        })?;
        let indices = self.list(2, |r| r.array().map(u16::from_le_bytes))?;
        if indices.len() % 3 != 0 {
            return Err(self.error(format!("{} indices are not triangles", indices.len())));
        }
        if let Some(index) = indices.iter().find(|i| usize::from(**i) >= vertices.len()) {
            let count = vertices.len();
            return Err(self.error(format!("index {index} with {count} vertices")));
        }
        let material = self.u32()? as usize;
        if material >= materials {
            return Err(self.error(format!("material {material} of {materials}")));
        }
        let layer = self.u32()?;
        let [lod_in, lod_out] = self.floats()?;
        let renderable = if skinned {
            true
        } else {
            // A bounding sphere, which we compute ourselves where needed.
            self.floats::<4>()?;
            self.bool()?
        };
        Ok(Mesh {
            cast_shadows,
            visible,
            transparent,
            renderable,
            vertices,
            indices,
            material,
            layer,
            lod_in,
            lod_out,
            bones,
        })
    }
}
