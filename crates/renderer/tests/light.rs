//! Light and materials, checked against numbers that must come out, not against earlier pictures.

mod common;

use std::f32::consts::PI;

use acvk_renderer::glam::{Mat4, Vec2, Vec3};
use acvk_renderer::scene::{Camera, Lenses, Light, Material, Mesh, ModelData, Node, Sky, Vertex};
use acvk_renderer::{Instance, Model, Occlusion, Settings};
use common::{Offscreen, Picture};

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

fn finish(data: &mut ModelData) {
    data.meshes.push(Mesh {
        hidden: false,
        node: 0,
        material: 0,
        first_index: 0,
        index_count: data.indices.len() as u32,
        first_vertex: 0,
        cast_shadows: true,
        distances: (0., f32::INFINITY),
        lods: Vec::new(),
    });
}

/// A ball around the origin with a radius of 1.
fn ball(material: Material) -> ModelData<'static> {
    const RINGS: u32 = 48;
    let mut data = model(material);
    for ring in 0..=RINGS {
        for column in 0..=2 * RINGS {
            let (around, down) = (column as f32 / RINGS as f32, ring as f32 / RINGS as f32);
            let ((z, x), (level, up)) = ((around * PI).sin_cos(), (down * PI).sin_cos());
            let normal = Vec3::new(x * level, up, z * level);
            data.vertices.push(Vertex {
                position: normal,
                normal,
                uv: Vec2::ZERO,
                tangent: Vec3::ZERO,
                sway: Default::default(),
            });
        }
    }
    let row = 2 * RINGS + 1;
    for ring in 0..RINGS {
        for column in 0..2 * RINGS {
            let a = ring * row + column;
            let b = a + row;
            data.indices.extend([a, a + 1, b, a + 1, b + 1, b]);
        }
    }
    finish(&mut data);
    data
}

/// Walls, each as its centre, and half its size to the right and up as seen from the front.
fn walls(material: Material, walls: &[(Vec3, Vec3, Vec3)]) -> ModelData<'static> {
    let mut data = model(material);
    for &(center, right, up) in walls {
        let first = data.vertices.len() as u32;
        for (x, y) in [(-1., 1.), (-1., -1.), (1., -1.), (1., 1.)] {
            data.vertices.push(Vertex {
                position: center + right * x + up * y,
                normal: right.cross(up).normalize(),
                uv: Vec2::ZERO,
                tangent: Vec3::ZERO,
                sway: Default::default(),
            });
        }
        data.indices.extend([0, 1, 2, 0, 2, 3].map(|i| first + i));
    }
    finish(&mut data);
    data
}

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

/// How much `graded` in tone.glsl brightens a light, and how much stronger it makes its colour, if that is not strong already.
fn grade(light: f32) -> (f32, f32) {
    let smoothstep = |low: f32, high: f32, x: f32| {
        let t = ((x - low) / (high - low)).clamp(0., 1.);
        t * t * (3. - 2. * t)
    };
    let part = smoothstep(-4.322, -1.322, light.log2());
    let color = 1.18 - 0.18 * smoothstep(0.4, 1.5, light);
    (1.2 + (1.42 - 1.2) * part, color)
}

/// Undoes the grade, the curve and the encoding of the picture: the light times the exposure. Not for the dark
/// start of the curve.
fn linear(picture: &Picture, x: u32, y: u32) -> Vec3 {
    let decode = |value: u8| {
        let value = f32::from(value) / 255.;
        let light = ((value + 0.055) / 1.055).powf(2.4);
        assert!((0.22..0.97).contains(&light), "{light}");
        // The straight part ends here, and highlights come close to 1 slowly.
        const END: f32 = 0.532;
        if light < END {
            light
        } else {
            END - (1. - END) * ((1. - light) / (1. - END)).ln()
        }
    };
    let graded = Vec3::from(picture.pixel(x, y).map(decode));
    let bright = graded.dot(Vec3::new(0.2126, 0.7152, 0.0722));
    // More light is always brighter, so halving finds it.
    let (mut low, mut high) = (0., bright);
    for _ in 0..30 {
        let middle = 0.5 * (low + high);
        if middle * grade(middle).0 < bright {
            low = middle;
        } else {
            high = middle;
        }
    }
    let (gain, color) = grade(low);
    low + (graded / gain - low) / color
}

