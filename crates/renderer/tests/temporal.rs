//! Blending each picture with the earlier ones.

mod common;

use acvk_renderer::glam::{Mat4, Vec2, Vec3};
use acvk_renderer::scene::{Camera, Lenses, Light, Material, Mesh, ModelData, Node, Sky, Vertex};
use acvk_renderer::{Instance, Model, Settings};
use common::{Offscreen, Picture};

/// Upright cards in the plane z = 0: their middle, and half their size.
fn cards(color: f32, cards: &[(Vec2, Vec2)]) -> ModelData<'static> {
    let mut data = ModelData {
        nodes: vec![Node {
            name: "ROOT".into(),
            parent: None,
            transform: Mat4::IDENTITY,
        }],
        materials: vec![Material {
            color,
            reflectance: 0.,
            roughness: 1.,
            ..Default::default()
        }],
        ..Default::default()
    };
    for (middle, size) in cards {
        let first = data.vertices.len() as u32;
        for corner in [(-1., 1.), (-1., -1.), (1., -1.), (1., 1.)] {
            data.vertices.push(Vertex {
                position: (*middle + *size * Vec2::from(corner)).extend(0.),
                normal: Vec3::Z,
                uv: Vec2::ZERO,
                tangent: Vec3::ZERO,
                sway: Default::default(),
            });
        }
        data.indices.extend([0, 1, 2, 0, 2, 3].map(|i| first + i));
    }
    data.meshes.push(Mesh {
        hidden: false,
        node: 0,
        material: 0,
        first_index: 0,
        index_count: data.indices.len() as u32,
        first_vertex: 0,
        cast_shadows: false,
        distances: (0., f32::INFINITY),
        lods: Vec::new(),
    });
    data
}

fn at(model: &Model, place: Vec3) -> Instance<'_> {
    Instance {
        model,
        root: Mat4::from_translation(place),
        transforms: &[Mat4::IDENTITY],
        fixed: false,
        lenses: Lenses::ALL,
        show: Default::default(),
    }
}

fn light() -> Light {
    Light {
        sun: 0.,
        sky: Sky::Even(Vec3::splat(0.6)),
        ..Default::default()
    }
}

fn settings(samples: u32, temporal: bool) -> Settings {
    Settings {
        samples,
        temporal,
        ..Default::default()
    }
}

fn offscreen(samples: u32, temporal: bool) -> Offscreen {
    Offscreen::with_settings(120, 80, settings(samples, temporal))
}

fn camera(x: f32) -> Camera {
    camera_at(Vec3::new(x, 0., 4.))
}

fn camera_at(eye: Vec3) -> Camera {
    Camera::look_at(eye, eye - Vec3::Z, 0.8)
}

/// Lines much thinner than a pixel, almost level.
fn wires(width: f32) -> ModelData<'static> {
    let wires: Vec<_> = (0..5)
        .map(|i| {
            (
                Vec2::new(0., i as f32 * 0.31 - 0.6),
                Vec2::new(6., width / 2.),
            )
        })
        .collect();
    cards(0., &wires)
}

/// How much the brightness changes along the closest rows to the first wire: none if it has no gaps.
fn unevenness(picture: &Picture) -> u32 {
    let columns = (10..110).map(|x| {
        let column = (10..70).map(|y| 255 - picture.brightness(x, y));
        column.sum::<u32>()
    });
    let columns: Vec<_> = columns.collect();
    columns.iter().max().unwrap() - columns.iter().min().unwrap()
}

#[test]
fn thin_things_have_no_gaps_and_do_not_flicker() {
    // Without multisampling, thinner ones than that are missed too often.
    for (samples, width) in [(1, 0.02), (4, 0.008)] {
        let [plain, blended] = [false, true].map(|temporal| {
            let mut offscreen = offscreen(samples, temporal);
            let wires = Model::new(&offscreen.renderer, &wires(width)).unwrap();
            let root = Mat4::from_rotation_z(0.02);
            let instances = [Instance {
                root,
                ..at(&wires, Vec3::ZERO)
            }];
            let mut frames = (0..40).map(|i| {
                offscreen.render(
                    &camera_at(Vec3::new(0., i as f32 * 0.006, 4.)),
                    &light(),
                    &instances,
                )
            });
            let frames: Vec<_> = frames.by_ref().skip(30).collect();
            let changes = frames.windows(2).map(|pair| {
                let changes = pair[0].pixels.iter().zip(&pair[1].pixels);
                changes.map(|(a, b)| u64::from(a.abs_diff(*b))).sum::<u64>()
            });
            let result = (unevenness(&frames[9]), changes.sum::<u64>());
            drop(wires);
            offscreen.finish();
            result
        });
        assert!(blended.0 <= plain.0, "{samples}: {plain:?} {blended:?}");
        assert!(blended.1 * 2 < plain.1, "{samples}: {plain:?} {blended:?}");
    }
}

/// After a while, a picture without motion is as sharp as one with many samples, and its colours are the same.
#[test]
fn still_pictures_stay_as_they_are() {
    let card = [(Vec2::new(0.13, 0.07), Vec2::new(0.8, 0.5))];
    let [plain, blended] = [false, true].map(|temporal| {
        let mut offscreen = offscreen(4, temporal);
        let card = Model::new(&offscreen.renderer, &cards(0.2, &card)).unwrap();
        let mut last = None;
        for _ in 0..if temporal { 40 } else { 1 } {
            last = Some(offscreen.render(&camera(0.), &light(), &[at(&card, Vec3::ZERO)]));
        }
        drop(card);
        offscreen.finish();
        last.unwrap()
    });
    assert!(
        plain.difference(&blended) < 0.03,
        "{}",
        plain.difference(&blended)
    );
    for (x, y) in [(60, 40), (5, 5), (70, 36)] {
        assert!(plain.brightness(x, y).abs_diff(blended.brightness(x, y)) <= 2);
    }
}

/// A card that moves leaves nothing behind, and one that moves with the camera stays sharp.
#[test]
fn moving_things_leave_no_trail() {
    let step = 0.08;
    let card = [(Vec2::ZERO, Vec2::new(0.4, 0.4))];
    let mut pictures = Vec::new();
    for temporal in [false, true] {
        let mut offscreen = offscreen(4, temporal);
        let card = Model::new(&offscreen.renderer, &cards(0.1, &card)).unwrap();
        for follows in [false, true] {
            let mut last = None;
            for i in 0..16 {
                let x = i as f32 * step - 0.6;
                let camera = camera(if follows { x } else { 0. });
                let place = Vec3::new(x, 0., 0.);
                last = Some(offscreen.render(&camera, &light(), &[at(&card, place)]));
            }
            pictures.push(last.unwrap());
        }
        // Another number of models, and another size.
        let one = at(&card, Vec3::ZERO);
        offscreen.render(&camera(0.), &light(), &[one, one]);
        offscreen.render(&camera(0.), &light(), &[]);
        drop(card);
        offscreen.finish();
    }
    for i in 0..2 {
        let difference = pictures[i].difference(&pictures[i + 2]);
        // Only the edges of the card may differ.
        assert!(difference < 0.02, "{i}: {difference}");
    }
}
