//! Leaves and grass, which are drawn without vertices: fewer and larger ones far away.

mod common;

use acvk_renderer::ash::vk;
use acvk_renderer::glam::{Mat4, Vec2, Vec3};
use acvk_renderer::scene::{
    Camera, Foliage, FoliageKind, Impostor, Leaf, Lenses, Light, Material, Mesh, ModelData, Node,
    Seed, Surface, Sway, Texture, Vertex, Wind,
};
use acvk_renderer::{Instance, Model, Settings};
use common::{Offscreen, Picture};

const HERE: &[Mat4] = &[Mat4::IDENTITY];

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

fn at(model: &Model, place: Vec3) -> Instance<'_> {
    Instance {
        model,
        root: Mat4::from_translation(place),
        transforms: HERE,
        fixed: true,
        lenses: Lenses::ALL,
        show: Default::default(),
    }
}

const COUNT: u32 = 20_000;
const LEAF: f32 = 0.06;

/// Leaves in a ball of radius 1, in random order.
fn ball_of_leaves() -> Vec<Leaf> {
    let mut state = 1_u32;
    let mut random = || {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        state as f32 / u32::MAX as f32 * 2.0 - 1.0
    };
    let mut leaves = Vec::new();
    while leaves.len() < COUNT as usize {
        let position = Vec3::new(random(), random(), random());
        let along = Vec3::new(random(), random(), random()).normalize();
        if position.length() < 1.0 {
            leaves.push(Leaf {
                position,
                picture: 0,
                along: along * LEAF,
                sway: Sway::default(),
                up: along.any_orthonormal_vector(),
                fold: 0.1,
            });
        }
    }
    leaves
}

const GREEN: Material = Material {
    surface: Surface::Opaque,
    foliage: true,
    color: 0.5,
    ..Material::WHITE
};

fn leaves_of(kind: FoliageKind) -> Foliage {
    Foliage {
        node: 0,
        material: 0,
        kind,
        corners: (Vec3::splat(-1.1), Vec3::splat(1.1)),
        size: LEAF,
        width: 0.6,
        pictures: (1, 1),
        tint: Vec3::new(0.2, 0.5, 0.1),
        cast_shadows: true,
        stand_in: 0.0,
    }
}

fn bush() -> ModelData<'static> {
    let mut data = model(GREEN);
    data.leaves = ball_of_leaves();
    data.foliage = vec![leaves_of(FoliageKind::Leaves(0..COUNT))];
    data
}

/// How much of a ball of radius 1 the leaves cover, from 0 to 1.
fn cover(picture: &Picture, empty: &Picture, distance: f32, fov: f32) -> f32 {
    let changed = (0..picture.height)
        .flat_map(|y| (0..picture.width).map(move |x| (x, y)))
        .map(|(x, y)| {
            // Pixels at the edges of leaves count in part.
            let change = picture.brightness(x, y).abs_diff(empty.brightness(x, y));
            (change as f32 / 60.0).min(1.0)
        });
    let radius = picture.height as f32 / 2.0 / (fov / 2.0).tan() / distance;
    changed.sum::<f32>() / (std::f32::consts::PI * radius * radius)
}

#[test]
fn far_plants_have_fewer_leaves_that_cover_the_same() {
    let mut offscreen = Offscreen::new(400, 400);
    let bush = Model::new(&offscreen.renderer, &bush()).unwrap();
    let mut results = Vec::new();
    for distance in [4.0, 10.0, 25.0, 60.0] {
        // The same size in the picture would hide the change, so this looks at the real one.
        let camera = Camera::look_at(Vec3::Z * distance, Vec3::ZERO, 0.6);
        let empty = offscreen.render(&camera, &Light::default(), &[]);
        let picture = offscreen.render(&camera, &Light::default(), &[at(&bush, Vec3::ZERO)]);
        let triangles = offscreen.renderer.statistics().unwrap().camera.triangles;
        results.push((triangles, cover(&picture, &empty, distance, 0.6)));
    }
    assert!(results.is_sorted_by(|a, b| a.0 > b.0), "{results:?}");
    assert!(results[3].0 * 20 < results[0].0, "{results:?}");
    let (low, high) = results
        .iter()
        .fold((f32::MAX, 0_f32), |(l, h), r| (l.min(r.1), h.max(r.1)));
    assert!(low > 0.6 && high < 1.2 && high / low < 1.4, "{results:?}");
    drop(bush);
    offscreen.finish();
}

