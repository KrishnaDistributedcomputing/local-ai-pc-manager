//! Know my PC, the *indexing* half: which files may be read, how their text is extracted and cut
//! into chunks, and the background thread that keeps the index (see `knowledge.rs`) up to date.
//!
//! Nothing here sends anything anywhere except chunk text to the embedding model on this PC.
//! Secrets are kept out in three layers: credential-like folders and file names are never read
//! (a fixed list the user cannot switch off), files that contain a private key block are skipped,
//! and password/token/key assignments inside text are replaced before the text is chunked.

// Unsafe is needed here: One Win32 call (SetThreadPriority) to lower the indexer thread's priority. Every block has a SAFETY comment.
#![allow(unsafe_code)]
use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::knowledge::{document_prefix, hash64, Cmd, DocKind, DocRec, Index, Knowledge, Progress, RunState, DEFAULT_MODEL, MAX_CHUNKS};
use crate::llm::OllamaCfg;

// ---------------------------------------------------------------------------------------------
// Settings
// ---------------------------------------------------------------------------------------------

pub const DEFAULT_EXTENSIONS: &[&str] = &[
    "txt", "md", "markdown", "rst", "log", "csv", "tsv", "json", "jsonl", "yaml", "yml", "toml", "ini", "cfg", "conf", "xml", "html",
    "htm", "rs", "py", "js", "ts", "tsx", "jsx", "java", "c", "h", "cpp", "hpp", "cs", "go", "rb", "php", "sh", "ps1", "bat", "cmd", "sql",
    "css", "scss", "tex", "docx", "pdf",
];

/// Folders to suggest (under the user's profile). Nothing is chosen by default.
pub const SUGGESTED_FOLDERS: &[&str] = &["Documents", "Desktop", "Developer"];

/// Most text kept from one file.
pub const MAX_TEXT_CHARS: usize = 600_000;
/// Most chunks from one file.
pub const MAX_FILE_CHUNKS: usize = 400;
pub const CHUNK_CHARS: usize = 3_200;
pub const OVERLAP_CHARS: usize = 480;
const MAX_WALK_FILES: usize = 250_000;
/// Directory entries looked at in one scan (files, folders and skipped items together).
const MAX_WALK_ENTRIES: usize = 3_000_000;
/// Text files are read only this far: the text kept per file is far shorter (`MAX_TEXT_CHARS`).
const TEXT_READ_CAP: u64 = 4 * 1024 * 1024;
/// Memory the parallel readers may hold at once (file bytes plus their decoded copies).
const READ_BUDGET: usize = 192 * 1024 * 1024;
/// Files read and prepared at the same time (the embedding itself runs in Ollama).
const READERS: usize = 3;
/// Waiting passages are embedded once there are this many.
const EMBED_BATCH_CHUNKS: usize = 32;
/// Most passages in one embedding request.
const EMBED_REQUEST_MAX: usize = 64;
/// Replaced documents are removed from the index in groups of this many (one pass each).
const STALE_FLUSH: usize = 64;
const MAX_DEPTH: usize = 24;
const MAX_FOLDERS: usize = 12;
const IDLE_START_SECS: u64 = 120;
const IDLE_BREAK_SECS: u64 = 10;
const SYSTEM_REFRESH_SECS: i64 = 6 * 3600;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct KnowConfig {
    pub folders: Vec<String>,
    /// Only files matching one of these (empty: every allowed type).
    pub include: Vec<String>,
    /// Extra patterns to leave out, on top of the fixed list.
    pub exclude: Vec<String>,
    pub extensions: Vec<String>,
    /// Largest file read, in MB.
    pub max_mb: u32,
    pub model: String,
    pub include_system: bool,
    pub only_idle: bool,
    pub auto_rescan: bool,
    pub rescan_minutes: u32,
}

impl Default for KnowConfig {
    fn default() -> Self {
        KnowConfig {
            folders: Vec::new(),
            include: Vec::new(),
            exclude: Vec::new(),
            extensions: DEFAULT_EXTENSIONS.iter().map(|s| (*s).to_owned()).collect(),
            max_mb: 5,
            model: DEFAULT_MODEL.to_owned(),
            include_system: true,
            only_idle: false,
            auto_rescan: true,
            rescan_minutes: 15,
        }
    }
}

fn config_path() -> PathBuf {
    crate::cmd::app_config_dir().join("know.json")
}

impl KnowConfig {
    pub fn load() -> KnowConfig {
        std::fs::read_to_string(config_path())
            .ok()
            .and_then(|t| serde_json::from_str::<KnowConfig>(&t).ok())
            .and_then(|c| c.validated_with(false).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) -> Result<(), String> {
        let text = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        crate::agents::write_atomic(&config_path(), &text)
    }

    /// Checks and tidies everything the user typed. Folders must exist.
    pub fn validated(&self) -> Result<KnowConfig, String> {
        self.validated_with(true)
    }

    fn validated_with(&self, must_exist: bool) -> Result<KnowConfig, String> {
        let mut c = self.clone();
        if c.folders.len() > MAX_FOLDERS {
            return Err(format!("choose at most {MAX_FOLDERS} folders"));
        }
        let mut folders = Vec::new();
        for f in &c.folders {
            let f = valid_folder_with(f, must_exist)?;
            if !folders.iter().any(|x: &String| x.eq_ignore_ascii_case(&f)) {
                folders.push(f);
            }
        }
        c.folders = folders;
        for list in [&mut c.include, &mut c.exclude] {
            list.retain(|p| !p.trim().is_empty());
            if list.len() > 40 {
                return Err("at most 40 patterns per list".to_owned());
            }
            for p in list.iter_mut() {
                *p = p.trim().to_owned();
                if p.chars().count() > 120 || p.chars().any(char::is_control) {
                    return Err(format!("the pattern '{}' is not valid", crate::safety::clip_text(p, 30)));
                }
            }
        }
        let mut exts = Vec::new();
        for e in &c.extensions {
            let e = e.trim().trim_start_matches('.').to_ascii_lowercase();
            if e.is_empty() {
                continue;
            }
            if e.len() > 10 || !e.bytes().all(|b| b.is_ascii_alphanumeric()) {
                return Err(format!("'{}' is not a file type", crate::safety::clip_text(&e, 12)));
            }
            if !exts.contains(&e) {
                exts.push(e);
            }
        }
        if exts.is_empty() {
            return Err("choose at least one file type".to_owned());
        }
        c.extensions = exts;
        c.max_mb = c.max_mb.clamp(1, 50);
        c.rescan_minutes = c.rescan_minutes.clamp(5, 1440);
        c.model = c.model.trim().to_owned();
        if !crate::llm::valid_model(&c.model) {
            return Err("the embedding model name is not valid".to_owned());
        }
        Ok(c)
    }
}

/// Folder names that are never indexed or entered (lower case). Credential stores, browser
/// profiles, dependency folders and build output.
const NEVER_DIRS: &[&str] = &[
    ".ssh",
    ".gnupg",
    ".aws",
    ".azure",
    ".kube",
    ".docker",
    ".terraform",
    ".password-store",
    "user data",
    "mozilla",
    ".mozilla",
    "google-chrome",
    "chromium",
    "appdata",
    "$recycle.bin",
    "system volume information",
    "node_modules",
    ".git",
    ".svn",
    ".hg",
    "target",
    "build",
    "dist",
    "out",
    "bin",
    "obj",
    ".gradle",
    ".idea",
    ".vs",
    "__pycache__",
    "venv",
    ".venv",
    ".tox",
    "site-packages",
    ".cache",
    ".next",
    ".nuget",
    ".npm",
    ".cargo",
    ".rustup",
    ".m2",
];

/// Folders that are only credential stores when inside `Microsoft` (Windows keeps DPAPI blobs,
/// saved credentials and the vault there).
const MS_SECRET_DIRS: &[&str] = &["credentials", "protect", "vault", "crypto", "systemcertificates"];

/// File names (glob patterns, lower case) that are never read, whatever the user chose.
const NEVER_FILES: &[&str] = &[
    ".env",
    ".env.*",
    "*.env",
    "*.pem",
    "*.key",
    "*.pfx",
    "*.p12",
    "*.pkcs12",
    "*.jks",
    "*.keystore",
    "*.ppk",
    "*.kdbx",
    "*.kdb",
    "*.1pux",
    "*.opvault",
    "*.gpg",
    "*.pgp",
    "*.ovpn",
    "*.rdp",
    "id_rsa*",
    "id_dsa*",
    "id_ecdsa*",
    "id_ed25519*",
    ".netrc",
    "_netrc",
    ".npmrc",
    ".pypirc",
    ".git-credentials",
    ".pgpass",
    "credentials",
    "credentials.*",
    "*credential*",
    "*password*",
    "*passwd*",
    "*secret*",
    "*.tfstate",
    "*.tfstate.*",
    "*.tfvars",
    "login data*",
    "cookies*",
    "web data",
    "logins.json",
    "key3.db",
    "key4.db",
    "signons.sqlite",
    "wallet.dat",
    "*.wallet",
    "*.sqlite",
    "*.sqlite3",
    "*.db",
    "*.mdb",
    "*.accdb",
    "ntuser.dat*",
    "sam",
    "*.hive",
    "*_history",
    "*.history",
    "consolehost_history.txt",
    "*.rdg",
    "*.vault",
    "*.keychain",
    "*.kwallet",
];

pub fn dir_never(name: &str, parent: &str) -> bool {
    let n = name.to_ascii_lowercase();
    NEVER_DIRS.contains(&n.as_str()) || (parent.eq_ignore_ascii_case("microsoft") && MS_SECRET_DIRS.contains(&n.as_str()))
}

pub fn file_never(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    NEVER_FILES.iter().any(|p| glob_match(p, &n))
}

/// A folder the user may choose: real, local, not a drive root, not Windows or Program Files, and
/// not a credential store or browser profile. Returns the tidied path.
pub fn valid_folder(path: &str) -> Result<String, String> {
    valid_folder_with(path, true)
}

/// `must_exist` is false when an old setting is read back: a folder on an unplugged drive is kept
/// in the list (and reported as not found by the scan) instead of the whole setting being dropped.
pub fn valid_folder_with(path: &str, must_exist: bool) -> Result<String, String> {
    let p = path.trim().trim_end_matches(['\\', '/']).to_owned();
    if p.is_empty() {
        return Err("enter a folder".to_owned());
    }
    if cfg!(windows) {
        if !crate::safety::is_plain_local_path(&format!("{p}\\")) || p.len() <= 2 {
            return Err(format!(
                "'{}' is not a folder on this PC (use a path like C:\\Users\\you\\Documents; network paths are not allowed)",
                crate::safety::clip_text(&p, 60)
            ));
        }
        let mut roots = crate::cmd::trusted_roots();
        if let Some(pd) = crate::cmd::trusted_var("programdata") {
            roots.push(pd);
        }
        if roots.iter().any(|r| crate::safety::is_under(&p, r)) {
            return Err("Windows and Program Files folders hold programs, not your documents".to_owned());
        }
    } else if !p.starts_with('/') || p.split('/').any(|c| c == ".." || c == ".") || p.chars().any(char::is_control) || p.len() < 2 {
        return Err(format!("'{}' is not a plain absolute folder path", crate::safety::clip_text(&p, 60)));
    }
    let comps: Vec<&str> = p.split(['\\', '/']).filter(|c| !c.is_empty()).collect();
    for (i, c) in comps.iter().enumerate() {
        let prev = if i > 0 { comps[i - 1] } else { "" };
        if dir_never(c, prev)
            && !matches!(c.to_ascii_lowercase().as_str(), "build" | "dist" | "out" | "bin" | "obj" | "target" | "node_modules" | ".git")
        {
            return Err(format!("'{c}' holds credentials, browser profiles or caches and is never indexed"));
        }
    }
    if must_exist {
        if !Path::new(&p).is_dir() {
            return Err(format!("'{}' is not an existing folder", crate::safety::clip_text(&p, 60)));
        }
        if is_link_path(Path::new(&p)) {
            return Err(format!(
                "'{}' is a link or junction; choose the real folder it points to (links are never followed)",
                crate::safety::clip_text(&p, 60)
            ));
        }
    }
    Ok(p)
}

/// The suggested folders that exist on this PC.
pub fn suggested_folders() -> Vec<String> {
    let home = home_dir();
    let mut out = Vec::new();
    if let Some(h) = home {
        for s in SUGGESTED_FOLDERS {
            let p = h.join(s);
            if p.is_dir() {
                out.push(p.to_string_lossy().into_owned());
            }
        }
    }
    out
}

fn home_dir() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        use windows::Win32::UI::Shell::FOLDERID_Profile;
        crate::cmd::known_folder(&FOLDERID_Profile).map(PathBuf::from)
    }
    #[cfg(not(windows))]
    {
        std::env::var_os("HOME").map(PathBuf::from)
    }
}

// ---------------------------------------------------------------------------------------------
// Globs
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Copy)]
enum Tok {
    Lit(char),
    One,
    Star,
    Deep,
}

fn norm(s: &str) -> String {
    s.replace('\\', "/").to_lowercase()
}

/// Case-insensitive glob: `*` any run without a slash, `**` any run, `?` one character.
/// Backslashes count as slashes. Cost is pattern length times text length.
pub fn glob_match(pat: &str, text: &str) -> bool {
    let (pat, text) = (norm(pat), norm(text));
    let mut toks = Vec::new();
    let mut it = pat.chars().peekable();
    while let Some(c) = it.next() {
        match c {
            '*' => {
                let mut deep = false;
                while it.peek() == Some(&'*') {
                    it.next();
                    deep = true;
                }
                toks.push(if deep { Tok::Deep } else { Tok::Star });
            }
            '?' => toks.push(Tok::One),
            c => toks.push(Tok::Lit(c)),
        }
    }
    let t: Vec<char> = text.chars().collect();
    let n = t.len();
    let mut cur = vec![false; n + 1];
    cur[0] = true;
    for tok in toks {
        let mut next = vec![false; n + 1];
        match tok {
            Tok::Lit(c) => {
                for j in 0..n {
                    if cur[j] && t[j] == c {
                        next[j + 1] = true;
                    }
                }
            }
            Tok::One => {
                for j in 0..n {
                    if cur[j] && t[j] != '/' {
                        next[j + 1] = true;
                    }
                }
            }
            Tok::Star | Tok::Deep => {
                for j in 0..=n {
                    next[j] = cur[j] || (j > 0 && next[j - 1] && (matches!(tok, Tok::Deep) || t[j - 1] != '/'));
                }
            }
        }
        cur = next;
    }
    cur[n]
}

