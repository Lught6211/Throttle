//! Small helpers around the Windows API.

pub mod autostart;
pub mod calm;
pub mod check;
pub mod cpu;
pub mod events;
pub mod frames;
pub mod hp;
pub mod launch;
mod menu;
pub mod msr;
pub mod net;
pub mod pawn;
pub mod pipe;
pub mod power_plan;
pub mod process;
pub mod ram;
pub mod remove;
pub mod threads;
pub mod tray;
pub mod vram;
pub mod window;

use std::os::windows::io::{AsRawHandle, OwnedHandle};
use std::path::PathBuf;
use windows::Win32::Foundation::{ERROR_SUCCESS, HANDLE};
use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
use windows::Win32::System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RegGetValueW};
use windows::Win32::System::SystemInformation::{GetSystemDirectoryW, GetTickCount64};
use windows::Win32::UI::Shell::IsUserAnAdmin;
use windows::core::{PCWSTR, w};

/// Text for Windows calls: UTF16 with a zero at the end.
pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

/// Reads UTF16 up to the first zero.
pub fn from_wide(w: &[u16]) -> String {
    let end = w.iter().position(|c| *c == 0).unwrap_or(w.len());
    String::from_utf16_lossy(&w[..end])
}

/// Lends a handle to a Windows call. The owner still closes it.
fn raw(h: &OwnedHandle) -> HANDLE {
    HANDLE(h.as_raw_handle())
}

/// A text from the part of the registry that belongs to the whole PC.
fn read_text(key: PCWSTR, name: PCWSTR) -> Option<String> {
    let mut buf = [0u16; 520];
    let mut size = size_of_val(&buf) as u32;
    let to = Some(buf.as_mut_ptr().cast());
    let r = unsafe {
        RegGetValueW(HKEY_LOCAL_MACHINE, key, name, RRF_RT_REG_SZ, None, to, Some(&mut size))
    };
    (r == ERROR_SUCCESS).then(|| from_wide(&buf))
}

/// Usually C:\Windows\System32.
pub fn system_dir() -> PathBuf {
    let mut buf = [0u16; 260];
    let n = unsafe { GetSystemDirectoryW(Some(&mut buf)) } as usize;
    if n == 0 || n > buf.len() {
        return PathBuf::from("C:\\Windows\\System32");
    }
    PathBuf::from(from_wide(&buf[..n]))
}

pub fn is_admin() -> bool {
    unsafe { IsUserAnAdmin().as_bool() }
}

/// Where our settings live.
pub fn data_dir() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA").map_or_else(std::env::temp_dir, PathBuf::from);
    base.join("Throttle")
}

/// The normal font of this PC.
pub fn font() -> Option<PathBuf> {
    Some(system_dir().with_file_name("Fonts").join("segoeui.ttf")).filter(|p| p.exists())
}

/// Full path, so a fake nvml.dll next to our exe can never be picked up.
pub fn nvml_library() -> PathBuf {
    let in_system = system_dir().join("nvml.dll");
    let old_place = std::env::var_os("ProgramW6432")
        .map(|p| PathBuf::from(p).join("NVIDIA Corporation\\NVSMI\\nvml.dll"));
    match old_place {
        Some(old) if !in_system.exists() && old.exists() => old,
        _ => in_system,
    }
}

/// The second NVIDIA library. Full path again, for the same reason.
pub fn nvapi_library() -> PathBuf {
    system_dir().join("nvapi64.dll")
}

/// When the PC started, in seconds. Good to about a minute.
pub fn boot_time() -> u64 {
    let up = unsafe { GetTickCount64() } / 1000;
    crate::shared::unix_time().saturating_sub(up)
}

/// True if this is a laptop that is not plugged in.
pub fn on_battery() -> bool {
    let mut s = SYSTEM_POWER_STATUS::default();
    unsafe { GetSystemPowerStatus(&mut s) }.is_ok() && s.ACLineStatus == 0
}

/// Like "OMEN by HP Laptop 16, board 8BAB". Helps to find out why something works or not.
pub fn pc_model() -> String {
    let read = |name| read_text(w!("HARDWARE\\DESCRIPTION\\System\\BIOS"), name);
    let model = read(w!("SystemProductName")).unwrap_or_else(|| "unknown".into());
    format!("{model}, board {}", read(w!("BaseBoardProduct")).unwrap_or_else(|| "unknown".into()))
}

/// Something like "Windows build 26100, 24H2".
pub fn system_name() -> String {
    let read = |name| read_text(w!("SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion"), name);
    let build = read(w!("CurrentBuildNumber")).unwrap_or_else(|| "unknown".into());
    match read(w!("DisplayVersion")) {
        Some(v) => format!("Windows build {build}, {v}"),
        None => format!("Windows build {build}"),
    }
}
