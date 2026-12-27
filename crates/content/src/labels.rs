//! Text on the displays of cars, in the game's own fonts: a picture of all letters in a row, and a list of where each
//! of them starts.

use std::borrow::Cow;
use std::collections::HashMap;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use acvk_renderer::ash::vk;
use acvk_renderer::scene::{Material, Mesh, ModelData, Node, Surface, Texture, Vertex};
use acvk_renderer::{Model, SceneRenderer};
use acvk_state::{Label, Pose, State};
use glam::{Mat4, Vec2, Vec3};

use crate::Result;
use crate::models::{is_file_name, read};
use crate::pose::places;

/// The first character of a font. The others follow in the order of ASCII.
const FIRST: u32 = 32;
/// A font has so many places where one letter ends and the next one starts.
const EDGES: usize = 96;
/// The size of a pixel in the models, in metres. It is about what displays have, as the renderer takes the length of much
/// smaller normals for 0.
const PIXEL: f32 = 2e-4;
/// Letters give off light and mirror none, but both have the same colour.
const COLOR: f32 = 0.02;

/// The fonts that displays have used so far. A font that cannot be read is `None`.
pub(crate) struct Fonts {
    directory: PathBuf,
    known: HashMap<String, Option<Arc<Font>>>,
}

struct Font {
    /// A mesh for each letter. It starts at the origin and goes along +x, and is read from the
    /// other end.
    model: Model,
    /// In pixels.
    widths: Vec<f32>,
}

/// A letter in the world, or room for one.
pub(crate) struct Letter {
    font: Arc<Font>,
    pub root: Mat4,
    pub shown: Option<(usize, Vec3)>,
}

impl Letter {
    pub fn model(&self) -> &Model {
        &self.font.model
    }
}

impl Fonts {
    /// `directory` is `content/fonts`.
    pub fn new(directory: PathBuf) -> Self {
        Self {
            directory,
            known: HashMap::new(),
        }
    }

    /// Reads those that are new. Takes some milliseconds for each.
    pub fn load(&mut self, renderer: &SceneRenderer, state: &State) {
        for label in state.poses.iter().flat_map(|pose| &pose.labels) {
            if !self.known.contains_key(&label.font) {
                let font = Font::load(renderer, &self.directory, &label.font);
                // Only the text is missing then.
                self.known
                    .insert(label.font.clone(), font.ok().map(Arc::new));
            }
        }
    }

    /// What the displays of a car say.
    pub fn letters(&self, pose: &Pose, letters: &mut Vec<Letter>) {
        if pose.labels.is_empty() {
            return;
        }
        let places = places(pose);
        for label in &pose.labels {
            let Some(Some(font)) = self.known.get(&label.font) else {
                continue;
            };
            let place = &places[label.joint];
            let above = std::iter::successors(Some(label.joint), |joint| {
                pose.skeleton.joints[*joint].parent
            });
            if place.is_finite() && above.into_iter().all(|joint| pose.shown[joint]) {
                font.write(label, place, letters);
            }
        }
    }
}

impl Font {
    fn load(renderer: &SceneRenderer, directory: &Path, name: &str) -> Result<Self> {
        if !is_file_name(name) {
            return Err(format!("{name:?} is not the name of a font").into());
        }
        let list = read(&directory.join(format!("{name}.txt")))?;
        let list = String::from_utf8_lossy(&list).into_owned();
        // Like the game, which takes what is no number for 0.
        let edges = list.lines().map(|line| line.trim().parse().unwrap_or(0.0));
        let mut edges: Vec<f32> = edges.take(EDGES).collect();
        edges.resize(EDGES, 0.0);
        let texture = picture(&read(&directory.join(format!("{name}.png")))?)?;
        let size = Vec2::new(texture.width as f32, texture.height as f32);
        let (data, widths) = letters(&edges, size, texture);
        Ok(Self {
            model: Model::new(renderer, &data)?,
            widths,
        })
    }

