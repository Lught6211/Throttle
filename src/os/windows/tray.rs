//! The small icon next to the clock. It has its own thread and its own hidden window,
//! so it also works while our real window is hidden.

use super::menu;
use crate::shared::{Click, Item, MenuColors};
use std::cell::RefCell;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Shell::{
    NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_TIP, NIIF_INFO, NIM_ADD, NIM_DELETE, NIM_MODIFY,
    NOTIFYICONDATAW, Shell_NotifyIconW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, CreateWindowExW, DefWindowProcW, DispatchMessageW, FindWindowW,
    GetMessageW, GetSystemMetrics, GetWindowThreadProcessId, HICON, IDI_APPLICATION, IMAGE_ICON,
    LR_SHARED, LoadIconW, LoadImageW, MSG, PostMessageW, PostQuitMessage, RegisterClassW,
    RegisterWindowMessageW, SM_CXSMICON, SM_CYSMICON, TranslateMessage, WINDOW_EX_STYLE, WM_APP,
    WM_CLOSE, WM_DESTROY, WM_ENDSESSION, WM_LBUTTONUP, WM_RBUTTONUP, WNDCLASSW, WS_OVERLAPPED,
};
use windows::core::{PCWSTR, w};

/// The setup looks for this name to close us, so it is in there as well.
const CLASS: PCWSTR = w!("ThrottleTray");
/// The icon tells us about the mouse with this message.
const MOUSE: u32 = WM_APP + 1;
/// A second copy of Throttle asks us to come to the front.
const OPEN: u32 = WM_APP + 2;
/// Our own thread wants something new to show up.
const NEWS: u32 = WM_APP + 3;
/// Throttle ends, so the icon goes away.
const END: u32 = WM_APP + 4;

#[derive(Default)]
struct Shared {
    menu: Vec<Item>,
    colors: MenuColors,
    tip: String,
    /// A small message above the icon, shown once.
    note: Option<String>,
}

struct Inner {
    shared: Arc<Mutex<Shared>>,
    clicks: Sender<Click>,
    wake: Box<dyn Fn()>,
    icon: HICON,
    /// Windows sends this after its task bar crashed. Then all icons are gone.
    task_bar: u32,
}

thread_local! {
    static INNER: RefCell<Option<Inner>> = const { RefCell::new(None) };
}

pub struct Tray {
    shared: Arc<Mutex<Shared>>,
    clicks: Receiver<Click>,
    window: isize,
}

impl Tray {
    /// None if there is no task bar for icons.
    pub fn new(wake: impl Fn() + Send + 'static) -> Option<Self> {
        let shared =
            Arc::new(Mutex::new(Shared { tip: crate::TITLE.into(), ..Default::default() }));
        let (tx, clicks) = channel();
        let (ready, started) = channel();
        let theirs = shared.clone();
        std::thread::spawn(move || run(theirs, tx, Box::new(wake), ready));
        let window = started.recv_timeout(Duration::from_secs(5)).ok().flatten()?;
        Some(Self { shared, clicks, window })
    }

    pub fn clicks(&self) -> Vec<Click> {
        self.clicks.try_iter().collect()
    }

    pub fn set(&self, tip: String, menu: Vec<Item>, colors: MenuColors) {
        let mut s = self.shared.lock().unwrap_or_else(|e| e.into_inner());
        s.menu = menu;
        s.colors = colors;
        if s.tip != tip {
            s.tip = tip;
            drop(s);
            self.post(NEWS);
        }
    }

    /// Shows a small message above the icon.
    pub fn say(&self, text: &str) {
        self.shared.lock().unwrap_or_else(|e| e.into_inner()).note = Some(text.into());
        self.post(NEWS);
    }

    fn post(&self, message: u32) {
        let window = HWND(self.window as *mut _);
        let _ = unsafe { PostMessageW(Some(window), message, WPARAM(0), LPARAM(0)) };
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        // Without this the dead icon stays until you move the mouse over it.
        self.post(END);
    }
}

/// Asks the copy that runs already to show its window. False if there is none.
pub fn open_other() -> bool {
    unsafe {
        let Ok(other) = FindWindowW(CLASS, None) else { return false };
        let mut pid = 0;
        GetWindowThreadProcessId(other, Some(&mut pid));
        // Only the program you clicked may bring a window to the front. So we lend it that right.
        let _ = AllowSetForegroundWindow(pid);
        PostMessageW(Some(other), OPEN, WPARAM(0), LPARAM(0)).is_ok()
    }
}

fn data(window: HWND) -> NOTIFYICONDATAW {
    NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: window,
        uID: 1,
        ..Default::default()
    }
}

fn copy(text: &str, to: &mut [u16]) {
    let last = to.len() - 1;
    let letters: Vec<u16> = text.encode_utf16().take(last).collect();
    to[..letters.len()].copy_from_slice(&letters);
}

impl Inner {
    fn show(&self, window: HWND, new: bool) -> bool {
        let mut s = self.shared.lock().unwrap_or_else(|e| e.into_inner());
        let mut d = data(window);
        d.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
        d.uCallbackMessage = MOUSE;
        d.hIcon = self.icon;
        copy(&s.tip, &mut d.szTip);
        if let Some(note) = s.note.take_if(|_| !new) {
            d.uFlags |= NIF_INFO;
            d.dwInfoFlags = NIIF_INFO;
            copy(crate::TITLE, &mut d.szInfoTitle);
            copy(&note, &mut d.szInfo);
        }
        unsafe { Shell_NotifyIconW(if new { NIM_ADD } else { NIM_MODIFY }, &d) }.as_bool()
    }

