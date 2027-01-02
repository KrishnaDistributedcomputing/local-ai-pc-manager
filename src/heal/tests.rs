use super::*;

const NOW: i64 = 1_800_000_000;
const GB: u64 = 1_073_741_824;

fn svc(name: &str, state: &str, start: &str) -> Service {
    Service {
        name: name.to_owned(),
        display: format!("{name} display"),
        state: state.to_owned(),
        start: start.to_owned(),
        account: String::new(),
        path: String::new(),
        description: String::new(),
        ..Service::default()
    }
}

fn proc_row(pid: u32, name: &str, cpu: f32, mem_gb: u64) -> ProcRow {
    ProcRow { pid, name: name.to_owned(), cpu, mem_bytes: mem_gb * GB, disk_bps: 0.0 }
}

fn disk(free_gb: u64, total_gb: u64) -> DiskRow {
    DiskRow { mount: "C:\\".to_owned(), used: (total_gb - free_gb) * GB, free: free_gb * GB, total: total_gb * GB }
}

fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("wt-heal-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn engine() -> Engine {
    let mut e = Engine::new(HealSettings::default(), Gate::default(), VecDeque::new());
    e.created_of = |_| Some(1);
    e
}

fn ollama_down() -> Observation {
    Observation {
        ollama_installed: true,
        ollama_responding: Some(false),
        system_drive: "C:".to_owned(),
        gpu_limit: 83,
        ..Observation::default()
    }
}

// ---------------------------------------------------------------- check logic

#[test]
fn services_only_when_seen_running_automatic_and_not_protected_or_ignored() {
    let was: HashSet<String> = ["myupdater", "spooler", "wuauserv", "ignored", "demand"].iter().map(|s| (*s).to_owned()).collect();
    let list = vec![
        svc("MyUpdater", "Stopped", "Auto"),
        svc("NeverRan", "Stopped", "Auto"),
        svc("Demand", "Stopped", "Manual"),
        svc("Ignored", "Stopped", "Auto"),
        svc("wuauserv", "Stopped", "Auto"),
        svc("Spooler", "Running", "Auto"),
        svc("bad/name", "Stopped", "Auto"),
    ];
    let mut was = was;
    was.insert("bad/name".to_owned());
    let f = eval_services(&list, &was, &["ignored".to_owned()]);
    let names: Vec<&str> = f.iter().map(|x| x.key.as_str()).collect();
    assert_eq!(names, ["service:myupdater"], "{names:?}");
    assert!(f.iter().all(|x| x.fix.is_some()));
}

/// The false alarms seen on a real PC (AppXSVC, Biometric Service, WAP Push, Edge Update): Automatic
/// services that Windows starts on demand (trigger start) or after a delay, and that are stopped most
/// of the time on purpose. They must not be flagged even though they were seen running once.
#[test]
fn demand_trigger_and_delayed_services_are_never_flagged() {
    let on_demand = |name: &str| Service { trigger_start: true, ..svc(name, "Stopped", "Auto") };
    let delayed = |name: &str| Service { delayed: true, ..svc(name, "Stopped", "Auto") };
    let list = vec![
        on_demand("AppXSvc"),
        on_demand("WbioSrvc"),
        delayed("edgeupdate"),
        delayed("dmwappushservice"),
        Service { trigger_start: true, delayed: true, ..svc("Both", "Stopped", "Auto") },
        svc("MyUpdater", "Stopped", "Auto"), // plain Automatic: the one that counts
    ];
    let was: HashSet<String> = running_set(&list.iter().map(|s| Service { state: "Running".into(), ..s.clone() }).collect::<Vec<_>>());
    assert_eq!(was.len(), 6, "all of them were seen running once");
    let f = eval_services(&list, &was, &[]);
    let names: Vec<&str> = f.iter().map(|x| x.key.as_str()).collect();
    assert_eq!(names, ["service:myupdater"], "{names:?}");
    // the same services in the "Auto (Delayed Start)" wording some tools use
    assert!(!svc("X", "Stopped", "Auto (Delayed Start)").should_be_running());
    assert!(svc("X", "Stopped", "Auto").should_be_running());
    assert!(!svc("X", "Stopped", "Manual").should_be_running());
}

