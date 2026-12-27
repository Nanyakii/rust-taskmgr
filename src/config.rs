//! Persistent user configuration stored in %APPDATA%\RustTaskMgr\config.json.

use crate::theme::{AccentPreset, ThemeMode};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;

#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum RefreshRate {
    High,   // 500 ms
    Normal, // 1000 ms
    Low,    // 2000 ms
    Paused, // Manual / frozen
}

impl RefreshRate {
    pub fn interval_ms(self) -> Option<u32> {
        match self {
            RefreshRate::High => Some(500),
            RefreshRate::Normal => Some(1000),
            RefreshRate::Low => Some(2000),
            RefreshRate::Paused => None,
        }
    }

    pub fn label_pt(self) -> &'static str {
        match self {
            RefreshRate::High => "Alta (0,5s)",
            RefreshRate::Normal => "Normal (1s)",
            RefreshRate::Low => "Baixa (2s)",
            RefreshRate::Paused => "Pausada",
        }
    }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum WidgetDock {
    Free,
    TaskbarLeft,
    TaskbarCenter,
    TaskbarRight,
    AboveTaskbarRight,
    TopRight,
}

impl WidgetDock {
    pub fn label_pt(self) -> &'static str {
        match self {
            WidgetDock::Free => "Flutuante livre (arrastável)",
            WidgetDock::TaskbarLeft => "Barra de tarefas (Esquerda)",
            WidgetDock::TaskbarCenter => "Barra de tarefas (Centro)",
            WidgetDock::TaskbarRight => "Barra de tarefas (Direita)",
            WidgetDock::AboveTaskbarRight => "Acima da barra (Canto direito)",
            WidgetDock::TopRight => "Topo da tela (Canto direito)",
        }
    }

    pub const ALL: [WidgetDock; 6] = [
        WidgetDock::TaskbarLeft,
        WidgetDock::TaskbarRight,
        WidgetDock::TaskbarCenter,
        WidgetDock::AboveTaskbarRight,
        WidgetDock::TopRight,
        WidgetDock::Free,
    ];
}

/// Automatic per-executable process rule (priority / EcoQoS / GPU preference).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProcessRule {
    pub exe_name: String,
    pub enabled: bool,
    pub priority: Option<u32>,
    pub efficiency_mode: Option<bool>,
    /// 1 = GPU 0 (PowerSaving), 2 = GPU 1 (HighPerformance)
    pub gpu_pref: Option<u8>,
}

impl Default for ProcessRule {
    fn default() -> Self {
        Self {
            exe_name: String::new(),
            enabled: true,
            priority: None,
            efficiency_mode: None,
            gpu_pref: None,
        }
    }
}

impl ProcessRule {
    pub fn summary_pt(&self) -> String {
        let mut parts: Vec<&'static str> = Vec::new();
        if let Some(eff) = self.efficiency_mode {
            parts.push(if eff { "EcoQoS" } else { "Sem EcoQoS" });
        }
        if let Some(p) = self.priority {
            parts.push(match p {
                0x0000_0100 => "Prioridade: Tempo real",
                0x0000_0080 => "Prioridade: Alta",
                0x0000_8000 => "Prioridade: Acima normal",
                0x0000_0020 => "Prioridade: Normal",
                0x0000_4000 => "Prioridade: Abaixo normal",
                0x0000_0040 => "Prioridade: Baixa",
                _ => "Prioridade",
            });
        }
        if let Some(g) = self.gpu_pref {
            match g {
                2 => parts.push("GPU 1 (Alto desempenho)"),
                1 => parts.push("GPU 0 (Economia)"),
                _ => {}
            }
        }
        if parts.is_empty() {
            "Sem ações".to_string()
        } else {
            parts.join("  •  ")
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    pub theme: ThemeMode,
    pub accent: AccentPreset,
    pub refresh_rate: RefreshRate,
    pub always_on_top: bool,
    pub group_processes: bool,
    pub minimize_to_tray: bool,
    pub confirm_end_task: bool,
    pub esc_minimizes: bool,
    pub tray_poll_ms: u32,
    pub nav_expanded: bool,
    pub cpu_logical_view: bool,
    pub widget_mode: bool,
    pub widget_dock: WidgetDock,
    pub widget_opacity: u8, // 180..=255
    pub widget_show_sparklines: bool,
    pub widget_hide_on_fullscreen: bool,
    pub window_x: Option<i32>,
    pub window_y: Option<i32>,
    pub window_w: i32,
    pub window_h: i32,
    pub widget_x: Option<i32>,
    pub widget_y: Option<i32>,
    pub widget_w: i32,
    pub widget_h: i32,
    pub run_history: Vec<String>,
    pub pinned_processes: Vec<String>,
    pub process_notes: HashMap<String, String>,
    pub rules: Vec<ProcessRule>,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            theme: ThemeMode::Dark,
            accent: AccentPreset::Win11Green,
            refresh_rate: RefreshRate::Normal,
            always_on_top: false,
            group_processes: true,
            minimize_to_tray: false,
            confirm_end_task: false,
            esc_minimizes: true,
            tray_poll_ms: 5000,
            nav_expanded: false,
            cpu_logical_view: false,
            widget_mode: false,
            widget_dock: WidgetDock::TaskbarLeft,
            widget_opacity: 245,
            widget_show_sparklines: true,
            widget_hide_on_fullscreen: true,
            window_x: None,
            window_y: None,
            window_w: 1120,
            window_h: 700,
            widget_x: None,
            widget_y: None,
            widget_w: 480,
            widget_h: 40,
            run_history: vec![
                "cmd".to_string(),
                "powershell".to_string(),
                "explorer".to_string(),
                "notepad".to_string(),
                "msconfig".to_string(),
            ],
            pinned_processes: Vec::new(),
            process_notes: HashMap::new(),
            rules: Vec::new(),
        }
    }
}

