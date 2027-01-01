//! Property-based fuzz tests for everything that parses text Windows (or another program, or the
//! registry) hands to the app: event-log XML, `schtasks` CSV, uninstall strings and URLs.
//!
//! Each property runs on random input (plain random strings and structured input built from
//! nasty fragments) and checks that the parser never panics and that whatever it accepts keeps the
//! invariants the rest of the app relies on. `PROPTEST_CASES=<n>` sets the number of cases per
//! property (default 256); the release run used 20 000.

#![forbid(unsafe_code)]
use proptest::prelude::*;

use crate::manage::{
    decode_wer, parse_events, parse_schtasks_csv, parse_wer, CrashData, Event, Level, Reliability, WerReport, MAX_EVENTS, MAX_TASKS,
};
use crate::safety::{
    check_open_uri, classify_wintrust, clip_text, final_path_to_plain, is_guid, is_plain_local_path, normalize_user_url, plan_uninstall,
    same_local_path, valid_task_path, FileSig, OpenKind, MAX_ARGS, MAX_URL,
};

const MSI: &str = r"C:\Windows\System32\msiexec.exe";

fn roots() -> Vec<String> {
    vec![r"C:\Program Files".to_owned(), r"C:\Program Files (x86)".to_owned(), r"C:\Windows".to_owned()]
}

fn vars(name: &str) -> Option<String> {
    match name.to_ascii_lowercase().as_str() {
        "programfiles" => Some(r"C:\Program Files".to_owned()),
        "systemroot" | "windir" => Some(r"C:\Windows".to_owned()),
        "localappdata" => Some(r"C:\Users\u\AppData\Local".to_owned()),
        _ => None,
    }
}

fn is_bidi(c: char) -> bool {
    matches!(c, '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}' | '\u{200E}' | '\u{200F}')
}

/// Text that is safe to show: separators normalised to ASCII space; no leftover controls/bidi.
fn displayable(s: &str) -> bool {
    s.chars().all(|c| c == ' ' || (!c.is_control() && !is_bidi(c) && !c.is_whitespace()))
}

/// Random text that mixes ordinary characters with the ones parsers trip over.
fn nasty_text() -> impl Strategy<Value = String> {
    let piece = prop_oneof![
        "[a-zA-Z0-9 ]{0,12}",
        Just("\u{202E}".to_owned()),
        Just("\u{2066}".to_owned()),
        Just("\u{200F}".to_owned()),
        Just("\t".to_owned()),
        Just("\n".to_owned()),
        Just("\r\n".to_owned()),
        Just("\u{1b}[31m".to_owned()),
        Just("\u{7}".to_owned()),
        Just("\"".to_owned()),
        Just(",".to_owned()),
        Just("&amp;".to_owned()),
        Just("%TEMP%".to_owned()),
        Just("é漢字🙂".to_owned()),
        Just("\u{feff}".to_owned()),
        Just("\\".to_owned()),
        any::<char>().prop_map(|c| c.to_string()),
    ];
    prop::collection::vec(piece, 0..12).prop_map(|v| v.concat())
}

fn is_xml10_char(c: char) -> bool {
    // XML 1.0 Char ::= #x9 | #xA | #xD | [#x20-#xD7FF] | [#xE000-#xFFFD] | [#x10000-#x10FFFF]
    // U+FFFE / U+FFFF (and other gaps) are not allowed even escaped.
    matches!(c, '\t' | '\n' | '\r')
        || ('\u{20}'..='\u{D7FF}').contains(&c)
        || ('\u{E000}'..='\u{FFFD}').contains(&c)
        || ('\u{10000}'..='\u{10FFFF}').contains(&c)
}

fn xml_escape(s: &str) -> String {
    // Only emit XML 1.0 Char; wevtutil never emits the rest. CI seed: provider "\u{fffe}".
    s.chars()
        .filter(|&c| is_xml10_char(c))
        .map(|c| match c {
            '&' => "&amp;".to_owned(),
            '<' => "&lt;".to_owned(),
            '>' => "&gt;".to_owned(),
            '"' => "&quot;".to_owned(),
            '\'' => "&apos;".to_owned(),
            c => c.to_string(),
        })
        .collect()
}

#[derive(Debug, Clone)]
struct FakeEvent {
    provider: String,
    id: u32,
    level: u8,
    time: String,
    message: String,
}

fn fake_event() -> impl Strategy<Value = FakeEvent> {
    (
        nasty_text(),
        any::<u32>(),
        0u8..8,
        prop_oneof!["[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}\\.[0-9]{1,9}Z", nasty_text()],
        nasty_text(),
    )
        .prop_map(|(provider, id, level, time, message)| FakeEvent { provider, id, level, time, message })
}

fn render_events(evs: &[FakeEvent]) -> String {
    evs.iter()
        .map(|e| {
            format!(
                "<Event xmlns='http://schemas.microsoft.com/win/2004/08/events/event'><System><Provider Name=\"{}\"/><EventID>{}</EventID><Level>{}</Level><TimeCreated SystemTime=\"{}\"/></System><RenderingInfo Culture='en-US'><Message>{}</Message></RenderingInfo></Event>",
                xml_escape(&e.provider),
                e.id,
                e.level,
                xml_escape(&e.time),
                xml_escape(&e.message)
            )
        })
        .collect()
}

