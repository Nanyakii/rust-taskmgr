#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod canvas;
mod config;
mod format;
mod recorder;
mod telemetry;
mod theme;
mod ui;
mod win_util;

use crate::canvas::Canvas;
use crate::config::{AppConfig, ProcessRule, RefreshRate, WidgetDock};
use crate::recorder::TabRecorder;
use crate::telemetry::connections::{close_tcp_connection, ConnKey};
use crate::telemetry::filelock::find_file_lockers;
use crate::telemetry::processes::{
    get_exe_gpu_preference, get_process_affinity, move_process_to_gpu_and_restart,
    open_file_location, query_process_command_line, set_efficiency_mode_pids,
    set_exe_gpu_preference, set_priority_pids, set_process_affinity_pids, show_file_properties,
    suspend_resume_pids, terminate_pids, terminate_process_tree, GpuPreferenceMode, PriorityLevel,
};
use crate::telemetry::services::control_service;
use crate::telemetry::startup::set_startup_enabled;
use crate::telemetry::{SampleOptions, TelemetryEngine};
use crate::theme::{Palette, ThemeMode};
use crate::ui::performance::build_perf_summary_text;
use crate::ui::{
    render_frame, ConnSortCol, DetailsSortCol, NavTab, PerfDevice, RecordingUiState,
    SelectedProcessTarget, TextFocus, UiAction, UiState,
};
use crate::win_util::{
    apply_win11_dwm, browse_for_any_file, browse_for_executable, copy_to_clipboard,
    create_app_icon, create_user_shortcuts, get_live_widget_rect, install_taskmgr_replacement_direct,
    is_current_process_elevated, is_fullscreen_app_active, is_ifeo_taskmgr_invocation, lparam_point,
    open_in_notepad, open_native_taskmgr_once_direct, paste_from_clipboard,
    query_taskmgr_replace_status, relaunch_self_elevated, restore_taskmgr_replacement_direct,
    search_process_online, shell_execute_command, system_prefers_dark, to_wide, tray_icon_remove,
    tray_icon_update, trim_working_set, TaskMgrReplaceStatus, WM_TRAYICON,
};
use std::ptr::{null, null_mut};
use std::time::Instant;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, ClientToScreen, EndPaint, InvalidateRect, UpdateWindow, PAINTSTRUCT,
};
use windows_sys::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::HiDpi::{
    GetDpiForSystem, GetDpiForWindow, GetSystemMetricsForDpi, SetProcessDpiAwarenessContext,
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, ReleaseCapture, SetCapture, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT, VK_BACK,
    VK_CONTROL, VK_DELETE, VK_DOWN, VK_ESCAPE, VK_F5, VK_NEXT, VK_PRIOR, VK_RETURN, VK_UP,
};
const WM_MOUSELEAVE: u32 = 0x02A3;
const WM_ENTERSIZEMOVE: u32 = 0x0231;
const WM_EXITSIZEMOVE: u32 = 0x0232;
const WM_CAPTURECHANGED: u32 = 0x0215;
const WM_NCLBUTTONDBLCLK: u32 = 0x00A3;
const WM_NCRBUTTONUP: u32 = 0x00A5;
const WM_NCACTIVATE: u32 = 0x0086;
const WM_ACTIVATE_EXISTING: u32 = 0x8000 + 102; // WM_APP + 102

use windows_sys::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW,
    DestroyIcon, DestroyMenu, DestroyWindow, DispatchMessageW, FindWindowW, GetClientRect,
    GetCursorPos, GetMessageW, GetWindowLongPtrW, GetWindowRect, GetWindowThreadProcessId,
    IsIconic, IsWindow, IsWindowVisible, IsZoomed, KillTimer,
    LoadCursorW, PostMessageW, PostQuitMessage, RegisterClassExW, SetForegroundWindow,
    SetLayeredWindowAttributes, SetTimer, SetWindowLongPtrW, SetWindowPos, ShowWindow,
    TrackPopupMenu, TranslateMessage, CS_DBLCLKS, CS_HREDRAW, CS_VREDRAW, GWLP_USERDATA,
    GWL_EXSTYLE, GWL_STYLE, HICON, HMENU, HTBOTTOM, HTBOTTOMLEFT, HTBOTTOMRIGHT, HTCAPTION,
    HTCLIENT, HTLEFT, HTRIGHT, HTTOP, HTTOPLEFT, HTTOPRIGHT, HWND_NOTOPMOST, HWND_TOPMOST,
    IDC_ARROW, LWA_ALPHA, MF_CHECKED, MF_GRAYED, MF_POPUP, MF_SEPARATOR, MF_STRING, MINMAXINFO,
    MSG, NCCALCSIZE_PARAMS, SIZE_MAXIMIZED, SIZE_MINIMIZED, SM_CXFRAME, SM_CXPADDEDBORDER,
    SM_CYFRAME, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER,
    SWP_SHOWWINDOW, SW_HIDE, SW_MAXIMIZE, SW_MINIMIZE, SW_RESTORE, SW_SHOW, SW_SHOWNOACTIVATE,
    TPM_BOTTOMALIGN, TPM_LEFTALIGN, TPM_RETURNCMD, TPM_TOPALIGN, WM_CHAR, WM_CLOSE, WM_DESTROY,
    WM_DPICHANGED, WM_ERASEBKGND, WM_GETMINMAXINFO, WM_KEYDOWN, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN,
    WM_LBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_MOVE, WM_NCCALCSIZE, WM_NCHITTEST, WM_PAINT,
    WM_RBUTTONUP, WM_SIZE, WM_TIMER, WNDCLASSEXW, WS_CLIPCHILDREN, WS_EX_APPWINDOW, WS_EX_LAYERED,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_OVERLAPPEDWINDOW, WS_POPUP,
};

const TIMER_TELEMETRY: usize = 1;
const TIMER_CARET: usize = 2;
const TIMER_BOOTSTRAP: usize = 3;
const TIMER_STATUS_REFRESH: usize = 4;

const TRAY_CMD_OPEN: u32 = 1001;
const TRAY_CMD_WIDGET: u32 = 1002;
const TRAY_CMD_RUN: u32 = 1003;
const TRAY_CMD_EXIT: u32 = 1005;

struct App {
    hwnd: HWND,
    app_icon: HICON,
    cfg: AppConfig,
    engine: TelemetryEngine,
    ui: UiState,
    canvas: Canvas,
    tracking_mouse: bool,
    hidden_by_fullscreen: bool,
    in_tray: bool,
    bootstrap_ticks: u32,
    run_hist_idx: Option<usize>,
    in_mode_switch: bool,
    size_move_start: Option<RECT>,
    status_poll_ticks: u32,
    recorder: TabRecorder,
    last_log_path: Option<String>,
}

unsafe fn menu_add_item(hmenu: HMENU, id: u32, text: &str, checked: bool, enabled: bool) {
    let mut flags = MF_STRING;
    if checked {
        flags |= MF_CHECKED;
    }
    if !enabled {
        flags |= MF_GRAYED;
    }
    let w = to_wide(text);
    AppendMenuW(hmenu, flags, id as usize, w.as_ptr());
}

unsafe fn menu_add_sep(hmenu: HMENU) {
    AppendMenuW(hmenu, MF_SEPARATOR, 0, null());
}

unsafe fn menu_add_sub(parent: HMENU, sub: HMENU, text: &str, enabled: bool) {
    let mut flags = MF_POPUP;
    if !enabled {
        flags |= MF_GRAYED;
    }
    let w = to_wide(text);
    AppendMenuW(parent, flags, sub as usize, w.as_ptr());
}

impl App {
    fn is_dark(&self) -> bool {
        match self.cfg.theme {
            ThemeMode::Dark => true,
            ThemeMode::Light => false,
            ThemeMode::System => system_prefers_dark(),
        }
    }

    fn palette(&self) -> Palette {
        Palette::build(self.is_dark(), self.cfg.accent)
    }

    fn invalidate(&self) {
        if !self.hwnd.is_null() {
            unsafe {
                InvalidateRect(self.hwnd, null(), 0);
            }
        }
    }

    fn apply_dwm(&self) {
        let pal = self.palette();
        apply_win11_dwm(self.hwnd, pal.is_dark, pal.border, self.cfg.widget_mode);
    }

    fn client_to_screen(&self, cx: i32, cy: i32) -> (i32, i32) {
        unsafe {
            let mut pt = POINT { x: cx, y: cy };
            ClientToScreen(self.hwnd, &mut pt);
            (pt.x, pt.y)
        }
    }

    fn reset_telemetry_timer(&self) {
        unsafe {
            KillTimer(self.hwnd, TIMER_TELEMETRY);
            if self.recorder.is_active() {
                let ms = self.cfg.refresh_rate.interval_ms().unwrap_or(1000);
                SetTimer(self.hwnd, TIMER_TELEMETRY, ms, None);
            } else if self.in_tray {
                if self.cfg.tray_poll_ms > 0 {
                    SetTimer(self.hwnd, TIMER_TELEMETRY, self.cfg.tray_poll_ms, None);
                }
            } else if let Some(ms) = self.cfg.refresh_rate.interval_ms() {
                SetTimer(self.hwnd, TIMER_TELEMETRY, ms, None);
            }
        }
    }

    fn enter_tray_low_ram(&mut self) {
        self.in_tray = true;
        unsafe {
            ShowWindow(self.hwnd, SW_HIDE);
        }
        self.canvas.free_surface();
        self.engine.release_transient_caches();
        self.reset_telemetry_timer();
        trim_working_set();
    }

    fn restore_from_tray_or_minimized(&mut self) {
        let was_tray = self.in_tray;
        self.in_tray = false;
        unsafe {
            if IsWindowVisible(self.hwnd) == 0 {
                ShowWindow(self.hwnd, SW_SHOW);
            }
            if IsIconic(self.hwnd) != 0 {
                ShowWindow(self.hwnd, SW_RESTORE);
            }
            SetForegroundWindow(self.hwnd);
        }
        if was_tray {
            self.reset_telemetry_timer();
            self.sample_live_now(false);
        }
        self.invalidate();
    }

    fn sample_live_now(&mut self, force_gpu: bool) {
        let rec_tab = self.recorder.active_tab();
        let visible = unsafe { IsWindowVisible(self.hwnd) != 0 && IsIconic(self.hwnd) == 0 };
        if (!visible || self.in_tray) && rec_tab.is_none() {
            self.engine.sample_with(
                SampleOptions {
                    tray_lightweight: true,
                    ..Default::default()
                },
                &self.cfg.rules,
            );
            return;
        }
        let tab_needs_procs = |t: NavTab| {
            matches!(
                t,
                NavTab::Processes
                    | NavTab::Connections
                    | NavTab::AppHistory
                    | NavTab::Users
                    | NavTab::Details
            )
        };
        let need_procs = (!self.cfg.widget_mode && tab_needs_procs(self.ui.active_tab))
            || rec_tab.is_some_and(tab_needs_procs);
        let need_conns = (!self.cfg.widget_mode && self.ui.active_tab == NavTab::Connections)
            || rec_tab == Some(NavTab::Connections);
        let poll_gpu = force_gpu
            || self.cfg.widget_mode
            || self.ui.active_tab == NavTab::Performance
            || matches!(
                rec_tab,
                Some(NavTab::Performance | NavTab::Processes | NavTab::Details)
            );
        self.engine.sample_with(
            SampleOptions {
                include_processes: need_procs,
                include_connections: need_conns,
                poll_gpu_sensors: poll_gpu,
                tray_lightweight: false,
                fast_first_paint: false,
            },
            &self.cfg.rules,
        );
    }

    fn update_tray_tip(&self) {
        let s = &self.engine.snapshot;
        let tip = format!(
            "Gerenciador de Tarefas | CPU {} | RAM {} | GPU {}",
            format::fmt_pct_header(s.cpu.total_pct),
            format::fmt_pct_header(s.mem.used_pct),
            format::fmt_pct_header(s.header_gpu_pct)
        );
        tray_icon_update(self.hwnd, self.app_icon, &tip, false);
    }

    fn save_current_geometry(&mut self) {
        if self.in_mode_switch || self.hwnd.is_null() {
            return;
        }
        unsafe {
            if IsWindowVisible(self.hwnd) == 0 || IsIconic(self.hwnd) != 0 || IsZoomed(self.hwnd) != 0 {
                return;
            }
            let mut rc = RECT { left: 0, top: 0, right: 0, bottom: 0 };
            if GetWindowRect(self.hwnd, &mut rc) == 0 {
                return;
            }
            let scale = self.canvas.scale().max(1.0);
            let w_dp = ((rc.right - rc.left) as f32 / scale).round() as i32;
            let h_dp = ((rc.bottom - rc.top) as f32 / scale).round() as i32;
            if self.cfg.widget_mode {
                self.cfg.widget_w = w_dp.clamp(160, 1400);
                self.cfg.widget_h = h_dp.clamp(32, 700);
                if self.cfg.widget_dock == WidgetDock::Free {
                    self.cfg.widget_x = Some(rc.left);
                    self.cfg.widget_y = Some(rc.top);
                }
            } else {
                self.cfg.window_x = Some(rc.left);
                self.cfg.window_y = Some(rc.top);
                self.cfg.window_w = w_dp.clamp(440, 3840);
                self.cfg.window_h = h_dp.clamp(340, 2160);
            }
        }
    }

    fn apply_window_mode(&mut self, widget_mode: bool) {
        self.save_current_geometry();
        self.cfg.widget_mode = widget_mode;
        self.in_tray = false;
        self.ui.focus = TextFocus::None;
        self.hidden_by_fullscreen = false;
        self.in_mode_switch = true;

        unsafe {
            let dpi = GetDpiForWindow(self.hwnd).max(96);
            self.canvas.set_dpi(dpi);
            let scale = dpi as f32 / 96.0;

            if widget_mode {
                if IsZoomed(self.hwnd) != 0 {
                    ShowWindow(self.hwnd, SW_RESTORE);
                }
                let style = (WS_POPUP | WS_CLIPCHILDREN) as isize;
                let ex_style = (WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_LAYERED) as isize;
                SetWindowLongPtrW(self.hwnd, GWL_STYLE, style);
                SetWindowLongPtrW(self.hwnd, GWL_EXSTYLE, ex_style);
                SetLayeredWindowAttributes(self.hwnd, 0, self.cfg.widget_opacity, LWA_ALPHA);

                let des_w = (self.cfg.widget_w as f32 * scale).round() as i32;
                let des_h = (self.cfg.widget_h as f32 * scale).round() as i32;
                let dr = get_live_widget_rect(
                    self.hwnd,
                    self.cfg.widget_dock,
                    des_w,
                    des_h,
                    self.cfg.widget_x,
                    self.cfg.widget_y,
                    dpi,
                );
                self.apply_dwm();
                SetWindowPos(
                    self.hwnd,
                    HWND_TOPMOST,
                    dr.x,
                    dr.y,
                    dr.w,
                    dr.h,
                    SWP_FRAMECHANGED | SWP_SHOWWINDOW | SWP_NOACTIVATE,
                );
                self.canvas.ensure_size(dr.w, dr.h);
                self.engine.release_transient_caches();
                trim_working_set();
            } else {
                let style = (WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN) as isize;
                let ex_style = (WS_EX_APPWINDOW
                    | if self.cfg.always_on_top { WS_EX_TOPMOST } else { 0 })
                    as isize;
                SetWindowLongPtrW(self.hwnd, GWL_STYLE, style);
                SetWindowLongPtrW(self.hwnd, GWL_EXSTYLE, ex_style);

                let w = (self.cfg.window_w as f32 * scale).round() as i32;
                let h = (self.cfg.window_h as f32 * scale).round() as i32;
                let x = self.cfg.window_x.unwrap_or(100);
                let y = self.cfg.window_y.unwrap_or(80);
                let z = if self.cfg.always_on_top { HWND_TOPMOST } else { HWND_NOTOPMOST };
                self.apply_dwm();
                SetWindowPos(self.hwnd, z, x, y, w, h, SWP_FRAMECHANGED | SWP_SHOWWINDOW);
                SetForegroundWindow(self.hwnd);
                self.sample_live_now(self.ui.active_tab == NavTab::Performance);
            }
        }
        self.in_mode_switch = false;
        self.reset_telemetry_timer();
        self.cfg.save();
        self.invalidate();
    }

