//! Win32 helpers: UTF-16, DWM chrome, Taskbar docking, Clipboard, Run dialog, Tray, Icon.

use crate::config::WidgetDock;
use crate::theme::Color;
use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::{CloseHandle, GlobalFree, HGLOBAL, HWND, LPARAM, MAX_PATH, POINT, RECT};
use windows_sys::Win32::Graphics::Dwm::{
    DwmExtendFrameIntoClientArea, DwmSetWindowAttribute, DWMWA_BORDER_COLOR,
    DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND,
};
use windows_sys::Win32::Graphics::Gdi::{
    CreateBitmap, CreateDIBSection, DeleteObject, GetMonitorInfoW, MonitorFromPoint,
    MonitorFromWindow, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS, MONITORINFO,
    MONITOR_DEFAULTTOPRIMARY,
};
use windows_sys::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard, SetClipboardData,
};
use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows_sys::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
use windows_sys::Win32::System::ProcessStatus::{
    K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX,
};
use windows_sys::Win32::Security::{GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY};
use windows_sys::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW,
    HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, KEY_SET_VALUE, REG_DWORD, REG_SZ,
};
use windows_sys::Win32::System::Threading::{
    CreateProcessW, GetCurrentProcess, OpenProcessToken, SetProcessWorkingSetSize,
    WaitForInputIdle, PROCESS_INFORMATION, STARTUPINFOW,
};
use windows_sys::Win32::UI::Controls::Dialogs::{
    GetOpenFileNameW, OFN_EXPLORER, OFN_FILEMUSTEXIST, OFN_NOCHANGEDIR, OFN_PATHMUSTEXIST,
    OPENFILENAMEW,
};
use windows_sys::Win32::UI::Controls::MARGINS;
use windows_sys::Win32::UI::Shell::{
    SHQueryUserNotificationState, ShellExecuteW, Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE,
    NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY, NOTIFYICONDATAW, QUNS_BUSY,
    QUNS_PRESENTATION_MODE, QUNS_RUNNING_D3D_FULL_SCREEN,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateIconIndirect, FindWindowW, GetWindowRect, HICON, ICONINFO, SW_SHOWNORMAL,
};

pub const WM_TRAYICON: u32 = 0x8000 + 101; // WM_APP + 101

pub fn to_wide(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(std::iter::once(0)).collect()
}

pub fn from_wide_slice(slice: &[u16]) -> String {
    let end = slice.iter().position(|&c| c == 0).unwrap_or(slice.len());
    String::from_utf16_lossy(&slice[..end])
}

/// Checks Windows 11 system preference (`AppsUseLightTheme == 0` means Dark Mode).
pub fn system_prefers_dark() -> bool {
    unsafe {
        let subkey = to_wide("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize");
        let value = to_wide("AppsUseLightTheme");
        let mut hkey: HKEY = null_mut();
        if RegOpenKeyExW(HKEY_CURRENT_USER, subkey.as_ptr(), 0, KEY_READ, &mut hkey) != 0 {
            return true;
        }
        let mut data: u32 = 0;
        let mut data_len = std::mem::size_of::<u32>() as u32;
        let mut reg_type: u32 = 0;
        let ok = RegQueryValueExW(
            hkey,
            value.as_ptr(),
            null_mut(),
            &mut reg_type,
            &mut data as *mut u32 as *mut u8,
            &mut data_len,
        ) == 0;
        RegCloseKey(hkey);
        if ok && reg_type == REG_DWORD {
            data == 0
        } else {
            true
        }
    }
}

/// Applies Windows 11 native dark/light mode to Win32 popup menus (`uxtheme.dll` ordinals 135 & 136).
pub fn apply_win11_menu_theme(is_dark: bool) {
    unsafe {
        let dll = to_wide("uxtheme.dll");
        let hmod = LoadLibraryW(dll.as_ptr());
        if hmod.is_null() {
            return;
        }
        // Ordinal 135: SetPreferredAppMode (1 = AllowDark, 2 = ForceDark, 3 = ForceLight)
        if let Some(p) = GetProcAddress(hmod, 135usize as *const u8) {
            let set_mode: unsafe extern "system" fn(i32) -> i32 = std::mem::transmute(p);
            set_mode(if is_dark { 2 } else { 3 });
        }
        // Ordinal 136: FlushMenuThemes
        if let Some(p) = GetProcAddress(hmod, 136usize as *const u8) {
            let flush: unsafe extern "system" fn() = std::mem::transmute(p);
            flush();
        }
        // Keep uxtheme loaded (standard system DLL already mapped in GUI apps)
    }
}

