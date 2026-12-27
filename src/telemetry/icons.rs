//! Real Windows 11 icon & zero-admin image-path resolver for EVERY process:
//! - Zero-admin NT image path lookup (`SystemProcessIdInformation` + cached DOS device table)
//! - UWP / Store / MSIX packaged app icons & display names (`GetApplicationUserModelId` +
//!   `shell:AppsFolder\<AUMID>` via `IShellItemImageFactory` + `AppxManifest.xml` logo asset lookup)
//! - Authentic Windows Defender shield (`MsMpEng`, `SecurityHealthService`, `MpDefenderCoreService`, etc.)
//! - Sharp 32x32 Win32 executable icons (`ExtractIconExW`, `SHDefExtractIconW`, `SHGetFileInfoW`)
//! - Official Windows 11 default exe icon for kernel/imageless system processes
//! - Content-deduplicated bounded LRU `IconCache` (< 640 KB hard ceiling)

use crate::win_util::{from_wide_slice, to_wide};
use std::collections::HashMap;
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::ptr::null_mut;
use std::time::{Duration, Instant};
use windows_sys::Wdk::System::SystemInformation::NtQuerySystemInformation;
use windows_sys::Win32::Foundation::{GetLastError, HANDLE, SIZE, UNICODE_STRING};
use windows_sys::Win32::Graphics::Gdi::{
    CreateCompatibleDC, DeleteDC, DeleteObject, GetDIBits, GetObjectW, BITMAP, BITMAPINFO,
    BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HBITMAP,
};
use windows_sys::Win32::Storage::FileSystem::{
    GetLogicalDrives, QueryDosDeviceW, FILE_ATTRIBUTE_NORMAL,
};
use windows_sys::Win32::System::Com::CoTaskMemFree;
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress, LoadLibraryW};
use windows_sys::Win32::UI::Shell::{
    SHGetFileInfoW, SHFILEINFOW, SHGFI_ICON, SHGFI_LARGEICON, SHGFI_USEFILEATTRIBUTES,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{DestroyIcon, GetIconInfo, HICON, ICONINFO};

const SYSTEM_PROCESS_ID_INFORMATION: i32 = 88;
const STATUS_INFO_LENGTH_MISMATCH: i32 = -1073741820; // 0xC0000004
const ERROR_INSUFFICIENT_BUFFER: u32 = 122;

#[repr(C)]
struct SystemProcessIdInfo {
    process_id: HANDLE,
    image_name: UNICODE_STRING,
}

#[repr(C)]
struct Guid {
    data1: u32,
    data2: u16,
    data3: u16,
    data4: [u8; 8],
}

// IShellItemImageFactory: {bcc18b79-ba16-442f-80c4-8a59c30c463b}
const IID_ISHELLITEMIMAGEFACTORY: Guid = Guid {
    data1: 0xbcc1_8b79,
    data2: 0xba16,
    data3: 0x442f,
    data4: [0x80, 0xc4, 0x8a, 0x59, 0xc3, 0x0c, 0x46, 0x3b],
};

// IShellItem: {43826d1e-e718-42ee-bc55-a1e261c37bfe}
const IID_ISHELLITEM: Guid = Guid {
    data1: 0x4382_6d1e,
    data2: 0xe718,
    data3: 0x42ee,
    data4: [0xbc, 0x55, 0xa1, 0xe2, 0x61, 0xc3, 0x7b, 0xfe],
};

const SIIGBF_RESIZETOFIT: u32 = 0x00;
const SIIGBF_BIGGERSIZEOK: u32 = 0x01;
const SIIGBF_ICONONLY: u32 = 0x04;
const SIIGBF_THUMBNAILONLY: u32 = 0x08;
const SIGDN_NORMALDISPLAY: u32 = 0;

#[link(name = "shell32")]
extern "system" {
    fn ExtractIconExW(
        lpsz_file: *const u16,
        n_icon_index: i32,
        phicon_large: *mut HICON,
        phicon_small: *mut HICON,
        n_icons: u32,
    ) -> u32;
    fn SHDefExtractIconW(
        psz_icon_file: *const u16,
        i_index: i32,
        u_flags: u32,
        phicon_large: *mut HICON,
        phicon_small: *mut HICON,
        n_icon_size: u32,
    ) -> i32;
    fn SHCreateItemFromParsingName(
        psz_path: *const u16,
        pbc: *mut c_void,
        riid: *const Guid,
        ppv: *mut *mut c_void,
    ) -> i32;
}

type GetPackageFullNameFn = unsafe extern "system" fn(HANDLE, *mut u32, *mut u16) -> u32;
type GetAppUserModelIdFn = unsafe extern "system" fn(HANDLE, *mut u32, *mut u16) -> u32;
type GetPackagePathByFullNameFn = unsafe extern "system" fn(*const u16, *mut u32, *mut u16) -> u32;

struct PackageApis {
    get_pkg_full_name: Option<GetPackageFullNameFn>,
    get_aumid: Option<GetAppUserModelIdFn>,
    get_pkg_path: Option<GetPackagePathByFullNameFn>,
}

impl PackageApis {
    fn load() -> Self {
        unsafe {
            let k32_name = to_wide("kernel32.dll");
            let mut h = GetModuleHandleW(k32_name.as_ptr());
            if h.is_null() {
                h = LoadLibraryW(k32_name.as_ptr());
            }
            if h.is_null() {
                return Self {
                    get_pkg_full_name: None,
                    get_aumid: None,
                    get_pkg_path: None,
                };
            }
            Self {
                get_pkg_full_name: GetProcAddress(h, b"GetPackageFullName\0".as_ptr())
                    .map(|p| std::mem::transmute(p)),
                get_aumid: GetProcAddress(h, b"GetApplicationUserModelId\0".as_ptr())
                    .map(|p| std::mem::transmute(p)),
                get_pkg_path: GetProcAddress(h, b"GetPackagePathByFullName\0".as_ptr())
                    .map(|p| std::mem::transmute(p)),
            }
        }
    }

    pub fn process_package_info(&self, hproc: HANDLE) -> (Option<String>, Option<String>) {
        if hproc.is_null() {
            return (None, None);
        }
        let pkg = self.get_pkg_full_name.and_then(|f| {
            let mut buf = [0u16; 256];
            let mut len = buf.len() as u32;
            let rc = unsafe { f(hproc, &mut len, buf.as_mut_ptr()) };
            if rc == 0 {
                let s = from_wide_slice(&buf);
                if !s.is_empty() { Some(s) } else { None }
            } else {
                None
            }
        });
        let aumid = self.get_aumid.and_then(|f| {
            let mut buf = [0u16; 256];
            let mut len = buf.len() as u32;
            let rc = unsafe { f(hproc, &mut len, buf.as_mut_ptr()) };
            if rc == 0 {
                let s = from_wide_slice(&buf);
                if !s.is_empty() { Some(s) } else { None }
            } else {
                None
            }
        });
        (pkg, aumid)
    }

    pub fn package_path(&self, full_name: &str) -> Option<PathBuf> {
        let f = self.get_pkg_path?;
        let wname = to_wide(full_name);
        let mut buf = vec![0u16; 512];
        let mut len = buf.len() as u32;
        let mut rc = unsafe { f(wname.as_ptr(), &mut len, buf.as_mut_ptr()) };
        if rc == ERROR_INSUFFICIENT_BUFFER && (len as usize) > buf.len() && len < 16384 {
            buf.resize(len as usize, 0);
            rc = unsafe { f(wname.as_ptr(), &mut len, buf.as_mut_ptr()) };
        }
        if rc == 0 {
            let s = from_wide_slice(&buf);
            if !s.is_empty() {
                return Some(PathBuf::from(s));
            }
        }
        None
    }
}

// ============================================================================
// Zero-admin NT Image Path Resolver (`SystemProcessIdInformation` + DOS map)
// ============================================================================

pub struct PathResolver {
    devices: Vec<(String, String)>, // ("\Device\HarddiskVolume3", "C:"), longest first
    refreshed_at: Instant,
    system_root: String,
}

impl PathResolver {
    pub fn new() -> Self {
        let mut r = Self {
            devices: Vec::new(),
            refreshed_at: Instant::now(),
            system_root: std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".to_string()),
        };
        r.refresh_devices();
        r
    }

    fn refresh_devices(&mut self) {
        self.devices.clear();
        let mask = unsafe { GetLogicalDrives() };
        let mut target = vec![0u16; 512];
        for i in 0..26u8 {
            if mask & (1 << i) == 0 {
                continue;
            }
            let letter = format!("{}:", (b'A' + i) as char);
            let wname = to_wide(&letter);
            loop {
                let n = unsafe { QueryDosDeviceW(wname.as_ptr(), target.as_mut_ptr(), target.len() as u32) };
                if n > 0 {
                    let dev = from_wide_slice(&target[..n as usize]);
                    if !dev.is_empty() {
                        self.devices.push((dev, letter));
                    }
                    break;
                }
                let err = unsafe { GetLastError() };
                if err == ERROR_INSUFFICIENT_BUFFER && target.len() < 16384 {
                    target.resize(target.len() * 2, 0);
                    continue;
                }
                break;
            }
        }
        self.devices.sort_by(|a, b| b.0.len().cmp(&a.0.len()));
        self.refreshed_at = Instant::now();
    }

    pub fn to_dos(&self, nt: &str) -> Option<String> {
        if let Some(rest) = strip_prefix_ci(nt, "\\??\\UNC\\") {
            return Some(format!("\\\\{}", rest));
        }
        if let Some(rest) = strip_prefix_ci(nt, "\\??\\") {
            return Some(rest.to_string());
        }
        if let Some(rest) = strip_prefix_ci(nt, "\\SystemRoot\\") {
            return Some(format!("{}\\{}", self.system_root.trim_end_matches('\\'), rest));
        }
        if let Some(rest) = strip_prefix_ci(nt, "\\Device\\Mup\\") {
            return Some(format!("\\\\{}", rest));
        }
        for (dev, letter) in &self.devices {
            if let Some(rest) = strip_prefix_ci(nt, dev) {
                if rest.is_empty() || rest.starts_with('\\') {
                    return Some(format!("{}{}", letter, rest));
                }
            }
        }
        None
    }

    /// Queries the full Win32 image path for ANY PID without requiring admin privileges!
    pub fn resolve_pid_path(&mut self, pid: u32) -> Option<String> {
        if pid == 0 || pid == 4 {
            return None;
        }
        let nt = query_nt_image_name(pid)?;
        if nt.is_empty() {
            return None;
        }
        if let Some(dos) = self.to_dos(&nt) {
            return Some(dos);
        }
        if self.refreshed_at.elapsed() > Duration::from_secs(10) {
            self.refresh_devices();
            if let Some(dos) = self.to_dos(&nt) {
                return Some(dos);
            }
        }
        if strip_prefix_ci(&nt, "\\Device\\").is_some() {
            Some(format!("\\\\?\\GLOBALROOT{}", nt))
        } else if nt.contains('\\') {
            Some(nt)
        } else {
            // Kernel pseudo-processes like "MemCompression" or "Registry" have no file path
            None
        }
    }
}

fn strip_prefix_ci<'a>(s: &'a str, prefix: &str) -> Option<&'a str> {
    let head = s.get(..prefix.len())?;
    head.eq_ignore_ascii_case(prefix).then(|| &s[prefix.len()..])
}

