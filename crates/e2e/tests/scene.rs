//! M5: the real car and track in the test app, under its UI. Needs the files in `assets/ac/`.

#[path = "../../renderer/tests/common/mod.rs"]
mod offscreen;

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use acvk_content::plants::Pictures;
use acvk_content::world::World;
use acvk_e2e::{App, Image, ui, windows_path};
use acvk_renderer::Settings;
use acvk_state::State;
use acvk_test_app::drive;
use offscreen::Offscreen;

const SKIN: &str = "0_white_scorpion";

struct Assets {
    track: PathBuf,
    car: PathBuf,
}

impl Assets {
    /// `None` after a message if they are not here.
    fn find() -> Option<Self> {
        let root = Path::new(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../assets/ac/content"
        ));
        let Ok(root) = root.canonicalize() else {
            eprintln!("skipped: assets/ac is empty");
            return None;
        };
        Some(Self {
            track: root.join("tracks/magione"),
            car: root.join("cars/abarth500"),
        })
    }

    /// Variables for the DLL. The app waits for it, so that the first frame has our picture already.
    fn settings(&self) -> Vec<(&'static str, String)> {
        let mut settings = vec![
            ("ACVK_TRACK", windows_path(&self.track)),
            ("ACVK_LOAD", "wait".into()),
        ];
        // The DLL would look for them beside the app, as Wine has no home directory of ours.
        if let Some(directory) = Pictures::load().directory() {
            settings.push(("ACVK_ASSETS", windows_path(directory)));
        }
        settings
    }
}

