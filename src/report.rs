//! "Export report": one self-contained HTML page plus a CSV with the same facts.
//!
//! The data is copied out of the app first (`ReportData`), so the files are written on a worker
//! thread. Every value is HTML-escaped / CSV-quoted; nothing from the PC is ever interpreted.

#![forbid(unsafe_code)]
use std::fmt::Write as _;
use std::path::PathBuf;

use crate::manage::{Inventory, Patches, Program};
use crate::procs::{fmt_bytes, DiskRow, ProcRow};
use crate::safety::clip_text;
use crate::security::{grade, Check, Status};

#[derive(Clone, Default)]
pub struct ReportData {
    pub generated: String,
    pub file_stamp: String,
    pub inventory: Option<Inventory>,
    pub software: Option<Vec<Program>>,
    pub patches: Option<Patches>,
    pub score: Option<u32>,
    pub checks: Vec<Check>,
    pub top_cpu: Vec<ProcRow>,
    pub top_mem: Vec<ProcRow>,
    pub cpu: f32,
    pub mem_used: u64,
    pub mem_total: u64,
    pub disks: Vec<DiskRow>,
    pub uptime: String,
}

pub struct Written {
    pub html: PathBuf,
    pub csv: PathBuf,
}

/// Keeps only digits and `-` so the stamp can never add a path separator or odd characters.
fn safe_stamp(s: &str) -> String {
    let t: String = s.chars().filter(|c| c.is_ascii_digit() || *c == '-').take(20).collect();
    if t.is_empty() {
        "report".to_owned()
    } else {
        t
    }
}

/// Creates `<base>.<ext>` (or `<base>-2.<ext>`, ...) inside `dir` without ever replacing an
/// existing file or following a pre-planted link: `create_new` fails if anything is there.
fn create_new_file(dir: &std::path::Path, base: &str, ext: &str) -> Result<(std::fs::File, PathBuf), String> {
    for n in 1..=200 {
        let name = if n == 1 { format!("{base}.{ext}") } else { format!("{base}-{n}.{ext}") };
        let path = dir.join(name);
        match std::fs::OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(f) => return Ok((f, path)),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(format!("could not create {}: {e}", path.display())),
        }
    }
    Err(format!("too many reports named {base} in {}", dir.display()))
}

/// Writes the HTML and CSV into `dir` (created if needed). Existing files are never overwritten.
pub fn write(data: &ReportData, dir: PathBuf) -> Result<Written, String> {
    use std::io::Write as _;
    std::fs::create_dir_all(&dir).map_err(|e| format!("could not create {}: {e}", dir.display()))?;
    let base = format!("system-report-{}", safe_stamp(&data.file_stamp));
    let (mut hf, html) = create_new_file(&dir, &base, "html")?;
    hf.write_all(build_html(data).as_bytes()).map_err(|e| format!("could not write {}: {e}", html.display()))?;
    let (mut cf, csv) = create_new_file(&dir, &base, "csv")?;
    cf.write_all(build_csv(data).as_bytes()).map_err(|e| format!("could not write {}: {e}", csv.display()))?;
    Ok(Written { html, csv })
}

/// HTML-escapes text from the PC (process, program, task and event names are all written by
/// other programs). Control characters and bidirectional-override characters are dropped first.
fn esc(s: &str) -> String {
    let s = clip_text(s, usize::MAX);
    let mut o = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => o.push_str("&amp;"),
            '<' => o.push_str("&lt;"),
            '>' => o.push_str("&gt;"),
            '"' => o.push_str("&quot;"),
            '\'' => o.push_str("&#39;"),
            '`' => o.push_str("&#96;"),
            c => o.push(c),
        }
    }
    o
}

fn host(d: &ReportData) -> String {
    d.inventory
        .as_ref()
        .and_then(|i| Inventory::get(&i.system, "Computer name").map(str::to_owned))
        .or_else(|| std::env::var("COMPUTERNAME").ok())
        .unwrap_or_else(|| "This PC".to_owned())
}

fn kv_table(o: &mut String, rows: &[(String, String)]) {
    o.push_str("<table class=kv>");
    for (k, v) in rows {
        let _ = write!(o, "<tr><th>{}</th><td>{}</td></tr>", esc(k), esc(v));
    }
    o.push_str("</table>");
}

