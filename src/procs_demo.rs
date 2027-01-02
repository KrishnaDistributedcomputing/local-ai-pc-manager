//! Synthetic system data for the Linux preview build (`TOOLBOX_DEMO=1`), used to render screenshots.

#![forbid(unsafe_code)]
use std::sync::atomic::{AtomicU32, Ordering};

use super::{DiskRow, NicRow, ProcRow, Sample, Stats, HISTORY_SECS};

static TICK: AtomicU32 = AtomicU32::new(0);

pub fn enabled() -> bool {
    std::env::var_os("TOOLBOX_DEMO").is_some()
}

pub fn seed(s: &mut Stats) {
    for _ in 0..30 {
        fill(s);
    }
}

const GB: u64 = 1_073_741_824;
const MB: u64 = 1_048_576;

/// (name, pid, cpu %, memory MB, disk KB/s)
const PROCS: &[(&str, u32, f32, u64, f64)] = &[
    ("chrome.exe", 14212, 22.0, 2980, 420.0),
    ("Code.exe", 9832, 9.5, 1540, 180.0),
    ("msedge.exe", 7120, 6.8, 920, 60.0),
    ("Teams.exe", 11344, 5.4, 860, 35.0),
    ("OneDrive.exe", 6208, 1.9, 310, 940.0),
    ("explorer.exe", 4120, 1.6, 240, 12.0),
    ("Slack.exe", 12480, 1.5, 480, 8.0),
    ("Spotify.exe", 8864, 1.2, 390, 4.0),
    ("dwm.exe", 1204, 1.1, 180, 0.0),
    ("svchost.exe", 1560, 0.9, 120, 22.0),
    ("MsMpEng.exe", 3012, 0.8, 410, 260.0),
    ("SearchHost.exe", 5420, 0.5, 260, 3.0),
    ("Discord.exe", 10056, 0.5, 540, 6.0),
    ("WindowsTerminal.exe", 13320, 0.4, 150, 2.0),
    ("powershell.exe", 13988, 0.2, 90, 1.0),
    ("node.exe", 15240, 0.9, 330, 40.0),
    ("Dropbox.exe", 7704, 0.3, 210, 15.0),
    ("RuntimeBroker.exe", 6644, 0.2, 75, 0.0),
    ("ctfmon.exe", 6020, 0.1, 22, 0.0),
    ("sihost.exe", 3712, 0.1, 38, 0.0),
    ("taskhostw.exe", 3920, 0.1, 31, 0.0),
    ("System", 4, 0.3, 14, 5.0),
    ("csrss.exe", 880, 0.1, 9, 0.0),
    ("lsass.exe", 1012, 0.1, 31, 0.0),
    ("services.exe", 996, 0.0, 18, 0.0),
    ("winlogon.exe", 960, 0.0, 14, 0.0),
    ("spoolsv.exe", 2620, 0.0, 26, 0.0),
    ("conhost.exe", 14004, 0.0, 12, 0.0),
];

