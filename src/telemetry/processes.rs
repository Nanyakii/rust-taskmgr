//! Fast zero-churn process enumeration via `NtQuerySystemInformation(SystemProcessInformation)`,
//! zero-admin path & real 32x32 icon resolution (Win32 + UWP/Store + Defender + System),
//! suspended-thread detection, grouping/pinning/sorting/filtering, automatic rules,
//! and complete Windows 11 process controls (Terminate, Tree, EcoQoS, Suspend/Resume,
//! CPU Affinity, Priority, Command Line, Inspector details, GPU Preference).

use crate::config::ProcessRule;
use crate::telemetry::gpu::PidGpuUsage;
pub use crate::telemetry::icons::IconCache;
use crate::telemetry::icons::PathResolver;
use crate::win_util::{close_handle_safe, from_wide_slice, sid_ptr_to_string, to_wide};
use std::collections::{HashMap, HashSet};
use std::ffi::c_void;
use std::ptr::{null, null_mut};
use windows_sys::Wdk::System::SystemInformation::{
    NtQuerySystemInformation, SystemProcessInformation,
};
use windows_sys::Wdk::System::Threading::NtQueryInformationProcess;
use windows_sys::Win32::Foundation::{FreeLibrary, HANDLE, HMODULE, HWND, LUID, MAX_PATH, UNICODE_STRING};
use windows_sys::Win32::NetworkManagement::IpHelper::{
    GetExtendedTcpTable, GetExtendedUdpTable, MIB_TCP6ROW_OWNER_PID, MIB_TCP6TABLE_OWNER_PID,
    MIB_TCPROW_OWNER_PID, MIB_TCPTABLE_OWNER_PID, MIB_UDP6ROW_OWNER_PID, MIB_UDP6TABLE_OWNER_PID,
    MIB_UDPROW_OWNER_PID, MIB_UDPTABLE_OWNER_PID, TCP_TABLE_OWNER_PID_ALL, UDP_TABLE_OWNER_PID,
};
use windows_sys::Win32::Networking::WinSock::{AF_INET, AF_INET6};
use windows_sys::Win32::Security::{
    GetSidSubAuthority, GetSidSubAuthorityCount, GetTokenInformation, LookupAccountSidW,
    TokenElevation, TokenIntegrityLevel, TokenUser, TOKEN_ELEVATION, TOKEN_MANDATORY_LABEL,
    TOKEN_QUERY, TOKEN_USER,
};
use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows_sys::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW,
    HKEY, HKEY_CURRENT_USER, KEY_READ, KEY_SET_VALUE, REG_SZ,
};
use windows_sys::Win32::System::Threading::{
    GetPriorityClass, GetProcessAffinityMask, GetProcessInformation, IsProcessCritical,
    OpenProcess, OpenProcessToken, ProcessPowerThrottling, QueryFullProcessImageNameW,
    SetPriorityClass, SetProcessAffinityMask, SetProcessInformation, TerminateProcess,
    WaitForSingleObject, ABOVE_NORMAL_PRIORITY_CLASS, BELOW_NORMAL_PRIORITY_CLASS,
    HIGH_PRIORITY_CLASS, IDLE_PRIORITY_CLASS, NORMAL_PRIORITY_CLASS,
    PROCESS_POWER_THROTTLING_CURRENT_VERSION, PROCESS_POWER_THROTTLING_EXECUTION_SPEED,
    PROCESS_POWER_THROTTLING_STATE, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SET_INFORMATION,
    PROCESS_SUSPEND_RESUME, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE, REALTIME_PRIORITY_CLASS,
};
use windows_sys::Win32::UI::Shell::{
    ShellExecuteExW, ShellExecuteW, SEE_MASK_INVOKEIDLIST, SHELLEXECUTEINFOW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

const STATUS_INFO_LENGTH_MISMATCH: i32 = -1073741820; // 0xC0000004
const STATUS_BUFFER_TOO_SMALL: i32 = -1073741789; // 0xC0000023
const STATUS_BUFFER_OVERFLOW: i32 = -2147483643; // 0x80000005
const PROCESS_COMMAND_LINE_INFORMATION: i32 = 60;
const THREAD_STATE_WAITING: u32 = 5;
const WAIT_REASON_SUSPENDED: u32 = 5;

#[link(name = "ntdll")]
extern "system" {
    fn NtSuspendProcess(process: HANDLE) -> i32;
    fn NtResumeProcess(process: HANDLE) -> i32;
}

/// Exact Windows 10/11 x64 layout of `SYSTEM_PROCESS_INFORMATION` (256 bytes).
#[repr(C)]
#[derive(Copy, Clone)]
struct SystemProcessInfoFull {
    next_entry_offset: u32,
    number_of_threads: u32,
    working_set_private_size: i64,
    hard_fault_count: u32,
    number_of_threads_high_watermark: u32,
    cycle_time: u64,
    create_time: i64,
    user_time: i64,
    kernel_time: i64,
    image_name: UNICODE_STRING,
    base_priority: i32,
    unique_process_id: HANDLE,
    inherited_from_unique_process_id: HANDLE,
    handle_count: u32,
    session_id: u32,
    unique_process_key: usize,
    peak_virtual_size: usize,
    virtual_size: usize,
    page_fault_count: u32,
    peak_working_set_size: usize,
    working_set_size: usize,
    quota_peak_paged_pool_usage: usize,
    quota_paged_pool_usage: usize,
    quota_peak_non_paged_pool_usage: usize,
    quota_non_paged_pool_usage: usize,
    pagefile_usage: usize,
    peak_pagefile_usage: usize,
    private_page_count: usize,
    read_operation_count: i64,
    write_operation_count: i64,
    other_operation_count: i64,
    read_transfer_count: i64,
    write_transfer_count: i64,
    other_transfer_count: i64,
}

/// Exact Windows 10/11 x64 layout of `SYSTEM_THREAD_INFORMATION` (80 bytes).
#[repr(C)]
#[derive(Copy, Clone)]
struct SystemThreadInfo {
    kernel_time: i64,
    user_time: i64,
    create_time: i64,
    wait_time: u32,
    start_address: *mut c_void,
    unique_process: HANDLE,
    unique_thread: HANDLE,
    priority: i32,
    base_priority: i32,
    context_switches: u32,
    thread_state: u32,
    wait_reason: u32,
}

#[repr(C)]
#[derive(Default)]
struct ProcessExtendedBasicInfo {
    size: usize,
    exit_status: i32,
    peb_base_address: usize,
    affinity_mask: usize,
    base_priority: i32,
    unique_process_id: usize,
    inherited_from_unique_process_id: usize,
    flags: u32,
}

const IS_FROZEN_FLAG: u32 = 1 << 4;

#[allow(dead_code)]
#[derive(Clone, Debug, Default)]
pub struct ProcessEntry {
    pub pid: u32,
    pub parent_pid: u32,
    pub session_id: u32,
    pub create_time: i64,
    pub exe_name: String,       // e.g. "Antigravity.exe"
    pub display_name: String,   // e.g. "Antigravity", "Explorador de Arquivos"
    pub exe_path: String,
    pub user_name: String,
    pub user_sid: String,
    pub threads: u32,
    pub handles: u32,
    pub base_priority: i32,
    pub priority_class: u32,
    pub efficiency_mode: bool,
    pub suspended: bool,
    pub is_frozen: bool,
    pub cpu_pct: f32,
    pub cpu_total_secs: f64,
    pub mem_private_ws: u64,    // Exact Private Working Set shown by Win11 Task Manager
    pub mem_working_set: u64,
    pub disk_bps: f64,
    pub net_bps: f64,
    pub gpu_pct: f32,
    pub gpu_engine: String,
    pub icon_key: String,       // lookup key into IconCache
}

#[allow(dead_code)]
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum SortColumn {
    Name,
    Status,
    Cpu,
    Memory,
    Disk,
    Network,
    Gpu,
    GpuEngine,
    Pid,
}

#[derive(Clone, Debug)]
pub struct ProcessGroup {
    pub group_key: String,
    pub display_name: String,
    pub icon_key: String,
    pub efficiency_mode: bool,
    pub suspended: bool,
    pub pinned: bool,
    pub note: String,
    pub cpu_pct: f32,
    pub mem_private_ws: u64,
    pub disk_bps: f64,
    pub net_bps: f64,
    pub gpu_pct: f32,
    pub gpu_engine: String,
    pub children: Vec<usize>, // indices into TelemetrySnapshot.processes
}

/// On-demand details queried ONLY for the currently selected PID when Process Inspector is open.
#[derive(Clone, Debug, Default)]
pub struct InspectorProcessDetails {
    pub pid: u32,
    pub create_time: i64,
    pub command_line: Option<String>,
    pub elevated: Option<bool>,
    pub integrity_pt: &'static str,
    pub gpu_pref: GpuPreferenceMode,
    pub affinity_mask: Option<usize>,
}

#[derive(Clone)]
struct PidPrevSample {
    create_time: i64,
    cpu_100ns: i64,
    disk_bytes: i64,
    other_bytes: i64,
}

#[derive(Clone)]
struct PidMeta {
    create_time: i64,
    exe_path: String,
    display_name: String,
    user_name: String,
    user_sid: String,
    icon_key: String,
    priority_class: u32,
    efficiency_mode: bool,
    is_frozen: bool,
    meta_refresh_tick: u32,
}

pub struct ProcessCollector {
    /// 8-byte aligned reusable buffer for `NtQuerySystemInformation(SystemProcessInformation)`.
    nt_buf: Vec<u64>,
    prev_samples: HashMap<u32, PidPrevSample>,
    meta_cache: HashMap<u32, PidMeta>,
    desc_cache: HashMap<String, String>,
    aumid_name_cache: HashMap<String, Option<String>>,
    path_resolver: PathResolver,
    pub icon_cache: IconCache,
    tick: u32,
    num_cpus: f64,
    ver_hmod: HMODULE,
    ver_dll_loaded: bool,
    get_ver_size: Option<unsafe extern "system" fn(*const u16, *mut u32) -> u32>,
    get_ver_info: Option<unsafe extern "system" fn(*const u16, u32, u32, *mut c_void) -> i32>,
    ver_query_val: Option<unsafe extern "system" fn(*const c_void, *const u16, *mut *mut c_void, *mut u32) -> i32>,
}

impl Drop for ProcessCollector {
    fn drop(&mut self) {
        if !self.ver_hmod.is_null() {
            unsafe {
                FreeLibrary(self.ver_hmod);
            }
            self.ver_hmod = null_mut();
        }
    }
}

impl ProcessCollector {
    pub fn new(num_logical_cpus: u32) -> Self {
        Self {
            nt_buf: vec![0u64; 32 * 1024],
            prev_samples: HashMap::with_capacity(256),
            meta_cache: HashMap::with_capacity(256),
            desc_cache: HashMap::with_capacity(128),
            aumid_name_cache: HashMap::with_capacity(32),
            path_resolver: PathResolver::new(),
            icon_cache: IconCache::new(),
            tick: 0,
            num_cpus: num_logical_cpus.max(1) as f64,
            ver_hmod: null_mut(),
            ver_dll_loaded: false,
            get_ver_size: None,
            get_ver_info: None,
            ver_query_val: None,
        }
    }

    /// Number of currently live PIDs whose metadata/icons still haven't been inspected yet.
    pub fn pending_meta_count(&self, procs: &[ProcessEntry]) -> usize {
        procs.iter().filter(|p| !self.meta_cache.contains_key(&p.pid)).count()
    }

    fn load_version_dll(&mut self) {
        if self.ver_dll_loaded {
            return;
        }
        self.ver_dll_loaded = true;
        unsafe {
            let dll = to_wide("version.dll");
            let h = LoadLibraryW(dll.as_ptr());
            if h.is_null() {
                return;
            }
            self.ver_hmod = h;
            self.get_ver_size = GetProcAddress(h, b"GetFileVersionInfoSizeW\0".as_ptr())
                .map(|p| std::mem::transmute(p));
            self.get_ver_info = GetProcAddress(h, b"GetFileVersionInfoW\0".as_ptr())
                .map(|p| std::mem::transmute(p));
            self.ver_query_val = GetProcAddress(h, b"VerQueryValueW\0".as_ptr())
                .map(|p| std::mem::transmute(p));
        }
    }

    fn query_file_description(&self, exe_path: &str) -> Option<String> {
        let (f_size, f_info, f_query) = (self.get_ver_size?, self.get_ver_info?, self.ver_query_val?);
        let wpath = to_wide(exe_path);
        unsafe {
            let mut dummy = 0u32;
            let sz = f_size(wpath.as_ptr(), &mut dummy);
            if sz == 0 || sz > 2 * 1024 * 1024 {
                return None;
            }
            let mut buf = vec![0u8; sz as usize];
            if f_info(wpath.as_ptr(), 0, sz, buf.as_mut_ptr() as *mut c_void) == 0 {
                return None;
            }
            let trans_q = to_wide("\\VarFileInfo\\Translation");
            let mut trans_ptr: *mut c_void = null_mut();
            let mut trans_len = 0u32;
            let (lang, cp) = if f_query(
                buf.as_ptr() as *const c_void,
                trans_q.as_ptr(),
                &mut trans_ptr,
                &mut trans_len,
            ) != 0
                && !trans_ptr.is_null()
                && trans_len >= 4
            {
                let pair = std::slice::from_raw_parts(trans_ptr as *const u16, 2);
                (pair[0], pair[1])
            } else {
                (0x0409u16, 0x04B0u16)
            };

            let sub = to_wide(&format!(
                "\\StringFileInfo\\{:04x}{:04x}\\FileDescription",
                lang, cp
            ));
            let mut val_ptr: *mut c_void = null_mut();
            let mut val_len = 0u32;
            if f_query(
                buf.as_ptr() as *const c_void,
                sub.as_ptr(),
                &mut val_ptr,
                &mut val_len,
            ) != 0
                && !val_ptr.is_null()
                && val_len > 1
            {
                let slice = std::slice::from_raw_parts(val_ptr as *const u16, val_len as usize);
                let desc = from_wide_slice(slice).trim().to_string();
                if !desc.is_empty() {
                    return Some(desc);
                }
            }
        }
        None
    }

    /// Forces immediate refresh of priority/EcoQoS/frozen state on the next sample for mutated PIDs.
    pub fn invalidate_pid_status(&mut self, pids: &[u32]) {
        for &pid in pids {
            if let Some(m) = self.meta_cache.get_mut(&pid) {
                m.meta_refresh_tick = self.tick.wrapping_sub(100);
            }
        }
    }

    /// Queries `NtQuerySystemInformation(SystemProcessInformation)` into `self.nt_buf` (8-byte aligned).
    fn query_nt_process_snapshot(&mut self) -> bool {
        let mut ret_len = 0u32;
        loop {
            let byte_len = self.nt_buf.len() * std::mem::size_of::<u64>();
            let status = unsafe {
                NtQuerySystemInformation(
                    SystemProcessInformation,
                    self.nt_buf.as_mut_ptr() as *mut c_void,
                    byte_len as u32,
                    &mut ret_len,
                )
            };
            if status == STATUS_INFO_LENGTH_MISMATCH {
                let next_bytes = (ret_len as usize + 65536).max(byte_len * 2);
                if next_bytes > 32 * 1024 * 1024 {
                    return false;
                }
                self.nt_buf.resize((next_bytes + 7) / 8, 0);
                continue;
            }
            return status == 0;
        }
    }

    /// Ultra-lightweight rule check for Tray / Widget / non-Processes tabs (~0 KB extra RAM, no icons!).
    pub fn evaluate_rules_lightweight(
        &mut self,
        rules: &[ProcessRule],
        rule_engine: &mut RuleEngine,
    ) -> usize {
        let has_enabled = rules.iter().any(|r| {
            r.enabled
                && !r.exe_name.is_empty()
                && (r.efficiency_mode.is_some() || r.priority.is_some() || r.gpu_pref.is_some())
        });
        if !has_enabled {
            return rule_engine.evaluate(rules, &[]);
        }
        if !self.query_nt_process_snapshot() {
            return 0;
        }

        let active_names: HashMap<&str, &ProcessRule> = rules
            .iter()
            .filter(|r| {
                r.enabled
                    && !r.exe_name.is_empty()
                    && (r.efficiency_mode.is_some() || r.priority.is_some() || r.gpu_pref.is_some())
            })
            .map(|r| (r.exe_name.as_str(), r))
            .collect();

        let mut mini_procs: Vec<ProcessEntry> = Vec::with_capacity(256);
        let base_ptr = self.nt_buf.as_ptr() as *const u8;
        let max_len = self.nt_buf.len() * std::mem::size_of::<u64>();
        let header_sz = std::mem::size_of::<SystemProcessInfoFull>();
        let mut offset = 0usize;

        while offset + header_sz <= max_len {
            let spi = unsafe { &*(base_ptr.add(offset) as *const SystemProcessInfoFull) };
            let pid = spi.unique_process_id as usize as u32;
            if pid > 4 && !spi.image_name.Buffer.is_null() && spi.image_name.Length > 0 {
                let chars = (spi.image_name.Length / 2) as usize;
                let exe_name = unsafe {
                    String::from_utf16_lossy(std::slice::from_raw_parts(spi.image_name.Buffer, chars))
                };
                let exe_low = exe_name.to_ascii_lowercase();
                let mut entry = ProcessEntry {
                    pid,
                    create_time: spi.create_time,
                    exe_name,
                    priority_class: 0,
                    ..Default::default()
                };
                if let Some(&rule) = active_names.get(exe_low.as_str()) {
                    let (prio, eco, _) = query_priority_eco_frozen(pid);
                    entry.priority_class = prio;
                    entry.efficiency_mode = eco;
                    if rule.gpu_pref.is_some() {
                        if let Some(p) = self.path_resolver.resolve_pid_path(pid) {
                            entry.exe_path = p;
                        }
                    }
                }
                mini_procs.push(entry);
            }
            if spi.next_entry_offset == 0 {
                break;
            }
            offset = offset.saturating_add(spi.next_entry_offset as usize);
        }

        let mut mutated = Vec::new();
        let n = rule_engine.evaluate_tracking(rules, &mini_procs, &mut mutated);
        if !mutated.is_empty() {
            self.invalidate_pid_status(&mutated);
        }
        n
    }

    pub fn sample(
        &mut self,
        out_procs: &mut Vec<ProcessEntry>,
        dt_secs: f64,
        pid_gpu: &HashMap<u32, PidGpuUsage>,
        total_net_bps: f64,
        fast_first_paint: bool,
    ) {
        self.tick = self.tick.wrapping_add(1);
        let dt = dt_secs.max(0.1);

        // 1. Query NtQuerySystemInformation(SystemProcessInformation) reusing persistent 8-byte-aligned buffer!
        if !self.query_nt_process_snapshot() {
            return;
        }

        if !fast_first_paint {
            self.load_version_dll();
        }
        // Only query active network socket PIDs when system network traffic is actually non-zero!
        let tcp_pids = if fast_first_paint || total_net_bps <= 100.0 {
            HashSet::new()
        } else {
            query_active_net_pids()
        };

        out_procs.clear();
        let mut alive_pids: HashSet<u32> = HashSet::with_capacity(256);
        let mut other_io_deltas: Vec<(usize, f64)> = Vec::new();
        let mut total_tcp_other_io = 0.0f64;

        let mut offset = 0usize;
        let max_len = self.nt_buf.len() * std::mem::size_of::<u64>();
        let buf_ptr = self.nt_buf.as_ptr() as *const u8;
        let header_sz = std::mem::size_of::<SystemProcessInfoFull>();
        let thread_sz = std::mem::size_of::<SystemThreadInfo>();

        // On pre-ShowWindow fast_first_paint, resolve 0 disk icons so first window opens in < 80ms!
        // Right after ShowWindow, resolve generously so EVERY process gets its real icon within 1-2 ticks!
        let mut new_meta_budget = if fast_first_paint {
            0usize
        } else if self.tick <= 4 {
            160usize
        } else {
            96usize
        };

        while offset + header_sz <= max_len {
            let base = unsafe { buf_ptr.add(offset) };
            let spi = unsafe { &*(base as *const SystemProcessInfoFull) };
            let pid = spi.unique_process_id as usize as u32;
            let parent_pid = spi.inherited_from_unique_process_id as usize as u32;

            // Detect suspended state directly from the trailing SYSTEM_THREAD_INFORMATION array (0 extra syscalls!)
            let max_threads = (max_len - offset - header_sz) / thread_sz;
            let n_threads = (spi.number_of_threads as usize).min(max_threads);
            let suspended = if n_threads > 0 {
                let threads =
                    unsafe { std::slice::from_raw_parts(base.add(header_sz) as *const SystemThreadInfo, n_threads) };
                threads
                    .iter()
                    .all(|t| t.thread_state == THREAD_STATE_WAITING && t.wait_reason == WAIT_REASON_SUSPENDED)
            } else {
                false
            };

            // Skip System Idle Process (PID 0) in user list
            if pid != 0 {
                alive_pids.insert(pid);
                let exe_name = if !spi.image_name.Buffer.is_null() && spi.image_name.Length > 0 {
                    let chars = (spi.image_name.Length / 2) as usize;
                    unsafe {
                        String::from_utf16_lossy(std::slice::from_raw_parts(
                            spi.image_name.Buffer,
                            chars,
                        ))
                    }
                } else if pid == 4 {
                    "System".to_string()
                } else {
                    format!("PID {}", pid)
                };

                let cpu_100ns = spi.kernel_time.saturating_add(spi.user_time);
                let disk_bytes = spi
                    .read_transfer_count
                    .saturating_add(spi.write_transfer_count);
                let other_bytes = spi.other_transfer_count;

                let (cpu_pct, disk_bps, other_bps) =
                    if let Some(prev) = self.prev_samples.get(&pid) {
                        if prev.create_time == spi.create_time {
                            let d_cpu = (cpu_100ns - prev.cpu_100ns).max(0) as f64;
                            let d_disk = (disk_bytes - prev.disk_bytes).max(0) as f64;
                            let d_other = (other_bytes - prev.other_bytes).max(0) as f64;
                            let cpu = (d_cpu / (dt * 10_000_000.0 * self.num_cpus) * 100.0)
                                .clamp(0.0, 100.0) as f32;
                            (cpu, d_disk / dt, d_other / dt)
                        } else {
                            (0.0, 0.0, 0.0)
                        }
                    } else {
                        (0.0, 0.0, 0.0)
                    };

                self.prev_samples.insert(
                    pid,
                    PidPrevSample {
                        create_time: spi.create_time,
                        cpu_100ns,
                        disk_bytes,
                        other_bytes,
                    },
                );

                // Lazy cached metadata (zero-admin path, UWP/FileDescription, real 32x32 icon, user, priority, EcoQoS)
                let need_new = match self.meta_cache.get(&pid) {
                    Some(m) => m.create_time != spi.create_time,
                    None => true,
                };
                if need_new && new_meta_budget > 0 {
                    new_meta_budget -= 1;
                    let meta = self.inspect_pid_meta(pid, spi.create_time, &exe_name);
                    self.meta_cache.insert(pid, meta);
                } else if !fast_first_paint {
                    if let Some(m) = self.meta_cache.get_mut(&pid) {
                        if self.tick.wrapping_sub(m.meta_refresh_tick) >= 4 {
                            m.meta_refresh_tick = self.tick;
                            let (prio, eco, frozen) = query_priority_eco_frozen(pid);
                            if prio != 0 {
                                m.priority_class = prio;
                                m.efficiency_mode = eco;
                                m.is_frozen = frozen;
                            }
                        }
                    }
                }

                let (exe_path, display_name, user_name, user_sid, icon_key, priority_class, efficiency_mode, is_frozen) =
                    if let Some(m) = self.meta_cache.get(&pid) {
                        (
                            m.exe_path.clone(),
                            m.display_name.clone(),
                            m.user_name.clone(),
                            m.user_sid.clone(),
                            m.icon_key.clone(),
                            m.priority_class,
                            m.efficiency_mode,
                            m.is_frozen,
                        )
                    } else {
                        (
                            String::new(),
                            friendly_fallback_name(pid, &exe_name),
                            String::new(),
                            String::new(),
                            IconCache::DEFAULT_SYSTEM_KEY.to_string(),
                            NORMAL_PRIORITY_CLASS,
                            false,
                            false,
                        )
                    };

                let mem_private_ws = if spi.working_set_private_size > 0 {
                    spi.working_set_private_size as u64
                } else {
                    spi.working_set_size as u64
                };

                let (gpu_pct, gpu_engine) = pid_gpu
                    .get(&pid)
                    .map(|g| (g.total_pct, g.engine_label.clone()))
                    .unwrap_or_default();

                let idx = out_procs.len();
                if total_net_bps > 100.0 && tcp_pids.contains(&pid) && other_bps > 0.0 {
                    other_io_deltas.push((idx, other_bps));
                    total_tcp_other_io += other_bps;
                }

                out_procs.push(ProcessEntry {
                    pid,
                    parent_pid,
                    session_id: spi.session_id,
                    create_time: spi.create_time,
                    exe_name,
                    display_name,
                    exe_path,
                    user_name,
                    user_sid,
                    threads: spi.number_of_threads,
                    handles: spi.handle_count,
                    base_priority: spi.base_priority,
                    priority_class,
                    efficiency_mode,
                    suspended: suspended || is_frozen,
                    is_frozen,
                    cpu_pct,
                    cpu_total_secs: (cpu_100ns.max(0) as f64) / 10_000_000.0,
                    mem_private_ws,
                    mem_working_set: spi.working_set_size as u64,
                    disk_bps,
                    net_bps: 0.0,
                    gpu_pct,
                    gpu_engine,
                    icon_key,
                });
            }

            if spi.next_entry_offset == 0 {
                break;
            }
            offset = offset.saturating_add(spi.next_entry_offset as usize);
        }

        if total_tcp_other_io > 0.0 && total_net_bps > 100.0 {
            for (idx, weight) in other_io_deltas {
                let share = (weight / total_tcp_other_io) * total_net_bps;
                out_procs[idx].net_bps = share.min(weight);
            }
        }

        // Evict exited PIDs so memory NEVER grows!
        self.prev_samples.retain(|pid, _| alive_pids.contains(pid));
        self.meta_cache.retain(|pid, _| alive_pids.contains(pid));
    }

    fn inspect_pid_meta(&mut self, pid: u32, create_time: i64, exe_name: &str) -> PidMeta {
        let mut exe_path = String::new();
        let mut user_name = String::new();
        let mut user_sid = String::new();
        let mut priority_class = NORMAL_PRIORITY_CLASS;
        let mut efficiency_mode = false;
        let mut is_frozen = false;
        let mut pkg_full_name: Option<String> = None;
        let mut aumid: Option<String> = None;

        unsafe {
            let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if !h.is_null() {
                let mut buf = [0u16; MAX_PATH as usize * 2];
                let mut len = buf.len() as u32;
                if QueryFullProcessImageNameW(h, 0, buf.as_mut_ptr(), &mut len) != 0 && len > 0 {
                    exe_path = String::from_utf16_lossy(&buf[..len as usize]);
                }
                let p = GetPriorityClass(h);
                if p != 0 {
                    priority_class = p;
                }
                efficiency_mode = query_handle_eco_qos(h) || priority_class == IDLE_PRIORITY_CLASS;
                is_frozen = query_handle_frozen(h);
                let (uname, usid) = query_process_username(h);
                user_name = uname;
                user_sid = usid;
                let (pkg, au) = self.icon_cache.query_package_identity(h);
                pkg_full_name = pkg;
                aumid = au;
                close_handle_safe(h);
            }
        }

        // Zero-admin fallback for protected/elevated/system processes (MsMpEng, dwm, SecurityHealthService, etc.!)
        if exe_path.is_empty() && pid > 4 {
            if let Some(resolved) = self.path_resolver.resolve_pid_path(pid) {
                exe_path = resolved;
            }
        }

        // Resolve authentic Windows 11 localized display name (System -> UWP Shell -> PE FileDescription -> fallback)
        let uwp_name = aumid.as_deref().and_then(|a| {
            // Skip generic helper exes inheriting a package identity (RuntimeBroker, conhost, etc.)
            let low = exe_name.to_ascii_lowercase();
            if matches!(
                low.as_str(),
                "runtimebroker.exe" | "conhost.exe" | "backgroundtaskhost.exe" | "dllhost.exe" | "svchost.exe"
            ) {
                return None;
            }
            let key = a.to_ascii_lowercase();
            if let Some(cached) = self.aumid_name_cache.get(&key) {
                cached.clone()
            } else {
                let n = IconCache::query_uwp_display_name(a);
                if self.aumid_name_cache.len() < 128 {
                    self.aumid_name_cache.insert(key, n.clone());
                }
                n
            }
        });

        let display_name = if let Some(localized) = localized_system_display_name(pid, exe_name) {
            localized.to_string()
        } else if let Some(uwp) = uwp_name {
            uwp
        } else if !exe_path.is_empty() {
            let path_key = exe_path.to_ascii_lowercase();
            if let Some(cached) = self.desc_cache.get(&path_key) {
                cached.clone()
            } else {
                let d = self
                    .query_file_description(&exe_path)
                    .unwrap_or_else(|| friendly_fallback_name(pid, exe_name));
                if self.desc_cache.len() < 256 {
                    self.desc_cache.insert(path_key, d.clone());
                }
                d
            }
        } else {
            friendly_fallback_name(pid, exe_name)
        };

        // Never give helper processes like RuntimeBroker/conhost the parent UWP app's icon!
        let icon_aumid = aumid.as_deref().filter(|_| {
            let low = exe_name.to_ascii_lowercase();
            !matches!(
                low.as_str(),
                "runtimebroker.exe" | "conhost.exe" | "backgroundtaskhost.exe" | "dllhost.exe" | "svchost.exe"
            )
        });
        let icon_key = self.icon_cache.ensure_process_icon(
            exe_name,
            &exe_path,
            pkg_full_name.as_deref(),
            icon_aumid,
        );

        PidMeta {
            create_time,
            exe_path,
            display_name,
            user_name,
            user_sid,
            icon_key,
            priority_class,
            efficiency_mode,
            is_frozen,
            meta_refresh_tick: self.tick,
        }
    }
}

fn localized_system_display_name(pid: u32, exe_name: &str) -> Option<&'static str> {
    if pid == 4 {
        return Some("NT Kernel & System");
    }
    if exe_name.eq_ignore_ascii_case("explorer.exe") {
        return Some("Explorador de Arquivos");
    }
    if exe_name.eq_ignore_ascii_case("dwm.exe") {
        return Some("Gerenciador de Janelas da Área de Trabalho");
    }
    if exe_name.eq_ignore_ascii_case("cmd.exe") {
        return Some("Prompt de Comando");
    }
    if exe_name.eq_ignore_ascii_case("MsMpEng.exe") {
        return Some("Microsoft Defender Antimalware Service");
    }
    if exe_name.eq_ignore_ascii_case("MpDefenderCoreService.exe") {
        return Some("Microsoft Defender Core Service");
    }
    if exe_name.eq_ignore_ascii_case("SecurityHealthService.exe") {
        return Some("Serviço de Segurança do Windows");
    }
    if exe_name.eq_ignore_ascii_case("Taskmgr.exe") {
        return Some("Gerenciador de Tarefas");
    }
    if exe_name.eq_ignore_ascii_case("ctfmon.exe") {
        return Some("Carregador CTF");
    }
    None
}