    fn click(&self, c: Click) {
        let _ = self.clicks.send(c);
        (self.wake)();
    }
}

extern "system" fn on_message(window: HWND, m: u32, a: WPARAM, b: LPARAM) -> LRESULT {
    // The menu runs its own loop in here, so the state may only be borrowed for a moment.
    let with = |f: &dyn Fn(&Inner)| {
        INNER.with(|i| {
            if let Ok(i) = i.try_borrow()
                && let Some(i) = i.as_ref()
            {
                f(i);
            }
        });
    };
    let back = INNER.with(|i| i.try_borrow().ok()?.as_ref().map(|i| i.task_bar)) == Some(m);
    match m {
        MOUSE => match b.0 as u32 & 0xFFFF {
            WM_LBUTTONUP => with(&|i| i.click(Click::Pick(crate::shared::OPEN_WINDOW))),
            WM_RBUTTONUP => {
                let items = INNER.with(|i| {
                    let i = i.borrow();
                    let shared = i.as_ref().map(|i| i.shared.clone())?;
                    let s = shared.lock().unwrap_or_else(|e| e.into_inner());
                    Some((s.menu.clone(), s.colors))
                });
                if let Some(id) =
                    items.and_then(|(items, colors)| menu::pick(window, &items, colors))
                {
                    with(&|i| i.click(Click::Pick(id)));
                }
            }
            _ => {}
        },
        OPEN => with(&|i| i.click(Click::Pick(crate::shared::OPEN_WINDOW))),
        NEWS => with(&|i| _ = i.show(window, false)),
        // The setup and the uninstaller close us like this.
        WM_CLOSE => with(&|i| i.click(Click::Pick(crate::shared::EXIT))),
        WM_ENDSESSION if a.0 != 0 => {
            with(&|i| i.click(Click::Pick(crate::shared::EXIT)));
            // Windows ends us when this returns, so give the old settings time to come back.
            std::thread::sleep(Duration::from_secs(4));
        }
        END => unsafe {
            let _ = Shell_NotifyIconW(NIM_DELETE, &data(window));
            PostQuitMessage(0);
        },
        WM_DESTROY => unsafe { PostQuitMessage(0) },
        _ if menu::on_message(window, m, b).is_some() => return LRESULT(1),
        _ if back => with(&|i| _ = i.show(window, true)),
        _ => return unsafe { DefWindowProcW(window, m, a, b) },
    }
    LRESULT(0)
}

fn run(
    shared: Arc<Mutex<Shared>>,
    clicks: Sender<Click>,
    wake: Box<dyn Fn()>,
    ready: Sender<Option<isize>>,
) {
    let made = unsafe {
        let me = GetModuleHandleW(None).unwrap_or_default();
        // The icon of our exe. It has number 1.
        let (x, y) = (GetSystemMetrics(SM_CXSMICON), GetSystemMetrics(SM_CYSMICON));
        let own = PCWSTR(std::ptr::without_provenance(1));
        let icon = LoadImageW(Some(me.into()), own, IMAGE_ICON, x, y, LR_SHARED)
            .map(|h| HICON(h.0))
            .or_else(|_| LoadIconW(None, IDI_APPLICATION))
            .unwrap_or_default();
        let class = WNDCLASSW {
            lpfnWndProc: Some(on_message),
            hInstance: me.into(),
            lpszClassName: CLASS,
            ..Default::default()
        };
        RegisterClassW(&class);
        let task_bar = RegisterWindowMessageW(w!("TaskbarCreated"));
        INNER.set(Some(Inner { shared, clicks, wake, icon, task_bar }));
        // A normal window that never shows up. A message only window would miss the task bar news.
        let none = WINDOW_EX_STYLE(0);
        CreateWindowExW(
            none,
            CLASS,
            w!("Throttle in the tray"),
            WS_OVERLAPPED,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(me.into()),
            None,
        )
    };
    let Ok(window) = made else {
        let _ = ready.send(None);
        return;
    };
    // Right after sign in the task bar may not be there yet.
    let mut shown = false;
    for _ in 0..8 {
        shown = INNER.with(|i| i.borrow().as_ref().is_some_and(|i| i.show(window, true)));
        if shown {
            break;
        }
        std::thread::sleep(Duration::from_millis(500));
    }
    let _ = ready.send(shown.then_some(window.0 as isize));
    if !shown {
        return;
    }
    let mut m = MSG::default();
    while unsafe { GetMessageW(&mut m, None, 0, 0) }.as_bool() {
        unsafe {
            let _ = TranslateMessage(&m);
            DispatchMessageW(&m);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_setup_knows_our_name() {
        let setup = include_str!("../../../packaging/windows/throttle.nsi");
        let name = unsafe { CLASS.to_string() }.unwrap();
        assert!(setup.contains(&format!("\"{name}\"")));
    }

    #[test]
    fn texts_always_fit() {
        let mut room = [7u16; 8];
        copy("much longer than that", &mut room);
        assert_eq!((room[6], room[7]), (u16::from(b'o'), 7), "the last place is not ours");
    }
}