/// A pattern without a slash matches the name; one with a slash matches the path below the folder.
fn pattern_hits(pats: &[String], rel: &str, name: &str) -> bool {
    pats.iter().any(|p| {
        let p = p.trim().trim_end_matches(['/', '\\']);
        if p.is_empty() {
            false
        } else if p.contains('/') || p.contains('\\') {
            glob_match(p, rel)
        } else {
            glob_match(p, name)
        }
    })
}

// ---------------------------------------------------------------------------------------------
// Walking
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Debug)]
pub struct Cand {
    /// The chosen folder this file was found under (for the check at read time).
    pub root: std::sync::Arc<str>,
    pub path: String,
    pub name: String,
    pub ext: String,
    pub mtime: i64,
    pub size: u64,
}

#[derive(Default, Debug)]
pub struct Walk {
    pub files: Vec<Cand>,
    pub skipped: HashMap<&'static str, usize>,
    pub missing: Vec<String>,
    pub truncated: bool,
}

pub const R_TYPE: &str = "other file types";
pub const R_BIG: &str = "larger than the size limit";
pub const R_PATTERN: &str = "left out by your patterns";
pub const R_SECRET: &str = "credential-like names (never read)";
pub const R_DIR: &str = "excluded folders (node_modules, .git, build, AppData ...)";
pub const R_PDF: &str = "PDF (text extraction not supported yet)";
pub const R_BINARY: &str = "binary or unreadable";
pub const R_KEY: &str = "contained a private key";
pub const R_EMPTY: &str = "no text";
pub const R_PATH: &str = "unusual file names";
pub const R_LINK: &str = "links, junctions and cloud placeholders (never followed)";
pub const R_MOVED: &str = "changed or moved while being read";

fn unix(t: std::io::Result<std::time::SystemTime>) -> i64 {
    t.ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs() as i64)
}

/// Windows junctions, mount points and cloud placeholders: never entered, so nothing outside the
/// chosen folder is read and no cloud file is downloaded just to be indexed.
#[cfg(windows)]
fn is_reparse_point(e: &std::fs::DirEntry) -> bool {
    use std::os::windows::fs::MetadataExt;
    e.metadata().is_ok_and(|m| m.file_attributes() & 0x400 != 0)
}

#[cfg(not(windows))]
fn is_reparse_point(_: &std::fs::DirEntry) -> bool {
    false
}

/// True when `p` itself is a symbolic link, junction or other reparse point.
pub fn is_link_path(p: &Path) -> bool {
    let Ok(m) = std::fs::symlink_metadata(p) else { return false };
    #[cfg(windows)]
    let reparse = {
        use std::os::windows::fs::MetadataExt;
        m.file_attributes() & 0x400 != 0
    };
    #[cfg(not(windows))]
    let reparse = false;
    m.file_type().is_symlink() || reparse
}

/// Lists the files that may be indexed. Skips links (so a link cannot lead out of the chosen
/// folder), credential-like and build folders, and files that are too big or the wrong type.
pub fn walk(cfg: &KnowConfig, stop: &mut dyn FnMut(usize) -> bool) -> Walk {
    let mut w = Walk::default();
    let max_bytes = u64::from(cfg.max_mb) * 1024 * 1024;
    let mut seen: HashSet<String> = HashSet::new();
    let mut examined = 0usize;
    'folders: for root in &cfg.folders {
        let root_path = PathBuf::from(root);
        let root_arc: std::sync::Arc<str> = std::sync::Arc::from(root.as_str());
        if !root_path.is_dir() || is_link_path(&root_path) {
            w.missing.push(root.clone());
            continue;
        }
        let mut stack: Vec<(PathBuf, String, usize)> = vec![(root_path.clone(), String::new(), 0)];
        while let Some((dir, parent_name, depth)) = stack.pop() {
            let Ok(rd) = std::fs::read_dir(&dir) else { continue };
            for entry in rd.flatten() {
                if !stop(w.files.len()) {
                    break 'folders;
                }
                let Ok(ft) = entry.file_type() else { continue };
                if ft.is_symlink() || is_reparse_point(&entry) {
                    *w.skipped.entry(R_LINK).or_insert(0) += 1;
                    continue;
                }
                examined += 1;
                if examined > MAX_WALK_ENTRIES {
                    w.truncated = true;
                    break 'folders;
                }
                // A name that is not valid Unicode would be changed by the lossy conversion into a
                // different (or colliding) path, so such files are left out rather than guessed at.
                let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
                    *w.skipped.entry(R_PATH).or_insert(0) += 1;
                    continue;
                };
                let path = entry.path();
                let rel = path.strip_prefix(&root_path).map(|p| p.to_string_lossy().replace('\\', "/")).unwrap_or_else(|_| name.clone());
                if ft.is_dir() {
                    if dir_never(&name, &parent_name) {
                        *w.skipped.entry(R_DIR).or_insert(0) += 1;
                    } else if pattern_hits(&cfg.exclude, &rel, &name) {
                        *w.skipped.entry(R_PATTERN).or_insert(0) += 1;
                    } else if depth < MAX_DEPTH {
                        stack.push((path, name, depth + 1));
                    }
                    continue;
                }
                if !ft.is_file() {
                    continue;
                }
                if w.files.len() >= MAX_WALK_FILES {
                    w.truncated = true;
                    break 'folders;
                }
                if file_never(&name) {
                    *w.skipped.entry(R_SECRET).or_insert(0) += 1;
                    continue;
                }
                let ext = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
                if ext.is_empty() || !cfg.extensions.contains(&ext) {
                    *w.skipped.entry(R_TYPE).or_insert(0) += 1;
                    continue;
                }
                if pattern_hits(&cfg.exclude, &rel, &name) || (!cfg.include.is_empty() && !pattern_hits(&cfg.include, &rel, &name)) {
                    *w.skipped.entry(R_PATTERN).or_insert(0) += 1;
                    continue;
                }
                let Ok(md) = entry.metadata() else { continue };
                if md.len() > max_bytes {
                    *w.skipped.entry(R_BIG).or_insert(0) += 1;
                    continue;
                }
                let Some(path_s) = path.to_str().map(str::to_owned) else {
                    *w.skipped.entry(R_PATH).or_insert(0) += 1;
                    continue;
                };
                let plain = if cfg!(windows) { crate::safety::is_plain_local_path(&path_s) } else { !path_s.chars().any(char::is_control) };
                if !plain {
                    *w.skipped.entry(R_PATH).or_insert(0) += 1;
                    continue;
                }
                if !seen.insert(path_s.to_lowercase()) {
                    continue;
                }
                w.files.push(Cand { root: root_arc.clone(), path: path_s, name, ext, mtime: unix(md.modified()), size: md.len() });
            }
        }
    }
    w
}

// ---------------------------------------------------------------------------------------------
// Reading text out of files
// ---------------------------------------------------------------------------------------------

pub enum Extracted {
    Text { text: String, scrubbed: usize },
    Skip(&'static str),
}

/// How much of a file is read: text-like files only as far as the kept text can reach, a .docx all
/// of it (a zip needs its end).
fn read_cap(ext: &str, max_bytes: u64) -> u64 {
    match ext {
        "docx" => max_bytes,
        "html" | "htm" => max_bytes.min(2 * TEXT_READ_CAP),
        _ => max_bytes.min(TEXT_READ_CAP),
    }
}

fn read_capped(f: std::fs::File, ext: &str, max_bytes: u64) -> Result<Vec<u8>, &'static str> {
    let cap = read_cap(ext, max_bytes);
    let mut bytes = Vec::new();
    f.take(cap + 1).read_to_end(&mut bytes).map_err(|_| R_BINARY)?;
    if bytes.len() as u64 > cap {
        if ext == "docx" {
            return Err(R_BIG);
        }
        bytes.truncate(cap as usize);
    }
    Ok(bytes)
}

/// Reads one file and returns clean, secret-scrubbed text, or the reason it was skipped.
#[cfg(test)]
pub fn extract_file(path: &Path, ext: &str, max_bytes: u64) -> Extracted {
    if ext == "pdf" {
        return Extracted::Skip(R_PDF);
    }
    let Ok(f) = std::fs::File::open(path) else { return Extracted::Skip(R_BINARY) };
    match read_capped(f, ext, max_bytes) {
        Ok(bytes) => extract_bytes(&bytes, ext),
        Err(why) => Extracted::Skip(why),
    }
}

/// Opens `path` for reading only if it is, at this moment, an ordinary file inside `root` (a
/// canonical path) that the never-read rules allow. The walk checked all of this earlier; files
/// and folders can be swapped for links between the walk and the read, so it is checked again on
/// the open handle and on the path it really resolves to.
fn open_checked(path: &Path, root: &Path, max_bytes: u64) -> Result<std::fs::File, &'static str> {
    if is_link_path(path) {
        return Err(R_LINK);
    }
    let mut oo = std::fs::OpenOptions::new();
    oo.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // Open a link itself instead of what it points to; the attribute check below then refuses it.
        oo.custom_flags(0x0020_0000); // FILE_FLAG_OPEN_REPARSE_POINT
    }
    let f = oo.open(path).map_err(|_| R_BINARY)?;
    let md = f.metadata().map_err(|_| R_BINARY)?;
    if !md.is_file() {
        return Err(R_LINK);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if md.file_attributes() & 0x400 != 0 {
            return Err(R_LINK);
        }
    }
    if md.len() > max_bytes {
        return Err(R_BIG);
    }
    let real = std::fs::canonicalize(path).map_err(|_| R_MOVED)?;
    let Ok(rel) = real.strip_prefix(root) else { return Err(R_MOVED) };
    let parts: Vec<String> = rel.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect();
    let Some((name, dirs)) = parts.split_last() else { return Err(R_MOVED) };
    if file_never(name) {
        return Err(R_SECRET);
    }
    let mut prev = root.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    for d in dirs {
        if dir_never(d, &prev) {
            return Err(R_DIR);
        }
        prev.clone_from(d);
    }
    Ok(f)
}

/// `extract_file` for a file found by the walk: re-checked at read time (see `open_checked`).
fn extract_checked(c: &Cand, root: Option<&Path>, max_bytes: u64) -> Extracted {
    if c.ext == "pdf" {
        return Extracted::Skip(R_PDF);
    }
    let Some(root) = root else { return Extracted::Skip(R_MOVED) };
    match open_checked(Path::new(&c.path), root, max_bytes).and_then(|f| read_capped(f, &c.ext, max_bytes)) {
        Ok(bytes) => extract_bytes(&bytes, &c.ext),
        Err(why) => Extracted::Skip(why),
    }
}

pub fn extract_bytes(bytes: &[u8], ext: &str) -> Extracted {
    let raw = match ext {
        "docx" => match docx_text(bytes) {
            Ok(t) => t,
            Err(_) => return Extracted::Skip(R_BINARY),
        },
        "html" | "htm" => match decode_text(bytes) {
            Some(t) => html_to_text(&t),
            None => return Extracted::Skip(R_BINARY),
        },
        _ => match decode_text(bytes) {
            Some(t) => t,
            None => return Extracted::Skip(R_BINARY),
        },
    };
    let text = tidy(&raw);
    if text.contains("PRIVATE KEY-----") {
        return Extracted::Skip(R_KEY);
    }
    let (text, scrubbed) = scrub_secrets(&text);
    if text.trim().chars().count() < 20 {
        return Extracted::Skip(R_EMPTY);
    }
    Extracted::Text { text, scrubbed }
}

/// UTF-8 or UTF-16 (with a byte-order mark) text; `None` for binary data.
fn decode_text(b: &[u8]) -> Option<String> {
    if b.starts_with(&[0xFF, 0xFE]) || b.starts_with(&[0xFE, 0xFF]) {
        let le = b[0] == 0xFF;
        let units: Vec<u16> = b[2..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| if le { u16::from_le_bytes([c[0], c[1]]) } else { u16::from_be_bytes([c[0], c[1]]) })
            .collect();
        return Some(String::from_utf16_lossy(&units));
    }
    if b.iter().take(4096).any(|x| *x == 0) {
        return None;
    }
    let b = b.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(b);
    Some(String::from_utf8_lossy(b).into_owned())
}

/// Line endings, control characters, runs of blank lines and long unbroken runs (base64, minified
/// code, data URIs) cleaned up; length limited.
pub fn tidy(s: &str) -> String {
    let mut out = String::with_capacity(s.len().min(MAX_TEXT_CHARS + 1024));
    let mut blank = 0;
    let mut chars = 0;
    for line in s.lines() {
        let line: String = line.chars().filter(|c| !c.is_control() || *c == '\t').collect();
        let line = squash_long_runs(line.trim_end());
        if line.is_empty() {
            blank += 1;
            if blank > 1 {
                continue;
            }
        } else {
            blank = 0;
        }
        chars += line.chars().count() + 1;
        out.push_str(&line);
        out.push('\n');
        if chars >= MAX_TEXT_CHARS {
            break;
        }
    }
    out
}

fn squash_long_runs(line: &str) -> String {
    if line.len() < 200 {
        return line.to_owned();
    }
    let mut out = String::new();
    let mut run = String::new();
    let flush = |run: &mut String, out: &mut String| {
        if run.chars().count() >= 200 {
            out.push_str("<long data removed>");
        } else {
            out.push_str(run);
        }
        run.clear();
    };
    for c in line.chars() {
        if c.is_whitespace() {
            flush(&mut run, &mut out);
            out.push(c);
        } else {
            run.push(c);
        }
    }
    flush(&mut run, &mut out);
    out
}

