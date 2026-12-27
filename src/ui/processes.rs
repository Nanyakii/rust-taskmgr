//! Processes tab renderer — pixel-faithful to Windows 11 Task Manager:
//! Toolbar ("Executar nova tarefa", "Finalizar tarefa", "Modo de eficiência", "Detalhes do processo", "..."),
//! Summary % column headers with sort indicators, real 32x32 cached icons, pinned-to-top rows & notes,
//! expandable groups, green Efficiency leaf & amber Suspended pause badges, authentic green heatmap cells,
//! responsive columns, and optional toggleable Process Inspector side drawer (collapsed by default!).

use crate::canvas::{Canvas, FontKind, Rect, TextAlign};
use crate::config::AppConfig;
use crate::format::{
    fmt_bytes_human, fmt_disk_mbs, fmt_mem_mb, fmt_net_mbps_cell, fmt_pct_cell, fmt_pct_header,
};
use crate::telemetry::processes::{
    build_process_groups, query_inspector_details, GpuPreferenceMode, IconCache, PriorityLevel,
    SortColumn,
};
use crate::telemetry::TelemetryEngine;
use crate::theme::{Color, Palette};
use crate::ui::{
    render_scrollbar, SelectedProcessTarget, UiAction, UiState, IC_CHEVRON_DOWN, IC_CHEVRON_RIGHT,
    IC_CHEVRON_UP, IC_CLOSE, IC_COPY, IC_CPU, IC_END_TASK, IC_FOLDER, IC_INSPECTOR, IC_LEAF,
    IC_MORE, IC_NOTE, IC_PAUSE, IC_PIN, IC_PLAY, IC_RUN_TASK,
};

#[derive(Copy, Clone)]
struct ColSpec {
    col: SortColumn,
    label: &'static str,
    x: i32,
    w: i32,
    is_metric: bool,
}

