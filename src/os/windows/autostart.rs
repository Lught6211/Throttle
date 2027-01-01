//! Starting Throttle when you sign in. Uses the normal per user list, no admin rights needed.

use super::wide;
use std::path::Path;
use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS};
use windows::Win32::System::Registry::{
    HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ, RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW,
};
use windows::core::{PCWSTR, w};

const LIST: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
const TASK_MANAGER: PCWSTR =
    w!("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\StartupApproved\\Run");
const NAME: PCWSTR = w!("Throttle");

pub fn is_on() -> bool {
    unsafe {
        RegGetValueW(HKEY_CURRENT_USER, LIST, NAME, RRF_RT_REG_SZ, None, None, None)
            == ERROR_SUCCESS
    }
}

pub fn set(on: bool, exe: &Path) -> Result<(), String> {
    let r = if on {
        let line = wide(&format!("\"{}\" --minimized", exe.display()));
        let bytes = size_of_val(line.as_slice()) as u32;
        unsafe {
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                LIST,
                NAME,
                REG_SZ.0,
                Some(line.as_ptr().cast()),
                bytes,
            )
        }
    } else {
        unsafe {
            // Task Manager keeps its own note about each entry.
            let _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, TASK_MANAGER, NAME);
            RegDeleteKeyValueW(HKEY_CURRENT_USER, LIST, NAME)
        }
    };
    match r {
        ERROR_SUCCESS => Ok(()),
        ERROR_FILE_NOT_FOUND if !on => Ok(()),
        e => Err(format!("Windows did not save that (error {})", e.0)),
    }
}
