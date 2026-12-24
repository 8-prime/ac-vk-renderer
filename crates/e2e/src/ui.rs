//! Proves that the app's UI is kept, and that nothing of its scene is left.

use crate::{App, Image};

/// What the UI lets through at a pixel. `None` outside the UI. The numbers are those in the
/// app's `content::ui`.
fn transparency(image: &Image, x: u32, y: u32, plain: [u8; 3]) -> Option<f32> {
    let (width, height) = (image.width, image.height);
    let inside = |left: u32, top: u32, w: u32, h: u32| {
        (left..left + w).contains(&x) && (top..top + h).contains(&y)
    };
    let marker = inside(20, 20, 160, 40);
    let counter = inside(width - 20 - 16 * 12, 20, 16 * 12, 12);
    let bar = inside(40, height - 60, 200, 20);
    // The digits are white, and nothing else on the panel is.
    let digit = inside(40, height - 124, 88, 40) && plain == [255; 3];
    if marker || counter || bar || digit {
        Some(0.0)
    } else if inside(width / 2 - 100, 20, 200, 60) {
        Some(0.75)
    } else if inside(20, height - 140, 300, 120) {
        Some(0.5)
    } else {
        None
    }
}

/// Every UI draw computes `picture = below * transparency + ui`. The `ui` part must be the same
/// with the DLL as without it, for each pixel, with our image below instead of the scene.
#[track_caller]
fn check_frame(frame: u32, plain: &Image, scene: &Image, hooked: &Image, ours: &Image) {
    let size = (plain.width, plain.height);
    for image in [scene, hooked, ours] {
        assert_eq!((image.width, image.height), size, "frame {frame}");
    }
    assert_eq!(plain.frame_counter(), frame);
    assert_eq!(hooked.frame_counter(), frame);
    // Guards against a test that cannot fail.
    let pixels = (size.0 * size.1) as usize;
    assert!(scene.difference(ours) > pixels * 9 / 10, "frame {frame}");

    for y in 0..size.1 {
        for x in 0..size.0 {
            let [p, s, h, o] = [plain, scene, hooked, ours].map(|image| image.pixel(x, y));
            let at = format!("frame {frame} at {x},{y}");
            match transparency(plain, x, y, p) {
                None => {
                    assert_eq!(p, s, "{at}: UI outside its known area");
                    assert_eq!(h, o, "{at}: not our image");
                }
                Some(0.0) => assert_eq!(h, p, "{at}: opaque UI"),
                Some(transparency) => {
                    for channel in 0..3 {
                        let ui = |picture: [u8; 3], below: [u8; 3]| {
                            f32::from(picture[channel]) - f32::from(below[channel]) * transparency
                        };
                        // Both pictures are rounded.
                        let difference = ui(h, o) - ui(p, s);
                        assert!(difference.abs() <= 1.01, "{at}: {p:?} {s:?} {h:?} {o:?}");
                    }
                }
            }
        }
    }
}

/// Runs the app with and without the DLL and its UI, and compares `frames`. `show` is the value of
/// `$ACVK_HOOK_SHOW`, and `settings` are other variables for the DLL. Returns the run with both.
#[track_caller]
pub fn check(name: &str, args: &str, frames: &[u32], show: &str, settings: &[(&str, &str)]) -> App {
    let list: Vec<String> = frames.iter().map(u32::to_string).collect();
    let args = format!("{args} --capture-frames {}", list.join(","));
    let filtered = [settings, &[("ACVK_HOOK_SHOW", show)]].concat();
    let covered = [&filtered[..], &[("ACVK_HOOK_FILTER", "off")]].concat();
    let plain = App::run(&format!("{name}-plain"), &args);
    let scene = App::run(&format!("{name}-scene"), &format!("{args} --no-ui"));
    let hooked = App::run_hooked_with(&format!("{name}-hooked"), &args, &filtered);
    let ours = App::run_hooked_with(&format!("{name}-ours"), &args, &covered);
    let log = hooked.hook_log();
    assert!(!log.contains("overlay: off"), "{log}");
    for &frame in frames {
        let [plain, scene, hooked, ours] = [&plain, &scene, &hooked, &ours].map(|a| a.frame(frame));
        check_frame(frame, &plain, &scene, &hooked, &ours);
    }
    hooked
}
