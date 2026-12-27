//! Complete Windows 11 Performance tab ("com a barra toda de desempenho funcional"):
//! Live mini-sparkline resource rail (CPU, Memória, Discos, Rede, GPU 0, GPU 1) +
//! full real-time scrolling graphs, CPU per-core logical view, Memory composition bar,
//! Disk transfer graphs, Network send/recv graphs, GPU 4-engine quad + VRAM + WDDM D3DKMT temp.

use crate::canvas::{Canvas, FontKind, Rect, TextAlign};
use crate::config::AppConfig;
use crate::format::{
    fmt_bytes_human, fmt_disk_rate_perf, fmt_ghz, fmt_link_speed, fmt_net_rate_perf,
    fmt_pct_header, fmt_pt_f64, fmt_pt_u64, fmt_uptime,
};
use crate::telemetry::TelemetryEngine;
use crate::theme::{Color, Palette};
use crate::ui::{
    PerfDevice, UiAction, UiState, IC_COPY, IC_PIN, IC_RUN_TASK,
};

struct SidebarCard<'a> {
    device: PerfDevice,
    title: String,
    subtitle: String,
    extra: String,
    color: Color,
    series: &'a [f32],
    max_val: f32,
}

pub fn render_performance_tab(
    canvas: &mut Canvas,
    ui: &mut UiState,
    cfg: &AppConfig,
    engine: &TelemetryEngine,
    pal: &Palette,
    area: Rect,
) {
    ui.max_scroll_y = 0;
    let snap = &engine.snapshot;
    let pad_x = canvas.dp(18.0);
    let header_h = canvas.dp(50.0);

    // Top Header Bar ("Desempenho" + Quick Actions)
    canvas.draw_text(
        "Desempenho",
        Rect::new(area.x + pad_x, area.y, canvas.dp(180.0), header_h),
        pal.text_primary,
        FontKind::DisplaySemibold,
        20.0,
        TextAlign::Left,
    );

    let btn_h = canvas.dp(30.0);
    let by = area.y + (header_h - btn_h) / 2;
    let mut rx = area.right() - canvas.dp(14.0);
    let compact_top = area.w < canvas.dp(640.0);

    // "Fixar Widget" button
    let w_btn_w = if compact_top { canvas.dp(32.0) } else { canvas.dp(112.0) };
    rx -= w_btn_w;
    let wb_r = Rect::new(rx, by, w_btn_w, btn_h);
    draw_small_btn(canvas, ui, pal, wb_r, IC_PIN, if compact_top { "" } else { "Fixar Widget" }, UiAction::ToggleWidgetMode, Some("Abrir barra flutuante na barra de tarefas"));
    rx -= canvas.dp(6.0);

    // "Copiar resumo"
    let c_btn_w = if compact_top { canvas.dp(32.0) } else { canvas.dp(120.0) };
    rx -= c_btn_w;
    let cb_r = Rect::new(rx, by, c_btn_w, btn_h);
    draw_small_btn(canvas, ui, pal, cb_r, IC_COPY, if compact_top { "" } else { "Copiar resumo" }, UiAction::CopyPerfSummary, Some("Copiar métricas de hardware para a área de transferência"));
    rx -= canvas.dp(6.0);

    // "Executar nova tarefa"
    if area.w >= canvas.dp(520.0) {
        let r_btn_w = if compact_top { canvas.dp(32.0) } else { canvas.dp(136.0) };
        rx -= r_btn_w;
        let rb_r = Rect::new(rx, by, r_btn_w, btn_h);
        draw_small_btn(canvas, ui, pal, rb_r, IC_RUN_TASK, if compact_top { "" } else { "Executar tarefa" }, UiAction::OpenRunDialog, Some("Executar nova tarefa (Ctrl+N)"));
    }

    canvas.fill_rect(Rect::new(area.x + 1, area.y + header_h, area.w - 2, 1), pal.divider);

    // Build all sidebar resource cards dynamically from live hardware!
    let mut cards: Vec<SidebarCard> = Vec::with_capacity(8);
    cards.push(SidebarCard {
        device: PerfDevice::Cpu,
        title: "CPU".into(),
        subtitle: format!("{}  {}", fmt_pct_header(snap.cpu.total_pct), fmt_ghz(snap.cpu.current_mhz)),
        extra: String::new(),
        color: pal.graph_cpu,
        series: &snap.cpu.history.data,
        max_val: 100.0,
    });
    cards.push(SidebarCard {
        device: PerfDevice::Memory,
        title: "Memória".into(),
        subtitle: format!(
            "{}/{} ({})",
            fmt_bytes_human(snap.mem.in_use_bytes).replace(" GB", ""),
            fmt_bytes_human(snap.mem.total_bytes),
            fmt_pct_header(snap.mem.used_pct)
        ),
        extra: String::new(),
        color: pal.graph_mem,
        series: &snap.mem.history.data,
        max_val: 100.0,
    });
    for (idx, d) in snap.disks.iter().enumerate() {
        cards.push(SidebarCard {
            device: PerfDevice::Disk(idx),
            title: d.label.clone(),
            subtitle: format!("{}  {}", d.disk_type, fmt_pct_header(d.active_pct)),
            extra: String::new(),
            color: pal.graph_disk,
            series: &d.hist_active.data,
            max_val: 100.0,
        });
    }
    // Show primary Wi-Fi/Ethernet + at most 1 additional active adapter so GPUs always stay visible
    let mut shown_nets = 0usize;
    for (idx, n) in snap.nets.iter().enumerate() {
        let is_primary = n.adapter_type == "Wi-Fi (802.11)" || n.adapter_type == "Ethernet";
        let has_traffic = n.recv_bytes_sec + n.send_bytes_sec > 100.0;
        if !is_primary && !has_traffic && shown_nets >= 1 {
            continue;
        }
        if shown_nets >= 2 {
            break;
        }
        shown_nets += 1;
        let max_k = n
            .hist_recv_kbps
            .max_value()
            .max(n.hist_send_kbps.max_value())
            .max(100.0);
        cards.push(SidebarCard {
            device: PerfDevice::Net(idx),
            title: n.name.clone(),
            subtitle: format!("R: {}  E: {}", fmt_net_rate_perf(n.recv_bytes_sec), fmt_net_rate_perf(n.send_bytes_sec)),
            extra: String::new(),
            color: pal.graph_net,
            series: &n.hist_recv_kbps.data,
            max_val: max_k,
        });
    }
    for (idx, g) in snap.gpus.iter().enumerate() {
        let col = if idx == 0 { pal.graph_gpu0 } else { pal.graph_gpu1 };
        let short_name = shorten_gpu_name(&g.name);
        let sub = if let Some(t) = g.temp_c {
            format!("{} ({} °C)", fmt_pct_header(g.util_total), t)
        } else {
            fmt_pct_header(g.util_total)
        };
        cards.push(SidebarCard {
            device: PerfDevice::Gpu(idx),
            title: format!("GPU {}", idx),
            subtitle: short_name,
            extra: sub,
            color: col,
            series: &g.hist_total.data,
            max_val: 100.0,
        });
    }

    // Clamp selected device if hardware list changed (only after background DXGI/PDH init finishes!)
    let sel_valid = cards.iter().any(|c| c.device == ui.perf_device);
    if !sel_valid && snap.pdh_ready {
        ui.perf_device = PerfDevice::Cpu;
    }
    let render_device = if sel_valid { ui.perf_device } else { PerfDevice::Cpu };

    let body = Rect::new(area.x, area.y + header_h + 1, area.w, (area.h - header_h - 1).max(0));
    let narrow = body.w < canvas.dp(660.0);

    let detail_rect = if narrow {
        // Responsive narrow mode: 1-row or 2-row compact grid across top so ALL devices (incl. GPU 0 & GPU 1!) stay visible!
        let count = cards.len().max(1);
        let gap = canvas.dp(5.0);
        let strip_x = body.x + canvas.dp(8.0);
        let strip_w = (body.w - canvas.dp(16.0)).max(120);
        let min_card_w = canvas.dp(82.0);
        let max_per_row = ((strip_w + gap) / (min_card_w + gap)).max(2) as usize;
        let rows = if count <= max_per_row { 1 } else { 2 };
        let cols = (count + rows - 1) / rows;
        let row_h = if rows == 1 {
            canvas.dp(58.0)
        } else {
            canvas.dp(42.0)
        };
        let cw = ((strip_w - gap * (cols as i32 - 1)) / cols as i32).max(40);
        let top_y = body.y + canvas.dp(6.0);
        for (i, c) in cards.iter().enumerate() {
            let r_i = i / cols;
            let c_i = i % cols;
            let cr = Rect::new(
                strip_x + c_i as i32 * (cw + gap),
                top_y + r_i as i32 * (row_h + gap),
                cw,
                row_h,
            );
            let active = ui.perf_device == c.device;
            let hov = ui.is_hovered(cr);
            let bg = if active {
                pal.control_active
            } else if hov {
                pal.control_hover
            } else {
                pal.surface_alt
            };
            canvas.fill_rounded_rect(cr, canvas.dpf(5.0), bg);
            if active {
                canvas.stroke_rounded_rect(cr, canvas.dpf(5.0), 1.5, c.color);
            } else {
                canvas.stroke_rounded_rect(cr, canvas.dpf(5.0), 1.0, pal.border);
            }
            let val_txt = if !c.extra.is_empty() { &c.extra } else { &c.subtitle };
            canvas.draw_text(
                &c.title,
                Rect::new(cr.x + canvas.dp(6.0), cr.y + canvas.dp(3.0), cr.w - canvas.dp(12.0), canvas.dp(16.0)),
                pal.text_primary,
                FontKind::UiSemibold,
                11.0,
                TextAlign::Left,
            );
            canvas.draw_text(
                val_txt,
                Rect::new(cr.x + canvas.dp(6.0), cr.y + canvas.dp(19.0), cr.w - canvas.dp(12.0), canvas.dp(15.0)),
                pal.text_secondary,
                FontKind::UiRegular,
                10.0,
                TextAlign::Left,
            );
            if rows == 1 {
                let sp = Rect::new(cr.x + canvas.dp(6.0), cr.y + canvas.dp(37.0), cr.w - canvas.dp(12.0), canvas.dp(15.0));
                canvas.draw_area_graph(sp, c.series, None, c.max_val, c.color, pal.graph_bg, pal.graph_grid, pal.border.with_alpha(120), false, 0);
            }
            ui.add_hit(cr, UiAction::SelectPerfDevice(c.device), None);
        }
        let strip_bottom = top_y + rows as i32 * row_h + (rows as i32 - 1) * gap;
        canvas.fill_rect(Rect::new(body.x, strip_bottom + canvas.dp(6.0), body.w, 1), pal.divider);
        Rect::new(body.x, strip_bottom + canvas.dp(7.0), body.w, (body.bottom() - strip_bottom - canvas.dp(7.0)).max(0))
    } else {
        // Full Windows 11 Left Resource List Rail with mini sparklines — auto-compresses card height on short windows so GPU 0 & GPU 1 NEVER disappear!
        let rail_w = if body.w >= canvas.dp(920.0) {
            canvas.dp(236.0)
        } else {
            canvas.dp(196.0)
        };
        let rail = Rect::new(body.x, body.y, rail_w, body.h);
        canvas.fill_rect(Rect::new(rail.right() - 1, rail.y, 1, rail.h), pal.divider);

        let pad = canvas.dp(8.0);
        let n_cards = cards.len().max(1) as i32;
        let ideal_card_h = canvas.dp(62.0);
        let gap = if body.h < canvas.dp(420.0) { canvas.dp(3.0) } else { canvas.dp(5.0) };
        let avail_h = (rail.h - canvas.dp(14.0)).max(n_cards * 28);
        let card_h = ((avail_h - gap * (n_cards - 1)) / n_cards).clamp(canvas.dp(36.0), ideal_card_h);
        let compact_card = card_h < canvas.dp(52.0);
        let mut y = rail.y + canvas.dp(8.0);
        let prev = canvas.set_clip(rail);
        for c in &cards {
            let cr = Rect::new(rail.x + pad, y, rail_w - pad * 2 - 1, card_h);
            let active = ui.perf_device == c.device;
            let hov = ui.is_hovered(cr);
            if active {
                canvas.fill_rounded_rect(cr, canvas.dpf(6.0), pal.control_bg);
                let bar_w = canvas.dp(3.0).max(2);
                let bar_pad = (card_h / 5).max(4);
                canvas.fill_rounded_rect(
                    Rect::new(cr.x + 2, cr.y + bar_pad, bar_w, (cr.h - bar_pad * 2).max(8)),
                    bar_w as f32 * 0.5,
                    c.color,
                );
            } else if hov {
                canvas.fill_rounded_rect(cr, canvas.dpf(6.0), pal.control_hover);
            }

            let sp_w = if compact_card { canvas.dp(44.0) } else { canvas.dp(58.0) };
            let sp_h = (card_h - canvas.dp(12.0)).clamp(canvas.dp(22.0), canvas.dp(42.0));
            let sp_r = Rect::new(cr.x + canvas.dp(10.0), cr.y + (cr.h - sp_h) / 2, sp_w, sp_h);
            canvas.draw_area_graph(
                sp_r,
                c.series,
                None,
                c.max_val,
                c.color,
                pal.graph_bg,
                pal.graph_grid,
                c.color.with_alpha(140),
                false,
                0,
            );

            let tx = sp_r.right() + canvas.dp(9.0);
            let tw = (cr.right() - tx - canvas.dp(6.0)).max(20);
            if compact_card || c.extra.is_empty() {
                let sub = if !c.extra.is_empty() { &c.extra } else { &c.subtitle };
                let top_off = ((card_h - canvas.dp(32.0)) / 2).max(2);
                canvas.draw_text(&c.title, Rect::new(tx, cr.y + top_off, tw, canvas.dp(17.0)), pal.text_primary, FontKind::UiSemibold, 12.0, TextAlign::Left);
                canvas.draw_text(sub, Rect::new(tx, cr.y + top_off + canvas.dp(16.0), tw, canvas.dp(15.0)), pal.text_secondary, FontKind::UiRegular, 10.5, TextAlign::Left);
            } else {
                canvas.draw_text(&c.title, Rect::new(tx, cr.y + canvas.dp(6.0), tw, canvas.dp(18.0)), pal.text_primary, FontKind::UiSemibold, 12.5, TextAlign::Left);
                canvas.draw_text(&c.subtitle, Rect::new(tx, cr.y + canvas.dp(24.0), tw, canvas.dp(16.0)), pal.text_secondary, FontKind::UiRegular, 10.5, TextAlign::Left);
                canvas.draw_text(&c.extra, Rect::new(tx, cr.y + canvas.dp(40.0), tw, canvas.dp(16.0)), pal.text_secondary, FontKind::UiRegular, 11.0, TextAlign::Left);
            }

            ui.add_hit(cr.intersect(rail), UiAction::SelectPerfDevice(c.device), None);
            y += card_h + gap;
        }
        canvas.restore_clip(prev);
        Rect::new(rail.right(), body.y, (body.w - rail_w).max(0), body.h)
    };

    // Render Selected Device Detail Panel
    let pad = canvas.dp(18.0);
    let inner = Rect::new(
        detail_rect.x + pad,
        detail_rect.y + canvas.dp(12.0),
        (detail_rect.w - pad * 2).max(100),
        (detail_rect.h - canvas.dp(20.0)).max(100),
    );
    let prev = canvas.set_clip(detail_rect);
    match render_device {
        PerfDevice::Cpu => render_cpu_detail(canvas, ui, cfg, engine, pal, inner),
        PerfDevice::Memory => render_memory_detail(canvas, ui, engine, pal, inner),
        PerfDevice::Disk(idx) => render_disk_detail(canvas, engine, pal, inner, idx),
        PerfDevice::Net(idx) => render_net_detail(canvas, engine, pal, inner, idx),
        PerfDevice::Gpu(idx) => render_gpu_detail(canvas, engine, pal, inner, idx),
    }
    canvas.restore_clip(prev);
}

