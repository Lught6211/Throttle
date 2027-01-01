//! Linux has no simple list of driver restarts that a normal user may read.
//! The watchdog still notices one, because the driver stops answering or loses our values.

pub struct DriverResetWatch;

impl DriverResetWatch {
    pub fn start() -> Option<Self> {
        None
    }

    pub fn happened(&self) -> bool {
        false
    }
}

/// A normal user can not see that here. None means "better be careful".
pub fn last_run_crashed() -> Option<bool> {
    None
}

pub fn resets_this_week() -> Option<u32> {
    None
}
