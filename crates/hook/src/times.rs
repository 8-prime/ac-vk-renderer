//! Logs how fast the app runs and what the time goes to, if `$ACVK_HOOK_TIMES` is 1.

use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use crate::{log, overlay};

/// Of one line in the log.
const SPAN: Duration = Duration::from_secs(5);

static WANTED: OnceLock<bool> = OnceLock::new();
static SPAN_NOW: Mutex<Option<Span>> = Mutex::new(None);

struct Span {
    start: Instant,
    last: Instant,
    frames: u32,
    longest: Duration,
    /// Of the app's thread.
    work: Duration,
    wait: Duration,
    present: Duration,
    /// Milliseconds on the GPU for each pass, and the number of frames that they are from.
    passes: Vec<(&'static str, f64)>,
    timed: u32,
}

/// What the app's thread does for us.
#[derive(Clone, Copy)]
pub enum Part {
    Work,
    /// Until the GPU is done.
    Wait,
    /// In the app's own call, which waits too if the driver is behind.
    Present,
}

pub fn wanted() -> bool {
    *WANTED.get_or_init(|| std::env::var("ACVK_HOOK_TIMES").is_ok_and(|value| value == "1"))
}

fn with_span(action: impl FnOnce(&mut Span)) {
    let mut span = SPAN_NOW.lock().unwrap_or_else(PoisonError::into_inner);
    action(span.get_or_insert_with(|| Span::new(Instant::now())));
}

pub fn measure<R>(part: Part, action: impl FnOnce() -> R) -> R {
    if !wanted() {
        return action();
    }
    let start = Instant::now();
    let result = action();
    let time = start.elapsed();
    with_span(|span| match part {
        Part::Work => span.work += time,
        Part::Wait => span.wait += time,
        Part::Present => span.present += time,
    });
    result
}

/// Of one frame of ours, see `SceneRenderer::times_of`.
pub fn add_passes(passes: Vec<(&'static str, f64)>) {
    with_span(|span| {
        span.timed += 1;
        for (name, time) in passes {
            match span.passes.iter_mut().find(|(n, _)| *n == name) {
                Some((_, sum)) => *sum += time,
                None => span.passes.push((name, time)),
            }
        }
    });
}

impl Span {
    fn new(start: Instant) -> Self {
        Self {
            start,
            last: start,
            frames: 0,
            longest: Duration::ZERO,
            work: Duration::ZERO,
            wait: Duration::ZERO,
            present: Duration::ZERO,
            passes: Vec::new(),
            timed: 0,
        }
    }
}

/// To be called once per frame.
pub fn end_frame() {
    if !wanted() {
        return;
    }
    let now = Instant::now();
    let mut span = SPAN_NOW.lock().unwrap_or_else(PoisonError::into_inner);
    let current = span.get_or_insert_with(|| Span::new(now));
    current.frames += 1;
    current.longest = current.longest.max(now - current.last);
    current.last = now;
    let time = now - current.start;
    if time >= SPAN {
        let rate = f64::from(current.frames) / time.as_secs_f64();
        let longest = current.longest.as_secs_f64() * 1e3;
        let whose = if overlay::enabled() {
            "our"
        } else {
            "the app's"
        };
        log!(
            "times: {whose} picture, {rate:.0} frames per second, the longest took {longest:.0} ms"
        );
        if overlay::enabled() {
            let each = |time: Duration| time.as_secs_f64() * 1e3 / f64::from(current.frames);
            let timed = f64::from(current.timed.max(1));
            let gpu: f64 = current.passes.iter().map(|(_, time)| time / timed).sum();
            let passes = current.passes.iter();
            let passes: Vec<_> = passes
                .map(|(name, time)| format!("{name} {:.2}", time / timed))
                .collect();
            log!(
                "times: a frame takes the app's thread {:.1} ms, with {:.1} ms of our work, {:.1} ms of waiting \
                 for the GPU and {:.1} ms of presenting. The GPU takes {gpu:.1} ms for our picture: {}",
                each(time),
                each(current.work),
                each(current.wait),
                each(current.present),
                passes.join(", ")
            );
        }
        *span = Some(Span::new(now));
    }
}
