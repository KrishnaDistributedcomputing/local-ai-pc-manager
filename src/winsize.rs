//! Keeps the main window within the GPU's maximum texture size (v0.15.0).
//!
//! Another program (or a script) can call SetWindowPos with a huge size. wgpu then fails to
//! configure the surface ("Requested was (1535, 65479)") and, on some paths, the app exits.
//! The check in the update loop runs only after the surface is configured, so this module
//! clamps the size earlier: a window subclass limits WM_WINDOWPOSCHANGING, which Windows sends
//! before the window is resized.

#![allow(unsafe_code)]

#[cfg(windows)]
mod imp {
    use std::sync::atomic::{AtomicIsize, Ordering};

    use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{
        CallWindowProcW, DefWindowProcW, EnumWindows, GetWindowRect, GetWindowThreadProcessId, IsIconic, IsZoomed, SetWindowLongPtrW,
        SetWindowPos, GWLP_WNDPROC, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOZORDER, WINDOWPOS, WM_WINDOWPOSCHANGING, WNDPROC,
    };

    /// Largest outer size in physical pixels. Below the 8192 texture limit, with room for the frame.
    const MAX_SIDE: i32 = 8000;

    static PREV_PROC: AtomicIsize = AtomicIsize::new(0);
    static MAIN_HWND: AtomicIsize = AtomicIsize::new(0);

    /// Clamps a requested size. Zero and negative sizes are left alone (minimised windows).
    pub fn clamp_side(v: i32) -> i32 {
        if v > MAX_SIDE {
            MAX_SIDE
        } else {
            v
        }
    }

    unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        if msg == WM_WINDOWPOSCHANGING && lparam.0 != 0 {
            // SAFETY: for WM_WINDOWPOSCHANGING, lparam points to a WINDOWPOS owned by Windows.
            let pos = unsafe { &mut *(lparam.0 as *mut WINDOWPOS) };
            if pos.cx > MAX_SIDE || pos.cy > MAX_SIDE {
                pos.cx = clamp_side(pos.cx);
                pos.cy = clamp_side(pos.cy);
            }
        }
        let prev = PREV_PROC.load(Ordering::SeqCst);
        if prev == 0 {
            // SAFETY: default handling when the previous procedure is unknown.
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        } else {
            // SAFETY: prev is the window procedure that was installed before ours.
            let prev: WNDPROC = unsafe { std::mem::transmute::<isize, WNDPROC>(prev) };
            // SAFETY: prev is the previous window procedure of this window, called with the same arguments.
            unsafe { CallWindowProcW(prev, hwnd, msg, wparam, lparam) }
        }
    }

    unsafe extern "system" fn find_main(hwnd: HWND, lparam: LPARAM) -> windows::core::BOOL {
        let mut pid = 0u32;
        // SAFETY: hwnd comes from EnumWindows; pid is a valid out pointer.
        unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
        if pid == std::process::id() {
            let mut r = RECT::default();
            // SAFETY: valid out pointer.
            if unsafe { GetWindowRect(hwnd, &mut r) }.is_ok() && (r.right - r.left) > 100 {
                // SAFETY: lparam is the out pointer passed to EnumWindows.
                unsafe { *(lparam.0 as *mut isize) = hwnd.0 as isize };
                return false.into();
            }
        }
        true.into()
    }

    /// Finds this process's main window and installs the clamp once.
    pub fn install() {
        if MAIN_HWND.load(Ordering::SeqCst) != 0 {
            return;
        }
        let mut found: isize = 0;
        // SAFETY: find_main writes only to `found`.
        let _ = unsafe { EnumWindows(Some(find_main), LPARAM(&mut found as *mut isize as isize)) };
        if found == 0 {
            return;
        }
        let hwnd = HWND(found as *mut core::ffi::c_void);
        // SAFETY: hwnd is our own top-level window; proc stays valid for the process lifetime.
        let prev = unsafe { SetWindowLongPtrW(hwnd, GWLP_WNDPROC, proc as *const () as isize) };
        if prev == 0 {
            return;
        }
        PREV_PROC.store(prev, Ordering::SeqCst);
        MAIN_HWND.store(found, Ordering::SeqCst);
        // If the window is already too large, shrink it now.
        let mut r = RECT::default();
        // SAFETY: valid out pointer.
        if unsafe { GetWindowRect(hwnd, &mut r) }.is_ok() {
            let (w, h) = (r.right - r.left, r.bottom - r.top);
            // SAFETY: plain state queries.
            let skip = unsafe { IsIconic(hwnd) }.as_bool() || unsafe { IsZoomed(hwnd) }.as_bool();
            if !skip && (w > MAX_SIDE || h > MAX_SIDE) {
                // SAFETY: resizing our own window.
                let _ = unsafe { SetWindowPos(hwnd, None, 0, 0, clamp_side(w), clamp_side(h), SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE) };
            }
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn clamp_limits_huge_sizes_and_leaves_normal_and_minimised_sizes() {
            assert_eq!(clamp_side(65479), MAX_SIDE);
            assert_eq!(clamp_side(1535), 1535);
            assert_eq!(clamp_side(8000), 8000);
            assert_eq!(clamp_side(0), 0);
            assert_eq!(clamp_side(-32000), -32000);
        }
    }
}

/// Installs the window size clamp on Windows. Does nothing elsewhere or before the window exists.
pub fn install() {
    #[cfg(windows)]
    imp::install();
}
