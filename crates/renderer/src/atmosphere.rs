//! The light of a clear sky, from the way in which air, haze and ozone scatter sunlight. Colours of
//! the sky, the sun, ambient light and haze all come from here, so they fit together.
//!
//! The method is that of S. Hillaire, "A Scalable and Production Ready Sky and Atmosphere Rendering
//! Technique" (2020): one scattering is followed along the view, all later ones are estimated.
//! Distances are in kilometres. The unit of light is chosen so that the sun outside of the
//! atmosphere has the strength [`SUN`].

use std::f32::consts::{FRAC_PI_2, PI};
use std::sync::{Arc, Mutex, PoisonError};

use glam::{Vec2, Vec3, Vec4};

/// Of the sun outside of the atmosphere, on a surface that faces it. The colour is the camera's white
/// balance: with it, a grey card in the sun at noon is grey.
const SUN: Vec3 = Vec3::new(3.70, 4.00, 4.35);

/// Of a full moon. In truth it has a tenth of that, but a picture that is so dark shows nothing.
const MOON: Vec3 = Vec3::new(0.95e-4, 1.15e-4, 1.55e-4);
/// From above, on a night without a moon: the glow of the air, and that of towns, which is stronger near the horizon.
const NIGHT: Vec3 = Vec3::new(1.5e-6, 2.0e-6, 3.4e-6);
/// The light of the brightest stars in a pixel.
const STARS: f32 = 5e-4;

const GROUND: f32 = 6360.0;
const TOP: f32 = 6460.0;
/// The eye and all that it sees are taken to be so high over the sea.
const EYE: f32 = GROUND + 0.3;
/// How much light the land reflects, on average.
pub(crate) const GROUND_COLOR: Vec3 = Vec3::new(0.12, 0.13, 0.07);

/// Scattering per kilometre at sea level, for red, green and blue.
const AIR: Vec3 = Vec3::new(5.802e-3, 13.558e-3, 33.1e-3);
const OZONE: Vec3 = Vec3::new(0.650e-3, 1.881e-3, 0.085e-3);
/// Haze weakens blue light a bit more than red.
const HAZE: Vec3 = Vec3::new(0.78, 1.0, 1.3);
/// The part of the light that haze scatters. It swallows the rest.
const HAZE_SCATTERS: f32 = 0.93;
const FOG_SCATTERS: f32 = 0.998;
/// How much haze scatters forwards, from 0 to 1.
const FORWARDS: f32 = 0.76;
/// Air and haze thin out by a factor of e over these heights, in kilometres.
const AIR_HEIGHT: f32 = 8.0;
pub(crate) const HAZE_HEIGHT: f32 = 1.2;

/// Of the table of the sky: directions around, from the sun to the opposite side, and upwards.
pub(crate) const SKY_SIZE: [usize; 2] = [64, 64];
const SCATTERED_SIZE: usize = 16;
const SHADE_SIZE: [usize; 2] = [128, 32];

/// What scatters and swallows light at some height, per kilometre.
struct Medium {
    air: Vec3,
    haze: Vec3,
    /// Everything that weakens a ray.
    loss: Vec3,
}

/// What does not depend on the place of the sun.
struct Atmosphere {
    /// The loss by haze per kilometre at sea level, for green light.
    haze: f32,
    /// The part of the sunlight that arrives, by its angle and the height.
    shade: Vec<Vec3>,
    /// The light that was scattered twice and more, by the same.
    scattered: Vec<Vec3>,
}

