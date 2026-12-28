//! Many plants that are drawn without a model of their own: trees on the hills around a track, and the undergrowth.

use std::collections::BTreeMap;

use acvk_renderer::scene::{Foliage, FoliageKind, Leaf, ModelData, Seed};
use glam::Vec3;

use super::assets::{Pictures, needles};
use super::cards::PlacedTree;
use super::grass::root;
use super::grow::grow;
use super::impostor::LOW_STAND_IN;
use super::mesh::{leaf_foliage, leaf_material};
use super::{Random, Species};

/// How a kind of forest is drawn.
pub(crate) struct Style {
    /// Plants are culled in squares of this size, in metres.
    cell: f32,
    /// Of each plant, seen from close by.
    leaves: usize,
    /// How many different ones there are of each species.
    variants: u32,
    cast_shadows: bool,
    /// See `Foliage`.
    stand_in: f32,
    /// Of the light from around, which plants close to the ground get less of. Up to 255.
    shade: u8,
}

/// On hills around the track, hundreds of metres away. Too far for any shadow map to show them well.
pub(crate) const HILLS: Style = Style {
    cell: 80.0,
    leaves: 600,
    variants: 1,
    cast_shadows: false,
    stand_in: 1.0,
    shade: 0,
};
/// Bushes and the like, also beside the road.
const LOW: Style = Style {
    cell: 24.0,
    leaves: 0,
    variants: 4,
    cast_shadows: true,
    stand_in: LOW_STAND_IN,
    shade: 95,
};
/// The height up to which plants have so many leaves, so that these are about as large on all of them, and the size of the
/// squares in which they are culled. All plants of a square get as many leaves as the closest one needs, so those with many
/// must not share it with others.
const LOW_LEAVES: [(f32, usize, f32); 4] = [
    (0.7, 900, 16.0),
    (1.3, 2200, 10.0),
    (2.3, 5000, 6.0),
    (f32::MAX, 12000, 3.0),
];

/// Adds the undergrowth to a model in the world's space.
pub(crate) fn add_low(model: &mut ModelData, plants: &[PlacedTree], pictures: &Pictures) {
    let mut from = 0.0;
    for (to, leaves, cell) in LOW_LEAVES {
        let some = plants.iter().filter(|p| p.height > from && p.height <= to);
        let some: Vec<_> = some.copied().collect();
        add(
            model,
            &some,
            pictures,
            &Style {
                cell,
                leaves,
                ..LOW
            },
        );
        from = to;
    }
}

/// The area of all leaves is so much larger than that of the crown as seen from one side.
const COVER: f32 = 3.0;

/// A plant of 1 m height with few, large leaves, and their length.
fn sparse(species: Species, seed: u32, style: &Style) -> (Vec<Leaf>, f32) {
    let shape = species.shape();
    let mut leaves = grow(&shape, seed).leaves;
    // Nobody sees the inner ones. The list is in random order and stays so.
    let mut shades: Vec<u8> = leaves.iter().map(|leaf| leaf.sway.shade).collect();
    shades.sort_unstable();
    let limit = shades[shades.len() * 6 / 10];
    leaves.retain(|leaf| leaf.sway.shade <= limit);
    let count = style.leaves;
    // Small plants may have too few of them. More grow beside them.
    let mut random = Random::new(seed);
    let grown = leaves.len();
    for i in grown..count {
        let mut leaf = leaves[i % grown];
        leaf.position += random.in_ball() * 0.05 * shape.height;
        leaves.push(leaf);
    }
    leaves.truncate(count);
    // The crown's area as seen from the side, of a plant of 1 m.
    let crown = shape.crown.windows(2);
    let crown: f32 = crown.map(|p| (p[1].0 - p[0].0) * (p[0].1 + p[1].1)).sum();
    // A leaf's shape fills about 0.55 of the box around it, and is seen at an angle.
    let width = shape.leaf_width.max(0.6);
    let size = (COVER * crown / (leaves.len() as f32 * 0.55 * 0.6 * width)).sqrt();
    for leaf in &mut leaves {
        leaf.position /= shape.height;
        leaf.along = leaf.along.normalize_or(Vec3::Y) * size;
        // Half inside of the crown.
        leaf.position -= leaf.along * 0.5;
        // More so at the foot.
        let low = f32::from(style.shade) * (1.3 - 0.8 * leaf.position.y.clamp(0.0, 1.0));
        leaf.sway.shade = leaf.sway.shade.saturating_add(low as u8);
    }
    (leaves, size)
}

/// Adds plants to a model in the world's space.
pub(crate) fn add(model: &mut ModelData, trees: &[PlacedTree], pictures: &Pictures, style: &Style) {
    if trees.is_empty() {
        return;
    }
    let node = root(model);
    let mut cells: BTreeMap<(Species, i32, i32), Vec<usize>> = BTreeMap::new();
    for (i, tree) in trees.iter().enumerate() {
        let cell = (tree.place / style.cell).floor().as_ivec3();
        let cell = (tree.species, cell.x, cell.z);
        cells.entry(cell).or_default().push(i);
    }
    let mut known = BTreeMap::new();
    let mut random = Random::new(1);
    for ((species, ..), members) in &cells {
        let (source, count, size, material) = *known.entry(*species).or_insert_with(|| {
            let source = model.leaves.len() as u32;
            let mut size = 0.0;
            let mut count = 0;
            for variant in 0..style.variants {
                let (leaves, length) = sparse(*species, variant + 1, style);
                size = length;
                count = leaves.len() as u32;
                model.leaves.extend(leaves);
            }
            model.textures.push(if species.is_conifer() {
                needles()
            } else {
                pictures.leaves()
            });
            let material = leaf_material(*species, model.textures.len() - 1);
            model.materials.push(material);
            (source, count, size, model.materials.len() - 1)
        });
        let foliage = leaf_foliage(*species);
        let radius = species.shape().crown.iter().map(|part| part.1);
        let radius = radius.fold(0.5, f32::max) + 0.1;
        for members in members.chunks(65536 / count as usize) {
            let first = model.seeds.len() as u32;
            let mut corners = (Vec3::MAX, Vec3::MIN);
            for tree in members.iter().map(|i| &trees[*i]) {
                let wide = Vec3::new(radius, 0.1, radius) * tree.height;
                corners.0 = corners.0.min(tree.place - wide);
                corners.1 = corners.1.max(tree.place + wide.with_y(1.1 * tree.height));
                let turned = random.between(0.0, std::f32::consts::TAU);
                let variant = match style.variants {
                    1 => 0,
                    many => (random.next() * many as f32) as u32,
                };
                model.seeds.push(Seed {
                    position: tree.place,
                    height: tree.height,
                    normal: Vec3::Y,
                    turned,
                    uv: glam::Vec2::ZERO,
                    source: source + variant * count,
                    unused: 0,
                });
            }
            model.foliage.push(Foliage {
                node,
                material,
                kind: FoliageKind::Trees {
                    seeds: first..first + members.len() as u32,
                    leaves: count,
                },
                corners,
                // For a tree of 1 m.
                size,
                width: foliage.width.max(0.6),
                cast_shadows: style.cast_shadows,
                stand_in: style.stand_in,
                ..foliage
            });
        }
    }
}
