use super::*;

const T0: i64 = 1_800_000_000 - 1_800_000_000 % 86_400 + 12 * 3600; // 12:00 UTC on some day
const OFF: i64 = -5 * 3600;

fn s(cpu: f32, ram: f32, gpu: Option<f32>, vram: Option<f32>) -> Sample {
    Sample { cpu, ram, gpu, vram_mb: vram, vram_total_mb: vram.map(|_| 8192.0), batt: None }
}

/// A reading every 10 s for `minutes` minutes starting at `t`.
fn feed(h: &mut History, t: i64, minutes: i64, f: impl Fn(i64) -> Sample) -> Vec<Minute> {
    let mut done = Vec::new();
    for i in 0..minutes * 6 {
        if let Some(m) = h.push(t + i * 10, f(i)) {
            done.push(m);
        }
    }
    done
}

#[test]
fn a_minute_is_the_average_and_peak_of_its_readings() {
    let mut h = History::default();
    let vals = [10.0, 20.0, 30.0, 40.0, 50.0, 60.0];
    for (i, v) in vals.iter().enumerate() {
        assert!(h.push(T0 + i as i64 * 10, s(*v, 50.0, Some(*v / 2.0), Some(1000.0 + *v))).is_none());
    }
    let done = h.push(T0 + 60, s(0.0, 0.0, None, None)).expect("the minute ended");
    assert_eq!(done.t, T0);
    assert_eq!(done.n, 6);
    assert!((done.cpu.avg - 35.0).abs() < 0.01 && done.cpu.max == 60.0);
    assert!((done.gpu.avg - 17.5).abs() < 0.01 && done.gpu.max == 30.0);
    assert!((done.vram.avg - 1035.0).abs() < 0.01 && done.vram.max == 1060.0);
    assert_eq!(done.vram_total, 8192);
}

#[test]
fn a_missing_gpu_gives_no_gpu_figures_rather_than_zeros() {
    let mut h = History::default();
    feed(&mut h, T0, 10, |_| s(20.0, 40.0, None, None));
    let st = h.stats(T0 + 610, Range::LastHour, OFF);
    assert!(st.cpu.is_some() && st.ram.is_some());
    assert!(st.gpu.is_none() && st.vram.is_none(), "no NVIDIA reading means no GPU numbers");
    let pts = h.series(T0 + 610, Range::LastHour, OFF);
    assert!(pts.iter().all(|p| p.gpu.is_none()));
}

#[test]
fn averages_are_weighted_by_readings_and_peaks_are_the_largest() {
    let mut h = History::default();
    // 10 minutes at 10 %, then 30 minutes at 50 %, with a single 100 % spike
    feed(&mut h, T0, 10, |_| s(10.0, 30.0, Some(5.0), Some(1000.0)));
    feed(&mut h, T0 + 600, 30, |i| s(if i == 40 { 100.0 } else { 50.0 }, 60.0, Some(95.0), Some(6000.0)));
    let now = T0 + 40 * 60 + 5;
    let st = h.stats(now, Range::LastHour, OFF);
    assert_eq!(st.covered, 40);
    let cpu = st.cpu.unwrap();
    assert!((cpu.avg - (10.0 * 60.0 + 50.0 * 179.0 + 100.0) / 240.0).abs() < 0.1, "{}", cpu.avg);
    assert_eq!(cpu.peak, 100.0);
    assert!((st.gpu.unwrap().avg - (5.0 * 60.0 + 95.0 * 180.0) / 240.0).abs() < 0.1);
    assert_eq!(st.vram.unwrap().peak, 6000.0);
    assert_eq!(st.vram_total_mb, 8192);
}

