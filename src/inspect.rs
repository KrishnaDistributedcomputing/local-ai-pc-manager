//! Process inspection (v0.12.0), inspired by the detail views of well-known process tools:
//! the process tree, per-process details (image path, start time, threads, handles, integrity
//! level, loaded modules), the digital signature of a program file, and "which process has this
//! DLL or file loaded".
//!
//! This file holds the data types and the pure logic (tree building, filtering, formatting), which
//! is unit-tested on every platform. The Windows calls live in `inspect_win`; the Linux preview
//! build uses made-up data from `inspect_demo`.
//!
//! Everything here is read-only and runs without administrator rights. When Windows refuses access
//! to a protected or elevated process, the field says so (`ACCESS_DENIED`) instead of failing.

#![forbid(unsafe_code)]

use std::collections::{HashMap, HashSet};

#[cfg(not(windows))]
use crate::inspect_demo as imp;
#[cfg(windows)]
use crate::inspect_win as imp;

#[cfg_attr(not(windows), allow(unused_imports))]
pub use imp::{detail, exe_path, find_module, signature_of, signatures, signatures_parallel};

/// Shown for a value Windows would not give without administrator rights.
pub const ACCESS_DENIED: &str = "access denied (needs admin)";

// ---------------------------------------------------------------------------------------------
// Signatures
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Sig {
    #[default]
    NotChecked,
    /// Valid signature embedded in the file.
    Signed,
    /// Signed through a Windows catalog (most files that ship with Windows).
    SignedCatalog,
    Unsigned,
    /// A signature that does not verify (file changed after signing, distrusted certificate...).
    Invalid,
    /// The file could not be read (missing, or access denied).
    Unavailable,
}

