use super::*;
use crate::usage::{Agg as UAgg, Minute};

/// The real values read from a Surface Laptop Studio (on AC, 78.5%).
fn surface_on_ac() -> Raw {
    demo_raw("ac")
}

fn mins_from(f: impl Fn(i64) -> Agg, count: i64) -> Vec<Minute> {
    (0..count).map(|i| Minute { t: 1_800_000_000 + i * 60, n: 6, batt: f(i), ..Minute::default() }).collect()
}

fn dis(pct: f32, w: f32) -> Agg {
    Agg { n: 6, pct, ac_n: 0, dis_n: 6, dis_w: w, chg_n: 0 }
}

fn chg(pct: f32) -> Agg {
    Agg { n: 6, pct, ac_n: 6, dis_n: 0, dis_w: 0.0, chg_n: 6 }
}

fn ac(pct: f32) -> Agg {
    Agg { n: 6, pct, ac_n: 6, dis_n: 0, dis_w: 0.0, chg_n: 0 }
}

// ---- parsing and decoding

#[test]
fn real_surface_values_become_a_reading() {
    let r = reading(&surface_on_ac()).expect("battery");
    assert!((r.percent - 78.5).abs() < 0.1, "{}", r.percent);
    assert_eq!(r.state, State::PluggedIn);
    assert_eq!(r.on_ac, Some(true));
    assert_eq!(r.cycles, Some(663));
    assert_eq!(r.chemistry, "Lithium-ion");
    assert_eq!(r.manufacturer, "SMP");
    assert_eq!(r.name, "SurfaceBattery");
    assert!((r.design_wh.unwrap() - 56.31).abs() < 0.001);
    assert!((r.full_wh.unwrap() - 40.17).abs() < 0.001);
    assert!((r.voltage_v.unwrap() - 12.236).abs() < 0.001);
    assert_eq!(r.secs, None, "no time estimate on AC");
    assert_eq!(r.time_text(), "");
}

#[test]
fn chemistry_is_decoded_from_the_packed_ascii() {
    assert_eq!(chemistry_name(Some(1_313_818_956), None), "Lithium-ion"); // "LION" read as a number by WMI
    assert_eq!(chemistry_name(Some(u64::from(u32::from_le_bytes(*b"LiP\0"))), None), "Lithium polymer");
    assert_eq!(chemistry_name(Some(u64::from(u32::from_le_bytes(*b"NiMH"))), None), "Nickel metal hydride");
    assert_eq!(chemistry_name(Some(u64::from(u32::from_le_bytes(*b"ABCD"))), None), "ABCD");
    // not printable: fall back to the WMI number, then to nothing
    assert_eq!(chemistry_name(Some(0x0102_0304), Some(6)), "Lithium-ion");
    assert_eq!(chemistry_name(None, Some(8)), "Lithium polymer");
    assert_eq!(chemistry_name(None, Some(2)), "");
    assert_eq!(chemistry_name(Some(0), None), "");
    assert_eq!(chemistry_name(Some(u64::MAX), None), "");
}

#[test]
fn power_mode_comes_from_the_overlay_or_the_plan() {
    assert_eq!(power_mode_from(None, Some("381b4222-f694-41f0-9685-ff5bb260df2e")), PowerMode::Balanced);
    assert_eq!(power_mode_from(None, None), PowerMode::Balanced);
    assert_eq!(power_mode_from(Some("961CC777-2547-4F9D-8174-7D86181B8A7A"), None), PowerMode::BestEfficiency);
    assert_eq!(power_mode_from(Some("{ded574b5-45a0-4f42-8737-46345c09c238}"), None), PowerMode::BestPerformance);
    assert_eq!(power_mode_from(Some("3af9b8d9-7c97-431d-ad78-34a8bfea439f"), None), PowerMode::BetterPerformance);
    assert_eq!(power_mode_from(Some("00000000-0000-0000-0000-000000000000"), None), PowerMode::Balanced);
    assert_eq!(power_mode_from(Some(""), Some("8c5e7fda-e8bf-4a96-9a85-a6e23a8c635c")), PowerMode::BestPerformance);
    assert_eq!(power_mode_from(Some("not a guid"), None), PowerMode::Unknown);
    assert_eq!(power_mode_from(None, Some("a1841308-3541-4fab-bc81-f71556f20b4a")), PowerMode::BestEfficiency);
}

