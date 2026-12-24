//! M1: the test app on its own.
//!
//! The expected colours are worked out by hand from the displayed colours in `content.rs` and
//! the face brightness: 1.0 on top, 0.8 on x faces, 0.6 on z faces.

use acvk_e2e::{App, screenshot};

const SKY: [u8; 3] = [128, 179, 230];
const GROUND: [u8; 3] = [77, 128, 77];
const RED_TOP: [u8; 3] = [230, 51, 51];
const RED_FRONT: [u8; 3] = [138, 31, 31];
const BLUE_FRONT: [u8; 3] = [31, 46, 138];
const YELLOW_FRONT: [u8; 3] = [138, 122, 15];
const PYLON_FRONT: [u8; 3] = [138, 138, 138];

#[test]
#[ignore = "run through scripts/test-wine.sh"]
fn scene_and_ui_have_the_expected_pixels() {
    let app = App::run("pixels", "--frames 60 --capture-frames 0,59");
    let image = app.frame(59);
    assert_eq!((image.width, image.height), (1280, 720));

    image.expect("sky", (400, 100), SKY);
    image.expect("ground", (1000, 600), GROUND);
    image.expect("red cube, top", (500, 280), RED_TOP);
    image.expect("red cube, front", (480, 400), RED_FRONT);
    image.expect("blue cube, front", (700, 350), BLUE_FRONT);
    // Drawn before the blue cube, but closer to the camera.
    image.expect("red cube in front of the blue one", (610, 350), RED_FRONT);
    for (i, x) in [305, 470, 640, 810, 975].into_iter().enumerate() {
        image.expect(&format!("pylon {i}"), (x, 200), PYLON_FRONT);
    }

    image.expect("opaque marker", (100, 40), [230, 26, 128]);
    image.expect("opaque bar", (140, 670), [255, 153, 0]);
    image.expect("banner, 25% white on the sky", (640, 50), [160, 198, 236]);
    image.expect("panel, 50% black on the ground", (300, 600), [38, 64, 38]);
    image.expect("digit 0, stroke", (44, 616), [255, 255, 255]);
    image.expect("digit 0, hole", (52, 616), [38, 64, 38]);
    assert_eq!(image.frame_counter(), 59);

    // The small cube has moved here from the left.
    image.expect("moving cube", (632, 580), YELLOW_FRONT);
    let first = app.frame(0);
    first.expect("moving cube is elsewhere", (632, 580), GROUND);
    assert_eq!(first.frame_counter(), 0);
}

#[test]
#[ignore = "run through scripts/test-wine.sh"]
fn frames_are_reproducible() {
    let args = "--frames 40 --capture-frames 3,39";
    let (a, b) = (App::run("repeat-a", args), App::run("repeat-b", args));
    for frame in [3, 39] {
        assert_eq!(a.frame(frame).difference(&b.frame(frame)), 0);
        assert_eq!(a.frame(frame).frame_counter(), frame);
    }
    assert_ne!(a.frame(3).difference(&a.frame(39)), 0);
}

#[test]
#[ignore = "run through scripts/test-wine.sh"]
fn resizing_keeps_scene_and_ui_in_place() {
    let app = App::run(
        "resize",
        "--frames 30 --resize 10:800x600 --resize 20:1600x900 --capture-frames 9,10,29",
    );
    for (frame, size) in [(9, (1280, 720)), (10, (800, 600)), (29, (1600, 900))] {
        let image = app.frame(frame);
        assert_eq!((image.width, image.height), size);
        assert_eq!(image.frame_counter(), frame);
        image.expect("sky", (size.0 / 3, 100), SKY);
        image.expect("ground", (size.0 - 100, size.1 - 100), GROUND);
        image.expect("opaque bar", (140, size.1 - 50), [255, 153, 0]);
    }
}

#[test]
#[ignore = "run through scripts/test-wine.sh"]
fn the_window_shows_the_captured_frame() {
    let mut app = App::start("window", "--frames 5 --hold 4000");
    let path = app.dir().join("screen.png");
    let mut screen = None;
    while app.is_running() {
        let image = screenshot(&path, 1280, 720);
        // Black until the first frame is shown.
        if image.pixel(100, 40) != [0, 0, 0] {
            screen = Some(image);
        }
        std::thread::sleep(std::time::Duration::from_millis(200));
        if let Some(screen) = &screen
            && app.output().contains("frames: 5")
            && screen.difference(&app.frame(4)) == 0
        {
            break;
        }
    }
    app.finish();
    let screen = screen.expect("the window never showed anything");
    assert_eq!(screen.difference(&app.frame(4)), 0);
}
