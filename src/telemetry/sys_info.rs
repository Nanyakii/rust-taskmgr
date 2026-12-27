//! System-wide CPU (overall + per-logical-core + clock + topology), Memory (+ SMBIOS Type 17),
//! and system counters (processes, threads, handles, uptime).

use crate::win_util::{from_wide_slice, to_wide};
use std::ptr::{null, null_mut};
use windows_sys::Wdk::System::SystemInformation::{
    NtQuerySystemInformation, SystemProcessorPerformanceInformation,
};
use windows_sys::Win32::System::Power::{CallNtPowerInformation, ProcessorInformation};
use windows_sys::Win32::System::ProcessStatus::{K32GetPerformanceInfo, PERFORMANCE_INFORMATION};
use windows_sys::Win32::System::Registry::{
    RegCloseKey, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_LOCAL_MACHINE, KEY_READ, REG_DWORD,
    REG_SZ,
};
use windows_sys::Win32::System::SystemInformation::{
    GetLogicalProcessorInformationEx, GetSystemFirmwareTable, GetSystemInfo, GetTickCount64,
    GlobalMemoryStatusEx, RelationAll, RelationCache, RelationProcessorCore,
    RelationProcessorPackage, MEMORYSTATUSEX, SYSTEM_INFO,
    SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX,
};
use windows_sys::Win32::System::Threading::{IsProcessorFeaturePresent, PF_VIRT_FIRMWARE_ENABLED};

pub const HISTORY_LEN: usize = 60;

/// Fixed-size 60-sample scrolling history buffer (zero heap allocations per tick).
#[derive(Clone, Debug)]
pub struct History60 {
    pub data: [f32; HISTORY_LEN],
}

impl Default for History60 {
    fn default() -> Self {
        Self {
            data: [0.0; HISTORY_LEN],
        }
    }
}

impl History60 {
    pub fn push(&mut self, value: f32) {
        self.data.copy_within(1.., 0);
        self.data[HISTORY_LEN - 1] = if value.is_finite() { value } else { 0.0 };
    }

    pub fn max_value(&self) -> f32 {
        self.data
            .iter()
            .copied()
            .fold(0.0f32, |acc, v| if v.is_finite() && v > acc { v } else { acc })
    }
}

#[repr(C)]
#[derive(Copy, Clone, Default)]
struct SystemProcessorPerformanceInfo {
    idle_time: i64,
    kernel_time: i64,
    user_time: i64,
    dpc_time: i64,
    interrupt_time: i64,
    interrupt_count: u32,
    _pad: u32,
}

#[repr(C)]
#[derive(Copy, Clone, Default)]
struct ProcessorPowerInformation {
    number: u32,
    max_mhz: u32,
    current_mhz: u32,
    mhz_limit: u32,
    max_idle_state: u32,
    current_idle_state: u32,
}

const SYSTEM_MEMORY_LIST_INFORMATION: i32 = 80;
const SYSTEM_STORE_INFORMATION: i32 = 109;
const SYSTEM_STORE_INFORMATION_VERSION: u32 = 1;
const MEM_COMPRESSION_INFO_REQUEST: u32 = 22;
const STORE_COMPRESSION_INFORMATION_VERSION: u32 = 3;

#[repr(C)]
#[derive(Default)]
struct SystemMemoryListInfo {
    zero_page_count: usize,
    free_page_count: usize,
    modified_page_count: usize,
    modified_no_write_page_count: usize,
    bad_page_count: usize,
    page_count_by_priority: [usize; 8],
    repurposed_pages_by_priority: [usize; 8],
    modified_page_count_page_file: usize,
}

#[repr(C)]
struct SystemStoreInfo {
    version: u32,
    command: u32,
    data: *mut std::ffi::c_void,
    length: u32,
}

#[repr(C)]
#[derive(Default)]
struct StoreCompressionInfo {
    version: u32,
    pid: u32,
    working_set: u32,
    total_data_compressed: usize,
    total_compressed_size: usize,
    total_unique_data_compressed: usize,
}

#[derive(Clone, Debug, Default)]
pub struct CpuStaticInfo {
    pub name: String,
    pub base_mhz: f64,
    pub sockets: u32,
    pub physical_cores: u32,
    pub logical_processors: u32,
    pub virtualization_enabled: bool,
    pub l1_bytes: u64,
    pub l2_bytes: u64,
    pub l3_bytes: u64,
}

