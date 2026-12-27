//! What the GPU leaves out, and that this does not change the picture.

mod common;

use acvk_renderer::glam::{Mat4, Vec2, Vec3};
use acvk_renderer::scene::{Camera, Lenses, Light, Lod, Material, Mesh, ModelData, Node, Vertex};
use acvk_renderer::{Instance, Model, Settings};
use common::Offscreen;

/// Adds a sphere with `rings` rings of triangles, and returns its indices.
fn sphere(data: &mut ModelData, center: Vec3, radius: f32, rings: u32) -> (u32, u32) {
    let first_vertex = data.vertices.len() as u32;
    let first_index = data.indices.len() as u32;
    let columns = 2 * rings;
    for ring in 0..=rings {
        for column in 0..=columns {
            let (u, v) = (column as f32 / columns as f32, ring as f32 / rings as f32);
            let (around, down) = (u * std::f32::consts::TAU, v * std::f32::consts::PI);
            let normal = Vec3::new(
                around.cos() * down.sin(),
                down.cos(),
                around.sin() * down.sin(),
            );
            data.vertices.push(Vertex {
                position: center + normal * radius,
                normal,
                uv: Vec2::new(u, v),
                tangent: Vec3::ZERO,
                sway: Default::default(),
            });
        }
    }
    for ring in 0..rings {
        for column in 0..columns {
            let a = first_vertex + ring * (columns + 1) + column;
            let b = a + columns + 1;
            data.indices.extend([a, a + 1, b, a + 1, b + 1, b]);
        }
    }
    (first_index, data.indices.len() as u32 - first_index)
}

fn model(material: Material) -> ModelData<'static> {
    ModelData {
        nodes: vec![Node {
            name: "ROOT".into(),
            parent: None,
            transform: Mat4::IDENTITY,
        }],
        materials: vec![material],
        ..Default::default()
    }
}

fn mesh(data: &mut ModelData, (first_index, index_count): (u32, u32), lods: Vec<Lod>) {
    data.meshes.push(Mesh {
        hidden: false,
        node: 0,
        material: 0,
        first_index,
        index_count,
        first_vertex: 0,
        cast_shadows: true,
        distances: (0., f32::INFINITY),
        lods,
    });
}

/// A box from `low` to `high`.
fn block(low: Vec3, high: Vec3, material: Material) -> ModelData<'static> {
    let mut data = model(material);
    let (center, half) = ((low + high) / 2., (high - low) / 2.);
    for axis in 0..3 {
        for side in [-1., 1.] {
            let mut normal = Vec3::ZERO;
            normal[axis] = side;
            let up = if axis == 1 { Vec3::Z } else { Vec3::Y };
            let right = up.cross(normal);
            let first = data.vertices.len() as u32;
            for (x, y) in [(-1., 1.), (-1., -1.), (1., -1.), (1., 1.)] {
                data.vertices.push(Vertex {
                    position: center + (normal + right * x + up * y) * half,
                    normal,
                    uv: Vec2::ZERO,
                    tangent: right,
                    sway: Default::default(),
                });
            }
            data.indices.extend([0, 1, 2, 0, 2, 3].map(|i| first + i));
        }
    }
    let count = data.indices.len() as u32;
    mesh(&mut data, (0, count), Vec::new());
    data
}

const WHITE: Material = Material::WHITE;

fn at(model: &Model, place: Vec3) -> Instance<'_> {
    const HERE: &[Mat4] = &[Mat4::IDENTITY];
    Instance {
        model,
        root: Mat4::from_translation(place),
        transforms: HERE,
        fixed: true,
        lenses: Lenses::ALL,
        show: Default::default(),
    }
}

/// A wall at z = 0 with 5 balls behind it, 2 in front, and 3 behind the camera.
fn wall_and_balls<'a>(wall: &'a Model, ball: &'a Model) -> Vec<Instance<'a>> {
    let mut instances = vec![at(wall, Vec3::ZERO)];
    instances.extend((0..5).map(|i| at(ball, Vec3::new(i as f32 * 2. - 4., 0., -5.))));
    instances.extend([-3., 3.].map(|x| at(ball, Vec3::new(x, 0., 5.))));
    instances.extend((0..3).map(|i| at(ball, Vec3::new(i as f32, 0., 40.))));
    instances
}

