//! Command line options.

use std::path::PathBuf;

use acvk_state::{Look, Name};

pub const USAGE: &str = "\
usage: acvk-test-app [options]
  --frames N              exit after N frames (default: run until closed)
  --size WxH              client size (default 1280x720)
  --resize FRAME:WxH      resize the window before FRAME; may be repeated
  --capture DIR           save presented frames as DIR/frame-NNNN.png
  --capture-frames LIST   frames to save, e.g. 0,5,10-20 (default: the last frame)
  --present1              present with Present1 instead of Present
  --direct                draw the scene to the backbuffer, without post-processing, and
                          leave its depth buffer bound for the UI
  --late-scene            draw the scene again after the UI, over it
  --no-ui                 leave out the UI
  --drive                 write transforms of a car on Magione and of a camera to the shared
                          memory that the hook DLL reads
  --sun X,Y,Z             where the sun is, with --drive; below the horizon it is night
  --wet W                 how wet the track is, from 0 to 1, with --drive
  --lights LIST           lamps that are on, with --drive: any of car,brake,track
  --car ID[/SKIN][@FIRST-LAST]
                          a car, with --drive, and the frames in which it is there; may be
                          repeated. The first one drives and has the camera, the others follow
                          (default: abarth500/0_white_scorpion)
  --hold MS               keep the last frame on screen for MS before exiting";

/// A car of `--drive`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CarOption {
    pub look: Look,
    /// The frames in which it is there, inclusive.
    pub frames: (u32, u32),
}

impl CarOption {
    pub fn parse(text: &str) -> Result<Self, String> {
        let (look, frames) = match text.split_once('@') {
            Some((look, frames)) => (look, ranges(frames)?[0]),
            None => (text, (0, u32::MAX)),
        };
        let (id, skin) = look.split_once('/').unwrap_or((look, ""));
        let name = |text| Name::new(text).ok_or(format!("bad name: {text}"));
        Ok(Self {
            look: Look {
                id: name(id)?,
                skin: name(skin)?,
            },
            frames,
        })
    }
}

pub const DEFAULT_CAR: &str = "abarth500/0_white_scorpion";

#[derive(Clone, Debug, PartialEq)]
pub struct Options {
    pub frames: Option<u32>,
    pub size: (u32, u32),
    pub resizes: Vec<(u32, (u32, u32))>,
    pub capture_dir: Option<PathBuf>,
    /// Inclusive ranges.
    pub capture_frames: Vec<(u32, u32)>,
    pub present1: bool,
    pub direct: bool,
    pub late_scene: bool,
    pub ui: bool,
    pub drive: bool,
    /// As in `acvk_state::State`, like the next two.
    pub sun: [f32; 3],
    pub wetness: f32,
    pub track_lights: u32,
    /// Flags of all cars.
    pub car_lights: u32,
    pub cars: Vec<CarOption>,
    pub hold_ms: u64,
}

impl Options {
    pub fn parse(args: impl IntoIterator<Item = String>) -> Result<Self, String> {
        let mut options = Self {
            frames: None,
            size: (1280, 720),
            resizes: Vec::new(),
            capture_dir: None,
            capture_frames: Vec::new(),
            present1: false,
            direct: false,
            late_scene: false,
            ui: true,
            drive: false,
            sun: [0.0; 3],
            wetness: 0.0,
            track_lights: 0,
            car_lights: 0,
            cars: Vec::new(),
            hold_ms: 0,
        };
        let mut args = args.into_iter();
        while let Some(name) = args.next() {
            let mut value = || args.next().ok_or(format!("{name} needs a value"));
            match name.as_str() {
                "--frames" => options.frames = Some(number(&value()?)?),
                "--size" => options.size = size(&value()?)?,
                "--resize" => {
                    let value = value()?;
                    let (frame, new_size) = value
                        .split_once(':')
                        .ok_or(format!("bad resize: {value}"))?;
                    options.resizes.push((number(frame)?, size(new_size)?));
                }
                "--capture" => options.capture_dir = Some(value()?.into()),
                "--capture-frames" => options.capture_frames = ranges(&value()?)?,
                "--present1" => options.present1 = true,
                "--direct" => options.direct = true,
                "--late-scene" => options.late_scene = true,
                "--no-ui" => options.ui = false,
                "--drive" => options.drive = true,
                "--sun" => {
                    let value = value()?;
                    let parts: Result<Vec<f32>, _> = value.split(',').map(decimal).collect();
                    options.sun = parts?
                        .try_into()
                        .map_err(|_| format!("not 3 numbers: {value}"))?;
                }
                "--wet" => options.wetness = decimal(&value()?)?,
                "--lights" => {
                    for name in value()?.split(',') {
                        match name {
                            "car" => options.car_lights |= acvk_state::HEADLIGHTS,
                            "brake" => options.car_lights |= acvk_state::BRAKE_LIGHTS,
                            "track" => options.track_lights |= acvk_state::TRACK_LIGHTS,
                            _ => return Err(format!("unknown lamps: {name}")),
                        }
                    }
                }
                "--car" => options.cars.push(CarOption::parse(&value()?)?),
                "--hold" => options.hold_ms = number(&value()?)?.into(),
                _ => return Err(format!("unknown option: {name}")),
            }
        }
        if options.cars.is_empty() {
            options.cars.push(CarOption::parse(DEFAULT_CAR)?);
        }
        if options.cars.len() > acvk_state::MAX_CARS {
            return Err("too many cars".into());
        }
        if options.frames == Some(0) {
            return Err("--frames must be at least 1".into());
        }
        if options.capture_dir.is_some() && options.capture_frames.is_empty() {
            let last = options
                .frames
                .ok_or("--capture needs --frames or --capture-frames")?
                - 1;
            options.capture_frames.push((last, last));
        }
        Ok(options)
    }

