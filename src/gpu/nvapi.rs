//! The door to NVAPI, the second NVIDIA library that comes with the driver.
//! NVML does almost everything. We only come here for the voltage curve and for the
//! settings of single games, because NVML has neither.

use std::ffi::c_void;
use std::sync::OnceLock;

type Query = unsafe extern "C" fn(u32) -> *const c_void;
pub type Handle = *mut c_void;

pub struct Api {
    query: Query,
    _lib: libloading::Library,
}

/// Calls a function by its number. The types have to match the NVIDIA header.
macro_rules! ask {
    ($api:expr, $id:expr; $($value:expr => $kind:ty),*) => {
        match $api.find($id) {
            Ok(f) => {
                let f: unsafe extern "C" fn($($kind),*) -> i32 = unsafe { std::mem::transmute(f) };
                $crate::gpu::nvapi::status(unsafe { f($($value),*) })
            }
            Err(_) => Err($crate::gpu::nvapi::UNKNOWN_FUNCTION),
        }
    };
}
pub(super) use ask;

const NO_RIGHTS: i32 = -137;
pub const UNKNOWN_FUNCTION: i32 = -3;

pub fn explain(code: i32) -> String {
    match code {
        NO_RIGHTS => "needs administrator rights".into(),
        UNKNOWN_FUNCTION | -104 => "this GPU or driver does not support it".into(),
        -9 => "this driver speaks another language than we do".into(),
        c => format!("the driver said error {c}"),
    }
}

impl Api {
    /// The library stays loaded. Loading it again and again would only cost time.
    pub fn get() -> Result<&'static Api, String> {
        static API: OnceLock<Result<Api, String>> = OnceLock::new();
        API.get_or_init(Self::load).as_ref().map_err(|e| e.clone())
    }

    fn load() -> Result<Self, String> {
        let gone = || "this driver does not offer it".to_owned();
        let path = crate::os::nvapi_library();
        let lib = unsafe { libloading::Library::new(path) }.map_err(|_| gone())?;
        let query: Query = *unsafe { lib.get(b"nvapi_QueryInterface\0") }.map_err(|_| gone())?;
        let api = Self { query, _lib: lib };
        // NvAPI_Initialize
        ask!(api, 0x0150_e828;).map_err(explain)?;
        Ok(api)
    }

    pub fn find(&self, id: u32) -> Result<*const c_void, String> {
        let f = unsafe { (self.query)(id) };
        if f.is_null() { Err(explain(UNKNOWN_FUNCTION)) } else { Ok(f) }
    }

    /// The GPU in this slot.
    pub fn gpu(&self, pci_bus: u32) -> Result<Handle, String> {
        let mut list = [std::ptr::null_mut::<c_void>(); 64];
        let mut count = 0u32;
        // NvAPI_EnumPhysicalGPUs
        ask!(self, 0xe5ac_921f; list.as_mut_ptr() => *mut Handle, &mut count => *mut u32)
            .map_err(explain)?;
        // NvAPI_GPU_GetBusId
        let bus_of = |h: Handle| {
            let mut bus = 0;
            let r = ask!(self, 0x1be0_b8e5; h => Handle, &mut bus => *mut u32);
            r.ok().map(|_| bus)
        };
        list[..(count as usize).min(64)]
            .iter()
            .copied()
            .find(|h| bus_of(*h) == Some(pci_bus))
            .ok_or_else(|| "the driver does not find this GPU".into())
    }
}

pub fn status(code: i32) -> Result<(), i32> {
    if code == 0 { Ok(()) } else { Err(code) }
}

/// An empty block with its version and size in front.
pub fn block(bytes: usize, version: u32) -> Vec<u32> {
    let mut b = vec![0u32; bytes / 4];
    b[0] = bytes as u32 | version << 16;
    b
}
