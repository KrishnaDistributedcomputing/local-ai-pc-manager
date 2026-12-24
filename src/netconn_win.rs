//! Windows side of the network endpoint list (v0.12.0): `GetExtendedTcpTable` and
//! `GetExtendedUdpTable` with owner PIDs, IPv4 and IPv6. Read-only, no administrator rights.

// Unsafe is needed here: these IP Helper calls have no safe wrappers. Every block has a SAFETY comment.
#![allow(unsafe_code)]

use std::collections::HashMap;

use windows::Win32::NetworkManagement::IpHelper::{
    GetExtendedTcpTable, GetExtendedUdpTable, MIB_TCP6ROW_OWNER_PID, MIB_TCP6TABLE_OWNER_PID, MIB_TCPROW_OWNER_PID, MIB_TCPTABLE_OWNER_PID,
    MIB_UDP6ROW_OWNER_PID, MIB_UDP6TABLE_OWNER_PID, MIB_UDPROW_OWNER_PID, MIB_UDPTABLE_OWNER_PID, TCP_TABLE_OWNER_PID_ALL,
    UDP_TABLE_OWNER_PID,
};
use windows::Win32::Networking::WinSock::{AF_INET, AF_INET6};

use crate::netconn::{tcp_state, Endpoint, Proto};

fn port_of(raw: u32) -> u16 {
    u16::from_be((raw & 0xFFFF) as u16)
}

fn v4(raw: u32) -> String {
    let b = raw.to_ne_bytes();
    format!("{}.{}.{}.{}", b[0], b[1], b[2], b[3])
}

fn v6(a: [u8; 16]) -> String {
    std::net::Ipv6Addr::from(a).to_string()
}

/// Reads one table into an aligned buffer. `tcp` selects TCP or UDP.
fn table(tcp: bool, family: u32) -> Option<Vec<u64>> {
    let mut size = 0u32;
    // SAFETY: a null buffer only asks for the required size.
    unsafe {
        if tcp {
            let _ = GetExtendedTcpTable(None, &mut size, false, family, TCP_TABLE_OWNER_PID_ALL, 0);
        } else {
            let _ = GetExtendedUdpTable(None, &mut size, false, family, UDP_TABLE_OWNER_PID, 0);
        }
    }
    for _ in 0..4 {
        let mut buf = vec![0u64; (size as usize).div_ceil(8) + 64];
        let mut sz = (buf.len() * 8) as u32;
        // SAFETY: `buf` is valid for `sz` bytes.
        let r = unsafe {
            if tcp {
                GetExtendedTcpTable(Some(buf.as_mut_ptr().cast()), &mut sz, false, family, TCP_TABLE_OWNER_PID_ALL, 0)
            } else {
                GetExtendedUdpTable(Some(buf.as_mut_ptr().cast()), &mut sz, false, family, UDP_TABLE_OWNER_PID, 0)
            }
        };
        if r == 0 {
            return Some(buf);
        }
        if r != 122 {
            // ERROR_INSUFFICIENT_BUFFER
            return None;
        }
        size = sz;
    }
    None
}

fn names() -> HashMap<u32, String> {
    use sysinfo::{ProcessesToUpdate, System};
    let Ok(mut sys) = System::new() else { return HashMap::new() };
    sys.refresh_processes(ProcessesToUpdate::All, true);
    sys.processes().iter().map(|(pid, p)| (pid.as_u32(), p.name().to_string_lossy().into_owned())).collect()
}