fn query_nt_image_name(pid: u32) -> Option<String> {
    let mut chars = 512usize;
    for _ in 0..2 {
        let mut buf = vec![0u16; chars];
        let mut info = SystemProcessIdInfo {
            process_id: pid as usize as HANDLE,
            image_name: UNICODE_STRING {
                Length: 0,
                MaximumLength: (chars * 2).min(u16::MAX as usize) as u16,
                Buffer: buf.as_mut_ptr(),
            },
        };
        let mut ret_len = 0u32;
        let status = unsafe {
            NtQuerySystemInformation(
                SYSTEM_PROCESS_ID_INFORMATION,
                &mut info as *mut SystemProcessIdInfo as *mut c_void,
                std::mem::size_of::<SystemProcessIdInfo>() as u32,
                &mut ret_len,
            )
        };
        if status == STATUS_INFO_LENGTH_MISMATCH {
            chars = (info.image_name.MaximumLength as usize / 2).max(chars * 2).min(32768);
            continue;
        }
        if status < 0 {
            return None;
        }
        if info.image_name.Buffer.is_null() || info.image_name.Length == 0 {
            return None;
        }
        let len = (info.image_name.Length as usize / 2).min(buf.len());
        return Some(String::from_utf16_lossy(&buf[..len]));
    }
    None
}

