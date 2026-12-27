//! Renders the real car and track. References come from AC's files, so they stay in `out/`: the
//! first run stores them, later runs compare. Other checks do not depend on earlier output.

mod common;
#[path = "../../renderer/tests/common/mod.rs"]
mod offscreen;

use std::path::{Path, PathBuf};

use acvk_content::cars::look;
use acvk_content::kn5::{Kind, Kn5};
use acvk_content::models::Files;
use acvk_content::plants::Pictures;
use acvk_content::world::{Track, World};
use acvk_renderer::scene::{Camera, Lenses, Light};
use acvk_renderer::{Instance, Model};
use acvk_state::{Car, State};
use glam::{Mat4, Vec3};
use offscreen::{Offscreen, Picture};

const SKIN: &str = "0_white_scorpion";

fn load(offscreen: &Offscreen, files: &Files) -> Model {
    let (data, remarks) = files.model().unwrap();
    // Every texture that a material names is there, in a format that we read.
    assert!(remarks.is_empty(), "{remarks:#?}");
    Model::new(&offscreen.renderer, &data).unwrap()
}

fn car(assets: &Path) -> PathBuf {
    assets.join("content/cars/abarth500")
}

fn track(assets: &Path) -> PathBuf {
    assets.join("content/tracks/magione")
}

fn still<'a>(model: &'a Model, transforms: &'a [Mat4]) -> Instance<'a> {
    Instance {
        model,
        root: Mat4::IDENTITY,
        transforms,
        fixed: false,
        lenses: Lenses::ALL,
        show: Default::default(),
    }
}

fn compare(picture: &Picture, name: &str) {
    let references = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../../out/reference"));
    let path = references.join(format!("{name}.png"));
    if !path.exists() {
        picture.save(&path);
        eprintln!("new reference, look at it: {}", path.display());
    }
    picture.check(references, name);
}

fn is_red([r, g, b]: [u8; 3]) -> bool {
    r > 90 && u32::from(r) > 2 * u32::from(g.max(b))
}

/// Seen from above, with 100 pixels for a metre at the height of the bonnet.
fn from_above(height: f32) -> (Camera, impl Fn(f32, f32) -> (u32, u32)) {
    let (distance, half) = (20., 2.5_f32);
    let camera = Camera {
        // +z, the front, is up in the picture. +x, the car's left, is left.
        up: Vec3::Z,
        ..Camera::look_at(
            Vec3::Y * (height + distance),
            Vec3::ZERO,
            2. * (half / distance).atan(),
        )
    };
    let pixel = |x: f32, z: f32| ((250. - x * 100.) as u32, (250. - z * 100.) as u32);
    (camera, pixel)
}

#[test]
fn car_is_painted_and_not_mirrored() {
    let Some(assets) = common::assets() else {
        return;
    };
    let mut offscreen = Offscreen::new(500, 500);
    let model = load(&offscreen, &Files::car(&car(&assets), Some(SKIN)).unwrap());
    let red_car = Files::car(&car(&assets), Some("red_white")).unwrap();
    let red_car = load(&offscreen, &red_car);
    let transforms = model.transforms();
    let light = Light {
        // From the side, so that the paint does not reflect it to the camera.
        sun_direction: Vec3::new(0., 0.6, -1.),
        ..Default::default()
    };
    let (camera, pixel) = from_above(0.9);
    let picture = offscreen.render(&camera, &light, &[still(&model, &transforms)]);

    // AC's own preview picture of this skin shows a red scorpion on the bonnet, on the car's left.
    let red_on_bonnet = |side: f32| {
        let spots = (0..60).flat_map(|x| (0..60).map(move |z| (x as f32, z as f32)));
        spots
            .filter(|(x, z)| {
                let (x, y) = pixel(side * (0.1 + x * 0.01), 0.6 + z * 0.01);
                is_red(picture.pixel(x, y))
            })
            .count()
    };
    let (left, right) = (red_on_bonnet(1.), red_on_bonnet(-1.));
    assert!(
        left > 50 && right < 5,
        "red pixels: {left} left, {right} right"
    );

    // The paint is a texture of the skin. The spot is on the roof.
    let (x, y) = pixel(0., -0.5);
    let [r, g, b] = picture.pixel(x, y);
    assert!(r > 150 && r.abs_diff(g) < 20 && g.abs_diff(b) < 30);
    let red = offscreen.render(&camera, &light, &[still(&red_car, &red_car.transforms())]);
    assert!(is_red(red.pixel(x, y)), "{:?}", red.pixel(x, y));
    drop((model, red_car));
    offscreen.finish();
}

