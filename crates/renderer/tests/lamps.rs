//! Lamps and the night: what must be true of them, without references.

mod common;

use std::f32::consts::PI;

use acvk_renderer::glam::{Mat4, Vec2, Vec3};
use acvk_renderer::scene::{
    Beam, Camera, Lamp, Lamps, Lenses, Light, Material, Mesh, ModelData, Node, Vertex,
};
use acvk_renderer::{Instance, Model, Settings};
use common::{Offscreen, Picture};

/// One mesh for each rectangle: its centre, and half its size to the right and up as seen from the front.
fn rectangles(material: Material, parts: &[(Vec3, Vec3, Vec3)]) -> ModelData<'static> {
    let mut data = ModelData {
        nodes: vec![Node {
            name: "ROOT".into(),
            parent: None,
            transform: Mat4::IDENTITY,
        }],
        materials: vec![material],
        ..Default::default()
    };
    for (i, (center, right, up)) in parts.iter().enumerate() {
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
        data.meshes.push(Mesh {
            hidden: false,
            node: 0,
            material: 0,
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

fn night() -> Light {
    Light {
        sun_direction: Vec3::new(0.3, -0.5, 0.2),
        ..Default::default()
    }
}

fn above(place: Vec3) -> Lamp {
    Lamp {
        position: place,
        direction: -Vec3::Y,
        color: Vec3::ONE,
        reach: 14.,
        beam: Beam::Cone {
            bright: 0.3,
            dark: 0.6,
        },
        shadows: true,
        fixed: true,
        indoors: false,
    }
}

fn still(model: &Model) -> Instance<'_> {
    Instance {
        model,
        root: Mat4::IDENTITY,
        transforms: &[Mat4::IDENTITY],
        fixed: true,
        lenses: Lenses::ALL,
        show: Default::default(),
    }
}

const GREY: Material = Material {
    color: 0.5,
    reflectance: 0.,
    roughness: 1.,
    ..Material::WHITE
};

/// 150 lamps in a grid over a floor each make a bright spot, and nothing else does. The right one of the clusters'
/// lists must reach every pixel, at all distances.
#[test]
fn many_lamps_shine_where_they_are() {
    const ROWS: i32 = 15;
    let floor = rectangles(GREY, &[(Vec3::ZERO, Vec3::X * 300., -Vec3::Z * 300.)]);
    let mut lamps = Vec::new();
    for x in 0..10 {
        for z in 0..ROWS {
            let place = Vec3::new(x as f32 * 12. - 54., 6., -6. - z as f32 * 12.);
            lamps.push(above(place));
        }
    }
    let camera = Camera::look_at(Vec3::new(3., 30., 25.), Vec3::new(0., 0., -40.), 0.9);
    let size = Vec2::new(480., 320.);
    let matrix = acvk_renderer::glam::camera::rh::proj::vulkan::perspective_infinite_reverse(
        camera.fov,
        size.x / size.y,
        camera.near,
    ) * acvk_renderer::glam::camera::rh::view::look_at_mat4(
        camera.eye,
        camera.eye + camera.forward,
        Vec3::Y,
    );
    let on_screen = |place: Vec3| {
        let at = (matrix.project_point3(place).truncate() * 0.5 + 0.5) * size;
        let inside = at.cmpge(Vec2::ONE).all() && at.cmplt(size - 1.).all();
        inside.then_some((at.x as u32, at.y as u32))
    };
    for samples in [1, 4] {
        let settings = Settings {
            samples,
            shadow_size: 512,
            ..Default::default()
        };
        let mut offscreen = Offscreen::with_settings(480, 320, settings);
        let model = Model::new(&offscreen.renderer, &floor).unwrap();
        offscreen.renderer.set_lamps(Lamps {
            lamps: lamps.clone(),
            ..Default::default()
        });
        let picture = offscreen.render(&camera, &night(), &[still(&model)]);
        let mut seen = 0;
        for lamp in &lamps {
            let below = lamp.position.with_y(0.);
            // Between four of them it is dark.
            let between = below + Vec3::new(6., 0., 6.);
            let (Some(lit), Some(dark)) = (on_screen(below), on_screen(between)) else {
                continue;
            };
            let [lit, dark] = [lit, dark].map(|(x, y)| picture.brightness(x, y));
            assert!(
                lit > 40 && lit > 3 * dark,
                "{below}: {lit}, {dark} beside it"
            );
            seen += 1;
        }
        assert!(seen > 100, "{seen} lamps in view");
        drop(model);
        offscreen.finish();
    }
}

/// Seen from above, with 10 pixels for a metre.
fn from_above() -> Camera {
    Camera {
        up: -Vec3::Z,
        ..Camera::look_at(Vec3::Y * 40., Vec3::ZERO, 2. * (10_f32 / 40.).atan())
    }
}

fn at(picture: &Picture, x: f32, z: f32) -> u32 {
    picture.brightness((100. + 10. * x) as u32, (100. + 10. * z) as u32)
}

#[test]
fn things_throw_shadows_in_the_light_of_lamps() {
    let mut offscreen = Offscreen::new(200, 200);
    let floor = rectangles(GREY, &[(Vec3::ZERO, Vec3::X * 30., -Vec3::Z * 30.)]);
    // A wall that nobody sees from above.
    let wall = rectangles(GREY, &[(Vec3::new(0., 1., 0.), Vec3::X * 2., Vec3::Y)]);
    let [floor, wall] = [floor, wall].map(|data| Model::new(&offscreen.renderer, &data).unwrap());
    let instances = [still(&floor), still(&wall)];
    let lamp = Lamp {
        direction: Vec3::new(0., -5., -4.),
        color: Vec3::splat(0.02),
        reach: 30.,
        beam: Beam::Cone {
            bright: 0.9,
            dark: 1.2,
        },
        ..above(Vec3::new(0., 5., 5.))
    };
    let mut render = |shadows| {
        offscreen.renderer.set_lamps(Lamps {
            lamps: vec![Lamp { shadows, ..lamp }],
            ..Default::default()
        });
        offscreen.render(&from_above(), &night(), &instances)
    };
    let (with, without) = (render(true), render(false));
    // Behind the wall, up to 3.3 m.
    let [shaded, lit] = [&with, &without].map(|picture| at(picture, 0., -1.5));
    assert!(
        shaded * 3 < lit * 2,
        "{shaded} in the shadow, {lit} without"
    );
    for (x, z) in [(0., 2.), (-4., -1.5), (0., -6.)] {
        let [a, b] = [&with, &without].map(|picture| at(picture, x, z));
        assert!(a.abs_diff(b) < 4, "{x} {z}: {a} {b}");
    }
    drop((floor, wall));
    offscreen.finish();
}

/// Turning on the headlights lights up the road, and leaves everything else as it was. Lamps of the track do make the picture
/// darker, as eyes get used to them.
#[test]
fn headlights_do_not_change_the_exposure() {
    let mut offscreen = Offscreen::new(200, 200);
    let floor = rectangles(GREY, &[(Vec3::ZERO, Vec3::X * 60., -Vec3::Z * 60.)]);
    let floor = Model::new(&offscreen.renderer, &floor).unwrap();
    let camera = Camera::look_at(Vec3::new(0., 1.5, 30.), Vec3::new(0., 1.5, 0.), 0.8);
    let lamp = Lamp {
        direction: Vec3::new(0., -0.02, -1.),
        color: Vec3::splat(5.),
        reach: 160.,
        beam: Beam::Low,
        fixed: false,
        ..above(Vec3::new(0., 0.8, 28.))
    };
    let mut render = |lamps| {
        offscreen.renderer.set_lamps(Lamps {
            lamps,
            ..Default::default()
        });
        let picture = offscreen.render(&camera, &night(), &[still(&floor)]);
        // The sky, and the ground ahead.
        [40, 125].map(|y| picture.brightness(100, y))
    };
    let dark = render(Vec::new());
    let headlights = render(vec![lamp]);
    let mast = render(vec![Lamp {
        fixed: true,
        ..lamp
    }]);
    // Some of the light spreads around what is bright.
    assert!(
        dark[0].abs_diff(headlights[0]) <= 2,
        "{dark:?} {headlights:?}"
    );
    assert!(headlights[1] > dark[1] + 40, "{dark:?} {headlights:?}");
    assert!(mast[0] < dark[0], "{dark:?} {mast:?}");
    drop(floor);
    offscreen.finish();
}

/// The low beam of a car lights the road ahead, and not what is higher than the lamp.
#[test]
fn low_beams_end_above() {
    let mut offscreen = Offscreen::new(200, 200);
    let wall = rectangles(
        GREY,
        &[(Vec3::new(0., 0., -20.), Vec3::X * 20., Vec3::Y * 20.)],
    );
    let wall = Model::new(&offscreen.renderer, &wall).unwrap();
    offscreen.renderer.set_lamps(Lamps {
        lamps: vec![Lamp {
            direction: -Vec3::Z,
            reach: 100.,
            beam: Beam::Low,
            ..above(Vec3::ZERO)
        }],
        ..Default::default()
    });
    let camera = Camera::look_at(Vec3::Z * 5., -Vec3::Z, 0.8);
    let picture = offscreen.render(&camera, &night(), &[still(&wall)]);
    let [above, below, beside] =
        [(100, 85), (100, 112), (170, 112)].map(|(x, y)| picture.brightness(x, y));
    assert!(
        below > 60 && above * 4 < below,
        "{above} above, {below} below"
    );
    assert!(beside < below && beside > above, "{beside} beside");
    drop(wall);
    offscreen.finish();
}

/// At night it is dark, but one can see something in the light of the moon. By day, lamps do nothing.
#[test]
fn nights_are_dark() {
    let mut offscreen = Offscreen::new(200, 200);
    let floor = rectangles(GREY, &[(Vec3::ZERO, Vec3::X * 30., -Vec3::Z * 30.)]);
    let floor = Model::new(&offscreen.renderer, &floor).unwrap();
    let instances = [still(&floor)];
    let day = Light::default();
    let [noon, moon] = [day, night()]
        .map(|light| at(&offscreen.render(&from_above(), &light, &instances), 0., 0.));
    assert!(
        moon > 5 && moon * 2 < noon,
        "{noon} by day, {moon} at night"
    );
    offscreen.renderer.set_lamps(Lamps {
        lamps: vec![Lamp {
            color: Vec3::splat(0.5),
            ..above(Vec3::Y * 6.)
        }],
        ..Default::default()
    });
    let lit = at(&offscreen.render(&from_above(), &day, &instances), 0., 0.);
    assert!(
        lit.abs_diff(noon) < 6,
        "{noon} without a lamp, {lit} with one"
    );
    // The sky goes on with the sun, in a thread, and ends up the same as at once.
    let late = |degrees: f32| Light {
        sun_direction: Vec3::new(0.6, (degrees / 180. * PI).tan(), 0.8),
        ..Default::default()
    };
    offscreen.render(&from_above(), &late(5.), &instances);
    let mut slow = 0;
    for i in 1..=200 {
        let picture = offscreen.render(
            &from_above(),
            &late(5. - (i as f32 * 0.02).min(1.)),
            &instances,
        );
        slow = at(&picture, 5., 5.);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    drop(offscreen.render(&from_above(), &day, &instances));
    let fast = at(
        &offscreen.render(&from_above(), &late(4.), &instances),
        5.,
        5.,
    );
    assert!(slow.abs_diff(fast) <= 2, "{slow} {fast}");
    drop(floor);
    offscreen.finish();
}
