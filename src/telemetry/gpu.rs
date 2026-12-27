//! GPU telemetry: DXGI adapter discovery (Intel GPU 0 + NVIDIA GPU 1), PDH GPU Engine & Adapter Memory
//! (per-process GPU %, Mecanismo de GPU, 3D/Copy/VideoDecode/VideoEncode graphs, VRAM), and zero-RAM
//! Windows WDDM `D3DKMTQueryAdapterInfo(KMTQAITYPE_ADAPTERPERFDATA)` temperature & VRAM clock readout.

use crate::telemetry::sys_info::History60;
use crate::win_util::{from_wide_slice, to_wide};
use std::collections::HashMap;
use std::ffi::c_void;
use std::ptr::null_mut;
use windows_sys::Win32::Foundation::{FreeLibrary, HMODULE};
use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows_sys::Win32::System::Registry::{
    RegCloseKey, RegEnumKeyExW, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_LOCAL_MACHINE,
    KEY_READ, REG_SZ,
};

#[derive(Clone, Debug, Default)]
pub struct GpuAdapterMetrics {
    pub index: usize,
    pub name: String,
    pub vendor_id: u32,
    pub luid_low: u32,
    pub luid_high: i32,
    pub luid_key: String, // normalized lowercase "luid_0x00000000_0x00011817"
    pub driver_version: String,
    pub dedicated_total: u64,
    pub shared_total: u64,
    pub dedicated_used: u64,
    pub shared_used: u64,
    pub util_total: f32,
    pub util_3d: f32,
    pub util_copy: f32,
    pub util_video_decode: f32,
    pub util_video_encode: f32,
    pub temp_c: Option<u32>,
    pub mem_clock_mhz: Option<u32>,
    pub fan_rpm: Option<u32>,
    pub power_pct: Option<f32>,
    pub hist_total: History60,
    pub hist_3d: History60,
    pub hist_copy: History60,
    pub hist_decode: History60,
    pub hist_encode: History60,
    pub hist_vram_pct: History60,
}

