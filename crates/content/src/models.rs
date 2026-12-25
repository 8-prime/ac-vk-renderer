//! Turns cars and tracks into models for the renderer.
//!
//! `docs/materials.md` describes how AC's shaders are mapped to ours.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use acvk_renderer::scene::{self, Layers, ModelData, Projection, Surface, Texture};
use glam::{EulerRot, Mat4, Vec2, Vec3};

use crate::kn5::{Blend, Kind, Kn5, Material, Mesh, Node};
use crate::{Result, dds, ini, lod, materials};

/// Files that models are made from. Must live as long as the models' data, which borrows from it.
pub struct Files {
    kn5: Vec<(Vec<u8>, Mat4)>,
    /// Replace textures of the same name. Names are in lower case.
    textures: HashMap<String, Vec<u8>>,
}

impl Files {
    /// A car directory, with the textures of one of its skins.
    pub fn car(directory: &Path, skin: Option<&str>) -> Result<Self> {
        let name = directory.file_name().ok_or("not a car directory")?;
        let model = directory.join(name).with_extension("kn5");
        let mut textures = HashMap::new();
        if let Some(skin) = skin {
            let directory = directory.join("skins").join(skin);
            let entries = std::fs::read_dir(&directory);
            for entry in entries.map_err(|e| format!("{}: {e}", directory.display()))? {
                let path = entry?.path();
                if path
                    .extension()
                    .is_some_and(|e| e.eq_ignore_ascii_case("dds"))
                {
                    let name = path.file_name().expect("a file").to_string_lossy();
                    textures.insert(name.to_lowercase(), read(&path)?);
                }
            }
        }
        Ok(Self {
            kn5: vec![(read(&model)?, Mat4::IDENTITY)],
            textures,
        })
    }

    /// A track directory: the models in `models.ini`, or the one named after the track.
    pub fn track(directory: &Path) -> Result<Self> {
        let mut kn5 = Vec::new();
        for (path, transform) in track_models(directory)? {
            kn5.push((read(&path)?, transform));
        }
        Ok(Self {
            kn5,
            textures: HashMap::new(),
        })
    }

    /// Returns the model and remarks about things that are missing or were left out.
    pub fn model(&self) -> Result<(ModelData<'_>, Vec<String>)> {
        let mut builder = Builder::default();
        for (data, transform) in &self.kn5 {
            builder.add(&Kn5::parse(data)?, *transform, &self.textures);
        }
        lod::add(&mut builder.model);
        Ok((builder.model, builder.remarks))
    }
}

fn read(path: &Path) -> Result<Vec<u8>> {
    std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()).into())
}

fn track_models(directory: &Path) -> Result<Vec<(PathBuf, Mat4)>> {
    let list = directory.join("models.ini");
    if !list.exists() {
        let name = directory.file_name().ok_or("not a track directory")?;
        let model = directory.join(name).with_extension("kn5");
        return Ok(vec![(model, Mat4::IDENTITY)]);
    }
    let text = String::from_utf8_lossy(&read(&list)?).into_owned();
    let mut models = Vec::new();
    for section in ini::parse(&text) {
        if !section.name.starts_with("MODEL_") {
            continue;
        }
        let file = section.get("FILE").ok_or("models.ini: no FILE")?;
        // The name comes from a mod's author: do not leave the track's directory.
        if file.contains(['/', '\\', ':']) {
            return Err(format!("models.ini: {file:?} is not a file name").into());
        }
        let vector = |key| section.vector(key).unwrap_or(Vec3::ZERO);
        let [x, y, z] = vector("ROTATION").to_array().map(f32::to_radians);
        // The order of the angles is a guess. All tracks here have zeros.
        let transform =
            Mat4::from_translation(vector("POSITION")) * Mat4::from_euler(EulerRot::YXZ, y, x, z);
        models.push((directory.join(file), transform));
    }
    if models.is_empty() {
        return Err("models.ini lists no models".into());
    }
    Ok(models)
}

/// Nodes of tracks that only mark a place. Some contain a box.
const MARKERS: [&str; 6] = [
    "AC_START_",
    "AC_PIT_",
    "AC_HOTLAP_START_",
    "AC_TIME_",
    "AC_OPEN_",
    "AC_AUDIO_",
];

#[derive(Default)]
struct Builder<'a> {
    model: ModelData<'a>,
    remarks: Vec<String>,
}

impl<'a> Builder<'a> {
    fn add(&mut self, kn5: &Kn5<'a>, transform: Mat4, replacements: &'a HashMap<String, Vec<u8>>) {
        let mut textures = HashMap::new();
        for texture in &kn5.textures {
            let name = texture.name.to_lowercase();
            let data = replacements.get(&name).map_or(texture.data, |data| data);
            textures.insert(name, data);
        }
        for (name, data) in replacements {
            textures.entry(name.clone()).or_insert(data);
        }
        let mut textures = Textures {
            files: textures,
            loaded: HashMap::new(),
        };

        let first_material = self.model.materials.len();
        for material in &kn5.materials {
            let material = self.material(material, &mut textures);
            self.model.materials.push(material);
        }
        let root = self.model.nodes.len();
        self.model.nodes.push(scene::Node {
            name: kn5.root.name.clone(),
            parent: None,
            transform,
        });
        self.node(&kn5.root, root, first_material);
    }