/// The sky for one place of the sun.
#[derive(Clone)]
pub(crate) struct SkyLight {
    /// Towards the sun or, if that gives more light, the moon. Has the length 1.
    pub to_sun: Vec3,
    /// Of the sun or the moon, on a surface that faces it.
    pub sun: Vec3,
    /// If `sun` is the moon.
    pub is_moon: bool,
    /// How bright stars are.
    pub stars: f32,
    /// The light of a cloud, and the part of the sky that they cover. `table` has their light as if they were
    /// everywhere, but thinner.
    pub clouds: Vec4,
    /// All light here has this factor, and all other light needs it too. It keeps the numbers of a night large enough
    /// for the 16 bits that images have.
    pub boost: f32,
    /// Light from each direction above the horizon, see `SKY_SIZE`.
    pub table: Vec<Vec3>,
    /// Light from below the horizon.
    pub ground: Vec3,
    /// From all directions, as spherical harmonics. See `irradiance`.
    pub harmonics: [Vec3; 9],
    /// The part of `harmonics` that comes from the sky and not from the ground.
    pub above: [Vec3; 9],
}

fn exp(v: Vec3) -> Vec3 {
    Vec3::new(v.x.exp(), v.y.exp(), v.z.exp())
}

/// How far a ray from inside a sphere around the origin goes until it leaves it.
fn way_out(from: Vec2, up: f32, radius: f32) -> f32 {
    let b = from.y * up;
    -b + (b * b - from.y * from.y + radius * radius).max(0.0).sqrt()
}

/// The distance at which a ray hits the ground, if it does.
fn to_ground(r: f32, up: f32) -> Option<f32> {
    let b = r * up;
    let square = b * b - r * r + GROUND * GROUND;
    (up < 0.0 && square >= 0.0).then(|| (-b - square.sqrt()).max(0.0))
}

/// Between the entries of a table with `size` columns and rows. `at` goes from 0 to 1, from the
/// middle of the first entry to that of the last.
fn look_up(table: &[Vec3], size: [usize; 2], at: Vec2) -> Vec3 {
    let at =
        at.clamp(Vec2::ZERO, Vec2::ONE) * Vec2::new(size[0] as f32 - 1.0, size[1] as f32 - 1.0);
    let [x, y] = [at.x as usize, at.y as usize];
    let [x1, y1] = [(x + 1).min(size[0] - 1), (y + 1).min(size[1] - 1)];
    let part = at.fract();
    let row = |y: usize| table[y * size[0] + x].lerp(table[y * size[0] + x1], part.x);
    row(y).lerp(row(y1), part.y)
}

/// The share of light that goes to each direction, for the cosine of the angle.
fn air_phase(cosine: f32) -> f32 {
    3.0 / (16.0 * PI) * (1.0 + cosine * cosine)
}

fn haze_phase(cosine: f32) -> f32 {
    let square = FORWARDS * FORWARDS;
    let below = 1.0 + square - 2.0 * FORWARDS * cosine;
    (1.0 - square) / (4.0 * PI * below * below.sqrt())
}

impl Atmosphere {
    fn new(haze: f32) -> Self {
        let mut atmosphere = Self {
            haze,
            shade: Vec::new(),
            scattered: Vec::new(),
        };
        atmosphere.shade = table(SHADE_SIZE, |x, y| {
            let (up, r) = Self::shade_ray(x, y);
            if to_ground(r, up).is_some() {
                return Vec3::ZERO;
            }
            const STEPS: usize = 40;
            let length = way_out(Vec2::new(0.0, r), up, TOP);
            let mut sum = Vec3::ZERO;
            for i in 0..STEPS {
                let (t, step) = squared_step(i, STEPS, length);
                sum += atmosphere.medium(height(r, up, t)).loss * step;
            }
            exp(-sum)
        });
        atmosphere.scattered = table([SCATTERED_SIZE; 2], |x, y| {
            let r = GROUND + y * y * (TOP - GROUND - 1.0) + 0.01;
            atmosphere.scattered_often(r, x * 2.0 - 1.0)
        });
        atmosphere
    }

    /// The direction and the height for a place in `shade`. Low suns get more room.
    fn shade_ray(x: f32, y: f32) -> (f32, f32) {
        let x = x * 2.0 - 1.0;
        (x * x.abs(), GROUND + y * y * (TOP - GROUND))
    }

