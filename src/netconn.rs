//! Network endpoints per process (v0.12.0), inspired by TCPView: TCP and UDP endpoints with the
//! local and remote address and port, the TCP state and the owning process. Read-only, no admin.
//!
//! Pure types and filtering live here; the Windows calls (`GetExtendedTcpTable` /
//! `GetExtendedUdpTable`) live in `netconn_win`; the Linux preview uses `netconn_demo`.

#![forbid(unsafe_code)]
#![cfg_attr(not(windows), allow(dead_code))]

#[cfg(not(windows))]
use crate::netconn_demo as imp;
#[cfg(windows)]
use crate::netconn_win as imp;

pub use imp::endpoints;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Proto {
    Tcp,
    Tcp6,
    Udp,
    Udp6,
}

impl Proto {
    pub fn label(self) -> &'static str {
        match self {
            Proto::Tcp => "TCP",
            Proto::Tcp6 => "TCP6",
            Proto::Udp => "UDP",
            Proto::Udp6 => "UDP6",
        }
    }

    pub fn is_udp(self) -> bool {
        matches!(self, Proto::Udp | Proto::Udp6)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Endpoint {
    pub proto: Proto,
    pub local_addr: String,
    pub local_port: u16,
    /// Empty for UDP (connectionless).
    pub remote_addr: String,
    pub remote_port: Option<u16>,
    /// TCP state ("LISTEN", "ESTABLISHED"...); empty for UDP.
    pub state: String,
    pub pid: u32,
    pub process: String,
}

impl Endpoint {
    pub fn local(&self) -> String {
        join_addr(&self.local_addr, self.local_port)
    }

    pub fn remote(&self) -> String {
        match self.remote_port {
            Some(p) if !self.proto.is_udp() && self.state != "LISTEN" => join_addr(&self.remote_addr, p),
            _ => String::new(),
        }
    }
}

fn join_addr(addr: &str, port: u16) -> String {
    if addr.contains(':') {
        format!("[{addr}]:{port}")
    } else {
        format!("{addr}:{port}")
    }
}

/// TCP state number (MIB_TCP_STATE) to its usual name.
pub fn tcp_state(n: u32) -> &'static str {
    match n {
        1 => "CLOSED",
        2 => "LISTEN",
        3 => "SYN_SENT",
        4 => "SYN_RCVD",
        5 => "ESTABLISHED",
        6 => "FIN_WAIT1",
        7 => "FIN_WAIT2",
        8 => "CLOSE_WAIT",
        9 => "CLOSING",
        10 => "LAST_ACK",
        11 => "TIME_WAIT",
        12 => "DELETE_TCB",
        _ => "UNKNOWN",
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ProtoFilter {
    #[default]
    All,
    Tcp,
    Udp,
    Listening,
}

impl ProtoFilter {
    pub fn label(self) -> &'static str {
        match self {
            ProtoFilter::All => "All",
            ProtoFilter::Tcp => "TCP",
            ProtoFilter::Udp => "UDP",
            ProtoFilter::Listening => "Listening",
        }
    }

    fn keeps(self, e: &Endpoint) -> bool {
        match self {
            ProtoFilter::All => true,
            ProtoFilter::Tcp => !e.proto.is_udp(),
            ProtoFilter::Udp => e.proto.is_udp(),
            ProtoFilter::Listening => e.state == "LISTEN" || e.proto.is_udp(),
        }
    }
}

/// Keeps endpoints matching the protocol filter and a search text (process name, PID, address,
/// port or state; case-insensitive).
pub fn filter<'a>(all: &'a [Endpoint], proto: ProtoFilter, query: &str) -> Vec<&'a Endpoint> {
    let q = query.trim().to_ascii_lowercase();
    all.iter()
        .filter(|e| proto.keeps(e))
        .filter(|e| {
            q.is_empty()
                || e.process.to_ascii_lowercase().contains(&q)
                || e.pid.to_string() == q
                || e.local().to_ascii_lowercase().contains(&q)
                || e.remote().to_ascii_lowercase().contains(&q)
                || e.state.to_ascii_lowercase().contains(&q)
                || e.proto.label().to_ascii_lowercase() == q
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[allow(clippy::too_many_arguments)]
    fn ep(proto: Proto, la: &str, lp: u16, ra: &str, rp: Option<u16>, state: &str, pid: u32, process: &str) -> Endpoint {
        Endpoint {
            proto,
            local_addr: la.into(),
            local_port: lp,
            remote_addr: ra.into(),
            remote_port: rp,
            state: state.into(),
            pid,
            process: process.into(),
        }
    }

    fn sample() -> Vec<Endpoint> {
        vec![
            ep(Proto::Tcp, "0.0.0.0", 445, "0.0.0.0", Some(0), "LISTEN", 4, "System"),
            ep(Proto::Tcp, "192.168.1.5", 51000, "93.184.216.34", Some(443), "ESTABLISHED", 7120, "msedge.exe"),
            ep(Proto::Udp, "::", 5353, "", None, "", 1500, "svchost.exe"),
            ep(Proto::Tcp6, "::1", 8080, "::", Some(0), "LISTEN", 999, "node.exe"),
        ]
    }

    #[test]
    fn protocol_filters() {
        let s = sample();
        assert_eq!(filter(&s, ProtoFilter::All, "").len(), 4);
        assert_eq!(filter(&s, ProtoFilter::Tcp, "").len(), 3);
        assert_eq!(filter(&s, ProtoFilter::Udp, "").len(), 1);
        assert_eq!(filter(&s, ProtoFilter::Listening, "").len(), 3);
    }

    #[test]
    fn text_search_matches_process_pid_address_port_and_state() {
        let s = sample();
        assert_eq!(filter(&s, ProtoFilter::All, "MSEDGE").len(), 1);
        assert_eq!(filter(&s, ProtoFilter::All, "7120").len(), 1);
        assert_eq!(filter(&s, ProtoFilter::All, "93.184").len(), 1);
        assert_eq!(filter(&s, ProtoFilter::All, ":443").len(), 1);
        assert_eq!(filter(&s, ProtoFilter::All, "estab").len(), 1);
        assert_eq!(filter(&s, ProtoFilter::All, "udp").len(), 1);
        assert_eq!(filter(&s, ProtoFilter::Tcp, "udp").len(), 0);
    }

    #[test]
    fn addresses_are_formatted_with_brackets_for_ipv6() {
        let s = sample();
        assert_eq!(s[0].local(), "0.0.0.0:445");
        assert_eq!(s[0].remote(), "");
        assert_eq!(s[1].remote(), "93.184.216.34:443");
        assert_eq!(s[2].local(), "[::]:5353");
        assert_eq!(s[2].remote(), "");
        assert_eq!(s[3].local(), "[::1]:8080");
    }

    #[test]
    fn tcp_states_have_names() {
        assert_eq!(tcp_state(2), "LISTEN");
        assert_eq!(tcp_state(5), "ESTABLISHED");
        assert_eq!(tcp_state(99), "UNKNOWN");
    }
}
