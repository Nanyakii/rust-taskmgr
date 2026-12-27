//! Secondary navigation tabs: App History, Startup Apps, Users, Details, Services, and Settings.
//! All tabs adapt cleanly down to minimum window size (440x340 dp) without overlapping or overflowing.

use crate::canvas::{Canvas, FontKind, Rect, TextAlign};
use crate::config::{AppConfig, RefreshRate, WidgetDock};
use crate::format::{
    fmt_bytes_human, fmt_cpu_time, fmt_disk_mbs, fmt_mem_mb, fmt_net_mbps_cell, fmt_pct_cell,
};
use crate::telemetry::processes::{IconCache, PriorityLevel};
use crate::telemetry::TelemetryEngine;
use crate::theme::{AccentPreset, Color, Palette, ThemeMode};
use crate::ui::processes::draw_default_proc_icon;
use crate::ui::{
    render_scrollbar, ConnFilter, ConnSortCol, DetailsSortCol, UiAction, UiState, IC_CHEVRON_DOWN,
    IC_CHEVRON_UP, IC_DELETE, IC_END_TASK, IC_LEAF, IC_LOCK, IC_PIN, IC_PLAY, IC_REFRESH,
    IC_RUN_TASK, IC_SHIELD, IC_STOP, IC_USERS,
};
use crate::win_util::TaskMgrReplaceStatus;

fn draw_page_header_bounded(
    canvas: &mut Canvas,
    pal: &Palette,
    area: Rect,
    title: &str,
    right_limit: i32,
) -> Rect {
    let h = canvas.dp(52.0);
    let tx = area.x + canvas.dp(18.0);
    let tw = (right_limit - tx - canvas.dp(8.0)).max(canvas.dp(72.0));
    canvas.draw_text(
        title,
        Rect::new(tx, area.y, tw, h),
        pal.text_primary,
        FontKind::DisplaySemibold,
        20.0,
        TextAlign::Left,
    );
    canvas.fill_rect(Rect::new(area.x + 1, area.y + h, area.w - 2, 1), pal.divider);
    Rect::new(area.x, area.y, area.w, h)
}

fn draw_action_pill_clipped(
    canvas: &mut Canvas,
    ui: &mut UiState,
    pal: &Palette,
    r: Rect,
    clip: Option<Rect>,
    icon: &str,
    label: &str,
    enabled: bool,
    primary: bool,
    action: UiAction,
    tooltip: Option<&'static str>,
) {
    let hit_r = match clip {
        Some(c) => r.intersect(c),
        None => r,
    };
    let hov = enabled && hit_r.w > 0 && hit_r.h > 0 && ui.is_hovered(hit_r);
    let bg = if primary && enabled {
        if hov {
            pal.accent.lerp(Color::rgb(255, 255, 255), 0.12)
        } else {
            pal.accent
        }
    } else if hov {
        pal.control_hover
    } else {
        pal.control_bg
    };
    canvas.fill_rounded_rect(r, canvas.dpf(4.0), bg);
    if !primary {
        canvas.stroke_rounded_rect(r, canvas.dpf(4.0), 1.0, pal.border);
    }
    let col = if !enabled {
        pal.text_muted
    } else if primary {
        pal.accent_text
    } else {
        pal.text_primary
    };
    if icon.is_empty() {
        canvas.draw_text(label, r, col, FontKind::UiSemibold, 12.0, TextAlign::Center);
    } else if label.is_empty() {
        canvas.draw_text(icon, r, col, FontKind::FluentIcon, 13.0, TextAlign::Center);
    } else {
        let iw = canvas.dp(22.0);
        canvas.draw_text(
            icon,
            Rect::new(r.x + canvas.dp(6.0), r.y, iw, r.h),
            col,
            FontKind::FluentIcon,
            12.0,
            TextAlign::Center,
        );
        canvas.draw_text(
            label,
            Rect::new(r.x + iw + canvas.dp(6.0), r.y, (r.w - iw - canvas.dp(10.0)).max(8), r.h),
            col,
            FontKind::UiRegular,
            12.0,
            TextAlign::Left,
        );
    }
    if enabled && hit_r.w > 0 && hit_r.h > 0 {
        ui.add_hit(hit_r, action, tooltip);
    }
}

// ============================================================================
// 1. Histórico de aplicativos
// ============================================================================

pub fn render_history_tab(
    canvas: &mut Canvas,
    ui: &mut UiState,
    engine: &TelemetryEngine,
    pal: &Palette,
    area: Rect,
) {
    let hdr_h = canvas.dp(52.0);
    let compact_hdr = area.w < canvas.dp(500.0);
    let bw = if compact_hdr { canvas.dp(74.0) } else { canvas.dp(122.0) };
    let bh = canvas.dp(30.0);
    let btn_x = area.right() - bw - canvas.dp(14.0);
    let hdr = draw_page_header_bounded(canvas, pal, area, "Histórico de aplicativos", btn_x);
    draw_action_pill_clipped(
        canvas,
        ui,
        pal,
        Rect::new(btn_x, hdr.y + (hdr_h - bh) / 2, bw, bh),
        None,
        "",
        if compact_hdr { "Limpar" } else { "Limpar histórico" },
        !engine.snapshot.app_history.is_empty(),
        false,
        UiAction::ClearAppHistory,
        Some("Limpar histórico acumulado nesta sessão"),
    );

    let scroll_w = canvas.dp(12.0);
    let tx = area.x + canvas.dp(12.0);
    let tw = (area.w - canvas.dp(14.0) - scroll_w).max(160);
    let dp_w = tw as f32 / canvas.scale();
    let ch_y = hdr.bottom() + 1;
    let ch_h = canvas.dp(32.0);

    let show_net = dp_w >= 540.0;
    let show_disk = dp_w >= 460.0;
    let show_gpu = dp_w >= 390.0;

    let w_cpu = canvas.dp(82.0);
    let w_disk = if show_disk { canvas.dp(88.0) } else { 0 };
    let w_net = if show_net { canvas.dp(88.0) } else { 0 };
    let w_mem = canvas.dp(94.0);
    let w_gpu = if show_gpu { canvas.dp(72.0) } else { 0 };
    let w_name = (tw - w_cpu - w_disk - w_net - w_mem - w_gpu).max(canvas.dp(100.0));

    let mut x = tx;
    let x_name = x;
    canvas.draw_text("Nome", Rect::new(x + canvas.dp(6.0), ch_y, (w_name - canvas.dp(8.0)).max(20), ch_h), pal.text_secondary, FontKind::UiSemibold, 11.5, TextAlign::Left);
    x += w_name;
    let x_cpu = x;
    canvas.draw_text("Tempo CPU", Rect::new(x, ch_y, w_cpu - canvas.dp(8.0), ch_h), pal.text_secondary, FontKind::UiSemibold, 11.5, TextAlign::Right);
    x += w_cpu;
    let x_disk = x;
    if show_disk {
        canvas.draw_text("Disco total", Rect::new(x, ch_y, w_disk - canvas.dp(8.0), ch_h), pal.text_secondary, FontKind::UiSemibold, 11.5, TextAlign::Right);
        x += w_disk;
    }
    let x_net = x;
    if show_net {
        canvas.draw_text("Rede total", Rect::new(x, ch_y, w_net - canvas.dp(8.0), ch_h), pal.text_secondary, FontKind::UiSemibold, 11.5, TextAlign::Right);
        x += w_net;
    }
    let x_mem = x;
    canvas.draw_text("Pico RAM", Rect::new(x, ch_y, w_mem - canvas.dp(8.0), ch_h), pal.text_secondary, FontKind::UiSemibold, 11.5, TextAlign::Right);
    x += w_mem;
    let x_gpu = x;
    if show_gpu {
        canvas.draw_text("Pico GPU", Rect::new(x, ch_y, w_gpu - canvas.dp(8.0), ch_h), pal.text_secondary, FontKind::UiSemibold, 11.5, TextAlign::Right);
    }

    let body_y = ch_y + ch_h;
    canvas.fill_rect(Rect::new(area.x + 1, body_y, area.w - 2, 1), pal.divider);

    let q = ui.search_text.trim().to_ascii_lowercase();
    let filtered: Vec<_> = engine
        .snapshot
        .app_history
        .iter()
        .filter(|h| q.is_empty() || h.app_name.to_ascii_lowercase().contains(&q) || h.exe_name.to_ascii_lowercase().contains(&q))
        .collect();

    let body = Rect::new(area.x, body_y + 1, area.w - scroll_w, (area.bottom() - body_y - 1).max(0));
    let row_h = canvas.dp(30.0);
    render_scrollbar(canvas, ui, pal, Rect::new(area.right() - scroll_w, body.y, scroll_w, body.h), filtered.len() as i32 * row_h, body.h);

    let first = (ui.scroll_y / row_h).max(0) as usize;
    let last = (first + (body.h / row_h + 2) as usize).min(filtered.len());
    let icache = engine.icon_cache();
    let prev = canvas.set_clip(body);
    for idx in first..last {
        let h = filtered[idx];
        let ry = body.y + idx as i32 * row_h - ui.scroll_y;
        let rr = Rect::new(tx, ry, tw, row_h);
        if ui.is_hovered(rr) && body.contains(ui.hover_x, ui.hover_y) {
            canvas.fill_rect(rr, pal.row_hover);
        }
        let ico_sz = canvas.dp(16.0);
        let ir = Rect::new(x_name + canvas.dp(6.0), ry + (row_h - ico_sz) / 2, ico_sz, ico_sz);
        if let Some(px) = icache.get_or_default(&h.icon_key) {
            canvas.blit_bgra_icon(ir, IconCache::SIZE, IconCache::SIZE, px);
        } else {
            draw_default_proc_icon(canvas, ir, pal);
        }
        canvas.draw_text(&h.app_name, Rect::new(ir.right() + canvas.dp(8.0), ry, (w_name - ico_sz - canvas.dp(20.0)).max(20), row_h), pal.text_primary, FontKind::UiRegular, 12.0, TextAlign::Left);
        canvas.draw_text(&fmt_cpu_time(h.cpu_secs), Rect::new(x_cpu, ry, w_cpu - canvas.dp(8.0), row_h), pal.text_primary, FontKind::UiRegular, 12.0, TextAlign::Right);
        if show_disk {
            canvas.draw_text(&fmt_bytes_human(h.disk_bytes), Rect::new(x_disk, ry, w_disk - canvas.dp(8.0), row_h), pal.text_primary, FontKind::UiRegular, 12.0, TextAlign::Right);
        }
        if show_net {
            canvas.draw_text(&fmt_bytes_human(h.net_bytes), Rect::new(x_net, ry, w_net - canvas.dp(8.0), row_h), pal.text_primary, FontKind::UiRegular, 12.0, TextAlign::Right);
        }
        canvas.draw_text(&fmt_mem_mb(h.peak_mem_bytes), Rect::new(x_mem, ry, w_mem - canvas.dp(8.0), row_h), pal.text_primary, FontKind::UiRegular, 12.0, TextAlign::Right);
        if show_gpu {
            canvas.draw_text(&fmt_pct_cell(h.peak_gpu_pct), Rect::new(x_gpu, ry, w_gpu - canvas.dp(8.0), row_h), pal.text_primary, FontKind::UiRegular, 12.0, TextAlign::Right);
        }
    }
    canvas.restore_clip(prev);
}