    /// The part of the sunlight that arrives.
    fn shade(&self, r: f32, sun_up: f32) -> Vec3 {
        let x = sun_up.abs().sqrt().copysign(sun_up) * 0.5 + 0.5;
        let y = ((r - GROUND).max(0.0) / (TOP - GROUND)).sqrt();
        look_up(&self.shade, SHADE_SIZE, Vec2::new(x, y))
    }

    fn scattered(&self, r: f32, sun_up: f32) -> Vec3 {
        let y = ((r - GROUND).max(0.0) / (TOP - GROUND - 1.0)).sqrt();
        look_up(
            &self.scattered,
            [SCATTERED_SIZE; 2],
            Vec2::new(sun_up * 0.5 + 0.5, y),
        )
    }

    fn medium(&self, r: f32) -> Medium {
        let height = (r - GROUND).max(0.0);
        let air = AIR * (-height / AIR_HEIGHT).exp();
        let fog = fog(self.haze);
        let haze = self.haze * (-height / HAZE_HEIGHT).exp();
        let haze = HAZE.lerp(Vec3::ONE, fog) * haze;
        let scatters = HAZE_SCATTERS + (FOG_SCATTERS - HAZE_SCATTERS) * fog;
        let ozone = OZONE * (1.0 - (height - 25.0).abs() / 15.0).max(0.0);
        Medium {
            air,
            haze: haze * scatters,
            loss: air + haze + ozone,
        }
    }

    /// Light that arrives after two or more scatterings, for sunlight of strength 1. It is taken to
    /// come evenly from all directions.
    fn scattered_often(&self, r: f32, sun_up: f32) -> Vec3 {
        const AROUND: usize = 8;
        const STEPS: usize = 20;
        let to_sun = Vec3::new((1.0 - sun_up * sun_up).max(0.0).sqrt(), sun_up, 0.0);
        let (mut second, mut kept) = (Vec3::ZERO, Vec3::ZERO);
        for i in 0..AROUND * AROUND {
            let up = 1.0 - (2 * (i / AROUND) + 1) as f32 / AROUND as f32;
            let angle = ((i % AROUND) as f32 + 0.5) / AROUND as f32 * PI;
            let level = (1.0 - up * up).sqrt();
            let direction = Vec3::new(level * angle.cos(), up, level * angle.sin());
            let ground = to_ground(r, up);
            let length = ground.unwrap_or_else(|| way_out(Vec2::new(0.0, r), up, TOP));
            let mut through = Vec3::ONE;
            for step in 0..STEPS {
                let (t, size) = squared_step(step, STEPS, length);
                let at = Vec3::Y * r + direction * t;
                let here = at.length();
                let medium = self.medium(here);
                let scatters = medium.air + medium.haze;
                let part = through * covered(medium.loss, size);
                let sunlight = self.shade(here, at.dot(to_sun) / here);
                second += part * scatters * sunlight / (4.0 * PI);
                kept += part * scatters;
                through *= exp(-medium.loss * size);
            }
            if ground.is_some() {
                let at = (Vec3::Y * r + direction * length).normalize();
                let facing = at.dot(to_sun).max(0.0);
                let light = self.shade(GROUND, at.dot(to_sun)) * facing;
                second += through * light * GROUND_COLOR / PI;
            }
        }
        let count = (AROUND * AROUND) as f32;
        second / count / (Vec3::ONE - kept / count)
    }

    /// The light from one direction above the horizon, for a sun of strength 1.
    fn light_from(&self, direction: Vec3, to_sun: Vec3) -> Vec3 {
        const STEPS: usize = 32;
        let cosine = direction.dot(to_sun);
        let (air_phase, haze_phase) = (air_phase(cosine), haze_phase(cosine));
        let length = way_out(Vec2::new(0.0, EYE), direction.y, TOP);
        let mut through = Vec3::ONE;
        let mut light = Vec3::ZERO;
        for step in 0..STEPS {
            let (t, size) = squared_step(step, STEPS, length);
            let at = Vec3::Y * EYE + direction * t;
            let r = at.length();
            let sun_up = at.dot(to_sun) / r;
            let medium = self.medium(r);
            let once = (medium.air * air_phase + medium.haze * haze_phase) * self.shade(r, sun_up);
            let often = (medium.air + medium.haze) * self.scattered(r, sun_up);
            light += through * covered(medium.loss, size) * (once + often);
            through *= exp(-medium.loss * size);
        }
        light
    }
}

