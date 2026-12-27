//! Live TCP & UDP Network Connections (IPv4 + IPv6) via pure Win32 `GetExtendedTcpTable`
//! / `GetExtendedUdpTable` and TCP socket termination via `SetTcpEntry(MIB_TCP_STATE_DELETE_TCB)`.
//! Zero bloat, reusable scratch buffer, sampled lazily only when the Connections tab is active!

use crate::telemetry::icons::IconCache;
use crate::telemetry::processes::ProcessEntry;
use std::collections::HashMap;
use std::net::{Ipv4Addr, Ipv6Addr};
use windows_sys::Win32::Foundation::{ERROR_INSUFFICIENT_BUFFER, NO_ERROR};
use windows_sys::Win32::NetworkManagement::IpHelper::{
    GetExtendedTcpTable, GetExtendedUdpTable, SetTcpEntry, MIB_TCP6ROW_OWNER_PID,
    MIB_TCP6TABLE_OWNER_PID, MIB_TCPROW_LH, MIB_TCPROW_LH_0, MIB_TCPROW_OWNER_PID,
    MIB_TCPTABLE_OWNER_PID, MIB_TCP_STATE_DELETE_TCB, MIB_UDP6ROW_OWNER_PID,
    MIB_UDP6TABLE_OWNER_PID, MIB_UDPROW_OWNER_PID, MIB_UDPTABLE_OWNER_PID,
    TCP_TABLE_OWNER_PID_ALL, UDP_TABLE_OWNER_PID,
};
use windows_sys::Win32::Networking::WinSock::{AF_INET, AF_INET6};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConnectionEntry {
    pub pid: u32,
    pub process_name: String,
    pub exe_name: String,
    pub icon_key: String,
    pub protocol: &'static str, // "TCP", "TCPv6", "UDP", "UDPv6"
    pub is_tcp: bool,
    pub ipv6: bool,
    pub local_addr: String,
    pub local_port: u16,
    pub remote_addr: String,
    pub remote_port: u16,
    pub state: &'static str,
    pub raw_state: u32,
}

impl ConnectionEntry {
    pub fn local_endpoint(&self) -> String {
        if self.ipv6 {
            format!("[{}]:{}", self.local_addr, self.local_port)
        } else {
            format!("{}:{}", self.local_addr, self.local_port)
        }
    }

    pub fn remote_endpoint(&self) -> String {
        if self.remote_addr.is_empty() {
            "—".to_string()
        } else if self.ipv6 {
            format!("[{}]:{}", self.remote_addr, self.remote_port)
        } else {
            format!("{}:{}", self.remote_addr, self.remote_port)
        }
    }

    pub fn can_close_tcp(&self) -> bool {
        self.is_tcp
            && !self.ipv6
            && !matches!(self.raw_state, 0 | 1 | 2 | 11 | 12)
            && !self.remote_addr.is_empty()
    }

    pub fn identity_key(&self) -> ConnKey {
        ConnKey {
            pid: self.pid,
            protocol: self.protocol,
            local_addr: self.local_addr.clone(),
            local_port: self.local_port,
            remote_addr: self.remote_addr.clone(),
            remote_port: self.remote_port,
        }
    }
}

/// Stable connection identity so selection never shifts when sockets open/close!
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConnKey {
    pub pid: u32,
    pub protocol: &'static str,
    pub local_addr: String,
    pub local_port: u16,
    pub remote_addr: String,
    pub remote_port: u16,
}