/// Visible text of an HTML page: tags, comments, scripts and styles removed, a few entities decoded.
pub fn html_to_text(html: &str) -> String {
    let lower = html.to_ascii_lowercase();
    let b = html.as_bytes();
    let mut out = String::with_capacity(html.len() / 2);
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'<' {
            if lower[i..].starts_with("<!--") {
                i = lower[i..].find("-->").map_or(b.len(), |p| i + p + 3);
                continue;
            }
            let rest = &lower[i + 1..];
            let name: String = rest.trim_start_matches('/').chars().take_while(|c| c.is_ascii_alphanumeric()).collect();
            if (name == "script" || name == "style") && !rest.starts_with('/') {
                let close = format!("</{name}");
                i = lower[i..].find(&close).map_or(b.len(), |p| i + p);
                i = lower[i..].find('>').map_or(b.len(), |p| i + p + 1);
                continue;
            }
            if matches!(
                name.as_str(),
                "p" | "br"
                    | "div"
                    | "li"
                    | "tr"
                    | "h1"
                    | "h2"
                    | "h3"
                    | "h4"
                    | "h5"
                    | "h6"
                    | "table"
                    | "ul"
                    | "ol"
                    | "section"
                    | "article"
                    | "pre"
            ) {
                out.push('\n');
            } else {
                out.push(' ');
            }
            i = lower[i..].find('>').map_or(b.len(), |p| i + p + 1);
            continue;
        }
        let next = html[i..].find('<').map_or(b.len(), |p| i + p);
        out.push_str(&html[i..next]);
        i = next;
    }
    let out = out
        .replace("&nbsp;", " ")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&amp;", "&");
    let mut lines: Vec<String> = Vec::new();
    for l in out.lines() {
        let l = l.split_whitespace().collect::<Vec<_>>().join(" ");
        if !l.is_empty() {
            lines.push(l);
        }
    }
    lines.join("\n")
}

// ---- docx: a zip file holding word/document.xml ----------------------------------------------

/// Largest `word/document.xml` unpacked (a real document of hundreds of pages is a few MB).
const ZIP_ENTRY_LIMIT: usize = 16 * 1024 * 1024;
/// Most XML nodes parsed from one document; the parser's own default is no limit.
const XML_NODE_LIMIT: u32 = 1_500_000;

fn u16le(b: &[u8], at: usize) -> Option<usize> {
    b.get(at..at + 2).map(|s| usize::from(u16::from_le_bytes([s[0], s[1]])))
}

fn u32le(b: &[u8], at: usize) -> Option<usize> {
    b.get(at..at + 4).map(|s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]) as usize)
}

/// Reads one entry of a zip file (stored or deflated, no encryption, no zip64). The unpacked size
/// is limited, so a zip bomb cannot exhaust memory.
pub fn zip_read(zip: &[u8], want: &str, limit: usize) -> Result<Vec<u8>, String> {
    let bad = || "not a readable zip file".to_owned();
    let start = zip.len().saturating_sub(22 + 65_535);
    let eocd = (start..zip.len().saturating_sub(21)).rev().find(|&i| zip[i..].starts_with(&[0x50, 0x4b, 0x05, 0x06])).ok_or_else(bad)?;
    let count = u16le(zip, eocd + 10).ok_or_else(bad)?;
    let mut pos = u32le(zip, eocd + 16).ok_or_else(bad)?;
    for _ in 0..count.min(10_000) {
        if zip.get(pos..pos + 4) != Some(&[0x50, 0x4b, 0x01, 0x02]) {
            return Err(bad());
        }
        let flags = u16le(zip, pos + 8).ok_or_else(bad)?;
        let method = u16le(zip, pos + 10).ok_or_else(bad)?;
        let csize = u32le(zip, pos + 20).ok_or_else(bad)?;
        let usize_ = u32le(zip, pos + 24).ok_or_else(bad)?;
        let (nlen, elen, clen) =
            (u16le(zip, pos + 28).ok_or_else(bad)?, u16le(zip, pos + 30).ok_or_else(bad)?, u16le(zip, pos + 32).ok_or_else(bad)?);
        let local = u32le(zip, pos + 42).ok_or_else(bad)?;
        let name = zip.get(pos + 46..pos + 46 + nlen).ok_or_else(bad)?;
        pos += 46 + nlen + elen + clen;
        if name != want.as_bytes() {
            continue;
        }
        if flags & 1 != 0 {
            return Err("the file is encrypted".to_owned());
        }
        if usize_ > limit || csize > zip.len() || (method == 0 && csize > limit) {
            return Err("the file inside is too large".to_owned());
        }
        if zip.get(local..local + 4) != Some(&[0x50, 0x4b, 0x03, 0x04]) {
            return Err(bad());
        }
        let data_at = local + 30 + u16le(zip, local + 26).ok_or_else(bad)? + u16le(zip, local + 28).ok_or_else(bad)?;
        let data = zip.get(data_at..data_at + csize).ok_or_else(bad)?;
        return match method {
            0 => Ok(data.to_vec()),
            8 => miniz_oxide::inflate::decompress_to_vec_with_limit(data, limit)
                .map_err(|_| "could not unpack (damaged or too large)".to_owned()),
            _ => Err("unsupported compression".to_owned()),
        };
    }
    Err(format!("{want} not found in the file"))
}

/// The text of a .docx: every paragraph of `word/document.xml`.
pub fn docx_text(zip: &[u8]) -> Result<String, String> {
    let xml = zip_read(zip, "word/document.xml", ZIP_ENTRY_LIMIT)?;
    let xml = String::from_utf8(xml).map_err(|_| "document.xml is not text".to_owned())?;
    let opts = roxmltree::ParsingOptions { allow_dtd: false, nodes_limit: XML_NODE_LIMIT, ..roxmltree::ParsingOptions::default() };
    let doc = roxmltree::Document::parse_with_options(&xml, opts).map_err(|_| "document.xml is not valid or too complex".to_owned())?;
    let mut out = String::new();
    for n in doc.descendants().filter(roxmltree::Node::is_element) {
        match n.tag_name().name() {
            "p" => {
                if !out.ends_with('\n') && !out.is_empty() {
                    out.push('\n');
                }
            }
            "tab" => out.push('\t'),
            "br" | "cr" => out.push('\n'),
            "t" => out.extend(n.children().filter_map(|c| c.text())),
            _ => {}
        }
        if out.len() > MAX_TEXT_CHARS * 4 {
            break;
        }
    }
    Ok(out)
}

// ---- secrets ---------------------------------------------------------------------------------

const REMOVED: &str = "<secret removed>";
const SECRET_KEYS: &[&str] = &[
    "password",
    "passwd",
    "pwd",
    "passphrase",
    "secret",
    "token",
    "api_key",
    "apikey",
    "api-key",
    "access_key",
    "accesskey",
    "accountkey",
    "sharedaccesskey",
    "private_key",
    "authorization",
    "credential",
];
const TOKEN_PREFIXES: &[&str] = &[
    "ghp_",
    "gho_",
    "ghu_",
    "ghs_",
    "github_pat_",
    "glpat-",
    "sk-",
    "sk_live_",
    "rk_live_",
    "xoxb-",
    "xoxp-",
    "xoxa-",
    "AKIA",
    "ASIA",
    "AIza",
    "ya29.",
    "npm_",
];

fn looks_like_token(t: &str) -> bool {
    (t.len() >= 20 && TOKEN_PREFIXES.iter().any(|p| t.starts_with(p)))
        || (t.len() >= 40 && t.starts_with("eyJ") && t.matches('.').count() == 2)
}

/// Replaces values assigned to password/secret/token/key names, known token shapes and JWTs.
/// Best effort: it catches the common shapes, not every possible secret. Returns the new text and
/// how many values were replaced.
pub fn scrub_secrets(text: &str) -> (String, usize) {
    let mut out = String::with_capacity(text.len() + 1);
    let mut count = 0;
    for line in text.lines() {
        let (l, n) = scrub_line(line);
        count += n;
        out.push_str(&l);
        out.push('\n');
    }
    (out, count)
}

/// Where `key` next occurs at or after `scan`, remembering the answer: each key is searched for
/// once per stretch of the line, not once per loop pass, so the line is read a fixed number of
/// times however many keywords it holds.
fn next_key(lower: &str, key: &str, scan: usize, cache: &mut usize) -> Option<usize> {
    const NONE: usize = usize::MAX;
    const UNSET: usize = usize::MAX - 1;
    if *cache == NONE {
        return None;
    }
    if *cache == UNSET || *cache < scan {
        *cache = lower[scan..].find(key).map_or(NONE, |p| scan + p);
    }
    (*cache != NONE).then_some(*cache)
}

fn scrub_line(line: &str) -> (std::borrow::Cow<'_, str>, usize) {
    use std::borrow::Cow;
    let mut count = 0;
    let b = line.as_bytes();
    // A value can only follow a keyword after `:` or `=`, or after a `--switch`; the other shapes
    // need `://` (which has a `:`) or the word "bearer". Most lines of prose have none of these,
    // and for them the sixteen keyword searches are skipped.
    let may_keys = b.iter().any(|c| matches!(c, b':' | b'=')) || line.contains("--");
    let may_bearer = b.windows(7).any(|w| w.eq_ignore_ascii_case(b"bearer "));
    let lower = if may_keys || may_bearer { line.to_ascii_lowercase() } else { String::new() };
    let mut out = String::new();
    let (mut copied, mut scan) = (0, 0);
    let mut cache = [usize::MAX - 1; SECRET_KEYS.len()];
    while may_keys && scan < b.len() {
        let mut best: Option<(usize, &str)> = None;
        for (i, k) in SECRET_KEYS.iter().enumerate() {
            if let Some(p) = next_key(&lower, k, scan, &mut cache[i]) {
                if best.is_none_or(|x| p < x.0) {
                    best = Some((p, k));
                }
            }
        }
        let Some((pos, key)) = best else { break };
        let mut j = pos + key.len();
        while j < b.len() && (b[j].is_ascii_alphanumeric() || b[j] == b'_' || b[j] == b'-') {
            j += 1;
        }
        scan = j;
        let mut k = j;
        if k < b.len() && (b[k] == b'"' || b[k] == b'\'') {
            k += 1;
        }
        while k < b.len() && (b[k] == b' ' || b[k] == b'\t') {
            k += 1;
        }
        // `--password hunter2`: a command-line switch followed by its value.
        let switch = pos >= 2 && &b[pos - 2..pos] == b"--" && j < b.len() && b[j] == b' ';
        if switch {
            k = j + 1;
        } else {
            if k >= b.len() || (b[k] != b':' && b[k] != b'=') {
                continue;
            }
            k += 1;
            if k < b.len() && b[k] == b'>' {
                k += 1;
            }
            while k < b.len() && (b[k] == b' ' || b[k] == b'\t') {
                k += 1;
            }
        }
        if k >= b.len() {
            break;
        }
        let end = if key == "authorization" {
            b.len()
        } else if b[k] == b'"' || b[k] == b'\'' {
            line[k + 1..].find(b[k] as char).map_or(b.len(), |p| k + 1 + p + 1)
        } else {
            line[k..].find([' ', '\t', ',', ';', '&', ')', '}']).map_or(b.len(), |p| k + p)
        };
        let value = line[k..end].trim_matches(['"', '\'']);
        if value.chars().count() >= 3 && value != REMOVED && !value.starts_with("<secret") && !(switch && value.starts_with('-')) {
            out.push_str(&line[copied..k]);
            out.push_str(REMOVED);
            copied = end;
            scan = end;
            count += 1;
        }
    }
    let mut cur: Cow<str> = if copied == 0 {
        Cow::Borrowed(line)
    } else {
        out.push_str(&line[copied..]);
        Cow::Owned(out)
    };
    if lower.contains("://") || lower.contains("bearer ") {
        let (r, n) = scrub_urls_and_bearer(&cur);
        if n > 0 {
            cur = Cow::Owned(r);
            count += n;
        }
    }
    // Known token shapes anywhere in the line: runs of token characters that look like one.
    let bytes = cur.as_bytes();
    let (mut at, mut i) = (0usize, 0usize);
    let mut res: Option<String> = None;
    while i < bytes.len() {
        if bytes[i].is_ascii_alphanumeric() || matches!(bytes[i], b'_' | b'-' | b'.' | b'+' | b'/' | b'=') {
            let start = i;
            while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || matches!(bytes[i], b'_' | b'-' | b'.' | b'+' | b'/' | b'=')) {
                i += 1;
            }
            if i - start >= 20 && looks_like_token(&cur[start..i]) {
                let r = res.get_or_insert_with(|| String::with_capacity(cur.len()));
                r.push_str(&cur[at..start]);
                r.push_str(REMOVED);
                at = i;
                count += 1;
            }
        } else {
            i += 1;
        }
    }
    if let Some(mut r) = res {
        r.push_str(&cur[at..]);
        return (Cow::Owned(r), count);
    }
    (cur, count)
}

/// `scheme://user:password@host` (the password is replaced) and `Bearer <token>` (the token is).
fn scrub_urls_and_bearer(line: &str) -> (String, usize) {
    let lower = line.to_ascii_lowercase();
    let mut out = String::with_capacity(line.len());
    let (mut at, mut count) = (0usize, 0usize);
    let mut from = 0usize;
    while let Some(p) = lower[from..].find("://") {
        let start = from + p + 3;
        from = start;
        let end = line[start..].find(['/', ' ', '\t', '"', '\'', '?', '#']).map_or(line.len(), |e| start + e);
        let auth = &line[start..end];
        if let Some((userinfo, _)) = auth.rsplit_once('@') {
            if let Some((_, pass)) = userinfo.split_once(':') {
                if pass.chars().count() >= 3 && pass != REMOVED {
                    let pass_at = start + userinfo.len() - pass.len();
                    out.push_str(&line[at..pass_at]);
                    out.push_str(REMOVED);
                    at = pass_at + pass.len();
                    count += 1;
                }
            }
        }
    }
    out.push_str(&line[at..]);
    let lower = out.to_ascii_lowercase();
    let mut res = String::with_capacity(out.len());
    let (mut at, mut from) = (0usize, 0usize);
    while let Some(p) = lower[from..].find("bearer ") {
        let start = from + p + 7;
        from = start;
        let end = out[start..].find([' ', '\t', '"', '\'', ',', ';']).map_or(out.len(), |e| start + e);
        if end - start >= 16 && &out[start..end] != REMOVED {
            res.push_str(&out[at..start]);
            res.push_str(REMOVED);
            at = end;
            from = end;
            count += 1;
        }
    }
    res.push_str(&out[at..]);
    (res, count)
}

