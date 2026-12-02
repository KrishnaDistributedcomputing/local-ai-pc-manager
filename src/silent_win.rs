//! Windows camera capture for "Silent speak (Preview)" through Media Foundation.
//!
//! Media Foundation is loaded *at run time* (`LoadLibraryExW` with `LOAD_LIBRARY_SEARCH_SYSTEM32`,
//! then `GetProcAddress`), not linked. Windows "N" editions without the Media Feature Pack lack
//! these DLLs, and a normal import would stop the whole app from starting there. If a DLL or
//! function is missing, the owner sees a message and everything else keeps working. The COM
//! interface methods are plain vtable calls and need no import.
//!
//! Frames: the source reader converts to RGB32 (its built-in video processor), each frame is
//! shrunk to a 128 px preview copy in memory and handed to the UI. No file is written and no
//! network API is used.
//!
//! This file has been compiled for Windows but could not be run against a real camera when it
//! was written (the build machine has none). The first run on a PC is the first real test.

// Unsafe is needed here: Win32 audio/camera/speech calls (windows crate, COM) have no safe wrappers. Every block has a SAFETY comment.
#![allow(unsafe_code)]
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

use windows::core::{Interface, PCSTR, PCWSTR, PWSTR};
use windows::Win32::Foundation::HMODULE;
use windows::Win32::Media::MediaFoundation::{
    IMFActivate, IMFAttributes, IMFMediaBuffer, IMFMediaSource, IMFMediaType, IMFSample, IMFSourceReader, MFMediaType_Video,
    MFVideoFormat_RGB32, MF_DEVSOURCE_ATTRIBUTE_FRIENDLY_NAME, MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE,
    MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_GUID, MF_MT_DEFAULT_STRIDE, MF_MT_FRAME_SIZE, MF_MT_MAJOR_TYPE, MF_MT_SUBTYPE,
    MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING,
};
use windows::Win32::System::Com::{CoInitializeEx, CoTaskMemFree, CoUninitialize, COINIT_MULTITHREADED};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32};

use crate::silent::{downscale_bgrx, Msg};

/// `MF_VERSION` (SDK 2, API 0x70).
const MF_VERSION: u32 = 0x0002_0070;
/// `MF_SOURCE_READER_FIRST_VIDEO_STREAM`.
const FIRST_VIDEO_STREAM: u32 = 0xFFFF_FFFC;
const READERF_ERROR: u32 = 0x1;
const READERF_ENDOFSTREAM: u32 = 0x2;
/// At most this many preview frames per second go to the UI.
const PREVIEW_INTERVAL: Duration = Duration::from_millis(100);

type MfStartup = unsafe extern "system" fn(u32, u32) -> i32;
type MfShutdown = unsafe extern "system" fn() -> i32;
type MfCreateAttributes = unsafe extern "system" fn(*mut *mut c_void, u32) -> i32;
type MfCreateMediaType = unsafe extern "system" fn(*mut *mut c_void) -> i32;
type MfEnumDeviceSources = unsafe extern "system" fn(*mut c_void, *mut *mut *mut c_void, *mut u32) -> i32;
type MfCreateSourceReader = unsafe extern "system" fn(*mut c_void, *mut c_void, *mut *mut c_void) -> i32;

struct Mf {
    startup: MfStartup,
    shutdown: MfShutdown,
    create_attributes: MfCreateAttributes,
    create_media_type: MfCreateMediaType,
    enum_devices: MfEnumDeviceSources,
    create_reader: MfCreateSourceReader,
}

fn module(name: PCWSTR, shown: &str) -> Result<HMODULE, String> {
    // SAFETY: a constant, NUL-terminated name; System32 only.
    unsafe { LoadLibraryExW(name, None, LOAD_LIBRARY_SEARCH_SYSTEM32) }
        .map_err(|_| format!("Media Foundation ({shown}) is not installed on this PC. On Windows N editions, install the Media Feature Pack to use the camera."))
}

fn func<T: Copy>(m: HMODULE, name: &'static [u8]) -> Result<T, String> {
    debug_assert_eq!(*name.last().unwrap_or(&1), 0);
    debug_assert_eq!(std::mem::size_of::<T>(), std::mem::size_of::<usize>());
    // SAFETY: `name` is NUL-terminated; the caller picks T to match the documented signature.
    let p = unsafe { GetProcAddress(m, PCSTR(name.as_ptr())) }
        .ok_or_else(|| "this Windows version lacks a Media Foundation function".to_owned())?;
    // SAFETY: function pointer to function pointer of the same size (checked above).
    Ok(unsafe { std::mem::transmute_copy::<_, T>(&p) })
}