/// A camera that moves away slowly sees no sudden change.
#[test]
fn leaves_do_not_pop() {
    let mut offscreen = Offscreen::new(300, 300);
    let bush = Model::new(&offscreen.renderer, &bush()).unwrap();
    let mut last: Option<Picture> = None;
    let mut changes = Vec::new();
    let mut counts = Vec::new();
    for step in 0..40 {
        let distance = 5.0 * 1.01_f32.powi(step);
        let camera = Camera::look_at(Vec3::Z * distance, Vec3::ZERO, 0.5);
        let picture = offscreen.render(&camera, &Light::default(), &[at(&bush, Vec3::ZERO)]);
        counts.push(offscreen.renderer.statistics().unwrap().camera.triangles);
        if let Some(last) = &last {
            changes.push(picture.difference(last));
        }
        last = Some(picture);
    }
    assert!(counts[0] > counts[39] * 3 / 2, "{counts:?}");
    let mut sorted = changes.clone();
    sorted.sort_by(f64::total_cmp);
    let (middle, most) = (sorted[sorted.len() / 2], sorted[sorted.len() - 1]);
    assert!(most < 1.6 * middle, "{changes:?}");
    drop(bush);
    offscreen.finish();
}

/// The ball of leaves, 2 m high, and pictures of a ball that is a bit darker.
fn bush_with_pictures() -> [ModelData<'static>; 2] {
    let mut leaves = bush();
    leaves.foliage[0].stand_in = 2.0;

    const SIDE: u32 = 32 * Impostor::GRID;
    let texel = |x: u32, y: u32| {
        let part = |x: u32| {
            let at = ((x % 32) as f32 + 0.5) / 32.0;
            (at - Impostor::MARGIN) / (1.0 - 2.0 * Impostor::MARGIN) * 2.0 - 1.0
        };
        let at = Vec2::new(part(x), -part(y));
        let high = (1.0 - at.length_squared()).max(0.0).sqrt();
        (at, high)
    };
    let texture = |color, bytes: &dyn Fn(Vec2, f32) -> [f32; 4]| {
        let level = |level: u32| {
            let side = SIDE >> level;
            let all = (0..side * side).flat_map(|i| {
                let (at, high) = texel((i % side) << level, (i / side) << level);
                bytes(at, high).map(|x| (x.clamp(0.0, 1.0) * 255.0) as u8)
            });
            all.collect::<Vec<u8>>().into()
        };
        Texture {
            format: vk::Format::R8G8B8A8_UNORM,
            color,
            width: SIDE,
            height: SIDE,
            levels: (0..3).map(level).collect(),
        }
    };
    let mut pictures = model(Material {
        surface: Surface::AlphaTest,
        diffuse_map: Some(0),
        normal_map: Some(1),
        shine_map: Some(2),
        color: 1.0,
        ..GREEN
    });
    pictures.textures = vec![
        texture(true, &|_, high| {
            [0.3, 0.5, 0.2, f32::from(u8::from(high > 0.0))]
        }),
        texture(false, &|at, high| {
            // Its size is a square, so the depth is a part of the diagonal.
            let depth = high / 2.0_f32.sqrt();
            [at.x * 0.5 + 0.5, at.y * 0.5 + 0.5, 0.3, depth * 0.5 + 0.5]
        }),
        texture(false, &|_, _| [0.6; 4]),
    ];
    pictures.seeds = vec![Seed {
        position: -Vec3::Y,
        height: 2.0,
        normal: Vec3::new(1.0, 0.0, 0.0),
        turned: 1.0,
        uv: Vec2::splat(0.5),
        source: 0,
        unused: 0,
    }];
    pictures.foliage = vec![Foliage {
        stand_in: 0.0,
        ..leaves_of(FoliageKind::Impostors { seeds: 0..1 })
    }];
    [leaves, pictures]
}