#[test]
fn ranges_include_only_their_own_minutes() {
    let mut h = History::default();
    // local midnight in UTC-5 is 05:00 UTC; T0 is 12:00 UTC = 07:00 local
    let midnight = Range::Today.start(T0, OFF);
    assert_eq!(midnight, T0 - 7 * 3600);
    feed(&mut h, midnight - 3600, 60, |_| s(80.0, 80.0, None, None)); // yesterday evening, 80 %
    feed(&mut h, midnight + 60, 60, |_| s(20.0, 40.0, None, None)); // this morning, 20 %
    let now = midnight + 3700;
    let today = h.stats(now, Range::Today, OFF);
    assert!((today.cpu.unwrap().avg - 20.0).abs() < 0.5, "yesterday's minutes are not in Today");
    let hour = h.stats(now, Range::LastHour, OFF);
    assert!((hour.cpu.unwrap().avg - 20.0).abs() < 0.5);
    let week = h.stats(now, Range::Week, OFF);
    assert!(week.cpu.unwrap().avg > 40.0 && week.cpu.unwrap().avg < 60.0, "the week has both");
    assert_eq!(week.covered, 120);
}

#[test]
fn collecting_until_enough_minutes() {
    let mut h = History::default();
    feed(&mut h, T0, 3, |_| s(20.0, 40.0, None, None));
    let st = h.stats(T0 + 185, Range::LastHour, OFF);
    assert_eq!(st.covered, 3);
    assert!(!st.ready());
    assert_eq!(collecting_text(st.covered), "collecting… (3 minutes so far)");
    assert_eq!(collecting_text(1), "collecting… (1 minute so far)");
    feed(&mut h, T0 + 180, 3, |_| s(20.0, 40.0, None, None));
    assert!(h.stats(T0 + 365, Range::LastHour, OFF).ready());
    assert_eq!(covered_text(42), "42 minutes of data");
    assert_eq!(covered_text(200), "3 h 20 min of data");
}

#[test]
fn rollover_prunes_after_seven_days() {
    let mut h = History::default();
    feed(&mut h, T0, 5, |_| s(10.0, 10.0, None, None));
    feed(&mut h, T0 + 3 * 86_400, 5, |_| s(30.0, 30.0, None, None));
    let now = T0 + 3 * 86_400 + 400;
    assert_eq!(h.prune(now), 0, "everything is within 7 days");
    let later = T0 + 7 * 86_400 + 120;
    let gone = h.prune(later);
    assert_eq!(gone, 3, "three of the first batch are older than 7 days");
    assert!(h.minutes.front().unwrap().t >= T0 + 180);
    let st = h.stats(later, Range::Week, OFF);
    let avg = st.cpu.unwrap().avg;
    assert!(avg > 20.0 && avg < 30.0, "the two remaining 10 % minutes still count: {avg}");
}

#[test]
fn a_clock_that_jumps_back_does_not_duplicate_or_reorder_minutes() {
    let mut h = History::default();
    feed(&mut h, T0, 3, |_| s(10.0, 10.0, None, None));
    h.push(T0 - 3600, s(99.0, 99.0, None, None));
    h.push(T0 - 3590, s(99.0, 99.0, None, None));
    h.push(T0 + 400, s(10.0, 10.0, None, None));
    let ts: Vec<i64> = h.minutes.iter().map(|m| m.t).collect();
    assert!(ts.windows(2).all(|w| w[0] < w[1]), "{ts:?}");
}

#[test]
fn series_has_one_point_per_bucket_with_gaps() {
    let mut h = History::default();
    feed(&mut h, T0, 10, |_| s(40.0, 50.0, Some(60.0), Some(2048.0)));
    feed(&mut h, T0 + 1200, 10, |_| s(80.0, 50.0, None, None));
    let now = T0 + 1800;
    let pts = h.series(now, Range::LastHour, OFF);
    assert_eq!(pts.len() as i64, (now - (now - 3600).div_euclid(60) * 60) / 60 + 1);
    let at = |t: i64| pts.iter().find(|p| p.t == t).unwrap();
    assert_eq!(at(T0 + 120).cpu, Some(40.0));
    assert_eq!(at(T0 + 900).cpu, None, "nothing was measured then");
    assert_eq!(at(T0 + 1320).cpu, Some(80.0));
    assert_eq!(at(T0 + 1320).gpu, None);
    let week = h.series(now, Range::Week, OFF);
    assert!(week.len() <= 169 && week.iter().filter(|p| p.cpu.is_some()).count() <= 2);
}