#[derive(Clone, Debug, Default)]
pub struct MemStaticInfo {
    pub speed_mts: u32,
    pub slots_used: u32,
    pub slots_total: u32,
    pub form_factor: String,
    pub mem_type: String,
}

#[derive(Clone, Debug, Default)]
pub struct CpuMetrics {
    pub total_pct: f32,
    pub kernel_pct: f32,
    pub current_mhz: f64,
    pub process_count: u32,
    pub thread_count: u32,
    pub handle_count: u32,
    pub uptime_ms: u64,
    pub history: History60,
    pub kernel_history: History60,
    pub core_pcts: Vec<f32>,
    pub core_histories: Vec<History60>,
}

#[derive(Clone, Debug, Default)]
pub struct MemoryMetrics {
    pub total_bytes: u64,
    pub in_use_bytes: u64,
    pub available_bytes: u64,
    pub committed_bytes: u64,
    pub commit_limit_bytes: u64,
    pub cached_bytes: u64,
    pub paged_pool_bytes: u64,
    pub nonpaged_pool_bytes: u64,
    pub modified_bytes: u64,
    pub standby_bytes: u64,
    pub free_bytes: u64,
    pub compressed_bytes: u64,
    pub has_memory_lists: bool,
    pub used_pct: f32,
    pub history: History60,
}

pub struct SysInfoCollector {
    pub cpu_static: CpuStaticInfo,
    pub mem_static: MemStaticInfo,
    prev_cores: Vec<SystemProcessorPerformanceInfo>,
    scratch_cores: Vec<SystemProcessorPerformanceInfo>,
    power_buf: Vec<ProcessorPowerInformation>,
}

impl SysInfoCollector {
    pub fn new() -> Self {
        let cpu_static = query_cpu_static_info();
        let mem_static = query_smbios_memory_info();
        let n = cpu_static.logical_processors.max(1) as usize;
        let mut s = Self {
            cpu_static,
            mem_static,
            prev_cores: Vec::new(),
            scratch_cores: vec![SystemProcessorPerformanceInfo::default(); n],
            power_buf: vec![ProcessorPowerInformation::default(); n],
        };
        // Prime initial CPU deltas
        let _ = s.read_core_times();
        s.prev_cores = s.scratch_cores.clone();
        s
    }

    fn read_core_times(&mut self) -> bool {
        let byte_len =
            (self.scratch_cores.len() * std::mem::size_of::<SystemProcessorPerformanceInfo>()) as u32;
        let mut ret_len = 0u32;
        let status = unsafe {
            NtQuerySystemInformation(
                SystemProcessorPerformanceInformation,
                self.scratch_cores.as_mut_ptr() as *mut _,
                byte_len,
                &mut ret_len,
            )
        };
        status == 0
    }

    fn query_current_mhz(&mut self, pdh_perf_pct: Option<f64>) -> f64 {
        if let Some(pct) = pdh_perf_pct {
            if pct.is_finite() && pct > 5.0 && self.cpu_static.base_mhz > 100.0 {
                return (self.cpu_static.base_mhz * pct / 100.0).clamp(200.0, 7000.0);
            }
        }
        let len = (self.power_buf.len() * std::mem::size_of::<ProcessorPowerInformation>()) as u32;
        let rc = unsafe {
            CallNtPowerInformation(
                ProcessorInformation,
                null(),
                0,
                self.power_buf.as_mut_ptr() as *mut _,
                len,
            )
        };
        if rc == 0 && !self.power_buf.is_empty() {
            let sum: f64 = self.power_buf.iter().map(|p| p.current_mhz as f64).sum();
            let avg = sum / self.power_buf.len() as f64;
            if avg > 100.0 {
                return avg;
            }
        }
        self.cpu_static.base_mhz
    }

