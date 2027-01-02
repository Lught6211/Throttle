//! Two things only the BIOS of HP gaming laptops can do: fans at full speed, and more watts
//! for the GPU. HP does not document this. The commands are the ones the Linux kernel uses in
//! its own HP driver, and open tools for OMEN laptops use the same door in Windows.
//!
//! Letting go of the fans is the risky part. On some models they stop completely then,
//! so the watchdog looks at them for a while and wakes them up if it has to.

use super::read_text;
use crate::gpu::Boost;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::time::{Duration, Instant};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
    CoSetProxyBlanket, EOAC_NONE, RPC_C_AUTHN_LEVEL_CALL, RPC_C_IMP_LEVEL_IMPERSONATE,
};
use windows::Win32::System::Ole::{
    SafeArrayAccessData, SafeArrayCreateVector, SafeArrayGetUBound, SafeArrayUnaccessData,
};
use windows::Win32::System::Rpc::{RPC_C_AUTHN_WINNT, RPC_C_AUTHZ_NONE};
use windows::Win32::System::Variant::{VARIANT, VT_ARRAY, VT_BSTR, VT_UI1, VT_UNKNOWN};
use windows::Win32::System::Wmi::{
    IWbemClassObject, IWbemLocator, IWbemServices, WBEM_FLAG_FORWARD_ONLY,
    WBEM_FLAG_RETURN_IMMEDIATELY, WBEM_FLAG_RETURN_WBEM_COMPLETE, WbemLocator,
};
use windows::core::{BSTR, HSTRING, IUnknown, Interface, PCWSTR, Result, w};

/// Kind of command, like in the kernel driver.
const GAMING: i32 = 0x20008;
const GPU_POWER_READ: i32 = 0x21;
const GPU_POWER_WRITE: i32 = 0x22;
const FULL_FANS_WRITE: i32 = 0x27;
/// Asking for the number of fans also tells the BIOS that somebody still cares.
const FAN_COUNT: i32 = 0x10;
const FAN_LEVELS: i32 = 0x2D;
const FAN_LEVEL_WRITE: i32 = 0x2E;
const FAN_TABLE: i32 = 0x2F;
const TEMPERATURE: i32 = 0x23;
const MODE_WRITE: i32 = 0x1A;
const DESIGN: i32 = 0x28;

/// The BIOS counts from 1 for all watts to 4 for an eighth. In its normal mode it can pick
/// 3 by itself and then ignores us.
const ALL_WATTS: u8 = 1;
/// The heat limit of the GPU that HP uses for its own performance mode.
const HP_HEAT_LIMIT: u8 = 87;

/// Another tool could turn full speed on, so do not believe it for longer than this.
const SURE_FOR: Duration = Duration::from_secs(30);

/// Is this an HP? Works without admin rights.
pub fn is_hp() -> bool {
    let bios = w!("HARDWARE\\DESCRIPTION\\System\\BIOS");
    read_text(bios, w!("SystemManufacturer"))
        .is_some_and(|m| m.eq_ignore_ascii_case("HP") || m.to_lowercase().contains("hewlett"))
}

/// On these mainboards the fans stand still after step 0. Known from the Linux kernel and OmenCore.
const FANS_STOP_AT_ZERO: [&str; 2] = ["8A3D", "8BD4"];

pub struct Hp {
    wmi: IWbemServices,
    /// Which BIOS object to call.
    path: BSTR,
    /// Empty forms for a question. Asking Windows for them each time costs more than the question.
    data_form: IWbemClassObject,
    question_forms: RefCell<HashMap<usize, IWbemClassObject>>,
    /// When we last made sure that full speed is off.
    not_full: Cell<Option<Instant>>,
}

// Every thread in here is in the same COM apartment.
unsafe impl Send for Hp {}

impl Hp {
    /// Needs admin rights.
    pub fn open() -> std::result::Result<Self, String> {
        if !is_hp() {
            return Err("this is not an HP laptop".into());
        }
        Self::connect().map_err(|_| "the BIOS of this HP does not offer it".into())
    }