fn render_cpu_detail(
    canvas: &mut Canvas,
    ui: &mut UiState,
    cfg: &AppConfig,
    engine: &TelemetryEngine,
    pal: &Palette,
    r: Rect,
) {
    let snap = &engine.snapshot;
    let hdr_h = canvas.dp(34.0);
    canvas.draw_text("CPU", Rect::new(r.x, r.y, canvas.dp(90.0), hdr_h), pal.text_primary, FontKind::DisplaySemibold, 22.0, TextAlign::Left);
    canvas.draw_text(
        &snap.cpu_static.name,
        Rect::new(r.x + canvas.dp(80.0), r.y, (r.w - canvas.dp(80.0)).max(40), hdr_h),
        pal.text_secondary,
        FontKind::UiSemibold,
        13.0,
        TextAlign::Right,
    );

    let sub_y = r.y + hdr_h + canvas.dp(4.0);
    let sub_h = canvas.dp(24.0);

    // Toggle button: Overall vs Logical Processors (short label on narrow windows so it never overlaps!)
    let toggle_lbl = if cfg.cpu_logical_view {
        if r.w < canvas.dp(340.0) { "Geral".into() } else { "Ver gráfico geral".to_string() }
    } else if r.w < canvas.dp(340.0) {
        format!("Núcleos ({})", snap.cpu_static.logical_processors)
    } else {
        format!("Processadores lógicos ({})", snap.cpu_static.logical_processors)
    };
    let tw = (canvas.measure_text_width(&toggle_lbl, FontKind::UiRegular, 11.5) + canvas.dp(18.0)).min(r.w / 2 + canvas.dp(40.0));
    let tog_r = Rect::new(r.right() - tw, sub_y, tw, sub_h);
    let lbl_w = (tog_r.x - r.x - canvas.dp(8.0)).max(20);
    canvas.draw_text("% de utilização", Rect::new(r.x, sub_y, lbl_w, sub_h), pal.text_muted, FontKind::UiRegular, 11.5, TextAlign::Left);
    let hov = ui.is_hovered(tog_r);
    canvas.fill_rounded_rect(tog_r, canvas.dpf(4.0), if hov { pal.control_hover } else { pal.control_bg });
    canvas.stroke_rounded_rect(tog_r, canvas.dpf(4.0), 1.0, pal.border);
    canvas.draw_text(&toggle_lbl, tog_r, pal.text_primary, FontKind::UiRegular, 11.5, TextAlign::Center);
    ui.add_hit(tog_r, UiAction::ToggleCpuLogicalView, Some("Alternar entre gráfico geral e núcleos individuais"));

    let graph_y = sub_y + sub_h + canvas.dp(6.0);
    let avail_after_hdr = (r.bottom() - graph_y).max(80);
    let stats_h = canvas.dp(146.0).min((avail_after_hdr * 48) / 100);
    let graph_h = (avail_after_hdr - stats_h - canvas.dp(22.0)).max(canvas.dp(48.0));
    let graph_r = Rect::new(r.x, graph_y, r.w, graph_h);

    if cfg.cpu_logical_view && !snap.cpu.core_histories.is_empty() {
        let n = snap.cpu.core_histories.len();
        let cols = if n <= 2 { 2 } else if n <= 4 { 2 } else if n <= 8 { 4 } else if n <= 16 { 4 } else { 6 };
        let rows = (n + cols - 1) / cols;
        let gap = canvas.dp(6.0);
        let cw = ((graph_r.w - gap * (cols as i32 - 1)) / cols as i32).max(24);
        let ch = ((graph_r.h - gap * (rows as i32 - 1)) / rows as i32).max(24);
        for i in 0..n {
            let cx = graph_r.x + (i % cols) as i32 * (cw + gap);
            let cy = graph_r.y + (i / cols) as i32 * (ch + gap);
            let cr = Rect::new(cx, cy, cw, ch);
            canvas.draw_area_graph(
                cr,
                &snap.cpu.core_histories[i].data,
                None,
                100.0,
                pal.graph_cpu,
                pal.graph_bg,
                pal.graph_grid,
                pal.graph_cpu.with_alpha(150),
                true,
                snap.tick_index,
            );
            let lbl = format!("CPU {}  {}", i, fmt_pct_header(snap.cpu.core_pcts[i]));
            canvas.draw_text(
                &lbl,
                Rect::new(cr.x + canvas.dp(6.0), cr.y + canvas.dp(3.0), cr.w - canvas.dp(10.0), canvas.dp(16.0)),
                pal.text_secondary,
                FontKind::UiSemibold,
                10.0,
                TextAlign::Left,
            );
        }
    } else {
        canvas.draw_area_graph(
            graph_r,
            &snap.cpu.history.data,
            Some(&snap.cpu.kernel_history.data),
            100.0,
            pal.graph_cpu,
            pal.graph_bg,
            pal.graph_grid,
            pal.graph_cpu.with_alpha(170),
            true,
            snap.tick_index,
        );
        canvas.draw_text("100%", Rect::new(graph_r.x + canvas.dp(6.0), graph_r.y + canvas.dp(3.0), canvas.dp(50.0), canvas.dp(16.0)), pal.text_muted, FontKind::UiRegular, 10.5, TextAlign::Left);
    }

    let axis_y = graph_r.bottom() + canvas.dp(3.0);
    canvas.draw_text("60 segundos", Rect::new(r.x, axis_y, canvas.dp(90.0), canvas.dp(16.0)), pal.text_muted, FontKind::UiRegular, 10.5, TextAlign::Left);
    canvas.draw_text("0", Rect::new(r.right() - canvas.dp(30.0), axis_y, canvas.dp(30.0), canvas.dp(16.0)), pal.text_muted, FontKind::UiRegular, 10.5, TextAlign::Right);

    // Metrics bottom panel (Left: live counters, Right: static hardware specs)
    let st_y = axis_y + canvas.dp(22.0);
    let left_w = if r.w >= canvas.dp(520.0) { (r.w * 54) / 100 } else { r.w };

    let live_items = [
        ("Utilização", fmt_pct_header(snap.cpu.total_pct)),
        ("Velocidade", fmt_ghz(snap.cpu.current_mhz)),
        ("Processos", fmt_pt_u64(snap.cpu.process_count as u64)),
        ("Threads", fmt_pt_u64(snap.cpu.thread_count as u64)),
        ("Identificadores", fmt_pt_u64(snap.cpu.handle_count as u64)),
        ("Tempo de atividade", fmt_uptime(snap.cpu.uptime_ms)),
    ];
    draw_metric_grid(canvas, pal, Rect::new(r.x, st_y, left_w, r.bottom() - st_y), &live_items, 3);

    if r.w >= canvas.dp(520.0) {
        let rx = r.x + left_w + canvas.dp(16.0);
        let rw = r.right() - rx;
        let specs = [
            ("Velocidade base:", fmt_ghz(snap.cpu_static.base_mhz)),
            ("Soquetes:", snap.cpu_static.sockets.to_string()),
            ("Núcleos:", snap.cpu_static.physical_cores.to_string()),
            ("Processadores lógicos:", snap.cpu_static.logical_processors.to_string()),
            ("Virtualização:", if snap.cpu_static.virtualization_enabled { "Habilitado".into() } else { "Desabilitado".into() }),
            ("Cache L1 / L2 / L3:", format!("{} / {} / {}", fmt_bytes_human(snap.cpu_static.l1_bytes), fmt_bytes_human(snap.cpu_static.l2_bytes), fmt_bytes_human(snap.cpu_static.l3_bytes))),
        ];
        draw_spec_list(canvas, pal, Rect::new(rx, st_y, rw, r.bottom() - st_y), &specs);
    }
}

