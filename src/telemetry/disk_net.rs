//! Unified PDH English-counter collector (CPU % Performance, GPU Engine, GPU Adapter Memory, PhysicalDisk)
//! plus Disk metadata and Network Interface telemetry via iphlpapi (`GetIfTable2` & `GetAdaptersAddresses`).

use crate::telemetry::gpu::{
    aggregate_gpu_engine_samples, parse_gpu_adapter_luid, GpuAdapterMetrics, PidGpuUsage,
};
use crate::telemetry::sys_info::History60;
use crate::win_util::{from_wide_slice, to_wide};
use std::collections::HashMap;
use std::net::{Ipv4Addr, Ipv6Addr};
use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::{ERROR_BUFFER_OVERFLOW, NO_ERROR};
use windows_sys::Win32::NetworkManagement::IpHelper::{
    FreeMibTable, GetAdaptersAddresses, GetIfTable2, GAA_FLAG_SKIP_ANYCAST,
    GAA_FLAG_SKIP_DNS_SERVER, GAA_FLAG_SKIP_MULTICAST, IP_ADAPTER_ADDRESSES_LH, MIB_IF_TABLE2,
};
use windows_sys::Win32::NetworkManagement::Ndis::IfOperStatusUp;
use windows_sys::Win32::Networking::WinSock::{AF_INET, AF_INET6, AF_UNSPEC, SOCKADDR_IN, SOCKADDR_IN6};
use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
use windows_sys::Win32::System::Performance::{
    PdhAddEnglishCounterW, PdhCloseQuery, PdhCollectQueryData, PdhGetFormattedCounterArrayW,
    PdhGetFormattedCounterValue, PdhOpenQueryW, PDH_FMT_COUNTERVALUE,
    PDH_FMT_COUNTERVALUE_ITEM_W, PDH_FMT_DOUBLE, PDH_MORE_DATA,
};
type PdhHandle = isize;
const PDH_FMT_NOCAP100: u32 = 0x0000_8000;
use windows_sys::Win32::System::Registry::{
    RegCloseKey, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_LOCAL_MACHINE, KEY_READ, REG_SZ,
};

#[derive(Clone, Debug, Default)]
pub struct DiskMetrics {
    pub index: usize,
    pub instance_key: String, // e.g. "0 C:"
    pub label: String,        // e.g. "Disco 0 (C:)"
    pub model: String,        // e.g. "KBG40ZNS256G TOSHIBA MEMORY SSD"
    pub disk_type: String,    // "SSD" or "HDD"
    pub capacity_bytes: u64,
    pub free_bytes: u64,
    pub active_pct: f32,
    pub read_bps: f64,
    pub write_bps: f64,
    pub avg_response_ms: f64,
    pub hist_active: History60,
    pub hist_read_mbs: History60,
    pub hist_write_mbs: History60,
}

#[derive(Clone, Debug, Default)]
pub struct NetAdapterMetrics {
    pub luid: u64,
    pub name: String,        // e.g. "Wi-Fi", "Ethernet"
    pub description: String, // e.g. "Intel(R) Wi-Fi 6 AX201 160MHz"
    pub adapter_type: String,
    pub ipv4: String,
    pub ipv6: String,
    pub link_speed_bps: u64,
    pub send_bytes_sec: f64,
    pub recv_bytes_sec: f64,
    pub util_pct: f32,
    pub hist_recv_kbps: History60,
    pub hist_send_kbps: History60,
    pub prev_in_octets: u64,
    pub prev_out_octets: u64,
    pub has_prev: bool,
}

/// Unified PDH query holding English performance counters so pt-BR and en-US work identically.
pub struct PdhCollector {
    query: PdhHandle,
    cpu_perf_counter: PdhHandle,
    gpu_engine_counter: PdhHandle,
    gpu_ded_mem_counter: PdhHandle,
    gpu_shr_mem_counter: PdhHandle,
    disk_time_counter: PdhHandle,
    disk_read_counter: PdhHandle,
    disk_write_counter: PdhHandle,
    disk_lat_counter: PdhHandle,
    scratch_buf: Vec<u8>,
    primed: bool,
    disk_models: HashMap<usize, (String, String)>,
}

