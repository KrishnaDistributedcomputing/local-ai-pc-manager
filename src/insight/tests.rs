use super::*;
use crate::usage::{Agg, History, Minute};
use std::collections::VecDeque;

const GB: u64 = 1_073_741_824;
// 2026-12-02 00:00 UTC; the tests use a local offset of 0 so the hour is the UTC hour.
const DAY: i64 = 1_796_169_600;

fn row(pid: u32, name: &str, cpu: f32, mem_gb: f64) -> ProcRow {
    ProcRow { pid, name: name.to_owned(), cpu, mem_bytes: (mem_gb * GB as f64) as u64, disk_bps: 0.0 }
}

fn minute(t: i64, cpu: f32, ram: f32) -> Minute {
    Minute { t, n: 6, cpu: Agg { n: 6, avg: cpu, max: 100.0 }, ram: Agg { n: 6, avg: ram, max: ram }, ..Minute::default() }
}

/// `hours` hours from `start_hour` of day 0, one entry per minute, with the CPU given by `f(hour)`.
fn hist(start_hour: i64, hours: i64, f: impl Fn(i64) -> f32) -> History {
    let mut v = VecDeque::new();
    for m in 0..hours * 60 {
        let t = DAY + start_hour * 3600 + m * 60;
        v.push_back(minute(t, f(start_hour + m / 60), 80.0));
    }
    History::from_minutes(v)
}

#[test]
fn programs_are_added_together_by_name() {
    let rows = vec![
        row(1, "msedge.exe", 2.0, 0.4),
        row(2, "MsEdge.exe", 3.0, 1.2),
        row(3, "msedge.exe", 1.0, 0.1),
        row(4, "MsMpEng.exe", 11.0, 0.6),
        row(5, "svchost.exe", 0.1, 0.05),
        row(6, "procwell.exe", 1.0, 0.4),
    ];
    let g = groups(&rows, 6);
    let edge = g.iter().find(|x| x.name.eq_ignore_ascii_case("msedge.exe")).unwrap();
    assert_eq!(edge.count, 3);
    assert_eq!(edge.friendly_name, "Microsoft Edge");
    assert!((edge.cpu - 6.0).abs() < 1e-4);
    assert_eq!(edge.top_cpu_pid, 2);
    assert_eq!(edge.top_mem_pid, 2);
    assert!(g.iter().find(|x| x.name == "procwell.exe").unwrap().is_self);
    assert!(!edge.is_self);
    let c = top_cpu(&g, 3);
    assert_eq!(c.iter().map(|x| x.name.as_str()).collect::<Vec<_>>(), ["MsMpEng.exe", "msedge.exe", "procwell.exe"]);
    let m = top_mem(&g, 2);
    assert_eq!(m[0].name.to_ascii_lowercase(), "msedge.exe");
    assert_eq!(m.len(), 2);
    // a program at 0.1% is not "using" the CPU
    assert!(top_cpu(&g, 10).iter().all(|x| x.cpu >= 0.5));
}

#[test]
fn busy_minutes_and_the_busiest_hour_come_from_the_history() {
    // 3 quiet hours at 40%, then 2 hours pinned at 100% (16:00-17:59), as on the Dec 2 evening.
    let h = hist(13, 5, |hour| if hour >= 16 { 100.0 } else { 40.0 });
    let now = DAY + 18 * 3600 - 1;
    let b = h.busy(now, Range::Week, 0, Metric::Cpu, 90.0);
    assert_eq!((b.covered, b.over), (300, 120));
    assert!((b.share() - 40.0).abs() < 1e-3);
    let (hour, avg) = h.busiest_hour(now, Range::Week, 0, Metric::Cpu).unwrap();
    assert!(hour == 16 || hour == 17);
    assert!((avg - 100.0).abs() < 1e-3);
    // a local offset moves the hour
    let (hour, _) = h.busiest_hour(now, Range::Week, -5 * 3600, Metric::Cpu).unwrap();
    assert!(hour == 11 || hour == 12);
    // too few minutes in an hour: no trend
    let short = hist(10, 0, |_| 100.0);
    assert_eq!(short.busiest_hour(now, Range::Week, 0, Metric::Cpu), None);
    assert_eq!(Busy::default().share(), 0.0);
}

fn reading(h: &History, now: i64, m: Metric, level: f32) -> Reading {
    let st = h.stats(now, Range::Week, 0);
    Reading { busy: h.busy(now, Range::Week, 0, m, level), stat: st.stat(m), hour: h.busiest_hour(now, Range::Week, 0, m) }
}

