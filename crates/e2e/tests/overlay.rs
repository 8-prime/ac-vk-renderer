//! M3: images from the DLL's own Vulkan device in the test app's window.
//!
//! The expected picture is worked out here, not taken from the renderer: a triangle that turns
//! once in 120 frames, on a background that carries the frame number in every pixel.

use std::f32::consts::TAU;
use std::process::Command;

use acvk_e2e::{App, Image, screenshot};

/// Without the filter, our image covers the app's whole picture.
const TRIANGLE: &[(&str, &str)] = &[("ACVK_HOOK_SHOW", "triangle"), ("ACVK_HOOK_FILTER", "off")];

#[track_caller]
fn check_frame(image: &Image, frame: u32) {
    let background = [frame as u8, (frame >> 8) as u8, 64];
    let (center_x, center_y) = (image.width as f32 / 2.0, image.height as f32 / 2.0);
    let radius = 0.6 * center_y;

    // Everything outside the triangle's circle: one stale or torn row would show.
    for y in 0..image.height {
        for x in 0..image.width {
            let (dx, dy) = (x as f32 + 0.5 - center_x, y as f32 + 0.5 - center_y);
            if dx.hypot(dy) > radius + 1.0 {
                let actual = image.pixel(x, y);
                assert_eq!(actual, background, "frame {frame}, background at {x},{y}");
            }
        }
    }
    // The triangle itself must be of this frame too. One frame turns it by 3 degrees, which
    // moves a corner by 5% of the radius.
    for corner in 0..3 {
        let angle = (frame as f32 / 120.0 + corner as f32 / 3.0) * TAU;
        let at = |distance: f32| {
            let x = center_x + angle.sin() * distance * radius;
            let y = center_y - angle.cos() * distance * radius;
            image.pixel(x as u32, y as u32)
        };
        let color = at(0.95);
        for (channel, value) in color.into_iter().enumerate() {
            let near = if channel == corner {
                value > 235
            } else {
                value < 20
            };
            assert!(near, "frame {frame}, corner {corner}: {color:?}");
        }
        // Opposite a corner, the edge is at half the radius.
        assert_eq!(at(-0.55), background, "frame {frame}, corner {corner}");
        assert_ne!(at(-0.45), background, "frame {frame}, corner {corner}");
    }
}

#[test]
#[ignore = "run through scripts/test-wine.sh"]
fn every_frame_of_an_animation_arrives() {
    let args = "--size 640x360 --frames 130 --capture-frames 0-129";
    let app = App::run_hooked_with("overlay-animation", args, TRIANGLE);
    for frame in 0..130 {
        check_frame(&app.frame(frame), frame);
    }
    let log = app.hook_log();
    assert!(log.contains("vulkan: llvmpipe"), "{log}");
    assert!(!log.contains("overlay: off"), "{log}");
    assert!(log.ends_with("exit: 130 presents\n"), "{log}");
}

/// Saving a frame waits for D3D11, which would hide missing waits between the devices. Here
/// most frames run freely. The frame number also needs its high byte.
#[test]
#[ignore = "run through scripts/test-wine.sh"]
fn frames_are_right_at_full_speed() {
    let frames = [50, 101, 152, 203, 255, 256, 299];
    let args = "--frames 300 --capture-frames 50,101,152,203,255,256,299";
    let app = App::run_hooked_with("overlay-speed", args, TRIANGLE);
    for frame in frames {
        check_frame(&app.frame(frame), frame);
    }
}

#[test]
#[ignore = "run through scripts/test-wine.sh"]
fn frames_follow_a_resize() {
    let args = "--frames 40 --resize 10:801x603 --resize 20:1600x900 --capture-frames 9-11,19-39";
    let app = App::run_hooked_with("overlay-resize", args, TRIANGLE);
    for (frame, size) in [
        (9, (1280, 720)),
        (10, (801, 603)),
        (11, (801, 603)),
        (19, (801, 603)),
        (20, (1600, 900)),
        (39, (1600, 900)),
    ] {
        let image = app.frame(frame);
        assert_eq!((image.width, image.height), size);
        check_frame(&image, frame);
    }
}

#[test]
#[ignore = "run through scripts/test-wine.sh"]
fn the_window_shows_the_triangle() {
    let args = "--frames 5 --hold 4000";
    let mut app = App::start_hooked_with("overlay-window", args, TRIANGLE);
    let path = app.dir().join("screen.png");
    let mut shown = false;
    while !shown && app.is_running() {
        std::thread::sleep(std::time::Duration::from_millis(200));
        if app.output().contains("frames: 5") {
            let screen = screenshot(&path, 1280, 720);
            shown = screen.difference(&app.frame(4)) == 0;
        }
    }
    app.finish();
    assert!(shown, "the window never showed the last frame");
    check_frame(&Image::load(&path), 4);
}

/// Documents what works. If DXVK learns the other direction, this fails and D-012 can change.
#[test]
#[ignore = "run through scripts/test-wine.sh"]
fn textures_can_be_shared_if_d3d11_allocates_them() {
    let probe = std::env::var_os("ACVK_PROBE").expect("run this through scripts/test-wine.sh");
    let output = Command::new("wine")
        .arg(probe)
        .output()
        .expect("start wine");
    let text = String::from_utf8_lossy(&output.stdout);
    println!("{text}");
    assert!(output.status.success(), "{output:?}");
    for kind in ["Kmt", "Nt"] {
        let works = format!("D3D11 allocates, {kind} handle: works both ways");
        assert!(text.contains(&works), "{text}");
        let fails = format!("Vulkan allocates, {kind} handle: D3D11 cannot open it");
        assert!(text.contains(&fails), "{text}");
    }
}