/// Far away, a picture takes the place of the leaves, where they were and without a sudden change.
#[test]
fn pictures_take_over_from_leaves() {
    for wetness in [0.0, 1.0] {
        // Small enough that the bush has all of its leaves at first.
        let settings = Settings {
            plant_size: 330.0,
            ..Settings::default()
        };
        let mut offscreen = Offscreen::with_settings(300, 300, settings);
        let [leaves, pictures] =
            bush_with_pictures().map(|data| Model::new(&offscreen.renderer, &data).unwrap());
        offscreen.renderer.set_wetness(wetness);
        let light = Light::default();
        let instances = [at(&leaves, Vec3::ZERO), at(&pictures, Vec3::ZERO)];
        let mut last = None::<f32>;
        // The bush gets smaller by 3 % each time.
        for i in 0..60 {
            let distance = 4.0 * 1.03_f32.powi(i);
            let camera = Camera::look_at(Vec3::Z * distance, Vec3::ZERO, 0.8);
            let empty = offscreen.render(&camera, &light, &[]);
            let picture = offscreen.render(&camera, &light, &instances);
            let triangles = offscreen.renderer.statistics().unwrap().camera.triangles;
            // How large it looks, with the shares of its edge.
            let now = cover(&picture, &empty, distance, 0.8);
            assert!((0.7..1.35).contains(&now), "{now} from {distance} m");
            if let Some(last) = last {
                assert!((now - last).abs() < 0.12, "{last} {now}, {distance} m");
            }
            last = Some(now);
            if i == 59 {
                assert_eq!(triangles, 2, "only the picture");
            }
            if i == 0 {
                let alone = offscreen.render(&camera, &light, &instances[..1]);
                assert_eq!(picture.difference(&alone), 0.0, "no picture close by");
            }
        }
        drop((leaves, pictures));
        offscreen.finish();
    }
}

/// Whole trees and grass on a ground, with a wall in front of some of them.
fn meadow() -> ModelData<'static> {
    let mut data = model(Material::WHITE);
    data.materials.push(GREEN);
    let vertex = |position, normal| Vertex {
        position,
        normal,
        uv: Vec2::ZERO,
        tangent: Vec3::X,
        sway: Sway::default(),
    };
    for (corner, x, y) in [
        (Vec3::new(-50., 0., 50.), Vec3::X * 100., Vec3::Z * -100.),
        (Vec3::new(-30., 0., -10.), Vec3::X * 60., Vec3::Y * 8.),
    ] {
        let first = data.vertices.len() as u32;
        let normal = x.cross(y).normalize();
        for place in [corner, corner + x, corner + x + y, corner + y] {
            data.vertices.push(vertex(place, normal));
        }
        data.meshes.push(Mesh {
            hidden: false,
            node: 0,
            material: 0,
            first_index: data.indices.len() as u32,
            index_count: 6,
            first_vertex: 0,
            cast_shadows: true,
            distances: (0., f32::INFINITY),
            lods: Vec::new(),
        });
        data.indices.extend([0, 1, 2, 0, 2, 3].map(|i| first + i));
    }
    data.leaves = ball_of_leaves()[..600].to_vec();
    for leaf in &mut data.leaves {
        // A tree of 1 m.
        leaf.position = leaf.position * 0.4 + Vec3::Y * 0.6;
    }
    let seed = |position, height, turned| Seed {
        position,
        height,
        normal: Vec3::Y,
        turned,
        uv: Vec2::ZERO,
        source: 0,
        unused: 0,
    };
    for row in 0..4 {
        let z = -14.0 - row as f32 * 8.0;
        let first = data.seeds.len() as u32;
        let trees = (0..9).map(|x| seed(Vec3::new(x as f32 * 5.0 - 20.0, 0., z), 5.0, x as f32));
        data.seeds.extend(trees);
        data.foliage.push(Foliage {
            material: 1,
            corners: (Vec3::new(-24., 0., z - 4.), Vec3::new(24., 6., z + 4.)),
            size: 3.0 * LEAF,
            ..leaves_of(FoliageKind::Trees {
                seeds: first..first + 9,
                leaves: 600,
            })
        });
        let first = data.seeds.len() as u32;
        let tufts = (0..40).map(|x| {
            let place = Vec3::new(x as f32 - 20.0, 0., row as f32 * 5.0 - 13.0);
            seed(place, 0.4, 0.5)
        });
        data.seeds.extend(tufts);
        let z = row as f32 * 5.0 - 13.0;
        data.foliage.push(Foliage {
            material: 1,
            corners: (Vec3::new(-22., 0., z - 1.), Vec3::new(22., 1., z + 1.)),
            size: 0.01,
            cast_shadows: false,
            ..leaves_of(FoliageKind::Grass {
                seeds: first..first + 40,
                blades: 300,
            })
        });
    }
    data
}