fn render_memory_detail(canvas: &mut Canvas, ui: &mut UiState, engine: &TelemetryEngine, pal: &Palette, r: Rect) {
    let snap = &engine.snapshot;
    let hdr_h = canvas.dp(34.0);
    canvas.draw_text("Memória", Rect::new(r.x, r.y, canvas.dp(130.0), hdr_h), pal.text_primary, FontKind::DisplaySemibold, 22.0, TextAlign::Left);
    let hw_lbl = if !snap.mem_static.mem_type.is_empty() {
        format!("{} {}", fmt_bytes_human(snap.mem.total_bytes), snap.mem_static.mem_type)
    } else {
        fmt_bytes_human(snap.mem.total_bytes)
    };
    canvas.draw_text(&hw_lbl, Rect::new(r.x + canvas.dp(120.0), r.y, r.w - canvas.dp(120.0), hdr_h), pal.text_secondary, FontKind::UiSemibold, 14.0, TextAlign::Right);

    let sub_y = r.y + hdr_h + canvas.dp(4.0);
    canvas.draw_text("Uso da memória", Rect::new(r.x, sub_y, canvas.dp(160.0), canvas.dp(18.0)), pal.text_muted, FontKind::UiRegular, 11.5, TextAlign::Left);
    canvas.draw_text(&fmt_bytes_human(snap.mem.total_bytes), Rect::new(r.right() - canvas.dp(90.0), sub_y, canvas.dp(90.0), canvas.dp(18.0)), pal.text_muted, FontKind::UiRegular, 11.5, TextAlign::Right);

    let graph_y = sub_y + canvas.dp(22.0);
    let avail_m = (r.bottom() - graph_y).max(80);
    let bottom_reserve = canvas.dp(230.0).min((avail_m * 66) / 100);
    let graph_h = (avail_m - bottom_reserve).max(canvas.dp(42.0));
    let graph_r = Rect::new(r.x, graph_y, r.w, graph_h);
    canvas.draw_area_graph(
        graph_r,
        &snap.mem.history.data,
        None,
        100.0,
        pal.graph_mem,
        pal.graph_bg,
        pal.graph_grid,
        pal.graph_mem.with_alpha(170),
        true,
        snap.tick_index,
    );

    // Authentic 4-segment Windows 11 Memory Composition Bar: Em uso | Modificada | Em espera | Livre
    let comp_y = graph_r.bottom() + canvas.dp(12.0);
    canvas.draw_text("Composição de memória", Rect::new(r.x, comp_y, canvas.dp(200.0), canvas.dp(18.0)), pal.text_muted, FontKind::UiRegular, 11.5, TextAlign::Left);
    let bar_r = Rect::new(r.x, comp_y + canvas.dp(20.0), r.w, canvas.dp(30.0));
    canvas.fill_rounded_rect(bar_r, canvas.dpf(4.0), pal.graph_bg);

    let tot = snap.mem.total_bytes.max(1) as f64;
    let inner_bar = bar_r.inset(1);
    let inner_w = inner_bar.w.max(1);

    let modified_b = snap.mem.modified_bytes;
    let standby_b = snap.mem.standby_bytes;
    let free_b = snap.mem.free_bytes;
    // Active in-use segment excludes modified pages so the 4 segments partition physical RAM cleanly
    let active_in_use_b = snap.mem.total_bytes
        .saturating_sub(modified_b)
        .saturating_sub(standby_b)
        .saturating_sub(free_b)
        .min(snap.mem.in_use_bytes);

    let w_used = ((active_in_use_b as f64 / tot) * inner_w as f64).round() as i32;
    let w_mod = if modified_b > 0 {
        (((modified_b as f64 / tot) * inner_w as f64).round() as i32).max(canvas.dp(3.0))
    } else {
        0
    };
    let w_standby = ((standby_b as f64 / tot) * inner_w as f64).round() as i32;

    let col_used = pal.graph_mem.with_alpha(185);
    let col_mod = Color::rgb(245, 158, 11); // Amber/Orange for Modified pages
    let col_standby = pal.graph_mem.with_alpha(75);
    let col_free = pal.graph_bg;

    let mut sx = inner_bar.x;
    let end_x = inner_bar.right();

    // Segment 1: Em uso (with subtle compressed sub-marker if compressed > 0)
    let uw = w_used.clamp(0, end_x - sx);
    if uw > 0 {
        let ur = Rect::new(sx, inner_bar.y, uw, inner_bar.h);
        canvas.fill_rect(ur, col_used);
        if snap.mem.compressed_bytes > 0 && active_in_use_b > 0 {
            let cw = ((snap.mem.compressed_bytes as f64 / tot) * inner_w as f64).round() as i32;
            let cw = cw.clamp(2, uw);
            canvas.fill_rect(Rect::new(ur.right() - cw, inner_bar.y, cw, inner_bar.h), pal.graph_mem.with_alpha(235));
            canvas.fill_rect(Rect::new(ur.right() - cw, inner_bar.y, 1, inner_bar.h), pal.surface_bg.with_alpha(140));
        }
        ui.add_hit(ur, UiAction::NoOp, Some("Em uso: memória em utilização por processos, drivers e sistema"));
        sx += uw;
    }

    // Segment 2: Modificada
    let mw = w_mod.clamp(0, end_x - sx);
    if mw > 0 {
        let mr = Rect::new(sx, inner_bar.y, mw, inner_bar.h);
        canvas.fill_rect(mr, col_mod);
        canvas.fill_rect(Rect::new(sx, inner_bar.y, 1, inner_bar.h), pal.surface_bg.with_alpha(160));
        ui.add_hit(mr, UiAction::NoOp, Some("Modificada: memória cujo conteúdo precisa ser gravado em disco antes de ser reutilizada"));
        sx += mw;
    }

    // Segment 3: Em espera (Standby)
    let stw = w_standby.clamp(0, end_x - sx);
    if stw > 0 {
        let sr = Rect::new(sx, inner_bar.y, stw, inner_bar.h);
        canvas.fill_rect(sr, col_standby);
        canvas.fill_rect(Rect::new(sx, inner_bar.y, 1, inner_bar.h), pal.surface_bg.with_alpha(160));
        ui.add_hit(sr, UiAction::NoOp, Some("Em espera: dados em cache prontos para reuso imediato"));
        sx += stw;
    }

    // Segment 4: Livre
    let fw = (end_x - sx).max(0);
    if fw > 0 {
        let fr = Rect::new(sx, inner_bar.y, fw, inner_bar.h);
        canvas.fill_rect(fr, col_free);
        canvas.fill_rect(Rect::new(sx, inner_bar.y, 1, inner_bar.h), pal.border);
        ui.add_hit(fr, UiAction::NoOp, Some("Livre: memória sem dados e imediatamente disponível"));
    }

    canvas.stroke_rounded_rect(bar_r, canvas.dpf(4.0), 1.0, pal.graph_mem.with_alpha(175));

    // Composition Legend Row with live exact sizes
    let leg_y = bar_r.bottom() + canvas.dp(6.0);
    let leg_h = canvas.dp(18.0);
    let legend_items = [
        (col_used, format!("Em uso {}", fmt_bytes_human(snap.mem.in_use_bytes))),
        (col_mod, format!("Modificada {}", fmt_bytes_human(modified_b))),
        (col_standby, format!("Em espera {}", fmt_bytes_human(standby_b))),
        (pal.border, format!("Livre {}", fmt_bytes_human(free_b))),
    ];
    let mut lx = r.x;
    let dot_sz = canvas.dp(8.0);
    for (col, txt) in legend_items {
        let tw = canvas.measure_text_width(&txt, FontKind::UiRegular, 10.5);
        let item_w = dot_sz + canvas.dp(5.0) + tw + canvas.dp(12.0);
        if lx + dot_sz + tw > r.right() + 4 {
            break;
        }
        canvas.fill_rounded_rect(Rect::new(lx, leg_y + (leg_h - dot_sz) / 2, dot_sz, dot_sz), canvas.dpf(2.0), col);
        canvas.draw_text(&txt, Rect::new(lx + dot_sz + canvas.dp(5.0), leg_y, tw + 4, leg_h), pal.text_secondary, FontKind::UiRegular, 10.5, TextAlign::Left);
        lx += item_w;
    }

    let st_y = leg_y + leg_h + canvas.dp(10.0);
    let left_w = if r.w >= canvas.dp(500.0) { (r.w * 56) / 100 } else { r.w };
    let in_use_val = if snap.mem.compressed_bytes > 0 {
        format!("{} ({})", fmt_bytes_human(snap.mem.in_use_bytes), fmt_bytes_human(snap.mem.compressed_bytes))
    } else {
        fmt_bytes_human(snap.mem.in_use_bytes)
    };
    let in_use_lbl = if snap.mem.compressed_bytes > 0 {
        "Em uso (Compactada)"
    } else {
        "Em uso"
    };
    let live_items = [
        (in_use_lbl, in_use_val),
        ("Disponível", fmt_bytes_human(snap.mem.available_bytes)),
        ("Confirmada", format!("{}/{}", fmt_bytes_human(snap.mem.committed_bytes).replace(" GB", ""), fmt_bytes_human(snap.mem.commit_limit_bytes))),
        ("Em cache", fmt_bytes_human(snap.mem.cached_bytes)),
        ("Pool paginável", fmt_bytes_human(snap.mem.paged_pool_bytes)),
        ("Pool não paginável", fmt_bytes_human(snap.mem.nonpaged_pool_bytes)),
    ];
    draw_metric_grid(canvas, pal, Rect::new(r.x, st_y, left_w, r.bottom() - st_y), &live_items, 2);

    if r.w >= canvas.dp(500.0) {
        let rx = r.x + left_w + canvas.dp(16.0);
        let rw = r.right() - rx;
        let spd = if snap.mem_static.speed_mts > 0 {
            format!("{} MT/s", snap.mem_static.speed_mts)
        } else {
            "—".into()
        };
        let slots = if snap.mem_static.slots_total > 0 {
            format!("{} de {}", snap.mem_static.slots_used, snap.mem_static.slots_total)
        } else {
            "—".into()
        };
        let ff = if snap.mem_static.form_factor.is_empty() { "—".into() } else { snap.mem_static.form_factor.clone() };
        let specs = [
            ("Velocidade:", spd),
            ("Slots usados:", slots),
            ("Fator forma:", ff),
            ("Memória total:", fmt_bytes_human(snap.mem.total_bytes)),
        ];
        draw_spec_list(canvas, pal, Rect::new(rx, st_y, rw, r.bottom() - st_y), &specs);
    }
}

