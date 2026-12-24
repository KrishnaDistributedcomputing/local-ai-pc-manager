//! Win32 calls for the window picker.

// Unsafe is needed here: these Win32 calls have no safe wrappers. Every block has a SAFETY comment.
#![allow(unsafe_code)]

use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::System::Threading::GetCurrentProcessId;
use windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
use windows::Win32::UI::WindowsAndMessaging::{
    GetAncestor, GetClassNameW, GetCursorPos, GetWindowTextW, GetWindowThreadProcessId, WindowFromPoint, GA_ROOT,
};

use crate::winfind::{Hit, Input};

fn down(vk: i32) -> bool {
    // SAFETY: plain query of a virtual-key state.
    (unsafe { GetAsyncKeyState(vk) } as u16 & 0x8000) != 0
}

pub fn input() -> Input {
    Input { left_down: down(0x01), escape_down: down(0x1B) }
}

fn text(h: HWND, class: bool) -> String {
    let mut buf = [0u16; 512];
    // SAFETY: `buf` is writable for its length; `h` came from WindowFromPoint.
    let n = unsafe {
        if class {
            GetClassNameW(h, &mut buf)
        } else {
            GetWindowTextW(h, &mut buf)
        }
    };
    String::from_utf16_lossy(&buf[..(n.max(0) as usize).min(buf.len())])
}

pub fn window_under_cursor() -> Option<Hit> {
    let mut pt = POINT::default();
    // SAFETY: `pt` is a valid out pointer.
    unsafe { GetCursorPos(&mut pt) }.ok()?;
    // SAFETY: plain query.
    let h = unsafe { WindowFromPoint(pt) };
    if h.is_invalid() {
        return None;
    }
    // SAFETY: `h` is a window handle returned by Windows.
    let root = unsafe { GetAncestor(h, GA_ROOT) };
    let target = if root.is_invalid() { h } else { root };
    let mut pid = 0u32;
    // SAFETY: `pid` is a valid out pointer.
    unsafe { GetWindowThreadProcessId(target, Some(&mut pid)) };
    if pid == 0 {
        return None;
    }
    // SAFETY: plain query.
    let me = unsafe { GetCurrentProcessId() };
    Some(Hit { pid, title: text(target, false), class: text(target, true), own: pid == me })
}
