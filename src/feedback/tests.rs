use super::*;

fn red() -> Redactor {
    Redactor::new("dana", "DANA-LAPTOP")
}

fn bug() -> Draft {
    Draft {
        kind: Kind::Bug,
        title: "Software list is empty".into(),
        description: "The list stayed empty. File: C:\\Users\\dana\\Documents\\notes.txt, mail dana.smith@example.com".into(),
        steps: "1. Open Software\n2. Wait\nOn DANA-LAPTOP at 192.168.1.20 (mac 00:1A:2B:3C:4D:5E)".into(),
        ..Draft::default()
    }
}

#[test]
fn personal_details_are_removed_from_every_part_of_the_report() {
    let mut d = bug();
    d.include_details = true;
    d.details = "Windows: 11\nUser dana on DANA-LAPTOP\nC:\\Users\\dana\\AppData\\Local\\x\nSelf-healing log: ip 10.0.0.7".into();
    d.context = "Error on the Software page for D:\\x C:/Users/Dana/Desktop and dana@mail.test".into();
    let body = build_body(&d, "0.9.6", &red());
    let title = full_title(Kind::Bug, "dana's PC DANA-LAPTOP crashed", &red());
    let link = issue_link(Kind::Bug, &title, &body);
    for text in [body.as_str(), title.as_str(), link.url.as_str()] {
        let low = text.to_ascii_lowercase();
        for secret in ["dana", "192.168.1.20", "00:1a:2b", "example.com", "mail.test", "10.0.0.7"] {
            assert!(!low.contains(secret) && !low.contains(&pct(secret).to_ascii_lowercase()), "{secret} leaked into: {text}");
        }
    }
    assert!(body.contains(r"C:\Users\<user>\Documents\notes.txt"));
    assert!(body.contains("<pc>"));
    assert!(body.contains("<user>"));
}

#[test]
fn the_redactor_follows_the_real_account_names() {
    // The app builds its redactor from the environment; this checks the same constructor path.
    let r = Redactor::new("j.rivera", "RIVERA-PC");
    let mut d = bug();
    d.description = "j.rivera typed this on RIVERA-PC".into();
    let b = build_body(&d, "0.9.6", &r);
    assert!(!b.contains("rivera") && !b.contains("RIVERA"));
}

#[test]
fn the_body_has_the_sections_of_the_issue_templates() {
    let b = build_body(&bug(), "0.9.6", &red());
    for h in ["### Type\n\nBug", "### What happened", "### Steps to reproduce"] {
        assert!(b.contains(h), "{h}\n{b}");
    }
    assert!(!b.contains("### Rating") && !b.contains("### System details") && !b.contains("### Context"));
    assert!(b.contains("0.9.6 (beta)"));

    let mut f = Draft { kind: Kind::Feedback, title: "Nice".into(), description: "Clear".into(), rating: 4, ..Draft::default() };
    f.steps = "ignored for feedback".into();
    let b = build_body(&f, "0.9.6", &red());
    assert!(b.contains("### Your feedback") && b.contains("### Rating\n\n4 / 5") && !b.contains("Steps to reproduce"));
    f.rating = 0;
    assert!(!build_body(&f, "0.9.6", &red()).contains("### Rating"));
    // A rating is only for Feedback.
    f.kind = Kind::Idea;
    f.rating = 5;
    f.clamp();
    assert_eq!(f.rating, 0);
}

#[test]
fn system_details_are_only_included_when_ticked_and_cannot_break_out_of_their_block() {
    let mut d = bug();
    d.details = "App: x\n``` # Injected heading".into();
    assert!(!build_body(&d, "0.9.6", &red()).contains("System details"));
    d.include_details = true;
    let b = build_body(&d, "0.9.6", &red());
    assert!(b.contains("### System details\n\n```text\nApp: x"));
    assert_eq!(b.matches("```").count(), 2, "{b}");
}

#[test]
fn titles_get_one_prefix_and_no_line_breaks() {
    let r = Redactor::default();
    assert_eq!(full_title(Kind::Bug, "  Crash\non   start ", &r), "[Bug]: Crash on start");
    assert_eq!(full_title(Kind::Idea, "[Idea]: dark mode", &r), "[Idea]: dark mode");
    assert_eq!(full_title(Kind::Question, "", &r), "");
    assert!(full_title(Kind::Feedback, &"x".repeat(500), &r).chars().count() <= TITLE_MAX);
}

#[test]
fn percent_encoding_is_exact() {
    assert_eq!(pct("a b&c=d#e\n"), "a%20b%26c%3Dd%23e%0A");
    assert_eq!(pct("é€😀"), "%C3%A9%E2%82%AC%F0%9F%98%80");
    assert_eq!(pct("AZaz09-_.~"), "AZaz09-_.~");
    assert_eq!(pct("100% sure"), "100%25%20sure");
}