pub fn tcp_state_name(state: u32) -> &'static str {
    match state {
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

fn net_port(raw: u32) -> u16 {
    u16::from_be(raw as u16)
}

pub struct ConnectionsCollector {
    /// 4-byte aligned scratch buffer (`MIB_*TABLE_OWNER_PID` alignment == 4).
    scratch: Vec<u32>,
}

impl ConnectionsCollector {
    pub fn new() -> Self {
        Self {
            scratch: Vec::new(),
        }
    }

    /// Shrinks scratch buffer when user leaves the Connections tab to keep RAM minimal.
    pub fn release_scratch(&mut self) {
        self.scratch = Vec::new();
    }

    fn scratch_bytes(&self) -> usize {
        self.scratch.len() * std::mem::size_of::<u32>()
    }

    fn fetch_table(
        &mut self,
        fill: impl Fn(*mut std::ffi::c_void, *mut u32) -> u32,
    ) -> bool {
        if self.scratch_bytes() < 32 * 1024 {
            self.scratch.resize(8 * 1024, 0);
        }
        for _ in 0..5 {
            let mut size = self.scratch_bytes() as u32;
            let rc = fill(self.scratch.as_mut_ptr() as *mut _, &mut size);
            if rc == NO_ERROR {
                return true;
            }
            if rc == ERROR_INSUFFICIENT_BUFFER {
                let next_bytes = (size as usize + 16384).min(8 * 1024 * 1024);
                let next_words = (next_bytes + 3) / 4;
                if next_words <= self.scratch.len() {
                    return false;
                }
                self.scratch.resize(next_words, 0);
                continue;
            }
            return false;
        }
        false
    }

    pub fn collect(&mut self, processes: &[ProcessEntry], out: &mut Vec<ConnectionEntry>) {
        out.clear();
        let pid_map: HashMap<u32, (&str, &str, &str)> = processes
            .iter()
            .map(|p| {
                (
                    p.pid,
                    (
                        p.display_name.as_str(),
                        p.exe_name.as_str(),
                        p.icon_key.as_str(),
                    ),
                )
            })
            .collect();

        let lookup = |pid: u32| -> (String, String, String) {
            if let Some(&(disp, exe, ico)) = pid_map.get(&pid) {
                let icon = if ico.is_empty() {
                    IconCache::DEFAULT_SYSTEM_KEY.to_string()
                } else {
                    ico.to_string()
                };
                (disp.to_string(), exe.to_string(), icon)
            } else if pid == 0 {
                (
                    "Idle / Kernel".into(),
                    "System".into(),
                    IconCache::DEFAULT_SYSTEM_KEY.to_string(),
                )
            } else if pid == 4 {
                (
                    "NT Kernel & System".into(),
                    "System".into(),
                    IconCache::DEFAULT_SYSTEM_KEY.to_string(),
                )
            } else {
                (
                    format!("PID {}", pid),
                    format!("PID {}", pid),
                    IconCache::DEFAULT_SYSTEM_KEY.to_string(),
                )
            }
        };

        // 1. TCP IPv4
        if self.fetch_table(|ptr, sz| unsafe {
            GetExtendedTcpTable(ptr, sz, 0, AF_INET as u32, TCP_TABLE_OWNER_PID_ALL, 0)
        }) {
            unsafe {
                let tbl = &*(self.scratch.as_ptr() as *const MIB_TCPTABLE_OWNER_PID);
                let max_n = (self.scratch_bytes().saturating_sub(4))
                    / std::mem::size_of::<MIB_TCPROW_OWNER_PID>();
                let count = (tbl.dwNumEntries as usize).min(max_n);
                let rows = std::slice::from_raw_parts(
                    tbl.table.as_ptr() as *const MIB_TCPROW_OWNER_PID,
                    count,
                );
                for r in rows {
                    let listening = r.dwState == 2;
                    let (pname, exe, ico) = lookup(r.dwOwningPid);
                    out.push(ConnectionEntry {
                        pid: r.dwOwningPid,
                        process_name: pname,
                        exe_name: exe,
                        icon_key: ico,
                        protocol: "TCP",
                        is_tcp: true,
                        ipv6: false,
                        local_addr: Ipv4Addr::from(r.dwLocalAddr.to_ne_bytes()).to_string(),
                        local_port: net_port(r.dwLocalPort),
                        remote_addr: if listening {
                            String::new()
                        } else {
                            Ipv4Addr::from(r.dwRemoteAddr.to_ne_bytes()).to_string()
                        },
                        remote_port: if listening { 0 } else { net_port(r.dwRemotePort) },
                        state: tcp_state_name(r.dwState),
                        raw_state: r.dwState,
                    });
                }
            }
        }

        // 2. TCP IPv6
        if self.fetch_table(|ptr, sz| unsafe {
            GetExtendedTcpTable(ptr, sz, 0, AF_INET6 as u32, TCP_TABLE_OWNER_PID_ALL, 0)
        }) {
            unsafe {
                let tbl = &*(self.scratch.as_ptr() as *const MIB_TCP6TABLE_OWNER_PID);
                let max_n = (self.scratch_bytes().saturating_sub(4))
                    / std::mem::size_of::<MIB_TCP6ROW_OWNER_PID>();
                let count = (tbl.dwNumEntries as usize).min(max_n);
                let rows = std::slice::from_raw_parts(
                    tbl.table.as_ptr() as *const MIB_TCP6ROW_OWNER_PID,
                    count,
                );
                for r in rows {
                    let listening = r.dwState == 2;
                    let (pname, exe, ico) = lookup(r.dwOwningPid);
                    out.push(ConnectionEntry {
                        pid: r.dwOwningPid,
                        process_name: pname,
                        exe_name: exe,
                        icon_key: ico,
                        protocol: "TCPv6",
                        is_tcp: true,
                        ipv6: true,
                        local_addr: Ipv6Addr::from(r.ucLocalAddr).to_string(),
                        local_port: net_port(r.dwLocalPort),
                        remote_addr: if listening {
                            String::new()
                        } else {
                            Ipv6Addr::from(r.ucRemoteAddr).to_string()
                        },
                        remote_port: if listening { 0 } else { net_port(r.dwRemotePort) },
                        state: tcp_state_name(r.dwState),
                        raw_state: r.dwState,
                    });
                }
            }
        }

        // 3. UDP IPv4
        if self.fetch_table(|ptr, sz| unsafe {
            GetExtendedUdpTable(ptr, sz, 0, AF_INET as u32, UDP_TABLE_OWNER_PID, 0)
        }) {
            unsafe {
                let tbl = &*(self.scratch.as_ptr() as *const MIB_UDPTABLE_OWNER_PID);
                let max_n = (self.scratch_bytes().saturating_sub(4))
                    / std::mem::size_of::<MIB_UDPROW_OWNER_PID>();
                let count = (tbl.dwNumEntries as usize).min(max_n);
                let rows = std::slice::from_raw_parts(
                    tbl.table.as_ptr() as *const MIB_UDPROW_OWNER_PID,
                    count,
                );
                for r in rows {
                    let (pname, exe, ico) = lookup(r.dwOwningPid);
                    out.push(ConnectionEntry {
                        pid: r.dwOwningPid,
                        process_name: pname,
                        exe_name: exe,
                        icon_key: ico,
                        protocol: "UDP",
                        is_tcp: false,
                        ipv6: false,
                        local_addr: Ipv4Addr::from(r.dwLocalAddr.to_ne_bytes()).to_string(),
                        local_port: net_port(r.dwLocalPort),
                        remote_addr: String::new(),
                        remote_port: 0,
                        state: "—",
                        raw_state: 0,
                    });
                }
            }
        }

        // 4. UDP IPv6
        if self.fetch_table(|ptr, sz| unsafe {
            GetExtendedUdpTable(ptr, sz, 0, AF_INET6 as u32, UDP_TABLE_OWNER_PID, 0)
        }) {
            unsafe {
                let tbl = &*(self.scratch.as_ptr() as *const MIB_UDP6TABLE_OWNER_PID);
                let max_n = (self.scratch_bytes().saturating_sub(4))
                    / std::mem::size_of::<MIB_UDP6ROW_OWNER_PID>();
                let count = (tbl.dwNumEntries as usize).min(max_n);
                let rows = std::slice::from_raw_parts(
                    tbl.table.as_ptr() as *const MIB_UDP6ROW_OWNER_PID,
                    count,
                );
                for r in rows {
                    let (pname, exe, ico) = lookup(r.dwOwningPid);
                    out.push(ConnectionEntry {
                        pid: r.dwOwningPid,
                        process_name: pname,
                        exe_name: exe,
                        icon_key: ico,
                        protocol: "UDPv6",
                        is_tcp: false,
                        ipv6: true,
                        local_addr: Ipv6Addr::from(r.ucLocalAddr).to_string(),
                        local_port: net_port(r.dwLocalPort),
                        remote_addr: String::new(),
                        remote_port: 0,
                        state: "—",
                        raw_state: 0,
                    });
                }
            }
        }

        // Sort ESTABLISHED first, then LISTEN, then rest, then by process name & port
        out.sort_by(|a, b| {
            let rank = |c: &ConnectionEntry| -> u8 {
                match c.raw_state {
                    5 => 0,  // ESTABLISHED
                    2 => 1,  // LISTEN
                    3 | 4 => 2,
                    0 => 4,  // UDP
                    _ => 3,
                }
            };
            rank(a)
                .cmp(&rank(b))
                .then_with(|| a.process_name.to_ascii_lowercase().cmp(&b.process_name.to_ascii_lowercase()))
                .then_with(|| a.local_port.cmp(&b.local_port))
        });
    }
}

/// Closes an active IPv4 TCP connection using `SetTcpEntry(MIB_TCP_STATE_DELETE_TCB)`.
pub fn close_tcp_connection(
    local_addr: &str,
    local_port: u16,
    remote_addr: &str,
    remote_port: u16,
) -> Result<(), String> {
    let local_ip: Ipv4Addr = local_addr
        .parse()
        .map_err(|_| "Fechamento direto via Windows suporta apenas conexões TCP IPv4.".to_string())?;
    let remote_ip: Ipv4Addr = remote_addr
        .parse()
        .map_err(|_| "Endereço remoto inválido para fechamento TCP IPv4.".to_string())?;
    let row = MIB_TCPROW_LH {
        Anonymous: MIB_TCPROW_LH_0 {
            State: MIB_TCP_STATE_DELETE_TCB,
        },
        dwLocalAddr: u32::from_ne_bytes(local_ip.octets()),
        dwLocalPort: local_port.to_be() as u32,
        dwRemoteAddr: u32::from_ne_bytes(remote_ip.octets()),
        dwRemotePort: remote_port.to_be() as u32,
    };
    let rc = unsafe { SetTcpEntry(&row) };
    match rc {
        0 => Ok(()),
        5 | 317 => Err("Requer privilégios de Administrador para fechar conexões TCP.".to_string()),
        code => Err(format!("Não foi possível fechar a conexão TCP (código {}).", code)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_live_connections_collection() {
        let mut col = ConnectionsCollector::new();
        let mut list = Vec::new();
        col.collect(&[], &mut list);
        // Any live Windows machine has listening/active sockets
        assert!(!list.is_empty());
        assert_eq!(tcp_state_name(5), "ESTABLISHED");
        assert_eq!(tcp_state_name(2), "LISTEN");
        assert_eq!(net_port(0x0000_5000), 80); // 80 = 0x0050 -> network byte order 0x5000
        col.release_scratch();
    }
}