fn friendly_fallback_name(pid: u32, exe_name: &str) -> String {
    if let Some(loc) = localized_system_display_name(pid, exe_name) {
        return loc.to_string();
    }
    exe_name
        .strip_suffix(".exe")
        .or_else(|| exe_name.strip_suffix(".EXE"))
        .unwrap_or(exe_name)
        .to_string()
}

unsafe fn query_handle_eco_qos(h: HANDLE) -> bool {
    let mut state = PROCESS_POWER_THROTTLING_STATE {
        Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
        ControlMask: 0,
        StateMask: 0,
    };
    GetProcessInformation(
        h,
        ProcessPowerThrottling,
        &mut state as *mut PROCESS_POWER_THROTTLING_STATE as *mut c_void,
        std::mem::size_of::<PROCESS_POWER_THROTTLING_STATE>() as u32,
    ) != 0
        && (state.ControlMask & state.StateMask & PROCESS_POWER_THROTTLING_EXECUTION_SPEED) != 0
}

unsafe fn query_handle_frozen(h: HANDLE) -> bool {
    let mut info = ProcessExtendedBasicInfo {
        size: std::mem::size_of::<ProcessExtendedBasicInfo>(),
        ..Default::default()
    };
    let mut ret_len = 0u32;
    let status = NtQueryInformationProcess(
        h,
        0, // ProcessBasicInformation
        &mut info as *mut ProcessExtendedBasicInfo as *mut c_void,
        std::mem::size_of::<ProcessExtendedBasicInfo>() as u32,
        &mut ret_len,
    );
    status >= 0 && (info.flags & IS_FROZEN_FLAG) != 0
}

