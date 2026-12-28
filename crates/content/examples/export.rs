//! Writes what `render` would draw to plain files, for scripts/reference.py to render with a path tracer.
//! The output is made from Assetto Corsa's files, so it must stay in `out/`.
//!
//!     export out/reference-scene --track <directory> --car <directory> --eye 3,1.5,4 --sun 0.4,0.6,0.3

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use acvk_content::Result;
use acvk_content::models::Files;
use acvk_content::plants::Pictures;
use acvk_content::world::grow_trees;
use acvk_renderer::ash::vk::Format;
use acvk_renderer::glam::{EulerRot, Mat4, Quat, Vec2, Vec3};
use acvk_renderer::scene::{
    Foliage, FoliageKind, Leaf, Material, ModelData, Projection, Seed, Surface, Texture,
};

// The same sky as the renderer's.
#[allow(dead_code)]
#[path = "../../renderer/src/atmosphere.rs"]
mod atmosphere;
use atmosphere::{HAZE_HEIGHT, SkyLight, haze_loss};

const HAZE: f32 = 1.5e-4;
const GRASS_REACH: f32 = 100.0;
/// Width and height of the picture of the sky.
const SKY: (usize, usize) = (2048, 1024);

fn vector(text: &str) -> Result<Vec3> {
    let numbers: std::result::Result<Vec<f32>, _> = text.split(',').map(str::parse).collect();
    <[f32; 3]>::try_from(numbers?)
        .map(Vec3::from)
        .map_err(|_| format!("{text} is not x,y,z").into())
}

/// As in scene.glsl.
fn random(seed: u32) -> f32 {
    let seed = seed.wrapping_mul(747_796_405).wrapping_add(2_891_336_453);
    let seed = ((seed >> ((seed >> 28) + 4)) ^ seed).wrapping_mul(277_803_737);
    ((seed >> 22) ^ seed) as f32 / 4_294_967_295.0
}