pub fn endpoints() -> Result<Vec<Endpoint>, String> {
    let names = names();
    let name =
        |pid: u32| names.get(&pid).cloned().unwrap_or_else(|| if pid == 0 { "System Idle".to_owned() } else { format!("PID {pid}") });
    let mut out = Vec::new();
    let mut any = false;
    for family in [AF_INET.0 as u32, AF_INET6.0 as u32] {
        let v4fam = family == AF_INET.0 as u32;
        if let Some(buf) = table(true, family) {
            any = true;
            let bytes = buf.len() * 8;
            // SAFETY: the API filled `buf` with a table for this family; each row read is bounds-checked.
            unsafe {
                if v4fam {
                    let t = buf.as_ptr().cast::<MIB_TCPTABLE_OWNER_PID>();
                    let rows = std::ptr::addr_of!((*t).table).cast::<MIB_TCPROW_OWNER_PID>();
                    let cap = bytes.saturating_sub(4) / std::mem::size_of::<MIB_TCPROW_OWNER_PID>();
                    for i in 0..((*t).dwNumEntries as usize).min(cap) {
                        let r = rows.add(i).read_unaligned();
                        out.push(Endpoint {
                            proto: Proto::Tcp,
                            local_addr: v4(r.dwLocalAddr),
                            local_port: port_of(r.dwLocalPort),
                            remote_addr: v4(r.dwRemoteAddr),
                            remote_port: Some(port_of(r.dwRemotePort)),
                            state: tcp_state(r.dwState).to_owned(),
                            pid: r.dwOwningPid,
                            process: name(r.dwOwningPid),
                        });
                    }
                } else {
                    let t = buf.as_ptr().cast::<MIB_TCP6TABLE_OWNER_PID>();
                    let rows = std::ptr::addr_of!((*t).table).cast::<MIB_TCP6ROW_OWNER_PID>();
                    let cap = bytes.saturating_sub(4) / std::mem::size_of::<MIB_TCP6ROW_OWNER_PID>();
                    for i in 0..((*t).dwNumEntries as usize).min(cap) {
                        let r = rows.add(i).read_unaligned();
                        out.push(Endpoint {
                            proto: Proto::Tcp6,
                            local_addr: v6(r.ucLocalAddr),
                            local_port: port_of(r.dwLocalPort),
                            remote_addr: v6(r.ucRemoteAddr),
                            remote_port: Some(port_of(r.dwRemotePort)),
                            state: tcp_state(r.dwState).to_owned(),
                            pid: r.dwOwningPid,
                            process: name(r.dwOwningPid),
                        });
                    }
                }
            }
        }
        if let Some(buf) = table(false, family) {
            any = true;
            let bytes = buf.len() * 8;
            // SAFETY: as above, for the UDP tables.
            unsafe {
                if v4fam {
                    let t = buf.as_ptr().cast::<MIB_UDPTABLE_OWNER_PID>();
                    let rows = std::ptr::addr_of!((*t).table).cast::<MIB_UDPROW_OWNER_PID>();
                    let cap = bytes.saturating_sub(4) / std::mem::size_of::<MIB_UDPROW_OWNER_PID>();
                    for i in 0..((*t).dwNumEntries as usize).min(cap) {
                        let r = rows.add(i).read_unaligned();
                        out.push(Endpoint {
                            proto: Proto::Udp,
                            local_addr: v4(r.dwLocalAddr),
                            local_port: port_of(r.dwLocalPort),
                            remote_addr: String::new(),
                            remote_port: None,
                            state: String::new(),
                            pid: r.dwOwningPid,
                            process: name(r.dwOwningPid),
                        });
                    }
                } else {
                    let t = buf.as_ptr().cast::<MIB_UDP6TABLE_OWNER_PID>();
                    let rows = std::ptr::addr_of!((*t).table).cast::<MIB_UDP6ROW_OWNER_PID>();
                    let cap = bytes.saturating_sub(4) / std::mem::size_of::<MIB_UDP6ROW_OWNER_PID>();
                    for i in 0..((*t).dwNumEntries as usize).min(cap) {
                        let r = rows.add(i).read_unaligned();
                        out.push(Endpoint {
                            proto: Proto::Udp6,
                            local_addr: v6(r.ucLocalAddr),
                            local_port: port_of(r.dwLocalPort),
                            remote_addr: String::new(),
                            remote_port: None,
                            state: String::new(),
                            pid: r.dwOwningPid,
                            process: name(r.dwOwningPid),
                        });
                    }
                }
            }
        }
    }
    if !any {
        return Err("Windows did not return the network tables".to_owned());
    }
    out.sort_by(|a, b| {
        a.process.to_ascii_lowercase().cmp(&b.process.to_ascii_lowercase()).then(a.pid.cmp(&b.pid)).then(a.local_port.cmp(&b.local_port))
    });
    Ok(out)
}
