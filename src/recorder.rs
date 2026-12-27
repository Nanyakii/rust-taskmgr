//! Streaming per-tab plain-text (.txt) telemetry recorder saved directly on Desktop.
//! Writes clean UTF-8 (with BOM + CRLF for Windows Notepad) samples on every tick.

use crate::config::AppConfig;
use crate::format::{
    fmt_bytes_human, fmt_cpu_time, fmt_disk_mbs, fmt_disk_rate_perf, fmt_ghz, fmt_link_speed,
    fmt_mem_mb, fmt_net_mbps_cell, fmt_net_rate_perf, fmt_pct_cell, fmt_pt_f64, fmt_pt_u64,
    fmt_uptime,
};
use crate::telemetry::processes::{ProcessEntry, PriorityLevel};
use crate::telemetry::TelemetrySnapshot;
use crate::ui::{ConnFilter, NavTab};
use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::PathBuf;
use std::time::Instant;

#[repr(C)]
struct SystemTime {
    year: u16,
    month: u16,
    day_of_week: u16,
    day: u16,
    hour: u16,
    minute: u16,
    second: u16,
    milliseconds: u16,
}

#[link(name = "kernel32")]
extern "system" {
    fn GetLocalTime(st: *mut SystemTime);
}

fn local_time_now() -> SystemTime {
    let mut st = SystemTime {
        year: 2026,
        month: 1,
        day: 1,
        day_of_week: 0,
        hour: 0,
        minute: 0,
        second: 0,
        milliseconds: 0,
    };
    unsafe {
        GetLocalTime(&mut st);
    }
    st
}

fn local_timestamp_iso() -> String {
    let st = local_time_now();
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}.{:03}",
        st.year, st.month, st.day, st.hour, st.minute, st.second, st.milliseconds
    )
}

fn local_timestamp_filename() -> String {
    let st = local_time_now();
    format!(
        "{:04}-{:02}-{:02}_{:02}-{:02}-{:02}",
        st.year, st.month, st.day, st.hour, st.minute, st.second
    )
}

#[allow(dead_code)]
pub struct RecordingFinished {
    pub path: PathBuf,
    pub file_name: String,
    pub tab: NavTab,
    pub samples: u64,
    pub elapsed_ms: u64,
}

struct ActiveRecording {
    tab: NavTab,
    path: PathBuf,
    file_name: String,
    started_at: Instant,
    samples: u64,
    writer: BufWriter<File>,
    peak_cpu: f32,
    peak_mem_pct: f32,
    peak_gpu: f32,
    peak_net_bps: f64,
    peak_conns: usize,
    peak_procs: usize,
}

#[derive(Default)]
pub struct TabRecorder {
    active: Option<ActiveRecording>,
}

fn write_crlf(w: &mut BufWriter<File>, line: &str) -> Result<(), String> {
    w.write_all(line.as_bytes()).map_err(|e| e.to_string())?;
    w.write_all(b"\r\n").map_err(|e| e.to_string())
}

fn conn_filter_label(f: ConnFilter) -> &'static str {
    match f {
        ConnFilter::All => "Todas",
        ConnFilter::Tcp => "TCP",
        ConnFilter::Udp => "UDP",
        ConnFilter::Established => "ESTABLISHED",
        ConnFilter::Listen => "LISTEN",
    }
}

impl TabRecorder {
    pub fn is_active(&self) -> bool {
        self.active.is_some()
    }

    pub fn active_tab(&self) -> Option<NavTab> {
        self.active.as_ref().map(|r| r.tab)
    }

