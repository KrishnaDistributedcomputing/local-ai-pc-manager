//! Windows APIs for package identity (`GetCurrentPackageFullName`).

#![allow(unsafe_code)]

/// Returns the package full name when this process has package identity.
pub fn get_current_package_full_name() -> Option<String> {
    // ERROR_INSUFFICIENT_BUFFER = 122; APPMODEL_ERROR_NO_PACKAGE = 15700.
    const ERROR_INSUFFICIENT_BUFFER: i32 = 122;
    const APPMODEL_ERROR_NO_PACKAGE: i32 = 15700;

    // SAFETY: GetCurrentPackageFullName is a plain kernelbase/kernel32 export. First call with a
    // null buffer asks for the required length; second call writes into our Vec. No other shared state.
    unsafe {
        #[link(name = "kernel32")]
        extern "system" {
            fn GetCurrentPackageFullName(length: *mut u32, package_full_name: *mut u16) -> i32;
        }
        let mut len: u32 = 0;
        let err = GetCurrentPackageFullName(&mut len, std::ptr::null_mut());
        if err == APPMODEL_ERROR_NO_PACKAGE || len == 0 {
            return None;
        }
        if err != ERROR_INSUFFICIENT_BUFFER && err != 0 {
            return None;
        }
        let mut buf = vec![0u16; len as usize];
        let err = GetCurrentPackageFullName(&mut len, buf.as_mut_ptr());
        if err != 0 || len == 0 {
            return None;
        }
        let end = buf.iter().position(|&c| c == 0).unwrap_or((len as usize).saturating_sub(1));
        let name = String::from_utf16_lossy(&buf[..end]);
        (!name.is_empty()).then_some(name)
    }
}
