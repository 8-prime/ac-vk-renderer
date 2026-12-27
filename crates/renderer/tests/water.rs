//! Wet surfaces: what must be true of them, without references.

mod common;

use acvk_renderer::glam::{Mat4, Vec2, Vec3};
use acvk_renderer::scene::{Camera, Lenses, Light, Material, Mesh, ModelData, Node, Sky, Vertex};
use acvk_renderer::{Instance, Model, Settings};
use common::{Offscreen, Picture};

/// One mesh for each rectangle: its material, its centre, and half its size to the right and up as seen from the front.
fn rectangles(parts: &[(Material, Vec3, Vec3, Vec3)]) -> ModelData<'static> {
    let mut data = ModelData {
        nodes: vec![Node {
            name: "ROOT".into(),
            parent: None,
            transform: Mat4::IDENTITY,
        }],
        ..Default::default()
    };
    for (i, (material, center, right, up)) in parts.iter().enumerate() {
        for (x, y) in [(-1., 1.), (-1., -1.), (1., -1.), (1., 1.)] {
            data.vertices.push(Vertex {
                position: *center + *right * x + *up * y,
                normal: right.cross(*up).normalize(),
                uv: Vec2::ZERO,
                tangent: Vec3::ZERO,
                sway: Default::default(),
            });
        }
        data.indices.extend([0, 1, 2, 0, 2, 3]);
        data.materials.push(*material);
        data.meshes.push(Mesh {
            hidden: false,
            node: 0,
            material: i,
            first_index: 6 * i as u32,
            index_count: 6,
            first_vertex: 4 * i as u32,
            cast_shadows: true,
            distances: (0., f32::INFINITY),
            lods: Vec::new(),
        });
    }
    data
}

fn mean(picture: &Picture, rows: std::ops::Range<u32>) -> f32 {
    let pixels = rows.flat_map(|y| (60..100).map(move |x| (x, y)));
    let values: Vec<_> = pixels
        .map(|(x, y)| picture.brightness(x, y) as f32)
        .collect();
    values.iter().sum::<f32>() / values.len() as f32
}

#[test]
fn wet_roads_are_darker_and_mirror_what_stands_on_them() {
    let road = Material {
        color: 0.25,
        reflectance: 0.,
        roughness: 1.,
        porosity: 0.9,
        ..Default::default()
    };
    let lamp = Material {
        color: 1.,
        reflectance: 0.,
        emissive: 3.,
        ..Default::default()
    };
    // The lamp is a wall behind the road.
    let scene = rectangles(&[
        (road, Vec3::ZERO, Vec3::X * 40., -Vec3::Z * 40.),
        (lamp, Vec3::new(0., 1.5, -6.), Vec3::X * 20., Vec3::Y * 1.4),
    ]);
    let camera = Camera::look_at(Vec3::new(0., 1.2, 4.), Vec3::new(0., 0.4, -6.), 0.7);
    let light = Light {
        sun: 0.,
        sky: Sky::Even(Vec3::splat(0.5)),
        ..Default::default()
    };
    // The lower part of the picture is the road close by. The upper one mirrors the lamp.
    let (near, mirrors) = (110..118, 78..84);
    for samples in [1, 4] {
        let settings = |screen_reflections| Settings {
            samples,
            screen_reflections,
            glow: 0.,
            ..Default::default()
        };
        let [with, without] = [true, false].map(|screen_reflections| {
            let mut offscreen = Offscreen::with_settings(160, 120, settings(screen_reflections));
            let model = Model::new(&offscreen.renderer, &scene).unwrap();
            let instance = Instance {
                model: &model,
                root: Mat4::IDENTITY,
                transforms: &[Mat4::IDENTITY],
                fixed: true,
                lenses: Lenses::ALL,
                show: Default::default(),
            };
            let pictures = [0., 0.4, 1.].map(|wetness| {
                offscreen.renderer.set_wetness(wetness);
                offscreen.render(&camera, &light, &[instance])
            });
            drop(model);
            offscreen.finish();
            pictures
        });
        // While it is dry, the setting changes nothing.
        assert!(with[0].difference(&without[0]) < 0.001);
        let [dry, damp, wet] = without
            .each_ref()
            .map(|picture| mean(picture, near.clone()));
        assert!(
            damp + 5. < dry && wet < dry,
            "{dry} dry, {damp} damp, {wet} wet"
        );
        let [plain, mirrored] = [&without[2], &with[2]].map(|p| mean(p, mirrors.clone()));
        assert!(
            mirrored > plain + 15.,
            "{mirrored} with the lamp, {plain} without"
        );
        // The lamp itself stays as it is.
        let [plain, mirrored] = [&without[2], &with[2]].map(|p| mean(p, 45..50));
        assert!((plain - mirrored).abs() < 1.5, "{plain} {mirrored}");
    }
}