#[test]
fn running_set_lists_running_services() {
    let r = running_set(&[svc("A", "Running", "Auto"), svc("B", "Stopped", "Auto")]);
    assert!(r.contains("a") && !r.contains("b"));
}

#[test]
fn ollama_needs_install_and_two_failures() {
    assert!(eval_ollama(false, false, 5).is_none(), "not installed: nothing to fix");
    assert!(eval_ollama(true, true, 0).is_none());
    assert!(eval_ollama(true, false, 1).is_none(), "one miss is not enough");
    let f = eval_ollama(true, false, 2).unwrap();
    assert_eq!(f.fix, Some(Fix::StartOllama));
}

#[test]
fn disk_low_by_gb_or_percent() {
    let s = HealSettings::default();
    assert!(eval_disk(&[disk(200, 476)], "C:", &s, None).is_none());
    assert!(eval_disk(&[disk(8, 476)], "C:", &s, None).is_some(), "under 10 GB");
    assert!(eval_disk(&[disk(40, 1000)], "C:", &s, None).is_some(), "under 10 %");
    let f = eval_disk(&[disk(2, 476)], "C:", &s, Some((120, 3 * GB))).unwrap();
    assert_eq!(f.sev, Sev::Bad);
    assert!(f.detail.contains("120 files") && f.detail.contains("3.0 GB"));
    assert_eq!(f.fix, Some(Fix::CleanTemp));
    assert!(eval_disk(&[DiskRow { mount: "C:\\".into(), used: 0, free: 0, total: 0 }], "C:", &s, None).is_none());
    assert!(eval_disk(&[], "C:", &s, None).is_none());
}

#[test]
fn a_hog_needs_the_limit_for_the_whole_time() {
    let s = HealSettings { hog_minutes: 10, hog_cpu_pct: 70, ..HealSettings::default() };
    let mut t = HogTracker::default();
    let hot = [proc_row(500, "encoder.exe", 90.0, 1)];
    let cool = [proc_row(500, "encoder.exe", 5.0, 1)];
    assert!(t.observe(NOW, &hot, &s, &|_| Some(7)).is_empty());
    assert!(t.observe(NOW + 540, &hot, &s, &|_| Some(7)).is_empty(), "9 minutes");
    let f = t.observe(NOW + 600, &hot, &s, &|_| Some(7));
    assert_eq!(f.len(), 1);
    assert!(matches!(&f[0].fix, Some(Fix::LowerPriority { pid: 500, created: Some(7), .. })));
    // dipping below the limit starts the count again
    assert!(t.observe(NOW + 660, &cool, &s, &|_| Some(7)).is_empty());
    assert!(t.observe(NOW + 720, &hot, &s, &|_| Some(7)).is_empty());
    assert!(t.observe(NOW + 1000, &hot, &s, &|_| Some(7)).is_empty());
}

#[test]
fn a_new_process_under_an_old_pid_starts_the_count_again() {
    let s = HealSettings { hog_minutes: 10, ..HealSettings::default() };
    let mut t = HogTracker::default();
    let hot = [proc_row(500, "encoder.exe", 90.0, 1)];
    t.observe(NOW, &hot, &s, &|_| Some(7));
    assert!(t.observe(NOW + 700, &hot, &s, &|_| Some(8)).is_empty(), "a different start time is a different process");
}

#[test]
fn hogs_never_include_protected_processes_or_this_app() {
    let s = HealSettings { hog_minutes: 2, ..HealSettings::default() };
    let mut t = HogTracker::default();
    let rows = [proc_row(4, "System", 99.0, 1), proc_row(700, "lsass.exe", 99.0, 1), proc_row(std::process::id(), "procwell.exe", 99.0, 1)];
    t.observe(NOW, &rows, &s, &|_| None);
    let f = t.observe(NOW + 600, &rows, &s, &|_| None);
    assert!(f.iter().all(|x| x.fix.is_none()), "protected ones are reported at most, never fixed: {f:?}");
    assert!(!f.iter().any(|x| x.key.contains("procwell")), "this app is not judged");
}

