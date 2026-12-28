//! Turns cars and tracks into models for the renderer.
//!
//! `docs/materials.md` describes how AC's shaders are mapped to ours.

use std::borrow::Cow;
use std::cmp::Reverse;
use std::collections::HashMap;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use acvk_renderer::scene::{self, Layers, ModelData, Projection, Surface, Texture};
use glam::{EulerRot, Mat4, Vec2, Vec3, Vec4};

use crate::bake::texels::Small;
use crate::kn5::{self, Blend, Kind, Kn5, Material, Mesh, Node};
use crate::lamps::{self, MastRule};
use crate::materials::Mean;
use crate::plants::cards::{self, Card, PlacedTree, Shown, TreeRule};
use crate::plants::{Pictures, Species, forest, grass, texture_hash};
use crate::rails::{self, RailRule, Strip, Version};
use crate::{Result, dds, ini, lod, materials};

/// Files that models are made from. Must live as long as the models' data, which borrows from it.
pub struct Files {
    is_car: bool,
    kn5: Vec<(Vec<u8>, Mat4)>,
    /// Replace textures of the same name. Names are in lower case.
    textures: HashMap<String, Vec<u8>>,
    /// Which of the pictures of trees on a track we know.
    trees: Vec<TreeRule>,
    rails: Vec<RailRule>,
    masts: Vec<MastRule>,
}

/// A track with plants of its own.
pub struct TrackData<'a> {
    /// With grass and distant forests.
    pub model: ModelData<'a>,
    pub(crate) trees: Vec<PlacedTree>,
    /// Trees of the distant forests.
    pub(crate) hills: Vec<PlacedTree>,
    /// Where cars stand in the pits.
    pub(crate) pits: Vec<Vec3>,
    pub(crate) masts: Vec<MastRule>,
    pub remarks: Vec<String>,
}

impl Files {
    /// The most detailed model of a car directory, with the textures of one of its skins.
    pub fn car(directory: &Path, skin: Option<&str>) -> Result<Self> {
        let model = &car_models(directory)?[0];
        let textures = skin.map(|skin| read_skin(directory, skin)).transpose()?;
        Ok(Self {
            is_car: true,
            kn5: vec![(read(model)?, Mat4::IDENTITY)],
            textures: textures.unwrap_or_default(),
            trees: Vec::new(),
            rails: Vec::new(),
            masts: Vec::new(),
        })
    }

    /// A track directory: the models in `models_<layout>.ini`. Without a layout, those in `models.ini`,
    /// or the one named after the track.
    pub fn track(directory: &Path, layout: Option<&str>) -> Result<Self> {
        let mut kn5 = Vec::new();
        for (path, transform) in track_models(directory, layout)? {
            kn5.push((read(&path)?, transform));
        }
        let name = directory.file_name().unwrap_or_default().to_string_lossy();
        Ok(Self {
            is_car: false,
            kn5,
            textures: HashMap::new(),
            trees: cards::rules(&name.to_lowercase()),
            rails: rails::rules(&name.to_lowercase()),
            masts: lamps::rules(&name.to_lowercase()),
        })
    }

    /// Returns the model and remarks about things that are missing or were left out.
    pub fn model(&self) -> Result<(ModelData<'_>, Vec<String>)> {
        if self.is_car {
            let kn5 = Kn5::parse(&self.kn5[0].0)?;
            let CarData {
                mut model, remarks, ..
            } = CarData::new(&kn5, 0, &kn5, &self.textures);
            lod::add(&mut model);
            return Ok((model, remarks));
        }
        let mut builder = Builder::default();
        for (data, transform) in &self.kn5 {
            builder.add(&Kn5::parse(data)?, *transform, &[], &self.textures);
        }
        lod::add(&mut builder.model);
        Ok((builder.model, builder.remarks))
    }