pub fn render_processes_tab(
    canvas: &mut Canvas,
    ui: &mut UiState,
    cfg: &AppConfig,
    engine: &TelemetryEngine,
    pal: &Palette,
    area: Rect,
) {
    let snap = &engine.snapshot;
    let pad_x = canvas.dp(18.0);
    let header_h = canvas.dp(52.0);
    let header_r = Rect::new(area.x, area.y, area.w, header_h);

    // 1. Page Header: "Processos" + Action Toolbar
    canvas.draw_text(
        "Processos",
        Rect::new(header_r.x + pad_x, header_r.y, canvas.dp(150.0), header_r.h),
        pal.text_primary,
        FontKind::DisplaySemibold,
        20.0,
        TextAlign::Left,
    );

    let sel_pids = ui.selected_pids(engine, cfg.group_processes);
    let has_sel = !sel_pids.is_empty();

    let compact_btns = area.w < canvas.dp(820.0);
    let btn_h = canvas.dp(32.0);
    let by = header_r.y + (header_h - btn_h) / 2;
    let mut rx = header_r.right() - canvas.dp(14.0);

    // "..." More button
    let more_w = canvas.dp(32.0);
    rx -= more_w;
    let more_r = Rect::new(rx, by, more_w, btn_h);
    draw_toolbar_btn(canvas, ui, pal, more_r, IC_MORE, "", true, false, UiAction::OpenMoreMenu, Some("Mais opções e ferramentas"));
    rx -= canvas.dp(6.0);

    // Toggleable Process Inspector side drawer button (collapsed by default!)
    let insp_lbl = if compact_btns { "" } else { "Detalhes do processo" };
    let insp_w = if compact_btns { canvas.dp(34.0) } else { canvas.dp(154.0) };
    rx -= insp_w;
    let insp_r = Rect::new(rx, by, insp_w, btn_h);
    draw_toolbar_btn(
        canvas,
        ui,
        pal,
        insp_r,
        IC_INSPECTOR,
        insp_lbl,
        true,
        ui.inspector_open,
        UiAction::ToggleInspector,
        Some("Abrir / recolher painel Detalhes do processo"),
    );
    rx -= canvas.dp(6.0);

    // "Modo de eficiência"
    let eff_lbl = if compact_btns { "" } else { "Modo de eficiência" };
    let eff_w = if compact_btns { canvas.dp(34.0) } else { canvas.dp(142.0) };
    rx -= eff_w;
    let eff_r = Rect::new(rx, by, eff_w, btn_h);
    draw_toolbar_btn(
        canvas,
        ui,
        pal,
        eff_r,
        IC_LEAF,
        eff_lbl,
        has_sel,
        false,
        UiAction::ToggleSelectedEfficiency,
        Some("Ativar / desativar Modo de eficiência (EcoQoS)"),
    );
    rx -= canvas.dp(6.0);

    // "Finalizar tarefa"
    let end_lbl = if compact_btns { "" } else { "Finalizar tarefa" };
    let end_w = if compact_btns { canvas.dp(34.0) } else { canvas.dp(124.0) };
    rx -= end_w;
    let end_r = Rect::new(rx, by, end_w, btn_h);
    draw_toolbar_btn(
        canvas,
        ui,
        pal,
        end_r,
        IC_END_TASK,
        end_lbl,
        has_sel,
        false,
        UiAction::EndSelectedTask,
        Some("Finalizar processo selecionado (Del)"),
    );
    rx -= canvas.dp(6.0);

    canvas.fill_rect(Rect::new(rx, by + canvas.dp(6.0), 1, btn_h - canvas.dp(12.0)), pal.divider);
    rx -= canvas.dp(8.0);

    // "Executar nova tarefa"
    let run_lbl = if compact_btns { "" } else { "Executar nova tarefa" };
    let run_w = if compact_btns { canvas.dp(34.0) } else { canvas.dp(154.0) };
    rx -= run_w;
    if rx > header_r.x + canvas.dp(110.0) {
        let run_r = Rect::new(rx, by, run_w, btn_h);
        draw_toolbar_btn(
            canvas,
            ui,
            pal,
            run_r,
            IC_RUN_TASK,
            run_lbl,
            true,
            false,
            UiAction::OpenRunDialog,
            Some("Executar nova tarefa (Ctrl+N)"),
        );
    }

    canvas.fill_rect(Rect::new(area.x + 1, header_r.bottom(), area.w - 2, 1), pal.divider);

    // Split workspace cleanly if Process Inspector drawer is open and width allows
    let show_inspector = ui.inspector_open && area.w >= canvas.dp(580.0);
    let insp_w_pane = if show_inspector {
        canvas.dp(294.0).min((area.w * 36) / 100).max(canvas.dp(236.0))
    } else {
        0
    };
    let table_area = Rect::new(
        area.x,
        header_r.bottom() + 1,
        (area.w - insp_w_pane).max(180),
        (area.bottom() - header_r.bottom() - 1).max(0),
    );
    let insp_area = Rect::new(
        table_area.right(),
        table_area.y,
        insp_w_pane,
        table_area.h,
    );

    // 2. Responsive Column Layout Calculation
    let scroll_w = canvas.dp(12.0);
    let table_x = table_area.x + canvas.dp(8.0);
    let table_w = (table_area.w - canvas.dp(8.0) - scroll_w).max(160);
    let cols = compute_responsive_columns(canvas, table_x, table_w);

    // 3. Column Header Row with Big Live Summary Percentages
    let col_hdr_h = canvas.dp(54.0);
    let col_hdr_y = table_area.y;

    for c in &cols {
        let cr = Rect::new(c.x, col_hdr_y, c.w, col_hdr_h);
        if ui.is_hovered(cr) {
            canvas.fill_rect(cr, pal.control_hover.with_alpha(120));
        }
        if c.col != SortColumn::Name {
            canvas.fill_rect(Rect::new(c.x, col_hdr_y + canvas.dp(6.0), 1, col_hdr_h - canvas.dp(10.0)), pal.divider);
        }
        if ui.sort_col == c.col {
            let chev = if ui.sort_desc { IC_CHEVRON_DOWN } else { IC_CHEVRON_UP };
            canvas.draw_text(
                chev,
                Rect::new(cr.x, cr.y + canvas.dp(2.0), cr.w, canvas.dp(12.0)),
                pal.text_secondary,
                FontKind::FluentIcon,
                9.0,
                TextAlign::Center,
            );
        }

        let inner = Rect::new(cr.x + canvas.dp(8.0), cr.y, (cr.w - canvas.dp(16.0)).max(4), cr.h);
        if c.is_metric {
            let pct_str = match c.col {
                SortColumn::Cpu => fmt_pct_header(snap.cpu.total_pct),
                SortColumn::Memory => fmt_pct_header(snap.mem.used_pct),
                SortColumn::Disk => fmt_pct_header(snap.header_disk_pct),
                SortColumn::Network => fmt_pct_header(snap.header_net_pct),
                SortColumn::Gpu => fmt_pct_header(snap.header_gpu_pct),
                _ => String::new(),
            };
            canvas.draw_text(
                &pct_str,
                Rect::new(inner.x, cr.y + canvas.dp(9.0), inner.w, canvas.dp(24.0)),
                pal.text_primary,
                FontKind::DisplaySemibold,
                16.5,
                TextAlign::Right,
            );
            canvas.draw_text(
                c.label,
                Rect::new(inner.x, cr.y + canvas.dp(33.0), inner.w, canvas.dp(18.0)),
                pal.text_secondary,
                FontKind::UiRegular,
                11.5,
                TextAlign::Right,
            );
        } else {
            canvas.draw_text(
                c.label,
                Rect::new(inner.x, cr.y + canvas.dp(33.0), inner.w, canvas.dp(18.0)),
                pal.text_secondary,
                FontKind::UiRegular,
                11.5,
                TextAlign::Left,
            );
        }
        ui.add_hit(cr, UiAction::SortBy(c.col), None);
    }

    let body_y = col_hdr_y + col_hdr_h;
    canvas.fill_rect(Rect::new(table_area.x + 1, body_y, table_area.w - 2, 1), pal.divider);

    // 4. Build Visible Row List (pinned on top, grouped + expanded children)
    let groups = build_process_groups(
        &snap.processes,
        &ui.search_text,
        cfg.group_processes,
        ui.sort_col,
        ui.sort_desc,
        &cfg.pinned_processes,
        &cfg.process_notes,
    );

    enum DisplayRow<'a> {
        Group {
            multi: bool,
            expanded: bool,
            first_pid: u32,
            name: String,
            icon_key: &'a str,
            efficiency: bool,
            suspended: bool,
            pinned: bool,
            note: &'a str,
            cpu: f32,
            mem: u64,
            disk: f64,
            net: f64,
            gpu: f32,
            gpu_engine: &'a str,
            group_key: &'a str,
        },
        Child {
            pid: u32,
            name: String,
            icon_key: &'a str,
            efficiency: bool,
            suspended: bool,
            cpu: f32,
            mem: u64,
            disk: f64,
            net: f64,
            gpu: f32,
            gpu_engine: &'a str,
        },
    }

    let mut rows: Vec<DisplayRow> = Vec::with_capacity(groups.len() + 32);
    for g in &groups {
        let multi = g.children.len() > 1;
        let expanded = multi && ui.expanded_groups.contains(&g.group_key);
        let title = if multi {
            format!("{} ({})", g.display_name, g.children.len())
        } else {
            g.display_name.clone()
        };
        let first_pid = snap.processes[g.children[0]].pid;
        rows.push(DisplayRow::Group {
            multi,
            expanded,
            first_pid,
            name: title,
            icon_key: &g.icon_key,
            efficiency: g.efficiency_mode,
            suspended: g.suspended,
            pinned: g.pinned,
            note: &g.note,
            cpu: g.cpu_pct,
            mem: g.mem_private_ws,
            disk: g.disk_bps,
            net: g.net_bps,
            gpu: g.gpu_pct,
            gpu_engine: &g.gpu_engine,
            group_key: &g.group_key,
        });
        if expanded {
            for &pidx in &g.children {
                let p = &snap.processes[pidx];
                rows.push(DisplayRow::Child {
                    pid: p.pid,
                    name: format!("{} (PID {})", p.display_name, p.pid),
                    icon_key: &p.icon_key,
                    efficiency: p.efficiency_mode,
                    suspended: p.suspended,
                    cpu: p.cpu_pct,
                    mem: p.mem_private_ws,
                    disk: p.disk_bps,
                    net: p.net_bps,
                    gpu: p.gpu_pct,
                    gpu_engine: &p.gpu_engine,
                });
            }
        }
    }

    // 5. Virtualized Scrollable Table Body
    let body_r = Rect::new(
        table_area.x,
        body_y + 1,
        table_area.w - scroll_w,
        (table_area.bottom() - body_y - 1).max(0),
    );
    let row_h = canvas.dp(30.0);
    let total_content_h = rows.len() as i32 * row_h;

    if ui.pending_scroll_to_selected {
        ui.pending_scroll_to_selected = false;
        if let Some(pos) = rows.iter().position(|row| match row {
            DisplayRow::Group { multi, first_pid, group_key, .. } => {
                if *multi {
                    ui.selected_proc == SelectedProcessTarget::Group((*group_key).to_string())
                } else {
                    ui.selected_proc == SelectedProcessTarget::Pid(*first_pid)
                        || ui.selected_proc == SelectedProcessTarget::Group((*group_key).to_string())
                }
            }
            DisplayRow::Child { pid, .. } => ui.selected_proc == SelectedProcessTarget::Pid(*pid),
        }) {
            let target_y = pos as i32 * row_h - (body_r.h / 2) + (row_h / 2);
            ui.scroll_y = target_y.max(0);
        }
    }

    render_scrollbar(
        canvas,
        ui,
        pal,
        Rect::new(table_area.right() - scroll_w, body_r.y, scroll_w, body_r.h),
        total_content_h,
        body_r.h,
    );

    if rows.is_empty() {
        canvas.draw_text(
            "Nenhum processo encontrado para o filtro atual.",
            body_r,
            pal.text_muted,
            FontKind::UiRegular,
            13.0,
            TextAlign::Center,
        );
    } else {
        let first_vis = (ui.scroll_y / row_h).max(0) as usize;
        let vis_count = (body_r.h / row_h + 2) as usize;
        let last_vis = (first_vis + vis_count).min(rows.len());
        let total_mem_f = snap.mem.total_bytes.max(1) as f64;
        let icon_cache = engine.icon_cache();
        let suspended_col = if pal.is_dark {
            Color::rgb(252, 185, 65)
        } else {
            Color::rgb(194, 105, 0)
        };

        let prev_clip = canvas.set_clip(body_r);
        for r_idx in first_vis..last_vis {
            let ry = body_r.y + r_idx as i32 * row_h - ui.scroll_y;
            let row_rect = Rect::new(table_x, ry, table_w, row_h);
            let row = &rows[r_idx];

            let (selected, is_child, multi, expanded, name, icon_key, efficiency, suspended, pinned, note, cpu, mem, disk, net, gpu, gpu_engine, sel_action, expand_key) =
                match row {
                    DisplayRow::Group {
                        multi,
                        expanded,
                        first_pid,
                        name,
                        icon_key,
                        efficiency,
                        suspended,
                        pinned,
                        note,
                        cpu,
                        mem,
                        disk,
                        net,
                        gpu,
                        gpu_engine,
                        group_key,
                    } => {
                        let sel = if *multi {
                            ui.selected_proc == SelectedProcessTarget::Group((*group_key).to_string())
                        } else {
                            ui.selected_proc == SelectedProcessTarget::Pid(*first_pid)
                                || ui.selected_proc == SelectedProcessTarget::Group((*group_key).to_string())
                        };
                        let act = if *multi {
                            UiAction::SelectGroup((*group_key).to_string())
                        } else {
                            UiAction::SelectPid(*first_pid)
                        };
                        (
                            sel,
                            false,
                            *multi,
                            *expanded,
                            name.as_str(),
                            *icon_key,
                            *efficiency,
                            *suspended,
                            *pinned,
                            *note,
                            *cpu,
                            *mem,
                            *disk,
                            *net,
                            *gpu,
                            *gpu_engine,
                            act,
                            if *multi { Some((*group_key).to_string()) } else { None },
                        )
                    }
                    DisplayRow::Child {
                        pid,
                        name,
                        icon_key,
                        efficiency,
                        suspended,
                        cpu,
                        mem,
                        disk,
                        net,
                        gpu,
                        gpu_engine,
                    } => (
                        ui.selected_proc == SelectedProcessTarget::Pid(*pid),
                        true,
                        false,
                        false,
                        name.as_str(),
                        *icon_key,
                        *efficiency,
                        *suspended,
                        false,
                        "",
                        *cpu,
                        *mem,
                        *disk,
                        *net,
                        *gpu,
                        *gpu_engine,
                        UiAction::SelectPid(*pid),
                        None,
                    ),
                };

            let hovered = ui.is_hovered(row_rect) && body_r.contains(ui.hover_x, ui.hover_y);

            if selected {
                canvas.fill_rect(row_rect, pal.row_selected);
            } else if hovered {
                canvas.fill_rect(row_rect, pal.row_hover);
            } else if pinned {
                canvas.fill_rect(row_rect, pal.accent.with_alpha(if pal.is_dark { 18 } else { 14 }));
            }

            for c in &cols {
                let cell = Rect::new(c.x, ry, c.w, row_h);
                if c.is_metric {
                    let heat = match c.col {
                        SortColumn::Cpu => (cpu / 30.0).clamp(0.0, 1.0),
                        SortColumn::Memory => ((mem as f64 / (total_mem_f * 0.12)) as f32).clamp(0.0, 1.0),
                        SortColumn::Disk => ((disk / (25.0 * 1024.0 * 1024.0)) as f32).clamp(0.0, 1.0),
                        SortColumn::Network => ((net / (2.5 * 1024.0 * 1024.0)) as f32).clamp(0.0, 1.0),
                        SortColumn::Gpu => (gpu / 35.0).clamp(0.0, 1.0),
                        _ => 0.0,
                    };
                    let mut bg = pal.heatmap_cell(heat);
                    if selected {
                        bg = bg.lerp(pal.accent, 0.22);
                    } else if hovered {
                        bg = bg.lerp(pal.text_primary, 0.07);
                    }
                    canvas.fill_rect(Rect::new(cell.x + 1, cell.y, (cell.w - 1).max(1), cell.h), bg);

                    let text = match c.col {
                        SortColumn::Cpu => fmt_pct_cell(cpu),
                        SortColumn::Memory => fmt_mem_mb(mem),
                        SortColumn::Disk => fmt_disk_mbs(disk),
                        SortColumn::Network => fmt_net_mbps_cell(net),
                        SortColumn::Gpu => fmt_pct_cell(gpu),
                        _ => String::new(),
                    };
                    canvas.draw_text(
                        &text,
                        Rect::new(cell.x + canvas.dp(6.0), cell.y, (cell.w - canvas.dp(14.0)).max(4), cell.h),
                        pal.text_primary,
                        FontKind::UiRegular,
                        12.0,
                        TextAlign::Right,
                    );
                } else {
                    match c.col {
                        SortColumn::Name => {
                            let indent = if is_child { canvas.dp(20.0) } else { 0 };
                            let chev_w = canvas.dp(18.0);
                            let chev_r = Rect::new(cell.x + canvas.dp(4.0) + indent, cell.y, chev_w, cell.h);
                            if multi {
                                let ch = if expanded { IC_CHEVRON_DOWN } else { IC_CHEVRON_RIGHT };
                                canvas.draw_text(ch, chev_r, pal.text_secondary, FontKind::FluentIcon, 9.0, TextAlign::Center);
                            }
                            let ico_sz = canvas.dp(16.0);
                            let ico_x = chev_r.right() + canvas.dp(4.0);
                            let ico_y = cell.y + (cell.h - ico_sz) / 2;
                            let ico_r = Rect::new(ico_x, ico_y, ico_sz, ico_sz);
                            if let Some(px) = icon_cache.get_or_default(icon_key) {
                                canvas.blit_bgra_icon(ico_r, IconCache::SIZE, IconCache::SIZE, px);
                            } else {
                                draw_default_proc_icon(canvas, ico_r, pal);
                            }
                            let mut tx = ico_r.right() + canvas.dp(8.0);
                            if pinned {
                                let pin_w = canvas.dp(14.0);
                                canvas.draw_text(
                                    IC_PIN,
                                    Rect::new(tx, cell.y, pin_w, cell.h),
                                    pal.accent,
                                    FontKind::FluentIcon,
                                    10.5,
                                    TextAlign::Center,
                                );
                                tx += pin_w + canvas.dp(3.0);
                            }
                            let mut right_lim = cell.right() - canvas.dp(6.0);
                            if !note.is_empty() && cell.w >= canvas.dp(210.0) {
                                let badge_w = canvas.dp(16.0);
                                right_lim -= badge_w + canvas.dp(2.0);
                                canvas.draw_text(
                                    IC_NOTE,
                                    Rect::new(right_lim + 2, cell.y, badge_w, cell.h),
                                    pal.accent.with_alpha(210),
                                    FontKind::FluentIcon,
                                    10.5,
                                    TextAlign::Center,
                                );
                            }
                            let name_col = if suspended {
                                pal.text_muted
                            } else if is_child {
                                pal.text_secondary
                            } else {
                                pal.text_primary
                            };
                            canvas.draw_text(
                                name,
                                Rect::new(tx, cell.y, (right_lim - tx).max(10), cell.h),
                                name_col,
                                FontKind::UiRegular,
                                12.0,
                                TextAlign::Left,
                            );
                        }
                        SortColumn::Status => {
                            let mut rx_st = cell.right() - canvas.dp(6.0);
                            if suspended {
                                let iw = canvas.dp(18.0);
                                rx_st -= iw;
                                canvas.draw_text(
                                    IC_PAUSE,
                                    Rect::new(rx_st, cell.y, iw, cell.h),
                                    suspended_col,
                                    FontKind::FluentIcon,
                                    12.5,
                                    TextAlign::Center,
                                );
                            }
                            if efficiency {
                                let iw = canvas.dp(18.0);
                                rx_st -= iw;
                                canvas.draw_text(
                                    IC_LEAF,
                                    Rect::new(rx_st, cell.y, iw, cell.h),
                                    pal.efficiency_leaf,
                                    FontKind::FluentIcon,
                                    13.0,
                                    TextAlign::Center,
                                );
                            }
                        }
                        SortColumn::GpuEngine => {
                            if !gpu_engine.is_empty() {
                                canvas.draw_text(
                                    gpu_engine,
                                    Rect::new(cell.x + canvas.dp(8.0), cell.y, (cell.w - canvas.dp(12.0)).max(4), cell.h),
                                    pal.text_secondary,
                                    FontKind::UiRegular,
                                    11.5,
                                    TextAlign::Left,
                                );
                            }
                        }
                        _ => {}
                    }
                }
            }

            let vis_row = row_rect.intersect(body_r);
            ui.add_hit(vis_row, sel_action, None);
            if let Some(gk) = expand_key {
                let chev_hit = Rect::new(table_x, ry, canvas.dp(26.0), row_h).intersect(body_r);
                ui.add_hit(chev_hit, UiAction::ToggleGroupExpand(gk), None);
            }
        }
        canvas.restore_clip(prev_clip);
    }

    // 6. Toggleable Process Inspector Side Drawer (optional, collapsed by default!)
    if show_inspector {
        render_process_inspector_pane(canvas, ui, cfg, engine, pal, insp_area, &sel_pids);
    }
}

