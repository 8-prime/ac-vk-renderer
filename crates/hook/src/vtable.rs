//! Replaces single functions in a COM vtable. All objects of one class share their vtable, so a
//! patch applies to every one of them, whenever it was created.

use std::cell::Cell;
use std::ffi::c_void;
use std::ptr;
use std::sync::atomic::{AtomicPtr, Ordering};

use windows::Win32::System::Memory::{PAGE_PROTECTION_FLAGS, PAGE_READWRITE, VirtualProtect};
use windows::core::Result;

/// The function that a hook replaced. `F` must be a function pointer type.
pub struct Original<F> {
    address: AtomicPtr<c_void>,
    kind: std::marker::PhantomData<F>,
}

impl<F: Copy> Original<F> {
    pub const fn new() -> Self {
        const { assert!(size_of::<F>() == size_of::<*mut c_void>()) };
        Self {
            address: AtomicPtr::new(ptr::null_mut()),
            kind: std::marker::PhantomData,
        }
    }

    /// Only for use inside the hook, which cannot run before `patch` has stored the address.
    pub fn get(&self) -> F {
        let address = self.address.load(Ordering::Acquire);
        assert!(!address.is_null(), "hook called before it was installed");
        unsafe { std::mem::transmute_copy(&address) }
    }

    /// Puts `hook` into a vtable slot.
    ///
    /// # Safety
    /// `slot` must be a field of a live vtable, and `hook` must stay loaded.
    pub unsafe fn patch(&self, slot: *const F, hook: F) -> Result<()> {
        let slot = slot.cast_mut().cast::<*mut c_void>();
        let hook: *mut c_void = unsafe { std::mem::transmute_copy(&hook) };
        let size = size_of::<*mut c_void>();
        let mut protection = PAGE_PROTECTION_FLAGS::default();
        unsafe {
            VirtualProtect(slot.cast(), size, PAGE_READWRITE, &mut protection)?;
            // Other threads may be calling through the slot.
            let entry = AtomicPtr::from_ptr(slot);
            let current = entry.load(Ordering::Acquire);
            if current != hook {
                self.address.store(current, Ordering::Release);
                entry.store(hook, Ordering::Release);
            }
            VirtualProtect(slot.cast(), size, protection, &mut protection)
        }
    }
}

thread_local! {
    static INSIDE: Cell<bool> = const { Cell::new(false) };
}

/// Runs `hook`, or `original` if this is a call from inside another hook. `Present` may call
/// `Present1`, and our own drawing uses functions that are hooked.
pub fn outermost<R>(hook: impl FnOnce() -> R, original: impl FnOnce() -> R) -> R {
    if INSIDE.replace(true) {
        return original();
    }
    let result = hook();
    INSIDE.set(false);
    result
}