/// Pieces of uninstall strings: real-looking paths, variables, quotes, MSI commands and junk.
fn uninstall_string() -> impl Strategy<Value = String> {
    let piece = prop_oneof![
        Just("\"".to_owned()),
        Just(r"C:\Program Files\App\unins000.exe".to_owned()),
        Just(r"C:\Users\u\AppData\Local\App\Update.exe".to_owned()),
        Just(r"%ProgramFiles%\App\uninstall.exe".to_owned()),
        Just(r"%LOCALAPPDATA%".to_owned()),
        Just(r"%UNKNOWN%".to_owned()),
        Just("%".to_owned()),
        Just("MsiExec.exe /I".to_owned()),
        Just("msiexec /x ".to_owned()),
        "\\{[0-9A-Fa-f]{8}-[0-9A-Fa-f]{4}-[0-9A-Fa-f]{4}-[0-9A-Fa-f]{4}-[0-9A-Fa-f]{12}\\}",
        Just(r"\\server\share\x.exe".to_owned()),
        Just(r"\\?\C:\x.exe".to_owned()),
        Just(r"..\".to_owned()),
        Just(r"C:\Windows\System32\cmd.exe".to_owned()),
        Just("rundll32.exe shell32.dll,Control_RunDLL".to_owned()),
        Just(":stream".to_owned()),
        Just(" /S".to_owned()),
        Just(" & calc".to_owned()),
        Just(" --uninstall".to_owned()),
        Just("\u{0}".to_owned()),
        Just(".exe".to_owned()),
        Just(" ".to_owned()),
        nasty_text(),
    ];
    prop::collection::vec(piece, 0..8).prop_map(|v| v.concat())
}

fn url_like() -> impl Strategy<Value = String> {
    let piece = prop_oneof![
        Just("https://".to_owned()),
        Just("HTTP://".to_owned()),
        Just("ms-settings:".to_owned()),
        Just("windowsdefender://".to_owned()),
        Just("file:".to_owned()),
        Just("javascript:".to_owned()),
        Just("example.com".to_owned()),
        Just("bank.com@evil.test".to_owned()),
        Just(":8080".to_owned()),
        Just("/path?q=1#frag".to_owned()),
        Just("..".to_owned()),
        Just("-".to_owned()),
        Just("%20".to_owned()),
        Just(" ".to_owned()),
        Just("\"".to_owned()),
        Just("\\".to_owned()),
        Just("@".to_owned()),
        "[a-z0-9.-]{0,10}",
        nasty_text(),
    ];
    prop::collection::vec(piece, 0..8).prop_map(|v| v.concat())
}

/// One `schtasks /fo csv /v` row: 15+ columns, column 1 the task path.
fn csv_rows() -> impl Strategy<Value = Vec<Vec<String>>> {
    let name = prop_oneof![
        "\\\\[A-Za-z]{1,8}(\\\\[A-Za-z0-9 ]{1,8}){0,3}",
        Just("\\Microsoft\\Windows\\WindowsUpdate\\Scheduled Start".to_owned()),
        Just("TaskName".to_owned()),
        nasty_text(),
    ];
    let row = (name, prop::collection::vec(nasty_text(), 13..18)).prop_map(|(n, mut rest)| {
        rest.insert(0, "HOST".to_owned());
        rest.insert(1, n);
        rest
    });
    prop::collection::vec(row, 0..40)
}

fn write_csv(rows: &[Vec<String>]) -> String {
    let mut w = csv::WriterBuilder::new().flexible(true).from_writer(Vec::new());
    w.write_record([
        "HostName",
        "TaskName",
        "Next Run Time",
        "Status",
        "Logon Mode",
        "Last Run Time",
        "Last Result",
        "Author",
        "Task To Run",
        "Start In",
        "Comment",
        "Scheduled Task State",
        "Idle Time",
        "Power Management",
        "Run As User",
    ])
    .unwrap();
    for r in rows {
        w.write_record(r).unwrap();
    }
    String::from_utf8(w.into_inner().unwrap()).unwrap()
}

/// Exact CI shrinking seed from `de141f0` Linux failure of `fuzz_events_wellformed`.
#[test]
fn fuzz_events_wellformed_regression_fffe_provider() {
    let evs =
        [FakeEvent { provider: "\u{fffe}".to_owned(), id: 0, level: 0, time: "0000-00-00T00:00:00.0Z".to_owned(), message: String::new() }];
    let xml = render_events(&evs);
    assert!(xml.chars().all(is_xml10_char), "{xml:?}");
    let out = parse_events(&xml, false).expect("regression seed must parse");
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].id, 0);
}

