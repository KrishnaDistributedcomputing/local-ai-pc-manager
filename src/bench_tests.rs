//! Measurements, not tests: `cargo test --release bench_ -- --ignored --nocapture --test-threads=1`.
//! Linux numbers only (this is the preview build); they show where time goes and whether a change
//! helped, not what a Windows PC will do. Embedding is simulated (the real cost is Ollama's).

#![forbid(unsafe_code)]
use crate::know_ingest::{self as ing, KnowConfig};
use crate::knowledge::{DocKind, DocRec, Index};
use std::path::PathBuf;
use std::sync::RwLock;
use std::time::Instant;

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn f(&mut self) -> f32 {
        (self.next() % 2000) as f32 / 1000.0 - 1.0
    }
}

fn rec(i: usize) -> DocRec {
    DocRec {
        path: format!("/data/doc{i}.txt"),
        kind: DocKind::File,
        title: format!("doc{i}.txt"),
        mtime: 1,
        size: 1,
        hash: i as u64,
        chunks: 0,
    }
}

fn text(rng: &mut Rng, chars: usize) -> String {
    const W: &[&str] = &[
        "server", "invoice", "meeting", "budget", "kernel", "project", "report", "design", "network", "backup", "update", "client",
        "schedule", "memory", "driver", "policy", "review", "release", "security", "monitor",
    ];
    let mut s = String::with_capacity(chars + 16);
    while s.len() < chars {
        s.push_str(W[(rng.next() % W.len() as u64) as usize]);
        s.push(if rng.next().is_multiple_of(11) { '\n' } else { ' ' });
    }
    s
}

fn big_index(chunks: usize, dim: usize, chars: usize) -> Index {
    let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
    let mut ix = Index::empty("bench");
    let per = 20;
    for d in 0..chunks / per {
        let items: Vec<(String, Vec<f32>)> = (0..per).map(|_| (text(&mut rng, chars), (0..dim).map(|_| rng.f()).collect())).collect();
        ix.add_doc(rec(d), items).unwrap();
    }
    ix
}

fn ms(t: Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1000.0
}

/// Pure-logic cost of the process creation-stamp cache (no Win32): how many reads a busy list needs.
#[test]
#[ignore]
fn bench_creation_stamp_merge() {
    use crate::procs::merge_creation_stamps;
    use std::collections::HashMap;
    let mut cache = HashMap::new();
    let mut pids: Vec<u32> = (1..5_000).collect();
    let t = Instant::now();
    for round in 0..200 {
        // ~1% churn each round
        if round > 0 {
            for (i, pid) in pids.iter_mut().enumerate().take(50) {
                *pid = 10_000 + round * 50 + i as u32;
            }
        }
        let mut reads = 0u64;
        merge_creation_stamps(&mut cache, &pids, |pid| {
            reads += 1;
            Some(u64::from(pid) * 1000)
        });
        std::hint::black_box(reads);
    }
    println!("BENCH creation_stamp_merge 5k pids x200 rounds (~1% churn): {:.2} ms total, cache {}", ms(t), cache.len());
}

#[test]
#[ignore]
fn bench_search() {
    for chunks in [20_000usize, 100_000] {
        let ix = big_index(chunks, 768, 40);
        let mut rng = Rng(7);
        let q: Vec<f32> = {
            let mut v: Vec<f32> = (0..768).map(|_| rng.f()).collect();
            crate::knowledge::normalize(&mut v);
            v
        };
        let t = Instant::now();
        let n = 20;
        for _ in 0..n {
            std::hint::black_box(ix.top_k(&q, 24, 0.0));
        }
        println!("BENCH search {chunks} chunks x768: {:.2} ms/query", ms(t) / f64::from(n));
    }
}

