//! Know my PC: a local retrieval index (RAG) over the owner's files and system facts.
//!
//! # What this module is
//! The *retrieval* half of "retrieval-augmented generation". Files and system facts are cut into
//! chunks (`know_ingest`), each chunk is turned into a vector by a local Ollama embedding model,
//! and a question is answered by finding the chunks whose vectors point the same way as the
//! question's vector (cosine similarity, brute force). The chunks go to a chat model as fenced,
//! untrusted data; the model cites them as `[1]`, `[2]`. Facts live in the index, not in any model:
//! a changed file is re-indexed in seconds, and nothing has to be retrained.
//!
//! # Interface for apps built on this
//! ```ignore
//! let know = knowledge::Knowledge::open(ctx);            // loads the index in the background
//! let hits = know.search(&settings.ollama, "where is my tax return?", 6)?;
//! for h in &hits { println!("[{}] {} ({:.2})", h.n, h.path, h.score); }
//! let data_block = knowledge::passages_text(&hits);      // numbered text, ready to fence
//! ```
//! * `search` embeds the query on this PC and never contacts anything else.
//! * `Hit.text` and everything else about a hit is **untrusted** (it comes from files). Put it in a
//!   fenced data block (`agents::build_chat_prompt_with_history` with a `Tool::MyFiles` output
//!   does), never in the instructions.
//! * `Hit.path` may be opened with `App::open_source`, which only opens indexed paths and only
//!   known-safe file types.
//! * Everything is read-only for the caller. The index is changed only by the indexer thread.
//!
//! # Storage
//! One file, `%LocalAppData%\Windows Toolbox\index\index.bin`: a magic number, a JSON header with
//! the documents and chunk texts, then raw little-endian `f32` vectors (unit length). Written to a
//! temporary file and renamed, so a crash never leaves a half file. A file that does not parse is
//! set aside and the index starts empty.

#![forbid(unsafe_code)]
use std::collections::HashSet;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex, RwLock};

use serde::{Deserialize, Serialize};

use crate::llm::OllamaCfg;

pub const DEFAULT_MODEL: &str = "nomic-embed-text";
/// Hard limits, so a huge folder cannot exhaust memory or disk.
pub const MAX_CHUNKS: usize = 100_000;
pub const MAX_DOCS: usize = 60_000;
const MAGIC: &[u8; 8] = b"WTKNOW01";
const MAX_HEADER_BYTES: u64 = 600 * 1024 * 1024;
const MAX_DIM: usize = 4_096;
/// At most this many passages from one document in an answer.
const PER_DOC: usize = 2;
/// Indexes with at least this many passages are scanned by several threads.
const PARALLEL_FROM: usize = 20_000;

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "snake_case")]
pub enum DocKind {
    File,
    /// A synthetic document about this PC (`system://hardware`, ...).
    System,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct DocRec {
    /// Full path for files, `system://name` for system documents.
    pub path: String,
    pub kind: DocKind,
    pub title: String,
    /// Unix seconds (files); when it was written (system documents).
    pub mtime: i64,
    pub size: u64,
    /// Hash of the extracted text, so an unchanged file is never embedded again.
    pub hash: u64,
    pub chunks: u32,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Chunk {
    /// Index into `Index::docs`.
    pub doc: u32,
    /// Position within the document, from 0.
    pub n: u32,
    pub text: String,
}

#[derive(Deserialize)]
struct Header {
    model: String,
    dim: usize,
    docs: Vec<DocRec>,
    chunks: Vec<Chunk>,
}

/// The same header, borrowed, so saving does not copy every passage first.
#[derive(Serialize)]
struct HeaderRef<'a> {
    model: &'a str,
    dim: usize,
    docs: &'a [DocRec],
    chunks: &'a [Chunk],
}

/// Largest index file that is read at all (the header limit plus the most vectors allowed).
const MAX_FILE_BYTES: u64 = MAX_HEADER_BYTES + (MAX_CHUNKS * MAX_DIM * 4) as u64 + 16;
/// Stored vectors must have length 1 (within this much); anything else is a damaged or forged file.
const UNIT_TOLERANCE: f32 = 0.02;

/// The index in memory. Vectors are stored flat (`chunks.len() * dim` values, each chunk's vector
/// scaled to length 1), so similarity is a dot product.
#[derive(Default, Debug)]
pub struct Index {
    pub model: String,
    pub dim: usize,
    pub docs: Vec<DocRec>,
    pub chunks: Vec<Chunk>,
    vectors: Vec<f32>,
    /// False until the stored index has been read (the first moments after start-up).
    pub loaded: bool,
    /// Set by every change; `save` writes nothing when the index is as stored.
    dirty: AtomicBool,
}

/// Counts for the page.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Stats {
    pub files: usize,
    pub system: usize,
    pub chunks: usize,
}

/// One retrieved passage. All text fields come from files and are untrusted.
#[derive(Clone, Debug, PartialEq)]
pub struct Hit {
    /// Citation number, from 1.
    pub n: usize,
    pub path: String,
    pub title: String,
    pub kind: DocKind,
    pub score: f32,
    pub text: String,
    pub mtime: i64,
}

/// Scales `v` to length 1. False for an all-zero or non-finite vector.
pub fn normalize(v: &mut [f32]) -> bool {
    let norm: f32 = v.iter().map(|x| x * x).sum::<f32>().sqrt();
    if !norm.is_finite() || norm < 1e-12 {
        return false;
    }
    for x in v.iter_mut() {
        *x /= norm;
    }
    true
}