#[test]
fn car_views() {
    let Some(assets) = common::assets() else {
        return;
    };
    let mut offscreen = Offscreen::new(960, 540);
    let model = load(&offscreen, &Files::car(&car(&assets), Some(SKIN)).unwrap());
    let light = |x, z| Light {
        sun_direction: Vec3::new(x, 0.8, z),
        ..Default::default()
    };
    let mut transforms = model.transforms();
    let camera = Camera::look_at(Vec3::new(-4.2, 1.6, 4.6), Vec3::Y * 0.6, 0.55);
    let front = offscreen.render(&camera, &light(-0.5, 0.5), &[still(&model, &transforms)]);
    compare(&front, "car-front");
    let camera = Camera::look_at(Vec3::new(3., 1.6, -4.4), Vec3::new(0., 0.65, -0.3), 0.6);
    let rear = offscreen.render(&camera, &light(0.5, -0.5), &[still(&model, &transforms)]);
    compare(&rear, "car-rear");
    let camera = Camera::look_at(Vec3::new(0., 1.15, -0.75), Vec3::new(0.05, 0.75, 0.6), 1.3);
    let inside = offscreen.render(&camera, &light(-0.3, 0.9), &[still(&model, &transforms)]);
    compare(&inside, "car-inside");

    // Turning a wheel changes the picture around that wheel only.
    let wheel = model.node("WHEEL_RF").expect("the front right wheel");
    let camera = Camera::look_at(Vec3::new(-6., 0.6, 0.), Vec3::Y * 0.6, 0.6);
    let before = offscreen.render(&camera, &light(-0.5, 0.), &[still(&model, &transforms)]);
    transforms[wheel] *= Mat4::from_rotation_x(0.5);
    let after = offscreen.render(&camera, &light(-0.5, 0.), &[still(&model, &transforms)]);
    // Seen from the car's right, +z is to the right. The scale is at the wheel's distance.
    let scale = 270. / 0.3_f32.tan() / 5.3;
    let center = (480. + 0.788 * scale, 270. + (0.6 - 0.296) * scale);
    let mut changed = 0;
    for y in 0..540 {
        for x in 0..960 {
            if before.brightness(x, y).abs_diff(after.brightness(x, y)) > 8 {
                changed += 1;
                let distance = (x as f32 - center.0).hypot(y as f32 - center.1);
                assert!(distance < 0.36 * scale, "a change at {x},{y}");
            }
        }
    }
    assert!(changed > 300, "{changed} pixels changed");
    drop(model);
    offscreen.finish();
}

#[test]
fn car_on_track() {
    let Some(assets) = common::assets() else {
        return;
    };
    // The reference has them.
    if Pictures::load().directory().is_none() {
        eprintln!("skipped: run scripts/setup-assets.sh");
        return;
    }
    let mut offscreen = Offscreen::new(960, 540);
    let (ground, _) = Track::load(&mut offscreen.renderer, &track(&assets), None).unwrap();
    let model = load(&offscreen, &Files::car(&car(&assets), Some(SKIN)).unwrap());
    let transforms = model.transforms();

    let start = hotlap_start(&track(&assets));
    let root = Mat4::from_translation(start) * Mat4::from_rotation_y(211_f32.to_radians());
    let light = Light {
        ..Default::default()
    };
    let car = Instance {
        model: &model,
        root,
        transforms: &transforms,
        fixed: false,
        lenses: Lenses::ALL,
        show: Default::default(),
    };
    let empty = ground.instances(false);
    let full: Vec<_> = empty.iter().copied().chain([car]).collect();
    let camera = Camera::look_at(
        start + Vec3::new(4.5, 1.5, -4.8),
        start + Vec3::new(0., 0.6, 0.),
        0.8,
    );
    let picture = offscreen.render(&camera, &light, &full);
    compare(&picture, "car-on-track");
    let camera = Camera {
        near: 1.,
        ..Camera::look_at(Vec3::new(0., 120., -250.), Vec3::ZERO, 1.)
    };
    compare(&offscreen.render(&camera, &light, &empty), "track");

    // From above: the car's shadow falls away from the sun, on asphalt, which is grey.
    let camera = Camera {
        up: Vec3::Z,
        ..Camera::look_at(start + Vec3::Y * 30., start, 0.4)
    };
    let without = offscreen.render(&camera, &light, &empty);
    let with = offscreen.render(&camera, &light, &full);
    // Next to the start.
    let [r, g, b] = without.pixel(480, 330);
    assert!(
        r > 25 && r.abs_diff(g) < 15 && g.abs_diff(b) < 15,
        "asphalt: {r} {g} {b}"
    );
    // Pixels per metre. As +z is up in the picture, +x is left.
    let scale = 270. / 0.2_f32.tan() / 30.;
    let sun = light.sun_direction;
    let away = |x: u32, y: u32| (x as f32 - 480.) * sun.x + (y as f32 - 270.) * sun.z;
    let (mut away_from_sun, mut to_sun) = (0, 0);
    for y in 0..540 {
        for x in 0..960 {
            let distance = (x as f32 - 480.).hypot(y as f32 - 270.) / scale;
            let (sunny, shady) = (without.brightness(x, y), with.brightness(x, y));
            // Darker, but not black, as there is ambient light. The windows count too, on both
            // sides.
            if distance < 4. && shady * 5 < sunny * 4 && shady * 8 > sunny {
                *(if away(x, y) > 0. {
                    &mut away_from_sun
                } else {
                    &mut to_sun
                }) += 1;
            }
        }
    }
    assert!(
        away_from_sun > 300 && away_from_sun > 2 * to_sun,
        "shadow: {away_from_sun} pixels away from the sun, {to_sun} towards it"
    );
    drop((ground, model));
    offscreen.finish();
}