impl PdhCollector {
    pub fn new() -> Self {
        let mut query: PdhHandle = 0;
        let mut cpu_perf: PdhHandle = 0;
        let mut gpu_eng: PdhHandle = 0;
        let mut gpu_ded: PdhHandle = 0;
        let mut gpu_shr: PdhHandle = 0;
        let mut d_time: PdhHandle = 0;
        let mut d_read: PdhHandle = 0;
        let mut d_write: PdhHandle = 0;
        let mut d_lat: PdhHandle = 0;

        unsafe {
            if PdhOpenQueryW(null(), 0, &mut query) == 0 && query != 0 {
                let add = |path: &str, out: &mut PdhHandle| {
                    let w = to_wide(path);
                    let _ = PdhAddEnglishCounterW(query, w.as_ptr(), 0, out);
                };
                add("\\Processor Information(_Total)\\% Processor Performance", &mut cpu_perf);
                add("\\GPU Engine(*)\\Utilization Percentage", &mut gpu_eng);
                add("\\GPU Adapter Memory(*)\\Dedicated Usage", &mut gpu_ded);
                add("\\GPU Adapter Memory(*)\\Shared Usage", &mut gpu_shr);
                add("\\PhysicalDisk(*)\\% Disk Time", &mut d_time);
                add("\\PhysicalDisk(*)\\Disk Read Bytes/sec", &mut d_read);
                add("\\PhysicalDisk(*)\\Disk Write Bytes/sec", &mut d_write);
                add("\\PhysicalDisk(*)\\Avg. Disk sec/Transfer", &mut d_lat);
                let _ = PdhCollectQueryData(query);
            }
        }

        Self {
            query,
            cpu_perf_counter: cpu_perf,
            gpu_engine_counter: gpu_eng,
            gpu_ded_mem_counter: gpu_ded,
            gpu_shr_mem_counter: gpu_shr,
            disk_time_counter: d_time,
            disk_read_counter: d_read,
            disk_write_counter: d_write,
            disk_lat_counter: d_lat,
            scratch_buf: Vec::with_capacity(64 * 1024),
            primed: true,
            disk_models: query_disk_models_from_registry(),
        }
    }

    fn read_single_double(&self, counter: PdhHandle, nocap100: bool) -> Option<f64> {
        if counter == 0 {
            return None;
        }
        unsafe {
            let mut val: PDH_FMT_COUNTERVALUE = std::mem::zeroed();
            let flags = PDH_FMT_DOUBLE | if nocap100 { PDH_FMT_NOCAP100 } else { 0 };
            if PdhGetFormattedCounterValue(counter, flags, null_mut(), &mut val) == 0
                && val.CStatus <= 1
            {
                let d = val.Anonymous.doubleValue;
                if d.is_finite() {
                    return Some(d);
                }
            }
        }
        None
    }