#[test]
fn a_short_report_goes_into_the_link_whole() {
    let body = build_body(&bug(), "0.9.6", &red());
    let l = issue_link(Kind::Bug, "[Bug]: Software list is empty", &body);
    assert!(!l.truncated);
    assert!(l.url.starts_with("https://github.com/KrishnaDistributedcomputing/local-ai-pc-manager/issues/new?title=%5BBug%5D%3A%20Software%20list%20is%20empty&labels=bug&body="));
    assert!(l.url.len() <= URL_BUDGET);
    // Decoding the body part gives the text back.
    let enc = l.url.split("&body=").nth(1).unwrap();
    assert_eq!(unpct(enc), body);
    // The app's own address check accepts it.
    assert_eq!(crate::safety::check_open_uri(&l.url), Ok(crate::safety::OpenKind::Web));
}

fn unpct(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            out.push(u8::from_str_radix(&s[i + 1..i + 3], 16).unwrap());
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8(out).unwrap()
}

#[test]
fn a_long_report_is_cut_to_fit_and_says_to_paste_it() {
    for text in ["word ".repeat(2000), "é😀€ ".repeat(900), "line\n".repeat(1500)] {
        let d = Draft { description: text.clone(), title: "t".into(), ..Draft::default() };
        let body = build_body(&d, "0.9.6", &red());
        let l = issue_link(Kind::Bug, "[Bug]: t", &body);
        assert!(l.truncated);
        assert!(l.url.len() <= URL_BUDGET, "{} chars", l.url.len());
        assert_eq!(crate::safety::check_open_uri(&l.url), Ok(crate::safety::OpenKind::Web));
        // No half-written escape sequence at the end of the kept text.
        let enc = l.url.split("&body=").nth(1).unwrap();
        let decoded = unpct(enc);
        assert!(decoded.ends_with(CUT_NOTE));
        assert!(body.starts_with(decoded.trim_end_matches(CUT_NOTE).trim_end_matches(char::is_whitespace).get(..20).unwrap_or("")));
    }
}

#[test]
fn a_huge_title_still_leaves_room_for_the_body() {
    let title = "界".repeat(TITLE_MAX);
    let l = issue_link(Kind::Idea, &title, &"x".repeat(5000));
    assert!(l.url.len() <= URL_BUDGET);
    assert!(l.url.contains("labels=enhancement"));
    assert!(l.truncated);
    assert!(l.url.split("&body=").nth(1).unwrap().len() > 300);
}

#[test]
fn labels_match_the_issue_templates() {
    let labels: Vec<&str> = Kind::ALL.iter().map(|k| k.github_label()).collect();
    assert_eq!(labels, ["bug", "enhancement", "question", "feedback"]);
    // The files in .github/ISSUE_TEMPLATE must carry the same labels and title prefixes.
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join(".github/ISSUE_TEMPLATE");
    for (file, kind) in [
        ("bug_report.yml", Kind::Bug),
        ("feature_request.yml", Kind::Idea),
        ("question.yml", Kind::Question),
        ("feedback.yml", Kind::Feedback),
    ] {
        let t = std::fs::read_to_string(dir.join(file)).unwrap_or_else(|e| panic!("{file}: {e}"));
        assert!(t.contains(&format!("labels: [\"{}\"]", kind.github_label())), "{file} label");
        assert!(t.contains(&format!("title: \"{}\"", kind.title_prefix())), "{file} title prefix");
    }
    let cfg = std::fs::read_to_string(dir.join("config.yml")).unwrap();
    assert!(cfg.contains("blank_issues_enabled: true"));
}

#[test]
fn details_list_the_things_that_help_and_nothing_secret() {
    let i = DetailsInput {
        app_version: "0.9.6".into(),
        windows: Some("Microsoft Windows 11 Pro 24H2 (build 26100.2314)".into()),
        cpu: Some("Demo CPU, 14 / 20 cores".into()),
        ram_bytes: 32 * 1_073_741_824,
        gpus: vec![("Demo GPU".into(), Some(8 * 1_073_741_824), "555.01".into())],
        page: "Software".into(),
        provider: "Ollama".into(),
        model: "llama3.2:3b".into(),
        cloud: false,
        heal_lines: vec![heal_line("2026-12-02 14:20", "fixed", "ollama", "started   Ollama\nfor dana")],
    };
    let t = build_details(&i);
    for want in [
        "App: Local AI PC Manager 0.9.6 (beta)",
        "Windows: Microsoft Windows 11 Pro 24H2 (build 26100.2314)",
        "CPU: Demo CPU",
        "RAM: 32.0 GB",
        "GPU: Demo GPU, 8.0 GB VRAM, driver 555.01",
        "Page: Software",
        "AI provider: Ollama, on this PC, model: llama3.2:3b",
        "2026-12-02 14:20 fixed ollama: started Ollama for dana",
    ] {
        assert!(t.contains(want), "{want}\n{t}");
    }
    // The details never contain API keys, URLs or the base address of a model server.
    assert!(!t.to_ascii_lowercase().contains("http") && !t.to_ascii_lowercase().contains("key"));
    // ... and the report built from them has the user name replaced.
    let mut d = Draft { include_details: true, details: t, ..bug() };
    d.clamp();
    assert!(!build_body(&d, "0.9.6", &red()).to_ascii_lowercase().contains("dana"));
}

