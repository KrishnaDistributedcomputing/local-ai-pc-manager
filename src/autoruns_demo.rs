//! Made-up startup entries for the Linux preview build (screenshots).

use crate::autoruns::{Entry, Kind, SanitizedProgram};
use crate::inspect::{Sig, SigInfo};

pub fn collect() -> Vec<Entry> {
    let e = |kind, location: &str, name: &str, program: &str, sig: Sig, signer: Option<&str>| Entry {
        kind,
        location: location.into(),
        name: name.into(),
        program: SanitizedProgram::from_existing_file(program),
        enabled: true,
        signature: SigInfo { status: sig, signer: signer.map(str::to_owned) },
    };
    vec![
        e(
            Kind::RunKey,
            "HKCU Run",
            "OneDrive",
            r"C:\Program Files\Microsoft OneDrive\OneDrive.exe",
            Sig::Signed,
            Some("Microsoft Corporation"),
        ),
        e(Kind::RunKey, "HKLM Run", "SecurityHealth", r"C:\Windows\System32\SecurityHealthSystray.exe", Sig::SignedCatalog, None),
        e(Kind::RunKey, "HKCU Run", "Helper", r"C:\Users\demo\AppData\Roaming\helper.exe", Sig::Unsigned, None),
        e(Kind::StartupFolder, "User Startup folder", "Notes.lnk", r"C:\Users\demo\...\Startup\Notes.lnk", Sig::Unavailable, None),
        e(
            Kind::LogonTask,
            r"\Example\Updater",
            "Updater",
            r"C:\Program Files\Example\update.exe",
            Sig::Signed,
            Some("Example Software Inc."),
        ),
        e(
            Kind::BootTask,
            r"\Microsoft\Windows\Defrag\ScheduledDefrag",
            "ScheduledDefrag",
            r"C:\Windows\System32\defrag.exe",
            Sig::SignedCatalog,
            None,
        ),
        e(Kind::AutoService, "Service (Auto)", "Windows Update", r"C:\Windows\system32\svchost.exe", Sig::SignedCatalog, None),
    ]
}