    pub fn sample(
        &mut self,
        cpu: &mut CpuMetrics,
        mem: &mut MemoryMetrics,
        pdh_cpu_perf_pct: Option<f64>,
    ) {
        let n = self.scratch_cores.len();
        if cpu.core_pcts.len() != n {
            cpu.core_pcts = vec![0.0; n];
            cpu.core_histories = vec![History60::default(); n];
        }

        if self.read_core_times() && self.prev_cores.len() == n {
            let mut sum_busy = 0.0f64;
            let mut sum_kernel = 0.0f64;
            let mut sum_total = 0.0f64;
            for i in 0..n {
                let (pct, kpct, busy, kern, tot) =
                    compute_core_delta(&self.prev_cores[i], &self.scratch_cores[i]);
                cpu.core_pcts[i] = pct;
                cpu.core_histories[i].push(pct);
                sum_busy += busy;
                sum_kernel += kern;
                sum_total += tot;
                let _ = kpct;
            }
            self.prev_cores.copy_from_slice(&self.scratch_cores);
            if sum_total > 0.0 {
                cpu.total_pct = ((sum_busy / sum_total) * 100.0).clamp(0.0, 100.0) as f32;
                cpu.kernel_pct = ((sum_kernel / sum_total) * 100.0).clamp(0.0, 100.0) as f32;
            }
        }
        cpu.history.push(cpu.total_pct);
        cpu.kernel_history.push(cpu.kernel_pct);
        cpu.current_mhz = self.query_current_mhz(pdh_cpu_perf_pct);
        cpu.uptime_ms = unsafe { GetTickCount64() };

        // Performance info + Memory status + Memory Composition Lists
        unsafe {
            let mut page_size = 4096u64;
            let mut pi: PERFORMANCE_INFORMATION = std::mem::zeroed();
            pi.cb = std::mem::size_of::<PERFORMANCE_INFORMATION>() as u32;
            if K32GetPerformanceInfo(&mut pi, pi.cb) != 0 {
                let ps = (pi.PageSize as u64).max(4096);
                page_size = ps;
                cpu.process_count = pi.ProcessCount;
                cpu.thread_count = pi.ThreadCount;
                cpu.handle_count = pi.HandleCount;
                mem.committed_bytes = pi.CommitTotal as u64 * ps;
                mem.commit_limit_bytes = pi.CommitLimit as u64 * ps;
                mem.cached_bytes = pi.SystemCache as u64 * ps;
                mem.paged_pool_bytes = pi.KernelPaged as u64 * ps;
                mem.nonpaged_pool_bytes = pi.KernelNonpaged as u64 * ps;
            }

            let mut ms: MEMORYSTATUSEX = std::mem::zeroed();
            ms.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
            if GlobalMemoryStatusEx(&mut ms) != 0 {
                mem.total_bytes = ms.ullTotalPhys;
                mem.available_bytes = ms.ullAvailPhys;
                mem.in_use_bytes = ms.ullTotalPhys.saturating_sub(ms.ullAvailPhys);
                mem.used_pct = if ms.ullTotalPhys > 0 {
                    ((mem.in_use_bytes as f64 / ms.ullTotalPhys as f64) * 100.0).clamp(0.0, 100.0)
                        as f32
                } else {
                    ms.dwMemoryLoad as f32
                };
            }

            // Disjoint Memory Composition lists (Modified, Standby, Free) via SystemMemoryListInformation (80)
            let mut mli = SystemMemoryListInfo::default();
            let mut ret_len = 0u32;
            let mli_sz = std::mem::size_of::<SystemMemoryListInfo>() as u32;
            let rc_mli = NtQuerySystemInformation(
                SYSTEM_MEMORY_LIST_INFORMATION,
                &mut mli as *mut SystemMemoryListInfo as *mut _,
                mli_sz,
                &mut ret_len,
            );
            if rc_mli == 0 && ret_len == mli_sz {
                let modified = (mli.modified_page_count as u64).saturating_mul(page_size);
                let standby_pages: u64 = mli
                    .page_count_by_priority
                    .iter()
                    .fold(0u64, |acc, &c| acc.saturating_add(c as u64));
                let standby = standby_pages.saturating_mul(page_size);
                let free = (mli.free_page_count as u64)
                    .saturating_add(mli.zero_page_count as u64)
                    .saturating_mul(page_size);
                if modified.saturating_add(standby).saturating_add(free) <= mem.total_bytes.max(1) {
                    mem.modified_bytes = modified;
                    mem.standby_bytes = standby;
                    mem.free_bytes = free;
                    // Exact Windows 11 Task Manager "Em cache" = Standby + Modified
                    mem.cached_bytes = standby.saturating_add(modified);
                    mem.has_memory_lists = true;
                }
            } else {
                // Fallback composition when SystemMemoryListInformation isn't available
                let standby = mem.cached_bytes.min(mem.available_bytes);
                mem.modified_bytes = 0;
                mem.standby_bytes = standby;
                mem.free_bytes = mem.available_bytes.saturating_sub(standby);
                mem.has_memory_lists = false;
            }

            // Compressed memory store (standard user rights!)
            let mut comp = StoreCompressionInfo {
                version: STORE_COMPRESSION_INFORMATION_VERSION,
                ..Default::default()
            };
            let mut req = SystemStoreInfo {
                version: SYSTEM_STORE_INFORMATION_VERSION,
                command: MEM_COMPRESSION_INFO_REQUEST,
                data: &mut comp as *mut StoreCompressionInfo as *mut _,
                length: std::mem::size_of::<StoreCompressionInfo>() as u32,
            };
            let mut store_ret = 0u32;
            let rc_store = NtQuerySystemInformation(
                SYSTEM_STORE_INFORMATION,
                &mut req as *mut SystemStoreInfo as *mut _,
                std::mem::size_of::<SystemStoreInfo>() as u32,
                &mut store_ret,
            );
            if rc_store == 0 {
                mem.compressed_bytes = comp.working_set as u64;
            }
        }
        mem.history.push(mem.used_pct);
    }
}

