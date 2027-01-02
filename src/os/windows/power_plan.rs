//! Windows power plans. Switching them does not need admin rights.
//! For the highest and the lowest power we make two plans of our own, copies of Balanced
//! with other values. So the plans of Windows stay as they are, and ours can go away again.

use super::{from_wide, wide};
use crate::gpu::Turbo;
use windows::Win32::Foundation::{
    ERROR_ACCESS_DENIED, ERROR_ALREADY_EXISTS, ERROR_SUCCESS, HLOCAL, LocalFree, WIN32_ERROR,
};
use windows::Win32::System::Power::{
    ACCESS_SCHEME, PowerDeleteScheme, PowerDuplicateScheme, PowerEnumerate, PowerGetActiveScheme,
    PowerReadACValueIndex, PowerReadFriendlyName, PowerSetActiveScheme, PowerWriteACValueIndex,
    PowerWriteDCValueIndex, PowerWriteFriendlyName,
};
use windows::Win32::System::SystemServices::{
    GUID_ENERGY_SAVER_BATTERY_THRESHOLD, GUID_ENERGY_SAVER_SUBGROUP, GUID_PCIEXPRESS_ASPM_POLICY,
    GUID_PCIEXPRESS_SETTINGS_SUBGROUP, GUID_PROCESSOR_CORE_PARKING_MIN_CORES,
    GUID_PROCESSOR_CORE_PARKING_MIN_CORES_1, GUID_PROCESSOR_PERF_ENERGY_PERFORMANCE_PREFERENCE,
    GUID_PROCESSOR_PERF_ENERGY_PERFORMANCE_PREFERENCE_1, GUID_PROCESSOR_THROTTLE_MAXIMUM,
    GUID_PROCESSOR_THROTTLE_MINIMUM, GUID_SYSTEM_COOLING_POLICY,
};
use windows::core::GUID;

pub const BALANCED: &str = "381b4222-f694-41f0-9685-ff5bb260df2e";
pub const HIGH_PERFORMANCE: &str = "8c5e7fda-e8bf-4a96-9a85-a6e23a8c635c";

pub const POWER_SAVER: &str = "a1841308-3541-4fab-bc81-f71556f20b4a";

/// Our own two. The setup removes them again, so the ids are in there as well.
pub const HIGHEST: &str = "7a8c1f52-3b6e-4d0a-9c41-5f2e8b7d1a01";
pub const SAVER: &str = "7a8c1f52-3b6e-4d0a-9c41-5f2e8b7d1a02";

pub use crate::shared::{Level, Plan, PowerError};

/// Group, setting, value with the charger and value on battery.
type Value = (GUID, GUID, u32, u32);

/// Everything Windows can give. Cores never sleep, clocks go up at once, the fans may run.
const HIGHEST_VALUES: [Value; 10] = [
    (PROCESSOR, GUID_PROCESSOR_THROTTLE_MAXIMUM, 100, 100),
    // On battery the clocks may still go down when there is nothing to do.
    (PROCESSOR, GUID_PROCESSOR_THROTTLE_MINIMUM, 100, 5),
    // 2 is "aggressive": as much turbo as there is.
    (PROCESSOR, TURBO, 2, 2),
    // 0 is all for speed, 100 is all for the battery.
    (PROCESSOR, GUID_PROCESSOR_PERF_ENERGY_PERFORMANCE_PREFERENCE, 0, 0),
    (PROCESSOR, GUID_PROCESSOR_PERF_ENERGY_PERFORMANCE_PREFERENCE_1, 0, 0),
    (PROCESSOR, GUID_PROCESSOR_CORE_PARKING_MIN_CORES, 100, 100),
    (PROCESSOR, GUID_PROCESSOR_CORE_PARKING_MIN_CORES_1, 100, 100),
    // 1 is "fans first, slow down later".
    (PROCESSOR, GUID_SYSTEM_COOLING_POLICY, 1, 1),
    // The connection to the GPU never naps.
    (GUID_PCIEXPRESS_SETTINGS_SUBGROUP, GUID_PCIEXPRESS_ASPM_POLICY, 0, 0),
    // The battery saver of Windows would slow all of this down again.
    (GUID_ENERGY_SAVER_SUBGROUP, GUID_ENERGY_SAVER_BATTERY_THRESHOLD, 0, 0),
];