impl Mf {
    fn load() -> Result<Mf, String> {
        let plat = module(windows::core::w!("mfplat.dll"), "mfplat.dll")?;
        let mf = module(windows::core::w!("mf.dll"), "mf.dll")?;
        let rw = module(windows::core::w!("mfreadwrite.dll"), "mfreadwrite.dll")?;
        Ok(Mf {
            startup: func(plat, b"MFStartup\0")?,
            shutdown: func(plat, b"MFShutdown\0")?,
            create_attributes: func(plat, b"MFCreateAttributes\0")?,
            create_media_type: func(plat, b"MFCreateMediaType\0")?,
            enum_devices: func(mf, b"MFEnumDeviceSources\0")?,
            create_reader: func(rw, b"MFCreateSourceReaderFromMediaSource\0")?,
        })
    }

    fn attributes(&self) -> Result<IMFAttributes, String> {
        let mut p: *mut c_void = std::ptr::null_mut();
        // SAFETY: valid out pointer; on success it holds one owned IMFAttributes reference.
        let hr = unsafe { (self.create_attributes)(&mut p, 2) };
        if hr < 0 || p.is_null() {
            return Err(hr_text(hr));
        }
        // SAFETY: `p` is an owned, valid IMFAttributes pointer.
        Ok(unsafe { IMFAttributes::from_raw(p) })
    }
}

fn hr_text(hr: i32) -> String {
    match hr as u32 {
        0x8007_0005 => {
            "Windows blocked camera access. Turn on Settings > Privacy & security > Camera > \"Let desktop apps access your camera\"."
                .to_owned()
        }
        0xC00D_3704 | 0xC00D_3E85 => "The camera is in use by another program. Close it and try again.".to_owned(),
        c => format!("The camera could not be opened (error 0x{c:08X})."),
    }
}

fn err(e: windows::core::Error) -> String {
    hr_text(e.code().0)
}

/// Releases COM and Media Foundation when the capture ends, whichever way it ends.
struct Session<'a> {
    mf: &'a Mf,
    com: bool,
    started: bool,
}

impl Drop for Session<'_> {
    fn drop(&mut self) {
        // SAFETY: balanced with the successful MFStartup / CoInitializeEx calls in `run`.
        unsafe {
            if self.started {
                (self.mf.shutdown)();
            }
            if self.com {
                CoUninitialize();
            }
        }
    }
}