/// Applies Windows 11 native dark mode, rounded corners, border tint, and 1px frame shadow.
pub fn apply_win11_dwm(hwnd: HWND, is_dark: bool, border_color: Color, is_widget: bool) {
    apply_win11_menu_theme(is_dark);
    unsafe {
        let dark_val: i32 = if is_dark { 1 } else { 0 };
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE as u32,
            &dark_val as *const i32 as *const _,
            std::mem::size_of::<i32>() as u32,
        );
        let corner: i32 = DWMWCP_ROUND as i32;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE as u32,
            &corner as *const i32 as *const _,
            std::mem::size_of::<i32>() as u32,
        );
        let cref: u32 = border_color.to_colorref();
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_BORDER_COLOR as u32,
            &cref as *const u32 as *const _,
            std::mem::size_of::<u32>() as u32,
        );
        // Only extend 1px top frame shadow on full overlapped window (avoid 1px glass line on layered WS_POPUP widget)
        let margins = MARGINS {
            cxLeftWidth: 0,
            cxRightWidth: 0,
            cyTopHeight: if is_widget { 0 } else { 1 },
            cyBottomHeight: 0,
        };
        let _ = DwmExtendFrameIntoClientArea(hwnd, &margins);
    }
}

/// Immediately trims unused pages from our process working set to keep RAM ultra-low.
pub fn trim_working_set() {
    unsafe {
        let _ = SetProcessWorkingSetSize(GetCurrentProcess(), usize::MAX, usize::MAX);
    }
}

/// Returns our own process Private Working Set / PrivateUsage and WorkingSetSize in bytes.
pub fn self_memory_bytes() -> (u64, u64) {
    unsafe {
        let mut pmc: PROCESS_MEMORY_COUNTERS_EX = std::mem::zeroed();
        pmc.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
        if K32GetProcessMemoryInfo(
            GetCurrentProcess(),
            &mut pmc as *mut PROCESS_MEMORY_COUNTERS_EX as *mut _,
            pmc.cb,
        ) != 0
        {
            (pmc.PrivateUsage as u64, pmc.WorkingSetSize as u64)
        } else {
            (0, 0)
        }
    }
}

/// Detects whether a fullscreen D3D/exclusive game or presentation is currently active.
pub fn is_fullscreen_app_active() -> bool {
    unsafe {
        let mut state = 0i32;
        if SHQueryUserNotificationState(&mut state) == 0 {
            state == QUNS_BUSY
                || state == QUNS_RUNNING_D3D_FULL_SCREEN
                || state == QUNS_PRESENTATION_MODE
        } else {
            false
        }
    }
}

/// Computes the physical pixel rectangle `(x, y, w, h)` for the floating/taskbar widget.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct DockRect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

pub fn compute_dock_rect(
    dock: WidgetDock,
    desired_w: i32,
    desired_h: i32,
    saved_x: Option<i32>,
    saved_y: Option<i32>,
    monitor_rc: RECT,
    work_rc: RECT,
    taskbar_rc: Option<RECT>,
    dpi: u32,
) -> DockRect {
    let scale = dpi.max(96) as f32 / 96.0;
    let margin = (8.0 * scale).round() as i32;
    let mon_w = (monitor_rc.right - monitor_rc.left).max(320);
    let mon_h = (monitor_rc.bottom - monitor_rc.top).max(240);

    let tb = taskbar_rc.unwrap_or(RECT {
        left: monitor_rc.left,
        top: work_rc.bottom,
        right: monitor_rc.right,
        bottom: monitor_rc.bottom,
    });
    let tb_h = (tb.bottom - tb.top).max((40.0 * scale).round() as i32);

    match dock {
        WidgetDock::TaskbarLeft | WidgetDock::TaskbarCenter | WidgetDock::TaskbarRight => {
            // Fit neatly inside the Windows 11 taskbar height with clean vertical padding!
            let pad_v = (4.0 * scale).round() as i32;
            let raw_tb_h = (tb.bottom - tb.top).max(0);
            let h = (tb_h - pad_v * 2).clamp((28.0 * scale).round() as i32, desired_h.max(tb_h - pad_v * 2));
            let w = desired_w.min((mon_w * 42) / 100).max((180.0 * scale).round() as i32);
            // Guard against auto-hidden taskbar (where tb height is ~2px at monitor bottom)
            let ideal_y = if raw_tb_h < (24.0 * scale).round() as i32 {
                monitor_rc.bottom - h - pad_v
            } else {
                tb.top + (tb_h - h) / 2
            };
            let y = ideal_y.clamp(monitor_rc.top, (monitor_rc.bottom - h).max(monitor_rc.top));
            let x = match dock {
                WidgetDock::TaskbarLeft => tb.left + margin,
                WidgetDock::TaskbarCenter => tb.left + ((tb.right - tb.left) - w) / 2,
                WidgetDock::TaskbarRight => {
                    // Leave space for system tray clock/icons on the far right (~210dp)
                    let tray_reserve = (210.0 * scale).round() as i32;
                    (tb.right - tray_reserve - w).max(tb.left + margin)
                }
                _ => tb.left + margin,
            };
            let x = x.clamp(monitor_rc.left, (monitor_rc.right - w).max(monitor_rc.left));
            DockRect { x, y, w, h }
        }
        WidgetDock::AboveTaskbarRight => {
            let w = desired_w.min(mon_w - margin * 2);
            let h = desired_h.min(mon_h - margin * 2);
            let x = work_rc.right - w - margin;
            let y = work_rc.bottom - h - margin;
            DockRect { x, y, w, h }
        }
        WidgetDock::TopRight => {
            let w = desired_w.min(mon_w - margin * 2);
            let h = desired_h.min(mon_h - margin * 2);
            let x = work_rc.right - w - margin;
            let y = work_rc.top + margin;
            DockRect { x, y, w, h }
        }
        WidgetDock::Free => {
            let w = desired_w.min(mon_w - margin * 2);
            let h = desired_h.min(mon_h - margin * 2);
            let def_x = work_rc.right - w - margin * 2;
            let def_y = work_rc.bottom - h - margin * 2;
            let x = saved_x.unwrap_or(def_x).clamp(monitor_rc.left, monitor_rc.right - w.min(80));
            let y = saved_y.unwrap_or(def_y).clamp(monitor_rc.top, monitor_rc.bottom - h.min(40));
            DockRect { x, y, w, h }
        }
    }
}

