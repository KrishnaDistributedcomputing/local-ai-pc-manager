//! Disk usage (v0.14.0), inspired by Sysinternals DU: how much space a folder and its
//! sub-folders use, as a list and as a treemap. Actions (Open in Explorer / Recycle Bin)
//! live in `disk_actions` and only accept concrete paths, never summary rows.
//!
//! Links, junctions and other reparse points are listed but never entered, so a scan stays
//! inside the chosen folder and never pulls down cloud-only files. Folders Windows will not let
//! a standard user read are counted as "not readable" instead of failing the scan.

// Unsafe only for GetDiskFreeSpaceExW below; that block has a SAFETY comment.
#![allow(unsafe_code)]

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

/// Stop after this many entries so a scan of a whole drive cannot run for ever.
pub const MAX_ENTRIES: u64 = 3_000_000;
/// Levels of sub-folders kept for drilling into the treemap.
pub const MAX_DEPTH: usize = 6;
/// Children kept per folder (the rest are summed up as "Other").
pub const MAX_CHILDREN: usize = 30;

/// Volume serial + file index captured while walking the tree (scan time).
/// Recycle compares this to a fresh capture at execute time so a replaced folder is refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct PathIdentity {
    pub volume_serial: u32,
    pub file_index_high: u32,
    pub file_index_low: u32,
    pub is_dir: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Node {
    pub name: String,
    pub path: String,
    pub bytes: u64,
    pub files: u64,
    pub folders: u64,
    pub is_dir: bool,
    /// Filesystem identity at scan time. Aggregates leave this empty.
    pub identity: Option<PathIdentity>,
    pub children: Vec<Node>,
}

/// Capture volume serial + file index for a path. Used during scan and again at execute.
pub fn capture_identity(path: &Path) -> Option<PathIdentity> {
    #[cfg(windows)]
    {
        capture_identity_win(path)
    }
    #[cfg(not(windows))]
    {
        capture_identity_demo(path)
    }
}

#[cfg(not(windows))]
fn capture_identity_demo(path: &Path) -> Option<PathIdentity> {
    use std::collections::hash_map::DefaultHasher;
    use std::hash::{Hash, Hasher};
    if !path.exists() {
        return None;
    }
    let mut h = DefaultHasher::new();
    path.to_string_lossy().hash(&mut h);
    let v = h.finish();
    Some(PathIdentity {
        volume_serial: (v >> 32) as u32,
        file_index_high: (v >> 16) as u32,
        file_index_low: v as u32,
        is_dir: path.is_dir() || path.to_string_lossy().ends_with('/') || path.to_string_lossy().ends_with('\\'),
    })
}

#[cfg(windows)]
fn capture_identity_win(path: &Path) -> Option<PathIdentity> {
    use std::os::windows::ffi::OsStrExt;
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{CloseHandle, GENERIC_READ, HANDLE};
    use windows::Win32::Storage::FileSystem::{
        CreateFileW, GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_DIRECTORY, FILE_FLAG_BACKUP_SEMANTICS,
        FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
    };
    let w: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    // SAFETY: open for metadata only; share read/write/delete so we do not block the owner.
    let handle = unsafe {
        CreateFileW(
            PCWSTR(w.as_ptr()),
            GENERIC_READ.0,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            None,
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS,
            None,
        )
    }
    .ok()?;
    struct HandleGuard(HANDLE);
    impl Drop for HandleGuard {
        fn drop(&mut self) {
            // SAFETY: handle from CreateFileW above.
            let _ = unsafe { CloseHandle(self.0) };
        }
    }
    let guard = HandleGuard(handle);
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: valid open handle; info is a real out-parameter.
    unsafe { GetFileInformationByHandle(guard.0, &mut info) }.ok()?;
    Some(PathIdentity {
        volume_serial: info.dwVolumeSerialNumber,
        file_index_high: info.nFileIndexHigh,
        file_index_low: info.nFileIndexLow,
        is_dir: info.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY.0 != 0,
    })
}

#[derive(Clone, Debug, Default)]
pub struct ScanResult {
    pub root: Node,
    pub skipped: u64,
    pub not_readable: u64,
    pub truncated: bool,
    pub cancelled: bool,
    pub seconds: f64,
}

#[derive(Default)]
pub struct Progress {
    pub entries: std::sync::atomic::AtomicU64,
    pub bytes: std::sync::atomic::AtomicU64,
    pub cancel: AtomicBool,
}

struct Walker<'a> {
    progress: &'a Progress,
    skipped: u64,
    not_readable: u64,
    truncated: bool,
}