fn render_process_inspector_pane(
    canvas: &mut Canvas,
    ui: &mut UiState,
    cfg: &AppConfig,
    engine: &TelemetryEngine,
    pal: &Palette,
    area: Rect,
    sel_pids: &[u32],
) {
    ui.inspector_rect = area;
    let prev = canvas.set_clip(area);
    canvas.fill_rect(area, pal.surface_alt);
    canvas.fill_rect(Rect::new(area.x, area.y, 1, area.h), pal.divider);

    let pad = canvas.dp(14.0);
    let inner_w = (area.w - pad * 2 - canvas.dp(4.0)).max(100);
    let hdr_y = area.y + canvas.dp(12.0);

    // Fixed Header
    canvas.draw_text(
        "Detalhes do processo",
        Rect::new(area.x + pad, hdr_y, inner_w - canvas.dp(28.0), canvas.dp(22.0)),
        pal.text_primary,
        FontKind::UiSemibold,
        13.5,
        TextAlign::Left,
    );
    let close_r = Rect::new(area.right() - canvas.dp(34.0), hdr_y - canvas.dp(2.0), canvas.dp(24.0), canvas.dp(24.0));
    if ui.is_hovered(close_r) {
        canvas.fill_rounded_rect(close_r, canvas.dpf(4.0), pal.control_hover);
    }
    canvas.draw_text(IC_CLOSE, close_r, pal.text_secondary, FontKind::FluentIcon, 9.5, TextAlign::Center);
    ui.add_hit(close_r, UiAction::ToggleInspector, Some("Recolher painel"));
    let div_y = hdr_y + canvas.dp(28.0);
    canvas.fill_rect(Rect::new(area.x + 1, div_y, area.w - 1, 1), pal.divider);

    let body = Rect::new(area.x + 1, div_y + 1, (area.w - 1).max(1), (area.bottom() - div_y - 1).max(1));

    let Some(&pid) = sel_pids.first() else {
        ui.inspector_max_scroll_y = 0;
        ui.inspector_scroll_y = 0;
        canvas.draw_text_wrapped(
            "Selecione qualquer processo na lista para ver caminho, linha de comando, elevação, memória, nota e ações rápidas.",
            Rect::new(area.x + pad, body.y + canvas.dp(14.0), inner_w, canvas.dp(84.0)),
            pal.text_muted,
            FontKind::UiRegular,
            12.0,
        );
        canvas.restore_clip(prev);
        return;
    };

    let Some(proc) = engine.snapshot.processes.iter().find(|p| p.pid == pid).cloned() else {
        ui.inspector_max_scroll_y = 0;
        canvas.restore_clip(prev);
        return;
    };

    // Lazy single-PID inspector cache (queried ONLY when selection changes!)
    let need_query = match &ui.inspector_cache {
        Some(c) => c.pid != proc.pid || c.create_time != proc.create_time,
        None => true,
    };
    if need_query {
        ui.inspector_cache = Some(query_inspector_details(proc.pid, proc.create_time, &proc.exe_path));
        ui.inspector_scroll_y = 0;
    }
    let details = ui.inspector_cache.clone().unwrap_or_default();

    let body_clip = canvas.set_clip(body);
    let start_y = body.y + canvas.dp(12.0) - ui.inspector_scroll_y;
    let mut y = start_y;

    // Icon + Display Name + Exe Name
    let ico_sz = canvas.dp(32.0);
    let ico_r = Rect::new(area.x + pad, y, ico_sz, ico_sz);
    if let Some(px) = engine.icon_cache().get_or_default(&proc.icon_key) {
        canvas.blit_bgra_icon(ico_r, IconCache::SIZE, IconCache::SIZE, px);
    } else {
        draw_default_proc_icon(canvas, ico_r, pal);
    }
    let tx = ico_r.right() + canvas.dp(10.0);
    let tw = (area.right() - pad - tx).max(40);
    canvas.draw_text(&proc.display_name, Rect::new(tx, y, tw, canvas.dp(18.0)), pal.text_primary, FontKind::UiSemibold, 13.0, TextAlign::Left);
    canvas.draw_text(&proc.exe_name, Rect::new(tx, y + canvas.dp(17.0), tw, canvas.dp(15.0)), pal.text_secondary, FontKind::UiRegular, 11.0, TextAlign::Left);
    y += ico_sz + canvas.dp(10.0);

    // Status pills (Suspenso / EcoQoS / Elevado / Fixado)
    let mut px_x = area.x + pad;
    let pill_h = canvas.dp(20.0);
    let mut drew_pill = false;
    let draw_pill = |canvas: &mut Canvas, px_x: &mut i32, text: &str, col: Color| {
        let w = canvas.measure_text_width(text, FontKind::UiSemibold, 10.0) + canvas.dp(12.0);
        if *px_x + w <= area.right() - pad + 2 {
            let pr = Rect::new(*px_x, y, w, pill_h);
            canvas.fill_rounded_rect(pr, canvas.dpf(4.0), col.with_alpha(38));
            canvas.stroke_rounded_rect(pr, canvas.dpf(4.0), 1.0, col.with_alpha(120));
            canvas.draw_text(text, pr, col, FontKind::UiSemibold, 10.0, TextAlign::Center);
            *px_x += w + canvas.dp(5.0);
        }
    };
    if proc.suspended {
        draw_pill(canvas, &mut px_x, "Suspenso", Color::rgb(252, 185, 65));
        drew_pill = true;
    }
    if proc.efficiency_mode {
        draw_pill(canvas, &mut px_x, "EcoQoS", pal.efficiency_leaf);
        drew_pill = true;
    }
    if details.elevated == Some(true) {
        draw_pill(canvas, &mut px_x, "Admin", pal.graph_cpu);
        drew_pill = true;
    }
    if cfg.is_pinned(&proc.exe_name) {
        draw_pill(canvas, &mut px_x, "Fixado", pal.accent);
        drew_pill = true;
    }
    if drew_pill {
        y += pill_h + canvas.dp(10.0);
    }

    // 1-click quick actions (2x2 grid: Suspender/Retomar, GPU 1, Abrir pasta, Afinidade)
    let bh = canvas.dp(28.0);
    let bgap = canvas.dp(6.0);
    let bw = (inner_w - bgap) / 2;
    let has_path = !proc.exe_path.is_empty();
    let can_ctrl = proc.pid > 4 && proc.pid != std::process::id();
    let restart_pids: Vec<u32> = if has_path {
        let mut all_same: Vec<u32> = engine
            .snapshot
            .processes
            .iter()
            .filter(|p| p.exe_path.eq_ignore_ascii_case(&proc.exe_path))
            .map(|p| p.pid)
            .collect();
        if all_same.is_empty() {
            sel_pids.to_vec()
        } else {
            all_same.sort_unstable();
            all_same.dedup();
            all_same
        }
    } else {
        sel_pids.to_vec()
    };

    let b1 = Rect::new(area.x + pad, y, bw, bh);
    draw_insp_btn(
        canvas,
        ui,
        pal,
        b1,
        body,
        if proc.suspended { IC_PLAY } else { IC_PAUSE },
        if proc.suspended { "Retomar" } else { "Suspender" },
        can_ctrl,
        UiAction::CtxSuspend(sel_pids.to_vec(), !proc.suspended),
    );
    let b2 = Rect::new(b1.right() + bgap, y, bw, bh);
    draw_insp_btn(
        canvas,
        ui,
        pal,
        b2,
        body,
        IC_CPU,
        "GPU 1",
        has_path && can_ctrl,
        UiAction::CtxMoveToGpuAndRestart(
            restart_pids,
            proc.exe_path.clone(),
            GpuPreferenceMode::HighPerformance,
        ),
    );
    y += bh + bgap;

    let b3 = Rect::new(area.x + pad, y, bw, bh);
    draw_insp_btn(
        canvas,
        ui,
        pal,
        b3,
        body,
        IC_FOLDER,
        "Abrir pasta",
        has_path,
        UiAction::CtxOpenLocation(proc.exe_path.clone()),
    );
    let b4 = Rect::new(b3.right() + bgap, y, bw, bh);
    draw_insp_btn(
        canvas,
        ui,
        pal,
        b4,
        body,
        IC_CPU,
        "Afinidade",
        proc.pid > 4,
        UiAction::CtxOpenAffinity(sel_pids.to_vec(), proc.display_name.clone()),
    );
    y += bh + canvas.dp(12.0);

    // Key-value live telemetry metrics
    let parent_name = engine
        .snapshot
        .processes
        .iter()
        .find(|p| p.pid == proc.parent_pid)
        .map(|p| format!("{} ({})", p.exe_name, proc.parent_pid))
        .unwrap_or_else(|| proc.parent_pid.to_string());
    let elev_str = match details.elevated {
        Some(true) => format!("Sim ({})", details.integrity_pt),
        Some(false) => format!("Não ({})", details.integrity_pt),
        None => details.integrity_pt.to_string(),
    };
    let aff_str = match details.affinity_mask {
        Some(m) => format!(
            "{}/{} núcleos",
            m.count_ones(),
            engine.snapshot.cpu_static.logical_processors.max(1)
        ),
        None => "—".to_string(),
    };
    let rows_kv = [
        ("PID:", proc.pid.to_string()),
        ("Processo pai:", parent_name),
        ("Elevação:", elev_str),
        ("RAM Privada:", fmt_bytes_human(proc.mem_private_ws)),
        ("Working Set:", fmt_bytes_human(proc.mem_working_set)),
        ("Threads / Handles:", format!("{} / {}", proc.threads, proc.handles)),
        ("Prioridade:", PriorityLevel::label_pt(proc.priority_class).to_string()),
        ("Afinidade CPU:", aff_str),
        ("Preferência GPU:", details.gpu_pref.label_pt().to_string()),
    ];
    let kv_h = canvas.dp(20.0);
    let lbl_w = (inner_w * 46) / 100;
    for (k, v) in rows_kv {
        canvas.draw_text(k, Rect::new(area.x + pad, y, lbl_w, kv_h), pal.text_muted, FontKind::UiRegular, 11.0, TextAlign::Left);
        canvas.draw_text(&v, Rect::new(area.x + pad + lbl_w, y, inner_w - lbl_w, kv_h), pal.text_primary, FontKind::UiSemibold, 11.0, TextAlign::Right);
        y += kv_h;
    }
    y += canvas.dp(8.0);
    canvas.fill_rect(Rect::new(area.x + pad, y, inner_w, 1), pal.divider);
    y += canvas.dp(8.0);

    // Custom Note section
    let note_txt = cfg.get_note(&proc.exe_name).unwrap_or("");
    canvas.draw_text("Nota do processo", Rect::new(area.x + pad, y, inner_w - canvas.dp(62.0), canvas.dp(18.0)), pal.text_secondary, FontKind::UiSemibold, 11.0, TextAlign::Left);
    let edit_r = Rect::new(area.x + pad + inner_w - canvas.dp(56.0), y - canvas.dp(1.0), canvas.dp(56.0), canvas.dp(20.0));
    let edit_hit = edit_r.intersect(body);
    canvas.fill_rounded_rect(edit_r, canvas.dpf(4.0), if ui.is_hovered(edit_hit) { pal.control_hover } else { pal.control_bg });
    canvas.stroke_rounded_rect(edit_r, canvas.dpf(4.0), 1.0, pal.border);
    canvas.draw_text(if note_txt.is_empty() { "Criar" } else { "Editar" }, edit_r, pal.text_primary, FontKind::UiRegular, 10.5, TextAlign::Center);
    if edit_hit.w > 0 && edit_hit.h > 0 {
        ui.add_hit(edit_hit, UiAction::CtxOpenNote(proc.exe_name.clone(), proc.display_name.clone()), None);
    }
    y += canvas.dp(20.0);
    let nbox = Rect::new(area.x + pad, y, inner_w, canvas.dp(22.0));
    canvas.draw_text(
        if note_txt.is_empty() { "Sem nota salva." } else { note_txt },
        nbox,
        if note_txt.is_empty() { pal.text_muted } else { pal.accent },
        FontKind::UiRegular,
        11.0,
        TextAlign::Left,
    );
    y += canvas.dp(26.0);

    // Exe Path + Copy (cleanly wrapped via DT_EDITCONTROL!)
    canvas.draw_text("Caminho", Rect::new(area.x + pad, y, inner_w - canvas.dp(56.0), canvas.dp(18.0)), pal.text_secondary, FontKind::UiSemibold, 11.0, TextAlign::Left);
    if has_path {
        let cp_r = Rect::new(area.x + pad + inner_w - canvas.dp(56.0), y - canvas.dp(1.0), canvas.dp(56.0), canvas.dp(20.0));
        draw_copy_mini(canvas, ui, pal, cp_r, body, UiAction::CtxCopyText(proc.exe_path.clone()));
    }
    y += canvas.dp(20.0);
    let path_h = canvas.dp(46.0);
    canvas.draw_text_wrapped(
        if has_path { &proc.exe_path } else { "Indisponível (processo protegido do sistema)" },
        Rect::new(area.x + pad, y, inner_w, path_h),
        pal.text_muted,
        FontKind::UiRegular,
        10.5,
    );
    y += path_h + canvas.dp(8.0);

    // Command Line + Copy (cleanly wrapped + scrollable!)
    canvas.draw_text("Linha de comando", Rect::new(area.x + pad, y, inner_w - canvas.dp(56.0), canvas.dp(18.0)), pal.text_secondary, FontKind::UiSemibold, 11.0, TextAlign::Left);
    if let Some(ref cmd) = details.command_line {
        let cp_r = Rect::new(area.x + pad + inner_w - canvas.dp(56.0), y - canvas.dp(1.0), canvas.dp(56.0), canvas.dp(20.0));
        draw_copy_mini(canvas, ui, pal, cp_r, body, UiAction::CtxCopyText(cmd.clone()));
    }
    y += canvas.dp(20.0);
    let cmd_txt = details
        .command_line
        .as_deref()
        .unwrap_or("Indisponível (requer privilégios elevados para este processo)");
    let cmd_lines = ((cmd_txt.len() / 36).max(2).min(10)) as f32;
    let cmd_h = canvas.dp(cmd_lines * 15.0 + 10.0);
    canvas.draw_text_wrapped(cmd_txt, Rect::new(area.x + pad, y, inner_w, cmd_h), pal.text_muted, FontKind::UiRegular, 10.5);
    y += cmd_h + canvas.dp(12.0);

    let total_content_h = y - start_y + canvas.dp(12.0);
    ui.inspector_max_scroll_y = (total_content_h - body.h).max(0);
    ui.inspector_scroll_y = ui.inspector_scroll_y.clamp(0, ui.inspector_max_scroll_y);

    canvas.restore_clip(body_clip);

    // Subtle scrollbar thumb inside inspector when scrollable
    if ui.inspector_max_scroll_y > 0 {
        let thumb_h = ((body.h as f32 * (body.h as f32 / total_content_h as f32)).round() as i32)
            .clamp(canvas.dp(24.0), body.h - 4);
        let travel = (body.h - thumb_h - 4).max(1);
        let ty = body.y + 2 + ((ui.inspector_scroll_y as f32 / ui.inspector_max_scroll_y as f32) * travel as f32).round() as i32;
        canvas.fill_rounded_rect(Rect::new(area.right() - canvas.dp(5.0), ty, canvas.dp(3.0).max(2), thumb_h), 2.0, pal.border);
    }

    canvas.restore_clip(prev);
}

