//! Sleek Floating / Taskbar-Pinned Performance Widget with 3 automatic responsive layouts:
//! 1. Taskbar Strip Mode (wide & short, fits cleanly inside/over the Windows 11 Taskbar!)
//! 2. Compact Floating Dashboard Card (live mini area graphs for CPU, RAM, GPUs, Disk, Net)
//! 3. Vertical Slim Strip (when resized narrow & tall)

use crate::canvas::{Canvas, FontKind, Rect, TextAlign};
use crate::config::AppConfig;
use crate::format::{fmt_bytes_human, fmt_ghz, fmt_net_rate_perf, fmt_pct_header};
use crate::telemetry::TelemetryEngine;
use crate::theme::{Color, Palette};
use crate::ui::{
    draw_mini_taskmgr_icon, UiAction, UiState, IC_CLOSE, IC_MAXIMIZE, IC_MOON, IC_PIN,
    IC_RUN_TASK, IC_SUN,
};

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum WidgetLayoutKind {
    TaskbarStrip,
    DashboardCard,
    VerticalSlim,
}

/// Pure layout classifier — easily unit-tested across DPIs & resize dimensions!
pub fn classify_widget_layout(w_dp: f32, h_dp: f32) -> WidgetLayoutKind {
    if h_dp <= 62.0 {
        WidgetLayoutKind::TaskbarStrip
    } else if w_dp < 210.0 {
        WidgetLayoutKind::VerticalSlim
    } else {
        WidgetLayoutKind::DashboardCard
    }
}

pub fn render_widget(
    canvas: &mut Canvas,
    ui: &mut UiState,
    cfg: &AppConfig,
    engine: &TelemetryEngine,
    pal: &Palette,
) {
    let w = canvas.width;
    let h = canvas.height;
    let full = Rect::new(0, 0, w, h);

    // Clean sleek Fluent glass-like background + crisp border (never ugly!)
    let bg = if pal.is_dark {
        Color::rgb(26, 26, 26)
    } else {
        Color::rgb(248, 248, 248)
    };
    canvas.clear(bg);
    canvas.stroke_rounded_rect(full, canvas.dpf(8.0), 1.0, pal.border);

    let w_dp = w as f32 / canvas.scale();
    let h_dp = h as f32 / canvas.scale();

    match classify_widget_layout(w_dp, h_dp) {
        WidgetLayoutKind::TaskbarStrip => render_taskbar_strip(canvas, ui, cfg, engine, pal, full, w_dp),
        WidgetLayoutKind::DashboardCard => render_dashboard_card(canvas, ui, cfg, engine, pal, full, w_dp, h_dp),
        WidgetLayoutKind::VerticalSlim => render_vertical_slim(canvas, ui, cfg, engine, pal, full),
    }
}

