//! Unified telemetry orchestrator aggregating CPU, Memory (+ Composition Lists), Disks, Network,
//! GPUs, Live Connections, Processes (+ real icons & rules), App History, Users, Startup Apps,
//! and Services with instant (<150ms) startup and minimal RAM.

pub mod connections;
pub mod disk_net;
pub mod filelock;
pub mod gpu;
pub mod icons;
pub mod processes;
pub mod services;
pub mod startup;
pub mod sys_info;

use crate::config::ProcessRule;
use crate::telemetry::connections::{ConnectionEntry, ConnectionsCollector};
use crate::telemetry::disk_net::{DiskMetrics, NetAdapterMetrics, NetCollector, PdhCollector};
use crate::telemetry::gpu::{enumerate_dxgi_gpus, D3dKmtPerfPoller, GpuAdapterMetrics, PidGpuUsage};
use crate::telemetry::processes::{IconCache, ProcessCollector, ProcessEntry, RuleEngine};
use crate::telemetry::services::{enumerate_services, ServiceEntry};
use crate::telemetry::startup::{enumerate_startup_apps, StartupEntry};
use crate::telemetry::sys_info::{
    CpuMetrics, CpuStaticInfo, MemStaticInfo, MemoryMetrics, SysInfoCollector,
};
use crate::win_util::self_memory_bytes;
use std::collections::HashMap;
use std::sync::mpsc::{self, Receiver};
use std::time::Instant;

#[derive(Clone, Debug, Default)]
pub struct AppHistoryEntry {
    pub app_name: String,
    pub exe_name: String,
    pub icon_key: String,
    pub cpu_secs: f64,
    pub disk_bytes: u64,
    pub net_bytes: u64,
    pub peak_mem_bytes: u64,
    pub peak_gpu_pct: f32,
}

#[derive(Clone, Debug, Default)]
pub struct UserSessionSummary {
    pub user_name: String,
    pub user_sid: String,
    pub session_id: u32,
    pub process_count: usize,
    pub cpu_pct: f32,
    pub mem_bytes: u64,
    pub disk_bps: f64,
    pub net_bps: f64,
    pub gpu_pct: f32,
}

#[derive(Clone, Debug, Default)]
pub struct TelemetrySnapshot {
    pub tick_index: usize,
    pub pdh_ready: bool,
    pub cpu_static: CpuStaticInfo,
    pub mem_static: MemStaticInfo,
    pub cpu: CpuMetrics,
    pub mem: MemoryMetrics,
    pub disks: Vec<DiskMetrics>,
    pub nets: Vec<NetAdapterMetrics>,
    pub gpus: Vec<GpuAdapterMetrics>,
    pub processes: Vec<ProcessEntry>,
    pub connections: Vec<ConnectionEntry>,
    pub header_disk_pct: f32,
    pub header_net_pct: f32,
    pub header_gpu_pct: f32,
    pub total_net_bps: f64,
    pub app_history: Vec<AppHistoryEntry>,
    pub users: Vec<UserSessionSummary>,
    pub startup_apps: Vec<StartupEntry>,
    pub services: Vec<ServiceEntry>,
    pub self_private_bytes: u64,
    pub self_ws_bytes: u64,
}

#[derive(Copy, Clone, Debug, Default)]
pub struct SampleOptions {
    pub include_processes: bool,
    pub include_connections: bool,
    pub poll_gpu_sensors: bool,
    pub tray_lightweight: bool,
    pub fast_first_paint: bool,
}

struct BackgroundInitResult {
    pdh: PdhCollector,
    gpus: Vec<GpuAdapterMetrics>,
}

// SAFETY: PdhCollector contains only OS handles (isize) and plain Rust data; initialized on worker
// thread before being moved exclusively to the UI thread with no concurrent access.
unsafe impl Send for BackgroundInitResult {}

pub struct TelemetryEngine {
    sys: SysInfoCollector,
    pdh: Option<PdhCollector>,
    pdh_init_rx: Option<Receiver<BackgroundInitResult>>,
    net: NetCollector,
    procs: ProcessCollector,
    conns: ConnectionsCollector,
    rule_engine: RuleEngine,
    d3dkmt: Option<D3dKmtPerfPoller>,
    pid_gpu: HashMap<u32, PidGpuUsage>,
    history_map: HashMap<String, AppHistoryEntry>,
    last_sample: Instant,
    gpu_perf_tick: u32,
    pub snapshot: TelemetrySnapshot,
}