    fn read_array_double(&mut self, counter: PdhHandle, nocap100: bool) -> Vec<(String, f64)> {
        let mut out = Vec::new();
        if counter == 0 {
            return out;
        }
        let flags = PDH_FMT_DOUBLE | if nocap100 { PDH_FMT_NOCAP100 } else { 0 };
        unsafe {
            let mut buf_size = self.scratch_buf.capacity() as u32;
            if buf_size < 16384 {
                self.scratch_buf.resize(16384, 0);
                buf_size = 16384;
            } else {
                self.scratch_buf.resize(buf_size as usize, 0);
            }
            let mut item_count = 0u32;
            let mut rc = PdhGetFormattedCounterArrayW(
                counter,
                flags,
                &mut buf_size,
                &mut item_count,
                self.scratch_buf.as_mut_ptr() as *mut PDH_FMT_COUNTERVALUE_ITEM_W,
            );
            if rc == PDH_MORE_DATA {
                if (buf_size as usize) > 8 * 1024 * 1024 {
                    return out;
                }
                self.scratch_buf.resize(buf_size as usize + 64, 0);
                rc = PdhGetFormattedCounterArrayW(
                    counter,
                    flags,
                    &mut buf_size,
                    &mut item_count,
                    self.scratch_buf.as_mut_ptr() as *mut PDH_FMT_COUNTERVALUE_ITEM_W,
                );
            }
            if rc == 0 && item_count > 0 {
                let items = std::slice::from_raw_parts(
                    self.scratch_buf.as_ptr() as *const PDH_FMT_COUNTERVALUE_ITEM_W,
                    item_count as usize,
                );
                out.reserve(items.len());
                for it in items {
                    if it.szName.is_null() || it.FmtValue.CStatus > 1 {
                        continue;
                    }
                    let mut len = 0usize;
                    while len < 512 && *it.szName.add(len) != 0 {
                        len += 1;
                    }
                    let name = String::from_utf16_lossy(std::slice::from_raw_parts(it.szName, len));
                    let v = it.FmtValue.Anonymous.doubleValue;
                    if v.is_finite() {
                        out.push((name, v));
                    }
                }
            }
        }
        out
    }