proptest! {
    #![proptest_config(ProptestConfig { failure_persistence: None, ..ProptestConfig::default() })]

    // ---- Event-log XML -------------------------------------------------------------------

    #[test]
    fn fuzz_events_random_text_never_panics(s in "\\PC{0,400}", security in any::<bool>()) {
        if let Ok(evs) = parse_events(&s, security) {
            prop_assert!(evs.len() <= MAX_EVENTS * 2);
        }
    }

    #[test]
    fn fuzz_events_wellformed(evs in prop::collection::vec(fake_event(), 0..30), security in any::<bool>()) {
        let xml = render_events(&evs);
        // render_events must only emit XML 1.0 Char (CI regression: provider "\u{fffe}").
        prop_assert!(xml.chars().all(is_xml10_char), "rendered XML contains a non-XML character");
        let out = parse_events(&xml, security).expect("well-formed event XML must parse");
        prop_assert_eq!(out.len(), evs.len().min(MAX_EVENTS * 2));
        for (got, want) in out.iter().zip(&evs) {
            prop_assert_eq!(got.id, want.id);
            prop_assert!(displayable(&got.source), "source not clean: {:?}", got.source);
            prop_assert!(displayable(&got.message), "message not clean: {:?}", got.message);
            prop_assert!(got.source.chars().count() <= 200);
            prop_assert!(got.message.chars().count() <= 4000);
            prop_assert!(displayable(&got.time));
        }
    }

    #[test]
    fn fuzz_events_mangled(evs in prop::collection::vec(fake_event(), 1..8), cut in any::<prop::sample::Index>(), junk in nasty_text()) {
        // Truncated or spliced XML must fail cleanly or parse, never panic.
        let xml = render_events(&evs);
        let mut at = cut.index(xml.len() + 1);
        while !xml.is_char_boundary(at) { at -= 1; }
        let spliced = format!("{}{}{}", &xml[..at], junk, &xml[at..]);
        let _ = parse_events(&xml[..at], false);
        let _ = parse_events(&spliced, true);
        // Entity and DTD tricks are refused.
        let dtd = format!("<!DOCTYPE x [<!ENTITY a \"{}\">]>{}", "x".repeat(10), xml);
        prop_assert!(parse_events(&dtd, false).is_err());
    }

    // ---- Windows Error Reporting files and the crash text -----------------------------------

    #[test]
    fn fuzz_wer_random_bytes_never_panic(b in prop::collection::vec(any::<u8>(), 0..800)) {
        let text = decode_wer(&b);
        if let Some(r) = parse_wer(&text) {
            prop_assert!(displayable(&r.kind) && displayable(&r.app) && displayable(&r.module) && displayable(&r.code) && displayable(&r.other));
            prop_assert!(r.kind.chars().count() <= 40 && r.app.chars().count() <= 120);
        }
    }

    #[test]
    fn fuzz_wer_structured(kind in nasty_text(), app in nasty_text(), module in nasty_text(), code in nasty_text(), time in any::<i64>(), utf16 in any::<bool>()) {
        let text = format!(
            "Version=1\nEventType={kind}\nEventTime={time}\nSig[0].Name=Application Name\nSig[0].Value={app}\nSig[3].Name=Fault Module Name\nSig[3].Value={module}\nSig[6].Name=Exception Code\nSig[6].Value={code}\n"
        );
        let bytes: Vec<u8> = if utf16 {
            let mut v = vec![0xFF, 0xFE];
            v.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
            v
        } else {
            text.into_bytes()
        };
        if let Some(r) = parse_wer(&decode_wer(&bytes)) {
            prop_assert!(displayable(&r.kind) && displayable(&r.app) && displayable(&r.module) && displayable(&r.code));
            prop_assert!(r.time >= 0);
        }
    }

    #[test]
    fn fuzz_crash_text_is_bounded_and_never_panics(
        evs in prop::collection::vec((any::<u32>(), nasty_text(), nasty_text()), 0..40),
        wer in prop::collection::vec((nasty_text(), nasty_text(), nasty_text()), 0..40),
    ) {
        let data = CrashData {
            events: evs.iter().enumerate().map(|(i, (id, src, msg))| Event { ts: i as i64, time: "t".into(), level: Level::Error, source: src.clone(), id: *id % 2000, message: msg.clone() }).collect(),
            wer: wer.iter().map(|(a, m, c)| WerReport { time: 0, kind: "APPCRASH".into(), app: a.clone(), version: String::new(), module: m.clone(), code: c.clone(), other: String::new() }).collect(),
            reliability: vec![Reliability::default(); 100],
            notes: vec![],
        };
        let t = crate::agent_tools::crash_text(&data);
        prop_assert!(t.chars().count() < 12_000, "{} chars", t.chars().count());
    }

    // ---- schtasks CSV ----------------------------------------------------------------------

    #[test]
    fn fuzz_schtasks_random_text_never_panics(s in "\\PC{0,600}") {
        let tasks = parse_schtasks_csv(&s);
        prop_assert!(tasks.len() <= MAX_TASKS);
        for t in &tasks {
            prop_assert!(valid_task_path(&t.path));
        }
    }

    #[test]
    fn fuzz_schtasks_structured(rows in csv_rows()) {
        let text = write_csv(&rows);
        let tasks = parse_schtasks_csv(&text);
        let mut want: Vec<String> = Vec::new();
        for r in &rows {
            let n = r[1].trim().to_owned();
            if n != "TaskName" && valid_task_path(&n) && !want.contains(&n) {
                want.push(n);
            }
        }
        prop_assert_eq!(tasks.len(), want.len());
        let mut seen = std::collections::HashSet::new();
        for t in &tasks {
            prop_assert!(valid_task_path(&t.path));
            prop_assert!(want.contains(&t.path), "unexpected task {:?}", t.path);
            prop_assert!(seen.insert(t.path.clone()), "duplicate task {:?}", t.path);
            for f in [t.status.as_str(), t.next_run.as_str(), t.last_run.as_str(), t.last_result.as_str(), t.author.as_str(), t.action.as_str(), t.run_as.as_str()]
            {
                prop_assert!(displayable(f), "field not clean: {f:?}");
                prop_assert!(f.chars().count() <= 2000);
            }
        }
    }

    // ---- Uninstall strings -----------------------------------------------------------------

    #[test]
    fn fuzz_uninstall_random_text(s in "\\PC{0,300}") {
        check_plan(&s)?;
    }

    #[test]
    fn fuzz_uninstall_structured(s in uninstall_string()) {
        check_plan(&s)?;
    }

    // ---- nvidia-smi output --------------------------------------------------------------

    #[test]
    fn fuzz_nvidia_smi_output(s in "\\PC{0,300}") {
        if let Ok(v) = crate::gpu::parse_smi(&s) {
            prop_assert!(!v.is_empty() && v.len() <= 8);
            for g in v {
                prop_assert!(g.name.chars().count() <= 64 && !g.name.chars().any(char::is_control));
                prop_assert!(g.util.is_none_or(|u| (0.0..=100.0).contains(&u)));
                prop_assert!(g.temp.is_none_or(|t| t.is_finite() && t >= 0.0));
            }
        }
    }

    #[test]
    fn fuzz_nvidia_smi_structured(f in proptest::collection::vec(prop_oneof![Just("[N/A]".to_owned()), Just("NaN".to_owned()), Just("-1".to_owned()), Just("1e99".to_owned()), "[0-9]{1,4}(\\.[0-9]{1,2})?", "\\PC{0,12}".prop_map(String::from)], 13)) {
        let line = f.iter().map(|x| x.replace(',', " ")).collect::<Vec<_>>().join(", ");
        let r = crate::gpu::parse_smi(&line);
        prop_assert!(r.is_ok());
    }


    // ---- URLs ------------------------------------------------------------------------------

    #[test]
    fn fuzz_urls(s in prop_oneof![url_like(), "\\PC{0,200}".prop_map(String::from)]) {
        match check_open_uri(&s) {
            Ok(OpenKind::Web) => {
                let lower = s.to_ascii_lowercase();
                prop_assert!(lower.starts_with("http://") || lower.starts_with("https://"));
                prop_assert!(s.len() <= MAX_URL);
                prop_assert!(!s.chars().any(|c| c.is_control() || c.is_whitespace() || c == '"'));
                let rest = &s[s.find("://").unwrap() + 3..];
                let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
                prop_assert!(!authority.is_empty() && !authority.contains('@'));
            }
            Ok(OpenKind::Settings) => {
                let lower = s.to_ascii_lowercase();
                prop_assert!(lower.starts_with("ms-settings:") || lower.starts_with("windowsdefender:"));
                prop_assert!(!s.contains("..") && !s.chars().any(char::is_whitespace));
            }
            Err(_) => {}
        }
        match normalize_user_url(&s) {
            Ok(Some(u)) => {
                prop_assert_eq!(check_open_uri(&u), Ok(OpenKind::Web));
                prop_assert!(!u.starts_with('-'));
                // Normalising twice changes nothing.
                prop_assert_eq!(normalize_user_url(&u), Ok(Some(u.clone())));
            }
            Ok(None) => prop_assert!(s.trim().is_empty()),
            Err(_) => {}
        }
    }

    // ---- Small helpers the launcher relies on ---------------------------------------------

    #[test]
    fn fuzz_final_path_and_compare(s in prop_oneof![
        "\\PC{0,80}".prop_map(String::from),
        "(\\\\\\\\\\?\\\\)?(UNC\\\\)?[A-Za-z]:\\\\[A-Za-z0-9 .\\\\]{0,30}",
    ]) {
        if let Some(p) = final_path_to_plain(&s) {
            prop_assert!(is_plain_local_path(&p));
        }
        prop_assert!(same_local_path(&s, &s));
        prop_assert!(same_local_path(&s, &s.to_uppercase()) == same_local_path(&s.to_uppercase(), &s));
    }

    #[test]
    fn fuzz_clip_text(s in nasty_text(), max in 0usize..64) {
        let c = clip_text(&s, max);
        prop_assert!(c.chars().count() <= max);
        prop_assert!(displayable(&c));
        // Separators become spaces — never deleted so neighbouring tokens stay split.
        if s.contains('\t') || s.contains('\n') || s.contains('\r') {
            prop_assert!(!c.chars().any(|ch| matches!(ch, '\t' | '\n' | '\r')));
        }
    }

    #[test]
    fn fuzz_wintrust_codes(code in any::<u32>()) {
        let sig = classify_wintrust(code);
        prop_assert!(sig != FileSig::NotChecked && sig != FileSig::SignedCatalog);
        prop_assert_eq!(sig == FileSig::Signed, code == 0);
    }
}