#[test]
fn memory_hogs_are_reported_but_never_closed() {
    let s = HealSettings { hog_minutes: 2, hog_mem_gb: 6, ..HealSettings::default() };
    let mut t = HogTracker::default();
    let rows = [proc_row(900, "leaky.exe", 1.0, 9)];
    t.observe(NOW, &rows, &s, &|_| None);
    let f = t.observe(NOW + 200, &rows, &s, &|_| None);
    assert_eq!(f.len(), 1);
    assert!(f[0].fix.is_none(), "no fix may close a program");
}

#[test]
fn gpu_temperature_only_tells() {
    assert!(eval_gpu(None, 83).is_none());
    assert!(eval_gpu(Some(80.0), 83).is_none());
    let f = eval_gpu(Some(88.0), 83).unwrap();
    assert!(f.fix.is_none() && f.detail.contains("fans"));
}

#[test]
fn damaged_settings_offer_a_restore_only_when_a_backup_exists() {
    let files = vec![
        FileObs { name: "know.json".into(), problem: Some("it is not valid JSON".into()), has_backup: true },
        FileObs { name: "providers.json".into(), problem: Some("the file is empty".into()), has_backup: false },
        FileObs { name: "config.json".into(), problem: None, has_backup: true },
    ];
    let f = eval_config(&files);
    assert_eq!(f.len(), 2);
    assert_eq!(f[0].fix, Some(Fix::RestoreSettings("know.json".into())));
    assert!(f[1].fix.is_none() && f[1].detail.contains("no backup"));
}

#[test]
fn damaged_index_and_crashes() {
    assert!(eval_index(&IndexObs::default()).is_none());
    let f = eval_index(&IndexObs { problem: Some("x".into()), has_backup: true }).unwrap();
    assert_eq!(f.fix, Some(Fix::RestoreIndex));
    assert!(eval_index(&IndexObs { problem: Some("x".into()), has_backup: false }).unwrap().fix.is_none());

    let c = CrashObs { at: NOW, version: "0.9.3".into(), note: "boom\nsecond line".into() };
    let f = eval_crash(Some(&c), false, 0);
    assert_eq!(f.len(), 1);
    assert!(f[0].fix.is_none() && !f[0].detail.contains('\n'));
    assert!(eval_crash(Some(&c), false, NOW).is_empty(), "acknowledged");
    assert_eq!(eval_crash(None, true, 0)[0].key, "safe_mode");
}

// ---------------------------------------------------------------- allow-list

#[test]
fn allow_list_ties_each_fix_to_its_check_and_refuses_protected_targets() {
    assert!(allowed(Check::Ollama, &Fix::StartOllama));
    assert!(!allowed(Check::Disk, &Fix::StartOllama), "wrong check");
    assert!(allowed(Check::Services, &Fix::StartService("MyUpdater".into())));
    for bad in ["wuauserv", "WuAuServ", "a\\b", "a/b", "", "x\u{0}y"] {
        assert!(!allowed(Check::Services, &Fix::StartService(bad.to_owned())), "{bad:?} must be refused");
    }
    assert!(allowed(Check::Hog, &Fix::LowerPriority { pid: 500, name: "encoder.exe".into(), created: None }));
    assert!(!allowed(Check::Hog, &Fix::LowerPriority { pid: 4, name: "System".into(), created: None }));
    assert!(!allowed(Check::Hog, &Fix::LowerPriority { pid: 700, name: "lsass.exe".into(), created: None }));
    assert!(!allowed(Check::Hog, &Fix::LowerPriority { pid: std::process::id(), name: "procwell.exe".into(), created: None }));
    assert!(!allowed(Check::Hog, &Fix::LowerPriority { pid: 500, name: "..\\evil.exe".into(), created: None }));
    assert!(allowed(Check::Config, &Fix::RestoreSettings("know.json".into())));
    assert!(!allowed(Check::Config, &Fix::RestoreSettings("..\\..\\evil.json".into())), "only the known settings files");
    assert!(!allowed(Check::Config, &Fix::RestoreSettings("secrets.json".into())));
    assert!(!allowed(Check::Index, &Fix::CleanTemp));
}