pub fn fill(s: &mut Stats) {
    let k = TICK.fetch_add(1, Ordering::Relaxed);
    let t = k as f32 * 2.0;
    let wave = |period: f32, phase: f32| ((t / period + phase).sin() * 0.5 + 0.5).clamp(0.0, 1.0);

    s.cpu_brand = "Intel(R) Core(TM) i7-12700H".to_owned();
    s.rows = PROCS
        .iter()
        .map(|&(name, pid, cpu, mem, disk)| {
            // Chrome stays above the default alert thresholds so the alerts list has content.
            let cpu = if name == "chrome.exe" { 54.0 + 3.0 * (t / 6.0).sin() } else { cpu * (0.75 + 0.5 * wave(9.0, pid as f32)) };
            ProcRow {
                pid,
                name: name.to_owned(),
                cpu,
                mem_bytes: mem * MB + (wave(20.0, pid as f32) * 8.0 * MB as f32) as u64,
                disk_bps: disk * 1024.0 * f64::from(0.6 + 0.8 * wave(7.0, pid as f32)),
            }
        })
        .collect();
    // Made-up parent/child links so the process tree has something to show in the preview.
    s.parents = [
        (14212, 4120),
        (9832, 4120),
        (7120, 4120),
        (11344, 4120),
        (6208, 4120),
        (12480, 4120),
        (8864, 4120),
        (10056, 4120),
        (13320, 4120),
        (13988, 13320),
        (15240, 13988),
        (14004, 13988),
        (7704, 4120),
        (5420, 1560),
        (6644, 1560),
        (2620, 996),
        (1560, 996),
        (3012, 996),
        (4120, 960),
        (1204, 960),
        (6020, 1560),
        (3712, 1560),
        (3920, 1560),
        (996, 880),
        (960, 880),
        (1012, 880),
    ]
    .into_iter()
    .collect();
    // FILETIME-scale creation times (100-ns ticks): parents before children so verified links stay intact.
    let base = 1_700_000_000u64 * 10_000_000;
    s.started = s.rows.iter().map(|r| (r.pid, base + u64::from(r.pid) * 10_000_000)).collect();
    for (&child, &parent) in &s.parents {
        if let (Some(cs), Some(ps)) = (s.started.get(&child).copied(), s.started.get(&parent).copied()) {
            if cs < ps {
                s.started.insert(child, ps + 1);
            }
        }
    }
    s.total_cpu = (s.rows.iter().map(|r| r.cpu).sum::<f32>() + 6.0).min(99.0);
    s.cpu_ready = true;
    s.cpu_brand_ready = true;
    s.disks_ready = true;
    s.net_ready = true;
    s.per_core = (0..14).map(|i| (s.total_cpu * (0.55 + 0.9 * wave(5.0 + i as f32, i as f32 * 1.3))).clamp(2.0, 100.0)).collect();
    s.mem_total = 32 * GB;
    s.mem_used = (14.6 * GB as f32 + wave(30.0, 0.0) * 0.6 * GB as f32) as u64;
    s.swap_total = 6 * GB;
    s.swap_used = (2.2 * GB as f32 + wave(40.0, 1.0) * 0.2 * GB as f32) as u64;
    s.uptime_secs = 3 * 86_400 + 4 * 3_600 + 12 * 60 + u64::from(k) * 2;

    let sizes = [(r"C:\", 953_u64, 0.71_f32), (r"D:\", 1863, 0.38)];
    s.disk_rows = sizes
        .iter()
        .map(|&(mount, gb, frac)| {
            let total = gb * GB;
            let used = (total as f32 * frac) as u64;
            DiskRow { mount: mount.to_owned(), used, free: total - used, total }
        })
        .collect();
    let disk_read = (3.2 + 14.0 * wave(11.0, 0.5)) * MB as f64 as f32;
    let disk_write = (1.4 + 6.0 * wave(8.0, 2.0)) * MB as f64 as f32;
    s.disk_read_bps = f64::from(disk_read);
    s.disk_write_bps = f64::from(disk_write);

    let down = f64::from(0.4 + 6.5 * wave(13.0, 0.2) * wave(3.0, 1.0)) * MB as f64;
    let up = f64::from(0.08 + 1.1 * wave(9.0, 2.2)) * MB as f64;
    s.nic_rows = vec![
        NicRow { name: "Ethernet".to_owned(), down_bps: down, up_bps: up },
        NicRow { name: "Wi-Fi".to_owned(), down_bps: 1_800.0, up_bps: 600.0 },
    ];
    s.net_down_bps = down + 1_800.0;
    s.net_up_bps = up + 600.0;

    s.history.push_back(Sample {
        t,
        cpu: s.total_cpu,
        mem: s.mem_used,
        swap: s.swap_used,
        net_down: s.net_down_bps,
        net_up: s.net_up_bps,
        disk_io: s.disk_read_bps + s.disk_write_bps,
    });
    while s.history.front().is_some_and(|f| t - f.t > HISTORY_SECS) {
        s.history.pop_front();
    }
}
