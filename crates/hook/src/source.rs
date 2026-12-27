//! Where the states of the game come from. Nothing else in the DLL knows.

use std::sync::{Mutex, PoisonError};

use acvk_state::{Reader, State};

use crate::{engine, game};

/// Gives the state of the game's current frame.
pub trait Source: Send {
    /// The latest one, which may be that of an earlier frame. `None` if there is none yet, or for a moment.
    fn read(&mut self) -> Option<State>;
}

/// Shared memory that another part of the game writes, see `docs/state.md`.
#[derive(Default)]
struct SharedMemory(Option<Reader>);

impl Source for SharedMemory {
    fn read(&mut self) -> Option<State> {
        if self.0.is_none() {
            self.0 = Reader::open().ok();
        }
        self.0.as_ref()?.read()
    }
}

struct Current {
    source: Box<dyn Source>,
    last: Option<State>,
}

static CURRENT: Mutex<Option<Current>> = Mutex::new(None);

/// The latest valid state, or `None` until there is one. The source is asked each time.
pub fn current() -> Option<State> {
    let mut current = CURRENT.lock().unwrap_or_else(PoisonError::into_inner);
    let current = current.get_or_insert_with(|| Current {
        source: if engine::is_active() {
            Box::new(engine::Memory)
        } else if game::is_active() {
            Box::new(game::Draws)
        } else {
            Box::new(SharedMemory::default())
        },
        last: None,
    });
    if let Some(state) = current.source.read() {
        current.last = Some(state);
    }
    current.last.clone()
}
