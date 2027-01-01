//! Profile-folder names for redacted disk-usage exports and path redaction.
//!
//! One catalog drives every rewrite: the ProfileList `ProfilesDirectory` root, every
//! `ProfileImagePath`, `%USERPROFILE%`, and every direct child of each profiles root
//! (registered or not), except Public / Default / All Users / Default User. The in-app
//! Disk usage page keeps real folder names. MCP disk-usage export and any other path
//! rewrite use the same map for node names, full paths and parent paths.

#![forbid(unsafe_code)]

use std::collections::{BTreeMap, BTreeSet};

use crate::diskuse::Node;

/// Well-known folders under a profile root that are not a person's profile.
pub fn well_known_profile_folder(name: &str) -> bool {
    matches!(name.to_ascii_lowercase().as_str(), "public" | "default" | "all users" | "default user")
}

/// ProfileImagePath values from the environment and, on Windows, the ProfileList registry.
pub fn profile_image_paths() -> Vec<String> {
    let mut out = Vec::new();
    if let Ok(p) = std::env::var("USERPROFILE") {
        let p = normalize_path(&p);
        if p.len() >= 3 {
            out.push(p);
        }
    }
    #[cfg(windows)]
    {
        out.extend(crate::profiles_win::profile_list_paths());
    }
    out.sort_by_key(|p| p.to_ascii_lowercase());
    out.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
    out
}

/// Current account profile folder, when USERPROFILE is set.
pub fn current_profile_path() -> Option<String> {
    std::env::var("USERPROFILE").ok().map(|p| normalize_path(&p)).filter(|p| p.len() >= 3)
}

/// Profile roots for this PC: always `C:\Users`, plus ProfilesDirectory when set.
pub fn default_profile_roots() -> Vec<String> {
    #[cfg(windows)]
    {
        let mut out = vec![normalize_path(r"C:\Users")];
        if let Some(p) = crate::profiles_win::profiles_directory() {
            if !out.iter().any(|r| r.eq_ignore_ascii_case(&p)) {
                out.push(p);
            }
        }
        out
    }
    #[cfg(not(windows))]
    {
        vec![normalize_path(r"C:\Users")]
    }
}

/// Direct personal children of a profiles root on disk (skips well-known folders).
pub fn list_profile_root_children(root: &str) -> Vec<String> {
    let mut out = Vec::new();
    // `normalize_path` uses `\`; on Linux the real folder still uses `/`.
    let native = if cfg!(windows) { root.to_owned() } else { root.replace('\\', "/") };
    let Ok(entries) = std::fs::read_dir(&native).or_else(|_| std::fs::read_dir(root)) else {
        return out;
    };
    for e in entries.flatten() {
        let Ok(ft) = e.file_type() else { continue };
        if !ft.is_dir() {
            continue;
        }
        let name = e.file_name().to_string_lossy().into_owned();
        if name.is_empty() || well_known_profile_folder(&name) {
            continue;
        }
        let path = normalize_path(&e.path().to_string_lossy());
        if path.len() >= 3 {
            out.push(path);
        }
    }
    out
}

/// Maps personal profile folders to stable export placeholders.
#[derive(Clone, Debug, Default)]
pub struct ExportMap {
    /// Lower-cased full profile path → placeholder.
    by_path: Vec<(String, String)>,
    /// Lower-cased folder name → placeholder (personal names only).
    by_name: BTreeMap<String, String>,
    /// Lower-cased profile-root folders (`C:\Users`, ProfilesDirectory, ProfileList parents).
    roots: BTreeSet<String>,
}

impl ExportMap {
    /// Catalog for this PC: ProfilesDirectory, ProfileImagePath, USERPROFILE, FS children, and names in `tree`.
    pub fn for_export(tree: &Node) -> Self {
        Self::build_with_roots(&profile_image_paths(), current_profile_path().as_deref(), &default_profile_roots(), tree, true)
    }

    /// Build a map from explicit profile paths and an optional current profile (no FS child scan).
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn build(paths: &[String], current: Option<&str>, tree: &Node) -> Self {
        Self::build_with_roots(paths, current, &default_profile_roots(), tree, false)
    }