fn status_class(s: Status) -> &'static str {
    match s {
        Status::Pass => "pass",
        Status::Warn => "warn",
        Status::Fail => "fail",
    }
}

pub fn build_html(d: &ReportData) -> String {
    let mut o = String::new();
    let host = host(d);
    let _ = write!(
        o,
        "<!doctype html><html lang=en><meta charset=utf-8>\
<meta http-equiv=Content-Security-Policy content=\"default-src 'none'; style-src 'unsafe-inline'; img-src data:; base-uri 'none'; form-action 'none'\">\
<meta name=referrer content=no-referrer><meta name=viewport content='width=device-width,initial-scale=1'>\
<title>System health report - {h}</title><style>\
body{{font:14px/1.5 'Segoe UI',Inter,system-ui,sans-serif;background:#0f1115;color:#e6e8ee;margin:0;padding:32px}}\
main{{max-width:1100px;margin:auto}}h1{{font-size:26px;margin:0}}h2{{font-size:17px;margin:0 0 12px}}\
.sub{{color:#8b93a7;margin:4px 0 24px}}.card{{background:#171a21;border:1px solid #262b36;border-radius:12px;padding:18px 20px;margin:0 0 16px}}\
.grid{{display:grid;grid-template-columns:repeat(auto-fit,minmax(320px,1fr));gap:16px}}.grid .card{{margin:0}}\
table{{width:100%;border-collapse:collapse}}th,td{{text-align:left;padding:6px 8px;border-bottom:1px solid #222733;vertical-align:top}}\
thead th{{color:#8b93a7;font-weight:600;font-size:12px;text-transform:uppercase;letter-spacing:.04em}}\
.kv th{{color:#8b93a7;font-weight:500;width:40%}}td.n{{text-align:right;font-family:Consolas,'JetBrains Mono',monospace}}\
.pill{{display:inline-block;padding:1px 10px;border-radius:10px;font-weight:600;font-size:12px}}\
.pass{{background:#0f3326;color:#34d399}}.warn{{background:#3a2c0c;color:#fbbf24}}.fail{{background:#3b1518;color:#f87171}}\
.score{{font-size:44px;font-weight:700;margin-right:16px}}.row{{display:flex;align-items:center}}\
.muted{{color:#8b93a7}}@media print{{body{{background:#fff;color:#000}}.card{{background:#fff;border-color:#ccc}}}}\
</style><main><h1>System health report</h1><p class=sub>{h} &middot; generated {g} by Procwell {v} (read-only)</p>",
        h = esc(&host),
        g = esc(&d.generated),
        v = env!("CARGO_PKG_VERSION"),
    );

    // Security + live usage
    o.push_str("<div class=grid><div class=card><h2>Security</h2>");
    match d.score {
        Some(s) => {
            let cls = if s >= 85 {
                "pass"
            } else if s >= 65 {
                "warn"
            } else {
                "fail"
            };
            let _ = write!(o, "<div class=row><span class=score>{s}</span><span class='pill {cls}'>{}</span></div>", grade(s));
            o.push_str("<table><thead><tr><th>Check</th><th>Result</th><th>Summary</th></tr></thead>");
            for c in &d.checks {
                let _ = write!(
                    o,
                    "<tr><td>{}</td><td><span class='pill {}'>{}</span></td><td>{}</td></tr>",
                    esc(c.title),
                    status_class(c.status),
                    c.status.label(),
                    esc(&c.summary)
                );
            }
            o.push_str("</table>");
        }
        None => o.push_str("<p class=muted>The security scan had not finished.</p>"),
    }
    o.push_str("</div><div class=card><h2>Current usage</h2>");
    let mut usage = vec![
        ("CPU".to_owned(), format!("{:.0}%", d.cpu)),
        ("Memory".to_owned(), format!("{} of {}", fmt_bytes(d.mem_used), fmt_bytes(d.mem_total))),
        ("Uptime".to_owned(), d.uptime.clone()),
    ];
    for disk in &d.disks {
        usage.push((format!("Drive {}", disk.mount), format!("{} free of {}", fmt_bytes(disk.free), fmt_bytes(disk.total))));
    }
    kv_table(&mut o, &usage);
    o.push_str("<h2 style='margin-top:16px'>Top consumers</h2><table><thead><tr><th>Process</th><th>PID</th><th style='text-align:right'>CPU</th><th style='text-align:right'>Memory</th></tr></thead>");
    let mut seen = std::collections::HashSet::new();
    for p in d.top_cpu.iter().chain(d.top_mem.iter()) {
        if seen.insert(p.pid) {
            let _ = write!(
                o,
                "<tr><td>{}</td><td class=n>{}</td><td class=n>{:.1}%</td><td class=n>{}</td></tr>",
                esc(&p.name),
                p.pid,
                p.cpu,
                fmt_bytes(p.mem_bytes)
            );
        }
    }
    o.push_str("</table></div></div>");

    // Inventory
    if let Some(inv) = &d.inventory {
        o.push_str("<h2 style='margin:24px 0 12px'>Hardware and OS inventory</h2><div class=grid>");
        for (title, rows) in
            [("System", &inv.system), ("Operating system", &inv.os), ("Processor", &inv.cpu), ("BIOS and motherboard", &inv.firmware)]
        {
            let _ = write!(o, "<div class=card><h2>{title}</h2>");
            kv_table(&mut o, rows);
            o.push_str("</div>");
        }
        o.push_str("</div><div class=card><h2>Memory</h2>");
        let _ = write!(
            o,
            "<p class=muted>{} installed{}</p>",
            fmt_bytes(inv.mem_total),
            inv.mem_slots.map_or(String::new(), |s| format!(", {} of {s} slots used", inv.memory.len()))
        );
        o.push_str("<table><thead><tr><th>Slot</th><th>Size</th><th>Speed</th><th>Manufacturer</th><th>Part</th></tr></thead>");
        for m in &inv.memory {
            let _ = write!(
                o,
                "<tr><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td></tr>",
                esc(&m.slot),
                fmt_bytes(m.capacity),
                m.speed_mhz.map_or("-".into(), |s| format!("{s} MT/s")),
                esc(&m.manufacturer),
                esc(&m.part)
            );
        }
        o.push_str("</table></div><div class=card><h2>Storage</h2><table><thead><tr><th>Model</th><th>Size</th><th>Type</th><th>Bus</th><th>Health</th></tr></thead>");
        for x in &inv.disks {
            let cls = match x.health.as_str() {
                "Healthy" => "pass",
                "Unknown" => "warn",
                "Warning" => "warn",
                _ => "fail",
            };
            let _ = write!(
                o,
                "<tr><td>{}</td><td>{:.0} GB</td><td>{}</td><td>{}</td><td><span class='pill {cls}'>{}</span></td></tr>",
                esc(&x.model),
                x.size as f64 / 1e9,
                esc(&x.media),
                esc(&x.bus),
                esc(&x.health)
            );
        }
        o.push_str(
            "</table></div><div class=card><h2>Graphics and network</h2><table><thead><tr><th>Device</th><th>Details</th></tr></thead>",
        );
        for g in &inv.gpus {
            let _ = write!(
                o,
                "<tr><td>{}</td><td>Driver {}{}</td></tr>",
                esc(&g.name),
                esc(&g.driver),
                if g.resolution.is_empty() { String::new() } else { format!(", {}", esc(&g.resolution)) }
            );
        }
        for n in &inv.nics {
            let _ = write!(
                o,
                "<tr><td>{}</td><td>MAC {} &middot; IP {} &middot; {}</td></tr>",
                esc(&n.name),
                esc(&n.mac),
                esc(&n.ips.join(", ")),
                if n.dhcp { "DHCP" } else { "static" }
            );
        }
        o.push_str("</table></div>");
    }

    // Patches
    if let Some(p) = &d.patches {
        let _ = write!(
            o,
            "<div class=card><h2>Installed updates ({})</h2><p class=muted>Newest install: {}{}</p><table><thead><tr><th>KB</th><th>Type</th><th>Installed</th><th>By</th></tr></thead>",
            p.list.len(),
            esc(p.last_install.as_deref().unwrap_or("unknown")),
            if p.pending_reboot { " &middot; <span class='pill warn'>Restart pending</span>" } else { "" }
        );
        for x in &p.list {
            let _ = write!(
                o,
                "<tr><td>{}</td><td>{}</td><td>{}</td><td>{}</td></tr>",
                esc(&x.kb),
                esc(&x.description),
                esc(&x.installed),
                esc(&x.installed_by)
            );
        }
        o.push_str("</table></div>");
    }

    // Software
    if let Some(sw) = &d.software {
        let _ = write!(o, "<div class=card><h2>Installed software ({})</h2><table><thead><tr><th>Name</th><th>Version</th><th>Publisher</th><th>Installed</th><th style='text-align:right'>Size</th></tr></thead>", sw.len());
        for p in sw {
            let _ = write!(
                o,
                "<tr><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td class=n>{}</td></tr>",
                esc(&p.name),
                esc(&p.version),
                esc(&p.publisher),
                esc(&p.installed),
                p.size_kb.map_or(String::new(), |k| fmt_bytes(k * 1024))
            );
        }
        o.push_str("</table></div>");
    }
    o.push_str("<p class=muted>This report was produced locally and was not sent anywhere.</p></main></html>\n");
    o
}

