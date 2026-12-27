//! Native-feeling Windows 11 Dark/Light interactive modal dialogs:
//! 1. CPU Processor Affinity dialog (`Todos os processadores` + `CPU 0..N-1`)
//! 2. Process Note editor dialog
//! 3. Confirm End Task dialog
//! 4. File Lock Finder dialog (`Quem está travando este arquivo?`)

use crate::canvas::{Canvas, FontKind, Rect, TextAlign};
use crate::telemetry::TelemetryEngine;
use crate::theme::{Color, Palette};
use crate::ui::processes::draw_default_proc_icon;
use crate::ui::{
    TextFocus, UiAction, UiState, IC_CHECK, IC_CLOSE, IC_END_TASK, IC_FOLDER, IC_LOCK,
};
use crate::telemetry::icons::IconCache;

/// 1. Interactive Windows 11 CPU Affinity Modal Dialog (`GetProcessAffinityMask` / `SetProcessAffinityMask`)
pub fn render_affinity_dialog(canvas: &mut Canvas, ui: &mut UiState, pal: &Palette, full: Rect) {
    canvas.fill_rect(full, Color::rgba(0, 0, 0, if pal.is_dark { 150 } else { 95 }));
    ui.add_hit(full, UiAction::AffinityClose, None);

    let cpu_n = ui.affinity_dialog.cpu_count.clamp(1, 64);
    let ideal_dw = if cpu_n > 24 {
        canvas.dp(500.0)
    } else if cpu_n > 12 {
        canvas.dp(460.0)
    } else {
        canvas.dp(430.0)
    };
    let dw = ideal_dw.min(full.w - canvas.dp(24.0)).max(canvas.dp(280.0));
    let pad = canvas.dp(20.0);
    let grid_w = (dw - pad * 2 - canvas.dp(8.0)).max(canvas.dp(160.0));
    let min_col_w = canvas.dp(80.0);
    let max_cols = if cpu_n <= 4 {
        2
    } else if cpu_n <= 12 {
        3
    } else if cpu_n <= 24 {
        4
    } else {
        5
    };
    let cols = ((grid_w / min_col_w).max(2) as usize).min(max_cols).min(cpu_n);
    let rows = (cpu_n + cols - 1) / cols;
    let row_h = canvas.dp(28.0);
    let total_grid_h = rows as i32 * row_h;
    let view_grid_h = total_grid_h.min(canvas.dp(260.0));

    let err_h = if ui.affinity_dialog.error.is_some() { canvas.dp(22.0) } else { 0 };
    let dh = (canvas.dp(172.0) + view_grid_h + err_h).min(full.h - canvas.dp(20.0));
    let dr = Rect::new(full.x + (full.w - dw) / 2, full.y + (full.h - dh) / 2, dw, dh);
    let rad = canvas.dpf(8.0);

    canvas.fill_rounded_rect(dr, rad, pal.surface_alt);
    canvas.stroke_rounded_rect(dr, rad, 1.0, pal.border);
    ui.add_hit(dr, UiAction::NoOp, None);

    let mut y = dr.y + canvas.dp(16.0);

    canvas.draw_text(
        "Afinidade de processador",
        Rect::new(dr.x + pad, y, dw - pad * 2 - canvas.dp(30.0), canvas.dp(24.0)),
        pal.text_primary,
        FontKind::DisplaySemibold,
        17.0,
        TextAlign::Left,
    );
    let close_r = Rect::new(dr.right() - canvas.dp(36.0), y - canvas.dp(2.0), canvas.dp(26.0), canvas.dp(26.0));
    if ui.is_hovered(close_r) {
        canvas.fill_rounded_rect(close_r, canvas.dpf(4.0), pal.control_hover);
    }
    canvas.draw_text(IC_CLOSE, close_r, pal.text_secondary, FontKind::FluentIcon, 10.0, TextAlign::Center);
    ui.add_hit(close_r, UiAction::AffinityClose, None);
    y += canvas.dp(28.0);

    let sub = format!("Quais processadores podem executar {}?", ui.affinity_dialog.title);
    canvas.draw_text(
        &sub,
        Rect::new(dr.x + pad, y, dw - pad * 2, canvas.dp(20.0)),
        pal.text_secondary,
        FontKind::UiRegular,
        12.0,
        TextAlign::Left,
    );
    y += canvas.dp(26.0);

    // "<Todos os processadores>" checkbox
    let sys_mask = ui.affinity_dialog.sys_mask;
    let mask = ui.affinity_dialog.mask;
    let selected_mask = mask & sys_mask;
    let all_checked = sys_mask != 0 && selected_mask == sys_mask;
    let all_r = Rect::new(dr.x + pad, y, dw - pad * 2, canvas.dp(28.0));
    draw_checkbox_row(
        canvas,
        ui,
        pal,
        all_r,
        "<Todos os processadores>",
        all_checked,
        true,
        UiAction::AffinityToggleAll,
    );
    y += canvas.dp(30.0);
    canvas.fill_rect(Rect::new(dr.x + pad, y, dw - pad * 2, 1), pal.divider);
    y += canvas.dp(6.0);

    // Scrollable CPU 0 .. CPU N-1 grid (supports up to 64 CPUs even on 440x340 windows!)
    let foot_h = canvas.dp(52.0);
    let max_grid_bottom = dr.bottom() - foot_h - err_h - canvas.dp(6.0);
    let grid_view_h = (max_grid_bottom - y).max(row_h);
    let grid_rect = Rect::new(dr.x + pad, y, grid_w, grid_view_h);
    ui.modal_max_scroll_y = (total_grid_h - grid_view_h).max(0);
    ui.modal_scroll_y = ui.modal_scroll_y.clamp(0, ui.modal_max_scroll_y);

    let col_w = grid_w / cols as i32;
    let prev = canvas.set_clip(grid_rect);
    for i in 0..cpu_n {
        let bit = 1usize << i;
        let allowed = (sys_mask & bit) != 0;
        let checked = (mask & bit) != 0;
        let cx = grid_rect.x + (i % cols) as i32 * col_w;
        let cy = grid_rect.y + (i / cols) as i32 * row_h - ui.modal_scroll_y;
        if cy + row_h < grid_rect.y || cy > grid_rect.bottom() {
            continue;
        }
        let cr = Rect::new(cx, cy, (col_w - canvas.dp(4.0)).max(20), row_h);
        let hit_r = cr.intersect(grid_rect);
        draw_checkbox_row_clipped(
            canvas,
            ui,
            pal,
            cr,
            hit_r,
            &format!("CPU {}", i),
            checked,
            allowed,
            UiAction::AffinityToggleCpu(i),
        );
    }
    canvas.restore_clip(prev);

    // Mini scroll thumb indicator when >1 page of CPUs
    if ui.modal_max_scroll_y > 0 {
        let track_x = dr.right() - pad - canvas.dp(3.0);
        let thumb_h = ((grid_view_h as f32 * (grid_view_h as f32 / total_grid_h as f32)).round() as i32)
            .clamp(canvas.dp(20.0), grid_view_h);
        let travel = (grid_view_h - thumb_h).max(1);
        let ty = grid_rect.y + ((ui.modal_scroll_y as f32 / ui.modal_max_scroll_y as f32) * travel as f32).round() as i32;
        canvas.fill_rounded_rect(Rect::new(track_x, ty, canvas.dp(3.5).max(3), thumb_h), 2.0, pal.text_muted);
    }

    if let Some(ref err) = ui.affinity_dialog.error {
        canvas.draw_text(
            err,
            Rect::new(dr.x + pad, dr.bottom() - foot_h - err_h, dw - pad * 2, err_h),
            pal.danger,
            FontKind::UiRegular,
            11.5,
            TextAlign::Left,
        );
    }

    // Footer buttons + selected count
    let foot = Rect::new(dr.x + 1, dr.bottom() - foot_h, dw - 2, foot_h - 1);
    canvas.fill_rect(Rect::new(foot.x, foot.y, foot.w, 1), pal.divider);
    let bw = canvas.dp(92.0);
    let bh = canvas.dp(30.0);
    let by = foot.y + (foot_h - bh) / 2;
    let cancel_r = Rect::new(dr.right() - pad - bw, by, bw, bh);
    let ok_r = Rect::new(cancel_r.x - canvas.dp(8.0) - bw, by, bw, bh);

    let sel_cnt = selected_mask.count_ones() as usize;
    let total_allowed = (sys_mask.count_ones() as usize).max(1).min(cpu_n);
    let cnt_w = (ok_r.x - dr.x - pad - canvas.dp(8.0)).max(0);
    if cnt_w >= canvas.dp(60.0) {
        canvas.draw_text(
            &format!("{}/{} selecionados", sel_cnt, total_allowed),
            Rect::new(dr.x + pad, by, cnt_w, bh),
            if sel_cnt == 0 { pal.danger } else { pal.text_muted },
            FontKind::UiRegular,
            11.0,
            TextAlign::Left,
        );
    }

    let can_ok = sel_cnt > 0;
    let ok_bg = if !can_ok {
        pal.control_bg
    } else if ui.is_hovered(ok_r) {
        pal.accent.lerp(Color::rgb(255, 255, 255), 0.12)
    } else {
        pal.accent
    };
    canvas.fill_rounded_rect(ok_r, canvas.dpf(4.0), ok_bg);
    if !can_ok {
        canvas.stroke_rounded_rect(ok_r, canvas.dpf(4.0), 1.0, pal.border);
    }
    canvas.draw_text(
        "OK",
        ok_r,
        if can_ok { pal.accent_text } else { pal.text_muted },
        FontKind::UiSemibold,
        12.5,
        TextAlign::Center,
    );
    ui.add_hit(ok_r, UiAction::AffinityApply, None);

    canvas.fill_rounded_rect(cancel_r, canvas.dpf(4.0), if ui.is_hovered(cancel_r) { pal.control_hover } else { pal.control_bg });
    canvas.stroke_rounded_rect(cancel_r, canvas.dpf(4.0), 1.0, pal.border);
    canvas.draw_text("Cancelar", cancel_r, pal.text_primary, FontKind::UiRegular, 12.5, TextAlign::Center);
    ui.add_hit(cancel_r, UiAction::AffinityClose, None);
}