// ============================================================================
// 2. Aplicativos de inicialização
// ============================================================================

pub fn render_startup_tab(
    canvas: &mut Canvas,
    ui: &mut UiState,
    engine: &TelemetryEngine,
    pal: &Palette,
    area: Rect,
) {
    let hdr_h = canvas.dp(52.0);
    let bh = canvas.dp(30.0);
    let by = area.y + (hdr_h - bh) / 2;
    let mut rx = area.right() - canvas.dp(14.0);
    let compact_hdr = area.w < canvas.dp(540.0);

    let ref_w = canvas.dp(34.0);
    rx -= ref_w;
    let ref_r = Rect::new(rx, by, ref_w, bh);
    rx -= canvas.dp(8.0);

    let sel_entry = ui
        .selected_startup_idx
        .and_then(|i| engine.snapshot.startup_apps.get(i));
    let tog_lbl = match sel_entry {
        Some(e) if e.enabled => "Desabilitar",
        Some(_) => "Habilitar",
        None if compact_hdr => "Alternar",
        None => "Habilitar / Desabilitar",
    };
    let tog_w = if compact_hdr { canvas.dp(88.0) } else { canvas.dp(140.0) };
    rx -= tog_w;
    let tog_r = Rect::new(rx, by, tog_w, bh);

    let hdr = draw_page_header_bounded(
        canvas,
        pal,
        area,
        if compact_hdr { "Inicialização" } else { "Aplicativos de inicialização" },
        tog_r.x,
    );
    draw_action_pill_clipped(canvas, ui, pal, ref_r, None, IC_REFRESH, "", true, false, UiAction::RefreshStartup, Some("Atualizar lista de inicialização"));
    draw_action_pill_clipped(
        canvas,
        ui,
        pal,
        tog_r,
        None,
        "",
        tog_lbl,
        sel_entry.is_some(),
        sel_entry.is_some(),
        UiAction::ToggleStartupIdx(ui.selected_startup_idx.unwrap_or(0)),
        None,
    );

    let scroll_w = canvas.dp(12.0);
    let tx = area.x + canvas.dp(12.0);
    let tw = (area.w - canvas.dp(14.0) - scroll_w).max(160);
    let dp_w = tw as f32 / canvas.scale();
    let ch_y = hdr.bottom() + 1;
    let ch_h = canvas.dp(32.0);

    let show_cmd = dp_w >= 540.0;
    let show_scope = dp_w >= 410.0;

    let w_status = canvas.dp(96.0);
    let w_scope = if show_scope { canvas.dp(124.0) } else { 0 };
    let (w_name, w_cmd) = if show_cmd {
        let rem = (tw - w_status - w_scope).max(160);
        let wn = (rem * 38 / 100).max(canvas.dp(110.0));
        (wn, (rem - wn).max(60))
    } else {
        ((tw - w_status - w_scope).max(canvas.dp(110.0)), 0)
    };

    canvas.draw_text("Nome", Rect::new(tx + canvas.dp(6.0), ch_y, (w_name - canvas.dp(8.0)).max(20), ch_h), pal.text_secondary, FontKind::UiSemibold, 11.5, TextAlign::Left);
    canvas.draw_text("Status", Rect::new(tx + w_name, ch_y, w_status, ch_h), pal.text_secondary, FontKind::UiSemibold, 11.5, TextAlign::Left);
    if show_scope {
        canvas.draw_text("Origem", Rect::new(tx + w_name + w_status, ch_y, w_scope, ch_h), pal.text_secondary, FontKind::UiSemibold, 11.5, TextAlign::Left);
    }
    if show_cmd {
        canvas.draw_text("Comando", Rect::new(tx + w_name + w_status + w_scope, ch_y, w_cmd, ch_h), pal.text_secondary, FontKind::UiSemibold, 11.5, TextAlign::Left);
    }

    let body_y = ch_y + ch_h;
    canvas.fill_rect(Rect::new(area.x + 1, body_y, area.w - 2, 1), pal.divider);

    let q = ui.search_text.trim().to_ascii_lowercase();
    let list: Vec<(usize, _)> = engine
        .snapshot
        .startup_apps
        .iter()
        .enumerate()
        .filter(|(_, e)| q.is_empty() || e.name.to_ascii_lowercase().contains(&q) || e.command.to_ascii_lowercase().contains(&q))
        .collect();

    let body = Rect::new(area.x, body_y + 1, area.w - scroll_w, (area.bottom() - body_y - 1).max(0));
    let row_h = canvas.dp(32.0);
    render_scrollbar(canvas, ui, pal, Rect::new(area.right() - scroll_w, body.y, scroll_w, body.h), list.len() as i32 * row_h, body.h);

    let first = (ui.scroll_y / row_h).max(0) as usize;
    let last = (first + (body.h / row_h + 2) as usize).min(list.len());
    let prev = canvas.set_clip(body);
    for vis in first..last {
        let (orig_idx, e) = list[vis];
        let ry = body.y + vis as i32 * row_h - ui.scroll_y;
        let rr = Rect::new(tx, ry, tw, row_h);
        let sel = ui.selected_startup_idx == Some(orig_idx);
        if sel {
            canvas.fill_rect(rr, pal.row_selected);
        } else if ui.is_hovered(rr) && body.contains(ui.hover_x, ui.hover_y) {
            canvas.fill_rect(rr, pal.row_hover);
        }
        canvas.draw_text(&e.name, Rect::new(tx + canvas.dp(6.0), ry, (w_name - canvas.dp(10.0)).max(20), row_h), pal.text_primary, FontKind::UiSemibold, 12.0, TextAlign::Left);
        canvas.draw_text(
            if e.enabled { "Habilitado" } else { "Desabilitado" },
            Rect::new(tx + w_name, ry, w_status - canvas.dp(6.0), row_h),
            if e.enabled { pal.accent } else { pal.text_muted },
            FontKind::UiSemibold,
            12.0,
            TextAlign::Left,
        );
        if show_scope {
            canvas.draw_text(e.scope, Rect::new(tx + w_name + w_status, ry, w_scope - canvas.dp(6.0), row_h), pal.text_secondary, FontKind::UiRegular, 11.5, TextAlign::Left);
        }
        if show_cmd {
            canvas.draw_text(&e.command, Rect::new(tx + w_name + w_status + w_scope, ry, (w_cmd - canvas.dp(8.0)).max(20), row_h), pal.text_muted, FontKind::UiRegular, 11.0, TextAlign::Left);
        }
        ui.add_hit(rr.intersect(body), UiAction::SelectStartupIdx(orig_idx), None);
    }
    canvas.restore_clip(prev);
}

// ============================================================================
// 3. Usuários
// ============================================================================