    pub fn collect(
        &mut self,
        gpus: &mut [GpuAdapterMetrics],
        pid_gpu: &mut HashMap<u32, PidGpuUsage>,
        disks: &mut Vec<DiskMetrics>,
    ) -> (Option<f64>, f32, f32) {
        if self.query == 0 {
            return (None, 0.0, 0.0);
        }
        unsafe {
            if PdhCollectQueryData(self.query) != 0 {
                return (None, 0.0, 0.0);
            }
        }
        if !self.primed {
            self.primed = true;
            return (None, 0.0, 0.0);
        }

        // 1. CPU % Processor Performance (for exact Turbo Boost GHz)
        let cpu_perf = self.read_single_double(self.cpu_perf_counter, true);

        // 2. GPU Engine per-process & per-adapter utilization
        let gpu_samples = self.read_array_double(self.gpu_engine_counter, false);
        aggregate_gpu_engine_samples(&gpu_samples, gpus, pid_gpu);

        // 3. GPU Dedicated & Shared Adapter Memory
        let ded_samples = self.read_array_double(self.gpu_ded_mem_counter, true);
        let shr_samples = self.read_array_double(self.gpu_shr_mem_counter, true);
        for (inst, val) in ded_samples {
            if let Some(luid) = parse_gpu_adapter_luid(&inst) {
                if let Some(g) = gpus.iter_mut().find(|g| g.luid_key == luid) {
                    g.dedicated_used = val.max(0.0) as u64;
                }
            }
        }
        for (inst, val) in shr_samples {
            if let Some(luid) = parse_gpu_adapter_luid(&inst) {
                if let Some(g) = gpus.iter_mut().find(|g| g.luid_key == luid) {
                    g.shared_used = val.max(0.0) as u64;
                }
            }
        }
        for g in gpus.iter_mut() {
            let vram_pct = if g.dedicated_total > 0 {
                (g.dedicated_used as f64 / g.dedicated_total as f64 * 100.0).clamp(0.0, 100.0) as f32
            } else if g.shared_total > 0 {
                (g.shared_used as f64 / g.shared_total as f64 * 100.0).clamp(0.0, 100.0) as f32
            } else {
                0.0
            };
            g.hist_vram_pct.push(vram_pct);
        }
        let header_gpu_pct = gpus
            .iter()
            .map(|g| g.util_total)
            .fold(0.0f32, f32::max)
            .clamp(0.0, 100.0);

        // 4. Physical Disks
        let d_times = self.read_array_double(self.disk_time_counter, false);
        let d_reads = self.read_array_double(self.disk_read_counter, true);
        let d_writes = self.read_array_double(self.disk_write_counter, true);
        let d_lats = self.read_array_double(self.disk_lat_counter, true);

        let mut map_read: HashMap<String, f64> = d_reads.into_iter().collect();
        let mut map_write: HashMap<String, f64> = d_writes.into_iter().collect();
        let mut map_lat: HashMap<String, f64> = d_lats.into_iter().collect();

        let mut header_disk_pct = 0.0f32;
        let mut seen_keys = Vec::new();
        for (inst, active_raw) in d_times {
            let pct = (active_raw as f32).clamp(0.0, 100.0);
            if inst == "_Total" {
                continue;
            }
            header_disk_pct = header_disk_pct.max(pct);
            seen_keys.push(inst.clone());

            let r_bps = map_read.remove(&inst).unwrap_or(0.0).max(0.0);
            let w_bps = map_write.remove(&inst).unwrap_or(0.0).max(0.0);
            let lat_ms = (map_lat.remove(&inst).unwrap_or(0.0).max(0.0)) * 1000.0;

            if let Some(d) = disks.iter_mut().find(|d| d.instance_key == inst) {
                d.active_pct = pct;
                d.read_bps = r_bps;
                d.write_bps = w_bps;
                d.avg_response_ms = lat_ms;
                d.hist_active.push(pct);
                d.hist_read_mbs.push((r_bps / 1_048_576.0) as f32);
                d.hist_write_mbs.push((w_bps / 1_048_576.0) as f32);
            } else {
                let (idx, drives, label) = parse_physical_disk_instance(&inst);
                let (cap, free) = query_drives_capacity(&drives);
                let (model, dtype) = self
                    .disk_models
                    .get(&idx)
                    .cloned()
                    .unwrap_or_else(|| (format!("Disco físico {}", idx), "SSD".to_string()));
                let mut dm = DiskMetrics {
                    index: idx,
                    instance_key: inst,
                    label,
                    model,
                    disk_type: dtype,
                    capacity_bytes: cap,
                    free_bytes: free,
                    active_pct: pct,
                    read_bps: r_bps,
                    write_bps: w_bps,
                    avg_response_ms: lat_ms,
                    ..Default::default()
                };
                dm.hist_active.push(pct);
                dm.hist_read_mbs.push((r_bps / 1_048_576.0) as f32);
                dm.hist_write_mbs.push((w_bps / 1_048_576.0) as f32);
                disks.push(dm);
            }
        }
        disks.retain(|d| seen_keys.iter().any(|k| k == &d.instance_key));
        disks.sort_by_key(|d| d.index);

        (cpu_perf, header_disk_pct, header_gpu_pct)
    }
}

impl Drop for PdhCollector {
    fn drop(&mut self) {
        if self.query != 0 {
            unsafe {
                let _ = PdhCloseQuery(self.query);
            }
            self.query = 0;
        }
    }
}

/// Parses `"0 C:"` or `"1 D: E:"` into `(index, vec!["C:\\"], "Disco 0 (C:)")`.
pub fn parse_physical_disk_instance(inst: &str) -> (usize, Vec<String>, String) {
    let mut parts = inst.split_whitespace();
    let idx: usize = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    let drives: Vec<String> = parts
        .filter(|p| p.ends_with(':'))
        .map(|p| p.to_string())
        .collect();
    let label = if drives.is_empty() {
        format!("Disco {}", idx)
    } else {
        format!("Disco {} ({})", idx, drives.join(" "))
    };
    (idx, drives, label)
}

fn query_drives_capacity(drives: &[String]) -> (u64, u64) {
    let mut total = 0u64;
    let mut free = 0u64;
    for d in drives {
        let root = to_wide(&format!("{}\\", d));
        let mut avail = 0u64;
        let mut tot = 0u64;
        let mut tot_free = 0u64;
        unsafe {
            if GetDiskFreeSpaceExW(root.as_ptr(), &mut avail, &mut tot, &mut tot_free) != 0 {
                total = total.saturating_add(tot);
                free = free.saturating_add(tot_free);
            }
        }
    }
    (total, free)
}