impl TelemetryEngine {
    /// Instant non-blocking constructor (< 15 ms!): moves slow PDH + DXGI initialization onto a
    /// background thread so the Win32 window appears immediately (< 150 ms)!
    pub fn new_fast() -> Self {
        let sys = SysInfoCollector::new();
        let net = NetCollector::new_deferred();
        let procs = ProcessCollector::new(sys.cpu_static.logical_processors);
        let d3dkmt = D3dKmtPerfPoller::try_new();

        // Spawn background initializer for PDH (~1.5s) and DXGI GPU adapter discovery
        let (tx, rx) = mpsc::channel::<BackgroundInitResult>();
        let _ = std::thread::Builder::new()
            .name("pdh-init".into())
            .spawn(move || {
                let gpus = enumerate_dxgi_gpus();
                let pdh = PdhCollector::new();
                let _ = tx.send(BackgroundInitResult { pdh, gpus });
            });

        let mut snap = TelemetrySnapshot {
            cpu_static: sys.cpu_static.clone(),
            mem_static: sys.mem_static.clone(),
            ..Default::default()
        };
        let (priv_b, ws_b) = self_memory_bytes();
        snap.self_private_bytes = priv_b;
        snap.self_ws_bytes = ws_b;

        Self {
            sys,
            pdh: None,
            pdh_init_rx: Some(rx),
            net,
            procs,
            conns: ConnectionsCollector::new(),
            rule_engine: RuleEngine::default(),
            d3dkmt,
            pid_gpu: HashMap::with_capacity(64),
            history_map: HashMap::with_capacity(128),
            last_sample: Instant::now(),
            gpu_perf_tick: 0,
            snapshot: snap,
        }
    }

    /// Synchronous constructor waiting for PDH + GPUs.
    #[allow(dead_code)]
    pub fn new() -> Self {
        let mut engine = Self::new_fast();
        engine.wait_for_pdh_ready();
        engine
    }