fn draw_insp_btn(
    canvas: &mut Canvas,
    ui: &mut UiState,
    pal: &Palette,
    r: Rect,
    clip: Rect,
    icon: &str,
    label: &str,
    enabled: bool,
    action: UiAction,
) {
    let hit = r.intersect(clip);
    let hov = enabled && hit.w > 0 && hit.h > 0 && ui.is_hovered(hit);
    canvas.fill_rounded_rect(r, canvas.dpf(4.0), if hov { pal.control_hover } else { pal.control_bg });
    canvas.stroke_rounded_rect(r, canvas.dpf(4.0), 1.0, pal.border);
    let col = if enabled { pal.text_primary } else { pal.text_muted };
    let iw = canvas.dp(18.0);
    canvas.draw_text(icon, Rect::new(r.x + canvas.dp(6.0), r.y, iw, r.h), col, FontKind::FluentIcon, 11.0, TextAlign::Center);
    canvas.draw_text(label, Rect::new(r.x + iw + canvas.dp(8.0), r.y, (r.w - iw - canvas.dp(12.0)).max(10), r.h), col, FontKind::UiRegular, 11.0, TextAlign::Left);
    if enabled && hit.w > 0 && hit.h > 0 {
        ui.add_hit(hit, action, None);
    }
}

fn draw_copy_mini(canvas: &mut Canvas, ui: &mut UiState, pal: &Palette, r: Rect, clip: Rect, action: UiAction) {
    let hit = r.intersect(clip);
    canvas.fill_rounded_rect(r, canvas.dpf(4.0), if hit.w > 0 && hit.h > 0 && ui.is_hovered(hit) { pal.control_hover } else { pal.control_bg });
    canvas.stroke_rounded_rect(r, canvas.dpf(4.0), 1.0, pal.border);
    let iw = canvas.dp(14.0);
    canvas.draw_text(IC_COPY, Rect::new(r.x + canvas.dp(4.0), r.y, iw, r.h), pal.text_secondary, FontKind::FluentIcon, 9.5, TextAlign::Center);
    canvas.draw_text("Copiar", Rect::new(r.x + iw + canvas.dp(4.0), r.y, r.w - iw - canvas.dp(6.0), r.h), pal.text_primary, FontKind::UiRegular, 10.0, TextAlign::Left);
    if hit.w > 0 && hit.h > 0 {
        ui.add_hit(hit, action, None);
    }
}