    /// The track with real plants in place of AC's pictures of them. Pictures that we do not know stay.
    pub fn track_with_plants(&self, pictures: &Pictures) -> Result<TrackData<'_>> {
        let mut builder = Builder {
            cards: Some(Cards {
                rules: &self.trees,
                trees: vec![Vec::new(); self.trees.len()],
                low: Vec::new(),
                grass: Vec::new(),
                rail_rules: &self.rails,
                rails: Vec::new(),
            }),
            ..Default::default()
        };
        for (data, transform) in &self.kn5 {
            builder.add(&Kn5::parse(data)?, *transform, &[], &self.textures);
        }
        let Builder {
            mut model,
            mut remarks,
            cards,
            pits,
            ..
        } = builder;
        let cards = cards.expect("set above");
        rails::add(&mut model, &cards.rails);
        lod::add(&mut model);
        grass::add(&mut model, &cards.grass);
        let (mut trees, mut hills) = (Vec::new(), Vec::new());
        for (rule, cards) in self.trees.iter().zip(&cards.trees) {
            if cards.is_empty() {
                continue;
            }
            let found = cards::trees(cards, rule.far);
            remarks.push(format!(
                "{} trees from {} pictures",
                found.len(),
                cards.len()
            ));
            if rule.far {
                forest::add(&mut model, &found, pictures, &forest::HILLS);
                hills.extend(found);
            } else {
                trees.extend(found);
            }
        }
        let low = cards::undergrowth(&cards.low);
        forest::add_low(&mut model, &low, pictures);
        remarks.push(format!(
            "{} bushes and {} tufts of grass",
            low.len(),
            cards.grass.len()
        ));
        Ok(TrackData {
            model,
            trees,
            hills,
            pits,
            masts: self.masts.clone(),
            remarks,
        })
    }
}

/// One of a car's models, without simpler versions of its meshes.
pub(crate) struct CarData<'a> {
    pub model: ModelData<'a>,
    /// Of each of the model's textures.
    pub textures: Vec<TextureName>,
    /// The names of its meshes.
    pub meshes: Vec<String>,
    pub remarks: Vec<String>,
}

/// Tells a car's textures apart.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct TextureName {
    pub origin: Origin,
    /// In lower case.
    pub name: String,
    /// Whether it is read as a colour.
    pub color: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Origin {
    /// A file of `car_models`, by its place.
    Model(usize),
    Skin,
}

impl<'a> CarData<'a> {
    /// `number` is the place of `kn5` among the car's models. The simpler ones have few textures of their own, and use
    /// those of the best one.
    pub fn new(
        kn5: &Kn5<'a>,
        number: usize,
        best: &Kn5<'a>,
        skin: &'a HashMap<String, Vec<u8>>,
    ) -> Self {
        let mut builder = Builder {
            is_car: true,
            number,
            simple: SIMPLE.map(|(simple, best)| (simple, kn5.root.find(best).is_some())),
            ..Default::default()
        };
        builder.add(kn5, Mat4::IDENTITY, &best.textures, skin);
        // Inside of it is dry, and drops on the paint are something else.
        let materials = builder.model.materials.iter_mut();
        materials.for_each(|material| material.porosity = 0.0);
        Self {
            model: builder.model,
            textures: builder.names,
            meshes: builder.mesh_names,
            remarks: builder.remarks,
        }
    }
}

/// The models of a car directory, from the most detailed to the simplest. AC has a list of them, but in most cars that
/// is encrypted, and most first ones are not named like the car. Their sizes tell.
pub(crate) fn car_models(directory: &Path) -> Result<Vec<PathBuf>> {
    /// AC has no more.
    const MOST: usize = 4;
    let entries = std::fs::read_dir(directory);
    let mut models = Vec::new();
    for entry in entries.map_err(|e| format!("{}: {e}", directory.display()))? {
        let path = entry?.path();
        let has = |part: Option<&OsStr>, text| part.is_some_and(|p| p.eq_ignore_ascii_case(text));
        // The collider is only for the physics.
        if has(path.extension(), "kn5") && !has(path.file_name(), "collider.kn5") {
            let size = std::fs::metadata(&path)?.len();
            models.push((Reverse(size), path));
        }
    }
    if models.is_empty() {
        return Err(format!("{}: no KN5 file", directory.display()).into());
    }
    models.sort();
    let models = models.into_iter().map(|(_, path)| path);
    Ok(models.take(MOST).collect())
}