/// 2. Process Note Editor Modal Dialog
pub fn render_note_dialog(canvas: &mut Canvas, ui: &mut UiState, pal: &Palette, full: Rect) {
    canvas.fill_rect(full, Color::rgba(0, 0, 0, if pal.is_dark { 150 } else { 95 }));
    ui.add_hit(full, UiAction::NoteClose, None);

    let dw = canvas.dp(440.0).min(full.w - canvas.dp(28.0)).max(canvas.dp(280.0));
    let dh = canvas.dp(202.0).min(full.h - canvas.dp(24.0));
    let dr = Rect::new(full.x + (full.w - dw) / 2, full.y + (full.h - dh) / 2, dw, dh);
    let rad = canvas.dpf(8.0);

    canvas.fill_rounded_rect(dr, rad, pal.surface_alt);
    canvas.stroke_rounded_rect(dr, rad, 1.0, pal.border);
    ui.add_hit(dr, UiAction::NoteFocusInput, None);

    let pad = canvas.dp(20.0);
    let mut y = dr.y + canvas.dp(16.0);

    canvas.draw_text(
        &format!("Nota para {}", ui.note_dialog.display_name),
        Rect::new(dr.x + pad, y, dw - pad * 2 - canvas.dp(30.0), canvas.dp(24.0)),
        pal.text_primary,
        FontKind::DisplaySemibold,
        16.5,
        TextAlign::Left,
    );
    let close_r = Rect::new(dr.right() - canvas.dp(36.0), y - canvas.dp(2.0), canvas.dp(26.0), canvas.dp(26.0));
    if ui.is_hovered(close_r) {
        canvas.fill_rounded_rect(close_r, canvas.dpf(4.0), pal.control_hover);
    }
    canvas.draw_text(IC_CLOSE, close_r, pal.text_secondary, FontKind::FluentIcon, 10.0, TextAlign::Center);
    ui.add_hit(close_r, UiAction::NoteClose, None);
    y += canvas.dp(30.0);

    canvas.draw_text(
        &format!("Associada ao executável {} (salva em config.json):", ui.note_dialog.exe_name),
        Rect::new(dr.x + pad, y, dw - pad * 2, canvas.dp(20.0)),
        pal.text_secondary,
        FontKind::UiRegular,
        11.5,
        TextAlign::Left,
    );
    y += canvas.dp(26.0);

    let inp_h = canvas.dp(34.0);
    let inp_r = Rect::new(dr.x + pad, y, dw - pad * 2, inp_h);
    let focused = ui.focus == TextFocus::NoteDialog;
    canvas.fill_rounded_rect(inp_r, canvas.dpf(4.0), pal.surface_bg);
    canvas.stroke_rounded_rect(inp_r, canvas.dpf(4.0), 1.0, pal.border);
    if focused {
        canvas.fill_rect(Rect::new(inp_r.x + 2, inp_r.bottom() - canvas.dp(2.0), inp_r.w - 4, canvas.dp(2.0)), pal.accent);
    }
    let text_in = inp_r.inset(canvas.dp(8.0));
    if ui.note_dialog.text.is_empty() {
        canvas.draw_text("Ex.: Servidor local, App de trabalho, manter em GPU 1...", text_in, pal.text_muted, FontKind::UiRegular, 12.0, TextAlign::Left);
    } else {
        canvas.draw_text(&ui.note_dialog.text, text_in, pal.text_primary, FontKind::UiRegular, 12.5, TextAlign::Left);
    }
    if focused && ui.caret_visible {
        let tw = canvas.measure_text_width(&ui.note_dialog.text, FontKind::UiRegular, 12.5);
        let cx = (text_in.x + tw + 1).min(text_in.right() - 2);
        canvas.fill_rect(Rect::new(cx, inp_r.y + canvas.dp(6.0), canvas.dp(1.2).max(1), inp_r.h - canvas.dp(12.0)), pal.text_primary);
    }
    ui.add_hit(inp_r, UiAction::NoteFocusInput, None);

    // Footer
    let foot_h = canvas.dp(52.0);
    let foot = Rect::new(dr.x + 1, dr.bottom() - foot_h, dw - 2, foot_h - 1);
    canvas.fill_rect(Rect::new(foot.x, foot.y, foot.w, 1), pal.divider);
    let bw = canvas.dp(92.0);
    let bh = canvas.dp(30.0);
    let by = foot.y + (foot_h - bh) / 2;

    let clr_r = Rect::new(dr.x + pad, by, canvas.dp(106.0), bh);
    canvas.fill_rounded_rect(clr_r, canvas.dpf(4.0), if ui.is_hovered(clr_r) { pal.control_hover } else { pal.control_bg });
    canvas.stroke_rounded_rect(clr_r, canvas.dpf(4.0), 1.0, pal.border);
    canvas.draw_text("Remover nota", clr_r, pal.text_secondary, FontKind::UiRegular, 11.5, TextAlign::Center);
    ui.add_hit(clr_r, UiAction::NoteClear, None);

    let cancel_r = Rect::new(dr.right() - pad - bw, by, bw, bh);
    let ok_r = Rect::new(cancel_r.x - canvas.dp(8.0) - bw, by, bw, bh);

    canvas.fill_rounded_rect(ok_r, canvas.dpf(4.0), if ui.is_hovered(ok_r) { pal.accent.lerp(Color::rgb(255, 255, 255), 0.12) } else { pal.accent });
    canvas.draw_text("Salvar", ok_r, pal.accent_text, FontKind::UiSemibold, 12.0, TextAlign::Center);
    ui.add_hit(ok_r, UiAction::NoteSave, None);

    canvas.fill_rounded_rect(cancel_r, canvas.dpf(4.0), if ui.is_hovered(cancel_r) { pal.control_hover } else { pal.control_bg });
    canvas.stroke_rounded_rect(cancel_r, canvas.dpf(4.0), 1.0, pal.border);
    canvas.draw_text("Cancelar", cancel_r, pal.text_primary, FontKind::UiRegular, 12.0, TextAlign::Center);
    ui.add_hit(cancel_r, UiAction::NoteClose, None);
}

