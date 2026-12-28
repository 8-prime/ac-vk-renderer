//! Models that come while others are drawn, and what several of them can share.

mod common;

use std::borrow::Cow;
use std::sync::atomic::{AtomicBool, Ordering};

use acvk_renderer::ash::vk;
use acvk_renderer::glam::{Mat4, Vec2, Vec3};
use acvk_renderer::scene::{
    Camera, Lamps, Lens, Lenses, Light, Material, Mesh, ModelData, Node, Sky, Texture, Vertex,
};
use acvk_renderer::{Instance, Model, Part, Settings, Show};
use common::{Offscreen, Picture};

/// A square of 2 m that faces +z, as many triangles as asked for, all with the only texture.
fn square(color: [u8; 4], cells: u32) -> ModelData<'static> {
    let mut data = ModelData {
        nodes: vec![Node {
            name: "ROOT".into(),
            parent: None,
            transform: Mat4::IDENTITY,
        }],
        materials: vec![Material {
            diffuse_map: Some(0),
            ..Default::default()
        }],
        textures: vec![texture(color)],
        ..Default::default()
    };
    let row = cells + 1;
    for y in 0..row {
        for x in 0..row {
            let at = Vec2::new(x as f32, y as f32) / cells as f32 * 2. - 1.;
            data.vertices.push(Vertex {
                position: at.extend(0.),
                normal: Vec3::Z,
                uv: Vec2::splat(0.5),
                tangent: Vec3::ZERO,
                sway: Default::default(),
            });
            if x < cells && y < cells {
                let i = y * row + x;
                data.indices
                    .extend([i, i + 1, i + row, i + row, i + 1, i + row + 1]);
            }
        }
    }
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
    data
}

fn texture(color: [u8; 4]) -> Texture<'static> {
    Texture {
        format: vk::Format::R8G8B8A8_UNORM,
        color: true,
        width: 1,
        height: 1,
        levels: vec![Cow::Owned(color.to_vec())],
    }
}

fn at(model: &Model, x: f32) -> Instance<'_> {
    Instance {
        model,
        root: Mat4::from_translation(Vec3::X * x),
        transforms: &[Mat4::IDENTITY],
        fixed: true,
        lenses: Lenses::NONE,
        show: Default::default(),
    }
}

const GREEN: [u8; 4] = [20, 200, 20, 255];
const BLUE: [u8; 4] = [20, 20, 200, 255];

fn even_light() -> Light {
    Light {
        sun: 0.,
        sky: Sky::Even(Vec3::ONE),
        ..Default::default()
    }
}

fn offscreen() -> Offscreen {
    let settings = Settings {
        shadow_size: 512,
        glow: 0.,
        ..Default::default()
    };
    Offscreen::with_settings(120, 60, settings)
}

/// The picture has two places, 2.4 m apart. The channel that is the brightest at each.
fn seen(offscreen: &mut Offscreen, instances: &[Instance]) -> [usize; 2] {
    let camera = Camera::look_at(Vec3::Z * 6., Vec3::ZERO, 0.6);
    let picture: Picture = offscreen.render(&camera, &even_light(), instances);
    [41, 79].map(|x| {
        let pixel = picture.pixel(x, 30);
        (0..3).max_by_key(|i| pixel[*i]).unwrap()
    })
}

/// The shared buffers grow several times meanwhile. No frame may notice, and validation must have nothing to say.
#[test]
fn models_are_loaded_while_others_are_drawn() {
    let mut offscreen = offscreen();
    let first = Model::new(&offscreen.renderer, &square(GREEN, 1)).unwrap();
    let uploader = offscreen.renderer.uploader();
    let done = AtomicBool::new(false);
    let more = std::thread::scope(|scope| {
        let loading = scope.spawn(|| {
            let models = (0..12).map(|_| uploader.model(&square(BLUE, 200), &[]));
            let models: Result<Vec<_>, _> = models.collect();
            done.store(true, Ordering::Release);
            models.unwrap()
        });
        let mut frames = 0;
        while !done.load(Ordering::Acquire) || frames < 3 {
            let instances = [at(&first, -1.2), at(&first, 1.2)];
            assert_eq!(seen(&mut offscreen, &instances), [1, 1], "frame {frames}");
            frames += 1;
        }
        loading.join().unwrap()
    });
    for model in &more {
        let instances = [at(&first, -1.2), at(model, 1.2)];
        assert_eq!(seen(&mut offscreen, &instances), [1, 2]);
    }
    drop((more, first));
    offscreen.finish();
}