/// Dot product with eight independent running sums. A plain `iter().sum()` is one long chain of
/// dependent additions that the compiler may not reorder; eight chains let it use SIMD.
pub fn dot(a: &[f32], b: &[f32]) -> f32 {
    let n = a.len().min(b.len());
    let (a, b) = (&a[..n], &b[..n]);
    let ((ca, ra), (cb, rb)) = (a.as_chunks::<8>(), b.as_chunks::<8>());
    let mut acc = [0.0f32; 8];
    for (x, y) in ca.iter().zip(cb) {
        for i in 0..8 {
            acc[i] += x[i] * y[i];
        }
    }
    let mut s: f32 = acc.iter().sum();
    for (x, y) in ra.iter().zip(rb) {
        s += x * y;
    }
    s
}

/// 64-bit FNV-1a: stable across runs and builds (unlike `DefaultHasher`).
pub fn hash64(s: &str) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in s.bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

/// A crude word-hashing "embedding" (2,048 numbers) for the Linux preview and tests: common words
/// dropped, plural and verb endings trimmed. It matches shared words, not meaning. Never used on
/// Windows.
pub fn hash_embed(text: &str) -> Vec<f32> {
    const STOP: &[&str] = &[
        "the", "and", "does", "what", "when", "with", "that", "this", "from", "have", "will", "your", "about", "which", "where", "are",
        "for", "was", "how", "can", "you", "has", "not", "all",
    ];
    let mut v = vec![0.0f32; 2048];
    for w in text.split(|c: char| !c.is_alphanumeric()).filter(|w| w.len() > 2) {
        let w = w.to_lowercase();
        if STOP.contains(&w.as_str()) {
            continue;
        }
        let stem = w
            .strip_suffix("ing")
            .or_else(|| w.strip_suffix("es"))
            .or_else(|| w.strip_suffix('s'))
            .or_else(|| w.strip_suffix("ed"))
            .filter(|x| x.len() > 2)
            .unwrap_or(&w);
        v[(hash64(stem) % 2048) as usize] += 1.0;
    }
    v
}

/// Best `k` of one block of unit vectors (`first` is the passage number of its first vector).
fn scan_block(vectors: &[f32], dim: usize, first: usize, q: &[f32], k: usize, min: f32) -> Vec<(usize, f32)> {
    let mut best: Vec<(usize, f32)> = Vec::with_capacity(k + 1);
    for (i, v) in vectors.chunks_exact(dim).enumerate() {
        let s = dot(q, v);
        if s < min || !s.is_finite() {
            continue;
        }
        if best.len() < k || s > best[best.len() - 1].1 {
            let at = best.partition_point(|b| b.1 >= s);
            best.insert(at, (first + i, s));
            best.truncate(k);
        }
    }
    best
}

impl Index {
    pub fn empty(model: &str) -> Index {
        Index { model: model.to_owned(), loaded: true, dirty: AtomicBool::new(true), ..Index::default() }
    }

    /// Records that the index differs from the stored file.
    pub fn mark_dirty(&self) {
        self.dirty.store(true, Ordering::Relaxed);
    }

    /// Updates the file time and size of a document whose text did not change.
    pub fn touch(&mut self, doc: usize, mtime: i64, size: u64) {
        if let Some(d) = self.docs.get_mut(doc) {
            d.mtime = mtime;
            d.size = size;
            self.mark_dirty();
        }
    }

