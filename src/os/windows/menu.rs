//! The menu of the icon, in the colors of the theme. Windows moves it and listens to the mouse
//! and the keys, like in every other menu. We only paint it, because Windows would make it white.

use super::wide;
use crate::shared::{Item, MenuColors, OPEN_WINDOW, Rgb};
use std::cell::{Cell, RefCell};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DWMWA_BORDER_COLOR, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND, DwmSetWindowAttribute,
};
use windows::Win32::Graphics::Gdi::{
    CreateFontIndirectW, CreateSolidBrush, DT_LEFT, DT_NOPREFIX, DT_RIGHT, DT_SINGLELINE,
    DT_VCENTER, DeleteObject, DrawTextW, ExcludeClipRect, FillRect, GetDC, GetTextExtentPoint32W,
    GetWindowDC, HBRUSH, HDC, HFONT, HGDIOBJ, OffsetRect, ReleaseDC, SelectObject, SetBkMode,
    SetTextColor, TRANSPARENT,
};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Controls::{DRAWITEMSTRUCT, MEASUREITEMSTRUCT, ODS_SELECTED};
use windows::Win32::UI::HiDpi::{GetDpiForSystem, SystemParametersInfoForDpi};
use windows::Win32::UI::WindowsAndMessaging::{
    CreatePopupMenu, DestroyMenu, EnumThreadWindows, GetClassNameW, GetClientRect, GetCursorPos,
    GetWindowRect, HMENU, InsertMenuItemW, MENUINFO, MENUITEMINFOW, MFS_CHECKED, MFS_DISABLED,
    MFS_ENABLED, MFT_OWNERDRAW, MFT_SEPARATOR, MIIM_DATA, MIIM_FTYPE, MIIM_ID, MIIM_STATE,
    MIIM_STRING, MIIM_SUBMENU, MIM_APPLYTOSUBMENUS, MIM_BACKGROUND, NONCLIENTMETRICSW,
    PostMessageW, SPI_GETNONCLIENTMETRICS, SetForegroundWindow, SetMenuInfo, TPM_RETURNCMD,
    TPM_RIGHTBUTTON, TrackPopupMenu, WM_DRAWITEM, WM_ENTERIDLE, WM_MEASUREITEM, WM_NULL,
};
use windows::core::{BOOL, PCSTR, PWSTR, w};

/// One line as we paint it.
enum Row {
    Line,
    Text { text: String, on: bool, enabled: bool, sub: bool, bold: bool },
}

/// All that is needed while a menu is open.
struct Paint {
    rows: Vec<Row>,
    colors: MenuColors,
    back: HBRUSH,
    raised: HBRUSH,
    rule: HBRUSH,
    accent: HBRUSH,
    normal: HFONT,
    bold: HFONT,
    /// Dots per inch, where 96 is normal.
    dpi: i32,
}

thread_local! {
    static OPEN: RefCell<Option<Paint>> = const { RefCell::new(None) };
    static DARK: Cell<bool> = const { Cell::new(false) };
}

fn color(c: Rgb) -> COLORREF {
    COLORREF(u32::from(c[0]) | u32::from(c[1]) << 8 | u32::from(c[2]) << 16)
}

impl Paint {
    fn new(colors: MenuColors) -> Self {
        unsafe {
            let dpi = GetDpiForSystem();
            // The font you picked for menus in Windows.
            let mut m = NONCLIENTMETRICSW {
                cbSize: size_of::<NONCLIENTMETRICSW>() as u32,
                ..Default::default()
            };
            let to = Some((&raw mut m).cast());
            let _ = SystemParametersInfoForDpi(SPI_GETNONCLIENTMETRICS.0, m.cbSize, to, 0, dpi);
            let normal = CreateFontIndirectW(&m.lfMenuFont);
            m.lfMenuFont.lfWeight = 600;
            Self {
                rows: vec![],
                back: CreateSolidBrush(color(colors.back)),
                raised: CreateSolidBrush(color(colors.raised)),
                rule: CreateSolidBrush(color(colors.rule)),
                accent: CreateSolidBrush(color(colors.accent)),
                normal,
                bold: CreateFontIndirectW(&m.lfMenuFont),
                colors,
                dpi: dpi as i32,
            }
        }
    }

    fn px(&self, v: i32) -> i32 {
        v * self.dpi / 96
    }

    fn size(&self, window: HWND, row: &Row) -> (u32, u32) {
        let Row::Text { text, bold, .. } = row else { return (0, self.px(11) as u32) };
        let mut size = SIZE::default();
        unsafe {
            let dc = GetDC(Some(window));
            let old = SelectObject(dc, self.font(*bold).into());
            let letters: Vec<u16> = text.encode_utf16().collect();
            let _ = GetTextExtentPoint32W(dc, &letters, &mut size);
            SelectObject(dc, old);
            ReleaseDC(Some(window), dc);
        }
        // Windows adds a bit of its own to the width.
        ((size.cx + self.px(58)) as u32, (size.cy + self.px(13)) as u32)
    }

    fn font(&self, bold: bool) -> HFONT {
        if bold { self.bold } else { self.normal }
    }