// ---- chunking --------------------------------------------------------------------------------

/// About 800 tokens (3,200 characters) per chunk with 15% overlap, cut at a paragraph, line,
/// sentence or word boundary where one exists in the last 40% of the window.
pub fn chunk_text(text: &str) -> Vec<String> {
    chunk_with(text, CHUNK_CHARS, OVERLAP_CHARS)
}

pub fn chunk_with(text: &str, target: usize, overlap: usize) -> Vec<String> {
    let c: Vec<char> = text.chars().collect();
    let n = c.len();
    let mut out: Vec<String> = Vec::new();
    let mut start = 0;
    while start < n {
        let mut end = (start + target).min(n);
        if end < n {
            let lo = start + target * 6 / 10;
            let find = |pred: &dyn Fn(usize) -> bool| (lo..end).rev().find(|&p| pred(p));
            let cut = find(&|p| p >= 2 && c[p - 1] == '\n' && c[p - 2] == '\n')
                .or_else(|| find(&|p| p >= 1 && c[p - 1] == '\n'))
                .or_else(|| find(&|p| p >= 2 && c[p - 1] == ' ' && matches!(c[p - 2], '.' | '!' | '?')))
                .or_else(|| find(&|p| p >= 1 && c[p - 1].is_whitespace()));
            if let Some(p) = cut {
                end = p;
            }
        }
        let piece: String = c[start..end].iter().collect();
        let piece = piece.trim();
        if !piece.is_empty() {
            out.push(piece.to_owned());
        }
        if end >= n {
            break;
        }
        let mut next = end.saturating_sub(overlap);
        while next < end && !c[next].is_whitespace() {
            next += 1;
        }
        while next < end && c[next].is_whitespace() {
            next += 1;
        }
        start = next.max(start + 1);
    }
    if out.len() > 1 {
        out.retain(|p| p.chars().count() >= 20);
    }
    out.truncate(MAX_FILE_CHUNKS);
    out
}

// ---------------------------------------------------------------------------------------------
// Keeping the index in step with the files
// ---------------------------------------------------------------------------------------------

pub type EmbedFn<'a> = &'a dyn Fn(&[String]) -> Result<Vec<Vec<f32>>, String>;

#[derive(Default, Debug)]
pub struct SyncOut {
    pub added: usize,
    pub updated: usize,
    pub unchanged: usize,
    pub removed: usize,
    pub chunks: usize,
    pub scrubbed: usize,
    pub aborted: bool,
    pub skipped: HashMap<&'static str, usize>,
}

pub struct Tick<'a> {
    pub file: &'a str,
    pub done: usize,
    pub total: usize,
}

fn embed_texts(embed: EmbedFn, model: &str, items: &[(&str, &str)]) -> Result<Vec<Vec<f32>>, String> {
    let prefix = document_prefix(model);
    let mut out = Vec::with_capacity(items.len());
    for batch in items.chunks(EMBED_REQUEST_MAX) {
        let inputs: Vec<String> = batch.iter().map(|(title, t)| format!("{prefix}{title}\n{t}")).collect();
        let v = embed(&inputs)?;
        if v.len() != inputs.len() {
            return Err("the embedding model returned the wrong number of vectors".to_owned());
        }
        out.extend(v);
    }
    Ok(out)
}

fn locked<'a, T>(r: &'a RwLock<T>) -> Result<std::sync::RwLockWriteGuard<'a, T>, String> {
    r.write().map_err(|_| "the index is unavailable".to_owned())
}

/// Limits how many bytes the reader threads hold at once.
struct Budget {
    used: std::sync::Mutex<usize>,
    freed: std::sync::Condvar,
}

impl Budget {
    fn take(&self, n: usize) -> usize {
        let n = n.min(READ_BUDGET);
        let mut u = self.used.lock().unwrap_or_else(|e| e.into_inner());
        while *u > 0 && *u + n > READ_BUDGET {
            u = self.freed.wait(u).unwrap_or_else(|e| e.into_inner());
        }
        *u += n;
        n
    }

    fn give(&self, n: usize) {
        let mut u = self.used.lock().unwrap_or_else(|e| e.into_inner());
        *u = u.saturating_sub(n);
        self.freed.notify_all();
    }
}

/// What a reader thread found in one file.
enum Prep {
    Skip(&'static str),
    /// The text is what the index already holds (only the file's time or size changed).
    Same,
    Fresh {
        hash: u64,
        chunks: Vec<String>,
        scrubbed: usize,
    },
}

/// A file read and cut into passages, waiting to be embedded.
struct Ready<'a> {
    cand: &'a Cand,
    hash: u64,
    chunks: Vec<String>,
}

/// Brings the index in line with `cands`: files that vanished are removed, files whose modified
/// time or size changed are read again (and only re-embedded when their text really changed), new
/// files are added. `tick` is called for each file as it is finished and stops the run by
/// returning false.
///
/// Files are read, cleaned and cut by a few reader threads while this thread embeds, in requests
/// that hold passages from several small files together. Replaced documents are dropped from the
/// index in groups, not one by one.
pub fn sync_files(
    index: &RwLock<Index>,
    cands: &[Cand],
    max_bytes: u64,
    model: &str,
    embed: EmbedFn,
    tick: &mut dyn FnMut(&Tick) -> bool,
) -> Result<SyncOut, String> {
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    let mut out = SyncOut::default();
    // path -> (position in the index, modified time, size, text hash)
    let mut known: HashMap<String, (u32, i64, u64, u64)> = {
        let ix = index.read().map_err(|_| "the index is unavailable".to_owned())?;
        ix.docs
            .iter()
            .enumerate()
            .filter(|(_, d)| d.kind == DocKind::File)
            .map(|(i, d)| (d.path.clone(), (i as u32, d.mtime, d.size, d.hash)))
            .collect()
    };
    let present: HashSet<&str> = cands.iter().map(|c| c.path.as_str()).collect();
    let gone: HashSet<String> = known.keys().filter(|p| !present.contains(p.as_str())).cloned().collect();
    if !gone.is_empty() {
        let mut ix = locked(index)?;
        out.removed = ix.remove_paths(&gone);
        // Positions moved: read them back.
        known = ix
            .docs
            .iter()
            .enumerate()
            .filter(|(_, d)| d.kind == DocKind::File)
            .map(|(i, d)| (d.path.clone(), (i as u32, d.mtime, d.size, d.hash)))
            .collect();
    }
    let todo: Vec<&Cand> = cands.iter().filter(|c| known.get(&c.path).is_none_or(|k| k.1 != c.mtime || k.2 != c.size)).collect();
    out.unchanged = cands.len() - todo.len();
    if todo.is_empty() {
        return Ok(out);
    }
    // Canonical form of each chosen folder, for the check made when a file is opened.
    let mut roots: HashMap<&str, Option<PathBuf>> = HashMap::new();
    for c in &todo {
        roots.entry(&c.root).or_insert_with(|| std::fs::canonicalize(&*c.root).ok());
    }
    // What the index held for each file about to be read, so the readers can tell an unchanged text.
    let old_hash: HashMap<&str, u64> = todo.iter().filter_map(|c| known.get(&c.path).map(|k| (c.path.as_str(), k.3))).collect();
    let next = AtomicUsize::new(0);
    let stop = AtomicBool::new(false);
    let budget = Budget { used: std::sync::Mutex::new(0), freed: std::sync::Condvar::new() };
    let readers = READERS.min(std::thread::available_parallelism().map_or(2, |n| n.get())).max(1);
    let (tx, rx) = std::sync::mpsc::sync_channel::<(usize, Prep)>(readers * 2);
    let mut stale: HashSet<u32> = HashSet::new();
    let mut touched: Vec<(u32, i64, u64)> = Vec::new();
    let mut pending: Vec<Ready> = Vec::new();
    let mut pending_chunks = 0usize;

    // Writes the waiting files to the index (one embedding request per 32 passages) and drops the
    // documents they replace, when enough have piled up or the run ends.
    let flush = |pending: &mut Vec<Ready>,
                 stale: &mut HashSet<u32>,
                 touched: &mut Vec<(u32, i64, u64)>,
                 out: &mut SyncOut,
                 known: &mut HashMap<String, (u32, i64, u64, u64)>,
                 all: bool|
     -> Result<(), String> {
        if !pending.is_empty() {
            let items: Vec<(&str, &str)> =
                pending.iter().flat_map(|r| r.chunks.iter().map(|c| (r.cand.name.as_str(), c.as_str()))).collect();
            let vectors = embed_texts(embed, model, &items)?;
            drop(items);
            let mut vectors = vectors.into_iter();
            let mut ix = locked(index)?;
            for r in pending.drain(..) {
                let n = r.chunks.len();
                let vs: Vec<Vec<f32>> = vectors.by_ref().take(n).collect();
                if ix.chunks.len() + n > MAX_CHUNKS {
                    return Err(format!("the index is full ({MAX_CHUNKS} passages): choose fewer folders or a smaller size limit"));
                }
                let rec = DocRec {
                    path: r.cand.path.clone(),
                    kind: DocKind::File,
                    title: crate::safety::clip_text(&r.cand.name, 120),
                    mtime: r.cand.mtime,
                    size: r.cand.size,
                    hash: r.hash,
                    chunks: 0,
                };
                out.chunks += n;
                if let Some(k) = known.get(&r.cand.path) {
                    stale.insert(k.0);
                    out.updated += 1;
                } else {
                    out.added += 1;
                }
                ix.add_doc(rec, r.chunks.into_iter().zip(vs).collect())?;
                // The new document's position is the last one; later files see it as known.
                known.insert(r.cand.path.clone(), ((ix.docs.len() - 1) as u32, r.cand.mtime, r.cand.size, r.hash));
            }
            drop(ix);
        }
        if !touched.is_empty() || !stale.is_empty() {
            let mut ix = locked(index)?;
            for (d, m, s) in touched.drain(..) {
                ix.touch(d as usize, m, s);
            }
            if all || stale.len() >= STALE_FLUSH {
                let remap = ix.remove_docs(stale);
                stale.clear();
                for v in known.values_mut() {
                    v.0 = remap.get(v.0 as usize).copied().unwrap_or(u32::MAX);
                }
                known.retain(|_, v| v.0 != u32::MAX);
            }
        }
        Ok(())
    };

    let result: Result<(), String> = std::thread::scope(|scope| {
        let mut spawned = 0;
        for n in 0..readers {
            let tx = tx.clone();
            let (todo, roots, next, stop, budget, old_hash) = (&todo, &roots, &next, &stop, &budget, &old_hash);
            let started = std::thread::Builder::new().name(format!("know-read-{n}")).spawn_scoped(scope, move || {
                lower_priority();
                loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    if i >= todo.len() || stop.load(Ordering::Relaxed) {
                        return;
                    }
                    let c = todo[i];
                    let held = budget.take(if c.ext == "docx" {
                        (c.size as usize).saturating_add(96 << 20)
                    } else {
                        (c.size.min(TEXT_READ_CAP * 2) as usize) * 3
                    });
                    let root = roots.get(&*c.root).and_then(|r| r.as_deref());
                    let prep = match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| extract_checked(c, root, max_bytes))) {
                        Ok(Extracted::Skip(why)) => Prep::Skip(why),
                        Ok(Extracted::Text { text, scrubbed }) => {
                            let hash = hash64(&text);
                            if old_hash.get(c.path.as_str()).is_some_and(|h| *h == hash) {
                                Prep::Same
                            } else {
                                Prep::Fresh { hash, chunks: chunk_text(&text), scrubbed }
                            }
                        }
                        Err(_) => Prep::Skip(R_BINARY),
                    };
                    budget.give(held);
                    if tx.send((i, prep)).is_err() {
                        return;
                    }
                }
            });
            spawned += usize::from(started.is_ok());
        }
        drop(tx);
        if spawned == 0 {
            return Err("could not start the file readers".to_owned());
        }
        let mut done = 0usize;
        let mut r: Result<(), String> = Ok(());
        while let Ok((i, prep)) = rx.recv() {
            let c = todo[i];
            if !tick(&Tick { file: &c.name, done, total: todo.len() }) {
                out.aborted = true;
                break;
            }
            done += 1;
            let existing = known.get(&c.path).copied();
            match prep {
                Prep::Skip(why) => {
                    *out.skipped.entry(why).or_insert(0) += 1;
                    // A file that can no longer be indexed (now a key file, now too big, ...) leaves the index.
                    if let Some(k) = existing {
                        stale.insert(k.0);
                    }
                }
                Prep::Same => {
                    if let Some(k) = existing {
                        touched.push((k.0, c.mtime, c.size));
                        if let Some(e) = known.get_mut(&c.path) {
                            e.1 = c.mtime;
                            e.2 = c.size;
                        }
                    }
                    out.unchanged += 1;
                }
                Prep::Fresh { hash, chunks, scrubbed } => {
                    out.scrubbed += scrubbed;
                    if chunks.is_empty() {
                        *out.skipped.entry(R_EMPTY).or_insert(0) += 1;
                        if let Some(k) = existing {
                            stale.insert(k.0);
                        }
                    } else {
                        pending_chunks += chunks.len();
                        pending.push(Ready { cand: c, hash, chunks });
                    }
                }
            }
            if pending_chunks >= EMBED_BATCH_CHUNKS || stale.len() >= STALE_FLUSH {
                pending_chunks = 0;
                if let Err(e) = flush(&mut pending, &mut stale, &mut touched, &mut out, &mut known, false) {
                    r = Err(e);
                    break;
                }
            }
        }
        stop.store(true, Ordering::Relaxed);
        drop(rx);
        if r.is_ok() && !out.aborted {
            r = flush(&mut pending, &mut stale, &mut touched, &mut out, &mut known, true);
        } else {
            // Stopped or failed: keep what is already embedded, drop what is only prepared.
            pending.clear();
            let _ = flush(&mut pending, &mut stale, &mut touched, &mut out, &mut known, true);
        }
        r
    });
    result?;
    Ok(out)
}