impl Sig {
    pub fn label(self) -> &'static str {
        match self {
            Sig::NotChecked => "checking…",
            Sig::Signed => "Signed",
            Sig::SignedCatalog => "Signed (Windows catalog)",
            Sig::Unsigned => "Unsigned",
            Sig::Invalid => "Invalid signature",
            Sig::Unavailable => "Not available",
        }
    }

    /// Worth pointing out: not signed, or signed but the signature does not verify.
    pub fn is_warning(self) -> bool {
        matches!(self, Sig::Unsigned | Sig::Invalid)
    }

    pub fn is_signed(self) -> bool {
        matches!(self, Sig::Signed | Sig::SignedCatalog)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SigInfo {
    pub status: Sig,
    /// The signer's name, when the file carries an embedded signature.
    pub signer: Option<String>,
}

// ---------------------------------------------------------------------------------------------
// Details
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Module {
    pub name: String,
    pub path: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Detail {
    pub pid: u32,
    pub name: String,
    /// `None` with `path_note` explaining why.
    pub path: Option<String>,
    pub path_note: Option<String>,
    /// Local start time as text.
    pub started: Option<String>,
    pub threads: Option<u32>,
    pub handles: Option<u32>,
    pub integrity: Option<String>,
    pub integrity_note: Option<String>,
    pub signature: SigInfo,
    pub modules: Vec<Module>,
    pub modules_note: Option<String>,
    /// Set when the process ended before it could be read.
    pub gone: bool,
}

// ---------------------------------------------------------------------------------------------
// Process tree
// ---------------------------------------------------------------------------------------------

/// One visible line of the tree.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TreeLine {
    pub pid: u32,
    pub depth: usize,
    pub children: usize,
}

/// Parent of `pid`, only if that parent is alive, is not the process itself, and both creation
/// times are known at full FILETIME (100-ns) precision with child >= parent. Missing or zero times
/// fail closed (Windows reuses PIDs; a coarse or unknown stamp is not enough to keep the link).
fn valid_parent(pid: u32, parents: &HashMap<u32, u32>, alive: &HashSet<u32>, started: &HashMap<u32, u64>) -> Option<u32> {
    let p = *parents.get(&pid)?;
    if p == pid || !alive.contains(&p) {
        return None;
    }
    let (Some(&cs), Some(&ps)) = (started.get(&pid), started.get(&p)) else {
        return None;
    };
    if cs == 0 || ps == 0 || cs < ps {
        return None;
    }
    Some(p)
}

/// Orders `pids` as a tree: roots first (in the given order), each followed by its children.
/// `keep` limits the result to matching processes plus their ancestors, so a filtered tree keeps
/// its shape. Processes in a parent cycle are shown as roots.
pub fn build_tree(pids: &[u32], parents: &HashMap<u32, u32>, started: &HashMap<u32, u64>, keep: Option<&HashSet<u32>>) -> Vec<TreeLine> {
    let alive: HashSet<u32> = pids.iter().copied().collect();
    let mut parent_of: HashMap<u32, u32> = HashMap::new();
    for &pid in pids {
        if let Some(p) = valid_parent(pid, parents, &alive, started) {
            parent_of.insert(pid, p);
        }
    }
    // Break cycles. Each process has at most one parent, so walking up from every process and
    // remembering finished walks keeps this linear even for very deep trees.
    let mut done: HashSet<u32> = HashSet::new();
    for &pid in pids {
        let mut path: Vec<u32> = Vec::new();
        let mut on_path: HashSet<u32> = HashSet::new();
        let mut cur = pid;
        loop {
            if done.contains(&cur) {
                break;
            }
            if !on_path.insert(cur) {
                // `cur` closes a cycle: detach it, which opens the cycle.
                parent_of.remove(&cur);
                break;
            }
            path.push(cur);
            match parent_of.get(&cur) {
                Some(&p) => cur = p,
                None => break,
            }
        }
        done.extend(path);
    }
    // Filter: keep matches and ancestors of matches.
    let visible: HashSet<u32> = match keep {
        None => alive.clone(),
        Some(k) => {
            let mut v = HashSet::new();
            for &pid in pids {
                if !k.contains(&pid) {
                    continue;
                }
                let mut cur = pid;
                while v.insert(cur) {
                    match parent_of.get(&cur) {
                        Some(&p) => cur = p,
                        None => break,
                    }
                }
            }
            v
        }
    };
    let mut children: HashMap<u32, Vec<u32>> = HashMap::new();
    let mut roots = Vec::new();
    for &pid in pids {
        if !visible.contains(&pid) {
            continue;
        }
        match parent_of.get(&pid).filter(|p| visible.contains(p)) {
            Some(&p) => children.entry(p).or_default().push(pid),
            None => roots.push(pid),
        }
    }
    let mut out = Vec::with_capacity(visible.len());
    // Iterative depth-first walk, so a very deep tree cannot overflow the stack.
    let mut stack: Vec<(u32, usize)> = roots.iter().rev().map(|&r| (r, 0)).collect();
    while let Some((pid, depth)) = stack.pop() {
        let kids = children.get(&pid).map_or(&[][..], Vec::as_slice);
        out.push(TreeLine { pid, depth, children: kids.len() });
        for &c in kids.iter().rev() {
            stack.push((c, depth + 1));
        }
    }
    out
}

/// All descendants of `root` (not the root itself), children before their own children.
#[cfg_attr(not(test), allow(dead_code))]
pub fn descendants(root: u32, pids: &[u32], parents: &HashMap<u32, u32>, started: &HashMap<u32, u64>) -> Vec<u32> {
    let lines = build_tree(pids, parents, started, None);
    let mut out = Vec::new();
    let mut depth_of_root = None;
    for l in lines {
        match depth_of_root {
            None if l.pid == root => depth_of_root = Some(l.depth),
            Some(d) if l.depth > d => out.push(l.pid),
            Some(_) => break,
            None => {}
        }
    }
    out
}

/// Case-insensitive match of a search box against a process name or PID.
pub fn matches_query(name: &str, pid: u32, query: &str) -> bool {
    let q = query.trim().to_ascii_lowercase();
    q.is_empty() || name.to_ascii_lowercase().contains(&q) || pid.to_string() == q
}

#[cfg(test)]
mod tests {
    use super::*;

    fn map(v: &[(u32, u32)]) -> HashMap<u32, u32> {
        v.iter().copied().collect()
    }

    /// FILETIME-scale stamps: one second = 10_000_000 ticks. Values grow with pid so parent < child
    /// when pids increase down the tree.
    fn ft(pid: u32) -> u64 {
        u64::from(pid).saturating_mul(10_000_000)
    }

    fn started_for(pids: &[u32]) -> HashMap<u32, u64> {
        pids.iter().map(|&p| (p, ft(p))).collect()
    }

    #[test]
    fn tree_nests_children_under_parents() {
        let pids = [1, 10, 11, 12, 20];
        let parents = map(&[(10, 1), (11, 10), (12, 10), (20, 1)]);
        let t = build_tree(&pids, &parents, &started_for(&pids), None);
        let got: Vec<(u32, usize)> = t.iter().map(|l| (l.pid, l.depth)).collect();
        assert_eq!(got, vec![(1, 0), (10, 1), (11, 2), (12, 2), (20, 1)]);
        assert_eq!(t[1].children, 2);
    }

    #[test]
    fn orphans_and_self_parents_are_roots() {
        let pids = [5, 6];
        let parents = map(&[(5, 999), (6, 6)]);
        let t = build_tree(&pids, &parents, &started_for(&pids), None);
        assert!(t.iter().all(|l| l.depth == 0));
        assert_eq!(t.len(), 2);
    }

    #[test]
    fn cycles_do_not_hang_and_show_every_process() {
        let pids = [1, 2, 3];
        let parents = map(&[(1, 2), (2, 3), (3, 1)]);
        // Missing stamps fail closed → every process is a root (still listed).
        let t = build_tree(&pids, &parents, &HashMap::new(), None);
        let mut ids: Vec<u32> = t.iter().map(|l| l.pid).collect();
        ids.sort_unstable();
        assert_eq!(ids, vec![1, 2, 3]);
    }

    #[test]
    fn reused_parent_pid_that_started_later_is_ignored() {
        let pids = [10, 20];
        let parents = map(&[(20, 10)]);
        let started: HashMap<u32, u64> = [(10, 500), (20, 100)].into_iter().collect();
        let t = build_tree(&pids, &parents, &started, None);
        assert!(t.iter().all(|l| l.depth == 0));
    }

    #[test]
    fn stale_ppid_to_reused_pid_excludes_older_process_from_descendants() {
        // PID 10 was reused: the live process started at 500. Process 20 still lists ppid=10 but
        // started earlier (100), so it must not appear under 10. Process 30 started after 10.
        let pids = [10, 20, 30];
        let parents = map(&[(20, 10), (30, 10)]);
        let started: HashMap<u32, u64> = [(10, 500), (20, 100), (30, 600)].into_iter().collect();
        assert_eq!(descendants(10, &pids, &parents, &started), vec![30]);
        let t = build_tree(&pids, &parents, &started, None);
        let under_10: Vec<u32> = t.iter().filter(|l| l.depth > 0).map(|l| l.pid).collect();
        assert_eq!(under_10, vec![30]);
        assert!(!under_10.contains(&20));
    }

    #[test]
    fn same_unix_second_but_child_earlier_at_100ns_is_excluded() {
        // Truncated to unix seconds these look equal (or the child looks fine); at FILETIME
        // precision the child is older and must be detached.
        let second = 1_700_000_000u64;
        let parent_ft = second * 10_000_000 + 5_000;
        let child_ft = second * 10_000_000 + 100; // same second, earlier by 4_900 ticks
        let pids = [10, 20];
        let parents = map(&[(20, 10)]);
        let started: HashMap<u32, u64> = [(10, parent_ft), (20, child_ft)].into_iter().collect();
        assert!(descendants(10, &pids, &parents, &started).is_empty());
        let t = build_tree(&pids, &parents, &started, None);
        assert!(t.iter().all(|l| l.depth == 0));
    }

    #[test]
    fn missing_child_creation_time_excludes_the_child() {
        let pids = [10, 20];
        let parents = map(&[(20, 10)]);
        let started: HashMap<u32, u64> = [(10, ft(10))].into_iter().collect();
        assert!(descendants(10, &pids, &parents, &started).is_empty());
    }

    #[test]
    fn missing_parent_creation_time_excludes_children() {
        let pids = [10, 20, 30];
        let parents = map(&[(20, 10), (30, 10)]);
        let started: HashMap<u32, u64> = [(20, ft(20)), (30, ft(30))].into_iter().collect();
        assert!(descendants(10, &pids, &parents, &started).is_empty());
        let t = build_tree(&pids, &parents, &started, None);
        assert!(t.iter().all(|l| l.depth == 0));
    }

    #[test]
    fn filter_keeps_ancestors_of_matches() {
        let pids = [1, 10, 11, 20];
        let parents = map(&[(10, 1), (11, 10), (20, 1)]);
        let keep: HashSet<u32> = [11].into_iter().collect();
        let t = build_tree(&pids, &parents, &started_for(&pids), Some(&keep));
        assert_eq!(t.iter().map(|l| l.pid).collect::<Vec<_>>(), vec![1, 10, 11]);
    }

    #[test]
    fn descendants_lists_the_whole_subtree() {
        let pids = [1, 10, 11, 12, 20];
        let parents = map(&[(10, 1), (11, 10), (12, 11), (20, 1)]);
        let started = started_for(&pids);
        assert_eq!(descendants(10, &pids, &parents, &started), vec![11, 12]);
        assert!(descendants(20, &pids, &parents, &started).is_empty());
        assert_eq!(descendants(1, &pids, &parents, &started).len(), 4);
    }

    #[test]
    fn deep_tree_does_not_overflow_the_stack() {
        let pids: Vec<u32> = (1..=20_000).collect();
        let parents: HashMap<u32, u32> = (2..=20_000).map(|p| (p, p - 1)).collect();
        let started = started_for(&pids);
        let t = build_tree(&pids, &parents, &started, None);
        assert_eq!(t.len(), 20_000);
        assert_eq!(t.last().unwrap().depth, 19_999);
    }

    #[test]
    fn query_matches_name_or_exact_pid() {
        assert!(matches_query("chrome.exe", 42, "CHROME"));
        assert!(matches_query("chrome.exe", 42, "42"));
        assert!(!matches_query("chrome.exe", 420, "42"));
        assert!(matches_query("x", 1, "  "));
    }
}
