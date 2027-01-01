//! Finding windows and asking them things.

use super::{from_wide, wide};
use windows::Win32::Foundation::{HWND, LPARAM, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, FindWindowW, GetClassNameW, GetForegroundWindow, GetWindowRect, GetWindowTextW,
    GetWindowThreadProcessId, IsWindowVisible, PostMessageW, SMTO_ABORTIFHUNG, SMTO_BLOCK,
    SW_RESTORE, SendMessageTimeoutW, SetForegroundWindow, ShowWindow, WM_CLOSE, WM_NULL,
};
use windows::core::{BOOL, PCWSTR, w};

/// Visible windows of one process.
fn windows_of(pid: u32) -> Vec<HWND> {
    struct Search {
        pid: u32,
        found: Vec<HWND>,
    }
    unsafe extern "system" fn each(hwnd: HWND, p: LPARAM) -> BOOL {
        // EnumWindows only runs while `search` below is alive.
        let search = unsafe { &mut *(p.0 as *mut Search) };
        let mut owner = 0;
        unsafe { GetWindowThreadProcessId(hwnd, Some(&mut owner)) };
        if owner == search.pid && unsafe { IsWindowVisible(hwnd) }.as_bool() {
            search.found.push(hwnd);
        }
        true.into()
    }
    let mut search = Search { pid, found: vec![] };
    let _ = unsafe { EnumWindows(Some(each), LPARAM(&raw mut search as isize)) };
    search.found
}

/// Does the window with this title still answer? No window counts as fine.
/// This works while it is minimized or being dragged around.
pub fn answers(pid: u32, title: &str, wait_ms: u32) -> bool {
    let window = windows_of(pid).into_iter().find(|w| {
        let mut buf = [0u16; 128];
        unsafe { GetWindowTextW(*w, &mut buf) };
        from_wide(&buf) == title
    });
    let Some(window) = window else { return true };
    let r = unsafe {
        SendMessageTimeoutW(
            window,
            WM_NULL,
            WPARAM(0),
            LPARAM(0),
            SMTO_ABORTIFHUNG | SMTO_BLOCK,
            wait_ms,
            None,
        )
    };
    r.0 != 0
}

/// The program whose window is in front. None for the desktop and the task bar.
pub fn in_front() -> Option<u32> {
    let w = unsafe { GetForegroundWindow() };
    let mut class = [0u16; 64];
    unsafe { GetClassNameW(w, &mut class) };
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(w, Some(&mut pid)) };
    let desktop = ["Progman", "WorkerW", "Shell_TrayWnd"].contains(&from_wide(&class).as_str());
    (pid != 0 && !desktop).then_some(pid)
}

/// Does the window in front fill its whole screen? That is how we recognize a game.
pub fn front_is_full_screen() -> bool {
    let w = unsafe { GetForegroundWindow() };
    let mut r = RECT::default();
    let mut m = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    let known = unsafe {
        GetWindowRect(w, &mut r).is_ok()
            && GetMonitorInfoW(MonitorFromWindow(w, MONITOR_DEFAULTTONEAREST), &mut m).as_bool()
    };
    // A maximized window can stick out a bit, but it always leaves room for the task bar.
    let s = m.rcMonitor;
    known && r.left <= s.left && r.top <= s.top && r.right >= s.right && r.bottom >= s.bottom
}

/// Same as clicking the X. The program can still ask you to save your work.
pub fn close_windows(pid: u32) -> bool {
    let windows = windows_of(pid);
    for w in &windows {
        let _ = unsafe { PostMessageW(Some(*w), WM_CLOSE, WPARAM(0), LPARAM(0)) };
    }
    !windows.is_empty()
}

/// Brings an already open window to the front.
pub fn show(title: &str) {
    let title = wide(title);
    unsafe {
        // "Window Class" is what our window library uses. Without it we could
        // find a File Explorer window of a folder called Throttle.
        if let Ok(w) = FindWindowW(w!("Window Class"), PCWSTR(title.as_ptr())) {
            let _ = ShowWindow(w, SW_RESTORE);
            let _ = SetForegroundWindow(w);
        }
    }
}

/// A plain Windows message box, for when our own window can not open.
pub fn error_box(text: &str) {
    use windows::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW};
    let text = wide(text);
    let title = wide(crate::TITLE);
    unsafe {
        MessageBoxW(None, PCWSTR(text.as_ptr()), PCWSTR(title.as_ptr()), MB_OK | MB_ICONERROR);
    }
}

/// Asks for a program with the file window of Windows. None if you cancel.
pub fn pick_program() -> Option<std::path::PathBuf> {
    use windows::Win32::UI::Controls::Dialogs::{
        GetOpenFileNameW, OFN_FILEMUSTEXIST, OFN_HIDEREADONLY, OFN_NOCHANGEDIR, OFN_PATHMUSTEXIST,
        OPENFILENAMEW,
    };
    let mut file = [0u16; 1024];
    let mut ask = OPENFILENAMEW {
        lStructSize: size_of::<OPENFILENAMEW>() as u32,
        lpstrFilter: w!("Programs (*.exe)\0*.exe\0All files\0*.*\0"),
        lpstrFile: windows::core::PWSTR(file.as_mut_ptr()),
        nMaxFile: file.len() as u32,
        lpstrTitle: w!("Pick the exe of your game"),
        Flags: OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_HIDEREADONLY | OFN_NOCHANGEDIR,
        ..Default::default()
    };
    unsafe { GetOpenFileNameW(&mut ask) }.as_bool().then(|| super::from_wide(&file).into())
}
