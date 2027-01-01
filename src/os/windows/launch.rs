//! Starting the watchdog, with or without admin rights.

use super::process::Process;
use super::wide;
use std::os::windows::io::{FromRawHandle, OwnedHandle};
use std::os::windows::process::CommandExt;
use std::path::Path;
use windows::Win32::Foundation::{
    CloseHandle, ERROR_ALREADY_EXISTS, ERROR_CANCELLED, GetLastError,
};
use windows::Win32::System::Com::{
    COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx,
};
use windows::Win32::System::Threading::{CREATE_NO_WINDOW, CreateMutexW};
use windows::Win32::UI::Shell::{
    SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW, ShellExecuteW,
};
use windows::Win32::UI::WindowsAndMessaging::{SW_HIDE, SW_SHOWNORMAL};
use windows::core::{PCWSTR, w};

pub use crate::shared::StartError;

/// Starts a program, with the Windows admin prompt if needed.
/// Arguments must not have spaces or quotes. Ours never do.
pub fn start(exe: &Path, args: &[String], admin: bool) -> Result<Process, StartError> {
    let other = |e: String| StartError::Other(format!("Could not start {}: {e}", exe.display()));

    // No prompt if we do not need rights, or already have them.
    if !admin || super::is_admin() {
        let child = std::process::Command::new(exe)
            .args(args)
            .creation_flags(CREATE_NO_WINDOW.0)
            .spawn()
            .map_err(|e| other(e.to_string()))?;
        return Ok(Process::from_handle(child.into()));
    }

    let file = wide(&exe.to_string_lossy());
    let args = wide(&args.join(" "));
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS,
        lpVerb: w!("runas"),
        lpFile: PCWSTR(file.as_ptr()),
        lpParameters: PCWSTR(args.as_ptr()),
        nShow: SW_HIDE.0,
        ..Default::default()
    };
    // Windows wants COM to be ready before this call. Doing it twice is fine.
    let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) };
    // This waits while the Windows prompt is open.
    match unsafe { ShellExecuteExW(&mut info) } {
        Ok(()) if !info.hProcess.is_invalid() => {
            let handle = unsafe { OwnedHandle::from_raw_handle(info.hProcess.0) };
            Ok(Process::from_handle(handle))
        }
        Ok(()) => Err(other("Windows gave us no process".into())),
        Err(e) if e.code() == ERROR_CANCELLED.to_hresult() => Err(StartError::Declined),
        Err(e) => Err(other(e.message())),
    }
}

/// Opens a page of Windows itself.
pub fn open(page: &str) {
    let page = wide(page);
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);
        ShellExecuteW(None, w!("open"), PCWSTR(page.as_ptr()), None, None, SW_SHOWNORMAL);
    }
}

/// Restarts the PC right into the BIOS. Windows asks for permission first.
pub fn restart_into_bios() -> Result<(), StartError> {
    let root = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".into());
    let exe = Path::new(&root).join("System32\\shutdown.exe");
    start(&exe, &["/r", "/fw", "/t", "3"].map(String::from), true).map(|_| ())
}

/// Starts a program like a double click would, in its own folder and without extra rights.
pub fn program(path: &Path) -> Result<(), String> {
    let file = wide(&path.to_string_lossy());
    let folder = wide(&path.parent().unwrap_or(path).to_string_lossy());
    let r = unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);
        let folder = PCWSTR(folder.as_ptr());
        ShellExecuteW(None, w!("open"), PCWSTR(file.as_ptr()), None, folder, SW_SHOWNORMAL)
    };
    // Windows answers with a number above 32 if it worked.
    match r.0 as usize {
        33.. => Ok(()),
        _ => Err(format!("Could not start {}", path.display())),
    }
}

/// Windows tells us right away if you said no, so the exit code never matters here.
pub fn was_declined(_exit_code: Option<i32>) -> bool {
    false
}

/// Makes sure only one Throttle window runs. False if there is one already.
pub fn first_copy() -> bool {
    unsafe {
        // The mutex must live as long as the app, so the handle is never closed.
        let Ok(made) = CreateMutexW(None, false, w!("Local\\ThrottleApp")) else { return true };
        let first = GetLastError() != ERROR_ALREADY_EXISTS;
        if !first {
            // Keeping it would make the other copy look alive forever.
            let _ = CloseHandle(made);
        }
        first
    }
}