#[test]
fn hidden_and_outside_objects_are_counted_and_not_drawn() {
    for samples in [1, 4] {
        let settings = Settings {
            samples,
            ..Default::default()
        };
        let mut offscreen = Offscreen::with_settings(320, 200, settings);
        let low = Vec3::new(-10., -10., -0.1);
        let wall = Model::new(&offscreen.renderer, &block(low, -low, WHITE)).unwrap();
        let mut ball = model(WHITE);
        let indices = sphere(&mut ball, Vec3::ZERO, 0.5, 8);
        mesh(&mut ball, indices, Vec::new());
        let ball = Model::new(&offscreen.renderer, &ball).unwrap();
        let camera = Camera::look_at(Vec3::Z * 20., Vec3::ZERO, 0.8);
        let instances = wall_and_balls(&wall, &ball);
        // The first frame knows nothing of an earlier one.
        for frame in 0..3 {
            offscreen.render(&camera, &Light::default(), &instances);
            let statistics = offscreen.renderer.statistics().unwrap();
            assert_eq!(statistics.hidden_early, if frame == 0 { 0 } else { 5 });
            let camera = statistics.camera;
            // Empty places in a block of objects do not count.
            assert_eq!((camera.draws, camera.hidden, camera.outside), (3, 5, 3));
            assert_eq!(camera.triangles, 12 + 2 * indices.1 / 3);
        }
        drop((wall, ball));
        offscreen.finish();
    }
}

/// Things that come into view from one frame to the next must be there at once.
#[test]
fn culling_does_not_change_the_picture() {
    let [mut with, mut without] = [true, false].map(|occlusion_culling| {
        let settings = Settings {
            occlusion_culling,
            ..Default::default()
        };
        Offscreen::with_settings(320, 200, settings)
    });
    let mut ball = model(WHITE);
    let indices = sphere(&mut ball, Vec3::ZERO, 0.5, 8);
    mesh(&mut ball, indices, Vec::new());
    let low = Vec3::new(-10., -10., -0.1);
    let wall = block(low, -low, WHITE);
    let models = [&with, &without].map(|offscreen| {
        let wall = Model::new(&offscreen.renderer, &wall).unwrap();
        (wall, Model::new(&offscreen.renderer, &ball).unwrap())
    });
    let mut pictures = Vec::new();
    for eye in [
        Vec3::Z * 20.,
        // To the other side of the wall, over it, and close to it.
        Vec3::Z * -20.,
        Vec3::new(0., 14., 12.),
        Vec3::new(3., 0., 0.5),
        Vec3::Z * 20.,
    ] {
        let camera = Camera::look_at(eye, Vec3::ZERO, 0.8);
        let light = Light::default();
        let [a, b] = [(&mut with, &models[0]), (&mut without, &models[1])].map(
            |(offscreen, (wall, ball))| {
                offscreen.render(&camera, &light, &wall_and_balls(wall, ball))
            },
        );
        assert!(a == b, "the pictures from {eye} differ");
        pictures.push(a);
    }
    assert!(pictures[0] != pictures[1]);
    drop(models);
    with.finish();
    without.finish();
}

#[test]
fn simpler_versions_are_used_from_the_right_distance() {
    let mut offscreen = Offscreen::new(320, 200);
    let mut data = model(WHITE);
    let fine = sphere(&mut data, Vec3::ZERO, 1., 32);
    let lods = [(16, 0.01), (8, 0.04)].map(|(rings, error)| {
        let (first_index, index_count) = sphere(&mut data, Vec3::ZERO, 1., rings);
        Lod {
            first_index,
            index_count,
            error,
        }
    });
    mesh(&mut data, fine, lods.to_vec());
    let ball = Model::new(&offscreen.renderer, &data).unwrap();
    // At this field of view, an error of 1 m at 100 m is one pixel.
    let fov = 2. * 1_f32.atan();
    let mut triangles = |distance: f32| {
        let camera = Camera::look_at(Vec3::Z * distance, Vec3::ZERO, fov);
        offscreen.render(&camera, &Light::default(), &[at(&ball, Vec3::ZERO)]);
        offscreen.renderer.statistics().unwrap().camera.triangles
    };
    // Half a pixel is allowed: from 2 m and from 8 m, plus the box's radius of 1.73 m.
    assert_eq!(triangles(3.6), fine.1 / 3);
    assert_eq!(triangles(3.9), lods[0].index_count / 3);
    assert_eq!(triangles(9.6), lods[0].index_count / 3);
    assert_eq!(triangles(9.9), lods[1].index_count / 3);
    drop(ball);
    offscreen.finish();
}

