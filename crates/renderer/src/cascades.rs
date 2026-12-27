//! Shadow maps of growing size around the camera, which together cover everything that it sees.

use glam::Vec3;
use glam::camera::rh;

use crate::frame::{MAX_CASCADES, View};
use crate::lens::Lens;

/// The first cascade reaches this far from the camera, in metres, or less in small worlds.
const FIRST_DISTANCE: f32 = 10.0;

/// How many of the maps are used.
pub(crate) fn count(reach: f32) -> usize {
    if reach < 500.0 { 2 } else { MAX_CASCADES }
}

/// One view for each cascade. Every point of the world within the camera's view is in one of them.
/// `sun` points towards it and has length 1. The world is within `corners`.
///
/// With less than 500 m for `reach`, there are two maps for that part of the view, and the others are empty.
///
/// The maps move in steps of whole texels, and their size does not depend on the camera's place and
/// direction. So shadows keep their edges when the camera moves.
pub(crate) fn cascades(
    lens: &Lens,
    sun: Vec3,
    corners: (Vec3, Vec3),
    size: u32,
    reach: f32,
) -> [View; MAX_CASCADES] {
    let (eye, forward) = (lens.eye, lens.middle().normalize());
    let up = if sun.y.abs() > 0.99 { Vec3::Z } else { Vec3::Y };
    let to_light = rh::view::look_to_mat4(Vec3::ZERO, -sun, up);

    // In rough steps, so that it rarely changes.
    let farthest = (corners.0 - eye).abs().max((corners.1 - eye).abs());
    let end = 2_f32.powf(farthest.length().clamp(1.0, 65536.0).log2().ceil());
    let (count, end) = (count(reach), end.min(reach));
    let first = if count < MAX_CASCADES {
        end / 7.0
    } else {
        FIRST_DISTANCE.min(end / 8.0)
    };
    let step = (end / first).powf(1.0 / (count - 1) as f32);

    // Towards the sun, everything in the world may cast shadows. The light looks along -z.
    let towards_sun = (0..8)
        .map(|i| {
            let pick = |axis: usize| [corners.0, corners.1][(i >> axis) & 1][axis];
            to_light
                .transform_point3(Vec3::new(pick(0), pick(1), pick(2)))
                .z
        })
        .fold(f32::MIN, f32::max);

    // From the centre of the view to its corners, at a distance of 1.
    let slope = lens.slope();
    let mut near = 0.0;
    std::array::from_fn(|i| {
        if i >= count {
            return View::default();
        }
        let far = first * step.powi(i as i32);
        let (middle, radius) = sphere_around(near, far, slope);
        near = far;
        // Texels at the border are not used, as their filter would reach over it.
        let radius = radius * (1.0 + 8.0 / size as f32);
        let texel = 2.0 * radius / size as f32;
        let center = to_light.transform_point3(eye + forward * middle);
        let snap = |x: f32| (x / texel).round() * texel;
        let (x, y) = (snap(center.x), snap(center.y));
        // The lens needs some depth even if the world has none.
        let front = -(towards_sun.max(center.z + radius) + 1.0);
        let back = -(center.z - radius);
        let projection = rh::proj::vulkan::orthographic(
            x - radius,
            x + radius,
            y - radius,
            y + radius,
            front,
            back,
        );
        View {
            matrix: projection * to_light,
            scale: 1.0 / texel,
            texel,
            reach: back - front,
            ..Default::default()
        }
    })
}