/// Queries the actual primary taskbar & monitor geometry and computes the widget rect.
pub fn get_live_widget_rect(
    hwnd: HWND,
    dock: WidgetDock,
    desired_w_px: i32,
    desired_h_px: i32,
    saved_x: Option<i32>,
    saved_y: Option<i32>,
    dpi: u32,
) -> DockRect {
    unsafe {
        let tb_class = to_wide("Shell_TrayWnd");
        let tb_hwnd = FindWindowW(tb_class.as_ptr(), null());
        let mut tb_rc = RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        let has_tb = !tb_hwnd.is_null() && GetWindowRect(tb_hwnd, &mut tb_rc) != 0;

        let hmon = if has_tb {
            MonitorFromWindow(tb_hwnd, MONITOR_DEFAULTTOPRIMARY)
        } else if !hwnd.is_null() {
            MonitorFromWindow(hwnd, MONITOR_DEFAULTTOPRIMARY)
        } else {
            MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY)
        };
        let mut mi: MONITORINFO = std::mem::zeroed();
        mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        if GetMonitorInfoW(hmon, &mut mi) == 0 {
            mi.rcMonitor = RECT {
                left: 0,
                top: 0,
                right: 1920,
                bottom: 1080,
            };
            mi.rcWork = RECT {
                left: 0,
                top: 0,
                right: 1920,
                bottom: 1032,
            };
        }
        compute_dock_rect(
            dock,
            desired_w_px,
            desired_h_px,
            saved_x,
            saved_y,
            mi.rcMonitor,
            mi.rcWork,
            if has_tb { Some(tb_rc) } else { None },
            dpi,
        )
    }
}

/// Copies a UTF-8 string to the Windows clipboard.
pub fn copy_to_clipboard(hwnd: HWND, text: &str) -> bool {
    let wide = to_wide(text);
    let bytes = wide.len() * 2;
    unsafe {
        if OpenClipboard(hwnd) == 0 {
            return false;
        }
        EmptyClipboard();
        let hmem: HGLOBAL = GlobalAlloc(GMEM_MOVEABLE, bytes);
        if hmem.is_null() {
            CloseClipboard();
            return false;
        }
        let ptr = GlobalLock(hmem) as *mut u16;
        if ptr.is_null() {
            GlobalFree(hmem);
            CloseClipboard();
            return false;
        }
        std::ptr::copy_nonoverlapping(wide.as_ptr(), ptr, wide.len());
        GlobalUnlock(hmem);
        const CF_UNICODETEXT: u32 = 13;
        if SetClipboardData(CF_UNICODETEXT, hmem).is_null() {
            GlobalFree(hmem);
            CloseClipboard();
            return false;
        }
        CloseClipboard();
        true
    }
}

/// Reads plain Unicode text from the Windows clipboard.
pub fn paste_from_clipboard(hwnd: HWND) -> Option<String> {
    const CF_UNICODETEXT: u32 = 13;
    unsafe {
        if OpenClipboard(hwnd) == 0 {
            return None;
        }
        let handle = GetClipboardData(CF_UNICODETEXT);
        if handle.is_null() {
            CloseClipboard();
            return None;
        }
        let ptr = GlobalLock(handle) as *const u16;
        let res = if !ptr.is_null() {
            let mut len = 0usize;
            while len < 8192 && *ptr.add(len) != 0 {
                len += 1;
            }
            let s = String::from_utf16_lossy(std::slice::from_raw_parts(ptr, len));
            GlobalUnlock(handle);
            Some(s)
        } else {
            None
        };
        CloseClipboard();
        res
    }
}

/// Splits a Run command line into `(program, arguments)` properly handling quotes.
pub fn split_command_line(input: &str) -> (String, String) {
    let s = input.trim();
    if s.is_empty() {
        return (String::new(), String::new());
    }
    if let Some(rest) = s.strip_prefix('"') {
        if let Some(end_quote) = rest.find('"') {
            let prog = rest[..end_quote].trim().to_string();
            let args = rest[end_quote + 1..].trim().to_string();
            return (prog, args);
        }
    }
    // Check if the full unquoted string itself is an existing file or directory or URI scheme
    if std::path::Path::new(s).exists() || s.contains("://") || s.starts_with("ms-") {
        return (s.to_string(), String::new());
    }
    if let Some(idx) = s.find(char::is_whitespace) {
        (s[..idx].to_string(), s[idx..].trim().to_string())
    } else {
        (s.to_string(), String::new())
    }
}