fn is_link(e: &std::fs::DirEntry) -> bool {
    let Ok(m) = e.metadata() else { return false };
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        m.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    {
        m.file_type().is_symlink()
    }
}

fn name_of(p: &Path) -> String {
    p.file_name().map_or_else(|| p.display().to_string(), |n| n.to_string_lossy().into_owned())
}

impl Walker<'_> {
    fn walk(&mut self, dir: &Path, depth: usize) -> Node {
        let mut node = Node {
            name: name_of(dir),
            path: dir.display().to_string(),
            is_dir: true,
            identity: capture_identity(dir),
            ..Default::default()
        };
        let entries = match std::fs::read_dir(dir) {
            Ok(e) => e,
            Err(_) => {
                self.not_readable += 1;
                return node;
            }
        };
        let mut kids = Vec::new();
        let mut own_files_bytes = 0u64;
        let mut own_files = 0u64;
        for entry in entries.flatten() {
            if self.progress.cancel.load(Ordering::Relaxed) {
                break;
            }
            let n = self.progress.entries.fetch_add(1, Ordering::Relaxed);
            if n >= MAX_ENTRIES {
                self.truncated = true;
                break;
            }
            let path = entry.path();
            if is_link(&entry) {
                self.skipped += 1;
                continue;
            }
            let Ok(meta) = entry.metadata() else {
                self.not_readable += 1;
                continue;
            };
            if meta.is_dir() {
                // Be gentle with the disk: pause briefly every so often.
                if self.progress.entries.load(Ordering::Relaxed).is_multiple_of(4000) {
                    std::thread::sleep(std::time::Duration::from_millis(2));
                }
                let child = self.walk(&path, depth + 1);
                node.bytes += child.bytes;
                node.files += child.files;
                node.folders += child.folders + 1;
                add_child(&mut kids, child, depth < MAX_DEPTH);
            } else if meta.is_file() {
                // File-level nodes are not kept: on a full drive they were millions of small
                // allocations. The folder keeps the totals, and one "Files" entry per folder
                // stands for all of its files so the charts still add up.
                let len = meta.len();
                node.bytes += len;
                node.files += 1;
                self.progress.bytes.fetch_add(len, Ordering::Relaxed);
                own_files_bytes += len;
                own_files += 1;
            }
        }
        if own_files > 0 && depth < MAX_DEPTH {
            kids.push(Node {
                name: if own_files == 1 { "1 file".to_owned() } else { format!("{} files", crate::procs::group_thousands(own_files)) },
                bytes: own_files_bytes,
                files: own_files,
                ..Default::default()
            });
        }
        node.children = if depth < MAX_DEPTH { keep_top(kids) } else { Vec::new() };
        node
    }
}

/// Adds a child, keeping the list bounded: once it grows past twice MAX_CHILDREN it is
/// trimmed to the largest ones plus one running "Other" entry, so a folder with millions of
/// files never holds millions of nodes in memory.
fn add_child(kids: &mut Vec<Node>, child: Node, keep: bool) {
    if !keep {
        return;
    }
    kids.push(child);
    if kids.len() > MAX_CHILDREN * 2 {
        *kids = keep_top(std::mem::take(kids));
    }
}

/// Keeps only the MAX_CHILDREN largest children, sorted largest first; the rest are summed up
/// as one "Other (N items)" entry, and their sub-trees are dropped to cap memory use.
fn keep_top(mut kids: Vec<Node>) -> Vec<Node> {
    kids.sort_by(|a, b| b.bytes.cmp(&a.bytes).then_with(|| a.name.cmp(&b.name)));
    // Earlier trims may already have left an "Other (N items)" entry; fold it in.
    let mut prev_other_n = 0u64;
    let mut prev_other = Node::default();
    if let Some(i) = kids.iter().position(|k| k.path.is_empty() && k.name.starts_with("Other (") && k.name.ends_with(" items)")) {
        prev_other = kids.remove(i);
        prev_other_n = prev_other.name.trim_start_matches("Other (").trim_end_matches(" items)").replace(',', "").parse().unwrap_or(0);
        kids.sort_by(|a, b| b.bytes.cmp(&a.bytes).then_with(|| a.name.cmp(&b.name)));
    }
    if kids.len() > MAX_CHILDREN || prev_other_n > 0 {
        let rest = if kids.len() > MAX_CHILDREN { kids.split_off(MAX_CHILDREN) } else { Vec::new() };
        let n = rest.len() as u64 + prev_other_n;
        let other = Node {
            name: format!("Other ({} items)", crate::procs::group_thousands(n)),
            bytes: rest.iter().map(|k| k.bytes).sum::<u64>() + prev_other.bytes,
            files: rest.iter().map(|k| k.files).sum::<u64>() + prev_other.files,
            folders: rest.iter().map(|k| k.folders + u64::from(k.is_dir)).sum::<u64>() + prev_other.folders,
            ..Default::default()
        };
        kids.push(other);
    }
    kids
}