// ---------------------------------------------------------------------------------------------
// System facts as documents
// ---------------------------------------------------------------------------------------------

pub struct SysDoc {
    pub path: &'static str,
    pub title: &'static str,
    pub text: String,
}

/// One scheduled-task line for the Know my PC system index: already-sanitized program only.
/// Returns empty when the program is empty so callers omit the line.
pub fn format_task_index_line(path: &str, program: &crate::autoruns::SanitizedProgram, enabled: bool, flag: Option<&str>) -> String {
    if program.is_empty() {
        return String::new();
    }
    format!(
        "{} | {} | {}{}",
        crate::safety::clip_text(path, 100),
        crate::safety::clip_text(program.as_str(), 160),
        if enabled { "enabled" } else { "disabled" },
        flag.map(|f| format!(" | flagged: {f}")).unwrap_or_default()
    )
}

pub const SYSTEM_PATHS: &[&str] = &["system://overview", "system://hardware", "system://software", "system://services", "system://startup"];

/// Stores system documents, embedding only the ones whose text changed. Returns how many changed.
pub fn sync_system(index: &RwLock<Index>, docs: Vec<SysDoc>, model: &str, embed: EmbedFn, now: i64) -> Result<usize, String> {
    let mut changed = 0;
    for d in docs {
        let hash = hash64(&d.text);
        let same = index.read().map_err(|_| "the index is unavailable".to_owned())?.doc(d.path).is_some_and(|r| r.hash == hash);
        if same {
            if let Some(r) = locked(index)?.docs.iter_mut().find(|r| r.path == d.path) {
                r.mtime = now;
            }
            continue;
        }
        let chunks = chunk_text(&d.text);
        if chunks.is_empty() {
            continue;
        }
        let items: Vec<(&str, &str)> = chunks.iter().map(|c| (d.title, c.as_str())).collect();
        let vectors = embed_texts(embed, model, &items)?;
        let rec = DocRec {
            path: d.path.to_owned(),
            kind: DocKind::System,
            title: d.title.to_owned(),
            mtime: now,
            size: d.text.len() as u64,
            hash,
            chunks: 0,
        };
        let mut ix = locked(index)?;
        ix.remove_paths(&HashSet::from([d.path.to_owned()]));
        ix.add_doc(rec, chunks.into_iter().zip(vectors).collect())?;
        changed += 1;
    }
    Ok(changed)
}

/// Collects the system documents from Windows (blocking: worker thread). Sources that fail are
/// left out and named in the second value.
pub fn collect_system() -> (Vec<SysDoc>, Vec<String>) {
    use crate::manage::imp;
    use std::fmt::Write as _;
    let mut docs = Vec::new();
    let mut notes = Vec::new();
    let mut guard = |name: &str, r: Result<Option<SysDoc>, String>| match r {
        Ok(Some(d)) => docs.push(d),
        Ok(None) => {}
        Err(e) => notes.push(format!("{name}: {e}")),
    };
    let run = |f: &dyn Fn() -> Result<Option<SysDoc>, String>| {
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)).unwrap_or_else(|_| Err("failed unexpectedly".to_owned()))
    };
    guard(
        "overview",
        run(&|| {
            let mut cache = crate::agent_tools::Cache::default();
            let s = cache.stats();
            Ok(Some(SysDoc {
                path: "system://overview",
                title: "PC overview (CPU, memory, drives)",
                text: format!("Overview of this PC\n{}", crate::agent_tools::snapshot_text(s)),
            }))
        }),
    );
    guard(
        "hardware",
        run(&|| {
            let inv = imp::load_inventory()?;
            let mut t = String::from("Hardware of this PC (computer, processor, memory, disks, graphics card GPU, network)\n");
            for (title, sec) in [
                ("Computer", &inv.system),
                ("Operating system", &inv.os),
                ("Processor (CPU)", &inv.cpu),
                ("BIOS and motherboard", &inv.firmware),
            ] {
                let _ = writeln!(t, "{title}:");
                for (k, v) in sec.iter().filter(|(k, _)| !k.to_ascii_lowercase().contains("serial")) {
                    let _ = writeln!(t, "  {k}: {v}");
                }
            }
            let _ = writeln!(
                t,
                "Memory (RAM): {} total{}",
                crate::procs::fmt_bytes(inv.mem_total),
                inv.mem_slots.map(|s| format!(", {s} slots")).unwrap_or_default()
            );
            for m in &inv.memory {
                let _ = writeln!(
                    t,
                    "  {}: {} {} {}",
                    m.slot,
                    crate::procs::fmt_bytes(m.capacity),
                    m.manufacturer,
                    m.speed_mhz.map(|s| format!("{s} MHz")).unwrap_or_default()
                );
            }
            let _ = writeln!(t, "Disks:");
            for d in &inv.disks {
                let _ = writeln!(t, "  {} — {} {} {} — health {}", d.model, crate::procs::fmt_bytes(d.size), d.media, d.bus, d.health);
            }
            let _ = writeln!(t, "Graphics cards (GPU):");
            for g in &inv.gpus {
                let _ = writeln!(
                    t,
                    "  {} — video memory {} — driver {} — {}",
                    g.name,
                    g.vram.map(crate::procs::fmt_bytes).unwrap_or_else(|| "unknown".into()),
                    g.driver,
                    g.resolution
                );
            }
            let _ = writeln!(t, "Network adapters:");
            for n in &inv.nics {
                let _ = writeln!(t, "  {}", n.name);
            }
            Ok(Some(SysDoc { path: "system://hardware", title: "Hardware (CPU, RAM, disks, GPU)", text: t }))
        }),
    );
    guard(
        "software",
        run(&|| {
            let mut list = imp::load_software()?;
            list.sort_by_key(|a| a.name.to_lowercase());
            let mut t = format!("Installed software: {} programs (name | version | publisher | installed)\n", list.len());
            for p in list.iter().take(600) {
                let _ = writeln!(
                    t,
                    "{} | {} | {} | {}",
                    crate::safety::clip_text(&p.name, 80),
                    crate::safety::clip_text(&p.version, 30),
                    crate::safety::clip_text(&p.publisher, 50),
                    p.installed
                );
            }
            Ok(Some(SysDoc { path: "system://software", title: "Installed software", text: t }))
        }),
    );
    guard(
        "services",
        run(&|| {
            let list = imp::load_services()?;
            let running = list.iter().filter(|s| s.state.eq_ignore_ascii_case("running")).count();
            let mut t =
                format!("Windows services: {} in total, {running} running (name | display name | state | start type)\n", list.len());
            for s in list.iter().take(400) {
                let _ = writeln!(
                    t,
                    "{} | {} | {} | {}",
                    crate::safety::clip_text(&s.name, 60),
                    crate::safety::clip_text(&s.display, 70),
                    s.state,
                    s.start
                );
            }
            Ok(Some(SysDoc { path: "system://services", title: "Windows services", text: t }))
        }),
    );
    guard(
        "startup",
        run(&|| {
            let mut t = String::from("Startup items and scheduled tasks\n");
            let (checks, _, _) = crate::security::run_blocking();
            for c in checks.iter().filter(|c| c.title.to_ascii_lowercase().contains("startup")) {
                let _ = writeln!(t, "{}: {}", c.title, crate::safety::clip_text(&c.summary, 200));
                for d in c.details.iter().take(60) {
                    let _ = writeln!(t, "  - {}", crate::safety::clip_text(&d.text, 220));
                }
            }
            if let Ok(tasks) = imp::load_tasks() {
                let _ = writeln!(t, "Scheduled tasks: {} (path | program | enabled)", tasks.len());
                for x in tasks.iter().filter(|x| !x.path.starts_with("\\Microsoft\\")).take(120) {
                    let line = format_task_index_line(&x.path, &x.action, x.enabled, x.flag);
                    if !line.is_empty() {
                        let _ = writeln!(t, "{line}");
                    }
                }
            }
            Ok(Some(SysDoc { path: "system://startup", title: "Startup items and scheduled tasks", text: t }))
        }),
    );
    (docs, notes)
}

// ---------------------------------------------------------------------------------------------
// The indexer thread
// ---------------------------------------------------------------------------------------------

struct Auto {
    cfg: KnowConfig,
    ol: OllamaCfg,
    next: Instant,
}

struct Worker {
    ctx: eframe::egui::Context,
    dir: PathBuf,
    index: Arc<RwLock<Index>>,
    progress: Arc<Mutex<Progress>>,
    rx: Receiver<Cmd>,
    pending: Option<Cmd>,
    auto: Option<Auto>,
    paused: bool,
    waiting_idle: bool,
    abort: bool,
    phase: RunState,
    last_paint: Instant,
}

/// Starts the indexer thread. It loads the stored index first, then waits for commands.
pub fn spawn(ctx: eframe::egui::Context, dir: PathBuf) -> Knowledge {
    let (tx, rx) = channel();
    let index = Arc::new(RwLock::new(Index::default()));
    let progress = Arc::new(Mutex::new(Progress::default()));
    let k = Knowledge { index: index.clone(), progress: progress.clone(), tx, dir: dir.clone() };
    let mut w = Worker {
        ctx,
        dir,
        index,
        progress,
        rx,
        pending: None,
        auto: None,
        paused: false,
        waiting_idle: false,
        abort: false,
        phase: RunState::Idle,
        last_paint: Instant::now(),
    };
    let _ = std::thread::Builder::new().name("know-indexer".into()).spawn(move || w.main());
    k
}

#[cfg(windows)]
fn lower_priority() {
    use windows::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL};
    // SAFETY: GetCurrentThread returns a pseudo-handle for this thread; the call only changes its priority.
    unsafe {
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
    }
}

#[cfg(not(windows))]
fn lower_priority() {}