// ============================================================================
// Compact Deduplicated 32x32 BGRA LRU IconCache (< 640 KB hard ceiling!)
// ============================================================================

pub struct IconCache {
    /// Logical key (lowercase exe_path / aumid / "__default_exe") -> unique icon ID
    key_to_id: HashMap<String, u32>,
    /// Unique icon ID -> 32x32 BGRA pixel buffer (straight alpha)
    id_to_pixels: HashMap<u32, Vec<u32>>,
    /// Content hash -> unique icon ID for deduplication across generic system exes
    hash_to_id: HashMap<u64, u32>,
    /// LRU access clock per unique icon ID
    lru_clock: HashMap<u32, u64>,
    tick: u64,
    next_id: u32,
    pkg_apis: PackageApis,
    generic_exe_hash: Option<u64>,
    system_root: String,
}

impl IconCache {
    pub const SIZE: usize = 32;
    const MAX_UNIQUE_ICONS: usize = 160;
    pub const DEFAULT_SYSTEM_KEY: &'static str = "__win11_default_exe__";

    pub fn new() -> Self {
        Self {
            key_to_id: HashMap::with_capacity(128),
            id_to_pixels: HashMap::with_capacity(64),
            hash_to_id: HashMap::with_capacity(64),
            lru_clock: HashMap::with_capacity(64),
            tick: 1,
            next_id: 1,
            pkg_apis: PackageApis::load(),
            generic_exe_hash: None,
            system_root: std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".to_string()),
        }
    }

    pub fn get(&self, key: &str) -> Option<&[u32]> {
        let id = self.key_to_id.get(key)?;
        self.id_to_pixels.get(id).map(|v| v.as_slice())
    }

    /// Returns the cached icon for `key`, falling back to the authentic Windows 11 generic `.exe` icon.
    pub fn get_or_default(&self, key: &str) -> Option<&[u32]> {
        self.get(key)
            .or_else(|| self.get(Self::DEFAULT_SYSTEM_KEY))
    }

    /// Returns true if `key` resolves to an authentic app/system icon distinct from the generic `.exe` icon.
    pub fn is_specific_icon(&self, key: &str) -> bool {
        let Some(&id) = self.key_to_id.get(key) else {
            return false;
        };
        if let Some(&def_id) = self.key_to_id.get(Self::DEFAULT_SYSTEM_KEY) {
            id != def_id
        } else {
            true
        }
    }

    fn is_generic_pixels(&self, px: &[u32]) -> bool {
        self.generic_exe_hash
            .is_some_and(|gh| fnv1a_u32_slice(px) == gh)
    }

    pub fn unique_count(&self) -> usize {
        self.id_to_pixels.len()
    }

    pub fn total_bytes(&self) -> usize {
        self.id_to_pixels.values().map(|v| v.len() * 4).sum()
    }

    fn ensure_default_exe_icon(&mut self) {
        if let Some(px) = extract_generic_exe_icon_bgra() {
            let h = fnv1a_u32_slice(&px);
            self.generic_exe_hash = Some(h);
            self.insert_pixels(Self::DEFAULT_SYSTEM_KEY.to_string(), px);
        }
    }

    fn insert_pixels(&mut self, key: String, px: Vec<u32>) -> String {
        self.tick = self.tick.wrapping_add(1);
        let h = fnv1a_u32_slice(&px);

        // Deduplicate identical icons (100+ svchost/console processes share ONE 4 KB buffer!)
        if let Some(&existing_id) = self.hash_to_id.get(&h) {
            if self.id_to_pixels.get(&existing_id).is_some_and(|e| *e == px) {
                self.lru_clock.insert(existing_id, self.tick);
                self.key_to_id.insert(key.clone(), existing_id);
                return key;
            }
        }

        // Bounded LRU eviction when unique icon cache reaches ceiling
        if self.id_to_pixels.len() >= Self::MAX_UNIQUE_ICONS {
            let default_id = self.key_to_id.get(Self::DEFAULT_SYSTEM_KEY).copied();
            if let Some((&evict_id, _)) = self
                .lru_clock
                .iter()
                .filter(|(&id, _)| Some(id) != default_id)
                .min_by_key(|(_, &t)| t)
            {
                if let Some(old_px) = self.id_to_pixels.remove(&evict_id) {
                    let old_h = fnv1a_u32_slice(&old_px);
                    if self.hash_to_id.get(&old_h) == Some(&evict_id) {
                        self.hash_to_id.remove(&old_h);
                    }
                }
                self.lru_clock.remove(&evict_id);
                self.key_to_id.retain(|_, v| *v != evict_id);
            }
        }

        let id = self.next_id;
        self.next_id = self.next_id.wrapping_add(1).max(1);
        self.id_to_pixels.insert(id, px);
        self.hash_to_id.insert(h, id);
        self.lru_clock.insert(id, self.tick);
        self.key_to_id.insert(key.clone(), id);
        key
    }