/// Executes a command/path/URL via `ShellExecuteW`, optionally elevated (`runas`).
pub fn shell_execute_command(hwnd: HWND, command: &str, as_admin: bool) -> Result<(), String> {
    let (prog, args) = split_command_line(command);
    if prog.is_empty() {
        return Err("Digite um programa, pasta, documento ou recurso.".to_string());
    }
    let verb = to_wide(if as_admin { "runas" } else { "open" });
    let file = to_wide(&prog);
    let params = if args.is_empty() {
        None
    } else {
        Some(to_wide(&args))
    };
    unsafe {
        let rc = ShellExecuteW(
            hwnd,
            verb.as_ptr(),
            file.as_ptr(),
            params.as_ref().map_or(null(), |v| v.as_ptr()),
            null(),
            SW_SHOWNORMAL,
        ) as isize;
        if rc > 32 {
            Ok(())
        } else {
            Err(match rc {
                2 | 3 => format!("Arquivo ou comando não encontrado: \"{}\"", prog),
                5 => "Acesso negado ao executar esta tarefa.".to_string(),
                1223 => "Elevação cancelada pelo usuário.".to_string(),
                _ => format!("Não foi possível executar \"{}\" (código {}).", prog, rc),
            })
        }
    }
}

/// Opens a Win32 file picker for the "Procurar..." button inside "Executar nova tarefa".
pub fn browse_for_executable(hwnd: HWND) -> Option<String> {
    let mut file_buf = vec![0u16; MAX_PATH as usize * 4];
    let filter: Vec<u16> = "Programas (*.exe;*.bat;*.cmd;*.msc)\0*.exe;*.bat;*.cmd;*.msc\0Todos os arquivos (*.*)\0*.*\0\0"
        .encode_utf16()
        .collect();
    let title = to_wide("Procurar programa");
    unsafe {
        let mut ofn: OPENFILENAMEW = std::mem::zeroed();
        ofn.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
        ofn.hwndOwner = hwnd;
        ofn.lpstrFilter = filter.as_ptr();
        ofn.lpstrFile = file_buf.as_mut_ptr();
        ofn.nMaxFile = file_buf.len() as u32;
        ofn.lpstrTitle = title.as_ptr();
        ofn.Flags = OFN_EXPLORER | OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR;
        if GetOpenFileNameW(&mut ofn) != 0 {
            let path = from_wide_slice(&file_buf);
            if path.contains(' ') {
                Some(format!("\"{}\"", path))
            } else {
                Some(path)
            }
        } else {
            None
        }
    }
}

/// Opens a Win32 file picker for any file (used by "Quem está travando este arquivo?").
pub fn browse_for_any_file(hwnd: HWND) -> Option<String> {
    let mut file_buf = vec![0u16; MAX_PATH as usize * 4];
    let filter: Vec<u16> = "Todos os arquivos (*.*)\0*.*\0\0".encode_utf16().collect();
    let title = to_wide("Escolher arquivo para verificar travamento");
    unsafe {
        let mut ofn: OPENFILENAMEW = std::mem::zeroed();
        ofn.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
        ofn.hwndOwner = hwnd;
        ofn.lpstrFilter = filter.as_ptr();
        ofn.lpstrFile = file_buf.as_mut_ptr();
        ofn.nMaxFile = file_buf.len() as u32;
        ofn.lpstrTitle = title.as_ptr();
        ofn.Flags = OFN_EXPLORER | OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR;
        if GetOpenFileNameW(&mut ofn) != 0 {
            let path = from_wide_slice(&file_buf);
            if path.is_empty() { None } else { Some(path) }
        } else {
            None
        }
    }
}

/// Percent-encodes a query string component for safe browser searches.
pub fn url_encode_query(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 2);
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char);
            }
            b' ' => out.push('+'),
            _ => {
                out.push_str(&format!("%{:02X}", b));
            }
        }
    }
    out
}

/// Opens the default browser to search information about a process name online.
pub fn search_process_online(hwnd: HWND, name: &str) {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return;
    }
    let url = format!("https://www.bing.com/search?q={}", url_encode_query(trimmed));
    let _ = shell_execute_command(hwnd, &url, false);
}

// ============================================================================
// Built-in Windows Task Manager Replacement (IFEO Debugger)
// ============================================================================

const IFEO_TASKMGR_KEY: &str =
    "SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion\\Image File Execution Options\\taskmgr.exe";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TaskMgrReplaceStatus {
    ReplacedByUs,
    NativeMicrosoft,
    ReplacedByOther(String),
}

/// Extracts the normalized executable path from an IFEO `Debugger` value (quoted or unquoted).
pub fn parse_ifeo_debugger_path(raw: &str) -> String {
    let trimmed = raw.trim();
    if let Some(rest) = trimmed.strip_prefix('"') {
        if let Some(end) = rest.find('"') {
            return rest[..end].trim().to_string();
        }
    }
    let lower = trimmed.to_ascii_lowercase();
    if let Some(pos) = lower.find(".exe") {
        trimmed[..pos + 4].trim().to_string()
    } else {
        trimmed.split_whitespace().next().unwrap_or("").to_string()
    }
}