/// A white surface in even light sends back all of it, whatever it is made of. So it cannot be seen
/// before a sky of the same light.
#[test]
fn white_things_vanish_in_even_light() {
    let settings = Settings {
        occlusion: Occlusion::Off,
        ..Default::default()
    };
    let mut offscreen = Offscreen::with_settings(120, 120, settings);
    let camera = Camera::look_at(Vec3::Z * 4., Vec3::ZERO, 0.6);
    let light = Light {
        sun: 0.,
        sky: Sky::Even(Vec3::splat(0.3)),
        ..Default::default()
    };
    let empty = offscreen.render(&camera, &light, &[]);
    let material = |metallic, roughness, coat| Material {
        metallic,
        roughness,
        coat,
        ..Default::default()
    };
    for (name, material) in [
        ("matt", material(0., 1., 0.)),
        ("plastic", material(0., 0.3, 0.)),
        ("paint", material(0., 0.5, 1.)),
        ("chrome", material(1., 0., 0.)),
        ("satin metal", material(1., 0.5, 0.)),
        ("rough metal", material(1., 1., 0.)),
        (
            "leaves",
            Material {
                translucency: 0.4,
                reflectance: 0.,
                ..material(0., 0.6, 0.)
            },
        ),
    ] {
        let model = Model::new(&offscreen.renderer, &ball(material)).unwrap();
        let picture = offscreen.render(&camera, &light, &[at(&model, Vec3::ZERO)]);
        let differences = picture.pixels.iter().zip(&empty.pixels);
        let most = differences.map(|(a, b)| a.abs_diff(*b)).max().unwrap();
        // One step is the pattern against bands.
        assert!(most <= 3, "{name}: off by {most}");
        // It is there: the same thing in grey does show.
        let grey = Material {
            color: 0.5,
            ..material
        };
        let grey = Model::new(&offscreen.renderer, &ball(grey)).unwrap();
        let picture = offscreen.render(&camera, &light, &[at(&grey, Vec3::ZERO)]);
        assert!(
            picture.brightness(60, 60) + 20 < empty.brightness(60, 60),
            "{name}"
        );
        drop((model, grey));
    }
    offscreen.finish();
}