#[test]
#[ignore]
fn bench_index_io() {
    let ix = big_index(50_000, 768, 2_000);
    let dir = std::env::temp_dir().join("wt-bench-io");
    let _ = std::fs::remove_dir_all(&dir);
    let t = Instant::now();
    let bytes = ix.to_bytes().unwrap();
    println!("BENCH to_bytes 50k chunks (2000 chars, 768d), {} MB: {:.0} ms", bytes.len() / 1_000_000, ms(t));
    let t = Instant::now();
    let back = Index::from_bytes(&bytes).unwrap();
    println!("BENCH from_bytes: {:.0} ms ({} chunks)", ms(t), back.chunks.len());
    drop((bytes, back));
    let t = Instant::now();
    ix.save(&dir).unwrap();
    println!("BENCH save (to disk): {:.0} ms", ms(t));
    let t = Instant::now();
    let l = Index::load(&dir, "bench");
    println!("BENCH load (from disk): {:.0} ms ({} chunks)", ms(t), l.chunks.len());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
#[ignore]
fn bench_scrub() {
    let t = Instant::now();
    let normal = text(&mut Rng(3), 5_000_000);
    let (_, n) = ing::scrub_secrets(&normal);
    println!("BENCH scrub 5 MB ordinary text: {:.0} ms ({n} replaced)", ms(t));
    let hostile = "token ".repeat(20_000);
    let t = Instant::now();
    let (_, n) = ing::scrub_secrets(&hostile);
    println!("BENCH scrub hostile 120 KB single line of 'token ': {:.0} ms ({n} replaced)", ms(t));
    let hostile = "token ".repeat(60_000);
    let t = Instant::now();
    let (_, n) = ing::scrub_secrets(&hostile);
    println!("BENCH scrub hostile 360 KB single line of 'token ': {:.0} ms ({n} replaced)", ms(t));
    // The same with a colon on the line, so the keyword search itself runs (v0.9.1 skips it otherwise).
    let hostile = format!("{}:", "token ".repeat(60_000));
    let t = Instant::now();
    let (_, n) = ing::scrub_secrets(&hostile);
    println!("BENCH scrub hostile 360 KB single line of 'token ' plus a colon: {:.0} ms ({n} replaced)", ms(t));
}

fn corpus(files: usize) -> PathBuf {
    let dir = std::env::temp_dir().join("wt-bench-corpus");
    if dir.join("done").exists() {
        return dir;
    }
    let _ = std::fs::remove_dir_all(&dir);
    let mut rng = Rng(11);
    for i in 0..files {
        let sub = dir.join(format!("d{}", i % 40));
        std::fs::create_dir_all(&sub).unwrap();
        let (ext, body) = match i % 5 {
            0 | 1 => {
                let n = 6_000 + (rng.next() % 30_000) as usize;
                ("txt", text(&mut rng, n))
            }
            2 => ("md", format!("# Notes {i}\n\n{}", text(&mut rng, 8_000))),
            3 => ("json", format!("{{\"id\": {i}, \"note\": \"{}\"}}", text(&mut rng, 5_000).replace('\n', " "))),
            _ => {
                ("html", format!("<html><body><h1>Page {i}</h1><p>{}</p><script>var x = 1;</script></body></html>", text(&mut rng, 9_000)))
            }
        };
        std::fs::write(sub.join(format!("f{i}.{ext}")), body).unwrap();
    }
    std::fs::write(dir.join("done"), "x").unwrap();
    dir
}

fn cfg_for(dir: &std::path::Path) -> KnowConfig {
    KnowConfig { folders: vec![dir.to_string_lossy().into_owned()], max_mb: 5, ..KnowConfig::default() }
}

#[test]
#[ignore]
fn bench_indexing() {
    let dir = corpus(3_000);
    let cfg = cfg_for(&dir);
    let t = Instant::now();
    let w = ing::walk(&cfg, &mut |_| true);
    println!("BENCH walk {} files: {:.0} ms", w.files.len(), ms(t));
    let total: u64 = w.files.iter().map(|c| c.size).sum();
    for (label, per_call_ms, per_input_us) in [("instant embedder", 0u64, 0u64), ("simulated embedder 8 ms/call + 0.3 ms/text", 8, 300)] {
        let calls = std::sync::atomic::AtomicUsize::new(0);
        let embed = |t: &[String]| -> Result<Vec<Vec<f32>>, String> {
            calls.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            if per_call_ms + per_input_us > 0 {
                std::thread::sleep(std::time::Duration::from_micros(per_call_ms * 1000 + per_input_us * t.len() as u64));
            }
            Ok(t.iter()
                .map(|s| {
                    let h = crate::knowledge::hash64(s);
                    (0..768).map(|i| ((h >> (i % 32)) & 7) as f32 + 1.0 + (i % 5) as f32).collect()
                })
                .collect())
        };
        let index = RwLock::new(Index::empty("bench"));
        let t = Instant::now();
        let out = run_sync(&index, &w.files, &embed);
        let secs = t.elapsed().as_secs_f64();
        println!(
            "BENCH index {} files / {} MB, {label}: {:.0} ms ({:.0} files/s, {:.1} MB/s), {} passages, {} embed calls, {} added",
            w.files.len(),
            total / 1_000_000,
            secs * 1000.0,
            w.files.len() as f64 / secs,
            total as f64 / 1e6 / secs,
            out.chunks,
            calls.load(std::sync::atomic::Ordering::Relaxed),
            out.added
        );
        // Re-run after touching 300 files: the incremental path.
        let mut files = w.files.clone();
        for c in files.iter_mut().take(300) {
            let mut s = std::fs::read_to_string(&c.path).unwrap();
            s.push_str("\nan appended line that changes the text of this file\n");
            std::fs::write(&c.path, &s).unwrap();
            c.mtime += 5;
            c.size = s.len() as u64;
        }
        calls.store(0, std::sync::atomic::Ordering::Relaxed);
        let t = Instant::now();
        let out = run_sync(&index, &files, &embed);
        println!(
            "BENCH re-index after 300 of {} files changed, {label}: {:.0} ms, {} updated, {} unchanged, {} embed calls",
            files.len(),
            ms(t),
            out.updated,
            out.unchanged,
            calls.load(std::sync::atomic::Ordering::Relaxed)
        );
        // Undo the edits so the next round starts from the same corpus.
        for c in files.iter().take(300) {
            let s = std::fs::read_to_string(&c.path).unwrap();
            std::fs::write(&c.path, s.replace("\nan appended line that changes the text of this file\n", "")).unwrap();
        }
    }
}

fn run_sync(index: &RwLock<Index>, files: &[ing::Cand], embed: ing::EmbedFn) -> ing::SyncOut {
    ing::sync_files(index, files, 5 * 1024 * 1024, "bench", embed, &mut |_| true).unwrap()
}

#[test]
#[ignore]
fn bench_chat_clone() {
    use crate::chat_page::{Details, Msg, Role};
    let mut rng = Rng(5);
    let mut msgs = Vec::new();
    for i in 0..30 {
        let hits: Vec<crate::knowledge::Hit> = (0..6)
            .map(|n| crate::knowledge::Hit {
                n: n + 1,
                path: format!("/data/doc{n}.txt"),
                title: "doc".into(),
                kind: DocKind::File,
                score: 0.5,
                text: text(&mut rng, 3_200),
                mtime: 1,
            })
            .collect();
        let d = Details {
            tools: Vec::new(),
            prompt_text: text(&mut rng, 26_000),
            cloud: false,
            redacted: false,
            provider: "Ollama".into(),
            model: "m".into(),
        };
        msgs.push(Msg {
            id: i,
            role: Role::Answer { secs: 1.0, demo: false },
            title: String::new(),
            text: text(&mut rng, 1_500),
            meta: None,
            fixes: Vec::new(),
            details: Some(d),
            plan: None,
            sources: hits,
            tech: None,
            stale: false,
        });
    }
    let t = Instant::now();
    let n = 200;
    for _ in 0..n {
        std::hint::black_box(msgs.clone());
    }
    println!(
        "BENCH chat page: cloning 30 answers (each with a 26 KB prompt and 6 passages) every frame: {:.3} ms/frame",
        ms(t) / f64::from(n)
    );
}

#[test]
#[ignore]
fn bench_stages() {
    let dir = corpus(3_000);
    let cfg = cfg_for(&dir);
    let w = ing::walk(&cfg, &mut |_| true);
    let (mut t_read, mut t_decode, mut t_tidy, mut t_scrub, mut t_chunk, mut t_hash) = (0.0, 0.0, 0.0, 0.0, 0.0, 0.0);
    for c in &w.files {
        let t = Instant::now();
        let b = std::fs::read(&c.path).unwrap();
        t_read += ms(t);
        let t = Instant::now();
        let s = String::from_utf8_lossy(&b).into_owned();
        let s = if c.ext == "html" { ing::html_to_text(&s) } else { s };
        t_decode += ms(t);
        let t = Instant::now();
        let s = ing::tidy(&s);
        t_tidy += ms(t);
        let t = Instant::now();
        let (s, _) = ing::scrub_secrets(&s);
        t_scrub += ms(t);
        let t = Instant::now();
        let ch = ing::chunk_text(&s);
        t_chunk += ms(t);
        let t = Instant::now();
        std::hint::black_box(crate::knowledge::hash64(&s));
        std::hint::black_box(ch.len());
        t_hash += ms(t);
    }
    println!("BENCH stages over {} files (ms): read {t_read:.0}, decode/html {t_decode:.0}, tidy {t_tidy:.0}, scrub {t_scrub:.0}, chunk {t_chunk:.0}, hash {t_hash:.0}", w.files.len());
}