fn draw_toolbar_btn(
    canvas: &mut Canvas,
    ui: &mut UiState,
    pal: &Palette,
    r: Rect,
    icon: &str,
    label: &str,
    enabled: bool,
    active: bool,
    action: UiAction,
    tooltip: Option<&'static str>,
) {
    let hov = enabled && ui.is_hovered(r);
    if active {
        canvas.fill_rounded_rect(r, canvas.dpf(4.0), pal.accent.with_alpha(38));
        canvas.stroke_rounded_rect(r, canvas.dpf(4.0), 1.0, pal.accent.with_alpha(150));
    } else if hov {
        canvas.fill_rounded_rect(r, canvas.dpf(4.0), pal.control_hover);
    }
    let col = if !enabled {
        pal.text_muted
    } else if active {
        pal.accent
    } else {
        pal.text_primary
    };
    if label.is_empty() {
        canvas.draw_text(icon, r, col, FontKind::FluentIcon, 13.5, TextAlign::Center);
    } else {
        let ico_w = canvas.dp(24.0);
        canvas.draw_text(icon, Rect::new(r.x + canvas.dp(6.0), r.y, ico_w, r.h), col, FontKind::FluentIcon, 13.0, TextAlign::Center);
        canvas.draw_text(
            label,
            Rect::new(r.x + ico_w + canvas.dp(8.0), r.y, r.w - ico_w - canvas.dp(12.0), r.h),
            col,
            FontKind::UiRegular,
            12.0,
            TextAlign::Left,
        );
    }
    if enabled {
        ui.add_hit(r, action, tooltip);
    }
}

