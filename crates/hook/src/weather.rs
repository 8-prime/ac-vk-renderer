//! What the game's weather is for our sky. The game has clouds that are pictures around the camera, a fog that
//! starts anywhere, and a sun as bright as someone chose. We only need to know how much of each there is.

use acvk_state::Weather;

/// How bright the sun is at noon on the game's clear day.
const SUN: f32 = 13.0;
/// How much of the sky is behind clouds if there are enough of them: the number of the clouds times their size.
const MANY: f32 = 50.0 * 18.0 * 9.0;
/// The game's weathers without fog have it at 8 km or more, where ours is that of a summer's day.
const CLEAR: f32 = 8000.0;
const CLEAR_HAZE: f32 = 1.5e-4;

/// As the game has it in its memory.
#[derive(Clone, Copy, Debug)]
pub struct Game {
    /// The brightest colour of the sun, when it is high.
    pub sun: f32,
    /// In metres.
    pub fog: f32,
    pub clouds: u32,
    /// Width and height.
    pub cloud_size: [f32; 2],
    /// How bright they are.
    pub cloud_color: f32,
}

pub fn weather(game: Game) -> Weather {
    let clear = Weather {
        clouds: 0.0,
        haze: CLEAR_HAZE,
    };
    let [width, height] = game.cloud_size;
    let known = [game.sun, game.fog, width, height, game.cloud_color];
    if known.iter().any(|value| !value.is_finite()) {
        return clear;
    }
    let clouds = if game.clouds == 0 {
        0.0
    } else {
        // The game only shows an overcast sky by a dark sun, and rain clouds by their colour.
        let veil = 1.0 - (game.sun / SUN).clamp(0.0, 1.0);
        let area = (game.clouds as f32 * width * height / MANY).clamp(0.0, 1.0);
        let grey = if game.cloud_color < 0.5 { 0.1 } else { 0.0 };
        (0.15 + 0.1 * area + 0.6 * veil * veil + grey).min(1.0)
    };
    let haze = if game.fog > 0.0 {
        CLEAR_HAZE * (CLEAR / game.fog).powf(1.4)
    } else {
        CLEAR_HAZE
    };
    Weather {
        clouds,
        haze: haze.clamp(1e-4, 1e-2),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// With the values of the weathers that come with the game.
    #[test]
    fn the_games_weathers_differ() {
        let of = |sun, fog, clouds, cloud_size, cloud_color| {
            weather(Game {
                sun,
                fog,
                clouds,
                cloud_size,
                cloud_color,
            })
        };
        let heavy_fog = of(0.0, 900.0, 0, [0.0; 2], 0.0);
        let light_fog = of(5.3, 2700.0, 0, [0.0; 2], 0.0);
        let clear = of(13.3, 8000.0, 0, [0.0; 2], 0.0);
        let mid_clear = of(13.3, 8000.0, 40, [9.0, 4.0], 3.0);
        let light = of(4.0, 12000.0, 50, [18.0, 9.0], 3.05);
        let mid = of(0.0, 12000.0, 45, [25.0, 12.0], 1.5);
        let heavy = of(0.0, 12000.0, 50, [13.0, 7.0], 0.2);

        assert_eq!((clear.clouds, clear.haze), (0.0, CLEAR_HAZE));
        assert_eq!((heavy_fog.clouds, light_fog.clouds), (0.0, 0.0));
        assert!((0.002..0.005).contains(&heavy_fog.haze));
        assert!((4e-4..1e-3).contains(&light_fog.haze));
        assert!((0.1..0.25).contains(&mid_clear.clouds));
        assert!((0.4..0.65).contains(&light.clouds));
        assert!((0.8..0.9).contains(&mid.clouds));
        assert!(heavy.clouds > mid.clouds);
        assert_eq!(of(f32::NAN, 0.0, 3, [1.0; 2], 1.0), clear);
    }
}