fn query_priority_eco_frozen(pid: u32) -> (u32, bool, bool) {
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return (0, false, false);
        }
        let p = GetPriorityClass(h);
        let eco = query_handle_eco_qos(h) || p == IDLE_PRIORITY_CLASS;
        let frozen = query_handle_frozen(h);
        close_handle_safe(h);
        (p, eco, frozen)
    }
}

fn query_process_username(hproc: HANDLE) -> (String, String) {
    unsafe {
        let mut htok: HANDLE = null_mut();
        if OpenProcessToken(hproc, TOKEN_QUERY, &mut htok) == 0 || htok.is_null() {
            return (String::new(), String::new());
        }
        let mut needed = 0u32;
        GetTokenInformation(htok, TokenUser, null_mut(), 0, &mut needed);
        let mut out_name = String::new();
        let mut out_sid = String::new();
        if needed > 0 && needed < 4096 {
            let mut buf = vec![0u8; needed as usize];
            if GetTokenInformation(htok, TokenUser, buf.as_mut_ptr() as *mut _, needed, &mut needed)
                != 0
            {
                let tu = &*(buf.as_ptr() as *const TOKEN_USER);
                out_sid = sid_ptr_to_string(tu.User.Sid as *mut c_void);
                let mut name = [0u16; 128];
                let mut dom = [0u16; 128];
                let mut nlen = name.len() as u32;
                let mut dlen = dom.len() as u32;
                let mut use_kind = 0i32;
                if LookupAccountSidW(
                    null(),
                    tu.User.Sid,
                    name.as_mut_ptr(),
                    &mut nlen,
                    dom.as_mut_ptr(),
                    &mut dlen,
                    &mut use_kind,
                ) != 0
                {
                    out_name = String::from_utf16_lossy(&name[..nlen as usize]);
                }
            }
        }
        close_handle_safe(htok);
        (out_name, out_sid)
    }
}