/// Puts the current thread into Windows background mode: lowest CPU priority and very low
/// disk I/O priority, so a scan does not slow down the programs the user is working in.
/// Returns a guard that restores normal priority when dropped.
pub fn background_priority() -> BackgroundPriority {
    #[cfg(windows)]
    {
        use windows::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_MODE_BACKGROUND_BEGIN};
        // SAFETY: GetCurrentThread returns a pseudo-handle for the calling thread; the call only
        // changes that thread's scheduling and I/O priority.
        let ok = unsafe { SetThreadPriority(GetCurrentThread(), THREAD_MODE_BACKGROUND_BEGIN) }.is_ok();
        BackgroundPriority(ok)
    }
    #[cfg(not(windows))]
    {
        BackgroundPriority(false)
    }
}

pub struct BackgroundPriority(#[allow(dead_code)] bool);

impl Drop for BackgroundPriority {
    fn drop(&mut self) {
        #[cfg(windows)]
        if self.0 {
            use windows::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_MODE_BACKGROUND_END};
            // SAFETY: same pseudo-handle as in background_priority; restores this thread's priority.
            unsafe {
                let _ = SetThreadPriority(GetCurrentThread(), THREAD_MODE_BACKGROUND_END);
            }
        }
    }
}

/// Scans `root`. `root` must be a folder that exists.
pub fn scan(root: &Path, progress: &Progress) -> Result<ScanResult, String> {
    if !root.is_dir() {
        return Err(format!("{} is not a folder", root.display()));
    }
    if crate::know_ingest::is_link_path(root) {
        return Err("The chosen folder is a link or junction. Choose the real folder instead.".to_owned());
    }
    let _priority = background_priority();
    let t = Instant::now();
    let mut w = Walker { progress, skipped: 0, not_readable: 0, truncated: false };
    let mut node = w.walk(root, 0);
    node.name = root.display().to_string();
    Ok(ScanResult {
        root: node,
        skipped: w.skipped,
        not_readable: w.not_readable,
        truncated: w.truncated,
        cancelled: progress.cancel.load(Ordering::Relaxed),
        seconds: t.elapsed().as_secs_f64(),
    })
}

/// Checks a typed or picked folder path. Only plain local folders are allowed (no network
/// shares, no `..` tricks).
pub fn check_folder(p: &str) -> Result<PathBuf, String> {
    let p = p.trim().trim_matches('"');
    if p.is_empty() {
        return Err("Choose a folder first.".to_owned());
    }
    if cfg!(windows) && !crate::safety::is_plain_local_path(p) {
        return Err("Enter a local folder such as C:\\Users.".to_owned());
    }
    let path = PathBuf::from(p);
    if !path.is_dir() {
        return Err(format!("{p} is not a folder that exists."));
    }
    Ok(path)
}

/// The fixed drives of this PC, for the quick-pick buttons.
pub fn drives() -> Vec<String> {
    #[cfg(windows)]
    {
        ('A'..='Z').map(|c| format!("{c}:\\")).filter(|d| Path::new(d).is_dir()).collect()
    }
    #[cfg(not(windows))]
    {
        vec!["/".to_owned()]
    }
}

/// (total, free) bytes of the drive that holds `path`.
pub fn drive_space(path: &Path) -> Option<(u64, u64)> {
    imp_space(path)
}

#[cfg(windows)]
fn imp_space(path: &Path) -> Option<(u64, u64)> {
    use std::os::windows::ffi::OsStrExt;
    let w: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    let (mut avail, mut total, mut free) = (0u64, 0u64, 0u64);
    // SAFETY: `w` is a NUL-terminated UTF-16 path; the three out pointers are valid u64s.
    unsafe {
        windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW(
            windows::core::PCWSTR(w.as_ptr()),
            Some(&mut avail),
            Some(&mut total),
            Some(&mut free),
        )
    }
    .ok()?;
    Some((total, free))
}

#[cfg(not(windows))]
fn imp_space(_path: &Path) -> Option<(u64, u64)> {
    Some((512 * 1_073_741_824, 188 * 1_073_741_824))
}