#[test]
fn out_of_range_readings_are_clamped() {
    let mut h = History::default();
    h.push(T0, s(f32::NAN, 250.0, Some(-5.0), Some(f32::INFINITY)));
    let m = h.stats(T0, Range::LastHour, OFF);
    assert_eq!(m.cpu.unwrap().avg, 0.0);
    assert_eq!(m.ram.unwrap().avg, 100.0);
    assert_eq!(m.gpu.unwrap().avg, 0.0);
}

#[test]
fn file_roundtrip_prune_and_damage() {
    let dir = std::env::temp_dir().join(format!("wt-usage-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let path = dir.join("usage-history").join("minutes.csv");
    let mut h = History::default();
    let mut written = 0;
    // 3 days old, 1 day old and fresh minutes, all appended the way the app does
    for base in [T0 - 8 * 86_400, T0 - 86_400, T0] {
        for m in feed(&mut h, base, 4, |i| s(10.0 + i as f32, 50.0, Some(30.0), Some(1500.0))) {
            append_line(&path, &m).unwrap();
            written += 1;
        }
    }
    assert!(written >= 9);
    let now = T0 + 600;
    let (read, dirty) = read_file(&path, now);
    assert!(dirty, "the 8-day-old lines are dropped");
    assert!(read.iter().all(|m| now - m.t < KEEP_SECS));
    assert!(read.len() < written);
    write_file(&path, &read).unwrap();
    let (again, dirty2) = read_file(&path, now);
    assert!(!dirty2 && again.len() == read.len());
    // the file is small: well under 100 bytes a minute
    assert!(std::fs::metadata(&path).unwrap().len() < 100 * read.len() as u64 + 400);
    // a line round-trips to one decimal
    let m = read.back().unwrap();
    let back = from_line(&to_line(m)).unwrap();
    assert_eq!(back.t, m.t);
    assert!((back.cpu.avg - m.cpu.avg).abs() <= 0.05 && (back.gpu.avg - m.gpu.avg).abs() <= 0.05);
    // damage: garbage and impossible numbers are skipped, good lines survive
    let mut text = std::fs::read_to_string(&path).unwrap();
    text.push_str("garbage\n1,2,3\n1799999940,6,5000,5000,0,0,0,0,0,0,0,0,0\n1799999940,0,0,0,0,0,0,0,0,0,0,0,0\n");
    std::fs::write(&path, text).unwrap();
    let (survivors, dirty3) = read_file(&path, now);
    assert!(dirty3 && survivors.len() == read.len());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn an_oversized_or_missing_file_is_safe() {
    let dir = std::env::temp_dir().join(format!("wt-usage-big-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    assert_eq!(read_file(&dir.join("nope.csv"), T0), (VecDeque::new(), false));
    let big = dir.join("big.csv");
    std::fs::write(&big, vec![b'1'; (MAX_FILE_BYTES + 1) as usize]).unwrap();
    let (m, dirty) = read_file(&big, T0);
    assert!(m.is_empty() && dirty);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_week_of_minutes_fits_in_a_small_file() {
    let m = Minute {
        t: T0,
        n: 6,
        cpu: Agg { n: 6, avg: 99.9, max: 100.0 },
        ram: Agg { n: 6, avg: 99.9, max: 100.0 },
        gpu: Agg { n: 6, avg: 99.9, max: 100.0 },
        vram: Agg { n: 6, avg: 24000.0, max: 24500.0 },
        vram_total: 24576,
        batt: crate::battery::Agg::default(),
    };
    let per_minute = to_line(&m).len() as u64 + 1;
    assert!(per_minute <= 70, "{per_minute}");
    assert!(per_minute * 10_080 < 720_000, "a full week is well under a megabyte");
    // with a battery the line is longer, but a week is still well under 1 MB
    let with = Minute { batt: crate::battery::Agg { n: 6, pct: 100.0, ac_n: 6, dis_n: 6, dis_w: 99.9, chg_n: 6 }, ..m };
    let per_minute = to_line(&with).len() as u64 + 1;
    assert!(per_minute <= 100, "{per_minute}");
    assert!(per_minute * 10_080 < 1_000_000, "a full week with a battery is under a megabyte");
}

#[test]
fn demo_history_is_a_full_week_and_never_reaches_the_file() {
    let m = demo_minutes(T0);
    assert!(m.len() > 3000);
    assert!(m.iter().all(|x| T0 - x.t <= KEEP_SECS));
}

// ---- battery fields (v0.9.8): the file format stays readable both ways

fn batt_min(t: i64) -> Minute {
    Minute {
        t,
        n: 6,
        cpu: Agg { n: 6, avg: 10.0, max: 20.0 },
        ram: Agg { n: 6, avg: 50.0, max: 51.0 },
        batt: crate::battery::Agg { n: 6, pct: 78.5, ac_n: 0, dis_n: 6, dis_w: 7.4, chg_n: 0 },
        ..Minute::default()
    }
}

#[test]
fn a_version_1_line_without_battery_fields_still_reads() {
    // exactly what v0.9.7 wrote
    let line = format!("{T0},6,100,200,500,510,0,0,0,0,0,0,0");
    let m = from_line(&line).expect("v1 line");
    assert_eq!(m.batt, crate::battery::Agg::default());
    assert_eq!(m.cpu.avg, 10.0);
    assert_eq!(to_line(&m), line, "a PC without a battery writes the old format unchanged");
}

#[test]
fn a_minute_with_a_battery_round_trips() {
    let m = batt_min(T0);
    let line = to_line(&m);
    assert_eq!(line.split(',').count(), 19);
    let back = from_line(&line).expect("v2 line");
    assert_eq!(back.batt, m.batt);
    assert_eq!(back.t, T0);
}

#[test]
fn damaged_battery_fields_refuse_the_whole_line() {
    let ok = to_line(&batt_min(T0));
    assert!(from_line(&ok).is_some());
    let cut: Vec<&str> = ok.split(',').collect();
    // a half-written tail (14..=18 fields)
    for n in 14..19 {
        assert!(from_line(&cut[..n].join(",")).is_none(), "{n} fields");
    }
    // more AC readings than readings
    let mut bad = cut.clone();
    bad[15] = "9";
    assert!(from_line(&bad.join(",")).is_none());
    // charge above 100%
    let mut bad = cut.clone();
    bad[14] = "1001";
    assert!(from_line(&bad.join(",")).is_none());
    // a nonsense power
    let mut bad = cut;
    bad[17] = "99999";
    assert!(from_line(&bad.join(",")).is_none());
}

#[test]
fn old_and_new_lines_can_share_one_file() {
    let dir = std::env::temp_dir().join(format!("wt-usage-batt-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);
    let path = dir.join("minutes.csv");
    let old = format!("{},6,100,200,500,510,0,0,0,0,0,0,0", T0);
    let new = to_line(&batt_min(T0 + 60));
    std::fs::write(&path, format!("# header\n{old}\n{new}\n")).unwrap();
    let (mins, rewrite) = read_file(&path, T0 + 3600);
    assert_eq!(mins.len(), 2);
    assert!(!rewrite);
    assert_eq!(mins[0].batt.n, 0);
    assert_eq!(mins[1].batt.n, 6);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn readings_fold_into_the_minute_with_a_battery() {
    let mut h = History::default();
    let b = |pct: f32, ac: bool, chg: bool, dis: bool, w: f32| Sample {
        batt: Some(crate::battery::Sample { percent: pct, on_ac: ac, charging: chg, discharging: dis, watts: w }),
        ..s(10.0, 50.0, None, None)
    };
    for i in 0..6 {
        h.push(T0 + i * 10, b(80.0 - i as f32, false, false, true, 6.0));
    }
    let done = h.push(T0 + 60, b(70.0, true, true, false, 0.0)).expect("minute ended");
    assert_eq!(done.batt.n, 6);
    assert_eq!(done.batt.dis_n, 6);
    assert!((done.batt.dis_w - 6.0).abs() < 1e-4);
    assert!((done.batt.pct - 77.5).abs() < 1e-3);
    assert_eq!(done.batt.ac_n, 0);
    // a PC without a battery has no battery numbers at all
    let mut h = History::default();
    h.push(T0, s(1.0, 2.0, None, None));
    let m = h.push(T0 + 60, s(1.0, 2.0, None, None)).unwrap();
    assert_eq!(m.batt.n, 0);
}
