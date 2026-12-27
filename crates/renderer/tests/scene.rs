//! A synthetic scene that uses every feature of the scene renderer.

mod common;

use std::borrow::Cow;
use std::f32::consts::{FRAC_PI_2, PI};
use std::path::Path;

use acvk_renderer::ash::vk;
use acvk_renderer::glam::{Mat4, Vec2, Vec3};
use acvk_renderer::scene::{
    Camera, Lenses, Light, Material, Mesh, ModelData, Node, Sky, Surface, Texture, Vertex,
};
use acvk_renderer::{Instance, Model, Output, Settings};
use common::Offscreen;

/// Adds a rectangle around `center`; `right` and `up` are half its size, as seen from outside.
fn quad(data: &mut ModelData, center: Vec3, right: Vec3, up: Vec3) {
    let first = data.vertices.len() as u32;
    let normal = right.cross(up).normalize();
    for (x, y) in [(-1., 1.), (-1., -1.), (1., -1.), (1., 1.)] {
        data.vertices.push(Vertex {
            position: center + right * x + up * y,
            normal,
            uv: Vec2::new(x, -y) * 0.5 + 0.5,
            tangent: right.normalize(),
            sway: Default::default(),
        });
    }
    data.indices.extend([0, 1, 2, 0, 2, 3].map(|i| first + i));
}

fn cube(data: &mut ModelData, center: Vec3, half: f32) {
    for (normal, up) in [
        (Vec3::X, Vec3::Y),
        (-Vec3::X, Vec3::Y),
        (Vec3::Z, Vec3::Y),
        (-Vec3::Z, Vec3::Y),
        (Vec3::Y, Vec3::Z),
        (-Vec3::Y, Vec3::Z),
    ] {
        quad(
            data,
            center + normal * half,
            up.cross(normal) * half,
            up * half,
        );
    }
}

/// Everything that was added since the last mesh becomes a mesh.
fn mesh(data: &mut ModelData, node: usize, material: Material) {
    let first_index = data
        .meshes
        .last()
        .map_or(0, |m| m.first_index + m.index_count);
    data.meshes.push(Mesh {
        hidden: false,
        node,
        material: data.materials.len(),
        first_index,
        index_count: data.indices.len() as u32 - first_index,
        first_vertex: 0,
        cast_shadows: true,
        distances: (0., f32::INFINITY),
        lods: Vec::new(),
    });
    data.materials.push(material);
}

fn texture(size: u32, pixel: impl Fn(u32, u32) -> [u8; 4]) -> Texture<'static> {
    let pixels = (0..size * size).flat_map(|i| pixel(i % size, i / size));
    Texture {
        format: vk::Format::R8G8B8A8_UNORM,
        color: true,
        width: size,
        height: size,
        levels: vec![Cow::Owned(pixels.collect())],
    }
}

const CHECKER: usize = 0;
const DISC: usize = 1;
const BUMP: usize = 2;
const RED: usize = 3;
const BC1: usize = 4;
const GLASS: usize = 5;

fn textures() -> Vec<Texture<'static>> {
    let from_center = |x: u32, y: u32| Vec2::new(x as f32 - 31.5, y as f32 - 31.5) / 32.;
    let checker = texture(64, |x, y| match (x / 8 + y / 8) % 2 {
        0 => [200, 200, 200, 255],
        _ => [120, 120, 130, 255],
    });
    // Opaque inside the disc only.
    let disc = texture(64, |x, y| {
        let inside = from_center(x, y).length() < 0.8;
        [90, 170, 60, if inside { 255 } else { 0 }]
    });
    // A dome: normals point away from the centre, and green points down.
    let mut bump = texture(64, |x, y| {
        let at = from_center(x, y);
        let slope = if at.length() < 0.8 { at } else { Vec2::ZERO };
        let normal = slope.extend((1. - slope.length_squared()).sqrt());
        let [x, y, z] = ((normal * 0.5 + 0.5) * 255.)
            .to_array()
            .map(|c| c.round() as u8);
        [x, y, z, 255]
    });
    bump.color = false;
    let red = texture(1, |_, _| [220, 30, 30, 255]);
    // One block: colour 0 is pure green, and all pixels use it.
    let bc1 = Texture {
        format: vk::Format::BC1_RGBA_UNORM_BLOCK,
        color: true,
        width: 4,
        height: 4,
        levels: vec![Cow::Borrowed(&[0xe0, 0x07, 0, 0, 0, 0, 0, 0])],
    };
    let glass = texture(1, |_, _| [40, 60, 220, 128]);
    vec![checker, disc, bump, red, bc1, glass]
}