fn render_disk_detail(canvas: &mut Canvas, engine: &TelemetryEngine, pal: &Palette, r: Rect, idx: usize) {
    let Some(d) = engine.snapshot.disks.get(idx) else {
        return;
    };
    let hdr_h = canvas.dp(34.0);
    canvas.draw_text(&d.label, Rect::new(r.x, r.y, canvas.dp(200.0), hdr_h), pal.text_primary, FontKind::DisplaySemibold, 22.0, TextAlign::Left);
    canvas.draw_text(&d.model, Rect::new(r.x + canvas.dp(170.0), r.y, (r.w - canvas.dp(170.0)).max(40), hdr_h), pal.text_secondary, FontKind::UiSemibold, 13.0, TextAlign::Right);

    let g1_y = r.y + hdr_h + canvas.dp(22.0);
    canvas.draw_text("Tempo de atividade", Rect::new(r.x, g1_y - canvas.dp(18.0), canvas.dp(160.0), canvas.dp(16.0)), pal.text_muted, FontKind::UiRegular, 11.5, TextAlign::Left);
    let avail_d = (r.bottom() - g1_y).max(80);
    let stats_reserve = canvas.dp(120.0).min((avail_d * 44) / 100);
    let avail_g = (avail_d - stats_reserve).max(canvas.dp(64.0));
    let g1_h = ((avail_g - canvas.dp(22.0)) * 58 / 100).max(canvas.dp(28.0));
    let g2_h = (avail_g - g1_h - canvas.dp(22.0)).max(canvas.dp(28.0));

    let g1 = Rect::new(r.x, g1_y, r.w, g1_h);
    canvas.draw_area_graph(g1, &d.hist_active.data, None, 100.0, pal.graph_disk, pal.graph_bg, pal.graph_grid, pal.graph_disk.with_alpha(170), true, engine.snapshot.tick_index);

    let g2_y = g1.bottom() + canvas.dp(24.0);
    let max_mbs = d.hist_read_mbs.max_value().max(d.hist_write_mbs.max_value()).max(10.0);
    canvas.draw_text("Taxa de transferência (Leitura / Gravação)", Rect::new(r.x, g2_y - canvas.dp(20.0), canvas.dp(280.0), canvas.dp(18.0)), pal.text_muted, FontKind::UiRegular, 11.5, TextAlign::Left);
    canvas.draw_text(&format!("{} MB/s", fmt_pt_f64(max_mbs as f64, 0)), Rect::new(r.right() - canvas.dp(90.0), g2_y - canvas.dp(20.0), canvas.dp(90.0), canvas.dp(18.0)), pal.text_muted, FontKind::UiRegular, 11.0, TextAlign::Right);
    let g2 = Rect::new(r.x, g2_y, r.w, g2_h);
    canvas.draw_area_graph(g2, &d.hist_read_mbs.data, Some(&d.hist_write_mbs.data), max_mbs, pal.graph_disk, pal.graph_bg, pal.graph_grid, pal.graph_disk.with_alpha(150), true, engine.snapshot.tick_index);

    let st_y = g2.bottom() + canvas.dp(16.0);
    let left_w = if r.w >= canvas.dp(480.0) { (r.w * 56) / 100 } else { r.w };
    let live = [
        ("Tempo de atividade", fmt_pct_header(d.active_pct)),
        ("Tempo médio de resposta", format!("{} ms", fmt_pt_f64(d.avg_response_ms, 1))),
        ("Velocidade de leitura", fmt_disk_rate_perf(d.read_bps)),
        ("Velocidade de gravação", fmt_disk_rate_perf(d.write_bps)),
    ];
    draw_metric_grid(canvas, pal, Rect::new(r.x, st_y, left_w, r.bottom() - st_y), &live, 2);

    if r.w >= canvas.dp(480.0) {
        let rx = r.x + left_w + canvas.dp(16.0);
        let specs = [
            ("Capacidade:", fmt_bytes_human(d.capacity_bytes)),
            ("Espaço livre:", fmt_bytes_human(d.free_bytes)),
            ("Tipo:", d.disk_type.clone()),
        ];
        draw_spec_list(canvas, pal, Rect::new(rx, st_y, r.right() - rx, r.bottom() - st_y), &specs);
    }
}