#[test]
fn discharging_gives_rate_and_time_left() {
    let r = reading(&demo_raw("discharging")).unwrap();
    assert_eq!(r.state, State::Discharging);
    assert!((r.watts - 7.4).abs() < 1e-4);
    // 24.9 Wh at 7.4 W is 3.36 h
    let secs = r.secs.unwrap();
    assert!((12_000..12_200).contains(&secs), "{secs}");
    assert_eq!(r.time_text(), "3 h 22 min left");
    assert_eq!(r.rate_text(), "Using 7.4 W");
}

#[test]
fn charging_gives_time_to_full() {
    let r = reading(&demo_raw("charging")).unwrap();
    assert_eq!(r.state, State::Charging);
    assert!((r.watts - 31.4).abs() < 1e-4);
    // (40.17 - 21.3) Wh at 31.4 W is 36 min
    assert_eq!(r.time_text(), "36 min to full");
    assert_eq!(r.rate_text(), "Charging at 31.4 W");
}

#[test]
fn windows_unknown_markers_are_not_shown_as_values() {
    let mut raw = demo_raw("discharging");
    raw.discharge_rate_mw = Some(0x8000_0000); // BATTERY_UNKNOWN_RATE
    raw.sys_secs_left = Some(u64::from(u32::MAX));
    let r = reading(&raw).unwrap();
    assert_eq!(r.watts, 0.0);
    assert_eq!(r.secs, None);
    assert_eq!(r.time_text(), "time left not known yet");
    // Windows' own estimate is used when the rate is missing
    raw.sys_secs_left = Some(5400);
    assert_eq!(reading(&raw).unwrap().secs, Some(5400));
    // a tiny rate gives an absurd time: not shown
    let mut raw = demo_raw("discharging");
    raw.discharge_rate_mw = Some(100);
    assert_eq!(reading(&raw).unwrap().secs, None);
}

#[test]
fn percent_falls_back_to_windows_and_nonsense_is_dropped() {
    let mut raw = Raw { sys_percent: Some(54), sys_ac: Some(false), ..Raw::default() };
    let r = reading(&raw).unwrap();
    assert_eq!(r.percent, 54.0);
    assert_eq!(r.state, State::Discharging);
    assert_eq!(r.health_pct, None);
    raw.sys_percent = Some(255); // unknown
    assert!(reading(&raw).is_none());
    let raw = Raw { remaining_mwh: Some(u64::from(u32::MAX)), full_mwh: Some(40_170), sys_percent: Some(60), ..Raw::default() };
    assert_eq!(reading(&raw).map(|r| r.percent), Some(60.0), "an impossible remaining capacity falls back to Windows' percent");
}

#[test]
fn full_on_ac_is_fully_charged() {
    let mut raw = surface_on_ac();
    raw.remaining_mwh = Some(40_170);
    assert_eq!(reading(&raw).unwrap().state, State::Full);
}

// ---- no battery

#[test]
fn no_battery_is_a_clean_none() {
    assert!(reading(&demo_raw("none")).is_none());
    assert!(reading(&Raw { no_battery: true, sys_percent: Some(80), ..Raw::default() }).is_none());
    assert!(reading(&Raw::default()).is_none(), "nothing read at all");
}

// ---- health and wear

