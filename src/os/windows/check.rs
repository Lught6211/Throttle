//! What Windows can tell us for the speed check. Only reads.

use super::{from_wide, on_battery, power_plan, wide};
use crate::check::{self, Facts};
use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::Graphics::Gdi::{
    DEVMODEW, DISPLAY_DEVICE_PRIMARY_DEVICE, DISPLAY_DEVICEW, ENUM_CURRENT_SETTINGS,
    ENUM_DISPLAY_SETTINGS_MODE, EnumDisplayDevicesW, EnumDisplaySettingsW,
};
use windows::Win32::System::Power::{
    CallNtPowerInformation, SYSTEM_BATTERY_STATE, SystemBatteryState,
};
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, RRF_RT_REG_DWORD, RegGetValueW,
};
use windows::Win32::System::SystemInformation::{GetSystemFirmwareTable, RSMB};
use windows::core::{PCWSTR, w};

/// Everything apart from the card connection, which comes from the driver.
pub fn facts() -> Facts {
    let (hertz, screen_chip) = main_screen();
    let scheduling = w!("SYSTEM\\CurrentControlSet\\Control\\GraphicsDrivers");
    Facts {
        on_battery: on_battery(),
        weak_charger: weak_charger(),
        sticks: sticks(),
        power_saver: power_plan::active().as_deref() == Some(power_plan::POWER_SAVER),
        hertz,
        screen_chip,
        // Not there means nobody touched it, and then it is on.
        game_mode: Some(
            number(
                HKEY_CURRENT_USER,
                w!("Software\\Microsoft\\GameBar"),
                w!("AutoGameModeEnabled"),
            ) != Some(0),
        ),
        gpu_scheduling: number(HKEY_LOCAL_MACHINE, scheduling, w!("HwSchMode")).map(|v| v == 2),
        memory_integrity: Some(
            number(
                HKEY_LOCAL_MACHINE,
                w!(
                    "SYSTEM\\CurrentControlSet\\Control\\DeviceGuard\\Scenarios\\HypervisorEnforcedCodeIntegrity"
                ),
                w!("Enabled"),
            ) == Some(1),
        ),
        ..Default::default()
    }
}

/// The charger is in, but it can not keep up.
fn weak_charger() -> bool {
    let mut s = SYSTEM_BATTERY_STATE::default();
    let size = size_of::<SYSTEM_BATTERY_STATE>() as u32;
    let to = Some((&raw mut s).cast());
    let r = unsafe { CallNtPowerInformation(SystemBatteryState, None, 0, to, size) };
    r.is_ok() && [s.BatteryPresent, s.AcOnLine, s.Discharging].iter().all(|v| *v != 0)
}

fn sticks() -> Option<check::Sticks> {
    /// Windows puts this much of its own in front of the table.
    const HEAD: usize = 8;
    let table = RSMB;
    unsafe {
        let size = GetSystemFirmwareTable(table, 0, None) as usize;
        let mut buf = vec![0; size];
        let got = GetSystemFirmwareTable(table, 0, Some(&mut buf)) as usize;
        check::sticks(buf.get(HEAD..got.min(size))?)
    }
}

fn number(place: HKEY, key: PCWSTR, name: PCWSTR) -> Option<u32> {
    let mut v = 0u32;
    let mut size = 4;
    let to = Some((&raw mut v).cast());
    let r = unsafe { RegGetValueW(place, key, name, RRF_RT_REG_DWORD, None, to, Some(&mut size)) };
    (r == ERROR_SUCCESS).then_some(v)
}

/// Refresh rate of the main screen, and the name of the chip that drives it.
fn main_screen() -> (Option<(u32, u32)>, Option<String>) {
    for i in 0..16 {
        let mut d =
            DISPLAY_DEVICEW { cb: size_of::<DISPLAY_DEVICEW>() as u32, ..Default::default() };
        if !unsafe { EnumDisplayDevicesW(None, i, &mut d, 0) }.as_bool() {
            break;
        }
        if !d.StateFlags.contains(DISPLAY_DEVICE_PRIMARY_DEVICE) {
            continue;
        }
        let name = wide(&from_wide(&d.DeviceName));
        let chip = Some(from_wide(&d.DeviceString)).filter(|s| !s.is_empty());
        let mode =
            |n: ENUM_DISPLAY_SETTINGS_MODE| {
                let mut m = DEVMODEW { dmSize: size_of::<DEVMODEW>() as u16, ..Default::default() };
                unsafe { EnumDisplaySettingsW(PCWSTR(name.as_ptr()), n, &mut m) }
                    .as_bool()
                    .then_some((m.dmPelsWidth, m.dmPelsHeight, m.dmDisplayFrequency))
            };
        let Some((x, y, now)) = mode(ENUM_CURRENT_SETTINGS) else { return (None, chip) };
        let max = (0..)
            .map_while(|n| mode(ENUM_DISPLAY_SETTINGS_MODE(n)))
            .filter(|m| (m.0, m.1) == (x, y))
            .map(|m| m.2)
            .max()
            .unwrap_or(now);
        // 0 and 1 mean "whatever the hardware likes".
        return ((now > 1).then_some((now, max.max(now))), chip);
    }
    (None, None)
}
