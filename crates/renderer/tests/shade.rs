//! What stands in the way of light: shadows with soft edges, things close to a surface, and baked light.

mod common;

use acvk_renderer::glam::{Mat4, UVec3, Vec2, Vec3};
use acvk_renderer::scene::{
    Camera, Lenses, Light, Material, Mesh, ModelData, Node, Sky, Surface, Vertex,
};
use acvk_renderer::volume::{Grid, Patch, RAYS, ray_directions, sun_directions};
use acvk_renderer::{Instance, LightVolume, Model, Occlusion, Settings};
use common::{Offscreen, Picture};

/// Boxes from corner to corner.
fn boxes(color: f32, boxes: &[(Vec3, Vec3)]) -> ModelData<'static> {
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
    for (low, high) in boxes {
        let (center, half) = ((low + high) / 2., (high - low) / 2.);
        for axis in 0..3 {
            for side in [-1., 1.] {
                let normal = Vec3::AXES[axis] * side;
                let up = Vec3::AXES[(axis + 1) % 3];
                let right = up.cross(normal);
                let first = data.vertices.len() as u32;
                for (x, y) in [(-1., 1.), (-1., -1.), (1., -1.), (1., 1.)] {
                    data.vertices.push(Vertex {
                        position: center + (normal + right * x + up * y) * half,
                        normal,
                        uv: Vec2::ZERO,
                        tangent: Vec3::ZERO,
                        sway: Default::default(),
                    });
                }
                data.indices.extend([0, 1, 2, 0, 2, 3].map(|i| first + i));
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

fn ground(color: f32) -> ModelData<'static> {
    boxes(
        color,
        &[(Vec3::new(-40., -1., -40.), Vec3::new(40., 0., 40.))],
    )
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

/// How many pixels of a row the edge of a shadow takes, from a fifth to four fifths of the light.
fn edge(picture: &Picture, y: u32) -> usize {
    let row: Vec<_> = (0..picture.width)
        .map(|x| picture.brightness(x, y))
        .collect();
    let (dark, bright) = (*row.iter().min().unwrap(), *row.iter().max().unwrap());
    assert!(bright > dark + 60, "no edge: {dark} to {bright}");
    let limits = [1, 4].map(|part| dark + (bright - dark) * part / 5);
    // Not what comes after the shadow.
    let darkest = row.iter().position(|x| *x <= dark + 3).unwrap();
    row[..darkest]
        .iter()
        .filter(|x| (limits[0]..limits[1]).contains(x))
        .count()
}

#[test]
fn shadows_get_softer_with_the_distance() {
    let settings = Settings {
        occlusion: Occlusion::Off,
        ..Default::default()
    };
    let mut offscreen = Offscreen::with_settings(300, 60, settings);
    let ground = Model::new(&offscreen.renderer, &ground(0.4)).unwrap();
    let light = Light {
        sun_direction: Vec3::new(1., 1., 0.),
        sky: Sky::Even(Vec3::splat(0.2)),
        ..Default::default()
    };
    let mut widths = Vec::new();
    for height in [0.1, 3., 12.] {
        // The shadow of the edge falls at x = 0.
        let (low, high) = (
            Vec3::new(height, height - 0.01, -4.),
            Vec3::new(height + 4., height, 4.),
        );
        let roof = Model::new(&offscreen.renderer, &boxes(0.4, &[(low, high)])).unwrap();
        // From the side, below the high roofs. The edge goes from the bottom to the top of the picture.
        let camera = Camera {
            up: -Vec3::Z,
            ..Camera::look_at(Vec3::new(-1., 1.5, 0.), Vec3::ZERO, 0.15)
        };
        let picture = offscreen.render(&camera, &light, &[still(&ground), still(&roof)]);
        widths.push(edge(&picture, 30));
        drop(roof);
    }
    // The sun is 0.0093 wide at a distance of 1. The edge of 12 m is 17 m away along the light, which falls at
    // 45 degrees, so its shadow is 0.22 m wide: about 40 pixels. Half of that is between the limits.
    let [near, middle, far] = widths[..] else {
        unreachable!()
    };
    assert!(
        near <= 4 && middle >= near && far > 2 * middle,
        "{widths:?}"
    );
    assert!((15..28).contains(&far), "{widths:?}");
    drop(ground);
    offscreen.finish();
}

/// With shadow maps that are much too coarse, thin things still have a shadow at their feet.
#[test]
fn small_things_shade_what_is_next_to_them() {
    let light = Light {
        sun_direction: Vec3::new(1., 0.7, 0.),
        sky: Sky::Even(Vec3::splat(0.05)),
        ..Default::default()
    };
    let camera = Camera::look_at(Vec3::new(-1., 3., 5.), Vec3::ZERO, 0.3);
    let [with, without] = [Occlusion::Fine, Occlusion::Off].map(|occlusion| {
        let settings = Settings {
            occlusion,
            shadow_size: 256,
            ..Default::default()
        };
        let mut offscreen = Offscreen::with_settings(200, 200, settings);
        let ground = Model::new(&offscreen.renderer, &ground(0.4)).unwrap();
        let curb = boxes(
            0.4,
            &[(Vec3::new(0., -0.1, -1.), Vec3::new(0.05, 0.06, 1.))],
        );
        let curb = Model::new(&offscreen.renderer, &curb).unwrap();
        let picture = offscreen.render(&camera, &light, &[still(&ground), still(&curb)]);
        drop((ground, curb));
        offscreen.finish();
        (80..100).map(|x| picture.brightness(x, 100)).min().unwrap()
    });
    assert!(with + 40 < without, "{with}, {without} without");
}

/// One brick over the ground, where everything is known.
fn volume(open: bool, wall: Vec3) -> LightVolume {
    let sun = Vec3::new(1., 1., 0.).normalize();
    let mut lit = [0; 2];
    for (i, direction) in sun_directions().iter().enumerate() {
        if direction.dot(sun) > 0.5 {
            lit[i / 32] |= 1 << (i % 32);
        }
    }
    let hits = ray_directions().map(|d| {
        if d.x < -0.3 {
            0
        } else if d.y > 0. {
            LightVolume::SKY
        } else {
            LightVolume::LAND
        }
    });
    LightVolume {
        corner: Vec3::new(-4., -1., -4.),
        grid: Grid::new(UVec3::ONE, [UVec3::ZERO]),
        open: vec![
            if open {
                [128, 128, 255, 128]
            } else {
                [0, 128, 128, 128]
            };
            125
        ],
        points: vec![0; 27],
        rays: vec![hits],
        faded: vec![0.],
        patches: vec![Patch {
            normal: Vec3::X,
            color: wall,
            sun: lit,
            point: 0,
        }],
    }
}

#[test]
fn baked_light_is_used_and_follows_the_sun() {
    let settings = Settings {
        occlusion: Occlusion::Off,
        ..Default::default()
    };
    let mut offscreen = Offscreen::with_settings(60, 60, settings);
    let ground = Model::new(&offscreen.renderer, &ground(0.5)).unwrap();
    // A wall that looks at the one of the volume, seen by a camera between them.
    let wall = boxes(0.5, &[(Vec3::new(2., 0., -3.), Vec3::new(2.2, 3., 3.))]);
    let wall = Model::new(&offscreen.renderer, &wall).unwrap();
    let instances = [still(&ground), still(&wall)];
    let camera = Camera::look_at(Vec3::new(-1., 1.5, 0.), Vec3::new(2., 1.5, 0.), 0.5);
    let light = |x| Light {
        sun_direction: Vec3::new(x, 1., 0.),
        ..Default::default()
    };
    let mut look = |volume: Option<LightVolume>, x| {
        offscreen
            .renderer
            .set_light_volume(volume.unwrap_or_default())
            .unwrap();
        offscreen
            .render(&camera, &light(x), &instances)
            .pixel(30, 30)
    };
    let red = Vec3::new(0.8, 0.05, 0.05);
    let field = look(None, 1.);
    let shut = look(Some(volume(false, Vec3::ZERO)), 1.);
    let [shut_red, open_red] = [false, true].map(|open| look(Some(volume(open, red)), 1.));
    let other_side = look(Some(volume(true, red)), -1.);
    // The light of the sky is gone.
    assert!(shut[2] + 40 < field[2], "{shut:?} {field:?}");
    // The sun shines on the red wall, and that lights ours.
    assert!(shut_red[0] > shut[0] + 40, "{shut_red:?} {shut:?}");
    assert!(shut_red[0] > shut_red[2] + 40, "{shut_red:?}");
    assert!(open_red[2] > shut_red[2] + 10, "{open_red:?} {shut_red:?}");
    // From behind it does not, but the sun shines on ours then, so compare the colours.
    let redness = |p: [u8; 3]| f32::from(p[0]) / f32::from(p[2]);
    assert!(
        redness(other_side) + 0.15 < redness(open_red),
        "{other_side:?} {open_red:?}"
    );

    let mut broken = volume(true, red);
    broken.points[3] = 7;
    assert!(offscreen.renderer.set_light_volume(broken).is_err());
    assert_eq!(volume(true, red).rays[0].len(), RAYS);
    drop((ground, wall));
    offscreen.finish();
}

/// The ground below and next to a thing that moves is darker than further away, also where the camera sees
/// nothing of the thing.
#[test]
fn moving_things_take_light_from_the_ground() {
    let settings = Settings {
        occlusion: Occlusion::Off,
        ..Default::default()
    };
    let mut offscreen = Offscreen::with_settings(200, 40, settings);
    let car = boxes(0.4, &[(Vec3::new(-0.8, 0., -2.), Vec3::new(0.8, 1.4, 2.))]);
    let car = Model::new(&offscreen.renderer, &car).unwrap();
    let light = Light {
        sun: 0.,
        sky: Sky::Even(Vec3::splat(0.5)),
        ..Default::default()
    };
    // The car is left of the picture.
    let place = Vec3::new(2.9, 0., 0.);
    let camera = Camera {
        up: -Vec3::Z,
        ..Camera::look_at(place + Vec3::Y * 2., place, 2. * 0.2_f32.atan())
    };
    // Marks on a road are blended, and in the shade too.
    for surface in [Surface::Opaque, Surface::Blend] {
        let mut ground = ground(0.4);
        ground.materials[0].surface = surface;
        let ground = Model::new(&offscreen.renderer, &ground).unwrap();
        let mut look = |fixed| {
            let car = Instance {
                fixed,
                ..still(&car)
            };
            let picture = offscreen.render(&camera, &light, &[still(&ground), car]);
            [5, 60, 195].map(|x| picture.brightness(x, 20))
        };
        let (moving, fixed) = (look(false), look(true));
        assert!(fixed.iter().all(|x| x.abs_diff(fixed[2]) < 3), "{fixed:?}");
        assert!(moving[0] + 15 < fixed[0], "{moving:?} {fixed:?}");
        assert!(moving[0] < moving[1] && moving[1] < moving[2], "{moving:?}");
        assert!(moving[2] + 12 > fixed[2], "{moving:?} {fixed:?}");
    }
    drop(car);
    offscreen.finish();
}