/// A grey card must look as bright as its share of the light says, in the sun and in the shade.
#[test]
fn a_grey_card_reflects_its_share() {
    let settings = Settings {
        occlusion: Occlusion::Off,
        ..Default::default()
    };
    let mut offscreen = Offscreen::with_settings(100, 100, settings);
    // The card lies flat, and a roof stands over its right half, out of the camera's sight.
    let card = |color, reflectance| Material {
        color,
        reflectance,
        roughness: 1.,
        ..Default::default()
    };
    let (x, z) = (Vec3::X, -Vec3::Z);
    let flat = |material| walls(material, &[(Vec3::ZERO, x * 5., z * 5.)]);
    let camera = Camera {
        up: -Vec3::Z,
        ..Camera::look_at(Vec3::Y * 3., Vec3::ZERO, 0.8)
    };
    let roof = walls(card(0., 0.), &[(Vec3::new(5., 6., 0.), x * 5., z * 5.)]);
    let roof = Model::new(&offscreen.renderer, &roof).unwrap();
    let elevation = 80_f32.to_radians();
    let light = |sun, sky| Light {
        sun_direction: Vec3::new(0., elevation.sin(), elevation.cos()),
        sun,
        sky,
        ..Default::default()
    };

    // The sun of an even sky has the strength 4 on a surface that faces it. This sky gives the ground
    // the same amount of light. So the sun must double the light on the card.
    let sky = Sky::Even(Vec3::splat(4. * elevation.sin() / PI));
    let model = Model::new(&offscreen.renderer, &flat(card(0.25, 0.))).unwrap();
    let [both, sky_alone] = [1., 0.].map(|sun| {
        let picture = offscreen.render(&camera, &light(sun, sky), &[at(&model, Vec3::ZERO)]);
        linear(&picture, 50, 50).y
    });
    assert!((both / sky_alone - 2.).abs() < 0.04, "{both} {sky_alone}");
    drop(model);

    // A real sky: the ratio of the cards is that of their colours, and the shade is blue.
    let mut cards = Vec::new();
    for color in [0.18, 0.27] {
        let model = Model::new(&offscreen.renderer, &flat(card(color, 0.))).unwrap();
        let light = light(1., Sky::SUMMER);
        let instances = [at(&model, Vec3::ZERO), at(&roof, Vec3::ZERO)];
        let picture = offscreen.render(&camera, &light, &instances);
        cards.push(linear(&picture, 20, 50));
        if color == 0.27 {
            // The sky gives about a fifth of what sun and sky give together. The card there is too
            // dark for `linear`, so it only counts that it is much darker and blue.
            let [r, g, b] = picture.pixel(80, 50);
            let [sunny, _, _] = picture.pixel(20, 50);
            assert!(
                r < sunny / 2 && r > sunny / 8,
                "{r} in the shade, {sunny} in the sun"
            );
            assert!(b > g && g > r, "the shade is not blue: {r} {g} {b}");
            let sunny = picture.pixel(20, 50);
            let spread = sunny.iter().max().unwrap() - sunny.iter().min().unwrap();
            assert!(spread < 14, "grey has a colour in the sun: {sunny:?}");
        }
        drop(model);
    }
    let ratio = cards[1].y / cards[0].y;
    assert!((ratio - 1.5).abs() < 0.04, "{ratio}");
    drop(roof);
    offscreen.finish();
}

/// Occlusion darkens the corner of two walls in the light of the sky, and nothing else: not the light
/// of the sun, and not a flat wall.
#[test]
fn occlusion_takes_from_the_sky_only() {
    let corner = walls(
        Material {
            color: 0.4,
            reflectance: 0.,
            ..Default::default()
        },
        &[
            (Vec3::new(0., 0., 0.), Vec3::X * 5., -Vec3::Z * 5.),
            (Vec3::new(0., 5., -1.), Vec3::X * 5., Vec3::Y * 5.),
        ],
    );
    let camera = Camera::look_at(Vec3::new(0., 3., 5.), Vec3::new(0., 0.2, -0.5), 0.7);
    let sky = Light {
        sun: 0.,
        sky: Sky::Even(Vec3::splat(0.5)),
        ..Default::default()
    };
    let sun = Light {
        sun_direction: Vec3::new(0.2, 1., 1.),
        sky: Sky::Even(Vec3::ZERO),
        ..Default::default()
    };
    // In both pictures, the corner is a horizontal line in the upper half.
    let mut pictures = Vec::new();
    for occlusion in [Occlusion::Off, Occlusion::Fast, Occlusion::Fine] {
        for samples in [1, 4] {
            let settings = Settings {
                occlusion,
                samples,
                ..Default::default()
            };
            let mut offscreen = Offscreen::with_settings(200, 200, settings);
            let model = Model::new(&offscreen.renderer, &corner).unwrap();
            let instances = [at(&model, Vec3::ZERO)];
            let shaded = offscreen.render(&camera, &sky, &instances);
            let sunny = offscreen.render(&camera, &sun, &instances);
            pictures.push((occlusion, shaded, sunny));
            drop(model);
            offscreen.finish();
        }
    }
    let (_, plain, plain_sunny) = pictures[0].clone();
    for (occlusion, shaded, sunny) in &pictures[1..] {
        assert!(sunny.difference(&plain_sunny) < 0.001);
        let column: Vec<_> = (0..200).map(|y| shaded.brightness(100, y)).collect();
        let darkest = *column.iter().min().unwrap();
        let open = plain.brightness(100, 195);
        // Far from the corner it is as bright as without.
        assert!(
            column[195].abs_diff(open) <= 6,
            "{occlusion:?}: {} {open}",
            column[195]
        );
        if *occlusion == Occlusion::Off {
            assert!(darkest + 4 > open);
        } else {
            // In the corner, half of the sky is left, plus what the walls send to each other.
            assert!(
                darkest + 25 < open,
                "{occlusion:?}: {darkest}, {open} in the open"
            );
            assert!(
                darkest * 2 > open,
                "{occlusion:?}: {darkest}, {open} in the open"
            );
        }
    }
}

