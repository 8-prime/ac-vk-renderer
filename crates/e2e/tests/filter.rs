//! M4: the app's scene is dropped, and its UI is drawn on top of our image.

use acvk_e2e::{App, ui};

const FILTERED: &[(&str, &str)] = &[("ACVK_HOOK_SHOW", "triangle")];
const COVERED: &[(&str, &str)] = &[("ACVK_HOOK_SHOW", "triangle"), ("ACVK_HOOK_FILTER", "off")];

fn check(name: &str, args: &str, frames: &[u32]) {
    ui::check(name, args, frames, "triangle", &[]);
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
        // `mesh=` and `buffer=` are left out: an address is another one in each run.
        let trace: Vec<String> = log
            .lines()
            .filter_map(|line| line.strip_prefix("trace: "))
            .map(|line| {
                let words = line.split(' ');
                let same = |w: &&str| !w.starts_with("mesh=") && !w.starts_with("buffer=");
                words.filter(same).collect::<Vec<_>>().join(" ")
            })
            .collect();
        assert_eq!(trace, recorded.lines().collect::<Vec<_>>(), "{log}");
    }
}