/// Where the track's own data puts a car, moved down to the asphalt.
fn hotlap_start(track: &Path) -> Vec3 {
    let data = std::fs::read(track.join("magione.kn5")).unwrap();
    let kn5 = Kn5::parse(&data).unwrap();
    let node = kn5.root.find("AC_HOTLAP_START_0").expect("the start");
    let Kind::Transform(transform) = node.kind else {
        panic!("the start is not a transform");
    };
    transform.w_axis.truncate().with_y(5.)
}

/// Places the car through the state, with the wheels where the file has them. The picture must
/// be the same as with the plain transforms of the file.
#[test]
fn the_state_places_car_and_camera() {
    let Some(assets) = common::assets() else {
        return;
    };
    let mut offscreen = Offscreen::new(480, 270);
    let renderer = &mut offscreen.renderer;
    let (track, car) = (track(&assets), car(&assets));
    let (mut world, log) = World::load(renderer, &track, None, &car, Some(SKIN)).unwrap();
    assert!(
        log.iter().any(|line| line.starts_with("car abarth500 ")),
        "{log:?}"
    );
    let (ground, _) = Track::load(&mut offscreen.renderer, &track, None).unwrap();
    let model = load(&offscreen, &Files::car(&car, Some(SKIN)).unwrap());
    let mut transforms = model.transforms();

    let at = Vec3::new(-20., 5., -28.);
    let body = Mat4::from_translation(at) * Mat4::from_rotation_y(2.5);
    let wheel = |i: usize| {
        let node = model.node(["WHEEL_LF", "WHEEL_RF", "WHEEL_LR", "WHEEL_RR"][i]);
        body * transforms[node.unwrap()]
    };
    let look = look(&car, Some(SKIN)).unwrap();
    let mut state = State {
        frame: 0,
        time: 0.0,
        camera: acvk_state::Camera {
            eye: (at + Vec3::new(5., 1.5, 0.)).to_array(),
            forward: [-5., -1., 0.],
            up: [0., 1., 0.],
            fov: 0.7,
        },
        focused: Some(0),
        cars: vec![Car {
            flags: acvk_state::PRESENT,
            body: body.to_cols_array(),
            wheels: std::array::from_fn(|i| wheel(i).to_cols_array()),
            look,
            ..Car::EMPTY
        }],
        sun: [0.; 3],
        wetness: 0.,
        lights: 0,
        poses: Vec::new(),
        weather: None,
    };
    let view = world.view(&state);
    let (camera, light) = (view.camera, view.light);
    let placed = offscreen.render(&camera, &light, &view.instances);
    let expected = |offscreen: &mut Offscreen, transforms: &[Mat4]| {
        let car = Instance {
            model: &model,
            root: body,
            transforms,
            fixed: false,
            lenses: Lenses::ALL,
            show: Default::default(),
        };
        let instances: Vec<_> = ground.instances(false).into_iter().chain([car]).collect();
        offscreen.render(&camera, &light, &instances)
    };
    let plain = expected(&mut offscreen, &transforms);
    assert!(
        placed.difference(&plain) < 0.0005,
        "{}",
        placed.difference(&plain)
    );

    // A wheel that rolls forwards moves its top forwards: +y turns to +z, for the disc too.
    state.cars[0].rolled[1] = 0.6;
    let view = world.view(&state);
    let rolled = offscreen.render(&camera, &light, &view.instances);
    let turn = Mat4::from_rotation_x(0.6);
    assert!(turn.transform_vector3(Vec3::Y).z > 0.);
    for name in ["WHEEL_RF", "DISC_RF"] {
        transforms[model.node(name).unwrap()] *= turn;
    }
    let plain = expected(&mut offscreen, &transforms);
    assert!(
        rolled.difference(&plain) < 0.0005,
        "{}",
        rolled.difference(&plain)
    );
    assert!(
        rolled.difference(&placed) > 0.0005,
        "the wheel did not roll"
    );
    drop((world, ground, model));
    offscreen.finish();
}
