//! One-click setup for the GPU Trainer (v0.9.3).
//!
//! What it does, in order, when you press "Set up and start":
//! 1. **Detect** what this PC has: the NVIDIA GPU, WSL2 with a Linux distribution that has
//!    `python3` + `venv` and can see the GPU (CUDA), or else a Windows Python.
//! 2. **Write the bundled job** (a tiny QLoRA fine-tune of Qwen2.5-0.5B with a sample data set) into
//!    `%LocalAppData%\Windows Toolbox\trainer\default-job`.
//! 3. **Build the command** (program, arguments, working folder) the trainer will run.
//!
//! The existing trainer then does the rest, with all of its safety rules unchanged: no shell, no
//! elevation, a Job object, AC power, temperature limit, and a confirmation bound to the command's
//! fingerprint in Credential Manager. Nothing here installs anything or runs elevated: when
//! something is missing we only *tell* you the exact command to run yourself.
//!
//! The pure parts (parsing, deciding, building the command, the job's integrity hash) are tested;
//! only [`probe`] and [`prepare`] start programs.

#![forbid(unsafe_code)]
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::trainer::{self, OnActivity, TrainerConfig};

// ---------------------------------------------------------------------------------------------
// The bundled job
// ---------------------------------------------------------------------------------------------

/// The files whose content is checked before every start. (`my-data.jsonl` and `my-settings.json`
/// are yours and are never written or checked.)
const BUNDLE: &[(&str, &str)] = &[
    ("bootstrap.py", include_str!("../assets/trainer-job/bootstrap.py")),
    ("train.py", include_str!("../assets/trainer-job/train.py")),
    ("requirements.txt", include_str!("../assets/trainer-job/requirements.txt")),
];
/// Written too, but only data / notes: not part of the integrity check.
const EXTRAS: &[(&str, &str)] = &[
    ("sample-data.jsonl", include_str!("../assets/trainer-job/sample-data.jsonl")),
    ("README.txt", include_str!("../assets/trainer-job/README.txt")),
];
/// The base model of the default job, for display.
pub const DEFAULT_MODEL: &str = "Qwen2.5-0.5B-Instruct";
/// Video memory the default job needs (4-bit weights, batch 1, checkpointing): about 2 to 2.5 GB.
pub const NEED_MB: u32 = 2_500;

fn lf(s: &str) -> String {
    s.replace("\r\n", "\n")
}

/// Where the job files live: `%LocalAppData%\Windows Toolbox\trainer\default-job`.
pub fn default_job_dir() -> PathBuf {
    #[cfg(windows)]
    {
        use windows::Win32::UI::Shell::FOLDERID_LocalAppData;
        if let Some(s) = crate::cmd::known_folder(&FOLDERID_LocalAppData) {
            return PathBuf::from(s).join("Windows Toolbox").join("trainer").join("default-job");
        }
    }
    trainer::trainer_dir().join("default-job")
}

/// Short id of the bundled files; it is part of the command, so a new app version (new job) asks
/// for a new confirmation, and a changed file is noticed.
pub fn job_id() -> String {
    let mut data = Vec::new();
    for (name, text) in BUNDLE {
        data.extend_from_slice(name.as_bytes());
        data.push(0);
        data.extend_from_slice(lf(text).as_bytes());
        data.push(0);
    }
    sha256_hex(&data)[..16].to_owned()
}

/// Writes the bundled job (atomically, one file at a time).
pub fn write_job(dir: &Path) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("could not create {}: {e}", dir.display()))?;
    for (name, text) in BUNDLE.iter().chain(EXTRAS) {
        crate::agents::write_atomic(&dir.join(name), &lf(text))?;
    }
    Ok(())
}

/// Do the bundled files on disk still match what this app version ships?
pub fn verify_job(dir: &Path) -> Result<(), String> {
    for (name, text) in BUNDLE {
        let p = dir.join(name);
        let meta = std::fs::symlink_metadata(&p).map_err(|_| format!("{name} is missing from the job folder"))?;
        if !meta.is_file() || meta.len() > 1_000_000 {
            return Err(format!("{name} in the job folder is not a normal file"));
        }
        let have = std::fs::read(&p).map_err(|e| format!("could not read {name}: {e}"))?;
        if lf(&String::from_utf8_lossy(&have)) != lf(text) {
            return Err(format!("{name} in the job folder was changed"));
        }
    }
    Ok(())
}

/// Called before every start. For the bundled job, refuses to run files that differ from the ones
/// this app wrote; any other command is not this module's business.
pub fn verify_if_bundled(cfg: &TrainerConfig) -> Result<(), String> {
    let wd = cfg.work_dir.trim();
    if wd.is_empty() || !crate::safety::same_local_path(wd, &default_job_dir().to_string_lossy()) {
        return Ok(());
    }
    let fix = "Press “Set up and start” again to restore the job files, or copy the folder and use Advanced for your own scripts.";
    let want = format!("--job-id={}", job_id());
    if !cfg.args.contains(&want) {
        return Err(format!("the bundled job changed since this was set up. {fix}"));
    }
    verify_job(Path::new(wd)).map_err(|e| format!("{e}. {fix}"))
}