/// Reads a process's command line via `NtQueryInformationProcess(ProcessCommandLineInformation = 60)`.
pub fn query_process_command_line(pid: u32) -> Option<String> {
    if pid <= 4 {
        return None;
    }
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return None;
        }
        let mut buf = vec![0u64; 128];
        let mut result = None;
        for _ in 0..3 {
            let mut needed = 0u32;
            let byte_len = buf.len() * std::mem::size_of::<u64>();
            let status = NtQueryInformationProcess(
                h,
                PROCESS_COMMAND_LINE_INFORMATION,
                buf.as_mut_ptr() as *mut c_void,
                byte_len as u32,
                &mut needed,
            );
            if status == STATUS_INFO_LENGTH_MISMATCH
                || status == STATUS_BUFFER_TOO_SMALL
                || status == STATUS_BUFFER_OVERFLOW
            {
                if needed == 0 || needed > 128 * 1024 {
                    break;
                }
                buf.resize((needed as usize + 39) / 8, 0);
                continue;
            }
            if status >= 0 && byte_len >= std::mem::size_of::<UNICODE_STRING>() {
                let us = &*(buf.as_ptr() as *const UNICODE_STRING);
                let buf_start = buf.as_ptr() as usize;
                let buf_end = buf_start + byte_len;
                let str_start = us.Buffer as usize;
                let str_bytes = us.Length as usize;
                if !us.Buffer.is_null()
                    && str_bytes > 0
                    && str_start >= buf_start
                    && str_start.saturating_add(str_bytes) <= buf_end
                {
                    let chars = str_bytes / 2;
                    let s = String::from_utf16_lossy(std::slice::from_raw_parts(us.Buffer, chars))
                        .trim()
                        .to_string();
                    if !s.is_empty() {
                        result = Some(s);
                    }
                }
            }
            break;
        }
        close_handle_safe(h);
        result
    }
}

/// On-demand details query for the Process Inspector side panel (single PID only).
pub fn query_inspector_details(pid: u32, create_time: i64, exe_path: &str) -> InspectorProcessDetails {
    let mut details = InspectorProcessDetails {
        pid,
        create_time,
        command_line: query_process_command_line(pid),
        elevated: None,
        integrity_pt: "Desconhecido",
        gpu_pref: get_exe_gpu_preference(exe_path),
        affinity_mask: get_process_affinity(pid).ok().map(|(pm, _)| pm),
    };
    if pid <= 4 {
        details.integrity_pt = "Sistema";
        return details;
    }
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return details;
        }
        let mut htok: HANDLE = null_mut();
        if OpenProcessToken(h, TOKEN_QUERY, &mut htok) != 0 && !htok.is_null() {
            // Elevation
            let mut elev: TOKEN_ELEVATION = std::mem::zeroed();
            let mut ret = 0u32;
            if GetTokenInformation(
                htok,
                TokenElevation,
                &mut elev as *mut TOKEN_ELEVATION as *mut _,
                std::mem::size_of::<TOKEN_ELEVATION>() as u32,
                &mut ret,
            ) != 0
            {
                details.elevated = Some(elev.TokenIsElevated != 0);
            }
            // Integrity level
            let mut needed = 0u32;
            GetTokenInformation(htok, TokenIntegrityLevel, null_mut(), 0, &mut needed);
            if needed > 0 && needed < 4096 {
                let mut buf = vec![0u8; needed as usize];
                if GetTokenInformation(
                    htok,
                    TokenIntegrityLevel,
                    buf.as_mut_ptr() as *mut _,
                    needed,
                    &mut needed,
                ) != 0
                {
                    let tml = &*(buf.as_ptr() as *const TOKEN_MANDATORY_LABEL);
                    let sid = tml.Label.Sid;
                    if !sid.is_null() {
                        let cnt_ptr = GetSidSubAuthorityCount(sid);
                        if !cnt_ptr.is_null() && *cnt_ptr > 0 {
                            let rid = *GetSidSubAuthority(sid, (*cnt_ptr as u32) - 1);
                            details.integrity_pt = match rid {
                                r if r < 0x1000 => "Não confiável",
                                r if r < 0x2000 => "Baixa",
                                r if r < 0x3000 => "Média",
                                r if r < 0x4000 => "Alta (Admin)",
                                r if r < 0x5000 => "Sistema",
                                _ => "Protegido",
                            };
                        }
                    }
                }
            }
            close_handle_safe(htok);
        }
        close_handle_safe(h);
    }
    details
}