    /// Full builder: explicit roots (for example a relocated `D:\Profiles`) and optional FS child scan.
    pub fn build_with_roots(paths: &[String], current: Option<&str>, explicit_roots: &[String], tree: &Node, scan_fs: bool) -> Self {
        let current = current.map(normalize_path).filter(|p| p.len() >= 3);
        let mut roots = BTreeSet::new();
        for r in explicit_roots {
            let n = normalize_path(r);
            if n.len() >= 3 {
                roots.insert(n.to_ascii_lowercase());
            }
        }
        roots.insert(normalize_path(r"C:\Users").to_ascii_lowercase());

        let mut names = BTreeSet::new();
        let mut catalog_paths: Vec<String> = paths.iter().map(|p| normalize_path(p)).filter(|p| p.len() >= 3).collect();
        if let Some(c) = &current {
            catalog_paths.push(c.clone());
        }
        for path in &catalog_paths {
            if let Some(parent) = parent_path(path) {
                roots.insert(parent.to_ascii_lowercase());
            }
            if let Some(name) = file_name(path) {
                if !well_known_profile_folder(name) {
                    names.insert(name.to_owned());
                }
            }
        }

        if scan_fs {
            let root_paths: Vec<String> = {
                let mut display = explicit_roots.iter().map(|r| normalize_path(r)).filter(|p| p.len() >= 3).collect::<Vec<_>>();
                display.push(normalize_path(r"C:\Users"));
                for path in &catalog_paths {
                    if let Some(parent) = parent_path(path) {
                        display.push(parent);
                    }
                }
                display.sort_by_key(|p| p.to_ascii_lowercase());
                display.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
                display
            };
            for root in &root_paths {
                for child in list_profile_root_children(root) {
                    if let Some(name) = file_name(&child) {
                        if !well_known_profile_folder(name) {
                            names.insert(name.to_owned());
                        }
                    }
                    catalog_paths.push(child);
                }
            }
        }

        collect_profile_names(tree, &roots, &mut names);

        // Tree children under a known root also become full-path catalog entries so path and
        // name rewrites share the same placeholder even when the folder is unregistered.
        collect_profile_paths(tree, &roots, &mut catalog_paths);

        let current_name = current.as_deref().and_then(file_name).map(str::to_owned);
        let mut personal: Vec<String> = names.into_iter().collect();
        personal.sort_by_key(|n| n.to_ascii_lowercase());
        personal.dedup_by(|a, b| a.eq_ignore_ascii_case(b));

        let mut by_name = BTreeMap::new();
        let mut n = 1u32;
        for name in &personal {
            let placeholder = if current_name.as_ref().is_some_and(|c| c.eq_ignore_ascii_case(name)) {
                "<current profile>".to_owned()
            } else {
                let p = format!("<profile-{n}>");
                n += 1;
                p
            };
            by_name.insert(name.to_ascii_lowercase(), placeholder);
        }

        let mut by_path = Vec::new();
        for path in catalog_paths {
            if let Some(name) = file_name(&path) {
                if let Some(ph) = by_name.get(&name.to_ascii_lowercase()) {
                    by_path.push((path.to_ascii_lowercase(), ph.clone()));
                }
            }
        }
        by_path.sort_by_key(|(p, _)| std::cmp::Reverse(p.len()));
        by_path.dedup_by(|a, b| a.0 == b.0);

        Self { by_path, by_name, roots }
    }

    /// Lower-cased roots known to this map (for Redactor and other path rewriters).
    pub fn roots(&self) -> impl Iterator<Item = &str> {
        self.roots.iter().map(String::as_str)
    }

    /// Full profile paths known to this map, longest first.
    pub fn profile_paths(&self) -> impl Iterator<Item = &str> {
        self.by_path.iter().map(|(p, _)| p.as_str())
    }

    /// Rewrites a disk-usage path so personal profile folders become placeholders.
    ///
    /// Canonicalizes the path once (fold `/` and `\`, collapse repeats, keep `\\?\` /
    /// `\\?\UNC\` / UNC prefixes), then runs every rule on path segments. Export paths use `\`.
    ///
    /// Union of: known full profile paths, known profile roots (relocated ProfilesDirectory),
    /// and the generic `\Users\` / `\Documents and Settings\` segment rule on every drive and prefix.
    pub fn redact_path(&self, path: &str) -> String {
        let mut out = canonicalize_for_redaction(path);
        for (full, placeholder) in &self.by_path {
            let rewritten = replace_known_prefix(&out, full, placeholder);
            if rewritten != out {
                out = rewritten;
                break;
            }
        }
        let roots: Vec<String> = self.roots.iter().cloned().collect();
        let by_name = &self.by_name;
        out = redact_roots_in_path(&out, &roots, |name| {
            by_name.get(&name.to_ascii_lowercase()).cloned().unwrap_or_else(|| "<profile>".to_owned())
        });
        redact_generic_users_segments(&out, |name| {
            by_name.get(&name.to_ascii_lowercase()).cloned().unwrap_or_else(|| "<profile>".to_owned())
        })
    }
}

fn keep_export_placeholder(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower == "<user>"
        || lower == "<current profile>"
        || (lower.starts_with("<profile-") && lower.ends_with('>') && lower[9..lower.len() - 1].bytes().all(|b| b.is_ascii_digit()))
        || lower == "<profile>"
}

/// Last path segment of a Windows-style path (after trimming trailing separators).
pub fn last_path_segment(path: &str) -> &str {
    file_name(path).unwrap_or(path)
}