fn render_net_detail(canvas: &mut Canvas, engine: &TelemetryEngine, pal: &Palette, r: Rect, idx: usize) {
    let Some(n) = engine.snapshot.nets.get(idx) else {
        return;
    };
    let hdr_h = canvas.dp(34.0);
    canvas.draw_text(&n.name, Rect::new(r.x, r.y, canvas.dp(180.0), hdr_h), pal.text_primary, FontKind::DisplaySemibold, 22.0, TextAlign::Left);
    canvas.draw_text(&n.description, Rect::new(r.x + canvas.dp(140.0), r.y, (r.w - canvas.dp(140.0)).max(40), hdr_h), pal.text_secondary, FontKind::UiSemibold, 13.0, TextAlign::Right);

    let max_kbps = n.hist_recv_kbps.max_value().max(n.hist_send_kbps.max_value()).max(100.0);
    let scale_lbl = if max_kbps >= 1000.0 {
        format!("{} Mbps", fmt_pt_f64(max_kbps as f64 / 1000.0, 1))
    } else {
        format!("{} Kbps", fmt_pt_f64(max_kbps as f64, 0))
    };
    let sub_y = r.y + hdr_h + canvas.dp(4.0);
    canvas.draw_text("Taxa de transferência (Receber sólido / Enviar tracejado)", Rect::new(r.x, sub_y, r.w - canvas.dp(90.0), canvas.dp(18.0)), pal.text_muted, FontKind::UiRegular, 11.5, TextAlign::Left);
    canvas.draw_text(&scale_lbl, Rect::new(r.right() - canvas.dp(90.0), sub_y, canvas.dp(90.0), canvas.dp(18.0)), pal.text_muted, FontKind::UiRegular, 11.5, TextAlign::Right);

    let graph_y = sub_y + canvas.dp(22.0);
    let avail_n = (r.bottom() - graph_y).max(80);
    let stats_reserve = canvas.dp(126.0).min((avail_n * 48) / 100);
    let graph_h = (avail_n - stats_reserve).max(canvas.dp(44.0));
    let gr = Rect::new(r.x, graph_y, r.w, graph_h);
    canvas.draw_area_graph(
        gr,
        &n.hist_recv_kbps.data,
        Some(&n.hist_send_kbps.data),
        max_kbps,
        pal.graph_net,
        pal.graph_bg,
        pal.graph_grid,
        pal.graph_net.with_alpha(170),
        true,
        engine.snapshot.tick_index,
    );

    let st_y = gr.bottom() + canvas.dp(18.0);
    let left_w = if r.w >= canvas.dp(480.0) { (r.w * 42) / 100 } else { r.w };
    let live = [
        ("Enviar", fmt_net_rate_perf(n.send_bytes_sec)),
        ("Receber", fmt_net_rate_perf(n.recv_bytes_sec)),
    ];
    draw_metric_grid(canvas, pal, Rect::new(r.x, st_y, left_w, r.bottom() - st_y), &live, 2);

    if r.w >= canvas.dp(480.0) {
        let rx = r.x + left_w + canvas.dp(16.0);
        let specs = [
            ("Nome do adaptador:", n.name.clone()),
            ("Tipo de conexão:", n.adapter_type.clone()),
            ("Velocidade do link:", fmt_link_speed(n.link_speed_bps)),
            ("Endereço IPv4:", if n.ipv4.is_empty() { "—".into() } else { n.ipv4.clone() }),
            ("Endereço IPv6:", if n.ipv6.is_empty() { "—".into() } else { n.ipv6.clone() }),
        ];
        draw_spec_list(canvas, pal, Rect::new(rx, st_y, r.right() - rx, r.bottom() - st_y), &specs);
    }
}