#[test]
fn the_sentences_say_how_often_when_and_who() {
    let h = hist(13, 5, |hour| if hour >= 16 { 100.0 } else { 40.0 });
    let now = DAY + 18 * 3600 - 1;
    let edge = Group {
        name: "msedge.exe".into(),
        friendly_name: "Microsoft Edge".into(),
        cpu: 6.0,
        mem_bytes: 5 * GB,
        count: 39,
        top_cpu_pid: 2,
        top_mem_pid: 2,
        is_self: false,
    };
    let s = sentences(
        reading(&h, now, Metric::Cpu, CPU_BUSY_PCT),
        reading(&h, now, Metric::Ram, RAM_TIGHT_PCT),
        Some(&edge),
        Some(&edge),
        32 * GB,
    );
    let t = s.join("\n");
    assert!(t.contains("CPU: often busy. Above 90% 40% of the time over the last"), "{t}");
    assert!(t.contains("Busiest around 4 PM") || t.contains("Busiest around 5 PM"), "{t}");
    assert!(t.contains("Memory: usually high. Averages 80%."), "{t}");
    assert!(!t.contains("stays above"), "{t}");
    assert!(t.contains("Top CPU now: Microsoft Edge (39 processes, 6%)"), "{t}");
    assert!(t.contains("Top memory now: Microsoft Edge, 5.0 GB across 39 processes"), "{t}");
    assert!(!t.contains("this app"));
}

#[test]
fn memory_line_reads_naturally_when_often_tight() {
    let cpu = Reading { busy: Busy { covered: 100, over: 0 }, stat: None, hour: None };
    let ram = Reading {
        busy: Busy { covered: 200, over: 150 },
        stat: Some(crate::usage::Stat { avg: 89.0, peak: 95.0, minutes: 200 }),
        hour: None,
    };
    let t = sentences(cpu, ram, None, None, 32 * GB).join("\n");
    assert!(t.contains("Memory: usually high. Averages 89% and stays above 85% most of the time."), "{t}");
}

#[test]
fn a_calm_pc_gets_no_scary_sentences_and_a_short_history_gets_none() {
    let calm = hist(9, 3, |_| 20.0);
    let now = DAY + 12 * 3600 - 1;
    let g = Group {
        name: "x.exe".into(),
        friendly_name: "x".into(),
        cpu: 3.0,
        mem_bytes: GB,
        count: 1,
        top_cpu_pid: 1,
        top_mem_pid: 1,
        is_self: true,
    };
    let ram = Reading { busy: Busy { covered: 180, over: 0 }, stat: None, hour: None };
    let t = sentences(reading(&calm, now, Metric::Cpu, CPU_BUSY_PCT), ram, Some(&g), Some(&g), 16 * GB).join("\n");
    assert!(t.contains("CPU: rarely busy. Above 90% never over the last"), "{t}");
    assert!(!t.contains("Top CPU now"), "no cause for a problem that is not there: {t}");
    let tiny = hist(9, 0, |_| 100.0);
    let none = Reading { busy: Busy::default(), stat: None, hour: None };
    assert!(sentences(reading(&tiny, now, Metric::Cpu, 90.0), none, None, None, 0).is_empty());
    // our own program is named as such
    let busy = Reading { busy: Busy { covered: 100, over: 50 }, stat: None, hour: None };
    let t = sentences(busy, none, Some(&g), None, 0).join("\n");
    assert!(t.contains("x (this app)"), "{t}");
}

#[test]
fn small_helpers_read_naturally() {
    assert_eq!(hour_text(0), "12 AM");
    assert_eq!(hour_text(9), "9 AM");
    assert_eq!(hour_text(12), "12 PM");
    assert_eq!(hour_text(16), "4 PM");
    assert_eq!(hour_text(23), "11 PM");
    assert_eq!(span_text(35), "35 min");
    assert_eq!(span_text(320), "5 h 20 min");
    assert_eq!(span_text(1440 + 6 * 60), "1 day 6 h");
    assert_eq!(span_text(3 * 1440 + 60), "3 days 1 h");
    assert_eq!(friendly_process_name("msedge.exe"), "Microsoft Edge");
    assert_eq!(friendly_process_name("C:\\Path\\chrome.exe"), "Google Chrome");
    assert_eq!(friendly_process_name("Snipwell.exe"), "Snipwell");
    assert_eq!(span_days_decimal(320), "5 h 20 min");
    assert_eq!(span_days_decimal(300), "5 h 00 min");
    assert_eq!(span_days_decimal(6912), "4.8 days");
}

#[test]
fn the_real_file_format_gives_the_same_answer() {
    let mut lines = String::new();
    for m in 0..93 {
        lines.push_str(&format!("{},6,1000,1000,830,840,6,200,300,6,700,2600,4096\n", DAY + 21 * 3600 + m * 60));
    }
    let v: VecDeque<Minute> = lines.lines().filter_map(crate::usage::from_line).collect();
    assert_eq!(v.len(), 93);
    let h = History::from_minutes(v);
    let b = h.busy(DAY + 23 * 3600, Range::Week, 0, Metric::Cpu, CPU_BUSY_PCT);
    assert_eq!((b.covered, b.over), (93, 93));
}