    pub fn start(&mut self, tab: NavTab, refresh_label: &str) -> Result<Instant, String> {
        if self.active.is_some() {
            let _ = self.stop();
        }
        let dir = AppConfig::logs_dir();
        fs::create_dir_all(&dir).map_err(|e| format!("Falha ao acessar Área de Trabalho: {}", e))?;
        let file_name = format!("Log_{}_{}.txt", tab.slug(), local_timestamp_filename());
        let path = dir.join(&file_name);
        let file = File::create(&path).map_err(|e| format!("Falha ao criar log TXT: {}", e))?;
        let mut writer = BufWriter::new(file);
        let started_at = Instant::now();

        // UTF-8 BOM so Windows Notepad renders pt-BR accents reliably
        writer.write_all(b"\xEF\xBB\xBF").map_err(|e| e.to_string())?;
        write_crlf(
            &mut writer,
            "================================================================================",
        )?;
        write_crlf(
            &mut writer,
            &format!("LOG - GERENCIADOR DE TAREFAS (v{})", env!("CARGO_PKG_VERSION")),
        )?;
        write_crlf(&mut writer, &format!("Aba gravada: {}", tab.label_pt()))?;
        write_crlf(&mut writer, &format!("Início: {}", local_timestamp_iso()))?;
        write_crlf(&mut writer, &format!("Taxa de atualização: {}", refresh_label))?;
        write_crlf(
            &mut writer,
            "================================================================================",
        )?;
        write_crlf(&mut writer, "")?;
        writer.flush().map_err(|e| e.to_string())?;

        self.active = Some(ActiveRecording {
            tab,
            path,
            file_name,
            started_at,
            samples: 0,
            writer,
            peak_cpu: 0.0,
            peak_mem_pct: 0.0,
            peak_gpu: 0.0,
            peak_net_bps: 0.0,
            peak_conns: 0,
            peak_procs: 0,
        });
        Ok(started_at)
    }