fn compute_core_delta(
    prev: &SystemProcessorPerformanceInfo,
    curr: &SystemProcessorPerformanceInfo,
) -> (f32, f32, f64, f64, f64) {
    let d_idle = (curr.idle_time - prev.idle_time).max(0) as f64;
    let d_kernel_all = (curr.kernel_time - prev.kernel_time).max(0) as f64;
    let d_user = (curr.user_time - prev.user_time).max(0) as f64;
    // Windows KernelTime includes IdleTime
    let d_kernel = (d_kernel_all - d_idle).max(0.0);
    let total = d_kernel_all + d_user;
    let busy = d_kernel + d_user;
    if total <= 0.0 {
        (0.0, 0.0, 0.0, 0.0, 0.0)
    } else {
        let pct = ((busy / total) * 100.0).clamp(0.0, 100.0) as f32;
        let kpct = ((d_kernel / total) * 100.0).clamp(0.0, 100.0) as f32;
        (pct, kpct, busy, d_kernel, total)
    }
}

fn query_cpu_static_info() -> CpuStaticInfo {
    let mut info = CpuStaticInfo::default();
    unsafe {
        let mut si: SYSTEM_INFO = std::mem::zeroed();
        GetSystemInfo(&mut si);
        info.logical_processors = si.dwNumberOfProcessors.max(1);
        let mut virt = IsProcessorFeaturePresent(PF_VIRT_FIRMWARE_ENABLED) != 0;
        // When Hyper-V / VBS is active, Windows hides PF_VIRT_FIRMWARE_ENABLED and sets CPUID leaf 1 ECX bit 31
        #[cfg(target_arch = "x86_64")]
        if !virt {
            let res = core::arch::x86_64::__cpuid(1);
            if (res.ecx & (1 << 31)) != 0 {
                virt = true;
            }
        }
        info.virtualization_enabled = virt;

        // Registry CPU name & base MHz
        let subkey = to_wide("HARDWARE\\DESCRIPTION\\System\\CentralProcessor\\0");
        let mut hkey: HKEY = null_mut();
        if RegOpenKeyExW(HKEY_LOCAL_MACHINE, subkey.as_ptr(), 0, KEY_READ, &mut hkey) == 0 {
            let name_val = to_wide("ProcessorNameString");
            let mut buf = [0u16; 256];
            let mut len = (buf.len() * 2) as u32;
            let mut rtype = 0u32;
            if RegQueryValueExW(
                hkey,
                name_val.as_ptr(),
                null_mut(),
                &mut rtype,
                buf.as_mut_ptr() as *mut u8,
                &mut len,
            ) == 0
                && rtype == REG_SZ
            {
                info.name = from_wide_slice(&buf).trim().to_string();
            }
            let mhz_val = to_wide("~MHz");
            let mut mhz = 0u32;
            let mut mhz_len = 4u32;
            if RegQueryValueExW(
                hkey,
                mhz_val.as_ptr(),
                null_mut(),
                &mut rtype,
                &mut mhz as *mut u32 as *mut u8,
                &mut mhz_len,
            ) == 0
                && rtype == REG_DWORD
            {
                info.base_mhz = mhz as f64;
            }
            RegCloseKey(hkey);
        }

        // Exact topology & caches via GetLogicalProcessorInformationEx
        let mut needed = 0u32;
        GetLogicalProcessorInformationEx(RelationAll, null_mut(), &mut needed);
        if needed > 0 && needed < 1_048_576 {
            let mut raw = vec![0u8; needed as usize];
            if GetLogicalProcessorInformationEx(
                RelationAll,
                raw.as_mut_ptr() as *mut SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX,
                &mut needed,
            ) != 0
            {
                let mut offset = 0usize;
                while offset + 8 <= needed as usize {
                    let entry = &*(raw.as_ptr().add(offset)
                        as *const SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX);
                    if entry.Size == 0 {
                        break;
                    }
                    if entry.Relationship == RelationProcessorPackage {
                        info.sockets += 1;
                    } else if entry.Relationship == RelationProcessorCore {
                        info.physical_cores += 1;
                    } else if entry.Relationship == RelationCache {
                        let cache = entry.Anonymous.Cache;
                        match cache.Level {
                            1 => info.l1_bytes += cache.CacheSize as u64,
                            2 => info.l2_bytes += cache.CacheSize as u64,
                            3 => info.l3_bytes += cache.CacheSize as u64,
                            _ => {}
                        }
                    }
                    offset += entry.Size as usize;
                }
            }
        }
    }
    if info.name.is_empty() {
        info.name = "Processador x64".to_string();
    }
    if info.sockets == 0 {
        info.sockets = 1;
    }
    if info.physical_cores == 0 {
        info.physical_cores = (info.logical_processors / 2).max(1);
    }
    info
}