/// Separators used between a program path and marker-bearing arguments.
fn command_separator() -> impl Strategy<Value = String> {
    prop_oneof![
        Just(" ".to_owned()),
        Just("\t".to_owned()),
        Just("\n".to_owned()),
        Just("\r".to_owned()),
        Just("\r\n".to_owned()),
        Just("\u{00A0}".to_owned()),
        Just("\u{2000}".to_owned()),
        Just("\u{2003}".to_owned()),
        Just("\u{200B}".to_owned()),
        Just("\u{200C}".to_owned()),
        Just("\u{3000}".to_owned()),
        Just("\u{202E}".to_owned()),
        Just(" \t ".to_owned()),
        Just("\t\t".to_owned()),
    ]
}

fn program_seed() -> impl Strategy<Value = String> {
    prop_oneof![
        Just(r"C:\Tools\agent.exe".to_owned()),
        Just(r"C:\Windows\System32\cmd.exe".to_owned()),
        Just(r"C:\Windows\System32\rundll32.exe".to_owned()),
        Just("powershell.exe".to_owned()),
        Just("rundll32.exe".to_owned()),
        Just(r"C:\Program Files\Vendor\app.exe".to_owned()),
        Just("prog.exe".to_owned()),
        Just(r"C:\Tools\runner".to_owned()),
    ]
}

fn arg_seed(marker: &'static str) -> impl Strategy<Value = String> {
    let m = marker.to_owned();
    prop_oneof![
        Just(format!("--token={m}")),
        Just(format!("/c C:\\Temp\\{m}\\backup.cmd")),
        // Live Microsoft logon-task shape: script also under system32 (longest `.cmd` used to win).
        Just(format!("/c C:\\WINDOWS\\system32\\{m}_logon.cmd")),
        Just(format!("/c C:\\Windows\\System32\\{m}_logon.cmd")),
        Just(format!("-File C:\\Temp\\{m}.ps1 -Token {m}")),
        Just(format!("x.dll,Entry {m}")),
        Just(format!("sub\\dir\\{m}.cfg")),
        Just(format!("DOMAIN\\{m} scripts\\helper.exe")),
        Just(m),
    ]
}

