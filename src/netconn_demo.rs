//! Made-up network endpoints for the Linux preview build (screenshots).

use crate::netconn::{Endpoint, Proto};

pub fn endpoints() -> Result<Vec<Endpoint>, String> {
    let e = |proto, la: &str, lp, ra: &str, rp, state: &str, pid, process: &str| Endpoint {
        proto,
        local_addr: la.into(),
        local_port: lp,
        remote_addr: ra.into(),
        remote_port: rp,
        state: state.into(),
        pid,
        process: process.into(),
    };
    Ok(vec![
        e(Proto::Tcp, "0.0.0.0", 445, "0.0.0.0", Some(0), "LISTEN", 4, "System"),
        e(Proto::Tcp, "192.168.1.24", 52110, "142.250.72.14", Some(443), "ESTABLISHED", 14212, "chrome.exe"),
        e(Proto::Tcp, "192.168.1.24", 52144, "20.190.159.3", Some(443), "ESTABLISHED", 7120, "msedge.exe"),
        e(Proto::Tcp, "192.168.1.24", 51980, "52.114.15.2", Some(443), "CLOSE_WAIT", 11344, "Teams.exe"),
        e(Proto::Tcp6, "::", 135, "::", Some(0), "LISTEN", 1204, "svchost.exe"),
        e(Proto::Tcp, "127.0.0.1", 11434, "0.0.0.0", Some(0), "LISTEN", 8864, "ollama.exe"),
        e(Proto::Udp, "0.0.0.0", 5353, "", None, "", 1560, "svchost.exe"),
        e(Proto::Udp6, "::", 5355, "", None, "", 1560, "svchost.exe"),
        e(Proto::Udp, "192.168.1.24", 61234, "", None, "", 6208, "OneDrive.exe"),
    ])
}