/// Parses SMBIOS Type 17 (Memory Device) directly from firmware table (`RSMB`) with zero WMI overhead.
pub fn parse_smbios_memory(raw: &[u8]) -> MemStaticInfo {
    let mut info = MemStaticInfo::default();
    // RawSMBIOSData header is 8 bytes: Used20CallingMethod(1), Major(1), Minor(1), DmiRev(1), Length(4)
    if raw.len() < 12 {
        return info;
    }
    let table_len = u32::from_le_bytes([raw[4], raw[5], raw[6], raw[7]]) as usize;
    let end = (8 + table_len).min(raw.len());
    let mut i = 8usize;
    while i + 4 <= end {
        let rec_type = raw[i];
        let rec_len = raw[i + 1] as usize;
        if rec_len < 4 || i + rec_len > end {
            break;
        }
        if rec_type == 127 {
            break; // End-of-table
        }
        if rec_type == 17 && rec_len >= 23 {
            info.slots_total += 1;
            let size_field = u16::from_le_bytes([raw[i + 12], raw[i + 13]]);
            let populated = size_field != 0 && size_field != 0xFFFF;
            if populated {
                info.slots_used += 1;
                if info.form_factor.is_empty() && rec_len > 14 {
                    info.form_factor = match raw[i + 14] {
                        0x09 => "DIMM".to_string(),
                        0x0D => "SODIMM".to_string(),
                        0x0B => "Linha de chips".to_string(),
                        0x0C => "RIMM".to_string(),
                        0x0E => "SRIMM".to_string(),
                        0x0F => "FB-DIMM".to_string(),
                        0x06 | 0x07 | 0x08 | 0x0A | 0x10 => "Integrada (Soldada)".to_string(),
                        _ => "Integrada".to_string(),
                    };
                }
                if info.mem_type.is_empty() && rec_len > 18 {
                    info.mem_type = match raw[i + 18] {
                        0x18 => "DDR3".to_string(),
                        0x1A => "DDR4".to_string(),
                        0x1B | 0x1C | 0x1D => "LPDDR3".to_string(),
                        0x1E => "LPDDR4".to_string(),
                        0x22 => "DDR5".to_string(),
                        0x23 => "LPDDR5".to_string(),
                        _ => String::new(),
                    };
                }
                // Offset 21: Speed (MT/s), Offset 32: ConfiguredMemorySpeed (SMBIOS 2.7+)
                let speed = u16::from_le_bytes([raw[i + 21], raw[i + 22]]) as u32;
                let conf_speed = if rec_len >= 34 {
                    u16::from_le_bytes([raw[i + 32], raw[i + 33]]) as u32
                } else {
                    0
                };
                let best = if conf_speed > 0 && conf_speed < 60000 {
                    conf_speed
                } else if speed > 0 && speed < 60000 {
                    speed
                } else {
                    0
                };
                if best > info.speed_mts {
                    info.speed_mts = best;
                }
            }
        }
        // Skip string-set terminated by double NUL
        let mut j = i + rec_len;
        while j + 1 < end {
            if raw[j] == 0 && raw[j + 1] == 0 {
                j += 2;
                break;
            }
            j += 1;
        }
        i = j;
    }
    info
}