#[derive(Clone, Debug, Default)]
pub struct PidGpuUsage {
    pub total_pct: f32,
    pub engine_label: String, // e.g. "GPU 0 - 3D", "GPU 1 - Copy"
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParsedGpuEngineInstance {
    pub pid: u32,
    pub luid_key: String,
    pub engine_ordinal: u32,
    pub engine_type: String,
}

/// Parses a Windows PDH `GPU Engine` instance name such as:
/// `pid_10980_luid_0x00000000_0x00011817_phys_0_eng_0_engtype_3D`
/// or `pid_10980_luid_0x00000000_0x00011817_phys_0_eng_10_engtype_GDI Render`.
pub fn parse_gpu_engine_instance(inst: &str) -> Option<ParsedGpuEngineInstance> {
    let rest = inst.strip_prefix("pid_")?;
    let luid_pos = rest.find("_luid_")?;
    let pid: u32 = rest[..luid_pos].parse().ok()?;
    let after_luid = &rest[luid_pos + 1..]; // starts with "luid_0x..."
    let phys_pos = after_luid.find("_phys_")?;
    let luid_key = after_luid[..phys_pos].to_ascii_lowercase();
    let eng_marker = "_eng_";
    let engtype_marker = "_engtype_";
    let eng_pos = after_luid.find(engtype_marker)?;
    let engine_ordinal = if let Some(ord_pos) = after_luid[..eng_pos].rfind(eng_marker) {
        after_luid[ord_pos + eng_marker.len()..eng_pos]
            .parse::<u32>()
            .unwrap_or(0)
    } else {
        0
    };
    let raw_type = after_luid[eng_pos + engtype_marker.len()..].trim();
    let engine_type = if raw_type.is_empty() {
        "Other".to_string()
    } else {
        raw_type.to_string()
    };
    Some(ParsedGpuEngineInstance {
        pid,
        luid_key,
        engine_ordinal,
        engine_type,
    })
}

/// Parses a Windows PDH `GPU Adapter Memory` instance name such as:
/// `luid_0x00000000_0x00011817_phys_0` -> `"luid_0x00000000_0x00011817"`.
pub fn parse_gpu_adapter_luid(inst: &str) -> Option<String> {
    let lower = inst.to_ascii_lowercase();
    if !lower.starts_with("luid_") {
        return None;
    }
    if let Some(pos) = lower.find("_phys_") {
        Some(lower[..pos].to_string())
    } else {
        Some(lower)
    }
}

/// Normalizes a PDH GPU engine type name to Windows 11 Task Manager display label.
pub fn normalize_engine_display(eng: &str) -> &str {
    match eng {
        "VideoDecode" => "Video Decode",
        "VideoEncode" => "Video Encode",
        "VideoProcessing" => "Video Processing",
        "HighPriority3D" => "3D",
        "LegacyOverlay" => "Overlay",
        other => other,
    }
}

// ============================================================================
// Lightweight zero-bloat DXGI COM enumeration (never creates a D3D11 device!)
// ============================================================================

#[repr(C)]
struct Guid {
    data1: u32,
    data2: u16,
    data3: u16,
    data4: [u8; 8],
}

#[repr(C)]
struct Luid {
    low_part: u32,
    high_part: i32,
}

#[repr(C)]
struct DxgiAdapterDesc1 {
    description: [u16; 128],
    vendor_id: u32,
    device_id: u32,
    sub_sys_id: u32,
    revision: u32,
    dedicated_video_memory: usize,
    dedicated_system_memory: usize,
    shared_system_memory: usize,
    adapter_luid: Luid,
    flags: u32,
}

const IID_IDXGIFACTORY1: Guid = Guid {
    data1: 0x770aae78,
    data2: 0xf26f,
    data3: 0x4dba,
    data4: [0xa8, 0x29, 0x25, 0x3c, 0x83, 0xd1, 0xb3, 0x87],
};

const DXGI_ADAPTER_FLAG_SOFTWARE: u32 = 2;

type CreateDXGIFactory1Fn = unsafe extern "system" fn(*const Guid, *mut *mut c_void) -> i32;

/// Enumerates physical GPUs via DXGI (`CreateDXGIFactory1` -> `EnumAdapters1` -> `GetDesc1`).
/// Skips software Basic Render Driver so GPU 0 / GPU 1 match Windows 11 Task Manager!
pub fn enumerate_dxgi_gpus() -> Vec<GpuAdapterMetrics> {
    let mut gpus = Vec::new();
    let driver_versions = query_gpu_driver_versions();
    unsafe {
        let dll = to_wide("dxgi.dll");
        let hmod = LoadLibraryW(dll.as_ptr());
        if hmod.is_null() {
            return gpus;
        }
        let proc = GetProcAddress(hmod, b"CreateDXGIFactory1\0".as_ptr());
        if proc.is_none() {
            FreeLibrary(hmod);
            return gpus;
        }
        let create_factory: CreateDXGIFactory1Fn = std::mem::transmute(proc.unwrap());
        let mut factory_ptr: *mut c_void = null_mut();
        if create_factory(&IID_IDXGIFACTORY1, &mut factory_ptr) < 0 || factory_ptr.is_null() {
            FreeLibrary(hmod);
            return gpus;
        }

        // IDXGIFactory1 vtable:
        // 0: QueryInterface, 1: AddRef, 2: Release,
        // 3..6: IDXGIObject (SetPrivateData, SetPrivateDataInterface, GetPrivateData, GetParent)
        // 7: EnumAdapters, 8: MakeWindowAssociation, 9: GetWindowAssociation, 10: CreateSwapChain, 11: CreateSoftwareAdapter
        // 12: EnumAdapters1
        let factory_vtbl = *(factory_ptr as *const *const *const c_void);
        let enum_adapters1: unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> i32 =
            std::mem::transmute(*factory_vtbl.add(12));
        let release_factory: unsafe extern "system" fn(*mut c_void) -> u32 =
            std::mem::transmute(*factory_vtbl.add(2));

        let mut i = 0u32;
        loop {
            let mut adapter_ptr: *mut c_void = null_mut();
            let hr = enum_adapters1(factory_ptr, i, &mut adapter_ptr);
            if hr < 0 || adapter_ptr.is_null() {
                break;
            }
            // IDXGIAdapter1 vtable:
            // 0..2 IUnknown, 3..6 IDXGIObject, 7 EnumOutputs, 8 GetDesc, 9 CheckInterfaceSupport, 10 GetDesc1
            let adapter_vtbl = *(adapter_ptr as *const *const *const c_void);
            let get_desc1: unsafe extern "system" fn(*mut c_void, *mut DxgiAdapterDesc1) -> i32 =
                std::mem::transmute(*adapter_vtbl.add(10));
            let release_adapter: unsafe extern "system" fn(*mut c_void) -> u32 =
                std::mem::transmute(*adapter_vtbl.add(2));

            let mut desc: DxgiAdapterDesc1 = std::mem::zeroed();
            if get_desc1(adapter_ptr, &mut desc) >= 0 {
                let is_sw = (desc.flags & DXGI_ADAPTER_FLAG_SOFTWARE) != 0;
                let name = from_wide_slice(&desc.description).trim().to_string();
                if !is_sw && !name.contains("Microsoft Basic Render") {
                    let luid_key = format!(
                        "luid_0x{:08x}_0x{:08x}",
                        desc.adapter_luid.high_part as u32, desc.adapter_luid.low_part
                    );
                    // Avoid duplicate LUIDs
                    if !gpus.iter().any(|g: &GpuAdapterMetrics| g.luid_key == luid_key) {
                        let drv = driver_versions
                            .iter()
                            .find(|(d, _)| {
                                d.eq_ignore_ascii_case(&name)
                                    || name.to_ascii_lowercase().contains(&d.to_ascii_lowercase())
                            })
                            .map(|(_, v)| v.clone())
                            .unwrap_or_else(|| "WDDM".to_string());
                        gpus.push(GpuAdapterMetrics {
                            index: gpus.len(),
                            name,
                            vendor_id: desc.vendor_id,
                            luid_low: desc.adapter_luid.low_part,
                            luid_high: desc.adapter_luid.high_part,
                            luid_key,
                            driver_version: drv,
                            dedicated_total: desc.dedicated_video_memory as u64,
                            shared_total: desc.shared_system_memory as u64,
                            ..Default::default()
                        });
                    }
                }
            }
            release_adapter(adapter_ptr);
            i += 1;
            if i > 16 {
                break;
            }
        }
        release_factory(factory_ptr);
        FreeLibrary(hmod);
    }
    gpus
}

fn query_gpu_driver_versions() -> Vec<(String, String)> {
    let mut out = Vec::new();
    unsafe {
        let base = to_wide("SYSTEM\\CurrentControlSet\\Control\\Class\\{4d36e968-e325-11ce-bfc1-08002be10318}");
        let mut hbase: HKEY = null_mut();
        if RegOpenKeyExW(HKEY_LOCAL_MACHINE, base.as_ptr(), 0, KEY_READ, &mut hbase) != 0 {
            return out;
        }
        for idx in 0..16u32 {
            let mut sub_name = [0u16; 64];
            let mut sub_len = sub_name.len() as u32;
            if RegEnumKeyExW(
                hbase,
                idx,
                sub_name.as_mut_ptr(),
                &mut sub_len,
                null_mut(),
                null_mut(),
                null_mut(),
                null_mut(),
            ) != 0
            {
                break;
            }
            let mut hsub: HKEY = null_mut();
            if RegOpenKeyExW(hbase, sub_name.as_ptr(), 0, KEY_READ, &mut hsub) == 0 {
                let desc = read_reg_sz(hsub, "DriverDesc");
                let ver = read_reg_sz(hsub, "DriverVersion");
                if let (Some(d), Some(v)) = (desc, ver) {
                    out.push((d, v));
                }
                RegCloseKey(hsub);
            }
        }
        RegCloseKey(hbase);
    }
    out
}

fn read_reg_sz(hkey: HKEY, name: &str) -> Option<String> {
    let wn = to_wide(name);
    let mut buf = [0u16; 256];
    let mut len = (buf.len() * 2) as u32;
    let mut rtype = 0u32;
    unsafe {
        if RegQueryValueExW(
            hkey,
            wn.as_ptr(),
            null_mut(),
            &mut rtype,
            buf.as_mut_ptr() as *mut u8,
            &mut len,
        ) == 0
            && rtype == REG_SZ
        {
            Some(from_wide_slice(&buf))
        } else {
            None
        }
    }
}

// ============================================================================
// Zero-RAM Windows WDDM D3DKMT GPU Temperature & VRAM Clock Poller (gdi32.dll)
// Uses the exact same kernel API as Windows 11 Task Manager (0 KB extra DLLs!).
// ============================================================================

#[repr(C)]
struct D3dkmtOpenAdapterFromLuid {
    adapter_luid: Luid,
    h_adapter: u32,
}

#[repr(C)]
struct D3dkmtCloseAdapter {
    h_adapter: u32,
}

#[repr(C)]
struct D3dkmtQueryAdapterInfo {
    h_adapter: u32,
    info_type: u32,
    p_private_driver_data: *mut c_void,
    private_driver_data_size: u32,
}

#[repr(C)]
#[derive(Default)]
struct D3dkmtAdapterPerfData {
    physical_adapter_index: u32,
    memory_frequency: u64,
    max_memory_frequency: u64,
    max_memory_frequency_oc: u64,
    memory_bandwidth: u64,
    pcie_bandwidth: u64,
    fan_rpm: u32,
    power: u32,       // tenths of a percent of TDP
    temperature: u32, // tenths of degrees Celsius (e.g. 658 = 65.8 C)
    power_state_override: u8,
}

const KMTQAITYPE_ADAPTERPERFDATA: u32 = 62;

type D3dkmtOpenFromLuidFn = unsafe extern "system" fn(*mut D3dkmtOpenAdapterFromLuid) -> i32;
type D3dkmtQueryInfoFn = unsafe extern "system" fn(*mut D3dkmtQueryAdapterInfo) -> i32;
type D3dkmtCloseAdapterFn = unsafe extern "system" fn(*mut D3dkmtCloseAdapter) -> i32;

pub struct D3dKmtPerfPoller {
    _hmod: HMODULE,
    open_from_luid: D3dkmtOpenFromLuidFn,
    query_info: D3dkmtQueryInfoFn,
    close_adapter: D3dkmtCloseAdapterFn,
}

impl D3dKmtPerfPoller {
    pub fn try_new() -> Option<Self> {
        unsafe {
            let dll = to_wide("gdi32.dll");
            let hmod = LoadLibraryW(dll.as_ptr());
            if hmod.is_null() {
                return None;
            }
            let open_p = GetProcAddress(hmod, b"D3DKMTOpenAdapterFromLuid\0".as_ptr());
            let query_p = GetProcAddress(hmod, b"D3DKMTQueryAdapterInfo\0".as_ptr());
            let close_p = GetProcAddress(hmod, b"D3DKMTCloseAdapter\0".as_ptr());
            match (open_p, query_p, close_p) {
                (Some(o), Some(q), Some(c)) => Some(Self {
                    _hmod: hmod,
                    open_from_luid: std::mem::transmute(o),
                    query_info: std::mem::transmute(q),
                    close_adapter: std::mem::transmute(c),
                }),
                _ => {
                    FreeLibrary(hmod);
                    None
                }
            }
        }
    }

