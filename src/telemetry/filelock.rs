//! Zero-baseline-RAM File Lock Finder ("Quem está travando este arquivo?")
//! Dynamically loads `rstrtmgr.dll` ONLY while running a query, then calls `FreeLibrary`.

use crate::win_util::{from_wide_slice, to_wide};
use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::{ERROR_MORE_DATA, FILETIME, FreeLibrary};
use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};

const CCH_RM_MAX_APP_NAME: usize = 255;
const CCH_RM_MAX_SVC_NAME: usize = 63;
const CCH_RM_SESSION_KEY: usize = 32; // GUID string length

#[repr(C)]
#[derive(Copy, Clone)]
struct RmUniqueProcess {
    dw_process_id: u32,
    process_start_time: FILETIME,
}

#[repr(C)]
#[derive(Copy, Clone)]
struct RmProcessInfo {
    process: RmUniqueProcess,
    str_app_name: [u16; CCH_RM_MAX_APP_NAME + 1],
    str_service_short_name: [u16; CCH_RM_MAX_SVC_NAME + 1],
    application_type: i32,
    app_status: u32,
    ts_session_id: u32,
    b_restartable: i32,
}

impl Default for RmProcessInfo {
    fn default() -> Self {
        unsafe { std::mem::zeroed() }
    }
}

type RmStartSessionFn = unsafe extern "system" fn(*mut u32, u32, *mut u16) -> u32;
type RmRegisterResourcesFn = unsafe extern "system" fn(
    u32,
    u32,
    *const *const u16,
    u32,
    *const RmUniqueProcess,
    u32,
    *const *const u16,
) -> u32;
type RmGetListFn =
    unsafe extern "system" fn(u32, *mut u32, *mut u32, *mut RmProcessInfo, *mut u32) -> u32;
type RmEndSessionFn = unsafe extern "system" fn(u32) -> u32;

#[derive(Clone, Debug)]
pub struct FileLocker {
    pub pid: u32,
    pub app_name: String,
    pub service_name: String,
    pub kind_pt: &'static str,
}

/// Finds every process holding an open lock/handle on `file_path` using Windows Restart Manager.
pub fn find_file_lockers(file_path: &str) -> Result<Vec<FileLocker>, String> {
    let trimmed = file_path.trim().trim_matches('"');
    if trimmed.is_empty() {
        return Err("Escolha um arquivo válido.".into());
    }
    if !std::path::Path::new(trimmed).exists() {
        return Err("Arquivo não encontrado no disco.".into());
    }

    unsafe {
        let dll = to_wide("rstrtmgr.dll");
        let hmod = LoadLibraryW(dll.as_ptr());
        if hmod.is_null() {
            return Err("Não foi possível carregar rstrtmgr.dll.".into());
        }

        struct DllGuard(windows_sys::Win32::Foundation::HMODULE);
        impl Drop for DllGuard {
            fn drop(&mut self) {
                unsafe {
                    FreeLibrary(self.0);
                }
            }
        }
        let _dll_guard = DllGuard(hmod);

        let rm_start: RmStartSessionFn = GetProcAddress(hmod, b"RmStartSession\0".as_ptr())
            .map(|p| std::mem::transmute(p))
            .ok_or_else(|| "RmStartSession indisponível.".to_string())?;
        let rm_reg: RmRegisterResourcesFn = GetProcAddress(hmod, b"RmRegisterResources\0".as_ptr())
            .map(|p| std::mem::transmute(p))
            .ok_or_else(|| "RmRegisterResources indisponível.".to_string())?;
        let rm_get: RmGetListFn = GetProcAddress(hmod, b"RmGetList\0".as_ptr())
            .map(|p| std::mem::transmute(p))
            .ok_or_else(|| "RmGetList indisponível.".to_string())?;
        let rm_end: RmEndSessionFn = GetProcAddress(hmod, b"RmEndSession\0".as_ptr())
            .map(|p| std::mem::transmute(p))
            .ok_or_else(|| "RmEndSession indisponível.".to_string())?;

        let mut session = 0u32;
        let mut key = [0u16; CCH_RM_SESSION_KEY + 4];
        let rc = rm_start(&mut session, 0, key.as_mut_ptr());
        if rc != 0 {
            return Err(format!("Falha ao iniciar sessão do Restart Manager (código {}).", rc));
        }

        struct SessionGuard(u32, RmEndSessionFn);
        impl Drop for SessionGuard {
            fn drop(&mut self) {
                unsafe {
                    (self.1)(self.0);
                }
            }
        }
        let _sess_guard = SessionGuard(session, rm_end);

        let wfile = to_wide(trimmed);
        let files_arr = [wfile.as_ptr()];
        let rc_reg = rm_reg(session, 1, files_arr.as_ptr(), 0, null(), 0, null());
        if rc_reg != 0 {
            return Err(format!("Falha ao registrar arquivo no Restart Manager (código {}).", rc_reg));
        }

        let mut infos: Vec<RmProcessInfo> = Vec::new();
        for _ in 0..5 {
            let mut needed = 0u32;
            let mut count = infos.len() as u32;
            let mut reasons = 0u32;
            let ptr = if infos.is_empty() {
                null_mut()
            } else {
                infos.as_mut_ptr()
            };
            let rc_list = rm_get(session, &mut needed, &mut count, ptr, &mut reasons);
            if rc_list == 0 {
                infos.truncate(count as usize);
                let mut out: Vec<FileLocker> = infos
                    .into_iter()
                    .map(|info| {
                        let kind_pt = match info.application_type {
                            1 | 2 => "Janela",
                            3 => "Serviço",
                            4 => "Explorer",
                            5 => "Console",
                            1000 => "Crítico",
                            _ => "Processo",
                        };
                        FileLocker {
                            pid: info.process.dw_process_id,
                            app_name: from_wide_slice(&info.str_app_name),
                            service_name: from_wide_slice(&info.str_service_short_name),
                            kind_pt,
                        }
                    })
                    .collect();
                out.sort_by_key(|l| l.pid);
                out.dedup_by_key(|l| l.pid);
                return Ok(out);
            }
            if rc_list != ERROR_MORE_DATA {
                return Err(format!("Restart Manager retornou código {}.", rc_list));
            }
            infos.resize(needed as usize + 4, RmProcessInfo::default());
        }
        Err("Lista de processos excedeu tentativas do Restart Manager.".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_rm_struct_sizes_and_live_lock() {
        assert_eq!(std::mem::size_of::<RmUniqueProcess>(), 12);
        assert_eq!(std::mem::size_of::<RmProcessInfo>(), 668);

        // Hold an open file handle in this test process and verify Restart Manager finds our own PID!
        let tmp = std::env::temp_dir().join(format!("rust_taskmgr_locktest_{}.tmp", std::process::id()));
        {
            let _f = std::fs::OpenOptions::new()
                .create(true)
                .write(true)
                .truncate(true)
                .open(&tmp)
                .unwrap();
            let lockers = find_file_lockers(&tmp.to_string_lossy()).unwrap();
            assert!(
                lockers.iter().any(|l| l.pid == std::process::id()),
                "expected current PID {} in lockers {:?}",
                std::process::id(),
                lockers
            );
        }
        let _ = std::fs::remove_file(&tmp);
    }
}
