//! Browser detection (registry "App Paths" first, then common install folders) and launching.

// Unsafe is needed here: Win32 icon extraction (PrivateExtractIconsW, GDI) and registry calls have no safe wrappers. Every block has a SAFETY comment.
#![allow(unsafe_code)]
use std::path::PathBuf;
use std::process::Command;

#[derive(Clone, Debug)]
pub struct Browser {
    pub name: &'static str,
    pub path: PathBuf,
}

#[cfg(windows)]
pub use native::{detect, load_icon};

#[cfg(not(windows))]
pub fn detect() -> Vec<Browser> {
    // Preview build: show the four supported browsers so the UI can be reviewed on Linux.
    ["Microsoft Edge", "Google Chrome", "Mozilla Firefox", "Brave"]
        .into_iter()
        .map(|name| Browser { name, path: PathBuf::from(format!("C:\\Program Files\\{name}\\app.exe")) })
        .collect()
}

/// The browser's own icon as RGBA pixels (width, height, data); `None` falls back to a badge.
#[cfg(not(windows))]
pub fn load_icon(_b: &Browser) -> Option<(usize, usize, Vec<u8>)> {
    None
}

/// Turns what the user typed into a URL that is safe to hand to a browser as its only argument
/// (see `safety::normalize_user_url`): only http and https, never a switch, a file or a script.
pub fn normalize_url(url: &str) -> Result<Option<String>, &'static str> {
    crate::safety::normalize_user_url(url)
}

/// Starts the browser with the (validated) address as its single argument. No shell is used.
pub fn launch(browser: &Browser, url: &str) -> std::io::Result<()> {
    let url = normalize_url(url).map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidInput, e))?;
    let mut cmd = Command::new(&browser.path);
    if let Some(url) = url {
        cmd.arg(url);
    }
    cmd.spawn().map(|_| ())
}