fn query_active_net_pids() -> HashSet<u32> {
    let mut set = HashSet::new();
    unsafe {
        let mut size = 0u32;
        let _ = GetExtendedTcpTable(null_mut(), &mut size, 0, AF_INET as u32, TCP_TABLE_OWNER_PID_ALL, 0);
        if size >= 4 && size < 4 * 1024 * 1024 {
            let mut buf = vec![0u32; (size as usize + 1024 + 3) / 4];
            let mut bsz = (buf.len() * 4) as u32;
            if GetExtendedTcpTable(buf.as_mut_ptr() as *mut _, &mut bsz, 0, AF_INET as u32, TCP_TABLE_OWNER_PID_ALL, 0) == 0 {
                let tbl = &*(buf.as_ptr() as *const MIB_TCPTABLE_OWNER_PID);
                let max_n = (buf.len() * 4).saturating_sub(4) / std::mem::size_of::<MIB_TCPROW_OWNER_PID>();
                let count = (tbl.dwNumEntries as usize).min(max_n);
                let rows = std::slice::from_raw_parts(tbl.table.as_ptr() as *const MIB_TCPROW_OWNER_PID, count);
                for r in rows {
                    if r.dwState == 5 && r.dwOwningPid > 0 {
                        set.insert(r.dwOwningPid);
                    }
                }
            }
        }
        let mut size6 = 0u32;
        let _ = GetExtendedTcpTable(null_mut(), &mut size6, 0, AF_INET6 as u32, TCP_TABLE_OWNER_PID_ALL, 0);
        if size6 >= 4 && size6 < 4 * 1024 * 1024 {
            let mut buf = vec![0u32; (size6 as usize + 1024 + 3) / 4];
            let mut bsz = (buf.len() * 4) as u32;
            if GetExtendedTcpTable(buf.as_mut_ptr() as *mut _, &mut bsz, 0, AF_INET6 as u32, TCP_TABLE_OWNER_PID_ALL, 0) == 0 {
                let tbl = &*(buf.as_ptr() as *const MIB_TCP6TABLE_OWNER_PID);
                let max_n = (buf.len() * 4).saturating_sub(4) / std::mem::size_of::<MIB_TCP6ROW_OWNER_PID>();
                let count = (tbl.dwNumEntries as usize).min(max_n);
                let rows = std::slice::from_raw_parts(tbl.table.as_ptr() as *const MIB_TCP6ROW_OWNER_PID, count);
                for r in rows {
                    if r.dwState == 5 && r.dwOwningPid > 0 {
                        set.insert(r.dwOwningPid);
                    }
                }
            }
        }
        let mut usize4 = 0u32;
        let _ = GetExtendedUdpTable(null_mut(), &mut usize4, 0, AF_INET as u32, UDP_TABLE_OWNER_PID, 0);
        if usize4 >= 4 && usize4 < 4 * 1024 * 1024 {
            let mut buf = vec![0u32; (usize4 as usize + 1024 + 3) / 4];
            let mut bsz = (buf.len() * 4) as u32;
            if GetExtendedUdpTable(buf.as_mut_ptr() as *mut _, &mut bsz, 0, AF_INET as u32, UDP_TABLE_OWNER_PID, 0) == 0 {
                let tbl = &*(buf.as_ptr() as *const MIB_UDPTABLE_OWNER_PID);
                let max_n = (buf.len() * 4).saturating_sub(4) / std::mem::size_of::<MIB_UDPROW_OWNER_PID>();
                let count = (tbl.dwNumEntries as usize).min(max_n);
                let rows = std::slice::from_raw_parts(tbl.table.as_ptr() as *const MIB_UDPROW_OWNER_PID, count);
                for r in rows {
                    if r.dwOwningPid > 0 {
                        set.insert(r.dwOwningPid);
                    }
                }
            }
        }
        let mut usize6 = 0u32;
        let _ = GetExtendedUdpTable(null_mut(), &mut usize6, 0, AF_INET6 as u32, UDP_TABLE_OWNER_PID, 0);
        if usize6 >= 4 && usize6 < 4 * 1024 * 1024 {
            let mut buf = vec![0u32; (usize6 as usize + 1024 + 3) / 4];
            let mut bsz = (buf.len() * 4) as u32;
            if GetExtendedUdpTable(buf.as_mut_ptr() as *mut _, &mut bsz, 0, AF_INET6 as u32, UDP_TABLE_OWNER_PID, 0) == 0 {
                let tbl = &*(buf.as_ptr() as *const MIB_UDP6TABLE_OWNER_PID);
                let max_n = (buf.len() * 4).saturating_sub(4) / std::mem::size_of::<MIB_UDP6ROW_OWNER_PID>();
                let count = (tbl.dwNumEntries as usize).min(max_n);
                let rows = std::slice::from_raw_parts(tbl.table.as_ptr() as *const MIB_UDP6ROW_OWNER_PID, count);
                for r in rows {
                    if r.dwOwningPid > 0 {
                        set.insert(r.dwOwningPid);
                    }
                }
            }
        }
    }
    set
}

// ============================================================================
// Grouping, Pinning, Notes, Filtering, and Sorting
// ============================================================================

pub fn matches_search(p: &ProcessEntry, query_lower: &str, note: Option<&str>) -> bool {
    if query_lower.is_empty() {
        return true;
    }
    if p.display_name.to_ascii_lowercase().contains(query_lower)
        || p.exe_name.to_ascii_lowercase().contains(query_lower)
        || p.gpu_engine.to_ascii_lowercase().contains(query_lower)
        || p.user_name.to_ascii_lowercase().contains(query_lower)
    {
        return true;
    }
    if let Some(n) = note {
        if n.to_ascii_lowercase().contains(query_lower) {
            return true;
        }
    }
    p.pid.to_string().contains(query_lower)
}

pub fn build_process_groups(
    processes: &[ProcessEntry],
    search_query: &str,
    grouped: bool,
    sort_col: SortColumn,
    sort_desc: bool,
    pinned_exes: &[String],
    notes: &HashMap<String, String>,
) -> Vec<ProcessGroup> {
    let q = search_query.trim().to_ascii_lowercase();
    let mut groups: Vec<ProcessGroup> = Vec::new();

    if grouped {
        let mut by_key: HashMap<String, usize> = HashMap::new();
        for (idx, p) in processes.iter().enumerate() {
            let exe_low = p.exe_name.to_ascii_lowercase();
            let note_opt = notes.get(&exe_low).map(|s| s.as_str());
            if !matches_search(p, &q, note_opt) {
                continue;
            }
            let key = format!("{}|{}", exe_low, p.display_name.to_ascii_lowercase());
            if let Some(&gidx) = by_key.get(&key) {
                let g = &mut groups[gidx];
                g.cpu_pct = (g.cpu_pct + p.cpu_pct).min(100.0);
                g.mem_private_ws = g.mem_private_ws.saturating_add(p.mem_private_ws);
                g.disk_bps += p.disk_bps;
                g.net_bps += p.net_bps;
                if p.gpu_pct > 0.0 {
                    if p.gpu_pct >= g.gpu_pct && !p.gpu_engine.is_empty() {
                        g.gpu_engine = p.gpu_engine.clone();
                    }
                    g.gpu_pct = (g.gpu_pct + p.gpu_pct).min(100.0);
                }
                if p.efficiency_mode {
                    g.efficiency_mode = true;
                }
                if p.suspended {
                    g.suspended = true;
                }
                if (g.icon_key.is_empty() || g.icon_key == IconCache::DEFAULT_SYSTEM_KEY)
                    && !p.icon_key.is_empty()
                    && p.icon_key != IconCache::DEFAULT_SYSTEM_KEY
                {
                    g.icon_key = p.icon_key.clone();
                }
                g.children.push(idx);
            } else {
                let gidx = groups.len();
                by_key.insert(key.clone(), gidx);
                let pinned = pinned_exes.iter().any(|x| x == &exe_low);
                groups.push(ProcessGroup {
                    group_key: key,
                    display_name: p.display_name.clone(),
                    icon_key: p.icon_key.clone(),
                    efficiency_mode: p.efficiency_mode,
                    suspended: p.suspended,
                    pinned,
                    note: note_opt.unwrap_or("").to_string(),
                    cpu_pct: p.cpu_pct,
                    mem_private_ws: p.mem_private_ws,
                    disk_bps: p.disk_bps,
                    net_bps: p.net_bps,
                    gpu_pct: p.gpu_pct,
                    gpu_engine: p.gpu_engine.clone(),
                    children: vec![idx],
                });
            }
        }
    } else {
        for (idx, p) in processes.iter().enumerate() {
            let exe_low = p.exe_name.to_ascii_lowercase();
            let note_opt = notes.get(&exe_low).map(|s| s.as_str());
            if !matches_search(p, &q, note_opt) {
                continue;
            }
            let pinned = pinned_exes.iter().any(|x| x == &exe_low);
            groups.push(ProcessGroup {
                group_key: format!("pid:{}", p.pid),
                display_name: p.display_name.clone(),
                icon_key: p.icon_key.clone(),
                efficiency_mode: p.efficiency_mode,
                suspended: p.suspended,
                pinned,
                note: note_opt.unwrap_or("").to_string(),
                cpu_pct: p.cpu_pct,
                mem_private_ws: p.mem_private_ws,
                disk_bps: p.disk_bps,
                net_bps: p.net_bps,
                gpu_pct: p.gpu_pct,
                gpu_engine: p.gpu_engine.clone(),
                children: vec![idx],
            });
        }
    }

    groups.sort_by(|a, b| {
        // Pinned processes ALWAYS float cleanly to the top!
        b.pinned
            .cmp(&a.pinned)
            .then_with(|| {
                let ord = match sort_col {
                    SortColumn::Name => a
                        .display_name
                        .to_ascii_lowercase()
                        .cmp(&b.display_name.to_ascii_lowercase()),
                    SortColumn::Status => {
                        let rank = |g: &ProcessGroup| -> u8 {
                            if g.suspended {
                                2
                            } else if g.efficiency_mode {
                                1
                            } else {
                                0
                            }
                        };
                        rank(a).cmp(&rank(b))
                    }
                    SortColumn::Cpu => a.cpu_pct.total_cmp(&b.cpu_pct),
                    SortColumn::Memory => a.mem_private_ws.cmp(&b.mem_private_ws),
                    SortColumn::Disk => a.disk_bps.total_cmp(&b.disk_bps),
                    SortColumn::Network => a.net_bps.total_cmp(&b.net_bps),
                    SortColumn::Gpu => a.gpu_pct.total_cmp(&b.gpu_pct),
                    SortColumn::GpuEngine => a.gpu_engine.cmp(&b.gpu_engine),
                    SortColumn::Pid => {
                        let pa = processes[a.children[0]].pid;
                        let pb = processes[b.children[0]].pid;
                        pa.cmp(&pb)
                    }
                };
                if sort_desc { ord.reverse() } else { ord }
            })
            .then_with(|| a.mem_private_ws.cmp(&b.mem_private_ws).reverse())
            .then_with(|| a.display_name.cmp(&b.display_name))
    });

    for g in &mut groups {
        if g.children.len() > 1 {
            g.children.sort_by(|&ia, &ib| {
                processes[ib]
                    .mem_private_ws
                    .cmp(&processes[ia].mem_private_ws)
                    .then_with(|| processes[ia].pid.cmp(&processes[ib].pid))
            });
        }
    }
    groups
}