/// Replaces personal profile-folder names and paths in a disk-usage tree for export.
///
/// Every exported node name is the last segment of that node's already-redacted path. Names are
/// never redacted on their own, so a rewritten path cannot leave a raw personal name on the node.
pub fn redact_disk_tree(node: &mut Node, map: &ExportMap) {
    node.path = map.redact_path(&node.path);
    node.name = last_path_segment(&node.path).to_owned();
    debug_assert_eq!(
        node.name.as_str(),
        last_path_segment(&node.path),
        "exported node name must equal the last segment of the redacted path"
    );
    for child in &mut node.children {
        redact_disk_tree(child, map);
    }
}

/// Asserts every node name equals the last segment of its path (used by tests and fuzz).
#[cfg(test)]
fn assert_names_match_redacted_paths(node: &Node) {
    assert_eq!(node.name, last_path_segment(&node.path), "name {:?} must equal last segment of path {:?}", node.name, node.path);
    for child in &node.children {
        assert_names_match_redacted_paths(child);
    }
}

fn collect_profile_names(node: &Node, roots: &BTreeSet<String>, names: &mut BTreeSet<String>) {
    if let Some(parent) = parent_path(&node.path) {
        let parent_l = parent.to_ascii_lowercase();
        if (roots.contains(&parent_l) || is_users_root(&parent_l)) && !well_known_profile_folder(&node.name) && !node.name.is_empty() {
            names.insert(node.name.clone());
        }
    }
    for child in &node.children {
        collect_profile_names(child, roots, names);
    }
}

fn collect_profile_paths(node: &Node, roots: &BTreeSet<String>, paths: &mut Vec<String>) {
    if let Some(parent) = parent_path(&node.path) {
        let parent_l = parent.to_ascii_lowercase();
        if (roots.contains(&parent_l) || is_users_root(&parent_l)) && !well_known_profile_folder(&node.name) && !node.name.is_empty() {
            let p = normalize_path(&node.path);
            if p.len() >= 3 {
                paths.push(p);
            }
        }
    }
    for child in &node.children {
        collect_profile_paths(child, roots, paths);
    }
}

fn is_users_root(path_lower: &str) -> bool {
    let p = path_lower.trim_end_matches('\\');
    p == "users" || p.ends_with(r"\users") || p.ends_with("/users")
}

pub fn normalize_path(p: &str) -> String {
    canonicalize_for_redaction(p)
}