    /// Queries GPU temperature (°C), VRAM frequency (MHz), fan RPM, and power (%) via WDDM kernel.
    pub fn poll_adapter(
        &self,
        luid_low: u32,
        luid_high: i32,
    ) -> (Option<u32>, Option<u32>, Option<u32>, Option<f32>) {
        unsafe {
            let mut open = D3dkmtOpenAdapterFromLuid {
                adapter_luid: Luid {
                    low_part: luid_low,
                    high_part: luid_high,
                },
                h_adapter: 0,
            };
            if (self.open_from_luid)(&mut open) != 0 || open.h_adapter == 0 {
                return (None, None, None, None);
            }
            let mut perf = D3dkmtAdapterPerfData::default();
            let mut q = D3dkmtQueryAdapterInfo {
                h_adapter: open.h_adapter,
                info_type: KMTQAITYPE_ADAPTERPERFDATA,
                p_private_driver_data: &mut perf as *mut _ as *mut c_void,
                private_driver_data_size: std::mem::size_of::<D3dkmtAdapterPerfData>() as u32,
            };
            let rc = (self.query_info)(&mut q);
            let mut cl = D3dkmtCloseAdapter {
                h_adapter: open.h_adapter,
            };
            let _ = (self.close_adapter)(&mut cl);

            if rc != 0 {
                return (None, None, None, None);
            }
            let temp_c = if perf.temperature >= 100 && perf.temperature <= 1300 {
                Some(((perf.temperature as f32) / 10.0).round() as u32)
            } else {
                None
            };
            let mem_mhz = if perf.memory_frequency >= 100_000_000
                && perf.memory_frequency <= 50_000_000_000
            {
                Some((perf.memory_frequency / 1_000_000) as u32)
            } else {
                None
            };
            let fan = if perf.fan_rpm > 0 && perf.fan_rpm < 20_000 {
                Some(perf.fan_rpm)
            } else {
                None
            };
            let power_pct = if perf.power > 0 && perf.power <= 1500 {
                Some(perf.power as f32 / 10.0)
            } else {
                None
            };
            (temp_c, mem_mhz, fan, power_pct)
        }
    }
}

impl Drop for D3dKmtPerfPoller {
    fn drop(&mut self) {
        if !self._hmod.is_null() {
            unsafe {
                FreeLibrary(self._hmod);
            }
            self._hmod = null_mut();
        }
    }
}

/// Aggregates parsed PDH GPU Engine samples into per-GPU metrics and per-PID GPU usage,
/// matching Windows 11 Task Manager semantics (sum across PIDs on the same physical engine,
/// MAX across parallel engines so a process's GPU % never overcounts parallel 3D + Copy!).
pub fn aggregate_gpu_engine_samples(
    samples: &[(String, f64)],
    gpus: &mut [GpuAdapterMetrics],
    pid_gpu: &mut HashMap<u32, PidGpuUsage>,
) {
    pid_gpu.clear();
    if gpus.is_empty() {
        return;
    }

    let mut luid_to_idx: HashMap<&str, usize> = HashMap::with_capacity(gpus.len());
    for (idx, g) in gpus.iter().enumerate() {
        luid_to_idx.insert(g.luid_key.as_str(), idx);
    }

    // Track utilization per physical engine (eng_ordinal, normalized_type) on each GPU
    let mut eng_sums: Vec<HashMap<(u32, String), f32>> = vec![HashMap::new(); gpus.len()];
    // Track distinct ordinals seen per engine type so we can show "Copy 1" when >1 Copy engine exists
    let mut type_ordinals: Vec<HashMap<String, Vec<u32>>> = vec![HashMap::new(); gpus.len()];
    // Per-PID per-(gpu_idx, eng_ordinal, eng_type) utilization -> then take MAX per PID (matches Win11 Task Manager!)
    let mut pid_best: HashMap<u32, (f32, usize, u32, String)> = HashMap::new();

    for (inst, val) in samples {
        let pct = if val.is_finite() && *val > 0.0 {
            (*val as f32).clamp(0.0, 100.0)
        } else {
            0.0
        };
        if pct <= 0.001 {
            continue;
        }
        let Some(parsed) = parse_gpu_engine_instance(inst) else {
            continue;
        };
        let Some(&gpu_idx) = luid_to_idx.get(parsed.luid_key.as_str()) else {
            continue;
        };
        let disp = normalize_engine_display(&parsed.engine_type);
        let disp_s = disp.to_string();

        *eng_sums[gpu_idx]
            .entry((parsed.engine_ordinal, disp_s.clone()))
            .or_insert(0.0) += pct;

        let ords = type_ordinals[gpu_idx].entry(disp_s.clone()).or_default();
        if !ords.contains(&parsed.engine_ordinal) {
            ords.push(parsed.engine_ordinal);
        }

        let entry = pid_best
            .entry(parsed.pid)
            .or_insert_with(|| (0.0, gpu_idx, parsed.engine_ordinal, disp_s.clone()));
        if pct > entry.0 {
            entry.0 = pct;
            entry.1 = gpu_idx;
            entry.2 = parsed.engine_ordinal;
            entry.3 = disp_s;
        }
    }

    for ords_map in &mut type_ordinals {
        for v in ords_map.values_mut() {
            v.sort_unstable();
        }
    }

    for (pid, (best_pct, gpu_idx, ord, eng)) in pid_best {
        if best_pct >= 0.05 {
            let suffix = type_ordinals[gpu_idx]
                .get(&eng)
                .and_then(|ords| {
                    if ords.len() > 1 {
                        ords.iter().position(|&o| o == ord).map(|pos| format!(" {}", pos))
                    } else {
                        None
                    }
                })
                .unwrap_or_default();
            pid_gpu.insert(
                pid,
                PidGpuUsage {
                    total_pct: best_pct.clamp(0.0, 100.0),
                    engine_label: format!("GPU {} - {}{}", gpu_idx, eng, suffix),
                },
            );
        }
    }

    for (idx, g) in gpus.iter_mut().enumerate() {
        let map = &eng_sums[idx];
        let max_of = |pred: &dyn Fn(&str) -> bool| -> f32 {
            map.iter()
                .filter(|((_, k), _)| pred(k.as_str()))
                .map(|(_, &v)| v)
                .fold(0.0f32, f32::max)
                .clamp(0.0, 100.0)
        };
        g.util_3d = max_of(&|k| k == "3D");
        g.util_copy = max_of(&|k| k.starts_with("Copy"));
        g.util_video_decode = max_of(&|k| k.starts_with("Video Decode"));
        g.util_video_encode = max_of(&|k| k.starts_with("Video Encode"));
        g.util_total = map
            .values()
            .copied()
            .fold(0.0f32, f32::max)
            .clamp(0.0, 100.0);
        g.hist_total.push(g.util_total);
        g.hist_3d.push(g.util_3d);
        g.hist_copy.push(g.util_copy);
        g.hist_decode.push(g.util_video_decode);
        g.hist_encode.push(g.util_video_encode);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_d3dkmt_perfdata_struct_size() {
        assert_eq!(std::mem::size_of::<D3dkmtAdapterPerfData>(), 64);
    }

    #[test]
    fn test_parse_gpu_engine_instance() {
        let s = "pid_10980_luid_0x00000000_0x00011817_phys_0_eng_0_engtype_3D";
        let p = parse_gpu_engine_instance(s).unwrap();
        assert_eq!(p.pid, 10980);
        assert_eq!(p.luid_key, "luid_0x00000000_0x00011817");
        assert_eq!(p.engine_ordinal, 0);
        assert_eq!(p.engine_type, "3D");

        let s2 = "pid_42_luid_0x00000000_0x00011AA8_phys_0_eng_10_engtype_GDI Render";
        let p2 = parse_gpu_engine_instance(s2).unwrap();
        assert_eq!(p2.pid, 42);
        assert_eq!(p2.luid_key, "luid_0x00000000_0x00011aa8");
        assert_eq!(p2.engine_ordinal, 10);
        assert_eq!(p2.engine_type, "GDI Render");

        let s3 = "pid_99_luid_0x00000000_0x00011817_phys_0_eng_5_engtype_";
        let p3 = parse_gpu_engine_instance(s3).unwrap();
        assert_eq!(p3.engine_ordinal, 5);
        assert_eq!(p3.engine_type, "Other");

        assert!(parse_gpu_engine_instance("invalid_string").is_none());
        assert_eq!(
            parse_gpu_adapter_luid("luid_0x00000000_0x00011AA8_phys_0"),
            Some("luid_0x00000000_0x00011aa8".to_string())
        );
    }

    #[test]
    fn test_aggregate_gpu_samples() {
        let mut gpus = vec![
            GpuAdapterMetrics {
                index: 0,
                luid_key: "luid_0x00000000_0x00011817".into(),
                ..Default::default()
            },
            GpuAdapterMetrics {
                index: 1,
                luid_key: "luid_0x00000000_0x00011aa8".into(),
                ..Default::default()
            },
        ];
        // PID 200 uses 3D (40%) AND Copy (43%) simultaneously -> Win11 Task Manager reports max (43%), NOT 83%!
        let samples = vec![
            ("pid_100_luid_0x00000000_0x00011817_phys_0_eng_0_engtype_3D".into(), 7.6),
            ("pid_200_luid_0x00000000_0x00011AA8_phys_0_eng_2_engtype_Copy".into(), 43.0),
            ("pid_200_luid_0x00000000_0x00011AA8_phys_0_eng_0_engtype_3D".into(), 40.0),
            ("pid_300_luid_0x00000000_0x00011AA8_phys_0_eng_3_engtype_Copy".into(), 12.0),
        ];
        let mut pid_gpu = HashMap::new();
        aggregate_gpu_engine_samples(&samples, &mut gpus, &mut pid_gpu);
        assert!((gpus[0].util_3d - 7.6).abs() < 0.01);
        // Two separate Copy engines (eng_2=43%, eng_3=12%) -> max is 43%, not 55%
        assert!((gpus[1].util_copy - 43.0).abs() < 0.01);
        assert!((gpus[1].util_total - 43.0).abs() < 0.01);
        assert_eq!(pid_gpu.get(&100).unwrap().engine_label, "GPU 0 - 3D");
        // PID 200 max across engines is 43.0%, never > adapter total 43.0%!
        assert!((pid_gpu.get(&200).unwrap().total_pct - 43.0).abs() < 0.01);
        assert_eq!(pid_gpu.get(&200).unwrap().engine_label, "GPU 1 - Copy 0");
        assert_eq!(pid_gpu.get(&300).unwrap().engine_label, "GPU 1 - Copy 1");
    }
}