/// The height from the centre of the earth, on a ray from the height `r`.
fn height(r: f32, up: f32, distance: f32) -> f32 {
    (r * r + distance * distance + 2.0 * r * up * distance).sqrt()
}

/// The middle and the length of a step. Steps are short at first, where there is most air.
fn squared_step(i: usize, count: usize, length: f32) -> (f32, f32) {
    let end = |i: usize| (i as f32 / count as f32).powi(2) * length;
    ((end(i) + end(i + 1)) / 2.0, end(i + 1) - end(i))
}

/// The length of a step, less what the step itself takes away from its own light.
fn covered(loss: Vec3, size: f32) -> Vec3 {
    (Vec3::ONE - exp(-loss * size)) / loss.max(Vec3::splat(1e-9))
}

/// Calls `entry` with places from 0 to 1.
fn table(size: [usize; 2], entry: impl Fn(f32, f32) -> Vec3) -> Vec<Vec3> {
    let place = |i: usize, size: usize| i as f32 / (size - 1) as f32;
    let entries = (0..size[0] * size[1])
        .map(|i| entry(place(i % size[0], size[0]), place(i / size[0], size[1])));
    entries.collect()
}

/// The loss of light per metre at the ground, for an amount of haze.
pub(crate) fn haze_loss(haze: f32) -> Vec3 {
    HAZE.lerp(Vec3::ONE, fog(haze * 1000.0)) * haze + AIR / 1000.0
}

/// How much of the haze is fog, from its loss per kilometre. The drops of fog are so large that all colours are the same
/// to them, and they swallow almost nothing.
fn fog(haze: f32) -> f32 {
    ((haze - 0.3) / 0.7).clamp(0.0, 1.0)
}

/// The first 9 spherical harmonics, without their factors.
fn harmonics(d: Vec3) -> [f32; 9] {
    [
        1.0,
        d.y,
        d.z,
        d.x,
        d.x * d.y,
        d.y * d.z,
        3.0 * d.z * d.z - 1.0,
        d.x * d.z,
        d.x * d.x - d.y * d.y,
    ]
}

/// The squares of the factors, times the share of each band that is left in the light on a matt
/// surface, divided by pi.
const HARMONIC_FACTORS: [f32; 9] = {
    const A: f32 = 0.079_577_47;
    const B: f32 = 0.238_732_41 * 2.0 / 3.0;
    const C: f32 = 1.193_662 / 4.0;
    const D: f32 = 0.099_471_84 / 4.0;
    const E: f32 = 0.298_415_5 / 4.0;
    [A, B, B, B, C, C, D, C, E]
};

pub(crate) fn brightness(color: Vec3) -> f32 {
    color.dot(Vec3::new(0.2126, 0.7152, 0.0722))
}

fn sum_up(parts: &[Vec3; 9], normal: Vec3) -> Vec3 {
    let parts = parts.iter().zip(harmonics(normal));
    parts
        .map(|(sum, value)| *sum * value)
        .sum::<Vec3>()
        .max(Vec3::ZERO)
}

/// See `SkyLight::daylight`.
const NOON: f32 = 3.3;