/// Reads disk friendly model names from `HKLM\SYSTEM\CurrentControlSet\Services\disk\Enum`
/// and detects NVMe/SSD cleanly without spawning PowerShell or loading WMI.
fn query_disk_models_from_registry() -> HashMap<usize, (String, String)> {
    let mut map = HashMap::new();
    unsafe {
        let key_path = to_wide("SYSTEM\\CurrentControlSet\\Services\\disk\\Enum");
        let mut hkey: HKEY = null_mut();
        if RegOpenKeyExW(HKEY_LOCAL_MACHINE, key_path.as_ptr(), 0, KEY_READ, &mut hkey) != 0 {
            return map;
        }
        for idx in 0..16usize {
            let val_name = to_wide(&idx.to_string());
            let mut buf = [0u16; 256];
            let mut len = (buf.len() * 2) as u32;
            let mut rtype = 0u32;
            if RegQueryValueExW(
                hkey,
                val_name.as_ptr(),
                null_mut(),
                &mut rtype,
                buf.as_mut_ptr() as *mut u8,
                &mut len,
            ) == 0
                && rtype == REG_SZ
            {
                let dev_id = from_wide_slice(&buf);
                let upper = dev_id.to_ascii_uppercase();
                let dtype = if upper.contains("NVME") {
                    "SSD (NVMe)".to_string()
                } else if upper.contains("SSD") || upper.contains("FLASH") || upper.contains("KBG") {
                    "SSD".to_string()
                } else if upper.contains("USB") {
                    "USB".to_string()
                } else {
                    "SSD / Disco".to_string()
                };
                // Look up FriendlyName under HKLM\SYSTEM\CurrentControlSet\Enum\<dev_id>
                let enum_path = to_wide(&format!("SYSTEM\\CurrentControlSet\\Enum\\{}", dev_id));
                let mut hdev: HKEY = null_mut();
                let mut model = String::new();
                if RegOpenKeyExW(HKEY_LOCAL_MACHINE, enum_path.as_ptr(), 0, KEY_READ, &mut hdev)
                    == 0
                {
                    let fn_key = to_wide("FriendlyName");
                    let mut mbuf = [0u16; 256];
                    let mut mlen = (mbuf.len() * 2) as u32;
                    let mut mrtype = 0u32;
                    if RegQueryValueExW(
                        hdev,
                        fn_key.as_ptr(),
                        null_mut(),
                        &mut mrtype,
                        mbuf.as_mut_ptr() as *mut u8,
                        &mut mlen,
                    ) == 0
                        && mrtype == REG_SZ
                    {
                        model = from_wide_slice(&mbuf).trim().to_string();
                    }
                    RegCloseKey(hdev);
                }
                if model.is_empty() {
                    model = dev_id;
                }
                let final_type = if model.to_ascii_uppercase().contains("SSD") && !dtype.contains("NVMe") {
                    "SSD".to_string()
                } else {
                    dtype
                };
                map.insert(idx, (model, final_type));
            }
        }
        RegCloseKey(hkey);
    }
    map
}

// ============================================================================
// Network Interface Telemetry (`GetIfTable2` + `GetAdaptersAddresses`)
// ============================================================================

pub struct NetCollector {
    ip_cache: HashMap<u64, (String, String)>, // luid -> (ipv4, ipv6)
    ip_refresh_counter: u32,
}

impl NetCollector {
    pub fn new_deferred() -> Self {
        Self {
            ip_cache: HashMap::new(),
            ip_refresh_counter: 14, // Triggers IP refresh on first sample tick
        }
    }