/// A second paint does not need the geometry again, and outlives the model that it was made from.
#[test]
fn painted_models_share_the_geometry() {
    let mut offscreen = offscreen();
    let uploader = offscreen.renderer.uploader();
    let green = uploader.model(&square(GREEN, 1), &[]).unwrap();
    let mut paint = square(BLUE, 1);
    paint.vertices.clear();
    paint.indices.clear();
    let blue = uploader.painted(&green, &paint, &[]).unwrap();
    // The same with a texture that is there already.
    let shared = uploader.textures(&[texture(BLUE)]).unwrap();
    paint.textures.clear();
    let shared = uploader.painted(&green, &paint, &shared).unwrap();
    for other in [&blue, &shared] {
        assert_eq!(
            seen(&mut offscreen, &[at(&green, -1.2), at(other, 1.2)]),
            [1, 2]
        );
    }
    drop((green, shared));
    assert_eq!(
        seen(&mut offscreen, &[at(&blue, -1.2), at(&blue, 1.2)]),
        [2, 2]
    );
    paint.materials.push(Material::default());
    assert!(uploader.painted(&blue, &paint, &[]).is_err());
    paint.materials.truncate(1);
    assert!(
        uploader.painted(&blue, &paint, &[]).is_err(),
        "without its texture"
    );
    drop(blue);
    offscreen.finish();
}

/// One car brakes and the other does not, although both have the same model.
#[test]
fn lamps_are_on_for_each_instance() {
    let mut offscreen = offscreen();
    let mut data = square([90, 90, 90, 255], 1);
    data.materials[0].lens = Some(Lens::BrakeLight);
    let model = Model::new(&offscreen.renderer, &data).unwrap();
    offscreen.renderer.set_lamps(Lamps {
        lamps: Vec::new(),
        lenses: [0., 0., 3., 0., 0.],
    });
    let braking = Instance {
        lenses: Lenses::NONE.with(Lens::BrakeLight),
        ..at(&model, 1.2)
    };
    let headlights = Instance {
        lenses: Lenses::NONE.with(Lens::Headlight),
        ..at(&model, -1.2)
    };
    let camera = Camera::look_at(Vec3::Z * 6., Vec3::ZERO, 0.6);
    let picture = offscreen.render(&camera, &even_light(), &[headlights, braking]);
    let [dark, bright] = [41, 79].map(|x| picture.brightness(x, 30));
    assert!(bright > dark + 25, "{dark} {bright}");
    // Although the lens itself is grey.
    let [red, green, blue] = picture.pixel(79, 30);
    assert!(red > green.max(blue) + 60, "{red} {green} {blue}");
    drop(model);
    offscreen.finish();
}

/// A model has two squares. An instance says which of them it shows, and how much each shines.
#[test]
fn meshes_are_shown_and_shine_for_each_instance() {
    let mut offscreen = offscreen();
    let mut data = square([90, 90, 90, 255], 1);
    data.nodes.push(Node {
        name: "RIGHT".into(),
        parent: Some(0),
        transform: Mat4::from_translation(Vec3::X * 2.4),
    });
    let right = Mesh {
        node: 1,
        ..data.meshes[0].clone()
    };
    data.meshes.push(right);
    let model = Model::new(&offscreen.renderer, &data).unwrap();
    let transforms = model.transforms();
    let camera = Camera::look_at(Vec3::Z * 6., Vec3::ZERO, 0.6);
    let mut look = |show, moon: bool| {
        let instance = Instance {
            transforms: &transforms,
            show,
            ..at(&model, -1.2)
        };
        let light = match moon {
            true => Light {
                sun_direction: -Vec3::Y,
                ..Default::default()
            },
            false => even_light(),
        };
        let picture = offscreen.render(&camera, &light, &[instance]);
        [41, 79].map(|x| picture.brightness(x, 30))
    };
    let [left, right] = look(Show::Usual, false);
    assert!(left.abs_diff(right) < 3, "{left} {right}");
    let empty = look(Show::None, false);
    let part = |shown, glow| Part {
        shown,
        glow: Vec3::splat(glow),
        inside: false,
    };
    let parts = [part(false, 1.), part(true, 1.)];
    for moon in [false, true] {
        let dark = look(Show::Usual, moon)[1];
        let [left, right] = look(Show::Each(&parts), moon);
        assert!(right > dark + 40, "{moon}: {dark} {right}");
        assert_eq!(look(Show::One(1, Vec3::ONE), moon), [left, right]);
        assert!(moon || left == empty[0], "{left} {empty:?}");
    }
    drop(model);
    offscreen.finish();
}