fn borrowed<'a>(settings: &'a [(&'static str, String)]) -> Vec<(&'a str, &'a str)> {
    settings
        .iter()
        .map(|(name, value)| (*name, &**value))
        .collect()
}

/// The UI is the same as without the DLL, and below it there is only our image.
#[test]
#[ignore = "run through scripts/test-wine.sh"]
fn the_ui_is_on_top_of_the_car_and_track() {
    let Some(assets) = Assets::find() else {
        return;
    };
    let settings = assets.settings();
    let args = "--drive --frames 61";
    let app = ui::check("scene-ui", args, &[0, 60], "scene", &borrowed(&settings));
    let log = app.hook_log();
    assert!(log.contains("states start at its frame 0"), "{log}");
}

/// The share of pixels that differ visibly.
fn difference(a: &Image, b: &Image) -> f64 {
    assert_eq!((a.width, a.height), (b.width, b.height));
    let pairs = a.rgb.chunks(3).zip(b.rgb.chunks(3));
    let different = pairs.filter(|(a, b)| a.iter().zip(*b).any(|(a, b)| a.abs_diff(*b) > 12));
    different.count() as f64 / f64::from(a.width * a.height)
}

/// What arrives in the app must be what a native render gives for the transforms that the app
/// has at that frame. This covers the shared memory, the textures and resizes.
#[test]
#[ignore = "run through scripts/test-wine.sh"]
fn car_and_camera_follow_the_app() {
    let Some(assets) = Assets::find() else {
        return;
    };
    let settings = assets.settings();
    let mut settings = borrowed(&settings);
    settings.extend([
        ("ACVK_HOOK_SHOW", "scene"),
        ("ACVK_HOOK_FILTER", "off"),
        // Captured reflections depend on how many frames there were before.
        ("ACVK_REFLECTIONS", "sky"),
    ]);
    let sky_only = Settings {
        probe_sides: 0,
        car_sides: 0,
        mirrors: 0,
        ..Default::default()
    };
    let args = "--drive --wet 0.7 --size 640x360 --frames 48 --resize 40:801x603 \
                --capture-frames 0,1,20,39,40,47";
    let app = App::run_hooked_with("scene-drive", args, &settings);
    let log = app.hook_log();
    assert!(!log.contains("overlay: off"), "{log}");
    // A resize must not load the models again.
    assert_eq!(log.matches("scene: loaded").count(), 1, "{log}");

    for ((width, height), frames) in [((640, 360), &[0, 1, 20, 39][..]), ((801, 603), &[40, 47])] {
        let mut native = Offscreen::with_settings(width, height, sky_only);
        let loaded = World::load(
            &mut native.renderer,
            &assets.track,
            None,
            &assets.car,
            Some(SKIN),
        );
        let (mut world, _) = loaded.unwrap();
        let mut last: Option<Image> = None;
        for &frame in frames {
            let view = world.view(&State {
                wetness: 0.7,
                ..drive::state(frame)
            });
            native.renderer.set_wind(view.wind);
            native.renderer.set_wetness(view.wetness);
            native.renderer.set_lamps(view.lamps.clone());
            let picture = native.render(&view.camera, &view.light, &view.instances);
            let rgb = picture.pixels.chunks(4).flat_map(|p| [p[0], p[1], p[2]]);
            // To look at if they differ.
            picture.save(&app.dir().join(format!("native-{frame:04}.png")));
            let expected = Image {
                width,
                height,
                rgb: rgb.collect(),
            };
            let actual = app.frame(frame);
            let wrong = difference(&actual, &expected);
            assert!(
                wrong < 0.001,
                "frame {frame}: {:.2}% differs",
                wrong * 100.0
            );
            // Even one frame changes far more than that, so a stale state would show.
            if let Some(last) = &last {
                let moved = difference(&actual, last);
                assert!(
                    moved > 0.02,
                    "frame {frame}: only {:.2}% moved",
                    moved * 100.0
                );
            }
            last = Some(actual);
        }
        drop(world);
        native.finish();
    }
}

/// The app goes on with its own scene while ours is loaded. Then ours is there at once, also with a car that joins.
#[test]
#[ignore = "run through scripts/test-wine.sh"]
fn loading_does_not_stop_the_app() {
    let Some(assets) = Assets::find() else {
        return;
    };
    let settings = assets.settings();
    let mut settings = borrowed(&settings);
    settings.retain(|(name, _)| *name != "ACVK_LOAD");
    settings.extend([("ACVK_HOOK_SHOW", "scene"), ("ACVK_REFLECTIONS", "sky")]);
    // More frames than there will be, as nobody knows how long loading takes.
    let args = "--drive --size 320x180 --frames 1000000 --capture-frames 0 \
                --car abarth500/0_white_scorpion --car abarth500/pearl@20-999999";
    let mut app = App::start_hooked_with("scene-loading", args, &settings);
    let start = Instant::now();
    loop {
        // The file is not there from the start.
        let log = std::fs::read_to_string(app.dir().join("hook.log")).unwrap_or_default();
        if log.contains("our picture is there") {
            break;
        }
        assert!(app.is_running(), "{log}");
        assert!(!log.contains("overlay: off"), "{log}");
        assert!(start.elapsed() < Duration::from_secs(300), "{log}");
        std::thread::sleep(Duration::from_millis(100));
    }
    let log = app.hook_log();
    app.stop();
    let line = log
        .lines()
        .find(|line| line.contains("our picture is there"));
    let frame = line.and_then(|line| line.split_whitespace().last()?.parse().ok());
    let frame: u32 = frame.expect("a frame number");
    assert!(frame > 10, "the app stood still:\n{log}");
}

/// Until there are transforms, and after a wrong setting, the app looks as it does without us.
#[test]
#[ignore = "run through scripts/test-wine.sh"]
fn the_app_keeps_its_scene_without_transforms_or_files() {
    let args = "--frames 5 --capture-frames 0,4";
    let plain = App::run("scene-off-plain", args);
    let missing = [("ACVK_HOOK_SHOW", "scene"), ("ACVK_TRACK", "Z:\\nowhere")];
    let mut runs = vec![(
        App::run_hooked_with("scene-off-files", &format!("{args} --drive"), &missing),
        "scene: ACVK_TRACK: no directory",
    )];
    if let Some(assets) = Assets::find() {
        let settings = assets.settings();
        let mut settings = borrowed(&settings);
        settings.push(("ACVK_HOOK_SHOW", "scene"));
        let waiting = App::run_hooked_with("scene-off-waiting", args, &settings);
        runs.push((waiting, "scene: waiting for the app"));
    }
    for (app, line) in runs {
        let log = app.hook_log();
        assert!(log.contains(line), "{log}");
        for frame in [0, 4] {
            assert_eq!(app.frame(frame).difference(&plain.frame(frame)), 0);
        }
    }
}