fn with_map(map: usize) -> Material {
    Material {
        diffuse_map: Some(map),
        ..Default::default()
    }
}

fn scene() -> ModelData<'static> {
    let mut data = ModelData {
        textures: textures(),
        ..Default::default()
    };
    let node = |name: &str, parent, transform| Node {
        name: name.into(),
        parent,
        transform,
    };
    data.nodes = vec![
        node("ROOT", None, Mat4::IDENTITY),
        node(
            "ARM",
            Some(0),
            Mat4::from_translation(Vec3::new(0., 1., 0.)),
        ),
        node(
            "HAND",
            Some(1),
            Mat4::from_translation(Vec3::new(1.5, 0., 0.)),
        ),
    ];
    quad(&mut data, Vec3::ZERO, Vec3::X * 5., -Vec3::Z * 5.);
    mesh(&mut data, 0, with_map(CHECKER));
    // Alpha 0 in the disc's corners is not a hole here, but shows the paint.
    cube(&mut data, Vec3::ZERO, 0.5);
    let painted = Material {
        detail_map: Some(RED),
        ..with_map(DISC)
    };
    mesh(&mut data, 1, painted);
    cube(&mut data, Vec3::ZERO, 0.25);
    mesh(&mut data, 2, with_map(BC1));
    // Three cards on the left, all facing the camera.
    let card = |data: &mut ModelData, x, y| {
        quad(data, Vec3::new(x, y, 2.), Vec3::X * 0.6, Vec3::Y * 0.6);
    };
    card(&mut data, -3.2, 0.8);
    let hole = Material {
        surface: Surface::AlphaTest,
        ..with_map(DISC)
    };
    mesh(&mut data, 0, hole);
    card(&mut data, -3.2, 2.2);
    let bump = Material {
        normal_map: Some(BUMP),
        roughness: 0.4,
        coat: 1.,
        ..Default::default()
    };
    mesh(&mut data, 0, bump);
    card(&mut data, 2.5, 0.8);
    let glass = Material {
        surface: Surface::Blend,
        glass: true,
        roughness: 0.1,
        ..with_map(GLASS)
    };
    mesh(&mut data, 0, glass);
    data
}

fn camera() -> Camera {
    Camera::look_at(Vec3::new(0., 4., 9.), Vec3::new(0., 1., 0.), 0.8)
}

fn light() -> Light {
    Light {
        sun_direction: Vec3::new(-0.3, 0.8, 0.5),
        ..Default::default()
    }
}

#[test]
fn draws_all_features() {
    let mut offscreen = Offscreen::new(480, 300);
    let model = Model::new(&offscreen.renderer, &scene()).unwrap();
    let mut transforms = model.transforms();
    transforms[model.node("ARM").unwrap()] *= Mat4::from_rotation_y(0.4);
    let instance = Instance {
        model: &model,
        root: Mat4::IDENTITY,
        transforms: &transforms,
        fixed: true,
        lenses: Lenses::ALL,
        show: Default::default(),
    };
    let picture = offscreen.render(&camera(), &light(), &[instance]);
    let again = offscreen.render(&camera(), &light(), &[instance]);
    assert!(picture == again, "two renders differ");
    let opaque = picture.pixels.chunks(4).all(|pixel| pixel[3] == 255);
    assert!(opaque, "textures must not change the target's alpha");

    let references = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/reference"));
    picture.check(references, "scene");
    drop(model);
    offscreen.finish();
}

