//! What the app and the watchdog say to each other.

use super::rig::Source;
use crate::fans::{FanPlan, FanState};
use crate::frames::Frames;
use crate::gpu::driver_settings::Knob;
use crate::gpu::{Controls, Notes, Settings};
use crate::shared::Level;
use serde::{Deserialize, Serialize};

/// Everything the watchdog does besides the values of a mode.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Help {
    /// Other programs save power.
    pub calm_others: bool,
    /// The game stays on the fast cores of the processor.
    pub fast_cores: bool,
    /// This one also works without a game.
    pub fans: FanPlan,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum ToDog {
    /// First message. Tells the watchdog which GPU it is about and what is on already.
    Start { source: Source, notes: Notes },
    /// Change these values, then wait for a Confirm.
    /// `trusted` skips the wait. The app only uses it for values you kept before.
    Apply { change: Settings, confirm_secs: u64, trusted: bool },
    /// These are the old values of a mode that is on already. Look after it from now on.
    Adopt(Settings),
    /// Start the wait for a Confirm again, with the values that are on now.
    AskAgain { confirm_secs: u64 },
    /// The app is still alive. Only Linux needs this.
    Ping,
    /// You want to keep the change.
    Confirm,
    /// You want the last change gone.
    Undo,
    /// Put saved values back. No confirm needed.
    PutBack(Settings),
    /// Factory values. `plan` is an older power plan to go back to, if we know one.
    Defaults { plan: Option<String> },
    /// Count the frames of the game in front, or stop doing that.
    CountFrames(bool),
    /// What to do around a game while it runs.
    Help(Help),
    /// Read the fans even if they are on automatic, because you are looking at them.
    WatchFans(bool),
    /// The laptop holds the GPU at too few watts. Turn on its performance mode.
    WakeWatts,
    /// Switch to one of the power levels. Only if the app was not allowed to.
    UsePower(Level),
    /// Make our plan for this level, but do not switch to it.
    MakePower(Level),
    /// Install PawnIO for the processor undervolt. Only after you clicked the button for it.
    GetPawnIo,
    /// There are new power plans.
    PlansChanged,
    /// Change one setting of the NVIDIA driver for a program. None goes back to normal.
    DriverSetting { program: String, knob: Knob, value: Option<u32> },
    /// The app is closing. `keep` leaves confirmed values on.
    Bye { keep: bool },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum FromDog {
    /// The watchdog is up and tried which controls really work.
    Ready(Controls, Notes),
    /// Values the app can not read by itself.
    Notes(Notes),
    /// Something you should know. Nothing else happens.
    Warning(String),
    Fans(FanState),
    /// The power level is on, or not.
    Power(Result<(), String>),
    /// PawnIO is there. True means the PC has to restart first.
    PawnIo(Result<bool, String>),
    /// The driver setting is saved, or not.
    DriverSettingDone(Result<(), String>),
    /// We just learned that some controls do not work.
    Learned(Controls),
    /// The change is on. Confirm it in time or it goes away.
    Applied {
        confirm_secs: u64,
    },
    Confirmed,
    /// Old values are back, or not if `error` says so.
    /// `all` means nothing of ours is left. Otherwise an earlier confirmed change is still on.
    Restored {
        why: Why,
        all: bool,
        error: Option<String>,
    },
    /// Something did not work and nothing was changed.
    Failed(String),
    /// Frames of the game in front, once per second. None if there is no game.
    Frames(Option<Frames>),
    /// Counting frames does not work here, and why.
    NoFrames(String),
    /// How many programs save power for your game now.
    Calmed(usize),
    /// Last message before the watchdog ends.
    Done,
}

/// Why old values were put back.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Why {
    NotConfirmed,
    YouAsked,
    Defaults,
    AppClosed,
    AppCrashed,
    AppHung,
    DriverReset,
    ValuesChanged,
    TooHot,
    ApplyFailed(String),
}

impl Why {
    pub fn text(&self) -> String {
        match self {
            Why::NotConfirmed => "You did not confirm in time, so the old settings are back.".into(),
            Why::YouAsked => "The old settings are back.".into(),
            Why::Defaults => "Default settings are on.".into(),
            Why::AppClosed => "Throttle closed, so the old settings are back.".into(),
            Why::AppCrashed => "Throttle crashed, so the old settings are back.".into(),
            Why::AppHung => "Throttle stopped responding, so the old settings are back.".into(),
            Why::DriverReset => {
                "The NVIDIA driver restarted, so the old settings are back. The change was probably too much.".into()
            }
            Why::ValuesChanged => {
                "The GPU lost our values or another tool changed them, so the old settings are back.".into()
            }
            Why::TooHot => {
                "The GPU got too hot with a fixed fan speed, so the old settings are back.".into()
            }
            Why::ApplyFailed(e) => format!("That did not work, so the old settings are back. {e}"),
        }
    }
}