pub fn render_users_tab(
    canvas: &mut Canvas,
    ui: &mut UiState,
    engine: &TelemetryEngine,
    pal: &Palette,
    area: Rect,
) {
    let hdr = draw_page_header_bounded(canvas, pal, area, "Usuários", area.right() - canvas.dp(12.0));
    let scroll_w = canvas.dp(12.0);
    let tx = area.x + canvas.dp(14.0);
    let tw = (area.w - canvas.dp(16.0) - scroll_w).max(160);
    let dp_w = tw as f32 / canvas.scale();
    let ch_y = hdr.bottom() + 1;
    let ch_h = canvas.dp(34.0);

    let show_net = dp_w >= 580.0;
    let show_disk = dp_w >= 500.0;
    let show_proc = dp_w >= 430.0;

    let w_proc = if show_proc { canvas.dp(74.0) } else { 0 };
    let w_cpu = canvas.dp(68.0);
    let w_mem = canvas.dp(96.0);
    let w_disk = if show_disk { canvas.dp(80.0) } else { 0 };
    let w_net = if show_net { canvas.dp(80.0) } else { 0 };
    let w_gpu = canvas.dp(66.0);
    let w_user = (tw - w_proc - w_cpu - w_mem - w_disk - w_net - w_gpu).max(canvas.dp(90.0));

    let mut x = tx;
    let x_user = x;
    canvas.draw_text("Usuário", Rect::new(x + canvas.dp(4.0), ch_y, (w_user - canvas.dp(8.0)).max(20), ch_h), pal.text_secondary, FontKind::UiSemibold, 11.5, TextAlign::Left);
    x += w_user;
    let x_proc = x;
    if show_proc {
        canvas.draw_text("Processos", Rect::new(x, ch_y, w_proc - canvas.dp(6.0), ch_h), pal.text_secondary, FontKind::UiSemibold, 11.5, TextAlign::Right);
        x += w_proc;
    }
    let x_cpu = x;
    canvas.draw_text("CPU", Rect::new(x, ch_y, w_cpu - canvas.dp(6.0), ch_h), pal.text_secondary, FontKind::UiSemibold, 11.5, TextAlign::Right);
    x += w_cpu;
    let x_mem = x;
    canvas.draw_text("Memória", Rect::new(x, ch_y, w_mem - canvas.dp(6.0), ch_h), pal.text_secondary, FontKind::UiSemibold, 11.5, TextAlign::Right);
    x += w_mem;
    let x_disk = x;
    if show_disk {
        canvas.draw_text("Disco", Rect::new(x, ch_y, w_disk - canvas.dp(6.0), ch_h), pal.text_secondary, FontKind::UiSemibold, 11.5, TextAlign::Right);
        x += w_disk;
    }
    let x_net = x;
    if show_net {
        canvas.draw_text("Rede", Rect::new(x, ch_y, w_net - canvas.dp(6.0), ch_h), pal.text_secondary, FontKind::UiSemibold, 11.5, TextAlign::Right);
        x += w_net;
    }
    let x_gpu = x;
    canvas.draw_text("GPU", Rect::new(x, ch_y, w_gpu - canvas.dp(6.0), ch_h), pal.text_secondary, FontKind::UiSemibold, 11.5, TextAlign::Right);

    let body_y = ch_y + ch_h;
    canvas.fill_rect(Rect::new(area.x + 1, body_y, area.w - 2, 1), pal.divider);

    let q = ui.search_text.trim().to_ascii_lowercase();
    let users: Vec<_> = engine
        .snapshot
        .users
        .iter()
        .filter(|u| q.is_empty() || u.user_name.to_ascii_lowercase().contains(&q))
        .collect();

    let body = Rect::new(area.x, body_y + 1, area.w - scroll_w, (area.bottom() - body_y - 1).max(0));
    let row_h = canvas.dp(42.0);
    render_scrollbar(canvas, ui, pal, Rect::new(area.right() - scroll_w, body.y, scroll_w, body.h), users.len() as i32 * row_h, body.h);

    let icache = engine.icon_cache();
    let prev = canvas.set_clip(body);
    for (i, u) in users.iter().enumerate() {
        let ry = body.y + i as i32 * row_h - ui.scroll_y;
        if ry + row_h < body.y || ry > body.bottom() {
            continue;
        }
        let av_sz = canvas.dp(26.0);
        let av_r = Rect::new(x_user + canvas.dp(4.0), ry + (row_h - av_sz) / 2, av_sz, av_sz);
        if let Some(px) = icache.get_user_avatar(&u.user_name, &u.user_sid) {
            canvas.blit_bgra_circle(av_r, IconCache::AVATAR_SIZE, IconCache::AVATAR_SIZE, px);
        } else {
            let u_low = u.user_name.to_ascii_lowercase();
            let is_system = u_low == "sistema" || u_low.starts_with("sessão ");
            let bg = if is_system {
                pal.control_active
            } else {
                pal.accent.with_alpha(60)
            };
            canvas.fill_circle(
                av_r.x as f32 + av_r.w as f32 * 0.5,
                av_r.y as f32 + av_r.h as f32 * 0.5,
                av_sz as f32 * 0.5,
                bg,
            );
            if u_low == "sistema" {
                canvas.draw_text(IC_SHIELD, av_r, pal.text_secondary, FontKind::FluentIcon, 12.0, TextAlign::Center);
            } else if u_low.starts_with("sessão ") || u.user_name.is_empty() {
                canvas.draw_text(IC_USERS, av_r, pal.text_secondary, FontKind::FluentIcon, 12.0, TextAlign::Center);
            } else {
                let ch = u.user_name.chars().next().unwrap_or('U').to_uppercase().to_string();
                canvas.draw_text(&ch, av_r, pal.text_primary, FontKind::UiSemibold, 12.0, TextAlign::Center);
            }
        }
        let label = if u.user_name == format!("Sessão {}", u.session_id) {
            format!("Sessão {} (Sistema / protegidos)", u.session_id)
        } else {
            format!("{} (Sessão {})", u.user_name, u.session_id)
        };
        let label_x = av_r.right() + canvas.dp(10.0);
        canvas.draw_text(
            &label,
            Rect::new(label_x, ry, (w_user - av_sz - canvas.dp(18.0)).max(20), row_h),
            pal.text_primary,
            FontKind::UiSemibold,
            12.5,
            TextAlign::Left,
        );
        if show_proc {
            canvas.draw_text(&u.process_count.to_string(), Rect::new(x_proc, ry, w_proc - canvas.dp(6.0), row_h), pal.text_secondary, FontKind::UiRegular, 12.0, TextAlign::Right);
        }
        canvas.draw_text(&fmt_pct_cell(u.cpu_pct), Rect::new(x_cpu, ry, w_cpu - canvas.dp(6.0), row_h), pal.text_primary, FontKind::UiRegular, 12.0, TextAlign::Right);
        canvas.draw_text(&fmt_mem_mb(u.mem_bytes), Rect::new(x_mem, ry, w_mem - canvas.dp(6.0), row_h), pal.text_primary, FontKind::UiRegular, 12.0, TextAlign::Right);
        if show_disk {
            canvas.draw_text(&fmt_disk_mbs(u.disk_bps), Rect::new(x_disk, ry, w_disk - canvas.dp(6.0), row_h), pal.text_primary, FontKind::UiRegular, 12.0, TextAlign::Right);
        }
        if show_net {
            canvas.draw_text(&fmt_net_mbps_cell(u.net_bps), Rect::new(x_net, ry, w_net - canvas.dp(6.0), row_h), pal.text_primary, FontKind::UiRegular, 12.0, TextAlign::Right);
        }
        canvas.draw_text(&fmt_pct_cell(u.gpu_pct), Rect::new(x_gpu, ry, w_gpu - canvas.dp(6.0), row_h), pal.text_primary, FontKind::UiRegular, 12.0, TextAlign::Right);
        canvas.fill_rect(Rect::new(tx, ry + row_h - 1, tw, 1), pal.divider);
    }
    canvas.restore_clip(prev);
}

// ============================================================================
// 4. Detalhes (flat sortable PID table)
// ============================================================================

