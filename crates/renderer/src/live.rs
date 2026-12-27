//! What a car has around it right now, for its reflections: a cube that is captured in the car's middle while it
//! drives, a few sides per frame.

use std::ops::Range;

use glam::{Vec3, Vec4};

use crate::cubes::{CubeMaker, SIDES, side_camera};
use crate::environment::Conditions;
use crate::frame::Instance;
use crate::lens::Lens;
use crate::passes::{Passes, Use};
use crate::scene::Wind;
use crate::view::{Lighting, SceneView};
use crate::{Image, Result};

pub(crate) struct LiveCube {
    pub maker: CubeMaker,
    pub view: SceneView,
    pub cube: Image,
    /// Where it was captured last, and in what. `None` if some sides are too old.
    pub known: Option<(Vec3, Conditions)>,
    /// The side whose turn it is.
    pub next: u32,
    /// For this frame, counted beyond the last side.
    pub jobs: Range<u32>,
}

impl LiveCube {
    /// Width and height of a side.
    pub const SIZE: u32 = 256;

    /// Chooses the sides for this frame. `place` is the middle of the car, if there is one.
    pub fn prepare(&mut self, place: Option<Vec3>, now: &Conditions, sides: u32) {
        /// From here on, the old sides are of no use: metres, and degrees of the sun.
        const JUMP: (f32, f32) = (5.0, 5.0);
        let Some(place) = place else {
            self.known = None;
            self.jobs = 0..0;
            return;
        };
        let fresh = self.known.is_some_and(|(last, seen)| {
            place.distance(last) < JUMP.0 && seen.difference(now) < JUMP.1
        });
        let count = if fresh { sides.min(SIDES) } else { SIDES };
        self.jobs = self.next..self.next + count;
        self.next = (self.next + count) % SIDES;
        self.known = Some((place, *now));
    }

    /// For `Lighting::live`.
    pub fn place(&self) -> Vec4 {
        self.known
            .map_or(Vec4::ZERO, |(place, _)| place.extend(1.0))
    }

    /// Draws the sides. The car is not seen in them, but its shadow is.
    pub fn record(
        &mut self,
        passes: &mut Passes,
        lighting: &Lighting,
        wind: &Wind,
        instances: &[Instance],
    ) -> Result<()> {
        let Some((place, _)) = self.known else {
            return Ok(());
        };
        let lighting = Lighting {
            sun_disc: false,
            hide_moving: true,
            live: Vec4::ZERO,
            mirrors: &[],
            ..*lighting
        };
        self.maker.start(passes);
        passes.group("car reflections", |passes| {
            for side in self.jobs.clone().map(|side| side % SIDES) {
                let camera = Lens::of(&side_camera(place, side), 1.0);
                self.view
                    .upload(passes, &camera, &lighting, wind, instances)?;
                self.view.draw(passes, &lighting);
                self.maker.copy_side(passes, self.view.light(), side);
            }
            if self.jobs.len() < SIDES as usize {
                passes.keep(Use::Fragment(&self.cube));
            }
            // The blurred levels of the other sides are as old as those sides, although they show a bit of these.
            self.maker.filter(passes, &self.cube, self.jobs.clone());
            Ok(())
        })
    }
}
