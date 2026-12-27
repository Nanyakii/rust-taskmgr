//! Real Windows Startup Apps discovery & Enable/Disable via `StartupApproved\Run`.

use crate::win_util::{from_wide_slice, to_wide};
use std::collections::HashMap;
use std::ptr::null_mut;
use windows_sys::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, RegEnumValueW, RegOpenKeyExW, RegSetValueExW, HKEY,
    HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, KEY_SET_VALUE, REG_BINARY, REG_EXPAND_SZ,
    REG_SZ,
};

#[derive(Clone, Debug)]
pub struct StartupEntry {
    pub name: String,
    pub command: String,
    pub scope: &'static str, // "Usuário (HKCU)" | "Sistema (HKLM)" | "Pasta Inicializar"
    pub is_hkcu: bool,
    pub enabled: bool,
    pub reg_value_name: String,
}

const RUN_SUBKEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
const APPROVED_RUN: &str =
    "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\StartupApproved\\Run";

pub fn enumerate_startup_apps() -> Vec<StartupEntry> {
    let mut out = Vec::new();
    let approved_cu = read_approved_map(HKEY_CURRENT_USER, APPROVED_RUN);
    let approved_lm = read_approved_map(HKEY_LOCAL_MACHINE, APPROVED_RUN);

    read_run_key(HKEY_CURRENT_USER, RUN_SUBKEY, "Usuário (HKCU)", true, &approved_cu, &mut out);
    read_run_key(HKEY_LOCAL_MACHINE, RUN_SUBKEY, "Sistema (HKLM)", false, &approved_lm, &mut out);

    // User Startup folder
    if let Ok(appdata) = std::env::var("APPDATA") {
        let dir = std::path::PathBuf::from(appdata)
            .join("Microsoft\\Windows\\Start Menu\\Programs\\Startup");
        if let Ok(entries) = std::fs::read_dir(&dir) {
            for ent in entries.flatten() {
                let fname = ent.file_name().to_string_lossy().to_string();
                if fname.eq_ignore_ascii_case("desktop.ini") {
                    continue;
                }
                let display = fname
                    .strip_suffix(".lnk")
                    .or_else(|| fname.strip_suffix(".LNK"))
                    .unwrap_or(&fname)
                    .to_string();
                out.push(StartupEntry {
                    name: display,
                    command: ent.path().to_string_lossy().to_string(),
                    scope: "Pasta Inicializar",
                    is_hkcu: true,
                    enabled: true,
                    reg_value_name: fname,
                });
            }
        }
    }

    out.sort_by(|a, b| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase()));
    out
}

fn read_approved_map(root: HKEY, subkey: &str) -> HashMap<String, bool> {
    let mut map = HashMap::new();
    unsafe {
        let wsub = to_wide(subkey);
        let mut hkey: HKEY = null_mut();
        if RegOpenKeyExW(root, wsub.as_ptr(), 0, KEY_READ, &mut hkey) != 0 {
            return map;
        }
        let mut idx = 0u32;
        loop {
            let mut name_buf = [0u16; 260];
            let mut name_len = name_buf.len() as u32;
            let mut data_buf = [0u8; 32];
            let mut data_len = data_buf.len() as u32;
            let mut rtype = 0u32;
            let rc = RegEnumValueW(
                hkey,
                idx,
                name_buf.as_mut_ptr(),
                &mut name_len,
                null_mut(),
                &mut rtype,
                data_buf.as_mut_ptr(),
                &mut data_len,
            );
            if rc != 0 {
                break;
            }
            idx += 1;
            if rtype == REG_BINARY && data_len >= 1 {
                let name = String::from_utf16_lossy(&name_buf[..name_len as usize]);
                // Windows StartupApproved: even first byte (0x02, 0x06) = Enabled; odd (0x03, 0x07) = Disabled
                let enabled = (data_buf[0] & 1) == 0;
                map.insert(name.to_ascii_lowercase(), enabled);
            }
        }
        RegCloseKey(hkey);
    }
    map
}

fn read_run_key(
    root: HKEY,
    subkey: &str,
    scope: &'static str,
    is_hkcu: bool,
    approved: &HashMap<String, bool>,
    out: &mut Vec<StartupEntry>,
) {
    unsafe {
        let wsub = to_wide(subkey);
        let mut hkey: HKEY = null_mut();
        if RegOpenKeyExW(root, wsub.as_ptr(), 0, KEY_READ, &mut hkey) != 0 {
            return;
        }
        let mut idx = 0u32;
        loop {
            let mut name_buf = [0u16; 260];
            let mut name_len = name_buf.len() as u32;
            let mut data_buf = [0u16; 512];
            let mut data_len = (data_buf.len() * 2) as u32;
            let mut rtype = 0u32;
            let rc = RegEnumValueW(
                hkey,
                idx,
                name_buf.as_mut_ptr(),
                &mut name_len,
                null_mut(),
                &mut rtype,
                data_buf.as_mut_ptr() as *mut u8,
                &mut data_len,
            );
            if rc != 0 {
                break;
            }
            idx += 1;
            if rtype == REG_SZ || rtype == REG_EXPAND_SZ {
                let val_name = String::from_utf16_lossy(&name_buf[..name_len as usize]);
                let cmd = from_wide_slice(&data_buf);
                let enabled = approved
                    .get(&val_name.to_ascii_lowercase())
                    .copied()
                    .unwrap_or(true);
                out.push(StartupEntry {
                    name: val_name.clone(),
                    command: cmd,
                    scope,
                    is_hkcu,
                    enabled,
                    reg_value_name: val_name,
                });
            }
        }
        RegCloseKey(hkey);
    }
}

/// Toggles an HKCU/HKLM Startup entry cleanly via `Explorer\StartupApproved\Run` (just like Win11 Task Manager!).
pub fn set_startup_enabled(entry: &StartupEntry, enable: bool) -> Result<(), String> {
    if entry.scope == "Pasta Inicializar" {
        return Err("Atalhos da pasta Inicializar devem ser gerenciados diretamente na pasta.".into());
    }
    let root = if entry.is_hkcu {
        HKEY_CURRENT_USER
    } else {
        HKEY_LOCAL_MACHINE
    };
    let wsub = to_wide(APPROVED_RUN);
    let wval = to_wide(&entry.reg_value_name);
    let mut data = [0u8; 12];
    data[0] = if enable { 0x02 } else { 0x03 };
    unsafe {
        let mut hkey: HKEY = null_mut();
        let rc = RegCreateKeyExW(
            root,
            wsub.as_ptr(),
            0,
            null_mut(),
            0,
            KEY_SET_VALUE,
            null_mut(),
            &mut hkey,
            null_mut(),
        );
        if rc != 0 || hkey.is_null() {
            return Err("Acesso negado ao alterar item de inicialização do sistema (execute como Admin para itens HKLM).".into());
        }
        let rc2 = RegSetValueExW(
            hkey,
            wval.as_ptr(),
            0,
            REG_BINARY,
            data.as_ptr(),
            data.len() as u32,
        );
        RegCloseKey(hkey);
        if rc2 == 0 {
            Ok(())
        } else {
            Err(format!("Erro ao atualizar registro (código {}).", rc2))
        }
    }
}
