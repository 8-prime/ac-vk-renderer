//! Command line options.

use std::path::PathBuf;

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
  --hold MS               keep the last frame on screen for MS before exiting";

#[derive(Clone, Debug, PartialEq, Eq)]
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
                "--hold" => options.hold_ms = number(&value()?)?.into(),
                _ => return Err(format!("unknown option: {name}")),
            }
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
        ] {
            assert!(parse(args).is_err(), "{args}");
        }
    }
}