    pub fn record_sample(
        &mut self,
        snap: &TelemetrySnapshot,
        conn_filter: ConnFilter,
    ) -> Result<u64, String> {
        let Some(rec) = self.active.as_mut() else {
            return Ok(0);
        };
        rec.samples += 1;
        let elapsed_s = rec.started_at.elapsed().as_secs_f64();
        let ts = local_timestamp_iso();

        rec.peak_cpu = rec.peak_cpu.max(snap.cpu.total_pct);
        rec.peak_mem_pct = rec.peak_mem_pct.max(snap.mem.used_pct);
        rec.peak_gpu = rec.peak_gpu.max(snap.header_gpu_pct);
        rec.peak_net_bps = rec.peak_net_bps.max(snap.total_net_bps);
        rec.peak_conns = rec.peak_conns.max(snap.connections.len());
        rec.peak_procs = rec.peak_procs.max(snap.processes.len());

        let w = &mut rec.writer;
        write_crlf(
            w,
            &format!(
                "--- Amostra #{} | {} (+{}s) ---",
                rec.samples,
                ts,
                fmt_pt_f64(elapsed_s, 1)
            ),
        )?;

        match rec.tab {
            NavTab::Connections => {
                write_crlf(
                    w,
                    &format!(
                        "Rede total: {} | Uso header: {} | Filtro na tela: {} (log registra TODAS) | Conexões ativas: {}",
                        fmt_net_rate_perf(snap.total_net_bps),
                        fmt_pct_cell(snap.header_net_pct),
                        conn_filter_label(conn_filter),
                        snap.connections.len()
                    ),
                )?;

                for n in &snap.nets {
                    let has_activity =
                        n.recv_bytes_sec + n.send_bytes_sec > 0.0 || !n.ipv4.is_empty();
                    if !has_activity {
                        continue;
                    }
                    let ip = if n.ipv4.is_empty() { "—" } else { &n.ipv4 };
                    write_crlf(
                        w,
                        &format!(
                            "  Adaptador: {} ({}) | IPv4: {} | Link: {} | Recv: {} | Env: {} | Uso: {}",
                            n.name,
                            n.adapter_type,
                            ip,
                            fmt_link_speed(n.link_speed_bps),
                            fmt_net_rate_perf(n.recv_bytes_sec),
                            fmt_net_rate_perf(n.send_bytes_sec),
                            fmt_pct_cell(n.util_pct)
                        ),
                    )?;
                }

                let proc_map: HashMap<u32, (f64, f32, u64)> = snap
                    .processes
                    .iter()
                    .map(|p| (p.pid, (p.net_bps, p.cpu_pct, p.mem_private_ws)))
                    .collect();
                let mut conns: Vec<_> = snap.connections.iter().collect();
                conns.sort_by(|a, b| {
                    let rank = |s: u32| match s {
                        5 => 0,
                        2 => 1,
                        3 | 4 => 2,
                        0 => 4,
                        _ => 3,
                    };
                    rank(a.raw_state)
                        .cmp(&rank(b.raw_state))
                        .then_with(|| a.process_name.to_ascii_lowercase().cmp(&b.process_name.to_ascii_lowercase()))
                        .then_with(|| a.pid.cmp(&b.pid))
                        .then_with(|| a.local_port.cmp(&b.local_port))
                });

                for c in conns {
                    let (pnet, pcpu, pmem) =
                        proc_map.get(&c.pid).copied().unwrap_or((0.0, 0.0, 0));
                    write_crlf(
                        w,
                        &format!(
                            "  [{}] {} (PID {}) | {} -> {} | {} | Rede proc: {} | CPU proc: {} | RAM proc: {}",
                            c.protocol,
                            c.process_name,
                            c.pid,
                            c.local_endpoint(),
                            c.remote_endpoint(),
                            c.state,
                            fmt_net_mbps_cell(pnet),
                            fmt_pct_cell(pcpu),
                            fmt_mem_mb(pmem)
                        ),
                    )?;
                }
            }
            NavTab::Performance => {
                write_crlf(
                    w,
                    &format!(
                        "CPU: {} | Uso: {} (Kernel: {}) | Clock: {} | Processos: {} | Threads: {} | Handles: {} | Atividade: {}",
                        snap.cpu_static.name,
                        fmt_pct_cell(snap.cpu.total_pct),
                        fmt_pct_cell(snap.cpu.kernel_pct),
                        fmt_ghz(snap.cpu.current_mhz),
                        fmt_pt_u64(snap.cpu.process_count as u64),
                        fmt_pt_u64(snap.cpu.thread_count as u64),
                        fmt_pt_u64(snap.cpu.handle_count as u64),
                        fmt_uptime(snap.cpu.uptime_ms)
                    ),
                )?;
                if !snap.cpu.core_pcts.is_empty() {
                    let cores: Vec<String> = snap
                        .cpu
                        .core_pcts
                        .iter()
                        .enumerate()
                        .map(|(i, v)| format!("C{}:{}", i, fmt_pct_cell(*v)))
                        .collect();
                    write_crlf(w, &format!("  Núcleos: {}", cores.join(" | ")))?;
                }

                write_crlf(
                    w,
                    &format!(
                        "Memória: {} / {} ({}) | Disponível: {} | Confirmada: {} / {} | Cache: {} | Modificada: {} | Em espera: {} | Livre: {} | Compactada: {} | Pools Pag/NãoPag: {} / {}",
                        fmt_bytes_human(snap.mem.in_use_bytes),
                        fmt_bytes_human(snap.mem.total_bytes),
                        fmt_pct_cell(snap.mem.used_pct),
                        fmt_bytes_human(snap.mem.available_bytes),
                        fmt_bytes_human(snap.mem.committed_bytes),
                        fmt_bytes_human(snap.mem.commit_limit_bytes),
                        fmt_bytes_human(snap.mem.cached_bytes),
                        fmt_bytes_human(snap.mem.modified_bytes),
                        fmt_bytes_human(snap.mem.standby_bytes),
                        fmt_bytes_human(snap.mem.free_bytes),
                        fmt_bytes_human(snap.mem.compressed_bytes),
                        fmt_bytes_human(snap.mem.paged_pool_bytes),
                        fmt_bytes_human(snap.mem.nonpaged_pool_bytes)
                    ),
                )?;

                for d in &snap.disks {
                    write_crlf(
                        w,
                        &format!(
                            "  {}: {} ({}) | Ativo: {} | Leitura: {} | Gravação: {} | Resp média: {} ms | Livre: {} / {}",
                            d.label,
                            d.model,
                            d.disk_type,
                            fmt_pct_cell(d.active_pct),
                            fmt_disk_rate_perf(d.read_bps),
                            fmt_disk_rate_perf(d.write_bps),
                            fmt_pt_f64(d.avg_response_ms, 1),
                            fmt_bytes_human(d.free_bytes),
                            fmt_bytes_human(d.capacity_bytes)
                        ),
                    )?;
                }

                for n in &snap.nets {
                    let has_activity =
                        n.recv_bytes_sec + n.send_bytes_sec > 0.0 || !n.ipv4.is_empty();
                    if !has_activity {
                        continue;
                    }
                    let ip = if n.ipv4.is_empty() { "—" } else { &n.ipv4 };
                    write_crlf(
                        w,
                        &format!(
                            "  Rede ({}, {}): IPv4 {} | Link {} | Recv: {} | Env: {} | Uso: {}",
                            n.name,
                            n.adapter_type,
                            ip,
                            fmt_link_speed(n.link_speed_bps),
                            fmt_net_rate_perf(n.recv_bytes_sec),
                            fmt_net_rate_perf(n.send_bytes_sec),
                            fmt_pct_cell(n.util_pct)
                        ),
                    )?;
                }

                for g in &snap.gpus {
                    let mut extra = String::new();
                    if let Some(t) = g.temp_c {
                        extra.push_str(&format!(" | Temp: {} °C", t));
                    }
                    if let Some(clk) = g.mem_clock_mhz {
                        extra.push_str(&format!(" | MemClk: {} MHz", clk));
                    }
                    if let Some(rpm) = g.fan_rpm {
                        extra.push_str(&format!(" | Fan: {} RPM", rpm));
                    }
                    if let Some(pwr) = g.power_pct {
                        extra.push_str(&format!(" | Energia: {}", fmt_pct_cell(pwr)));
                    }
                    write_crlf(
                        w,
                        &format!(
                            "  GPU {}: {} | Total: {} (3D {} / Copy {} / Dec {} / Enc {}) | VRAM ded: {} / {} | Comp: {} / {}{}",
                            g.index,
                            g.name,
                            fmt_pct_cell(g.util_total),
                            fmt_pct_cell(g.util_3d),
                            fmt_pct_cell(g.util_copy),
                            fmt_pct_cell(g.util_video_decode),
                            fmt_pct_cell(g.util_video_encode),
                            fmt_bytes_human(g.dedicated_used),
                            fmt_bytes_human(g.dedicated_total),
                            fmt_bytes_human(g.shared_used),
                            fmt_bytes_human(g.shared_total),
                            extra
                        ),
                    )?;
                }
            }
            NavTab::Processes | NavTab::Details => {
                write_crlf(
                    w,
                    &format!(
                        "Sistema: CPU {} ({}) | RAM {} ({} / {}) | Disco {} | Rede {} ({}) | GPU {} | Processos: {} | Threads: {} | Handles: {}",
                        fmt_pct_cell(snap.cpu.total_pct),
                        fmt_ghz(snap.cpu.current_mhz),
                        fmt_pct_cell(snap.mem.used_pct),
                        fmt_bytes_human(snap.mem.in_use_bytes),
                        fmt_bytes_human(snap.mem.total_bytes),
                        fmt_pct_cell(snap.header_disk_pct),
                        fmt_pct_cell(snap.header_net_pct),
                        fmt_net_rate_perf(snap.total_net_bps),
                        fmt_pct_cell(snap.header_gpu_pct),
                        snap.processes.len(),
                        fmt_pt_u64(snap.cpu.thread_count as u64),
                        fmt_pt_u64(snap.cpu.handle_count as u64)
                    ),
                )?;

                let mut procs: Vec<&ProcessEntry> = snap.processes.iter().collect();
                procs.sort_by(|a, b| {
                    b.cpu_pct
                        .total_cmp(&a.cpu_pct)
                        .then_with(|| b.mem_private_ws.cmp(&a.mem_private_ws))
                        .then_with(|| a.pid.cmp(&b.pid))
                });

                for p in procs {
                    let user = if p.user_name.is_empty() {
                        "SISTEMA"
                    } else {
                        &p.user_name
                    };
                    let gpu_part = if p.gpu_engine.is_empty() {
                        fmt_pct_cell(p.gpu_pct)
                    } else {
                        format!("{} ({})", fmt_pct_cell(p.gpu_pct), p.gpu_engine)
                    };
                    let mut flags = String::new();
                    if p.efficiency_mode {
                        flags.push_str(" | EcoQoS");
                    }
                    if p.suspended || p.is_frozen {
                        flags.push_str(" | Suspenso");
                    }
                    if !p.exe_path.is_empty() {
                        flags.push_str(&format!(" | {}", p.exe_path));
                    }
                    write_crlf(
                        w,
                        &format!(
                            "  PID {} | {} ({}) | CPU {} | RAM {} (WS {}) | Disco {} | Rede {} | GPU {} | Thr {} | Hnd {} | Prio {} | User {}{}",
                            p.pid,
                            p.display_name,
                            p.exe_name,
                            fmt_pct_cell(p.cpu_pct),
                            fmt_mem_mb(p.mem_private_ws),
                            fmt_mem_mb(p.mem_working_set),
                            fmt_disk_mbs(p.disk_bps),
                            fmt_net_mbps_cell(p.net_bps),
                            gpu_part,
                            p.threads,
                            p.handles,
                            PriorityLevel::label_pt(p.priority_class),
                            user,
                            flags
                        ),
                    )?;
                }
            }
            NavTab::Users => {
                for u in &snap.users {
                    write_crlf(
                        w,
                        &format!(
                            "  {} (Sessão {}) | Processos: {} | CPU: {} | Memória: {} | Disco: {} | Rede: {} | GPU: {}",
                            u.user_name,
                            u.session_id,
                            u.process_count,
                            fmt_pct_cell(u.cpu_pct),
                            fmt_mem_mb(u.mem_bytes),
                            fmt_disk_mbs(u.disk_bps),
                            fmt_net_mbps_cell(u.net_bps),
                            fmt_pct_cell(u.gpu_pct)
                        ),
                    )?;
                }
            }
            NavTab::AppHistory => {
                for h in &snap.app_history {
                    write_crlf(
                        w,
                        &format!(
                            "  {} ({}) | Tempo CPU: {} | Disco total: {} | Rede total: {} | Pico RAM: {} | Pico GPU: {}",
                            h.app_name,
                            h.exe_name,
                            fmt_cpu_time(h.cpu_secs),
                            fmt_bytes_human(h.disk_bytes),
                            fmt_bytes_human(h.net_bytes),
                            fmt_mem_mb(h.peak_mem_bytes),
                            fmt_pct_cell(h.peak_gpu_pct)
                        ),
                    )?;
                }
            }
            NavTab::Startup => {
                for s in &snap.startup_apps {
                    write_crlf(
                        w,
                        &format!(
                            "  {} | {} | {} | {}",
                            s.name,
                            if s.enabled { "Habilitado" } else { "Desabilitado" },
                            s.scope,
                            s.command
                        ),
                    )?;
                }
            }
            NavTab::Services => {
                for s in &snap.services {
                    let pid_s = if s.pid > 0 {
                        s.pid.to_string()
                    } else {
                        "—".to_string()
                    };
                    write_crlf(
                        w,
                        &format!(
                            "  {} | PID {} | {} | {}",
                            s.name,
                            pid_s,
                            s.state_label_pt(),
                            s.display_name
                        ),
                    )?;
                }
            }
            NavTab::Settings => {
                write_crlf(
                    w,
                    &format!(
                        "  CPU: {} | Memória: {} | GPU: {}",
                        fmt_pct_cell(snap.cpu.total_pct),
                        fmt_pct_cell(snap.mem.used_pct),
                        fmt_pct_cell(snap.header_gpu_pct)
                    ),
                )?;
            }
        }

        write_crlf(w, "")?;
        w.flush().map_err(|e| e.to_string())?;
        Ok(rec.samples)
    }

