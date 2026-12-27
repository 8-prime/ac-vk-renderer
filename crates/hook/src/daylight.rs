//! Where the sun is at any time of the day. The game only has times from 8:00 to 18:00, and its sun stops there.
//! Ours is the same one within these hours, and goes on around the world, so that night falls and ends.

use acvk_content::ini;
use glam::{Mat3, Vec3};

/// The game tells the time by the angle of its sun: 0 at 13:00, and 16 degrees more each hour.
const HOUR: f32 = 16.0;
const DAY: f32 = 24.0 * HOUR;
/// In degrees, before and after noon. The game's sun does not go further.
const LAST: f32 = 80.0;
/// The lamps of the track are on while the sun is lower than this, as the height of a direction of length 1.
const LAMPS: f32 = 0.06;

/// The angle that the launcher asks for: beyond those of the game, it has to ask for another one as well.
pub fn wanted(race: &str) -> Option<f32> {
    let sections = ini::parse(race);
    let light = sections.iter().find(|section| section.name == "LIGHTING")?;
    let angle: f32 = light.get("__CM_UNCLAMPED_SUN_ANGLE")?.parse().ok()?;
    angle.is_finite().then_some(angle)
}

/// The angle that is meant. `game`: what the game has, which may be the end of its own day instead.
pub fn meant(game: f32, wanted: Option<f32>) -> f32 {
    let night = |angle: &f32| game.abs() > LAST - 1.0 && angle.abs() > LAST;
    wanted.filter(night).unwrap_or(game)
}

/// How far the angle has moved after some seconds in the game.
pub fn moved(seconds: f32) -> f32 {
    seconds / 3600.0 * HOUR
}

/// The same time of the day as an angle from 0:00 to 24:00, as the game cannot tell others.
pub fn today(angle: f32) -> f32 {
    /// Of 0:00.
    const FIRST: f32 = -13.0 * HOUR;
    if (FIRST..FIRST + DAY).contains(&angle) {
        angle
    } else {
        FIRST + (angle - FIRST).rem_euclid(DAY)
    }
}

/// Towards the sun. `pitch` and `heading` are those of the track, in degrees.
pub fn sun(angle: f32, pitch: f32, heading: f32) -> Vec3 {
    let hours = (angle / HOUR + 12.0).rem_euclid(24.0) - 12.0;
    // As the game's day is a little fast, the night takes a little longer.
    let known = LAST / HOUR;
    let further = (hours.abs() - known).max(0.0) * (180.0 - LAST) / (12.0 - known);
    let angle = hours.clamp(-known, known) * HOUR + further.copysign(hours);
    let turn = Mat3::from_rotation_y(heading.to_radians())
        * Mat3::from_rotation_z(angle.to_radians())
        * Mat3::from_rotation_x(pitch.to_radians());
    turn * Vec3::Y
}

pub fn is_dark(sun: Vec3) -> bool {
    sun.y < LAMPS
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sun_goes_around() {
        let at = |hour: f32| sun((hour - 13.0) * HOUR, 35.0, 240.0);
        assert!(at(13.0).y > 0.8);
        assert!(!is_dark(at(18.0)) && at(18.0).y > 0.0);
        assert!(is_dark(at(19.0)) && at(19.0).y < 0.0);
        // As deep at night as it is high at noon, on the same tilted circle.
        assert!((at(1.0).y + at(13.0).y).abs() < 1e-3);
        assert!(at(7.0).y < 0.0 && at(8.0).y > 0.0);
        // In small steps, also at midnight and from one day to the next.
        for step in 0..48 * 60 {
            let time = step as f32 / 60.0;
            assert!(at(time).distance(at(time + 1.0 / 60.0)) < 0.006, "{time}");
            assert!(at(time).distance(at(time + 24.0)) < 1e-3, "{time}");
        }
    }

    #[test]
    fn times_that_the_game_does_not_have_are_in_the_file() {
        let race = "[LIGHTING]\r\nSUN_ANGLE=80\r\n__CM_UNCLAMPED_SUN_ANGLE=144\r\n";
        assert_eq!(wanted(race), Some(144.0));
        assert_eq!(wanted("[LIGHTING]\r\nSUN_ANGLE=80\r\n"), None);
        assert_eq!(meant(80.0, Some(144.0)), 144.0);
        assert_eq!(meant(-80.0, Some(-208.0)), -208.0);
        // A server where it is day by now, and one that tells the time itself.
        assert_eq!(meant(32.0, Some(144.0)), 32.0);
        assert_eq!(meant(112.0, None), 112.0);
        assert_eq!(moved(1800.0), 8.0);
        assert_eq!(
            [today(144.0), today(-208.0), today(176.0)],
            [144.0, -208.0, -208.0]
        );
    }
}