    /// Resolves package identity `(package_full_name, aumid)` for an open process handle.
    pub fn query_package_identity(&self, hproc: HANDLE) -> (Option<String>, Option<String>) {
        self.pkg_apis.process_package_info(hproc)
    }

    /// Queries the official localized Windows Shell display name for a packaged UWP app.
    pub fn query_uwp_display_name(aumid: &str) -> Option<String> {
        query_shell_app_display_name(aumid)
    }

    /// Ensures the best authentic icon is cached for a process (UWP/Store/Packaged, Defender shield,
    /// embedded Win32 exe icon, or official Windows 11 system executable icon).
    pub fn ensure_process_icon(
        &mut self,
        exe_name: &str,
        exe_path: &str,
        pkg_full_name: Option<&str>,
        aumid: Option<&str>,
    ) -> String {
        // Lazily hydrate official Windows 11 generic exe icon on first post-paint icon lookup
        // (keeps pre-ShowWindow startup completely free of shell32 initialization latency!)
        if self.generic_exe_hash.is_none() {
            self.ensure_default_exe_icon();
        }

        // Compute a stable cache key
        let cache_key = if let Some(a) = aumid {
            if !a.is_empty() {
                format!("uwp:{}", a.to_ascii_lowercase())
            } else if !exe_path.is_empty() {
                exe_path.to_ascii_lowercase()
            } else {
                format!("exe:{}", exe_name.to_ascii_lowercase())
            }
        } else if !exe_path.is_empty() {
            exe_path.to_ascii_lowercase()
        } else if is_defender_process(exe_name) {
            "special:defender".to_string()
        } else {
            return Self::DEFAULT_SYSTEM_KEY.to_string();
        };

        if let Some(&id) = self.key_to_id.get(&cache_key) {
            self.tick = self.tick.wrapping_add(1);
            self.lru_clock.insert(id, self.tick);
            return cache_key;
        }

        // 1. Windows Defender & Security Health processes -> real Windows Defender shield!
        if is_defender_process(exe_name) {
            if !exe_path.is_empty() {
                if let Some(px) = extract_embedded_exe_icon_bgra(exe_path) {
                    return self.insert_pixels(cache_key, px);
                }
            }
            let shield_exe = format!(
                "{}\\System32\\SecurityHealthSystray.exe",
                self.system_root.trim_end_matches('\\')
            );
            if let Some(px) = extract_embedded_exe_icon_bgra(&shield_exe)
                .or_else(|| extract_shell_file_icon_bgra(&shield_exe))
            {
                return self.insert_pixels(cache_key, px);
            }
        }

        // 2. Packaged UWP / Store / SystemApps with AUMID -> shell:AppsFolder\<AUMID> official Win11 icon!
        //    If shell:AppsFolder returns the generic .exe fallback (common for hidden AppListEntry="none" apps),
        //    fall through to embedded PE icon & AppxManifest.xml logo!
        if let Some(a) = aumid {
            if !a.is_empty() {
                if let Some(px) = extract_shell_item_image_bgra(&format!("shell:AppsFolder\\{}", a), true) {
                    if !self.is_generic_pixels(&px) {
                        return self.insert_pixels(cache_key, px);
                    }
                }
            }
        }

        // 3. Direct embedded PE icon on the executable (sharpest 32x32 icon!)
        if !exe_path.is_empty() {
            if let Some(px) = extract_embedded_exe_icon_bgra(exe_path) {
                if !self.is_generic_pixels(&px) {
                    return self.insert_pixels(cache_key, px);
                }
            }
        }

        // 4. Packaged / Store / SystemApps without AUMID or where AppsFolder failed -> AppxManifest.xml logo!
        let pkg_dir = pkg_full_name
            .and_then(|fnm| self.pkg_apis.package_path(fnm))
            .or_else(|| infer_package_root_from_path(exe_path));
        if let Some(root_dir) = pkg_dir {
            if let Some(logo_path) = resolve_appx_manifest_logo(&root_dir, exe_name) {
                if let Some(px) = extract_image_file_bgra(&logo_path) {
                    return self.insert_pixels(cache_key, px);
                }
            }
        }

        // 5. Fallback to SHGetFileInfoW(SHGFI_LARGEICON) for authentic Windows 11 executable icon
        if !exe_path.is_empty() {
            if let Some(px) = extract_shell_file_icon_bgra(exe_path) {
                return self.insert_pixels(cache_key, px);
            }
        }

        // 6. Guaranteed authentic Windows 11 default system executable icon (cache negative hit too!)
        if let Some(&def_id) = self.key_to_id.get(Self::DEFAULT_SYSTEM_KEY) {
            self.key_to_id.insert(cache_key.clone(), def_id);
            return cache_key;
        }
        Self::DEFAULT_SYSTEM_KEY.to_string()
    }
}

fn is_defender_process(exe_name: &str) -> bool {
    let l = exe_name.to_ascii_lowercase();
    matches!(
        l.as_str(),
        "msmpeng.exe"
            | "mpdefendercoreservice.exe"
            | "nissrv.exe"
            | "securityhealthservice.exe"
            | "securityhealthhost.exe"
            | "securityhealthsystray.exe"
            | "defenderaiplatformhost.exe"
            | "defendersessionhelper.exe"
            | "mpcmdrun.exe"
    )
}

