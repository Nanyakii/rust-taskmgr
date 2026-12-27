//! Main UI state, action routing, custom Windows 11 title bar + search bar,
//! collapsible navigation rail, Run New Task dialog, and context menus.

pub mod modals;
pub mod performance;
pub mod processes;
pub mod tabs;
pub mod widget;

use crate::canvas::{Canvas, FontKind, Rect, TextAlign};
use crate::config::{AppConfig, RefreshRate, WidgetDock};
use crate::telemetry::connections::ConnKey;
use crate::telemetry::filelock::FileLocker;
use crate::telemetry::processes::{
    GpuPreferenceMode, InspectorProcessDetails, PriorityLevel, SortColumn,
};
use crate::telemetry::TelemetryEngine;
use crate::theme::{AccentPreset, Color, Palette, ThemeMode};
use crate::win_util::TaskMgrReplaceStatus;
use std::collections::HashSet;
use std::time::Instant;

// Segoe Fluent Icons codepoints (native on Windows 11)
pub const IC_HAMBURGER: &str = "\u{E700}";
pub const IC_SEARCH: &str = "\u{E721}";
pub const IC_CLOSE: &str = "\u{E8BB}";
pub const IC_MINIMIZE: &str = "\u{E921}";
pub const IC_MAXIMIZE: &str = "\u{E922}";
pub const IC_RESTORE: &str = "\u{E923}";
pub const IC_PROCESSES: &str = "\u{F0E2}";
pub const IC_PERFORMANCE: &str = "\u{E9D9}";
pub const IC_HISTORY: &str = "\u{E81C}";
pub const IC_STARTUP: &str = "\u{EC4A}";
pub const IC_USERS: &str = "\u{E716}";
pub const IC_DETAILS: &str = "\u{E8FD}";
pub const IC_SERVICES: &str = "\u{EA86}";
pub const IC_SETTINGS: &str = "\u{E713}";
pub const IC_RUN_TASK: &str = "\u{EFDA}";
pub const IC_END_TASK: &str = "\u{F140}";
pub const IC_LEAF: &str = "\u{EC0A}";
pub const IC_MORE: &str = "\u{E712}";
pub const IC_PIN: &str = "\u{E718}";
pub const IC_CHEVRON_RIGHT: &str = "\u{E76C}";
pub const IC_CHEVRON_DOWN: &str = "\u{E70D}";
pub const IC_CHEVRON_UP: &str = "\u{E70E}";
pub const IC_CHECK: &str = "\u{E73E}";
pub const IC_COPY: &str = "\u{E8C8}";
pub const IC_PLAY: &str = "\u{E768}";
pub const IC_STOP: &str = "\u{E71A}";
pub const IC_REFRESH: &str = "\u{E72C}";
pub const IC_CONNECTIONS: &str = "\u{E774}";
pub const IC_INSPECTOR: &str = "\u{E946}";
pub const IC_PAUSE: &str = "\u{E769}";
pub const IC_LOCK: &str = "\u{E72E}";
pub const IC_NOTE: &str = "\u{E70B}";
pub const IC_SHIELD: &str = "\u{E83D}";
pub const IC_FOLDER: &str = "\u{E8B7}";
pub const IC_CPU: &str = "\u{E950}";
pub const IC_DELETE: &str = "\u{E74D}";

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum NavTab {
    Processes,
    Performance,
    Connections,
    AppHistory,
    Startup,
    Users,
    Details,
    Services,
    Settings,
}