    fn refresh_ips(&mut self) {
        self.ip_cache.clear();
        unsafe {
            let flags = GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST | GAA_FLAG_SKIP_DNS_SERVER;
            let mut size = 32768u32;
            let mut buf = vec![0u8; size as usize];
            let mut rc = GetAdaptersAddresses(
                AF_UNSPEC as u32,
                flags,
                null_mut(),
                buf.as_mut_ptr() as *mut IP_ADAPTER_ADDRESSES_LH,
                &mut size,
            );
            if rc == ERROR_BUFFER_OVERFLOW {
                buf.resize(size as usize, 0);
                rc = GetAdaptersAddresses(
                    AF_UNSPEC as u32,
                    flags,
                    null_mut(),
                    buf.as_mut_ptr() as *mut IP_ADAPTER_ADDRESSES_LH,
                    &mut size,
                );
            }
            if rc != NO_ERROR {
                return;
            }
            let mut cur = buf.as_ptr() as *const IP_ADAPTER_ADDRESSES_LH;
            while !cur.is_null() {
                let row = &*cur;
                let luid = row.Luid.Value;
                let mut ipv4 = String::new();
                let mut ipv6 = String::new();
                let mut uni = row.FirstUnicastAddress;
                while !uni.is_null() {
                    let ua = &*uni;
                    let sa = ua.Address.lpSockaddr;
                    if !sa.is_null() {
                        let fam = (*sa).sa_family;
                        if fam == AF_INET && ipv4.is_empty() {
                            let s4 = &*(sa as *const SOCKADDR_IN);
                            let ip = Ipv4Addr::from(u32::from_be(s4.sin_addr.S_un.S_addr));
                            ipv4 = ip.to_string();
                        } else if fam == AF_INET6 && ipv6.is_empty() {
                            let s6 = &*(sa as *const SOCKADDR_IN6);
                            let ip = Ipv6Addr::from(s6.sin6_addr.u.Byte);
                            ipv6 = ip.to_string();
                        }
                    }
                    uni = ua.Next;
                }
                self.ip_cache.insert(luid, (ipv4, ipv6));
                cur = row.Next;
            }
        }
    }