/// Ultra-clean single-row horizontal strip designed to sit seamlessly inside/on the Windows 11 Taskbar!
fn render_taskbar_strip(
    canvas: &mut Canvas,
    ui: &mut UiState,
    cfg: &AppConfig,
    engine: &TelemetryEngine,
    pal: &Palette,
    r: Rect,
    w_dp: f32,
) {
    let snap = &engine.snapshot;
    let pad_x = canvas.dp(8.0);
    let btn_sz = canvas.dp(24.0);
    let by = r.y + (r.h - btn_sz) / 2;

    // Right-side compact controls: [Expand] [Dock/Pin Menu] (plus [Run] if wide enough)
    let mut rx = r.right() - canvas.dp(6.0);

    rx -= btn_sz;
    let exp_r = Rect::new(rx, by, btn_sz, btn_sz);
    draw_widget_icon_btn(canvas, ui, pal, exp_r, IC_MAXIMIZE, UiAction::ToggleWidgetMode, Some("Expandir Gerenciador completo"));
    rx -= canvas.dp(3.0);

    rx -= btn_sz;
    let pin_r = Rect::new(rx, by, btn_sz, btn_sz);
    draw_widget_icon_btn(canvas, ui, pal, pin_r, IC_PIN, UiAction::OpenWidgetMenu, Some("Opções de encaixe / formato do widget"));
    rx -= canvas.dp(3.0);

    if w_dp >= 310.0 {
        rx -= btn_sz;
        let run_r = Rect::new(rx, by, btn_sz, btn_sz);
        draw_widget_icon_btn(canvas, ui, pal, run_r, IC_RUN_TASK, UiAction::OpenRunDialog, Some("Executar nova tarefa"));
        rx -= canvas.dp(4.0);
    }

    // Subtle divider before buttons
    canvas.fill_rect(Rect::new(rx, r.y + canvas.dp(7.0), 1, r.h - canvas.dp(14.0)), pal.divider);
    rx -= canvas.dp(6.0);

    let mut x = r.x + pad_x;
    if w_dp >= 260.0 {
        let ico_sz = canvas.dp(14.0);
        draw_mini_taskmgr_icon(canvas, Rect::new(x, r.y + (r.h - ico_sz) / 2, ico_sz, ico_sz));
        x += ico_sz + canvas.dp(8.0);
    }

    // Build metric pills in priority order so narrow widths smoothly drop low-priority pills!
    struct Pill<'a> {
        label: &'static str,
        val: String,
        col: Color,
        spark: Option<&'a [f32]>,
    }
    let mut pills: Vec<Pill> = Vec::with_capacity(6);
    pills.push(Pill {
        label: "CPU",
        val: fmt_pct_header(snap.cpu.total_pct),
        col: pal.graph_cpu,
        spark: if cfg.widget_show_sparklines && w_dp >= 390.0 {
            Some(&snap.cpu.history.data)
        } else {
            None
        },
    });
    pills.push(Pill {
        label: "RAM",
        val: fmt_pct_header(snap.mem.used_pct),
        col: pal.graph_mem,
        spark: if cfg.widget_show_sparklines && w_dp >= 470.0 {
            Some(&snap.mem.history.data)
        } else {
            None
        },
    });

    // Prefer showing active GPU or GPU 1 (GTX 1660 Ti with temp!) + GPU 0 if space allows
    if let Some(nv) = snap.gpus.iter().find(|g| g.vendor_id == 0x10DE) {
        let v = if let Some(t) = nv.temp_c {
            format!("{} {}°", fmt_pct_header(nv.util_total), t)
        } else {
            fmt_pct_header(nv.util_total)
        };
        pills.push(Pill {
            label: "GTX",
            val: v,
            col: pal.graph_gpu1,
            spark: None,
        });
    } else if let Some(g0) = snap.gpus.first() {
        pills.push(Pill {
            label: "GPU",
            val: fmt_pct_header(g0.util_total),
            col: pal.graph_gpu0,
            spark: None,
        });
    }
    if snap.gpus.len() >= 2 && w_dp >= 400.0 {
        if let Some(igpu) = snap.gpus.iter().find(|g| g.vendor_id != 0x10DE).or_else(|| snap.gpus.first()) {
            pills.push(Pill {
                label: "iGPU",
                val: fmt_pct_header(igpu.util_total),
                col: pal.graph_gpu0,
                spark: None,
            });
        }
    }
    if w_dp >= 340.0 {
        pills.push(Pill {
            label: "DSK",
            val: fmt_pct_header(snap.header_disk_pct),
            col: pal.graph_disk,
            spark: None,
        });
    }
    if w_dp >= 500.0 {
        pills.push(Pill {
            label: "NET",
            val: fmt_net_rate_perf(snap.total_net_bps),
            col: pal.graph_net,
            spark: None,
        });
    }

    let pill_h = (r.h - canvas.dp(8.0)).max(canvas.dp(22.0));
    let py = r.y + (r.h - pill_h) / 2;
    let dot_r = canvas.dpf(2.6).max(2.0);
    let spark_w = canvas.dp(20.0);
    let spark_h = (pill_h - canvas.dp(8.0)).max(canvas.dp(12.0));

    for p in pills {
        let lbl_w = canvas.measure_text_width(p.label, FontKind::UiSemibold, 10.0);
        let val_w = canvas.measure_text_width(&p.val, FontKind::UiSemibold, 11.0);
        let sw = if p.spark.is_some() { spark_w + canvas.dp(4.0) } else { 0 };
        let pw = canvas.dp(10.0) + lbl_w + canvas.dp(3.0) + val_w + sw + canvas.dp(6.0);
        if x + pw > rx {
            break;
        }
        let pr = Rect::new(x, py, pw, pill_h);
        canvas.fill_rounded_rect(pr, canvas.dpf(5.0), pal.surface_alt);
        canvas.fill_circle((pr.x + canvas.dp(6.0)) as f32, pr.y as f32 + pr.h as f32 * 0.5, dot_r, p.col);
        let lx = pr.x + canvas.dp(11.0);
        canvas.draw_text(p.label, Rect::new(lx, pr.y, lbl_w + 2, pr.h), pal.text_muted, FontKind::UiSemibold, 10.0, TextAlign::Left);
        let vx = lx + lbl_w + canvas.dp(3.0);
        canvas.draw_text(&p.val, Rect::new(vx, pr.y, val_w + 4, pr.h), pal.text_primary, FontKind::UiSemibold, 11.0, TextAlign::Left);
        if let Some(series) = p.spark {
            let sr = Rect::new(vx + val_w + canvas.dp(4.0), pr.y + (pr.h - spark_h) / 2, spark_w, spark_h);
            canvas.draw_area_graph(sr, series, None, 100.0, p.col, pal.graph_bg, pal.graph_grid, p.col.with_alpha(120), false, 0);
        }
        x += pw + canvas.dp(4.0);
    }
}