impl Worker {
    fn main(&mut self) {
        lower_priority();
        let loaded = Index::load(&self.dir, DEFAULT_MODEL);
        if let Ok(mut ix) = self.index.write() {
            *ix = loaded;
        }
        self.ctx.request_repaint();
        loop {
            match self.rx.recv_timeout(Duration::from_secs(5)) {
                Ok(c) => self.handle(c),
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                    if let Some(a) = &self.auto {
                        if Instant::now() >= a.next {
                            let (cfg, ol) = (a.cfg.clone(), a.ol.clone());
                            self.run(cfg, ol, false);
                        }
                    }
                }
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return,
            }
            while let Some(c) = self.pending.take() {
                self.handle(c);
            }
        }
    }

    fn handle(&mut self, c: Cmd) {
        match c {
            Cmd::Run(cfg, ol, refresh) => self.run(cfg, ol, refresh),
            Cmd::Stop => {
                self.auto = None;
                self.set(|p| {
                    if !matches!(p.state, RunState::Done | RunState::Failed(_) | RunState::NeedModel(_)) {
                        p.state = RunState::Idle;
                    }
                });
            }
            Cmd::DeleteAll => {
                self.auto = None;
                let model = self.index.read().map(|i| i.model.clone()).unwrap_or_default();
                if let Ok(mut ix) = self.index.write() {
                    ix.clear(&model);
                }
                let _ = std::fs::remove_file(self.dir.join("index.bin"));
                self.set(|p| *p = Progress::default());
            }
            Cmd::Pause | Cmd::Resume => {}
        }
    }

    fn set(&mut self, f: impl FnOnce(&mut Progress)) {
        if let Ok(mut p) = self.progress.lock() {
            f(&mut p);
        }
        // Progress is only drawn on the Know my PC page; repainting the Dashboard for it kept the
        // idle UI redrawing several times a second while the background index ran.
        if KNOW_PAGE_VISIBLE.load(std::sync::atomic::Ordering::Relaxed) && self.last_paint.elapsed() > Duration::from_millis(200) {
            self.last_paint = Instant::now();
            self.ctx.request_repaint();
        }
    }

    fn set_state(&mut self, s: RunState) {
        self.phase = s.clone();
        self.set(|p| p.state = s);
    }

    fn save(&self) {
        if let Ok(ix) = self.index.read() {
            let _ = ix.save(&self.dir);
        }
    }

    /// Called between files. Reads commands, honours pause and "only when idle", and returns
    /// false when the run should stop.
    fn gate(&mut self, cfg: &KnowConfig) -> bool {
        loop {
            match self.rx.try_recv() {
                Ok(Cmd::Pause) => self.paused = true,
                Ok(Cmd::Resume) => self.paused = false,
                Ok(Cmd::Stop) => {
                    self.auto = None;
                    self.abort = true;
                    return false;
                }
                Ok(c @ (Cmd::Run(..) | Cmd::DeleteAll)) => {
                    self.pending = Some(c);
                    self.abort = true;
                    return false;
                }
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => {
                    self.abort = true;
                    return false;
                }
            }
            if cfg.only_idle {
                let idle = crate::idle::idle_secs().unwrap_or(0);
                if self.waiting_idle {
                    if idle >= IDLE_START_SECS {
                        self.waiting_idle = false;
                    }
                } else if idle < IDLE_BREAK_SECS {
                    self.waiting_idle = true;
                }
            } else {
                self.waiting_idle = false;
            }
            if self.paused || self.waiting_idle {
                let s = if self.paused { RunState::Paused } else { RunState::WaitingIdle };
                self.set(|p| p.state = s);
                std::thread::sleep(Duration::from_millis(300));
                continue;
            }
            let phase = self.phase.clone();
            self.set(|p| {
                if p.state != phase {
                    p.state = phase;
                }
            });
            return true;
        }
    }

    fn run(&mut self, cfg: KnowConfig, ol: OllamaCfg, refresh_system: bool) {
        self.paused = false;
        self.abort = false;
        self.auto = cfg.auto_rescan.then(|| Auto {
            cfg: cfg.clone(),
            ol: ol.clone(),
            next: Instant::now() + Duration::from_secs(u64::from(cfg.rescan_minutes) * 60),
        });
        let last = self.progress.lock().map(|p| p.last_finished).unwrap_or(None);
        self.set(|p| *p = Progress { last_finished: last, ..Progress::default() });
        self.waiting_idle = cfg.only_idle;
        self.set_state(RunState::Scanning);
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.job(&cfg, &ol, refresh_system)))
            .unwrap_or_else(|_| Err("the indexer failed unexpectedly".to_owned()));
        self.save();
        let model = cfg.model.clone();
        match r {
            Ok(()) if self.abort => self.set_state(RunState::Idle),
            Ok(()) => {
                self.set_state(RunState::Done);
                self.set(|p| p.last_finished = Some(crate::cmd::now_unix()));
            }
            Err(e) if e.contains("not found") && e.to_ascii_lowercase().contains("model") => self.set_state(RunState::NeedModel(model)),
            Err(e) => self.set_state(RunState::Failed(crate::safety::clip_text(&e, 300))),
        }
        if let Some(a) = &mut self.auto {
            a.next = Instant::now() + Duration::from_secs(u64::from(a.cfg.rescan_minutes) * 60);
        }
    }

    fn job(&mut self, cfg: &KnowConfig, ol: &OllamaCfg, refresh_system: bool) -> Result<(), String> {
        if !self.gate(cfg) {
            return Ok(());
        }
        if !crate::llm::validate_base_url(&ol.base_url)?.local {
            return Err(
                "Know my PC only uses an Ollama server on this PC for embeddings (change the Ollama address in AI providers)".to_owned()
            );
        }
        let installed = crate::llm::ollama_models(ol)?;
        let Some(model) = crate::llm::pick_installed(&cfg.model, &installed) else {
            self.set_state(RunState::NeedModel(cfg.model.clone()));
            self.abort = true;
            return Ok(());
        };
        {
            let mut ix = locked(&self.index)?;
            if ix.model != model && !ix.is_empty() {
                ix.clear(&model);
                drop(ix);
                self.set(|p| p.message = "The embedding model changed, so the index is being rebuilt.".to_owned());
            } else {
                ix.model.clone_from(&model);
            }
        }
        let mut seen = 0usize;
        let w = {
            let mut stop = |n: usize| {
                seen = n;
                self.gate(cfg)
            };
            walk(cfg, &mut stop)
        };
        if self.abort {
            return Ok(());
        }
        let skipped: Vec<(String, usize)> = {
            let mut v: Vec<(String, usize)> = w.skipped.iter().map(|(k, n)| ((*k).to_owned(), *n)).collect();
            v.sort_by_key(|x| std::cmp::Reverse(x.1));
            v
        };
        let missing = w.missing.clone();
        self.set(|p| {
            p.skipped = skipped;
            p.total = w.files.len();
            if !missing.is_empty() {
                p.message = format!("Folder not found: {}", missing.join(", "));
            }
            if w.truncated {
                p.message = "Very large folders: only the first 250,000 files were considered.".to_owned();
            }
        });
        self.set_state(RunState::Indexing);
        let embed = |t: &[String]| crate::llm::ollama_embed(ol, &model, t);
        let index = self.index.clone();
        let mut last_save = Instant::now();
        let mut out = {
            let this = &mut *self;
            let mut tick = |t: &Tick| {
                let (file, done, total) = (crate::safety::clip_text(t.file, 80), t.done, t.total);
                this.set(|p| {
                    p.current = file;
                    p.done = done;
                    p.total = total;
                });
                if last_save.elapsed() > Duration::from_secs(90) {
                    last_save = Instant::now();
                    this.save();
                }
                this.gate(cfg)
            };
            sync_files(&index, &w.files, u64::from(cfg.max_mb) * 1024 * 1024, &model, &embed, &mut tick)
        }?;
        let removed = out.removed;
        let (unchanged, added, chunks, scrubbed) = (out.unchanged, out.added + out.updated, out.chunks, out.scrubbed);
        for (k, n) in out.skipped.drain() {
            self.set(|p| match p.skipped.iter_mut().find(|s| s.0 == k) {
                Some(s) => s.1 += n,
                None => p.skipped.push((k.to_owned(), n)),
            });
        }
        self.set(|p| {
            p.unchanged = unchanged;
            p.removed = removed;
            p.chunks_added = chunks;
            p.scrubbed = scrubbed;
            p.done = p.total;
            p.current.clear();
        });
        let _ = added;
        if out.aborted || self.abort {
            return Ok(());
        }
        // System documents.
        if cfg.include_system {
            let stale = {
                let ix = self.index.read().map_err(|_| "the index is unavailable".to_owned())?;
                let sys: Vec<&DocRec> = ix.docs.iter().filter(|d| d.kind == DocKind::System).collect();
                sys.len() < SYSTEM_PATHS.len().saturating_sub(1)
                    || sys.iter().any(|d| crate::cmd::now_unix() - d.mtime > SYSTEM_REFRESH_SECS)
            };
            if refresh_system || stale {
                self.set(|p| p.current = "system facts".to_owned());
                let (docs, notes) = collect_system();
                let now = crate::cmd::now_unix();
                sync_system(&self.index, docs, &model, &embed, now)?;
                if !notes.is_empty() {
                    let m = format!("Some system facts could not be read: {}", notes.join("; "));
                    self.set(|p| p.message = crate::safety::clip_text(&m, 300));
                }
                self.set(|p| p.current.clear());
            }
        } else {
            let paths: HashSet<String> = SYSTEM_PATHS.iter().map(|s| (*s).to_owned()).collect();
            locked(&self.index)?.remove_paths(&paths);
        }
        let _ = seen;
        Ok(())
    }
}

/// Set by the UI thread: true while the Know my PC page is showing.
pub static KNOW_PAGE_VISIBLE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

#[cfg(test)]
mod tests {
    use super::*;
    use crate::knowledge::hash_embed;