#[test]
fn no_fix_closes_programs_or_runs_commands() {
    // every Fix variant is data, not a command: exhaustively listed so a new one has to be reviewed here
    let all = [
        Fix::StartService("x".into()),
        Fix::StartOllama,
        Fix::LowerPriority { pid: 1, name: "a.exe".into(), created: None },
        Fix::CleanTemp,
        Fix::RestoreSettings("know.json".into()),
        Fix::RestoreIndex,
    ];
    for f in &all {
        match f {
            Fix::StartService(_)
            | Fix::StartOllama
            | Fix::LowerPriority { .. }
            | Fix::CleanTemp
            | Fix::RestoreSettings(_)
            | Fix::RestoreIndex => {}
        }
        assert!(!f.verb().is_empty());
    }
    assert!(!Check::GpuTemp.has_fix() && !Check::Crash.has_fix());
}

#[test]
fn defaults_are_automatic_only_for_the_clearly_safe_fixes() {
    let s = HealSettings::default();
    assert_eq!(s.mode(Check::Ollama), Mode::Auto);
    assert_eq!(s.mode(Check::Hog), Mode::Auto);
    assert_eq!(s.mode(Check::Config), Mode::Auto);
    for c in [Check::Services, Check::Disk, Check::Index, Check::GpuTemp, Check::Crash] {
        assert_ne!(s.mode(c), Mode::Auto, "{c:?}");
    }
    let mut s = s;
    s.modes.insert("gpu_temp".into(), Mode::Auto);
    assert_eq!(s.mode(Check::GpuTemp), Mode::Ask, "a check with no fix cannot fix automatically");
}

#[test]
fn settings_are_clamped_and_cleaned() {
    let mut s = HealSettings {
        interval_min: 0,
        hog_cpu_pct: 5,
        hog_mem_gb: 0,
        hog_minutes: 0,
        disk_min_gb: 0,
        disk_min_pct: 99,
        ..HealSettings::default()
    };
    s.modes.insert("evil".into(), Mode::Auto);
    s.ignore_services = vec!["B".into(), "a/b".into(), "B".into(), "A".into()];
    let c = s.clamped();
    assert_eq!((c.interval_min, c.hog_cpu_pct, c.hog_mem_gb, c.hog_minutes, c.disk_min_gb, c.disk_min_pct), (1, 30, 1, 2, 1, 50));
    assert!(c.modes.is_empty());
    assert_eq!(c.ignore_services, ["A", "B"]);
    let json = serde_json::to_string(&HealSettings::default()).unwrap();
    assert_eq!(serde_json::from_str::<HealSettings>(&json).unwrap(), HealSettings::default());
    assert_eq!(serde_json::from_str::<HealSettings>("{}").unwrap(), HealSettings::default());
    assert_eq!(HealSettings::default().watchdog, !cfg!(feature = "store"));
}

// ---------------------------------------------------------------- cooldown and retries

#[test]
fn gate_applies_cooldown_then_gives_up() {
    let lim = Limits { cooldown_secs: 600, max_tries: 3, window_secs: 3600 };
    let mut g = Gate::default();
    assert!(g.can_try("k", NOW, lim).is_ok());
    g.record("k", NOW);
    assert_eq!(g.can_try("k", NOW + 100, lim), Err(Block::Cooldown(500)));
    assert!(g.can_try("k", NOW + 600, lim).is_ok());
    g.record("k", NOW + 600);
    g.record("k", NOW + 1200);
    assert_eq!(g.can_try("k", NOW + 2000, lim), Err(Block::GaveUp(3)), "three tries in the hour: stop");
    assert!(g.can_try("k", NOW + 5000, lim).is_ok(), "the window moved on");
    assert!(g.can_try("other", NOW + 100, lim).is_ok(), "limits are per problem");
}

#[test]
fn gate_survives_a_restart_and_prunes() {
    let mut g = Gate::default();
    g.record("k", NOW);
    let back: Gate = serde_json::from_str(&serde_json::to_string(&g).unwrap()).unwrap();
    assert_eq!(back, g);
    let mut old = g.clone();
    old.prune(NOW + 8 * 86_400);
    assert_eq!(old, Gate::default());
    for i in 0..50 {
        g.record("k", NOW + i);
    }
    assert!(serde_json::to_string(&g).unwrap().len() < 400, "the saved state stays tiny");
}

// ---------------------------------------------------------------- the engine