    fn node(&mut self, node: &Node, parent: usize, first_material: usize) {
        if !node.active || MARKERS.iter().any(|marker| node.name.starts_with(marker)) {
            return;
        }
        let parent = match &node.kind {
            Kind::Transform(transform) => {
                self.model.nodes.push(scene::Node {
                    name: node.name.clone(),
                    parent: Some(parent),
                    transform: *transform,
                });
                self.model.nodes.len() - 1
            }
            Kind::Mesh(mesh) => {
                if mesh.visible && mesh.renderable && !mesh.indices.is_empty() {
                    self.mesh(mesh, parent, first_material);
                }
                parent
            }
        };
        for child in &node.children {
            self.node(child, parent, first_material);
        }
    }

    fn mesh(&mut self, mesh: &Mesh, node: usize, first_material: usize) {
        let model = &mut self.model;
        model.meshes.push(scene::Mesh {
            node,
            material: first_material + mesh.material,
            first_index: model.indices.len() as u32,
            index_count: mesh.indices.len() as u32,
            first_vertex: model.vertices.len() as u32,
            cast_shadows: mesh.cast_shadows,
            distances: (
                mesh.lod_in,
                if mesh.lod_out > 0.0 {
                    mesh.lod_out
                } else {
                    f32::INFINITY
                },
            ),
            lods: Vec::new(),
        });
        model.vertices.extend_from_slice(&mesh.vertices);
        model
            .indices
            .extend(mesh.indices.iter().copied().map(u32::from));
    }

    fn material(&mut self, material: &Material, textures: &mut Textures<'a>) -> scene::Material {
        let value = |name| material.property(name).map_or(0.0, |p| p.scalar);
        let shader = &*material.shader;
        let surface = if material.blend == Blend::Alpha {
            Surface::Blend
        } else if material.alpha_test || material.blend == Blend::Coverage {
            Surface::AlphaTest
        } else {
            Surface::Opaque
        };
        let mut map = |sampler, color| {
            let name = material.texture(sampler)?;
            self.texture(name, color, &material.name, textures)
        };
        // Colours, and numbers in place of colours.
        const COLOR: bool = true;
        const NUMBERS: bool = false;
        // With this shader, the normal map is the one of dents, which show with damage only.
        let dents = shader.contains("_damage");
        let detail = value("useDetail") > 0.0;
        let layers = if shader.starts_with("ksMultilayer") {
            // This variant takes its layers from the uv, with a scale for each direction.
            let projection = if shader.contains("_objsp") {
                Projection::Uv
            } else {
                Projection::Top
            };
            let scale = |name| {
                let property = material.property(name);
                property.map_or(Vec2::ZERO, |p| match projection {
                    Projection::Uv => p.vec2.into(),
                    Projection::Top => Vec2::splat(p.scalar),
                })
            };
            map("txMask", NUMBERS).map(|mask| Layers {
                mask,
                maps: ["txDetailR", "txDetailG", "txDetailB", "txDetailA"]
                    .map(|name| map(name, COLOR)),
                scales: ["multR", "multG", "multB", "multA"].map(scale),
                projection,
            })
        } else {
            None
        };
        // A factor for the base colour.
        let gain = if layers.is_some() {
            value("magicMult")
        } else {
            1.0
        };
        // Finer bumps on top of the others: the grain of asphalt and of gravel.
        let (detail_normal, detail_normal_scale) = if shader.starts_with("ksMultilayer") {
            let scale = material.property("detailNMMult");
            ("txDetailNM", scale.map_or(Vec2::ZERO, |p| p.vec2.into()))
        } else {
            ("txNormalDetail", Vec2::splat(value("detailUVMultiplier")))
        };
        let mut result = scene::Material {
            surface,
            alpha_ref: match value("ksAlphaRef") {
                0.0 => 0.5,
                limit => limit,
            },
            diffuse_map: map("txDiffuse", COLOR),
            normal_map: if dents {
                None
            } else {
                map("txNormal", NUMBERS)
            },
            detail_map: if detail { map("txDetail", COLOR) } else { None },
            detail_scale: value("detailUVMultiplier"),
            detail_normal_map: map(detail_normal, NUMBERS),
            detail_normal_scale,
            shine_map: map("txMaps", NUMBERS),
            layers,
            ..Default::default()
        };
        materials::describe(material, gain, &mut result);
        result
    }

    fn texture(
        &mut self,
        name: &str,
        color: bool,
        user: &str,
        textures: &mut Textures<'a>,
    ) -> Option<usize> {
        let key = (name.to_lowercase(), color);
        if let Some(index) = textures.loaded.get(&key) {
            return *index;
        }
        let texture: Result<Texture> = match textures.files.get(&key.0) {
            Some(data) => dds::parse(data).map(|texture| Texture { color, ..texture }),
            None => Err("not found".into()),
        };
        let index = match texture {
            Ok(texture) => {
                self.model.textures.push(texture);
                Some(self.model.textures.len() - 1)
            }
            Err(error) => {
                self.remarks
                    .push(format!("texture {name:?} of {user}: {error}"));
                None
            }
        };
        textures.loaded.insert(key, index);
        index
    }
}

/// The textures of one KN5 file.
struct Textures<'a> {
    files: HashMap<String, &'a [u8]>,
    /// Indices in the model, by the name and whether the texture is read as a colour. `None` if it
    /// cannot be used.
    loaded: HashMap<(String, bool), Option<usize>>,
}