#[test]
fn health_and_wear_math() {
    let (h, w) = health_wear(Some(40.17), Some(56.31)).unwrap();
    assert!((h - 71.34).abs() < 0.01, "{h}");
    assert!((w - 28.66).abs() < 0.01, "{w}");
    assert!((h + w - 100.0).abs() < 1e-4);
    // a new pack can read above its label: capped at 100, wear 0
    assert_eq!(health_wear(Some(57.0), Some(56.0)), Some((100.0, 0.0)));
    assert_eq!(health_wear(None, Some(56.0)), None);
    assert_eq!(health_wear(Some(40.0), Some(0.0)), None);
    assert_eq!(health_wear(Some(0.0), Some(50.0)), None);
}

#[test]
fn verdicts_and_the_health_sentence() {
    assert_eq!(Verdict::of(95.0), Verdict::Good);
    assert_eq!(Verdict::of(80.0), Verdict::Good);
    assert_eq!(Verdict::of(75.0), Verdict::Fair);
    assert_eq!(Verdict::of(70.0), Verdict::Fair);
    assert_eq!(Verdict::of(69.9), Verdict::Worn);
    // 87% after 300 cycles: expected 88%
    assert_eq!(health_sentence(87.0, Some(300)), "Battery health 87% — normal for 300 cycles.");
    assert!(health_sentence(98.0, Some(300)).contains("better than typical"));
    let low = health_sentence(60.0, Some(200));
    assert!(low.contains("lower than typical"), "{low}");
    assert!(health_sentence(71.3, Some(663)).contains("normal for 663 cycles"));
    assert!(health_sentence(90.0, None).contains("cycle count not reported"));
}

// ---- history statistics

#[test]
fn drain_statistics_from_minutes() {
    // 60 minutes on battery at 6 W losing 15% in the hour
    let m = mins_from(|i| dis(90.0 - i as f32 * 0.25, 6.0), 60);
    let st = stats(&m, Some(40.0));
    assert_eq!(st.covered, 60);
    assert_eq!(st.on_battery_min, 60);
    assert!((st.avg_drain_w.unwrap() - 6.0).abs() < 1e-3);
    let pph = st.drain_pct_per_hour.unwrap();
    assert!((pph - 15.0).abs() < 0.1, "{pph}"); // 0.25% a minute
    assert!((st.typical_runtime_h.unwrap() - 100.0 / pph).abs() < 1e-3);
    assert_eq!(st.charge_sessions, 0);
    assert_eq!(st.min_pct.map(|p| p.round()), Some(75.0));
}

#[test]
fn too_little_battery_time_gives_no_averages() {
    let st = stats(&mins_from(|i| dis(90.0 - i as f32, 6.0), 5), Some(40.0));
    assert_eq!(st.avg_drain_w, None);
    assert_eq!(st.typical_runtime_h, None);
}

#[test]
fn runtime_falls_back_to_capacity_over_power() {
    // flat percent (a battery that barely moves) but a power reading
    let m = mins_from(|_| dis(80.0, 8.0), 30);
    let st = stats(&m, Some(40.0));
    assert!((st.typical_runtime_h.unwrap() - 5.0).abs() < 1e-3);
}

#[test]
fn charging_sessions_are_counted_once_each() {
    // 10 min charging, 10 min on AC, 10 on battery, 10 charging, 5 charging more
    let m = mins_from(
        |i| match i {
            0..=9 => chg(40.0 + i as f32),
            10..=19 => ac(80.0),
            20..=29 => dis(80.0 - (i - 20) as f32 * 0.3, 7.0),
            _ => chg(70.0),
        },
        45,
    );
    let st = stats(&m, None);
    assert_eq!(st.charge_sessions, 2);
    assert_eq!(st.on_battery_min, 10);
    assert_eq!(st.on_ac_min, 35);
}

#[test]
fn a_gap_in_the_history_is_not_a_drop() {
    let mut m = mins_from(|i| dis(90.0 - i as f32 * 0.25, 6.0), 20);
    // the app was closed for an hour and the battery fell 40%
    for x in m.iter_mut().skip(10) {
        x.t += 3600;
        x.batt.pct -= 40.0;
    }
    let st = stats(&m, None);
    let pph = st.drain_pct_per_hour.unwrap_or(0.0);
    assert!(pph < 20.0, "the 40% drop across the gap must not count: {pph}");
}