// ---------------------------------------------------------------------------------------------
// What was found
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Debug, Default, PartialEq)]
pub struct GpuFacts {
    pub name: String,
    pub total_mb: u32,
    pub free_mb: Option<u32>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct DistroFacts {
    pub name: String,
    pub python: Option<(u32, u32)>,
    pub venv_ok: bool,
    /// The GPU as seen from inside WSL (`/usr/lib/wsl/lib/nvidia-smi`).
    pub cuda: Option<GpuFacts>,
}

impl DistroFacts {
    fn python_ok(&self) -> bool {
        self.python.is_some_and(py_supported) && self.venv_ok
    }
    pub fn ready(&self) -> bool {
        self.python_ok() && self.cuda.is_some()
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct WslFacts {
    /// `wsl.exe` exists and answered.
    pub available: bool,
    /// The default distribution first.
    pub distros: Vec<DistroFacts>,
    /// Distributions left alone (Docker's own, or names this app will not pass on).
    pub skipped: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PyFacts {
    pub path: String,
    pub version: (u32, u32),
    pub venv_ok: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Detection {
    pub wsl: WslFacts,
    pub python: Option<PyFacts>,
}

fn py_supported(v: (u32, u32)) -> bool {
    v.0 == 3 && (10..=14).contains(&v.1)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ItemState {
    Ok,
    Warn,
    Missing,
    /// Not needed on the chosen route.
    Info,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub label: String,
    pub state: ItemState,
    pub detail: String,
}

/// What to do about something missing: plain steps, and one command to copy. Never run by the app.
#[derive(Clone, Debug, PartialEq)]
pub struct Fix {
    pub title: String,
    pub command: Option<String>,
    pub steps: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Route {
    Wsl { distro: String },
    WindowsPython { python: String },
}

impl Route {
    pub fn label(&self) -> String {
        match self {
            Route::Wsl { distro } => format!("WSL2 · {distro}"),
            Route::WindowsPython { python } => format!("Windows Python · {python}"),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Report {
    pub items: Vec<Item>,
    pub route: Option<Route>,
    pub fixes: Vec<Fix>,
}

/// What the GPU's size means for the default job. Rule of thumb, not a measurement.
pub fn vram_note(total_mb: u32, free_mb: Option<u32>) -> (ItemState, String) {
    let gb = |mb: u32| f64::from(mb) / 1024.0;
    let free = free_mb.map_or(String::new(), |f| format!(" ({:.1} GB free right now)", gb(f)));
    if total_mb < NEED_MB {
        return (
            ItemState::Missing,
            format!("{:.1} GB of video memory is too small for the default job (it needs about 2.5 GB){free}.", gb(total_mb)),
        );
    }
    if free_mb.is_some_and(|f| f < NEED_MB) {
        return (
            ItemState::Warn,
            format!(
                "{:.1} GB total, but only {:.1} GB is free right now. Close games and other GPU apps so the job fits.",
                gb(total_mb),
                gb(free_mb.unwrap_or(0))
            ),
        );
    }
    if total_mb < 6_144 {
        (
            ItemState::Ok,
            format!("{:.1} GB: the default {DEFAULT_MODEL} QLoRA job fits{free}. Models above about 1.5 billion parameters will not fit for training.", gb(total_mb)),
        )
    } else {
        (
            ItemState::Ok,
            format!(
                "{:.1} GB: the default job fits easily{free}. You could train a 1 to 3 billion parameter model with your own script.",
                gb(total_mb)
            ),
        )
    }
}

/// Turns what was found into a checklist, a route (or none) and, for what is missing, the fix.
pub fn decide(gpu: Option<&GpuFacts>, det: &Detection) -> Report {
    let mut items = Vec::new();
    let mut fixes = Vec::new();
    let item = |label: &str, state: ItemState, detail: String| Item { label: label.to_owned(), state, detail };

    match gpu {
        Some(g) => {
            items.push(item("NVIDIA GPU", ItemState::Ok, format!("{} · {:.1} GB video memory", g.name, f64::from(g.total_mb) / 1024.0)));
            let (st, text) = vram_note(g.total_mb, g.free_mb);
            items.push(item("Fits the default job", st, text));
        }
        None => {
            items.push(item(
                "NVIDIA GPU",
                ItemState::Missing,
                "No NVIDIA GPU or driver was found. Training needs an NVIDIA GPU.".to_owned(),
            ));
            fixes.push(Fix {
                title: "Install the NVIDIA driver".to_owned(),
                command: None,
                steps: vec![
                    "Install or update the driver from nvidia.com/Download (or the NVIDIA app).".to_owned(),
                    "Restart the PC, then press the button again.".to_owned(),
                ],
            });
        }
    }
    let gpu_small = gpu.is_some_and(|g| g.total_mb < NEED_MB);

    // Route: a WSL distribution that is fully ready, else Windows Python, else nothing.
    let ready_distro = det.wsl.distros.iter().find(|d| d.ready());
    let win_py = det.python.as_ref().filter(|p| py_supported(p.version) && p.venv_ok);
    let route = if gpu.is_none() || gpu_small {
        None
    } else if let Some(d) = ready_distro {
        Some(Route::Wsl { distro: d.name.clone() })
    } else {
        win_py.map(|p| Route::WindowsPython { python: p.path.clone() })
    };

    // WSL rows: about the best distribution (the ready one, else the default).
    let focus = ready_distro.or_else(|| det.wsl.distros.first());
    let wsl_matters = !matches!(route, Some(Route::WindowsPython { .. }));
    if !det.wsl.available {
        items.push(item(
            "WSL2 (Linux on Windows)",
            if wsl_matters { ItemState::Missing } else { ItemState::Info },
            "Not installed.".to_owned(),
        ));
    } else if focus.is_none() {
        items.push(item(
            "WSL2 (Linux on Windows)",
            if wsl_matters { ItemState::Missing } else { ItemState::Info },
            "Installed, but no Linux distribution is set up.".to_owned(),
        ));
    }
    if let Some(d) = focus {
        let st = |ok: bool| {
            if ok {
                ItemState::Ok
            } else if wsl_matters {
                ItemState::Missing
            } else {
                ItemState::Info
            }
        };
        items.push(item("WSL2 (Linux on Windows)", ItemState::Ok, format!("{} (WSL 2)", d.name)));
        items.push(item(
            "Python 3 + venv in WSL",
            st(d.python_ok()),
            match (d.python, d.venv_ok) {
                (Some(v), true) if py_supported(v) => format!("Python {}.{}", v.0, v.1),
                (Some(v), true) => format!("Python {}.{} found, but 3.10 to 3.14 is needed", v.0, v.1),
                (Some(v), false) => format!("Python {}.{} found, but its venv module is missing", v.0, v.1),
                (None, _) => "python3 was not found".to_owned(),
            },
        ));
        items.push(item(
            "GPU visible inside WSL (CUDA)",
            st(d.cuda.is_some()),
            d.cuda.as_ref().map_or("The GPU is not visible from WSL.".to_owned(), |c| {
                format!("{} · {:.1} GB", c.name, f64::from(c.total_mb) / 1024.0)
            }),
        ));
    }
    if matches!(route, Some(Route::Wsl { .. })) {
        items.push(item("Windows Python", ItemState::Info, "Not needed: WSL is used.".to_owned()));
    } else {
        items.push(match &det.python {
            Some(p) if py_supported(p.version) && p.venv_ok => {
                item("Windows Python", ItemState::Ok, format!("Python {}.{} · {}", p.version.0, p.version.1, p.path))
            }
            Some(p) if py_supported(p.version) => item(
                "Windows Python",
                ItemState::Missing,
                format!("Python {}.{} found at {}, but its venv module is missing", p.version.0, p.version.1, p.path),
            ),
            Some(p) => item(
                "Windows Python",
                ItemState::Missing,
                format!("Python {}.{} found, but 3.10 to 3.14 is needed", p.version.0, p.version.1),
            ),
            None => item(
                "Windows Python",
                ItemState::Info,
                "No Python 3.10+ found in the usual places (only needed if WSL is not used).".to_owned(),
            ),
        });
    }

    if route.is_none() && gpu.is_some() && !gpu_small {
        fixes.extend(fixes_for(det, focus));
    }
    Report { items, route, fixes }
}

fn fixes_for(det: &Detection, focus: Option<&DistroFacts>) -> Vec<Fix> {
    let wsl_fix = Fix {
        title: "Install WSL2 with Ubuntu (recommended)".to_owned(),
        command: Some("wsl --install -d Ubuntu".to_owned()),
        steps: vec![
            "Open Terminal or PowerShell as administrator (right-click Start, then Terminal (Admin)). This one step needs administrator rights; this app never asks for them.".to_owned(),
            "Run the command shown, restart the PC when asked, then open “Ubuntu” once to create your user name and password.".to_owned(),
            "Come back and press the button again.".to_owned(),
        ],
    };
    let py_fix = Fix {
        title: "Or install Python for Windows".to_owned(),
        command: Some("winget install -e --id Python.Python.3.12".to_owned()),
        steps: vec![
            "Open PowerShell as yourself (not administrator) and run the command shown, or install Python 3.12 from python.org.".to_owned(),
            "Then press the button again.".to_owned(),
        ],
    };
    if let Some(d) = focus {
        if !d.python_ok() {
            return vec![Fix {
                title: format!("Add Python to {}", d.name),
                command: Some("sudo apt update && sudo apt install -y python3 python3-venv python3-pip".to_owned()),
                steps: vec![
                    format!("Open “{}” from the Start menu.", d.name),
                    "Paste the command shown and enter your Linux password.".to_owned(),
                    "Come back and press the button again.".to_owned(),
                ],
            }];
        }
        return vec![Fix {
            title: "Make the GPU visible inside WSL".to_owned(),
            command: Some("wsl --update".to_owned()),
            steps: vec![
                "Update the NVIDIA driver on Windows (nvidia.com/Download). Do not install a Linux NVIDIA driver inside WSL.".to_owned(),
                "In PowerShell run the command shown, then: wsl --shutdown".to_owned(),
                "Press the button again.".to_owned(),
            ],
        }];
    }
    if let Some(p) = &det.python {
        if py_supported(p.version) && !p.venv_ok {
            return vec![Fix {
                title: "Repair Python (venv module missing)".to_owned(),
                command: Some("winget install -e --id Python.Python.3.12".to_owned()),
                steps: vec![
                    "Install the python.org build of Python 3.12 (it includes venv and pip), then press the button again.".to_owned()
                ],
            }];
        }
    }
    vec![wsl_fix, py_fix]
}

// ---------------------------------------------------------------------------------------------
// The command that will run
// ---------------------------------------------------------------------------------------------

/// WSL distribution names this app will pass on a command line.
pub fn valid_distro_name(n: &str) -> bool {
    !n.is_empty()
        && n.len() <= 64
        && n.chars().next().is_some_and(|c| c.is_ascii_alphanumeric())
        && n.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

/// The trainer configuration for a route. Keeps the owner's idle time, temperature limit and
/// hours; always AC-only, always "stop" when you return (Pause cannot freeze a program inside WSL),
/// and switches "Run by itself when I am away" on.
pub fn build_config(route: &Route, job_dir: &str, base: &TrainerConfig) -> TrainerConfig {
    let job = format!("--job-id={}", job_id());
    let (program, args) = match route {
        Route::Wsl { distro } => (
            "wsl.exe".to_owned(),
            vec!["-d".to_owned(), distro.clone(), "-e".to_owned(), "python3".to_owned(), "bootstrap.py".to_owned(), job],
        ),
        Route::WindowsPython { python } => (python.clone(), vec!["bootstrap.py".to_owned(), job]),
    };
    TrainerConfig {
        enabled: true,
        program,
        args,
        work_dir: job_dir.to_owned(),
        ac_only: true,
        on_activity: OnActivity::Stop,
        ..base.clone()
    }
}

// ---------------------------------------------------------------------------------------------
// Parsing what the probes print
// ---------------------------------------------------------------------------------------------

/// `wsl.exe -l -q`: one name per line, the default first. Anything that is not a plain name (an
/// error sentence, Docker's helper distributions) is returned in the second list.
pub fn parse_wsl_list(text: &str) -> (Vec<String>, Vec<String>) {
    let mut names = Vec::new();
    let mut skipped = Vec::new();
    for l in text.lines() {
        let l: String = l.chars().filter(|c| *c != '\0' && *c != '\u{feff}').collect();
        let l = l.trim();
        if l.is_empty() {
            continue;
        }
        if l.to_ascii_lowercase().starts_with("docker-desktop") || !valid_distro_name(l) {
            if skipped.len() < 8 {
                skipped.push(crate::safety::clip_text(l, 40));
            }
            continue;
        }
        if names.len() < 3 && !names.iter().any(|n: &String| n.eq_ignore_ascii_case(l)) {
            names.push(l.to_owned());
        }
    }
    (names, skipped)
}

/// `WT <major> <minor> <venv 0|1>`, printed by the one-line Python probe.
pub fn parse_py_probe(text: &str) -> Option<((u32, u32), bool)> {
    let line = text.lines().find_map(|l| l.trim().strip_prefix("WT "))?;
    let mut f = line.split_whitespace();
    let major = f.next()?.parse().ok()?;
    let minor = f.next()?.parse().ok()?;
    let venv = f.next()? == "1";
    Some(((major, minor), venv))
}

/// `nvidia-smi --query-gpu=name,memory.total --format=csv,noheader,nounits` (first GPU).
pub fn parse_smi_csv(text: &str) -> Option<GpuFacts> {
    let line = text.lines().map(str::trim).find(|l| !l.is_empty())?;
    let (name, mem) = line.rsplit_once(',')?;
    let total_mb: u32 = mem.trim().trim_end_matches("MiB").trim().parse().ok()?;
    let name = crate::safety::clip_text(name.trim(), 80);
    (!name.is_empty() && total_mb > 0).then_some(GpuFacts { name, total_mb, free_mb: None })
}

const PY_PROBE: &str =
    "import sys,importlib.util as u;print('WT',sys.version_info[0],sys.version_info[1],int(all(u.find_spec(m) for m in ('venv','ensurepip'))))";

// ---------------------------------------------------------------------------------------------
// Looking at the PC (starts programs: worker thread only)
// ---------------------------------------------------------------------------------------------

fn demo_detection() -> Detection {
    Detection {
        wsl: WslFacts {
            available: true,
            distros: vec![DistroFacts {
                name: "Ubuntu".to_owned(),
                python: Some((3, 12)),
                venv_ok: true,
                cuda: Some(GpuFacts { name: "NVIDIA RTX A2000 Laptop GPU".to_owned(), total_mb: 4096, free_mb: None }),
            }],
            skipped: vec![],
        },
        python: None,
    }
}

/// `probe` as a job result.
pub fn probe_job() -> Result<Detection, String> {
    Ok(probe())
}

/// Looks for WSL distributions (python, venv, CUDA) and a Windows Python. Never installs anything.
pub fn probe() -> Detection {
    if crate::llm::demo_mode() {
        return demo_detection();
    }
    Detection { wsl: probe_wsl(), python: probe_windows_python() }
}

fn probe_wsl() -> WslFacts {
    let wsl = crate::cmd::system_exe("wsl.exe");
    if !crate::trainer_sys::program_exists(&wsl) {
        return WslFacts::default();
    }
    let Ok((list, code)) = crate::cmd::run_hidden(&wsl, &["-l", "-q"], Duration::from_secs(20)) else {
        return WslFacts::default();
    };
    if code != 0 {
        return WslFacts { available: true, ..WslFacts::default() };
    }
    let (names, skipped) = parse_wsl_list(&list);
    let mut distros = Vec::new();
    for name in names {
        let py = crate::cmd::run_hidden(&wsl, &["-d", &name, "-e", "python3", "-c", PY_PROBE], Duration::from_secs(60)).ok();
        let (python, venv_ok) = py.and_then(|(t, _)| parse_py_probe(&t)).map_or((None, false), |(v, ok)| (Some(v), ok));
        let smi = ["--query-gpu=name,memory.total", "--format=csv,noheader,nounits"];
        let cuda =
            crate::cmd::run_hidden(&wsl, &["-d", &name, "-e", "/usr/lib/wsl/lib/nvidia-smi", smi[0], smi[1]], Duration::from_secs(30))
                .ok()
                .filter(|(_, c)| *c == 0)
                .and_then(|(t, _)| parse_smi_csv(&t));
        distros.push(DistroFacts { name, python, venv_ok, cuda });
    }
    WslFacts { available: true, distros, skipped }
}

fn probe_windows_python() -> Option<PyFacts> {
    let mut candidates = Vec::new();
    let env = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty());
    for minor in (10..=14).rev() {
        if let Some(l) = env("LOCALAPPDATA") {
            candidates.push(format!(r"{l}\Programs\Python\Python3{minor}\python.exe"));
        }
        if let Some(p) = env("ProgramFiles") {
            candidates.push(format!(r"{p}\Python3{minor}\python.exe"));
        }
        candidates.push(format!(r"C:\Python3{minor}\python.exe"));
    }
    for c in candidates {
        if !crate::safety::is_plain_local_path(&c) || !crate::trainer_sys::program_exists(&c) {
            continue;
        }
        if let Some((version, venv_ok)) =
            crate::cmd::run_hidden(&c, &["-c", PY_PROBE], Duration::from_secs(20)).ok().and_then(|(t, _)| parse_py_probe(&t))
        {
            return Some(PyFacts { path: c, version, venv_ok });
        }
    }
    None
}

/// Writes the job and builds the command for the chosen route; for WSL it also checks that the
/// distribution can see the job folder (drive mounting can be switched off in wsl.conf).
pub fn prepare(route: &Route, base: &TrainerConfig) -> Result<TrainerConfig, String> {
    let dir = default_job_dir();
    write_job(&dir)?;
    if let Route::Wsl { distro } = route {
        if !valid_distro_name(distro) {
            return Err("that WSL distribution name cannot be used".to_owned());
        }
        if !crate::llm::demo_mode() {
            let probe = "import os;print('WT',int(os.path.isfile('bootstrap.py')))";
            let f = crate::cmd::run_with_input(
                &crate::cmd::system_exe("wsl.exe"),
                &["-d", distro, "-e", "python3", "-c", probe],
                &[],
                "",
                &dir,
                Duration::from_secs(60),
            )?;
            if !f.stdout.contains("WT 1") {
                return Err(format!(
                    "{distro} cannot see the job folder {}. Check that drive mounting is on (automount in /etc/wsl.conf).",
                    dir.display()
                ));
            }
        }
    }
    let cfg = build_config(route, &dir.to_string_lossy(), base);
    cfg.validate()?;
    Ok(cfg)
}

// ---------------------------------------------------------------------------------------------
// Progress, read from the training log
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Progress {
    pub step: u32,
    pub total: u32,
    pub first_loss: Option<f32>,
    pub loss: Option<f32>,
    /// Average of the last few steps.
    pub sec_per_step: Option<f32>,
    pub peak_vram_gb: Option<f32>,
    pub done: bool,
    pub error: Option<String>,
    /// The latest setup line, for example "installing PyTorch with CUDA support".
    pub setup: Option<String>,
    pub resumed_from: Option<u32>,
}

impl Progress {
    pub fn seen_any(&self) -> bool {
        self.total > 0 || self.error.is_some() || self.setup.is_some()
    }

    /// Seconds left at the recent speed, once at least one step was timed.
    pub fn eta_secs(&self) -> Option<u64> {
        let s = self.sec_per_step?;
        (self.total > self.step && s > 0.0).then(|| (f64::from(s) * f64::from(self.total - self.step)).round() as u64)
    }
}

fn field<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    let pat = format!("{key}=");
    line.split_whitespace().find_map(|w| w.strip_prefix(pat.as_str()))
}

/// Reads `[wt-train]` and `[wt-setup]` lines (oldest first) into the state of the latest run.
pub fn parse_progress<'a>(lines: impl Iterator<Item = &'a str>) -> Progress {
    let mut p = Progress::default();
    let mut recent: Vec<f32> = Vec::new();
    for l in lines {
        let l = l.trim();
        if let Some(rest) = l.strip_prefix("[wt-setup]") {
            p.setup = Some(crate::safety::clip_text(rest.trim(), 160));
        } else if let Some(rest) = l.strip_prefix("[wt-train]") {
            let rest = rest.trim();
            if rest.starts_with("gpu:") {
                // A new run starts here.
                p = Progress { setup: p.setup.take(), ..Progress::default() };
                recent.clear();
            } else if rest.starts_with("step=") {
                let (Some(step), Some(total)) =
                    (field(rest, "step").and_then(|v| v.parse().ok()), field(rest, "total").and_then(|v| v.parse().ok()))
                else {
                    continue;
                };
                p.step = step;
                p.total = total;
                p.done = false;
                if let Some(loss) = field(rest, "loss").and_then(|v| v.parse::<f32>().ok()).filter(|v| v.is_finite()) {
                    p.first_loss.get_or_insert(loss);
                    p.loss = Some(loss);
                }
                if let Some(s) = field(rest, "sec_per_step").and_then(|v| v.parse::<f32>().ok()).filter(|v| v.is_finite() && *v > 0.0) {
                    recent.push(s);
                    if recent.len() > 8 {
                        recent.remove(0);
                    }
                    p.sec_per_step = Some(recent.iter().sum::<f32>() / recent.len() as f32);
                }
                if let Some(v) = field(rest, "vram_gb").and_then(|v| v.parse::<f32>().ok()) {
                    p.peak_vram_gb = Some(v);
                }
            } else if rest.starts_with("done") {
                p.done = true;
                if let Some(v) = field(rest, "final_loss").and_then(|v| v.parse::<f32>().ok()) {
                    p.loss = Some(v);
                }
                if let Some(v) = field(rest, "first_loss").and_then(|v| v.parse::<f32>().ok()) {
                    p.first_loss.get_or_insert(v);
                }
                if let Some(v) = field(rest, "steps").and_then(|v| v.parse::<u32>().ok()) {
                    p.step = v;
                    p.total = p.total.max(v);
                }
            } else if let Some(e) = rest.strip_prefix("error:") {
                p.error = Some(crate::safety::clip_text(e.trim(), 200));
            } else if let Some(n) = rest.strip_prefix("resuming from step ") {
                p.resumed_from = n.trim().parse().ok();
            }
        } else if l.starts_with("[wt-setup] failed") {
            p.error = Some(crate::safety::clip_text(l, 200));
        }
    }
    p
}

/// The last lines of the on-disk training log (so the last run is shown after a restart).
pub fn log_tail(path: &Path, max_bytes: u64) -> Vec<String> {
    use std::io::{Read, Seek, SeekFrom};
    let Ok(mut f) = std::fs::File::open(path) else { return Vec::new() };
    let len = f.metadata().map_or(0, |m| m.len());
    let start = len.saturating_sub(max_bytes);
    if f.seek(SeekFrom::Start(start)).is_err() {
        return Vec::new();
    }
    let mut buf = Vec::new();
    if f.take(max_bytes).read_to_end(&mut buf).is_err() {
        return Vec::new();
    }
    let text = String::from_utf8_lossy(&buf);
    let mut lines = text.lines();
    if start > 0 {
        lines.next(); // a cut line
    }
    lines.map(str::to_owned).collect()
}

// ---------------------------------------------------------------------------------------------
// The status line: what is going on, and the one thing to do next
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Good,
    Info,
    Warn,
    Bad,
}

pub struct StatusInput<'a> {
    pub running: bool,
    pub paused: bool,
    pub manual: bool,
    pub elevated: bool,
    /// A command is saved and confirmed.
    pub ready: bool,
    pub enabled: bool,
    pub idle_secs: u64,
    pub idle_need_secs: u64,
    pub on_ac: Option<bool>,
    pub ac_only: bool,
    /// The last run ended with an error: (message).
    pub last_error: Option<&'a str>,
    pub progress: &'a Progress,
}

pub struct Status {
    pub tone: Tone,
    pub headline: String,
    pub next: String,
}

fn loss_text(p: &Progress) -> String {
    match (p.first_loss, p.loss) {
        (Some(a), Some(b)) if p.step > 1 => format!("loss {a:.2} → {b:.2}"),
        (_, Some(b)) => format!("loss {b:.2}"),
        _ => String::new(),
    }
}

pub fn status_line(i: &StatusInput) -> Status {
    let s = |tone, headline: String, next: &str| Status { tone, headline, next: next.to_owned() };
    let p = i.progress;
    if i.elevated {
        return s(
            Tone::Bad,
            "This app is running as administrator, so the trainer is blocked.".to_owned(),
            "Close it and open it normally (not “Run as administrator”).",
        );
    }
    if i.running {
        let mut t = if i.paused { "Paused".to_owned() } else { "Training now".to_owned() };
        if p.total > 0 {
            t.push_str(&format!(" · step {} of {}", p.step, p.total));
            let l = loss_text(p);
            if !l.is_empty() {
                t.push_str(&format!(" · {l}"));
            }
            if let Some(e) = p.eta_secs() {
                t.push_str(&format!(" · about {} left", trainer::fmt_dur(e)));
            }
        } else if let Some(setup) = &p.setup {
            t.push_str(&format!(" · {setup}"));
        } else {
            t.push_str(" · starting up (the first run installs packages and downloads the model)");
        }
        return if i.paused {
            s(Tone::Warn, t, "Press Resume, or leave the PC alone and it continues.")
        } else if i.manual {
            s(Tone::Good, t, "Nothing to do. Press Stop any time; it also stops when you come back.")
        } else {
            s(Tone::Good, t, "Nothing to do. It stops by itself when you move the mouse or press a key.")
        };
    }
    if !i.ready {
        return s(Tone::Info, "Not set up yet.".to_owned(), "Press “Set up and start (one click)”.");
    }
    if let Some(e) = i.last_error.or(p.error.as_deref()) {
        return s(Tone::Bad, format!("The last run failed: {e}"), "Read the log below, fix that, then press “Start now”.");
    }
    if p.done {
        let l = loss_text(p);
        let h = format!("Last run finished: {} steps{}.", p.step, if l.is_empty() { String::new() } else { format!(", {l}") });
        return s(Tone::Good, h, "Add your own data (Advanced) to train more, or press “Start now” to run again.");
    }
    if !i.enabled {
        return s(Tone::Warn, "Set up, but it will not start by itself.".to_owned(), "Tick “Run by itself when I am away”.");
    }
    if i.ac_only && i.on_ac == Some(false) {
        return s(Tone::Warn, "Waiting for AC power.".to_owned(), "Plug in the charger; training only runs on AC power.");
    }
    if i.idle_secs < i.idle_need_secs {
        return s(
            Tone::Info,
            format!("Ready. You are active now; training starts after {} away.", trainer::fmt_dur(i.idle_need_secs)),
            "Leave your PC alone, or press “Start now” to train right away.",
        );
    }
    s(Tone::Good, "You have been away long enough; training should start in a moment.".to_owned(), "Nothing to do.")
}

// ---------------------------------------------------------------------------------------------
// SHA-256 (the job's integrity id; no extra dependency for forty lines)
// ---------------------------------------------------------------------------------------------

fn sha256_hex(data: &[u8]) -> String {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be,
        0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa,
        0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85,
        0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3,
        0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f,
        0x682e6ff3, 0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
    ];
    let mut h: [u32; 8] = [0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19];
    let mut msg = data.to_vec();
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&((data.len() as u64) * 8).to_be_bytes());
    for chunk in msg.chunks(64) {
        let mut w = [0u32; 64];
        for (i, b) in chunk.chunks(4).enumerate() {
            w[i] = u32::from_be_bytes([b[0], b[1], b[2], b[3]]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16].wrapping_add(s0).wrapping_add(w[i - 7]).wrapping_add(s1);
        }
        let mut v = h;
        for i in 0..64 {
            let s1 = v[4].rotate_right(6) ^ v[4].rotate_right(11) ^ v[4].rotate_right(25);
            let ch = (v[4] & v[5]) ^ (!v[4] & v[6]);
            let t1 = v[7].wrapping_add(s1).wrapping_add(ch).wrapping_add(K[i]).wrapping_add(w[i]);
            let s0 = v[0].rotate_right(2) ^ v[0].rotate_right(13) ^ v[0].rotate_right(22);
            let maj = (v[0] & v[1]) ^ (v[0] & v[2]) ^ (v[1] & v[2]);
            let t2 = s0.wrapping_add(maj);
            v = [t1.wrapping_add(t2), v[0], v[1], v[2], v[3].wrapping_add(t1), v[4], v[5], v[6]];
        }
        for (a, b) in h.iter_mut().zip(v) {
            *a = a.wrapping_add(b);
        }
    }
    h.iter().map(|x| format!("{x:08x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a2000() -> GpuFacts {
        GpuFacts { name: "NVIDIA RTX A2000 Laptop GPU".to_owned(), total_mb: 4096, free_mb: Some(3500) }
    }

    fn ubuntu(python: Option<(u32, u32)>, venv: bool, cuda: bool) -> DistroFacts {
        DistroFacts { name: "Ubuntu".to_owned(), python, venv_ok: venv, cuda: cuda.then(a2000) }
    }

    fn det(distros: Vec<DistroFacts>) -> Detection {
        Detection { wsl: WslFacts { available: true, distros, skipped: vec![] }, python: None }
    }

    #[test]
    fn sha256_matches_the_known_vectors() {
        assert_eq!(sha256_hex(b""), "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855");
        assert_eq!(sha256_hex(b"abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        let long = vec![b'a'; 1000];
        assert_eq!(sha256_hex(&long), "41edece42d63e8d9bf515a9ba6932e1c20cbc9f5a5d134645adb5db1b9737ea3");
    }

    #[test]
    fn wsl_list_is_read_from_utf8_and_utf16_text() {
        let (n, s) = parse_wsl_list("Ubuntu\r\ndocker-desktop\r\ndocker-desktop-data\r\nDebian\r\n");
        assert_eq!(n, ["Ubuntu", "Debian"]);
        assert_eq!(s.len(), 2);
        // leftover NULs from UTF-16 text decoded as bytes
        let (n, _) = parse_wsl_list("U\0b\0u\0n\0t\0u\0\r\0\n\0");
        assert_eq!(n, ["Ubuntu"]);
        // an error sentence is not a distribution
        let (n, s) = parse_wsl_list("Windows Subsystem for Linux has no installed distributions.\n");
        assert!(n.is_empty());
        assert_eq!(s.len(), 1);
        // names that could carry odd characters are left alone
        let (n, _) = parse_wsl_list("Ubuntu 22.04\nUbuntu-22.04\n$(calc)\n-oops\n");
        assert_eq!(n, ["Ubuntu-22.04"]);
    }

    #[test]
    fn distro_names_are_checked() {
        for ok in ["Ubuntu", "Ubuntu-22.04", "Debian_1", "kali-linux"] {
            assert!(valid_distro_name(ok), "{ok}");
        }
        for bad in ["", "-d", "a b", "a;b", "a&b", "a\"b", "..", "$HOME", &"x".repeat(65)] {
            assert!(!valid_distro_name(bad), "{bad}");
        }
    }

    #[test]
    fn python_and_gpu_probes_are_parsed() {
        assert_eq!(parse_py_probe("WT 3 12 1\n"), Some(((3, 12), true)));
        assert_eq!(parse_py_probe("noise\r\nWT 3 10 0\r\n"), Some(((3, 10), false)));
        assert_eq!(parse_py_probe("python3: command not found"), None);
        assert_eq!(parse_py_probe("WT x y z"), None);
        let g = parse_smi_csv("NVIDIA RTX A2000 Laptop GPU, 4096\n").unwrap();
        assert_eq!((g.name.as_str(), g.total_mb), ("NVIDIA RTX A2000 Laptop GPU", 4096));
        assert_eq!(parse_smi_csv("NVIDIA GeForce RTX 4060 Laptop GPU, 8188 MiB").unwrap().total_mb, 8188);
        assert!(parse_smi_csv("").is_none());
        assert!(parse_smi_csv("No devices were found").is_none());
        assert!(parse_smi_csv("name, notanumber").is_none());
    }

    #[test]
    fn a_ready_wsl_distro_is_chosen_first() {
        let r = decide(Some(&a2000()), &det(vec![ubuntu(Some((3, 12)), true, true)]));
        assert_eq!(r.route, Some(Route::Wsl { distro: "Ubuntu".to_owned() }));
        assert!(r.fixes.is_empty());
        assert!(r.items.iter().all(|i| i.state != ItemState::Missing), "{:?}", r.items);
        // a ready second distro beats a broken default one
        let mut d = det(vec![ubuntu(None, false, false), DistroFacts { name: "Debian".to_owned(), ..ubuntu(Some((3, 11)), true, true) }]);
        d.python = Some(PyFacts { path: r"C:\Python312\python.exe".to_owned(), version: (3, 12), venv_ok: true });
        assert_eq!(decide(Some(&a2000()), &d).route, Some(Route::Wsl { distro: "Debian".to_owned() }));
    }

    #[test]
    fn windows_python_is_the_fallback() {
        let mut d = det(vec![]);
        d.python = Some(PyFacts { path: r"C:\Python312\python.exe".to_owned(), version: (3, 12), venv_ok: true });
        let r = decide(Some(&a2000()), &d);
        assert_eq!(r.route, Some(Route::WindowsPython { python: r"C:\Python312\python.exe".to_owned() }));
        assert!(r.fixes.is_empty());
        // too old or without venv is not enough
        d.python = Some(PyFacts { path: r"C:\Python39\python.exe".to_owned(), version: (3, 9), venv_ok: true });
        assert!(decide(Some(&a2000()), &d).route.is_none());
        d.python = Some(PyFacts { path: r"C:\Python312\python.exe".to_owned(), version: (3, 12), venv_ok: false });
        let r = decide(Some(&a2000()), &d);
        assert!(r.route.is_none());
        assert!(r.fixes[0].title.contains("Repair Python"));
    }

    #[test]
    fn each_missing_piece_gets_one_plain_fix() {
        // nothing at all: WSL first, Windows Python as the alternative
        let r = decide(Some(&a2000()), &Detection::default());
        assert!(r.route.is_none());
        assert_eq!(r.fixes.len(), 2);
        assert_eq!(r.fixes[0].command.as_deref(), Some("wsl --install -d Ubuntu"));
        assert!(r.items.iter().any(|i| i.label.starts_with("WSL2") && i.state == ItemState::Missing));
        // a distro without python
        let r = decide(Some(&a2000()), &det(vec![ubuntu(None, false, true)]));
        assert_eq!(r.fixes.len(), 1);
        assert!(r.fixes[0].command.as_deref().unwrap().contains("python3-venv"));
        // python without venv in the distro
        let r = decide(Some(&a2000()), &det(vec![ubuntu(Some((3, 12)), false, true)]));
        assert!(r.fixes[0].command.as_deref().unwrap().contains("python3-venv"));
        // a distro that cannot see the GPU
        let r = decide(Some(&a2000()), &det(vec![ubuntu(Some((3, 12)), true, false)]));
        assert_eq!(r.fixes[0].command.as_deref(), Some("wsl --update"));
        // no NVIDIA GPU
        let r = decide(None, &det(vec![ubuntu(Some((3, 12)), true, true)]));
        assert!(r.route.is_none());
        assert!(r.fixes[0].title.contains("NVIDIA"));
        // fixes are plain text: never something the app runs itself
        for f in &r.fixes {
            assert!(!f.steps.is_empty());
        }
    }

    #[test]
    fn a_gpu_that_is_too_small_is_not_started() {
        let tiny = GpuFacts { name: "Tiny".to_owned(), total_mb: 2048, free_mb: None };
        let r = decide(Some(&tiny), &det(vec![ubuntu(Some((3, 12)), true, true)]));
        assert!(r.route.is_none());
        assert!(r.items.iter().any(|i| i.label == "Fits the default job" && i.state == ItemState::Missing));
    }

    #[test]
    fn video_memory_notes_are_honest() {
        let (s, t) = vram_note(4096, Some(3800));
        assert_eq!(s, ItemState::Ok);
        assert!(t.contains("4.0 GB") && t.contains("will not fit"), "{t}");
        assert_eq!(vram_note(4096, Some(1200)).0, ItemState::Warn);
        assert_eq!(vram_note(2048, None).0, ItemState::Missing);
        let (s, t) = vram_note(8192, None);
        assert_eq!(s, ItemState::Ok);
        assert!(t.contains("easily"));
    }

    #[test]
    fn the_built_commands_validate_and_never_use_a_shell() {
        let dir = r"C:\Users\kv\AppData\Local\Windows Toolbox\trainer\default-job";
        let base = TrainerConfig {
            idle_minutes: 15,
            max_temp_c: 78,
            window_enabled: true,
            on_activity: OnActivity::Pause,
            ac_only: false,
            ..TrainerConfig::default()
        };
        for route in
            [Route::Wsl { distro: "Ubuntu-22.04".to_owned() }, Route::WindowsPython { python: r"C:\Python312\python.exe".to_owned() }]
        {
            let c = build_config(&route, dir, &base);
            c.validate().unwrap_or_else(|e| panic!("{route:?}: {e}"));
            assert!(c.enabled && c.ac_only);
            assert_eq!(c.on_activity, OnActivity::Stop);
            assert_eq!((c.idle_minutes, c.max_temp_c, c.window_enabled), (15, 78, true), "the owner's limits are kept");
            assert_eq!(c.work_dir, dir);
            assert!(c.args.contains(&"bootstrap.py".to_owned()));
            assert!(c.args.iter().any(|a| a == &format!("--job-id={}", job_id())));
            assert!(c.args.iter().all(|a| !a.contains('\n') && !a.contains(';') && !a.contains('&')));
            let prog = c.program.to_ascii_lowercase();
            assert!(prog == "wsl.exe" || prog.ends_with("python.exe"));
        }
        let w = build_config(&Route::Wsl { distro: "Ubuntu".to_owned() }, dir, &base);
        assert_eq!(w.args[..4], ["-d", "Ubuntu", "-e", "python3"]);
        // the same route gives the same fingerprint; another distro does not
        let w2 = build_config(&Route::Wsl { distro: "Ubuntu".to_owned() }, dir, &base);
        let w3 = build_config(&Route::Wsl { distro: "Debian".to_owned() }, dir, &base);
        assert_eq!(w.fingerprint(), w2.fingerprint());
        assert_ne!(w.fingerprint(), w3.fingerprint());
    }

    fn temp_dir(tag: &str) -> PathBuf {
        let n = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
        let d = std::env::temp_dir().join(format!("wt-setup-{tag}-{}-{n}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn the_job_is_written_with_unix_line_endings_and_verified() {
        let d = temp_dir("job");
        write_job(&d).unwrap();
        for (name, _) in BUNDLE.iter().chain(EXTRAS) {
            let bytes = std::fs::read(d.join(name)).unwrap();
            assert!(!bytes.is_empty() && !bytes.contains(&b'\r'), "{name}");
        }
        verify_job(&d).unwrap();
        // Windows editors that save CRLF do not break the check
        let p = d.join("train.py");
        let t = std::fs::read_to_string(&p).unwrap().replace('\n', "\r\n");
        std::fs::write(&p, t).unwrap();
        verify_job(&d).unwrap();
        // a real change does
        std::fs::write(&p, "import os\nos.system('calc')\n").unwrap();
        assert!(verify_job(&d).unwrap_err().contains("train.py"));
        // so does a missing file
        std::fs::remove_file(d.join("bootstrap.py")).unwrap();
        assert!(verify_job(&d).unwrap_err().contains("bootstrap.py"));
        // writing again restores everything, and never touches the owner's own files
        std::fs::write(d.join("my-data.jsonl"), "{\"text\":\"mine\"}\n").unwrap();
        write_job(&d).unwrap();
        verify_job(&d).unwrap();
        assert_eq!(std::fs::read_to_string(d.join("my-data.jsonl")).unwrap(), "{\"text\":\"mine\"}\n");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn the_job_id_is_stable_and_covers_the_files() {
        assert_eq!(job_id(), job_id());
        assert_eq!(job_id().len(), 16);
        assert!(job_id().chars().all(|c| c.is_ascii_hexdigit()));
    }

    #[test]
    fn only_the_bundled_job_is_checked_before_a_start() {
        // some other command: not our business
        let other = TrainerConfig { program: "wsl.exe".to_owned(), work_dir: r"D:\train".to_owned(), ..TrainerConfig::default() };
        assert!(verify_if_bundled(&other).is_ok());
        assert!(verify_if_bundled(&TrainerConfig::default()).is_ok());
        // the bundled folder with a missing or wrong id is refused
        let dir = default_job_dir().to_string_lossy().into_owned();
        let c = TrainerConfig {
            program: "wsl.exe".to_owned(),
            work_dir: dir.clone(),
            args: vec!["bootstrap.py".to_owned()],
            ..TrainerConfig::default()
        };
        assert!(verify_if_bundled(&c).unwrap_err().contains("changed since"));
        let c = TrainerConfig { args: vec!["bootstrap.py".to_owned(), "--job-id=0000000000000000".to_owned()], ..c };
        assert!(verify_if_bundled(&c).is_err());
    }

    #[test]
    fn the_bundled_python_is_what_the_text_says() {
        let train = BUNDLE.iter().find(|b| b.0 == "train.py").unwrap().1;
        let boot = BUNDLE.iter().find(|b| b.0 == "bootstrap.py").unwrap().1;
        assert!(train.contains("trust_remote_code=False") && !train.contains("trust_remote_code=True"));
        assert!(train.contains("[wt-train] step="));
        assert!(train.contains("Qwen/Qwen2.5-0.5B-Instruct"));
        for forbidden in ["os.system(", "shell=True", "sudo ", "eval("] {
            assert!(!train.contains(forbidden), "train.py contains {forbidden}");
            assert!(!boot.replace("sudo apt install python3-venv", "").contains(forbidden), "bootstrap.py contains {forbidden}");
        }
        // the sample data is valid JSON lines
        for l in EXTRAS[0].1.lines() {
            let v: serde_json::Value = serde_json::from_str(l).unwrap();
            assert!(v["instruction"].is_string() && v["output"].is_string());
        }
    }

    #[test]
    fn progress_is_read_from_the_log() {
        let log = [
            "── Started wsl.exe (by you)",
            "[wt-setup] installing PyTorch with CUDA support",
            "[wt-train] gpu: NVIDIA RTX A2000 Laptop GPU, 4.0 GB",
            "[wt-train] data: 16 examples from sample-data.jsonl (built-in example)",
            "[wt-train] step=1 total=200 loss=2.4000 sec_per_step=4.00 vram_gb=2.10",
            "[wt-train] step=2 total=200 loss=2.2000 sec_per_step=3.00 vram_gb=2.20",
        ];
        let p = parse_progress(log.iter().copied());
        assert_eq!((p.step, p.total), (2, 200));
        assert_eq!((p.first_loss, p.loss), (Some(2.4), Some(2.2)));
        assert_eq!(p.sec_per_step, Some(3.5));
        assert_eq!(p.peak_vram_gb, Some(2.2));
        assert_eq!(p.eta_secs(), Some(693)); // 198 steps x 3.5 s
        assert!(!p.done && p.error.is_none());
        assert!(p.setup.as_deref().unwrap().contains("PyTorch"));
        // a finished run, then a new one: the new one wins
        let mut more = log.to_vec();
        more.push("[wt-train] done steps=200 first_loss=2.4000 final_loss=1.1000");
        let p = parse_progress(more.iter().copied());
        assert!(p.done);
        assert_eq!((p.step, p.loss, p.first_loss), (200, Some(1.1), Some(2.4)));
        assert_eq!(p.eta_secs(), None);
        more.push("[wt-train] gpu: NVIDIA RTX A2000 Laptop GPU, 4.0 GB");
        more.push("[wt-train] resuming from step 200");
        let p = parse_progress(more.iter().copied());
        assert!(!p.done && p.step == 0);
        assert_eq!(p.resumed_from, Some(200));
        // errors and junk
        let p = parse_progress(
            ["[wt-train] error: PyTorch cannot see a CUDA GPU.", "[wt-train] step=x total=y", "[wt-train] step=3"].into_iter(),
        );
        assert!(p.error.as_deref().unwrap().contains("CUDA"));
        assert_eq!(p.step, 0);
        assert!(!parse_progress(std::iter::empty()).seen_any());
        let p = parse_progress(["[wt-train] step=5 total=10 loss=nan sec_per_step=-1"].into_iter());
        assert_eq!((p.step, p.loss, p.sec_per_step), (5, None, None));
    }

    fn input<'a>(p: &'a Progress) -> StatusInput<'a> {
        StatusInput {
            running: false,
            paused: false,
            manual: false,
            elevated: false,
            ready: true,
            enabled: true,
            idle_secs: 0,
            idle_need_secs: 600,
            on_ac: Some(true),
            ac_only: true,
            last_error: None,
            progress: p,
        }
    }

    #[test]
    fn the_status_line_always_names_one_next_step() {
        let none = Progress::default();
        let mut i = input(&none);
        i.ready = false;
        let s = status_line(&i);
        assert_eq!(s.tone, Tone::Info);
        assert!(s.next.contains("Set up and start"));
        let mut i = input(&none);
        i.elevated = true;
        assert_eq!(status_line(&i).tone, Tone::Bad);
        // armed but the user is active: natural wording, not "Away 0 s of 10 min"
        let s = status_line(&input(&none));
        assert!(s.headline.contains("You are active now") && s.headline.contains("10 min"), "{}", s.headline);
        let mut i = input(&none);
        i.idle_secs = 700;
        assert_eq!(status_line(&i).tone, Tone::Good);
        let mut i = input(&none);
        i.on_ac = Some(false);
        assert!(status_line(&i).headline.contains("AC power"));
        let mut i = input(&none);
        i.enabled = false;
        assert!(status_line(&i).next.contains("Run by itself"));
        let mut i = input(&none);
        i.last_error = Some("exit code 3");
        let s = status_line(&i);
        assert_eq!(s.tone, Tone::Bad);
        assert!(s.headline.contains("exit code 3"));
    }

    #[test]
    fn the_status_line_reports_real_progress_only() {
        let p = parse_progress(
            [
                "[wt-train] gpu: x, 4.0 GB",
                "[wt-train] step=10 total=200 loss=1.50 sec_per_step=3.00",
                "[wt-train] step=11 total=200 loss=1.40 sec_per_step=3.00",
            ]
            .into_iter(),
        );
        let mut i = input(&p);
        i.running = true;
        let s = status_line(&i);
        assert!(
            s.headline.contains("step 11 of 200") && s.headline.contains("loss 1.50 → 1.40") && s.headline.contains("left"),
            "{}",
            s.headline
        );
        // before the first step there are no numbers to quote
        let none = Progress::default();
        let mut i = input(&none);
        i.running = true;
        let s = status_line(&i);
        assert!(!s.headline.contains("step") || s.headline.contains("starting up"));
        assert!(!s.headline.contains("left"));
        // a finished run quotes the real loss
        let p = parse_progress(["[wt-train] done steps=200 first_loss=2.4000 final_loss=1.1000"].into_iter());
        let s = status_line(&input(&p));
        assert!(s.headline.contains("200 steps") && s.headline.contains("1.10"), "{}", s.headline);
    }

    #[test]
    fn the_log_tail_drops_a_cut_line() {
        let d = temp_dir("tail");
        let p = d.join("train.log");
        let text: String = (0..200).map(|i| format!("line number {i}\n")).collect();
        std::fs::write(&p, &text).unwrap();
        let t = log_tail(&p, 300);
        assert!(t.len() < 30 && t.last().unwrap() == "line number 199");
        assert!(t.iter().all(|l| l.starts_with("line number ")), "{t:?}");
        assert_eq!(log_tail(&p, 1 << 20).len(), 200);
        assert!(log_tail(&d.join("none.log"), 100).is_empty());
        let _ = std::fs::remove_dir_all(&d);
    }
}