#[test]
fn engine_restarts_ollama_automatically_after_two_misses_and_logs_it() {
    let mut e = engine();
    let (o, _) = e.step(&ollama_down(), NOW);
    assert!(o.is_empty(), "first miss only");
    let (o, ev) = e.step(&ollama_down(), NOW + 300);
    assert_eq!(o.len(), 1);
    assert_eq!(o[0].fix, Fix::StartOllama);
    assert!(ev.iter().any(|x| x.text.contains("found: Ollama stopped")));
    assert_eq!(e.items[0].state, ItemState::Running);
    let done = e.finished(&o[0].key, NOW + 310, Ok("Ollama restarted and answering".into()));
    assert_eq!(done.kind, EventKind::Fixed);
    assert!(done.text.contains("Ollama stopped → Ollama restarted and answering, OK"));
    assert!(e.items.is_empty());
    assert_eq!(e.headline(NOW + 311), Headline::FixedToday(1));
}

#[test]
fn engine_never_loops_on_a_fix_that_does_not_stick() {
    let mut e = engine();
    let mut ran = 0;
    let mut t = NOW;
    for _ in 0..60 {
        let (orders, _) = e.step(&ollama_down(), t);
        for o in orders {
            ran += 1;
            e.finished(&o.key, t + 5, Err(FixError::Failed("still not answering".into())));
        }
        t += 300; // every 5 minutes for 5 hours
    }
    assert_eq!(ran, 3, "max 3 tries in 6 hours");
    let it = &e.items[0];
    assert!(matches!(&it.plan, Plan::Ask(why) if why.contains("tried 3 times")), "{:?}", it.plan);
    assert_eq!(e.headline(t), Headline::NeedsOk(1));
}

#[test]
fn ask_mode_waits_for_the_owner_and_approve_runs_once() {
    let mut e = engine();
    e.settings.set_mode(Check::Ollama, Mode::Ask);
    e.step(&ollama_down(), NOW);
    let (o, _) = e.step(&ollama_down(), NOW + 300);
    assert!(o.is_empty());
    assert!(matches!(e.items[0].plan, Plan::Ask(_)));
    assert_eq!(e.headline(NOW + 301), Headline::NeedsOk(1));
    let key = e.items[0].finding.key.clone();
    let (order, ev) = e.approve(&key, NOW + 400).expect("approved");
    assert_eq!(order.fix, Fix::StartOllama);
    assert!(ev.text.contains("you chose to start Ollama"));
    assert!(e.approve(&key, NOW + 401).is_none(), "already running");
}

#[test]
fn off_mode_checks_nothing() {
    let mut e = engine();
    e.settings.set_mode(Check::Ollama, Mode::Off);
    for i in 0..4 {
        let (o, _) = e.step(&ollama_down(), NOW + i * 300);
        assert!(o.is_empty());
    }
    assert!(e.items.is_empty());
    assert_eq!(e.status[&Check::Ollama], CheckStatus::Off);
}

#[test]
fn safe_mode_turns_automatic_into_ask() {
    let mut e = engine();
    let mut o = ollama_down();
    o.safe_mode = true;
    e.step(&o, NOW);
    let (orders, _) = e.step(&o, NOW + 300);
    assert!(orders.is_empty());
    assert!(e.items.iter().any(|i| matches!(&i.plan, Plan::Ask(w) if w.contains("safe mode"))));
}

#[test]
fn a_problem_that_goes_away_is_resolved_and_logged() {
    let mut e = engine();
    e.settings.set_mode(Check::Ollama, Mode::Ask);
    e.step(&ollama_down(), NOW);
    e.step(&ollama_down(), NOW + 300);
    assert_eq!(e.items.len(), 1);
    let up = Observation { ollama_installed: true, ollama_responding: Some(true), ..ollama_down() };
    let (_, ev) = e.step(&up, NOW + 600);
    assert!(e.items.is_empty());
    assert!(ev.iter().any(|x| x.kind == EventKind::Resolved && x.text.contains("fine again")));
}

