//! A borderless window at the top left of the screen, so that its client area is easy to find
//! in screenshots.

use std::cell::Cell;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, IDC_ARROW, LoadCursorW, MSG,
    PM_REMOVE, PeekMessageW, PostQuitMessage, RegisterClassW, SWP_NOACTIVATE, SWP_NOMOVE,
    SWP_NOZORDER, SetWindowPos, TranslateMessage, WINDOW_EX_STYLE, WM_CLOSE, WM_QUIT, WM_SIZE,
    WNDCLASSW, WS_POPUP, WS_VISIBLE,
};
use windows::core::{Error, Result, w};

thread_local! {
    /// Client size from the last WM_SIZE. The window procedure runs on this thread.
    static SIZE: Cell<(u32, u32)> = const { Cell::new((0, 0)) };
}

pub struct Window {
    handle: HWND,
}

impl Window {
    pub fn new((width, height): (u32, u32)) -> Result<Self> {
        SIZE.set((width, height));
        unsafe {
            let instance = GetModuleHandleW(None)?.into();
            let class = WNDCLASSW {
                lpfnWndProc: Some(window_proc),
                hInstance: instance,
                hCursor: LoadCursorW(None, IDC_ARROW)?,
                lpszClassName: w!("acvk-test-app"),
                ..Default::default()
            };
            if RegisterClassW(&class) == 0 {
                return Err(Error::from_thread());
            }
            let handle = CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                class.lpszClassName,
                w!("acvk test app"),
                WS_POPUP | WS_VISIBLE,
                0,
                0,
                width as i32,
                height as i32,
                None,
                None,
                Some(instance),
                None,
            )?;
            Ok(Self { handle })
        }
    }

    pub fn handle(&self) -> HWND {
        self.handle
    }

    /// Current client size. Zero while minimised.
    pub fn size(&self) -> (u32, u32) {
        SIZE.get()
    }

    pub fn resize(&self, (width, height): (u32, u32)) -> Result<()> {
        let flags = SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE;
        unsafe { SetWindowPos(self.handle, None, 0, 0, width as i32, height as i32, flags) }
    }

    /// Handles waiting messages. Returns false once the user has closed the window.
    pub fn pump(&self) -> bool {
        let mut message = MSG::default();
        unsafe {
            while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                if message.message == WM_QUIT {
                    return false;
                }
                let _ = TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
        true
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        let _ = unsafe { DestroyWindow(self.handle) };
    }
}

unsafe extern "system" fn window_proc(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        WM_SIZE => {
            SIZE.set((
                (lparam.0 & 0xffff) as u32,
                ((lparam.0 >> 16) & 0xffff) as u32,
            ));
            LRESULT(0)
        }
        // The window itself is destroyed by `Drop`, after the swapchain.
        WM_CLOSE => {
            unsafe { PostQuitMessage(0) };
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(window, message, wparam, lparam) },
    }
}
