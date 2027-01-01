//! Windows: read a process command line for the local UI only.
//!
//! Uses `NtQueryInformationProcess` with `ProcessCommandLineInformation` (class 60), available
//! to standard users with `PROCESS_QUERY_LIMITED_INFORMATION` on modern Windows. Protected and
//! PPL processes return access denied. The result is never logged.
//!
//! After `OpenProcess`, creation time is read with `GetProcessTimes` on that same handle and
//! must match the selection-time FILETIME before the command line is returned (PID reuse).

// Unsafe is needed here: these Win32 / ntdll calls have no safe wrappers. Every block has a SAFETY comment.
#![allow(unsafe_code)]

use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::System::Threading::{GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};

use crate::cmdline::{classify_ntstatus, creation_matches_expected, prepare_display, LocalCommandLine, MAX_READ_BYTES};

const PROCESS_COMMAND_LINE_INFORMATION: u32 = 60;

#[repr(C)]
struct UnicodeString {
    length: u16,
    maximum_length: u16,
    buffer: *const u16,
}

type NtQueryInformationProcessFn =
    unsafe extern "system" fn(process: HANDLE, info_class: u32, info: *mut core::ffi::c_void, info_len: u32, return_len: *mut u32) -> i32;

struct Proc(HANDLE);
impl Drop for Proc {
    fn drop(&mut self) {
        // SAFETY: handle from OpenProcess; closed exactly once.
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

fn nt_query() -> Option<NtQueryInformationProcessFn> {
    use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32};
    // SAFETY: LoadLibraryExW with SYSTEM32 search; GetProcAddress on a known export name.
    unsafe {
        let lib = LoadLibraryExW(windows::core::w!("ntdll.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32).ok()?;
        let p = GetProcAddress(lib, windows::core::s!("NtQueryInformationProcess"))?;
        Some(std::mem::transmute_copy::<_, NtQueryInformationProcessFn>(&p))
    }
}

fn denied(e: &windows::core::Error) -> bool {
    let c = e.code().0 as u32;
    c == 5 || c == 0x80070005
}

fn creation_filetime(h: HANDLE) -> Option<u64> {
    let mut created = windows::Win32::Foundation::FILETIME::default();
    let mut exit = windows::Win32::Foundation::FILETIME::default();
    let mut kernel = windows::Win32::Foundation::FILETIME::default();
    let mut user = windows::Win32::Foundation::FILETIME::default();
    // SAFETY: h is an open process handle; FILETIME outs are real stack slots.
    unsafe { GetProcessTimes(h, &mut created, &mut exit, &mut kernel, &mut user) }.ok()?;
    Some(((created.dwHighDateTime as u64) << 32) | created.dwLowDateTime as u64)
}

pub fn read(pid: u32, _name: &str, expected_created: Option<u64>) -> LocalCommandLine {
    let Some(nt) = nt_query() else {
        return LocalCommandLine::Unavailable("command line is not available on this Windows build".into());
    };
    // SAFETY: plain OpenProcess; handle owned by Proc.
    let opened = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) };
    let h = match opened {
        Ok(h) => Proc(h),
        Err(e) => {
            return if denied(&e) { LocalCommandLine::AccessDenied } else { LocalCommandLine::Gone };
        }
    };

    // Identity on the same handle used for the command-line query (PID reuse).
    let actual = creation_filetime(h.0);
    if !creation_matches_expected(expected_created, actual) {
        return LocalCommandLine::Gone;
    }

    let mut buf = vec![0u8; MAX_READ_BYTES];
    let mut ret = 0u32;
    // SAFETY: buffer is valid for MAX_READ_BYTES; NtQuery writes a UNICODE_STRING header + payload.
    let status = unsafe { nt(h.0, PROCESS_COMMAND_LINE_INFORMATION, buf.as_mut_ptr().cast(), buf.len() as u32, &mut ret) };
    if let Some(mapped) = classify_ntstatus(status) {
        return mapped;
    }
    if (ret as usize) < core::mem::size_of::<UnicodeString>() {
        return LocalCommandLine::Empty;
    }
    // SAFETY: NtQuery filled at least a UNICODE_STRING; length is in bytes.
    let us = unsafe { &*(buf.as_ptr() as *const UnicodeString) };
    let byte_len = us.length as usize;
    if byte_len == 0 || us.buffer.is_null() {
        return LocalCommandLine::Empty;
    }
    let max = (buf.len().saturating_sub(core::mem::size_of::<UnicodeString>())) / 2;
    let chars = (byte_len / 2).min(max);
    // SAFETY: Buffer points at UTF-16 data NtQuery wrote; length is bounded by our buffer.
    let text = unsafe { String::from_utf16_lossy(core::slice::from_raw_parts(us.buffer, chars)) };
    prepare_display(&text)
}