/// RGBA pixels of a browser icon (width, height, unmultiplied data).
pub type IconRgba = (usize, usize, Vec<u8>);
/// One extracted icon per browser, produced on a worker thread.
pub type IconJob = Vec<(&'static str, Option<IconRgba>)>;

/// Extracts every browser icon. Safe to call from a worker thread; the UI thread turns the
/// pixels into textures afterwards.
pub fn load_icons(list: &[Browser]) -> IconJob {
    list.iter().map(|b| (b.name, load_icon(b))).collect()
}

#[cfg(test)]
mod tests {
    use super::normalize_url;

    #[test]
    fn urls() {
        assert_eq!(normalize_url("example.com"), Ok(Some("https://example.com".to_owned())));
        assert_eq!(normalize_url(" https://a.b/c?d=1 "), Ok(Some("https://a.b/c?d=1".to_owned())));
        assert_eq!(normalize_url(""), Ok(None));
        assert!(normalize_url("--gpu-launcher=calc").is_err());
        assert!(normalize_url("a b").is_err());
        assert!(normalize_url("javascript:alert(1)").is_err());
        assert!(normalize_url("ms-cxh://x").is_err());
        assert!(normalize_url("file:///C:/Windows/win.ini").is_err());
    }
}

#[cfg(windows)]
mod native {
    use std::ffi::c_void;
    use std::path::PathBuf;

    use windows::core::PCWSTR;
    use windows::Win32::Graphics::Gdi::{
        DeleteObject, GetDC, GetDIBits, GetObjectW, ReleaseDC, BITMAP, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS,
    };
    use windows::Win32::System::Registry::{RegGetValueW, HKEY_LOCAL_MACHINE, RRF_RT_REG_EXPAND_SZ, RRF_RT_REG_SZ};
    use windows::Win32::UI::WindowsAndMessaging::{DestroyIcon, GetIconInfo, PrivateExtractIconsW, HICON, ICONINFO};

    use super::Browser;

    struct Candidate {
        name: &'static str,
        exe: &'static str,
        /// Paths relative to %ProgramFiles%, %ProgramFiles(x86)% or %LOCALAPPDATA%.
        rel: &'static str,
    }

    const CANDIDATES: &[Candidate] = &[
        Candidate { name: "Microsoft Edge", exe: "msedge.exe", rel: r"Microsoft\Edge\Application\msedge.exe" },
        Candidate { name: "Google Chrome", exe: "chrome.exe", rel: r"Google\Chrome\Application\chrome.exe" },
        Candidate { name: "Mozilla Firefox", exe: "firefox.exe", rel: r"Mozilla Firefox\firefox.exe" },
        Candidate { name: "Brave", exe: "brave.exe", rel: r"BraveSoftware\Brave-Browser\Application\brave.exe" },
    ];

    use crate::cmd::wide;

    /// Reads the default value of `HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths\<exe>`.
    /// HKCU is deliberately not used: any program running as the user can write there, which
    /// would let it make this app launch an arbitrary file as "your browser".
    fn app_path_from_registry(exe: &str) -> Option<PathBuf> {
        let subkey = wide(&format!(r"SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths\{exe}"));
        let mut buf = vec![0u16; 1024];
        let mut size = (buf.len() * 2) as u32;
        // SAFETY: `buf` is valid for `size` bytes and `subkey` is NUL-terminated.
        let err = unsafe {
            RegGetValueW(
                HKEY_LOCAL_MACHINE,
                PCWSTR(subkey.as_ptr()),
                PCWSTR::null(),
                RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ,
                None,
                Some(buf.as_mut_ptr().cast()),
                Some(&mut size),
            )
        };
        if err.0 != 0 {
            return None;
        }
        let len = (size as usize / 2).min(buf.len());
        let s = crate::safety::clean_registry_text(&String::from_utf16_lossy(&buf[..len]));
        let s = s.trim().trim_matches('"');
        (!s.is_empty()).then(|| PathBuf::from(s))
    }

    /// A browser path is accepted only if it is a plain local path to the expected file name
    /// inside Program Files or the user's local app folder, and the file exists.
    fn acceptable(p: &std::path::Path, exe: &str) -> bool {
        let s = p.display().to_string();
        let mut roots = crate::cmd::trusted_roots();
        roots.extend(crate::cmd::trusted_var("localappdata"));
        crate::safety::is_plain_local_path(&s)
            && crate::safety::file_name(&s).eq_ignore_ascii_case(exe)
            && roots.iter().any(|r| crate::safety::is_under(&s, r))
            && p.is_file()
    }

    fn from_common_paths(c: &Candidate) -> Option<PathBuf> {
        ["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"]
            .iter()
            .filter_map(|v| crate::cmd::trusted_var(v))
            .map(|base| PathBuf::from(base).join(c.rel))
            .find(|p| acceptable(p, c.exe))
    }

    pub fn detect() -> Vec<Browser> {
        CANDIDATES
            .iter()
            .filter_map(|c| {
                app_path_from_registry(c.exe)
                    .filter(|p| acceptable(p, c.exe))
                    .or_else(|| from_common_paths(c))
                    .map(|path| Browser { name: c.name, path })
            })
            .collect()
    }

    /// Extracts the executable's own icon (128 px if available) as unmultiplied RGBA.
    pub fn load_icon(b: &Browser) -> Option<(usize, usize, Vec<u8>)> {
        let mut file = [0u16; 260];
        for (i, u) in b.path.to_string_lossy().encode_utf16().take(259).enumerate() {
            file[i] = u;
        }
        let mut icon = [HICON::default(); 1];
        // SAFETY: `file` is NUL-terminated and `icon` has room for the one requested handle.
        let n = unsafe { PrivateExtractIconsW(&file, 0, 128, 128, Some(&mut icon), None, 0) };
        if n == 0 || n == u32::MAX || icon[0].is_invalid() {
            return None;
        }
        // SAFETY: `icon[0]` is a valid icon handle; every GDI object is released below.
        let out = unsafe { icon_to_rgba(icon[0]) };
        // SAFETY: the handle was created by PrivateExtractIconsW above.
        unsafe {
            let _ = DestroyIcon(icon[0]);
        }
        out
    }

    unsafe fn icon_to_rgba(icon: HICON) -> Option<(usize, usize, Vec<u8>)> {
        let mut info = ICONINFO::default();
        GetIconInfo(icon, &mut info).ok()?;
        let mut bmp = BITMAP::default();
        let got = GetObjectW(info.hbmColor.into(), std::mem::size_of::<BITMAP>() as i32, Some((&mut bmp as *mut BITMAP).cast::<c_void>()));
        let (w, h) = (bmp.bmWidth, bmp.bmHeight);
        let mut result = None;
        // 128 px is requested; anything larger than 1024 is not trusted (and keeps `w * h * 4` small).
        if got != 0 && (1..=1024).contains(&w) && (1..=1024).contains(&h) {
            let hdc = GetDC(None);
            let mut bi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w,
                    biHeight: -h, // top-down
                    biPlanes: 1,
                    biBitCount: 32,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut buf = vec![0u8; (w * h * 4) as usize];
            let lines = GetDIBits(hdc, info.hbmColor, 0, h as u32, Some(buf.as_mut_ptr().cast()), &mut bi, DIB_RGB_COLORS);
            ReleaseDC(None, hdc);
            if lines != 0 {
                #[allow(clippy::chunks_exact_to_as_chunks)]
                let opaque = buf.chunks_exact(4).all(|p| p[3] == 0);
                #[allow(clippy::chunks_exact_to_as_chunks)]
                for p in buf.chunks_exact_mut(4) {
                    p.swap(0, 2); // BGRA -> RGBA
                    if opaque {
                        p[3] = 255;
                    }
                }
                result = Some((w as usize, h as usize, buf));
            }
        }
        let _ = DeleteObject(info.hbmColor.into());
        let _ = DeleteObject(info.hbmMask.into());
        result
    }
}