/// The shadows must cover everything that is visible, not just the surroundings of the car. What
/// was beyond the end of the old shadow box was black.
#[test]
fn far_surfaces_are_in_the_sun() {
    let mut offscreen = Offscreen::new(320, 200);
    // A ground of 4 km with a hill at 1500 m, and a tower next to the camera.
    let ground = block(Vec3::new(-2e3, -1., -2e3), Vec3::new(2e3, 0., 2e3), WHITE);
    let hill = block(
        Vec3::new(-800., 0., -1600.),
        Vec3::new(800., 200., -1500.),
        WHITE,
    );
    let tower = block(Vec3::new(4., 0., -11.), Vec3::new(5., 9., -10.), WHITE);
    let models = [ground, hill, tower].map(|data| Model::new(&offscreen.renderer, &data).unwrap());
    let instances = models.each_ref().map(|model| at(model, Vec3::ZERO));
    let camera = Camera::look_at(Vec3::new(0., 2., 0.), Vec3::new(0., 2., -10.), 0.8);
    // From behind the camera, on the right.
    let light = Light {
        sun_direction: Vec3::new(1., 1., 1.),
        ..Default::default()
    };
    let sunny = offscreen.render(&camera, &light, &instances);
    let shady = Light { sun: 0., ..light };
    let shady = offscreen.render(&camera, &shady, &instances);
    for (name, x, y) in [
        ("the hill", 160, 90),
        ("the hill's left end", 60, 90),
        ("the far ground", 160, 104),
        ("the near ground", 160, 190),
    ] {
        let (sunny, shady) = (sunny.brightness(x, y), shady.brightness(x, y));
        assert!(
            sunny > shady + 25,
            "{name}: {sunny} in the sun, {shady} without"
        );
    }
    drop(models);
    offscreen.finish();
}

/// 1,024 balls of 16,384 triangles on a ground, through all passes. What is left out must not show.
#[test]
fn ten_million_triangles() {
    let ground = block(
        Vec3::new(-200., -1., -200.),
        Vec3::new(200., 0., 200.),
        // Dark, so that every ball stands out.
        Material {
            color: 0.02,
            ..WHITE
        },
    );
    let mut data = model(WHITE);
    let fine = sphere(&mut data, Vec3::ZERO, 2., 64);
    let mut lods = Vec::new();
    for rings in [32, 16, 8, 4] {
        let (first_index, index_count) = sphere(&mut data, Vec3::ZERO, 2., rings);
        // How far the middle of a flat edge is below the round surface.
        let error = 2. * (1. - (std::f32::consts::PI / rings as f32 / 2.).cos());
        lods.push(Lod {
            first_index,
            index_count,
            error,
        });
    }
    mesh(&mut data, fine, lods);

    // Along a street between the balls, and over their tops.
    let cameras = [
        (Vec3::new(5., 2., 90.), Vec3::new(5., 2., 0.)),
        (Vec3::new(60., 12., 70.), Vec3::ZERO),
    ];
    let mut pictures = [Vec::new(), Vec::new()];
    for (culled, pictures) in [true, false].into_iter().zip(&mut pictures) {
        let settings = Settings {
            occlusion_culling: culled,
            lod_error: if culled { 0.5 } else { 0. },
            shadow_size: 1024,
            ..Default::default()
        };
        let mut offscreen = Offscreen::with_settings(480, 270, settings);
        let ground = Model::new(&offscreen.renderer, &ground).unwrap();
        let ball = Model::new(&offscreen.renderer, &data).unwrap();
        let mut instances = vec![at(&ground, Vec3::ZERO)];
        for (x, z) in (0..32).flat_map(|x| (0..32).map(move |z| (x, z))) {
            let place = Vec3::new(x as f32 * 10. - 160., 1.9, z as f32 * 10. - 160.);
            instances.push(at(&ball, place));
        }
        let all = (instances.len() - 1) as u32 * fine.1 / 3;
        assert!(all > 10_000_000);
        for (eye, target) in cameras {
            let camera = Camera::look_at(eye, target, 0.8);
            pictures.push(offscreen.render(&camera, &Light::default(), &instances));
            let camera = offscreen.renderer.statistics().unwrap().camera;
            assert_eq!(camera.draws + camera.outside + camera.hidden, 1025);
            if culled {
                assert!(camera.triangles < all / 20, "{camera:?}");
            }
        }
        drop((ground, ball));
        offscreen.finish();
    }
    for (i, (culled, full)) in pictures[0].iter().zip(&pictures[1]).enumerate() {
        let out = concat!(env!("CARGO_MANIFEST_DIR"), "/../../out/render");
        let out = std::path::Path::new(out);
        culled.save(&out.join(format!("ten-million-{i}.png")));
        full.save(&out.join(format!("ten-million-{i}-full.png")));
        // Outlines and edges of shadows may move by half a pixel or half a texel. A missing ball
        // would change a whole area.
        let area = |x: u32, y: u32| {
            let at = |x, y| culled.brightness(x, y) as i32 - full.brightness(x, y) as i32;
            let pixels = (0..36).map(|i| at(x * 6 + i % 6, y * 6 + i / 6));
            pixels.sum::<i32>().abs() / 36
        };
        let areas = (0..80).flat_map(|x| (0..45).map(move |y| (x, y)));
        let worst = areas.map(|(x, y)| area(x, y)).max().unwrap();
        println!("view {i}: {worst}");
        assert!(worst < 40, "an area in view {i} is off by {worst} of 255");
    }
}