    fn connect() -> Result<Self> {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let locator: IWbemLocator = CoCreateInstance(&WbemLocator, None, CLSCTX_INPROC_SERVER)?;
            let none = BSTR::new();
            let wmi =
                locator.ConnectServer(&"ROOT\\WMI".into(), &none, &none, &none, 0, &none, None)?;
            CoSetProxyBlanket(
                &wmi,
                RPC_C_AUTHN_WINNT,
                RPC_C_AUTHZ_NONE,
                PCWSTR::null(),
                RPC_C_AUTHN_LEVEL_CALL,
                RPC_C_IMP_LEVEL_IMPERSONATE,
                None,
                EOAC_NONE,
            )?;
            let list = wmi.ExecQuery(
                &"WQL".into(),
                &"SELECT * FROM hpqBIntM".into(),
                WBEM_FLAG_FORWARD_ONLY | WBEM_FLAG_RETURN_IMMEDIATELY,
                None,
            )?;
            let mut found = [None];
            let mut count = 0;
            list.Next(5000, &mut found, &mut count).ok()?;
            let object = found[0].take().ok_or_else(windows::core::Error::empty)?;
            let path = read_name(&get(&object, w!("__PATH"))?);
            let data_form = class(&wmi, "hpqBDataIn")?;
            let question_forms = RefCell::default();
            Ok(Self { wmi, path, data_form, question_forms, not_full: Cell::new(None) })
        }
    }

    /// The form for questions with an answer of this size.
    fn question_form(&self, out: usize) -> Result<IWbemClassObject> {
        if let Some(f) = self.question_forms.borrow().get(&out) {
            return Ok(f.clone());
        }
        let mut form = None;
        let name = HSTRING::from(format!("hpqBIOSInt{out}"));
        let all = class(&self.wmi, "hpqBIntM")?;
        unsafe { all.GetMethod(&name, 0, &mut form, std::ptr::null_mut())? };
        let form = form.ok_or_else(windows::core::Error::empty)?;
        self.question_forms.borrow_mut().insert(out, form.clone());
        Ok(form)
    }

    /// One question to the BIOS. `out` is the size of the answer: 0, 4 or 128 bytes.
    fn ask(&self, command: i32, data: &[u8], out: usize) -> std::result::Result<Vec<u8>, String> {
        let (code, answer) =
            self.send(command, data, out).map_err(|e| format!("the BIOS did not answer ({e})"))?;
        match code {
            0 => Ok(answer),
            c => Err(format!("the BIOS said no (code {c})")),
        }
    }

    fn send(&self, command: i32, data: &[u8], out: usize) -> Result<(i32, Vec<u8>)> {
        unsafe {
            let input = self.data_form.SpawnInstance(0)?;
            put(&input, w!("Sign"), &bytes(b"SECU"))?;
            put(&input, w!("Command"), &GAMING.into())?;
            put(&input, w!("CommandType"), &command.into())?;
            put(&input, w!("Size"), &(data.len() as i32).into())?;
            put(&input, w!("hpqBData"), &bytes(data))?;

            let name = format!("hpqBIOSInt{out}");
            let form = self.question_form(out)?.SpawnInstance(0)?;
            put(&form, w!("InData"), &object(input.cast()?))?;

            let mut result = None;
            self.wmi.ExecMethod(
                &self.path,
                &name.into(),
                WBEM_FLAG_RETURN_WBEM_COMPLETE,
                None,
                &form,
                Some(&mut result),
                None,
            )?;
            let result = result.ok_or_else(windows::core::Error::empty)?;
            let answer = get(&result, w!("OutData"))?;
            let answer: IWbemClassObject = IUnknown::try_from(&answer)?.cast()?;
            let code = i32::try_from(&get(&answer, w!("rwReturnCode"))?)?;
            let data = match out {
                0 => vec![],
                _ => read_bytes(&get(&answer, w!("Data"))?),
            };
            Ok((code, data))
        }
    }

    /// The highest step the BIOS uses in its own fan table. None if it has no table,
    /// and then we better not send steps at all.
    pub fn top_level(&self) -> Option<u8> {
        top_of(&self.ask(FAN_TABLE, &[0; 4], 128).ok()?)
    }

    /// Without this the BIOS takes over again after two minutes. We want that when we are gone.
    fn i_am_here(&self) {
        let _ = self.ask(FAN_COUNT, &[0; 4], 4);
    }

    fn set_full(&self, on: bool) -> std::result::Result<(), String> {
        let r = self.ask(FULL_FANS_WRITE, &[on as u8, 0, 0, 0], 0).map(|_| ());
        self.not_full.set((!on && r.is_ok()).then(Instant::now));
        r
    }

    pub fn full_speed(&self) -> std::result::Result<(), String> {
        self.i_am_here();
        self.set_full(true)
    }

    /// Both fans, in steps of 100 turns per minute.
    pub fn set_level(&self, level: u8) -> std::result::Result<(), String> {
        self.i_am_here();
        // Full speed would win over every step. Each question takes a moment,
        // so not again if we just did that.
        if self.not_full.get().is_none_or(|t| t.elapsed() > SURE_FOR) {
            self.set_full(false)?;
        }
        self.ask(FAN_LEVEL_WRITE, &[level, level, 0, 0], 0).map(|_| ())
    }

    /// Step 0 means the BIOS decides. This is the way the Linux kernel does it.
    pub fn automatic(&self) -> std::result::Result<(), String> {
        let board = w!("HARDWARE\\DESCRIPTION\\System\\BIOS");
        let board = read_text(board, w!("BaseBoardProduct")).unwrap_or_default();
        match FANS_STOP_AT_ZERO.contains(&board.trim()) {
            true => self.normal_mode(),
            false => self.set_level(0),
        }
    }

    /// Sets the normal cooling mode of the laptop again. Wakes fans up that do not want to turn.
    pub fn normal_mode(&self) -> std::result::Result<(), String> {
        self.set_full(false)?;
        self.set_mode(false)
    }

    fn set_mode(&self, performance: bool) -> std::result::Result<(), String> {
        let design = self.ask(DESIGN, &[0; 4], 128).unwrap_or_default();
        self.ask(MODE_WRITE, &[0xFF, mode(&design, performance), 0, 0], 0).map(|_| ())
    }

    /// The performance mode of the laptop with all the watts for the GPU, in the same order as
    /// the Linux kernel. After this somebody has to steer the fans, if the model lets us.
    pub fn full_watts(&self) -> std::result::Result<(), String> {
        let old = self.ask(GPU_POWER_READ, &[0; 4], 4)?;
        let new = all_watts(&old).ok_or("the BIOS gave no answer")?;
        if self.top_level().is_some() {
            self.i_am_here();
        }
        self.set_mode(true)?;
        self.ask(GPU_POWER_WRITE, &new, 0)?;
        std::thread::sleep(Duration::from_secs(2));
        match self.ask(GPU_POWER_READ, &[0; 4], 4)?.get(2) {
            Some(&ALL_WATTS) => Ok(()),
            _ => Err("The laptop still holds the GPU down, also in its performance mode".into()),
        }
    }

    /// What the BIOS measures near the processor.
    pub fn temperature(&self) -> Option<u32> {
        self.ask(TEMPERATURE, &[1, 0, 0, 0], 4).ok()?.first().map(|t| u32::from(*t))
    }

    /// Both fans in steps of 100 turns per minute. None if this model does not tell.
    pub fn fan_levels(&self) -> Option<[u8; 2]> {
        let a = self.ask(FAN_LEVELS, &[0; 4], 128).ok()?;
        Some([*a.first()?, *a.get(1)?])
    }

    pub fn boost(&self) -> std::result::Result<Boost, String> {
        let a = self.ask(GPU_POWER_READ, &[0; 4], 4)?;
        match a.as_slice() {
            [base, share, ..] => Ok([*base != 0, *share != 0]),
            _ => Err("the BIOS gave no answer".into()),
        }
    }

    pub fn set_boost(&self, b: Boost) -> std::result::Result<(), String> {
        // The other two bytes are a power state and the heat limit. Those stay as they are.
        let old = self.ask(GPU_POWER_READ, &[0; 4], 4)?;
        let [_, _, state, heat] = old[..] else { return Err("the BIOS gave no answer".into()) };
        self.ask(GPU_POWER_WRITE, &[b[0] as u8, b[1] as u8, state, heat], 0).map(|_| ())
    }
}