#[test]
fn admin_needed_is_kept_with_plain_steps_and_not_retried() {
    let mut e = engine();
    e.settings.set_mode(Check::Services, Mode::Auto);
    let list = vec![svc("MyUpdater", "Running", "Auto")];
    let o = |l: Vec<Service>| Observation { services: Some(l), system_drive: "C:".into(), gpu_limit: 83, ..Observation::default() };
    e.step(&o(list), NOW);
    let stopped = vec![svc("MyUpdater", "Stopped", "Auto")];
    let (orders, _) = e.step(&o(stopped.clone()), NOW + 300);
    assert_eq!(orders.len(), 1);
    e.finished(&orders[0].key, NOW + 301, Err(FixError::NeedsAdmin("Open Services, right-click Start".into())));
    assert!(matches!(&e.items[0].plan, Plan::NeedsAdmin(h) if h.contains("Open Services")));
    let (orders, _) = e.step(&o(stopped), NOW + 600);
    assert!(orders.is_empty(), "it does not keep trying what Windows refused");
    assert_eq!(e.headline(NOW + 601), Headline::NeedsOk(1));
}

#[test]
fn dismissing_a_service_adds_it_to_the_ignore_list_and_stays_quiet() {
    let mut e = engine();
    let o = |state: &str| Observation {
        services: Some(vec![svc("MyUpdater", state, "Auto")]),
        system_drive: "C:".into(),
        gpu_limit: 83,
        ..Observation::default()
    };
    e.step(&o("Running"), NOW);
    e.step(&o("Stopped"), NOW + 300);
    let key = e.items[0].finding.key.clone();
    e.dismiss(&key, NOW + 301);
    assert_eq!(e.settings.ignore_services, ["MyUpdater"]);
    e.step(&o("Stopped"), NOW + 600);
    assert!(e.items.is_empty());
}

#[test]
fn dismissed_heads_up_stays_quiet_until_it_has_gone_and_returns() {
    let mut e = engine();
    let hot = |t: Option<f32>| Observation { gpu_temp: t, gpu_limit: 83, system_drive: "C:".into(), ..Observation::default() };
    e.step(&hot(Some(90.0)), NOW);
    assert_eq!(e.headline(NOW), Headline::HeadsUp(1));
    e.dismiss("gpu_temp", NOW + 1);
    e.step(&hot(Some(91.0)), NOW + 300);
    assert!(e.items.is_empty());
    e.step(&hot(Some(60.0)), NOW + 600);
    e.step(&hot(Some(92.0)), NOW + 900);
    assert_eq!(e.items.len(), 1, "it came back after cooling down");
}

#[test]
fn status_headline_priorities() {
    let mut e = engine();
    assert_eq!(e.headline(NOW), Headline::AllGood);
    e.events.push_back(Event { at: NOW - 60, kind: EventKind::Fixed, check: Check::Ollama, text: "x".into() });
    e.events.push_back(Event { at: NOW - 30, kind: EventKind::Fixed, check: Check::Hog, text: "y".into() });
    e.events.push_back(Event { at: NOW - 3 * 86_400, kind: EventKind::Fixed, check: Check::Hog, text: "old".into() });
    assert_eq!(e.headline(NOW), Headline::FixedToday(2));
}

#[test]
fn unreadable_checks_say_so_instead_of_pretending() {
    let mut e = engine();
    let o = Observation {
        notes: vec![(Check::Services, "access denied".into())],
        system_drive: "C:".into(),
        gpu_limit: 83,
        ..Observation::default()
    };
    let (_, ev) = e.step(&o, NOW);
    assert!(ev.iter().any(|x| x.text.contains("could not check: access denied")));
    assert_eq!(e.status[&Check::Services], CheckStatus::NotYet);
}

// ---------------------------------------------------------------- log

#[test]
fn log_lines_round_trip_and_cannot_be_forged_by_text() {
    let e = Event {
        at: NOW,
        kind: EventKind::Fixed,
        check: Check::Ollama,
        text: "Ollama stopped → restarted\nFAKE\t1\tfixed\tdisk\tdeleted".into(),
    };
    let line = e.to_line();
    assert_eq!(line.lines().count(), 1);
    assert_eq!(line.split('\t').count(), 5, "text cannot add columns: {line}");
    let back = Event::from_line(&line).unwrap();
    assert_eq!((back.at, back.kind, back.check), (NOW, EventKind::Fixed, Check::Ollama));
    assert!(back.text.starts_with("Ollama stopped → restarted FAKE"));
    assert!(Event::from_line("garbage").is_none());
}

