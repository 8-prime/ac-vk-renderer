//! M2: the hook DLL in the test app, which knows nothing about it.

use acvk_e2e::App;

/// Runs the app with and without the DLL, checks that the frames are equal, and returns the
/// DLL's log.
fn compare(name: &str, args: &str, frames: &[u32]) -> String {
    let plain = App::run(&format!("{name}-plain"), args);
    let hooked = App::run_hooked(&format!("{name}-hooked"), args);
    for &frame in frames {
        let (a, b) = (plain.frame(frame), hooked.frame(frame));
        // Guards against comparing two empty images.
        assert_eq!(a.frame_counter(), frame);
        assert_eq!(a.difference(&b), 0, "frame {frame} differs");
    }
    let log = hooked.hook_log();
    assert!(log.contains("hooks: installed"), "{log}");
    log
}

#[test]
#[ignore = "run through scripts/test-wine.sh"]
fn frames_are_unchanged_and_presents_are_logged() {
    let args = "--frames 60 --capture-frames 0,1,30,59";
    let log = compare("hook-present", args, &[0, 1, 30, 59]);
    // Hooked before the very first frame, and up to the last one.
    assert!(log.contains("Present 1: swapchain"), "{log}");
    assert!(log.contains("backbuffer: 1280x720"), "{log}");
    assert!(log.contains("llvmpipe"), "{log}");
    assert!(log.ends_with("exit: 60 presents\n"), "{log}");
}

#[test]
#[ignore = "run through scripts/test-wine.sh"]
fn present1_is_hooked() {
    let args = "--present1 --frames 10 --capture-frames 0,9";
    let log = compare("hook-present1", args, &[0, 9]);
    assert!(log.contains("Present1 1: swapchain"), "{log}");
    assert!(log.ends_with("exit: 10 presents\n"), "{log}");
}

#[test]
#[ignore = "run through scripts/test-wine.sh"]
fn resizing_works_with_the_hooks() {
    let args =
        "--frames 30 --resize 10:800x600 --resize 20:1600x900 --capture-frames 9,10,19,20,29";
    let log = compare("hook-resize", args, &[9, 10, 19, 20, 29]);
    let lines: Vec<&str> = log.lines().collect();
    for (presents, size) in [(10, "800x600"), (20, "1600x900")] {
        let resize = format!("ResizeBuffers after {presents} presents: {size}");
        let at = lines.iter().position(|line| line.starts_with(&resize));
        let after = &lines[at.unwrap_or_else(|| panic!("no {resize:?}:\n{log}"))..];
        assert!(after[0].ends_with("HRESULT(0x00000000)"), "{log}");
        let present = format!("Present {}: swapchain", presents + 1);
        assert!(after[1].starts_with(&present), "{log}");
        let backbuffer = format!("backbuffer: {size}");
        assert!(after[4].contains(&backbuffer), "{log}");
    }
    assert!(log.ends_with("exit: 30 presents\n"), "{log}");
}