#[test]
fn the_chart_series_averages_buckets_and_skips_gaps() {
    let m = mins_from(|i| if i < 10 { dis(80.0, 6.0) } else { ac(60.0) }, 20);
    let from = m[0].t;
    let pts = series(&m, from, from + 1200, 600);
    assert_eq!(pts.len(), 2);
    assert!((pts[0].pct - 80.0).abs() < 1e-3 && !pts[0].on_ac);
    assert!((pts[1].pct - 60.0).abs() < 1e-3 && pts[1].on_ac);
    assert!(series(&m, from + 100_000, from + 200_000, 600).is_empty(), "no readings in range");
    assert!(series(&m, from, from, 600).is_empty());
    assert!(series(&m, from, from + 100, 0).is_empty());
    // minutes without a battery are not drawn
    let none = mins_from(|_| Agg::default(), 5);
    assert!(series(&none, from, from + 600, 60).is_empty());
}

#[test]
fn recent_drain_needs_five_minutes_on_battery() {
    let m = mins_from(|_| dis(70.0, 22.0), 12);
    let now = m.last().unwrap().t + 30;
    assert!((recent_drain_w(&m, now).unwrap() - 22.0).abs() < 1e-3);
    assert_eq!(recent_drain_w(&m[..3], m[2].t + 30), None);
    assert_eq!(recent_drain_w(&mins_from(|_| ac(80.0), 12), now), None);
}

#[test]
fn abnormal_drain_rule() {
    assert!(abnormal_drain(Some(24.0), Some(8.0))); // 3× the usual and above 15 W
    assert!(!abnormal_drain(Some(24.0), Some(14.0))); // high, but about usual
    assert!(!abnormal_drain(Some(12.0), Some(4.0))); // triple, but small in absolute terms
    assert!(abnormal_drain(Some(35.0), None)); // no history: only a very high figure counts
    assert!(!abnormal_drain(Some(20.0), None));
    assert!(!abnormal_drain(None, Some(8.0)));
}

// ---- CSV pieces

#[test]
fn csv_tail_is_empty_without_a_battery_and_round_trips_with_one() {
    assert_eq!(csv_tail(&Agg::default()), "");
    let a = Agg { n: 6, pct: 78.5, ac_n: 2, dis_n: 4, dis_w: 7.4, chg_n: 1 };
    let t = csv_tail(&a);
    assert_eq!(t, ",6,785,2,4,74,1");
    let v: Vec<i64> = t[1..].split(',').map(|x| x.parse().unwrap()).collect();
    assert_eq!(from_csv_tail(&v), Some(a));
    assert_eq!(from_csv_tail(&v[..5]), None);
    assert_eq!(from_csv_tail(&[0, 0, 0, 0, 0, 0]), None);
    assert_eq!(from_csv_tail(&[6, -1, 0, 0, 0, 0]), None);
    assert_eq!(from_csv_tail(&[6, 500, 7, 0, 0, 0]), None);
}

#[test]
fn accumulator_ignores_nonsense_numbers() {
    let mut a = Accum::default();
    a.add(Sample { percent: f32::NAN, ..Sample::default() });
    assert_eq!(a.done(), Agg::default());
    a.add(Sample { percent: 150.0, on_ac: false, charging: false, discharging: true, watts: f32::INFINITY });
    let d = a.done();
    assert_eq!(d.n, 1);
    assert_eq!(d.pct, 100.0);
    assert_eq!(d.dis_w, 0.0);
}

// ---- insights

fn discharging_reading() -> Reading {
    reading(&demo_raw("discharging")).unwrap()
}