/// A mirror shows a red wall that a probe has captured, on the right side, and the sky elsewhere.
/// Things that move are left out.
#[test]
fn probes_show_the_surroundings() {
    let mut offscreen = Offscreen::with_settings(
        160,
        160,
        Settings {
            car_sides: 0,
            ..Default::default()
        },
    );
    let red = Material {
        color: 0.,
        emissive: 0.,
        ..Default::default()
    };
    // Black walls: they stand out from the sky, whatever the light is.
    let wall = walls(red, &[(Vec3::new(8., 0., 0.), Vec3::Z * 9., Vec3::Y * 9.)]);
    let other = walls(
        red,
        &[(Vec3::new(-8., 0., 0.), -Vec3::Z * 9., Vec3::Y * 9.)],
    );
    let mirror = ball(Material {
        metallic: 1.,
        roughness: 0.,
        ..Default::default()
    });
    let [wall, other, mirror] =
        [wall, other, mirror].map(|data| Model::new(&offscreen.renderer, &data).unwrap());
    let camera = Camera::look_at(Vec3::Z * 5., Vec3::ZERO, 0.5);
    let light = Light {
        sun: 0.,
        ..Default::default()
    };
    let moving = Instance {
        fixed: false,
        lenses: Lenses::ALL,
        ..at(&other, Vec3::ZERO)
    };
    let ball = Instance {
        fixed: false,
        lenses: Lenses::ALL,
        ..at(&mirror, Vec3::ZERO)
    };
    let instances = [at(&wall, Vec3::ZERO), moving, ball];

    // Half a radius to the side, the ball's surface reflects at 60 degrees: sideways and back.
    let sides = |picture: &Picture| {
        let radius = 80. / 0.25_f32.tan() / 5.;
        let offset = (0.6 * radius) as u32;
        [80 + offset, 80 - offset].map(|x| picture.brightness(x, 70))
    };
    let [right, left] = sides(&offscreen.render(&camera, &light, &instances));
    assert!(right > 50 && left > 50, "without probes: {right} {left}");

    offscreen.renderer.set_probes(&[Vec3::ZERO]).unwrap();
    assert_eq!(offscreen.renderer.missing_probes(), 1);
    // One side per frame.
    for i in 0..6 {
        assert_eq!(offscreen.renderer.missing_probes(), 1, "{i}");
        offscreen.render(&camera, &light, &instances);
    }
    assert_eq!(offscreen.renderer.missing_probes(), 0);
    let slow = offscreen.render(&camera, &light, &instances);
    let [right, left] = sides(&slow);
    assert!(right < 25 && left > 50, "with a probe: {right} {left}");

    // Another sun makes the probe useless, and catching up gives the same as going slowly.
    let evening = Light {
        sun_direction: Vec3::new(1., 0.2, 0.),
        ..light
    };
    offscreen.render(&camera, &evening, &instances);
    assert_eq!(offscreen.renderer.missing_probes(), 1);
    offscreen.renderer.catch_up(1);
    let fast = offscreen.render(&camera, &light, &instances);
    assert_eq!(offscreen.renderer.missing_probes(), 0);
    assert!(fast.difference(&slow) < 0.001, "{}", fast.difference(&slow));
    drop((wall, other, mirror));
    offscreen.finish();
}