// ============================================================================
// Lightweight Automatic Process Rules Engine (~0 KB RAM!)
// ============================================================================

#[derive(Default)]
pub struct RuleEngine {
    seen: HashSet<(u32, i64)>,
    pub applied_counts: HashMap<String, u32>,
    recheck_all: bool,
}

impl RuleEngine {
    pub fn mark_rules_changed(&mut self) {
        self.recheck_all = true;
    }

    /// Evaluates enabled rules lightly on newly-started (or rechecked) process instances.
    #[allow(dead_code)]
    pub fn evaluate(&mut self, rules: &[ProcessRule], procs: &[ProcessEntry]) -> usize {
        let mut ignored = Vec::new();
        self.evaluate_tracking(rules, procs, &mut ignored)
    }

    /// Evaluates enabled rules and records every PID mutated so UI status caches refresh immediately!
    pub fn evaluate_tracking(
        &mut self,
        rules: &[ProcessRule],
        procs: &[ProcessEntry],
        mutated_pids: &mut Vec<u32>,
    ) -> usize {
        let active: HashMap<&str, &ProcessRule> = rules
            .iter()
            .filter(|r| {
                r.enabled
                    && !r.exe_name.is_empty()
                    && (r.efficiency_mode.is_some() || r.priority.is_some() || r.gpu_pref.is_some())
            })
            .map(|r| (r.exe_name.as_str(), r))
            .collect();

        if active.is_empty() {
            if !self.seen.is_empty() {
                self.seen.clear();
                self.seen.shrink_to_fit();
            }
            self.recheck_all = false;
            return 0;
        }

        let mut next_seen = HashSet::with_capacity(procs.len());
        let mut applied_now = 0usize;
        let self_pid = std::process::id();

        for p in procs {
            let key = (p.pid, p.create_time);
            if p.pid <= 4 || p.pid == self_pid {
                next_seen.insert(key);
                continue;
            }
            if !self.recheck_all && self.seen.contains(&key) {
                next_seen.insert(key);
                continue;
            }
            let exe_low = p.exe_name.to_ascii_lowercase();
            let Some(&rule) = active.get(exe_low.as_str()) else {
                next_seen.insert(key);
                continue;
            };
            // If rule requires exe_path (GPU pref) and lazy meta_cache hasn't populated it yet,
            // defer marking this PID as seen so we apply the GPU preference on the very next tick!
            let waiting_for_path = rule.gpu_pref.is_some() && p.exe_path.is_empty();
            if !waiting_for_path {
                next_seen.insert(key);
            }
            let mut ok_any = false;
            if let Some(eco) = rule.efficiency_mode {
                if p.efficiency_mode != eco && set_efficiency_mode_pids(&[p.pid], eco).is_ok() {
                    ok_any = true;
                }
            }
            if let Some(prio) = rule.priority {
                if let Some(lvl) = PriorityLevel::from_win32(prio) {
                    if p.priority_class != prio && set_priority_pids(&[p.pid], lvl).is_ok() {
                        ok_any = true;
                    }
                }
            }
            if let Some(gp) = rule.gpu_pref {
                if !p.exe_path.is_empty() {
                    let mode = match gp {
                        2 => GpuPreferenceMode::HighPerformance,
                        1 => GpuPreferenceMode::PowerSaving,
                        _ => GpuPreferenceMode::SystemDefault,
                    };
                    if get_exe_gpu_preference(&p.exe_path) != mode
                        && set_exe_gpu_preference(&p.exe_path, mode).is_ok()
                    {
                        ok_any = true;
                    }
                }
            }
            if ok_any {
                *self.applied_counts.entry(exe_low).or_insert(0) += 1;
                mutated_pids.push(p.pid);
                applied_now += 1;
            }
        }

        self.seen = next_seen;
        self.recheck_all = false;
        applied_now
    }
}

// ============================================================================
// Process Management Actions (Terminate, EcoQoS, Suspend/Resume, Affinity, Priority, GPU)
// ============================================================================

pub fn terminate_pids(pids: &[u32]) -> Result<usize, String> {
    let mut killed = 0usize;
    let self_pid = std::process::id();
    for &pid in pids {
        if pid <= 4 || pid == self_pid {
            continue;
        }
        unsafe {
            let h = OpenProcess(PROCESS_TERMINATE, 0, pid);
            if !h.is_null() {
                if TerminateProcess(h, 1) != 0 {
                    killed += 1;
                }
                close_handle_safe(h);
            }
        }
    }
    if killed > 0 {
        Ok(killed)
    } else {
        Err("Acesso negado ao finalizar este processo (pode exigir privilégios de administrador).".to_string())
    }
}

pub fn terminate_process_tree(root_pid: u32, all: &[ProcessEntry]) -> Result<usize, String> {
    let mut to_kill = vec![root_pid];
    let mut idx = 0;
    while idx < to_kill.len() {
        let cur = to_kill[idx];
        for p in all {
            if p.parent_pid == cur && !to_kill.contains(&p.pid) {
                to_kill.push(p.pid);
            }
        }
        idx += 1;
    }
    to_kill.reverse();
    terminate_pids(&to_kill)
}

/// Suspends or resumes processes via `ntdll.dll::NtSuspendProcess` / `NtResumeProcess`.
/// Refuses to suspend System, self, DWM, or Windows critical processes for safety!
pub fn suspend_resume_pids(pids: &[u32], suspend: bool) -> Result<usize, String> {
    let mut changed = 0usize;
    let self_pid = std::process::id();
    let mut refused_critical = false;

    for &pid in pids {
        if pid <= 4 || pid == self_pid {
            refused_critical = true;
            continue;
        }
        unsafe {
            let h = OpenProcess(
                PROCESS_SUSPEND_RESUME | PROCESS_QUERY_LIMITED_INFORMATION,
                0,
                pid,
            );
            if h.is_null() {
                continue;
            }
            if suspend {
                // Safety guard: never suspend critical OS processes or DWM!
                let mut crit: i32 = 0;
                if IsProcessCritical(h, &mut crit) != 0 && crit != 0 {
                    refused_critical = true;
                    close_handle_safe(h);
                    continue;
                }
                let mut buf = [0u16; MAX_PATH as usize * 2];
                let mut len = buf.len() as u32;
                if QueryFullProcessImageNameW(h, 0, buf.as_mut_ptr(), &mut len) != 0 && len > 0 {
                    let path = String::from_utf16_lossy(&buf[..len as usize]);
                    let fname = path.rsplit('\\').next().unwrap_or("");
                    if fname.eq_ignore_ascii_case("dwm.exe")
                        || fname.eq_ignore_ascii_case("csrss.exe")
                        || fname.eq_ignore_ascii_case("wininit.exe")
                    {
                        refused_critical = true;
                        close_handle_safe(h);
                        continue;
                    }
                }
            }
            let status = if suspend {
                NtSuspendProcess(h)
            } else {
                NtResumeProcess(h)
            };
            close_handle_safe(h);
            if status >= 0 {
                changed += 1;
            }
        }
    }

    if changed > 0 {
        Ok(changed)
    } else if refused_critical {
        Err("Processo crítico do Windows não pode ser suspenso por segurança.".to_string())
    } else {
        Err(if suspend {
            "Acesso negado ao suspender este processo.".to_string()
        } else {
            "Acesso negado ao retomar este processo.".to_string()
        })
    }
}

/// Queries `(process_affinity_mask, system_affinity_mask)` for a PID.
pub fn get_process_affinity(pid: u32) -> Result<(usize, usize), String> {
    if pid <= 4 {
        return Err("Afinidade do processo do sistema não pode ser alterada.".into());
    }
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return Err("Acesso negado ao consultar afinidade deste processo.".into());
        }
        let mut proc_mask: usize = 0;
        let mut sys_mask: usize = 0;
        let ok = GetProcessAffinityMask(h, &mut proc_mask, &mut sys_mask);
        close_handle_safe(h);
        if ok != 0 {
            Ok((proc_mask, sys_mask))
        } else {
            Err("Não foi possível ler a afinidade de CPU deste processo.".into())
        }
    }
}

/// Applies a new CPU affinity mask to one or more PIDs via `SetProcessAffinityMask`.
pub fn set_process_affinity_pids(pids: &[u32], mask: usize) -> Result<usize, String> {
    if mask == 0 {
        return Err("Selecione pelo menos um processador.".into());
    }
    let mut changed = 0usize;
    for &pid in pids {
        if pid <= 4 {
            continue;
        }
        unsafe {
            let h = OpenProcess(PROCESS_SET_INFORMATION, 0, pid);
            if !h.is_null() {
                if SetProcessAffinityMask(h, mask) != 0 {
                    changed += 1;
                }
                close_handle_safe(h);
            }
        }
    }
    if changed > 0 {
        Ok(changed)
    } else {
        Err("Acesso negado ao alterar a afinidade de CPU.".into())
    }
}

