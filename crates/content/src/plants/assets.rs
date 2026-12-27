//! The textures that `scripts/setup-assets.sh` downloads. See `docs/assets.md`.

use std::borrow::Cow;
use std::env;
use std::path::PathBuf;

use acvk_renderer::ash::vk::Format;
use acvk_renderer::scene::Texture;

use crate::dds;

/// Pictures of leaves and bark. Without the files, everything has one colour.
pub struct Pictures {
    directory: Option<PathBuf>,
    leaves: Option<Vec<u8>>,
    bark: Bark,
    bark_spruce: Bark,
}

struct Bark {
    color: Option<Vec<u8>>,
    normals: Option<Vec<u8>>,
}

/// Leaves side by side, and one below the other, in `leaves.dds`.
pub(super) const LEAVES: (u32, u32) = (3, 3);

/// Looks in `$ACVK_ASSETS`, in `assets` beside the program, and where the script puts them.
pub(super) fn directory() -> Option<PathBuf> {
    let home = env::var_os("ACVK_HOME").map(PathBuf::from).or_else(|| {
        let home = PathBuf::from(env::var_os("HOME")?);
        Some(home.join(".local/share/ac-vk"))
    });
    let program = env::current_exe().ok();
    let places = [
        env::var_os("ACVK_ASSETS").map(PathBuf::from),
        program.and_then(|p| Some(p.parent()?.join("assets"))),
        home.map(|home| home.join("assets")),
    ];
    let found = |place: &PathBuf| place.join("leaves.dds").is_file();
    places.into_iter().flatten().find(found)
}

impl Pictures {
    pub fn load() -> Self {
        Self::from(directory())
    }

    /// Without any files.
    pub fn none() -> Self {
        Self::from(None)
    }

    fn from(directory: Option<PathBuf>) -> Self {
        let read = |name: &str| std::fs::read(directory.as_ref()?.join(name)).ok();
        Self {
            leaves: read("leaves.dds"),
            bark: Bark {
                color: read("bark.dds"),
                normals: read("bark-normal.dds"),
            },
            bark_spruce: Bark {
                color: read("bark-spruce.dds"),
                normals: read("bark-spruce-normal.dds"),
            },
            directory,
        }
    }

    /// Where the files are.
    pub fn directory(&self) -> Option<&PathBuf> {
        self.directory.as_ref()
    }

    pub(super) fn leaves(&self) -> Texture<'static> {
        texture(self.leaves.as_ref(), true, [96, 132, 58])
    }

    /// Colour and normals.
    pub(super) fn bark(&self, spruce: bool) -> [Texture<'static>; 2] {
        let bark = if spruce {
            &self.bark_spruce
        } else {
            &self.bark
        };
        [
            texture(bark.color.as_ref(), true, [92, 82, 70]),
            texture(bark.normals.as_ref(), false, [128, 128, 255]),
        ]
    }
}

fn texture(file: Option<&Vec<u8>>, color: bool, instead: [u8; 3]) -> Texture<'static> {
    if let Some(texture) = file.and_then(|file| dds::parse(file).ok()) {
        let levels = texture.levels.into_iter();
        return Texture {
            color,
            levels: levels.map(|level| Cow::Owned(level.into_owned())).collect(),
            ..texture
        };
    }
    let [r, g, b] = instead;
    Texture {
        format: Format::R8G8B8A8_UNORM,
        color,
        width: 1,
        height: 1,
        levels: vec![vec![r, g, b, 255].into()],
    }
}

/// A twig with needles to both sides, for all six pictures of leaves.
pub(super) fn needles() -> Texture<'static> {
    const SIZE: usize = 64;
    let mut level: Vec<[f32; 4]> = Vec::with_capacity(SIZE * SIZE);
    for y in 0..SIZE {
        for x in 0..SIZE {
            let across = (x as f32 + 0.5) / SIZE as f32 * 2.0 - 1.0;
            let side = across.abs();
            // Needles lean towards the tip, which is at the top.
            let along = y as f32 / SIZE as f32 * 14.0 + side * 5.0;
            let ridge = (along * std::f32::consts::TAU).sin() * 0.5 + 0.5;
            let color = if side < 0.07 {
                [92.0, 74.0, 46.0, 255.0]
            } else {
                let bright = 0.45 + 0.75 * ridge;
                [54.0 * bright, 76.0 * bright, 46.0 * bright, 255.0]
            };
            level.push(color);
        }
    }
    with_smaller_levels(level, SIZE, true)
}

/// Makes a texture from its largest level, which has a size that is a power of two.
pub(crate) fn with_smaller_levels(
    mut level: Vec<[f32; 4]>,
    size: usize,
    color: bool,
) -> Texture<'static> {
    let mut levels = Vec::new();
    let mut now = size;
    loop {
        let bytes = level
            .iter()
            .flat_map(|texel| texel.map(|value| value as u8));
        levels.push(bytes.collect::<Vec<u8>>().into());
        if now == 1 {
            break;
        }
        let half = now / 2;
        level = (0..half * half)
            .map(|i| {
                let (x, y) = (i % half * 2, i / half * 2);
                let four =
                    [(0, 0), (1, 0), (0, 1), (1, 1)].map(|(a, b)| level[(y + b) * now + x + a]);
                std::array::from_fn(|c| four.iter().map(|t| t[c]).sum::<f32>() / 4.0)
            })
            .collect();
        now = half;
    }
    Texture {
        format: Format::R8G8B8A8_UNORM,
        color,
        width: size as u32,
        height: size as u32,
        levels,
    }
}