fn render_gpu_detail(canvas: &mut Canvas, engine: &TelemetryEngine, pal: &Palette, r: Rect, idx: usize) {
    let Some(g) = engine.snapshot.gpus.get(idx) else {
        return;
    };
    let col = if idx == 0 { pal.graph_gpu0 } else { pal.graph_gpu1 };
    let hdr_h = canvas.dp(34.0);
    canvas.draw_text(&format!("GPU {}", idx), Rect::new(r.x, r.y, canvas.dp(100.0), hdr_h), pal.text_primary, FontKind::DisplaySemibold, 22.0, TextAlign::Left);
    canvas.draw_text(&g.name, Rect::new(r.x + canvas.dp(95.0), r.y, (r.w - canvas.dp(95.0)).max(40), hdr_h), pal.text_secondary, FontKind::UiSemibold, 13.0, TextAlign::Right);

    // 2x2 Engine Quad (3D, Copy, Video Decode, Video Encode) + Dedicated GPU Memory Graph
    // On super-short windows (<200dp detail height), collapse gracefully to a single GPU utilization graph + live stats!
    let top_y = r.y + hdr_h + canvas.dp(6.0);
    let avail_gpu = (r.bottom() - top_y).max(60);
    let st_y = if avail_gpu < canvas.dp(200.0) {
        let stats_h = canvas.dp(66.0).min((avail_gpu * 45) / 100);
        let lbl_h = canvas.dp(15.0);
        canvas.draw_text(
            &format!("Utilização GPU  (3D {} | Copy {})", fmt_pct_header(g.util_3d), fmt_pct_header(g.util_copy)),
            Rect::new(r.x, top_y, r.w, lbl_h),
            pal.text_muted,
            FontKind::UiRegular,
            10.5,
            TextAlign::Left,
        );
        let gh = (avail_gpu - lbl_h - stats_h - canvas.dp(10.0)).max(canvas.dp(26.0));
        let gr = Rect::new(r.x, top_y + lbl_h + 2, r.w, gh);
        canvas.draw_area_graph(gr, &g.hist_total.data, None, 100.0, col, pal.graph_bg, pal.graph_grid, col.with_alpha(160), true, engine.snapshot.tick_index);
        gr.bottom() + canvas.dp(8.0)
    } else {
        let stats_h = canvas.dp(118.0).min((avail_gpu * 36) / 100);
        let graphs_total_h = (avail_gpu - stats_h - canvas.dp(10.0)).max(canvas.dp(116.0));
        let quad_h = (graphs_total_h * 66) / 100;
        let vram_h = (graphs_total_h - quad_h - canvas.dp(22.0)).max(canvas.dp(26.0));
        let gap = canvas.dp(6.0);
        let cw = (r.w - gap) / 2;
        let ch = ((quad_h - gap) / 2).max(canvas.dp(28.0));

        let engines = [
            ("3D", g.util_3d, &g.hist_3d.data),
            ("Copy", g.util_copy, &g.hist_copy.data),
            ("Video Decode", g.util_video_decode, &g.hist_decode.data),
            ("Video Encode", g.util_video_encode, &g.hist_encode.data),
        ];
        for (i, (title, val, hist)) in engines.iter().enumerate() {
            let gx = r.x + (i % 2) as i32 * (cw + gap);
            let gy = top_y + (i / 2) as i32 * (ch + gap);
            let lbl_h = canvas.dp(16.0);
            canvas.draw_text(
                &format!("{}  ({})", title, fmt_pct_header(*val)),
                Rect::new(gx, gy, cw, lbl_h),
                pal.text_muted,
                FontKind::UiRegular,
                11.0,
                TextAlign::Left,
            );
            let gr = Rect::new(gx, gy + lbl_h + 2, cw, (ch - lbl_h - 2).max(16));
            canvas.draw_area_graph(gr, *hist, None, 100.0, col, pal.graph_bg, pal.graph_grid, col.with_alpha(150), true, engine.snapshot.tick_index);
        }

        // Dedicated GPU memory graph
        let quad_bottom = top_y + ch * 2 + gap;
        let vy = quad_bottom + canvas.dp(22.0);
        let mem_title = if g.dedicated_total > 0 {
            format!("Memória dedicada da GPU  ({} / {})", fmt_bytes_human(g.dedicated_used), fmt_bytes_human(g.dedicated_total))
        } else {
            format!("Memória compartilhada da GPU  ({} / {})", fmt_bytes_human(g.shared_used), fmt_bytes_human(g.shared_total))
        };
        canvas.draw_text(&mem_title, Rect::new(r.x, vy - canvas.dp(18.0), r.w, canvas.dp(16.0)), pal.text_muted, FontKind::UiRegular, 11.0, TextAlign::Left);
        let vr = Rect::new(r.x, vy, r.w, vram_h);
        canvas.draw_area_graph(vr, &g.hist_vram_pct.data, None, 100.0, col, pal.graph_bg, pal.graph_grid, col.with_alpha(160), true, engine.snapshot.tick_index);
        vr.bottom() + canvas.dp(12.0)
    };

    // Bottom metrics + specs
    let left_w = if r.w >= canvas.dp(500.0) { (r.w * 58) / 100 } else { r.w };
    let temp_str = g.temp_c.map(|t| format!("{} °C", t)).unwrap_or_else(|| "—".into());
    let live = [
        ("Utilização", fmt_pct_header(g.util_total)),
        ("Memória dedicada", format!("{} / {}", fmt_bytes_human(g.dedicated_used), fmt_bytes_human(g.dedicated_total))),
        ("Memória compartilhada", format!("{} / {}", fmt_bytes_human(g.shared_used), fmt_bytes_human(g.shared_total))),
        ("Temperatura da GPU", temp_str),
    ];
    draw_metric_grid(canvas, pal, Rect::new(r.x, st_y, left_w, r.bottom() - st_y), &live, 2);

    if r.w >= canvas.dp(500.0) {
        let rx = r.x + left_w + canvas.dp(16.0);
        let mem_clk = g.mem_clock_mhz.map(|c| format!("{} MHz", c)).unwrap_or_else(|| "—".into());
        let pwr = g
            .power_pct
            .map(|p| format!("{}% TDP", fmt_pt_f64(p as f64, 0)))
            .or_else(|| g.fan_rpm.map(|f| format!("{} RPM", f)))
            .unwrap_or_else(|| "WDDM".into());
        let specs = [
            ("Versão do driver:", g.driver_version.clone()),
            ("Clock VRAM:", mem_clk),
            ("Telemetria:", pwr),
            ("DirectX:", "12 (FL 12.1)".into()),
        ];
        draw_spec_list(canvas, pal, Rect::new(rx, st_y, r.right() - rx, r.bottom() - st_y), &specs);
    }
}