/// Long battery life. Still fine for the web, writing and videos.
const SAVER_VALUES: [Value; 9] = [
    (PROCESSOR, GUID_PROCESSOR_THROTTLE_MAXIMUM, 80, 60),
    (PROCESSOR, GUID_PROCESSOR_THROTTLE_MINIMUM, 5, 5),
    (PROCESSOR, TURBO, 0, 0),
    (PROCESSOR, GUID_PROCESSOR_PERF_ENERGY_PERFORMANCE_PREFERENCE, 80, 95),
    (PROCESSOR, GUID_PROCESSOR_PERF_ENERGY_PERFORMANCE_PREFERENCE_1, 80, 95),
    (PROCESSOR, GUID_PROCESSOR_CORE_PARKING_MIN_CORES, 10, 5),
    (PROCESSOR, GUID_PROCESSOR_CORE_PARKING_MIN_CORES_1, 10, 5),
    (PROCESSOR, GUID_SYSTEM_COOLING_POLICY, 0, 0),
    (GUID_PCIEXPRESS_SETTINGS_SUBGROUP, GUID_PCIEXPRESS_ASPM_POLICY, 2, 2),
];

pub fn id_of(level: Level) -> &'static str {
    match level {
        Level::Highest => HIGHEST,
        Level::Balanced => BALANCED,
        Level::Saver => SAVER,
    }
}

/// Switches to a level. Makes our own plan first if it is not there yet.
pub fn use_level(level: Level) -> Result<(), PowerError> {
    make_level(level)?;
    set_active(id_of(level)).map_err(|text| PowerError { text, denied: false })
}

/// Only makes the plan, without switching to it.
pub fn make_level(level: Level) -> Result<(), PowerError> {
    let id = id_of(level);
    match level {
        Level::Highest => make(id, "Throttle Highest", &HIGHEST_VALUES),
        Level::Saver => make(id, "Throttle Saver", &SAVER_VALUES),
        Level::Balanced => Ok(()),
    }
}

fn make(id: &str, name: &str, values: &[Value]) -> Result<(), PowerError> {
    let said_no = |what: &str, r: WIN32_ERROR| PowerError {
        text: format!("Windows did not {what} the power plan (error {})", r.0),
        denied: r == ERROR_ACCESS_DENIED,
    };
    let bad = || said_no("make", WIN32_ERROR(0));
    let mut guid = from_text(id).ok_or_else(bad)?;
    if !list().iter().any(|p| p.id == id) {
        let from = from_text(BALANCED).ok_or_else(bad)?;
        let r = unsafe { PowerDuplicateScheme(None, &from, &mut (&raw mut guid)) };
        if r != ERROR_SUCCESS && r != ERROR_ALREADY_EXISTS {
            return Err(said_no("make", r));
        }
        let text: Vec<u8> = wide(name).iter().flat_map(|c| c.to_le_bytes()).collect();
        let _ = unsafe { PowerWriteFriendlyName(None, &guid, None, None, &text) };
    }
    let mut worked = 0;
    let mut denied = None;
    for (group, setting, charger, battery) in values {
        let a =
            unsafe { PowerWriteACValueIndex(None, &guid, Some(group), Some(setting), *charger) };
        let b =
            unsafe { PowerWriteDCValueIndex(None, &guid, Some(group), Some(setting), *battery) };
        // Not every PC has every setting. An old processor has no slow cores, for example.
        worked += u32::from(a == ERROR_SUCCESS && b == 0);
        if a == ERROR_ACCESS_DENIED {
            denied = Some(a);
        }
    }
    match denied {
        Some(r) => Err(said_no("change", r)),
        None if worked == 0 => Err(said_no("change", WIN32_ERROR(0))),
        None => Ok(()),
    }
}

/// Takes our plans away again. Windows goes back to Balanced if one of them is on.
pub fn remove_ours() {
    if active().is_some_and(|a| a == HIGHEST || a == SAVER) {
        let _ = set_active(BALANCED);
    }
    for id in [HIGHEST, SAVER].into_iter().filter_map(from_text) {
        let _ = unsafe { PowerDeleteScheme(None, &id) };
    }
}

fn to_text(g: &GUID) -> String {
    format!("{g:?}").to_lowercase()
}

/// Reads a plan id. Bad text gives None instead of a crash.
fn from_text(s: &str) -> Option<GUID> {
    let shape_ok = s.len() == 36
        && s.char_indices().all(|(i, c)| match i {
            8 | 13 | 18 | 23 => c == '-',
            _ => c.is_ascii_hexdigit(),
        });
    if !shape_ok {
        return None;
    }
    u128::from_str_radix(&s.replace('-', ""), 16).ok().map(GUID::from_u128)
}

/// The plan that is active now.
pub fn active() -> Option<String> {
    unsafe {
        let mut p: *mut GUID = std::ptr::null_mut();
        if PowerGetActiveScheme(None, &mut p) != ERROR_SUCCESS || p.is_null() {
            return None;
        }
        let id = to_text(&*p);
        LocalFree(Some(HLOCAL(p.cast())));
        Some(id)
    }
}