    fn write(self: &Arc<Self>, label: &Label, place: &Mat4, letters: &mut Vec<Letter>) {
        /// Text that gets longer by a letter or two keeps the number of letters, see `Show::None`.
        const ROOM: usize = 8;
        let start = letters.len();
        let letter = |letter: char| {
            let place = (letter as u32)
                .checked_sub(FIRST)
                .map(|place| place as usize);
            place.filter(|place| *place < self.widths.len())
        };
        let widest = self.widths.iter().copied().fold(0.0, f32::max);
        let width = |place: Option<usize>| match label.monospace {
            true => widest,
            false => place.map_or(0.0, |place| self.widths[place]),
        };
        let glow = glow(label.color);
        let all: f32 = label.text.chars().map(|text| width(letter(text))).sum();
        let mut at = all * label.spacing * label.shift;
        for text in label.text.chars() {
            let text = letter(text);
            let step = width(text) * label.spacing;
            if !label.starts_late {
                at -= step;
            }
            let shift = Mat4::from_translation(Vec3::X * at * label.size);
            letters.push(Letter {
                font: self.clone(),
                root: *place * shift * Mat4::from_scale(Vec3::splat(label.size / PIXEL)),
                shown: text.map(|text| (text, glow)),
            });
            if label.starts_late {
                at -= step;
            }
        }
        let room = (letters.len() - start).next_multiple_of(ROOM);
        letters.resize_with(start + room, || Letter {
            font: self.clone(),
            root: *place,
            shown: None,
        });
    }
}

/// See `Part::glow`.
fn glow(color: [f32; 3]) -> Vec3 {
    let color = Vec3::from(color).max(Vec3::ZERO);
    let largest = color.max_element();
    if largest <= 0.0 {
        return Vec3::ZERO;
    }
    // Displays differ less in the game's picture than their numbers do.
    let bright = 1.3 * largest / (largest + 1.0);
    (color / largest).powf(2.2) * bright / COLOR
}

fn letters<'a>(edges: &[f32], size: Vec2, texture: Texture<'a>) -> (ModelData<'a>, Vec<f32>) {
    let mut model = ModelData {
        nodes: vec![Node {
            name: "letters".into(),
            parent: None,
            transform: Mat4::IDENTITY,
        }],
        materials: vec![Material {
            surface: Surface::Blend,
            diffuse_map: Some(0),
            color: COLOR,
            roughness: 1.0,
            reflectance: 0.0,
            ..Default::default()
        }],
        textures: vec![texture],
        ..Default::default()
    };
    let mut widths = Vec::new();
    for (i, edge) in edges.windows(2).enumerate() {
        let width = ((edge[1] - edge[0]) * size.x).max(0.0);
        widths.push(width);
        let corners = [
            (0.0, 0.0, edge[1], 1.0),
            (width, 0.0, edge[0], 1.0),
            (width, size.y, edge[0], 0.0),
            (0.0, size.y, edge[1], 0.0),
        ];
        model.vertices.extend(corners.map(|(x, y, u, v)| Vertex {
            position: Vec3::new(x, y, 0.0) * PIXEL,
            normal: Vec3::NEG_Z,
            uv: Vec2::new(u, v),
            tangent: Vec3::X,
            sway: Default::default(),
        }));
        model.meshes.push(Mesh {
            node: 0,
            material: 0,
            first_index: model.indices.len() as u32,
            index_count: 6,
            first_vertex: i as u32 * 4,
            cast_shadows: false,
            distances: (0.0, f32::INFINITY),
            hidden: false,
            lods: Vec::new(),
        });
        // It is read along -x, so it faces -z.
        model.indices.extend([0, 2, 1, 0, 3, 2]);
    }
    (model, widths)
}

