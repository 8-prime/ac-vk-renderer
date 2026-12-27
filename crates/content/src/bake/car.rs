//! Finds how much of its surroundings each vertex of a car sees past the rest of the car.

use std::sync::Arc;
use std::time::Instant;

use acvk_renderer::scene::{ModelData, Surface};
use glam::{Mat4, Vec3};

use super::solid::{Builder, Solid, around, small_textures};
use super::texels::Small;
use super::{Digest, cache, parallel};

const RAYS: usize = 96;
/// Off the surface, in metres.
const START: f32 = 0.004;
/// Things further away than this do not count.
const FAR: f32 = 4.0;
/// The darkest shade. Some light gets everywhere, from one surface to the next.
const MOST: f32 = 0.75;
/// The names of nodes that turn all the time start like this. The rest of the car stands still beside
/// them, so its shade must not turn with them.
const TURNING: [&str; 2] = ["WHEEL_", "DISC_"];

/// Sets `Sway::shade` of all vertices of a car. Returns lines for a log. `name` is that of the file that
/// keeps the result.
pub fn shade(name: &str, model: &mut ModelData) -> Vec<String> {
    let start = Instant::now();
    let mut builder = Builder::default();
    let small = small_textures(model);
    builder.add_some(model, &small, &[Mat4::IDENTITY], |_| true);
    let mut digest = Digest::new();
    builder.digest(&mut digest);
    let kept = cache::load(name, &digest).filter(|shades| shades.len() == model.vertices.len());
    let known = kept.is_some();
    let mut log = Vec::new();
    let shades = kept.unwrap_or_else(|| {
        let shades = trace(model, &small, &builder.build());
        if let Err(error) = cache::store(name, &digest, &shades) {
            log.push(format!("shades of the car not kept: {error}"));
        }
        shades
    });
    for (vertex, shade) in model.vertices.iter_mut().zip(shades) {
        vertex.sway.shade = shade;
    }
    log.push(format!(
        "shades of the car {} in {} ms",
        if known { "from the cache" } else { "made" },
        start.elapsed().as_millis()
    ));
    log
}

/// For each node, the node above it or itself that turns.
fn turning(model: &ModelData) -> Vec<Option<usize>> {
    let mut found: Vec<Option<usize>> = Vec::with_capacity(model.nodes.len());
    for (i, node) in model.nodes.iter().enumerate() {
        let turns = TURNING.iter().any(|name| node.name.starts_with(name));
        let above = node.parent.and_then(|parent| found[parent]);
        found.push(above.or(turns.then_some(i)));
    }
    found
}

fn trace(model: &ModelData, small: &[Option<Arc<Small>>], all: &Solid) -> Vec<u8> {
    let turning = turning(model);
    // Each turning part alone.
    let mut parts: Vec<(usize, Solid)> = Vec::new();
    let mut nodes: Vec<Mat4> = Vec::new();
    for node in &model.nodes {
        let parent = node.parent.map_or(Mat4::IDENTITY, |parent| nodes[parent]);
        nodes.push(parent * node.transform);
    }
    let mut jobs = Vec::new();
    for mesh in &model.meshes {
        // What is clear gets its light from both sides.
        if model.materials[mesh.material].surface == Surface::Blend {
            continue;
        }
        if let Some(part) = turning[mesh.node]
            && parts.iter().all(|(known, _)| *known != part)
        {
            let mut builder = Builder::default();
            builder.add_some(model, small, &[Mat4::IDENTITY], |node| {
                turning[node] == Some(part)
            });
            parts.push((part, builder.build()));
        }
        let mut used: Vec<_> = model.indices[mesh.index_range()]
            .iter()
            .map(|i| mesh.first_vertex as usize + *i as usize)
            .collect();
        used.sort_unstable();
        used.dedup();
        jobs.extend(used.into_iter().map(|vertex| (vertex, mesh.node)));
    }
    let results = parallel(jobs.len(), 1 << 10, |range| {
        let shade = |i: usize| {
            let (vertex, node) = jobs[i];
            let part = parts.iter().find(|(part, _)| turning[node] == Some(*part));
            let solid = part.map_or(all, |(_, solid)| solid);
            let to_world = nodes[node];
            let normal = model.vertices[vertex].normal;
            let normal = to_world.transform_vector3(normal).normalize_or(Vec3::Y);
            let from = to_world.transform_point3(model.vertices[vertex].position) + normal * START;
            let blocked = around(normal, RAYS)
                .enumerate()
                .filter(|(j, way)| solid.blocked(from, *way, FAR, (i * RAYS + j) as u32));
            (
                vertex,
                (blocked.count() as f32 / RAYS as f32 * MOST * 255.0) as u8,
            )
        };
        range.map(shade).collect::<Vec<_>>()
    });
    let mut shades = vec![0; model.vertices.len()];
    for (vertex, shade) in results.into_iter().flatten() {
        shades[vertex] = shade;
    }
    shades
}

#[cfg(test)]
mod tests {
    use acvk_renderer::scene::Node;

    use super::*;
    use crate::bake::track::tests::model;

    #[test]
    fn covered_parts_are_dark_and_wheels_do_not_know_the_body() {
        let (x, z) = (Vec3::X, Vec3::Z);
        // A floor that looks up, a lid close above it, a lone plate, and a wheel's part below the lid.
        let mut car = model(&[
            (Vec3::ZERO, x, -z, 0.3),
            (Vec3::Y * 0.3, x * 2., z * 2., 0.3),
            (Vec3::X * 10., x, -z, 0.3),
            (Vec3::Y * 0.1, x * 0.1, -z * 0.1, 0.3),
        ]);
        car.nodes.push(Node {
            name: "WHEEL_LF".into(),
            parent: Some(0),
            transform: Mat4::IDENTITY,
        });
        car.meshes[3].node = 1;
        let mut builder = Builder::default();
        builder.add(&car, &[Mat4::IDENTITY]);
        let shades = trace(&car, &[], &builder.build());
        let of = |mesh: usize| *shades[mesh * 4..][..4].iter().max().unwrap();
        assert!(of(0) > 150 && f32::from(of(0)) <= MOST * 255.0, "{}", of(0));
        assert_eq!((of(2), of(3)), (0, 0));
    }
}