    /// Samples all operational network adapters and returns `(header_net_pct, total_bytes_per_sec)`.
    pub fn sample(&mut self, adapters: &mut Vec<NetAdapterMetrics>, dt_secs: f64) -> (f32, f64) {
        self.ip_refresh_counter = self.ip_refresh_counter.wrapping_add(1);
        if self.ip_refresh_counter % 15 == 0 {
            self.refresh_ips();
        }
        let dt = dt_secs.max(0.1);
        let mut table_ptr: *mut MIB_IF_TABLE2 = null_mut();
        let rc = unsafe { GetIfTable2(&mut table_ptr) };
        if rc != NO_ERROR || table_ptr.is_null() {
            return (0.0, 0.0);
        }

        let mut seen = Vec::new();
        let mut total_bps = 0.0f64;
        let mut max_pct = 0.0f32;

        unsafe {
            let count = (*table_ptr).NumEntries as usize;
            let rows = std::slice::from_raw_parts((*table_ptr).Table.as_ptr(), count);
            for row in rows {
                if row.OperStatus != IfOperStatusUp {
                    continue;
                }
                // Skip loopback (24) and virtual filter/miniport noise
                if row.Type == 24 {
                    continue;
                }
                // Bit 1 of InterfaceAndOperStatusFlags is FilterInterface
                let is_filter = (row.InterfaceAndOperStatusFlags._bitfield & 0x02) != 0;
                if is_filter {
                    continue;
                }
                let name = from_wide_slice(&row.Alias);
                let desc = from_wide_slice(&row.Description);
                let lower_desc = desc.to_ascii_lowercase();
                if lower_desc.contains("filter")
                    || lower_desc.contains("qos")
                    || lower_desc.contains("wfp")
                    || lower_desc.contains("kernel debug")
                    || lower_desc.contains("wan miniport")
                    || lower_desc.contains("loopback")
                {
                    continue;
                }
                let luid = row.InterfaceLuid.Value;
                seen.push(luid);

                let link = row.TransmitLinkSpeed.max(row.ReceiveLinkSpeed);
                let (ipv4, ipv6) = self
                    .ip_cache
                    .get(&luid)
                    .cloned()
                    .unwrap_or_default();
                let atype = match row.Type {
                    71 => "Wi-Fi (802.11)".to_string(),
                    6 => "Ethernet".to_string(),
                    53 | 131 => "VPN / Túnel".to_string(),
                    _ => "Rede".to_string(),
                };

                if let Some(ad) = adapters.iter_mut().find(|a| a.luid == luid) {
                    ad.name = name;
                    ad.description = desc;
                    ad.link_speed_bps = link;
                    if !ipv4.is_empty() {
                        ad.ipv4 = ipv4;
                    }
                    if !ipv6.is_empty() {
                        ad.ipv6 = ipv6;
                    }
                    if ad.has_prev {
                        let d_in = row.InOctets.saturating_sub(ad.prev_in_octets) as f64;
                        let d_out = row.OutOctets.saturating_sub(ad.prev_out_octets) as f64;
                        ad.recv_bytes_sec = d_in / dt;
                        ad.send_bytes_sec = d_out / dt;
                    }
                    ad.prev_in_octets = row.InOctets;
                    ad.prev_out_octets = row.OutOctets;
                    ad.has_prev = true;
                    let bits_sec = (ad.recv_bytes_sec + ad.send_bytes_sec) * 8.0;
                    ad.util_pct = if link > 0 && link < 10_000_000_000_000 {
                        ((bits_sec / link as f64) * 100.0).clamp(0.0, 100.0) as f32
                    } else {
                        ((bits_sec / 100_000_000.0) * 100.0).clamp(0.0, 100.0) as f32
                    };
                    ad.hist_recv_kbps.push((ad.recv_bytes_sec * 8.0 / 1000.0) as f32);
                    ad.hist_send_kbps.push((ad.send_bytes_sec * 8.0 / 1000.0) as f32);
                    // Only count physical adapters with valid IP or non-tunnel for header total
                    if row.Type == 71 || row.Type == 6 || ad.recv_bytes_sec + ad.send_bytes_sec > 0.0 {
                        total_bps += ad.recv_bytes_sec + ad.send_bytes_sec;
                        max_pct = max_pct.max(ad.util_pct);
                    }
                } else {
                    let mut ad = NetAdapterMetrics {
                        luid,
                        name,
                        description: desc,
                        adapter_type: atype,
                        ipv4,
                        ipv6,
                        link_speed_bps: link,
                        prev_in_octets: row.InOctets,
                        prev_out_octets: row.OutOctets,
                        has_prev: true,
                        ..Default::default()
                    };
                    ad.hist_recv_kbps.push(0.0);
                    ad.hist_send_kbps.push(0.0);
                    adapters.push(ad);
                }
            }
            FreeMibTable(table_ptr as *const _);
        }

        adapters.retain(|a| seen.contains(&a.luid));
        // Prioritize Wi-Fi / Ethernet first, then others by name
        adapters.sort_by(|a, b| {
            let rank = |t: &str| match t {
                "Wi-Fi (802.11)" => 0,
                "Ethernet" => 1,
                _ => 2,
            };
            rank(&a.adapter_type)
                .cmp(&rank(&b.adapter_type))
                .then_with(|| a.name.cmp(&b.name))
        });

        (max_pct.clamp(0.0, 100.0), total_bps)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_physical_disk_instance() {
        let (idx, drives, label) = parse_physical_disk_instance("0 C:");
        assert_eq!(idx, 0);
        assert_eq!(drives, vec!["C:"]);
        assert_eq!(label, "Disco 0 (C:)");

        let (idx2, drives2, label2) = parse_physical_disk_instance("1 D: E:");
        assert_eq!(idx2, 1);
        assert_eq!(drives2, vec!["D:", "E:"]);
        assert_eq!(label2, "Disco 1 (D: E:)");
    }
}