    fn reposition_widget_if_docked(&mut self) {
        if !self.cfg.widget_mode || self.hwnd.is_null() {
            return;
        }
        unsafe {
            let dpi = GetDpiForWindow(self.hwnd).max(96);
            let scale = dpi as f32 / 96.0;
            let des_w = (self.cfg.widget_w as f32 * scale).round() as i32;
            let des_h = (self.cfg.widget_h as f32 * scale).round() as i32;
            let dr = get_live_widget_rect(
                self.hwnd,
                self.cfg.widget_dock,
                des_w,
                des_h,
                self.cfg.widget_x,
                self.cfg.widget_y,
                dpi,
            );
            self.in_mode_switch = true;
            SetWindowPos(
                self.hwnd,
                HWND_TOPMOST,
                dr.x,
                dr.y,
                dr.w,
                dr.h,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
            self.in_mode_switch = false;
        }
        self.invalidate();
    }

    fn open_run_dialog(&mut self) {
        if self.cfg.widget_mode {
            self.apply_window_mode(false);
        }
        self.close_all_modals();
        self.ui.run_dialog.open = true;
        self.ui.run_dialog.error = None;
        self.ui.focus = TextFocus::RunDialog;
        self.run_hist_idx = None;
        unsafe {
            SetForegroundWindow(self.hwnd);
        }
        self.invalidate();
    }

    fn close_all_modals(&mut self) {
        self.ui.run_dialog.open = false;
        self.ui.affinity_dialog.open = false;
        self.ui.note_dialog.open = false;
        self.ui.confirm_end_dialog.open = false;
        self.ui.file_lock_dialog.open = false;
        self.ui.focus = TextFocus::None;
    }

    fn request_end_pids(&mut self, pids: Vec<u32>, tree_root: Option<u32>, label: String) {
        if pids.is_empty() && tree_root.is_none() {
            return;
        }
        if self.cfg.confirm_end_task {
            self.close_all_modals();
            self.ui.confirm_end_dialog.open = true;
            self.ui.confirm_end_dialog.pids = pids.clone();
            self.ui.confirm_end_dialog.tree_root = tree_root;
            self.ui.confirm_end_dialog.dont_ask_again = false;
            if tree_root.is_some() {
                self.ui.confirm_end_dialog.title = format!("Finalizar árvore de {}?", label);
                self.ui.confirm_end_dialog.subtitle =
                    "Este processo e todos os seus subprocessos serão encerrados imediatamente. Dados não salvos podem ser perdidos.".to_string();
            } else if pids.len() > 1 {
                self.ui.confirm_end_dialog.title = format!("Finalizar {} processos ({})?", pids.len(), label);
                self.ui.confirm_end_dialog.subtitle =
                    "Todos os processos deste grupo serão encerrados imediatamente. Dados não salvos podem ser perdidos.".to_string();
            } else {
                self.ui.confirm_end_dialog.title = format!("Finalizar {}?", label);
                self.ui.confirm_end_dialog.subtitle =
                    format!("O processo {} (PID {}) será encerrado imediatamente. Dados não salvos podem ser perdidos.", label, pids[0]);
            }
            self.invalidate();
        } else if let Some(root) = tree_root {
            match terminate_process_tree(root, &self.engine.snapshot.processes) {
                Ok(n) => {
                    self.ui.show_toast(format!("Árvore finalizada ({} processos).", n));
                    self.sample_live_now(false);
                }
                Err(e) => self.ui.show_toast(e),
            }
        } else {
            match terminate_pids(&pids) {
                Ok(n) => {
                    self.ui.show_toast(format!("Finalizado(s) {} processo(s).", n));
                    self.ui.selected_proc = SelectedProcessTarget::None;
                    self.ui.selected_detail_pid = None;
                    self.sample_live_now(false);
                }
                Err(e) => self.ui.show_toast(e),
            }
        }
    }

    fn open_more_menu(&mut self, click_x: i32, click_y: i32) {
        let (sx, sy) = self.client_to_screen(click_x, click_y);
        let actions = vec![
            (1u32, UiAction::ToggleWidgetMode),
            (2, UiAction::ToggleAlwaysOnTop),
            (3, UiAction::ToggleGroupProcesses),
            (4, UiAction::SetRefreshRate(RefreshRate::High)),
            (5, UiAction::SetRefreshRate(RefreshRate::Normal)),
            (6, UiAction::SetRefreshRate(RefreshRate::Low)),
            (7, UiAction::SetRefreshRate(RefreshRate::Paused)),
            (9, UiAction::OpenResourceMonitor),
            (10, UiAction::SelectTab(NavTab::Settings)),
            (11, UiAction::OpenFileLockFinder),
            (12, UiAction::ToggleInspector),
            (13, UiAction::OpenLastLog),
        ];
        let cmd = unsafe {
            let hmenu = CreatePopupMenu();
            if hmenu.is_null() {
                return;
            }
            menu_add_item(hmenu, 1, "Modo Widget Flutuante (Fixar barra)\tCtrl+W", self.cfg.widget_mode, true);
            menu_add_item(hmenu, 12, "Painel Detalhes do processo", self.ui.inspector_open, true);
            menu_add_item(hmenu, 2, "Sempre visível", self.cfg.always_on_top, true);
            menu_add_item(hmenu, 3, "Agrupar processos", self.cfg.group_processes, true);
            menu_add_sep(hmenu);
            let hrate = CreatePopupMenu();
            if !hrate.is_null() {
                menu_add_item(hrate, 4, "Alta (0,5s)", self.cfg.refresh_rate == RefreshRate::High, true);
                menu_add_item(hrate, 5, "Normal (1s)", self.cfg.refresh_rate == RefreshRate::Normal, true);
                menu_add_item(hrate, 6, "Baixa (2s)", self.cfg.refresh_rate == RefreshRate::Low, true);
                menu_add_item(hrate, 7, "Pausar atualização", self.cfg.refresh_rate == RefreshRate::Paused, true);
                menu_add_sub(hmenu, hrate, "Velocidade de atualização", true);
            }
            menu_add_sep(hmenu);
            menu_add_item(hmenu, 11, "Quem está travando este arquivo?...", false, true);
            menu_add_item(hmenu, 13, "Abrir último log no Bloco de Notas", false, self.last_log_path.is_some());
            menu_add_item(hmenu, 9, "Abrir Monitor de Recursos", false, true);
            menu_add_item(hmenu, 10, "Configurações...", false, true);

            SetForegroundWindow(self.hwnd);
            let chosen = TrackPopupMenu(hmenu, TPM_LEFTALIGN | TPM_TOPALIGN | TPM_RETURNCMD, sx, sy, 0, self.hwnd, null()) as u32;
            DestroyMenu(hmenu);
            chosen
        };
        if let Some((_, act)) = actions.into_iter().find(|(id, _)| *id == cmd) {
            self.execute_action(act, click_x, click_y);
        }
    }

    fn open_widget_menu_screen(&mut self, sx: i32, sy: i32) {
        let mut actions: Vec<(u32, UiAction)> = vec![
            (1, UiAction::ToggleWidgetMode),
            (2, UiAction::OpenRunDialog),
            (3, UiAction::WidgetPresetBar),
            (4, UiAction::WidgetPresetCard),
            (21, UiAction::ToggleWidgetSparklines),
            (22, UiAction::ToggleWidgetHideFullscreen),
            (23, UiAction::Close),
        ];
        let cmd = unsafe {
            let hmenu = CreatePopupMenu();
            if hmenu.is_null() {
                return;
            }
            menu_add_item(hmenu, 1, "Expandir Gerenciador completo", false, true);
            menu_add_item(hmenu, 2, "Executar nova tarefa...\tCtrl+N", false, true);
            menu_add_sep(hmenu);
            menu_add_item(hmenu, 3, "Formato Barra Compacta", self.cfg.widget_h <= 62, true);
            menu_add_item(hmenu, 4, "Formato Card com Gráficos", self.cfg.widget_h > 62, true);

            let hdock = CreatePopupMenu();
            if !hdock.is_null() {
                for (idx, dock) in WidgetDock::ALL.iter().enumerate() {
                    let id = 10 + idx as u32;
                    menu_add_item(hdock, id, dock.label_pt(), self.cfg.widget_dock == *dock, true);
                    actions.push((id, UiAction::SetWidgetDock(*dock)));
                }
                menu_add_sub(hmenu, hdock, "Fixar / Posição na tela", true);
            }

            let hop = CreatePopupMenu();
            if !hop.is_null() {
                for (idx, (val, lbl)) in [(204u8, "80%"), (230, "90%"), (245, "96%"), (255, "100%")].iter().enumerate() {
                    let id = 30 + idx as u32;
                    menu_add_item(hop, id, lbl, self.cfg.widget_opacity == *val, true);
                    actions.push((id, UiAction::SetWidgetOpacity(*val)));
                }
                menu_add_sub(hmenu, hop, "Opacidade", true);
            }

            menu_add_sep(hmenu);
            menu_add_item(hmenu, 21, "Mini-gráficos ao vivo", self.cfg.widget_show_sparklines, true);
            menu_add_item(hmenu, 22, "Ocultar em jogos tela cheia", self.cfg.widget_hide_on_fullscreen, true);
            menu_add_sep(hmenu);
            menu_add_item(hmenu, 23, "Fechar", false, true);

            let align = if matches!(
                self.cfg.widget_dock,
                WidgetDock::TaskbarLeft | WidgetDock::TaskbarCenter | WidgetDock::TaskbarRight | WidgetDock::AboveTaskbarRight
            ) {
                TPM_LEFTALIGN | TPM_BOTTOMALIGN | TPM_RETURNCMD
            } else {
                TPM_LEFTALIGN | TPM_TOPALIGN | TPM_RETURNCMD
            };
            SetForegroundWindow(self.hwnd);
            let chosen = TrackPopupMenu(hmenu, align, sx, sy, 0, self.hwnd, null()) as u32;
            DestroyMenu(hmenu);
            chosen
        };
        if let Some((_, act)) = actions.into_iter().find(|(id, _)| *id == cmd) {
            self.execute_action(act, 0, 0);
        }
    }

    /// Complete Windows 11 Native + Argus-enhanced Process Context Menu!
    fn open_process_context_menu(&mut self, click_x: i32, click_y: i32) {
        let pids = self.ui.selected_pids(&self.engine, self.cfg.group_processes);
        if pids.is_empty() {
            return;
        }
        let first_pid = pids[0];
        let proc_info = self.engine.snapshot.processes.iter().find(|p| p.pid == first_pid).cloned();
        let is_eff = pids.iter().any(|&pid| {
            self.engine
                .snapshot
                .processes
                .iter()
                .find(|p| p.pid == pid)
                .is_some_and(|p| p.efficiency_mode)
        });
        let is_susp = pids.iter().any(|&pid| {
            self.engine
                .snapshot
                .processes
                .iter()
                .find(|p| p.pid == pid)
                .is_some_and(|p| p.suspended)
        });
        let cur_prio = proc_info.as_ref().map(|p| p.priority_class).unwrap_or(0);
        let exe_path = proc_info.as_ref().map(|p| p.exe_path.clone()).unwrap_or_default();
        let exe_name = proc_info.as_ref().map(|p| p.exe_name.clone()).unwrap_or_default();
        let disp_name = proc_info.as_ref().map(|p| p.display_name.clone()).unwrap_or_default();
        let cur_gpu_pref = get_exe_gpu_preference(&exe_path);
        let has_path = !exe_path.is_empty();
        let is_pinned = self.cfg.is_pinned(&exe_name);
        let has_note = self.cfg.get_note(&exe_name).is_some();
        let existing_rule = self.cfg.find_rule(&exe_name).cloned();
        let has_rule = existing_rule.is_some();
        let can_ctrl = first_pid > 4 && first_pid != std::process::id();

        let gpu0_lbl = self
            .engine
            .snapshot
            .gpus
            .first()
            .map(|g| format!("GPU 0 ({})", ui::performance::shorten_gpu_name(&g.name)))
            .unwrap_or_else(|| "GPU 0 (Intel)".to_string());
        let gpu1_lbl = self
            .engine
            .snapshot
            .gpus
            .get(1)
            .map(|g| format!("GPU 1 ({})", ui::performance::shorten_gpu_name(&g.name)))
            .unwrap_or_else(|| "GPU 1 (GTX 1660 Ti)".to_string());

        let restart_pids: Vec<u32> = if has_path {
            let mut all_same: Vec<u32> = self
                .engine
                .snapshot
                .processes
                .iter()
                .filter(|p| p.exe_path.eq_ignore_ascii_case(&exe_path))
                .map(|p| p.pid)
                .collect();
            if all_same.is_empty() {
                pids.clone()
            } else {
                all_same.sort_unstable();
                all_same.dedup();
                all_same
            }
        } else {
            pids.clone()
        };

        let (sx, sy) = self.client_to_screen(click_x, click_y);
        let in_details = self.ui.active_tab == NavTab::Details;
        let actions: Vec<(u32, UiAction)> = vec![
            (1, UiAction::CtxEndTask(pids.clone())),
            (2, UiAction::CtxEndTree(first_pid)),
            (3, UiAction::CtxEfficiency(pids.clone(), !is_eff)),
            (4, UiAction::CtxSuspend(pids.clone(), !is_susp)),
            (5, UiAction::CtxOpenAffinity(pids.clone(), disp_name.clone())),
            (10, UiAction::CtxMoveToGpuAndRestart(restart_pids.clone(), exe_path.clone(), GpuPreferenceMode::HighPerformance)),
            (11, UiAction::CtxMoveToGpuAndRestart(restart_pids, exe_path.clone(), GpuPreferenceMode::PowerSaving)),
            (12, UiAction::CtxSetGpuPref(exe_path.clone(), GpuPreferenceMode::HighPerformance)),
            (13, UiAction::CtxSetGpuPref(exe_path.clone(), GpuPreferenceMode::PowerSaving)),
            (14, UiAction::CtxSetGpuPref(exe_path.clone(), GpuPreferenceMode::SystemDefault)),
            (20, UiAction::CtxPriority(pids.clone(), PriorityLevel::Realtime)),
            (21, UiAction::CtxPriority(pids.clone(), PriorityLevel::High)),
            (22, UiAction::CtxPriority(pids.clone(), PriorityLevel::AboveNormal)),
            (23, UiAction::CtxPriority(pids.clone(), PriorityLevel::Normal)),
            (24, UiAction::CtxPriority(pids.clone(), PriorityLevel::BelowNormal)),
            (25, UiAction::CtxPriority(pids.clone(), PriorityLevel::Low)),
            (30, if in_details { UiAction::CtxGoToProcess(first_pid) } else { UiAction::CtxGoToDetails(first_pid) }),
            (31, UiAction::CtxOpenLocation(exe_path.clone())),
            (32, UiAction::CtxProperties(exe_path.clone())),
            (33, UiAction::CtxSearchOnline(exe_name.clone())),
            (40, UiAction::CtxTogglePin(exe_name.clone())),
            (41, UiAction::CtxOpenNote(exe_name.clone(), disp_name.clone())),
            (42, UiAction::CtxSetAutoRule(exe_name.clone(), None, Some(true), None)),
            (43, UiAction::CtxSetAutoRule(exe_name.clone(), Some(PriorityLevel::High.to_win32()), None, None)),
            (44, UiAction::CtxSetAutoRule(exe_name.clone(), Some(PriorityLevel::BelowNormal.to_win32()), None, None)),
            (45, UiAction::CtxSetAutoRule(exe_name.clone(), None, None, Some(2))),
            (46, UiAction::CtxRemoveAutoRule(exe_name.clone())),
            (50, UiAction::CtxCopyText(disp_name.clone())),
            (51, UiAction::CtxCopyText(first_pid.to_string())),
            (52, UiAction::CtxCopyText(exe_path.clone())),
            (53, UiAction::CtxCopyCommandLine(first_pid)),
        ];

        let cmd = unsafe {
            let hmenu = CreatePopupMenu();
            if hmenu.is_null() {
                return;
            }
            let end_lbl = if pids.len() > 1 {
                format!("Finalizar {} processos", pids.len())
            } else {
                "Finalizar tarefa".to_string()
            };
            menu_add_item(hmenu, 1, &end_lbl, false, can_ctrl);
            menu_add_item(hmenu, 2, "Finalizar árvore de processos", false, can_ctrl);
            menu_add_item(
                hmenu,
                3,
                if is_eff { "Desativar Modo de eficiência" } else { "Modo de eficiência" },
                is_eff,
                can_ctrl,
            );
            menu_add_item(
                hmenu,
                4,
                if is_susp { "Retomar processo" } else { "Suspender processo" },
                is_susp,
                can_ctrl,
            );
            menu_add_sep(hmenu);

            // Affinity + Priority
            menu_add_item(hmenu, 5, "Definir afinidade de CPU...", false, first_pid > 4);
            let hprio = CreatePopupMenu();
            if !hprio.is_null() {
                for (id, lvl, lbl) in [
                    (20u32, PriorityLevel::Realtime, "Tempo real"),
                    (21, PriorityLevel::High, "Alta"),
                    (22, PriorityLevel::AboveNormal, "Acima do normal"),
                    (23, PriorityLevel::Normal, "Normal"),
                    (24, PriorityLevel::BelowNormal, "Abaixo do normal"),
                    (25, PriorityLevel::Low, "Baixa"),
                ] {
                    menu_add_item(hprio, id, lbl, cur_prio == lvl.to_win32(), true);
                }
                menu_add_sub(hmenu, hprio, "Definir prioridade", first_pid > 4);
            }
            menu_add_sep(hmenu);

            // Direct GPU 1 / GPU 0 switching + restart
            menu_add_item(hmenu, 10, &format!("Mover para {} e reiniciar", gpu1_lbl), false, has_path);
            menu_add_item(hmenu, 11, &format!("Mover para {} e reiniciar", gpu0_lbl), false, has_path);
            let hgpu = CreatePopupMenu();
            if !hgpu.is_null() {
                menu_add_item(hgpu, 12, &format!("{} — Alto desempenho", gpu1_lbl), cur_gpu_pref == GpuPreferenceMode::HighPerformance, has_path);
                menu_add_item(hgpu, 13, &format!("{} — Economia de energia", gpu0_lbl), cur_gpu_pref == GpuPreferenceMode::PowerSaving, has_path);
                menu_add_item(hgpu, 14, "Padrão do Windows", cur_gpu_pref == GpuPreferenceMode::SystemDefault, has_path);
                menu_add_sub(hmenu, hgpu, "Definir preferência de GPU", has_path);
            }
            menu_add_sep(hmenu);

            // Pin / Note / Auto Rules (Argus low-RAM features!)
            menu_add_item(hmenu, 40, if is_pinned { "Desafixar do topo" } else { "Fixar no topo" }, is_pinned, !exe_name.is_empty());
            menu_add_item(hmenu, 41, if has_note { "Editar nota..." } else { "Adicionar nota..." }, has_note, !exe_name.is_empty());
            let hrules = CreatePopupMenu();
            if !hrules.is_null() {
                let r_eco = existing_rule.as_ref().is_some_and(|r| r.enabled && r.efficiency_mode == Some(true));
                let r_hi = existing_rule.as_ref().is_some_and(|r| r.enabled && r.priority == Some(PriorityLevel::High.to_win32()));
                let r_lo = existing_rule.as_ref().is_some_and(|r| r.enabled && r.priority == Some(PriorityLevel::BelowNormal.to_win32()));
                let r_g1 = existing_rule.as_ref().is_some_and(|r| r.enabled && r.gpu_pref == Some(2));
                menu_add_item(hrules, 42, "Sempre iniciar em Modo de eficiência", r_eco, !exe_name.is_empty());
                menu_add_item(hrules, 43, "Sempre iniciar com prioridade Alta", r_hi, !exe_name.is_empty());
                menu_add_item(hrules, 44, "Sempre iniciar com prioridade Abaixo do normal", r_lo, !exe_name.is_empty());
                menu_add_item(hrules, 45, "Sempre preferir GPU 1 (Alto desempenho)", r_g1, has_path);
                if has_rule {
                    menu_add_sep(hrules);
                    menu_add_item(hrules, 46, "Remover regra automática", false, true);
                }
                menu_add_sub(hmenu, hrules, "Regras automáticas", !exe_name.is_empty());
            }
            menu_add_sep(hmenu);

            // Navigation & Shell actions
            menu_add_item(hmenu, 30, if in_details { "Ir para o processo" } else { "Ir para detalhes" }, false, true);
            menu_add_item(hmenu, 31, "Abrir local do arquivo", false, has_path);
            menu_add_item(hmenu, 32, "Propriedades", false, has_path);
            menu_add_item(hmenu, 33, "Pesquisar online", false, !exe_name.is_empty());
            menu_add_sep(hmenu);

            // Copy submenu
            let hcopy = CreatePopupMenu();
            if !hcopy.is_null() {
                menu_add_item(hcopy, 50, &format!("Copiar nome ({})", disp_name), false, true);
                menu_add_item(hcopy, 51, &format!("Copiar PID ({})", first_pid), false, true);
                menu_add_item(hcopy, 52, "Copiar caminho", false, has_path);
                menu_add_item(hcopy, 53, "Copiar linha de comando", false, first_pid > 4);
                menu_add_sub(hmenu, hcopy, "Copiar", true);
            }

            SetForegroundWindow(self.hwnd);
            let chosen = TrackPopupMenu(hmenu, TPM_LEFTALIGN | TPM_TOPALIGN | TPM_RETURNCMD, sx, sy, 0, self.hwnd, null()) as u32;
            DestroyMenu(hmenu);
            chosen
        };
        if let Some((_, act)) = actions.into_iter().find(|(id, _)| *id == cmd) {
            self.execute_action(act, click_x, click_y);
        }
    }

    fn open_connection_context_menu(&mut self, ckey: &ConnKey, click_x: i32, click_y: i32) {
        let Some(conn) = self
            .engine
            .snapshot
            .connections
            .iter()
            .find(|c| c.identity_key() == *ckey)
            .cloned()
        else {
            return;
        };
        let (sx, sy) = self.client_to_screen(click_x, click_y);
        let can_close = conn.can_close_tcp();
        let has_remote = !conn.remote_addr.is_empty();
        let cmd = unsafe {
            let hmenu = CreatePopupMenu();
            if hmenu.is_null() {
                return;
            }
            menu_add_item(hmenu, 1, "Fechar conexão TCP", false, can_close);
            menu_add_sep(hmenu);
            menu_add_item(hmenu, 2, "Ir para o processo", false, conn.pid > 0);
            menu_add_item(hmenu, 3, "Ir para detalhes", false, conn.pid > 0);
            menu_add_sep(hmenu);
            menu_add_item(hmenu, 4, &format!("Copiar remoto ({})", conn.remote_endpoint()), false, has_remote);
            menu_add_item(hmenu, 5, &format!("Copiar local ({})", conn.local_endpoint()), false, true);
            menu_add_sep(hmenu);
            menu_add_item(hmenu, 6, &format!("Finalizar processo ({})", conn.process_name), false, conn.pid > 4);

            SetForegroundWindow(self.hwnd);
            let chosen = TrackPopupMenu(hmenu, TPM_LEFTALIGN | TPM_TOPALIGN | TPM_RETURNCMD, sx, sy, 0, self.hwnd, null()) as u32;
            DestroyMenu(hmenu);
            chosen
        };
        // Use exact cloned connection fields — NEVER a stale array index (connections refresh during menu open)!
        match cmd {
            1 => self.execute_action(
                UiAction::CloseTcpConn {
                    local_addr: conn.local_addr,
                    local_port: conn.local_port,
                    remote_addr: conn.remote_addr,
                    remote_port: conn.remote_port,
                },
                click_x,
                click_y,
            ),
            2 => self.execute_action(UiAction::CtxGoToProcess(conn.pid), click_x, click_y),
            3 => self.execute_action(UiAction::CtxGoToDetails(conn.pid), click_x, click_y),
            4 => self.execute_action(UiAction::CtxCopyText(conn.remote_endpoint()), click_x, click_y),
            5 => self.execute_action(UiAction::CtxCopyText(conn.local_endpoint()), click_x, click_y),
            6 => self.request_end_pids(vec![conn.pid], None, conn.process_name),
            _ => {}
        }
    }

    fn open_startup_context_menu(&mut self, idx: usize, click_x: i32, click_y: i32) {
        let Some(entry) = self.engine.snapshot.startup_apps.get(idx).cloned() else {
            return;
        };
        let (sx, sy) = self.client_to_screen(click_x, click_y);
        let cmd = unsafe {
            let hmenu = CreatePopupMenu();
            if hmenu.is_null() {
                return;
            }
            menu_add_item(hmenu, 1, if entry.enabled { "Desabilitar" } else { "Habilitar" }, false, true);
            menu_add_item(hmenu, 2, "Copiar comando", false, !entry.command.is_empty());
            SetForegroundWindow(self.hwnd);
            let chosen = TrackPopupMenu(hmenu, TPM_LEFTALIGN | TPM_TOPALIGN | TPM_RETURNCMD, sx, sy, 0, self.hwnd, null()) as u32;
            DestroyMenu(hmenu);
            chosen
        };
        match cmd {
            1 => self.execute_action(UiAction::ToggleStartupIdx(idx), click_x, click_y),
            2 => self.execute_action(UiAction::CtxCopyText(entry.command), click_x, click_y),
            _ => {}
        }
    }

    fn open_service_context_menu(&mut self, idx: usize, click_x: i32, click_y: i32) {
        let Some(svc) = self.engine.snapshot.services.get(idx).cloned() else {
            return;
        };
        let (sx, sy) = self.client_to_screen(click_x, click_y);
        let cmd = unsafe {
            let hmenu = CreatePopupMenu();
            if hmenu.is_null() {
                return;
            }
            menu_add_item(hmenu, 1, "Iniciar", false, !svc.is_running());
            menu_add_item(hmenu, 2, "Parar", false, svc.is_running());
            menu_add_item(hmenu, 3, "Reiniciar", false, svc.is_running());
            menu_add_sep(hmenu);
            menu_add_item(hmenu, 4, "Ir para detalhes", false, svc.pid > 0);
            menu_add_item(hmenu, 5, &format!("Copiar nome ({})", svc.name), false, true);
            SetForegroundWindow(self.hwnd);
            let chosen = TrackPopupMenu(hmenu, TPM_LEFTALIGN | TPM_TOPALIGN | TPM_RETURNCMD, sx, sy, 0, self.hwnd, null()) as u32;
            DestroyMenu(hmenu);
            chosen
        };
        match cmd {
            1 => self.execute_action(UiAction::ControlService(svc.name, "start"), click_x, click_y),
            2 => self.execute_action(UiAction::ControlService(svc.name, "stop"), click_x, click_y),
            3 => self.execute_action(UiAction::ControlService(svc.name, "restart"), click_x, click_y),
            4 if svc.pid > 0 => self.execute_action(UiAction::CtxGoToDetails(svc.pid), click_x, click_y),
            5 => self.execute_action(UiAction::CtxCopyText(svc.name), click_x, click_y),
            _ => {}
        }
    }

    fn execute_action(&mut self, action: UiAction, click_x: i32, click_y: i32) {
        if !matches!(
            action,
            UiAction::FocusSearch
                | UiAction::RunDialogFocusInput
                | UiAction::RunDialogPickHistory(_)
                | UiAction::NoteFocusInput
                | UiAction::NoOp
        ) && !self.ui.any_modal_open()
        {
            self.ui.focus = TextFocus::None;
        }

        match action {
            UiAction::NoOp => return,
            UiAction::Minimize => {
                if self.cfg.minimize_to_tray {
                    self.enter_tray_low_ram();
                } else {
                    unsafe {
                        ShowWindow(self.hwnd, SW_MINIMIZE);
                    }
                }
            }
            UiAction::MaximizeRestore => unsafe {
                if IsZoomed(self.hwnd) != 0 {
                    ShowWindow(self.hwnd, SW_RESTORE);
                } else {
                    ShowWindow(self.hwnd, SW_MAXIMIZE);
                }
            },
            UiAction::Close => unsafe {
                PostMessageW(self.hwnd, WM_CLOSE, 0, 0);
            },
            UiAction::ToggleTabRecording => {
                if self.recorder.is_active() {
                    if let Some(done) = self.recorder.stop() {
                        self.ui.recording = None;
                        self.last_log_path = Some(done.path.to_string_lossy().to_string());
                        self.reset_telemetry_timer();
                        self.ui.show_toast_action(
                            format!("Log criado na Área de Trabalho: {} ({} amostras) — clique para abrir", done.file_name, done.samples),
                            UiAction::OpenLastLog,
                        );
                    }
                } else if self.ui.active_tab == NavTab::Settings {
                    self.ui.show_toast("Abra uma aba de monitoramento para gravar o log.");
                } else {
                    let tab = self.ui.active_tab;
                    if tab == NavTab::Connections && self.engine.snapshot.connections.is_empty() {
                        self.engine.refresh_connections();
                    } else if tab == NavTab::Startup && self.engine.snapshot.startup_apps.is_empty() {
                        self.engine.refresh_startup();
                    } else if tab == NavTab::Services && self.engine.snapshot.services.is_empty() {
                        self.engine.refresh_services();
                    }
                    match self.recorder.start(tab, self.cfg.refresh_rate.label_pt()) {
                        Ok(started_at) => {
                            self.ui.recording = Some(RecordingUiState {
                                tab,
                                started_at,
                                samples: 0,
                            });
                            self.record_current_sample();
                            self.reset_telemetry_timer();
                            self.ui.show_toast(format!(
                                "Gravando log de {}... Clique novamente para parar.",
                                tab.label_pt()
                            ));
                        }
                        Err(e) => {
                            self.ui.show_toast(format!("Erro ao iniciar gravação: {}", e));
                        }
                    }
                }
            }
            UiAction::OpenLastLog => {
                if let Some(ref p) = self.last_log_path {
                    open_in_notepad(self.hwnd, p);
                    self.ui.toast = None;
                    self.ui.toast_action = None;
                } else {
                    self.ui.show_toast("Nenhum log gravado nesta sessão ainda.");
                }
            }
            UiAction::ToggleWidgetMode => {
                let next = !self.cfg.widget_mode;
                self.apply_window_mode(next);
            }
            UiAction::FocusSearch => {
                self.ui.focus = TextFocus::Search;
                self.ui.caret_visible = true;
            }
            UiAction::ClearSearch => {
                self.ui.search_text.clear();
                self.ui.scroll_y = 0;
            }
            UiAction::ToggleNavExpanded => {
                self.cfg.nav_expanded = !self.cfg.nav_expanded;
                self.cfg.save();
            }
            UiAction::SelectTab(tab) => {
                if self.ui.active_tab != tab {
                    let prev = self.ui.active_tab;
                    self.ui.active_tab = tab;
                    self.ui.scroll_y = 0;
                    if prev == NavTab::Connections
                        && tab != NavTab::Connections
                        && self.recorder.active_tab() != Some(NavTab::Connections)
                    {
                        self.engine.release_transient_caches();
                    }
                    if tab == NavTab::Connections {
                        self.engine.refresh_connections();
                    } else if tab == NavTab::Startup && self.engine.snapshot.startup_apps.is_empty() {
                        self.engine.refresh_startup();
                    } else if tab == NavTab::Services && self.engine.snapshot.services.is_empty() {
                        self.engine.refresh_services();
                    } else if tab == NavTab::Settings {
                        self.ui.taskmgr_status = query_taskmgr_replace_status();
                    }
                }
            }
            UiAction::OpenRunDialog => self.open_run_dialog(),
            UiAction::ToggleInspector => {
                self.ui.inspector_open = !self.ui.inspector_open;
                self.ui.inspector_cache = None;
            }
            UiAction::OpenFileLockFinder => {
                self.close_all_modals();
                self.ui.modal_scroll_y = 0;
                self.ui.file_lock_dialog.open = true;
                self.ui.file_lock_dialog.error = None;
            }
            UiAction::EndSelectedTask => {
                let pids = self.ui.selected_pids(&self.engine, self.cfg.group_processes);
                if let Some(&first) = pids.first() {
                    let lbl = self
                        .engine
                        .snapshot
                        .processes
                        .iter()
                        .find(|p| p.pid == first)
                        .map(|p| p.display_name.clone())
                        .unwrap_or_else(|| format!("PID {}", first));
                    self.request_end_pids(pids, None, lbl);
                }
            }
            UiAction::ToggleSelectedEfficiency => {
                let pids = self.ui.selected_pids(&self.engine, self.cfg.group_processes);
                if !pids.is_empty() {
                    let any_eff = pids.iter().any(|&pid| {
                        self.engine
                            .snapshot
                            .processes
                            .iter()
                            .find(|p| p.pid == pid)
                            .is_some_and(|p| p.efficiency_mode)
                    });
                    match set_efficiency_mode_pids(&pids, !any_eff) {
                        Ok(_) => {
                            self.engine.invalidate_pid_status(&pids);
                            self.ui.show_toast(if !any_eff {
                                "Modo de eficiência ativado."
                            } else {
                                "Modo de eficiência desativado."
                            });
                            self.sample_live_now(false);
                        }
                        Err(e) => self.ui.show_toast(e),
                    }
                }
            }
            UiAction::OpenMoreMenu => self.open_more_menu(click_x, click_y),
            UiAction::OpenWidgetMenu => {
                let (sx, sy) = self.client_to_screen(click_x, click_y);
                self.open_widget_menu_screen(sx, sy);
            }
            UiAction::SortBy(col) => {
                if self.ui.sort_col == col {
                    self.ui.sort_desc = !self.ui.sort_desc;
                } else {
                    self.ui.sort_col = col;
                    self.ui.sort_desc = col != telemetry::processes::SortColumn::Name;
                }
                self.ui.scroll_y = 0;
            }
            UiAction::ToggleGroupExpand(key) => {
                if !self.ui.expanded_groups.remove(&key) {
                    self.ui.expanded_groups.insert(key);
                }
            }
            UiAction::SelectGroup(key) => {
                self.ui.selected_proc = SelectedProcessTarget::Group(key);
            }
            UiAction::SelectPid(pid) => {
                self.ui.selected_proc = SelectedProcessTarget::Pid(pid);
            }
            UiAction::CtxEndTask(pids) => {
                let lbl = pids
                    .first()
                    .and_then(|&fp| self.engine.snapshot.processes.iter().find(|p| p.pid == fp))
                    .map(|p| p.display_name.clone())
                    .unwrap_or_else(|| "processo".to_string());
                self.request_end_pids(pids, None, lbl);
            }
            UiAction::CtxEndTree(pid) => {
                let lbl = self
                    .engine
                    .snapshot
                    .processes
                    .iter()
                    .find(|p| p.pid == pid)
                    .map(|p| p.display_name.clone())
                    .unwrap_or_else(|| format!("PID {}", pid));
                self.request_end_pids(vec![pid], Some(pid), lbl);
            }
            UiAction::CtxEfficiency(pids, enable) => match set_efficiency_mode_pids(&pids, enable) {
                Ok(_) => {
                    self.engine.invalidate_pid_status(&pids);
                    self.ui.show_toast(if enable {
                        "Modo de eficiência ativado."
                    } else {
                        "Modo de eficiência desativado."
                    });
                    self.sample_live_now(false);
                }
                Err(e) => self.ui.show_toast(e),
            },
            UiAction::CtxSuspend(pids, suspend) => match suspend_resume_pids(&pids, suspend) {
                Ok(n) => {
                    self.ui.show_toast(if suspend {
                        format!("{} processo(s) suspenso(s).", n)
                    } else {
                        format!("{} processo(s) retomado(s).", n)
                    });
                    std::thread::sleep(std::time::Duration::from_millis(40));
                    self.sample_live_now(false);
                }
                Err(e) => self.ui.show_toast(e),
            },
            UiAction::CtxOpenAffinity(pids, title) => {
                if let Some(&first) = pids.first() {
                    match get_process_affinity(first) {
                        Ok((pm, sm)) => {
                            self.close_all_modals();
                            self.ui.modal_scroll_y = 0;
                            let cpu_count = self.engine.snapshot.cpu_static.logical_processors.clamp(1, 64) as usize;
                            self.ui.affinity_dialog.open = true;
                            self.ui.affinity_dialog.pids = pids;
                            self.ui.affinity_dialog.title = format!("{} (PID {})", title, first);
                            self.ui.affinity_dialog.mask = pm;
                            self.ui.affinity_dialog.sys_mask = sm;
                            self.ui.affinity_dialog.cpu_count = cpu_count;
                            self.ui.affinity_dialog.error = None;
                        }
                        Err(e) => self.ui.show_toast(e),
                    }
                }
            }
            UiAction::CtxPriority(pids, lvl) => match set_priority_pids(&pids, lvl) {
                Ok(_) => {
                    self.engine.invalidate_pid_status(&pids);
                    self.ui.show_toast("Prioridade alterada.");
                    self.sample_live_now(false);
                }
                Err(e) => self.ui.show_toast(e),
            },
            UiAction::CtxSetGpuPref(path, mode) => match set_exe_gpu_preference(&path, mode) {
                Ok(()) => {
                    self.ui.inspector_cache = None;
                    let label = match mode {
                        GpuPreferenceMode::HighPerformance => "GPU 1 definida! Reinicie o app para aplicar.",
                        GpuPreferenceMode::PowerSaving => "GPU 0 definida! Reinicie o app para aplicar.",
                        GpuPreferenceMode::SystemDefault => "Preferência de GPU restaurada para o padrão do Windows.",
                    };
                    self.ui.show_toast(label);
                }
                Err(e) => self.ui.show_toast(e),
            },
            UiAction::CtxMoveToGpuAndRestart(pids, path, mode) => {
                match move_process_to_gpu_and_restart(self.hwnd, &pids, &path, mode) {
                    Ok(()) => {
                        self.ui.inspector_cache = None;
                        let msg = match mode {
                            GpuPreferenceMode::HighPerformance => "Processo reiniciado na GPU 1 (Alto desempenho)!",
                            GpuPreferenceMode::PowerSaving => "Processo reiniciado na GPU 0 (Economia)!",
                            GpuPreferenceMode::SystemDefault => "Processo reiniciado no padrão de GPU do Windows!",
                        };
                        self.ui.show_toast(msg);
                        self.sample_live_now(true);
                    }
                    Err(e) => self.ui.show_toast(e),
                }
            }
            UiAction::CtxGoToDetails(pid) => {
                self.ui.active_tab = NavTab::Details;
                self.ui.search_text.clear();
                self.ui.selected_detail_pid = Some(pid);
                self.ui.selected_proc = SelectedProcessTarget::Pid(pid);
                self.ui.pending_scroll_to_selected = true;
            }
            UiAction::CtxGoToProcess(pid) => {
                self.ui.active_tab = NavTab::Processes;
                self.ui.search_text.clear();
                if let Some(p) = self.engine.snapshot.processes.iter().find(|p| p.pid == pid) {
                    let gk = format!(
                        "{}|{}",
                        p.exe_name.to_ascii_lowercase(),
                        p.display_name.to_ascii_lowercase()
                    );
                    if self.cfg.group_processes {
                        self.ui.expanded_groups.insert(gk);
                    }
                }
                self.ui.selected_proc = SelectedProcessTarget::Pid(pid);
                self.ui.pending_scroll_to_selected = true;
            }
            UiAction::CtxOpenLocation(path) => open_file_location(self.hwnd, &path),
            UiAction::CtxProperties(path) => show_file_properties(self.hwnd, &path),
            UiAction::CtxSearchOnline(name) => search_process_online(self.hwnd, &name),
            UiAction::CtxCopyText(txt) => {
                if copy_to_clipboard(self.hwnd, &txt) {
                    self.ui.show_toast("Copiado para a área de transferência.");
                }
            }
            UiAction::CtxCopyCommandLine(pid) => {
                if let Some(cmd) = query_process_command_line(pid) {
                    if copy_to_clipboard(self.hwnd, &cmd) {
                        self.ui.show_toast("Linha de comando copiada!");
                    }
                } else {
                    self.ui.show_toast("Linha de comando indisponível (pode exigir privilégios elevados).");
                }
            }
            UiAction::CtxTogglePin(exe_name) => {
                let pinned = self.cfg.toggle_pin(&exe_name);
                self.cfg.save();
                self.ui.show_toast(if pinned {
                    format!("{} fixado no topo!", exe_name)
                } else {
                    format!("{} desafixado do topo.", exe_name)
                });
            }
            UiAction::CtxOpenNote(exe_name, display_name) => {
                self.close_all_modals();
                let existing = self.cfg.get_note(&exe_name).unwrap_or("").to_string();
                self.ui.note_dialog.open = true;
                self.ui.note_dialog.exe_name = exe_name;
                self.ui.note_dialog.display_name = display_name;
                self.ui.note_dialog.text = existing;
                self.ui.focus = TextFocus::NoteDialog;
                self.ui.caret_visible = true;
            }
            UiAction::CtxSetAutoRule(exe_name, prio, eco, gpu) => {
                self.cfg.upsert_rule(ProcessRule {
                    exe_name: exe_name.clone(),
                    enabled: true,
                    priority: prio,
                    efficiency_mode: eco,
                    gpu_pref: gpu,
                });
                self.cfg.save();
                self.engine.mark_rules_changed();
                self.sample_live_now(false);
                self.ui.show_toast(format!("Regra automática salva para {}!", exe_name));
            }
            UiAction::CtxRemoveAutoRule(exe_name) => {
                if self.cfg.remove_rule_by_exe(&exe_name) {
                    self.cfg.save();
                    self.engine.mark_rules_changed();
                    self.ui.show_toast(format!("Regra automática removida para {}.", exe_name));
                }
            }
            // Performance
            UiAction::SelectPerfDevice(dev) => {
                self.ui.perf_device = dev;
            }
            UiAction::ToggleCpuLogicalView => {
                self.cfg.cpu_logical_view = !self.cfg.cpu_logical_view;
                self.cfg.save();
            }
            UiAction::CopyPerfSummary => {
                let text = build_perf_summary_text(&self.engine);
                if copy_to_clipboard(self.hwnd, &text) {
                    self.ui.show_toast("Resumo de desempenho copiado!");
                }
            }
            UiAction::OpenResourceMonitor => {
                let _ = shell_execute_command(self.hwnd, "perfmon.exe /res", false);
            }
            // Connections
            UiAction::SetConnFilter(f) => {
                self.ui.conn_filter = f;
                self.ui.scroll_y = 0;
            }
            UiAction::SortConnBy(col) => {
                if self.ui.conn_sort_col == col {
                    self.ui.conn_sort_desc = !self.ui.conn_sort_desc;
                } else {
                    self.ui.conn_sort_col = col;
                    self.ui.conn_sort_desc = matches!(col, ConnSortCol::Pid);
                }
                self.ui.scroll_y = 0;
            }
            UiAction::SelectConn(ckey) => {
                self.ui.selected_conn = Some(ckey);
            }
            UiAction::RefreshConnections => {
                self.engine.refresh_connections();
                self.ui.show_toast("Conexões atualizadas.");
            }
            UiAction::CloseTcpConn {
                local_addr,
                local_port,
                remote_addr,
                remote_port,
            } => match close_tcp_connection(&local_addr, local_port, &remote_addr, remote_port) {
                Ok(()) => {
                    self.engine.refresh_connections();
                    self.ui.show_toast(format!("Conexão TCP {}:{} fechada!", remote_addr, remote_port));
                }
                Err(e) => self.ui.show_toast(e),
            },
            // Other tabs
            UiAction::ClearAppHistory => {
                self.engine.clear_app_history();
                self.ui.show_toast("Histórico limpo.");
            }
            UiAction::SelectStartupIdx(idx) => {
                self.ui.selected_startup_idx = Some(idx);
            }
            UiAction::ToggleStartupIdx(idx) => {
                if let Some(entry) = self.engine.snapshot.startup_apps.get(idx).cloned() {
                    match set_startup_enabled(&entry, !entry.enabled) {
                        Ok(()) => {
                            self.engine.refresh_startup();
                            self.ui.show_toast(if !entry.enabled {
                                format!("{} habilitado na inicialização.", entry.name)
                            } else {
                                format!("{} desabilitado na inicialização.", entry.name)
                            });
                        }
                        Err(e) => self.ui.show_toast(e),
                    }
                }
            }
            UiAction::RefreshStartup => {
                self.engine.refresh_startup();
                self.ui.show_toast("Lista de inicialização atualizada.");
            }
            UiAction::SelectDetailPid(pid) => {
                self.ui.selected_detail_pid = Some(pid);
                self.ui.selected_proc = SelectedProcessTarget::Pid(pid);
            }
            UiAction::SortDetailsBy(col) => {
                if self.ui.details_sort_col == col {
                    self.ui.details_sort_desc = !self.ui.details_sort_desc;
                } else {
                    self.ui.details_sort_col = col;
                    self.ui.details_sort_desc = !matches!(col, DetailsSortCol::Name | DetailsSortCol::User | DetailsSortCol::Pid);
                }
                self.ui.scroll_y = 0;
            }
            UiAction::SelectServiceIdx(idx) => {
                self.ui.selected_service_idx = Some(idx);
            }
            UiAction::ControlService(name, act) => match control_service(self.hwnd, &name, act) {
                Ok(()) => self.ui.show_toast(format!("Comando '{}' enviado ao serviço {}.", act, name)),
                Err(e) => self.ui.show_toast(e),
            },
            UiAction::RefreshServices => {
                self.engine.refresh_services();
                self.ui.show_toast("Serviços atualizados.");
            }
            // Settings
            UiAction::SetTheme(mode) => {
                self.cfg.theme = mode;
                self.apply_dwm();
                self.cfg.save();
            }
            UiAction::SetAccent(preset) => {
                self.cfg.accent = preset;
                self.cfg.save();
            }
            UiAction::SetRefreshRate(rate) => {
                self.cfg.refresh_rate = rate;
                self.reset_telemetry_timer();
                self.cfg.save();
            }
            UiAction::ToggleAlwaysOnTop => {
                self.cfg.always_on_top = !self.cfg.always_on_top;
                if !self.cfg.widget_mode {
                    unsafe {
                        let z = if self.cfg.always_on_top { HWND_TOPMOST } else { HWND_NOTOPMOST };
                        SetWindowPos(self.hwnd, z, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE);
                    }
                }
                self.cfg.save();
            }
            UiAction::ToggleGroupProcesses => {
                self.cfg.group_processes = !self.cfg.group_processes;
                self.cfg.save();
            }
            UiAction::ToggleMinimizeToTray => {
                self.cfg.minimize_to_tray = !self.cfg.minimize_to_tray;
                self.cfg.save();
            }
            UiAction::ToggleConfirmEndTask => {
                self.cfg.confirm_end_task = !self.cfg.confirm_end_task;
                self.cfg.save();
            }
            UiAction::ToggleEscMinimizes => {
                self.cfg.esc_minimizes = !self.cfg.esc_minimizes;
                self.cfg.save();
            }
            UiAction::SetTrayPollMs(ms) => {
                self.cfg.tray_poll_ms = ms;
                self.cfg.save();
            }
            UiAction::ToggleRuleEnabled(idx) => {
                if let Some(r) = self.cfg.rules.get_mut(idx) {
                    r.enabled = !r.enabled;
                    self.cfg.save();
                    self.engine.mark_rules_changed();
                }
            }
            UiAction::RemoveRuleIdx(idx) => {
                if idx < self.cfg.rules.len() {
                    let removed = self.cfg.rules.remove(idx);
                    self.cfg.save();
                    self.engine.mark_rules_changed();
                    self.ui.show_toast(format!("Regra de {} removida.", removed.exe_name));
                }
            }
            UiAction::TaskMgrReplaceEnable => {
                let res = if is_current_process_elevated() {
                    install_taskmgr_replacement_direct()
                } else {
                    relaunch_self_elevated(self.hwnd, "--replace-taskmgr")
                };
                match res {
                    Ok(()) => {
                        self.ui.taskmgr_status = query_taskmgr_replace_status();
                        self.start_status_refresh_poll();
                        self.ui.show_toast("Substituição solicitada! Ctrl+Shift+Esc abrirá este Gerenciador.");
                    }
                    Err(e) => self.ui.show_toast(e),
                }
            }
            UiAction::TaskMgrReplaceRestore => {
                let res = if is_current_process_elevated() {
                    restore_taskmgr_replacement_direct()
                } else {
                    relaunch_self_elevated(self.hwnd, "--restore-taskmgr")
                };
                match res {
                    Ok(()) => {
                        self.ui.taskmgr_status = query_taskmgr_replace_status();
                        self.start_status_refresh_poll();
                        self.ui.show_toast("Restauração do Gerenciador da Microsoft solicitada!");
                    }
                    Err(e) => self.ui.show_toast(e),
                }
            }
            UiAction::TaskMgrOpenNativeOnce => {
                let status = query_taskmgr_replace_status();
                let res = if status == TaskMgrReplaceStatus::NativeMicrosoft || is_current_process_elevated() {
                    open_native_taskmgr_once_direct()
                } else {
                    relaunch_self_elevated(self.hwnd, "--open-native-taskmgr")
                };
                match res {
                    Ok(()) => self.ui.show_toast("Abrindo Gerenciador de Tarefas da Microsoft..."),
                    Err(e) => self.ui.show_toast(e),
                }
            }
            UiAction::SetWidgetDock(dock) => {
                self.cfg.widget_dock = dock;
                if matches!(dock, WidgetDock::TaskbarLeft | WidgetDock::TaskbarCenter | WidgetDock::TaskbarRight) {
                    self.cfg.widget_w = 480;
                    self.cfg.widget_h = 40;
                }
                self.cfg.save();
                if self.cfg.widget_mode {
                    self.reposition_widget_if_docked();
                } else {
                    self.ui.show_toast(format!("Encaixe definido: {}", dock.label_pt()));
                }
            }
            UiAction::SetWidgetOpacity(op) => {
                self.cfg.widget_opacity = op.clamp(160, 255);
                if self.cfg.widget_mode {
                    unsafe {
                        SetLayeredWindowAttributes(self.hwnd, 0, self.cfg.widget_opacity, LWA_ALPHA);
                    }
                }
                self.cfg.save();
            }
            UiAction::ToggleWidgetSparklines => {
                self.cfg.widget_show_sparklines = !self.cfg.widget_show_sparklines;
                self.cfg.save();
            }
            UiAction::ToggleWidgetHideFullscreen => {
                self.cfg.widget_hide_on_fullscreen = !self.cfg.widget_hide_on_fullscreen;
                self.cfg.save();
            }
            UiAction::WidgetPresetBar => {
                self.cfg.widget_w = 480;
                self.cfg.widget_h = 40;
                if self.cfg.widget_dock == WidgetDock::Free {
                    self.cfg.widget_dock = WidgetDock::TaskbarLeft;
                }
                self.cfg.save();
                if self.cfg.widget_mode {
                    self.reposition_widget_if_docked();
                } else {
                    self.apply_window_mode(true);
                }
            }
            UiAction::WidgetPresetCard => {
                self.cfg.widget_w = 348;
                self.cfg.widget_h = 192;
                if matches!(self.cfg.widget_dock, WidgetDock::TaskbarLeft | WidgetDock::TaskbarCenter | WidgetDock::TaskbarRight) {
                    self.cfg.widget_dock = WidgetDock::AboveTaskbarRight;
                }
                self.cfg.save();
                if self.cfg.widget_mode {
                    self.reposition_widget_if_docked();
                } else {
                    self.apply_window_mode(true);
                }
            }
            UiAction::TrimMemoryNow => {
                self.engine.release_transient_caches();
                trim_working_set();
                let (priv_b, ws_b) = win_util::self_memory_bytes();
                self.engine.snapshot.self_private_bytes = priv_b;
                self.engine.snapshot.self_ws_bytes = ws_b;
                self.ui.show_toast(format!(
                    "RAM otimizada! Ativa (WS): {} | Privada: {}",
                    format::fmt_bytes_human(ws_b),
                    format::fmt_bytes_human(priv_b)
                ));
            }
            UiAction::CreateShortcuts => match create_user_shortcuts() {
                Ok(msg) => self.ui.show_toast(msg),
                Err(e) => self.ui.show_toast(format!("Erro ao criar atalhos: {}", e)),
            },
            // Run Dialog
            UiAction::RunDialogFocusInput => {
                self.ui.focus = TextFocus::RunDialog;
                self.ui.caret_visible = true;
            }
            UiAction::RunDialogToggleAdmin => {
                self.ui.run_dialog.as_admin = !self.ui.run_dialog.as_admin;
            }
            UiAction::RunDialogBrowse => {
                if let Some(path) = browse_for_executable(self.hwnd) {
                    self.ui.run_dialog.text = path;
                    self.ui.run_dialog.error = None;
                    self.ui.focus = TextFocus::RunDialog;
                }
            }
            UiAction::RunDialogPickHistory(cmd) => {
                self.ui.run_dialog.text = cmd;
                self.ui.run_dialog.error = None;
                self.ui.focus = TextFocus::RunDialog;
            }
            UiAction::RunDialogExecute => {
                let cmd = self.ui.run_dialog.text.clone();
                let admin = self.ui.run_dialog.as_admin;
                match shell_execute_command(self.hwnd, &cmd, admin) {
                    Ok(()) => {
                        self.cfg.push_run_history(&cmd);
                        self.cfg.save();
                        self.ui.run_dialog.open = false;
                        self.ui.run_dialog.error = None;
                        self.ui.focus = TextFocus::None;
                        self.ui.show_toast(format!("Tarefa iniciada: {}", cmd.trim()));
                    }
                    Err(e) => {
                        self.ui.run_dialog.error = Some(e);
                    }
                }
            }
            UiAction::RunDialogClose => {
                self.ui.run_dialog.open = false;
                self.ui.run_dialog.error = None;
                self.ui.focus = TextFocus::None;
            }
            // Affinity Dialog
            UiAction::AffinityToggleAll => {
                let sm = self.ui.affinity_dialog.sys_mask;
                if (self.ui.affinity_dialog.mask & sm) == sm {
                    self.ui.affinity_dialog.mask = 0;
                } else {
                    self.ui.affinity_dialog.mask = sm;
                }
                self.ui.affinity_dialog.error = None;
            }
            UiAction::AffinityToggleCpu(cpu_idx) => {
                if cpu_idx < 64 {
                    let bit = 1usize << cpu_idx;
                    if (self.ui.affinity_dialog.sys_mask & bit) != 0 {
                        self.ui.affinity_dialog.mask ^= bit;
                        self.ui.affinity_dialog.error = None;
                    }
                }
            }
            UiAction::AffinityApply => {
                let mask = self.ui.affinity_dialog.mask & self.ui.affinity_dialog.sys_mask;
                if mask == 0 {
                    self.ui.affinity_dialog.error = Some("Selecione pelo menos um processador.".into());
                } else {
                    let pids = self.ui.affinity_dialog.pids.clone();
                    match set_process_affinity_pids(&pids, mask) {
                        Ok(n) => {
                            self.ui.affinity_dialog.open = false;
                            self.ui.inspector_cache = None;
                            self.ui.show_toast(format!("Afinidade de CPU aplicada ({} processo(s)).", n));
                        }
                        Err(e) => {
                            self.ui.affinity_dialog.error = Some(e);
                        }
                    }
                }
            }
            UiAction::AffinityClose => {
                self.ui.affinity_dialog.open = false;
                self.ui.affinity_dialog.error = None;
            }
            // Note Dialog
            UiAction::NoteFocusInput => {
                self.ui.focus = TextFocus::NoteDialog;
                self.ui.caret_visible = true;
            }
            UiAction::NoteSave => {
                let exe = self.ui.note_dialog.exe_name.clone();
                let txt = self.ui.note_dialog.text.clone();
                self.cfg.set_note(&exe, &txt);
                self.cfg.save();
                self.ui.note_dialog.open = false;
                self.ui.focus = TextFocus::None;
                self.ui.show_toast(if txt.trim().is_empty() {
                    "Nota removida."
                } else {
                    "Nota salva!"
                });
            }
            UiAction::NoteClear => {
                let exe = self.ui.note_dialog.exe_name.clone();
                self.cfg.set_note(&exe, "");
                self.cfg.save();
                self.ui.note_dialog.open = false;
                self.ui.focus = TextFocus::None;
                self.ui.show_toast("Nota removida.");
            }
            UiAction::NoteClose => {
                self.ui.note_dialog.open = false;
                self.ui.focus = TextFocus::None;
            }
            // Confirm End Dialog
            UiAction::ConfirmEndToggleSkip => {
                self.ui.confirm_end_dialog.dont_ask_again = !self.ui.confirm_end_dialog.dont_ask_again;
            }
            UiAction::ConfirmEndExecute => {
                let pids = self.ui.confirm_end_dialog.pids.clone();
                let tree = self.ui.confirm_end_dialog.tree_root;
                if self.ui.confirm_end_dialog.dont_ask_again {
                    self.cfg.confirm_end_task = false;
                    self.cfg.save();
                }
                self.ui.confirm_end_dialog.open = false;
                let res = if let Some(root) = tree {
                    terminate_process_tree(root, &self.engine.snapshot.processes)
                } else {
                    terminate_pids(&pids)
                };
                match res {
                    Ok(n) => {
                        self.ui.show_toast(format!("Finalizado(s) {} processo(s).", n));
                        self.ui.selected_proc = SelectedProcessTarget::None;
                        self.ui.selected_detail_pid = None;
                        self.sample_live_now(false);
                    }
                    Err(e) => self.ui.show_toast(e),
                }
            }
            UiAction::ConfirmEndClose => {
                self.ui.confirm_end_dialog.open = false;
            }
            // File Lock Dialog
            UiAction::FileLockBrowse => {
                if let Some(path) = browse_for_any_file(self.hwnd) {
                    self.ui.file_lock_dialog.file_path = path.clone();
                    match find_file_lockers(&path) {
                        Ok(lockers) => {
                            self.ui.file_lock_dialog.lockers = lockers;
                            self.ui.file_lock_dialog.error = None;
                            self.ui.file_lock_dialog.checked = true;
                        }
                        Err(e) => {
                            self.ui.file_lock_dialog.lockers.clear();
                            self.ui.file_lock_dialog.error = Some(e);
                            self.ui.file_lock_dialog.checked = true;
                        }
                    }
                }
            }
            UiAction::FileLockKillPid(pid) => match terminate_pids(&[pid]) {
                Ok(_) => {
                    self.ui.show_toast(format!("Processo PID {} finalizado!", pid));
                    std::thread::sleep(std::time::Duration::from_millis(120));
                    let p = self.ui.file_lock_dialog.file_path.clone();
                    if let Ok(lockers) = find_file_lockers(&p) {
                        self.ui.file_lock_dialog.lockers = lockers;
                    }
                    self.sample_live_now(false);
                }
                Err(e) => self.ui.show_toast(e),
            },
            UiAction::FileLockGoToPid(pid) => {
                self.ui.file_lock_dialog.open = false;
                self.execute_action(UiAction::CtxGoToProcess(pid), 0, 0);
            }
            UiAction::FileLockClose => {
                self.ui.file_lock_dialog.open = false;
            }
        }
        self.invalidate();
    }

    fn record_current_sample(&mut self) {
        let Some(rec_tab) = self.recorder.active_tab() else {
            return;
        };
        if rec_tab == NavTab::Startup {
            self.engine.refresh_startup();
        } else if rec_tab == NavTab::Services {
            self.engine.refresh_services();
        }
        match self.recorder.record_sample(&self.engine.snapshot, self.ui.conn_filter) {
            Ok(n) => {
                if let Some(ref mut r) = self.ui.recording {
                    r.samples = n;
                }
            }
            Err(e) => {
                let _ = self.recorder.stop();
                self.ui.recording = None;
                self.reset_telemetry_timer();
                self.ui.show_toast(format!("Gravação interrompida: {}", e));
            }
        }
    }

    fn start_status_refresh_poll(&mut self) {
        self.status_poll_ticks = 12; // Check every 400ms for ~4.8s after UAC prompt
        unsafe {
            SetTimer(self.hwnd, TIMER_STATUS_REFRESH, 400, None);
        }
    }

    fn show_tray_context_menu(&mut self) {
        unsafe {
            let hmenu = CreatePopupMenu();
            if hmenu.is_null() {
                return;
            }
            let add = |id: u32, text: &str| {
                let w = to_wide(text);
                AppendMenuW(hmenu, MF_STRING, id as usize, w.as_ptr());
            };
            add(TRAY_CMD_OPEN, "Abrir Gerenciador de Tarefas");
            add(
                TRAY_CMD_WIDGET,
                if self.cfg.widget_mode {
                    "Sair do Modo Widget Flutuante"
                } else {
                    "Fixar como Widget na Barra de Tarefas"
                },
            );
            add(TRAY_CMD_RUN, "Executar nova tarefa...");
            AppendMenuW(hmenu, MF_SEPARATOR, 0, null());
            add(TRAY_CMD_EXIT, "Sair");

            let mut pt = POINT { x: 0, y: 0 };
            GetCursorPos(&mut pt);
            SetForegroundWindow(self.hwnd);
            let cmd = TrackPopupMenu(
                hmenu,
                TPM_LEFTALIGN | TPM_BOTTOMALIGN | TPM_RETURNCMD,
                pt.x,
                pt.y,
                0,
                self.hwnd,
                null(),
            ) as u32;
            DestroyMenu(hmenu);

            match cmd {
                TRAY_CMD_OPEN => {
                    if self.cfg.widget_mode {
                        self.apply_window_mode(false);
                    } else {
                        self.restore_from_tray_or_minimized();
                    }
                }
                TRAY_CMD_WIDGET => {
                    let next = !self.cfg.widget_mode;
                    self.apply_window_mode(next);
                }
                TRAY_CMD_RUN => {
                    self.restore_from_tray_or_minimized();
                    self.open_run_dialog();
                }
                TRAY_CMD_EXIT => {
                    PostMessageW(self.hwnd, WM_CLOSE, 0, 0);
                }
                _ => {}
            }
        }
    }

    fn on_timer(&mut self, id: usize) {
        if id == TIMER_CARET {
            if self.ui.focus != TextFocus::None {
                self.ui.caret_visible = !self.ui.caret_visible;
                self.invalidate();
            } else if self.ui.recording.is_some() {
                self.invalidate();
            }
            return;
        }
        if id == TIMER_STATUS_REFRESH {
            let new_st = query_taskmgr_replace_status();
            let changed = new_st != self.ui.taskmgr_status;
            self.ui.taskmgr_status = new_st;
            self.status_poll_ticks = self.status_poll_ticks.saturating_sub(1);
            if changed || self.status_poll_ticks == 0 {
                unsafe {
                    KillTimer(self.hwnd, TIMER_STATUS_REFRESH);
                }
                if changed {
                    self.invalidate();
                }
            }
            return;
        }
        if id == TIMER_BOOTSTRAP {
            // Hydrates icons & attaches background-initialized PDH seamlessly right after instant ShowWindow!
            self.bootstrap_ticks += 1;
            let pdh_now = self.engine.poll_pdh_ready();
            let need_procs = !self.cfg.widget_mode
                && matches!(
                    self.ui.active_tab,
                    NavTab::Processes | NavTab::Connections | NavTab::AppHistory | NavTab::Users | NavTab::Details
                );
            let pending = if need_procs { self.engine.pending_meta_count() } else { 0 };
            if pending > 0 || pdh_now {
                self.sample_live_now(pdh_now);
                self.invalidate();
            }
            let remaining = if need_procs { self.engine.pending_meta_count() } else { 0 };
            if (pdh_now && remaining == 0) || self.bootstrap_ticks >= 35 {
                unsafe {
                    KillTimer(self.hwnd, TIMER_BOOTSTRAP);
                }
                trim_working_set();
            }
            return;
        }
        if id != TIMER_TELEMETRY {
            return;
        }

        // Widget mode fullscreen-game awareness & taskbar z-order keep-alive
        if self.cfg.widget_mode {
            if self.cfg.widget_hide_on_fullscreen {
                let fs = is_fullscreen_app_active();
                if fs && !self.hidden_by_fullscreen {
                    self.hidden_by_fullscreen = true;
                    unsafe {
                        ShowWindow(self.hwnd, SW_HIDE);
                    }
                    return;
                } else if !fs && self.hidden_by_fullscreen {
                    self.hidden_by_fullscreen = false;
                    unsafe {
                        ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
                    }
                }
            }
            if !self.hidden_by_fullscreen
                && matches!(
                    self.cfg.widget_dock,
                    WidgetDock::TaskbarLeft | WidgetDock::TaskbarCenter | WidgetDock::TaskbarRight
                )
            {
                unsafe {
                    SetWindowPos(
                        self.hwnd,
                        HWND_TOPMOST,
                        0,
                        0,
                        0,
                        0,
                        SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                    );
                }
            }
        }

        let visible = unsafe { IsWindowVisible(self.hwnd) != 0 && IsIconic(self.hwnd) == 0 };
        self.sample_live_now(false);
        if self.recorder.is_active() {
            self.record_current_sample();
        }
        self.update_tray_tip();
        if visible {
            self.invalidate();
        } else {
            trim_working_set();
        }
    }

    fn on_paint(&mut self) {
        unsafe {
            let mut ps: PAINTSTRUCT = std::mem::zeroed();
            let hdc = BeginPaint(self.hwnd, &mut ps);
            let mut rc = RECT { left: 0, top: 0, right: 0, bottom: 0 };
            GetClientRect(self.hwnd, &mut rc);
            let w = (rc.right - rc.left).max(1);
            let h = (rc.bottom - rc.top).max(1);
            self.ui.is_maximized = IsZoomed(self.hwnd) != 0;
            self.canvas.ensure_size(w, h);
            let pal = self.palette();
            render_frame(&mut self.canvas, &mut self.ui, &self.cfg, &self.engine, &pal);
            self.canvas.present(hdc);
            EndPaint(self.hwnd, &ps);
        }
    }

    fn on_nchittest(&self, sx: i32, sy: i32) -> isize {
        unsafe {
            let mut wr = RECT { left: 0, top: 0, right: 0, bottom: 0 };
            GetWindowRect(self.hwnd, &mut wr);
            let cx = sx - wr.left;
            let cy = sy - wr.top;
            let w = wr.right - wr.left;
            let h = wr.bottom - wr.top;

            let border = self.canvas.dp(4.0).max(4);
            let zoomed = IsZoomed(self.hwnd) != 0;

            if !zoomed && !self.ui.any_modal_open() {
                let left = cx < border;
                let right = cx >= w - border;
                let top = cy < border;
                let bottom = cy >= h - border;
                match (left, right, top, bottom) {
                    (true, _, true, _) => return HTTOPLEFT as isize,
                    (_, true, true, _) => return HTTOPRIGHT as isize,
                    (true, _, _, true) => return HTBOTTOMLEFT as isize,
                    (_, true, _, true) => return HTBOTTOMRIGHT as isize,
                    (true, _, _, _) => return HTLEFT as isize,
                    (_, true, _, _) => return HTRIGHT as isize,
                    (_, _, true, _) => return HTTOP as isize,
                    (_, _, _, true) => return HTBOTTOM as isize,
                    _ => {}
                }
            }

            let mut origin = POINT { x: 0, y: 0 };
            ClientToScreen(self.hwnd, &mut origin);
            let cl_x = sx - origin.x;
            let cl_y = sy - origin.y;

            if self.cfg.widget_mode {
                if self.ui.hit_test(cl_x, cl_y).is_none() {
                    return HTCAPTION as isize;
                }
                return HTCLIENT as isize;
            }

            if !self.ui.any_modal_open()
                && self.ui.titlebar_rect.contains(cl_x, cl_y)
                && self.ui.hit_test(cl_x, cl_y).is_none()
            {
                return HTCAPTION as isize;
            }
            HTCLIENT as isize
        }
    }

    fn on_keydown(&mut self, vk: u16) {
        let ctrl = unsafe { (GetKeyState(VK_CONTROL as i32) as u16 & 0x8000) != 0 };

        if ctrl {
            match vk as u8 as char {
                'F' | 'f' => {
                    if !self.cfg.widget_mode && !self.ui.any_modal_open() {
                        self.ui.focus = TextFocus::Search;
                        self.ui.caret_visible = true;
                        self.invalidate();
                    }
                    return;
                }
                'N' | 'n' => {
                    self.open_run_dialog();
                    return;
                }
                'W' | 'w' => {
                    self.execute_action(UiAction::ToggleWidgetMode, 0, 0);
                    return;
                }
                'V' | 'v' => {
                    if let Some(clip) = paste_from_clipboard(self.hwnd) {
                        let clean: String = clip.chars().filter(|c| !c.is_control()).take(260).collect();
                        match self.ui.focus {
                            TextFocus::Search => {
                                self.ui.search_text.push_str(&clean);
                                self.ui.scroll_y = 0;
                            }
                            TextFocus::RunDialog => {
                                self.ui.run_dialog.text.push_str(&clean);
                                self.ui.run_dialog.error = None;
                            }
                            TextFocus::NoteDialog => {
                                self.ui.note_dialog.text.push_str(&clean);
                                self.ui.note_dialog.text = self.ui.note_dialog.text.chars().take(160).collect();
                            }
                            TextFocus::None => {}
                        }
                        self.invalidate();
                    }
                    return;
                }
                'C' | 'c' => {
                    let text_to_copy = match self.ui.focus {
                        TextFocus::Search if !self.ui.search_text.is_empty() => Some(self.ui.search_text.clone()),
                        TextFocus::RunDialog if !self.ui.run_dialog.text.is_empty() => Some(self.ui.run_dialog.text.clone()),
                        TextFocus::NoteDialog if !self.ui.note_dialog.text.is_empty() => Some(self.ui.note_dialog.text.clone()),
                        _ => None,
                    };
                    if let Some(txt) = text_to_copy {
                        let _ = copy_to_clipboard(self.hwnd, &txt);
                    }
                    return;
                }
                _ => {}
            }
            if vk == VK_BACK {
                match self.ui.focus {
                    TextFocus::Search => {
                        self.ui.search_text.clear();
                        self.ui.scroll_y = 0;
                    }
                    TextFocus::RunDialog => {
                        self.ui.run_dialog.text.clear();
                        self.ui.run_dialog.error = None;
                    }
                    TextFocus::NoteDialog => {
                        self.ui.note_dialog.text.clear();
                    }
                    TextFocus::None => {}
                }
                self.invalidate();
                return;
            }
        }

        if vk == VK_F5 {
            self.sample_live_now(true);
            if self.ui.active_tab == NavTab::Startup {
                self.engine.refresh_startup();
            } else if self.ui.active_tab == NavTab::Services {
                self.engine.refresh_services();
            } else if self.ui.active_tab == NavTab::Connections {
                self.engine.refresh_connections();
            }
            self.invalidate();
            return;
        }

        if vk == VK_ESCAPE {
            if self.ui.any_modal_open() {
                self.close_all_modals();
            } else if !self.ui.search_text.is_empty() {
                self.ui.search_text.clear();
                self.ui.scroll_y = 0;
            } else if self.ui.focus == TextFocus::Search {
                self.ui.focus = TextFocus::None;
            } else if self.ui.inspector_open && self.ui.active_tab == NavTab::Processes {
                self.ui.inspector_open = false;
            } else if self.cfg.esc_minimizes && !self.cfg.widget_mode {
                self.execute_action(UiAction::Minimize, 0, 0);
                return;
            }
            self.invalidate();
            return;
        }

        if vk == VK_RETURN {
            if self.ui.run_dialog.open {
                self.execute_action(UiAction::RunDialogExecute, 0, 0);
                return;
            }
            if self.ui.note_dialog.open {
                self.execute_action(UiAction::NoteSave, 0, 0);
                return;
            }
            if self.ui.affinity_dialog.open {
                self.execute_action(UiAction::AffinityApply, 0, 0);
                return;
            }
            if self.ui.confirm_end_dialog.open {
                self.execute_action(UiAction::ConfirmEndExecute, 0, 0);
                return;
            }
        }

        if vk == VK_BACK {
            match self.ui.focus {
                TextFocus::Search => {
                    self.ui.search_text.pop();
                    self.ui.scroll_y = 0;
                    self.invalidate();
                }
                TextFocus::RunDialog => {
                    self.ui.run_dialog.text.pop();
                    self.ui.run_dialog.error = None;
                    self.invalidate();
                }
                TextFocus::NoteDialog => {
                    self.ui.note_dialog.text.pop();
                    self.invalidate();
                }
                TextFocus::None => {}
            }
            return;
        }

        if self.ui.run_dialog.open && (vk == VK_UP || vk == VK_DOWN) && !self.cfg.run_history.is_empty() {
            let len = self.cfg.run_history.len();
            let next = match (self.run_hist_idx, vk == VK_UP) {
                (None, true) => 0,
                (Some(i), true) => (i + 1) % len,
                (None, false) => len - 1,
                (Some(i), false) => (i + len - 1) % len,
            };
            self.run_hist_idx = Some(next);
            self.ui.run_dialog.text = self.cfg.run_history[next].clone();
            self.invalidate();
            return;
        }

        if self.ui.focus == TextFocus::None && !self.ui.any_modal_open() {
            if vk == VK_DELETE && matches!(self.ui.active_tab, NavTab::Processes | NavTab::Details) {
                self.execute_action(UiAction::EndSelectedTask, 0, 0);
            } else if vk == VK_PRIOR {
                self.ui.scroll_y = (self.ui.scroll_y - self.canvas.dp(240.0)).max(0);
                self.invalidate();
            } else if vk == VK_NEXT {
                self.ui.scroll_y = (self.ui.scroll_y + self.canvas.dp(240.0)).min(self.ui.max_scroll_y);
                self.invalidate();
            } else if vk == VK_UP {
                self.ui.scroll_y = (self.ui.scroll_y - self.canvas.dp(40.0)).max(0);
                self.invalidate();
            } else if vk == VK_DOWN {
                self.ui.scroll_y = (self.ui.scroll_y + self.canvas.dp(40.0)).min(self.ui.max_scroll_y);
                self.invalidate();
            }
        }
    }

    fn on_char(&mut self, ch: u32) {
        if ch < 32 || ch == 127 {
            return;
        }
        let Some(c) = char::from_u32(ch) else {
            return;
        };
        match self.ui.focus {
            TextFocus::Search => {
                if self.ui.search_text.len() < 128 {
                    self.ui.search_text.push(c);
                    self.ui.scroll_y = 0;
                    self.ui.caret_visible = true;
                    self.invalidate();
                }
            }
            TextFocus::RunDialog => {
                if self.ui.run_dialog.text.len() < 512 {
                    self.ui.run_dialog.text.push(c);
                    self.ui.run_dialog.error = None;
                    self.ui.caret_visible = true;
                    self.invalidate();
                }
            }
            TextFocus::NoteDialog => {
                if self.ui.note_dialog.text.chars().count() < 160 {
                    self.ui.note_dialog.text.push(c);
                    self.ui.caret_visible = true;
                    self.invalidate();
                }
            }
            TextFocus::None => {}
        }
    }
}

unsafe extern "system" fn wnd_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg == WM_NCCALCSIZE {
        let style = GetWindowLongPtrW(hwnd, GWL_STYLE) as u32;
        let is_popup = (style & WS_POPUP) != 0;
        if !is_popup {
            if wp != 0 && IsZoomed(hwnd) != 0 {
                let params = &mut *(lp as *mut NCCALCSIZE_PARAMS);
                let dpi = GetDpiForWindow(hwnd).max(96);
                let fx = GetSystemMetricsForDpi(SM_CXFRAME, dpi)
                    + GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi);
                let fy = GetSystemMetricsForDpi(SM_CYFRAME, dpi)
                    + GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi);
                params.rgrc[0].left += fx;
                params.rgrc[0].right -= fx;
                params.rgrc[0].top += fy;
                params.rgrc[0].bottom -= fy;
            }
            return 0;
        }
    }
    if msg == WM_NCACTIVATE && IsIconic(hwnd) == 0 {
        return DefWindowProcW(hwnd, msg, wp, -1);
    }

    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut App;
    if ptr.is_null() {
        return DefWindowProcW(hwnd, msg, wp, lp);
    }
    let app = &mut *ptr;

    match msg {
        WM_ACTIVATE_EXISTING => {
            if wp == 1 {
                if !app.cfg.widget_mode {
                    app.apply_window_mode(true);
                } else {
                    app.restore_from_tray_or_minimized();
                }
            } else if app.cfg.widget_mode {
                app.apply_window_mode(false);
            } else {
                app.restore_from_tray_or_minimized();
            }
            0
        }
        WM_NCHITTEST => {
            let (sx, sy) = lparam_point(lp);
            app.on_nchittest(sx, sy)
        }
        WM_GETMINMAXINFO => {
            let mmi = &mut *(lp as *mut MINMAXINFO);
            let scale = app.canvas.scale().max(1.0);
            if app.cfg.widget_mode {
                mmi.ptMinTrackSize.x = (160.0 * scale).round() as i32;
                mmi.ptMinTrackSize.y = (32.0 * scale).round() as i32;
            } else {
                mmi.ptMinTrackSize.x = (440.0 * scale).round() as i32;
                mmi.ptMinTrackSize.y = (340.0 * scale).round() as i32;
            }
            0
        }
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            app.on_paint();
            0
        }
        WM_SIZE => {
            let kind = wp as u32;
            if kind == SIZE_MINIMIZED {
                app.canvas.free_surface();
                if !app.recorder.is_active() {
                    app.engine.release_transient_caches();
                }
                if app.cfg.minimize_to_tray {
                    app.enter_tray_low_ram();
                } else {
                    trim_working_set();
                }
            } else {
                app.ui.is_maximized = kind == SIZE_MAXIMIZED;
                app.save_current_geometry();
                app.invalidate();
                UpdateWindow(hwnd);
            }
            0
        }
        WM_ENTERSIZEMOVE => {
            let mut rc = RECT { left: 0, top: 0, right: 0, bottom: 0 };
            if GetWindowRect(hwnd, &mut rc) != 0 {
                app.size_move_start = Some(rc);
            }
            0
        }
        WM_EXITSIZEMOVE => {
            if let Some(start) = app.size_move_start.take() {
                let mut end = RECT { left: 0, top: 0, right: 0, bottom: 0 };
                if app.cfg.widget_mode && !app.in_mode_switch && GetWindowRect(hwnd, &mut end) != 0 {
                    let same_size = (end.right - end.left) == (start.right - start.left)
                        && (end.bottom - end.top) == (start.bottom - start.top);
                    let moved = end.left != start.left || end.top != start.top;
                    if moved && same_size && app.cfg.widget_dock != WidgetDock::Free {
                        app.cfg.widget_dock = WidgetDock::Free;
                    }
                }
            }
            app.save_current_geometry();
            app.cfg.save();
            0
        }
        WM_MOVE => {
            app.save_current_geometry();
            0
        }
        WM_DPICHANGED => {
            let new_dpi = (wp & 0xFFFF) as u32;
            app.canvas.set_dpi(new_dpi);
            app.in_mode_switch = true;
            if app.cfg.widget_mode && app.cfg.widget_dock != WidgetDock::Free {
                app.reposition_widget_if_docked();
            } else {
                let suggested = &*(lp as *const RECT);
                SetWindowPos(
                    hwnd,
                    null_mut(),
                    suggested.left,
                    suggested.top,
                    suggested.right - suggested.left,
                    suggested.bottom - suggested.top,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
            }
            app.in_mode_switch = false;
            app.invalidate();
            0
        }
        WM_CAPTURECHANGED => {
            app.ui.dragging_scrollbar = false;
            0
        }
        WM_TIMER => {
            app.on_timer(wp);
            0
        }
        WM_MOUSEMOVE => {
            let (x, y) = lparam_point(lp);
            app.ui.hover_x = x;
            app.ui.hover_y = y;
            if !app.tracking_mouse {
                let mut tme = TRACKMOUSEEVENT {
                    cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                };
                TrackMouseEvent(&mut tme);
                app.tracking_mouse = true;
            }
            if app.ui.dragging_scrollbar && app.ui.scrollbar_rect.h > 0 {
                let track = app.ui.scrollbar_rect;
                let thumb_h = app.ui.scrollbar_thumb_rect.h.max(1);
                let travel = (track.h - thumb_h).max(1);
                let rel = (y - track.y - app.ui.drag_scroll_offset).clamp(0, travel);
                app.ui.scroll_y = ((rel as f32 / travel as f32) * app.ui.max_scroll_y as f32).round() as i32;
                app.ui.clamp_scroll();
            }
            app.invalidate();
            0
        }
        WM_MOUSELEAVE => {
            app.tracking_mouse = false;
            app.ui.hover_x = -1;
            app.ui.hover_y = -1;
            app.invalidate();
            0
        }
        WM_LBUTTONDOWN => {
            let (x, y) = lparam_point(lp);
            if !app.ui.any_modal_open() && app.ui.scrollbar_rect.contains(x, y) && app.ui.max_scroll_y > 0 {
                app.ui.dragging_scrollbar = true;
                if app.ui.scrollbar_thumb_rect.contains(x, y) {
                    app.ui.drag_scroll_offset = y - app.ui.scrollbar_thumb_rect.y;
                } else {
                    app.ui.drag_scroll_offset = app.ui.scrollbar_thumb_rect.h / 2;
                    let travel = (app.ui.scrollbar_rect.h - app.ui.scrollbar_thumb_rect.h).max(1);
                    let rel = (y - app.ui.scrollbar_rect.y - app.ui.drag_scroll_offset).clamp(0, travel);
                    app.ui.scroll_y = ((rel as f32 / travel as f32) * app.ui.max_scroll_y as f32).round() as i32;
                    app.ui.clamp_scroll();
                }
                SetCapture(hwnd);
                app.invalidate();
                return 0;
            }
            if let Some(act) = app.ui.hit_test(x, y).cloned() {
                app.execute_action(act, x, y);
            } else {
                if !app.ui.any_modal_open() {
                    app.ui.focus = TextFocus::None;
                }
                app.invalidate();
            }
            0
        }
        WM_LBUTTONUP => {
            if app.ui.dragging_scrollbar {
                app.ui.dragging_scrollbar = false;
                ReleaseCapture();
            }
            0
        }
        WM_NCLBUTTONDBLCLK => {
            if app.cfg.widget_mode {
                app.apply_window_mode(false);
                return 0;
            }
            DefWindowProcW(hwnd, msg, wp, lp)
        }
        WM_NCRBUTTONUP => {
            if app.cfg.widget_mode {
                let (sx, sy) = lparam_point(lp);
                app.open_widget_menu_screen(sx, sy);
                return 0;
            }
            DefWindowProcW(hwnd, msg, wp, lp)
        }
        WM_LBUTTONDBLCLK => {
            let (x, y) = lparam_point(lp);
            if app.cfg.widget_mode {
                if app.ui.hit_test(x, y).is_none() {
                    app.apply_window_mode(false);
                }
                return 0;
            }
            if let Some(UiAction::SelectGroup(k)) = app.ui.hit_test(x, y).cloned() {
                app.execute_action(UiAction::ToggleGroupExpand(k), x, y);
            }
            0
        }
        WM_RBUTTONUP => {
            let (x, y) = lparam_point(lp);
            if app.cfg.widget_mode {
                let (sx, sy) = app.client_to_screen(x, y);
                app.open_widget_menu_screen(sx, sy);
                return 0;
            }
            if app.ui.any_modal_open() {
                return 0;
            }
            if let Some(act) = app.ui.hit_test(x, y).cloned() {
                match act {
                    UiAction::SelectGroup(_) | UiAction::SelectPid(_) | UiAction::SelectDetailPid(_) => {
                        app.execute_action(act, x, y);
                        app.open_process_context_menu(x, y);
                    }
                    UiAction::ToggleGroupExpand(gk) => {
                        app.execute_action(UiAction::SelectGroup(gk), x, y);
                        app.open_process_context_menu(x, y);
                    }
                    UiAction::SelectConn(ckey) => {
                        app.execute_action(UiAction::SelectConn(ckey.clone()), x, y);
                        app.open_connection_context_menu(&ckey, x, y);
                    }
                    UiAction::SelectStartupIdx(idx) => {
                        app.execute_action(act, x, y);
                        app.open_startup_context_menu(idx, x, y);
                    }
                    UiAction::SelectServiceIdx(idx) => {
                        app.execute_action(act, x, y);
                        app.open_service_context_menu(idx, x, y);
                    }
                    _ => {}
                }
            }
            0
        }
        WM_MOUSEWHEEL => {
            let delta = ((wp >> 16) as u16) as i16 as i32;
            let step = app.canvas.dp(72.0);
            if app.ui.affinity_dialog.open || app.ui.file_lock_dialog.open {
                if app.ui.modal_max_scroll_y > 0 {
                    app.ui.modal_scroll_y = (app.ui.modal_scroll_y - (delta * step) / 120)
                        .clamp(0, app.ui.modal_max_scroll_y);
                    app.invalidate();
                }
            } else if !app.ui.any_modal_open() {
                if app.ui.inspector_open
                    && app.ui.inspector_rect.contains(app.ui.hover_x, app.ui.hover_y)
                    && app.ui.inspector_max_scroll_y > 0
                {
                    app.ui.inspector_scroll_y = (app.ui.inspector_scroll_y - (delta * step) / 120)
                        .clamp(0, app.ui.inspector_max_scroll_y);
                } else {
                    app.ui.scroll_y -= (delta * step) / 120;
                    app.ui.clamp_scroll();
                }
                app.invalidate();
            }
            0
        }
        WM_KEYDOWN => {
            app.on_keydown((wp & 0xFFFF) as u16);
            0
        }
        WM_CHAR => {
            app.on_char(wp as u32);
            0
        }
        WM_TRAYICON => {
            let ev = (lp & 0xFFFF) as u32;
            const WM_LBUTTONUP_EV: u32 = 0x0202;
            const WM_RBUTTONUP_EV: u32 = 0x0205;
            if ev == WM_LBUTTONUP_EV {
                app.restore_from_tray_or_minimized();
            } else if ev == WM_RBUTTONUP_EV {
                app.show_tray_context_menu();
            }
            0
        }
        WM_CLOSE => {
            let _ = app.recorder.stop();
            app.ui.recording = None;
            app.save_current_geometry();
            app.cfg.save();
            DestroyWindow(hwnd);
            0
        }
        WM_DESTROY => {
            KillTimer(hwnd, TIMER_TELEMETRY);
            KillTimer(hwnd, TIMER_CARET);
            KillTimer(hwnd, TIMER_BOOTSTRAP);
            KillTimer(hwnd, TIMER_STATUS_REFRESH);
            tray_icon_remove(hwnd);
            if !app.app_icon.is_null() {
                DestroyIcon(app.app_icon);
                app.app_icon = null_mut();
            }
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

/// Runs a headless real-telemetry verification pass (used for automated deep testing).
fn run_self_test() -> i32 {
    unsafe {
        let _ = CoInitializeEx(null_mut(), COINIT_APARTMENTTHREADED as u32);
    }
    let t0 = Instant::now();
    let mut engine = TelemetryEngine::new_fast();
    let fast_init_ms = t0.elapsed().as_millis();
    engine.wait_for_pdh_ready();
    let pdh_ready_ms = t0.elapsed().as_millis();
    engine.refresh_startup();
    engine.refresh_services();
    std::thread::sleep(std::time::Duration::from_millis(550));
    engine.sample_with(
        SampleOptions {
            include_processes: true,
            include_connections: true,
            poll_gpu_sensors: true,
            ..Default::default()
        },
        &[],
    );
    // Hydrate all remaining process icons
    for _ in 0..3 {
        if engine.pending_meta_count() == 0 {
            break;
        }
        engine.sample_with(
            SampleOptions {
                include_processes: true,
                include_connections: true,
                poll_gpu_sensors: true,
                ..Default::default()
            },
            &[],
        );
    }
    std::thread::sleep(std::time::Duration::from_millis(550));
    engine.sample_with(
        SampleOptions {
            include_processes: true,
            include_connections: true,
            poll_gpu_sensors: true,
            ..Default::default()
        },
        &[],
    );

    let s = &engine.snapshot;
    let ic = engine.icon_cache();
    let procs_with_real_icon = s
        .processes
        .iter()
        .filter(|p| ic.is_specific_icon(&p.icon_key))
        .count();
    let procs_with_any_icon = s
        .processes
        .iter()
        .filter(|p| ic.get_or_default(&p.icon_key).is_some())
        .count();
    let defender_has_icon = s
        .processes
        .iter()
        .find(|p| p.exe_name.eq_ignore_ascii_case("MsMpEng.exe"))
        .is_some_and(|p| ic.is_specific_icon(&p.icon_key));

    let report = format!(
        "SELF_TEST_OK\n\
         FAST_INIT_MS={}\n\
         PDH_READY_MS={}\n\
         CPU_NAME={}\n\
         CPU_CORES={}/{}\n\
         CPU_PCT={:.1}\n\
         CPU_MHZ={:.0}\n\
         MEM_USED_GB={:.2}\n\
         MEM_TOTAL_GB={:.2}\n\
         MEM_MODIFIED_MB={:.1}\n\
         MEM_STANDBY_GB={:.2}\n\
         MEM_FREE_MB={:.1}\n\
         MEM_COMPRESSED_MB={:.1}\n\
         MEM_LISTS_EXACT={}\n\
         MEM_SPEED_MTS={}\n\
         DISKS={}\n\
         NETS={}\n\
         GPUS={}\n\
         GPU_LIST={}\n\
         PROCESSES={}\n\
         PROCS_WITH_ANY_ICON={}/{}\n\
         PROCS_WITH_SPECIFIC_ICON={}/{}\n\
         DEFENDER_SHIELD_OK={}\n\
         UNIQUE_ICONS={} ({} KB)\n\
         CONNECTIONS={}\n\
         STARTUP_APPS={}\n\
         SERVICES={}\n\
         TASKMGR_STATUS={:?}\n\
         SELF_PRIVATE_MB={:.2}\n\
         SELF_WS_MB={:.2}\n",
        fast_init_ms,
        pdh_ready_ms,
        s.cpu_static.name,
        s.cpu_static.physical_cores,
        s.cpu_static.logical_processors,
        s.cpu.total_pct,
        s.cpu.current_mhz,
        s.mem.in_use_bytes as f64 / (1024.0 * 1024.0 * 1024.0),
        s.mem.total_bytes as f64 / (1024.0 * 1024.0 * 1024.0),
        s.mem.modified_bytes as f64 / (1024.0 * 1024.0),
        s.mem.standby_bytes as f64 / (1024.0 * 1024.0 * 1024.0),
        s.mem.free_bytes as f64 / (1024.0 * 1024.0),
        s.mem.compressed_bytes as f64 / (1024.0 * 1024.0),
        s.mem.has_memory_lists,
        s.mem_static.speed_mts,
        s.disks.len(),
        s.nets.len(),
        s.gpus.len(),
        s.gpus
            .iter()
            .map(|g| format!(
                "GPU{}:{}({:.1}%,temp={:?},vram={}MB/{}MB)",
                g.index,
                g.name,
                g.util_total,
                g.temp_c,
                g.dedicated_used / (1024 * 1024),
                g.dedicated_total / (1024 * 1024)
            ))
            .collect::<Vec<_>>()
            .join(" | "),
        s.processes.len(),
        procs_with_any_icon,
        s.processes.len(),
        procs_with_real_icon,
        s.processes.len(),
        defender_has_icon,
        ic.unique_count(),
        ic.total_bytes() / 1024,
        s.connections.len(),
        s.startup_apps.len(),
        s.services.len(),
        query_taskmgr_replace_status(),
        s.self_private_bytes as f64 / (1024.0 * 1024.0),
        s.self_ws_bytes as f64 / (1024.0 * 1024.0),
    );
    let _ = std::fs::write(std::env::temp_dir().join("rust_taskmgr_selftest.txt"), &report);
    println!("{}", report);

    unsafe {
        CoUninitialize();
    }
    if s.processes.len() < 10 || s.mem.total_bytes == 0 || s.cpu_static.logical_processors == 0 || s.connections.is_empty() {
        1
    } else {
        0
    }
}

fn main() {
    let startup_clock = Instant::now();
    let args: Vec<String> = std::env::args().collect();

    // Non-GUI utility / elevation CLI commands
    if args.iter().any(|a| a == "--self-test") {
        std::process::exit(run_self_test());
    }
    if args.iter().any(|a| a == "--replace-taskmgr") {
        let rc = if is_current_process_elevated() {
            if install_taskmgr_replacement_direct().is_ok() { 0 } else { 1 }
        } else if relaunch_self_elevated(null_mut(), "--replace-taskmgr").is_ok() {
            0
        } else {
            1
        };
        std::process::exit(rc);
    }
    if args.iter().any(|a| a == "--restore-taskmgr") {
        let rc = if is_current_process_elevated() {
            if restore_taskmgr_replacement_direct().is_ok() { 0 } else { 1 }
        } else if relaunch_self_elevated(null_mut(), "--restore-taskmgr").is_ok() {
            0
        } else {
            1
        };
        std::process::exit(rc);
    }
    if args.iter().any(|a| a == "--open-native-taskmgr") {
        let rc = if query_taskmgr_replace_status() == TaskMgrReplaceStatus::NativeMicrosoft
            || is_current_process_elevated()
        {
            if open_native_taskmgr_once_direct().is_ok() { 0 } else { 1 }
        } else if relaunch_self_elevated(null_mut(), "--open-native-taskmgr").is_ok() {
            0
        } else {
            1
        };
        std::process::exit(rc);
    }

    let capture_path = args
        .windows(2)
        .find(|w| w[0] == "--capture")
        .map(|w| w[1].clone());
    let measure_startup = args.iter().any(|a| a == "--measure-startup");
    let measure_tray_ram = args.iter().any(|a| a == "--measure-tray-ram");
    let is_test_run = capture_path.is_some()
        || measure_startup
        || measure_tray_ram
        || args.iter().any(|a| a == "--allow-multi");

    let ifeo_launch = is_ifeo_taskmgr_invocation(&args);
    let wants_widget_arg = args.iter().any(|a| a == "--widget" || a == "--widget-card" || a == "--widget-slim");

    // Single-instance activation (essential when triggered via Ctrl+Shift+Esc / IFEO!)
    if !is_test_run {
        let cls_name = to_wide("RustWin11TaskManagerWnd");
        let existing = unsafe { FindWindowW(cls_name.as_ptr(), null()) };
        if !existing.is_null() {
            unsafe {
                // Transfer foreground activation permission so Ctrl+Shift+Esc ALWAYS brings existing window to front!
                let mut existing_pid = 0u32;
                GetWindowThreadProcessId(existing, &mut existing_pid);
                if existing_pid != 0 {
                    let _ = AllowSetForegroundWindow(existing_pid);
                }
                let wp = if wants_widget_arg && !ifeo_launch { 1usize } else { 0usize };
                PostMessageW(existing, WM_ACTIVATE_EXISTING, wp, 0);
            }
            return;
        }
    }

    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let _ = CoInitializeEx(null_mut(), COINIT_APARTMENTTHREADED as u32);
    }

    let mut cfg = AppConfig::load();
    if ifeo_launch {
        // Pressing Ctrl+Shift+Esc or Taskbar -> Task Manager MUST always open Full Task Manager!
        cfg.widget_mode = false;
    }
    if args.iter().any(|a| a == "--widget") {
        cfg.widget_mode = true;
    }
    if args.iter().any(|a| a == "--full") {
        cfg.widget_mode = false;
    }
    if args.iter().any(|a| a == "--light") {
        cfg.theme = ThemeMode::Light;
    }
    if args.iter().any(|a| a == "--dark") {
        cfg.theme = ThemeMode::Dark;
    }
    if args.iter().any(|a| a == "--widget-card") {
        cfg.widget_mode = true;
        cfg.widget_w = 348;
        cfg.widget_h = 192;
        cfg.widget_dock = WidgetDock::AboveTaskbarRight;
    }
    if args.iter().any(|a| a == "--widget-slim") {
        cfg.widget_mode = true;
        cfg.widget_w = 172;
        cfg.widget_h = 250;
        cfg.widget_dock = WidgetDock::Free;
    }
    if let Some(sz_str) = args.windows(2).find(|w| w[0] == "--size").map(|w| w[1].as_str()) {
        if let Some((sw, sh)) = sz_str.split_once('x') {
            if let (Ok(w), Ok(h)) = (sw.parse::<i32>(), sh.parse::<i32>()) {
                if cfg.widget_mode {
                    cfg.widget_w = w.clamp(160, 1400);
                    cfg.widget_h = h.clamp(32, 700);
                } else {
                    cfg.window_w = w.clamp(440, 3840);
                    cfg.window_h = h.clamp(340, 2160);
                }
            }
        }
    }
    // Optional in-memory demo pin/rule for QA capture (never saved to user's config.json!)
    if let Some(pin_exe) = args.windows(2).find(|w| w[0] == "--demo-pin").map(|w| w[1].as_str()) {
        if !cfg.is_pinned(pin_exe) {
            cfg.toggle_pin(pin_exe);
        }
        if cfg.get_note(pin_exe).is_none() {
            cfg.set_note(pin_exe, "Fixado para acompanhamento");
        }
    }
    if args.iter().any(|a| a == "--demo-rule") && cfg.rules.is_empty() {
        cfg.upsert_rule(ProcessRule {
            exe_name: "chrome.exe".into(),
            enabled: true,
            priority: Some(PriorityLevel::BelowNormal.to_win32()),
            efficiency_mode: Some(true),
            gpu_pref: None,
        });
    }

    let initial_tab = if args.iter().any(|a| a == "--tab-perf") {
        NavTab::Performance
    } else if args.iter().any(|a| a == "--tab-connections") {
        NavTab::Connections
    } else if args.iter().any(|a| a == "--tab-history") {
        NavTab::AppHistory
    } else if args.iter().any(|a| a == "--tab-startup") {
        NavTab::Startup
    } else if args.iter().any(|a| a == "--tab-users") {
        NavTab::Users
    } else if args.iter().any(|a| a == "--tab-details") {
        NavTab::Details
    } else if args.iter().any(|a| a == "--tab-services") {
        NavTab::Services
    } else if args.iter().any(|a| a == "--tab-settings") {
        NavTab::Settings
    } else {
        NavTab::Processes
    };

    let initial_perf_dev = if args.iter().any(|a| a == "--perf-mem") {
        PerfDevice::Memory
    } else if args.iter().any(|a| a == "--perf-disk") {
        PerfDevice::Disk(0)
    } else if args.iter().any(|a| a == "--perf-net") {
        PerfDevice::Net(0)
    } else if args.iter().any(|a| a == "--perf-gpu0") {
        PerfDevice::Gpu(0)
    } else if args.iter().any(|a| a == "--perf-gpu1") {
        PerfDevice::Gpu(1)
    } else {
        PerfDevice::Cpu
    };

    let open_run_on_start = args.iter().any(|a| a == "--open-run");
    let open_inspector_on_start = args.iter().any(|a| a == "--open-inspector");
    let open_affinity_on_start = args.iter().any(|a| a == "--open-affinity");
    let open_filelock_on_start = args.iter().any(|a| a == "--open-filelock");
    let open_note_on_start = args.iter().any(|a| a == "--open-note");
    let open_confirm_on_start = args.iter().any(|a| a == "--open-confirm");
    let demo_cpus = args
        .windows(2)
        .find(|w| w[0] == "--demo-cpus")
        .and_then(|w| w[1].parse::<usize>().ok());
    let scroll_bottom_on_capture = args.iter().any(|a| a == "--scroll-bottom");

    // Instant non-blocking engine init (< 15 ms!) — PDH & DXGI run on a background thread!
    let mut engine = TelemetryEngine::new_fast();
    engine.sample_with(
        SampleOptions {
            include_processes: !cfg.widget_mode,
            include_connections: false,
            poll_gpu_sensors: false,
            tray_lightweight: false,
            fast_first_paint: true,
        },
        &[],
    );

    let dpi = unsafe { GetDpiForSystem().max(96) };
    let scale = dpi as f32 / 96.0;
    let app_icon = create_app_icon();

    let mut ui = UiState::default();
    ui.active_tab = initial_tab;
    ui.perf_device = initial_perf_dev;
    ui.taskmgr_status = query_taskmgr_replace_status();
    if open_run_on_start {
        ui.run_dialog.open = true;
        ui.focus = TextFocus::RunDialog;
    }
    if open_inspector_on_start {
        ui.inspector_open = true;
    }

    let mut app = Box::new(App {
        hwnd: null_mut(),
        app_icon,
        cfg,
        engine,
        ui,
        canvas: Canvas::new(dpi),
        tracking_mouse: false,
        hidden_by_fullscreen: false,
        in_tray: false,
        bootstrap_ticks: 0,
        run_hist_idx: None,
        in_mode_switch: false,
        size_move_start: None,
        status_poll_ticks: 0,
        recorder: TabRecorder::default(),
        last_log_path: None,
    });

    unsafe {
        let hinst = GetModuleHandleW(null());
        let cls_name = to_wide("RustWin11TaskManagerWnd");
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW | CS_DBLCLKS,
            lpfnWndProc: Some(wnd_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinst,
            hIcon: app.app_icon,
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            hbrBackground: null_mut(),
            lpszMenuName: null(),
            lpszClassName: cls_name.as_ptr(),
            hIconSm: app.app_icon,
        };
        RegisterClassExW(&wc);

        let title = to_wide("Gerenciador de Tarefas");
        let (style, ex_style, x, y, w, h) = if app.cfg.widget_mode {
            let des_w = (app.cfg.widget_w as f32 * scale).round() as i32;
            let des_h = (app.cfg.widget_h as f32 * scale).round() as i32;
            let dr = get_live_widget_rect(
                null_mut(),
                app.cfg.widget_dock,
                des_w,
                des_h,
                app.cfg.widget_x,
                app.cfg.widget_y,
                dpi,
            );
            (
                WS_POPUP | WS_CLIPCHILDREN,
                WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_LAYERED,
                dr.x,
                dr.y,
                dr.w,
                dr.h,
            )
        } else {
            let w = (app.cfg.window_w as f32 * scale).round() as i32;
            let h = (app.cfg.window_h as f32 * scale).round() as i32;
            let x = app.cfg.window_x.unwrap_or(100);
            let y = app.cfg.window_y.unwrap_or(80);
            (
                WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
                WS_EX_APPWINDOW | if app.cfg.always_on_top { WS_EX_TOPMOST } else { 0 },
                x,
                y,
                w,
                h,
            )
        };

        let hwnd = CreateWindowExW(
            ex_style,
            cls_name.as_ptr(),
            title.as_ptr(),
            style,
            x,
            y,
            w,
            h,
            null_mut(),
            null_mut(),
            hinst,
            null(),
        );
        if hwnd.is_null() {
            return;
        }
        app.hwnd = hwnd;
        let app_ptr = Box::into_raw(app);
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, app_ptr as isize);

        let a = &mut *app_ptr;
        let win_dpi = GetDpiForWindow(hwnd).max(96);
        a.canvas.set_dpi(win_dpi);
        if a.cfg.widget_mode {
            SetLayeredWindowAttributes(hwnd, 0, a.cfg.widget_opacity, LWA_ALPHA);
        }
        a.apply_dwm();
        SetWindowPos(
            hwnd,
            null_mut(),
            0,
            0,
            0,
            0,
            SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
        );

        // Show & paint FIRST window immediately (< 150 ms!) BEFORE tray IPC, PDH, or icons!
        ShowWindow(hwnd, if a.cfg.widget_mode { SW_SHOWNOACTIVATE } else { SW_SHOW });
        UpdateWindow(hwnd);
        let first_window_ms = startup_clock.elapsed().as_millis();
        tray_icon_update(hwnd, a.app_icon, "Gerenciador de Tarefas (Rust)", true);

        if measure_startup {
            let txt = format!("FIRST_WINDOW_MS={}\n", first_window_ms);
            let _ = std::fs::write(std::env::temp_dir().join("rust_taskmgr_startup.txt"), &txt);
            DestroyWindow(hwnd);
        } else if measure_tray_ram {
            a.engine.wait_for_pdh_ready();
            a.sample_live_now(true);
            a.enter_tray_low_ram();
            std::thread::sleep(std::time::Duration::from_millis(600));
            trim_working_set();
            std::thread::sleep(std::time::Duration::from_millis(600));
            let (priv_b, ws_b) = win_util::self_memory_bytes();
            let txt = format!(
                "TRAY_PRIVATE_MB={:.2}\nTRAY_WS_MB={:.2}\n",
                priv_b as f64 / (1024.0 * 1024.0),
                ws_b as f64 / (1024.0 * 1024.0)
            );
            let _ = std::fs::write(std::env::temp_dir().join("rust_taskmgr_tray_ram.txt"), &txt);
            DestroyWindow(hwnd);
        } else if let Some(ref bmp_out) = capture_path {
            // Wait for background PDH + GPUs & hydrate ALL real icons before visual capture!
            a.engine.wait_for_pdh_ready();
            if initial_tab == NavTab::Startup {
                a.engine.refresh_startup();
            } else if initial_tab == NavTab::Services {
                a.engine.refresh_services();
            }
            for _ in 0..3 {
                a.engine.sample_with(
                    SampleOptions {
                        include_processes: !a.cfg.widget_mode,
                        include_connections: initial_tab == NavTab::Connections,
                        poll_gpu_sensors: true,
                        ..Default::default()
                    },
                    &[],
                );
                if a.cfg.widget_mode || a.engine.pending_meta_count() == 0 {
                    break;
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(600));
            a.engine.sample_with(
                SampleOptions {
                    include_processes: !a.cfg.widget_mode,
                    include_connections: initial_tab == NavTab::Connections,
                    poll_gpu_sensors: true,
                    ..Default::default()
                },
                &[],
            );
            std::thread::sleep(std::time::Duration::from_millis(550));
            a.engine.sample_with(
                SampleOptions {
                    include_processes: !a.cfg.widget_mode,
                    include_connections: initial_tab == NavTab::Connections,
                    poll_gpu_sensors: true,
                    ..Default::default()
                },
                &[],
            );

            // Auto-select a real user process (with valid path & command line) when capturing Inspector or Affinity modal
            if open_inspector_on_start || open_affinity_on_start {
                let candidate = a
                    .engine
                    .snapshot
                    .processes
                    .iter()
                    .filter(|p| {
                        p.pid > 4
                            && p.exe_path.contains('\\')
                            && query_process_command_line(p.pid).is_some()
                    })
                    .max_by_key(|p| p.mem_private_ws)
                    .or_else(|| {
                        a.engine
                            .snapshot
                            .processes
                            .iter()
                            .filter(|p| p.pid > 4 && p.exe_path.contains('\\'))
                            .max_by_key(|p| p.mem_private_ws)
                    })
                    .cloned();
                if let Some(p) = candidate {
                    a.ui.selected_proc = SelectedProcessTarget::Pid(p.pid);
                    if open_affinity_on_start {
                        let (pm, sm) = get_process_affinity(p.pid)
                            .or_else(|_| get_process_affinity(std::process::id()))
                            .unwrap_or((0xFF, 0xFF));
                        let cpu_n = demo_cpus
                            .unwrap_or(a.engine.snapshot.cpu_static.logical_processors as usize)
                            .clamp(1, 64);
                        let demo_mask = if cpu_n == 64 { usize::MAX } else { (1usize << cpu_n) - 1 };
                        a.ui.affinity_dialog.open = true;
                        a.ui.affinity_dialog.pids = vec![p.pid];
                        a.ui.affinity_dialog.title = format!("{} (PID {})", p.display_name, p.pid);
                        a.ui.affinity_dialog.mask = if demo_cpus.is_some() { demo_mask } else { pm };
                        a.ui.affinity_dialog.sys_mask = if demo_cpus.is_some() { demo_mask } else { sm };
                        a.ui.affinity_dialog.cpu_count = cpu_n;
                    }
                }
            }
            if open_filelock_on_start {
                a.ui.file_lock_dialog.open = true;
                a.ui.file_lock_dialog.file_path = r"C:\RustTaskMgr\GerenciadorDeTarefas.exe".into();
                a.ui.file_lock_dialog.checked = true;
                a.ui.file_lock_dialog.lockers = vec![
                    telemetry::filelock::FileLocker {
                        pid: std::process::id(),
                        app_name: "Gerenciador de Tarefas (Rust)".into(),
                        service_name: String::new(),
                        kind_pt: "Janela",
                    },
                    telemetry::filelock::FileLocker {
                        pid: 4,
                        app_name: "NT Kernel & System".into(),
                        service_name: String::new(),
                        kind_pt: "Crítico",
                    },
                ];
            }
            if open_note_on_start {
                a.ui.note_dialog.open = true;
                a.ui.note_dialog.exe_name = "explorer.exe".into();
                a.ui.note_dialog.display_name = "Explorador de Arquivos".into();
                a.ui.note_dialog.text = "Interface principal do Windows 11".into();
                a.ui.focus = TextFocus::NoteDialog;
            }
            if open_confirm_on_start {
                a.ui.confirm_end_dialog.open = true;
                a.ui.confirm_end_dialog.pids = vec![9999];
                a.ui.confirm_end_dialog.tree_root = Some(9999);
                a.ui.confirm_end_dialog.title = "Finalizar árvore de Microsoft Edge?".into();
                a.ui.confirm_end_dialog.subtitle =
                    "Este processo e todos os seus subprocessos serão encerrados imediatamente. Dados não salvos podem ser perdidos.".into();
            }

            let mut rc = RECT { left: 0, top: 0, right: 0, bottom: 0 };
            GetClientRect(hwnd, &mut rc);
            let cw = (rc.right - rc.left).max(1);
            let ch = (rc.bottom - rc.top).max(1);
            a.canvas.ensure_size(cw, ch);
            let pal = a.palette();
            render_frame(&mut a.canvas, &mut a.ui, &a.cfg, &a.engine, &pal);
            if scroll_bottom_on_capture && a.ui.max_scroll_y > 0 {
                a.ui.scroll_y = a.ui.max_scroll_y;
                render_frame(&mut a.canvas, &mut a.ui, &a.cfg, &a.engine, &pal);
            }
            let _ = a.canvas.save_bmp(bmp_out);
            DestroyWindow(hwnd);
        } else {
            // Normal interactive launch: schedule fast bootstrap timer to hydrate icons & PDH!
            a.reset_telemetry_timer();
            SetTimer(hwnd, TIMER_CARET, 530, None);
            SetTimer(hwnd, TIMER_BOOTSTRAP, 90, None);
            if initial_tab == NavTab::Startup {
                a.engine.refresh_startup();
            } else if initial_tab == NavTab::Services {
                a.engine.refresh_services();
            } else if initial_tab == NavTab::Connections {
                a.engine.refresh_connections();
            }
            trim_working_set();
        }

        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        if IsWindow(hwnd) == 0 {
            let _ = Box::from_raw(app_ptr);
        } else {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            let _ = Box::from_raw(app_ptr);
        }
        CoUninitialize();
    }
}