fn read_ifeo_debugger_raw() -> Option<String> {
    unsafe {
        let sub = to_wide(IFEO_TASKMGR_KEY);
        let val = to_wide("Debugger");
        let mut hkey: HKEY = null_mut();
        if RegOpenKeyExW(HKEY_LOCAL_MACHINE, sub.as_ptr(), 0, KEY_READ, &mut hkey) != 0 {
            return None;
        }
        let mut buf = [0u16; 512];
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
            let s = from_wide_slice(&buf).trim().to_string();
            if s.is_empty() { None } else { Some(s) }
        } else {
            None
        };
        RegCloseKey(hkey);
        res
    }
}

/// Checks whether `taskmgr.exe` is currently intercepted by this app, native Microsoft, or another tool.
pub fn query_taskmgr_replace_status() -> TaskMgrReplaceStatus {
    let Some(raw) = read_ifeo_debugger_raw() else {
        return TaskMgrReplaceStatus::NativeMicrosoft;
    };
    let dbg_path = parse_ifeo_debugger_path(&raw);
    if let Ok(cur) = std::env::current_exe() {
        let cur_s = cur.to_string_lossy().to_string();
        if dbg_path.eq_ignore_ascii_case(&cur_s) {
            return TaskMgrReplaceStatus::ReplacedByUs;
        }
        // Also compare canonicalized paths if both exist
        if let (Ok(a), Ok(b)) = (std::fs::canonicalize(&dbg_path), std::fs::canonicalize(&cur)) {
            if a == b {
                return TaskMgrReplaceStatus::ReplacedByUs;
            }
        }
    }
    TaskMgrReplaceStatus::ReplacedByOther(dbg_path)
}

/// Returns true if the current process is running with Administrator elevation.
pub fn is_current_process_elevated() -> bool {
    unsafe {
        let mut htok = null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut htok) == 0 || htok.is_null() {
            return false;
        }
        let mut elev: TOKEN_ELEVATION = std::mem::zeroed();
        let mut ret_len = 0u32;
        let ok = GetTokenInformation(
            htok,
            TokenElevation,
            &mut elev as *mut TOKEN_ELEVATION as *mut _,
            std::mem::size_of::<TOKEN_ELEVATION>() as u32,
            &mut ret_len,
        ) != 0;
        close_handle_safe(htok);
        ok && elev.TokenIsElevated != 0
    }
}

fn write_ifeo_debugger_value(value: Option<&str>) -> Result<(), String> {
    unsafe {
        let sub = to_wide(IFEO_TASKMGR_KEY);
        let val = to_wide("Debugger");
        let mut hkey: HKEY = null_mut();
        let rc = RegCreateKeyExW(
            HKEY_LOCAL_MACHINE,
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
            return Err(format!("Acesso negado ao registro IFEO (código {}).", rc));
        }
        let rc2 = match value {
            Some(s) => {
                let data = to_wide(s);
                RegSetValueExW(
                    hkey,
                    val.as_ptr(),
                    0,
                    REG_SZ,
                    data.as_ptr() as *const u8,
                    (data.len() * 2) as u32,
                )
            }
            None => {
                let d = RegDeleteValueW(hkey, val.as_ptr());
                if d == 2 { 0 } else { d } // ERROR_FILE_NOT_FOUND is OK
            }
        };
        RegCloseKey(hkey);
        if rc2 == 0 {
            Ok(())
        } else {
            Err(format!("Falha ao atualizar registro IFEO (código {}).", rc2))
        }
    }
}

/// Directly writes IFEO Debugger pointing to the current executable (requires Admin).
pub fn install_taskmgr_replacement_direct() -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let val = format!("\"{}\"", exe.to_string_lossy());
    write_ifeo_debugger_value(Some(&val))
}

/// Directly deletes ONLY the IFEO `Debugger` value for `taskmgr.exe` (requires Admin).
pub fn restore_taskmgr_replacement_direct() -> Result<(), String> {
    write_ifeo_debugger_value(None)
}

/// Launches the current executable elevated (`runas`) with a single CLI flag (e.g. `--replace-taskmgr`).
pub fn relaunch_self_elevated(hwnd: HWND, flag: &str) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let verb = to_wide("runas");
    let file = to_wide(&exe.to_string_lossy());
    let params = to_wide(flag);
    unsafe {
        let rc = ShellExecuteW(
            hwnd,
            verb.as_ptr(),
            file.as_ptr(),
            params.as_ptr(),
            null(),
            0, // SW_HIDE so helper does not flash a window
        ) as isize;
        if rc > 32 {
            Ok(())
        } else if rc == 1223 {
            Err("Elevação UAC cancelada pelo usuário.".to_string())
        } else {
            Err(format!("Falha ao solicitar elevação (código {}).", rc))
        }
    }
}

/// Detects whether Windows invoked this binary via IFEO `Debugger` for `taskmgr.exe`
/// (e.g. `Ctrl+Shift+Esc`, Taskbar right-click -> Task Manager, or `Win+R taskmgr`).
pub fn is_ifeo_taskmgr_invocation(args: &[String]) -> bool {
    args.iter().skip(1).any(|a| {
        let clean = a.trim().trim_matches('"').to_ascii_lowercase();
        clean == "taskmgr.exe" || clean.ends_with("\\taskmgr.exe") || clean.ends_with("/taskmgr.exe")
    })
}