    fn draw(&self, dc: HDC, area: RECT, row: &Row, over: bool) {
        unsafe {
            FillRect(dc, &area, self.back);
            let Row::Text { text, on, enabled, sub, bold } = row else {
                let y = (area.top + area.bottom) / 2;
                let line = RECT {
                    left: area.left + self.px(12),
                    right: area.right - self.px(12),
                    top: y,
                    bottom: y + self.px(1).max(1),
                };
                FillRect(dc, &line, self.rule);
                return;
            };
            if over && *enabled {
                let gap = self.px(4);
                let r = RECT { left: area.left + gap, right: area.right - gap, ..area };
                FillRect(dc, &r, self.raised);
            }
            if *on {
                // A small bar in the color of the mode.
                let middle = (area.top + area.bottom) / 2;
                let r = RECT {
                    left: area.left + self.px(11),
                    right: area.left + self.px(14),
                    top: middle - self.px(8),
                    bottom: middle + self.px(8),
                };
                FillRect(dc, &r, self.accent);
            }
            let c = &self.colors;
            let ink = match (*enabled, *on || *bold || over) {
                (false, _) => c.muted,
                (_, true) => c.strong,
                _ => c.text,
            };
            SetBkMode(dc, TRANSPARENT);
            SetTextColor(dc, color(ink));
            let old = SelectObject(dc, self.font(*bold).into());
            let how = DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX;
            let mut r = RECT { left: area.left + self.px(26), ..area };
            let mut letters: Vec<u16> = text.encode_utf16().collect();
            DrawTextW(dc, &mut letters, &mut r, how | DT_LEFT);
            if *sub {
                let mut r = RECT { right: area.right - self.px(14), ..area };
                DrawTextW(dc, &mut [0x203A], &mut r, how | DT_RIGHT);
            }
            SelectObject(dc, old);
        }
    }

    fn free(self) {
        let brushes = [self.back, self.raised, self.rule, self.accent].map(HGDIOBJ::from);
        for o in brushes.into_iter().chain([self.normal.into(), self.bold.into()]) {
            let _ = unsafe { DeleteObject(o) };
        }
    }
}

/// Makes the menu and notes each line, so we know later what to paint where.
fn build(items: &[Item], rows: &mut Vec<Row>) -> Option<HMENU> {
    let menu = unsafe { CreatePopupMenu() }.ok()?;
    for (place, i) in items.iter().enumerate() {
        let mut m = MENUITEMINFOW {
            cbSize: size_of::<MENUITEMINFOW>() as u32,
            fMask: MIIM_FTYPE | MIIM_DATA | MIIM_STATE | MIIM_ID | MIIM_SUBMENU,
            fType: MFT_OWNERDRAW,
            dwItemData: rows.len(),
            ..Default::default()
        };
        // Nobody sees this text, but programs that read the screen to you need it.
        let mut name = vec![];
        match i {
            Item::Line => {
                m.fType |= MFT_SEPARATOR;
                rows.push(Row::Line);
            }
            Item::Entry { id, text, on, enabled } => {
                m.wID = *id;
                m.fState = if *enabled { MFS_ENABLED } else { MFS_DISABLED };
                if *on {
                    m.fState |= MFS_CHECKED;
                }
                name = wide(text);
                let (text, bold) = (text.clone(), *id == OPEN_WINDOW);
                rows.push(Row::Text { text, on: *on, enabled: *enabled, sub: false, bold });
            }
            Item::Sub { text, items } => {
                name = wide(text);
                let text = text.clone();
                rows.push(Row::Text { text, on: false, enabled: true, sub: true, bold: false });
                m.hSubMenu = build(items, rows)?;
            }
        }
        if !name.is_empty() {
            m.fMask |= MIIM_STRING;
            m.dwTypeData = PWSTR(name.as_mut_ptr());
        }
        unsafe { InsertMenuItemW(menu, place as u32, true, &m) }.ok()?;
    }
    Some(menu)
}

/// Asks Windows for dark frames around our menus. Without this there is a white edge.
/// Windows has this since 2018 but never wrote it down, so nothing depends on it.
fn dark_frames() {
    if DARK.replace(true) {
        return;
    }
    type SetMode = unsafe extern "system" fn(i32) -> i32;
    const FORCE_DARK: i32 = 2;
    unsafe {
        let Ok(lib) = LoadLibraryW(w!("uxtheme.dll")) else { return };
        let number = |n: usize| PCSTR(std::ptr::without_provenance(n));
        if let (Some(set), Some(flush)) =
            (GetProcAddress(lib, number(135)), GetProcAddress(lib, number(136)))
        {
            let set: SetMode = std::mem::transmute(set);
            let flush: unsafe extern "system" fn() = std::mem::transmute(flush);
            set(FORCE_DARK);
            flush();
        }
    }
}