/// 3. Optional Confirmation Dialog before Ending Process (Argus-inspired safety setting!)
pub fn render_confirm_end_dialog(canvas: &mut Canvas, ui: &mut UiState, pal: &Palette, full: Rect) {
    canvas.fill_rect(full, Color::rgba(0, 0, 0, if pal.is_dark { 155 } else { 95 }));
    ui.add_hit(full, UiAction::ConfirmEndClose, None);

    let dw = canvas.dp(420.0).min(full.w - canvas.dp(24.0)).max(canvas.dp(280.0));
    let dh = canvas.dp(220.0).min(full.h - canvas.dp(20.0));
    let dr = Rect::new(full.x + (full.w - dw) / 2, full.y + (full.h - dh) / 2, dw, dh);
    let rad = canvas.dpf(8.0);

    canvas.fill_rounded_rect(dr, rad, pal.surface_alt);
    canvas.stroke_rounded_rect(dr, rad, 1.0, pal.border);
    ui.add_hit(dr, UiAction::NoOp, None);

    let pad = canvas.dp(20.0);
    let mut y = dr.y + canvas.dp(16.0);

    canvas.draw_text(
        &ui.confirm_end_dialog.title,
        Rect::new(dr.x + pad, y, dw - pad * 2, canvas.dp(26.0)),
        pal.text_primary,
        FontKind::DisplaySemibold,
        17.0,
        TextAlign::Left,
    );
    y += canvas.dp(32.0);

    canvas.draw_text_wrapped(
        &ui.confirm_end_dialog.subtitle,
        Rect::new(dr.x + pad, y, dw - pad * 2, canvas.dp(56.0)),
        pal.text_secondary,
        FontKind::UiRegular,
        12.0,
    );
    y += canvas.dp(62.0);

    let chk_r = Rect::new(dr.x + pad, y, dw - pad * 2, canvas.dp(26.0));
    draw_checkbox_row(
        canvas,
        ui,
        pal,
        chk_r,
        "Não perguntar novamente (desativar confirmação)",
        ui.confirm_end_dialog.dont_ask_again,
        true,
        UiAction::ConfirmEndToggleSkip,
    );

    let foot_h = canvas.dp(52.0);
    let foot = Rect::new(dr.x + 1, dr.bottom() - foot_h, dw - 2, foot_h - 1);
    canvas.fill_rect(Rect::new(foot.x, foot.y, foot.w, 1), pal.divider);
    let bw = canvas.dp(116.0);
    let bh = canvas.dp(30.0);
    let by = foot.y + (foot_h - bh) / 2;

    let cancel_r = Rect::new(dr.right() - pad - bw, by, bw, bh);
    let kill_r = Rect::new(cancel_r.x - canvas.dp(8.0) - bw, by, bw, bh);

    let kill_bg = if ui.is_hovered(kill_r) {
        pal.close_hover.lerp(Color::rgb(255, 255, 255), 0.12)
    } else {
        pal.close_hover
    };
    canvas.fill_rounded_rect(kill_r, canvas.dpf(4.0), kill_bg);
    canvas.draw_text("Finalizar", kill_r, Color::rgb(255, 255, 255), FontKind::UiSemibold, 12.5, TextAlign::Center);
    ui.add_hit(kill_r, UiAction::ConfirmEndExecute, None);

    canvas.fill_rounded_rect(cancel_r, canvas.dpf(4.0), if ui.is_hovered(cancel_r) { pal.control_hover } else { pal.control_bg });
    canvas.stroke_rounded_rect(cancel_r, canvas.dpf(4.0), 1.0, pal.border);
    canvas.draw_text("Cancelar", cancel_r, pal.text_primary, FontKind::UiRegular, 12.5, TextAlign::Center);
    ui.add_hit(cancel_r, UiAction::ConfirmEndClose, None);
}

