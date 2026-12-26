//! What a picture shows: a window that one looks through from a point.

use glam::camera::rh;
use glam::{Mat4, Vec2, Vec3, Vec4};

use crate::scene::Camera;

/// The window of a camera is straight ahead. That of a mirror is not.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Lens {
    pub eye: Vec3,
    /// These have the length 1 and stand at right angles. The picture is parallel to `right` and `up`.
    pub forward: Vec3,
    pub right: Vec3,
    pub up: Vec3,
    /// Two corners of the window, at the distance 1.
    pub low: Vec2,
    pub high: Vec2,
    pub near: f32,
}

impl Lens {
    /// `aspect` is the width of the picture divided by its height.
    pub fn of(camera: &Camera, aspect: f32) -> Self {
        let forward = camera.forward.normalize_or(Vec3::Z);
        let to_view = rh::view::look_to_mat4(camera.eye, forward, camera.up);
        let half = (camera.fov / 2.0).tan();
        let high = Vec2::new(half * aspect, half);
        Self {
            eye: camera.eye,
            forward,
            right: to_view.row(0).truncate(),
            up: to_view.row(1).truncate(),
            low: -high,
            high,
            near: camera.near,
        }
    }

    /// Half of the window's size, at the distance 1.
    pub fn half(&self) -> Vec2 {
        (self.high - self.low) / 2.0
    }

    /// Towards the middle of the window. It is there at a distance of 1 along `forward`.
    pub fn middle(&self) -> Vec3 {
        let middle = (self.low + self.high) / 2.0;
        self.forward + self.right * middle.x + self.up * middle.y
    }

    /// From the world to clip space. The depth is reversed: 1 is near, 0 is infinitely far.
    pub fn matrix(&self) -> Mat4 {
        let row = |axis: Vec3| axis.extend(-axis.dot(self.eye));
        let depth = row(self.forward);
        let (half, middle) = (self.half(), (self.low + self.high) / 2.0);
        let x = (row(self.right) - depth * middle.x) / half.x;
        let y = (depth * middle.y - row(self.up)) / half.y;
        Mat4::from_cols(x, y, Vec4::W * self.near, depth).transpose()
    }

    /// The tangent of the angle between the middle and the farthest corner.
    pub fn slope(&self) -> f32 {
        // Without the directions of the axes, so that it stays exactly the same when the camera turns.
        let middle = ((self.low + self.high) / 2.0).extend(1.0).normalize();
        let corners = [
            self.low,
            self.high,
            Vec2::new(self.low.x, self.high.y),
            Vec2::new(self.high.x, self.low.y),
        ];
        let slopes = corners.map(|corner| {
            let corner = corner.extend(1.0);
            let along = corner.dot(middle);
            (corner - middle * along).length() / along.max(1e-3)
        });
        slopes.into_iter().fold(0.0, f32::max)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_camera_sees_what_the_usual_matrix_says() {
        let camera = Camera::look_at(Vec3::new(3., 2., -5.), Vec3::new(-1., 0., 4.), 0.8);
        let lens = Lens::of(&camera, 1.7);
        let usual = rh::proj::vulkan::perspective_infinite_reverse(camera.fov, 1.7, camera.near)
            * rh::view::look_to_mat4(camera.eye, camera.forward.normalize(), camera.up);
        for point in [Vec3::ZERO, Vec3::new(2., 1., 7.), Vec3::new(-9., -3., 60.)] {
            let (a, b) = (lens.matrix() * point.extend(1.), usual * point.extend(1.));
            assert!((a - b).abs().max_element() < 1e-3, "{a} {b}");
        }
        assert!((lens.slope() - 0.4_f32.tan() * 1.7_f32.hypot(1.)).abs() < 1e-3);
    }

    #[test]
    fn a_window_may_be_at_the_side() {
        let straight = Lens::of(&Camera::look_at(Vec3::ZERO, Vec3::Z, 1.0), 1.0);
        let lens = Lens {
            low: Vec2::new(0.5, -0.2),
            high: Vec2::new(1.5, 0.4),
            ..straight
        };
        let corner = (lens.forward + lens.right * 1.5 + lens.up * 0.4) * 7.0;
        let at = lens.matrix().project_point3(corner);
        assert!((at.truncate() - Vec2::new(1., -1.)).length() < 1e-4, "{at}");
        let middle = lens.matrix().project_point3(lens.middle() * 3.0);
        assert!(middle.truncate().length() < 1e-4, "{middle}");
    }
}