/// Checks single features by what must be true, not against earlier output.
#[test]
fn light_shadow_and_transforms_are_right() {
    let mut offscreen = Offscreen::new(200, 200);
    let model = Model::new(&offscreen.renderer, &scene()).unwrap();
    let file = model.transforms();
    let down = Camera {
        up: -Vec3::Z,
        ..Camera::look_at(Vec3::new(0., 20., 0.), Vec3::ZERO, 2. * 0.25_f32.atan())
    };
    // From above, +x is right, +z is down, and 20 pixels are one metre on the ground.
    let instance = |transforms| Instance {
        model: &model,
        root: Mat4::IDENTITY,
        transforms,
        fixed: true,
        lenses: Lenses::ALL,
        show: Default::default(),
    };
    // The sun is at the left, at 45 degrees: the shadow of the cube falls to its right.
    let light = Light {
        sun_direction: Vec3::new(-1., 1., 0.),
        ..Default::default()
    };
    let up = offscreen.render(&down, &light, &[instance(&file)]);
    let ground = |x: f32, z: f32| {
        let pixel = |at: f32| (100. + at * 20.) as u32;
        up.brightness(pixel(x), pixel(z))
    };
    // Points of the same colour of the checker, whose squares are 1.25 wide.
    let (sunny, shady) = (ground(-1., -0.4), ground(1.2, -0.4 + 1.25));
    assert!(sunny > 120, "{sunny}");
    assert!(
        ground(1.5, 0.) * 3 < sunny * 2,
        "no shadow next to the cube"
    );
    assert!(shady.abs_diff(sunny) < 60, "{sunny}, {shady}");

    // Turning the arm by a quarter moves the hand from +x to -z.
    let mut turned = file.clone();
    turned[1] *= Mat4::from_rotation_y(FRAC_PI_2);
    let picture = offscreen.render(&down, &light, &[instance(&turned)]);
    let is_green = |[r, g, b]: [u8; 3]| g > 150 && r < 90 && b < 90;
    // The hand is 1.25 above the ground, so perspective puts it at 1.6 instead of 1.5.
    assert!(is_green(up.pixel(132, 100)) && !is_green(up.pixel(100, 68)));
    assert!(is_green(picture.pixel(100, 68)) && !is_green(picture.pixel(132, 100)));

    // Back faces are not drawn: from below, there is only background at the ground's edge.
    let below = Camera::look_at(Vec3::new(0., -20., 0.1), Vec3::ZERO, 0.5);
    let picture = offscreen.render(&below, &light, &[instance(&file)]);
    let empty = offscreen.render(&below, &light, &[]);
    let background = empty.pixel(30, 30);
    let corner = picture.pixel(30, 30);
    let differences = corner.iter().zip(background).map(|(a, b)| a.abs_diff(b));
    assert!(differences.max() <= Some(1), "{corner:?}, {background:?}");

    drop(model);
    offscreen.finish();
}