/// Of a PNG file, with smaller versions.
fn picture(data: &[u8]) -> Result<Texture<'static>> {
    let mut decoder = png::Decoder::new(Cursor::new(data));
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = decoder.read_info()?;
    let size = reader
        .output_buffer_size()
        .ok_or("the picture is too large")?;
    let mut pixels = vec![0; size];
    let info = reader.next_frame(&mut pixels)?;
    pixels.truncate(info.buffer_size());
    let mut pixels: Vec<u8> = match info.color_type {
        png::ColorType::Rgba => pixels,
        png::ColorType::Rgb => {
            let pixels = pixels.as_chunks::<3>().0.iter();
            pixels.flat_map(|[r, g, b]| [*r, *g, *b, 255]).collect()
        }
        other => return Err(format!("{other:?} is not supported").into()),
    };
    // Without a clear part, black is what is not written on.
    if pixels
        .as_chunks::<4>()
        .0
        .iter()
        .all(|pixel| pixel[3] == 255)
    {
        for [r, g, b, a] in pixels.as_chunks_mut::<4>().0 {
            *a = (*r).max(*g).max(*b);
            let full = |part: &mut u8| {
                *part = (u32::from(*part) * 255 / u32::from((*a).max(1))) as u8;
            };
            [r, g, b].into_iter().for_each(full);
        }
    }
    let mut levels = vec![pixels];
    let (mut width, mut height) = (info.width as usize, info.height as usize);
    while height > 1 {
        levels.push(half(&levels[levels.len() - 1], width, height));
        (width, height) = ((width / 2).max(1), height / 2);
    }
    Ok(Texture {
        format: vk::Format::R8G8B8A8_UNORM,
        color: true,
        width: info.width,
        height: info.height,
        levels: levels.into_iter().map(Cow::Owned).collect(),
    })
}

/// A picture of half the size, where clear pixels do not count for the colour.
fn half(pixels: &[u8], width: usize, height: usize) -> Vec<u8> {
    let at = |x: usize, y: usize| {
        let start = (y.min(height - 1) * width + x.min(width - 1)) * 4;
        std::array::from_fn::<f32, 4, _>(|i| f32::from(pixels[start + i]))
    };
    let mut result = Vec::with_capacity(pixels.len() / 4);
    for y in 0..(height / 2).max(1) {
        for x in 0..(width / 2).max(1) {
            let four = [(0, 0), (1, 0), (0, 1), (1, 1)].map(|(i, j)| at(2 * x + i, 2 * y + j));
            let sum = |part: usize| four.iter().map(|pixel| pixel[part] * pixel[3]).sum::<f32>();
            let alpha: f32 = four.iter().map(|pixel| pixel[3]).sum();
            let color = [0, 1, 2].map(|part| if alpha > 0.0 { sum(part) / alpha } else { 0.0 });
            result.extend(color.map(|part| part.round() as u8));
            result.push((alpha / 4.0).round() as u8);
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn letters_are_as_wide_as_the_list_says() {
        let texture = Texture {
            format: vk::Format::R8G8B8A8_UNORM,
            color: true,
            width: 100,
            height: 20,
            levels: Vec::new(),
        };
        let (model, widths) = letters(&[0.0, 0.1, 0.4], Vec2::new(100.0, 20.0), texture);
        assert_eq!((widths.len(), model.meshes.len()), (2, 2));
        assert!((widths[0] - 10.0).abs() < 1e-3 && (widths[1] - 30.0).abs() < 1e-3);
        let second = &model.vertices[4..8];
        assert!((second[1].position.x - 30.0 * PIXEL).abs() < 1e-6);
        assert!((second[2].position.y - 20.0 * PIXEL).abs() < 1e-6);
        assert_eq!((second[0].uv.x, second[1].uv.x), (0.4, 0.1));
    }

    #[test]
    fn pictures_without_a_clear_part_are_clear_where_they_are_black() {
        let mut file = Vec::new();
        let mut encoder = png::Encoder::new(&mut file, 2, 2);
        encoder.set_color(png::ColorType::Rgb);
        let mut writer = encoder.write_header().unwrap();
        writer
            .write_image_data(&[255, 255, 255, 0, 0, 0, 0, 0, 0, 0, 0, 0])
            .unwrap();
        writer.finish().unwrap();
        let texture = picture(&file).unwrap();
        assert_eq!(texture.levels[0][..8], [255, 255, 255, 255, 0, 0, 0, 0]);
        // The smaller version is as white, but covers less.
        assert_eq!(texture.levels[1][..], [255, 255, 255, 64]);
        assert!(picture(b"no picture").is_err());
    }
}