/// A mirror that moves shows what is around it now, without itself, and in the right place although the cube is
/// captured in its middle.
#[test]
fn moving_things_mirror_what_is_around_them() {
    let settings = Settings {
        car_sides: 1,
        ..Default::default()
    };
    let mut offscreen = Offscreen::with_settings(160, 160, settings);
    let black = Material {
        color: 0.,
        reflectance: 0.,
        ..Default::default()
    };
    let wall = walls(
        black,
        &[
            (Vec3::new(8., 0., 0.), Vec3::Z * 9., Vec3::Y * 9.),
            (Vec3::new(8., 0., 0.), -Vec3::Z * 9., Vec3::Y * 9.),
        ],
    );
    let mirror = ball(Material {
        metallic: 1.,
        roughness: 0.,
        ..Default::default()
    });
    let [wall, mirror] = [wall, mirror].map(|data| Model::new(&offscreen.renderer, &data).unwrap());
    let light = Light {
        sun: 0.,
        ..Default::default()
    };
    let radius = 80. / 0.25_f32.tan() / 5.;
    let offset = (0.6 * radius) as u32;
    let mut sides = |x: f32| {
        let place = Vec3::X * x;
        let camera = Camera::look_at(place + Vec3::Z * 5., place, 0.5);
        let ball = Instance {
            fixed: false,
            lenses: Lenses::ALL,
            ..at(&mirror, place)
        };
        let picture = offscreen.render(&camera, &light, &[at(&wall, Vec3::ZERO), ball]);
        [80 + offset, 80 - offset].map(|x| picture.brightness(x, 70))
    };
    let [right, left] = sides(0.);
    assert!(right < 25 && left > 50, "left of the wall: {right} {left}");
    // It jumps, so all sides are captured at once.
    let [right, left] = sides(16.);
    assert!(right > 50 && left < 25, "right of the wall: {right} {left}");
    // It moves back slowly. One side per frame is enough for that.
    let mut last = [0; 2];
    for i in 1..=16 {
        last = sides(16. + i as f32);
    }
    let [right, left] = last;
    assert!(right > 50 && left > 25, "far from the wall: {right} {left}");
    drop((wall, mirror));
    offscreen.finish();
}

/// Cubes are too coarse for stars. On the car they were large white flecks.
#[test]
fn moving_things_do_not_mirror_stars() {
    let mut offscreen = Offscreen::new(160, 160);
    let mirror = ball(Material {
        metallic: 1.,
        roughness: 0.,
        ..Default::default()
    });
    let mirror = Model::new(&offscreen.renderer, &mirror).unwrap();
    let light = Light {
        sun_direction: Vec3::new(0.3, -0.5, 0.5),
        ..Default::default()
    };
    let camera = Camera::look_at(Vec3::new(0., 5., 1.), Vec3::ZERO, 0.4);
    let ball = Instance {
        fixed: false,
        lenses: Lenses::ALL,
        ..at(&mirror, Vec3::ZERO)
    };
    let picture = offscreen.render(&camera, &light, &[ball]);
    // The sky behind the stars is smooth, so each pixel is like the mean of its neighbours.
    let pixels = (50..110).flat_map(|y| (50..110).map(move |x| (x, y)));
    let spots = pixels.map(|(x, y)| {
        let around = picture.brightness(x - 3, y) + picture.brightness(x + 3, y);
        (2 * picture.brightness(x, y)).abs_diff(around) / 2
    });
    let worst = spots.max().unwrap();
    assert!(worst < 10, "a spot of {worst}");
    drop(mirror);
    offscreen.finish();
}