fn fnv1a_u32_slice(data: &[u32]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for &v in data {
        for b in v.to_le_bytes() {
            hash ^= b as u64;
            hash = hash.wrapping_mul(0x0000_0100_0000_01B3);
        }
    }
    hash
}

// ============================================================================
// Low-level Win32 Icon & UWP Asset Extraction
// ============================================================================

/// Extracts a 32x32 embedded icon directly from a PE executable (returns None if exe has 0 embedded icons).
fn extract_embedded_exe_icon_bgra(exe_path: &str) -> Option<Vec<u32>> {
    let wpath = to_wide(exe_path);
    unsafe {
        let mut hicon: HICON = null_mut();
        if exe_path.starts_with("\\\\?\\") {
            let hr = SHDefExtractIconW(wpath.as_ptr(), 0, 0, &mut hicon, null_mut(), IconCache::SIZE as u32);
            if hr != 0 || hicon.is_null() {
                return None;
            }
        } else {
            let count = ExtractIconExW(wpath.as_ptr(), -1, null_mut(), null_mut(), 0);
            if count == 0 {
                return None;
            }
            let got = ExtractIconExW(wpath.as_ptr(), 0, &mut hicon, null_mut(), 1);
            if got == 0 || hicon.is_null() {
                return None;
            }
        }
        let px = hicon_to_bgra(hicon);
        DestroyIcon(hicon);
        px
    }
}

/// Extracts a 32x32 shell icon via `SHGetFileInfoW(SHGFI_LARGEICON)`.
fn extract_shell_file_icon_bgra(exe_path: &str) -> Option<Vec<u32>> {
    let wpath = to_wide(exe_path);
    unsafe {
        let mut shfi: SHFILEINFOW = std::mem::zeroed();
        let ok = SHGetFileInfoW(
            wpath.as_ptr(),
            0,
            &mut shfi,
            std::mem::size_of::<SHFILEINFOW>() as u32,
            SHGFI_ICON | SHGFI_LARGEICON,
        );
        if ok == 0 || shfi.hIcon.is_null() {
            return None;
        }
        let px = hicon_to_bgra(shfi.hIcon);
        DestroyIcon(shfi.hIcon);
        px
    }
}

/// Extracts the authentic Windows 11 generic `.exe` icon via `SHGFI_USEFILEATTRIBUTES`.
fn extract_generic_exe_icon_bgra() -> Option<Vec<u32>> {
    let wpath = to_wide("app.exe");
    unsafe {
        let mut shfi: SHFILEINFOW = std::mem::zeroed();
        let ok = SHGetFileInfoW(
            wpath.as_ptr(),
            FILE_ATTRIBUTE_NORMAL,
            &mut shfi,
            std::mem::size_of::<SHFILEINFOW>() as u32,
            SHGFI_ICON | SHGFI_LARGEICON | SHGFI_USEFILEATTRIBUTES,
        );
        if ok == 0 || shfi.hIcon.is_null() {
            return None;
        }
        let px = hicon_to_bgra(shfi.hIcon);
        DestroyIcon(shfi.hIcon);
        px
    }
}

/// Uses `IShellItemImageFactory::GetImage` on `shell:AppsFolder\<AUMID>` or an image file path.
fn extract_shell_item_image_bgra(parsing_name: &str, prefer_icon_only: bool) -> Option<Vec<u32>> {
    let wname = to_wide(parsing_name);
    unsafe {
        let mut factory_ptr: *mut c_void = null_mut();
        let hr = SHCreateItemFromParsingName(
            wname.as_ptr(),
            null_mut(),
            &IID_ISHELLITEMIMAGEFACTORY,
            &mut factory_ptr,
        );
        if hr < 0 || factory_ptr.is_null() {
            return None;
        }
        let vtbl = *(factory_ptr as *const *const *const c_void);
        let release: unsafe extern "system" fn(*mut c_void) -> u32 = std::mem::transmute(*vtbl.add(2));
        let get_image: unsafe extern "system" fn(*mut c_void, SIZE, u32, *mut HBITMAP) -> i32 =
            std::mem::transmute(*vtbl.add(3));

        let sz = SIZE {
            cx: IconCache::SIZE as i32,
            cy: IconCache::SIZE as i32,
        };
        let mut hbm: HBITMAP = null_mut();
        let flags_primary = if prefer_icon_only {
            SIIGBF_ICONONLY | SIIGBF_BIGGERSIZEOK
        } else {
            SIIGBF_THUMBNAILONLY | SIIGBF_RESIZETOFIT
        };
        let mut hr2 = get_image(factory_ptr, sz, flags_primary, &mut hbm);
        if hr2 < 0 || hbm.is_null() {
            hr2 = get_image(factory_ptr, sz, SIIGBF_RESIZETOFIT | SIIGBF_BIGGERSIZEOK, &mut hbm);
        }
        release(factory_ptr);

        if hr2 < 0 || hbm.is_null() {
            return None;
        }
        let px = hbitmap_to_bgra(hbm, null_mut(), true);
        DeleteObject(hbm as _);
        // Reject completely transparent bitmaps
        px.filter(|v| v.iter().any(|&p| (p >> 24) > 8))
    }
}

fn extract_image_file_bgra(path: &Path) -> Option<Vec<u32>> {
    let s = path.to_string_lossy();
    extract_shell_item_image_bgra(&s, false)
}