pub fn render_details_tab(
    canvas: &mut Canvas,
    ui: &mut UiState,
    engine: &TelemetryEngine,
    pal: &Palette,
    area: Rect,
) {
    let hdr_h = canvas.dp(52.0);
    let bh = canvas.dp(30.0);
    let by = area.y + (hdr_h - bh) / 2;
    let has_sel = ui.selected_detail_pid.is_some();
    let compact = area.w < canvas.dp(580.0);
    let mut rx = area.right() - canvas.dp(14.0);

    let ew = if compact { canvas.dp(34.0) } else { canvas.dp(122.0) };
    rx -= ew;
    let end_r = Rect::new(rx, by, ew, bh);
    rx -= canvas.dp(6.0);

    let lw = if compact { canvas.dp(34.0) } else { canvas.dp(138.0) };
    rx -= lw;
    let eff_r = Rect::new(rx, by, lw, bh);
    rx -= canvas.dp(6.0);

    let rw = if compact { canvas.dp(34.0) } else { canvas.dp(146.0) };
    rx -= rw;
    let run_r = Rect::new(rx, by, rw, bh);

    let hdr = draw_page_header_bounded(canvas, pal, area, "Detalhes", run_r.x);
    draw_action_pill_clipped(canvas, ui, pal, end_r, None, IC_END_TASK, if compact { "" } else { "Finalizar tarefa" }, has_sel, false, UiAction::EndSelectedTask, Some("Finalizar processo selecionado (Del)"));
    draw_action_pill_clipped(canvas, ui, pal, eff_r, None, IC_LEAF, if compact { "" } else { "Modo eficiência" }, has_sel, false, UiAction::ToggleSelectedEfficiency, Some("Ativar / desativar Modo de eficiência"));
    draw_action_pill_clipped(canvas, ui, pal, run_r, None, IC_RUN_TASK, if compact { "" } else { "Executar nova tarefa" }, true, false, UiAction::OpenRunDialog, Some("Executar nova tarefa (Ctrl+N)"));

    let scroll_w = canvas.dp(12.0);
    let tx = area.x + canvas.dp(10.0);
    let tw = (area.w - canvas.dp(12.0) - scroll_w).max(160);
    let ch_y = hdr.bottom() + 1;
    let ch_h = canvas.dp(32.0);

    let show_extra = tw >= canvas.dp(660.0);
    let w_pid = canvas.dp(60.0);
    let w_cpu = canvas.dp(62.0);
    let w_mem = canvas.dp(92.0);
    let w_thr = if show_extra { canvas.dp(64.0) } else { 0 };
    let w_prio = if show_extra { canvas.dp(112.0) } else { 0 };
    let w_user = if show_extra { canvas.dp(104.0) } else { 0 };
    let w_name = (tw - w_pid - w_cpu - w_mem - w_thr - w_prio - w_user).max(canvas.dp(110.0));

    let draw_hdr_col = |canvas: &mut Canvas, ui: &mut UiState, col: DetailsSortCol, label: &str, cx: i32, cw: i32, align: TextAlign| {
        let cr = Rect::new(cx, ch_y, cw, ch_h);
        if ui.is_hovered(cr) {
            canvas.fill_rect(cr, pal.control_hover.with_alpha(120));
        }
        let text_r = match align {
            TextAlign::Left => Rect::new(cx + canvas.dp(6.0), ch_y, (cw - canvas.dp(12.0)).max(10), ch_h),
            _ => Rect::new(cx + canvas.dp(4.0), ch_y, (cw - canvas.dp(12.0)).max(10), ch_h),
        };
        let suffix = if ui.details_sort_col == col {
            if ui.details_sort_desc { " ▼" } else { " ▲" }
        } else {
            ""
        };
        let full_lbl = if suffix.is_empty() {
            label.to_string()
        } else {
            format!("{}{}", label, suffix)
        };
        canvas.draw_text(&full_lbl, text_r, if ui.details_sort_col == col { pal.text_primary } else { pal.text_secondary }, FontKind::UiSemibold, 11.5, align);
        ui.add_hit(cr, UiAction::SortDetailsBy(col), None);
    };

    let _ = (IC_CHEVRON_DOWN, IC_CHEVRON_UP);
    let mut x = tx;
    draw_hdr_col(canvas, ui, DetailsSortCol::Name, "Nome", x, w_name, TextAlign::Left);
    x += w_name;
    draw_hdr_col(canvas, ui, DetailsSortCol::Pid, "PID", x, w_pid, TextAlign::Right);
    x += w_pid;
    if show_extra {
        draw_hdr_col(canvas, ui, DetailsSortCol::User, "Usuário", x, w_user, TextAlign::Left);
        x += w_user;
    }
    draw_hdr_col(canvas, ui, DetailsSortCol::Cpu, "CPU", x, w_cpu, TextAlign::Right);
    x += w_cpu;
    draw_hdr_col(canvas, ui, DetailsSortCol::Memory, "Memória", x, w_mem, TextAlign::Right);
    x += w_mem;
    if show_extra {
        draw_hdr_col(canvas, ui, DetailsSortCol::Threads, "Threads", x, w_thr, TextAlign::Right);
        x += w_thr;
        draw_hdr_col(canvas, ui, DetailsSortCol::Priority, "Prioridade", x, w_prio, TextAlign::Left);
    }

    let body_y = ch_y + ch_h;
    canvas.fill_rect(Rect::new(area.x + 1, body_y, area.w - 2, 1), pal.divider);

    let q = ui.search_text.trim().to_ascii_lowercase();
    let mut list: Vec<_> = engine
        .snapshot
        .processes
        .iter()
        .filter(|p| {
            q.is_empty()
                || p.exe_name.to_ascii_lowercase().contains(&q)
                || p.display_name.to_ascii_lowercase().contains(&q)
                || p.pid.to_string().contains(&q)
        })
        .collect();
    let scol = ui.details_sort_col;
    let sdesc = ui.details_sort_desc;
    list.sort_by(|a, b| {
        let ord = match scol {
            DetailsSortCol::Name => a.exe_name.to_ascii_lowercase().cmp(&b.exe_name.to_ascii_lowercase()),
            DetailsSortCol::Pid => a.pid.cmp(&b.pid),
            DetailsSortCol::User => a.user_name.to_ascii_lowercase().cmp(&b.user_name.to_ascii_lowercase()),
            DetailsSortCol::Cpu => a.cpu_pct.total_cmp(&b.cpu_pct),
            DetailsSortCol::Memory => a.mem_private_ws.cmp(&b.mem_private_ws),
            DetailsSortCol::Threads => a.threads.cmp(&b.threads),
            DetailsSortCol::Priority => a.base_priority.cmp(&b.base_priority),
        };
        let ord = if sdesc { ord.reverse() } else { ord };
        ord.then_with(|| a.pid.cmp(&b.pid))
    });

    let body = Rect::new(area.x, body_y + 1, area.w - scroll_w, (area.bottom() - body_y - 1).max(0));
    let row_h = canvas.dp(28.0);
    if ui.pending_scroll_to_selected {
        ui.pending_scroll_to_selected = false;
        if let Some(target_pid) = ui.selected_detail_pid {
            if let Some(pos) = list.iter().position(|p| p.pid == target_pid) {
                let target_y = pos as i32 * row_h - (body.h / 2) + (row_h / 2);
                ui.scroll_y = target_y.max(0);
            }
        }
    }
    render_scrollbar(canvas, ui, pal, Rect::new(area.right() - scroll_w, body.y, scroll_w, body.h), list.len() as i32 * row_h, body.h);

    let first = (ui.scroll_y / row_h).max(0) as usize;
    let last = (first + (body.h / row_h + 2) as usize).min(list.len());
    let icache = engine.icon_cache();
    let prev = canvas.set_clip(body);
    for idx in first..last {
        let p = list[idx];
        let ry = body.y + idx as i32 * row_h - ui.scroll_y;
        let rr = Rect::new(tx, ry, tw, row_h);
        let sel = ui.selected_detail_pid == Some(p.pid);
        if sel {
            canvas.fill_rect(rr, pal.row_selected);
        } else if ui.is_hovered(rr) && body.contains(ui.hover_x, ui.hover_y) {
            canvas.fill_rect(rr, pal.row_hover);
        }
        let ico_sz = canvas.dp(15.0);
        let ir = Rect::new(tx + canvas.dp(6.0), ry + (row_h - ico_sz) / 2, ico_sz, ico_sz);
        if let Some(px) = icache.get_or_default(&p.icon_key) {
            canvas.blit_bgra_icon(ir, IconCache::SIZE, IconCache::SIZE, px);
        } else {
            draw_default_proc_icon(canvas, ir, pal);
        }
        let mut x = tx;
        let name_col = if p.suspended { pal.text_muted } else { pal.text_primary };
        let disp_exe = if p.suspended {
            format!("{} (Suspenso)", p.exe_name)
        } else {
            p.exe_name.clone()
        };
        canvas.draw_text(&disp_exe, Rect::new(ir.right() + canvas.dp(7.0), ry, (w_name - ico_sz - canvas.dp(18.0)).max(20), row_h), name_col, FontKind::UiRegular, 12.0, TextAlign::Left);
        x += w_name;
        canvas.draw_text(&p.pid.to_string(), Rect::new(x, ry, w_pid - canvas.dp(8.0), row_h), pal.text_secondary, FontKind::UiRegular, 12.0, TextAlign::Right);
        x += w_pid;
        if show_extra {
            let u = if p.user_name.is_empty() { "SISTEMA" } else { &p.user_name };
            canvas.draw_text(u, Rect::new(x + canvas.dp(6.0), ry, w_user - canvas.dp(8.0), row_h), pal.text_secondary, FontKind::UiRegular, 11.5, TextAlign::Left);
            x += w_user;
        }
        canvas.draw_text(&fmt_pct_cell(p.cpu_pct), Rect::new(x, ry, w_cpu - canvas.dp(8.0), row_h), pal.text_primary, FontKind::UiRegular, 12.0, TextAlign::Right);
        x += w_cpu;
        canvas.draw_text(&fmt_mem_mb(p.mem_private_ws), Rect::new(x, ry, w_mem - canvas.dp(8.0), row_h), pal.text_primary, FontKind::UiRegular, 12.0, TextAlign::Right);
        x += w_mem;
        if show_extra {
            canvas.draw_text(&p.threads.to_string(), Rect::new(x, ry, w_thr - canvas.dp(8.0), row_h), pal.text_secondary, FontKind::UiRegular, 11.5, TextAlign::Right);
            x += w_thr;
            canvas.draw_text(PriorityLevel::label_pt(p.priority_class), Rect::new(x + canvas.dp(6.0), ry, w_prio - canvas.dp(8.0), row_h), pal.text_secondary, FontKind::UiRegular, 11.5, TextAlign::Left);
        }
        ui.add_hit(rr.intersect(body), UiAction::SelectDetailPid(p.pid), None);
    }
    canvas.restore_clip(prev);
}

// ============================================================================
// 5. Serviços
// ============================================================================

pub fn render_services_tab(
    canvas: &mut Canvas,
    ui: &mut UiState,
    engine: &TelemetryEngine,
    pal: &Palette,
    area: Rect,
) {
    let hdr_h = canvas.dp(52.0);
    let bh = canvas.dp(30.0);
    let by = area.y + (hdr_h - bh) / 2;
    let compact = area.w < canvas.dp(460.0);
    let mut rx = area.right() - canvas.dp(14.0);

    let sel_svc = ui
        .selected_service_idx
        .and_then(|i| engine.snapshot.services.get(i));

    let ref_w = canvas.dp(34.0);
    rx -= ref_w;
    let ref_r = Rect::new(rx, by, ref_w, bh);
    rx -= canvas.dp(6.0);

    let svc_name = sel_svc.map(|s| s.name.clone()).unwrap_or_default();
    let stop_w = if compact { canvas.dp(34.0) } else { canvas.dp(82.0) };
    rx -= stop_w;
    let stop_r = Rect::new(rx, by, stop_w, bh);
    rx -= canvas.dp(6.0);

    let start_w = if compact { canvas.dp(34.0) } else { canvas.dp(86.0) };
    rx -= start_w;
    let start_r = Rect::new(rx, by, start_w, bh);

    let hdr = draw_page_header_bounded(canvas, pal, area, "Serviços", start_r.x);
    draw_action_pill_clipped(canvas, ui, pal, ref_r, None, IC_REFRESH, "", true, false, UiAction::RefreshServices, Some("Atualizar serviços"));
    draw_action_pill_clipped(canvas, ui, pal, stop_r, None, IC_STOP, if compact { "" } else { "Parar" }, sel_svc.is_some_and(|s| s.is_running()), false, UiAction::ControlService(svc_name.clone(), "stop"), Some("Parar serviço"));
    draw_action_pill_clipped(canvas, ui, pal, start_r, None, IC_PLAY, if compact { "" } else { "Iniciar" }, sel_svc.is_some_and(|s| !s.is_running()), false, UiAction::ControlService(svc_name, "start"), Some("Iniciar serviço"));

    let scroll_w = canvas.dp(12.0);
    let tx = area.x + canvas.dp(12.0);
    let tw = (area.w - canvas.dp(14.0) - scroll_w).max(160);
    let dp_w = tw as f32 / canvas.scale();
    let ch_y = hdr.bottom() + 1;
    let ch_h = canvas.dp(32.0);

    let show_desc = dp_w >= 460.0;
    let w_pid = canvas.dp(62.0);
    let w_status = canvas.dp(98.0);
    let (w_name, w_desc) = if show_desc {
        let rem = (tw - w_pid - w_status).max(140);
        let wn = (rem * 36 / 100).max(canvas.dp(105.0));
        (wn, (rem - wn).max(60))
    } else {
        ((tw - w_pid - w_status).max(canvas.dp(105.0)), 0)
    };

    canvas.draw_text("Nome", Rect::new(tx + canvas.dp(6.0), ch_y, (w_name - canvas.dp(8.0)).max(20), ch_h), pal.text_secondary, FontKind::UiSemibold, 11.5, TextAlign::Left);
    canvas.draw_text("PID", Rect::new(tx + w_name, ch_y, w_pid - canvas.dp(8.0), ch_h), pal.text_secondary, FontKind::UiSemibold, 11.5, TextAlign::Right);
    if show_desc {
        canvas.draw_text("Descrição", Rect::new(tx + w_name + w_pid + canvas.dp(8.0), ch_y, (w_desc - canvas.dp(10.0)).max(20), ch_h), pal.text_secondary, FontKind::UiSemibold, 11.5, TextAlign::Left);
    }
    canvas.draw_text("Status", Rect::new(tx + w_name + w_pid + w_desc, ch_y, w_status, ch_h), pal.text_secondary, FontKind::UiSemibold, 11.5, TextAlign::Left);

    let body_y = ch_y + ch_h;
    canvas.fill_rect(Rect::new(area.x + 1, body_y, area.w - 2, 1), pal.divider);

    let q = ui.search_text.trim().to_ascii_lowercase();
    let list: Vec<(usize, _)> = engine
        .snapshot
        .services
        .iter()
        .enumerate()
        .filter(|(_, s)| {
            q.is_empty()
                || s.name.to_ascii_lowercase().contains(&q)
                || s.display_name.to_ascii_lowercase().contains(&q)
                || s.pid.to_string().contains(&q)
        })
        .collect();

    let body = Rect::new(area.x, body_y + 1, area.w - scroll_w, (area.bottom() - body_y - 1).max(0));
    let row_h = canvas.dp(28.0);
    render_scrollbar(canvas, ui, pal, Rect::new(area.right() - scroll_w, body.y, scroll_w, body.h), list.len() as i32 * row_h, body.h);

    let first = (ui.scroll_y / row_h).max(0) as usize;
    let last = (first + (body.h / row_h + 2) as usize).min(list.len());
    let prev = canvas.set_clip(body);
    for vis in first..last {
        let (orig_idx, s) = list[vis];
        let ry = body.y + vis as i32 * row_h - ui.scroll_y;
        let rr = Rect::new(tx, ry, tw, row_h);
        let sel = ui.selected_service_idx == Some(orig_idx);
        if sel {
            canvas.fill_rect(rr, pal.row_selected);
        } else if ui.is_hovered(rr) && body.contains(ui.hover_x, ui.hover_y) {
            canvas.fill_rect(rr, pal.row_hover);
        }
        canvas.draw_text(&s.name, Rect::new(tx + canvas.dp(6.0), ry, (w_name - canvas.dp(10.0)).max(20), row_h), pal.text_primary, FontKind::UiSemibold, 12.0, TextAlign::Left);
        let pid_s = if s.pid > 0 { s.pid.to_string() } else { String::new() };
        canvas.draw_text(&pid_s, Rect::new(tx + w_name, ry, w_pid - canvas.dp(8.0), row_h), pal.text_secondary, FontKind::UiRegular, 11.5, TextAlign::Right);
        if show_desc {
            canvas.draw_text(&s.display_name, Rect::new(tx + w_name + w_pid + canvas.dp(8.0), ry, (w_desc - canvas.dp(12.0)).max(20), row_h), pal.text_secondary, FontKind::UiRegular, 11.5, TextAlign::Left);
        }
        canvas.draw_text(
            s.state_label_pt(),
            Rect::new(tx + w_name + w_pid + w_desc, ry, w_status - canvas.dp(6.0), row_h),
            if s.is_running() { pal.accent } else { pal.text_muted },
            FontKind::UiSemibold,
            11.5,
            TextAlign::Left,
        );
        ui.add_hit(rr.intersect(body), UiAction::SelectServiceIdx(orig_idx), None);
    }
    canvas.restore_clip(prev);
}