/// Real Windows 11 Efficiency Mode (EcoQoS `ProcessPowerThrottling` + `IDLE_PRIORITY_CLASS`).
pub fn set_efficiency_mode_pids(pids: &[u32], enable: bool) -> Result<usize, String> {
    let mut changed = 0usize;
    let self_pid = std::process::id();
    for &pid in pids {
        if pid <= 4 || pid == self_pid {
            continue;
        }
        unsafe {
            let h = OpenProcess(PROCESS_SET_INFORMATION | PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if !h.is_null() {
                let mask = if enable {
                    PROCESS_POWER_THROTTLING_EXECUTION_SPEED
                } else {
                    0
                };
                let state = PROCESS_POWER_THROTTLING_STATE {
                    Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
                    ControlMask: mask,
                    StateMask: mask,
                };
                let ok1 = SetProcessInformation(
                    h,
                    ProcessPowerThrottling,
                    &state as *const _ as *const c_void,
                    std::mem::size_of::<PROCESS_POWER_THROTTLING_STATE>() as u32,
                );
                let ok2 = if enable {
                    SetPriorityClass(h, IDLE_PRIORITY_CLASS)
                } else if GetPriorityClass(h) == IDLE_PRIORITY_CLASS {
                    SetPriorityClass(h, NORMAL_PRIORITY_CLASS)
                } else {
                    1
                };
                if ok1 != 0 || ok2 != 0 {
                    changed += 1;
                }
                close_handle_safe(h);
            }
        }
    }
    if changed > 0 {
        Ok(changed)
    } else {
        Err("Não foi possível alterar o Modo de eficiência deste processo.".to_string())
    }
}

#[allow(dead_code)]
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum PriorityLevel {
    Realtime,
    High,
    AboveNormal,
    Normal,
    BelowNormal,
    Low,
}

impl PriorityLevel {
    pub fn to_win32(self) -> u32 {
        match self {
            PriorityLevel::Realtime => REALTIME_PRIORITY_CLASS,
            PriorityLevel::High => HIGH_PRIORITY_CLASS,
            PriorityLevel::AboveNormal => ABOVE_NORMAL_PRIORITY_CLASS,
            PriorityLevel::Normal => NORMAL_PRIORITY_CLASS,
            PriorityLevel::BelowNormal => BELOW_NORMAL_PRIORITY_CLASS,
            PriorityLevel::Low => IDLE_PRIORITY_CLASS,
        }
    }

    pub fn from_win32(class: u32) -> Option<Self> {
        match class {
            REALTIME_PRIORITY_CLASS => Some(PriorityLevel::Realtime),
            HIGH_PRIORITY_CLASS => Some(PriorityLevel::High),
            ABOVE_NORMAL_PRIORITY_CLASS => Some(PriorityLevel::AboveNormal),
            NORMAL_PRIORITY_CLASS => Some(PriorityLevel::Normal),
            BELOW_NORMAL_PRIORITY_CLASS => Some(PriorityLevel::BelowNormal),
            IDLE_PRIORITY_CLASS => Some(PriorityLevel::Low),
            _ => None,
        }
    }

    pub fn label_pt(class: u32) -> &'static str {
        match class {
            REALTIME_PRIORITY_CLASS => "Tempo real",
            HIGH_PRIORITY_CLASS => "Alta",
            ABOVE_NORMAL_PRIORITY_CLASS => "Acima do normal",
            NORMAL_PRIORITY_CLASS => "Normal",
            BELOW_NORMAL_PRIORITY_CLASS => "Abaixo do normal",
            IDLE_PRIORITY_CLASS => "Baixa",
            _ => "Normal",
        }
    }
}

pub fn set_priority_pids(pids: &[u32], level: PriorityLevel) -> Result<usize, String> {
    let mut changed = 0usize;
    for &pid in pids {
        if pid <= 4 {
            continue;
        }
        unsafe {
            let h = OpenProcess(PROCESS_SET_INFORMATION, 0, pid);
            if !h.is_null() {
                if SetPriorityClass(h, level.to_win32()) != 0 {
                    changed += 1;
                }
                close_handle_safe(h);
            }
        }
    }
    if changed > 0 {
        Ok(changed)
    } else {
        Err("Acesso negado ao alterar a prioridade.".to_string())
    }
}

pub fn open_file_location(hwnd: HWND, exe_path: &str) {
    if exe_path.is_empty() {
        return;
    }
    let verb = to_wide("open");
    let prog = to_wide("explorer.exe");
    let args = to_wide(&format!("/select,\"{}\"", exe_path));
    unsafe {
        ShellExecuteW(hwnd, verb.as_ptr(), prog.as_ptr(), args.as_ptr(), null(), SW_SHOWNORMAL);
    }
}

pub fn show_file_properties(hwnd: HWND, exe_path: &str) {
    if exe_path.is_empty() {
        return;
    }
    let verb = to_wide("properties");
    let file = to_wide(exe_path);
    unsafe {
        let mut sei: SHELLEXECUTEINFOW = std::mem::zeroed();
        sei.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
        sei.fMask = SEE_MASK_INVOKEIDLIST;
        sei.hwnd = hwnd;
        sei.lpVerb = verb.as_ptr();
        sei.lpFile = file.as_ptr();
        sei.nShow = SW_SHOWNORMAL as i32;
        ShellExecuteExW(&mut sei);
    }
}

/// Per-executable Windows DirectX GPU preference (`HKCU\Software\Microsoft\DirectX\UserGpuPreferences`).
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub enum GpuPreferenceMode {
    #[default]
    SystemDefault,
    PowerSaving,     // GpuPreference=1; -> GPU 0 (Intel integrated)
    HighPerformance, // GpuPreference=2; -> GPU 1 (NVIDIA GTX 1660 Ti)
}

impl GpuPreferenceMode {
    pub fn label_pt(self) -> &'static str {
        match self {
            GpuPreferenceMode::SystemDefault => "Padrão do Windows",
            GpuPreferenceMode::PowerSaving => "GPU 0 (Economia)",
            GpuPreferenceMode::HighPerformance => "GPU 1 (Alto desempenho)",
        }
    }
}

const GPU_PREFS_SUBKEY: &str = "Software\\Microsoft\\DirectX\\UserGpuPreferences";

pub fn parse_gpu_pref_value(raw: &str) -> GpuPreferenceMode {
    if raw.contains("GpuPreference=2") {
        GpuPreferenceMode::HighPerformance
    } else if raw.contains("GpuPreference=1") {
        GpuPreferenceMode::PowerSaving
    } else {
        GpuPreferenceMode::SystemDefault
    }
}

pub fn update_gpu_pref_string(existing: Option<&str>, mode: GpuPreferenceMode) -> Option<String> {
    let mut tokens: Vec<String> = existing
        .unwrap_or("")
        .split(';')
        .map(str::trim)
        .filter(|t| !t.is_empty() && !t.to_ascii_lowercase().starts_with("gpupreference="))
        .map(String::from)
        .collect();
    match mode {
        GpuPreferenceMode::HighPerformance => tokens.push("GpuPreference=2".to_string()),
        GpuPreferenceMode::PowerSaving => tokens.push("GpuPreference=1".to_string()),
        GpuPreferenceMode::SystemDefault => {}
    }
    if tokens.is_empty() {
        None
    } else {
        Some(format!("{};", tokens.join(";")))
    }
}

fn read_exe_gpu_pref_raw(exe_path: &str) -> Option<String> {
    if exe_path.is_empty() {
        return None;
    }
    unsafe {
        let sub = to_wide(GPU_PREFS_SUBKEY);
        let val = to_wide(exe_path);
        let mut hkey: HKEY = null_mut();
        if RegOpenKeyExW(HKEY_CURRENT_USER, sub.as_ptr(), 0, KEY_READ, &mut hkey) != 0 {
            return None;
        }
        let mut buf = [0u16; 256];
        let mut len = (buf.len() * 2) as u32;
        let mut rtype = 0u32;
        let res = if RegQueryValueExW(
            hkey,
            val.as_ptr(),
            null_mut(),
            &mut rtype,
            buf.as_mut_ptr() as *mut u8,
            &mut len,
        ) == 0
            && rtype == REG_SZ
        {
            Some(from_wide_slice(&buf))
        } else {
            None
        };
        RegCloseKey(hkey);
        res
    }
}

pub fn get_exe_gpu_preference(exe_path: &str) -> GpuPreferenceMode {
    read_exe_gpu_pref_raw(exe_path)
        .as_deref()
        .map(parse_gpu_pref_value)
        .unwrap_or(GpuPreferenceMode::SystemDefault)
}

pub fn set_exe_gpu_preference(exe_path: &str, mode: GpuPreferenceMode) -> Result<(), String> {
    if exe_path.is_empty() {
        return Err("Caminho do executável indisponível para este processo.".into());
    }
    let existing = read_exe_gpu_pref_raw(exe_path);
    let updated = update_gpu_pref_string(existing.as_deref(), mode);
    unsafe {
        let sub = to_wide(GPU_PREFS_SUBKEY);
        let val = to_wide(exe_path);
        let mut hkey: HKEY = null_mut();
        let rc = RegCreateKeyExW(
            HKEY_CURRENT_USER,
            sub.as_ptr(),
            0,
            null_mut(),
            0,
            KEY_SET_VALUE,
            null_mut(),
            &mut hkey,
            null_mut(),
        );
        if rc != 0 || hkey.is_null() {
            return Err(format!("Falha ao abrir UserGpuPreferences (código {}).", rc));
        }
        let rc2 = match updated {
            None => {
                let d = RegDeleteValueW(hkey, val.as_ptr());
                if d == 2 { 0 } else { d }
            }
            Some(s) => {
                let data = to_wide(&s);
                RegSetValueExW(
                    hkey,
                    val.as_ptr(),
                    0,
                    REG_SZ,
                    data.as_ptr() as *const u8,
                    (data.len() * 2) as u32,
                )
            }
        };
        RegCloseKey(hkey);
        if rc2 == 0 {
            Ok(())
        } else {
            Err(format!("Falha ao gravar preferência de GPU (código {}).", rc2))
        }
    }
}