/// Sleek Floating Dashboard Card with live scrolling mini-graphs!
fn render_dashboard_card(
    canvas: &mut Canvas,
    ui: &mut UiState,
    cfg: &AppConfig,
    engine: &TelemetryEngine,
    pal: &Palette,
    r: Rect,
    w_dp: f32,
    h_dp: f32,
) {
    let snap = &engine.snapshot;
    let hdr_h = canvas.dp(32.0);
    let pad = canvas.dp(10.0);

    // Mini Titlebar — compute right buttons first so title never overlaps buttons on narrow cards!
    let bsz = canvas.dp(24.0);
    let by = r.y + (hdr_h - bsz) / 2;
    let mut rx = r.right() - canvas.dp(6.0);

    rx -= bsz;
    draw_widget_icon_btn(canvas, ui, pal, Rect::new(rx, by, bsz, bsz), IC_CLOSE, UiAction::Close, Some("Fechar"));
    rx -= canvas.dp(2.0);
    rx -= bsz;
    draw_widget_icon_btn(canvas, ui, pal, Rect::new(rx, by, bsz, bsz), IC_MAXIMIZE, UiAction::ToggleWidgetMode, Some("Expandir janela completa"));
    rx -= canvas.dp(2.0);
    rx -= bsz;
    draw_widget_icon_btn(canvas, ui, pal, Rect::new(rx, by, bsz, bsz), if pal.is_dark { IC_SUN } else { IC_MOON }, UiAction::ToggleThemeQuick, Some("Alternar tema"));
    rx -= canvas.dp(2.0);
    rx -= bsz;
    draw_widget_icon_btn(canvas, ui, pal, Rect::new(rx, by, bsz, bsz), IC_PIN, UiAction::OpenWidgetMenu, Some("Encaixe / Barra de tarefas"));
    rx -= canvas.dp(2.0);
    rx -= bsz;
    draw_widget_icon_btn(canvas, ui, pal, Rect::new(rx, by, bsz, bsz), IC_RUN_TASK, UiAction::OpenRunDialog, Some("Executar nova tarefa"));

    let ico_sz = canvas.dp(14.0);
    draw_mini_taskmgr_icon(canvas, Rect::new(r.x + pad, r.y + (hdr_h - ico_sz) / 2, ico_sz, ico_sz));
    let title_x = r.x + pad + ico_sz + canvas.dp(7.0);
    let title_w = rx - title_x - canvas.dp(6.0);
    if title_w >= canvas.dp(42.0) {
        canvas.draw_text(
            "Desempenho",
            Rect::new(title_x, r.y, title_w, hdr_h),
            pal.text_primary,
            FontKind::UiSemibold,
            12.0,
            TextAlign::Left,
        );
    }

    canvas.fill_rect(Rect::new(r.x + 1, r.y + hdr_h, r.w - 2, 1), pal.divider);

    // Responsive metric cards grid
    let body = Rect::new(r.x + pad, r.y + hdr_h + canvas.dp(8.0), r.w - pad * 2, (r.h - hdr_h - canvas.dp(16.0)).max(30));

    struct Tile<'a> {
        title: String,
        big: String,
        sub: String,
        col: Color,
        series: &'a [f32],
        max_v: f32,
    }
    let mut tiles: Vec<Tile> = Vec::with_capacity(6);
    tiles.push(Tile {
        title: "CPU".into(),
        big: fmt_pct_header(snap.cpu.total_pct),
        sub: fmt_ghz(snap.cpu.current_mhz),
        col: pal.graph_cpu,
        series: &snap.cpu.history.data,
        max_v: 100.0,
    });
    tiles.push(Tile {
        title: "Memória".into(),
        big: fmt_pct_header(snap.mem.used_pct),
        sub: format!("{}/{}", fmt_bytes_human(snap.mem.in_use_bytes).replace(" GB", ""), fmt_bytes_human(snap.mem.total_bytes)),
        col: pal.graph_mem,
        series: &snap.mem.history.data,
        max_v: 100.0,
    });
    for (i, g) in snap.gpus.iter().take(2).enumerate() {
        let sub = if let Some(t) = g.temp_c {
            format!("{} °C", t)
        } else if g.dedicated_used > 0 {
            fmt_bytes_human(g.dedicated_used)
        } else if g.shared_used > 0 {
            fmt_bytes_human(g.shared_used)
        } else {
            "Integrada".into()
        };
        tiles.push(Tile {
            title: if g.vendor_id == 0x10DE { "GTX 1660 Ti".into() } else { format!("GPU {}", i) },
            big: fmt_pct_header(g.util_total),
            sub,
            col: if i == 0 { pal.graph_gpu0 } else { pal.graph_gpu1 },
            series: &g.hist_total.data,
            max_v: 100.0,
        });
    }
    if let Some(d) = snap.disks.first() {
        tiles.push(Tile {
            title: "Disco".into(),
            big: fmt_pct_header(d.active_pct),
            sub: d.disk_type.clone(),
            col: pal.graph_disk,
            series: &d.hist_active.data,
            max_v: 100.0,
        });
    }
    if let Some(n) = snap.nets.first() {
        let mk = n.hist_recv_kbps.max_value().max(100.0);
        tiles.push(Tile {
            title: n.name.clone(),
            big: fmt_net_rate_perf(n.recv_bytes_sec),
            sub: format!("E: {}", fmt_net_rate_perf(n.send_bytes_sec)),
            col: pal.graph_net,
            series: &n.hist_recv_kbps.data,
            max_v: mk,
        });
    }

    let cols = if w_dp >= 430.0 { 3 } else { 2 };
    let max_rows = if h_dp >= 245.0 { 3 } else if h_dp >= 130.0 { 2 } else { 1 };
    let max_tiles = (cols * max_rows).min(tiles.len());
    let rows = (max_tiles + cols - 1) / cols;
    let gap = canvas.dp(7.0);
    let tw = ((body.w - gap * (cols as i32 - 1)) / cols as i32).max(40);
    let th = ((body.h - gap * (rows as i32 - 1)) / rows as i32).max(42);
    let show_graph = cfg.widget_show_sparklines && th >= canvas.dp(50.0);

    for i in 0..max_tiles {
        let t = &tiles[i];
        let tx = body.x + (i % cols) as i32 * (tw + gap);
        let ty = body.y + (i / cols) as i32 * (th + gap);
        let tr = Rect::new(tx, ty, tw, th);
        canvas.fill_rounded_rect(tr, canvas.dpf(6.0), pal.surface_alt);
        canvas.stroke_rounded_rect(tr, canvas.dpf(6.0), 1.0, pal.border);

        let ip = canvas.dp(8.0);
        let inner_w = (tw - ip * 2).max(20);
        let big_w = (inner_w * 46) / 100;
        let sub_w = inner_w - big_w - canvas.dp(4.0);
        canvas.draw_text(&t.title, Rect::new(tr.x + ip, tr.y + canvas.dp(4.0), inner_w, canvas.dp(14.0)), pal.text_muted, FontKind::UiSemibold, 10.0, TextAlign::Left);
        canvas.draw_text(&t.big, Rect::new(tr.x + ip, tr.y + canvas.dp(17.0), big_w, canvas.dp(19.0)), pal.text_primary, FontKind::DisplaySemibold, if tw < canvas.dp(120.0) { 12.5 } else { 14.0 }, TextAlign::Left);
        if sub_w >= canvas.dp(28.0) {
            canvas.draw_text(&t.sub, Rect::new(tr.x + ip + big_w + canvas.dp(4.0), tr.y + canvas.dp(19.0), sub_w, canvas.dp(16.0)), t.col, FontKind::UiSemibold, 10.0, TextAlign::Right);
        }

        if show_graph {
            let gy = tr.y + canvas.dp(37.0);
            let gr = Rect::new(tr.x + ip, gy, tw - ip * 2, (tr.bottom() - gy - canvas.dp(5.0)).max(12));
            canvas.draw_area_graph(gr, t.series, None, t.max_v, t.col, pal.graph_bg, pal.graph_grid, t.col.with_alpha(120), false, 0);
        }
    }
}