fn class(wmi: &IWbemServices, name: &str) -> Result<IWbemClassObject> {
    let mut c = None;
    let how = WBEM_FLAG_RETURN_WBEM_COMPLETE;
    unsafe { wmi.GetObject(&name.into(), how, None, Some(&mut c), None)? };
    c.ok_or_else(windows::core::Error::empty)
}

/// Newer models have other numbers for their modes.
fn mode(design: &[u8], performance: bool) -> u8 {
    let normal = if design.get(3).is_some_and(|v| *v > 0) { 0x30 } else { 0x00 };
    normal + u8::from(performance)
}

/// Keeps both switches and the heat limit. Only a heat limit of 0 makes no sense.
fn all_watts(old: &[u8]) -> Option<[u8; 4]> {
    let [base, share, _, heat] = *old.first_chunk()?;
    Some([base, share, ALL_WATTS, if heat == 0 { HP_HEAT_LIMIT } else { heat }])
}

/// Two bytes in front, then three for each step: processor fan, GPU fan and noise.
fn top_of(table: &[u8]) -> Option<u8> {
    let rows = table.get(2..)?.as_chunks::<3>().0;
    let used = rows.iter().take_while(|r| **r != [0; 3]);
    used.map(|r| r[0]).max().filter(|_| table[0] > 0).filter(|v| (20..=100).contains(v))
}