#[test]
fn hidden_plants_are_left_out_without_a_change() {
    // One for each, as the places in the shared buffers decide how blades stand.
    let mut offscreens = [(); 2].map(|()| Offscreen::new(320, 200));
    let mut data = meadow();
    let meadow = Model::new(&offscreens[0].renderer, &data).unwrap();
    // Boxes of this size are never hidden, and have the same middle.
    for foliage in &mut data.foliage {
        let (low, high) = foliage.corners;
        foliage.corners = (low - 500., high + 500.);
    }
    let everything = Model::new(&offscreens[1].renderer, &data).unwrap();
    for (eye, target, hides) in [
        (Vec3::new(-10., 1., 0.), Vec3::new(-10., 1., -20.), true),
        (Vec3::new(20., 12., 6.), Vec3::new(0., 0., -20.), false),
        // What was visible in the last frame is hidden now.
        (Vec3::new(-10., 1., 0.), Vec3::new(-10., 1., -20.), true),
    ] {
        let camera = Camera::look_at(eye, target, 0.8);
        let [some, all] = [(0, &meadow), (1, &everything)].map(|(i, model)| {
            let offscreen = &mut offscreens[i];
            let instances = [at(model, Vec3::ZERO)];
            let picture = offscreen.render(&camera, &Light::default(), &instances);
            (picture, offscreen.renderer.statistics().unwrap().camera)
        });
        assert_eq!(some.1.hidden > 0, hides, "{:?}", some.1);
        assert_eq!(all.1.hidden, 0);
        assert!(some.1.triangles < all.1.triangles);
        let difference = some.0.difference(&all.0);
        assert!(difference < 0.003, "from {eye}: {difference}");
    }
    drop((meadow, everything));
    for offscreen in offscreens {
        offscreen.finish();
    }
}

#[test]
fn grass_ends_at_its_reach() {
    let settings = Settings {
        grass_reach: 30.0,
        ..Default::default()
    };
    let mut offscreen = Offscreen::with_settings(320, 200, settings);
    let mut data = meadow();
    data.foliage
        .retain(|foliage| matches!(foliage.kind, FoliageKind::Grass { .. }));
    let grass = Model::new(&offscreen.renderer, &data).unwrap();
    data.foliage.clear();
    let bare = Model::new(&offscreen.renderer, &data).unwrap();
    for (distance, grows) in [(5.0, true), (80.0, false)] {
        let camera = Camera::look_at(Vec3::new(5., 3., distance), Vec3::new(5., 0., 0.), 0.8);
        let [with, without] = [&grass, &bare].map(|model| {
            let picture = offscreen.render(&camera, &Light::default(), &[at(model, Vec3::ZERO)]);
            let triangles = offscreen.renderer.statistics().unwrap().camera.triangles;
            (picture, triangles)
        });
        assert_eq!(with.1 > without.1, grows, "{distance} m");
        assert_eq!(with.0.difference(&without.0) > 0.05, grows, "{distance} m");
    }
    drop((grass, bare));
    offscreen.finish();
}