/// The textures of a skin, by their names in lower case.
pub(crate) fn read_skin(directory: &Path, skin: &str) -> Result<HashMap<String, Vec<u8>>> {
    let mut textures = HashMap::new();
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
    Ok(textures)
}

pub(crate) fn read(path: &Path) -> Result<Vec<u8>> {
    std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()).into())
}

/// Whether a name from outside stays in the directory that it is looked up in.
pub(crate) fn is_file_name(name: &str) -> bool {
    !name.contains(['/', '\\', ':'])
}

fn track_models(directory: &Path, layout: Option<&str>) -> Result<Vec<(PathBuf, Mat4)>> {
    let list = match layout {
        Some(layout) if !is_file_name(layout) => {
            return Err(format!("{layout:?} is not the name of a layout").into());
        }
        // The game needs this file as well, and does not start without it.
        Some(layout) => format!("models_{layout}.ini"),
        None => "models.ini".into(),
    };
    let path = directory.join(&list);
    if layout.is_none() && !path.exists() {
        let name = directory.file_name().ok_or("not a track directory")?;
        let model = directory.join(format!("{}.kn5", name.to_string_lossy()));
        return Ok(vec![(model, Mat4::IDENTITY)]);
    }
    let text = String::from_utf8_lossy(&read(&path)?).into_owned();
    let mut models = Vec::new();
    for section in ini::parse(&text) {
        if !section.name.starts_with("MODEL_") {
            continue;
        }
        let file = section.get("FILE").ok_or(format!("{list}: no FILE"))?;
        // The name comes from a mod's author: do not leave the track's directory.
        if !is_file_name(file) {
            return Err(format!("{list}: {file:?} is not a file name").into());
        }
        let vector = |key| section.vector(key).unwrap_or(Vec3::ZERO);
        // The first angle turns to the right: this way, the start lights of Barcelona, the Highlands and
        // the Nordschleife face the grid. The others are zero on all of the game's tracks, so what they do is
        // a guess.
        let [heading, x, z] = vector("ROTATION").to_array().map(f32::to_radians);
        let transform = Mat4::from_translation(vector("POSITION"))
            * Mat4::from_euler(EulerRot::YXZ, -heading, x, z);
        models.push((directory.join(file), transform));
    }
    if models.is_empty() {
        return Err(format!("{list} lists no models").into());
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

/// Parts of a car's best model that the game shows from farther away, and what they stand for.
pub(crate) const SIMPLE: [(&str, &str); 2] =
    [("COCKPIT_LR", "COCKPIT_HR"), ("STEER_LR", "STEER_HR")];

#[derive(Default)]
struct Builder<'a> {
    model: ModelData<'a>,
    remarks: Vec<String>,
    /// If pictures of plants are collected and not added to the model.
    cards: Option<Cards<'a>>,
    /// What the materials of the current file are.
    replaced: Vec<Replaced>,
    is_car: bool,
    /// Of a car's model.
    number: usize,
    /// Of the textures in the model.
    names: Vec<TextureName>,
    /// Of the meshes in the model.
    mesh_names: Vec<String>,
    /// Each of `SIMPLE`, and whether the car has what it stands for.
    simple: [(&'static str, bool); 2],
    /// Materials that shine, made from others.
    lenses: HashMap<(usize, scene::Lens), usize>,
    pits: Vec<Vec3>,
}

struct Cards<'a> {
    rules: &'a [TreeRule],
    /// For each rule.
    trees: Vec<Vec<(Card, Species)>>,
    /// Bushes and the like.
    low: Vec<(Card, Species)>,
    grass: Vec<Card>,
    rail_rules: &'a [RailRule],
    rails: Vec<Strip>,
}

#[derive(Clone, Copy)]
enum Replaced {
    None,
    Grass,
    /// By the number of the rule.
    Plants(usize),
    /// If the distances fit too.
    Rail(usize),
}

impl Cards<'_> {
    /// Takes the pieces that we have plants for, and returns the triangles of the others. Without a rule, they are grass.
    fn take(
        &mut self,
        mesh: &Mesh,
        rule: Option<usize>,
        to_world: impl Fn(Vec3) -> Vec3,
    ) -> Vec<u16> {
        /// Some materials for grass have a few larger things too.
        const HIGHEST: f32 = 1.5;
        let pieces = cards::pieces(mesh);
        let found = pieces
            .iter()
            .map(|piece| cards::card(mesh, piece, &to_world));
        let found: Vec<Card> = found.collect();
        let mut kept = vec![false; mesh.vertices.len()];
        for (piece, card) in pieces.iter().zip(found) {
            let shown = match rule {
                Some(rule) => self.rules[rule].shown(card.uv),
                None => (card.height <= HIGHEST).then_some(Shown::Grass),
            };
            match shown {
                Some(Shown::Grass) => self.grass.push(card),
                Some(Shown::Plant(species)) if species.is_low() => self.low.push((card, species)),
                Some(Shown::Plant(species)) => {
                    let rule = rule.expect("only rules know species");
                    self.trees[rule].push((card, species));
                }
                None => piece.iter().for_each(|i| kept[*i] = true),
            }
        }
        let triangles = mesh.indices.as_chunks::<3>().0.iter();
        let kept = triangles.filter(|triangle| kept[usize::from(triangle[0])]);
        kept.flatten().copied().collect()
    }
}

/// Which materials have pictures of grass. All of them have the same shader, but some tracks also use it for bushes,
/// hedges and forests. Those are higher.
fn grass_materials(kn5: &Kn5) -> Vec<bool> {
    const HIGHEST: f32 = 0.6;
    let mut heights = vec![Vec::new(); kn5.materials.len()];
    kn5.root.visit(&mut |node| {
        let Kind::Mesh(mesh) = &node.kind else { return };
        if &*kn5.materials[mesh.material].shader != "ksGrass" {
            return;
        }
        // Each triangle of a card is as high as the card.
        let triangles = mesh.indices.as_chunks::<3>().0.iter();
        heights[mesh.material].extend(triangles.map(|triangle| {
            let [a, b, c] = triangle.map(|i| mesh.vertices[usize::from(i)].position.y);
            a.max(b).max(c) - a.min(b).min(c)
        }));
    });
    let is_low = |mut heights: Vec<f32>| {
        heights.sort_unstable_by(f32::total_cmp);
        let middle = heights.get(heights.len() / 2);
        middle.is_some_and(|height| *height <= HIGHEST)
    };
    heights.into_iter().map(is_low).collect()
}

/// The file of a material's main texture.
fn picture<'a>(kn5: &Kn5<'a>, material: &Material) -> Option<&'a [u8]> {
    let name = material.texture("txDiffuse")?;
    let mut textures = kn5.textures.iter();
    let texture = textures.find(|texture| texture.name.eq_ignore_ascii_case(name))?;
    Some(texture.data)
}