fn query_smbios_memory_info() -> MemStaticInfo {
    const RSMB: u32 = u32::from_be_bytes(*b"RSMB");
    unsafe {
        let needed = GetSystemFirmwareTable(RSMB, 0, null_mut(), 0);
        if needed == 0 || needed > 2_097_152 {
            return MemStaticInfo::default();
        }
        let mut buf = vec![0u8; needed as usize];
        let written = GetSystemFirmwareTable(RSMB, 0, buf.as_mut_ptr() as *mut _, needed);
        if written == 0 {
            return MemStaticInfo::default();
        }
        parse_smbios_memory(&buf[..written as usize])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_struct_sizes_and_history() {
        assert_eq!(std::mem::size_of::<SystemProcessorPerformanceInfo>(), 48);
        assert_eq!(std::mem::size_of::<ProcessorPowerInformation>(), 24);
        assert_eq!(std::mem::size_of::<SystemMemoryListInfo>(), 176);
        assert_eq!(std::mem::size_of::<StoreCompressionInfo>(), 40);

        let mut h = History60::default();
        h.push(12.5);
        h.push(f32::NAN);
        h.push(44.0);
        assert_eq!(h.data[HISTORY_LEN - 1], 44.0);
        assert_eq!(h.data[HISTORY_LEN - 2], 0.0);
        assert_eq!(h.data[HISTORY_LEN - 3], 12.5);
        assert_eq!(h.max_value(), 44.0);
    }

    #[test]
    fn test_compute_core_delta() {
        let a = SystemProcessorPerformanceInfo {
            idle_time: 1000,
            kernel_time: 1500,
            user_time: 500,
            ..Default::default()
        };
        let b = SystemProcessorPerformanceInfo {
            idle_time: 1500,
            kernel_time: 2250,
            user_time: 750,
            ..Default::default()
        };
        // d_idle=500, d_kernel_all=750 -> d_kernel=250, d_user=250, total=1000, busy=500 -> 50%
        let (pct, kpct, _, _, _) = compute_core_delta(&a, &b);
        assert!((pct - 50.0).abs() < 0.01);
        assert!((kpct - 25.0).abs() < 0.01);
        // Zero delta should not NaN
        let (z, _, _, _, _) = compute_core_delta(&b, &b);
        assert_eq!(z, 0.0);
    }

    #[test]
    fn test_smbios_type17_parser() {
        // Synthetic RawSMBIOSData containing one Type 17 record (len=34) with 3733 MT/s LPDDR4 SODIMM
        let mut raw = vec![0u8; 8 + 34 + 2 + 6];
        let table_len = (34 + 2 + 6) as u32;
        raw[4..8].copy_from_slice(&table_len.to_le_bytes());
        let off = 8;
        raw[off] = 17; // Type 17
        raw[off + 1] = 34; // Length
        raw[off + 12..off + 14].copy_from_slice(&8192u16.to_le_bytes()); // 8 GB
        raw[off + 14] = 0x0D; // SODIMM
        raw[off + 18] = 0x1E; // LPDDR4
        raw[off + 21..off + 23].copy_from_slice(&3733u16.to_le_bytes());
        raw[off + 32..off + 34].copy_from_slice(&3733u16.to_le_bytes());
        // Double NUL terminator at off+34, off+35, then Type 127 end marker
        raw[off + 36] = 127;
        raw[off + 37] = 4;
        let info = parse_smbios_memory(&raw);
        assert_eq!(info.slots_total, 1);
        assert_eq!(info.slots_used, 1);
        assert_eq!(info.speed_mts, 3733);
        assert_eq!(info.form_factor, "SODIMM");
        assert_eq!(info.mem_type, "LPDDR4");

        // Verify SMBIOS Table 76: 0x0B = Row of chips (Surface Book 3 soldered LPDDR4), 0x0C = RIMM
        raw[off + 14] = 0x0B;
        assert_eq!(parse_smbios_memory(&raw).form_factor, "Linha de chips");
        raw[off + 14] = 0x0C;
        assert_eq!(parse_smbios_memory(&raw).form_factor, "RIMM");
    }

    #[test]
    fn test_live_memory_composition_invariant() {
        let mut sys = SysInfoCollector::new();
        let mut cpu = CpuMetrics::default();
        let mut mem = MemoryMetrics::default();
        sys.sample(&mut cpu, &mut mem, None);
        assert!(mem.total_bytes > 0);
        assert!(mem.in_use_bytes <= mem.total_bytes);
        assert!(
            mem.modified_bytes
                .saturating_add(mem.standby_bytes)
                .saturating_add(mem.free_bytes)
                <= mem.total_bytes
        );
    }
}