fn query_shell_app_display_name(aumid: &str) -> Option<String> {
    let wname = to_wide(&format!("shell:AppsFolder\\{}", aumid));
    unsafe {
        let mut item_ptr: *mut c_void = null_mut();
        let hr = SHCreateItemFromParsingName(
            wname.as_ptr(),
            null_mut(),
            &IID_ISHELLITEM,
            &mut item_ptr,
        );
        if hr < 0 || item_ptr.is_null() {
            return None;
        }
        let vtbl = *(item_ptr as *const *const *const c_void);
        let release: unsafe extern "system" fn(*mut c_void) -> u32 = std::mem::transmute(*vtbl.add(2));
        let get_display_name: unsafe extern "system" fn(*mut c_void, u32, *mut *mut u16) -> i32 =
            std::mem::transmute(*vtbl.add(5));

        let mut raw_ptr: *mut u16 = null_mut();
        let hr2 = get_display_name(item_ptr, SIGDN_NORMALDISPLAY, &mut raw_ptr);
        release(item_ptr);

        if hr2 < 0 || raw_ptr.is_null() {
            return None;
        }
        let mut len = 0usize;
        while len < 256 && *raw_ptr.add(len) != 0 {
            len += 1;
        }
        let name = String::from_utf16_lossy(std::slice::from_raw_parts(raw_ptr, len))
            .trim()
            .to_string();
        CoTaskMemFree(raw_ptr as *const c_void);
        if name.is_empty() || name.eq_ignore_ascii_case(aumid) {
            None
        } else {
            Some(name)
        }
    }
}

unsafe fn hicon_to_bgra(hicon: HICON) -> Option<Vec<u32>> {
    let mut ii: ICONINFO = std::mem::zeroed();
    if GetIconInfo(hicon, &mut ii) == 0 {
        return None;
    }
    let px = hbitmap_to_bgra(ii.hbmColor, ii.hbmMask, false);
    if !ii.hbmColor.is_null() {
        DeleteObject(ii.hbmColor as _);
    }
    if !ii.hbmMask.is_null() {
        DeleteObject(ii.hbmMask as _);
    }
    px
}

unsafe fn hbitmap_to_bgra(
    hbm_color: HBITMAP,
    hbm_mask: HBITMAP,
    premultiplied: bool,
) -> Option<Vec<u32>> {
    if hbm_color.is_null() {
        return None;
    }
    let mut bm: BITMAP = std::mem::zeroed();
    if GetObjectW(
        hbm_color as _,
        std::mem::size_of::<BITMAP>() as i32,
        &mut bm as *mut _ as *mut _,
    ) == 0
    {
        return None;
    }
    let w = bm.bmWidth.clamp(1, 256);
    let h = bm.bmHeight.abs().clamp(1, 256);
    let dc = CreateCompatibleDC(null_mut());
    if dc.is_null() {
        return None;
    }
    let mut bmi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w,
            biHeight: -h, // top-down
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
    let mut src = vec![0u32; (w * h) as usize];
    let lines = GetDIBits(
        dc,
        hbm_color,
        0,
        h as u32,
        src.as_mut_ptr() as *mut _,
        &mut bmi,
        DIB_RGB_COLORS,
    );
    if lines == 0 {
        DeleteDC(dc);
        return None;
    }

    let has_alpha = src.iter().any(|&p| (p >> 24) != 0);
    if !has_alpha {
        if !hbm_mask.is_null() {
            let mut mask = vec![0u32; (w * h) as usize];
            if GetDIBits(
                dc,
                hbm_mask,
                0,
                h as u32,
                mask.as_mut_ptr() as *mut _,
                &mut bmi,
                DIB_RGB_COLORS,
            ) > 0
            {
                for i in 0..src.len() {
                    if (mask[i] & 0xFF) == 0 {
                        src[i] |= 0xFF00_0000;
                    } else {
                        src[i] = 0;
                    }
                }
            }
        } else {
            for p in &mut src {
                *p |= 0xFF00_0000;
            }
        }
    } else if premultiplied {
        // Convert premultiplied ARGB (from IShellItemImageFactory) to straight alpha BGRA
        for p in &mut src {
            let a = (*p >> 24) & 0xFF;
            if a > 0 && a < 255 {
                let r = (((*p >> 16) & 0xFF) * 255 / a).min(255);
                let g = (((*p >> 8) & 0xFF) * 255 / a).min(255);
                let b = ((*p & 0xFF) * 255 / a).min(255);
                *p = (a << 24) | (r << 16) | (g << 8) | b;
            }
        }
    }
    DeleteDC(dc);

    let sz = IconCache::SIZE;
    if w as usize == sz && h as usize == sz {
        Some(src)
    } else {
        Some(resize_bgra_bilinear(&src, w as usize, h as usize, sz, sz))
    }
}