pub fn move_process_to_gpu_and_restart(
    hwnd: HWND,
    pids: &[u32],
    exe_path: &str,
    mode: GpuPreferenceMode,
) -> Result<(), String> {
    set_exe_gpu_preference(exe_path, mode)?;
    let self_pid = std::process::id();
    let target_pids: Vec<u32> = pids
        .iter()
        .copied()
        .filter(|&pid| pid > 4 && pid != self_pid)
        .collect();
    if target_pids.is_empty() {
        return Err(
            "Preferência salva no Windows, mas este processo do sistema não pode ser reiniciado automaticamente."
                .into(),
        );
    }

    let mut handles: Vec<HANDLE> = Vec::with_capacity(target_pids.len());
    let mut killed = 0usize;
    unsafe {
        for &pid in &target_pids {
            let h = OpenProcess(PROCESS_TERMINATE | PROCESS_SYNCHRONIZE, 0, pid);
            if !h.is_null() {
                if TerminateProcess(h, 0) != 0 {
                    killed += 1;
                    handles.push(h);
                } else {
                    close_handle_safe(h);
                }
            }
        }
        for h in handles {
            let _ = WaitForSingleObject(h, 1500);
            close_handle_safe(h);
        }
    }
    if killed == 0 {
        return Err(
            "Preferência de GPU salva no Windows! Feche e reabra o app manualmente (sem permissão para encerrá-lo)."
                .into(),
        );
    }

    let verb = to_wide("open");
    let file = to_wide(exe_path);
    let work_dir = std::path::Path::new(exe_path)
        .parent()
        .map(|p| to_wide(&p.to_string_lossy()));
    let rc = unsafe {
        ShellExecuteW(
            hwnd,
            verb.as_ptr(),
            file.as_ptr(),
            null(),
            work_dir.as_ref().map_or(null(), |w| w.as_ptr()),
            SW_SHOWNORMAL,
        ) as isize
    };
    if rc > 32 {
        Ok(())
    } else {
        Err(format!(
            "Preferência salva no Windows, mas não foi possível reiniciar automaticamente (código {}).",
            rc
        ))
    }
}

#[allow(dead_code)]
fn _keep_luid_import(_: LUID) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_system_process_and_thread_exact_x64_sizes() {
        assert_eq!(std::mem::size_of::<SystemProcessInfoFull>(), 256);
        assert_eq!(std::mem::size_of::<SystemThreadInfo>(), 80);
        assert_eq!(std::mem::size_of::<ProcessExtendedBasicInfo>(), 64);
    }

    #[test]
    fn test_grouping_pinning_filtering_and_sorting() {
        let procs = vec![
            ProcessEntry {
                pid: 100,
                exe_name: "Discord.exe".into(),
                display_name: "Discord".into(),
                cpu_pct: 1.0,
                mem_private_ws: 200 * 1024 * 1024,
                ..Default::default()
            },
            ProcessEntry {
                pid: 101,
                exe_name: "Discord.exe".into(),
                display_name: "Discord".into(),
                cpu_pct: 0.9,
                mem_private_ws: 202 * 1024 * 1024,
                ..Default::default()
            },
            ProcessEntry {
                pid: 200,
                exe_name: "Antigravity.exe".into(),
                display_name: "Antigravity".into(),
                cpu_pct: 1.9,
                mem_private_ws: 1289 * 1024 * 1024,
                efficiency_mode: true,
                ..Default::default()
            },
        ];

        let mut notes = HashMap::new();
        notes.insert("discord.exe".to_string(), "Voz e chat".to_string());
        let pins = vec!["discord.exe".to_string()];

        // Pinned Discord floats above higher-memory Antigravity!
        let g = build_process_groups(&procs, "", true, SortColumn::Memory, true, &pins, &notes);
        assert_eq!(g.len(), 2);
        assert_eq!(g[0].display_name, "Discord");
        assert!(g[0].pinned);
        assert_eq!(g[0].note, "Voz e chat");
        assert_eq!(g[1].display_name, "Antigravity");

        // Search matches custom note!
        let by_note = build_process_groups(&procs, "chat", true, SortColumn::Memory, true, &[], &notes);
        assert_eq!(by_note.len(), 1);
        assert_eq!(by_note[0].display_name, "Discord");

        let filtered = build_process_groups(&procs, "101", true, SortColumn::Memory, true, &[], &notes);
        assert_eq!(filtered.len(), 1);
        assert_eq!(filtered[0].display_name, "Discord");
        assert_eq!(filtered[0].children.len(), 1);
    }

    #[test]
    fn test_self_command_line_and_affinity_and_suspend_live() {
        let my_pid = std::process::id();
        let cmd = query_process_command_line(my_pid);
        assert!(cmd.is_some(), "should read own process command line");
        let (pm, sm) = get_process_affinity(my_pid).expect("self affinity");
        assert!(pm != 0 && sm != 0 && (pm & sm) == pm);

        // Spawn a short-lived dummy child to verify real NtSuspendProcess + NtResumeProcess + SetProcessAffinityMask!
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let mut child = std::process::Command::new("ping")
            .args(["-n", "20", "127.0.0.1"])
            .creation_flags(CREATE_NO_WINDOW)
            .stdout(std::process::Stdio::null())
            .spawn()
            .expect("spawn ping");
        let cpid = child.id();

        assert!(suspend_resume_pids(&[cpid], true).is_ok());
        assert!(suspend_resume_pids(&[cpid], false).is_ok());
        assert!(set_process_affinity_pids(&[cpid], 1).is_ok());
        let (cpm, _) = get_process_affinity(cpid).expect("child affinity");
        assert_eq!(cpm, 1);

        // Safety guard: refuse suspending self or PID 4
        assert!(suspend_resume_pids(&[my_pid], true).is_err());
        assert!(suspend_resume_pids(&[4], true).is_err());

        let _ = child.kill();
        let _ = child.wait();
    }

    #[test]
    fn test_gpu_preference_parser() {
        assert_eq!(parse_gpu_pref_value("GpuPreference=2;"), GpuPreferenceMode::HighPerformance);
        assert_eq!(parse_gpu_pref_value("GpuPreference=1;"), GpuPreferenceMode::PowerSaving);
        assert_eq!(parse_gpu_pref_value("GpuPreference=0;"), GpuPreferenceMode::SystemDefault);
        assert_eq!(parse_gpu_pref_value(""), GpuPreferenceMode::SystemDefault);

        assert_eq!(
            update_gpu_pref_string(Some("SwapEffectUpgradeEnable=1;GpuPreference=1;"), GpuPreferenceMode::HighPerformance),
            Some("SwapEffectUpgradeEnable=1;GpuPreference=2;".to_string())
        );
        assert_eq!(
            update_gpu_pref_string(Some("SwapEffectUpgradeEnable=1;GpuPreference=2;"), GpuPreferenceMode::SystemDefault),
            Some("SwapEffectUpgradeEnable=1;".to_string())
        );
        assert_eq!(
            update_gpu_pref_string(Some("GpuPreference=2;"), GpuPreferenceMode::SystemDefault),
            None
        );
        assert_eq!(
            update_gpu_pref_string(None, GpuPreferenceMode::HighPerformance),
            Some("GpuPreference=2;".to_string())
        );
    }

    #[test]
    fn test_rule_engine_applies_once_and_evicts() {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let mut child = std::process::Command::new("ping")
            .args(["-n", "20", "127.0.0.1"])
            .creation_flags(CREATE_NO_WINDOW)
            .stdout(std::process::Stdio::null())
            .spawn()
            .expect("spawn ping");
        let cpid = child.id();

        let rules = vec![ProcessRule {
            exe_name: "ping.exe".into(),
            enabled: true,
            priority: Some(BELOW_NORMAL_PRIORITY_CLASS),
            efficiency_mode: None,
            gpu_pref: None,
        }];
        let procs = vec![ProcessEntry {
            pid: cpid,
            create_time: 123456,
            exe_name: "PING.EXE".into(),
            priority_class: NORMAL_PRIORITY_CLASS,
            ..Default::default()
        }];
        let mut eng = RuleEngine::default();
        assert_eq!(eng.evaluate(&rules, &procs), 1);
        // Second pass on same (pid, create_time) should NOT reapply
        assert_eq!(eng.evaluate(&rules, &procs), 0);
        // Verify OS priority actually changed to BELOW_NORMAL!
        let (prio, _, _) = query_priority_eco_frozen(cpid);
        assert_eq!(prio, BELOW_NORMAL_PRIORITY_CLASS);

        // Verify live EcoQoS enable + disable round-trip on real child process
        assert!(set_efficiency_mode_pids(&[cpid], true).is_ok());
        let (p_eco, eco_on, _) = query_priority_eco_frozen(cpid);
        assert!(eco_on && p_eco == IDLE_PRIORITY_CLASS);
        assert!(set_efficiency_mode_pids(&[cpid], false).is_ok());
        let (p_norm, eco_off, _) = query_priority_eco_frozen(cpid);
        assert!(!eco_off && p_norm == NORMAL_PRIORITY_CLASS);

        // RuleEngine must NOT mark (pid, create_time) as seen when gpu_pref rule awaits exe_path!
        let gpu_rules = vec![ProcessRule {
            exe_name: "ping.exe".into(),
            enabled: true,
            priority: None,
            efficiency_mode: None,
            gpu_pref: Some(2),
        }];
        let mut eng2 = RuleEngine::default();
        assert_eq!(eng2.evaluate(&gpu_rules, &procs), 0);
        assert!(!eng2.seen.contains(&(cpid, 123456)));

        // Empty rules clears seen set cleanly
        assert_eq!(eng.evaluate(&[], &procs), 0);
        assert!(eng.seen.is_empty());

        let _ = child.kill();
        let _ = child.wait();
    }
}