/// Vertical slim widget when resized tall & narrow.
fn render_vertical_slim(
    canvas: &mut Canvas,
    ui: &mut UiState,
    _cfg: &AppConfig,
    engine: &TelemetryEngine,
    pal: &Palette,
    r: Rect,
) {
    let snap = &engine.snapshot;
    let hdr_h = canvas.dp(30.0);
    let bsz = canvas.dp(22.0);
    let by = r.y + (hdr_h - bsz) / 2;
    draw_widget_icon_btn(canvas, ui, pal, Rect::new(r.x + canvas.dp(6.0), by, bsz, bsz), IC_PIN, UiAction::OpenWidgetMenu, Some("Encaixe"));
    draw_widget_icon_btn(canvas, ui, pal, Rect::new(r.right() - bsz - canvas.dp(6.0), by, bsz, bsz), IC_MAXIMIZE, UiAction::ToggleWidgetMode, Some("Expandir"));
    canvas.fill_rect(Rect::new(r.x + 1, r.y + hdr_h, r.w - 2, 1), pal.divider);

    let mut rows: Vec<(&str, String, Color)> = vec![
        ("CPU", fmt_pct_header(snap.cpu.total_pct), pal.graph_cpu),
        ("RAM", fmt_pct_header(snap.mem.used_pct), pal.graph_mem),
    ];
    for (i, g) in snap.gpus.iter().take(2).enumerate() {
        let val = if let Some(t) = g.temp_c {
            format!("{} {}°", fmt_pct_header(g.util_total), t)
        } else {
            fmt_pct_header(g.util_total)
        };
        rows.push((if i == 0 { "GPU 0" } else { "GPU 1" }, val, if i == 0 { pal.graph_gpu0 } else { pal.graph_gpu1 }));
    }
    rows.push(("Disco", fmt_pct_header(snap.header_disk_pct), pal.graph_disk));
    rows.push(("Rede", fmt_net_rate_perf(snap.total_net_bps), pal.graph_net));

    let pad = canvas.dp(8.0);
    let row_h = canvas.dp(30.0);
    let mut y = r.y + hdr_h + canvas.dp(6.0);
    for (lbl, val, col) in rows {
        if y + row_h > r.bottom() - 4 {
            break;
        }
        let rr = Rect::new(r.x + pad, y, r.w - pad * 2, row_h - canvas.dp(4.0));
        canvas.fill_rounded_rect(rr, canvas.dpf(5.0), pal.surface_alt);
        canvas.fill_circle((rr.x + canvas.dp(9.0)) as f32, rr.y as f32 + rr.h as f32 * 0.5, canvas.dpf(3.0).max(2.0), col);
        canvas.draw_text(lbl, Rect::new(rr.x + canvas.dp(17.0), rr.y, canvas.dp(50.0), rr.h), pal.text_secondary, FontKind::UiSemibold, 11.0, TextAlign::Left);
        canvas.draw_text(&val, Rect::new(rr.x + canvas.dp(62.0), rr.y, (rr.w - canvas.dp(70.0)).max(24), rr.h), pal.text_primary, FontKind::UiSemibold, 11.5, TextAlign::Right);
        y += row_h;
    }
}

fn draw_widget_icon_btn(
    canvas: &mut Canvas,
    ui: &mut UiState,
    pal: &Palette,
    r: Rect,
    icon: &str,
    action: UiAction,
    tip: Option<&'static str>,
) {
    let hov = ui.is_hovered(r);
    if hov {
        canvas.fill_rounded_rect(r, canvas.dpf(4.0), pal.control_hover);
    }
    canvas.draw_text(icon, r, if hov { pal.text_primary } else { pal.text_secondary }, FontKind::FluentIcon, 10.5, TextAlign::Center);
    ui.add_hit(r, action, tip);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_widget_layout_breakpoints() {
        assert_eq!(classify_widget_layout(440.0, 40.0), WidgetLayoutKind::TaskbarStrip);
        assert_eq!(classify_widget_layout(220.0, 48.0), WidgetLayoutKind::TaskbarStrip);
        assert_eq!(classify_widget_layout(340.0, 160.0), WidgetLayoutKind::DashboardCard);
        assert_eq!(classify_widget_layout(160.0, 220.0), WidgetLayoutKind::VerticalSlim);
    }
}