fn resize_bgra_bilinear(src: &[u32], sw: usize, sh: usize, dw: usize, dh: usize) -> Vec<u32> {
    let mut dst = vec![0u32; dw * dh];
    let scale_x = sw as f32 / dw as f32;
    let scale_y = sh as f32 / dh as f32;
    let max_sx = sw.saturating_sub(1);
    let max_sy = sh.saturating_sub(1);

    for y in 0..dh {
        let fy = (y as f32 + 0.5) * scale_y - 0.5;
        let y0 = (fy.floor() as isize).clamp(0, max_sy as isize) as usize;
        let y1 = (y0 + 1).min(max_sy);
        let ty = (fy - fy.floor()).clamp(0.0, 1.0);
        let iy = 1.0 - ty;
        for x in 0..dw {
            let fx = (x as f32 + 0.5) * scale_x - 0.5;
            let x0 = (fx.floor() as isize).clamp(0, max_sx as isize) as usize;
            let x1 = (x0 + 1).min(max_sx);
            let tx = (fx - fx.floor()).clamp(0.0, 1.0);
            let ix = 1.0 - tx;

            let p00 = src[y0 * sw + x0];
            let p10 = src[y0 * sw + x1];
            let p01 = src[y1 * sw + x0];
            let p11 = src[y1 * sw + x1];
            let w00 = ix * iy;
            let w10 = tx * iy;
            let w01 = ix * ty;
            let w11 = tx * ty;

            let a00 = ((p00 >> 24) & 0xFF) as f32;
            let a10 = ((p10 >> 24) & 0xFF) as f32;
            let a01 = ((p01 >> 24) & 0xFF) as f32;
            let a11 = ((p11 >> 24) & 0xFF) as f32;
            let fa = a00 * w00 + a10 * w10 + a01 * w01 + a11 * w11;
            if fa < 0.5 {
                dst[y * dw + x] = 0;
                continue;
            }
            let pr = ((p00 >> 16) & 0xFF) as f32 * a00 * w00
                + ((p10 >> 16) & 0xFF) as f32 * a10 * w10
                + ((p01 >> 16) & 0xFF) as f32 * a01 * w01
                + ((p11 >> 16) & 0xFF) as f32 * a11 * w11;
            let pg = ((p00 >> 8) & 0xFF) as f32 * a00 * w00
                + ((p10 >> 8) & 0xFF) as f32 * a10 * w10
                + ((p01 >> 8) & 0xFF) as f32 * a01 * w01
                + ((p11 >> 8) & 0xFF) as f32 * a11 * w11;
            let pb = (p00 & 0xFF) as f32 * a00 * w00
                + (p10 & 0xFF) as f32 * a10 * w10
                + (p01 & 0xFF) as f32 * a01 * w01
                + (p11 & 0xFF) as f32 * a11 * w11;

            let r = (pr / fa).round().clamp(0.0, 255.0) as u32;
            let g = (pg / fa).round().clamp(0.0, 255.0) as u32;
            let b = (pb / fa).round().clamp(0.0, 255.0) as u32;
            let a = fa.round().clamp(0.0, 255.0) as u32;
            dst[y * dw + x] = (a << 24) | (r << 16) | (g << 8) | b;
        }
    }
    dst
}

// ============================================================================
// Lightweight AppxManifest.xml Logo Lookup (zero XML crate overhead!)
// ============================================================================

/// Infers a package root containing `AppxManifest.xml` from an executable path in WindowsApps or SystemApps.
pub fn infer_package_root_from_path(exe_path: &str) -> Option<PathBuf> {
    if exe_path.is_empty() {
        return None;
    }
    let mut cur = Path::new(exe_path).parent()?;
    for _ in 0..4 {
        if cur.join("AppxManifest.xml").is_file() {
            return Some(cur.to_path_buf());
        }
        cur = match cur.parent() {
            Some(p) => p,
            None => break,
        };
    }
    None
}

/// Parses candidate relative logo paths from `AppxManifest.xml` without external XML dependencies.
pub fn extract_manifest_logo_candidates(xml: &str) -> Vec<String> {
    let mut out = Vec::new();
    for attr_base in [
        "Square44x44Logo=",
        "SmallLogo=",
        "Square30x30Logo=",
        "Square71x71Logo=",
        "Square150x150Logo=",
    ] {
        let mut search = xml;
        while let Some(pos) = search.find(attr_base) {
            let after = &search[pos + attr_base.len()..];
            let mut chars = after.chars();
            let Some(quote) = chars.next().filter(|&c| c == '"' || c == '\'') else {
                search = after;
                continue;
            };
            let rest = &after[1..];
            if let Some(end) = rest.find(quote) {
                let val = rest[..end].trim();
                if !val.is_empty() && !out.iter().any(|x: &String| x.eq_ignore_ascii_case(val)) {
                    out.push(val.to_string());
                }
                search = &rest[end + 1..];
            } else {
                break;
            }
            if out.len() >= 8 {
                break;
            }
        }
    }
    // Also check `<Logo>...</Logo>`
    if let Some(pos) = xml.find("<Logo>") {
        let rest = &xml[pos + 6..];
        if let Some(end) = rest.find("</Logo>") {
            let val = rest[..end].trim();
            if !val.is_empty() && !out.iter().any(|x: &String| x.eq_ignore_ascii_case(val)) {
                out.push(val.to_string());
            }
        }
    }
    out
}