// ============================================================================
// 5b. Conexões (Live TCP/UDP IPv4 + IPv6 via GetExtendedTcpTable/UdpTable)
// ============================================================================

pub fn render_connections_tab(
    canvas: &mut Canvas,
    ui: &mut UiState,
    engine: &TelemetryEngine,
    pal: &Palette,
    area: Rect,
) {
    let hdr_h = canvas.dp(52.0);
    let bh = canvas.dp(28.0);
    let by = area.y + (hdr_h - bh) / 2;
    let mut rx = area.right() - canvas.dp(14.0);
    let compact = area.w < canvas.dp(660.0);

    let ref_w = canvas.dp(32.0);
    rx -= ref_w;
    let ref_r = Rect::new(rx, by, ref_w, bh);
    rx -= canvas.dp(6.0);

    // Filter pills right-aligned in header when wide enough
    let filters: [(ConnFilter, &str, f32); 5] = [
        (ConnFilter::Listen, "LISTEN", 64.0),
        (ConnFilter::Established, "ESTABLISHED", 94.0),
        (ConnFilter::Udp, "UDP", 48.0),
        (ConnFilter::Tcp, "TCP", 48.0),
        (ConnFilter::All, "Todas", 56.0),
    ];
    let mut filter_rects: Vec<(Rect, ConnFilter, &str)> = Vec::new();
    if !compact {
        for (f, lbl, dp_w) in filters {
            let fw = canvas.dp(dp_w);
            if rx - fw > area.x + canvas.dp(145.0) {
                rx -= fw;
                filter_rects.push((Rect::new(rx, by, fw, bh), f, lbl));
                rx -= canvas.dp(4.0);
            }
        }
    }

    let hdr = draw_page_header_bounded(canvas, pal, area, "Conexões", rx);
    draw_action_pill_clipped(
        canvas,
        ui,
        pal,
        ref_r,
        None,
        IC_REFRESH,
        "",
        true,
        false,
        UiAction::RefreshConnections,
        Some("Atualizar conexões TCP/UDP"),
    );
    for (fr, f, lbl) in filter_rects {
        draw_action_pill_clipped(
            canvas,
            ui,
            pal,
            fr,
            None,
            "",
            lbl,
            true,
            ui.conn_filter == f,
            UiAction::SetConnFilter(f),
            None,
        );
    }

    // Compact filter bar below header on narrow windows (< 660dp) so ALL filters stay usable!
    let mut table_top = hdr.bottom() + 1;
    if compact {
        let sub_h = canvas.dp(32.0);
        let f_bh = canvas.dp(24.0);
        let f_by = table_top + (sub_h - f_bh) / 2;
        let mut fx = area.x + canvas.dp(10.0);
        let gap_f = canvas.dp(4.0);
        for (f, lbl, dp_w) in [
            (ConnFilter::All, "Todas", 52.0),
            (ConnFilter::Tcp, "TCP", 44.0),
            (ConnFilter::Udp, "UDP", 44.0),
            (ConnFilter::Established, "ESTAB", 58.0),
            (ConnFilter::Listen, "LISTEN", 58.0),
        ] {
            let fw = canvas.dp(dp_w);
            if fx + fw <= area.right() - canvas.dp(8.0) {
                draw_action_pill_clipped(
                    canvas,
                    ui,
                    pal,
                    Rect::new(fx, f_by, fw, f_bh),
                    None,
                    "",
                    lbl,
                    true,
                    ui.conn_filter == f,
                    UiAction::SetConnFilter(f),
                    None,
                );
                fx += fw + gap_f;
            }
        }
        table_top += sub_h;
        canvas.fill_rect(Rect::new(area.x + 1, table_top, area.w - 2, 1), pal.divider);
        table_top += 1;
    }

    let scroll_w = canvas.dp(12.0);
    let tx = area.x + canvas.dp(10.0);
    let tw = (area.w - canvas.dp(12.0) - scroll_w).max(160);
    let dp_w = tw as f32 / canvas.scale();
    let ch_y = table_top;
    let ch_h = canvas.dp(32.0);

    let show_local = dp_w >= 560.0;
    let show_pid = dp_w >= 430.0;
    let w_pid = if show_pid { canvas.dp(56.0) } else { 0 };
    let w_proto = canvas.dp(58.0);
    let w_state = canvas.dp(96.0);
    let rem = (tw - w_pid - w_proto - w_state).max(150);
    let (w_proc, w_local, w_remote) = if show_local {
        let wp = (rem * 30 / 100).max(canvas.dp(115.0));
        let wl = (rem * 34 / 100).max(canvas.dp(110.0));
        let wr = (rem - wp - wl).max(canvas.dp(100.0));
        (wp, wl, wr)
    } else {
        let wp = (rem * 46 / 100).max(canvas.dp(100.0));
        (wp, 0, (rem - wp).max(canvas.dp(80.0)))
    };

    let draw_ch = |canvas: &mut Canvas, ui: &mut UiState, col: ConnSortCol, label: &str, cx: i32, cw: i32, align: TextAlign| {
        let cr = Rect::new(cx, ch_y, cw, ch_h);
        if ui.is_hovered(cr) {
            canvas.fill_rect(cr, pal.control_hover.with_alpha(120));
        }
        let suffix = if ui.conn_sort_col == col {
            if ui.conn_sort_desc { " ▼" } else { " ▲" }
        } else {
            ""
        };
        let full_lbl = if suffix.is_empty() { label.to_string() } else { format!("{}{}", label, suffix) };
        let tr = Rect::new(cx + canvas.dp(6.0), ch_y, (cw - canvas.dp(12.0)).max(8), ch_h);
        canvas.draw_text(&full_lbl, tr, if ui.conn_sort_col == col { pal.text_primary } else { pal.text_secondary }, FontKind::UiSemibold, 11.5, align);
        ui.add_hit(cr, UiAction::SortConnBy(col), None);
    };

    let mut x = tx;
    let x_proc = x;
    draw_ch(canvas, ui, ConnSortCol::Process, "Processo", x, w_proc, TextAlign::Left);
    x += w_proc;
    let x_pid = x;
    if show_pid {
        draw_ch(canvas, ui, ConnSortCol::Pid, "PID", x, w_pid, TextAlign::Right);
        x += w_pid;
    }
    let x_proto = x;
    draw_ch(canvas, ui, ConnSortCol::Protocol, "Proto", x, w_proto, TextAlign::Left);
    x += w_proto;
    let x_local = x;
    if show_local {
        draw_ch(canvas, ui, ConnSortCol::Local, "Endereço local", x, w_local, TextAlign::Left);
        x += w_local;
    }
    let x_remote = x;
    draw_ch(canvas, ui, ConnSortCol::Remote, "Endereço remoto", x, w_remote, TextAlign::Left);
    x += w_remote;
    let x_state = x;
    draw_ch(canvas, ui, ConnSortCol::State, "Estado", x, w_state, TextAlign::Left);

    let body_y = ch_y + ch_h;
    canvas.fill_rect(Rect::new(area.x + 1, body_y, area.w - 2, 1), pal.divider);

    let q = ui.search_text.trim().to_ascii_lowercase();
    let mut list: Vec<(usize, _)> = engine
        .snapshot
        .connections
        .iter()
        .enumerate()
        .filter(|(_, c)| {
            let f_ok = match ui.conn_filter {
                ConnFilter::All => true,
                ConnFilter::Tcp => c.is_tcp,
                ConnFilter::Udp => !c.is_tcp,
                ConnFilter::Established => c.raw_state == 5,
                ConnFilter::Listen => c.raw_state == 2,
            };
            if !f_ok {
                return false;
            }
            if q.is_empty() {
                return true;
            }
            c.process_name.to_ascii_lowercase().contains(&q)
                || c.exe_name.to_ascii_lowercase().contains(&q)
                || c.pid.to_string().contains(&q)
                || c.protocol.to_ascii_lowercase().contains(&q)
                || c.local_addr.contains(&q)
                || c.local_port.to_string().contains(&q)
                || c.remote_addr.contains(&q)
                || c.remote_port.to_string().contains(&q)
                || c.state.to_ascii_lowercase().contains(&q)
        })
        .collect();

    let scol = ui.conn_sort_col;
    let sdesc = ui.conn_sort_desc;
    list.sort_by(|(_, a), (_, b)| {
        let ord = match scol {
            ConnSortCol::Process => a.process_name.to_ascii_lowercase().cmp(&b.process_name.to_ascii_lowercase()),
            ConnSortCol::Pid => a.pid.cmp(&b.pid),
            ConnSortCol::Protocol => a.protocol.cmp(b.protocol),
            ConnSortCol::Local => a.local_addr.cmp(&b.local_addr).then_with(|| a.local_port.cmp(&b.local_port)),
            ConnSortCol::Remote => a.remote_addr.cmp(&b.remote_addr).then_with(|| a.remote_port.cmp(&b.remote_port)),
            ConnSortCol::State => {
                let rank = |s: u32| match s { 5 => 0, 2 => 1, 3 | 4 => 2, 0 => 4, _ => 3 };
                rank(a.raw_state).cmp(&rank(b.raw_state))
            }
        };
        let ord = if sdesc { ord.reverse() } else { ord };
        ord.then_with(|| a.pid.cmp(&b.pid)).then_with(|| a.local_port.cmp(&b.local_port))
    });

    let body = Rect::new(area.x, body_y + 1, area.w - scroll_w, (area.bottom() - body_y - 1).max(0));
    let row_h = canvas.dp(28.0);
    render_scrollbar(canvas, ui, pal, Rect::new(area.right() - scroll_w, body.y, scroll_w, body.h), list.len() as i32 * row_h, body.h);

    if list.is_empty() {
        canvas.draw_text(
            "Nenhuma conexão encontrada para o filtro atual.",
            body,
            pal.text_muted,
            FontKind::UiRegular,
            12.5,
            TextAlign::Center,
        );
        return;
    }

    let first = (ui.scroll_y / row_h).max(0) as usize;
    let last = (first + (body.h / row_h + 2) as usize).min(list.len());
    let icache = engine.icon_cache();
    let prev = canvas.set_clip(body);
    for vis in first..last {
        let (_, c) = list[vis];
        let ry = body.y + vis as i32 * row_h - ui.scroll_y;
        let rr = Rect::new(tx, ry, tw, row_h);
        let ckey = c.identity_key();
        let sel = ui.selected_conn.as_ref() == Some(&ckey);
        if sel {
            canvas.fill_rect(rr, pal.row_selected);
        } else if ui.is_hovered(rr) && body.contains(ui.hover_x, ui.hover_y) {
            canvas.fill_rect(rr, pal.row_hover);
        }

        let ico_sz = canvas.dp(15.0);
        let ir = Rect::new(x_proc + canvas.dp(6.0), ry + (row_h - ico_sz) / 2, ico_sz, ico_sz);
        if let Some(px) = icache.get_or_default(&c.icon_key) {
            canvas.blit_bgra_icon(ir, IconCache::SIZE, IconCache::SIZE, px);
        } else {
            draw_default_proc_icon(canvas, ir, pal);
        }
        canvas.draw_text(&c.process_name, Rect::new(ir.right() + canvas.dp(7.0), ry, (w_proc - ico_sz - canvas.dp(16.0)).max(20), row_h), pal.text_primary, FontKind::UiRegular, 12.0, TextAlign::Left);
        if show_pid {
            canvas.draw_text(&c.pid.to_string(), Rect::new(x_pid, ry, w_pid - canvas.dp(8.0), row_h), pal.text_secondary, FontKind::UiRegular, 11.5, TextAlign::Right);
        }
        let proto_col = if c.is_tcp { pal.graph_cpu } else { pal.graph_net };
        canvas.draw_text(c.protocol, Rect::new(x_proto + canvas.dp(6.0), ry, w_proto - canvas.dp(8.0), row_h), proto_col, FontKind::UiSemibold, 11.0, TextAlign::Left);
        if show_local {
            canvas.draw_text(&c.local_endpoint(), Rect::new(x_local + canvas.dp(6.0), ry, (w_local - canvas.dp(10.0)).max(20), row_h), pal.text_secondary, FontKind::UiRegular, 11.5, TextAlign::Left);
        }
        canvas.draw_text(&c.remote_endpoint(), Rect::new(x_remote + canvas.dp(6.0), ry, (w_remote - canvas.dp(10.0)).max(20), row_h), pal.text_primary, FontKind::UiRegular, 11.5, TextAlign::Left);
        let st_col = match c.raw_state {
            5 => pal.accent,
            2 => pal.graph_cpu,
            8 | 11 => Color::rgb(252, 185, 65),
            _ => pal.text_muted,
        };
        canvas.draw_text(c.state, Rect::new(x_state + canvas.dp(6.0), ry, w_state - canvas.dp(8.0), row_h), st_col, FontKind::UiSemibold, 11.0, TextAlign::Left);

        ui.add_hit(rr.intersect(body), UiAction::SelectConn(ckey), None);
    }
    canvas.restore_clip(prev);
}