#[test]
fn details_without_a_gpu_or_inventory_say_so() {
    let t = build_details(&DetailsInput {
        app_version: "0.9.6".into(),
        page: "Dashboard".into(),
        cloud: true,
        provider: "OpenAI-compatible".into(),
        ..DetailsInput::default()
    });
    assert!(t.contains("Windows: not read yet") && t.contains("GPU: none found"));
    assert!(t.contains("OpenAI-compatible, cloud, model: no model chosen") && t.contains("Self-healing log: nothing recorded"));
}

#[test]
fn the_draft_round_trips_and_a_bad_file_is_ignored() {
    let dir = std::env::temp_dir().join(format!("wt-feedback-draft-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let p = dir.join("feedback-draft.json");
    assert_eq!(load_draft_from(&p), Draft::default());
    let mut d = bug();
    d.rating = 3;
    d.kind = Kind::Feedback;
    d.include_details = true;
    save_draft_to(&p, &d).unwrap();
    let back = load_draft_from(&p);
    assert_eq!(back.title, d.title);
    assert_eq!(back.kind, Kind::Feedback);
    assert_eq!(back.rating, 3);
    assert!(back.include_details);
    assert!(!p.with_extension("json.tmp").exists());
    // Damaged JSON, an oversized file and out-of-range values.
    std::fs::write(&p, "{ not json").unwrap();
    assert_eq!(load_draft_from(&p), Draft::default());
    std::fs::write(&p, "x".repeat(200_000)).unwrap();
    assert_eq!(load_draft_from(&p), Draft::default());
    std::fs::write(&p, format!("{{\"kind\":\"feedback\",\"rating\":99,\"title\":\"{}\",\"unknown\":1}}", "a".repeat(1000))).unwrap();
    let c = load_draft_from(&p);
    assert_eq!(c.rating, 5);
    assert_eq!(c.title.chars().count(), TITLE_MAX);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn reports_are_saved_as_new_files_with_safe_names() {
    let dir = std::env::temp_dir().join(format!("wt-feedback-save-{}", std::process::id())).join("feedback");
    let _ = std::fs::remove_dir_all(dir.parent().unwrap());
    let a = save_report_in(&dir, Kind::Bug, "2026-12-04 06:24", "[Bug]: x", "body one").unwrap();
    let b = save_report_in(&dir, Kind::Bug, "2026-12-04 06:24", "[Bug]: x", "body two").unwrap();
    assert_ne!(a, b);
    assert_eq!(a.file_name().unwrap(), "feedback-20261204-0624-bug.md");
    assert_eq!(b.file_name().unwrap(), "feedback-20261204-0624-bug-1.md");
    let t = std::fs::read_to_string(&a).unwrap();
    assert!(t.starts_with("Title: [Bug]: x\nLabels: bug\n\nbody one"));
    assert_eq!(std::fs::read_to_string(&b).unwrap().lines().last(), Some("body two"));
    assert_eq!(report_file_name(Kind::Idea, "garbage", 0), "feedback-unknown-time-enhancement.md");
    let _ = std::fs::remove_dir_all(dir.parent().unwrap());
}

#[test]
fn missing_parts_are_named() {
    let mut d = Draft::default();
    assert_eq!(d.missing(), Some("Add a short title."));
    d.title = "x".into();
    assert_eq!(d.missing(), Some("Say what happened."));
    d.kind = Kind::Question;
    assert_eq!(d.missing(), Some("Write your question."));
    d.description = "why?".into();
    assert_eq!(d.missing(), None);
    assert!(!d.is_blank());
}

#[test]
fn nothing_in_the_module_reaches_the_network() {
    // The only thing done with the link is to hand it to the system's browser; this module has no HTTP client.
    let src = include_str!("../feedback.rs");
    let code = src.split("#[cfg(test)]").next().unwrap();
    for banned in ["ureq", "TcpStream", "std::net", "Command::new"] {
        assert!(!code.contains(banned), "{banned}");
    }
}