/// Temporarily unhooks IFEO `Debugger`, opens native Windows `taskmgr.exe`, and ALWAYS restores
/// the previous `Debugger` value via RAII guard (must run elevated when replaced).
pub fn open_native_taskmgr_once_direct() -> Result<(), String> {
    struct RestoreGuard(Option<String>);
    impl Drop for RestoreGuard {
        fn drop(&mut self) {
            if let Some(ref prev) = self.0 {
                let _ = write_ifeo_debugger_value(Some(prev));
            }
        }
    }

    let prev = read_ifeo_debugger_raw();
    let _guard = if prev.is_some() {
        write_ifeo_debugger_value(None)?;
        Some(RestoreGuard(prev))
    } else {
        None
    };

    let sys_root = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".to_string());
    let native_exe = format!("{}\\System32\\taskmgr.exe", sys_root.trim_end_matches('\\'));

    // When unhooked (already elevated), prefer synchronous CreateProcessW so the kernel finishes
    // IFEO evaluation BEFORE RestoreGuard restores Debugger (zero async race!).
    if _guard.is_some() {
        let wapp = to_wide(&native_exe);
        unsafe {
            let mut si: STARTUPINFOW = std::mem::zeroed();
            si.cb = std::mem::size_of::<STARTUPINFOW>() as u32;
            let mut pi: PROCESS_INFORMATION = std::mem::zeroed();
            let created = CreateProcessW(
                wapp.as_ptr(),
                null_mut(),
                null(),
                null(),
                0,
                0,
                null(),
                null(),
                &si,
                &mut pi,
            );
            if created != 0 {
                if !pi.hProcess.is_null() {
                    let _ = WaitForInputIdle(pi.hProcess, 400);
                    close_handle_safe(pi.hProcess);
                }
                if !pi.hThread.is_null() {
                    close_handle_safe(pi.hThread);
                }
                return Ok(());
            }
        }
    }

    let verb = to_wide("open");
    let file = to_wide(&native_exe);
    let rc = unsafe {
        ShellExecuteW(null_mut(), verb.as_ptr(), file.as_ptr(), null(), null(), SW_SHOWNORMAL)
            as isize
    };
    if _guard.is_some() {
        std::thread::sleep(std::time::Duration::from_millis(650));
    }
    if rc > 32 {
        Ok(())
    } else {
        Err(format!("Não foi possível abrir taskmgr.exe nativo (código {}).", rc))
    }
}

/// Generates the crisp 32x32 procedural Windows 11 Task Manager monitor+pulse BGRA pixel buffer.
pub fn render_app_icon_bgra() -> Vec<u32> {
    const W: usize = 32;
    const H: usize = 32;
    let mut px = vec![0u32; W * H];

    // Draw sleek Windows 11 Task Manager blue monitor tile with white/cyan pulse waveform
    for y in 4..28usize {
        for x in 2..30usize {
            // Rounded corners check
            let corner = (x < 5 && y < 7)
                || (x > 26 && y < 7)
                || (x < 5 && y > 24)
                || (x > 26 && y > 24);
            if corner {
                continue;
            }
            let t = (y - 4) as f32 / 24.0;
            let (r, g, b) = if y < 9 {
                (22u8, 88u8, 168u8) // top title strip
            } else {
                let r = (18.0 + t * 24.0) as u8;
                let g = (118.0 + t * 72.0) as u8;
                let b = (210.0 + t * 35.0) as u8;
                (r, g, b)
            };
            px[y * W + x] = 0xFF00_0000 | ((r as u32) << 16) | ((g as u32) << 8) | (b as u32);
        }
    }
    // Pulse polyline
    let pts: [(i32, i32); 9] = [
        (4, 21),
        (9, 21),
        (12, 13),
        (15, 23),
        (18, 11),
        (21, 20),
        (24, 17),
        (27, 21),
        (29, 21),
    ];
    for win in pts.windows(2) {
        let (x0, y0) = win[0];
        let (x1, y1) = win[1];
        let steps = (x1 - x0).abs().max((y1 - y0).abs()).max(1);
        for s in 0..=steps {
            let x = x0 + (x1 - x0) * s / steps;
            let y = y0 + (y1 - y0) * s / steps;
            for dy in -1..=1 {
                let yy = y + dy;
                if (4..28).contains(&yy) && (2..30).contains(&x) {
                    px[(yy as usize) * W + (x as usize)] = 0xFFFF_FFFF;
                }
            }
        }
    }
    px
}