// ============================================================================
// 6. Configurações (fully responsive wrapping cards & clipped scroll hitboxes!)
// ============================================================================

/// Helper to compute how many wrapped rows a sequence of fixed-width pills takes inside `avail_w`.
fn count_wrapped_rows(widths: &[i32], gap: i32, avail_w: i32) -> i32 {
    let mut rows = 1;
    let mut x = 0;
    for &w in widths {
        if x > 0 && x + w > avail_w {
            rows += 1;
            x = w + gap;
        } else {
            x += w + gap;
        }
    }
    rows
}

pub fn render_settings_tab(
    canvas: &mut Canvas,
    ui: &mut UiState,
    cfg: &AppConfig,
    engine: &TelemetryEngine,
    pal: &Palette,
    area: Rect,
) {
    let hdr = draw_page_header_bounded(canvas, pal, area, "Configurações", area.right() - canvas.dp(12.0));
    let scroll_w = canvas.dp(12.0);
    let body = Rect::new(area.x, hdr.bottom() + 1, area.w - scroll_w, (area.bottom() - hdr.bottom() - 1).max(0));

    let pad = canvas.dp(18.0);
    let cw = (body.w - pad * 2).min(canvas.dp(820.0)).max(canvas.dp(240.0));
    let inner_pad = canvas.dp(16.0);
    let inner_w = (cw - inner_pad * 2).max(160);
    let gap = canvas.dp(10.0);
    let bgap = canvas.dp(6.0);
    let bh = canvas.dp(30.0);
    let bh_sm = canvas.dp(28.0);

    // Precompute dynamic card heights so wrapped button rows NEVER collide or overflow at ANY width!
    // Card 0: Built-in Task Manager Replacement
    let narrow_card = inner_w < canvas.dp(360.0);
    let tm_ws = [
        canvas.dp(if narrow_card { 276.0 } else { 352.0 }).min(inner_w),
        canvas.dp(234.0).min(inner_w),
        canvas.dp(250.0).min(inner_w),
    ];
    let tm_rows = count_wrapped_rows(&tm_ws, bgap, inner_w);
    let c0_h = canvas.dp(74.0) + tm_rows * (bh + bgap) + canvas.dp(12.0);

    // Card 1: Aparência
    let theme_bw = canvas.dp(104.0).min((inner_w - bgap * 2) / 3).max(canvas.dp(86.0));
    let theme_rows = count_wrapped_rows(&[theme_bw; 3], bgap, inner_w);
    let c1_h = canvas.dp(42.0) + theme_rows * (bh + bgap) + canvas.dp(46.0);

    // Card 2: Atualização, Confirmação, Esc, Bandeja
    let rate_bw = canvas.dp(100.0);
    let rate_rows = count_wrapped_rows(&[rate_bw; 4], bgap, inner_w);
    let tray_bw = canvas.dp(66.0);
    let tray_inline = inner_w >= canvas.dp(470.0);
    let tray_h = if tray_inline { canvas.dp(32.0) } else { canvas.dp(58.0) };
    let c2_h = canvas.dp(42.0) + rate_rows * (bh_sm + bgap) + canvas.dp(164.0) + tray_h;

    // Card 3: Regras automáticas de processos
    let rule_row_h = canvas.dp(36.0);
    let rules_body_h = if cfg.rules.is_empty() {
        if inner_w < canvas.dp(540.0) { canvas.dp(42.0) } else { canvas.dp(28.0) }
    } else {
        (cfg.rules.len() as i32) * rule_row_h + canvas.dp(6.0)
    };
    let c3_h = canvas.dp(46.0) + rules_body_h + canvas.dp(10.0);

    // Card 4: Widget Flutuante
    let preset_ws = [canvas.dp(166.0), canvas.dp(134.0), canvas.dp(146.0)];
    let preset_rows = count_wrapped_rows(&preset_ws, bgap, inner_w);
    let dock_bw = canvas.dp(106.0);
    let dock_rows = count_wrapped_rows(&[dock_bw; 6], bgap, inner_w);
    let op_inline = inner_w >= canvas.dp(410.0);
    let op_h = if op_inline { canvas.dp(32.0) } else { canvas.dp(56.0) };
    let c4_h = canvas.dp(42.0)
        + preset_rows * (bh + bgap)
        + canvas.dp(24.0)
        + dock_rows * (bh_sm + bgap)
        + canvas.dp(10.0)
        + op_h
        + canvas.dp(74.0);

    // Card 5: Consumo de RAM & Ferramentas
    let mem_ws = [
        canvas.dp(170.0).min(inner_w),
        canvas.dp(238.0).min(inner_w),
        canvas.dp(220.0).min(inner_w),
    ];
    let mem_rows = count_wrapped_rows(&mem_ws, bgap, inner_w);
    let c5_h = canvas.dp(72.0) + mem_rows * (bh + bgap) + canvas.dp(14.0);

    let total_h = canvas.dp(28.0) + c0_h + c1_h + c2_h + c3_h + c4_h + c5_h + gap * 5;
    render_scrollbar(canvas, ui, pal, Rect::new(area.right() - scroll_w, body.y, scroll_w, body.h), total_h, body.h);

    let prev = canvas.set_clip(body);
    let x = body.x + pad;
    let mut y = body.y + canvas.dp(14.0) - ui.scroll_y;

    // ------------------------------------------------------------------------
    // Card 0: Substituir o Gerenciador de Tarefas do Windows (IFEO)
    // ------------------------------------------------------------------------
    let c0 = Rect::new(x, y, cw, c0_h);
    draw_settings_card(canvas, pal, c0);
    let sh_ico = Rect::new(c0.x + inner_pad, c0.y + canvas.dp(12.0), canvas.dp(20.0), canvas.dp(22.0));
    canvas.draw_text(IC_SHIELD, sh_ico, pal.accent, FontKind::FluentIcon, 14.0, TextAlign::Left);
    canvas.draw_text(
        if narrow_card {
            "Substituir Gerenciador do Windows"
        } else {
            "Substituir o Gerenciador de Tarefas do Windows"
        },
        Rect::new(sh_ico.right() + canvas.dp(4.0), c0.y + canvas.dp(12.0), (inner_w - canvas.dp(26.0)).max(80), canvas.dp(22.0)),
        pal.text_primary,
        FontKind::UiSemibold,
        14.0,
        TextAlign::Left,
    );
    let (status_txt, status_col) = match &ui.taskmgr_status {
        TaskMgrReplaceStatus::ReplacedByUs => (
            "Status: Substituído por este app (Ctrl+Shift+Esc e Barra de Tarefas ativos)".to_string(),
            pal.accent,
        ),
        TaskMgrReplaceStatus::NativeMicrosoft => (
            "Status: Nativo da Microsoft (padrão do Windows)".to_string(),
            pal.text_secondary,
        ),
        TaskMgrReplaceStatus::ReplacedByOther(other) => (
            format!("Status: Outro programa ({})", other),
            Color::rgb(252, 185, 65),
        ),
    };
    canvas.draw_text(
        &status_txt,
        Rect::new(c0.x + inner_pad, c0.y + canvas.dp(38.0), inner_w, canvas.dp(20.0)),
        status_col,
        FontKind::UiSemibold,
        11.5,
        TextAlign::Left,
    );

    let mut tmx = c0.x + inner_pad;
    let mut tmy = c0.y + canvas.dp(66.0);
    let is_replaced = ui.taskmgr_status == TaskMgrReplaceStatus::ReplacedByUs;
    let enable_lbl = if narrow_card {
        "Ativar substituição (Ctrl+Shift+Esc)"
    } else {
        "Ativar substituição (Ctrl+Shift+Esc e Barra de Tarefas)"
    };
    for (bw, lbl, prim, act) in [
        (tm_ws[0], enable_lbl, !is_replaced, UiAction::TaskMgrReplaceEnable),
        (tm_ws[1], "Restaurar Gerenciador da Microsoft", false, UiAction::TaskMgrReplaceRestore),
        (tm_ws[2], "Abrir Gerenciador da Microsoft uma vez", false, UiAction::TaskMgrOpenNativeOnce),
    ] {
        if tmx > c0.x + inner_pad && tmx + bw > c0.right() - inner_pad + 2 {
            tmx = c0.x + inner_pad;
            tmy += bh + bgap;
        }
        draw_action_pill_clipped(canvas, ui, pal, Rect::new(tmx, tmy, bw, bh), Some(body), "", lbl, true, prim, act, None);
        tmx += bw + bgap;
    }
    y += c0_h + gap;

    // ------------------------------------------------------------------------
    // Card 1: Aparência (Modo Escuro / Claro / Sistema + Cor de destaque)
    // ------------------------------------------------------------------------
    let c1 = Rect::new(x, y, cw, c1_h);
    draw_settings_card(canvas, pal, c1);
    canvas.draw_text("Aparência e Modo Escuro", Rect::new(c1.x + inner_pad, c1.y + canvas.dp(12.0), inner_w, canvas.dp(22.0)), pal.text_primary, FontKind::UiSemibold, 14.0, TextAlign::Left);

    let mut bx = c1.x + inner_pad;
    let mut by = c1.y + canvas.dp(42.0);
    for (mode, lbl) in [(ThemeMode::Dark, "Modo Escuro"), (ThemeMode::Light, "Modo Claro"), (ThemeMode::System, "Sistema")] {
        if bx > c1.x + inner_pad && bx + theme_bw > c1.right() - inner_pad + 2 {
            bx = c1.x + inner_pad;
            by += bh + bgap;
        }
        draw_action_pill_clipped(canvas, ui, pal, Rect::new(bx, by, theme_bw, bh), Some(body), "", lbl, true, cfg.theme == mode, UiAction::SetTheme(mode), None);
        bx += theme_bw + bgap;
    }

    let acc_y = by + bh + canvas.dp(14.0);
    canvas.draw_text("Cor de destaque:", Rect::new(c1.x + inner_pad, acc_y, canvas.dp(116.0), canvas.dp(28.0)), pal.text_secondary, FontKind::UiRegular, 12.0, TextAlign::Left);
    let mut sx = c1.x + inner_pad + canvas.dp(118.0);
    let sw = canvas.dp(26.0);
    for preset in AccentPreset::ALL {
        if sx + sw > c1.right() - inner_pad {
            break;
        }
        let sr = Rect::new(sx, acc_y + canvas.dp(1.0), sw, sw);
        let p_pal = Palette::build(pal.is_dark, preset);
        canvas.fill_rounded_rect(sr, canvas.dpf(6.0), p_pal.accent);
        if cfg.accent == preset {
            canvas.stroke_rounded_rect(sr.inset(-2), canvas.dpf(8.0), 2.0, pal.text_primary);
        }
        ui.add_hit(sr.intersect(body), UiAction::SetAccent(preset), Some(preset.name_pt()));
        sx += sw + canvas.dp(8.0);
    }
    y += c1_h + gap;

    // ------------------------------------------------------------------------
    // Card 2: Atualização e Comportamento (incl. Confirm End Task, Esc, Tray Poll)
    // ------------------------------------------------------------------------
    let c2 = Rect::new(x, y, cw, c2_h);
    draw_settings_card(canvas, pal, c2);
    canvas.draw_text("Atualização e Comportamento", Rect::new(c2.x + inner_pad, c2.y + canvas.dp(12.0), inner_w, canvas.dp(22.0)), pal.text_primary, FontKind::UiSemibold, 14.0, TextAlign::Left);

    let mut rx_btn = c2.x + inner_pad;
    let mut ry_btn = c2.y + canvas.dp(42.0);
    for rate in [RefreshRate::High, RefreshRate::Normal, RefreshRate::Low, RefreshRate::Paused] {
        if rx_btn > c2.x + inner_pad && rx_btn + rate_bw > c2.right() - inner_pad + 2 {
            rx_btn = c2.x + inner_pad;
            ry_btn += bh_sm + bgap;
        }
        draw_action_pill_clipped(canvas, ui, pal, Rect::new(rx_btn, ry_btn, rate_bw, bh_sm), Some(body), "", rate.label_pt(), true, cfg.refresh_rate == rate, UiAction::SetRefreshRate(rate), None);
        rx_btn += rate_bw + bgap;
    }
    let t2_y = ry_btn + bh_sm + canvas.dp(10.0);
    draw_toggle_row(canvas, ui, pal, body, Rect::new(c2.x + inner_pad, t2_y, inner_w, canvas.dp(28.0)), "Sempre visível acima de outras janelas", cfg.always_on_top, UiAction::ToggleAlwaysOnTop);
    draw_toggle_row(canvas, ui, pal, body, Rect::new(c2.x + inner_pad, t2_y + canvas.dp(30.0), inner_w, canvas.dp(28.0)), "Agrupar processos com o mesmo nome (como o Windows 11)", cfg.group_processes, UiAction::ToggleGroupProcesses);
    draw_toggle_row(canvas, ui, pal, body, Rect::new(c2.x + inner_pad, t2_y + canvas.dp(60.0), inner_w, canvas.dp(28.0)), "Minimizar para a bandeja do sistema (ultra-baixa RAM)", cfg.minimize_to_tray, UiAction::ToggleMinimizeToTray);
    draw_toggle_row(canvas, ui, pal, body, Rect::new(c2.x + inner_pad, t2_y + canvas.dp(90.0), inner_w, canvas.dp(28.0)), "Confirmar antes de encerrar processo", cfg.confirm_end_task, UiAction::ToggleConfirmEndTask);
    draw_toggle_row(canvas, ui, pal, body, Rect::new(c2.x + inner_pad, t2_y + canvas.dp(120.0), inner_w, canvas.dp(28.0)), "Tecla Esc minimiza a janela (se nenhum diálogo aberto)", cfg.esc_minimizes, UiAction::ToggleEscMinimizes);

    let tp_y = t2_y + canvas.dp(154.0);
    canvas.draw_text("Intervalo na bandeja:", Rect::new(c2.x + inner_pad, tp_y, canvas.dp(150.0), canvas.dp(26.0)), pal.text_secondary, FontKind::UiRegular, 12.0, TextAlign::Left);
    let (mut tpx, tpy) = if tray_inline {
        (c2.x + inner_pad + canvas.dp(156.0), tp_y)
    } else {
        (c2.x + inner_pad, tp_y + canvas.dp(26.0))
    };
    for (ms, lbl) in [(2000u32, "2s"), (5000, "5s"), (10_000, "10s"), (0, "Pausar")] {
        if tpx + tray_bw <= c2.right() - inner_pad + 2 {
            draw_action_pill_clipped(canvas, ui, pal, Rect::new(tpx, tpy, tray_bw, canvas.dp(26.0)), Some(body), "", lbl, true, cfg.tray_poll_ms == ms, UiAction::SetTrayPollMs(ms), None);
            tpx += tray_bw + bgap;
        }
    }
    y += c2_h + gap;

    // ------------------------------------------------------------------------
    // Card 3: Regras automáticas de processos
    // ------------------------------------------------------------------------
    let c3 = Rect::new(x, y, cw, c3_h);
    draw_settings_card(canvas, pal, c3);
    canvas.draw_text("Regras automáticas de processos", Rect::new(c3.x + inner_pad, c3.y + canvas.dp(12.0), inner_w, canvas.dp(22.0)), pal.text_primary, FontKind::UiSemibold, 14.0, TextAlign::Left);
    let mut r_y = c3.y + canvas.dp(42.0);
    if cfg.rules.is_empty() {
        canvas.draw_text_wrapped(
            "Nenhuma regra salva. Clique com o botão direito em qualquer processo > Regras automáticas.",
            Rect::new(c3.x + inner_pad, r_y, inner_w, rules_body_h),
            pal.text_muted,
            FontKind::UiRegular,
            11.5,
        );
    } else {
        for (idx, rule) in cfg.rules.iter().enumerate() {
            let rr = Rect::new(c3.x + inner_pad, r_y, inner_w, rule_row_h - canvas.dp(4.0));
            canvas.fill_rounded_rect(rr, canvas.dpf(4.0), pal.surface_bg);
            canvas.stroke_rounded_rect(rr, canvas.dpf(4.0), 1.0, pal.divider);

            let del_sz = canvas.dp(24.0);
            let del_r = Rect::new(rr.right() - del_sz - canvas.dp(6.0), rr.y + (rr.h - del_sz) / 2, del_sz, del_sz);
            let tog_w = canvas.dp(36.0);
            let tog_h = canvas.dp(18.0);
            let tog_r = Rect::new(del_r.x - tog_w - canvas.dp(8.0), rr.y + (rr.h - tog_h) / 2, tog_w, tog_h);

            let applied = engine.rule_applied_count(&rule.exe_name);
            let detail = if applied > 0 {
                format!("{}  (aplicada {}x)", rule.summary_pt(), applied)
            } else {
                rule.summary_pt()
            };
            let text_w = (tog_r.x - rr.x - canvas.dp(16.0)).max(60);
            let name_w = (text_w * 34 / 100).max(canvas.dp(90.0));
            canvas.draw_text(&rule.exe_name, Rect::new(rr.x + canvas.dp(10.0), rr.y, name_w, rr.h), pal.text_primary, FontKind::UiSemibold, 12.0, TextAlign::Left);
            canvas.draw_text(&detail, Rect::new(rr.x + canvas.dp(12.0) + name_w, rr.y, (text_w - name_w).max(20), rr.h), pal.text_secondary, FontKind::UiRegular, 11.0, TextAlign::Left);

            canvas.draw_toggle(tog_r, rule.enabled, pal.accent, pal.text_muted, pal.text_secondary, pal.accent_text);
            ui.add_hit(tog_r.intersect(body), UiAction::ToggleRuleEnabled(idx), Some("Ativar / desativar regra"));

            if ui.is_hovered(del_r) {
                canvas.fill_rounded_rect(del_r, canvas.dpf(4.0), pal.close_hover);
            }
            canvas.draw_text(
                IC_DELETE,
                del_r,
                if ui.is_hovered(del_r) { Color::rgb(255, 255, 255) } else { pal.text_muted },
                FontKind::FluentIcon,
                11.0,
                TextAlign::Center,
            );
            ui.add_hit(del_r.intersect(body), UiAction::RemoveRuleIdx(idx), Some("Remover regra"));
            r_y += rule_row_h;
        }
    }
    y += c3_h + gap;

    // ------------------------------------------------------------------------
    // Card 4: Widget Flutuante / Fixar na Barra de Tarefas
    // ------------------------------------------------------------------------
    let c4 = Rect::new(x, y, cw, c4_h);
    draw_settings_card(canvas, pal, c4);
    canvas.draw_text("Widget Flutuante & Fixar na Barra de Tarefas", Rect::new(c4.x + inner_pad, c4.y + canvas.dp(12.0), inner_w, canvas.dp(22.0)), pal.text_primary, FontKind::UiSemibold, 14.0, TextAlign::Left);

    let mut wx = c4.x + inner_pad;
    let mut wy = c4.y + canvas.dp(42.0);
    let widget_btns: [(i32, &str, &str, bool, UiAction); 3] = [
        (preset_ws[0], IC_PIN, "Ativar Widget agora", true, UiAction::ToggleWidgetMode),
        (preset_ws[1], "", "Barra Compacta", false, UiAction::WidgetPresetBar),
        (preset_ws[2], "", "Card com Gráficos", false, UiAction::WidgetPresetCard),
    ];
    for (bw, ico, lbl, prim, act) in widget_btns {
        let bw = bw.min(inner_w);
        if wx > c4.x + inner_pad && wx + bw > c4.right() - inner_pad + 2 {
            wx = c4.x + inner_pad;
            wy += bh + bgap;
        }
        draw_action_pill_clipped(canvas, ui, pal, Rect::new(wx, wy, bw, bh), Some(body), ico, lbl, true, prim, act, None);
        wx += bw + bgap;
    }

    let dock_lbl_y = wy + bh + canvas.dp(10.0);
    canvas.draw_text("Posição de encaixe:", Rect::new(c4.x + inner_pad, dock_lbl_y, inner_w, canvas.dp(18.0)), pal.text_secondary, FontKind::UiRegular, 12.0, TextAlign::Left);
    let mut dx = c4.x + inner_pad;
    let mut dy = dock_lbl_y + canvas.dp(22.0);
    for dock in WidgetDock::ALL {
        let lbl = match dock {
            WidgetDock::TaskbarLeft => "Barra (Esq.)",
            WidgetDock::TaskbarCenter => "Barra (Centro)",
            WidgetDock::TaskbarRight => "Barra (Dir.)",
            WidgetDock::AboveTaskbarRight => "Acima da barra",
            WidgetDock::TopRight => "Topo direito",
            WidgetDock::Free => "Livre",
        };
        if dx > c4.x + inner_pad && dx + dock_bw > c4.right() - inner_pad + 2 {
            dx = c4.x + inner_pad;
            dy += bh_sm + bgap;
        }
        draw_action_pill_clipped(canvas, ui, pal, Rect::new(dx, dy, dock_bw, bh_sm), Some(body), "", lbl, true, cfg.widget_dock == dock, UiAction::SetWidgetDock(dock), None);
        dx += dock_bw + bgap;
    }

    let op_y = dy + bh_sm + canvas.dp(10.0);
    canvas.draw_text("Opacidade do widget:", Rect::new(c4.x + inner_pad, op_y, canvas.dp(146.0), canvas.dp(26.0)), pal.text_secondary, FontKind::UiRegular, 12.0, TextAlign::Left);
    let (mut ox, op_btn_y) = if op_inline {
        (c4.x + inner_pad + canvas.dp(150.0), op_y)
    } else {
        (c4.x + inner_pad, op_y + canvas.dp(26.0))
    };
    let ow = canvas.dp(54.0);
    for (op_val, op_lbl) in [(204u8, "80%"), (230u8, "90%"), (245u8, "96%"), (255u8, "100%")] {
        if ox + ow <= c4.right() - inner_pad + 2 {
            draw_action_pill_clipped(canvas, ui, pal, Rect::new(ox, op_btn_y, ow, canvas.dp(26.0)), Some(body), "", op_lbl, true, cfg.widget_opacity == op_val, UiAction::SetWidgetOpacity(op_val), None);
            ox += ow + bgap;
        }
    }

    let tog_y = op_btn_y + canvas.dp(34.0);
    draw_toggle_row(canvas, ui, pal, body, Rect::new(c4.x + inner_pad, tog_y, inner_w, canvas.dp(28.0)), "Exibir mini-gráficos ao vivo no widget", cfg.widget_show_sparklines, UiAction::ToggleWidgetSparklines);
    draw_toggle_row(canvas, ui, pal, body, Rect::new(c4.x + inner_pad, tog_y + canvas.dp(30.0), inner_w, canvas.dp(28.0)), "Ocultar widget automaticamente em jogos em tela cheia", cfg.widget_hide_on_fullscreen, UiAction::ToggleWidgetHideFullscreen);
    y += c4_h + gap;

    // ------------------------------------------------------------------------
    // Card 5: Uso mínimo de RAM & Ferramentas
    // ------------------------------------------------------------------------
    let c5 = Rect::new(x, y, cw, c5_h);
    draw_settings_card(canvas, pal, c5);
    canvas.draw_text("Consumo e Ferramentas (Rust Nativo v2.0)", Rect::new(c5.x + inner_pad, c5.y + canvas.dp(12.0), inner_w, canvas.dp(22.0)), pal.text_primary, FontKind::UiSemibold, 14.0, TextAlign::Left);
    let ic = engine.icon_cache();
    let mem_line = format!(
        "Privada: {}  |  Working Set: {}  |  Ícones: {} ({})",
        fmt_bytes_human(engine.snapshot.self_private_bytes),
        fmt_bytes_human(engine.snapshot.self_ws_bytes),
        ic.unique_count(),
        fmt_bytes_human(ic.total_bytes() as u64)
    );
    canvas.draw_text(&mem_line, Rect::new(c5.x + inner_pad, c5.y + canvas.dp(40.0), inner_w, canvas.dp(20.0)), pal.accent, FontKind::UiSemibold, 12.0, TextAlign::Left);

    let mut mx = c5.x + inner_pad;
    let mut my = c5.y + canvas.dp(70.0);
    for (bw, ico, lbl, act) in [
        (mem_ws[0], "", "Limpar memória agora", UiAction::TrimMemoryNow),
        (mem_ws[1], IC_LOCK, "Quem está travando arquivo?", UiAction::OpenFileLockFinder),
        (mem_ws[2], "", "Criar atalho (Desktop / Iniciar)", UiAction::CreateShortcuts),
    ] {
        if mx > c5.x + inner_pad && mx + bw > c5.right() - inner_pad + 2 {
            mx = c5.x + inner_pad;
            my += bh + bgap;
        }
        draw_action_pill_clipped(canvas, ui, pal, Rect::new(mx, my, bw, bh), Some(body), ico, lbl, true, false, act, None);
        mx += bw + bgap;
    }

    canvas.restore_clip(prev);
}

fn draw_settings_card(canvas: &mut Canvas, pal: &Palette, r: Rect) {
    canvas.fill_rounded_rect(r, canvas.dpf(8.0), pal.surface_alt);
    canvas.stroke_rounded_rect(r, canvas.dpf(8.0), 1.0, pal.border);
}

fn draw_toggle_row(
    canvas: &mut Canvas,
    ui: &mut UiState,
    pal: &Palette,
    clip_area: Rect,
    r: Rect,
    label: &str,
    on: bool,
    action: UiAction,
) {
    let tw = canvas.dp(40.0);
    let th = canvas.dp(20.0);
    canvas.draw_text(label, Rect::new(r.x, r.y, (r.w - tw - canvas.dp(12.0)).max(40), r.h), pal.text_primary, FontKind::UiRegular, 12.5, TextAlign::Left);
    let tr = Rect::new(r.right() - tw, r.y + (r.h - th) / 2, tw, th);
    canvas.draw_toggle(tr, on, pal.accent, pal.text_muted, pal.text_secondary, pal.accent_text);
    ui.add_hit(r.intersect(clip_area), action, None);
}
