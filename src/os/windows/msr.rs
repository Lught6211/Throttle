//! Special numbers inside the processor. Windows does not let programs at them, so this needs
//! PawnIO, a signed driver. Throttle only installs it if you click the button on the Lab page.
//! PawnIO runs small signed modules, and the one for Intel only allows a few safe numbers.

use std::ffi::{CStr, c_char, c_void};
use std::path::PathBuf;

type Open = unsafe extern "system" fn(*mut *mut c_void) -> i32;
type Load = unsafe extern "system" fn(*mut c_void, *const u8, usize) -> i32;
type Execute = unsafe extern "system" fn(
    *mut c_void,
    *const c_char,
    *const u64,
    usize,
    *mut u64,
    usize,
    *mut usize,
) -> i32;
type Close = unsafe extern "system" fn(*mut c_void) -> i32;

pub struct Msr {
    handle: *mut c_void,
    execute: Execute,
    close: Close,
    _lib: libloading::Library,
}

// The driver takes calls from every thread.
unsafe impl Send for Msr {}

/// Only this folder. Normal programs can not write there, so nobody can slip us a wrong file.
pub fn folder() -> PathBuf {
    let base = std::env::var_os("ProgramW6432").or_else(|| std::env::var_os("ProgramFiles"));
    base.map_or_else(|| "C:\\Program Files".into(), PathBuf::from).join("PawnIO")
}

impl Msr {
    pub fn open() -> Result<Self, String> {
        let lib = folder().join("PawnIOLib.dll");
        let module = folder().join("IntelMSR.bin");
        if !lib.exists() {
            return Err("it needs the driver PawnIO".into());
        }
        let module = std::fs::read(module)
            .map_err(|_| "PawnIO is here, but its file IntelMSR.bin is missing".to_owned())?;
        let lib = unsafe { libloading::Library::new(lib) }.map_err(|e| e.to_string())?;
        let old = |_| "this PawnIO is too old".to_owned();
        let (open, load, execute, close) = unsafe {
            (
                *lib.get::<Open>(b"pawnio_open\0").map_err(old)?,
                *lib.get::<Load>(b"pawnio_load\0").map_err(old)?,
                *lib.get::<Execute>(b"pawnio_execute\0").map_err(old)?,
                *lib.get::<Close>(b"pawnio_close\0").map_err(old)?,
            )
        };
        let mut handle = std::ptr::null_mut();
        if unsafe { open(&mut handle) } < 0 || handle.is_null() {
            return Err("PawnIO does not answer".into());
        }
        let me = Self { handle, execute, close, _lib: lib };
        if unsafe { load(me.handle, module.as_ptr(), module.len()) } < 0 {
            return Err("PawnIO does not take this IntelMSR.bin".into());
        }
        Ok(me)
    }

    fn run(&self, name: &CStr, input: &[u64], out: &mut [u64]) -> Result<(), String> {
        let mut back = 0;
        let r = unsafe {
            (self.execute)(
                self.handle,
                name.as_ptr(),
                input.as_ptr(),
                input.len(),
                out.as_mut_ptr(),
                out.len(),
                &mut back,
            )
        };
        match r {
            0.. => Ok(()),
            _ => {
                Err("Windows, the BIOS or an old IntelMSR.bin blocks the processor voltage".into())
            }
        }
    }

    pub fn read(&self, id: u32) -> Result<u64, String> {
        let mut out = [0];
        self.run(c"ioctl_read_msr", &[id.into()], &mut out)?;
        Ok(out[0])
    }

    pub fn write(&self, id: u32, v: u64) -> Result<(), String> {
        self.run(c"ioctl_write_msr", &[id.into(), v], &mut [])
    }
}

impl Drop for Msr {
    fn drop(&mut self) {
        unsafe { (self.close)(self.handle) };
    }
}