impl SkyLight {
    /// `haze` is the loss of light per metre at sea level, and `clouds` the part of the sky that they cover.
    pub fn new(to_sun: Vec3, haze: f32, clouds: f32) -> Self {
        // It takes a moment, and the haze seldom changes.
        static LAST: Mutex<Option<Arc<Atmosphere>>> = Mutex::new(None);
        let haze = haze.max(0.0) * 1000.0;
        let known = LAST.lock().unwrap_or_else(PoisonError::into_inner).clone();
        let atmosphere = known.filter(|known| known.haze == haze);
        let atmosphere = atmosphere.unwrap_or_else(|| {
            let fresh = Arc::new(Atmosphere::new(haze));
            *LAST.lock().unwrap_or_else(PoisonError::into_inner) = Some(fresh.clone());
            fresh
        });

        let sunlight = SUN * atmosphere.shade(EYE, to_sun.y);
        // It is always full, and so on the opposite side.
        let moonlight = MOON * atmosphere.shade(EYE, -to_sun.y);
        let is_moon = brightness(moonlight) > brightness(sunlight);
        let to_light = if is_moon { -to_sun } else { to_sun };
        let around = Vec2::new(to_light.x, to_light.z).normalize_or(Vec2::X);
        let level = (1.0 - to_light.y * to_light.y).max(0.0).sqrt();
        // The table is made for a sun or moon over the x axis.
        let light = Vec3::new(level, to_light.y, 0.0);
        let sun = if is_moon { -light } else { light };
        let night = to_sun.y < 0.1;
        // As much as it gets darker, more or less.
        let dark = ((0.1 - to_sun.y) / 0.25).clamp(0.0, 1.0);
        let boost = 2_f32.powf(10.0 * dark * dark * (3.0 - 2.0 * dark));
        let table = table(SKY_SIZE, |x, y| {
            let (up, level) = (y * y * FRAC_PI_2).sin_cos();
            let (z, x) = (x * PI).sin_cos();
            let direction = Vec3::new(x * level, up, z * level);
            let mut sum = atmosphere.light_from(direction, sun) * SUN;
            if night {
                sum += atmosphere.light_from(direction, -sun) * MOON;
                sum += NIGHT * (1.0 + 2.5 * (1.0 - up).powi(4));
            }
            sum * boost
        });
        let mut sky = Self {
            to_sun: Vec3::new(around.x * level, to_light.y, around.y * level),
            sun: boost * if is_moon { moonlight } else { sunlight },
            boost,
            is_moon,
            // They come out when the sun is well below the horizon.
            stars: boost * STARS * ((-0.1 - to_sun.y) / 0.12).clamp(0.0, 1.0),
            clouds: Vec4::ZERO,
            table,
            ground: Vec3::ZERO,
            harmonics: [Vec3::ZERO; 9],
            above: [Vec3::ZERO; 9],
        };
        // The ground first gets the light of the sky alone, then the lower half shines too.
        sky.above = sky.project();
        if clouds > 0.0 {
            sky.cover(clouds.min(1.0));
            sky.above = sky.project();
        }
        sky.harmonics = sky.above;
        let on_ground = sky.sun * to_light.y.max(0.0) + sky.irradiance(Vec3::Y) * PI;
        sky.ground = GROUND_COLOR * on_ground / PI;
        sky.harmonics = sky.project();
        sky
    }

    /// Puts clouds over a clear sky. Needs `above`, and leaves it as it was.
    fn cover(&mut self, clouds: f32) {
        /// Of the light that is over them, thin clouds in the sun send so much down, and thick ones that much.
        const THIN: f32 = 0.75;
        const THICK: f32 = 0.3;
        // Single clouds are seldom in front of the sun. Their shadows are missing.
        let t = ((clouds - 0.4) / 0.45).clamp(0.0, 1.0);
        let thick = t * t * (3.0 - 2.0 * t);
        // The sides of clouds get light from a low sun too.
        let from_sun = self.sun * (0.3 + 0.7 * self.to_sun.y.max(0.0));
        let over = from_sun + sum_up(&self.above, Vec3::Y) * PI;
        let light = over / PI * (THIN + (THICK - THIN) * thick);
        let grey = Vec3::splat(brightness(light));
        let light = light.lerp(grey, 0.5 * thick);
        for sky in &mut self.table {
            *sky = sky.lerp(light, clouds);
        }
        self.sun *= 1.0 - 0.99 * thick;
        self.clouds = light.extend(clouds);
    }

