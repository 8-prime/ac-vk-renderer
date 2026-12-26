//! Makes simpler versions of meshes, for when they are far away.

use std::sync::atomic::{AtomicUsize, Ordering};

use acvk_renderer::MAX_LODS;
use acvk_renderer::scene::{Lod, Mesh, ModelData, Surface, Vertex};
use glam::Vec3;
use meshopt::{SimplifyOptions, VertexDataAdapter};

/// Meshes with fewer triangles stay as they are: a draw call costs more than they do.
const FEWEST_TRIANGLES: usize = 128;
/// Metres of error for a normal that is off by 1, which is 60 degrees. With 0.1, the paint of a car
/// has visible dents at 10 m.
const NORMAL_WEIGHT: f32 = 3.0;

/// Adds simpler versions to all opaque meshes that have none. Cut-outs and glass are left alone, as
/// they consist of cards and flat panes.
///
/// The borders of a mesh stay, so there are no gaps to the meshes next to it.
pub fn add(model: &mut ModelData) {
    let jobs: Vec<usize> = (0..model.meshes.len())
        .filter(|i| {
            let mesh = &model.meshes[*i];
            mesh.lods.is_empty()
                && mesh.index_count as usize / 3 >= FEWEST_TRIANGLES
                && model.materials[mesh.material].surface == Surface::Opaque
        })
        .collect();
    let next = AtomicUsize::new(0);
    let work = || {
        let mut done = Vec::new();
        while let Some(i) = jobs.get(next.fetch_add(1, Ordering::Relaxed)) {
            done.push((*i, simplify(model, &model.meshes[*i])));
        }
        done
    };
    let threads = std::thread::available_parallelism().map_or(1, usize::from);
    let mut results: Vec<_> = std::thread::scope(|scope| {
        let workers: Vec<_> = (0..threads).map(|_| scope.spawn(work)).collect();
        let results = workers.into_iter().map(|worker| worker.join());
        results
            .flat_map(|result| result.expect("the simplifier does not panic"))
            .collect()
    });
    // The same model in every run.
    results.sort_by_key(|(i, _)| *i);
    for (i, versions) in results {
        for (indices, error) in versions {
            model.meshes[i].lods.push(Lod {
                first_index: model.indices.len() as u32,
                index_count: indices.len() as u32,
                error,
            });
            model.indices.extend(indices);
        }
    }
}

/// Index lists and errors, from fine to coarse. Each has about half the triangles of the one before.
fn simplify(model: &ModelData, mesh: &Mesh) -> Vec<(Vec<u32>, f32)> {
    let full = &model.indices[mesh.index_range()];
    let Some(last) = full.iter().max() else {
        return Vec::new();
    };
    let first = mesh.first_vertex as usize;
    let vertices = &model.vertices[first..=first + *last as usize];
    let positions: Vec<u8> = vertices
        .iter()
        .flat_map(|v| v.position.to_array())
        .flat_map(f32::to_ne_bytes)
        .collect();
    let positions = VertexDataAdapter::new(&positions, 12, 0).expect("whole positions");
    let attributes: Vec<f32> = vertices
        .iter()
        .flat_map(|v| [v.normal.x, v.normal.y, v.normal.z, v.uv.x, v.uv.y])
        .collect();
    // The simplifier works in units of the mesh's size.
    let size = meshopt::simplify_scale(&positions).max(1e-6);
    let normal = NORMAL_WEIGHT / size;
    let uv = metres_per_uv(vertices, full) / size;
    let weights = [normal, normal, normal, uv, uv];

    let mut versions: Vec<(Vec<u32>, f32)> = Vec::new();
    let mut count = full.len();
    while versions.len() + 1 < MAX_LODS && count / 3 >= FEWEST_TRIANGLES {
        let mut error = 0.0;
        // From the full mesh each time, so that errors do not add up.
        let mut indices = meshopt::simplify_with_attributes_and_locks(
            full,
            &positions,
            &attributes,
            &weights,
            5 * size_of::<f32>(),
            &vec![false; vertices.len()],
            count / 6 * 3,
            f32::MAX,
            SimplifyOptions::LockBorder | SimplifyOptions::ErrorAbsolute,
            Some(&mut error),
        );
        // The rest cannot be made much simpler.
        if indices.is_empty() || indices.len() * 5 > count * 4 {
            break;
        }
        meshopt::optimize_vertex_cache_in_place(&mut indices, vertices.len());
        count = indices.len();
        let before = versions.last().map_or(0.0, |(_, error)| *error);
        versions.push((indices, error.max(before)));
    }
    versions
}

