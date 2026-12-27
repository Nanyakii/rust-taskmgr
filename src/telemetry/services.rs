//! Real Windows Services enumeration via `OpenSCManagerW` + `EnumServicesStatusExW`
//! with Start / Stop / Restart controls.

use crate::win_util::{shell_execute_command, to_wide};
use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::{ERROR_MORE_DATA, HWND};
use windows_sys::Win32::System::Services::{
    CloseServiceHandle, EnumServicesStatusExW, OpenSCManagerW, ENUM_SERVICE_STATUS_PROCESSW,
    SC_ENUM_PROCESS_INFO, SC_MANAGER_ENUMERATE_SERVICE, SERVICE_PAUSED, SERVICE_PAUSE_PENDING,
    SERVICE_RUNNING, SERVICE_START_PENDING, SERVICE_STATE_ALL, SERVICE_STOPPED,
    SERVICE_STOP_PENDING, SERVICE_WIN32,
};

#[derive(Clone, Debug)]
pub struct ServiceEntry {
    pub name: String,
    pub display_name: String,
    pub pid: u32,
    pub state: u32,
}

impl ServiceEntry {
    pub fn state_label_pt(&self) -> &'static str {
        match self.state {
            SERVICE_RUNNING => "Em execução",
            SERVICE_STOPPED => "Parado",
            SERVICE_PAUSED => "Pausado",
            SERVICE_START_PENDING => "Iniciando",
            SERVICE_STOP_PENDING => "Parando",
            SERVICE_PAUSE_PENDING => "Pausando",
            _ => "Desconhecido",
        }
    }

    pub fn is_running(&self) -> bool {
        self.state == SERVICE_RUNNING
    }
}

pub fn enumerate_services() -> Vec<ServiceEntry> {
    let mut out = Vec::new();
    unsafe {
        let scm = OpenSCManagerW(null(), null(), SC_MANAGER_ENUMERATE_SERVICE);
        if scm.is_null() {
            return out;
        }
        let mut needed = 0u32;
        let mut count = 0u32;
        let mut resume = 0u32;
        let _ = EnumServicesStatusExW(
            scm,
            SC_ENUM_PROCESS_INFO,
            SERVICE_WIN32,
            SERVICE_STATE_ALL,
            null_mut(),
            0,
            &mut needed,
            &mut count,
            &mut resume,
            null(),
        );
        if needed > 0 && needed < 8 * 1024 * 1024 {
            let mut buf = vec![0u8; needed as usize + 4096];
            let mut bsz = buf.len() as u32;
            resume = 0;
            let ok = EnumServicesStatusExW(
                scm,
                SC_ENUM_PROCESS_INFO,
                SERVICE_WIN32,
                SERVICE_STATE_ALL,
                buf.as_mut_ptr(),
                bsz,
                &mut needed,
                &mut count,
                &mut resume,
                null(),
            );
            let _ = (&mut bsz, ERROR_MORE_DATA);
            if ok != 0 && count > 0 {
                let slice = std::slice::from_raw_parts(
                    buf.as_ptr() as *const ENUM_SERVICE_STATUS_PROCESSW,
                    count as usize,
                );
                out.reserve(slice.len());
                for s in slice {
                    let name = wide_ptr_to_string(s.lpServiceName);
                    let display_name = wide_ptr_to_string(s.lpDisplayName);
                    out.push(ServiceEntry {
                        name,
                        display_name,
                        pid: s.ServiceStatusProcess.dwProcessId,
                        state: s.ServiceStatusProcess.dwCurrentState,
                    });
                }
            }
        }
        CloseServiceHandle(scm);
    }
    out.sort_by(|a, b| {
        b.is_running()
            .cmp(&a.is_running())
            .then_with(|| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase()))
    });
    out
}

unsafe fn wide_ptr_to_string(ptr: *const u16) -> String {
    if ptr.is_null() {
        return String::new();
    }
    let mut len = 0usize;
    while len < 512 && *ptr.add(len) != 0 {
        len += 1;
    }
    String::from_utf16_lossy(std::slice::from_raw_parts(ptr, len))
}

/// Controls a service via elevated `sc.exe` (works seamlessly even when Task Manager runs non-admin!).
pub fn control_service(hwnd: HWND, service_name: &str, action: &str) -> Result<(), String> {
    let clean = service_name.replace('"', "");
    if clean.is_empty() {
        return Err("Nome de serviço inválido.".into());
    }
    let _ = to_wide(&clean);
    match action {
        "start" => shell_execute_command(hwnd, &format!("sc.exe start \"{}\"", clean), true),
        "stop" => shell_execute_command(hwnd, &format!("sc.exe stop \"{}\"", clean), true),
        "restart" => shell_execute_command(
            hwnd,
            &format!("cmd.exe /c net stop \"{0}\" && net start \"{0}\"", clean),
            true,
        ),
        _ => Err("Ação de serviço desconhecida.".into()),
    }
}