unsafe fn put(o: &IWbemClassObject, name: PCWSTR, v: &VARIANT) -> Result<()> {
    unsafe { o.Put(name, 0, v, 0) }
}

unsafe fn get(o: &IWbemClassObject, name: PCWSTR) -> Result<VARIANT> {
    let mut v = VARIANT::default();
    unsafe { o.Get(name, 0, &mut v, None, None)? };
    Ok(v)
}

/// The variant owns the array and frees it.
fn bytes(data: &[u8]) -> VARIANT {
    let mut v = VARIANT::default();
    unsafe {
        let a = SafeArrayCreateVector(VT_UI1, 0, data.len() as u32);
        let mut to = std::ptr::null_mut();
        if !a.is_null() && SafeArrayAccessData(a, &mut to).is_ok() {
            std::ptr::copy_nonoverlapping(data.as_ptr(), to.cast(), data.len());
            let _ = SafeArrayUnaccessData(a);
        }
        let inner = &mut *v.Anonymous.Anonymous;
        inner.vt = VT_ARRAY | VT_UI1;
        inner.Anonymous.parray = a;
    }
    v
}

fn object(o: IUnknown) -> VARIANT {
    let mut v = VARIANT::default();
    unsafe {
        let inner = &mut *v.Anonymous.Anonymous;
        inner.vt = VT_UNKNOWN;
        inner.Anonymous.punkVal = std::mem::ManuallyDrop::new(Some(o));
    }
    v
}

fn read_name(v: &VARIANT) -> BSTR {
    unsafe {
        let inner = &v.Anonymous.Anonymous;
        if inner.vt == VT_BSTR { (*inner.Anonymous.bstrVal).clone() } else { BSTR::new() }
    }
}

fn read_bytes(v: &VARIANT) -> Vec<u8> {
    unsafe {
        let inner = &v.Anonymous.Anonymous;
        if inner.vt != VT_ARRAY | VT_UI1 {
            return vec![];
        }
        let a = inner.Anonymous.parray;
        let Ok(last) = SafeArrayGetUBound(a, 1) else { return vec![] };
        let mut from = std::ptr::null_mut();
        if SafeArrayAccessData(a, &mut from).is_err() {
            return vec![];
        }
        let list = std::slice::from_raw_parts(from.cast::<u8>(), (last + 1).max(0) as usize);
        let list = list.to_vec();
        let _ = SafeArrayUnaccessData(a);
        list
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bytes_go_in_and_out() {
        assert_eq!(read_bytes(&bytes(&[1, 2, 250])), [1, 2, 250]);
        assert!(read_bytes(&VARIANT::default()).is_empty());
    }

    #[test]
    fn the_fan_table_tells_the_top_speed() {
        let mut t = vec![0u8; 128];
        t[..14].copy_from_slice(&[2, 4, 21, 22, 30, 30, 32, 38, 44, 46, 44, 55, 57, 50]);
        assert_eq!(top_of(&t), Some(55));
        t[0] = 0;
        assert_eq!(top_of(&t), None, "no fans");
        assert_eq!(top_of(&[2; 128]), None, "nonsense");
        assert_eq!(top_of(&[]), None);
    }

    #[test]
    fn the_numbers_that_freed_a_real_laptop() {
        let design = [24, 1, 50, 1, 1, 200, 1, 12, 55];
        assert_eq!((mode(&design, true), mode(&design, false)), (0x31, 0x30));
        assert_eq!((mode(&[], true), mode(&[], false)), (1, 0), "older models");
        assert_eq!(all_watts(&[1, 1, 3, 0]), Some([1, 1, 1, 87]));
        assert_eq!(all_watts(&[1, 0, 3, 75]), Some([1, 0, 1, 75]), "the rest stays");
        assert_eq!(all_watts(&[1, 1]), None);
    }

    #[test]
    fn a_pc_without_hp_bios_just_says_no() {
        assert!(is_hp() || Hp::open().is_err());
        assert!(is_hp() || Hp::connect().is_err());
    }
}