/// Demo data for the Linux preview.
pub fn demo(root: &str) -> ScanResult {
    fn f(name: &str, mb: u64) -> Node {
        Node { name: name.into(), path: format!("C:\\Users\\demo\\{name}"), bytes: mb * 1_048_576, files: 1, ..Default::default() }
    }
    fn d(name: &str, kids: Vec<Node>) -> Node {
        let bytes = kids.iter().map(|k| k.bytes).sum();
        let files = kids.iter().map(|k| k.files).sum();
        Node {
            name: name.into(),
            path: format!("C:\\Users\\demo\\{name}"),
            bytes,
            files,
            folders: kids.iter().filter(|k| k.is_dir).count() as u64,
            is_dir: true,
            identity: None,
            children: kids,
        }
    }
    let mut root_node = d(
        "demo",
        vec![
            d("Videos", vec![f("holiday.mp4", 4200), f("screen-recording.mp4", 2600), f("clip.mov", 900)]),
            d(
                "AppData",
                vec![
                    d("Local", vec![d("Packages", vec![f("store-cache.bin", 3100)]), f("browser-cache.dat", 1800)]),
                    d("Roaming", vec![f("settings.json", 400)]),
                ],
            ),
            d("Downloads", vec![f("installer.exe", 1500), f("dataset.zip", 1200), f("photos.zip", 700)]),
            d("Documents", vec![d("Projects", vec![f("build-output.bin", 1100)]), f("report.docx", 60)]),
            d("Pictures", vec![f("2026", 980)]),
            d("Music", vec![f("library", 640)]),
            d("Desktop", vec![f("notes.txt", 12)]),
            f("pagefile-copy.tmp", 300),
        ],
    );
    root_node.name = root.to_owned();
    root_node.path = root.to_owned();
    ScanResult { root: root_node, skipped: 3, not_readable: 1, seconds: 1.4, ..Default::default() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scan_sums_files_and_sorts_children() {
        let base = std::env::temp_dir().join(format!("procwell-diskuse-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(base.join("big")).unwrap();
        std::fs::create_dir_all(base.join("small")).unwrap();
        std::fs::write(base.join("big/a.bin"), vec![0u8; 5000]).unwrap();
        std::fs::write(base.join("small/b.bin"), vec![0u8; 100]).unwrap();
        std::fs::write(base.join("c.bin"), vec![0u8; 10]).unwrap();
        let r = scan(&base, &Progress::default()).unwrap();
        assert_eq!(r.root.bytes, 5110);
        assert_eq!(r.root.files, 3);
        assert_eq!(r.root.folders, 2);
        assert_eq!(r.root.children[0].name, "big");
        assert_eq!(r.root.children[0].children[0].name, "1 file");
        assert_eq!(r.root.children[0].children[0].bytes, 5000);
        assert!(r.root.identity.is_some(), "scan must capture root identity");
        assert!(r.root.children[0].identity.is_some(), "scan must capture child folder identity");
        assert!(r.root.children[0].children[0].identity.is_none(), "aggregate file rows have no identity");
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn keep_top_caps_children_and_sums_the_rest() {
        let kids: Vec<Node> = (0..500u64)
            .map(|i| Node { name: format!("f{i}"), bytes: i, files: 1, children: vec![Node::default()], ..Default::default() })
            .collect();
        let kept = keep_top(kids);
        assert_eq!(kept.len(), MAX_CHILDREN + 1);
        assert_eq!(kept[0].bytes, 499);
        let other = kept.last().unwrap();
        assert!(other.name.starts_with(&format!("Other ({} items)", 500 - MAX_CHILDREN)), "{}", other.name);
        assert_eq!(other.bytes, (0..(500 - MAX_CHILDREN as u64)).sum::<u64>());
        assert!(other.children.is_empty());
    }

    #[test]
    fn cancelled_scan_stops_early() {
        let base = std::env::temp_dir().join(format!("procwell-diskuse-cancel-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        for i in 0..20 {
            std::fs::write(base.join(format!("f{i}.bin")), vec![0u8; 10]).unwrap();
        }
        let p = Progress::default();
        p.cancel.store(true, Ordering::Relaxed);
        let r = scan(&base, &p).unwrap();
        assert!(r.cancelled);
        assert_eq!(r.root.files, 0);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn missing_folder_is_an_error() {
        assert!(scan(Path::new("/definitely/not/here-procwell"), &Progress::default()).is_err());
        assert!(check_folder("").is_err());
        assert!(check_folder("relative/path").is_err() || !cfg!(windows));
    }
}