    /// Non-blocking check: attaches background-initialized PDH & DXGI GPUs as soon as ready!
    pub fn poll_pdh_ready(&mut self) -> bool {
        if self.pdh.is_some() {
            return true;
        }
        if let Some(ref rx) = self.pdh_init_rx {
            match rx.try_recv() {
                Ok(res) => {
                    self.pdh = Some(res.pdh);
                    self.snapshot.gpus = res.gpus;
                    self.snapshot.pdh_ready = true;
                    self.pdh_init_rx = None;
                    return true;
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.pdh_init_rx = None;
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        false
    }

    /// Blocking wait for background PDH + GPU init (used ONLY in `--self-test` and `--capture`).
    pub fn wait_for_pdh_ready(&mut self) {
        if self.pdh.is_some() {
            return;
        }
        if let Some(rx) = self.pdh_init_rx.take() {
            if let Ok(res) = rx.recv() {
                self.pdh = Some(res.pdh);
                self.snapshot.gpus = res.gpus;
                self.snapshot.pdh_ready = true;
            }
        }
    }

    pub fn icon_cache(&self) -> &IconCache {
        &self.procs.icon_cache
    }

    pub fn pending_meta_count(&self) -> usize {
        self.procs.pending_meta_count(&self.snapshot.processes)
    }

    pub fn mark_rules_changed(&mut self) {
        self.rule_engine.mark_rules_changed();
    }

    /// Forces immediate status refresh (priority / EcoQoS / frozen) on next sample for mutated PIDs.
    pub fn invalidate_pid_status(&mut self, pids: &[u32]) {
        self.procs.invalidate_pid_status(pids);
    }

    pub fn rule_applied_count(&self, exe_name: &str) -> u32 {
        self.rule_engine
            .applied_counts
            .get(&exe_name.to_ascii_lowercase())
            .copied()
            .unwrap_or(0)
    }

    pub fn refresh_startup(&mut self) {
        self.snapshot.startup_apps = enumerate_startup_apps();
    }

    pub fn refresh_services(&mut self) {
        self.snapshot.services = enumerate_services();
    }

    pub fn refresh_connections(&mut self) {
        self.conns
            .collect(&self.snapshot.processes, &mut self.snapshot.connections);
    }

    pub fn release_transient_caches(&mut self) {
        self.conns.release_scratch();
        self.snapshot.connections.clear();
        self.snapshot.connections.shrink_to_fit();
    }

    pub fn clear_app_history(&mut self) {
        self.history_map.clear();
        self.snapshot.app_history.clear();
    }

    /// Collects one fresh tick of telemetry according to `opts`.
    pub fn sample_with(&mut self, opts: SampleOptions, rules: &[ProcessRule]) {
        self.poll_pdh_ready();

        let now = Instant::now();
        let dt = now
            .duration_since(self.last_sample)
            .as_secs_f64()
            .clamp(0.1, 10.0);
        self.last_sample = now;
        self.snapshot.tick_index = self.snapshot.tick_index.wrapping_add(1);

        // Ultra-low-RAM tray-minimized path: ONLY cheap CPU + Memory for tray tooltip (+ lightweight rules if configured)!
        if opts.tray_lightweight {
            self.sys
                .sample(&mut self.snapshot.cpu, &mut self.snapshot.mem, None);
            if !rules.is_empty() {
                let _ = self.procs.evaluate_rules_lightweight(rules, &mut self.rule_engine);
            }
            let (priv_b, ws_b) = self_memory_bytes();
            self.snapshot.self_private_bytes = priv_b;
            self.snapshot.self_ws_bytes = ws_b;
            return;
        }

        // 1. PDH batch (only if background init finished and not fast_first_paint!)
        let cpu_perf = if !opts.fast_first_paint {
            if let Some(ref mut pdh) = self.pdh {
                let (cp, disk_pct, gpu_pct) = pdh.collect(
                    &mut self.snapshot.gpus,
                    &mut self.pid_gpu,
                    &mut self.snapshot.disks,
                );
                self.snapshot.header_disk_pct = disk_pct;
                self.snapshot.header_gpu_pct = gpu_pct;
                cp
            } else {
                None
            }
        } else {
            None
        };

        // 2. CPU & Memory (+ Composition Lists)
        self.sys
            .sample(&mut self.snapshot.cpu, &mut self.snapshot.mem, cpu_perf);

        // 3. Network interfaces (skip during fast_first_paint to keep pre-ShowWindow < 15ms!)
        let total_net_bps = if !opts.fast_first_paint {
            let (net_pct, total_bps) = self.net.sample(&mut self.snapshot.nets, dt);
            self.snapshot.header_net_pct = net_pct;
            self.snapshot.total_net_bps = total_bps;
            total_bps
        } else {
            0.0
        };

        // 4. Zero-RAM WDDM D3DKMT GPU temperature & VRAM clock (guarded for Optimus idle!)
        if !opts.fast_first_paint {
            self.gpu_perf_tick = self.gpu_perf_tick.wrapping_add(1);
            if let Some(ref kmt) = self.d3dkmt {
                for gpu in &mut self.snapshot.gpus {
                    let is_discrete =
                        gpu.dedicated_total >= 512 * 1024 * 1024 || gpu.vendor_id == 0x10DE;
                    let active = gpu.util_total > 0.2 || gpu.dedicated_used > 64 * 1024 * 1024;
                    if !is_discrete
                        || active
                        || opts.poll_gpu_sensors
                        || self.gpu_perf_tick <= 2
                        || self.gpu_perf_tick % 5 == 0
                    {
                        let (t, mem_clk, fan, pwr) = kmt.poll_adapter(gpu.luid_low, gpu.luid_high);
                        if t.is_some() {
                            gpu.temp_c = t;
                        }
                        if mem_clk.is_some() {
                            gpu.mem_clock_mhz = mem_clk;
                        }
                        if fan.is_some() {
                            gpu.fan_rpm = fan;
                        }
                        if pwr.is_some() {
                            gpu.power_pct = pwr;
                        }
                    }
                }
            }
        }

        // 5. Full Process List + Automatic Process Rules + App History + Users aggregation
        if opts.include_processes {
            self.procs.sample(
                &mut self.snapshot.processes,
                dt,
                &self.pid_gpu,
                total_net_bps,
                opts.fast_first_paint,
            );
            if !opts.fast_first_paint {
                if !rules.is_empty() {
                    let mut mutated = Vec::new();
                    let _ = self.rule_engine.evaluate_tracking(
                        rules,
                        &self.snapshot.processes,
                        &mut mutated,
                    );
                    if !mutated.is_empty() {
                        self.procs.invalidate_pid_status(&mutated);
                    }
                }
                self.update_history_and_users(dt);
            }
        } else if !opts.fast_first_paint && !rules.is_empty() {
            // Even in Widget mode or on Performance/Settings tabs, still enforce automatic rules lightly!
            let _ = self.procs.evaluate_rules_lightweight(rules, &mut self.rule_engine);
        }

        // 6. Live TCP/UDP Connections (ONLY when Connections tab is open!)
        if opts.include_connections && !opts.fast_first_paint {
            self.conns
                .collect(&self.snapshot.processes, &mut self.snapshot.connections);
        }

        // 7. Self memory telemetry
        let (priv_b, ws_b) = self_memory_bytes();
        self.snapshot.self_private_bytes = priv_b;
        self.snapshot.self_ws_bytes = ws_b;
    }

    #[allow(dead_code)]
    pub fn sample(&mut self, include_processes: bool, poll_gpu_sensors: bool) {
        self.sample_with(
            SampleOptions {
                include_processes,
                include_connections: false,
                poll_gpu_sensors,
                tray_lightweight: false,
                fast_first_paint: false,
            },
            &[],
        );
    }

    fn update_history_and_users(&mut self, dt: f64) {
        let mut users_map: HashMap<String, UserSessionSummary> = HashMap::new();
        for p in &self.snapshot.processes {
            let key = p.exe_name.to_ascii_lowercase();
            let h = self.history_map.entry(key).or_insert_with(|| AppHistoryEntry {
                app_name: p.display_name.clone(),
                exe_name: p.exe_name.clone(),
                icon_key: p.icon_key.clone(),
                ..Default::default()
            });
            if (h.icon_key.is_empty() || h.icon_key == IconCache::DEFAULT_SYSTEM_KEY)
                && !p.icon_key.is_empty()
            {
                h.icon_key = p.icon_key.clone();
            }
            h.cpu_secs += (p.cpu_pct as f64 / 100.0) * dt;
            h.disk_bytes = h.disk_bytes.saturating_add((p.disk_bps * dt) as u64);
            h.net_bytes = h.net_bytes.saturating_add((p.net_bps * dt) as u64);
            if p.mem_private_ws > h.peak_mem_bytes {
                h.peak_mem_bytes = p.mem_private_ws;
            }
            if p.gpu_pct > h.peak_gpu_pct {
                h.peak_gpu_pct = p.gpu_pct;
            }

            let uname = if p.user_name.is_empty() {
                if p.session_id == 0 {
                    "SISTEMA".to_string()
                } else {
                    format!("Sessão {}", p.session_id)
                }
            } else {
                p.user_name.clone()
            };
            let u = users_map
                .entry(uname.clone())
                .or_insert_with(|| UserSessionSummary {
                    user_name: uname,
                    user_sid: p.user_sid.clone(),
                    session_id: p.session_id,
                    ..Default::default()
                });
            if u.user_sid.is_empty() && !p.user_sid.is_empty() {
                u.user_sid = p.user_sid.clone();
            }
            u.process_count += 1;
            u.cpu_pct = (u.cpu_pct + p.cpu_pct).min(100.0);
            u.mem_bytes = u.mem_bytes.saturating_add(p.mem_private_ws);
            u.disk_bps += p.disk_bps;
            u.net_bps += p.net_bps;
            u.gpu_pct = (u.gpu_pct + p.gpu_pct).min(100.0);
        }

        if self.history_map.len() > 200 {
            let mut pairs: Vec<(String, f64)> = self
                .history_map
                .iter()
                .map(|(k, v)| (k.clone(), v.cpu_secs + v.peak_mem_bytes as f64 * 1e-9))
                .collect();
            pairs.sort_by(|a, b| b.1.total_cmp(&a.1));
            for (k, _) in pairs.into_iter().skip(150) {
                self.history_map.remove(&k);
            }
        }
        let mut hist: Vec<AppHistoryEntry> = self.history_map.values().cloned().collect();
        hist.sort_by(|a, b| {
            b.cpu_secs
                .total_cmp(&a.cpu_secs)
                .then_with(|| b.peak_mem_bytes.cmp(&a.peak_mem_bytes))
        });
        self.snapshot.app_history = hist;

        let mut users: Vec<UserSessionSummary> = users_map.into_values().collect();
        users.sort_by(|a, b| b.mem_bytes.cmp(&a.mem_bytes));
        for u in &users {
            self.procs
                .icon_cache
                .ensure_user_avatar(&u.user_name, &u.user_sid);
        }
        self.snapshot.users = users;
    }
}