/// Shows the menu at the mouse and waits for your pick.
pub fn pick(window: HWND, items: &[Item], colors: MenuColors) -> Option<u32> {
    if !colors.light {
        dark_frames();
    }
    let mut paint = Paint::new(colors);
    let menu = build(items, &mut paint.rows);
    let back = paint.back;
    OPEN.with(|o| *o.borrow_mut() = Some(paint));
    let id = menu.map_or(0, |menu| unsafe {
        let look = MENUINFO {
            cbSize: size_of::<MENUINFO>() as u32,
            fMask: MIM_BACKGROUND | MIM_APPLYTOSUBMENUS,
            hbrBack: back,
            ..Default::default()
        };
        let _ = SetMenuInfo(menu, &look);
        let mut at = POINT::default();
        let _ = GetCursorPos(&mut at);
        // Without this the menu stays open when you click somewhere else.
        let _ = SetForegroundWindow(window);
        let how = TPM_RETURNCMD | TPM_RIGHTBUTTON;
        let id = TrackPopupMenu(menu, how, at.x, at.y, None, window, None);
        let _ = PostMessageW(Some(window), WM_NULL, WPARAM(0), LPARAM(0));
        let _ = DestroyMenu(menu);
        id.0 as u32
    });
    if let Some(p) = OPEN.with(|o| o.borrow_mut().take()) {
        p.free();
    }
    (id != 0).then_some(id)
}

/// Windows asks our hidden window to paint. None if the message is about something else.
pub fn on_message(window: HWND, m: u32, b: LPARAM) -> Option<LRESULT> {
    if ![WM_MEASUREITEM, WM_DRAWITEM, WM_ENTERIDLE].contains(&m) {
        return None;
    }
    OPEN.with(|o| {
        let o = o.try_borrow().ok()?;
        let paint = o.as_ref()?;
        match m {
            WM_MEASUREITEM => {
                let i = unsafe { &mut *(b.0 as *mut MEASUREITEMSTRUCT) };
                (i.itemWidth, i.itemHeight) = paint.size(window, paint.rows.get(i.itemData)?);
            }
            WM_DRAWITEM => {
                let i = unsafe { &*(b.0 as *const DRAWITEMSTRUCT) };
                let row = paint.rows.get(i.itemData)?;
                paint.draw(i.hDC, i.rcItem, row, i.itemState.0 & ODS_SELECTED.0 != 0);
                // Or Windows paints its own black arrow over ours.
                let r = i.rcItem;
                unsafe { ExcludeClipRect(i.hDC, r.left, r.top, r.right, r.bottom) };
            }
            _ => unsafe {
                let to = LPARAM(paint as *const Paint as isize);
                let _ = EnumThreadWindows(GetCurrentThreadId(), Some(frame), to);
            },
        }
        Some(LRESULT(1))
    })
}

/// Paints the edge of an open menu, the part around the lines.
unsafe extern "system" fn frame(window: HWND, paint: LPARAM) -> BOOL {
    let paint = unsafe { &*(paint.0 as *const Paint) };
    let mut name = [0u16; 16];
    unsafe {
        let n = GetClassNameW(window, &mut name) as usize;
        if String::from_utf16_lossy(&name[..n]) != "#32768" {
            return true.into();
        }
        // These two only exist since Windows 11.
        let edge = color(paint.colors.rule);
        let size = size_of::<u32>() as u32;
        let _ = DwmSetWindowAttribute(window, DWMWA_BORDER_COLOR, (&raw const edge).cast(), size);
        let round = DWMWCP_ROUND;
        let kind = DWMWA_WINDOW_CORNER_PREFERENCE;
        let _ = DwmSetWindowAttribute(window, kind, (&raw const round).cast(), size);

        let (mut all, mut inside) = (RECT::default(), RECT::default());
        if GetWindowRect(window, &mut all).is_err() || GetClientRect(window, &mut inside).is_err() {
            return true.into();
        }
        let (width, height) = (all.right - all.left, all.bottom - all.top);
        let (x, y) = ((width - inside.right) / 2, (height - inside.bottom) / 2);
        let _ = OffsetRect(&mut inside, x, y);
        let dc = GetWindowDC(Some(window));
        ExcludeClipRect(dc, inside.left, inside.top, inside.right, inside.bottom);
        let mut r = RECT { left: 0, top: 0, right: width, bottom: height };
        FillRect(dc, &r, paint.rule);
        r = RECT { left: 1, top: 1, right: width - 1, bottom: height - 1 };
        FillRect(dc, &r, paint.back);
        ReleaseDC(Some(window), dc);
    }
    true.into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_line_knows_its_text() {
        let entry =
            |id, text: &str| Item::Entry { id, text: text.into(), on: false, enabled: true };
        let fans = Item::Sub { text: "Fans".into(), items: vec![entry(20, "Automatic")] };
        let mut rows = vec![];
        let menu = build(&[entry(2, "Open"), Item::Line, fans, entry(3, "Exit")], &mut rows);
        let _ = unsafe { DestroyMenu(menu.unwrap()) };
        let texts: Vec<_> = rows
            .iter()
            .map(|r| match r {
                Row::Line => "",
                Row::Text { text, .. } => text,
            })
            .collect();
        assert_eq!(texts, ["Open", "", "Fans", "Automatic", "Exit"]);
    }
}