/// The foot of a pole stays where it is, and its tip goes with the wind and back again.
#[test]
fn wind_moves_the_tips() {
    let mut offscreen = Offscreen::new(200, 400);
    let mut data = model(Material::WHITE);
    const PARTS: u32 = 20;
    for i in 0..=PARTS {
        let up = i as f32 / PARTS as f32;
        for x in [-0.05, 0.05] {
            data.vertices.push(Vertex {
                position: Vec3::new(x, up * 4.0, 0.),
                normal: Vec3::Z,
                uv: Vec2::ZERO,
                tangent: Vec3::X,
                sway: Sway {
                    amount: (up * 255.0) as u8,
                    ..Default::default()
                },
            });
        }
        if i < PARTS {
            let a = i * 2;
            data.indices.extend([a, a + 1, a + 3, a, a + 3, a + 2]);
        }
    }
    data.meshes.push(Mesh {
        hidden: false,
        node: 0,
        material: 0,
        first_index: 0,
        index_count: PARTS * 6,
        first_vertex: 0,
        cast_shadows: true,
        distances: (0., f32::INFINITY),
        lods: Vec::new(),
    });
    let pole = Model::new(&offscreen.renderer, &data).unwrap();
    let camera = Camera::look_at(Vec3::new(0., 2., 8.), Vec3::Y * 2.0, 0.6);
    let mut place = |velocity: f32, time: f32| {
        offscreen.renderer.set_wind(Wind {
            velocity: Vec3::X * velocity,
            time,
        });
        let empty = offscreen.render(&camera, &Light::default(), &[]);
        let picture = offscreen.render(&camera, &Light::default(), &[at(&pole, Vec3::ZERO)]);
        // The middle of the pole near its foot and near its tip.
        [355, 45].map(|y| {
            let hit = (0..200)
                .filter(|x| picture.brightness(*x, y).abs_diff(empty.brightness(*x, y)) > 20);
            let hit: Vec<u32> = hit.collect();
            assert!(!hit.is_empty(), "nothing in row {y}");
            hit.iter().sum::<u32>() as f32 / hit.len() as f32
        })
    };
    let still = place(0., 0.);
    assert!(
        (still[0] - 99.5).abs() < 1. && (still[1] - 99.5).abs() < 1.,
        "{still:?}"
    );
    let blown: Vec<_> = (0..8).map(|i| place(10., i as f32 * 0.7)).collect();
    for [foot, tip] in &blown {
        assert!((foot - still[0]).abs() < 1.5, "{blown:?}");
        assert!(tip - still[1] > 3., "{blown:?}");
    }
    let tips = blown.iter().map(|places| places[1]);
    let (low, high) = tips.fold((f32::MAX, 0_f32), |(l, h), t| (l.min(t), h.max(t)));
    assert!(high - low > 1., "{blown:?}");
    drop(pole);
    offscreen.finish();
}

#[test]
fn wrong_references_are_rejected() {
    let offscreen = Offscreen::new(16, 16);
    let refused = |change: &dyn Fn(&mut ModelData)| {
        let mut data = meadow();
        change(&mut data);
        Model::new(&offscreen.renderer, &data).is_err()
    };
    assert!(!refused(&|_| {}));
    assert!(refused(&|data| data.foliage[0].material = 9));
    assert!(refused(&|data| data.foliage[0].node = 1));
    assert!(refused(&|data| data.foliage[0].pictures = (0, 1)));
    // Fewer leaves than the trees say, and trees that start after the last leaf.
    assert!(refused(&|data| data.leaves.truncate(599)));
    assert!(refused(&|data| data.seeds[3].source = u32::MAX));
    // Grass on a ground that is not there.
    assert!(refused(&|data| data.seeds[9].source = 2));
    assert!(refused(
        &|data| data.foliage[0].kind = FoliageKind::Leaves(0..601)
    ));
    assert!(refused(
        &|data| data.foliage[0].kind = FoliageKind::Leaves(5..5)
    ));
    let many = |data: &mut ModelData| {
        data.foliage[1].kind = FoliageKind::Grass {
            seeds: 9..49,
            blades: 10_000,
        }
    };
    assert!(refused(&many));
    offscreen.finish();
}