    /// The same light from everywhere, without haze. The sun has its colour from outside of the
    /// atmosphere.
    pub fn even(to_sun: Vec3, light: Vec3) -> Self {
        let mut sky = Self {
            to_sun,
            sun: Vec3::splat(SUN.y),
            is_moon: false,
            stars: 0.0,
            clouds: Vec4::ZERO,
            boost: 1.0,
            table: vec![light; SKY_SIZE[0] * SKY_SIZE[1]],
            ground: Vec3::ZERO,
            harmonics: [Vec3::ZERO; 9],
            above: [Vec3::ZERO; 9],
        };
        sky.above = sky.project();
        sky.ground = light;
        sky.harmonics[0] = light;
        sky
    }

    /// Light from a direction, without the sun's disc. The shader `sky_light` does the same.
    pub fn light(&self, direction: Vec3) -> Vec3 {
        let up = (direction.y.clamp(0.0, 1.0).asin() / FRAC_PI_2).sqrt();
        let flat = Vec2::new(direction.x, direction.z).normalize_or(Vec2::X);
        let sun = Vec2::new(self.to_sun.x, self.to_sun.z).normalize_or(Vec2::X);
        let around = flat.dot(sun).clamp(-1.0, 1.0).acos() / PI;
        let sky = look_up(&self.table, SKY_SIZE, Vec2::new(around, up));
        // The land fades into the horizon.
        let t = (-direction.y / 0.12).clamp(0.0, 1.0);
        sky.lerp(self.ground, t * t * (3.0 - 2.0 * t))
    }

    fn project(&self) -> [Vec3; 9] {
        const RINGS: usize = 48;
        const AROUND: usize = 64;
        let mut sums = [Vec3::ZERO; 9];
        for i in 0..RINGS * AROUND {
            let up = 1.0 - (2 * (i / AROUND) + 1) as f32 / RINGS as f32;
            let angle = ((i % AROUND) as f32 + 0.5) / AROUND as f32 * 2.0 * PI;
            let level = (1.0 - up * up).sqrt();
            let direction = Vec3::new(level * angle.cos(), up, level * angle.sin());
            let light = self.light(direction) * 4.0 * PI / (RINGS * AROUND) as f32;
            for ((sum, value), factor) in sums
                .iter_mut()
                .zip(harmonics(direction))
                .zip(HARMONIC_FACTORS)
            {
                *sum += light * value * factor;
            }
        }
        sums
    }

    /// The light that a white matt surface reflects, without the sun.
    pub fn irradiance(&self, normal: Vec3) -> Vec3 {
        sum_up(&self.harmonics, normal)
    }

    /// The part of `irradiance` that comes from the sky.
    pub fn light_from_above(&self, normal: Vec3) -> Vec3 {
        sum_up(&self.above, normal)
    }

    /// The other part, which comes from an open field all around: a value, and what is added for a normal
    /// that points up.
    pub fn land(&self) -> [Vec3; 2] {
        [0, 1].map(|i| self.harmonics[i] - self.above[i])
    }

    /// The brightness of `land` as in `GpuVolume::at`.
    pub fn open_field(&self) -> Vec4 {
        let [value, up] = self.land().map(brightness);
        Vec4::new(value, 0.0, up, 0.0)
    }

    /// The light of the sun and the sky outdoors, which is about `NOON` at noon.
    fn daylight(&self) -> f32 {
        // Things that stand up get more of a low sun than the ground does.
        let facing = 0.35 + 0.65 * self.to_sun.y.max(0.0);
        let light = brightness(self.sun) * facing + brightness(self.irradiance(Vec3::Y)) * PI;
        light / self.boost
    }

    /// How much eyes adapt to the inside of a car: 1 by day, and 0 from the time on when it is not much darker than the
    /// road.
    pub fn cabin(&self) -> f32 {
        const NIGHT: f32 = 0.02;
        (1.0 - (self.daylight() / NOON).ln() / NIGHT.ln()).clamp(0.0, 1.0)
    }

