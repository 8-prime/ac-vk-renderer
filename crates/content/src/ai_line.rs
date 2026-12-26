//! Reads the line that AC's own drivers follow, `ai/fast_lane.ai` of a track.

use glam::Vec3;

use crate::Result;

/// A closed line around the track.
#[derive(Clone, Debug, PartialEq)]
pub struct AiLine {
    /// Each with its distance from the start along the line. Both grow from point to point.
    points: Vec<(f32, Vec3)>,
    /// How far the edges of the track are from each point, to the left and to the right. Empty if the file does not
    /// say.
    sides: Vec<(f32, f32)>,
}

impl AiLine {
    /// The file starts with four integers: the version, the number of points, and two that are 0.
    /// Then come the points: x, y, z and the distance as floats, and the index. Then the number of points again, and 18
    /// floats for each. Of these, we know that the sixth and the seventh are the distances to the edges.
    pub fn parse(data: &[u8]) -> Result<Self> {
        const HEADER: usize = 16;
        const POINT: usize = 20;
        let number = |at: usize| -> Result<[u8; 4]> {
            let bytes = data.get(at..at + 4).ok_or("the file is too short")?;
            Ok(bytes.try_into().expect("4 bytes"))
        };
        let version = i32::from_le_bytes(number(0)?);
        if version != 7 {
            return Err(format!("version {version} instead of 7").into());
        }
        let count = usize::try_from(i32::from_le_bytes(number(4)?))?;
        if count > data.len() / POINT {
            return Err(format!("the file is too short for {count} points").into());
        }
        let mut points: Vec<(f32, Vec3)> = Vec::with_capacity(count);
        for i in 0..count {
            let float = |j: usize| number(HEADER + i * POINT + j * 4).map(f32::from_le_bytes);
            let place = Vec3::new(float(0)?, float(1)?, float(2)?);
            let distance = float(3)?;
            let after = points.last().is_none_or(|(last, _)| distance > *last);
            if !place.is_finite() || !distance.is_finite() || !after {
                return Err(format!("point {i} is not valid").into());
            }
            points.push((distance, place));
        }
        if points.len() < 2 {
            return Err("fewer than 2 points".into());
        }
        let start = HEADER + count * POINT;
        let sides = (0..count).map(|i| {
            const MORE: usize = 72;
            let float = |j: usize| number(start + 4 + i * MORE + j * 4).map(f32::from_le_bytes);
            let sides = (float(5).ok()?, float(6).ok()?);
            let real = |side: f32| (0.0..100.0).contains(&side);
            (real(sides.0) && real(sides.1)).then_some(sides)
        });
        let sides = sides.collect::<Option<_>>().unwrap_or_default();
        Ok(Self { points, sides })
    }

    /// Of one lap.
    pub fn length(&self) -> f32 {
        let [first, last] = [self.points[0], self.points[self.points.len() - 1]];
        last.0 + last.1.distance(first.1)
    }

    /// How far the track's left and right edges are from the line. A guess if the file does not say.
    pub fn sides(&self, distance: f32) -> (f32, f32) {
        let distance = distance.rem_euclid(self.length());
        let next = self.points.partition_point(|(d, _)| *d <= distance);
        let known = self.sides.get(next.max(1) - 1);
        known.copied().unwrap_or((6.0, 6.0))
    }

    /// The place so many metres after the start. Goes on into the next lap.
    pub fn at(&self, distance: f32) -> Vec3 {
        let distance = distance.rem_euclid(self.length());
        let next = self.points.partition_point(|(d, _)| *d <= distance);
        let from = self.points[next.max(1) - 1];
        let to = match self.points.get(next) {
            Some(to) => *to,
            None => (self.length(), self.points[0].1),
        };
        let step = to.0 - from.0;
        let share = if step > 0.0 {
            (distance - from.0) / step
        } else {
            0.0
        };
        from.1.lerp(to.1, share.clamp(0.0, 1.0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(points: &[(Vec3, f32)]) -> Vec<u8> {
        let mut data = Vec::new();
        for number in [7, points.len() as i32, 0, 0] {
            data.extend(number.to_le_bytes());
        }
        for (i, (place, distance)) in points.iter().enumerate() {
            for number in [place.x, place.y, place.z, *distance] {
                data.extend(number.to_le_bytes());
            }
            data.extend((i as i32).to_le_bytes());
        }
        data
    }

    fn square() -> Vec<(Vec3, f32)> {
        let corners = [(0., 0.), (10., 0.), (10., 10.), (0., 10.)];
        let points = corners.iter().enumerate();
        points
            .map(|(i, (x, z))| (Vec3::new(*x, 1., *z), i as f32 * 10.))
            .collect()
    }

    #[test]
    fn the_line_is_closed() {
        let line = AiLine::parse(&file(&square())).unwrap();
        assert_eq!(line.length(), 40.);
        for (distance, x, z) in [
            (0., 0., 0.),
            (5., 5., 0.),
            (10., 10., 0.),
            (32., 0., 8.),
            (45., 5., 0.),
            (-5., 0., 5.),
        ] {
            let place = line.at(distance);
            assert!(
                place.distance(Vec3::new(x, 1., z)) < 1e-4,
                "{distance}: {place}"
            );
        }
    }

    #[test]
    fn wrong_files_are_errors() {
        let good = file(&square());
        // Without the last index, which is not read, the file would still be good.
        for length in 0..good.len() - 4 {
            assert!(AiLine::parse(&good[..length]).is_err(), "{length} bytes");
        }
        let with = |at: usize, number: i32| {
            let mut data = good.clone();
            data[at..at + 4].copy_from_slice(&number.to_le_bytes());
            AiLine::parse(&data)
        };
        assert!(with(0, 6).is_err());
        assert!(with(4, -1).is_err());
        assert!(with(4, i32::MAX).is_err());
        assert!(with(4, 1).is_err());
        assert!(with(16, f32::NAN.to_bits() as i32).is_err());
        // The distance of the second point goes back.
        assert!(with(16 + 20 + 12, (-1_f32).to_bits() as i32).is_err());
    }
}