pub fn set_active(id: &str) -> Result<(), String> {
    let guid = from_text(id).ok_or("That power plan id is not valid")?;
    let r = unsafe { PowerSetActiveScheme(None, Some(&guid)) };
    if r != ERROR_SUCCESS {
        return Err(format!("Windows did not switch the power plan (error {})", r.0));
    }
    Ok(())
}

/// All plans on this PC. Many laptops only have Balanced.
pub fn list() -> Vec<Plan> {
    let mut plans = vec![];
    for index in 0..64 {
        let mut guid = GUID::zeroed();
        let mut size = size_of::<GUID>() as u32;
        let r = unsafe {
            PowerEnumerate(
                None,
                None,
                None,
                ACCESS_SCHEME,
                index,
                Some((&raw mut guid).cast()),
                &mut size,
            )
        };
        if r != ERROR_SUCCESS {
            break;
        }
        plans.push(Plan { id: to_text(&guid), name: name_of(&guid) });
    }
    plans
}

/// Processor settings, and in there the turbo. Both are in the Windows power documentation.
const PROCESSOR: GUID = GUID::from_u128(0x54533251_82be_4824_96c1_47b60b740d00);
const TURBO: GUID = GUID::from_u128(0xbe337238_0d82_4146_a960_4f3749d470c7);

/// Top speed in MHz, for the normal and for the fast cores. In the same documentation.
/// Windows knows both since 2017.
const TOP_SPEED: [(&str, GUID); 2] = [
    ("/mhz", GUID::from_u128(0x75b0ae3f_bce0_45a7_8c89_c9611c25e100)),
    ("/mhz1", GUID::from_u128(0x75b0ae3f_bce0_45a7_8c89_c9611c25e101)),
];

fn read_value(plan: &GUID, setting: &GUID) -> Option<u32> {
    let mut value = 0;
    let r = unsafe {
        PowerReadACValueIndex(None, Some(plan), Some(&PROCESSOR), Some(setting), &mut value)
    };
    (r == ERROR_SUCCESS).then_some(value)
}

/// Turbo of every plan while the PC is plugged in. On battery we never touch it.
pub fn turbo() -> Option<Turbo> {
    let mut all = Turbo::new();
    for p in list() {
        let id = from_text(&p.id)?;
        all.insert(p.id.clone(), read_value(&id, &TURBO)?);
        for (name, setting) in &TOP_SPEED {
            if let Some(v) = read_value(&id, setting) {
                all.insert(format!("{}{name}", p.id), v);
            }
        }
    }
    (!all.is_empty()).then_some(all)
}

pub fn set_turbo(t: &Turbo) -> Result<(), String> {
    for (name, value) in t {
        let (id, kind) = name.split_at(name.find('/').unwrap_or(name.len()));
        let id = from_text(id).ok_or("That power plan id is not valid")?;
        let setting = match kind {
            "" => &TURBO,
            k => &TOP_SPEED.iter().find(|s| s.0 == k).ok_or("That setting is not known")?.1,
        };
        let r =
            unsafe { PowerWriteACValueIndex(None, &id, Some(&PROCESSOR), Some(setting), *value) };
        if r.0 != 0 {
            return Err(format!("Windows did not change the processor turbo (error {})", r.0));
        }
    }
    // Windows only looks at the new value when the plan is switched on again.
    active().map_or(Ok(()), |id| set_active(&id))
}

fn name_of(guid: &GUID) -> String {
    let mut buf = [0u16; 256];
    let mut size = size_of_val(&buf) as u32;
    let r = unsafe {
        PowerReadFriendlyName(
            None,
            Some(guid),
            None,
            None,
            Some(buf.as_mut_ptr().cast()),
            &mut size,
        )
    };
    let name = from_wide(&buf);
    if r != ERROR_SUCCESS || name.is_empty() {
        return "Unnamed plan".into();
    }
    name
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plan_ids_survive_a_round_trip() {
        assert_eq!(to_text(&from_text(BALANCED).unwrap()), BALANCED);
    }

    #[test]
    fn our_own_ids_are_real_ids() {
        for id in [HIGHEST, SAVER] {
            assert_eq!(to_text(&from_text(id).unwrap()), id);
            let setup = include_str!("../../../packaging/windows/throttle.nsi");
            assert!(setup.contains(id), "the setup has to remove it");
        }
    }

    #[test]
    fn bad_plan_ids_are_refused() {
        for bad in
            ["", "hello", "381b4222f69441f09685ff5bb260df2e", "é81b4222-f694-41f0-9685-ff5bb260df2"]
        {
            assert!(from_text(bad).is_none(), "{bad}");
        }
        assert!(set_active("nope").is_err());
    }
}