    pub fn stop(&mut self) -> Option<RecordingFinished> {
        let mut rec = self.active.take()?;
        let elapsed_ms = rec.started_at.elapsed().as_millis() as u64;
        let w = &mut rec.writer;
        let _ = write_crlf(
            w,
            "================================================================================",
        );
        let _ = write_crlf(w, "FIM DA GRAVAÇÃO");
        let _ = write_crlf(w, &format!("Término: {}", local_timestamp_iso()));
        let _ = write_crlf(
            w,
            &format!("Duração: {} s", fmt_pt_f64(elapsed_ms as f64 / 1000.0, 1)),
        );
        let _ = write_crlf(w, &format!("Total de amostras: {}", rec.samples));
        let _ = write_crlf(
            w,
            &format!(
                "Picos observados: CPU {} | RAM {} | GPU {} | Rede {} | Conexões {} | Processos {}",
                fmt_pct_cell(rec.peak_cpu),
                fmt_pct_cell(rec.peak_mem_pct),
                fmt_pct_cell(rec.peak_gpu),
                fmt_net_rate_perf(rec.peak_net_bps),
                rec.peak_conns,
                rec.peak_procs
            ),
        );
        let _ = write_crlf(
            w,
            "================================================================================",
        );
        let _ = w.flush();

        Some(RecordingFinished {
            path: rec.path,
            file_name: rec.file_name,
            tab: rec.tab,
            samples: rec.samples,
            elapsed_ms,
        })
    }
}