    pub fn stats(&self) -> Stats {
        Stats {
            files: self.docs.iter().filter(|d| d.kind == DocKind::File).count(),
            system: self.docs.iter().filter(|d| d.kind == DocKind::System).count(),
            chunks: self.chunks.len(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.chunks.is_empty()
    }

    /// Adds one document with its chunks (text and vector). Vectors are normalised here.
    pub fn add_doc(&mut self, mut rec: DocRec, items: Vec<(String, Vec<f32>)>) -> Result<(), String> {
        if items.is_empty() {
            return Err("a document needs at least one chunk".to_owned());
        }
        if self.docs.len() >= MAX_DOCS || self.chunks.len() + items.len() > MAX_CHUNKS {
            return Err(format!("the index is full ({MAX_CHUNKS} passages): choose fewer folders or a smaller size limit"));
        }
        let dim = items[0].1.len();
        if dim == 0 || dim > MAX_DIM || (self.dim != 0 && self.dim != dim) || items.iter().any(|(_, v)| v.len() != dim) {
            return Err("the embedding size does not match the index".to_owned());
        }
        let mut staged = Vec::with_capacity(items.len() * dim);
        for (_, v) in &items {
            let mut v = v.clone();
            if !normalize(&mut v) {
                return Err("an embedding was empty".to_owned());
            }
            staged.extend_from_slice(&v);
        }
        self.dim = dim;
        let doc = self.docs.len() as u32;
        rec.chunks = items.len() as u32;
        self.docs.push(rec);
        for (n, (text, _)) in items.into_iter().enumerate() {
            self.chunks.push(Chunk { doc, n: n as u32, text });
        }
        self.vectors.extend_from_slice(&staged);
        self.mark_dirty();
        Ok(())
    }

    /// Removes every document whose path is in `paths`. Returns how many were removed.
    pub fn remove_paths(&mut self, paths: &HashSet<String>) -> usize {
        let gone: HashSet<u32> = self.docs.iter().enumerate().filter(|(_, d)| paths.contains(&d.path)).map(|(i, _)| i as u32).collect();
        let n = gone.len();
        self.remove_docs(&gone);
        n
    }

    /// Removes the documents at these positions (and their passages) in one pass over the vectors.
    /// Returns, for every old position, the new one (`u32::MAX` for a removed document), so callers
    /// holding positions can follow. Removing many documents together costs one pass, not one each.
    pub fn remove_docs(&mut self, gone: &HashSet<u32>) -> Vec<u32> {
        let mut remap: Vec<u32> = (0..self.docs.len() as u32).collect();
        if gone.is_empty() {
            return remap;
        }
        let mut next = 0u32;
        let mut docs = Vec::with_capacity(self.docs.len().saturating_sub(gone.len()));
        for (i, d) in std::mem::take(&mut self.docs).into_iter().enumerate() {
            if gone.contains(&(i as u32)) {
                remap[i] = u32::MAX;
            } else {
                remap[i] = next;
                next += 1;
                docs.push(d);
            }
        }
        self.docs = docs;
        let dim = self.dim;
        let mut chunks = Vec::with_capacity(self.chunks.len());
        // Compact in place: kept passages are moved down, so no second copy of the vectors is made.
        let mut write = 0usize;
        for (i, mut c) in std::mem::take(&mut self.chunks).into_iter().enumerate() {
            let new = remap.get(c.doc as usize).copied().unwrap_or(u32::MAX);
            if new != u32::MAX {
                c.doc = new;
                chunks.push(c);
                if write != i {
                    self.vectors.copy_within(i * dim..(i + 1) * dim, write * dim);
                }
                write += 1;
            }
        }
        self.vectors.truncate(write * dim);
        self.chunks = chunks;
        self.mark_dirty();
        remap
    }

    pub fn clear(&mut self, model: &str) {
        *self = Index::empty(model);
    }

    pub fn doc(&self, path: &str) -> Option<&DocRec> {
        self.docs.iter().find(|d| d.path == path)
    }

    /// The `k` chunks most similar to `q` (a unit vector), best first, with score >= `min`.
    /// Large indexes are scanned by several threads, each over its own block of passages (the scan
    /// is limited by memory bandwidth, and one thread cannot use all of it).
    pub fn top_k(&self, q: &[f32], k: usize, min: f32) -> Vec<(usize, f32)> {
        if q.len() != self.dim || self.dim == 0 || k == 0 {
            return Vec::new();
        }
        let n = self.vectors.len() / self.dim;
        let threads = if n >= PARALLEL_FROM { std::thread::available_parallelism().map_or(1, |t| t.get()).min(4) } else { 1 };
        if threads <= 1 {
            return scan_block(&self.vectors, self.dim, 0, q, k, min);
        }
        let per = n.div_ceil(threads);
        let parts: Vec<Vec<(usize, f32)>> = std::thread::scope(|scope| {
            let handles: Vec<_> = (0..threads)
                .map(|t| {
                    let (lo, hi) = (t * per, ((t + 1) * per).min(n));
                    scope.spawn(move || scan_block(&self.vectors[lo * self.dim..hi * self.dim], self.dim, lo, q, k, min))
                })
                .collect();
            handles.into_iter().map(|h| h.join().unwrap_or_default()).collect()
        });
        let mut all: Vec<(usize, f32)> = parts.into_iter().flatten().collect();
        all.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
        all.truncate(k);
        all
    }

    /// Retrieval with a per-document cap, numbered from 1.
    pub fn search_vec(&self, q: &[f32], k: usize, min: f32) -> Vec<Hit> {
        let mut qv = q.to_vec();
        if !normalize(&mut qv) {
            return Vec::new();
        }
        let mut per: std::collections::HashMap<u32, usize> = std::collections::HashMap::new();
        let mut hits = Vec::new();
        for (i, s) in self.top_k(&qv, k.saturating_mul(4).max(k), min) {
            let c = &self.chunks[i];
            let used = per.entry(c.doc).or_insert(0);
            if *used >= PER_DOC {
                continue;
            }
            *used += 1;
            let d = &self.docs[c.doc as usize];
            hits.push(Hit {
                n: hits.len() + 1,
                path: d.path.clone(),
                title: d.title.clone(),
                kind: d.kind,
                score: s,
                text: c.text.clone(),
                mtime: d.mtime,
            });
            if hits.len() >= k {
                break;
            }
        }
        hits
    }

    // ---- storage ----------------------------------------------------------------------------

    /// Writes the file format: magic, header length, JSON header, then the vectors.
    pub fn write_to(&self, w: &mut dyn Write) -> Result<(), String> {
        let header = HeaderRef { model: &self.model, dim: self.dim, docs: &self.docs, chunks: &self.chunks };
        let json = serde_json::to_vec(&header).map_err(|e| e.to_string())?;
        let io = |e: std::io::Error| format!("could not write the index: {e}");
        w.write_all(MAGIC).map_err(io)?;
        w.write_all(&(json.len() as u64).to_le_bytes()).map_err(io)?;
        w.write_all(&json).map_err(io)?;
        drop(json);
        let mut buf: Vec<u8> = Vec::with_capacity(1 << 16);
        for block in self.vectors.chunks(1 << 14) {
            buf.clear();
            for f in block {
                buf.extend_from_slice(&f.to_le_bytes());
            }
            w.write_all(&buf).map_err(io)?;
        }
        Ok(())
    }

    #[cfg(test)]
    pub fn to_bytes(&self) -> Result<Vec<u8>, String> {
        let mut out = Vec::with_capacity(16 + self.vectors.len() * 4 + (1 << 20));
        self.write_to(&mut out)?;
        Ok(out)
    }

    /// Reads an index from `r` (a file of `len` bytes), checking every size and number before
    /// trusting it. Reads the header, then the vectors in blocks, so the file is never held in
    /// memory a second time.
    pub fn read_from(r: &mut dyn Read, len: u64) -> Result<Index, String> {
        let damaged = || "the index header is damaged".to_owned();
        if !(16..=MAX_FILE_BYTES).contains(&len) {
            return Err("not an index file".to_owned());
        }
        let mut head = [0u8; 16];
        r.read_exact(&mut head).map_err(|_| "not an index file".to_owned())?;
        if &head[..8] != MAGIC {
            return Err("not an index file".to_owned());
        }
        let jl = u64::from_le_bytes(head[8..16].try_into().map_err(|_| "short file")?);
        if jl > MAX_HEADER_BYTES || 16 + jl > len {
            return Err(damaged());
        }
        let mut json = vec![0u8; jl as usize];
        r.read_exact(&mut json).map_err(|_| damaged())?;
        let h: Header = serde_json::from_slice(&json).map_err(|_| damaged())?;
        drop(json);
        if h.dim > MAX_DIM || h.chunks.len() > MAX_CHUNKS || h.docs.len() > MAX_DOCS {
            return Err("the index is larger than allowed".to_owned());
        }
        let n = h.chunks.len().checked_mul(h.dim).ok_or("size overflow")?;
        if (len - 16 - jl) != (n as u64).checked_mul(4).ok_or("size overflow")? {
            return Err("the index vectors do not match its chunks".to_owned());
        }
        if h.chunks.iter().any(|c| c.doc as usize >= h.docs.len()) {
            return Err("a chunk points at a missing document".to_owned());
        }
        let mut vectors: Vec<f32> = Vec::with_capacity(n);
        let mut buf = vec![0u8; 1 << 16];
        let mut left = n * 4;
        while left > 0 {
            let take = left.min(buf.len());
            r.read_exact(&mut buf[..take]).map_err(|_| "the index vectors are cut short".to_owned())?;
            vectors.extend(buf[..take].as_chunks::<4>().0.iter().map(|c| f32::from_le_bytes(*c)));
            left -= take;
        }
        if h.dim > 0 {
            for v in vectors.chunks_exact(h.dim) {
                let sq: f32 = v.iter().map(|x| x * x).sum();
                if !sq.is_finite() || (sq - 1.0).abs() > UNIT_TOLERANCE {
                    return Err("the index contains invalid numbers".to_owned());
                }
            }
        }
        Ok(Index { model: h.model, dim: h.dim, docs: h.docs, chunks: h.chunks, vectors, loaded: true, dirty: AtomicBool::new(false) })
    }

    #[cfg(test)]
    pub fn from_bytes(b: &[u8]) -> Result<Index, String> {
        let mut r = b;
        Index::read_from(&mut r, b.len() as u64)
    }

    /// Writes `index.bin` (through a temporary file that is flushed to disk first, then renamed, so
    /// a crash leaves the old file or the new one, never half of each). Does nothing when nothing
    /// changed since the last save or load.
    pub fn save(&self, dir: &Path) -> Result<(), String> {
        if !self.dirty.swap(false, Ordering::Relaxed) && dir.join("index.bin").is_file() {
            return Ok(());
        }
        let r = self.save_now(dir);
        if r.is_err() {
            self.mark_dirty();
        }
        r
    }

    fn save_now(&self, dir: &Path) -> Result<(), String> {
        std::fs::create_dir_all(dir).map_err(|e| format!("could not create {}: {e}", dir.display()))?;
        let tmp = dir.join("index.bin.tmp");
        let f = std::fs::File::create(&tmp).map_err(|e| format!("could not write the index: {e}"))?;
        let mut w = std::io::BufWriter::with_capacity(1 << 20, f);
        self.write_to(&mut w)?;
        let f = w.into_inner().map_err(|e| format!("could not write the index: {e}"))?;
        f.sync_all().map_err(|e| format!("could not write the index: {e}"))?;
        drop(f);
        std::fs::rename(&tmp, dir.join("index.bin")).map_err(|e| format!("could not save the index: {e}"))
    }

    /// A cheap health check of an index file without loading the vectors: magic number, header
    /// and the size the header promises. Returns the number of chunks. Used by self-healing.
    pub fn quick_check(path: &Path) -> Result<usize, String> {
        let f = std::fs::File::open(path).map_err(|e| format!("cannot be opened: {e}"))?;
        let len = f.metadata().map_err(|e| e.to_string())?.len();
        let mut r = std::io::BufReader::new(f);
        let damaged = || "the index header is damaged".to_owned();
        if !(16..=MAX_FILE_BYTES).contains(&len) {
            return Err("not an index file".to_owned());
        }
        let mut head = [0u8; 16];
        r.read_exact(&mut head).map_err(|_| "not an index file".to_owned())?;
        if &head[..8] != MAGIC {
            return Err("not an index file".to_owned());
        }
        let jl = u64::from_le_bytes(head[8..16].try_into().map_err(|_| "short file")?);
        if jl > MAX_HEADER_BYTES || 16 + jl > len {
            return Err(damaged());
        }
        let mut json = vec![0u8; jl as usize];
        r.read_exact(&mut json).map_err(|_| damaged())?;
        let h: Header = serde_json::from_slice(&json).map_err(|_| damaged())?;
        if h.dim > MAX_DIM || h.chunks.len() > MAX_CHUNKS || h.docs.len() > MAX_DOCS {
            return Err("the index is larger than allowed".to_owned());
        }
        let n = h.chunks.len().checked_mul(h.dim).ok_or("size overflow")?;
        if (len - 16 - jl) != (n as u64).checked_mul(4).ok_or("size overflow")? {
            return Err("the index vectors do not match its chunks".to_owned());
        }
        Ok(h.chunks.len())
    }

    /// Loads `index.bin`; a missing file is an empty index, a damaged one is set aside.
    /// Legacy `system://startup` chunks (which may hold task arguments) are dropped before search.
    pub fn load(dir: &Path, model: &str) -> Index {
        let path = dir.join("index.bin");
        let Ok(f) = std::fs::File::open(&path) else { return Index::empty(model) };
        let Ok(len) = f.metadata().map(|m| m.len()) else { return Index::empty(model) };
        match Index::read_from(&mut std::io::BufReader::with_capacity(1 << 20, f), len) {
            Ok(mut i) => {
                let _ = i.scrub_legacy_privacy();
                i
            }
            Err(_) => {
                let _ = std::fs::rename(&path, dir.join("index.damaged"));
                Index::empty(model)
            }
        }
    }

    /// Removes system docs that may contain pre-upgrade scheduled-task arguments.
    /// Returns true when anything was removed. Search must not see those passages.
    pub fn scrub_legacy_privacy(&mut self) -> bool {
        use std::collections::HashSet;
        let mut paths = HashSet::new();
        paths.insert("system://startup".to_owned());
        let n = self.remove_paths(&paths);
        if n > 0 {
            self.mark_dirty();
            true
        } else {
            false
        }
    }
}

/// Numbered passages for a prompt: `[1] <title> | <path> | modified <date>` then the text.
/// Untrusted text: the caller must fence it.
pub fn passages_text(hits: &[Hit]) -> String {
    let mut s = String::new();
    for h in hits {
        let when = if h.kind == DocKind::File && h.mtime > 0 {
            format!(" | modified {}", &crate::cmd::local_stamp(h.mtime)[..10])
        } else {
            String::new()
        };
        s.push_str(&format!(
            "[{}] {} | {}{when}\n{}\n\n",
            h.n,
            crate::safety::clip_text(&h.title, 80),
            crate::safety::clip_text(&h.path, 200),
            crate::agents::clip_text_keep_lines(&h.text, 2_200)
        ));
    }
    s
}

/// Citation numbers (`[1]`, `[2][3]`, `[1, 2]`) used in an answer.
pub fn cited_numbers(answer: &str) -> Vec<usize> {
    let mut out = Vec::new();
    let b = answer.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'[' {
            let mut j = i + 1;
            let mut cur = String::new();
            while j < b.len() && j < i + 16 && (b[j].is_ascii_digit() || b[j] == b',' || b[j] == b' ') {
                if b[j].is_ascii_digit() {
                    cur.push(b[j] as char);
                } else if let Ok(n) = cur.parse::<usize>() {
                    out.push(n);
                    cur.clear();
                } else {
                    cur.clear();
                }
                j += 1;
            }
            if j < b.len() && b[j] == b']' {
                if let Ok(n) = cur.parse::<usize>() {
                    out.push(n);
                }
            }
            i = j;
        }
        i += 1;
    }
    out.retain(|n| *n >= 1);
    out.sort_unstable();
    out.dedup();
    out
}

// -------------------------------------------------------------------------------------------------
// The shared handle
// -------------------------------------------------------------------------------------------------

/// What the indexer is doing.
#[derive(Clone, Debug, PartialEq)]
pub enum RunState {
    Idle,
    /// Waiting until the PC has been idle for a while.
    WaitingIdle,
    Scanning,
    Indexing,
    Paused,
    Done,
    /// The embedding model is not installed (its name).
    NeedModel(String),
    Failed(String),
}

#[derive(Clone, Debug)]
pub struct Progress {
    pub state: RunState,
    pub current: String,
    pub total: usize,
    pub done: usize,
    pub unchanged: usize,
    pub removed: usize,
    pub chunks_added: usize,
    pub scrubbed: usize,
    /// Why files were left out, with counts.
    pub skipped: Vec<(String, usize)>,
    pub message: String,
    pub last_finished: Option<i64>,
}

impl Default for Progress {
    fn default() -> Self {
        Progress {
            state: RunState::Idle,
            current: String::new(),
            total: 0,
            done: 0,
            unchanged: 0,
            removed: 0,
            chunks_added: 0,
            scrubbed: 0,
            skipped: Vec::new(),
            message: String::new(),
            last_finished: None,
        }
    }
}

pub enum Cmd {
    /// Scan and index now. The flag also refreshes the system documents (hardware, software, ...).
    Run(crate::know_ingest::KnowConfig, OllamaCfg, bool),
    Pause,
    Resume,
    Stop,
    DeleteAll,
}

/// The handle the app, the page and the chat share. Cheap to clone.
#[derive(Clone)]
pub struct Knowledge {
    pub index: Arc<RwLock<Index>>,
    pub progress: Arc<Mutex<Progress>>,
    pub tx: Sender<Cmd>,
    pub dir: PathBuf,
}

impl Knowledge {
    /// Starts the indexer thread (which loads the stored index first) and returns the handle.
    pub fn open(ctx: &eframe::egui::Context) -> Knowledge {
        crate::know_ingest::spawn(ctx.clone(), index_dir())
    }

