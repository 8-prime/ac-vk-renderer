//! M4: the app's scene is dropped, and its UI is drawn on top of our image.

use acvk_e2e::{App, Image};

const FILTERED: &[(&str, &str)] = &[("ACVK_HOOK_SHOW", "triangle")];
const COVERED: &[(&str, &str)] = &[("ACVK_HOOK_SHOW", "triangle"), ("ACVK_HOOK_FILTER", "off")];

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

fn check(name: &str, args: &str, frames: &[u32]) {
    let list: Vec<String> = frames.iter().map(u32::to_string).collect();
    let args = format!("{args} --capture-frames {}", list.join(","));
    let plain = App::run(&format!("{name}-plain"), &args);
    let scene = App::run(&format!("{name}-scene"), &format!("{args} --no-ui"));
    let hooked = App::run_hooked_with(&format!("{name}-hooked"), &args, FILTERED);
    let ours = App::run_hooked_with(&format!("{name}-ours"), &args, COVERED);
    let log = hooked.hook_log();
    assert!(!log.contains("overlay: off"), "{log}");
    for &frame in frames {
        let [plain, scene, hooked, ours] = [&plain, &scene, &hooked, &ours].map(|a| a.frame(frame));
        check_frame(frame, &plain, &scene, &hooked, &ours);
    }
}

#[test]
#[ignore = "run through scripts/test-wine.sh"]
fn the_ui_is_kept_and_the_scene_is_replaced() {
    check("filter-default", "--frames 120", &[0, 1, 59, 119]);
}

#[test]
#[ignore = "run through scripts/test-wine.sh"]
fn a_scene_drawn_to_the_backbuffer_is_replaced() {
    check("filter-direct", "--direct --frames 60", &[0, 1, 59]);
}

#[test]
#[ignore = "run through scripts/test-wine.sh"]
fn the_filter_survives_resizes_and_present1() {
    let args = "--present1 --frames 30 --resize 10:801x603 --resize 20:1600x900";
    check("filter-resize", args, &[9, 10, 11, 19, 20, 29]);
}

/// In the other tests our image would also cover a scene that is not dropped. Here the app draws
/// its scene once more, after the UI.
#[test]
#[ignore = "run through scripts/test-wine.sh"]
fn scene_draws_are_dropped_and_not_just_covered() {
    let args = "--frames 10 --capture-frames 0,9";
    let late = &format!("{args} --late-scene");
    let plain = App::run("filter-late-off-plain", args);
    let plain_late = App::run("filter-late-plain", late);
    let hooked = App::run_hooked_with("filter-late-off-hooked", args, FILTERED);
    let hooked_late = App::run_hooked_with("filter-late-hooked", late, FILTERED);
    for frame in [0, 9] {
        assert!(plain.frame(frame).difference(&plain_late.frame(frame)) > 100_000);
        assert_eq!(hooked.frame(frame).difference(&hooked_late.frame(frame)), 0);
    }
}

/// The app's picture has no UI draw that could trigger our image.
#[test]
#[ignore = "run through scripts/test-wine.sh"]
fn our_image_is_shown_without_a_ui() {
    let args = "--no-ui --frames 10 --capture-frames 0,9";
    let filtered = App::run_hooked_with("filter-no-ui", args, FILTERED);
    let ours = App::run_hooked_with("filter-no-ui-ours", args, COVERED);
    for frame in [0, 9] {
        assert_eq!(filtered.frame(frame).difference(&ours.frame(frame)), 0);
    }
}

/// Tracing must not change the picture. The lines are the same as in `crates/hook/traces/`,
/// which the unit tests of the rules use.
#[test]
#[ignore = "run through scripts/test-wine.sh"]
fn traces_match_the_recorded_ones() {
    let default = include_str!("../../hook/traces/default.txt");
    let direct = include_str!("../../hook/traces/direct.txt");
    for (name, args, recorded) in [("default", "", default), ("direct", "--direct", direct)] {
        let args = format!("{args} --frames 3 --capture-frames 0-2");
        let plain = App::run(&format!("trace-{name}-plain"), &args);
        let traced =
            App::run_hooked_with(&format!("trace-{name}"), &args, &[("ACVK_HOOK_TRACE", "1")]);
        for frame in 0..3 {
            assert_eq!(plain.frame(frame).difference(&traced.frame(frame)), 0);
        }
        let log = traced.hook_log();
        let trace: Vec<&str> = log
            .lines()
            .filter_map(|line| line.strip_prefix("trace: "))
            .collect();
        assert_eq!(trace, recorded.lines().collect::<Vec<_>>(), "{log}");
    }
}