    /// A factor for all light, as a camera would choose it: a grey card on the ground comes out a
    /// bit brighter than it is at noon, and somewhat darker when there is less light.
    /// `lamps` is the light on the ground of lamps that stand there. Never that of cars: the picture must not change
    /// where their light does not reach.
    pub fn exposure(&self, lamps: f32) -> f32 {
        /// Tracks are darker than a grey card on average, and a camera would make up for it.
        const BRIGHTER: f32 = 1.75;
        /// How much of a change of the light the camera makes up for.
        const ADAPTS: f32 = 0.75;
        let light = self.daylight();
        /// It never gets darker than that for the camera. Moonlight is below it, so that a night stays dark, and is
        /// about as dark with the car's own lamps as without them.
        const DARKEST: f32 = 4.5e-4;
        // People do not mind some noise at night, and want to see where they drive.
        let night = 1.0 + 0.11 * self.boost.log2();
        night * BRIGHTER * PI / NOON / self.boost
            * (NOON / (light + lamps).max(DARKEST)).powf(ADAPTS)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CLEAR: f32 = 1.5e-4;

    fn sun(degrees: f32) -> Vec3 {
        let (up, level) = degrees.to_radians().sin_cos();
        Vec3::new(level * 0.6, up, level * 0.8)
    }

    /// The light of the sky on a surface, summed up from single directions.
    fn collected(sky: &SkyLight, normal: Vec3) -> Vec3 {
        const COUNT: usize = 40_000;
        let golden = PI * (3.0 - 5_f32.sqrt());
        (0..COUNT)
            .map(|i| {
                let up = 1.0 - (2 * i + 1) as f32 / COUNT as f32;
                let level = (1.0 - up * up).sqrt();
                let (z, x) = (i as f32 * golden).sin_cos();
                let direction = Vec3::new(x * level, up, z * level);
                sky.light(direction) * direction.dot(normal).max(0.0) * 4.0 / COUNT as f32
            })
            .sum()
    }

    #[test]
    fn ambient_light_is_that_of_the_sky() {
        for degrees in [6.0, 30.0, 65.0] {
            let sky = SkyLight::new(sun(degrees), CLEAR, 0.0);
            let most = collected(&sky, Vec3::Y).max_element();
            for normal in [Vec3::Y, -Vec3::Y, Vec3::X, -Vec3::Z] {
                let (found, right) = (sky.irradiance(normal), collected(&sky, normal));
                let error = (found - right).abs().max_element() / most;
                assert!(error < 0.15, "{degrees} {normal}: {found}, not {right}");
            }
        }
    }

    #[test]
    fn noon_and_evening_have_the_right_colours() {
        let noon = SkyLight::new(sun(50.0), CLEAR, 0.0);
        let up = noon.irradiance(Vec3::Y) * PI;
        let ground = noon.sun * noon.to_sun.y + up;
        eprintln!("noon: sun {} sky {up} ground {ground}", noon.sun);
        // Measured on clear days, the sun gives 3 to 8 times as much as the sky.
        let ratio = noon.sun.y * noon.to_sun.y / up.y;
        assert!((3.0..8.0).contains(&ratio), "{ratio}");
        // White balance.
        let grey = ground / ground.y;
        assert!((grey - Vec3::ONE).abs().max_element() < 0.03, "{grey}");
        // Blue above, and paler at the horizon.
        let (top, horizon) = (
            noon.light(Vec3::new(-0.3, 0.9, -0.3).normalize()),
            noon.light(Vec3::new(-1.0, 0.03, 0.0).normalize()),
        );
        eprintln!("top {top} horizon {horizon}");
        assert!(top.z > 2.5 * top.x, "{top}");
        assert!(horizon.z < 2.0 * horizon.x && horizon.y > 1.5 * top.y);

        let evening = SkyLight::new(sun(5.0), CLEAR, 0.0);
        let up = evening.irradiance(Vec3::Y) * PI;
        eprintln!("evening: sun {} sky {up}", evening.sun);
        assert!(evening.sun.x > 2.0 * evening.sun.z, "{}", evening.sun);
        assert!(evening.sun.y < 0.5 * noon.sun.y);
        let to_sun = evening.light(evening.to_sun);
        let away = evening.light(evening.to_sun * Vec3::new(-1.0, 1.0, -1.0));
        assert!(to_sun.x > 3.0 * away.x, "{to_sun} {away}");
        // The haze at the horizon and the sun agree: warm on its side.
        assert!(to_sun.x / to_sun.z > 1.5 * away.x / away.z);
    }

    #[test]
    fn a_moon_shines_at_night() {
        let mut last = f32::MAX;
        // Until the moon is high, it only gets darker, and the camera makes up for a part of it.
        for degrees in [60.0, 20.0, 5.0, 0.0, -4.0, -8.0] {
            let sky = SkyLight::new(sun(degrees), CLEAR, 0.0);
            let ground = brightness(sky.sun) * sky.to_sun.y.max(0.0)
                + brightness(sky.irradiance(Vec3::Y)) * PI;
            let ground = ground / sky.boost;
            eprintln!(
                "{degrees}: {ground} moon {} exposure {}",
                sky.is_moon,
                sky.exposure(0.0) * sky.boost
            );
            assert!(ground < last, "{degrees}");
            assert!(sky.to_sun.y >= 0.0 || brightness(sky.sun) < 1e-2);
            last = ground;
        }
        let night = SkyLight::new(sun(-30.0), CLEAR, 0.0);
        assert!(night.is_moon && night.stars > 0.0 && night.to_sun.distance(-sun(-30.0)) < 1e-4);
        assert!(!SkyLight::new(sun(3.0), CLEAR, 0.0).is_moon);
        // Lamps make the camera less sensitive.
        assert!(night.exposure(0.01) < 0.2 * night.exposure(0.0));
    }

    #[test]
    fn nothing_is_negative_or_infinite() {
        for (haze, clouds) in [(0.0, 0.0), (1e-5, 0.3), (CLEAR, 1.0), (2e-3, 0.0)] {
            for degrees in [-20.0, -3.0, 0.0, 1.0, 90.0] {
                let sky = SkyLight::new(sun(degrees), haze, clouds);
                let all = [sky.sun, sky.ground, sky.irradiance(Vec3::Y)];
                for light in sky.table.iter().chain(&all) {
                    assert!(light.is_finite() && light.min_element() >= 0.0, "{light}");
                }
                assert!(sky.exposure(0.0).is_finite());
            }
        }
    }

    #[test]
    fn clouds_take_the_sun_and_make_the_sky_brighter() {
        let [clear, some, all] = [0.0, 0.25, 1.0].map(|part| SkyLight::new(sun(45.0), CLEAR, part));
        let ground = |sky: &SkyLight| {
            brightness(sky.sun) * sky.to_sun.y + brightness(sky.irradiance(Vec3::Y)) * PI
        };
        assert_eq!(some.sun, clear.sun);
        assert!(ground(&some) > ground(&clear));
        assert!(all.sun.max_element() < 0.05 * clear.sun.max_element());
        // Overcast days have a quarter to a third of the light, and it has almost no colour.
        let part = ground(&all) / ground(&clear);
        assert!((0.2..0.4).contains(&part), "{part}");
        let top = all.light(Vec3::Y);
        assert!(top.z < 1.25 * top.x, "{top}");
        assert_eq!(all.clouds.w, 1.0);
    }

    #[test]
    fn an_even_sky_is_the_same_everywhere() {
        let light = Vec3::new(0.3, 0.5, 0.7);
        let sky = SkyLight::even(Vec3::Y, light);
        assert_eq!(sky.irradiance(sun(20.0)), light);
        assert_eq!(sky.light(-Vec3::Y), light);
        let mut projected = sky.clone();
        projected.harmonics = sky.project();
        for normal in [Vec3::X, Vec3::Y, sun(40.0)] {
            assert!(projected.irradiance(normal).distance(light) < 1e-3);
        }
    }
}