/// The distance of the centre, and the radius, of the smallest sphere around the part of a view
/// between two distances. `slope` is how far a corner is from the view's centre at distance 1.
fn sphere_around(near: f32, far: f32, slope: f32) -> (f32, f32) {
    let square = 1.0 + slope * slope;
    // As far from the near corners as from the far ones, but not beyond the end.
    let middle = (0.5 * (near + far) * square).min(far);
    (middle, (far - middle).hypot(far * slope))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::Camera;

    const SIZE: u32 = 2048;
    const WORLD: (Vec3, Vec3) = (Vec3::new(-900., -10., -700.), Vec3::new(800., 90., 600.));

    fn sun() -> Vec3 {
        Vec3::new(0.4, 0.6, 0.3).normalize()
    }

    fn camera(eye: Vec3, forward: Vec3) -> Camera {
        Camera::look_at(eye, eye + forward, 0.9)
    }

    /// Whether a point is in a map, and its depth there.
    fn depth(view: &View, point: Vec3) -> Option<f32> {
        let at = view.matrix.project_point3(point);
        (at.x.abs() <= 1. && at.y.abs() <= 1. && (0. ..=1.).contains(&at.z)).then_some(at.z)
    }

    #[test]
    fn everything_that_is_visible_is_in_a_cascade() {
        let camera = camera(Vec3::new(30., 2., -80.), Vec3::new(0.8, -0.1, 0.5));
        let aspect = 16. / 9.;
        let views = cascades(
            &Lens::of(&camera, aspect),
            sun(),
            WORLD,
            SIZE,
            f32::INFINITY,
        );
        let forward = camera.forward.normalize();
        let right = forward.cross(Vec3::Y).normalize();
        let up = right.cross(forward);
        let half = (camera.fov / 2.).tan();
        let mut first_used = 0;
        for distance in [0.1, 3., 9., 11., 50., 200., 700., 1000.] {
            for (x, y) in [(0., 0.), (-1., -1.), (-1., 1.), (1., -1.), (1., 1.)] {
                let point =
                    camera.eye + distance * (forward + right * x * half * aspect + up * y * half);
                let used = views.iter().position(|view| depth(view, point).is_some());
                let used = used.unwrap_or_else(|| panic!("{distance} m, {x}, {y}"));
                assert!(used >= first_used || (x, y) != (0., 0.));
                if (x, y) == (0., 0.) {
                    first_used = used;
                }
            }
        }
        assert_eq!(first_used, MAX_CASCADES - 1);
        // Fine near the camera, and much finer than one map for everything would be.
        assert!(views[0].texel < 0.015, "{}", views[0].texel);
    }

    #[test]
    fn small_views_have_two_maps() {
        let camera = camera(Vec3::ZERO, Vec3::Z);
        let views = cascades(&Lens::of(&camera, 1.0), sun(), WORLD, SIZE, 200.0);
        assert!(depth(&views[0], Vec3::Z * 25.0).is_some());
        assert!(depth(&views[0], Vec3::Z * 190.0).is_none());
        assert!(depth(&views[1], Vec3::Z * 190.0).is_some());
        assert_eq!(views[2].texel, 0.0);
    }

    #[test]
    fn casters_towards_the_sun_are_in_front() {
        let camera = camera(Vec3::ZERO, Vec3::Z);
        for view in cascades(&Lens::of(&camera, 1.5), sun(), WORLD, SIZE, f32::INFINITY) {
            let near = depth(&view, Vec3::Z).unwrap();
            let far_caster = Vec3::Z + sun() * 100.;
            // Closer to the sun is closer to 0.
            assert!(depth(&view, far_caster).unwrap() < near);
        }
    }

    #[test]
    fn maps_move_in_whole_texels() {
        let start = Vec3::new(30., 2., -80.);
        let before = cascades(
            &Lens::of(&camera(start, Vec3::Z), 1.5),
            sun(),
            WORLD,
            SIZE,
            f32::INFINITY,
        );
        let point = Vec3::new(31., 0., -75.);
        for i in 1..40 {
            let i = i as f32;
            let moved = camera(
                start + Vec3::new(0.013, 0.004, 0.031) * i,
                Vec3::new((i * 0.02).sin(), 0.01 * i, (i * 0.02).cos()),
            );
            let after = cascades(&Lens::of(&moved, 1.5), sun(), WORLD, SIZE, f32::INFINITY);
            for (before, after) in before.iter().zip(&after) {
                assert_eq!(before.texel, after.texel);
                let place = |view: &View| view.matrix.project_point3(point) * SIZE as f32 / 2.;
                let step = place(after) - place(before);
                for step in [step.x, step.y] {
                    assert!((step - step.round()).abs() < 0.02, "{step} texels");
                }
            }
        }
    }
}