/// Resolves the best existing `.png` asset for an `AppxManifest.xml` logo path (scale/targetsize variants).
pub fn resolve_appx_manifest_logo(pkg_root: &Path, _exe_name: &str) -> Option<PathBuf> {
    let xml = std::fs::read_to_string(pkg_root.join("AppxManifest.xml")).ok()?;
    let candidates = extract_manifest_logo_candidates(&xml);
    for rel in candidates {
        let norm = rel.replace('/', "\\");
        let full = pkg_root.join(&norm);
        if let (Some(parent), Some(stem)) = (full.parent(), full.file_stem().and_then(|s| s.to_str())) {
            let ext = full.extension().and_then(|s| s.to_str()).unwrap_or("png");
            // Prefer crisp unplated targetsize / high-DPI scale variants BEFORE base plated logo.png!
            for suffix in [
                ".targetsize-32_altform-unplated",
                ".targetsize-48_altform-unplated",
                ".targetsize-24_altform-unplated",
                ".targetsize-36_altform-unplated",
                ".targetsize-32",
                ".targetsize-48",
                ".targetsize-24",
                ".scale-200",
                ".scale-400",
                ".scale-150",
                ".scale-125",
                ".scale-100",
            ] {
                let p = parent.join(format!("{}{}.{}", stem, suffix, ext));
                if p.is_file() {
                    return Some(p);
                }
            }
            // Also check MRT subfolder qualifiers (e.g. Assets\scale-200\Logo.png)
            if let Some(fname) = full.file_name() {
                for sub in ["targetsize-32_altform-unplated", "scale-200", "scale-400", "scale-150", "scale-100"] {
                    let p = parent.join(sub).join(fname);
                    if p.is_file() {
                        return Some(p);
                    }
                }
            }
            if full.is_file() {
                return Some(full);
            }
            // Fallback: scan directory for any file matching `<stem>.` with `.png`
            if let Ok(entries) = std::fs::read_dir(parent) {
                let prefix = format!("{}.", stem.to_ascii_lowercase());
                let mut best: Option<PathBuf> = None;
                for ent in entries.flatten() {
                    let fname = ent.file_name().to_string_lossy().to_ascii_lowercase();
                    if fname.starts_with(&prefix) && fname.ends_with(".png") {
                        if fname.contains("unplated") && !fname.contains("contrast") && !fname.contains("lightunplated") {
                            return Some(ent.path());
                        }
                        if !fname.contains("contrast") || best.is_none() {
                            best = Some(ent.path());
                        }
                    }
                }
                if best.is_some() {
                    return best;
                }
            }
        } else if full.is_file() {
            return Some(full);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_manifest_logo_extraction() {
        let xml = r#"
        <Package>
          <Properties><Logo>Assets\StoreLogo.png</Logo></Properties>
          <Applications>
            <Application Id="App">
              <uap:VisualElements Square44x44Logo="Assets\AppList.png" Square150x150Logo="Assets\MedTile.png" />
            </Application>
          </Applications>
        </Package>"#;
        let logos = extract_manifest_logo_candidates(xml);
        assert_eq!(logos[0], r"Assets\AppList.png");
        assert!(logos.contains(&r"Assets\StoreLogo.png".to_string()));
    }

    #[test]
    fn test_path_resolver_self_and_dos() {
        let mut r = PathResolver::new();
        let my_path = r.resolve_pid_path(std::process::id()).expect("self path");
        assert!(my_path.to_ascii_lowercase().ends_with(".exe"));
        assert!(Path::new(&my_path).exists());
        assert_eq!(
            r.to_dos(r"\??\UNC\server\share\app.exe"),
            Some(r"\\server\share\app.exe".into())
        );
    }

    #[test]
    fn test_icon_cache_dedup_and_defender_and_explorer() {
        use windows_sys::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
        unsafe {
            let _ = CoInitializeEx(null_mut(), COINIT_APARTMENTTHREADED as u32);
        }
        let mut cache = IconCache::new();
        // Lazy generic default exe icon hydration on first lookup
        let k_sys = cache.ensure_process_icon("System", "", None, None);
        assert_eq!(k_sys, IconCache::DEFAULT_SYSTEM_KEY);
        assert!(cache.get(IconCache::DEFAULT_SYSTEM_KEY).is_some());

        // Explorer real icon
        let sys_root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
        let explorer = format!(r"{}\explorer.exe", sys_root);
        let k_exp = cache.ensure_process_icon("explorer.exe", &explorer, None, None);
        assert!(cache.get(&k_exp).is_some());

        // Defender shield icon even when path is empty (protected fallback!)
        let k_def = cache.ensure_process_icon("MsMpEng.exe", "", None, None);
        assert!(cache.get(&k_def).is_some());
        assert_ne!(k_def, IconCache::DEFAULT_SYSTEM_KEY);

        // Deduplication test: inserting identical buffers reuses the same ID
        let before_unique = cache.unique_count();
        let fake_px = vec![0xFF11_2233u32; IconCache::SIZE * IconCache::SIZE];
        let k1 = cache.insert_pixels("dup1".into(), fake_px.clone());
        let k2 = cache.insert_pixels("dup2".into(), fake_px);
        assert_eq!(cache.unique_count(), before_unique + 1);
        assert_eq!(cache.get(&k1), cache.get(&k2));

        // Bounded LRU eviction ceiling test: never exceed MAX_UNIQUE_ICONS!
        for i in 0..(IconCache::MAX_UNIQUE_ICONS + 25) {
            let mut px = vec![0xFF00_0000u32; IconCache::SIZE * IconCache::SIZE];
            px[0] = 0xFF00_0000 | (i as u32 + 1);
            cache.insert_pixels(format!("lru_test_{}", i), px);
        }
        assert!(cache.unique_count() <= IconCache::MAX_UNIQUE_ICONS);
        assert!(cache.get(IconCache::DEFAULT_SYSTEM_KEY).is_some());

        // Live UWP / SystemApps AppxManifest.xml logo asset extraction (Settings + StartMenu + SearchHost)
        let settings_exe = format!(r"{}\ImmersiveControlPanel\SystemSettings.exe", sys_root);
        if Path::new(&settings_exe).is_file() {
            let k_set = cache.ensure_process_icon("SystemSettings.exe", &settings_exe, None, None);
            assert!(cache.is_specific_icon(&k_set), "SystemSettings must resolve a real non-generic icon");
            let root = infer_package_root_from_path(&settings_exe).unwrap();
            let logo = resolve_appx_manifest_logo(&root, "SystemSettings.exe").unwrap();
            assert!(
                logo.to_string_lossy().to_ascii_lowercase().contains("unplated"),
                "SystemSettings should prefer crisp unplated targetsize icon, got {:?}",
                logo
            );
        }
        let cbs_exe = format!(
            r"{}\SystemApps\MicrosoftWindows.Client.CBS_cw5n1h2txyewy\SearchHost.exe",
            sys_root
        );
        if Path::new(&cbs_exe).is_file() {
            let pkg_root = infer_package_root_from_path(&cbs_exe);
            assert!(pkg_root.is_some());
            if let Some(root) = pkg_root {
                if let Some(logo) = resolve_appx_manifest_logo(&root, "SearchHost.exe") {
                    assert!(logo.is_file());
                    let bgra = extract_image_file_bgra(&logo);
                    assert!(bgra.is_some(), "should decode UWP manifest PNG via IShellItemImageFactory");
                }
            }
        }
    }
}