/// A dome must be brightest on the side of the sun, whichever way the texture lies.
#[test]
fn normal_maps_follow_the_texture() {
    let mut offscreen = Offscreen::new(100, 100);
    let camera = Camera::look_at(Vec3::new(0., 0., 5.), Vec3::ZERO, 2. * 0.2_f32.atan());
    for mirrored in [false, true] {
        for turn in 0..4 {
            let mut data = ModelData {
                textures: textures(),
                ..Default::default()
            };
            quad(&mut data, Vec3::ZERO, Vec3::X, Vec3::Y);
            let turn = Mat4::from_rotation_z(turn as f32 * FRAC_PI_2);
            for vertex in &mut data.vertices {
                let mut at = (vertex.uv - 0.5).extend(0.);
                // The direction of +u on the surface: the inverse of what is done to the uv.
                let mut tangent = turn.inverse().transform_vector3(Vec3::X);
                tangent.y = -tangent.y;
                at = turn.transform_vector3(at);
                if mirrored {
                    at.x = -at.x;
                    tangent = -tangent;
                }
                vertex.uv = at.truncate() + 0.5;
                vertex.tangent = tangent;
            }
            data.nodes.push(Node {
                name: "ROOT".into(),
                parent: None,
                transform: Mat4::IDENTITY,
            });
            let material = Material {
                normal_map: Some(BUMP),
                ..Default::default()
            };
            mesh(&mut data, 0, material);
            let model = Model::new(&offscreen.renderer, &data).unwrap();
            for sun in 0..4 {
                let angle = sun as f32 * FRAC_PI_2;
                let to_sun = Vec3::new(angle.cos(), angle.sin(), 0.);
                let light = Light {
                    sun_direction: to_sun + Vec3::Z * 0.5,
                    sky: Sky::Even(Vec3::ZERO),
                    ..Default::default()
                };
                let instance = Instance {
                    model: &model,
                    root: Mat4::IDENTITY,
                    transforms: &model.transforms(),
                    fixed: true,
                    lenses: Lenses::ALL,
                    show: Default::default(),
                };
                let picture = offscreen.render(&camera, &light, &[instance]);
                let at = |angle: f32| {
                    let (x, y) = (50. + 30. * angle.cos(), 50. - 30. * angle.sin());
                    picture.brightness(x as u32, y as u32)
                };
                let (near, far) = (at(angle), at(angle + PI));
                assert!(near > far + 60, "sun {to_sun}: {near} and {far}");
            }
            drop(model);
        }
    }
    offscreen.finish();
}

#[test]
fn wrong_references_are_errors() {
    let offscreen = Offscreen::new(16, 16);
    let fails = |change: fn(&mut ModelData)| {
        let mut data = scene();
        change(&mut data);
        Model::new(&offscreen.renderer, &data).is_err()
    };
    assert!(!fails(|_| {}));
    assert!(fails(|data| data.indices[0] = 60_000));
    assert!(fails(|data| data.meshes[0].index_count = 60_000));
    assert!(fails(|data| data.meshes[0].first_vertex = 60_000));
    assert!(fails(|data| data.meshes[0].material = 99));
    assert!(fails(|data| data.meshes[0].node = 99));
    assert!(fails(|data| data.nodes[0].parent = Some(0)));
    assert!(fails(|data| data.materials[0].normal_map = Some(99)));
    assert!(fails(|data| data.textures[0].levels[0]
        .to_mut()
        .truncate(8)));
    assert!(fails(|data| data.textures[0].levels.clear()));
    assert!(fails(|data| data.vertices.clear()));
    offscreen.finish();
}

/// A surface whose uv is the same everywhere has no texture gradient. lavapipe's anisotropic
/// filter gives NaN then.
#[test]
fn constant_uv_shows_the_texture() {
    let mut offscreen = Offscreen::new(20, 20);
    let mut data = ModelData {
        textures: textures(),
        ..Default::default()
    };
    quad(&mut data, Vec3::ZERO, Vec3::X, Vec3::Y);
    for vertex in &mut data.vertices {
        vertex.uv = Vec2::splat(0.5);
    }
    data.nodes.push(Node {
        name: "ROOT".into(),
        parent: None,
        transform: Mat4::IDENTITY,
    });
    let material = Material {
        diffuse_map: Some(CHECKER),
        ..Default::default()
    };
    mesh(&mut data, 0, material);
    let model = Model::new(&offscreen.renderer, &data).unwrap();
    let instance = Instance {
        model: &model,
        root: Mat4::IDENTITY,
        transforms: &model.transforms(),
        fixed: true,
        lenses: Lenses::ALL,
        show: Default::default(),
    };
    let camera = Camera::look_at(Vec3::Z * 3., Vec3::ZERO, 0.4);
    let picture = offscreen.render(&camera, &Light::default(), &[instance]);
    assert!(
        picture.brightness(10, 10) > 60,
        "{:?}",
        picture.pixel(10, 10)
    );
    drop(model);
    offscreen.finish();
}