/// Single redaction-entry shape: treat `/` and `\` as separators, collapse repeats, keep
/// `\\?\`, `\\?\UNC\` and UNC `\\` prefixes, export with `\`.
pub fn canonicalize_for_redaction(path: &str) -> String {
    let folded = path.trim().replace('/', "\\");
    if folded.is_empty() {
        return String::new();
    }
    let lower = folded.to_ascii_lowercase();
    let (prefix, rest) = if lower.starts_with(r"\\?\unc\") {
        (r"\\?\UNC\", &folded[r"\\?\UNC\".len()..])
    } else if lower.starts_with(r"\\?\") {
        (r"\\?\", &folded[r"\\?\".len()..])
    } else if lower.starts_with(r"\\") {
        (r"\\", &folded[2..])
    } else if let Some(rest) = folded.strip_prefix('\\') {
        // Absolute POSIX path folded from `/tmp/...` → `\tmp\...`: keep the leading separator.
        ("\\", rest)
    } else {
        ("", folded.as_str())
    };
    let segs: Vec<&str> = rest.split('\\').filter(|s| !s.is_empty()).collect();
    if segs.is_empty() {
        return prefix.trim_end_matches('\\').to_owned();
    }
    if prefix.is_empty() {
        segs.join("\\")
    } else {
        format!("{prefix}{}", segs.join("\\"))
    }
}

fn parent_path(p: &str) -> Option<String> {
    let n = normalize_path(p);
    n.rfind('\\').map(|i| n[..i].to_owned()).filter(|s| !s.is_empty())
}

fn file_name(p: &str) -> Option<&str> {
    let n = p.trim_end_matches(['\\', '/']);
    n.rsplit(['\\', '/']).next().filter(|s| !s.is_empty())
}

fn replace_last_segment(path: &str, placeholder: &str) -> String {
    let trimmed_end = path.trim_end_matches(['\\', '/']);
    match trimmed_end.rfind(['\\', '/']) {
        Some(i) => format!("{}{}", &path[..=i], placeholder),
        None => placeholder.to_owned(),
    }
}

fn replace_known_prefix(path: &str, profile: &str, placeholder: &str) -> String {
    let pn = normalize_path(path);
    let pr = normalize_path(profile);
    if pn.eq_ignore_ascii_case(&pr) {
        return replace_last_segment(path, placeholder);
    }
    let prefix = format!("{}\\", pr.to_ascii_lowercase());
    if !pn.to_ascii_lowercase().starts_with(&prefix) {
        return path.to_owned();
    }
    // Find the original slice that corresponds to the profile prefix length.
    let mut norm_i = 0usize;
    let mut orig_i = 0usize;
    for (i, c) in path.char_indices() {
        orig_i = i + c.len_utf8();
        norm_i += if c == '/' { 1 } else { c.len_utf8() };
        if norm_i >= pr.len() {
            break;
        }
    }
    let rest = &path[orig_i..];
    let head = replace_last_segment(&path[..orig_i], placeholder);
    format!("{head}{rest}")
}

fn redact_roots_in_path(path: &str, roots: &[String], mut placeholder: impl FnMut(&str) -> String) -> String {
    let mut roots: Vec<String> = roots.iter().map(|r| normalize_path(r)).filter(|r| r.len() >= 3).collect();
    roots.push(normalize_path(r"C:\Users"));
    roots.sort_by_key(|r| std::cmp::Reverse(r.len()));
    roots.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
    let mut out = path.to_owned();
    for root in &roots {
        out = redact_under_one_root(&out, root, |name| {
            if name.is_empty() || well_known_profile_folder(name) || keep_export_placeholder(name) {
                return None;
            }
            Some(placeholder(name))
        });
    }
    out
}

fn is_profile_marker(seg: &str) -> bool {
    seg.eq_ignore_ascii_case("Users") || seg.eq_ignore_ascii_case("Documents and Settings")
}

/// Generic rule: after any run of consecutive marker segments (`Users` / `Documents and Settings`,
/// case-insensitive), redact the first non-marker segment. Markers are never treated as names.
/// Applies at every occurrence along the path. Operates on segments of an already-canonical `\`
/// path (`ExportMap::redact_path` canonicalizes first).
pub fn redact_generic_users_segments(path: &str, mut placeholder: impl FnMut(&str) -> String) -> String {
    let canon = if path.contains('/') { canonicalize_for_redaction(path) } else { path.to_owned() };
    let (prefix, body) = split_device_prefix(&canon);
    let mut segs: Vec<String> = body.split('\\').filter(|s| !s.is_empty()).map(|s| s.to_owned()).collect();
    let mut i = 0;
    while i < segs.len() {
        if !is_profile_marker(&segs[i]) {
            i += 1;
            continue;
        }
        let mut j = i + 1;
        while j < segs.len() && is_profile_marker(&segs[j]) {
            j += 1;
        }
        if j < segs.len() {
            let name = segs[j].as_str();
            if !name.is_empty() && !well_known_profile_folder(name) && !keep_export_placeholder(name) {
                segs[j] = placeholder(name);
            }
            i = j + 1;
        } else {
            break;
        }
    }
    join_device_prefix(prefix, &segs)
}

fn split_device_prefix(path: &str) -> (&str, &str) {
    let lower = path.to_ascii_lowercase();
    if lower.starts_with(r"\\?\unc\") {
        (r"\\?\UNC\", &path[r"\\?\UNC\".len()..])
    } else if lower.starts_with(r"\\?\") {
        (r"\\?\", &path[r"\\?\".len()..])
    } else if lower.starts_with(r"\\") {
        (r"\\", &path[2..])
    } else if let Some(rest) = path.strip_prefix('\\') {
        ("\\", rest)
    } else {
        ("", path)
    }
}

fn join_device_prefix(prefix: &str, segs: &[String]) -> String {
    if segs.is_empty() {
        return prefix.trim_end_matches('\\').to_owned();
    }
    if prefix.is_empty() {
        segs.join("\\")
    } else {
        format!("{prefix}{}", segs.join("\\"))
    }
}

/// Rewrites the personal folder segment immediately under `root` wherever it appears in `path`.
/// `placeholder` returns `None` to keep the original segment.
fn redact_under_one_root(path: &str, root: &str, mut placeholder: impl FnMut(&str) -> Option<String>) -> String {
    let root_n = normalize_path(root).to_ascii_lowercase();
    if root_n.is_empty() {
        return path.to_owned();
    }
    let mut out = String::with_capacity(path.len());
    let mut rest = path;
    loop {
        // Search with `\` folded; also accept `/` in the original.
        let rest_lower_slash = rest.to_ascii_lowercase();
        let rest_lower_bs = rest_lower_slash.replace('/', "\\");
        let needle_bs = format!("{root_n}\\");
        let needle_slash = format!("{}/", root_n.replace('\\', "/"));
        let hit = rest_lower_bs
            .find(&needle_bs)
            .map(|i| (i, root_n.len() + 1))
            .or_else(|| rest_lower_slash.find(&needle_slash).map(|i| (i, needle_slash.len())));
        let Some((i, plen)) = hit else {
            out.push_str(rest);
            return out;
        };
        let after = (i + plen).min(rest.len());
        out.push_str(&rest[..after]);
        let tail = &rest[after..];
        let end = tail.char_indices().find(|(_, c)| matches!(c, '\\' | '/')).map(|(i, _)| i).unwrap_or(tail.len());
        let name = &tail[..end];
        match placeholder(name) {
            Some(ph) => out.push_str(&ph),
            None => out.push_str(name),
        }
        rest = &tail[end..];
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn dir(name: &str, path: &str, kids: Vec<Node>) -> Node {
        Node { name: name.into(), path: path.into(), is_dir: true, children: kids, ..Default::default() }
    }

    #[test]
    fn users_children_become_stable_placeholders() {
        let tree = dir(
            "Users",
            r"C:\Users",
            vec![
                dir("Alex O'Connor", r"C:\Users\Alex O'Connor", vec![dir("Documents", r"C:\Users\Alex O'Connor\Documents", vec![])]),
                dir("dana", r"C:\Users\dana", vec![]),
                dir("Public", r"C:\Users\Public", vec![]),
                dir("Default", r"C:\Users\Default", vec![]),
            ],
        );
        let map = ExportMap::build(&[r"C:\Users\dana".into(), r"C:\Users\Alex O'Connor".into()], Some(r"C:\Users\dana"), &tree);
        let mut exported = tree.clone();
        redact_disk_tree(&mut exported, &map);
        let names: Vec<_> = exported.children.iter().map(|c| c.name.as_str()).collect();
        assert!(names.contains(&"<current profile>"), "{names:?}");
        assert!(names.contains(&"<profile-1>"), "{names:?}");
        assert!(names.contains(&"Public") && names.contains(&"Default"), "{names:?}");
        assert!(!exported.children.iter().any(|c| c.name.contains("Alex") || c.name.contains("Connor") || c.name == "dana"));
        let alex = exported.children.iter().find(|c| c.path.contains("<profile-1>")).expect("alex placeholder");
        assert_eq!(alex.children[0].path, r"C:\Users\<profile-1>\Documents");
        assert_eq!(alex.children[0].name, "Documents");
    }

    #[test]
    fn drive_root_export_redacts_users_grandchildren() {
        let tree = dir(
            "C:\\",
            r"C:\",
            vec![dir(
                "Users",
                r"C:\Users",
                vec![dir("Alex O'Connor", r"C:\Users\Alex O'Connor", vec![]), dir("All Users", r"C:\Users\All Users", vec![])],
            )],
        );
        let map = ExportMap::build(&[r"C:\Users\Alex O'Connor".into()], None, &tree);
        let mut exported = tree;
        redact_disk_tree(&mut exported, &map);
        let users = &exported.children[0];
        assert_eq!(users.name, "Users");
        assert_eq!(users.children[0].name, "<profile-1>");
        assert_eq!(users.children[0].path, r"C:\Users\<profile-1>");
        assert_eq!(users.children[1].name, "All Users");
    }

    #[test]
    fn profile_list_root_outside_users_is_redacted() {
        let tree = dir(
            "Profiles",
            r"D:\Profiles",
            vec![dir("Jordan", r"D:\Profiles\Jordan", vec![dir("Desktop", r"D:\Profiles\Jordan\Desktop", vec![])])],
        );
        let map = ExportMap::build_with_roots(
            &[r"D:\Profiles\Jordan".into()],
            Some(r"C:\Users\dana"),
            &[r"C:\Users".into(), r"D:\Profiles".into()],
            &tree,
            false,
        );
        let mut exported = tree;
        redact_disk_tree(&mut exported, &map);
        assert_eq!(exported.children[0].name, "<profile-1>");
        assert_eq!(exported.children[0].path, r"D:\Profiles\<profile-1>");
        assert_eq!(exported.children[0].children[0].path, r"D:\Profiles\<profile-1>\Desktop");
    }

    #[test]
    fn relocated_root_unregistered_folder_keeps_path_and_name_consistent() {
        let tree = dir(
            "Profiles",
            r"D:\Profiles",
            vec![
                dir("Jordan", r"D:\Profiles\Jordan", vec![dir("Desktop", r"D:\Profiles\Jordan\Desktop", vec![])]),
                dir("Orphan", r"D:\Profiles\Orphan", vec![dir("Documents", r"D:\Profiles\Orphan\Documents", vec![])]),
                dir("Public", r"D:\Profiles\Public", vec![]),
            ],
        );
        // Only Jordan is registered; Orphan is an unregistered child of ProfilesDirectory.
        let map = ExportMap::build_with_roots(
            &[r"D:\Profiles\Jordan".into()],
            Some(r"C:\Users\dana"),
            &[r"C:\Users".into(), r"D:\Profiles".into()],
            &tree,
            false,
        );
        let mut exported = tree;
        redact_disk_tree(&mut exported, &map);
        assert!(exported.children.iter().any(|c| c.name == "Public"), "{exported:?}");
        let jordan = exported.children.iter().find(|c| c.name == "<profile-1>").expect("jordan");
        assert_eq!(jordan.path, r"D:\Profiles\<profile-1>");
        assert_eq!(jordan.children[0].path, r"D:\Profiles\<profile-1>\Desktop");
        let orphan = exported.children.iter().find(|c| c.name == "<profile-2>").expect("orphan");
        assert_eq!(orphan.path, r"D:\Profiles\<profile-2>");
        assert_eq!(orphan.children[0].path, r"D:\Profiles\<profile-2>\Documents");
        assert_eq!(orphan.children[0].name, "Documents");
        let dump = format!("{exported:?}");
        assert!(!dump.contains("Jordan") && !dump.contains("Orphan"), "{dump}");
    }

    #[test]
    fn nested_profile_path_is_rewritten() {
        let tree = dir(
            "Documents",
            r"C:\Users\Alex O'Connor\Documents",
            vec![dir("Projects", r"C:\Users\Alex O'Connor\Documents\Projects", vec![])],
        );
        let map = ExportMap::build(&[r"C:\Users\Alex O'Connor".into()], Some(r"C:\Users\Alex O'Connor"), &tree);
        let mut exported = tree;
        redact_disk_tree(&mut exported, &map);
        assert_eq!(exported.name, "Documents");
        assert_eq!(exported.path, r"C:\Users\<current profile>\Documents");
        assert_eq!(exported.children[0].path, r"C:\Users\<current profile>\Documents\Projects");
    }

    #[test]
    fn fs_children_of_relocated_root_join_the_catalog() {
        let base = std::env::temp_dir().join(format!("procwell-profiles-{}", std::process::id()));
        let root = base.join("Profiles");
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(root.join("Pat")).unwrap();
        std::fs::create_dir_all(root.join("Public")).unwrap();
        let root_s = root.to_string_lossy().replace('/', "\\");
        let map = ExportMap::build_with_roots(&[], None, std::slice::from_ref(&root_s), &Node::default(), true);
        let redacted = map.redact_path(&format!(r"{root_s}\Pat\Documents"));
        let _ = std::fs::remove_dir_all(&base);
        assert!(redacted.contains("<profile-1>") || redacted.contains("<profile-"), "{redacted}");
        assert!(!redacted.contains("Pat"), "{redacted}");
        assert!(map.redact_path(&format!(r"{root_s}\Public")).ends_with("Public"));
    }

    #[test]
    fn generic_users_rule_covers_any_drive_and_prefix() {
        let map = ExportMap::default();
        let cases = [
            (r"D:\Users\alex\Documents", r"D:\Users\<profile>\Documents"),
            (r"C:\Windows.old\Users\alex\Desktop", r"C:\Windows.old\Users\<profile>\Desktop"),
            (r"\\?\C:\Users\alex\x", r"\\?\C:\Users\<profile>\x"),
            (r"\\server\share\Users\alex\y", r"\\server\share\Users\<profile>\y"),
            (r"C:\Documents and Settings\alex\My Documents", r"C:\Documents and Settings\<profile>\My Documents"),
            (r"D:\Users\Public\x", r"D:\Users\Public\x"),
            // Mixed separators must canonicalize before rules run.
            (r"D:/Backup/Documents and Settings\Alex Morgan", r"D:\Backup\Documents and Settings\<profile>"),
            (r"D:\Backup\Documents and Settings/Alex Morgan/Desktop", r"D:\Backup\Documents and Settings\<profile>\Desktop"),
            (r"D:/Users\\alex/Documents", r"D:\Users\<profile>\Documents"),
            (r"//?/C:/Users/alex/x", r"\\?\C:\Users\<profile>\x"),
            (r"//?/UNC/server/share/Users/alex/y", r"\\?\UNC\server\share\Users\<profile>\y"),
            // Nested markers: redact the first non-marker after the run, never the marker itself.
            (r"D:\Backup\Users\Documents and Settings\Alex Morgan", r"D:\Backup\Users\Documents and Settings\<profile>"),
            (r"D:\Users\Documents and Settings\Alex\Desktop", r"D:\Users\Documents and Settings\<profile>\Desktop"),
            (r"C:\Users\alex\Users\bob", r"C:\Users\<profile>\Users\<profile>"),
        ];
        for (input, want) in cases {
            assert_eq!(map.redact_path(input), want, "input={input}");
        }
    }

    #[test]
    fn canonicalize_folds_mixed_separators_and_prefixes() {
        assert_eq!(canonicalize_for_redaction(r"D:/Backup\\Users//alex"), r"D:\Backup\Users\alex");
        assert_eq!(canonicalize_for_redaction(r"//?/C:/Users/dana"), r"\\?\C:\Users\dana");
        assert_eq!(canonicalize_for_redaction(r"\\?\UNC\server\share\\Users"), r"\\?\UNC\server\share\Users");
        assert_eq!(canonicalize_for_redaction(r"\\server//share\Users\alex"), r"\\server\share\Users\alex");
        assert_eq!(canonicalize_for_redaction("/tmp/Profiles/Pat/Documents"), r"\tmp\Profiles\Pat\Documents");
    }

    #[test]
    fn exported_node_name_comes_from_redacted_path_not_raw_name() {
        // Path redacts, but a separate name field used to keep "Alex Morgan".
        let tree = dir(
            "Backup",
            r"D:\Backup",
            vec![dir(
                "Documents and Settings",
                r"D:\Backup\Documents and Settings",
                vec![dir(
                    "Alex Morgan",
                    r"D:\Backup\Documents and Settings\Alex Morgan",
                    vec![dir("Desktop", r"D:\Backup\Documents and Settings\Alex Morgan\Desktop", vec![])],
                )],
            )],
        );
        let map = ExportMap::default();
        let mut exported = tree;
        redact_disk_tree(&mut exported, &map);
        assert_names_match_redacted_paths(&exported);
        let profile = &exported.children[0].children[0];
        assert_eq!(profile.path, r"D:\Backup\Documents and Settings\<profile>");
        assert_eq!(profile.name, "<profile>");
        assert!(!format!("{exported:?}").contains("Alex") && !format!("{exported:?}").contains("Morgan"));
    }

    fn mix_seps(path: &str, pattern: u8) -> String {
        // Re-spell separators from a random bit pattern so every generated path can mix `/` and `\`.
        let mut out = String::with_capacity(path.len());
        let mut i = 0u32;
        for c in path.chars() {
            if c == '\\' || c == '/' {
                let use_slash = ((pattern >> (i % 8)) & 1) == 1;
                out.push(if use_slash { '/' } else { '\\' });
                i = i.wrapping_add(1);
            } else {
                out.push(c);
            }
        }
        out
    }

    // Random trees with Users / Documents and Settings at any depth; mixed separators in every
    // generated path; every exported name equals the last segment of the redacted path.
    proptest::proptest! {
        #[test]
        fn property_exported_names_match_redacted_path_segments(
            prefix in prop_oneof![
                Just(r"C:\".to_owned()),
                Just(r"D:\Backup\".to_owned()),
                Just(r"C:\Windows.old\".to_owned()),
                Just(r"\\?\E:\".to_owned()),
                Just(r"\\server\share\".to_owned()),
                Just(r"F:\Archive\2024\".to_owned()),
            ],
            nest in prop::collection::vec("[A-Za-z]{3,8}", 0..=2),
            marker in prop_oneof![Just("Users".to_owned()), Just("Documents and Settings".to_owned())],
            profile in prop_oneof![
                Just("Alex Morgan".to_owned()),
                Just("Alex O'Connor".to_owned()),
                Just("Pat Admin".to_owned()),
                Just("dana".to_owned()),
                Just("José María".to_owned()),
                "[A-Za-z][A-Za-z0-9 '.-]{0,16}",
            ],
            child in prop_oneof![
                Just("Documents".to_owned()),
                Just("Desktop".to_owned()),
                Just("Projects".to_owned()),
                Just("AppData".to_owned()),
                "[A-Za-z][A-Za-z0-9 ]{0,12}",
            ],
            grand in prop_oneof![
                Just("Documents".to_owned()),
                Just("Desktop".to_owned()),
                Just("Projects".to_owned()),
                Just("AppData".to_owned()),
                "[A-Za-z][A-Za-z0-9 ]{0,12}",
            ],
            sep_pat in any::<u8>(),
        ) {
            prop_assume!(!well_known_profile_folder(&profile));
            prop_assume!(!profile.eq_ignore_ascii_case("Users"));
            prop_assume!(!profile.eq_ignore_ascii_case("Documents and Settings"));
            prop_assume!(!child.eq_ignore_ascii_case(&profile) && !grand.eq_ignore_ascii_case(&profile));
            prop_assume!(nest.iter().all(|s| !s.eq_ignore_ascii_case(&profile)));
            let mut path = prefix.trim_end_matches(['\\', '/']).to_owned();
            for seg in &nest {
                path = format!(r"{path}\{seg}");
            }
            let marker_path = mix_seps(&format!(r"{path}\{marker}"), sep_pat);
            let profile_path = mix_seps(&format!(r"{}\{}", canonicalize_for_redaction(&marker_path), profile), sep_pat.wrapping_add(1));
            let child_path = mix_seps(&format!(r"{}\{}", canonicalize_for_redaction(&profile_path), child), sep_pat.wrapping_add(2));
            let grand_path = mix_seps(&format!(r"{}\{}", canonicalize_for_redaction(&child_path), grand), sep_pat.wrapping_add(3));
            let tree = dir(
                &marker,
                &marker_path,
                vec![dir(&profile, &profile_path, vec![dir(&child, &child_path, vec![dir(&grand, &grand_path, vec![])])])],
            );
            let catalog = canonicalize_for_redaction(&profile_path);
            let map = ExportMap::build(std::slice::from_ref(&catalog), Some(catalog.as_str()), &tree);
            let mut exported = tree;
            redact_disk_tree(&mut exported, &map);
            assert_names_match_redacted_paths(&exported);
            prop_assert!(!tree_contains_segment(&exported, &profile), "profile segment {profile:?} leaked in {exported:?}");
            let profile_node = &exported.children[0];
            prop_assert!(
                profile_node.name.starts_with('<') && profile_node.name.ends_with('>'),
                "expected placeholder, got {} ({})",
                profile_node.name,
                profile_node.path
            );
            prop_assert_eq!(profile_node.name.as_str(), last_path_segment(&profile_node.path));
            prop_assert!(!profile_node.path.contains('/'), "export must use backslash: {}", profile_node.path);
        }

        /// Nested / repeated marker runs: after consecutive Users / Documents and Settings, the
        /// first non-marker is redacted; markers are never treated as names.
        #[test]
        fn property_nested_markers_redact_first_non_marker(
            prefix in prop_oneof![
                Just(r"D:\Backup\".to_owned()),
                Just(r"C:\Windows.old\".to_owned()),
                Just(r"\\?\E:\".to_owned()),
                Just(r"\\server\share\".to_owned()),
            ],
            markers in prop::collection::vec(
                prop_oneof![Just("Users".to_owned()), Just("Documents and Settings".to_owned())],
                1..=3,
            ),
            profile in prop_oneof![
                Just("Alex Morgan".to_owned()),
                Just("dana".to_owned()),
                Just("Pat Admin".to_owned()),
                "[A-Za-z][A-Za-z0-9 '.-]{2,14}",
            ],
            more_markers in prop::collection::vec(
                prop_oneof![Just("Users".to_owned()), Just("Documents and Settings".to_owned())],
                0..=2,
            ),
            second in prop_oneof![
                Just("Jordan Lee".to_owned()),
                Just("sam".to_owned()),
                "[A-Za-z][A-Za-z0-9 '.-]{2,14}",
            ],
            sep_pat in any::<u8>(),
        ) {
            let profile = profile.trim().to_owned();
            let second = second.trim().to_owned();
            prop_assume!(!profile.is_empty() && !second.is_empty());
            prop_assume!(!well_known_profile_folder(&profile) && !is_profile_marker(&profile));
            prop_assume!(!well_known_profile_folder(&second) && !is_profile_marker(&second));
            prop_assume!(!second.eq_ignore_ascii_case(&profile));
            let has_second_marker_run = !more_markers.is_empty();
            let mut segs: Vec<String> = Vec::new();
            segs.extend(markers);
            segs.push(profile.clone());
            segs.extend(more_markers);
            segs.push(second.clone());
            let joined = format!("{}{}", prefix.trim_end_matches(['\\', '/']), segs.iter().fold(String::new(), |acc, s| format!("{acc}\\{s}")));
            let mixed = mix_seps(&joined, sep_pat);
            let out = ExportMap::default().redact_path(&mixed);
            let out_segs: Vec<&str> = out.split('\\').filter(|s| !s.is_empty()).collect();
            prop_assert!(
                !out_segs.iter().any(|s| s.eq_ignore_ascii_case(&profile)),
                "profile leaked in {out} from {mixed}"
            );
            // Second name is redacted only when another marker run precedes it.
            let second_present = out_segs.iter().any(|s| s.eq_ignore_ascii_case(&second));
            if has_second_marker_run {
                prop_assert!(!second_present, "second profile leaked in {out} from {mixed}");
            } else {
                prop_assert!(second_present, "non-marker after a name must stay when no new marker run: {out} from {mixed}");
            }
            prop_assert!(out.contains('<'), "expected placeholder in {out}");
            // Markers must remain as path segments (not replaced with placeholders).
            for m in ["Users", "Documents and Settings"] {
                if joined.to_ascii_lowercase().contains(&m.to_ascii_lowercase()) {
                    prop_assert!(
                        out.to_ascii_lowercase().contains(&m.to_ascii_lowercase()),
                        "marker {m} must stay in {out}"
                    );
                }
            }
            let tree = dir("leaf", &mixed, vec![]);
            let mut exported = tree;
            redact_disk_tree(&mut exported, &ExportMap::default());
            assert_names_match_redacted_paths(&exported);
            prop_assert_eq!(exported.name.as_str(), last_path_segment(&exported.path));
        }
    }

    fn tree_contains_segment(node: &Node, segment: &str) -> bool {
        let want = segment.to_ascii_lowercase();
        if node.name.eq_ignore_ascii_case(segment) {
            return true;
        }
        if node.path.split(['\\', '/']).filter(|s| !s.is_empty()).any(|s| s.eq_ignore_ascii_case(&want)) {
            return true;
        }
        node.children.iter().any(|c| tree_contains_segment(c, segment))
    }
}
