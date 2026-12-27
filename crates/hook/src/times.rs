//! Logs how fast the app runs, if `$ACVK_HOOK_TIMES` is 1.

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
}

impl Span {
    fn new(start: Instant) -> Self {
        Self {
            start,
            last: start,
            frames: 0,
            longest: Duration::ZERO,
        }
    }
}

/// To be called once per frame.
pub fn end_frame() {
    if !*WANTED.get_or_init(|| std::env::var("ACVK_HOOK_TIMES").is_ok_and(|value| value == "1")) {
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
        *span = Some(Span::new(now));
    }
}