/// Fallback mini window icon used only if the OS generic `.exe` icon ever fails to load.
pub fn draw_default_proc_icon(canvas: &mut Canvas, r: Rect, pal: &Palette) {
    let bg = if pal.is_dark {
        Color::rgb(232, 236, 240)
    } else {
        Color::rgb(220, 226, 234)
    };
    canvas.fill_rounded_rect(r, canvas.dpf(2.0), bg);
    let top_h = (r.h / 4).max(2);
    canvas.fill_rect(Rect::new(r.x, r.y, r.w, top_h), Color::rgb(52, 118, 198));
    canvas.stroke_rect(r, Color::rgb(130, 145, 165));
}

fn compute_responsive_columns(canvas: &Canvas, start_x: i32, total_w: i32) -> Vec<ColSpec> {
    let dp_w = total_w as f32 / canvas.scale();

    let show_engine = dp_w >= 820.0;
    let show_status = dp_w >= 640.0;
    let show_net = dp_w >= 580.0;
    let show_disk = dp_w >= 500.0;

    let w_status = if show_status { canvas.dp(66.0) } else { 0 };
    let w_cpu = canvas.dp(74.0);
    let w_mem = canvas.dp(92.0);
    let w_disk = if show_disk { canvas.dp(82.0) } else { 0 };
    let w_net = if show_net { canvas.dp(82.0) } else { 0 };
    let w_gpu = canvas.dp(70.0);
    let w_eng = if show_engine {
        canvas.dp(140.0).min((total_w as f32 * 0.17) as i32)
    } else {
        0
    };

    let fixed = w_status + w_cpu + w_mem + w_disk + w_net + w_gpu + w_eng;
    let w_name = (total_w - fixed).max(canvas.dp(120.0));

    let mut cols = Vec::with_capacity(8);
    let mut x = start_x;
    cols.push(ColSpec { col: SortColumn::Name, label: "Nome", x, w: w_name, is_metric: false });
    x += w_name;
    if show_status {
        cols.push(ColSpec { col: SortColumn::Status, label: "Status", x, w: w_status, is_metric: false });
        x += w_status;
    }
    cols.push(ColSpec { col: SortColumn::Cpu, label: "CPU", x, w: w_cpu, is_metric: true });
    x += w_cpu;
    cols.push(ColSpec { col: SortColumn::Memory, label: "Memória", x, w: w_mem, is_metric: true });
    x += w_mem;
    if show_disk {
        cols.push(ColSpec { col: SortColumn::Disk, label: "Disco", x, w: w_disk, is_metric: true });
        x += w_disk;
    }
    if show_net {
        cols.push(ColSpec { col: SortColumn::Network, label: "Rede", x, w: w_net, is_metric: true });
        x += w_net;
    }
    cols.push(ColSpec { col: SortColumn::Gpu, label: "GPU", x, w: w_gpu, is_metric: true });
    x += w_gpu;
    if show_engine {
        cols.push(ColSpec { col: SortColumn::GpuEngine, label: "Mecanismo de GPU", x, w: w_eng, is_metric: false });
    }
    cols
}