/// Runs until `stop` is set or the camera fails. Blocking: its own thread.
pub fn run(stop: &AtomicBool, tx: &Sender<Msg>, ctx: &eframe::egui::Context) -> Result<(), String> {
    let mf = Mf::load()?;
    // SAFETY: standard COM initialisation for this thread.
    let com = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok();
    let mut session = Session { mf: &mf, com, started: false };
    // SAFETY: MFStartup with the documented version and MFSTARTUP_FULL (0).
    let hr = unsafe { (mf.startup)(MF_VERSION, 0) };
    if hr < 0 {
        return Err(hr_text(hr));
    }
    session.started = true;

    // 1. Find the camera.
    let query = mf.attributes()?;
    // SAFETY: valid attribute store and constant GUIDs.
    unsafe { query.SetGUID(&MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE, &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_GUID) }.map_err(err)?;
    let mut list: *mut *mut c_void = std::ptr::null_mut();
    let mut count = 0u32;
    // SAFETY: valid out pointers; on success `list` is a CoTaskMem array of `count` owned IMFActivate pointers.
    let hr = unsafe { (mf.enum_devices)(query.as_raw(), &mut list, &mut count) };
    if hr < 0 {
        return Err(hr_text(hr));
    }
    let mut devices: Vec<IMFActivate> = Vec::new();
    if !list.is_null() {
        for i in 0..count as usize {
            // SAFETY: index < count; each element is an owned interface pointer (taken exactly once).
            let p = unsafe { *list.add(i) };
            if !p.is_null() {
                // SAFETY: valid owned IMFActivate pointer.
                devices.push(unsafe { IMFActivate::from_raw(p) });
            }
        }
        // SAFETY: the array itself was allocated with CoTaskMemAlloc by MFEnumDeviceSources.
        unsafe { CoTaskMemFree(Some(list.cast())) };
    }
    let Some(activate) = devices.into_iter().next() else {
        return Err("No camera was found on this PC.".to_owned());
    };
    let name = friendly_name(&activate).unwrap_or_else(|| "Camera".to_owned());

    // 2. Open it and ask for RGB32 frames.
    // SAFETY: `activate` is a valid activation object.
    let source: IMFMediaSource = unsafe { activate.ActivateObject() }.map_err(err)?;
    let guard = SourceGuard { source: &source, activate: &activate };
    let rattr = mf.attributes()?;
    // SAFETY: valid attribute store and key.
    unsafe { rattr.SetUINT32(&MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, 1) }.map_err(err)?;
    let mut rp: *mut c_void = std::ptr::null_mut();
    // SAFETY: valid source and attributes; on success `rp` holds one owned IMFSourceReader.
    let hr = unsafe { (mf.create_reader)(source.as_raw(), rattr.as_raw(), &mut rp) };
    if hr < 0 || rp.is_null() {
        return Err(hr_text(hr));
    }
    // SAFETY: `rp` is an owned, valid IMFSourceReader pointer.
    let reader = unsafe { IMFSourceReader::from_raw(rp) };
    let mut mp: *mut c_void = std::ptr::null_mut();
    // SAFETY: valid out pointer.
    let hr = unsafe { (mf.create_media_type)(&mut mp) };
    if hr < 0 || mp.is_null() {
        return Err(hr_text(hr));
    }
    // SAFETY: `mp` is an owned, valid IMFMediaType pointer.
    let want: IMFMediaType = unsafe { IMFMediaType::from_raw(mp) };
    // SAFETY: valid media type and constant GUIDs.
    unsafe {
        want.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video).map_err(err)?;
        want.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_RGB32).map_err(err)?;
        reader.SetCurrentMediaType(FIRST_VIDEO_STREAM, None, &want).map_err(err)?;
    }
    // SAFETY: valid reader.
    let cur = unsafe { reader.GetCurrentMediaType(FIRST_VIDEO_STREAM) }.map_err(err)?;
    // SAFETY: valid media type; the key holds a packed (width << 32 | height).
    let size = unsafe { cur.GetUINT64(&MF_MT_FRAME_SIZE) }.map_err(err)?;
    let (w, h) = ((size >> 32) as usize, (size & 0xFFFF_FFFF) as usize);
    // Negative = rows stored bottom-up. Missing: RGB32 defaults to bottom-up.
    // SAFETY: valid media type.
    let stride = unsafe { cur.GetUINT32(&MF_MT_DEFAULT_STRIDE) }.map(|s| s as i32).unwrap_or(-((w * 4) as i32));

    let _ = tx.send(Msg::Opened(name));
    ctx.request_repaint();

    // 3. Read frames until told to stop.
    let mut last = Instant::now() - PREVIEW_INTERVAL;
    while !stop.load(Ordering::SeqCst) {
        let mut flags = 0u32;
        let mut sample: Option<IMFSample> = None;
        // SAFETY: valid reader and out pointers; a synchronous read.
        unsafe { reader.ReadSample(FIRST_VIDEO_STREAM, 0, None, Some(&mut flags), None, Some(&mut sample)) }.map_err(err)?;
        if flags & (READERF_ERROR | READERF_ENDOFSTREAM) != 0 {
            return Err("The camera stopped sending pictures.".to_owned());
        }
        let Some(sample) = sample else { continue };
        if last.elapsed() < PREVIEW_INTERVAL {
            continue;
        }
        last = Instant::now();
        // SAFETY: valid sample.
        let buf: IMFMediaBuffer = unsafe { sample.ConvertToContiguousBuffer() }.map_err(err)?;
        let mut data: *mut u8 = std::ptr::null_mut();
        let mut len = 0u32;
        // SAFETY: valid buffer; Lock returns a pointer valid until Unlock.
        unsafe { buf.Lock(&mut data, None, Some(&mut len)) }.map_err(err)?;
        let frame = if data.is_null() {
            None
        } else {
            // SAFETY: `data` points at `len` readable bytes until Unlock below.
            let bytes = unsafe { std::slice::from_raw_parts(data, len as usize) };
            downscale_bgrx(bytes, w, h, stride)
        };
        // SAFETY: balanced with the successful Lock above.
        let _ = unsafe { buf.Unlock() };
        if let Some(f) = frame {
            if tx.send(Msg::Frame(f)).is_err() {
                break;
            }
            ctx.request_repaint();
        }
    }
    drop(reader);
    drop(guard);
    Ok(())
}

/// Releases the camera (the LED goes off) when the capture ends, whichever way it ends.
struct SourceGuard<'a> {
    source: &'a IMFMediaSource,
    activate: &'a IMFActivate,
}

impl Drop for SourceGuard<'_> {
    fn drop(&mut self) {
        // SAFETY: valid objects; Shutdown stops the device, ShutdownObject releases the activation.
        unsafe {
            let _ = self.source.Shutdown();
            let _ = self.activate.ShutdownObject();
        }
    }
}

fn friendly_name(a: &IMFActivate) -> Option<String> {
    let mut p = PWSTR::null();
    let mut n = 0u32;
    // SAFETY: valid activation object and out pointers; the string is CoTaskMem memory we free.
    unsafe {
        a.GetAllocatedString(&MF_DEVSOURCE_ATTRIBUTE_FRIENDLY_NAME, &mut p, &mut n).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0.cast()));
        s.map(|s| crate::safety::clip_text(&s, 80))
    }
}
