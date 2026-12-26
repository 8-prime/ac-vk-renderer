//! A car that weaves down the main straight of Magione, and a camera that moves around it. It
//! stands in for the game's physics. Everything depends only on the frame number.

use std::f32::consts::TAU;

use acvk_state::{Camera, Car, State, VERSION};
use glam::{Mat4, Vec2, Vec3};

/// Between the two rows of the starting grid, on the asphalt.
const START: Vec3 = Vec3::new(-3.6, 4.995, 3.7);
/// Along the straight, as an angle from +z to +x.
const HEADING: f32 = 3.6885;
/// Metres per frame: 54 km/h at 60 Hz.
const STEP: f32 = 0.25;
/// Frames until the car starts again.
pub const PERIOD: u32 = 440;

/// Half the width of the weave, and its length.
const SWAY: f32 = 1.0;
const WAVE: f32 = 40.0;

/// The Abarth 500's wheels, from its model.
const WHEELS: [Vec3; 4] = [
    Vec3::new(0.697, 0.2956, 0.788),
    Vec3::new(-0.697, 0.2956, 0.788),
    Vec3::new(0.697, 0.2956, -1.513),
    Vec3::new(-0.697, 0.2956, -1.513),
];

pub fn state(frame: u32) -> State {
    let driven = (frame % PERIOD) as f32 * STEP;
    let phase = driven / WAVE * TAU;
    // Along the straight, and to its left.
    let at = Vec2::new(driven, SWAY * phase.sin());
    let slope = SWAY * TAU / WAVE * phase.cos();
    let curvature = -SWAY * (TAU / WAVE).powi(2) * phase.sin();
    let steer = ((WHEELS[0].z - WHEELS[2].z) * curvature).atan();

    let straight = Mat4::from_translation(START) * Mat4::from_rotation_y(HEADING);
    let body = straight
        * Mat4::from_translation(Vec3::new(at.y, 0.0, at.x))
        * Mat4::from_rotation_y(slope.atan());
    let wheels = std::array::from_fn(|i| {
        let steer = if i < 2 { steer } else { 0.0 };
        let hub = Mat4::from_translation(WHEELS[i]) * Mat4::from_rotation_y(steer);
        (body * hub).to_cols_array()
    });

    // Starts at the car's front right and goes around it once in a period.
    let angle = -0.75 - frame as f32 / PERIOD as f32 * TAU;
    let car = straight.transform_point3(Vec3::new(0.0, 0.6, driven));
    let offset = Vec3::new(angle.sin() * 5.5, 1.1, angle.cos() * 5.5);
    let eye = car + straight.transform_vector3(offset);
    State {
        version: VERSION,
        sequence: 0,
        frame,
        time: frame as f32 / 60.0,
        camera: Camera {
            eye: eye.to_array(),
            forward: (car - eye).to_array(),
            up: [0.0, 1.0, 0.0],
            fov: 45f32.to_radians(),
        },
        car: Car {
            body: body.to_cols_array(),
            wheels,
            rolled: [driven / WHEELS[0].y; 4],
        },
        sun: [0.0; 3],
        wetness: 0.0,
        lights: 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn car_drives_forwards_and_stays_in_view() {
        for frame in 0..PERIOD - 1 {
            let (now, next) = (state(frame), state(frame + 1));
            let body = Mat4::from_cols_array(&now.car.body);
            let place = |state: &State| Vec3::from_slice(&state.car.body[12..15]);
            // +z is the car's front.
            let moved = (place(&next) - place(&now)).normalize();
            assert!(moved.dot(body.z_axis.truncate()) > 0.999, "frame {frame}");
            // Not past the end of the grid, on a straight that is 10 m wide.
            let along = place(&now) - START;
            assert!(along.length() < 112.0);

            let camera = &now.camera;
            let to_car = place(&now) + Vec3::Y * 0.6 - Vec3::from(camera.eye);
            let forward = Vec3::from(camera.forward).normalize();
            assert!((4.0..7.0).contains(&to_car.length()), "frame {frame}");
            assert!(to_car.normalize().dot(forward) > 0.95, "frame {frame}");
        }
    }

    #[test]
    fn front_wheels_steer_into_the_curve() {
        // A quarter wave in, the car is at the left and turns to the right.
        let frame = (WAVE / 4.0 / STEP) as u32;
        let state = state(frame);
        let from_body = Mat4::from_cols_array(&state.car.body).inverse();
        let ahead = |i: usize| {
            let wheel = Mat4::from_cols_array(&state.car.wheels[i]);
            (from_body * wheel).z_axis
        };
        // +x is left.
        assert!(ahead(0).x < -0.03 && ahead(1).x < -0.03);
        assert!(ahead(2).x.abs() < 1e-4 && ahead(3).x.abs() < 1e-4);
    }
}
