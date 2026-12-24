//! Disk usage (v0.14.0), inspired by Sysinternals DU: how much space a folder and its
//! sub-folders use, as a list and as a treemap. Read-only.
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
const MAX_DEPTH: usize = 12;
/// Children kept per folder (the rest are summed up as "Other").
const MAX_CHILDREN: usize = 60;

#[derive(Clone, Debug, Default)]
pub struct Node {
    pub name: String,
    pub path: String,
    pub bytes: u64,
    pub files: u64,
    pub folders: u64,
    pub is_dir: bool,
    pub children: Vec<Node>,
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
        let mut node = Node { name: name_of(dir), path: dir.display().to_string(), is_dir: true, ..Default::default() };
        let entries = match std::fs::read_dir(dir) {
            Ok(e) => e,
            Err(_) => {
                self.not_readable += 1;
                return node;
            }
        };
        let mut kids = Vec::new();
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
                let child = self.walk(&path, depth + 1);
                node.bytes += child.bytes;
                node.files += child.files;
                node.folders += child.folders + 1;
                kids.push(child);
            } else if meta.is_file() {
                let len = meta.len();
                node.bytes += len;
                node.files += 1;
                self.progress.bytes.fetch_add(len, Ordering::Relaxed);
                kids.push(Node { name: name_of(&path), path: path.display().to_string(), bytes: len, files: 1, ..Default::default() });
            }
        }
        kids.sort_by(|a, b| b.bytes.cmp(&a.bytes).then_with(|| a.name.cmp(&b.name)));
        if depth < MAX_DEPTH {
            if kids.len() > MAX_CHILDREN {
                let rest = kids.split_off(MAX_CHILDREN);
                let other = Node {
                    name: format!("Other ({} items)", rest.len()),
                    bytes: rest.iter().map(|k| k.bytes).sum(),
                    files: rest.iter().map(|k| k.files).sum(),
                    folders: rest.iter().map(|k| k.folders + u64::from(k.is_dir)).sum(),
                    ..Default::default()
                };
                kids.push(other);
            }
            node.children = kids;
        }
        node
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
        assert_eq!(r.root.children[0].children[0].name, "a.bin");
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn missing_folder_is_an_error() {
        assert!(scan(Path::new("/definitely/not/here-procwell"), &Progress::default()).is_err());
        assert!(check_folder("").is_err());
        assert!(check_folder("relative/path").is_err() || !cfg!(windows));
    }
}