    pub fn stats(&self) -> Stats {
        self.index.read().map(|i| i.stats()).unwrap_or_default()
    }

    pub fn loaded(&self) -> bool {
        self.index.read().map(|i| i.loaded).unwrap_or(false)
    }

    /// Replaces the in-memory index with what is on disk now (after self-healing put a backup back).
    pub fn reload(&self) {
        let model = self.index.read().map(|i| i.model.clone()).unwrap_or_default();
        let loaded = Index::load(&self.dir, &model);
        if let Ok(mut ix) = self.index.write() {
            *ix = loaded;
        }
    }

    pub fn has_index(&self) -> bool {
        self.index.read().map(|i| !i.is_empty()).unwrap_or(false)
    }

    pub fn progress(&self) -> Progress {
        self.progress.lock().map(|p| p.clone()).unwrap_or_default()
    }

    pub fn send(&self, c: Cmd) {
        let _ = self.tx.send(c);
    }

    /// True when `path` is a document in the index (the only paths the app will open).
    pub fn is_indexed(&self, path: &str) -> bool {
        self.index.read().map(|i| i.doc(path).is_some()).unwrap_or(false)
    }

    /// The `k` best passages for `query`. Embeds the query with the index's own model on this PC.
    /// Blocking (a local HTTP call): worker threads only.
    pub fn search(&self, ollama: &OllamaCfg, query: &str, k: usize) -> Result<Vec<Hit>, String> {
        let (model, empty) = {
            let i = self.index.read().map_err(|_| "the index is busy".to_owned())?;
            if !i.loaded {
                return Err("the index is still loading; try again in a moment".to_owned());
            }
            (i.model.clone(), i.is_empty())
        };
        if empty {
            return Ok(Vec::new());
        }
        let q = format!("{}{}", query_prefix(&model), crate::safety::clip_text(query, 1_000));
        let mut v = crate::llm::ollama_embed(ollama, &model, &[q])?;
        let qv = v.pop().ok_or("no embedding came back")?;
        let i = self.index.read().map_err(|_| "the index is busy".to_owned())?;
        if qv.len() != i.dim {
            return Err("the embedding model changed since the index was built; rebuild the index".to_owned());
        }
        let min = if crate::llm::demo_mode() { 0.05 } else { min_score(&model) };
        Ok(i.search_vec(&qv, k, min))
    }
}

/// Weakest cosine score worth showing. nomic-embed-text scores related text well above 0.4; other
/// embedding models spread their scores differently, so for them only the ranking is used.
pub fn min_score(model: &str) -> f32 {
    if model.to_ascii_lowercase().starts_with("nomic") {
        0.30
    } else {
        0.0
    }
}

/// nomic-embed-text is trained with task prefixes.
pub fn query_prefix(model: &str) -> &'static str {
    if model.to_ascii_lowercase().starts_with("nomic") {
        "search_query: "
    } else {
        ""
    }
}