/// Creates a crisp 32x32 procedural Windows 11 Task Manager monitor+pulse `HICON`.
pub fn create_app_icon() -> HICON {
    const W: i32 = 32;
    const H: i32 = 32;
    unsafe {
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: W,
                biHeight: -H,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                biSizeImage: 0,
                biXPelsPerMeter: 0,
                biYPelsPerMeter: 0,
                biClrUsed: 0,
                biClrImportant: 0,
            },
            bmiColors: [std::mem::zeroed()],
        };
        let mut bits: *mut std::ffi::c_void = null_mut();
        let hbm_color = CreateDIBSection(null_mut(), &bmi, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
        if hbm_color.is_null() || bits.is_null() {
            return null_mut();
        }
        let px = std::slice::from_raw_parts_mut(bits as *mut u32, (W * H) as usize);
        let icon_px = render_app_icon_bgra();
        px.copy_from_slice(&icon_px);

        let mask_bits = [0u8; 128];
        let hbm_mask = CreateBitmap(W, H, 1, 1, mask_bits.as_ptr() as *const _);
        let ii = ICONINFO {
            fIcon: 1,
            xHotspot: 0,
            yHotspot: 0,
            hbmMask: hbm_mask,
            hbmColor: hbm_color,
        };
        let icon = CreateIconIndirect(&ii);
        DeleteObject(hbm_color as _);
        if !hbm_mask.is_null() {
            DeleteObject(hbm_mask as _);
        }
        icon
    }
}

#[link(name = "advapi32")]
extern "system" {
    fn ConvertSidToStringSidW(sid: *mut std::ffi::c_void, string_sid: *mut *mut u16) -> i32;
}

#[link(name = "kernel32")]
extern "system" {
    fn LocalFree(hmem: *mut std::ffi::c_void) -> *mut std::ffi::c_void;
}

/// Converts a raw Win32 SID pointer to its `S-1-...` string form.
pub fn sid_ptr_to_string(sid: *mut std::ffi::c_void) -> String {
    if sid.is_null() {
        return String::new();
    }
    unsafe {
        let mut wstr: *mut u16 = null_mut();
        if ConvertSidToStringSidW(sid, &mut wstr) == 0 || wstr.is_null() {
            return String::new();
        }
        let mut len = 0usize;
        while len < 256 && *wstr.add(len) != 0 {
            len += 1;
        }
        let s = String::from_utf16_lossy(std::slice::from_raw_parts(wstr, len));
        LocalFree(wstr as *mut std::ffi::c_void);
        s
    }
}

/// Resolves the active Windows Desktop folder (honoring Explorer User Shell Folders).
pub fn desktop_dir() -> std::path::PathBuf {
    let subkey = to_wide("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\User Shell Folders");
    let vname = to_wide("Desktop");
    unsafe {
        let mut hkey: HKEY = null_mut();
        if RegOpenKeyExW(HKEY_CURRENT_USER, subkey.as_ptr(), 0, KEY_READ, &mut hkey) == 0 {
            let mut buf = [0u16; 520];
            let mut reg_type: u32 = 0;
            let mut byte_len = (buf.len() * 2) as u32;
            let rc = RegQueryValueExW(
                hkey,
                vname.as_ptr(),
                null_mut(),
                &mut reg_type,
                buf.as_mut_ptr() as *mut u8,
                &mut byte_len,
            );
            RegCloseKey(hkey);
            if rc == 0 && (reg_type == REG_SZ || reg_type == 2) && byte_len >= 2 {
                let chars = (byte_len as usize / 2).min(buf.len());
                let raw = from_wide_slice(&buf[..chars]).trim().to_string();
                if !raw.is_empty() {
                    let expanded = if raw
                        .get(..13)
                        .is_some_and(|p| p.eq_ignore_ascii_case("%USERPROFILE%"))
                    {
                        if let Ok(up) = std::env::var("USERPROFILE") {
                            format!("{}{}", up.trim_end_matches('\\'), &raw[13..])
                        } else {
                            raw
                        }
                    } else {
                        raw
                    };
                    let pb = std::path::PathBuf::from(&expanded);
                    if pb.is_dir() || pb.parent().is_some_and(|p| p.is_dir()) {
                        return pb;
                    }
                }
            }
        }
    }
    std::env::var_os("USERPROFILE")
        .map(|u| std::path::PathBuf::from(u).join("Desktop"))
        .unwrap_or_else(|| std::path::PathBuf::from("."))
}

/// Opens a text log file directly in Windows Notepad (`notepad.exe`).
pub fn open_in_notepad(hwnd: HWND, file_path: &str) {
    if file_path.is_empty() {
        return;
    }
    let verb = to_wide("open");
    let prog = to_wide("notepad.exe");
    let args = to_wide(&format!("\"{}\"", file_path));
    unsafe {
        ShellExecuteW(hwnd, verb.as_ptr(), prog.as_ptr(), args.as_ptr(), null(), SW_SHOWNORMAL);
    }
}

/// Manages the system tray icon (add / update tooltip / remove).
pub fn tray_icon_update(hwnd: HWND, icon: HICON, tip: &str, add: bool) {
    unsafe {
        let mut nid: NOTIFYICONDATAW = std::mem::zeroed();
        nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
        nid.hWnd = hwnd;
        nid.uID = 1;
        nid.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
        nid.uCallbackMessage = WM_TRAYICON;
        nid.hIcon = icon;
        let wide = to_wide(tip);
        let n = wide.len().min(nid.szTip.len() - 1);
        nid.szTip[..n].copy_from_slice(&wide[..n]);
        nid.szTip[n] = 0;
        Shell_NotifyIconW(if add { NIM_ADD } else { NIM_MODIFY }, &nid);
    }
}

pub fn tray_icon_remove(hwnd: HWND) {
    unsafe {
        let mut nid: NOTIFYICONDATAW = std::mem::zeroed();
        nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
        nid.hWnd = hwnd;
        nid.uID = 1;
        Shell_NotifyIconW(NIM_DELETE, &nid);
    }
}