    pub fn captures(&self, frame: u32) -> bool {
        self.capture_dir.is_some()
            && self
                .capture_frames
                .iter()
                .any(|&(first, last)| (first..=last).contains(&frame))
    }

    pub fn resize_at(&self, frame: u32) -> Option<(u32, u32)> {
        self.resizes
            .iter()
            .find(|(at, _)| *at == frame)
            .map(|&(_, size)| size)
    }
}

fn number(text: &str) -> Result<u32, String> {
    text.parse().map_err(|_| format!("bad number: {text}"))
}

fn decimal(text: &str) -> Result<f32, String> {
    let number = text.trim().parse::<f32>().ok();
    number
        .filter(|number| number.is_finite())
        .ok_or(format!("bad number: {text}"))
}

fn size(text: &str) -> Result<(u32, u32), String> {
    let (width, height) = text.split_once('x').ok_or(format!("bad size: {text}"))?;
    let size = (number(width)?, number(height)?);
    if size.0 == 0 || size.1 == 0 {
        return Err(format!("bad size: {text}"));
    }
    Ok(size)
}

fn ranges(text: &str) -> Result<Vec<(u32, u32)>, String> {
    text.split(',')
        .map(|part| {
            let (first, last) = part.split_once('-').unwrap_or((part, part));
            let range = (number(first)?, number(last)?);
            if range.0 > range.1 {
                return Err(format!("bad range: {part}"));
            }
            Ok(range)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &str) -> Result<Options, String> {
        Options::parse(args.split_whitespace().map(String::from))
    }

    #[test]
    fn captures_the_last_frame_by_default() {
        let options = parse("--frames 10 --capture out").unwrap();
        assert!(options.captures(9));
        assert!(!options.captures(8));
        assert!(!parse("--frames 10").unwrap().captures(9));
    }

    #[test]
    fn parses_lists_and_sizes() {
        let options =
            parse("--size 640x480 --capture o --capture-frames 0,5-7 --resize 3:800x600").unwrap();
        assert_eq!(options.size, (640, 480));
        let captured: Vec<u32> = (0..10).filter(|&f| options.captures(f)).collect();
        assert_eq!(captured, [0, 5, 6, 7]);
        assert_eq!(options.resize_at(3), Some((800, 600)));
        assert_eq!(options.resize_at(4), None);
    }

    #[test]
    fn parses_the_conditions() {
        let options = parse("--drive --sun 0.1,-0.5,0.2 --wet 0.8 --lights car,track").unwrap();
        assert_eq!(options.sun, [0.1, -0.5, 0.2]);
        assert_eq!((options.wetness, options.track_lights), (0.8, 1));
        assert_eq!(options.car_lights, acvk_state::HEADLIGHTS);
    }

    #[test]
    fn parses_cars() {
        let default = parse("--drive").unwrap().cars;
        assert_eq!(default.len(), 1);
        assert_eq!(default[0].look.id.as_str(), Some("abarth500"));
        let cars = parse("--car a/b --car c@5-9").unwrap().cars;
        assert_eq!(cars[0].look.skin.as_str(), Some("b"));
        assert_eq!(cars[0].frames, (0, u32::MAX));
        assert_eq!(cars[1].look.id.as_str(), Some("c"));
        assert_eq!(cars[1].look.skin, Name::EMPTY);
        assert_eq!(cars[1].frames, (5, 9));
    }

    #[test]
    fn rejects_bad_input() {
        for args in [
            "--frames",
            "--frames 0",
            "--size 10",
            "--size 0x5",
            "--capture out",
            "--capture-frames 7-5",
            "--resize 640x480",
            "--nope",
            "--sun 1,2",
            "--wet nan",
            "--lights moon",
            "--car a@9-5",
        ] {
            assert!(parse(args).is_err(), "{args}");
        }
    }
}
