//! Microsoft Store / MSIX package identity.
//!
//! Detects when this process is running inside a packaged app container (MSIX / Store) and
//! centralises the Store-safe restrictions: no downloading other executables, no Task Scheduler
//! registration that pins a versioned `WindowsApps` path, and no crash-watchdog keep-alive by
//! default in Store builds (`--features store`).

#![forbid(unsafe_code)]

/// Compile-time Store packaging feature (`cargo build --features store`).
pub fn store_feature() -> bool {
    cfg!(feature = "store")
}

/// True when Windows reports a package identity for this process.
///
/// Uses `GetCurrentPackageFullName` (not WinRT `Package.Current`) so a full-trust desktop MSIX
/// app is detected without needing a WinRT apartment. Off Windows, and when the API is missing,
/// this is false. `TOOLBOX_FORCE_PACKAGED=1` forces true for tests and Linux preview checks.
pub fn running_packaged() -> bool {
    std::env::var_os("TOOLBOX_FORCE_PACKAGED").is_some_and(|v| v == "1") || {
        #[cfg(windows)]
        {
            packaged_win()
        }
        #[cfg(not(windows))]
        {
            false
        }
    }
}

/// Store or packaged run: apply Microsoft Store policy gates.
pub fn store_restrictions_active() -> bool {
    store_feature() || running_packaged()
}

/// Why installing another program (for example Copilot CLI via winget) is refused.
pub fn refuse_exe_install_reason(restricted: bool) -> Option<&'static str> {
    restricted.then_some(
        "installing other programs from inside the Microsoft Store build is not available; install GitHub Copilot CLI yourself (winget or the Store), then come back",
    )
}

/// Why registering a Task Scheduler task that points at this exe is refused.
pub fn refuse_scheduled_agent_reason(restricted: bool) -> Option<&'static str> {
    restricted.then_some(
        "scheduled agents that pin this program's path are disabled in the Microsoft Store build; the install folder changes on every update",
    )
}

/// Whether the crash watchdog may start a second copy of this exe.
pub fn watchdog_spawn_allowed(user_enabled: bool, restricted: bool) -> bool {
    user_enabled && !restricted
}

#[cfg(windows)]
fn packaged_win() -> bool {
    crate::package_identity_win::get_current_package_full_name().is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn store_feature_matches_cfg() {
        assert_eq!(store_feature(), cfg!(feature = "store"));
    }

    #[test]
    fn force_packaged_env_enables_restrictions() {
        let prev = std::env::var_os("TOOLBOX_FORCE_PACKAGED");
        std::env::set_var("TOOLBOX_FORCE_PACKAGED", "1");
        assert!(running_packaged());
        assert!(store_restrictions_active());
        match prev {
            Some(v) => std::env::set_var("TOOLBOX_FORCE_PACKAGED", v),
            None => std::env::remove_var("TOOLBOX_FORCE_PACKAGED"),
        }
    }

    #[test]
    fn refuse_helpers_only_when_restricted() {
        assert!(refuse_exe_install_reason(false).is_none());
        assert!(refuse_exe_install_reason(true).unwrap().contains("Microsoft Store"));
        assert!(refuse_scheduled_agent_reason(false).is_none());
        assert!(refuse_scheduled_agent_reason(true).unwrap().contains("install folder"));
    }

    #[test]
    fn watchdog_spawn_respects_restriction() {
        assert!(watchdog_spawn_allowed(true, false));
        assert!(!watchdog_spawn_allowed(true, true));
        assert!(!watchdog_spawn_allowed(false, false));
        assert!(!watchdog_spawn_allowed(false, true));
    }
}