fn draw_metric_grid(canvas: &mut Canvas, pal: &Palette, area: Rect, items: &[(&str, String)], cols: usize) {
    if items.is_empty() || area.w < 40 || area.h < 22 {
        return;
    }
    let cols = cols.max(1);
    let rows_needed = ((items.len() + cols - 1) / cols).max(1) as i32;
    let cw = area.w / cols as i32;
    let ideal_row_h = canvas.dp(48.0);
    let row_h = (area.h / rows_needed).clamp(canvas.dp(32.0), ideal_row_h);
    let compact = row_h < canvas.dp(40.0);
    let val_sz = if compact { 13.5 } else { 16.0 };
    for (i, (label, val)) in items.iter().enumerate() {
        let cx = area.x + (i % cols) as i32 * cw;
        let cy = area.y + (i / cols) as i32 * row_h;
        if cy + canvas.dp(26.0) > area.bottom() + canvas.dp(4.0) {
            break;
        }
        let lbl_h = canvas.dp(if compact { 13.0 } else { 16.0 });
        canvas.draw_text(label, Rect::new(cx, cy, cw - canvas.dp(8.0), lbl_h), pal.text_muted, FontKind::UiRegular, if compact { 10.0 } else { 11.0 }, TextAlign::Left);
        canvas.draw_text(val, Rect::new(cx, cy + lbl_h, cw - canvas.dp(8.0), (row_h - lbl_h).max(14)), pal.text_primary, FontKind::DisplaySemibold, val_sz, TextAlign::Left);
    }
}