/// Of the two farthest shadow maps, one is drawn in each frame. That must not change the shadows, and not last after a
/// jump of the camera or the sun.
#[test]
fn far_shadows_are_drawn_in_turn() {
    let settings = Settings {
        shadow_size: 512,
        ..Default::default()
    };
    let mut offscreen = Offscreen::with_settings(320, 180, settings);
    let grey = Material {
        color: 0.5,
        ..Default::default()
    };
    let ground = block(
        Vec3::new(-2000., -1., -2000.),
        Vec3::new(2000., 0., 2000.),
        grey,
    );
    let tower = block(Vec3::new(-20., 0., -20.), Vec3::new(20., 90., 20.), grey);
    let [ground, tower] =
        [ground, tower].map(|data| Model::new(&offscreen.renderer, &data).unwrap());
    let places = [250., 900.].map(|z| at(&tower, Vec3::new(0., 0., z)));
    let instances = [at(&ground, Vec3::ZERO), places[0], places[1]];
    let light = |x| Light {
        sun_direction: Vec3::new(x, 0.5, -0.3),
        ..Default::default()
    };
    let camera = |x| Camera::look_at(Vec3::new(x, 60., 0.), Vec3::new(x, 0., 400.), 0.8);
    let mut drawn = |x, sun| {
        let picture = offscreen.render(&camera(x), &light(sun), &instances);
        let shadows = offscreen.renderer.statistics().unwrap().shadows;
        (
            picture,
            shadows
                .iter()
                .map(|counts| counts.draws > 0)
                .collect::<Vec<_>>(),
        )
    };
    let (first, maps) = drawn(0., 1.);
    assert!(maps[2] && maps[3], "{maps:?}");
    for _ in 0..2 {
        for drawn_map in [3, 2] {
            let (picture, maps) = drawn(0., 1.);
            assert!(
                maps[2] == (drawn_map == 2) && maps[3] == (drawn_map == 3),
                "{maps:?}"
            );
            assert_eq!(first.difference(&picture), 0.);
        }
    }
    let (moved, maps) = drawn(0., -1.);
    assert!(maps[2] && maps[3], "the sun has jumped: {maps:?}");
    assert!(first.difference(&moved) > 0.01);
    let (_, maps) = drawn(50., -1.);
    assert!(maps[2] && maps[3], "the camera has jumped: {maps:?}");
    drop((ground, tower));
    offscreen.finish();
}