#[test]
fn insights_say_health_in_plain_words() {
    let r = reading(&surface_on_ac()).unwrap();
    let v = insights(&r, &Stats::default(), &[]);
    assert!(v[0].text.contains("Battery health 71% — normal for 663 cycles"), "{:?}", v[0]);
    assert_eq!(v[0].level, Level::Info);
    // plugged in at 78.5% and not charging: the battery-limit hint
    assert!(v.iter().any(|i| i.text.contains("not charging at 79%")), "{v:?}");
}

#[test]
fn insights_flag_worn_batteries_and_many_cycles() {
    let mut raw = demo_raw("ac");
    raw.full_mwh = Some(33_000); // 58.6%
    raw.cycles = Some(1200);
    let v = insights(&reading(&raw).unwrap(), &Stats::default(), &[]);
    assert!(v[0].level == Level::Warn && v[0].text.contains("replacement"), "{:?}", v[0]);
    assert!(v.iter().any(|i| i.text.contains("1200 charge cycles")));
}

#[test]
fn insights_describe_drain_and_label_the_power_users_as_an_estimate() {
    let r = discharging_reading();
    let st = stats(&mins_from(|i| dis(90.0 - i as f32 * 0.25, 6.0), 60), r.full_wh);
    let top = vec![("chrome.exe".to_owned(), 51.0), ("Code.exe".to_owned(), 12.0)];
    let v = insights(&r, &st, &top);
    let all: String = v.iter().map(|i| i.text.as_str()).collect::<Vec<_>>().join("\n");
    assert!(all.contains("about 6.0 W on average"), "{all}");
    assert!(all.contains("full charge lasts roughly"), "{all}");
    assert!(all.contains("Right now it uses 7.4 W"), "{all}");
    assert!(all.contains("chrome.exe 51%, Code.exe 12%"), "{all}");
    assert!(all.contains("Estimate only"), "the CPU clue must be labelled: {all}");
    // on AC there is no "power users" line
    let ac = insights(&reading(&surface_on_ac()).unwrap(), &st, &top);
    assert!(!ac.iter().any(|i| i.text.contains("Programs using the most CPU")));
}

#[test]
fn insights_without_history_still_give_the_present_rate() {
    let r = discharging_reading();
    let v = insights(&r, &Stats::default(), &[]);
    assert!(v.iter().any(|i| i.text.contains("Right now it uses 7.4 W, about 18% of a full charge an hour")), "{v:?}");
}

#[test]
fn insights_warn_when_low_and_mention_modes() {
    let mut raw = demo_raw("discharging");
    raw.remaining_mwh = Some(4_000); // 10%
    raw.saver = true;
    raw.power_mode = PowerMode::BestPerformance;
    let v = insights(&reading(&raw).unwrap(), &Stats::default(), &[]);
    let all: String = v.iter().map(|i| i.text.as_str()).collect::<Vec<_>>().join("\n");
    assert!(all.contains("Battery is at 10%"), "{all}");
    assert!(all.contains("Battery saver is on"), "{all}");
    assert!(all.contains("Best performance"), "{all}");
}

// ---- the settings buttons

#[test]
fn the_settings_pages_pass_the_uri_allow_list() {
    for p in [SettingsPage::BatterySaver, SettingsPage::PowerMode] {
        assert_eq!(crate::safety::check_open_uri(p.uri()), Ok(crate::safety::OpenKind::Settings), "{}", p.uri());
        assert!(p.uri().starts_with("ms-settings:"));
        assert!(!p.label().is_empty());
    }
}

// ---- demo data

#[test]
fn demo_history_looks_like_a_real_week() {
    let a = demo_agg(1_800_000_000);
    assert!(a.n == 6 && (0.0..=100.0).contains(&a.pct));
    let mut sessions = 0;
    let mut prev = false;
    for i in 0..(7 * 24 * 60) {
        let a = demo_agg(1_800_000_000 + i * 60);
        assert!((0.0..=100.0).contains(&a.pct), "{}", a.pct);
        if a.charging() && !prev {
            sessions += 1;
        }
        prev = a.charging();
    }
    assert!((20..=30).contains(&sessions), "{sessions}");
    let _ = UAgg::default();
}