fn smoothstep(low: f32, high: f32, x: f32) -> f32 {
    let t = ((x - low) / (high - low)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Triangles in a space of their own.
#[derive(Default)]
struct Shape {
    places: Vec<Vec3>,
    normals: Vec<Vec3>,
    uvs: Vec<Vec2>,
    /// Factors for the colour.
    tints: Vec<Vec3>,
    indices: Vec<u32>,
    /// Of each triangle.
    materials: Vec<u32>,
}

struct Scene {
    directory: PathBuf,
    /// Lines of the JSON file.
    materials: Vec<String>,
    objects: Vec<String>,
    /// Object, matrix, tint.
    instances: Vec<f32>,
}

fn bytes<T: Copy>(values: &[T]) -> &[u8] {
    // Only for numbers and vectors of them, which have no padding.
    unsafe { std::slice::from_raw_parts(values.as_ptr().cast(), size_of_val(values)) }
}

impl Scene {
    fn texture(&self, name: &str, texture: &Texture) -> Result<()> {
        let format = match texture.format {
            Format::R8G8B8A8_UNORM => 28,
            Format::B8G8R8A8_UNORM => 87,
            Format::BC1_RGBA_UNORM_BLOCK => 71,
            Format::BC2_UNORM_BLOCK => 74,
            Format::BC3_UNORM_BLOCK => 77,
            Format::BC4_UNORM_BLOCK => 80,
            Format::BC5_UNORM_BLOCK => 83,
            Format::BC7_UNORM_BLOCK => 98,
            other => return Err(format!("{name}: {other:?}").into()),
        };
        let level = &texture.levels[0];
        let mut header = vec![0_u32; 37];
        header[0] = u32::from_le_bytes(*b"DDS ");
        header[1] = 124;
        header[2] = 0x8_1007;
        header[3] = texture.height;
        header[4] = texture.width;
        header[5] = level.len() as u32;
        header[7] = 1;
        header[19] = 32;
        header[20] = 4;
        header[21] = u32::from_le_bytes(*b"DX10");
        header[27] = 0x1000;
        header[32] = format;
        header[33] = 3;
        header[35] = 1;
        let mut file = bytes(&header).to_vec();
        file.extend_from_slice(level);
        std::fs::write(self.directory.join(name), file)?;
        Ok(())
    }

    /// Returns the number of the model's first material.
    fn add_materials(&mut self, model: &ModelData, name: &str) -> Result<u32> {
        let first = self.materials.len() as u32;
        let file = |map: usize| format!("{name}-{map}.dds");
        for (i, texture) in model.textures.iter().enumerate() {
            self.texture(&file(i), texture)?;
        }
        let map = |map: Option<usize>| {
            map.map_or("null".into(), |map| {
                let color = model.textures[map].color;
                format!("{{\"file\":\"{}\",\"color\":{color}}}", file(map))
            })
        };
        for m in &model.materials {
            let mut line = String::new();
            let surface = match m.surface {
                Surface::Opaque => "opaque",
                Surface::AlphaTest => "cut",
                Surface::Blend => "blend",
            };
            write!(
                line,
                "{{\"surface\":\"{surface}\",\"alpha_ref\":{},\"diffuse\":{},\"normal\":{},\"detail\":{},\
                 \"detail_scale\":{},\"detail_normal\":{},\"detail_normal_scale\":[{},{}],\"shine\":{},\
                 \"color\":{},\"metallic\":{},\"metal_gain\":{},\"roughness\":{},\"gloss\":{},\"reflectance\":{},\
                 \"coat\":{},\"coat_roughness\":{},\"translucency\":{},\"foliage\":{},\"glass\":{},\
                 \"emissive\":{}",
                m.alpha_ref,
                map(m.diffuse_map),
                map(m.normal_map),
                map(m.detail_map),
                m.detail_scale,
                map(m.detail_normal_map),
                m.detail_normal_scale.x,
                m.detail_normal_scale.y,
                map(m.shine_map),
                m.color,
                m.metallic,
                m.metal_gain,
                m.roughness,
                m.gloss,
                m.reflectance,
                m.coat,
                m.coat_roughness,
                m.translucency,
                m.foliage,
                m.glass,
                m.emissive,
            )?;
            if let Some(layers) = &m.layers {
                let maps: Vec<_> = layers.maps.iter().map(|m| map(*m)).collect();
                let scales = layers.scales.map(|s| format!("[{},{}]", s.x, s.y));
                write!(
                    line,
                    ",\"layers\":{{\"mask\":{},\"maps\":[{}],\"scales\":[{}],\"top\":{}}}",
                    map(Some(layers.mask)),
                    maps.join(","),
                    scales.join(","),
                    layers.projection == Projection::Top
                )?;
            }
            line.push('}');
            self.materials.push(line);
        }
        Ok(first)
    }

    /// Returns the object's number, or none if there is nothing in it.
    fn add_shape(&mut self, name: &str, shape: &Shape, shadows: bool) -> Result<Option<usize>> {
        if shape.indices.is_empty() {
            return Ok(None);
        }
        let mut data = Vec::new();
        data.extend_from_slice(bytes(&shape.places));
        data.extend_from_slice(bytes(&shape.normals));
        data.extend_from_slice(bytes(&shape.uvs));
        data.extend_from_slice(bytes(&shape.tints));
        data.extend_from_slice(bytes(&shape.indices));
        data.extend_from_slice(bytes(&shape.materials));
        std::fs::write(self.directory.join(format!("{name}.bin")), data)?;
        self.objects.push(format!(
            "{{\"name\":\"{name}\",\"vertices\":{},\"triangles\":{},\"shadows\":{shadows}}}",
            shape.places.len(),
            shape.materials.len()
        ));
        println!("{name}: {} triangles", shape.materials.len());
        Ok(Some(self.objects.len() - 1))
    }

    fn place(&mut self, object: Option<usize>, matrix: Mat4, tint: Vec3) {
        let Some(object) = object else { return };
        self.instances.push(object as f32);
        self.instances.extend(matrix.transpose().to_cols_array());
        self.instances.extend(tint.to_array());
    }
}

/// The meshes of a model as they are for this camera, those that throw shadows and those that do not.
fn meshes(model: &ModelData, eye: Option<Vec3>, root: Mat4, first_material: u32) -> [Shape; 2] {
    let mut world: Vec<Mat4> = Vec::new();
    for node in &model.nodes {
        let parent = node.parent.map_or(root, |parent| world[parent]);
        world.push(parent * node.transform);
    }
    let mut shapes = [Shape::default(), Shape::default()];
    for mesh in &model.meshes {
        let matrix = world[mesh.node];
        let used = &model.indices[mesh.index_range()];
        let vertices = &model.vertices[mesh.first_vertex as usize..];
        let places = used
            .iter()
            .map(|i| matrix.transform_point3(vertices[*i as usize].position));
        let (low, high) = places.fold((Vec3::MAX, Vec3::MIN), |(low, high), p| {
            (low.min(p), high.max(p))
        });
        let far = eye.map_or(0.0, |eye| eye.distance((low + high) / 2.0));
        // Such as panes that are shattered after a crash.
        if mesh.hidden || !(mesh.distances.0 <= far && far < mesh.distances.1) {
            continue;
        }
        let shape = &mut shapes[usize::from(!mesh.cast_shadows)];
        let mut known = BTreeMap::new();
        for corners in used.as_chunks::<3>().0 {
            for i in corners {
                let index = *known.entry(*i).or_insert_with(|| {
                    let vertex = &vertices[*i as usize];
                    shape.places.push(matrix.transform_point3(vertex.position));
                    let normal = matrix.transform_vector3(vertex.normal);
                    shape.normals.push(normal.normalize_or(Vec3::Y));
                    shape.uvs.push(vertex.uv);
                    shape.tints.push(Vec3::ONE);
                    shape.places.len() as u32 - 1
                });
                shape.indices.push(index);
            }
            shape.materials.push(first_material + mesh.material as u32);
        }
    }
    shapes
}

/// As in foliage.vert, without wind and at full detail.
fn add_leaves(shape: &mut Shape, foliage: &Foliage, leaves: &[Leaf], material: u32) {
    const CORNERS: [(f32, f32); 6] = [
        (0.0, 0.0),
        (-1.0, 0.36),
        (1.0, 0.36),
        (-0.72, 0.72),
        (0.72, 0.72),
        (0.0, 1.0),
    ];
    const TRIANGLES: [u32; 12] = [0, 2, 4, 0, 4, 5, 0, 5, 3, 0, 3, 1];
    for (number, leaf) in leaves.iter().enumerate() {
        let first = shape.places.len() as u32;
        let reach = leaf.along.length();
        let along = leaf.along / reach.max(1e-6);
        let side = along.cross(leaf.up);
        let half_width = 0.5 * foliage.width * reach;
        let cell = Vec2::new(
            (leaf.picture % foliage.pictures.0) as f32,
            (leaf.picture / foliage.pictures.0) as f32,
        );
        let pictures = Vec2::new(foliage.pictures.0 as f32, foliage.pictures.1 as f32);
        for (x, y) in CORNERS {
            shape.places.push(
                leaf.position
                    + along * (y * reach)
                    + side * (x * half_width)
                    + leaf.up * (x.abs() * leaf.fold * half_width),
            );
            shape.normals.push(leaf.up);
            let uv = Vec2::new(0.5 + 0.36 * x, 0.92 - 0.84 * y);
            shape.uvs.push((cell + uv) / pictures);
            let bright = 0.8 + 0.4 * random(number as u32 + 5);
            shape.tints.push(foliage.tint * bright);
        }
        shape.indices.extend(TRIANGLES.map(|i| first + i));
        shape.materials.extend([material; 4]);
    }
}

/// As in foliage.vert, without wind: far away there are fewer and wider blades. They have the ground's texture.
/// `pixels` is the size of 1 m in the picture at a distance of 1 m.
fn add_grass(shape: &mut Shape, foliage: &Foliage, range: (&[Seed], u32), eye: Vec3, pixels: f32) {
    /// As thin as the renderer draws them, in pixels.
    const THINNEST: f32 = 0.3 * 5.0;
    let (seeds, blades) = range;
    const TRIANGLES: [u32; 15] = [0, 1, 2, 2, 1, 3, 2, 3, 4, 4, 3, 5, 4, 5, 6];
    for (i, seed) in seeds.iter().enumerate() {
        let far = seed.position.distance(eye);
        let fade = 1.0 - smoothstep(0.55, 1.0, far / GRASS_REACH);
        if fade <= 0.0 {
            continue;
        }
        let pixels = foliage.size * pixels / far.max(0.5);
        let share = pixels / THINNEST * (1.0 - 0.7 * smoothstep(0.1, 0.7, far / GRASS_REACH));
        for blade in 0..blades {
            let rank = (blade as f32 + 0.5) / blades as f32;
            let grown = ((share - rank) / (0.15 * share)).clamp(0.0, 1.0);
            let width = foliage.size * grown * (THINNEST / pixels).max(1.0);
            if grown <= 0.0 {
                break;
            }
            let number = (seed.position.x.to_bits() ^ seed.position.z.to_bits().rotate_left(9))
                .wrapping_add(i as u32)
                .wrapping_mul(256)
                .wrapping_add(blade);
            let one = |k: u32| random(number.wrapping_add(k << 28));
            let (sin, cos) = (std::f32::consts::TAU * one(0)).sin_cos();
            let out = seed.turned * one(1).sqrt();
            let mut root = Vec3::new(cos * out, 0.0, sin * out);
            root.y -= (root.x * seed.normal.x + root.z * seed.normal.z) / seed.normal.y.max(0.5);
            root += seed.position;
            let height = seed.height * (0.45 + 0.55 * one(2)) * fade;
            let (sin, cos) = (std::f32::consts::TAU * one(3)).sin_cos();
            let across = Vec3::new(cos, 0.0, sin);
            let (sin, cos) = (std::f32::consts::TAU * one(4)).sin_cos();
            let lean = Vec3::new(cos, 0.0, sin) * (0.15 + 0.75 * one(5));
            let bright = 0.75 + 0.5 * one(6);
            let warm = one(7).powi(3);
            let hue = Vec3::new(0.9, 1.05, 0.8).lerp(Vec3::new(1.2, 1.05, 0.85), warm);
            let first = shape.places.len() as u32;
            for corner in 0..7 {
                let up = [0.0, 0.0, 0.4, 0.4, 0.75, 0.75, 1.0][corner];
                let side = [-1.0, 1.0, -1.0, 1.0, -1.0, 1.0, 0.0][corner];
                shape.places.push(
                    root + Vec3::Y * (height * up * (1.0 - 0.25 * up * lean.length_squared()))
                        + lean * (height * up * up)
                        + across * (side * 0.5 * width * (1.0 - 0.45 * up)),
                );
                let normal = across.cross(Vec3::Y + lean).normalize();
                shape.normals.push(normal);
                shape.uvs.push(seed.uv);
                shape.tints.push(foliage.tint * bright * hue);
            }
            shape.indices.extend(TRIANGLES.map(|i| first + i));
            shape.materials.extend([seed.source; 5]);
        }
    }
}

fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let directory = PathBuf::from(args.next().ok_or("no output directory")?);
    std::fs::create_dir_all(&directory)?;
    let (mut car, mut track, mut skin) = (None, None, None);
    let mut layout: Option<String> = None;
    let (mut eye, mut target, mut at) = (Vec3::new(3., 1.5, 4.), Vec3::Y * 0.6, Vec3::ZERO);
    let (mut fov, mut heading) = (45.0_f32, 0.0_f32);
    let mut sun = Vec3::new(0.4, 0.6, 0.3);
    while let Some(name) = args.next() {
        let value = args.next().ok_or_else(|| format!("{name} needs a value"))?;
        match &*name {
            "--car" => car = Some(value),
            "--layout" => layout = Some(value),
            "--skin" => skin = Some(value),
            "--track" => track = Some(value),
            "--eye" => eye = vector(&value)?,
            "--target" => target = vector(&value)?,
            "--fov" => fov = value.parse()?,
            "--at" => at = vector(&value)?,
            "--heading" => heading = value.parse()?,
            "--sun" => sun = vector(&value)?.normalize(),
            _ => return Err(format!("unknown option {name}").into()),
        }
    }
    let mut scene = Scene {
        directory,
        materials: Vec::new(),
        objects: Vec::new(),
        instances: Vec::new(),
    };

    if let Some(track) = &track {
        let files = Files::track(Path::new(track), layout.as_deref())?;
        let pictures = Pictures::load();
        let data = files.track_with_plants(&pictures)?;
        let model = &data.model;
        let first = scene.add_materials(model, "track")?;
        for (i, shape) in meshes(model, Some(eye), Mat4::IDENTITY, first)
            .iter()
            .enumerate()
        {
            let object = scene.add_shape(&format!("track-{i}"), shape, i == 0)?;
            scene.place(object, Mat4::IDENTITY, Vec3::ONE);
        }
        // Grass has the ground's colours but the light of leaves.
        let ground = scene.materials.len() as u32;
        let copies: Vec<_> = model.materials.iter().enumerate().collect();
        let blades = model
            .foliage
            .iter()
            .find(|f| matches!(f.kind, FoliageKind::Grass { .. }));
        let look = blades.map_or(Material::WHITE, |f| model.materials[f.material]);
        for (i, _) in copies {
            let line = scene.materials[first as usize + i].clone();
            let line = line.trim_end_matches('}').to_string();
            // The later values win.
            let ends = if model.materials[i].layers.is_some() {
                "}}"
            } else {
                "}"
            };
            scene.materials.push(format!(
                "{line}{},\"surface\":\"opaque\",\"translucency\":{},\"roughness\":{},\"reflectance\":{},\
                 \"foliage\":true,\"coat\":0,\"metallic\":0}}",
                &ends[1..],
                look.translucency,
                look.roughness,
                look.reflectance
            ));
        }
        // For a picture 720 pixels high.
        let pixels = 360.0 / (fov.to_radians() / 2.0).tan();
        let mut grass = Shape::default();
        let mut forest: BTreeMap<u32, Option<usize>> = BTreeMap::new();
        for foliage in &model.foliage {
            match &foliage.kind {
                FoliageKind::Grass { seeds, blades } => {
                    let seeds = &model.seeds[seeds.start as usize..seeds.end as usize];
                    add_grass(&mut grass, foliage, (seeds, *blades), eye, pixels);
                }
                FoliageKind::Trees { seeds, leaves } => {
                    for seed in &model.seeds[seeds.start as usize..seeds.end as usize] {
                        if let std::collections::btree_map::Entry::Vacant(entry) =
                            forest.entry(seed.source)
                        {
                            let mut shape = Shape::default();
                            let source = seed.source as usize;
                            let leaves = &model.leaves[source..source + *leaves as usize];
                            let material = first + foliage.material as u32;
                            add_leaves(&mut shape, foliage, leaves, material);
                            let name = format!("forest-{source}");
                            entry.insert(scene.add_shape(&name, &shape, true)?);
                        }
                        let matrix = Mat4::from_scale_rotation_translation(
                            Vec3::splat(seed.height),
                            Quat::from_euler(EulerRot::YXZ, seed.turned, 0.0, 0.0),
                            seed.position,
                        );
                        let tint = tree_tint(seed.position);
                        scene.place(forest[&seed.source], matrix, tint);
                    }
                }
                FoliageKind::Leaves(_) | FoliageKind::Impostors { .. } => {
                    return Err("unexpected plants in a track".into());
                }
            }
        }
        grass.materials.iter_mut().for_each(|m| *m += ground);
        let object = scene.add_shape("grass", &grass, true)?;
        scene.place(object, Mat4::IDENTITY, Vec3::ONE);

        for (i, grown) in grow_trees(&data, &pictures).iter().enumerate() {
            let tree = &grown.model;
            let first = scene.add_materials(tree, &format!("tree-{i}"))?;
            let [mut shape, _] = meshes(tree, None, Mat4::IDENTITY, first);
            for foliage in &tree.foliage {
                let FoliageKind::Leaves(range) = &foliage.kind else {
                    continue;
                };
                let leaves = &tree.leaves[range.start as usize..range.end as usize];
                add_leaves(&mut shape, foliage, leaves, first + foliage.material as u32);
            }
            let object = scene.add_shape(&format!("tree-{i}"), &shape, true)?;
            for root in &grown.roots {
                scene.place(object, *root, tree_tint(root.w_axis.truncate()));
            }
        }
    }
    if let Some(car) = &car {
        let files = Files::car(Path::new(car), skin.as_deref())?;
        let (model, _) = files.model()?;
        let first = scene.add_materials(&model, "car")?;
        let place = Mat4::from_translation(at) * Mat4::from_rotation_y(heading.to_radians());
        for (i, shape) in meshes(&model, Some(eye), place, first).iter().enumerate() {
            let object = scene.add_shape(&format!("car-{i}"), shape, i == 0)?;
            scene.place(object, Mat4::IDENTITY, Vec3::ONE);
        }
    }

    // Blender's axes are x, -z and y. Its pictures start at the lower left.
    let sky = SkyLight::new(sun, HAZE, 0.0);
    let mut picture = Vec::with_capacity(SKY.0 * SKY.1 * 4);
    for y in 0..SKY.1 {
        let (up, level) =
            (((y as f32 + 0.5) / SKY.1 as f32 - 0.5) * std::f32::consts::PI).sin_cos();
        for x in 0..SKY.0 {
            let around = -((x as f32 + 0.5) / SKY.0 as f32 - 0.5) * std::f32::consts::TAU;
            let direction = Vec3::new(level * around.cos(), up, -level * around.sin());
            picture.extend(sky.light(direction).extend(1.0).to_array());
        }
    }
    std::fs::write(scene.directory.join("sky.bin"), bytes(&picture))?;
    std::fs::write(
        scene.directory.join("instances.bin"),
        bytes(&scene.instances),
    )?;
    let list = |v: Vec3| format!("[{},{},{}]", v.x, v.y, v.z);
    let text = format!(
        "{{\"eye\":{},\"target\":{},\"fov\":{fov},\"to_sun\":{},\"sun\":{},\"exposure\":{},\"haze\":{},\
         \"haze_falloff\":{},\"sky\":[{},{}],\n\"materials\":[\n{}\n],\n\"objects\":[\n{}\n]}}\n",
        list(eye),
        list(target),
        list(sun),
        list(sky.sun),
        sky.exposure(0.0),
        list(haze_loss(HAZE)),
        1e-3 / HAZE_HEIGHT,
        SKY.0,
        SKY.1,
        scene.materials.join(",\n"),
        scene.objects.join(",\n")
    );
    std::fs::write(scene.directory.join("scene.json"), text)?;
    println!("{} things", scene.instances.len() / 20);
    Ok(())
}

/// Trees are not all of the same colour.
fn tree_tint(root: Vec3) -> Vec3 {
    let tree = root.x.to_bits() ^ (root.z.to_bits() >> 3);
    let warm = random(tree) - 0.5;
    (Vec3::ONE + warm * Vec3::new(0.35, 0.0, -0.2)) * (0.85 + 0.3 * random(tree.wrapping_add(1)))
}