/// 4. File Lock Finder Modal Dialog ("Quem está travando este arquivo?" via Restart Manager)
pub fn render_file_lock_dialog(
    canvas: &mut Canvas,
    ui: &mut UiState,
    engine: &TelemetryEngine,
    pal: &Palette,
    full: Rect,
) {
    canvas.fill_rect(full, Color::rgba(0, 0, 0, if pal.is_dark { 155 } else { 95 }));
    ui.add_hit(full, UiAction::FileLockClose, None);

    let dw = canvas.dp(540.0).min(full.w - canvas.dp(28.0)).max(canvas.dp(300.0));
    let dh = canvas.dp(380.0).min(full.h - canvas.dp(28.0)).max(canvas.dp(240.0));
    let dr = Rect::new(full.x + (full.w - dw) / 2, full.y + (full.h - dh) / 2, dw, dh);
    let rad = canvas.dpf(8.0);

    canvas.fill_rounded_rect(dr, rad, pal.surface_alt);
    canvas.stroke_rounded_rect(dr, rad, 1.0, pal.border);
    ui.add_hit(dr, UiAction::NoOp, None);

    let pad = canvas.dp(20.0);
    let mut y = dr.y + canvas.dp(16.0);

    let ico_r = Rect::new(dr.x + pad, y, canvas.dp(22.0), canvas.dp(24.0));
    canvas.draw_text(IC_LOCK, ico_r, pal.accent, FontKind::FluentIcon, 15.0, TextAlign::Left);
    canvas.draw_text(
        "Quem está travando este arquivo?",
        Rect::new(ico_r.right() + canvas.dp(4.0), y, dw - pad * 2 - canvas.dp(56.0), canvas.dp(24.0)),
        pal.text_primary,
        FontKind::DisplaySemibold,
        16.5,
        TextAlign::Left,
    );
    let close_r = Rect::new(dr.right() - canvas.dp(36.0), y - canvas.dp(2.0), canvas.dp(26.0), canvas.dp(26.0));
    if ui.is_hovered(close_r) {
        canvas.fill_rounded_rect(close_r, canvas.dpf(4.0), pal.control_hover);
    }
    canvas.draw_text(IC_CLOSE, close_r, pal.text_secondary, FontKind::FluentIcon, 10.0, TextAlign::Center);
    ui.add_hit(close_r, UiAction::FileLockClose, None);
    y += canvas.dp(34.0);

    // File path box + Choose button
    let btn_w = canvas.dp(136.0);
    let bar_h = canvas.dp(32.0);
    let path_r = Rect::new(dr.x + pad, y, (dw - pad * 2 - btn_w - canvas.dp(8.0)).max(80), bar_h);
    canvas.fill_rounded_rect(path_r, canvas.dpf(4.0), pal.surface_bg);
    canvas.stroke_rounded_rect(path_r, canvas.dpf(4.0), 1.0, pal.border);
    let path_txt = if ui.file_lock_dialog.file_path.is_empty() {
        "Nenhum arquivo selecionado..."
    } else {
        &ui.file_lock_dialog.file_path
    };
    canvas.draw_text(
        path_txt,
        path_r.inset(canvas.dp(8.0)),
        if ui.file_lock_dialog.file_path.is_empty() { pal.text_muted } else { pal.text_primary },
        FontKind::UiRegular,
        11.5,
        TextAlign::Left,
    );

    let pick_r = Rect::new(path_r.right() + canvas.dp(8.0), y, btn_w, bar_h);
    let pick_bg = if ui.is_hovered(pick_r) { pal.accent.lerp(Color::rgb(255, 255, 255), 0.12) } else { pal.accent };
    canvas.fill_rounded_rect(pick_r, canvas.dpf(4.0), pick_bg);
    canvas.draw_text(IC_FOLDER, Rect::new(pick_r.x + canvas.dp(8.0), pick_r.y, canvas.dp(18.0), pick_r.h), pal.accent_text, FontKind::FluentIcon, 12.0, TextAlign::Center);
    canvas.draw_text("Escolher arquivo", Rect::new(pick_r.x + canvas.dp(28.0), pick_r.y, pick_r.w - canvas.dp(32.0), pick_r.h), pal.accent_text, FontKind::UiSemibold, 11.5, TextAlign::Left);
    ui.add_hit(pick_r, UiAction::FileLockBrowse, None);
    y += bar_h + canvas.dp(12.0);

    // Results box
    let foot_h = canvas.dp(48.0);
    let list_r = Rect::new(dr.x + pad, y, dw - pad * 2, (dr.bottom() - foot_h - y - canvas.dp(8.0)).max(60));
    canvas.fill_rounded_rect(list_r, canvas.dpf(6.0), pal.surface_bg);
    canvas.stroke_rounded_rect(list_r, canvas.dpf(6.0), 1.0, pal.border);

    if let Some(ref err) = ui.file_lock_dialog.error {
        ui.modal_max_scroll_y = 0;
        canvas.draw_text_wrapped(err, list_r.inset(canvas.dp(14.0)), pal.danger, FontKind::UiRegular, 12.0);
    } else if !ui.file_lock_dialog.checked {
        ui.modal_max_scroll_y = 0;
        canvas.draw_text_wrapped(
            "Clique em \"Escolher arquivo\" para listar os processos que mantêm bloqueio ativo neste arquivo.",
            list_r.inset(canvas.dp(16.0)),
            pal.text_muted,
            FontKind::UiRegular,
            12.0,
        );
    } else if ui.file_lock_dialog.lockers.is_empty() {
        ui.modal_max_scroll_y = 0;
        canvas.draw_text_wrapped(
            "Nenhum processo está travando este arquivo no momento.",
            list_r.inset(canvas.dp(16.0)),
            pal.accent,
            FontKind::UiSemibold,
            12.5,
        );
    } else {
        let row_h = canvas.dp(38.0);
        let lockers = ui.file_lock_dialog.lockers.clone();
        let content_h = lockers.len() as i32 * row_h + canvas.dp(8.0);
        ui.modal_max_scroll_y = (content_h - list_r.h).max(0);
        ui.modal_scroll_y = ui.modal_scroll_y.clamp(0, ui.modal_max_scroll_y);

        let prev = canvas.set_clip(list_r.inset(2));
        let icache = engine.icon_cache();
        let self_pid = std::process::id();
        for (i, lk) in lockers.iter().enumerate() {
            let ry = list_r.y + canvas.dp(4.0) + i as i32 * row_h - ui.modal_scroll_y;
            if ry + row_h < list_r.y || ry > list_r.bottom() {
                continue;
            }
            let rr = Rect::new(list_r.x + canvas.dp(6.0), ry, list_r.w - canvas.dp(12.0), row_h - canvas.dp(2.0));
            if ui.is_hovered(rr.intersect(list_r)) {
                canvas.fill_rounded_rect(rr, canvas.dpf(4.0), pal.row_hover);
            }
            let ico_sz = canvas.dp(18.0);
            let ir = Rect::new(rr.x + canvas.dp(6.0), rr.y + (rr.h - ico_sz) / 2, ico_sz, ico_sz);
            let icon_key = engine
                .snapshot
                .processes
                .iter()
                .find(|p| p.pid == lk.pid)
                .map(|p| p.icon_key.as_str())
                .unwrap_or("");
            if let Some(px) = icache.get_or_default(icon_key) {
                canvas.blit_bgra_icon(ir, IconCache::SIZE, IconCache::SIZE, px);
            } else {
                draw_default_proc_icon(canvas, ir, pal);
            }

            let kill_w = canvas.dp(92.0);
            let kill_h = canvas.dp(26.0);
            let kill_r = Rect::new(rr.right() - kill_w - canvas.dp(4.0), rr.y + (rr.h - kill_h) / 2, kill_w, kill_h);
            let tx = ir.right() + canvas.dp(8.0);
            let tw = (kill_r.x - tx - canvas.dp(8.0)).max(60);
            let title = if lk.app_name.is_empty() {
                format!("PID {}", lk.pid)
            } else {
                lk.app_name.clone()
            };
            let sub = if lk.service_name.is_empty() {
                format!("PID {}  •  {}", lk.pid, lk.kind_pt)
            } else {
                format!("PID {}  •  Serviço: {}", lk.pid, lk.service_name)
            };
            canvas.draw_text(&title, Rect::new(tx, rr.y + canvas.dp(2.0), tw, canvas.dp(18.0)), pal.text_primary, FontKind::UiSemibold, 12.0, TextAlign::Left);
            canvas.draw_text(&sub, Rect::new(tx, rr.y + canvas.dp(19.0), tw, canvas.dp(15.0)), pal.text_secondary, FontKind::UiRegular, 10.5, TextAlign::Left);
            ui.add_hit(Rect::new(rr.x, rr.y, kill_r.x - rr.x - 4, rr.h).intersect(list_r), UiAction::FileLockGoToPid(lk.pid), Some("Ir para o processo"));

            let can_kill = lk.pid > 4 && lk.pid != self_pid;
            let khov = can_kill && ui.is_hovered(kill_r.intersect(list_r));
            canvas.fill_rounded_rect(kill_r, canvas.dpf(4.0), if khov { pal.close_hover } else { pal.control_bg });
            canvas.stroke_rounded_rect(kill_r, canvas.dpf(4.0), 1.0, if khov { pal.close_hover } else { pal.border });
            canvas.draw_text(
                IC_END_TASK,
                Rect::new(kill_r.x + canvas.dp(6.0), kill_r.y, canvas.dp(16.0), kill_r.h),
                if !can_kill { pal.text_muted } else if khov { Color::rgb(255, 255, 255) } else { pal.danger },
                FontKind::FluentIcon,
                11.0,
                TextAlign::Center,
            );
            canvas.draw_text(
                "Finalizar",
                Rect::new(kill_r.x + canvas.dp(24.0), kill_r.y, kill_r.w - canvas.dp(28.0), kill_r.h),
                if !can_kill { pal.text_muted } else if khov { Color::rgb(255, 255, 255) } else { pal.text_primary },
                FontKind::UiSemibold,
                11.0,
                TextAlign::Left,
            );
            if can_kill {
                ui.add_hit(kill_r.intersect(list_r), UiAction::FileLockKillPid(lk.pid), Some("Finalizar processo que está travando o arquivo"));
            }
        }
        canvas.restore_clip(prev);
        if ui.modal_max_scroll_y > 0 {
            let thumb_h = ((list_r.h as f32 * (list_r.h as f32 / content_h as f32)).round() as i32)
                .clamp(canvas.dp(20.0), list_r.h - 4);
            let travel = (list_r.h - thumb_h - 4).max(1);
            let ty = list_r.y + 2 + ((ui.modal_scroll_y as f32 / ui.modal_max_scroll_y as f32) * travel as f32).round() as i32;
            canvas.fill_rounded_rect(Rect::new(list_r.right() - canvas.dp(5.0), ty, canvas.dp(3.0).max(2), thumb_h), 2.0, pal.text_muted);
        }
    }

    // Footer
    let foot = Rect::new(dr.x + 1, dr.bottom() - foot_h, dw - 2, foot_h - 1);
    canvas.fill_rect(Rect::new(foot.x, foot.y, foot.w, 1), pal.divider);
    let bw = canvas.dp(96.0);
    let bh = canvas.dp(30.0);
    let close_btn = Rect::new(dr.right() - pad - bw, foot.y + (foot_h - bh) / 2, bw, bh);
    canvas.fill_rounded_rect(close_btn, canvas.dpf(4.0), if ui.is_hovered(close_btn) { pal.control_hover } else { pal.control_bg });
    canvas.stroke_rounded_rect(close_btn, canvas.dpf(4.0), 1.0, pal.border);
    canvas.draw_text("Fechar", close_btn, pal.text_primary, FontKind::UiRegular, 12.0, TextAlign::Center);
    ui.add_hit(close_btn, UiAction::FileLockClose, None);
}