impl AppConfig {
    pub fn path() -> PathBuf {
        let base = std::env::var_os("APPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."));
        base.join("RustTaskMgr").join("config.json")
    }

    pub fn logs_dir() -> PathBuf {
        crate::win_util::desktop_dir()
    }

    pub fn load() -> Self {
        let p = Self::path();
        if let Ok(text) = std::fs::read_to_string(&p) {
            if let Ok(mut cfg) = serde_json::from_str::<AppConfig>(&text) {
                cfg.sanitize();
                return cfg;
            }
        }
        Self::default()
    }

    pub fn sanitize(&mut self) {
        self.window_w = self.window_w.clamp(420, 3840);
        self.window_h = self.window_h.clamp(320, 2160);
        self.widget_w = self.widget_w.clamp(150, 1400);
        self.widget_h = self.widget_h.clamp(32, 700);
        self.widget_opacity = self.widget_opacity.clamp(160, 255);
        if self.tray_poll_ms != 0 {
            self.tray_poll_ms = self.tray_poll_ms.clamp(1000, 30_000);
        }
        if self.run_history.len() > 20 {
            self.run_history.truncate(20);
        }
        // Normalize pins & rules
        for p in &mut self.pinned_processes {
            *p = p.trim().to_ascii_lowercase();
        }
        self.pinned_processes.retain(|p| !p.is_empty());
        self.pinned_processes.sort();
        self.pinned_processes.dedup();
        if self.pinned_processes.len() > 64 {
            self.pinned_processes.truncate(64);
        }
        self.rules.retain(|r| !r.exe_name.trim().is_empty());
        for r in &mut self.rules {
            r.exe_name = r.exe_name.trim().to_ascii_lowercase();
        }
        if self.rules.len() > 64 {
            self.rules.truncate(64);
        }
    }

    pub fn push_run_history(&mut self, cmd: &str) {
        let trimmed = cmd.trim();
        if trimmed.is_empty() {
            return;
        }
        self.run_history.retain(|s| !s.eq_ignore_ascii_case(trimmed));
        self.run_history.insert(0, trimmed.to_string());
        if self.run_history.len() > 15 {
            self.run_history.truncate(15);
        }
    }

    pub fn is_pinned(&self, exe_name: &str) -> bool {
        let k = exe_name.trim().to_ascii_lowercase();
        !k.is_empty() && self.pinned_processes.iter().any(|p| p == &k)
    }

    pub fn toggle_pin(&mut self, exe_name: &str) -> bool {
        let k = exe_name.trim().to_ascii_lowercase();
        if k.is_empty() {
            return false;
        }
        if let Some(pos) = self.pinned_processes.iter().position(|p| p == &k) {
            self.pinned_processes.remove(pos);
            false
        } else {
            if self.pinned_processes.len() < 64 {
                self.pinned_processes.push(k);
            }
            true
        }
    }

    pub fn get_note(&self, exe_name: &str) -> Option<&str> {
        let k = exe_name.trim().to_ascii_lowercase();
        self.process_notes.get(&k).map(|s| s.as_str()).filter(|s| !s.is_empty())
    }

    pub fn set_note(&mut self, exe_name: &str, note: &str) {
        let k = exe_name.trim().to_ascii_lowercase();
        if k.is_empty() {
            return;
        }
        let trimmed = note.trim();
        if trimmed.is_empty() {
            self.process_notes.remove(&k);
        } else {
            let truncated: String = trimmed.chars().take(160).collect();
            self.process_notes.insert(k, truncated);
        }
    }

    pub fn find_rule(&self, exe_name: &str) -> Option<&ProcessRule> {
        let k = exe_name.trim().to_ascii_lowercase();
        self.rules.iter().find(|r| r.exe_name == k)
    }

    pub fn upsert_rule(&mut self, mut rule: ProcessRule) {
        rule.exe_name = rule.exe_name.trim().to_ascii_lowercase();
        if rule.exe_name.is_empty() {
            return;
        }
        if let Some(existing) = self.rules.iter_mut().find(|r| r.exe_name == rule.exe_name) {
            existing.enabled = rule.enabled;
            if rule.priority.is_some() {
                existing.priority = rule.priority;
            }
            if rule.efficiency_mode.is_some() {
                existing.efficiency_mode = rule.efficiency_mode;
            }
            if rule.gpu_pref.is_some() {
                existing.gpu_pref = rule.gpu_pref;
            }
        } else if self.rules.len() < 64 {
            self.rules.push(rule);
        }
    }

    pub fn remove_rule_by_exe(&mut self, exe_name: &str) -> bool {
        let k = exe_name.trim().to_ascii_lowercase();
        let before = self.rules.len();
        self.rules.retain(|r| r.exe_name != k);
        self.rules.len() != before
    }

    pub fn save(&self) {
        let p = Self::path();
        if let Some(parent) = p.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(json) = serde_json::to_string_pretty(self) {
            let _ = std::fs::write(&p, json);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_config_sanitize_and_history() {
        let mut cfg = AppConfig::default();
        cfg.window_w = 10;
        cfg.widget_opacity = 5;
        cfg.tray_poll_ms = 50;
        cfg.sanitize();
        assert_eq!(cfg.window_w, 420);
        assert_eq!(cfg.widget_opacity, 160);
        assert_eq!(cfg.tray_poll_ms, 1000);

        cfg.push_run_history("calc");
        assert_eq!(cfg.run_history[0], "calc");
        cfg.push_run_history("CALC");
        assert_eq!(cfg.run_history[0], "CALC");
        assert_eq!(
            cfg.run_history
                .iter()
                .filter(|x| x.eq_ignore_ascii_case("calc"))
                .count(),
            1
        );
    }

    #[test]
    fn test_pins_notes_and_rules() {
        let mut cfg = AppConfig::default();
        assert!(!cfg.is_pinned("Discord.exe"));
        assert!(cfg.toggle_pin("Discord.exe"));
        assert!(cfg.is_pinned("discord.exe"));
        assert!(!cfg.toggle_pin("DISCORD.EXE"));
        assert!(!cfg.is_pinned("discord.exe"));

        cfg.set_note("Antigravity.exe", "  Editor principal  ");
        assert_eq!(cfg.get_note("antigravity.exe"), Some("Editor principal"));
        cfg.set_note("antigravity.exe", "   ");
        assert_eq!(cfg.get_note("antigravity.exe"), None);

        cfg.upsert_rule(ProcessRule {
            exe_name: "Chrome.exe".into(),
            enabled: true,
            priority: None,
            efficiency_mode: Some(true),
            gpu_pref: None,
        });
        cfg.upsert_rule(ProcessRule {
            exe_name: "chrome.exe".into(),
            enabled: true,
            priority: Some(0x0000_0080),
            efficiency_mode: None,
            gpu_pref: Some(2),
        });
        let r = cfg.find_rule("CHROME.EXE").unwrap();
        assert_eq!(r.efficiency_mode, Some(true));
        assert_eq!(r.priority, Some(0x0000_0080));
        assert_eq!(r.gpu_pref, Some(2));
        assert!(cfg.remove_rule_by_exe("chrome.exe"));
        assert!(cfg.find_rule("chrome.exe").is_none());

        // Verify backward compatibility with v1 config JSON
        let old_json = r#"{"theme":"Dark","window_w":1120,"window_h":700}"#;
        let parsed: AppConfig = serde_json::from_str(old_json).unwrap();
        assert_eq!(parsed.tray_poll_ms, 5000);
        assert!(parsed.esc_minimizes);
        assert!(!parsed.confirm_end_task);
    }
}