fn draw_spec_list(canvas: &mut Canvas, pal: &Palette, area: Rect, specs: &[(&str, String)]) {
    let row_h = canvas.dp(21.0);
    let lbl_w = (area.w * 48) / 100;
    for (i, (k, v)) in specs.iter().enumerate() {
        let y = area.y + i as i32 * row_h;
        if y + row_h > area.bottom() + 4 {
            break;
        }
        canvas.draw_text(k, Rect::new(area.x, y, lbl_w, row_h), pal.text_muted, FontKind::UiRegular, 11.5, TextAlign::Left);
        canvas.draw_text(v, Rect::new(area.x + lbl_w + canvas.dp(4.0), y, (area.w - lbl_w - canvas.dp(4.0)).max(20), row_h), pal.text_primary, FontKind::UiSemibold, 11.5, TextAlign::Left);
    }
}

fn draw_small_btn(
    canvas: &mut Canvas,
    ui: &mut UiState,
    pal: &Palette,
    r: Rect,
    icon: &str,
    label: &str,
    action: UiAction,
    tip: Option<&'static str>,
) {
    let hov = ui.is_hovered(r);
    if hov {
        canvas.fill_rounded_rect(r, canvas.dpf(4.0), pal.control_hover);
    }
    if label.is_empty() {
        canvas.draw_text(icon, r, pal.text_primary, FontKind::FluentIcon, 13.0, TextAlign::Center);
    } else {
        let iw = canvas.dp(22.0);
        canvas.draw_text(icon, Rect::new(r.x + canvas.dp(6.0), r.y, iw, r.h), pal.text_primary, FontKind::FluentIcon, 12.5, TextAlign::Center);
        canvas.draw_text(label, Rect::new(r.x + iw + canvas.dp(8.0), r.y, r.w - iw - canvas.dp(10.0), r.h), pal.text_primary, FontKind::UiRegular, 12.0, TextAlign::Left);
    }
    ui.add_hit(r, action, tip);
}

pub fn shorten_gpu_name(name: &str) -> String {
    name.replace("NVIDIA GeForce ", "")
        .replace(" with Max-Q Design", " Max-Q")
        .replace("Intel(R) ", "Intel ")
        .replace("(R)", "")
}

/// Builds a clean Portuguese clipboard summary of all live hardware & performance metrics.
pub fn build_perf_summary_text(engine: &TelemetryEngine) -> String {
    let s = &engine.snapshot;
    let mut out = String::new();
    out.push_str("=== Resumo de Desempenho ===\n");
    out.push_str(&format!(
        "CPU: {} | {} ({}) | Processos: {} | Threads: {} | Atividade: {}\n",
        s.cpu_static.name,
        fmt_pct_header(s.cpu.total_pct),
        fmt_ghz(s.cpu.current_mhz),
        s.cpu.process_count,
        s.cpu.thread_count,
        fmt_uptime(s.cpu.uptime_ms)
    ));
    out.push_str(&format!(
        "Memória: {} / {} ({}) | Disponível: {} | Cache: {}\n",
        fmt_bytes_human(s.mem.in_use_bytes),
        fmt_bytes_human(s.mem.total_bytes),
        fmt_pct_header(s.mem.used_pct),
        fmt_bytes_human(s.mem.available_bytes),
        fmt_bytes_human(s.mem.cached_bytes)
    ));
    for d in &s.disks {
        out.push_str(&format!(
            "{}: {} | Ativo: {} | Leitura: {} | Gravação: {}\n",
            d.label,
            d.model,
            fmt_pct_header(d.active_pct),
            fmt_disk_rate_perf(d.read_bps),
            fmt_disk_rate_perf(d.write_bps)
        ));
    }
    for n in &s.nets {
        out.push_str(&format!(
            "Rede ({}): R {} / E {} | IPv4: {}\n",
            n.name,
            fmt_net_rate_perf(n.recv_bytes_sec),
            fmt_net_rate_perf(n.send_bytes_sec),
            n.ipv4
        ));
    }
    for g in &s.gpus {
        let t = g.temp_c.map(|v| format!(" | {} °C", v)).unwrap_or_default();
        out.push_str(&format!(
            "GPU {}: {} | Uso: {}{} | VRAM: {} / {}\n",
            g.index,
            g.name,
            fmt_pct_header(g.util_total),
            t,
            fmt_bytes_human(g.dedicated_used),
            fmt_bytes_human(g.dedicated_total)
        ));
    }
    out
}
