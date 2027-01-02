//! The Linux side. Same functions as the Windows side, done the Linux way.

pub mod autostart;
pub mod calm;
pub mod check;
pub mod cpu;
pub mod events;
pub mod frames;
pub mod hp;
pub mod launch;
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

use std::path::{Path, PathBuf};

pub fn is_admin() -> bool {
    unsafe { libc::geteuid() == 0 }
}

fn read(path: impl AsRef<Path>) -> Option<String> {
    std::fs::read_to_string(path).ok().map(|s| s.trim().to_owned())
}

fn home() -> PathBuf {
    std::env::var_os("HOME").map_or_else(std::env::temp_dir, PathBuf::from)
}

fn config_home() -> PathBuf {
    std::env::var_os("XDG_CONFIG_HOME").map_or_else(|| home().join(".config"), PathBuf::from)
}

/// Where our settings live.
pub fn data_dir() -> PathBuf {
    config_home().join("throttle")
}

/// The normal font of this PC.
pub fn font() -> Option<PathBuf> {
    [
        "truetype/noto/NotoSans-Regular.ttf",
        "noto/NotoSans-Regular.ttf",
        "truetype/dejavu/DejaVuSans.ttf",
    ]
    .iter()
    .map(|f| Path::new("/usr/share/fonts").join(f))
    .find(|p| p.exists())
}

pub fn nvml_library() -> PathBuf {
    // The driver puts it on the normal library path.
    "libnvidia-ml.so.1".into()
}

pub fn nvapi_library() -> PathBuf {
    "libnvidia-api.so.1".into()
}

/// When the PC started, in seconds.
pub fn boot_time() -> u64 {
    read("/proc/stat")
        .and_then(|s| s.lines().find_map(|l| l.strip_prefix("btime ")?.parse().ok()))
        .unwrap_or(0)
}

/// True if this is a laptop that is not plugged in.
pub fn on_battery() -> bool {
    let Ok(list) = std::fs::read_dir("/sys/class/power_supply") else { return false };
    let mut plugs = list.flatten().filter_map(|d| {
        let kind = read(d.path().join("type"))?;
        (kind == "Mains").then(|| read(d.path().join("online")).as_deref() == Some("1"))
    });
    match plugs.next() {
        None => false,
        Some(first) => !first && !plugs.any(|on| on),
    }
}

/// Like "OMEN by HP Laptop 16, board 8BAB". Helps to find out why something works or not.
pub fn pc_model() -> String {
    let read = |name| read(Path::new("/sys/class/dmi/id").join(name));
    let model = read("product_name").unwrap_or_else(|| "unknown".into());
    format!("{model}, board {}", read("board_name").unwrap_or_else(|| "unknown".into()))
}

/// Something like "Ubuntu 24.04 LTS".
pub fn system_name() -> String {
    read("/etc/os-release")
        .and_then(|s| {
            s.lines().find_map(|l| {
                l.strip_prefix("PRETTY_NAME=").map(|v| v.trim_matches('"').to_owned())
            })
        })
        .unwrap_or_else(|| "Linux".into())
}
