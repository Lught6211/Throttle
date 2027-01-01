//! Watches the Windows event log for "the display driver stopped responding".

use std::os::windows::io::{FromRawHandle, OwnedHandle};
use windows::Win32::System::EventLog::{
    EVT_HANDLE, EvtClose, EvtNext, EvtQuery, EvtQueryChannelPath, EvtSubscribe,
    EvtSubscribeToFutureEvents,
};
use windows::Win32::System::Threading::CreateEventW;
use windows::core::{PCWSTR, w};

pub struct DriverResetWatch {
    subscription: EVT_HANDLE,
    /// Windows wants an event to signal. We just look once a second instead.
    _signal: OwnedHandle,
}

impl DriverResetWatch {
    /// None if the event log can not be read. The watchdog has other ways to notice a reset.
    pub fn start() -> Option<Self> {
        unsafe {
            let signal = CreateEventW(None, true, false, None).ok()?;
            let signal_owner = OwnedHandle::from_raw_handle(signal.0);
            let subscription = EvtSubscribe(
                None,
                Some(signal),
                w!("System"),
                // Event 4101 is what Windows logs after it had to restart the display driver.
                w!("*[System[Provider[@Name='Display'] and (EventID=4101)]]"),
                None,
                None,
                None,
                EvtSubscribeToFutureEvents.0,
            )
            .ok()?;
            Some(Self { subscription, _signal: signal_owner })
        }
    }

    /// True if a reset was logged since the last call.
    pub fn happened(&self) -> bool {
        let mut seen = false;
        loop {
            let mut events = [0isize; 4];
            let mut count = 0;
            let ok = unsafe { EvtNext(self.subscription, &mut events, 0, 0, &mut count) };
            if ok.is_err() || count == 0 {
                return seen;
            }
            seen = true;
            for e in &events[..count as usize] {
                let _ = unsafe { EvtClose(EVT_HANDLE(*e)) };
            }
        }
    }
}

/// How often the display driver had to be restarted in the last seven days.
pub fn resets_this_week() -> Option<u32> {
    let week = 7 * 24 * 3600 * 1000u64;
    count(&format!(
        "*[System[Provider[@Name='Display'] and (EventID=4101) and TimeCreated[timediff(@SystemTime) <= {week}]]]"
    ))
}

/// How many entries of the system log fit to this question.
fn count(query: &str) -> Option<u32> {
    let query = super::wide(query);
    let mut found = 0;
    unsafe {
        let list =
            EvtQuery(None, w!("System"), PCWSTR(query.as_ptr()), EvtQueryChannelPath.0).ok()?;
        loop {
            let mut events = [0isize; 16];
            let mut count = 0;
            if EvtNext(list, &mut events, 1000, 0, &mut count).is_err() || count == 0 {
                break;
            }
            found += count;
            for e in &events[..count as usize] {
                let _ = EvtClose(EVT_HANDLE(*e));
            }
        }
        let _ = EvtClose(list);
    }
    Some(found)
}

/// Did the PC crash, freeze or lose power before this start? Windows writes event 41 then.
pub fn last_run_crashed() -> Option<bool> {
    let up = unsafe { windows::Win32::System::SystemInformation::GetTickCount64() } + 120_000;
    count(&format!(
        "*[System[Provider[@Name='Microsoft-Windows-Kernel-Power'] and (EventID=41) and TimeCreated[timediff(@SystemTime) <= {up}]]]"
    ))
    .map(|n| n > 0)
}

impl Drop for DriverResetWatch {
    fn drop(&mut self) {
        let _ = unsafe { EvtClose(self.subscription) };
    }
}