pub fn document_prefix(model: &str) -> &'static str {
    if model.to_ascii_lowercase().starts_with("nomic") {
        "search_document: "
    } else {
        ""
    }
}

/// `%LocalAppData%\Windows Toolbox\index` (the Linux preview uses the config folder).
pub fn index_dir() -> PathBuf {
    #[cfg(windows)]
    {
        use windows::Win32::UI::Shell::FOLDERID_LocalAppData;
        if let Some(s) = crate::cmd::known_folder(&FOLDERID_LocalAppData) {
            return PathBuf::from(s).join("Windows Toolbox").join("index");
        }
    }
    crate::cmd::app_config_dir().join("index")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rec(path: &str) -> DocRec {
        DocRec {
            path: path.to_owned(),
            kind: DocKind::File,
            title: path.rsplit(['\\', '/']).next().unwrap_or(path).to_owned(),
            mtime: 1_700_000_000,
            size: 10,
            hash: 1,
            chunks: 0,
        }
    }

    fn doc(ix: &mut Index, path: &str, texts: &[&str]) {
        let items = texts.iter().map(|t| (t.to_string(), hash_embed(t))).collect();
        ix.add_doc(rec(path), items).unwrap();
    }

    #[test]
    fn cosine_top_k_ranks_by_meaning_overlap_and_caps_per_document() {
        let mut ix = Index::empty("m");
        doc(
            &mut ix,
            r"C:\n\budget.md",
            &["quarterly budget forecast marketing spend", "budget approval meeting notes quarterly", "budget budget budget quarterly"],
        );
        doc(&mut ix, r"C:\n\garden.md", &["tomato plants need sun and water"]);
        doc(&mut ix, r"C:\n\trip.md", &["flight to Lisbon in May hotel booking"]);
        let hits = ix.search_vec(&hash_embed("what is the quarterly budget"), 5, 0.1);
        assert!(!hits.is_empty());
        assert!(hits[0].path.ends_with("budget.md"), "{hits:?}");
        assert!(hits.iter().filter(|h| h.path.ends_with("budget.md")).count() <= PER_DOC, "per-document cap");
        assert!(hits.windows(2).all(|w| w[0].score >= w[1].score));
        assert_eq!(hits.iter().map(|h| h.n).collect::<Vec<_>>(), (1..=hits.len()).collect::<Vec<_>>());
        assert!(ix.search_vec(&hash_embed("zebra xylophone"), 5, 0.3).is_empty(), "nothing relevant: nothing returned");
    }

    #[test]
    fn top_k_is_exact_against_a_full_sort() {
        let mut ix = Index::empty("m");
        for i in 0..40 {
            doc(&mut ix, &format!(r"C:\d\f{i}.txt"), &[&format!("alpha beta gamma {i} {}", "delta ".repeat(i % 5))]);
        }
        let mut q = hash_embed("alpha delta delta");
        normalize(&mut q);
        let fast = ix.top_k(&q, 7, -1.0);
        let mut all: Vec<(usize, f32)> = ix.vectors.chunks_exact(ix.dim).enumerate().map(|(i, v)| (i, dot(&q, v))).collect();
        all.sort_by(|a, b| b.1.total_cmp(&a.1));
        let want: Vec<f32> = all.iter().take(7).map(|x| x.1).collect();
        let got: Vec<f32> = fast.iter().map(|x| x.1).collect();
        assert_eq!(got, want);
    }

    #[test]
    fn removing_and_replacing_documents_keeps_vectors_aligned() {
        let mut ix = Index::empty("m");
        doc(&mut ix, "a", &["red apples", "green apples"]);
        doc(&mut ix, "b", &["blue boats"]);
        doc(&mut ix, "c", &["yellow cars", "yellow bikes"]);
        let removed = ix.remove_paths(&HashSet::from(["a".to_owned()]));
        assert_eq!(removed, 1);
        assert_eq!(ix.stats().chunks, 3);
        let hits = ix.search_vec(&hash_embed("yellow bikes"), 3, 0.1);
        assert_eq!(hits[0].path, "c");
        assert_eq!(hits[0].text, "yellow bikes");
        assert_eq!(ix.docs.iter().map(|d| d.path.as_str()).collect::<Vec<_>>(), ["b", "c"]);
        assert!(ix.chunks.iter().all(|c| (c.doc as usize) < ix.docs.len()));
    }

    #[test]
    fn the_file_round_trips_and_bad_files_are_refused() {
        let mut ix = Index::empty("nomic-embed-text:latest");
        doc(&mut ix, "a", &["one two three"]);
        let b = ix.to_bytes().unwrap();
        let back = Index::from_bytes(&b).unwrap();
        assert_eq!((back.model.as_str(), back.dim, back.stats().chunks), ("nomic-embed-text:latest", ix.dim, 1));
        assert_eq!(back.search_vec(&hash_embed("one two"), 1, 0.1).len(), 1);
        assert!(Index::from_bytes(&b[..b.len() - 3]).is_err(), "truncated vectors");
        assert!(Index::from_bytes(b"nope").is_err());
        let mut bad = b.clone();
        bad[8..16].copy_from_slice(&u64::MAX.to_le_bytes());
        assert!(Index::from_bytes(&bad).is_err(), "huge header length");
    }

    #[test]
    fn a_damaged_index_is_set_aside_and_replaced_by_an_empty_one() {
        let dir = std::env::temp_dir().join(format!("wt-know-{}", crate::agents::random_u64()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("index.bin"), b"garbage").unwrap();
        let ix = Index::load(&dir, "m");
        assert!(ix.is_empty() && ix.loaded);
        assert!(dir.join("index.damaged").exists());
        let mut ix = Index::empty("m");
        doc(&mut ix, "a", &["hello world there"]);
        ix.save(&dir).unwrap();
        assert_eq!(Index::load(&dir, "m").stats().chunks, 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn add_doc_refuses_wrong_sizes_and_empty_vectors() {
        let mut ix = Index::empty("m");
        assert!(ix.add_doc(rec("a"), vec![("x".into(), vec![0.0; 8])]).is_err(), "zero vector");
        assert!(ix.add_doc(rec("a"), vec![("x".into(), vec![f32::NAN; 8])]).is_err());
        assert!(ix.add_doc(rec("a"), vec![("x".into(), vec![1.0; 8])]).is_ok());
        assert!(ix.add_doc(rec("b"), vec![("x".into(), vec![1.0; 9])]).is_err(), "dimension change");
    }

    #[test]
    fn passages_are_numbered_and_citations_are_read_back() {
        let hits = vec![
            Hit {
                n: 1,
                path: r"C:\n\a.md".into(),
                title: "a.md".into(),
                kind: DocKind::File,
                score: 0.8,
                text: "alpha".into(),
                mtime: 1_700_000_000,
            },
            Hit {
                n: 2,
                path: "system://hardware".into(),
                title: "Hardware".into(),
                kind: DocKind::System,
                score: 0.5,
                text: "gpu".into(),
                mtime: 0,
            },
        ];
        let t = passages_text(&hits);
        assert!(t.starts_with("[1] a.md | C:\\n\\a.md | modified 2023-11-1"), "{t}");
        assert!(t.contains("[2] Hardware | system://hardware\ngpu"));
        assert_eq!(cited_numbers("See [1] and [3][2], also [4, 5]. Not [x] or [1a] or a[0]."), vec![1, 2, 3, 4, 5]);
        assert!(cited_numbers("no cites [] [ ] [").is_empty());
    }

    #[test]
    fn removing_many_documents_in_one_pass_matches_removing_them_one_by_one() {
        let build = || {
            let mut ix = Index::empty("m");
            for i in 0..30 {
                let t: Vec<String> = (0..1 + i % 3).map(|j| format!("doc{i} part{j} word{}", i * 7 + j)).collect();
                let items = t.iter().map(|x| (x.clone(), hash_embed(x))).collect();
                ix.add_doc(rec(&format!("p{i}")), items).unwrap();
            }
            ix
        };
        let gone: HashSet<u32> = [0u32, 3, 4, 17, 29].into_iter().collect();
        let mut a = build();
        let remap = a.remove_docs(&gone);
        let mut b = build();
        for g in &gone {
            b.remove_paths(&HashSet::from([format!("p{g}")]));
        }
        assert_eq!(a.docs, b.docs);
        assert_eq!(a.chunks, b.chunks);
        assert_eq!(a.vectors, b.vectors);
        assert_eq!(remap[1], 0);
        assert_eq!(remap[3], u32::MAX);
        assert_eq!(remap[5], 2);
    }

    #[test]
    fn dot_agrees_with_the_plain_sum_for_every_length() {
        for n in 0..70 {
            let a: Vec<f32> = (0..n).map(|i| (i as f32 * 0.37).sin()).collect();
            let b: Vec<f32> = (0..n).map(|i| (i as f32 * 0.11).cos()).collect();
            let plain: f32 = a.iter().zip(&b).map(|(x, y)| x * y).sum();
            assert!((dot(&a, &b) - plain).abs() < 1e-4, "len {n}");
        }
    }

    #[test]
    fn saving_writes_only_when_something_changed() {
        let dir = std::env::temp_dir().join(format!("wt-know-save-{}", crate::agents::random_u64()));
        let mut ix = Index::empty("m");
        doc(&mut ix, "a", &["hello world there"]);
        ix.save(&dir).unwrap();
        let t0 = std::fs::metadata(dir.join("index.bin")).unwrap().modified().unwrap();
        std::fs::write(dir.join("marker"), "x").unwrap();
        std::fs::remove_file(dir.join("index.bin")).unwrap();
        std::fs::copy(dir.join("marker"), dir.join("index.bin")).unwrap();
        ix.save(&dir).unwrap();
        assert_eq!(std::fs::read(dir.join("index.bin")).unwrap(), b"x", "unchanged index: the file is left alone");
        doc(&mut ix, "b", &["another one here"]);
        ix.save(&dir).unwrap();
        assert_eq!(Index::load(&dir, "m").stats().chunks, 2);
        assert!(!dir.join("index.bin.tmp").exists());
        let loaded = Index::load(&dir, "m");
        loaded.save(&dir).unwrap();
        let _ = (t0, std::fs::remove_dir_all(&dir));
    }

    #[test]
    fn loaded_index_drops_legacy_startup_chunks_with_argument_markers() {
        let dir = std::env::temp_dir().join(format!("procwell-ix-scrub-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut ix = Index::empty("m");
        let marker = "UNIQUE_LEGACY_ARG_MARKER_r3_05";
        let rec = DocRec {
            path: "system://startup".into(),
            kind: DocKind::System,
            title: "Startup items and scheduled tasks".into(),
            mtime: 1,
            size: 10,
            hash: 1,
            chunks: 0,
        };
        let text = format!("task | cmd /c echo {marker} C:\\Temp\\helper.exe | enabled");
        let items = vec![(text.clone(), hash_embed(&text))];
        ix.add_doc(rec, items).unwrap();
        assert!(ix.chunks.iter().any(|c| c.text.contains(marker)));
        ix.save(&dir).unwrap();

        let loaded = Index::load(&dir, "m");
        assert!(!loaded.chunks.iter().any(|c| c.text.contains(marker)), "legacy args must be gone before search");
        assert!(!loaded.docs.iter().any(|d| d.path == "system://startup"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_forged_index_is_refused_before_it_can_skew_results() {
        let mut ix = Index::empty("m");
        doc(&mut ix, "a", &["one two three"]);
        let good = ix.to_bytes().unwrap();
        assert!(Index::from_bytes(&good).is_ok());
        // A vector that is not unit length (it would outrank every honest passage).
        let mut loud = good.clone();
        let n = loud.len();
        loud[n - 4..].copy_from_slice(&50.0f32.to_le_bytes());
        assert!(Index::from_bytes(&loud).unwrap_err().contains("invalid numbers"));
        let mut nan = good.clone();
        nan[n - 4..].copy_from_slice(&f32::NAN.to_le_bytes());
        assert!(Index::from_bytes(&nan).is_err());
        // Claimed sizes larger than the data: refused without allocating what is claimed.
        let mut huge = good.clone();
        huge[8..16].copy_from_slice(&(MAX_HEADER_BYTES - 1).to_le_bytes());
        assert!(Index::from_bytes(&huge).is_err());
        assert!(Index::read_from(&mut &good[..], MAX_FILE_BYTES + 1).is_err(), "a file past the size limit is not read");
    }

    #[test]
    fn the_parallel_scan_returns_exactly_what_one_thread_would() {
        let dim = 8;
        let n = PARALLEL_FROM + 1_234;
        let mut ix = Index::empty("m");
        let mut x = 0x2545_f491_4f6c_dd1du64;
        let mut rnd = move || {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            (x % 2000) as f32 / 1000.0 - 1.0
        };
        let per = 50;
        for d in 0..n / per {
            let items = (0..per).map(|j| (format!("t{d}-{j}"), (0..dim).map(|_| rnd()).collect())).collect();
            ix.add_doc(rec(&format!("p{d}")), items).unwrap();
        }
        let mut q: Vec<f32> = (0..dim).map(|_| rnd()).collect();
        normalize(&mut q);
        let serial = scan_block(&ix.vectors, dim, 0, &q, 25, 0.2);
        assert_eq!(ix.top_k(&q, 25, 0.2), serial);
        assert!(ix.vectors.len() / dim >= PARALLEL_FROM);
    }
}
