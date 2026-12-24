//! Seconds since the last keyboard or mouse input in this session (GetLastInputInfo).
//! Used by "Know my PC" to index only while the PC is idle. Split out of the GPU trainer in v0.12.0.

// Unsafe is needed here: GetLastInputInfo has no safe wrapper. The block has a SAFETY comment.
#![allow(unsafe_code)]

#[cfg(windows)]
pub fn idle_secs() -> Option<u64> {
    use windows::Win32::System::SystemInformation::GetTickCount;
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
    let mut info = LASTINPUTINFO { cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32, dwTime: 0 };
    // SAFETY: `info` is a valid LASTINPUTINFO with cbSize set; GetTickCount takes no arguments.
    unsafe {
        if !GetLastInputInfo(&mut info).as_bool() {
            return None;
        }
        // Both are 32-bit millisecond counters that wrap together; the subtraction handles it.
        Some(u64::from(GetTickCount().wrapping_sub(info.dwTime)) / 1000)
    }
}

#[cfg(not(windows))]
pub fn idle_secs() -> Option<u64> {
    Some(if crate::llm::demo_mode() { 1260 } else { 0 })
}