/// Quotes a CSV field. A value that starts with `=`, `+`, `-` or `@` (even after separator
/// spaces from `clip_text`) is prefixed with `'` so Excel and Sheets never run it as a formula.
/// Separators become spaces (never deleted), which also stops line-break tricks.
fn csv_field(s: &str) -> String {
    let s = clip_text(s, 10_000);
    let s = if s.trim_start().starts_with(['=', '+', '-', '@']) { format!("'{}", s.trim_start()) } else { s };
    format!("\"{}\"", s.replace('"', "\"\""))
}

pub fn build_csv(d: &ReportData) -> String {
    let mut rows: Vec<[String; 5]> = vec![["Section".into(), "Item".into(), "Value".into(), "Detail".into(), "Extra".into()]];
    let mut add = |a: &str, b: &str, c: &str, e: &str, f: &str| rows.push([a.into(), b.into(), c.into(), e.into(), f.into()]);
    add("Report", "Computer", &host(d), "", "");
    add("Report", "Generated", &d.generated, "", "");
    if let Some(s) = d.score {
        add("Security", "Score", &s.to_string(), grade(s), "");
    }
    for c in &d.checks {
        add("Security", c.title, c.status.label(), &c.summary, "");
    }
    add("Usage", "CPU", &format!("{:.0}%", d.cpu), "", "");
    add("Usage", "Memory", &fmt_bytes(d.mem_used), &fmt_bytes(d.mem_total), "");
    for p in d.top_cpu.iter().chain(d.top_mem.iter()) {
        add("Top consumers", &p.name, &format!("{:.1}%", p.cpu), &fmt_bytes(p.mem_bytes), &p.pid.to_string());
    }
    if let Some(inv) = &d.inventory {
        for (sec, list) in [("System", &inv.system), ("OS", &inv.os), ("CPU", &inv.cpu), ("Firmware", &inv.firmware)] {
            for (k, v) in list {
                add(sec, k, v, "", "");
            }
        }
        for m in &inv.memory {
            add("Memory", &m.slot, &fmt_bytes(m.capacity), &m.manufacturer, &m.part);
        }
        for x in &inv.disks {
            add("Disk", &x.model, &format!("{:.0} GB", x.size as f64 / 1e9), &x.media, &x.health);
        }
        for g in &inv.gpus {
            add("GPU", &g.name, &g.driver, &g.resolution, "");
        }
        for n in &inv.nics {
            add("Network", &n.name, &n.mac, &n.ips.join(" "), if n.dhcp { "DHCP" } else { "static" });
        }
    }
    if let Some(p) = &d.patches {
        for x in &p.list {
            add("Patch", &x.kb, &x.installed, &x.description, &x.installed_by);
        }
    }
    if let Some(sw) = &d.software {
        for p in sw {
            add("Software", &p.name, &p.version, &p.publisher, &p.installed);
        }
    }
    let mut out = String::from("\u{feff}"); // BOM so Excel reads UTF-8
    for r in rows {
        out.push_str(&r.iter().map(|f| csv_field(f)).collect::<Vec<_>>().join(","));
        out.push_str("\r\n");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::manage::{Patch, Patches, Program};

    const EVIL: &str = "<script>alert(1)</script><img src=x onerror=alert(2)>\"'`&";

    #[test]
    fn escaping() {
        assert_eq!(esc("<b>&\"'"), "&lt;b&gt;&amp;&quot;&#39;");
        assert_eq!(esc("a`b"), "a&#96;b");
        // Separators become spaces (never deleted / glued).
        assert_eq!(esc("exe\u{202E}gpj.txt\u{0}\r\n"), "exe gpj.txt   ");
        let e = esc(EVIL);
        assert!(!e.contains('<') && !e.contains('>') && !e.contains('"') && !e.contains('\''), "{e}");
    }

    #[test]
    fn csv_formula_injection() {
        assert_eq!(csv_field("=cmd|' /C calc'!A0"), "\"'=cmd|' /C calc'!A0\"");
        assert_eq!(csv_field("+1+1"), "\"'+1+1\"");
        assert_eq!(csv_field("-2+3"), "\"'-2+3\"");
        assert_eq!(csv_field("@SUM(A1)"), "\"'@SUM(A1)\"");
        assert_eq!(csv_field("  =HYPERLINK(\"http://evil\")"), "\"'=HYPERLINK(\"\"http://evil\"\")\"");
        assert_eq!(csv_field("\t=1+1"), "\"'=1+1\"", "tab becomes a space; formula is still neutralised");
        assert_eq!(csv_field("\r=1+1"), "\"'=1+1\"");
        assert_eq!(csv_field("a\"b"), "\"a\"\"b\"");
        assert_eq!(csv_field("line1\nline2"), "\"line1 line2\"");
        assert_eq!(csv_field("plain"), "\"plain\"");
    }

    fn evil_data() -> ReportData {
        let mut d = ReportData { generated: EVIL.into(), file_stamp: "20261201-1200".into(), ..ReportData::default() };
        d.software = Some(vec![Program {
            name: EVIL.into(),
            version: EVIL.into(),
            publisher: "=cmd|' /C calc'!A0".into(),
            installed: EVIL.into(),
            size_kb: Some(1),
            uninstall: None,
            scope: "Current user",
        }]);
        d.patches = Some(Patches {
            list: vec![Patch { kb: EVIL.into(), description: EVIL.into(), installed: EVIL.into(), installed_by: EVIL.into() }],
            last_install: Some(EVIL.into()),
            pending_reboot: false,
        });
        d.top_cpu = vec![ProcRow { pid: 4242, name: EVIL.into(), cpu: 1.0, mem_bytes: 1024, disk_bps: 0.0 }];
        d
    }

    #[test]
    fn html_report_never_contains_attacker_markup() {
        let html = build_html(&evil_data());
        // The only tags in the file are ours. Count `<script` and any `on...=` event attributes.
        assert!(!html.contains("<script"), "script tag leaked");
        assert!(!html.contains("<img"), "img tag leaked");
        // `onerror=alert` may appear only as inert text inside the escaped `&lt;img ...&gt;`.
        assert!(html.contains("&lt;img src=x onerror=alert(2)&gt;"));
        assert!(html.contains("&lt;script&gt;"));
        assert!(html.contains("Content-Security-Policy"));
        assert!(html.contains("default-src 'none'"));
        assert!(!html.contains("script-src"), "no script source is ever allowed");
    }

    #[test]
    fn csv_report_neutralises_formulas() {
        let csv = build_csv(&evil_data());
        assert!(csv.contains("\"'=cmd|"), "{csv}");
        for line in csv.lines().skip(1) {
            for f in line.split("\",\"") {
                let f = f.trim_start_matches('"');
                assert!(!f.starts_with(['=', '+', '@']), "unquoted formula: {f}");
            }
        }
    }

    #[test]
    fn files_are_created_safely() {
        let dir = std::env::temp_dir().join(format!("wt-report-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut d = evil_data();
        // A hostile stamp cannot escape the folder or add odd characters.
        d.file_stamp = "..\\..\\evil/../20261201".into();
        let a = write(&d, dir.clone()).unwrap();
        assert!(a.html.starts_with(&dir) && a.csv.starts_with(&dir));
        assert_eq!(a.html.file_name().unwrap().to_str().unwrap(), "system-report-20261201.html");
        // A second export never overwrites the first.
        let b = write(&d, dir.clone()).unwrap();
        assert_ne!(a.html, b.html);
        assert!(a.html.exists() && b.html.exists());
        // A pre-planted link is not followed.
        #[cfg(unix)]
        {
            let target = dir.join("victim.txt");
            std::fs::write(&target, "keep").unwrap();
            d.file_stamp = "777".into();
            std::os::unix::fs::symlink(&target, dir.join("system-report-777.html")).unwrap();
            let c = write(&d, dir.clone()).unwrap();
            assert_eq!(std::fs::read_to_string(&target).unwrap(), "keep");
            assert_ne!(c.html, dir.join("system-report-777.html"));
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