/// Live / review seeds that previously leaked through shape heuristics.
fn private_marker_seed_commands() -> Vec<String> {
    const P: &str = "PRIVATE_MARKER";
    vec![
        // Round 10 ChatGPT BLOCK: quoted positional args ending in .exe.
        format!(r#""C:\Tools\runner token={P} C:\Temp\helper.exe""#),
        format!(r#""C:\Tools\agent.exe --token={P}""#),
        format!(r#"C:\Windows\System32\cmd.exe /c C:\Temp\{P}\backup.cmd"#),
        format!(r#"C:\WINDOWS\system32\cmd.exe /c C:\WINDOWS\system32\{P}_logon.cmd"#),
        format!(r#""C:\Windows\System32\cmd.exe /c C:\Windows\System32\{P}_logon.cmd""#),
        format!(r#"C:\Tools\runner DOMAIN\{P} scripts\helper.exe"#),
        format!(r#"C:\Tools\runner {P} C:\Temp\helper.exe"#),
        format!(r#"C:\Tools\agent.exe--token={P}"#),
        format!("C:\\Tools\\agent.exe\t--token={P}"),
        format!("C:\\Tools\\agent.exe\u{00A0}--token={P}"),
        format!(r#"powershell.exe -File C:\Temp\{P}.ps1 -Token {P}"#),
        format!(r#"rundll32.exe x.dll,Entry {P}"#),
        format!(r#""C:\Tools\runner /c C:\Temp\{P}\backup.cmd""#),
        format!(r#""C:\Tools\runner DOMAIN\{P} scripts\helper.exe""#),
        // Round 12: `..` lets Windows resolve a real file while the text still carries args.
        format!(r"C:\Tools\x --token={P}\..\..\Windows\notepad.exe"),
        format!(r"C:/Tools/x --token={P}/../../Windows/notepad.exe"),
        format!(r"C:\Tools\x --token={P}\..\..\WINDOWS\NOTEPAD.EXE"),
        format!(r"C:\Tools\x --token={P}\..\Windows\notepad.exe."),
        format!(r"C:\Tools\x --token={P}\..\Windows\notepad.exe "),
        format!(r"C:\Tools\x --token={P}\.. \Windows\notepad.exe"),
        format!(r#""C:\Tools\x --token={P}\..\..\Windows\notepad.exe""#),
        format!(r"C:\Users\Alex Morgan\App\app.exe --token={P}"),
        format!(r"C:\Users\Ann.Marie\App\app.exe --token={P}"),
        format!(r"C:\Users\José María\App\app.exe --token={P}"),
        format!(r"C:\Users\Pat (Admin)\App\app.exe --token={P}"),
        format!(r"%USERPROFILE%\App\app.exe --token={P}"),
    ]
}

fn command_with_private_marker() -> impl Strategy<Value = String> {
    let generated = (program_seed(), command_separator(), arg_seed("PRIVATE_MARKER"), any::<bool>(), any::<bool>()).prop_map(
        |(program, sep, args, quote_program, quote_whole)| {
            let prog = if quote_program { format!("\"{program}\"") } else { program.clone() };
            if quote_whole {
                format!("\"{program}{sep}{args}\"")
            } else {
                format!("{prog}{sep}{args}")
            }
        },
    );
    prop_oneof![generated, proptest::sample::select(private_marker_seed_commands()),]
}

proptest! {
    // Default persistence writes shrinking seeds under proptest-regressions/fuzz_tests.txt so every
    // new leak found by review becomes a generator case on the next run.
    #![proptest_config(ProptestConfig::default())]

    /// Fail-closed: with an empty mock resolver, PRIVATE_MARKER never appears in the exported
    /// program. Marker text may appear only when it is part of a path the resolver confirms.
    #[test]
    fn fuzz_private_marker_never_exported_unless_resolver_confirms_path(cmd in command_with_private_marker()) {
        const PRIVATE: &str = "PRIVATE_MARKER";
        prop_assume!(cmd.contains(PRIVATE));
        std::env::set_var("SystemRoot", r"C:\Windows");
        let empty = crate::autoruns::MockProgramResolver::new();
        let out = crate::autoruns::program_from_command_with(&cmd, &empty);
        prop_assert!(!out.contains(PRIVATE), "empty resolver leaked from {cmd:?} → {out:?}");
        prop_assert!(!out.contains("--token"), "token leaked from {cmd:?} → {out:?}");

        // Confirming a path that itself contains the marker is the only allowed export of it.
        let confirmed = format!(r"C:\Tools\{PRIVATE}_ok.exe");
        let mock = crate::autoruns::MockProgramResolver::new().with_files(&[&confirmed]);
        let allowed_cmd = format!(r#""{confirmed}" --other=1"#);
        let allowed = crate::autoruns::program_from_command_with(&allowed_cmd, &mock);
        prop_assert_eq!(allowed.as_str(), confirmed.as_str());
        prop_assert!(allowed.contains(PRIVATE));

        // Traversal / arg-shaped text stays redacted even when a mock claims that exact string exists.
        for seed in private_marker_seed_commands() {
            if seed.contains("..") || seed.contains("--token") && seed.contains("notepad") {
                let hostile = crate::autoruns::MockProgramResolver::new()
                    .with_files(&[&seed, r"C:\Windows\notepad.exe", r"C:\Windows\NOTEPAD.EXE"]);
                let leaked = crate::autoruns::program_from_command_with(&seed, &hostile);
                prop_assert!(!leaked.contains(PRIVATE), "hostile resolver leaked from {seed:?} → {leaked:?}");
                prop_assert!(!leaked.contains("--token"), "hostile resolver kept args from {seed:?} → {leaked:?}");
            }
        }
    }

    /// Resolve-or-redact sanitiser: program + separator + marker args must never leak the marker
    /// through clip / registry clean / program_from_command / Know my PC / agent / schtasks paths.
    #[test]
    fn fuzz_command_sanitizer_never_leaks_marker_through_exports(
        program in program_seed(),
        sep in command_separator(),
        args in arg_seed("EXPORT_RAW_ARG_MARKER_ZZ9"),
        quote_program in any::<bool>(),
        quote_whole in any::<bool>(),
    ) {
        const MARKER: &str = "EXPORT_RAW_ARG_MARKER_ZZ9";
        const PRIVATE: &str = "PRIVATE_MARKER";
        std::env::set_var("SystemRoot", r"C:\Windows");
        let empty = crate::autoruns::MockProgramResolver::new();
        let prog = if quote_program { format!("\"{program}\"") } else { program.clone() };
        let raw = if quote_whole {
            format!("\"{program}{sep}{args}\"")
        } else {
            format!("{prog}{sep}{args}")
        };
        let mut variants = vec![
            raw.clone(),
            clip_text(&raw, 4000),
            crate::safety::clean_registry_text(&raw),
        ];
        variants.extend(private_marker_seed_commands());
        for cmd in &variants {
            let program_out = crate::autoruns::program_from_command_with(cmd, &empty);
            prop_assert!(!program_out.contains(MARKER), "program_from_command leaked from {cmd:?} → {program_out:?}");
            prop_assert!(!program_out.contains(PRIVATE), "PRIVATE_MARKER leaked from {cmd:?} → {program_out:?}");
            prop_assert!(!program_out.contains("--token"), "token leaked from {cmd:?} → {program_out:?}");

            let line = crate::know_ingest::format_task_index_line(r"\Test\Fuzz", &program_out, true, Some("Runs from a Temp folder"));
            prop_assert!(!line.contains(MARKER), "Know my PC leaked: {line}");
            prop_assert!(!line.contains(PRIVATE), "Know my PC PRIVATE leaked: {line}");

            if let Some(agent) = crate::agent_tools::format_flagged_task_line(r"\Test\Fuzz", "flag", &program_out, true) {
                prop_assert!(!agent.contains(MARKER), "agent prompt leaked: {agent}");
                prop_assert!(!agent.contains(PRIVATE), "agent PRIVATE leaked: {agent}");
            }

            let svc = crate::autoruns::service_program_with(cmd, &empty);
            prop_assert!(!svc.as_str().contains(MARKER), "service_program leaked from {cmd:?} → {svc:?}");
            prop_assert!(!svc.as_str().contains(PRIVATE), "service_program PRIVATE leaked from {cmd:?} → {svc:?}");

            // Explain this (services) must use the same sanitizer — never raw ImagePath args.
            let explained = crate::explain::service_with_program(
                &crate::manage::Service {
                    name: "DemoSvc".into(),
                    display: "Demo".into(),
                    state: "Running".into(),
                    start: "Auto".into(),
                    path: cmd.clone(),
                    ..crate::manage::Service::default()
                },
                &svc,
            );
            prop_assert!(!explained.text.contains(MARKER), "Explain this service leaked from {cmd:?}");
            prop_assert!(!explained.text.contains(PRIVATE), "Explain this service PRIVATE leaked from {cmd:?}");

            // Profile folder names with spaces, dots, unicode or parentheses must redact as one segment.
            for profile in ["Alex Morgan", "Ann.Marie", "José María", "Pat (Admin)"] {
                let profile_cmd = format!(r"C:\Users\{profile}\App\app.exe --token={MARKER}");
                let profile_program = crate::autoruns::program_from_command_with(&profile_cmd, &empty);
                prop_assert!(!profile_program.contains(MARKER), "profile command leaked marker: {profile_program}");
                let redacted = crate::agents::Redactor::default().apply(profile_program.as_str());
                for piece in profile.split_whitespace() {
                    let piece = piece.trim_matches(|c| c == '(' || c == ')');
                    if piece.chars().count() >= 3 {
                        prop_assert!(
                            !redacted.contains(piece),
                            "profile piece {piece:?} leaked from {profile_cmd:?} → {redacted:?}"
                        );
                    }
                }
                prop_assert!(!redacted.contains(profile), "profile name leaked: {redacted}");
            }
        }

        let action_cell = clip_text(&raw, 2000).replace('"', "\"\"");
        let csv = format!(
            "\"HostName\",\"TaskName\",\"Next Run Time\",\"Status\",\"Logon Mode\",\"Last Run Time\",\"Last Result\",\"Author\",\"Task To Run\",\"Start In\",\"Comment\",\"Scheduled Task State\",\"Idle Time\",\"Power Management\",\"Run As User\"\n\
\"PC\",\"\\Fuzz\\Sep\",\"N/A\",\"Ready\",\"Interactive only\",\"N/A\",\"0\",\"Demo\",\"{action_cell}\",\"N/A\",\"N/A\",\"Enabled\",\"\",\"\",\"SYSTEM\"\n"
        );
        for t in parse_schtasks_csv(&csv) {
            prop_assert!(!t.action.contains(MARKER), "schtasks action leaked: {}", t.action);
            prop_assert!(!t.action.contains(PRIVATE), "schtasks PRIVATE leaked: {}", t.action);
        }
    }
}

/// Invariants of an accepted uninstall plan.
fn check_plan(raw: &str) -> Result<(), TestCaseError> {
    let Ok(plan) = plan_uninstall(raw, &roots(), MSI, &vars) else { return Ok(()) };
    if plan.exe == MSI {
        let guid = plan.args.strip_prefix("/x ").unwrap_or("");
        prop_assert!(is_guid(guid), "MSI plan with bad args: {:?}", plan.args);
    } else {
        prop_assert!(is_plain_local_path(&plan.exe), "exe not a plain local path: {:?}", plan.exe);
        prop_assert!(plan.exe.to_ascii_lowercase().ends_with(".exe"));
        let stem = crate::safety::file_name(&plan.exe).to_ascii_lowercase();
        for denied in ["cmd.exe", "powershell.exe", "rundll32.exe", "mshta.exe", "msiexec.exe", "explorer.exe"] {
            prop_assert!(stem != denied, "denied program accepted: {:?}", plan.exe);
        }
        prop_assert!(plan.args.len() <= MAX_ARGS);
        prop_assert!(!plan.args.contains('\0'));
    }
    prop_assert_eq!(plan.signature, FileSig::NotChecked);
    // The launch re-plans from the displayed command line; it must come out the same.
    let again = plan_uninstall(&plan.command_line(), &roots(), MSI, &vars)
        .map_err(|e| TestCaseError::fail(format!("re-plan of {:?} failed: {e}", plan.command_line())))?;
    prop_assert_eq!(&again.exe, &plan.exe);
    prop_assert_eq!(&again.args, &plan.args);
    prop_assert_eq!(&again.trust, &plan.trust);
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Agents and LLM (v0.8.0)
// ---------------------------------------------------------------------------------------------

mod agents_fuzz {
    use proptest::prelude::*;

    use crate::agents::{
        build_prompt, parse_config, parse_result, valid_agent_id, valid_process_name, ActionKind, Redactor, Tool, ToolOutput, MAX_AGENTS,
        MAX_PROPOSED, MAX_RECOMMENDATIONS,
    };
    use crate::llm::{parse_settings, validate_base_url};

    const JSON_BITS: &[&str] = &[
        "{",
        "}",
        "[",
        "]",
        ",",
        ":",
        "\"",
        "null",
        "true",
        "1e999",
        "-1",
        "\"id\"",
        "\"name\"",
        "\"schedule\"",
        "\"kind\"",
        "\"every_minutes\"",
        "\"minutes\"",
        "\"weekly\"",
        "\"weekday\"",
        "\"steps\"",
        "\"system_snapshot\"",
        "\"allowed_actions\"",
        "\"restart_service\"",
        "\"lower_priority\"",
        "\"agents\"",
        "\"version\"",
        "\"summary\"",
        "\"severity\"",
        "\"critical\"",
        "\"proposed_actions\"",
        "\"action\"",
        "\"target\"",
        "\"pid\"",
        "\"WinDefend\"",
        "\"lsass.exe\"",
        "\"chrome.exe\"",
        "4",
        "14212",
        "\"../x\"",
        "\"a\\u0000b\"",
        "\"\u{202E}exe.txt\"",
        "```json",
        "<<<END_TOOL_DATA id=0>>>",
        " ",
        "\n",
    ];

    fn jsonish() -> impl Strategy<Value = String> {
        prop::collection::vec(prop::sample::select(JSON_BITS), 0..60).prop_map(|v| v.concat())
    }

    proptest! {
        #[test]
        fn fuzz_agent_config_never_panics(s in prop_oneof![any::<String>(), jsonish()]) {
            if let Ok((agents, _)) = parse_config(&s) {
                prop_assert!(agents.len() <= MAX_AGENTS);
                let mut ids: Vec<&str> = agents.iter().map(|a| a.id.as_str()).collect();
                for a in &agents {
                    prop_assert!(valid_agent_id(&a.id));
                    prop_assert!(a.validate().is_ok());
                }
                ids.sort();
                ids.dedup();
                prop_assert_eq!(ids.len(), agents.len());
            }
        }

        #[test]
        fn fuzz_agent_config_structured(id in "[a-z0-9-]{0,45}", minutes in 0u32..3000, hour in 0u8..30, steps in prop::collection::vec(0usize..10, 0..12)) {
            let steps: Vec<String> = steps.iter().map(|i| format!("\"{}\"", Tool::ALL[*i].id())).collect();
            let text = format!(
                r#"{{"version":1,"agents":[{{"id":"{id}","name":"x","schedule":{{"kind":"every_minutes","minutes":{minutes}}},"steps":[{}]}},{{"id":"{id}","name":"y","schedule":{{"kind":"daily","hour":{hour},"minute":0}}}}]}}"#,
                steps.join(",")
            );
            let (agents, problems) = parse_config(&text).map_err(TestCaseError::fail)?;
            prop_assert!(agents.len() <= 1, "duplicate ids accepted");
            prop_assert_eq!(agents.len() + problems.len(), 2);
        }

        #[test]
        fn fuzz_llm_answer_parsing(s in prop_oneof![any::<String>(), jsonish()], allow_lower in any::<bool>(), allow_restart in any::<bool>()) {
            let mut allowed = Vec::new();
            if allow_lower { allowed.push(ActionKind::LowerPriority); }
            if allow_restart { allowed.push(ActionKind::RestartService); }
            let r = parse_result(&s, &allowed);
            prop_assert!(!r.summary.trim().is_empty());
            prop_assert!(r.recommendations.len() <= MAX_RECOMMENDATIONS);
            prop_assert!(r.proposed_actions.len() <= MAX_PROPOSED);
            for p in &r.proposed_actions {
                prop_assert!(allowed.contains(&p.kind), "an action that is not allowed got through");
                prop_assert!(p.created.is_none(), "the start time must never come from the model");
                match p.kind {
                    ActionKind::LowerPriority => {
                        prop_assert!(valid_process_name(&p.target));
                        prop_assert!(p.pid.is_some_and(|x| x > 4));
                        prop_assert_eq!(crate::procs::protection(p.pid.unwrap_or(0), &p.target), crate::procs::Protection::None);
                    }
                    ActionKind::RestartService => {
                        prop_assert!(crate::safety::valid_service_name(&p.target));
                        prop_assert!(!crate::manage::service_protected(&p.target));
                    }
                }
            }
        }

        #[test]
        fn fuzz_prompt_data_cannot_close_its_fence(data in prop_oneof![any::<String>(), jsonish()]) {
            let out = ToolOutput { tool: Tool::EventErrors, ok: true, text: data, millis: 0 };
            let p = build_prompt("task", &[out], &[], None);
            // Exactly one opening and one closing marker: the data cannot add or end blocks.
            prop_assert_eq!(p.user.matches("<<<TOOL_DATA").count(), 1);
            prop_assert_eq!(p.user.matches("<<<END_TOOL_DATA").count(), 1);
            prop_assert!(p.user.chars().count() <= crate::agents::MAX_PROMPT_CHARS + 1_000);
        }

        #[test]
        fn fuzz_redaction(
            user in prop_oneof![
                "[A-Za-z]{3,12}".prop_map(|s| s.to_owned()),
                Just("Alex Morgan".to_owned()),
                Just("Ann.Marie".to_owned()),
                Just("José María".to_owned()),
                Just("Pat (Admin)".to_owned()),
                Just("Alex O'Connor".to_owned()),
                Just("Ann `Ace`".to_owned()),
                Just("Pat \"Admin\"".to_owned()),
                Just("Sam&Lee".to_owned()),
                Just("50%User".to_owned()),
                Just("Pat!".to_owned()),
                Just("User#1".to_owned()),
            ],
            text in any::<String>(),
        ) {
            let r = Redactor::new(&user, "");
            let input = format!("{text} C:\\Users\\{user}\\x {user}@corp.example 10.1.2.3 {text} %USERPROFILE%\\AppData");
            let out = r.apply(&input);
            prop_assert!(!out.contains("10.1.2.3"));
            let path = format!("\\Users\\{user}\\");
            let mail = format!("{}@corp", user.to_ascii_lowercase());
            prop_assert!(!out.contains(&path), "profile path leaked: {out}");
            prop_assert!(!out.contains("%USERPROFILE%"), "USERPROFILE token leaked: {out}");
            let mail_ok = user.chars().all(|c| c.is_ascii_alphanumeric() || "._%+-".contains(c));
            if mail_ok {
                prop_assert!(!out.to_ascii_lowercase().contains(&mail));
            }
            if user.contains(' ') {
                if let Some(last) = user.split_whitespace().last() {
                    let last = last.trim_matches(|c| c == '(' || c == ')');
                    if last.chars().count() >= 3 {
                        prop_assert!(!out.contains(&format!("\\Users\\{user}")), "spaced profile leaked: {out}");
                    }
                }
            }
        }

        /// Generic `\Users\` rule on every drive / Windows.old / UNC / `\\?\` prefix, plus catalog roots.
        #[test]
        fn fuzz_users_segment_on_any_prefix(
            name in "[A-Za-z][A-Za-z0-9 '_-]{2,16}",
            prefix in prop_oneof![
                Just(r"D:\Users\".to_owned()),
                Just(r"C:\Windows.old\Users\".to_owned()),
                Just(r"\\?\C:\Users\".to_owned()),
                Just(r"\\server\share\Users\".to_owned()),
                Just(r"E:\Documents and Settings\".to_owned()),
            ],
        ) {
            let input = format!(r"{prefix}{name}\Documents\a.txt");
            let out = crate::profiles::ExportMap::default().redact_path(&input);
            prop_assert!(!out.contains(&name), "name leaked in {out} from {input}");
            prop_assert!(out.contains("<profile>") || out.contains("<profile-") || out.contains("<current profile>"), "{out}");
            let red = crate::agents::Redactor::default().apply(&input);
            prop_assert!(!red.contains(&name), "redactor leaked {name} in {red}");
            prop_assert!(red.contains("<user>"), "{red}");
        }

        #[test]
        fn fuzz_base_url(s in prop_oneof![
            any::<String>(),
            "(https?|ftp|file|javascript)://[a-z0-9.@:\\[\\]%/?#_-]{0,40}",
        ]) {
            if let Ok(u) = validate_base_url(&s) {
                prop_assert!(u.url.starts_with("https://") || (u.url.starts_with("http://") && u.local));
                prop_assert!(!u.url.contains('@') && !u.url.contains('?') && !u.url.contains('#'));
                prop_assert!(!u.url.ends_with('/'));
                prop_assert!(u.url.is_ascii() && !u.url.chars().any(|c| c.is_whitespace() || c.is_control()));
                // Normalising is stable.
                prop_assert_eq!(validate_base_url(&u.url).map(|x| x.url), Ok(u.url.clone()));
            }
        }

        #[test]
        fn fuzz_settings(s in prop_oneof![any::<String>(), jsonish()]) {
            if let Ok(st) = parse_settings(&s) {
                prop_assert!(st.validate().is_ok());
            }
        }
    }
}

mod know_fuzz {
    use proptest::prelude::*;

    use crate::know_ingest::{chunk_with, docx_text, extract_bytes, glob_match, html_to_text, scrub_secrets, zip_read, MAX_FILE_CHUNKS};
    use crate::knowledge::{cited_numbers, Index};

    fn html_bits() -> impl Strategy<Value = String> {
        prop::collection::vec(
            prop_oneof![
                Just("<".to_owned()),
                Just(">".to_owned()),
                Just("</script".to_owned()),
                Just("<script>".to_owned()),
                Just("<style".to_owned()),
                Just("<!--".to_owned()),
                Just("-->".to_owned()),
                Just("&amp;".to_owned()),
                Just("é".to_owned()),
                Just("😀".to_owned()),
                Just("<p>".to_owned()),
                "[a-zA-Z ]{0,6}",
            ],
            0..40,
        )
        .prop_map(|v| v.concat())
    }

    fn secret_bits() -> impl Strategy<Value = String> {
        prop::collection::vec(
            prop_oneof![
                Just("password".to_owned()),
                Just("Token".to_owned()),
                Just("api_key".to_owned()),
                Just("authorization".to_owned()),
                Just("--password ".to_owned()),
                Just("://".to_owned()),
                Just("@".to_owned()),
                Just("Bearer ".to_owned()),
                Just("AccountKey".to_owned()),
                Just("日本".to_owned()),
                Just(": ".to_owned()),
                Just("=".to_owned()),
                Just("\"".to_owned()),
                Just("'".to_owned()),
                Just(" ".to_owned()),
                Just("é".to_owned()),
                Just("ghp_".to_owned()),
                Just("eyJ".to_owned()),
                Just(".".to_owned()),
                "[a-zA-Z0-9_]{0,12}",
            ],
            0..30,
        )
        .prop_map(|v| v.concat())
    }

    proptest! {
        #[test]
        fn fuzz_index_loader_never_panics(b in prop::collection::vec(any::<u8>(), 0..600)) {
            let _ = Index::from_bytes(&b);
        }

        #[test]
        fn fuzz_index_loader_behind_a_valid_magic(h in prop::collection::vec(any::<u8>(), 0..300), declared in prop_oneof![Just(None), any::<u64>().prop_map(Some)]) {
            let mut v = b"WTKNOW01".to_vec();
            v.extend_from_slice(&declared.unwrap_or(h.len() as u64).to_le_bytes());
            v.extend(h);
            let _ = Index::from_bytes(&v);
        }

        #[test]
        fn fuzz_zip_and_docx_never_panic(b in prop::collection::vec(any::<u8>(), 0..600)) {
            let _ = zip_read(&b, "word/document.xml", 1 << 20);
            let _ = docx_text(&b);
            let _ = extract_bytes(&b, "docx");
        }

        #[test]
        fn fuzz_chunker_respects_its_limits(s in "\\PC{0,3000}", target in 10usize..400, overlap in 0usize..300) {
            let c = chunk_with(&s, target, overlap);
            prop_assert!(c.len() <= MAX_FILE_CHUNKS);
            prop_assert!(c.iter().all(|x| x.chars().count() <= target && !x.trim().is_empty()));
        }

        #[test]
        fn fuzz_glob_never_panics_and_star_star_matches_everything(p in "[a-z*?/.]{0,12}", t in "[a-z/.]{0,20}") {
            let _ = glob_match(&p, &t);
            prop_assert!(glob_match("**", &t));
        }

        #[test]
        fn fuzz_scrub_never_panics_and_removes_what_follows_a_password(s in secret_bits(), tail in "[a-z0-9]{8,16}") {
            let _ = scrub_secrets(&s);
            let (o, n) = scrub_secrets(&format!("password = {tail}"));
            prop_assert!(!o.contains(&tail) && n == 1);
        }

        #[test]
        fn fuzz_html_never_panics(s in html_bits(), raw in "\\PC{0,200}") {
            let _ = html_to_text(&s);
            let _ = html_to_text(&raw);
            let _ = extract_bytes(s.as_bytes(), "html");
        }

        #[test]
        fn fuzz_embed_reply_is_all_or_nothing(s in prop_oneof![any::<String>(), "\\{\"embeddings\": ?\\[(\\[[0-9., e-]{0,20}\\],?){0,4}\\]\\}"], n in 0usize..5) {
            if let Ok(v) = crate::llm::parse_embed_reply(&s, n) {
                prop_assert_eq!(v.len(), n);
                prop_assert!(v.iter().all(|x| !x.is_empty() && x.len() == v[0].len() && x.iter().all(|f| f.is_finite())));
            }
        }

        #[test]
        fn fuzz_citation_numbers(s in "\\PC{0,200}") {
            prop_assert!(cited_numbers(&s).iter().all(|n| *n >= 1));
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Duplicate apps and the Office launcher (v0.9.2)
// ---------------------------------------------------------------------------------------------

mod v092_fuzz {
    use proptest::prelude::*;

    use super::{displayable, nasty_text, roots, uninstall_string, vars, MSI};
    use crate::dupes::{self, plan_for};
    use crate::office::{self, App, Found, Mode};
    use crate::safety::{is_guid, is_plain_local_path};

    proptest! {
        /// Whatever a program writes into its UninstallString / QuietUninstallString, the plan that
        /// comes out is either a refusal or a plain local .exe (never a shell) or msiexec with a
        /// real product code and the two fixed switches.
        #[test]
        fn fuzz_plan_for(quiet in uninstall_string(), normal in uninstall_string(), use_quiet in any::<bool>()) {
            let mut e = dupes::tests::entry("App", "1.0", "Pub");
            e.quiet_uninstall = use_quiet.then_some(quiet);
            e.uninstall = Some(normal);
            if let Ok(plan) = plan_for(&e, &roots(), MSI, &vars) {
                if plan.exe == MSI {
                    let rest = plan.args.strip_prefix("/x ").unwrap_or("");
                    let guid = rest.strip_suffix(" /passive /norestart").unwrap_or("");
                    prop_assert!(is_guid(guid), "{:?}", plan.args);
                } else {
                    prop_assert!(is_plain_local_path(&plan.exe));
                    let name = crate::safety::file_name(&plan.exe).to_ascii_lowercase();
                    for denied in ["cmd.exe", "powershell.exe", "pwsh.exe", "rundll32.exe", "mshta.exe", "wscript.exe", "cscript.exe", "explorer.exe"] {
                        prop_assert!(name != denied, "{:?}", plan.exe);
                    }
                }
                prop_assert!(!plan.args.contains('\0'));
            }
        }

        #[test]
        fn fuzz_names_normalise_safely(name in nasty_text(), publisher in nasty_text()) {
            let n = dupes::normalize_name(&name);
            let p = dupes::normalize_publisher(&publisher);
            // idempotent enough to be a stable grouping key, and never longer than the input
            prop_assert_eq!(dupes::normalize_name(&n), dupes::normalize_name(&n));
            prop_assert!(n.chars().count() <= name.chars().count() + 2);
            prop_assert!(p.chars().count() <= publisher.chars().count() + 2);
            prop_assert!(!n.contains('\n') && !p.contains('\n'));
        }

        #[test]
        fn fuzz_audit_lines_cannot_forge_a_second_line(a in nasty_text(), b in nasty_text(), c in nasty_text()) {
            let line = dupes::audit_line("2026-12-02 09:00:00", &a, &b, &c);
            prop_assert!(!line.contains('\n') && !line.contains('\r'));
        }

        #[test]
        fn fuzz_version_compare_is_total(a in "[0-9a-zA-Z._ -]{0,24}", b in "[0-9a-zA-Z._ -]{0,24}") {
            let (x, y) = (dupes::cmp_version(&a, &b), dupes::cmp_version(&b, &a));
            prop_assert_eq!(x.map(std::cmp::Ordering::reverse), y);
        }

        #[test]
        fn fuzz_office_mru_items(s in prop_oneof![
            "\\PC{0,200}".prop_map(String::from),
            "\\[F[0-9A-F]{8}\\]\\[T[0-9A-F]{16}\\]\\[O[0-9A-F]{8}\\]\\*\\PC{0,60}".prop_map(String::from),
        ]) {
            if let Some((path, _)) = office::parse_mru_item(&s) {
                prop_assert!(s.ends_with(&path));
                // whatever the list holds, nothing but a plain local Office document can be launched from it
                let w = Found { app: App::Word, path: std::path::PathBuf::from(r"C:\Program Files\Microsoft Office\root\Office16\WINWORD.EXE"), store: false };
                if let Ok((_, args)) = office::launch_command(&w, &Mode::Open(path.clone()), r"C:\Windows") {
                    prop_assert!(is_plain_local_path(&args[0]));
                    prop_assert!(office::recent_ok(App::Word, &args[0]));
                    prop_assert!(displayable(&args[0]));
                }
            }
        }

        #[test]
        fn fuzz_office_launch_never_builds_anything_else(path in "\\PC{0,120}", file in "\\PC{0,120}", store in any::<bool>()) {
            for app in office::ALL {
                let f = Found { app, path: std::path::PathBuf::from(&path), store };
                for mode in [Mode::Normal, Mode::Safe, Mode::Open(file.clone())] {
                    if let Ok((program, args)) = office::launch_command(&f, &mode, r"C:\Windows") {
                        if store {
                            prop_assert_eq!(program, r"C:\Windows\explorer.exe");
                            prop_assert_eq!(args, vec![office::TEAMS_AUMID.to_owned()]);
                        } else {
                            prop_assert!(is_plain_local_path(&program));
                            prop_assert!(crate::safety::file_name(&program).eq_ignore_ascii_case(app.exe()));
                            prop_assert!(args.len() <= 1);
                            if let Some(a) = args.first() {
                                prop_assert!(a == "/safe" || is_plain_local_path(a));
                            }
                        }
                    }
                }
            }
        }
    }
}