impl<'a> Builder<'a> {
    /// `fallback` is for textures that the file does not have.
    fn add(
        &mut self,
        kn5: &Kn5<'a>,
        transform: Mat4,
        fallback: &[kn5::Texture<'a>],
        replacements: &'a HashMap<String, Vec<u8>>,
    ) {
        let mut textures = HashMap::new();
        for (origin, list) in [(0, fallback), (self.number, &kn5.textures)] {
            let list = list.iter().map(|texture| {
                let file = (Origin::Model(origin), texture.data);
                (texture.name.to_lowercase(), file)
            });
            textures.extend(list);
        }
        for (name, data) in replacements {
            textures.insert(name.clone(), (Origin::Skin, &**data));
        }
        let mut textures = Textures {
            files: textures,
            loaded: HashMap::new(),
        };

        self.replaced.clear();
        let first_material = self.model.materials.len();
        let grass = match self.cards {
            Some(_) => grass_materials(kn5),
            None => vec![false; kn5.materials.len()],
        };
        for (material, is_grass) in kn5.materials.iter().zip(grass) {
            let rules = self.cards.as_ref().map_or(&[][..], |cards| cards.rules);
            // Pictures of plants have holes, and no other textures need to be looked at.
            let has_holes =
                material.alpha_test || matches!(&*material.shader, "ksTree" | "ksGrass");
            let picture = picture(kn5, material).filter(|_| has_holes && !rules.is_empty());
            let hash = picture.map(texture_hash);
            let rule = rules
                .iter()
                .position(|rule| rule.is_for(&material.name, hash));
            self.replaced.push(match rule {
                Some(rule) => Replaced::Plants(rule),
                None if is_grass => Replaced::Grass,
                None => {
                    let rules = self
                        .cards
                        .as_ref()
                        .map_or(&[][..], |cards| cards.rail_rules);
                    let rule = rules.iter().position(|rule| rule.has(&material.name));
                    rule.map_or(Replaced::None, Replaced::Rail)
                }
            });
            let material = self.material(material, &mut textures);
            self.model.materials.push(material);
        }
        let root = self.model.nodes.len();
        self.model.nodes.push(scene::Node {
            name: kn5.root.name.clone(),
            parent: None,
            transform,
        });
        self.node(&kn5.root, root, first_material, false);
    }

    fn node(&mut self, node: &Node, parent: usize, first_material: usize, hidden: bool) {
        if node.name.starts_with("AC_PIT_")
            && let Kind::Transform(transform) = &node.kind
        {
            let place = transform.w_axis.truncate();
            self.pits
                .push(self.to_world(parent).transform_point3(place));
        }
        // The game shows some of them when it is their turn. It does so with the simpler models too, but we do not.
        let may_come = self.is_car && self.number == 0;
        if !node.active && !may_come || MARKERS.iter().any(|marker| node.name.starts_with(marker)) {
            return;
        }
        let hidden = hidden || !node.active || self.simple.contains(&(&node.name, true));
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
                let hidden = hidden || !mesh.visible;
                if (!hidden || may_come) && mesh.renderable && !mesh.indices.is_empty() {
                    self.mesh(&node.name, mesh, parent, first_material, hidden);
                }
                parent
            }
        };
        for child in &node.children {
            self.node(child, parent, first_material, hidden);
        }
    }

    fn to_world(&self, node: usize) -> Mat4 {
        let mut to_world = Mat4::IDENTITY;
        let mut at = Some(node);
        while let Some(node) = at {
            to_world = self.model.nodes[node].transform * to_world;
            at = self.model.nodes[node].parent;
        }
        to_world
    }

    /// The material that a mesh has, or one like it if the mesh is a lamp.
    fn material_of(&mut self, name: &str, material: usize) -> usize {
        let lens = lamps::lens(name).filter(|_| self.is_car);
        let Some(lens) = lens else {
            return material;
        };
        let materials = &mut self.model.materials;
        *self.lenses.entry((material, lens)).or_insert_with(|| {
            materials.push(scene::Material {
                lens: Some(lens),
                ..materials[material]
            });
            materials.len() - 1
        })
    }

    fn mesh(&mut self, name: &str, mesh: &Mesh, node: usize, first_material: usize, hidden: bool) {
        let to_world = self.to_world(node);
        let material = self.material_of(name, first_material + mesh.material);
        let model = &mut self.model;
        let mut indices = Cow::Borrowed(&mesh.indices);
        if let Some(cards) = &mut self.cards {
            let to_world = |place| to_world.transform_point3(place);
            match self.replaced[mesh.material] {
                kind @ (Replaced::Grass | Replaced::Plants(_)) => {
                    let rule = match kind {
                        Replaced::Plants(rule) => Some(rule),
                        _ => None,
                    };
                    indices = Cow::Owned(cards.take(mesh, rule, to_world));
                    if indices.is_empty() {
                        return;
                    }
                }
                Replaced::Rail(rule) => {
                    let distances = (mesh.lod_in, mesh.lod_out);
                    match cards.rail_rules[rule].version(distances) {
                        Some(Version::Near) => {
                            cards.rails.extend(rails::strips(mesh, to_world));
                            return;
                        }
                        Some(Version::Far) => return,
                        None => {}
                    }
                }
                Replaced::None => {}
            }
        }
        self.mesh_names.push(name.into());
        model.meshes.push(scene::Mesh {
            hidden,
            node,
            material,
            first_index: model.indices.len() as u32,
            index_count: indices.len() as u32,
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
        model.indices.extend(indices.iter().copied().map(u32::from));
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
        // Paint on the road has the bumps of the asphalt below it.
        let repeated = shader.ends_with("_UVMult") && value("normalMult") > 0.0;
        // Finer bumps on top of the others: the grain of asphalt and of gravel.
        let (detail_normal, detail_normal_scale) = if shader.starts_with("ksMultilayer") {
            let scale = material.property("detailNMMult");
            ("txDetailNM", scale.map_or(Vec2::ZERO, |p| p.vec2.into()))
        } else if repeated {
            ("txNormal", Vec2::splat(value("normalMult")))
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
            normal_map: if dents || repeated {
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
        // Only what is on the ground needs it.
        let layered = (result.layers.as_ref()).map(|layers| layers.projection == Projection::Top);
        let mean = (layered.unwrap_or(surface != Surface::Opaque) || shader == "ksPerPixel")
            .then(|| self.mean(&result))
            .flatten();
        materials::describe(material, gain, mean, &mut result);
        result
    }

    /// What the shader makes of the textures.
    fn mean(&self, material: &scene::Material) -> Option<Mean> {
        let small = |map: usize| Small::new(&self.model.textures[map]);
        let mut sum = Vec4::ONE;
        if let Some(layers) = &material.layers {
            let mask = small(layers.mask)?.plain_mean;
            sum = Vec4::ZERO;
            for (i, map) in layers.maps.iter().enumerate() {
                if let Some(map) = map {
                    sum += small(*map)?.plain_mean * mask[i];
                }
            }
        }
        let diffuse = small(material.diffuse_map?)?;
        let color = match material.surface {
            Surface::Opaque => diffuse.bright_mean(),
            // Clear parts have any colour.
            _ => diffuse.mean.truncate(),
        };
        Some(Mean {
            color: color * sum.truncate(),
            alpha: diffuse.plain_mean.w * sum.w,
        })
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
        let texture: Result<_> = match textures.files.get(&key.0) {
            Some((origin, data)) => {
                dds::parse(data).map(|texture| (*origin, Texture { color, ..texture }))
            }
            None => Err("not found".into()),
        };
        let index = match texture {
            Ok((origin, texture)) => {
                self.model.textures.push(texture);
                self.names.push(TextureName {
                    origin,
                    name: key.0.clone(),
                    color,
                });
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
    files: HashMap<String, (Origin, &'a [u8])>,
    /// Indices in the model, by the name and whether the texture is read as a colour. `None` if it
    /// cannot be used.
    loaded: HashMap<(String, bool), Option<usize>>,
}

/// With AC's files. The tests in `tests/` look at pictures of them.
#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use acvk_renderer::scene::FoliageKind;

    use super::*;

    fn magione() -> Option<Files> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/ac/content");
        if !root.is_dir() {
            eprintln!("skipped: assets/ac is empty");
            return None;
        }
        Some(Files::track(&root.join("tracks/magione"), None).unwrap())
    }

    /// The triangles of the meshes that `wanted` picks by the material's name and the distances. Nodes do not
    /// move anything on this track.
    fn triangles(model: &ModelData, wanted: impl Fn(&scene::Mesh) -> bool) -> Vec<[Vec3; 3]> {
        let meshes = model.meshes.iter().filter(|mesh| wanted(mesh));
        let corners = meshes.flat_map(|mesh| {
            let triangles = model.indices[mesh.index_range()].as_chunks::<3>().0;
            triangles.iter().map(|triangle| {
                triangle.map(|i| model.vertices[(mesh.first_vertex + i) as usize].position)
            })
        });
        corners.collect()
    }

    /// The way along a ray to the first triangle.
    fn hit(from: Vec3, way: Vec3, triangles: &[[Vec3; 3]], near: &[u32]) -> Option<f32> {
        let hits = near.iter().filter_map(|i| {
            let [a, b, c] = triangles[*i as usize];
            let normal = (b - a).cross(c - a);
            let along = (a - from).dot(normal) / way.dot(normal);
            let at = from + way * along;
            let inside = [(a, b), (b, c), (c, a)]
                .iter()
                .all(|(a, b)| (*b - *a).cross(at - *a).dot(normal) >= -1e-9);
            (along.is_finite() && along >= 0.0 && inside).then_some(along)
        });
        hits.min_by(f32::total_cmp)
    }

    #[test]
    fn models_are_listed_for_each_layout() {
        let root = std::env::temp_dir().join(format!("acvk-layouts-{}", std::process::id()));
        let track = root.join("some.track");
        std::fs::create_dir_all(&track).unwrap();
        // Neither file.
        let files = |layout| -> Vec<_> {
            let models = track_models(&track, layout).unwrap().into_iter();
            let name = |path: PathBuf| path.file_name().unwrap().to_str().unwrap().to_string();
            models.map(|(path, place)| (name(path), place)).collect()
        };
        assert_eq!(files(None), [("some.track.kn5".into(), Mat4::IDENTITY)]);

        let write = |name: &str, text: &str| std::fs::write(track.join(name), text).unwrap();
        write("models.ini", "[MODEL_0]\nFILE=all.kn5");
        write(
            "models_gp.ini",
            "[MODEL_0]\r\nFILE=1.kn5\r\n[MODEL_1]\r\nFILE=2.kn5\r\nPOSITION=1,2,3\r\n\
             ROTATION=90,0,0\r\n[DYNAMIC_OBJECT_0]\r\nFILE=3.kn5",
        );
        write("models_none.ini", "");
        write("models_out.ini", "[MODEL_0]\nFILE=..\\2.kn5");
        assert_eq!(files(None), [("all.kn5".into(), Mat4::IDENTITY)]);
        let layout = files(Some("gp"));
        let names: Vec<_> = layout.iter().map(|(name, _)| &**name).collect();
        assert_eq!(names, ["1.kn5", "2.kn5"]);
        let turned = layout[1].1.transform_point3(Vec3::Z);
        assert!(turned.distance(Vec3::new(0., 2., 3.)) < 1e-6, "{turned}");
        for bad in ["no-such", "none", "out", "", "../some.track/gp"] {
            assert!(track_models(&track, Some(bad)).is_err(), "{bad}");
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn magione_has_no_pictures_of_plants() {
        let Some(files) = magione() else { return };
        let data = files.track_with_plants(&Pictures::none()).unwrap();
        // Fewer were counted by hand, from above. Some of those are two trees that stand close.
        assert!(
            (842..950).contains(&data.trees.len()),
            "{}",
            data.trees.len()
        );
        for tree in &data.trees {
            assert!((1.0..40.0).contains(&tree.height), "{tree:?}");
        }
        let species: HashSet<_> = data.trees.iter().map(|tree| tree.species as u32).collect();
        assert_eq!(species.len(), 5);
        let count = |kind: fn(&FoliageKind) -> usize| {
            let kinds = data.model.foliage.iter().map(|foliage| kind(&foliage.kind));
            kinds.sum::<usize>()
        };
        let far = count(|kind| match kind {
            FoliageKind::Trees { seeds, .. } => seeds.len(),
            _ => 0,
        });
        let grass = count(|kind| match kind {
            FoliageKind::Grass { seeds, .. } => seeds.len(),
            _ => 0,
        });
        assert!(far > 30_000 && grass > 400_000, "{far} far, {grass} grass");

        // No mesh is left that shows them.
        let (original, _) = files.model().unwrap();
        let names: Vec<String> = files
            .kn5
            .iter()
            .flat_map(|(data, _)| Kn5::parse(data).unwrap().materials)
            .map(|material| format!("{} {}", material.shader, material.name))
            .collect();
        let pictures = |model: &ModelData| {
            let shows = |mesh: &&scene::Mesh| {
                names
                    .get(mesh.material)
                    .is_some_and(|name| name.starts_with("ksGrass") || name.contains(" Trees"))
            };
            model.meshes.iter().filter(shows).count()
        };
        assert!(pictures(&original) > 50);
        assert_eq!(pictures(&data.model), 0);
    }

    #[test]
    fn magiones_rails_are_where_the_game_has_them() {
        let Some(files) = magione() else { return };
        let (original, _) = files.model().unwrap();
        let ours = files.track_with_plants(&Pictures::none()).unwrap().model;
        let names: Vec<String> = files
            .kn5
            .iter()
            .flat_map(|(data, _)| Kn5::parse(data).unwrap().materials)
            .map(|material| material.name)
            .collect();
        let old = triangles(&original, |mesh| {
            names[mesh.material] == "guardrails" && mesh.distances == (0.0, 100.0)
        });
        let node = ours.nodes.iter().position(|node| node.name == "rails");
        let new = triangles(&ours, |mesh| Some(mesh.node) == node && mesh.cast_shadows);
        let mut cells: HashMap<(i32, i32), Vec<u32>> = HashMap::new();
        let cell = |place: Vec3| (place.x.floor() as i32, place.z.floor() as i32);
        for (i, [a, b, c]) in new.iter().enumerate() {
            let low = cell(a.min(*b).min(*c) - 0.2);
            let high = cell(a.max(*b).max(*c) + 0.2);
            for x in low.0..=high.0 {
                for z in low.1..=high.1 {
                    cells.entry((x, z)).or_default().push(i as u32);
                }
            }
        }
        let (mut good, mut bad) = (0, 0);
        for [a, b, c] in &old {
            let normal = (b - a).cross(c - a);
            let high = a.y.max(b.y).max(c.y) - a.y.min(b.y).min(c.y);
            // The crests, which stand upright. The flat backs do as well, but are as high as the rail.
            if normal.length() < 0.01 || normal.normalize().y.abs() > 0.1 || high > 0.15 {
                continue;
            }
            let normal = normal.normalize().with_y(0.0).normalize();
            for part in [0.1, 0.5, 0.9] {
                let place = a.lerp(b.lerp(*c, part), 0.5);
                let near = cells.get(&cell(place)).map_or(&[][..], |list| list);
                match hit(place + normal * 0.1, -normal, &new, near) {
                    Some(way) if (way - 0.1).abs() < 0.02 => good += 1,
                    _ => bad += 1,
                }
            }
        }
        // The rest are the ends, at about 100 places, which we bend on our own.
        assert!(good > 90_000 && bad * 20 < good, "{good} good, {bad} bad");
    }
}