/// Edges of triangles and of cut-outs must be smooth with several samples, and a hole must show
/// what is behind it.
#[test]
fn edges_are_smooth() {
    let mut data = ModelData {
        textures: textures(),
        ..Default::default()
    };
    data.nodes.push(Node {
        name: "ROOT".into(),
        parent: None,
        transform: Mat4::IDENTITY,
    });
    // Turned a bit, so that its edges cross the pixels.
    let turn = Mat4::from_rotation_z(0.2);
    let [right, up] = [Vec3::X, Vec3::Y].map(|axis| turn.transform_vector3(axis));
    let white = Material::default();
    let hole = Material {
        surface: Surface::AlphaTest,
        ..with_map(DISC)
    };
    quad(&mut data, Vec3::X * -1.2, right, up);
    mesh(&mut data, 0, white);
    quad(&mut data, Vec3::X * 1.2, right, up);
    mesh(&mut data, 0, hole);
    let camera = Camera::look_at(Vec3::Z * 10., Vec3::ZERO, 0.5);
    let light = Light {
        sky: Sky::Even(Vec3::X),
        ..Default::default()
    };
    for samples in [1, 4] {
        let settings = Settings {
            samples,
            glow: 0.,
            ..Default::default()
        };
        let mut offscreen = Offscreen::with_settings(200, 100, settings);
        let model = Model::new(&offscreen.renderer, &data).unwrap();
        let instance = Instance {
            model: &model,
            root: Mat4::IDENTITY,
            transforms: &model.transforms(),
            fixed: true,
            lenses: Lenses::ALL,
            show: Default::default(),
        };
        let picture = offscreen.render(&camera, &light, &[instance]);
        // The background is red, and both surfaces have less red and more green.
        let is_background = |[r, g, b]: [u8; 3]| r > 100 && g == 0 && b == 0;
        assert!(is_background(picture.pixel(0, 0)));
        for (name, columns, middle) in [("quad", 0..100, 76), ("disc", 100..200, 124)] {
            let green = picture.pixel(middle, 50)[1];
            let pixels = columns.flat_map(|x| (0..100).map(move |y| (x, y)));
            let mixed = pixels
                .map(|(x, y)| picture.pixel(x, y))
                .filter(|p| p[1] > 10 && p[1] + 10 < green)
                .count();
            if samples == 1 {
                assert_eq!(mixed, 0, "{name}");
            } else {
                assert!(mixed > 50, "{mixed} pixels at the edge of the {name}");
            }
        }
        // A corner of the card is a hole.
        assert!(is_background(picture.pixel(124 + 17, 50 - 21)));
        drop(model);
        offscreen.finish();
    }
}

/// The pre-pass must give the world's normals, for later passes.
#[test]
fn normals_are_those_of_the_world() {
    let settings = Settings {
        output: Output::Normals,
        ..Default::default()
    };
    let mut offscreen = Offscreen::with_settings(100, 100, settings);
    let mut data = ModelData::default();
    data.nodes.push(Node {
        name: "ROOT".into(),
        parent: None,
        transform: Mat4::from_rotation_y(FRAC_PI_2),
    });
    cube(&mut data, Vec3::ZERO, 1.);
    mesh(&mut data, 0, Material::default());
    let model = Model::new(&offscreen.renderer, &data).unwrap();
    let instance = Instance {
        model: &model,
        root: Mat4::IDENTITY,
        transforms: &model.transforms(),
        fixed: true,
        lenses: Lenses::ALL,
        show: Default::default(),
    };
    for normal in [Vec3::X, -Vec3::X, Vec3::Y, -Vec3::Y, Vec3::Z, -Vec3::Z] {
        let camera = Camera {
            up: normal.any_orthonormal_vector(),
            ..Camera::look_at(normal * 5., Vec3::ZERO, 0.8)
        };
        let picture = offscreen.render(&camera, &Light::default(), &[instance]);
        let found = Vec3::from(picture.pixel(50, 50).map(f32::from)) / 127.5 - 1.;
        assert!(found.distance(normal) < 0.02, "{found}, not {normal}");
        assert_eq!(picture.pixel(0, 0), [0; 3]);
    }
    drop(model);
    offscreen.finish();
}
