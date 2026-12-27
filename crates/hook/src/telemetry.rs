//! The shared memory that AC writes for other programs. It has the player's car only, and no camera.

use std::ptr;

use glam::Vec3;
use windows::Win32::Foundation::CloseHandle;
use windows::Win32::System::Memory::{
    FILE_MAP_READ, MEMORY_MAPPED_VIEW_ADDRESS, MapViewOfFile, OpenFileMappingW,
};
use windows::core::{PCWSTR, w};

use crate::watcher::Hints;

/// In the pages of the game, from its documentation: `SPageFilePhysics` and `SPageFileGraphic`.
mod offset {
    pub const PACKET: usize = 0;
    pub const BRAKE: usize = 8;
    pub const CAR_COORDINATES: usize = 252;
}

/// The two pages, once the game has them. They stay mapped, as this lives as long as the game.
#[derive(Default)]
pub struct Telemetry {
    physics: Option<Page>,
    graphics: Option<Page>,
}

struct Page(MEMORY_MAPPED_VIEW_ADDRESS);

// Any thread may read the memory.
unsafe impl Send for Page {}

impl Page {
    fn open(name: PCWSTR) -> Option<Self> {
        unsafe {
            let handle = OpenFileMappingW(FILE_MAP_READ.0, false, name).ok()?;
            let view = MapViewOfFile(handle, FILE_MAP_READ, 0, 0, 512);
            // The view keeps the memory alive.
            let _ = CloseHandle(handle);
            (!view.Value.is_null()).then_some(Self(view))
        }
    }

    fn read<T: Copy>(&self, offset: usize) -> T {
        assert!(offset + size_of::<T>() <= 512);
        // Only used for numbers, which may have any bits.
        unsafe { ptr::read_volatile(self.0.Value.byte_add(offset).cast()) }
    }
}

impl Telemetry {
    pub fn hints(&mut self) -> Hints {
        if self.physics.is_none() {
            self.physics = Page::open(w!("Local\\acpmf_physics"));
            self.graphics = Page::open(w!("Local\\acpmf_graphics"));
        }
        let graphics = self.graphics.as_ref();
        let graphics = graphics.filter(|page| page.read::<i32>(offset::PACKET) != 0);
        let physics = self.physics.as_ref();
        Hints {
            player: graphics.map(|page| Vec3::from(page.read::<[f32; 3]>(offset::CAR_COORDINATES))),
            player_brakes: physics.is_some_and(|page| page.read::<f32>(offset::BRAKE) > 0.01),
        }
    }
}
