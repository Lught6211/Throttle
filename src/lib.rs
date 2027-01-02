//! Throttle: a small and careful NVIDIA GPU tuner.

pub mod auto;
pub mod bar;
pub mod check;
pub mod community;
pub mod contest;
pub mod cooling;
pub mod cpu_volt;
pub mod drivers;
pub mod engine;
pub mod fans;
pub mod frames;
pub mod gpu;
pub mod limit;
pub mod look;
/// Everything that is different between Windows and Linux. Both sides offer the same functions.
#[cfg(windows)]
#[path = "os/windows/mod.rs"]
pub mod os;
#[cfg(target_os = "linux")]
#[path = "os/linux/mod.rs"]
pub mod os;
pub mod profiles;
pub mod ram;
pub mod report;
pub mod sessions;
pub mod shared;
pub mod store;
pub mod tune;
pub mod ui;
pub mod uninstall;
pub mod update;
pub mod watchdog;

/// The window title. The watchdog uses it to find our window.
pub const TITLE: &str = "Throttle";