/// Creates Start Menu & Desktop shortcuts pointing to the current executable.
pub fn create_user_shortcuts() -> Result<String, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let exe_str = exe.to_string_lossy().replace('\'', "''");
    let work_dir = exe
        .parent()
        .map(|p| p.to_string_lossy().replace('\'', "''"))
        .unwrap_or_default();
    let ps = format!(
        "$ws = New-Object -ComObject WScript.Shell; \
         $d = [Environment]::GetFolderPath('Desktop'); \
         $sm = [Environment]::GetFolderPath('Programs'); \
         foreach ($p in @(\"$d\\Gerenciador de Tarefas Rust.lnk\", \"$sm\\Gerenciador de Tarefas Rust.lnk\")) {{ \
           $s = $ws.CreateShortcut($p); \
           $s.TargetPath = '{exe_str}'; \
           $s.WorkingDirectory = '{work_dir}'; \
           $s.Description = 'Gerenciador de Tarefas ultra-leve em Rust'; \
           $s.Save(); \
         }}"
    );
    let out = std::process::Command::new("powershell")
        .args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", &ps])
        .output()
        .map_err(|e| e.to_string())?;
    if out.status.success() {
        Ok("Atalhos criados na Área de Trabalho e Menu Iniciar!".to_string())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).to_string())
    }
}

/// Safe wrapper to close a non-null Win32 HANDLE.
pub fn close_handle_safe(h: *mut std::ffi::c_void) {
    if !h.is_null() && h != (-1isize as *mut std::ffi::c_void) {
        unsafe {
            CloseHandle(h);
        }
    }
}

pub fn lparam_point(lp: LPARAM) -> (i32, i32) {
    let x = (lp as usize & 0xFFFF) as i16 as i32;
    let y = ((lp as usize >> 16) & 0xFFFF) as i16 as i32;
    (x, y)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_split_command_line() {
        assert_eq!(
            split_command_line("notepad.exe test.txt"),
            ("notepad.exe".into(), "test.txt".into())
        );
        assert_eq!(
            split_command_line("\"C:\\Program Files\\App\\app.exe\" --flag 1"),
            ("C:\\Program Files\\App\\app.exe".into(), "--flag 1".into())
        );
        assert_eq!(
            split_command_line("ms-settings:display"),
            ("ms-settings:display".into(), "".into())
        );
        assert_eq!(split_command_line("   "), ("".into(), "".into()));
    }

    #[test]
    fn test_compute_dock_rect_high_dpi() {
        // Surface Book 3: 3000x2000 @ 225% DPI (216 DPI), taskbar height 108px
        let mon = RECT {
            left: 0,
            top: 0,
            right: 3000,
            bottom: 2000,
        };
        let work = RECT {
            left: 0,
            top: 0,
            right: 3000,
            bottom: 1892,
        };
        let tb = RECT {
            left: 0,
            top: 1892,
            right: 3000,
            bottom: 2000,
        };
        let r = compute_dock_rect(WidgetDock::TaskbarLeft, 1000, 90, None, None, mon, work, Some(tb), 216);
        assert!(r.x >= 0 && r.x < 100);
        assert!(r.y >= tb.top && r.y + r.h <= tb.bottom);
        assert!(r.w <= (3000 * 42) / 100);

        let r_right = compute_dock_rect(WidgetDock::TaskbarRight, 900, 90, None, None, mon, work, Some(tb), 216);
        assert!(r_right.x + r_right.w < tb.right);
        assert!(r_right.y >= tb.top && r_right.y + r_right.h <= tb.bottom);

        // Auto-hidden taskbar (2px strip at bottom): widget must remain fully on-screen!
        let tb_hidden = RECT {
            left: 0,
            top: 1998,
            right: 3000,
            bottom: 2000,
        };
        let r_auto = compute_dock_rect(WidgetDock::TaskbarLeft, 1000, 90, None, None, mon, mon, Some(tb_hidden), 216);
        assert!(r_auto.y >= mon.top && r_auto.y + r_auto.h <= mon.bottom);
    }

    #[test]
    fn test_ifeo_parser_and_url_encode() {
        assert_eq!(
            parse_ifeo_debugger_path("\"C:\\RustTaskMgr\\GerenciadorDeTarefas.exe\""),
            "C:\\RustTaskMgr\\GerenciadorDeTarefas.exe"
        );
        assert_eq!(
            parse_ifeo_debugger_path("C:\\Tools\\My App\\mgr.exe --arg"),
            "C:\\Tools\\My App\\mgr.exe"
        );
        assert_eq!(url_encode_query("svchost.exe"), "svchost.exe");
        assert_eq!(url_encode_query("My App & Tool"), "My+App+%26+Tool");
        assert!(is_ifeo_taskmgr_invocation(&[
            "GerenciadorDeTarefas.exe".into(),
            "C:\\Windows\\system32\\taskmgr.exe".into(),
            "/4".into(),
        ]));
        assert!(!is_ifeo_taskmgr_invocation(&[
            "GerenciadorDeTarefas.exe".into(),
            "--widget".into(),
        ]));
    }
}
