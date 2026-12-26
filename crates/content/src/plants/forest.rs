//! Trees so far away that only their crowns matter, and that there are too many of to be objects.

use std::collections::BTreeMap;

use acvk_renderer::scene::{Foliage, FoliageKind, Leaf, ModelData, Seed};
use glam::Vec3;

use super::assets::{Pictures, needles};
use super::cards::PlacedTree;
use super::grass::root;
use super::grow::grow;
use super::mesh::{leaf_foliage, leaf_material};
use super::{Random, Species};

/// Trees are culled in squares of this size, in metres.
const CELL: f32 = 80.0;
/// Of a tree that is seen from the closest place, which is hundreds of metres away.
const LEAVES: usize = 600;
/// The area of all leaves is so much larger than that of the crown as seen from one side.
const COVER: f32 = 3.0;

/// A tree of 1 m height with few, large leaves, and their length.
fn sparse(species: Species) -> (Vec<Leaf>, f32) {
    let shape = species.shape();
    let mut leaves = grow(&shape, 1).leaves;
    // Nobody sees the inner ones. The list is in random order and stays so.
    let mut shades: Vec<u8> = leaves.iter().map(|leaf| leaf.sway.shade).collect();
    shades.sort_unstable();
    let limit = shades[shades.len() * 6 / 10];
    leaves.retain(|leaf| leaf.sway.shade <= limit);
    leaves.truncate(LEAVES);
    // The crown's area as seen from the side, of a tree of 1 m.
    let crown = shape.crown.windows(2);
    let crown: f32 = crown.map(|p| (p[1].0 - p[0].0) * (p[0].1 + p[1].1)).sum();
    // A leaf's shape fills about 0.55 of the box around it, and is seen at an angle.
    let width = shape.leaf_width.max(0.6);
    let size = (COVER * crown / (LEAVES as f32 * 0.55 * 0.6 * width)).sqrt();
    for leaf in &mut leaves {
        leaf.position /= shape.height;
        leaf.along = leaf.along.normalize_or(Vec3::Y) * size;
        // Half inside of the crown.
        leaf.position -= leaf.along * 0.5;
    }
    (leaves, size)
}

/// Adds trees to a model in the world's space.
pub(crate) fn add(model: &mut ModelData, trees: &[PlacedTree], pictures: &Pictures) {
    let node = root(model);
    let mut cells: BTreeMap<(Species, i32, i32), Vec<&PlacedTree>> = BTreeMap::new();
    for tree in trees {
        let cell = (tree.place / CELL).floor().as_ivec3();
        let cell = (tree.species, cell.x, cell.z);
        cells.entry(cell).or_default().push(tree);
    }
    let mut known = BTreeMap::new();
    let mut random = Random::new(1);
    for ((species, ..), trees) in &cells {
        let (source, count, size, material) = *known.entry(*species).or_insert_with(|| {
            let (leaves, size) = sparse(*species);
            let source = model.leaves.len() as u32;
            let count = leaves.len() as u32;
            model.leaves.extend(leaves);
            model.textures.push(if *species == Species::Spruce {
                needles()
            } else {
                pictures.leaves()
            });
            let material = leaf_material(*species, model.textures.len() - 1);
            model.materials.push(material);
            (source, count, size, model.materials.len() - 1)
        });
        let foliage = leaf_foliage(*species);
        for trees in trees.chunks(65536 / count as usize) {
            let first = model.seeds.len() as u32;
            let mut corners = (Vec3::MAX, Vec3::MIN);
            for tree in trees {
                let wide = Vec3::new(0.6, 0.1, 0.6) * tree.height;
                corners.0 = corners.0.min(tree.place - wide);
                corners.1 = corners.1.max(tree.place + wide.with_y(1.1 * tree.height));
                model.seeds.push(Seed {
                    position: tree.place,
                    height: tree.height,
                    normal: Vec3::Y,
                    turned: random.between(0.0, std::f32::consts::TAU),
                    uv: glam::Vec2::ZERO,
                    source,
                    unused: 0,
                });
            }
            model.foliage.push(Foliage {
                node,
                material,
                kind: FoliageKind::Trees {
                    seeds: first..first + trees.len() as u32,
                    leaves: count,
                },
                corners,
                // For a tree of 1 m.
                size,
                width: foliage.width.max(0.6),
                // Too far away for any shadow map to show them well.
                cast_shadows: false,
                ..foliage
            });
        }
    }
}