/// The mirror of a car shows what is behind it: things on the left are on the left. The glass in the model points to
/// the ground, as if nobody had adjusted it.
#[test]
fn mirrors_show_what_is_behind() {
    let mut offscreen = Offscreen::new(200, 120);
    let plain = |color, emissive| Material {
        color,
        reflectance: 0.,
        emissive,
        ..Default::default()
    };
    // The car looks along +z. Seen from it, +x is on the left. Both walls face it.
    let half = |x: f32| (Vec3::new(x, 0., -12.), Vec3::X * 6., Vec3::Y * 12.);
    let white = walls(plain(1., 1.), &[half(6.)]);
    let black = walls(plain(0., 0.), &[half(-6.)]);
    // Glass in front of a dark box, which gives the car its size.
    let glass = (
        Vec3::new(0., 1.3, 0.),
        -Vec3::X * 0.1,
        Vec3::new(0., 0.04, -0.02),
    );
    let mirror = walls(
        Material {
            mirror: true,
            metallic: 1.,
            roughness: 0.,
            ..Default::default()
        },
        &[glass],
    );
    let seats = walls(
        plain(0.1, 0.),
        &[(Vec3::new(0., 0., -2.), -Vec3::X * 0.8, -Vec3::Z * 1.5)],
    );
    let mut car = seats;
    let first_vertex = car.vertices.len() as u32;
    let first_index = car.indices.len() as u32;
    car.vertices.extend(&mirror.vertices);
    car.indices.extend(&mirror.indices);
    car.materials.extend(mirror.materials.clone());
    car.meshes.push(Mesh {
        material: 1,
        first_vertex,
        first_index,
        ..mirror.meshes[0].clone()
    });
    // Up to the roof.
    car.vertices[0].position.y = 1.5;
    let [white, black, car] =
        [white, black, car].map(|data| Model::new(&offscreen.renderer, &data).unwrap());
    let eye = Vec3::new(0.3, 1.1, -0.5);
    let camera = Camera::look_at(eye, glass.0, 0.25);
    // Turned and somewhere else, as cars are.
    let place = Mat4::from_translation(Vec3::new(30., 2., 7.)) * Mat4::from_rotation_y(0.7);
    let camera = Camera {
        eye: place.transform_point3(camera.eye),
        forward: place.transform_vector3(camera.forward),
        ..camera
    };
    let there = |model, fixed| Instance {
        root: place,
        fixed,
        ..at(model, Vec3::ZERO)
    };
    let instances = [there(&white, true), there(&black, true), there(&car, false)];
    let light = Light {
        sun: 0.,
        ..Default::default()
    };
    let picture = offscreen.render(&camera, &light, &instances);
    let (left, right) = (picture.brightness(75, 60), picture.brightness(125, 60));
    assert!(left > 150 && right < 30, "{left} left, {right} right");
    // From further away, a small part of the picture is enough. Nothing beyond that may be seen.
    let middle = place.transform_point3(glass.0);
    let camera = Camera {
        eye: middle + (camera.eye - middle) * 3.5,
        ..camera
    };
    let picture = offscreen.render(&camera, &light, &instances);
    let (left, right) = (picture.brightness(93, 60), picture.brightness(107, 60));
    assert!(
        left > 150 && right < 30,
        "far away: {left} left, {right} right"
    );
    drop((white, black, car));
    offscreen.finish();
}

/// Far things fade into the colour of the sky behind them, and near ones do not.
#[test]
fn haze_hides_what_is_far() {
    let mut offscreen = Offscreen::new(100, 100);
    let dark = Material {
        color: 0.,
        reflectance: 0.,
        ..Default::default()
    };
    let camera = Camera::look_at(Vec3::Y * 2., Vec3::new(0., 2., -10.), 0.5);
    let mut last = 0;
    for (distance, part) in [(10., 0.0..0.12), (3000., 0.3..0.8), (60_000., 0.93..1.05)] {
        let size = distance * 0.1;
        let wall = [(Vec3::new(0., 2., -distance), Vec3::X * size, Vec3::Y * size)];
        let model = Model::new(&offscreen.renderer, &walls(dark, &wall)).unwrap();
        let picture = offscreen.render(&camera, &Light::default(), &[at(&model, Vec3::ZERO)]);
        // The top edge of the wall is at 10 / 25.5 of the half height.
        let (wall, sky) = (picture.brightness(50, 45), picture.brightness(50, 25));
        let share = wall as f32 / sky as f32;
        assert!(part.contains(&share), "{distance} m: {wall} before {sky}");
        assert!(wall > last || distance == 10.);
        last = wall;
        drop(model);
    }
    offscreen.finish();
}