#[test]
fn log_files_append_rotate_and_read_back_newest() {
    let d = tmp("log");
    let p = d.join("self-healing.log");
    let ev = |i: i64| Event { at: NOW + i, kind: EventKind::Note, check: Check::Config, text: format!("n{i}") };
    append_log(&p, &(0..5).map(ev).collect::<Vec<_>>());
    let r = read_log(&p, 3);
    assert_eq!(r.len(), 3);
    assert_eq!(r.back().unwrap().text, "n4");
    std::fs::write(&p, vec![b'x'; (LOG_MAX + 10) as usize]).unwrap();
    append_log(&p, &[ev(9)]);
    assert!(p.with_extension("log.1").exists(), "a big log is rotated, not grown forever");
    assert_eq!(read_log(&p, 10).back().unwrap().text, "n9");
    let _ = std::fs::remove_dir_all(&d);
}

// ---------------------------------------------------------------- backups

#[test]
fn backups_rotate_keep_only_good_files_and_skip_identical_copies() {
    let d = tmp("bak");
    let src = d.join("know.json");
    let root = d.join("backups");
    assert_eq!(backup_settings(&root, "know.json", &src, NOW), Ok(false), "no file, no backup");
    for i in 0..8 {
        std::fs::write(&src, format!("{{\"v\":{i}}}")).unwrap();
        assert_eq!(backup_settings(&root, "know.json", &src, NOW + i * 10), Ok(true));
        assert_eq!(backup_settings(&root, "know.json", &src, NOW + i * 10 + 1), Ok(false), "identical: not copied again");
    }
    let l = list_backups(&root, "know.json");
    assert_eq!(l.len(), BACKUPS_KEPT);
    assert!(std::fs::read_to_string(&l[0]).unwrap().contains("\"v\":7"), "newest first");
    // a damaged file never replaces a good backup
    std::fs::write(&src, "{broken").unwrap();
    assert!(backup_settings(&root, "know.json", &src, NOW + 500).is_err());
    assert_eq!(list_backups(&root, "know.json").len(), BACKUPS_KEPT);
    assert!(std::fs::read_to_string(&list_backups(&root, "know.json")[0]).unwrap().contains("\"v\":7"));
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn restore_puts_back_the_last_good_copy_and_keeps_the_damaged_one() {
    let d = tmp("restore");
    let src = d.join("know.json");
    let root = d.join("backups");
    std::fs::write(&src, "{\"v\":1}").unwrap();
    backup_settings(&root, "know.json", &src, NOW).unwrap();
    std::fs::write(&src, "{\"v\":2}").unwrap();
    backup_settings(&root, "know.json", &src, NOW + 10).unwrap();
    // the newest backup is itself damaged on disk: restore falls back to the one before
    let newest = list_backups(&root, "know.json").remove(0);
    std::fs::write(&newest, "{cut").unwrap();
    std::fs::write(&src, "{this is not json").unwrap();
    let msg = restore_settings(&root, "know.json", &src, NOW + 100).unwrap();
    assert!(msg.starts_with("restored from the backup of"), "{msg}");
    assert_eq!(std::fs::read_to_string(&src).unwrap(), "{\"v\":1}");
    let kept = d.join(format!("know.json.damaged-{}", NOW + 100));
    assert_eq!(std::fs::read_to_string(kept).unwrap(), "{this is not json", "the damaged file is kept so this can be undone");
    // no backups at all
    let empty = d.join("none");
    assert!(restore_settings(&empty, "know.json", &src, NOW).is_err());
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn reading_settings_files_classifies_them() {
    let d = tmp("read");
    let p = d.join("a.json");
    assert_eq!(read_settings_file(&p), Ok(None));
    std::fs::write(&p, "").unwrap();
    assert!(read_settings_file(&p).is_err());
    std::fs::write(&p, [0xff, 0xfe, 0x00]).unwrap();
    assert!(read_settings_file(&p).is_err());
    std::fs::write(&p, "{\"a\":1}").unwrap();
    assert!(matches!(read_settings_file(&p), Ok(Some(_))));
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn explain_text_is_one_line_per_item() {
    assert_eq!(one_line("a\nb\t c\u{0007}d"), "a b c d");
}

// ---- battery (v0.9.8): notify only

fn batt(percent: f32, discharging: bool) -> crate::battery::Obs {
    crate::battery::Obs { percent, discharging, health_pct: Some(85.0), cycles: Some(200), recent_w: None, typical_w: None, top_cpu: None }
}

#[test]
fn battery_low_only_when_discharging_below_15() {
    assert!(eval_battery(&batt(14.0, true)).iter().any(|f| f.key == "battery_low" && f.sev == Sev::Bad));
    assert!(eval_battery(&batt(15.0, true)).is_empty(), "15% is not below 15%");
    assert!(eval_battery(&batt(5.0, false)).is_empty(), "plugged in: nothing to report");
    assert!(eval_battery(&batt(60.0, true)).is_empty());
}

#[test]
fn battery_health_below_70_is_reported_once_and_71_is_not() {
    let mut o = batt(80.0, false);
    o.health_pct = Some(71.3);
    assert!(eval_battery(&o).is_empty());
    o.health_pct = Some(69.0);
    o.cycles = Some(663);
    let f = eval_battery(&o);
    assert_eq!(f.len(), 1);
    assert_eq!(f[0].key, "battery_health");
    assert!(f[0].detail.contains("663 charge cycles") && f[0].detail.contains("Nothing is changed"));
    o.health_pct = None;
    assert!(eval_battery(&o).is_empty(), "unknown health is not a problem");
}

#[test]
fn battery_abnormal_drain_names_a_clue_but_calls_it_one() {
    let mut o = batt(70.0, true);
    o.recent_w = Some(28.0);
    o.typical_w = Some(8.0);
    o.top_cpu = Some(("chrome.exe".into(), 60.0));
    let f = eval_battery(&o);
    assert_eq!(f.len(), 1);
    assert_eq!(f[0].key, "battery_drain");
    assert!(f[0].detail.contains("chrome.exe") && f[0].detail.contains("not a power reading"), "{}", f[0].detail);
    o.discharging = false;
    assert!(eval_battery(&o).is_empty());
}

#[test]
fn battery_findings_never_carry_a_fix_and_the_check_has_none() {
    let mut o = batt(10.0, true);
    o.health_pct = Some(50.0);
    o.recent_w = Some(40.0);
    o.typical_w = Some(8.0);
    let f = eval_battery(&o);
    assert_eq!(f.len(), 3);
    assert!(f.iter().all(|x| x.fix.is_none()));
    assert!(!Check::Battery.has_fix());
    assert_eq!(Check::from_id("battery"), Some(Check::Battery));
    assert_eq!(Check::Battery.default_mode(), Mode::Ask);
}

#[test]
fn even_in_automatic_mode_the_battery_check_issues_no_orders() {
    let mut e = engine();
    e.settings.set_mode(Check::Battery, Mode::Auto);
    let mut o = batt(9.0, true);
    o.health_pct = Some(40.0);
    let obs = Observation { battery: Some(o), system_drive: "C:".into(), gpu_limit: 83, ..Observation::default() };
    e.step(&obs, NOW);
    let (orders, _) = e.step(&obs, NOW + 300);
    assert!(orders.is_empty(), "notify only: no order may be issued");
    assert!(e.items.iter().any(|i| i.finding.check == Check::Battery));
    assert!(matches!(e.status.get(&Check::Battery), Some(CheckStatus::Problem(t)) if t.contains("9%")));
    // plugged in again: the low-battery item goes away
    let ok = Observation { battery: Some(batt(9.0, false)), system_drive: "C:".into(), gpu_limit: 83, ..Observation::default() };
    e.step(&ok, NOW + 600);
    assert!(!e.items.iter().any(|i| i.finding.key == "battery_low"));
}

#[test]
fn a_desktop_has_nothing_to_check() {
    let mut e = engine();
    let obs = Observation { battery: None, system_drive: "C:".into(), gpu_limit: 83, ..Observation::default() };
    e.step(&obs, NOW);
    assert!(matches!(e.status.get(&Check::Battery), Some(CheckStatus::NotApplicable(_))));
    assert!(e.items.is_empty());
}