impl NavTab {
    pub fn label_pt(self) -> &'static str {
        match self {
            NavTab::Processes => "Processos",
            NavTab::Performance => "Desempenho",
            NavTab::Connections => "Conexões",
            NavTab::AppHistory => "Histórico de aplicativos",
            NavTab::Startup => "Aplicativos de inicialização",
            NavTab::Users => "Usuários",
            NavTab::Details => "Detalhes",
            NavTab::Services => "Serviços",
            NavTab::Settings => "Configurações",
        }
    }

    pub fn icon(self) -> &'static str {
        match self {
            NavTab::Processes => IC_PROCESSES,
            NavTab::Performance => IC_PERFORMANCE,
            NavTab::Connections => IC_CONNECTIONS,
            NavTab::AppHistory => IC_HISTORY,
            NavTab::Startup => IC_STARTUP,
            NavTab::Users => IC_USERS,
            NavTab::Details => IC_DETAILS,
            NavTab::Services => IC_SERVICES,
            NavTab::Settings => IC_SETTINGS,
        }
    }

    pub fn slug(self) -> &'static str {
        match self {
            NavTab::Processes => "processos",
            NavTab::Performance => "desempenho",
            NavTab::Connections => "conexoes",
            NavTab::AppHistory => "historico",
            NavTab::Startup => "inicializacao",
            NavTab::Users => "usuarios",
            NavTab::Details => "detalhes",
            NavTab::Services => "servicos",
            NavTab::Settings => "configuracoes",
        }
    }

    pub fn short_label_pt(self) -> &'static str {
        match self {
            NavTab::Processes => "Processos",
            NavTab::Performance => "Desempenho",
            NavTab::Connections => "Conexões",
            NavTab::AppHistory => "Histórico",
            NavTab::Startup => "Inicializ.",
            NavTab::Users => "Usuários",
            NavTab::Details => "Detalhes",
            NavTab::Services => "Serviços",
            NavTab::Settings => "Config.",
        }
    }

    pub const MAIN_TABS: [NavTab; 8] = [
        NavTab::Processes,
        NavTab::Performance,
        NavTab::Connections,
        NavTab::AppHistory,
        NavTab::Startup,
        NavTab::Users,
        NavTab::Details,
        NavTab::Services,
    ];
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum PerfDevice {
    Cpu,
    Memory,
    Disk(usize),
    Net(usize),
    Gpu(usize),
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum TextFocus {
    None,
    Search,
    RunDialog,
    NoteDialog,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum ConnFilter {
    All,
    Tcp,
    Udp,
    Established,
    Listen,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum ConnSortCol {
    Process,
    Pid,
    Protocol,
    Local,
    Remote,
    State,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum DetailsSortCol {
    Name,
    Pid,
    User,
    Cpu,
    Memory,
    Threads,
    Priority,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SelectedProcessTarget {
    None,
    Group(String),
    Pid(u32),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UiAction {
    NoOp,
    // Window chrome
    Minimize,
    MaximizeRestore,
    Close,
    ToggleTabRecording,
    OpenLastLog,
    ToggleWidgetMode,
    FocusSearch,
    ClearSearch,
    ToggleNavExpanded,
    SelectTab(NavTab),
    // Processes toolbar & table
    OpenRunDialog,
    EndSelectedTask,
    ToggleSelectedEfficiency,
    ToggleInspector,
    OpenMoreMenu,
    OpenFileLockFinder,
    SortBy(SortColumn),
    ToggleGroupExpand(String),
    SelectGroup(String),
    SelectPid(u32),
    // Context menu actions
    CtxEndTask(Vec<u32>),
    CtxEndTree(u32),
    CtxEfficiency(Vec<u32>, bool),
    CtxSuspend(Vec<u32>, bool),
    CtxOpenAffinity(Vec<u32>, String),
    CtxPriority(Vec<u32>, PriorityLevel),
    CtxSetGpuPref(String, GpuPreferenceMode),
    CtxMoveToGpuAndRestart(Vec<u32>, String, GpuPreferenceMode),
    CtxGoToDetails(u32),
    CtxGoToProcess(u32),
    CtxOpenLocation(String),
    CtxProperties(String),
    CtxSearchOnline(String),
    CtxCopyText(String),
    CtxCopyCommandLine(u32),
    CtxTogglePin(String),
    CtxOpenNote(String, String),
    CtxSetAutoRule(String, Option<u32>, Option<bool>, Option<u8>),
    CtxRemoveAutoRule(String),
    // Performance tab
    SelectPerfDevice(PerfDevice),
    ToggleCpuLogicalView,
    CopyPerfSummary,
    OpenResourceMonitor,
    // Connections tab
    SetConnFilter(ConnFilter),
    SortConnBy(ConnSortCol),
    SelectConn(ConnKey),
    RefreshConnections,
    CloseTcpConn {
        local_addr: String,
        local_port: u16,
        remote_addr: String,
        remote_port: u16,
    },
    // Other tabs
    ClearAppHistory,
    SelectStartupIdx(usize),
    ToggleStartupIdx(usize),
    RefreshStartup,
    SelectDetailPid(u32),
    SortDetailsBy(DetailsSortCol),
    SelectServiceIdx(usize),
    ControlService(String, &'static str),
    RefreshServices,
    // Settings
    SetTheme(ThemeMode),
    SetAccent(AccentPreset),
    SetRefreshRate(RefreshRate),
    ToggleAlwaysOnTop,
    ToggleGroupProcesses,
    ToggleMinimizeToTray,
    ToggleConfirmEndTask,
    ToggleEscMinimizes,
    SetTrayPollMs(u32),
    SetWidgetDock(WidgetDock),
    SetWidgetOpacity(u8),
    ToggleWidgetSparklines,
    ToggleWidgetHideFullscreen,
    WidgetPresetBar,
    WidgetPresetCard,
    TrimMemoryNow,
    CreateShortcuts,
    ToggleRuleEnabled(usize),
    RemoveRuleIdx(usize),
    TaskMgrReplaceEnable,
    TaskMgrReplaceRestore,
    TaskMgrOpenNativeOnce,
    // Run Dialog
    RunDialogFocusInput,
    RunDialogToggleAdmin,
    RunDialogBrowse,
    RunDialogExecute,
    RunDialogClose,
    RunDialogPickHistory(String),
    // Affinity Dialog
    AffinityToggleAll,
    AffinityToggleCpu(usize),
    AffinityApply,
    AffinityClose,
    // Note Dialog
    NoteFocusInput,
    NoteSave,
    NoteClear,
    NoteClose,
    // Confirm End Dialog
    ConfirmEndToggleSkip,
    ConfirmEndExecute,
    ConfirmEndClose,
    // File Lock Dialog
    FileLockBrowse,
    FileLockKillPid(u32),
    FileLockGoToPid(u32),
    FileLockClose,
    // Widget buttons
    OpenWidgetMenu,
}

#[derive(Clone, Debug)]
pub struct HitZone {
    pub rect: Rect,
    pub action: UiAction,
    pub tooltip: Option<&'static str>,
}

pub struct RunDialogState {
    pub open: bool,
    pub text: String,
    pub as_admin: bool,
    pub error: Option<String>,
}

impl Default for RunDialogState {
    fn default() -> Self {
        Self {
            open: false,
            text: String::new(),
            as_admin: false,
            error: None,
        }
    }
}

#[derive(Default)]
pub struct AffinityDialogState {
    pub open: bool,
    pub pids: Vec<u32>,
    pub title: String,
    pub mask: usize,
    pub sys_mask: usize,
    pub cpu_count: usize,
    pub error: Option<String>,
}

#[derive(Default)]
pub struct NoteDialogState {
    pub open: bool,
    pub exe_name: String,
    pub display_name: String,
    pub text: String,
}

#[derive(Default)]
pub struct ConfirmEndDialogState {
    pub open: bool,
    pub pids: Vec<u32>,
    pub tree_root: Option<u32>,
    pub title: String,
    pub subtitle: String,
    pub dont_ask_again: bool,
}

#[derive(Default)]
pub struct FileLockDialogState {
    pub open: bool,
    pub file_path: String,
    pub lockers: Vec<FileLocker>,
    pub error: Option<String>,
    pub checked: bool,
}

#[derive(Copy, Clone, Debug)]
pub struct RecordingUiState {
    pub tab: NavTab,
    pub started_at: Instant,
    pub samples: u64,
}

pub struct UiState {
    pub active_tab: NavTab,
    pub perf_device: PerfDevice,
    pub search_text: String,
    pub focus: TextFocus,
    pub sort_col: SortColumn,
    pub sort_desc: bool,
    pub details_sort_col: DetailsSortCol,
    pub details_sort_desc: bool,
    pub conn_filter: ConnFilter,
    pub conn_sort_col: ConnSortCol,
    pub conn_sort_desc: bool,
    pub selected_conn: Option<ConnKey>,
    pub expanded_groups: HashSet<String>,
    pub selected_proc: SelectedProcessTarget,
    pub selected_detail_pid: Option<u32>,
    pub pending_scroll_to_selected: bool,
    pub selected_startup_idx: Option<usize>,
    pub selected_service_idx: Option<usize>,
    pub inspector_open: bool,
    pub inspector_cache: Option<InspectorProcessDetails>,
    pub inspector_rect: Rect,
    pub inspector_scroll_y: i32,
    pub inspector_max_scroll_y: i32,
    pub modal_scroll_y: i32,
    pub modal_max_scroll_y: i32,
    pub taskmgr_status: TaskMgrReplaceStatus,
    pub scroll_y: i32,
    pub max_scroll_y: i32,
    pub scrollbar_rect: Rect,
    pub scrollbar_thumb_rect: Rect,
    pub dragging_scrollbar: bool,
    pub drag_scroll_offset: i32,
    pub hover_x: i32,
    pub hover_y: i32,
    pub hits: Vec<HitZone>,
    pub titlebar_rect: Rect,
    pub max_btn_rect: Rect,
    pub is_maximized: bool,
    pub run_dialog: RunDialogState,
    pub affinity_dialog: AffinityDialogState,
    pub note_dialog: NoteDialogState,
    pub confirm_end_dialog: ConfirmEndDialogState,
    pub file_lock_dialog: FileLockDialogState,
    pub recording: Option<RecordingUiState>,
    pub toast: Option<(String, Instant)>,
    pub toast_action: Option<UiAction>,
    pub caret_visible: bool,
}

impl Default for UiState {
    fn default() -> Self {
        Self {
            active_tab: NavTab::Processes,
            perf_device: PerfDevice::Cpu,
            search_text: String::new(),
            focus: TextFocus::None,
            sort_col: SortColumn::Memory,
            sort_desc: true,
            details_sort_col: DetailsSortCol::Memory,
            details_sort_desc: true,
            conn_filter: ConnFilter::All,
            conn_sort_col: ConnSortCol::State,
            conn_sort_desc: false,
            selected_conn: None,
            expanded_groups: HashSet::new(),
            selected_proc: SelectedProcessTarget::None,
            selected_detail_pid: None,
            pending_scroll_to_selected: false,
            selected_startup_idx: None,
            selected_service_idx: None,
            inspector_open: false,
            inspector_cache: None,
            inspector_rect: Rect::default(),
            inspector_scroll_y: 0,
            inspector_max_scroll_y: 0,
            modal_scroll_y: 0,
            modal_max_scroll_y: 0,
            taskmgr_status: TaskMgrReplaceStatus::NativeMicrosoft,
            scroll_y: 0,
            max_scroll_y: 0,
            scrollbar_rect: Rect::default(),
            scrollbar_thumb_rect: Rect::default(),
            dragging_scrollbar: false,
            drag_scroll_offset: 0,
            hover_x: -1,
            hover_y: -1,
            hits: Vec::with_capacity(256),
            titlebar_rect: Rect::default(),
            max_btn_rect: Rect::default(),
            is_maximized: false,
            run_dialog: RunDialogState::default(),
            affinity_dialog: AffinityDialogState::default(),
            note_dialog: NoteDialogState::default(),
            confirm_end_dialog: ConfirmEndDialogState::default(),
            file_lock_dialog: FileLockDialogState::default(),
            recording: None,
            toast: None,
            toast_action: None,
            caret_visible: true,
        }
    }
}

impl UiState {
    pub fn any_modal_open(&self) -> bool {
        self.run_dialog.open
            || self.affinity_dialog.open
            || self.note_dialog.open
            || self.confirm_end_dialog.open
            || self.file_lock_dialog.open
    }
    pub fn show_toast(&mut self, msg: impl Into<String>) {
        self.toast = Some((msg.into(), Instant::now()));
        self.toast_action = None;
    }

    pub fn show_toast_action(&mut self, msg: impl Into<String>, action: UiAction) {
        self.toast = Some((msg.into(), Instant::now()));
        self.toast_action = Some(action);
    }

    pub fn add_hit(&mut self, rect: Rect, action: UiAction, tooltip: Option<&'static str>) {
        if rect.w > 0 && rect.h > 0 {
            self.hits.push(HitZone {
                rect,
                action,
                tooltip,
            });
        }
    }

    pub fn hit_test(&self, x: i32, y: i32) -> Option<&UiAction> {
        // Reverse order so top-most overlays/modals win!
        self.hits
            .iter()
            .rev()
            .find(|h| h.rect.contains(x, y))
            .map(|h| &h.action)
    }

    pub fn hovered_tooltip(&self) -> Option<&'static str> {
        self.hits
            .iter()
            .rev()
            .find(|h| h.rect.contains(self.hover_x, self.hover_y))
            .and_then(|h| h.tooltip)
    }

    pub fn is_hovered(&self, r: Rect) -> bool {
        r.contains(self.hover_x, self.hover_y)
    }

    pub fn clamp_scroll(&mut self) {
        self.scroll_y = self.scroll_y.clamp(0, self.max_scroll_y.max(0));
    }

    /// Resolves currently selected PIDs (whole group if a group is selected, highest-RAM PID first).
    pub fn selected_pids(&self, engine: &TelemetryEngine, grouped: bool) -> Vec<u32> {
        if self.active_tab == NavTab::Details {
            return self.selected_detail_pid.into_iter().collect();
        }
        match &self.selected_proc {
            SelectedProcessTarget::None => Vec::new(),
            SelectedProcessTarget::Pid(pid) => vec![*pid],
            SelectedProcessTarget::Group(key) => {
                if !grouped {
                    return Vec::new();
                }
                let mut matched: Vec<(u32, u64)> = engine
                    .snapshot
                    .processes
                    .iter()
                    .filter(|p| {
                        format!(
                            "{}|{}",
                            p.exe_name.to_ascii_lowercase(),
                            p.display_name.to_ascii_lowercase()
                        ) == *key
                    })
                    .map(|p| (p.pid, p.mem_private_ws))
                    .collect();
                matched.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
                matched.into_iter().map(|(pid, _)| pid).collect()
            }
        }
    }
}

/// Top-level frame renderer for either Full Task Manager mode or Floating/Taskbar Widget mode.
pub fn render_frame(
    canvas: &mut Canvas,
    ui: &mut UiState,
    cfg: &AppConfig,
    engine: &TelemetryEngine,
    pal: &Palette,
) {
    ui.hits.clear();
    ui.scrollbar_rect = Rect::default();
    ui.scrollbar_thumb_rect = Rect::default();
    ui.inspector_rect = Rect::default();
    ui.max_btn_rect = Rect::default();

    if cfg.widget_mode {
        widget::render_widget(canvas, ui, cfg, engine, pal);
        return;
    }

    let w = canvas.width;
    let h = canvas.height;
    canvas.clear(pal.chrome_bg);

    let title_h = canvas.dp(42.0);
    ui.titlebar_rect = Rect::new(0, 0, w, title_h);
    render_titlebar(canvas, ui, cfg, pal, Rect::new(0, 0, w, title_h));

    // Responsive collapsible left navigation rail (auto-collapses cleanly on narrow windows!)
    let allow_expand = w >= canvas.dp(740.0);
    let nav_expanded = cfg.nav_expanded && allow_expand;
    let nav_w = if nav_expanded {
        canvas.dp(212.0)
    } else {
        canvas.dp(48.0)
    };
    let nav_rect = Rect::new(0, title_h, nav_w, (h - title_h).max(0));
    render_nav_rail(canvas, ui, pal, nav_rect, nav_expanded);

    // Main content surface card (rounded top-left corner matching Image 2!)
    let content_rect = Rect::new(nav_w, title_h, (w - nav_w).max(0), (h - title_h).max(0));
    let card_rad = canvas.dpf(8.0);
    // Draw rounded main content surface extending slightly past bottom-right so only top-left corner is rounded
    let ext = Rect::new(
        content_rect.x,
        content_rect.y,
        content_rect.w + canvas.dp(12.0),
        content_rect.h + canvas.dp(12.0),
    );
    let prev_clip = canvas.set_clip(content_rect);
    canvas.fill_rounded_rect(ext, card_rad, pal.surface_bg);
    canvas.stroke_rounded_rect(ext, card_rad, 1.0, pal.border);

    match ui.active_tab {
        NavTab::Processes => processes::render_processes_tab(canvas, ui, cfg, engine, pal, content_rect),
        NavTab::Performance => performance::render_performance_tab(canvas, ui, cfg, engine, pal, content_rect),
        NavTab::Connections => tabs::render_connections_tab(canvas, ui, engine, pal, content_rect),
        NavTab::AppHistory => tabs::render_history_tab(canvas, ui, engine, pal, content_rect),
        NavTab::Startup => tabs::render_startup_tab(canvas, ui, engine, pal, content_rect),
        NavTab::Users => tabs::render_users_tab(canvas, ui, engine, pal, content_rect),
        NavTab::Details => tabs::render_details_tab(canvas, ui, engine, pal, content_rect),
        NavTab::Services => tabs::render_services_tab(canvas, ui, engine, pal, content_rect),
        NavTab::Settings => tabs::render_settings_tab(canvas, ui, cfg, engine, pal, content_rect),
    }
    canvas.restore_clip(prev_clip);

    // Toast notification pill at bottom center
    let toast_ttl = if ui.toast_action.is_some() { 6.0 } else { 3.4 };
    if let Some((ref msg, when)) = ui.toast {
        if when.elapsed().as_secs_f32() < toast_ttl {
            let msg_owned = msg.clone();
            render_toast(canvas, ui, pal, &msg_owned, content_rect);
        }
    }

    // Overlays on top: Modals
    let full = Rect::new(0, 0, w, h);
    if ui.run_dialog.open {
        render_run_dialog(canvas, ui, cfg, pal, full);
    } else if ui.affinity_dialog.open {
        modals::render_affinity_dialog(canvas, ui, pal, full);
    } else if ui.note_dialog.open {
        modals::render_note_dialog(canvas, ui, pal, full);
    } else if ui.confirm_end_dialog.open {
        modals::render_confirm_end_dialog(canvas, ui, pal, full);
    } else if ui.file_lock_dialog.open {
        modals::render_file_lock_dialog(canvas, ui, engine, pal, full);
    }

    // Tooltip on hover (only when no modal blocks it)
    if !ui.any_modal_open() {
        if let Some(tip) = ui.hovered_tooltip() {
            render_tooltip(canvas, ui, pal, tip);
        }
    }
}

fn render_titlebar(canvas: &mut Canvas, ui: &mut UiState, cfg: &AppConfig, pal: &Palette, r: Rect) {
    let btn_w = canvas.dp(46.0);
    let cap_h = r.h;
    let right_x = r.right();

    // Native-style caption buttons: Close, Max/Restore, Minimize
    let close_r = Rect::new(right_x - btn_w, r.y, btn_w, cap_h);
    let max_r = Rect::new(right_x - btn_w * 2, r.y, btn_w, cap_h);
    let min_r = Rect::new(right_x - btn_w * 3, r.y, btn_w, cap_h);
    ui.max_btn_rect = max_r;

    // Quick Widget/Pin button & Per-tab Log Recorder pill right next to caption buttons
    let _ = cfg;
    let tool_w = canvas.dp(36.0);
    let widget_r = Rect::new(min_r.x - tool_w - canvas.dp(4.0), r.y + canvas.dp(5.0), tool_w, cap_h - canvas.dp(10.0));

    let show_rec = ui.recording.is_some() || ui.active_tab != NavTab::Settings;
    let mut right_anchor = widget_r.x;
    let mut rec_draw: Option<(Rect, Option<String>)> = None;
    if show_rec {
        let rec_h = canvas.dp(28.0).min(cap_h - canvas.dp(10.0));
        let rec_y = r.y + (cap_h - rec_h) / 2;
        let compact_rec = r.w < canvas.dp(820.0);
        if let Some(rec) = ui.recording {
            let secs = rec.started_at.elapsed().as_secs();
            let time_str = format!("{:02}:{:02}", secs / 60, secs % 60);
            let label = if rec.tab == ui.active_tab {
                format!("Parar {}", time_str)
            } else {
                format!("Parar ({}) {}", rec.tab.short_label_pt(), time_str)
            };
            let rec_w = if compact_rec {
                canvas.dp(34.0)
            } else {
                (canvas.measure_text_width(&label, FontKind::UiSemibold, 11.5) + canvas.dp(28.0))
                    .clamp(canvas.dp(88.0), canvas.dp(205.0))
            };
            let rec_r = Rect::new(widget_r.x - rec_w - canvas.dp(6.0), rec_y, rec_w, rec_h);
            right_anchor = rec_r.x;
            rec_draw = Some((rec_r, Some(label)));
        } else {
            let rec_w = if compact_rec { canvas.dp(34.0) } else { canvas.dp(98.0) };
            let rec_r = Rect::new(widget_r.x - rec_w - canvas.dp(6.0), rec_y, rec_w, rec_h);
            right_anchor = rec_r.x;
            rec_draw = Some((rec_r, None));
        }
    }

    // Left App Icon + "Gerenciador de Tarefas"
    let icon_sz = canvas.dp(16.0);
    let icon_x = r.x + canvas.dp(14.0);
    let icon_y = r.y + (r.h - icon_sz) / 2;
    draw_mini_taskmgr_icon(canvas, Rect::new(icon_x, icon_y, icon_sz, icon_sz));

    let show_title_text = r.w >= canvas.dp(620.0);
    let title_right = if show_title_text {
        let tr = Rect::new(icon_x + icon_sz + canvas.dp(10.0), r.y, canvas.dp(165.0), r.h);
        canvas.draw_text("Gerenciador de Tarefas", tr, pal.text_secondary, FontKind::UiRegular, 12.0, TextAlign::Left);
        tr.right()
    } else {
        icon_x + icon_sz + canvas.dp(10.0)
    };

    // Centered Responsive Search Bar (bounded against Gravar log / Pin)
    let avail_w = (right_anchor - title_right - canvas.dp(24.0)).max(0);
    if avail_w >= canvas.dp(120.0) {
        let search_w = avail_w.min(canvas.dp(390.0));
        let search_h = canvas.dp(30.0);
        let ideal_x = r.x + (r.w - search_w) / 2;
        let search_x = ideal_x.clamp(title_right + canvas.dp(8.0), right_anchor - search_w - canvas.dp(12.0));
        let search_y = r.y + (r.h - search_h) / 2;
        let sr = Rect::new(search_x, search_y, search_w, search_h);
        let focused = ui.focus == TextFocus::Search;
        let hovered = ui.is_hovered(sr);
        let bg = if focused {
            pal.surface_bg
        } else if hovered {
            pal.control_hover
        } else {
            pal.control_bg
        };
        let rad = canvas.dpf(4.0);
        canvas.fill_rounded_rect(sr, rad, bg);
        canvas.stroke_rounded_rect(sr, rad, 1.0, if focused { pal.border } else { pal.border.with_alpha(180) });
        if focused {
            // Win11 bottom accent line on focused TextBox
            canvas.fill_rect(
                Rect::new(sr.x + canvas.dp(2.0), sr.bottom() - canvas.dp(2.0), sr.w - canvas.dp(4.0), canvas.dp(2.0)),
                pal.accent,
            );
        }
        // Magnifying glass icon
        let ico_r = Rect::new(sr.x + canvas.dp(8.0), sr.y, canvas.dp(20.0), sr.h);
        canvas.draw_text(IC_SEARCH, ico_r, pal.text_muted, FontKind::FluentIcon, 12.0, TextAlign::Center);

        let clear_w = if !ui.search_text.is_empty() { canvas.dp(26.0) } else { 0 };
        let text_r = Rect::new(ico_r.right() + canvas.dp(4.0), sr.y, (sr.w - canvas.dp(36.0) - clear_w).max(10), sr.h);
        if ui.search_text.is_empty() {
            let ph = if sr.w > canvas.dp(280.0) {
                "Digite um nome, editor ou PID para pesquisar"
            } else {
                "Pesquisar nome ou PID..."
            };
            canvas.draw_text(ph, text_r, pal.text_muted, FontKind::UiRegular, 12.0, TextAlign::Left);
        } else {
            canvas.draw_text(&ui.search_text, text_r, pal.text_primary, FontKind::UiRegular, 12.5, TextAlign::Left);
        }
        if focused && ui.caret_visible {
            let tw = canvas.measure_text_width(&ui.search_text, FontKind::UiRegular, 12.5);
            let cx = (text_r.x + tw + 1).min(text_r.right() - 2);
            canvas.fill_rect(Rect::new(cx, sr.y + canvas.dp(6.0), canvas.dp(1.2).max(1), sr.h - canvas.dp(12.0)), pal.text_primary);
        }
        ui.add_hit(sr, UiAction::FocusSearch, None);

        if !ui.search_text.is_empty() {
            let clr = Rect::new(sr.right() - clear_w, sr.y, clear_w, sr.h);
            if ui.is_hovered(clr) {
                canvas.fill_rounded_rect(clr.inset(canvas.dp(3.0)), canvas.dpf(3.0), pal.control_hover);
            }
            canvas.draw_text(IC_CLOSE, clr, pal.text_secondary, FontKind::FluentIcon, 9.0, TextAlign::Center);
            ui.add_hit(clr, UiAction::ClearSearch, Some("Limpar pesquisa"));
        }
    }

    // Per-tab Log Recorder pill ("Gravar log" / "Parar MM:SS")
    if let Some((rec_r, active_lbl)) = rec_draw {
        let r_hov = ui.is_hovered(rec_r);
        let compact_rec = r.w < canvas.dp(820.0);
        if let Some(label) = active_lbl {
            let bg = if r_hov { Color::rgb(218, 56, 40) } else { Color::rgb(196, 43, 28) };
            canvas.fill_rounded_rect(rec_r, canvas.dpf(4.0), bg);
            let sq = canvas.dp(7.0).max(5);
            let sq_r = if compact_rec {
                let s = canvas.dp(9.0).max(6);
                Rect::new(rec_r.x + (rec_r.w - s) / 2, rec_r.y + (rec_r.h - s) / 2, s, s)
            } else {
                Rect::new(rec_r.x + canvas.dp(10.0), rec_r.y + (rec_r.h - sq) / 2, sq, sq)
            };
            canvas.fill_rounded_rect(sq_r, canvas.dpf(1.5), Color::rgb(255, 255, 255));
            if !compact_rec {
                let tr = Rect::new(sq_r.right() + canvas.dp(7.0), rec_r.y, (rec_r.right() - sq_r.right() - canvas.dp(12.0)).max(10), rec_r.h);
                canvas.draw_text(&label, tr, Color::rgb(255, 255, 255), FontKind::UiSemibold, 11.5, TextAlign::Left);
            }
            ui.add_hit(rec_r, UiAction::ToggleTabRecording, Some("Parar gravação e salvar log da aba"));
        } else {
            let bg = if r_hov { pal.control_hover } else { pal.control_bg };
            canvas.fill_rounded_rect(rec_r, canvas.dpf(4.0), bg);
            canvas.stroke_rounded_rect(rec_r, canvas.dpf(4.0), 1.0, pal.border);
            let red = Color::rgb(228, 66, 52);
            if compact_rec {
                canvas.fill_circle(
                    rec_r.x as f32 + rec_r.w as f32 * 0.5,
                    rec_r.y as f32 + rec_r.h as f32 * 0.5,
                    canvas.dpf(4.5),
                    red,
                );
            } else {
                let dot_x = rec_r.x as f32 + canvas.dpf(13.0);
                let dot_y = rec_r.y as f32 + rec_r.h as f32 * 0.5;
                canvas.fill_circle(dot_x, dot_y, canvas.dpf(4.0), red);
                let tr = Rect::new(rec_r.x + canvas.dp(23.0), rec_r.y, (rec_r.w - canvas.dp(27.0)).max(10), rec_r.h);
                canvas.draw_text("Gravar log", tr, pal.text_primary, FontKind::UiRegular, 11.5, TextAlign::Left);
            }
            ui.add_hit(rec_r, UiAction::ToggleTabRecording, Some("Gravar log da aba atual (clique para iniciar/parar)"));
        }
    }

    // Widget/Pin quick button
    let w_hov = ui.is_hovered(widget_r);
    if w_hov {
        canvas.fill_rounded_rect(widget_r, canvas.dpf(4.0), pal.control_hover);
    }
    canvas.draw_text(
        IC_PIN,
        widget_r,
        if w_hov { pal.accent } else { pal.text_secondary },
        FontKind::FluentIcon,
        13.0,
        TextAlign::Center,
    );
    ui.add_hit(widget_r, UiAction::ToggleWidgetMode, Some("Widget flutuante / Fixar na barra de tarefas (Ctrl+W)"));

    // Caption buttons (Min, Max/Restore, Close)
    if ui.is_hovered(min_r) {
        canvas.fill_rect(min_r, pal.control_hover);
    }
    canvas.draw_text(IC_MINIMIZE, min_r, pal.text_primary, FontKind::FluentIcon, 10.0, TextAlign::Center);
    ui.add_hit(min_r, UiAction::Minimize, Some("Minimizar"));

    if ui.is_hovered(max_r) {
        canvas.fill_rect(max_r, pal.control_hover);
    }
    canvas.draw_text(
        if ui.is_maximized { IC_RESTORE } else { IC_MAXIMIZE },
        max_r,
        pal.text_primary,
        FontKind::FluentIcon,
        10.0,
        TextAlign::Center,
    );
    ui.add_hit(max_r, UiAction::MaximizeRestore, Some(if ui.is_maximized { "Restaurar" } else { "Maximizar" }));

    let close_hov = ui.is_hovered(close_r);
    if close_hov {
        canvas.fill_rect(close_r, pal.close_hover);
    }
    canvas.draw_text(
        IC_CLOSE,
        close_r,
        if close_hov { Color::rgb(255, 255, 255) } else { pal.text_primary },
        FontKind::FluentIcon,
        10.0,
        TextAlign::Center,
    );
    ui.add_hit(close_r, UiAction::Close, Some("Fechar"));
}

/// Draws the tiny blue Windows 11 Task Manager pulse-chart icon in the titlebar.
pub fn draw_mini_taskmgr_icon(canvas: &mut Canvas, r: Rect) {
    let rad = canvas.dpf(2.5);
    canvas.fill_rounded_rect(r, rad, Color::rgb(30, 144, 232));
    let top_h = (r.h / 4).max(2);
    canvas.fill_rect(Rect::new(r.x + 1, r.y + 1, (r.w - 2).max(1), top_h), Color::rgb(18, 86, 165));
    // Mini white pulse stroke inside icon
    let x0 = r.x as f32 + r.w as f32 * 0.12;
    let x1 = r.x as f32 + r.w as f32 * 0.34;
    let x2 = r.x as f32 + r.w as f32 * 0.50;
    let x3 = r.x as f32 + r.w as f32 * 0.68;
    let x4 = r.x as f32 + r.w as f32 * 0.88;
    let ym = r.y as f32 + r.h as f32 * 0.68;
    let yh = r.y as f32 + r.h as f32 * 0.36;
    let yl = r.y as f32 + r.h as f32 * 0.80;
    let w = canvas.dpf(1.2).max(1.0);
    let white = Color::rgb(255, 255, 255);
    canvas.draw_line_aa(x0, ym, x1, ym, w, white);
    canvas.draw_line_aa(x1, ym, x2, yh, w, white);
    canvas.draw_line_aa(x2, yh, x3, yl, w, white);
    canvas.draw_line_aa(x3, yl, x4, ym, w, white);
}

fn render_nav_rail(canvas: &mut Canvas, ui: &mut UiState, pal: &Palette, r: Rect, expanded: bool) {
    let pad = canvas.dp(4.0);
    // Dynamically compress vertical rhythm on short windows so ALL 8 main tabs + Settings remain visible down to 340dp!
    let total_slots = 10; // hamburger + 8 main tabs + Settings
    let avail_h = (r.h - canvas.dp(12.0)).max(total_slots * 18);
    let ideal_item_h = canvas.dp(36.0);
    let ideal_gap = canvas.dp(2.5);
    let needed_h = ideal_item_h * total_slots + ideal_gap * 9 + canvas.dp(8.0);
    let (item_h, gap, ham_gap) = if avail_h >= needed_h {
        (ideal_item_h, ideal_gap, canvas.dp(6.0))
    } else {
        let g = canvas.dp(1.0).max(1);
        let ih = ((avail_h - g * 10) / total_slots).clamp(canvas.dp(22.0), ideal_item_h);
        (ih, g, g * 2)
    };
    let mut y = r.y + canvas.dp(6.0);

    // Hamburger toggle button
    let ham_r = Rect::new(r.x + pad, y, r.w - pad * 2, item_h);
    if ui.is_hovered(ham_r) {
        canvas.fill_rounded_rect(ham_r, canvas.dpf(4.0), pal.control_hover);
    }
    let ico_box = Rect::new(ham_r.x, ham_r.y, canvas.dp(40.0), ham_r.h);
    canvas.draw_text(IC_HAMBURGER, ico_box, pal.text_primary, FontKind::FluentIcon, 14.0, TextAlign::Center);
    ui.add_hit(ham_r, UiAction::ToggleNavExpanded, Some("Expandir / recolher navegação"));
    y += item_h + ham_gap;

    // Main tabs
    for tab in NavTab::MAIN_TABS {
        let ir = Rect::new(r.x + pad, y, r.w - pad * 2, item_h);
        draw_nav_item(canvas, ui, pal, ir, tab, expanded);
        y += item_h + gap;
    }

    // Bottom pinned Settings button (always fits now!)
    let set_y = (r.bottom() - item_h - canvas.dp(6.0)).max(y);
    if set_y + item_h <= r.bottom() + 2 {
        let set_r = Rect::new(r.x + pad, set_y, r.w - pad * 2, item_h);
        draw_nav_item(canvas, ui, pal, set_r, NavTab::Settings, expanded);
    }
}

fn draw_nav_item(canvas: &mut Canvas, ui: &mut UiState, pal: &Palette, ir: Rect, tab: NavTab, expanded: bool) {
    let active = ui.active_tab == tab;
    let hovered = ui.is_hovered(ir);
    if active {
        canvas.fill_rounded_rect(ir, canvas.dpf(4.0), pal.control_bg);
        // Authentic Windows 11 vertical rounded green accent pill on left edge!
        let pill_w = canvas.dp(3.0).max(2);
        let pill_h = canvas.dp(16.0);
        let pill_r = Rect::new(ir.x + 1, ir.y + (ir.h - pill_h) / 2, pill_w, pill_h);
        canvas.fill_rounded_rect(pill_r, pill_w as f32 * 0.5, pal.accent);
    } else if hovered {
        canvas.fill_rounded_rect(ir, canvas.dpf(4.0), pal.control_hover);
    }
    let ico_box = Rect::new(ir.x, ir.y, canvas.dp(40.0), ir.h);
    canvas.draw_text(
        tab.icon(),
        ico_box,
        if active { pal.text_primary } else { pal.text_secondary },
        FontKind::FluentIcon,
        15.0,
        TextAlign::Center,
    );
    if ui.recording.as_ref().is_some_and(|rec| rec.tab == tab) {
        canvas.fill_circle(
            (ico_box.right() - canvas.dp(7.0)) as f32,
            (ico_box.y + canvas.dp(7.0)) as f32,
            canvas.dpf(3.0).max(2.0),
            Color::rgb(228, 66, 52),
        );
    }
    if expanded {
        let lbl = Rect::new(ico_box.right() + canvas.dp(2.0), ir.y, (ir.w - canvas.dp(48.0)).max(0), ir.h);
        canvas.draw_text(
            tab.label_pt(),
            lbl,
            if active { pal.text_primary } else { pal.text_secondary },
            if active { FontKind::UiSemibold } else { FontKind::UiRegular },
            13.0,
            TextAlign::Left,
        );
    }
    ui.add_hit(ir, UiAction::SelectTab(tab), if expanded { None } else { Some(tab.label_pt()) });
}

/// Draws a sleek Win11 scrollbar when `max_scroll_y > 0`.
pub fn render_scrollbar(canvas: &mut Canvas, ui: &mut UiState, pal: &Palette, track: Rect, content_h: i32, view_h: i32) {
    if content_h <= view_h || track.h < 20 {
        ui.max_scroll_y = 0;
        ui.scroll_y = 0;
        return;
    }
    ui.max_scroll_y = (content_h - view_h).max(0);
    ui.clamp_scroll();
    ui.scrollbar_rect = track;

    let ratio = (view_h as f32 / content_h as f32).clamp(0.08, 1.0);
    let thumb_h = ((track.h as f32 * ratio).round() as i32).max(canvas.dp(28.0)).min(track.h);
    let travel = (track.h - thumb_h).max(1);
    let pos_frac = ui.scroll_y as f32 / ui.max_scroll_y.max(1) as f32;
    let thumb_y = track.y + (pos_frac * travel as f32).round() as i32;

    let hov = ui.is_hovered(track) || ui.dragging_scrollbar;
    let bar_w = if hov { canvas.dp(6.0) } else { canvas.dp(3.5).max(3) };
    let bar_x = track.right() - bar_w - canvas.dp(2.0);
    let thumb = Rect::new(bar_x, thumb_y, bar_w, thumb_h);
    ui.scrollbar_thumb_rect = Rect::new(track.x, thumb_y, track.w, thumb_h);

    let col = if ui.dragging_scrollbar {
        pal.text_secondary
    } else if hov {
        pal.text_muted
    } else {
        pal.border
    };
    canvas.fill_rounded_rect(thumb, bar_w as f32 * 0.5, col);
}

fn render_toast(canvas: &mut Canvas, ui: &mut UiState, pal: &Palette, msg: &str, area: Rect) {
    let tw = canvas.measure_text_width(msg, FontKind::UiSemibold, 12.5);
    let w = (tw + canvas.dp(28.0)).min(area.w - canvas.dp(24.0)).max(canvas.dp(120.0));
    let h = canvas.dp(34.0);
    let r = Rect::new(area.x + (area.w - w) / 2, area.bottom() - h - canvas.dp(14.0), w, h);
    let actionable = ui.toast_action.is_some();
    let bg = if actionable && ui.is_hovered(r) {
        pal.control_hover
    } else {
        pal.surface_alt
    };
    canvas.fill_rounded_rect(r, canvas.dpf(6.0), bg);
    canvas.stroke_rounded_rect(r, canvas.dpf(6.0), 1.0, pal.accent);
    canvas.draw_text(msg, r.inset(canvas.dp(8.0)), pal.text_primary, FontKind::UiSemibold, 12.0, TextAlign::Center);
    if let Some(act) = ui.toast_action.clone() {
        ui.add_hit(r, act, Some("Clique para abrir no Bloco de Notas"));
    }
}

fn render_tooltip(canvas: &mut Canvas, ui: &UiState, pal: &Palette, tip: &str) {
    let tw = canvas.measure_text_width(tip, FontKind::UiRegular, 11.5);
    let w = tw + canvas.dp(16.0);
    let h = canvas.dp(26.0);
    let mut x = ui.hover_x + canvas.dp(10.0);
    let mut y = ui.hover_y + canvas.dp(18.0);
    if x + w > canvas.width - 6 {
        x = (canvas.width - w - 6).max(4);
    }
    if y + h > canvas.height - 6 {
        y = (ui.hover_y - h - 8).max(4);
    }
    let r = Rect::new(x, y, w, h);
    canvas.fill_rounded_rect(r, canvas.dpf(4.0), pal.surface_alt);
    canvas.stroke_rounded_rect(r, canvas.dpf(4.0), 1.0, pal.border);
    canvas.draw_text(tip, r, pal.text_primary, FontKind::UiRegular, 11.5, TextAlign::Center);
}

/// Renders the fully-functional Windows 11 "Criar nova tarefa" modal dialog!
fn render_run_dialog(canvas: &mut Canvas, ui: &mut UiState, cfg: &AppConfig, pal: &Palette, full: Rect) {
    // Scrim backdrop — captures clicks outside to dismiss
    canvas.fill_rect(full, Color::rgba(0, 0, 0, if pal.is_dark { 145 } else { 90 }));
    ui.add_hit(full, UiAction::RunDialogClose, None);

    let dw = canvas.dp(460.0).min(full.w - canvas.dp(32.0)).max(canvas.dp(290.0));
    let has_err = ui.run_dialog.error.is_some();
    let dh = canvas.dp(if has_err { 286.0 } else { 256.0 }).min(full.h - canvas.dp(24.0));
    let dr = Rect::new(full.x + (full.w - dw) / 2, full.y + (full.h - dh) / 2, dw, dh);
    let rad = canvas.dpf(8.0);

    canvas.fill_rounded_rect(dr, rad, pal.surface_alt);
    canvas.stroke_rounded_rect(dr, rad, 1.0, pal.border);
    // Block scrim close inside dialog card
    ui.add_hit(dr, UiAction::RunDialogFocusInput, None);

    let pad = canvas.dp(20.0);
    let mut y = dr.y + canvas.dp(16.0);

    // Header
    canvas.draw_text(
        "Criar nova tarefa",
        Rect::new(dr.x + pad, y, dw - pad * 2 - canvas.dp(32.0), canvas.dp(26.0)),
        pal.text_primary,
        FontKind::DisplaySemibold,
        17.0,
        TextAlign::Left,
    );
    let close_r = Rect::new(dr.right() - canvas.dp(38.0), y - canvas.dp(2.0), canvas.dp(28.0), canvas.dp(28.0));
    if ui.is_hovered(close_r) {
        canvas.fill_rounded_rect(close_r, canvas.dpf(4.0), pal.control_hover);
    }
    canvas.draw_text(IC_CLOSE, close_r, pal.text_secondary, FontKind::FluentIcon, 10.0, TextAlign::Center);
    ui.add_hit(close_r, UiAction::RunDialogClose, None);
    y += canvas.dp(32.0);

    // Description
    canvas.draw_text_wrapped(
        "Digite o nome de um programa, pasta, documento ou recurso da Internet e o Windows o abrirá para você.",
        Rect::new(dr.x + pad, y, dw - pad * 2, canvas.dp(34.0)),
        pal.text_secondary,
        FontKind::UiRegular,
        12.0,
    );
    y += canvas.dp(40.0);

    // Label + TextBox
    let lbl_w = canvas.dp(44.0);
    let inp_h = canvas.dp(32.0);
    canvas.draw_text("Abrir:", Rect::new(dr.x + pad, y, lbl_w, inp_h), pal.text_primary, FontKind::UiRegular, 12.5, TextAlign::Left);
    let inp_r = Rect::new(dr.x + pad + lbl_w, y, dw - pad * 2 - lbl_w, inp_h);
    let focused = ui.focus == TextFocus::RunDialog;
    canvas.fill_rounded_rect(inp_r, canvas.dpf(4.0), pal.surface_bg);
    canvas.stroke_rounded_rect(inp_r, canvas.dpf(4.0), 1.0, pal.border);
    if focused {
        canvas.fill_rect(
            Rect::new(inp_r.x + 2, inp_r.bottom() - canvas.dp(2.0), inp_r.w - 4, canvas.dp(2.0)),
            pal.accent,
        );
    }
    let text_in = inp_r.inset(canvas.dp(8.0));
    if ui.run_dialog.text.is_empty() {
        canvas.draw_text("Ex.: cmd, powershell, explorer, msconfig...", text_in, pal.text_muted, FontKind::UiRegular, 12.0, TextAlign::Left);
    } else {
        canvas.draw_text(&ui.run_dialog.text, text_in, pal.text_primary, FontKind::UiRegular, 12.5, TextAlign::Left);
    }
    if focused && ui.caret_visible {
        let tw = canvas.measure_text_width(&ui.run_dialog.text, FontKind::UiRegular, 12.5);
        let cx = (text_in.x + tw + 1).min(text_in.right() - 2);
        canvas.fill_rect(Rect::new(cx, inp_r.y + canvas.dp(6.0), canvas.dp(1.2).max(1), inp_r.h - canvas.dp(12.0)), pal.text_primary);
    }
    ui.add_hit(inp_r, UiAction::RunDialogFocusInput, None);
    y += inp_h + canvas.dp(10.0);

    // Quick recent commands chips (super convenient!)
    let mut cx = dr.x + pad + lbl_w;
    let chip_h = canvas.dp(22.0);
    for cmd in cfg.run_history.iter().take(5) {
        let cw = canvas.measure_text_width(cmd, FontKind::UiRegular, 11.0) + canvas.dp(14.0);
        if cx + cw > dr.right() - pad {
            break;
        }
        let cr = Rect::new(cx, y, cw, chip_h);
        canvas.fill_rounded_rect(cr, canvas.dpf(4.0), if ui.is_hovered(cr) { pal.control_hover } else { pal.control_bg });
        canvas.stroke_rounded_rect(cr, canvas.dpf(4.0), 1.0, pal.border);
        canvas.draw_text(cmd, cr, pal.text_secondary, FontKind::UiRegular, 11.0, TextAlign::Center);
        ui.add_hit(cr, UiAction::RunDialogPickHistory(cmd.clone()), None);
        cx += cw + canvas.dp(6.0);
    }
    y += chip_h + canvas.dp(12.0);

    // Admin checkbox
    let chk_r = Rect::new(dr.x + pad + lbl_w, y, dw - pad * 2 - lbl_w, canvas.dp(24.0));
    let box_sz = canvas.dp(16.0);
    let box_r = Rect::new(chk_r.x, chk_r.y + (chk_r.h - box_sz) / 2, box_sz, box_sz);
    if ui.run_dialog.as_admin {
        canvas.fill_rounded_rect(box_r, canvas.dpf(3.0), pal.accent);
        canvas.draw_text(IC_CHECK, box_r, pal.accent_text, FontKind::FluentIcon, 10.0, TextAlign::Center);
    } else {
        canvas.fill_rounded_rect(box_r, canvas.dpf(3.0), pal.surface_bg);
        canvas.stroke_rounded_rect(box_r, canvas.dpf(3.0), 1.0, pal.text_muted);
    }
    canvas.draw_text(
        "Criar esta tarefa com privilégios administrativos.",
        Rect::new(box_r.right() + canvas.dp(8.0), chk_r.y, chk_r.w - box_sz - canvas.dp(8.0), chk_r.h),
        pal.text_primary,
        FontKind::UiRegular,
        12.0,
        TextAlign::Left,
    );
    ui.add_hit(chk_r, UiAction::RunDialogToggleAdmin, None);
    y += canvas.dp(28.0);

    if let Some(ref err) = ui.run_dialog.error {
        canvas.draw_text(
            err,
            Rect::new(dr.x + pad, y, dw - pad * 2, canvas.dp(22.0)),
            pal.danger,
            FontKind::UiRegular,
            11.5,
            TextAlign::Left,
        );
    }

    // Bottom footer buttons bar
    let foot_h = canvas.dp(54.0);
    let foot = Rect::new(dr.x + 1, dr.bottom() - foot_h, dw - 2, foot_h - 1);
    canvas.fill_rect(Rect::new(foot.x, foot.y, foot.w, 1), pal.divider);
    let bw = canvas.dp(96.0);
    let bh = canvas.dp(30.0);
    let by = foot.y + (foot_h - bh) / 2;
    let gap = canvas.dp(8.0);

    let browse_r = Rect::new(dr.right() - pad - bw, by, bw, bh);
    let cancel_r = Rect::new(browse_r.x - gap - bw, by, bw, bh);
    let ok_r = Rect::new(cancel_r.x - gap - bw, by, bw, bh);

    // OK (primary accent)
    let ok_bg = if ui.is_hovered(ok_r) { pal.accent.lerp(Color::rgb(255, 255, 255), 0.12) } else { pal.accent };
    canvas.fill_rounded_rect(ok_r, canvas.dpf(4.0), ok_bg);
    canvas.draw_text("OK", ok_r, pal.accent_text, FontKind::UiSemibold, 12.5, TextAlign::Center);
    ui.add_hit(ok_r, UiAction::RunDialogExecute, None);

    // Cancelar
    canvas.fill_rounded_rect(cancel_r, canvas.dpf(4.0), if ui.is_hovered(cancel_r) { pal.control_hover } else { pal.control_bg });
    canvas.stroke_rounded_rect(cancel_r, canvas.dpf(4.0), 1.0, pal.border);
    canvas.draw_text("Cancelar", cancel_r, pal.text_primary, FontKind::UiRegular, 12.5, TextAlign::Center);
    ui.add_hit(cancel_r, UiAction::RunDialogClose, None);

    // Procurar...
    canvas.fill_rounded_rect(browse_r, canvas.dpf(4.0), if ui.is_hovered(browse_r) { pal.control_hover } else { pal.control_bg });
    canvas.stroke_rounded_rect(browse_r, canvas.dpf(4.0), 1.0, pal.border);
    canvas.draw_text("Procurar...", browse_r, pal.text_primary, FontKind::UiRegular, 12.5, TextAlign::Center);
    ui.add_hit(browse_r, UiAction::RunDialogBrowse, None);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::telemetry::processes::ProcessEntry;

    #[test]
    fn test_selected_pids_details_tab_and_group_primary_order() {
        let mut engine = TelemetryEngine::new_fast();
        engine.snapshot.processes = vec![
            ProcessEntry {
                pid: 100,
                exe_name: "Edge.exe".into(),
                display_name: "Microsoft Edge".into(),
                mem_private_ws: 40 * 1024 * 1024,
                ..Default::default()
            },
            ProcessEntry {
                pid: 200,
                exe_name: "Edge.exe".into(),
                display_name: "Microsoft Edge".into(),
                mem_private_ws: 320 * 1024 * 1024,
                ..Default::default()
            },
            ProcessEntry {
                pid: 300,
                exe_name: "notepad.exe".into(),
                display_name: "Bloco de Notas".into(),
                mem_private_ws: 12 * 1024 * 1024,
                ..Default::default()
            },
        ];

        let mut ui = UiState::default();
        ui.active_tab = NavTab::Processes;
        ui.selected_proc = SelectedProcessTarget::Group("edge.exe|microsoft edge".into());
        // Highest-memory PID must come first so Inspector & Context Menu inspect the primary process!
        assert_eq!(ui.selected_pids(&engine, true), vec![200, 100]);

        // Switching to Details tab MUST use selected_detail_pid, never stale Processes group selection!
        ui.active_tab = NavTab::Details;
        ui.selected_detail_pid = None;
        assert!(ui.selected_pids(&engine, true).is_empty());
        ui.selected_detail_pid = Some(300);
        assert_eq!(ui.selected_pids(&engine, true), vec![300]);
    }
}
