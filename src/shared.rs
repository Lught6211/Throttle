//! Small types that both the Windows and the Linux side use.

use serde::{Deserialize, Serialize};

#[derive(Debug, PartialEq, Eq)]
pub enum StartError {
    /// You said no when the system asked for administrator rights.
    Declined,
    Other(String),
}

/// How much power the PC may use.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Level {
    /// Everything the PC has. Loud, hot and hungry.
    Highest,
    /// How the system comes from the factory.
    Balanced,
    Saver,
}

/// One line in the menu of the tray icon.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Item {
    Line,
    Entry { id: u32, text: String, on: bool, enabled: bool },
    Sub { text: String, items: Vec<Item> },
}

/// Red, green and blue.
pub type Rgb = [u8; 3];

/// The menu looks like the rest of the app.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MenuColors {
    pub back: Rgb,
    pub raised: Rgb,
    pub rule: Rgb,
    pub text: Rgb,
    pub strong: Rgb,
    pub muted: Rgb,
    pub accent: Rgb,
    pub light: bool,
}

/// What you did with the tray icon.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Click {
    /// The number of a menu entry.
    Pick(u32),
}

/// These two can also come from outside of the menu.
pub const OPEN_WINDOW: u32 = 2;
pub const EXIT: u32 = 3;

/// Why a power level is not on.
#[derive(Debug, PartialEq, Eq)]
pub struct PowerError {
    pub text: String,
    /// It can work with administrator rights.
    pub denied: bool,
}

/// A power plan of the system.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    pub id: String,
    pub name: String,
}

/// A process that uses VRAM or RAM.
#[derive(Debug, Clone, PartialEq)]
pub struct MemUser {
    pub pid: u32,
    pub name: String,
    pub bytes: u64,
    /// Start time. Together with the id this is unique.
    pub started: u64,
    pub closable: bool,
}

/// The other side of the pipe is gone.
#[derive(Debug, PartialEq, Eq)]
pub struct Closed;

/// Memory of this app in bytes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Memory {
    /// The number a task manager shows. None if the system can not tell us.
    pub task_manager: Option<u64>,
    /// In RAM now, with parts that are shared with other programs.
    pub in_ram: u64,
    /// Reserved for us only, in RAM or not.
    pub private: u64,
}

/// Live numbers of the processor. Only for looking at.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CpuStats {
    pub name: String,
    /// The graphics chip inside the processor. Throttle only shows its name.
    pub graphics: Option<String>,
    /// One entry per thread, in percent.
    pub threads: Vec<f32>,
    pub load_pct: Option<f32>,
    pub mhz: Option<u32>,
    /// Windows has no official way to read this, so it is only there on Linux.
    pub temp_c: Option<u32>,
    pub ram_used: u64,
    pub ram_total: u64,
}

pub fn unix_time() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}