fn draw_checkbox_row(
    canvas: &mut Canvas,
    ui: &mut UiState,
    pal: &Palette,
    r: Rect,
    label: &str,
    checked: bool,
    enabled: bool,
    action: UiAction,
) {
    draw_checkbox_row_clipped(canvas, ui, pal, r, r, label, checked, enabled, action);
}

fn draw_checkbox_row_clipped(
    canvas: &mut Canvas,
    ui: &mut UiState,
    pal: &Palette,
    r: Rect,
    hit_r: Rect,
    label: &str,
    checked: bool,
    enabled: bool,
    action: UiAction,
) {
    let hov = enabled && hit_r.w > 0 && hit_r.h > 0 && ui.is_hovered(hit_r);
    if hov {
        canvas.fill_rounded_rect(r, canvas.dpf(4.0), pal.control_hover.with_alpha(130));
    }
    let box_sz = canvas.dp(16.0);
    let box_r = Rect::new(r.x + canvas.dp(2.0), r.y + (r.h - box_sz) / 2, box_sz, box_sz);
    if checked {
        canvas.fill_rounded_rect(box_r, canvas.dpf(3.0), if enabled { pal.accent } else { pal.text_muted });
        canvas.draw_text(IC_CHECK, box_r, pal.accent_text, FontKind::FluentIcon, 10.0, TextAlign::Center);
    } else {
        canvas.fill_rounded_rect(box_r, canvas.dpf(3.0), pal.surface_bg);
        canvas.stroke_rounded_rect(box_r, canvas.dpf(3.0), 1.0, if enabled { pal.text_muted } else { pal.border });
    }
    canvas.draw_text(
        label,
        Rect::new(box_r.right() + canvas.dp(8.0), r.y, (r.w - box_sz - canvas.dp(12.0)).max(20), r.h),
        if enabled { pal.text_primary } else { pal.text_muted },
        FontKind::UiRegular,
        12.0,
        TextAlign::Left,
    );
    if enabled && hit_r.w > 0 && hit_r.h > 0 {
        ui.add_hit(hit_r, action, None);
    }
}