/// The size of the texture on the surface, as an average over the mesh.
fn metres_per_uv(vertices: &[Vertex], indices: &[u32]) -> f32 {
    let (mut surface, mut texture) = (0.0, 0.0);
    for triangle in indices.as_chunks().0 {
        let [a, b, c] = triangle.map(|i| &vertices[i as usize]);
        let area = |a: Vec3, b: Vec3, c: Vec3| (b - a).cross(c - a).length();
        surface += area(a.position, b.position, c.position);
        texture += area(a.uv.extend(0.0), b.uv.extend(0.0), c.uv.extend(0.0));
    }
    let ratio = f32::sqrt(surface / texture);
    if ratio.is_finite() { ratio } else { 0.0 }
}

#[cfg(test)]
mod tests {
    use acvk_renderer::scene::Material;
    use glam::Vec2;

    use super::*;

    /// A square of 32x32 m with 2 triangles per square metre.
    fn field(surface: Surface, height: impl Fn(Vec2) -> f32) -> ModelData<'static> {
        let mut model = ModelData {
            materials: vec![Material {
                surface,
                ..Default::default()
            }],
            ..Default::default()
        };
        for z in 0..=32_u32 {
            for x in 0..=32_u32 {
                let at = Vec2::new(x as f32, z as f32);
                let slope = |step| height(at + step) - height(at - step);
                let normal = Vec3::new(-slope(Vec2::X), 2., -slope(Vec2::Y)).normalize();
                model.vertices.push(Vertex {
                    position: Vec3::new(at.x, height(at), at.y),
                    normal,
                    uv: at / 32.,
                    tangent: Vec3::X,
                    sway: Default::default(),
                });
                if x < 32 && z < 32 {
                    let i = z * 33 + x;
                    let quad = [i, i + 33, i + 1, i + 1, i + 33, i + 34];
                    model.indices.extend(quad);
                }
            }
        }
        model.meshes.push(Mesh {
            node: 0,
            material: 0,
            first_index: 0,
            index_count: model.indices.len() as u32,
            first_vertex: 0,
            cast_shadows: true,
            distances: (0., f32::INFINITY),
            lods: Vec::new(),
        });
        model
    }

    /// The height of a version's surface above a point.
    fn height_at(model: &ModelData, lod: &Lod, at: Vec2) -> f32 {
        let triangles = model.indices[lod.index_range()].as_chunks().0;
        let hit = triangles.iter().find_map(|triangle| {
            let [a, b, c] = triangle.map(|i| model.vertices[i as usize].position);
            let flat = |p: Vec3| Vec2::new(p.x, p.z) - at;
            let area = |a: Vec2, b: Vec2| a.perp_dot(b);
            let (fa, fb, fc) = (flat(a), flat(b), flat(c));
            let parts = Vec3::new(area(fb, fc), area(fc, fa), area(fa, fb));
            let sum = parts.element_sum();
            let parts = parts / sum;
            // Upright slivers at the border have no area from above.
            (sum.abs() > 1e-3 && parts.min_element() > -1e-4)
                .then(|| parts.dot(Vec3::new(a.y, b.y, c.y)))
        });
        hit.unwrap_or_else(|| panic!("a hole at {at}"))
    }

    #[test]
    fn versions_get_simpler_and_keep_their_error_and_border() {
        let height = |at: Vec2| (at.x * 0.3).sin() * (at.y * 0.2).cos();
        let mut model = field(Surface::Opaque, height);
        add(&mut model);
        let mesh = &model.meshes[0];
        assert!(mesh.lods.len() >= 2, "{:?}", mesh.lods);
        let (mut count, mut error) = (mesh.index_count, 0.);
        for lod in &mesh.lods {
            assert!(lod.index_count < count && lod.error >= error && lod.error > 0.);
            (count, error) = (lod.index_count, lod.error);
            for (x, z) in (0..=32).flat_map(|x| (0..=32).map(move |z| (x, z))) {
                let at = Vec2::new(x as f32, z as f32);
                if x % 32 == 0 || z % 32 == 0 {
                    // Still a corner of a triangle, though maybe of an upright one.
                    let used = &model.indices[lod.index_range()];
                    assert!(used.contains(&(z * 33 + x)), "no corner at {at}");
                    continue;
                }
                let difference = (height_at(&model, lod, at) - height(at)).abs();
                // The simplifier's error is an average over the area around a point.
                assert!(
                    difference <= 3. * lod.error,
                    "{difference} at {at}, {lod:?}"
                );
            }
        }
    }

    #[test]
    fn cut_outs_and_small_meshes_stay() {
        let mut model = field(Surface::AlphaTest, |_| 0.);
        add(&mut model);
        assert!(model.meshes[0].lods.is_empty());
        let mut model = field(Surface::Opaque, |_| 0.);
        model.meshes[0].index_count = 60;
        add(&mut model);
        assert!(model.meshes[0].lods.is_empty());
    }
}