    fn tmp(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("wt-ingest-{tag}-{}", crate::agents::random_u64()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn write(dir: &Path, rel: &str, text: &str) -> PathBuf {
        let p = dir.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, text).unwrap();
        p
    }

    fn cfg_for(dir: &Path) -> KnowConfig {
        KnowConfig { folders: vec![dir.to_string_lossy().into_owned()], ..KnowConfig::default() }
    }

    fn fake_embed(texts: &[String]) -> Result<Vec<Vec<f32>>, String> {
        Ok(texts.iter().map(|t| hash_embed(t)).collect())
    }

    fn sync(ix: &RwLock<Index>, dir: &Path) -> SyncOut {
        let cfg = cfg_for(dir);
        let w = walk(&cfg, &mut |_| true);
        sync_files(ix, &w.files, 5 << 20, "m", &fake_embed, &mut |_| true).unwrap()
    }

    // ---- chunker ----

    #[test]
    fn short_text_is_one_chunk_and_long_text_overlaps_without_losing_words() {
        assert_eq!(chunk_text("hello world, this is a short note"), vec!["hello world, this is a short note".to_owned()]);
        assert!(chunk_text("   \n  ").is_empty());
        let words: Vec<String> = (0..2_000).map(|i| format!("word{i}")).collect();
        let text = words.join(" ");
        let chunks = chunk_with(&text, 1_000, 150);
        assert!(chunks.len() > 5);
        assert!(chunks.iter().all(|c| c.chars().count() <= 1_000));
        // Every word appears in at least one chunk, and neighbours share text (the overlap).
        for w in &words {
            assert!(chunks.iter().any(|c| c.split(' ').any(|x| x == w)), "{w} lost");
        }
        for pair in chunks.windows(2) {
            let tail: Vec<&str> = pair[0].split(' ').rev().take(3).collect();
            assert!(tail.iter().any(|t| pair[1].split(' ').take(40).any(|h| h == *t)), "no overlap between neighbours");
        }
    }

    #[test]
    fn chunks_prefer_paragraph_boundaries() {
        let para = "Sentence one is here. Sentence two follows it. ".repeat(12);
        let text = format!("{para}\n\n{para}\n\n{para}");
        let chunks = chunk_with(&text, para.len() + 100, 50);
        assert!(chunks.len() >= 3);
        assert!(chunks[0].ends_with("it."), "{:?}", &chunks[0][chunks[0].len().saturating_sub(30)..]);
    }

    #[test]
    fn the_default_chunk_is_about_800_tokens_with_15_percent_overlap() {
        assert_eq!(CHUNK_CHARS, 3_200);
        assert_eq!(OVERLAP_CHARS * 100 / CHUNK_CHARS, 15);
        let text = "lorem ipsum dolor ".repeat(2_000);
        let c = chunk_text(&text);
        assert!(c.len() >= 11 && c.iter().all(|x| x.chars().count() <= CHUNK_CHARS));
        let many = "x ".repeat(3_000_000);
        assert!(chunk_text(&many).len() <= MAX_FILE_CHUNKS);
    }

    // ---- globs and excludes ----

    #[test]
    fn globs_match_names_paths_and_ignore_case() {
        assert!(glob_match("*.md", "Notes.MD"));
        assert!(!glob_match("*.md", "notes.mdx"));
        assert!(glob_match("id_rsa*", "id_rsa.pub"));
        assert!(glob_match("docs/**", "docs/a/b/c.txt"));
        assert!(!glob_match("docs/*", "docs/a/b.txt"), "a single star stops at a slash");
        assert!(glob_match("docs/*/b.txt", r"docs\a\b.txt"));
        assert!(glob_match("a?c", "abc") && !glob_match("a?c", "ac"));
        assert!(glob_match("**", "any/thing/at/all") && glob_match("*", ""));
        assert!(!glob_match("", "x") && glob_match("", ""));
        // No blow-up on pathological patterns.
        let t = "a".repeat(2_000);
        assert!(!glob_match(&format!("{}b", "a*".repeat(50)), &t));
    }

    #[test]
    fn credential_like_files_and_folders_are_never_candidates() {
        for n in [
            ".env",
            ".env.local",
            "prod.env",
            "server.pem",
            "my.KEY",
            "cert.pfx",
            "store.p12",
            "id_rsa",
            "id_ed25519.pub",
            "passwords.txt",
            "My Passwords.docx",
            "secrets.json",
            "client_secret_1.json",
            "credentials",
            "credentials.xml",
            ".netrc",
            ".npmrc",
            "terraform.tfstate",
            "Login Data",
            "Cookies",
            "logins.json",
            "key4.db",
            "vault.kdbx",
            "work.ovpn",
            "wallet.dat",
            "ntuser.dat",
            "notes.sqlite",
        ] {
            assert!(file_never(n), "{n} must never be read");
        }
        for ok in ["notes.md", "budget.csv", "report.docx", "main.rs", "readme.txt", "environment.md"] {
            assert!(!file_never(ok), "{ok}");
        }
        for d in [
            ".ssh",
            ".SSH",
            ".gnupg",
            ".aws",
            "AppData",
            "node_modules",
            ".git",
            "target",
            "build",
            "dist",
            "User Data",
            ".cache",
            "__pycache__",
        ] {
            assert!(dir_never(d, ""), "{d}");
        }
        assert!(dir_never("Credentials", "Microsoft") && dir_never("Protect", "microsoft") && dir_never("Vault", "Microsoft"));
        assert!(!dir_never("Vault", "Notes"), "an Obsidian vault is fine");
        assert!(!dir_never("Documents", ""));
    }

    // Uses Unix-style temp paths; the Windows path rules are covered by the tests above and the manual checklist.
    #[cfg(not(windows))]
    #[test]
    fn walk_applies_defaults_types_size_include_and_exclude_rules() {
        let d = tmp("walk");
        write(&d, "a.md", "alpha note about budgets and plans");
        write(&d, "sub/b.txt", "bravo note about trips");
        write(&d, "sub/deep/c.rs", "fn main() { println!(\"charlie\"); }");
        write(&d, ".env", "API_KEY=abc");
        write(&d, "keys/server.pem", "-----BEGIN PRIVATE KEY-----");
        write(&d, "node_modules/x/index.js", "module.exports = 1");
        write(&d, ".git/config", "[core]");
        write(&d, ".ssh/id_rsa", "secret");
        write(&d, "AppData/Roaming/thing.txt", "x");
        write(&d, "pic.png", "not text");
        write(&d, "big.txt", &"y".repeat(2 * 1024 * 1024 + 10));
        let names = |w: &Walk| {
            let mut v: Vec<String> =
                w.files.iter().map(|c| c.path.strip_prefix(d.to_str().unwrap()).unwrap().trim_start_matches('/').to_owned()).collect();
            v.sort();
            v
        };
        let mut cfg = cfg_for(&d);
        let w = walk(&cfg, &mut |_| true);
        assert_eq!(names(&w), ["a.md", "big.txt", "sub/b.txt", "sub/deep/c.rs"]);
        assert!(
            w.skipped.get(R_SECRET).copied().unwrap_or(0) >= 2
                && w.skipped.get(R_DIR).copied().unwrap_or(0) >= 4
                && w.skipped.contains_key(R_TYPE)
        );
        cfg.max_mb = 1;
        cfg.include = vec!["*.md".into(), "sub/**".into()];
        cfg.exclude = vec!["deep".into()];
        let w = walk(&cfg, &mut |_| true);
        assert_eq!(names(&w), ["a.md", "sub/b.txt"]);
        assert!(w.skipped.get(R_PATTERN).copied().unwrap_or(0) >= 1);
        // The user cannot switch the fixed list off: asking for pem and env files changes nothing.
        let mut cfg = cfg_for(&d);
        cfg.extensions = vec!["pem".into(), "env".into(), "md".into()];
        cfg.include = vec!["**".into()];
        let w = walk(&cfg, &mut |_| true);
        assert_eq!(names(&w), ["a.md"]);
        // Stopping works.
        assert!(walk(&cfg_for(&d), &mut |_| false).files.is_empty());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[cfg(unix)]
    #[test]
    fn links_are_not_followed_out_of_the_folder() {
        let d = tmp("link");
        let outside = tmp("outside");
        write(&outside, "private.txt", "outside the chosen folder");
        write(&d, "in.txt", "inside the chosen folder");
        std::os::unix::fs::symlink(&outside, d.join("escape")).unwrap();
        std::os::unix::fs::symlink(outside.join("private.txt"), d.join("file-link.txt")).unwrap();
        let w = walk(&cfg_for(&d), &mut |_| true);
        assert_eq!(w.files.len(), 1);
        let _ = std::fs::remove_dir_all(&d);
        let _ = std::fs::remove_dir_all(&outside);
    }

    // Uses Unix-style temp paths; the Windows path rules are covered by the tests above and the manual checklist.
    #[cfg(not(windows))]
    #[test]
    fn folder_and_settings_validation() {
        let d = tmp("cfg");
        let good = d.to_string_lossy().into_owned();
        assert_eq!(valid_folder(&format!("{good}/")).unwrap(), good);
        for bad in ["", "/", "relative/dir", "/tmp/../etc", "/definitely/not/here", "C:", "\\\\server\\share"] {
            assert!(valid_folder(bad).is_err(), "{bad}");
        }
        let ssh = d.join(".ssh");
        std::fs::create_dir_all(&ssh).unwrap();
        assert!(valid_folder(&ssh.to_string_lossy()).unwrap_err().contains("never indexed"));
        let mut c = cfg_for(&d);
        c.extensions = vec![".MD".into(), " txt ".into(), "md".into()];
        c.max_mb = 999;
        c.rescan_minutes = 0;
        let v = c.validated().unwrap();
        assert_eq!((v.extensions.clone(), v.max_mb, v.rescan_minutes), (vec!["md".to_owned(), "txt".to_owned()], 50, 5));
        for mutate in [
            (|c: &mut KnowConfig| c.extensions = vec!["a b".into()]) as fn(&mut KnowConfig),
            |c| c.extensions.clear(),
            |c| c.model = "--evil".into(),
            |c| c.exclude = vec!["x\u{0}y".into()],
            |c| c.exclude = vec!["x".repeat(500)],
        ] {
            let mut c = cfg_for(&d);
            mutate(&mut c);
            assert!(c.validated().is_err());
        }
        let mut many = cfg_for(&d);
        many.folders = (0..20).map(|i| format!("/tmp/f{i}")).collect();
        assert!(many.validated().is_err());
        assert!(KnowConfig::default().folders.is_empty(), "no folder is chosen by default");
        let _ = std::fs::remove_dir_all(&d);
    }

    // ---- extractors ----

    #[test]
    fn text_html_and_utf16_are_read_and_binary_is_not() {
        let Extracted::Text { text, .. } = extract_bytes("# Title\r\n\r\n\r\n\r\nSome body text that is long enough.\r\n".as_bytes(), "md")
        else {
            panic!()
        };
        assert_eq!(text, "# Title\n\nSome body text that is long enough.\n");
        let html = "<html><head><style>p{color:red}</style><script>var x='<b>no</b>';</script></head><body><h1>Hello &amp; welcome</h1><p>First paragraph.</p><!-- hidden --><p>Second&nbsp;one</p></body></html>";
        let Extracted::Text { text, .. } = extract_bytes(html.as_bytes(), "html") else { panic!() };
        assert!(text.contains("Hello & welcome") && text.contains("First paragraph.") && text.contains("Second one"), "{text}");
        assert!(!text.contains("color:red") && !text.contains("var x") && !text.contains("hidden") && !text.contains('<'));
        let mut u16: Vec<u8> = vec![0xFF, 0xFE];
        for c in "Wide text file with enough characters".encode_utf16() {
            u16.extend_from_slice(&c.to_le_bytes());
        }
        assert!(matches!(extract_bytes(&u16, "txt"), Extracted::Text { .. }));
        assert!(matches!(extract_bytes(b"PK\x03\x04\x00\x00binary\x00\x00data", "txt"), Extracted::Skip(R_BINARY)));
        assert!(matches!(extract_bytes(b"  \n ", "txt"), Extracted::Skip(R_EMPTY)));
        assert!(matches!(extract_file(Path::new("/nonexistent/x.pdf"), "pdf", 100), Extracted::Skip(R_PDF)));
    }

    #[test]
    fn long_unbroken_data_is_dropped() {
        let line = format!("before {} after", "A".repeat(500));
        let Extracted::Text { text, .. } = extract_bytes(line.as_bytes(), "txt") else { panic!() };
        assert_eq!(text.trim(), "before <long data removed> after");
    }

    fn zip_stored(name: &str, data: &[u8]) -> Vec<u8> {
        zip_with(name, 0, data, data.len())
    }

    fn zip_with(name: &str, method: u16, data: &[u8], usize_: usize) -> Vec<u8> {
        let mut z = Vec::new();
        z.extend_from_slice(&[0x50, 0x4b, 0x03, 0x04, 20, 0, 0, 0]);
        z.extend_from_slice(&method.to_le_bytes());
        z.extend_from_slice(&[0; 8]);
        z.extend_from_slice(&(data.len() as u32).to_le_bytes());
        z.extend_from_slice(&(usize_ as u32).to_le_bytes());
        z.extend_from_slice(&(name.len() as u16).to_le_bytes());
        z.extend_from_slice(&[0, 0]);
        z.extend_from_slice(name.as_bytes());
        z.extend_from_slice(data);
        let cd = z.len();
        z.extend_from_slice(&[0x50, 0x4b, 0x01, 0x02, 20, 0, 20, 0, 0, 0]);
        z.extend_from_slice(&method.to_le_bytes());
        z.extend_from_slice(&[0; 8]);
        z.extend_from_slice(&(data.len() as u32).to_le_bytes());
        z.extend_from_slice(&(usize_ as u32).to_le_bytes());
        z.extend_from_slice(&(name.len() as u16).to_le_bytes());
        z.extend_from_slice(&[0; 12]);
        z.extend_from_slice(&0u32.to_le_bytes());
        z.extend_from_slice(name.as_bytes());
        let cd_len = z.len() - cd;
        z.extend_from_slice(&[0x50, 0x4b, 0x05, 0x06, 0, 0, 0, 0, 1, 0, 1, 0]);
        z.extend_from_slice(&(cd_len as u32).to_le_bytes());
        z.extend_from_slice(&(cd as u32).to_le_bytes());
        z.extend_from_slice(&[0, 0]);
        z
    }

    const DOC_XML: &str = r#"<?xml version="1.0"?><w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:r><w:t>Quarterly report</w:t></w:r></w:p><w:p><w:r><w:t>Revenue grew</w:t></w:r><w:r><w:tab/><w:t xml:space="preserve"> by 12 percent.</w:t></w:r></w:p></w:body></w:document>"#;

    #[test]
    fn docx_text_is_read_from_stored_and_deflated_entries() {
        let stored = zip_stored("word/document.xml", DOC_XML.as_bytes());
        let t = docx_text(&stored).unwrap();
        assert_eq!(t, "Quarterly report\nRevenue grew\t by 12 percent.");
        let deflated = miniz_oxide::deflate::compress_to_vec(DOC_XML.as_bytes(), 6);
        let z = zip_with("word/document.xml", 8, &deflated, DOC_XML.len());
        assert_eq!(docx_text(&z).unwrap(), t);
        assert!(matches!(extract_bytes(&z, "docx"), Extracted::Text { .. }));
        assert!(docx_text(&zip_stored("other.xml", b"<a/>")).is_err());
        assert!(docx_text(b"not a zip").is_err());
        assert!(matches!(extract_bytes(b"not a zip", "docx"), Extracted::Skip(R_BINARY)));
    }

    #[test]
    fn a_zip_bomb_is_refused_before_it_is_unpacked() {
        let big = vec![0u8; 8 * 1024 * 1024];
        let deflated = miniz_oxide::deflate::compress_to_vec(&big, 9);
        assert!(deflated.len() < 20_000);
        // Honest size: refused by the limit.
        let z = zip_with("word/document.xml", 8, &deflated, big.len());
        assert!(zip_read(&z, "word/document.xml", 1024 * 1024).is_err());
        // A lie about the size: the unpacker still stops at the limit.
        let z = zip_with("word/document.xml", 8, &deflated, 10);
        assert!(zip_read(&z, "word/document.xml", 1024 * 1024).is_err());
        assert_eq!(zip_read(&z, "word/document.xml", 16 * 1024 * 1024).unwrap().len(), big.len());
    }

    // ---- secrets ----

    #[test]
    fn secrets_are_blanked_and_key_files_are_skipped() {
        let src = "host = db.example.com\npassword = hunter2hunter2\nDB_PASSWORD=\"s3cr3t value\"\n{\"api_key\": \"abcd1234abcd1234\", \"name\": \"keep\"}\nAuthorization: Bearer abc.def.ghi\ntoken: ghp_abcdefghijklmnopqrstuvwxyz0123456789\nnothing to see, password reset docs\nAWS key AKIAIOSFODNN7EXAMPLE here\nsecret_key=abc\n";
        let (out, n) = scrub_secrets(src);
        for leak in [
            "hunter2hunter2",
            "s3cr3t value",
            "abcd1234abcd1234",
            "abc.def.ghi",
            "ghp_abcdefghijklmnopqrstuvwxyz0123456789",
            "AKIAIOSFODNN7EXAMPLE",
        ] {
            assert!(!out.contains(leak), "{leak} leaked: {out}");
        }
        assert!(
            out.contains("host = db.example.com") && out.contains("\"name\": \"keep\"") && out.contains("password reset docs"),
            "{out}"
        );
        assert!(n >= 6, "{n}");
        let (again, n2) = scrub_secrets(&out);
        assert_eq!((again.as_str(), n2), (out.as_str(), 0), "scrubbing is stable");
        let jwt = "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.dozjgNryP4J3jVmNHl0w5N_XgL0n3I9PlFUP0THsR8U";
        assert!(!scrub_secrets(&format!("session {jwt} end")).0.contains("eyJ"));
        let key = "-----BEGIN OPENSSH PRIVATE KEY-----\nb3BlbnNzaC1rZXktdjEAAAAA\n-----END OPENSSH PRIVATE KEY-----\n";
        assert!(matches!(extract_bytes(key.as_bytes(), "txt"), Extracted::Skip(R_KEY)));
        // A file that mentions a key in prose is fine.
        assert!(matches!(extract_bytes(b"Remember to rotate the private key every year, as per policy.", "txt"), Extracted::Text { .. }));
    }

    // ---- incremental indexing ----

    #[test]
    fn incremental_reindex_only_touches_what_changed() {
        let d = tmp("incr");
        write(&d, "a.md", "alpha notes about the quarterly budget and forecasts");
        write(&d, "b.md", "bravo notes about the trip to lisbon in may");
        write(&d, "c.txt", "charlie notes about the garden and tomatoes");
        let ix = RwLock::new(Index::empty("m"));
        let first = sync(&ix, &d);
        assert_eq!((first.added, first.unchanged, first.removed), (3, 0, 0));
        assert_eq!(ix.read().unwrap().stats().files, 3);
        // Nothing changed: nothing is read or embedded.
        let calls = std::sync::atomic::AtomicUsize::new(0);
        let counting = |t: &[String]| {
            calls.fetch_add(t.len(), std::sync::atomic::Ordering::SeqCst);
            fake_embed(t)
        };
        let cfg = cfg_for(&d);
        let w = walk(&cfg, &mut |_| true);
        let again = sync_files(&ix, &w.files, 5 << 20, "m", &counting, &mut |_| true).unwrap();
        assert_eq!((again.added, again.updated, again.unchanged, again.removed), (0, 0, 3, 0));
        assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 0);
        // One file edited (new size), one deleted, one added.
        write(&d, "a.md", "alpha notes about the quarterly budget and forecasts, now with a longer revised text on pensions");
        std::fs::remove_file(d.join("b.txt")).ok();
        std::fs::remove_file(d.join("b.md")).unwrap();
        write(&d, "d.md", "delta notes about the new laptop purchase");
        let w = walk(&cfg, &mut |_| true);
        let r = sync_files(&ix, &w.files, 5 << 20, "m", &counting, &mut |_| true).unwrap();
        assert_eq!((r.added, r.updated, r.unchanged, r.removed), (1, 1, 1, 1));
        assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 2, "only the edited and the new file were embedded");
        let g = ix.read().unwrap();
        let names: Vec<&str> = g.docs.iter().map(|d| d.title.as_str()).collect();
        assert!(names.contains(&"a.md") && names.contains(&"c.txt") && names.contains(&"d.md") && !names.contains(&"b.md"), "{names:?}");
        let hits = g.search_vec(&hash_embed("pensions revised"), 3, 0.1);
        assert!(hits[0].text.contains("pensions"), "the new text is searchable");
        assert!(g.search_vec(&hash_embed("lisbon trip may"), 3, 0.5).is_empty(), "the deleted file is gone");
        drop(g);
        // Touching a file without changing its text updates the record but does not embed again.
        let before = calls.load(std::sync::atomic::Ordering::SeqCst);
        let text = std::fs::read_to_string(d.join("c.txt")).unwrap();
        std::fs::write(d.join("c.txt"), format!("{text}   ")).unwrap();
        let w = walk(&cfg, &mut |_| true);
        let r = sync_files(&ix, &w.files, 5 << 20, "m", &counting, &mut |_| true).unwrap();
        assert_eq!(r.added + r.updated, 0);
        assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), before);
        // A file that becomes a key file leaves the index.
        write(&d, "d.md", "-----BEGIN RSA PRIVATE KEY-----\nabc\n-----END RSA PRIVATE KEY-----\nplus more text here");
        let r = sync(&ix, &d);
        assert_eq!(r.skipped.get(R_KEY).copied(), Some(1));
        assert!(ix.read().unwrap().doc(d.join("d.md").to_str().unwrap()).is_none());
        // Stopping from the tick callback.
        write(&d, "e.md", "echo notes about something else entirely");
        let w = walk(&cfg, &mut |_| true);
        let r = sync_files(&ix, &w.files, 5 << 20, "m", &fake_embed, &mut |_| false).unwrap();
        assert!(r.aborted);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn embedding_errors_stop_the_run_but_keep_earlier_files() {
        let d = tmp("fail");
        for i in 0..70 {
            write(&d, &format!("n{i}.md"), &format!("note number {i} is long enough to be kept as a passage"));
        }
        let ix = RwLock::new(Index::empty("m"));
        let n = std::sync::atomic::AtomicUsize::new(0);
        let flaky = |t: &[String]| {
            if n.fetch_add(1, std::sync::atomic::Ordering::SeqCst) >= 1 {
                Err("model not found".to_owned())
            } else {
                fake_embed(t)
            }
        };
        let w = walk(&cfg_for(&d), &mut |_| true);
        let r = sync_files(&ix, &w.files, 5 << 20, "m", &flaky, &mut |_| true);
        assert!(r.unwrap_err().contains("not found"));
        let files = ix.read().unwrap().stats().files;
        assert!((1..70).contains(&files), "the first request's files were kept, the rest were not: {files}");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn small_files_share_embedding_requests() {
        let d = tmp("batch");
        for i in 0..40 {
            write(&d, &format!("n{i}.md"), &format!("note number {i} is long enough to be kept as a passage"));
        }
        let calls = std::sync::atomic::AtomicUsize::new(0);
        let counting = |t: &[String]| {
            assert!(t.len() <= EMBED_REQUEST_MAX);
            calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            fake_embed(t)
        };
        let ix = RwLock::new(Index::empty("m"));
        let w = walk(&cfg_for(&d), &mut |_| true);
        let r = sync_files(&ix, &w.files, 5 << 20, "m", &counting, &mut |_| true).unwrap();
        assert_eq!((r.added, r.chunks), (40, 40));
        assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 2, "40 passages: one request of 32 and one of 8, not 40 requests");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn many_replaced_files_are_removed_in_groups_and_nothing_is_lost_or_doubled() {
        let d = tmp("many");
        for i in 0..150 {
            write(&d, &format!("n{i}.md"), &format!("note number {i} about subject{i} is long enough to be kept"));
        }
        let ix = RwLock::new(Index::empty("m"));
        assert_eq!(sync(&ix, &d).added, 150);
        for i in 0..150 {
            write(&d, &format!("n{i}.md"), &format!("note number {i} was rewritten and now talks about topic{i} at more length"));
        }
        std::fs::remove_file(d.join("n7.md")).unwrap();
        let r = sync(&ix, &d);
        assert_eq!((r.updated, r.removed, r.added), (149, 1, 0));
        let g = ix.read().unwrap();
        assert_eq!((g.stats().files, g.stats().chunks), (149, 149));
        let mut paths: Vec<&str> = g.docs.iter().map(|x| x.path.as_str()).collect();
        paths.sort_unstable();
        paths.dedup();
        assert_eq!(paths.len(), 149, "no document twice");
        let hits = g.search_vec(&hash_embed("topic42 rewritten"), 1, 0.1);
        assert!(hits[0].path.ends_with("n42.md") && hits[0].text.contains("rewritten"));
        assert!(g.search_vec(&hash_embed("subject42"), 3, 0.3).iter().all(|h| !h.text.contains("subject42")), "old text is gone");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[cfg(unix)]
    #[test]
    fn a_file_or_folder_swapped_for_a_link_after_the_walk_is_not_read() {
        let d = tmp("swap");
        let outside = tmp("swap-outside");
        write(&outside, "private.txt", "text that lives outside the chosen folder and must not be indexed");
        write(&outside, "sub/other.md", "another text outside the chosen folder that must not be indexed either");
        write(&d, "a.txt", "this file will be replaced by a link before it is read");
        write(&d, "sub/b.md", "this folder will be replaced by a link before its file is read");
        write(&d, "ok.md", "an ordinary file that stays an ordinary file");
        let w = walk(&cfg_for(&d), &mut |_| true);
        assert_eq!(w.files.len(), 3);
        std::fs::remove_file(d.join("a.txt")).unwrap();
        std::os::unix::fs::symlink(outside.join("private.txt"), d.join("a.txt")).unwrap();
        std::fs::remove_dir_all(d.join("sub")).unwrap();
        std::os::unix::fs::symlink(outside.join("sub"), d.join("sub")).unwrap();
        std::fs::write(outside.join("sub/b.md"), "this text is outside the chosen folder too and must not be indexed").unwrap();
        let ix = RwLock::new(Index::empty("m"));
        let r = sync_files(&ix, &w.files, 5 << 20, "m", &fake_embed, &mut |_| true).unwrap();
        assert_eq!(r.added, 1, "{r:?}");
        let g = ix.read().unwrap();
        assert!(g.chunks.iter().all(|c| !c.text.contains("outside")), "nothing from outside the folder was read");
        assert_eq!(r.skipped.get(R_LINK).copied().unwrap_or(0) + r.skipped.get(R_MOVED).copied().unwrap_or(0), 2, "{:?}", r.skipped);
        let _ = std::fs::remove_dir_all(&d);
        let _ = std::fs::remove_dir_all(&outside);
    }

    #[cfg(unix)]
    #[test]
    fn a_file_that_became_a_credential_file_by_renaming_a_folder_is_not_read() {
        let d = tmp("swap2");
        write(&d, "docs/a.md", "an ordinary note that is long enough to be indexed here");
        let w = walk(&cfg_for(&d), &mut |_| true);
        assert_eq!(w.files.len(), 1);
        // The folder is renamed to .ssh after the walk: the path in the list now goes through it.
        let ssh = d.join(".ssh");
        std::fs::rename(d.join("docs"), &ssh).unwrap();
        let moved = Cand { path: ssh.join("a.md").to_string_lossy().into_owned(), ..w.files[0].clone() };
        let root = std::fs::canonicalize(&d).unwrap();
        assert!(matches!(extract_checked(&moved, Some(&root), 5 << 20), Extracted::Skip(R_DIR)));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[cfg(unix)]
    #[test]
    fn names_that_are_not_valid_unicode_are_left_out_not_guessed() {
        use std::os::unix::ffi::OsStrExt;
        let d = tmp("badname");
        write(&d, "good.md", "an ordinary note that is long enough to be indexed here");
        std::fs::write(d.join(std::ffi::OsStr::from_bytes(b"bad\xff\xfe.md")), "text in a file whose name is not valid unicode at all")
            .unwrap();
        std::fs::write(
            d.join(std::ffi::OsStr::from_bytes(b"bad\xfe\xff.md")),
            "a second one that a lossy conversion would merge with the first",
        )
        .unwrap();
        let w = walk(&cfg_for(&d), &mut |_| true);
        assert_eq!(w.files.len(), 1);
        assert_eq!(w.skipped.get(R_PATH).copied(), Some(2));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[cfg(unix)]
    #[test]
    fn a_chosen_folder_that_is_itself_a_link_is_refused() {
        let d = tmp("rootlink");
        let real = tmp("rootreal");
        let link = d.join("l");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        assert!(valid_folder(&link.to_string_lossy()).unwrap_err().contains("link"));
        let cfg = KnowConfig { folders: vec![link.to_string_lossy().into_owned()], ..KnowConfig::default() };
        let w = walk(&cfg, &mut |_| true);
        assert!(w.files.is_empty() && w.missing.len() == 1);
        let _ = std::fs::remove_dir_all(&d);
        let _ = std::fs::remove_dir_all(&real);
    }

    // Uses Unix-style temp paths; the Windows path rules are covered by the tests above and the manual checklist.
    #[cfg(not(windows))]
    #[test]
    fn settings_keep_a_folder_that_is_missing_right_now() {
        let c = KnowConfig { folders: vec!["/mnt/usb-drive-that-is-unplugged/notes".into()], ..KnowConfig::default() };
        assert!(c.validated().is_err(), "a new setting must name a real folder");
        assert_eq!(
            c.validated_with(false).unwrap().folders,
            vec!["/mnt/usb-drive-that-is-unplugged/notes".to_owned()],
            "an old setting is not thrown away"
        );
    }

    #[test]
    fn hostile_lines_are_scrubbed_in_linear_time() {
        let t = std::time::Instant::now();
        let line = "token ".repeat(60_000);
        let (_, n) = scrub_secrets(&line);
        assert_eq!(n, 0);
        let (_, n) = scrub_secrets(&format!("{}:", line));
        assert_eq!(n, 0, "a colon makes the keyword search run, still in linear time");
        let many = "password=abcd ".repeat(30_000);
        let (out, n) = scrub_secrets(&many);
        assert_eq!(n, 30_000);
        assert!(!out.contains("abcd"));
        let mixed = "api_key secret token passwd = ".repeat(20_000);
        scrub_secrets(&mixed);
        assert!(t.elapsed() < std::time::Duration::from_secs(5), "took {:?}", t.elapsed());
    }

    #[test]
    fn more_secret_shapes_are_blanked() {
        for (line, secret) in [
            ("clone https://deploy:Sup3rSecret@git.example.com/org/repo.git", "Sup3rSecret"),
            ("curl -H 'Authorization: Bearer abcdefghijklmnop1234' https://x", "abcdefghijklmnop1234"),
            ("then send Bearer abcdefghijklmnopqrstuv in the header", "abcdefghijklmnopqrstuv"),
            ("mysql --user root --password hunter2hunter2 --host db", "hunter2hunter2"),
            ("DefaultEndpointsProtocol=https;AccountName=a;AccountKey=AbCdEfGh1234567890==;EndpointSuffix=core", "AbCdEfGh1234567890"),
            ("Endpoint=sb://x/;SharedAccessKey=Zm9vYmFyYmF6cXV4;Entity=q", "Zm9vYmFyYmF6cXV4"),
            ("gpg passphrase: correct-horse-battery", "correct-horse-battery"),
        ] {
            let (out, n) = scrub_secrets(line);
            assert!(n >= 1 && !out.contains(secret), "{line} -> {out}");
        }
        let (out, n) = scrub_secrets("see https://example.com/docs and the bearer of bad news, --password-file x");
        assert_eq!(n, 0, "{out}");
    }

    #[test]
    fn history_and_key_files_are_never_read() {
        for n in ["ConsoleHost_history.txt", ".bash_history", ".python_history", "a.rdg", "servers.vault"] {
            assert!(file_never(n), "{n}");
        }
    }

    #[test]
    fn a_docx_whose_xml_has_millions_of_nodes_is_refused() {
        let mut xml = String::from("<w:document xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\"><w:body>");
        xml.push_str(&"<w:p/>".repeat(2_000_000));
        xml.push_str("</w:body></w:document>");
        let z = zip_stored("word/document.xml", xml.as_bytes());
        assert!(docx_text(&z).unwrap_err().contains("too complex"));
        // A stored entry bigger than the limit is refused before it is copied.
        assert!(zip_read(&zip_stored("word/document.xml", &[b'a'; 100]), "word/document.xml", 50).unwrap_err().contains("too large"));
    }

    #[test]
    fn system_documents_are_stored_and_only_re_embedded_when_they_change() {
        let ix = RwLock::new(Index::empty("m"));
        let docs = |t: &str| vec![SysDoc { path: "system://hardware", title: "Hardware", text: format!("Graphics cards (GPU): {t}") }];
        assert_eq!(sync_system(&ix, docs("NVIDIA RTX 4070 Laptop GPU"), "m", &fake_embed, 100).unwrap(), 1);
        assert_eq!(sync_system(&ix, docs("NVIDIA RTX 4070 Laptop GPU"), "m", &fake_embed, 200).unwrap(), 0);
        let g = ix.read().unwrap();
        assert_eq!(g.doc("system://hardware").unwrap().mtime, 200);
        let hits = g.search_vec(&hash_embed("which GPU graphics card"), 2, 0.1);
        assert_eq!((hits[0].kind, hits[0].path.as_str()), (DocKind::System, "system://hardware"));
        drop(g);
        assert_eq!(sync_system(&ix, docs("AMD Radeon"), "m", &fake_embed, 300).unwrap(), 1);
        assert_eq!(ix.read().unwrap().stats().system, 1);
    }

    #[test]
    fn the_collector_produces_the_five_system_documents_in_the_preview() {
        let (docs, notes) = collect_system();
        assert!(notes.is_empty(), "{notes:?}");
        let paths: Vec<&str> = docs.iter().map(|d| d.path).collect();
        assert_eq!(paths, SYSTEM_PATHS);
        let hw = docs.iter().find(|d| d.path == "system://hardware").unwrap();
        assert!(hw.text.contains("Graphics cards (GPU)") && !hw.text.to_lowercase().contains("serial"), "{}", hw.text);
    }

    #[test]
    fn know_pc_task_index_line_strips_unquoted_arguments_and_markers() {
        use crate::autoruns::SanitizedProgram;
        let action = SanitizedProgram::from_command(r"cmd /c echo ARG_MARKER C:\Temp\helper.exe");
        let line = format_task_index_line(r"\Test\Helper", &action, true, Some("Runs from a Temp folder"));
        // Linux preview cannot resolve bare `cmd` / Windows paths → unresolved placeholder.
        assert!(line.contains(crate::autoruns::UNRESOLVED_PROGRAM) || line.to_ascii_lowercase().contains("cmd"), "{line}");
        assert!(!line.contains("ARG_MARKER"), "{line}");
        assert!(!line.to_ascii_lowercase().contains("helper.exe"), "{line}");

        let quoted = SanitizedProgram::from_command(r#""C:\Program Files\App\app.exe" --secret=UNIQUE_ARG_MARKER_42"#);
        let line = format_task_index_line(r"\Test\App", &quoted, false, None);
        assert!(line.contains(crate::autoruns::UNRESOLVED_PROGRAM) || line.contains(r"C:\Program Files\App\app.exe"), "{line}");
        assert!(!line.contains("UNIQUE_ARG_MARKER_42"), "{line}");
        assert!(!line.contains("--secret"), "{line}");
    }
}
